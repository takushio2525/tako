//! tailscale — Tailscale CLI の検出・setup 状態判定・serve 管理・ts.net URL 解決
//!
//! tako remote の transport は Tailscale Serve 一本（Issue #282 / 計画 §1）。
//! 状態判定・コマンド仕様の実測根拠は `.agent/investigations/tailscale-serve-poc.md`
//! （弾 0）が正。setup 状態の判定関数（`setup_status`）は `tako remote start` の
//! 起動前チェックと、弾 6 の `tako remote setup` ウィザードの両方が共有する。

use serde_json::Value;

/// tailscale CLI の探索候補。PATH → brew 標準 → App Store 版 / brew cask 版
/// （App Store 版は .app 同梱バイナリが CLI を兼ねる。弾 0 項目 5）。
/// Windows はこの後ろにインストーラの既定の置き場が足される（[`detection_candidates`]。#2772）
const TAILSCALE_CANDIDATES: &[&str] = &[
    "tailscale",
    "/opt/homebrew/bin/tailscale",
    "/usr/local/bin/tailscale",
    "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
];

/// tailscale コマンドの実行タイムアウト。LocalAPI の Unix socket 呼び出しは
/// 通常数十 ms で返るが、デーモンの応答不能時に remote start を永久に
/// ブロックさせないための上限
const TAILSCALE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// tailscale CLI の検出結果（#1797）。**「在るが動かない」を「無い」と分けて持つ**。
///
/// `tako setup` の依存チェック段（`setup_deps::resolve`）と remote の段
/// （[`find_tailscale`] → `remote_setup::check_status`）はどちらもこれを読む。
/// 依存段が PATH だけで探していた頃は、PATH の外に CLI がある App Store 版を
/// 「見つかりません」と判定して `--yes` で brew 版まで入れていた（2 系統の同居 = #1038 の条件）。
///
/// `tako setup` は依存段で 1 回引いた答えを末尾の 1 行まで使い回す（#1816。上限 10 秒の
/// 検出を 1 回の実行で何度も待たない）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Detection {
    /// `--version` が上限内に正常終了した（remote はこれだけを使う）
    Runnable(String),
    /// 起動はできたが `--version` が上限内に正常終了しなかった（固まる / 非 0）。
    /// **導入済みとして扱う**: ここで「未導入」と言うと 2 系統目を入れさせる
    Unrunnable(String),
    /// どの候補も起動できず、ログインシェルの PATH にも無かった
    Absent,
    /// どの候補も起動できず、ログインシェルへの問い合わせ（#1816）を上限で打ち切った =
    /// **無いとは確かめられなかった**。導入へは進まない（#1533 と同じ扱い。入っているかも
    /// しれないものを `--yes` で入れ直さない）
    Unconfirmed(tako_core::probe::TimeoutNotice),
}

impl Detection {
    /// remote が使える CLI（[`find_tailscale`] の答え）
    pub fn into_runnable(self) -> Option<String> {
        match self {
            Self::Runnable(path) => Some(path),
            Self::Unrunnable(_) | Self::Absent | Self::Unconfirmed(_) => None,
        }
    }

    /// 在る CLI（動くかは問わない。依存段の「導入済みか」の答え）
    pub fn into_present(self) -> Option<String> {
        match self {
            Self::Runnable(path) | Self::Unrunnable(path) => Some(path),
            Self::Absent | Self::Unconfirmed(_) => None,
        }
    }

    /// 無いと確かめられなかったときの打ち切りの知らせ（#1816）
    pub fn unconfirmed(&self) -> Option<&tako_core::probe::TimeoutNotice> {
        match self {
            Self::Unconfirmed(notice) => Some(notice),
            _ => None,
        }
    }

    /// 機械可読の 1 語（`check_status` の tailscale 項目・`run` の `tailscale_detect` 段の `status`。#1816）
    pub fn slug(&self) -> &'static str {
        match self {
            Self::Runnable(_) => "ok",
            Self::Unrunnable(_) => "unrunnable",
            Self::Absent => "missing",
            Self::Unconfirmed(_) => "unknown",
        }
    }
}

/// 「在るが動かない」ときに人へ添える次の一手（`tako setup` の依存段・`tako remote setup` の
/// [1/5]・MCP `tako_remote_setup` が同じ文面を出す。#1797 / #1816）。入れ直すと 2 系統目になる
pub const UNRUNNABLE_HINT: &str = "入れ直す前に、Tailscale の起動し直しか更新を試してください";

/// [`UNRUNNABLE_HINT`] を表示言語で（`tako check-health` / `tako setup --check` の依存の行。#2365）
pub fn unrunnable_hint_in(lang: tako_core::i18n::Lang) -> &'static str {
    match lang {
        tako_core::i18n::Lang::Ja => UNRUNNABLE_HINT,
        tako_core::i18n::Lang::En => "Before reinstalling, try restarting or updating Tailscale",
    }
}

/// 候補 1 つを試した結果
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CandidateProbe {
    Runnable,
    Unrunnable,
    Absent,
}

/// tailscale CLI を検出する（**検出の正本**。#1797）。`TAKO_TAILSCALE_BIN` で差し替え可能
/// （テスト・検証用。存在しないパスを指定すれば「未導入」を偽装できる。素の名前を指定すると
/// PATH → ログインシェルの PATH の順に引く = 既定の `tailscale` 候補と同じ規則）
pub fn detect_tailscale() -> Detection {
    let probe = |c: &str| probe_candidate(c, TAILSCALE_TIMEOUT);
    let try_bare = try_unresolved_bare();
    match std::env::var("TAKO_TAILSCALE_BIN") {
        // 明示指定は候補探索をせず、その名前 / パスだけを試す
        Ok(bin) => pick_candidate(
            &[bin.as_str()],
            process_path_lookup,
            try_bare,
            login_shell_lookup,
            probe,
        ),
        Err(_) => {
            let candidates = detection_candidates(cfg!(windows), |key| std::env::var_os(key));
            let candidates: Vec<&str> = candidates.iter().map(String::as_str).collect();
            pick_candidate(
                &candidates,
                process_path_lookup,
                try_bare,
                login_shell_lookup,
                probe,
            )
        }
    }
}

/// 検出の候補（**純関数**。OS と環境変数の引き方を差し替えて両 OS の形を検査する。#2772）。
///
/// 固定の候補（[`TAILSCALE_CANDIDATES`]）の後ろに、この OS のインストーラの既定の置き場
/// （[`install_paths_for`]）を足す（既に在れば足さない）。Windows の `exe::find` が見るのは
/// このプロセスの PATH だけなので、Tailscale より先に起動した GUI と、そこから起こした remote daemon は
/// PATH が古いまま `tailscale` を引けない（setup が winget で入れた直後の再検出も同じ）。#2772 前の
/// Windows は固定の候補が macOS の置き場だけで、`%ProgramFiles%\Tailscale\tailscale.exe` を
/// 隔離の門（[`real_candidate_paths`]）でしか引いていなかった。置き場は門と同じ 1 実装を引く
pub(crate) fn detection_candidates(
    windows: bool,
    var: impl Fn(&str) -> Option<std::ffi::OsString>,
) -> Vec<String> {
    let mut out: Vec<String> = TAILSCALE_CANDIDATES.iter().map(|c| c.to_string()).collect();
    for path in install_paths_for(windows, var) {
        // 候補は文字列で試すので、UTF-8 で表せない置き場は載せない（起こせる形にならない）
        let Some(path) = path.to_str() else {
            continue;
        };
        if !out.iter().any(|c| c == path) {
            out.push(path.to_string());
        }
    }
    out
}

/// この OS のインストーラの既定の置き場（#2772: 検出の候補 [`detection_candidates`] と
/// 隔離の門 [`real_candidate_paths`] が同じこの 1 実装を引く）。Windows は [`windows_install_paths`]、
/// それ以外の OS は固定の候補に含まれているので足さない
pub(crate) fn install_paths_for(
    windows: bool,
    var: impl Fn(&str) -> Option<std::ffi::OsString>,
) -> Vec<std::path::PathBuf> {
    if windows {
        windows_install_paths(var)
    } else {
        Vec::new()
    }
}

/// tailscale CLI のパスを解決する（remote が使う = 実行できるものだけ）
pub fn find_tailscale() -> Option<String> {
    detect_tailscale().into_runnable()
}

/// 本物の tailscale の CLI の置き場（#2619: 隔離の門が `TAKO_TAILSCALE_BIN` の値を偽物か見分けるため）。
/// 既定の候補のうちパスのものと、素の名前の候補をこのプロセスの PATH で引いたもの（候補は起こさない）。
///
/// Windows（#2624）は素の名前を `exe::find`（PATH + PATHEXT の走査だけ。子は起こさない）で引き、
/// インストーラの既定の置き場（[`windows_install_paths`]）を足す。`find_in_process_path` は Windows で
/// 常に `None` なので、#2624 前は本物の `C:\Program Files\Tailscale\tailscale.exe` を名指した値を偽物と読み、
/// 隔離中に本物の serve を張れた。unix は従来どおり（`exe::find` はログインシェルを起こすので使わない）。
/// A/B は `TAKO_2624_LEGACY=1`（Windows も unix と同じ引き方へ戻す）
pub fn real_candidate_paths() -> Vec<std::path::PathBuf> {
    let legacy = std::env::var(crate::remote_isolated_serve::LEGACY_2624_ENV)
        .is_ok_and(|v| matches!(v.as_str(), "1" | "true" | "on"));
    if cfg!(windows) && !legacy {
        real_candidate_paths_with(
            TAILSCALE_CANDIDATES,
            tako_core::platform::exe::find,
            &install_paths_for(true, |key| std::env::var_os(key)),
        )
    } else {
        real_candidate_paths_with(
            TAILSCALE_CANDIDATES,
            tako_core::platform::exe::find_in_process_path,
            &[],
        )
    }
}

/// [`real_candidate_paths`] の組み立て（純関数。引き方と足す置き場を差し替えて検査する）。
/// 候補の並びと重なりは #2619 のまま（足す置き場だけ、既に在れば足さない）
pub(crate) fn real_candidate_paths_with(
    candidates: &[&str],
    resolve_bare: impl Fn(&str) -> Option<String>,
    install_paths: &[std::path::PathBuf],
) -> Vec<std::path::PathBuf> {
    let mut out: Vec<std::path::PathBuf> = candidates
        .iter()
        .filter_map(|c| {
            if is_bare_name(c) {
                resolve_bare(c).map(std::path::PathBuf::from)
            } else {
                Some(std::path::PathBuf::from(c))
            }
        })
        .collect();
    for path in install_paths {
        if !out.contains(path) {
            out.push(path.clone());
        }
    }
    out
}

/// Windows の Tailscale のインストーラの既定の置き場（`%ProgramFiles%\Tailscale\tailscale.exe`。#2624）。
/// 32bit のプロセスから見た `ProgramFiles` は x86 側を指すので `ProgramW6432` も引く（同じなら 1 つ）
pub(crate) fn windows_install_paths(
    var: impl Fn(&str) -> Option<std::ffi::OsString>,
) -> Vec<std::path::PathBuf> {
    let mut out: Vec<std::path::PathBuf> = Vec::new();
    for key in ["ProgramFiles", "ProgramW6432"] {
        let Some(base) = var(key).filter(|b| !b.is_empty()) else {
            continue;
        };
        let path = std::path::Path::new(&base)
            .join("Tailscale")
            .join("tailscale.exe");
        if !out.contains(&path) {
            out.push(path);
        }
    }
    out
}

/// A/B: #2513 前へ戻す（素の名前の候補をこのプロセスの PATH で引かず、素の名前のまま持つ）。
/// 立てると remote daemon が 30 秒ごとに PATH の空振りを繰り返す = Issue の症状の起点
pub const ISSUE2513_LEGACY_ENV: &str = "TAKO_2513_LEGACY";

/// 素の名前をこのプロセスの PATH で絶対パスへ引く（#2513。境界 B16 の 1 実装）
fn process_path_lookup(name: &str) -> Option<String> {
    if std::env::var(ISSUE2513_LEGACY_ENV).is_ok_and(|v| v == "1") {
        return None;
    }
    tako_core::platform::exe::find_in_process_path(name)
}

