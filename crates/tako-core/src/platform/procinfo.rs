//! プロセス検査（抽象境界 B5 の検査側。#524）
//!
//! ## 何を閉じ込めるか
//!
//! 「あるペインの配下で何が動いているか」「その中で何が LISTEN しているか」を
//! OS へ問い合わせる部分。呼び出し側（`ports` / UI）は単一のコードパスを持ち、
//! `cfg(target_os)` はこのモジュールの内側だけに置く。
//!
//! macOS の実装（libproc / sysctl）は `procinfo/macos.rs` にある（#2856 で `ports.rs` から
//! 移設。それまでは `ports.rs` が正で、境界の側が境界の外を呼ぶ逆向きの依存があった）。
//! このファイルには公開の口・**Windows 実装**・両プラットフォームで共有できる純粋関数を置く。
//! `crate::ports` は公開の名前を re-export するだけの層で、境界からは呼ばない
//! （`ports.rs` に OS の `cfg` を戻す形と、境界から `crate::ports` を呼ぶ形は
//! 番犬 `crates/tako-control/tests/platform_parity.rs` が落とす）。
//!
//! ## Windows で「ペイン配下」をどう決めるか
//!
//! macOS は**制御端末（tty）の一致**で判定している（`proc_bsdinfo.e_tdev`）。
//! Windows の ConPTY に制御端末の概念は無く、疑似コンソールに接続している
//! プロセスを列挙する公開 API も無い。そこで **PTY 直下の子プロセス
//! （`TerminalSession::child_pid`）の子孫**で判定する。
//!
//! 器（tmux / psmux）に包まれたペインは、配下のプロセスが器のサーバーの下で動くので
//! **器の中のシェルを根にする**。macOS は UI 層が器のペインの tty へ差し替える
//! （`TerminalSession::set_tty_name`）。Windows は器の中のシェルの pid
//! （`TerminalSession::container_shell_pid`）を根にする（#2935）: psmux は器のサーバーを
//! 最初のクライアントの子として起こすので、新しく立てたペインならクライアントの子孫に
//! 入るが、再 attach したペインではサーバーが死んだ旧クライアントの子のまま残り、
//! 新しいクライアントの子孫に器の中が 1 つも入らない。
//!
//! ## 実行中プロセスの実行ファイルパス（#936）
//!
//! [`image_path`] は**両プラットフォームぶんをここに置く**。この関数には
//! `ports.rs` のような macOS 側の先行実装が無く（`tako-control::stale_binary` が
//! `cfg` 付きで持っていた）、寄せ先を分けると呼び出し側に `cfg` が残るため。
//!
//! Windows は `QueryFullProcessImageNameW`。**フラグは 0（Win32 形式）で呼ぶ**:
//! `PROCESS_NAME_NATIVE`（1）は**リネームを反映しない**（実測 2026-09-04:
//! 実行中の exe を改名すると 0 は新しい名前、1 は古い名前を返す）。claude の
//! 自己更新は「旧 exe を `claude.exe.old.<ts>` へ改名 → 新 exe を同じ名前で設置」
//! なので、**リネームを反映する 0 でないと古いプロセスを見分けられない**
//! （#936 の stale 検知はこの差だけで成り立っている）。
//! .NET の `Process.Path` / `GetModuleFileNameEx` も改名前の名前を返すので
//! 「Get-Process で見えているパス」を根拠にしないこと。
//!
//! 名前だけ要る呼び手は [`image_name`] を使う（#2773）。`OpenProcess` で開けない
//! プロセス（非昇格から見た LocalSystem のサービス）は在籍表の `szExeFile` へ落とす。
//! 落とし先の判定は純関数 [`resolve_image_name`] で、macOS のテストでも走る。
//!
//! ## 依存クレートを足さない方針
//!
//! `windows-sys` は入れず必要な関数だけ宣言する（`platform::locale` の
//! `GetUserPreferredUILanguages`、`platform::ime` の IMM32 と同じ。
//! 構造体レイアウトの転記ミスは `const _: () = assert!(size_of…)` と
//! 実機テストで捕まえる）。

use std::collections::{HashMap, HashSet};

/// プロセス 1 件のスナップショット（親子関係と名前だけ持つ）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcEntry {
    pub pid: u32,
    pub ppid: u32,
    /// 実行ファイル名（`node.exe`）。取得できなければ空
    pub name: String,
}

/// LISTEN 中の TCP エンドポイント（所有プロセス付き）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TcpListenEntry {
    pub port: u16,
    pub pid: u32,
}

/// 全プロセスのスナップショット。**取れなかった回も空**（[`snapshot_checked`] の lossy 版）。
///
/// 「居るものを列挙して絞る」用途（[`details_by_name`] / 子孫の探索）はこれでよい。
/// **「居ないこと」を根拠に消す / 撃つ判断には使わないこと**: 取得に失敗した回が
/// 「1 件も居ない」と同じ形になり、全 pid が残骸に見える（#1597）
pub fn snapshot() -> Vec<ProcEntry> {
    snapshot_checked().unwrap_or_default()
}

/// 全プロセスのスナップショット。**取得できなかったら `None`**（#1597）。
///
/// 区別するのは 2 つ:
///
/// - `Some(procs)` = 列挙できた。ここに載っていない pid は**居ない**
/// - `None` = 列挙そのものができなかった（Windows の Toolhelp 失敗 / そもそも
///   列挙の手段が無い OS）。**どの pid の生死も言えない**
///
/// **空の `Vec` では返さない**。呼び出したプロセス自身が必ず載るので
/// 「成功したが 0 件」という在籍表は在り得ず、0 件は失敗の別の顔でしかない。
///
/// 非 Windows は常に `None`（macOS の検査は `procinfo/macos.rs` の libproc 実装が
/// 個別の口で答え、在籍表としては返さない）。
/// OS に列挙の手段があるかは [`snapshot_supported`] で分かる
pub fn snapshot_checked() -> Option<Vec<ProcEntry>> {
    imp::snapshot_checked()
}

/// この OS に在籍の列挙があるか（#1597）。
///
/// `false` の OS では [`snapshot_checked`] が常に `None` を返すので、呼び出し側は
/// 「**列挙に失敗した**」と「**そもそも列挙しない**」を区別できる。前者は見送る側へ倒し、
/// 後者は pid ごとに [`crate::platform::process::pid_alive`] へ聞けばよい
pub const fn snapshot_supported() -> bool {
    cfg!(windows)
}

/// LISTEN 中の TCP エンドポイント全件（IPv4 + IPv6）。
/// 取得手段が無いプラットフォームでは空を返す
pub fn tcp_listeners() -> Vec<TcpListenEntry> {
    imp::tcp_listeners()
}

/// ループバック TCP 接続を**張った側**（クライアント側）のプロセス（#841）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoopbackPeer {
    /// 接続元プロセスの pid
    pub pid: u32,
    /// 接続元ソケットの所有ユーザー。**Windows は `None`**
    /// （この OS ではソケットの所有者を引く手段が無い = 呼び出し側は
    /// 「所有者ゲートを強制できない」と扱う）。macOS の nettop の口（#3010）は
    /// その pid の実効 uid（`PROC_PIDT_SHORTBSDINFO`）を入れる
    pub uid: Option<u32>,
    /// pid をどの口で引いたか（#3010。status と persist.log へ引き元の語だけを残す）
    pub via: PeerLookup,
}

/// 接続元の pid をどの口で引いたか（#3010）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeerLookup {
    /// OS のソケット表（macOS = `net.inet.tcp.pcblist_n` / Windows = `GetExtendedTcpTable`）
    SocketList,
    /// macOS の `/usr/bin/nettop`（NetworkStatistics）。ソケット表が呼び手自身のソケットしか
    /// 返さない環境（macOS 27 以降で確認された形）の落とし先（#3010）
    Nettop,
}

impl PeerLookup {
    /// ログ・JSON 用の安定した語
    pub fn code(&self) -> &'static str {
        match self {
            Self::SocketList => "socket_list",
            Self::Nettop => "nettop",
        }
    }
}

/// #3010 の A/B（`TAKO_3010_LEGACY=1`）。同一バイナリのまま修正前の形へ戻す:
/// ソケット表で接続元を引けなくても nettop へ落とさず（macOS 27 では root の tailscaled も
/// App Store 版の拡張も `peer_unresolved` になる）、App Store 版の拡張の名前
/// （`IPNExtension`）も tailscale デーモンとして数えない。**ゲートはこの 1 か所**で、
/// tako-control の名前の判定もここを読む
pub fn issue3010_legacy() -> bool {
    static LEGACY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *LEGACY.get_or_init(|| {
        matches!(
            std::env::var(ISSUE3010_LEGACY_ENV).ok().as_deref(),
            Some("1" | "true" | "on")
        )
    })
}

/// [`issue3010_legacy`] の env 名
pub const ISSUE3010_LEGACY_ENV: &str = "TAKO_3010_LEGACY";

/// #3010 の注入（**検証プロセスでだけ効く**）。`scoped-list` でソケット表を
/// 「呼び手自身のソケットだけを返す」形（macOS 27 の実測の形）にして、手元の古い macOS でも
/// 報告と同じ状況を作る。本番の GUI / daemon では読まない
pub const ISSUE3010_INJECT_ENV: &str = "TAKO_3010_INJECT";

/// ソケット表を呼び手自身のソケットだけに絞る注入が効いているか（#3010）
#[cfg(target_os = "macos")]
fn scoped_socket_list_injected() -> bool {
    crate::paths::is_verification_process()
        && std::env::var(ISSUE3010_INJECT_ENV).is_ok_and(|v| v == "scoped-list")
}

/// `127.0.0.1:peer_port -> 127.0.0.1:local_port` の接続を張った側のプロセスを引く（#841）。
///
/// remote デーモンは `tiny_http` 越しに接続元アドレス（= `peer_port`）しか受け取れない。
/// そこから**所有プロセス**まで辿れて初めて「この接続は tailscaled が張ったのか」を
/// 問える。取れなければ `None`（呼び出し側は**拒否側へ倒す**こと）。
///
/// **`lsof` / libproc の fd 走査では引けない**（実測 2026-09-12: 非 root から
/// root 所有 tailscaled の fd は 1 件も見えない）。macOS は `netstat -anv` と同じ
/// `net.inet.tcp.pcblist_n` sysctl を使う。macOS 26 までは所有者に関係なく全ソケットを返していた。
/// Windows は `GetExtendedTcpTable`（[`tcp_listeners`] と同じ表の非 LISTEN 行）。
///
/// **macOS 27 では `pcblist_n` が呼び手自身のソケットしか返さない**（#3010。ad-hoc 署名の tako から
/// 引くと root の tailscaled も同じユーザーの App Store 版の拡張も表に載らず、serve 経由の接続が
/// 全部 `peer_unresolved` になった）。表で引けなかったときは Apple 署名の `/usr/bin/nettop`
/// （NetworkStatistics の特権を持つ）へ落とし、同じ 4 つ組の持ち主の pid を引く
/// （[`resolve_loopback_peer`] の 1 実装）。nettop でも引けなければ `None` のまま = 拒否側
pub fn loopback_tcp_peer(peer_port: u16, local_port: u16) -> Option<LoopbackPeer> {
    if peer_port == 0 || local_port == 0 || peer_port == local_port {
        return None;
    }
    imp::loopback_tcp_peer(peer_port, local_port)
}

/// 接続元の引き方の順（#3010）: まずソケット表、引けなければ nettop。`legacy`（[`issue3010_legacy`]）は
/// 修正前の形 = 落とさない。どちらの口も「引けない = `None`」で、ここで信頼を作ることはない
/// （所有者と名前のゲートは呼び手の `local_endpoint::verify_peer` がこの後に必ず通す）
///
/// 純関数なので全 OS でコンパイルして単体テストを回す（呼ぶのは macOS の口だけ）
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn resolve_loopback_peer(
    socket_list: impl FnOnce() -> Option<LoopbackPeer>,
    nettop: impl FnOnce() -> Option<LoopbackPeer>,
    legacy: bool,
) -> Option<LoopbackPeer> {
    match socket_list() {
        Some(found) => Some(found),
        None if legacy => None,
        None => nettop(),
    }
}

/// 接続元の解決に使う nettop（#3010）。**絶対パスで起こす**（PATH に置かれた同名の偽物を
/// 起こさない。`/usr/bin` は SIP で守られている）
#[cfg(target_os = "macos")]
const NETTOP: &str = "/usr/bin/nettop";
/// 1 回分の採取（`-L 1`）・名前を引かない（`-n`）・TCP だけ（`-m tcp`）・ループバックだけ（`-t loopback`）・
/// 列は状態だけ（`-J state` = プロセスの行と接続の行を状態の欄の有無で見分ける）
#[cfg(target_os = "macos")]
const NETTOP_ARGS: [&str; 9] = [
    "-L", "1", "-n", "-m", "tcp", "-t", "loopback", "-J", "state",
];
/// nettop を待つ上限。実測は 10 ms 前後（2026-12-06・macOS 26.4）。越えたら引けない扱い = 拒否側
#[cfg(target_os = "macos")]
const NETTOP_BUDGET: std::time::Duration = std::time::Duration::from_secs(3);

/// nettop の出力（`-L 1 -n -m tcp -t loopback -J state`）から
/// `127.0.0.1:peer_port -> 127.0.0.1:local_port` を張った側の pid を引く純関数（#3010）。
///
/// 出力はプロセスの行 `<名前>.<pid>,,` の後ろにそのプロセスの接続の行
/// `tcp4 <手元>:<port><-><相手>:<port>,<状態>,` が続く形（実測 2026-12-06）。
/// **行の種類は状態の欄で見分ける**: プロセスの行は状態が空、接続の行は空でない。名前は
/// 利用者が付けられる（`,` も `<->` も入れられる）ので、行頭の語で見分けると名前で接続の行を
/// 装い、直前のプロセスの pid へ接続を付け替えられる。名前は右から読み、最後の `.` の後ろを pid とする。
///
/// 引けないときは `None`（呼び手は拒否側へ倒す）:
/// - 4 つ組が無い
/// - 4 つ組の直前に読めるプロセスの行が無い（持ち主の分からない行を信じない）
/// - 同じ 4 つ組が別の pid で 2 行ある（どちらか分からない）
/// - pid が 0
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn nettop_peer_pid(text: &str, peer_port: u16, local_port: u16) -> Option<u32> {
    let want = format!("tcp4 127.0.0.1:{peer_port}<->127.0.0.1:{local_port}");
    let mut owner: Option<u32> = None;
    let mut found: Option<u32> = None;
    for line in text.lines() {
        let fields: Vec<&str> = line.split(',').collect();
        // 末尾の 2 欄は「状態」と行末の空欄。接続の行だけ状態が入る
        let state = fields.len().checked_sub(2).map(|i| fields[i].trim());
        if state.is_none_or(str::is_empty) {
            owner = line
                .trim_end_matches(',')
                .rsplit_once('.')
                .and_then(|(_, pid)| pid.parse::<u32>().ok())
                .filter(|&pid| pid != 0);
            continue;
        }
        if fields[0] != want {
            continue;
        }
        let pid = owner?;
        match found {
            Some(prev) if prev != pid => return None,
            _ => found = Some(pid),
        }
    }
    found
}

/// 自プロセスの所有ユーザー。**Windows は `None`**（[`LoopbackPeer::uid`] と対）
pub fn current_uid() -> Option<u32> {
    imp::current_uid()
}

/// 実行中プロセスの実行ファイルの絶対パス。取れなければ `None`
/// （プロセスが既に居ない / 権限が無い / 取得手段が無いプラットフォーム）。
///
/// **返すのは「いまのファイル名」**: 実行中に実行ファイルが改名されたら
/// 改名後のパスを返す（モジュールの解説を参照。#936 の stale 検知が依っている）
pub fn image_path(pid: u32) -> Option<std::path::PathBuf> {
    imp::image_path(pid)
}

/// 実行ファイル名をどこから引いたか（#2773）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageNameSource {
    /// 実行ファイルのパス（[`image_path`]。Windows は `OpenProcess` + `QueryFullProcessImageNameW`）
    Image,
    /// 在籍表の名前（[`snapshot_checked`]。Windows は `PROCESSENTRY32W::szExeFile`）。
    /// `OpenProcess` で開けないプロセス（LocalSystem のサービスなど）の落とし先
    Roster,
}

impl ImageNameSource {
    /// 診断用の安定した語
    pub fn code(&self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Roster => "roster",
        }
    }
}

/// 実行中プロセスの実行ファイル名（パス抜き）と、その引き元（#2773）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageName {
    pub name: String,
    pub source: ImageNameSource,
}

/// 実行中プロセスの実行ファイル名（パス抜き）。取れなければ `None`（#2773）。
///
/// まず [`image_path`] で引き、**引けなければ在籍表の名前へ落とす**。Windows の
/// `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)` は非昇格のユーザーから LocalSystem の
/// サービス（tailscaled）を開けない見込みが高く、パスだけに頼ると正規の tailscaled を
/// 名乗れない。在籍表（Toolhelp）は権限に関係なく全プロセスの名前を返す。
///
/// 名前しか要らない呼び手（remote の接続元検証の名前ゲート）向け。パスが要る呼び手
/// （#936 の stale 検知 = 改名を反映する「いまのファイル名」が要る）は [`image_path`] を使う。
/// 在籍表の名前は起動時の名前で、改名を反映しないため。
/// 在籍表を持たない OS（[`snapshot_supported`] が `false`）は [`image_path`] と同じ結果になる
pub fn image_name(pid: u32) -> Option<ImageName> {
    resolve_image_name(pid, image_path(pid), snapshot_checked)
}

/// [`image_name`] の判定（純関数。OS に依らない。#2773）。
///
/// `opened` は [`image_path`] の結果（`None` = `OpenProcess` で開けなかった）。
/// 引けていればそれが正で、在籍表は**引けなかったときだけ**取る（取るのは重いので
/// `roster` は遅延で呼ぶ）。在籍表でも引けなければ `None`（呼び手は拒否側へ倒す）
pub fn resolve_image_name(
    pid: u32,
    opened: Option<std::path::PathBuf>,
    roster: impl FnOnce() -> Option<Vec<ProcEntry>>,
) -> Option<ImageName> {
    if let Some(path) = opened {
        return Some(ImageName {
            name: path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            source: ImageNameSource::Image,
        });
    }
    let table = roster()?;
    let entry = table.iter().find(|e| e.pid == pid)?;
    let raw = entry.name.trim();
    let name = raw.rsplit(['/', '\\']).next().unwrap_or(raw).trim();
    (!name.is_empty()).then(|| ImageName {
        name: name.to_string(),
        source: ImageNameSource::Roster,
    })
}

/// プロセスの祖先の 1 段（#2533）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ancestor {
    pub pid: u32,
    /// 起動時の名前（macOS は argv[0] の名前部分・Windows は在籍表の実行ファイル名・無ければ実行ファイル名）。
    /// パスは持たない。取れなければ空
    pub name: String,
}

