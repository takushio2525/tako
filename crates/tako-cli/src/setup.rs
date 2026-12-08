//! `tako setup` — 検出 + 対話の自動セットアップコマンド。
//!
//! エージェント CLI（claude / codex / agy）の検出・プラン解決 →
//! 依存ツールチェック → MCP 登録 → 指示・profile・リソース生成 → 対話エージェント起動、
//! の一連のフローを提供する。対話 agent は既定で起動し、--yes / 非 TTY 時のみスキップ。
//! IPC 不要で、tako アプリ未起動でも動作する。
//!
//! config.yaml のスキーマと setup changelog は `tako_control::setup` にある
//! （MCP `tako_setup_changes` と共有。二重実装を作らない）。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use tako_control::config_share::env::ShareEnvironment;
use tako_control::setup::{
    compare_instruction_coverage, load_config, pending_changes, resolve_setup_value, ChangeKind,
    InstructionCoverage, ResolvedSetupValue, RunningPhase, SetupAnswers, SetupChange, SetupPlan,
    SetupValueSource, CHANGES_YAML, INSTRUCTIONS_DEFAULT, RECOMMENDED_SECTIONS,
};
use tako_control::setup_bootstrap::{self, InstallOptions, Step};
use tako_core::platform::agent_install::AgentKind;
// 依存表と導入の実行は `tako_control::setup_deps` が正本（#1057）。
// CLI・MCP・`--review` が同じ実装を通るので「UI からしか到達できない経路」を作らない
use tako_control::setup_deps::{self, DepInstallOptions};
// 詰まった段を「人へ残る作業」として脇に置く判断と文面の正本（#1501）。
// CLI はここへ積んで、まとめて表示するだけ
use tako_control::setup_remaining::{self, Remaining, RemainingKind};
// シェル統合（OSC 7 / 133・cwd 追従・入力予測）を配置する段の正本（#1504）。
// 配置が要るかの判断・表示・「残り」はすべて向こう側で、ここは呼んで出すだけ
use tako_control::shell_integration as setup_shell_integration;

// --- バイナリ埋め込みリソース ---
// 推奨ルールのセクションと既定指示ファイルは tako_control::setup が正
// （項目レベル比較 Issue #322 と共有。二重埋め込みを作らない）

// 正本は tako-control 側に一元化（#516）
use tako_control::setup::SYSTEM_PROMPT;
const CONFIG_DEFAULT: &str = include_str!("../../../resources/setup/templates/config-default.yaml");

pub fn load_answers(input: Option<&str>) -> Result<SetupAnswers, String> {
    load_answers_from(input, &mut std::io::stdin())
}

/// [`load_answers`] の本体（標準入力を引数で受ける = 単体テストが stdin の経路を通せる）。
///
/// 読み元は**バイト列のまま**読み、符号化の判定と復号は `SetupAnswers::from_bytes` の 1 実装に任せる
/// （#2789）。`read_to_string` で読むと、Windows PowerShell 5.1 の `Out-File` の既定（BOM 付きの UTF-16LE）は
/// 読み取りの段で「UTF-8 でない」と断られ、`-Encoding utf8`（BOM 付きの UTF-8）は BOM が残って
/// JSON の解析が 1 文字目で落ちていた
fn load_answers_from(
    input: Option<&str>,
    stdin: &mut dyn std::io::Read,
) -> Result<SetupAnswers, String> {
    use tako_control::setup::AnswersSource;
    let Some(input) = input else {
        return Ok(SetupAnswers::default());
    };
    if input == "-" {
        let mut bytes = Vec::new();
        stdin
            .read_to_end(&mut bytes)
            .map_err(|e| format!("setup answers の標準入力読み取りに失敗: {e}"))?;
        SetupAnswers::from_bytes(&bytes, &AnswersSource::Stdin)
    } else if let Some(path) = input.strip_prefix('@') {
        let bytes = std::fs::read(path)
            .map_err(|e| format!("setup answers ファイルの読み取りに失敗 ({path}): {e}"))?;
        SetupAnswers::from_bytes(&bytes, &AnswersSource::File(path.to_string()))
    } else {
        SetupAnswers::from_bytes(input.as_bytes(), &AnswersSource::Arg)
    }
}

// --- パスユーティリティ ---

/// ホーム解決の入口は [`tako_core::paths::home_dir`]（#870）。ここで
/// `HOME` / `USERPROFILE` を読み直すと、同じ意味論が 2 箇所になって片方だけ直る。
/// 相対パスを弾くのはこの経路の追加条件（agent の設定ファイルを相対で組まない）
fn home_dir() -> Option<PathBuf> {
    tako_core::paths::home_dir().filter(|p| p.is_absolute())
}

/// setup の生成物の置き場。**正本は [`tako_control::setup::setup_dir`]**（#1019）。
///
/// ここで `~/Library/Application Support/tako/setup` を直書きしていたのが Issue #1019 で、
/// Windows では存在しない形の場所へ書き、`TAKO_DATA_DIR` での隔離も効かなかった
fn setup_dir() -> Result<PathBuf, String> {
    tako_control::setup::setup_dir()
}

fn instruction_path(agent: SetupAgent) -> Option<PathBuf> {
    let home = home_dir()?;
    Some(match agent {
        SetupAgent::Claude => home.join(".claude/CLAUDE.md"),
        // 空・空白だけの `CODEX_HOME` は未設定と同じ = `~/.codex`（#2798。前は作業 dir の AGENTS.md へ
        // 書いていた）。解決の正本は codex_session。ここに来た時点でホームは絶対パス
        SetupAgent::Codex => tako_control::codex_session::codex_home()?.join("AGENTS.md"),
        SetupAgent::Agy => home.join(".gemini/GEMINI.md"),
    })
}

fn display_home_relative(path: &Path) -> String {
    // `~` 短縮の正本は tako_core::paths::shorten_home（#893）
    tako_core::paths::shorten_home(&path.to_string_lossy())
}

// --- 環境チェック ---

/// 実行ファイルの探索は抽象境界 B16（[`tako_core::platform::exe`]）に委ねる。
///
/// ここで `$SHELL -l -c "command -v"` を直書きすると Windows では**必ず失敗**する（#525）。
/// macOS 側の解決手順（ログインシェル経由 = `.app` の痩せた PATH でも Homebrew を引ける）は
/// 境界の内側にそのまま移してあるので、macOS の挙動は変わらない
///
/// 探索（unix はログインシェルの `command -v`）は上限つき（#1533）。打ち切ったら
/// **無言にしない**: `command_output` と同じ 1 行（`[確認できません] …`）を出す
/// （dispatch はこの行を `probe::parse_notices` で拾って応答 JSON へ載せる）
fn find_command(name: &str) -> tako_core::platform::exe::BoundedFind {
    let found = tako_core::platform::exe::find_bounded(name);
    if let Some(notice) = &found.timeout {
        eprintln!("  {notice}");
    }
    found
}

/// setup を進行できるエージェント CLI。agy はオーケストレーターでは worker 専用だが、
/// `--review` の対話エージェントとしては利用できる。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SetupAgent {
    Claude,
    Codex,
    Agy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Provider {
    Claude,
    Gpt,
    Google,
}

impl Provider {
    fn as_str(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Gpt => "gpt",
            Self::Google => "google",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::Gpt => "GPT / ChatGPT",
            Self::Google => "Google",
        }
    }
}

impl SetupAgent {
    const ALL: [Self; 3] = [Self::Claude, Self::Codex, Self::Agy];

    fn as_str(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Agy => "agy",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "claude" => Some(Self::Claude),
            "codex" => Some(Self::Codex),
            "agy" => Some(Self::Agy),
            _ => None,
        }
    }

    fn provider(self) -> Provider {
        match self {
            Self::Claude => Provider::Claude,
            Self::Codex => Provider::Gpt,
            Self::Agy => Provider::Google,
        }
    }

    fn supports_master(self) -> bool {
        !matches!(self, Self::Agy)
    }

    /// 導入の案内 1 行。**正本は境界 B17（`platform::agent_install`）**なので
    /// そこから引く（#989。それまでは URL 文字列を別に持っていて、
    /// ゼロスタート導入が実行するコマンドとずれていた）。
    /// 最簡形（#322）= そのまま打てば入る 1 行を出す
    fn install_hint(self) -> String {
        let guidance = tako_control::orchestrator::agent_cli::guidance(self.support_agent());
        match (guidance.command, guidance.docs_url) {
            (Some(cmd), _) => cmd.to_string(),
            (None, Some(url)) => url.to_string(),
            (None, None) => guidance
                .manual
                .map(|m| m.text().to_string())
                .unwrap_or_default(),
        }
    }

    /// 能力マトリクスの正本（`agent_support::Agent`）へ写す
    fn support_agent(self) -> tako_core::agent_support::Agent {
        match self {
            Self::Claude => tako_core::agent_support::Agent::Claude,
            Self::Codex => tako_core::agent_support::Agent::Codex,
            Self::Agy => tako_core::agent_support::Agent::Agy,
        }
    }

    /// 公式インストーラの手順を持つ系統（境界 B17）へ写す。
    /// **網羅 match なので `AgentKind` へ値が増えたらここが落ちる**
    fn install_kind(self) -> AgentKind {
        match self {
            Self::Claude => AgentKind::Claude,
            Self::Codex => AgentKind::Codex,
            Self::Agy => AgentKind::Agy,
        }
    }

    /// `AgentKind` からの逆写し。写しが 1:1 であることを縛るほかに、
    /// **検出ゼロのときの書き先**（bootstrap 段が面倒を見ていた系統）を
    /// 決めるのに使う（#1501 の `fallback_agent`）
    fn from_install_kind(kind: AgentKind) -> Self {
        match kind {
            AgentKind::Claude => Self::Claude,
            AgentKind::Codex => Self::Codex,
            AgentKind::Agy => Self::Agy,
        }
    }
}

#[derive(Debug, Clone)]
struct DetectedAgent {
    kind: SetupAgent,
    path: String,
    authenticated: bool,
    /// 正規化済みプラン名。個人識別子や token は保持しない。
    plan: Option<String>,
    /// 認証の問い合わせを上限で打ち切った秒数（#2942）。`Some` なら `authenticated: false` は
    /// 未認証ではなく**確かめられなかった**（表示を「認証: 不明」へ言い分ける）
    auth_unconfirmed_secs: Option<u64>,
}

/// 外部コマンドへ 1 回聞く（**setup の probe は全部ここを通る**）。
///
/// `.output()` を直に書かないこと。あれは待ち時間の上限を持たないので、
/// 無応答の claude で `tako setup` が無言で固まる（#1503。実測 6 分）。
/// 上限は `tako_core::probe` の 1 実装が持ち、超えたら**打ち切って知らせ**、
/// 呼び手には「確認できなかった」= `None` を返す。コンソールウィンドウの
/// 抑止（#586）と stdin の遮断もそちらが面倒を見る。
/// 番犬 `issue1503_probe_timeout_watchdog` が素の `.output()` を file:line で落とす
fn command_output(path: &str, args: &[&str]) -> Option<std::process::Output> {
    let outcome =
        tako_core::probe::output_with_timeout(path, args, tako_core::probe::probe_timeout());
    // **無言にしない**（#1503 の症状は「固まる」より先に「何も出ない」だった）
    if let Some(notice) = outcome.timeout_notice() {
        eprintln!("  {notice}");
    }
    outcome.into_output()
}

/// エージェント CLI の実行ファイルを解決する。
///
/// **入れた直後は PATH 経由で引けないことがある**（profile へ書いても、判定できない
/// シェルや書き込み失敗では届かない）。その場合でもインストーラが置く場所を見て拾う。
/// ここで拾えないと「入れたのに見つかりません」で setup が止まる（#868）
fn find_agent_command(kind: SetupAgent) -> tako_core::platform::exe::BoundedFind {
    // #989 までここは claude 専用で、codex / agy は `_ => None` だった。
    // 入れた直後は profile へ書いた PATH がまだ届かないので、
    // **3 系統ともインストーラの置き場所を見る**。
    // PATH の探索は `find_command` で済んでいるので、残りはインストーラの置き場所だけを見る
    // （`resolve_binary_for` を呼ぶと同じ問い合わせのログインシェルをもう一度起こす = #1533）
    let mut found = find_command(kind.as_str());
    if found.path.is_none() {
        found.path = setup_bootstrap::installed_launcher_for(kind.install_kind());
    }
    found
}

/// 検出できた系統と、検出（ログインシェル）を上限で打ち切って**確かめられなかった**系統（#1533）
fn detect_agents() -> (Vec<DetectedAgent>, Vec<(SetupAgent, u64)>) {
    let mut detected = Vec::new();
    let mut unconfirmed = Vec::new();
    for kind in SetupAgent::ALL {
        let found = find_agent_command(kind);
        let Some(path) = found.path else {
            if let Some(notice) = found.timeout {
                unconfirmed.push((kind, notice.waited_secs));
            }
            continue;
        };
        // 認証とプランの問い合わせは正本 1 実装（#1505）。ここで別に CLI を
        // 起こすと `tako setup --check` が 3 系統ぶんを 2 度ずつ叩くことになる。
        // 上限つき（#2942。返らない claude で `tako setup` が無言で固まらない）
        let (auth, timeout) = setup_bootstrap::auth_state_bounded(kind.install_kind(), &path);
        detected.push(DetectedAgent {
            kind,
            path,
            authenticated: auth.authenticated,
            plan: auth.plan,
            auth_unconfirmed_secs: timeout.map(|notice| notice.waited_secs),
        });
    }
    (detected, unconfirmed)
}

// --- モデル一覧の実取得とピッカー（Issue #1002）---

/// `SetupAgent` を能力マトリクス側の系統 enum へ写す。
/// **新しい enum を作らない**（agent 種別の並存は `.agent/agent-enums.md` の対応表が正）
fn worker_agent_of(kind: SetupAgent) -> tako_control::orchestrator::agent::WorkerAgent {
    use tako_control::orchestrator::agent::WorkerAgent;
    match kind {
        SetupAgent::Claude => WorkerAgent::Claude,
        SetupAgent::Codex => WorkerAgent::Codex,
        SetupAgent::Agy => WorkerAgent::Agy,
    }
}

/// `tako setup models`。MCP `tako_setup_models` と同じ結果をローカルで出す
/// （GUI 不要の処理なので IPC を経由しない。#868 の bootstrap と同じ作法）
pub fn run_models(agent: Option<&str>, json: bool) -> Result<(), String> {
    use tako_control::agent_models;
    use tako_control::orchestrator::agent::WorkerAgent;

    let catalogs = match agent {
        None | Some("") | Some("all") => agent_models::catalog_all(),
        Some(name) => vec![agent_models::catalog(WorkerAgent::parse(name)?)],
    };
    if json {
        println!(
            "{}",
            crate::pretty_json(&serde_json::json!({
                "agents": catalogs.iter().map(agent_models::ModelCatalog::to_json).collect::<Vec<_>>(),
                "apply_command": APPLY_MODEL_COMMAND,
            }))
        );
        return Ok(());
    }
    for catalog in &catalogs {
        print_catalog(catalog);
    }
    eprintln!("選んだ値を既定プロファイルへ反映するには:");
    eprintln!("  {APPLY_MODEL_COMMAND}");
    Ok(())
}

/// 反映は既存の 1 経路（プロファイル）に任せる。ここでモデルを書かないので
/// 「一覧を見る」と「設定する」が別コマンドで完結する（#322 の最簡形）
const APPLY_MODEL_COMMAND: &str =
    "tako orchestrator profiles set default --model <id> --effort <値>";

fn print_catalog(catalog: &tako_control::agent_models::ModelCatalog) {
    let name = catalog.agent.as_str();
    eprintln!();
    eprintln!("{name} が使えるモデル");
    eprintln!("─────────────────────");
    match &catalog.list_command {
        Some(cmd) if catalog.is_live() => eprintln!("  取得元: {cmd}"),
        Some(cmd) => eprintln!("  取得元: {cmd}（失敗）"),
        None => eprintln!("  取得元: tako 同梱の既知リスト（一覧コマンドが無い系統）"),
    }
    if let Some(failure) = &catalog.failure {
        for line in failure
            .message_in(catalog.agent, tako_core::i18n::lang())
            .lines()
        {
            eprintln!("  {line}");
        }
    }
    if catalog.models.is_empty() {
        eprintln!("  （並べられるモデルがありません）");
    }
    for (index, model) in catalog.models.iter().enumerate() {
        let mut extra = Vec::new();
        if !model.efforts.is_empty() {
            extra.push(format!("effort: {}", model.efforts.join("/")));
        }
        if let Some(window) = model.context_window {
            extra.push(format!("ctx: {}k", window / 1000));
        }
        let suffix = if extra.is_empty() {
            String::new()
        } else {
            format!("  [{}]", extra.join("  "))
        };
        eprintln!("  {}) {} — {}{suffix}", index + 1, model.id, model.label);
    }
    if !catalog.efforts.is_empty() {
        eprintln!("  この系統の effort 語彙: {}", catalog.efforts.join(" / "));
    }
}

/// ピッカーの選択結果。どちらも None なら「CLI の既定に任せる」
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct ModelChoice {
    model: Option<String>,
    effort: Option<String>,
}

/// 番号入力を選択へ解決する純粋関数。
/// 空入力 = 既定（先頭 = CLI 既定に任せる）、範囲外はエラー。
/// **1 は常に「CLI の既定に任せる」**（#27 の教訓: モデルを勝手に固定しない）
fn resolve_model_choice(
    models: &[tako_control::agent_models::ModelOption],
    input: &str,
) -> Result<Option<usize>, String> {
    let input = input.trim();
    if input.is_empty() {
        return Ok(None);
    }
    let index = input
        .parse::<usize>()
        .map_err(|_| "選択は番号で入力してください".to_string())?;
    if index == 1 {
        return Ok(None);
    }
    let picked = index
        .checked_sub(2)
        .filter(|picked| *picked < models.len())
        .ok_or_else(|| format!("選択範囲は 1〜{} です", models.len() + 1))?;
    Ok(Some(picked))
}

/// effort の番号入力を解決する。空入力 = 変更しない（None）
fn resolve_effort_choice(efforts: &[String], input: &str) -> Result<Option<String>, String> {
    let input = input.trim();
    if input.is_empty() {
        return Ok(None);
    }
    let index = input
        .parse::<usize>()
        .map_err(|_| "選択は番号で入力してください".to_string())?;
    if index == 1 {
        return Ok(None);
    }
    index
        .checked_sub(2)
        .and_then(|picked| efforts.get(picked))
        .map(|effort| Some(effort.clone()))
        .ok_or_else(|| format!("選択範囲は 1〜{} です", efforts.len() + 1))
}

fn read_line() -> String {
    let mut input = String::new();
    let _ = std::io::stdin().read_line(&mut input);
    input
}

/// モデルと effort の対話ピッカー（`--review` 専用）。
///
/// **標準 `tako setup` からは呼ばない**: #262 が標準経路を「最終サマリだけの質問ゼロ」に
/// したので、ここへ質問を足すと回帰になる。標準経路は解決値と
/// 「変えたいときのコマンド」を出すだけ（[`print_model_hint`]）
fn pick_model_interactive(kind: SetupAgent) -> ModelChoice {
    use tako_control::agent_models;

    let catalog = agent_models::catalog(worker_agent_of(kind));
    print_catalog(&catalog);
    eprintln!();
    eprintln!("{} のモデルを選択してください:", kind.as_str());
    eprintln!("  1) CLI の既定に任せる（推奨。tako はモデルを固定しません）");
    for (index, model) in catalog.models.iter().enumerate() {
        eprintln!("  {}) {} — {}", index + 2, model.id, model.label);
    }
    eprint!("選択 [1]: ");
    let raw = read_line();
    let picked = match resolve_model_choice(&catalog.models, &raw) {
        Ok(picked) => picked,
        Err(e) => {
            eprintln!("  [警告] {e}。CLI の既定に任せます");
            None
        }
    };
    let model = picked.map(|index| catalog.models[index].id.clone());
    if let Some(model) = &model {
        eprintln!("  [input] model: {model}");
    } else {
        eprintln!("  [default] model: 指定しない（各 CLI の既定）");
    }

    // effort の語彙は「選んだモデルが受け付ける値」を優先する
    // （codex は per-model で違う。実測: gpt-5.6-luna は ultra を持たない）
    let efforts = picked
        .map(|index| catalog.models[index].efforts.clone())
        .filter(|efforts| !efforts.is_empty())
        .unwrap_or_else(|| catalog.efforts.clone());
    if efforts.is_empty() {
        return ModelChoice {
            model,
            effort: None,
        };
    }
    eprintln!();
    eprintln!("{} の effort を選択してください:", kind.as_str());
    eprintln!("  1) 変更しない（プラン規模からの推奨値を使う）");
    for (index, effort) in efforts.iter().enumerate() {
        eprintln!("  {}) {effort}", index + 2);
    }
    eprint!("選択 [1]: ");
    let raw = read_line();
    let effort = match resolve_effort_choice(&efforts, &raw) {
        Ok(effort) => effort,
        Err(e) => {
            eprintln!("  [警告] {e}。推奨値を使います");
            None
        }
    };
    match &effort {
        Some(effort) => eprintln!("  [input] effort: {effort}"),
        None => eprintln!("  [default] effort: 推奨値のまま"),
    }
    ModelChoice { model, effort }
}

/// 標準経路（質問ゼロ）で出す 1 行。**何が選ばれているか**と
/// **変えたいときの最簡コマンド**だけを出す（#322）
fn print_model_hint(kind: SetupAgent, profile_model: Option<&str>) {
    use tako_control::agent_models;

    let count = agent_models::catalog(worker_agent_of(kind)).models.len();
    let current = profile_model.unwrap_or("指定しない（各 CLI の既定）");
    eprintln!(
        "  [OK] model: {current}（{} の選択肢 {count} 件）",
        kind.as_str()
    );
    eprintln!("       一覧: tako setup models   変更: tako setup --review");
}

// --- ゼロスタート導入（Issue #868）---

/// `tako setup bootstrap`。MCP `tako_setup_bootstrap` と同じ dispatch 相当を
/// ローカルで実行する（GUI 不要の処理なので IPC を経由しない）
pub fn run_bootstrap(
    action: Option<&str>,
    agent: Option<&str>,
    dry_run: bool,
    json: bool,
) -> Result<(), String> {
    let action = action.unwrap_or("status");
    // 省略時は claude（#868 からの既定を変えない）。未知の名前は黙って claude にしない
    let target = match agent {
        Some(name) => setup_bootstrap::parse_agent(name)?,
        None => AgentKind::Claude,
    };
    let value = match action {
        "status" => setup_bootstrap::status_for(target)?.to_json(),
        // 3 系統ぶんをまとめて（`tako setup --check` と同じ材料。#989）
        "status-all" => setup_bootstrap::status_all_json(),
        "install" => setup_bootstrap::install_for(
            target,
            InstallOptions {
                dry_run,
                // CLI は端末を持つので進捗をそのまま流す
                interactive: std::io::IsTerminal::is_terminal(&std::io::stdin()),
            },
        )?,
        "path" => setup_bootstrap::ensure_path_for(target)?,
        "undo-path" => setup_bootstrap::undo_path_for(target)?,
        // 引き継ぎ（#1057）。**端末があれば計画を見せて起動まで**、
        // 無ければ計画だけ返す（対話エージェントは端末なしでは意味がない）
        "handoff" => {
            let plan = setup_bootstrap::handoff_plan_for(target, None)?;
            if !json
                && plan["available"].as_bool() == Some(true)
                && std::io::IsTerminal::is_terminal(&std::io::stdin())
            {
                print_handoff_plan(&plan);
                if try_agent_handoff(target, "tako setup bootstrap handoff から手動で依頼", false)
                {
                    eprintln!("  [OK] {} が導入されました", target.product());
                }
                return Ok(());
            }
            plan
        }
        other => {
            return Err(format!(
            "不明な action: {other:?}（status / status-all / install / path / undo-path / handoff のいずれか）"
        ))
        }
    };
    if json {
        println!("{}", crate::pretty_json(&value));
        return Ok(());
    }
    print_bootstrap_human(action, &value);
    Ok(())
}

/// `tako setup undo [--dry-run] [--json]`（#2788）。tako が外へ書いた連携を外し、data dir は残す。
///
/// 判断と書き込みは `tako_control::setup_undo` の 1 実装（MCP `tako_setup` の `undo` と同じ）。
/// GUI を通さず data dir にも触れないので、tako が動いていなくても・アンインストーラーからでも打てる。
/// 外せなかった項目があれば終了コード 1（残りは進めてある）
pub fn run_undo(dry_run: bool, json: bool) -> Result<(), String> {
    use tako_control::setup_undo;
    // 守る data dir が引けない隔離（`TAKO_ISOLATED=1` で `TAKO_DATA_DIR` が無い）は断る（#2694）
    crate::local_data_gate()?;
    let lang = tako_core::i18n::lang();
    let targets = setup_undo::Targets::from_process().map_err(|e| e.text_in(lang))?;
    let report = setup_undo::run(&targets, dry_run);
    if json {
        println!("{}", crate::pretty_json(&report.to_json(lang)));
    } else {
        for line in report.render_lines(lang) {
            eprintln!("{line}");
        }
    }
    match report.failed() {
        0 => Ok(()),
        count => Err(setup_undo::UndoText::FailedCount { count }.text_in(lang)),
    }
}

fn print_bootstrap_human(action: &str, value: &serde_json::Value) {
    match action {
        "status-all" => {
            eprintln!("エージェント CLI の導入状況");
            eprintln!("─────────────────────────");
            for state in value["agents"].as_array().into_iter().flatten() {
                print_bootstrap_agent_line(state);
            }
            eprintln!("  → `tako setup` を実行すると、使える状態になるまで案内します");
        }
        "status" => {
            let step = value["next_step"].as_str().unwrap_or("?");
            let agent = value["agent"].as_str().unwrap_or("?");
            eprintln!("エージェント CLI の導入状況");
            eprintln!("─────────────────────────");
            // 段が打ち切りで決まっている（ログインシェル = #1532 / #1533・認証 = #2942）なら、
            // 確かめられなかったことだけを言う（未導入・PATH に無い・未ログインとは言わない）
            if value["next_step_unconfirmed"].is_object()
                || auth_step_unconfirmed_secs(value).is_some()
            {
                print_bootstrap_agent_line(value);
                return;
            }
            eprintln!(
                "  {agent}: {}",
                value["binary"]
                    .as_str()
                    .map_or("未導入".to_string(), |p| display_home_relative(
                        Path::new(p)
                    ))
            );
            eprintln!("  PATH:   {}", path_label(value));
            eprintln!("  認証:   {}", auth_label(value, tako_core::i18n::lang()));
            eprintln!(
                "  次の一歩: {} ({step})",
                value["next_step_description"].as_str().unwrap_or("")
            );
            if step != "ready" {
                eprintln!("  → `tako setup` を実行すると、ここから最後まで案内します");
            }
        }
        "install" => {
            if value["performed"].as_bool() == Some(true) {
                eprintln!("インストールが完了しました");
                // 入れた後に知っておくこと（Windows の claude = Git for Windows は要らない。#2433）
                if let Some(note) = value["install_plan"]["shell_note"].as_str() {
                    eprintln!("  {note}");
                }
            } else {
                eprintln!("実行はしていません（--dry-run）。実行される内容:");
                print_install_plan(&value["install_plan"]);
            }
        }
        "handoff" => {
            if value["available"].as_bool() == Some(true) {
                print_handoff_plan(value);
                eprintln!("  端末が無いため起動はしていません（prompt を別のエージェントへ渡してください）");
            } else if let Some(text) = value["fallback"].as_str() {
                eprintln!("{text}");
            }
        }
        _ => {
            for key in ["profile_display", "dir_display", "change", "note"] {
                if let Some(text) = value[key].as_str() {
                    // 複数行の注記（#2959 の検証プロセスの知らせ）は 2 行目から字下げをそろえる
                    let pad = format!("\n  {}  ", " ".repeat(key.len()));
                    eprintln!("  {key}: {}", text.replace('\n', &pad));
                }
            }
        }
    }
}

