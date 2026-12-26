//! setup_undo — tako が外へ書いた連携を外し、データは残す（`tako setup undo`。Issue #2788）
//!
//! tako を消した後に残ると害になるもの（消えた tako を指す MCP 登録 = agent の起動のたびに MCP の
//! 接続に失敗する、など）を、tako を消す**前**に 1 回で外す。Windows のアンインストーラー
//! （`installer/windows/tako.iss` の `usUninstall`）がこれを呼び、macOS は `brew uninstall` の前に
//! 利用者が打つ（cask の uninstall の段は `brew upgrade` でも走るので使わない。FR-2.14.20）。
//!
//! | 外すもの | 置き場 | 外す条件 |
//! |---|---|---|
//! | MCP 登録（claude） | 設定 dir ごとの `.claude.json`（既定は `~/.claude.json`）・旧 `settings.json` | 名前が tako で command が tako の実行ファイル |
//! | MCP 登録（codex） | `$CODEX_HOME/config.toml` の `[mcp_servers.tako]` | 同上 |
//! | MCP 登録（agy） | `~/.gemini/config/mcp_config.json` | 同上 |
//! | 指示ファイルの同期ブロック | `~/.claude/CLAUDE.md` / `~/.codex/AGENTS.md` / `~/.gemini/GEMINI.md` | 始まりと終わりの印の間（`tako agents sync-rules` が書いたもの） |
//! | tako mod の skills | 設定 dir ごとの `skills/tako` | 印つきの写し（`tako mod uninstall` と同じ 1 実装） |
//! | tako CLI の symlink（unix） | `~/.local/bin/tako` | symlink だけ |
//! | PATH のブロック（unix） | `.zprofile` ほか | 印の間。通している置き場に他のコマンドが残るなら残す |
//! | ユーザー環境変数 Path（Windows） | `HKCU\Environment\Path` | tako を入れた先のエントリだけ |
//! | 以前の版のシェル統合（Windows） | `$PROFILE` | 印の間（#2432 より前の版が書いたもの） |
//! | WebView2 のキャッシュ（Windows） | `%LOCALAPPDATA%\tako\WebView2`・入れた先の `tako-app.exe.WebView2` | データではない |
//!
//! **data dir（設定・レイアウト・ログ・会話のカタログ）は 1 バイトも変えない**（利用者の判断
//! 2026-11-08）。書き先が data dir の下なら断り（[`KeepReason::InsideDataDir`]）、persist.log にも
//! 書かない。利用者が自分で書いた本文・tako 以外の MCP 登録・手の入った mod の写しには触れない。
//!
//! 冪等で、1 つ失敗しても残りは進め、何を外して何を残したかを [`Report`] で返す。
//! 置き場は [`Targets`] に集めて渡す（製品は [`Targets::from_process`]、テストは砂場）。
//! 検証プロセス（テスト・`TAKO_ISOLATED`・セルフテスト）は一時 dir の外へ書かない
//! （`claude_mod_install::write_guard` と同じ番人）。Windows の Path（利用者全体のレジストリ）は
//! 読みもせず、触らなかったことを [`KeepReason::VerificationRegistry`] で知らせる（#2959。門は setup の
//! PATH の段と同じ `user_path::skip_for_verification`）。
//!
//! MCP 登録の除去と指示ファイルの同期ブロックの除去は、登録・事前信頼と同じ共通の書き手
//! `config_io::update_agent_config`（入口 `update_mcp_config_with`）を通す（#3065）。claude / codex / agy の
//! 本体も読み書きする利用者のファイルなので、書き込みごとに固有の tmp 名・`sync_all`・元の permissions の
//! 引き継ぎ・パスごとの錠・置き換える直前の読み直しで書く。外す手順は読み直した今の中身へ当て直すので、
//! 最初に読んでから書くまでに本体が書いた設定を消さない。symlink は辿った先を書く（dotfiles の symlink を保つ）

use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use tako_core::claude_mod_install as mod_core;
use tako_core::i18n::Lang;
use tako_core::platform::user_path::{self, UserPathValue};
use tako_core::shell_profile::{self, ShellKind};

use crate::agent_mcp::{self, Unregister};
use crate::claude_mod_install::{self as mod_install, Source, Target};
use crate::config_io::{AgentConfigError, AgentConfigWrite};
use crate::SetupRefusal;

/// #3065 の A/B。`TAKO_3065_LEGACY=1` で、MCP 登録の除去と指示ファイルの同期ブロックの除去を修正前の直書き
/// （読む → 外す → `std::fs::write` でその場を切り詰めて書く。錠・tmp・fsync・読み直しなし）へ戻す。
/// **検証プロセスでだけ読む**（`tako_core::paths::is_verification_process`。本番は env があっても修正後のまま）
pub const UNDO_WRITE_LEGACY_ENV: &str = "TAKO_3065_LEGACY";

/// [`UNDO_WRITE_LEGACY_ENV`] を読む（検証プロセスでだけ。本番は常に `false`）
fn undo_write_legacy() -> bool {
    tako_core::paths::is_verification_process()
        && std::env::var_os(UNDO_WRITE_LEGACY_ENV).is_some_and(|v| !v.is_empty())
}

/// 利用者の設定ファイル・指示ファイルの書き方（#3065。A/B と注入）。本番は [`UndoWrite::from_env`]
#[derive(Default)]
struct UndoWrite<'a> {
    /// 共通の書き手の書き方（`TAKO_3045_LEGACY` / `TAKO_3045_WINDOW_MS` と、テストが窓へ差し込む別の書き手）
    w: AgentConfigWrite<'a>,
    /// 修正前の直書き（[`UNDO_WRITE_LEGACY_ENV`]）
    legacy: bool,
}

impl UndoWrite<'static> {
    fn from_env() -> Self {
        Self {
            w: AgentConfigWrite::from_env(),
            legacy: undo_write_legacy(),
        }
    }
}

/// 片付けの 1 項目の種類（応答の `kind`）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Mcp,
    Instructions,
    ModSkills,
    CliLink,
    PathBlock,
    UserPath,
    ShellIntegration,
    Cache,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Mcp => "mcp",
            Kind::Instructions => "instructions",
            Kind::ModSkills => "mod_skills",
            Kind::CliLink => "cli_link",
            Kind::PathBlock => "path_block",
            Kind::UserPath => "user_path",
            Kind::ShellIntegration => "shell_integration",
            Kind::Cache => "cache",
        }
    }
}

/// 外さずに残した理由
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeepReason {
    /// 名前は tako だが tako の実行ファイルを指していない
    NotTakoCommand { command: String },
    /// 読めない（OS の読み込みの誤り・UTF-8 でない）
    Unreadable { error: String },
    /// JSON / TOML として読めない（位置だけ。中身は引用しない = #2230）
    Broken { line: usize, column: usize },
    /// 同期ブロックの始まりの印だけがあって終わりの印が無い
    UnterminatedBlock,
    /// codex の登録が見出しの表の形でない
    UnsupportedShape,
    /// PATH のブロックが通している置き場に、まだ他のコマンドがある
    DirStillUsed { dirs: Vec<String> },
    /// tako が置いたものではない（手の入った mod の写し・symlink でない tako CLI）
    NotOurs,
    /// data dir の下（守る）
    InsideDataDir,
    /// 検証プロセスで一時 dir の外（書かない）
    OutsideSandbox,
    /// 検証プロセスなので、利用者全体のレジストリ（ユーザー環境変数 Path）は読みも書きもしない（#2959）
    VerificationRegistry,
}

impl KeepReason {
    pub fn code(&self) -> &'static str {
        match self {
            KeepReason::NotTakoCommand { .. } => "not_tako_command",
            KeepReason::Unreadable { .. } => "unreadable",
            KeepReason::Broken { .. } => "broken",
            KeepReason::UnterminatedBlock => "unterminated_block",
            KeepReason::UnsupportedShape => "unsupported_shape",
            KeepReason::DirStillUsed { .. } => "dir_still_used",
            KeepReason::NotOurs => "not_ours",
            KeepReason::InsideDataDir => "inside_data_dir",
            KeepReason::OutsideSandbox => "outside_sandbox",
            KeepReason::VerificationRegistry => "verification_registry",
        }
    }
}

/// 1 項目の結末
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// 外した
    Removed,
    /// 外す（dry-run。まだ何も変えていない）
    WouldRemove,
    /// もともと無い
    Absent,
    /// 外さずに残した
    Kept(KeepReason),
    /// 外そうとして失敗した（OS のエラー文）
    Failed(String),
}

