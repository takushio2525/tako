//! tako-control — 制御プレーン層（GPUI 非依存）
//!
//! - protocol: Layer 1 IPC / Layer 2 MCP 共通の操作プロトコル定義（FR-2.2 / FR-2.5）
//! - dispatch: リクエスト → tako-core ドメイン API の一元ディスパッチャ（設計原則 5）
//! - ipc: Layer 1 IPC サーバー（Unix domain socket + トークン認証）
//! - mcp: Layer 2 内蔵 MCP サーバー（エンジン + Streamable HTTP。ipc と dispatch を共有）
//! - discovery: 接続情報（ソケット・トークン）の永続化と発見（FR-2.2.9）
//! - settings: ユーザー設定の永続化（自動リネーム ON/OFF 等。FR-2.12.4）
//! - layout: タブ / ペイン構成の永続化と復元（Phase 5.5 / FR-5）
//! - diag: 永続化まわりの診断ログ（Issue #30。`<data_dir>/persist.log`）
//! - detect: パッシブ検知（Layer 3。listen ポート検知は Phase 4 後半で実装）
//! - remote / agents / transcript: スマホリモートアクセス（Issue #23。HTTP+WS API と
//!   claude agents プロキシ・会話ログ正規化）
//! - tailscale: Tailscale Serve transport（Issue #282。CLI 検出・setup 判定・serve 管理）
//! - claude_tui: Claude Code TUI の画面状態検出とプロンプト送達確認（Issue #32）
//! - claude_session: claude のセッション台帳（`<config dir>/sessions/<pid>.json`）の
//!   直読み。`claude agents --json` の Node 起動を起こさずに済ませる前段ガードの材料（Issue #1011）
//! - peer_messaging / delivery: claude の Cross-Session Messaging による指示送達と
//!   経路選択（peer 優先 + 従来のキー操作経路へフォールバック。Issue #790）
//! - config_io: 設定ファイルの安全な読み書き共通部品（アトミック書き込み・
//!   プロセス間ロック・世代バックアップ。Issue #169）
//! - config_share: AI 系設定の git ベース共有（分類カタログ・可搬化・秘匿検査。Issue #513）

// mcp.rs のツール定義は 1 ツール = 1 個の大きな `json!` リテラルで書かれており、
// プロパティが増えると `json_internal!` の再帰展開が既定の 128 段に届く（#749 で到達した）。
// スキーマを 1 リテラルのまま読める形に保つため、上限だけ上げる（実行時コストは無い）
#![recursion_limit = "512"]

// 出力マクロ（`eprintln!` 等）を std の版から差し替える。**他の `mod` より先に置く**
// （マクロは宣言より後ろにしか効かない。理由は `tako_core::stdio` の先頭 = #1758 / #1805）
#[macro_use]
mod stdio;