/// `status-all` の 1 系統ぶんの行（導入 / PATH / 認証を 1 行にまとめる）
fn print_bootstrap_agent_line(state: &serde_json::Value) {
    let agent = state["agent"].as_str().unwrap_or("?");
    if let Some(error) = state["error"].as_str() {
        eprintln!("  {agent}: 状態を確認できません（{error}）");
        return;
    }
    // 段がログインシェルの打ち切りで決まっている（#1532 / #1533）。未導入・PATH に無いとは言わない
    if let Some(secs) = state["next_step_unconfirmed"]["waited_secs"].as_u64() {
        eprintln!("  [警告] {agent}: 確認できません（ログインシェルが {secs} 秒で応答なし）");
        eprintln!(
            "        .zprofile などのログインシェルの設定が入力を待っていないか確かめてください"
        );
        return;
    }
    let lang = tako_core::i18n::lang();
    // 段が「ログイン」なのは認証の問い合わせを上限で打ち切ったせい（#2942）。未ログインとは言わず、
    // 環境診断（`tako check-health` の `agent_cli.<系統>`）と同じ「認証: 不明（N 秒で応答なし）」
    if let Some(secs) = auth_step_unconfirmed_secs(state) {
        eprintln!("  [警告] {}", auth_unknown_line(agent, secs, lang));
        return;
    }
    let binary = state["binary"].as_str().map_or("未導入".to_string(), |p| {
        display_home_relative(Path::new(p))
    });
    let step = state["next_step"].as_str().unwrap_or("?");
    let mark = if step == "ready" { "[OK]" } else { "[不足]" };
    eprintln!("  {mark} {agent}: {binary}");
    eprintln!(
        "        PATH: {} / 認証: {} / 次の一歩: {}",
        path_label(state),
        auth_label(state, lang),
        state["next_step_description"].as_str().unwrap_or("")
    );
}

/// 段が「ログイン」で、それが認証の問い合わせを上限で打ち切ったせいなら、その秒数（#2942）。
/// `BootstrapState::auth_unconfirmed` の JSON 側（`next_step` と `auth_unconfirmed` から読む）
fn auth_step_unconfirmed_secs(state: &serde_json::Value) -> Option<u64> {
    (state["next_step"].as_str() == Some("auth"))
        .then(|| state["auth_unconfirmed"]["waited_secs"].as_u64())
        .flatten()
}

/// 導入状況の認証の欄（**純粋関数**）。打ち切った系統は「未ログイン」と言わず「不明」（#2942）
fn auth_label(state: &serde_json::Value, lang: tako_core::i18n::Lang) -> String {
    if state["authenticated"].as_bool() == Some(true) {
        "済み".to_string()
    } else if state["auth_unconfirmed"].is_object() {
        tako_control::HealthText::Unknown.text_in(lang)
    } else {
        "未ログイン".to_string()
    }
}

/// 認証を確かめられなかった系統の 1 行（**純粋関数**）。文面は環境診断の `agent_cli.<系統>` の行
/// （`diagnostics::agent_cli_items`）と同じ「{系統}: 認証: 不明（N 秒で応答なし）」（#2255 / #2942）
fn auth_unknown_line(agent: &str, secs: u64, lang: tako_core::i18n::Lang) -> String {
    format!(
        "{agent}: {}",
        tako_control::HealthText::AuthUnknown { secs }.text_in(lang)
    )
}

/// 導入状況の PATH の欄。新しいタブでだけ引ける（#2428。Windows でインストーラが足した直後）なら
/// そう言う（「通っています」だけだと、このタブで打って見つからない）
fn path_label(state: &serde_json::Value) -> &'static str {
    match (
        state["launcher_dir_on_path"].as_bool() == Some(true),
        state["needs_new_tab"].as_bool() == Some(true),
    ) {
        (true, true) => "通っています（このタブには未反映。tako で新しいタブを開くと使えます）",
        (true, false) => "通っています",
        (false, _) => "通っていません",
    }
}

/// 引き継ぎ計画の表示（誰へ・何を頼むか）
fn print_handoff_plan(plan: &serde_json::Value) {
    // 製品名は計画そのものから引く（3 系統あるので claude 決め打ちにしない。#989）
    eprintln!(
        "{} の導入をエージェントへ引き継ぎます",
        plan["product"].as_str().unwrap_or("エージェント CLI")
    );
    eprintln!("─────────────────────────────────────");
    for c in plan["candidates"].as_array().into_iter().flatten() {
        eprintln!(
            "  候補: {} ({})",
            c["agent"].as_str().unwrap_or("?"),
            c["path"].as_str().unwrap_or("?")
        );
    }
    print_install_plan(&plan["install_plan"]);
}

/// **何をどこに入れるか**（受け入れ条件 4）。実行前に必ず出す
fn print_install_plan(plan: &serde_json::Value) {
    for line in plan["lines"].as_array().into_iter().flatten() {
        if let Some(text) = line.as_str() {
            eprintln!("    - {text}");
        }
    }
}

/// [y/N] / [Y/n] の確認。
///
/// 非対話（`--yes` / 非 TTY）では質問せず続行する。**ただし黙って進めない**:
/// 何を省略したかを 1 行出す（計画自体は呼び出し側が直前に必ず表示している。
/// 受け入れ条件 4「--yes 時は表示のみ」）
fn confirm(prompt: &str, default_yes: bool, assume_yes: bool) -> bool {
    if assume_yes || !std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        eprintln!("  {prompt} → 非対話モードのため確認を省略して続行します");
        return true;
    }
    eprint!("  {prompt} [{}]: ", if default_yes { "Y/n" } else { "y/N" });
    let mut input = String::new();
    if std::io::stdin().read_line(&mut input).is_err() {
        return default_yes;
    }
    match input.trim().to_ascii_lowercase().as_str() {
        "" => default_yes,
        "y" | "yes" => true,
        _ => false,
    }
}

/// 自動導入が通らなかったときに別のエージェント CLI へ代行を頼む（#1057）。
///
/// **案内だけ出して人間へ丸投げしない**のが狙い。導入済みの別系統
/// （codex / agy）が居れば、その CLI を起こして導入を代行させる。
/// 1 つも居なければ従来どおりコマンドの案内へ落ちる。
///
/// 戻り値 = 代行の結果 claude が導入できたか。**「起動した」ではなく
/// 「入った」を確かめてから true を返す**
fn try_agent_handoff(target: AgentKind, reason: &str, assume_yes: bool) -> bool {
    let Ok(plan) = setup_bootstrap::handoff_plan_for(target, Some(reason)) else {
        return false;
    };
    if plan["available"].as_bool() != Some(true) {
        return false;
    }
    let candidates: Vec<(&str, &str)> = plan["candidates"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| Some((c["agent"].as_str()?, c["path"].as_str()?)))
        .collect();
    let Some((agent, path)) = candidates.first().copied() else {
        return false;
    };
    eprintln!();
    eprintln!(
        "  導入済みの {agent} が見つかりました。{agent} へ {} の導入の代行を頼めます",
        target.product()
    );
    for (name, found) in &candidates {
        eprintln!("    - {name}: {}", display_home_relative(Path::new(found)));
    }
    // ブラウザ操作や対話が伴うので、端末が無い経路では起こさない
    if assume_yes || !std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        eprintln!("  非対話モードのため代行は起動しません（下の案内を参照してください）");
        return false;
    }
    if !confirm(
        &format!("{agent} に {} の導入を任せますか？", target.product()),
        true,
        false,
    ) {
        return false;
    }
    let Some(kind) = SetupAgent::parse(agent) else {
        return false;
    };
    let prompt = plan["prompt"].as_str().unwrap_or_default();
    let handoff = DetectedAgent {
        kind,
        path: path.to_string(),
        authenticated: false,
        plan: None,
        auth_unconfirmed_secs: None,
    };
    let dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    eprintln!();
    match launch_setup_agent(&handoff, &dir, prompt) {
        Ok(status) if !status.success() => eprintln!(
            "  {agent} が終了しました（exit code: {}）",
            status.code().unwrap_or(-1)
        ),
        Ok(_) => {}
        Err(e) => {
            eprintln!("  [警告] {agent} を起動できません: {e}");
            return false;
        }
    }
    // 代行のあと**本当に入ったか**を確かめる（報告を信じない）
    setup_bootstrap::status_for(target).is_ok_and(|s| s.step != Step::Install)
}

/// 自動導入も代行も通らなかったときの最終案内。
/// **次の一手が必ず 1 つ以上ある**形にする
fn install_failure_message(target: AgentKind, reason: &str) -> String {
    let plan = setup_bootstrap::handoff_plan_for(target, Some(reason)).ok();
    let official = plan
        .as_ref()
        .and_then(|p| p["install_plan"]["official_command"].as_str())
        .unwrap_or_default()
        .to_string();
    let mut message = format!("[1/3] インストールに失敗しました。\n{reason}\n");
    let handoff_available = plan
        .as_ref()
        .and_then(|p| p["available"].as_bool())
        .unwrap_or(false);
    if handoff_available {
        // 代行を起こさなかった / 断られた / 失敗した場合の次の一手。
        // AI からは MCP `tako_setup_bootstrap` の `action: "handoff"` で同じ計画が引ける
        message.push_str(&format!(
            "\n導入済みの別のエージェント CLI へ代行を頼めます:\n  \
             tako setup bootstrap handoff{}\n",
            setup_bootstrap::agent_flag(target)
        ));
    }
    message.push_str(&format!(
        "\n自分で入れる場合は次のコマンドを実行してから `tako setup` をやり直してください:\n  {official}\n"
    ));
    message
}

/// ゼロスタート導入の段（#868 → #989 で 3 系統へ）。
/// **1 つでも使える系統があれば何も出さずに素通りする**
/// （検出型 setup の従来体験を変えないため）。
///
/// ## 「1 つ選ばせる」形にしない（#989 のやること 5）
///
/// #989 前はここが claude 決め打ちだったので、codex だけ入れている人が
/// `tako setup` を叩くと **claude の導入を勧められた**。setup の目的は
/// 「導入済みのものを全部使える状態にする」ことなので、
///
/// - どれか 1 つでも `ready` なら**何も勧めない**（素通り）
/// - 1 つも使えないときだけ 1 系統を選んで最後まで案内する
/// - 案内が済んだら、**残りの系統を足すコマンドを出す**（強制せず導線だけ残す）
///
/// 選ぶ順は「途中まで入っているもの（PATH / 認証だけ足りない）を先に仕上げる」→
/// それも無ければ推奨（claude）。非対話・`--yes` では質問せず推奨で進む。
///
/// `install` = ネットワークから取って入れる段を走らせてよいか（[`InstallGate`]。#1510）
fn run_bootstrap_stage(assume_yes: bool, install: InstallGate) -> BootstrapOutcome {
    let states = setup_bootstrap::status_all();
    if states.is_empty() {
        return BootstrapOutcome::default();
    }
    // 1 つでも使える状態なら、この段は何もしない
    if states
        .iter()
        .any(|(_, state)| state.as_ref().is_ok_and(|s| s.step == Step::Ready))
    {
        return BootstrapOutcome::default();
    }
    // ログインシェルが上限内に答えず、導入済みか / PATH に在るかを確かめられない系統がある
    // （#1532 / #1533）。「未導入」と見なして導入（`--yes` なら確認なし）へ進むと、入っているものを
    // 入れ直しうるので進まない。理由をその場で出し、状態の確認を残り作業にして先へ進む（#1501）
    let unconfirmed: Vec<String> = states
        .iter()
        .filter_map(|(agent, state)| {
            let notice = state.as_ref().ok()?.step_unconfirmed()?;
            Some(format!(
                "{}: 確認できません（ログインシェルが {} 秒で応答なし）",
                agent.as_str(),
                notice.waited_secs
            ))
        })
        .collect();
    if !unconfirmed.is_empty() {
        for line in &unconfirmed {
            eprintln!("  [警告] {line}");
        }
        eprintln!(
            "  .zprofile などのログインシェルの設定が入力を待っていないか確かめてから、tako setup をやり直してください"
        );
        return BootstrapOutcome::stuck(None, RemainingKind::AgentStatusUnknown, unconfirmed);
    }
    // 認証の問い合わせが上限内に答えず、ログイン済みかを確かめられない系統がある（#2942）。
    // 「未ログイン」と見なしてログインへ人を送らない（ログイン済みかもしれない）。上の
    // ログインシェルと同じく、理由をその場で出し、状態の確認を残り作業にして先へ進む（#1501）
    let lang = tako_core::i18n::lang();
    let auth_unknown: Vec<String> = states
        .iter()
        .filter_map(|(agent, state)| {
            let notice = state.as_ref().ok()?.auth_unconfirmed()?;
            Some(auth_unknown_line(agent.as_str(), notice.waited_secs, lang))
        })
        .collect();
    if !auth_unknown.is_empty() {
        for line in &auth_unknown {
            eprintln!("  [警告] {line}");
        }
        return BootstrapOutcome::stuck(None, RemainingKind::AgentStatusUnknown, auth_unknown);
    }
    // 全滅の理由が「状態を読めない」なら、**それを残り作業として置いて先へ進む**（#1501）。
    // 読めないだけで設定の書き出し（指示ファイル / プロファイル / テンプレ）は通る
    if states.iter().all(|(_, state)| state.is_err()) {
        let (_, first) = states.into_iter().next().expect("空でないことを確認済み");
        return BootstrapOutcome::stuck(
            None,
            RemainingKind::AgentStatusUnknown,
            vec![first.expect_err("全部 Err のはず")],
        );
    }

    let target = setup_bootstrap::choose_target(&states);
    let state = match setup_bootstrap::status_for(target) {
        Ok(state) => state,
        Err(e) => {
            return BootstrapOutcome::stuck(
                Some(target),
                RemainingKind::AgentStatusUnknown,
                vec![e],
            )
        }
    };

    // ここへ来るのは「どの系統も使えない」= 未導入 / PATH に無い / 未ログインのいずれか。
    // 何が起きるのかを先に伝えてから進む
    eprintln!("はじめてのセットアップ");
    eprintln!("─────────────────────");
    eprintln!(
        "  {} を使えるところまで、このまま案内します",
        target.product()
    );
    eprintln!();

    let remaining = run_bootstrap_for(target, &state, assume_yes, install);

    eprintln!();
    if remaining.is_empty() {
        eprintln!("  導入が完了しました。続けて設定を行います");
        print_additional_agent_hints(target);
    } else {
        // **ここで止めない**（#1501）。代行できない 1 件のために、代行できる段
        // （依存 / MCP / 指示ファイル / プロファイル / テンプレ）を捨てない
        eprintln!("  この 1 件は人の操作が要るので、残りとして最後にお知らせします");
        eprintln!("  設定は先に進めます");
    }
    eprintln!();
    BootstrapOutcome {
        remaining,
        target: Some(target),
    }
}

/// bootstrap 段の結果。**詰まっても止めない**（#1501）
#[derive(Debug, Default)]
struct BootstrapOutcome {
    /// 人へ残った作業（空 = 全部済んだ）
    remaining: Vec<Remaining>,
    /// この段が面倒を見ていた系統。検出ゼロのときの**書き先の既定**に使う
    target: Option<AgentKind>,
}

impl BootstrapOutcome {
    fn stuck(target: Option<AgentKind>, kind: RemainingKind, detail: Vec<String>) -> Self {
        Self {
            remaining: vec![Remaining::with_detail(kind, detail)],
            target,
        }
    }
}

/// 1 系統ぶんの 3 段（インストール → PATH → 認証誘導）。
///
/// **止めない**（#1501）。どの段で詰まったかを**その場で表示**してから、
/// 人へ残る作業として [`Remaining`] を返す（空 = 全部済んだ）。
/// 返り値が空でないときは、その段より先は進めないのでそこで打ち切る
fn run_bootstrap_for(
    target: AgentKind,
    state: &setup_bootstrap::BootstrapState,
    assume_yes: bool,
    install: InstallGate,
) -> Vec<Remaining> {
    /// 詰まった理由をその場で出してから 1 件にして返す（**無言で飛ばさない**）。
    ///
    /// 最後の一覧へ載せるのは**要点 1 行**（全文はいまその場に出した）
    fn stuck(kind: RemainingKind, detail: String) -> Vec<Remaining> {
        for line in detail.lines() {
            eprintln!("  {line}");
        }
        let mut digest = kind.default_detail();
        if digest.is_empty() {
            digest.extend(detail.lines().next().map(str::to_string));
        }
        vec![Remaining::with_detail(kind, digest)]
    }

    if state.step == Step::Install {
        eprintln!("  [1/3] {}", Step::Install.describe_for(target));
        print_install_plan(&state.plan.to_json());
        match install_action(install, state.plan.can_run) {
            InstallAction::Skip => {
                // #1510: 初回起動の自動実行（`install: false`）。**同意なしにネットワークの
                // スクリプトを走らせない**。計画は上で見せたので、残り作業 1 件にして先へ進む
                // （代行の引き継ぎも起こさない = 別の CLI に入れさせるのも導入のうち）
                return stuck(
                    RemainingKind::AgentInstall(target),
                    format!(
                        "{}（ネットワークからの導入は同意を得てから行います）。\n\
                         tako の画面の「{} を入れる」を押すか、次のコマンドを実行してください:\n  \
                         tako setup bootstrap install{}",
                        InstallGate::DENY_NOTE,
                        target.product(),
                        setup_bootstrap::agent_flag(target)
                    ),
                );
            }
            InstallAction::Handoff => {
                // 代行できない環境。**案内で終わらせず**、別のエージェント CLI が
                // 居ればそちらへ引き継ぐ（#1057）
                let reason = format!(
                    "この環境では tako が {} の自動インストールを代行できません",
                    target.product()
                );
                if try_agent_handoff(target, &reason, assume_yes) {
                    eprintln!(
                        "  [OK] 引き継ぎ先のエージェントが {} を導入しました",
                        target.product()
                    );
                } else {
                    return stuck(
                        RemainingKind::AgentInstall(target),
                        install_failure_message(target, &reason),
                    );
                }
            }
            InstallAction::Run => {
                if !confirm("この内容でインストールしますか？", true, assume_yes) {
                    return stuck(
                        RemainingKind::AgentInstall(target),
                        format!(
                            "インストールを中止しました。\n\
                             自分で入れる場合は次のコマンドを実行してください:\n  {}",
                            state.plan.official_command
                        ),
                    );
                }
                eprintln!();
                if let Err(e) = setup_bootstrap::install_for(
                    target,
                    InstallOptions {
                        dry_run: false,
                        interactive: std::io::IsTerminal::is_terminal(&std::io::stdin()),
                    },
                ) {
                    // **案内だけで人間へ丸投げしない**（#1057）。導入済みの別系統 CLI が
                    // 居れば、その setup エージェントへ導入の代行を引き継ぐ
                    eprintln!("  [失敗] {e}");
                    if !try_agent_handoff(target, &e, assume_yes) {
                        return stuck(
                            RemainingKind::AgentInstall(target),
                            install_failure_message(target, &e),
                        );
                    }
                    eprintln!(
                        "  [OK] 引き継ぎ先のエージェントが {} を導入しました",
                        target.product()
                    );
                } else {
                    eprintln!("  [OK] {} を導入しました", target.product());
                }
            }
        }
    }

    // PATH（インストール直後は必ずここを通る）
    let state = match setup_bootstrap::status_for(target) {
        Ok(state) => state,
        Err(e) => return stuck(RemainingKind::AgentStatusUnknown, e),
    };
    if state.step == Step::Path {
        eprintln!();
        eprintln!("  [2/3] {}", Step::Path.describe_for(target));
        let result = match setup_bootstrap::ensure_path_for_typed(target) {
            Ok(result) => result,
            // 種別の分からないシェル（#2564）: `tako setup bootstrap path` も同じ断りで止まるので、
            // 残りの 1 件は次の 1 行を持たず、足すディレクトリの一覧（断りの全文）を理由に載せる
            Err(refusal @ tako_control::SetupRefusal::ShellProfileUnknown { .. }) => {
                let item = Remaining::path_by_hand(target, &refusal, tako_core::i18n::lang());
                for line in &item.detail {
                    eprintln!("  {line}");
                }
                return vec![item];
            }
            Err(e) => {
                return stuck(
                    RemainingKind::AgentPath(target),
                    format!("[2/3] PATH の設定に失敗しました。\n{}", e.into_ja()),
                )
            }
        };
        // #2959: 検証プロセスはユーザー環境変数 Path（利用者全体のレジストリ）に触っていない。
        // 通っていないのは事実なので「追加しました」とは言わず、理由と通す対象の置き場を残り作業にする
        if result["change"].as_str() == Some(setup_bootstrap::USER_PATH_SKIPPED) {
            let lang = tako_core::i18n::lang();
            let note = result["note"].as_str().unwrap_or_default();
            return stuck(
                RemainingKind::AgentPath(target),
                format!("{} {note}", setup_bootstrap::UserPathSkipText::tag_in(lang)),
            );
        }
        let profile = result["profile_display"].as_str().unwrap_or("(不明)");
        match result["change"].as_str() {
            Some("already_on_path") => eprintln!("  [OK] すでに使える状態です"),
            Some("unchanged") => eprintln!("  [OK] {profile} は設定済みです"),
            _ => eprintln!("  [OK] {profile} に設定を追加しました"),
        }
        if result["verified"].as_bool() != Some(true) {
            eprintln!(
                "  [警告] {}",
                result["note"]
                    .as_str()
                    .unwrap_or("反映はターミナルの開き直し後です")
            );
        }
    }

    // 認証（**tako は代行しない**。理由と文面は `setup_bootstrap::auth_instructions_for`。#1129）
    //
    // 修正前はここで `claude auth login` を起こして `.status()` で待っていた。
    // ブラウザ操作待ちのプロセスは自分では終わらないので、実機（Windows）では
    // セルフテストが打ち込む `tako setup` 経由で 1 日 46 本まで積み上がり、
    // インスタンスを閉じても孫が回収されず CPU が 100% に張り付いた（#1129）。
    //
    // #1501 からは、ここで **setup 全体を止めない**（ログインは残り作業 1 件）
    let state = match setup_bootstrap::status_for(target) {
        Ok(state) => state,
        Err(e) => return stuck(RemainingKind::AgentStatusUnknown, e),
    };
    // 認証の問い合わせを上限で打ち切った（#2942）。ログイン済みかもしれないのでログインへ送らない
    if let Some(notice) = state.auth_unconfirmed() {
        eprintln!();
        return stuck(
            RemainingKind::AgentStatusUnknown,
            auth_unknown_line(target.as_str(), notice.waited_secs, tako_core::i18n::lang()),
        );
    }
    if state.step == Step::Auth {
        eprintln!();
        eprintln!("  [3/3] {}", Step::Auth.describe_for(target));
        if setup_bootstrap::legacy_auth_launch() && target == AgentKind::Claude {
            // `TAKO_1129_LEGACY=1` で修正前へ戻す（同一バイナリで A/B を取る逃げ道）
            if let Err(e) = legacy_launch_auth_login(&state, assume_yes) {
                return stuck(RemainingKind::AgentLogin(target), e);
            }
        } else {
            // #2428: このタブから引けないなら、その場の全文と末尾の一覧の両方に新しいタブの 1 行が載る
            return stuck(
                RemainingKind::AgentLogin(target),
                setup_bootstrap::auth_instructions_in(&state).join("\n"),
            )
            .into_iter()
            .map(|item| item.noting_state(&state))
            .collect();
        }
    }
    Vec::new()
}

/// 仕上げた系統以外を**足せること**だけ伝える（選ばせない・強制しない。#989 のやること 5）
fn print_additional_agent_hints(installed: AgentKind) {
    let others: Vec<AgentKind> = setup_bootstrap::bootstrap_agents()
        .into_iter()
        .filter(|agent| *agent != installed)
        .filter(|agent| {
            // 既に使える系統は案内しない
            !setup_bootstrap::status_for(*agent).is_ok_and(|s| s.step == Step::Ready)
        })
        .collect();
    if others.is_empty() {
        return;
    }
    eprintln!();
    eprintln!("  ほかの系統も同じように追加できます（今は不要です）:");
    for agent in others {
        eprintln!(
            "    {}: tako setup bootstrap install{}",
            agent.product(),
            setup_bootstrap::agent_flag(agent)
        );
    }
}

/// `TAKO_1129_LEGACY=1` のときだけ通る修正前の認証段（#1129 の A/B 用）。
///
/// **製品の既定経路ではない**。`claude auth login` を起こして待つので、
/// ブラウザ操作が完了しない環境では戻ってこず、Windows では
/// インスタンス終了後も孤児として残る（それが #1129 の症状）
fn legacy_launch_auth_login(
    state: &tako_control::setup_bootstrap::BootstrapState,
    assume_yes: bool,
) -> Result<(), String> {
    let binary = state
        .binary
        .clone()
        .ok_or("claude コマンドを解決できません")?;
    let interactive = !assume_yes && std::io::IsTerminal::is_terminal(&std::io::stdin());
    if !interactive {
        return Err(setup_bootstrap::auth_instructions_for(AgentKind::Claude).join("\n"));
    }
    eprintln!("  ブラウザが開きます。画面の指示にしたがってログインしてください");
    eprintln!();
    let status =
        tako_core::platform::process::no_console_window(&mut std::process::Command::new(&binary))
            // watchdog-allow: #1129 の A/B 用。製品の既定経路はここを通らない
            .args(["auth", "login"])
            .stdin(std::process::Stdio::inherit())
            .stdout(std::process::Stdio::inherit())
            .stderr(std::process::Stdio::inherit())
            .status()
            .map_err(|e| format!("[3/3] claude auth login を起動できません: {e}"))?;
    if !status.success() {
        return Err(format!(
            "[3/3] ログインが完了しませんでした（exit {}）。\n{}",
            status.code().unwrap_or(-1),
            setup_bootstrap::auth_instructions_for(AgentKind::Claude).join("\n")
        ));
    }
    // 「起動した」ではなく「ログインできた」ことを確かめてから次へ進む
    if !setup_bootstrap::is_authenticated_for(AgentKind::Claude, &binary) {
        return Err(format!(
            "[3/3] ログインを確認できませんでした。\n{}",
            setup_bootstrap::auth_instructions_for(AgentKind::Claude).join("\n")
        ));
    }
    eprintln!("  [OK] ログインしました");
    Ok(())
}

// --- 依存ツールチェック ---

/// ネットワークから取って入れる段（エージェント CLI の公式インストーラ・brew / winget の
/// 依存導入）を走らせてよいか（#1510）。
///
/// GUI の初回起動の自動実行は `--answers` の `install: false` で呼ぶので `Deny` になり、
/// 導入の段は**計画を見せて残り作業にするだけ**で何も取りに行かない。判断は
/// [`InstallGate::from_answers`] の 1 か所で、テストが自動実行の answers から縛る
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InstallGate {
    /// 従来どおり（`--yes` / 非 TTY は同意扱いで入れる・端末なら聞く）
    Allow,
    /// 入れない（残り作業にする）
    Deny,
}

impl InstallGate {
    /// 入れなかった段の 1 行（その場の表示と残り作業の詳細で同じ文面）
    const DENY_NOTE: &'static str = "初回起動の自動実行では導入しません";

    fn from_answers(answers: &SetupAnswers) -> Self {
        if answers.allows_install() {
            Self::Allow
        } else {
            Self::Deny
        }
    }
}

/// 導入の段（[1/3]）で何をするか（**純粋関数**。#1510 の「自動実行はネットワークへ出ない」を
/// テストが縛る口）。`can_run` = tako が公式インストーラの実行を代行できる環境か
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InstallAction {
    /// 入れない（計画を見せて残り作業にする。初回起動の自動実行）
    Skip,
    /// tako は代行できない（導入済みの別の CLI への引き継ぎを試す。端末と同意が要る）
    Handoff,
    /// 公式インストーラを走らせる（端末なら確認を挟む・`--yes` / 非 TTY は同意扱い）
    Run,
}