/// `pid` の親から上へ、近い順に最大 `depth` 段の祖先（#2533）。
///
/// 「誰がこのプロセスを起こしたか」を記録へ残す材料（remote daemon の停止・起動を頼んだ
/// `tako` を、それを打ったシェル・スクリプト・エージェントまで後から名指す）。
/// 名前だけでパスは返さない（記録へホームパスを撒かない）。
/// 親を引けない段（既に居ない / 取得手段が無い OS）・pid 0 / 1・循環で止まる
pub fn ancestry(pid: u32, depth: usize) -> Vec<Ancestor> {
    // Windows は 1 回の在籍表で辿る（段ごとに Toolhelp を取り直さない）。
    // unix は段ごとに libproc / procfs へ聞く（在籍表を持たない = `None`）
    let table = snapshot_checked();
    let entry = |p: u32| table.as_ref().and_then(|t| t.iter().find(|e| e.pid == p));
    walk_ancestry(
        pid,
        depth,
        |p| entry(p).map(|e| e.ppid).or_else(|| imp::parent_pid(p)),
        // 名前は起動時の名前を先に引く（macOS は argv[0]。claude のように実体が `versions/<版>` に
        // ある実行ファイルを、実体のパスの名前（`2.1.301`）ではなく `claude` と読めるように）
        |p| {
            imp::short_name(p)
                .filter(|n| !n.is_empty())
                .or_else(|| entry(p).map(|e| e.name.clone()))
                .or_else(|| {
                    image_path(p)
                        .and_then(|path| path.file_name().map(|n| n.to_string_lossy().into_owned()))
                })
                .unwrap_or_default()
        },
    )
}

/// `pid` の親から上へ、近い順に最大 `depth` 段の祖先の pid だけ（#2559）。
///
/// [`ancestry`] と同じ辿り方で名前を引かない（argv を読まない分軽い）。`tako mod report` が
/// 報告ごとに送り、GUI が送り主がペインの中かを見分ける材料（`claude_mod::report_origin`）
pub fn ancestor_pids(pid: u32, depth: usize) -> Vec<u32> {
    let table = snapshot_checked();
    let entry = |p: u32| table.as_ref().and_then(|t| t.iter().find(|e| e.pid == p));
    walk_ancestry(
        pid,
        depth,
        |p| entry(p).map(|e| e.ppid).or_else(|| imp::parent_pid(p)),
        |_| String::new(),
    )
    .into_iter()
    .map(|a| a.pid)
    .collect()
}

/// [`ancestry`] の辿り方（純関数。親と名前の引き方を差し替えてテストする）
fn walk_ancestry(
    pid: u32,
    depth: usize,
    parent_of: impl Fn(u32) -> Option<u32>,
    name_of: impl Fn(u32) -> String,
) -> Vec<Ancestor> {
    let mut out = Vec::new();
    let mut seen = HashSet::from([pid]);
    let mut cur = pid;
    while out.len() < depth {
        let Some(parent) = parent_of(cur) else {
            break;
        };
        // 0 = 親なし（Windows の System Idle・引けなかった値）。pid の再利用で輪になっても止まる
        if parent == 0 || !seen.insert(parent) {
            break;
        }
        out.push(Ancestor {
            pid: parent,
            name: name_of(parent),
        });
        // 1（launchd / init）より上は無い
        if parent == 1 {
            break;
        }
        cur = parent;
    }
    out
}

/// プロセス 1 件の**コマンドラインつき**スナップショット（#1282）。
///
/// [`ProcEntry`] は名前と親子だけを持つ。器（tmux / psmux）を名前付きパイプ越しに
/// 見分けるには **`-L <ソケット名>` が載っているコマンドライン**が要るので、
/// 必要になる場面だけこちらを使う（全プロセスぶん引くと重い）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcDetail {
    pub pid: u32,
    /// 実行ファイル名（`tmux.exe`）
    pub name: String,
    /// 起動時のコマンドライン全体。読めなければ `None`
    /// （権限が無い / 既に居ない / 取得手段が無いプラットフォーム）
    pub command_line: Option<String>,
    /// 起動時刻（UNIX 秒）。読めなければ `None`
    pub started_unix: Option<u64>,
}

/// 実行中プロセスのコマンドライン全体。取れなければ `None`。
///
/// Windows は `NtQueryInformationProcess(ProcessCommandLineInformation)`。
/// **`PROCESS_QUERY_LIMITED_INFORMATION` だけで読める**ので、PEB を
/// `ReadProcessMemory` で辿る古い手口（bit 幅を跨ぐと壊れる）は使わない。
/// Windows 8.1 以降で使える（tako の下限は 10.0.17763 = #965 の動作要件）。
///
/// unix には「他プロセスのコマンドラインを引く」用途がまだ無いので `None`
/// （器の列挙はソケットファイル走査で足りる = [`crate::tmux_cleanup`]）
pub fn command_line(pid: u32) -> Option<String> {
    imp::command_line(pid)
}

/// 実行中プロセスの起動時刻（UNIX 秒）。取れなければ `None`。
///
/// **pid の再利用を見分ける材料**（#1282: 所有者が死んだ後に別プロセスが
/// 同じ pid を取っていないかを、器の起動時刻と突き合わせて確かめる /
/// #1296: 使い捨て dir より後に始まったプロセスはその dir の持ち主ではない）。
///
/// Windows は `GetProcessTimes` の生成時刻、macOS は libproc
/// （`proc_pidinfo(PROC_PIDTBSDINFO)` の `pbi_start_tvsec`）。
/// **それ以外の unix は `None`**（材料が無いときは呼び出し側が見送る側へ倒れる）
///
/// **起動時刻が読めることは生きている証拠にならない**（#2284）。Windows は終了済みでも
/// プロセスオブジェクトが残る間は読める。生存の材料にするなら
/// [`crate::platform::process::live_start_time_unix`] を通す
pub fn start_time_unix(pid: u32) -> Option<u64> {
    imp::start_time_unix(pid)
        .or_else(|| injected_lingering(pid).then(now_unix_secs))
        .or_else(|| injected_reuse(pid).then(now_unix_secs))
}

/// プロセスオブジェクトの終了コード（#2275）。開けない / 問い合わせに失敗したら `None`。
///
/// Windows は `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)` + `GetExitCodeProcess`。
/// 走っている間は `STILL_ACTIVE`（259）が返る。**終了済みでも誰かがハンドルを持つ間は
/// プロセスオブジェクトと pid が残る**（`ExitProcess` の仕様）ので、開けたことは
/// 生きている証拠にならない。読み方は [`crate::platform::process::alive_unless_exited`] が持つ。
///
/// unix は `None`（生死は `kill(pid, 0)` が答える）
pub fn exit_code(pid: u32) -> Option<u32> {
    imp::exit_code(pid)
        .or_else(|| injected_lingering(pid).then_some(0))
        .or_else(|| injected_reuse(pid).then_some(crate::platform::process::STILL_ACTIVE))
}

/// #2284 の注入: **テストプロセスでだけ**、OS が「居ない」と答えた pid を
/// 「終了済みなのにプロセスオブジェクトが残っている」（Windows で誰かがハンドルを持つ間の状態）に見せる
/// （`TAKO_2284_INJECT_LINGERING=1`）。[`start_time_unix`] はいまの時刻を、[`exit_code`] は 0 を返す。
///
/// Windows CI の `platform::lid::tests::実プロセスの生死を引ける` の間欠（看取った pid を
/// `Owner::Alive` と読む）を macOS で再現する。負荷は生成しない。製品のバイナリでは
/// [`crate::paths::is_test_process`] で無視する
pub const ENV_INJECT_2284: &str = "TAKO_2284_INJECT_LINGERING";

fn injected_lingering(pid: u32) -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let on = *ON.get_or_init(|| std::env::var(ENV_INJECT_2284).is_ok_and(|v| v.trim() == "1"));
    // pid として使われない値は「残ったオブジェクト」にもしない。起動時刻を引けない OS
    // （macOS 以外の unix）は「読めない = 居ない」と言えないので効かせない
    on && cfg!(any(windows, target_os = "macos"))
        && pid != 0
        && pid <= i32::MAX as u32
        && crate::paths::is_test_process()
        && imp::start_time_unix(pid).is_none()
}

/// #2284 の注入（10/24 の再発の経路）: **テストプロセスでだけ**、看取りを確かめた pid
/// （[`crate::platform::process::wait_gone`] が居なくなったと答えた pid）を、押さえ
/// （[`crate::platform::process::ReapedChild`]）が無く OS もその pid のプロセスを持っていないなら、
/// **同じ pid を取った別のプロセス**に見せる（`TAKO_2284_INJECT_REUSE=1`）。
/// [`start_time_unix`] はいまの時刻を、[`exit_code`] は `STILL_ACTIVE` を、
/// [`crate::platform::process::pid_alive`] は「居る」を返す。
///
/// Windows は看取った子のハンドルがすべて閉じた時点で pid を解放し、直後に起こされた
/// 別のプロセスへ再利用しうる。Windows CI の `platform::lid::tests::実プロセスの生死を引ける` は
/// 看取った子（`Child`）を drop してから生死を読んでいたので、その間に pid を取った
/// 別プロセスの生存（起動時刻 = 看取りと同じ秒）を `Owner::Alive` と読んで落ちた。
/// その状態を macOS でも毎回作る。「ハンドルが残る間はプロセスオブジェクトと pid が残る」
/// （Windows の仕様）は押さえの台帳で写す。負荷は生成しない。製品のバイナリでは
/// [`crate::paths::is_test_process`] で無視する
pub const ENV_INJECT_2284_REUSE: &str = "TAKO_2284_INJECT_REUSE";

/// [`ENV_INJECT_2284_REUSE`] の台帳（看取りを確かめた pid と、pid ごとの押さえの数）
#[derive(Default)]
struct ReuseBook {
    gone: HashSet<u32>,
    pinned: HashMap<u32, usize>,
}

/// 注入が効くときだけ台帳を返す
fn reuse_book() -> Option<std::sync::MutexGuard<'static, ReuseBook>> {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let on =
        *ON.get_or_init(|| std::env::var(ENV_INJECT_2284_REUSE).is_ok_and(|v| v.trim() == "1"));
    // 起動時刻を引けない OS（macOS 以外の unix）は「OS が持っていない」と言えないので効かせない
    if !(on && cfg!(any(windows, target_os = "macos")) && crate::paths::is_test_process()) {
        return None;
    }
    static BOOK: std::sync::OnceLock<std::sync::Mutex<ReuseBook>> = std::sync::OnceLock::new();
    Some(
        BOOK.get_or_init(Default::default)
            .lock()
            .unwrap_or_else(|p| p.into_inner()),
    )
}

/// 看取りを確かめた pid を [`ENV_INJECT_2284_REUSE`] の台帳へ載せる（注入が無ければ何もしない）
pub(crate) fn note_reaped_gone(pid: u32) {
    if let Some(mut book) = reuse_book() {
        book.gone.insert(pid);
    }
}

/// [`ENV_INJECT_2284_REUSE`] の押さえを 1 つ足す（`held`）/ 外す（注入が無ければ何もしない）
pub(crate) fn pin_against_reuse(pid: u32, held: bool) {
    let Some(mut book) = reuse_book() else {
        return;
    };
    let n = book.pinned.entry(pid).or_default();
    *n = if held { *n + 1 } else { n.saturating_sub(1) };
}

/// [`ENV_INJECT_2284_REUSE`] で「別のプロセスが取った」と見せる pid か
pub(crate) fn injected_reuse(pid: u32) -> bool {
    let Some(book) = reuse_book() else {
        return false;
    };
    pid != 0
        && pid <= i32::MAX as u32
        && book.gone.contains(&pid)
        && book.pinned.get(&pid).copied().unwrap_or(0) == 0
        && imp::start_time_unix(pid).is_none()
}

fn now_unix_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// 名前（拡張子と大文字小文字を無視）が `names` のいずれかに一致するプロセスの詳細。
///
/// 取得手段が無いプラットフォームでは空を返す
/// （呼び出し側は「見つからない」= 何もしない側へ倒すこと）
pub fn details_by_name(names: &[&str]) -> Vec<ProcDetail> {
    let wanted: HashSet<String> = names.iter().map(|n| stem_of(n)).collect();
    snapshot()
        .into_iter()
        .filter(|p| wanted.contains(&stem_of(&p.name)))
        .map(|p| ProcDetail {
            command_line: command_line(p.pid),
            started_unix: start_time_unix(p.pid),
            pid: p.pid,
            name: p.name,
        })
        .collect()
}

/// 記録しておいた正体（照合の期待値。#1616）。
///
/// 「起動したときにこう記録した」側の値で、`None` の欄はその材料では照合しない。
/// 記録が無いことは**一致の証拠にはならない**（[`judge_identity`] は材料が
/// 1 つも無ければ `Unknown` を返す）
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ExpectedProcess<'a> {
    /// 記録した実行ファイルのパス。比較は**名前だけ**（拡張子と大文字小文字は無視）
    pub exe: Option<&'a str>,
    /// 記録した起動時刻（UNIX 秒）
    pub start_time_unix: Option<u64>,
}

/// いま OS から引けた正体の材料（#1616）。
///
/// 引けなかった欄は `None`。**「取れない」と「違う」を混ぜない**ための型で、
/// 取れないものは判定の材料から外れる（[`judge_identity`]）
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ObservedProcess {
    /// 起動時のコマンドライン全体（[`command_line`]）
    pub command_line: Option<String>,
    /// 実行ファイルの絶対パス（[`image_path`]）
    pub image_path: Option<std::path::PathBuf>,
    /// 起動時刻（UNIX 秒。[`start_time_unix`]）
    pub start_time_unix: Option<u64>,
}

/// 正体照合の結論（#1616）。
///
/// **`Unknown` は `Confirmed` の側へ倒さない**。「確認できなかった」は
/// 「本物だった」ではないので、撃つ・消すといった不可逆な操作は `Confirmed`
/// のときだけ行う（[`IdentityVerdict::confirmed`]）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdentityVerdict {
    /// 引けた材料がすべて記録と一致した
    Confirmed,
    /// 引けた材料のどれかが記録と食い違った = 別のプロセス（pid の再利用）
    Mismatch,
    /// 材料が 1 つも引けなかった = 確認できない（権限が無い / 既に居ない）
    Unknown,
}

impl IdentityVerdict {
    /// 不可逆な操作へ進んでよいか。**`Unknown` は false**（確認できない相手は触らない）
    pub fn confirmed(self) -> bool {
        matches!(self, Self::Confirmed)
    }
}

/// 起動時刻の照合で、記録より**後ろ**へ許す差（秒）。
///
/// 時計の粒度（`ps` の etime は秒単位）と丸めの分だけ。記録より**前**へは
/// 上限を置かない（[`started_before_record`]。#2466）
pub const START_TIME_SLACK_SECS: u64 = 5;

/// 「いまこの pid を持つプロセスは、記録を書いた本人か」を起動時刻で決める（#2466。純関数）。
///
/// 記録（PID ファイルの起動時刻）は**本人が生きている間に**自分の pid と一緒に書く。
/// なので記録より前から同じ pid で生きている相手は本人しかあり得ない（同じ pid を持つ
/// 2 つのプロセスは同時に居られない）。pid を再利用した別のプロセスは、本人が死んだ後 =
/// 記録より後に起動している。**判定は片側**: 記録 + [`START_TIME_SLACK_SECS`] より後に
/// 起動していれば別物、それ以前ならどれだけ前でも本人。
///
/// #2466 以前は両側 ±5 秒で比べていた。記録を書くのは起動の後（remote daemon は
/// tailscale の serve を張り終えてから）なので、起動直後の tailscale が遅いと間が 5 秒を
/// 超え、**本物の daemon を「pid の再利用」と判定して** `tako remote stop` が止められなかった
/// （実測: 起動 → 記録が 8 秒の daemon で再現）
pub fn started_before_record(actual_start_unix: u64, recorded_unix: u64) -> bool {
    actual_start_unix <= recorded_unix.saturating_add(START_TIME_SLACK_SECS)
}

/// その pid の正体の材料を OS から引く（#1616）。
///
/// 個々の材料の可否はプラットフォームで違う（[`command_line`] は unix では
/// `None`、[`start_time_unix`] は macOS / Windows のみ）。**呼び出し側は
/// どの材料が取れるかを知らなくてよい** = OS 分岐を持たずに [`judge_identity`] へ渡せる
pub fn observe_identity(pid: u32) -> ObservedProcess {
    ObservedProcess {
        command_line: command_line(pid),
        image_path: image_path(pid),
        start_time_unix: start_time_unix(pid),
    }
}

/// 記録しておいた正体と、いま OS から引けた材料を突き合わせる（#1616。純関数）。
///
/// `is_expected_command_line` は「このコマンドラインは探している相手か」を決める規則。
/// 規則そのものは呼び出し側の知識（`tako remote serve` かどうか等）なので渡してもらう。
///
/// 判定は**引けた材料だけ**で行う。1 つでも食い違えば `Mismatch`、
/// 1 つも引けなければ `Unknown`（= 確認できない）。
/// 実行ファイルは**名前だけ**で比べる: symlink 越しの起動・`versions/<版>` 実体・
/// 8.3 短縮名で同じプロセスが別のパスに見えるため（名前が変われば別のプロセス）
pub fn judge_identity(
    observed: &ObservedProcess,
    expected: ExpectedProcess<'_>,
    is_expected_command_line: impl Fn(&str) -> bool,
) -> IdentityVerdict {
    let mut materials = 0usize;
    if let Some(cmd) = observed.command_line.as_deref() {
        if !is_expected_command_line(cmd) {
            return IdentityVerdict::Mismatch;
        }
        materials += 1;
    }
    if let (Some(recorded), Some(actual)) = (expected.exe, observed.image_path.as_deref()) {
        if stem_of(recorded) != stem_of(&actual.to_string_lossy()) {
            return IdentityVerdict::Mismatch;
        }
        materials += 1;
    }
    if let (Some(recorded), Some(actual)) = (expected.start_time_unix, observed.start_time_unix) {
        // 照合の規則は 1 実装（unix の ps 経路と共有する。#2466）
        if !started_before_record(actual, recorded) {
            return IdentityVerdict::Mismatch;
        }
        materials += 1;
    }
    if materials == 0 {
        IdentityVerdict::Unknown
    } else {
        IdentityVerdict::Confirmed
    }
}

/// `root` とその子孫の pid 集合（`root` 自身を含む）。
///
/// 純粋関数なので **macOS 上でもテストできる**。Windows の ppid は
/// 「親が先に死んで pid が再利用された」場合に無関係なプロセスを指しうるため、
/// 訪問済み集合で循環を止める（無限ループにしない）。
///
/// `root = 0`（System Idle Process）は親を持たないシステムプロセス群の入口に
/// なってしまうので辿らない。ペインの子 pid が 0 になることは無い
pub fn descendants_of(procs: &[ProcEntry], root: u32) -> HashSet<u32> {
    if root == 0 {
        return HashSet::from([0]);
    }
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for p in procs {
        // 自分が自分の親になっている行（壊れた ppid）は「自分の子」にしない
        if p.ppid != p.pid {
            children.entry(p.ppid).or_default().push(p.pid);
        }
    }
    let mut found: HashSet<u32> = HashSet::new();
    found.insert(root);
    let mut stack = vec![root];
    while let Some(pid) = stack.pop() {
        let Some(kids) = children.get(&pid) else {
            continue;
        };
        for &kid in kids {
            if found.insert(kid) {
                stack.push(kid);
            }
        }
    }
    found
}

/// 実行ファイル名から拡張子と大文字小文字を落とした比較用の語
fn stem_of(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    // Windows のファイル名は大文字小文字を区別しないので、**先に**畳んでから
    // 拡張子を落とす（`.Exe` のような混在も同じ語になる）
    let lower = base.to_ascii_lowercase();
    lower.strip_suffix(".exe").unwrap_or(&lower).to_string()
}