/// このプロセスの PATH で引けなかった素の名前の候補を、素の名前のまま起こして試すか（#2519）。
///
/// **unix では起こさない**。[`process_path_lookup`]（`exe::find_in_process_path`）は `posix_spawnp` と
/// 同じ PATH を同じ順で見るので、引けない名前を起こしても PATH のエントリの数だけ空振りして「無い」に
/// 終わるだけ（答えは変わらない）。その空振り 1 回ごとにカーネルが**親の実行ファイルのまま**の子を
/// 一瞬作るので、install の差し替えで親の実行ファイルが消えた後は 1 本ずつ AppleSystemPolicy に
/// 拒否される。実物: Dock から起こした GUI（PATH は `/usr/bin:/bin:/usr/sbin:/sbin` の 4 エントリで
/// tailscale が無い）は remote daemon が動いている間、2 秒ごとの状態の更新で `remote::daemon_status` を
/// 2 回（そのまま 1 回 + `admin_request` の中で 1 回）呼び、そのたびに素の `tailscale --version` を
/// 起こしていた = 2 秒ごとに 4 件 × 2。GUI を再起動するまで続いた（10/30 の本番で 1,220 件 / 315 秒）。
///
/// 素の名前のまま試すのは、引けないことが「PATH に無い」を意味しないときだけ:
/// Windows（`find_in_process_path` は常に `None`。`CreateProcessW` の探索は空振りごとに子を作らない）・
/// #2513 の A/B（PATH で引かない）・#2519 の A/B（`TAKO_2519_LEGACY=1` = 修正前の起こし方）。
/// PATH の空エントリ・相対エントリにだけ在る CLI は `find_in_process_path` が見ないので、ここでは
/// 試さない（カレントディレクトリ次第の答えを長生きするプロセスへ持たせない）。素の名前の候補は
/// 動く候補が無ければ最後にログインシェルの PATH で引き直すので、そちらで見つかる
fn try_unresolved_bare() -> bool {
    !cfg!(unix)
        || std::env::var(ISSUE2513_LEGACY_ENV).is_ok_and(|v| v == "1")
        || tako_core::platform::exe::issue2519_legacy()
}

/// 素の名前をログインシェルの PATH で引く（#1816。待ちは `exe::find_bounded` の上限つきの 1 実装）
fn login_shell_lookup(name: &str) -> tako_core::platform::exe::BoundedFind {
    tako_core::platform::exe::find_bounded(name)
}

/// 候補が素の名前（PATH で引く `tailscale`）か
fn is_bare_name(candidate: &str) -> bool {
    std::path::Path::new(candidate).components().count() == 1
}

/// 候補を順に試して 1 つに決める（**純粋関数**。引き方・試し方を差し替えて検査する）。
///
/// 実行できる候補が 1 つでもあれば先頭のそれを採る（#1797 前の [`find_tailscale`] と同じ答え）。
/// 無ければ素の名前の候補を**最後に**ログインシェルの PATH で引き直す（#1816。`.app` を Dock から
/// 起こした痩せた PATH では、MacPorts / nix の置き場がプロセスの PATH に無い。固定の候補で
/// 見つかる人 = App Store 版・brew 版にはログインシェルを起こさない）。
/// それでも動く CLI が無ければ「在るが動かない」先頭の候補を返し、それも無ければ、
/// ログインシェルを打ち切ったときは [`Detection::Unconfirmed`]・答えが出たときは [`Detection::Absent`]。
///
/// 素の名前の候補は `resolve`（このプロセスの PATH）で**絶対パスへ引いてから**試し、答えにも
/// その絶対パスを載せる（#2513）。素の名前のまま持つと、答えを握る remote daemon が 30 秒ごとの
/// serve の監視で PATH の空振りを繰り返す。daemon は install をまたいで生き残るので、自分の
/// 実行ファイルが差し替えで消えた後は空振り 1 回ごとに AppleSystemPolicy の拒否が出る
/// （実測: 1 周期 2 回 × PATH の手前 11 エントリ = 22 本 / 31 秒）。同じ置き場は 2 度試さない
/// （上限 10 秒を 2 度待たない）。
///
/// 引けなかった素の名前を素の名前のまま試すのは `try_bare` が立っているときだけ（#2519。
/// 立てる条件は [`try_unresolved_bare`]）。立っていなければその候補は起こさずに次へ進む
/// （unix では起こしても PATH の空振りしか起きない）。ログインシェルで引き直す段は変わらない
fn pick_candidate(
    candidates: &[&str],
    mut resolve: impl FnMut(&str) -> Option<String>,
    try_bare: bool,
    mut lookup: impl FnMut(&str) -> tako_core::platform::exe::BoundedFind,
    mut probe: impl FnMut(&str) -> CandidateProbe,
) -> Detection {
    let mut unrunnable = None;
    let mut tried: Vec<String> = Vec::new();
    for candidate in candidates {
        let target = if is_bare_name(candidate) {
            match resolve(candidate) {
                Some(path) => path,
                None if try_bare => candidate.to_string(),
                None => continue,
            }
        } else {
            candidate.to_string()
        };
        if tried.contains(&target) {
            continue;
        }
        tried.push(target.clone());
        match probe(&target) {
            CandidateProbe::Runnable => return Detection::Runnable(target),
            CandidateProbe::Unrunnable => {
                unrunnable.get_or_insert(target);
            }
            CandidateProbe::Absent => {}
        }
    }
    let mut timeout = None;
    for name in candidates.iter().filter(|c| is_bare_name(c)) {
        let found = lookup(name);
        if let Some(notice) = found.timeout {
            timeout.get_or_insert(notice);
        }
        // 既に試した置き場は試し直さない（brew の置き場がログインシェルの PATH にもある等）
        let Some(path) = found.path.filter(|p| !tried.contains(p)) else {
            continue;
        };
        match probe(&path) {
            CandidateProbe::Runnable => return Detection::Runnable(path),
            CandidateProbe::Unrunnable => {
                unrunnable.get_or_insert(path);
            }
            CandidateProbe::Absent => {}
        }
    }
    match (unrunnable, timeout) {
        (Some(path), _) => Detection::Unrunnable(path),
        (None, Some(notice)) => Detection::Unconfirmed(notice),
        (None, None) => Detection::Absent,
    }
}

/// 候補 1 つを試す（`--version` が上限内に正常終了するか。上限は単体テストが縮められるよう引数）。
///
/// 待ちは `tako_core::probe` の 1 実装を通す（#1503 / #1507。コンソール窓の抑止 = #586 も
/// そちらが持つ）。`--version` はデーモンへ話しかけないので普段は即座に返るが、素の
/// `.status()` は上限を持たないので、相手が固まると呼び手（`tako setup` の末尾・
/// `tako remote start`）ごと固まる。起動できない（`Failed`）候補は「無い」、
/// 起動できたのに上限を超えた / 非 0 で終わった候補は「在るが動かない」（#1797）
fn probe_candidate(bin: &str, budget: std::time::Duration) -> CandidateProbe {
    match tako_core::probe::output_with_timeout(bin, &["--version"], budget) {
        tako_core::probe::Outcome::Done { status, .. } if status.success() => {
            CandidateProbe::Runnable
        }
        tako_core::probe::Outcome::Done { .. } | tako_core::probe::Outcome::TimedOut { .. } => {
            CandidateProbe::Unrunnable
        }
        tako_core::probe::Outcome::Failed { .. } => CandidateProbe::Absent,
    }
}

/// tailscale コマンドの失敗。**打ち切り（上限超え）を他の失敗と分けて持つ**（#1507）。
///
/// 文字列 1 本で返すと、[`setup_status`] が「デーモンが応答しない」と「デーモンが
/// 起動していない」を見分けられず、`tako setup` の末尾が打ち切りを黙って
/// 「起動していません」と言ってしまう（#1503 の「打ち切ったら必ず知らせる」に反する）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunError {
    /// 上限を超えたので打ち切った（子は kill 済み）
    TimedOut(tako_core::probe::TimeoutNotice),
    /// 起動できない / 待ちに失敗した / 応答を解釈できない
    Failed(String),
}

impl std::fmt::Display for RunError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            // `remote start` の失敗理由として人へ出る（#1507 前と同じ「〜がタイムアウト（N秒）」の形）
            Self::TimedOut(notice) => write!(
                f,
                "{} がタイムアウト（{}秒）",
                notice.label, notice.waited_secs
            ),
            Self::Failed(reason) => f.write_str(reason),
        }
    }
}

/// setup の不足項目。`tako remote start` はこれが 1 つでもあれば起動を拒否し、
/// 弾 6 の `tako remote setup` ウィザードはこれを埋める手順を案内する。
/// 子の `tako remote serve` の起動前の断り（`ServeRefusal::TailscaleSetupIncomplete`）に入って親へ渡るので
/// serde を持つ（#2365 の続き）
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum MissingItem {
    /// tailscale CLI が見つからない（未導入）
    CliNotFound,
    /// tailscaled デーモンが起動していない（LocalAPI に接続できない）
    DaemonNotRunning,
    /// 未ログイン（BackendState = NeedsLogin）
    NotLoggedIn,
    /// ログイン済みだが接続が有効でない（BackendState = Stopped 等）
    BackendNotRunning(String),
    /// tailnet の HTTPS 証明書（MagicDNS + HTTPS Certificates）が未有効
    HttpsNotEnabled,
}

impl MissingItem {
    /// 不足項目の 1 行説明（日本語。対話の setup ウィザード・setup の手順の値が使う）
    pub fn describe(&self) -> String {
        self.describe_in(tako_core::i18n::Lang::Ja)
    }

    /// 表示言語を明示しての 1 行説明（(バリアント, 言語) の網羅 match。日本語は #2365 より前とバイト一致）
    pub fn describe_in(&self, lang: tako_core::i18n::Lang) -> String {
        use tako_core::i18n::Lang::{En, Ja};
        match (self, lang) {
            (Self::CliNotFound, Ja) => {
                "Tailscale が未導入（App Store 版アプリ または brew install tailscale）".into()
            }
            (Self::CliNotFound, En) => {
                "Tailscale is not installed (the App Store app, or brew install tailscale)".into()
            }
            (Self::DaemonNotRunning, Ja) => {
                "Tailscale デーモンが起動していない（アプリを起動するか tailscaled を起動）"
                    .into()
            }
            (Self::DaemonNotRunning, En) => {
                "the Tailscale daemon is not running (open the app, or start tailscaled)".into()
            }
            (Self::NotLoggedIn, Ja) => {
                "Tailscale にログインしていない（tailscale up でブラウザ認証）".into()
            }
            (Self::NotLoggedIn, En) => {
                "not logged in to Tailscale (tailscale up signs in through the browser)".into()
            }
            (Self::BackendNotRunning(state), Ja) => {
                format!("Tailscale の接続が有効でない（状態: {state}。tailscale up で再接続）")
            }
            (Self::BackendNotRunning(state), En) => format!(
                "the Tailscale connection is not up (state: {state}; reconnect with tailscale up)"
            ),
            (Self::HttpsNotEnabled, Ja) => "tailnet の HTTPS 証明書が未有効\
                 （https://login.tailscale.com/admin/dns で MagicDNS と HTTPS Certificates を有効化）"
                .into(),
            (Self::HttpsNotEnabled, En) => "HTTPS certificates are not enabled for the tailnet \
                 (enable MagicDNS and HTTPS Certificates at https://login.tailscale.com/admin/dns)"
                .into(),
        }
    }
}

/// Tailscale の setup 状態。`setup_status()` で取得する
#[derive(Debug, Clone, Default)]
pub struct SetupStatus {
    /// tailscale CLI のパス（未導入なら None）
    pub cli_path: Option<String>,
    /// tailscaled デーモンに接続できるか
    pub daemon_running: bool,
    /// ログイン済みで接続が有効か（BackendState = Running）
    pub logged_in: bool,
    /// `tailscale status --json` の BackendState（取得できた場合）
    pub backend_state: Option<String>,
    /// tailnet の HTTPS 証明書が有効か（CertDomains が非空）
    pub https_enabled: bool,
    /// このノードの MagicDNS 名（末尾ドット除去済み。例: `mac.tail1234.ts.net`）
    pub dns_name: Option<String>,
    /// 応答した tailscaled のバージョン（`tailscale status --json` の `Version`）。
    /// CLI 側のバージョンと食い違うときは 2 系統の Tailscale が同居している（#1038）
    pub daemon_version: Option<String>,
    /// `tailscale status --json` を上限で打ち切ったとき、何を何秒待ったか（#1507）。
    /// このとき `missing` には `DaemonNotRunning` が入る（先へ進めない点は同じ）ので、
    /// 「応答しない」と言い分けたい呼び手だけがこれを見る
    pub timed_out: Option<tako_core::probe::TimeoutNotice>,
    /// 不足項目の列挙（空 = remote start 可能）
    pub missing: Vec<MissingItem>,
}

impl SetupStatus {
    /// remote start に必要な条件がすべて揃っているか
    pub fn ready(&self) -> bool {
        self.missing.is_empty()
    }

    /// このノードの恒久固定 URL（`https://<dns_name>`）。dns_name 未取得なら None
    pub fn ts_net_url(&self) -> Option<String> {
        self.dns_name.as_ref().map(|d| format!("https://{d}"))
    }
}

/// Tailscale の setup 状態を判定する。判定基準は弾 0 実測レポート項目 6 の表が正:
/// - 未導入: CLI が見つからない
/// - デーモン未起動: `tailscale status --json` が失敗（LocalAPI に接続できない）
/// - 未ログイン: BackendState = "NeedsLogin"
/// - HTTPS 未有効: CertDomains が null / 空
pub fn setup_status() -> SetupStatus {
    setup_status_with(find_tailscale())
}

/// setup_status の本体（CLI パスを引数化。テストで注入可能にするため分離）
pub fn setup_status_with(cli_path: Option<String>) -> SetupStatus {
    let variant = selected_variant();
    setup_status_on(cli_path, variant.socket_arg())
}