/// [`InstallAction`] を決める。**`Deny` は代行の可否より先に見る**（引き継ぎ先の CLI に
/// 入れさせるのも導入のうちなので、自動実行ではどちらも起こさない）
fn install_action(gate: InstallGate, can_run: bool) -> InstallAction {
    match (gate, can_run) {
        (InstallGate::Deny, _) => InstallAction::Skip,
        (InstallGate::Allow, false) => InstallAction::Handoff,
        (InstallGate::Allow, true) => InstallAction::Run,
    }
}

/// 依存チェック段の対話の強さ。**2 つは別物**（#1499）。
///
/// #1499 前は 1 つの `interactive` が「依存の導入を聞く」と「FDA / スリープ設定を
/// 見直す」の両方を決めており、標準 `tako setup` では両方とも off だった。
/// 前者は「無い物をいま入れるか」・後者は「既にある設定値を変えるか」で、
/// #262 の質問ゼロが守っているのは後者だけなので、ここで分ける
#[derive(Debug, Clone, Copy)]
struct DepCheckMode {
    /// FDA / スリープ設定の見直しを対話で行うか（`--review` だけ = #262 を壊さない）
    review_settings: bool,
    /// 未検出の CLI 依存をその場で導入するかの判断材料（#1499）
    offer: setup_deps::DepOfferContext,
}

impl DepCheckMode {
    /// `tako setup` 本体。**`--review` かどうかに関わらず**未検出の依存は聞く（#1499）。
    /// `install` が `Deny`（初回起動の自動実行。#1510）なら `--check` と同じ読み取りだけの段になる
    fn for_setup(review: bool, assume_yes: bool, install: InstallGate) -> Self {
        Self {
            review_settings: review && !setup_bootstrap::legacy_mode(),
            offer: setup_deps::DepOfferContext {
                stage_installs: install == InstallGate::Allow,
                review,
                assume_yes,
                stdin_is_terminal: std::io::IsTerminal::is_terminal(&std::io::stdin()),
                legacy: setup_deps::legacy_mode(),
            },
        }
    }
}

/// 依存チェック段の結果。**詰まっても止めない**（#1501）
struct DepCheckOutcome {
    /// 検出したエージェント
    agents: Vec<DetectedAgent>,
    /// チェック後も欠けている必須依存（人へ残る作業）
    missing: Vec<Remaining>,
    /// Tailscale の検出結果（段を終えた後の状態）。末尾の 1 行が検出を引き直さずに使う（#1816）
    tailscale: Option<setup_deps::DepStatus>,
}

/// `[検出]` 行の認証の欄（**純粋関数**）。認証の問い合わせを上限で打ち切った系統は「未認証」と
/// 言わず、環境診断と同じ「認証: 不明（N 秒で応答なし）」（`HealthText::AuthUnknown`）にする（#2942）
fn detected_auth_label(agent: &DetectedAgent, lang: tako_core::i18n::Lang) -> String {
    match (agent.authenticated, agent.auth_unconfirmed_secs) {
        (true, _) => "認証済み".to_string(),
        (false, Some(secs)) => tako_control::HealthText::AuthUnknown { secs }.text_in(lang),
        (false, None) => "未認証".to_string(),
    }
}

/// 依存ツールのチェック段階。検出結果を `[OK]` / `[任意]` / `[不足]` / `[警告]` で表示し、
/// 未導入の CLI 依存は「何を・どの導入器で・どこへ入れるか」を見せて
/// `[y/N]` を聞く（#1499。`--yes` は同意扱い・非 TTY は案内だけで素通り）。
///
/// 戻り値は検出したエージェントと、チェック後も欠けている必須依存を
/// **人へ残る作業として並べたもの**（#1501。ここで setup を止めない）。
///
/// `sleep_guard_answer` = `--answers` の sleep_guard を今の設定へ重ねた値（#1621）。
/// スリープ防止の段はこの中の 1 か所だけが出す
fn run_dependency_check(
    mode: DepCheckMode,
    sleep_guard_answer: Option<SleepGuardValues>,
) -> DepCheckOutcome {
    let (agents, unconfirmed) = detect_agents();
    eprintln!("  エージェント CLI:");
    for agent in &agents {
        let auth = detected_auth_label(agent, tako_core::i18n::lang());
        let plan = agent.plan.as_deref().unwrap_or("プラン不明");
        eprintln!(
            "    [検出] {}: {}（{auth} / {plan}）",
            agent.kind.as_str(),
            display_home_relative(Path::new(&agent.path))
        );
    }
    for (kind, secs) in &unconfirmed {
        eprintln!(
            "    [警告] {}: 確かめられません（ログインシェルが {secs} 秒で応答なし）",
            kind.as_str()
        );
    }
    let mut missing_required: Vec<Remaining> = if agents.is_empty() && !unconfirmed.is_empty() {
        // 見つからないのではなく確かめられなかった（#1533）。導入の案内へ人を送らない
        eprintln!(
            "      .zprofile などのログインシェルの設定が入力を待っていないか確かめてください"
        );
        vec![Remaining::new(RemainingKind::AgentStatusUnknown)]
    } else if agents.is_empty() {
        eprintln!("    [不足] claude / codex / agy のいずれも見つかりません");
        for kind in SetupAgent::ALL {
            eprintln!("      {}: {}", kind.as_str(), kind.install_hint());
        }
        vec![Remaining::new(RemainingKind::AgentMissing)]
    } else {
        Vec::new()
    };
    let states = setup_deps::status();
    let mut installed_bins = Vec::new();
    for state in &states {
        let dep = state.dep;
        // 在るが動かない（tailscale の `--version` が固まる / 非 0 = #1797）。在るので入れ直させないが、
        // 動かないので `[OK]` とも言わない（#1816）。任意依存なので残り作業にも数えない（tako は動く =
        // FR-2.41 の「残り N 件は整わないと tako が動かない詰まりだけ」の線引き）
        // 見つけたパスはホームを `~` に縮めて出す（ほかの行と同じ。#2892）
        if let Some(path) = state.found.as_deref().filter(|_| state.unrunnable()) {
            let path = display_home_relative(Path::new(path));
            eprintln!("  [警告] {}", setup_deps::unrunnable_line(dep.bin, &path));
            eprintln!("      {}", tako_control::tailscale::UNRUNNABLE_HINT);
            continue;
        }
        if let Some(path) = &state.found {
            let path = display_home_relative(Path::new(path));
            eprintln!("  [OK] {}: {path}", dep.bin);
            continue;
        }
        // 検出を上限で打ち切った（#1533）。入っているかもしれないので導入へ進まず、残り作業にもしない
        if let (Some(text), Some(notice)) = (state.unconfirmed_text(), state.unconfirmed()) {
            eprintln!("  [警告] {text}");
            eprintln!("  {notice}");
            continue;
        }
        let (mark, kind) = if dep.required {
            ("[不足]", "必須")
        } else {
            ("[任意]", "任意")
        };
        eprintln!("  {mark} {}: 見つかりません（{kind}）", dep.bin);
        eprintln!("      用途: {}", dep.purpose.ja());
        if !dep.required {
            eprintln!("      無くても tako 自体は動きますが、上記の機能が使えません");
        }
        // 案内 → `[y/N]` → 導入 → 再検出のひと続きは `setup_deps` の 1 実装を通す
        // （#1524）。ここへ表示と入力を組み直すと `tako remote setup` と体験が割れ、
        // 「brew が無い」「非 TTY」「入れたのに引けない」の扱いを 2 か所で持つことに
        // なる（#1509 で直したのがまさにその形）。呼び手が渡すのは段組みの字下げだけ。
        // 再検出も中で済む（`setup_deps::resolve` = 検出と同じ規則 = FR-2.33.8）ので、
        // `Installed` が持つパスは「引けるようになった」ことを確かめた結果
        let stdin = std::io::stdin();
        let mut reader = stdin.lock();
        let mut stderr = std::io::stderr();
        let outcome = setup_deps::offer_and_install(
            state,
            mode.offer,
            &mut setup_deps::DepPromptIo {
                writer: &mut stderr,
                reader: &mut reader,
                indent: "      ",
                // `tako setup` の依存段は日本語（#2365。表示言語に従うのは `--check` だけ）
                lang: tako_core::i18n::Lang::Ja,
            },
        )
        // `Err` は**案内の書き出しが壊れたとき**だけ（導入の失敗は中で警告へ
        // 落ちて `NotInstalled` になる）。伝える先が無いので未導入として先へ進む
        .unwrap_or(setup_deps::DepOutcome::NotInstalled);
        match outcome {
            setup_deps::DepOutcome::Installed(path) => {
                let path = display_home_relative(Path::new(&path));
                eprintln!("  [OK] {}: {path}（インストール完了）", dep.bin);
                installed_bins.push(dep.bin);
            }
            setup_deps::DepOutcome::NotInstalled if dep.required => {
                missing_required.push(Remaining::new(RemainingKind::Dep {
                    bin: dep.bin.to_string(),
                }));
            }
            setup_deps::DepOutcome::NotInstalled => {}
        }
    }
    // Tailscale の検出結果は末尾の 1 行が使い回す（#1816。上限 10 秒の検出を 1 回の実行で
    // 引き直さない）。この段で入れたときだけ、入れた後の状態を引き直す
    let tailscale = states
        .into_iter()
        .find(|state| state.detection.is_some())
        .map(|state| {
            if installed_bins.contains(&state.dep.bin) {
                setup_deps::status_of(state.dep.bin).unwrap_or(state)
            } else {
                state
            }
        });
    // FDA チェック（対象は macOS のみ = 境界 B15 の答え。任意だが強く推奨）
    run_fda_check(mode.review_settings);
    // スリープ防止の設定案内
    run_sleep_guard_check(mode.review_settings, sleep_guard_answer);
    DepCheckOutcome {
        agents,
        missing: missing_required,
        tailscale,
    }
}

/// `tako setup deps [install]`。MCP `tako_setup_deps` と 1:1（#88 / #1057）。
/// `yes` = UAC が出る導入への同意（MCP の `consent`。#2433）
pub fn run_deps(
    action: Option<&str>,
    dep: Option<&str>,
    dry_run: bool,
    yes: bool,
    json: bool,
) -> Result<(), String> {
    let action = action.unwrap_or("status");
    let value = match action {
        "status" => serde_json::json!({
            "deps": setup_deps::status_json(),
            "install_command": "tako setup deps install",
        }),
        // ここだけは `offer_and_install` を通さず `install` を直に呼ぶ（#1524）。
        // 利用者が導入そのものを名指しで打った経路なので、案内も `[y/N]` も要らない
        // （聞き直すのは #322 の逆）。判断（`offer_for`）が要るのは「ついでに勧める」
        // 側 = `tako setup` の依存チェック段と `tako remote setup` の [1/5] だけ。
        // 例外は UAC が出る導入（#2433）: 利用者の同意が要るので、端末なら 1 回だけ聞く（`--yes` で省く）
        "install" => {
            let states = setup_deps::status();
            let tty = std::io::IsTerminal::is_terminal(&std::io::stdin());
            let consent = yes
                || (!dry_run
                    && tty
                    && ask_elevation_consent(&setup_deps::consent_needed(&states, dep)));
            setup_deps::install_in(
                states,
                dep,
                DepInstallOptions {
                    dry_run,
                    // CLI は端末を持つので進捗をそのまま流す
                    interactive: tty,
                    consent,
                },
                tako_core::i18n::Lang::Ja,
            )
            .map_err(tako_control::SetupRefusal::into_ja)?
        }
        other => {
            return Err(format!(
                "不明な action: {other:?}（status / install のいずれか）"
            ))
        }
    };
    if json {
        println!("{}", crate::pretty_json(&value));
        return Ok(());
    }
    print_deps_human(action, &value);
    Ok(())
}

/// UAC が出る導入への同意を 1 回だけ聞く（#2433。対象が無ければ聞かない = false）。
/// y / yes だけを同意と読む（読めない入力・空は同意しない）
fn ask_elevation_consent(bins: &[&str]) -> bool {
    if bins.is_empty() {
        return false;
    }
    eprintln!(
        "次の依存の導入では Windows の管理者の確認（UAC）が出ます: {}",
        bins.join(" / ")
    );
    eprint!("続けますか？ [y/N]: ");
    let _ = std::io::Write::flush(&mut std::io::stderr());
    let mut input = String::new();
    if std::io::stdin().read_line(&mut input).is_err() {
        eprintln!();
        return false;
    }
    matches!(input.trim().to_ascii_lowercase().as_str(), "y" | "yes")
}

fn print_deps_human(action: &str, value: &serde_json::Value) {
    if action == "status" {
        eprintln!("任意依存ツールの状態");
        eprintln!("─────────────────");
        for dep in value["deps"].as_array().into_iter().flatten() {
            let bin = dep["bin"].as_str().unwrap_or("?");
            // 検出を上限で打ち切った（#1533）。見つからないとも導入方法とも言わない
            if let Some(secs) = dep["lookup_timeout"]["waited_secs"].as_u64() {
                eprintln!("  [警告] {bin}: 確認できません（ログインシェルが {secs} 秒で応答なし）");
                continue;
            }
            // 在るが動かない（#1816）。`[OK]` と言わず、入れ直しも勧めない（依存段と同じ文面）
            if let (Some(false), Some(path)) = (dep["runnable"].as_bool(), dep["found"].as_str()) {
                let path = display_home_relative(Path::new(path));
                eprintln!("  [警告] {}", setup_deps::unrunnable_line(bin, &path));
                eprintln!("      {}", tako_control::tailscale::UNRUNNABLE_HINT);
                continue;
            }
            match dep["found"].as_str() {
                // JSON（`--json`）の found は絶対パスのまま。人向けの行だけ縮める（#2892）
                Some(path) => {
                    let path = display_home_relative(Path::new(path));
                    eprintln!("  [OK] {bin}: {path}");
                }
                None => {
                    eprintln!("  [任意] {bin}: 見つかりません");
                    if let Some(purpose) = dep["purpose"].as_str() {
                        eprintln!("      用途: {purpose}");
                    }
                    if let Some(command) = dep["install_command"].as_str() {
                        if dep["can_run"].as_bool() == Some(true) {
                            eprintln!(
                                "      いま入れる: tako setup deps install   （{command} 相当）"
                            );
                            // #2433: UAC が出るものは、導入の前に 1 回だけ同意を聞く
                            if dep["privilege"].as_str() == Some("elevated") {
                                eprintln!("      導入では Windows の管理者の確認（UAC）が出ます");
                            }
                        } else {
                            eprintln!("      導入方法: {command}");
                        }
                    }
                }
            }
        }
        return;
    }
    if value["performed"].as_bool() != Some(true) {
        eprintln!("実行はしていません（--dry-run）。実行される内容:");
        for plan in value["planned"].as_array().into_iter().flatten() {
            eprintln!(
                "  - {}: {}",
                plan["bin"].as_str().unwrap_or("?"),
                plan["command"].as_str().unwrap_or("?")
            );
        }
    } else {
        for done in value["installed"].as_array().into_iter().flatten() {
            eprintln!(
                "  [OK] {}: {}（インストール完了）",
                done["bin"].as_str().unwrap_or("?"),
                done["path"].as_str().unwrap_or("?")
            );
        }
    }
    // 飛ばしたものは理由つきで必ず出す（黙って何もしない、をしない）
    for skip in value["skipped"].as_array().into_iter().flatten() {
        eprintln!(
            "  [skip] {}: {}",
            skip["bin"].as_str().unwrap_or("?"),
            skip["detail"].as_str().unwrap_or("?")
        );
    }
}

/// `--review` の対話: Claude Code の画面の UI の雛形（3 択）とボタンを選ぶ（#1960）。
/// 選んだ結果は `--answers` の `mod_ui` と**同じ形**（[`UiAnswers`]）にして、同じ 1 実装で当てる。
/// どちらも Enter なら何も変えない（`None`）。読めない入力はその問いだけ今のままにする
fn review_mod_ui() -> Option<tako_core::claude_mod_ui::UiAnswers> {
    use tako_core::claude_mod_ui::{
        ButtonKind, ButtonSpec, Preset, SlashCommand, TakoOp, UiAnswers, Vocab, MAX_BUTTONS,
    };
    use tako_core::i18n::Lang;
    let read_line = || {
        let mut input = String::new();
        std::io::stdin().read_line(&mut input).ok()?;
        Some(input.trim().to_string())
    };
    let current = tako_control::claude_mod_ui::default_path()
        .map(|p| tako_control::claude_mod_ui::load(&p).config)
        .unwrap_or_default();
    eprintln!();
    eprintln!(
        "  Claude Code の画面の UI（tako mod の帯・ボタン・バー）: {}",
        tako_control::claude_mod_ui::summary(&current)
    );
    // setup の対話の枠は日本語なので、説明も日本語で引く（1 行に日英を混ぜない。#2365）
    for (i, preset) in Preset::ALL.iter().enumerate() {
        eprintln!("      [{}] {}", i + 1, preset.describe_in(Lang::Ja));
    }
    eprint!("      雛形を選択 [1-3]（Enter で今のまま）: ");
    let mut answers = UiAnswers::default();
    match read_line().as_deref() {
        Some("") | None => {}
        Some(choice) => match choice
            .parse::<usize>()
            .ok()
            .and_then(|n| Preset::ALL.get(n.wrapping_sub(1)))
        {
            Some(preset) => answers.preset = Some(preset.as_str().to_string()),
            None => eprintln!("      不明な選択: {choice}。雛形は今のまま"),
        },
    }
    // ボタンの候補: 組み込みコマンド → tako の操作（shell / prompt は `tako mod ui button add` で）
    let mut candidates: Vec<(ButtonKind, &'static str, &'static str)> = SlashCommand::ALL
        .iter()
        .map(|c| (ButtonKind::Slash, c.as_str(), c.describe_in(Lang::Ja)))
        .collect();
    candidates.extend(
        TakoOp::ALL
            .iter()
            .map(|o| (ButtonKind::Tako, o.as_str(), o.describe_in(Lang::Ja))),
    );
    eprintln!("      ボタン（{MAX_BUTTONS} 個まで。左から並ぶ）:");
    for (i, (kind, value, about)) in candidates.iter().enumerate() {
        let shown = match kind {
            ButtonKind::Slash => format!("/{value}"),
            _ => value.to_string(),
        };
        eprintln!("        [{:>2}] {shown:<26} {about}", i + 1);
    }
    eprintln!(
        "      （コマンドの実行・文の入力のボタンは後から tako mod ui button add shell|prompt …）"
    );
    eprint!("      ボタンを選択 [番号をカンマ区切り]（Enter で雛形・今のまま）: ");
    match read_line().as_deref() {
        Some("") | None => {}
        Some(choice) => {
            let picked: Option<Vec<ButtonSpec>> = choice
                .split(|c: char| c == ',' || c.is_whitespace())
                .filter(|w| !w.is_empty())
                .map(|w| {
                    let (kind, value, _) =
                        candidates.get(w.parse::<usize>().ok()?.checked_sub(1)?)?;
                    Some(ButtonSpec {
                        kind: Some(kind.as_str().to_string()),
                        value: value.to_string(),
                        ..ButtonSpec::default()
                    })
                })
                .collect();
            match picked {
                Some(list) if list.len() <= MAX_BUTTONS => answers.buttons = Some(list),
                Some(_) => eprintln!("      ボタンは {MAX_BUTTONS} 個まで。ボタンは今のまま"),
                None => eprintln!("      読めない番号がある: {choice}。ボタンは今のまま"),
            }
        }
    }
    if let Err(e) = tako_core::claude_mod_ui::check_answers(&answers) {
        // setup の対話の枠は日本語なので、断りも日本語で引く（1 行に日英を混ぜない。#2365）
        eprintln!("      {}。今のまま", e.text_in(tako_core::i18n::Lang::Ja));
        return None;
    }
    (!answers.is_empty()).then_some(answers)
}

/// スリープ防止の mode / power の組
type SleepGuardValues = (
    tako_control::sleep_guard::SleepGuardMode,
    tako_control::sleep_guard::PowerCondition,
);

/// `--answers` の sleep_guard を今の値へ重ねる（#1621）。答えが無い・中身が空なら `None`。
///
/// 段の表示（[`run_sleep_guard_check`]）と書き込み（[`apply_sleep_guard_answers`]）が
/// **同じこの値**を使うので、表示した値と書いた値がずれない
fn sleep_guard_from_answers(
    current: SleepGuardValues,
    answers: Option<&tako_control::setup::SetupSleepGuardAnswers>,
) -> Result<Option<SleepGuardValues>, String> {
    let Some(answers) = answers.filter(|a| a.mode.is_some() || a.power.is_some()) else {
        return Ok(None);
    };
    let (mut mode, mut power) = current;
    if let Some(value) = answers.mode.as_deref() {
        mode = tako_control::sleep_guard::SleepGuardMode::from_str_opt(value)
            .ok_or_else(|| format!("不正な sleep_guard.mode: {value}"))?;
    }
    if let Some(value) = answers.power.as_deref() {
        power = tako_control::sleep_guard::PowerCondition::from_str_opt(value)
            .ok_or_else(|| format!("不正な sleep_guard.power: {value}"))?;
    }
    Ok(Some((mode, power)))
}

/// スリープ防止の段の見出し（対話の前まで）。`answered` は `--answers` を重ねた値。
///
/// **setup の出力でスリープ防止の状態を出すのはここだけ**（#1621）。#1621 前は
/// `--answers` に sleep_guard があると、この段が当てる前の値と「設定変更:」の案内を出し、
/// 後段の書き込みが `[input]` の行をもう 1 度出していた（MCP `tako_setup` も同じ経路）
fn sleep_guard_stage_lines(
    current: SleepGuardValues,
    answered: Option<SleepGuardValues>,
    interactive: bool,
) -> Vec<String> {
    if let Some((mode, power)) = answered {
        return vec![
            String::new(),
            format!(
                "  [input] スリープ防止: mode={}, power={}",
                mode.as_str(),
                power.as_str()
            ),
        ];
    }
    let (mode, power) = current;
    let mut lines = vec![
        String::new(),
        format!(
            "  スリープ防止: mode={}, power={}",
            mode.as_str(),
            power.as_str()
        ),
    ];
    if !interactive {
        lines.push(
            "      設定変更: tako sleep-guard set --mode <mode> --power <condition>".to_string(),
        );
    }
    lines
}

/// スリープ防止（Issue #173）の設定案内。
/// L0〜L3 の段階式で、ユーザーの利用スタイルに合わせたスリープ防止を設定する。
/// `--answers` で値が決まっているときは、その値を出すだけで聞かない（答えが正。#1621）
fn run_sleep_guard_check(interactive: bool, answered: Option<SleepGuardValues>) {
    let settings = tako_control::settings::load();
    let mode = settings.sleep_guard_mode;
    let power = settings.sleep_guard_power;
    for line in sleep_guard_stage_lines((mode, power), answered, interactive) {
        eprintln!("{line}");
    }
    if !interactive || answered.is_some() {
        return;
    }
    eprintln!("      エージェントが長時間動いている間に PC がスリープすると作業が止まります。");
    eprintln!("      スリープ防止の稼働レベルを選んでください:");
    eprintln!();
    eprintln!("      [0] OS 任せ（機能オフ）");
    eprintln!("      [1] AC 接続時のみアイドルスリープ防止（推奨）");
    eprintln!("      [2] バッテリー時もアイドルスリープ防止（電池消耗に注意）");
    eprintln!("      [3] 蓋閉じでも稼働（案内のみ — 手動設定が必要）");
    eprintln!();
    let current_level = match (mode, power) {
        (tako_control::sleep_guard::SleepGuardMode::Off, _) => 0,
        (_, tako_control::sleep_guard::PowerCondition::AcOnly) => 1,
        (_, tako_control::sleep_guard::PowerCondition::Always) => 2,
    };
    eprint!("      レベルを選択 [0-3]（現在: L{current_level}、Enter でスキップ）: ");
    let mut input = String::new();
    if std::io::stdin().read_line(&mut input).is_err() {
        return;
    }
    let choice = input.trim();
    if choice.is_empty() {
        eprintln!("      現在の設定を維持します");
        return;
    }
    use tako_control::sleep_guard::{PowerCondition, SleepGuardMode};
    // キー入力を待つ前に読んだ値へ重ねて書くと、待つ間の GUI の保存を消す。選んだ欄だけを
    // 錠の内側で読み直した設定へ当てる（#3046）。L0 は電源の条件を変えない（修正前と同じ）
    let (mode, power): (SleepGuardMode, Option<PowerCondition>) = match choice {
        "0" => {
            eprintln!("      [OK] L0: スリープ防止を無効にしました（OS 任せ）");
            (SleepGuardMode::Off, None)
        }
        "1" => {
            eprintln!("      [OK] L1: AC 接続時のみ、エージェント稼働中にスリープを防止します");
            (
                SleepGuardMode::WhileAgentsRunning,
                Some(PowerCondition::AcOnly),
            )
        }
        "2" => {
            eprintln!("      [OK] L2: バッテリー時もエージェント稼働中にスリープを防止します");
            eprintln!("      [警告] 電池消耗が速くなります。AC 接続での利用を推奨します");
            (
                SleepGuardMode::WhileAgentsRunning,
                Some(PowerCondition::Always),
            )
        }
        "3" => {
            eprintln!("      [OK] L3: L1 の設定を適用しました（AC 接続時のみ防止）");
            eprintln!();
            eprintln!("      蓋閉じでの継続稼働:");
            eprintln!("      ─────────────────────────────────────────────");
            eprintln!("      tako sleep-guard install-lid-sleep");
            eprintln!("        初回のみ管理者パスワードが必要。以後 tako が");
            eprintln!("        エージェント稼働中だけ自動で蓋閉じ継続を有効にします。");
            eprintln!("        解除: tako sleep-guard remove-lid-sleep");
            eprintln!("      ─────────────────────────────────────────────");
            (
                SleepGuardMode::WhileAgentsRunning,
                Some(PowerCondition::AcOnly),
            )
        }
        other => {
            eprintln!("      不明な選択: {other}。現在の設定を維持します");
            return;
        }
    };
    let saved = tako_control::settings::mutate(|s| {
        s.sleep_guard_mode = mode;
        if let Some(power) = power {
            s.sleep_guard_power = power;
        }
    });
    if let Err(e) = saved {
        eprintln!("      [警告] 設定の保存に失敗: {e}");
    }
}

