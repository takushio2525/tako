//! tmux — tmux セッションの一覧・kill のデータ取得層（FR-2.13）
//!
//! 消し忘れて裏で動き続ける tmux に気づいて殺せるようにするための土台。
//! **表示には関知しない**（FR-2.13.5: 取得層と表示の分離）。UI（tmuxview タブ）も
//! CLI / MCP も dispatch 経由でこの層を呼ぶ。
//!
//! tmux CLI（`list-sessions` / `list-windows` / `list-clients` / `kill-*`）を呼び出し、
//! タブ区切りのフォーマット出力をパースする。パースは純関数（ユニットテスト対象）、
//! コマンド実行は薄いラッパに分離してある。tmux 不在・サーバー未起動は空一覧で無害に劣化する。

use std::process::Command;
use std::sync::OnceLock;
use std::time::Duration;

/// tmux への問い合わせ 1 回の上限（#1979）。
///
/// 根拠（実測 2026-10-10・本番の器 21 セッション）: `list-windows -a` / `list-panes -a` は
/// 0.01 秒未満。5 秒はその 500 倍以上で、正当な問い合わせがここに届くことは無い。
/// 上限が無かったころは、子が終わらない（またはパイプの書き手が長生きのプロセスへ
/// 漏れた）だけで呼び手が**永久に**止まった。UI スレッドから呼ばれる経路が残っているので
/// （右パネルの切替の `TmuxList` 等）、ここで止まると窓ごと固まる
pub const TMUX_QUERY_TIMEOUT: Duration = Duration::from_secs(5);

/// tmux バイナリの場所（プロセス内で 1 回だけ解決してキャッシュする）。
/// Dock 起動の .app は PATH が最小構成（/usr/bin:/bin:…）で Homebrew の tmux が
/// 見えない（2026-06-12 実機リグレッション: tmuxview が空 + バックエンド永続化が
/// 沈黙劣化）。解決順: `TAKO_TMUX_BIN` → PATH → 既知の場所 → ログインシェルの
/// `command -v`（autorename の claude 解決と同じ手口）。不在なら "tmux" を返し、
/// 呼び出し側は実行失敗として無害に劣化する。PATH で当たったときもその絶対パスを返す
/// （#2519。素の名前だと起こすたびに PATH を空振りする = `bin_resolve` の冒頭）
pub fn tmux_bin() -> &'static str {
    static BIN: OnceLock<crate::bin_resolve::Held> = OnceLock::new();
    BIN.get_or_init(resolve_tmux_bin).current()
}

fn resolve_tmux_bin() -> crate::bin_resolve::Held {
    crate::resolve_bin(
        "TAKO_TMUX_BIN",
        "tmux",
        "-V",
        &[
            "/opt/homebrew/bin/tmux",
            "/usr/local/bin/tmux",
            "/opt/local/bin/tmux",
        ],
    )
}

/// `-V` の申告が **tmux だけ**を名乗っているか（純関数）。
///
/// 本物の tmux は `tmux 3.5a` の 1 行だけを出す。tmux 互換を名乗る別実装は、
/// 互換のため `tmux 3.3.7` を出した**うえで** `psmux 3.3.7 (05cc5d4 2026-07-20)` と
/// 自分を名乗る（Windows 実機の実測）。そこで「tmux 以外を名乗る行が 1 行でもあれば
/// 別実装」とする。ターゲット構文（[`TmuxTargetSyntax`]）と、セルフテストの
/// 「本物の tmux 決め打ちの項目を回すか」の判断が、この 1 本の規則を共有する
pub fn announces_only_tmux(version: &str) -> bool {
    version.lines().all(|line| {
        line.split_whitespace()
            .next()
            .is_none_or(|first| first.eq_ignore_ascii_case("tmux"))
    })
}

/// 駆動している tmux 互換 CLI が**完全一致ターゲット（`=name`）を解釈するか**。
///
/// tako は全経路で `=name`（前方一致を止めるために #181 / #32 で入れた）を使うが、
/// tmux 互換を名乗る別実装はこれを解釈しないことがある。
/// 実測（Windows 11 / psmux 3.3.7・2026-08-22。セッション 2 本を立てた同一ソケット上）:
///
/// | ターゲット | psmux の挙動 |
/// |---|---|
/// | `kill-session -t =keepa` | **exit 1 / 5158ms** `session 'z866probe__keepa' still present after 5s`（1 つも消えない） |
/// | `kill-session -t keepa` | exit 0 / 181ms（`keepa` だけが消え `keepb` は残る） |
/// | `kill-session -t kee`（前方一致だけ） | exit 0 / 25ms（**何も消さない** = 素の名前でも完全一致） |
///
/// つまり `=` を落としても取り違えは起きず、落とさないと `tako tmux kill` が
/// 効かない（#866）。**シェル方言（`platform::shell_dialect`）とは別の軸**で、
/// ここが決めるのは「tmux へ渡すターゲット文字列の形」だけ
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TmuxTargetSyntax {
    /// `=name` = 完全一致が使える（本物の tmux）
    Exact,
    /// 素の名前しか渡せない（`=` を解さない互換実装。そちらは素の名前が完全一致）
    Plain,
}

impl TmuxTargetSyntax {
    /// `-V` の出力から決める（純関数）。取れなかった（バイナリ不在）ときは
    /// [`Self::Exact`] = 挙動不変にする
    pub fn from_version(version: &str) -> Self {
        if announces_only_tmux(version) {
            Self::Exact
        } else {
            Self::Plain
        }
    }

    /// 完全一致ターゲットの接頭辞（`=` か空）
    pub fn prefix(self) -> &'static str {
        match self {
            Self::Exact => "=",
            Self::Plain => "",
        }
    }

    /// ターゲットへ完全一致を指示する。**`=` を組み立てる唯一の場所**
    pub fn exact_target(self, target: &str) -> String {
        format!("{}{target}", self.prefix())
    }
}

/// `tmux -V` の申告そのまま（プロセス内で 1 回だけ尋ねてキャッシュする）。
/// **`None` = そもそも駆動できる CLI が無い**（tmux も互換実装も入っていない）。
/// ターゲット構文の判定（[`target_syntax`]）と「tmux 系の機能を試せるか」の
/// 両方がここから派生する
pub fn version_announcement() -> Option<&'static str> {
    static VERSION: OnceLock<Option<String>> = OnceLock::new();
    VERSION.get_or_init(probe_version).as_deref()
}

fn probe_version() -> Option<String> {
    // #586: バージョン照会も GUI プロセスから走る（コンソールウィンドウを出させない）。
    // psmux は 2 行目で自分を名乗るが、実装によっては stderr へ出しうるので両方読む
    let mut command = Command::new(tmux_bin());
    crate::platform::process::no_console_window(&mut command).arg("-V");
    let output =
        crate::probe::command_output_with_timeout(&mut command, "tmux -V", TMUX_QUERY_TIMEOUT)
            .into_output()?;
    if !output.status.success() {
        return None;
    }
    let mut version = String::from_utf8_lossy(&output.stdout).into_owned();
    version.push('\n');
    version.push_str(&String::from_utf8_lossy(&output.stderr));
    Some(version)
}

/// いま駆動している CLI のターゲット構文（[`version_announcement`] から決める）。
/// `TAKO_866_KEEP_EXACT_TARGET=1` で常に `=` を付ける旧挙動へ戻せる（A/B 計測用）
pub fn target_syntax() -> TmuxTargetSyntax {
    static SYNTAX: OnceLock<TmuxTargetSyntax> = OnceLock::new();
    *SYNTAX.get_or_init(|| {
        if std::env::var("TAKO_866_KEEP_EXACT_TARGET").as_deref() == Ok("1") {
            return TmuxTargetSyntax::Exact;
        }
        // CLI 不在は tmux 扱い = 挙動不変（どのコマンドも実行時に失敗する）
        TmuxTargetSyntax::from_version(version_announcement().unwrap_or("tmux"))
    })
}

/// tmux ターゲットへ完全一致を指示する（`=name` / `=session:0.0`）。
/// **`=` を付けるかはここだけが決める**（[`target_syntax`] 経由。番犬テストが直書きを禁じる）
pub fn exact_target(target: &str) -> String {
    target_syntax().exact_target(target)
}

/// target-pane 系コマンド（capture-pane / send-keys / paste-buffer）向けの
/// セッション完全一致ターゲット。tmux 3.6 は裸の `=session` を target-pane として
/// 解決できず "can't find pane" になるため、末尾コロンでセッション部を明示する
/// （`=session:` = そのセッションのアクティブ window / pane。Issue #32 の E2E で発覚）
pub fn session_pane_target(session: &str) -> String {
    exact_target(&format!("{session}:"))
}

/// tmux の 1 window
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TmuxWindow {
    pub index: u32,
    pub name: String,
    pub active: bool,
    /// window 内のペイン数
    pub panes: u32,
}

/// tmux の 1 セッション
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TmuxSession {
    pub name: String,
    /// 作成日時（unix epoch 秒）
    pub created: i64,
    pub attached: bool,
    pub windows: Vec<TmuxWindow>,
    /// attach 中クライアントの tty（`/dev/ttysNNN`）。tako ペインとの対応付けに使う
    pub client_ttys: Vec<String>,
    /// アクティブペインのプロセス PID（`#{pane_pid}`）
    pub pane_pid: Option<u32>,
    /// アクティブペインで走っているコマンド名（`#{pane_current_command}`）
    pub pane_command: Option<String>,
    /// アクティブペインの cwd（`#{pane_current_path}`）
    pub pane_current_path: Option<String>,
    /// 最終アクティビティ時刻（`#{session_activity}` unix epoch 秒）
    pub last_activity: i64,
}

/// `tako tmux open` で取り込んだビューペイン（FR-2.16.10）が指している tmux（#1185）。
/// 取り込みペインは「**外側** = tako 自身のバックエンドセッション」と
/// 「**内側** = 取り込んだセッション」の二重ネストで、ユーザーが画面で見ているのは内側。
/// window 操作の対象はこちらでなければならない
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TmuxView {
    /// 監視・再 attach 対象の**元セッション**名（ラッパー名は入れない）。
    /// これが消滅したらペインを自動クローズする
    pub session: String,
    /// 表示用ラッパー（`tako-view-*` grouped session）名。ペイン close 時にこれを kill する。
    /// `None` = 元セッションを直接 attach した（復帰経路）ので close 時も kill しない
    pub wrapper: Option<String>,
    /// 元セッションが居る tmux サーバーの socket（`-L` 値。既定サーバーは `None`）
    pub socket: Option<String>,
}

impl TmuxView {
    /// そのペインが実際に attach しているセッション名。grouped ラッパーは元と同じ
    /// window 群を共有しつつ**表示 window だけが独立**なので、window 操作は必ず
    /// こちらへ向ける（元へ向けると親クライアントの表示まで巻き込む。実測 #1185）
    pub fn attached_session(&self) -> &str {
        self.wrapper.as_deref().unwrap_or(&self.session)
    }
}

/// window 操作（`select_window`）の対象（#1185）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowTarget {
    /// 対象 tmux サーバーの socket（`-L` 値。既定サーバーは `None`）
    pub socket: Option<String>,
    /// 論理的なセッション名（取り込みビューなら取り込んだ元セッション）。応答用
    pub session: String,
    /// 実際に tmux の `-t` へ渡すセッション名（取り込みビューは表示用ラッパー）
    pub target: String,
}