/// tako 自身の実行ファイル名（GUI と CLI）
const TAKO_NAMES: [&str; 2] = ["tako", "tako-app"];
/// エージェント CLI の実行ファイル名
const AGENT_NAMES: [&str; 3] = ["claude", "codex", "agy"];

/// **tako 自身の直接の子として動いているエージェント CLI** を洗い出す（#1129）。
///
/// tako がエージェントを起こす設計上の経路は必ず**ペインのシェル**を通る
/// （`queue_command_flow` / `Request::Send`）ので、正しい親子は
/// `シェル → claude` になる。`tako → claude` は「tako が自分の子として起こして
/// 待っている」形で、`tako setup` の認証段が起こしていた
/// `claude auth login`（ブラウザ操作待ち = 自分では終わらない）と
/// setup エージェントがこれに当たる。
///
/// この形の子は **tako が死んでも回収されない**。Windows は子プロセスの終了要求
/// （#1067 の境界 B5）が未実装で、ペイン close も隔離インスタンスの終了も
/// 孫を回収しないため、実機では 1 日で 46 本まで積み上がり CPU が 100% に
/// 張り付いた（#1129 の採取）。
///
/// **直接の親だけ**を見る。祖先を辿ると、器を持たない構成（`TAKO_BACKEND=none`）で
/// ペインのシェルが `tako-app` の子になるため、シェルから正しく起動した
/// エージェントまで拾ってしまう。
///
/// 返すのは `(エージェントの pid, 親の tako の pid)`。純粋関数なので
/// **macOS 上から Windows の名前（`claude.exe` / `tako.exe`）も検査できる**
pub fn agent_children_of_tako(procs: &[ProcEntry]) -> Vec<(u32, u32)> {
    let takos: HashSet<u32> = procs
        .iter()
        .filter(|p| TAKO_NAMES.contains(&stem_of(&p.name).as_str()))
        .map(|p| p.pid)
        .collect();
    let mut found: Vec<(u32, u32)> = procs
        .iter()
        // 自分が自分の親になっている行（壊れた ppid）は親子と見なさない
        .filter(|p| p.ppid != p.pid)
        .filter(|p| AGENT_NAMES.contains(&stem_of(&p.name).as_str()))
        .filter(|p| takos.contains(&p.ppid))
        .map(|p| (p.pid, p.ppid))
        .collect();
    found.sort_unstable();
    found
}

/// [`agent_children_of_tako`] を **`roots` の子孫に限る**版（#1129）。
///
/// `tako → claude` は**本番でも正当に存在する**（#391 の setup 対話エージェントは
/// `tako setup` が自分の子として起こして待つ形）。だから機械全体で見ると、人が
/// `tako setup` を開いているだけで検査が落ちる（開発機で実測: 本番の
/// `tako(17296) → claude(20014)` が居た）。検査したいインスタンスのペイン配下へ絞る。
///
/// `roots` にはペインのプロセスを渡す。器つきならペインのシェルは器の子なので
/// 器のペイン一覧（`pane_pids_all`）から、器なしなら PTY の直接の子
/// （`TerminalSession::child_pid`）から採る（両方の構成を覆う）
pub fn agent_children_of_tako_under(procs: &[ProcEntry], roots: &[u32]) -> Vec<(u32, u32)> {
    let mut scope: HashSet<u32> = HashSet::new();
    for &root in roots {
        scope.extend(descendants_of(procs, root));
    }
    agent_children_of_tako(procs)
        .into_iter()
        .filter(|(_, parent)| scope.contains(parent))
        .collect()
}

/// **GUI（`tako-app`）として動いているプロセス**の pid（`self_pid` は除く）。
///
/// 除外が要るのは、この数えを使う `tako tmux cleanup --servers` が
/// **GUI プロセスの中で実行される**（CLI は IPC で GUI へ投げる）ため。
/// 自分を数えると「生きた tako-app が居る」が常に真になり、回収が永久に見送られる。
///
/// CLI（`tako`）も含めない: コマンドを投げた CLI 自身が数えられてしまう（#1282）
pub fn live_tako_app_pids(procs: &[ProcEntry], self_pid: u32) -> Vec<u32> {
    let mut out: Vec<u32> = procs
        .iter()
        .filter(|p| stem_of(&p.name) == "tako-app")
        .map(|p| p.pid)
        .filter(|&pid| pid != self_pid)
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// エージェント CLI として動いているプロセスの件数（診断用。親子は問わない）
pub fn agent_process_count(procs: &[ProcEntry]) -> usize {
    procs
        .iter()
        .filter(|p| AGENT_NAMES.contains(&stem_of(&p.name).as_str()))
        .count()
}

// ---------------------------------------------------------------------------
// listen ポート検知とプロセス検査（FR-2.4.2。#2856 で `ports.rs` から移設）
//
// ペイン配下のプロセスが LISTEN している TCP ポートを列挙する。「ペイン配下」の決め方は
// OS で違う: macOS は**制御端末（tty）の一致**（`macos.rs` の libproc）、Windows（#524）は
// tty の概念が無いため **根のプロセスの子孫**（根は器のペインなら器の中のシェル = #2935、
// 器なしなら PTY 直下の子。ポートの列挙は `GetExtendedTcpTable`、
// 親子関係と名前は Toolhelp32 スナップショット = 下の `imp` の Windows の腕）。Linux は未対応で空を返す。
//
// **ペインを指すキーはプラットフォームで実体が違う**（macOS = 制御端末の rdev、
// Windows = 根の pid）。呼び出し側に `cfg` を書かせないため、キーの作成は
// `pane_key()` に閉じ込め、以後は不透明な `u64` として扱う。
//
// 公開の名前は `crate::ports` が re-export している（呼び出し側の綴り `ports::scan` 等はそのまま）。

#[cfg(target_os = "macos")]
mod macos;

// 実装の選択: macOS の腕は `macos.rs`、Windows / その他の腕はこの下に並ぶ
#[cfg(target_os = "macos")]
pub use macos::{
    is_live_tako_app, listening_ports_of_pid, other_tako_pids, process_env_vars, process_table,
    scan,
};
// 境界の内側（`platform::resources` の走査）と tako-core のテストが使う libproc の口（#1993）
#[cfg(target_os = "macos")]
pub(crate) use macos::{argv_and_env, list_pids, procargs_buffer_len, short_info};

/// 検知した listen ポート（提案チップ FR-2.4.3 と list 公開 FR-2.5.1 の素材）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListenPort {
    pub port: u16,
    pub pid: i32,
    /// プロセス名（`proc_name`。取得できなければ空文字）
    pub process: String,
}

/// tty デバイス名（`/dev/ttysNNN`）→ rdev。tty とプロセスの突き合わせキーに使う
#[cfg(unix)]
pub fn tty_rdev(tty_name: &str) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(tty_name).ok().map(|m| m.rdev())
}

/// Windows に tty の概念は無い（ペインの特定は `pane_key` が根の pid で行う）
#[cfg(not(unix))]
pub fn tty_rdev(_tty_name: &str) -> Option<u64> {
    None
}

/// #2935 の A/B（`TAKO_2935_LEGACY=1`）。同一バイナリのまま、Windows のポート検知のキーの根を
/// 修正前の PTY 直下の子（器のペインでは器のクライアント）へ戻す。**ゲートはこの 1 か所**
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn issue2935_legacy() -> bool {
    static LEGACY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *LEGACY.get_or_init(|| {
        matches!(
            std::env::var("TAKO_2935_LEGACY").ok().as_deref(),
            Some("1" | "true" | "on")
        )
    })
}

/// ペイン配下を指すスキャンキーを作る（#524 / #2935）。
///
/// 中身の意味はプラットフォームで違い、**呼び出し側は解釈してはいけない**:
/// macOS は制御端末の rdev（器のペインは UI 層が器のペインの tty へ差し替え済み）、
/// Windows は子孫を集める根の pid（[`pid_tree_root`]）。
/// `scan()` へ渡すキーはここでしか作らない。
///
/// `container_shell_pid` は器の中のシェルの pid（`TerminalSession::container_shell_pid`。
/// 器なし・まだ聞けていない間は `None`）。macOS は tty の側で器を辿れているので使わない。
///
/// どの材料も取れなければ `None`（そのペインはスキャン対象から外れるだけ）
pub fn pane_key(
    tty_name: Option<&str>,
    child_pid: Option<u32>,
    container_shell_pid: Option<u32>,
) -> Option<u64> {
    // 実装選択は `let` への cfg で行う。`return` で書くと、有効な分岐が末尾に
    // 来ないぶん clippy の `needless_return` に当たる（macOS の `-D warnings` が落ちる）
    #[cfg(target_os = "macos")]
    let key = {
        let _ = (child_pid, container_shell_pid);
        tty_name.and_then(tty_rdev)
    };
    #[cfg(windows)]
    let key = {
        let _ = tty_name;
        pid_tree_root(child_pid, container_shell_pid, issue2935_legacy())
    };
    #[cfg(not(any(target_os = "macos", windows)))]
    let key = {
        let _ = (tty_name, child_pid, container_shell_pid);
        None
    };
    key
}

/// 子孫で「ペイン配下」を決める OS（Windows）のキーの根（純関数。#524 / #2935）。
///
/// **器の中のシェルが分かっていればそれを根にする**。psmux は器のサーバーを最初の
/// クライアントの子として起こすので、tako を起こし直して器へ再 attach したペインでは、
/// サーバーが死んだ旧クライアントの子のまま残り、新しいクライアント（= PTY 直下の子）は
/// 子を持たない。PTY 直下の子を根にすると、そのペインの dev サーバーはどのキーの子孫にも
/// 入らない（#2935 の症状）。新しく立てたペインでも器の中のシェルはクライアントの子孫
/// なので、根を寄せても拾うものは変わらない（器のサーバー自身の LISTEN は
/// [`group_by_root`] が落とす = #724。シェルを根にすればそもそも子孫に入らない）。
///
/// 器なしのペイン・器へまだ聞けていない間・`legacy`（`TAKO_2935_LEGACY=1`）は
/// PTY 直下の子を根にする（#2935 の前と同じ）。
///
/// pid 0 は System Idle Process。ペインの子として返ることは無いが、万一 0 が来たら
/// 全プロセスを配下と誤認しかねないので弾く（0 の器のシェルは無いものとして扱う）
#[cfg_attr(not(windows), allow(dead_code))]
fn pid_tree_root(
    child_pid: Option<u32>,
    container_shell_pid: Option<u32>,
    legacy: bool,
) -> Option<u64> {
    let container = container_shell_pid
        .filter(|_| !legacy)
        .filter(|&pid| pid != 0);
    container
        .or(child_pid.filter(|&pid| pid != 0))
        .map(u64::from)
}

/// Windows 版（#524）。キーは根の pid（[`pid_tree_root`]）で、その**子孫**が LISTEN している
/// TCP ポートを集める。プロセス一覧と TCP テーブルはキーの数によらず 1 回ずつしか
/// 取らない（3 秒毎に走るため、ペイン数に比例して重くしない）
#[cfg(windows)]
pub fn scan(keys: &[u64]) -> HashMap<u64, Vec<ListenPort>> {
    if keys.is_empty() {
        return HashMap::new();
    }
    let procs = crate::platform::procinfo::snapshot();
    let listeners = crate::platform::procinfo::tcp_listeners();
    group_by_root(&procs, &listeners, keys)
}

#[cfg(not(any(target_os = "macos", windows)))]
pub fn scan(_keys: &[u64]) -> HashMap<u64, Vec<ListenPort>> {
    HashMap::new()
}

/// スキャン結果の組み立て（純粋関数）。プロセス一覧・LISTEN 一覧・キー群から
/// キー → ポート一覧を作る。**Windows 実機が無くてもテストできる**ように
/// `cfg` の外に出してある（`platform::locale` の parse 関数と同じ方針）
///
/// ## 器（psmux）自身の LISTEN を落とす（#724）
///
/// psmux はクライアント↔サーバー間の IPC に **TCP ループバック**を使い、
/// サーバーを**クライアントの子プロセス**として 1 セッションに 1 個起動する。
/// クライアント = ペインの PTY 直下の子なので、根がクライアントのとき（器のシェルを
/// まだ聞けていない間・`TAKO_2935_LEGACY=1`。[`pid_tree_root`]）、新しく立てた器つきの
/// ペインは**例外なく** 1 個の偽 listen ポートを持つことになる。
///
/// そこで所有プロセスが器そのものなら結果から落とす。**子孫の走査自体は止めない**
/// （器の下で動いている本物の dev サーバーは引き続き拾いたいため）
#[cfg_attr(not(windows), allow(dead_code))]
fn group_by_root(
    procs: &[crate::platform::procinfo::ProcEntry],
    listeners: &[crate::platform::procinfo::TcpListenEntry],
    roots: &[u64],
) -> HashMap<u64, Vec<ListenPort>> {
    let names: HashMap<u32, &str> = procs.iter().map(|p| (p.pid, p.name.as_str())).collect();
    let mut result: HashMap<u64, Vec<ListenPort>> = HashMap::new();
    for &root in roots {
        let Ok(root_pid) = u32::try_from(root) else {
            continue;
        };
        let family = crate::platform::procinfo::descendants_of(procs, root_pid);
        let mut ports: Vec<ListenPort> = listeners
            .iter()
            .filter(|e| family.contains(&e.pid))
            // 名前が取れないものは器と断定できないので落とさない（従来どおり報告する）
            .filter(|e| {
                !names
                    .get(&e.pid)
                    .is_some_and(|name| crate::backend::is_plumbing_process(name))
            })
            .map(|e| ListenPort {
                port: e.port,
                // 実在の Windows pid は i32 に収まる（4 の倍数で 2^31 未満）
                pid: e.pid as i32,
                process: names.get(&e.pid).copied().unwrap_or_default().to_string(),
            })
            .collect();
        if ports.is_empty() {
            continue;
        }
        // macOS 実装と同じ整形: ポート昇順・同一ポートは 1 件（IPv4 / IPv6 の重複を畳む）
        ports.sort_by_key(|p| p.port);
        ports.dedup_by_key(|p| p.port);
        result.insert(root, ports);
    }
    result
}

/// Windows 版（#524）。`pid` **自身**が LISTEN している TCP ポートを列挙する
/// （子孫は含めない。macOS 版と同じ粒度）
#[cfg(windows)]
pub fn listening_ports_of_pid(pid: i32) -> Vec<ListenPort> {
    let Ok(pid) = u32::try_from(pid) else {
        return Vec::new();
    };
    let listeners = crate::platform::procinfo::tcp_listeners();
    let mut ports: Vec<u16> = listeners
        .iter()
        .filter(|e| e.pid == pid)
        .map(|e| e.port)
        .collect();
    ports.sort_unstable();
    ports.dedup();
    if ports.is_empty() {
        return Vec::new();
    }
    let name = crate::platform::procinfo::snapshot()
        .into_iter()
        .find(|p| p.pid == pid)
        .map(|p| p.name)
        .unwrap_or_default();
    ports
        .into_iter()
        .map(|port| ListenPort {
            port,
            pid: pid as i32,
            process: name.clone(),
        })
        .collect()
}

/// 検査手段を持たないプラットフォーム（Linux）
#[cfg(not(any(target_os = "macos", windows)))]
pub fn listening_ports_of_pid(_pid: i32) -> Vec<ListenPort> {
    Vec::new()
}

/// 非 macOS はプロセス名の取得手段が未整備のため空（多重起動ガードは効かない = 従来挙動）
#[cfg(not(target_os = "macos"))]
pub fn other_tako_pids() -> Vec<u32> {
    Vec::new()
}

/// 自分以外の `tako-app` プロセスが生きているか（二重起動ガード用）
pub fn other_tako_running() -> bool {
    !other_tako_pids().is_empty()
}

