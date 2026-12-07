//! setup 系（claude への MCP 登録・`tako setup` の非対話実行と answers の読み込みと検証・setup の設定 config.yaml・
//! 共通ルール同期・依存の導入・エージェント CLI の導入の系統名とホーム）の断り（#2365）。
//!
//! dispatch の `tako_setup_mcp` / `tako_setup` / `tako_setup_changes` / `tako_agents_sync_rules` /
//! `tako_setup_deps` / `tako_setup_bootstrap` は、以前は dispatch 自身の日本語の固定文と、中身の口
//! （`setup` / `agents_sync` / `setup_deps` / `setup_bootstrap`）の `Err(String)`（日本語の固定文）を
//! `Operation` / `InvalidParams` の中身としてそのまま載せていたので、英語表示でも理由だけ日本語で返った。
//! 日英の対は [`SetupRefusal::text_in`] の (バリアント, 言語) の網羅 match の 1 か所に置く
//! （形は [`crate::OsRefusal`] と同じ）。日本語は #2365 より前の固定文とバイト一致
//! （`tests/issue1762_dispatch_error_lang.rs` が突き合わせる）。
//!
//! # 口は 2 つ
//!
//! 従来の口（`setup::SetupAnswers::validate` / `setup::load_config` / `agents_sync::run_sync` /
//! `setup_deps::install` / `setup_bootstrap::parse_agent` ほか）は `String` を返し、文は**日本語のまま**
//! （CLI の `tako setup` は枠が日本語の手元の処理 = FR-2.42.21 の「setup は日本語」）。断りを表示言語で
//! 返す dispatch だけが型の口（`*_typed`）を通す。CLI の `tako setup-mcp` は dispatch の
//! `setup_mcp_agents` を手元で呼ぶので、呼ぶ前に表示言語を決める（`init_local_lang`）。
//! 例外は `--answers` の読み取りの段（`setup::SetupAnswers::from_bytes`）の符号化と空の断りで、
//! 何の形と見たかと直し方を表示言語で言う（#2789。Windows の手順書の利用者へ向けた文）。
//!
//! codex / agy への MCP 登録の断りは [`crate::agent_mcp::AgentMcpError`]（同じ網羅 match の形）が持つ。
//! エージェント名の検証は orchestrator の [`crate::orchestrator::ConfigError`] を使う。
//!
//! エージェント CLI の導入の実行（`tako_setup_bootstrap` の install = インストーラの取得と実行）と PATH 通し
//! （path / undo-path）の断りもここに置く。中身の tako-core の断り（profile の PATH ブロック
//! [`PathBlockError`]・tako CLI の symlink [`LinkError`]・Windows のユーザー PATH [`UserPathError`]）は
//! それぞれの型の `text_in` を包む（Windows だけが組む文も `cfg` の外の表 = macOS の番犬で日英を見る）

use tako_core::claude_mod_ui::UiError;
use tako_core::i18n::Lang;
use tako_core::load_issue::{JsonReason, YamlReason};
use tako_core::platform::user_path::UserPathError;
use tako_core::shell_profile::PathBlockError;
use tako_core::tako_cli_path::LinkError;
use tako_core::text::TextDecodeError;

use crate::orchestrator::ConfigError;
use crate::setup::AnswersSource;
use crate::DispatchError;

/// setup 系の断り。`error` / `detail` / `stderr` / `output` / `log` は OS・外部コマンド・serde のエラー文と
/// 子の出力（言語に依らずそのまま載せる）。パス・名前・値は表記のまま埋める
#[derive(Debug, Clone, PartialEq)]
pub enum SetupRefusal {
    // ---- claude への MCP 登録（`dispatch::setup_mcp`） ----
    /// `claude mcp add` を起動できない
    ClaudeMcpAddSpawn(String),
    /// `claude mcp add` が非ゼロ終了（`status` は終了状態の表示 = `exit status: 1`）
    ClaudeMcpAddFailed { status: String, stderr: String },
    /// `claude mcp remove` / `claude mcp add` が上限の時間内に返らなかったので打ち切った（#2967）。
    /// 登録できたかは確かめられていない。`step` は `remove` / `add`（tako の実体のパスは載せない = #927）
    ClaudeMcpTimedOut { step: String, waited_secs: u64 },
    /// MCP の設定ファイル（`~/.claude.json` / `.mcp.json`）を読めない
    McpConfigRead { path: String, error: String },
    /// MCP の設定ファイルを JSON として解釈できない（書き換えを中止した）
    McpConfigNotJson { path: String, reason: JsonReason },
    /// MCP の設定ファイルの `mcpServers` がオブジェクトでない
    McpServersNotObject,
    /// MCP の設定ファイルの置き場を作れない
    McpConfigDirCreate { path: String, error: String },
    /// MCP の設定を JSON にできない
    McpConfigSerialize(String),
    /// MCP の設定ファイルへ書けない
    McpConfigWrite { path: String, error: String },
    /// MCP の設定ファイル（claude の `.claude.json` / `.mcp.json` / 旧 `~/.claude/settings.json`）を置き換える
    /// 直前に読み直すたびに claude 本体が書き換えていたので、本体の書き込みを消さないよう書かずに諦めた
    /// （#3061。共通の書き手の `Contended`）
    McpConfigContended { path: String, attempts: u32 },