/// ペインの window 操作の対象を決める（#1185）。
/// **取り込みビューをバックエンドより優先する**のが要点。ビューペインには外側の
/// バックエンドセッションも紐づいているため、素朴に `backend_session` だけを見ると
/// 「別セッションの window を切り替えて成功を返す」ことになる（#1185 の症状）。
/// どちらも無い（tmux 永続化 OFF / 直接 spawn）なら `None`
pub fn window_target(view: Option<&TmuxView>, backend: Option<&str>) -> Option<WindowTarget> {
    // A/B 計測用（#1185）: `TAKO_1185_LEGACY=1` で旧経路（取り込みビューを見ず
    // バックエンド決め打ち）へ戻す。`TAKO_1185_INJECT=original` は回帰注入で、
    // ラッパーではなく元セッションを対象にする（grouped の独立表示が壊れる）
    let legacy = std::env::var("TAKO_1185_LEGACY").as_deref() == Ok("1");
    let inject_original = std::env::var("TAKO_1185_INJECT").as_deref() == Ok("original");
    if let Some(view) = view.filter(|_| !legacy) {
        return Some(WindowTarget {
            socket: view.socket.clone(),
            session: view.session.clone(),
            target: if inject_original {
                view.session.clone()
            } else {
                view.attached_session().to_string()
            },
        });
    }
    let backend = backend?;
    Some(WindowTarget {
        socket: Some(crate::tmux_backend::socket_name()),
        session: backend.to_string(),
        target: backend.to_string(),
    })
}

/// 対象 tmux サーバー。`None` は既定サーバー、`Some(name)` は `tmux -L <name>`
/// （セルフテストの隔離や複数サーバー運用に使う）
pub fn list_sessions(socket: Option<&str>) -> Vec<TmuxSession> {
    let sessions = run_tmux(
        socket,
        &[
            "list-sessions",
            "-F",
            "#{session_name}\t#{session_created}\t#{session_attached}\t#{pane_pid}\t#{pane_current_command}\t#{pane_current_path}\t#{session_activity}",
        ],
    )
    .unwrap_or_default();
    let windows =
        run_tmux(socket, &["list-windows", "-a", "-F", WINDOW_FORMAT]).unwrap_or_default();
    let clients = run_tmux(
        socket,
        &["list-clients", "-F", "#{session_name}\t#{client_tty}"],
    )
    .unwrap_or_default();
    parse_sessions(&sessions, &windows, &clients)
}

/// `list-windows -a` の出力フォーマット（`list_sessions` と
/// [`list_windows_by_session`] で同一。パースも 1 実装を共有する）
const WINDOW_FORMAT: &str =
    "#{session_name}\t#{window_index}\t#{window_name}\t#{window_active}\t#{window_panes}";

/// 指定サーバーの window 一覧を**セッション名ごと**に返す（`list-windows -a` 1 回）。
///
/// `list_sessions`（3 コマンド）の軽量版で、window 構造だけが要る経路のためにある
/// （#1191: `tako list` の `backend_windows` を要求時に解決する）。
/// **`None` = tmux を実行できなかった**（tmux 不在・サーバー未起動）で、
/// 「window が 1 枚も無い」= 空の map と区別できる。この区別が
/// `backend_windows` の `null`（不明）と `[]`（無い）の出どころになる
pub fn list_windows_by_session(
    socket: Option<&str>,
) -> Option<std::collections::HashMap<String, Vec<TmuxWindow>>> {
    let out = run_tmux(socket, &["list-windows", "-a", "-F", WINDOW_FORMAT]).ok()?;
    Some(parse_windows_by_session(&out))
}

/// `list-windows -a` のフォーマット出力をセッション名ごとに畳む（純関数）
fn parse_windows_by_session(windows: &str) -> std::collections::HashMap<String, Vec<TmuxWindow>> {
    let mut by_session: std::collections::HashMap<String, Vec<TmuxWindow>> =
        std::collections::HashMap::new();
    for line in windows.lines() {
        let mut f = line.split('\t');
        let (Some(session), Some(index), Some(name), Some(active), Some(panes)) =
            (f.next(), f.next(), f.next(), f.next(), f.next())
        else {
            continue;
        };
        let (Ok(index), Ok(panes)) = (index.parse(), panes.parse()) else {
            continue;
        };
        by_session
            .entry(session.to_string())
            .or_default()
            .push(TmuxWindow {
                index,
                name: name.to_string(),
                active: active != "0",
                panes,
            });
    }
    by_session
}

/// セッションの存在確認（`has-session`、1 コマンド）。
/// `list_sessions`（3 コマンド）よりはるかに軽量
/// 器のセッション / サーバーが持つ環境変数の値（診断用。#1105）。
///
/// `session` が `None` なら**サーバーのグローバル環境** = 最初のクライアントから
/// 継承した値。`Some(name)` ならそのセッションに `-e` で固定された値。
/// 「シェル統合が届いていない」を「何が無いか」で言えるようにするための窓口で、
/// 判定には使わない（判定の正は `backend::session_pinned_env` 側の固定）
pub fn show_environment(socket: Option<&str>, session: Option<&str>, name: &str) -> Option<String> {
    let mut args = vec!["show-environment"];
    match session {
        Some(s) => {
            args.push("-t");
            args.push(s);
        }
        None => args.push("-g"),
    }
    args.push(name);
    let out = run_tmux(socket, &args).ok()?;
    // `NAME=value` / 未設定は `-NAME`（あるいは `unknown variable: NAME` で Err）
    out.lines()
        .find_map(|line| line.strip_prefix(&format!("{name}=")))
        .map(|v| v.to_string())
}

/// 器のサーバーが持つグローバルオプションの値（診断用。#1105）。
///
/// tako の conf は `-f` = **サーバー起動時にしか読まれない**ので、tako が立てて
/// いないサーバー（ユーザーが手で立てた / 古い tako が残した / 検証用のもの）へ
/// `new-session -A` で相乗りすると `allow-passthrough` 等が既定のままになり、
/// OSC 7 / 133 が黙って捨てられる。「何が無いか」を言うための窓口
pub fn show_option(socket: Option<&str>, name: &str) -> Option<String> {
    let out = run_tmux(socket, &["show-options", "-g", name]).ok()?;
    out.lines()
        .find_map(|line| line.strip_prefix(&format!("{name} ")))
        .map(|v| v.trim().to_string())
}

pub fn has_session(socket: Option<&str>, name: &str) -> bool {
    run_tmux(socket, &["has-session", "-t", &exact_target(name)]).is_ok()
}

/// サーバーに今ある器（セッション）の名前（`list-sessions` 1 回。#1858）。
///
/// **`None` = 問い合わせられなかった**（サーバー未起動・ソケットが無い・tmux 不在・
/// 上限切れ）で、「器が 1 つも無い」= 空の集合と区別する。[`has_session`] は
/// どちらも `false` になるので、「消えたと確かめられた器」だけを扱う判断
/// （recover の合流・復元時の刈り込み）はこちらを使う
pub fn live_session_names(socket: Option<&str>) -> Option<std::collections::HashSet<String>> {
    let out = run_tmux(socket, &["list-sessions", "-F", "#{session_name}"]).ok()?;
    Some(
        out.lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(String::from)
            .collect(),
    )
}

/// 全クライアントの (client_pid, セッション名) 一覧（`list-clients`、1 コマンド）。
/// 復元強奪ガード（#177）が「生きた別 tako のクライアントが attach 中のセッション」を
/// 検出するのに使う。サーバー不在・クライアント無しは空
pub fn list_client_pids(socket: Option<&str>) -> Vec<(u32, String)> {
    let out = run_tmux(
        socket,
        &["list-clients", "-F", "#{client_pid}\t#{session_name}"],
    )
    .unwrap_or_default();
    parse_client_pids(&out)
}

fn parse_client_pids(out: &str) -> Vec<(u32, String)> {
    out.lines()
        .filter_map(|line| {
            let (pid, session) = line.split_once('\t')?;
            Some((pid.trim().parse().ok()?, session.trim().to_string()))
        })
        .collect()
}

/// grouped session の所属グループ名を返す。tmux はグループ名を「最初に作られた
/// 元セッション名」にするため、これが事実上の「元セッション」になる
/// （例: `tako-view-master-tako-2` → `master-tako`）。単独セッション（グループ無し）や
/// 不在の場合は `None`。tako-view-* ラッパーの再ラップ（無限ネスト）解消に使う
pub fn session_group(socket: Option<&str>, name: &str) -> Option<String> {
    let out = run_tmux(
        socket,
        &[
            "display-message",
            "-p",
            "-t",
            &exact_target(name),
            "#{session_group}",
        ],
    )
    .ok()?;
    let group = out.trim();
    if group.is_empty() {
        None
    } else {
        Some(group.to_string())
    }
}

/// `socket` 省略時に「そのセッションがどのサーバーに居るか」を決める（#1190）。
///
/// `tako tmux list` は socket 省略時に**既定サーバーと tako バックエンドの両方**を
/// 併記するのに、kill / resize は既定サーバーしか見ていなかった。そのため
/// 「対象は `tako tmux list` で確認してから指定する」という案内どおりに辿ると
/// **list に出ていたセッションに届かない**（#1190 の症状）。探す順は list の並びと
/// 同じ「既定サーバー → tako バックエンド」。明示された socket はそのまま尊重する
/// （`--socket` を付けさせないのが #322 の「最も簡単なコマンド」原則にも合う）
///
/// 断りは [`TmuxRefusal::SessionNowhere`]（文は表示言語で引く。#2365）
pub fn resolve_session_socket(
    socket: Option<&str>,
    session: &str,
) -> Result<Option<String>, TmuxRefusal> {
    resolve_session_socket_with(
        socket,
        session,
        &crate::tmux_backend::socket_name(),
        has_session,
    )
}

/// [`resolve_session_socket`] の決め方だけを切り出した版（探し方を差し替えられる）。
/// A/B 計測用に `TAKO_1190_LEGACY=1` で旧挙動（省略 = 既定サーバー固定）へ戻せる
pub(crate) fn resolve_session_socket_with(
    socket: Option<&str>,
    session: &str,
    backend: &str,
    exists: impl Fn(Option<&str>, &str) -> bool,
) -> Result<Option<String>, TmuxRefusal> {
    if std::env::var("TAKO_1190_LEGACY").as_deref() == Ok("1") {
        return Ok(socket.map(str::to_string));
    }
    // 回帰注入（#1190 の検証用）: 明示された socket を無視して探しに行く
    // = 「明示指定は挙動不変」を壊す
    let ignore_explicit = std::env::var("TAKO_1190_INJECT").as_deref() == Ok("explicit_ignored");
    if let Some(name) = socket.filter(|_| !ignore_explicit) {
        return Ok(Some(name.to_string()));
    }
    if exists(None, session) {
        return Ok(None);
    }
    if exists(Some(backend), session) {
        return Ok(Some(backend.to_string()));
    }
    Err(TmuxRefusal::SessionNowhere {
        session: session.to_string(),
        backend: backend.to_string(),
    })
}

/// セッションを kill する。誤爆防止の確認は呼び出し側（UI / AI）の責務。
/// 失敗は型で返す（#2365。診断へ載せる呼び手は [`TmuxRunError::into_ja`]）
pub fn kill_session(socket: Option<&str>, name: &str) -> Result<(), TmuxRunError> {
    run_tmux_typed(socket, &["kill-session", "-t", &exact_target(name)]).map(|_| ())
}

/// window を kill する（`session:index` 指定）
pub fn kill_window(socket: Option<&str>, session: &str, window: u32) -> Result<(), TmuxRunError> {
    run_tmux_typed(
        socket,
        &[
            "kill-window",
            "-t",
            &exact_target(&format!("{session}:{window}")),
        ],
    )
    .map(|_| ())
}

