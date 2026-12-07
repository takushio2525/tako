//! orchestrator::agent — worker エージェント種別（claude / codex / agy）の抽象（Issue #120）
//!
//! worker として起動できるコーディングエージェント CLI を種別ごとに定義する。
//! コマンド組み立て・事前信頼の書き込み先・effort の写像が種別で異なる。
//! TUI の画面検出（入力欄 / 信頼ダイアログ / busy）は `claude_tui` 側で
//! 3 種のパターンの**和集合**として実装しており、送達フローはエージェント非依存。
//!
//! 実 CLI（codex 0.144.1 / agy 1.1.0）の画面採取に基づく差分は Issue #120 の表を参照。

use std::path::Path;

use serde_json::json;

use tako_core::agent_support;
use tako_core::i18n::Lang;
use tako_core::load_issue::JsonReason;

use super::{EnvPlan, EMPTY_ENV_PLAN};
use crate::config_io::AgentConfigWrite;

/// worker として起動できるエージェント CLI の種別
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WorkerAgent {
    /// Claude Code（既定。`claude agents --json` による一次 status シグナルあり）
    #[default]
    Claude,
    /// OpenAI Codex CLI（status は画面推定。effort は `-c model_reasoning_effort=` へ写像）
    Codex,
    /// Antigravity CLI（status は画面推定。effort 指定なし = モデル名に組込み。
    /// 既定でサブコマンド毎に許可ダイアログが出るため skip_permissions が実用上ほぼ必須）
    Agy,
}

impl WorkerAgent {
    pub const ALL: [WorkerAgent; 3] = [Self::Claude, Self::Codex, Self::Agy];

    /// 種別名（設定ファイル・MCP / CLI 引数・コマンド名と同一表記）
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Agy => "agy",
        }
    }

    /// 種別名からパースする。未対応の名前は対応一覧つきのエラー（文は日本語。#2365）
    pub fn parse(s: &str) -> Result<Self, String> {
        Self::parse_typed(s).map_err(super::ConfigError::into_ja)
    }

    /// [`Self::parse`] の型の口（断りを表示言語で返す dispatch が使う。#2365）
    pub fn parse_typed(s: &str) -> Result<Self, super::ConfigError> {
        match s.trim() {
            "claude" => Ok(Self::Claude),
            "codex" => Ok(Self::Codex),
            "agy" => Ok(Self::Agy),
            other => Err(super::ConfigError::UnknownAgent(other.to_string())),
        }
    }

    /// `claude agents --json` による一次 status シグナルを持つか。
    ///
    /// **これは claude 固有の API を指す**（#984 で意味を分けた）。#982 では
    /// 「構造化された状態を持つか」と同義だったが、codex が別の構造化ソース
    /// （rollout JSONL）を持つことが分かったので、汎用の問いは
    /// `has_structured_status` へ移した。名前どおりの意味に戻してある
    pub fn has_agents_api(&self) -> bool {
        matches!(self, Self::Claude)
    }

    /// 画面に依らない一次シグナルで状態を取れるか（agent を問わない一般形）。
    ///
    /// **判定の正本は `tako_core::agent_support`**（#982 のマトリクス）。
    /// claude は `claude agents --json`、codex は rollout JSONL の
    /// `task_started` / `task_complete`（#984 で実測）、agy は実況 JSONL の
    /// `USER_INPUT` / 終端 `PLANNER_RESPONSE`（#1033 で実測）。
    /// `TAKO_982_LEGACY=1` でマトリクス参照前（claude だけ true）へ戻せる
    pub fn has_structured_status(&self) -> bool {
        if legacy_capability_check() {
            return matches!(self, Self::Claude);
        }
        agent_support::supports(
            agent_support::Agent::from(*self),
            agent_support::keys::WORKER_STATUS_STRUCTURED,
        )
    }

    /// この CLI が受け付ける effort の既知の値（選択式 UI 用。#721）。
    /// **語彙の網羅ではなく「よく使う既知の値」**: 上流 CLI が値を増やしても既存の
    /// 設定値は保持され、CLI（`profiles set --effort`）から任意の値を指定できる。
    /// agy も `--effort low|medium|high` を受け付ける（モデル表示名の "(High)" 等は
    /// モデル側の設定で `--effort` とは別物。#1002）
    pub fn effort_options(&self) -> &'static [&'static str] {
        match self {
            // claude の --effort
            Self::Claude => &["low", "medium", "high", "max"],
            // codex の -c model_reasoning_effort=
            Self::Codex => &[
                "none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra",
            ],
            // agy の --effort（実測 1.1.22: `agy models` の全モデルで不正値が
            // `invalid --effort "bogus" (valid: low, medium, high)` として咎められる。
            // 表示名の "(High)" 等はモデル側の設定で、--effort とは別物。#1002）
            Self::Agy => &["low", "medium", "high"],
        }
    }

    /// プロファイルで明示設定されていない場合の skip_permissions 既定値。
    /// codex / agy は承認ダイアログで worker が停止するため既定でスキップする。
    /// claude は従来どおり承認あり（auto accept は Claude Code 側の設定に委ねる）。
    ///
    /// **codex はこれが true でも `bypass_sandbox` が無ければフラグが付かない**
    /// （承認スキップとサンドボックス解除が同一フラグのため。#981）
    pub fn default_skip_permissions(&self) -> bool {
        match self {
            Self::Claude => false,
            Self::Codex | Self::Agy => true,
        }
    }
}

/// 能力マトリクス（#982）の正本 enum への写し。
///
/// **`WorkerAgent` は「tako が TUI をキー操作で駆動できる系統」**の enum なので
/// ローカル LLM（`Agent::Local`。#991 で TUI 前提を外す）に対応する値を持たない。
/// 逆向き（`Agent` → `WorkerAgent`）は `Local` を落とす部分写像になるため
/// `TryFrom` で表す。対応関係の一覧は `.agent/agent-enums.md`、
/// 機械検証は `crates/tako-control/tests/agent_parity.rs`
impl From<WorkerAgent> for agent_support::Agent {
    fn from(v: WorkerAgent) -> Self {
        match v {
            WorkerAgent::Claude => Self::Claude,
            WorkerAgent::Codex => Self::Codex,
            WorkerAgent::Agy => Self::Agy,
        }
    }
}

impl TryFrom<agent_support::Agent> for WorkerAgent {
    type Error = String;

    fn try_from(v: agent_support::Agent) -> Result<Self, Self::Error> {
        match v {
            agent_support::Agent::Claude => Ok(Self::Claude),
            agent_support::Agent::Codex => Ok(Self::Codex),
            agent_support::Agent::Agy => Ok(Self::Agy),
            // TUI をキー操作で駆動する前提が無いので worker として起動できない（#991）
            agent_support::Agent::Local => Err(
                "ローカル LLM はまだ worker として起動できない（TUI 前提を外す経路は #991）"
                    .to_string(),
            ),
        }
    }
}

/// 能力の判定を吸収前（各所での直書き）へ戻す逃げ道（#982 の A/B）。
/// 一度だけ読んでキャッシュする
fn legacy_capability_check() -> bool {
    static LEGACY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *LEGACY.get_or_init(|| std::env::var_os("TAKO_982_LEGACY").is_some())
}

/// worker 起動コマンドの組み立てパラメータ
#[derive(Debug)]
pub struct WorkerLaunch<'a> {
    pub agent: WorkerAgent,
    /// TAKO_ORCHESTRATOR_ROLE の値（codex / agy は読まないが識別用に一律注入する）
    pub role: &'a str,
    pub model: Option<&'a str>,
    /// thinking / reasoning effort。claude / agy は `--effort`、codex は
    /// `-c model_reasoning_effort=` へ写像する（#1002。旧挙動は `TAKO_1002_LEGACY=1`）
    pub effort: Option<&'a str>,
    /// 許可プロンプトのスキップ（claude / agy: `--dangerously-skip-permissions`）。
    /// codex / agy は既定 true。**codex は承認スキップだけを頼む手段が無い**ため、
    /// `allow_sandbox_bypass` が false のときは何も付けない（#981）
    pub skip_permissions: bool,
    /// codex の `--dangerously-bypass-approvals-and-sandbox` を許可するか
    /// （プロファイルの `bypass_sandbox`。既定 false = 許可しない。Issue #981）。
    /// claude / agy の `--dangerously-skip-permissions` はサンドボックスを外さないので
    /// この項目の対象外
    pub allow_sandbox_bypass: bool,
    /// この worker の会話を Claude 公式の Remote Control へ繋ぐか
    /// （プロファイルの `remote_control`。既定 false = 繋がない。Issue #1068）。
    /// claude 以外には何も付かない（codex に同名のフラグは無い。agy の `--remote-control` へ広げるかは #2835）
    pub remote_control: bool,
    /// プロファイル worker_agents.<agent>.args の追加 CLI 引数（上級者向け）
    pub extra_args: &'a [String],
    /// MCP stdio ブリッジ（`<tako_bin> mcp serve`）の起動パス（Issue #986）。
    /// **codex だけが使う**（起動時の `-c mcp_servers.tako.*` 一時注入）。
    /// `None` のときは MCP 引数を 1 バイトも足さない = 呼び出し側が
    /// 「MCP を配線しない」と明示した状態。spawn 経路は必ず
    /// `dispatch::resolve_tako_binary()` の結果を渡す（番犬
    /// `worker_mcp_injection_watchdog` が渡し忘れを落とす）
    pub tako_bin: Option<&'a str>,
    /// user scope の MCP を止める設定ファイル（`worker_mcp::prepare` が書いたもの。Issue #2412）。
    /// **claude だけが使う**（`--settings <path>`）。`None` は何も足さない = user scope を
    /// 全部持ち込む（#2412 前・止めるものが無い・`TAKO_2412_LEGACY=1`）
    pub mcp_settings: Option<&'a str>,
    /// 起動の行で claude へ渡す tako の MCP の設定ファイル（`worker_mcp::prepare` が決め、materialize で書いたもの。
    /// Issue #2912）。**claude だけが使う**（`--mcp-config=<path>` の 1 語）。`None` は何も足さない = その claude の
    /// 設定 dir の user scope の登録に頼る（#2912 前・`TAKO_2912_LEGACY=1`・書けなかった）
    pub mcp_config: Option<&'a str>,
    /// user 設定の MCP を止める codex の server（`worker_mcp::prepare` が決めたもの。Issue #2418）。
    /// **codex だけが使う**（`-c mcp_servers.<名>.enabled=false` + 目印 = `worker_mcp::codex_off_args`）。
    /// 空は何も足さない = user 設定を全部持ち込む（#2418 前・止めるものが無い・`TAKO_2418_LEGACY=1`）
    pub mcp_codex_off: &'a [crate::worker_mcp::CodexOff],
    /// プロファイル + アカウント解決の env 計画（展開済み）。コマンド先頭で
    /// `export K=V;` / `unset K;` として注入し、direnv が同変数を設定していても
    /// 明示指定が勝つようにする（Issue #500 / #512）
    pub env: &'a EnvPlan,
    /// 再開する会話 ID（Issue #2473）。`None` = spawn（新しい会話）。`Some` のときは**同じ組み立て**に
    /// 系統の再開の書式（`tako_core::agent_resume::resume_spec`）を足す = codex は program の直後に
    /// `resume`、末尾に `--resume <id>`（claude）/ `<id>`（codex）。ID の形は呼び出し側が
    /// `transcript::is_valid_session_id` で確かめてから渡す
    pub resume: Option<&'a str>,
}