impl Outcome {
    pub fn code(&self) -> &'static str {
        match self {
            Outcome::Removed => "removed",
            Outcome::WouldRemove => "would_remove",
            Outcome::Absent => "absent",
            Outcome::Kept(_) => "kept",
            Outcome::Failed(_) => "failed",
        }
    }
}

/// 片付けの 1 項目
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub kind: Kind,
    /// 対象の agent（MCP 登録・指示ファイル）
    pub agent: Option<&'static str>,
    /// 置き場（ファイル・dir。Windows の Path は `HKCU\Environment\Path: <dir>`）
    pub path: String,
    pub outcome: Outcome,
}

/// Windows のユーザー環境変数 Path の読み書き（製品はレジストリ・テストは偽物）
pub trait UserPathStore {
    fn read(&self) -> Result<UserPathValue, String>;
    fn write(&self, value: &UserPathValue) -> Result<(), String>;
}

/// 本物のユーザー環境変数 Path（境界 B23）
struct RegistryStore;

impl UserPathStore for RegistryStore {
    fn read(&self) -> Result<UserPathValue, String> {
        user_path::read()
    }
    fn write(&self, value: &UserPathValue) -> Result<(), String> {
        user_path::write(value)
    }
}

/// Windows の Path から外す tako の入れた先
pub struct UserPathTarget {
    pub tako_dir: PathBuf,
    pub store: Box<dyn UserPathStore>,
}

/// 片付けが見る置き場。製品は [`Targets::from_process`]、テストは砂場の値を直に入れる
#[derive(Default)]
pub struct Targets {
    /// 守る置き場（data dir）。この下には一切書かない
    pub protected: Vec<PathBuf>,
    /// 検証プロセスか（一時 dir の外へ書かない）
    pub verification: bool,
    /// claude の `.claude.json`（設定 dir ごと）
    pub claude_json: Vec<PathBuf>,
    /// 以前の版が MCP 登録を書いた claude の `settings.json`
    pub claude_settings: Vec<PathBuf>,
    /// tako mod の skills を探す claude の設定 dir
    pub claude_config_dirs: Vec<Target>,
    pub codex_config: Option<PathBuf>,
    pub agy_config: Option<PathBuf>,
    /// (agent, 指示ファイル)
    pub instructions: Vec<(&'static str, PathBuf)>,
    /// tako CLI の symlink（unix）
    pub cli_link: Option<PathBuf>,
    /// tako の PATH ブロックが入りうる profile（unix）
    pub profiles: Vec<(ShellKind, PathBuf)>,
    /// PATH のブロックが通している置き場（unix。他のコマンドが残るならブロックを残す）
    pub path_dirs: Vec<PathBuf>,
    /// Windows のユーザー環境変数 Path
    pub user_path: Option<UserPathTarget>,
    /// 検証プロセスなので触らなかった tako の入れた先（Windows のユーザー環境変数 Path。#2959）。
    /// レジストリは読まないので、在るかどうかは分からないまま「触っていない」と知らせる
    pub user_path_skipped: Option<PathBuf>,
    /// 以前の版がシェル統合のブロックを書いた `$PROFILE`（Windows）
    pub ps_profiles: Vec<PathBuf>,
    /// 消すキャッシュの dir（Windows の WebView2）
    pub caches: Vec<PathBuf>,
    /// キャッシュを消した後、空なら消す親（`%LOCALAPPDATA%\tako`）
    pub cache_parent: Option<PathBuf>,
}

impl Targets {
    /// このプロセスから見た置き場（CLI・dispatch・アンインストーラーが通る 1 本）
    pub fn from_process() -> Result<Self, SetupRefusal> {
        let home = tako_core::paths::home_dir().ok_or(SetupRefusal::BootstrapHomeUnresolved)?;
        let data_dir = tako_core::paths::data_dir();
        let verification = tako_core::paths::is_verification_process();
        // claude の設定 dir（既定・accounts.yaml・CLAUDE_CONFIG_DIR）= tako mod と同じ集め方
        let claude_config_dirs = mod_install::collect_targets(&mod_install::target_inputs(&[]));
        let mut targets = Targets {
            protected: data_dir.clone().into_iter().collect(),
            verification,
            claude_json: claude_json_paths(&claude_config_dirs),
            claude_settings: claude_config_dirs
                .iter()
                .map(|t| t.dir.join("settings.json"))
                .collect(),
            claude_config_dirs,
            codex_config: agent_mcp::config_path(crate::orchestrator::agent::WorkerAgent::Codex),
            agy_config: agent_mcp::config_path(crate::orchestrator::agent::WorkerAgent::Agy),
            instructions: crate::agents_sync::AgentKind::all()
                .iter()
                .filter_map(|a| Some((a.label(), a.target_path()?)))
                .collect(),
            ..Targets::default()
        };
        let placement = tako_core::tako_cli_path::plan_here(&home);
        if cfg!(windows) {
            // 検証プロセスは本物のレジストリに触らない（#2788）。#2959 からは触らなかったことも知らせる
            // （門は setup の PATH の段と同じ `user_path::skip_for_verification` の 1 実装）。
            // 検証プロセス + `TAKO_2959_LEGACY=1` は #2959 前 = 触らず、知らせもしない
            if let Some(p) = placement {
                if user_path::skip_for_verification() {
                    targets.user_path_skipped = Some(p.dir);
                } else if !verification {
                    targets.user_path = Some(UserPathTarget {
                        tako_dir: p.dir,
                        store: Box::new(RegistryStore),
                    });
                }
            }
            targets.ps_profiles = tako_core::shell_integration::legacy_blocks()
                .into_iter()
                .map(|b| b.path)
                .collect();
            let local = tako_core::paths::local_data_dir();
            if let Some(local) = local.filter(|l| Some(l) != data_dir.as_ref()) {
                targets
                    .caches
                    .push(local.join(tako_core::platform::webview2::DIR_NAME));
                targets.cache_parent = Some(local);
            }
            if let Some(exe_dir) = std::env::current_exe()
                .ok()
                .and_then(|e| e.parent().map(Path::to_path_buf))
            {
                targets
                    .caches
                    .push(tako_core::platform::webview2::legacy_dir_beside(&exe_dir));
            }
        } else {
            targets.path_dirs = placement.iter().map(|p| p.dir.clone()).collect();
            targets.cli_link = placement.and_then(|p| p.link);
            for agent in crate::setup_bootstrap::bootstrap_agents() {
                let dir = crate::setup_bootstrap::recipe_for(agent).launcher_dir_in(&home);
                if !targets.path_dirs.contains(&dir) {
                    targets.path_dirs.push(dir);
                }
            }
            targets.profiles = shell_profile::PATH_BLOCK_PROFILES
                .iter()
                .map(|(shell, rel)| (*shell, home.join(rel)))
                .collect();
        }
        Ok(targets)
    }
}

/// claude の設定 dir から `.claude.json` の置き場を引く（実測 2026-11-08・claude 2.1.301:
/// `CLAUDE_CONFIG_DIR=X` なら `X/.claude.json`、既定（`~/.claude`）なら `~/.claude.json`）。
///
/// 規則は `tako_core::claude_config::global_json` の 1 実装（MCP の登録の書き先と同じ = #2906）。
/// 既定の dir は「未設定」（= そのホーム直下）と「既定を明示」（= dir の中）の両方を見る
pub fn claude_json_paths(dirs: &[Target]) -> Vec<PathBuf> {
    use tako_core::claude_config::global_json;
    let mut out: Vec<PathBuf> = Vec::new();
    let mut push = |p: Option<PathBuf>| {
        if let Some(p) = p.filter(|p| !out.contains(p)) {
            out.push(p);
        }
    };
    for t in dirs {
        if t.sources.contains(&Source::Default) {
            push(global_json(None, t.dir.parent()));
        }
        push(global_json(Some(&t.dir), None));
    }
    out
}

/// 片付けの結果
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub dry_run: bool,
    pub items: Vec<Item>,
    /// 残したデータの置き場（data dir）
    pub kept_data: Option<PathBuf>,
}

/// 片付けを実行する（`dry_run` なら判断だけ）。1 つ失敗しても残りは進める
pub fn run(t: &Targets, dry_run: bool) -> Report {
    run_with(t, dry_run, &UndoWrite::from_env())
}