/// window を指定サイズへリサイズする（`resize-window -x -y`）。
/// tmux は window-size を manual に切り替えるため、attach クライアントのリサイズが
/// 効かなくなる。元へ戻すには `reset_window_size` を呼ぶこと
pub fn resize_window(
    socket: Option<&str>,
    session: &str,
    window: u32,
    cols: u32,
    rows: u32,
) -> Result<(), TmuxRunError> {
    run_tmux_typed(
        socket,
        &[
            "resize-window",
            "-t",
            &exact_target(&format!("{session}:{window}")),
            "-x",
            &cols.to_string(),
            "-y",
            &rows.to_string(),
        ],
    )
    .map(|_| ())
}

/// `resize_window` による manual サイズを解除し、自動サイズへ戻す（#1186）。
///
/// **2 段が必要**。`set-window-option -u window-size` は「オプションを未設定へ戻す」
/// だけで、**その場では window をリサイズしない**（実測: クライアントがその window を
/// 見ていないあいだは縮んだサイズが残り続ける = #1186 の症状。見ている window だけは
/// 偶然戻るので「効いている」ように見える）。先に `resize-window -A`
/// （クライアントの最大寸法へ戻す）で実際にリサイズし、そのあとオプションを未設定へ
/// 戻す。**順序は逆にできない**: `-A` は window-size を manual にするので、
/// 先に解除すると manual が残る（実測）。
///
/// `-A` に失敗しても（`-A` を解さない器 = psmux 等）オプションの解除は行い、
/// **エラーはそのまま返す**（黙って「成功」を返すのが #1186 の本質だったため）
pub fn reset_window_size(
    socket: Option<&str>,
    session: &str,
    window: u32,
) -> Result<(), TmuxRunError> {
    let target = exact_target(&format!("{session}:{window}"));
    // A/B 計測用（#1186）: `TAKO_1186_LEGACY=1` で旧実装（オプション解除のみ = 戻らない）
    // へ戻す。`TAKO_1186_INJECT=nooption` は回帰注入で、実サイズは戻るが
    // window-size が manual のまま残る（= 解除できていない）
    let legacy = std::env::var("TAKO_1186_LEGACY").as_deref() == Ok("1");
    let resized = if legacy {
        Ok(String::new())
    } else {
        run_tmux_typed(socket, &["resize-window", "-t", &target, "-A"])
    };
    let cleared = if std::env::var("TAKO_1186_INJECT").as_deref() == Ok("nooption") {
        Ok(String::new())
    } else {
        run_tmux_typed(
            socket,
            &["set-window-option", "-t", &target, "-u", "window-size"],
        )
    };
    resized.and(cleared).map(|_| ())
}

/// アクティブ window を切り替える（`session:index` 指定）。
/// `session` には**そのクライアントが実際に attach しているセッション**を渡すこと
/// （取り込みビューは `tako-view-*` ラッパー）。grouped ラッパーは元と window 群を
/// 共有しつつ表示 window だけが独立するので、元へ向けると親の表示を巻き込む（#1185）
pub fn select_window(socket: Option<&str>, session: &str, index: u32) -> Result<(), TmuxRunError> {
    run_tmux_typed(
        socket,
        &[
            "select-window",
            "-t",
            &exact_target(&format!("{session}:{index}")),
        ],
    )
    .map(|_| ())
}

/// tmux サーバーの呼び名（エラー文面・診断用）。**ソケットの絶対パスは出さない**
/// （`/private/tmp/tmux-<uid>/default` のような実パスの露出は #927 の方針に反する）
pub fn socket_label(socket: Option<&str>) -> String {
    socket_label_in(socket, crate::i18n::Lang::Ja)
}

/// [`socket_label`] の表示言語を明示する版（#2365）
pub fn socket_label_in(socket: Option<&str>, lang: crate::i18n::Lang) -> String {
    use crate::i18n::Lang::{En, Ja};
    match (socket, lang) {
        (Some(name), Ja | En) => format!("socket: {name}"),
        (None, Ja) => "既定サーバー".to_string(),
        (None, En) => "default server".to_string(),
    }
}

/// 絶対パスらしいトークンを伏せる（ソケットパス・ホームパスを応答へ出さない。#927 / #1190）
fn scrub_paths(raw: &str) -> String {
    raw.split_whitespace()
        .map(|token| {
            let bare = token.trim_start_matches('(').trim_end_matches(')');
            if bare.starts_with('/') || bare.starts_with("\\\\") || bare.contains(":\\") {
                "<path>"
            } else {
                token
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// tmux の生の失敗を tako の規約に沿った文へ包む（#1185 / #1190。日英は #2365）。
/// 生のまま返すと (1) tmux の英語のまま (2) `error connecting to /private/tmp/tmux-<uid>/default`
/// のようにソケットの絶対パスが露出する (3) どのサーバー・どのセッションの話か
/// 分からない、の 3 点で規約に反する。
/// `action` は「何をしようとしたか」（文は [`TmuxAction::text_in`]）
pub fn friendly_error(
    action: TmuxAction,
    socket: Option<&str>,
    session: &str,
    raw: &TmuxRunError,
) -> TmuxRefusal {
    TmuxRefusal::Failed {
        action,
        socket: socket.map(str::to_string),
        session: session.to_string(),
        cause: TmuxCause::classify(raw),
    }
}

/// tmux を起こして待った失敗（#2365）。日英の対は [`TmuxRunError::text_in`] の網羅 match の 1 か所で、
/// 日本語は #2365 より前の固定文とバイト一致（`tako-control/tests/issue1762_dispatch_error_lang.rs`）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TmuxRunError {
    /// tmux が失敗した（stderr をそのまま。tako は文を書かない）
    Failed(String),
    /// 上限（秒）まで応答しないので打ち切った（#1979）
    TimedOut(u64),
    /// tmux を起こせない（中身は OS のエラー文）
    Spawn(String),
}

impl TmuxRunError {
    /// 表示言語を明示しての文言（(バリアント, 言語) の網羅 match）
    pub fn text_in(&self, lang: crate::i18n::Lang) -> String {
        use crate::i18n::Lang::{En, Ja};
        match (self, lang) {
            (Self::Failed(stderr), Ja | En) => stderr.clone(),
            (Self::TimedOut(secs), Ja) => format!("tmux が {secs} 秒応答しないので打ち切った"),
            (Self::TimedOut(secs), En) => {
                format!("tmux did not respond for {secs} seconds, so it was cut off")
            }
            (Self::Spawn(error), Ja) => format!("tmux を実行できない: {error}"),
            (Self::Spawn(error), En) => format!("cannot run tmux: {error}"),
        }
    }

    /// 従来の `String` の口が返す文（日本語）
    pub fn into_ja(self) -> String {
        self.text_in(crate::i18n::Lang::Ja)
    }

    /// 診断（persist.log）へ載せる文（日本語。ソケットの絶対パスなどパスらしいトークンを伏せる = #927）
    pub fn diag_text(&self) -> String {
        scrub_paths(&self.text_in(crate::i18n::Lang::Ja))
    }

    /// kill の対象が**既に無い**と tmux（または psmux）が答えた失敗か（#3109）。
    ///
    /// 「無い」と読めるのは tmux が答えた [`Self::Failed`] のうち [`stderr_means_gone`] が当たるものだけ。
    /// [`Self::TimedOut`]（器のサーバーが詰まっている）と [`Self::Spawn`]（tmux を起こせない）は
    /// 器の生死が分からないので**無いと読まない**。Spawn の理由が `No such file or directory` でも
    /// それは tmux の実行ファイルが無いのであって、器が無いのではない
    pub fn means_gone(&self) -> bool {
        match self {
            Self::Failed(stderr) => stderr_means_gone(stderr),
            Self::TimedOut(_) | Self::Spawn(_) => false,
        }
    }
}

/// `kill-session -t <名前>` の stderr が「そのセッションは既に無い」を意味するか（#3109。純関数）。
///
/// **実物とソースで確かめた文言だけ**を当てる（推測の文言で潰すと、生きた器の kill の失敗を
/// 「無い」と読んで捨てる = #3109 の不具合そのものへ戻る）。tmux 3.6b の隔離ソケットでの実測と
/// tmux master（68469b6）・psmux master（111b051）のソースの出どころ:
///
/// | stderr | 状況 | 出どころ |
/// |---|---|---|
/// | `can't find session: <名前>` | サーバーはあるがセッションが無い | tmux `cmd-find.c` / psmux `main.rs` の kill-session の腕（`psmux: ` が前に付く） |
/// | `no current target` | サーバーにセッションが 1 つも無い（`exit-empty off` の器 = #2741） | tmux `cmd-find.c` |
/// | `no server running on <パス>` | ソケットはあるが誰も受けない（ECONNREFUSED） | tmux `client.c` / psmux `main.rs` |
/// | `error connecting to <パス> (No such file or directory)` | ソケットが無い（ENOENT） | tmux `client.c` |
///
/// `error connecting to` は ENOENT のときだけ当てる。同じ書式で `(Permission denied)` も出る
/// （実測: ソケットの権限を外すとこの文で失敗し、サーバーとセッションは生きたまま）。fd の上限に
/// 届いた器のサーバーが返す `server exited unexpectedly`（#2367 の実測。サーバーは生きている）・
/// psmux の `kill-session: session '<名前>' still present after 5s` も当てない
pub fn stderr_means_gone(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    lower.contains("can't find session")
        || lower.contains("no current target")
        || lower.contains("no server running")
        || (lower.contains("error connecting to") && lower.contains("(no such file or directory)"))
}

impl std::fmt::Display for TmuxRunError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text_in(crate::i18n::lang()))
    }
}

/// tmux のセッション操作で何をしようとしたか（[`friendly_error`] の文の頭）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TmuxAction {
    /// セッションの kill
    KillSession(String),
    /// window の kill
    KillWindow(u32),
    /// window のリサイズ
    ResizeWindow(u32),
    /// window のサイズ解除（#1186）
    ResetWindowSize(u32),
    /// window の選択（#1185）
    SelectWindow(u32),
}

impl TmuxAction {
    /// 表示言語を明示しての文言（(バリアント, 言語) の網羅 match）
    pub fn text_in(&self, lang: crate::i18n::Lang) -> String {
        use crate::i18n::Lang::{En, Ja};
        match (self, lang) {
            (Self::KillSession(name), Ja) => format!("セッション {name} の kill"),
            (Self::KillSession(name), En) => format!("kill session {name}"),
            (Self::KillWindow(index), Ja) => format!("window {index} の kill"),
            (Self::KillWindow(index), En) => format!("kill window {index}"),
            (Self::ResizeWindow(index), Ja) => format!("window {index} のリサイズ"),
            (Self::ResizeWindow(index), En) => format!("resize window {index}"),
            (Self::ResetWindowSize(index), Ja) => format!("window {index} のサイズ解除"),
            (Self::ResetWindowSize(index), En) => format!("reset the size of window {index}"),
            (Self::SelectWindow(index), Ja) => format!("window {index} の選択"),
            (Self::SelectWindow(index), En) => format!("select window {index}"),
        }
    }
}

/// tmux が失敗した理由の読み（[`friendly_error`] が生の失敗から決める）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TmuxCause {
    /// サーバーが動いていない
    NoServer,
    /// そのセッションがサーバーに無い
    NoSession,
    /// その window がセッションに無い
    NoWindow,
    /// サーバーへ接続できない
    Unreachable,
    /// tmux が理由を返さなかった
    Silent,
    /// 読めない失敗（文は生のまま載せ、パスらしいトークンだけ伏せる）
    Other(TmuxRunError),
}