    // ---- `tako setup` の非対話実行（MCP の `tako_setup`） ----
    /// answers が JSON の形として読めない（`error` は serde の文）
    AnswersMalformed(String),
    /// answers を JSON にできない
    AnswersEncode(String),
    /// 子の `tako setup` を起動できない
    SetupSpawn(String),
    /// 子の `tako setup` の標準入力を開けない
    SetupStdinUnavailable,
    /// 子の `tako setup` へ answers を送れない
    AnswersSend(String),
    /// 子の `tako setup` の完了待ちに失敗
    SetupWaitFailed(String),
    /// 子の `tako setup` が非ゼロ終了（`output` は子の出力 = setup の枠なので日本語のまま）
    SetupFailed { code: i32, output: String },

    // ---- answers の読み込み（CLI `tako setup --answers @<file>` / `-`。`setup::decode_answers`。#2789） ----
    /// answers のバイト列を文字列にできない（BOM の無い UTF-16・不正な UTF-8・UTF-32 ほか）
    AnswersUnreadable {
        source: AnswersSource,
        reason: TextDecodeError,
    },
    /// answers が空（0 バイト・BOM と空白だけ）
    AnswersEmpty(AnswersSource),

    // ---- answers の検証（`setup::SetupAnswers::validate`） ----
    /// `selected_agent` が claude / codex / agy のどれでもない
    SelectedAgent(String),
    /// `provider_plans` のキーが claude / gpt / google のどれでもない
    ProviderPlanKey(String),
    /// `instruction_content` が空
    InstructionEmpty,
    /// `projects` のキーが空
    ProjectKeyEmpty,
    /// `projects.<key>.cwd` が空
    ProjectCwdEmpty(String),
    /// `launch_agent` が claude / codex / agy / none のどれでもない
    LaunchAgent(String),
    /// `mod_ui` が `tako mod ui` に断られる値
    ModUi(UiError),
    /// `sleep_guard.mode` が off / on / while-agents-running のどれでもない
    SleepMode(String),
    /// `sleep_guard.power` が ac-only / always のどれでもない
    SleepPower(String),
    /// `profile` のエージェント名が不正（orchestrator の断り）
    Profile(ConfigError),

    // ---- setup の設定（config.yaml）と埋め込みの変更履歴（changes.yaml） ----
    /// config.yaml の置き場（ホームディレクトリ）を決められない
    ConfigHomeUnresolved,
    /// config.yaml を読めない
    ConfigRead(String),
    /// config.yaml を解釈できない（種類と位置だけ = 中身を引用しない #2230）
    ConfigParse(YamlReason),
    /// 埋め込みの changes.yaml を解釈できない（ビルドの取り違えでしか起きない）
    ChangelogParse(YamlReason),
    /// 埋め込みの changes.yaml の platforms に未知の値
    ChangelogPlatform { revision: u32, value: String },

    // ---- 共通ルール同期（`agents_sync`） ----
    /// 正本のパスが設定されていない
    SyncSourceUnset,
    /// 正本のファイルが無い
    SyncSourceMissing(String),
    /// 正本のファイルを読めない
    SyncSourceRead(String),
    /// 正本のファイルが空
    SyncSourceEmpty,

    // ---- 依存の導入（`setup_deps::install`） ----
    /// 不明な依存の名前（`allowed` はこの環境の対象を ` / ` で並べたもの）
    UnknownDep { got: String, allowed: String },
    /// 導入器（brew / winget）を起動できない
    DepInstallerSpawn { program: String, error: String },
    /// 導入器が非ゼロ終了（`log` は導入器の出力。空でなければ先頭に改行を付けて載せる）
    DepInstallerFailed {
        command: String,
        code: i32,
        log: String,
    },
    /// 導入器は正常終了したのにコマンドを引けない
    DepMissingAfterInstall { command: String, bin: String },
    /// 利用者が管理者の確認（Windows の UAC）で導入を取り消した（#2433。winget の終了コードで読む）
    DepElevationDeclined { bin: String },
    /// 導入器が取得元に届かない（#2433。`code` は終了コードの 16 進の表記 = `0x80072EFD`）
    DepSourceUnreachable {
        command: String,
        code: String,
        log: String,
    },
    /// 導入器が tako の渡す引数を受け付けない（#2433。winget の版が古い）
    DepInstallerTooOld { command: String, log: String },
    /// winget が途中で失敗した（#2433。`code` は終了コードの 16 進の表記 = `0x8A150006`）
    DepWingetFailed {
        command: String,
        code: String,
        log: String,
    },

    // ---- エージェント CLI の導入（`setup_bootstrap`。系統名とホームの解決） ----
    /// 不明な系統名（`allowed` は系統を ` / ` で並べたもの）
    UnknownBootstrapAgent { got: String, allowed: String },
    /// ホームディレクトリを決められない（何も書かない）
    BootstrapHomeUnresolved,

    // ---- エージェント CLI の導入の実行（`setup_bootstrap::install_for_typed`） ----
    /// セルフテスト中の実インストール（dry_run でのみ呼べる）
    InstallDuringSelfTest,
    /// この環境では自動インストールを代行できない（`os` は OS の名前、`command` は公式の 1 行）
    InstallNotDelegable { os: String, command: String },
    /// インストーラの取得手段（curl / wget）が無い
    NoDownloader,
    /// 取得手段（curl / wget / PowerShell）・インストーラのインタプリタを起動できない
    InstallerToolSpawn { program: String, error: String },
    /// インストーラを取得できない
    InstallerFetchFailed { url: String, detail: FetchDetail },
    /// 取得したインストーラを読めない
    InstallerUnreadable(String),
    /// 取得した内容がインストーラでない（プロキシの HTML エラーページ等）
    NotAnInstaller { url: String },
    /// インストーラがメモリ不足で中断した（exit 137。`log` はインストーラの出力）
    InstallerOutOfMemory { log: String },
    /// インストーラが途中で強制終了した（exit 128 以上）
    InstallerKilled { code: i32, log: String },
    /// インストーラが失敗した（`troubleshoot_url` はその系統の公式ページ）
    InstallerFailed {
        product: String,
        code: i32,
        troubleshoot_url: String,
        log: String,
    },
    /// インストーラは正常終了したのにランチャーを引けない（`launcher` は `~` 短縮の表示）
    InstalledButMissing { launcher: String, command: String },