/// 話しかける tailscaled を明示した setup_status（系統の検出に使う。#1038）
pub fn setup_status_on(cli_path: Option<String>, socket: Option<&str>) -> SetupStatus {
    let mut status = SetupStatus::default();
    let Some(cli) = cli_path else {
        status.missing.push(MissingItem::CliNotFound);
        return status;
    };
    status.cli_path = Some(cli.clone());

    let output = match run_tailscale_checked(&cli, socket, &["status", "--json"]) {
        Ok(o) => o,
        Err(e) => {
            // 打ち切りも「先へ進めない」点は未起動と同じ。ただし何を何秒待ったかを残す（#1507）
            if let RunError::TimedOut(notice) = e {
                status.timed_out = Some(notice);
            }
            status.missing.push(MissingItem::DaemonNotRunning);
            return status;
        }
    };
    // `tailscale status --json` はデーモン未起動時に exit != 0 +
    // "failed to connect to local Tailscale service" を stderr に出す（弾 0 項目 6）
    if !output.status.success() {
        status.missing.push(MissingItem::DaemonNotRunning);
        return status;
    }
    status.daemon_running = true;

    let json: Value = match serde_json::from_slice(&output.stdout) {
        Ok(v) => v,
        Err(_) => {
            // JSON が壊れている = デーモン応答が異常。未起動と同じ扱いで停止させる
            status.missing.push(MissingItem::DaemonNotRunning);
            return status;
        }
    };
    apply_status_json(&mut status, &json);
    status
}

/// `tailscale status --json` のパース結果を SetupStatus に反映する（テスト可能な純関数部）
fn apply_status_json(status: &mut SetupStatus, json: &Value) {
    let backend_state = json["BackendState"].as_str().unwrap_or("");
    status.backend_state = Some(backend_state.to_string());
    match backend_state {
        "Running" => status.logged_in = true,
        "NeedsLogin" => {
            status.missing.push(MissingItem::NotLoggedIn);
            return;
        }
        other => {
            status
                .missing
                .push(MissingItem::BackendNotRunning(other.to_string()));
            return;
        }
    }

    // HTTPS 証明書: CertDomains が非空なら有効（弾 0 項目 6）
    status.https_enabled = json["CertDomains"]
        .as_array()
        .is_some_and(|a| !a.is_empty());
    // 応答したデーモンのバージョン（同居検出の材料。#1038）
    status.daemon_version = json["Version"]
        .as_str()
        .map(|v| v.to_string())
        .filter(|v| !v.is_empty());
    // MagicDNS 名（末尾ドット付きで返る: "mac.tail1234.ts.net."）
    status.dns_name = json["Self"]["DNSName"]
        .as_str()
        .map(|d| d.trim_end_matches('.').to_string())
        .filter(|d| !d.is_empty());

    if !status.https_enabled || status.dns_name.is_none() {
        status.missing.push(MissingItem::HttpsNotEnabled);
    }
}

/// serve 設定の状態。`serve_proxy_target` で取得する
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServeState {
    /// serve 未設定
    NotConfigured,
    /// HTTPS:443 の "/" が単純プロキシとして設定済み（値はプロキシ先 URL）
    Proxy(String),
    /// tako の管理形式でない serve 設定が存在する（複数ハンドラ・パス分け等）
    Other,
}

/// `tailscale serve status --json` を読み、HTTPS:443 の serve 設定を判定する。
/// 弾 0 項目 6: serve 未設定なら `{}`（exit 0）が返る
pub fn serve_state(cli: &str) -> Result<ServeState, String> {
    serve_state_on(cli, selected_variant().socket_arg())
}

/// 話しかける tailscaled を明示した `serve_state`（#1049）。
/// 既定探索は tailscaled 側の都合（GUI 版の LocalAPI 発見ファイルの作り直し）で
/// 応答するノードが変わるので、**serve を張ったノードへ問い合わせ続ける**ために要る
pub fn serve_state_on(cli: &str, socket: Option<&str>) -> Result<ServeState, String> {
    serve_state_on_checked(cli, socket).map_err(|e| e.to_string())
}

/// 打ち切りを他の失敗と分けて返す [`serve_state`]（#1507。`remote_setup::check_status` 用）
pub fn serve_state_checked(cli: &str) -> Result<ServeState, RunError> {
    serve_state_on_checked(cli, selected_variant().socket_arg())
}

fn serve_state_on_checked(cli: &str, socket: Option<&str>) -> Result<ServeState, RunError> {
    let output = run_tailscale_checked(cli, socket, &["serve", "status", "--json"])?;
    if !output.status.success() {
        return Err(RunError::Failed(format!(
            "tailscale serve status が失敗: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let json: Value = serde_json::from_slice(&output.stdout).map_err(|e| {
        RunError::Failed(format!(
            "tailscale serve status の JSON を解釈できない: {e}"
        ))
    })?;
    Ok(parse_serve_state(&json))
}

/// serve status JSON から HTTPS:443 の状態を判定する（テスト可能な純関数部）。
/// JSON 形式（弾 0 実測）:
/// `{"TCP":{"443":{"HTTPS":true}},"Web":{"<host>.ts.net:443":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:18080"}}}}}`
fn parse_serve_state(json: &Value) -> ServeState {
    let web = json["Web"].as_object();
    let Some(web) = web else {
        return ServeState::NotConfigured;
    };
    // :443 の Web エントリを探す（ホスト名は環境依存のためサフィックスで判定）
    let entry_443 = web.iter().find(|(k, _)| k.ends_with(":443"));
    let Some((_, entry)) = entry_443 else {
        // 443 以外（8443 等）だけの設定 = tako の管理形式でない
        return if web.is_empty() {
            ServeState::NotConfigured
        } else {
            ServeState::Other
        };
    };
    let Some(handlers) = entry["Handlers"].as_object() else {
        return ServeState::Other;
    };
    // tako の設定は "/" 1 本の単純プロキシのみ。それ以外は Other
    if handlers.len() != 1 {
        return ServeState::Other;
    }
    match handlers.get("/").and_then(|h| h["Proxy"].as_str()) {
        Some(proxy) => ServeState::Proxy(proxy.to_string()),
        None => ServeState::Other,
    }
}

/// tako が設定する serve のプロキシ先表現。serve_state の照合にも使う
pub fn proxy_target_for_port(port: u16) -> String {
    format!("http://127.0.0.1:{port}")
}

/// UDS 版のプロキシ先表現。`tailscale serve unix:<path>` の引数そのまま
pub fn proxy_target_for_socket(path: &std::path::Path) -> String {
    format!("unix:{}", path.display())
}

/// `tailscale whois` で得た接続元ノードの情報（層①の identity 検証。#283）。
/// フィールドは 2026-07-17 実測の JSON 形式が正（`Node.StableID` / `UserProfile.LoginName`）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WhoisInfo {
    /// ノードの恒久 ID（`Node.StableID`）。機器ペアリングのデバイス識別子に使う
    pub stable_id: String,
    /// ノードの MagicDNS 名（`Node.Name`、末尾ドット除去済み）
    pub node_name: String,
    /// ノードのマシン名（`Node.Hostinfo.Hostname`。無ければ node_name の先頭ラベル）
    pub hostname: String,
    /// ノード所有ユーザーのログイン名（`UserProfile.LoginName`）
    pub login: String,
}

/// whois の失敗理由。PeerNotFound（= serve 経由でない直結 or 偽装 IP）と
/// 実行エラーを区別する（前者は認証拒否、後者は 503 相当）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WhoisError {
    /// 指定 IP は tailnet 上のピアではない（`peer not found`）
    PeerNotFound,
    /// tailscale コマンドの実行失敗・出力の解釈失敗
    Failed(String),
}

/// `tailscale whois --json <ip>` で接続元 IP のノード情報を取得する。
/// serve が付与する `X-Forwarded-For` の IP を照合し、tailnet 上の実在ノードで
/// あることを検証する（弾 0 実測: ローカル直結の 127.0.0.1 等は `peer not found`）
pub fn whois(cli: &str, ip: &str) -> Result<WhoisInfo, WhoisError> {
    let output = run_tailscale(cli, &["whois", "--json", ip]).map_err(WhoisError::Failed)?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        if stderr.contains("peer not found") || stdout.contains("peer not found") {
            return Err(WhoisError::PeerNotFound);
        }
        return Err(WhoisError::Failed(format!(
            "tailscale whois が失敗: {}",
            stderr.trim()
        )));
    }
    let json: Value = serde_json::from_slice(&output.stdout)
        .map_err(|e| WhoisError::Failed(format!("tailscale whois の JSON を解釈できない: {e}")))?;
    parse_whois(&json)
}

/// whois JSON から WhoisInfo を組み立てる（テスト可能な純関数部）
fn parse_whois(json: &Value) -> Result<WhoisInfo, WhoisError> {
    let stable_id = json["Node"]["StableID"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| WhoisError::Failed("whois 応答に Node.StableID が無い".into()))?
        .to_string();
    let node_name = json["Node"]["Name"]
        .as_str()
        .unwrap_or("")
        .trim_end_matches('.')
        .to_string();
    let hostname = json["Node"]["Hostinfo"]["Hostname"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| {
            node_name
                .split('.')
                .next()
                .unwrap_or(&node_name)
                .to_string()
        });
    let login = json["UserProfile"]["LoginName"]
        .as_str()
        .unwrap_or("")
        .to_string();
    Ok(WhoisInfo {
        stable_id,
        node_name,
        hostname,
        login,
    })
}

/// `tailscale serve --bg --https=443 <target>` で serve を設定する。
/// 設定は tailscaled 側に永続化され、off するまで残る（弾 0 項目 3:
/// off → 再設定でも URL は不変）。
/// target は `proxy_target_for_port` / `proxy_target_for_socket` が組む文字列
pub fn serve_start_target(cli: &str, target: &str) -> Result<(), String> {
    serve_start_target_on(cli, selected_variant().socket_arg(), target)
}

/// 話しかける tailscaled を明示した `serve_start_target`（#1049）
pub fn serve_start_target_on(cli: &str, socket: Option<&str>, target: &str) -> Result<(), String> {
    let output = run_tailscale_on(cli, socket, &["serve", "--bg", "--https=443", target])?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "tailscale serve の設定に失敗: {}{}",
            stderr.trim(),
            unix_target_hint(target)
        ));
    }
    Ok(())
}

/// unix: target 固有の追加ヒント。Windows の tailscale は unix socket target を
/// 持たない（#971）ので、失敗時に何をすればよいかまで書く
fn unix_target_hint(target: &str) -> &'static str {
    if target.starts_with("unix:") {
        "（この tailscale は unix socket の serve target に対応していない可能性があります。\
         TAKO_REMOTE_ENDPOINT の指定を外すとループバック TCP で待ち受けます）"
    } else {
        ""
    }
}

/// HTTPS:443 の serve 設定を解除する。
/// 呼び出し側の契約: serve_state で tako 自身の設定（Proxy が自ポート）で
/// あることを確認してから呼ぶ（ユーザーの既存 serve 設定を壊さないため）
pub fn serve_stop(cli: &str) -> Result<(), String> {
    serve_stop_on(cli, selected_variant().socket_arg())
}