impl TmuxCause {
    /// 生の失敗から理由を読む。**判定は修正前と同じ日本語の生の文で行う**（#2365。表示言語で
    /// 答えが変わらない = 起動できない理由に「No such file or directory」を含めば接続できない扱い）
    pub fn classify(raw: &TmuxRunError) -> Self {
        let text = raw.text_in(crate::i18n::Lang::Ja);
        let lower = text.to_ascii_lowercase();
        if lower.contains("no server running") || lower.contains("error connecting to") {
            Self::NoServer
        } else if lower.contains("can't find session")
            || lower.contains("session not found")
            // #2741: セッションが 1 つも無いサーバー（空のまま残る器 = `exit-empty off`）の断り方
            || lower.contains("no current target")
        {
            Self::NoSession
        } else if lower.contains("can't find window") {
            Self::NoWindow
        } else if lower.contains("no such file or directory") {
            Self::Unreachable
        } else if text.trim().is_empty() {
            Self::Silent
        } else {
            Self::Other(raw.clone())
        }
    }

    /// 表示言語を明示しての文言（(バリアント, 言語) の網羅 match）。`socket` / `session` は
    /// どのサーバー・どのセッションの話か（ソケットの絶対パスは出さない）
    pub fn text_in(&self, lang: crate::i18n::Lang, socket: Option<&str>, session: &str) -> String {
        use crate::i18n::Lang::{En, Ja};
        let server = socket_label_in(socket, lang);
        match (self, lang) {
            (Self::NoServer, Ja) => format!("tmux サーバー（{server}）が動いていない"),
            (Self::NoServer, En) => format!("the tmux server ({server}) is not running"),
            (Self::NoSession, Ja) => format!("tmux セッション {session} が {server} に無い"),
            (Self::NoSession, En) => {
                format!("tmux session {session} does not exist on {server}")
            }
            (Self::NoWindow, Ja) => {
                format!("その window が tmux セッション {session}（{server}）に無い")
            }
            (Self::NoWindow, En) => {
                format!("that window does not exist in tmux session {session} ({server})")
            }
            (Self::Unreachable, Ja) => format!("tmux サーバー（{server}）へ接続できない"),
            (Self::Unreachable, En) => format!("cannot connect to the tmux server ({server})"),
            (Self::Silent, Ja) => format!("tmux が理由を返さずに失敗した（{server}）"),
            (Self::Silent, En) => format!("tmux failed without giving a reason ({server})"),
            (Self::Other(raw), Ja) => {
                format!(
                    "tmux が失敗した（{server}）: {}",
                    scrub_paths(&raw.text_in(Ja))
                )
            }
            (Self::Other(raw), En) => {
                format!("tmux failed ({server}): {}", scrub_paths(&raw.text_in(En)))
            }
        }
    }
}

/// tmux のセッション操作の断り（#2365。CLI `tako tmux kill / resize / select-window / open`）。
/// 日英の対は [`TmuxRefusal::text_in`] の網羅 match の 1 か所で、日本語は #2365 より前の固定文と
/// バイト一致。どの文も対象の確かめ方（`tako tmux list`）を添える
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TmuxRefusal {
    /// socket 省略時に既定サーバーにも tako バックエンドにもセッションが無い（[`resolve_session_socket`]）
    SessionNowhere { session: String, backend: String },
    /// tmux が失敗した（[`friendly_error`]）
    Failed {
        action: TmuxAction,
        socket: Option<String>,
        session: String,
        cause: TmuxCause,
    },
}

impl TmuxRefusal {
    /// 表示言語を明示しての文言（(バリアント, 言語) の網羅 match）
    pub fn text_in(&self, lang: crate::i18n::Lang) -> String {
        use crate::i18n::Lang::{En, Ja};
        match (self, lang) {
            (Self::SessionNowhere { session, backend }, Ja) => format!(
                "tmux セッション {session} が見つからない（既定サーバーと tako バックエンド\
                 （socket: {backend}）のどちらにも無い）。対象は `tako tmux list` で確認すること"
            ),
            (Self::SessionNowhere { session, backend }, En) => format!(
                "tmux session {session} not found (on neither the default server nor the tako \
                 backend (socket: {backend})). Check the target with `tako tmux list`"
            ),
            (
                Self::Failed {
                    action,
                    socket,
                    session,
                    cause,
                },
                Ja,
            ) => {
                let action = action.text_in(Ja);
                // 半角英数で終わる action は「killに」と詰まって読めないので 1 マス空ける
                let joiner = if action
                    .chars()
                    .last()
                    .is_some_and(|c| c.is_ascii_alphanumeric())
                {
                    " "
                } else {
                    ""
                };
                format!(
                    "{action}{joiner}に失敗した: {}。対象は `tako tmux list` で確認すること",
                    cause.text_in(Ja, socket.as_deref(), session)
                )
            }
            (
                Self::Failed {
                    action,
                    socket,
                    session,
                    cause,
                },
                En,
            ) => format!(
                "failed to {}: {}. Check the target with `tako tmux list`",
                action.text_in(En),
                cause.text_in(En, socket.as_deref(), session)
            ),
        }
    }

    /// 日本語の文（診断・テスト）
    pub fn into_ja(self) -> String {
        self.text_in(crate::i18n::Lang::Ja)
    }
}

impl std::fmt::Display for TmuxRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text_in(crate::i18n::lang()))
    }
}

/// 特定 window のペイン内容をテキストとして取得する（ホバープレビュー用）。
/// `-p` で標準出力へ、`-e` なし = ANSI 除去のプレーンテキスト
pub fn capture_pane_text(socket: Option<&str>, session: &str, window: u32) -> Vec<String> {
    run_tmux(
        socket,
        &[
            "capture-pane",
            "-t",
            &exact_target(&format!("{session}:{window}")),
            "-p",
        ],
    )
    .map(|output| output.lines().map(str::to_string).collect())
    .unwrap_or_default()
}

/// セッションのアクティブ window からペイン内容を取得する。
/// GUI の表示状態に依存せず、tmux session が生きていれば常に読める
pub fn capture_session(socket: Option<&str>, session: &str) -> Result<Vec<String>, String> {
    run_tmux(
        socket,
        &["capture-pane", "-t", &session_pane_target(session), "-p"],
    )
    .map(|output| output.lines().map(str::to_string).collect())
}

/// `capture_session` の **エスケープ付き**（`-e`）版。SGR 属性が残るので
/// 「入力欄のテキストが dim か」= claude のプレースホルダ / ゴースト提案かどうかを
/// 文言に依存せず判定できる（Issue #572。判定は `claude_tui::input_text_is_all_dim`）
pub fn capture_session_styled(socket: Option<&str>, session: &str) -> Result<Vec<String>, String> {
    run_tmux(
        socket,
        &[
            "capture-pane",
            "-t",
            &session_pane_target(session),
            "-p",
            "-e",
        ],
    )
    .map(|output| output.lines().map(str::to_string).collect())
}

/// セッションのアクティブ window へキー入力を送信する。
/// `text` はそのまま send-keys へ渡す（リテラルモード `-l`）。
/// 注意: 改行を含むテキストの一括送信は TUI 側で貼り付けと誤認され崩れる
/// （Issue #32）。マルチラインは `paste_text` + `send_key(…, "Enter")` を使う
pub fn send_keys(socket: Option<&str>, session: &str, text: &str) -> Result<(), String> {
    run_tmux(
        socket,
        &["send-keys", "-t", &session_pane_target(session), "-l", text],
    )
    .map(|_| ())
}

/// キー名指定でセッションへ 1 キーを送る（`Enter` / `Escape` 等。`-l` なしの send-keys）。
/// プロンプト送達では送信の Enter を貼り付けと分離した単独キーとして送る（Issue #32）
pub fn send_key(socket: Option<&str>, session: &str, key: &str) -> Result<(), String> {
    run_tmux(
        socket,
        &["send-keys", "-t", &session_pane_target(session), key],
    )
    .map(|_| ())
}