/// [`run`] の書き方を引数で受ける版（テストが A/B の腕と注入を渡す口）
fn run_with(t: &Targets, dry_run: bool, uw: &UndoWrite<'_>) -> Report {
    let mut items: Vec<Item> = Vec::new();
    // 1. MCP 登録
    let mcp_files = (t.claude_json.iter().chain(&t.claude_settings))
        .map(|p| ("claude", p, FileForm::Json))
        .chain(t.codex_config.iter().map(|p| ("codex", p, FileForm::Toml)))
        .chain(t.agy_config.iter().map(|p| ("agy", p, FileForm::Json)));
    for (agent, path, form) in mcp_files {
        items.push(unregister_file(t, Some(agent), path, form, dry_run, uw));
    }
    // 2. 指示ファイルの同期ブロック
    for (agent, path) in &t.instructions {
        items.push(Item {
            kind: Kind::Instructions,
            agent: Some(agent),
            path: display(path),
            outcome: undo_synced_block(t, path, dry_run, uw),
        });
    }
    // 3. tako mod の skills
    items.extend(undo_mod_skills(t, dry_run));
    // 4. PATH
    if let Some(link) = &t.cli_link {
        items.push(Item {
            kind: Kind::CliLink,
            agent: None,
            path: display(link),
            outcome: undo_cli_link(t, link, dry_run),
        });
    }
    let still_used = dirs_still_used(&t.path_dirs, t.cli_link.as_deref());
    for (shell, profile) in &t.profiles {
        items.push(Item {
            kind: Kind::PathBlock,
            agent: None,
            path: display(profile),
            outcome: undo_path_block(t, *shell, profile, &still_used, dry_run),
        });
    }
    if let Some(up) = &t.user_path {
        items.push(Item {
            kind: Kind::UserPath,
            agent: None,
            path: format!("HKCU\\Environment\\Path: {}", up.tako_dir.display()),
            outcome: undo_user_path(up, dry_run),
        });
    }
    // #2959: 検証プロセスはレジストリを読みもしない（在るかどうかも見ない）。触らなかったことだけ知らせる
    if let Some(dir) = &t.user_path_skipped {
        items.push(Item {
            kind: Kind::UserPath,
            agent: None,
            path: format!("HKCU\\Environment\\Path: {}", dir.display()),
            outcome: Outcome::Kept(KeepReason::VerificationRegistry),
        });
    }
    // 5. 以前の版のシェル統合（Windows の $PROFILE）
    for path in &t.ps_profiles {
        items.push(Item {
            kind: Kind::ShellIntegration,
            agent: None,
            path: display(path),
            outcome: undo_ps_profile(t, path, dry_run),
        });
    }
    // 6. キャッシュ
    for dir in &t.caches {
        items.push(Item {
            kind: Kind::Cache,
            agent: None,
            path: display(dir),
            outcome: remove_cache(t, dir, dry_run),
        });
    }
    if let Some(parent) = t.cache_parent.as_deref().filter(|_| !dry_run) {
        let empty = std::fs::read_dir(parent).is_ok_and(|mut d| d.next().is_none());
        if empty && guard(t, parent).is_none() {
            let _ = std::fs::remove_dir(parent);
        }
    }
    Report {
        dry_run,
        items,
        kept_data: t.protected.first().cloned(),
    }
}

fn display(path: &Path) -> String {
    tako_core::paths::shorten_home(&path.display().to_string())
}

/// 書いてよいか（data dir の下・検証プロセスの一時 dir の外は断る）
fn guard(t: &Targets, path: &Path) -> Option<KeepReason> {
    if t.protected.iter().any(|p| path.starts_with(p)) {
        return Some(KeepReason::InsideDataDir);
    }
    if mod_core::write_guard(path, t.verification).is_err() {
        return Some(KeepReason::OutsideSandbox);
    }
    None
}