    // ---- PATH 通し（`setup_bootstrap::ensure_path_for_typed` / `undo_path_for_typed`） ----
    /// 使っているシェルの設定ファイルが分からない（`shell` は `$SHELL` の値 = 空なら不明、
    /// `dirs` は PATH へ足すディレクトリの `$HOME/…` の式で重複なし =
    /// `shell_profile::dirs_for_unknown_shell`。#2557）
    ShellProfileUnknown { shell: String, dirs: Vec<String> },
    /// 使っているシェルの設定ファイルが分からない（PATH ブロックの取り除き）
    ShellProfileUnknownForUndo,
    /// Windows のユーザー PATH へ書いたのに読み直すと入っていない
    UserPathNotReflected { dir: String },
    /// profile の PATH ブロックの書き換えの断り（tako-core）
    PathBlock(PathBlockError),
    /// tako CLI の symlink の断り（tako-core）
    CliLink(LinkError),
    /// Windows のユーザー PATH の読み書きの断り（tako-core）
    UserPath(UserPathError),
}

/// インストーラを取得できなかったときの添え書き（取得手段の stderr か、黙って落ちたときの終了コード）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchDetail {
    /// 取得手段が stderr に何も出さずに非ゼロ終了した
    Exit { program: String, code: i32 },
    /// 取得手段の stderr（前後の空白を落としたもの。言語に依らずそのまま載せる）
    Stderr(String),
}

impl FetchDetail {
    fn text_in(&self, lang: Lang) -> String {
        match (self, lang) {
            (Self::Exit { program, code }, Lang::Ja) => format!("（{program} が exit {code}）"),
            (Self::Exit { program, code }, Lang::En) => format!("({program} exited with {code})"),
            (Self::Stderr(detail), Lang::Ja) => format!("（{detail}）"),
            (Self::Stderr(detail), Lang::En) => format!("({detail})"),
        }
    }
}

impl SetupRefusal {
    /// 共通の書き手（`config_io::update_mcp_config_with`）の断りをこの型へ写す（#3061）。
    /// 組み立ての断り（`Edit`）はそのまま返す。一時ファイルへ書けないときは一時ファイルのパスを載せる
    pub(crate) fn from_config_write(
        path: &std::path::Path,
        e: crate::config_io::AgentConfigError<SetupRefusal>,
    ) -> Self {
        use crate::config_io::AgentConfigError as E;
        let shown = || path.display().to_string();
        match e {
            E::Edit(e) => e,
            E::Read(error) => Self::McpConfigRead {
                path: shown(),
                error,
            },
            E::TmpWrite { tmp, error } => Self::McpConfigWrite { path: tmp, error },
            E::Rename(error) => Self::McpConfigWrite {
                path: shown(),
                error,
            },
            E::Contended { attempts } => Self::McpConfigContended {
                path: shown(),
                attempts,
            },
        }
    }

