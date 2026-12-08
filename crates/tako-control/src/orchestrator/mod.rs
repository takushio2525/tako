//! orchestrator — マスターオーケストレーター機能（projects.yaml 管理 + worker spawn/watch）
//!
//! `tako master` で claude のマスターエージェントを起動し、MCP ツール / CLI から
//! 子 worker の spawn・監視・プロジェクト管理を行う。外部スクリプト依存ゼロで
//! tako をインストールするだけで使える。

pub mod agent;
/// 設定ファイル（projects / accounts / profiles）の読み書きとエージェント名の検証の断り（#2365）
pub mod config_error;
pub mod handoff_store;
pub mod ledger;
pub mod master_launch;
pub mod registry;
pub mod supervisor;
pub mod wait;

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use tako_core::load_issue::YamlReason;
use tako_core::platform::support::{Note, Platform};

pub use agent::WorkerAgent;
pub use config_error::{
    CallerLaunch, ConfigError, ConfigFile, ProfileFallback, Quarantine, UnreadableCause,
    UnreadableProfile,
};

/// agent CLI の実在検査と分類済みの失敗（#983）
pub mod agent_cli;

/// system prompt から外に出した手順書（#1154）
pub mod guide;

/// バイナリ埋め込みのデフォルト system prompt（master 用）
pub const DEFAULT_SYSTEM_PROMPT: &str = include_str!("default_system_prompt.md");

/// バイナリ埋め込みの solo system prompt
pub const SOLO_SYSTEM_PROMPT: &str = include_str!("solo_system_prompt.md");

/// 委任の判断材料を引く条件（Issue #1477）。
///
/// 移送前はここに `ledger::build_judgment_section()` の全文（組み込み既定 +
/// 利用者の `judgment-local.md` + 調査頻度の制御 = 実測 2.5 KB）と、Delegate
/// プロファイルの `delegate_guidance`（実測 1.8〜2.0 KB）が inline で載っていた。
/// **prompt に残すのは「いつ引くか」だけ**（#1154 の作法）
const DELEGATION_TRIGGER: &str = "\n\n### Delegation Judgment Criteria\n\n\
     Guide `delegation` carries this profile's delegation guidance and the model / effort\n\
     defaults per task type, distilled from real delivery outcomes. **Fetch it before the\n\
     first spawn of the session**, and again before you override `model` / `effort` — these\n\
     are calibrated from what actually shipped, so guessing them costs rework.\n";

/// solo のデフォルト effort。master の "max" より低くしてエコ運用を既定にする
pub const SOLO_DEFAULT_EFFORT: &str = "high";

/// バイナリ埋め込みのコンフリクト解消エージェント用プロンプト雛形（#496）
pub const CONFLICT_RESOLVER_PROMPT: &str = include_str!("conflict_resolver_prompt.md");

/// コンフリクト解消プロンプトのユーザーカスタムファイルのパス（#496）。
/// ここに置けば埋め込みの雛形より優先される（文面をベタ書きで固定しないための逃げ道）
pub fn conflict_resolver_prompt_path() -> Option<PathBuf> {
    config_dir().map(|d| d.join("conflict-resolver.md"))
}

/// コンフリクト解消プロンプトの雛形を解決する（#496）。
/// カスタムファイルがあればそれ、無ければ埋め込みの既定を返す
pub fn conflict_resolver_template() -> String {
    conflict_resolver_prompt_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| CONFLICT_RESOLVER_PROMPT.trim().to_string())
}

/// コンフリクト解消プロンプトの差し込み値（#496）
pub struct ConflictPromptVars<'a> {
    pub repo: &'a str,
    pub operation: &'a str,
    pub ours: &'a str,
    pub theirs: &'a str,
    pub files: &'a [String],
}

/// 雛形へ実際の値を差し込む（#496）。
/// 未知のプレースホルダはそのまま残す（カスタム雛形を壊さない）
pub fn render_conflict_prompt(template: &str, vars: &ConflictPromptVars) -> String {
    let files = if vars.files.is_empty() {
        "  （未解決ファイルなし。git status で確認すること）".to_string()
    } else {
        vars.files
            .iter()
            .map(|f| format!("  - `{f}`"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    template
        .replace("{{repo}}", vars.repo)
        .replace("{{operation}}", vars.operation)
        .replace("{{ours}}", vars.ours)
        .replace("{{theirs}}", vars.theirs)
        .replace("{{file_count}}", &vars.files.len().to_string())
        .replace("{{files}}", &files)
}

/// テスト専用: config_dir() の返り先を隔離ディレクトリへ差し替える。
/// テストが実運用の projects.yaml / profiles / config.yaml に書き込み、
/// 世代バックアップをテスト由来の内容で汚染するのを防ぐ（#169）。
///
/// **初期化は [`config_dir`] 側で必ず行う**（#916）。以前はこれを初期化する
/// ヘルパー（`with_test_project`）を通ったテストだけが隔離され、通らないテストは
/// 本番へ書いていた。しかも `OnceLock` なので**テストの実行順で結果が変わる**
/// （先に隔離するテストが走れば無害、そうでなければ本番が汚れる）。実測では
/// 本番の profiles/ に `_tako_822_set_.yaml`・solo-profiles/ に
/// `_tako_822_solo_.yaml` が残っていた
#[cfg(test)]
pub(crate) fn test_config_dir_override() -> &'static std::sync::OnceLock<PathBuf> {
    static OVERRIDE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    &OVERRIDE
}

/// 隔離先の `projects.yaml` / `profiles/` を触るテストの直列化ロック（#120 / #1453）。
///
/// `config_dir` は**プロセス共有**なので、複数のテストが同時に read-modify-write すると
/// バックアップの繰り下げが競合して落ちる（#1453 の作業中に実際に踏んだ）。
/// **dispatch 側のテストと同じ 1 つ**を使う（別々に持つとお互いを直列化できない）
#[cfg(test)]
pub(crate) static TEST_PROJECT_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// テストのプロセス共有の `accounts.yaml`（[`test_config_dir`] の中）へ書くのは
/// `tako_core::run_alone!` の子だけ（#3071）。子は自分の pid の隔離先を使うので親の読み手へ漏れない。
///
/// accounts.yaml はロックを取らずに読む口が多い（`tako mod` の skills の対象 =
/// `claude_mod_install::target_inputs`・worker の MCP の絞り込み・master の起動コマンド）。実物: #2413 の
/// 継ぎ目のテストが載せた一時アカウントを #2663 のテストの同期の腕だけが読み、2 つの腕の応答が食い違った。
/// ロックでは止まらない（`TEST_PROJECT_LOCK` と orchestrator のテストの別のロックが同じファイルを
/// 別々に守り、#761 の handoff のテストの後始末が `master_account_*` の accounts.yaml を消していた）
#[cfg(test)]
pub(crate) fn assert_shared_accounts_write_alone(path: &Path) {
    if accounts_yaml_path().as_deref() != Some(path) || tako_core::test_child::in_alone_child() {
        return;
    }
    panic!(
        "テストのプロセス共有の accounts.yaml（{}）へ書くのは `tako_core::run_alone!(<テスト名>)` を通した\
         子の中だけ。親で書くと、ロックを取らずに accounts.yaml を読む並走のテスト（tako mod の skills の\
         対象ほか）が一時のアカウントを読んで間欠的に落ちる（#3071）",
        path.display()
    );
}

/// テストのプロセス共有の `profiles/` / `solo-profiles/`（[`test_config_dir`] の中）でプロファイルを
/// 作る・変える・消すのは `tako_core::run_alone!` の子だけ（#3099。[`assert_shared_accounts_write_alone`]
/// の profiles 版）。子は自分の pid の隔離先を使うので親の読み手へ漏れない。
///
/// プロファイルの一覧と中身はロックを取らずに読む口が多い（`tako check-health` の profiles の項目 =
/// `diagnostics::profiles_item`・role からの既定の配布・master の起動コマンド）。実物: #1453 の adopt の
/// テストが `TEST_PROJECT_LOCK` の下で作って消した `_tako_1453_d1_` を、ロックを取らない diagnostics の
/// テストの片方の腕だけが読み、2 つの腕の答えが食い違った。`default.yaml` の種まき（[`ensure_defaults`]）は
/// この番を通さない（親の共有の置き場には [`test_config_dir`] が誰より先に同じ種をまくので、以後の種まきは
/// 何も書かない）。テストの生の `fs::write` / `remove_file` はこの番を通らないので、番犬
/// `crates/tako-control/tests/issue3099_shared_profiles_write_watchdog.rs` が静的に名指す
#[cfg(test)]
pub(crate) fn assert_shared_profiles_write_alone(path: &Path) {
    // 隔離先の初期化（種まき）の中からも呼ばれうるので `config_dir` を通さない（`OnceLock` の再入を避ける）。
    // まだ初期化されていなければ共有の置き場も無い
    let Some(shared_root) = test_config_dir_override().get() else {
        return;
    };
    let shared = ["profiles", "solo-profiles"].iter().any(|sub| {
        let dir = shared_root.join(sub);
        path == dir || path.parent() == Some(dir.as_path())
    });
    if !shared || tako_core::test_child::in_alone_child() {
        return;
    }
    panic!(
        "テストのプロセス共有のプロファイル（{}）を作る・変える・消すのは `tako_core::run_alone!(<テスト名>)` を\
         通した子の中だけ。親で書くと、ロックを取らずにプロファイルを読む並走のテスト（tako check-health の\
         profiles の項目ほか）が一時のプロファイルを読んで間欠的に落ちる（#3099）",
        path.display()
    );
}

/// テストの隔離先（プロセスごとに 1 つ）。[`config_dir`] が必ずここへ倒す
#[cfg(test)]
fn test_config_dir() -> PathBuf {
    test_config_dir_override()
        .get_or_init(|| {
            let dir =
                std::env::temp_dir().join(format!("tako-test-orchestrator-{}", std::process::id()));
            let _ = std::fs::create_dir_all(&dir);
            // 作る経路が消す経路を持つ（#1296 の 2 段構え。#1312 でここにも配線）
            tako_core::test_residue::arm_self_cleanup(&dir);
            tako_core::test_residue::sweep_stale_on_start();
            // 親（並走するテストが共有する置き場）は `ensure_defaults` と同じ種を最初にまいておく（#3099）。
            // 種まきは「無ければ置く」なので、最初の 1 回だけは読み手の答えを変える（`profiles` の項目が
            // 「まだ無い」→「1 個（default）」）。ロックを取らない読み手の 2 つの腕の間にどこかのテストの
            // 最初の `ensure_defaults` が入ると食い違うので、誰も読む前に済ませる。`run_alone!` の子は
            // 自分だけの置き場なので種をまかない（初回の起動を見るテストは子で空の置き場から始められる）
            if !tako_core::test_child::in_alone_child() {
                seed_defaults_at(&dir).expect("テストの隔離先へ既定の種をまける");
                seed_solo_defaults_at(&dir).expect("テストの隔離先へ solo の既定の種をまける");
            }
            dir
        })
        .clone()
}

/// オーケストレーター設定ディレクトリのパス。
/// `<data_dir>/orchestrator/`（TAKO_DATA_DIR / TAKO_ISOLATED を経由）。
/// `TAKO_ORCHESTRATOR_DIR` で直接差し替えられる（隔離用。#658: セルフテストは
/// data_dir を本番のまま使うため、これが無いと projects.yaml / ledger.yaml へ
/// 検証用のエントリが混ざる）
pub fn config_dir() -> Option<PathBuf> {
    // テストは**常に**隔離先へ倒す（本番の設定を触る経路をテストビルドから消す）
    #[cfg(test)]
    return Some(test_config_dir());
    #[cfg(not(test))]
    config_dir_live()
}

/// 本番のオーケストレーター設定ディレクトリ解決（[`config_dir`] の本体）
#[cfg(not(test))]
fn config_dir_live() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("TAKO_ORCHESTRATOR_DIR") {
        if !dir.is_empty() {
            return Some(PathBuf::from(dir));
        }
    }
    tako_core::paths::data_dir().map(|d| d.join("orchestrator"))
}

/// projects.yaml のパス
pub fn projects_yaml_path() -> Option<PathBuf> {
    config_dir().map(|d| d.join("projects.yaml"))
}

/// ユーザーカスタム system prompt のパス
pub fn custom_system_prompt_path() -> Option<PathBuf> {
    config_dir().map(|d| d.join("master-system.md"))
}

/// system prompt ファイルのパスを解決する。カスタムファイルがあればそれ、なければ None
pub fn resolve_system_prompt_path() -> Option<PathBuf> {
    let custom = custom_system_prompt_path()?;
    if custom.is_file() {
        Some(custom)
    } else {
        None
    }
}

/// handoff ファイルのパス（`<config_dir>/handoff/<profile>.md`）
pub fn handoff_path(profile: &str) -> Option<PathBuf> {
    config_dir().map(|d| d.join("handoff").join(format!("{profile}.md")))
}

/// handoff ファイルの内容を読む。不在なら None
pub fn read_handoff(profile: &str) -> Option<String> {
    let path = handoff_path(profile)?;
    std::fs::read_to_string(&path)
        .ok()
        .filter(|s| !s.trim().is_empty())
}

/// 解決済みの ctx 閾値（Issue #749）。`source` は値の出どころ、
/// `raw` は丸める前の生値（範囲外の手書き設定を診断で見せるため）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedCtxThreshold {
    pub value: u32,
    pub source: CtxThresholdSource,
    pub raw: u32,
}

impl ResolvedCtxThreshold {
    /// 生値が値域外で丸められたか
    pub fn clamped(&self) -> bool {
        self.raw != self.value
    }
}

/// ctx 閾値の出どころ
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CtxThresholdSource {
    /// profiles/<name>.yaml の ctx_threshold
    Profile,
    /// config.yaml の ctx_threshold
    Config,
    /// どちらにも無い（既定値）
    Default,
}

impl CtxThresholdSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Profile => "profile",
            Self::Config => "config",
            Self::Default => "default",
        }
    }
}

/// ctx 閾値を解決する（Issue #749）。
/// 優先順位は プロファイル → config.yaml → 既定 60。いずれも 50〜60 へ丸める
/// （手書きで範囲外の値が入っていても発動判定が壊れないようにする）。
/// `config_value` は config.yaml の生値（呼び出し側が I/O を担う = 純粋関数に保つ）
pub fn resolve_ctx_threshold(profile: &Profile, config_value: Option<u32>) -> ResolvedCtxThreshold {
    let (raw, source) = match (profile.ctx_threshold, config_value) {
        (Some(v), _) => (v, CtxThresholdSource::Profile),
        (None, Some(v)) => (v, CtxThresholdSource::Config),
        (None, None) => (
            tako_core::handoff::CTX_THRESHOLD_DEFAULT,
            CtxThresholdSource::Default,
        ),
    };
    ResolvedCtxThreshold {
        value: tako_core::handoff::clamp_ctx_threshold(raw),
        source,
        raw,
    }
}

/// プロファイル名から「閾値」と「自動通知の有効／無効」をまとめて解決する（#749）。
/// 読めない環境（$HOME 無し・破損 YAML）でも既定値へフォールバックし、判定を止めない。
///
/// **ここでは警告を出さない**（#2233 の判断）: 呼び手は GUI の自動ハンドオフの周期判定で、
/// 出し先が無く（返すのは閾値と bool だけ）、周期ごとに出すと persist.log を埋める。
/// 読めないことは、同じ閾値・自動通知を返す `orchestrator self` の `warnings`
/// （[`load_for_display`]）と、起動時（master / 引き継ぎの後任）の警告が知らせる
pub fn handoff_policy_for(profile_name: &str) -> (ResolvedCtxThreshold, bool) {
    let profile = Profile::load(profile_name).unwrap_or_default();
    (
        profile.resolved_ctx_threshold(),
        auto_handoff_enabled(&profile),
    )
}

/// 自動ハンドオフ通知が有効か（Issue #749。省略時 true）
pub fn auto_handoff_enabled(profile: &Profile) -> bool {
    profile.auto_handoff.unwrap_or(true)
}

/// worker ペインに適用する利用上限後の自動復帰（FR-2.27 / #813）の既定値（Issue #822）。
///
/// 解決順は **spawn 引数 → プロファイル → false**（既定 OFF。#813 の
/// 「ペイン単位のオプトイン」を崩さない）。spawn 引数は `Some(false)` で
/// プロファイル ON を明示的に打ち消せる（`or` ではなく `Option` の有無で判定する）。
pub fn resolve_worker_limit_resume(profile: &Profile, spawn_override: Option<bool>) -> bool {
    resolve_worker_limit_resume_in(profile, spawn_override, false)
}

/// [`resolve_worker_limit_resume`] の最後の段を**全体の既定**（Issue #1945。ステータスバーの
/// 一括ボタン / `tako limit-resume on --all` が書く settings.json の `limit_resume_all`）にした版。
///
/// 解決順は **spawn 引数 → プロファイル → 全体の既定**。プロファイルの明示 OFF は全体の
/// ON より強い（そのプロファイルだけ切りたい、を一括で潰さない）
pub fn resolve_worker_limit_resume_in(
    profile: &Profile,
    spawn_override: Option<bool>,
    all_default: bool,
) -> bool {
    spawn_override
        .or(profile.limit_resume)
        .unwrap_or(all_default)
}

/// master / solo **本人**のペインに適用する利用上限後の自動復帰（FR-2.27 / #813）の
/// 既定値（Issue #1140）。
///
/// #822 はこの設定を「そのプロファイルから spawn した worker」にだけ配っていたので、
/// **master 自身が上限で止まると人が気づくまで止まったまま**だった（実運用の 8 代目
/// master で実測。master が自分のペインへ `tako limit-resume on --pane <自分>` を手で
/// 打ち、後任へ引き継ぎで申し送るしか手が無かった）。
///
/// 解決順は **プロファイル → false**（master / solo には spawn 引数に相当する入口が
/// 無いので 2 段。既定 OFF は #813 のペイン単位オプトインを崩さないため）。
///
/// `TAKO_1140_LEGACY=1` で #1140 前（worker にだけ配る）へ戻る
pub fn resolve_master_limit_resume(profile: &Profile) -> bool {
    if master_limit_resume_legacy() {
        return false;
    }
    profile.limit_resume.unwrap_or(false)
}

/// A/B 用（#1140 前の挙動 = master / solo 本人には配らない）
fn master_limit_resume_legacy() -> bool {
    std::env::var_os("TAKO_1140_LEGACY").is_some()
}

/// ペインの role から「master / solo **本人**へ配る自動復帰の既定」を解く（Issue #1140）。
///
/// role を貼る経路（`tako master` / `tako solo` の `Request::Title`・引き継ぎの後任・
/// 会話を引き継いだ再起動）が**すべてここを通る**ので、master 起動の入口が増えても
/// 配り忘れが起きない。worker の role・role なし・読めないプロファイルはすべて false
/// （黙って既定へ落ちる = 設定が壊れていても起動そのものは止めない）。
///
/// 解釈は `ProfileHint::from_role`（daemon / dispatch が共有する 1 実装）を通す
pub fn master_pane_limit_resume(role: &str) -> bool {
    master_pane_limit_resume_setting(role).unwrap_or(false)
}

/// [`master_pane_limit_resume`] の「プロファイルが明示しているか」まで返す版（Issue #1945）。
///
/// `None` = プロファイルが何も言っていない（master / solo でない role・未設定・
/// `TAKO_1140_LEGACY=1`）。このときだけ全体の既定が効く。`Some(false)` はプロファイルの
/// 明示 OFF で、全体の ON より強い（worker の解決順 = [`resolve_worker_limit_resume_in`] と揃える）
pub fn master_pane_limit_resume_setting(role: &str) -> Option<bool> {
    master_pane_limit_resume_decision(role).0
}

/// [`master_pane_limit_resume_setting`] に、プロファイルを読めなかった理由を添えた版（#2256）。
///
/// 読めないプロファイルでも判定は止めない（既定へ落ちる）が、**既定で決めたことを黙らない**。
/// 呼び手は role を貼る瞬間（master / solo の起動・引き継ぎの後任・会話の再起動・採用）に
/// 1 回だけ呼ぶ = 周期ではないので、理由は persist.log へ 1 行出す（`Request::Title` などの
/// 応答には出し先が無い）。読むだけで退避しない（退避は起動の経路と `tako migrate` が持つ）。
/// `TAKO_2256_LEGACY=1` で修正前（黙って既定）へ戻す
pub fn master_pane_limit_resume_decision(role: &str) -> (Option<bool>, Option<String>) {
    let (kind, name) = match crate::claude_remote_link::ProfileHint::from_role(role) {
        crate::claude_remote_link::ProfileHint::Master(name) => {
            (ProfileKind::Master, name.unwrap_or("default"))
        }
        crate::claude_remote_link::ProfileHint::Solo(name) => {
            (ProfileKind::Solo, name.unwrap_or("default"))
        }
        crate::claude_remote_link::ProfileHint::Unknown => return (None, None),
    };
    let (profile, why) = read_for_judgment(kind, name);
    if master_limit_resume_legacy() {
        return (None, None);
    }
    // 出し先は persist.log だけ（日本語の診断ログ）なので日本語で組む
    let note = why.map(|w| {
        format!(
            "{}。このペインの利用上限後の自動復帰（limit_resume）はプロファイルではなく\
             全体の既定で決めた。直すと次に role を貼るとき（起動・引き継ぎ・再起動）から効く",
            w.text_in(tako_core::i18n::Lang::Ja)
        )
    });
    (profile.limit_resume, note)
}

/// `~` を `$HOME` に展開する
pub fn expand_tilde(path: &str) -> String {
    if let Some(rest) = path.strip_prefix("~/") {
        if let Some(home) = home_dir() {
            return home.join(rest).display().to_string();
        }
    }
    path.to_string()
}

/// [`expand_tilde`] が展開する形（`~/` 始まり）か（#3084）。相対パスの欄でも、この形は基準のペインで解かずに
/// そのまま運ぶ（projects.yaml・設定共有は `~/` の形のまま保存し、読む側が展開する = デバイス間で共有する形）
pub fn is_tilde_path(path: &str) -> bool {
    path.starts_with("~/")
}

pub(crate) fn home_dir() -> Option<PathBuf> {
    tako_core::paths::home_dir().filter(|p| p.is_absolute())
}

/// 外部エージェント（claude / codex / agy）の**設定ファイルを置くホーム**。
///
/// **検証プロセスでは必ず隔離先へ倒す**（#944 / #1030 / #1253）。事前信頼
/// （`ensure_trusted`）は spawn のたびに `~/.claude.json` /
/// `~/.codex/config.toml` / `~/.gemini/antigravity-cli/settings.json` を
/// 書き換えるので、検証がユーザーの**生きた設定ファイル**へテスト用 cwd の
/// 信頼エントリを積み続けていた（実測: `~/.claude.json` に 2,500 件）。
///
/// 判定が `cfg(test)` ではなく実行時（[`tako_core::paths::is_verification_process`]）
/// なのが #1253 の要点。GUI セルフテストは `cargo test` ではなく**製品バイナリ**が
/// `TAKO_SELF_TEST=1` で立つので、`cfg(test)` の手はそこに届かない
/// （残骸 3,050 件のうち約 70% がこの経路だった）。
///
/// [`home_dir`] 自体は倒さない: 表示・比較（`is_claude_default_config_dir` 等）は
/// 本物のホームで判定する必要があり、まとめて倒すと**別のテストが壊れる**
///
/// **読む口 = 置き場を作らない**（#2685）。検証プロセスの置き場が無ければ「まだ何も書いていない
/// = 空」として読めばよい（`tako usage` の CLI が読むだけで空の pid の dir を残していた）。
/// 書き手は書く瞬間に親 dir を自分で作る（事前信頼の `create_dir_all(parent)` /
/// `write_claude_json`・mod の install）。先に在ることに頼る書き手は
/// `tako_core::paths::ensure_verification_agent_home` を通す
pub(crate) fn agent_config_home() -> Option<PathBuf> {
    if tako_core::paths::is_verification_process() {
        return Some(tako_core::paths::verification_agent_home());
    }
    home_dir()
}

// --- accounts.yaml (#504) ---

/// accounts.yaml のパス
pub fn accounts_yaml_path() -> Option<PathBuf> {
    config_dir().map(|d| d.join("accounts.yaml"))
}

/// 名前つきアカウントレジストリ（Issue #504）。
/// アカウント名 → config_dir + 既定モデル/effort で、worker 単位のアカウント切替を可能にする
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountsConfig {
    #[serde(default)]
    pub accounts: std::collections::BTreeMap<String, AccountEntry>,
}

/// アカウントエントリ
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AccountEntry {
    /// `CLAUDE_CONFIG_DIR` に設定する値。`inherit: true` のときは省略する
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_dir: Option<String>,
    /// true = `CLAUDE_CONFIG_DIR` を**設定しない**（既定の資格情報をそのまま使う。Issue #512）
    #[serde(default, skip_serializing_if = "is_false")]
    pub inherit: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_effort: Option<String>,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// アカウントが指す claude の設定ディレクトリ（Issue #512）。
///
/// claude は `CLAUDE_CONFIG_DIR` が**設定されている**だけで Keychain のエントリ名に
/// ハッシュサフィックスを付ける。値が既定パスと同一でも別エントリになるため、
/// 「既定の資格情報を使う」は既定パスの明示ではなく**未設定**でしか表現できない
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccountConfigDir {
    /// `CLAUDE_CONFIG_DIR` にこのパスを設定する（expand_tilde 済み）
    Path(String),
    /// `CLAUDE_CONFIG_DIR` を設定しない（設定済みなら明示 unset する）
    Inherit,
}

impl AccountConfigDir {
    /// 設定するパス。inherit（未設定）なら None
    pub fn path(&self) -> Option<&str> {
        match self {
            Self::Path(p) => Some(p),
            Self::Inherit => None,
        }
    }

    pub fn is_inherit(&self) -> bool {
        matches!(self, Self::Inherit)
    }
}

/// claude の既定 config ディレクトリ（`~/.claude`）。
/// ここを明示指定すると Keychain エントリが分かれる（Issue #512）
pub fn claude_default_config_dir() -> Option<PathBuf> {
    home_dir().map(|h| h.join(".claude"))
}

/// 指定パスが claude の既定 config ディレクトリと同じ場所を指すか（Issue #512 の警告用）
pub fn is_claude_default_config_dir(path: &str) -> bool {
    let expanded = expand_tilde(path);
    let Some(default) = claude_default_config_dir() else {
        return false;
    };
    // 末尾スラッシュ等の表記ゆれを吸収する（存在しないパスでも比較できるよう
    // canonicalize には頼らない）
    let normalize = |p: &Path| -> PathBuf { p.components().collect::<PathBuf>() };
    normalize(Path::new(&expanded)) == normalize(&default)
}

/// claude の config ディレクトリを指す環境変数名（正本は `tako_core::claude_config`。#2906）
pub const CLAUDE_CONFIG_DIR_ENV: &str = tako_core::claude_config::CONFIG_DIR_ENV;

/// 起動コマンドへ注入する環境変数の計画（Issue #512）。
///
/// 「値を設定する」だけでなく「**設定されていない状態にする**」を表現できる。
/// ログインシェルの direnv 等が変数を設定してくる環境では、
/// 未設定に戻すには明示 unset が要る
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EnvPlan {
    /// `export K=V;` として注入する変数
    pub exports: Vec<(String, String)>,
    /// `unset K;` として明示的に解除する変数
    pub unsets: Vec<String>,
}

/// `WorkerLaunch::default()` 用の空計画
pub static EMPTY_ENV_PLAN: EnvPlan = EnvPlan {
    exports: Vec::new(),
    unsets: Vec::new(),
};

impl EnvPlan {
    pub fn is_empty(&self) -> bool {
        self.exports.is_empty() && self.unsets.is_empty()
    }

    /// export するキー名の一覧（CLI / MCP 応答用。値はマスクのため出さない）
    pub fn export_keys(&self) -> Vec<&str> {
        self.exports.iter().map(|(k, _)| k.as_str()).collect()
    }

    /// export される値を引く（応答の config_dir 表示等）
    pub fn export_value(&self, key: &str) -> Option<&str> {
        self.exports
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    /// この計画で起動する claude が使う config ディレクトリ（Issue #558）。
    /// 事前信頼・bypass 事前承認の書き込み先を決めるのに使う
    /// （claude は config dir 配下の `.claude.json` を読むため、
    /// アカウントごとに書き先が変わる）。
    ///
    /// - `CLAUDE_CONFIG_DIR` を export する計画 → そのパス
    /// - 明示 unset する計画（inherit。#512）→ claude の既定 `~/.claude`
    /// - どちらも無い → None（呼び出し側の環境変数 → 既定 の順に委ねる）
    pub fn claude_config_dir(&self) -> Option<String> {
        if let Some(v) = self.export_value(CLAUDE_CONFIG_DIR_ENV) {
            return Some(v.to_string());
        }
        if self.unsets.iter().any(|k| k == CLAUDE_CONFIG_DIR_ENV) {
            return claude_default_config_dir().map(|p| p.display().to_string());
        }
        None
    }
}

/// 解決済みアカウント情報（expand_tilde 適用後）
#[derive(Debug, Clone)]
pub struct ResolvedAccount {
    pub name: String,
    pub config_dir: AccountConfigDir,
    pub description: Option<String>,
    pub default_model: Option<String>,
    pub default_effort: Option<String>,
}

impl AccountsConfig {
    pub fn load() -> Result<Self, String> {
        Self::load_typed().map_err(ConfigError::into_ja)
    }

    /// [`Self::load`] の型の口（断りを表示言語で返す dispatch が使う。#2365）
    pub fn load_typed() -> Result<Self, ConfigError> {
        let path = accounts_yaml_path().ok_or(ConfigError::HomeUnresolved)?;
        Self::load_from_typed(&path)
    }

    pub fn load_from(path: &Path) -> Result<Self, String> {
        Self::load_from_typed(path).map_err(ConfigError::into_ja)
    }

    /// [`Self::load_from`] の型の口
    pub fn load_from_typed(path: &Path) -> Result<Self, ConfigError> {
        if !path.is_file() {
            return Ok(AccountsConfig {
                accounts: std::collections::BTreeMap::new(),
            });
        }
        let content = std::fs::read_to_string(path).map_err(|e| ConfigError::Read {
            file: ConfigFile::Accounts,
            error: e.to_string(),
        })?;
        serde_yaml::from_str(&content).map_err(|e| ConfigError::Parse {
            file: ConfigFile::Accounts,
            reason: tako_core::load_issue::YamlReason::of(&e, &content),
        })
    }

    pub fn save(&self) -> Result<(), String> {
        let path = accounts_yaml_path().ok_or_else(|| ConfigError::HomeUnresolved.into_ja())?;
        self.save_to(&path)
    }

    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        self.save_to_typed(path).map_err(ConfigError::into_ja)
    }

    /// [`Self::save_to`] の型の口
    pub fn save_to_typed(&self, path: &Path) -> Result<(), ConfigError> {
        #[cfg(test)]
        assert_shared_accounts_write_alone(path);
        let content =
            serde_yaml::to_string(self).map_err(|e| ConfigError::Serialize(e.to_string()))?;
        Ok(crate::config_io::atomic_write_with_backup_typed(
            path, &content,
        )?)
    }

    /// ロック付き read-modify-write。閉包の値によらず書き戻す = **断る閉包は渡さない**
    /// （断るなら [`Self::try_mutate_typed`]。#2569）
    pub fn mutate<R>(f: impl FnOnce(&mut Self) -> R) -> Result<R, String> {
        Self::mutate_typed(f).map_err(ConfigError::into_ja)
    }

    /// [`Self::mutate`] の型の口
    pub fn mutate_typed<R>(f: impl FnOnce(&mut Self) -> R) -> Result<R, ConfigError> {
        let path = accounts_yaml_path().ok_or(ConfigError::HomeUnresolved)?;
        Self::mutate_at_typed(&path, f)
    }

    pub fn mutate_at<R>(path: &Path, f: impl FnOnce(&mut Self) -> R) -> Result<R, String> {
        Self::mutate_at_typed(path, f).map_err(ConfigError::into_ja)
    }

    /// [`Self::mutate_at`] の型の口
    pub fn mutate_at_typed<R>(
        path: &Path,
        f: impl FnOnce(&mut Self) -> R,
    ) -> Result<R, ConfigError> {
        Self::try_mutate_at_typed(path, |c| Ok::<R, std::convert::Infallible>(f(c)))
            .map(|r| r.unwrap_or_else(|never| match never {}))
    }

    /// 断れるロック付き read-modify-write（#2569）。閉包が `Err` を返したら**書き戻さない**
    /// （accounts.yaml が無ければ作らない・手で書いた形も世代バックアップも変えない）。
    /// 外側の `Err` は読み書きの断り、内側は閉包の値
    pub fn try_mutate_typed<R, E>(
        f: impl FnOnce(&mut Self) -> Result<R, E>,
    ) -> Result<Result<R, E>, ConfigError> {
        let path = accounts_yaml_path().ok_or(ConfigError::HomeUnresolved)?;
        Self::try_mutate_at_typed(&path, f)
    }

    /// [`Self::try_mutate_typed`] のパス指定版（accounts.yaml の読み書きの本体はここ 1 つ）
    pub fn try_mutate_at_typed<R, E>(
        path: &Path,
        f: impl FnOnce(&mut Self) -> Result<R, E>,
    ) -> Result<Result<R, E>, ConfigError> {
        let _lock = crate::config_io::lock_exclusive_typed(path)?;
        let mut config = Self::load_from_typed(path)?;
        let result = f(&mut config);
        if result.is_ok() {
            config.save_to_typed(path)?;
        }
        Ok(result)
    }

    /// アカウント名を解決する。未登録・エントリ不正なら Err
    pub fn resolve(&self, name: &str) -> Result<ResolvedAccount, String> {
        self.resolve_typed(name).map_err(ConfigError::into_ja)
    }

    /// [`Self::resolve`] の型の口
    pub fn resolve_typed(&self, name: &str) -> Result<ResolvedAccount, ConfigError> {
        let entry = self
            .accounts
            .get(name)
            .ok_or_else(|| ConfigError::AccountNotFound(name.to_string()))?;
        resolve_entry(name, entry)
    }

    /// 全アカウントを解決する。壊れたエントリは Err を保持したまま返す
    /// （list 表示で握り潰さず、直し方を出す）
    pub fn list_resolved(&self) -> Vec<(String, Result<ResolvedAccount, String>)> {
        self.list_resolved_typed()
            .into_iter()
            .map(|(name, resolved)| (name, resolved.map_err(ConfigError::into_ja)))
            .collect()
    }

    /// [`Self::list_resolved`] の型の口
    pub fn list_resolved_typed(&self) -> Vec<(String, Result<ResolvedAccount, ConfigError>)> {
        self.accounts
            .iter()
            .map(|(name, entry)| (name.clone(), resolve_entry(name, entry)))
            .collect()
    }
}

/// config ディレクトリからアカウント名を逆引きする（#757）。
///
/// ログイン失効を検知したとき「**どのアカウントを再ログインすればいいか**」を
/// master へ渡すために使う。複数アカウント運用では config_dir だけでは
/// ユーザーがどれを指されているか分からない（`~/.claude-<用途>` のようなパスは
/// 人が付けた名前とは別物）。
///
/// `config_dir = None` は「`CLAUDE_CONFIG_DIR` 未設定 = 既定の資格情報」の意味で、
/// `inherit: true` のアカウントに当たる（Issue #512 のとおり、既定パスの明示指定とは別物）。
/// 壊れたエントリは黙って飛ばす（逆引きは診断の付随情報なので、ここで失敗させない）
pub fn account_name_for_config_dir(
    cfg: &AccountsConfig,
    config_dir: Option<&str>,
) -> Option<String> {
    let want = config_dir.map(|d| {
        Path::new(&expand_tilde(d))
            .components()
            .collect::<PathBuf>()
    });
    cfg.list_resolved()
        .into_iter()
        .filter_map(|(name, resolved)| resolved.ok().map(|r| (name, r)))
        .find(|(_, r)| match (&want, r.config_dir.path()) {
            (Some(want), Some(got)) => Path::new(got).components().collect::<PathBuf>() == *want,
            (None, None) => true,
            _ => false,
        })
        .map(|(name, _)| name)
}

/// ログイン失効（#757）で「**どのアカウントを再ログインすべきか**」を解決する。
///
/// worker の会話（session_id）が保存されている config ディレクトリは、その worker が
/// 使っているアカウントの実体（`CLAUDE_CONFIG_DIR`）そのものなので、transcript の
/// 所在から引く（`registry::resume_command` が resume の env を組むのと同じ根拠 = #652）。
///
/// 解決できないとき（session_id 未取得・claude 以外の系統・transcript が消えている）は
/// `None` を返す。**推測は返さない** —— 間違ったアカウントを名指しすると、ユーザーは
/// 正しい方を再ログインしないまま「直らない」と思うことになる
pub fn login_expired_account(session_id: Option<&str>) -> Option<serde_json::Value> {
    let location = crate::transcript::locate_transcript(session_id?)?;
    let config_dir = location.config_dir.display().to_string();
    // 既定（`~/.claude`）は `CLAUDE_CONFIG_DIR` 未設定で使うものなので、
    // 逆引きのキーは None（= `inherit: true` のアカウント）になる
    let key = (!location.is_default).then_some(config_dir.as_str());
    let account = AccountsConfig::load()
        .ok()
        .and_then(|cfg| account_name_for_config_dir(&cfg, key));
    Some(serde_json::json!({
        "config_dir": config_dir,
        "is_default": location.is_default,
        "account": account,
    }))
}

/// アカウントエントリ 1 件を解決する（Issue #512 で config_dir / inherit の排他を検証）
fn resolve_entry(name: &str, entry: &AccountEntry) -> Result<ResolvedAccount, ConfigError> {
    let config_dir = match (entry.inherit, entry.config_dir.as_deref()) {
        (false, Some(dir)) => AccountConfigDir::Path(expand_tilde(dir)),
        (true, None) => AccountConfigDir::Inherit,
        (true, Some(_)) => return Err(ConfigError::AccountInheritWithDir(name.to_string())),
        (false, None) => return Err(ConfigError::AccountNoConfigDir(name.to_string())),
    };
    Ok(ResolvedAccount {
        name: name.to_string(),
        config_dir,
        description: entry.description.clone(),
        default_model: entry.default_model.clone(),
        default_effort: entry.default_effort.clone(),
    })
}

// --- projects.yaml ---

/// projects.yaml の今の世代（#916 の移行の番地。v1 = 版数の無い #2412 前の形）。
/// v2 で各プロジェクトに `mcp_servers` を足し、移行が直近の実績を写した（#2412）
pub const PROJECTS_VERSION: u32 = 2;

fn projects_version_v1() -> u32 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectsConfig {
    /// 世代。**書いていない旧ファイルは 1**（移行がまだ = 実績を写していない）。
    /// ファイルが無い状態から作るときは今の世代で書く（写す実績が無い）
    #[serde(default = "projects_version_v1")]
    pub version: u32,
    #[serde(default)]
    pub projects: std::collections::BTreeMap<String, ProjectEntry>,
}

impl Default for ProjectsConfig {
    fn default() -> Self {
        Self {
            version: PROJECTS_VERSION,
            projects: std::collections::BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProjectEntry {
    pub cwd: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// このプロジェクトの claude worker へ持ち込む **user scope の MCP サーバー名**（#2412）。
    /// 空 = tako の MCP だけ（既定）。`*` = user scope を全部持ち込む。
    /// `.mcp.json` / local scope のものはここに書かなくても立つ
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mcp_servers: Vec<String>,
}

/// projects.yaml を解決済みの絶対パスで返すエントリ
#[derive(Debug, Clone, Serialize)]
pub struct ResolvedProject {
    pub key: String,
    pub cwd: String,
    pub description: Option<String>,
}

impl ProjectsConfig {
    pub fn load() -> Result<Self, String> {
        Self::load_typed().map_err(ConfigError::into_ja)
    }

    /// [`Self::load`] の型の口（断りを表示言語で返す dispatch が使う。#2365）
    pub fn load_typed() -> Result<Self, ConfigError> {
        let path = projects_yaml_path().ok_or(ConfigError::HomeUnresolved)?;
        Self::load_from_typed(&path)
    }

    /// パス指定版 load（テスト用に公開）。
    /// ファイル不在は「初期状態」として空を返す。読み取り / パースの失敗は
    /// **0 件に丸めず Err を返す**（#169: 失敗を空として扱うと後続の save が全件を消す）
    pub fn load_from(path: &Path) -> Result<Self, String> {
        Self::load_from_typed(path).map_err(ConfigError::into_ja)
    }

    /// [`Self::load_from`] の型の口
    pub fn load_from_typed(path: &Path) -> Result<Self, ConfigError> {
        if !path.is_file() {
            return Ok(ProjectsConfig::default());
        }
        let content = std::fs::read_to_string(path).map_err(|e| ConfigError::Read {
            file: ConfigFile::Projects,
            error: e.to_string(),
        })?;
        serde_yaml::from_str(&content).map_err(|e| ConfigError::Parse {
            file: ConfigFile::Projects,
            reason: tako_core::load_issue::YamlReason::of(&e, &content),
        })
    }

    /// 保存（アトミック書き込み + 世代バックアップ。#169）。
    /// 注意: `load()` → 変更 → `save()` の素朴な組み合わせは、間に割り込んだ
    /// 他プロセスの変更を巻き戻す。add / remove は必ず [`Self::mutate`] を使うこと
    pub fn save(&self) -> Result<(), String> {
        let path = projects_yaml_path().ok_or_else(|| ConfigError::HomeUnresolved.into_ja())?;
        self.save_to(&path)
    }

    /// パス指定版 save（テスト用に公開）
    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        self.save_to_typed(path).map_err(ConfigError::into_ja)
    }

    /// [`Self::save_to`] の型の口
    pub fn save_to_typed(&self, path: &Path) -> Result<(), ConfigError> {
        let content =
            serde_yaml::to_string(self).map_err(|e| ConfigError::Serialize(e.to_string()))?;
        Ok(crate::config_io::atomic_write_with_backup_typed(
            path, &content,
        )?)
    }

    /// ロック付き read-modify-write（#169 の再発防止本体）。
    /// `projects.yaml.lock` の排他ロック下で load → f → save を行い、
    /// 複数プロセス（GUI の MCP dispatch / CLI / 複数 master）の並行 add / remove でも
    /// 更新が失われない。既存ファイルのパースに失敗した場合は **f を呼ばず、
    /// 一切書き込まずに** Err を返す。閉包の値によらず書き戻す = **断る閉包は渡さない**
    /// （断るなら [`Self::try_mutate_typed`]。#2569）
    pub fn mutate<R>(f: impl FnOnce(&mut Self) -> R) -> Result<R, String> {
        Self::mutate_typed(f).map_err(ConfigError::into_ja)
    }

    /// [`Self::mutate`] の型の口
    pub fn mutate_typed<R>(f: impl FnOnce(&mut Self) -> R) -> Result<R, ConfigError> {
        let path = projects_yaml_path().ok_or(ConfigError::HomeUnresolved)?;
        Self::mutate_at_typed(&path, f)
    }

    /// パス指定版 mutate（テスト用に公開）
    pub fn mutate_at<R>(path: &Path, f: impl FnOnce(&mut Self) -> R) -> Result<R, String> {
        Self::mutate_at_typed(path, f).map_err(ConfigError::into_ja)
    }

    /// [`Self::mutate_at`] の型の口
    pub fn mutate_at_typed<R>(
        path: &Path,
        f: impl FnOnce(&mut Self) -> R,
    ) -> Result<R, ConfigError> {
        Self::try_mutate_at_typed(path, |c| Ok::<R, std::convert::Infallible>(f(c)))
            .map(|r| r.unwrap_or_else(|never| match never {}))
    }

    /// 断れるロック付き read-modify-write（#2569）。閉包が `Err` を返したら**書き戻さない**
    /// （projects.yaml が無ければ作らない・手で書いた形も世代バックアップも変えない）。
    /// 外側の `Err` は読み書きの断り、内側は閉包の値
    pub fn try_mutate_typed<R, E>(
        f: impl FnOnce(&mut Self) -> Result<R, E>,
    ) -> Result<Result<R, E>, ConfigError> {
        let path = projects_yaml_path().ok_or(ConfigError::HomeUnresolved)?;
        Self::try_mutate_at_typed(&path, f)
    }

    /// [`Self::try_mutate_typed`] のパス指定版（projects.yaml の読み書きの本体はここ 1 つ）
    pub fn try_mutate_at_typed<R, E>(
        path: &Path,
        f: impl FnOnce(&mut Self) -> Result<R, E>,
    ) -> Result<Result<R, E>, ConfigError> {
        let _lock = crate::config_io::lock_exclusive_typed(path)?;
        let mut config = Self::load_from_typed(path)?;
        let result = f(&mut config);
        if result.is_ok() {
            config.save_to_typed(path)?;
        }
        Ok(result)
    }

    pub fn list_resolved(&self) -> Vec<ResolvedProject> {
        self.projects
            .iter()
            .map(|(key, entry)| ResolvedProject {
                key: key.clone(),
                cwd: expand_tilde(&entry.cwd),
                description: entry.description.clone(),
            })
            .collect()
    }

    pub fn resolve_cwd(&self, project: &str) -> Result<String, String> {
        self.resolve_cwd_typed(project)
            .map_err(ConfigError::into_ja)
    }

    /// [`Self::resolve_cwd`] の型の口
    pub fn resolve_cwd_typed(&self, project: &str) -> Result<String, ConfigError> {
        let entry = self
            .projects
            .get(project)
            .ok_or_else(|| ConfigError::ProjectNotFound(project.to_string()))?;
        let cwd = expand_tilde(&entry.cwd);
        if !Path::new(&cwd).is_dir() {
            return Err(ConfigError::ProjectCwdMissing(cwd));
        }
        Ok(cwd)
    }

    pub fn add(&mut self, key: String, cwd: String, description: Option<String>) {
        // 既にあるキーへの add は cwd / description の上書き。mcp_servers（#2412）は残す
        let mcp_servers = self
            .projects
            .get(&key)
            .map(|e| e.mcp_servers.clone())
            .unwrap_or_default();
        self.projects.insert(
            key,
            ProjectEntry {
                cwd,
                description,
                mcp_servers,
            },
        );
    }

    pub fn remove(&mut self, key: &str) -> bool {
        self.projects.remove(key).is_some()
    }
}

// --- プロファイル ---

/// プロファイルの保存ディレクトリ
/// `~/Library/Application Support/tako/orchestrator/profiles/`
pub fn profiles_dir() -> Option<PathBuf> {
    config_dir().map(|d| d.join("profiles"))
}

/// 子 worker のモデル決定ポリシー
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WorkerModelPolicy {
    /// master 自身の model/effort を子にも使う
    #[default]
    Inherit,
    /// worker_model / worker_effort で指定した値に全子統一
    Fixed,
    /// master がタスク内容を見て子ごとに model/effort を判断
    Delegate,
}

/// system prompt のブロック単位制御
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PromptBlocks {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disable: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prepend: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub append: Option<String>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub override_blocks: std::collections::BTreeMap<String, String>,
}

/// 0.2.3 以前が default.yaml に書き込んでいた旧既定モデル。
/// Pro プランでは 1M コンテキスト版が使えず master が起動不能になるため、
/// この値のままのファイルは起動時に自動マイグレーションする（Issue #27）
pub const LEGACY_DEFAULT_MODEL: &str = "claude-opus-4-6[1m]";

/// model 未指定時の表示ラベル（起動コマンドには --model 自体を付けない）
pub const CLAUDE_DEFAULT_LABEL: &str = "(claude CLI default)";

/// エージェント別の worker 設定（`worker_agents.<agent>` の値。Issue #120）。
/// model / effort はそのエージェント CLI のネイティブ表記
/// （codex: `gpt-5.6-terra` 等、agy: `Gemini 3.5 Flash (High)` 等の表示名）
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AgentWorkerConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// claude / agy: `--effort` / codex: `-c model_reasoning_effort=`（#1002）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// 許可プロンプトのスキップ。codex / agy は `WorkerAgent::default_skip_permissions()`
    /// が true のためプロファイル未設定でも承認なしで起動する。明示的に false を設定すると
    /// 承認ありに戻る。claude は既定 false（Claude Code 側の設定に委ねる）
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub skip_permissions: bool,
    /// 追加 CLI 引数（上級者向け。例: codex の `--search`）
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
}

/// プロファイル起動コマンドの案内表記。default は引数なしの最簡形で示す
/// （「最も簡単なコマンドを提案する」原則。Issue #322、`.agent/conventions.md`）
pub fn launch_command(base: &str, profile_name: &str) -> String {
    if profile_name == "default" {
        base.to_string()
    } else {
        format!("{base} -{profile_name}")
    }
}

/// アカウント（#504）が持つモデル / effort の既定。
///
/// **claude の語彙で書かれている**（`AccountEntry` は `CLAUDE_CONFIG_DIR` を指す
/// claude アカウントの定義なので、`default_model` は `claude-opus-5` のような値になる）。
/// これを worker へ継承してよいかは能力マトリクスの 1 マスが決める（#1013 / #982）
#[derive(Debug, Clone, Copy, Default)]
pub struct AccountDefaults<'a> {
    pub model: Option<&'a str>,
    pub effort: Option<&'a str>,
}

/// 解決された model / effort が**どの段から来たか**（#1013）。
/// spawn の応答へ出すので、`--model` が付かない理由を master が読み取れる
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchValueSource {
    /// spawn の明示指定（MCP / CLI の引数）
    Explicit,
    /// アカウントの `default_model` / `default_effort`（claude 語彙。#504）
    Account,
    /// `worker_agents.<agent>` の設定（その系統のネイティブ表記）
    AgentConfig,
    /// プロファイルの `worker_model_policy` 解決（claude 語彙）
    ProfilePolicy,
    /// どの段も決めていない = エージェント CLI の既定に委ねる（`--model` を付けない）
    CliDefault,
}

impl LaunchValueSource {
    /// 応答・ログ用の表記
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Explicit => "explicit",
            Self::Account => "account",
            Self::AgentConfig => "agent_config",
            Self::ProfilePolicy => "profile_policy",
            Self::CliDefault => "cli_default",
        }
    }
}

/// claude 語彙で書かれたモデル / effort の既定を継承する系統か（#1013）。
///
/// **判断の正本は能力マトリクス**（#982）。`if agent == claude` を散らさないための唯一の入口
pub fn inherits_claude_vocabulary_defaults(agent: WorkerAgent) -> bool {
    tako_core::agent_support::supports(
        tako_core::agent_support::Agent::from(agent),
        tako_core::agent_support::keys::WORKER_MODEL_DEFAULT_INHERIT,
    )
}

/// #1013 の A/B。`TAKO_1013_LEGACY=1` で**同一バイナリのまま**
/// 「アカウント既定を系統に関係なく明示指定と同じ段で流す」旧挙動へ戻す
fn legacy_claude_vocabulary_defaults() -> bool {
    std::env::var("TAKO_1013_LEGACY")
        .map(|v| v == "1")
        .unwrap_or(false)
}

/// 上位の段から最初に決まった値とその出どころを返す（#1013）。
/// **model と effort で同じ順序を使う**ための 1 実装
pub fn pick_launch_value<'a>(
    explicit: Option<&'a str>,
    account: Option<&'a str>,
    agent_config: Option<&'a str>,
    profile_policy: Option<&'a str>,
) -> (Option<&'a str>, LaunchValueSource) {
    for (value, source) in [
        (explicit, LaunchValueSource::Explicit),
        (account, LaunchValueSource::Account),
        (agent_config, LaunchValueSource::AgentConfig),
        (profile_policy, LaunchValueSource::ProfilePolicy),
    ] {
        if let Some(v) = value {
            return (Some(v), source);
        }
    }
    (None, LaunchValueSource::CliDefault)
}

/// `Profile::resolve_agent_launch` の解決結果（spawn で使う worker 起動パラメータ）
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedWorkerLaunch {
    pub agent: WorkerAgent,
    pub model: Option<String>,
    /// `model` がどの段から来たか（`None` = `CliDefault`。#1013）
    pub model_source: LaunchValueSource,
    pub effort: Option<String>,
    /// `effort` がどの段から来たか（#1013）
    pub effort_source: LaunchValueSource,
    pub skip_permissions: bool,
    /// プロファイルの `bypass_sandbox`（Issue #981）。codex worker の
    /// `--dangerously-bypass-approvals-and-sandbox` はこれが true のときだけ付く
    pub allow_sandbox_bypass: bool,
    /// プロファイルの `remote_control`（Issue #1068）。claude worker の
    /// `--remote-control` はこれが true でかつ適格なときだけ付く
    pub remote_control: bool,
    pub extra_args: Vec<String>,
}

/// spawn が worker を起こす値を決めた結果（[`Profile::plan_worker_launch_typed`]。#2891）
#[derive(Debug, Clone)]
pub struct WorkerLaunchPlan {
    /// 使うアカウント名（spawn 指定 > worker_account > master_account。無ければ `None`）
    pub account_name: Option<String>,
    /// 解決したアカウント（env 計画の `CLAUDE_CONFIG_DIR` に使う）
    pub account: Option<ResolvedAccount>,
    /// 系統と model / effort（どの段から来たかつき）
    pub launch: ResolvedWorkerLaunch,
}

/// [`Profile::plan_worker_launch_typed`] がどの段で断ったか（spawn は段ごとに断りの種類が違う）
#[derive(Debug, Clone, PartialEq)]
pub enum WorkerLaunchPlanError {
    /// アカウントを解決できない（accounts.yaml が読めない・未登録の名前）
    Account(ConfigError),
    /// worker の系統名が不正
    Agent(ConfigError),
}

impl WorkerLaunchPlanError {
    /// 中の断り
    pub fn config_error(&self) -> &ConfigError {
        match self {
            Self::Account(e) | Self::Agent(e) => e,
        }
    }
}

/// worker の起動値のどちらの欄か（#2891 の注記）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerLaunchField {
    Model,
    Effort,
}

impl WorkerLaunchField {
    /// `model` / `effort`（`worker_agents.<agent>.<欄>` と `--agent-<欄>` の綴り）
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Model => "model",
            Self::Effort => "effort",
        }
    }

    /// プロファイルのキー（`worker_model` / `worker_effort`）
    pub fn profile_key(self) -> &'static str {
        match self {
            Self::Model => "worker_model",
            Self::Effort => "worker_effort",
        }
    }
}

/// プロファイルの `worker_model` / `worker_effort` が既定の worker の起動に使われない理由（#2891）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnusedWorkerReason {
    /// worker_model_policy が inherit / delegate（使うのは fixed のときだけ）
    Policy,
    /// 既定の worker の系統が claude の語彙の既定を受け取らない（codex / agy。#1013 のマトリクス）
    NotInherited,
    /// 上の段（アカウントの既定 / `worker_agents.<agent>`）が先に決めた
    Shadowed,
}

/// 使われない `worker_model` / `worker_effort` と、代わりに spawn が使う値（#2891）
#[derive(Debug, Clone, PartialEq)]
pub struct UnusedWorkerSetting {
    pub field: WorkerLaunchField,
    /// プロファイルに書いてある値
    pub value: String,
    pub reason: UnusedWorkerReason,
    /// プロファイルの `worker_model_policy`
    pub policy: WorkerModelPolicy,
    /// 既定の worker の系統
    pub agent: WorkerAgent,
    /// spawn が実際に使う値（`None` = CLI の既定に委ねる）
    pub effective: Option<String>,
    /// `effective` がどの段から来たか
    pub source: LaunchValueSource,
    /// `source` がアカウントのときの名前
    pub account: Option<String>,
}

impl UnusedWorkerSetting {
    /// `worker_agents.<agent>.<欄>` を書けば効くか（上にアカウントの既定・spawn の指定が無い）
    pub fn agent_config_fixes(&self) -> bool {
        !matches!(
            self.source,
            LaunchValueSource::Account | LaunchValueSource::Explicit
        )
    }

    /// 直し方の `--agent-<欄>` に写してよい値。`worker_model` / `worker_effort` は claude の語彙なので、
    /// それを受け取らない系統（codex / agy）へは写さない（`None` = 呼び手がプレースホルダを置く。#1013）
    pub fn fix_value(&self) -> Option<&str> {
        inherits_claude_vocabulary_defaults(self.agent).then_some(self.value.as_str())
    }
}

/// ポリシーの段より上で worker の起動値を決めた段（#2907。prompt と `tako master` の起動の行の出どころ）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkerValueOrigin {
    /// アカウントの `default_model` / `default_effort`（名前）
    Account(String),
    /// `worker_agents.<agent>.<欄>`
    AgentConfig(WorkerAgent),
}

/// 既定の worker（spawn が agent / model / effort / account を省いて立てたとき）の起動値（#2907）。
///
/// master の system prompt の「Worker Model Policy」節・Session Identity の行と、`tako master` の
/// 起動の行（`ReplyNote::WorkerPolicy*`）がこれ 1 つから組む。値は spawn と同じ 1 実装
/// [`Profile::plan_worker_launch_typed`] の答え。ポリシーの段だけの `resolve_worker_*` を直に出すと、
/// `worker_agents.<agent>` / アカウントの既定が先に効いていても古い値を名乗る（#2907 の実発生:
/// inherit + `worker_agents.claude.effort: medium` で prompt が「Effort: high」と書いた）
#[derive(Debug, Clone, PartialEq)]
pub struct DefaultWorkerLaunch {
    pub agent: WorkerAgent,
    /// 表示ラベル（値が無い = その系統の CLI の既定 = `(<agent> CLI default)`）
    pub model: String,
    /// spawn が起動コマンドへ渡す model の値そのもの（`None` = その系統の CLI の既定に委ねる）。
    /// 表示ラベルから値を逆算しないための欄（`[1m]` の警告が読む。#2915）
    pub model_value: Option<String>,
    pub effort: String,
    /// model をポリシーの段より上が決めたとき、その段
    pub model_origin: Option<WorkerValueOrigin>,
    /// effort をポリシーの段より上が決めたとき、その段
    pub effort_origin: Option<WorkerValueOrigin>,
}

impl DefaultWorkerLaunch {
    fn from_plan(plan: &WorkerLaunchPlan) -> Self {
        let launch = &plan.launch;
        let origin = |source: LaunchValueSource| match source {
            LaunchValueSource::Account => Some(WorkerValueOrigin::Account(
                plan.account_name.clone().unwrap_or_default(),
            )),
            LaunchValueSource::AgentConfig => Some(WorkerValueOrigin::AgentConfig(launch.agent)),
            // spawn の指定は既定の worker（引数なし）には来ない。残りはポリシーの段と CLI の既定
            LaunchValueSource::Explicit
            | LaunchValueSource::ProfilePolicy
            | LaunchValueSource::CliDefault => None,
        };
        let label = |value: Option<&str>| match value {
            Some(v) => v.to_string(),
            None => format!("({} CLI default)", launch.agent.as_str()),
        };
        Self {
            agent: launch.agent,
            model: label(launch.model.as_deref()),
            model_value: launch.model.clone(),
            effort: label(launch.effort.as_deref()),
            model_origin: origin(launch.model_source),
            effort_origin: origin(launch.effort_source),
        }
    }

    /// 値がポリシーの段（と claude CLI の既定）から来ている = ポリシーの文（「master と同じ」「fixed」）が
    /// そのまま spawn の値を言える。上の段が決めた・既定の worker が claude の語彙を継がない系統なら false
    pub fn follows_policy(&self) -> bool {
        inherits_claude_vocabulary_defaults(self.agent)
            && self.model_origin.is_none()
            && self.effort_origin.is_none()
    }
}

/// system prompt の「Worker Model Policy」節の値の 2 行（`- **{prefix}Model**: …` / `- **{prefix}Effort**: …`。#2907）。
/// 上の段が決めた欄は同じ行の括弧で出どころを言う。spawn が断る状態は値の代わりに断りの理由を 1 行で
/// （prompt は英語なので理由も英語。組み立ては止めない）
fn worker_value_lines(worker: &Result<DefaultWorkerLaunch, ConfigError>, prefix: &str) -> String {
    let from = |origin: &Option<WorkerValueOrigin>| match origin {
        None => String::new(),
        Some(WorkerValueOrigin::Account(name)) => format!(" (from account `{name}`)"),
        Some(WorkerValueOrigin::AgentConfig(agent)) => {
            format!(" (from `worker_agents.{}`)", agent.as_str())
        }
    };
    match worker {
        Ok(w) => format!(
            "- **{prefix}Model**: {}{}\n- **{prefix}Effort**: {}{}",
            w.model,
            from(&w.model_origin),
            w.effort,
            from(&w.effort_origin)
        ),
        Err(why) => format!(
            "- **{prefix}Model / Effort**: unresolved — spawn refuses: {}",
            why.text_in(tako_core::i18n::Lang::En)
        ),
    }
}

impl WorkerModelPolicy {
    /// YAML / 応答の表記（`inherit` / `fixed` / `delegate`）
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Inherit => "inherit",
            Self::Fixed => "fixed",
            Self::Delegate => "delegate",
        }
    }
}

/// プロファイル設定。
/// `model` が `None` の場合は claude CLI の既定モデルに委ねる（`--model` を付けない）。
/// 1M コンテキスト版（`[1m]` サフィックス）は Max / API プラン限定のため、
/// ユーザーがプロファイルに明示した場合のみ使われる（既定にはしない）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Profile {
    /// master のエージェント種別（claude / codex。省略時 claude = 完全後方互換。Issue #127）。
    /// String で保持し起動・設定時に検証する。agy は MCP のペイン毎接続情報（TAKO_*）を
    /// 渡す手段と system prompt 注入手段が無いため master 非対応（worker のみ）。
    /// model / effort は master_agent のネイティブ表記で指定する
    /// （codex: `gpt-5.6-sol` / `none|minimal|low|medium|high|xhigh|max|ultra` 等）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub master_agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default = "default_profile_effort")]
    pub effort: String,

    #[serde(default)]
    pub worker_model_policy: WorkerModelPolicy,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegate_guidance: Option<String>,

    /// worker の既定エージェント種別（claude / codex / agy。省略時 claude。Issue #120）。
    /// String で保持し spawn 時に検証する（不正値は診断つきエラーになる）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_agent: Option<String>,
    /// エージェント別の worker 設定。agent≠claude のモデル・effort・許可スキップ・
    /// 追加引数はここで指定する（claude はここに無ければ従来の worker_model_policy 解決）
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub worker_agents: std::collections::BTreeMap<String, AgentWorkerConfig>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_prompt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_blocks: Option<PromptBlocks>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projects: Option<Vec<String>>,

    /// タブ名の命名規則（master プロンプトに注入。未設定時はデフォルト規則を使用）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab_naming_convention: Option<String>,

    /// supervisor モード（auto / notify_only / off。既定 auto）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supervisor_mode: Option<supervisor::SupervisorMode>,
    /// WORKER_DEAD の自動 resume を有効にする（既定 false = notify-only。
    /// #390 の設計判断「クラッシュループの危険」を尊重し opt-in）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_resume_dead: Option<bool>,
    /// supervisor の最大リトライ回数（既定 3。超過でエスカレーション）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supervisor_max_retries: Option<u32>,

    /// master の起動ディレクトリ（Issue #500 Part 5）。
    /// 指定すると `tako master -<name>` がどこから叩いても同じ cwd で起動する。
    /// `~` / `$HOME` 展開、存在しないディレクトリは起動時に診断つきエラー
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,

    /// 任意の環境変数を master / worker に注入する（Issue #500）。
    /// 値の `~` / `$HOME` は展開される。内部変数（TAKO_SOCKET 等）の上書きは拒否する。
    /// ログや CLI/MCP 出力には値を生で出さない（キー名のみ / マスク）
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub env: std::collections::BTreeMap<String, String>,

    /// master の既定アカウント名（accounts.yaml のキー。Issue #504）。
    /// 指定すると master 起動時に該当 config_dir の CLAUDE_CONFIG_DIR が注入される
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub master_account: Option<String>,
    /// worker の既定アカウント名（Issue #504）。
    /// 省略時は master_account → env の CLAUDE_CONFIG_DIR → 従来挙動の順で解決
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_account: Option<String>,

    /// このプロファイルの master が引き継ぎを始める ctx 閾値（%。Issue #749）。
    /// 省略時は config.yaml の `ctx_threshold` → 既定 60。値域は 50〜60
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ctx_threshold: Option<u32>,
    /// 閾値超過時に tako が master へ引き継ぎを促すか（Issue #749。省略時 true）。
    /// false にすると通知は止まるが、master 自身の `tako_orchestrator_self` 経由の
    /// 気づきと手動の `tako_orchestrator_handoff` は従来どおり使える
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_handoff: Option<bool>,

    /// このプロファイルで立つペインで利用上限後の自動復帰（FR-2.27 / #813）を
    /// 既定 ON にするか（Issue #822 / #1140。省略時 false = 従来どおりペイン単位の
    /// オプトイン）。
    ///
    /// 効く先は **`tako master` / `tako solo` 本人のペインと引き継ぎの後任 master**
    /// （#1140。解決は [`resolve_master_limit_resume`]）と、**このプロファイルから
    /// spawn した worker**（#822。解決は [`resolve_worker_limit_resume`] で、
    /// spawn 引数が指定されていればそちらが勝つ）。solo プロファイルは worker を
    /// spawn しないので、効く先は本人のペインだけ（`profile_to_json` が注意を返す）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit_resume: Option<bool>,

    /// codex 系の起動で `--dangerously-bypass-approvals-and-sandbox`
    /// （承認プロンプトのスキップ + codex サンドボックスの解除）を許可するか（Issue #981）。
    ///
    /// **既定 false = 付けない**。`master_agent: codex` の master / solo と codex worker の
    /// 両方に効く。true にすると codex はコマンド実行を確認なしで行い、書き込み先も
    /// ネットワークも制限されなくなる（外部で別途サンドボックスされている環境向け）。
    ///
    /// `skip_serializing_if` を**付けない**（常に書き出す）のは、この項目の有無が
    /// 「#981 より前に作られたファイルか」の判定そのものだから（`migrations::detect_profile`）。
    /// 既存プロファイルには自動マイグレーションで `true` が書かれ、無条件バイパスだった
    /// 頃の挙動が保たれる。新規プロファイルは false = 安全側
    #[serde(default)]
    pub bypass_sandbox: bool,

    /// このプロファイルで起動する claude セッションを Claude 公式の **Remote Control**
    /// へ繋ぐか（Issue #1068 / エピック #1059。省略時 false = 繋がない）。
    ///
    /// true にすると master / solo / worker の claude 起動コマンドへ `--remote-control` が付き、
    /// その会話を claude.ai と Claude モバイルアプリから操作できるようになる。
    ///
    /// **既定を false にしているのは挙動を静かに変えないため**: 委譲した会話は
    /// Anthropic のサーバーにも transcript が保存され、認証は claude.ai アカウントへ移る
    /// （tako の機器ペアリングと role 4 段はその会話には効かない）。
    /// tako の現行モデルは「会話はローカルに閉じている」なので、明示 opt-in にする。
    ///
    /// claude 以外の系統（codex / agy）には何も付かない（codex は上流の形が別物・agy の公式の
    /// `--remote-control` へ広げるかは #2835。`agent_support::keys::REMOTE_CONTROL` の宣言が正）。
    ///
    /// `skip_serializing_if` を付けている（= 未設定なら書き出さない）ので、
    /// **既存の profiles/*.yaml はバイト単位で不変**。旧ファイルは serde の default で
    /// false として読めるため移行の `Step` は要らない（#916 の規約に対する明示的な選択）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_control: Option<bool>,
}

/// master / claude worker の既定 effort
pub const DEFAULT_PROFILE_EFFORT: &str = "max";

fn default_profile_effort() -> String {
    DEFAULT_PROFILE_EFFORT.into()
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            master_agent: None,
            model: None,
            effort: default_profile_effort(),
            worker_model_policy: WorkerModelPolicy::default(),
            worker_model: None,
            worker_effort: None,
            delegate_guidance: None,
            worker_agent: None,
            worker_agents: std::collections::BTreeMap::new(),
            system_prompt: None,
            prompt_blocks: None,
            projects: None,
            tab_naming_convention: None,
            supervisor_mode: None,
            auto_resume_dead: None,
            supervisor_max_retries: None,
            cwd: None,
            env: std::collections::BTreeMap::new(),
            master_account: None,
            worker_account: None,
            ctx_threshold: None,
            auto_handoff: None,
            limit_resume: None,
            bypass_sandbox: false,
            remote_control: None,
        }
    }
}

impl Profile {
    /// このプロファイルの実効 ctx 閾値（#749。config.yaml の読み取りを含む）
    pub fn resolved_ctx_threshold(&self) -> ResolvedCtxThreshold {
        let config_value = crate::setup::load_config()
            .ok()
            .and_then(|c| c.ctx_threshold);
        resolve_ctx_threshold(self, config_value)
    }

    /// master のエージェント種別が claude か（未指定 = claude）。
    /// false のとき、profile.model / effort はそのエージェントのネイティブ表記なので
    /// claude worker への継承・claude 固有の警告（[1m] 等）から除外する（Issue #127）
    pub fn master_agent_is_claude(&self) -> bool {
        self.master_agent.as_deref().is_none_or(|a| a == "claude")
    }

    /// master のエージェント種別を解決する（プロファイル → claude 既定）。
    /// 不正・未対応の種別は起動前のエラーとして返す（Issue #127）
    pub fn resolve_master_agent(&self) -> Result<WorkerAgent, String> {
        self.resolve_master_agent_typed()
            .map_err(ConfigError::into_ja)
    }

    /// [`Self::resolve_master_agent`] の型の口（断りを表示言語で返す dispatch が使う。#2365）
    pub fn resolve_master_agent_typed(&self) -> Result<WorkerAgent, ConfigError> {
        match self.master_agent.as_deref() {
            None => Ok(WorkerAgent::Claude),
            Some(name) => validate_master_agent_typed(name)
                .map_err(|e| ConfigError::ProfileMasterAgent(Box::new(e))),
        }
    }

    /// worker_model_policy に従って子 worker の既定 model を解決する。
    /// `None` は claude CLI の既定モデルに委ねることを意味する。
    /// master_agent が claude 以外のとき、master の model はそのエージェントの
    /// ネイティブ表記なので claude worker へは継承しない（Issue #127）
    pub fn resolve_worker_model(&self) -> Option<&str> {
        let master_model_for_claude = if self.master_agent_is_claude() {
            self.model.as_deref()
        } else {
            None
        };
        match self.worker_model_policy {
            WorkerModelPolicy::Inherit | WorkerModelPolicy::Delegate => master_model_for_claude,
            WorkerModelPolicy::Fixed => self.worker_model.as_deref().or(master_model_for_claude),
        }
    }

    /// master のモデル表示ラベル（プロンプト・ログ用）
    pub fn model_label(&self) -> &str {
        self.model.as_deref().unwrap_or(CLAUDE_DEFAULT_LABEL)
    }

    /// master のモデル表示ラベル（エージェント種別対応版）。
    /// model 未指定時は master_agent の CLI 既定であることを示す
    pub fn master_model_label(&self) -> String {
        match self.model.as_deref() {
            Some(m) => m.to_string(),
            None => match self.master_agent.as_deref() {
                None | Some("claude") => CLAUDE_DEFAULT_LABEL.to_string(),
                Some(agent) => format!("({agent} CLI default)"),
            },
        }
    }

    /// 子 worker のモデル表示ラベル（プロンプト・ログ用）
    pub fn worker_model_label(&self) -> &str {
        self.resolve_worker_model().unwrap_or(CLAUDE_DEFAULT_LABEL)
    }

    /// worker_model_policy に従って子 worker の既定 effort を解決する。
    /// master_agent が claude 以外のときは master の effort を継承せず
    /// claude worker の既定（max）へフォールバックする（Issue #127）
    pub fn resolve_worker_effort(&self) -> &str {
        let master_effort_for_claude = if self.master_agent_is_claude() {
            self.effort.as_str()
        } else {
            DEFAULT_PROFILE_EFFORT
        };
        match self.worker_model_policy {
            WorkerModelPolicy::Inherit | WorkerModelPolicy::Delegate => master_effort_for_claude,
            WorkerModelPolicy::Fixed => self
                .worker_effort
                .as_deref()
                .unwrap_or(master_effort_for_claude),
        }
    }

    /// worker のエージェント種別を解決する（spawn の明示指定 → プロファイル既定 → claude）。
    /// 不正な種別名は spawn 時のエラーとして返す（Issue #120）
    pub fn resolve_worker_agent(&self, explicit: Option<&str>) -> Result<WorkerAgent, String> {
        self.resolve_worker_agent_typed(explicit)
            .map_err(ConfigError::into_ja)
    }

    /// [`Self::resolve_worker_agent`] の型の口
    pub fn resolve_worker_agent_typed(
        &self,
        explicit: Option<&str>,
    ) -> Result<WorkerAgent, ConfigError> {
        let name = explicit
            .or(self.worker_agent.as_deref())
            .unwrap_or("claude");
        WorkerAgent::parse_typed(name).map_err(|e| {
            if explicit.is_some() {
                e
            } else {
                ConfigError::ProfileWorkerAgent(Box::new(e))
            }
        })
    }

    /// cwd を解決する（~ 展開 + 存在確認。Issue #500 Part 5）。
    /// None なら呼び出し元が従来挙動（ホームディレクトリ）を使う
    pub fn resolve_cwd(&self) -> Result<Option<std::path::PathBuf>, String> {
        self.resolve_cwd_typed().map_err(ConfigError::into_ja)
    }

    /// [`Self::resolve_cwd`] の型の口
    pub fn resolve_cwd_typed(&self) -> Result<Option<std::path::PathBuf>, ConfigError> {
        match self.cwd.as_deref() {
            None => Ok(None),
            Some(raw) => {
                let expanded = expand_tilde(raw);
                let path = std::path::PathBuf::from(&expanded);
                if !path.is_dir() {
                    Err(ConfigError::ProfileCwdMissing {
                        expanded,
                        raw: raw.to_string(),
                    })
                } else {
                    Ok(Some(path))
                }
            }
        }
    }

    /// projects に指定された key が全て projects.yaml に存在するか検証する（Issue #500 Part 7）。
    /// 未登録の key があれば起動時エラーにする
    pub fn validate_projects(&self) -> Result<(), String> {
        self.validate_projects_typed().map_err(ConfigError::into_ja)
    }

    /// [`Self::validate_projects`] の型の口（`tako master` の起動の流れが表示言語で組む。#2365）
    pub fn validate_projects_typed(&self) -> Result<(), ConfigError> {
        let config = ProjectsConfig::load_typed()?;
        self.validate_projects_with_typed(&config)
    }

    /// ProjectsConfig を直接受け取る版（テスト用に公開）
    pub fn validate_projects_with(&self, config: &ProjectsConfig) -> Result<(), String> {
        self.validate_projects_with_typed(config)
            .map_err(ConfigError::into_ja)
    }

    fn validate_projects_with_typed(&self, config: &ProjectsConfig) -> Result<(), ConfigError> {
        let keys = match self.projects.as_ref() {
            Some(k) if !k.is_empty() => k,
            _ => return Ok(()),
        };
        let missing: Vec<String> = keys
            .iter()
            .filter(|key| !config.projects.contains_key(*key))
            .cloned()
            .collect();
        if missing.is_empty() {
            Ok(())
        } else {
            Err(ConfigError::ProfileProjectsUnregistered(missing))
        }
    }

    /// projects 指定がある場合に、projects.yaml から解決した詳細情報を返す（Part 7: 専任マスター）
    pub fn resolve_project_details(&self) -> Vec<ResolvedProject> {
        let keys = match self.projects.as_ref() {
            Some(k) if !k.is_empty() => k,
            _ => return Vec::new(),
        };
        let config = match ProjectsConfig::load() {
            Ok(c) => c,
            Err(_) => return Vec::new(),
        };
        keys.iter()
            .filter_map(|key| {
                config.projects.get(key).map(|entry| ResolvedProject {
                    key: key.clone(),
                    cwd: expand_tilde(&entry.cwd),
                    description: entry.description.clone(),
                })
            })
            .collect()
    }

    /// master のアカウント名を解決する（Issue #504）
    pub fn resolve_master_account_name(&self) -> Option<&str> {
        self.master_account.as_deref()
    }

    /// worker のアカウント名を解決する。解決順:
    /// spawn 時の明示指定 > worker_account > master_account（Issue #504）
    pub fn resolve_worker_account_name<'a>(&'a self, explicit: Option<&'a str>) -> Option<&'a str> {
        explicit
            .or(self.worker_account.as_deref())
            .or(self.master_account.as_deref())
    }

    /// アカウント解決に基づく env 計画を返す（Issue #504 / #512）。
    /// アカウントの config_dir を CLAUDE_CONFIG_DIR として注入し、
    /// アカウントが指定されていない場合はプロファイルの env のみを返す。
    /// アカウント指定は env の CLAUDE_CONFIG_DIR より優先する。
    /// inherit のアカウントでは export ではなく **unset** を計画する
    /// （direnv 等が設定してくる値を確実に消すため。Issue #512）
    pub fn resolved_env_plan_with_account(&self, account: Option<&ResolvedAccount>) -> EnvPlan {
        let mut plan = self.resolved_env_plan();
        let Some(acct) = account else {
            return plan;
        };
        match &acct.config_dir {
            AccountConfigDir::Path(dir) => {
                // アカウント指定がある場合、CLAUDE_CONFIG_DIR を上書き（明示 > 暗黙）
                if let Some(pos) = plan
                    .exports
                    .iter()
                    .position(|(k, _)| k == CLAUDE_CONFIG_DIR_ENV)
                {
                    plan.exports[pos].1 = dir.clone();
                } else {
                    plan.exports
                        .push((CLAUDE_CONFIG_DIR_ENV.to_string(), dir.clone()));
                }
            }
            AccountConfigDir::Inherit => {
                // 「未設定」を表すので export 側からは必ず取り除く（exports と unsets は排他）
                plan.exports.retain(|(k, _)| k != CLAUDE_CONFIG_DIR_ENV);
                plan.unsets.push(CLAUDE_CONFIG_DIR_ENV.to_string());
            }
        }
        plan
    }

    /// プロファイルの env が内部予約変数を含んでいないか検証する（Issue #500）。
    /// 違反があればキー名のリストを返す
    pub fn validate_env(&self) -> Result<(), String> {
        self.validate_env_typed().map_err(ConfigError::into_ja)
    }

    /// [`Self::validate_env`] の型の口
    pub fn validate_env_typed(&self) -> Result<(), ConfigError> {
        let reserved: &[&str] = &[
            "TAKO_SOCKET",
            "TAKO_TOKEN",
            "TAKO_PANE_ID",
            "TAKO_TAB_ID",
            "TAKO_MCP_URL",
            "TAKO_ORCHESTRATOR_ROLE",
            "TAKO_ISOLATED",
            "TAKO_SELF_TEST",
            "TAKO_DATA_DIR",
            "TAKO_PERSIST",
            "TAKO_DISCOVERY_DIR",
        ];
        let violations: Vec<String> = self
            .env
            .keys()
            .filter(|k| reserved.contains(&k.as_str()))
            .cloned()
            .collect();
        if violations.is_empty() {
            Ok(())
        } else {
            Err(ConfigError::ProfileEnvReserved(violations))
        }
    }

    /// プロファイルの env を `~` / `$HOME` 展開済みの `Vec<(String, String)>` で返す。
    /// ログ出力にはキー名のみ表示し、値はマスクする
    pub fn resolved_env(&self) -> Vec<(String, String)> {
        self.env
            .iter()
            .map(|(k, v)| (k.clone(), expand_tilde(v)))
            .collect()
    }

    /// プロファイルの env を注入計画として返す（Issue #512）。
    /// プロファイル単体では unset は発生しない（unset はアカウント解決で足される）
    pub fn resolved_env_plan(&self) -> EnvPlan {
        EnvPlan {
            exports: self.resolved_env(),
            unsets: Vec::new(),
        }
    }

    /// master_account を accounts.yaml から解決する（Issue #547）。
    /// 未設定なら `Ok(None)`、登録されていない名前なら Err（起動前に落とす）
    pub fn resolve_master_account(&self) -> Result<Option<ResolvedAccount>, String> {
        self.resolve_master_account_typed()
            .map_err(ConfigError::into_ja)
    }

    /// [`Self::resolve_master_account`] の型の口
    pub fn resolve_master_account_typed(&self) -> Result<Option<ResolvedAccount>, ConfigError> {
        let Some(name) = self.resolve_master_account_name() else {
            return Ok(None);
        };
        let accounts = AccountsConfig::load_typed()?;
        accounts.resolve_typed(name).map(Some)
    }

    /// master / solo 起動用の env 計画（Issue #547）。
    /// master_account を解決して worker と同じ規則で CLAUDE_CONFIG_DIR を
    /// 注入 / 解除する。master_account が無ければプロファイルの env のみ（従来どおり）
    pub fn resolved_env_plan_for_master(&self) -> Result<EnvPlan, String> {
        self.resolved_env_plan_for_master_typed()
            .map_err(ConfigError::into_ja)
    }

    /// [`Self::resolved_env_plan_for_master`] の型の口
    pub fn resolved_env_plan_for_master_typed(&self) -> Result<EnvPlan, ConfigError> {
        let account = self.resolve_master_account_typed()?;
        Ok(self.resolved_env_plan_with_account(account.as_ref()))
    }

    /// Remote Control の opt-in（Issue #1068）。**未設定は false**（既定で繋がない）
    pub fn remote_control_enabled(&self) -> bool {
        self.remote_control.unwrap_or(false)
    }

    /// env のキー一覧を返す（値はマスクされた形。CLI/MCP 出力用。Issue #500）
    pub fn env_keys_masked(&self) -> Vec<(String, String)> {
        self.env
            .keys()
            .map(|k| (k.clone(), "***".to_string()))
            .collect()
    }

    /// worker 起動パラメータ（モデル・effort・許可スキップ・追加引数）を解決する。
    /// アカウント（#504）の既定を混ぜない形。spawn は
    /// [`Self::resolve_agent_launch_with_account`] を使う
    pub fn resolve_agent_launch(
        &self,
        agent: WorkerAgent,
        explicit_model: Option<&str>,
        explicit_effort: Option<&str>,
    ) -> ResolvedWorkerLaunch {
        self.resolve_agent_launch_with_account(
            agent,
            explicit_model,
            explicit_effort,
            AccountDefaults::default(),
        )
    }

    /// アカウントの既定込みで worker 起動パラメータを解決する（#504 / #1013）。
    ///
    /// 解決順:
    /// - claude: 明示指定 → アカウントの既定 → `worker_agents.claude` →
    ///   従来の worker_model_policy 解決（effort は既定 "max" まで必ず埋まる）
    /// - codex / agy: 明示指定 → `worker_agents.<agent>` → CLI 既定（`None` のまま）
    ///
    /// **claude 語彙の既定（アカウントの `default_model` / プロファイルの `worker_model`）を
    /// 他系統へ渡さない**のがこの関数の要点（#1013 の実発生: `codex --model claude-opus-5`）。
    /// 判断は `if agent == claude` を散らさず能力マトリクスの 1 マス
    /// （`keys::WORKER_MODEL_DEFAULT_INHERIT`）へ問う（#982）。
    /// 旧挙動（アカウント既定を系統に関係なく明示指定と同じ段で流す）へは
    /// `TAKO_1013_LEGACY=1` で戻せる
    pub fn resolve_agent_launch_with_account(
        &self,
        agent: WorkerAgent,
        explicit_model: Option<&str>,
        explicit_effort: Option<&str>,
        account: AccountDefaults<'_>,
    ) -> ResolvedWorkerLaunch {
        self.resolve_agent_launch_in(
            agent,
            explicit_model,
            explicit_effort,
            account,
            legacy_claude_vocabulary_defaults(),
        )
    }

    /// 旧挙動かどうかを明示して解決する（#1013 の A/B）。
    /// **判断を引数に置く**ので env グローバルを触らずに新旧どちらも検査できる
    /// （env を触るテストは並列で競合する。#608 / #807 / #1002 の `agy_effort_suffix` と同じ作法）
    pub fn resolve_agent_launch_in(
        &self,
        agent: WorkerAgent,
        explicit_model: Option<&str>,
        explicit_effort: Option<&str>,
        account: AccountDefaults<'_>,
        legacy: bool,
    ) -> ResolvedWorkerLaunch {
        let cfg = self.worker_agents.get(agent.as_str());
        let cfg_model = cfg.and_then(|c| c.model.as_deref());
        let cfg_effort = cfg.and_then(|c| c.effort.as_deref());
        // claude 語彙で書かれた 2 つの段（アカウント既定 / worker_model_policy 解決）を
        // 通してよい系統か。**旧挙動ではアカウント既定だけが「明示指定と同じ段」に
        // 混ざっていて系統に関係なく通っていた**（#1013 の実発生の経路）ので、
        // legacy はそちらの段にしか効かせない（policy 側は元から claude 専用だった）
        let inherit_policy = inherits_claude_vocabulary_defaults(agent);
        let inherit_account = legacy || inherit_policy;
        let (account_model, account_effort) = if inherit_account {
            (account.model, account.effort)
        } else {
            (None, None)
        };
        let policy_model = if inherit_policy {
            self.resolve_worker_model()
        } else {
            None
        };
        let policy_effort = if inherit_policy {
            Some(self.resolve_worker_effort())
        } else {
            None
        };
        let (model, model_source) =
            pick_launch_value(explicit_model, account_model, cfg_model, policy_model);
        let (effort, effort_source) =
            pick_launch_value(explicit_effort, account_effort, cfg_effort, policy_effort);
        ResolvedWorkerLaunch {
            agent,
            model: model.map(str::to_string),
            model_source,
            effort: effort.map(str::to_string),
            effort_source,
            skip_permissions: cfg
                .map(|c| c.skip_permissions)
                .unwrap_or_else(|| agent.default_skip_permissions()),
            allow_sandbox_bypass: self.bypass_sandbox,
            remote_control: self.remote_control_enabled(),
            extra_args: cfg.map(|c| c.args.clone()).unwrap_or_default(),
        }
    }

    /// spawn が worker を起こす値（アカウント・系統・model / effort）を決める **1 実装**（#2891）。
    ///
    /// spawn（`dispatch` の `spawn_place`）と `profiles show` / `set` の `resolved_worker_*` /
    /// `resolved_workers` がこれを呼ぶ。同じ順を別に書き写すと「resolved」と名乗る欄が spawn の
    /// 起動値とずれる（#2891 の実発生: 欄はポリシーの段だけを見て `worker_agents` を見ていなかった）。
    /// 番犬は `tests/issue2891_resolved_worker_launch.rs`。
    ///
    /// 順: アカウント（spawn 指定 > worker_account > master_account）→ 系統（spawn 指定 >
    /// worker_agent > claude）→ model / effort（[`Self::resolve_agent_launch_with_account`]）。
    /// アカウントの既定は claude の語彙なので、明示指定と同じ段に混ぜず `AccountDefaults` で渡す（#1013）
    pub fn plan_worker_launch_typed(
        &self,
        agent: Option<&str>,
        account: Option<&str>,
        model: Option<&str>,
        effort: Option<&str>,
    ) -> Result<WorkerLaunchPlan, WorkerLaunchPlanError> {
        let account_name = self.resolve_worker_account_name(account);
        let resolved_account = match account_name {
            Some(name) => Some(
                AccountsConfig::load_typed()
                    .and_then(|accounts| accounts.resolve_typed(name))
                    .map_err(WorkerLaunchPlanError::Account)?,
            ),
            None => None,
        };
        let worker_agent = self
            .resolve_worker_agent_typed(agent)
            .map_err(WorkerLaunchPlanError::Agent)?;
        let account_defaults = AccountDefaults {
            model: resolved_account
                .as_ref()
                .and_then(|a| a.default_model.as_deref()),
            effort: resolved_account
                .as_ref()
                .and_then(|a| a.default_effort.as_deref()),
        };
        let launch =
            self.resolve_agent_launch_with_account(worker_agent, model, effort, account_defaults);
        Ok(WorkerLaunchPlan {
            account_name: account_name.map(str::to_string),
            account: resolved_account,
            launch,
        })
    }

    /// 既定の worker（spawn が agent / model / effort / account を省いたとき）の起動値（#2907）。
    /// [`Self::plan_worker_launch_typed`] の答えをそのまま見せる形にしたもの。spawn が断る状態
    /// （未登録のアカウント・不正な系統名）は Err = spawn と同じ断り（prompt と起動の行は止めずに理由を出す）
    pub fn default_worker_launch(&self) -> Result<DefaultWorkerLaunch, ConfigError> {
        self.plan_worker_launch_typed(None, None, None, None)
            .map(|plan| DefaultWorkerLaunch::from_plan(&plan))
            .map_err(|e| e.config_error().clone())
    }

    /// `worker_model` / `worker_effort` のうち、`plan`（既定の worker の spawn の値）に使われていないもの（#2891）。
    ///
    /// 使われるのは「ポリシーが fixed・系統が claude の語彙を受け取る・上の段（spawn の指定 /
    /// アカウントの既定 / `worker_agents.<agent>`）が決めていない」ときだけ。setup が作る既定の
    /// プロファイル（inherit + `worker_agents.claude.effort`）では `--worker-effort` はどちらの理由でも
    /// 効かないので、黙って受け付けずに応答の warnings で言う
    pub fn unused_worker_settings(&self, plan: &WorkerLaunchPlan) -> Vec<UnusedWorkerSetting> {
        let launch = &plan.launch;
        [
            (
                WorkerLaunchField::Model,
                self.worker_model.as_deref(),
                launch.model.as_deref(),
                launch.model_source,
            ),
            (
                WorkerLaunchField::Effort,
                self.worker_effort.as_deref(),
                launch.effort.as_deref(),
                launch.effort_source,
            ),
        ]
        .into_iter()
        .filter_map(|(field, value, effective, source)| {
            let value = value?;
            let reason = if self.worker_model_policy != WorkerModelPolicy::Fixed {
                UnusedWorkerReason::Policy
            } else if !inherits_claude_vocabulary_defaults(launch.agent) {
                UnusedWorkerReason::NotInherited
            } else if source != LaunchValueSource::ProfilePolicy {
                UnusedWorkerReason::Shadowed
            } else {
                return None;
            };
            Some(UnusedWorkerSetting {
                field,
                value: value.to_string(),
                reason,
                policy: self.worker_model_policy,
                agent: launch.agent,
                effective: effective.map(str::to_string),
                source,
                account: plan
                    .account_name
                    .clone()
                    .filter(|_| source == LaunchValueSource::Account),
            })
        })
        .collect()
    }

    /// プロファイルを YAML ファイルから読み込む
    pub fn load(name: &str) -> Result<Self, String> {
        Self::load_typed(name).map_err(ConfigError::into_ja)
    }

    /// [`Self::load`] の型の口（断りを表示言語で返す dispatch が使う。#2365）
    pub fn load_typed(name: &str) -> Result<Self, ConfigError> {
        let path = profile_path(name)?;
        if !path.is_file() {
            return Err(ConfigError::ProfileNotFound {
                kind: None,
                name: name.to_string(),
                path: path.display().to_string(),
            });
        }
        read_profile_file(&path)
    }

    /// プロファイルを YAML ファイルに保存する（アトミック書き込み + 世代バックアップ。#169）
    pub fn save(&self, name: &str) -> Result<PathBuf, String> {
        let path = profile_path(name).map_err(ConfigError::into_ja)?;
        write_profile_file(&path, self).map_err(ConfigError::into_ja)?;
        Ok(path)
    }

    /// ロック付き read-modify-write（#169。profiles set 用）。
    /// ファイル不在は default から開始、**パースに失敗した既存ファイルは
    /// default に丸めず Err で中断する**（丸めて save すると設定が消えるため）
    pub fn mutate_named<R>(
        name: &str,
        f: impl FnOnce(&mut Self) -> R,
    ) -> Result<(PathBuf, R), String> {
        Self::mutate_named_typed(name, f).map_err(ConfigError::into_ja)
    }

    /// [`Self::mutate_named`] の型の口（`supervisor set_mode` の dispatch が使う。#2365）
    pub fn mutate_named_typed<R>(
        name: &str,
        f: impl FnOnce(&mut Self) -> R,
    ) -> Result<(PathBuf, R), ConfigError> {
        let path = profile_path(name)?;
        mutate_profile_at(&path, f)
    }

    /// パス指定版 load。不在なら default、パース失敗は Err（テスト用に公開）
    pub fn load_from_or_default(path: &Path) -> Result<Self, String> {
        Self::load_from_or_default_typed(path).map_err(ConfigError::into_ja)
    }

    /// [`Self::load_from_or_default`] の型の口
    pub fn load_from_or_default_typed(path: &Path) -> Result<Self, ConfigError> {
        if !path.is_file() {
            return Ok(Self::default());
        }
        read_profile_file(path)
    }

    /// system prompt のパスを解決する。
    /// profile.system_prompt が指定されていればその絶対パス、
    /// なければカスタム master-system.md → デフォルト埋め込みの順
    pub fn resolve_system_prompt(&self) -> Option<PathBuf> {
        if let Some(ref custom) = self.system_prompt {
            let expanded = expand_tilde(custom);
            let p = PathBuf::from(&expanded);
            if p.is_file() {
                return Some(p);
            }
        }
        resolve_system_prompt_path()
    }

    /// プロファイル設定に基づいて system prompt テキストを合成する。
    /// system_prompt フィールドが指定されている場合はそのファイルの内容をそのまま返す。
    /// そうでなければ DEFAULT_SYSTEM_PROMPT をブロック分割し、prompt_blocks と
    /// worker_model_policy に基づいて合成する。
    pub fn build_system_prompt(&self, profile_name: &str) -> String {
        if let Some(content) = self.custom_system_prompt_text() {
            return content;
        }
        self.build_from_template(DEFAULT_SYSTEM_PROMPT, profile_name)
    }

    /// プロファイルがカスタム prompt を指しているならその本文（ブロック制御はスキップ）。
    /// `system_prompt` フィールド → カスタム `master-system.md` の順に見る
    fn custom_system_prompt_text(&self) -> Option<String> {
        self.custom_system_prompt_text_on(Platform::current())
    }

    /// プラットフォームを明示してのカスタム prompt 本文（#1571）
    fn custom_system_prompt_text_on(&self, platform: Platform) -> Option<String> {
        // system_prompt フィールドが指定されていればファイルを丸ごと返す（既存互換）
        if let Some(ref custom) = self.system_prompt {
            let expanded = expand_tilde(custom);
            let p = std::path::PathBuf::from(&expanded);
            if p.is_file() {
                if let Ok(content) = std::fs::read_to_string(&p) {
                    // ユーザーのカスタム prompt もプレースホルダを書けば注入される（#516）
                    return Some(crate::platform::facts::render_on(&content, platform));
                }
            }
        }
        // カスタム master-system.md があればそれを使う（ブロック制御はスキップ）
        let custom_path = resolve_system_prompt_path()?;
        let content = std::fs::read_to_string(&custom_path).ok()?;
        Some(crate::platform::facts::render_on(&content, platform))
    }

    /// prompt のプレースホルダを解決する（`{TAB_NAMING_CONVENTION}` / `{CTX_THRESHOLD}` /
    /// `{{platform_notes}}`）。
    ///
    /// **master prompt / solo prompt / guide（#1154）の 3 経路が同じ 1 実装を通る**。
    /// guide 側で解決を忘れると、master は自分の引き継ぎ閾値を `{CTX_THRESHOLD}%` と読む
    pub fn render_prompt_placeholders(&self, text: &str) -> String {
        self.render_prompt_placeholders_on(text, Platform::current())
    }

    /// プラットフォームを明示しての解決（#1571）。
    ///
    /// **macOS 上から Windows 形の prompt を組める**ので、実機なしで tako が作る側の
    /// 取り分（`SYSTEM_PROMPT_BASE_MAX_BYTES`）の充足を測れる。対応マトリクスの
    /// 「判定は純粋関数 = `Platform` を引数で受ける」作法（設計 §3.1）をここまで伸ばした形
    pub fn render_prompt_placeholders_on(&self, text: &str, platform: Platform) -> String {
        // 何で呼ぶか（master はプロジェクト / 主題、solo は作業）は各 prompt の項目が言う。
        // 既定はその両方と食い違わない「短く・利用者の言語で」だけにする（#2120）
        let naming_convention = self
            .tab_naming_convention
            .as_deref()
            .unwrap_or("Naming rule: keep it short, in the user's language.");
        let out = text.replace("{TAB_NAMING_CONVENTION}", naming_convention);
        // 引き継ぎ閾値の注入（#749）。実効値を prompt に焼くので、master は
        // 自分の閾値を知るために毎回 tako_orchestrator_self を呼ばなくて済む
        let out = out.replace(
            "{CTX_THRESHOLD}",
            &self.resolved_ctx_threshold().value.to_string(),
        );
        // プラットフォーム事実の注入（#516）。正本は 1 本に保ち、差分はここで入れる
        crate::platform::facts::render_on(&out, platform)
    }

    /// テンプレートテキストからブロック制御・identity / model-policy 注入を行って合成する
    pub fn build_from_template(&self, template: &str, profile_name: &str) -> String {
        join_prompt_pieces(&self.build_prompt_pieces(template, profile_name, PromptMode::Master))
    }

    /// system prompt を組み立てる断片の列（Issue #1154）。
    ///
    /// `build_from_template` はこれを連結するだけなので、**予算の内訳（どの block が
    /// 何バイトか）は生成とまったく同じ 1 実装から採れる**（別に数え直すと必ずずれる）。
    /// プレースホルダは断片ごとに解決する（行をまたがないので全体解決と結果は同じ）
    pub fn build_prompt_pieces(
        &self,
        template: &str,
        profile_name: &str,
        mode: PromptMode,
    ) -> Vec<PromptPiece> {
        self.build_prompt_pieces_on(template, profile_name, mode, Platform::current())
    }

    /// プラットフォームを明示しての断片列（#1571）。
    /// 実機なしで Windows 形の内訳を測るための入口で、既定は
    /// [`Self::build_prompt_pieces`]（実行中のプラットフォーム）
    pub fn build_prompt_pieces_on(
        &self,
        template: &str,
        profile_name: &str,
        mode: PromptMode,
        platform: Platform,
    ) -> Vec<PromptPiece> {
        let blocks = parse_prompt_blocks(template);
        let pb = self.prompt_blocks.as_ref();
        let mut out: Vec<PromptPiece> = Vec::new();

        let mut push = |name: String, text: String| {
            out.push(PromptPiece {
                name,
                text: self.render_prompt_placeholders_on(&text, platform),
            })
        };

        if let Some(text) = pb.and_then(|b| b.prepend.as_ref()) {
            push(
                piece_name("prepend", text),
                format!("{}\n\n", resolve_text_or_file(text)),
            );
        }

        // solo は identity を model-policy ブロックの位置で出すので注入しない
        let mut identity_injected = mode == PromptMode::Solo;

        for (name, content) in &blocks {
            // identity ブロックは disable 不可: role ブロックの直後に注入する
            if !identity_injected && name != "role" {
                push(
                    "identity".into(),
                    format!(
                        "{}\n\n",
                        self.generate_identity_section(profile_name, &blocks, pb)
                    ),
                );
                identity_injected = true;
            }

            if let Some(b) = pb {
                if b.disable.iter().any(|d| d == name) {
                    continue;
                }
            }

            if name == "model-policy" {
                let section = match mode {
                    PromptMode::Master => self.generate_model_policy_section(),
                    PromptMode::Solo => self.generate_solo_model_section(profile_name),
                };
                push(name.clone(), format!("{section}\n"));
                continue;
            }

            if let Some(override_text) = pb.and_then(|b| b.override_blocks.get(name.as_str())) {
                push(
                    piece_name(name, override_text),
                    format!("{}\n", resolve_text_or_file(override_text)),
                );
                continue;
            }

            push(name.clone(), format!("{content}\n"));

            // #1154 の A/B: 立てると手順書の本文を prompt へ差し戻す（変更前の量へ戻る）
            if mode == PromptMode::Master && guide::legacy_restore() {
                for g in guide::restored_at_block(name) {
                    // 差し戻しに参加するのは静的な本文だけ（動的 guide は
                    // 生成と同じ 1 実装の側で戻す。#1477）
                    if let Some(body) = g.static_body() {
                        push(format!("guide:{}", g.topic), format!("\n{body}\n"));
                    }
                }
            }
        }

        // ブロックが role のみ or 空の場合のフォールバック
        if !identity_injected {
            push(
                "identity".into(),
                format!(
                    "{}\n",
                    self.generate_identity_section(profile_name, &blocks, pb)
                ),
            );
        }

        // #1477: 追記（個人環境のルール）は区切り `<!-- tako:on-demand -->` の
        // **手前だけ**を載せ、後ろは索引 1 行に畳んで guide `local-rules` で引く。
        // 予算に収まらない追記へ区切りを入れるのは `migrations` の自動移行
        if let Some(text) = pb.and_then(|b| b.append.as_ref()) {
            let resolved = resolve_text_or_file(text);
            let part = if guide::legacy_1477() {
                // A/B: 分割前 = 全文を prompt へ載せる
                tako_core::prompt_append::Split {
                    always: resolved.as_str(),
                    on_demand: "",
                    marked: false,
                }
            } else {
                tako_core::prompt_append::split(&resolved)
            };
            if !part.always.trim().is_empty() {
                push(piece_name("append", text), format!("{}\n", part.always));
            }
            let index = tako_core::prompt_append::index_text(part.on_demand);
            if !index.is_empty() {
                push(piece_name("append index", text), index);
            }
        }

        out
    }

    /// プロファイルが実際に master へ渡す system prompt の断片（予算の内訳。#1154）。
    ///
    /// `system_prompt` / カスタム `master-system.md` を指定しているプロファイルは
    /// ファイルを丸ごと使うので、内訳もその 1 本になる
    pub fn system_prompt_pieces(&self, profile_name: &str) -> Vec<PromptPiece> {
        self.system_prompt_pieces_on(profile_name, Platform::current())
    }

    /// プラットフォームを明示しての内訳（#1571）。予算の番犬が
    /// **macOS 上から Windows 形を測る**のに使う
    pub fn system_prompt_pieces_on(
        &self,
        profile_name: &str,
        platform: Platform,
    ) -> Vec<PromptPiece> {
        if let Some(text) = self.custom_system_prompt_text_on(platform) {
            return vec![PromptPiece {
                name: "custom system prompt".into(),
                text,
            }];
        }
        self.build_prompt_pieces_on(
            DEFAULT_SYSTEM_PROMPT,
            profile_name,
            PromptMode::Master,
            platform,
        )
    }

    /// worker_agent / worker_agents 設定に基づいて「利用可能な worker エージェント」の
    /// 説明テキストを生成する（model-policy セクションに追記。Issue #120）。
    /// どちらも未設定（= claude のみの従来運用）なら空文字列
    fn generate_worker_agents_section(&self) -> String {
        if self.worker_agent.is_none() && self.worker_agents.is_empty() {
            return String::new();
        }
        let default_agent = self.worker_agent.as_deref().unwrap_or("claude");
        let mut lines = vec![
            "\n### Available Worker Agents\n".to_string(),
            format!(
                "This profile can spawn workers on multiple agent CLIs. \
                 The default agent is **{default_agent}** (used when `agent` is omitted).\n"
            ),
        ];
        for agent in WorkerAgent::ALL {
            let name = agent.as_str();
            let cfg = self.worker_agents.get(name);
            // #2907: 値は `spawn --agent <系統>` と同じ 1 実装の答え（アカウントの既定は worker_agents より
            // 先に効く）。spawn が断る状態（未登録のアカウント）はアカウントを混ぜない解決で並べる
            // （断りの理由は上の Worker Model Policy の値の行が言う）
            let launch = self
                .plan_worker_launch_typed(Some(name), None, None, None)
                .map(|plan| plan.launch)
                .unwrap_or_else(|_| self.resolve_agent_launch(agent, None, None));
            let model = match (launch.model.as_deref(), launch.model_source) {
                (Some(m), LaunchValueSource::ProfilePolicy) => format!("model {m}"),
                (Some(m), _) => format!("model `{m}`"),
                (None, _) if agent == WorkerAgent::Claude => {
                    format!("model {CLAUDE_DEFAULT_LABEL}")
                }
                (None, _) => "model (CLI default)".to_string(),
            };
            let mut extras = Vec::new();
            // ポリシーの段の effort は上の節が言うので、ここは上の段（worker_agents / アカウント）が決めたときだけ
            if let (Some(e), LaunchValueSource::AgentConfig | LaunchValueSource::Account) =
                (launch.effort.as_deref(), launch.effort_source)
            {
                extras.push(format!("effort {e}"));
            }
            let effective_skip = cfg
                .map(|c| c.skip_permissions)
                .unwrap_or_else(|| agent.default_skip_permissions());
            if effective_skip {
                // codex は承認スキップとサンドボックス解除が同一フラグなので、
                // bypass_sandbox が無いと skip_permissions は効かない（#981）。
                // master へ「効かない設定」を効くものとして見せない
                if agent == WorkerAgent::Codex && !self.bypass_sandbox {
                    extras.push(
                        "approval prompts ON (codex skips them only with profile \
                         `bypass_sandbox: true`)"
                            .to_string(),
                    );
                } else {
                    extras.push("skip_permissions".to_string());
                }
            }
            let extras = if extras.is_empty() {
                String::new()
            } else {
                format!(", {}", extras.join(", "))
            };
            lines.push(format!("- `{name}`: {model}{extras}"));
        }
        lines.push(
            "\nPass `agent: \"codex\"` etc. to `tako_orchestrator_spawn` / `tako_orchestrator_run` \
             to pick the agent per task. `model` / `effort` given at spawn time are interpreted \
             in that agent's native vocabulary. codex / agy workers report status via screen \
             heuristics (no `claude agents` signal), so completion detection can take slightly \
             longer than claude workers."
                .to_string(),
        );
        lines.join("\n")
    }

    /// worker_model_policy に基づいて model-policy セクションのテキストを生成する。
    /// judgment 二層（雛形 + ローカル）を末尾に注入する（Issue #292）
    fn generate_model_policy_section(&self) -> String {
        let base = self.generate_model_policy_base();
        let agents = self.generate_worker_agents_section();
        // #1477: 委任の判断材料（プロファイルの delegate_guidance + ledger 由来の
        // 既定 = 合わせて 2.5〜4.4 KB）は起動時の固定費から外し、guide `delegation`
        // で引く。**差し戻しは組み立てと同じこの 1 実装で行う**（guide 側の
        // `restores` から戻すと順序が変わり「移送前の prompt」にならない）
        let judgment = if guide::legacy_1477() {
            ledger::build_judgment_section()
        } else {
            DELEGATION_TRIGGER.to_string()
        };
        format!("{base}{agents}{judgment}")
    }

    /// `TAKO_1477_LEGACY=1` の差し戻し: Delegate の委任方針を model-policy へ戻す
    fn legacy_delegate_guidance_inline(&self) -> String {
        let guidance = self
            .delegate_guidance_text()
            .unwrap_or_else(|| "タスクの複雑さに応じて判断してください。".to_string());
        format!("\n\n### Delegation Guidance\n\n{guidance}")
    }

    /// `delegate_guidance` の本文（`~/` で始まるならファイルとして読む）
    pub(crate) fn delegate_guidance_text(&self) -> Option<String> {
        self.delegate_guidance
            .as_ref()
            .map(|g| resolve_text_or_file(g))
    }

    /// `prompt_blocks.append` の本文（`~/` で始まるならファイルとして読む）。#1477
    pub fn prompt_append_text(&self) -> Option<String> {
        self.prompt_blocks
            .as_ref()?
            .append
            .as_ref()
            .map(|t| resolve_text_or_file(t))
    }

    /// #2907: 値は spawn と同じ 1 実装（[`Self::default_worker_launch`]）の答え。ポリシーの文
    /// （「master と同じ」「fixed」）が値を言えないとき（上の段が決める・master が claude 以外・既定の
    /// worker が claude 以外）は頭の 1 行を「省いた spawn が使う値」へ替え、上の段が決めた欄は同じ行の
    /// 括弧で出どころを言う（行は増やさない）。言えるときは #2907 より前の文とバイト一致
    fn generate_model_policy_base(&self) -> String {
        const SPAWN_DEFAULTS_LEAD: &str =
            "Workers spawned without `model` / `effort` use these values:";
        let worker = self.default_worker_launch();
        let follows = matches!(&worker, Ok(w) if w.follows_policy());
        match self.worker_model_policy {
            WorkerModelPolicy::Inherit => {
                let lead = if follows && self.master_agent_is_claude() {
                    "All workers use the same model and effort as this master session:"
                } else {
                    SPAWN_DEFAULTS_LEAD
                };
                format!(
                    "## Worker Model Policy\n\n\
                     {lead}\n\
                     {}\n\n\
                     When calling `tako_orchestrator_spawn` or `tako_orchestrator_run`, do NOT specify\n\
                     `model` or `effort` — the defaults already match this session's configuration.",
                    worker_value_lines(&worker, "")
                )
            }
            WorkerModelPolicy::Fixed => {
                let lead = if follows {
                    "All workers use a fixed model/effort configuration:"
                } else {
                    SPAWN_DEFAULTS_LEAD
                };
                format!(
                    "## Worker Model Policy\n\n\
                     {lead}\n\
                     {}\n\n\
                     When calling `tako_orchestrator_spawn` or `tako_orchestrator_run`, do NOT specify\n\
                     `model` or `effort` unless the user explicitly requests a different model for a\n\
                     specific task.",
                    worker_value_lines(&worker, "")
                )
            }
            // #1477: プロファイルの `delegate_guidance`（実測で 1.8〜2.0 KB）は
            // ここへ inline しない。判断材料は guide `delegation` が 1 本で返す
            WorkerModelPolicy::Delegate => {
                let legacy = if guide::legacy_1477() {
                    self.legacy_delegate_guidance_inline()
                } else {
                    String::new()
                };
                format!(
                    "## Worker Model Policy\n\n\
                     You decide the model and effort for each worker based on the task content.\n\
                     **Always** specify `model` and `effort` explicitly in `tako_orchestrator_spawn`\n\
                     and `tako_orchestrator_run` calls.\n\n\
                     If you cannot determine the appropriate model, use the default:\n\
                     {}{legacy}",
                    worker_value_lines(&worker, "Default ")
                )
            }
        }
    }

    /// master の自己認識ブロックを生成する（disable 不可、role 直後に注入）
    fn generate_identity_section(
        &self,
        profile_name: &str,
        blocks: &[(String, String)],
        pb: Option<&PromptBlocks>,
    ) -> String {
        // #2907: `tako master` の起動の行と同じ 1 実装（spawn の起動値）の本文。master が claude 以外の
        // ときの非継承（#127）・上の段が決めた欄の出どころ・解決できない理由もそこが言う
        let policy_str = match crate::ReplyNote::worker_policy(self) {
            // delegate は値を持たない。言い方は prompt のほうが長い（#2907 より前のまま）
            crate::ReplyNote::WorkerPolicyDelegate => {
                "delegate（master がタスクごとに判断）".into()
            }
            note => note
                .worker_policy_body_in(tako_core::i18n::Lang::Ja)
                .unwrap_or_default(),
        };

        let profile_path = profile_path(profile_name)
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| "(不明)".into());

        let mut customizations = Vec::new();
        if let Some(b) = pb {
            for d in &b.disable {
                customizations.push(format!("  - disabled: `{d}`"));
            }
            for k in b.override_blocks.keys() {
                customizations.push(format!("  - overridden: `{k}`"));
            }
            if b.prepend.is_some() {
                customizations.push("  - prepend: あり".into());
            }
            if b.append.is_some() {
                customizations.push("  - append: あり".into());
            }
        }
        let customization_summary = if customizations.is_empty() {
            "なし（共通テンプレートをそのまま使用）".into()
        } else {
            format!("\n{}", customizations.join("\n"))
        };

        let all_blocks: Vec<&str> = blocks.iter().map(|(n, _)| n.as_str()).collect();

        // worker のエージェント種別（claude / codex / agy）が設定されていれば明示（#120）
        let agent_line = if self.worker_agent.is_some() || !self.worker_agents.is_empty() {
            let configured: Vec<&str> = self.worker_agents.keys().map(String::as_str).collect();
            format!(
                "\n- **Worker agent**: {}（configured: {}）",
                self.worker_agent.as_deref().unwrap_or("claude"),
                if configured.is_empty() {
                    "-".to_string()
                } else {
                    configured.join(", ")
                }
            )
        } else {
            String::new()
        };

        // master のエージェント種別（設定時のみ明示。Issue #127）
        let master_agent_line = match self.master_agent.as_deref() {
            Some(agent) => format!("\n- **Master agent**: {agent}"),
            None => String::new(),
        };

        let launch_cmd = launch_command("tako master", profile_name);

        // Part 7: 専任マスター — projects 指定があればプロジェクト情報を注入
        let projects_section = if let Some(ref project_keys) = self.projects {
            if project_keys.is_empty() {
                String::new()
            } else {
                let details = self.resolve_project_details();
                // #1477: 案内文は 1 文ずつに絞る（この節はプロジェクト数に比例して
                // 伸びるので、散文のぶんも profile ごとに掛かる）
                let mut section = String::from(
                    "\n\n## Assigned Projects (Dedicated Master)\n\n\
                     You already know the target — skip project resolution (Step 0).\n\n",
                );
                for p in &details {
                    section.push_str(&format!(
                        "- **{}**: `{}` — {}\n",
                        p.key,
                        p.cwd,
                        p.description.as_deref().unwrap_or("(no description)")
                    ));
                }
                section.push_str(
                    "\nFor anything outside these, say this master is dedicated to them and \
                     point at a general-purpose master (`tako master`) or another profile.",
                );
                section
            }
        } else {
            String::new()
        };

        format!(
            "## Session Identity\n\n\
             - **Profile**: `{profile_name}`\n\
             - **Launch command**: `{launch_cmd}`{master_agent_line}\n\
             - **Master model**: {}\n\
             - **Master effort**: {}\n\
             - **Worker model policy**: {policy_str}{agent_line}\n\
             - **Profile config**: `{profile_path}`\n\
             - **Prompt blocks**: {}\n\
             - **Customizations**: {customization_summary}{projects_section}",
            self.master_model_label(),
            self.effort,
            all_blocks.join(", "),
        )
    }

    /// solo 用の system prompt を合成する。
    ///
    /// 断片への分解・プレースホルダ解決・identity の出し方は master と同じ 1 実装を通る
    /// （違いは `PromptMode` だけ。solo は identity を model-policy の位置で出す。#1154）
    pub fn build_solo_system_prompt(&self, profile_name: &str) -> String {
        join_prompt_pieces(&self.solo_system_prompt_pieces(profile_name))
    }

    /// solo の system prompt の断片（予算の内訳。#1154）
    pub fn solo_system_prompt_pieces(&self, profile_name: &str) -> Vec<PromptPiece> {
        self.build_prompt_pieces(SOLO_SYSTEM_PROMPT, profile_name, PromptMode::Solo)
    }

    /// solo 用のモデル情報セクションを生成する
    fn generate_solo_model_section(&self, profile_name: &str) -> String {
        let profile_path = solo_profile_path(profile_name)
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| "(不明)".into());

        // solo でも master_agent 設定が効く（コマンド組み立てを master と共用。Issue #127）
        let agent_line = match self.master_agent.as_deref() {
            Some(agent) => format!("\n- **Agent**: {agent}"),
            None => String::new(),
        };

        let launch_cmd = launch_command("tako solo", profile_name);
        format!(
            "## Session Identity\n\n\
             - **Mode**: solo (direct execution, no orchestration)\n\
             - **Profile**: `{profile_name}`\n\
             - **Launch command**: `{launch_cmd}`{agent_line}\n\
             - **Model**: {}\n\
             - **Effort**: {}\n\
             - **Profile config**: `{profile_path}`",
            self.master_model_label(),
            self.effort,
        )
    }
}

// --- solo プロファイル ---

/// solo 用の新規生成する default プロファイル内容
pub(crate) const SOLO_DEFAULT_PROFILE_YAML: &str = "\
# tako solo のプロファイル設定
# model 未指定 = claude CLI の既定モデルで起動する（プラン非依存・推奨）
effort: high
# codex を使うときサンドボックスと承認を丸ごと外すか（#981。false = 外さない）
bypass_sandbox: false
";

/// solo 用のプロファイルディレクトリ
pub fn solo_profiles_dir() -> Option<PathBuf> {
    config_dir().map(|d| d.join("solo-profiles"))
}

/// solo 用にデフォルトのディレクトリとプロファイルを生成する
pub fn ensure_solo_defaults() -> Result<PathBuf, String> {
    ensure_solo_defaults_typed().map_err(ConfigError::into_ja)
}

/// [`ensure_solo_defaults`] の型の口
pub fn ensure_solo_defaults_typed() -> Result<PathBuf, ConfigError> {
    let root = config_dir().ok_or(ConfigError::HomeUnresolved)?;
    seed_defaults_at(&root)?;
    seed_solo_defaults_at(&root)
}

/// [`ensure_solo_defaults_typed`] の solo の段（置き場を引数で受ける。[`seed_defaults_at`] と同じ理由 = #3099）
fn seed_solo_defaults_at(root: &Path) -> Result<PathBuf, ConfigError> {
    let dir = root.join("solo-profiles");
    std::fs::create_dir_all(&dir).map_err(|e| ConfigError::CreateDir(e.to_string()))?;
    let default_profile = dir.join("default.yaml");
    if !default_profile.is_file() {
        std::fs::write(&default_profile, SOLO_DEFAULT_PROFILE_YAML)
            .map_err(|e| ConfigError::WriteDefaultProfile(e.to_string()))?;
    }
    Ok(dir)
}

/// solo 用のプロファイルパスを返す
fn solo_profile_path(name: &str) -> Result<PathBuf, ConfigError> {
    solo_profiles_dir()
        .map(|d| d.join(format!("{name}.yaml")))
        .ok_or(ConfigError::HomeUnresolved)
}

/// solo 用のプロファイルを読み込む
pub fn load_solo_profile(name: &str) -> Result<Profile, String> {
    load_solo_profile_typed(name).map_err(ConfigError::into_ja)
}

/// [`load_solo_profile`] の型の口（`tako solo` の起動の流れが表示言語で組む。#2365）
pub fn load_solo_profile_typed(name: &str) -> Result<Profile, ConfigError> {
    let path = solo_profile_path(name)?;
    if !path.is_file() {
        return Err(ConfigError::ProfileNotFound {
            kind: Some(ProfileKind::Solo),
            name: name.to_string(),
            path: path.display().to_string(),
        });
    }
    read_profile_file(&path)
}

/// プロファイルの YAML を読む（読めない・解釈できないときの断りは型で返す。#2365）
fn read_profile_file(path: &Path) -> Result<Profile, ConfigError> {
    let content = std::fs::read_to_string(path).map_err(|e| ConfigError::Read {
        file: ConfigFile::Profile,
        error: e.to_string(),
    })?;
    serde_yaml::from_str(&content).map_err(|e| ConfigError::Parse {
        file: ConfigFile::Profile,
        reason: tako_core::load_issue::YamlReason::of(&e, &content),
    })
}

/// プロファイルを YAML で書き出す（アトミック書き込み + 世代バックアップ。#169）
fn write_profile_file(path: &Path, profile: &Profile) -> Result<(), ConfigError> {
    #[cfg(test)]
    assert_shared_profiles_write_alone(path);
    let content =
        serde_yaml::to_string(profile).map_err(|e| ConfigError::Serialize(e.to_string()))?;
    Ok(crate::config_io::atomic_write_with_backup_typed(
        path, &content,
    )?)
}

/// パス指定のロック付き read-modify-write（#169）。不在は default から始め、
/// パースに失敗した既存ファイルは default に丸めず Err で中断する（丸めて save すると設定が消える）
fn mutate_profile_at<R>(
    path: &Path,
    f: impl FnOnce(&mut Profile) -> R,
) -> Result<(PathBuf, R), ConfigError> {
    // 錠のファイル（`<name>.yaml.lock`）も置き場へ作るので、錠より先に見る（#3099）
    #[cfg(test)]
    assert_shared_profiles_write_alone(path);
    let _lock = crate::config_io::lock_exclusive_typed(path)?;
    let mut profile = Profile::load_from_or_default_typed(path)?;
    let result = f(&mut profile);
    write_profile_file(path, &profile)?;
    Ok((path.to_path_buf(), result))
}

/// solo 用のデフォルトプロファイルを返す（master より effort が低い）
pub fn solo_default_profile() -> Profile {
    Profile {
        effort: SOLO_DEFAULT_EFFORT.into(),
        ..Default::default()
    }
}

/// master として利用可能なエージェント種別の検証（Issue #127）。
///
/// agy が master 非対応なのは **system prompt の注入手段が無い**から（`agy --help`
/// 実測 1.1.27）。**併記していた「ペイン毎接続情報を子プロセスへ引き継げない」は
/// 実測で否定された**（#979 / #986: agy は親環境をそのまま MCP 子へ渡す = 実測で
/// `TAKO_*` が 15 個届く）。#986 で `caller_pane` の pid 祖先辿りも入ったので、
/// 残る障害は system prompt だけ（#987）
pub fn validate_master_agent(name: &str) -> Result<WorkerAgent, String> {
    validate_master_agent_typed(name).map_err(ConfigError::into_ja)
}

/// [`validate_master_agent`] の型の口（断りを表示言語で返す dispatch が使う。#2365）
pub fn validate_master_agent_typed(name: &str) -> Result<WorkerAgent, ConfigError> {
    let agent = WorkerAgent::parse_typed(name)?;
    match agent {
        WorkerAgent::Claude | WorkerAgent::Codex => Ok(agent),
        WorkerAgent::Agy => Err(ConfigError::MasterAgentUnsupported(agent)),
    }
}

/// master 起動用のコマンドを組み立てる（master_agent 対応。Issue #127）。
/// claude の出力は従来の claude 固定実装と同一文字列（完全後方互換）。
/// profile.model が None の場合は `--model` を付けずその CLI の既定に委ねる。
/// `tako_bin` は codex の MCP stdio ブリッジ（`<tako_bin> mcp serve`）の起動パス。
/// この口は起動の行で claude へ tako の MCP を渡さない（#2912 の前の形 = テストの比べる相手）。
/// 本番の起動は [`build_master_cmd_typed`] へ `worker_mcp::ready_tako_launch_config` の答えを渡す
pub fn build_master_cmd(
    role_env: &str,
    profile: &Profile,
    prompt_path: &Path,
    tako_bin: &str,
) -> Result<String, String> {
    build_master_cmd_typed(role_env, profile, prompt_path, tako_bin, None)
        .map_err(ConfigError::into_ja)
}

/// [`build_master_cmd`] の型の口（引き継ぎの後任を立てる dispatch が使う。#2365）。
///
/// `claude_mcp_config` は起動の行で claude へ渡す tako の MCP の設定ファイル（#2912。
/// `worker_mcp::ready_tako_launch_config` が書けたものだけ。`None` は付けない = 設定 dir の登録に頼る）
pub fn build_master_cmd_typed(
    role_env: &str,
    profile: &Profile,
    prompt_path: &Path,
    tako_bin: &str,
    claude_mcp_config: Option<&str>,
) -> Result<String, ConfigError> {
    build_master_cmd_in_typed(
        role_env,
        profile,
        prompt_path,
        tako_bin,
        claude_mcp_config,
        crate::launch_cmd::launch_dialect(),
    )
}

/// 方言を明示して組み立てる（#867。macOS 上から PowerShell 側の出力を検証するため）
pub fn build_master_cmd_in(
    role_env: &str,
    profile: &Profile,
    prompt_path: &Path,
    tako_bin: &str,
    dialect: crate::launch_cmd::ShellDialect,
) -> Result<String, String> {
    build_master_cmd_in_typed(role_env, profile, prompt_path, tako_bin, None, dialect)
        .map_err(ConfigError::into_ja)
}

/// [`build_master_cmd_in`] の型の口
pub fn build_master_cmd_in_typed(
    role_env: &str,
    profile: &Profile,
    prompt_path: &Path,
    tako_bin: &str,
    claude_mcp_config: Option<&str>,
    dialect: crate::launch_cmd::ShellDialect,
) -> Result<String, ConfigError> {
    // env 検証（内部変数の上書きを拒否。Issue #500）
    profile.validate_env_typed()?;
    // env 計画をコマンド先頭で注入する。direnv より後勝ちで上書き / 解除する。
    // master_account があれば worker と同じ規則でアカウントの config dir を反映する
    // （未登録アカウントはここで Err = 起動前に落ちる。Issue #547）
    let plan = profile.resolved_env_plan_for_master_typed()?;
    build_master_cmd_with_plan_in_typed(
        role_env,
        profile,
        &plan,
        prompt_path,
        tako_bin,
        claude_mcp_config,
        dialect,
    )
}

/// env 計画を呼び出し側が決めて組み立てる（#1967）。
///
/// 会話の再開（`resume_launch`）は、アカウントの config dir を**会話の記録がある場所**へ
/// 寄せた計画で同じコマンドを組む（記録の無い dir で resume すると `No conversation found`）。
/// それ以外は [`build_master_cmd_in`] と 1 バイトも変わらない（同じ本体を通る）
pub fn build_master_cmd_with_plan_in(
    role_env: &str,
    profile: &Profile,
    plan: &EnvPlan,
    prompt_path: &Path,
    tako_bin: &str,
    dialect: crate::launch_cmd::ShellDialect,
) -> Result<String, String> {
    build_master_cmd_with_plan_in_typed(
        role_env,
        profile,
        plan,
        prompt_path,
        tako_bin,
        None,
        dialect,
    )
    .map_err(ConfigError::into_ja)
}

/// [`build_master_cmd_with_plan_in`] の型の口（会話の再開の断りを表示言語で返す dispatch が使う。#2365）
pub fn build_master_cmd_with_plan_in_typed(
    role_env: &str,
    profile: &Profile,
    plan: &EnvPlan,
    prompt_path: &Path,
    tako_bin: &str,
    claude_mcp_config: Option<&str>,
    dialect: crate::launch_cmd::ShellDialect,
) -> Result<String, ConfigError> {
    use crate::launch_cmd as lc;
    profile.validate_env_typed()?;
    let agent = profile.resolve_master_agent_typed()?;
    // Remote Control（#1068）は claude だけ・opt-in だけ・適格なときだけ。
    // 判定材料は「起動先が実際に見る env」なので plan を反映した後で集める
    let remote_control = remote_control_decision(profile, agent, plan);
    let mut cmd = String::new();
    for k in &plan.unsets {
        cmd.push_str(&lc::unset_prefix(dialect, k));
    }
    for (k, v) in &plan.exports {
        cmd.push_str(&lc::export_prefix(dialect, k, v));
    }
    // role は「続くエージェントへ引き継ぐ」前置き。PowerShell にインライン前置きの
    // 構文は無いので代入 + `;` になる（#867 の主症状）
    cmd.push_str(&lc::inline_env_prefix(
        dialect,
        "TAKO_ORCHESTRATOR_ROLE",
        &lc::quote_always(dialect, role_env),
    ));
    cmd.push_str(agent.as_str());
    match agent {
        WorkerAgent::Claude => {
            if let Some(model) = profile.model.as_deref() {
                cmd.push_str(&format!(" --model {}", lc::quote_always(dialect, model)));
            }
            cmd.push_str(&format!(" --effort {}", profile.effort));
            cmd.push_str(&format!(
                " --append-system-prompt-file {}",
                lc::quote_always(dialect, &prompt_path.display().to_string())
            ));
            // tako の MCP を起動の行で渡す（#2912。worker と同じ `--mcp-config=<path>` の 1 語）。
            // master_account の設定 dir（#504 / #547）に登録が無くても tako のツールを持つ
            if let Some(path) = claude_mcp_config {
                cmd.push(' ');
                cmd.push_str(&lc::quote_always(dialect, &format!("--mcp-config={path}")));
            }
            // Remote Control（#1068）。opt-in が無ければ 1 バイトも変わらない
            if let Some(flag) = remote_control.flag {
                cmd.push(' ');
                cmd.push_str(flag);
            }
        }
        WorkerAgent::Codex => {
            if let Some(model) = profile.model.as_deref() {
                cmd.push_str(&format!(" --model {}", lc::quote(dialect, model)));
            }
            // codex 0.144 の effort は none/minimal/low/medium/high/xhigh/max/ultra
            // （バイナリの enum で確認）。ネイティブ表記をそのまま渡す（worker と同じ思想）
            cmd.push_str(&format!(
                " -c model_reasoning_effort={}",
                lc::quote(dialect, &profile.effort)
            ));
            // MCP ツール呼び出し・コマンド実行の承認をスキップ（#132）。
            // `-a never` はコマンド承認のみでMCPツール承認はバイパスしない（実測）。
            // `--dangerously-bypass-approvals-and-sandbox` は両方バイパスする。
            // **明示 opt-in が無いと付けない**（#981。既定で codex のサンドボックスを
            // 外すのは claude master と非対称で、外部ユーザーには危険な既定だった）
            if profile.bypass_sandbox || legacy_unconditional_bypass() {
                cmd.push_str(" --dangerously-bypass-approvals-and-sandbox");
            }
            // MCP 接続は起動時の -c 一時注入（~/.codex/config.toml を汚さず、
            // tako 外で起動した codex にツールを公開しない = FR-2.3.2 と同方針）。
            // **worker / git resolve と同じ 1 実装**を通す（#986。片方だけ直る形を作らない）
            cmd.push_str(&agent::codex_mcp_args(tako_bin, dialect));
            // system prompt は developer_instructions（developer ロールメッセージとして
            // モデル可視プロンプトへ注入されることを codex debug prompt-input で実証済み）。
            // `"$( … )"` はダブルクォート内の部分式展開なので、ファイル内容の $ / " / '
            // はシェルに再解釈されない。読み方はシェルの方言で変わる（#867: PowerShell に
            // cat は無く Get-Content -Raw）
            cmd.push_str(&format!(
                " -c developer_instructions={}",
                lc::file_contents_expr(dialect, &prompt_path.display().to_string())
            ));
        }
        // resolve_master_agent が拒否する（master 非対応）
        WorkerAgent::Agy => unreachable!("agy は resolve_master_agent で拒否される"),
    }
    Ok(cmd)
}

/// Remote Control（#1068）を付けるかどうかの決定。
///
/// **判定を 1 箇所に集める**ので、起動コマンドの組み立てと「画面に出す 1 行」と
/// CLI / MCP の応答が同じ答えを返す（食い違うと「有効なのに見えない」の切り分けが
/// できなくなる）。`plan` は起動時に注入される env 計画で、
/// 起動先プロセスが実際に見る env を再現するために要る。
///
/// `TAKO_1068_LEGACY=1` のときは opt-in を無視して常に付けない（A/B の逃げ道）
pub fn remote_control_decision(
    profile: &Profile,
    agent: WorkerAgent,
    plan: &EnvPlan,
) -> crate::claude_remote::RemoteControlDecision {
    if crate::claude_remote::legacy_never_remote_control() {
        return crate::claude_remote::RemoteControlDecision::off();
    }
    let facts = crate::claude_remote::collect_facts(agent.as_str(), plan);
    crate::claude_remote::decide(profile.remote_control_enabled(), &facts)
}

/// master / solo 起動での決定（env 計画とエージェント種別を自分で解決する版）。
/// `tako master` / `tako solo` が起動前の 1 行を出すために使う
pub fn master_remote_control_decision(
    profile: &Profile,
) -> Result<crate::claude_remote::RemoteControlDecision, String> {
    master_remote_control_decision_typed(profile).map_err(ConfigError::into_ja)
}

/// [`master_remote_control_decision`] の型の口（`master_launch::plan` が表示言語で組む。#2365）
pub fn master_remote_control_decision_typed(
    profile: &Profile,
) -> Result<crate::claude_remote::RemoteControlDecision, ConfigError> {
    let agent = profile.resolve_master_agent_typed()?;
    let plan = profile.resolved_env_plan_for_master_typed()?;
    Ok(remote_control_decision(profile, agent, &plan))
}

/// worker 起動用のコマンドを組み立てる（エージェント種別対応は
/// `agent::build_worker_cmd`。ここは claude 用の互換ラッパー）。
/// model が None の場合は `--model` を付けず claude CLI の既定に委ねる
pub fn build_worker_claude_cmd(role: &str, model: Option<&str>, effort: &str) -> String {
    build_worker_claude_cmd_in(role, model, effort, crate::launch_cmd::launch_dialect())
}

/// 構文を明示して組み立てる（#867。macOS 上から PowerShell 側の出力を検証するため）
pub fn build_worker_claude_cmd_in(
    role: &str,
    model: Option<&str>,
    effort: &str,
    syntax: crate::launch_cmd::ShellDialect,
) -> String {
    agent::build_worker_cmd_in(
        &agent::WorkerLaunch {
            agent: WorkerAgent::Claude,
            role,
            model,
            effort: Some(effort),
            ..Default::default()
        },
        syntax,
    )
}

/// #981 の A/B 用の env。`TAKO_981_LEGACY=1` で **同一バイナリのまま**
/// 「codex には常に `--dangerously-bypass-approvals-and-sandbox` を付ける」旧挙動へ戻す
/// （検証で修正前後を比べるためだけの逃げ道。既定は無効）
pub fn legacy_unconditional_bypass() -> bool {
    std::env::var("TAKO_981_LEGACY")
        .map(|v| v == "1")
        .unwrap_or(false)
}

/// codex 系 master / solo の起動時に「サンドボックスが今どうなっているか」を出す 1 行
/// （Issue #981 の受け入れ条件 3）。**外れているときも外れていないときも出す**
/// ので、承認プロンプトで止まったときに理由が画面に残る（無言の詰まりを作らない）
pub fn sandbox_bypass_line(enabled: bool) -> Note {
    if enabled {
        Note::new(
            "サンドボックス: 解除（--dangerously-bypass-approvals-and-sandbox。承認プロンプトと codex のサンドボックスが両方無効です）",
            "Sandbox: disabled (--dangerously-bypass-approvals-and-sandbox: both approval prompts and the codex sandbox are off)",
        )
    } else {
        Note::new(
            "サンドボックス: codex の既定のまま（コマンド実行に承認プロンプトが出ます）",
            "Sandbox: codex defaults kept (commands will ask for approval)",
        )
    }
}

/// `sandbox_bypass_line(false)` に添える「外し方」の案内コマンド。
/// 引数は最簡形（既定値で済む引数を付けない。#322）
pub fn sandbox_bypass_hint_command(profile_name: &str) -> String {
    format!("tako orchestrator profiles set {profile_name} --bypass-sandbox true")
}

/// `[1m]` 警告の解除の手段 = 警告が名指すモデルを決めた段（#2918）。
///
/// 段ごとに効く解除が違う。#2918 より前は出どころに関係なく master の `--clear-model` を案内して
/// いたので、worker の `[1m]`（ポリシーの段・`worker_agents.claude.model`・アカウントの既定）は
/// 案内どおりに打っても消えなかった（master の model だけが外れた）。コマンドは
/// [`Self::command`] の 1 か所で組む（最簡形。#322）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OneMClear {
    /// プロファイル本人の `model`（master / solo）: `profiles set <名前> [--solo] --clear-model`
    Model { profile: String, kind: ProfileKind },
    /// worker のポリシーの段（fixed の `worker_model`）: `profiles set <名前> --clear-worker-model`
    WorkerModel { profile: String },
    /// `worker_agents.<agent>.model`: `profiles set <名前> --agent <agent> --clear-agent-model`
    AgentModel { profile: String, agent: WorkerAgent },
    /// アカウントの `default_model`。プロファイルの欄では外せない（spawn はアカウントの既定を先に見る）
    /// ので、アカウントを `default_model` 抜きで登録し直す（`accounts add` は丸ごと置き換える）。
    /// `keep` は残す欄（読めなかったら `None` = コマンドを組まずに確かめ方を案内する）
    AccountModel {
        account: String,
        keep: Option<AccountKeep>,
    },
}

/// [`OneMClear::AccountModel`] で登録し直すときに残すアカウントの欄（`default_model` 以外の全部）。
/// accounts.yaml に書いてあるままの値（`~` を展開しない = 登録し直しても書いてある形が変わらない）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountKeep {
    pub config_dir: Option<String>,
    pub inherit: bool,
    pub description: Option<String>,
    pub default_effort: Option<String>,
}

impl OneMClear {
    /// アカウント `name` の `default_model` を外す手段（accounts.yaml から残す欄を読む）
    pub fn account(name: &str) -> Self {
        let keep = AccountsConfig::load_typed()
            .ok()
            .and_then(|config| config.accounts.get(name).cloned())
            .map(|entry| AccountKeep {
                config_dir: entry.config_dir,
                inherit: entry.inherit,
                description: entry.description,
                default_effort: entry.default_effort,
            });
        Self::AccountModel {
            account: name.to_string(),
            keep,
        }
    }

    /// 解除のコマンド（そのまま打てる形。既定値で済む引数を付けない = #322）。
    /// `None` = 組めない（アカウントの欄が読めない）。値は `dialect` の規則で必要なときだけ引用する
    /// （プロファイル名・系統名は検証済みの文字だけなので引用しない）
    pub fn command(
        &self,
        dialect: tako_core::platform::shell_dialect::ShellDialect,
    ) -> Option<String> {
        let q = |s: &str| dialect.quote_fragment(s);
        match self {
            Self::Model { profile, kind } => {
                let solo = if *kind == ProfileKind::Solo {
                    " --solo"
                } else {
                    ""
                };
                Some(format!(
                    "tako orchestrator profiles set {profile}{solo} --clear-model"
                ))
            }
            Self::WorkerModel { profile } => Some(format!(
                "tako orchestrator profiles set {profile} --clear-worker-model"
            )),
            Self::AgentModel { profile, agent } => Some(format!(
                "tako orchestrator profiles set {profile} --agent {} --clear-agent-model",
                agent.as_str()
            )),
            Self::AccountModel { account, keep } => {
                let keep = keep.as_ref()?;
                let mut cmd = format!("tako orchestrator accounts add {}", q(account));
                // `accounts add` は config_dir か inherit のどちらかが要る（#512）
                match (&keep.config_dir, keep.inherit) {
                    (Some(dir), false) => cmd.push_str(&format!(" --config-dir {}", q(dir))),
                    _ => cmd.push_str(" --inherit"),
                }
                if let Some(d) = &keep.description {
                    cmd.push_str(&format!(" --description {}", q(d)));
                }
                if let Some(e) = &keep.default_effort {
                    cmd.push_str(&format!(" --default-effort {}", q(e)));
                }
                Some(cmd)
            }
        }
    }
}

/// 1M コンテキスト版モデル（`[1m]` サフィックス）への警告（型）。
/// プロファイルへの明示 opt-in は尊重して起動は継続するため、警告のみ（Issue #27）。
/// `profile_warnings`（応答の `warnings`）が使い、呼び手が表示言語で組む（#2365）。
/// `clear` は解除の手段 = モデルを決めた段（#2918）
pub fn one_m_model_note(model: &str, source: &str, clear: OneMClear) -> Option<crate::ReplyNote> {
    model
        .contains("[1m]")
        .then(|| crate::ReplyNote::OneMModelWarning {
            source: source.to_string(),
            model: model.to_string(),
            clear: Box::new(clear),
        })
}

/// プロファイル本人の `model` の `[1m]` 警告（#2925）。
///
/// [`profile_warnings`]（`profiles list` / `show` / `set` の `warnings`）と `tako master` / `tako solo` の
/// 起動の警告がこれ 1 つを呼ぶ。見出しの語は `kind` の [`ProfileKind::as_str`]（master / solo）から取り、
/// 呼び手ごとに語を書かない。#2925 より前は `profile_warnings` が `kind` にかかわらず "master" を渡し、
/// solo のプロファイルの `profiles show --solo` だけ「master のモデル」と言っていた（`tako solo` の起動は solo）。
///
/// claude 以外の master / solo の model は claude 表記でないため見ない（#127）。
/// 解除はプロファイル本人の model（solo のプロファイルは `--solo` で指す。#2918）
pub fn profile_one_m_model_note(
    profile: &Profile,
    name: &str,
    kind: ProfileKind,
) -> Option<crate::ReplyNote> {
    if !profile.master_agent_is_claude() {
        return None;
    }
    let model = profile.model.as_deref()?;
    one_m_model_note(
        model,
        kind.as_str(),
        OneMClear::Model {
            profile: name.to_string(),
            kind,
        },
    )
}

/// 既定の worker（spawn が agent / model / effort / account を省いて立てたとき）の `[1m]` 警告（#2915）。
///
/// `tako master` の起動の警告と [`profile_warnings`]（`profiles list` / `show` / `set` の `warnings`）が
/// これ 1 つを呼ぶ。model は spawn と同じ 1 実装 [`Profile::default_worker_launch`] の答え。ポリシーの段
/// だけの [`Profile::resolve_worker_model`] を見ていたので、上の段（アカウントの `default_model`・
/// `worker_agents.claude.model`）が `[1m]` を決めても黙り、ポリシーの段だけ `[1m]` で spawn は別の
/// モデルを使うときに鳴っていた（#2915）。
///
/// - `[1m]` は claude の語彙なので、既定の worker が claude の語彙を受け取る系統のときだけ見る
///   （#1013 のマトリクス。codex / agy の model 名には当てない）
/// - spawn が断る状態（未登録のアカウント）は `[1m]` で起動しないので言わない（断りは
///   `ProfileAccountUnregistered` と起動の行の `WorkerPolicyUnresolved` が言う。#2907）
/// - master の警告と同じモデルなら master の分だけ（inherit で同一のとき二重に言わない。#27）
///
/// 解除の案内は model を決めた段から組む（#2918。`name` はプロファイル名 = 案内のコマンドに入る）:
/// アカウントの既定 → そのアカウントを登録し直す・`worker_agents.<agent>.model` →
/// `--agent <agent> --clear-agent-model`・それ以外（ポリシーの段 = fixed の `worker_model`。inherit /
/// delegate の model は master と同じなので上で master の分に寄る）→ `--clear-worker-model`
pub fn worker_one_m_model_note(profile: &Profile, name: &str) -> Option<crate::ReplyNote> {
    let worker = profile.default_worker_launch().ok()?;
    if !inherits_claude_vocabulary_defaults(worker.agent) {
        return None;
    }
    let model = worker.model_value.as_deref()?;
    let master_warned = profile.master_agent_is_claude() && profile.model.as_deref() == Some(model);
    if master_warned {
        return None;
    }
    let clear = match &worker.model_origin {
        Some(WorkerValueOrigin::Account(account)) => OneMClear::account(account),
        Some(WorkerValueOrigin::AgentConfig(agent)) => OneMClear::AgentModel {
            profile: name.to_string(),
            agent: *agent,
        },
        None => OneMClear::WorkerModel {
            profile: name.to_string(),
        },
    };
    one_m_model_note(model, "worker", clear)
}

// --- system prompt の組み立て（Issue #1154）---
//
// 予算の内訳を「生成とは別に数え直す」実装にすると必ずずれるので、
// 組み立てを断片の列にして、連結したものが prompt・断片のバイト数が内訳になる形にした

/// 組み立ての対象（identity の出し方と model-policy の中身が違う）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptMode {
    /// `tako master`
    Master,
    /// `tako solo`（identity は model-policy ブロックの位置で出る）
    Solo,
}

/// system prompt を組み立てる断片 1 個
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptPiece {
    /// 内訳の見出し（ブロック名 / `prepend` / `append` / `identity` /
    /// `guide:<topic>`。`~/` 指定で外部ファイルを読んだ断片はファイル名を添える）
    pub name: String,
    /// プレースホルダ解決済みの本文（末尾の改行まで含む）
    pub text: String,
}

impl PromptPiece {
    pub fn bytes(&self) -> usize {
        self.text.len()
    }
}

/// 断片を連結して system prompt にする（**末尾の空白の落とし方まで従来と同じ**）
pub fn join_prompt_pieces(pieces: &[PromptPiece]) -> String {
    let mut s = String::new();
    for p in pieces {
        s.push_str(&p.text);
    }
    s.trim_end().to_string()
}

/// 内訳の見出し。`~/` 指定で外部ファイルを読んでいるならファイル名を添える
/// （`append (local-rules.md)` のように、どの追記が重いのかが `proposals` で分かる。
/// **フルパスは出さない** = 応答に個人のホームパスを混ぜない。#927）
fn piece_name(base: &str, source: &str) -> String {
    if !source.starts_with("~/") {
        return base.to_string();
    }
    match std::path::Path::new(source)
        .file_name()
        .and_then(|n| n.to_str())
    {
        Some(name) => format!("{base} ({name})"),
        None => base.to_string(),
    }
}

/// `<!-- block: name -->` マーカーで区切られたブロックをパースする
fn parse_prompt_blocks(text: &str) -> Vec<(String, String)> {
    let mut blocks = Vec::new();
    let mut current_name: Option<String> = None;
    let mut current_content = String::new();

    for line in text.lines() {
        if let Some(name) = line
            .trim()
            .strip_prefix("<!-- block: ")
            .and_then(|s| s.strip_suffix(" -->"))
        {
            if let Some(prev_name) = current_name.take() {
                blocks.push((prev_name, current_content.trim_end().to_string()));
            }
            current_name = Some(name.to_string());
            current_content = String::new();
        } else {
            current_content.push_str(line);
            current_content.push('\n');
        }
    }
    if let Some(name) = current_name {
        blocks.push((name, current_content.trim_end().to_string()));
    }
    blocks
}

/// テキストが `~/` で始まる場合はファイルとして読み込み、それ以外はそのまま返す
fn resolve_text_or_file(text: &str) -> String {
    if text.starts_with("~/") {
        let expanded = expand_tilde(text);
        std::fs::read_to_string(&expanded).unwrap_or_else(|_| text.to_string())
    } else {
        text.to_string()
    }
}

/// プロファイルのファイルパスを返す
fn profile_path(name: &str) -> Result<PathBuf, ConfigError> {
    profiles_dir()
        .map(|d| d.join(format!("{name}.yaml")))
        .ok_or(ConfigError::HomeUnresolved)
}

/// 利用可能なプロファイル名の一覧を返す
pub fn list_profiles() -> Result<Vec<String>, String> {
    list_profiles_of(ProfileKind::Master)
}

// --- プロファイル種別（master / solo。Issue #721）---
//
// `tako master` は profiles/、`tako solo` は solo-profiles/ を読む。両者はスキーマが
// 同一（Profile 構造体を共用）でディレクトリだけが違うので、種別を型にして
// パス解決・一覧・CRUD を 1 本にまとめる。GUI・CLI・MCP はこの API だけを通る

/// プロファイルの種別。保存先ディレクトリだけが違い、スキーマは共通
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProfileKind {
    /// `tako master` 用（profiles/）
    #[default]
    Master,
    /// `tako solo` 用（solo-profiles/）
    Solo,
}

impl ProfileKind {
    /// CLI / MCP / IPC で受け取る文字列表現（正本）
    pub const VALUES: &[&str] = &["master", "solo"];

    pub fn parse(s: &str) -> Result<Self, String> {
        Self::parse_typed(s).map_err(ConfigError::into_ja)
    }

    /// [`Self::parse`] の型の口（断りを表示言語で返す dispatch が使う。#2365）
    pub fn parse_typed(s: &str) -> Result<Self, ConfigError> {
        match s {
            "master" => Ok(Self::Master),
            "solo" => Ok(Self::Solo),
            other => Err(ConfigError::InvalidKind(other.to_string())),
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Master => "master",
            Self::Solo => "solo",
        }
    }

    /// 保存先ディレクトリ
    pub fn dir(&self) -> Option<PathBuf> {
        match self {
            Self::Master => profiles_dir(),
            Self::Solo => solo_profiles_dir(),
        }
    }

    /// このプロファイルを使う起動コマンド（`tako master` / `tako solo`）
    pub fn launch_bin(&self) -> &'static str {
        match self {
            Self::Master => "tako master",
            Self::Solo => "tako solo",
        }
    }

    /// 種別ごとの既定プロファイル（solo は effort が低い）
    pub fn default_profile(&self) -> Profile {
        match self {
            Self::Master => Profile::default(),
            Self::Solo => solo_default_profile(),
        }
    }

    /// ディレクトリとデフォルトプロファイルを用意する
    pub fn ensure_defaults(&self) -> Result<PathBuf, String> {
        self.ensure_defaults_typed().map_err(ConfigError::into_ja)
    }

    /// [`Self::ensure_defaults`] の型の口
    pub fn ensure_defaults_typed(&self) -> Result<PathBuf, ConfigError> {
        match self {
            Self::Master => ensure_defaults_typed()
                .and_then(|_| profiles_dir().ok_or(ConfigError::HomeUnresolved)),
            Self::Solo => ensure_solo_defaults_typed(),
        }
    }

    /// このプロファイル種別の `<name>.yaml`（名前の検証つき）。
    /// #1453 の自動生成も同じ解決を通すので公開する
    pub fn path(&self, name: &str) -> Result<PathBuf, String> {
        self.path_typed(name).map_err(ConfigError::into_ja)
    }

    /// [`Self::path`] の型の口
    pub fn path_typed(&self, name: &str) -> Result<PathBuf, ConfigError> {
        validate_profile_name_typed(name)?;
        self.dir()
            .map(|d| d.join(format!("{name}.yaml")))
            .ok_or(ConfigError::HomeUnresolved)
    }
}

/// プロファイル名の検証。ファイル名にもシェルコマンド（`tako master -<name>`）にも
/// 入るので、パス区切り・空白・記号を弾いて英数と `-` `_` `.` だけを許す。
/// 先頭の `.` は隠しファイル・親ディレクトリ参照（`..`）になるため拒否し、
/// 先頭の `-` は `tako master --x` としてオプション扱いされるため拒否する
pub fn validate_profile_name(name: &str) -> Result<(), String> {
    validate_profile_name_typed(name).map_err(ConfigError::into_ja)
}

/// [`validate_profile_name`] の型の口
pub fn validate_profile_name_typed(name: &str) -> Result<(), ConfigError> {
    if name.is_empty() {
        return Err(ConfigError::ProfileNameEmpty);
    }
    if name.starts_with('.') {
        return Err(ConfigError::ProfileNameLeadingDot(name.to_string()));
    }
    if name.starts_with('-') {
        return Err(ConfigError::ProfileNameLeadingDash(name.to_string()));
    }
    if let Some(bad) = name
        .chars()
        .find(|c| !(c.is_ascii_alphanumeric() || *c == '-' || *c == '_' || *c == '.'))
    {
        return Err(ConfigError::ProfileNameBadChar(bad));
    }
    Ok(())
}

/// 指定種別の利用可能なプロファイル名の一覧を返す
pub fn list_profiles_of(kind: ProfileKind) -> Result<Vec<String>, String> {
    list_profiles_of_typed(kind).map_err(ConfigError::into_ja)
}

/// [`list_profiles_of`] の型の口
pub fn list_profiles_of_typed(kind: ProfileKind) -> Result<Vec<String>, ConfigError> {
    let dir = match kind.dir() {
        Some(d) if d.is_dir() => d,
        _ => return Ok(vec![]),
    };
    let mut names = Vec::new();
    let entries = std::fs::read_dir(&dir).map_err(|e| ConfigError::ListProfiles(e.to_string()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("yaml") {
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                names.push(stem.to_string());
            }
        }
    }
    names.sort();
    Ok(names)
}

/// 指定種別のプロファイルを読み込む（不在・パース失敗は Err）
pub fn load_profile_of(kind: ProfileKind, name: &str) -> Result<Profile, String> {
    load_profile_of_typed(kind, name).map_err(ConfigError::into_ja)
}

/// [`load_profile_of`] の型の口（断りを表示言語で返す dispatch が使う。#2365）
pub fn load_profile_of_typed(kind: ProfileKind, name: &str) -> Result<Profile, ConfigError> {
    let path = kind.path_typed(name)?;
    if !path.is_file() {
        return Err(ConfigError::ProfileNotFound {
            kind: Some(kind),
            name: name.to_string(),
            path: path.display().to_string(),
        });
    }
    read_profile_file(&path)
}

/// 指定種別のプロファイルのロック付き read-modify-write（#169）。
/// パース失敗した既存ファイルは default に丸めず Err で中断する（設定消失を防ぐ）
pub fn mutate_profile_of<R>(
    kind: ProfileKind,
    name: &str,
    f: impl FnOnce(&mut Profile) -> R,
) -> Result<(PathBuf, R), String> {
    mutate_profile_of_typed(kind, name, f).map_err(ConfigError::into_ja)
}

/// [`mutate_profile_of`] の型の口
pub fn mutate_profile_of_typed<R>(
    kind: ProfileKind,
    name: &str,
    f: impl FnOnce(&mut Profile) -> R,
) -> Result<(PathBuf, R), ConfigError> {
    let path = kind.path_typed(name)?;
    mutate_profile_at(&path, f)
}

/// プロファイルを新規作成する（既存があれば Err = 誤上書きを防ぐ）。
/// `base` 省略時は種別の既定値から始める
pub fn create_profile_of(
    kind: ProfileKind,
    name: &str,
    base: Option<Profile>,
) -> Result<(PathBuf, Profile), String> {
    create_profile_of_typed(kind, name, base).map_err(ConfigError::into_ja)
}

/// [`create_profile_of`] の型の口
pub fn create_profile_of_typed(
    kind: ProfileKind,
    name: &str,
    base: Option<Profile>,
) -> Result<(PathBuf, Profile), ConfigError> {
    let path = kind.path_typed(name)?;
    kind.ensure_defaults_typed()?;
    let profile = base.unwrap_or_else(|| kind.default_profile());
    create_profile_at(&path, &profile).map_err(|e| match e {
        CreateError::Exists => ConfigError::ProfileExists {
            kind,
            name: name.to_string(),
        },
        CreateError::Failed(e) => e,
    })?;
    Ok((path, profile))
}

/// `create_profile_of` の失敗理由（既存衝突だけは呼び出し側が文言を作る）
pub enum CreateError {
    Exists,
    Failed(ConfigError),
}

/// パス指定版 create。**ロックを取ってから存在確認する**ので、並行 create で
/// 「両方が不在と判断して片方が消える」TOCTOU が起きない（#169 と同じ方針）
pub fn create_profile_at(path: &Path, profile: &Profile) -> Result<(), CreateError> {
    // 錠のファイルも置き場へ作るので、錠より先に見る（#3099）
    #[cfg(test)]
    assert_shared_profiles_write_alone(path);
    let _lock =
        crate::config_io::lock_exclusive_typed(path).map_err(|e| CreateError::Failed(e.into()))?;
    if path.is_file() {
        return Err(CreateError::Exists);
    }
    write_profile_file(path, profile).map_err(CreateError::Failed)
}

/// プロファイルを削除する。`default` は起動時のフォールバック先なので拒否する
pub fn delete_profile_of(kind: ProfileKind, name: &str) -> Result<PathBuf, String> {
    delete_profile_of_typed(kind, name).map_err(ConfigError::into_ja)
}

/// [`delete_profile_of`] の型の口
pub fn delete_profile_of_typed(kind: ProfileKind, name: &str) -> Result<PathBuf, ConfigError> {
    let path = kind.path_typed(name)?;
    if name == "default" {
        return Err(ConfigError::DefaultProfileUndeletable(kind));
    }
    delete_profile_at(&path).map_err(|e| {
        e.unwrap_or_else(|| ConfigError::ProfileNotFound {
            kind: Some(kind),
            name: name.to_string(),
            path: path.display().to_string(),
        })
    })?;
    Ok(path)
}

/// パス指定版 delete。`Err(None)` = 不在（呼び出し側が名前つきの文言を作る）
pub fn delete_profile_at(path: &Path) -> Result<(), Option<ConfigError>> {
    #[cfg(test)]
    assert_shared_profiles_write_alone(path);
    if !path.is_file() {
        return Err(None);
    }
    // 削除も他プロセスの RMW と直列化する（#169 の config_io と同じロックを使う）
    let _lock = crate::config_io::lock_exclusive_typed(path).map_err(|e| Some(e.into()))?;
    std::fs::remove_file(path).map_err(|e| Some(ConfigError::DeleteProfile(e.to_string())))
}

// --- プロジェクト専用プロファイルの自動生成と採用（Issue #1453）--------------
//
// 「素の `tako master` で始めた会話が、対象プロジェクトを解決した時点でそのプロジェクト
// 専用 master と同じ振る舞いになる」を、**セッションを立て直さずに**実現する部分。
//
// # なぜ role ラベル 1 つで足りるのか
//
// master のプロファイルは [`tako_core::handoff::resolve_master_profile`]（#854）が
// **呼び出し元の env とペインの role ラベルの両方**から決めており、しかも
// **非既定の pane_role を既定の caller_role より優先する**。素の master の env は
// `TAKO_ORCHESTRATOR_ROLE=master`（= default）なので、ペインの role ラベルを
// `orchestrator-master:<key>` へ書き換えるだけで
//
// - `self` の `profile` / `handoff_path` / `project_handoffs` / `ctx_threshold`
// - worker spawn の既定（`resolve_caller_profile_with_role` → `find_master_suffix_from`）
// - `handoff` の後任（`tako master -<key>` と同一経路）と引き継ぎファイルの宛先
// - 自動ハンドオフ #749 の nudge 対象
//
// が**すべて既存の 1 実装のまま**追従する。role ラベルは `layout.json` に保存される
// （`PaneLayout.role`）ので、GUI を再起動しても採用は生き残る = 新しい永続構造は要らない。
//
// # A/B（`TAKO_1453_LEGACY=1`）
//
// 立てると同一バイナリのまま「プロジェクト追加で profile を作らない / 一括生成しない /
// adopt が role ラベルを書き換えない」旧挙動へ戻る。逃げ道はこの 1 つだけ。

/// #1453 の A/B。`TAKO_1453_LEGACY=1` で自動生成と採用を丸ごと無効化する
pub fn legacy_auto_profile() -> bool {
    std::env::var_os("TAKO_1453_LEGACY").is_some_and(|v| !v.is_empty() && v != "0")
}

/// #1825 の A/B。`TAKO_1825_LEGACY=1` で「読めない default.yaml を黙って組み込み既定に
/// して専用プロファイルを作る（退避もしない）」修正前の挙動へ戻す
pub fn legacy_silent_profile_base() -> bool {
    std::env::var_os("TAKO_1825_LEGACY").is_some_and(|v| !v.is_empty() && v != "0")
}

/// プロジェクト専用プロファイルの自動生成の結果
#[derive(Debug, Clone, PartialEq)]
pub enum ProfileGen {
    /// 新しく作った
    Created(PathBuf),
    /// 既にあったので**触っていない**（冪等の正常系）
    Exists(PathBuf),
    /// 作らなかった（理由つき。プロジェクト追加そのものは失敗させない）。
    /// 理由は型で持ち、応答の `profile_note` は表示言語・`tako migrate` の記録は日本語で組む（#2365）
    Skipped { reason: ConfigError },
    /// 継承元の `profiles/default.yaml` を読めないので作らなかった（#1825）。
    ///
    /// 組み込み既定で作ると個人ルール（`prompt_blocks`）・モデルの抜けたプロファイルが残り、
    /// 生成は既存に触らない（冪等）ので **default.yaml を直しても二度と追いつかない**（実測）。
    /// 作らずにおけば、直した後の `tako migrate run` / GUI 起動の差分検出が正しく継承して作る。
    /// [`Skipped`](Self::Skipped) と違い、理由は黙らせない（応答の `warnings` と persist.log）。
    /// 理由は型（[`ConfigError::ProjectProfileNotInherited`]）で持ち、応答は表示言語・
    /// persist.log は日本語で組む（#2365）
    NotInherited { reason: ConfigError },
}

impl ProfileGen {
    pub fn created(&self) -> bool {
        matches!(self, Self::Created(_))
    }

    pub fn path(&self) -> Option<&Path> {
        match self {
            Self::Created(p) | Self::Exists(p) => Some(p),
            Self::Skipped { .. } | Self::NotInherited { .. } => None,
        }
    }

    /// 機械可読な状態名（CLI / MCP の応答で使う）。
    /// `NotInherited` も「作らなかった」なので語彙は増やさず `skipped`（理由で見分ける）
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Created(_) => "created",
            Self::Exists(_) => "exists",
            Self::Skipped { .. } | Self::NotInherited { .. } => "skipped",
        }
    }

    /// 作らなかった理由（作った / 既にあるなら `None`）。どちらも `lang` で組む（#2365）
    pub fn skip_reason_in(&self, lang: tako_core::i18n::Lang) -> Option<String> {
        match self {
            Self::Skipped { reason } | Self::NotInherited { reason } => Some(reason.text_in(lang)),
            Self::Created(_) | Self::Exists(_) => None,
        }
    }

    /// 利用者に必ず見せる理由（応答の `warnings` と persist.log へ出す。#1825）。
    /// 応答は表示言語（`to_string()` / `operation()`）、persist.log は `text_in(Lang::Ja)` で組む
    pub fn warning(&self) -> Option<&ConfigError> {
        match self {
            Self::NotInherited { reason } => Some(reason),
            _ => None,
        }
    }
}

/// 自動生成の**継承元**（`profiles/default.yaml`。無ければ組み込み既定）。
///
/// default から継ぐのは、ユーザーが default へ書いた個人ルール（`prompt_blocks` の
/// prepend / append）・アカウント・モデル・worker 既定をそのまま持ち込むため。
/// これが「素の master と同じ振る舞いのまま、管轄だけが決まる」の中身になる。
///
/// **読めないときは `Err`**（#1825）。以前は組み込み既定へ黙って落としていたので、
/// 壊れた default.yaml のまま `projects add` すると個人ルールとモデルが抜けた
/// プロファイルが「default から継承」と表示されて作られていた（実測）
pub fn project_profile_base() -> Result<Profile, ConfigError> {
    if legacy_silent_profile_base() {
        return Ok(legacy_project_profile_base());
    }
    let path = ProfileKind::Master.path_typed(tako_core::handoff::DEFAULT_PROFILE)?;
    project_profile_base_at(&path).map_err(ConfigError::ProfileUnreadable)
}

/// #1825 の A/B の旧挙動（読めなければ黙って組み込み既定・退避もしない）
fn legacy_project_profile_base() -> Profile {
    load_profile_of(ProfileKind::Master, tako_core::handoff::DEFAULT_PROFILE).unwrap_or_default()
}

/// [`project_profile_base`] の本体（パス指定。テストは一時 dir で回す）
pub fn project_profile_base_at(path: &Path) -> Result<Profile, UnreadableProfile> {
    profile_base_at(ProfileKind::Master, path)
}

/// 種別の default.yaml を起動のために読む（パス指定。テストは一時 dir で回す）。
/// 継承元（#1825）・master の起動（#2227）・`tako solo` の起動（#2233）が同じ 1 実装を通る。
///
/// 無い = 種別の組み込み既定・空 = 設定なし・読めない = `Err`。読めない中身は理由を返す前に
/// `<name>.unreadable[.<n>].bak` へ退避する（#916 / #1819 の共通口）。default.yaml そのものには触らない。
/// 理由は型（[`UnreadableProfile`]。退避の結果つき）で返す = 呼び手が表示言語 / 日本語で組む（#2365）
pub fn profile_base_at(kind: ProfileKind, path: &Path) -> Result<Profile, UnreadableProfile> {
    read_profile_base_at(kind, path).map_err(|cause| {
        let kept =
            match tako_core::migration::quarantine_unreadable(path, &tako_core::migration::FsIo) {
                Some(q) => Quarantine::Moved(q.path.display().to_string()),
                None => Quarantine::Failed,
            };
        UnreadableProfile {
            path: path.display().to_string(),
            cause,
            quarantine: Some(kept),
        }
    })
}

/// 読むだけの経路の理由（退避の文を足さない = 表示・判定・予告。#2365）
fn unreadable_at(path: &Path, cause: UnreadableCause) -> UnreadableProfile {
    UnreadableProfile {
        path: path.display().to_string(),
        cause,
        quarantine: None,
    }
}

/// 継承元を**読むだけ**で判定する（書かない）。退避つきの [`profile_base_at`]・
/// `tako migrate status` の予告（[`check_project_profile_base`]）・表示だけの経路
/// （[`load_for_display`]）が同じ判定を通る。
///
/// 「読める」の基準は移行の `validate_profile` と同じ（`Profile` として解釈できるか）なので、
/// 空のファイルは「設定なし」として読める（移行機構の判定と食い違わない）
fn read_profile_base_at(kind: ProfileKind, path: &Path) -> Result<Profile, UnreadableCause> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        // 無い = 継ぐべき個人設定がそもそも無い
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(kind.default_profile());
        }
        Err(e) => return Err(UnreadableCause::Read(e.to_string())),
    };
    serde_yaml::from_str(&text).map_err(|e| UnreadableCause::Parse(YamlReason::of(&e, &text)))
}

/// 継承元が読めるかだけを見る（書かない・退避しない）。`tako migrate status` の予告と
/// `tako master -<key>` の「見つからない」の理由（[`missing_project_profile_reason`]）が使う
pub fn check_project_profile_base() -> Result<(), ConfigError> {
    if legacy_silent_profile_base() {
        return Ok(());
    }
    let path = ProfileKind::Master.path_typed(tako_core::handoff::DEFAULT_PROFILE)?;
    read_profile_base_at(ProfileKind::Master, &path)
        .map(|_| ())
        .map_err(|cause| ConfigError::ProfileUnreadable(unreadable_at(&path, cause)))
}

/// #2233 の A/B。`TAKO_2233_LEGACY=1` で修正前（引き継ぎの後任・`tako solo`・表示だけの経路が
/// 読めないプロファイルを黙って組み込み既定にする）へ戻す
pub fn legacy_silent_default_rest() -> bool {
    std::env::var_os("TAKO_2233_LEGACY").is_some_and(|v| !v.is_empty() && v != "0")
}

/// #2256 の A/B。`TAKO_2256_LEGACY=1` で修正前（worker の spawn・コンフリクト解消エージェント・
/// adopt の起動時プロファイル・`orchestrator guide`・master / solo 本人の自動復帰の既定が、
/// 読めないプロファイルを黙って組み込み既定にする）へ戻す
pub fn legacy_silent_default_2256() -> bool {
    std::env::var_os("TAKO_2256_LEGACY").is_some_and(|v| !v.is_empty() && v != "0")
}

/// 判定・表示だけの経路のうち、**既定へ落ちて何が変わるかの言い方が経路で違うもの**の
/// 読み込み（#2256。adopt の起動時プロファイル・`orchestrator guide`・自動復帰の既定）。
///
/// 判定は [`load_for_display`] と同じ [`read_profile_base_at`] の 1 本（読むだけ・退避しない）。
/// 理由は「`<path>` を読めない（why）」までで、何が既定になったかは呼び手が足す。
/// 無い（ゼロコンフィグの初回）・読める・名前が不正 = `None`（修正前と同じ既定）。
///
/// 返すプロファイルは修正前（`Profile::load(..).unwrap_or_default()` 等）と同じ値なので、
/// `TAKO_2256_LEGACY=1` は理由だけを落とす（= 修正前の黙った既定落としの再現）
pub fn read_for_judgment(kind: ProfileKind, name: &str) -> (Profile, Option<UnreadableProfile>) {
    let Ok(path) = kind.path_typed(name) else {
        return (kind.default_profile(), None);
    };
    match read_profile_base_at(kind, &path) {
        Ok(profile) => (profile, None),
        Err(cause) => (
            kind.default_profile(),
            (!legacy_silent_default_2256()).then(|| unreadable_at(&path, cause)),
        ),
    }
}

/// 表示・判定だけの経路のプロファイル読み込み（#2233）。
///
/// 立てない経路（`orchestrator self` / `supervisor status` / `tako setup` の表示）は、読めない
/// プロファイルでも従来どおり既定値で答えて止まらないが、**既定値で答えていることを黙らない**
/// ための理由を返す（応答の `warnings`・画面の行へ出す）。読むだけで退避しない（表示のたびに
/// 書き込まない。退避は起動の経路と `tako migrate` が持つ）。無い（ゼロコンフィグの初回）・
/// 読める・名前が不正 = `None`
pub fn load_for_display(kind: ProfileKind, name: &str) -> (Profile, Option<ProfileFallback>) {
    match kind.path_typed(name) {
        Ok(path) => load_for_display_at(kind, &path),
        Err(_) => (kind.default_profile(), None),
    }
}

/// [`load_for_display`] の本体（パス指定。テストは一時 dir で回す）。理由は型で返す
/// （応答の `warnings` は表示言語、`tako setup` の日本語の要約は日本語で組む。#2365）
fn load_for_display_at(kind: ProfileKind, path: &Path) -> (Profile, Option<ProfileFallback>) {
    match read_profile_base_at(kind, path) {
        Ok(profile) => (profile, None),
        Err(cause) => (
            kind.default_profile(),
            (!legacy_silent_default_rest())
                .then(|| ProfileFallback::Display(unreadable_at(path, cause))),
        ),
    }
}

/// 継承元を読めずに作らなかったときの理由（直し方まで言う。文は `ConfigError` の 1 か所）
fn not_inherited_reason(key: &str, why: ConfigError) -> ConfigError {
    ConfigError::ProjectProfileNotInherited {
        key: key.to_string(),
        why: Box::new(why),
    }
}

/// `tako master -<key>` の専用プロファイルが無い理由が #1825（継承元の default.yaml を
/// 読めないので作っていない）なら、`projects add` と同じ理由と直し方を返す（#2227）。
///
/// 登録済みのキーで・ファイルが無く・継承元を読めないときだけ `Some`。それ以外
/// （未登録の名前・継承元は読める）は呼び出し元の「見つからない」をそのまま出す
pub fn missing_project_profile_reason(key: &str) -> Option<ConfigError> {
    let path = ProfileKind::Master.path(key).ok()?;
    let registered = ProjectsConfig::load()
        .map(|c| c.projects.contains_key(key))
        .unwrap_or(false);
    missing_project_profile_reason_from(
        key,
        path.is_file(),
        registered,
        check_project_profile_base(),
    )
}

/// [`missing_project_profile_reason`] の判定（純粋部分。テストは状態を直接渡す）
fn missing_project_profile_reason_from(
    key: &str,
    exists: bool,
    registered: bool,
    base: Result<(), ConfigError>,
) -> Option<ConfigError> {
    if exists || !registered {
        return None;
    }
    let why = base.err()?;
    Some(not_inherited_reason(key, why))
}

/// projects.yaml に登録されている cwd（生値。`~` は展開しない）
fn project_entry_cwd(key: &str) -> Option<String> {
    ProjectsConfig::load()
        .ok()?
        .projects
        .get(key)
        .map(|e| e.cwd.clone())
}

/// プロジェクトキーに対応する master プロファイルを用意する（**冪等・既存は触らない**）。
///
/// 上書きするのは 2 項目だけ:
/// - `projects: [<key>]` — このプロファイルの管轄
/// - `cwd` — projects.yaml のそのプロジェクトの cwd。default の cwd（汎用の置き場）を
///   そのまま継ぐと「別プロジェクト専用の master が無関係なフォルダで立つ」になり、
///   後任を同じ環境で立てるという #1055 の約束と逆になる
///
/// 残りは [`project_profile_base`] の値をそのまま使う。
/// 生成できない理由（プロファイル名に使えないキー・書き込み失敗）は
/// `Skipped` に載せて返し、**呼び出し元の操作そのものは失敗させない**。
/// 継承元を読めないときは作らずに `NotInherited` を返す（#1825）。
/// 理由は型（[`ConfigError`]）で返す = 呼び手が表示言語 / 日本語で組む（#2365）
pub fn ensure_project_profile(key: &str) -> ProfileGen {
    if legacy_auto_profile() {
        return ProfileGen::Skipped {
            reason: ConfigError::AutoProfileLegacy,
        };
    }
    if let Err(e) = validate_profile_name_typed(key) {
        return ProfileGen::Skipped {
            reason: ConfigError::ProjectKeyNotProfileName(Box::new(e)),
        };
    }
    let path = match ProfileKind::Master.path_typed(key) {
        Ok(p) => p,
        Err(e) => return ProfileGen::Skipped { reason: e },
    };
    if path.is_file() {
        return ProfileGen::Exists(path);
    }
    if let Err(e) = ProfileKind::Master.ensure_defaults_typed() {
        return ProfileGen::Skipped { reason: e };
    }
    let mut profile = match project_profile_base() {
        Ok(profile) => profile,
        Err(why) => {
            return ProfileGen::NotInherited {
                reason: not_inherited_reason(key, why),
            }
        }
    };
    profile.projects = Some(vec![key.to_string()]);
    if let Some(cwd) = project_entry_cwd(key) {
        profile.cwd = Some(cwd);
    }
    match create_profile_at(&path, &profile) {
        Ok(()) => ProfileGen::Created(path),
        // 並行生成で先を越された = 望みの状態になっている（冪等）
        Err(CreateError::Exists) => ProfileGen::Exists(path),
        Err(CreateError::Failed(reason)) => ProfileGen::Skipped { reason },
    }
}

/// projects.yaml の全キーぶんを揃える（`tako setup` / 起動時の差分検出から呼ぶ）。
/// 既にあるものには触らないので、何度走っても同じ結果になる
pub fn ensure_project_profiles() -> Vec<(String, ProfileGen)> {
    if legacy_auto_profile() {
        return Vec::new();
    }
    let Ok(config) = ProjectsConfig::load() else {
        return Vec::new();
    };
    config
        .projects
        .keys()
        .map(|key| (key.clone(), ensure_project_profile(key)))
        .collect()
}

/// 採用（adopt）の判定結果。**拒否の理由をここ 1 箇所に閉じる**。
/// 理由と警告は型で持ち、応答は表示言語で組む（#2365。文は [`crate::Reason`] / [`crate::ReplyNote`]）
#[derive(Debug, Clone, PartialEq)]
pub enum AdoptDecision {
    /// 採用してよい（`warnings` は採用を妨げないが黙らせないもの）
    Adopt { warnings: Vec<crate::ReplyNote> },
    /// 既に同じプロファイル（冪等。role ラベルは貼り直す）
    Unchanged,
    /// 採用できない（理由 + 直し方）
    Refused { reason: crate::Reason },
}

/// このプロファイルが**汎用の入口**か（管轄プロジェクトを持たない）。
///
/// `default` 決め打ちにしないのは、`codex` も「`projects` 未指定の汎用の入口」として
/// 同じ役割を負っているから（2026-09-10 の運用メモ）。名前ではなく中身で判定する
pub fn is_generic_profile(profile: &Profile) -> bool {
    profile.projects.as_ref().is_none_or(|p| p.is_empty())
}

/// プロジェクトキーを管轄する master プロファイルを**一意に**引く（#1466）。
///
/// worker が起票したユーザータスクの戻り先を、spawn 元のペインが残っていないとき
/// （GUI 再起動で `spawned_by` が失われた・master のペインを閉じた）に解くための
/// 最後の手がかり。#1453 以降 `projects add` が `projects: [<key>]` を持つ専用
/// プロファイルを作るので、たいていは 1 件で決まる。
///
/// **0 件と複数件はどちらも `None`**。「候補のどれか 1 つ」を選ぶのは
/// #1466 の症状（無関係な master の入力欄へ返答が入る）そのものなので、
/// 曖昧なら宛先不明のまま返す
pub fn profile_governing_project(key: &str) -> Option<String> {
    if key.is_empty() {
        return None;
    }
    let mut found: Option<String> = None;
    for name in list_profiles_of(ProfileKind::Master).ok()? {
        let Ok(profile) = load_profile_of(ProfileKind::Master, &name) else {
            continue;
        };
        let governs = profile
            .projects
            .as_ref()
            .is_some_and(|list| list.iter().any(|k| k == key));
        if !governs {
            continue;
        }
        if found.is_some() {
            return None;
        }
        found = Some(name);
    }
    found
}

/// prompt の**利用者が書いた部分**の指紋（#1453）。
/// 管轄（`projects`）は落とす —— 採用で必ず変わる部分なので、比較に入れると
/// 「毎回違う」としか言えなくなる
fn prompt_fingerprint(profile: &Profile, name: &str) -> String {
    let mut neutral = profile.clone();
    neutral.projects = None;
    neutral.build_system_prompt(name)
}

/// 走っている master の素性（#1453 の判定材料）。
///
/// **「今どのプロファイルか」と「どのプロファイルで起動したか」は別物**で、
/// 採用したあとの master は前者だけが動く。会話の途中で変えられないもの
/// （system prompt・master の系統）は**起動時のプロファイル**の性質なので、
/// 拒否の判断はそちらを見る
#[derive(Debug, Clone, Copy)]
pub struct RunningMaster<'a> {
    /// 今のプロファイル名（ペインの role ラベル由来を含む = 採用後の値）
    pub current_name: &'a str,
    /// 起動時に指定されたプロファイル名（`TAKO_ORCHESTRATOR_ROLE` 由来）。
    /// 素の `tako master` なら `default`
    pub launched_as: &'a str,
    /// 起動時のプロファイルの中身
    pub launched: &'a Profile,
}

/// 採用してよいかを決める（**純関数**。ファイルも GUI も触らない）。
///
/// 拒否は 2 つだけで、どちらも**起動時のプロファイル**を見る:
///
/// 1. **専用プロファイルで起動した master**（`tako master -<名前>`）— その master の
///    system prompt は既にそのプロファイルのもの（`prompt_blocks` / 個人ルール）で、
///    会話の途中で差し替えられない。tako 側だけ動かすと prompt と状態が食い違うので、
///    移るなら `handoff` で立て直す。
///    **採用で専用になった master はここに当たらない**（起動は汎用のまま）ので、
///    対象を取り違えたら採用し直せるし、`adopt default` で汎用へも戻せる
/// 2. **master の系統（`master_agent`）が食い違う** — 採用だけ通すと、後任が
///    `handoff` で**別系統として立ち上がる**（codex master の後任が claude になる）。
///    黙って系統を入れ替えないため拒否し、揃える 1 コマンドを返す
pub fn decide_adopt(
    running: RunningMaster<'_>,
    target_name: &str,
    target: &Profile,
) -> AdoptDecision {
    let RunningMaster {
        current_name,
        launched_as,
        launched,
    } = running;
    if current_name == target_name {
        return AdoptDecision::Unchanged;
    }
    if !is_generic_profile(launched) {
        return AdoptDecision::Refused {
            reason: crate::Reason::AdoptLaunchedDedicated {
                launched_as: launched_as.to_string(),
                projects: launched
                    .projects
                    .as_ref()
                    .map(|p| p.join(", "))
                    .unwrap_or_default(),
                target: target_name.to_string(),
            },
        };
    }
    let launched_agent = launched.resolve_master_agent();
    let target_agent = target.resolve_master_agent();
    if let (Ok(cur), Ok(tgt)) = (launched_agent, target_agent) {
        if cur != tgt {
            return AdoptDecision::Refused {
                reason: crate::Reason::AdoptMasterAgentMismatch {
                    current: cur.as_str().to_string(),
                    target: target_name.to_string(),
                    target_agent: tgt.as_str().to_string(),
                },
            };
        }
    }
    let mut warnings = Vec::new();
    if is_generic_profile(target) && target_name != tako_core::handoff::DEFAULT_PROFILE {
        warnings.push(crate::ReplyNote::AdoptGenericTarget(
            target_name.to_string(),
        ));
    }
    // 会話の途中で system prompt は差し替えられない（#1453 の前提）。ユーザーが対象
    // プロファイルの prompt を作り込んでいたときだけ鳴らす。
    //
    // 比べ方に 2 つ仕掛けがある。**同じ名前で組み立てる**のは、prompt にプロファイル名
    // （identity ブロックの起動コマンド）が載るため。**`projects` を落として比べる**のは、
    // 管轄つきプロファイルの prompt には「Assigned Projects（専用 master）」ブロックが
    // 必ず増えるため —— これは採用そのものの結果なので、残すと毎回鳴って
    // 「誰も読まない警告」になる。見たいのは `system_prompt` / `prompt_blocks` /
    // 閾値・命名規約といった**利用者が書いた違い**だけ
    if prompt_fingerprint(launched, launched_as) != prompt_fingerprint(target, launched_as) {
        warnings.push(crate::ReplyNote::AdoptPromptDiffers {
            target: target_name.to_string(),
            launched_as: launched_as.to_string(),
        });
    }
    AdoptDecision::Adopt { warnings }
}

/// プロファイルの参照整合性を検査して警告を返す（GUI / CLI / MCP 共用の単一ソース）。
/// **保存を妨げない警告**として返す: 未登録 project / 未登録アカウントは後から
/// 登録される場合があり、`[1m]` モデルは明示 opt-in を尊重する（#27）。
///
/// projects.yaml / accounts.yaml は**参照があるときだけ**読む（list は全プロファイル
/// 分呼ばれるので、無条件に読むとプロファイル数ぶんのファイル読み込みが増える）。
/// 警告は型（[`crate::ReplyNote`]）で返す = 呼び手が表示言語で組む（#2365）。
/// `kind` は worker の `[1m]` を言うかを決める（solo は worker を spawn しない。#2915）。
/// `name` はプロファイル名（`[1m]` の解除の案内のコマンドに入る。#2918）
pub fn profile_warnings(profile: &Profile, name: &str, kind: ProfileKind) -> Vec<crate::ReplyNote> {
    let mut warnings = Vec::new();

    // [1m] モデル（Max / API プラン限定）。inherit で master と同一なら master 分のみ。
    // 見出しの語（master / solo）・claude 以外の除外（#127）・解除の案内（#2918）は
    // `tako master` / `tako solo` の起動の警告と同じ 1 実装（#2925）
    warnings.extend(profile_one_m_model_note(profile, name, kind));
    // worker は spawn の実際の model（上の段 = アカウントの既定・worker_agents.claude.model を含む。#2915）。
    // solo は worker を spawn しないので言わない（spawn の解決は master_account の既定まで引くので、
    // solo に出すと worker の居ない [1m] を名乗る。#2891 の注記と同じ扱い）
    if kind == ProfileKind::Master {
        warnings.extend(worker_one_m_model_note(profile, name));
    }

    // 未登録の project キー（master 起動時に明示エラーになる。#500 Part 7）
    if let Some(keys) = profile.projects.as_ref().filter(|k| !k.is_empty()) {
        let known: Vec<String> = ProjectsConfig::load()
            .map(|c| c.list_resolved().into_iter().map(|p| p.key).collect())
            .unwrap_or_default();
        for key in keys {
            if !known.iter().any(|k| k == key) {
                warnings.push(crate::ReplyNote::ProfileProjectUnregistered(key.clone()));
            }
        }
    }

    // 未登録のアカウント名（master / worker 起動時に明示エラーになる。#504 / #547）
    let referenced: Vec<(&str, &str)> = [
        ("master_account", profile.master_account.as_deref()),
        ("worker_account", profile.worker_account.as_deref()),
    ]
    .into_iter()
    .filter_map(|(label, name)| name.map(|n| (label, n)))
    .collect();
    if !referenced.is_empty() {
        let known: Vec<String> = AccountsConfig::load()
            .map(|c| c.list_resolved().into_iter().map(|(n, _)| n).collect())
            .unwrap_or_default();
        for (label, name) in referenced {
            if !known.iter().any(|n| n == name) {
                warnings.push(crate::ReplyNote::ProfileAccountUnregistered {
                    label: label.to_string(),
                    name: name.to_string(),
                });
            }
        }
    }

    warnings
}

/// 新規生成する default.yaml の内容。
/// model は意図的に未指定 = claude CLI の既定モデルで起動する（プラン非依存。Issue #27）
pub(crate) const DEFAULT_PROFILE_YAML: &str = "\
# tako master のプロファイル設定
# model 未指定 = claude CLI の既定モデルで起動する（プラン非依存・推奨）
#   例: model: claude-opus-4-6        … モデルを固定する場合
#   例: model: claude-opus-4-6[1m]    … 1M コンテキスト版（Max / API プラン限定）
effort: max
worker_model_policy: inherit
# codex を master / worker に使うときサンドボックスと承認を丸ごと外すか（#981）。
# false = 外さない（安全側）。**この行を消すと「移行前のファイル」と見分けが
# 付かなくなり、自動マイグレーションが true を書き込む**（migrations の世代判定）
bypass_sandbox: false
";

/// 初回実行時にデフォルトのディレクトリとファイルを生成する
pub fn ensure_defaults() -> Result<PathBuf, String> {
    ensure_defaults_typed().map_err(ConfigError::into_ja)
}

/// [`ensure_defaults`] の型の口（断りを表示言語で返す dispatch が使う。#2365）
pub fn ensure_defaults_typed() -> Result<PathBuf, ConfigError> {
    let dir = config_dir().ok_or(ConfigError::HomeUnresolved)?;
    seed_defaults_at(&dir)?;
    Ok(dir)
}

/// [`ensure_defaults_typed`] の本体（置き場を引数で受ける。テストの隔離先の初期化が `config_dir` を
/// 再入せずに同じ種をまくため = #3099）
fn seed_defaults_at(dir: &Path) -> Result<(), ConfigError> {
    std::fs::create_dir_all(dir).map_err(|e| ConfigError::CreateDir(e.to_string()))?;
    // projects.yaml が無ければ空テンプレートを作る。ロック付き mutate 経由なので
    // 「is_file 確認と書き込みの間に他プロセスが実データを書き、それを空で潰す」
    // TOCTOU が起きない（既存があれば内容不変でスキップ、破損なら Err で中断。#169）
    let yaml_path = dir.join("projects.yaml");
    ProjectsConfig::mutate_at_typed(&yaml_path, |_| ())?;
    // デフォルトプロファイルが無ければ作成
    let profiles = dir.join("profiles");
    std::fs::create_dir_all(&profiles)
        .map_err(|e| ConfigError::CreateProfilesDir(e.to_string()))?;
    let default_profile = profiles.join("default.yaml");
    if !default_profile.is_file() {
        std::fs::write(&default_profile, DEFAULT_PROFILE_YAML)
            .map_err(|e| ConfigError::WriteDefaultProfile(e.to_string()))?;
    }
    Ok(())
}

// #27 の「旧既定モデル [1m] を外す」移行は #916 の一般機構（`crate::migrations`）へ
// 移した。発火点が 3 か所に散っていたのを 1 本（`migrations::ensure_migrated`）に
// まとめ、退避・冪等・可視化の規約も機構側の 1 実装に寄せてある。

/// エージェント列挙の走査先（claude の config ディレクトリ。Issue #571）。
///
/// `claude agents --json` が返すのは**その config ディレクトリに属するエージェントだけ**。
/// tako はアカウント切替（#504 / #512）で複数の config ディレクトリのペインを
/// 同時に抱えるため、1 つだけを見ると他アカウントの worker が「存在しない」ことになる。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum AgentScanTarget {
    /// `CLAUDE_CONFIG_DIR` を明示 unset して既定（`~/.claude`）を見る
    Default,
    /// `CLAUDE_CONFIG_DIR` にこのパスを設定して見る
    ConfigDir(String),
}

impl AgentScanTarget {
    /// この走査先が見る config ディレクトリの実パス（`~` は展開する）。
    /// 既定は `~/.claude`（ホームが取れなければ None）
    pub fn config_dir_path(&self) -> Option<PathBuf> {
        match self {
            Self::Default => claude_default_config_dir(),
            Self::ConfigDir(path) => Some(PathBuf::from(expand_tilde(path))),
        }
    }

    /// **この走査先は必ず起こす**か（#571 / #1011）。
    ///
    /// 既定 config dir は「tako 自身のプロセス env に `CLAUDE_CONFIG_DIR` が
    /// 紛れ込んでいても必ず観測する」ための走査先（#571 の根因）。ここを前段ガードで
    /// 落とすと ①その保証が消え ②台帳（`claude_session`）の取りこぼしを検出する機会も
    /// 消える。**ガードの対象は明示アカウントだけ**にして、この 2 つを構造的に守る
    pub fn always_scan(&self) -> bool {
        matches!(self, Self::Default)
    }
}

/// エージェント列挙で走査すべき config ディレクトリ一覧（純関数。テスト可能）。
///
/// 先頭は必ず `Default`。tako 自身のプロセス環境に `CLAUDE_CONFIG_DIR` が紛れ込んでいても
/// （GUI をアカウント env つきのペインから起動すると起きる。#571 の実害）
/// 既定 config dir のエージェントを必ず観測するため。
/// 続いて accounts.yaml の `config_dir` を重複排除して並べる
pub fn agent_scan_targets(accounts: &AccountsConfig) -> Vec<AgentScanTarget> {
    let mut targets = vec![AgentScanTarget::Default];
    for (_, resolved) in accounts.list_resolved() {
        let Ok(account) = resolved else { continue };
        let Some(path) = account.config_dir.path() else {
            continue; // inherit = 既定。Default で観測済み
        };
        if is_claude_default_config_dir(path) {
            continue;
        }
        let target = AgentScanTarget::ConfigDir(path.to_string());
        if !targets.contains(&target) {
            targets.push(target);
        }
    }
    targets
}

/// 走査で答えが要る claude（Issue #2017）。
///
/// 監視が知りたいのは「このペインの claude」「この会話の claude」だけなのに、走査は登録アカウント
/// すべて（本番 4 本）を起こしていた。台帳（[`claude_session`]）の行をこの範囲で絞ってから
/// #1011 の前段ガード（[`agents_scan_plan`]）へ渡すので、**範囲に居る claude を持たない明示アカウント
/// は起こさない**。既定 config dir は #1011 どおり必ず起こす（#571 の保証と台帳の取りこぼし検出）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScanScope {
    /// 全部（一覧・画面表示・カタログの旧挙動）
    All,
    /// この会話 ID の claude（`query_agent_status`）。台帳の会話 ID が古い（`/clear` 等）と
    /// 外れるので、絞った走査で見つからなければ全部で引き直す
    Session(String),
    /// これらの pid（器のペインの `pane_pid` / 器なしの PTY 直下の子 pid）の子孫に居る claude
    Under(Vec<u32>),
}

thread_local! {
    /// このスレッドで走査（キャッシュを含む）に問い合わせた回数（#2017 の検証用。
    /// 監視が mod の報告で答えたときに 0 のままかを単体テストが同じスレッドで読む）
    static SCAN_CONSULTS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// このスレッドで `claude agents --json`（キャッシュを含む）へ問い合わせた回数（#2017）
pub fn agents_scan_consults_here() -> u64 {
    SCAN_CONSULTS.with(|c| c.get())
}

/// `claude agents --json` を、答えが要る範囲（[`ScanScope`]）に居る claude の走査先
/// （登録済み config ディレクトリ）へ起こし、結果を 1 本の JSON 配列へマージして返す（Issue #571）。
///
/// `CLAUDE_CONFIG_DIR` は**プロセス環境から継承せず**、走査先ごとに明示指定する
/// （継承すると、tako を起動したペインのアカウントに観測範囲が縛られる = #571 の根因）。
///
/// Issue #168: Node CLI の起動は重い。master の watch / worker_status が数秒間隔 × worker 数で
/// 呼ぶため、鮮度の内は前回結果を返す。走査先が複数あっても待ち時間を増やさないよう、
/// 各走査は並行に実行する。
///
/// Issue #1011: 起動コストを 2 方向から削る。
/// - **鮮度の用途分離** = [`AgentScanFreshness`]。UI 表示は 30 秒古くてよいので
///   master のペースに引きずられて再走査を起こさない
/// - **前段ガード** = [`claude_session`] の台帳で「その走査先に live な claude が
///   居るか」を Node 無しで確かめ、居ない**明示アカウント**の起動を省く
///
/// Issue #2017:
/// - **範囲**（[`ScanScope`]）: 台帳を範囲で絞ってから前段ガードへ渡す
/// - **走査先ごとのキャッシュ**: 1 本のキャッシュを全走査先で共有すると、範囲を絞った走査が
///   他の走査先の答えを古いまま残せない。走査先ごとに鮮度を持ち、要る走査先だけを起こし直す
/// - **ログインシェルを外す**: 解決済みの `claude` を直接起こす（[`direct_agents_scan_command`]）
///
/// A/B の `TAKO_2017_LEGACY=1` は修正前（範囲を問わず全走査先・1 本のキャッシュ・ログインシェル）
pub(crate) fn run_claude_agents_json_scoped(
    freshness: AgentScanFreshness,
    scope: &ScanScope,
) -> Option<Vec<u8>> {
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::time::Instant;
    type TargetCache = HashMap<AgentScanTarget, (Instant, Option<Vec<u8>>)>;
    static CACHE: Mutex<Option<TargetCache>> = Mutex::new(None);

    SCAN_CONSULTS.with(|c| c.set(c.get() + 1));
    if tako_core::claude_mod::monitor_legacy() {
        return run_claude_agents_json_whole(freshness);
    }
    // legacy は #1011 前と同じ「用途を問わず 5 秒 TTL 固定」に戻す
    let max_age = match scan_legacy() {
        true => AgentScanFreshness::Monitoring.max_age(),
        false => freshness.max_age(),
    };
    // 走査は 1 本ずつ（同じ走査先を同時に 2 本起こさない = #168 の型を保つ）
    let mut guard = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let cache = guard.get_or_insert_with(HashMap::new);
    let targets = agent_scan_targets(&AccountsConfig::load().unwrap_or(AccountsConfig {
        accounts: std::collections::BTreeMap::new(),
    }));
    let ledgers = read_scan_ledgers(&targets);
    let scoped = scoped_scan_plan(&targets, &ledgers, scope);
    let result = scan_with_plan(cache, &targets, &scoped, &ledgers, max_age);
    let ScanScope::Session(sid) = scope else {
        return result;
    };
    // 会話 ID で絞った走査に居なければ、台帳の会話 ID が古いだけかもしれない（`/clear` / `/resume`
    // は同じ pid のまま会話 ID が替わる）。全部で引き直して「居ない」を確かめる = 修正前と同じ答え
    if agents_json_has_session(result.as_deref(), sid)
        || scoped.iter().all(|d| *d == ScanDecision::Launch)
    {
        return result;
    }
    let whole = scoped_scan_plan(&targets, &ledgers, &ScanScope::All);
    scan_with_plan(cache, &targets, &whole, &ledgers, max_age)
}

/// 走査の答えにこの会話 ID が居るか（純関数）
fn agents_json_has_session(stdout: Option<&[u8]>, sid: &str) -> bool {
    stdout
        .and_then(|s| serde_json::from_slice::<serde_json::Value>(s).ok())
        .and_then(|v| v.as_array().cloned())
        .is_some_and(|items| items.iter().any(|a| a["sessionId"].as_str() == Some(sid)))
}

/// 走査先ごとの台帳（`TAKO_1011_LEGACY` では読まない）
fn read_scan_ledgers(targets: &[AgentScanTarget]) -> Vec<crate::claude_session::LedgerRead> {
    if scan_legacy() {
        return Vec::new();
    }
    let dirs: Vec<Option<PathBuf>> = targets.iter().map(|t| t.config_dir_path()).collect();
    let mut ledgers = crate::claude_session::read_ledgers(&dirs);
    // 検出力の実証専用の故障注入（#1011 と同じ。実運用では立たない）
    if std::env::var_os("TAKO_1011_INJECT_LEDGER_GAP").is_some() {
        for ledger in ledgers.iter_mut() {
            if let crate::claude_session::LedgerRead::Live(entries) = ledger {
                if !entries.is_empty() {
                    entries.remove(0);
                }
            }
        }
    }
    ledgers
}

/// 範囲で絞った走査計画（#2017）。台帳の行を範囲に居るものだけへ絞ってから #1011 の計画へ渡す
fn scoped_scan_plan(
    targets: &[AgentScanTarget],
    ledgers: &[crate::claude_session::LedgerRead],
    scope: &ScanScope,
) -> Vec<ScanDecision> {
    use std::sync::atomic::Ordering;
    if scan_legacy() {
        return vec![ScanDecision::Launch; targets.len()];
    }
    let trusted = LEDGER_TRUSTED.load(Ordering::Relaxed);
    let plan = match scope {
        ScanScope::All => agents_scan_plan(targets, ledgers, trusted),
        ScanScope::Session(sid) => agents_scan_plan(
            targets,
            &scope_ledgers(ledgers, &|e| e.session_id == *sid),
            trusted,
        ),
        ScanScope::Under(roots) => {
            let roots: std::collections::HashSet<u32> = roots.iter().copied().collect();
            let parents = crate::agents::process_parent_map();
            agents_scan_plan(
                targets,
                &scope_ledgers(ledgers, &|e| {
                    crate::agents::is_descendant_of(e.pid, &roots, &parents)
                }),
                trusted,
            )
        }
    };
    let skipped = plan
        .iter()
        .filter(|d| **d == ScanDecision::SkipProvablyEmpty)
        .count();
    if skipped > 0 {
        SCAN_SKIPS.fetch_add(skipped as u64, Ordering::Relaxed);
        crate::diag::flow_log(&format!(
            "agents 走査: 前段ガードで {skipped}/{} 件の Node 起動を省いた（台帳に{}の live なし）",
            targets.len(),
            match scope {
                ScanScope::All => "",
                ScanScope::Session(_) => "その会話",
                ScanScope::Under(_) => "そのペイン",
            }
        ));
    }
    plan
}

/// 台帳の生きている行を `keep` で絞る（純関数。`Missing` / `Unreadable` はそのまま =
/// 「材料が無い」を「範囲に居ない」と読み替えない）
pub fn scope_ledgers(
    ledgers: &[crate::claude_session::LedgerRead],
    keep: &dyn Fn(&crate::claude_session::SessionEntry) -> bool,
) -> Vec<crate::claude_session::LedgerRead> {
    use crate::claude_session::LedgerRead;
    ledgers
        .iter()
        .map(|read| match read {
            LedgerRead::Live(entries) => {
                LedgerRead::Live(entries.iter().filter(|e| keep(e)).cloned().collect())
            }
            other => other.clone(),
        })
        .collect()
}

/// 計画どおりに走査する（新しいキャッシュは使い回し、古い走査先だけ並行に起こす）
fn scan_with_plan(
    cache: &mut std::collections::HashMap<AgentScanTarget, (std::time::Instant, Option<Vec<u8>>)>,
    targets: &[AgentScanTarget],
    plan: &[ScanDecision],
    ledgers: &[crate::claude_session::LedgerRead],
    max_age: std::time::Duration,
) -> Option<Vec<u8>> {
    let mut outputs: Vec<Option<Option<Vec<u8>>>> = targets
        .iter()
        .zip(plan.iter())
        .map(|(t, decision)| match decision {
            // 省いた走査先は「観測できて 0 件だった」= 成功の空配列（#1011）
            ScanDecision::SkipProvablyEmpty => Some(Some(b"[]".to_vec())),
            ScanDecision::Launch => cache
                .get(t)
                .filter(|(at, _)| at.elapsed() < max_age)
                .map(|(_, v)| v.clone()),
        })
        .collect();
    let stale: Vec<usize> = (0..targets.len())
        .filter(|i| outputs[*i].is_none())
        .collect();
    let launched = launch_scan_targets(stale.iter().map(|i| &targets[*i]));
    let now = std::time::Instant::now();
    for (i, out) in stale.iter().zip(launched) {
        cache.insert(targets[*i].clone(), (now, out.clone()));
        verify_ledger_against(ledgers.get(*i), out.as_deref());
        outputs[*i] = Some(out);
    }
    let outputs: Vec<Option<Vec<u8>>> = outputs.into_iter().map(Option::flatten).collect();
    merge_agents_json(&outputs)
}

/// 走査先を並行に起こす（数えるのは「起こそうとした本数」= #1011 の計測）
fn launch_scan_targets<'a>(
    targets: impl Iterator<Item = &'a AgentScanTarget>,
) -> Vec<Option<Vec<u8>>> {
    use std::sync::atomic::Ordering;
    let targets: Vec<&AgentScanTarget> = targets.collect();
    std::thread::scope(|scope| {
        let handles: Vec<_> = targets
            .iter()
            .map(|t| {
                scope.spawn(move || {
                    SCAN_LAUNCHES.fetch_add(1, Ordering::Relaxed);
                    run_claude_agents_json_for(t)
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().unwrap_or(None))
            .collect()
    })
}

/// 自己検証（#1011）: 起こした走査先について、CLI が台帳の知らない pid を返していないか。
/// 取りこぼしていたら以後ガードを止める（旧挙動へ自動復帰）。**絞る前の台帳**と突き合わせる
fn verify_ledger_against(
    ledger: Option<&crate::claude_session::LedgerRead>,
    stdout: Option<&[u8]>,
) {
    use std::sync::atomic::Ordering;
    let (Some(ledger), Some(stdout)) = (ledger, stdout) else {
        return;
    };
    if scan_legacy() || !LEDGER_TRUSTED.load(Ordering::Relaxed) {
        return;
    }
    let pids = crate::claude_session::agents_json_pids(stdout);
    if !crate::claude_session::agents_source_looks_complete(ledger, &pids) {
        LEDGER_TRUSTED.store(false, Ordering::Relaxed);
        crate::diag::flow_log(
            "agents 走査: 台帳が CLI の結果を取りこぼした（以後は前段ガードを使わない）",
        );
    }
}

/// #2017 以前の形（範囲を問わず全走査先・1 本のキャッシュ）。A/B の `TAKO_2017_LEGACY=1` だけが通る
fn run_claude_agents_json_whole(freshness: AgentScanFreshness) -> Option<Vec<u8>> {
    use std::sync::Mutex;
    use std::time::Instant;
    static CACHE: Mutex<Option<(Instant, Option<Vec<u8>>)>> = Mutex::new(None);
    // legacy は #1011 前と同じ「用途を問わず 5 秒 TTL 固定」に戻す
    let max_age = match scan_legacy() {
        true => AgentScanFreshness::Monitoring.max_age(),
        false => freshness.max_age(),
    };
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, value)) = cache.as_ref() {
        if at.elapsed() < max_age {
            return value.clone();
        }
    }
    let targets = agent_scan_targets(&AccountsConfig::load().unwrap_or(AccountsConfig {
        accounts: std::collections::BTreeMap::new(),
    }));
    let result = run_claude_agents_json_uncached(&targets);
    *cache = Some((Instant::now(), result.clone()));
    result
}

/// 取得結果に許す古さ（Issue #1011）。
///
/// **キャッシュは 1 本のまま**で、許す古さだけを呼び出し側が決める。
/// 用途ごとにキャッシュを分けると「同じ瞬間に 2 本ぶん走査する」形になり
/// Node 起動が倍になる（削るはずのものが増える）。1 本 + 鮮度要求なら
/// UI は監視側の再走査に**相乗り**でき、自分では起こさない
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentScanFreshness {
    /// master の worker 監視（`watch` / `worker_status` / `orchestrator self`）。
    /// 完了検知の遅れが実害になるので watch のポーリング間隔と同じ 5 秒
    Monitoring,
    /// 画面表示・一覧（チャットヘッダの model / ctx% / status、リモートのペイン一覧、
    /// セッションカタログの走査）。`CLAUDE_SESSION_SCAN_INTERVAL` と同じ 30 秒
    Ui,
}

impl AgentScanFreshness {
    pub fn max_age(self) -> std::time::Duration {
        match self {
            Self::Monitoring => std::time::Duration::from_secs(5),
            Self::Ui => std::time::Duration::from_secs(30),
        }
    }
}

/// 前段ガードを丸ごと切って #1011 以前の挙動へ戻す A/B スイッチ。
///
/// 立てると ①全走査先を無条件に起こす ②鮮度要求を無視して 5 秒 TTL 固定 になる
fn scan_legacy() -> bool {
    std::env::var_os("TAKO_1011_LEGACY").is_some()
}

/// 走査 1 件ぶんの判断（純関数の出力。テストで総当たりできる）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScanDecision {
    /// `claude agents --json` を起こす
    Launch,
    /// 台帳が「live な claude は 0 件」と言い切ったので起こさない
    SkipProvablyEmpty,
}

/// 走査計画（純関数。Issue #1011）。
///
/// `ledgers[i]` は `targets[i]` の台帳読み取り結果。`trusted` は台帳が
/// 取りこぼしていないと分かっているか（[`crate::claude_session::agents_source_looks_complete`]
/// が一度でも false になったら以後 false）。
///
/// 省くのは **①明示アカウントで ②その走査先に live な claude が 1 件も居ないと
/// 言い切れる**ときだけ。言い切れるのは 2 通り:
///
/// - 台帳ディレクトリを読めて 0 件（`Live([])`）
/// - 台帳ディレクトリが無く（`Missing`）、**他の走査先で台帳の仕組みが確認できている**
///   （= この claude は台帳を書く → 無い = そのアカウントで一度も起動していない）
///
/// 既定 config dir は [`AgentScanTarget::always_scan`] のとおり常に起こす。
/// これで ①#571 の「既定は必ず観測する」保証と ②台帳の取りこぼし検出の機会が
/// 毎スキャン残る
pub fn agents_scan_plan(
    targets: &[AgentScanTarget],
    ledgers: &[crate::claude_session::LedgerRead],
    trusted: bool,
) -> Vec<ScanDecision> {
    let confirmed = crate::claude_session::mechanism_confirmed(ledgers);
    targets
        .iter()
        .enumerate()
        .map(|(i, target)| {
            let empty = match ledgers.get(i) {
                None => false,
                Some(crate::claude_session::LedgerRead::Missing) => confirmed,
                Some(read) => read.is_provably_empty(),
            };
            match trusted && !target.always_scan() && empty {
                true => ScanDecision::SkipProvablyEmpty,
                false => ScanDecision::Launch,
            }
        })
        .collect()
}

/// 台帳を信頼していいか（プロセス寿命。#1011 の自己検証）。
///
/// 一度でも「起こした CLI が台帳の知らない pid を返した」ら false になり、
/// 以後ガードは働かない（= #1011 以前の挙動へ自動で戻る）。上流が
/// `sessions/` のレイアウトを変えたときに**黙って worker を見失わない**ための逃げ道
static LEDGER_TRUSTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// **起こそうとした**走査の本数（計測用。#1011 の before / after 証拠）。
/// `claude` の実体が PATH に無ければ起動には至らないが、ガードの効きを測る指標としては
/// 「ガードを通り抜けた走査先の数」が正しいのでここで数える
static SCAN_LAUNCHES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// 前段ガードで省いた本数（計測用）
static SCAN_SKIPS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// (起こそうとした本数, 省いた本数, 台帳を信頼しているか)。計測とテストが読む
pub fn agents_scan_counters() -> (u64, u64, bool) {
    use std::sync::atomic::Ordering;
    (
        SCAN_LAUNCHES.load(Ordering::Relaxed),
        SCAN_SKIPS.load(Ordering::Relaxed),
        LEDGER_TRUSTED.load(Ordering::Relaxed),
    )
}

/// 全走査先を（ガードを通してから）並行実行し、`sessionId` で重複排除してマージする。
/// 1 つでも成功すればその結果を返す（全滅時のみ None = 従来の「取得失敗」）
fn run_claude_agents_json_uncached(targets: &[AgentScanTarget]) -> Option<Vec<u8>> {
    use std::sync::atomic::Ordering;

    let legacy = scan_legacy();
    // 台帳の読み取り（`read_dir` + 小さな JSON 数件。Node 起動 1 本の 1/1000 未満）
    let mut ledgers: Vec<crate::claude_session::LedgerRead> = match legacy {
        true => Vec::new(),
        false => {
            let dirs: Vec<Option<PathBuf>> = targets.iter().map(|t| t.config_dir_path()).collect();
            crate::claude_session::read_ledgers(&dirs)
        }
    };
    // 検出力の実証専用の故障注入（#858 と同じ作法）。上流が台帳のレイアウトを変えた状況を
    // 「台帳が CLI の知っている pid を 1 つ知らない」形で作る。実運用では立たない
    if std::env::var_os("TAKO_1011_INJECT_LEDGER_GAP").is_some() {
        for ledger in ledgers.iter_mut() {
            if let crate::claude_session::LedgerRead::Live(entries) = ledger {
                if !entries.is_empty() {
                    entries.remove(0);
                }
            }
        }
    }
    let trusted = !legacy && LEDGER_TRUSTED.load(Ordering::Relaxed);
    let plan = match legacy {
        true => vec![ScanDecision::Launch; targets.len()],
        false => agents_scan_plan(targets, &ledgers, trusted),
    };
    let skipped = plan
        .iter()
        .filter(|d| **d == ScanDecision::SkipProvablyEmpty)
        .count();
    if skipped > 0 {
        SCAN_SKIPS.fetch_add(skipped as u64, Ordering::Relaxed);
        crate::diag::flow_log(&format!(
            "agents 走査: 前段ガードで {skipped}/{} 件の Node 起動を省いた（台帳に live なし）",
            targets.len()
        ));
    }

    let outputs: Vec<Option<Vec<u8>>> = std::thread::scope(|scope| {
        let handles: Vec<_> = targets
            .iter()
            .zip(plan.iter())
            .map(|(t, decision)| {
                scope.spawn(move || match decision {
                    // 省いた走査先は「観測できて 0 件だった」= 成功の空配列。
                    // None（取得失敗）にすると merge の any_ok を汚す
                    ScanDecision::SkipProvablyEmpty => Some(b"[]".to_vec()),
                    ScanDecision::Launch => {
                        SCAN_LAUNCHES.fetch_add(1, Ordering::Relaxed);
                        run_claude_agents_json_for(t)
                    }
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().unwrap_or(None))
            .collect()
    });

    // 自己検証: 起こした走査先について、CLI が台帳の知らない pid を返していないか。
    // 取りこぼしていたら以後ガードを止める（旧挙動へ自動復帰）
    if trusted {
        for ((output, ledger), decision) in outputs.iter().zip(ledgers.iter()).zip(plan.iter()) {
            if *decision != ScanDecision::Launch {
                continue;
            }
            let Some(stdout) = output else { continue };
            let pids = crate::claude_session::agents_json_pids(stdout);
            if !crate::claude_session::agents_source_looks_complete(ledger, &pids) {
                LEDGER_TRUSTED.store(false, Ordering::Relaxed);
                crate::diag::flow_log(
                    "agents 走査: 台帳が CLI の結果を取りこぼした（以後は前段ガードを使わない）",
                );
                break;
            }
        }
    }

    merge_agents_json(&outputs)
}

/// エージェント走査に使う argv。
///
/// POSIX のシェル片は**同じ語を空白で並べたもの**（引用の要る文字を含まないので
/// そのまま連結できる）。1 か所から両方を作ることで、
/// 「シェル片だけ直して argv を忘れた」というずれを構造的に防ぐ（#877）
const AGENTS_SCAN_ARGV: [&str; 3] = ["claude", "agents", "--json"];

/// 走査 1 回ぶんの `CLAUDE_CONFIG_DIR` の扱い（純関数。テスト可能）。
///
/// 返すのは `(POSIX シェル片への前置き, 子プロセスへ設定する値。None = 消す)` で、
/// **同じ意図を 2 通りで表している**:
///
/// - 前置きはログインシェルの rc（direnv 等）に勝つため。rc はコマンド行より先に走るので
///   `Command::env` だけでは負ける（#512 と同型）
/// - env は Windows では**これだけが効く**。シェルを経由しない = 前置きが存在しない（#877）
fn agent_scan_config_dir_env(target: &AgentScanTarget) -> (String, Option<&str>) {
    match target {
        AgentScanTarget::Default => (format!("unset {CLAUDE_CONFIG_DIR_ENV}; "), None),
        AgentScanTarget::ConfigDir(path) => (
            format!("export {CLAUDE_CONFIG_DIR_ENV}={}; ", agent::sh_quote(path)),
            Some(path.as_str()),
        ),
    }
}

/// 単一走査先に対する `claude agents --json` の実行
fn run_claude_agents_json_for(target: &AgentScanTarget) -> Option<Vec<u8>> {
    // **テストビルドでは実 CLI を起こさない**（#944）。claude 本体は起動のたびに
    // `~/.claude.json` を書き戻し `~/.claude/backups/.claude.json.backup.<epoch>` を
    // 積むので、`cargo test` がユーザーの設定ファイルとバックアップを増やしていた
    // （実測: 単体テスト `issue390_finish_worker_statusがprompt未達を検知する` が
    // `claude agents --json` を 1 回起こしていた）。claude が入っていない CI と
    // 同じ「解決できない」経路へ倒すことで、結果もローカル / CI で揃う。
    // 実 CLI を通す検証は統合テスト（`tests/issue877_agents_scan_e2e.rs`）が担う
    // ＝ そちらは lib を非テストビルドで束ねるのでこの分岐に入らない
    #[cfg(test)]
    if !tako_core::paths::issue944_legacy() {
        crate::diag::flow_log("agents 走査: テストビルドでは実 CLI を起こさない（#944）");
        return None;
    }
    run_claude_agents_json_live(target)
}

/// [`run_claude_agents_json_for`] の本体（実 CLI を起こす側）
fn run_claude_agents_json_live(target: &AgentScanTarget) -> Option<Vec<u8>> {
    let (posix_prefix, config_dir) = agent_scan_config_dir_env(target);
    let set_config_dir = |command: &mut std::process::Command| match config_dir {
        None => {
            command.env_remove(CLAUDE_CONFIG_DIR_ENV);
        }
        Some(path) => {
            command.env(CLAUDE_CONFIG_DIR_ENV, path);
        }
    };
    // #2017: 解決済みの実体を直接起こす（ログインシェルの起動と rc の読み込みを省く。1 本の実時間が
    // 0.32 → 0.15 秒 = #2011 の実測）。起こせないと分かったら以後はログインシェルへ戻す
    if let Some(mut command) = direct_agents_scan_command() {
        set_config_dir(&mut command);
        match run_agents_scan(&mut command) {
            ScanRun::Ran(out) => return out,
            ScanRun::NotRunnable(why) => {
                DIRECT_SCAN_BROKEN.store(true, std::sync::atomic::Ordering::Relaxed);
                crate::diag::flow_log(&format!(
                    "agents 走査: claude を直接起こせない（{why}）。以後はログインシェル経由にする"
                ));
            }
        }
    }
    // 「ユーザーの環境で CLI を 1 回走らせる」形は OS で違う（#877。抽象境界 B21）。
    // unix はログインシェル経由（`.app` の痩せた PATH 対策）、Windows は PATH で解決した
    // 実体を直接起動する（`SHELL` も `-l -c` も無いので従来は必ず失敗していた）
    let plan = tako_core::platform::child_cmd::user_env_cli(
        &format!("{posix_prefix}{}", AGENTS_SCAN_ARGV.join(" ")),
        AGENTS_SCAN_ARGV[0],
        &AGENTS_SCAN_ARGV[1..],
    );
    let Some(plan) = plan else {
        crate::diag::flow_log("agents 走査: claude の実体を解決できない（PATH に無い）");
        return None;
    };
    let mut command = plan.command();
    set_config_dir(&mut command);
    match run_agents_scan(&mut command) {
        ScanRun::Ran(out) => out,
        ScanRun::NotRunnable(why) => {
            crate::diag::flow_log(&format!("agents 走査: 子プロセスを起こせない（{why}）"));
            None
        }
    }
}

/// 直接起動が使えないと分かったか（#2017。プロセス寿命。立ったら以後はログインシェル =
/// 修正前の形へ自動で戻る。#1011 の `LEDGER_TRUSTED` と同じ逃げ道）
static DIRECT_SCAN_BROKEN: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// 1 回の走査の結末
enum ScanRun {
    /// 起動できた（`None` = claude 側の異常終了・打ち切り）
    Ran(Option<Vec<u8>>),
    /// そもそも起こせない（起動失敗・126 / 127 = 実行できない / 見つからない）
    NotRunnable(String),
}

/// 走査 1 回（待ちは上限つき）
fn run_agents_scan(command: &mut std::process::Command) -> ScanRun {
    // #1979: 待ちには上限を付ける（`Command::output()` は claude が返らないと永久に待つ。
    // この走査はスマホの一覧（`RemoteAgents`）・セッション再起動の計画から UI スレッドの
    // 同期の dispatch でも届く）。上限は他のエージェント CLI の問い合わせと同じ probe の既定
    let (status, stdout, stderr) = match tako_core::probe::command_output_with_timeout(
        command,
        "claude agents --json",
        tako_core::probe::probe_timeout(),
    ) {
        tako_core::probe::Outcome::Done {
            status,
            stdout,
            stderr,
        } => (status, stdout, stderr),
        tako_core::probe::Outcome::TimedOut { waited, .. } => {
            crate::diag::flow_log(&format!(
                "agents 走査: claude が {} 秒応答しないので打ち切った",
                waited.as_secs()
            ));
            return ScanRun::Ran(None);
        }
        tako_core::probe::Outcome::Failed { reason, .. } => {
            return ScanRun::NotRunnable(reason.to_string());
        }
    };
    if status.success() {
        return ScanRun::Ran(Some(stdout));
    }
    // 126 / 127 = 実行できない / 見つからない（npm の claude の `env node` が node を引けない等）
    if matches!(status.code(), Some(126 | 127)) {
        return ScanRun::NotRunnable(format!("code={:?}", status.code()));
    }
    // 認証切れなど claude 側の異常はここに来る。**出力そのものは診断ログへ出さない**
    // （AGENTS.md の絶対ルール）。残すのは終了コードと長さだけ
    crate::diag::flow_log(&format!(
        "agents 走査: claude が異常終了（code={:?} stdout={}B stderr={}B）",
        status.code(),
        stdout.len(),
        stderr.len()
    ));
    ScanRun::Ran(None)
}

/// 解決済みの `claude` を直接起こす `claude agents --json`（#2017。unix だけ。
/// Windows は抽象境界 B21 が元から直接起動）。
///
/// 解決は #1968 で stale binary 検知から外したのと同じ口（[`crate::stale_binary::launcher_path`] =
/// PATH の走査 + ログインシェルの `command -v` の覚え。PATH の痩せた `.app` でもシェルは 10 分に
/// 1 回まで）。A/B の `TAKO_2017_LEGACY=1` と、直接起こせないと分かった後はログインシェル
#[cfg(unix)]
fn direct_agents_scan_command() -> Option<std::process::Command> {
    if tako_core::claude_mod::monitor_legacy()
        || DIRECT_SCAN_BROKEN.load(std::sync::atomic::Ordering::Relaxed)
    {
        return None;
    }
    let claude = crate::stale_binary::launcher_path()?;
    let mut command = tako_core::platform::child_cmd::ChildCmd {
        program: claude.to_string_lossy().into_owned(),
        args: AGENTS_SCAN_ARGV[1..]
            .iter()
            .map(|a| a.to_string())
            .collect(),
    }
    .command();
    if let Some(path) = direct_scan_path(&claude, std::env::var_os("PATH")) {
        command.env("PATH", path);
    }
    Some(command)
}

#[cfg(not(unix))]
fn direct_agents_scan_command() -> Option<std::process::Command> {
    None
}

/// 直接起こす claude へ渡す PATH（純関数）。実体の置き場を先頭へ足す: npm で入れた claude は
/// `#!/usr/bin/env node` で、node は同じ bin（nvm / Homebrew）に居る。`.app` の痩せた PATH には無い
#[cfg_attr(not(unix), allow(dead_code))]
fn direct_scan_path(
    claude: &std::path::Path,
    inherited: Option<std::ffi::OsString>,
) -> Option<std::ffi::OsString> {
    let dir = claude.parent().filter(|d| !d.as_os_str().is_empty())?;
    let mut dirs = vec![dir.to_path_buf()];
    if let Some(path) = inherited {
        dirs.extend(std::env::split_paths(&path).filter(|d| d != dir));
    }
    std::env::join_paths(dirs).ok()
}

/// 走査結果のマージ（純関数。テスト可能）。
/// 配列としてパースできた出力だけを採用し、`sessionId` の重複は先勝ちで落とす
fn merge_agents_json(outputs: &[Option<Vec<u8>>]) -> Option<Vec<u8>> {
    let mut merged: Vec<serde_json::Value> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut any_ok = false;
    for out in outputs.iter().flatten() {
        let Ok(text) = std::str::from_utf8(out) else {
            continue;
        };
        let Ok(serde_json::Value::Array(items)) = serde_json::from_str::<serde_json::Value>(text)
        else {
            continue;
        };
        any_ok = true;
        for item in items {
            // sessionId が引けないエントリは重複排除できないのでそのまま通す
            match item["sessionId"].as_str() {
                Some(sid) if !sid.is_empty() => {
                    if seen.insert(sid.to_string()) {
                        merged.push(item);
                    }
                }
                _ => merged.push(item),
            }
        }
    }
    if !any_ok {
        return None;
    }
    serde_json::to_vec(&serde_json::Value::Array(merged)).ok()
}

/// `claude agents --json` から指定 session_id の status と ctx% を取得する。
///
/// 呼び出し元は `worker_status` / `orchestrator self` = **master の worker 監視**なので
/// 鮮度は [`AgentScanFreshness::Monitoring`]（5 秒）。完了検知が遅れると実害になる。
///
/// #2017: 起こすのはその会話の claude が居る走査先だけ（[`ScanScope::Session`]）。mod の報告が
/// 新しいペインはそもそもここへ来ない（`claude_mod::monitor_plan`）
pub fn query_agent_status(session_id: &str) -> AgentStatus {
    let Some(stdout) = run_claude_agents_json_scoped(
        AgentScanFreshness::Monitoring,
        &ScanScope::Session(session_id.to_string()),
    ) else {
        return AgentStatus {
            status: "unknown".into(),
            ctx_percent: None,
        };
    };
    let Ok(json_str) = String::from_utf8(stdout) else {
        return AgentStatus {
            status: "unknown".into(),
            ctx_percent: None,
        };
    };
    let Ok(agents) = serde_json::from_str::<serde_json::Value>(&json_str) else {
        return AgentStatus {
            status: "unknown".into(),
            ctx_percent: None,
        };
    };
    let Some(agents) = agents.as_array() else {
        return AgentStatus {
            status: "unknown".into(),
            ctx_percent: None,
        };
    };
    match agents
        .iter()
        .find(|a| a["sessionId"].as_str() == Some(session_id))
    {
        None => AgentStatus {
            status: "gone".into(),
            ctx_percent: None,
        },
        Some(agent) => {
            let status = agent["status"].as_str().unwrap_or("unknown").to_string();
            let ctx_percent = agent["contextPercentUsed"].as_f64().map(|v| v as u32);
            AgentStatus {
                status,
                ctx_percent,
            }
        }
    }
}

#[derive(Debug)]
pub struct AgentStatus {
    pub status: String,
    pub ctx_percent: Option<u32>,
}

#[cfg(test)]
mod tests {
    /// POSIX 形式を固定するスナップショット群なので構文を明示する（#867。
    /// 既定版は動いているシェルを見るので、Windows では PowerShell を返す）
    #[allow(dead_code)]
    const POSIX: crate::launch_cmd::ShellDialect = crate::launch_cmd::ShellDialect::Posix;

    use super::*;

    // --- #1453: プロジェクト専用プロファイルの自動生成と採用 -----------------
    //
    // `config_dir` はテストビルドで必ず隔離先へ倒れる（`test_config_dir`）ので、
    // ここから本番の profiles/ は触れない。キーは `_tako_1453_` 接頭辞で名前空間を切る

    /// 生成の下ごしらえ。projects.yaml へ 1 件登録し、前回の残骸を消す。
    /// 共有の profiles/ を書くので、**呼ぶテストは頭で `run_alone!` を通す**（#3099）
    fn t1453_setup(key: &str, cwd: &str) -> std::sync::MutexGuard<'static, ()> {
        // config_dir はプロセス共有。projects.yaml を書くので直列化する
        let guard = TEST_PROJECT_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        ensure_defaults().expect("隔離先の初期化");
        let path = ProfileKind::Master.path(key).expect("パス");
        assert_shared_profiles_write_alone(&path);
        let _ = std::fs::remove_file(&path);
        ProjectsConfig::mutate(|c| c.add(key.into(), cwd.into(), None)).expect("プロジェクト登録");
        guard
    }

    #[test]
    fn issue1453_自動生成はdefaultから継承しprojectsとcwdだけを差し替える() {
        // プロセス共有の profiles/ を書くので子の中で走らせる（#3099）
        if tako_core::run_alone!(issue1453_自動生成はdefaultから継承しprojectsとcwdだけを差し替える)
        {
            return;
        }
        let key = "_tako_1453_gen_";
        let _guard = t1453_setup(key, "/tmp/_tako_1453_repo_");
        // default 側に「継承されるべき個人設定」を置く
        mutate_profile_of(ProfileKind::Master, "default", |p| {
            p.worker_effort = Some("high".into());
            p.cwd = Some("/tmp/_tako_1453_generic_".into());
            p.prompt_blocks = Some(PromptBlocks {
                append: Some("個人ルール".into()),
                ..Default::default()
            });
        })
        .expect("default の準備");

        let gen = ensure_project_profile(key);
        assert!(gen.created(), "生成されていない: {gen:?}");

        let made = load_profile_of(ProfileKind::Master, key).expect("生成物が読める");
        assert_eq!(
            made.projects.as_deref(),
            Some(&["_tako_1453_gen_".to_string()][..]),
            "管轄が自分のキーになっていない"
        );
        assert_eq!(
            made.cwd.as_deref(),
            Some("/tmp/_tako_1453_repo_"),
            "cwd が projects.yaml の値になっていない（default の汎用 cwd を継いでいる）"
        );
        // 残りは default から継承する（= 素の master と同じ振る舞いのまま）
        assert_eq!(made.worker_effort.as_deref(), Some("high"));
        assert_eq!(
            made.prompt_blocks.and_then(|b| b.append).as_deref(),
            Some("個人ルール"),
            "個人ルールが継承されていない"
        );
    }

    /// #1466: 管轄プロファイルは**一意なときだけ**引ける。
    /// 「候補のどれか 1 つ」を選ぶと、返答が無関係な master へ届く症状が戻る
    #[test]
    fn issue1466_管轄プロファイルは一意なときだけ引ける() {
        // プロセス共有の profiles/ を書くので子の中で走らせる（#3099）
        if tako_core::run_alone!(issue1466_管轄プロファイルは一意なときだけ引ける)
        {
            return;
        }
        let key = "_tako_1466_proj_";
        let _guard = t1453_setup(key, "/tmp/_tako_1466_repo_");
        let rival = "_tako_1466_rival_";
        let _ = std::fs::remove_file(ProfileKind::Master.path(rival).expect("パス"));

        // 管轄するプロファイルが 1 つも無い = 引けない
        assert_eq!(profile_governing_project(key), None, "0 件で引けてしまう");

        // #1453 の自動生成で `projects: [key]` を持つ専用プロファイルができる
        assert!(ensure_project_profile(key).created());
        assert_eq!(
            profile_governing_project(key).as_deref(),
            Some(key),
            "一意な管轄が引けない"
        );

        // 同じキーを管轄する 2 本目ができたら曖昧 = 引かない
        mutate_profile_of(ProfileKind::Master, rival, |p| {
            p.projects = Some(vec![key.to_string()]);
        })
        .expect("2 本目の準備");
        assert_eq!(
            profile_governing_project(key),
            None,
            "曖昧なのに 1 つ選んでいる（#1466 の症状が戻る）"
        );
        let _ = std::fs::remove_file(ProfileKind::Master.path(rival).expect("パス"));

        // 空キー・未登録キーは引かない
        assert_eq!(profile_governing_project(""), None);
        assert_eq!(profile_governing_project("_tako_1466_unknown_"), None);
    }

    #[test]
    fn issue1453_自動生成は冪等で既存を書き換えない() {
        // プロセス共有の profiles/ を書くので子の中で走らせる（#3099）
        if tako_core::run_alone!(issue1453_自動生成は冪等で既存を書き換えない) {
            return;
        }
        let key = "_tako_1453_idem_";
        let _guard = t1453_setup(key, "/tmp/_tako_1453_repo_");
        assert!(ensure_project_profile(key).created());

        // 利用者が後から中身を変えた状態を作る
        mutate_profile_of(ProfileKind::Master, key, |p| {
            p.worker_effort = Some("low".into());
            p.cwd = Some("/tmp/_tako_1453_moved_".into());
        })
        .expect("利用者の編集");

        let again = ensure_project_profile(key);
        assert!(
            matches!(again, ProfileGen::Exists(_)),
            "2 回目が Created になっている（非冪等）: {again:?}"
        );
        let after = load_profile_of(ProfileKind::Master, key).expect("読める");
        assert_eq!(
            after.worker_effort.as_deref(),
            Some("low"),
            "既存プロファイルを上書きしている"
        );
        assert_eq!(after.cwd.as_deref(), Some("/tmp/_tako_1453_moved_"));
    }

    #[test]
    fn issue1453_プロファイル名にできないキーは理由つきで作らない() {
        let _guard = TEST_PROJECT_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        ensure_defaults().expect("隔離先の初期化");
        let gen = ensure_project_profile("a/b");
        match gen {
            ProfileGen::Skipped { reason } => assert!(
                reason
                    .text_in(tako_core::i18n::Lang::Ja)
                    .contains("プロファイル名"),
                "理由が説明になっていない: {reason:?}"
            ),
            other => panic!("不正なキーで生成した: {other:?}"),
        }
    }

    #[test]
    fn issue1453_legacyは生成しない() {
        // env を書き換えるので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(issue1453_legacyは生成しない) {
            return;
        }
        let key = "_tako_1453_legacy_";
        let _guard = t1453_setup(key, "/tmp/_tako_1453_repo_");
        let restore = std::env::var("TAKO_1453_LEGACY").ok();
        std::env::set_var("TAKO_1453_LEGACY", "1");
        let gen = ensure_project_profile(key);
        let bulk = ensure_project_profiles();
        match restore {
            Some(v) => std::env::set_var("TAKO_1453_LEGACY", v),
            None => std::env::remove_var("TAKO_1453_LEGACY"),
        }
        assert!(
            matches!(gen, ProfileGen::Skipped { .. }),
            "legacy で生成した: {gen:?}"
        );
        assert!(bulk.is_empty(), "legacy で一括生成が走った: {bulk:?}");
        assert!(
            !ProfileKind::Master.path(key).expect("パス").is_file(),
            "legacy なのにファイルができている"
        );
    }

    /// #1825 の継承元テスト用の default.yaml（**共有の隔離先ではなく使い捨て dir** に置く。
    /// 共有の profiles/default.yaml を壊すと、並行する他のテストが壊れた default を読む）
    fn t1825_base(body: &[u8]) -> (tako_core::test_residue::ScratchDir, PathBuf) {
        let dir = tako_core::test_residue::ScratchDir::new("issue1825-base");
        assert!(
            dir.path().starts_with(std::env::temp_dir()),
            "一時 dir の外に書こうとしている: {}",
            dir.path().display()
        );
        let path = dir.path().join("default.yaml");
        std::fs::write(&path, body).expect("default.yaml を置ける");
        (dir, path)
    }

    #[test]
    fn issue1825_読める継承元は個人ルールとモデルを返す() {
        let (_dir, path) =
            t1825_base("model: claude-test\nprompt_blocks:\n  append: \"個人\"\n".as_bytes());
        let base = project_profile_base_at(&path).expect("読める");
        assert_eq!(base.model.as_deref(), Some("claude-test"));
        assert_eq!(
            base.prompt_blocks.and_then(|b| b.append).as_deref(),
            Some("個人")
        );
        assert!(
            !tako_core::migration::quarantine_path(&path).exists(),
            "読めるのに退避している"
        );
    }

    /// 壊れた YAML / 型違い（append が列）は `Err` + 中身の退避。default.yaml は触らない
    #[test]
    fn issue1825_読めない継承元は理由と退避先を返し既定へ落とさない() {
        for body in [
            &b"model: m\nprompt_blocks:\n  append: \"PERSONAL\n  prepend: [\n"[..],
            &b"model: m\nprompt_blocks:\n  append: [PERSONAL]\n"[..],
        ] {
            let (_dir, path) = t1825_base(body);
            let err = project_profile_base_at(&path)
                .expect_err("黙って既定へ落としている")
                .text_in(tako_core::i18n::Lang::Ja);
            let kept = tako_core::migration::quarantine_path(&path);
            assert!(
                err.contains(&kept.display().to_string()),
                "理由に退避先が無い: {err}"
            );
            assert_eq!(
                std::fs::read(&kept).expect("退避がある"),
                body,
                "退避の中身が元と違う"
            );
            assert_eq!(
                std::fs::read(&path).expect("元が残る"),
                body,
                "default.yaml を書き換えている"
            );
            // 同じ中身で 2 回目に読んでも写しは増えない（#1819 の共通口の約束）
            let again = project_profile_base_at(&path)
                .expect_err("2 回目も Err")
                .text_in(tako_core::i18n::Lang::Ja);
            assert!(again.contains(&kept.display().to_string()));
            assert!(!tako_core::migration::quarantine_slot_path(&path, 2).exists());
        }
    }

    /// 境界: 空 / 数値の append は**読める**（移行の validate_profile と同じ判定）。
    /// 空は「設定なし」なので継ぐものが無く、数値は serde_yaml が文字列として読む
    #[test]
    fn issue1825_空と数値のappendは読める扱い() {
        let (_dir, empty) = t1825_base(b"");
        let base = project_profile_base_at(&empty).expect("空は設定なし");
        assert!(base.prompt_blocks.is_none());
        assert!(
            crate::migrations::spec(tako_core::migration::SchemaId::Profiles)
                .and_then(|s| s.validate)
                .is_some_and(|v| v("").is_ok())
        );

        let (_dir2, num) = t1825_base(b"prompt_blocks:\n  append: 123\n");
        let base = project_profile_base_at(&num).expect("数値は文字列に読まれる");
        assert_eq!(
            base.prompt_blocks.and_then(|b| b.append).as_deref(),
            Some("123")
        );
        assert!(!tako_core::migration::quarantine_path(&num).exists());
    }

    /// 境界: UTF-8 でない中身は退避の口で写せない（文字列で読む口）が、
    /// それでも既定へ落とさず、default.yaml にも触らない
    #[test]
    fn issue1825_utf8でない継承元も既定へ落とさない() {
        let body = b"model: m\n\xff\xfe\x00broken\n";
        let (_dir, path) = t1825_base(body);
        let err = project_profile_base_at(&path)
            .expect_err("黙って既定へ落としている")
            .text_in(tako_core::i18n::Lang::Ja);
        assert!(err.contains("退避はできなかった"), "{err}");
        assert_eq!(std::fs::read(&path).expect("元が残る"), body);
    }

    #[test]
    fn issue1825_無い継承元は組み込み既定() {
        let dir = tako_core::test_residue::ScratchDir::new("issue1825-absent");
        let base = project_profile_base_at(&dir.path().join("default.yaml")).expect("無い = 既定");
        assert!(base.prompt_blocks.is_none() && base.model.is_none());
    }

    /// #2233: 表示だけの経路は既定値で答えるが、読めないことを黙らない（読むだけ = 退避しない）。
    /// 無い・空・読める・名前が不正は従来どおり黙る
    #[test]
    fn issue2233_表示用の読み込みは読めない理由を返し退避しない() {
        for body in [
            &b"model: m\nprompt_blocks:\n  append: \"P\n  prepend: [\n"[..],
            &b"model: m\nprompt_blocks:\n  append: [P]\n"[..],
            &b"model: m\n\xff\xfe\x00broken\n"[..],
        ] {
            let (_dir, path) = t1825_base(body);
            let (profile, note) = load_for_display_at(ProfileKind::Master, &path);
            let note = note
                .expect("既定値で答えていることを黙っている")
                .text_in(tako_core::i18n::Lang::Ja);
            assert!(
                note.contains(&path.display().to_string()) && note.contains("組み込み既定"),
                "どのファイルか・何で答えたかが無い: {note}"
            );
            assert_eq!(profile.model, None, "既定値で答えていない");
            assert!(
                !path.with_file_name("default.yaml.unreadable.bak").exists(),
                "表示のたびに退避を書いている"
            );
            assert_eq!(std::fs::read(&path).expect("元が残る"), body);
        }
        let (_d1, good) = t1825_base(b"model: m2233\n");
        let (profile, note) = load_for_display_at(ProfileKind::Master, &good);
        assert_eq!((profile.model.as_deref(), note), (Some("m2233"), None));
        let (_d2, empty) = t1825_base(b"");
        assert_eq!(load_for_display_at(ProfileKind::Master, &empty).1, None);
        let absent = tako_core::test_residue::ScratchDir::new("issue2233-absent");
        let (profile, note) =
            load_for_display_at(ProfileKind::Solo, &absent.path().join("default.yaml"));
        assert_eq!(note, None, "無いのは初回の正常な状態");
        assert_eq!(profile.effort, solo_default_profile().effort, "種別の既定");
        assert_eq!(
            load_for_display(ProfileKind::Master, "../x").1,
            None,
            "名前が不正"
        );
    }

    #[test]
    fn issue1825_継承できない理由は黙らせない() {
        use tako_core::i18n::Lang;
        let reason = not_inherited_reason("k", ConfigError::HomeUnresolved);
        let gen = ProfileGen::NotInherited {
            reason: reason.clone(),
        };
        assert_eq!(gen.kind(), "skipped", "応答の語彙は増やさない");
        assert_eq!(gen.warning(), Some(&reason));
        assert_eq!(gen.skip_reason_in(Lang::Ja), Some(reason.text_in(Lang::Ja)));
        assert_eq!(gen.skip_reason_in(Lang::En), Some(reason.text_in(Lang::En)));
        assert_eq!(gen.path(), None);
        let skipped = ProfileGen::Skipped {
            reason: ConfigError::AutoProfileLegacy,
        };
        assert_eq!(skipped.warning(), None, "従来の見送りは警告にしない");
        assert_eq!(
            skipped.skip_reason_in(Lang::En),
            Some(ConfigError::AutoProfileLegacy.text_in(Lang::En))
        );
        for lang in [Lang::Ja, Lang::En] {
            let text = reason.text_in(lang);
            assert!(
                text.contains("tako migrate run") && text.contains("'k'"),
                "直し方が無い: {text}"
            );
        }
    }

    /// #2227: `tako master -<key>` の「見つからない」に足すのは、登録済み・未生成・
    /// 継承元が読めない、の 3 つが揃ったときだけ（他は従来の文のまま）
    #[test]
    fn issue2227_専用プロファイルが無い理由は継承元が読めないときだけ足す() {
        let broken = || {
            Err::<(), ConfigError>(ConfigError::ProfileUnreadable(UnreadableProfile {
                path: "d.yaml".into(),
                cause: UnreadableCause::Read("x".into()),
                quarantine: None,
            }))
        };
        let reason = missing_project_profile_reason_from("k", false, true, broken())
            .expect("登録済み・未生成・継承元が読めない = 理由を足す")
            .text_in(tako_core::i18n::Lang::Ja);
        assert!(
            reason.contains("d.yaml を読めない")
                && reason.contains("tako migrate run")
                && reason.contains("'k'"),
            "理由と直し方が無い: {reason}"
        );
        assert_eq!(
            missing_project_profile_reason_from("k", true, true, broken()),
            None,
            "ファイルがあるなら読めない理由はそのファイル自身のもの"
        );
        assert_eq!(
            missing_project_profile_reason_from("k", false, false, broken()),
            None,
            "未登録の名前は従来どおり「見つからない」だけ"
        );
        assert_eq!(
            missing_project_profile_reason_from("k", false, true, Ok(())),
            None,
            "継承元が読めるなら #1825 の理由ではない"
        );
    }

    /// 汎用の判定は**名前ではなく中身**（`codex` も汎用の入口なので名前決め打ちにしない）
    #[test]
    fn issue1453_汎用判定はprojectsの有無で決まる() {
        let generic = Profile::default();
        assert!(is_generic_profile(&generic), "projects 未指定は汎用");
        let empty = Profile {
            projects: Some(vec![]),
            ..Default::default()
        };
        assert!(is_generic_profile(&empty), "空の projects も汎用");
        let dedicated = Profile {
            projects: Some(vec!["tako".into()]),
            ..Default::default()
        };
        assert!(!is_generic_profile(&dedicated), "projects 付きは専用");
    }

    /// 起動時プロファイルを `launched_as` に、今のプロファイルを `current_name` に持つ
    fn running<'a>(
        current: &'a str,
        launched_as: &'a str,
        launched: &'a Profile,
    ) -> RunningMaster<'a> {
        RunningMaster {
            current_name: current,
            launched_as,
            launched,
        }
    }

    #[test]
    fn issue1453_採用の可否() {
        let generic = Profile::default();
        let target = Profile {
            projects: Some(vec!["tako".into()]),
            ..Default::default()
        };

        // 素の master（汎用で起動）→ 専用は通る
        assert!(matches!(
            decide_adopt(running("default", "default", &generic), "tako", &target),
            AdoptDecision::Adopt { .. }
        ));

        // 同じ名前は冪等（何もしない）
        assert_eq!(
            decide_adopt(running("tako", "default", &generic), "tako", &target),
            AdoptDecision::Unchanged
        );

        // **採用で専用になった master は動ける**（起動は汎用のまま）
        let other = Profile {
            projects: Some(vec!["campus".into()]),
            ..Default::default()
        };
        assert!(
            matches!(
                decide_adopt(running("tako", "default", &generic), "campus", &other),
                AdoptDecision::Adopt { .. }
            ),
            "採用し直せない（対象を取り違えたら詰む）"
        );
        // 汎用へも戻せる
        assert!(matches!(
            decide_adopt(running("tako", "default", &generic), "default", &generic),
            AdoptDecision::Adopt { .. }
        ));

        // **専用プロファイルで起動した** master は拒否し、立て直す手を案内する
        match decide_adopt(running("takodev", "takodev", &target), "campus", &other) {
            AdoptDecision::Refused { reason } => {
                let reason = reason.text_in(tako_core::i18n::Lang::Ja);
                assert!(reason.contains("handoff"), "直し方が無い: {reason}");
                assert!(
                    reason.contains("takodev"),
                    "起動時のプロファイル名が無い: {reason}"
                );
            }
            other => panic!("専用起動の master の乗り換えを通した: {other:?}"),
        }

        // 系統違いは拒否し、揃える 1 コマンドを返す（後任が別系統で立つのを防ぐ）
        let codex_master = Profile {
            master_agent: Some("codex".into()),
            ..Default::default()
        };
        match decide_adopt(running("codex", "codex", &codex_master), "tako", &target) {
            AdoptDecision::Refused { reason } => assert!(
                reason
                    .text_in(tako_core::i18n::Lang::Ja)
                    .contains("--master-agent codex"),
                "揃えるコマンドが無い: {reason:?}"
            ),
            other => panic!("系統違いを通した: {other:?}"),
        }

        // 系統が揃っていれば通る
        let codex_target = Profile {
            master_agent: Some("codex".into()),
            projects: Some(vec!["tako".into()]),
            ..Default::default()
        };
        assert!(matches!(
            decide_adopt(
                running("codex", "codex", &codex_master),
                "tako",
                &codex_target
            ),
            AdoptDecision::Adopt { .. }
        ));
    }

    /// 会話の途中で system prompt は差し替えられない。
    /// 対象プロファイルの prompt が違うときは**採用は通すが黙らない**
    #[test]
    fn issue1453_prompt違いは警告になる() {
        let generic = Profile::default();
        let same = Profile {
            projects: Some(vec!["tako".into()]),
            ..Default::default()
        };
        // default から継承したてなら prompt は一致する（余計な警告を出さない）
        let AdoptDecision::Adopt { warnings } =
            decide_adopt(running("default", "default", &generic), "tako", &same)
        else {
            panic!("採用が通らない");
        };
        assert!(
            !warnings
                .iter()
                .any(|w| matches!(w, crate::ReplyNote::AdoptPromptDiffers { .. })),
            "同じ prompt なのに警告が出ている: {warnings:?}"
        );

        let customized = Profile {
            projects: Some(vec!["tako".into()]),
            prompt_blocks: Some(PromptBlocks {
                append: Some("このプロジェクト固有の掟".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let AdoptDecision::Adopt { warnings } =
            decide_adopt(running("default", "default", &generic), "tako", &customized)
        else {
            panic!("採用が通らない");
        };
        assert!(
            warnings.iter().any(|w| w
                .text_in(tako_core::i18n::Lang::Ja)
                .contains("system prompt")),
            "prompt が違うのに黙っている: {warnings:?}"
        );
    }

    /// 起動コマンドの語彙は 1 実装（#322 の最簡形）。
    /// ここがずれると「片方だけ `-default` が付く」案内が生まれる
    #[test]
    fn issue1453_後任の起動コマンドは最簡形() {
        assert_eq!(
            tako_core::handoff::master_launch_command("default"),
            "tako master"
        );
        assert_eq!(
            tako_core::handoff::master_launch_command("tako"),
            "tako master -tako"
        );
    }

    #[test]
    fn tilde_expansion() {
        let expanded = expand_tilde("~/Documents/test");
        assert!(!expanded.starts_with("~/"));
        assert!(expanded.contains("Documents/test"));
    }

    /// #496: コンフリクト解消プロンプトの雛形は Issue が要求する要素をすべて含む
    #[test]
    fn コンフリクト解消プロンプトの雛形が必須要素を持つ() {
        let t = CONFLICT_RESOLVER_PROMPT;
        for placeholder in [
            "{{repo}}",
            "{{operation}}",
            "{{ours}}",
            "{{theirs}}",
            "{{files}}",
            "{{file_count}}",
        ] {
            assert!(t.contains(placeholder), "{placeholder} が雛形にない");
        }
        // 「勝手に commit / push しない」制約（Issue #496 Part 2 の必須項目）
        assert!(t.contains("commit") && t.contains("push"));
        assert!(t.contains("報告"));
    }

    /// #496: 差し込みは全プレースホルダを解決し、ファイル一覧を箇条書きにする
    #[test]
    fn コンフリクト解消プロンプトの差し込み() {
        let files = vec!["src/a.rs".to_string(), "docs/b.md".to_string()];
        let out = render_conflict_prompt(
            CONFLICT_RESOLVER_PROMPT,
            &ConflictPromptVars {
                repo: "/tmp/demo",
                operation: "merging",
                ours: "main",
                theirs: "feat",
                files: &files,
            },
        );
        assert!(out.contains("/tmp/demo"));
        assert!(out.contains("merging"));
        assert!(out.contains("main"));
        assert!(out.contains("feat"));
        assert!(out.contains("- `src/a.rs`"));
        assert!(out.contains("- `docs/b.md`"));
        assert!(out.contains("2 件"));
        // 差し込み後にプレースホルダが残らない
        assert!(
            !out.contains("{{"),
            "未解決のプレースホルダが残っている:\n{out}"
        );
    }

    /// #496: 未知のプレースホルダを持つカスタム雛形を壊さない（文面差し替えの逃げ道を保つ）
    #[test]
    fn コンフリクト解消プロンプトはカスタム雛形を壊さない() {
        let out = render_conflict_prompt(
            "repo={{repo}} unknown={{whatever}} files:\n{{files}}",
            &ConflictPromptVars {
                repo: "/r",
                operation: "merging",
                ours: "a",
                theirs: "b",
                files: &[],
            },
        );
        assert!(out.starts_with("repo=/r unknown={{whatever}}"));
        // ファイルが空でも空欄にせず、確認方法を書く
        assert!(out.contains("git status"));
    }

    /// テスト用の隔離ディレクトリ（実運用の projects.yaml には絶対に触らない）
    fn isolated_dir(tag: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("tako-issue169-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// n 件のエントリを持つ ProjectsConfig を作る
    fn config_with_entries(n: usize) -> ProjectsConfig {
        let mut config = ProjectsConfig::default();
        for i in 0..n {
            config.add(
                format!("proj-{i:02}"),
                format!("~/Documents/proj-{i:02}"),
                Some(format!(
                    "テスト用プロジェクト {i}（日本語 description: URL https://example.com/{i}）"
                )),
            );
        }
        config
    }

    /// #169 根本原因の実証（その 1）: serde_yaml は空文字列・`projects:` だけの
    /// 部分内容を「0 件」として**成功**パースする（エラーにならない）。
    /// 旧実装の `std::fs::write`（truncate → write）の窓で並行プロセスが読んだ
    /// 空 / 部分ファイルが正常な 0 件と区別できず、0 件ベースの add → save が
    /// 全エントリを消した。この性質が serde_yaml 更新で変わったら気付くための固定
    #[test]
    fn issue_169_empty_and_partial_yaml_parse_as_zero_projects() {
        // 空文字列（truncate 直後の 0 バイトファイル相当）→ Ok(0 件)
        let empty: ProjectsConfig = serde_yaml::from_str("").unwrap();
        assert_eq!(empty.projects.len(), 0);
        // `projects:` ヘッダ行までの部分書き込み相当 → Ok(0 件)
        let partial_header: ProjectsConfig = serde_yaml::from_str("projects:\n").unwrap();
        assert_eq!(partial_header.projects.len(), 0);
        // 値の途中で切れた場合だけはパースエラーになる
        assert!(serde_yaml::from_str::<ProjectsConfig>("projects:\n  tako:\n    cw").is_err());
    }

    /// #169 根本原因の実証（その 2）: 旧実装の消失機序をファイル操作で再現する。
    /// 58 件のファイルに対し「別プロセスの save が truncate した瞬間」を再現すると、
    /// load は Err ではなく Ok(0 件) を返し、その 0 件へ add → save した結果が
    /// 「add した 1 件だけのファイル」= 事故当日の projects.yaml と一致する
    #[test]
    fn issue_169_truncate_window_reproduces_total_loss() {
        let dir = isolated_dir("truncate-window");
        let path = dir.join("projects.yaml");
        config_with_entries(58).save_to(&path).unwrap();

        // 旧 save = std::fs::write は File::create（truncate）→ write の 2 段階。
        // truncate と write の間に他プロセスの load が走った状況を再現する
        drop(std::fs::File::create(&path).unwrap());

        let loaded = ProjectsConfig::load_from(&path).unwrap();
        assert_eq!(
            loaded.projects.len(),
            0,
            "空ファイルが 0 件として成功パースされる（エラーにならない）"
        );

        // 0 件ベースに add → save = 事故の書き込み。結果は 1 件だけのファイル
        let mut lost = loaded;
        lost.add(
            "tako-wt-release".into(),
            "~/Documents/tako-wt-release".into(),
            None,
        );
        lost.save_to(&path).unwrap();
        let after = ProjectsConfig::load_from(&path).unwrap();
        assert_eq!(after.projects.len(), 1, "58 件 → 1 件の全消失が再現された");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #169 修正の固定: mutate_at はアトミック書き込み（tmp + rename）なので
    /// truncate 状態がそもそも発生せず、並行プロセスの add が互いを消さない。
    /// 16 スレッド × 各 4 件 = 64 件の並行 add 後、初期 58 件 + 64 件が全件残る
    #[test]
    fn issue_169_concurrent_mutate_preserves_all_entries() {
        let dir = isolated_dir("concurrent");
        let path = dir.join("projects.yaml");
        config_with_entries(58).save_to(&path).unwrap();

        let mut handles = Vec::new();
        for t in 0..16 {
            let path = path.clone();
            handles.push(std::thread::spawn(move || {
                for i in 0..4 {
                    ProjectsConfig::mutate_at(&path, |config| {
                        config.add(
                            format!("thread-{t:02}-entry-{i}"),
                            format!("~/tmp/t{t}-{i}"),
                            None,
                        );
                    })
                    .unwrap();
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }

        let after = ProjectsConfig::load_from(&path).unwrap();
        assert_eq!(
            after.projects.len(),
            58 + 16 * 4,
            "並行 add で 1 件も消えない（修正前は read-modify-write 競合で消えた）"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #169 修正の固定: 破損 YAML への mutate は Err で中断し、ファイルには
    /// 1 バイトも書かない（バックアップ回転も起こさない）
    #[test]
    fn issue_169_mutate_rejects_corrupted_yaml_without_touching_file() {
        let dir = isolated_dir("corrupted");
        let path = dir.join("projects.yaml");
        // 値の途中で切れた壊れ YAML（truncate 事故や手編集ミス相当）
        let corrupted = "projects:\n  tako:\n    cw";
        std::fs::write(&path, corrupted).unwrap();

        let result = ProjectsConfig::mutate_at(&path, |config| {
            config.add("new".into(), "~/tmp/new".into(), None);
        });
        assert!(result.is_err(), "破損 YAML への add はエラーになる");
        assert!(
            result.unwrap_err().contains("パースに失敗"),
            "パース失敗を明示するエラーメッセージ"
        );
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            corrupted,
            "破損ファイルは 1 バイトも書き換えられない"
        );
        assert!(
            !crate::config_io::backup_path(&path, 1).exists(),
            "書き込みが走っていないのでバックアップも生まれない"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// mutate_at はファイル不在から空で開始してファイルを作る
    /// （ensure_defaults の TOCTOU 置き換えと CLI 初回 add の経路）
    #[test]
    fn mutate_creates_file_when_missing() {
        let dir = isolated_dir("create");
        let path = dir.join("projects.yaml");
        ProjectsConfig::mutate_at(&path, |config| {
            config.add("first".into(), "~/tmp/first".into(), None);
        })
        .unwrap();
        let after = ProjectsConfig::load_from(&path).unwrap();
        assert_eq!(after.projects.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #169: 書き込み前の自動バックアップ。直前世代が .bak.1 に残り、
    /// 誤消去してもロールバックできる
    #[test]
    fn issue_169_backup_generation_on_each_change() {
        let dir = isolated_dir("backup");
        let path = dir.join("projects.yaml");
        config_with_entries(3).save_to(&path).unwrap();
        ProjectsConfig::mutate_at(&path, |config| {
            config.add("added".into(), "~/tmp/added".into(), None);
        })
        .unwrap();

        let backup = crate::config_io::backup_path(&path, 1);
        assert!(backup.is_file(), "変更前の内容が .bak.1 に残る");
        let backed_up = ProjectsConfig::load_from(&backup).unwrap();
        assert_eq!(backed_up.projects.len(), 3, "バックアップは変更前の 3 件");
        let current = ProjectsConfig::load_from(&path).unwrap();
        assert_eq!(current.projects.len(), 4);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #169 横展開: パースできないプロファイルへの mutate_named 相当も
    /// default に丸めて上書きせず Err で中断する（旧実装は unwrap_or_default で
    /// 破損プロファイルを default に丸めて保存 = 設定消失だった）
    #[test]
    fn issue_169_profile_load_from_or_default_fails_loud_on_corruption() {
        let dir = isolated_dir("profile-corrupt");
        let path = dir.join("broken.yaml");
        std::fs::write(&path, "effort: [unclosed").unwrap();
        let result = Profile::load_from_or_default(&path);
        assert!(result.is_err(), "破損プロファイルは default に丸めない");
        // 不在は default から開始できる（初回 set の正当ケース）
        let missing = Profile::load_from_or_default(&dir.join("missing.yaml")).unwrap();
        assert_eq!(missing.effort, Profile::default().effort);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn projects_config_roundtrip() {
        let mut config = ProjectsConfig::default();
        config.add("demo".into(), "~/my-project".into(), Some("テスト".into()));
        let yaml = serde_yaml::to_string(&config).unwrap();
        let back: ProjectsConfig = serde_yaml::from_str(&yaml).unwrap();
        assert_eq!(back.projects.len(), 1);
        assert_eq!(back.projects["demo"].cwd, "~/my-project");
    }

    #[test]
    fn profile_default_values() {
        let p = Profile::default();
        // model 無指定 = claude CLI の既定に委ねる（Issue #27。[1m] を既定にしない）
        assert_eq!(p.model, None);
        assert_eq!(p.effort, "max");
        assert_eq!(p.worker_model_policy, WorkerModelPolicy::Inherit);
        assert!(p.worker_model.is_none());
        assert!(p.worker_effort.is_none());
        assert!(p.delegate_guidance.is_none());
        assert!(p.system_prompt.is_none());
        assert!(p.prompt_blocks.is_none());
        assert!(p.projects.is_none());
    }

    #[test]
    fn profile_default_serializes_without_model() {
        let yaml = serde_yaml::to_string(&Profile::default()).unwrap();
        assert!(!yaml.contains("model:") || yaml.contains("worker_model_policy"));
        assert!(!yaml.contains("claude-opus"));
        assert!(!yaml.contains("[1m]"));
    }

    #[test]
    fn default_profile_yaml_template_parses() {
        let p: Profile = serde_yaml::from_str(DEFAULT_PROFILE_YAML).unwrap();
        assert_eq!(p.model, None);
        assert_eq!(p.effort, "max");
        assert_eq!(p.worker_model_policy, WorkerModelPolicy::Inherit);
    }

    #[test]
    fn profile_roundtrip() {
        let p = Profile {
            model: Some("claude-sonnet-5".into()),
            effort: "high".into(),
            system_prompt: Some("~/my-prompt.md".into()),
            projects: Some(vec!["tako".into(), "demo".into()]),
            ..Default::default()
        };
        let yaml = serde_yaml::to_string(&p).unwrap();
        let back: Profile = serde_yaml::from_str(&yaml).unwrap();
        assert_eq!(back.model.as_deref(), Some("claude-sonnet-5"));
        assert_eq!(back.effort, "high");
        assert_eq!(back.system_prompt.as_deref(), Some("~/my-prompt.md"));
        assert_eq!(back.projects.as_ref().unwrap().len(), 2);
    }

    #[test]
    fn profile_deserialize_minimal() {
        // 旧形式（model 明示）も読める後方互換
        let yaml = "model: claude-opus-4-6[1m]\n";
        let p: Profile = serde_yaml::from_str(yaml).unwrap();
        assert_eq!(p.model.as_deref(), Some("claude-opus-4-6[1m]"));
        assert_eq!(p.effort, "max");
        assert_eq!(p.worker_model_policy, WorkerModelPolicy::Inherit);
        assert!(p.projects.is_none());
    }

    #[test]
    fn profile_deserialize_empty() {
        // model 行が無いファイル = claude 既定
        let yaml = "effort: high\n";
        let p: Profile = serde_yaml::from_str(yaml).unwrap();
        assert_eq!(p.model, None);
        assert_eq!(p.effort, "high");
    }

    #[test]
    fn profile_save_load_roundtrip() {
        let tmp = tako_core::test_residue::ScratchDir::new("orchestrator-profiles");
        let name = "test-roundtrip";
        let path = tmp.join(format!("{name}.yaml"));
        let p = Profile {
            model: Some("test-model".into()),
            effort: "low".into(),
            projects: Some(vec!["a".into()]),
            ..Default::default()
        };
        let yaml = serde_yaml::to_string(&p).unwrap();
        std::fs::write(&path, &yaml).unwrap();
        let loaded: Profile =
            serde_yaml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(loaded.model.as_deref(), Some("test-model"));
        assert_eq!(loaded.projects.as_ref().unwrap(), &["a"]);
    }

    #[test]
    fn worker_model_policy_inherit() {
        let p = Profile {
            model: Some("claude-fable-5".into()),
            effort: "high".into(),
            ..Default::default()
        };
        assert_eq!(p.resolve_worker_model(), Some("claude-fable-5"));
        assert_eq!(p.resolve_worker_effort(), "high");
    }

    #[test]
    fn worker_model_policy_inherit_unspecified() {
        // model 無指定の master → worker も claude 既定
        let p = Profile::default();
        assert_eq!(p.resolve_worker_model(), None);
        assert_eq!(p.model_label(), CLAUDE_DEFAULT_LABEL);
        assert_eq!(p.worker_model_label(), CLAUDE_DEFAULT_LABEL);
    }

    #[test]
    fn worker_model_policy_fixed() {
        let p = Profile {
            model: Some("claude-opus-4-6[1m]".into()),
            effort: "max".into(),
            worker_model_policy: WorkerModelPolicy::Fixed,
            worker_model: Some("claude-sonnet-5".into()),
            worker_effort: Some("medium".into()),
            ..Default::default()
        };
        assert_eq!(p.resolve_worker_model(), Some("claude-sonnet-5"));
        assert_eq!(p.resolve_worker_effort(), "medium");
    }

    #[test]
    fn worker_model_policy_fixed_fallback() {
        let p = Profile {
            model: Some("claude-opus-4-6[1m]".into()),
            effort: "max".into(),
            worker_model_policy: WorkerModelPolicy::Fixed,
            ..Default::default()
        };
        assert_eq!(p.resolve_worker_model(), Some("claude-opus-4-6[1m]"));
        assert_eq!(p.resolve_worker_effort(), "max");
    }

    #[test]
    fn worker_model_policy_delegate() {
        let p = Profile {
            model: Some("claude-fable-5".into()),
            effort: "high".into(),
            worker_model_policy: WorkerModelPolicy::Delegate,
            delegate_guidance: Some("タスクの複雑さで判断".into()),
            ..Default::default()
        };
        assert_eq!(p.resolve_worker_model(), Some("claude-fable-5"));
        assert_eq!(p.resolve_worker_effort(), "high");
    }

    #[test]
    fn worker_model_policy_deserialize() {
        let yaml = "model: claude-fable-5\neffort: high\nworker_model_policy: fixed\nworker_model: claude-sonnet-5\n";
        let p: Profile = serde_yaml::from_str(yaml).unwrap();
        assert_eq!(p.worker_model_policy, WorkerModelPolicy::Fixed);
        assert_eq!(p.worker_model.as_deref(), Some("claude-sonnet-5"));
        assert_eq!(p.resolve_worker_model(), Some("claude-sonnet-5"));
    }

    #[test]
    fn prompt_blocks_deserialize() {
        let yaml = r##"
model: claude-fable-5
effort: high
prompt_blocks:
  disable:
    - no-investigate
  prepend: "# Custom Header"
  append: "# Custom Footer"
  override_blocks:
    behavior: "Custom behavior text"
"##;
        let p: Profile = serde_yaml::from_str(yaml).unwrap();
        let blocks = p.prompt_blocks.unwrap();
        assert_eq!(blocks.disable, vec!["no-investigate"]);
        assert_eq!(blocks.prepend.as_deref(), Some("# Custom Header"));
        assert_eq!(blocks.append.as_deref(), Some("# Custom Footer"));
        assert_eq!(
            blocks.override_blocks.get("behavior").map(|s| s.as_str()),
            Some("Custom behavior text")
        );
    }

    #[test]
    fn parse_prompt_blocks_basic() {
        let text = "<!-- block: a -->\nline1\nline2\n<!-- block: b -->\nline3\n";
        let blocks = parse_prompt_blocks(text);
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].0, "a");
        assert!(blocks[0].1.contains("line1"));
        assert_eq!(blocks[1].0, "b");
        assert!(blocks[1].1.contains("line3"));
    }

    #[test]
    fn build_system_prompt_default() {
        let p = Profile::default();
        let prompt = p.build_from_template(DEFAULT_SYSTEM_PROMPT, "test");
        assert!(prompt.contains("Master Orchestrator Agent"));
        assert!(prompt.contains("Worker Model Policy"));
        // 既定はモデル無指定 = claude CLI の既定（[1m] を含まない）
        assert!(prompt.contains(CLAUDE_DEFAULT_LABEL));
        assert!(!prompt.contains("[1m]"));
        // #292: judgment 二層が model-policy の後に案内されていること。
        // #1477 で**本文は guide `delegation` へ移した**ので、prompt に載るのは
        // 引く条件だけ。全文が在ることは master が到達できる本文の側で確かめる
        let policy_pos = prompt.find("Worker Model Policy").unwrap();
        let judgment_pos = prompt
            .find("Delegation Judgment Criteria")
            .expect("judgment の案内が存在する");
        assert!(judgment_pos > policy_pos, "judgment は model-policy の後");
        assert!(prompt.contains("`delegation`"), "引く条件が無い");
        assert!(
            !prompt.contains("bugfix-rooted"),
            "判断材料の全文が prompt に残っている（#1477）"
        );
        let reachable = master_reachable_text(&p, "test");
        assert!(reachable.contains("Built-in Defaults"));
        assert!(reachable.contains("Survey Frequency Control"));
        assert!(reachable.contains("bugfix-rooted"));
    }

    /// master が到達できる本文の全体（system prompt + 手順書。#1154）。
    ///
    /// 手順の**全文**が在ることを確かめるテストはこちらを見る。prompt に
    /// **インラインで残っている**ことを確かめたいものだけ prompt を直接見る
    fn master_reachable_text(p: &Profile, profile_name: &str) -> String {
        let mut s = p.build_system_prompt(profile_name);
        for g in guide::GUIDES {
            s.push('\n');
            // #1477: 動的 guide（delegation / local-rules）もここで組み立てる
            s.push_str(&p.render_prompt_placeholders(&g.body_raw(p)));
        }
        s
    }

    #[test]
    fn project_resolution_gate_in_default_prompt() {
        let p = Profile::default();
        let prompt = p.build_from_template(DEFAULT_SYSTEM_PROMPT, "test");
        // #1154: 5 段の骨格・Step 0 の道具・分割の規則は prompt にインラインで残す
        assert!(prompt.contains("five steps"));
        assert!(prompt.contains("tako_orchestrator_projects"));
        assert!(prompt.contains("one worker per deliverable"));
        // 手順の全文は手順書（topic `task-intake`）側。引ける本文まで含めて検査する
        let all = master_reachable_text(&p, "test");
        // Step 0 が存在し、Step 1 より前にあること
        let step0_pos = all.find("Step 0").expect("Step 0 が存在する");
        let step1_pos = all.find("Step 1").expect("Step 1 が存在する");
        assert!(step0_pos < step1_pos, "Step 0 は Step 1 より前");
        // 順序制約の主要キーワードが含まれること
        assert!(all.contains("Resolve target projects"));
        assert!(all.contains("high-confidence match"));
        assert!(all.contains("Zero matches"));
        // Step 4 にプロジェクト key 明記の指示があること
        assert!(all.contains("Step 0 resolved"));
    }

    #[test]
    fn project_resolution_gate_survives_append() {
        let p = Profile {
            prompt_blocks: Some(PromptBlocks {
                append: Some("CUSTOM_FOOTER".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let prompt = p.build_from_template(DEFAULT_SYSTEM_PROMPT, "test");
        // append を足しても intake の骨格が消えないこと（#1154 で骨格は要約側に在る）
        assert!(prompt.contains("five steps"));
        assert!(prompt.contains("Task Intake"));
        assert!(prompt.ends_with("CUSTOM_FOOTER"));
    }

    #[test]
    fn build_system_prompt_inherit_model() {
        let p = Profile {
            model: Some("claude-fable-5".into()),
            effort: "high".into(),
            ..Default::default()
        };
        let prompt = p.build_from_template(DEFAULT_SYSTEM_PROMPT, "test");
        assert!(prompt.contains("claude-fable-5"));
        assert!(prompt.contains("high"));
    }

    #[test]
    fn build_system_prompt_fixed_policy() {
        let p = Profile {
            model: Some("claude-opus-4-6[1m]".into()),
            effort: "max".into(),
            worker_model_policy: WorkerModelPolicy::Fixed,
            worker_model: Some("claude-sonnet-5".into()),
            worker_effort: Some("medium".into()),
            ..Default::default()
        };
        let prompt = p.build_from_template(DEFAULT_SYSTEM_PROMPT, "test");
        assert!(prompt.contains("claude-sonnet-5"));
        assert!(prompt.contains("medium"));
        assert!(prompt.contains("fixed model/effort"));
    }

    #[test]
    fn build_system_prompt_delegate_policy() {
        let p = Profile {
            model: Some("claude-opus-4-6[1m]".into()),
            effort: "max".into(),
            worker_model_policy: WorkerModelPolicy::Delegate,
            delegate_guidance: Some("複雑なタスクは Opus、単純なタスクは Sonnet".into()),
            ..Default::default()
        };
        let prompt = p.build_from_template(DEFAULT_SYSTEM_PROMPT, "test");
        // #1477: 委任方針は prompt ではなく guide `delegation` 側にある
        assert!(
            !prompt.contains("複雑なタスクは Opus"),
            "inline に戻っている"
        );
        assert!(prompt.contains("`delegation`"), "引く条件が無い");
        let reachable = master_reachable_text(&p, "test");
        assert!(reachable.contains("Delegation Guidance"));
        assert!(reachable.contains("複雑なタスクは Opus"));
    }

    #[test]
    fn build_system_prompt_disable_block() {
        let p = Profile {
            prompt_blocks: Some(PromptBlocks {
                disable: vec!["no-investigate".into()],
                ..Default::default()
            }),
            ..Default::default()
        };
        let prompt = p.build_from_template(DEFAULT_SYSTEM_PROMPT, "test");
        assert!(!prompt.contains("The Master Does Not Investigate"));
        assert!(prompt.contains("Master Orchestrator Agent"));
    }

    #[test]
    fn build_system_prompt_override_block() {
        let mut overrides = std::collections::BTreeMap::new();
        overrides.insert("behavior".into(), "Custom behavior rules here".into());
        let p = Profile {
            prompt_blocks: Some(PromptBlocks {
                override_blocks: overrides,
                ..Default::default()
            }),
            ..Default::default()
        };
        let prompt = p.build_from_template(DEFAULT_SYSTEM_PROMPT, "test");
        assert!(prompt.contains("Custom behavior rules here"));
        assert!(!prompt.contains("Act on hypotheses"));
    }

    #[test]
    fn build_system_prompt_prepend_append() {
        let p = Profile {
            prompt_blocks: Some(PromptBlocks {
                prepend: Some("PREPEND_MARKER".into()),
                append: Some("APPEND_MARKER".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let prompt = p.build_from_template(DEFAULT_SYSTEM_PROMPT, "test");
        assert!(prompt.starts_with("PREPEND_MARKER"));
        assert!(prompt.ends_with("APPEND_MARKER"));
    }

    #[test]
    fn identity_block_injected() {
        let p = Profile {
            model: Some("claude-fable-5".into()),
            effort: "high".into(),
            worker_model_policy: WorkerModelPolicy::Fixed,
            worker_model: Some("claude-sonnet-5".into()),
            ..Default::default()
        };
        let prompt = p.build_from_template(DEFAULT_SYSTEM_PROMPT, "fable");
        assert!(prompt.contains("Session Identity"));
        assert!(prompt.contains("Profile**: `fable`"));
        assert!(prompt.contains("tako master -fable"));
        assert!(prompt.contains("claude-fable-5"));
        assert!(prompt.contains("fixed"));
        assert!(prompt.contains("claude-sonnet-5"));
    }

    /// default プロファイルの起動コマンド案内は引数なしの最簡形（Issue #322）
    #[test]
    fn issue_322_launch_command_simplest_form() {
        assert_eq!(launch_command("tako master", "default"), "tako master");
        assert_eq!(launch_command("tako solo", "default"), "tako solo");
        assert_eq!(launch_command("tako master", "fable"), "tako master -fable");
        assert_eq!(launch_command("tako solo", "fast"), "tako solo -fast");

        // Session Identity 経由でも -default を見せない
        let p = Profile::default();
        let master_prompt = p.build_from_template(DEFAULT_SYSTEM_PROMPT, "default");
        assert!(master_prompt.contains("Launch command**: `tako master`"));
        assert!(!master_prompt.contains("tako master -default"));
        let solo_prompt = p.build_solo_system_prompt("default");
        assert!(solo_prompt.contains("Launch command**: `tako solo`"));
        assert!(!solo_prompt.contains("tako solo -default"));
    }

    #[test]
    fn identity_block_shows_customizations() {
        let mut overrides = std::collections::BTreeMap::new();
        overrides.insert("behavior".into(), "custom".into());
        let p = Profile {
            prompt_blocks: Some(PromptBlocks {
                disable: vec!["no-investigate".into()],
                override_blocks: overrides,
                prepend: Some("header".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let prompt = p.build_from_template(DEFAULT_SYSTEM_PROMPT, "custom");
        assert!(prompt.contains("disabled: `no-investigate`"));
        assert!(prompt.contains("overridden: `behavior`"));
        assert!(prompt.contains("prepend: あり"));
    }

    #[test]
    fn build_system_prompt_with_worker_agents() {
        let mut agents = std::collections::BTreeMap::new();
        agents.insert(
            "codex".to_string(),
            AgentWorkerConfig {
                model: Some("gpt-5.6-terra".into()),
                effort: Some("medium".into()),
                ..Default::default()
            },
        );
        agents.insert(
            "agy".to_string(),
            AgentWorkerConfig {
                model: Some("Gemini 3.5 Flash (High)".into()),
                skip_permissions: true,
                ..Default::default()
            },
        );
        let p = Profile {
            worker_agent: Some("codex".into()),
            worker_agents: agents,
            ..Default::default()
        };
        let prompt = p.build_from_template(DEFAULT_SYSTEM_PROMPT, "multi");
        assert!(prompt.contains("### Available Worker Agents"));
        assert!(prompt.contains("default agent is **codex**"));
        assert!(prompt.contains("gpt-5.6-terra"));
        assert!(prompt.contains("Gemini 3.5 Flash (High)"));
        assert!(prompt.contains("skip_permissions"));
        // identity にも worker agent 既定が出る
        assert!(prompt.contains("Worker agent**: codex"));
    }

    #[test]
    fn build_system_prompt_without_worker_agents_unchanged() {
        // worker_agent 系が未設定なら従来のプロンプトに新セクション（見出し）は出ない
        // （回帰なし。テンプレ本文にはセクション名への言及があるため見出しで判定する）
        let p = Profile::default();
        let prompt = p.build_from_template(DEFAULT_SYSTEM_PROMPT, "test");
        assert!(!prompt.contains("### Available Worker Agents"));
        assert!(!prompt.contains("Worker agent**:"));
    }

    #[test]
    fn identity_block_not_disableable() {
        let p = Profile {
            prompt_blocks: Some(PromptBlocks {
                disable: vec!["identity".into()],
                ..Default::default()
            }),
            ..Default::default()
        };
        let prompt = p.build_from_template(DEFAULT_SYSTEM_PROMPT, "test");
        assert!(prompt.contains("Session Identity"));
    }

    /// #867: 5 フロー（spawn / git resolve / master / solo / handoff / sessions resume）が
    /// 通る 3 関数すべてで、PowerShell 側に **POSIX 専用の構文が 1 つも残らない**こと。
    ///
    /// 実機の症状は「`TAKO_ORCHESTRATOR_ROLE='worker:x' claude` の先頭語がコマンド名として
    /// 解決できない」だった。ここでは「インライン前置きが代入になっている」「`export` /
    /// `unset` / `$(cat` が消えている」を全関数で機械的に見る
    #[test]
    fn issue867_powershellの起動コマンドにposix構文が残らない() {
        let ps = crate::launch_cmd::ShellDialect::PowerShell;
        let env = EnvPlan {
            exports: vec![("CLAUDE_CONFIG_DIR".into(), "C:\\Users\\x\\.claude-u".into())],
            unsets: vec!["OTHER_VAR".into()],
        };

        // (1) build_worker_cmd = orchestrator spawn / git resolve
        let worker = agent::build_worker_cmd_in(
            &agent::WorkerLaunch {
                agent: WorkerAgent::Claude,
                role: "worker:proj:検証",
                model: Some("claude-opus-5"),
                effort: Some("max"),
                env: &env,
                ..Default::default()
            },
            ps,
        );
        // (2) build_master_cmd = tako master / tako solo / handoff の後任
        let mut p = Profile::default();
        p.env.insert("OTHER_VAR".into(), "v".into());
        let master =
            build_master_cmd_in("master:st867", &p, Path::new("C:\\t\\p.md"), "tako.exe", ps)
                .unwrap();
        // (3) resume_env_prefix_for = sessions resume / registry の resume_command
        let resume_default = crate::transcript::resume_env_prefix_for_in(
            &crate::transcript::TranscriptLocation {
                config_dir: std::path::PathBuf::from("C:\\Users\\x\\.claude"),
                is_default: true,
                path: std::path::PathBuf::from("C:\\Users\\x\\.claude\\t.jsonl"),
            },
            ps,
        );
        let resume_account = crate::transcript::resume_env_prefix_for_in(
            &crate::transcript::TranscriptLocation {
                config_dir: std::path::PathBuf::from("C:\\Users\\x\\.claude-u"),
                is_default: false,
                path: std::path::PathBuf::from("C:\\Users\\x\\.claude-u\\t.jsonl"),
            },
            ps,
        );

        for (name, cmd) in [
            ("build_worker_cmd", &worker),
            ("build_master_cmd", &master),
            ("resume(default)", &resume_default),
            ("resume(account)", &resume_account),
        ] {
            // POSIX 専用の構文が残っていない
            assert!(
                !cmd.contains("export ") && !cmd.contains("unset "),
                "{name}: export / unset が残っている: {cmd}"
            );
            assert!(!cmd.contains("$(cat "), "{name}: cat が残っている: {cmd}");
            // インライン前置き（`VAR=v cmd`）が残っていない = #867 の主症状
            assert!(
                !cmd.contains("TAKO_ORCHESTRATOR_ROLE='") || cmd.contains("$env:"),
                "{name}: インライン前置きのまま: {cmd}"
            );
        }

        // role は代入で引き継がれ、エージェント名がコマンドの先頭語になる
        assert!(
            worker.contains("$env:TAKO_ORCHESTRATOR_ROLE='worker:proj:検証'; claude"),
            "{worker}"
        );
        assert!(
            master.contains("$env:TAKO_ORCHESTRATOR_ROLE='master:st867'; claude"),
            "{master}"
        );
        // env 計画も PowerShell 構文
        assert!(
            worker.contains("$env:CLAUDE_CONFIG_DIR='C:\\Users\\x\\.claude-u'; "),
            "{worker}"
        );
        assert!(
            worker.contains(
                "Remove-Item -LiteralPath 'Env:OTHER_VAR' -ErrorAction SilentlyContinue; "
            ),
            "{worker}"
        );
        assert_eq!(
            resume_default,
            "Remove-Item -LiteralPath 'Env:CLAUDE_CONFIG_DIR' -ErrorAction SilentlyContinue; "
        );
        assert_eq!(
            resume_account,
            "$env:CLAUDE_CONFIG_DIR='C:\\Users\\x\\.claude-u'; "
        );
    }

    /// codex master も PowerShell で解釈できる形になること（`$(cat …)` → Get-Content）。
    /// codex は実機に入っていないので文字列で担保する
    #[test]
    fn issue867_codex_masterのfile読み込みがpowershell構文になる() {
        let ps = crate::launch_cmd::ShellDialect::PowerShell;
        let p = Profile {
            master_agent: Some("codex".into()),
            ..Default::default()
        };
        let cmd =
            build_master_cmd_in("master", &p, Path::new("C:\\t\\p.md"), "tako.exe", ps).unwrap();
        assert!(
            cmd.contains("Get-Content -Raw -LiteralPath 'C:\\t\\p.md'"),
            "{cmd}"
        );
        assert!(!cmd.contains("cat "), "{cmd}");
        assert!(
            cmd.contains("$env:TAKO_ORCHESTRATOR_ROLE='master'; codex"),
            "{cmd}"
        );
    }

    #[test]
    fn master_cmd_without_model() {
        // 既定（master_agent 未指定 = claude）の出力は #127 以前と完全一致（後方互換）
        let p = Profile::default();
        let cmd = build_master_cmd_in("master", &p, Path::new("/tmp/p.md"), "tako", POSIX).unwrap();
        assert_eq!(
            cmd,
            "TAKO_ORCHESTRATOR_ROLE='master' claude --effort max --append-system-prompt-file '/tmp/p.md'"
        );
        assert!(!cmd.contains("--model"));
    }

    /// #2912: claude の master / solo は書けた設定ファイルを起動の行で 1 語で受け取る
    /// （master_account の設定 dir に登録が無くても tako のツールを持つ）。codex は `-c` の一時注入のまま
    #[test]
    fn i2912_masterとsoloは起動の行でtakoのmcpを受け取る() {
        let cfg = "/data/tako/worker-mcp/tako-0022.json";
        let p = Profile::default();
        for (role, head) in [("master", "max"), ("solo", "max")] {
            let cmd = build_master_cmd_in_typed(
                role,
                &p,
                Path::new("/tmp/p.md"),
                "tako",
                Some(cfg),
                POSIX,
            )
            .unwrap();
            assert_eq!(
                cmd,
                format!(
                    "TAKO_ORCHESTRATOR_ROLE='{role}' claude --effort {head} \
                     --append-system-prompt-file '/tmp/p.md' '--mcp-config={cfg}'"
                )
            );
        }
        // None は #2912 前と 1 バイトも変わらない（上の master_cmd_without_model と同じ）
        assert_eq!(
            build_master_cmd_in_typed("master", &p, Path::new("/tmp/p.md"), "tako", None, POSIX)
                .unwrap(),
            "TAKO_ORCHESTRATOR_ROLE='master' claude --effort max --append-system-prompt-file '/tmp/p.md'"
        );
        // PowerShell も 1 語（空白を含む置き場を引用する）
        let spaced = "C:\\Users\\x\\AppData\\Roaming\\tako data\\worker-mcp\\tako-1.json";
        let ps = build_master_cmd_in_typed(
            "master",
            &p,
            Path::new("C:\\t\\p.md"),
            "tako.exe",
            Some(spaced),
            crate::launch_cmd::ShellDialect::PowerShell,
        )
        .unwrap();
        assert!(ps.ends_with(&format!(" '--mcp-config={spaced}'")), "{ps}");
        // codex の master は `-c mcp_servers.tako.*`（#986）のまま。claude の引数は付けない
        let codex = Profile {
            master_agent: Some("codex".into()),
            ..Default::default()
        };
        let cmd = build_master_cmd_in_typed(
            "master",
            &codex,
            Path::new("/tmp/p.md"),
            "/usr/local/bin/tako",
            Some(cfg),
            POSIX,
        )
        .unwrap();
        assert!(!cmd.contains("--mcp-config"), "{cmd}");
        assert!(cmd.contains("mcp_servers.tako.command="), "{cmd}");
    }

    #[test]
    fn master_cmd_with_model() {
        let p = Profile {
            model: Some("claude-opus-4-6[1m]".into()),
            ..Default::default()
        };
        let cmd =
            build_master_cmd_in("master:x", &p, Path::new("/tmp/p.md"), "tako", POSIX).unwrap();
        assert!(cmd.contains("--model 'claude-opus-4-6[1m]'"));
        assert!(cmd.contains("--effort max"));
    }

    #[test]
    fn master_cmd_codex() {
        // codex master: model/effort のネイティブ表記 + MCP 一時注入 + developer_instructions
        let p = Profile {
            master_agent: Some("codex".into()),
            model: Some("gpt-5.6-sol".into()),
            effort: "xhigh".into(),
            // #981: サンドボックス解除は明示 opt-in（この完全一致は「外したとき」の形）
            bypass_sandbox: true,
            ..Default::default()
        };
        let cmd = build_master_cmd_in(
            "master:sol",
            &p,
            Path::new("/tmp/_system_prompt_sol.md"),
            "/usr/local/bin/tako",
            POSIX,
        )
        .unwrap();
        assert_eq!(
            cmd,
            "TAKO_ORCHESTRATOR_ROLE='master:sol' codex \
             --model gpt-5.6-sol \
             -c model_reasoning_effort=xhigh \
             --dangerously-bypass-approvals-and-sandbox \
             -c 'mcp_servers.tako.command=\"/usr/local/bin/tako\"' \
             -c 'mcp_servers.tako.args=[\"mcp\",\"serve\"]' \
             -c 'mcp_servers.tako.env_vars=[\"TAKO_SOCKET\",\"TAKO_TOKEN\",\"TAKO_PANE_ID\",\"TAKO_TAB_ID\",\"TAKO_ORCHESTRATOR_ROLE\"]' \
             -c developer_instructions=\"$(cat /tmp/_system_prompt_sol.md)\""
        );
    }

    #[test]
    fn master_cmd_codex_without_model_quotes_special_paths() {
        // model 未指定は --model を付けず codex 既定に委ねる。
        // 空白入りパス（.app 内の tako CLI 等）は TOML/シェルの二重クオートで守る
        let p = Profile {
            master_agent: Some("codex".into()),
            ..Default::default()
        };
        let cmd = build_master_cmd_in(
            "master",
            &p,
            Path::new("/tmp/pro file.md"),
            "/Applications/tako.app/Contents/Resources/tako bin/tako",
            POSIX,
        )
        .unwrap();
        assert!(!cmd.contains("--model"));
        assert!(cmd.contains(" -c model_reasoning_effort=max"), "{cmd}");
        assert!(cmd.contains(
            r#" -c 'mcp_servers.tako.command="/Applications/tako.app/Contents/Resources/tako bin/tako"'"#
        ));
        assert!(cmd.contains(r#" -c developer_instructions="$(cat '/tmp/pro file.md')""#));
    }

    #[test]
    fn master_agent_validation() {
        // 未指定 → claude（後方互換）
        assert_eq!(
            Profile::default().resolve_master_agent(),
            Ok(WorkerAgent::Claude)
        );
        // codex → OK
        let codex = Profile {
            master_agent: Some("codex".into()),
            ..Default::default()
        };
        assert_eq!(codex.resolve_master_agent(), Ok(WorkerAgent::Codex));
        // agy → master 非対応の明示エラー（worker では使える旨を含む）
        let agy = Profile {
            master_agent: Some("agy".into()),
            ..Default::default()
        };
        let err = agy.resolve_master_agent().unwrap_err();
        assert!(err.contains("master 非対応"), "{err}");
        assert!(err.contains("worker"), "{err}");
        assert!(
            build_master_cmd_in("master", &agy, Path::new("/tmp/p.md"), "tako", POSIX).is_err(),
            "agy はコマンド組み立ても拒否"
        );
        // 不正値 → 対応一覧つきエラー
        let bad = Profile {
            master_agent: Some("gemini".into()),
            ..Default::default()
        };
        let err = bad.resolve_master_agent().unwrap_err();
        assert!(err.contains("master_agent が不正"), "{err}");
        assert!(err.contains("gemini"), "{err}");
    }

    #[test]
    fn codex_master_does_not_leak_model_to_claude_workers() {
        // master が codex のとき、gpt モデル名・codex 用 effort を claude worker へ
        // 継承しない（inherit / delegate / fixed フォールバックの全経路。#127）
        for policy in [
            WorkerModelPolicy::Inherit,
            WorkerModelPolicy::Delegate,
            WorkerModelPolicy::Fixed,
        ] {
            let p = Profile {
                master_agent: Some("codex".into()),
                model: Some("gpt-5.6-sol".into()),
                effort: "xhigh".into(),
                worker_model_policy: policy,
                ..Default::default()
            };
            assert_eq!(p.resolve_worker_model(), None, "policy={policy:?}");
            assert_eq!(p.resolve_worker_effort(), "max", "policy={policy:?}");
        }
        // fixed で worker_model / worker_effort が明示されていればそれを使う（従来通り）
        let fixed = Profile {
            master_agent: Some("codex".into()),
            model: Some("gpt-5.6-sol".into()),
            effort: "xhigh".into(),
            worker_model_policy: WorkerModelPolicy::Fixed,
            worker_model: Some("claude-sonnet-5".into()),
            worker_effort: Some("high".into()),
            ..Default::default()
        };
        assert_eq!(fixed.resolve_worker_model(), Some("claude-sonnet-5"));
        assert_eq!(fixed.resolve_worker_effort(), "high");
    }

    #[test]
    fn master_model_label_reflects_agent() {
        // model 未指定時のラベルは master_agent の CLI 既定を指す
        assert_eq!(
            Profile::default().master_model_label(),
            CLAUDE_DEFAULT_LABEL
        );
        let codex = Profile {
            master_agent: Some("codex".into()),
            ..Default::default()
        };
        assert_eq!(codex.master_model_label(), "(codex CLI default)");
        let with_model = Profile {
            master_agent: Some("codex".into()),
            model: Some("gpt-5.6-sol".into()),
            ..Default::default()
        };
        assert_eq!(with_model.master_model_label(), "gpt-5.6-sol");
    }

    /// solo は build_master_cmd を共用する。既定プロファイルは model 無指定・
    /// effort=high で、TAKO_ORCHESTRATOR_ROLE は 'solo'（suffix 付きは 'solo:<suffix>'）になる。
    #[test]
    fn solo_cmd_uses_solo_role_and_high_effort() {
        let p = solo_default_profile();
        let cmd =
            build_master_cmd_in("solo", &p, Path::new("/tmp/solo.md"), "tako", POSIX).unwrap();
        assert_eq!(
            cmd,
            "TAKO_ORCHESTRATOR_ROLE='solo' claude --effort high --append-system-prompt-file '/tmp/solo.md'"
        );
        assert!(
            !cmd.contains("--model"),
            "model 未指定は claude 既定に委ねる"
        );

        let cmd_suffix =
            build_master_cmd_in("solo:docs", &p, Path::new("/tmp/solo.md"), "tako", POSIX).unwrap();
        assert!(cmd_suffix.contains("TAKO_ORCHESTRATOR_ROLE='solo:docs'"));
        assert!(cmd_suffix.contains("--effort high"));
    }

    /// solo プロファイルでも master_agent: codex が効く（コマンド組み立て共用。#127）
    #[test]
    fn solo_cmd_codex_agent() {
        let p = Profile {
            master_agent: Some("codex".into()),
            effort: "high".into(),
            // #981: 明示 opt-in したときだけサンドボックスが外れる
            bypass_sandbox: true,
            ..Default::default()
        };
        let cmd =
            build_master_cmd_in("solo", &p, Path::new("/tmp/solo.md"), "tako", POSIX).unwrap();
        assert!(cmd.starts_with("TAKO_ORCHESTRATOR_ROLE='solo' codex "));
        assert!(cmd.contains("-c model_reasoning_effort=high"));
        assert!(
            cmd.contains("--dangerously-bypass-approvals-and-sandbox"),
            "codex master/solo は opt-in すれば承認スキップ"
        );
        assert!(cmd.contains("mcp_servers.tako.command"));
    }

    // --- #1068: Remote Control は明示 opt-in（claude だけ） ---------------------

    /// 受け入れ条件 2: opt-in していないと `--remote-control` が付かない
    /// （**既定の挙動は 1 バイトも変わらない**）
    #[test]
    fn claude_masterは既定でremote_controlを付けない() {
        let baseline = Profile::default();
        let cmd = build_master_cmd_in("master:x", &baseline, Path::new("/tmp/p.md"), "tako", POSIX)
            .unwrap();
        assert!(
            !cmd.contains("--remote-control"),
            "既定で会話を外へ同期させてはいけない: {cmd}"
        );
        // 従来の要素は全部そのまま
        assert!(cmd.contains("claude"));
        assert!(cmd.contains("--effort max"));
        assert!(cmd.contains("--append-system-prompt-file"));
    }

    /// 受け入れ条件 1: opt-in したら付く（判定は純粋関数なので env に触らず検証する）
    #[test]
    fn claude_masterはoptinでremote_controlを付ける() {
        let p = Profile {
            remote_control: Some(true),
            ..Default::default()
        };
        // 素の環境（阻害 env 無し）で組み立てた形を直接確かめる
        let facts = crate::claude_remote::EligibilityFacts {
            env: vec![],
            disabled_by_policy: None,
            agent: "claude".into(),
        };
        let decision = crate::claude_remote::decide(p.remote_control_enabled(), &facts);
        assert_eq!(
            decision.flag,
            Some(crate::claude_remote::REMOTE_CONTROL_FLAG),
            "opt-in したのにフラグが決まらない"
        );
        // build_master_cmd_in はプロセス env を見るので、ここでは
        // 「フラグが決まればコマンドの末尾に付く」ことを組み立て側で確かめる
        let cmd =
            build_master_cmd_in("master:x", &p, Path::new("/tmp/p.md"), "tako", POSIX).unwrap();
        // この機の env に阻害要因が無ければ付く。阻害要因がある機でも
        // 「付いていないなら理由がある」ことを同時に確かめる（CI 環境差で落ちない）
        let live = remote_control_decision(&p, WorkerAgent::Claude, &EnvPlan::default());
        assert_eq!(
            cmd.contains("--remote-control"),
            live.enabled(),
            "組み立てと判定が食い違っている: {cmd}"
        );
        assert!(
            live.enabled() || live.blocked.is_some(),
            "付かないなら理由が要る（無言で落とさない）"
        );
    }

    /// 受け入れ条件 3: 不適格な env では付かず、理由が残る（`DISABLE_TELEMETRY` 注入）。
    /// プロファイルの env 経由で注入するので、**プロセス env を汚さずに**検証できる
    #[test]
    fn 不適格な環境ではremote_controlを付けず理由を残す() {
        let mut p = Profile {
            remote_control: Some(true),
            ..Default::default()
        };
        p.env.insert("DISABLE_TELEMETRY".into(), "1".into());
        let cmd =
            build_master_cmd_in("master:x", &p, Path::new("/tmp/p.md"), "tako", POSIX).unwrap();
        assert!(
            !cmd.contains("--remote-control"),
            "不適格な環境でフラグを付けると claude が起動時に落ちる: {cmd}"
        );
        // env の注入自体は従来どおり行われる（起動は成立する）
        assert!(cmd.contains("DISABLE_TELEMETRY"), "{cmd}");
        let decision = master_remote_control_decision(&p).unwrap();
        let blocked = decision.blocked.expect("理由が要る");
        assert_eq!(blocked.kind(), "feature_flags_disabled");
        assert_eq!(blocked.detail(), "DISABLE_TELEMETRY");
    }

    /// codex master には `--remote-control` を渡さない（同名フラグが別物）
    #[test]
    fn codex_masterにはremote_controlを渡さない() {
        for opt_in in [false, true] {
            let p = Profile {
                master_agent: Some("codex".into()),
                remote_control: Some(opt_in),
                ..Default::default()
            };
            let cmd =
                build_master_cmd_in("master:x", &p, Path::new("/tmp/p.md"), "tako", POSIX).unwrap();
            assert!(
                !cmd.contains("--remote-control"),
                "codex の remote-control は自前ホストの app-server 経路で別物: {cmd}"
            );
        }
    }

    /// solo も同じ組み立てを通るので同じ規則で効く（#1068 の対象 4 経路のうち 1 つ）
    #[test]
    fn soloもremote_controlの規則に従う() {
        let off = Profile::default();
        let cmd =
            build_master_cmd_in("solo", &off, Path::new("/tmp/solo.md"), "tako", POSIX).unwrap();
        assert!(!cmd.contains("--remote-control"), "{cmd}");
        let on = Profile {
            remote_control: Some(true),
            ..Default::default()
        };
        let live = remote_control_decision(&on, WorkerAgent::Claude, &EnvPlan::default());
        let cmd_on =
            build_master_cmd_in("solo", &on, Path::new("/tmp/solo.md"), "tako", POSIX).unwrap();
        assert_eq!(
            cmd_on.contains("--remote-control"),
            live.enabled(),
            "{cmd_on}"
        );
    }

    // --- #981: codex のサンドボックス解除は明示 opt-in --------------------------

    /// 受け入れ条件 1: プロファイル無指定の codex master にフラグが**付かない**
    #[test]
    fn codex_masterは既定でサンドボックスを外さない() {
        for (label, profile) in [
            (
                "master",
                Profile {
                    master_agent: Some("codex".into()),
                    ..Default::default()
                },
            ),
            (
                "solo",
                Profile {
                    master_agent: Some("codex".into()),
                    effort: "high".into(),
                    ..Default::default()
                },
            ),
        ] {
            let cmd =
                build_master_cmd_in("master:x", &profile, Path::new("/tmp/p.md"), "tako", POSIX)
                    .unwrap();
            assert!(
                !cmd.contains("--dangerously-bypass-approvals-and-sandbox"),
                "{label}: 既定でサンドボックスを外してはいけない: {cmd}"
            );
            // 起動そのものは従来どおり成立する（MCP 注入・prompt 注入は変えていない）
            assert!(cmd.contains("mcp_servers.tako.command"), "{label}");
            assert!(cmd.contains("developer_instructions"), "{label}");
        }
    }

    /// 受け入れ条件 2: 明示 opt-in したときだけ付く（両方向）
    #[test]
    fn codex_masterは明示optinでだけサンドボックスを外す() {
        let flag = "--dangerously-bypass-approvals-and-sandbox";
        for (bypass, expected) in [(false, false), (true, true)] {
            let p = Profile {
                master_agent: Some("codex".into()),
                bypass_sandbox: bypass,
                ..Default::default()
            };
            let cmd =
                build_master_cmd_in("master:x", &p, Path::new("/tmp/p.md"), "tako", POSIX).unwrap();
            assert_eq!(
                cmd.contains(flag),
                expected,
                "bypass_sandbox={bypass} のとき contains={expected} を期待: {cmd}"
            );
        }
    }

    /// 受け入れ条件 6: claude master には元からこのフラグが無い（非対称の解消）
    #[test]
    fn claude_masterにはサンドボックスのフラグが無い() {
        for bypass in [false, true] {
            let p = Profile {
                bypass_sandbox: bypass,
                ..Default::default()
            };
            let cmd =
                build_master_cmd_in("master:x", &p, Path::new("/tmp/p.md"), "tako", POSIX).unwrap();
            assert!(
                !cmd.contains("--dangerously-bypass-approvals-and-sandbox"),
                "claude に codex のフラグを渡してはいけない（bypass_sandbox={bypass}）: {cmd}"
            );
        }
    }

    /// 受け入れ条件 3: 起動ログの 1 行は日英で固定（表示言語グローバルに触らず検査する）
    #[test]
    fn サンドボックス状態の行は日英で固定されている() {
        let on = sandbox_bypass_line(true);
        assert!(on.ja().contains("解除"), "{}", on.ja());
        assert!(
            on.ja()
                .contains("--dangerously-bypass-approvals-and-sandbox"),
            "何が外れているかをフラグ名で示す: {}",
            on.ja()
        );
        assert!(on.en().contains("Sandbox: disabled"), "{}", on.en());
        let off = sandbox_bypass_line(false);
        assert!(off.ja().contains("codex の既定"), "{}", off.ja());
        assert!(off.en().contains("codex defaults kept"), "{}", off.en());
        // 外し方の案内は最簡形（#322）
        assert_eq!(
            sandbox_bypass_hint_command("sol"),
            "tako orchestrator profiles set sol --bypass-sandbox true"
        );
    }

    /// worker 側も既定では bypass しない（ユーザーの確定方針）。
    /// codex は承認スキップとサンドボックス解除が同一フラグなので、
    /// skip_permissions だけではフラグが 1 つも付かない
    #[test]
    fn codex_workerは既定でサンドボックスを外さない() {
        let p = Profile::default();
        let launch = p.resolve_agent_launch(WorkerAgent::Codex, None, None);
        assert!(
            launch.skip_permissions,
            "既定の skip_permissions は従来どおり"
        );
        assert!(!launch.allow_sandbox_bypass, "既定で解除は許可しない");
        let cmd = agent::build_worker_cmd_in(
            &agent::WorkerLaunch {
                agent: WorkerAgent::Codex,
                role: "worker:p",
                skip_permissions: launch.skip_permissions,
                allow_sandbox_bypass: launch.allow_sandbox_bypass,
                ..Default::default()
            },
            POSIX,
        );
        assert!(
            !cmd.contains("--dangerously-bypass-approvals-and-sandbox"),
            "既定の codex worker はサンドボックスを外さない: {cmd}"
        );

        // opt-in すると従来どおり付く
        let p_opt = Profile {
            bypass_sandbox: true,
            ..Default::default()
        };
        let launch_opt = p_opt.resolve_agent_launch(WorkerAgent::Codex, None, None);
        assert!(launch_opt.allow_sandbox_bypass);
        let cmd_opt = agent::build_worker_cmd_in(
            &agent::WorkerLaunch {
                agent: WorkerAgent::Codex,
                role: "worker:p",
                skip_permissions: launch_opt.skip_permissions,
                allow_sandbox_bypass: launch_opt.allow_sandbox_bypass,
                ..Default::default()
            },
            POSIX,
        );
        assert!(
            cmd_opt.contains("--dangerously-bypass-approvals-and-sandbox"),
            "opt-in した codex worker は従来と同じ: {cmd_opt}"
        );
    }

    /// claude / agy worker は `--dangerously-skip-permissions`（サンドボックスを
    /// 外すフラグではない）なので bypass_sandbox に左右されない = 回帰ゼロ
    #[test]
    fn claudeとagyのworkerはbypass_sandboxに左右されない() {
        for agent in [WorkerAgent::Claude, WorkerAgent::Agy] {
            let mut cmds = Vec::new();
            for bypass in [false, true] {
                cmds.push(agent::build_worker_cmd_in(
                    &agent::WorkerLaunch {
                        agent,
                        role: "worker:p",
                        skip_permissions: true,
                        allow_sandbox_bypass: bypass,
                        ..Default::default()
                    },
                    POSIX,
                ));
            }
            assert_eq!(cmds[0], cmds[1], "{agent:?} のコマンドが変わってはいけない");
            assert!(
                cmds[0].contains("--dangerously-skip-permissions"),
                "{agent:?}: {}",
                cmds[0]
            );
            assert!(
                !cmds[0].contains("--dangerously-bypass-approvals-and-sandbox"),
                "{agent:?}: codex のフラグを渡してはいけない: {}",
                cmds[0]
            );
        }
    }

    #[test]
    fn worker_cmd_model_optional() {
        // #120 のエージェント抽象化でモデル名のクオートは安全文字のみなら省く形へ
        // 変わった（シェル解釈後は従来と等価）
        let with =
            build_worker_claude_cmd_in("worker:demo", Some("claude-sonnet-5"), "high", POSIX);
        assert_eq!(
            with,
            "TAKO_ORCHESTRATOR_ROLE='worker:demo' claude --model claude-sonnet-5 --effort high"
        );
        let without = build_worker_claude_cmd_in("worker:demo", None, "max", POSIX);
        assert_eq!(
            without,
            "TAKO_ORCHESTRATOR_ROLE='worker:demo' claude --effort max"
        );
    }

    #[test]
    fn resolve_worker_agent_priority() {
        // 明示指定 > プロファイル既定 > claude
        let p = Profile::default();
        assert_eq!(p.resolve_worker_agent(None), Ok(WorkerAgent::Claude));
        assert_eq!(
            p.resolve_worker_agent(Some("codex")),
            Ok(WorkerAgent::Codex)
        );

        let p2 = Profile {
            worker_agent: Some("agy".into()),
            ..Default::default()
        };
        assert_eq!(p2.resolve_worker_agent(None), Ok(WorkerAgent::Agy));
        assert_eq!(
            p2.resolve_worker_agent(Some("codex")),
            Ok(WorkerAgent::Codex),
            "spawn の明示指定がプロファイル既定より優先"
        );
    }

    #[test]
    fn resolve_worker_agent_rejects_unknown() {
        let p = Profile::default();
        let err = p.resolve_worker_agent(Some("gemini")).unwrap_err();
        assert!(err.contains("claude / codex / agy"));

        // プロファイル既定が不正な場合も spawn 時に診断つきエラー
        let p2 = Profile {
            worker_agent: Some("cursor".into()),
            ..Default::default()
        };
        let err2 = p2.resolve_worker_agent(None).unwrap_err();
        assert!(err2.contains("worker_agent が不正"));
    }

    #[test]
    fn resolve_agent_launch_claude_keeps_legacy_resolution() {
        // claude は worker_agents 未設定なら従来の worker_model_policy 解決を維持
        let p = Profile {
            model: Some("claude-fable-5".into()),
            effort: "high".into(),
            ..Default::default()
        };
        let launch = p.resolve_agent_launch(WorkerAgent::Claude, None, None);
        assert_eq!(launch.model.as_deref(), Some("claude-fable-5"));
        assert_eq!(launch.effort.as_deref(), Some("high"));
        assert!(!launch.skip_permissions);
        assert!(launch.extra_args.is_empty());

        // 明示指定が最優先
        let launch2 =
            p.resolve_agent_launch(WorkerAgent::Claude, Some("claude-sonnet-5"), Some("low"));
        assert_eq!(launch2.model.as_deref(), Some("claude-sonnet-5"));
        assert_eq!(launch2.effort.as_deref(), Some("low"));
    }

    #[test]
    fn resolve_agent_launch_claude_worker_agents_overrides_policy() {
        // worker_agents.claude はポリシー解決より優先（args / skip_permissions も有効）
        let mut agents = std::collections::BTreeMap::new();
        agents.insert(
            "claude".to_string(),
            AgentWorkerConfig {
                model: Some("claude-haiku-4-5".into()),
                effort: Some("low".into()),
                skip_permissions: true,
                args: vec!["--verbose".into()],
            },
        );
        let p = Profile {
            model: Some("claude-fable-5".into()),
            worker_agents: agents,
            ..Default::default()
        };
        let launch = p.resolve_agent_launch(WorkerAgent::Claude, None, None);
        assert_eq!(launch.model.as_deref(), Some("claude-haiku-4-5"));
        assert_eq!(launch.effort.as_deref(), Some("low"));
        assert!(launch.skip_permissions);
        assert_eq!(launch.extra_args, vec!["--verbose".to_string()]);
    }

    /// setup が作る既定のプロファイル（inherit + worker_agents.claude.effort: high。#2891 の再現の土台）
    fn setup_default_2891() -> Profile {
        let mut agents = std::collections::BTreeMap::new();
        agents.insert(
            "claude".to_string(),
            AgentWorkerConfig {
                effort: Some("high".into()),
                ..Default::default()
            },
        );
        Profile {
            master_agent: Some("claude".into()),
            effort: "high".into(),
            worker_agent: Some("claude".into()),
            worker_agents: agents,
            ..Default::default()
        }
    }

    #[test]
    fn plan_worker_launch_はアカウントなしで解決と同じ値を返す_2891() {
        // アカウントを参照しないプロファイルは accounts.yaml を読まない（純粋に解決だけ）
        let mut p = setup_default_2891();
        p.worker_agents.get_mut("claude").expect("claude").effort = Some("medium".into());
        let plan = p
            .plan_worker_launch_typed(None, None, None, None)
            .expect("解決できる");
        assert_eq!(plan.account_name, None);
        assert_eq!(
            plan.launch,
            p.resolve_agent_launch(WorkerAgent::Claude, None, None)
        );
        assert_eq!(plan.launch.effort.as_deref(), Some("medium"));
        assert_eq!(plan.launch.effort_source, LaunchValueSource::AgentConfig);
        // ポリシーの段だけの値は high のまま（#2891 の食い違いの元）
        assert_eq!(p.resolve_worker_effort(), "high");
        // 系統の指定は spawn --agent と同じ
        let codex = p
            .plan_worker_launch_typed(Some("codex"), None, None, None)
            .expect("codex");
        assert_eq!(codex.launch.agent, WorkerAgent::Codex);
        assert_eq!(codex.launch.effort_source, LaunchValueSource::CliDefault);
        // 不正な系統名は系統の段の断り
        assert!(matches!(
            p.plan_worker_launch_typed(Some("nope"), None, None, None),
            Err(WorkerLaunchPlanError::Agent(_))
        ));
    }

    #[test]
    fn unused_worker_settings_はポリシーと上の段と系統で拾い使われるときは拾わない_2891() {
        let unused = |p: &Profile| {
            let plan = p
                .plan_worker_launch_typed(None, None, None, None)
                .expect("解決できる");
            p.unused_worker_settings(&plan)
        };
        // 再現 1: inherit に worker_effort → ポリシーで使われない（spawn は worker_agents の high）
        let mut p = setup_default_2891();
        p.worker_effort = Some("medium".into());
        let got = unused(&p);
        assert_eq!(got.len(), 1, "{got:#?}");
        assert_eq!(got[0].field, WorkerLaunchField::Effort);
        assert_eq!(got[0].reason, UnusedWorkerReason::Policy);
        assert_eq!(got[0].effective.as_deref(), Some("high"));
        assert_eq!(got[0].source, LaunchValueSource::AgentConfig);
        assert!(got[0].agent_config_fixes());
        assert_eq!(got[0].fix_value(), Some("medium"));
        // delegate も同じ理由
        p.worker_model_policy = WorkerModelPolicy::Delegate;
        p.worker_model = Some("claude-sonnet-x".into());
        let got = unused(&p);
        assert_eq!(got.len(), 2, "{got:#?}");
        assert!(got.iter().all(|u| u.reason == UnusedWorkerReason::Policy));
        // fixed でも worker_agents.claude.effort が先 → effort だけ上の段で使われない（model は使われる）
        p.worker_model_policy = WorkerModelPolicy::Fixed;
        let got = unused(&p);
        assert_eq!(got.len(), 1, "{got:#?}");
        assert_eq!(got[0].field, WorkerLaunchField::Effort);
        assert_eq!(got[0].reason, UnusedWorkerReason::Shadowed);
        // 上の段を外すと fixed の値がそのまま使われる = 何も拾わない
        p.worker_agents.clear();
        assert_eq!(unused(&p), Vec::new());
        // 既定の worker が codex: claude の語彙は渡さない（直し方に値を写さない）
        p.worker_agent = Some("codex".into());
        let got = unused(&p);
        assert_eq!(got.len(), 2, "{got:#?}");
        assert!(got
            .iter()
            .all(|u| u.reason == UnusedWorkerReason::NotInherited && u.fix_value().is_none()));
        // 何も書いていなければ何も拾わない
        assert_eq!(unused(&setup_default_2891()), Vec::new());
    }

    #[test]
    fn resolve_agent_launch_codex_uses_agent_config() {
        let mut agents = std::collections::BTreeMap::new();
        agents.insert(
            "codex".to_string(),
            AgentWorkerConfig {
                model: Some("gpt-5.6-terra".into()),
                effort: Some("medium".into()),
                ..Default::default()
            },
        );
        let p = Profile {
            model: Some("claude-fable-5".into()), // master のモデルは codex に波及しない
            worker_agents: agents,
            ..Default::default()
        };
        let launch = p.resolve_agent_launch(WorkerAgent::Codex, None, None);
        assert_eq!(launch.model.as_deref(), Some("gpt-5.6-terra"));
        assert_eq!(launch.effort.as_deref(), Some("medium"));

        // 明示指定が最優先
        let launch2 = p.resolve_agent_launch(WorkerAgent::Codex, Some("gpt-5.6-luna"), None);
        assert_eq!(launch2.model.as_deref(), Some("gpt-5.6-luna"));
    }

    #[test]
    fn resolve_agent_launch_non_claude_defaults_to_cli() {
        // worker_agents 未設定の codex / agy は CLI 既定（model / effort とも None）。
        // master の model・effort（claude 用）は波及しない
        let p = Profile {
            model: Some("claude-fable-5".into()),
            effort: "max".into(),
            ..Default::default()
        };
        for agent in [WorkerAgent::Codex, WorkerAgent::Agy] {
            let launch = p.resolve_agent_launch(agent, None, None);
            assert_eq!(launch.model, None, "{agent:?} は CLI 既定");
            assert_eq!(
                launch.effort, None,
                "{agent:?} に claude の effort を波及させない"
            );
            assert!(launch.skip_permissions, "{agent:?} は既定で承認スキップ");
        }
        // claude は既定で承認あり
        let launch_claude = p.resolve_agent_launch(WorkerAgent::Claude, None, None);
        assert!(!launch_claude.skip_permissions, "claude は既定で承認あり");
    }

    // ─── #1013: claude 語彙のモデル既定を他系統へ渡さない ───────────────
    //
    // 実発生は「profile（worker_model: claude-opus-5）+ アカウント
    // （default_model: claude-opus-5）の master が agent=codex・model 省略で spawn」→
    // `codex --model claude-opus-5 …`。アカウント既定が spawn の明示指定と
    // **同じ段**に混ざっていたのが原因。新旧の A/B は `legacy` 引数で取る
    // （env を触るテストは並列で競合する。#608 / #807）

    /// #1013 の再現条件をそのまま持つプロファイル（claude 語彙の既定 2 段）
    fn profile_1013(codex_cfg: Option<AgentWorkerConfig>) -> Profile {
        let mut agents = std::collections::BTreeMap::new();
        if let Some(cfg) = codex_cfg {
            agents.insert("codex".to_string(), cfg);
        }
        Profile {
            model: Some("claude-fable-5-1".into()),
            effort: "high".into(),
            worker_model_policy: WorkerModelPolicy::Fixed,
            worker_model: Some("claude-opus-5".into()),
            worker_effort: Some("max".into()),
            worker_agents: agents,
            ..Default::default()
        }
    }

    /// 実発生のアカウント既定（claude 語彙）
    const ACCOUNT_1013: AccountDefaults<'static> = AccountDefaults {
        model: Some("claude-opus-5"),
        effort: None,
    };

    /// 起動コマンドまで組んで確かめる（`model_source` のラベルだけを見ると
    /// 「出どころは正しいが値が漏れる」形を素通りする）
    fn worker_cmd_of(launch: &ResolvedWorkerLaunch) -> String {
        agent::build_worker_cmd_in(
            &agent::WorkerLaunch {
                agent: launch.agent,
                role: "worker:demo",
                model: launch.model.as_deref(),
                effort: launch.effort.as_deref(),
                skip_permissions: launch.skip_permissions,
                allow_sandbox_bypass: launch.allow_sandbox_bypass,
                remote_control: launch.remote_control,
                extra_args: &launch.extra_args,
                // #1013 はモデル / effort の語彙だけを見るので MCP 注入は入れない
                // （注入そのものは #986 のテストが見る）
                tako_bin: None,
                mcp_settings: None,
                mcp_config: None,
                mcp_codex_off: &[],
                env: &EMPTY_ENV_PLAN,
                resume: None,
            },
            crate::launch_cmd::ShellDialect::Posix,
        )
    }

    #[test]
    fn i1013_codex_はアカウントの_claude_モデル既定を受け取らない() {
        // 受け入れ条件 1: model 省略の codex spawn に --model が付かない
        let p = profile_1013(Some(AgentWorkerConfig {
            effort: Some("medium".into()),
            skip_permissions: true,
            ..Default::default()
        }));
        // spawn が実際に通る入口（env を読む公開 API）でも確かめる。
        // これが `TAKO_1013_LEGACY=1` を付けた実行で落ちる = A/B の旧アーム
        let via_public =
            p.resolve_agent_launch_with_account(WorkerAgent::Codex, None, None, ACCOUNT_1013);
        assert_eq!(
            via_public.model, None,
            "spawn の入口でも claude 語彙を渡さない（TAKO_1013_LEGACY=1 なら落ちる）"
        );
        let launch = p.resolve_agent_launch_in(WorkerAgent::Codex, None, None, ACCOUNT_1013, false);
        assert_eq!(launch, via_public, "既定は新挙動（legacy=false）と同じ");
        assert_eq!(launch.model, None, "codex は CLI 既定に委ねる");
        assert_eq!(launch.model_source, LaunchValueSource::CliDefault);
        // effort は worker_agents.codex の設定（codex のネイティブ表記）が残る
        assert_eq!(launch.effort.as_deref(), Some("medium"));
        assert_eq!(launch.effort_source, LaunchValueSource::AgentConfig);
        let cmd = worker_cmd_of(&launch);
        assert!(!cmd.contains("--model"), "--model 自体を付けない: {cmd}");
        assert!(
            !cmd.contains("claude-opus-5"),
            "claude 語彙が漏れている: {cmd}"
        );
        assert!(
            cmd.contains("codex -c model_reasoning_effort=medium"),
            "codex の効果指定は残る: {cmd}"
        );
    }

    #[test]
    fn i1013_旧挙動は実発生と同じコマンドを組む() {
        // A/B の旧アーム（= TAKO_1013_LEGACY=1）。Issue の観測と同じ文字列になる
        let p = profile_1013(Some(AgentWorkerConfig {
            effort: Some("medium".into()),
            skip_permissions: true,
            ..Default::default()
        }));
        let legacy = p.resolve_agent_launch_in(WorkerAgent::Codex, None, None, ACCOUNT_1013, true);
        assert_eq!(legacy.model.as_deref(), Some("claude-opus-5"));
        assert_eq!(legacy.model_source, LaunchValueSource::Account);
        let cmd = worker_cmd_of(&legacy);
        assert!(
            cmd.contains("codex --model claude-opus-5 -c model_reasoning_effort=medium"),
            "#1013 の観測を再現する: {cmd}"
        );
    }

    #[test]
    fn i1013_per_agent_のモデル設定は使われる() {
        // 受け入れ条件 2: worker_agents.codex.model はアカウント既定に負けない
        let p = profile_1013(Some(AgentWorkerConfig {
            model: Some("gpt-5.6-sol".into()),
            effort: Some("medium".into()),
            skip_permissions: true,
            ..Default::default()
        }));
        let launch = p.resolve_agent_launch_in(WorkerAgent::Codex, None, None, ACCOUNT_1013, false);
        assert_eq!(launch.model.as_deref(), Some("gpt-5.6-sol"));
        assert_eq!(launch.model_source, LaunchValueSource::AgentConfig);
        let cmd = worker_cmd_of(&launch);
        assert!(cmd.contains("codex --model gpt-5.6-sol"), "{cmd}");
        // 明示指定は per-agent 設定より強い（優先順位の確認）
        let explicit = p.resolve_agent_launch_in(
            WorkerAgent::Codex,
            Some("gpt-5.6-luna"),
            None,
            ACCOUNT_1013,
            false,
        );
        assert_eq!(explicit.model.as_deref(), Some("gpt-5.6-luna"));
        assert_eq!(explicit.model_source, LaunchValueSource::Explicit);
    }

    #[test]
    fn i1013_agy_も同じ規則で守られる() {
        // 受け入れ条件 3: agy でも claude 語彙の既定は渡らない。
        // agy の effort は low|medium|high しか受けない（#1002 の実測）ので、
        // claude 語彙の "max" が漏れると不正値で起動してしまう
        let p = profile_1013(None);
        let account = AccountDefaults {
            model: Some("claude-opus-5"),
            effort: Some("max"),
        };
        let launch = p.resolve_agent_launch_in(WorkerAgent::Agy, None, None, account, false);
        assert_eq!(launch.model, None);
        assert_eq!(launch.effort, None, "agy に claude の max を渡さない");
        let cmd = worker_cmd_of(&launch);
        assert!(!cmd.contains("--model"), "{cmd}");
        assert!(!cmd.contains("--effort"), "{cmd}");
        // 旧挙動なら両方漏れていた
        let legacy = p.resolve_agent_launch_in(WorkerAgent::Agy, None, None, account, true);
        let legacy_cmd = worker_cmd_of(&legacy);
        assert!(
            legacy_cmd.contains("--model claude-opus-5") && legacy_cmd.contains("--effort max"),
            "旧挙動の再現: {legacy_cmd}"
        );
    }

    #[test]
    fn i1013_claude_の解決順は変わらない() {
        // claude 経路は不変（明示 → アカウント → worker_agents.claude → ポリシー）
        let p = profile_1013(None);
        let launch =
            p.resolve_agent_launch_in(WorkerAgent::Claude, None, None, ACCOUNT_1013, false);
        assert_eq!(launch.model.as_deref(), Some("claude-opus-5"));
        assert_eq!(launch.model_source, LaunchValueSource::Account);
        assert_eq!(
            launch.effort.as_deref(),
            Some("max"),
            "ポリシー解決で埋まる"
        );
        assert_eq!(launch.effort_source, LaunchValueSource::ProfilePolicy);
        // アカウント既定が無ければ worker_agents.claude → ポリシー解決へ落ちる
        let mut with_cfg = p.clone();
        with_cfg.worker_agents.insert(
            "claude".to_string(),
            AgentWorkerConfig {
                model: Some("claude-haiku-4-5".into()),
                ..Default::default()
            },
        );
        let from_cfg = with_cfg.resolve_agent_launch_in(
            WorkerAgent::Claude,
            None,
            None,
            AccountDefaults::default(),
            false,
        );
        assert_eq!(from_cfg.model.as_deref(), Some("claude-haiku-4-5"));
        assert_eq!(from_cfg.model_source, LaunchValueSource::AgentConfig);
        let from_policy = p.resolve_agent_launch_in(
            WorkerAgent::Claude,
            None,
            None,
            AccountDefaults::default(),
            false,
        );
        assert_eq!(from_policy.model.as_deref(), Some("claude-opus-5"));
        assert_eq!(from_policy.model_source, LaunchValueSource::ProfilePolicy);
        // legacy との差が claude では出ない（= claude 経路を変えていない）
        assert_eq!(
            launch,
            p.resolve_agent_launch_in(WorkerAgent::Claude, None, None, ACCOUNT_1013, true)
        );
    }

    #[test]
    fn i1013_出どころは段の順に決まる() {
        use LaunchValueSource as Src;
        // 純粋関数だけを見る（model / effort が同じ順序を使う根拠）
        assert_eq!(
            pick_launch_value(Some("e"), Some("a"), Some("c"), Some("p")),
            (Some("e"), Src::Explicit)
        );
        assert_eq!(
            pick_launch_value(None, Some("a"), Some("c"), Some("p")),
            (Some("a"), Src::Account)
        );
        assert_eq!(
            pick_launch_value(None, None, Some("c"), Some("p")),
            (Some("c"), Src::AgentConfig)
        );
        assert_eq!(
            pick_launch_value(None, None, None, Some("p")),
            (Some("p"), Src::ProfilePolicy)
        );
        assert_eq!(
            pick_launch_value(None, None, None, None),
            (None, Src::CliDefault)
        );
    }

    #[test]
    #[should_panic(expected = "claude 語彙が漏れている")]
    fn i1013_注入_出どころは正しいが値だけ漏れる形を検査が落とす() {
        // 回帰を隠していないことの確認（#1167 の作法）。`model_source` は
        // `cli_default` と正しく報告したまま model の値だけ漏らした偽の解決結果を
        // 同じ検査へ通す。ラベルだけを見るテストならここが素通りしてしまう
        let p = profile_1013(None);
        let mut leaked =
            p.resolve_agent_launch_in(WorkerAgent::Codex, None, None, ACCOUNT_1013, false);
        assert_eq!(leaked.model_source, LaunchValueSource::CliDefault);
        leaked.model = Some("claude-opus-5".into());
        let cmd = worker_cmd_of(&leaked);
        assert!(
            !cmd.contains("claude-opus-5"),
            "claude 語彙が漏れている: {cmd}"
        );
    }

    #[test]
    fn resolve_agent_launch_explicit_false_overrides_default() {
        // codex / agy でも skip_permissions: false を明示すると承認ありになる
        for agent_name in ["codex", "agy"] {
            let mut agents = std::collections::BTreeMap::new();
            agents.insert(
                agent_name.to_string(),
                AgentWorkerConfig {
                    skip_permissions: false,
                    ..Default::default()
                },
            );
            let p = Profile {
                worker_agents: agents,
                ..Default::default()
            };
            let agent = WorkerAgent::parse(agent_name).unwrap();
            let launch = p.resolve_agent_launch(agent, None, None);
            assert!(
                !launch.skip_permissions,
                "{agent_name} は明示 false で承認あり"
            );
        }
    }

    #[test]
    fn profile_with_worker_agents_roundtrip() {
        let yaml = r#"
effort: max
worker_agent: codex
worker_agents:
  codex:
    model: gpt-5.6-terra
    effort: medium
  agy:
    model: "Gemini 3.5 Flash (High)"
    skip_permissions: true
"#;
        let p: Profile = serde_yaml::from_str(yaml).unwrap();
        assert_eq!(p.worker_agent.as_deref(), Some("codex"));
        assert_eq!(
            p.worker_agents["codex"].model.as_deref(),
            Some("gpt-5.6-terra")
        );
        assert!(p.worker_agents["agy"].skip_permissions);
        assert_eq!(
            p.worker_agents["agy"].model.as_deref(),
            Some("Gemini 3.5 Flash (High)")
        );

        // 再シリアライズしても保持される
        let back: Profile = serde_yaml::from_str(&serde_yaml::to_string(&p).unwrap()).unwrap();
        assert_eq!(back.worker_agent.as_deref(), Some("codex"));
        assert_eq!(back.worker_agents.len(), 2);
    }

    #[test]
    fn profile_without_worker_agents_is_backward_compatible() {
        // 既存プロファイル（worker_agent 系なし）がそのまま読め、
        // シリアライズ時に新フィールドが出力されない
        let yaml = "effort: max\nworker_model_policy: inherit\n";
        let p: Profile = serde_yaml::from_str(yaml).unwrap();
        assert_eq!(p.worker_agent, None);
        assert!(p.worker_agents.is_empty());
        assert_eq!(p.resolve_worker_agent(None), Ok(WorkerAgent::Claude));

        let out = serde_yaml::to_string(&p).unwrap();
        assert!(!out.contains("worker_agent"), "未設定時は出力しない: {out}");
    }

    #[test]
    fn one_m_warning_only_for_1m_models() {
        let clear = || OneMClear::WorkerModel {
            profile: "default".into(),
        };
        assert!(one_m_model_note("claude-opus-4-6[1m]", "master", clear()).is_some());
        assert!(one_m_model_note("claude-opus-4-6", "master", clear()).is_none());
        assert!(one_m_model_note("claude-sonnet-5", "worker", clear()).is_none());
    }

    /// `[1m]` の解除のコマンドは段ごとに違い、そのまま打てる形（#2918）
    #[test]
    fn one_mの解除のコマンドは段ごとに組む() {
        use tako_core::platform::shell_dialect::ShellDialect;
        let sh = ShellDialect::Posix;
        let cmd = |c: OneMClear| c.command(sh);
        assert_eq!(
            cmd(OneMClear::Model {
                profile: "p1".into(),
                kind: ProfileKind::Master
            })
            .as_deref(),
            Some("tako orchestrator profiles set p1 --clear-model")
        );
        // solo のプロファイルは `--solo` で指す（無いと同名の master のプロファイルを触る）
        assert_eq!(
            cmd(OneMClear::Model {
                profile: "p1".into(),
                kind: ProfileKind::Solo
            })
            .as_deref(),
            Some("tako orchestrator profiles set p1 --solo --clear-model")
        );
        assert_eq!(
            cmd(OneMClear::WorkerModel {
                profile: "p1".into()
            })
            .as_deref(),
            Some("tako orchestrator profiles set p1 --clear-worker-model")
        );
        assert_eq!(
            cmd(OneMClear::AgentModel {
                profile: "p1".into(),
                agent: WorkerAgent::Claude
            })
            .as_deref(),
            Some("tako orchestrator profiles set p1 --agent claude --clear-agent-model")
        );
        // アカウント: default_model だけを落とし、残りの欄は書いてあるまま付け直す
        let keep = AccountKeep {
            config_dir: Some("~/.claude x".into()),
            inherit: false,
            description: Some("大学 用".into()),
            default_effort: Some("low".into()),
        };
        assert_eq!(
            cmd(OneMClear::AccountModel {
                account: "univ".into(),
                keep: Some(keep.clone())
            })
            .as_deref(),
            Some(
                "tako orchestrator accounts add univ --config-dir '~/.claude x' \
                 --description '大学 用' --default-effort low"
            )
        );
        // 最簡形: 書いていない欄は付けない（inherit は config_dir の代わりに必ず要る）
        assert_eq!(
            cmd(OneMClear::AccountModel {
                account: "a1".into(),
                keep: Some(AccountKeep {
                    config_dir: None,
                    inherit: true,
                    description: None,
                    default_effort: None,
                })
            })
            .as_deref(),
            Some("tako orchestrator accounts add a1 --inherit")
        );
        // PowerShell は必要な文字だけを逃がす（素の語は囲まない）
        assert_eq!(
            OneMClear::AccountModel {
                account: "univ".into(),
                keep: Some(keep)
            }
            .command(ShellDialect::PowerShell)
            .as_deref(),
            Some(
                "tako orchestrator accounts add univ --config-dir `~/.claude` x \
                 --description 大学` 用 --default-effort low"
            )
        );
        // 残す欄が読めない = 欄を落とすコマンドは組まない
        assert_eq!(
            cmd(OneMClear::AccountModel {
                account: "a1".into(),
                keep: None
            }),
            None
        );
    }

    // #27 の移行の振る舞い（コメント保持 / 明示モデル尊重 / #67 の再設定尊重 /
    // model だけのファイル）は #916 で機構へ移したので `crate::migrations` のテストが持つ

    #[test]
    fn solo_default_profile_values() {
        let p = solo_default_profile();
        assert_eq!(p.model, None);
        assert_eq!(p.effort, SOLO_DEFAULT_EFFORT);
        assert_eq!(p.effort, "high");
    }

    #[test]
    fn solo_default_profile_yaml_parses() {
        let p: Profile = serde_yaml::from_str(SOLO_DEFAULT_PROFILE_YAML).unwrap();
        assert_eq!(p.model, None);
        assert_eq!(p.effort, "high");
    }

    #[test]
    fn build_solo_system_prompt_basic() {
        let p = solo_default_profile();
        let prompt = p.build_solo_system_prompt("test");
        assert!(prompt.contains("Solo Agent"));
        assert!(prompt.contains("Eco Mode"));
        assert!(prompt.contains("No orchestration"));
        // projects.yaml を把握して cd 無しで話せる（FR 要件・AC4）
        assert!(prompt.contains("Project Awareness"));
        assert!(prompt.contains("tako_orchestrator_projects"));
        assert!(prompt.contains("Session Identity"));
        assert!(prompt.contains("solo"));
        assert!(prompt.contains(CLAUDE_DEFAULT_LABEL));
        assert!(!prompt.contains("Master Orchestrator"));
    }

    #[test]
    fn build_solo_system_prompt_with_model() {
        let p = Profile {
            model: Some("claude-sonnet-5".into()),
            effort: "medium".into(),
            ..Default::default()
        };
        let prompt = p.build_solo_system_prompt("fast");
        assert!(prompt.contains("claude-sonnet-5"));
        assert!(prompt.contains("medium"));
        assert!(prompt.contains("`fast`"));
    }

    #[test]
    fn tab_naming_convention_is_injected_into_prompt() {
        let p = Profile {
            tab_naming_convention: Some("3文字の日本語動詞で命名する".into()),
            ..Default::default()
        };
        let master = p.build_system_prompt("default");
        assert!(master.contains("3文字の日本語動詞で命名する"));
        assert!(master.contains("Keep your tab name current"));
        assert!(!master.contains("{TAB_NAMING_CONVENTION}"));

        let solo = p.build_solo_system_prompt("default");
        assert!(solo.contains("3文字の日本語動詞で命名する"));
        assert!(!solo.contains("{TAB_NAMING_CONVENTION}"));
    }

    #[test]
    fn tab_naming_convention_default_when_unset() {
        let p = Profile::default();
        let master = p.build_system_prompt("default");
        assert!(master.contains("Naming rule: keep it short"));
        assert!(!master.contains("{TAB_NAMING_CONVENTION}"));
        // #2120: master はプロジェクト / 主題で呼ぶ（役割名・プロファイル名にしない）
        assert!(master.contains("the project or current subject"));
        // 折り返しをまたぐので語を分けて見る（"never a profile\n   or role name"）
        assert!(master.contains("never a profile"));
        assert!(master.contains("or role name"));
    }

    #[test]
    fn solo_prompt_blocks_customization() {
        let p = Profile {
            effort: "high".into(),
            prompt_blocks: Some(PromptBlocks {
                disable: vec!["eco".into()],
                append: Some("SOLO_APPEND_MARKER".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let prompt = p.build_solo_system_prompt("custom");
        assert!(
            !prompt.contains("Eco Mode"),
            "eco ブロックは disable される"
        );
        assert!(prompt.contains("SOLO_APPEND_MARKER"));
        assert!(prompt.contains("Solo Agent"), "role ブロックは維持");
    }

    // --- env 注入（Issue #500）---

    #[test]
    fn validate_env_rejects_reserved_vars() {
        let mut p = Profile::default();
        p.env.insert("TAKO_SOCKET".into(), "/tmp/test".into());
        let err = p.validate_env().unwrap_err();
        assert!(err.contains("TAKO_SOCKET"), "内部変数名が含まれる: {err}");
    }

    #[test]
    fn validate_env_accepts_user_vars() {
        let mut p = Profile::default();
        p.env
            .insert("CLAUDE_CONFIG_DIR".into(), "~/.claude-univ".into());
        p.env.insert("MY_CUSTOM_VAR".into(), "hello".into());
        assert!(p.validate_env().is_ok());
    }

    // --- #749: 自動ハンドオフ（閾値解決 + プロンプト注入） ---

    #[test]
    fn ctx閾値はプロファイルconfig既定の順で解決する() {
        // プロファイル指定が最優先
        let p = Profile {
            ctx_threshold: Some(52),
            ..Default::default()
        };
        let r = resolve_ctx_threshold(&p, Some(58));
        assert_eq!(r.value, 52);
        assert_eq!(r.source, CtxThresholdSource::Profile);

        // プロファイル未設定なら config.yaml
        let p = Profile::default();
        let r = resolve_ctx_threshold(&p, Some(58));
        assert_eq!(r.value, 58);
        assert_eq!(r.source, CtxThresholdSource::Config);

        // どちらも無ければ既定
        let r = resolve_ctx_threshold(&p, None);
        assert_eq!(r.value, tako_core::handoff::CTX_THRESHOLD_DEFAULT);
        assert_eq!(r.source, CtxThresholdSource::Default);
        assert!(!r.clamped());
    }

    #[test]
    fn 範囲外の手書き設定は丸めて丸めたことを残す() {
        let p = Profile {
            ctx_threshold: Some(90),
            ..Default::default()
        };
        let r = resolve_ctx_threshold(&p, None);
        assert_eq!(r.value, 60, "上限へ丸める");
        assert_eq!(r.raw, 90, "生値は診断用に残す");
        assert!(r.clamped());

        let r = resolve_ctx_threshold(&Profile::default(), Some(10));
        assert_eq!(r.value, 50, "下限へ丸める");
        assert!(r.clamped());
    }

    #[test]
    fn 自動ハンドオフは既定で有効() {
        assert!(auto_handoff_enabled(&Profile::default()));
        assert!(auto_handoff_enabled(&Profile {
            auto_handoff: Some(true),
            ..Default::default()
        }));
        assert!(!auto_handoff_enabled(&Profile {
            auto_handoff: Some(false),
            ..Default::default()
        }));
    }

    /// #822: 解決順は spawn 引数 → プロファイル → false。
    /// `Some(false)` の spawn 引数は「未指定」ではなく**明示 OFF** としてプロファイルに勝つ
    #[test]
    fn workerの自動復帰は既定offでspawn引数が最優先() {
        let off = Profile::default();
        let on = Profile {
            limit_resume: Some(true),
            ..Default::default()
        };
        // 既定は OFF（#813 のペイン単位オプトインを崩さない）
        assert!(!resolve_worker_limit_resume(&off, None));
        // プロファイル ON はそのまま効く
        assert!(resolve_worker_limit_resume(&on, None));
        // spawn 引数は両方向でプロファイルに勝つ
        assert!(resolve_worker_limit_resume(&off, Some(true)));
        assert!(!resolve_worker_limit_resume(&on, Some(false)));
        // 明示 OFF のプロファイル
        let explicit_off = Profile {
            limit_resume: Some(false),
            ..Default::default()
        };
        assert!(!resolve_worker_limit_resume(&explicit_off, None));
        assert!(resolve_worker_limit_resume(&explicit_off, Some(true)));
    }

    /// #1140: 同じ `limit_resume` が master / solo **本人**のペインにも配られる。
    /// 解決順は プロファイル → false（master に spawn 引数は無い）。
    /// **`TAKO_1140_LEGACY=1` の A/B ではこのテストが落ちる**（= 検出力）
    #[test]
    fn masterの自動復帰はプロファイル既定から決まる() {
        assert!(!resolve_master_limit_resume(&Profile::default()));
        assert!(resolve_master_limit_resume(&Profile {
            limit_resume: Some(true),
            ..Default::default()
        }));
        assert!(!resolve_master_limit_resume(&Profile {
            limit_resume: Some(false),
            ..Default::default()
        }));
        // #822 の worker 側は 3 段のまま（spawn 引数が最優先）= 解決順を混ぜない
        let on = Profile {
            limit_resume: Some(true),
            ..Default::default()
        };
        assert!(!resolve_worker_limit_resume(&on, Some(false)));
        assert!(resolve_master_limit_resume(&on));
    }

    /// #1140: role からの解決は「master / solo だけ」。worker の role や role なしは
    /// 触らない（ここが緩むと worker の spawn 引数による明示 OFF を踏み潰す）
    #[test]
    fn 自動復帰の配布先はmasterとsoloのroleだけ() {
        // プロセス共有の profiles/ を書くので子の中で走らせる（#3099）
        if tako_core::run_alone!(自動復帰の配布先はmasterとsoloのroleだけ) {
            return;
        }
        let dir = config_dir().expect("テストは隔離先を返す");
        let _ = std::fs::create_dir_all(dir.join("profiles"));
        let _ = std::fs::create_dir_all(dir.join("solo-profiles"));
        let name = "issue1140-on";
        std::fs::write(
            dir.join("profiles").join(format!("{name}.yaml")),
            "effort: high\nlimit_resume: true\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("solo-profiles").join(format!("{name}.yaml")),
            "effort: medium\nlimit_resume: true\n",
        )
        .unwrap();
        // master は表示用 role（`orchestrator-master:<名前>`）と env 用（`master:<名前>`）の
        // 2 語彙があり、どちらから来ても同じ答えになる（#761 の語彙分裂を持ち込まない）
        assert!(master_pane_limit_resume(&format!(
            "orchestrator-master:{name}"
        )));
        assert!(master_pane_limit_resume(&format!("master:{name}")));
        assert!(master_pane_limit_resume(&format!("solo:{name}")));
        // worker / role なし / 未登録プロファイルは配らない
        assert!(!master_pane_limit_resume(&format!(
            "orchestrator-worker:{name}"
        )));
        assert!(!master_pane_limit_resume(""));
        assert!(!master_pane_limit_resume(
            "orchestrator-master:この名前のプロファイルは無い-1140"
        ));

        // 明示 OFF のプロファイルは配らない（既定へ落ちるのではなく OFF が効く）
        let off = "issue1140-off";
        std::fs::write(
            dir.join("profiles").join(format!("{off}.yaml")),
            "effort: high\nlimit_resume: false\n",
        )
        .unwrap();
        assert!(!master_pane_limit_resume(&format!(
            "orchestrator-master:{off}"
        )));
    }

    /// 既定値は YAML へ書き出さない（設定ファイルを汚さない）。
    /// 逆に、フィールドを持たない旧ファイルは serde default で OFF として読める
    #[test]
    fn workerの自動復帰は既定でyamlに出ず旧ファイルも読める() {
        let yaml = serde_yaml::to_string(&Profile::default()).unwrap();
        assert!(
            !yaml.contains("limit_resume"),
            "既定値が YAML に出ている: {yaml}"
        );
        let yaml_on = serde_yaml::to_string(&Profile {
            limit_resume: Some(true),
            ..Default::default()
        })
        .unwrap();
        assert!(yaml_on.contains("limit_resume: true"), "{yaml_on}");

        // 旧ファイル（フィールドなし）
        let old: Profile = serde_yaml::from_str("effort: max\n").unwrap();
        assert_eq!(old.limit_resume, None);
        assert!(!resolve_worker_limit_resume(&old, None));
    }

    #[test]
    fn プロンプトに実効閾値が焼かれ自動発動の規範が入る() {
        let p = Profile {
            ctx_threshold: Some(53),
            ..Default::default()
        };
        let master = p.build_system_prompt("default");
        assert!(!master.contains("{CTX_THRESHOLD}"), "置換漏れ");
        assert!(master.contains("**53% context usage**"), "実効値が焼かれる");
        // 自動発動の規範（ユーザー許可不要 / 区切りの良いタイミング）は
        // #1154 でも prompt にインラインで残す。閾値を跨いだ瞬間に必要になるので
        assert!(
            master.contains("Do not ask the user for permission"),
            "許可不要の規範がある"
        );
        assert!(
            master.contains("next clean break"),
            "区切りの良いタイミングの規範がある"
        );
        // 引き継ぎの書き方の全文は手順書（topic `handoff`）側。閾値の実効値も解決される
        let all = master_reachable_text(&p, "default");
        assert!(!all.contains("{CTX_THRESHOLD}"), "手順書側の置換漏れ");
        assert!(
            all.contains("Refresh the handoff first"),
            "handoff 最新化が前提条件だと書いてある"
        );
        // #915: プロジェクト単位の置き場と運用メモの役割分担が書いてある
        assert!(
            all.contains("handoff/projects/<project-key>.md"),
            "プロジェクト単位の置き場が書いてある"
        );
        assert!(
            all.contains("only the projects you own"),
            "後任へ渡るのは管轄分だけだと書いてある"
        );
        // solo にも未置換のプレースホルダを残さない
        let solo = p.build_solo_system_prompt("default");
        assert!(!solo.contains("{CTX_THRESHOLD}"));
    }

    /// #792: prompt に書いた見出しと、パーサが認識する見出し定数を**ドリフトさせない**。
    /// prompt 側の文字列を書き換えると、後任プロンプトの節認識と食い違うので落とす
    #[test]
    fn プロンプトの引き継ぎ規範が新書式の見出しを指している() {
        use tako_core::handoff as ho;
        // #1154: 引き継ぎの書式は手順書（topic `handoff`）側に在る
        let p = Profile::default();
        let master = master_reachable_text(&p, "default");
        for heading in [
            ho::KNOWLEDGE_HEADING_JA,
            ho::KNOWLEDGE_HEADING_EN,
            ho::RUNTIME_HEADING_JA,
            ho::RUNTIME_HEADING_EN,
        ] {
            assert!(
                master.contains(heading),
                "master prompt に見出し `{heading}` が無い（tako_core::handoff の定数と食い違う）"
            );
        }
        // 見出しは必ず節として認識できる形（`## <見出し>`）で書く
        for line in master.lines() {
            if let Some(section) = tako_core::handoff::section_of_line(line) {
                assert!(
                    line.trim_start().starts_with("## "),
                    "{section:?} の見出しが H2 で書かれていない: {line}"
                );
            }
        }
        // 旧書式のファイルを書き直させる規範がある（自然な移行の駆動源）
        assert!(master.contains("legacy"), "旧書式の扱いが書かれていない");
    }

    #[test]
    fn resolved_env_expands_tilde() {
        let mut p = Profile::default();
        p.env
            .insert("CLAUDE_CONFIG_DIR".into(), "~/test-dir".into());
        let resolved = p.resolved_env();
        assert_eq!(resolved.len(), 1);
        let (k, v) = &resolved[0];
        assert_eq!(k, "CLAUDE_CONFIG_DIR");
        assert!(!v.starts_with('~'), "チルダが展開されている: {v}");
        // 展開は `home.join(rest)` なので区切りは OS 依存（Windows は `\test-dir`）。
        // 期待値も同じ区切りから作る（#1278 / #920。製品の展開自体は両 OS で正しい）
        let tail = format!("{}test-dir", std::path::MAIN_SEPARATOR);
        assert!(v.ends_with(&tail), "パスが保持されている: {v}");
    }

    #[test]
    fn env_keys_masked_hides_values() {
        let mut p = Profile::default();
        p.env
            .insert("SECRET_TOKEN".into(), "super-secret-123".into());
        let masked = p.env_keys_masked();
        assert_eq!(masked.len(), 1);
        assert_eq!(masked[0].0, "SECRET_TOKEN");
        assert_eq!(masked[0].1, "***");
    }

    #[test]
    fn env_empty_is_backward_compatible() {
        let p = Profile::default();
        assert!(p.env.is_empty());
        assert!(p.validate_env().is_ok());
        assert!(p.resolved_env().is_empty());
    }

    #[test]
    fn validate_env_rejects_multiple_reserved() {
        let mut p = Profile::default();
        p.env.insert("TAKO_SOCKET".into(), "x".into());
        p.env.insert("TAKO_TOKEN".into(), "y".into());
        p.env.insert("SAFE_VAR".into(), "z".into());
        let err = p.validate_env().unwrap_err();
        assert!(err.contains("TAKO_SOCKET"));
        assert!(err.contains("TAKO_TOKEN"));
        assert!(!err.contains("SAFE_VAR"));
    }

    // --- accounts (#504) ---

    #[test]
    fn accounts_crud_roundtrip() {
        let dir = std::env::temp_dir().join(format!("tako-accounts-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("accounts.yaml");

        // 空ファイルから開始
        let config = AccountsConfig::load_from(&path).unwrap();
        assert!(config.accounts.is_empty());

        // add
        AccountsConfig::mutate_at(&path, |c| {
            c.accounts.insert(
                "univ".into(),
                AccountEntry {
                    config_dir: Some("~/.claude-univ".into()),
                    description: Some("test".into()),
                    default_model: Some("claude-opus-4-6[1m]".into()),
                    ..Default::default()
                },
            );
        })
        .unwrap();

        // show
        let config = AccountsConfig::load_from(&path).unwrap();
        let resolved = config.resolve("univ").unwrap();
        // NOTE: 変数名を `dir` にしない（末尾の remove_dir_all がテスト用一時ディレクトリ
        // ではなく実アカウントの config dir を消してしまう）
        let resolved_dir = resolved.config_dir.path().expect("パス指定のアカウント");
        assert!(
            !resolved_dir.starts_with('~'),
            "チルダ展開されている: {resolved_dir}"
        );
        assert_eq!(
            resolved.default_model.as_deref(),
            Some("claude-opus-4-6[1m]")
        );

        // 未登録
        assert!(config.resolve("nonexistent").is_err());

        // remove
        AccountsConfig::mutate_at(&path, |c| {
            c.accounts.remove("univ");
        })
        .unwrap();
        let config = AccountsConfig::load_from(&path).unwrap();
        assert!(config.accounts.is_empty());

        remove_temp_dir(&dir);
    }

    /// テスト用一時ディレクトリの後始末。**一時ディレクトリ配下であることを検証してから**
    /// 消す（変数名の取り違えで実アカウントの config dir を消す事故を構造的に防ぐ）
    fn remove_temp_dir(dir: &Path) {
        assert!(
            dir.starts_with(std::env::temp_dir()),
            "一時ディレクトリ以外を削除しようとしている: {}",
            dir.display()
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    /// テスト用の path アカウント
    fn path_account(name: &str, dir: &str) -> ResolvedAccount {
        ResolvedAccount {
            name: name.into(),
            config_dir: AccountConfigDir::Path(dir.into()),
            description: None,
            default_model: None,
            default_effort: None,
        }
    }

    #[test]
    fn resolved_env_with_account_overrides_config_dir() {
        let mut p = Profile::default();
        p.env
            .insert("CLAUDE_CONFIG_DIR".into(), "~/.claude-old".into());
        p.env.insert("OTHER_VAR".into(), "keep".into());

        let acct = path_account("univ", "/home/test/.claude-univ");
        let plan = p.resolved_env_plan_with_account(Some(&acct));
        assert_eq!(
            plan.export_value("CLAUDE_CONFIG_DIR"),
            Some("/home/test/.claude-univ")
        );
        assert_eq!(plan.export_value("OTHER_VAR"), Some("keep"));
        assert!(plan.unsets.is_empty(), "path 指定では unset しない");
    }

    #[test]
    fn resolved_env_with_account_adds_config_dir() {
        let p = Profile::default();
        let acct = path_account("personal", "/home/test/.claude");
        let plan = p.resolved_env_plan_with_account(Some(&acct));
        assert_eq!(plan.exports.len(), 1);
        assert_eq!(plan.exports[0].0, "CLAUDE_CONFIG_DIR");
        assert_eq!(plan.exports[0].1, "/home/test/.claude");
    }

    #[test]
    fn resolved_env_with_no_account_is_profile_only() {
        let mut p = Profile::default();
        p.env.insert("MY_VAR".into(), "hello".into());
        let plan = p.resolved_env_plan_with_account(None);
        assert_eq!(plan.exports.len(), 1);
        assert_eq!(plan.exports[0].0, "MY_VAR");
        assert!(plan.unsets.is_empty());
    }

    /// #512: inherit アカウントは export ではなく unset を計画する
    #[test]
    fn inherit_account_unsets_config_dir() {
        let p = Profile::default();
        let acct = ResolvedAccount {
            name: "personal".into(),
            config_dir: AccountConfigDir::Inherit,
            description: None,
            default_model: None,
            default_effort: None,
        };
        let plan = p.resolved_env_plan_with_account(Some(&acct));
        assert!(
            plan.export_value("CLAUDE_CONFIG_DIR").is_none(),
            "既定パスを export してはいけない（Keychain エントリが分かれる）"
        );
        assert_eq!(plan.unsets, vec!["CLAUDE_CONFIG_DIR".to_string()]);
    }

    /// #512: プロファイル env が CLAUDE_CONFIG_DIR を持っていても inherit が勝つ
    /// （export と unset が両立すると挙動が読めなくなるため exports からは必ず消える）
    #[test]
    fn inherit_account_removes_profile_config_dir_export() {
        let mut p = Profile::default();
        p.env
            .insert("CLAUDE_CONFIG_DIR".into(), "~/.claude-old".into());
        p.env.insert("OTHER_VAR".into(), "keep".into());
        let acct = ResolvedAccount {
            name: "personal".into(),
            config_dir: AccountConfigDir::Inherit,
            description: None,
            default_model: None,
            default_effort: None,
        };
        let plan = p.resolved_env_plan_with_account(Some(&acct));
        assert!(plan.export_value("CLAUDE_CONFIG_DIR").is_none());
        assert_eq!(plan.export_value("OTHER_VAR"), Some("keep"));
        assert_eq!(plan.unsets, vec!["CLAUDE_CONFIG_DIR".to_string()]);
    }

    /// #558: 事前信頼の書き先を決めるため、計画から claude の config dir を引ける
    #[test]
    fn env_planからclaude_config_dirを引ける() {
        let p = Profile::default();

        // 明示パスのアカウント → そのパス（そこの .claude.json に信頼を書く）
        let path_acct = ResolvedAccount {
            name: "univ".into(),
            config_dir: AccountConfigDir::Path("/home/u/.claude-univ".into()),
            description: None,
            default_model: None,
            default_effort: None,
        };
        let plan = p.resolved_env_plan_with_account(Some(&path_acct));
        assert_eq!(
            plan.claude_config_dir().as_deref(),
            Some("/home/u/.claude-univ")
        );

        // inherit（unset）→ claude の既定 config dir。呼び出し側の環境変数に
        // 引きずられず「起動先が実際に読む場所」を返すのが要点
        let inherit_acct = ResolvedAccount {
            name: "personal".into(),
            config_dir: AccountConfigDir::Inherit,
            description: None,
            default_model: None,
            default_effort: None,
        };
        let plan = p.resolved_env_plan_with_account(Some(&inherit_acct));
        assert_eq!(
            plan.claude_config_dir(),
            claude_default_config_dir().map(|p| p.display().to_string())
        );

        // アカウント指定なし → None（呼び出し側の環境 → 既定 の順に委ねる）
        let plan = p.resolved_env_plan_with_account(None);
        assert_eq!(plan.claude_config_dir(), None);
    }

    /// #512: config_dir / inherit の排他と欠落を resolve が弾く
    #[test]
    fn account_entry_validation() {
        let mut config = AccountsConfig {
            accounts: std::collections::BTreeMap::new(),
        };
        config.accounts.insert(
            "both".into(),
            AccountEntry {
                config_dir: Some("~/.claude".into()),
                inherit: true,
                ..Default::default()
            },
        );
        config
            .accounts
            .insert("neither".into(), AccountEntry::default());
        config.accounts.insert(
            "ok".into(),
            AccountEntry {
                inherit: true,
                ..Default::default()
            },
        );

        let err = config.resolve("both").unwrap_err();
        assert!(err.contains("同時に指定"), "{err}");
        let err = config.resolve("neither").unwrap_err();
        assert!(err.contains("config_dir が無い"), "{err}");
        assert!(config.resolve("ok").unwrap().config_dir.is_inherit());

        // list は壊れたエントリを握り潰さず Err のまま返す
        let listed = config.list_resolved();
        assert_eq!(listed.len(), 3);
        assert_eq!(listed.iter().filter(|(_, r)| r.is_err()).count(), 2);
    }

    /// #512: inherit で保存した YAML に config_dir を書き出さない（往復）
    #[test]
    fn inherit_account_yaml_roundtrip() {
        let dir =
            std::env::temp_dir().join(format!("tako-accounts-inherit-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("accounts.yaml");
        AccountsConfig::mutate_at(&path, |c| {
            c.accounts.insert(
                "personal".into(),
                AccountEntry {
                    inherit: true,
                    description: Some("個人".into()),
                    ..Default::default()
                },
            );
        })
        .unwrap();
        let yaml = std::fs::read_to_string(&path).unwrap();
        assert!(yaml.contains("inherit: true"), "{yaml}");
        assert!(!yaml.contains("config_dir"), "{yaml}");
        let reloaded = AccountsConfig::load_from(&path).unwrap();
        assert!(reloaded
            .resolve("personal")
            .unwrap()
            .config_dir
            .is_inherit());
        remove_temp_dir(&dir);
    }

    /// #547 のテスト用に accounts.yaml を隔離 config_dir へ用意する。
    /// 置き場はプロセス共有なので、**呼ぶテストは頭で `run_alone!` を通す**（#3071。以前の専用の
    /// ロックは、別のロックで同じファイルを書く dispatch のテストもロックを取らない読み手も止めなかった）
    fn with_test_accounts<F: FnOnce()>(yaml: &str, f: F) {
        // 置き場は `config_dir` がテストで必ず倒す隔離先（`test_config_dir` = 後始末つき）。
        // 同じ OnceLock を先に初期化すると後始末の無い dir が勝ち、絞って走らせた回に消え残る（#2566）
        let path = accounts_yaml_path().expect("隔離 config_dir");
        assert_shared_accounts_write_alone(&path);
        let saved = std::fs::read_to_string(&path).ok();
        std::fs::write(&path, yaml).expect("accounts.yaml を書ける");
        f();
        match saved {
            Some(prev) => {
                let _ = std::fs::write(&path, prev);
            }
            None => {
                let _ = std::fs::remove_file(&path);
            }
        }
    }

    /// #3071: 親のプロセスでテストの共有の accounts.yaml へ書くと、**書く前に**名指して落ちる
    /// （`run_alone!` を通し忘れた書き手を、並走する読み手へ漏れる前に止める）。一時のパスへは書ける
    #[test]
    fn issue3071_共有のaccounts_yamlへ子の外から書くと書く前に名指す() {
        assert!(!tako_core::test_child::in_alone_child(), "親で走らせる");
        let shared = accounts_yaml_path().expect("隔離 config_dir");
        let before = std::fs::read(&shared).ok();
        let empty = || AccountsConfig {
            accounts: Default::default(),
        };
        let err =
            std::panic::catch_unwind(|| empty().save()).expect_err("子の外の書き込みは落ちる");
        let msg = err.downcast_ref::<String>().cloned().unwrap_or_default();
        assert!(msg.contains("#3071") && msg.contains("run_alone!"), "{msg}");
        assert_eq!(std::fs::read(&shared).ok(), before, "書く前に止める");
        // 共有の置き場でなければ親でも書ける（`save_to` で一時のパスへ書く単体テストは今のまま）
        let scratch = tako_core::test_residue::ScratchDir::new("issue3071-accounts");
        let own = scratch.path().join("accounts.yaml");
        empty().save_to(&own).expect("一時のパスへは書ける");
        assert!(own.is_file());
    }

    /// #3099: 親のプロセスでテストの共有の profiles/ / solo-profiles/ のプロファイルを作る・変える・消す・
    /// 保存すると、**書く前に**（錠のファイルも置く前に）名指して落ちる。`run_alone!` を通し忘れた書き手を、
    /// ロックを取らずに一覧を読む並走のテスト（`tako check-health` の profiles の項目ほか）へ漏れる前に
    /// 止める。共有の置き場でなければ親でも書ける
    #[test]
    fn issue3099_共有のprofilesへ子の外から書くと書く前に名指す() {
        assert!(!tako_core::test_child::in_alone_child(), "親で走らせる");
        const NAME: &str = "_tako_3099_guard_";
        // 置き場の中身（`.yaml` 以外の錠のファイルも含めて）
        let listing = |kind: ProfileKind| -> Vec<String> {
            let mut names: Vec<String> = std::fs::read_dir(kind.dir().expect("隔離先"))
                .map(|rd| {
                    rd.flatten()
                        .map(|e| e.file_name().to_string_lossy().into_owned())
                        .collect()
                })
                .unwrap_or_default();
            names.sort();
            names
        };
        // 書き込みの試み（名前, 呼ぶと番で panic するはずの閉包）
        type Attempt = (&'static str, Box<dyn Fn()>);
        for kind in [ProfileKind::Master, ProfileKind::Solo] {
            let before = listing(kind);
            let mut tries: Vec<Attempt> = vec![
                (
                    "create",
                    Box::new(move || drop(create_profile_of(kind, NAME, None))),
                ),
                (
                    "mutate",
                    Box::new(move || {
                        drop(mutate_profile_of(kind, NAME, |p| p.effort = "low".into()))
                    }),
                ),
                (
                    "delete",
                    Box::new(move || drop(delete_profile_of(kind, NAME))),
                ),
                (
                    "dir",
                    Box::new(move || {
                        assert_shared_profiles_write_alone(&kind.dir().expect("隔離先"))
                    }),
                ),
            ];
            if kind == ProfileKind::Master {
                tries.push(("save", Box::new(|| drop(Profile::default().save(NAME)))));
            }
            for (what, attempt) in &tries {
                let err = std::panic::catch_unwind(std::panic::AssertUnwindSafe(attempt))
                    .expect_err("子の外の書き込みは落ちる");
                let msg = err.downcast_ref::<String>().cloned().unwrap_or_default();
                assert!(
                    msg.contains("#3099") && msg.contains("run_alone!"),
                    "{kind:?} の {what}: {msg}"
                );
                assert_eq!(listing(kind), before, "{kind:?} の {what}: 書く前に止める");
            }
        }
        // 共有の置き場でなければ親でも書ける（パス指定で一時の置き場へ書く単体テストは今のまま）
        let scratch = tako_core::test_residue::ScratchDir::new("issue3099-profiles");
        let own = scratch.path().join("own.yaml");
        assert!(create_profile_at(&own, &Profile::default()).is_ok());
        assert!(mutate_profile_at(&own, |p| p.effort = "low".into()).is_ok());
        assert!(delete_profile_at(&own).is_ok());
    }

    /// #3099: 親の共有の置き場は、誰が読むより先に `ensure_defaults` と同じ種をまいてある（最初の
    /// `ensure_defaults` がロックを取らない読み手の 2 つの腕の間に入っても「まだ無い」→「default」と
    /// 答えを変えない）。親のテストは種の中身を変えない（変えるテストは子へ移した）
    #[test]
    fn issue3099_親の共有の置き場は既定の種をまいてある() {
        assert!(!tako_core::test_child::in_alone_child(), "親で走らせる");
        for (kind, seed) in [
            (ProfileKind::Master, DEFAULT_PROFILE_YAML),
            (ProfileKind::Solo, SOLO_DEFAULT_PROFILE_YAML),
        ] {
            let path = kind.path("default").expect("パス");
            assert_eq!(
                std::fs::read_to_string(&path).ok().as_deref(),
                Some(seed),
                "{} が種のままでない",
                path.display()
            );
        }
        assert!(projects_yaml_path().expect("パス").is_file());
    }

    /// #3099: `run_alone!` の子は自分だけの置き場なので種をまかない（初回の起動を見るテストは空の置き場から
    /// 始められる）。最初の `ensure_defaults` が種をまく形は本番の初回起動と同じ
    #[test]
    fn issue3099_子の置き場は種をまかずに空から始まる() {
        if tako_core::run_alone!(issue3099_子の置き場は種をまかずに空から始まる) {
            return;
        }
        assert_eq!(
            list_profiles_of(ProfileKind::Master).expect("一覧"),
            Vec::<String>::new()
        );
        assert_eq!(
            list_profiles_of(ProfileKind::Solo).expect("一覧"),
            Vec::<String>::new()
        );
        assert!(!projects_yaml_path().expect("パス").exists());
        ensure_solo_defaults().expect("種をまける");
        assert_eq!(
            list_profiles_of(ProfileKind::Master).expect("一覧"),
            vec!["default"]
        );
        assert_eq!(
            list_profiles_of(ProfileKind::Solo).expect("一覧"),
            vec!["default"]
        );
    }

    const TEST_ACCOUNTS_YAML: &str = "accounts:\n  \
        univ:\n    config_dir: /tmp/tako-test-claude-univ\n  \
        personal:\n    inherit: true\n";

    /// #547: master_account（パス指定）が master 起動コマンドへ反映される
    #[test]
    fn master_account_exports_config_dir() {
        if tako_core::run_alone!(master_account_exports_config_dir) {
            return;
        }
        with_test_accounts(TEST_ACCOUNTS_YAML, || {
            let p = Profile {
                master_account: Some("univ".into()),
                ..Default::default()
            };
            let cmd =
                build_master_cmd_in("master", &p, Path::new("/tmp/p.md"), "tako", POSIX).unwrap();
            assert!(
                cmd.starts_with("export CLAUDE_CONFIG_DIR=/tmp/tako-test-claude-univ; "),
                "アカウントの config dir が export される: {cmd}"
            );
            assert!(cmd.contains("TAKO_ORCHESTRATOR_ROLE='master' claude"));
        });
    }

    /// #547 + #512: inherit の master_account は unset になる
    #[test]
    fn master_account_inherit_unsets_config_dir() {
        if tako_core::run_alone!(master_account_inherit_unsets_config_dir) {
            return;
        }
        with_test_accounts(TEST_ACCOUNTS_YAML, || {
            let p = Profile {
                master_account: Some("personal".into()),
                ..Default::default()
            };
            let cmd =
                build_master_cmd_in("master", &p, Path::new("/tmp/p.md"), "tako", POSIX).unwrap();
            assert!(
                cmd.starts_with("unset CLAUDE_CONFIG_DIR; "),
                "既定の資格情報を使う master は unset を前置する: {cmd}"
            );
            assert!(!cmd.contains("export CLAUDE_CONFIG_DIR="), "{cmd}");
        });
    }

    /// #547: プロファイル env の CLAUDE_CONFIG_DIR より master_account が優先される
    #[test]
    fn master_account_overrides_profile_env() {
        if tako_core::run_alone!(master_account_overrides_profile_env) {
            return;
        }
        with_test_accounts(TEST_ACCOUNTS_YAML, || {
            let mut p = Profile {
                master_account: Some("univ".into()),
                ..Default::default()
            };
            p.env
                .insert("CLAUDE_CONFIG_DIR".into(), "/tmp/old-dir".into());
            p.env.insert("OTHER_VAR".into(), "keep".into());
            let cmd =
                build_master_cmd_in("master", &p, Path::new("/tmp/p.md"), "tako", POSIX).unwrap();
            assert!(
                cmd.contains("export CLAUDE_CONFIG_DIR=/tmp/tako-test-claude-univ;"),
                "{cmd}"
            );
            assert!(!cmd.contains("/tmp/old-dir"), "{cmd}");
            assert!(
                cmd.contains("export OTHER_VAR=keep;"),
                "他の env は残る: {cmd}"
            );
        });
    }

    /// #547: 未登録の master_account は起動前に Err（無言で既定アカウントへ落ちない）
    #[test]
    fn master_account_unknown_is_error() {
        if tako_core::run_alone!(master_account_unknown_is_error) {
            return;
        }
        with_test_accounts(TEST_ACCOUNTS_YAML, || {
            let p = Profile {
                master_account: Some("nosuch".into()),
                ..Default::default()
            };
            let err = build_master_cmd_in("master", &p, Path::new("/tmp/p.md"), "tako", POSIX)
                .unwrap_err();
            assert!(err.contains("nosuch"), "{err}");
        });
    }

    /// #547: master_account 無しは従来どおり（env 注入ゼロ）
    #[test]
    fn master_without_account_is_backward_compatible() {
        if tako_core::run_alone!(master_without_account_is_backward_compatible) {
            return;
        }
        with_test_accounts(TEST_ACCOUNTS_YAML, || {
            let p = Profile::default();
            let cmd =
                build_master_cmd_in("master", &p, Path::new("/tmp/p.md"), "tako", POSIX).unwrap();
            assert!(
                cmd.starts_with("TAKO_ORCHESTRATOR_ROLE='master' claude"),
                "従来と同じ形式: {cmd}"
            );
            assert!(!cmd.contains("export ") && !cmd.contains("unset "), "{cmd}");
        });
    }

    /// #512: 既定パスの検出（警告の判定に使う。表記ゆれを吸収する）
    #[test]
    fn claude_default_config_dir_detection() {
        let home = home_dir().expect("HOME");
        assert!(is_claude_default_config_dir("~/.claude"));
        assert!(is_claude_default_config_dir("~/.claude/"));
        assert!(is_claude_default_config_dir(
            home.join(".claude").to_str().unwrap()
        ));
        assert!(!is_claude_default_config_dir("~/.claude-univ"));
        assert!(!is_claude_default_config_dir("/tmp/.claude"));
    }

    #[test]
    fn resolve_worker_account_name_priority() {
        let mut p = Profile {
            master_account: Some("master-acct".into()),
            worker_account: Some("worker-acct".into()),
            ..Default::default()
        };
        assert_eq!(
            p.resolve_worker_account_name(Some("explicit")),
            Some("explicit")
        );
        assert_eq!(p.resolve_worker_account_name(None), Some("worker-acct"));
        p.worker_account = None;
        assert_eq!(p.resolve_worker_account_name(None), Some("master-acct"));
        p.master_account = None;
        assert_eq!(p.resolve_worker_account_name(None), None);
    }

    // --- Part 5: cwd (#500) ---

    #[test]
    fn resolve_cwd_none_returns_none() {
        let p = Profile::default();
        assert!(p.resolve_cwd().unwrap().is_none());
    }

    #[test]
    fn resolve_cwd_existing_dir() {
        let p = Profile {
            cwd: Some("/tmp".into()),
            ..Default::default()
        };
        let resolved = p.resolve_cwd().unwrap();
        assert!(resolved.is_some());
        assert_eq!(resolved.unwrap().to_str().unwrap(), "/tmp");
    }

    #[test]
    fn resolve_cwd_nonexistent_errors() {
        let p = Profile {
            cwd: Some("/nonexistent-dir-tako-test-12345".into()),
            ..Default::default()
        };
        let err = p.resolve_cwd().unwrap_err();
        assert!(err.contains("存在しない"), "エラーメッセージ: {err}");
    }

    #[test]
    fn resolve_cwd_tilde_expanded() {
        let p = Profile {
            cwd: Some("~/".into()),
            ..Default::default()
        };
        let resolved = p.resolve_cwd().unwrap().unwrap();
        assert!(
            !resolved.to_str().unwrap().starts_with('~'),
            "チルダが展開されている"
        );
    }

    // --- Part 7: 専任マスター (#500) ---

    #[test]
    fn build_system_prompt_includes_project_section_when_projects_set() {
        // projects.yaml にキーがなくても resolve_project_details は空を返すだけで
        // generate_identity_section にセクションが入ることを確認
        let p = Profile {
            projects: Some(vec!["test-project".into()]),
            ..Default::default()
        };
        let prompt = p.build_from_template("<!-- block: role -->\nRole text\n", "test");
        assert!(
            prompt.contains("Assigned Projects"),
            "projects セクションが含まれる: {prompt}"
        );
        assert!(prompt.contains("dedicated"), "専任マスターの説明が含まれる");
    }

    #[test]
    fn build_system_prompt_no_project_section_when_projects_none() {
        let p = Profile::default();
        let prompt = p.build_from_template("<!-- block: role -->\nRole text\n", "default");
        assert!(
            !prompt.contains("Assigned Projects"),
            "projects セクションが含まれない"
        );
    }

    #[test]
    fn validate_projects_rejects_unknown_key() {
        // ProjectsConfig を直接構築して validate_projects_with でテスト
        // （OnceLock 競合を回避）
        let mut config = ProjectsConfig::default();
        config.projects.insert(
            "tako".into(),
            ProjectEntry {
                cwd: "/tmp".into(),
                description: Some("test".into()),
                ..Default::default()
            },
        );

        let p = Profile {
            projects: Some(vec!["tako".into(), "nonexistent".into()]),
            ..Default::default()
        };
        let err = p.validate_projects_with(&config).unwrap_err();
        assert!(err.contains("nonexistent"), "未登録 key のエラー: {err}");
        assert!(
            !err.contains("tako"),
            "登録済み key はエラーに含まれない: {err}"
        );

        let p2 = Profile {
            projects: Some(vec!["tako".into()]),
            ..Default::default()
        };
        assert!(
            p2.validate_projects_with(&config).is_ok(),
            "登録済み key は OK"
        );

        // projects 未指定は常に OK
        let p3 = Profile::default();
        assert!(p3.validate_projects_with(&config).is_ok());
    }

    // --- #571: エージェント列挙を config ディレクトリ横断にする ---

    fn accounts_from(yaml: &str) -> AccountsConfig {
        serde_yaml::from_str(yaml).expect("accounts.yaml をパースできる")
    }

    #[test]
    fn agent_scan_targetsは既定を先頭に置き登録済みconfig_dirを並べる() {
        let config = accounts_from(
            "accounts:\n  \
             beta:\n    config_dir: /tmp/claude-beta\n  \
             shared:\n    inherit: true\n  \
             alpha:\n    config_dir: /tmp/claude-alpha\n",
        );
        assert_eq!(
            agent_scan_targets(&config),
            vec![
                AgentScanTarget::Default,
                AgentScanTarget::ConfigDir("/tmp/claude-alpha".into()),
                AgentScanTarget::ConfigDir("/tmp/claude-beta".into()),
            ],
            "inherit は Default に含まれるので重複させない（列挙順は accounts の BTreeMap 順）"
        );
    }

    #[test]
    fn agent_scan_targetsは既定パスの明示指定と壊れたエントリを弾く() {
        let default = claude_default_config_dir().expect("既定 config dir");
        let config = accounts_from(&format!(
            "accounts:\n  \
             explicit:\n    config_dir: {}\n  \
             broken:\n    inherit: true\n    config_dir: /tmp/x\n  \
             empty:\n    description: dummy\n",
            default.display()
        ));
        assert_eq!(
            agent_scan_targets(&config),
            vec![AgentScanTarget::Default],
            "既定パスの明示指定は Default と同じ場所。壊れたエントリは無視する"
        );
    }

    #[test]
    fn agent_scan_targetsはアカウント未登録でも既定を返す() {
        let config = accounts_from("accounts: {}\n");
        assert_eq!(agent_scan_targets(&config), vec![AgentScanTarget::Default]);
    }

    // ---- Issue #1011: 前段ガードの計画と鮮度 ------------------------------------

    fn 台帳(pids: &[u32]) -> crate::claude_session::LedgerRead {
        crate::claude_session::LedgerRead::Live(
            pids.iter()
                .map(|p| crate::claude_session::SessionEntry {
                    pid: *p,
                    session_id: format!("s{p}"),
                    kind: Some("interactive".into()),
                })
                .collect(),
        )
    }

    #[test]
    fn ガードはliveが居ない明示アカウントだけを省く() {
        let targets = vec![
            AgentScanTarget::Default,
            AgentScanTarget::ConfigDir("/a".into()),
            AgentScanTarget::ConfigDir("/b".into()),
            AgentScanTarget::ConfigDir("/c".into()),
        ];
        let ledgers = vec![
            台帳(&[]),                                     // 既定: 空でも起こす
            台帳(&[100]),                                  // live 居る → 起こす
            台帳(&[]),                                     // live 0 → 省く
            crate::claude_session::LedgerRead::Unreadable, // 在るのに読めない → 起こす
        ];
        assert_eq!(
            agents_scan_plan(&targets, &ledgers, true),
            vec![
                ScanDecision::Launch,
                ScanDecision::Launch,
                ScanDecision::SkipProvablyEmpty,
                ScanDecision::Launch,
            ]
        );
    }

    #[test]
    fn 既定config_dirは実測の構成でも必ず起こす() {
        // ユーザーの実設定（既定 + 明示 3 件）で、稼働は既定と 1 アカウントだけという
        // 実測どおりの状況。4 本 → 2 本になる
        let targets = vec![
            AgentScanTarget::Default,
            AgentScanTarget::ConfigDir("/acct-a".into()),
            AgentScanTarget::ConfigDir("/acct-b".into()),
            AgentScanTarget::ConfigDir("/acct-c".into()),
        ];
        let ledgers = vec![
            台帳(&[1, 2, 3]),                           // 既定: 9 件相当
            台帳(&[]),                                  // sessions/ は在るが 0 件
            crate::claude_session::LedgerRead::Missing, // sessions/ が無い（未使用）
            台帳(&[9]),                                 // 稼働中
        ];
        let plan = agents_scan_plan(&targets, &ledgers, true);
        assert_eq!(
            plan,
            vec![
                ScanDecision::Launch,
                ScanDecision::SkipProvablyEmpty,
                ScanDecision::SkipProvablyEmpty,
                ScanDecision::Launch,
            ],
            "実測の構成で 4 本 → 2 本"
        );
    }

    #[test]
    fn 台帳の仕組みが確認できないとmissingを空扱いしない() {
        // 台帳を書かない claude を想定（どの走査先も Missing）。ここで Missing を
        // 空と読むと**全アカウントを取りこぼす** = #571 の再来
        let targets = vec![
            AgentScanTarget::Default,
            AgentScanTarget::ConfigDir("/a".into()),
            AgentScanTarget::ConfigDir("/b".into()),
        ];
        let all_missing = vec![
            crate::claude_session::LedgerRead::Missing,
            crate::claude_session::LedgerRead::Missing,
            crate::claude_session::LedgerRead::Missing,
        ];
        assert_eq!(
            agents_scan_plan(&targets, &all_missing, true),
            vec![
                ScanDecision::Launch,
                ScanDecision::Launch,
                ScanDecision::Launch
            ]
        );

        // 既定が読めていれば仕組みは確認済み → Missing を空と読める
        let mut confirmed = all_missing.clone();
        confirmed[0] = 台帳(&[1]);
        assert_eq!(
            agents_scan_plan(&targets, &confirmed, true),
            vec![
                ScanDecision::Launch,
                ScanDecision::SkipProvablyEmpty,
                ScanDecision::SkipProvablyEmpty,
            ]
        );
    }

    #[test]
    fn 台帳を信頼しなくなったら全走査先を起こす() {
        let targets = vec![
            AgentScanTarget::Default,
            AgentScanTarget::ConfigDir("/a".into()),
            AgentScanTarget::ConfigDir("/b".into()),
        ];
        let ledgers = vec![台帳(&[]), 台帳(&[]), 台帳(&[])];
        assert_eq!(
            agents_scan_plan(&targets, &ledgers, false),
            vec![
                ScanDecision::Launch,
                ScanDecision::Launch,
                ScanDecision::Launch
            ],
            "#1011 以前の挙動へ戻ること"
        );
    }

    #[test]
    fn 台帳の件数が足りなくても計画は保守側へ倒れる() {
        // ledgers が targets より短い（読み取りが途中で失敗した等）
        let targets = vec![
            AgentScanTarget::Default,
            AgentScanTarget::ConfigDir("/a".into()),
        ];
        assert_eq!(
            agents_scan_plan(&targets, &[], true),
            vec![ScanDecision::Launch, ScanDecision::Launch]
        );
    }

    // --- #2017: 答えが要る範囲で台帳を絞ってから計画する -------------------------------

    /// 本番の構成（既定 + 明示 3。2026-10-13 の実測で 4 本並行）
    fn 本番相当の走査先_2017() -> Vec<AgentScanTarget> {
        vec![
            AgentScanTarget::Default,
            AgentScanTarget::ConfigDir("/acct-a".into()),
            AgentScanTarget::ConfigDir("/acct-b".into()),
            AgentScanTarget::ConfigDir("/acct-c".into()),
        ]
    }

    #[test]
    fn issue2017_会話idで絞るとその会話の居る走査先と既定だけを起こす() {
        let targets = 本番相当の走査先_2017();
        let ledgers = vec![台帳(&[1, 2]), 台帳(&[10]), 台帳(&[20, 21]), 台帳(&[30])];
        use ScanDecision::{Launch, SkipProvablyEmpty as Skip};
        assert_eq!(
            agents_scan_plan(
                &targets,
                &scope_ledgers(&ledgers, &|e| e.session_id == "s21"),
                true
            ),
            vec![Launch, Skip, Launch, Skip],
            "4 本 → 2 本（既定は #1011 どおり必ず起こす）"
        );
        // 範囲 = 全部は #1011 と同じ（全アカウントに live が居るので 4 本）
        assert_eq!(
            agents_scan_plan(&targets, &scope_ledgers(&ledgers, &|_| true), true),
            vec![Launch; 4]
        );
    }

    #[test]
    fn issue2017_ペインで絞るとそのペインのclaudeが居る走査先と既定だけを起こす() {
        let targets = 本番相当の走査先_2017();
        let ledgers = vec![台帳(&[1, 2]), 台帳(&[10]), 台帳(&[20, 21]), 台帳(&[30])];
        // 器のペイン 500 → zsh 501 → claude 21。別の器のペイン 600 → claude 30
        let parents: std::collections::HashMap<u32, u32> =
            [(501, 500), (21, 501), (30, 600), (10, 1), (20, 1)].into();
        let roots: std::collections::HashSet<u32> = [500].into();
        use ScanDecision::{Launch, SkipProvablyEmpty as Skip};
        assert_eq!(
            agents_scan_plan(
                &targets,
                &scope_ledgers(&ledgers, &|e| crate::agents::is_descendant_of(
                    e.pid, &roots, &parents
                )),
                true
            ),
            vec![Launch, Skip, Launch, Skip]
        );
        // どのアカウントにも居ない（codex のペイン等）= 既定だけ
        let roots: std::collections::HashSet<u32> = [999].into();
        assert_eq!(
            agents_scan_plan(
                &targets,
                &scope_ledgers(&ledgers, &|e| crate::agents::is_descendant_of(
                    e.pid, &roots, &parents
                )),
                true
            ),
            vec![Launch, Skip, Skip, Skip]
        );
    }

    /// 「材料が無い」を「範囲に居ない」と読み替えない（読めない台帳・信頼を失った台帳は起こす）
    #[test]
    fn issue2017_読めない台帳と信頼を失った台帳は絞らない() {
        let targets = 本番相当の走査先_2017();
        let ledgers = vec![
            台帳(&[1]),
            crate::claude_session::LedgerRead::Unreadable,
            crate::claude_session::LedgerRead::Missing,
            台帳(&[30]),
        ];
        let scoped = scope_ledgers(&ledgers, &|e| e.session_id == "s1");
        assert_eq!(scoped[1], crate::claude_session::LedgerRead::Unreadable);
        assert_eq!(scoped[2], crate::claude_session::LedgerRead::Missing);
        use ScanDecision::{Launch, SkipProvablyEmpty as Skip};
        assert_eq!(
            agents_scan_plan(&targets, &scoped, true),
            vec![Launch, Launch, Skip, Skip],
            "Missing は他の走査先で台帳の仕組みが確かめられたときだけ空と読む（#1011）"
        );
        assert_eq!(agents_scan_plan(&targets, &scoped, false), vec![Launch; 4]);
    }

    #[test]
    fn issue2017_走査の答えに会話idが居るか() {
        let out = br#"[{"pid":1,"sessionId":"a"},{"pid":2,"sessionId":"b"}]"#;
        assert!(agents_json_has_session(Some(out), "b"));
        assert!(!agents_json_has_session(Some(out), "c"));
        assert!(!agents_json_has_session(Some(b"not json"), "a"));
        assert!(!agents_json_has_session(None, "a"));
    }

    /// 直接起こす claude の PATH: 置き場を先頭へ（npm の `#!/usr/bin/env node` が同じ bin の node を引く）
    #[test]
    fn issue2017_直接起こすclaudeのpathは置き場を先頭へ足す() {
        let claude = std::path::Path::new("/opt/homebrew/bin/claude");
        let joined = |p: Option<std::ffi::OsString>| {
            p.map(|p| {
                std::env::split_paths(&p)
                    .map(|d| d.display().to_string())
                    .collect::<Vec<_>>()
            })
        };
        let thin = std::env::join_paths(["/usr/bin", "/bin"]).unwrap();
        assert_eq!(
            joined(direct_scan_path(claude, Some(thin))),
            Some(vec![
                "/opt/homebrew/bin".to_string(),
                "/usr/bin".into(),
                "/bin".into()
            ])
        );
        // 既に PATH に居れば重ねない
        let full = std::env::join_paths(["/usr/bin", "/opt/homebrew/bin"]).unwrap();
        assert_eq!(
            joined(direct_scan_path(claude, Some(full))),
            Some(vec!["/opt/homebrew/bin".to_string(), "/usr/bin".into()])
        );
        assert_eq!(
            joined(direct_scan_path(claude, None)),
            Some(vec!["/opt/homebrew/bin".to_string()])
        );
        // 置き場の無い名前だけ（解決できていない）は PATH を触らない
        assert_eq!(direct_scan_path(std::path::Path::new("claude"), None), None);
    }

    #[test]
    fn 鮮度は監視5秒とui30秒で分かれる() {
        assert_eq!(
            AgentScanFreshness::Monitoring.max_age(),
            std::time::Duration::from_secs(5)
        );
        assert_eq!(
            AgentScanFreshness::Ui.max_age(),
            std::time::Duration::from_secs(30)
        );
        assert!(
            AgentScanFreshness::Ui.max_age() > AgentScanFreshness::Monitoring.max_age(),
            "UI が監視より短いと UI 側が再走査を起こす（#1011 の目的が反転する）"
        );
    }

    #[test]
    fn 既定走査先はconfig_dirのパスを持ちalways_scanになる() {
        assert!(AgentScanTarget::Default.always_scan());
        assert!(!AgentScanTarget::ConfigDir("/a".into()).always_scan());
        assert_eq!(
            AgentScanTarget::ConfigDir("/a/b".into()).config_dir_path(),
            Some(PathBuf::from("/a/b"))
        );
        // `~` は展開する（accounts.yaml は `~` 正規化済みで持つ。#513）
        if let Some(home) = home_dir() {
            assert_eq!(
                AgentScanTarget::ConfigDir("~/x".into()).config_dir_path(),
                Some(home.join("x"))
            );
            assert_eq!(
                AgentScanTarget::Default.config_dir_path(),
                Some(home.join(".claude"))
            );
        }
    }

    #[test]
    fn merge_agents_jsonはsession_idで重複排除して結合する() {
        let a = br#"[{"sessionId":"s1","pid":1},{"sessionId":"s2","pid":2}]"#.to_vec();
        let b = br#"[{"sessionId":"s2","pid":2},{"sessionId":"s3","pid":3}]"#.to_vec();
        let merged = merge_agents_json(&[Some(a), Some(b)]).expect("結合できる");
        let v: serde_json::Value = serde_json::from_slice(&merged).unwrap();
        let ids: Vec<&str> = v
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["sessionId"].as_str().unwrap())
            .collect();
        assert_eq!(ids, vec!["s1", "s2", "s3"]);
    }

    #[test]
    fn merge_agents_jsonは一部失敗でも成功分を返し全滅でnoneになる() {
        let ok = br#"[{"sessionId":"s1"}]"#.to_vec();
        let merged = merge_agents_json(&[None, Some(ok), Some(b"not json".to_vec())])
            .expect("成功した走査先があれば Some");
        let v: serde_json::Value = serde_json::from_slice(&merged).unwrap();
        assert_eq!(v.as_array().unwrap().len(), 1);

        assert!(
            merge_agents_json(&[None, None]).is_none(),
            "全滅は従来どおり取得失敗（画面推定へフォールバック）"
        );
        // 「成功したが 0 件」は失敗ではない（該当アカウントに稼働中エージェントが無いだけ）
        let empty = merge_agents_json(&[Some(b"[]".to_vec())]).expect("空配列は成功");
        assert_eq!(empty, b"[]");
    }

    /// #877: 走査コマンドの 2 形（POSIX シェル片 / argv）は 1 か所から作るので必ず一致する
    #[test]
    fn agents走査のシェル片とargvが同じコマンドを指す() {
        assert_eq!(AGENTS_SCAN_ARGV.join(" "), "claude agents --json");
        assert_eq!(AGENTS_SCAN_ARGV[0], "claude");
        assert_eq!(&AGENTS_SCAN_ARGV[1..], &["agents", "--json"]);
    }

    /// macOS の従来出力を 1 バイトも変えないことの固定（#877 のリファクタ前と同一）
    #[test]
    fn agents走査のposix前置きは従来と同一で環境変数も同時に指定する() {
        let (prefix, env) = agent_scan_config_dir_env(&AgentScanTarget::Default);
        assert_eq!(prefix, "unset CLAUDE_CONFIG_DIR; ");
        assert_eq!(
            env, None,
            "既定は消す（プロセス env の紛れ込みを断つ。#571）"
        );
        assert_eq!(
            format!("{prefix}{}", AGENTS_SCAN_ARGV.join(" ")),
            "unset CLAUDE_CONFIG_DIR; claude agents --json"
        );

        let target = AgentScanTarget::ConfigDir("/Users/u/.claude-univ".into());
        let (prefix, env) = agent_scan_config_dir_env(&target);
        assert_eq!(prefix, "export CLAUDE_CONFIG_DIR=/Users/u/.claude-univ; ");
        assert_eq!(env, Some("/Users/u/.claude-univ"));
    }

    /// 空白や記号を含む config dir でもシェル片が壊れない（Windows パスもここを通る）
    #[test]
    fn agents走査の前置きはconfig_dirを引用する() {
        let target = AgentScanTarget::ConfigDir("C:\\Users\\My Name\\.claude".into());
        let (prefix, env) = agent_scan_config_dir_env(&target);
        assert_eq!(
            prefix,
            "export CLAUDE_CONFIG_DIR='C:\\Users\\My Name\\.claude'; "
        );
        // env は引用しない（`Command::env` は生の値を渡す）
        assert_eq!(env, Some("C:\\Users\\My Name\\.claude"));
    }

    // --- プロファイル種別と CRUD（Issue #721）---

    /// プロファイル名はファイル名にも `tako master -<name>` にも入るので、
    /// パス区切り・親ディレクトリ参照・空白・記号を通してはいけない
    #[test]
    fn プロファイル名の検証がパス脱出と記号を拒否する() {
        for ok in ["default", "sol", "my-profile", "a_b.2", "Team1"] {
            assert!(validate_profile_name(ok).is_ok(), "'{ok}' は許可されるべき");
        }
        for bad in [
            "", "..", ".hidden", "../evil", "a/b", "a\\b", "a b", "a;rm -rf", "a$(id)", "-x",
        ] {
            // 先頭 '-' はコマンド引数と紛れるので不許可（記号チェックで落ちる）
            assert!(
                validate_profile_name(bad).is_err(),
                "'{bad}' は拒否されるべき"
            );
        }
    }

    /// 種別の文字列表現は CLI / MCP / IPC の正本。VALUES と parse/as_str が一致すること
    #[test]
    fn プロファイル種別の文字列表現が往復する() {
        for value in ProfileKind::VALUES {
            let kind = ProfileKind::parse(value).expect("VALUES はパースできる");
            assert_eq!(kind.as_str(), *value);
        }
        assert!(ProfileKind::parse("Master").is_err(), "大文字は受理しない");
        assert!(ProfileKind::parse("worker").is_err());
        // 起動コマンドと既定 effort が種別ごとに違う（solo はエコ運用）
        assert_eq!(ProfileKind::Master.launch_bin(), "tako master");
        assert_eq!(ProfileKind::Solo.launch_bin(), "tako solo");
        assert_eq!(
            ProfileKind::Master.default_profile().effort,
            DEFAULT_PROFILE_EFFORT
        );
        assert_eq!(
            ProfileKind::Solo.default_profile().effort,
            SOLO_DEFAULT_EFFORT
        );
    }

    /// create は既存を上書きしない（誤操作で設定を消さない）。delete は不在を報告する
    #[test]
    fn createは既存を上書きせずdeleteは不在を報告する() {
        let dir = std::env::temp_dir().join(format!("tako-721-crud-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("一時ディレクトリを作れる");
        let path = dir.join("p.yaml");

        let first = Profile {
            effort: "high".into(),
            model: Some("keep-me".into()),
            ..Default::default()
        };
        assert!(create_profile_at(&path, &first).is_ok());
        let loaded = Profile::load_from_or_default(&path).expect("読み直せる");
        assert_eq!(loaded.model.as_deref(), Some("keep-me"));
        assert_eq!(loaded.effort, "high");

        // 2 回目は Exists で拒否され、中身は 1 回目のまま
        let second = Profile::default();
        assert!(
            matches!(create_profile_at(&path, &second), Err(CreateError::Exists)),
            "既存があれば Exists"
        );
        let after = Profile::load_from_or_default(&path).expect("読み直せる");
        assert_eq!(after.model.as_deref(), Some("keep-me"), "上書きされない");

        assert!(delete_profile_at(&path).is_ok());
        assert!(!path.is_file());
        assert!(
            matches!(delete_profile_at(&path), Err(None)),
            "不在は Err(None)"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// [1m] 警告は master / worker で別々に出る。inherit で同一モデルなら master 分のみ
    #[test]
    fn 参照整合性の警告が1mモデルを検出する() {
        // projects / accounts を参照しないプロファイルなので設定ファイルを読まない
        let plain = Profile::default();
        assert!(
            profile_warnings(&plain, "p1", ProfileKind::Master).is_empty(),
            "既定は警告なし"
        );

        let one_m = Profile {
            model: Some("claude-opus-4-6[1m]".into()),
            ..Default::default()
        };
        let w = profile_warnings(&one_m, "p1", ProfileKind::Master);
        assert_eq!(w.len(), 1, "inherit で同一モデルなら master 分のみ: {w:?}");
        assert!(w[0].text_in(tako_core::i18n::Lang::Ja).contains("master"));
        // 解除はこのプロファイルの model（#2918）
        assert!(
            w[0].text_in(tako_core::i18n::Lang::Ja)
                .contains("`tako orchestrator profiles set p1 --clear-model`"),
            "{w:?}"
        );
        let w = profile_warnings(&one_m, "p1", ProfileKind::Solo);
        assert!(
            w[0].text_in(tako_core::i18n::Lang::En)
                .contains("`tako orchestrator profiles set p1 --solo --clear-model`"),
            "solo のプロファイルは --solo で指す: {w:?}"
        );
        // solo のプロファイルの見出しは solo（master は居ない。#2925）
        assert!(
            w[0].text_in(tako_core::i18n::Lang::Ja)
                .starts_with("[警告] solo のモデル "),
            "{w:?}"
        );

        let both = Profile {
            model: Some("claude-opus-4-6".into()),
            worker_model_policy: WorkerModelPolicy::Fixed,
            worker_model: Some("claude-sonnet-5[1m]".into()),
            ..Default::default()
        };
        let w = profile_warnings(&both, "p1", ProfileKind::Master);
        assert_eq!(w.len(), 1, "worker 側だけ [1m]: {w:?}");
        assert!(w[0].text_in(tako_core::i18n::Lang::Ja).contains("worker"));
        // ポリシーの段（fixed の worker_model）の [1m] は --clear-worker-model で外れる（#2918）
        assert!(
            w[0].text_in(tako_core::i18n::Lang::Ja)
                .contains("`tako orchestrator profiles set p1 --clear-worker-model`"),
            "{w:?}"
        );
        // solo は worker を spawn しないので worker の [1m] は言わない（#2915）
        let w = profile_warnings(&both, "p1", ProfileKind::Solo);
        assert!(w.is_empty(), "solo は worker の [1m] を言わない: {w:?}");
    }

    /// プロファイル本人の `[1m]` 警告の見出しは kind の語（master / solo）で、`profiles show` の warnings と
    /// `tako master` / `tako solo` の起動の警告（`profile_one_m_model_note`）が同じ文を出す（#2925）
    #[test]
    fn プロファイル本人の1m警告の見出しはkindの語で起動とshowがそろう() {
        use tako_core::i18n::Lang;
        let one_m = Profile {
            model: Some("claude-opus-4-6[1m]".into()),
            ..Default::default()
        };
        for (kind, ja, en) in [
            (
                ProfileKind::Master,
                "[警告] master のモデル 'claude-opus-4-6[1m]' は 1M コンテキスト版のため",
                "[warning] the master model 'claude-opus-4-6[1m]' is a 1M-context model",
            ),
            (
                ProfileKind::Solo,
                "[警告] solo のモデル 'claude-opus-4-6[1m]' は 1M コンテキスト版のため",
                "[warning] the solo model 'claude-opus-4-6[1m]' is a 1M-context model",
            ),
        ] {
            let launch = profile_one_m_model_note(&one_m, "p1", kind)
                .unwrap_or_else(|| panic!("{kind:?}: [1m] の model に警告が出ない"));
            let show = profile_warnings(&one_m, "p1", kind);
            assert_eq!(show.len(), 1, "{kind:?}: {show:?}");
            for (lang, head) in [(Lang::Ja, ja), (Lang::En, en)] {
                let launch = launch.text_in(lang);
                assert!(
                    launch.starts_with(head),
                    "{kind:?}（{lang:?}）の起動の警告の見出しが kind の語でない:\n  want: {head}…\n  got:  {launch}"
                );
                assert_eq!(
                    show[0].text_in(lang),
                    launch,
                    "{kind:?}（{lang:?}）: profiles show の warnings と起動の警告がずれる"
                );
            }
        }

        // 言わない側の境界: model が無い・[1m] でない・claude 以外の master / solo（#127）は両 kind とも黙る
        let silent = [
            Profile::default(),
            Profile {
                model: Some("claude-opus-4-6".into()),
                ..Default::default()
            },
            Profile {
                model: Some("gpt-5[1m]".into()),
                master_agent: Some("codex".into()),
                ..Default::default()
            },
        ];
        for profile in &silent {
            for kind in [ProfileKind::Master, ProfileKind::Solo] {
                assert!(
                    profile_one_m_model_note(profile, "p1", kind).is_none(),
                    "{kind:?}: 言わないはずの形で警告が出る: {profile:?}"
                );
                // worker の [1m]（#2915）は別の口なので、本人の見出しの警告が無いことだけを見る
                let own = format!("[警告] {} のモデル", kind.as_str());
                let show = profile_warnings(profile, "p1", kind);
                assert!(
                    !show
                        .iter()
                        .any(|n| n.text_in(Lang::Ja).starts_with(&own)),
                    "{kind:?}: 言わないはずの形で warnings に本人の [1m] 警告が出る: {profile:?} → {show:?}"
                );
            }
        }
    }
}