/// FDA（フルディスクアクセス）の案内ステップ。
/// macOS の TCC（Transparency, Consent, and Control）による「ほかのアプリからの
/// データへのアクセス権を求められています」ダイアログを一括で消す方法を案内する。
/// 対象外の OS（TCC 相当が無い）では何も出さない。その判断は境界 B15 の答え
/// `platform::fda::supported` の 1 か所が持つ（#2859。以前は呼び出しと定義が `cfg` で包まれていた）
fn run_fda_check(interactive: bool) {
    if !tako_control::platform::fda::supported() {
        return;
    }
    if tako_control::fda::is_granted() {
        eprintln!("  [OK] フルディスクアクセス: 付与済み（許可ダイアログは表示されません）");
        return;
    }
    eprintln!("  [任意] フルディスクアクセス: 未付与（推奨）");
    eprintln!("      macOS が「tako.app から、ほかのアプリからのデータへのアクセス権を");
    eprintln!("      求められています」と頻繁に表示する原因です。フルディスクアクセスを");
    eprintln!("      付与すると、このダイアログが出なくなります。");
    eprintln!(
        "      設定方法: システム設定 → プライバシーとセキュリティ → フルディスクアクセス → tako を追加"
    );
    if !interactive {
        eprintln!("      付与方法: tako fda open でシステム設定を開き、tako を追加してください");
        return;
    }
    eprint!("      今すぐシステム設定を開きますか？ [y/N]: ");
    let mut input = String::new();
    if std::io::stdin().read_line(&mut input).is_err() {
        return;
    }
    let answer = input.trim().to_ascii_lowercase();
    if answer != "y" && answer != "yes" {
        eprintln!("      スキップしました（後から tako fda open で設定画面を開けます）");
        return;
    }
    if let Err(e) = tako_control::fda::open_settings() {
        eprintln!("      [警告] {e}");
        return;
    }
    eprintln!(
        "      システム設定を開きました。tako を「フルディスクアクセス」に追加してください。"
    );
    // 打鍵の表記は正本から引く（この経路は macOS 限定だが、案内へ直書きしない = #1203）
    let quit_key =
        tako_core::platform::keys::quit(tako_core::platform::support::Platform::current());
    eprintln!(
        "      [警告] 付与後、tako アプリの再起動が必要です（{quit_key} で終了 → 再度起動）。"
    );
    eprintln!("        再起動するまで許可ダイアログが表示され続けることがあります。");

    // 再チェック（FDA は再起動後に有効になるため通常ここでは検出できないが、
    // 過去に付与済みで検出が遅延していた場合は拾える）
    eprintln!();
    eprint!("      設定しましたか？ 確認します... ");
    // 設定画面での操作を待つ猶予
    std::thread::sleep(std::time::Duration::from_secs(2));
    if tako_control::fda::is_granted() {
        eprintln!("[OK] 付与を確認しました。tako を再起動すると反映されます。");
    } else {
        eprintln!("まだ検出できません。");
        eprintln!("        付与後に tako を再起動すれば反映されます。今は先に進みます。");
    }
}

fn run_setup_mcp() -> Result<(), String> {
    let tako_bin = tako_control::dispatch::resolve_tako_binary();
    let scope = tako_control::dispatch::McpScope::User;
    match tako_control::dispatch::setup_mcp(&tako_bin, &scope) {
        Ok(result) => {
            let home = tako_core::paths::home_dir();
            for line in claude_mcp_lines(&result, &tako_bin, home.as_deref()) {
                eprintln!("{line}");
            }
            Ok(())
        }
        Err(e) => Err(format!("MCP 設定の追加に失敗: {e}")),
    }
}

/// Claude の MCP 登録の結果の行（`tako setup` の端末の出力）。
///
/// パスは**ほかの行と同じくホームを `~` に縮める**（#2892）。この行だけ
/// `target_path.display()` のままで、初回起動の「セットアップを実行」の画面・録画に
/// 実ユーザー名入りの `/Users/<名前>/.claude.json` が出ていた。縮めるのは表示だけで、
/// 書き先（`dispatch::mcp_target_path`）と MCP / `--json` の応答の値は絶対パスのまま。
/// ホームを引数で受けるのは、env を書き換えずにテストで行の字面を確かめるため
fn claude_mcp_lines(
    result: &tako_control::dispatch::SetupMcpResult,
    tako_bin: &str,
    home: Option<&Path>,
) -> Vec<String> {
    let short = |path: &str| tako_core::paths::shorten_home_with(path, home);
    let mut lines = Vec::new();
    if result.repaired {
        let old = result
            .old_command
            .as_deref()
            .map_or("(不明)".to_string(), short);
        lines.push("  [修復] MCP: 登録パスが消失していたため付け替えました".to_string());
        lines.push(format!("         旧: {old}"));
        lines.push(format!("         新: {}", short(tako_bin)));
    } else if result.already_existed {
        lines.push("  MCP: 既に設定されています".to_string());
    } else {
        lines.push(format!(
            "  MCP: 設定を追加しました（{}）",
            short(&result.target_path.to_string_lossy())
        ));
    }
    if result.legacy_cleaned {
        lines.push("  [掃除] 旧 settings.json の無効な MCP 設定を除去しました".to_string());
    }
    // #3061: 掃除できなかった理由を捨てない（登録は済んでいるので setup は止めない）。
    // 理由の文のパスもほかの行と同じくホームを `~` に縮める（#2892）
    if let Some(e) = &result.legacy_clean_error {
        lines.push(format!(
            "  [警告] 旧 settings.json の無効な MCP 設定を除去できませんでした: {}",
            refusal_with_short_paths(e, &short).text_in(tako_core::i18n::Lang::Ja)
        ));
    }
    lines
}

/// 断りのパスの欄だけホームを `~` に縮めた写し（表示用。#2892 / #3061）。
/// 旧 settings.json の掃除が返しうる断り（読めない・書けない・競合）だけを縮め、ほかはそのまま
fn refusal_with_short_paths(
    e: &tako_control::SetupRefusal,
    short: &dyn Fn(&str) -> String,
) -> tako_control::SetupRefusal {
    use tako_control::SetupRefusal as S;
    match e.clone() {
        S::McpConfigRead { path, error } => S::McpConfigRead {
            path: short(&path),
            error,
        },
        S::McpConfigWrite { path, error } => S::McpConfigWrite {
            path: short(&path),
            error,
        },
        S::McpConfigContended { path, attempts } => S::McpConfigContended {
            path: short(&path),
            attempts,
        },
        other => other,
    }
}

/// 検出済みの全エージェントへ tako MCP を登録する（#979）。
///
/// **選択したエージェントだけに絞らない**: 推奨プロファイルは `worker_agents` に
/// 複数を並べるので（`recommended_profile`）、worker として使う CLI からも
/// tako のツールが見えないと設計原則 5「AI フルコントロール」が破れる。
/// 個別の失敗は setup 全体を止めず理由を出し（未導入の CLI はそもそも列挙されない）、
/// **通らなかったぶんは残り作業として返す**（#1501。claude の登録失敗も
/// 以前は setup 全体を落としていた）。
///
/// 未認証でも `claude mcp add --scope user` は通る（実 claude 2.1.258 / 隔離 HOME /
/// `loggedIn:false` で実測）ので、ログイン待ちでも MCP 登録はここで済む
fn configure_agent_mcp(agents: &[DetectedAgent]) -> Vec<Remaining> {
    let mut remaining = Vec::new();
    // claude は登録の健全性まで見て修復する（従来経路。回帰させない）
    if let Some(claude) = agents.iter().find(|a| a.kind == SetupAgent::Claude) {
        let (registered, healthy) = tako_control::agent_mcp::claude_health_with(&claude.path);
        if registered && healthy {
            eprintln!("  [OK] Claude MCP: tako が登録済み");
        } else {
            if registered {
                eprintln!("  [警告] Claude MCP: 登録パスが消失しています。修復します");
            } else {
                eprintln!("  [設定] Claude MCP を自動登録します");
            }
            if let Err(e) = run_setup_mcp() {
                eprintln!("  [警告] {e}");
                remaining.push(Remaining::with_detail(
                    RemainingKind::Mcp {
                        agent: "claude".to_string(),
                    },
                    vec![e],
                ));
            }
        }
    }

    let tako_bin = tako_control::dispatch::resolve_tako_binary();
    for agent in agents {
        let kind = match agent.kind {
            SetupAgent::Codex => tako_control::orchestrator::agent::WorkerAgent::Codex,
            SetupAgent::Agy => tako_control::orchestrator::agent::WorkerAgent::Agy,
            SetupAgent::Claude => continue,
        };
        match tako_control::agent_mcp::register(kind, &tako_bin) {
            Ok(result) if !result.configured => {
                eprintln!("  [OK] {} MCP: tako が登録済み", kind.as_str());
            }
            Ok(result) if result.repaired => {
                eprintln!(
                    "  [修復] {} MCP: 登録パスが消失していたため付け替えました",
                    kind.as_str()
                );
            }
            Ok(_) => {
                eprintln!("  [設定] {} MCP に tako を登録しました", kind.as_str());
            }
            // setup 全体は止めない（他の設定は進めたい）が、無言にはしない
            Err(e) => {
                // setup の枠は日本語なので、断りも日本語で引く（表示言語の Display は dispatch 用。#2365）
                let e = e.text_in(tako_core::i18n::Lang::Ja);
                eprintln!("  [警告] {} MCP: {e}", kind.as_str());
                remaining.push(Remaining::with_detail(
                    RemainingKind::Mcp {
                        agent: kind.as_str().to_string(),
                    },
                    vec![e],
                ));
            }
        }
    }
    if agents.iter().any(|a| a.kind == SetupAgent::Codex) {
        eprintln!("         codex は master 起動時にも一時設定を注入します");
    }
    remaining
}

// --- リソース書き出し ---

fn write_resource(dir: &Path, rel_path: &str, content: &str) -> Result<(), String> {
    let path = dir.join(rel_path);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("ディレクトリの作成に失敗 ({}): {e}", parent.display()))?;
    }
    std::fs::write(&path, content)
        .map_err(|e| format!("ファイルの書き出しに失敗 ({}): {e}", path.display()))
}

fn write_all_resources(setup_dir: &Path) -> Result<(), String> {
    for (rel_path, content) in RECOMMENDED_SECTIONS {
        write_resource(setup_dir, rel_path, content)?;
    }
    write_resource(setup_dir, "templates/config-default.yaml", CONFIG_DEFAULT)?;
    write_resource(
        setup_dir,
        "templates/instructions-default.md",
        INSTRUCTIONS_DEFAULT,
    )?;
    // setup changelog の全履歴（setup エージェントが Read できるように毎回最新を展開）
    write_resource(setup_dir, "changes.yaml", CHANGES_YAML)?;
    Ok(())
}

// --- アップデート追従（Issue #94） ---

/// pending-changes.md のパス（setup ディレクトリ直下。setup エージェントが Read する）
fn pending_changes_path(setup_dir: &Path) -> PathBuf {
    setup_dir.join("pending-changes.md")
}

/// 未適用の変更一覧を CLI に表示する
fn print_pending_changes(pending: &[SetupChange], applied_revision: u32) {
    eprintln!(
        "  [情報] 前回のセットアップ（rev {applied_revision}）以降、アップデートで setup に {} 件の変更が入っています:",
        pending.len()
    );
    for change in pending {
        let kind = match change.kind {
            ChangeKind::Auto => "自動適用",
            ChangeKind::Guided => "対話で個別確認",
        };
        eprintln!(
            "      [rev {} / v{} / {kind}] {}",
            change.revision, change.version, change.title
        );
    }
}

/// 未適用の変更に応じて pending-changes.md を書き出す / 追従不要なら消す（stale 防止）
fn sync_pending_changes_file(
    setup_dir: &Path,
    pending: &[SetupChange],
    applied_revision: u32,
) -> Result<(), String> {
    let path = pending_changes_path(setup_dir);
    if pending.is_empty() {
        if path.is_file() {
            std::fs::remove_file(&path)
                .map_err(|e| format!("pending-changes.md の削除に失敗: {e}"))?;
        }
        return Ok(());
    }
    let md = tako_control::setup::render_pending_markdown(pending, applied_revision);
    std::fs::write(&path, md).map_err(|e| format!("pending-changes.md の書き出しに失敗: {e}"))
}

fn select_setup_agent(
    agents: &[DetectedAgent],
    previous: Option<&str>,
    reuse_previous: bool,
    assume_yes: bool,
) -> Result<(SetupAgent, SetupValueSource), String> {
    match agents {
        [] => Err("エージェント CLI が見つかりません".into()),
        [only] => {
            if let Some(previous) = previous.filter(|value| *value != only.kind.as_str()) {
                eprintln!(
                    "  [detected] setup agent: {}（previous: {previous} は利用不可。検出値を優先）",
                    only.kind.as_str()
                );
                return Ok((only.kind, SetupValueSource::Detected));
            }
            let state = if only.authenticated {
                "認証済み CLI は 1 つ"
            } else {
                "検出された CLI は 1 つ"
            };
            eprintln!(
                "  [detected] setup agent: {}（{state}）",
                only.kind.as_str()
            );
            Ok((only.kind, SetupValueSource::Detected))
        }
        _ => {
            if reuse_previous {
                if let Some(previous_kind) = previous.and_then(SetupAgent::parse) {
                    if agents
                        .iter()
                        .any(|agent| agent.kind == previous_kind && agent.authenticated)
                    {
                        eprintln!("  [previous] setup agent: {}", previous_kind.as_str());
                        return Ok((previous_kind, SetupValueSource::Previous));
                    }
                    eprintln!(
                        "  [情報] previous setup agent `{}` は現在利用できないため、再選択します",
                        previous_kind.as_str()
                    );
                }
            }
            if assume_yes {
                let index = default_agent_index(agents);
                let selected = agents[index - 1].kind;
                eprintln!("  [default] setup agent: {}", selected.as_str());
                return Ok((selected, SetupValueSource::Default));
            }
            eprintln!();
            eprintln!("セットアップを進めるエージェントを選択してください:");
            for (index, agent) in agents.iter().enumerate() {
                // 打ち切った系統は「未認証」と言わない（#2942。`[検出]` の行と同じ欄）
                let auth = detected_auth_label(agent, tako_core::i18n::lang());
                eprintln!("  {}) {}（{auth}）", index + 1, agent.kind.as_str());
            }
            // 未導入の系統も見せる（選べないが「他にもある」ことは伝える。#1002）
            print_missing_agents(agents);
            let default_index = default_agent_index(agents);
            eprint!("選択 [{default_index}]: ");
            let mut input = String::new();
            let _ = std::io::stdin().read_line(&mut input);
            let source = if input.trim().is_empty() {
                SetupValueSource::Default
            } else {
                SetupValueSource::Input
            };
            choose_setup_agent(agents, input.trim()).map(|agent| (agent, source))
        }
    }
}

/// 未導入の系統（**選択肢には出す**が選べない。#1002 スコープ 1）。
/// 「そもそも選択肢として存在することを知らせる」のが目的で、選ぶと
/// #983 の導入案内（理由 + 次の一手）が返る
fn missing_agents(detected: &[DetectedAgent]) -> Vec<SetupAgent> {
    SetupAgent::ALL
        .into_iter()
        .filter(|kind| !detected.iter().any(|agent| agent.kind == *kind))
        .collect()
}

/// 未導入の系統を選択肢として並べる（番号は検出済みの後ろに続く）
fn print_missing_agents(detected: &[DetectedAgent]) {
    use tako_control::orchestrator::agent_cli;
    for (offset, kind) in missing_agents(detected).iter().enumerate() {
        // #983: 案内の正本はマトリクスの系統（`agent_support::Agent`）で引く
        let guidance = tako_core::agent_support::Agent::parse(worker_agent_of(*kind).as_str())
            .map(agent_cli::guidance)
            .unwrap_or_else(|| agent_cli::guidance(tako_core::agent_support::Agent::Claude));
        let hint = guidance
            .command
            .map(|cmd| format!("導入: {cmd}"))
            .or_else(|| guidance.manual.map(|note| note.text().to_string()))
            .unwrap_or_else(|| "導入して PATH へ通す".to_string());
        eprintln!(
            "  {}) {}（未導入 — {hint}）",
            detected.len() + offset + 1,
            kind.as_str()
        );
    }
}

fn default_agent_index(agents: &[DetectedAgent]) -> usize {
    agents
        .iter()
        .position(|agent| agent.authenticated)
        .unwrap_or(0)
        + 1
}

fn choose_setup_agent(agents: &[DetectedAgent], input: &str) -> Result<SetupAgent, String> {
    let selected = if input.is_empty() {
        default_agent_index(agents)
    } else {
        input
            .parse::<usize>()
            .map_err(|_| "選択は番号で入力してください".to_string())?
    };
    if let Some(agent) = agents.get(selected.saturating_sub(1)) {
        return Ok(agent.kind);
    }
    // 検出済みの後ろに並べた未導入の系統を選んだ場合は、理由 + 次の一手を返す（#1002 / #983）
    let missing = missing_agents(agents);
    if let Some(kind) = selected
        .checked_sub(agents.len() + 1)
        .and_then(|offset| missing.get(offset))
    {
        use tako_control::orchestrator::agent_cli::{AgentCliError, AgentCliProblem};
        return Err(AgentCliError {
            agent: worker_agent_of(*kind),
            problem: AgentCliProblem::NotFound,
        }
        .message());
    }
    Err(format!(
        "選択範囲は 1〜{} です",
        agents.len() + missing.len()
    ))
}

/// 認証済み CLI に対応するプロバイダと検出プランだけを返す。
/// 未導入・未認証のプロバイダを質問対象へ混ぜない（Issue #262 方針 A）。
fn detected_provider_plans(agents: &[DetectedAgent]) -> Vec<(Provider, Option<String>)> {
    agents
        .iter()
        .filter(|agent| agent.authenticated)
        .map(|agent| (agent.kind.provider(), agent.plan.clone()))
        .collect()
}

/// `read_line` はプランの問い（`--review` の対話だけ）の答えを 1 行読む。
/// 本番は標準入力（[`read_stdin_line`]）、テストは答えを注入する
fn collect_provider_plans(
    agents: &[DetectedAgent],
    previous: &BTreeMap<String, String>,
    reuse_previous: bool,
    assume_yes: bool,
    read_line: &mut dyn FnMut() -> String,
) -> BTreeMap<String, ResolvedSetupValue> {
    let mut plans = if reuse_previous {
        previous
            .iter()
            .map(|(provider, plan)| {
                (
                    provider.clone(),
                    resolve_setup_value(None, Some(plan), None)
                        .expect("previous があれば必ず解決できる"),
                )
            })
            .collect()
    } else {
        BTreeMap::new()
    };
    for (provider, detected) in detected_provider_plans(agents) {
        let previous_plan = previous.get(provider.as_str()).map(String::as_str);
        let resolved = match detected.as_deref() {
            // Claude の status は max の倍率を返さない。前回倍率がなければ安全な max
            // （固定モデルを選ばない）へ丸め、--review 時だけ詳細を聞く。
            Some("max") if provider == Provider::Claude => {
                // 保てる前回値は max 系だけ（pro 等は検出値 max と食い違うので検出値を優先）。
                // `--review` の既定もこれを使う = Enter を押し続けた結果が標準 setup と揃う（#1506）
                let keep = previous_plan.filter(|plan| CLAUDE_MAX_CHOICES.contains(plan));
                if let Some(plan) = keep.filter(|_| reuse_previous) {
                    eprintln!(
                        "  [previous] {} プラン: {plan}（detected: max）",
                        provider.label()
                    );
                    resolve_setup_value(None, Some(plan), None)
                        .expect("previous があれば必ず解決できる")
                } else {
                    if let Some(previous_plan) = previous_plan.filter(|_| reuse_previous) {
                        eprintln!(
                            "  [detected] {} プラン: max（previous: {previous_plan}。検出値を優先）",
                            provider.label()
                        );
                    }
                    prompt_plan(provider, Some("max"), keep, assume_yes, read_line)
                }
            }
            Some(plan) => {
                let resolved =
                    resolve_setup_value(Some(plan), previous_plan.filter(|_| reuse_previous), None)
                        .expect("detected があれば必ず解決できる");
                if let Some(previous) = resolved.previous.as_deref() {
                    eprintln!(
                        "  [{}] {} プラン: {}（previous: {previous}。検出値を優先）",
                        resolved.source.label(),
                        provider.label(),
                        resolved.value
                    );
                } else {
                    eprintln!(
                        "  [{}] {} プラン: {}",
                        resolved.source.label(),
                        provider.label(),
                        resolved.value
                    );
                }
                resolved
            }
            None if reuse_previous && previous_plan.is_some() => {
                let resolved = resolve_setup_value(None, previous_plan, None)
                    .expect("previous があれば必ず解決できる");
                eprintln!(
                    "  [{}] {} プラン: {}",
                    resolved.source.label(),
                    provider.label(),
                    resolved.value
                );
                resolved
            }
            None => prompt_plan(provider, None, previous_plan, assume_yes, read_line),
        };
        plans.insert(provider.as_str().to_string(), resolved);
    }
    plans
}

/// Claude Max 検出時の倍率の選択肢（番号順）。標準 setup が前回値を引き継ぐかの判定も
/// これを引く（「max 系」の一覧を 2 か所に書かない）。末尾の `max` が「不明」
const CLAUDE_MAX_CHOICES: &[&str] = &["max-5x", "max-20x", "max"];

/// プランの問い 1 つぶん（Issue #1506）。**表示と「番号 → 値」を 1 か所に持つ**ので、
/// 既定の番号を前回値から引いても、表示の番号と保存される値がずれない
struct PlanQuestion {
    heading: &'static str,
    /// 選択肢の表示行（1 行に複数並べてよい）
    lines: &'static [&'static str],
    /// 番号 `i + 1` で保存される値。**末尾が「不明」**（前回値が無いときの既定）
    choices: &'static [&'static str],
}

fn plan_question(provider: Provider, detected: Option<&str>) -> PlanQuestion {
    match provider {
        Provider::Claude if detected == Some("max") => PlanQuestion {
            heading: "Claude Max を検出しました。契約倍率を選んでください:",
            lines: &["  1) Max 5x", "  2) Max 20x", "  3) 不明"],
            choices: CLAUDE_MAX_CHOICES,
        },
        Provider::Claude => PlanQuestion {
            heading: "Claude のプランを選んでください:",
            lines: &[
                "  1) Free / 未契約  2) Pro  3) Max 5x  4) Max 20x",
                "  5) Team / Enterprise  6) API  7) 不明",
            ],
            choices: &[
                "free",
                "pro",
                "max-5x",
                "max-20x",
                "team-enterprise",
                "api",
                "unknown",
            ],
        },
        Provider::Gpt => PlanQuestion {
            heading: "GPT / ChatGPT のプランを選んでください:",
            lines: &[
                "  1) Free / 未契約  2) Plus  3) Pro",
                "  4) Business / Enterprise  5) API  6) 不明",
            ],
            choices: &[
                "free",
                "plus",
                "pro",
                "business-enterprise",
                "api",
                "unknown",
            ],
        },
        Provider::Google => PlanQuestion {
            heading: "Google のプランを選んでください（agy からは自動取得できません）:",
            lines: &[
                "  1) Free / 未契約  2) Google AI Pro  3) Google AI Ultra",
                "  4) Workspace / Enterprise  5) 不明",
            ],
            choices: &[
                "free",
                "google-ai-pro",
                "google-ai-ultra",
                "workspace-enterprise",
                "unknown",
            ],
        },
    }
}

impl PlanQuestion {
    /// 答えなかったとき（Enter / 範囲外の番号 / EOF）に保存する値と出どころ。
    /// **前回値があればそれを保つ**（#1506: 既定が「不明」固定だったので、Enter だけで
    /// 保存済みの `max-5x` が `max` へ戻った）
    fn default_value(&self, previous: Option<&str>) -> (String, SetupValueSource) {
        match previous {
            Some(previous) => (previous.to_string(), SetupValueSource::Previous),
            None => (
                self.choices[self.choices.len() - 1].to_string(),
                SetupValueSource::Default,
            ),
        }
    }

    /// `選択 [ ]` に出す既定の表記。選択肢にある値は番号で、無い値（検出由来の
    /// `team` 等）は値そのもので見せる（Enter で何が残るかを答える前に分かるように）
    fn default_label(&self, previous: Option<&str>) -> String {
        let value = previous.unwrap_or(self.choices[self.choices.len() - 1]);
        self.choices
            .iter()
            .position(|choice| *choice == value)
            .map_or_else(|| value.to_string(), |index| (index + 1).to_string())
    }

    /// 入力 1 行を解く。**範囲内の番号だけが回答**で、それ以外は既定
    /// （#1506 前は問いの選択肢数に関係なく 1〜7 を回答として受け、Max の問いで
    /// `4` を打つと「不明」扱いの `max` が保存された）
    fn resolve(&self, input: &str, previous: Option<&str>) -> (String, SetupValueSource) {
        let input = input.trim();
        match (1..=self.choices.len()).find(|number| number.to_string() == input) {
            Some(number) => (
                self.choices[number - 1].to_string(),
                SetupValueSource::Input,
            ),
            None => self.default_value(previous),
        }
    }
}

/// プランを 1 つ決める。`previous` は「答えなければ保つ」前回値で、**保てるものだけ**を
/// 呼び手が渡す（選び方は標準 setup の前回値の引き継ぎと同じ規則 = `collect_provider_plans`）
fn prompt_plan(
    provider: Provider,
    detected: Option<&str>,
    previous: Option<&str>,
    assume_yes: bool,
    read_line: &mut dyn FnMut() -> String,
) -> ResolvedSetupValue {
    if assume_yes {
        // ここで前回値が渡るのは初回（`--reset` 後を含む）だけ。前回値の引き継ぎは
        // 呼び手が `reuse_previous` で済ませていて、初回は引き継がない（FR-2.14.8）
        let resolved = if provider == Provider::Claude && detected == Some("max") {
            eprintln!(
                "  [detected] {} プラン: max（倍率は未検出のため [default] 未指定）",
                provider.label()
            );
            return ResolvedSetupValue {
                value: "max".to_string(),
                source: SetupValueSource::Detected,
                previous: None,
            };
        } else {
            resolve_setup_value(None, None, Some("unknown"))
                .expect("default があれば必ず解決できる")
        };
        eprintln!(
            "  [{}] {} プラン: {}",
            resolved.source.label(),
            provider.label(),
            resolved.value
        );
        return resolved;
    }

    let question = plan_question(provider, detected);
    eprintln!();
    eprintln!("{}", question.heading);
    for line in question.lines {
        eprintln!("{line}");
    }
    eprint!("選択 [{}]: ", question.default_label(previous));
    let (value, source) = question.resolve(&read_line(), previous);
    eprintln!(
        "  [{}] {} プラン: {value}",
        source.label(),
        provider.label()
    );
    ResolvedSetupValue {
        value,
        source,
        previous: None,
    }
}

/// 標準入力から 1 行読む（EOF・読み取り失敗は空行 = 既定を選んだのと同じ）
fn read_stdin_line() -> String {
    let mut input = String::new();
    let _ = std::io::stdin().read_line(&mut input);
    input
}

fn plain_provider_plans(plans: &BTreeMap<String, ResolvedSetupValue>) -> BTreeMap<String, String> {
    plans
        .iter()
        .map(|(provider, value)| (provider.clone(), value.value.clone()))
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum PlanScale {
    Limited,
    Standard,
    High,
}

fn plan_scale(provider: Provider, plan: Option<&str>) -> PlanScale {
    let plan = plan.unwrap_or("unknown");
    match provider {
        Provider::Claude => match plan {
            "max-20x" | "team-enterprise" | "enterprise" | "api" => PlanScale::High,
            "pro" | "max" | "max-5x" | "team" => PlanScale::Standard,
            _ => PlanScale::Limited,
        },
        Provider::Gpt => match plan {
            "pro" | "business-enterprise" | "business" | "enterprise" | "api" => PlanScale::High,
            "plus" | "team" => PlanScale::Standard,
            _ => PlanScale::Limited,
        },
        Provider::Google => match plan {
            "google-ai-ultra" | "workspace-enterprise" | "enterprise" => PlanScale::High,
            "google-ai-pro" | "workspace" => PlanScale::Standard,
            _ => PlanScale::Limited,
        },
    }
}

fn effort_for(agent: SetupAgent, scale: PlanScale) -> Option<&'static str> {
    match agent {
        SetupAgent::Claude => Some(match scale {
            PlanScale::Limited => "medium",
            PlanScale::Standard => "high",
            PlanScale::High => "max",
        }),
        SetupAgent::Codex => Some(match scale {
            PlanScale::Limited => "medium",
            PlanScale::Standard => "high",
            PlanScale::High => "xhigh",
        }),
        SetupAgent::Agy => None,
    }
}