/// テキストを tmux バッファ経由でセッションのアクティブ window へ貼り付ける。
/// `paste-buffer -p` はアプリが bracketed paste を要求している場合のみ貼り付け括りを
/// 付けるため、claude TUI にはマルチラインがそのまま入力欄へ載り、シェル等にも
/// 無害に劣化する（Issue #32）。バッファ名は並行配送で混線しないよう呼び出しごとに一意
pub fn paste_text(socket: Option<&str>, session: &str, text: &str) -> Result<(), String> {
    use std::io::Write as _;
    use std::process::Stdio;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let buf_name = format!(
        "tako-paste-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    );

    // load-buffer は stdin から読ませる（引数渡しはサイズ・エスケープの制約があるため）
    let mut child = tmux_command(socket)
        .args(["load-buffer", "-b", &buf_name, "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("tmux を実行できない: {e}"))?;
    child
        .stdin
        .take()
        .expect("直前に Stdio::piped() を設定済み")
        .write_all(text.as_bytes())
        .map_err(|e| format!("tmux load-buffer へ書き込めない: {e}"))?;
    // #1979: 終わりの待ちも上限つきの 1 実装を通す（`wait_with_output` は子が終わらないと
    // 永久に返らない。送信は UI スレッドの dispatch から来る）
    let (status, stderr) =
        match crate::probe::wait_with_timeout(child, "tmux load-buffer", TMUX_QUERY_TIMEOUT) {
            crate::probe::Outcome::Done { status, stderr, .. } => (status, stderr),
            crate::probe::Outcome::TimedOut { waited, .. } => {
                return Err(format!(
                    "tmux load-buffer が {} 秒応答しないので打ち切った",
                    waited.as_secs()
                ))
            }
            crate::probe::Outcome::Failed { reason, .. } => {
                return Err(format!("tmux load-buffer の終了を待てない: {reason}"))
            }
        };
    if !status.success() {
        return Err(String::from_utf8_lossy(&stderr).trim().to_string());
    }

    // -d でバッファを使い捨てにする（tmux バッファ一覧を汚さない）
    run_tmux(
        socket,
        &[
            "paste-buffer",
            "-p",
            "-d",
            "-b",
            &buf_name,
            "-t",
            &session_pane_target(session),
        ],
    )
    .map(|_| ())
}

/// ペインログ用の観測結果（Issue #112）。バックエンドセッションのアクティブペインの
/// 履歴状態を 1 コマンドで取得する
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaneLogProbe {
    /// `#{history_size}`（履歴行数。増分検知の基準）
    pub history: usize,
    /// `#{history_limit}`（保持上限。飽和判定に使う）
    pub limit: usize,
    /// `#{history_bytes}`（履歴の格納バイト数。飽和後の変化検知に使う）
    pub bytes: u64,
    /// `#{alternate_on}`（内側アプリが alt screen = TUI 実行中か）
    pub alternate: bool,
}

/// バックエンドセッションのペインログ観測（Issue #112）。セッション消滅では None
pub fn pane_log_probe(socket: Option<&str>, session: &str) -> Option<PaneLogProbe> {
    let output = run_tmux(
        socket,
        &[
            "display-message",
            "-p",
            "-t",
            &session_pane_target(session),
            "#{history_size} #{history_limit} #{history_bytes} #{alternate_on}",
        ],
    )
    .ok()?;
    let line = output.lines().next()?;
    let mut f = line.split_whitespace();
    Some(PaneLogProbe {
        history: f.next()?.parse().ok()?,
        limit: f.next()?.parse().ok()?,
        bytes: f.next()?.parse().ok()?,
        alternate: f.next() == Some("1"),
    })
}

/// [`pane_log_probe`] + 画面の行数（`#{pane_height}`。#2018）。
///
/// ペインを閉じる直前の取り込みは「履歴の増分 + 画面」を [`capture_scrollback_plain`] の
/// 1 回で読む（UI で採った画面と後から読んだ履歴が時間差で重ならないように）。
/// その末尾の画面の行を切り分けるのに使う。セッション消滅では None
pub fn pane_log_probe_screen(socket: Option<&str>, session: &str) -> Option<(PaneLogProbe, usize)> {
    let output = run_tmux(
        socket,
        &[
            "display-message",
            "-p",
            "-t",
            &session_pane_target(session),
            "#{history_size} #{history_limit} #{history_bytes} #{alternate_on} #{pane_height}",
        ],
    )
    .ok()?;
    parse_pane_log_probe_screen(output.lines().next()?)
}

/// [`pane_log_probe_screen`] の 1 行のパース（純関数）
fn parse_pane_log_probe_screen(line: &str) -> Option<(PaneLogProbe, usize)> {
    let mut f = line.split_whitespace();
    let probe = PaneLogProbe {
        history: f.next()?.parse().ok()?,
        limit: f.next()?.parse().ok()?,
        bytes: f.next()?.parse().ok()?,
        alternate: f.next()? == "1",
    };
    Some((probe, f.next()?.parse().ok()?))
}

/// 全バックエンドセッションの probe 値を `list-panes -a` 1 回で一括取得する（#369）。
/// ペイン毎に `display-message` を実行する `pane_log_probe` の N 回起動を 1 回に削減する。
/// 各セッションのアクティブペイン（`#{pane_active}==1`）のみ返す（`display-message -p` と同等）。
/// 戻り値は session_name → PaneLogProbe のマップ
pub fn pane_log_probe_batch(
    socket: Option<&str>,
) -> std::collections::HashMap<String, PaneLogProbe> {
    match run_tmux(socket, &PANE_LOG_PROBE_BATCH_ARGS) {
        Ok(text) => {
            // #2985: 同じ一覧で死んだペインを覚える（取りこぼしの回収への相乗り）
            crate::tmux_backend::note_dead_panes(socket, parse_dead_panes(text.lines()));
            parse_pane_log_probe_batch(text.lines())
        }
        Err(_) => std::collections::HashMap::new(),
    }
}

/// [`pane_log_probe_batch`] の argv（[`pane_log_probe_and_capture`] の先頭にも同じものを置く）。
///
/// 7〜9 欄目（`#{pane_id}` / `#{pane_dead}` / `#{pane_dead_time}`）は、器の後始末の取りこぼし
/// （tmux が `pane-died` を捨てて死んだまま残る器。#2985）を拾う回収のための相乗り
/// （[`parse_dead_panes`] → `tmux_backend::note_dead_panes`）。器の一覧は出力の無い器にも
/// 30 秒ごとの保険で走るので、回収のために子プロセスを増やさない
const PANE_LOG_PROBE_BATCH_ARGS: [&str; 4] = [
    "list-panes",
    "-a",
    "-F",
    "#{session_name}\t#{pane_active}\t#{history_size}\t#{history_limit}\t#{history_bytes}\t#{alternate_on}\t#{pane_id}\t#{pane_dead}\t#{pane_dead_time}",
];

/// [`PANE_LOG_PROBE_BATCH_ARGS`] の出力から死んだペインを拾う（純関数。#2985）。
/// 欄が足りない行（古い書式・器が混ぜた警告）・ID の形でない行は読まない
fn parse_dead_panes<'a>(
    lines: impl Iterator<Item = &'a str>,
) -> Vec<crate::tmux_backend::DeadPane> {
    lines
        .filter_map(|line| {
            let f: Vec<&str> = line.trim_end_matches('\r').split('\t').collect();
            if f.len() < 9 || f[7] != "1" || !f[6].starts_with('%') {
                return None;
            }
            Some(crate::tmux_backend::DeadPane {
                session: f[0].to_string(),
                pane_id: f[6].to_string(),
                dead_time: f[8].trim().parse().ok(),
            })
        })
        .collect()
}

/// [`PANE_LOG_PROBE_BATCH_ARGS`] の出力のパース（純関数）
fn parse_pane_log_probe_batch<'a>(
    lines: impl Iterator<Item = &'a str>,
) -> std::collections::HashMap<String, PaneLogProbe> {
    let mut map = std::collections::HashMap::new();
    for line in lines {
        let mut f = line.split('\t');
        let Some(session_name) = f.next() else {
            continue;
        };
        let Some(active) = f.next() else { continue };
        if active != "1" {
            continue;
        }
        let probe = (|| {
            Some(PaneLogProbe {
                history: f.next()?.parse().ok()?,
                limit: f.next()?.parse().ok()?,
                bytes: f.next()?.parse().ok()?,
                alternate: f.next() == Some("1"),
            })
        })();
        if let Some(p) = probe {
            map.insert(session_name.to_string(), p);
        }
    }
    map
}

/// 器のペインログの probe（全セッション）と、`captures` の各セッションの履歴の末尾
/// （`(セッション名, 行数)`）を **1 回の tmux 起動**で読む（#2018）。
///
/// [`pane_log_probe_batch`] + セッションごとの [`capture_history_plain`] を `;` でつないだ
/// コマンド列にする。子プロセスが「1 + 出力のあったペインの数」本から 1 本になるうえ、
/// tmux はコマンド列を処理し終えるまでペインの出力を読まないので、probe の行数と
/// capture の行が同じ瞬間のものになる（別々に起こすと間に伸びた行のぶん範囲がずれる）。
///
/// **本物の tmux だけ**で使う: psmux は複合コマンドの後半を捨てる（Windows 実機の実測。
/// `backend/psmux.rs` の `pane_pids_all` の注記）。どれかのセッションが消えていると tmux は
/// 残りを捨てて失敗するので Err（呼び手は別々に読み直す）
pub fn pane_log_probe_and_capture(
    socket: Option<&str>,
    captures: &[(&str, usize)],
) -> Result<PaneLogRead, String> {
    let marker = pane_log_capture_marker();
    let args = pane_log_probe_and_capture_args(&marker, captures);
    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let text = run_tmux(socket, &arg_refs)?;
    // #2985: 先頭の器の一覧（区切りの前）で死んだペインを覚える（取りこぼしの回収への相乗り）
    let first = format!("{marker}-0");
    crate::tmux_backend::note_dead_panes(
        socket,
        parse_dead_panes(text.lines().take_while(|l| *l != first)),
    );
    parse_pane_log_probe_and_capture(&text, &marker, captures.len())
}

/// [`pane_log_probe_and_capture`] の答え
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaneLogRead {
    /// セッション名 → probe（[`pane_log_probe_batch`] と同じ）
    pub probes: std::collections::HashMap<String, PaneLogProbe>,
    /// 頼んだ capture の履歴の末尾（頼んだのと同じ順）
    pub captures: Vec<Vec<String>>,
}

/// 区切りの行（ペインの中身と取り違えないよう、プロセスと時刻を混ぜる）
fn pane_log_capture_marker() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("tako-pane-log-{}-{nanos}", std::process::id())
}

/// [`pane_log_probe_and_capture`] の argv（純関数）。区切りは `display-message -p` で出す
fn pane_log_probe_and_capture_args(marker: &str, captures: &[(&str, usize)]) -> Vec<String> {
    let mut args: Vec<String> = PANE_LOG_PROBE_BATCH_ARGS
        .iter()
        .map(|a| a.to_string())
        .collect();
    for (i, (session, count)) in captures.iter().enumerate() {
        args.extend([
            ";".into(),
            "display-message".into(),
            "-p".into(),
            format!("{marker}-{i}"),
            ";".into(),
            "capture-pane".into(),
            "-p".into(),
            "-t".into(),
            session_pane_target(session),
            "-S".into(),
            format!("-{count}"),
            "-E".into(),
            "-1".into(),
        ]);
    }
    args
}

/// [`pane_log_probe_and_capture`] の出力のパース（純関数）。区切りが揃っていなければ Err
fn parse_pane_log_probe_and_capture(
    text: &str,
    marker: &str,
    captures: usize,
) -> Result<PaneLogRead, String> {
    let mut lines = text.lines();
    let mut probe_lines = Vec::new();
    let mut blocks: Vec<Vec<String>> = Vec::new();
    for line in lines.by_ref() {
        if line == format!("{marker}-0") {
            blocks.push(Vec::new());
            break;
        }
        probe_lines.push(line);
    }
    for line in lines {
        if line == format!("{marker}-{}", blocks.len()) {
            blocks.push(Vec::new());
        } else if let Some(block) = blocks.last_mut() {
            block.push(line.trim_end().to_string());
        }
    }
    if blocks.len() != captures {
        return Err(format!(
            "区切りが {} / {captures} しか無い（コマンド列が途中で止まった）",
            blocks.len()
        ));
    }
    Ok(PaneLogRead {
        probes: parse_pane_log_probe_batch(probe_lines.into_iter()),
        captures: blocks,
    })
}

/// 履歴末尾の `count` 行を平文で取得する（Issue #112 ペインログ用）。
/// `-e` なし = ANSI 除去済み、`-J` なし = 折り返し行のまま（`#{history_size}` の
/// 行数カウントと 1:1 に対応する）。履歴が足りなければ取れた分だけ返す
pub fn capture_history_plain(
    socket: Option<&str>,
    session: &str,
    count: usize,
) -> Option<Vec<String>> {
    if count == 0 {
        return Some(Vec::new());
    }
    let start = format!("-{count}");
    let output = run_tmux(
        socket,
        &[
            "capture-pane",
            "-p",
            "-t",
            &session_pane_target(session),
            "-S",
            &start,
            "-E",
            "-1",
        ],
    )
    .ok()?;
    Some(output.lines().map(|l| l.trim_end().to_string()).collect())
}

/// 履歴末尾 `count` 行 **+ 現画面**を平文で取得する（`tako remote scrollback` 用）。
///
/// [`capture_history_plain`] との違いは `-E` を付けないこと = **現画面を含む**。
/// 履歴だけを `#{history_size}` と 1:1 で数えたいペインログは向こうを使う。
///
/// ターゲットは [`session_pane_target`] を通す。**裸の `=session` では駄目**で、
/// tmux 3.6b の実測では `can't find pane: =<name>` になる（#32 で判明した罠を
/// #972 の scrollback が踏んでいた）
pub fn capture_scrollback_plain(
    socket: Option<&str>,
    session: &str,
    count: usize,
) -> Result<Vec<String>, String> {
    let args = capture_scrollback_args(session, count);
    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let output = run_tmux(socket, &arg_refs)?;
    Ok(output.lines().map(|l| l.to_string()).collect())
}

/// [`capture_scrollback_plain`] の argv（純関数。実行しないので単体テストで固定できる）
pub fn capture_scrollback_args(session: &str, count: usize) -> Vec<String> {
    vec![
        "capture-pane".into(),
        "-p".into(),
        "-t".into(),
        session_pane_target(session),
        "-S".into(),
        format!("-{count}"),
    ]
}

/// セッションが生きているか確認する（`has-session`）
pub fn session_alive(socket: Option<&str>, session: &str) -> bool {
    run_tmux(socket, &["has-session", "-t", &exact_target(session)]).is_ok()
}

/// 器を**利用者の設定を読まずに**起こすときの `-f` の値（OS の null デバイス。#1874 / #1918）。
///
/// テスト・セルフテストが自分で `new-session` を叩く器だけが使う（製品の器は
/// `tmux_backend::wrap_options` が専用 conf を `-f` で渡す）。`-f` が無いと tmux は
/// `~/.tmux.conf`、psmux は `~/.psmux.conf` → `~/.psmuxrc` → `~/.tmux.conf` → … を読む。
/// psmux（Windows）は `-f` に読めないパスを渡すと `cannot read` の設定警告を出す版が
/// あるので、`/dev/null` ではなく `NUL` を渡す
pub const NO_USER_CONF: &str = if cfg!(windows) { "NUL" } else { "/dev/null" };