impl Default for WorkerLaunch<'_> {
    fn default() -> Self {
        Self {
            agent: WorkerAgent::default(),
            role: "",
            model: None,
            effort: None,
            skip_permissions: false,
            allow_sandbox_bypass: false,
            remote_control: false,
            extra_args: &[],
            tako_bin: None,
            mcp_settings: None,
            mcp_config: None,
            mcp_codex_off: &[],
            env: &EMPTY_ENV_PLAN,
            resume: None,
        }
    }
}

/// worker 起動用のシェルコマンドを組み立てる。
/// claude の従来出力（`build_worker_claude_cmd`）と互換（skip_permissions /
/// extra_args 未使用時は既存文字列と一致する）
pub fn build_worker_cmd(launch: &WorkerLaunch) -> String {
    build_worker_cmd_in(launch, crate::launch_cmd::launch_dialect())
}

/// agy へ付ける effort の断片。**判断を純粋関数に置く**ので、env を読まずに
/// 新旧どちらの形も検査できる（env グローバルを触るテストは並列で競合する。#608 / #807）
pub(crate) fn agy_effort_suffix(
    effort: &str,
    dialect: crate::launch_cmd::ShellDialect,
    legacy: bool,
) -> String {
    if legacy {
        return String::new();
    }
    format!(" --effort {}", crate::launch_cmd::quote(dialect, effort))
}

/// codex の MCP stdio サーバー（`tako mcp serve`）へ親環境から引き継ぐ環境変数。
/// codex は既定で MCP 子プロセスの環境を最小構成（PATH / HOME 等）に絞るため、
/// tako の接続情報は `mcp_servers.<name>.env_vars`（引き継ぎホワイトリスト）で明示する。
/// TAKO_ORCHESTRATOR_ROLE は MCP セッションの caller_role（Issue #109 の複数 master
/// 混線対策）に使われる。
///
/// **値ではなく名前**を並べるので、ペインごとに違う値がそのまま届き、
/// トークンを設定ファイルへ書き残さない。恒久登録（#979）側の正本は
/// `crate::agent_mcp::CODEX_FORWARD_ENV` で、こちらは TAKO_TAB_ID を余分に含む
/// （同期テスト `一時注入の env_vars は恒久登録の上位集合` が包含関係を縛る）
pub(crate) const CODEX_MCP_ENV_VARS: &str =
    r#"["TAKO_SOCKET","TAKO_TOKEN","TAKO_PANE_ID","TAKO_TAB_ID","TAKO_ORCHESTRATOR_ROLE"]"#;

