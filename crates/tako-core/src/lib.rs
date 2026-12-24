//! tako-core — ドメインモデル層（GPUI 非依存）
//!
//! Workspace / Tab / PaneTree / Pane / TerminalSession / Theme / Screen を提供する。
//! GPUI への依存はここに置かない（GPUI 破壊的変更リスクの防波堤。`.agent/architecture.md`）。

// 出力マクロ（`eprintln!` 等）を std の版から差し替える。**他の `mod` より先に置く**
// （マクロは宣言より後ろにしか効かない。理由は `stdio.rs` の先頭 = #1758 / #1805）
#[macro_use]
pub mod stdio;

pub mod acceptance_gate;
pub mod agent_resume;
pub mod agent_support;
pub mod agy_quota;
pub mod app_bundle;
pub mod backend;
pub mod backend_reattach;
pub mod background_groups;
pub mod bin_resolve;
pub mod byte_lru;
pub mod claude_config;
pub mod claude_mod;
pub mod claude_mod_install;
pub mod claude_mod_ui;
pub mod claude_resume;
pub mod command_card;
pub mod context_budget;
pub mod ctx_usage;
pub mod dialog;
pub mod editor_scroll;
pub mod emoji;
pub mod encoding_pin;
/// 外の購読者へ流す変化の出来事（#2731）
pub mod events;
pub mod fake_exec;
pub mod file_clipboard;
pub mod file_copy;
pub mod file_move;
pub mod file_type;
pub mod file_uri;
pub mod fnv;
pub mod git;
pub mod git_tree;
pub mod handoff;
pub mod handoff_guard;
pub mod header_layout;
pub mod host_env;
#[cfg(unix)]
pub mod hung_git;
pub mod i18n;
pub mod ipc_socket;
pub mod jobserver;
pub mod jump_history;
pub mod limit_resume;
pub mod limit_resume_all;
pub mod links;
pub mod load_issue;
pub mod lsp;
pub mod master_tab;
/// 会話の記録で呼ばれた MCP サーバーを数える（#2412）
pub mod mcp_calls;
pub mod md_links;
pub mod migration;
pub mod model_check;
pub mod monotonic;
pub mod mouse_forward;
pub mod net_resume;
pub mod open_plan;
pub mod osc_sink;
pub mod osc_tap;
pub mod pane;
pub mod pane_log;
pub mod pane_log_writer;
pub mod pane_tree;
pub mod paste_guard;
pub mod path_menu;
pub mod paths;
pub mod pdf_links;
pub mod platform;
pub mod ports;
pub mod preview_cache;
pub mod preview_limit;
pub mod preview_outline;
pub mod preview_reload;
pub mod preview_view;
pub mod probe;
pub mod project_root;
pub mod prompt_append;
pub mod prompt_delivery;
pub mod pty_loop;
pub mod queue;
pub mod recent;
pub mod redraw_limit;
pub mod remote_fs;
pub mod remote_open;
pub mod remote_shortcuts;
pub mod resources;
pub mod run_pane;
pub mod runner;
pub mod runner_config;
pub mod runner_project;
pub mod runtime_env;
pub mod scoped_dirs;
pub mod screen;
pub mod scroll;
pub mod scroll_mirror;
pub mod scrollback;
pub mod session_restart;
pub mod setting_range;
pub mod shell;
pub mod shell_activity;
pub mod shell_integration;
pub mod shell_profile;
pub mod shell_send;
pub mod sidebar;
pub mod sketch_board;
pub mod source_scan;
pub mod spawn_layout;
pub mod ssh_config;
pub mod ssh_detect;
pub mod ssh_progress;
pub mod ssh_reconnect;
pub mod synthetic_input;
pub mod tab;
pub mod tako_cli_path;
pub mod task_checkpoint;
pub mod terminal;
pub mod terminal_query;
pub mod test_child;
pub mod test_residue;
pub mod text;
pub mod text_block;
pub mod text_diff;
pub mod text_edit;
pub mod theme;
pub mod tmux;
pub mod tmux_backend;
pub mod tmux_cleanup;
pub mod tmux_test_gate;
pub mod tree_select;
pub mod ui_mode;
pub mod unused_id;
pub mod uploads;
pub mod url_guard;
pub mod usage;
pub mod user_task;
pub mod wait_budget;
pub mod workspace;
pub mod workspace_replace;
pub mod workspace_search;