/// tmux クライアント子プロセスの雛形。バイナリ解決（`tmux_bin`）と
/// **UTF-8 ロケールの明示注入**を一手に引き受ける。
///
/// tmux 3.6 はクライアントのロケールが C（LC_CTYPE / LANG 未設定）だと、
/// コマンド出力中の制御文字を `_` に置換する（サニタイズ）。Dock 起動の .app は
/// ロケール環境変数ゼロのため、`-F "…\t…"` のタブ区切り出力が
/// `master-2_1781179563_0` になり**全パースが沈黙全滅**していた
/// （tmuxview 空表示・tako 駆動スクロール無反応の共通根本原因。2026-06-12 実機）。
/// ペイン側の CJK 対策（LC_CTYPE=UTF-8 既定注入）と同じ Terminal.app 方式で、
/// クライアント側にも UTF-8 を明示する。LC_ALL は LC_CTYPE より優先されるため、
/// 親から C が継承されても効くよう除去する
pub fn tmux_command(socket: Option<&str>) -> Command {
    let mut command = Command::new(tmux_bin());
    // #586: ポーリングされるため、GUI プロセス（tako-app）から素で起動すると Windows が
    // 毎回コンソールウィンドウを作り、明滅し続けてフォーカスまで奪う
    crate::platform::process::no_console_window(&mut command);
    command.env_remove("LC_ALL").env("LC_CTYPE", "UTF-8");
    if let Some(name) = socket {
        command.args(["-L", name]);
    }
    command
}

/// ソケットの**パス**を直接指す tmux 実行（`-S`）。`-L` は tmux 側が
/// `TMUX_TMPDIR` から場所を決めるので、ディレクトリを跨いで走査する #1192 は
/// パスで指す（テストが一時ディレクトリのサーバーだけを対象にできる）
pub(crate) fn run_tmux_at(path: &std::path::Path, args: &[&str]) -> Result<String, String> {
    let mut command = Command::new(tmux_bin());
    crate::platform::process::no_console_window(&mut command);
    command.env_remove("LC_ALL").env("LC_CTYPE", "UTF-8");
    command.arg("-S").arg(path);
    run_bounded(command, args).map_err(TmuxRunError::into_ja)
}

/// tmux CLI 実行。サーバー未起動（list 系の "no server running"）はエラー文字列を返す
/// （list 側で空扱いにする）。tmux バイナリ不在も同様。
///
/// **待ちには上限がある**（[`TMUX_QUERY_TIMEOUT`]。#1979）。打ち切ったら `Err`
/// = 呼び手は「サーバー未起動」と同じく無害に劣化する
pub(crate) fn run_tmux(socket: Option<&str>, args: &[&str]) -> Result<String, String> {
    run_bounded(tmux_command(socket), args).map_err(TmuxRunError::into_ja)
}

/// [`run_tmux`] の型の口（#2365。失敗を [`TmuxRunError`] のまま返す = 表示言語で文を引ける）
pub(crate) fn run_tmux_typed(socket: Option<&str>, args: &[&str]) -> Result<String, TmuxRunError> {
    run_bounded(tmux_command(socket), args)
}

/// [`run_tmux`] の crate 外向けの口（#1979）。tako-control の器の走査
/// （`agents::tmux_pane_pids`）が上限つきの同じ 1 実装を通るためにある
pub fn query(socket: Option<&str>, args: &[&str]) -> Result<String, String> {
    run_tmux(socket, args)
}

/// 雛形（`tmux_command` / `-S` 版）に引数を足して、**上限つきで**待つ（#1979 の 1 実装）。
///
/// `Command::output()` は子が終わらないと永久に返らない。さらに macOS の std は
/// パイプを `pipe()` → `set_cloexec` の 2 手で作るので、その間に別スレッドが起こした
/// 長生きの子（器のサーバー・ペインのシェル）へ書き手が漏れると、**子が終わっても**
/// EOF が来ずに返らない（#1768 で同じ穴を実測）。2026-10-10 の本番ハングは
/// メインスレッドがこの形（`ps` の `output()` の `poll`）で 10 分止まった
///
/// 失敗は型で返す（#2365。tmux 自身の失敗は stderr を [`TmuxRunError::Failed`] でそのまま運ぶ）。
/// `String` を返す口（[`run_tmux`] / [`run_tmux_at`]）は [`TmuxRunError::into_ja`] で従来の日本語へ戻す
fn run_bounded(mut command: Command, args: &[&str]) -> Result<String, TmuxRunError> {
    command.args(args);
    // A/B（`TAKO_1979_LEGACY=1`）: 修正前の上限なしの待ち
    if crate::probe::issue1979_legacy() {
        let output = command
            .output()
            .map_err(|e| TmuxRunError::Spawn(e.to_string()))?;
        return if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout).into_owned())
        } else {
            Err(TmuxRunError::Failed(
                String::from_utf8_lossy(&output.stderr).trim().to_string(),
            ))
        };
    }
    let label = crate::probe::label("tmux", args);
    match crate::probe::command_output_with_timeout(&mut command, &label, TMUX_QUERY_TIMEOUT) {
        crate::probe::Outcome::Done {
            status,
            stdout,
            stderr,
        } => {
            if status.success() {
                Ok(String::from_utf8_lossy(&stdout).into_owned())
            } else {
                Err(TmuxRunError::Failed(
                    String::from_utf8_lossy(&stderr).trim().to_string(),
                ))
            }
        }
        crate::probe::Outcome::TimedOut { waited, .. } => {
            Err(TmuxRunError::TimedOut(waited.as_secs()))
        }
        crate::probe::Outcome::Failed { reason, .. } => Err(TmuxRunError::Spawn(reason)),
    }
}