/// codex へ付ける MCP 一時注入の断片（**master / worker / git resolve が共有する正本**。Issue #986）。
///
/// 恒久登録（`codex mcp add` = #979）ではなく起動時の `-c` 一時注入なのは、
/// `~/.codex/config.toml` を汚さず **tako の外で起動した codex にツールを出さない**
/// ため（FR-2.3.2 と同方針）。恒久登録がある機でも `-c` が後勝ちするので、
/// 登録が古いバイナリを指していても spawn した worker は正しいブリッジへ繋がる。
///
/// `args` / `env_vars` は TOML 配列リテラルをそのまま渡すため、方言に依らず
/// シングルクオートで囲む（PowerShell のシングルクオートもリテラル文字列）。
/// **master の出力と 1 バイトも変えない**ことを `mcp 一時注入の断片は master と worker で同一`
/// が縛る
pub fn codex_mcp_args(tako_bin: &str, dialect: crate::launch_cmd::ShellDialect) -> String {
    use crate::launch_cmd as lc;
    let mut s = String::new();
    s.push_str(&format!(
        " -c {}",
        lc::quote(
            dialect,
            &format!("mcp_servers.tako.command={}", toml_quote(tako_bin))
        )
    ));
    s.push_str(r#" -c 'mcp_servers.tako.args=["mcp","serve"]'"#);
    s.push_str(&format!(
        " -c 'mcp_servers.tako.env_vars={CODEX_MCP_ENV_VARS}'"
    ));
    s
}

/// #986 の A/B 用の env。`TAKO_986_LEGACY=1` で**同一バイナリのまま**
/// 「worker には MCP を注入しない / caller_pane は env だけで解決する」旧挙動へ戻す
pub fn legacy_no_worker_mcp() -> bool {
    std::env::var("TAKO_986_LEGACY")
        .map(|v| v == "1")
        .unwrap_or(false)
}

/// #1002 の A/B 用の env。`TAKO_1002_LEGACY=1` で**同一バイナリのまま**
/// 「agy には effort を渡さない」旧挙動へ戻す
pub fn legacy_skip_agy_effort() -> bool {
    std::env::var("TAKO_1002_LEGACY")
        .map(|v| v == "1")
        .unwrap_or(false)
}

/// 方言を明示して組み立てる（#867。macOS 上から PowerShell 側の出力を検証するため）
pub fn build_worker_cmd_in(
    launch: &WorkerLaunch,
    dialect: crate::launch_cmd::ShellDialect,
) -> String {
    use crate::launch_cmd as lc;
    // env 計画をコマンド先頭で注入する。ログインシェルが direnv で同変数を
    // 設定していても、後から実行される設定 / 解除が勝つ（Issue #500 / #512）。
    // 構文はシェルの方言で変わる（#867: PowerShell に export / unset は無い）
    let mut cmd = String::new();
    for k in &launch.env.unsets {
        cmd.push_str(&lc::unset_prefix(dialect, k));
    }
    for (k, v) in &launch.env.exports {
        cmd.push_str(&lc::export_prefix(dialect, k, v));
    }
    // role は「続くエージェントへ引き継ぐ」ための前置き。POSIX はインライン前置き、
    // PowerShell は代入 + `;`（インライン前置きの構文が無い。#867 の主症状）
    cmd.push_str(&lc::inline_env_prefix(
        dialect,
        "TAKO_ORCHESTRATOR_ROLE",
        &lc::quote(dialect, launch.role),
    ));
    cmd.push_str(launch.agent.as_str());
    // 再開（#2473）。spawn と**同じ組み立て**のまま、書式の正本（resume_spec）から再開の語だけを足す。
    // codex の `resume` はサブコマンドなので program の直後（`codex resume [OPTIONS] [SESSION_ID]`）
    let resume = launch.resume.and_then(|id| {
        tako_core::agent_resume::resume_spec(launch.agent.into()).map(|spec| (spec, id))
    });
    if let Some((spec, _)) = resume {
        for head in spec.head {
            cmd.push(' ');
            cmd.push_str(head);
        }
    }
    if let Some(model) = launch.model {
        cmd.push_str(&format!(" --model {}", lc::quote(dialect, model)));
    }
    if let Some(effort) = launch.effort {
        match launch.agent {
            WorkerAgent::Claude => cmd.push_str(&format!(" --effort {effort}")),
            WorkerAgent::Codex => cmd.push_str(&format!(
                " -c model_reasoning_effort={}",
                lc::quote(dialect, effort)
            )),
            // agy にも `--effort low|medium|high` が実在する（#1002 で実測）。
            // 旧挙動（何も付けない）へは `TAKO_1002_LEGACY=1` で戻せる
            WorkerAgent::Agy => cmd.push_str(&agy_effort_suffix(
                effort,
                dialect,
                legacy_skip_agy_effort(),
            )),
        }
    }
    if launch.skip_permissions {
        match launch.agent {
            WorkerAgent::Claude | WorkerAgent::Agy => {
                cmd.push_str(" --dangerously-skip-permissions")
            }
            // codex の承認スキップはサンドボックス解除と同じフラグしか無い
            // （実測: 既定の read-only サンドボックスでは `-a never` を足しても
            // cwd 内への書き込み自体が拒否され、`-s workspace-write` でも
            // ネットワークと cwd 外への書き込みが閉じるので worker が実務で使えない）。
            // だから**サンドボックス解除の明示 opt-in が無ければ何も付けない** =
            // codex の既定（承認プロンプトが出る）で起動する。#981
            WorkerAgent::Codex => {
                if launch.allow_sandbox_bypass || super::legacy_unconditional_bypass() {
                    cmd.push_str(" --dangerously-bypass-approvals-and-sandbox")
                }
            }
        }
    }
    // Remote Control（#1068）は claude 専用。判定は呼び出し側（dispatch）が
    // `remote_control_decision` で済ませており、ここは付けるかどうかだけを見る。
    // **claude 以外では付けない**（codex は同名のフラグが無く即死する。agy の `--remote-control` は
    // プロファイルの opt-in をそこへ広げるかが未決 = #2835）
    if launch.remote_control && launch.agent == WorkerAgent::Claude {
        cmd.push(' ');
        cmd.push_str(crate::claude_remote::REMOTE_CONTROL_FLAG);
    }
    // MCP の断片（#2412 / #986 / #2418）。プロファイルの args より**前**に置く
    // （利用者が args に `--settings` / `-c mcp_servers.<名>.…` を書いていればそちらが後勝ちする）
    cmd.push_str(&worker_mcp_args(
        launch.agent,
        launch.tako_bin,
        launch.mcp_settings,
        launch.mcp_config,
        launch.mcp_codex_off,
        dialect,
    ));
    for arg in launch.extra_args {
        cmd.push(' ');
        cmd.push_str(&crate::launch_cmd::quote(dialect, arg));
    }
    // 会話 ID は末尾（claude = `--resume <id>`・codex = 位置引数 `<id>`）
    if let Some((spec, id)) = resume {
        if let Some(flag) = spec.id_flag {
            cmd.push(' ');
            cmd.push_str(flag);
        }
        cmd.push(' ');
        cmd.push_str(id);
    }
    cmd
}

/// worker の起動コマンドへ足す MCP の断片（**spawn と再開（resume）が共有する正本**。#2447）。
///
/// 再起動をまたいだ復元（`codex resume <id>` / `claude --resume <id>`）も同じ断片を載せるので、
/// GUI を起こし直しても spawn と同じ MCP で戻る（#2447 の前は復元で外れていた）。
/// 判断（何を止めるか）は `worker_mcp::prepare` の 1 実装で、ここは渡し方だけを持つ
pub fn worker_mcp_args(
    agent: WorkerAgent,
    tako_bin: Option<&str>,
    mcp_settings: Option<&str>,
    mcp_config: Option<&str>,
    mcp_codex_off: &[crate::worker_mcp::CodexOff],
    dialect: crate::launch_cmd::ShellDialect,
) -> String {
    use crate::launch_cmd as lc;
    let mut s = String::new();
    // user scope の MCP を止める（#2412）。claude だけ
    // （利用者がプロファイルの args に `--settings` を書いていれば `worker_mcp::prepare` が
    // warnings で知らせ、ここへは None が来る = 利用者の設定を消さない）
    if let (WorkerAgent::Claude, Some(path)) = (agent, mcp_settings) {
        s.push_str(&format!(" --settings {}", lc::quote(dialect, path)));
    }
    // tako の MCP を起動の行で渡す（#2912）。claude だけ。設定 dir の user scope の登録に頼ると、
    // アカウントの設定 dir（#504）に登録が無いとき tako のツールが 0 本になる。
    // **`--mcp-config=<path>` の 1 語**にする（`--mcp-config` は値を何個でも取るので、離して書くと
    // 後ろの語まで設定として読む = 実測）。同じ名前の user scope の `tako` は起きない（こちらが勝つ = 実測）
    if let (WorkerAgent::Claude, Some(path)) = (agent, mcp_config) {
        s.push(' ');
        s.push_str(&lc::quote(dialect, &format!("--mcp-config={path}")));
    }
    // MCP の一時注入（#986）。codex は `-c` で受け取れる。
    // claude は上の `--mcp-config`（#2912）+ 親 env の継承で繋がり、agy は
    // per-launch の注入手段が CLI に無い（`agy --help` に -c / --mcp-config が無い =
    // 実測 1.1.27）ので恒久登録に委ねる。詳細は `.agent/orchestrator.md`
    if let (WorkerAgent::Codex, Some(tako_bin)) = (agent, tako_bin) {
        if !legacy_no_worker_mcp() {
            s.push_str(&codex_mcp_args(tako_bin, dialect));
        }
    }
    // user 設定の MCP を止める（#2418）。codex だけ
    if agent == WorkerAgent::Codex {
        s.push_str(&crate::worker_mcp::codex_off_args(mcp_codex_off, dialect));
    }
    s
}

/// 単一引数のシェルクオート。英数と安全な記号のみなら素通し、
/// それ以外（role のコロン・agy モデル名の空白等）は single quote で囲む
/// （内部の `'` は `'\''`）
pub(crate) fn sh_quote(s: &str) -> String {
    if !s.is_empty()
        && s.chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '/' | '.' | '-' | '_'))
    {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

// --- 事前信頼（spawn 前にダイアログ自体を出さない。Issue #32 の各 CLI 対応） ---

/// 事前信頼（作業フォルダを信頼済みとして各 CLI の設定ファイルへ書く）を書き込めなかった理由（#2365）。
///
/// spawn の応答の `warnings[].detail`（`kind: trust_write_failed`）へは表示言語で、stderr の診断は
/// 日本語で同じ型から組む。以前は日本語の `String` だったので、英語表示でも `detail` だけ日本語で返った。
/// (バリアント, 言語) の網羅 match なので、バリアントを足すと日英の両方を書くまでコンパイルが通らない。
/// 日本語は #2365 より前の固定文とバイト一致。中身のエラー文（`error`）は OS / serde の文のまま
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrustWriteError {
    /// claude の設定ファイル（.claude.json）の置き場を 1 つも決められない
    ClaudeConfigPathUnknown,
    /// ホームディレクトリを特定できない（codex / agy の置き場）
    HomeUnresolved,
    /// 設定ファイル `path` を読めない
    Read { path: String, error: String },
    /// 設定ファイル `path` を JSON として解釈できない（種類と位置だけ = 中身を引用しない。#2230）
    Parse { path: String, reason: JsonReason },
    /// `path` のトップレベルがオブジェクトでない
    TopLevelNotObject { path: String },
    /// `path` の `field`（`projects` / `projects.<cwd>`）がオブジェクトでない
    FieldNotObject { path: String, field: String },
    /// `path` の `field`（`trustedWorkspaces`）が配列でない
    FieldNotArray { path: String, field: String },
    /// 置き場のディレクトリを作れない（codex / agy。旧文どおり場所は書かない）
    DirCreate(String),
    /// 置き場のディレクトリ `dir` を作れない（claude）
    DirCreateAt { dir: String, error: String },
    /// 設定を直列化できない
    Serialize(String),
    /// 一時ファイル `path` を書けない
    Write { path: String, error: String },
    /// 一時ファイルで `path` を置き換えられない
    Replace { path: String, error: String },
    /// 置き換える直前の読み直しのたびに他の書き手（claude / codex / agy 本体）が `path` を書き換えていたので、
    /// `attempts` 回組み直して書かずに諦めた（相手の書き込みを消さない。#3045）
    Contended { path: String, attempts: u32 },
}

impl TrustWriteError {
    /// 共通の書き手（[`crate::config_io::update_agent_config`]）の断りを、書き先 `path` の理由へ写す（#3045）
    pub(crate) fn from_config_write(
        path: &Path,
        e: crate::config_io::AgentConfigError<TrustWriteError>,
    ) -> Self {
        use crate::config_io::AgentConfigError as E;
        let shown = || path.display().to_string();
        match e {
            E::Edit(e) => e,
            E::Read(error) => Self::Read {
                path: shown(),
                error,
            },
            E::TmpWrite { tmp, error } => Self::Write { path: tmp, error },
            E::Rename(error) => Self::Replace {
                path: shown(),
                error,
            },
            E::Contended { attempts } => Self::Contended {
                path: shown(),
                attempts,
            },
        }
    }

    /// 表示言語を明示しての文言（#2365）
    pub fn text_in(&self, lang: Lang) -> String {
        use Lang::{En, Ja};
        match (self, lang) {
            (Self::ClaudeConfigPathUnknown, Ja) => {
                "claude の設定ファイル（.claude.json）の場所を特定できない".to_string()
            }
            (Self::ClaudeConfigPathUnknown, En) => {
                "cannot determine where claude's settings file (.claude.json) is".to_string()
            }
            (Self::HomeUnresolved, Ja) => "ホームディレクトリを特定できない".to_string(),
            (Self::HomeUnresolved, En) => "cannot determine the home directory".to_string(),
            (Self::Read { path, error }, Ja) => format!("{path} を読めない: {error}"),
            (Self::Read { path, error }, En) => format!("cannot read {path}: {error}"),
            (Self::Parse { path, reason }, Ja) => {
                format!("{path} を解釈できない: {}", reason.text_in(lang))
            }
            (Self::Parse { path, reason }, En) => {
                format!("cannot parse {path}: {}", reason.text_in(lang))
            }
            (Self::TopLevelNotObject { path }, Ja) => {
                format!("{path} のトップレベルがオブジェクトでない")
            }
            (Self::TopLevelNotObject { path }, En) => {
                format!("the top level of {path} is not an object")
            }
            (Self::FieldNotObject { path, field }, Ja) => {
                format!("{path} の {field} がオブジェクトでない")
            }
            (Self::FieldNotObject { path, field }, En) => {
                format!("{field} in {path} is not an object")
            }
            (Self::FieldNotArray { path, field }, Ja) => format!("{path} の {field} が配列でない"),
            (Self::FieldNotArray { path, field }, En) => {
                format!("{field} in {path} is not an array")
            }
            (Self::DirCreate(error), Ja) => format!("ディレクトリの作成に失敗: {error}"),
            (Self::DirCreate(error), En) => format!("failed to create the folder: {error}"),
            (Self::DirCreateAt { dir, error }, Ja) => {
                format!("{dir} のディレクトリを作れない: {error}")
            }
            (Self::DirCreateAt { dir, error }, En) => {
                format!("cannot create the folder {dir}: {error}")
            }
            (Self::Serialize(error), Ja) => format!("設定を直列化できない: {error}"),
            (Self::Serialize(error), En) => format!("cannot serialize the settings: {error}"),
            (Self::Write { path, error }, Ja) => format!("{path} を書けない: {error}"),
            (Self::Write { path, error }, En) => format!("cannot write {path}: {error}"),
            (Self::Replace { path, error }, Ja) => format!("{path} を置換できない: {error}"),
            (Self::Replace { path, error }, En) => format!("cannot replace {path}: {error}"),
            (Self::Contended { path, attempts }, Ja) => format!(
                "{path} は書き換える間に他の書き手が書き換え続けたので書かなかった（{attempts} 回試した）"
            ),
            (Self::Contended { path, attempts }, En) => format!(
                "{path} kept being rewritten by another writer while tako was updating it, \
                 so tako left it unchanged ({attempts} attempts)"
            ),
        }
    }
}

impl std::fmt::Display for TrustWriteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text_in(tako_core::i18n::lang()))
    }
}

/// エージェント種別に応じた事前信頼を書き込む。
/// いずれも best-effort: 失敗しても PromptFlow のダイアログ検出 → 承諾が
/// フォールバックするため、呼び出し側は警告ログのみで継続する
pub fn ensure_trusted(agent: WorkerAgent, cwd: &str) -> Result<bool, TrustWriteError> {
    ensure_trusted_in(agent, &EMPTY_ENV_PLAN, cwd)
}