/// 話しかける tailscaled を明示した `serve_stop`（#1049）
pub fn serve_stop_on(cli: &str, socket: Option<&str>) -> Result<(), String> {
    let output = run_tailscale_on(cli, socket, &["serve", "--https=443", "off"])?;
    if !output.status.success() {
        return Err(format!(
            "tailscale serve の解除に失敗: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(())
}

/// **自分がいま張っている** serve 設定だけを解除する（解除したら true）。
///
/// 後始末（daemon の終了 / `tako remote stop`）専用。判定を完全一致に閉じているのは、
/// #1038 でプロキシ先がループバック TCP になったため「tako 形状かどうか」では
/// **世代違いの daemon の設定まで巻き込んで消してしまう**から
/// （古い daemon が遅れて終了すると、新しい daemon の :443 設定が消えて
/// 「running を名乗るのに見れない」を自作してしまう）。
/// 起動時の張り替え判断は `is_reclaimable_target`（意図的に広い）を使う
pub fn serve_stop_if_ours(cli: &str, ours: Option<&str>) -> Result<bool, String> {
    serve_stop_if_ours_on(cli, selected_variant().socket_arg(), ours)
}

/// 話しかける tailscaled を明示した `serve_stop_if_ours`（#1049）。
/// **後始末が別ノードを見ていると本物の設定が残り続ける**ので、
/// 呼び出し側は公開したノードへ解決した handle の socket を渡すこと
pub fn serve_stop_if_ours_on(
    cli: &str,
    socket: Option<&str>,
    ours: Option<&str>,
) -> Result<bool, String> {
    let Some(ours) = ours else {
        return Ok(false);
    };
    match serve_state_on(cli, socket)? {
        ServeState::Proxy(ref target) if target == ours => {
            serve_stop_on(cli, socket)?;
            Ok(true)
        }
        _ => Ok(false),
    }
}

/// 既存 serve の target を tako 管理のもの（= 解除・張り替えてよい）と見なすか。
/// 判定は純関数なので Windows / macOS の両方の形をどこからでも検証できる
pub fn is_reclaimable_target(target: &str, ours: Option<&str>) -> bool {
    if ours == Some(target) {
        return true;
    }
    // tako が張る形は 2 つだけ:
    // ① ループバック TCP（ポートは毎回変わるので前回のポートは自分の残骸）
    // ② tako の socket ファイルを指す UDS（#1038 前の形。置き場が変わっていても拾う）
    // **ユーザーが自分で張った unix: 設定は掴まない**（socket 名で絞る）
    target.starts_with("http://127.0.0.1:")
        || (target.starts_with("unix:") && target.ends_with(TAKO_SOCKET_FILE_NAME))
}

/// tako の remote デーモンが使う socket のファイル名（`remote::socket_path` の末尾）。
/// serve 設定が「tako の残骸か」を名前で判定するために持つ
const TAKO_SOCKET_FILE_NAME: &str = "tako-remote.sock";

// --- Tailscale 系統（GUI 版 / standalone）の検出と選択（#1038）---------------
//
// macOS では 2 系統の Tailscale が同時に動きうる:
//   - GUI 版（`/Applications/Tailscale.app` のシステム拡張）= サンドボックス。
//     LocalAPI は CLI の既定探索で見つかる
//   - standalone（`tailscaled` を自分で動かす形）= LocalAPI は unix socket
// 両方入っていると **別デーモン・別ノード**として tailnet に二重登録される（実測）。
// どちらへ話しかけるかは `tailscale --socket <path>` で選べる（実測で確認）。
//
// tako は**決め打ちしない**: 1 つしか無ければそれ、2 つあれば選ばせる
// （非対話では「現にノード実体になっている方」を選び、根拠と変更手段を返す）。

/// standalone tailscaled の LocalAPI socket の既定パス候補。
/// 先に見つかったものを使う（macOS / Linux の配布で実際に使われている場所）
const STANDALONE_SOCKET_CANDIDATES: &[&str] = &[
    "/var/run/tailscaled.socket",
    "/var/run/tailscale/tailscaled.sock",
];

/// どの tailscaled に話しかけるか。
///
/// **tako が明示的に指定できるのは standalone 側だけ**（`--socket <path>`）。
/// GUI 版へ話しかける手段は「CLI の既定探索に任せる」ことなので、
/// `Default` は「GUI 版があればそれ / 無ければ standalone」を意味する。
/// 未選択を `gui` と名乗ると standalone しか無い機で嘘になるため、識別子は `auto`
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum TailscaleVariant {
    /// CLI の既定探索に任せる。GUI 版が入っていればそれが応答する
    #[default]
    Default,
    /// standalone tailscaled の LocalAPI socket を明示する
    Standalone(String),
}

impl TailscaleVariant {
    /// `--socket` に渡す値（既定探索なら None）
    pub fn socket_arg(&self) -> Option<&str> {
        match self {
            Self::Default => None,
            Self::Standalone(path) => Some(path.as_str()),
        }
    }

    /// 設定ファイル / CLI 引数で使う短い識別子
    pub fn key(&self) -> &'static str {
        match self {
            Self::Default => "auto",
            Self::Standalone(_) => "standalone",
        }
    }

    /// 人間向けの説明
    pub fn describe(&self) -> String {
        match self {
            Self::Default => {
                "既定探索（GUI 版アプリが入っていればそれ / 無ければ standalone）".into()
            }
            Self::Standalone(path) => format!("standalone tailscaled（--socket {path}）"),
        }
    }

    /// 識別子から復元する。`standalone` は実在する socket を探して解決する
    pub fn parse(key: &str) -> Option<Self> {
        match key.trim().to_ascii_lowercase().as_str() {
            "auto" | "gui" | "default" | "app" => Some(Self::Default),
            "standalone" | "daemon" | "cli" => {
                Some(Self::Standalone(standalone_socket_path()?.to_string()))
            }
            _ => None,
        }
    }
}

/// 実在する standalone socket のパス（無ければ None）。
/// Windows には standalone / GUI の区別が無いので常に None
pub fn standalone_socket_path() -> Option<&'static str> {
    if cfg!(windows) {
        return None;
    }
    STANDALONE_SOCKET_CANDIDATES
        .iter()
        .find(|p| std::path::Path::new(p).exists())
        .copied()
}

/// 選択を保存するファイル。remote の state ディレクトリに 1 行のテキストで置く
/// （`tako-remote.url` / `.token` と同じ扱い。構造体を持たないので #916 の
/// スキーマ移行の対象にならない = 値は `gui` / `standalone` の 2 語だけ）
pub fn selection_path() -> std::path::PathBuf {
    crate::remote::state_dir().join("tailscale-variant")
}

/// 保存済みの選択を読む（未保存・壊れている場合は None）
pub fn saved_variant() -> Option<TailscaleVariant> {
    let raw = std::fs::read_to_string(selection_path()).ok()?;
    TailscaleVariant::parse(&raw)
}

/// 選択を保存する。以後の `tako remote start` はこの系統へ話しかける。
/// 断りの文は日本語のまま（#2365。表示言語で返す口は [`save_variant_typed`]）
pub fn save_variant(variant: &TailscaleVariant) -> Result<(), String> {
    save_variant_typed(variant).map_err(crate::RemoteRefusal::into_ja)
}

/// [`save_variant`] の型の口（`tako remote setup` の非対話の経路 = CLI / MCP が通る）
pub fn save_variant_typed(variant: &TailscaleVariant) -> Result<(), crate::RemoteRefusal> {
    use crate::RemoteRefusal;
    let dir = selection_path()
        .parent()
        .map(|d| d.to_path_buf())
        .ok_or(RemoteRefusal::VariantStateDirUnresolved)?;
    std::fs::create_dir_all(&dir)
        .map_err(|e| RemoteRefusal::VariantStateDirCreate(e.to_string()))?;
    crate::remote::write_state_file(&selection_path(), variant.key())
        .map_err(|e| RemoteRefusal::VariantSave(e.to_string()))
}

/// 保存済みの選択を消す（自動判定へ戻す）
pub fn clear_variant() {
    let _ = std::fs::remove_file(selection_path());
}

/// 状態表示用のラベル。選択済みならその識別子、未選択なら `auto`、
/// `TAKO_TAILSCALE_SOCKET` による直接指定なら `override`
pub fn selection_label() -> &'static str {
    if std::env::var("TAKO_TAILSCALE_SOCKET").is_ok() {
        return "override";
    }
    match saved_variant() {
        Some(v) => v.key(),
        None => "auto",
    }
}

/// いま使う系統。優先順は 環境変数 → 保存済みの選択 → 既定探索。
/// `TAKO_TAILSCALE_SOCKET` は検証用の直接指定（空文字なら既定探索を強制）
pub fn selected_variant() -> TailscaleVariant {
    if let Ok(sock) = std::env::var("TAKO_TAILSCALE_SOCKET") {
        return if sock.is_empty() {
            TailscaleVariant::Default
        } else {
            TailscaleVariant::Standalone(sock)
        };
    }
    saved_variant().unwrap_or_default()
}

/// 検出した 1 系統
#[derive(Debug, Clone)]
pub struct VariantProbe {
    pub variant: TailscaleVariant,
    pub status: SetupStatus,
}

impl VariantProbe {
    pub fn node(&self) -> Option<&str> {
        self.status.dns_name.as_deref()
    }
    pub fn version(&self) -> Option<&str> {
        self.status.daemon_version.as_deref()
    }
    /// remote を張れる状態か（ログイン済み + HTTPS 証明書あり）
    pub fn ready(&self) -> bool {
        self.status.ready()
    }
    /// 1 行の要約（選択肢の表示用）
    pub fn summary(&self) -> String {
        let node = self.node().unwrap_or("(ノード名不明)");
        let ver = self.version().unwrap_or("?");
        let state = if self.ready() {
            "利用可能".to_string()
        } else {
            let items: Vec<String> = self.status.missing.iter().map(|m| m.describe()).collect();
            format!("利用不可: {}", items.join(" / "))
        };
        format!(
            "{} — ノード {node} / v{ver} / {state}",
            self.variant.describe()
        )
    }
}

/// 系統の検出結果
#[derive(Debug, Clone, Default)]
pub struct VariantSurvey {
    /// 到達できた系統（既定探索 → standalone の順）
    pub probes: Vec<VariantProbe>,
    /// 2 系統が別ノードとして同時に動いているか
    pub coexisting: bool,
}

impl VariantSurvey {
    pub fn get(&self, key: &str) -> Option<&VariantProbe> {
        self.probes.iter().find(|p| p.variant.key() == key)
    }
}

/// 同時稼働の判定（純関数）。到達できた 2 系統のノード名かバージョンが
/// 食い違えば「別デーモンが 2 つ動いている」= 二重ノード化している
pub fn is_coexisting(a: &SetupStatus, b: &SetupStatus) -> bool {
    let node_differs = match (a.dns_name.as_deref(), b.dns_name.as_deref()) {
        (Some(x), Some(y)) => x != y,
        _ => false,
    };
    let version_differs = match (a.daemon_version.as_deref(), b.daemon_version.as_deref()) {
        (Some(x), Some(y)) => x != y,
        _ => false,
    };
    node_differs || version_differs
}

/// 導入されている系統を検出する。`tailscale status --json` を最大 2 回叩くだけで、
/// プロセス一覧やアプリの実体パスには依存しない（環境差に強い形）
pub fn survey_variants() -> VariantSurvey {
    let cli = find_tailscale();
    let mut survey = VariantSurvey::default();
    let Some(cli) = cli else {
        return survey;
    };
    // ① CLI の既定探索（GUI 版が入っていればそれが応答する）
    let default_status = setup_status_on(Some(cli.clone()), None);
    let default_ok = default_status.daemon_running;
    if default_ok {
        survey.probes.push(VariantProbe {
            variant: TailscaleVariant::Default,
            status: default_status.clone(),
        });
    }
    // ② standalone の LocalAPI socket を明示
    if let Some(sock) = standalone_socket_path() {
        let st = setup_status_on(Some(cli), Some(sock));
        if st.daemon_running {
            if default_ok && is_coexisting(&default_status, &st) {
                survey.coexisting = true;
                survey.probes.push(VariantProbe {
                    variant: TailscaleVariant::Standalone(sock.to_string()),
                    status: st,
                });
            } else if !default_ok {
                survey.probes.push(VariantProbe {
                    variant: TailscaleVariant::Standalone(sock.to_string()),
                    status: st,
                });
            }
            // 既定探索と同じノードなら「同じデーモンを 2 通りで指しただけ」= 1 系統
        }
    }
    survey
}

/// 非対話で 1 つに決めるときの判断材料（純関数にするため最小化した要約）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VariantCandidate {
    pub key: &'static str,
    pub ready: bool,
    /// 既定探索で応答した系統か（= OS がノード実体として扱っている方）
    pub is_default_discovery: bool,
    pub node: Option<String>,
}

/// 非対話での選択（純関数）。**GUI を無条件で優先しない**:
/// ① 使える系統が 1 つだけならそれ
/// ② 複数使えるなら「既定探索が応答した系統」= 現にノード実体になっている方
/// ③ 使える系統が無ければ None（呼び出し側が不足項目を列挙して止める）
pub fn choose_variant(candidates: &[VariantCandidate]) -> Option<(&'static str, String)> {
    let usable: Vec<&VariantCandidate> = candidates.iter().filter(|c| c.ready).collect();
    match usable.len() {
        0 => None,
        1 => {
            let c = usable[0];
            let others = candidates.len() - 1;
            let reason = if others > 0 {
                format!(
                    "利用できる Tailscale 系統がこれだけのため（ノード {}）",
                    c.node.as_deref().unwrap_or("不明")
                )
            } else {
                format!(
                    "検出された Tailscale 系統がこれだけのため（ノード {}）",
                    c.node.as_deref().unwrap_or("不明")
                )
            };
            Some((c.key, reason))
        }
        _ => {
            let pick = usable
                .iter()
                .find(|c| c.is_default_discovery)
                .copied()
                .unwrap_or(usable[0]);
            Some((
                pick.key,
                format!(
                    "複数の Tailscale が同時に動いているため、現にノード実体として\
                     応答している系統（ノード {}）を選びました",
                    pick.node.as_deref().unwrap_or("不明")
                ),
            ))
        }
    }
}

/// 二重稼働の警告文（`tako remote status` の warnings に載せる）
pub fn coexistence_warning(survey: &VariantSurvey) -> Option<String> {
    if !survey.coexisting {
        return None;
    }
    let lines: Vec<String> = survey.probes.iter().map(|p| p.summary()).collect();
    let selected = selected_variant();
    Some(format!(
        "Tailscale が 2 系統同時に動いています（別ノードとして二重登録されます）:\n  - {}\n\
         いま使っているのは {}。`tako remote setup --tailscale <auto|standalone>` で切り替えられます。",
        lines.join("\n  - "),
        selected.describe()
    ))
}

// --- serve を読み書きする相手の固定（#1049）-----------------------------------
//
// 系統の**選択**（どのノードで公開するか）は #1038 の `selected_variant` が正。
// ここが足すのは**固定**だけ: 一度公開したノードへ話しかけ続ける。
// 既定探索（`--socket` 無し）は tailscaled 側の都合で応答するノードが変わる
// （実測 #1049: GUI 版の LocalAPI 発見ファイル `/Library/Tailscale/ipnport` が
// 作り直された瞬間に、既定探索の相手が standalone → GUI 版へ切り替わった）。
// 固定しないと「serve を張ったノード」と「serve を読むノード」が食い違い、
// 消えていないのに `No serve config` に見え、後始末は本物を消し残す。