    /// 表示言語を明示しての文言。(バリアント, 言語) の網羅 match なので、バリアントを足すと
    /// 日英の両方を書くまでコンパイルが通らない。日本語は #2365 より前の固定文とバイト一致
    pub fn text_in(&self, lang: Lang) -> String {
        use Lang::{En, Ja};
        match (self, lang) {
            (Self::ClaudeMcpAddSpawn(e), Ja) => format!("claude mcp add の実行に失敗: {e}"),
            (Self::ClaudeMcpAddSpawn(e), En) => format!("failed to run claude mcp add: {e}"),
            (Self::ClaudeMcpAddFailed { status, stderr }, Ja) => {
                format!("claude mcp add が失敗 (exit {status}): {stderr}")
            }
            (Self::ClaudeMcpAddFailed { status, stderr }, En) => {
                format!("claude mcp add failed ({status}): {stderr}")
            }
            (Self::ClaudeMcpTimedOut { step, waited_secs }, Ja) => format!(
                "claude mcp {step} が {waited_secs} 秒で応答しなかったので打ち切りました（MCP の登録は確かめられませんでした）。\
                 次の一手: 同じコマンド（claude mcp {step}）を端末で手で実行して止まる理由（ログイン・ネットワーク・設定ファイルの錠）を\
                 確かめてから、tako setup-mcp をやり直してください"
            ),
            (Self::ClaudeMcpTimedOut { step, waited_secs }, En) => format!(
                "claude mcp {step} did not respond within {waited_secs} seconds, so tako stopped waiting \
                 (the MCP registration could not be confirmed). \
                 Next step: run the same command (claude mcp {step}) by hand in a terminal to see what it waits on \
                 (login, network, a lock on its config file), then run tako setup-mcp again"
            ),
            (Self::McpConfigRead { path, error }, Ja) => format!("{path} の読み取りに失敗: {error}"),
            (Self::McpConfigRead { path, error }, En) => format!("failed to read {path}: {error}"),
            (Self::McpConfigNotJson { path, reason }, Ja) => format!(
                "{path} を JSON として解釈できないので書き換えを中止した（{}）。\
                 内容を直すか退避してからやり直してください",
                reason.text_in(lang)
            ),
            (Self::McpConfigNotJson { path, reason }, En) => format!(
                "stopped before rewriting {path} because it cannot be read as JSON ({}). \
                 Fix its contents or move it aside, then try again",
                reason.text_in(lang)
            ),
            (Self::McpServersNotObject, Ja) => "mcpServers がオブジェクトでない".to_string(),
            (Self::McpServersNotObject, En) => "mcpServers is not an object".to_string(),
            (Self::McpConfigDirCreate { path, error }, Ja) => {
                format!("{path} の作成に失敗: {error}")
            }
            (Self::McpConfigDirCreate { path, error }, En) => {
                format!("failed to create {path}: {error}")
            }
            (Self::McpConfigSerialize(e), Ja) => format!("JSON のシリアライズに失敗: {e}"),
            (Self::McpConfigSerialize(e), En) => format!("failed to serialize the JSON: {e}"),
            (Self::McpConfigWrite { path, error }, Ja) => {
                format!("{path} への書き込みに失敗: {error}")
            }
            (Self::McpConfigWrite { path, error }, En) => {
                format!("failed to write {path}: {error}")
            }
            (Self::McpConfigContended { path, attempts }, Ja) => format!(
                "{path} を書き換えようとするたびに claude 自身が書き換えていたので、{attempts} 回で諦めました\
                 （claude の書き込みを消さないため、何も書いていません）。\
                 次の一手: 動いている claude が落ち着いてから tako setup-mcp をやり直してください"
            ),
            (Self::McpConfigContended { path, attempts }, En) => format!(
                "claude kept rewriting {path} each time tako tried to update it, so tako gave up after {attempts} attempts \
                 (nothing was written, so claude's own changes are kept). \
                 Next step: wait until the running claude settles, then run tako setup-mcp again"
            ),

            (Self::AnswersMalformed(e), Ja) => format!("setup answers が不正: {e}"),
            (Self::AnswersMalformed(e), En) => format!("the setup answers are malformed: {e}"),
            (Self::AnswersEncode(e), Ja) => format!("setup answers の JSON 化に失敗: {e}"),
            (Self::AnswersEncode(e), En) => {
                format!("failed to encode the setup answers as JSON: {e}")
            }
            (Self::AnswersUnreadable { source, reason }, Ja) => format!(
                "setup answers（{}）を読めません: {}。{}",
                source.text_in(lang),
                reason.text_in(lang),
                source.fix_in(lang)
            ),
            (Self::AnswersUnreadable { source, reason }, En) => format!(
                "cannot read the setup answers ({}): {}. {}",
                source.text_in(lang),
                reason.text_in(lang),
                source.fix_in(lang)
            ),
            (Self::AnswersEmpty(source), Ja) => format!(
                "setup answers（{}）が空です。JSON のオブジェクトを渡してください（既定のままなら `{{}}`）",
                source.text_in(lang)
            ),
            (Self::AnswersEmpty(source), En) => format!(
                "the setup answers ({}) are empty. Pass a JSON object (`{{}}` to keep the defaults)",
                source.text_in(lang)
            ),
            (Self::SetupSpawn(e), Ja) => format!("tako setup の起動に失敗: {e}"),
            (Self::SetupSpawn(e), En) => format!("failed to start tako setup: {e}"),
            (Self::SetupStdinUnavailable, Ja) => "tako setup の標準入力を開けない".to_string(),
            (Self::SetupStdinUnavailable, En) => {
                "cannot open the standard input of tako setup".to_string()
            }
            (Self::AnswersSend(e), Ja) => format!("setup answers の送信に失敗: {e}"),
            (Self::AnswersSend(e), En) => format!("failed to send the setup answers: {e}"),
            (Self::SetupWaitFailed(reason), Ja) => format!("tako setup の完了待ちに失敗: {reason}"),
            (Self::SetupWaitFailed(reason), En) => {
                format!("failed to wait for tako setup to finish: {reason}")
            }
            (Self::SetupFailed { code, output }, Ja) => {
                format!("tako setup が失敗しました (exit={code}): {output}")
            }
            (Self::SetupFailed { code, output }, En) => {
                format!("tako setup failed (exit={code}): {output}")
            }

            (Self::SelectedAgent(got), Ja) => {
                format!("selected_agent は claude / codex / agy のいずれかです: {got}")
            }
            (Self::SelectedAgent(got), En) => {
                format!("selected_agent must be one of claude / codex / agy: {got}")
            }
            (Self::ProviderPlanKey(got), Ja) => {
                format!("provider_plans のキーは claude / gpt / google のいずれかです: {got}")
            }
            (Self::ProviderPlanKey(got), En) => {
                format!("each provider_plans key must be one of claude / gpt / google: {got}")
            }
            (Self::InstructionEmpty, Ja) => "instruction_content は空にできません".to_string(),
            (Self::InstructionEmpty, En) => "instruction_content cannot be empty".to_string(),
            (Self::ProjectKeyEmpty, Ja) => "projects のキーは空にできません".to_string(),
            (Self::ProjectKeyEmpty, En) => "a projects key cannot be empty".to_string(),
            (Self::ProjectCwdEmpty(key), Ja) => format!("projects.{key}.cwd は空にできません"),
            (Self::ProjectCwdEmpty(key), En) => format!("projects.{key}.cwd cannot be empty"),
            (Self::LaunchAgent(got), Ja) => {
                format!("launch_agent は claude / codex / agy / none のいずれかです: {got}")
            }
            (Self::LaunchAgent(got), En) => {
                format!("launch_agent must be one of claude / codex / agy / none: {got}")
            }
            (Self::ModUi(e), _) => format!("mod_ui: {}", e.text_in(lang)),
            (Self::SleepMode(got), Ja) => format!(
                "sleep_guard.mode は off / on / while-agents-running のいずれかです: {got}"
            ),
            (Self::SleepMode(got), En) => format!(
                "sleep_guard.mode must be one of off / on / while-agents-running: {got}"
            ),
            (Self::SleepPower(got), Ja) => {
                format!("sleep_guard.power は ac-only / always のいずれかです: {got}")
            }
            (Self::SleepPower(got), En) => {
                format!("sleep_guard.power must be one of ac-only / always: {got}")
            }
            (Self::Profile(e), _) => e.text_in(lang),

            (Self::ConfigHomeUnresolved, Ja) => {
                "ホームディレクトリが取得できない（$HOME 未設定）".to_string()
            }
            (Self::ConfigHomeUnresolved, En) => {
                "cannot determine the home directory ($HOME is not set)".to_string()
            }
            (Self::ConfigRead(e), Ja) => format!("config.yaml の読み取りに失敗: {e}"),
            (Self::ConfigRead(e), En) => format!("failed to read config.yaml: {e}"),
            (Self::ConfigParse(reason), Ja) => {
                format!("config.yaml のパースに失敗: {}", reason.text_in(lang))
            }
            (Self::ConfigParse(reason), En) => {
                format!("failed to parse config.yaml: {}", reason.text_in(lang))
            }
            (Self::ChangelogParse(reason), Ja) => {
                format!("changes.yaml のパースに失敗: {}", reason.text_in(lang))
            }
            (Self::ChangelogParse(reason), En) => {
                format!("failed to parse changes.yaml: {}", reason.text_in(lang))
            }
            (Self::ChangelogPlatform { revision, value }, Ja) => format!(
                "changes.yaml revision {revision} の platforms に未知の値: {value}（macos / windows）"
            ),
            (Self::ChangelogPlatform { revision, value }, En) => format!(
                "unknown value in the platforms of changes.yaml revision {revision}: {value} \
                 (macos / windows)"
            ),

            (Self::SyncSourceUnset, Ja) => "共通ルールの正本パスが設定されていません。\n\
                 tako setup で設定するか、--source オプションで指定してください"
                .to_string(),
            (Self::SyncSourceUnset, En) => "the path of the shared rules file is not set.\n\
                 Set it with tako setup, or pass it with the --source option"
                .to_string(),
            (Self::SyncSourceMissing(path), Ja) => format!(
                "正本ファイルが見つかりません: {path}\n\
                 ファイルを作成するか、tako setup で正本のパスを設定してください"
            ),
            (Self::SyncSourceMissing(path), En) => format!(
                "the shared rules file does not exist: {path}\n\
                 Create the file, or set its path with tako setup"
            ),
            (Self::SyncSourceRead(e), Ja) => format!("正本ファイルの読み取りに失敗: {e}"),
            (Self::SyncSourceRead(e), En) => {
                format!("failed to read the shared rules file: {e}")
            }
            (Self::SyncSourceEmpty, Ja) => "正本ファイルが空です".to_string(),
            (Self::SyncSourceEmpty, En) => "the shared rules file is empty".to_string(),

            (Self::UnknownDep { got, allowed }, Ja) => {
                format!("不明な依存: {got:?}（この環境の対象は {allowed}）")
            }
            (Self::UnknownDep { got, allowed }, En) => {
                format!("unknown dependency: {got:?} (the ones for this environment: {allowed})")
            }
            (Self::DepInstallerSpawn { program, error }, Ja) => {
                format!("{program} を起動できません: {error}")
            }
            (Self::DepInstallerSpawn { program, error }, En) => {
                format!("cannot start {program}: {error}")
            }
            (Self::DepInstallerFailed { command, code, log }, Ja) => format!(
                "{command} が失敗しました（exit {code}）。上に出ているエラーを確認してください{}",
                log_detail(log)
            ),
            (Self::DepInstallerFailed { command, code, log }, En) => format!(
                "{command} failed (exit {code}). Check the error shown above{}",
                log_detail(log)
            ),
            (Self::DepMissingAfterInstall { command, bin }, Ja) => format!(
                "{command} は正常終了しましたが {bin} が見つかりません。\n\
                 ターミナルを開き直してから `tako setup deps` で確認してください"
            ),
            (Self::DepMissingAfterInstall { command, bin }, En) => format!(
                "{command} finished without errors, but {bin} cannot be located.\n\
                 Reopen the terminal, then check with `tako setup deps`"
            ),
            (Self::DepElevationDeclined { bin }, Ja) => format!(
                "{bin} の導入は管理者の確認（UAC）で取り消されました。\
                 入れるときは、もう一度実行して確認の画面で「はい」を選んでください"
            ),
            (Self::DepElevationDeclined { bin }, En) => format!(
                "installing {bin} was cancelled at the administrator prompt (UAC). \
                 To install it, run it again and choose Yes on the prompt"
            ),
            (Self::DepSourceUnreachable { command, code, log }, Ja) => format!(
                "{command} が取得元に届きませんでした（exit {code}）。\
                 ネットワークとプロキシの設定を確かめてから、もう一度実行してください{}",
                log_detail(log)
            ),
            (Self::DepSourceUnreachable { command, code, log }, En) => format!(
                "{command} could not reach the download source (exit {code}). \
                 Check the network and proxy settings, then run it again{}",
                log_detail(log)
            ),
            (Self::DepInstallerTooOld { command, log }, Ja) => format!(
                "winget が tako の渡す引数を受け付けませんでした（版が古い可能性があります）。\
                 Microsoft Store の「アプリ インストーラー」を更新してから、もう一度実行してください: {command}{}",
                log_detail(log)
            ),
            (Self::DepInstallerTooOld { command, log }, En) => format!(
                "winget did not accept the arguments tako passes (it may be too old). \
                 Update \"App Installer\" from the Microsoft Store, then run it again: {command}{}",
                log_detail(log)
            ),
            (Self::DepWingetFailed { command, code, log }, Ja) => format!(
                "{command} が失敗しました（exit {code}）。上に出ているエラーを確認してください{}",
                log_detail(log)
            ),
            (Self::DepWingetFailed { command, code, log }, En) => format!(
                "{command} failed (exit {code}). Check the error shown above{}",
                log_detail(log)
            ),

            (Self::UnknownBootstrapAgent { got, allowed }, Ja) => {
                format!("不明なエージェント: {got:?}（{allowed} のいずれか）")
            }
            (Self::UnknownBootstrapAgent { got, allowed }, En) => {
                format!("unknown agent: {got:?} (one of {allowed})")
            }
            (Self::BootstrapHomeUnresolved, Ja) => {
                "ホームディレクトリを特定できません（HOME が未設定）".to_string()
            }
            (Self::BootstrapHomeUnresolved, En) => {
                "cannot determine the home directory (HOME is not set)".to_string()
            }

            (Self::InstallDuringSelfTest, Ja) => {
                "セルフテスト中は実インストールを行いません（dry_run でのみ呼べます）".to_string()
            }
            (Self::InstallDuringSelfTest, En) => {
                "no real installation runs during the self-test (call it only with dry_run)"
                    .to_string()
            }
            (Self::InstallNotDelegable { os, command }, Ja) => format!(
                "この環境では tako が自動インストールを代行できません（{os}）。\n\
                 次のコマンドを自分で実行してから `tako setup` をやり直してください:\n  {command}"
            ),
            (Self::InstallNotDelegable { os, command }, En) => format!(
                "tako cannot run the installation for you in this environment ({os}).\n\
                 Run the following command yourself, then run `tako setup` again:\n  {command}"
            ),
            (Self::NoDownloader, Ja) => {
                "curl も wget も見つかりません。どちらかを導入してから再実行してください\n\
                 （macOS なら通常 curl が標準で入っています）"
                    .to_string()
            }
            (Self::NoDownloader, En) => {
                "neither curl nor wget can be located. Install one of them, then try again\n\
                 (on macOS, curl is normally installed by default)"
                    .to_string()
            }
            (Self::InstallerToolSpawn { program, error }, Ja) => {
                format!("{program} を起動できません: {error}")
            }
            (Self::InstallerToolSpawn { program, error }, En) => {
                format!("cannot start {program}: {error}")
            }
            (Self::InstallerFetchFailed { url, detail }, Ja) => format!(
                "インストーラを取得できませんでした: {url}\n\
                 {}\n\
                 ネットワーク接続とプロキシ設定を確認してから再実行してください。\n\
                 社内プロキシ環境では {url} へのアクセス許可が要ることがあります",
                detail.text_in(lang)
            ),
            (Self::InstallerFetchFailed { url, detail }, En) => format!(
                "could not download the installer: {url}\n\
                 {}\n\
                 Check the network connection and the proxy settings, then try again.\n\
                 Behind a corporate proxy, access to {url} may need to be allowed",
                detail.text_in(lang)
            ),
            (Self::InstallerUnreadable(e), Ja) => format!("取得したインストーラを読めません: {e}"),
            (Self::InstallerUnreadable(e), En) => {
                format!("cannot read the downloaded installer: {e}")
            }
            (Self::NotAnInstaller { url }, Ja) => format!(
                "取得した内容がインストーラではありません（{url} が HTML かエラーページを返しています）。\n\
                 社内プロキシやネットワーク制限が疑われます。ブラウザで {url} を開いて中身を確認するか、\n\
                 ネットワークを変えて再実行してください"
            ),
            (Self::NotAnInstaller { url }, En) => format!(
                "the downloaded content is not an installer ({url} returned HTML or an error page).\n\
                 A corporate proxy or a network restriction is likely. Open {url} in a browser to \
                 check what it returns,\n\
                 or try again on a different network"
            ),
            (Self::InstallerOutOfMemory { log }, Ja) => format!(
                "インストールがメモリ不足で中断されました（exit 137）。\
                 空きメモリを増やしてから再実行してください{}",
                log_detail(log)
            ),
            (Self::InstallerOutOfMemory { log }, En) => format!(
                "the installation stopped because memory ran out (exit 137). \
                 Free up memory, then try again{}",
                log_detail(log)
            ),
            (Self::InstallerKilled { code, log }, Ja) => format!(
                "インストールが途中で強制終了しました（exit {code}）。\
                 もう一度実行するか、上に出ているメッセージを確認してください{}",
                log_detail(log)
            ),
            (Self::InstallerKilled { code, log }, En) => format!(
                "the installation was killed partway through (exit {code}). \
                 Run it again, or check the messages shown above{}",
                log_detail(log)
            ),
            (
                Self::InstallerFailed {
                    product,
                    code,
                    troubleshoot_url,
                    log,
                },
                Ja,
            ) => format!(
                "{product} のインストーラが失敗しました（exit {code}）。上に出ているエラーを確認してください。\
                 解決しない場合は {troubleshoot_url} を参照してください{}",
                log_detail(log)
            ),
            (
                Self::InstallerFailed {
                    product,
                    code,
                    troubleshoot_url,
                    log,
                },
                En,
            ) => format!(
                "the {product} installer failed (exit {code}). Check the error shown above. \
                 If that does not solve it, see {troubleshoot_url}{}",
                log_detail(log)
            ),
            (Self::InstalledButMissing { launcher, command }, Ja) => format!(
                "インストーラは正常終了しましたが {launcher} が見つかりません。\n\
                 `{command}` を手で実行して、出力に出るエラーを確認してください"
            ),
            (Self::InstalledButMissing { launcher, command }, En) => format!(
                "the installer finished without errors, but {launcher} cannot be located.\n\
                 Run `{command}` by hand and check the errors in its output"
            ),

            (Self::ShellProfileUnknown { shell, dirs }, Ja) => format!(
                "使っているシェル（{}）の設定ファイルが分かりません。\n\
                 次のディレクトリを PATH の先頭へ足す設定を、そのシェルの書き方で\
                 ご自身のシェルの設定ファイルへ追加してください{}:\n{}",
                if shell.is_empty() { "不明" } else { shell },
                if mentions_home(dirs) {
                    "（$HOME はホームディレクトリ）"
                } else {
                    ""
                },
                dir_lines(dirs),
            ),
            (Self::ShellProfileUnknown { shell, dirs }, En) => format!(
                "cannot tell which settings file your shell ({}) uses.\n\
                 Add the following {} to the front of PATH in your shell's settings file, \
                 written in that shell's own syntax{}:\n{}",
                if shell.is_empty() { "unknown" } else { shell },
                if dirs.len() == 1 {
                    "directory"
                } else {
                    "directories"
                },
                if mentions_home(dirs) {
                    " ($HOME is your home directory)"
                } else {
                    ""
                },
                dir_lines(dirs),
            ),
            (Self::ShellProfileUnknownForUndo, Ja) => {
                "使っているシェルの設定ファイルが分かりません".to_string()
            }
            (Self::ShellProfileUnknownForUndo, En) => {
                "cannot tell which settings file your shell uses".to_string()
            }
            (Self::UserPathNotReflected { dir }, Ja) => format!(
                "ユーザー PATH へ {dir} を追加できませんでした（書き込み後も反映されていません）。\n\
                 設定 → システム → バージョン情報 → 環境変数 から手で追加してください"
            ),
            (Self::UserPathNotReflected { dir }, En) => format!(
                "could not add {dir} to the user PATH (it is still missing after writing).\n\
                 Add it by hand from Settings → System → About → Environment Variables"
            ),
            (Self::PathBlock(e), _) => e.text_in(lang),
            (Self::CliLink(e), _) => e.text_in(lang),
            (Self::UserPath(e), _) => e.text_in(lang),
        }
    }