/// 起動する worker に渡る env 計画から書き先を決める版。
/// 信頼は**起動する CLI が読む設定ファイル**へ書かないと効かない:
/// claude は config dir 配下の `.claude.json`（アカウント指定の `CLAUDE_CONFIG_DIR`。Issue #558）、
/// codex は `CODEX_HOME` の `config.toml`（プロファイルの env の `CODEX_HOME`。#2816）。
/// agy は置き場を変える手段が無いので固定パスへ書く
pub fn ensure_trusted_in(
    agent: WorkerAgent,
    env: &EnvPlan,
    cwd: &str,
) -> Result<bool, TrustWriteError> {
    match agent {
        WorkerAgent::Claude => {
            crate::claude_tui::ensure_trusted_in(env.claude_config_dir().as_deref(), cwd)
        }
        WorkerAgent::Codex => ensure_codex_trusted(env, cwd),
        WorkerAgent::Agy => ensure_agy_trusted(cwd),
    }
}

/// codex: worker が読む `config.toml` に `[projects."<cwd>"] trust_level = "trusted"` を追記する。
///
/// 置き場は worker の MCP の絞り込み（#2418）と同じ [`crate::worker_mcp::codex_home_for`]
/// （env 計画の export → 明示の unset / 検証プロセスは検証用のホーム → tako の `CODEX_HOME` → `~/.codex`）。
/// 前は `<home>/.codex/config.toml` に決め打ちしていたので、`CODEX_HOME` を立てて codex を使う
/// 利用者では codex が読まないファイルへ書いていた（#2816）
fn ensure_codex_trusted(env: &EnvPlan, cwd: &str) -> Result<bool, TrustWriteError> {
    ensure_codex_trusted_with(env, tako_core::paths::is_verification_process(), cwd)
}

/// [`ensure_codex_trusted`] の検証プロセスの判定を引数で受ける版（テストから本番の枝を通す口）。
/// 相対の `CODEX_HOME` は **worker の cwd から**読む（codex は自分の cwd から解決する。
/// tako の cwd から読むと別の場所を指す）
fn ensure_codex_trusted_with(
    env: &EnvPlan,
    verification: bool,
    cwd: &str,
) -> Result<bool, TrustWriteError> {
    let codex_home = crate::worker_mcp::codex_home_for_in(env, verification)
        .ok_or(TrustWriteError::HomeUnresolved)?;
    ensure_codex_trusted_at(
        &Path::new(cwd).join(codex_home).join("config.toml"),
        cwd,
        &AgentConfigWrite::from_env(),
    )
}

/// `w` は共通の書き手の書き方（本番は [`AgentConfigWrite::from_env`]。テストが A/B の腕と注入を渡す）
fn ensure_codex_trusted_at(
    path: &Path,
    cwd: &str,
    w: &AgentConfigWrite<'_>,
) -> Result<bool, TrustWriteError> {
    let header = format!("[projects.{}]", toml_quote(cwd));
    // codex 本体も読み書きするファイル。固有の一時ファイル・sync_all・mode の引き継ぎ・錠・
    // 置き換える直前の読み直しは共通の書き手の 1 実装（#3045）
    crate::config_io::update_agent_config_with(path, w, |content| {
        let content = content.unwrap_or_default();
        // セクションが既に存在すれば触らない（trusted ならスキップ、ユーザーが明示的に
        // untrusted にした場合も尊重する。同名テーブルの重複追記は TOML エラーになるため）
        if content.lines().any(|l| l.trim() == header) {
            return Ok(None);
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| TrustWriteError::DirCreate(e.to_string()))?;
        }
        let mut updated = content.to_string();
        if !updated.is_empty() && !updated.ends_with('\n') {
            updated.push('\n');
        }
        updated.push_str(&format!("\n{header}\ntrust_level = \"trusted\"\n"));
        Ok(Some(updated))
    })
    .map_err(|e| TrustWriteError::from_config_write(path, e))?;
    Ok(true)
}