/// プロセスが生きているか（#1192 の所有者判定）。`kill(pid, 0)` はシグナルを送らず
/// 存在と権限だけを見る（EPERM = 別ユーザーの生存プロセス = 生きている）。
///
/// **「生きていない」と言い切れるときだけ false**（回収の可否を分ける材料なので、
/// 迷ったら生きている側に倒す）
#[cfg(unix)]
pub fn process_alive(pid: u32) -> bool {
    if pid == 0 || pid > i32::MAX as u32 {
        // 0 はプロセスグループ指定になるため所有者判定には使わない（= 触らない）
        return true;
    }
    if unsafe { libc::kill(pid as libc::pid_t, 0) } == 0 {
        return true;
    }
    std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

/// Windows には tmux のソケットレイアウトが無く、回収の対象も存在しない。
/// 「生きている」を返して**何も回収しない**側へ倒す
#[cfg(not(unix))]
pub fn process_alive(_pid: u32) -> bool {
    true
}

#[cfg(not(target_os = "macos"))]
pub fn process_env_vars(_pid: u32, _names: &[&str]) -> Option<HashMap<String, String>> {
    None
}

#[cfg(not(target_os = "macos"))]
pub fn process_table() -> Option<(HashMap<u32, u32>, HashMap<u32, String>)> {
    None
}

/// 非 macOS はプロセス名の取得手段が未整備のため常に false
/// （多重起動ガードは効かない = 従来挙動。Phase 6 の Windows 対応で実装する）
#[cfg(not(target_os = "macos"))]
pub fn is_live_tako_app(_pid: u32) -> bool {
    false
}

/// 接続情報ファイル（control.json）に載った GUI の pid が、生きた tako GUI か
/// （`tako check-health` の手元の診断 `ipc.gui.alive`。#2002）。
///
/// macOS は [`is_live_tako_app`]（プロセス名まで見るので pid の再利用を外せる）。
/// それ以外の OS は名前を引く口が無く [`is_live_tako_app`] が常に `false` なので、
/// 生死だけを見る（[`crate::platform::process::pid_alive`]）。
/// #2856 で cli の `cfg!` の出し分けをここへ移した（式はそのまま = 挙動は変えていない）
pub fn tako_app_alive(pid: u32) -> bool {
    if cfg!(target_os = "macos") {
        is_live_tako_app(pid)
    } else {
        crate::platform::process::pid_alive(pid)
    }
}

#[cfg(windows)]
mod imp {
    use super::{LoopbackPeer, PeerLookup, ProcEntry, TcpListenEntry};
    use std::ffi::c_void;

    type Handle = *mut c_void;

    const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
    const MAX_PATH: usize = 260;

    /// `PROCESSENTRY32W`（tlhelp32.h）。`tako-control::agents` の同名構造体と対。
    /// あちらは制御プレーン用（親子マップのみ）で、こちらは検査用に名前も使う
    #[repr(C)]
    struct ProcessEntry32W {
        dw_size: u32,
        cnt_usage: u32,
        th32_process_id: u32,
        th32_default_heap_id: usize,
        th32_module_id: u32,
        cnt_threads: u32,
        th32_parent_process_id: u32,
        pc_pri_class_base: i32,
        dw_flags: u32,
        sz_exe_file: [u16; MAX_PATH],
    }

    /// `PROCESS_QUERY_LIMITED_INFORMATION`。`PROCESS_QUERY_INFORMATION` より弱く、
    /// **保護されたプロセスにも開ける**（実行ファイルパスの取得はこれで足りる）
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x0000_1000;

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateToolhelp32Snapshot(flags: u32, process_id: u32) -> Handle;
        fn Process32FirstW(snapshot: Handle, entry: *mut ProcessEntry32W) -> i32;
        fn Process32NextW(snapshot: Handle, entry: *mut ProcessEntry32W) -> i32;
        fn CloseHandle(object: Handle) -> i32;
        fn OpenProcess(access: u32, inherit_handle: i32, process_id: u32) -> Handle;
        fn QueryFullProcessImageNameW(
            process: Handle,
            flags: u32,
            exe_name: *mut u16,
            size: *mut u32,
        ) -> i32;
    }

    /// `FILETIME`（100ns 単位・1601-01-01 起点）。`GetProcessTimes` の出力
    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct FileTime {
        low: u32,
        high: u32,
    }

    /// `UNICODE_STRING`（ntdef.h）。`Buffer` は**呼び出し側が渡したバッファの内側**を
    /// 指す（`ProcessCommandLineInformation` は 1 つのバッファに構造体と文字列を詰める）
    #[repr(C)]
    struct UnicodeString {
        /// **バイト数**（文字数ではない）
        length: u16,
        maximum_length: u16,
        buffer: *mut u16,
    }

    // 転記ミスを型検査で捕まえる（x64: 2 + 2 + パディング 4 + ポインタ 8）
    const _: () = assert!(std::mem::size_of::<UnicodeString>() == 2 * size_of::<usize>());
    const _: () = assert!(std::mem::size_of::<FileTime>() == 8);

    /// `ProcessCommandLineInformation`（PROCESSINFOCLASS = 60）。Windows 8.1 以降
    const PROCESS_COMMAND_LINE_INFORMATION: u32 = 60;
    /// `STATUS_INFO_LENGTH_MISMATCH`（バッファが足りない）
    const STATUS_INFO_LENGTH_MISMATCH: i32 = -1_073_741_820; // 0xC0000004
    /// 1601-01-01 から 1970-01-01 までの 100ns 単位
    const FILETIME_UNIX_EPOCH: u64 = 116_444_736_000_000_000;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetExitCodeProcess(process: Handle, exit_code: *mut u32) -> i32;
        fn GetProcessTimes(
            process: Handle,
            creation: *mut FileTime,
            exit: *mut FileTime,
            kernel: *mut FileTime,
            user: *mut FileTime,
        ) -> i32;
    }

    #[link(name = "ntdll")]
    extern "system" {
        fn NtQueryInformationProcess(
            process: Handle,
            info_class: u32,
            info: *mut std::ffi::c_void,
            info_len: u32,
            return_len: *mut u32,
        ) -> i32;
    }

    pub(super) fn command_line(pid: u32) -> Option<String> {
        if pid == 0 {
            return None;
        }
        // SAFETY: OpenProcess の戻りは null を検査し、復帰経路すべてで CloseHandle する。
        // バッファは **u64 の器**で確保して `UNICODE_STRING` のポインタ整列を満たす
        // （`Vec<u8>` の先頭は 1 バイト整列しか保証されない）。
        // NtQueryInformationProcess にはバッファの実長だけを渡し、書き戻された
        // `Buffer` / `Length` がそのバッファの内側に収まることを読み出し前に検査する
        // （API の返す値を信用しない）
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                return None;
            }
            // 構造体 + 文字列を 1 つのバッファに詰めて返す API。足りなければ
            // 必要長を教えてくれるので 1 度だけ取り直す
            let mut buf: Vec<u64> = vec![0; 4096 / 8];
            let mut need: u32 = 0;
            let mut status = NtQueryInformationProcess(
                handle,
                PROCESS_COMMAND_LINE_INFORMATION,
                buf.as_mut_ptr().cast(),
                (buf.len() * 8) as u32,
                &mut need,
            );
            if status == STATUS_INFO_LENGTH_MISMATCH && need as usize > buf.len() * 8 {
                buf = vec![0; (need as usize).div_ceil(8)];
                status = NtQueryInformationProcess(
                    handle,
                    PROCESS_COMMAND_LINE_INFORMATION,
                    buf.as_mut_ptr().cast(),
                    (buf.len() * 8) as u32,
                    &mut need,
                );
            }
            CloseHandle(handle);
            let bytes = buf.len() * 8;
            if status < 0 || bytes < std::mem::size_of::<UnicodeString>() {
                return None;
            }
            let us = &*buf.as_ptr().cast::<UnicodeString>();
            let len = us.length as usize;
            if us.buffer.is_null() || len == 0 || !len.is_multiple_of(2) {
                return None;
            }
            // `Buffer` はこのバッファの内側を指しているはず。外を指していたら読まない
            let start = buf.as_ptr() as usize;
            let at = us.buffer as usize;
            if at < start || at.checked_add(len).is_none_or(|end| end > start + bytes) {
                return None;
            }
            let units = std::slice::from_raw_parts(us.buffer, len / 2);
            Some(String::from_utf16_lossy(units))
        }
    }

    pub(super) fn exit_code(pid: u32) -> Option<u32> {
        if pid == 0 {
            return None;
        }
        // SAFETY: OpenProcess の戻りは null を検査し、復帰経路すべてで CloseHandle する。
        // 出力はローカル変数 1 つで、API はそれ以上書き込まない
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                return None;
            }
            let mut code = 0u32;
            let ok = GetExitCodeProcess(handle, &mut code);
            CloseHandle(handle);
            (ok != 0).then_some(code)
        }
    }

    pub(super) fn start_time_unix(pid: u32) -> Option<u64> {
        if pid == 0 {
            return None;
        }
        // SAFETY: OpenProcess の戻りは null を検査し、復帰経路すべてで CloseHandle する。
        // 4 つの出力はすべてローカル変数で、API はそれ以上書き込まない
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                return None;
            }
            let (mut created, mut exited, mut kernel, mut user) = (
                FileTime::default(),
                FileTime::default(),
                FileTime::default(),
                FileTime::default(),
            );
            let ok = GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user);
            CloseHandle(handle);
            if ok == 0 {
                return None;
            }
            let ticks = ((created.high as u64) << 32) | created.low as u64;
            ticks
                .checked_sub(FILETIME_UNIX_EPOCH)
                .map(|since_epoch| since_epoch / 10_000_000)
        }
    }

    pub(super) fn image_path(pid: u32) -> Option<std::path::PathBuf> {
        // SAFETY: OpenProcess の戻りは null を検査し、復帰経路すべてで CloseHandle する。
        // buf は size に渡した長さぶん確保済みで、API はそれ以上書き込まない
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                return None;
            }
            // 長いパス（verbatim 無しでも `MAX_PATH` を超えうる）に備えて広く取る。
            // 呼ばれるのは走査の変化時だけなので確保コストは問題にならない
            let mut buf = vec![0u16; 32 * 1024];
            let mut size = buf.len() as u32;
            // フラグ 0 = Win32 形式。1（`PROCESS_NAME_NATIVE`）は改名を反映しない
            let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut size);
            CloseHandle(handle);
            if ok == 0 || size == 0 {
                return None;
            }
            let len = (size as usize).min(buf.len());
            Some(std::path::PathBuf::from(String::from_utf16_lossy(
                &buf[..len],
            )))
        }
    }

    /// 親 pid（#2533）。Windows は在籍表（[`super::ancestry`] が 1 回だけ取る）から引くので、
    /// ここは表に無い pid の分だけ = 引く手段が無い
    pub(super) fn parent_pid(_pid: u32) -> Option<u32> {
        None
    }

    /// 起動時の名前（#2533）。Windows は在籍表の実行ファイル名を使う
    pub(super) fn short_name(_pid: u32) -> Option<String> {
        None
    }

    fn invalid_handle() -> Handle {
        -1isize as Handle
    }

    pub(super) fn snapshot_checked() -> Option<Vec<ProcEntry>> {
        let mut out = Vec::new();
        // SAFETY: スナップショットハンドルは取得直後に妥当性を検査し、
        // 復帰経路すべてで CloseHandle する。entry は毎回 dw_size を設定した
        // ローカル変数で、API はこのサイズ以上には書き込まない
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap.is_null() || snap == invalid_handle() {
                // 列挙そのものが出来なかった回。**空の在籍表として返さない**（#1597）
                return None;
            }
            let mut entry: ProcessEntry32W = std::mem::zeroed();
            entry.dw_size = std::mem::size_of::<ProcessEntry32W>() as u32;
            if Process32FirstW(snap, &mut entry) != 0 {
                loop {
                    let len = entry
                        .sz_exe_file
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(MAX_PATH);
                    out.push(ProcEntry {
                        pid: entry.th32_process_id,
                        ppid: entry.th32_parent_process_id,
                        name: String::from_utf16_lossy(&entry.sz_exe_file[..len]),
                    });
                    if Process32NextW(snap, &mut entry) == 0 {
                        break;
                    }
                }
            }
            CloseHandle(snap);
        }
        // 自分自身が必ず載るので 0 件は「誰も居ない」ではなく列挙の失敗
        // （`Process32FirstW` が落ちた回）。失敗の顔を 1 つに畳む（#1597）
        (!out.is_empty()).then_some(out)
    }

    // --- TCP テーブル（iphlpapi） ---

    const AF_INET: u32 = 2;
    const AF_INET6: u32 = 23;
    /// `TCP_TABLE_OWNER_PID_ALL`。LISTENER 専用クラス（3）ではなく全件を取り、
    /// 状態は自分で見る（macOS 実装が `TSI_S_LISTEN` を見るのと同じ判定にするため）
    const TCP_TABLE_OWNER_PID_ALL: u32 = 5;
    /// `MIB_TCP_STATE_LISTEN`
    const TCP_STATE_LISTEN: u32 = 2;
    const NO_ERROR: u32 = 0;
    const ERROR_INSUFFICIENT_BUFFER: u32 = 122;

    /// `MIB_TCPROW_OWNER_PID`（tcpmib.h）
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct TcpRowOwnerPid {
        state: u32,
        local_addr: u32,
        /// ネットワークバイトオーダーの 16bit が下位に入っている
        local_port: u32,
        remote_addr: u32,
        remote_port: u32,
        owning_pid: u32,
    }
    const _: () = assert!(std::mem::size_of::<TcpRowOwnerPid>() == 24);

    /// `MIB_TCP6ROW_OWNER_PID`（tcpmib.h）。v4 と**フィールド順が違う**
    /// （state と owning_pid が末尾）ので転記を取り違えないこと
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Tcp6RowOwnerPid {
        local_addr: [u8; 16],
        local_scope_id: u32,
        local_port: u32,
        remote_addr: [u8; 16],
        remote_scope_id: u32,
        remote_port: u32,
        state: u32,
        owning_pid: u32,
    }
    const _: () = assert!(std::mem::size_of::<Tcp6RowOwnerPid>() == 56);

    #[link(name = "iphlpapi")]
    extern "system" {
        fn GetExtendedTcpTable(
            table: *mut c_void,
            size: *mut u32,
            order: i32,
            af: u32,
            table_class: u32,
            reserved: u32,
        ) -> u32;
    }

    /// テーブルを取得して生バイト列（先頭 4 バイトが件数）を返す。
    /// 件数はスキャンの合間に増えうるので、サイズ不足なら数回まで取り直す
    fn fetch_table(af: u32) -> Option<Vec<u32>> {
        let mut size: u32 = 0;
        // SAFETY: 1 回目はバッファ null + size 0 で必要量を問い合わせる規定の呼び方
        let rc = unsafe {
            GetExtendedTcpTable(
                std::ptr::null_mut(),
                &mut size,
                0,
                af,
                TCP_TABLE_OWNER_PID_ALL,
                0,
            )
        };
        if rc != ERROR_INSUFFICIENT_BUFFER && rc != NO_ERROR {
            // 長さ問い合わせを受け付けない環境に備えて、それらしい大きさから始める
            // （足りなければ下のループが API の返す必要量で取り直す）
            size = 64 * 1024;
        }
        for _ in 0..4 {
            if size == 0 {
                return None;
            }
            // u8 ではなく u32 で確保して 4 バイト境界を保証する（行は align 4）
            let mut buf = vec![0u32; (size as usize).div_ceil(4)];
            // SAFETY: buf は size バイト以上を確保済みで、size にその長さを渡している
            let rc = unsafe {
                GetExtendedTcpTable(
                    buf.as_mut_ptr().cast(),
                    &mut size,
                    0,
                    af,
                    TCP_TABLE_OWNER_PID_ALL,
                    0,
                )
            };
            match rc {
                NO_ERROR => return Some(buf),
                // 取得の合間に接続が増えた → 新しい size で取り直す
                ERROR_INSUFFICIENT_BUFFER => continue,
                _ => return None,
            }
        }
        None
    }

    /// 先頭の件数と行配列を読み出す。バッファ長を超える件数は信用しない
    fn rows<T: Copy>(buf: &[u32]) -> Vec<T> {
        if buf.is_empty() {
            return Vec::new();
        }
        let count = buf[0] as usize;
        let bytes = buf.len() * 4;
        let row_size = std::mem::size_of::<T>();
        let available = (bytes.saturating_sub(4)) / row_size;
        let count = count.min(available);
        let base = unsafe { buf.as_ptr().cast::<u8>().add(4) };
        (0..count)
            // SAFETY: base + i*row_size は上で available により範囲内に制限済み。
            // 行は POD で、バッファは u32 確保のため 4 バイト境界に載っている
            .map(|i| unsafe { std::ptr::read_unaligned(base.add(i * row_size).cast::<T>()) })
            .collect()
    }

    /// `dwLocalPort` はネットワークバイトオーダーの 16bit が DWORD の下位に入る
    fn port_of(raw: u32) -> u16 {
        u16::from_be((raw & 0xffff) as u16)
    }

    pub(super) fn tcp_listeners() -> Vec<TcpListenEntry> {
        let mut out = Vec::new();
        if let Some(buf) = fetch_table(AF_INET) {
            for r in rows::<TcpRowOwnerPid>(&buf) {
                if r.state == TCP_STATE_LISTEN {
                    out.push(TcpListenEntry {
                        port: port_of(r.local_port),
                        pid: r.owning_pid,
                    });
                }
            }
        }
        if let Some(buf) = fetch_table(AF_INET6) {
            for r in rows::<Tcp6RowOwnerPid>(&buf) {
                if r.state == TCP_STATE_LISTEN {
                    out.push(TcpListenEntry {
                        port: port_of(r.local_port),
                        pid: r.owning_pid,
                    });
                }
            }
        }
        out.retain(|e| e.port != 0);
        out
    }

    /// 127.0.0.1 の `peer_port -> local_port` を張った側の pid（#841）。
    ///
    /// [`tcp_listeners`] と**同じ表**（`TCP_TABLE_OWNER_PID_ALL`）の非 LISTEN 行を見る。
    /// 4 つ組（両端のアドレスとポート）まで照合するので、たまたま同じポート番号を
    /// 使っている別ホスト向けの接続を取り違えない。
    ///
    /// Windows には**ソケットの所有ユーザーを引く手段が無い**ので `uid` は `None`
    /// （所有者ゲートは呼び出し側で「強制できない」として扱う）
    pub(super) fn loopback_tcp_peer(peer_port: u16, local_port: u16) -> Option<LoopbackPeer> {
        // dwLocalAddr / dwRemoteAddr はネットワークバイトオーダーの 32bit がそのまま入る
        let loopback = u32::from_ne_bytes(std::net::Ipv4Addr::LOCALHOST.octets());
        let buf = fetch_table(AF_INET)?;
        let mut found: Option<u32> = None;
        for r in rows::<TcpRowOwnerPid>(&buf) {
            if r.state == TCP_STATE_LISTEN
                || r.local_addr != loopback
                || r.remote_addr != loopback
                || port_of(r.local_port) != peer_port
                || port_of(r.remote_port) != local_port
            {
                continue;
            }
            match found {
                // 同じ 4 つ組が 2 行あり、しかも所有者が食い違う = どちらか分からない。
                // 曖昧なまま「信頼できる pid」を返さない（呼び出し側は拒否へ倒す）
                Some(pid) if pid != r.owning_pid => return None,
                _ => found = Some(r.owning_pid),
            }
        }
        found.map(|pid| LoopbackPeer {
            pid,
            uid: None,
            via: PeerLookup::SocketList,
        })
    }

    /// Windows にはソケット / プロセスの所有ユーザーという概念の直接の対応が無い
    /// （トークンの SID を引くのは別の権限が要る）。`None` = 所有者ゲートは効かせない
    pub(super) fn current_uid() -> Option<u32> {
        None
    }
}

#[cfg(not(windows))]
mod imp {
    #[cfg(target_os = "macos")]
    use super::PeerLookup;
    use super::{LoopbackPeer, ProcEntry, TcpListenEntry};

    /// macOS の検査は `procinfo/macos.rs` の libproc 実装が個別の口で答える（在籍表は返さない）。
    /// **`None` = 列挙の手段が無い**（「0 件が居る」ではない。#1597）
    pub(super) fn snapshot_checked() -> Option<Vec<ProcEntry>> {
        None
    }

    /// 他プロセスのコマンドラインを引く用途が unix にはまだ無い（#1282 の器の列挙は
    /// ソケットファイル走査で足りる）。読めない = 呼び出し側は見送る
    pub(super) fn command_line(_pid: u32) -> Option<String> {
        None
    }

    /// 生死は `kill(pid, 0)` が答える（`platform::process::pid_alive` の unix の腕）。
    /// 他プロセスの終了コードを引く用途は unix に無い
    pub(super) fn exit_code(_pid: u32) -> Option<u32> {
        None
    }

    /// macOS は libproc の `proc_bsdinfo`（`procinfo/macos.rs` の `bsd_info` と同じ呼び出しだが、
    /// あちらは制御端末の取得用に private なので、ここでは起動時刻だけを取る）。
    /// pid 再利用の判別（#1296）に使う
    #[cfg(target_os = "macos")]
    pub(super) fn start_time_unix(pid: u32) -> Option<u64> {
        let pid = i32::try_from(pid).ok()?;
        let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
        // SAFETY: 渡すバッファは size ぴったりのローカル変数で、
        // 書き込まれたバイト数が size と一致したときだけ中身を読む
        let written = unsafe {
            libc::proc_pidinfo(
                pid,
                libc::PROC_PIDTBSDINFO,
                0,
                (&mut info as *mut libc::proc_bsdinfo).cast(),
                size,
            )
        };
        (written == size).then_some(info.pbi_start_tvsec)
    }

    /// macOS 以外の unix は取得手段を持たない（`/proc/<pid>/stat` の
    /// starttime は boot 時刻との合成が要る。tako の対象 OS ではないので入れない）
    #[cfg(not(target_os = "macos"))]
    pub(super) fn start_time_unix(_pid: u32) -> Option<u64> {
        None
    }

    pub(super) fn tcp_listeners() -> Vec<TcpListenEntry> {
        Vec::new()
    }

    /// macOS は libproc の `proc_pidpath`（**実体のパス**を返すので symlink の
    /// ランチャ越しに起動しても `versions/<版>` 側が出る）。
    /// それ以外の unix は `/proc/<pid>/exe`
    #[cfg(target_os = "macos")]
    pub(super) fn image_path(pid: u32) -> Option<std::path::PathBuf> {
        let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        // SAFETY: buf.len() を長さとして渡しており、API はそれ以上書き込まない
        let ret =
            unsafe { libc::proc_pidpath(pid as i32, buf.as_mut_ptr().cast(), buf.len() as u32) };
        if ret <= 0 {
            return None;
        }
        let len = buf.iter().position(|&b| b == 0).unwrap_or(ret as usize);
        let text = std::str::from_utf8(&buf[..len]).ok()?;
        Some(std::path::PathBuf::from(text))
    }