    /// 従来の `String` の口が返す文（日本語）
    pub fn into_ja(self) -> String {
        self.text_in(Lang::Ja)
    }

    /// 「無効なパラメータ: 」の断りへ載せる（枠と同じ表示言語で組む）
    pub fn invalid(self) -> DispatchError {
        DispatchError::InvalidParams(self.to_string())
    }

    /// 前置きの無い理由の文として載せる（表示言語で組む）
    pub fn operation(self) -> DispatchError {
        DispatchError::Operation(self.to_string())
    }
}

/// 種別の分からないシェルの利用者へ、PATH を自分のシェルの設定ファイルへ足してもらう案内（#2564）。
///
/// tako はそのシェルの設定ファイルを書けないので、`tako setup bootstrap path` も同じ断り
/// （[`SetupRefusal::ShellProfileUnknown`]）で止まる。`tako setup` の段・`--check` がそこへ誘導すると
/// 堂々巡りになるので、**コマンドを示さず**、足すディレクトリで閉じる
#[derive(Debug, Clone, PartialEq)]
pub enum PathByHandNote {
    /// `tako setup` の tako CLI の PATH の段。中身は `bootstrap path` と同じ断り（足すディレクトリの一覧つき）
    CliStage(SetupRefusal),
    /// `tako setup --check` の tako CLI の PATH の行の 2 行目（`dir` は足すディレクトリの `$HOME/…` の式）
    CliCheckHint { dir: String },
}