/// ファイルを読む（無ければ `Ok(None)`）
fn read_text(path: &Path) -> Result<Option<String>, String> {
    match std::fs::read(path) {
        Ok(bytes) => String::from_utf8(bytes)
            .map(Some)
            .map_err(|_| "not UTF-8".to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

/// 読み直した今の中身へ外す手順を当て直したとき、書かずに止まる理由（#3065）
enum Stop {
    /// 結末が決まった（tako の登録でなくなった・壊れた・終わりの印が消えた = 残す）
    Settled(Outcome),
    /// 外すとファイルが空になる（同期ブロックだけになった = tako が作ったものとして消す）
    RemoveFile,
}

/// 利用者の設定ファイル・指示ファイルから tako の部分を外して書き換える（#3065）。
///
/// 書き込みは共通の書き手 `config_io::update_agent_config`（入口 `update_mcp_config_with`）の 1 実装 =
/// 書き込みごとに固有の tmp 名・`sync_all`・元の permissions の引き継ぎ・パスごとの錠・置き換える直前の
/// 読み直し・symlink は辿った先を書く（利用者の dotfiles の symlink を実体のファイルで置き換えない）。
/// `edit` は読み直した今の中身を受けて外した後の中身を返す（`Ok(None)` = もう外れている）。読み直しで組み直す
/// たびに呼ぶので副作用を持たせない。#3065 より前は `std::fs::write` でその場を切り詰めて直に書き、
/// 動いている claude が切り詰め途中の `.claude.json` を読みえた・読んでから書くまでに本体が書いた設定を
/// 消した・書く途中で失敗すると切り詰めたファイルを残した
fn rewrite(
    t: &Targets,
    path: &Path,
    dry_run: bool,
    uw: &UndoWrite<'_>,
    mut edit: impl FnMut(&str) -> Result<Option<String>, Stop>,
) -> Outcome {
    if let Some(reason) = guard(t, path) {
        return Outcome::Kept(reason);
    }
    if dry_run {
        return Outcome::WouldRemove;
    }
    let written =
        crate::config_io::update_mcp_config_with(path, &uw.w, uw.legacy, |text| match text {
            // 読み直したら無い = 他の書き手が消した（作らない）
            None => Ok(None),
            Some(text) => edit(text),
        });
    match written {
        Ok(true) => Outcome::Removed,
        // 読み直したらもう外れていた（他の書き手が外した）
        Ok(false) => Outcome::Absent,
        Err(AgentConfigError::Edit(Stop::Settled(outcome))) => outcome,
        Err(AgentConfigError::Edit(Stop::RemoveFile)) => remove_file(t, path, false),
        Err(AgentConfigError::Read(error)) => Outcome::Kept(KeepReason::Unreadable { error }),
        Err(AgentConfigError::TmpWrite { error, .. } | AgentConfigError::Rename(error)) => {
            Outcome::Failed(error)
        }
        // 書き換えるたびに他の書き手が書いていた = 何も書いていない（相手の書き込みを消さない）
        Err(AgentConfigError::Contended { attempts }) => {
            Outcome::Failed(UndoText::Contended { attempts }.text_in(tako_core::i18n::lang()))
        }
    }
}

#[derive(Clone, Copy)]
enum FileForm {
    Json,
    Toml,
}

/// 設定ファイルの中身から tako の MCP 登録を外す手順（最初の読みと読み直しの両方が通る 1 実装）
fn unregister_plan(form: FileForm, text: &str) -> Unregister {
    match form {
        FileForm::Json => agent_mcp::unregister_json(text),
        FileForm::Toml => agent_mcp::unregister_toml(text),
    }
}

/// 外さない登録の結末（`Removed` / `Absent` は呼び手が扱う）
fn unregister_kept(plan: Unregister) -> Outcome {
    match plan {
        Unregister::Absent | Unregister::Removed(_) => Outcome::Absent,
        Unregister::NotTako { command } => Outcome::Kept(KeepReason::NotTakoCommand { command }),
        Unregister::Broken { line, column } => Outcome::Kept(KeepReason::Broken { line, column }),
        Unregister::UnsupportedShape => Outcome::Kept(KeepReason::UnsupportedShape),
    }
}

/// 設定ファイルから tako の MCP 登録を外す
fn unregister_file(
    t: &Targets,
    agent: Option<&'static str>,
    path: &Path,
    form: FileForm,
    dry_run: bool,
    uw: &UndoWrite<'_>,
) -> Item {
    let outcome = match read_text(path) {
        Ok(None) => Outcome::Absent,
        Err(error) => Outcome::Kept(KeepReason::Unreadable { error }),
        Ok(Some(text)) => match unregister_plan(form, &text) {
            Unregister::Absent => Outcome::Absent,
            // 外す登録がある = 共通の書き手で書く。外す手順は読み直した今の中身へ当て直す
            Unregister::Removed(_) => rewrite(t, path, dry_run, uw, |now| {
                match unregister_plan(form, now) {
                    Unregister::Removed(body) => Ok(Some(body)),
                    Unregister::Absent => Ok(None),
                    kept => Err(Stop::Settled(unregister_kept(kept))),
                }
            }),
            kept => unregister_kept(kept),
        },
    };
    Item {
        kind: Kind::Mcp,
        agent,
        path: display(path),
        outcome,
    }
}

/// 指示ファイルから同期ブロックを外す（ブロックだけのファイル = tako が作ったものは消す）
fn undo_synced_block(t: &Targets, path: &Path, dry_run: bool, uw: &UndoWrite<'_>) -> Outcome {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Outcome::Absent,
        Err(e) => {
            return Outcome::Kept(KeepReason::Unreadable {
                error: e.to_string(),
            })
        }
    };
    let marker = crate::agents_sync::BEGIN_MARKER.as_bytes();
    if !bytes.windows(marker.len()).any(|w| w == marker) {
        return Outcome::Absent;
    }
    let Ok(text) = String::from_utf8(bytes) else {
        return Outcome::Kept(KeepReason::Unreadable {
            error: "not UTF-8".into(),
        });
    };
    match crate::agents_sync::remove_synced_block(&text) {
        Ok(None) => Outcome::Absent,
        Err(crate::agents_sync::UnterminatedBlock) => Outcome::Kept(KeepReason::UnterminatedBlock),
        Ok(Some(rest)) if rest.is_empty() => remove_file(t, path, dry_run),
        // 外す手順は読み直した今の中身へ当て直す（最初に読んだ後に利用者・本体が足した本文を消さない）
        Ok(Some(_)) => {
            rewrite(
                t,
                path,
                dry_run,
                uw,
                |now| match crate::agents_sync::remove_synced_block(now) {
                    Ok(None) => Ok(None),
                    Ok(Some(rest)) if rest.is_empty() => Err(Stop::RemoveFile),
                    Ok(Some(rest)) => Ok(Some(rest)),
                    Err(crate::agents_sync::UnterminatedBlock) => {
                        Err(Stop::Settled(Outcome::Kept(KeepReason::UnterminatedBlock)))
                    }
                },
            )
        }
    }
}

fn remove_file(t: &Targets, path: &Path, dry_run: bool) -> Outcome {
    if let Some(reason) = guard(t, path) {
        return Outcome::Kept(reason);
    }
    if dry_run {
        return Outcome::WouldRemove;
    }
    match std::fs::remove_file(path) {
        Ok(()) => Outcome::Removed,
        Err(e) => Outcome::Failed(e.to_string()),
    }
}

/// tako mod の skills（`tako mod uninstall` と同じ 1 実装 = 印つきの写しだけを外す）
fn undo_mod_skills(t: &Targets, dry_run: bool) -> Vec<Item> {
    let ctx = mod_install::Context {
        enabled: true,
        legacy: false,
        claude_version: None,
        verification: t.verification,
    };
    let expected = mod_core::Expected::current();
    let mut items = Vec::new();
    let mut eligible = Vec::new();
    for target in &t.claude_config_dirs {
        if t.protected.iter().any(|p| target.dir.starts_with(p)) {
            items.push(Item {
                kind: Kind::ModSkills,
                agent: Some("claude"),
                path: display(&mod_core::copy_dir(&target.dir)),
                outcome: Outcome::Kept(KeepReason::InsideDataDir),
            });
        } else {
            eligible.push(target.clone());
        }
    }
    for r in mod_install::uninstall_targets(&eligible, &ctx, &expected, dry_run) {
        let outcome = match (r.action, &r.outcome) {
            (_, Err(e)) => Outcome::Failed(e.clone()),
            (mod_core::Action::Remove, Ok(mod_core::Outcome::Planned)) => Outcome::WouldRemove,
            (mod_core::Action::Remove, Ok(_)) => Outcome::Removed,
            _ if r.blocked.is_some()
                && !matches!(r.inspection.copy, mod_core::CopyState::Absent) =>
            {
                Outcome::Kept(KeepReason::OutsideSandbox)
            }
            _ if !matches!(r.inspection.copy, mod_core::CopyState::Absent) => {
                Outcome::Kept(KeepReason::NotOurs)
            }
            _ => Outcome::Absent,
        };
        items.push(Item {
            kind: Kind::ModSkills,
            agent: Some("claude"),
            path: display(&mod_core::copy_dir(&r.target.dir)),
            outcome,
        });
    }
    items
}

/// tako CLI の symlink（symlink でなければ利用者の実体なので残す）
fn undo_cli_link(t: &Targets, link: &Path, dry_run: bool) -> Outcome {
    match std::fs::symlink_metadata(link) {
        Err(_) => Outcome::Absent,
        Ok(meta) if !meta.file_type().is_symlink() => Outcome::Kept(KeepReason::NotOurs),
        Ok(_) => {
            // 番人は symlink の置き場（親）で見る。リンクそのものを渡すと指す先（tako の実体 = 一時 dir の
            // 外）まで辿って「外へ書く」と取り違える。外すのはリンクだけで、指す先には触れない
            if let Some(reason) = guard(t, link.parent().unwrap_or(link)) {
                return Outcome::Kept(reason);
            }
            if dry_run {
                return Outcome::WouldRemove;
            }
            match tako_core::tako_cli_path::remove_link_typed(link) {
                Ok(tako_core::tako_cli_path::LinkChange::Removed) => Outcome::Removed,
                Ok(_) => Outcome::Absent,
                Err(e) => Outcome::Failed(e.text_in(tako_core::i18n::lang())),
            }
        }
    }
}

/// PATH のブロックが通している置き場のうち、tako CLI の symlink 以外がまだ在るもの。
/// ドットで始まる名前（`.DS_Store` 等）は数えない
fn dirs_still_used(dirs: &[PathBuf], cli_link: Option<&Path>) -> Vec<String> {
    let mut used: Vec<String> = Vec::new();
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        let other = entries.flatten().any(|e| {
            let path = e.path();
            Some(path.as_path()) != cli_link && !e.file_name().to_string_lossy().starts_with('.')
        });
        let shown = display(dir);
        if other && !used.contains(&shown) {
            used.push(shown);
        }
    }
    used
}

fn undo_path_block(
    t: &Targets,
    shell: ShellKind,
    profile: &Path,
    still_used: &[String],
    dry_run: bool,
) -> Outcome {
    if !shell_profile::profile_has_block(profile) {
        return Outcome::Absent;
    }
    if !still_used.is_empty() {
        return Outcome::Kept(KeepReason::DirStillUsed {
            dirs: still_used.to_vec(),
        });
    }
    if let Some(reason) = guard(t, profile) {
        return Outcome::Kept(reason);
    }
    if dry_run {
        return Outcome::WouldRemove;
    }
    match shell_profile::remove_block_from_typed(shell, profile) {
        Ok(o) if o.change == shell_profile::PathChange::Removed => Outcome::Removed,
        Ok(_) => Outcome::Absent,
        Err(e) => Outcome::Failed(e.text_in(tako_core::i18n::lang())),
    }
}

/// Windows のユーザー環境変数 Path から tako を入れた先のエントリだけを外す。
/// ランチャーの置き場（`~\.local\bin` 等）は他の道具と共有し、誰が足したかの印も無いので触らない
fn undo_user_path(up: &UserPathTarget, dry_run: bool) -> Outcome {
    let current = match up.store.read() {
        Ok(v) => v,
        Err(error) => return Outcome::Kept(KeepReason::Unreadable { error }),
    };
    let Some(next) = user_path::remove_entry(&current.raw, &up.tako_dir) else {
        return Outcome::Absent;
    };
    if dry_run {
        return Outcome::WouldRemove;
    }
    match up.store.write(&UserPathValue {
        raw: next,
        kind: current.kind,
    }) {
        Ok(()) => Outcome::Removed,
        Err(e) => Outcome::Failed(e),
    }
}

fn undo_ps_profile(t: &Targets, path: &Path, dry_run: bool) -> Outcome {
    let candidate = [(String::new(), path.to_path_buf())];
    if tako_core::shell_integration::legacy_blocks_in(&candidate).is_empty() {
        return Outcome::Absent;
    }
    if let Some(reason) = guard(t, path) {
        return Outcome::Kept(reason);
    }
    if dry_run {
        return Outcome::WouldRemove;
    }
    match tako_core::shell_integration::strip_legacy_block_typed(path, None) {
        Ok(tako_core::shell_integration::ChangeKind::Absent) => Outcome::Absent,
        Ok(_) => Outcome::Removed,
        Err(e) => Outcome::Failed(e.text_in(tako_core::i18n::lang())),
    }
}

fn remove_cache(t: &Targets, dir: &Path, dry_run: bool) -> Outcome {
    if std::fs::symlink_metadata(dir).is_err() {
        return Outcome::Absent;
    }
    if let Some(reason) = guard(t, dir) {
        return Outcome::Kept(reason);
    }
    if dry_run {
        return Outcome::WouldRemove;
    }
    match std::fs::remove_dir_all(dir) {
        Ok(()) => Outcome::Removed,
        Err(e) => Outcome::Failed(e.to_string()),
    }
}

// --- 応答 ---

impl Report {
    fn count(&self, code: &str) -> usize {
        self.items
            .iter()
            .filter(|i| i.outcome.code() == code)
            .count()
    }

    /// 外せなかった項目の数（CLI の終了コード 1）
    pub fn failed(&self) -> usize {
        self.count("failed")
    }

    /// 応答の JSON（CLI `--json` / MCP `tako_setup` の `undo`）。理由の文は `lang`
    pub fn to_json(&self, lang: Lang) -> Value {
        let items: Vec<Value> = self
            .items
            .iter()
            .map(|item| {
                let mut row = json!({
                    "kind": item.kind.as_str(),
                    "path": item.path,
                    "outcome": item.outcome.code(),
                });
                if let Some(agent) = item.agent {
                    row["agent"] = json!(agent);
                }
                match &item.outcome {
                    Outcome::Kept(reason) => {
                        row["reason"] = json!({
                            "code": reason.code(),
                            "message": UndoText::Keep(reason.clone()).text_in(lang),
                        });
                    }
                    Outcome::Failed(error) => row["error"] = json!(error),
                    _ => {}
                }
                row
            })
            .collect();
        json!({
            "dry_run": self.dry_run,
            "summary": {
                "removed": self.count("removed"),
                "would_remove": self.count("would_remove"),
                "absent": self.count("absent"),
                "kept": self.count("kept"),
                "failed": self.failed(),
            },
            "items": items,
            "kept_data": self.kept_data.as_deref().map(display),
            "next": UndoText::Next.text_in(lang),
        })
    }

    /// 人向けの行（CLI。もともと無いものは件数だけ）
    pub fn render_lines(&self, lang: Lang) -> Vec<String> {
        let mut lines = vec![if self.dry_run {
            UndoText::HeaderDryRun.text_in(lang)
        } else {
            UndoText::Header.text_in(lang)
        }];
        for item in &self.items {
            let label = UndoText::Label(item.kind, item.agent).text_in(lang);
            let line = match &item.outcome {
                Outcome::Absent => continue,
                Outcome::Removed => UndoText::LineRemoved.text_in(lang),
                Outcome::WouldRemove => UndoText::LineWouldRemove.text_in(lang),
                Outcome::Kept(_) => UndoText::LineKept.text_in(lang),
                Outcome::Failed(_) => UndoText::LineFailed.text_in(lang),
            };
            lines.push(format!("  {line} {label}: {}", item.path));
            match &item.outcome {
                Outcome::Kept(reason) => lines.push(format!(
                    "      {}",
                    UndoText::Keep(reason.clone()).text_in(lang)
                )),
                Outcome::Failed(error) => lines.push(format!("      {error}")),
                _ => {}
            }
        }
        let absent = self.count("absent");
        if absent > 0 {
            lines.push(format!(
                "  {}",
                UndoText::AbsentCount { count: absent }.text_in(lang)
            ));
        }
        if let Some(data) = &self.kept_data {
            lines.push(
                UndoText::KeptData {
                    path: display(data),
                }
                .text_in(lang),
            );
        }
        lines.push(if self.dry_run {
            UndoText::NextDryRun.text_in(lang)
        } else {
            UndoText::Next.text_in(lang)
        });
        lines
    }
}

/// 利用者へ返す文（#2365。(バリアント, 言語) の網羅 match）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UndoText {
    Header,
    HeaderDryRun,
    LineRemoved,
    LineWouldRemove,
    LineKept,
    LineFailed,
    /// 項目の名前
    Label(Kind, Option<&'static str>),
    Keep(KeepReason),
    AbsentCount {
        count: usize,
    },
    /// 外せなかった項目の数（CLI の終了コード 1 の文）
    FailedCount {
        count: usize,
    },
    /// 書き換えようとするたびに他の書き手が書いていたので、書かずに諦めた（#3065。共通の書き手の `Contended`）
    Contended {
        attempts: u32,
    },
    KeptData {
        path: String,
    },
    /// tako 本体の消し方（OS ごと）
    Next,
    NextDryRun,
}

impl UndoText {
    pub fn text_in(&self, lang: Lang) -> String {
        use Lang::{En, Ja};
        let agent = |a: &Option<&'static str>| a.map(|a| format!("（{a}）")).unwrap_or_default();
        let agent_en = |a: &Option<&'static str>| a.map(|a| format!(" ({a})")).unwrap_or_default();
        match (self, lang) {
            (Self::Header, Ja) => "tako の連携を外しました（データは残しています）:".into(),
            (Self::Header, En) => "Removed tako's integrations (your data is kept):".into(),
            (Self::HeaderDryRun, Ja) => {
                "外すもの（--dry-run。まだ何も変えていません）:".into()
            }
            (Self::HeaderDryRun, En) => {
                "What would be removed (--dry-run; nothing has changed yet):".into()
            }
            (Self::LineRemoved, Ja) => "[外した]".into(),
            (Self::LineRemoved, En) => "[removed]".into(),
            (Self::LineWouldRemove, Ja) => "[外す]".into(),
            (Self::LineWouldRemove, En) => "[would remove]".into(),
            (Self::LineKept, Ja) => "[残した]".into(),
            (Self::LineKept, En) => "[kept]".into(),
            (Self::LineFailed, Ja) => "[失敗]".into(),
            (Self::LineFailed, En) => "[failed]".into(),
            (Self::Label(kind, a), Ja) => match kind {
                Kind::Mcp => format!("MCP 登録{}", agent(a)),
                Kind::Instructions => format!("指示ファイルの同期ブロック{}", agent(a)),
                Kind::ModSkills => "tako mod の skills".into(),
                Kind::CliLink => "tako CLI のリンク".into(),
                Kind::PathBlock => "PATH のブロック".into(),
                Kind::UserPath => "ユーザー環境変数 Path".into(),
                Kind::ShellIntegration => "以前の版のシェル統合".into(),
                Kind::Cache => "WebView2 のキャッシュ".into(),
            },
            (Self::Label(kind, a), En) => match kind {
                Kind::Mcp => format!("MCP registration{}", agent_en(a)),
                Kind::Instructions => format!("synced rules block{}", agent_en(a)),
                Kind::ModSkills => "tako mod skills".into(),
                Kind::CliLink => "tako CLI link".into(),
                Kind::PathBlock => "PATH block".into(),
                Kind::UserPath => "user Path variable".into(),
                Kind::ShellIntegration => "shell integration from an older version".into(),
                Kind::Cache => "WebView2 cache".into(),
            },
            (Self::Keep(reason), Ja) => match reason {
                KeepReason::NotTakoCommand { command } => format!(
                    "名前は tako ですが tako の実行ファイルを指していない（{command}）ので残しました"
                ),
                KeepReason::Unreadable { error } => {
                    format!("読めないので触っていません（{error}）")
                }
                KeepReason::Broken { line, column } => {
                    format!("壊れていて読めない（{line} 行 {column} 列）ので触っていません")
                }
                KeepReason::UnterminatedBlock => {
                    "同期ブロックの終わりの印が無く、どこまでが tako のものか分からないので触っていません"
                        .into()
                }
                KeepReason::UnsupportedShape => {
                    "tako の登録が見出しの表（[mcp_servers.tako]）の形でないので触っていません".into()
                }
                KeepReason::DirStillUsed { dirs } => format!(
                    "通している置き場（{}）に他のコマンドが残っているので残しました。要らなければ「# >>> tako PATH >>>」から「# <<< tako PATH <<<」までの行を消してください",
                    dirs.join(", ")
                ),
                KeepReason::NotOurs => {
                    "tako が置いたものではない（手が入っている・利用者のもの）ので残しました".into()
                }
                KeepReason::InsideDataDir => "データの置き場の中なので触っていません".into(),
                KeepReason::OutsideSandbox => {
                    "検証用の起動なので、一時ディレクトリの外には書きません".into()
                }
                KeepReason::VerificationRegistry => {
                    "検証用の起動なので、利用者全体のレジストリのユーザー環境変数 Path は読みも書きもしません（#2959）"
                        .into()
                }
            },
            (Self::Keep(reason), En) => match reason {
                KeepReason::NotTakoCommand { command } => format!(
                    "kept: it is named tako but does not point to the tako executable ({command})"
                ),
                KeepReason::Unreadable { error } => {
                    format!("left untouched: it cannot be read ({error})")
                }
                KeepReason::Broken { line, column } => {
                    format!("left untouched: it is broken (line {line}, column {column})")
                }
                KeepReason::UnterminatedBlock => {
                    "left untouched: the end marker of the synced block is missing, so tako cannot tell where its part ends"
                        .into()
                }
                KeepReason::UnsupportedShape => {
                    "left untouched: the tako entry is not a [mcp_servers.tako] table".into()
                }
                KeepReason::DirStillUsed { dirs } => format!(
                    "kept: other commands still live in {}. If you do not need it, delete the lines from \"# >>> tako PATH >>>\" to \"# <<< tako PATH <<<\"",
                    dirs.join(", ")
                ),
                KeepReason::NotOurs => {
                    "kept: tako did not put it there (it was edited or is yours)".into()
                }
                KeepReason::InsideDataDir => {
                    "left untouched: it is inside the data directory".into()
                }
                KeepReason::OutsideSandbox => {
                    "left untouched: a verification run does not write outside the temporary directory"
                        .into()
                }
                KeepReason::VerificationRegistry => {
                    "left untouched: a verification run neither reads nor writes the user Path variable, a registry value for the whole user account (#2959)"
                        .into()
                }
            },
            (Self::AbsentCount { count }, Ja) => {
                format!("もともと無かったもの: {count} か所（変更なし）")
            }
            (Self::AbsentCount { count }, En) => {
                format!("{count} place(s) had nothing to remove (unchanged)")
            }
            (Self::FailedCount { count }, Ja) => {
                format!("{count} か所を外せませんでした（上の [失敗] の行）。直してから tako setup undo をやり直してください")
            }
            (Self::FailedCount { count }, En) => format!(
                "could not remove {count} item(s) (the [failed] lines above). Fix them and run tako setup undo again"
            ),
            (Self::Contended { attempts }, Ja) => format!(
                "書き換えようとするたびに他のプログラム（claude など）が書き換えていたので、{attempts} 回で諦めました\
                 （その書き込みを消さないため、何も書いていません）。動いている claude などが落ち着いてから \
                 tako setup undo をやり直してください"
            ),
            (Self::Contended { attempts }, En) => format!(
                "another program (such as claude) kept rewriting the file each time tako tried to update it, so tako \
                 gave up after {attempts} attempts (nothing was written, so its changes are kept). \
                 Wait until the running claude settles, then run tako setup undo again"
            ),
            (Self::KeptData { path }, Ja) => {
                format!("データ（設定・レイアウト・ログ・会話のカタログ）は残しています: {path}")
            }
            (Self::KeptData { path }, En) => {
                format!("Your data (settings, layout, logs, session catalog) is kept: {path}")
            }
            (Self::Next, Ja) => next_ja().into(),
            (Self::Next, En) => next_en().into(),
            (Self::NextDryRun, Ja) => "外すなら: tako setup undo".into(),
            (Self::NextDryRun, En) => "To remove them: tako setup undo".into(),
        }
    }
}

/// tako 本体の消し方（日本語）
fn next_ja() -> &'static str {
    if cfg!(windows) {
        "tako 本体を消すなら: 設定 → アプリ → インストールされているアプリ → tako → アンインストール"
    } else if cfg!(target_os = "macos") {
        "tako 本体を消すなら: brew uninstall --cask tako（Homebrew で入れた場合）"
    } else {
        "tako 本体は入れたときの方法で消してください"
    }
}