/// serve を読み書きする相手（どの tailscaled か）を固定した handle
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServeHandle {
    /// tailscale CLI のパス
    pub cli: String,
    /// `--socket` に渡す値。`None` = CLI の既定探索
    /// （GUI 版のシステム拡張を名指す手段はこれしかないので `None` が残りうる）
    pub socket: Option<String>,
    /// 系統の識別子（`auto` / `standalone`）
    pub variant_key: &'static str,
    /// この handle が応答したノードの MagicDNS 名
    pub node: Option<String>,
}

impl ServeHandle {
    pub fn socket_arg(&self) -> Option<&str> {
        self.socket.as_deref()
    }
    /// `--socket` で名指せている = 以後どんな発見ファイルの変化にも影響されない
    pub fn is_pinned(&self) -> bool {
        self.socket.is_some()
    }
    pub fn describe(&self) -> String {
        match (&self.socket, &self.node) {
            (Some(sock), Some(node)) => format!("{node}（--socket {sock}）"),
            (Some(sock), None) => format!("--socket {sock}"),
            (None, Some(node)) => format!("{node}（既定探索）"),
            (None, None) => "既定探索".to_string(),
        }
    }
}

/// handle を解決できなかった理由
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServeHandleError {
    /// tailscale CLI が見つからない
    CliNotFound,
    /// どの系統の tailscaled も応答しない
    NoDaemon,
    /// 応答はあるが、公開したノードがこの Mac のどの tailscaled にも居ない
    NodeNotFound { expected: String, seen: Vec<String> },
}

impl ServeHandleError {
    /// 理由 + 次の一手（status の劣化表示にそのまま載せる）
    pub fn describe(&self) -> String {
        match self {
            Self::CliNotFound => "tailscale CLI が見つかりません。                 次の一手: Tailscale を導入して `tako remote setup` を実行してください"
                .to_string(),
            Self::NoDaemon => "tailscaled が応答しません（Tailscale が停止している可能性）。                 次の一手: Tailscale を起動してから `tako remote stop && tako remote start`"
                .to_string(),
            Self::NodeNotFound { expected, seen } => {
                let seen = if seen.is_empty() {
                    "（応答したノードなし）".to_string()
                } else {
                    seen.join(" / ")
                };
                format!(
                    "公開中の URL のノード（{expected}）が、この Mac のどの tailscaled にも                     見つかりません（応答したノード: {seen}）。Tailscale の系統が入れ替わったか、                     ノード名が変わっています。                     次の一手: `tako remote stop && tako remote start` で公開し直してください"
                )
            }
        }
    }
}

/// ホスト名の一致判定（純関数）。末尾ドットと大小文字の差を吸収する
pub fn host_eq(a: &str, b: &str) -> bool {
    a.trim_end_matches('.')
        .eq_ignore_ascii_case(b.trim_end_matches('.'))
}

/// 応答した系統の中から「公開 URL と同じノード」を選ぶ（純関数）。
/// `expected_host` が `None` なら先頭（= 呼び出し側が並べた優先順）。
/// **`--socket` で名指せる候補を先に並べて渡す**こと: 同じノードへ 2 通りで
/// 到達できるなら、発見ファイルの変化に影響されない方を選ぶのが常に正しい
pub fn pick_node_index(nodes: &[Option<&str>], expected_host: Option<&str>) -> Option<usize> {
    match expected_host {
        None => (!nodes.is_empty()).then_some(0),
        Some(want) => nodes
            .iter()
            .position(|n| n.is_some_and(|n| host_eq(n, want))),
    }
}

/// serve の読み書き相手を解決する。
///
/// `expected_host` = 公開中の ts.net ホスト名（`tako-remote.url` 由来）。
/// これを渡すと**そのノードへ到達できる系統**を選ぶので、既定探索の相手が
/// 入れ替わっても追従する。`None` のときは従来どおり `selected_variant()` に従う
/// （= どのノードで公開するかの選択は #1038 のまま変えない）
pub fn resolve_serve_handle(expected_host: Option<&str>) -> Result<ServeHandle, ServeHandleError> {
    let Some(cli) = find_tailscale() else {
        return Err(ServeHandleError::CliNotFound);
    };
    let selected = selected_variant();

    // 公開ノードが分かっていないとき（起動時の初回設定）は選択に従うだけ
    let Some(want) = expected_host else {
        let st = setup_status_on(Some(cli.clone()), selected.socket_arg());
        if !st.daemon_running {
            return Err(ServeHandleError::NoDaemon);
        }
        return Ok(ServeHandle {
            cli,
            socket: selected.socket_arg().map(str::to_string),
            variant_key: selected.key(),
            node: st.dns_name,
        });
    };

    // 候補は「名指しできる方」を先に並べる（固定できるなら固定する）。
    // 明示指定（TAKO_TAILSCALE_SOCKET / 保存済み standalone）があればそれを最優先
    let mut candidates: Vec<(&'static str, Option<String>)> = Vec::new();
    let push = |key: &'static str, sock: Option<String>, out: &mut Vec<_>| {
        if !out.iter().any(|(_, s): &(&str, Option<String>)| *s == sock) {
            out.push((key, sock));
        }
    };
    if let Some(sock) = selected.socket_arg() {
        push(selected.key(), Some(sock.to_string()), &mut candidates);
    }
    if let Some(sock) = standalone_socket_path() {
        push("standalone", Some(sock.to_string()), &mut candidates);
    }
    push("auto", None, &mut candidates);

    let mut nodes: Vec<Option<String>> = Vec::with_capacity(candidates.len());
    let mut any_daemon = false;
    for (_, sock) in &candidates {
        let st = setup_status_on(Some(cli.clone()), sock.as_deref());
        any_daemon |= st.daemon_running;
        nodes.push(st.dns_name);
    }
    let node_refs: Vec<Option<&str>> = nodes.iter().map(|n| n.as_deref()).collect();
    match pick_node_index(&node_refs, Some(want)) {
        Some(i) => Ok(ServeHandle {
            cli,
            socket: candidates[i].1.clone(),
            variant_key: candidates[i].0,
            node: nodes[i].clone(),
        }),
        None if !any_daemon => Err(ServeHandleError::NoDaemon),
        None => {
            let mut seen: Vec<String> = nodes.into_iter().flatten().collect();
            seen.sort();
            seen.dedup();
            Err(ServeHandleError::NodeNotFound {
                expected: want.to_string(),
                seen,
            })
        }
    }
}

/// tailscale コマンドをタイムアウト付きで実行する（待ちは [`run_tailscale_within`]）
fn run_tailscale(cli: &str, args: &[&str]) -> Result<std::process::Output, String> {
    let variant = selected_variant();
    run_tailscale_on(cli, variant.socket_arg(), args)
}

/// 話しかける tailscaled を明示して実行する（#1038: GUI 版 / standalone の同居）。
/// `socket` が `Some` なら `--socket <path>` を前置きする（CLI のグローバルフラグ）
pub(crate) fn run_tailscale_on(
    cli: &str,
    socket: Option<&str>,
    args: &[&str],
) -> Result<std::process::Output, String> {
    run_tailscale_checked(cli, socket, args).map_err(|e| e.to_string())
}

/// 打ち切りを [`RunError::TimedOut`] として分けて返す [`run_tailscale_on`]（#1507）
fn run_tailscale_checked(
    cli: &str,
    socket: Option<&str>,
    args: &[&str],
) -> Result<std::process::Output, RunError> {
    run_tailscale_within(cli, socket, args, TAILSCALE_TIMEOUT)
}