impl PathByHandNote {
    /// 表示言語を明示しての文（**言語グローバルに触らない**。`SetupRefusal::text_in` と同じ規約）
    pub fn text_in(&self, lang: Lang) -> String {
        use Lang::{En, Ja};
        let home_note = |dir: &str, ja: bool| match (mentions_home(&[dir.to_string()]), ja) {
            (false, _) => "",
            (true, true) => "（$HOME はホームディレクトリ）",
            (true, false) => " ($HOME is your home directory)",
        };
        match (self, lang) {
            (Self::CliStage(refusal), Ja) => format!(
                "  [警告] tako CLI の PATH 設置を見送りました: {}\n\
                 \x20        tako の中では tako が打てます（#601）。\n\
                 \x20        外部ターミナルでも使うなら、上のディレクトリをご自身のシェルの設定ファイルへ\
                 足せば完了です",
                refusal.text_in(Ja)
            ),
            (Self::CliStage(refusal), En) => format!(
                "  [warning] the tako CLI was not put on PATH: {}\n\
                 \x20        Inside tako, the tako command already works (#601).\n\
                 \x20        To use it from other terminals too, add the {} above to your \
                 shell's settings file; that completes it",
                refusal.text_in(En),
                match refusal {
                    SetupRefusal::ShellProfileUnknown { dirs, .. } if dirs.len() == 1 => {
                        "directory"
                    }
                    _ => "directories",
                }
            ),
            (Self::CliCheckHint { dir }, Ja) => format!(
                "\x20        使っているシェルの設定ファイルは tako が書けないので、{dir} を\
                 そのシェルの書き方で PATH へ足してください{}",
                home_note(dir, true)
            ),
            (Self::CliCheckHint { dir }, En) => format!(
                "\x20        tako cannot write your shell's settings file; add {dir} to PATH there \
                 in that shell's own syntax{}",
                home_note(dir, false)
            ),
        }
    }
}