/// tako 本体の消し方（英語）
fn next_en() -> &'static str {
    if cfg!(windows) {
        "To remove tako itself: Settings > Apps > Installed apps > tako > Uninstall"
    } else if cfg!(target_os = "macos") {
        "To remove tako itself: brew uninstall --cask tako (if you installed it with Homebrew)"
    } else {
        "Remove tako itself the same way you installed it"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents_sync::{BEGIN_MARKER, END_MARKER};
    use crate::config_io::agent_config_testing::{
        assert_no_tmp, assert_sandboxed, race_in_window, OtherWriter,
    };
    use tako_core::test_residue::ScratchDir;

    /// tako の実行ファイル（`agent_mcp::is_tako_command` が tako と見る名前）
    const TAKO_CMD: &str = "/Applications/tako.app/Contents/MacOS/tako";

    /// 書き手の種類（どのファイルを外すか）
    #[derive(Clone, Copy, Debug)]
    enum Case {
        /// claude の `.claude.json`（JSON の MCP 登録）
        ClaudeJson,
        /// codex の `config.toml`（TOML の MCP 登録）
        CodexToml,
        /// claude の `CLAUDE.md`（同期ブロック）
        Instructions,
    }

    impl Case {
        const ALL: [Case; 3] = [Case::ClaudeJson, Case::CodexToml, Case::Instructions];

        fn file_name(self) -> &'static str {
            match self {
                Case::ClaudeJson => ".claude.json",
                Case::CodexToml => "config.toml",
                Case::Instructions => "CLAUDE.md",
            }
        }

        /// tako の部分を含む元の中身（`pad` は利用者の部分を大きくする詰め物の数。1 行に並べる）
        fn before(self, pad: usize) -> String {
            let filler: String = (0..pad)
                .map(|i| format!("p{i:04}-{}", "x".repeat(40)))
                .collect::<Vec<_>>()
                .join(",");
            match self {
                Case::ClaudeJson => format!(
                    "{{\n  \"numStartups\": 3,\n  \"filler\": \"{filler}\",\n  \"mcpServers\": {{\n    \"mine\": {{\n      \"command\": \"npx\",\n      \"args\": [\"my-server\"]\n    }},\n    \"tako\": {{\n      \"type\": \"stdio\",\n      \"command\": \"{TAKO_CMD}\",\n      \"args\": [\"mcp\", \"serve\"]\n    }}\n  }}\n}}\n"
                ),
                Case::CodexToml => format!(
                    "model = \"gpt-5\"\nfiller = \"{filler}\"\n\n[mcp_servers.mine]\ncommand = \"npx\"\n\n[mcp_servers.tako]\ncommand = \"{TAKO_CMD}\"\nargs = [\"mcp\", \"serve\"]\n"
                ),
                Case::Instructions => format!(
                    "{BEGIN_MARKER}\n共通ルール\n{END_MARKER}\n\n# 自分のルール\n\n- 日本語で答える\n- {filler}\n"
                ),
            }
        }

        /// tako の部分が外れているか
        fn tako_removed(self, now: &str) -> bool {
            match self {
                Case::ClaudeJson => {
                    let v: serde_json::Value = serde_json::from_str(now).unwrap();
                    v["mcpServers"].get("tako").is_none() && v["mcpServers"]["mine"].is_object()
                }
                Case::CodexToml => {
                    !now.contains("[mcp_servers.tako]") && now.contains("[mcp_servers.mine]")
                }
                Case::Instructions => !now.contains(BEGIN_MARKER) && now.contains("# 自分のルール"),
            }
        }

        /// 別の書き手（claude / codex 本体・利用者）が窓で足すもの
        fn other_add(self, text: Option<&str>) -> Option<String> {
            let text = text?;
            match self {
                Case::ClaudeJson => {
                    let mut v: serde_json::Value = serde_json::from_str(text).ok()?;
                    if v.get("claudeWrote").is_some() {
                        return None;
                    }
                    v["claudeWrote"] = json!(true);
                    Some(serde_json::to_string_pretty(&v).unwrap())
                }
                Case::CodexToml => {
                    (!text.contains(ISSUE3065_TRUST)).then(|| format!("{text}\n{ISSUE3065_TRUST}"))
                }
                Case::Instructions => (!text.contains(ISSUE3065_USER_LINE))
                    .then(|| format!("{text}{ISSUE3065_USER_LINE}")),
            }
        }

        /// 別の書き手が足したものが残っているか
        fn other_kept(self, now: &str) -> bool {
            match self {
                Case::ClaudeJson => serde_json::from_str::<serde_json::Value>(now)
                    .is_ok_and(|v| v["claudeWrote"] == json!(true)),
                Case::CodexToml => now.contains(ISSUE3065_TRUST),
                Case::Instructions => now.contains(ISSUE3065_USER_LINE),
            }
        }

        /// このファイルだけを見る砂場の置き場（検証プロセス = 一時 dir の外へ書かない）
        fn targets(self, path: &Path) -> Targets {
            assert_sandboxed(path);
            let mut t = Targets {
                verification: true,
                ..Targets::default()
            };
            match self {
                Case::ClaudeJson => t.claude_json = vec![path.to_path_buf()],
                Case::CodexToml => t.codex_config = Some(path.to_path_buf()),
                Case::Instructions => t.instructions = vec![("claude", path.to_path_buf())],
            }
            t
        }
    }

    /// codex 本体・事前信頼が足す行
    const ISSUE3065_TRUST: &str = "[projects.\"/w/issue3065\"]\ntrust_level = \"trusted\"\n";
    /// 利用者・claude 本体が指示ファイルへ足す行
    const ISSUE3065_USER_LINE: &str = "- 後から足した行\n";

    /// 外した 1 項目の結末（MCP 登録・指示ファイル）
    fn only_outcome(report: &Report) -> Outcome {
        let items: Vec<&Item> = report
            .items
            .iter()
            .filter(|i| matches!(i.kind, Kind::Mcp | Kind::Instructions))
            .collect();
        assert_eq!(items.len(), 1, "{:#?}", report.items);
        items[0].outcome.clone()
    }

    /// `case` のファイルを外す途中の窓（読んだ後・書く前）で `other` が `other_edit` を当てたときの結末と最後の中身
    fn race(
        case: Case,
        legacy: bool,
        other: OtherWriter,
        other_edit: impl Fn(Option<&str>) -> Option<String> + Sync,
    ) -> (Outcome, String) {
        let dir = ScratchDir::new("issue3065-race");
        let path = dir.join(case.file_name());
        std::fs::write(&path, case.before(1)).unwrap();
        let t = case.targets(&path);
        let report = race_in_window(&path, other, legacy, other_edit, |hook| {
            let uw = UndoWrite {
                w: AgentConfigWrite {
                    hook: Some(hook),
                    ..Default::default()
                },
                legacy,
            };
            run_with(&t, false, &uw)
        });
        assert_no_tmp(&dir);
        (
            only_outcome(&report),
            std::fs::read_to_string(&path).unwrap(),
        )
    }

    /// 受け入れ条件 1: 外す書き込みの窓（読んだ後・書く前）で別の書き手（同じプロセスの共通の書き手 = 錠・
    /// 別のプロセス = 読み直し）が足した鍵・行を消さない。`.claude.json`（JSON）・codex の `config.toml`（TOML）・
    /// 指示ファイル（同期ブロック）の 3 つで見る。
    /// 腕は env（`TAKO_3065_LEGACY=1` で修正前の直書き = ここが落ちる）
    #[test]
    fn issue3065_外す間に足された鍵を消さない() {
        let legacy = undo_write_legacy();
        for case in Case::ALL {
            for other in [OtherWriter::Thread, OtherWriter::Process] {
                let (outcome, now) = race(case, legacy, other, |text| case.other_add(text));
                assert_eq!(outcome, Outcome::Removed, "{case:?} {other:?}:\n{now}");
                assert!(
                    case.tako_removed(&now),
                    "{case:?} {other:?}: tako が残った:\n{now}"
                );
                assert!(
                    case.other_kept(&now),
                    "{case:?} {other:?}: 読んだ後に足されたものが消えた（lost update）:\n{now}"
                );
            }
        }
    }

    /// 番犬自身の検査: 修正前の直書き（`TAKO_3065_LEGACY` の旧アーム）は同じ注入で足された鍵・行を消す
    /// （= 上の検査の窓が本物）
    #[test]
    fn issue3065_修正前の直書きは足された鍵を消す() {
        for case in Case::ALL {
            for other in [OtherWriter::Thread, OtherWriter::Process] {
                let (outcome, now) = race(case, true, other, |text| case.other_add(text));
                assert_eq!(outcome, Outcome::Removed, "{case:?} {other:?}");
                assert!(
                    case.tako_removed(&now) && !case.other_kept(&now),
                    "{case:?} {other:?}: 修正前の腕なのに足されたものが残った（注入の窓が効いていない）:\n{now}"
                );
            }
        }
    }

    /// 窓で別の書き手が tako の登録を先に外していたら、書かずに「もともと無い」（読み直した中身へ当て直す）。
    /// 別の書き手の書いた中身がバイト単位でそのまま残る
    #[test]
    fn issue3065_読み直したら外れていたら書かない() {
        for case in Case::ALL {
            let removed_by_other = |text: Option<&str>| -> Option<String> {
                let text = text?;
                match case {
                    Case::Instructions => crate::agents_sync::remove_synced_block(text)
                        .ok()
                        .flatten()
                        .map(|rest| format!("{rest}{ISSUE3065_USER_LINE}")),
                    Case::ClaudeJson | Case::CodexToml => match unregister_plan(
                        if matches!(case, Case::CodexToml) {
                            FileForm::Toml
                        } else {
                            FileForm::Json
                        },
                        text,
                    ) {
                        Unregister::Removed(body) => case.other_add(Some(&body)),
                        _ => None,
                    },
                }
            };
            let dir = ScratchDir::new("issue3065-already-removed");
            let path = dir.join(case.file_name());
            std::fs::write(&path, case.before(1)).unwrap();
            let expected = removed_by_other(Some(&case.before(1))).unwrap();
            let (outcome, now) = {
                let t = case.targets(&path);
                let report = race_in_window(
                    &path,
                    OtherWriter::Process,
                    false,
                    removed_by_other,
                    |hook| {
                        let uw = UndoWrite {
                            w: AgentConfigWrite {
                                hook: Some(hook),
                                ..Default::default()
                            },
                            legacy: false,
                        };
                        run_with(&t, false, &uw)
                    },
                );
                (
                    only_outcome(&report),
                    std::fs::read_to_string(&path).unwrap(),
                )
            };
            assert_eq!(outcome, Outcome::Absent, "{case:?}");
            assert_eq!(now, expected, "{case:?}: 別の書き手の中身を書き換えた");
            assert_no_tmp(&dir);
        }
    }

    /// 書き換えようとするたびに別の書き手が書いていたら、書かずに諦めて「失敗」（相手の書き込みを消さない。
    /// CLI は終了コード 1 で、やり直しを案内する）
    #[test]
    fn issue3065_書き換えられ続けたら書かずに失敗を返す() {
        for case in Case::ALL {
            let dir = ScratchDir::new("issue3065-contended");
            let path = dir.join(case.file_name());
            std::fs::write(&path, case.before(1)).unwrap();
            let t = case.targets(&path);
            let n = std::sync::atomic::AtomicU32::new(0);
            let last = std::sync::Mutex::new(String::new());
            let other = || {
                // 毎回、tako の部分を残したまま別の何かを書く（claude 本体の書き込み）
                let i = n.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let body = match case {
                    Case::ClaudeJson => case.before(1).replace(
                        "\"numStartups\": 3",
                        &format!("\"numStartups\": {}", 100 + i),
                    ),
                    Case::CodexToml => format!("{}# {i}\n", case.before(1)),
                    Case::Instructions => format!("{}- {i}\n", case.before(1)),
                };
                std::fs::write(&path, &body).unwrap();
                *last.lock().unwrap() = body;
            };
            let uw = UndoWrite {
                w: AgentConfigWrite {
                    hook: Some(&other),
                    ..Default::default()
                },
                legacy: false,
            };
            let outcome = only_outcome(&run_with(&t, false, &uw));
            let Outcome::Failed(text) = &outcome else {
                panic!("{case:?}: 失敗を返していない: {outcome:?}");
            };
            let expected = UndoText::Contended {
                attempts: crate::config_io::AGENT_CONFIG_ATTEMPTS,
            }
            .text_in(tako_core::i18n::lang());
            assert_eq!(text, &expected, "{case:?}");
            assert_eq!(
                std::fs::read_to_string(&path).unwrap(),
                *last.lock().unwrap(),
                "{case:?}: 諦めたのに書いた"
            );
            assert_no_tmp(&dir);
        }
    }

    /// エッジケース: 無いファイルは作らない・tako の部分が無いファイルと dry-run は書かない（mtime も変えない）
    #[test]
    fn issue3065_書かなくてよいときはファイルに触らない() {
        let past =
            std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
        for case in Case::ALL {
            let dir = ScratchDir::new("issue3065-untouched");
            let uw = UndoWrite::default();
            // 無いファイル
            let missing = dir.join(case.file_name());
            let report = run_with(&case.targets(&missing), false, &uw);
            assert_eq!(only_outcome(&report), Outcome::Absent, "{case:?}");
            assert!(!missing.exists(), "{case:?}: 無いファイルを作った");

            // tako の部分が無いファイル / dry-run
            let without = match case {
                Case::ClaudeJson => "{\n  \"mcpServers\": {\n    \"mine\": {\n      \"command\": \"npx\"\n    }\n  }\n}\n".to_string(),
                Case::CodexToml => "[mcp_servers.mine]\ncommand = \"npx\"\n".to_string(),
                Case::Instructions => "# 自分のルール\n".to_string(),
            };
            for (body, dry_run, want) in [
                (without, false, Outcome::Absent),
                (case.before(1), true, Outcome::WouldRemove),
            ] {
                std::fs::write(&missing, &body).unwrap();
                std::fs::File::options()
                    .write(true)
                    .open(&missing)
                    .unwrap()
                    .set_modified(past)
                    .unwrap();
                let report = run_with(&case.targets(&missing), dry_run, &uw);
                assert_eq!(only_outcome(&report), want, "{case:?} dry_run={dry_run}");
                assert_eq!(std::fs::read_to_string(&missing).unwrap(), body);
                assert_eq!(
                    std::fs::metadata(&missing).unwrap().modified().unwrap(),
                    past,
                    "{case:?} dry_run={dry_run}: 書かなくてよいのに置き換えた"
                );
            }
            assert_no_tmp(&dir);
        }
    }

    /// 受け入れ条件 3（unix）: dotfiles で張った symlink の設定ファイル・指示ファイルは、symlink のまま
    /// 辿った先が書き換わる（修正前の `fs::write` も symlink を辿っていた = 共通の書き手へ寄せても退行させない）。
    /// 元の permissions（0600）も引き継ぐ
    #[cfg(unix)]
    #[test]
    fn issue3065_symlinkは辿った先を書きsymlinkとmodeを残す() {
        use std::os::unix::fs::PermissionsExt;
        for case in Case::ALL {
            let dir = ScratchDir::new("issue3065-symlink");
            let dotfiles = dir.join("dotfiles");
            let home = dir.join("home");
            std::fs::create_dir_all(&dotfiles).unwrap();
            std::fs::create_dir_all(&home).unwrap();
            let real = dotfiles.join(case.file_name());
            std::fs::write(&real, case.before(1)).unwrap();
            std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o600)).unwrap();
            let link = home.join(case.file_name());
            std::os::unix::fs::symlink(format!("../dotfiles/{}", case.file_name()), &link).unwrap();
            let report = run_with(&case.targets(&link), false, &UndoWrite::default());
            assert_eq!(only_outcome(&report), Outcome::Removed, "{case:?}");
            assert!(
                std::fs::symlink_metadata(&link)
                    .unwrap()
                    .file_type()
                    .is_symlink(),
                "{case:?}: dotfiles の symlink が実体のファイルで置き換わった"
            );
            let now = std::fs::read_to_string(&real).unwrap();
            assert!(case.tako_removed(&now), "{case:?}:\n{now}");
            assert_eq!(
                std::fs::metadata(&real).unwrap().permissions().mode() & 0o777,
                0o600,
                "{case:?}: 元の permissions を引き継いでいない"
            );
            assert_no_tmp(&dotfiles);
            assert_no_tmp(&home);
        }
    }

    /// 受け入れ条件 2（unix）: 書き込みの途中で失敗しても（ディスクの空き不足と同じ形 = 本物の `EFBIG`）、
    /// 修正後は元のファイルがバイト一致で残る。修正前（直書き）は切り詰めた途中までのファイルが残る。
    ///
    /// 失敗は `RLIMIT_FSIZE`（このプロセスが書けるファイルの大きさの上限）で起こす = 製品コードに注入の口を
    /// 足さない。上限と `SIGXFSZ` の無視はプロセス全体に効くので、その 1 本だけが走る子の中で行う。
    /// 腕は env（`TAKO_3065_LEGACY=1` で修正前の直書き = 修正後の検査が落ちる）
    #[cfg(unix)]
    #[test]
    fn issue3065_書く途中の失敗で元のファイルを切り詰めない() {
        if tako_core::run_alone!(issue3065_書く途中の失敗で元のファイルを切り詰めない)
        {
            return;
        }
        /// 書けるファイルの大きさの上限（外した後の中身もこれより大きい = 書く途中で必ず失敗する）
        const LIMIT: u64 = 256;
        // 上限を掛ける前に、両方の腕のぶんの元のファイルを置く
        let prepare = |tag: &str| {
            let dir = ScratchDir::new(tag);
            let files: Vec<(Case, PathBuf, Vec<u8>)> = Case::ALL
                .iter()
                .map(|&case| {
                    let path = dir.join(case.file_name());
                    assert_sandboxed(&path);
                    let body = case.before(20);
                    assert!(body.len() as u64 > LIMIT * 4, "{case:?}: 元が小さすぎる");
                    std::fs::write(&path, &body).unwrap();
                    (case, path, body.into_bytes())
                })
                .collect();
            (dir, files)
        };
        let (legacy_dir, legacy_files) = prepare("issue3065-fail-legacy");
        let (fixed_dir, fixed_files) = prepare("issue3065-fail-fixed");

        // SAFETY: その 1 本だけが走る子プロセスの中で、シグナルの扱いと資源の上限を変える
        unsafe {
            libc::signal(libc::SIGXFSZ, libc::SIG_IGN);
            let mut lim = libc::rlimit {
                rlim_cur: 0,
                rlim_max: 0,
            };
            assert_eq!(libc::getrlimit(libc::RLIMIT_FSIZE, &mut lim), 0);
            lim.rlim_cur = LIMIT as libc::rlim_t;
            assert_eq!(libc::setrlimit(libc::RLIMIT_FSIZE, &lim), 0);
        }
        // 上限が効いていること（効かないなら偽の緑にしない）
        let probe = std::fs::write(fixed_dir.join("probe"), vec![b'x'; (LIMIT * 2) as usize]);
        assert_eq!(
            probe.as_ref().map_err(|e| e.raw_os_error()),
            Err(Some(libc::EFBIG)),
            "RLIMIT_FSIZE が効いていない: {probe:?}"
        );
        let _ = std::fs::remove_file(fixed_dir.join("probe"));

        let run_arm = |files: &[(Case, PathBuf, Vec<u8>)], legacy: bool| {
            for (case, path, _) in files {
                let uw = UndoWrite {
                    legacy,
                    ..Default::default()
                };
                let outcome = only_outcome(&run_with(&case.targets(path), false, &uw));
                assert!(
                    matches!(outcome, Outcome::Failed(_)),
                    "{case:?} legacy={legacy}: 失敗を返していない: {outcome:?}"
                );
            }
        };

        // 番犬自身の検査: 修正前の直書きは元のファイルを切り詰め、途中までの中身を残す（= 注入が本物）
        run_arm(&legacy_files, true);
        for (case, path, before) in &legacy_files {
            let now = std::fs::read(path).unwrap();
            assert!(
                now.len() as u64 <= LIMIT && now.len() < before.len(),
                "{case:?}: 修正前の腕なのに切り詰められていない（{} バイト / 元 {} バイト）",
                now.len(),
                before.len()
            );
        }

        // 修正後: 元のファイルが 1 バイトも変わらない・一時ファイルを残さない
        run_arm(&fixed_files, undo_write_legacy());
        for (case, path, before) in &fixed_files {
            assert_eq!(
                &std::fs::read(path).unwrap(),
                before,
                "{case:?}: 書く途中の失敗で元のファイルが変わった"
            );
        }
        assert_no_tmp(&fixed_dir);
        drop(legacy_dir);
    }
}