pub use byte_lru::ByteLru;
pub use command_card::{
    CardRun, CardRunState, CommandCard, CommandCardError, CommandCardId, CommandCards,
};
pub use git::{
    CheckoutPreview, CommitBlock, CommitDetail, CommitFileChange, ConflictState, DiffFile,
    DiffHunk, DiffLine, DiffLineKind, DiffTarget, GitBranch, GitCommit, GitStatus, GitStatusEntry,
    GraphLayout, GraphLine, GraphRow, MergeKind, MergeOutcome, MergePreview, RepoOperation,
    COMMIT_MESSAGE_MAX, CONFLICT_BADGE, GRAPH_PALETTE,
};
pub use handoff::{NudgeDecision, NudgeInput, NudgeSkip};
pub use header_layout::{truncate_path_middle, HeaderVisibility, PreviewHeaderVisibility};
pub use links::{detect_links, detect_links_with_cwd, link_at, DetectedLink, LinkKind};
pub use md_links::MdLink;
pub use osc_tap::{OscEvent, PromptMark};
pub use pane::{Pane, PaneId, PaneOrigin, TitleSource};
pub use pane_tree::{
    ratio_for_position, PaneBorder, PaneNode, PaneTree, PaneTreeError, Rect, SplitAxis,
    SplitDirection,
};
pub use pdf_links::{PdfLink, PdfLinkTarget, PdfLinks};
pub use ports::ListenPort;
pub use preview_cache::{
    preview_cache_bytes, PreviewCacheStats, PreviewPaneMemory, PREVIEW_CACHE_DEFAULT_MB,
    PREVIEW_CACHE_MAX_MB, PREVIEW_CACHE_MIN_MB,
};
pub use preview_outline::{
    OutlineRefusal, PreviewOutline, PreviewOutlineItem, PreviewOutlineTarget,
};
pub use preview_reload::{PreviewReloadState, PreviewWatchFailure, PreviewWatchStatus};
pub use preview_view::{
    PreviewViewState, PreviewViewUpdate, PreviewZoomCommand, ViewRefusal, PREVIEW_ZOOM_MAX,
    PREVIEW_ZOOM_MIN, PREVIEW_ZOOM_STEP,
};
pub use runner::{
    builtin_defaults, builtin_defaults_for, expand_variables, merged_defaults, merged_defaults_for,
    parse_declarations, read_file_head_for_ui, resolve_file, resolve_file_in, ConfigLayer,
    Declarations, ProfileDecl, Resolution, RunPlan, RunSource, RunVars, RunnerError, RuntimeWords,
};
pub use screen::{InputStatus, InputStyle, Screen, ScreenLine, StyleRun};
pub use shell::{quote_for_shell, quote_paths_for_shell};
pub use spawn_layout::{
    LayoutParamError, SpawnLayoutConfig, SpawnLayoutPolicy, WorkerFontFit, WorkerLayoutAlgorithm,
};
pub use tab::{Tab, TabId};
pub use task_checkpoint::{TaskCheckpoint, TaskPhase};
pub use terminal::{
    login_shell_command, AgentMetrics, CommandState, LimitService, MetricsSource, PaneAccess,
    SelectionKind, SessionError, SessionEvent, SessionNotice, SpawnCommand, SpawnOptions,
    TermEvent, TerminalSession,
};
pub use text_edit::{
    CursorMovement, DeleteMotion, DiskDiff, DiskRead, DiskState, IndentUnit, LineEnding, SearchHit,
    SearchOptions, TextBuffer, TextEditError,
};
pub use theme::{Rgb, Theme};
pub use tmux::{TmuxSession, TmuxView, TmuxWindow};
pub use ui_mode::{pane_display, PaneDisplay, PaneDisplayInput, StarterAction, UiMode};
pub use user_task::{TaskKind, TaskStatus, UserTask};
pub use workspace::{
    shelve_tab_legacy, shelved_tab_fate, unshelve_tab_placement, BackgroundPane, BackgroundTab,
    ShelvedTabFate, WindowId, Workspace, WorkspaceError, WorkspaceWindow,
};

/// 外部バイナリの解決（環境変数 → PATH 直 → 既知パス → ログインシェル）。
/// `tmux_bin()` / `git_bin()` の共通基盤で、待ちの上限は [`bin_resolve`] が持つ（#2151）
pub(crate) use bin_resolve::resolve_bin;

// 番犬（#1829）: serde_json の `preserve_order`（`Map` のキーを挿入順に保つ）がどのビルド形でも
// 効いていること。ルートの Cargo.toml の `[workspace.dependencies]` で全メンバーへ有効にしている。
// `Map::shift_insert` は `preserve_order` のときだけ在るので、外すと gpui を含まないビルド
// （`cargo build -p tako-cli`・CI の「gpui 抜きの feature 宇宙」の clippy）がここで落ちる。
// 外れたまま通ると、CLI の JSON のキーの並びがビルドの形で辞書順 / 挿入順に揺れる
const _: () = {
    let _ = serde_json::Map::<String, serde_json::Value>::shift_insert;
};