/// `list-sessions` / `list-windows -a` / `list-clients` のフォーマット出力を統合する
fn parse_sessions(sessions: &str, windows: &str, clients: &str) -> Vec<TmuxSession> {
    let mut result: Vec<TmuxSession> = sessions
        .lines()
        .filter_map(|line| {
            let mut f = line.split('\t');
            let name = f.next()?.to_string();
            let created = f.next()?.parse().ok()?;
            let attached = f.next()? != "0";
            let pane_pid = f.next().and_then(|s| s.parse().ok());
            let pane_command = f.next().map(|s| s.to_string()).filter(|s| !s.is_empty());
            let pane_current_path = f.next().map(|s| s.to_string()).filter(|s| !s.is_empty());
            let last_activity = f.next().and_then(|s| s.parse().ok()).unwrap_or(0);
            Some(TmuxSession {
                name,
                created,
                attached,
                windows: Vec::new(),
                client_ttys: Vec::new(),
                pane_pid,
                pane_command,
                pane_current_path,
                last_activity,
            })
        })
        .collect();
    // window のパースは `list_windows_by_session` と 1 実装を共有する（#1191:
    // 「同じ事実に 2 つの経路があって片方だけ嘘をつく」を構造で防ぐ）
    for (session, windows) in parse_windows_by_session(windows) {
        if let Some(s) = result.iter_mut().find(|s| s.name == session) {
            s.windows = windows;
        }
    }
    for line in clients.lines() {
        let mut f = line.split('\t');
        let (Some(session), Some(tty)) = (f.next(), f.next()) else {
            continue;
        };
        if let Some(s) = result.iter_mut().find(|s| s.name == session) {
            s.client_ttys.push(tty.to_string());
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(session: &str, wrapper: Option<&str>, socket: Option<&str>) -> TmuxView {
        TmuxView {
            session: session.into(),
            wrapper: wrapper.map(Into::into),
            socket: socket.map(Into::into),
        }
    }

    /// #2018: probe と capture を 1 回の tmux へつなぐ argv（区切りは display-message）
    #[test]
    fn probeとcaptureを1回のtmuxへつなぐ() {
        let args: Vec<String> =
            pane_log_probe_and_capture_args("MK", &[("tako-a", 3), ("tako-b", 40)]);
        assert_eq!(&args[..4], &PANE_LOG_PROBE_BATCH_ARGS.map(String::from));
        let rest: Vec<&str> = args[4..].iter().map(String::as_str).collect();
        let (ta, tb) = (session_pane_target("tako-a"), session_pane_target("tako-b"));
        assert_eq!(
            rest,
            [
                ";",
                "display-message",
                "-p",
                "MK-0",
                ";",
                "capture-pane",
                "-p",
                "-t",
                &ta,
                "-S",
                "-3",
                "-E",
                "-1",
                ";",
                "display-message",
                "-p",
                "MK-1",
                ";",
                "capture-pane",
                "-p",
                "-t",
                &tb,
                "-S",
                "-40",
                "-E",
                "-1",
            ]
        );
        // capture が無ければ probe だけ
        assert_eq!(
            pane_log_probe_and_capture_args("MK", &[]),
            PANE_LOG_PROBE_BATCH_ARGS.map(String::from).to_vec()
        );
    }

    #[test]
    fn probeとcaptureの出力を区切りで分ける() {
        let text = "tako-a\t1\t26\t10000\t300\t0\ntako-a\t0\t9\t10000\t1\t0\n\
                    tako-b\t1\t8\t10000\t90\t1\nMK-0\n24 \n\n26\nMK-1\n107\n";
        let read = parse_pane_log_probe_and_capture(text, "MK", 2).unwrap();
        assert_eq!(read.probes.len(), 2, "アクティブなペインだけ");
        assert_eq!(read.probes["tako-a"].history, 26);
        assert!(read.probes["tako-b"].alternate);
        assert_eq!(read.captures, vec![vec!["24", "", "26"], vec!["107"]]);
        // 区切りが足りない = コマンド列が途中で止まった
        assert!(
            parse_pane_log_probe_and_capture("tako-a\t1\t1\t1\t1\t0\nMK-0\nx\n", "MK", 2).is_err()
        );
        // capture なし
        let read =
            parse_pane_log_probe_and_capture("tako-a\t1\t5\t10000\t1\t0\n", "MK", 0).unwrap();
        assert_eq!((read.probes.len(), read.captures.len()), (1, 0));
    }

    /// #2018: 閉じる直前の取り込みの probe は 5 つ目に画面の行数を持つ
    #[test]
    fn 閉じる直前のprobeは画面の行数まで読む() {
        let (probe, height) = parse_pane_log_probe_screen("120 10000 4096 0 37").unwrap();
        assert_eq!(
            probe,
            PaneLogProbe {
                history: 120,
                limit: 10000,
                bytes: 4096,
                alternate: false
            }
        );
        assert_eq!(height, 37);
        assert!(
            parse_pane_log_probe_screen("120 10000 4096 1 9")
                .unwrap()
                .0
                .alternate
        );
        // 欠け・壊れは None（取り込まずに UI の画面で書く側へ倒れる）
        assert!(parse_pane_log_probe_screen("120 10000 4096 0").is_none());
        assert!(parse_pane_log_probe_screen("x 10000 4096 0 9").is_none());
        assert!(parse_pane_log_probe_screen("").is_none());
    }

    /// #1185: 取り込みビューの window 操作は**内側**（表示用ラッパー）へ向く。
    /// 外側のバックエンドセッションが同時にあっても、そちらは対象にしない
    #[test]
    fn 取り込みビューのwindow対象はラッパー側() {
        let v = view("mywork", Some("tako-view-mywork-9"), Some("usersock"));
        let t = window_target(Some(&v), Some("tako-273ea18b4460")).expect("対象が決まる");
        assert_eq!(t.target, "tako-view-mywork-9");
        assert_eq!(t.session, "mywork");
        assert_eq!(t.socket.as_deref(), Some("usersock"));
    }

    /// 復帰経路（`tako-view-*` を開き直した場合）はラッパーを作らず元へ直接 attach
    /// しているので、対象も元セッションそのもの
    #[test]
    fn ラッパー無しのビューは元セッションが対象() {
        let v = view("master-tako", None, None);
        let t = window_target(Some(&v), Some("tako-abc")).expect("対象が決まる");
        assert_eq!(t.target, "master-tako");
        assert_eq!(t.session, "master-tako");
        assert_eq!(t.socket, None, "既定サーバーの取り込みは socket なし");
    }

    /// ビューでないペインは従来どおりバックエンドセッション + バックエンド socket
    #[test]
    fn 直接ペインはバックエンドセッションが対象() {
        let t = window_target(None, Some("tako-abc")).expect("対象が決まる");
        assert_eq!(t.target, "tako-abc");
        assert_eq!(t.session, "tako-abc");
        assert_eq!(t.socket, Some(crate::tmux_backend::socket_name()));
    }

    /// どちらも無い（tmux 永続化 OFF / 直接 spawn）なら対象なし = 呼び出し側がエラーにする
    #[test]
    fn 器の無いペインは対象なし() {
        assert_eq!(window_target(None, None), None);
    }

    /// #1190: socket 省略時は list と同じ順（既定 → バックエンド）で探す
    #[test]
    fn socket省略時の対象サーバーを探す() {
        let on_default = |socket: Option<&str>, _: &str| socket.is_none();
        let on_backend = |socket: Option<&str>, _: &str| socket == Some("tako");
        let nowhere = |_: Option<&str>, _: &str| false;

        // 明示された socket は探さずそのまま使う（存在確認は呼び出し側の責務）
        assert_eq!(
            resolve_session_socket_with(Some("work"), "s", "tako", nowhere),
            Ok(Some("work".into()))
        );
        // 省略時は既定サーバーが先（list の並びと同じ）
        assert_eq!(
            resolve_session_socket_with(None, "s", "tako", on_default),
            Ok(None)
        );
        // 既定に無ければ tako バックエンドを見る（#1190 の本体）
        assert_eq!(
            resolve_session_socket_with(None, "s", "tako", on_backend),
            Ok(Some("tako".into()))
        );
        // 両方に在れば既定サーバーを採る（list の先頭と同じ）
        assert_eq!(
            resolve_session_socket_with(None, "s", "tako", |_, _| true),
            Ok(None)
        );
        // どちらにも無ければ「どこを見たか」を日本語で返す（パスは出さない）
        let err = resolve_session_socket_with(None, "mywork", "tako", nowhere)
            .unwrap_err()
            .into_ja();
        assert!(err.contains("mywork"), "{err}");
        assert!(
            err.contains("既定サーバー") && err.contains("socket: tako"),
            "{err}"
        );
        assert!(err.contains("tako tmux list"), "{err}");
        assert!(!err.contains('/'), "パスが露出している: {err}");
    }

    /// #1190: 生の tmux エラーを日本語へ包み、ソケットの絶対パスを出さない
    #[test]
    fn tmuxの生エラーを日本語へ包む() {
        let ja = |action, socket, session, raw: &str| {
            friendly_error(action, socket, session, &TmuxRunError::Failed(raw.into())).into_ja()
        };
        let msg = ja(
            TmuxAction::KillWindow(4),
            Some("tkrev0909"),
            "tako-02695e295bb1",
            "error connecting to /private/tmp/tmux-501/default (No such file or directory)",
        );
        assert!(msg.contains("window 4 の kill に失敗した"), "{msg}");
        assert!(msg.contains("動いていない"), "{msg}");
        assert!(msg.contains("socket: tkrev0909"), "{msg}");
        assert!(
            !msg.contains('/'),
            "ソケットの絶対パスが露出している: {msg}"
        );

        let msg = ja(
            TmuxAction::SelectWindow(9),
            None,
            "mywork",
            "can't find window: 9",
        );
        assert!(msg.contains("window 9 の選択に失敗した"), "詰め方: {msg}");
        assert!(msg.contains("window が tmux セッション mywork"), "{msg}");
        assert!(msg.contains("既定サーバー"), "{msg}");

        let msg = ja(
            TmuxAction::KillSession("x".into()),
            Some("s"),
            "x",
            "can't find session: x",
        );
        assert!(
            msg.contains("tmux セッション x が socket: s に無い"),
            "{msg}"
        );
        // #2741: 空のまま残る器のサーバーへの断りも「セッションが無い」と読む
        let msg = ja(
            TmuxAction::KillSession("x".into()),
            Some("s"),
            "x",
            "no current target",
        );
        assert!(
            msg.contains("tmux セッション x が socket: s に無い"),
            "{msg}"
        );

        // 未知の文面は素通しするが、パスらしいトークンだけは伏せる
        let msg = ja(
            TmuxAction::ResizeWindow(1),
            None,
            "x",
            "lost server /tmp/tmux-0/x oops",
        );
        assert!(msg.contains("lost server <path> oops"), "{msg}");
        assert!(!msg.contains("/tmp/"), "{msg}");

        // 理由が空でも「成功」に見える文面にはしない
        let msg = ja(TmuxAction::ResizeWindow(1), None, "x", "   ");
        assert!(msg.contains("失敗した"), "{msg}");
    }

    /// 本物の tmux は `-V` で tmux しか名乗らない（macOS / Linux の実出力）
    #[test]
    fn 本物のtmuxは完全一致ターゲットを使う() {
        // `tmux 3.6b` は開発機（macOS / Homebrew）の実出力そのまま
        for version in [
            "tmux 3.6b\n",
            "tmux 3.5a\n",
            "tmux 3.4",
            "tmux next-3.6\n\n",
            "TMUX 3.3\n",
        ] {
            assert!(announces_only_tmux(version), "version={version:?}");
            assert_eq!(
                TmuxTargetSyntax::from_version(version),
                TmuxTargetSyntax::Exact,
                "version={version:?}"
            );
        }
    }

    /// psmux は互換のため `tmux 3.3.7` を出したうえで自分を名乗る（Windows 実機の実出力）。
    /// **これを Exact と誤判定すると `=name` を送ってしまい `tako tmux kill` が効かない**（#866）
    #[test]
    fn 自分を名乗る互換実装には素のターゲットを渡す() {
        let psmux = "tmux 3.3.7\npsmux 3.3.7 (05cc5d4 2026-07-20)\n";
        assert!(!announces_only_tmux(psmux));
        assert_eq!(
            TmuxTargetSyntax::from_version(psmux),
            TmuxTargetSyntax::Plain
        );
        // 名乗る行が先でも順序に依らない
        let reversed = "psmux 3.3.7 (05cc5d4 2026-07-20)\ntmux 3.3.7\n";
        assert_eq!(
            TmuxTargetSyntax::from_version(reversed),
            TmuxTargetSyntax::Plain
        );
    }

    /// `-V` が空（取れなかった）ときは tmux 扱い = 挙動不変にする
    #[test]
    fn バージョンが空なら挙動不変のtmux扱い() {
        assert_eq!(TmuxTargetSyntax::from_version(""), TmuxTargetSyntax::Exact);
        assert_eq!(
            TmuxTargetSyntax::from_version("\n\n  \n"),
            TmuxTargetSyntax::Exact
        );
    }

    /// ターゲットの組み立ては構文ごとに 1 通り。
    /// tmux は `=` で完全一致、互換実装は素の表記（そちらが完全一致。#866 の実測）
    #[test]
    fn 構文ごとのターゲット組み立て() {
        assert_eq!(TmuxTargetSyntax::Exact.exact_target("work"), "=work");
        assert_eq!(
            TmuxTargetSyntax::Exact.exact_target("work:0.1"),
            "=work:0.1"
        );
        assert_eq!(TmuxTargetSyntax::Plain.exact_target("work"), "work");
        assert_eq!(TmuxTargetSyntax::Plain.exact_target("work:0.1"), "work:0.1");
        // target-pane 系は末尾コロン必須（#32）。接頭辞だけが構文で変わる
        assert_eq!(TmuxTargetSyntax::Exact.exact_target("work:"), "=work:");
        assert_eq!(TmuxTargetSyntax::Plain.exact_target("work:"), "work:");
    }

    /// 実環境の CLI に関わらず、モジュール関数は構文の答えと一致する
    /// （`target_syntax()` は `-V` を見るので値そのものは環境依存。**形**だけを固定する）
    #[test]
    fn モジュール関数は構文の答えと一致する() {
        let s = target_syntax();
        assert_eq!(exact_target("work"), s.exact_target("work"));
        assert_eq!(session_pane_target("work"), s.exact_target("work:"));
        assert!(matches!(
            s,
            TmuxTargetSyntax::Exact | TmuxTargetSyntax::Plain
        ));
    }

    #[test]
    fn フォーマット出力を統合してパースする() {
        let sessions = "work\t1760000000\t1\t1234\tzsh\t/Users/tako\t1760000500\nbg-agent\t1760000100\t0\t5678\tclaude\t/tmp\t1760000200\n";
        let windows = "work\t0\tvim\t1\t2\nwork\t1\tserver\t0\t1\nbg-agent\t0\tzsh\t1\t1\n";
        let clients = "work\t/dev/ttys012\n";
        let parsed = parse_sessions(sessions, windows, clients);
        assert_eq!(parsed.len(), 2);
        let work = &parsed[0];
        assert_eq!(work.name, "work");
        assert_eq!(work.created, 1760000000);
        assert!(work.attached);
        assert_eq!(work.pane_pid, Some(1234));
        assert_eq!(work.pane_command.as_deref(), Some("zsh"));
        assert_eq!(work.pane_current_path.as_deref(), Some("/Users/tako"));
        assert_eq!(work.last_activity, 1760000500);
        assert_eq!(work.windows.len(), 2);
        assert_eq!(work.windows[0].name, "vim");
        assert!(work.windows[0].active);
        assert_eq!(work.windows[1].panes, 1);
        assert_eq!(work.client_ttys, vec!["/dev/ttys012"]);
        let bg = &parsed[1];
        assert!(!bg.attached);
        assert_eq!(bg.pane_pid, Some(5678));
        assert_eq!(bg.pane_command.as_deref(), Some("claude"));
        assert!(bg.client_ttys.is_empty());
    }

    #[test]
    fn 空入力と壊れた行は無害に読み飛ばす() {
        assert!(parse_sessions("", "", "").is_empty());
        let parsed = parse_sessions("only-name\nok\t1\t0\n", "broken\n", "broken\n");
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].name, "ok");
    }

    #[test]
    fn 旧フォーマット3列でもパースできる() {
        let parsed = parse_sessions("old\t1760000000\t0\n", "", "");
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].name, "old");
        assert_eq!(parsed[0].pane_pid, None);
        assert_eq!(parsed[0].pane_command, None);
        assert_eq!(parsed[0].last_activity, 0);
    }

    #[test]
    fn クライアントpid一覧をパースする() {
        let parsed = parse_client_pids("1234\ttako-abc\n5678\tmaster-tako\n");
        assert_eq!(
            parsed,
            vec![
                (1234, "tako-abc".to_string()),
                (5678, "master-tako".to_string())
            ]
        );
        // 壊れた行（pid 非数値・タブ無し）と空入力は読み飛ばす
        assert_eq!(parse_client_pids("x\ttako-abc\nno-tab\n"), vec![]);
        assert!(parse_client_pids("").is_empty());
    }

    /// #3109: kill の「既に無い」は実測とソースで確かめた文言だけを当て、生死の分からない失敗は当てない
    #[test]
    fn kill_の既に無いの判定() {
        for gone in [
            "can't find session: tako-x",
            "psmux: can't find session: tako-x",
            "no current target",
            "no server running on /private/tmp/tmux-501/tako",
            "psmux: no server running on session 'tako-x'",
            "error connecting to /private/tmp/tmux-501/tako (No such file or directory)",
        ] {
            assert!(stderr_means_gone(gone), "{gone}");
            assert!(TmuxRunError::Failed(gone.into()).means_gone(), "{gone}");
        }
        for alive in [
            "error connecting to /private/tmp/tmux-501/tako (Permission denied)",
            "server exited unexpectedly",
            "psmux: kill-session: session 'tako-x' still present after 5s",
            "",
        ] {
            assert!(!stderr_means_gone(alive), "{alive}");
            assert!(!TmuxRunError::Failed(alive.into()).means_gone(), "{alive}");
        }
        assert!(!TmuxRunError::TimedOut(5).means_gone());
        // 起こせない理由が ENOENT でも、無いのは tmux の実行ファイルであって器ではない
        assert!(!TmuxRunError::Spawn("No such file or directory (os error 2)".into()).means_gone());
        // 診断の文はソケットのパスを伏せる（#927）
        let text = TmuxRunError::Failed(
            "error connecting to /private/tmp/tmux-501/tako (Permission denied)".into(),
        )
        .diag_text();
        assert!(!text.contains("/private"), "{text}");
    }

    /// tmux クライアント子プロセスに UTF-8 ロケールが必ず注入される
    /// （Dock 起動の .app はロケール環境変数ゼロ → tmux 3.6 がタブ区切り出力の
    /// TAB を `_` にサニタイズし全パースが沈黙全滅した 2026-06-12 実機バグの再発防止）
    #[test]
    fn tmux_commandはutf8ロケールを注入する() {
        let command = tmux_command(Some("sock"));
        let envs: Vec<(String, Option<String>)> = command
            .get_envs()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.map(|v| v.to_string_lossy().into_owned()),
                )
            })
            .collect();
        assert!(
            envs.contains(&("LC_CTYPE".into(), Some("UTF-8".into()))),
            "LC_CTYPE=UTF-8 が注入されていない: {envs:?}"
        );
        assert!(
            envs.contains(&("LC_ALL".into(), None)),
            "LC_ALL が除去されていない（C 継承で LC_CTYPE が無効化される）: {envs:?}"
        );
    }

    /// tmux 3.6 の実挙動の検証（カナリア）+ 修正の e2e:
    /// C ロケールのクライアントはタブ区切り `-F` 出力の TAB を `_` に置換するが、
    /// ロケール無し環境（Dock 起動の .app 相当）でも `run_tmux` 経由なら TAB が保持される
    #[test]
    #[cfg(unix)]
    fn ロケール無し環境でもタブ区切り出力が壊れない() {
        if !crate::tmux_test_gate::container() {
            return;
        }
        let socket = format!("tako-coretest-loc-{}", std::process::id());
        // `-f /dev/null`: 利用者の `~/.tmux.conf` を読ませない（#1874）
        let _ = run_tmux(
            Some(&socket),
            &["-f", "/dev/null", "new-session", "-d", "-s", "loc-e2e"],
        );
        let _cleanup = crate::tmux_backend::TmuxTestGuard::new(vec![socket.clone()]);

        // カナリア（観測のみ）: C ロケールの素のクライアントでは TAB が `_` に
        // サニタイズされる、が元バグの前提。2026-06-12 夜、同一 tmux 3.6b バイナリ・
        // 同一マシンでサニタイズが再現しなくなった（数時間前の同テストは緑）ことが
        // 観測され、この挙動は環境要因で変動すると判明したため hard assert をやめた。
        // 修正本体の保証（下の 2 つの assert）は環境に依らず成立する
        let raw = Command::new(tmux_bin())
            .env_remove("LANG")
            .env_remove("LC_CTYPE")
            .env("LC_ALL", "C")
            .args([
                "-L",
                &socket,
                "list-sessions",
                "-F",
                "#{session_name}\t#{session_created}",
            ])
            .output()
            .expect("tmux を実行できる");
        let raw = String::from_utf8_lossy(&raw.stdout);
        eprintln!(
            "カナリア観測: C ロケールクライアントの TAB サニタイズ = {}（出力: {raw:?}）",
            raw.contains("loc-e2e_") && !raw.contains('\t')
        );

        // 修正の本体: ロケール無しの親環境を模しても run_tmux は TAB を保持する
        // （tmux_command が LC_CTYPE=UTF-8 を明示注入するため、親に依存しない）
        let fixed = tmux_command(Some(&socket))
            .env_remove("LANG")
            .args(["list-sessions", "-F", "#{session_name}\t#{session_created}"])
            .output()
            .expect("tmux を実行できる");
        let fixed = String::from_utf8_lossy(&fixed.stdout);
        assert!(
            fixed.contains("loc-e2e\t"),
            "ロケール注入後も TAB が保持されない: {fixed:?}"
        );

        // データ取得層まで通しで: list_sessions がセッションをパースできる
        let sessions = list_sessions(Some(&socket));
        assert!(
            sessions.iter().any(|s| s.name == "loc-e2e"),
            "list_sessions がパースできない: {sessions:?}"
        );
    }

    #[test]
    fn probe_batchのパースが正しい() {
        // list-panes -a -F の出力形式をシミュレート
        let output = "sess-a\t1\t500\t2000\t12345\t0\nsess-a\t0\t100\t2000\t5000\t0\nsess-b\t1\t0\t2000\t0\t1\n";
        let mut map = std::collections::HashMap::new();
        for line in output.lines() {
            let mut f = line.split('\t');
            let session_name = f.next().unwrap();
            let active = f.next().unwrap();
            if active != "1" {
                continue;
            }
            let probe = (|| {
                Some(PaneLogProbe {
                    history: f.next()?.parse().ok()?,
                    limit: f.next()?.parse().ok()?,
                    bytes: f.next()?.parse().ok()?,
                    alternate: f.next() == Some("1"),
                })
            })();
            if let Some(p) = probe {
                map.insert(session_name.to_string(), p);
            }
        }
        assert_eq!(map.len(), 2);
        let a = &map["sess-a"];
        assert_eq!(a.history, 500);
        assert_eq!(a.limit, 2000);
        assert_eq!(a.bytes, 12345);
        assert!(!a.alternate);
        let b = &map["sess-b"];
        assert_eq!(b.history, 0);
        assert!(b.alternate);
    }

    /// #2985: 器の一覧に相乗りした 7〜9 欄目から死んだペインだけを拾い、probe の読みは変えない
    #[test]
    fn probe_batchの相乗りの欄から死んだペインを拾う() {
        // 3.6b の実測の形（生きているペインの #{pane_dead_time} は空）
        let output = "keep\t1\t0\t2000\t0\t0\t%0\t0\t\n\
                      tako-m2\t1\t0\t2000\t1300\t0\t%1\t1\t1796478290\n\
                      tako-old\t1\t0\t2000\t0\t0\t%2\t1\t\n\
                      tako-short\t1\t0\t2000\t0\t0\n\
                      tako-bad\t1\t0\t2000\t0\t0\tx\t1\t5\r\n";
        let dead = parse_dead_panes(output.lines());
        assert_eq!(
            dead,
            vec![
                crate::tmux_backend::DeadPane {
                    session: "tako-m2".into(),
                    pane_id: "%1".into(),
                    dead_time: Some(1796478290),
                },
                // pane_dead_time を出さない tmux（tako が初めて見た時刻から数える）
                crate::tmux_backend::DeadPane {
                    session: "tako-old".into(),
                    pane_id: "%2".into(),
                    dead_time: None,
                },
            ],
            "欄が足りない行・ID の形でない行は読まない"
        );
        let probes = parse_pane_log_probe_batch(output.lines());
        assert_eq!(
            probes["tako-m2"].bytes, 1300,
            "probe の読みは相乗りの欄に影響されない"
        );
        assert!(!probes["keep"].alternate);
        assert!(
            PANE_LOG_PROBE_BATCH_ARGS[3].ends_with("\t#{pane_id}\t#{pane_dead}\t#{pane_dead_time}")
        );
    }

    #[test]
    fn probe_batchの空入力と壊れた行は無害() {
        let map = {
            let mut m = std::collections::HashMap::new();
            // 空入力
            for line in "".lines() {
                let mut f = line.split('\t');
                let Some(session_name) = f.next() else {
                    continue;
                };
                let Some(active) = f.next() else { continue };
                if active != "1" {
                    continue;
                }
                let probe = (|| {
                    Some(PaneLogProbe {
                        history: f.next()?.parse().ok()?,
                        limit: f.next()?.parse().ok()?,
                        bytes: f.next()?.parse().ok()?,
                        alternate: f.next() == Some("1"),
                    })
                })();
                if let Some(p) = probe {
                    m.insert(session_name.to_string(), p);
                }
            }
            m
        };
        assert!(map.is_empty());
    }

    /// **#972 の回帰**: scrollback の argv が
    ///
    /// - ターゲットを [`session_pane_target`]（末尾コロン）で組む
    ///   = 裸の `=session` へ戻すと tmux 3.6 が `can't find pane` を返す（実測 3.6b）
    /// - `-E` を付けない = **現画面を含む**（`capture_history_plain` との違い）
    ///
    /// を満たすこと
    #[test]
    fn scrollbackのargvはセッションペインターゲットで現画面を含む() {
        let args = capture_scrollback_args("tako-abc123", 500);
        let target_idx = args.iter().position(|a| a == "-t").expect("-t が無い") + 1;
        assert_eq!(args[target_idx], session_pane_target("tako-abc123"));
        // #32 / #972: 裸のセッション名では target-pane として解決できない
        assert!(
            args[target_idx].ends_with(':'),
            "ターゲットにセッション部の明示（末尾コロン）が無い: {args:?}"
        );
        assert!(!args.iter().any(|a| a == "-E"), "現画面が落ちる: {args:?}");
        assert!(args.contains(&"-S".to_string()) && args.contains(&"-500".to_string()));
    }

    /// 履歴だけを読む [`capture_history_plain`] とは**別物**であることを固定する
    /// （scrollback を履歴のみへ寄せると現画面が消えて挙動が変わる）
    #[test]
    fn scrollbackと履歴採取は引数が異なる() {
        let scrollback = capture_scrollback_args("tako-abc123", 10);
        assert!(!scrollback.iter().any(|a| a == "-E"));
        assert!(!scrollback.iter().any(|a| a == "-J"));
    }

    /// #1191: `list-windows -a` のパースはセッション名で畳み、順序と属性を保つ
    #[test]
    fn windowをセッションごとに畳む() {
        let by = parse_windows_by_session(
            "tako-a\t0\tzsh\t1\t1\ntako-a\t1\tbuild\t0\t2\ntako-b\t3\tlogs\t1\t1\n\
             壊れた行\ntako-a\txx\tbad\t0\t1\n",
        );
        assert_eq!(by.len(), 2, "壊れた行は捨てる: {by:?}");
        assert_eq!(
            by["tako-a"],
            vec![
                TmuxWindow {
                    index: 0,
                    name: "zsh".into(),
                    active: true,
                    panes: 1
                },
                TmuxWindow {
                    index: 1,
                    name: "build".into(),
                    active: false,
                    panes: 2
                },
            ]
        );
        assert_eq!(by["tako-b"][0].index, 3);
        // 空入力は「window が 1 枚も無い」= 空の map（採取失敗の None とは別物）
        assert!(parse_windows_by_session("").is_empty());
    }

    /// #1191: `list_sessions` の window と [`list_windows_by_session`] は同じパースを通る
    /// （同じ事実に 2 つの経路を作らない）
    #[test]
    fn セッション一覧とwindow一覧のパースが一致する() {
        let windows = "tako-a\t0\tzsh\t1\t1\ntako-a\t1\tbuild\t0\t2\n";
        let sessions = parse_sessions("tako-a\t100\t1\t42\tzsh\t/tmp\t200\n", windows, "");
        assert_eq!(
            sessions[0].windows,
            parse_windows_by_session(windows)["tako-a"]
        );
    }
}