/// 種別の分からないシェルの利用者へ示す、PATH へ足すディレクトリ（1 行 1 個・字下げ 2）。
///
/// **そのシェルの構文で包まない**（#2557）: 以前は sh の `export PATH="<dir>:$PATH"` を出していたが、
/// 対象は tcsh（`setenv`）・nu（`$env.PATH`）のように sh の構文が通らないシェルで、
/// sh 系では二重引用符の中の `~` も展開されなかった。並びの組み立て（`$HOME/…` の式・重複なし）は
/// `tako_core::shell_profile::dirs_for_unknown_shell` の 1 実装
fn dir_lines(dirs: &[String]) -> String {
    dirs.iter()
        .map(|d| format!("  {d}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// 並びに `$HOME` 相対の式があるか（あれば「$HOME はホームディレクトリ」と添える）
fn mentions_home(dirs: &[String]) -> bool {
    dirs.iter().any(|d| d.starts_with("$HOME/"))
}

/// 導入器・インストーラの出力の添え方（空なら添えない・あれば改行を挟む。#2365 より前の組み立てのまま）
fn log_detail(log: &str) -> String {
    if log.trim().is_empty() {
        String::new()
    } else {
        format!("\n{}", log.trim())
    }
}

impl std::fmt::Display for SetupRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text_in(tako_core::i18n::lang()))
    }
}