    #[cfg(not(target_os = "macos"))]
    pub(super) fn image_path(pid: u32) -> Option<std::path::PathBuf> {
        std::fs::read_link(format!("/proc/{pid}/exe")).ok()
    }

    /// 親 pid（#2533）。macOS は libproc の `PROC_PIDT_SHORTBSDINFO`（別ユーザーでも取れる）
    #[cfg(target_os = "macos")]
    pub(super) fn parent_pid(pid: u32) -> Option<u32> {
        super::macos::short_info(i32::try_from(pid).ok()?).map(|(ppid, _, _)| ppid)
    }

    /// macOS 以外の unix は procfs の stat の 4 欄目。2 欄目（comm）は空白や括弧を
    /// 含みうるので、最後の `)` より後ろを読む
    #[cfg(not(target_os = "macos"))]
    pub(super) fn parent_pid(pid: u32) -> Option<u32> {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        let rest = &stat[stat.rfind(')')? + 1..];
        rest.split_whitespace().nth(1)?.parse().ok()
    }

    /// 起動時の名前（#2533）。macOS は argv[0] の名前部分（comm = `pbsi_comm` は実体の
    /// ファイル名で、claude が版の数字 `2.1.301` に見える）。argv を読めない別ユーザー・root の
    /// プロセス（launchd 等）は comm へ落とす
    #[cfg(target_os = "macos")]
    pub(super) fn short_name(pid: u32) -> Option<String> {
        super::macos::argv0_name(pid)
            .or_else(|| super::macos::short_info(i32::try_from(pid).ok()?).map(|(_, _, comm)| comm))
    }

    /// macOS 以外の unix は procfs の comm
    #[cfg(not(target_os = "macos"))]
    pub(super) fn short_name(pid: u32) -> Option<String> {
        std::fs::read_to_string(format!("/proc/{pid}/comm"))
            .ok()
            .map(|s| s.trim_end().to_string())
    }

    /// unix はソケットの所有ユーザーを引けるので、自分の uid も返せる
    pub(super) fn current_uid() -> Option<u32> {
        // SAFETY: getuid は引数を取らず必ず成功する
        Some(unsafe { libc::getuid() })
    }

    /// macOS 以外の unix は TCP テーブルの読み口を持たない（tako の対象 OS ではない）。
    /// `None` = 呼び出し側は拒否へ倒す
    #[cfg(not(target_os = "macos"))]
    pub(super) fn loopback_tcp_peer(_peer_port: u16, _local_port: u16) -> Option<LoopbackPeer> {
        None
    }

    /// macOS の接続元プロセス解決（#841）。
    ///
    /// ## なぜ libproc の fd 走査ではないのか
    ///
    /// listen ポート検知（`procinfo/macos.rs`）が使っている libproc の fd 走査は**自分と同じユーザーのプロセスしか
    /// 見えない**（実測 2026-09-12: 非 root から root 所有の tailscaled は
    /// `lsof -p <pid>` も `PROC_PIDLISTFDS` も 0 件）。tailscaled は root で動くので、
    /// fd 走査では**正規の接続元すら特定できない**。`net.inet.tcp.pcblist_n` は
    /// 所有者に関係なく全 TCP ソケットを返す（`netstat -anv` の `process:pid` 列と同じ出所）。
    ///
    /// ## バイト列の読み方
    ///
    /// 先頭は `struct xinpgen`（自身の長さを持つ）。以降は `{u32 len, u32 kind}` で
    /// 始まる**自己記述レコード**の並びで、ソケット 1 本ぶんが
    /// XSO_INPCB → XSO_SOCKET → XSO_RCVBUF → XSO_SNDBUF → XSO_STATS → XSO_TCPCB の
    /// 順に連続する。次のレコードへは **8 バイト境界へ丸めて**進む（`xtcpcb_n` のように
    /// len が 8 の倍数でない種別があり、len だけで進むと途中でずれて走査が止まる）。
    ///
    /// `xinpcb_n` / `xsocket_n` は xnu の PRIVATE ヘッダにあり **SDK に入っていない**。
    /// しかも **4 バイトパック**（`u_int64_t so_pcb` がオフセット 28 に来る = 自然
    /// アライメントなら 32）なので、`#[repr(C)]` の転記は取り違えやすい。ここでは
    /// **必要なフィールドのオフセットだけ**を定数で持ち、レコード長で範囲を守る。
    /// オフセットの正しさは「自分で張った接続の pid / uid が自分と一致するか」を
    /// 見るユニットテストが実測で押さえる（ずれたら必ず落ちる）
    ///
    /// ## macOS 27 の表（#3010）
    ///
    /// macOS 27 では、この sysctl が**呼び手自身のソケットしか返さない**（エラーにはならず、
    /// 表が自分のぶんだけになる。レコードの形は同じ）。そこで表で引けなければ [`nettop_peer`] へ
    /// 落とす（順は [`super::resolve_loopback_peer`] の 1 実装・A/B は [`super::issue3010_legacy`]）
    #[cfg(target_os = "macos")]
    pub(super) fn loopback_tcp_peer(peer_port: u16, local_port: u16) -> Option<LoopbackPeer> {
        let own_only = super::scoped_socket_list_injected();
        super::resolve_loopback_peer(
            || socket_list_peer(peer_port, local_port, own_only),
            || nettop_peer(peer_port, local_port),
            super::issue3010_legacy(),
        )
    }

    /// nettop（Apple 署名・NetworkStatistics の特権つき）で 4 つ組の持ち主の pid を引き、
    /// 所有者ゲートの材料としてその pid の実効 uid を添える（#3010）。
    ///
    /// uid は `PROC_PIDT_SHORTBSDINFO`（別ユーザー・root のプロセスでも引ける）の `pbsi_uid`。
    /// ソケット表の口が持つ `so_uid`（ソケットを作った資格情報）とは引き元が違うが、どちらも
    /// カーネルが答える事実で、名前のように利用者が詐称できない。**引けない = 既に居ない**ので
    /// `None`（接続の直後に消えたプロセスを素通りさせない）
    #[cfg(target_os = "macos")]
    pub(super) fn nettop_peer(peer_port: u16, local_port: u16) -> Option<LoopbackPeer> {
        let out = crate::probe::output_with_timeout(
            super::NETTOP,
            &super::NETTOP_ARGS,
            super::NETTOP_BUDGET,
        )
        .into_output()?;
        if !out.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let pid = super::nettop_peer_pid(&text, peer_port, local_port)?;
        let (_, uid, _) = super::macos::short_info(i32::try_from(pid).ok()?)?;
        Some(LoopbackPeer {
            pid,
            uid: Some(uid),
            via: PeerLookup::Nettop,
        })
    }

    /// `net.inet.tcp.pcblist_n` で引く（#841 の口）。`own_only` は #3010 の注入
    /// （macOS 27 の形 = 呼び手自身のソケットだけが表に載る）
    #[cfg(target_os = "macos")]
    pub(super) fn socket_list_peer(
        peer_port: u16,
        local_port: u16,
        own_only: bool,
    ) -> Option<LoopbackPeer> {
        /// `XSO_SOCKET`（socketvar.h）
        const XSO_SOCKET: u32 = 0x001;
        /// `XSO_INPCB`（socketvar.h）
        const XSO_INPCB: u32 = 0x010;
        /// `xinpcb_n.inp_fport`（u16・ネットワークバイトオーダー）
        const INP_FPORT: usize = 16;
        /// `xinpcb_n.inp_lport`
        const INP_LPORT: usize = 18;
        /// `xinpcb_n.inp_vflag`（u8）
        const INP_VFLAG: usize = 44;
        /// `xinpcb_n.inp_dependfaddr` の IPv4 部（`in_addr_4in6` の末尾 4 バイト）
        const INP_FADDR4: usize = 60;
        /// `xinpcb_n.inp_dependladdr` の IPv4 部
        const INP_LADDR4: usize = 76;
        /// ここまで読むので、これより短い XSO_INPCB は無視する
        const INPCB_MIN: usize = INP_LADDR4 + 4;
        /// `INP_IPV4`（in_pcb.h）
        const INP_IPV4: u8 = 0x1;
        /// `xsocket_n.so_uid`（u32）
        const SO_UID: usize = 64;
        /// `xsocket_n.so_last_pid`（pid_t）
        const SO_LAST_PID: usize = 68;
        /// ここまで読むので、これより短い XSO_SOCKET は無視する
        const SOCKET_MIN: usize = SO_LAST_PID + 4;

        fn u32_at(rec: &[u8], off: usize) -> u32 {
            u32::from_ne_bytes([rec[off], rec[off + 1], rec[off + 2], rec[off + 3]])
        }
        fn port_at(rec: &[u8], off: usize) -> u16 {
            u16::from_be_bytes([rec[off], rec[off + 1]])
        }
        /// 次のレコードは 8 バイト境界から始まる
        fn roundup8(n: usize) -> usize {
            n.div_ceil(8) * 8
        }

        let buf = pcblist_n()?;
        if buf.len() < 8 {
            return None;
        }
        // 先頭の xinpgen を読み飛ばす（自身の長さが先頭 u32）
        let mut pos = roundup8(u32_at(&buf, 0) as usize);
        let loopback = u32::from_ne_bytes(std::net::Ipv4Addr::LOCALHOST.octets());
        // 直前に見た XSO_INPCB が探している 4 つ組だったか
        let mut pending = false;
        let mut found: Option<LoopbackPeer> = None;
        while pos + 8 <= buf.len() {
            let rlen = u32_at(&buf, pos) as usize;
            let kind = u32_at(&buf, pos + 4);
            if rlen < 8 || pos + rlen > buf.len() {
                break;
            }
            let rec = &buf[pos..pos + rlen];
            if kind == XSO_INPCB {
                pending = rlen >= INPCB_MIN
                    && rec[INP_VFLAG] & INP_IPV4 != 0
                    && port_at(rec, INP_LPORT) == peer_port
                    && port_at(rec, INP_FPORT) == local_port
                    && u32_at(rec, INP_LADDR4) == loopback
                    && u32_at(rec, INP_FADDR4) == loopback;
            } else if kind == XSO_SOCKET && std::mem::take(&mut pending) && rlen >= SOCKET_MIN {
                let pid = u32_at(rec, SO_LAST_PID);
                let peer = LoopbackPeer {
                    pid,
                    uid: Some(u32_at(rec, SO_UID)),
                    via: PeerLookup::SocketList,
                };
                if pid != 0 && (!own_only || pid == std::process::id()) {
                    match found {
                        // 同じ 4 つ組が 2 本あって所有者が食い違う = どちらか分からない。
                        // 曖昧なまま「信頼できる pid」を名乗らせない（拒否へ倒す）
                        Some(prev) if prev != peer => return None,
                        _ => found = Some(peer),
                    }
                }
            }
            pos += roundup8(rlen);
        }
        found
    }