fn recommended_profile(
    selected: SetupAgent,
    agents: &[DetectedAgent],
    plans: &BTreeMap<String, String>,
) -> (tako_control::orchestrator::Profile, String) {
    use tako_control::orchestrator::{AgentWorkerConfig, Profile, WorkerModelPolicy};

    let master = if selected.supports_master() {
        selected
    } else {
        agents
            .iter()
            .find(|a| a.kind == SetupAgent::Claude && a.authenticated)
            .or_else(|| {
                agents
                    .iter()
                    .find(|a| a.kind == SetupAgent::Codex && a.authenticated)
            })
            .or_else(|| agents.iter().find(|a| a.kind.supports_master()))
            .map(|a| a.kind)
            // agy 単独時は master 非対応であることを注記し、後方互換の claude 既定を残す。
            .unwrap_or(SetupAgent::Claude)
    };
    let master_provider = master.provider();
    let master_scale = plan_scale(
        master_provider,
        plans.get(master_provider.as_str()).map(String::as_str),
    );
    let mut profile = Profile {
        master_agent: Some(master.as_str().to_string()),
        model: None,
        effort: effort_for(master, master_scale)
            .unwrap_or("high")
            .to_string(),
        worker_agent: Some(selected.as_str().to_string()),
        ..Profile::default()
    };

    let usable_count = agents.iter().filter(|a| a.authenticated).count();
    if usable_count > 1 && master_scale >= PlanScale::Standard {
        profile.worker_model_policy = WorkerModelPolicy::Delegate;
        let names = agents
            .iter()
            .filter(|a| a.authenticated)
            .map(|a| a.kind.as_str())
            .collect::<Vec<_>>()
            .join(" / ");
        profile.delegate_guidance = Some(format!(
            "利用可能な {names} から、重い実装は高プラン側、軽い調査は低負荷側へ振り分ける。モデル未指定時は各 CLI の既定モデルを使う。"
        ));
    }

    for agent in agents.iter().filter(|a| a.authenticated) {
        let scale = plan_scale(
            agent.kind.provider(),
            plans
                .get(agent.kind.provider().as_str())
                .map(String::as_str),
        );
        profile.worker_agents.insert(
            agent.kind.as_str().to_string(),
            AgentWorkerConfig {
                model: None,
                effort: effort_for(agent.kind, scale).map(str::to_string),
                skip_permissions: matches!(agent.kind, SetupAgent::Codex | SetupAgent::Agy),
                args: Vec::new(),
            },
        );
    }

    let master_ready = agents
        .iter()
        .any(|agent| agent.authenticated && agent.kind.supports_master());
    let note = if selected == SetupAgent::Agy && !master_ready {
        "agy は worker 専用です。tako master を使う前に claude または codex を導入してログインしてください。"
            .to_string()
    } else if selected == SetupAgent::Agy {
        format!(
            "agy は worker 専用のため、master={} / worker=agy としました。",
            master.as_str()
        )
    } else {
        format!(
            "master / worker を {}、モデルは各 CLI の既定値としました。",
            selected.as_str()
        )
    };
    (profile, note)
}

/// ピッカーの選択をプロファイルへ反映する。
///
/// **既存プロファイルは model / effort（と選択系統の worker 設定）だけ触る**ので、
/// 他のカスタマイズは壊れない（受け入れ条件 4 の冪等性）。
/// 選択が空（= CLI 既定に任せる）なら 1 バイトも書かない
fn apply_model_choice(selected: SetupAgent, choice: &ModelChoice) -> Result<(), String> {
    use tako_control::orchestrator::{self, AgentWorkerConfig};

    if choice.model.is_none() && choice.effort.is_none() {
        return Ok(());
    }
    // ロック付き read-modify-write（#169）。素朴な load → save は並行更新を巻き戻す
    let (_, wrote_master) =
        orchestrator::mutate_profile_of(orchestrator::ProfileKind::Master, "default", |profile| {
            // **master が選択した系統で動いているときだけ** master 側の model / effort へ書く。
            // agy は master 非対応（別系統が master になる）だけでなく、既存プロファイルの
            // master が別系統のまま残っている場合もある（`--review` は既存を維持するので、
            // master=claude のプロファイルに codex のモデル名を書くと起動が壊れる）
            let master_is_selected = profile
                .resolve_master_agent()
                .is_ok_and(|master| master == worker_agent_of(selected));
            let wrote_master = selected.supports_master() && master_is_selected;
            if wrote_master {
                if let Some(model) = &choice.model {
                    profile.model = Some(model.clone());
                }
                if let Some(effort) = &choice.effort {
                    profile.effort = effort.clone();
                }
            }
            let entry = profile
                .worker_agents
                .entry(selected.as_str().to_string())
                .or_insert_with(|| AgentWorkerConfig {
                    model: None,
                    effort: None,
                    skip_permissions: worker_agent_of(selected).default_skip_permissions(),
                    args: Vec::new(),
                });
            if let Some(model) = &choice.model {
                entry.model = Some(model.clone());
            }
            if let Some(effort) = &choice.effort {
                entry.effort = Some(effort.clone());
            }
            wrote_master
        })?;
    if wrote_master {
        eprintln!("  [input] profile の model / effort を更新しました（master / worker とも）");
    } else {
        // どこへ書いたかを言う（master が別系統のときに黙って worker だけ変わると
        // 「選んだのに効いていない」に見える）
        // 全角空白を行継続の直後に置くと Rust が「スキップされない空白」として警告する
        // （#837 と同型の踏み方）。行を分けて素の ASCII インデントで書く
        eprintln!(
            "  [input] profile の worker_agents.{} の model / effort を更新しました",
            selected.as_str()
        );
        // master にできない系統（agy）へ `--master-agent` を勧めない
        // （起動前エラーになる案内を出すのは #983 の思想に反する）
        if selected.supports_master() {
            eprintln!(
                "          master は別の系統なので master 側は変えていません（master も変えるなら `tako orchestrator profiles set default --master-agent {}`）",
                selected.as_str()
            );
        } else {
            eprintln!(
                "          {} は worker 専用なので master 側は変えていません（master のモデルは master の系統を選び直してから変えてください）",
                selected.as_str()
            );
        }
    }
    Ok(())
}

fn prepare_profile(
    selected: SetupAgent,
    agents: &[DetectedAgent],
    plans: &BTreeMap<String, String>,
    provided: Option<&tako_control::orchestrator::Profile>,
) -> Result<&'static str, String> {
    use tako_control::orchestrator;

    let profile_path = orchestrator::profiles_dir()
        .ok_or("ホームディレクトリが取得できない")?
        .join("default.yaml");
    let existed = profile_path.is_file();
    orchestrator::ensure_defaults()?;
    if let Some(profile) = provided {
        profile.save("default")?;
        eprintln!(
            "  [input] profile を保存: {}",
            display_home_relative(&profile_path)
        );
        return Ok("answers で指定された default profile を適用。");
    }
    if existed {
        eprintln!("  [previous] 既存の default プロファイルを維持します");
        return Ok("既存の default profile を前回どおり維持。");
    }
    let (recommended, note) = recommended_profile(selected, agents, plans);
    recommended.save("default")?;
    eprintln!(
        "  [OK] 推奨プロファイルを保存: {}",
        display_home_relative(&profile_path)
    );
    eprintln!("       {note}");
    Ok("モデルは各 CLI の既定値。effort と worker ポリシーはプラン規模から推奨済み。")
}

#[derive(serde::Serialize)]
struct SetupContext<'a> {
    selected_agent: &'a str,
    instruction_file: String,
    installed_agents: Vec<&'a str>,
    authenticated_agents: Vec<&'a str>,
    provider_plans: &'a BTreeMap<String, String>,
    profile_note: &'a str,
    /// 同梱推奨ルールとの項目レベル比較の結果（Issue #322）。
    /// setup agent（--review）が Step 1 の裏取りに使う
    instruction_coverage: InstructionCoverageContext,
    /// 設定共有の現状（Issue #793）。setup agent が案内・代行の判断に使う。
    /// **検出は CLI 側で済ませてある**（agent に探索させない = 毎回同じ判断になる）
    config_share: ConfigShareContext<'a>,
}

/// setup agent へ渡す設定共有の現状（Issue #793）
#[derive(serde::Serialize)]
struct ConfigShareContext<'a> {
    /// 配線済みか。true なら**案内しない**（#793 受け入れ条件 4 = 冪等）
    linked: bool,
    /// 配線先（ホームは `~` 表記）
    repo: Option<&'a str>,
    /// 配線先が生きた git リポジトリか
    repo_ok: bool,
    /// linked / broken / adopt_existing / fresh
    guidance: &'static str,
    /// 提示してよい最簡の次の一手（#322）
    next_command: String,
    /// gh CLI の状態（missing / unauthenticated / authenticated / unknown）。
    /// 配線済みのときは判定しないので null
    gh: Option<&'static str>,
    /// `gh repo create` の代行を提案してよいか（authenticated のときだけ true）
    gh_can_create_repo: bool,
    /// 既に外部 git（dotfiles 等）で管理されている共有対象
    external: &'a [tako_control::config_share::env::ExternalManaged],
}

impl<'a> ConfigShareContext<'a> {
    fn from_env(env: &'a ShareEnvironment) -> Self {
        Self {
            linked: env.linked,
            repo: env.repo.as_deref(),
            repo_ok: env.repo_ok,
            guidance: env.guidance().as_str(),
            next_command: env.next_command(),
            gh: env.gh.map(|gh| gh.as_str()),
            gh_can_create_repo: env.gh_can_create_repo(),
            external: &env.external,
        }
    }
}

#[derive(serde::Serialize)]
struct InstructionCoverageContext {
    /// full = 差分なし / partial = 不足の可能性あり / created_default = 同梱既定で新規作成
    status: &'static str,
    /// 「項目タイトル: 概念1・概念2」形式の不足一覧（full / created_default では空）
    missing: Vec<String>,
}

impl InstructionCoverageContext {
    fn from_coverage(coverage: Option<&InstructionCoverage>) -> Self {
        match coverage {
            None => Self {
                status: "created_default",
                missing: Vec::new(),
            },
            Some(coverage) if coverage.is_full() => Self {
                status: "full",
                missing: Vec::new(),
            },
            Some(coverage) => Self {
                status: "partial",
                missing: coverage.missing_summaries(),
            },
        }
    }
}

fn write_setup_context(
    dir: &Path,
    selected: SetupAgent,
    agents: &[DetectedAgent],
    plans: &BTreeMap<String, String>,
    profile_note: &str,
    instruction_coverage: Option<&InstructionCoverage>,
    share_env: &ShareEnvironment,
) -> Result<(), String> {
    let instruction_file = instruction_path(selected)
        .map(|path| display_home_relative(&path))
        .unwrap_or_else(|| "(取得不能)".to_string());
    let context = SetupContext {
        selected_agent: selected.as_str(),
        instruction_file,
        installed_agents: agents.iter().map(|agent| agent.kind.as_str()).collect(),
        authenticated_agents: agents
            .iter()
            .filter(|agent| agent.authenticated)
            .map(|agent| agent.kind.as_str())
            .collect(),
        provider_plans: plans,
        profile_note,
        instruction_coverage: InstructionCoverageContext::from_coverage(instruction_coverage),
        config_share: ConfigShareContext::from_env(share_env),
    };
    let yaml = serde_yaml::to_string(&context)
        .map_err(|e| format!("setup-context.yaml の生成に失敗: {e}"))?;
    write_resource(dir, "setup-context.yaml", &yaml)
}

fn launch_setup_agent(
    agent: &DetectedAgent,
    dir: &Path,
    greeting: &str,
) -> Result<std::process::ExitStatus, String> {
    let mut command = std::process::Command::new(&agent.path);
    command.current_dir(dir);
    match agent.kind {
        SetupAgent::Claude | SetupAgent::Codex => {
            command.arg(greeting);
        }
        SetupAgent::Agy => {
            command.args(["--prompt-interactive", greeting]);
        }
    }
    command
        .stdin(std::process::Stdio::inherit())
        .stdout(std::process::Stdio::inherit())
        .stderr(std::process::Stdio::inherit())
        .status()
        .map_err(|e| format!("{} の起動に失敗: {e}", agent.kind.as_str()))
}

fn should_reuse_previous(config: &tako_control::setup::SetupConfig, review: bool) -> bool {
    config.setup.completed && !review
}

fn default_profile_path() -> Result<PathBuf, String> {
    tako_control::orchestrator::profiles_dir()
        .map(|dir| dir.join("default.yaml"))
        .ok_or_else(|| "ホームディレクトリが取得できない".to_string())
}

fn print_setup_summary(plan: &SetupPlan) {
    eprintln!();
    // 見出しの正本は tako-control 側（GUI が初回起動の自動実行の結果をこの文面で読む。#1510）
    if plan.is_empty() {
        eprintln!("{}", tako_control::setup::SUMMARY_UNCHANGED);
    } else {
        eprintln!("{}", tako_control::setup::SUMMARY_CHANGED_HEADER);
        eprintln!("{}", plan.render_diff());
    }
}

/// setup 完了後の「次の一歩」案内（Issue #322 受け入れ条件 2）。
/// オーケストレーションの最短導線とプロファイルの説明を default profile の実値つきで示す。
/// コマンドは最も簡単な形で案内する（既定で済むものに引数を付けない。`.agent/conventions.md`）
fn print_next_steps(master_ready: bool, has_remaining: bool) {
    eprintln!();
    eprintln!("次の一歩:");
    if master_ready {
        eprintln!(
            "  tako master   オーケストレーションを開始します。起動したら、やってほしいことを"
        );
        eprintln!("                日本語で話しかけるだけです（worker の起動・監視・完了報告・");
        eprintln!("                プロジェクト登録などの設定変更は、すべて master に頼めます）");
        eprintln!("  tako solo     worker を使わず 1 対 1 で対話します");
    } else if has_remaining {
        // 残りの正体（未導入 / 未ログイン）は末尾の一覧が最簡コマンドつきで言う。
        // **ここで理由を推測して言い直さない**（#1501 前は agy 前提の文面が出ていた）
        eprintln!("  tako master（オーケストレーション）は、下の残り作業が済むと使えます");
    } else {
        eprintln!("  agy は worker 専用です。tako master（オーケストレーション）を使うには");
        eprintln!("  claude または codex を導入してログインし、tako setup を再実行してください");
    }

    // #2233: 読めない default.yaml を「現在の default」として見せない（読むだけ・退避しない）
    let (profile, note) = tako_control::orchestrator::load_for_display(
        tako_control::orchestrator::ProfileKind::Master,
        tako_core::handoff::DEFAULT_PROFILE,
    );
    // `tako setup` の要約は日本語の枠（#2365 の「setup は日本語」）なので理由も日本語で組む
    let note = note.map(|n| n.text_in(tako_core::i18n::Lang::Ja));
    eprintln!();
    for line in profile_summary_lines(&profile, note.as_deref()) {
        eprintln!("{line}");
    }
}

/// 「次の一歩」のプロファイルの節。`note` = default.yaml を読めない理由（#2233）。
/// 読めないときは値を「現在の default」と呼ばず、組み込み既定であることと理由を出す
fn profile_summary_lines(
    profile: &tako_control::orchestrator::Profile,
    note: Option<&str>,
) -> Vec<String> {
    use tako_control::orchestrator::WorkerModelPolicy;

    let master = profile.master_agent.as_deref().unwrap_or("claude");
    let worker = profile.worker_agent.as_deref().unwrap_or(master);
    let policy = match profile.worker_model_policy {
        WorkerModelPolicy::Inherit => "master に合わせる",
        WorkerModelPolicy::Fixed => "固定値",
        WorkerModelPolicy::Delegate => "master がタスクごとに判断",
    };
    let values = format!(
        "master={master} / worker={worker} / effort={} / worker モデルは {policy}",
        profile.effort
    );
    let mut lines = vec![
        "プロファイル（master / worker がどのエージェント・モデル・思考量で動くかの設定）:"
            .to_string(),
    ];
    match note {
        None => lines.push(format!("  現在の default: {values}")),
        Some(note) => {
            lines.push(format!("  警告: {note}"));
            lines.push(format!("  組み込み既定: {values}"));
        }
    }
    lines.push(
        "  「品質重視にして」「利用回数を節約して」のような調整は master に日本語で頼めます".into(),
    );
    lines
}

/// 設定共有ステップの決定（Issue #513）。
/// **標準 setup で質問が増えないこと**を機械検証できるよう、判定だけを純粋関数にする
#[derive(Debug, Clone, PartialEq, Eq)]
enum ConfigShareStep {
    /// 何もしない（明示的に無効と回答された）
    Skip,
    /// 案内 1 行だけ。**質問しない**
    Info,
    /// すでに配線済みなので状態だけ知らせる
    AlreadyLinked,
    /// 対話で 1 回だけ聞く（`--review` の TTY 経路のみ）
    Ask,
    /// 指定内容で配線する（非対話）
    Link {
        repo: Option<String>,
        path: Option<String>,
        remote: Option<String>,
    },
}

fn decide_config_share_step(
    review: bool,
    assume_yes: bool,
    is_tty: bool,
    already_linked: bool,
    answers: Option<&tako_control::setup::SetupConfigShareAnswers>,
) -> ConfigShareStep {
    // 明示指定が最優先（MCP `tako_setup` / `--answers` 経路）。配線済みでも指定に従う
    if let Some(answer) = answers {
        if answer.enable != Some(true) {
            return ConfigShareStep::Skip;
        }
        return ConfigShareStep::Link {
            repo: answer.repo.clone(),
            path: answer.path.clone(),
            remote: answer.remote.clone(),
        };
    }
    if already_linked {
        return ConfigShareStep::AlreadyLinked;
    }
    // 聞いてよいのは `--review` の対話だけ。標準 setup（#262 の質問ゼロ）は案内どまり
    if review && !assume_yes && is_tty {
        ConfigShareStep::Ask
    } else {
        ConfigShareStep::Info
    }
}

/// 設定共有（Issue #513 / #793）の案内・配線。**標準 setup では質問を増やさない**（#262）。
///
/// - `answers.config_share` があれば非対話で配線する（MCP `tako_setup` / `--answers` 経路）
/// - `--review` の対話では y/N で 1 回だけ聞く
/// - それ以外は検出結果（`env`）にもとづく状態表示だけ（質問しない）。
///   実際の設定は、このあと起動する対話アシスタントが代行する（#793）
///
/// 失敗しても setup 全体は止めない（共有はオプションであって前提ではない）
fn apply_config_share(
    review: bool,
    assume_yes: bool,
    answers: Option<&tako_control::setup::SetupConfigShareAnswers>,
    env: &ShareEnvironment,
    agent_follows: bool,
) -> Result<(), String> {
    let step = decide_config_share_step(
        review,
        assume_yes,
        std::io::IsTerminal::is_terminal(&std::io::stdin()),
        env.linked,
        answers,
    );
    match step {
        ConfigShareStep::Skip => return Ok(()),
        ConfigShareStep::Link { repo, path, remote } => {
            return run_config_share_link(repo.as_deref(), path.as_deref(), remote.as_deref())
        }
        // 配線済み・案内のどちらも「表示だけ」。質問は増やさない（#262）
        ConfigShareStep::AlreadyLinked | ConfigShareStep::Info => {
            eprintln!();
            for line in tako_control::diagnostics::config_share_lines(env, true) {
                eprintln!("{line}");
            }
            // 代行できるのは対話アシスタントが続けて起動するときだけ。
            // `--yes` / 非 TTY では誰も代行しないので、その案内も出さない（#793 受け入れ条件 5）
            if agent_follows && env.guidance().invites_setup() {
                eprintln!(
                    "         このあとの対話アシスタントに「設定を共有したい」と言えば{}",
                    if env.gh_can_create_repo() {
                        "、リポジトリ作成から配線まで任せられます"
                    } else {
                        "、そのまま設定できます"
                    }
                );
            }
            return Ok(());
        }
        ConfigShareStep::Ask => {}
    }

    eprintln!();
    eprintln!("設定共有（任意。Issue #513）");
    eprintln!("  claude のグローバル指示（CLAUDE.md / snippets / commands / templates）と");
    eprintln!("  tako の宣言的設定（profiles / projects / accounts / local-rules）を");
    eprintln!("  git リポジトリ 1 本で別デバイスと共有できます。");
    eprintln!("  秘匿情報（token / credentials）とマシン固有の状態は構造的に除外されます。");
    for found in &env.external {
        eprintln!(
            "  検出: {} は既に {} で管理されています{}",
            found.path,
            found.repo,
            if found.same_place {
                "（相乗りすれば同じ場所に載るので重複しません）"
            } else {
                "（別リポジトリを作ると同じ内容が 2 箇所に並びます）"
            }
        );
    }
    eprint!("  いま設定しますか？ [y/N]: ");
    let mut input = String::new();
    if std::io::stdin().read_line(&mut input).is_err() {
        return Ok(());
    }
    let answer = input.trim().to_ascii_lowercase();
    if answer != "y" && answer != "yes" {
        eprintln!("  スキップしました（あとから `tako config init` で設定できます）");
        return Ok(());
    }

    let suggested = env
        .external
        .first()
        .filter(|found| found.same_place)
        .map(|found| found.repo.clone());
    match &suggested {
        Some(repo) => {
            eprintln!("  既存の共有リポジトリがあればパスか URL を。Enter で {repo} へ相乗りします")
        }
        None => {
            eprintln!("  既存の共有リポジトリがあればパスか URL を、無ければ Enter（新規作成）")
        }
    }
    eprint!("  リポジトリ: ");
    let mut repo = String::new();
    if std::io::stdin().read_line(&mut repo).is_err() {
        return Ok(());
    }
    let repo = repo.trim().to_string();
    if !repo.is_empty() {
        return run_config_share_link(Some(&repo), None, None);
    }
    if let Some(repo) = suggested {
        return run_config_share_link(Some(&repo), None, None);
    }
    eprintln!("  新規作成します。GitHub 等に置くならリモート URL を、ローカルだけなら Enter");
    eprint!("  リモート URL: ");
    let mut remote = String::new();
    if std::io::stdin().read_line(&mut remote).is_err() {
        return Ok(());
    }
    let remote = remote.trim().to_string();
    run_config_share_link(None, None, (!remote.is_empty()).then_some(remote.as_str()))
}

/// 実際の配線（新規作成 or 既存への接続）。dispatch を通すので CLI / MCP と経路が同じ
fn run_config_share_link(
    repo: Option<&str>,
    path: Option<&str>,
    remote: Option<&str>,
) -> Result<(), String> {
    let (action, target) = match repo {
        Some(repo) => ("link", Some(crate::share_target_for_cli(repo))),
        None => ("init", None),
    };
    // #3084: 打たれた相対パスは呼び手の cwd で絶対にしてから渡す（共通の関数は相対を断る）
    let path = path.map(crate::absolutize_keep_tilde);
    match tako_control::dispatch::dispatch_config_share(
        action,
        target.as_deref(),
        path.as_deref(),
        remote,
        None,
        false,
    ) {
        Ok(result) => {
            let repo_path = result["repo"]
                .as_str()
                .or_else(|| result["push"]["repo"].as_str())
                .unwrap_or("?");
            // 応答の repo は絶対パス。表示はほかの行と同じく `~` に縮める（#2892）
            let repo_path = display_home_relative(Path::new(repo_path));
            eprintln!("  [OK] 設定共有を配線しました: {repo_path}");
            if action == "link" {
                eprintln!("       `tako config pull` でこのデバイスへ取り込めます");
            }
            Ok(())
        }
        Err(e) => {
            // 共有はオプション。ここで setup 全体を落とさない
            eprintln!("  [警告] 設定共有の配線に失敗しました: {e}");
            eprintln!(
                "       あとから `tako config init` / `tako config link <パス>` で設定できます"
            );
            Ok(())
        }
    }
}

/// グローバル指示ファイルを解決し、既存内容は同梱推奨ルールと項目レベルで比較する（Issue #322）。
/// 戻り値は setup-context.yaml へ書かれ、`--review` の setup agent が裏取りに使う。
/// None = 同梱既定で新規作成（既定は全項目カバー済みのため比較不要。機械検証は tako-control のテスト）
fn apply_instruction(
    agent: SetupAgent,
    provided: Option<&str>,
) -> Result<Option<InstructionCoverage>, String> {
    let path = instruction_path(agent).ok_or("グローバル指示ファイルのパスを取得できません")?;
    if let Some(content) = provided {
        tako_control::config_io::atomic_write_with_backup(&path, content)?;
        eprintln!(
            "  [input] グローバル指示ファイルを保存: {}",
            display_home_relative(&path)
        );
        return Ok(Some(report_instruction_coverage(content)));
    }
    if path.is_file() {
        eprintln!(
            "  [previous] グローバル指示ファイルを維持: {}",
            display_home_relative(&path)
        );
        let existing = std::fs::read_to_string(&path)
            .map_err(|e| format!("グローバル指示ファイルの読み取りに失敗: {e}"))?;
        return Ok(Some(report_instruction_coverage(&existing)));
    }
    tako_control::config_io::atomic_write(&path, INSTRUCTIONS_DEFAULT)?;
    eprintln!(
        "  [default] グローバル指示ファイルを作成: {}",
        display_home_relative(&path)
    );
    Ok(None)
}

/// 項目レベル比較の結果を表示して返す。「なんとなく良さそう」の素通しをさせない（Issue #322）
fn report_instruction_coverage(content: &str) -> InstructionCoverage {
    let coverage = compare_instruction_coverage(content);
    for line in coverage.render_lines() {
        eprintln!("  {line}");
    }
    if !coverage.is_full() {
        eprintln!(
            "      補強するには、tako master を起動して「グローバルルールを tako の推奨で補強して」と頼んでください"
        );
    }
    coverage
}

/// `--answers` の sleep_guard を書く。**書くだけで何も出さない**（#1621）:
/// 値は依存チェック段の [`run_sleep_guard_check`] が `[input]` として出し済み
fn apply_sleep_guard_answers(answered: Option<SleepGuardValues>) -> Result<(), String> {
    let Some((mode, power)) = answered else {
        return Ok(());
    };
    tako_control::settings::mutate(|s| {
        s.sleep_guard_mode = mode;
        s.sleep_guard_power = power;
    })
    .map_err(|e| format!("スリープ防止設定の保存に失敗: {e}"))?;
    Ok(())
}

fn apply_projects(
    projects: Option<&BTreeMap<String, tako_control::orchestrator::ProjectEntry>>,
) -> Result<(), String> {
    let Some(projects) = projects else {
        return Ok(());
    };
    let config = tako_control::orchestrator::ProjectsConfig {
        projects: projects.clone(),
        ..Default::default()
    };
    config.save()?;
    eprintln!("  [input] プロジェクト登録: {} 件", projects.len());
    Ok(())
}

fn mark_setup_complete(
    selected: SetupAgent,
    plans: &BTreeMap<String, String>,
    orchestrator: Option<&tako_control::setup::SetupOrchestratorAnswers>,
) -> Result<u32, String> {
    let revision = tako_control::setup::current_revision()?;
    let current = load_config()?;
    if current.setup.completed
        && current.setup.applied_revision == revision
        && current.setup.applied_version.as_deref() == Some(env!("CARGO_PKG_VERSION"))
        && current.setup.selected_agent.as_deref() == Some(selected.as_str())
        && current.setup.provider_plans == *plans
        && orchestrator.is_none()
    {
        return Ok(revision);
    }
    tako_control::setup::mutate_config(|config| {
        // #2879: 初めて最後まで走った = 対話はまだ（このあと開ければ済んだ印へ書き直す）。
        // 記録の無い既存の利用者（`None` のまま完了済み）には立てない = 扱いを変えない
        if !config.setup.completed && config.setup.dialogue_done.is_none() {
            config.setup.dialogue_done = Some(false);
        }
        config.setup.completed = true;
        config.setup.completed_at = Some(now_iso8601());
        config.setup.applied_revision = revision;
        config.setup.applied_version = Some(env!("CARGO_PKG_VERSION").to_string());
        config.setup.selected_agent = Some(selected.as_str().to_string());
        config.setup.provider_plans = plans.clone();
        if let Some(orchestrator) = orchestrator {
            if let Some(auto_close) = orchestrator.auto_close {
                config.orchestrator.auto_close = auto_close;
            }
            if let Some(auto_push) = orchestrator.auto_push {
                config.orchestrator.auto_push = auto_push;
            }
        }
    })?;
    Ok(revision)
}