pub mod acceptance_gates;
pub mod agent_mcp;
pub mod agent_models;
pub mod agent_probe;
pub mod agent_resume;
pub mod agent_support;
pub mod agents;
pub mod agents_sync;
pub mod agy_session;
pub mod claude_ctx;
pub mod claude_mod;
pub mod claude_mod_install;
pub mod claude_mod_ui;
pub mod claude_remote;
pub mod claude_remote_link;
pub mod claude_session;
pub mod claude_tui;
/// 明示 close の器の kill の結末・再試行・「閉じたのに残っている器」の印（#3109）
pub mod close_kill;
pub mod close_record;
pub mod codex_session;
pub mod config_io;
pub mod config_share;
pub mod context_budget;
pub mod data_files;
pub mod delivery;
pub mod delivery_receipt;
pub mod diag;
pub mod diagnostics;
pub mod discovery;
pub mod dispatch;
/// 大きな取得物のダウンロードの上限（接続 + 無通信。#3023 / #3033）
pub mod download_limits;
/// 変化の出来事の購読（#2731。長ポーリング）
pub mod events;
pub mod fda;
pub mod handoff_guard;
pub mod health_text;
pub mod host;
/// GUI 側の口（ControlHost の実装）が自分で組む断りの日英の対（#2365）
pub mod host_refusal;
/// `Transfer-Encoding` 付きの要求を入口で断る（remote daemon と GUI 内蔵の MCP HTTP。#3110）
pub mod http_transfer_encoding;
pub mod ipc;
pub mod jobserver;
pub mod launch_cmd;
pub mod launch_gate;
pub mod layout;
pub mod layout_reconcile;
pub mod layout_writer;
pub mod limit_stop;
pub mod lsp;
pub mod mcp;
pub mod migrations;
pub mod net_stop;
pub mod orchestrator;
pub mod os_refusal;
pub mod paste_guard;
pub mod peer_messaging;
pub mod platform;
pub mod protocol;
pub mod queue;
pub mod queue_history;
pub mod queue_wrapper;
pub mod reach;
pub mod remote;
/// tiny_http の待ち受けの見張りと張り直し（accept の誤りで降りない。remote daemon = #3060・GUI 内蔵の MCP の HTTP = #3067）
pub mod remote_accept;
pub mod remote_auth;
pub mod remote_autostart;
/// remote daemon が器に求める能力の門（画面の読み取り = `detached_capture`。#2771）
pub mod remote_backend_gate;
pub mod remote_cards;
pub mod remote_files;
pub mod remote_generation;
/// remote daemon の受信の期限（要求の頭が届かない接続の見張り・添付の本文の読み。#3068）
pub mod remote_http_recv;
/// remote daemon の `/ws` 以外の HTTP 応答の送信の期限と応答の送り口（#3056）
pub mod remote_http_send;
/// 隔離中（`TAKO_ISOLATED`）は本物の tailscale の serve を張らない門（#2619）
pub mod remote_isolated_serve;
pub mod remote_launch;
pub mod remote_preview;
pub mod remote_refusal;
/// スマホから PC の負荷と順番待ちを見る・変える経路の宣言表と受け口（#1999）
pub mod remote_resources;
pub mod remote_role;
/// 起動時の自己疎通が接続元検証で断られたことの見分けと理由・次の一手（#2786）
pub mod remote_self_check;
pub mod remote_serve;
pub mod remote_setup;
pub mod remote_ssh;
pub mod remote_starting;
pub mod remote_tasks;
/// remote daemon のターミナル配信（`/ws`）の上限つき購読キューと期限つきの送り出し（#3047）
pub mod remote_ws_feed;
/// 応答の値に載せる注記と CLI の手元の行の文（#2365。断りではない文の日英）
pub mod reply_note;
pub mod resources;
/// 復元の直後の全滅ガード（#641。全ペイン PTY 死亡で終了せず救済・連続したら復元を見送る）
pub mod restore_guard;
pub mod restore_report;
pub mod restore_vessels;
pub mod resume_launch;
pub mod run_configs;
pub mod runtime_probe;
pub mod session_refusal;
pub mod sessions;
pub mod settings;
pub mod setup;
pub mod setup_bootstrap;
pub mod setup_deps;
pub mod setup_refusal;
pub mod setup_remaining;
pub mod setup_undo;
pub mod shell_integration;
pub mod shelved_restore;
pub mod sketch_board;
pub mod sleep_guard;
pub mod spawn_advice;
pub mod ssh_detect;
pub mod stale_binary;
/// 塞がりの最中の主スレッドのスタックを perf.log の 1 行にする（診断専用。#2666 段 2）
pub mod stall_stack;
pub mod tailscale;
pub mod task_checkpoints;
pub mod telemetry;
/// tiny_http が接続の fd を閉じる瞬間に、開いている fd の走査を重ねる注入（#3171）
#[cfg(all(test, target_os = "macos"))]
mod test_conn_close;
/// fd 表を埋める注入（tiny_http の待ち受けの accept の誤りのテスト。#3060 / #3067）
#[cfg(all(test, unix))]
mod test_fd_fill;
/// テストが `HOME` を差し替えるためのガード（#893。Drop で必ず戻す）
#[cfg(test)]
mod test_home;
/// 受け入れのスレッドが抜ける瞬間に、別のスレッドの syscall を待ち受けの fd へ重ねる注入（#3147）
#[cfg(all(test, target_os = "macos"))]
mod test_listener_drain;
/// 番犬: テストプロセスが本番相当の置き場へ書かないこと（#944 / #1030）
#[cfg(test)]
mod test_write_isolation;
pub mod transcript;
/// 会話ログの行の読み方の 1 実装（UTF-8 でない行も打ち切らない。#3050）
pub mod transcript_lines;
/// 会話ログの末尾だけを読む 1 実装（応答は全行の読みとバイト一致。#3042）
pub mod transcript_tail;
/// usage 分析（エピック #2192。S1 #2200 = 利用制限の観測とログインの鍵）
pub mod usage;
pub mod user_tasks;
/// Web ビューへ渡す URL の正規化と検査の 1 実装（#334 / #2937。入口はすべてここを通る）
pub mod web_url;
/// Web ビューの生成中に tako が落ちた印（#724 の W4。次の起動で保留にする）
pub mod webview_guard;
pub mod welcome;
/// worker ペインのフォント自動縮小（#1439）
pub mod worker_font;
/// worker へ持ち込む MCP サーバーを絞る（#2412。既定は tako の MCP だけ）
pub mod worker_mcp;
pub mod workspace_replace;
pub mod workspace_search;