    /// `net.inet.tcp.pcblist_n` の生バイト列。
    /// 問い合わせと取得の間にソケットが増えるので、少し大きめに確保して数回試す
    #[cfg(target_os = "macos")]
    fn pcblist_n() -> Option<Vec<u8>> {
        const NAME: &[u8] = b"net.inet.tcp.pcblist_n\0";
        for _ in 0..4 {
            let mut len: libc::size_t = 0;
            // SAFETY: 1 回目はバッファ null + len 0 で必要量を問い合わせる規定の呼び方
            let rc = unsafe {
                libc::sysctlbyname(
                    NAME.as_ptr().cast(),
                    std::ptr::null_mut(),
                    &mut len,
                    std::ptr::null_mut(),
                    0,
                )
            };
            if rc != 0 || len == 0 {
                return None;
            }
            // 問い合わせ後に増えたぶんの余白（足りなければ ENOMEM で取り直す）
            let cap = len + len / 8 + 4096;
            let mut buf = vec![0u8; cap];
            let mut got: libc::size_t = cap;
            // SAFETY: buf は cap バイト確保済みで、got にその長さを渡している
            let rc = unsafe {
                libc::sysctlbyname(
                    NAME.as_ptr().cast(),
                    buf.as_mut_ptr().cast(),
                    &mut got,
                    std::ptr::null_mut(),
                    0,
                )
            };
            if rc == 0 {
                buf.truncate(got.min(cap));
                return Some(buf);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    /// #841: 接続元プロセスの解決が**実際に当たる**か。
    ///
    /// macOS 側は SDK に無い PRIVATE 構造体のオフセットを定数で持っているので、
    /// ここがオフセットの唯一の実測検査になる（ずれたら pid / uid が別の値になって落ちる）。
    /// Windows 側は `GetExtendedTcpTable` の 4 つ組照合の検査。
    /// 自分で張った接続を自分で引くので権限の問題が起きず、両ランナーで走る
    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn 自分で張ったループバック接続の所有プロセスを引ける() {
        use std::io::Write;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("listen");
        let local_port = listener.local_addr().expect("listen addr").port();
        let mut client = std::net::TcpStream::connect(("127.0.0.1", local_port)).expect("connect");
        let peer_port = client.local_addr().expect("client addr").port();
        let _accepted = listener.accept().expect("accept");
        // 接続が確立したことを確かめてから表を引く（未確立だと行がまだ無い）
        client.write_all(b"x").expect("write");

        let peer = super::loopback_tcp_peer(peer_port, local_port)
            .expect("自分で張った接続の所有プロセスは引けるはず");
        assert_eq!(
            peer.pid,
            std::process::id(),
            "接続を張ったのはこのテストプロセス自身"
        );
        #[cfg(unix)]
        {
            assert_eq!(
                peer.uid,
                super::current_uid(),
                "ソケットの所有ユーザーは自分自身"
            );
            assert!(peer.uid.is_some(), "unix は uid を引ける");
        }
        #[cfg(windows)]
        assert_eq!(peer.uid, None, "Windows は所有ユーザーを引かない");

        // 向きを逆にすると別の接続（= 受け側のソケット）を指すので、
        // 「4 つ組をそのまま照合している」ことも確かめる
        let reversed = super::loopback_tcp_peer(local_port, peer_port);
        assert!(
            reversed.is_some_and(|p| p.pid == std::process::id()),
            "受け側も同じプロセスなので引けるが、別のソケットとして引ける"
        );
    }

    /// 引けないときは `None`（呼び出し側が拒否へ倒せる形）
    #[test]
    fn 使われていない組み合わせや不正なポートはnone() {
        // 0 と自己ループは問い合わせる前に弾く
        assert_eq!(super::loopback_tcp_peer(0, 1), None);
        assert_eq!(super::loopback_tcp_peer(1, 0), None);
        assert_eq!(super::loopback_tcp_peer(9, 9), None);
        // 特権ポート同士の接続は（非 root では）張れないので必ず見つからない
        assert_eq!(super::loopback_tcp_peer(1, 2), None);
    }

    fn entry(pid: u32, name: &str) -> super::ProcEntry {
        super::ProcEntry {
            pid,
            ppid: 4,
            name: name.to_string(),
        }
    }

    /// #2773: パスで引けたらそれが正で、在籍表は取らない（従来の経路を変えない）
    #[test]
    fn 名前はパスで引けたら在籍表を見ない() {
        let got = super::resolve_image_name(
            42,
            Some(std::path::PathBuf::from("/opt/x/bin/tailscaled")),
            || panic!("パスで引けたのに在籍表を取った"),
        );
        assert_eq!(
            got,
            Some(super::ImageName {
                name: "tailscaled".to_string(),
                source: super::ImageNameSource::Image,
            })
        );
    }

    /// #2773: `OpenProcess` で開けない（`opened = None`）ときは在籍表の名前へ落とし、
    /// 在籍表でも引けなければ `None`（呼び手は拒否側へ倒す）
    #[test]
    fn 開けないプロセスの名前は在籍表へ落とす() {
        use super::{resolve_image_name, ImageName, ImageNameSource};
        let roster = || Some(vec![entry(7, "svchost.exe"), entry(42, "tailscaled.exe")]);
        assert_eq!(
            resolve_image_name(42, None, roster),
            Some(ImageName {
                name: "tailscaled.exe".to_string(),
                source: ImageNameSource::Roster,
            }),
            "同じ pid の行の名前を使う"
        );
        // 在籍表が取れない（Toolhelp の失敗 / 在籍表を持たない OS）
        assert_eq!(resolve_image_name(42, None, || None), None);
        // pid が載っていない（引いた直後に居なくなった）。別の pid の名前を借りない
        assert_eq!(
            resolve_image_name(43, None, || Some(vec![entry(42, "tailscaled.exe")])),
            None
        );
        // 名前が空の行は名前として使わない
        assert_eq!(
            resolve_image_name(42, None, || Some(vec![entry(42, " ")])),
            None
        );
        // パスが混ざっていてもファイル名だけにする（`ImageName::name` はパス抜き）
        assert_eq!(
            resolve_image_name(42, None, || Some(vec![entry(
                42,
                "C:\\Program Files\\Tailscale\\tailscaled.exe"
            )]))
            .map(|n| n.name),
            Some("tailscaled.exe".to_string())
        );
    }

    /// #2773: 本物の在籍表で落とし先が当たるか。Windows は Toolhelp の `szExeFile` から
    /// 自分の名前を引ける。在籍表を持たない OS は `None`（落とし先が無い = 従来どおり）
    #[test]
    fn 開けないプロセスの落とし先は本物の在籍表を引く() {
        let me = std::process::id();
        let got = super::resolve_image_name(me, None, super::snapshot_checked);
        if super::snapshot_supported() {
            let own = std::env::current_exe()
                .ok()
                .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                .expect("自分の実行ファイル名");
            let got = got.expect("在籍表から自分の名前を引けるはず");
            assert_eq!(got.source, super::ImageNameSource::Roster);
            assert!(
                got.name.eq_ignore_ascii_case(&own),
                "在籍表の名前が自分の実行ファイル名と違う: {got:?} / {own}"
            );
        } else {
            assert_eq!(got, None);
        }
    }

    /// #2773: 自分のプロセスはパスで引ける（従来の経路。落とし先を通らない）
    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn 自分の名前はパスから引く() {
        let own = std::env::current_exe()
            .ok()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .expect("自分の実行ファイル名");
        let got = super::image_name(std::process::id()).expect("自分の名前は引けるはず");
        assert_eq!(got.source, super::ImageNameSource::Image);
        assert!(got.name.eq_ignore_ascii_case(&own), "{got:?} / {own}");
    }

    /// #1282: コマンドライン / 起動時刻の FFI が**実際に読めるか**。
    ///
    /// 自分自身を対象にするので権限の問題が起きず、CI の Windows ランナーでも走る。
    /// 転記ミス（`UNICODE_STRING` のレイアウト・`FILETIME` の起点・情報クラス番号）は
    /// ここでしか捕まらない（純粋関数のテストは全部 macOS で通ってしまう）
    #[cfg(windows)]
    #[test]
    fn 自分のコマンドラインと起動時刻をffiで読める() {
        let pid = std::process::id();
        let cmd = super::command_line(pid).expect("自分のコマンドラインは読めるはず");
        assert!(!cmd.trim().is_empty(), "空のコマンドライン");
        assert!(
            !crate::tmux_cleanup::split_command_line(&cmd).is_empty(),
            "語に割れない: {cmd:?}"
        );
        let started = super::start_time_unix(pid).expect("自分の起動時刻は読めるはず");
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        assert!(
            (1_600_000_000..=now + 60).contains(&started),
            "UNIX 秒に見えない（FILETIME の起点がずれている）: {started} / now={now}"
        );
    }

    /// #1282: 名前で引く経路（Toolhelp の列挙 → コマンドライン → 起動時刻）が
    /// 一続きで動くこと。器の列挙はこの形で `tmux.exe` / `psmux.exe` / `pmux.exe` を引く
    #[cfg(windows)]
    #[test]
    fn 自分のプロセスを名前で引ける() {
        let exe = std::env::current_exe().expect("自分の exe パス");
        let name = exe
            .file_name()
            .expect("ファイル名がある")
            .to_string_lossy()
            .to_string();
        let details = super::details_by_name(&[name.as_str()]);
        let me = details
            .iter()
            .find(|d| d.pid == std::process::id())
            .unwrap_or_else(|| panic!("自分（{name}）が名前で引けない: {details:?}"));
        assert!(me.command_line.as_deref().is_some_and(|c| !c.is_empty()));
        assert!(me.started_unix.is_some());
    }

    /// 取得手段が無いプラットフォームは `None` を返す（呼び出し側は見送る）。
    /// 起動時刻だけは macOS にも実装がある（#1296 の pid 再利用の判別に要る）ので別扱い
    #[cfg(not(windows))]
    #[test]
    fn コマンドラインを引けない環境では見送りへ倒れる() {
        assert_eq!(super::command_line(std::process::id()), None);
        assert!(super::details_by_name(&["tmux"]).is_empty());
    }

    /// #1296: macOS の起動時刻は libproc で読める（Windows は上の FFI テストが見る）。
    /// 転記ミス（情報クラス番号・フィールド位置）はここでしか捕まらない
    #[cfg(target_os = "macos")]
    #[test]
    fn 自分の起動時刻をlibprocで読める() {
        let started = super::start_time_unix(std::process::id()).expect("自分の起動時刻");
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        assert!(
            (1_600_000_000..=now + 60).contains(&started),
            "UNIX 秒に見えない: {started} / now={now}"
        );
        assert_eq!(
            super::start_time_unix(0),
            None,
            "pid 0 は起動時刻を持たない（読めたら判定材料として誤り）"
        );
    }

    /// macOS 以外の unix には取得手段が無い（呼び出し側は見送る）
    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn 起動時刻を引けない環境では見送りへ倒れる() {
        assert_eq!(super::start_time_unix(std::process::id()), None);
    }

    /// #1282: 回収の最終ゲートに使う「生きた GUI」の数え方。
    /// **CLI（`tako`）を数えると `tako tmux cleanup` 自身が引っかかる**ので入れない
    #[test]
    fn live_tako_app_pidsはguiだけを自分を除いて返す() {
        let procs = vec![
            super::ProcEntry {
                pid: 10,
                ppid: 1,
                name: "tako-app.exe".into(),
            },
            super::ProcEntry {
                pid: 11,
                ppid: 1,
                name: "TAKO-APP".into(),
            },
            super::ProcEntry {
                pid: 12,
                ppid: 1,
                name: "tako.exe".into(),
            },
            super::ProcEntry {
                pid: 13,
                ppid: 1,
                name: "pwsh.exe".into(),
            },
        ];
        assert_eq!(super::live_tako_app_pids(&procs, 11), vec![10]);
        assert_eq!(super::live_tako_app_pids(&procs, 0), vec![10, 11]);
    }

    use super::*;

    fn p(pid: u32, ppid: u32, name: &str) -> ProcEntry {
        ProcEntry {
            pid,
            ppid,
            name: name.to_string(),
        }
    }

    #[test]
    fn 子孫は自分自身と全世代を含む() {
        let procs = vec![
            p(1, 0, "system"),
            p(100, 1, "tako-app.exe"),
            p(200, 100, "pwsh.exe"),
            p(300, 200, "node.exe"),
            p(400, 1, "explorer.exe"),
        ];
        let d = descendants_of(&procs, 100);
        assert_eq!(d, HashSet::from([100, 200, 300]));
        assert!(!d.contains(&400), "無関係なプロセスは入らない");
    }

    #[test]
    fn 子を持たないrootは自分だけ返す() {
        let procs = vec![p(1, 0, "system"), p(100, 1, "pwsh.exe")];
        assert_eq!(descendants_of(&procs, 100), HashSet::from([100]));
    }

    #[test]
    fn スナップショットに居ないpidでも自分自身は返る() {
        // 走査とプロセス終了のレースで root が消えていても呼び出し側は空集合を
        // 期待しない（ポートが 1 件も無いだけ）
        assert_eq!(descendants_of(&[], 4242), HashSet::from([4242]));
    }

    #[test]
    fn ppidの循環でも停止する() {
        // pid 再利用で「親が子」になった壊れたスナップショット
        let procs = vec![p(100, 200, "a.exe"), p(200, 100, "b.exe")];
        let d = descendants_of(&procs, 100);
        assert_eq!(d, HashSet::from([100, 200]));
    }

    #[test]
    fn 自己ループの行があっても子は正しく辿れる() {
        let procs = vec![p(100, 100, "self.exe"), p(200, 100, "child.exe")];
        assert_eq!(descendants_of(&procs, 100), HashSet::from([100, 200]));
    }

    #[test]
    fn pid0は辿らない() {
        // System Idle Process を root にすると親無しプロセス群を全部拾ってしまう
        let procs = vec![p(0, 0, "idle"), p(4, 0, "System"), p(100, 4, "smss.exe")];
        assert_eq!(descendants_of(&procs, 0), HashSet::from([0]));
    }

    #[test]
    fn 祖先は近い順に段数までで止まる() {
        // 10 ← 20 ← 30 ← 40 ← 1
        let parent = |p: u32| match p {
            10 => Some(20),
            20 => Some(30),
            30 => Some(40),
            40 => Some(1),
            _ => None,
        };
        let name = |p: u32| format!("p{p}");
        let pids = |v: Vec<Ancestor>| v.iter().map(|a| a.pid).collect::<Vec<_>>();
        assert_eq!(pids(walk_ancestry(10, 2, parent, name)), vec![20, 30]);
        // 1 より上は無い・段数に余りがあっても 1 で止まる
        let all = walk_ancestry(10, 9, parent, name);
        assert_eq!(pids(all.clone()), vec![20, 30, 40, 1]);
        assert_eq!(all[0].name, "p20");
        // 親を引けない段で止まる
        assert!(walk_ancestry(99, 5, parent, name).is_empty());
    }

    #[test]
    fn 祖先の輪や0の親で止まる() {
        let name = |_| String::new();
        // pid 再利用で 10 ← 20 ← 10 の輪になった
        let ring = |p: u32| match p {
            10 => Some(20),
            20 => Some(10),
            _ => None,
        };
        let got: Vec<u32> = walk_ancestry(10, 9, ring, name)
            .iter()
            .map(|a| a.pid)
            .collect();
        assert_eq!(got, vec![20]);
        // 親 0（Windows の System Idle）は載せない
        assert!(walk_ancestry(4, 9, |_| Some(0), name).is_empty());
    }

    /// 実機の OS へ問い合わせる（**両プラットフォームで走る**）。#2533 の要求元の記録は
    /// この 1 本に載っているので、親を引けない形へ戻すとここが落ちる
    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn 自プロセスの親を祖先の先頭として引ける() {
        let me = std::process::id();
        let chain = ancestry(me, 3);
        let first = chain.first().expect("自プロセスの親が引けない");
        #[cfg(unix)]
        assert_eq!(first.pid, std::os::unix::process::parent_id());
        #[cfg(windows)]
        {
            let procs = snapshot_checked().expect("在籍表が取れない");
            let mine = procs
                .iter()
                .find(|e| e.pid == me)
                .expect("自分が載っていない");
            assert_eq!(first.pid, mine.ppid);
        }
        // 名前は実行ファイル名だけ（パスを持ち回らない）
        assert!(!first.name.is_empty(), "親の名前が空: {chain:?}");
        assert!(
            !first.name.contains('/') && !first.name.contains('\\'),
            "名前にパスが混ざっている: {}",
            first.name
        );
    }

    /// #2559: pid だけの祖先は名前つきの祖先と同じ並び（`tako mod report` が送る材料）
    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn pidだけの祖先は名前つきと同じ並び() {
        let me = std::process::id();
        let named: Vec<u32> = ancestry(me, 4).iter().map(|a| a.pid).collect();
        let pids = ancestor_pids(me, 4);
        assert!(!pids.is_empty(), "自プロセスの親が引けない");
        assert_eq!(pids, named);
    }

    /// 実機の OS へ問い合わせる（**両プラットフォームで走る**）。#936 の
    /// `stale_binary::pidpath` はこの 1 本に載っているので、Windows 未実装へ
    /// 戻すとここが落ちる
    #[test]
    fn 実行中プロセスの実行ファイルパスを解決できる() {
        let me = std::process::id();
        let path = image_path(me).expect("自プロセスの実行ファイルパスが取れない");
        assert!(path.is_absolute(), "絶対パスでない: {}", path.display());
        assert!(
            path.is_file(),
            "実ファイルを指していない: {}",
            path.display()
        );
        // 自分は cargo のテストバイナリなので、名前にクレート名の断片が入る
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        assert!(
            name.contains("tako") || name.contains("procinfo") || name.contains("test"),
            "自プロセスと無関係なパスを返している: {}",
            path.display()
        );
        // verbatim prefix（`\\?\`）を持ち回らない。#970 の比較相手
        // （`platform::path::canonicalize`）は剥がした形なので、付いていると
        // stale 判定が**常に true** になる
        assert!(
            !path.to_string_lossy().starts_with(r"\\?\"),
            "verbatim prefix が付いている: {}",
            path.display()
        );
    }

    #[test]
    fn 居ないpidは解決できない() {
        // 32bit の pid 空間の上端付近。実在しない値なので必ず None
        assert_eq!(image_path(0xFFFF_FFF0), None);
    }

    fn proc(pid: u32, ppid: u32, name: &str) -> ProcEntry {
        ProcEntry {
            pid,
            ppid,
            name: name.to_string(),
        }
    }

    /// #1129 の実機の形。`tako setup` の認証段が `claude auth login` を
    /// 自分の子として起こして `.status()` で待っていた
    #[test]
    fn takoの直接の子のエージェントを名指しする() {
        let procs = vec![
            proc(1, 0, "launchd"),
            proc(10, 1, "tako-app"),
            proc(20, 10, "tmux"),
            proc(30, 20, "zsh"),
            proc(40, 30, "tako"),   // ペインのシェルが起こした `tako setup`
            proc(50, 40, "claude"), // ← その子（`claude auth login`）
        ];
        assert_eq!(agent_children_of_tako(&procs), vec![(50, 40)]);
    }

    /// **Windows の名前でも同じ判定になる**（macOS 上から検査できるのが要点）。
    /// 大文字小文字は区別しない（`TAKO.EXE` / `Claude.Exe` も同じ語）
    #[test]
    fn windowsの実行ファイル名でも判定できる() {
        let procs = vec![
            proc(10, 4, "tako-app.exe"),
            proc(20, 10, "tmux.exe"),
            proc(30, 20, "pwsh.exe"),
            proc(40, 30, "TAKO.EXE"),
            proc(50, 40, "Claude.Exe"),
        ];
        assert_eq!(agent_children_of_tako(&procs), vec![(50, 40)]);
    }

    /// 設計どおりの形（**ペインのシェルが起こした**エージェント）は拾わない。
    /// 器を持たない構成ではシェルが `tako-app` の子になるので、
    /// 祖先を辿る判定にすると正しい起動まで落としてしまう
    #[test]
    fn シェルが起こしたエージェントは拾わない() {
        let procs = vec![
            proc(10, 1, "tako-app"),
            // 器なし構成: ペインのシェルが tako-app の直接の子
            proc(30, 10, "zsh"),
            proc(50, 30, "claude"),
            // 器つき構成: シェルは器の子
            proc(20, 10, "tmux"),
            proc(31, 20, "pwsh.exe"),
            proc(51, 31, "claude.exe"),
        ];
        assert!(agent_children_of_tako(&procs).is_empty());
    }

    /// 親が先に死んだ孤児（実機で 46 本中 45 本がこの形）は
    /// tako の子ではないので拾わない = 検査は「いま起こしている側」だけを見る
    #[test]
    fn 孤児になったエージェントは拾わない() {
        let procs = vec![proc(50, 1, "claude"), proc(51, 51, "claude")];
        assert!(agent_children_of_tako(&procs).is_empty());
    }

    #[test]
    fn claude以外のエージェントも対象にする() {
        let procs = vec![
            proc(40, 1, "tako"),
            proc(50, 40, "codex"),
            proc(51, 40, "agy"),
            proc(52, 40, "node"),
        ];
        assert_eq!(agent_children_of_tako(&procs), vec![(50, 40), (51, 40)]);
    }

    #[test]
    fn エージェントの件数は親子を問わず数える() {
        let procs = vec![
            proc(40, 1, "tako"),
            proc(50, 40, "claude"),
            proc(51, 1, "claude.exe"),
            proc(52, 1, "zsh"),
        ];
        assert_eq!(agent_process_count(&procs), 2);
    }

    /// **本番の `tako setup` の対話エージェント（#391）を誤検出しない**。
    /// これは実際に開発機で観測した形（`tako(17296) → claude(20014)`）で、
    /// 機械全体を見る判定だと人が setup を開いているだけで落ちる
    #[test]
    fn 検査対象のインスタンス配下だけを見る() {
        let procs = vec![
            // 別インスタンス（本番の GUI）配下: 人が `tako setup` を開いている
            proc(100, 1, "tako-app"),
            proc(110, 100, "tmux"),
            proc(120, 110, "zsh"),
            proc(130, 120, "tako"),
            proc(140, 130, "claude"), // #391 の setup エージェント（正当）
            // 検査対象（セルフテストのインスタンス）配下: これが #1129 の形
            proc(200, 1, "tako-app"),
            proc(210, 200, "tmux"),
            proc(220, 210, "zsh"),
            proc(230, 220, "tako"),
            proc(240, 230, "claude"),
        ];
        // 機械全体で見ると両方拾ってしまう
        assert_eq!(agent_children_of_tako(&procs), vec![(140, 130), (240, 230)]);
        // ペイン（器の中のシェル）を根に渡すと自分の分だけ
        assert_eq!(
            agent_children_of_tako_under(&procs, &[220]),
            vec![(240, 230)]
        );
        // 器なし構成: PTY の直接の子（シェル）を根に渡しても同じ
        assert_eq!(
            agent_children_of_tako_under(&procs, &[210, 220]),
            vec![(240, 230)]
        );
        // 根が空なら何も拾わない（材料が採れなかったときに誤って落とさない）
        assert!(agent_children_of_tako_under(&procs, &[]).is_empty());
    }

    /// 在籍の列挙は「失敗」と「不在」を別の形で返す（#1597）。
    ///
    /// ここが崩れると、列挙できなかった回が「1 件も居ない」と同じ顔になり、
    /// 生死を聞いた全 pid が「居ない」= 残骸に見える
    #[test]
    fn 在籍の列挙は失敗と不在を区別する() {
        assert_eq!(
            snapshot_supported(),
            cfg!(windows),
            "列挙の手段を持つ OS の宣言が実装とズレている"
        );
        match snapshot_checked() {
            Some(procs) => {
                assert!(snapshot_supported(), "列挙を持たない OS が在籍表を返した");
                assert!(
                    !procs.is_empty(),
                    "成功したのに 0 件 = 失敗を空の在籍表で返している"
                );
                assert!(
                    procs.iter().any(|p| p.pid == std::process::id()),
                    "自分自身が載っていない在籍表は壊れている"
                );
            }
            None => assert!(
                !snapshot_supported(),
                "在籍の列挙を持つ OS で列挙に失敗した（Windows の Toolhelp）"
            ),
        }
        assert_eq!(
            snapshot().is_empty(),
            !snapshot_supported(),
            "lossy 版（失敗を空へ畳む）の畳み方が変わっている"
        );
    }

    /// 実機の OS へ問い合わせる。**この環境の構成に依存しない検査だけ**を書く
    #[test]
    fn 実環境のプロセススナップショットを取得できる() {
        let procs = snapshot();
        if cfg!(windows) {
            assert!(!procs.is_empty(), "Windows でプロセス一覧を取得できない");
            let me = std::process::id();
            let mine = procs.iter().find(|p| p.pid == me);
            let mine = mine.expect("自プロセスがスナップショットに居ない");
            assert!(
                mine.name.to_ascii_lowercase().ends_with(".exe"),
                "実行ファイル名が取れていない: {mine:?}"
            );
            // 自分の子孫には必ず自分が含まれる
            assert!(descendants_of(&procs, me).contains(&me));
        }
    }

    // ------------------------------------------------- 正体照合（#1616）

    /// 材料がすべて揃って一致すれば `Confirmed`
    #[test]
    fn 引けた材料が全部一致すれば確認済みになる() {
        let observed = ObservedProcess {
            command_line: Some("\"C:\\bin\\tako.exe\" remote serve".into()),
            image_path: Some(std::path::PathBuf::from("C:\\bin\\tako.exe")),
            start_time_unix: Some(1_700_000_000),
        };
        let expected = ExpectedProcess {
            exe: Some("C:\\bin\\tako.exe"),
            start_time_unix: Some(1_700_000_003),
        };
        assert_eq!(
            judge_identity(&observed, expected, |c| c.contains("remote serve")),
            IdentityVerdict::Confirmed
        );
    }

    /// **材料が 1 つも引けなければ `Unknown`**（= 確認できない）。
    /// ここが `Confirmed` へ倒れると、生きている pid がすべて「本物」になる（#1616 の穴）
    #[test]
    fn 材料が1つも引けなければ確認できない扱いになる() {
        let expected = ExpectedProcess {
            exe: Some("/usr/local/bin/tako"),
            start_time_unix: Some(1_700_000_000),
        };
        let verdict = judge_identity(&ObservedProcess::default(), expected, |_| true);
        assert_eq!(verdict, IdentityVerdict::Unknown);
        assert!(!verdict.confirmed(), "Unknown で撃ってはいけない");
    }

    /// 記録が空でも「一致」にはならない（材料が無いのと同じ扱い）
    #[test]
    fn 記録が空なら確認できない扱いになる() {
        let observed = ObservedProcess {
            command_line: None,
            image_path: Some(std::path::PathBuf::from("/usr/local/bin/tako")),
            start_time_unix: Some(1_700_000_000),
        };
        assert_eq!(
            judge_identity(&observed, ExpectedProcess::default(), |_| true),
            IdentityVerdict::Unknown,
            "記録が無ければ照合できる材料も無い"
        );
    }

    /// コマンドラインが規則に合わなければ `Mismatch`（他の材料が一致していても）
    #[test]
    fn コマンドラインが規則に合わなければ別プロセス扱いになる() {
        let observed = ObservedProcess {
            command_line: Some("C:\\Windows\\System32\\notepad.exe".into()),
            image_path: Some(std::path::PathBuf::from("C:\\bin\\tako.exe")),
            start_time_unix: Some(1_700_000_000),
        };
        let expected = ExpectedProcess {
            exe: Some("C:\\bin\\tako.exe"),
            start_time_unix: Some(1_700_000_000),
        };
        assert_eq!(
            judge_identity(&observed, expected, |c| c.contains("remote serve")),
            IdentityVerdict::Mismatch
        );
    }

    /// 実行ファイルの**名前**が違えば `Mismatch`。パスの形の違いでは落ちない
    #[test]
    fn 実行ファイルは名前で照合する() {
        let same_name_other_path = ObservedProcess {
            image_path: Some(std::path::PathBuf::from(
                "/Applications/tako.app/Contents/MacOS/tako",
            )),
            ..ObservedProcess::default()
        };
        assert_eq!(
            judge_identity(
                &same_name_other_path,
                ExpectedProcess {
                    exe: Some("/Users/testuser/.local/bin/tako"),
                    start_time_unix: None,
                },
                |_| true
            ),
            IdentityVerdict::Confirmed,
            "symlink / 実体で経路が違っても同じプロセス"
        );
        // 拡張子と大文字小文字は無視する（Windows の `TAKO.EXE`）
        let windows_case = ObservedProcess {
            image_path: Some(std::path::PathBuf::from("C:\\bin\\TAKO.EXE")),
            ..ObservedProcess::default()
        };
        assert_eq!(
            judge_identity(
                &windows_case,
                ExpectedProcess {
                    exe: Some("C:\\bin\\tako.exe"),
                    start_time_unix: None,
                },
                |_| true
            ),
            IdentityVerdict::Confirmed
        );
        let other = ObservedProcess {
            image_path: Some(std::path::PathBuf::from("C:\\Windows\\notepad.exe")),
            ..ObservedProcess::default()
        };
        assert_eq!(
            judge_identity(
                &other,
                ExpectedProcess {
                    exe: Some("C:\\bin\\tako.exe"),
                    start_time_unix: None,
                },
                |_| true
            ),
            IdentityVerdict::Mismatch
        );
    }

    /// 記録より後ろへは `START_TIME_SLACK_SECS` まで許し、それを超えたら `Mismatch`
    #[test]
    fn 起動時刻は許容差までしか許さない() {
        let at = |secs: u64| ObservedProcess {
            start_time_unix: Some(secs),
            ..ObservedProcess::default()
        };
        let expected = ExpectedProcess {
            exe: None,
            start_time_unix: Some(1_700_000_000),
        };
        for delta in [0, START_TIME_SLACK_SECS] {
            assert_eq!(
                judge_identity(&at(1_700_000_000 + delta), expected, |_| true),
                IdentityVerdict::Confirmed,
                "{delta} 秒差は同じプロセス"
            );
            assert_eq!(
                judge_identity(&at(1_700_000_000 - delta), expected, |_| true),
                IdentityVerdict::Confirmed,
                "-{delta} 秒差は同じプロセス"
            );
        }
        assert_eq!(
            judge_identity(
                &at(1_700_000_000 + START_TIME_SLACK_SECS + 1),
                expected,
                |_| true
            ),
            IdentityVerdict::Mismatch,
            "許容差を 1 秒超えたら別プロセス"
        );
        // 記録が 0（起動時刻を書けなかった daemon）と生きているプロセスは一致しない
        assert_eq!(
            judge_identity(
                &at(1_700_000_000),
                ExpectedProcess {
                    exe: None,
                    start_time_unix: Some(0)
                },
                |_| true
            ),
            IdentityVerdict::Mismatch
        );
    }

    /// #2466: 記録より**前**に起動していれば、何秒前でも同じプロセス。
    ///
    /// 記録は起動の後に本人が書く（remote daemon は tailscale の serve を張り終えてから）。
    /// 起動直後の tailscale が遅く間が 5 秒を超えた daemon を、旧実装（両側 ±5 秒）は
    /// 「pid の再利用」と判定して止められなかった。後ろ側（記録より後の起動 = 再利用）は
    /// 従来どおり弾く
    #[test]
    fn 記録より前に起動していれば何秒前でも同じプロセス() {
        let recorded = 1_700_000_000;
        let expected = ExpectedProcess {
            exe: None,
            start_time_unix: Some(recorded),
        };
        for before in [START_TIME_SLACK_SECS + 1, 8, 60, 12 * 3600] {
            let observed = ObservedProcess {
                start_time_unix: Some(recorded - before),
                ..ObservedProcess::default()
            };
            assert_eq!(
                judge_identity(&observed, expected, |_| true),
                IdentityVerdict::Confirmed,
                "記録の {before} 秒前に起動した = 記録を書いた本人"
            );
            assert!(started_before_record(recorded - before, recorded));
        }
        assert!(
            !started_before_record(recorded + START_TIME_SLACK_SECS + 1, recorded),
            "記録より後に起動した = pid を再利用した別のプロセス"
        );
        assert!(
            started_before_record(u64::MAX, u64::MAX),
            "記録が上限でも桁あふれしない"
        );
    }

    /// 実機の OS へ問い合わせる経路。**自分自身なら材料が引けること**を見る
    /// （どの材料が引けるかは OS で違うので、引ける材料の中身だけを確かめる）
    #[test]
    fn 自分の正体の材料を引ける() {
        let me = observe_identity(std::process::id());
        let exe = std::env::current_exe().expect("自分の exe パス");
        assert_eq!(
            me.image_path.as_deref().map(stem_of_path),
            Some(stem_of(&exe.to_string_lossy())),
            "自分の実行ファイル名は引ける（macOS / Windows 共通）"
        );
        assert!(
            me.start_time_unix.is_some_and(|t| t > 1_600_000_000),
            "自分の起動時刻は引ける: {:?}",
            me.start_time_unix
        );
        if cfg!(windows) {
            assert!(
                me.command_line
                    .as_deref()
                    .is_some_and(|c| !c.trim().is_empty()),
                "Windows は自分のコマンドラインを引ける"
            );
        } else {
            assert_eq!(me.command_line, None, "unix には引く手段が無い");
        }
        // 記録した正体（自分自身）と突き合わせれば Confirmed になる
        let exe_str = exe.to_string_lossy().to_string();
        let expected = ExpectedProcess {
            exe: Some(exe_str.as_str()),
            start_time_unix: me.start_time_unix,
        };
        assert_eq!(
            judge_identity(&me, expected, |_| true),
            IdentityVerdict::Confirmed
        );
        // 居ない pid からは材料が 1 つも引けない = 確認できない
        let gone = observe_identity(99_999_999);
        assert_eq!(gone, ObservedProcess::default());
        assert_eq!(
            judge_identity(&gone, expected, |_| true),
            IdentityVerdict::Unknown
        );
    }

    /// テスト側のヘルパ（`stem_of` は非公開なのでパスからも同じ語を作る）
    fn stem_of_path(path: &std::path::Path) -> String {
        stem_of(&path.to_string_lossy())
    }
}

/// プラットフォームを問わず走るテスト（純粋関数 + 実機の検知 e2e）
#[cfg(test)]
mod portable_tests {
    use super::*;

    fn proc(pid: u32, ppid: u32, name: &str) -> ProcEntry {
        ProcEntry {
            pid,
            ppid,
            name: name.to_string(),
        }
    }

    fn listener(pid: u32, port: u16) -> TcpListenEntry {
        TcpListenEntry { port, pid }
    }

    #[test]
    fn 子孫のlistenだけがそのペインのポートになる() {
        let procs = vec![
            proc(100, 1, "pwsh.exe"),
            proc(200, 100, "node.exe"),
            proc(300, 1, "other.exe"),
        ];
        let listeners = vec![listener(200, 5173), listener(300, 8080)];
        let grouped = group_by_root(&procs, &listeners, &[100]);
        let ports = grouped.get(&100).expect("ペイン 100 のポートが無い");
        assert_eq!(ports.len(), 1);
        assert_eq!(ports[0].port, 5173);
        assert_eq!(ports[0].pid, 200);
        assert_eq!(ports[0].process, "node.exe");
        assert!(
            !grouped.contains_key(&300),
            "キーに渡していないプロセスは結果に出ない"
        );
    }

    #[test]
    fn 同一ポートのipv4とipv6は1件に畳まれポート昇順に並ぶ() {
        let procs = vec![proc(100, 1, "pwsh.exe"), proc(200, 100, "node.exe")];
        // IPv4 / IPv6 の両待ち受け（同じポートが 2 行で返る）+ 別ポート
        let listeners = vec![
            listener(200, 8080),
            listener(200, 3000),
            listener(200, 8080),
        ];
        let ports = group_by_root(&procs, &listeners, &[100]);
        let ports = &ports[&100];
        assert_eq!(
            ports.iter().map(|p| p.port).collect::<Vec<_>>(),
            vec![3000, 8080]
        );
    }

    #[test]
    fn 器そのもののlistenは落とすが器の下のdevサーバーは拾う() {
        // psmux は「クライアントの子」としてサーバーを起こし、その IPC に
        // TCP ループバックを使う（#724）。ペインの PTY 直下の子 = クライアントなので、
        // 器つきの全ペインが必ず 1 個の偽 listen を持つ形になる
        let procs = vec![
            proc(100, 1, "psmux.exe"),   // ペイン直下の子（= キー）
            proc(200, 100, "psmux.exe"), // 器のサーバー。落としたい
            proc(300, 200, "node.exe"),  // 器の下で動く本物の dev サーバー
        ];
        let listeners = vec![listener(200, 63836), listener(300, 5173)];
        let ports = group_by_root(&procs, &listeners, &[100]);
        let ports = &ports[&100];
        assert_eq!(
            ports.iter().map(|p| p.port).collect::<Vec<_>>(),
            vec![5173],
            "器の内部ポートだけが落ち、子孫の走査は止まっていない"
        );
    }

    #[test]
    fn 器しかlistenしていないペインは結果に現れない() {
        // 症状①（全ペインにチップが出る）の直接の再現。落とした結果が空なら
        // そのペインはキーごと結果から消える（= チップが立たない）
        let procs = vec![proc(100, 1, "pwsh.exe"), proc(200, 100, "tmux.exe")];
        let listeners = vec![listener(200, 59000)];
        assert!(group_by_root(&procs, &listeners, &[100]).is_empty());
    }

    #[test]
    fn 名前が取れないlistenは器と断定できないので落とさない() {
        // 権限・レースで名前だけ取れないことがある。そこで落とすと本物を見落とす
        let procs = vec![proc(100, 1, "pwsh.exe")];
        let listeners = vec![listener(200, 5173)]; // pid 200 は procs に居ない
        let ports = group_by_root(&procs, &listeners, &[100]);
        assert!(ports.is_empty(), "そもそも子孫として見えないので対象外");
        let procs = vec![proc(100, 1, "pwsh.exe"), proc(200, 100, "")];
        let ports = group_by_root(&procs, &listeners, &[100]);
        assert_eq!(ports[&100].len(), 1, "名前が空でも報告する");
    }

    #[test]
    fn listenが無いペインは結果に現れない() {
        let procs = vec![proc(100, 1, "pwsh.exe")];
        assert!(group_by_root(&procs, &[], &[100]).is_empty());
    }

    #[test]
    fn 既に終了したpidをキーにしても壊れない() {
        // スキャンとペイン終了のレース。空の結果になるだけで panic しない
        let procs = vec![proc(100, 1, "pwsh.exe")];
        let listeners = vec![listener(100, 5173)];
        assert!(group_by_root(&procs, &listeners, &[999_999]).is_empty());
    }

    #[test]
    fn u32に収まらないキーは無視する() {
        // macOS の rdev をそのまま渡されても panic しない（キーは不透明 u64）
        let procs = vec![proc(100, 1, "pwsh.exe")];
        let listeners = vec![listener(100, 5173)];
        assert!(group_by_root(&procs, &listeners, &[u64::MAX]).is_empty());
    }

    #[test]
    fn プロセス名が取れなくてもポートは返す() {
        // 権限不足などで名前だけ取れない場合（macOS 実装も空文字にする）
        let listeners = vec![listener(200, 5173)];
        let procs = vec![proc(100, 1, "pwsh.exe"), proc(200, 100, "")];
        let ports = group_by_root(&procs, &listeners, &[100]);
        assert_eq!(ports[&100][0].process, "");
    }

    #[test]
    fn キーが空ならスキャンしない() {
        assert!(scan(&[]).is_empty());
    }

    #[test]
    fn pane_keyは材料が無ければnone() {
        assert!(pane_key(None, None, None).is_none());
        // 子 pid 0（System Idle Process）は配下判定の材料にしない
        assert!(pane_key(None, Some(0), None).is_none());
        assert!(pane_key(None, None, Some(0)).is_none());
    }

    // ── #2935: 器へ再 attach したペインのキーの根 ─────────────────────────────
    //
    // 形は Windows 実機（psmux 3.3.7・11/16）で採ったプロセスの親子をそのまま写す:
    //
    //   tako-app (新)
    //   ├─ tmux.exe（クライアント）new-session -A … ← 新しく立てたペイン
    //   │   └─ tmux.exe server
    //   │        └─ pwsh → pwsh → node.exe (:8766)
    //   └─ tmux.exe（クライアント）new-session -A … ← 再 attach したペイン（子が無い）
    //   tmux.exe server  parent=旧クライアント（もう居ない）
    //      └─ pwsh → pwsh → node.exe (:8765)
    //
    // psmux は名前を `tmux.exe` で名乗る（winget / scoop の導入）。器の内部ポート（#724）も
    // サーバーごとに 1 本ずつ LISTEN させておく

    /// 新しい tako-app
    const APP: u32 = 1000;
    /// 新しく立てたペインのクライアント・サーバー・中のシェル・dev サーバー
    const FRESH_CLIENT: u32 = 2000;
    const FRESH_SERVER: u32 = 2100;
    const FRESH_SHELL: u32 = 2200;
    const FRESH_NODE: u32 = 2400;
    /// 再 attach したペインのクライアント（子が無い）・死んだ旧クライアント・サーバー・中のシェル・dev サーバー
    const REATTACH_CLIENT: u32 = 3000;
    const DEAD_OLD_CLIENT: u32 = 13088;
    const REATTACH_SERVER: u32 = 3100;
    const REATTACH_SHELL: u32 = 3200;
    const REATTACH_NODE: u32 = 3400;
    /// 器なしの直接ペイン（PTY 直下がシェル）
    const DIRECT_SHELL: u32 = 4000;
    const DIRECT_NODE: u32 = 4100;

    fn reattach_shape() -> (Vec<ProcEntry>, Vec<TcpListenEntry>) {
        let procs = vec![
            proc(APP, 1, "tako-app.exe"),
            proc(FRESH_CLIENT, APP, "tmux.exe"),
            proc(FRESH_SERVER, FRESH_CLIENT, "tmux.exe"),
            proc(FRESH_SHELL, FRESH_SERVER, "pwsh.exe"),
            proc(FRESH_SHELL + 100, FRESH_SHELL, "pwsh.exe"),
            proc(FRESH_NODE, FRESH_SHELL + 100, "node.exe"),
            proc(REATTACH_CLIENT, APP, "tmux.exe"),
            // 旧クライアントはもう居ないので在籍表に載らない（ppid だけが残る）
            proc(REATTACH_SERVER, DEAD_OLD_CLIENT, "tmux.exe"),
            proc(REATTACH_SHELL, REATTACH_SERVER, "pwsh.exe"),
            proc(REATTACH_SHELL + 100, REATTACH_SHELL, "pwsh.exe"),
            proc(REATTACH_NODE, REATTACH_SHELL + 100, "node.exe"),
            proc(DIRECT_SHELL, APP, "pwsh.exe"),
            proc(DIRECT_NODE, DIRECT_SHELL, "node.exe"),
        ];
        let listeners = vec![
            // 器のサーバーの IPC（#724。拾ってはいけない）
            listener(FRESH_SERVER, 63836),
            listener(REATTACH_SERVER, 63901),
            // 器の中・直接ペインの本物の dev サーバー
            listener(FRESH_NODE, 8766),
            listener(REATTACH_NODE, 8765),
            listener(DIRECT_NODE, 5173),
        ];
        (procs, listeners)
    }

    fn ports_of(grouped: &HashMap<u64, Vec<ListenPort>>, key: u64) -> Vec<u16> {
        grouped
            .get(&key)
            .map(|ports| ports.iter().map(|p| p.port).collect())
            .unwrap_or_default()
    }

    #[test]
    fn issue2935_再attachしたペインでも器の中のdevサーバーのポートが集まる() {
        let (procs, listeners) = reattach_shape();
        let key = pid_tree_root(Some(REATTACH_CLIENT), Some(REATTACH_SHELL), false)
            .expect("器のシェルが分かっていればキーになる");
        assert_eq!(
            key,
            u64::from(REATTACH_SHELL),
            "器のペインのキーの根は器の中のシェル（PTY 直下の子 = 新しいクライアントは子を持たない）"
        );
        let grouped = group_by_root(&procs, &listeners, &[key]);
        assert_eq!(
            ports_of(&grouped, key),
            vec![8765],
            "再 attach したペインの dev サーバー（:8765）がそのペインに集まり、器の内部ポートは混ざらない（#2935 / #724）"
        );
        assert_eq!(grouped[&key][0].pid, REATTACH_NODE as i32);
        assert_eq!(grouped[&key][0].process, "node.exe");
    }

    #[test]
    fn issue2935_旧い根では再attachしたペインのdevサーバーを取りこぼす() {
        // A/B の旧アーム（`TAKO_2935_LEGACY=1`）= 修正前の形。#2935 の症状がこの形で再現することを固定する
        let (procs, listeners) = reattach_shape();
        let key = pid_tree_root(Some(REATTACH_CLIENT), Some(REATTACH_SHELL), true)
            .expect("旧アームでも PTY 直下の子がキーになる");
        assert_eq!(key, u64::from(REATTACH_CLIENT));
        let grouped = group_by_root(&procs, &listeners, &[key]);
        assert!(
            ports_of(&grouped, key).is_empty(),
            "旧い根（新しいクライアント）は子を持たないので、器の中の :8765 はどのキーにも入らない: {grouped:?}"
        );
    }

    #[test]
    fn issue2935_新しく立てたペインは根を寄せても今どおり拾う() {
        let (procs, listeners) = reattach_shape();
        let new_key = pid_tree_root(Some(FRESH_CLIENT), Some(FRESH_SHELL), false).unwrap();
        let old_key = pid_tree_root(Some(FRESH_CLIENT), Some(FRESH_SHELL), true).unwrap();
        // 器のシェルを聞けていない間（起こした直後の 1 回目の問い合わせまで）も今どおり
        let before_facts = pid_tree_root(Some(FRESH_CLIENT), None, false).unwrap();
        assert_eq!(before_facts, u64::from(FRESH_CLIENT));
        let grouped = group_by_root(&procs, &listeners, &[new_key, old_key]);
        assert_eq!(ports_of(&grouped, new_key), vec![8766]);
        assert_eq!(
            ports_of(&grouped, old_key),
            vec![8766],
            "クライアントを根にしても器の内部ポート（:63836）は #724 の除外で落ちる"
        );
        assert_eq!(
            ports_of(
                &group_by_root(&procs, &listeners, &[before_facts]),
                before_facts
            ),
            vec![8766]
        );
    }

    #[test]
    fn issue2935_器なしの直接ペインは今どおりpty直下の子が根() {
        let (procs, listeners) = reattach_shape();
        for legacy in [false, true] {
            let key = pid_tree_root(Some(DIRECT_SHELL), None, legacy).unwrap();
            assert_eq!(key, u64::from(DIRECT_SHELL), "legacy={legacy}");
            let grouped = group_by_root(&procs, &listeners, &[key]);
            assert_eq!(ports_of(&grouped, key), vec![5173], "legacy={legacy}");
        }
    }

    #[test]
    fn issue2935_全ペインを1回で走査しても互いのポートが混ざらない() {
        // tako-app の 3 秒の走査はペインのキーをまとめて 1 回で渡す
        let (procs, listeners) = reattach_shape();
        let keys: Vec<u64> = [
            (Some(FRESH_CLIENT), Some(FRESH_SHELL)),
            (Some(REATTACH_CLIENT), Some(REATTACH_SHELL)),
            (Some(DIRECT_SHELL), None),
        ]
        .into_iter()
        .map(|(child, shell)| pid_tree_root(child, shell, false).unwrap())
        .collect();
        let grouped = group_by_root(&procs, &listeners, &keys);
        assert_eq!(ports_of(&grouped, keys[0]), vec![8766]);
        assert_eq!(ports_of(&grouped, keys[1]), vec![8765]);
        assert_eq!(ports_of(&grouped, keys[2]), vec![5173]);
        assert_eq!(grouped.len(), 3);
    }

    #[test]
    fn issue2935_器のシェルがpid0なら無いものとしてpty直下の子へ戻る() {
        assert_eq!(
            pid_tree_root(Some(REATTACH_CLIENT), Some(0), false),
            Some(u64::from(REATTACH_CLIENT))
        );
        assert_eq!(pid_tree_root(Some(0), Some(0), false), None);
        assert_eq!(pid_tree_root(None, None, false), None);
        // 器のシェルだけ分かっている（PTY 直下の子が取れない環境）ならそれを根にする
        assert_eq!(
            pid_tree_root(None, Some(REATTACH_SHELL), false),
            Some(u64::from(REATTACH_SHELL))
        );
        assert_eq!(pid_tree_root(None, Some(REATTACH_SHELL), true), None);
    }

    #[test]
    fn issue2935_器のシェルが先に死んでいても壊れない() {
        // 走査とペイン終了のレース: 器のシェルが在籍表から消えていたら、そのキーは空になるだけ
        let (mut procs, listeners) = reattach_shape();
        procs.retain(|p| p.pid != REATTACH_SHELL);
        let key = pid_tree_root(Some(REATTACH_CLIENT), Some(REATTACH_SHELL), false).unwrap();
        let grouped = group_by_root(&procs, &listeners, &[key]);
        // 消えたシェルの子は ppid で辿れる（Windows の ppid は親が死んでも書き換わらない）。
        // panic せず、器の内部ポートも混ざらない
        assert_eq!(ports_of(&grouped, key), vec![8765]);
        // 中身ごと居なくなった（器が終わった）なら空になるだけ
        procs.retain(|p| p.ppid != REATTACH_SHELL && p.ppid != REATTACH_SHELL + 100);
        assert!(group_by_root(&procs, &listeners, &[key]).is_empty());
    }

    /// macOS のキーは制御端末の rdev で、器の中のシェルの pid は使わない（#2935 は Windows だけを変える）
    #[cfg(target_os = "macos")]
    #[test]
    fn issue2935_macosのキーは器のシェルのpidに依らない() {
        // 実在する tty（/dev/tty は誰でも stat できる）で rdev を作る
        let rdev = tty_rdev("/dev/tty").expect("/dev/tty の rdev が取れる");
        for shell in [None, Some(REATTACH_SHELL), Some(0)] {
            assert_eq!(
                pane_key(Some("/dev/tty"), Some(REATTACH_CLIENT), shell),
                Some(rdev),
                "shell={shell:?}"
            );
            assert_eq!(pane_key(None, Some(REATTACH_CLIENT), shell), None);
        }
    }

    /// Windows の `pane_key` が器のシェルを根にする（`pid_tree_root` の配線。A/B の env が無い CI で走る）
    #[cfg(windows)]
    #[test]
    fn issue2935_windowsのpane_keyは器のシェルを根にする() {
        if issue2935_legacy() {
            // A/B の旧アームで回しているときは旧い根であることを見る
            assert_eq!(
                pane_key(None, Some(REATTACH_CLIENT), Some(REATTACH_SHELL)),
                Some(u64::from(REATTACH_CLIENT))
            );
            return;
        }
        assert_eq!(
            pane_key(None, Some(REATTACH_CLIENT), Some(REATTACH_SHELL)),
            Some(u64::from(REATTACH_SHELL)),
            "器のペインは器の中のシェルが根（#2935）"
        );
        assert_eq!(
            pane_key(None, Some(DIRECT_SHELL), None),
            Some(u64::from(DIRECT_SHELL)),
            "器なしのペインは PTY 直下の子が根（#524 のまま）"
        );
    }

    /// 実機の検知 e2e。**自分で listen して自分で検知する**ので、
    /// 構造体レイアウトの転記ミス・バイトオーダーの誤りはここで露見する
    #[cfg(windows)]
    #[test]
    fn 自プロセスのlistenポートを検知できる() {
        let l4 = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let p4 = l4.local_addr().unwrap().port();
        let l6 = std::net::TcpListener::bind("[::1]:0").unwrap();
        let p6 = l6.local_addr().unwrap().port();
        let me = std::process::id() as i32;

        let found = listening_ports_of_pid(me);
        assert!(
            found.iter().any(|p| p.port == p4),
            "IPv4 の listen ポート {p4} が検知されない（検知結果: {found:?}）"
        );
        assert!(
            found.iter().any(|p| p.port == p6),
            "IPv6 の listen ポート {p6} が検知されない（検知結果: {found:?}）"
        );
        assert!(found
            .iter()
            .all(|p| p.process.to_ascii_lowercase().ends_with(".exe")));

        drop(l4);
        drop(l6);
        let found = listening_ports_of_pid(me);
        assert!(
            !found.iter().any(|p| p.port == p4 || p.port == p6),
            "閉じたポートが残っている: {found:?}"
        );
    }

    /// 接続済み（ESTABLISHED）は LISTEN ではないので出てこない
    #[cfg(windows)]
    #[test]
    fn 接続済みソケットはlistenとして検知しない() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let client = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        let (_server, _) = l.accept().unwrap();
        let client_port = client.local_addr().unwrap().port();
        let me = std::process::id() as i32;
        let found: Vec<u16> = listening_ports_of_pid(me).iter().map(|p| p.port).collect();
        assert!(found.contains(&port), "listen 側は検知される");
        assert!(
            !found.contains(&client_port),
            "接続済みクライアント側は検知されない"
        );
    }

    /// `scan` の実機経路（子孫の判定 + テーブル取得）を自プロセスで通す
    #[cfg(windows)]
    #[test]
    fn scanは自プロセスをrootにすると自分のlistenを拾う() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let key = pane_key(None, Some(std::process::id()), None).expect("自 pid がキーになる");
        let scanned = scan(&[key]);
        let ports = scanned.get(&key).expect("自プロセスのポートが取れない");
        let mine = ports
            .iter()
            .find(|p| p.port == port)
            .unwrap_or_else(|| panic!("listen 中の {port} が scan で拾えない: {ports:?}"));
        // キーの持ち主に正しく紐付いていること（別プロセスのポートを混ぜていない）。
        // 同じテストバイナリの子プロセスが listen していれば結果に混ざりうるので、
        // 「全件が自分」ではなく「自分のポートが自分の pid で返る」を検査する
        assert_eq!(mine.pid, std::process::id() as i32);
    }

    /// 存在しない pid・権限の無いシステムプロセスを対象にしても panic しない
    #[cfg(windows)]
    #[test]
    fn 存在しないpidやシステムプロセスでも壊れない() {
        assert!(listening_ports_of_pid(0x7fff_fff0).is_empty());
        assert!(listening_ports_of_pid(-1).is_empty());
        // pid 4 = System。LSASS 等の LISTEN はこの pid の配下ではないので空、
        // かつ OpenProcess を使わないので権限エラーにもならない
        let _ = listening_ports_of_pid(4);
        assert!(scan(&[0x7fff_fff0]).is_empty());
    }
}

/// #3010: ソケット表が呼び手自身のソケットしか返さない形（macOS 27）でも、別プロセス（root /
/// 別の権限境界）が張ったループバック接続の持ち主を nettop で引ける。所有者と名前のゲートは
/// `tako-control::platform::local_endpoint` の単体テストが持つ
#[cfg(test)]
mod issue3010_tests {
    use super::{nettop_peer_pid, resolve_loopback_peer, LoopbackPeer, PeerLookup};

    /// 接続元（serve の中継元）の手元のポート
    const P: u16 = 61464;
    /// daemon の待ち受け
    const L: u16 = 61064;

    fn row(peer: u16, local: u16, state: &str) -> String {
        format!("tcp4 127.0.0.1:{peer}<->127.0.0.1:{local},{state},")
    }

    #[test]
    fn nettopの出力から4つ組の持ち主のpidを引く() {
        let text = [
            ",state,".to_string(),
            "launchd.1,,".to_string(),
            "tcp4 127.0.0.1:631<->*:*,Listen,".to_string(),
            "tailscaled.412,,".to_string(),
            row(P, L, "Established"),
            "tako.900,,".to_string(),
            row(L, P, "Established"),
        ]
        .join("\n");
        assert_eq!(nettop_peer_pid(&text, P, L), Some(412));
        // 向きを逆にすると別のソケット（受け側 = daemon）を指す = 4 つ組をそのまま照合している
        assert_eq!(nettop_peer_pid(&text, L, P), Some(900));
        assert_eq!(nettop_peer_pid(&text, P, 1), None, "無い 4 つ組");
        assert_eq!(nettop_peer_pid("", P, L), None, "空の出力");
    }

    #[test]
    fn 名前に点やカンマが入ってもpidは右端から読む() {
        let text = format!("io.tailscale.ip.977,,\n{}", row(P, L, "Established"));
        assert_eq!(nettop_peer_pid(&text, P, L), Some(977));
        let text = format!("a,b.c.55,,\n{}", row(P, L, "Established"));
        assert_eq!(nettop_peer_pid(&text, P, L), Some(55));
    }

    /// 名前は利用者が付けられる。行頭の語で行の種類を決めると、`tcp4 …<->…` という名前の
    /// プロセスが自分の行を「接続の行」に見せ、直後の自分の接続を前のプロセス（tailscaled）へ
    /// 付け替えられる。状態の欄で見分けるので、接続は必ず自分の pid に付く
    #[test]
    fn 名前で接続の行を装っても持ち主は付け替わらない() {
        for forged in [
            format!("tcp4 127.0.0.1:{P}<->127.0.0.1:{L}"),
            "tcp4 a<->b,Established".to_string(),
        ] {
            let text = [
                "tailscaled.412,,".to_string(),
                row(1, 2, "Established"),
                format!("{forged}.666,,"),
                row(P, L, "Established"),
            ]
            .join("\n");
            assert_eq!(
                nettop_peer_pid(&text, P, L),
                Some(666),
                "名前 `{forged}` で接続が tailscaled へ付け替わった"
            );
        }
    }

    #[test]
    fn 持ち主の分からない行と曖昧な行は引けない() {
        // プロセスの行より前の接続の行
        assert_eq!(nettop_peer_pid(&row(P, L, "Established"), P, L), None);
        // pid の読めないプロセスの行の後ろ
        let text = format!("tailscaled.412,,\nweird,,\n{}", row(P, L, "Established"));
        assert_eq!(nettop_peer_pid(&text, P, L), None);
        // pid 0
        let text = format!("kernel_task.0,,\n{}", row(P, L, "Established"));
        assert_eq!(nettop_peer_pid(&text, P, L), None);
        // 同じ 4 つ組が別の pid で 2 行
        let text = format!(
            "tailscaled.412,,\n{}\nother.77,,\n{}",
            row(P, L, "Established"),
            row(P, L, "TimeWait")
        );
        assert_eq!(nettop_peer_pid(&text, P, L), None);
        // 同じ pid なら 1 つに決まる
        let text = format!(
            "tailscaled.412,,\n{}\n{}",
            row(P, L, "Established"),
            row(P, L, "Established")
        );
        assert_eq!(nettop_peer_pid(&text, P, L), Some(412));
    }

    #[test]
    fn ipv4のループバック同士の4つ組だけを照合する() {
        let text = format!(
            "x.5,,\ntcp6 127.0.0.1:{P}<->127.0.0.1:{L},Established,\n\
             y.6,,\ntcp4 127.0.0.12:{P}<->127.0.0.1:{L},Established,\n\
             z.7,,\ntcp4 127.0.0.1:{P}<->127.0.0.1:{L}0,Established,"
        );
        assert_eq!(nettop_peer_pid(&text, P, L), None);
    }

    fn peer(pid: u32, via: PeerLookup) -> LoopbackPeer {
        LoopbackPeer {
            pid,
            uid: Some(0),
            via,
        }
    }

    #[test]
    fn ソケット表で引けなければnettopへ落ちる() {
        let list = peer(10, PeerLookup::SocketList);
        let top = peer(20, PeerLookup::Nettop);
        assert_eq!(
            resolve_loopback_peer(
                || Some(list),
                || panic!("表で引けたら nettop は起こさない"),
                false
            ),
            Some(list)
        );
        assert_eq!(
            resolve_loopback_peer(|| None, || Some(top), false),
            Some(top)
        );
        assert_eq!(resolve_loopback_peer(|| None, || None, false), None);
    }

    /// A/B（`TAKO_3010_LEGACY=1`）は修正前の形 = 表で引けなければ `None`（nettop を起こさない）
    #[test]
    fn 修正前の形ではnettopへ落ちない() {
        assert_eq!(
            resolve_loopback_peer(|| None, || panic!("修正前の形は nettop を起こさない"), true),
            None
        );
    }

    /// 別プロセス（curl）に待ち受けへ繋がせ、要求を読まずに接続を開けたままにする
    #[cfg(target_os = "macos")]
    struct Connected {
        child: std::process::Child,
        _listener: std::net::TcpListener,
        _accepted: std::net::TcpStream,
        peer_port: u16,
        local_port: u16,
    }

    #[cfg(target_os = "macos")]
    fn connect_from_child() -> Connected {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("listen");
        let local_port = listener.local_addr().expect("listen addr").port();
        let mut curl = std::process::Command::new("/usr/bin/curl");
        let child = crate::platform::process::no_console_window(&mut curl)
            .args(["-s", "--max-time", "30"])
            .arg(format!("http://127.0.0.1:{local_port}/"))
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("curl を起こせる");
        let (accepted, addr) = listener.accept().expect("accept");
        Connected {
            child,
            _listener: listener,
            _accepted: accepted,
            peer_port: addr.port(),
            local_port,
        }
    }

    #[cfg(target_os = "macos")]
    impl Drop for Connected {
        fn drop(&mut self) {
            // 自分で起こした子の pid だけを畳む
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    /// 報告の形（#3010）: 表が呼び手自身のソケットしか返さないと、別プロセスが張った接続は
    /// 表に載らず修正前は `None` = `peer_unresolved`。nettop は同じ接続の持ち主の pid と uid を引く
    #[cfg(target_os = "macos")]
    #[test]
    fn 別プロセスの接続はソケット表に載らなくてもnettopで引ける() {
        let c = connect_from_child();
        let (p, l) = (c.peer_port, c.local_port);
        assert_eq!(
            super::imp::socket_list_peer(p, l, true),
            None,
            "自分のソケットだけの表（macOS 27 の形）には curl の接続が載らない"
        );
        assert!(
            super::imp::socket_list_peer(p, l, false).is_some_and(|x| x.pid == c.child.id()),
            "この macOS の全体の表には載る（注入が無ければ従来の口で引ける）"
        );
        let got = super::imp::nettop_peer(p, l).expect("nettop で curl の接続を引ける");
        assert_eq!(got.pid, c.child.id(), "持ち主は curl");
        assert_eq!(got.uid, super::current_uid(), "uid はその pid の実効 uid");
        assert_eq!(got.via, PeerLookup::Nettop);
        let fixed = resolve_loopback_peer(
            || super::imp::socket_list_peer(p, l, true),
            || super::imp::nettop_peer(p, l),
            false,
        );
        assert_eq!(fixed, Some(got), "修正後の順は nettop で引く");
        let legacy = resolve_loopback_peer(
            || super::imp::socket_list_peer(p, l, true),
            || super::imp::nettop_peer(p, l),
            true,
        );
        assert_eq!(legacy, None, "修正前の形は引けない = peer_unresolved");
    }

    /// 境界: 接続の直後に持ち主が消えたら、nettop の口は引けない（接続を即閉じて素通りさせない）
    #[cfg(target_os = "macos")]
    #[test]
    fn 接続の直後に消えたプロセスはnettopでも引けない() {
        let mut c = connect_from_child();
        c.child.kill().expect("curl を止める");
        c.child.wait().expect("curl を刈る");
        assert_eq!(super::imp::nettop_peer(c.peer_port, c.local_port), None);
    }

    /// root のプロセスが張ったループバック接続（tailscale の拡張・システムのデーモン）が手元にあれば、
    /// nettop の口が持ち主と uid 0 を引けることを確かめる。無ければ走ったかどうかを 1 行出して
    /// 見送る（`I3010_REQUIRE_ROOT_PEER=1` なら見送りを失敗にする）
    #[cfg(target_os = "macos")]
    #[test]
    fn rootが張った接続もnettopで持ち主とuidを引ける() {
        let out = crate::probe::output_with_timeout(
            super::NETTOP,
            &super::NETTOP_ARGS,
            super::NETTOP_BUDGET,
        )
        .into_output()
        .expect("nettop が答える");
        let text = String::from_utf8_lossy(&out.stdout);
        let mut owner: Option<u32> = None;
        let mut candidate = None;
        for line in text.lines() {
            let fields: Vec<&str> = line.split(',').collect();
            if fields.len() < 3 || fields[fields.len() - 2].is_empty() {
                owner = line
                    .trim_end_matches(',')
                    .rsplit_once('.')
                    .and_then(|(_, pid)| pid.parse().ok());
                continue;
            }
            let Some(pair) = fields[0].strip_prefix("tcp4 127.0.0.1:") else {
                continue;
            };
            let Some((p, l)) = pair.split_once("<->127.0.0.1:") else {
                continue;
            };
            let (Ok(p), Ok(l), Some(pid)) = (p.parse::<u16>(), l.parse::<u16>(), owner) else {
                continue;
            };
            let root = super::macos::short_info(pid as i32).is_some_and(|(_, uid, _)| uid == 0);
            if root && fields[1] == "Established" {
                candidate = Some((pid, p, l));
                break;
            }
        }
        let Some((pid, p, l)) = candidate else {
            eprintln!("[issue3010] root のループバック接続: 手元に無いので見送った");
            assert!(
                std::env::var_os("I3010_REQUIRE_ROOT_PEER").is_none(),
                "I3010_REQUIRE_ROOT_PEER=1 なのに root のループバック接続が無かった"
            );
            return;
        };
        eprintln!("[issue3010] root のループバック接続: 走った");
        let got = super::imp::nettop_peer(p, l).expect("root の接続も nettop で引ける");
        assert_eq!((got.pid, got.uid), (pid, Some(0)));
        assert_eq!(got.via, PeerLookup::Nettop);
    }
}