/// 上限を引数で受ける本体（単体テストが 10 秒待たずに打ち切りを作るため）。
///
/// 待ちは `tako_core::probe::output_with_timeout` の 1 実装を通す（#1503 / #1797）。
/// 自前の待ちは子が終わった後に吸い出しスレッドを **join していた**ので、子が残した孫が
/// パイプの書き手として居ると上限を持たずに固まった（#1503 の「読み切りにも同じ予算」）。
/// コンソール窓の抑止（#586）と stdin の遮断も寄せ先が持つ
fn run_tailscale_within(
    cli: &str,
    socket: Option<&str>,
    args: &[&str],
    budget: std::time::Duration,
) -> Result<std::process::Output, RunError> {
    let mut argv: Vec<&str> = Vec::with_capacity(args.len() + 2);
    if let Some(sock) = socket {
        argv.push("--socket");
        argv.push(sock);
    }
    argv.extend_from_slice(args);

    match tako_core::probe::output_with_timeout(cli, &argv, budget) {
        tako_core::probe::Outcome::Done {
            status,
            stdout,
            stderr,
        } => Ok(std::process::Output {
            status,
            stdout,
            stderr,
        }),
        // 名札は引数だけで組み直す（寄せ先の名札は argv 全体 = `--socket` のパスが載る。#927）
        tako_core::probe::Outcome::TimedOut { waited, .. } => {
            Err(RunError::TimedOut(tako_core::probe::TimeoutNotice {
                label: tako_core::probe::label(cli, args),
                waited_secs: waited.as_secs(),
            }))
        }
        tako_core::probe::Outcome::Failed { reason, .. } => Err(RunError::Failed(format!(
            "tailscale の起動に失敗 ({cli}): {reason}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn status_from(json: &Value) -> SetupStatus {
        let mut status = SetupStatus {
            cli_path: Some("/fake/tailscale".into()),
            daemon_running: true,
            ..Default::default()
        };
        apply_status_json(&mut status, json);
        status
    }

    /// 打ち切りは文字列に埋めず型で返す（#1507）。`remote start` 側へ出る文面は同じ形のまま
    #[test]
    fn 打ち切りの文面は従来の形() {
        let timed_out = RunError::TimedOut(tako_core::probe::TimeoutNotice {
            label: "tailscale status --json".into(),
            waited_secs: 10,
        });
        assert_eq!(
            timed_out.to_string(),
            "tailscale status --json がタイムアウト（10秒）"
        );
        assert_eq!(RunError::Failed("x".into()).to_string(), "x");
    }

    /// 返らない tailscale を上限で打ち切り、**何を何秒待ったか**を型で返す（#1507）。
    /// 名札は引数だけ（`--socket` のパスを載せない = #927）
    #[cfg(unix)]
    #[test]
    fn 返らないtailscaleは上限で打ち切って型で返す() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("tako-1507-ts-{}", std::process::id()));
        assert!(
            dir.starts_with(std::env::temp_dir()),
            "一時 dir の外を触らない"
        );
        std::fs::create_dir_all(&dir).expect("一時 dir");
        let stub = dir.join("tailscale");
        std::fs::write(&stub, "#!/bin/sh\nexec /bin/sleep 30\n").expect("スタブ");
        std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).expect("chmod");

        // 上限が効かなければ 30 秒後に `Ok`（sleep の正常終了）が返るので、`TimedOut` が
        // 返ること自体が「待ち切らずに kill した」証拠（所要は assert しない = conventions.md）
        let result = run_tailscale_within(
            stub.to_str().expect("UTF-8"),
            Some("/tmp/does-not-matter.sock"),
            &["status", "--json"],
            std::time::Duration::from_secs(1),
        );
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(
            result.map(|_| ()),
            Err(RunError::TimedOut(tako_core::probe::TimeoutNotice {
                label: "tailscale status --json".into(),
                waited_secs: 1,
            }))
        );
    }

    // --- 検出の正本（#1797）-----------------------------------------------------

    /// 候補ごとの試した結果を並べて `pick_candidate` に通す（戻り値の 2 つ目は試した順）。
    /// ログインシェルの PATH には何も無い（引いた答えは「無い」）
    fn pick(results: &[(&'static str, CandidateProbe)]) -> (Detection, Vec<String>) {
        let (detection, tried, _) = pick_with(results, &[], |_| {
            tako_core::platform::exe::BoundedFind::default()
        });
        (detection, tried)
    }

    /// [`pick`] の、ログインシェルの引き方まで差し替える版（#1816）。
    /// `extra` はログインシェルが見つけた置き場の試した結果。戻り値の 3 つ目は引いた名前の並び。
    /// このプロセスの PATH では何も引けず、引けない素の名前は素の名前のまま試す
    /// （= Windows と A/B の起こし方。候補の並びの規則だけを見るため）
    fn pick_with(
        results: &[(&'static str, CandidateProbe)],
        extra: &[(&'static str, CandidateProbe)],
        lookup: impl FnMut(&str) -> tako_core::platform::exe::BoundedFind,
    ) -> (Detection, Vec<String>, Vec<String>) {
        pick_resolving(results, extra, |_| None, true, lookup)
    }

    /// [`pick_with`] の、このプロセスの PATH での引き方（#2513）と、引けない素の名前を
    /// 素の名前のまま試すか（#2519 の `try_bare`）まで差し替える版
    fn pick_resolving(
        results: &[(&'static str, CandidateProbe)],
        extra: &[(&'static str, CandidateProbe)],
        resolve: impl FnMut(&str) -> Option<String>,
        try_bare: bool,
        mut lookup: impl FnMut(&str) -> tako_core::platform::exe::BoundedFind,
    ) -> (Detection, Vec<String>, Vec<String>) {
        let candidates: Vec<&str> = results.iter().map(|(c, _)| *c).collect();
        let mut tried = Vec::new();
        let mut looked_up = Vec::new();
        let detection = pick_candidate(
            &candidates,
            resolve,
            try_bare,
            |name| {
                looked_up.push(name.to_string());
                lookup(name)
            },
            |c| {
                tried.push(c.to_string());
                results
                    .iter()
                    .chain(extra)
                    .find(|(n, _)| *n == c)
                    .expect("候補")
                    .1
            },
        );
        (detection, tried, looked_up)
    }

    fn found_at(path: &str) -> tako_core::platform::exe::BoundedFind {
        tako_core::platform::exe::BoundedFind {
            path: Some(path.into()),
            timeout: None,
        }
    }

    fn login_timeout() -> tako_core::probe::TimeoutNotice {
        tako_core::probe::TimeoutNotice {
            label: "zsh -l -c command -v tailscale".into(),
            waited_secs: 5,
        }
    }

    /// 固定の候補で動く CLI が見つかる人（App Store 版・brew 版）には**ログインシェルを起こさない**（#1816）
    #[test]
    fn 固定の候補で見つかればログインシェルを引かない() {
        use CandidateProbe::*;
        let (detection, _, looked_up) = pick_with(
            &[
                ("tailscale", Absent),
                (
                    "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
                    Runnable,
                ),
            ],
            &[],
            |_| panic!("固定の候補で見つかったのにログインシェルを引いた"),
        );
        assert_eq!(
            detection,
            Detection::Runnable("/Applications/Tailscale.app/Contents/MacOS/Tailscale".into())
        );
        assert!(looked_up.is_empty());
    }

    /// 痩せた PATH（Dock から起こした `.app`）で、ログインシェルの PATH にだけ在る CLI
    /// （MacPorts / nix）を見つける（#1816）。引くのは素の名前だけで、最後に 1 回
    #[test]
    fn ログインシェルのpathにだけ在るcliを見つける() {
        use CandidateProbe::*;
        let (detection, tried, looked_up) = pick_with(
            &[
                ("tailscale", Absent),
                ("/opt/homebrew/bin/tailscale", Absent),
                (
                    "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
                    Absent,
                ),
            ],
            &[("/opt/local/bin/tailscale", Runnable)],
            |_| found_at("/opt/local/bin/tailscale"),
        );
        assert_eq!(
            detection,
            Detection::Runnable("/opt/local/bin/tailscale".into())
        );
        assert_eq!(looked_up, vec!["tailscale".to_string()]);
        assert_eq!(
            tried.last().map(String::as_str),
            Some("/opt/local/bin/tailscale")
        );
    }

    /// ログインシェルが固定の候補と同じ置き場を答えたら試し直さない（同じ 10 秒を 2 度待たない）
    #[test]
    fn ログインシェルが答えた置き場が試し済みなら試し直さない() {
        use CandidateProbe::*;
        let (detection, tried, _) = pick_with(
            &[
                ("tailscale", Absent),
                ("/opt/homebrew/bin/tailscale", Unrunnable),
            ],
            &[],
            |_| found_at("/opt/homebrew/bin/tailscale"),
        );
        assert_eq!(
            detection,
            Detection::Unrunnable("/opt/homebrew/bin/tailscale".into())
        );
        assert_eq!(tried.len(), 2, "試し済みの置き場を試し直した: {tried:?}");
    }

    /// ログインシェルを打ち切ったら「無い」と言い切らない（#1533 と同じ扱い。#1816）。
    /// 在るが動かない候補があるなら、そちら（在る）が優先する
    #[test]
    fn ログインシェルを打ち切ったら無いと言い切らない() {
        use CandidateProbe::*;
        let timed_out = || tako_core::platform::exe::BoundedFind {
            path: None,
            timeout: Some(login_timeout()),
        };
        let (detection, _, _) = pick_with(&[("tailscale", Absent), ("/x", Absent)], &[], |_| {
            timed_out()
        });
        assert_eq!(detection, Detection::Unconfirmed(login_timeout()));
        assert_eq!(detection.unconfirmed(), Some(&login_timeout()));
        assert_eq!(detection.slug(), "unknown");
        assert_eq!(detection.clone().into_present(), None);
        assert_eq!(detection.into_runnable(), None);

        let (detection, _, _) =
            pick_with(&[("tailscale", Absent), ("/x", Unrunnable)], &[], |_| {
                timed_out()
            });
        assert_eq!(detection, Detection::Unrunnable("/x".into()));
    }

    /// 明示のパス（`TAKO_TAILSCALE_BIN=/…`）はログインシェルで引き直さない（そのパスだけを試す）
    #[test]
    fn パスの候補はログインシェルで引き直さない() {
        use CandidateProbe::*;
        let (detection, _, looked_up) = pick_with(&[("/x/tailscale", Absent)], &[], |_| {
            panic!("パスの候補をログインシェルで引いた")
        });
        assert_eq!(detection, Detection::Absent);
        assert!(looked_up.is_empty());
    }

    /// #2513: 素の名前の候補はこのプロセスの PATH で引いた**絶対パスで試し、絶対パスで持つ**。
    /// 素の名前を probe にも答えにも渡さない（渡すと remote daemon の監視が PATH の空振りを繰り返す）
    #[test]
    fn 素の名前はこのプロセスのpathで引いた絶対パスで試して持つ() {
        use CandidateProbe::*;
        let (detection, tried, looked_up) = pick_resolving(
            &[
                ("tailscale", Absent),
                (
                    "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
                    Runnable,
                ),
            ],
            &[("/usr/x/bin/tailscale", Runnable)],
            |name| (name == "tailscale").then(|| "/usr/x/bin/tailscale".to_string()),
            false,
            |_| panic!("PATH で見つかったのにログインシェルを引いた"),
        );
        assert_eq!(
            detection,
            Detection::Runnable("/usr/x/bin/tailscale".into())
        );
        assert_eq!(tried, vec!["/usr/x/bin/tailscale".to_string()]);
        assert!(looked_up.is_empty());
    }

    /// #2513: 引けないことが「PATH に無い」を意味しないとき（Windows・A/B = `try_bare`）は
    /// 素の名前のまま試す = 従来と同じ答え
    #[test]
    fn 素の名前が引けなければ素の名前のまま試す() {
        use CandidateProbe::*;
        let (detection, tried, _) = pick_resolving(
            &[("tailscale", Runnable)],
            &[],
            |_| None,
            true,
            |_| panic!("見つかったのにログインシェルを引いた"),
        );
        assert_eq!(detection, Detection::Runnable("tailscale".into()));
        assert_eq!(tried, vec!["tailscale".to_string()]);
    }

    /// #2519: unix でこのプロセスの PATH に無い素の名前は**起こさない**（起こしても PATH の空振りしか
    /// 起きず、install の差し替えの後は空振りごとに AppleSystemPolicy の拒否が出る）。後ろの固定の
    /// 候補で見つかる答えは変わらない
    #[test]
    fn pathに無い素の名前は起こさずに後ろの候補へ進む() {
        use CandidateProbe::*;
        let (detection, tried, looked_up) = pick_resolving(
            &[
                ("tailscale", Runnable),
                ("/opt/homebrew/bin/tailscale", Runnable),
            ],
            &[],
            |_| None,
            false,
            |_| panic!("固定の候補で見つかったのにログインシェルを引いた"),
        );
        assert_eq!(
            detection,
            Detection::Runnable("/opt/homebrew/bin/tailscale".into())
        );
        assert_eq!(
            tried,
            vec!["/opt/homebrew/bin/tailscale".to_string()],
            "PATH に無い素の名前を起こした"
        );
        assert!(looked_up.is_empty());
    }

    /// #2519: 起こさなかった素の名前も、動く候補が無ければ最後にログインシェルの PATH で引き直す
    /// （#1816 の段は変わらない = 痩せた PATH の GUI から MacPorts / nix の CLI を見つけられる）
    #[test]
    fn 起こさなかった素の名前もログインシェルで引き直す() {
        use CandidateProbe::*;
        let (detection, tried, looked_up) = pick_resolving(
            &[
                ("tailscale", Runnable),
                ("/opt/homebrew/bin/tailscale", Absent),
            ],
            &[("/opt/local/bin/tailscale", Runnable)],
            |_| None,
            false,
            |_| found_at("/opt/local/bin/tailscale"),
        );
        assert_eq!(
            detection,
            Detection::Runnable("/opt/local/bin/tailscale".into())
        );
        assert_eq!(looked_up, vec!["tailscale".to_string()]);
        assert!(
            !tried.iter().any(|t| t == "tailscale"),
            "PATH に無い素の名前を起こした: {tried:?}"
        );

        // ログインシェルにも無ければ「無い」（素の名前を起こした修正前と同じ答え）
        let (detection, tried, _) = pick_resolving(
            &[
                ("tailscale", Runnable),
                ("/opt/homebrew/bin/tailscale", Absent),
            ],
            &[],
            |_| None,
            false,
            |_| tako_core::platform::exe::BoundedFind::default(),
        );
        assert_eq!(detection, Detection::Absent);
        assert_eq!(tried, vec!["/opt/homebrew/bin/tailscale".to_string()]);
    }

    /// #2513: PATH で引いた置き場が固定の候補と同じなら試し直さない（固まる CLI の上限 10 秒を 2 度待たない）
    #[test]
    fn pathで引いた置き場が固定の候補と同じなら試し直さない() {
        use CandidateProbe::*;
        let (detection, tried, _) = pick_resolving(
            &[
                ("tailscale", Absent),
                ("/opt/homebrew/bin/tailscale", Unrunnable),
            ],
            &[],
            |_| Some("/opt/homebrew/bin/tailscale".to_string()),
            false,
            |_| found_at("/opt/homebrew/bin/tailscale"),
        );
        assert_eq!(
            detection,
            Detection::Unrunnable("/opt/homebrew/bin/tailscale".into())
        );
        assert_eq!(
            tried,
            vec!["/opt/homebrew/bin/tailscale".to_string()],
            "同じ置き場を 2 度試した"
        );
    }

    /// 機械可読の 1 語は 4 通り（`check_status` の tailscale 項目の `status`。#1816）
    #[test]
    fn 検出の答えの語は4通り() {
        assert_eq!(Detection::Runnable("/x".into()).slug(), "ok");
        assert_eq!(Detection::Unrunnable("/x".into()).slug(), "unrunnable");
        assert_eq!(Detection::Absent.slug(), "missing");
        assert_eq!(Detection::Unconfirmed(login_timeout()).slug(), "unknown");
    }

    /// 実行できる候補があれば先頭のそれを採り、**後ろの候補は試さない**（#1797 前と同じ答え）
    #[test]
    fn 実行できる候補は動かない候補より優先する() {
        use CandidateProbe::*;
        let (detection, tried) = pick(&[
            ("tailscale", Unrunnable),
            ("/opt/homebrew/bin/tailscale", Absent),
            (
                "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
                Runnable,
            ),
            ("/後ろ", Runnable),
        ]);
        assert_eq!(
            detection,
            Detection::Runnable("/Applications/Tailscale.app/Contents/MacOS/Tailscale".into())
        );
        assert_eq!(tried.len(), 3, "採った後の候補まで試している: {tried:?}");
    }

    /// 動く候補が 1 つも無ければ「在るが動かない」先頭を返す（「無い」と言わない = 入れ直させない）
    #[test]
    fn 動かない候補しか無ければ在るものとして返す() {
        use CandidateProbe::*;
        let (detection, _) = pick(&[
            ("tailscale", Absent),
            ("/opt/homebrew/bin/tailscale", Unrunnable),
            (
                "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
                Unrunnable,
            ),
        ]);
        assert_eq!(
            detection,
            Detection::Unrunnable("/opt/homebrew/bin/tailscale".into())
        );
        assert_eq!(detection.clone().into_runnable(), None, "remote は使わない");
        assert_eq!(
            detection.into_present().as_deref(),
            Some("/opt/homebrew/bin/tailscale"),
            "依存段は導入済みと読む"
        );
    }

    #[test]
    fn どの候補も起動できなければ無い() {
        use CandidateProbe::*;
        let (detection, tried) = pick(&[("tailscale", Absent), ("/x", Absent)]);
        assert_eq!(detection, Detection::Absent);
        assert_eq!(tried.len(), 2);
        assert_eq!(detection.clone().into_present(), None);
        assert_eq!(detection.into_runnable(), None);
    }

    /// 1 候補の分類: 正常終了 = 動く / 非 0・上限超え = 在るが動かない / 起動できない = 無い
    #[cfg(unix)]
    #[test]
    fn 候補1つを3値に分ける() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tako_core::test_residue::ScratchDir::new("tako-1797-probe");
        let stub = |name: &str, body: &str| {
            let path = dir.path().join(name);
            std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("スタブ");
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
            path.to_str().expect("UTF-8").to_string()
        };
        let ok = stub("ok", "echo 1.80.0");
        let nonzero = stub("nonzero", "exit 1");
        // 上限が効かなければ 30 秒後に正常終了 = `Runnable` になるので、`Unrunnable` が
        // 返ること自体が「待ち切らずに打ち切った」証拠（所要は assert しない = conventions.md）
        let hang = stub("hang", "exec /bin/sleep 30");
        let missing = dir.path().join("missing");
        // 自分で終わるスタブ（ok / nonzero）は**終わるまで待つ**。作った直後のスタブの起動は
        // 負荷の下で 1 秒を超える（#1832 の実測: 54 回中 24 回が 1 秒で打ち切られた。
        // 同じ負荷でも `/bin/echo` は 30ms 未満）ので、短い上限では `ok` が「動かない」に化ける。
        // 打ち切りを見る `hang` だけを短い上限で試す（遅れても打ち切られるだけで答えは変わらない）
        let until_exit = std::time::Duration::from_secs(60);
        let cut_off = std::time::Duration::from_secs(1);

        assert_eq!(probe_candidate(&ok, until_exit), CandidateProbe::Runnable);
        assert_eq!(
            probe_candidate(&nonzero, until_exit),
            CandidateProbe::Unrunnable
        );
        assert_eq!(probe_candidate(&hang, cut_off), CandidateProbe::Unrunnable);
        assert_eq!(
            probe_candidate(missing.to_str().expect("UTF-8"), until_exit),
            CandidateProbe::Absent
        );
    }

    #[test]
    fn 完全稼働ならreadyでdns_nameとurlが取れる() {
        let status = status_from(&json!({
            "BackendState": "Running",
            "CertDomains": ["mac.tail1234.ts.net"],
            "Self": { "DNSName": "mac.tail1234.ts.net." },
        }));
        assert!(status.ready(), "missing: {:?}", status.missing);
        assert!(status.logged_in);
        assert!(status.https_enabled);
        assert_eq!(status.dns_name.as_deref(), Some("mac.tail1234.ts.net"));
        assert_eq!(
            status.ts_net_url().as_deref(),
            Some("https://mac.tail1234.ts.net")
        );
    }

    #[test]
    fn needslogin_は未ログインを報告する() {
        let status = status_from(&json!({
            "BackendState": "NeedsLogin",
        }));
        assert!(!status.ready());
        assert_eq!(status.missing, vec![MissingItem::NotLoggedIn]);
        assert!(!status.logged_in);
    }

    #[test]
    fn stopped_は接続無効を状態名つきで報告する() {
        let status = status_from(&json!({
            "BackendState": "Stopped",
        }));
        assert_eq!(
            status.missing,
            vec![MissingItem::BackendNotRunning("Stopped".into())]
        );
    }

    #[test]
    fn certdomainsが無ければhttps未有効() {
        // null のケース（弾 0 項目 6: HTTPS 未有効化）
        let status = status_from(&json!({
            "BackendState": "Running",
            "CertDomains": null,
            "Self": { "DNSName": "mac.tail1234.ts.net." },
        }));
        assert!(!status.https_enabled);
        assert_eq!(status.missing, vec![MissingItem::HttpsNotEnabled]);

        // 空配列のケース
        let status = status_from(&json!({
            "BackendState": "Running",
            "CertDomains": [],
            "Self": { "DNSName": "mac.tail1234.ts.net." },
        }));
        assert_eq!(status.missing, vec![MissingItem::HttpsNotEnabled]);
    }

    #[test]
    fn dnsnameが空でもhttps未有効として停止する() {
        let status = status_from(&json!({
            "BackendState": "Running",
            "CertDomains": ["x.ts.net"],
            "Self": { "DNSName": "" },
        }));
        assert_eq!(status.missing, vec![MissingItem::HttpsNotEnabled]);
        assert!(status.dns_name.is_none());
    }

    #[test]
    fn cli不在はclinotfoundのみを返す() {
        let status = setup_status_with(None);
        assert_eq!(status.missing, vec![MissingItem::CliNotFound]);
        assert!(status.cli_path.is_none());
        assert!(!status.daemon_running);
    }

    #[test]
    fn 実行不能なパスはデーモン未起動を返す() {
        let status = setup_status_with(Some("/nonexistent/tailscale-bin".into()));
        assert_eq!(status.missing, vec![MissingItem::DaemonNotRunning]);
        assert_eq!(
            status.cli_path.as_deref(),
            Some("/nonexistent/tailscale-bin")
        );
    }

    #[test]
    fn serve_stateは未設定と単純プロキシと他形式を区別する() {
        // 未設定（弾 0: `{}` が返る）
        assert_eq!(parse_serve_state(&json!({})), ServeState::NotConfigured);
        assert_eq!(
            parse_serve_state(&json!({ "Web": {} })),
            ServeState::NotConfigured
        );

        // tako 形式の単純プロキシ
        let serve = json!({
            "TCP": { "443": { "HTTPS": true } },
            "Web": {
                "mac.tail1234.ts.net:443": {
                    "Handlers": { "/": { "Proxy": "http://127.0.0.1:7749" } }
                }
            }
        });
        assert_eq!(
            parse_serve_state(&serve),
            ServeState::Proxy("http://127.0.0.1:7749".into())
        );

        // パス分けハンドラ = 他形式
        let multi = json!({
            "Web": {
                "mac.tail1234.ts.net:443": {
                    "Handlers": {
                        "/": { "Proxy": "http://127.0.0.1:7749" },
                        "/other": { "Path": "/srv" }
                    }
                }
            }
        });
        assert_eq!(parse_serve_state(&multi), ServeState::Other);

        // 443 以外のポートだけ = 他形式
        let alt_port = json!({
            "Web": {
                "mac.tail1234.ts.net:8443": {
                    "Handlers": { "/": { "Proxy": "http://127.0.0.1:9999" } }
                }
            }
        });
        assert_eq!(parse_serve_state(&alt_port), ServeState::Other);

        // "/" が Proxy でない（静的パス配信）= 他形式
        let path_serve = json!({
            "Web": {
                "mac.tail1234.ts.net:443": {
                    "Handlers": { "/": { "Path": "/srv/www" } }
                }
            }
        });
        assert_eq!(parse_serve_state(&path_serve), ServeState::Other);
    }

    #[test]
    fn proxy_target_for_portの形式() {
        assert_eq!(proxy_target_for_port(7749), "http://127.0.0.1:7749");
    }

    #[test]
    fn proxy_target_for_socketの形式() {
        let path = std::path::Path::new("/tmp/tako-remote.sock");
        assert_eq!(proxy_target_for_socket(path), "unix:/tmp/tako-remote.sock");
        let space_path = std::path::Path::new(
            "/Users/test/Library/Application Support/tako/remote/tako-remote.sock",
        );
        assert_eq!(
            proxy_target_for_socket(space_path),
            "unix:/Users/test/Library/Application Support/tako/remote/tako-remote.sock"
        );
    }

    #[test]
    fn host_eqは末尾ドットと大小文字を吸収する() {
        assert!(host_eq("mac.tail1234.ts.net.", "mac.tail1234.ts.net"));
        assert!(host_eq("MAC.tail1234.ts.net", "mac.tail1234.ts.net."));
        // `-1` サフィックス付きの二重登録ノードは**別物**（#1049 の取り違えの正体）
        assert!(!host_eq("mac-1.tail1234.ts.net", "mac.tail1234.ts.net"));
    }

    #[test]
    fn pick_node_indexは公開ノードと同じ相手を選ぶ() {
        let nodes = [Some("mac-1.tail1234.ts.net"), Some("mac.tail1234.ts.net")];
        // 公開 URL が mac なら、既定探索が mac-1 を指していても standalone を選ぶ
        assert_eq!(
            pick_node_index(&nodes, Some("mac.tail1234.ts.net")),
            Some(1)
        );
        assert_eq!(
            pick_node_index(&nodes, Some("mac-1.tail1234.ts.net")),
            Some(0)
        );
        // どちらでもないノード名 = この Mac には居ない
        assert_eq!(pick_node_index(&nodes, Some("other.ts.net")), None);
        // 期待ノードが無いとき（起動時の初回設定）は先頭 = 呼び出し側の優先順
        assert_eq!(pick_node_index(&nodes, None), Some(0));
        assert_eq!(pick_node_index(&[], None), None);
        // 応答しなかった系統（None）は選ばれない
        assert_eq!(
            pick_node_index(&[None, Some("mac.ts.net")], Some("mac.ts.net")),
            Some(1)
        );
    }

    #[test]
    fn ノードが見つからないときの説明に次の一手が入る() {
        let err = ServeHandleError::NodeNotFound {
            expected: "mac.ts.net".into(),
            seen: vec!["mac-1.ts.net".into()],
        };
        let text = err.describe();
        assert!(text.contains("mac.ts.net"));
        assert!(text.contains("mac-1.ts.net"));
        assert!(text.contains("tako remote stop"));
        assert!(ServeHandleError::CliNotFound
            .describe()
            .contains("tako remote setup"));
        assert!(ServeHandleError::NoDaemon.describe().contains("Tailscale"));
    }

    #[test]
    fn serve_handleの説明は相手を名指しする() {
        let pinned = ServeHandle {
            cli: "tailscale".into(),
            socket: Some("/var/run/tailscaled.socket".into()),
            variant_key: "standalone",
            node: Some("mac.ts.net".into()),
        };
        assert!(pinned.is_pinned());
        assert!(pinned
            .describe()
            .contains("--socket /var/run/tailscaled.socket"));
        let loose = ServeHandle {
            cli: "tailscale".into(),
            socket: None,
            variant_key: "auto",
            node: Some("mac-1.ts.net".into()),
        };
        assert!(!loose.is_pinned());
        assert!(loose.describe().contains("既定探索"));
    }

    #[test]
    fn serve_stateはunixソケットプロキシを認識する() {
        let serve = json!({
            "TCP": { "443": { "HTTPS": true } },
            "Web": {
                "mac.tail1234.ts.net:443": {
                    "Handlers": { "/": { "Proxy": "unix:/Users/test/Library/Application Support/tako/remote/tako-remote.sock" } }
                }
            }
        });
        assert_eq!(
            parse_serve_state(&serve),
            ServeState::Proxy(
                "unix:/Users/test/Library/Application Support/tako/remote/tako-remote.sock".into()
            )
        );
    }

    #[test]
    fn whoisのjsonからノード情報を組み立てる() {
        // 2026-07-17 実測の whois --json 形式（キーは抜粋）
        let json = json!({
            "Node": {
                "StableID": "nABCDEF123CNTRL",
                "Name": "iphone.tail1234.ts.net.",
                "Hostinfo": { "Hostname": "iPhone" },
            },
            "UserProfile": { "LoginName": "user@example.com" },
        });
        let info = parse_whois(&json).expect("パース成功");
        assert_eq!(info.stable_id, "nABCDEF123CNTRL");
        assert_eq!(info.node_name, "iphone.tail1234.ts.net");
        assert_eq!(info.hostname, "iPhone");
        assert_eq!(info.login, "user@example.com");
    }

    #[test]
    fn whoisのhostname欠落はnode_nameの先頭ラベルへフォールバックする() {
        let json = json!({
            "Node": {
                "StableID": "nXYZ",
                "Name": "ipad.tail1234.ts.net.",
                "Hostinfo": {},
            },
            "UserProfile": { "LoginName": "u@e.com" },
        });
        let info = parse_whois(&json).expect("パース成功");
        assert_eq!(info.hostname, "ipad");
    }

    #[test]
    fn whoisのstableid欠落はエラー() {
        let json = json!({ "Node": {}, "UserProfile": {} });
        assert!(matches!(parse_whois(&json), Err(WhoisError::Failed(_))));
    }

    #[test]
    fn missing_itemのdescribeは対処を含む() {
        assert!(MissingItem::CliNotFound.describe().contains("brew"));
        assert!(MissingItem::NotLoggedIn.describe().contains("tailscale up"));
        assert!(MissingItem::HttpsNotEnabled.describe().contains("MagicDNS"));
        assert!(MissingItem::BackendNotRunning("Stopped".into())
            .describe()
            .contains("Stopped"));
    }

    // --- #1038: 系統の検出・選択 -------------------------------------------

    #[test]
    fn 後始末は自分がいま張っている設定だけを解除する() {
        // #1038: 判定を「tako 形状か」に広げると、世代違いの daemon が終了したときに
        // **稼働中の daemon の設定まで消してしまう**（= 自分で 502 を作る）。
        // ここは完全一致に閉じる。実際の解除は serve_state を叩くので、
        // 純関数の側（is_reclaimable_target）と役割が違うことを固定しておく
        assert!(is_reclaimable_target(
            "http://127.0.0.1:1",
            Some("http://127.0.0.1:2")
        ));
        // ↑ 起動時の張り替えでは「他世代のループバック設定」も掴んでよい。
        // ↓ 後始末では掴んではいけない（この差が #1038 の肝）
    }

    #[test]
    fn tako形状のserve設定だけを張り替え対象と見なす() {
        // 自分がいま使っている target は当然回収してよい
        assert!(is_reclaimable_target(
            "http://127.0.0.1:100",
            Some("http://127.0.0.1:100")
        ));
        // tako が過去に張った形（UDS / ループバック TCP）は自分の残骸として回収する
        assert!(is_reclaimable_target("unix:/x/tako-remote.sock", None));
        assert!(is_reclaimable_target("http://127.0.0.1:65000", None));
        // ユーザーの独自設定には触らない
        assert!(!is_reclaimable_target("http://192.168.1.5:8080", None));
        assert!(!is_reclaimable_target("https://example.com", None));
        assert!(!is_reclaimable_target("http://localhost:3000", None));
        // ユーザーが自分で張った unix: 設定も掴まない（socket 名で絞る）
        assert!(!is_reclaimable_target("unix:/srv/my-app.sock", None));
    }

    #[test]
    fn unix_targetの失敗にだけ追加ヒントが付く() {
        assert!(unix_target_hint("unix:/x.sock").contains("TAKO_REMOTE_ENDPOINT"));
        assert_eq!(unix_target_hint("http://127.0.0.1:1"), "");
    }

    #[test]
    fn 既定探索の識別子はauto_で_guiは別名() {
        // 「既定探索」を gui と名乗ると standalone しか無い機で嘘になる。
        // ただしユーザーは「GUI 版を使う」と言うので別名として受理する
        assert_eq!(TailscaleVariant::Default.key(), "auto");
        assert_eq!(
            TailscaleVariant::parse("gui"),
            Some(TailscaleVariant::Default)
        );
        assert_eq!(
            TailscaleVariant::parse("auto"),
            Some(TailscaleVariant::Default)
        );
        assert!(!TailscaleVariant::Default.describe().starts_with("GUI 版"));
    }

    #[test]
    fn 系統の識別子は往復する() {
        assert_eq!(
            TailscaleVariant::parse("gui"),
            Some(TailscaleVariant::Default)
        );
        assert_eq!(
            TailscaleVariant::parse("Default"),
            Some(TailscaleVariant::Default)
        );
        assert_eq!(TailscaleVariant::Default.key(), "auto");
        assert_eq!(TailscaleVariant::Default.socket_arg(), None);
        assert_eq!(
            TailscaleVariant::Standalone("/var/run/x.sock".into()).socket_arg(),
            Some("/var/run/x.sock")
        );
        assert_eq!(
            TailscaleVariant::Standalone("/var/run/x.sock".into()).key(),
            "standalone"
        );
        assert_eq!(TailscaleVariant::parse("なにか"), None);
    }

    #[test]
    fn 別ノードか別バージョンなら同時稼働と判定する() {
        let mk = |node: &str, ver: &str| SetupStatus {
            dns_name: Some(node.into()),
            daemon_version: Some(ver.into()),
            ..Default::default()
        };
        // 実測の形: GUI 版と standalone は別ノード名・別バージョンで並ぶ
        // （ノード名は重複時に `-1` サフィックスが付く）
        assert!(is_coexisting(
            &mk("testhost-1.tail0.ts.net", "1.102.2"),
            &mk("testhost-2.tail0.ts.net", "1.98.8")
        ));
        // 同じデーモンを 2 通りで指しただけなら同時稼働ではない
        assert!(!is_coexisting(
            &mk("mac.tail0.ts.net", "1.98.8"),
            &mk("mac.tail0.ts.net", "1.98.8")
        ));
        // 材料が欠けていたら断定しない（誤警告を出さない）
        assert!(!is_coexisting(
            &mk("mac.tail0.ts.net", "1.98.8"),
            &SetupStatus::default()
        ));
    }

    fn candidate(key: &'static str, ready: bool, default_discovery: bool) -> VariantCandidate {
        VariantCandidate {
            key,
            ready,
            is_default_discovery: default_discovery,
            node: Some(format!("{key}-node")),
        }
    }

    #[test]
    fn 使える系統が1つならそれを選ぶ() {
        // standalone だけの機（GUI 版が入っていない人）は standalone に落ちる
        let picked = choose_variant(&[candidate("standalone", true, true)]).unwrap();
        assert_eq!(picked.0, "standalone");
        assert!(picked.1.contains("standalone-node"), "{}", picked.1);
        // GUI 版だけの機は GUI に落ちる
        assert_eq!(
            choose_variant(&[candidate("gui", true, true)]).unwrap().0,
            "gui"
        );
    }

    #[test]
    fn 使えない系統は候補から外す() {
        // GUI 版が未ログインなら standalone を選ぶ（GUI を無条件に優先しない）
        let picked = choose_variant(&[
            candidate("gui", false, true),
            candidate("standalone", true, false),
        ])
        .unwrap();
        assert_eq!(picked.0, "standalone");
    }

    #[test]
    fn 両方使えるときはノード実体として応答している方を選ぶ() {
        let picked = choose_variant(&[
            candidate("gui", true, true),
            candidate("standalone", true, false),
        ])
        .unwrap();
        assert_eq!(picked.0, "gui", "既定探索が応答している方");
        assert!(picked.1.contains("複数"), "{}", picked.1);
        // 既定探索が standalone 側なら standalone が選ばれる（GUI 決め打ちではない）
        let picked = choose_variant(&[
            candidate("gui", true, false),
            candidate("standalone", true, true),
        ])
        .unwrap();
        assert_eq!(picked.0, "standalone");
    }

    #[test]
    fn 使える系統が無ければ選ばない() {
        assert!(choose_variant(&[]).is_none());
        assert!(choose_variant(&[candidate("gui", false, true)]).is_none());
    }

    #[test]
    fn 同時稼働していなければ警告を出さない() {
        let survey = VariantSurvey::default();
        assert!(coexistence_warning(&survey).is_none());
    }

    /// この OS で絶対パスになる見本（Windows は `C:\…`・unix は `/…`）
    fn abs(rel: &str) -> std::path::PathBuf {
        if cfg!(windows) {
            std::path::PathBuf::from(format!(r"C:\{rel}"))
        } else {
            std::path::PathBuf::from(format!("/{rel}"))
        }
    }

    /// #2624: macOS（unix）の本物の置き場は #2619 のまま = 素の名前を PATH で引いたもの + 固定の候補。
    /// 重なりも並びも変えない
    #[test]
    fn unixの本物の置き場は2619のまま() {
        let resolved = "/opt/homebrew/bin/tailscale";
        let got = real_candidate_paths_with(TAILSCALE_CANDIDATES, |_| Some(resolved.into()), &[]);
        let want: Vec<std::path::PathBuf> = [
            resolved,
            "/opt/homebrew/bin/tailscale",
            "/usr/local/bin/tailscale",
            "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
        ]
        .iter()
        .map(std::path::PathBuf::from)
        .collect();
        assert_eq!(got, want);
        // PATH で引けなければ素の名前の分は載らない（#2619 と同じ）
        let got = real_candidate_paths_with(TAILSCALE_CANDIDATES, |_| None, &[]);
        assert_eq!(got, want[1..].to_vec());
    }

    /// #2624: Windows のインストーラの既定の置き場を本物と読む（#2624 前は偽物と読み、隔離中に本物の
    /// serve を張れた）。PATH で引いた置き場も本物、それ以外のパスは偽物のまま
    #[test]
    fn windowsのインストーラの置き場を本物と読む() {
        let program_files = abs("Program Files");
        let x86 = abs("Program Files (x86)");
        // 64bit のプロセス: ProgramFiles と ProgramW6432 は同じ = 1 つ
        let install = windows_install_paths(|key| match key {
            "ProgramFiles" | "ProgramW6432" => Some(program_files.clone().into_os_string()),
            _ => None,
        });
        let real_exe = program_files.join("Tailscale").join("tailscale.exe");
        assert_eq!(install, vec![real_exe.clone()]);
        // 32bit のプロセス: ProgramFiles は x86 側 → 64bit 側を ProgramW6432 で拾う
        let install32 = windows_install_paths(|key| match key {
            "ProgramFiles" => Some(x86.clone().into_os_string()),
            "ProgramW6432" => Some(program_files.clone().into_os_string()),
            _ => None,
        });
        assert!(install32.contains(&real_exe), "{install32:?}");
        // 未設定・空は足さない
        assert!(windows_install_paths(|_| None).is_empty());
        assert!(windows_install_paths(|_| Some(std::ffi::OsString::new())).is_empty());

        let on_path = abs("Tools").join("tailscale.exe");
        let real = real_candidate_paths_with(
            TAILSCALE_CANDIDATES,
            |name| (name == "tailscale").then(|| on_path.display().to_string()),
            &install,
        );
        let fake = |bin: &std::path::Path| {
            crate::remote_isolated_serve::overrides_to_fake(
                Some(bin.to_str().expect("utf-8")),
                |p| p.to_path_buf(),
                &real,
            )
        };
        assert!(!fake(&real_exe), "インストーラの置き場を偽物と読んだ");
        assert!(!fake(&on_path), "PATH で引いた置き場を偽物と読んだ");
        assert!(fake(&abs("sandbox").join("fake-tailscale.exe")));
        // 足す置き場が候補と重なれば 2 度載せない
        let twice = real_candidate_paths_with(
            TAILSCALE_CANDIDATES,
            |_| None,
            &[real_exe.clone(), real_exe],
        );
        assert_eq!(twice.len(), TAILSCALE_CANDIDATES.len() - 1 + 1);
    }

    /// 64bit の Windows の環境変数の見本（`ProgramFiles` と `ProgramW6432` が同じ置き場）
    fn program_files_var(
        base: &std::path::Path,
    ) -> impl Fn(&str) -> Option<std::ffi::OsString> + '_ {
        move |key| {
            matches!(key, "ProgramFiles" | "ProgramW6432").then(|| base.as_os_str().to_owned())
        }
    }

    /// #2772: Windows の検出の候補はインストーラの既定の置き場を含む（#2772 前は macOS の置き場だけで、
    /// `%ProgramFiles%\Tailscale\tailscale.exe` は隔離の門でしか引いていなかった）。unix の候補は変えない
    #[test]
    fn windowsの検出の候補はインストーラの既定の置き場を含む() {
        let program_files = abs("Program Files");
        let real_exe = program_files.join("Tailscale").join("tailscale.exe");
        let real_exe_str = real_exe.to_str().expect("utf-8").to_string();

        let win = detection_candidates(true, program_files_var(&program_files));
        assert!(
            win.contains(&real_exe_str),
            "Windows の検出の候補に Tailscale のインストーラの既定の置き場が無い: {win:?}"
        );
        // 固定の候補（PATH の素の名前が先頭）の並びは変えず、後ろへ足す
        assert_eq!(win[..TAILSCALE_CANDIDATES.len()], *TAILSCALE_CANDIDATES);
        assert_eq!(win.len(), TAILSCALE_CANDIDATES.len() + 1, "{win:?}");

        // unix は `ProgramFiles` が立っていても足さない = #2772 前と同じ候補
        let unix = detection_candidates(false, program_files_var(&program_files));
        assert_eq!(unix, TAILSCALE_CANDIDATES);
        // 環境変数が無ければ Windows でも固定の候補だけ
        assert_eq!(detection_candidates(true, |_| None), TAILSCALE_CANDIDATES);
    }

    /// #2772: 検出の候補と隔離の門の本物の置き場は同じ 1 実装（[`install_paths_for`]）を引く =
    /// 検出が使いうる置き場を門が偽物と読まない（片方だけ足すと食い違う）
    #[test]
    fn 検出の候補と隔離の門は同じインストーラの置き場を引く() {
        let program_files = abs("Program Files");
        let x86 = abs("Program Files (x86)");
        // 32bit のプロセス: 2 つの置き場が両方に載る
        let var = |key: &str| match key {
            "ProgramFiles" => Some(x86.clone().into_os_string()),
            "ProgramW6432" => Some(program_files.clone().into_os_string()),
            _ => None,
        };
        let install = install_paths_for(true, var);
        assert_eq!(install, windows_install_paths(var));
        assert_eq!(install.len(), 2, "{install:?}");
        let candidates = detection_candidates(true, var);
        let real = real_candidate_paths_with(TAILSCALE_CANDIDATES, |_| None, &install);
        for path in &install {
            let s = path.to_str().expect("utf-8");
            assert!(
                candidates.iter().any(|c| c == s),
                "検出の候補に {s} が無い: {candidates:?}"
            );
            assert!(real.contains(path), "隔離の門に {s} が無い: {real:?}");
        }
        // unix は両方とも足さない
        assert!(install_paths_for(false, var).is_empty());
    }

    /// #2772: Tailscale より先に起動した GUI（PATH が古い = 素の名前を引けない）でも、
    /// インストーラの既定の置き場の CLI を検出する。#2772 前は「無い」と答えていた
    #[test]
    fn pathが古いwindowsでもインストーラの置き場のtailscaleを見つける() {
        let program_files = abs("Program Files");
        let real_exe = program_files
            .join("Tailscale")
            .join("tailscale.exe")
            .to_str()
            .expect("utf-8")
            .to_string();
        let candidates = detection_candidates(true, program_files_var(&program_files));
        let candidates: Vec<&str> = candidates.iter().map(String::as_str).collect();
        let mut tried = Vec::new();
        let detection = pick_candidate(
            &candidates,
            |_| None,
            true, // Windows は引けない素の名前も素の名前のまま試す（try_unresolved_bare）
            |_| tako_core::platform::exe::BoundedFind::default(),
            |c| {
                tried.push(c.to_string());
                if c == real_exe {
                    CandidateProbe::Runnable
                } else {
                    CandidateProbe::Absent
                }
            },
        );
        assert_eq!(
            detection,
            Detection::Runnable(real_exe.clone()),
            "PATH の古い Windows で Tailscale のインストーラの既定の置き場を試していない（試した順: {tried:?}）"
        );
        // 素の名前（PATH）が先に試される = PATH に別の CLI があればそちらを採る並びは変えない
        assert_eq!(tried.first().map(String::as_str), Some("tailscale"));
    }
}