pub use dispatch::{
    dispatch, dispatch_orchestrator_accounts, dispatch_orchestrator_layout, fetch_tmux_sessions,
    finish_offload, land_offload, prepare_offload, remote_open_file_fetched, ControlHost,
    DispatchError, LspFormatLanding, LspGotoLanding, NoTargetPaneAt, OffloadContinuation,
    OffloadJob, OffloadLanding, OffloadOutcome, PinnedView, Reason, TmuxContext,
};
pub use health_text::{ContainerLimitNote, HealthText};
pub use host::{
    cleanup_tmux_servers_default, ChangelogDiffTarget, MirrorScrollLanded, MirrorScrollPrepared,
    MirrorScrollProbe, MirrorScrollQueryJob, OrphanCleanupPlan, PreviewConflict,
    PreviewFormatSource, PreviewGotoSource, PreviewHost, PreviewLineTarget, PreviewPushLanding,
    RemoteHost, RemotePreviewPush, RemotePreviewPushed, RemoteStartJob, RemoteStatusJob,
    RemoteStopJob, SessionHost, SystemHost, TmuxCleanupJob, TmuxHost, UiStateHost, UpdateApplied,
    UpdateApplyJob, UpdateApplyKind, UpdateHandOver, UpdateQueryJob, VideoStatus, WebViewHost,
    WorkspaceHost,
};
pub use host_refusal::{HostRefusal, VideoRefusal};
pub use ipc::{IncomingRequest, IpcServer};
pub use mcp::McpServer;
pub use os_refusal::OsRefusal;
pub use remote_refusal::RemoteRefusal;
pub use reply_note::{ReplyNote, UsageShareHead};
pub use session_refusal::SessionRefusal;
pub use setup_refusal::SetupRefusal;

// --- claude session スキャンのイベント駆動トリガー（#368） ---
use std::sync::atomic::{AtomicBool, Ordering};
static CLAUDE_SCAN_REQUESTED: AtomicBool = AtomicBool::new(false);
/// spawn / PromptFlow 完了時に呼び、次の周期スキャンを即時実行させる
pub fn request_claude_scan() {
    CLAUDE_SCAN_REQUESTED.store(true, Ordering::Relaxed);
}
/// スキャンループが毎 tick 呼ぶ（flag を消費して返す）
pub fn take_claude_scan_request() -> bool {
    CLAUDE_SCAN_REQUESTED.swap(false, Ordering::Relaxed)
}

/// 接続認証トークンを OS の CSPRNG から生成する（hex 64 文字。FR-2.3.4）。
/// IPC と MCP はこのセッション共有トークンで認証する。ログに出さないこと
pub fn generate_token() -> std::io::Result<String> {
    let mut buf = [0u8; 32];
    getrandom::fill(&mut buf)
        .map_err(|e| std::io::Error::other(format!("CSPRNG が使えない: {e}")))?;
    Ok(buf.iter().map(|b| format!("{b:02x}")).collect())
}

/// 永続トークンを読み込むか、存在しなければ生成して保存する。
/// 再起動をまたいで同じトークンを使うことで、tmux セッション内の既存クライアント
/// （古い TAKO_TOKEN 環境変数を持つ）がそのまま再接続できる。
/// セルフテスト中は永続ファイルに触れず一時トークンを返す
pub fn load_or_create_token() -> std::io::Result<String> {
    if std::env::var_os("TAKO_SELF_TEST").is_some() {
        return generate_token();
    }
    let Some(path) = tako_core::paths::data_dir().map(|d| d.join("token")) else {
        return generate_token();
    };
    load_or_create_token_at(&path)
}

/// [`load_or_create_token`] の置き場を指定する本体。トークンは本人だけが読める形で書く
/// （unix は 0600、Windows は継承を切った本人 + SYSTEM の DACL = 境界 `platform::private_file`・#2581）。
/// 中身を書くのは絞った後
fn load_or_create_token_at(path: &std::path::Path) -> std::io::Result<String> {
    use std::io::Write as _;
    if let Ok(content) = std::fs::read_to_string(path) {
        let token = content.trim().to_string();
        if token.len() >= 32 {
            return Ok(token);
        }
    }
    let token = generate_token()?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    tako_core::platform::private_file::create(path)?.write_all(token.as_bytes())?;
    // 短すぎて書き直した前のファイル（作るときの mode は既に在るファイルへ効かない）も揃える
    tako_core::platform::private_file::restrict(path)?;
    Ok(token)
}