// --- メインエントリ ---

/// `tako setup --check` — 環境チェックだけ実行して終了。
///
/// **ここに判断を書かない**（#1505）。項目・判定・人へ出す行の正本は
/// `tako_control::diagnostics`（`tako check-health` / MCP `tako_check_health` も
/// そこを読む）で、この関数は見出しを出して結果を並べるだけ。
/// 番犬 `issue1505_diagnostics_single_source` が正本以外から項目を組む形を落とす。
///
/// 出力は表示言語に従う（#2365。check-health と字面まで同じ診断の行なので、`tako setup` の本体が
/// 日本語でも `--check` は check-health と同じ言語で出す）。診断の正本は表示言語のグローバルを読むので、
/// 組む前に決める
pub fn run_check() -> Result<(), String> {
    crate::local_data_gate()?;
    crate::init_local_lang();
    let lang = tako_core::i18n::lang();
    eprintln!(
        "{}",
        tako_control::HealthText::SetupCheckTitle.text_in(lang)
    );
    eprintln!("─────────────────────────────");

    let report = tako_control::diagnostics::collect();
    for line in report.lines() {
        eprintln!("{line}");
    }
    // 人へ残る作業（#1501）。`tako setup` の末尾と**同じ 1 実装**で締める
    for line in setup_remaining::render_in(&setup_remaining::summarize(report.remaining()), lang) {
        eprintln!("{line}");
    }
    Ok(())
}

/// `tako setup --reset` — config.yaml の setup.completed を false にリセット
pub fn run_reset() -> Result<(), String> {
    crate::local_data_gate()?;
    // ロック付き read-modify-write（#169: 他フィールドの並行更新を巻き戻さない）
    tako_control::setup::mutate_config(|config| {
        config.setup.completed = false;
        config.setup.completed_at = None;
    })?;
    eprintln!("セットアップ状態をリセットしました。tako setup で再実行できます");
    Ok(())
}

/// `tako setup --changes` — アップデート追従状況の表示（Issue #94）。
/// MCP `tako_setup_changes` と同じ照会（`--json` で同一ペイロードを出力）
pub fn run_changes(json: bool) -> Result<(), String> {
    crate::local_data_gate()?;
    if json {
        let status = tako_control::setup::changes_status()?;
        println!(
            "{}",
            serde_json::to_string_pretty(&status).map_err(|e| format!("JSON 変換に失敗: {e}"))?
        );
        return Ok(());
    }
    let config = load_config()?;
    let current = tako_control::setup::current_revision()?;
    let applied = config.setup.applied_revision;
    eprintln!("tako setup アップデート追従状況");
    eprintln!("─────────────────────────────");
    eprintln!(
        "  現在の setup リビジョン: {current}（tako v{}）",
        env!("CARGO_PKG_VERSION")
    );
    if !config.setup.completed {
        eprintln!("  セットアップ: 未実施（tako setup を実行すると最新の設定で導入されます）");
        return Ok(());
    }
    match &config.setup.applied_version {
        Some(v) => eprintln!("  適用済みリビジョン: {applied}（tako v{v} で setup 実行）"),
        None => eprintln!("  適用済みリビジョン: {applied}"),
    }
    let pending = pending_changes(applied)?;
    if pending.is_empty() {
        eprintln!("  [OK] 最新です。追従が必要な変更はありません");
        return Ok(());
    }
    eprintln!("  未適用の変更: {} 件", pending.len());
    eprintln!();
    for change in &pending {
        let kind = match change.kind {
            ChangeKind::Auto => "auto（setup 再実行で自動適用）",
            ChangeKind::Guided => "guided（対話で個別確認・適用）",
        };
        eprintln!(
            "  [rev {} / v{} / {}] {}",
            change.revision, change.version, change.date, change.title
        );
        eprintln!("      区分: {kind}");
        for line in change.description.lines() {
            eprintln!("      {line}");
        }
        eprintln!();
    }
    eprintln!("  `tako setup` を実行すると追従できます");
    Ok(())
}

/// 設定・データファイルのスキーマ移行を実行する（#916 の恒久原則: 手動移行はさせない）。
///
/// 冪等で、移したものがあるときだけ 1 行出す（無ければ無言）。失敗しても setup 自体は
/// 止めない（移行できないのは原本が残っているという意味で、作業の続行を妨げない）
fn run_data_migration_stage() {
    // 発火点は**ここ 1 本**（#916）。引き継ぎ（#915）の分割移行も登録簿から
    // 呼ばれるので、種別が増えてもこの関数は変わらない
    let lines = tako_control::migrations::setup_lines();
    if lines.is_empty() {
        return;
    }
    eprintln!("設定ファイルの更新");
    eprintln!("──────────────────");
    for line in lines {
        eprintln!("  [migrated] {line}");
    }
    eprintln!();
}

/// [`opens_dialogue`] が見る文脈。**この構造体の外の条件で判断を分けない**
#[derive(Debug, Clone, Copy)]
pub(crate) struct DialogueContext {
    /// 選んだ系統が使える（導入済み・ログイン済み。#1501。未認証で起こすとログイン画面で止まる）
    pub(crate) usable_agent: bool,
    /// `--yes` / `--answers`（[`run_setup`] の `assume_yes`）
    pub(crate) assume_yes: bool,
    /// stdin が端末か
    pub(crate) stdin_is_terminal: bool,
    /// `--answers` の `launch_agent: none`（`--answers` は `assume_yes` も立てるので、いまの CLI の
    /// 経路ではこの欄だけで結果は変わらない。互換のために残す = #2902）
    pub(crate) launch_none: bool,
}

/// setup の最後に対話のアシスタントを開くか（Issue #295 / #322 / #391。**純粋関数**なので
/// `--help` の説明 = `main.rs` の `help_text_parity` がここと突き合わせる。#2897）
pub(crate) fn opens_dialogue(ctx: DialogueContext) -> bool {
    ctx.usable_agent && !ctx.assume_yes && ctx.stdin_is_terminal && !ctx.launch_none
}

/// `tako setup` — メインのセットアップフロー。
///
/// 設定値は聞かず、検出値 → 前回値 → 既定値で決める（#262。個別の見直しは `--review` だけ）。
/// 端末の通常実行で聞くのは足りないものを入れてよいかだけ（使えるエージェント CLI が無いときの
/// 導入と、未検出の依存 = #1499）で、選んだ系統がログイン済みなら最後に対話のアシスタントを開く。
/// `assume_yes`（`--yes` / `--answers`）は標準入力を読まず、導入を同意扱いで進め
/// （`--answers` の `install: false` なら入れない）、対話のアシスタントも開かない。
/// `--answers` の値は検出値より優先する。`--help` の説明（`main.rs` の `Setup`）と同じ契約（#2897）
pub fn run_setup(assume_yes: bool, review: bool, answers: &SetupAnswers) -> Result<(), String> {
    crate::local_data_gate()?;
    eprintln!("tako セットアップ");
    eprintln!("═════════════════");
    eprintln!();

    // 前回値をすべての質問より先に読む。破損時は既定値で上書きせず中断する。
    let config = load_config()?;
    let is_first_run = !config.setup.completed;
    // #2879: この端末で対話をまだ済ませていない（初めての setup、またはログイン待ちで 1 回目に開けなかった）
    let first_dialogue = is_first_run || config.setup.dialogue_done == Some(false);
    let reuse_previous = should_reuse_previous(&config, review);
    let review_mode = review;
    if assume_yes {
        eprintln!("  [default] 非対話モードで既定値を適用します");
    }
    // #2879: 端末の setup が走っている印。初回起動のバナーは、これが生きているあいだ
    // 「セットアップを実行 / 続ける」を出さない（走っている setup の入力へコマンド行を打たない）。
    // 戻り・エラー・panic のどれでも落ちたときに消える（Drop）。タブを閉じて殺されたら残るが、
    // 読み手は書いたプロセスの生死で無視する
    let running = (!assume_yes && std::io::IsTerminal::is_terminal(&std::io::stdin()))
        .then(|| tako_control::setup::RunningMarker::begin(RunningPhase::Setup))
        .flatten();
    if reuse_previous {
        eprintln!("  [previous] 前回の設定を引き継ぎます");
        eprintln!();
    }

    // 設定ファイルの自動マイグレーション（#915 / #916 の段 1）。
    // 依存チェックより**前**に置くのは、依存不足で早期 return するときも
    // データの形式だけは最新化しておきたいため。冪等なので毎回呼んでよい
    run_data_migration_stage();

    // tako CLI を外部ターミナルからも打てるようにする（FR-2.14.5 / #1502）。
    // **ゼロスタート導入より先**に置く: この後の案内が出す
    // `tako setup bootstrap install` 等は、`tako` が PATH に無いと打てない。
    // 実装・文面の正本は tako-control 側（ここは段を呼んで 1 行出すだけ）
    eprintln!("{}", setup_bootstrap::run_tako_cli_path_stage());

    // 人へ残る作業（#1501）。**詰まった段で exit 1 しない**: 代行できない 1 件
    // （ログイン等）を脇に置き、認証不要な段を全部やってから最後にまとめて出す
    let mut remaining: Vec<Remaining> = Vec::new();

    // シェル統合の配置（FR-2.14.14 / #1504）。**Windows は `$PROFILE` へブロックが
    // 要る**ので setup の段として通す（macOS / Linux は env 注入で完結するので 1 行だけ）。
    // エージェントの導入状況に依存しないのでここ（bootstrap より前）に置く。
    // 実装・文面・「残り」の判断の正本は tako-control 側
    let shell_integration = setup_shell_integration::run_setup_stage();
    for line in &shell_integration.lines {
        eprintln!("{line}");
    }
    remaining.extend(shell_integration.remaining);

    // tako mod（Claude Code の mod。FR-2.42 / #1879）の展開。GUI 起動時と同じ 1 実装で、
    // tako の data dir に置くだけ（Claude Code の設定ファイルは書かない）。止めない
    eprintln!("{}", tako_control::claude_mod::run_setup_stage());

    // ゼロスタート導入（#868）。導入済みなら何も出さずに素通りする＝従来の検出型と同じ体験。
    // 未導入なら インストール → PATH 通し → 認証 まで案内してから検出型へ進む
    // #1510: GUI の初回起動の自動実行は `install: false` で来る（ネットワークの導入をしない）
    let install = InstallGate::from_answers(answers);
    let bootstrap = run_bootstrap_stage(assume_yes, install);
    remaining.extend(bootstrap.remaining);
    setup_remaining::legacy_stop(&remaining)?;

    // 設定値の項目別 y/n は標準 setup では出さない（#262 の質問ゼロ）。
    // **未検出の CLI 依存だけは例外**で、`--review` かどうかに関わらず
    // 「何を・どこへ入れるか」を見せて [y/N] を聞く（#1499。`--yes` は同意扱い、
    // 非 TTY は案内だけで素通り）。FDA・スリープ設定の見直しは従来どおり
    // `--review` だけが対話になる。
    // `--answers` の sleep_guard は**ここで値を決めて段へ渡す**（#1621）。表示は段の 1 回だけで、
    // 書き込み（後段の `apply_sleep_guard_answers`）は同じ値を黙って書く
    let current_sleep_guard = {
        let settings = tako_control::settings::load();
        (settings.sleep_guard_mode, settings.sleep_guard_power)
    };
    let sleep_guard_answer =
        sleep_guard_from_answers(current_sleep_guard, answers.sleep_guard.as_ref())?;
    let DepCheckOutcome {
        agents,
        missing,
        tailscale,
    } = run_dependency_check(
        DepCheckMode::for_setup(review_mode, assume_yes, install),
        sleep_guard_answer,
    );
    remaining.extend(missing);
    setup_remaining::legacy_stop(&remaining)?;
    let (selected, selected_source) = if let Some(answer) = answers.selected_agent.as_deref() {
        let selected =
            SetupAgent::parse(answer).ok_or_else(|| format!("不正な selected_agent: {answer}"))?;
        eprintln!("  [input] setup agent: {}", selected.as_str());
        (selected, SetupValueSource::Input)
    } else if agents.is_empty() {
        // 1 つも検出できなくても**書き先だけは決める**（#1501）。指示ファイル・
        // プロファイル・テンプレはここで作っておけば、入れた直後から揃っている
        let fallback = fallback_agent(config.setup.selected_agent.as_deref(), bootstrap.target);
        eprintln!(
            "  [default] setup agent: {}（検出ゼロ。設定の書き先として仮に置きます）",
            fallback.as_str()
        );
        (fallback, SetupValueSource::Default)
    } else {
        select_setup_agent(
            &agents,
            config.setup.selected_agent.as_deref(),
            reuse_previous,
            !review,
        )?
    };
    // 選んだ系統の検出情報。**無い / 未認証でも止めない**（残り作業 1 件として脇に置く）
    let selected_agent = agents.iter().find(|agent| agent.kind == selected);
    match selected_agent {
        // 認証の問い合わせを上限で打ち切った（#2942）。ログイン済みかもしれないので、ログインの
        // 残り作業にせず「導入状況の確認」にする（導入の段が先に積んでいれば同じ種別として畳まれる）
        Some(agent) if !agent.authenticated && agent.auth_unconfirmed_secs.is_some() => {
            let secs = agent.auth_unconfirmed_secs.unwrap_or_default();
            let line = auth_unknown_line(selected.as_str(), secs, tako_core::i18n::lang());
            eprintln!("  [残り] {line}（この後の設定は先に進めます）");
            remaining.push(Remaining::with_detail(
                RemainingKind::AgentStatusUnknown,
                vec![line],
            ));
        }
        Some(agent) if !agent.authenticated => {
            eprintln!(
                "  [残り] {} は未認証です（この後の設定は先に進めます）",
                selected.as_str()
            );
            remaining.push(Remaining::new(RemainingKind::AgentLogin(
                selected.install_kind(),
            )));
        }
        None => {
            eprintln!(
                "  [残り] {} は未導入です（この後の設定は先に進めます）",
                selected.as_str()
            );
            remaining.push(Remaining::new(RemainingKind::AgentInstall(
                selected.install_kind(),
            )));
        }
        Some(_) => {}
    }
    setup_remaining::legacy_stop(&remaining)?;

    let mut resolved_plans = collect_provider_plans(
        &agents,
        &config.setup.provider_plans,
        reuse_previous,
        !review,
        &mut read_stdin_line,
    );
    for (provider, value) in &answers.provider_plans {
        let detected = resolved_plans
            .get(provider)
            .map(|value| value.value.as_str());
        if detected.is_some_and(|detected| detected != value) {
            eprintln!(
                "  [input] {provider} プラン: {value}（detected/previous: {}。明示回答を優先）",
                detected.unwrap_or("unknown")
            );
        } else {
            eprintln!("  [input] {provider} プラン: {value}");
        }
        resolved_plans.insert(
            provider.clone(),
            ResolvedSetupValue {
                value: value.clone(),
                source: SetupValueSource::Input,
                previous: None,
            },
        );
    }
    let plans = plain_provider_plans(&resolved_plans);
    let current_revision = tako_control::setup::current_revision()?;
    let pending = if is_first_run {
        Vec::new()
    } else {
        pending_changes(config.setup.applied_revision)?
    };
    if !pending.is_empty() {
        eprintln!();
        print_pending_changes(&pending, config.setup.applied_revision);
        if review_mode {
            eprintln!("      個別見直しで setup agent が guided 項目を確認します");
        } else {
            eprintln!(
                "      [previous] guided 項目は既存カスタマイズを維持し、auto 項目と revision を追従します"
            );
        }
    }

    let instruction =
        instruction_path(selected).ok_or("グローバル指示ファイルのパスを取得できません")?;
    let instruction_existed = instruction.is_file();
    let profile_path = default_profile_path()?;
    let profile_existed = profile_path.is_file();
    // 登録するのは**検出した claude**（選択系統に縛らない。`configure_agent_mcp` と
    // 同じ見方にする。#1501 前は claude 未選択のとき登録だけして plan に出なかった）
    let claude_mcp_missing = agents
        .iter()
        .find(|agent| agent.kind == SetupAgent::Claude)
        .is_some_and(|claude| {
            let (registered, healthy) = tako_control::agent_mcp::claude_health_with(&claude.path);
            !registered || !healthy
        });

    // モデル / effort（#1002）。**聞くのは書き込みより前**にまとめる（途中で中断しても
    // 半端な状態を作らない）。**質問を足すのは --review だけ**（#262 の質問ゼロを守る）。
    // answers 明示時はその profile が正なので触らない
    let model_choice = if review_mode
        && answers.profile.is_none()
        && std::io::IsTerminal::is_terminal(&std::io::stdin())
    {
        pick_model_interactive(selected)
    } else {
        ModelChoice::default()
    };

    let mut plan = SetupPlan::default();
    plan.push_if_changed(
        "setup.completed",
        config.setup.completed.then_some("true"),
        "true",
        SetupValueSource::Default,
    );
    plan.push_if_changed(
        "setup.selected_agent",
        config.setup.selected_agent.as_deref(),
        selected.as_str(),
        selected_source,
    );
    for (provider, resolved) in &resolved_plans {
        plan.push_if_changed(
            format!("setup.provider_plans.{provider}"),
            config
                .setup
                .provider_plans
                .get(provider)
                .map(String::as_str),
            resolved.value.clone(),
            resolved.source,
        );
    }
    let applied_revision_before = config.setup.applied_revision.to_string();
    plan.push_if_changed(
        "setup.applied_revision",
        Some(&applied_revision_before),
        current_revision.to_string(),
        SetupValueSource::Default,
    );
    if answers.instruction_content.is_some() {
        plan.push_if_changed(
            display_home_relative(&instruction),
            instruction_existed.then_some("既存内容"),
            "answers の指示内容を適用",
            SetupValueSource::Input,
        );
    } else if !instruction_existed {
        plan.push_if_changed(
            display_home_relative(&instruction),
            None,
            "既定の開発ルールを作成",
            SetupValueSource::Default,
        );
    }
    if answers.profile.is_some() {
        plan.push_if_changed(
            "profiles/default.yaml",
            profile_existed.then_some("既存 profile"),
            "answers の profile を適用",
            SetupValueSource::Input,
        );
    } else if !profile_existed {
        plan.push_if_changed(
            "profiles/default.yaml",
            None,
            "検出プランにもとづく推奨 profile を作成",
            SetupValueSource::Default,
        );
    }
    if let Some(model) = &model_choice.model {
        plan.push_if_changed(
            "profiles/default.yaml の model",
            None,
            model.clone(),
            SetupValueSource::Input,
        );
    }
    if let Some(effort) = &model_choice.effort {
        plan.push_if_changed(
            "profiles/default.yaml の effort",
            None,
            effort.clone(),
            SetupValueSource::Input,
        );
    }
    if claude_mcp_missing {
        plan.push_if_changed(
            "Claude MCP",
            Some("未登録"),
            "tako を登録",
            SetupValueSource::Default,
        );
    }
    // codex / agy も導入済みなら登録対象（#979）。既に登録済みなら plan へ出さない
    for agent in &agents {
        let kind = match agent.kind {
            SetupAgent::Codex => tako_control::orchestrator::agent::WorkerAgent::Codex,
            SetupAgent::Agy => tako_control::orchestrator::agent::WorkerAgent::Agy,
            SetupAgent::Claude => continue,
        };
        let state = tako_control::agent_mcp::state(kind);
        let Some(gap) = state.describe_gap() else {
            continue; // 使える or 判定できない = プランに出さない
        };
        plan.push_if_changed(
            format!("{} MCP", kind.as_str()),
            Some(gap),
            "tako を登録",
            SetupValueSource::Default,
        );
    }
    if let Some(sleep) = &answers.sleep_guard {
        let settings = tako_control::settings::load();
        if let Some(mode) = sleep.mode.as_deref() {
            plan.push_if_changed(
                "settings.sleep_guard_mode",
                Some(settings.sleep_guard_mode.as_str()),
                mode,
                SetupValueSource::Input,
            );
        }
        if let Some(power) = sleep.power.as_deref() {
            plan.push_if_changed(
                "settings.sleep_guard_power",
                Some(settings.sleep_guard_power.as_str()),
                power,
                SetupValueSource::Input,
            );
        }
    }
    if let Some(orchestrator) = &answers.orchestrator {
        if let Some(auto_close) = orchestrator.auto_close {
            plan.push_if_changed(
                "orchestrator.auto_close",
                Some(if config.orchestrator.auto_close {
                    "true"
                } else {
                    "false"
                }),
                auto_close.to_string(),
                SetupValueSource::Input,
            );
        }
        if let Some(auto_push) = orchestrator.auto_push {
            plan.push_if_changed(
                "orchestrator.auto_push",
                Some(if config.orchestrator.auto_push {
                    "true"
                } else {
                    "false"
                }),
                auto_push.to_string(),
                SetupValueSource::Input,
            );
        }
    }
    if answers.projects.is_some() {
        plan.push_if_changed(
            "projects.yaml",
            tako_control::orchestrator::projects_yaml_path()
                .is_some_and(|path| path.is_file())
                .then_some("既存一覧"),
            format!(
                "answers の {} 件を適用",
                answers.projects.as_ref().map_or(0, BTreeMap::len)
            ),
            SetupValueSource::Input,
        );
    }

    // 検出値・既定値だけの標準ケースは確認を挟まず適用する（Issue #262 要件 D）。
    remaining.extend(configure_agent_mcp(&agents));
    let instruction_coverage = apply_instruction(selected, answers.instruction_content.as_deref())?;
    // tako mod を Claude Code の設定 dir ごとの skills/tako へ（FR-2.42.25 / #1959）。
    // claude を検出した**後**に置く（版の下限を見るため。未検出なら版の判定も回さない）。
    // **指示ファイルの段の後**に置く（#2292）: 置くのは在る設定 dir だけ（tako は設定 dir を
    // 作らない）で、新品の HOME の `~/.claude` は直前の段が CLAUDE.md と一緒に作る。前に置くと
    // 1 回目は黙って入らず、2 回目に入っても最終サマリが「変更なし」と言っていた。
    // 書いた・外した dir はサマリ（`plan`）へ積む。実装・文面の正本は tako-control 側で、
    // **止めない**（入れられなくても env の注入で動く）
    let claude_version = agents
        .iter()
        .any(|agent| agent.kind == SetupAgent::Claude)
        .then(tako_control::stale_binary::bounded_claude_version)
        .flatten();
    for line in tako_control::claude_mod_install::run_setup_stage(claude_version, &mut plan) {
        eprintln!("{line}");
    }
    apply_sleep_guard_answers(sleep_guard_answer)?;

    let dir = setup_dir()?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("ディレクトリの作成に失敗: {e}"))?;
    write_all_resources(&dir)?;
    eprintln!("  [OK] テンプレートを展開: {}", display_home_relative(&dir));
    for filename in [
        "setup-instructions.md",
        "CLAUDE.md",
        "AGENTS.md",
        "GEMINI.md",
    ] {
        // プラットフォーム事実の注入（#516）。正本は 1 本で、差分は書き出し時に入れる
        write_resource(
            &dir,
            filename,
            &tako_control::platform::facts::render_current(SYSTEM_PROMPT),
        )?;
    }
    sync_pending_changes_file(&dir, &pending, config.setup.applied_revision)?;

    let profile_note = prepare_profile(selected, &agents, &plans, answers.profile.as_ref())?;
    apply_model_choice(selected, &model_choice)?;
    if !review_mode {
        // 標準経路は「いま何が選ばれているか」と「変えたいときの最簡コマンド」だけ（#322）
        let current = tako_control::orchestrator::load_profile_of(
            tako_control::orchestrator::ProfileKind::Master,
            "default",
        )
        .ok()
        .and_then(|profile| profile.model);
        print_model_hint(selected, current.as_deref());
    }
    apply_projects(answers.projects.as_ref())?;
    // 設定共有の現状（#793）。読み取りだけで副作用は無い。
    // 表示（サマリ / --check）と対話アシスタントへの引き渡しで同じ検出結果を使う
    let share_env = tako_control::config_share::env::detect();
    write_setup_context(
        &dir,
        selected,
        &agents,
        &plans,
        profile_note,
        instruction_coverage.as_ref(),
        &share_env,
    )?;

    let revision = mark_setup_complete(selected, &plans, answers.orchestrator.as_ref())?;
    sync_pending_changes_file(&dir, &[], revision)?;
    // Claude Code の画面の UI（tako mod の ui.json。FR-2.42.23 / #1960）。`--answers` の `mod_ui` を
    // 当てるか、`--review` の端末なら 3 択 + ボタンを選ぶ。標準は 1 行の表示だけ（質問ゼロ = #262）。
    // **問いは setup の最後**に置く（既存の対話の答えの順を変えない）。当てるのは
    // `tako mod ui` / MCP `tako_mod` と同じ 1 実装（tako_control::claude_mod_ui）
    let mod_ui_answers = match &answers.mod_ui {
        Some(given) => Some(given.clone()),
        None if review_mode
            && !assume_yes
            && std::io::IsTerminal::is_terminal(&std::io::stdin()) =>
        {
            review_mod_ui()
        }
        None => None,
    };
    for line in tako_control::claude_mod_ui::run_setup_stage(mod_ui_answers.as_ref()) {
        eprintln!("{line}");
    }
    // 同じ道を 1 本にまとめる（判断は純粋関数。#1501）
    let remaining = setup_remaining::summarize(remaining);
    print_setup_summary(&plan);
    if remaining.is_empty() {
        eprintln!("セットアップが完了しました。");
    } else {
        // **「完了」と言い切らない**。できたところまでを言い、残りは末尾で出す
        eprintln!(
            "セットアップはここまで完了しました（人の操作が残り {} 件）。",
            remaining.len()
        );
    }
    eprintln!();
    // スマホから使えるかを 1 行（#1507）。状態は `remote_setup::check_status` の読み取り
    // だけで決め、ここでは導入も起動もしない（Tailscale の導入を勧めるのは依存チェック段の
    // 1 回 = #1499 / #1524。同じ実行で 2 度聞かない）。待ちは tailscale 側の上限で打ち切られ、
    // 打ち切ったら #1503 の文面で知らせてから締める = `--yes` / 非 TTY / `--answers` でも止まらない。
    // Tailscale の検出は依存段の答えを使い回す（#1816。`--version` が固まる CLI で上限 10 秒を何度も待たない）
    for line in tako_control::remote_setup::setup_summary_lines(tailscale.as_ref()) {
        eprintln!("{line}");
    }

    // --- 対話エージェント起動（Issue #295 / #322 / #391）---
    // 既定: 検出フロー完了後に setup agent を対話起動し、設定変更・解説・次の一歩を対話で行う。
    // スキップ条件: --yes / --answers（launch_agent の値によらない。#2902）/ 非 TTY /
    // **選んだ系統が使えない**（未導入・未認証。#1501。起こしてもログイン画面で止まる）
    let usable_agent = selected_agent.filter(|agent| agent.authenticated);
    let skip_agent = !opens_dialogue(DialogueContext {
        usable_agent: usable_agent.is_some(),
        assume_yes,
        stdin_is_terminal: std::io::IsTerminal::is_terminal(&std::io::stdin()),
        launch_none: answers.launch_agent.as_deref() == Some("none"),
    });

    // 設定共有（#513 / #793）。標準経路は状態表示だけ = 質問を増やさない（#262）
    apply_config_share(
        review_mode,
        assume_yes,
        answers.config_share.as_ref(),
        &share_env,
        !skip_agent,
    )?;

    print_context_budget_status();

    if !skip_agent {
        if review_mode && instruction_existed {
            let parent = instruction.parent().unwrap_or(Path::new("."));
            let filename = instruction
                .file_name()
                .unwrap_or_default()
                .to_string_lossy();
            let backup = find_backup_path(parent, &filename);
            if let Err(e) = std::fs::copy(&instruction, &backup) {
                eprintln!("  [警告] {filename} のバックアップに失敗: {e}");
            } else {
                eprintln!(
                    "  [OK] {filename} をバックアップ: {}",
                    backup.file_name().unwrap_or_default().to_string_lossy()
                );
            }
        }
        eprintln!();
        eprintln!("対話アシスタントを起動します。設定の変更・解説・次の一歩の相談ができます。");
        eprintln!("─────────────────────────────────────────────────────");
        // 文の正本は tako-control（フロー判定の合図との突き合わせはそちらのテスト。#2879）
        let greeting = tako_control::setup::assistant_greeting(
            review_mode,
            !pending.is_empty(),
            first_dialogue,
        );
        let agent = usable_agent.expect("skip_agent が false = 使える系統が在る");
        if let Some(running) = &running {
            running.set_phase(RunningPhase::Dialogue);
        }
        let started = std::time::Instant::now();
        let status = launch_setup_agent(agent, &dir, greeting)?;
        // #2879: 対話が済んだ印。初回起動のバナーはこれで「master を起動」へ進む。
        // 起動してすぐ 0 以外で落ちたときは書かない（`dialogue_finished`）
        if tako_control::setup::dialogue_finished(status.success(), started.elapsed()) {
            if let Err(e) = tako_control::setup::mutate_config(|config| {
                config.setup.dialogue_done = Some(true);
            }) {
                eprintln!("  [警告] 対話が済んだ記録を書けません: {e}");
            }
        }
        if !status.success() {
            eprintln!(
                "{} が終了しました（exit code: {}）",
                selected.as_str(),
                status.code().unwrap_or(-1)
            );
        }
    } else {
        let master_ready = agents
            .iter()
            .any(|agent| agent.authenticated && agent.kind.supports_master());
        print_next_steps(master_ready, !remaining.is_empty());
    }

    // 残り作業（#1501）。**一番最後に置く**: これが次に打つ 1 行だから
    for line in setup_remaining::render(&remaining) {
        eprintln!("{line}");
    }

    Ok(())
}