/// TOML の basic string としてクオートする（`"` と `\` をエスケープ）
pub(crate) fn toml_quote(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// agy: `~/.gemini/antigravity-cli/settings.json` の `trustedWorkspaces` 配列に cwd を追加する
fn ensure_agy_trusted(cwd: &str) -> Result<bool, TrustWriteError> {
    let home = crate::orchestrator::agent_config_home().ok_or(TrustWriteError::HomeUnresolved)?;
    ensure_agy_trusted_at(
        &home.join(".gemini/antigravity-cli/settings.json"),
        cwd,
        &AgentConfigWrite::from_env(),
    )
}

/// `w` は共通の書き手の書き方（本番は [`AgentConfigWrite::from_env`]。テストが A/B の腕と注入を渡す）
fn ensure_agy_trusted_at(
    path: &Path,
    cwd: &str,
    w: &AgentConfigWrite<'_>,
) -> Result<bool, TrustWriteError> {
    let shown = || path.display().to_string();
    // agy 本体も読み書きするファイル。固有の一時ファイル・sync_all・mode の引き継ぎ・錠・
    // 置き換える直前の読み直しは共通の書き手の 1 実装（#3045）
    crate::config_io::update_agent_config_with(path, w, |text| {
        let mut root: serde_json::Value = match text {
            Some(s) => serde_json::from_str(s).map_err(|e| TrustWriteError::Parse {
                path: shown(),
                reason: JsonReason::of(&e),
            })?,
            None => json!({}),
        };
        let obj = root
            .as_object_mut()
            .ok_or_else(|| TrustWriteError::TopLevelNotObject { path: shown() })?;
        let list = obj
            .entry("trustedWorkspaces")
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .ok_or_else(|| TrustWriteError::FieldNotArray {
                path: shown(),
                field: "trustedWorkspaces".to_string(),
            })?;
        if list.iter().any(|v| v.as_str() == Some(cwd)) {
            return Ok(None); // 既に信頼済み（書き込み不要）
        }
        list.push(json!(cwd));
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| TrustWriteError::DirCreate(e.to_string()))?;
        }
        let serialized = serde_json::to_string_pretty(&root)
            .map_err(|e| TrustWriteError::Serialize(e.to_string()))?;
        Ok(Some(serialized))
    })
    .map_err(|e| TrustWriteError::from_config_write(path, e))?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    /// `has_agents_api` は**claude 固有の API** を指す（#984 で意味を分けた）。
    /// codex が別の構造化ソースを持つようになっても、この問いの答えは変わらない
    #[test]
    fn agents_apiはclaude固有のまま() {
        for a in WorkerAgent::ALL {
            assert_eq!(
                a.has_agents_api(),
                matches!(a, WorkerAgent::Claude),
                "{} で has_agents_api が claude 固有の意味から外れている",
                a.as_str()
            );
        }
    }

    /// 汎用の「構造化された状態を持つか」はマトリクスから引く（#982 / #984 / #1033）。
    /// 実 CLI の 3 系統は持ち、ハーネス未定のローカル LLM だけがまだ持たない
    #[test]
    fn 構造化状態の判定はマトリクスから引く() {
        assert!(WorkerAgent::Claude.has_structured_status());
        assert!(
            WorkerAgent::Codex.has_structured_status(),
            "codex は rollout JSONL の task_started / task_complete を持つ（#984 で実測）"
        );
        assert!(
            WorkerAgent::Agy.has_structured_status(),
            "agy は実況 JSONL の USER_INPUT / 終端 PLANNER_RESPONSE を持つ（#1033 で実測）"
        );
        // ローカル LLM は WorkerAgent に無い（enum の対応表は `.agent/agent-enums.md`）
        // のでマトリクス側で見る。ハーネス未定 = 一次シグナルの有無が決まらない唯一の系統
        assert!(
            !agent_support::supports(
                agent_support::Agent::Local,
                agent_support::keys::WORKER_STATUS_STRUCTURED
            ),
            "ローカル LLM はハーネス未定なので一次シグナルの有無が決まらない"
        );
    }

    /// POSIX 形式を固定するスナップショット群なので構文を明示する（#867。
    /// 既定版は動いているシェルを見るので、Windows では PowerShell を返す）
    const POSIX: crate::launch_cmd::ShellDialect = crate::launch_cmd::ShellDialect::Posix;

    use super::*;

    #[test]
    fn agent_parse_roundtrip() {
        for agent in WorkerAgent::ALL {
            assert_eq!(WorkerAgent::parse(agent.as_str()), Ok(agent));
        }
        assert_eq!(WorkerAgent::parse(" codex "), Ok(WorkerAgent::Codex));
    }

    #[test]
    fn agent_parse_rejects_unknown() {
        let err = WorkerAgent::parse("gemini").unwrap_err();
        assert!(err.contains("gemini"));
        assert!(
            err.contains("claude / codex / agy"),
            "対応一覧を含む: {err}"
        );
        assert!(WorkerAgent::parse("").is_err());
    }

    #[test]
    fn claude_cmd_matches_legacy_format() {
        // 既存 build_worker_claude_cmd とシェル解釈後に等価なコマンドになる
        // （モデル名のクオートは安全文字のみの場合省く。role は常にクオート）
        let cmd = build_worker_cmd_in(
            &WorkerLaunch {
                agent: WorkerAgent::Claude,
                role: "worker:demo",
                model: Some("claude-sonnet-5"),
                effort: Some("high"),
                ..Default::default()
            },
            POSIX,
        );
        assert_eq!(
            cmd,
            "TAKO_ORCHESTRATOR_ROLE='worker:demo' claude --model claude-sonnet-5 --effort high"
        );
    }

    #[test]
    fn codex_cmd_maps_effort_to_config_override() {
        let cmd = build_worker_cmd_in(
            &WorkerLaunch {
                agent: WorkerAgent::Codex,
                role: "worker:demo",
                model: Some("gpt-5.6-terra"),
                effort: Some("medium"),
                ..Default::default()
            },
            POSIX,
        );
        assert_eq!(
            cmd,
            "TAKO_ORCHESTRATOR_ROLE='worker:demo' codex --model gpt-5.6-terra -c model_reasoning_effort=medium"
        );
    }

    #[test]
    fn agy_cmd_passes_effort_and_quotes_model() {
        // agy のモデル名は空白・括弧入りの表示名（"Gemini 3.5 Flash (High)" 等）。
        // effort は `--effort low|medium|high`（#1002 で実測。CLI 自身が valid 値を挙げる）
        let launch = WorkerLaunch {
            agent: WorkerAgent::Agy,
            role: "worker:demo",
            model: Some("Gemini 3.5 Flash (High)"),
            effort: Some("high"),
            ..Default::default()
        };
        assert_eq!(
            build_worker_cmd_in(&launch, POSIX),
            "TAKO_ORCHESTRATOR_ROLE='worker:demo' agy --model 'Gemini 3.5 Flash (High)' --effort high"
        );
        // 語彙の正本と食い違わない（ピッカーで選べた値が起動で弾かれない）
        assert_eq!(
            WorkerAgent::Agy.effort_options(),
            ["low", "medium", "high"],
            "agy 1.1.22 の --help / 不正値エラーが挙げる値"
        );
    }

    /// #1002 の A/B。`TAKO_1002_LEGACY=1` で「agy に effort を渡さない」旧挙動へ戻せる。
    /// 判断は純粋関数なので env グローバルに触らずに新旧の両方を検査できる
    #[test]
    fn agy_effort_suffix_has_legacy_form() {
        assert_eq!(agy_effort_suffix("high", POSIX, false), " --effort high");
        assert_eq!(agy_effort_suffix("high", POSIX, true), "");
        // 値のクオートは方言の 1 本（`launch_cmd::quote`）を通る。
        // PowerShell は常に囲む形なので codex の `-c model_reasoning_effort=` と同じ見た目になる
        assert_eq!(
            agy_effort_suffix("high", crate::launch_cmd::ShellDialect::PowerShell, false),
            " --effort 'high'"
        );
    }

    #[test]
    fn skip_permissions_flag_per_agent() {
        let base = |agent| WorkerLaunch {
            agent,
            role: "worker:x",
            skip_permissions: true,
            ..Default::default()
        };
        assert!(build_worker_cmd_in(&base(WorkerAgent::Claude), POSIX)
            .ends_with("claude --dangerously-skip-permissions"));
        assert!(build_worker_cmd_in(&base(WorkerAgent::Agy), POSIX)
            .ends_with("agy --dangerously-skip-permissions"));
        // codex は「承認スキップだけ」を頼めない（同一フラグ）ので、
        // サンドボックス解除の明示 opt-in が無ければ何も付かない（#981）
        assert!(build_worker_cmd_in(&base(WorkerAgent::Codex), POSIX).ends_with("codex"));
        assert!(build_worker_cmd_in(
            &WorkerLaunch {
                allow_sandbox_bypass: true,
                ..base(WorkerAgent::Codex)
            },
            POSIX
        )
        .ends_with("codex --dangerously-bypass-approvals-and-sandbox"));
    }

    #[test]
    fn extra_args_are_quoted_and_appended() {
        let args = vec!["--search".to_string(), "has space".to_string()];
        let cmd = build_worker_cmd_in(
            &WorkerLaunch {
                agent: WorkerAgent::Codex,
                role: "worker:x",
                extra_args: &args,
                ..Default::default()
            },
            POSIX,
        );
        assert!(cmd.ends_with("codex --search 'has space'"));
    }

    /// #2912: tako の MCP を起動の行で渡す `--mcp-config=<path>` は claude だけに 1 語で付き、
    /// #2412 の `--settings` の後・プロファイルの args の前に置く（再開の会話 ID より前）
    #[test]
    fn i2912_起動の行のtakoのmcpはclaudeだけに1語で付く() {
        let args = vec!["--permission-mode".to_string(), "auto".to_string()];
        let deny = "/data/tako/worker-mcp/deny-0011.json";
        let cfg = "/data/tako/worker-mcp/tako-0022.json";
        let claude = build_worker_cmd_in(
            &WorkerLaunch {
                agent: WorkerAgent::Claude,
                role: "worker:x",
                extra_args: &args,
                mcp_settings: Some(deny),
                mcp_config: Some(cfg),
                resume: Some("e16cde37-c0e0-4126-9ef4-9c6b0bfeccc4"),
                ..Default::default()
            },
            POSIX,
        );
        assert!(
            claude.ends_with(&format!(
                "claude --settings {deny} '--mcp-config={cfg}' --permission-mode auto \
                 --resume e16cde37-c0e0-4126-9ef4-9c6b0bfeccc4"
            )),
            "{claude}"
        );
        // `--mcp-config` は値を何個でも取るので、離した `--mcp-config <path>` の形を作らない（実測）
        assert!(!claude.contains("--mcp-config "), "{claude}");
        assert!(!claude.contains("--strict-mcp-config"), "{claude}");
        // 空白を含む置き場（macOS の Application Support）も 1 語のまま。PowerShell も同じ
        let spaced = "/Users/x/Library/Application Support/tako/worker-mcp/tako-1.json";
        for dialect in [POSIX, crate::launch_cmd::ShellDialect::PowerShell] {
            let cmd = build_worker_cmd_in(
                &WorkerLaunch {
                    agent: WorkerAgent::Claude,
                    role: "worker:x",
                    mcp_config: Some(spaced),
                    ..Default::default()
                },
                dialect,
            );
            assert!(
                cmd.ends_with(&format!(" '--mcp-config={spaced}'")),
                "{dialect:?}: {cmd}"
            );
        }
        // codex（`-c` の一時注入 = #986）/ agy（手段が無い）には付けない
        for agent in [WorkerAgent::Codex, WorkerAgent::Agy] {
            let cmd = build_worker_cmd_in(
                &WorkerLaunch {
                    agent,
                    role: "worker:x",
                    tako_bin: Some("/opt/tako"),
                    mcp_config: Some(cfg),
                    ..Default::default()
                },
                POSIX,
            );
            assert!(!cmd.contains("--mcp-config"), "{agent:?}: {cmd}");
        }
        // None は 1 バイトも足さない（#2912 前・TAKO_2912_LEGACY=1・書けなかった）
        let base = WorkerLaunch {
            agent: WorkerAgent::Claude,
            role: "worker:x",
            ..Default::default()
        };
        assert_eq!(
            build_worker_cmd_in(&base, POSIX),
            "TAKO_ORCHESTRATOR_ROLE='worker:x' claude"
        );
        // 復元の口（sessions::resume_mcp_args）も同じ断片
        assert_eq!(
            worker_mcp_args(WorkerAgent::Claude, None, None, Some(cfg), &[], POSIX),
            format!(" '--mcp-config={cfg}'")
        );
    }

    /// #2412: user scope の MCP を止める設定は claude だけに付き、プロファイルの args より前に置く
    /// （利用者が args に `--settings` を書いていればそちらが後勝ちする = 利用者の設定を消さない）
    #[test]
    fn i2412_mcpの絞り込みはclaudeだけにargsより前で付く() {
        let args = vec!["--verbose".to_string()];
        let path = "/data/tako/worker-mcp/deny-0011.json";
        let claude = build_worker_cmd_in(
            &WorkerLaunch {
                agent: WorkerAgent::Claude,
                role: "worker:x",
                extra_args: &args,
                mcp_settings: Some(path),
                ..Default::default()
            },
            POSIX,
        );
        assert!(
            claude.ends_with(&format!("claude --settings {path} --verbose")),
            "{claude}"
        );
        // 空白を含む置き場（macOS の Application Support）は引用する。PowerShell も同じ
        let spaced = "/Users/x/Library/Application Support/tako/worker-mcp/deny-1.json";
        for (dialect, quoted) in [
            (POSIX, format!("'{spaced}'")),
            (
                crate::launch_cmd::ShellDialect::PowerShell,
                format!("'{spaced}'"),
            ),
        ] {
            let cmd = build_worker_cmd_in(
                &WorkerLaunch {
                    agent: WorkerAgent::Claude,
                    role: "worker:x",
                    mcp_settings: Some(spaced),
                    ..Default::default()
                },
                dialect,
            );
            assert!(cmd.ends_with(&format!("--settings {quoted}")), "{cmd}");
        }
        // codex / agy には同名のフラグが無いので付けない（付けると即死する）
        for agent in [WorkerAgent::Codex, WorkerAgent::Agy] {
            let cmd = build_worker_cmd_in(
                &WorkerLaunch {
                    agent,
                    role: "worker:x",
                    mcp_settings: Some(path),
                    ..Default::default()
                },
                POSIX,
            );
            assert!(!cmd.contains("--settings"), "{cmd}");
        }
        // None は 1 バイトも足さない（#2412 前と同じ）
        let none = build_worker_cmd_in(
            &WorkerLaunch {
                agent: WorkerAgent::Claude,
                role: "worker:x",
                ..Default::default()
            },
            POSIX,
        );
        assert_eq!(none, "TAKO_ORCHESTRATOR_ROLE='worker:x' claude");
    }

    /// #2418: user 設定の MCP を止める `-c` は codex だけに、tako の MCP の一時注入の後・
    /// プロファイルの args より前に付く（利用者の `-c` が後勝ちする）
    #[test]
    fn i2418_codexの絞り込みはtakoの注入の後でargsより前に付く() {
        use crate::worker_mcp::CodexOff;
        let args = vec!["--search".to_string()];
        let off = [CodexOff {
            name: "github".into(),
            http: false,
        }];
        let codex = build_worker_cmd_in(
            &WorkerLaunch {
                agent: WorkerAgent::Codex,
                role: "worker:x",
                extra_args: &args,
                tako_bin: Some("/x/tako"),
                mcp_codex_off: &off,
                ..Default::default()
            },
            POSIX,
        );
        let tako_at = codex.find("mcp_servers.tako.env_vars").expect(&codex);
        let off_at = codex
            .find(" -c 'mcp_servers.github.enabled=false' -c 'mcp_servers.github.command=tako-disabled'")
            .expect(&codex);
        assert!(tako_at < off_at, "{codex}");
        assert!(codex.ends_with("tako-disabled' --search"), "{codex}");
        // claude / agy には付けない（codex の -c は他系統では即死する）
        for agent in [WorkerAgent::Claude, WorkerAgent::Agy] {
            let cmd = build_worker_cmd_in(
                &WorkerLaunch {
                    agent,
                    role: "worker:x",
                    mcp_codex_off: &off,
                    ..Default::default()
                },
                POSIX,
            );
            assert!(!cmd.contains("enabled=false"), "{cmd}");
        }
        // 空は 1 バイトも足さない（#2418 前と同じ）
        let none = build_worker_cmd_in(
            &WorkerLaunch {
                agent: WorkerAgent::Codex,
                role: "worker:x",
                ..Default::default()
            },
            POSIX,
        );
        assert_eq!(none, "TAKO_ORCHESTRATOR_ROLE='worker:x' codex");
    }

    #[test]
    fn model_and_effort_omitted_when_none() {
        for agent in WorkerAgent::ALL {
            let cmd = build_worker_cmd_in(
                &WorkerLaunch {
                    agent,
                    role: "worker:x",
                    ..Default::default()
                },
                POSIX,
            );
            assert!(!cmd.contains("--model"));
            assert!(!cmd.contains("effort"));
            assert!(cmd.starts_with("TAKO_ORCHESTRATOR_ROLE='worker:x' "));
        }
    }

    /// #2473: 再開（`resume: Some(id)`）は spawn と**同じ組み立て**に、系統の再開の書式
    /// （`agent_resume::resume_spec`）だけを足す。codex の `resume` は program の直後、
    /// ID は末尾。許可・Remote Control・追加引数・env・MCP は spawn の出力のまま並ぶ
    #[test]
    fn i2473_再開は_spawn_と同じ組み立てに再開の書式だけを足す() {
        let id = "cb6d0127-b67d-44ac-b897-065b9f0678f0";
        let env = EnvPlan {
            exports: vec![("T2473".into(), "v".into())],
            unsets: vec!["CLAUDE_CONFIG_DIR".into()],
        };
        let args = ["--permission-mode".to_string(), "auto".to_string()];
        for agent in WorkerAgent::ALL {
            let launch = |resume| WorkerLaunch {
                agent,
                role: "worker:p:l",
                model: Some("m-1"),
                effort: Some("high"),
                skip_permissions: false,
                remote_control: true,
                extra_args: &args,
                tako_bin: Some("/opt/tako"),
                env: &env,
                resume,
                ..Default::default()
            };
            let spawn = build_worker_cmd_in(&launch(None), POSIX);
            let resumed = build_worker_cmd_in(&launch(Some(id)), POSIX);
            let want = match agent {
                WorkerAgent::Claude => format!("{spawn} --resume {id}"),
                WorkerAgent::Codex => {
                    let (head, tail) = spawn.split_once(" codex").unwrap();
                    format!("{head} codex resume{tail} {id}")
                }
                WorkerAgent::Agy => format!("{spawn} --conversation {id}"),
            };
            assert_eq!(resumed, want, "{agent:?}");
            assert!(resumed.contains("--permission-mode auto"), "{resumed}");
            assert!(!resumed.contains("--dangerously-"), "{resumed}");
        }
        // PowerShell の方言でも同じ形（再開の語は引用しない固定の綴り）
        let ps = crate::launch_cmd::ShellDialect::PowerShell;
        let codex = |resume| {
            build_worker_cmd_in(
                &WorkerLaunch {
                    agent: WorkerAgent::Codex,
                    role: "worker:p",
                    resume,
                    ..Default::default()
                },
                ps,
            )
        };
        assert_eq!(
            codex(Some(id)),
            format!(
                "{} {id}",
                codex(None).replacen(" codex", " codex resume", 1)
            )
        );
    }

    #[test]
    fn sh_quote_escapes_single_quotes() {
        assert_eq!(sh_quote("simple-model_1.0"), "simple-model_1.0");
        assert_eq!(sh_quote("with space"), "'with space'");
        assert_eq!(sh_quote("it's"), "'it'\\''s'");
        assert_eq!(sh_quote(""), "''");
    }

    #[test]
    fn codex_trust_appends_section_once() {
        let dir = std::env::temp_dir().join(format!("tako-codex-trust-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        std::fs::write(&path, "[tui]\ntheme = \"dark\"\n").unwrap();

        assert_eq!(
            ensure_codex_trusted_at(&path, "/work/proj", &AgentConfigWrite::from_env()),
            Ok(true)
        );
        let content = std::fs::read_to_string(&path).unwrap();
        assert!(content.contains("[tui]"), "既存セクションを保持");
        assert!(content.contains("[projects.\"/work/proj\"]"));
        assert!(content.contains("trust_level = \"trusted\""));

        // 冪等（重複追記しない = TOML の同名テーブル再定義エラーを起こさない）
        assert_eq!(
            ensure_codex_trusted_at(&path, "/work/proj", &AgentConfigWrite::from_env()),
            Ok(true)
        );
        let content2 = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            content2.matches("[projects.\"/work/proj\"]").count(),
            1,
            "セクションは 1 回だけ"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    // POSIX の mode ビットで「読めるが書けない」ディレクトリを作るので unix 限定。
    // Windows で同じ状態を作るには ACL が要る（別物なので同じテストにはできない）。
    // **cfg を付け忘れると `tako-control` のテストバイナリが Windows でコンパイルできず、
    // スイート全体が 1 件も走らなくなる**（作法 11。#1063 の実機検証で踏んだ）
    #[cfg(unix)]
    #[test]
    fn 事前信頼が書けないときは分類済みの理由と次の一手が出る() {
        // #983 の受け入れ条件 1（書き込み不能な設定ディレクトリ）。
        // **実際に権限を落としたディレクトリ**へ本番の書き込み関数を通す。
        // 実 HOME は触らない（`ensure_trusted_in` は旧 `~/.claude.json` も書くため、
        // 経路ごと通すとユーザーの実ファイルへ書いてしまう）
        use crate::orchestrator::agent_cli::{AgentCliError, AgentCliProblem};
        use std::os::unix::fs::PermissionsExt;
        use tako_core::i18n::Lang;

        let dir = std::env::temp_dir().join(format!("tako-983-trust-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // 書き込みだけ落とす（読み・実行は残す = 「設定は読めるが書けない」状態）
        let mut perms = std::fs::metadata(&dir).unwrap().permissions();
        perms.set_mode(0o500);
        std::fs::set_permissions(&dir, perms).unwrap();

        let result = ensure_codex_trusted_at(
            &dir.join("config.toml"),
            "/work/proj",
            &AgentConfigWrite::from_env(),
        );

        // 判定の前に権限を戻す（失敗しても後始末が残らないように）
        let mut perms = std::fs::metadata(&dir).unwrap().permissions();
        perms.set_mode(0o700);
        let _ = std::fs::set_permissions(&dir, perms);
        let _ = std::fs::remove_dir_all(&dir);

        let raw = result.expect_err("書き込めないディレクトリでは失敗する");
        assert!(!raw.text_in(Lang::Ja).is_empty(), "生の詳細が残ること");

        // 呼び出し側（spawn）はこれを分類済みの警告へ変換する
        let msg = AgentCliError {
            agent: WorkerAgent::Codex,
            problem: AgentCliProblem::TrustWriteFailed,
        }
        .message_in(Lang::Ja);
        assert!(msg.contains("codex"), "どの CLI の話か: {msg}");
        assert!(msg.contains("次の一手"), "次の一手が要る: {msg}");
        assert!(
            msg.contains("ダイアログ"),
            "致命でないこと（tako が承諾する）が分かること: {msg}"
        );
    }

    #[test]
    fn codex_trust_creates_file_when_missing() {
        let dir = std::env::temp_dir().join(format!("tako-codex-trust-new-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("config.toml");
        assert_eq!(
            ensure_codex_trusted_at(&path, "/fresh", &AgentConfigWrite::from_env()),
            Ok(true)
        );
        let content = std::fs::read_to_string(&path).unwrap();
        assert!(content.contains("[projects.\"/fresh\"]"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #2816: worker に渡る env 計画（プロファイルの `env:`）が `CODEX_HOME` を決めていれば、信頼は
    /// その `config.toml` へ書く。tako 自身の `CODEX_HOME` より計画が勝つ（worker の codex は計画の env で
    /// 起動する）。前は `<home>/.codex/config.toml` に決め打ちしていたので、codex が読まないファイルへ書いていた
    #[test]
    fn issue2816_codexの信頼はworkerの計画のcodex_homeへ書く() {
        if tako_core::run_alone!(issue2816_codexの信頼はworkerの計画のcodex_homeへ書く) {
            return;
        }
        let scratch = tako_core::test_residue::ScratchDir::new("codex-trust-plan-2816");
        let home = scratch.path().join("home");
        let _home = crate::test_home::HomeGuard::set(&home);
        let process = scratch.path().join("process-codex");
        crate::test_home::set_codex_home(Some(process.as_os_str()));
        let planned = scratch.path().join("profile-codex");
        // 別の信頼の項目と設定が既にある config.toml へ足す（消さない・重ねない）
        std::fs::create_dir_all(&planned).unwrap();
        std::fs::write(
            planned.join("config.toml"),
            "model = \"m\"\n\n[projects.\"/other\"]\ntrust_level = \"trusted\"\n",
        )
        .unwrap();
        let plan = EnvPlan {
            exports: vec![("CODEX_HOME".into(), planned.display().to_string())],
            unsets: vec![],
        };

        // spawn / handoff / git resolve が通る公開の口
        assert_eq!(
            ensure_trusted_in(WorkerAgent::Codex, &plan, "/work/proj"),
            Ok(true)
        );
        let written = std::fs::read_to_string(planned.join("config.toml")).unwrap();
        assert!(
            written.contains("[projects.\"/work/proj\"]\ntrust_level = \"trusted\""),
            "計画の CODEX_HOME の config.toml に書く: {written}"
        );
        assert!(
            written.starts_with("model = \"m\"\n"),
            "既存の設定を保つ: {written}"
        );
        assert_eq!(
            written.matches("[projects.\"/other\"]").count(),
            1,
            "{written}"
        );
        // 2 回目は重ねない
        assert_eq!(
            ensure_trusted_in(WorkerAgent::Codex, &plan, "/work/proj"),
            Ok(true)
        );
        assert_eq!(
            std::fs::read_to_string(planned.join("config.toml")).unwrap(),
            written
        );
        for other in [
            process.join("config.toml"),
            home.join(".codex").join("config.toml"),
            crate::orchestrator::agent_config_home()
                .unwrap()
                .join(".codex")
                .join("config.toml"),
        ] {
            assert!(!other.exists(), "計画以外の置き場へ書かない: {other:?}");
        }
        // 本番の枝（検証プロセスでない = tako の CODEX_HOME を読む）でも計画が勝つ
        assert_eq!(
            ensure_codex_trusted_with(&plan, false, "/work/prod"),
            Ok(true)
        );
        let written = std::fs::read_to_string(planned.join("config.toml")).unwrap();
        assert!(written.contains("[projects.\"/work/prod\"]"), "{written}");
        assert!(
            !process.join("config.toml").exists(),
            "tako の CODEX_HOME へ書かない"
        );
        // 計画の値が空・空白だけなら決めていないと読み、tako の CODEX_HOME へ倒す（#2798 の読み方）
        for (i, blank) in ["", " \t "].into_iter().enumerate() {
            let plan = EnvPlan {
                exports: vec![("CODEX_HOME".into(), blank.into())],
                unsets: vec![],
            };
            let cwd = format!("/work/blank{i}");
            assert_eq!(ensure_codex_trusted_with(&plan, false, &cwd), Ok(true));
            let written = std::fs::read_to_string(process.join("config.toml")).unwrap();
            assert!(
                written.contains(&format!("[projects.\"{cwd}\"]")),
                "{blank:?}: {written}"
            );
        }
    }

    /// #2816: 計画が `CODEX_HOME` を決めていなければ tako の `CODEX_HOME`（解決の正本 `codex_home`）の
    /// `config.toml` へ書く。未設定・空・空白だけは**修正前と同じ** `<home>/.codex/config.toml`。
    /// 相対の値は worker の cwd から読む（codex は自分の cwd から解決する）。
    /// テストのプロセスは検証プロセス（本物の `CODEX_HOME` を読まない）なので、本番の枝は
    /// 判定を引数で受ける `ensure_codex_trusted_with(…, false, …)` で通す
    #[test]
    fn issue2816_codexの信頼はtakoのcodex_homeへ書き空なら修正前と同じ() {
        if tako_core::run_alone!(issue2816_codexの信頼はtakoのcodex_homeへ書き空なら修正前と同じ)
        {
            return;
        }
        let scratch = tako_core::test_residue::ScratchDir::new("codex-trust-env-2816");
        let home = scratch.path().join("home");
        let _home = crate::test_home::HomeGuard::set(&home);
        let cwd = scratch.path().join("work");
        std::fs::create_dir_all(&cwd).unwrap();
        let cwd_text = cwd.display().to_string();
        let header = format!("[projects.{}]", toml_quote(&cwd_text));
        // 修正前の書き先（`orchestrator::home_dir()` の `.codex/config.toml`）
        let before_fix = home.join(".codex").join("config.toml");
        for (label, value, dir) in crate::test_home::codex_home_cases(&home, scratch.path()) {
            crate::test_home::set_codex_home(value.as_deref());
            let want = cwd.join(&dir).join("config.toml");
            let _ = std::fs::remove_file(&want);
            let _ = std::fs::remove_file(&before_fix);
            assert_eq!(
                ensure_codex_trusted_with(&EMPTY_ENV_PLAN, false, &cwd_text),
                Ok(true),
                "{label}"
            );
            let written = std::fs::read_to_string(&want)
                .unwrap_or_else(|e| panic!("{label}: {want:?} に書くはず: {e}"));
            assert!(written.contains(&header), "{label}: {written}");
            if value
                .as_deref()
                .is_none_or(|v| v.to_string_lossy().trim().is_empty())
            {
                assert_eq!(want, before_fix, "{label}: 修正前と同じ書き先");
            } else {
                assert!(
                    !before_fix.exists(),
                    "{label}: 空でない CODEX_HOME では <home>/.codex へ書かない"
                );
            }
        }
    }

    #[test]
    fn agy_trust_appends_to_workspaces() {
        let dir = std::env::temp_dir().join(format!("tako-agy-trust-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        std::fs::write(
            &path,
            r#"{"enableTelemetry":false,"trustedWorkspaces":["/existing"]}"#,
        )
        .unwrap();

        assert_eq!(
            ensure_agy_trusted_at(&path, "/new/proj", &AgentConfigWrite::from_env()),
            Ok(true)
        );
        let root: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(root["enableTelemetry"], false, "無関係キーを保持");
        let list: Vec<&str> = root["trustedWorkspaces"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v.as_str())
            .collect();
        assert_eq!(list, vec!["/existing", "/new/proj"]);

        // 冪等
        assert_eq!(
            ensure_agy_trusted_at(&path, "/new/proj", &AgentConfigWrite::from_env()),
            Ok(true)
        );
        let root2: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(root2["trustedWorkspaces"].as_array().unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn agy_trust_creates_file_when_missing() {
        let dir = std::env::temp_dir().join(format!("tako-agy-trust-new-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("settings.json");
        assert_eq!(
            ensure_agy_trusted_at(&path, "/fresh", &AgentConfigWrite::from_env()),
            Ok(true)
        );
        let root: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(root["trustedWorkspaces"][0], "/fresh");
        let _ = std::fs::remove_dir_all(&dir);
    }

    // --- #3045: codex / agy の事前信頼は共通の書き手（config_io::update_agent_config）を通る ---

    /// 砂場の codex の `config.toml` と agy の `settings.json`（中身・mode を置く。`None` は置かない）
    #[cfg(unix)]
    fn issue3045_place(
        dir: &tako_core::test_residue::ScratchDir,
        mode: Option<u32>,
    ) -> [std::path::PathBuf; 2] {
        use crate::config_io::agent_config_testing::assert_sandboxed;
        use std::os::unix::fs::PermissionsExt;
        let codex = dir.join("codex/config.toml");
        let agy = dir.join("agy/settings.json");
        for (path, body) in [(&codex, "[tui]\ntheme = \"dark\"\n"), (&agy, "{}")] {
            assert_sandboxed(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            if let Some(mode) = mode {
                std::fs::write(path, body).unwrap();
                std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
            }
        }
        [codex, agy]
    }

    #[cfg(unix)]
    fn issue3045_mode(path: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    /// 受け入れ条件 3: 0600 の codex `config.toml` / agy `settings.json` は信頼を書いても 0600 のまま。
    /// 元が無いときは 0600 で作る。腕は env（`TAKO_3045_LEGACY=1` で修正前 = umask の 0644 になりここが落ちる）
    #[cfg(unix)]
    #[test]
    fn issue3045_codexとagyの0600の設定ファイルは信頼を書いても広がらない() {
        let w = AgentConfigWrite::from_env();
        let dir = tako_core::test_residue::ScratchDir::new("issue3045-codex-agy-mode");
        let [codex, agy] = issue3045_place(&dir, Some(0o600));
        assert_eq!(ensure_codex_trusted_at(&codex, "/work/proj", &w), Ok(true));
        assert_eq!(ensure_agy_trusted_at(&agy, "/work/proj", &w), Ok(true));
        for path in [&codex, &agy] {
            let mode = issue3045_mode(path);
            assert_eq!(
                mode,
                0o600,
                "{}: 0600 の設定ファイルが信頼の書き込みで {mode:o} へ広がった",
                path.display()
            );
        }
        let content = std::fs::read_to_string(&codex).unwrap();
        assert!(content.contains("[tui]") && content.contains("trust_level = \"trusted\""));

        let fresh = tako_core::test_residue::ScratchDir::new("issue3045-codex-agy-fresh");
        let [codex, agy] = issue3045_place(&fresh, None);
        assert_eq!(ensure_codex_trusted_at(&codex, "/fresh", &w), Ok(true));
        assert_eq!(ensure_agy_trusted_at(&agy, "/fresh", &w), Ok(true));
        for path in [&codex, &agy] {
            let mode = issue3045_mode(path);
            assert_eq!(
                mode,
                0o600,
                "{}: 無いところへ作った設定ファイルが {mode:o}",
                path.display()
            );
        }
    }

    /// 番犬自身の検査: 修正前の腕は `std::fs::write` の形（umask しだい。手元と CI は 0644）で置き換えて広げる
    #[cfg(unix)]
    #[test]
    fn issue3045_修正前の腕は0600の設定ファイルをumaskの形へ広げる() {
        let legacy = AgentConfigWrite {
            legacy: true,
            ..AgentConfigWrite::default()
        };
        let dir = tako_core::test_residue::ScratchDir::new("issue3045-codex-agy-mode-legacy");
        // 修正前の書き方で新しく作ったファイルの mode（= umask の形）
        let probe = dir.join("probe");
        crate::config_io::agent_config_testing::assert_sandboxed(&probe);
        std::fs::write(&probe, "").unwrap();
        let umask_mode = issue3045_mode(&probe);
        let [codex, agy] = issue3045_place(&dir, Some(0o600));
        assert_eq!(
            ensure_codex_trusted_at(&codex, "/work/proj", &legacy),
            Ok(true)
        );
        assert_eq!(ensure_agy_trusted_at(&agy, "/work/proj", &legacy), Ok(true));
        for path in [&codex, &agy] {
            assert_eq!(
                issue3045_mode(path),
                umask_mode,
                "{}: 修正前の腕なのに元の mode を保った",
                path.display()
            );
        }
    }

    /// 受け入れ条件 4: 既に信頼済みなら codex / agy の設定ファイルを置き換えない（時刻が変わらない）
    #[test]
    fn issue3045_既に信頼済みならcodexとagyの設定ファイルを置き換えない() {
        use crate::config_io::agent_config_testing::{assert_no_tmp, assert_sandboxed};
        let dir = tako_core::test_residue::ScratchDir::new("issue3045-codex-agy-untouched");
        let codex = dir.join("config.toml");
        let agy = dir.join("settings.json");
        for path in [&codex, &agy] {
            assert_sandboxed(path);
        }
        std::fs::write(&codex, "[projects.\"/done\"]\ntrust_level = \"trusted\"\n").unwrap();
        std::fs::write(&agy, r#"{"trustedWorkspaces":["/done"]}"#).unwrap();
        let past =
            std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
        for path in [&codex, &agy] {
            std::fs::File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(past)
                .unwrap();
        }
        let w = AgentConfigWrite::from_env();
        assert_eq!(ensure_codex_trusted_at(&codex, "/done", &w), Ok(true));
        assert_eq!(ensure_agy_trusted_at(&agy, "/done", &w), Ok(true));
        for path in [&codex, &agy] {
            assert_eq!(
                std::fs::metadata(path).unwrap().modified().unwrap(),
                past,
                "{}: 既に信頼済みなのに置き換えた",
                path.display()
            );
        }
        assert_no_tmp(&dir);
    }

    /// #1068: worker の `--remote-control` は claude だけ・opt-in だけ
    #[test]
    fn worker_のremote_controlはclaude限定のoptin() {
        let plan = EnvPlan::default();
        for agent in [WorkerAgent::Claude, WorkerAgent::Codex, WorkerAgent::Agy] {
            for opt_in in [false, true] {
                let cmd = build_worker_cmd_in(
                    &WorkerLaunch {
                        agent,
                        role: "worker:p",
                        remote_control: opt_in,
                        env: &plan,
                        ..Default::default()
                    },
                    crate::launch_cmd::ShellDialect::Posix,
                );
                let expected = opt_in && agent == WorkerAgent::Claude;
                assert_eq!(
                    cmd.contains("--remote-control"),
                    expected,
                    "{}: opt_in={opt_in} で contains={expected} を期待: {cmd}",
                    agent.as_str()
                );
            }
        }
    }

    /// 既定（opt-in なし）の worker 起動コマンドは**従来と 1 バイトも変わらない**
    #[test]
    fn remote_control無しのworkerコマンドは従来と同一() {
        let plan = EnvPlan::default();
        let cmd = build_worker_cmd_in(
            &WorkerLaunch {
                agent: WorkerAgent::Claude,
                role: "worker:proj",
                model: Some("opus"),
                effort: Some("max"),
                env: &plan,
                ..Default::default()
            },
            crate::launch_cmd::ShellDialect::Posix,
        );
        assert_eq!(
            cmd,
            "TAKO_ORCHESTRATOR_ROLE='worker:proj' claude --model opus --effort max"
        );
    }

    /// 追加引数（`worker_agents.<agent>.args`）より前に付く = 引数の並びが安定する
    #[test]
    fn remote_controlは追加引数より前に付く() {
        let plan = EnvPlan::default();
        let extra = vec!["--search".to_string()];
        let cmd = build_worker_cmd_in(
            &WorkerLaunch {
                agent: WorkerAgent::Claude,
                role: "w",
                remote_control: true,
                extra_args: &extra,
                env: &plan,
                ..Default::default()
            },
            crate::launch_cmd::ShellDialect::Posix,
        );
        let rc = cmd.find("--remote-control").expect("付いていない");
        let ex = cmd.find("--search").expect("付いていない");
        assert!(rc < ex, "並びが不安定: {cmd}");
    }

    #[test]
    fn build_worker_cmd_includes_env_export() {
        let env = EnvPlan {
            exports: vec![
                (
                    "CLAUDE_CONFIG_DIR".to_string(),
                    "/home/test/.claude-univ".to_string(),
                ),
                ("MY_VAR".to_string(), "hello world".to_string()),
            ],
            unsets: Vec::new(),
        };
        let cmd = build_worker_cmd_in(
            &WorkerLaunch {
                agent: WorkerAgent::Claude,
                role: "worker:test",
                env: &env,
                ..Default::default()
            },
            POSIX,
        );
        assert!(cmd.starts_with("export "), "env export が先頭にある: {cmd}");
        assert!(
            cmd.contains("CLAUDE_CONFIG_DIR="),
            "config dir が含まれる: {cmd}"
        );
        assert!(cmd.contains("MY_VAR="), "任意変数が含まれる: {cmd}");
        assert!(cmd.contains("claude"), "agent コマンドが含まれる: {cmd}");
    }

    /// #512: inherit アカウントは `unset CLAUDE_CONFIG_DIR;` を前置する。
    /// export では既定パスでも Keychain のエントリが分かれてしまうため、
    /// direnv が設定してくる値を消す唯一の手段が unset
    #[test]
    fn build_worker_cmd_unsets_env() {
        let env = EnvPlan {
            exports: vec![("MY_VAR".to_string(), "keep".to_string())],
            unsets: vec!["CLAUDE_CONFIG_DIR".to_string()],
        };
        let cmd = build_worker_cmd_in(
            &WorkerLaunch {
                agent: WorkerAgent::Claude,
                role: "worker:test",
                env: &env,
                ..Default::default()
            },
            POSIX,
        );
        assert!(
            cmd.starts_with("unset CLAUDE_CONFIG_DIR; "),
            "unset がコマンド先頭にある: {cmd}"
        );
        assert!(
            !cmd.contains("export CLAUDE_CONFIG_DIR="),
            "export と併存しない: {cmd}"
        );
        assert!(cmd.contains("export MY_VAR="), "他の env は残る: {cmd}");
    }

    #[test]
    fn build_worker_cmd_empty_env_is_backward_compatible() {
        let cmd = build_worker_cmd_in(
            &WorkerLaunch {
                agent: WorkerAgent::Claude,
                role: "worker:test",
                effort: Some("max"),
                ..Default::default()
            },
            POSIX,
        );
        assert!(
            cmd.starts_with("TAKO_ORCHESTRATOR_ROLE="),
            "env なしなら従来と同じ形式: {cmd}"
        );
        assert!(!cmd.contains("export "), "export は入らない: {cmd}");
    }

    #[test]
    fn build_worker_cmd_env_works_for_codex() {
        let env = EnvPlan {
            exports: vec![("ANTHROPIC_API_KEY".to_string(), "sk-test".to_string())],
            unsets: Vec::new(),
        };
        let cmd = build_worker_cmd_in(
            &WorkerLaunch {
                agent: WorkerAgent::Codex,
                role: "worker:test",
                env: &env,
                ..Default::default()
            },
            POSIX,
        );
        assert!(
            cmd.contains("export ANTHROPIC_API_KEY="),
            "codex にも env export: {cmd}"
        );
        assert!(cmd.contains("codex"), "codex コマンド: {cmd}");
    }

    // ---- Issue #986: worker への MCP 一時注入 ----

    /// 受け入れ条件 1: codex worker の起動コマンドに master と同じ
    /// `-c mcp_servers.tako.*` が 3 つとも付く
    #[test]
    fn i986_codex_workerに_mcp_の一時注入が付く() {
        let cmd = build_worker_cmd_in(
            &WorkerLaunch {
                agent: WorkerAgent::Codex,
                role: "worker:demo",
                tako_bin: Some("/usr/local/bin/tako"),
                ..Default::default()
            },
            POSIX,
        );
        assert!(
            cmd.contains(r#"-c 'mcp_servers.tako.command="/usr/local/bin/tako"'"#),
            "command: {cmd}"
        );
        assert!(
            cmd.contains(r#"-c 'mcp_servers.tako.args=["mcp","serve"]'"#),
            "args: {cmd}"
        );
        assert!(
            cmd.contains(r#"-c 'mcp_servers.tako.env_vars=["TAKO_SOCKET","TAKO_TOKEN","TAKO_PANE_ID","TAKO_TAB_ID","TAKO_ORCHESTRATOR_ROLE"]'"#),
            "env_vars: {cmd}"
        );
        // extra_args より前（ユーザー指定の引数を最後に残す）
        let cmd = build_worker_cmd_in(
            &WorkerLaunch {
                agent: WorkerAgent::Codex,
                role: "worker:demo",
                tako_bin: Some("/usr/local/bin/tako"),
                extra_args: &["--search".to_string()],
                ..Default::default()
            },
            POSIX,
        );
        assert!(
            cmd.find("mcp_servers.tako.env_vars") < cmd.find("--search"),
            "MCP 注入は extra_args より前: {cmd}"
        );
    }

    /// 受け入れ条件 3: claude / agy の出力は 1 バイトも変わらない
    /// （claude は `-c` を解釈しない・agy は per-launch の注入手段が CLI に無い）
    #[test]
    fn i986_claude_と_agy_の起動コマンドは変わらない() {
        for agent in [WorkerAgent::Claude, WorkerAgent::Agy] {
            let without = build_worker_cmd_in(
                &WorkerLaunch {
                    agent,
                    role: "worker:demo",
                    ..Default::default()
                },
                POSIX,
            );
            let with = build_worker_cmd_in(
                &WorkerLaunch {
                    agent,
                    role: "worker:demo",
                    tako_bin: Some("/usr/local/bin/tako"),
                    ..Default::default()
                },
                POSIX,
            );
            assert_eq!(
                without,
                with,
                "{} で tako_bin が出力を変えた",
                agent.as_str()
            );
            assert!(
                !with.contains("mcp_servers"),
                "{} に MCP 注入が漏れている: {with}",
                agent.as_str()
            );
        }
    }

    /// `tako_bin` を渡さない呼び出し側（claude 用の互換ラッパー等）は
    /// codex でも MCP 引数を足さない = 「配線しない」を明示できる
    #[test]
    fn i986_tako_bin_なしなら_mcp_引数は付かない() {
        let cmd = build_worker_cmd_in(
            &WorkerLaunch {
                agent: WorkerAgent::Codex,
                role: "worker:demo",
                tako_bin: None,
                ..Default::default()
            },
            POSIX,
        );
        assert!(!cmd.contains("mcp_servers"), "{cmd}");
    }

    /// A/B: `TAKO_986_LEGACY=1` 相当（純粋関数側で旧挙動を再現できること）。
    /// env を読む経路は `legacy_no_worker_mcp()` の 1 箇所しか無いので、
    /// ここでは「注入の断片が master と同一」を縛って片方だけ古くなる形を落とす
    #[test]
    fn i986_mcp一時注入の断片は_master_と_worker_で同一() {
        let bin = "/Applications/tako.app/Contents/MacOS/tako";
        for dialect in [POSIX, crate::launch_cmd::ShellDialect::PowerShell] {
            let fragment = codex_mcp_args(bin, dialect);
            let worker = build_worker_cmd_in(
                &WorkerLaunch {
                    agent: WorkerAgent::Codex,
                    role: "worker:demo",
                    tako_bin: Some(bin),
                    ..Default::default()
                },
                dialect,
            );
            assert!(worker.contains(&fragment), "worker: {worker}");
            let profile = crate::orchestrator::Profile {
                master_agent: Some("codex".into()),
                ..Default::default()
            };
            let master = crate::orchestrator::build_master_cmd_in(
                "master:demo",
                &profile,
                std::path::Path::new("/tmp/prompt.md"),
                bin,
                dialect,
            )
            .expect("master コマンドが組める");
            assert!(master.contains(&fragment), "master: {master}");
        }
    }

    /// 一時注入（#986）の `env_vars` は恒久登録（#979）の転送リストを**含む**。
    /// 2 つのリストが別々に育って「一時注入だけ足りない」形にならないよう縛る
    #[test]
    fn i986_一時注入の_env_vars_は恒久登録の上位集合() {
        for name in crate::agent_mcp::CODEX_FORWARD_ENV {
            assert!(
                CODEX_MCP_ENV_VARS.contains(&format!("\"{name}\"")),
                "{name} が一時注入の env_vars に無い: {CODEX_MCP_ENV_VARS}"
            );
        }
    }
}