impl std::error::Error for SetupRefusal {}

impl From<ConfigError> for SetupRefusal {
    fn from(e: ConfigError) -> Self {
        Self::Profile(e)
    }
}

impl From<PathBlockError> for SetupRefusal {
    fn from(e: PathBlockError) -> Self {
        Self::PathBlock(e)
    }
}

impl From<LinkError> for SetupRefusal {
    fn from(e: LinkError) -> Self {
        Self::CliLink(e)
    }
}

impl From<UserPathError> for SetupRefusal {
    fn from(e: UserPathError) -> Self {
        Self::UserPath(e)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #2564: 種別の分からないシェルへの案内は `tako setup bootstrap path` へ誘導しない
    /// （同じ断りで止まる = 堂々巡り）。日英とも足すディレクトリで閉じ、英語表示に日本語が混ざらない
    #[test]
    fn pathを自分で足す案内は同じ断りで止まるコマンドへ誘導しない() {
        let one = SetupRefusal::ShellProfileUnknown {
            shell: "/bin/tcsh".into(),
            dirs: vec!["$HOME/.local/bin".into()],
        };
        let two = SetupRefusal::ShellProfileUnknown {
            shell: "/usr/local/bin/nu".into(),
            dirs: vec!["$HOME/.local/bin".into(), "/opt/tako/bin".into()],
        };
        let notes = [
            PathByHandNote::CliStage(one.clone()),
            PathByHandNote::CliStage(two.clone()),
            PathByHandNote::CliCheckHint {
                dir: "$HOME/.local/bin".into(),
            },
            PathByHandNote::CliCheckHint {
                dir: "/opt/tako/bin".into(),
            },
        ];
        for note in &notes {
            for lang in [Lang::Ja, Lang::En] {
                let text = note.text_in(lang);
                assert!(!text.contains("bootstrap"), "{note:?} / {lang:?}: {text}");
                assert!(text.contains("PATH"), "{note:?} / {lang:?}: {text}");
                if lang == Lang::En {
                    assert!(
                        !text.chars().any(|c| matches!(
                            c as u32,
                            0x3000..=0x30FF | 0x4E00..=0x9FFF | 0xFF00..=0xFFEF
                        )),
                        "{note:?}: 英語表示に日本語: {text}"
                    );
                }
            }
        }
        // 段の文は断りの全文（足すディレクトリの一覧）を含む
        for (refusal, lang) in [(&one, Lang::Ja), (&two, Lang::En)] {
            let text = PathByHandNote::CliStage(refusal.clone()).text_in(lang);
            assert!(text.contains(&refusal.text_in(lang)), "{text}");
        }
        // 英語の単複は断りの中の個数に合わせる
        assert!(PathByHandNote::CliStage(one)
            .text_in(Lang::En)
            .contains("add the directory above"));
        assert!(PathByHandNote::CliStage(two)
            .text_in(Lang::En)
            .contains("add the directories above"));
        // `$HOME` の注記は home 配下のときだけ
        let hint = |dir: &str, lang| PathByHandNote::CliCheckHint { dir: dir.into() }.text_in(lang);
        assert!(hint("$HOME/.local/bin", Lang::Ja).ends_with("（$HOME はホームディレクトリ）"));
        assert!(hint("$HOME/.local/bin", Lang::En).ends_with(" ($HOME is your home directory)"));
        assert!(!hint("/opt/tako/bin", Lang::Ja).contains("ホームディレクトリ"));
        assert!(!hint("/opt/tako/bin", Lang::En).contains("home directory"));
    }
}