/// 1 つも検出できなかったときの**設定の書き先**（#1501）。
///
/// 前回選んだ系統 → ゼロスタート導入が面倒を見ていた系統 → claude（推奨）。
/// 判断だけの純粋関数なので、検出ゼロの経路を並べて検査できる
fn fallback_agent(previous: Option<&str>, bootstrap_target: Option<AgentKind>) -> SetupAgent {
    previous
        .and_then(SetupAgent::parse)
        .or_else(|| bootstrap_target.map(SetupAgent::from_install_kind))
        .unwrap_or(SetupAgent::Claude)
}

fn find_backup_path(dir: &Path, filename: &str) -> PathBuf {
    let today = match command_output("date", &["+%Y-%m-%d"]) {
        Some(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).trim().to_string(),
        _ => "unknown".into(),
    };
    let base = dir.join(format!("{filename}.backup-{today}"));
    if !base.exists() {
        return base;
    }
    let mut n = 2u32;
    loop {
        let candidate = dir.join(format!("{filename}.backup-{today}-{n}"));
        if !candidate.exists() {
            return candidate;
        }
        n += 1;
    }
}

fn now_iso8601() -> String {
    match command_output("date", &["+%Y-%m-%dT%H:%M:%S%z"]) {
        Some(o) if o.status.success() => {
            let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
            // +0900 → +09:00
            if s.len() >= 24 && !s.contains('+') {
                s
            } else if s.len() >= 24 {
                // 外のコマンドの出力（lossy で読んだ）なので、末尾 2 バイトが文字の途中なら
                // 手を付けずに返す（境界を確かめずに切ると panic する。#3031）
                match s.split_at_checked(s.len() - 2) {
                    Some((head, tail)) => format!("{head}:{tail}"),
                    None => s,
                }
            } else {
                s
            }
        }
        _ => "unknown".into(),
    }
}

/// 起動時ロードの予算の状態を 1 行だけ出す（Issue #1139）。
///
/// **質問はしない**（標準 `tako setup` の質問ゼロ = #262）。予算内なら黙って素通りし、
/// 超過があるときだけ状態 + 最簡形の直し方を出す（#322）
fn print_context_budget_status() {
    let Ok(cwd) = std::env::current_dir() else {
        return;
    };
    let Some(line) = tako_control::context_budget::startup_line(&cwd, None) else {
        return;
    };
    eprintln!();
    eprintln!("起動時ロードの予算");
    eprintln!("  {line}");
}

#[cfg(test)]
mod tests {
    use super::*;
    use tako_control::setup::SetupConfig;

    /// #2892: `tako setup` の Claude の MCP の行と `tako setup-mcp` の要約は、ほかの行と同じく
    /// ホームを `~` に縮めて出す（前はこの 2 つだけ `/Users/<名前>/.claude.json` の絶対パスで、
    /// 初回起動の画面・録画に実ユーザー名が出ていた）。ホームの外・ホームが引けないときは縮めない
    #[test]
    fn issue2892_setupのmcpの行はホームをチルダに縮める() {
        use tako_control::dispatch::SetupMcpResult;
        let home = Path::new("/Users/testuser");
        let result = |target: &str, old: Option<&str>| SetupMcpResult {
            configured: true,
            already_existed: old.is_some(),
            repaired: old.is_some(),
            old_command: old.map(str::to_string),
            target_path: PathBuf::from(target),
            legacy_cleaned: false,
            legacy_clean_error: None,
        };
        let added = |target: &str| format!("  MCP: 設定を追加しました（{target}）");
        let bin = "/Users/testuser/Applications/tako.app/Contents/MacOS/tako";

        // 1) 新規に足した行（Issue の行そのもの）
        assert_eq!(
            claude_mcp_lines(
                &result("/Users/testuser/.claude.json", None),
                bin,
                Some(home)
            ),
            vec![added("~/.claude.json")],
            "#2892: tako setup の「MCP: 設定を追加しました」の行がホームを ~ に縮めていない"
        );
        // 2) ホームの下の別の置き場（CLAUDE_CONFIG_DIR を向けた先など）も同じ口で縮む
        assert_eq!(
            claude_mcp_lines(
                &result("/Users/testuser/.claude-alt/.claude.json", None),
                bin,
                Some(home)
            ),
            vec![added("~/.claude-alt/.claude.json")]
        );
        // 3) 修復の旧 / 新のコマンドも縮める
        assert_eq!(
            claude_mcp_lines(
                &result(
                    "/Users/testuser/.claude.json",
                    Some("/Users/testuser/dev/tako/target/debug/tako")
                ),
                bin,
                Some(home)
            ),
            vec![
                "  [修復] MCP: 登録パスが消失していたため付け替えました".to_string(),
                "         旧: ~/dev/tako/target/debug/tako".to_string(),
                "         新: ~/Applications/tako.app/Contents/MacOS/tako".to_string(),
            ],
            "#2892: MCP の修復の行の旧 / 新がホームの絶対パスのまま"
        );
        // 4) 境界: ホームの外・ホームと途中だけ一致するパス・ホームが引けないときは縮めない
        for (target, home, want) in [
            (
                "/opt/claude/.claude.json",
                Some(home),
                "/opt/claude/.claude.json",
            ),
            // 前方一致の対照はプレースホルダの組 alice / alice2（#927 の番犬の許可リスト）
            (
                "/Users/alice2/.claude.json",
                Some(Path::new("/Users/alice")),
                "/Users/alice2/.claude.json",
            ),
            (
                "/Users/testuser/.claude.json",
                None,
                "/Users/testuser/.claude.json",
            ),
        ] {
            assert_eq!(
                claude_mcp_lines(&result(target, None), bin, home),
                vec![added(want)],
                "{target} / ホーム {home:?}"
            );
        }
        // 5) Windows のホーム（区切りは元の文字のまま）
        assert_eq!(
            claude_mcp_lines(
                &result(r"C:\Users\winuser\.claude.json", None),
                r"C:\Program Files\tako\tako.exe",
                Some(Path::new(r"C:\Users\winuser"))
            ),
            vec![added(r"~\.claude.json")]
        );
        // 5b) #3061: 旧 settings.json を掃除できなかった理由を捨てずに出し、理由の中のパスも縮める
        let mut failed = result("/Users/testuser/.claude.json", None);
        failed.legacy_clean_error = Some(tako_control::SetupRefusal::McpConfigWrite {
            path: "/Users/testuser/.claude/settings.json".into(),
            error: "Permission denied (os error 13)".into(),
        });
        assert_eq!(
            claude_mcp_lines(&failed, bin, Some(home)),
            vec![
                added("~/.claude.json"),
                "  [警告] 旧 settings.json の無効な MCP 設定を除去できませんでした: \
                 ~/.claude/settings.json への書き込みに失敗: Permission denied (os error 13)"
                    .to_string(),
            ],
            "#3061: 掃除の失敗が表示されないか、理由のパスがホームの絶対パスのまま"
        );

        // 6) `tako setup-mcp` の要約（claude / codex / agy の書き先と、修復の旧 / 新）
        let resp = serde_json::json!({
            "agents": [
                { "agent": "claude", "configured": true, "already_existed": false,
                  "target_path": "/Users/testuser/.claude.json", "command": bin },
                { "agent": "codex", "configured": false, "already_existed": true,
                  "target_path": "/Users/testuser/.codex/config.toml", "command": bin },
                { "agent": "agy", "configured": true, "already_existed": true, "repaired": true,
                  "old_command": "/Users/testuser/old/tako",
                  "target_path": "/Users/testuser/.gemini/config/mcp_config.json", "command": bin },
            ]
        });
        assert_eq!(
            crate::setup_mcp_report_lines(&resp, Some(home)),
            vec![
                "  [設定] claude: 追加しました（~/.claude.json）".to_string(),
                "  [OK] codex: 既に設定されています（~/.codex/config.toml）".to_string(),
                "  [修復] agy: 登録パスが消失していたため付け替えました（~/.gemini/config/mcp_config.json）"
                    .to_string(),
                "         旧: ~/old/tako".to_string(),
                "         新: ~/Applications/tako.app/Contents/MacOS/tako".to_string(),
            ],
            "#2892: tako setup-mcp の要約の行がホームを ~ に縮めていない"
        );

        // 7) #3061: 旧 settings.json を掃除できなかった理由を出し、文の中のパスも縮める
        //    （ホームと途中だけ一致するパス = alice / alice2 は縮めない）
        let resp = serde_json::json!({
            "agents": [
                { "agent": "claude", "configured": false, "already_existed": true,
                  "target_path": "/Users/testuser/.claude.json", "command": bin,
                  "legacy_clean_error": "/Users/testuser/.claude/settings.json.tako.tmp.1.0 への書き込みに失敗: Permission denied (os error 13)" },
            ]
        });
        assert_eq!(
            crate::setup_mcp_report_lines(&resp, Some(home)),
            vec![
                "  [OK] claude: 既に設定されています（~/.claude.json）".to_string(),
                "         [警告] 旧 ~/.claude/settings.json の無効な MCP 設定を除去できませんでした: \
                 ~/.claude/settings.json.tako.tmp.1.0 への書き込みに失敗: Permission denied (os error 13)"
                    .to_string(),
            ],
            "#3061: 掃除の失敗が出ないか、理由のパスがホームの絶対パスのまま"
        );
        assert_eq!(
            crate::shorten_home_in_text(
                "/Users/alice2/x と /Users/alice/y",
                Some(Path::new("/Users/alice/"))
            ),
            "/Users/alice2/x と ~/y"
        );
        assert_eq!(
            crate::shorten_home_in_text(
                r"C:\Users\winuser\.claude\settings.json",
                Some(Path::new(r"C:\Users\winuser"))
            ),
            r"~\.claude\settings.json"
        );
        assert_eq!(
            crate::shorten_home_in_text("/x", Some(Path::new("/"))),
            "/x"
        );
        assert_eq!(
            crate::shorten_home_in_text("/Users/testuser/x", None),
            "/Users/testuser/x"
        );
    }

    /// #2798: codex の指示ファイルの書き先は、空・空白だけの `CODEX_HOME` でも `~/.codex/AGENTS.md`
    /// （前は空のパスへ join して**作業 dir の `AGENTS.md`** を指し、setup がそこへ書いていた）。
    /// 空でない値（相対パスも）は手を加えない
    #[test]
    fn issue2798_空のcodex_homeでも指示ファイルは既定の置き場() {
        if tako_core::run_alone!(issue2798_空のcodex_homeでも指示ファイルは既定の置き場)
        {
            return;
        }
        let scratch = tako_core::test_residue::ScratchDir::new("cli-setup-codex-home-2798");
        let home = scratch.path().join("home");
        let custom = scratch.path().join("custom-codex");
        // 子の中だけ（他のテストは居ない。子は終われば消えるので戻さない = #2400）
        std::env::set_var("HOME", &home);
        let cases: [(&str, Option<&std::ffi::OsStr>, PathBuf); 5] = [
            ("未設定", None, home.join(".codex")),
            ("空文字", Some("".as_ref()), home.join(".codex")),
            ("空白だけ", Some(" \t ".as_ref()), home.join(".codex")),
            ("絶対パス", Some(custom.as_os_str()), custom.clone()),
            (
                "相対パス",
                Some("rel/codex".as_ref()),
                PathBuf::from("rel/codex"),
            ),
        ];
        for (label, value, dir) in cases {
            match value {
                Some(v) => std::env::set_var(tako_control::codex_session::CODEX_HOME_ENV, v),
                None => std::env::remove_var(tako_control::codex_session::CODEX_HOME_ENV),
            }
            assert_eq!(
                instruction_path(SetupAgent::Codex),
                Some(dir.join("AGENTS.md")),
                "{label}"
            );
        }
    }

    /// #2810: `tako setup` が書く指示ファイルと、共通ルールの同期の書き先（`agents_sync`）・
    /// 導入計画の本体の置き場が同じ codex の置き場を見る（前は後の 2 つが `~/.codex` の決め打ちで、
    /// 空でない `CODEX_HOME` のとき setup の置き場とずれていた）。Windows の形（`D:\codex`）も見る
    #[test]
    fn issue2810_setupと同期と導入計画は同じcodexの置き場を見る() {
        if tako_core::run_alone!(issue2810_setupと同期と導入計画は同じcodexの置き場を見る)
        {
            return;
        }
        let scratch = tako_core::test_residue::ScratchDir::new("cli-setup-codex-readers-2810");
        let home = scratch.path().join("home");
        let custom = scratch.path().join("custom-codex");
        // 子の中だけ（他のテストは居ない。子は終われば消えるので戻さない = #2400）
        std::env::set_var("HOME", &home);
        let cases: [(&str, Option<&std::ffi::OsStr>, PathBuf); 5] = [
            ("未設定", None, home.join(".codex")),
            ("空文字", Some("".as_ref()), home.join(".codex")),
            ("絶対パス", Some(custom.as_os_str()), custom.clone()),
            (
                "Windows の形",
                Some(r"D:\codex".as_ref()),
                r"D:\codex".into(),
            ),
            (
                "相対パス",
                Some("rel/codex".as_ref()),
                PathBuf::from("rel/codex"),
            ),
        ];
        for (label, value, dir) in cases {
            match value {
                Some(v) => std::env::set_var(tako_control::codex_session::CODEX_HOME_ENV, v),
                None => std::env::remove_var(tako_control::codex_session::CODEX_HOME_ENV),
            }
            let setup_writes = instruction_path(SetupAgent::Codex);
            assert_eq!(setup_writes, Some(dir.join("AGENTS.md")), "{label}: setup");
            assert_eq!(
                tako_control::agents_sync::AgentKind::Codex.target_path(),
                setup_writes,
                "{label}: 同期の書き先"
            );
            let plan = tako_control::setup_bootstrap::install_plan_for(AgentKind::Codex)
                .expect("導入計画");
            assert_eq!(
                plan.payload,
                Some(dir.join("packages").join("standalone")),
                "{label}: 導入計画"
            );
        }
    }

    /// **#1510 の受け入れ条件 3**: GUI の初回起動の自動の段（`welcome::auto_setup_answers`）は、
    /// エージェント CLI の公式インストーラも brew / winget の依存導入も**走らせない**。
    /// `--yes` でも・端末があってもなくても・代行できる環境でもできない環境でも同じ
    #[test]
    fn issue1510_自動の段のanswersはネットワークからの導入を走らせない() {
        let gate = InstallGate::from_answers(&tako_control::welcome::auto_setup_answers());
        assert_eq!(gate, InstallGate::Deny);
        for can_run in [true, false] {
            assert_eq!(
                install_action(gate, can_run),
                InstallAction::Skip,
                "エージェント CLI の導入（can_run={can_run}）"
            );
        }
        for review in [false, true] {
            for assume_yes in [false, true] {
                for tty in [false, true] {
                    let mut mode = DepCheckMode::for_setup(review, assume_yes, gate);
                    mode.offer.stdin_is_terminal = tty;
                    let offer = setup_deps::offer_for(true, mode.offer);
                    assert!(
                        !matches!(
                            offer,
                            setup_deps::DepOffer::AutoInstall | setup_deps::DepOffer::Ask
                        ),
                        "依存の導入（review={review} yes={assume_yes} tty={tty}）: {offer:?}"
                    );
                }
            }
        }
    }

    /// 省略（ターミナルの `tako setup` / MCP `tako_setup`）は #1510 前のまま
    #[test]
    fn issue1510_省略時の導入の判断は従来どおり() {
        let gate = InstallGate::from_answers(&SetupAnswers::default());
        assert_eq!(gate, InstallGate::Allow);
        assert_eq!(install_action(gate, true), InstallAction::Run);
        assert_eq!(install_action(gate, false), InstallAction::Handoff);
        let mut mode = DepCheckMode::for_setup(false, true, gate);
        mode.offer.stdin_is_terminal = false;
        mode.offer.legacy = false;
        assert_eq!(
            setup_deps::offer_for(true, mode.offer),
            setup_deps::DepOffer::AutoInstall,
            "--yes は同意扱い（#1499）"
        );
    }

    /// #2428: 新しいタブでだけ引けるなら、PATH の欄がそう言う（「通っています」だけで終えない）
    #[test]
    fn issue2428_新しいタブでだけ引けるならpathの欄で言い分ける() {
        let label = |on_path: bool, needs_new_tab: Option<bool>| {
            let mut value = serde_json::json!({ "launcher_dir_on_path": on_path });
            if let Some(flag) = needs_new_tab {
                value["needs_new_tab"] = serde_json::json!(flag);
            }
            path_label(&value)
        };
        assert!(label(true, Some(true)).contains("tako で新しいタブを開くと使えます"));
        assert_eq!(label(true, Some(false)), "通っています");
        // 欄が無い応答（#2428 前の GUI が返す JSON）は前の表示のまま
        assert_eq!(label(true, None), "通っています");
        assert_eq!(label(false, Some(true)), "通っていません");
        assert_eq!(label(false, None), "通っていません");
    }

    /// #2233: 読めない default.yaml の値を「現在の default」として見せない
    #[test]
    fn issue2233_読めないdefaultは現在の値として表示しない() {
        let profile = tako_control::orchestrator::Profile::default();
        let ok = profile_summary_lines(&profile, None);
        assert!(ok
            .iter()
            .any(|l| l.starts_with("  現在の default: master=claude")));
        assert!(!ok.iter().any(|l| l.contains("警告")), "{ok:?}");

        let broken = profile_summary_lines(&profile, Some("d.yaml を読めない（r）"));
        assert!(
            broken.iter().any(|l| l == "  警告: d.yaml を読めない（r）"),
            "理由が出ていない: {broken:?}"
        );
        assert!(
            !broken.iter().any(|l| l.contains("現在の default")),
            "組み込み既定を現在の default と呼んでいる: {broken:?}"
        );
        assert!(broken
            .iter()
            .any(|l| l.starts_with("  組み込み既定: master=claude")));
    }

    /// #1621: `--answers` の sleep_guard は今の値へ重ね、空の答えは「答えなし」
    #[test]
    fn issue1621_sleep_guardの答えは今の値へ重ね空なら答えなし() {
        use tako_control::setup::SetupSleepGuardAnswers;
        use tako_control::sleep_guard::{PowerCondition, SleepGuardMode};

        let current = (SleepGuardMode::WhileAgentsRunning, PowerCondition::AcOnly);
        let answer = |mode: Option<&str>, power: Option<&str>| SetupSleepGuardAnswers {
            mode: mode.map(str::to_string),
            power: power.map(str::to_string),
        };
        assert_eq!(sleep_guard_from_answers(current, None), Ok(None));
        assert_eq!(
            sleep_guard_from_answers(current, Some(&answer(None, None))),
            Ok(None),
            "中身の無い sleep_guard を [input] として出さない"
        );
        assert_eq!(
            sleep_guard_from_answers(current, Some(&answer(Some("off"), None))),
            Ok(Some((SleepGuardMode::Off, PowerCondition::AcOnly))),
            "答えの無い power は今の値のまま"
        );
        assert_eq!(
            sleep_guard_from_answers(current, Some(&answer(None, Some("always")))),
            Ok(Some((
                SleepGuardMode::WhileAgentsRunning,
                PowerCondition::Always
            )))
        );
        assert!(sleep_guard_from_answers(current, Some(&answer(Some("nope"), None))).is_err());
    }

    /// #1621: スリープ防止の段の見出しは、どの経路でも状態の行が 1 行だけ
    #[test]
    fn issue1621_スリープ防止の段は状態を1度だけ出す() {
        use tako_control::sleep_guard::{PowerCondition, SleepGuardMode};

        let current = (SleepGuardMode::WhileAgentsRunning, PowerCondition::AcOnly);
        let state_lines = |lines: &[String]| {
            lines
                .iter()
                .filter(|l| l.contains("スリープ防止: mode="))
                .count()
        };
        // 標準 setup（非対話）: 今の値 + 変え方
        let standard = sleep_guard_stage_lines(current, None, false);
        assert_eq!(state_lines(&standard), 1, "{standard:?}");
        assert!(standard
            .iter()
            .any(|l| l == "  スリープ防止: mode=while-agents-running, power=ac-only"));
        assert!(standard
            .iter()
            .any(|l| l.contains("設定変更: tako sleep-guard set")));
        // `--review`: 今の値のあとに対話が続く（変え方の行は対話が兼ねる）
        let review = sleep_guard_stage_lines(current, None, true);
        assert_eq!(state_lines(&review), 1, "{review:?}");
        assert!(
            !review.iter().any(|l| l.contains("設定変更:")),
            "{review:?}"
        );
        // `--answers`（MCP `tako_setup` も同じ）: 当てる値を [input] で 1 度だけ。
        // 当てる前の値も「設定変更:」の案内も出さない（#1621 前はどちらも出ていた）
        for interactive in [false, true] {
            let answered = sleep_guard_stage_lines(
                current,
                Some((SleepGuardMode::Off, PowerCondition::AcOnly)),
                interactive,
            );
            assert_eq!(state_lines(&answered), 1, "{answered:?}");
            assert!(answered
                .iter()
                .any(|l| l == "  [input] スリープ防止: mode=off, power=ac-only"));
            assert!(
                !answered.iter().any(|l| l.contains("while-agents-running")),
                "当てる前の値を出している: {answered:?}"
            );
            assert!(
                !answered.iter().any(|l| l.contains("設定変更:")),
                "{answered:?}"
            );
        }
    }

    // config.yaml のスキーマ・後方互換のテストは tako_control::setup 側にある（Issue #94）

    #[test]
    fn config_from_default_yaml() {
        let config: SetupConfig = serde_yaml::from_str(CONFIG_DEFAULT).unwrap();
        assert!(config.orchestrator.auto_close);
        assert!(!config.setup.completed);
        // モデル設定キーはテンプレに含まれない（profiles/*.yaml が正。Issue #27）
        assert!(!CONFIG_DEFAULT.contains("master_model"));
        assert!(!CONFIG_DEFAULT.contains("worker_model"));
    }

    /// **#2789 の受け入れ条件 1**: `--answers @<file>` と `--answers -` が、UTF-8（BOM 無し / 有り）・
    /// BOM 付きの UTF-16LE / BE を同じ答えとして読む（CLI の読み取りの段から通す）。
    /// 修正前は `read_to_string` が UTF-16 を読み取りの段で断り、UTF-8 の BOM は JSON の解析で落ちた
    #[test]
    fn issue2789_answersのファイルと標準入力は4つの符号化で同じ答えになる() {
        let text = "{\r\n  \"selected_agent\": \"claude\",\r\n  \
                    \"provider_plans\": { \"claude\": \"max\" },\r\n  \
                    \"instruction_content\": \"# 日本語のルール 🎉\",\r\n  \
                    \"install\": false,\r\n  \"launch_agent\": \"none\"\r\n}\r\n";
        let want = serde_json::to_value(SetupAnswers::from_json(text).unwrap()).unwrap();
        let utf16 = |bom: [u8; 2], unit: fn(u16) -> [u8; 2]| {
            let mut out = bom.to_vec();
            out.extend(text.encode_utf16().flat_map(unit));
            out
        };
        let mut utf8_bom = vec![0xef, 0xbb, 0xbf];
        utf8_bom.extend(text.as_bytes());
        let tmp = tako_core::test_residue::ScratchDir::new("setup-answers-2789");
        for (name, bytes) in [
            ("utf8", text.as_bytes().to_vec()),
            ("utf8-bom", utf8_bom),
            ("utf16le", utf16([0xff, 0xfe], u16::to_le_bytes)),
            ("utf16be", utf16([0xfe, 0xff], u16::to_be_bytes)),
        ] {
            let file = tmp.join(format!("{name}.json"));
            std::fs::write(&file, &bytes).unwrap();
            let arg = format!("@{}", file.display());
            let mut no_stdin = std::io::empty();
            let from_file = load_answers_from(Some(&arg), &mut no_stdin)
                .unwrap_or_else(|e| panic!("--answers @{name}.json を読めない: {e}"));
            let mut stdin = std::io::Cursor::new(bytes);
            let from_stdin = load_answers_from(Some("-"), &mut stdin)
                .unwrap_or_else(|e| panic!("--answers -（{name}）を読めない: {e}"));
            assert_eq!(
                serde_json::to_value(from_file).unwrap(),
                want,
                "@{name}.json"
            );
            assert_eq!(
                serde_json::to_value(from_stdin).unwrap(),
                want,
                "- の {name}"
            );
        }
        // 引数の JSON も同じ口を通る（先頭の BOM 文字は剥がす）
        let mut no_stdin = std::io::empty();
        let inline = load_answers_from(Some(&format!("\u{feff}{text}")), &mut no_stdin).unwrap();
        assert_eq!(serde_json::to_value(inline).unwrap(), want, "引数");
    }

    #[test]
    fn pending_changes_file_sync() {
        let tmp = tako_core::test_residue::ScratchDir::new("setup-pending-sync");
        let pending = pending_changes(0).unwrap();
        assert!(!pending.is_empty(), "初期エントリが存在する");
        // 未適用あり → pending-changes.md が書き出される
        sync_pending_changes_file(&tmp, &pending, 0).unwrap();
        let path = pending_changes_path(&tmp);
        assert!(path.is_file());
        let content = std::fs::read_to_string(&path).unwrap();
        assert!(content.contains("rev 1"));
        // 追従完了（未適用ゼロ）→ 消える（stale 防止）
        sync_pending_changes_file(&tmp, &[], 4).unwrap();
        assert!(!path.exists());
        // 無い状態での再同期も no-op で成功する
        sync_pending_changes_file(&tmp, &[], 4).unwrap();
    }

    use tako_control::setup_deps::DepInstaller;

    /// 依存表の正本は `tako_control::setup_deps`（#1057）。ここでは
    /// **CLI 側の前提**（エージェント CLI と混ざらない・件数）だけを固定する
    #[test]
    fn external_deps_table_is_consistent() {
        use tako_core::platform::support::Platform;
        for platform in [Platform::MacOs, Platform::Windows] {
            let deps = setup_deps::deps(platform);
            // エージェント CLI は 3 者から別途検出するため、汎用依存表には含めない
            assert!(deps.iter().all(|dep| !SetupAgent::ALL
                .iter()
                .any(|agent| agent.as_str() == dep.bin)));
            // 依存は 器 / git / tailscale の 3 つ（#282: 旧トンネル用依存は削除済み。
            // #286: tailscale を弾 6 で追加）
            assert_eq!(deps.len(), 3, "{platform:?}");
        }
        // 永続化の器は macOS では tmux（remote と永続化 = master / worker の生存が対象機能。#2792）
        let mac = setup_deps::deps(Platform::MacOs);
        let tmux = mac.iter().find(|d| d.bin == "tmux").expect("tmux が要る");
        assert!(!tmux.required);
        assert!(tmux.purpose.ja().contains("tako remote"));
        assert_eq!(
            tmux.installer,
            Some(DepInstaller::Brew { pkg: "tmux" }),
            "macOS はその場導入できる"
        );
    }

    // 依存チェック段の契約（標準 `tako setup` でも [y/N] を聞く / 設定値の質問は
    // 増やさない / 聞く前に導入計画を見せる）の番犬は
    // `crates/tako-control/tests/issue1499_setup_deps_prompt_watchdog.rs` にある。
    // **ここへ書くと自己参照で嘘をつく**（禁止パターンをテスト自身が文字列で
    // 持つので `include_str!` の走査に当たる = #1499 の実測）。向こうは
    // `production_range` でテスト領域を潰してから見るので当たらない

    fn detected(kind: SetupAgent, authenticated: bool, plan: Option<&str>) -> DetectedAgent {
        DetectedAgent {
            kind,
            path: format!("/fake/{}", kind.as_str()),
            authenticated,
            plan: plan.map(str::to_string),
            auth_unconfirmed_secs: None,
        }
    }

    // --- 認証の問い合わせの打ち切り（#2942）---

    #[test]
    fn 検出行の認証の欄は打ち切りを未認証と言わない() {
        use tako_core::i18n::Lang;
        let ok = detected(SetupAgent::Claude, true, Some("max"));
        assert_eq!(detected_auth_label(&ok, Lang::Ja), "認証済み");
        let no = detected(SetupAgent::Claude, false, None);
        assert_eq!(detected_auth_label(&no, Lang::Ja), "未認証");
        let mut hung = detected(SetupAgent::Claude, false, None);
        hung.auth_unconfirmed_secs = Some(10);
        // 環境診断と同じ文面（`HealthText::AuthUnknown`）・表示言語に従う（#2365）
        assert_eq!(
            detected_auth_label(&hung, Lang::Ja),
            "認証: 不明（10 秒で応答なし）"
        );
        assert_eq!(
            detected_auth_label(&hung, Lang::En),
            "auth: unknown (no response in 10 s)"
        );
    }

    #[test]
    fn 導入状況の表示は認証の打ち切りを未ログインと言わない() {
        use tako_core::i18n::Lang;
        let hung = serde_json::json!({
            "agent": "claude",
            "next_step": "auth",
            "authenticated": false,
            "auth_unconfirmed": { "label": "claude auth status --json", "waited_secs": 4 },
        });
        assert_eq!(auth_step_unconfirmed_secs(&hung), Some(4));
        assert_eq!(auth_label(&hung, Lang::Ja), "不明");
        assert_eq!(
            auth_unknown_line("claude", 4, Lang::Ja),
            "claude: 認証: 不明（4 秒で応答なし）"
        );
        assert_eq!(
            auth_unknown_line("claude", 4, Lang::En),
            "claude: auth: unknown (no response in 4 s)"
        );
        // 確かめた答え（本当に未ログイン）は今まで通り
        let no = serde_json::json!({
            "agent": "claude",
            "next_step": "auth",
            "authenticated": false,
            "auth_unconfirmed": null,
        });
        assert_eq!(auth_step_unconfirmed_secs(&no), None);
        assert_eq!(auth_label(&no, Lang::Ja), "未ログイン");
        // PATH の段なら段は認証で決まっていない（段の行は今まで通り・認証の欄だけ「不明」）
        let mut path = hung.clone();
        path["next_step"] = "path".into();
        assert_eq!(auth_step_unconfirmed_secs(&path), None);
        assert_eq!(auth_label(&path, Lang::Ja), "不明");
        // 認証済みは打ち切りの欄より先に見る
        let ok = serde_json::json!({ "next_step": "ready", "authenticated": true });
        assert_eq!(auth_label(&ok, Lang::Ja), "済み");
    }

    #[test]
    fn 未導入の系統も選択肢に並び選ぶと導入案内が返る() {
        // 検出済みは claude だけ。codex / agy は「未導入」として 2) 3) に並ぶ（#1002）
        let agents = vec![detected(SetupAgent::Claude, true, Some("pro"))];
        assert_eq!(
            missing_agents(&agents),
            vec![SetupAgent::Codex, SetupAgent::Agy]
        );
        let err = choose_setup_agent(&agents, "2").expect_err("未導入は選べない");
        assert!(err.contains("codex"), "どの CLI かを名指しする: {err}");
        // 文言は表示言語で変わるので**言語に依らない事実**で見る（#608 / #807 の作法）。
        // 「次の一手」が日英そろっていることは agent_cli 側のテストが担保する
        // 導入コマンドの正本は `agent_install::current_recipe`（#1278 / #920）。
        // リテラルの `install.sh` は macOS のレシピにしか無く Windows で落ちる
        let install = tako_core::platform::agent_install::current_recipe(
            tako_core::platform::agent_install::AgentKind::Codex,
        )
        .source
        .official_command;
        assert!(err.contains(install), "導入コマンドが要る: {err}");
        let err = choose_setup_agent(&agents, "3").expect_err("未導入は選べない");
        assert!(err.contains("agy"), "{err}");
        // 未導入ぶんより後ろは範囲外
        let err = choose_setup_agent(&agents, "4").expect_err("範囲外");
        assert!(err.contains("1〜3"), "{err}");
        // 3 系統とも入っているなら未導入は 0 件（並びが増えない）
        let all = vec![
            detected(SetupAgent::Claude, true, None),
            detected(SetupAgent::Codex, true, None),
            detected(SetupAgent::Agy, true, None),
        ];
        assert!(missing_agents(&all).is_empty());
        assert!(choose_setup_agent(&all, "4").is_err());
    }

    #[test]
    fn モデル選択は1番が常にcli既定に任せる() {
        use tako_control::agent_models;
        let models = agent_models::builtin_claude_models();
        // 空入力と 1 は「指定しない」（#27 の教訓。tako がモデルを固定しない）
        assert_eq!(resolve_model_choice(&models, ""), Ok(None));
        assert_eq!(resolve_model_choice(&models, "  "), Ok(None));
        assert_eq!(resolve_model_choice(&models, "1"), Ok(None));
        // 2 以降が一覧の 0 始まり添字
        assert_eq!(resolve_model_choice(&models, "2"), Ok(Some(0)));
        assert_eq!(resolve_model_choice(&models, "4"), Ok(Some(2)));
        let err = resolve_model_choice(&models, "5").expect_err("範囲外");
        assert!(err.contains("1〜4"), "{err}");
        assert!(resolve_model_choice(&models, "opus").is_err(), "番号で入力");
    }

    #[test]
    fn effort選択も1番が変更しない() {
        let efforts = vec!["low".to_string(), "high".to_string()];
        assert_eq!(resolve_effort_choice(&efforts, ""), Ok(None));
        assert_eq!(resolve_effort_choice(&efforts, "1"), Ok(None));
        assert_eq!(
            resolve_effort_choice(&efforts, "3"),
            Ok(Some("high".to_string()))
        );
        assert!(resolve_effort_choice(&efforts, "4").is_err());
        assert!(resolve_effort_choice(&efforts, "high").is_err());
    }

    /// 検出ゼロでも設定の書き先は決まる（#1501）。**優先順位に意味がある**:
    /// 前回値を踏み越えて別系統のファイルを作らない
    #[test]
    fn 検出ゼロの書き先は前回値_bootstrapの対象_claudeの順() {
        assert_eq!(
            fallback_agent(Some("codex"), Some(AgentKind::Claude)),
            SetupAgent::Codex,
            "前回選んだ系統が最優先（次に入れるのはそれ）"
        );
        assert_eq!(
            fallback_agent(None, Some(AgentKind::Agy)),
            SetupAgent::Agy,
            "前回値が無ければゼロスタート導入が面倒を見ていた系統"
        );
        assert_eq!(
            fallback_agent(None, None),
            SetupAgent::Claude,
            "どちらも無ければ推奨（claude）"
        );
        assert_eq!(
            fallback_agent(Some("bogus"), None),
            SetupAgent::Claude,
            "読めない前回値は推奨へ落とす（黙って別系統にしない）"
        );
    }

    #[test]
    fn 系統の写しは新しいenumを作らずに済んでいる() {
        use tako_control::orchestrator::agent::WorkerAgent;
        // SetupAgent は非公開 enum なので、対応は agent_parity のソース走査 +
        // ここでの値の突き合わせで担保する（`.agent/agent-enums.md`）
        for kind in SetupAgent::ALL {
            assert_eq!(worker_agent_of(kind).as_str(), kind.as_str());
            // ゼロスタート導入の系統（境界 B17）とも 1:1（#989）。
            // 往復するので「片方だけ増えた」が検出できる
            assert_eq!(kind.install_kind().as_str(), kind.as_str());
            assert_eq!(SetupAgent::from_install_kind(kind.install_kind()), kind);
            assert_eq!(kind.support_agent().as_str(), kind.as_str());
        }
        assert_eq!(WorkerAgent::ALL.len(), SetupAgent::ALL.len());
        assert_eq!(AgentKind::ALL.len(), SetupAgent::ALL.len());
    }

    /// 未導入案内の 1 行が**境界 B17 の公式コマンド**になっている（#989 / #322）。
    /// それまでは URL 文字列を別に持っていて、実際に走るコマンドとずれていた
    #[test]
    fn 未導入案内は公式コマンドを出す() {
        for kind in SetupAgent::ALL {
            let hint = kind.install_hint();
            let official = tako_core::platform::agent_install::current_recipe(kind.install_kind())
                .source
                .official_command;
            assert_eq!(hint, official, "{} の案内", kind.as_str());
            // そのまま打てる形（#322 の最簡形）
            assert!(hint.contains("://"), "{}: {hint}", kind.as_str());
        }
    }

    #[test]
    fn 複数cliでは認証済みを既定にして番号選択を反映する() {
        let agents = vec![
            detected(SetupAgent::Claude, false, None),
            detected(SetupAgent::Codex, true, Some("plus")),
            detected(SetupAgent::Agy, true, None),
        ];
        assert_eq!(default_agent_index(&agents), 2);
        assert_eq!(choose_setup_agent(&agents, ""), Ok(SetupAgent::Codex));
        assert_eq!(choose_setup_agent(&agents, "3"), Ok(SetupAgent::Agy));
        assert!(choose_setup_agent(&agents, "4").is_err());
        assert_eq!(
            select_setup_agent(&agents, Some("agy"), true, true),
            Ok((SetupAgent::Agy, SetupValueSource::Previous))
        );
    }

    #[test]
    fn 認証済みかつ導入済みのproviderだけをプラン解決対象にする() {
        let agents = vec![
            detected(SetupAgent::Claude, true, Some("pro")),
            detected(SetupAgent::Codex, false, None),
        ];
        assert_eq!(
            detected_provider_plans(&agents),
            vec![(Provider::Claude, Some("pro".into()))]
        );

        let single = vec![detected(SetupAgent::Claude, true, Some("pro"))];
        assert_eq!(detected_provider_plans(&single).len(), 1);
        assert!(detected_provider_plans(&single)
            .iter()
            .all(|(provider, _)| *provider != Provider::Gpt && *provider != Provider::Google));

        let max = collect_provider_plans(
            &[detected(SetupAgent::Claude, true, Some("max"))],
            &BTreeMap::new(),
            false,
            true,
            &mut || panic!("--yes は問いを読まない"),
        );
        assert_eq!(max["claude"].value, "max");
        assert_eq!(max["claude"].source, SetupValueSource::Detected);
    }

    /// `--review` の対話（前回値を引き継がず、問いを読む）でプランを決める
    fn review_plan(
        agents: &[DetectedAgent],
        previous: &BTreeMap<String, String>,
        input: &str,
    ) -> BTreeMap<String, ResolvedSetupValue> {
        collect_provider_plans(agents, previous, false, false, &mut || input.to_string())
    }

    #[test]
    fn issue1506_reviewで答えずに進めても保存済みの倍率を保つ() {
        // #1506 の症状: 既定が「3) 不明」固定なので Enter だけで max-5x が max へ戻った
        let agents = [detected(SetupAgent::Claude, true, Some("max"))];
        for saved in ["max-5x", "max-20x"] {
            let previous = BTreeMap::from([("claude".to_string(), saved.to_string())]);
            // "" は非 TTY の EOF（read_line が 0 バイトで返る）= 答えなかったのと同じ
            for input in ["\n", ""] {
                let plans = review_plan(&agents, &previous, input);
                assert_eq!(plans["claude"].value, saved, "入力 {input:?}");
                assert_eq!(plans["claude"].source, SetupValueSource::Previous);
            }
        }
        let max = plan_question(Provider::Claude, Some("max"));
        assert_eq!(
            max.default_label(Some("max-5x")),
            "1",
            "既定の表記も前回値を指す"
        );
        assert_eq!(max.default_label(Some("max-20x")), "2");
    }

    #[test]
    fn issue1506_reviewで答えなかった結果は標準setupの引き継ぎと揃う() {
        // Enter を押し続けた `--review` と前回値を引き継ぐ標準 setup が**同じ値**を保存する。
        // ずれると「見直しただけで設定が変わる」（#1506）。検出値と食い違う前回値・
        // 選択肢に無い値・前回値なしも含めて全部揃うこと
        let cases: &[(SetupAgent, Option<&str>, Option<&str>)] = &[
            (SetupAgent::Claude, Some("max"), Some("max-5x")),
            (SetupAgent::Claude, Some("max"), Some("max-20x")),
            (SetupAgent::Claude, Some("max"), Some("max")),
            // 検出値 max と食い違う前回値は保たない（検出値を優先 = FR-2.14.8）
            (SetupAgent::Claude, Some("max"), Some("pro")),
            (SetupAgent::Claude, Some("max"), Some("max-50x")),
            (SetupAgent::Claude, Some("max"), None),
            (SetupAgent::Claude, None, Some("pro")),
            // 選択肢に無い検出由来の値（normalize_plan は任意の文字列を返しうる）
            (SetupAgent::Claude, None, Some("team")),
            (SetupAgent::Claude, None, None),
            (SetupAgent::Claude, Some("pro"), Some("max-5x")),
            (SetupAgent::Codex, None, Some("plus")),
            (SetupAgent::Codex, None, Some("business")),
            (SetupAgent::Codex, None, None),
            (SetupAgent::Agy, None, Some("google-ai-pro")),
            (SetupAgent::Agy, None, None),
        ];
        for &(kind, plan, saved) in cases {
            let agents = [detected(kind, true, plan)];
            let key = kind.provider().as_str().to_string();
            let previous: BTreeMap<String, String> = saved
                .map(|saved| (key.clone(), saved.to_string()))
                .into_iter()
                .collect();
            let standard = collect_provider_plans(&agents, &previous, true, true, &mut || {
                panic!("標準 setup は問いを読まない")
            });
            let review = review_plan(&agents, &previous, "\n");
            assert_eq!(
                review[&key].value,
                standard[&key].value,
                "{} detected={plan:?} previous={saved:?}: --review の Enter が標準 setup と違う値を保存した",
                kind.as_str()
            );
        }
    }

    #[test]
    fn issue1506_明示の選択は反映され範囲外の番号は答えなかった扱い() {
        let agents = [detected(SetupAgent::Claude, true, Some("max"))];
        let previous = BTreeMap::from([("claude".to_string(), "max-5x".to_string())]);
        let chosen = review_plan(&agents, &previous, "2\n");
        assert_eq!(chosen["claude"].value, "max-20x");
        assert_eq!(chosen["claude"].source, SetupValueSource::Input);
        // 「不明」も明示で選べる（前回値より答えが勝つ）
        let unknown = review_plan(&agents, &previous, " 3 \n");
        assert_eq!(unknown["claude"].value, "max");
        assert_eq!(unknown["claude"].source, SetupValueSource::Input);
        // #1506 前は問いの選択肢数に関係なく 1〜7 を回答として受け、`4` で max が保存された
        for input in ["4\n", "7\n", "0\n", "9\n", "abc\n", "1x\n", "+1\n"] {
            let kept = review_plan(&agents, &previous, input);
            assert_eq!(kept["claude"].value, "max-5x", "入力 {input:?}");
            assert_eq!(kept["claude"].source, SetupValueSource::Previous);
        }
        // Max 以外の問いでも同じ（GPT は 6 択なので 7 は範囲外）
        let codex = [detected(SetupAgent::Codex, true, None)];
        let gpt_previous = BTreeMap::from([("gpt".to_string(), "plus".to_string())]);
        assert_eq!(
            review_plan(&codex, &gpt_previous, "7\n")["gpt"].value,
            "plus"
        );
        assert_eq!(
            review_plan(&codex, &gpt_previous, "3\n")["gpt"].value,
            "pro"
        );
    }

    #[test]
    fn issue1506_前回値が無い初回の問いは従来どおり() {
        let max = plan_question(Provider::Claude, Some("max"));
        assert_eq!(max.default_label(None), "3");
        let agents = [detected(SetupAgent::Claude, true, Some("max"))];
        let first = review_plan(&agents, &BTreeMap::new(), "\n");
        assert_eq!(first["claude"].value, "max");
        assert_eq!(first["claude"].source, SetupValueSource::Default);
        for (provider, agent, label) in [
            (Provider::Claude, SetupAgent::Claude, "7"),
            (Provider::Gpt, SetupAgent::Codex, "6"),
            (Provider::Google, SetupAgent::Agy, "5"),
        ] {
            assert_eq!(plan_question(provider, None).default_label(None), label);
            let plans = review_plan(&[detected(agent, true, None)], &BTreeMap::new(), "\n");
            assert_eq!(plans[provider.as_str()].value, "unknown");
            assert_eq!(plans[provider.as_str()].source, SetupValueSource::Default);
        }
        // 選択肢に無い前回値は値そのもので見せる（番号へ化けさせない）
        assert_eq!(
            plan_question(Provider::Claude, None).default_label(Some("team")),
            "team"
        );
    }

    #[test]
    fn プランの問いは表示の番号と保存する値の数が揃う() {
        // 番号 → 値の対応は `choices` 1 か所。表示だけ増減するとずれるので数を突き合わせる
        for (provider, detected) in [
            (Provider::Claude, Some("max")),
            (Provider::Claude, None),
            (Provider::Gpt, None),
            (Provider::Google, None),
        ] {
            let question = plan_question(provider, detected);
            let shown: Vec<usize> = question
                .lines
                .iter()
                .flat_map(|line| line.split_whitespace())
                .filter_map(|word| word.strip_suffix(')')?.parse().ok())
                .collect();
            assert_eq!(
                shown,
                (1..=question.choices.len()).collect::<Vec<_>>(),
                "{} detected={detected:?}",
                provider.as_str()
            );
        }
    }

    #[test]
    fn プラン規模でeffortとworker方針を推奨する() {
        let single = vec![detected(SetupAgent::Claude, true, Some("pro"))];
        let single_plans = BTreeMap::from([
            ("claude".into(), "pro".into()),
            ("gpt".into(), "unknown".into()),
            ("google".into(), "unknown".into()),
        ]);
        let (profile, _) = recommended_profile(SetupAgent::Claude, &single, &single_plans);
        assert_eq!(profile.master_agent.as_deref(), Some("claude"));
        assert_eq!(profile.worker_agent.as_deref(), Some("claude"));
        assert_eq!(profile.effort, "high");
        assert_eq!(
            profile.worker_model_policy,
            tako_control::orchestrator::WorkerModelPolicy::Inherit
        );
        assert!(profile.model.is_none(), "モデルは陳腐化しない CLI 既定");

        let multiple = vec![
            detected(SetupAgent::Claude, true, Some("pro")),
            detected(SetupAgent::Codex, true, Some("pro")),
            detected(SetupAgent::Agy, true, None),
        ];
        let multiple_plans = BTreeMap::from([
            ("claude".into(), "pro".into()),
            ("gpt".into(), "pro".into()),
            ("google".into(), "free".into()),
        ]);
        let (profile, _) = recommended_profile(SetupAgent::Codex, &multiple, &multiple_plans);
        assert_eq!(profile.master_agent.as_deref(), Some("codex"));
        assert_eq!(profile.worker_agent.as_deref(), Some("codex"));
        assert_eq!(profile.effort, "xhigh");
        assert_eq!(
            profile.worker_model_policy,
            tako_control::orchestrator::WorkerModelPolicy::Delegate
        );
        assert_eq!(
            profile
                .worker_agents
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            vec!["agy", "claude", "codex"]
        );
        assert!(profile.worker_agents["codex"].skip_permissions);
        assert!(profile.worker_agents["agy"].effort.is_none());
    }

    #[test]
    fn embedded_resources_not_empty() {
        assert!(!SYSTEM_PROMPT.is_empty());
        assert_eq!(RECOMMENDED_SECTIONS.len(), 8);
        for (rel_path, content) in RECOMMENDED_SECTIONS {
            assert!(!content.is_empty(), "{rel_path} が空");
        }
        assert!(!CONFIG_DEFAULT.is_empty());
        assert!(!INSTRUCTIONS_DEFAULT.is_empty());
        assert!(!CHANGES_YAML.is_empty());
    }

    #[test]
    fn system_prompt_mentions_update_follow_flow() {
        // setup エージェントがアップデート追従を実施できるよう、system prompt に
        // pending-changes.md への言及がある（Issue #94）
        assert!(SYSTEM_PROMPT.contains("pending-changes.md"));
        assert!(SYSTEM_PROMPT.contains("changes.yaml"));
    }

    /// **#513 受け入れ条件 3**: 設定共有はオプションであり、
    /// 標準 setup（`--review` なし）では質問が 1 つも増えないこと
    mod config_share_step {
        use super::super::{decide_config_share_step, ConfigShareStep};
        use tako_control::setup::SetupConfigShareAnswers;

        fn decide(
            review: bool,
            assume_yes: bool,
            is_tty: bool,
            linked: bool,
            answers: Option<&SetupConfigShareAnswers>,
        ) -> ConfigShareStep {
            decide_config_share_step(review, assume_yes, is_tty, linked, answers)
        }

        #[test]
        fn 標準setupは対話端末でも質問しない() {
            // review=false = 標準 setup。TTY があっても Ask にならない（#262 質問ゼロ）
            assert_eq!(
                decide(false, false, true, false, None),
                ConfigShareStep::Info
            );
        }

        #[test]
        fn yesと非対話も質問しない() {
            assert_eq!(decide(true, true, true, false, None), ConfigShareStep::Info);
            assert_eq!(
                decide(true, false, false, false, None),
                ConfigShareStep::Info
            );
        }

        #[test]
        fn reviewの対話でだけ聞く() {
            assert_eq!(decide(true, false, true, false, None), ConfigShareStep::Ask);
        }

        #[test]
        fn 明示回答は非対話で配線する() {
            let answers = SetupConfigShareAnswers {
                enable: Some(true),
                repo: Some("~/tako-config-sync".into()),
                ..Default::default()
            };
            assert_eq!(
                decide(false, true, false, false, Some(&answers)),
                ConfigShareStep::Link {
                    repo: Some("~/tako-config-sync".into()),
                    path: None,
                    remote: None,
                }
            );
        }

        #[test]
        fn 明示的に無効なら何もしない() {
            let answers = SetupConfigShareAnswers {
                enable: Some(false),
                ..Default::default()
            };
            assert_eq!(
                decide(true, false, true, false, Some(&answers)),
                ConfigShareStep::Skip
            );
            // enable 省略も「触らない」（既定で有効化しない）
            let empty = SetupConfigShareAnswers::default();
            assert_eq!(
                decide(true, false, true, false, Some(&empty)),
                ConfigShareStep::Skip
            );
        }

        #[test]
        fn 配線済みなら聞き直さない() {
            assert_eq!(
                decide(true, false, true, true, None),
                ConfigShareStep::AlreadyLinked
            );
        }
    }

    /// 表示（setup サマリ / `--check`）の文言（Issue #793）。
    /// 判定は `config_share::env` の純粋関数、ここで見るのは「何をどう見せるか」
    mod config_share_notice {
        use tako_control::config_share::env::{
            ExternalKind, ExternalManaged, GhStatus, ShareEnvironment,
        };
        use tako_control::diagnostics::config_share_lines;

        fn env(linked: bool, external: Vec<ExternalManaged>) -> ShareEnvironment {
            ShareEnvironment {
                linked,
                repo: linked.then(|| "~/tako-config-sync".to_string()),
                repo_ok: linked,
                external,
                gh: (!linked).then_some(GhStatus::Authenticated),
            }
        }

        fn dotfiles(repo_rel: &str) -> ExternalManaged {
            ExternalManaged {
                root: "claude",
                path: "~/.claude".into(),
                kind: ExternalKind::Symlink,
                repo: "~/dotfiles".into(),
                same_place: ExternalManaged::shares_place("claude", repo_rel),
                repo_rel: repo_rel.into(),
            }
        }

        fn joined(env: &ShareEnvironment, verbose: bool) -> String {
            config_share_lines(env, verbose).join("\n")
        }

        #[test]
        fn 表示に質問は含まれない() {
            for verbose in [true, false] {
                for env in [
                    env(false, vec![]),
                    env(false, vec![dotfiles("claude")]),
                    env(true, vec![]),
                ] {
                    let text = joined(&env, verbose);
                    assert!(
                        !text.contains("[y/N]") && !text.contains("しますか"),
                        "標準 setup の表示で質問してはいけない（#262）: {text}"
                    );
                }
            }
        }

        #[test]
        fn 配線済みなら勧誘文言を出さない() {
            let text = joined(&env(true, vec![dotfiles("claude")]), true);
            assert!(text.contains("配線済み"), "{text}");
            assert!(
                !text.contains("tako config init") && !text.contains("tako config link"),
                "配線済みで新規配線を勧めない（#793 受け入れ条件 4）: {text}"
            );
        }

        #[test]
        fn 未配線かつ既存運用なしなら新規作成を案内する() {
            let text = joined(&env(false, vec![]), true);
            assert!(text.contains("未配線"), "{text}");
            assert!(text.contains("tako config init"), "{text}");
        }

        #[test]
        fn 既存の外部管理を検出したら相乗りを先に出す() {
            let text = joined(&env(false, vec![dotfiles("claude")]), true);
            assert!(
                text.contains("~/.claude は既に ~/dotfiles で管理"),
                "{text}"
            );
            assert!(
                text.contains("tako config link ~/dotfiles"),
                "相乗り先を最簡形で示す（#322）: {text}"
            );
            assert!(
                text.contains("二重管理"),
                "別リポジトリを作る危険を明示する（#793 受け入れ条件 3）: {text}"
            );
            assert!(
                !text.contains("tako config init"),
                "既存運用があるのに新規作成を第一案にしない: {text}"
            );
        }

        #[test]
        fn 置き場が違えば重複を明示する() {
            let same = joined(&env(false, vec![dotfiles("claude")]), false);
            assert!(same.contains("tako の置き場と一致"), "{same}");
            let differs = joined(&env(false, vec![dotfiles("home/.claude")]), false);
            assert!(differs.contains("tako の置き場とは別"), "{differs}");
        }

        #[test]
        fn checkは説明行を足さない() {
            let check = config_share_lines(&env(false, vec![]), false);
            let summary = config_share_lines(&env(false, vec![]), true);
            assert_eq!(check.len(), 1, "--check は 1 行: {check:?}");
            assert!(summary.len() > check.len(), "サマリでは説明を足す");
        }
    }
}
