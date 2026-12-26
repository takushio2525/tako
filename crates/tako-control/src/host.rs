//! host — ControlHost の責務別サブトレイト定義（Issue #86）
//!
//! 74 メソッドに肥大した `ControlHost` を 8 つのサブトレイトへ分割し、
//! `ControlHost` はスーパートレイトとして合成する。dispatch の呼び出し
//! シグネチャ（`&mut dyn ControlHost`）は不変。

use serde_json::Value;
use tako_core::pane_log::CloseOrigin;
use tako_core::ui_mode::PaneDisplayStatus;
use tako_core::{
    PaneId, PreviewOutline, PreviewOutlineTarget, PreviewViewState, PreviewViewUpdate,
    SearchOptions, SpawnOptions, TabId, TerminalSession, Workspace,
};

/// ピン留め中のプレビュー 1 件分（FR-2.16.15。list / MCP 公開用）。
/// `group=false` なら `id` はペイン ID、`group=true` なら閉じたタブグループの由来タブ ID
#[derive(Debug, Clone, PartialEq)]
pub struct PinnedView {
    pub group: bool,
    pub id: u64,
    pub x: f32,
    pub y: f32,
}

// ---------------------------------------------------------------------------
// WorkspaceHost — ワークスペースアクセス（2 メソッド）
// ---------------------------------------------------------------------------

pub trait WorkspaceHost {
    fn workspace(&self) -> &Workspace;
    fn workspace_mut(&mut self) -> &mut Workspace;
}

// ---------------------------------------------------------------------------
// SessionHost — セッション管理 + 送信キュー（10 メソッド）
// ---------------------------------------------------------------------------

pub trait SessionHost {
    /// ペインのターミナルセッション（send / read / list の画面情報に使う）
    fn session(&self, pane: PaneId) -> Option<&TerminalSession>;
    /// ツリーへ挿入済みの新ペインに対しセッションを起動しイベント中継を張る。
    /// `TAKO_PANE_ID` 等の環境変数合成は実装側の責務（FR-2.1.1）
    fn attach_session(&mut self, pane: PaneId, options: SpawnOptions);
    /// 閉じられたペインのセッションを破棄する。
    /// `origin` / `caller` は close の発生源（Issue #566）。この経路は CLI / MCP の
    /// dispatch だけが通るため、ペインログのクローズマーカーへ「誰が閉じたか」を残す
    fn detach_session(&mut self, pane: PaneId, origin: CloseOrigin, caller: Option<&str>);
    /// 直接ペインのスクロールバック保持上限の現在状態（Issue #818）
    fn scrollback_status(&self) -> tako_core::scrollback::ScrollbackStatus {
        tako_core::scrollback::ScrollbackStatus::default()
    }

    /// 保持上限を変更する（Issue #818）。生存中のペインへも適用し、
    /// settings.json へ永続化するのは実装側（GUI）の責務
    fn set_scrollback_lines(&mut self, _lines: usize) {}
    /// フォーカスの無いペインの再描画の上限の現在状態（#1979）
    fn redraw_limit_status(&self) -> tako_core::redraw_limit::RedrawLimitStatus {
        tako_core::redraw_limit::RedrawLimitStatus::default()
    }
    /// フォーカスの無いペインの再描画の上限を変える（#1979。値は検証済み・永続化は実装側）
    fn set_unfocused_redraw_fps(&mut self, _fps: u32) {}
    /// マウス報告を要求する TUI への左クリックの転送の現在状態（#1961）
    fn mouse_forward_status(&self) -> tako_core::mouse_forward::MouseForwardStatus {
        tako_core::mouse_forward::MouseForwardStatus::default()
    }
    /// クリックの転送の on / off（#1961。次のクリックから効く・永続化は実装側）
    fn set_mouse_forward(&mut self, _enabled: bool) {}
    /// 貼り付けの確認（#2046）の現在状態。確認待ちの要約（伏せ字だけ）と累計で、
    /// **貼り付けの本文は持たない**
    fn paste_guard_status(&self) -> tako_core::paste_guard::PasteGuardStatus {
        tako_core::paste_guard::PasteGuardStatus::default()
    }
    /// 貼り付けの確認の on / off（#2046。次の貼り付けから効く・永続化は実装側）
    fn set_paste_guard(&mut self, _enabled: bool) {}
    /// 貼り付けの確認の段・許可リスト・無効にした規則（#2050。値は検証済み・永続化は実装側）
    fn set_paste_guard_policy(&mut self, _policy: tako_core::paste_guard::Policy) {}
    /// 段・許可リスト・規則を変えるときの土台（#2050）。既定は今の状態。GUI は**保存済みの設定**を
    /// 返す（settings.json を手で直した後の変更で、古いメモリの許可リストを書き戻さない）
    fn paste_guard_policy_base(&self) -> tako_core::paste_guard::Policy {
        self.paste_guard_status().policy
    }
    /// 確認待ちの貼り付けへ答える（#2046）。GUI のボタンと同じ 1 実装を通す。
    /// 確認待ちが無ければ `Err`（理由の本文）
    fn answer_paste_guard(
        &mut self,
        _answer: tako_core::paste_guard::Answer,
    ) -> Result<(), String> {
        Err(crate::HostRefusal::NoPendingPaste.into())
    }
    /// 直接ペインへ AI のクリック（押す + 離す）を渡す（#1961）。PTY への書き込みだけ
    /// （子プロセスなし）。器のペインはここへ来ない（dispatch が background の
    /// `mouse_forward::click_tmux` へ回す）。渡せない理由は `Err` の本文で返す
    fn pane_click_direct(
        &mut self,
        _pane: PaneId,
        _col: usize,
        _row: usize,
    ) -> Result<tako_core::mouse_forward::MouseReport, String> {
        Err(crate::HostRefusal::DefaultNoClick.into())
    }
    /// バックグラウンドから復帰させたペインのセッションを再接続する（FR-2.15.3）。
    /// セッション自体はバックグラウンド送り時に破棄していないため、UI 層で再描画するだけでよい場合が多い
    fn reattach_backgrounded(&mut self, _pane: PaneId) {}
    /// セッション起動後にペインへ書き込む遅延キュー。`attach_session` が非同期（pending_attach）
    /// のため、dispatch 内で直接 `session.write()` しても session がまだ存在しない。
    /// この関数で登録すると、セッション起動後に自動的に書き込まれる
    fn queue_write(&mut self, _pane: PaneId, _data: Vec<u8>) {}
    /// alt_screen 遷移後にペインへ書き込む遅延キュー。claude TUI の起動完了（alt_screen 遷移）を
    /// 待ってからプロンプトを送信するために使う。タイムアウト（60 秒）で自動破棄
    fn queue_write_on_alt_screen(&mut self, _pane: PaneId, _data: Vec<u8>) {}
    /// claude TUI へのプロンプト送信フローを登録する。画面内容を確認しながら
    /// 信頼ダイアログ承諾 → ❯ 待ち → 貼り付け → 分離 Enter → 入力欄の空検証 + 再送
    /// のステートマシンを駆動する（Issue #32 送達確認ループ）
    fn queue_prompt_flow(&mut self, _pane: PaneId, _prompt: String) {}
    /// worker spawn の初回プロンプト送達フローを登録する（Issue #530 / #778）。
    /// 通常の後続 send と区別し、初回プロンプトの送達結果だけを worker
    /// レジストリへ記録する。既定実装はテスト用モックとの互換のため通常フローへ委譲する
    fn queue_spawn_prompt_flow(&mut self, pane: PaneId, prompt: String) {
        self.queue_prompt_flow(pane, prompt);
    }
    /// 送達確認つき送信フローを登録する（Issue #32）。`queue_prompt_flow` と同じ
    /// ステートマシンだが claude TUI の起動を待たず、現画面へ即座に貼り付ける
    /// （全画面 TUI への newline つき送信用）。既定実装は何もしない（テスト用モック等）
    fn queue_send_flow(&mut self, _pane: PaneId, _text: String) {}
    /// Enter 単独の送達確認フローを登録する（Issue #95）。入力欄に残留した
    /// テキストの送信代行: 貼り付けせず Enter を送り、入力欄が空へ戻るまで
    /// 単独再送する。既定実装は何もしない（テスト用モック等）
    fn queue_enter_flow(&mut self, _pane: PaneId) {}

    /// ペインへの送達フローの顛末（Issue #1259）。フローが積まれていなければ None。
    ///
    /// `tako_send_input(await_prompt=true)` は `{"queued": true}` を即返すので、
    /// **その後どうなったかを問う口がここ**になる（`tako_read_pane` の `delivery` /
    /// `tako send --await-prompt` の `[delivery]` 行）。旧実装は保留・打ち切りを
    /// `eprintln!` へしか出さず、後続 send の未達は worker レジストリからも
    /// 弾かれていた（`record_prompt_delivery_at` は spawn 専用）ので、
    /// 「queued: true なのに何も起きない」を誰も観測できなかった。
    /// 既定は None（GUI が居ない host では騙らない。`ssh_connect_state` と同規約）
    fn prompt_delivery_state(&self, _pane: PaneId) -> Option<Value> {
        None
    }
    /// **新規に作ったペイン**の素のシェルへ起動コマンドを送達確認つきで送る（Issue #640）。
    ///
    /// `queue_write` で本文 + Enter を書きっぱなしにすると、器（psmux）が入力を
    /// 読み始める前に書いたバイトが落ち、ペインが素のプロンプトのまま止まる
    /// （Windows 実機の実測: PTY 起動直後の書き込みは全損）。
    /// 「シェルの準備待ち → 本文 → エコー確認 → 分離 Enter → 実行確認」を回し、
    /// 届かなければ書き直す（状態遷移は `tako_core::shell_send`）。
    /// 既定実装は何もしない（テスト用モック等）
    fn queue_command_flow(&mut self, _pane: PaneId, _command: String) {}
    /// ペインを**素のシェルとして新しく**起こしてからの経過（#2826）。
    ///
    /// 作りたてのシェル（まだ最初のプロンプトを出していない）への `Request::Send` を
    /// [`Self::queue_command_flow`] へ寄せる判断（`tako_core::shell_send::shell_wait`）の材料。
    /// 明示コマンドのペイン・器のセッションへの繋ぎ直し・復元したペインは None。
    /// 既定は None（GUI が居ない host では作りたてと言えない = 従来どおり即時に書く）
    fn fresh_shell_age(&self, _pane: PaneId) -> Option<std::time::Duration> {
        None
    }
    /// そのペインへ積んだ [`Self::queue_command_flow`] がまだ終わっていないか（#2826）。
    /// 終わる前に即時で書くと、Enter を待っている前の行に混ざる。既定は false
    fn command_flow_pending(&self, _pane: PaneId) -> bool {
        false
    }
    /// エージェント CLI のプロセスを建て直す（Issue #1067 のハーネス更新）。
    ///
    /// 「終了要求を出す」までは dispatch が同期で行う（応答へ結果を載せるため）。
    /// ここへ積むのは**その後**の段取りで、`pid` が落ちたことを確かめてから
    /// `command`（`claude --resume …`）を `queue_command_flow` へ渡す。
    ///
    /// 落ちる前に打つと、resume の行が**まだ動いている TUI の入力欄へ**流れ込む
    /// （#694 / #1006 で踏んだ「代替画面のまま書く」と同じ事故）。判断は
    /// `tako_core::session_restart::relaunch_step`。既定実装は何もしない（テスト用モック等）
    ///
    /// #1967: 依頼には「終了要求の**前**に控えたプロンプトの印の回数」を載せる。落ちた後に
    /// シェルがプロンプトへ戻るのを待ってから打つため（戻る前に打つと起動フックの最中の
    /// 先行入力になる = #1940 と同じ型）。送った後は、すぐ終わらないかを見張って
    /// 失敗を [`ControlHost::session_restart_record`] とペインのバナー・persist.log へ出す
    fn queue_agent_relaunch(
        &mut self,
        _pane: PaneId,
        _request: tako_core::session_restart::RelaunchRequest,
    ) {
    }
    /// ペインの最後の建て直しの記録（#1967。`tako session-restart` の下見の `last_restart`）。
    /// 進行中なら重ねて再起動させない（`RestartBlock::RestartInProgress`）。
    /// 既定は None（GUI が居ない host では騙らない）
    fn session_restart_record(
        &self,
        _pane: PaneId,
    ) -> Option<tako_core::session_restart::RestartRecord> {
        None
    }
}

// ---------------------------------------------------------------------------
// TmuxHost — tmux バックエンド永続化 + ビュー + スクロール（10 メソッド）
// ---------------------------------------------------------------------------

/// 器のペインのスクロールの問い合わせ（#3027）。background で 1 回だけ走らせる仕事で、
/// スクロール実体の解決（未解決のときだけ `tako_core::scroll::resolve_target`）と
/// `tako_core::scroll_mirror::history_state` を回す
pub type MirrorScrollQueryJob = Box<dyn FnOnce() -> MirrorScrollProbe + Send>;

/// [`TmuxHost::backend_scroll_prepare`] の答え（#3027）
pub struct MirrorScrollPrepared {
    /// 受付の札（ペインの受付順。着地はこの順に位置を当てる）
    pub ticket: u64,
    /// background で走らせる問い合わせ
    pub query: MirrorScrollQueryJob,
}

/// 問い合わせの答え（#3027。[`MirrorScrollQueryJob`] が返す）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MirrorScrollProbe {
    /// 解決したスクロール実体（準備の段で解決済みなら写しのまま）
    pub target: tako_core::scroll::ScrollTarget,
    /// 履歴行数とマウス要求の状態。器が答えない・セッションが消えた・上限で打ち切ったときは None
    pub state: Option<tako_core::scroll_mirror::HistoryState>,
}

/// [`TmuxHost::backend_scroll_land`] へ渡す 1 本ぶん（#3027）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MirrorScrollLanded {
    /// 準備の段で配った札
    pub ticket: u64,
    /// 絶対位置（0 = 最下部）
    pub to: Option<usize>,
    /// 相対行数（正 = 遡る）
    pub delta: Option<i32>,
    /// 問い合わせの答え
    pub probe: MirrorScrollProbe,
}

pub trait TmuxHost {
    /// tmux バックエンド永続化（Phase 5.5 / FR-5）の現在状態
    fn tmux_persist_enabled(&self) -> bool {
        false
    }
    /// tmux バックエンド永続化の ON/OFF 切替（永続化は実装側の責務。以後のペインに効く）
    fn set_tmux_persist(&mut self, _enabled: bool) {}
    /// ペインを保持している tmux バックエンドセッション名（tmuxview の区別表示用。
    /// バックエンドでないペイン・非対応実装では None）
    fn backend_session(&self, _pane: PaneId) -> Option<String> {
        None
    }
    /// 器の能力（#729。既定はプロセスの backend = `tako_core::backend::capabilities`）。
    /// テストの実装は差し替えて、psmux の無い機でも CSI u を運べない器を見る
    fn backend_capabilities(&self) -> tako_core::backend::BackendCapabilities {
        tako_core::backend::capabilities()
    }
    /// このペインへ CSI u（拡張キー）が届くか（#729。**ペイン単位** = そのペインの器）。
    /// GUI の打鍵（`keystroke_to_bytes`）と dispatch の `SendKeys` がこの 1 本で引き、
    /// 修飾付き Enter の形（CSI u / `ESC CR`）を `tako_core::backend::modified_enter_bytes` で選ぶ
    fn pane_extended_keys(&self, pane: PaneId) -> bool {
        tako_core::backend::pane_extended_keys(
            &self.backend_capabilities(),
            self.backend_session(pane).is_some(),
        )
    }
    /// ペインのスクロール実体が tmux 側にあるか（バックエンドセッション、または
    /// `tako tmux open` の TmuxOpen ビュー。#181）。dispatch の `Scroll` をミラー経路
    /// （`backend_scroll_view`）へ回すかの判定。UI を持たない実装の既定は
    /// バックエンドセッションの有無
    fn is_mirror_scroll_pane(&self, pane: PaneId) -> bool {
        self.backend_session(pane).is_some()
    }
    /// バックエンドペインの表示スクロール（ローカルミラー方式 #159）。
    /// `to` = 絶対位置（0 = 最下部）/ `delta` = 相対行数（正 = 遡る）のどちらか一方。
    /// 戻り値は (クランプ後の表示位置, 履歴行数)。UI を持たない実装では None
    /// （= バックエンドのスクロール表示は不可）。
    ///
    /// **器の問い合わせをその場で待つ同期の口**（#3027）。GUI の IPC の受け口は
    /// [`Self::backend_scroll_prepare`] → background → [`Self::backend_scroll_land`] の段を通り、
    /// ここへ来るのは段を持たない host・`TAKO_OFFLOAD=0`・A/B の `TAKO_3027_LEGACY=1`・直呼び（セルフテスト）
    fn backend_scroll_view(
        &mut self,
        _pane: PaneId,
        _to: Option<usize>,
        _delta: Option<i32>,
    ) -> Option<(usize, usize)> {
        None
    }
    /// 器のペインのスクロールの準備（#3027。**UI スレッド**の段）。
    ///
    /// 器への問い合わせは起こさない。受付の札を配って要求（`to` / `delta`）を受付順の列へ積み、
    /// 問い合わせ（スクロール実体の解決 + `history_state`）の材料を写した 1 回きりの仕事を返す。
    /// 仕事は background で走らせ、答えを [`Self::backend_scroll_land`] へ渡す。
    /// 既定は None（段を持たない host = 同期の腕 [`Self::backend_scroll_view`] へ倒れる）
    fn backend_scroll_prepare(
        &mut self,
        _pane: PaneId,
        _to: Option<usize>,
        _delta: Option<i32>,
    ) -> Option<MirrorScrollPrepared> {
        None
    }
    /// 器のペインのスクロールの着地（#3027。**UI スレッド**の段）。
    ///
    /// 問い合わせの答えを反映し、**受付順に**位置を当てる: 自分より前の札でまだ当てていない要求があれば
    /// 受付順に先に当て（その答えは各自の着地まで覚える）、最後に自分を当てる（background の終わる順が
    /// 受付と入れ替わっても、相対の `delta` が積まれる順は変わらない）。戻り値は
    /// [`Self::backend_scroll_view`] と同じ (クランプ後の表示位置, 履歴行数)。既定は None
    fn backend_scroll_land(
        &mut self,
        _pane: PaneId,
        _landed: MirrorScrollLanded,
    ) -> Option<(usize, usize)> {
        None
    }
    /// バックエンドセッション内の window 一覧（#1191）。
    ///
    /// - `None` = このペインは backend セッションを持たない、または tmux から**採取できなかった**
    /// - `Some([])` = backend セッションはあるが window が 1 枚も無い
    /// - `Some([..])` = その時点の window 全件（1 枚だけでも載る）
    ///
    /// **UI の表示状態に依存してはならない**。`tako list` / MCP `tako_list_panes` は
    /// AI が状況把握に使う一次情報なので、右パネルを開いているかどうかで中身が
    /// 変わってはいけない（旧実装は fleet ビューのポーリングだけがこの値を更新していた）
    fn backend_windows(&self, _pane: PaneId) -> Option<Vec<tako_core::TmuxWindow>> {
        None
    }
    /// [`Self::backend_windows`] を**要求時点の実態**へ合わせる（#1191）。
    /// `Request::List` の直前に 1 回だけ呼ばれる。UI を持たない実装では何もしない。
    ///
    /// **同期の採り直し**なので、IPC の受け口は使わない（#1979: 採取は
    /// [`Self::backend_windows_fetch_plan`] → background → [`Self::apply_backend_windows_fetch`]）。
    /// ここを通るのは offload を通らない同期の呼び手だけ
    fn refresh_backend_windows(&mut self) {}
    /// `tako list` の前に器から window 一覧を採り直す必要があるか（#1979）。要るなら
    /// 器のソケット名を返す。**ここで tmux を起こさない**（判断だけ。メモリ操作のみ）。
    /// 採取（`tmux list-windows -a`）は background で行い、結果は
    /// [`Self::apply_backend_windows_fetch`] で UI スレッドへ戻す
    fn backend_windows_fetch_plan(&self) -> Option<String> {
        None
    }
    /// background で採った器の window 一覧を反映する（#1979。メモリ操作のみ）。
    /// `None` = 採取できなかった（tmux 不在・サーバー未起動・上限で打ち切り）
    fn apply_backend_windows_fetch(
        &mut self,
        _by_session: Option<std::collections::HashMap<String, Vec<tako_core::TmuxWindow>>>,
    ) {
    }
    /// `tako tmux open` で取り込んだビューペインが指している tmux（#1185）。
    /// window 操作は **`backend_session` より優先**してこれを見る。取り込みペインは
    /// 「外側 = tako のバックエンドセッション」「内側 = 取り込んだセッション」の
    /// 二重ネストで、ユーザーが画面で見ている window は内側にある
    fn tmux_view(&self, _pane: PaneId) -> Option<tako_core::TmuxView> {
        None
    }
    /// TmuxOpen ペインの監視対象を登録する。`session` は監視・再 attach 対象の
    /// **元セッション**（ラッパー名は入れない）。`wrapper` は表示用の `tako-view-*`
    /// grouped session 名で、ペイン close 時に kill する（`None` = 元セッションを直接
    /// attach したので close 時も kill しない）。元セッション消滅で自動クローズする
    fn track_tmux_view(
        &mut self,
        _pane: PaneId,
        _session: String,
        _wrapper: Option<String>,
        _socket: Option<String>,
    ) {
    }
    /// orphan tmux セッションの一括クリーンアップ（FR-2.16.11）。実装側が現存ペイン・
    /// バックグラウンドペイン・表示中ビューを protected として除外し、対象 socket 上の取り残し
    /// セッションを kill する。
    ///
    /// `socket` は対象の tmux サーバー名（`None` = 自分の backend サーバー。#1187 まで
    /// 引数が捨てられていた）。戻り値は kill した名前**と見送った理由**
    /// （`killed` が空でも「対象が無かった」と「見送った」を区別できる）
    fn cleanup_orphan_tmux(&self, socket: Option<&str>) -> tako_core::tmux_cleanup::CleanupReport {
        tako_core::tmux_cleanup::CleanupReport::killed(
            socket
                .map(str::to_string)
                .unwrap_or_else(tako_core::tmux_backend::socket_name),
            Vec::new(),
        )
    }
    /// tmux **サーバー（ソケット）単位**の回収（#1192）。既定は dry-run。
    /// 実装側が自分の backend ソケットと生きている別 tako-app を除外して判定する
    fn cleanup_tmux_servers(&self, apply: bool) -> tako_core::tmux_cleanup::ServerCleanupOutcome {
        cleanup_tmux_servers_default(apply)
    }
    /// tmux の回収（`TmuxCleanup`）の本体を background で走らせるための切り出し（#1989）。
    ///
    /// UI スレッドで要るもの（守るセッション = workspace の器・取り込みビュー）だけをここで集め、
    /// 器への問い合わせと kill は [`TmuxCleanupJob::run`] が background で行う。
    /// `None` = 切り出さない（既定 = テスト用のホスト）→ 同期の腕で `cleanup_*` を呼ぶ
    fn tmux_cleanup_job(
        &self,
        _socket: Option<&str>,
        _servers: bool,
        _apply: bool,
    ) -> Option<TmuxCleanupJob> {
        None
    }
    /// サイドバー tmux ビューでタブ枠が折りたたまれているか（FR-2.16.14）
    fn tmux_tab_collapsed(&self, _tab: TabId) -> bool {
        false
    }
    /// タブ枠の折りたたみを設定する（FR-2.16.14）。`collapsed` 省略時はトグル。
    /// 永続化は実装側の責務
    fn set_tmux_tab_collapsed(&mut self, _tab: TabId, _collapsed: Option<bool>) {}
}

// ---------------------------------------------------------------------------
// UiStateHost — パネル / ファイルツリー / ピン留め / 設定トグル（14 メソッド）
// ---------------------------------------------------------------------------

pub trait UiStateHost {
    /// 論理ウィンドウの GPUI ウィンドウ生成を依頼する（Issue #339）。
    /// dispatch は GPUI の Context を持たないため、UI 層が render で消費する
    fn request_viewport_open(&mut self, _window: tako_core::WindowId) {}
    /// OS ウィンドウの最小化 / 最大化 / 復元を依頼する（Issue #584）。
    /// `request_viewport_open` と同じく GPUI の Context が要るため UI 層が消費する。
    /// 最小化中のウィンドウは render が回らないので、UI 層は render 以外の経路
    /// （IPC ハンドラの sync）でも消費しなければならない
    fn request_window_state(
        &mut self,
        _window: tako_core::WindowId,
        _op: crate::protocol::WindowStateOp,
    ) {
    }
    /// OS ウィンドウの位置・寸法を指定する（Issue #1442）。
    /// `request_window_state` と同じく GPUI の Context が要るため UI 層が消費する
    fn request_window_geometry(
        &mut self,
        _window: tako_core::WindowId,
        _geometry: crate::protocol::WindowGeometry,
    ) {
    }
    /// 論理ウィンドウの現在の OS フレーム（Issue #339 で採取済みのもの）。
    /// `window list` の座標と、`window move` / `resize` で**指定されなかった側**
    /// （位置だけ / 寸法だけ変えるとき）の供給元。まだ採取していなければ `None`
    fn window_frame(&self, _window: tako_core::WindowId) -> Option<crate::layout::WindowFrame> {
        None
    }
    /// 窓の置き先として解決したディスプレイの矩形（#1141 の `Placement` 由来）。
    /// `window move` の座標を「ディスプレイ内の座標」として読むのに要る
    fn target_display_rect(&self) -> Option<tako_core::platform::display::DisplayRect> {
        tako_core::platform::display::placement()
            .and_then(|p| p.resolved)
            .and_then(|d| d.rect)
    }
    /// in-window メニューバー（Issue #657）の構成と開閉状態。
    /// メニュー定義は UI 層が持つのでここから貰う。既定は「メニューを持たない環境」
    fn menu_bar_snapshot(&self) -> crate::protocol::MenuBarSnapshot {
        crate::protocol::MenuBarSnapshot::default()
    }
    /// メニューの開閉・項目発火を依頼する（Issue #657）。
    /// `request_window_state` と同じく GPUI の Context が要るため UI 層が消費する
    fn request_menu_op(&mut self, _op: crate::protocol::MenuOp) {}
    /// AI 自動リネーム（FR-2.12.4）の現在状態。UI 層が検知ループの状態を返す
    fn auto_rename_enabled(&self) -> bool {
        true
    }
    /// AI 自動リネームの ON/OFF 切替（永続化は実装側の責務）
    fn set_auto_rename(&mut self, _enabled: bool) {}
    /// listen ポート検知 + 提案チップ（FR-2.4.4）の現在状態
    fn port_detect_enabled(&self) -> bool {
        true
    }
    /// listen ポート検知の ON/OFF 切替（永続化・検知済み情報の掃除は実装側の責務）
    fn set_port_detect(&mut self, _enabled: bool) {}
    /// tako 内 zsh の入力予測（FR-2.4.5 / Issue #600）の現在状態
    fn autosuggest_enabled(&self) -> bool {
        true
    }
    /// 入力予測の ON/OFF 切替（永続化とシェル側の状態ファイル反映は実装側の責務）
    fn set_autosuggest(&mut self, _enabled: bool) {}
    /// 確定キーのヒント表示（Issue #614）の現在状態。`false` = 恒久 OFF
    fn autosuggest_hint_enabled(&self) -> bool {
        true
    }
    /// ヒント表示の ON/OFF 切替（ON は残り回数を既定へ戻す = もう一度案内する）
    fn set_autosuggest_hint(&mut self, _enabled: bool) {}
    /// ゴースト表示中の Tab 確定（Issue #614）の現在状態
    fn autosuggest_tab_enabled(&self) -> bool {
        true
    }
    /// Tab 確定の ON/OFF 切替
    fn set_autosuggest_tab(&mut self, _enabled: bool) {}
    /// × ボタン close の確認ダイアログの現在状態（Issue #172）
    fn confirm_close_enabled(&self) -> bool {
        true
    }
    /// 確認ダイアログの ON/OFF 切替（永続化は実装側の責務）
    fn set_confirm_close(&mut self, _enabled: bool) {}
    /// 右サイドバー情報パネルの状態 (visible, width, view)
    fn panel_state(&self) -> (bool, f32, crate::protocol::PanelViewWire) {
        (false, 0.0, crate::protocol::PanelViewWire::Fleet)
    }
    /// 右サイドバー情報パネルの操作（None の項目は変更しない）
    fn set_panel(
        &mut self,
        _visible: Option<bool>,
        _width: Option<f32>,
        _view: Option<crate::protocol::PanelViewWire>,
    ) {
    }
    /// 右パネルの usage ビューをその段・期間・絞り込みで開く（#2203。`tako usage --show` /
    /// MCP `tako_sessions` の `show`）。**状態を置くだけ**で集計はしない（読みは background）。
    /// 開けたら `true`（画面の無い host は `false`）
    fn show_usage_view(&mut self, _query: &crate::usage::UsageQuery) -> bool {
        false
    }
    /// usage ビューで開いている段（`tako panel` の応答の `usage`。画面の無い host・まだ開いて
    /// いなければ `None` = 嘘をつかない）
    fn usage_view_state(&self) -> Option<serde_json::Value> {
        None
    }
    /// resources ビューが描いている答え（#1995。`tako panel` の応答の `resources`。画面の無い host・
    /// まだ開いていなければ `None`）。行の受付番号・確かめ中の取り消し・開いている優先度の段を返す
    fn resources_view_state(&self) -> Option<serde_json::Value> {
        None
    }
    /// fleet ビューの worker の行が描いている常駐メモリ（#1997。`tako panel` の応答の `fleet`。画面の無い
    /// host は `None`）。値は `workers` の応答の `resident.memory_mb` と同じ走査の覚えの写し
    fn fleet_view_state(&self) -> Option<serde_json::Value> {
        None
    }
    /// ワークスペース横断検索の結果の置き場（#1694。右パネルの search ビューもこれを読む）。
    /// 持たない実装（セカンダリ等）は `None` で、`tako search --show` / `--results` / `--open` /
    /// `--clear` は「使えない」と答える（出さない検索は置き場が無くても答える）
    fn workspace_search(&self) -> Option<&tako_core::workspace_search::SearchStore> {
        None
    }
    /// 同上の書き込み口（検索を始める・答えを置く・閉じる）
    fn workspace_search_mut(&mut self) -> Option<&mut tako_core::workspace_search::SearchStore> {
        None
    }
    /// tasks ビューでその場に展開しているタスク id（Issue #1479。画面が無い host は `None`）
    fn user_task_expanded(&self) -> Option<String> {
        None
    }
    /// tasks ビューの展開 / 折りたたみ（`Some(id)` = その 1 件だけ開く / `None` = 畳む。
    /// Issue #1479）。**同時に開くのは 1 件**という約束は画面側が持つ
    fn set_user_task_expanded(&mut self, _id: Option<String>) {}
    /// 左サイドバーのファイルツリー（FR-3.1）の表示状態（FR-2.16.5）
    fn filetree_visible(&self) -> bool {
        false
    }
    /// ファイルツリーの表示・非表示（root の cwd 同期は実装側の責務）
    fn set_filetree(&mut self, _visible: bool) {}
    /// ファイルツリーでドット始まりの項目を表示しているか（Issue #550）
    fn filetree_show_hidden(&self) -> bool {
        false
    }
    /// ドット始まり項目の表示切替（Issue #550。永続化は呼び出し側の責務）
    fn set_filetree_show_hidden(&mut self, _show: bool) {}
    /// 左サイドバーの幅（px。Issue #307。#789: 画面に出ている実効幅を返す）
    fn sidebar_width(&self) -> f32 {
        244.0
    }
    /// 左サイドバーの幅を設定する（Issue #307。永続化は呼び出し側の責務）。
    ///
    /// #789: 実装側は `tako_core::sidebar::clamp_width` でクランプする
    /// （ドラッグ経路と同一規則）。要求値がそのまま入るとは限らない
    fn set_sidebar_width(&mut self, _width: f32) {}
    /// 左サイドバー幅の上限（px。#789。ウィンドウ幅が分からない実装は None）
    fn sidebar_width_max(&self) -> Option<f32> {
        None
    }
    /// ファイルツリーの root 同期をトリガーする（#134: pinned_folders 変更後に呼ぶ）
    fn sync_filetree(&mut self) {}
    /// ファイルツリーでいま見えているローカルの行（上から順。リモート（SSH）の行と説明行は
    /// 載せない = ⇧クリックの範囲と同じ並び。FR-3.40 / #1908）。ツリーが閉じていれば空
    fn tree_rows(&mut self) -> Vec<tako_core::tree_select::RowShape> {
        Vec::new()
    }
    /// いま効いているファイルツリーの選択（キーの宛先がツリーか = 選んだときとタブ・
    /// フォーカスペインが同じでツリーが見えている。#1908）。真 = リモート（SSH）の行
    fn tree_selection(&self) -> Option<(tako_core::tree_select::Selection, bool)> {
        None
    }
    /// ファイルツリーの選択を置き換える（いまのタブ・フォーカスペインで選ぶ = 行を押したのと
    /// 同じ。最後に押した行を見えるところへスクロールする。#1908）
    fn set_tree_selection(
        &mut self,
        _selection: tako_core::tree_select::Selection,
    ) -> Result<(), String> {
        Err(crate::HostRefusal::DefaultNoFileTree.into())
    }
    /// ファイルツリーのフォルダの行を開く / 畳む（← / → / Enter。#1908）
    fn set_tree_expanded(&mut self, _dir: &std::path::Path, _expanded: bool) {}

    /// タブ `tab` のペインが**タブ内容領域の幅の `fraction` を占める**ときに、
    /// フォント倍率 `font_scale`（既定サイズに対する比率）で収まる桁数
    /// （#1132 / #1439。worker ペインの最小幅を保証するための見積もり）。
    ///
    /// 桁数への変換はセル幅・ペインの枠と余白という**実測**に依るので、
    /// 画面を持つホスト（GUI）だけが答えられる。実測が無いホスト・まだ一度も
    /// 描かれていないタブは `None` を返し、呼び出し側は下限の保証を**しない**
    /// （見積もれないことを理由に spawn を止めない）。
    ///
    /// 実装は表示中ペインの寸法計算（`grid_cells`）と同じ式を通すこと。
    /// ずれると「見積もりでは足りるのに実際は狭い」= #1132 の症状が戻る。
    /// `font_scale` は [`tako_core::spawn_layout::worker_font_scale_steps`] の段で
    /// 渡ってくるので、ホスト側のセル幅の実測も**同じ段**で行う
    fn pane_cols_for_width_fraction(
        &self,
        _tab: TabId,
        _fraction: f32,
        _font_scale: f32,
    ) -> Option<u16> {
        None
    }

    /// worker ペインのフォント倍率を当てる / 外す（#1439）。
    ///
    /// `Some(scale)` = 既定フォントサイズの `scale` 倍で描く（自動縮小）。
    /// `None` = 自動縮小を外して既定へ戻す（worker が閉じて幅が戻ったとき）。
    /// 戻り値は**実際に効いている絶対フォントサイズ**（pt。フォントの概念を持たない
    /// ホストは `None`）。
    ///
    /// ユーザーが cmd +/- で手で決めたペインは**上書きしない**（手の指定が勝つ）
    fn set_worker_font_scale(&mut self, _pane: PaneId, _scale: Option<f32>) -> Option<f32> {
        None
    }

    // --- リモート（SSH 先）のフォルダ（#919 / #65） ---------------------------

    /// リモートディレクトリの読み込みを**背景で**投げる（#919）。
    ///
    /// ネットワーク I/O なので dispatch（= UI スレッド）で待ってはいけない。
    /// 結果はファイルツリーへ流れ込み、失敗は行として画面に出る
    fn request_remote_dir(&mut self, _remote: &tako_core::remote_fs::RemoteRef) {}
    /// 開いているリモートフォルダの読み込み状態（`list` の応答に載せる）。
    /// 返すのは (リモート位置, 状態文字列, 件数)
    fn remote_folder_states(&self) -> Vec<(tako_core::remote_fs::RemoteRef, String, usize)> {
        Vec::new()
    }
    /// 手の `push` が退避を送り終えた（#3198。UI スレッド）。開いているペインの「送れていない」の表示へ反映する
    fn note_pending_pushed(&mut self, _report: &tako_core::remote_fs::ResendReport) {}

    /// リモートフォルダの内容を捨てて取り直す（#919 の「再読み込み」）
    fn invalidate_remote_dir(&mut self, _remote: &tako_core::remote_fs::RemoteRef) {}

    /// ペインの SSH 接続待ちを覚え始める（#1010）。
    ///
    /// GUI は**この時点から**「<ホスト> へ接続中…」を出す。開き方が 3 通りある
    /// （#1006）ので `fresh_pane`（tako が印字したものしか載っていないペインか）を
    /// 併せて渡す: 判定材料が経路で違う（`tako_core::ssh_progress` を参照）。
    ///
    /// `reconnect_line` は**切れたときに打ち直す 1 行**（#1040）。3 経路とも、切断後の
    /// ペインはローカルのシェルのプロンプトに居るので、同じ行を送り直すだけで戻せる
    /// （`split` / `tab` はスクリプトがローカルシェルへ落ちる = `remote_fs::ssh_pane_script`）。
    ///
    /// 既定は**何もしない**。実体は GUI が持つ（画面と時計が要るため）ので、
    /// GUI が居ない host では状態が `None` のまま = 騙らない
    fn begin_ssh_connect(
        &mut self,
        _pane: PaneId,
        _host: &str,
        _fresh_pane: bool,
        _reconnect_line: &str,
    ) {
    }

    /// ペインの SSH 接続の進行状況（#1010）。接続待ちでも失敗表示中でもなければ None。
    ///
    /// **AI が「まだ繋がっていないのか / 失敗したのか」を応答だけで判断できる**ように
    /// `list` / `read` に載せる（GUI はヘッダに同じ状態を出す）
    fn ssh_connect_state(&self, _pane: PaneId) -> Option<Value> {
        None
    }

    /// ペインに出ている起動待ちの帯（#2425）。帯が無ければ None。
    ///
    /// **GUI が描いている帯そのもの**（文は表示言語・受け付けなかった打鍵の数つき）を `list` に載せる。
    /// 型の部分は `launch_gate::WaitBand::to_json` の 1 実装。既定は GUI が居ない host = 帯を描かない
    fn launch_wait_band(&self, _pane: PaneId) -> Option<Value> {
        None
    }

    /// tmux の attach クライアントが外から終わったペインの再 attach の状態（#1857）。
    /// 一度も起きていないペインは None。`list` / `read` に載せる（GUI はヘッダに同じ状態を出す）。
    /// 形は `tako_core::backend_reattach::ReattachState::to_json` の 1 実装
    fn backend_reattach_state(&self, _pane: PaneId) -> Option<Value> {
        None
    }

    /// ペインを器のセッションへ attach し直す（#1857。`tako persist reattach`）。
    /// 既定は GUI が居ない host = 再 attach する端末が無いのでエラー（騙らない）
    fn backend_reattach(&mut self, _pane: PaneId) -> Result<Value, String> {
        Err(crate::HostRefusal::DefaultReattachNeedsGui.into())
    }

    /// 読み込み中のリモートファイル（#1010）。ツリーがスピナーを出しているもの。
    /// `remote-folder list` の応答に載せて CLI / MCP からも「いま読み込み中」が読める
    fn remote_files_loading(&self) -> Vec<tako_core::remote_fs::RemoteRef> {
        Vec::new()
    }
    /// リモートルートをローカルルートのどちら側に置くか（#1041）。
    ///
    /// 既定は #1041 の規則（明示 open は前・自動検知は後ろ）。GUI は A/B の env
    /// （`TAKO_1041_LEGACY` / `TAKO_976_LEGACY`）でここを差し替えるので、
    /// **`remote-folder list` の並びと画面の並びが必ず一致する**
    fn remote_root_placement(&self) -> tako_core::sidebar::RemoteRootPlacement {
        tako_core::sidebar::RemoteRootPlacement::default()
    }

    /// そのタブでそのホストへ**繋がっている生きたペイン**（#1041）。
    ///
    /// 「フォルダを開いたらターミナルも繋ぐ」が同じホストのペインを二重に作らない
    /// ための材料。判定材料は GUI 側にしかない（tako が開いた SSH ペインの接続状態
    /// = #1010 と、ユーザーが手で `ssh` したペインの検知 = #976 の両方を見る）。
    ///
    /// 既定は **None**（GUI が居なければ「無い」と答える = 繋ぎに行く側へ倒れる。
    /// 誤って「ある」と答えると、頼まれたターミナルが黙って出てこない）
    fn live_ssh_pane(&self, _tab: TabId, _host: &str) -> Option<PaneId> {
        None
    }

    /// ペインの `ssh` 検知によるリモートフォルダの自動追加が有効か（#976。既定 ON）
    fn ssh_auto_folders_enabled(&self) -> bool {
        crate::settings::load().ssh_auto_folders
    }
    /// 自動追加の有効・無効を切り替える（GUI 側が settings.json へ永続化する。#976）。
    ///
    /// 既定は**何もしない**: 検知の実体は GUI が持つので、GUI が居ない host
    /// （テスト等）での切替は意味を持たない。切り替わっていないことは応答の
    /// `enabled`（= `ssh_auto_folders_enabled` の現在値）と
    /// `detection: "unavailable"` の両方に出るので、黙って成功したことにはならない
    fn set_ssh_auto_folders(&mut self, _enabled: bool) {}
    /// 検知した ssh セッションと自動追加の状態（`auto` の応答本体。#976）。
    ///
    /// GUI（tako-app）だけが実体を持つ。**「見ていない」「見られない」「見た」を
    /// 区別できる形**で返す（`detection` = `pending` / `unavailable`（argv を採れない
    /// 環境）/ `active`）
    fn ssh_auto_folder_status(&self) -> Value {
        serde_json::json!({
            "detection": "unavailable",
            "reason": crate::ReplyNote::SshDetectionNoGui.to_string(),
            "sessions": [],
        })
    }
    /// プレビューペインに「これはリモートのどこのファイルか」を覚えさせる（#919 / #966）。
    ///
    /// ヘッダの表示と**保存先の切り替え**に使う。プレビュー本体は SFTP で落とした
    /// ローカルのキャッシュを開くので、これが無いと「キャッシュを編集して保存できた
    /// 気になる」事故が起きる（リモートには何も書かれない）。
    ///
    /// `read_only` は **mode のどこにも `w` が無い**と分かったときだけ true
    /// （#966。Windows は権限欄が `*` 埋めで判定材料が無いので false）
    fn set_preview_remote_origin(
        &mut self,
        _pane: PaneId,
        _remote: tako_core::remote_fs::RemoteRef,
        _read_only: bool,
    ) {
    }

    /// リモート由来プレビューの書き戻し状態（#966）。ローカルのファイルなら None。
    ///
    /// `PreviewSave` の応答に載せるので、**AI が「リモートへ書けたのか」を
    /// 応答だけで判断できる**（GUI はヘッダに同じ状態を出す）
    fn preview_remote_state(&self, _pane: PaneId) -> Option<Value> {
        None
    }
    /// ピン留め中のプレビュー一覧（FR-2.16.15）
    fn pinned_previews(&self) -> Vec<PinnedView> {
        Vec::new()
    }
    /// ペインのプレビューをピン留め / 解除する（FR-2.16.15）。`pinned` 省略時はトグル
    fn set_pin_pane(&mut self, _pane: PaneId, _pinned: Option<bool>) {}
    /// 閉じたタブグループのプレビューをピン留め / 解除する（FR-2.16.15 / FR-2.16.16）
    fn set_pin_group(&mut self, _tab: TabId, _pinned: Option<bool>) {}
    /// UI テーマモードの現在値（Issue #217。ライト/ダーク切替）
    fn theme_mode(&self) -> tako_core::theme::ThemeMode {
        tako_core::theme::ThemeMode::Dark
    }
    /// UI テーマモードの切替（再描画は実装側の責務。永続化は dispatch 側で行う）
    fn set_theme_mode(&mut self, _mode: tako_core::theme::ThemeMode) {}
    /// UI 表示モードの現在値（Issue #694。GUI ライク表示 ⇔ ターミナル表示）
    fn ui_mode(&self) -> tako_core::ui_mode::UiMode {
        tako_core::ui_mode::UiMode::Terminal
    }
    /// UI 表示モードの切替（再描画は実装側の責務。永続化は dispatch 側で行う）
    fn set_ui_mode(&mut self, _mode: tako_core::ui_mode::UiMode) {}
    /// スターターの「コマンド入力へ」でターミナル表示に戻したペイン（Issue #694）。
    /// 揮発フラグなので永続化しない = 再起動すると GUI 表示に戻る
    fn starter_released_panes(&self) -> Vec<PaneId> {
        Vec::new()
    }
    /// 同上の設定（`released=false` で GUI 表示へ戻す。再描画は実装側の責務）
    fn set_starter_released(&mut self, _pane: PaneId, _released: bool) {}
    /// いま各ペインが何として描かれているか（Issue #720）。
    /// terminal モードでは全部 `Terminal`。**AI が「画面に何が出ているか」を知る手段**で、
    /// 準備中（過渡期）かどうかもここで分かる。揮発なので永続化しない。
    ///
    /// #1058: `PaneDisplay` だけでなく**ターミナル表示へ倒れた理由**も返す
    /// （「GUI モードにしたのにスターターが出ない」を材料つきで切り分けられるようにする）
    fn pane_displays(&self) -> Vec<(PaneId, PaneDisplayStatus)> {
        Vec::new()
    }
    /// チャットビュー本文のコピー（Issue #725）。UI のコピーボタンと同じ経路。
    /// 引数の意味は [`crate::protocol::Request::ChatCopy`] を参照。
    fn chat_copy(
        &mut self,
        _pane: PaneId,
        _list: bool,
        _message: Option<usize>,
        _code: Option<usize>,
        _markdown: bool,
    ) -> Result<serde_json::Value, String> {
        Err(crate::HostRefusal::DefaultChatCopy.into())
    }
    /// UI 表示言語の設定値（Issue #435。system / ja / en）
    fn ui_lang_setting(&self) -> tako_core::i18n::LangSetting {
        tako_core::i18n::LangSetting::System
    }
    /// UI 表示言語の切替（表示言語のグローバル反映と再描画は実装側の責務。
    /// resolved は dispatch 側で解決済みの表示言語。永続化は dispatch 側で行う）
    fn set_ui_lang(
        &mut self,
        _setting: tako_core::i18n::LangSetting,
        _resolved: tako_core::i18n::Lang,
    ) {
    }
    /// リミット後の自動復帰の全体の既定（#1945。以後にエージェントになったペインが採る値）。
    /// GUI 以外のホストは既定 OFF（#813 のペイン単位オプトインのまま）
    fn limit_resume_default(&self) -> bool {
        false
    }
    /// 全体の既定の書き換え（永続化と表示の更新は実装側の責務）
    fn set_limit_resume_default(&mut self, _enabled: bool) {}
    /// ペインで手起動のエージェント CLI（claude / codex / agy）が動いていると検出済みか
    /// （#1945 の「エージェントのペイン」の材料。role の無いペインはこれでしか分からない）。
    /// 検出を持たないホストは false = role だけで判断する
    fn agent_detected(&self, _pane: PaneId) -> bool {
        false
    }
    /// 利用上限後の自動復帰（#813）の**実行状態**（いま上限で止まっているか・
    /// いつ復帰するか・これまでの試行）。オプトインそのものは Pane 属性なので
    /// ここには無い。GUI 以外のホストは追跡状態を持たないので既定は None
    fn limit_resume_state(&self, _pane: PaneId) -> Option<serde_json::Value> {
        None
    }
    /// 利用上限後の自動復帰の**見回り**（GUI の 2 秒 tick の段。#2928）の生死:
    /// 最後に走った時刻・止まっていると読むか・再開予定を過ぎても 1 回も試していないペイン。
    /// 見回りを持たないホストは None（応答では null）
    fn limit_resume_patrol(&self) -> Option<serde_json::Value> {
        None
    }
    /// ネット復帰の即時再開（FR-2.27.17 / Issue #2112）の全体の設定（既定 ON）
    fn network_resume_enabled(&self) -> bool {
        tako_core::net_resume::DEFAULT_ENABLED
    }
    /// 設定の書き換え（実行状態の更新と settings.json への永続化は実装側の責務）
    fn set_network_resume(&mut self, _enabled: bool) {}
    /// 実行状態（止まっているペイン・到達確認・直近の再開）。GUI 以外のホストは持たない
    fn network_resume_status(&self) -> Option<serde_json::Value> {
        None
    }
    /// 1 ペインの停止の追跡状態（接続エラーで止まっていなければ None）
    fn network_resume_state(&self, _pane: PaneId) -> Option<serde_json::Value> {
        None
    }
    /// ステータスバーの利用制限表示で選択中のサービス（Issue #321）
    fn limit_service(&self) -> tako_core::LimitService {
        tako_core::LimitService::Claude
    }
    /// 利用制限表示のサービス切替（再描画は実装側の責務。永続化は dispatch 側で行う）
    fn set_limit_service(&mut self, _service: tako_core::LimitService) {}
    /// settings から resolve_theme し直してテーマを差し替える（Issue #459 色変更用）
    fn reload_theme(&mut self) {}
    /// いま適用しているテーマで無視している色の上書き（`<キー>: <理由>`。Issue #1820）。
    /// persist.log へ出した行と同じ帳簿（`settings::ThemeWarningLog::current`）から返す。
    /// テーマを読み直さないホストは無視した色を持たないので既定は空
    fn theme_warnings(&self) -> Vec<String> {
        Vec::new()
    }
    /// 設定画面を開く（Issue #459）。tab でタブ指定可能
    fn open_settings_window(&mut self, _tab: Option<&str>) {}
    /// 設定画面が開いているか（Issue #459）
    fn settings_window_open(&self) -> bool {
        false
    }
    /// 新しいユーザータスクが起票されたことを画面へ 1 行出す（Issue #1450）。
    ///
    /// 出し先は #1399 / #1417 / #1422 / #1432 の失敗通知と**同じ共有の通知欄**で、
    /// これはその**成功系**（`is_error = false`）。人の手を待つものが増えたことが
    /// 画面のどこにも出ないと、起票しても気づかれない = 機能が無いのと同じになる。
    /// 既定は何もしない（GUI が居ないホストでは画面が無い）
    fn notify_user_task_added(&mut self, _id: &str, _title: &str) {}
    /// 初回起動のウェルカムバナーが表示中か（Issue #549）
    fn welcome_banner_visible(&self) -> bool {
        false
    }
    /// ウェルカムバナーの表示 / 非表示（再描画は実装側の責務。
    /// 「以後出さない」の永続化は dispatch 側で行う。Issue #549）
    fn set_welcome_banner_visible(&mut self, _visible: bool) {}
    /// 初回起動の導線の状態（#1510）。既定（GUI が居ないホスト）は None
    fn welcome_onboarding(&self) -> Option<crate::welcome::Onboarding> {
        None
    }
    /// 確かめた「次にやること」を受け取る（#1510）。GUI はバナーを描き直し、
    /// 要れば自動の段を走らせ直す・見張りを続ける（どちらも Context が要るので積むだけ）
    fn welcome_apply_step(&mut self, _step: crate::welcome::NextStep) {}
    /// 「次にやること」のボタンを押す（#1510。ペインを開く・master を起こす・自動の段）。
    /// 実際に開くのは dispatch の後処理（Context が要る）。GUI が居ないホストは Err
    fn welcome_launch(&mut self, _launch: crate::welcome::Launch) -> Result<(), String> {
        Err(crate::HostRefusal::DefaultWelcomeNeedsGui.into())
    }
    /// 自動の段を走らせる（#1510）。既に走っていれば false（GUI が居ないホストも false）
    fn welcome_start_auto(&mut self) -> bool {
        false
    }
    /// 利用制限メトリクスの即時再取得（#357 リロードボタン）。
    /// 全ペインの TUI フッターを再走査し、現在のメトリクスを JSON で返す
    fn refresh_limits(&mut self) -> serde_json::Value {
        serde_json::json!({
            "claude": { "5h": null, "7d": null },
            "codex": { "primary": null, "secondary": null },
            "agy": { "5h": null, "7d": null },
        })
    }
    /// AI コマンド提案カードの保管庫（FR-2.22 / #666）。
    /// **判定と操作は dispatch に置き、ホストは保管だけ担う**（GUI 不在のホストは None）
    fn command_cards(&self) -> Option<&tako_core::CommandCards> {
        None
    }
    /// 同上（可変）。カードを持たないホストでは show / run が「未対応」で失敗する
    fn command_cards_mut(&mut self) -> Option<&mut tako_core::CommandCards> {
        None
    }
    /// クリップボードへの書き込みを要求する（#666 のコピー）。
    /// GPUI のクリップボード API は `App` を要するため、実装側は保留キューへ積み
    /// 次の render で流す（`pending_settings_open` と同じ方式）
    fn queue_clipboard_copy(&mut self, _text: String) -> bool {
        false
    }
}

// ---------------------------------------------------------------------------
// PreviewHost — プレビュー + 編集 + 動画（17 メソッド）
// ---------------------------------------------------------------------------

/// 行指定つきで開いたときの着地点（FR-3.27 / #1676）。
///
/// `line` / `column` は**丸めた後**の実値（1 始まり）で、`clamped` はどちらかが
/// 文書の外だったことを示す。`item` は仮想リストの item 番号（0 始まり）で、
/// 行ジャンプの着地は code 表示に倒すので常に `line - 1`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PreviewLineTarget {
    pub line: usize,
    pub column: Option<usize>,
    pub total_lines: usize,
    pub item: usize,
    pub clamped: bool,
}

/// 編集中のファイルが外で変わった / 消された状態（#1659。[`PreviewHost::preview_conflict`]）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PreviewConflict {
    /// `Changed`（書き換わった）か `Deleted`（消された）
    pub state: tako_core::DiskState,
    /// 利用者へ知らせた回数。**検知した 1 回だけ**知らせ、競合のあいだは自動保存を
    /// 止めるので増えない（修正前は自動保存が 500ms ごとに同じ競合を出し続けた）
    pub notices: u32,
    /// 自動保存が有効なのに競合で止めているか
    pub autosave_paused: bool,
    /// リモート（SSH 先）への書き戻しが競合で断られたものか（#1833）。抜け方は上書き
    /// （`tako edit save --force`）だけで、読み直し・差分はローカルの写しが相手なので使えない
    pub remote: bool,
}

/// SSH 先のファイルのプレビューの押し出し（#3026。[`PreviewHost::save_preview_place`] が UI スレッドで作る）。
///
/// 押し出す本文・宛先・順番札（[`tako_core::remote_fs::PushTicket`]）を**保存の UI の段で**写したもので、
/// [`Self::run`] は UI スレッドの外で ssh / sftp を待つ。札の順 = 本文を写した順なので、同じファイルへ GUI の
/// ⌘S・自動保存と CLI / MCP の保存が重なっても、最後に相手へ書かれるのは最後に写した本文になる
#[derive(Debug)]
pub struct RemotePreviewPush {
    pub pane: PaneId,
    pub remote: tako_core::remote_fs::RemoteRef,
    /// 押し出す本文（編集バッファの写し。最大 8 MiB）
    pub bytes: std::sync::Arc<Vec<u8>>,
    /// 競合を承知で上書きする（`tako edit save --force` / MCP の `action=overwrite`。#1659 / #1833）
    pub force: bool,
    pub ticket: tako_core::remote_fs::PushTicket,
}

impl RemotePreviewPush {
    /// 自分の番を待ってから書き戻し、退避の後始末まで済ませる（[`tako_core::remote_fs::PushTicket::save`]。
    /// **UI スレッドで呼ばない**。上限は `remote_fs` の各バッチ = #2973）
    pub fn run(self) -> RemotePreviewPushed {
        let Self {
            pane,
            remote,
            bytes,
            force,
            ticket,
        } = self;
        // 札はこの中で落ちる（着地 = UI スレッドへの往復を後ろの書き戻しに待たせない）
        let result = ticket.save(&bytes, force);
        RemotePreviewPushed {
            pane,
            remote,
            result,
        }
    }
}

/// 押し出しの結果（#3026。[`PreviewHost::land_preview_push`] が UI スレッドでペインへ反映する）
#[derive(Debug)]
pub struct RemotePreviewPushed {
    pub pane: PaneId,
    pub remote: tako_core::remote_fs::RemoteRef,
    pub result: Result<tako_core::remote_fs::SaveReport, tako_core::remote_fs::RemoteError>,
}

impl RemotePreviewPushed {
    /// 失敗の文（GUI のヘッダ・`remote.error`・保存の断りと同じ 1 実装 = 要約 / 次の一手 / 詳細）
    pub fn failure_message(error: &tako_core::remote_fs::RemoteError) -> String {
        format!(
            "{} / {} / {}",
            error.summary(),
            error.next_step(),
            error.detail
        )
    }
}

/// 押し出しの着地の結末（#3026。[`PreviewHost::land_preview_push`]）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreviewPushLanding {
    /// ペインへ反映した（同期の保存 = `save_preview` の後半と同じ結果。`Err` は失敗の文）
    Applied(Result<(), String>),
    /// 転送の間にペインが閉じられた・別のファイルへ差し替わった（ペインへは反映しない。失敗なら退避は済み）
    Gone,
}

/// 整形（#1683）の材料（[`PreviewHost::preview_format_source`]）。**頼んだときの編集バッファ**の
/// 全文と版で、答えはこの版にだけ当てる
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewFormatSource {
    /// 編集しているファイル（言語サーバの検出表を引く・URI を作る）
    pub path: String,
    pub text: String,
    pub version: u64,
    /// 字下げの単位（`FormattingOptions` の tabSize / insertSpaces）
    pub indent: tako_core::text_edit::IndentUnit,
    /// 範囲の整形なら、`text` のバイト位置へ解いた範囲（解けない指定は丸めずに拒否済み）
    pub range: Option<std::ops::Range<usize>>,
}

/// 定義ジャンプ（#1680）の起点になるプレビューの本文（[`PreviewHost::preview_goto_source`]）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewGotoSource {
    /// 問い合わせる行の本文（改行を含まない。桁の検査と UTF-16 への変換に使う）
    pub line_text: String,
    /// 編集セッションがあればその全文（言語サーバが文書を開いていないとき、
    /// ディスクの中身の代わりに渡す = 画面の本文とサーバの本文を揃える）
    pub document: Option<String>,
}

/// 変更履歴の 1 行（コミット）の展開の材料（#2150。[`PreviewHost::changelog_diff_target`]）。
/// UI スレッドで写すキャッシュ済みの値だけで、git は起こさない
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangelogDiffTarget {
    /// コミットの完全なハッシュ（短縮で指定されても完全なものへ寄せる）
    pub hash: String,
    /// いま展開しているか（展開中なら折りたたむ = git を起こさない）
    pub expanded: bool,
    /// リポジトリのルート（変更履歴を開いたときに取った値。git 管理外なら None）
    pub repo_root: Option<std::path::PathBuf>,
    /// リポジトリからの相対パス（git 表記 = `/` 区切り。#520）
    pub rel_path: Option<String>,
}

pub trait PreviewHost {
    /// ペインのプレビュー状態（FR-3.2。`(path, mode)`。プレビューペインでなければ None）
    fn preview_state(&self, _pane: PaneId) -> Option<(String, crate::protocol::PreviewModeWire)> {
        None
    }
    /// ペインをプレビューペインにする / 表示内容を差し替える（読み込みは実装側の責務）
    fn set_preview(
        &mut self,
        _pane: PaneId,
        _path: &str,
        _mode: crate::protocol::PreviewModeWire,
    ) -> Result<(), String> {
        Ok(())
    }
    /// PDF・画像プレビューの現在のズーム / パン / ページ状態。
    fn preview_view_state(&self, _pane: PaneId) -> Option<PreviewViewState> {
        None
    }
    /// core の表示更新を適用する。PDF の最大ページ検査と実スクロール反映は実装側の責務。
    fn update_preview_view(
        &mut self,
        _pane: PaneId,
        _update: PreviewViewUpdate,
    ) -> Result<PreviewViewState, String> {
        Err(crate::HostRefusal::DefaultZoom.into())
    }
    /// 開いた直後にその行へ着地させる（FR-3.27 / #1676）。
    ///
    /// 仮想リスト（`ListState`）は**描画のときに作られる**ので、dispatch の時点では
    /// まだ飛べない。実装側は「次に描くとき 1 度だけ飛ぶ」予約を置き、丸めた後の
    /// 実値を返す。`line` / `column` はどちらも 1 始まり
    fn reveal_preview_line(
        &mut self,
        _pane: PaneId,
        _line: usize,
        _column: Option<usize>,
    ) -> Result<PreviewLineTarget, String> {
        Err(crate::HostRefusal::DefaultLineJump.into())
    }
    /// プレビューの選択（#1684。右クリックメニューの「選択範囲を整形」を出すか・その範囲）。
    /// 行 1 始まり・桁 0 始まりの行内 UTF-8 バイト。選択が無い・空なら `None`
    fn preview_selection(&self, _pane: PaneId) -> Option<crate::protocol::LineColRange> {
        None
    }
    /// 定義ジャンプの起点（#1680）: いま表示しているコードの `line`（0 起点）行目の本文と、
    /// 編集セッションがあればその全文。コードのプレビューでない・行が無ければ理由を返す
    fn preview_goto_source(
        &self,
        _pane: PaneId,
        _line: usize,
    ) -> Result<PreviewGotoSource, String> {
        Err(crate::HostRefusal::DefaultGotoDefinition.into())
    }
    /// 整形（FR-3.33 / #1683）の材料。**編集モードでなければ入る**（整形は編集。言語サーバも
    /// そこで起きる = FR-3.28）。`range` は行・桁（行 1 始まり・桁 0 始まりの UTF-8 バイト）で、
    /// 解けない指定（範囲外・文字の途中・逆向き）は本文を触らずに理由を返す
    fn preview_format_source(
        &mut self,
        _pane: PaneId,
        _range: Option<(
            tako_core::text_edit::TextPosition,
            tako_core::text_edit::TextPosition,
        )>,
    ) -> Result<PreviewFormatSource, String> {
        Err(crate::HostRefusal::DefaultFormat.into())
    }
    /// 整形の答えを編集バッファへ当てる（#1683。`TextBuffer::apply_changes` の 1 実装 =
    /// undo 1 回で戻る）。版が `expected_version` と違えば何も当てずに断る
    fn apply_preview_changes(
        &mut self,
        _pane: PaneId,
        _changes: Vec<tako_core::text_edit::TextChange>,
        _expected_version: u64,
    ) -> Result<tako_core::text_edit::AppliedChanges, String> {
        Err(crate::HostRefusal::DefaultFormat.into())
    }
    /// code 表示のプレビューがいま見ている行（1 始まり。FR-3.29 / #1677）。
    ///
    /// 行を指定して開くとき、差し替えられる側の「飛ぶ前にいた場所」としてジャンプ履歴へ
    /// 積む。優先は 着地予約（開いた直後でまだ描いていない）> 編集カーソル > 可視先頭行。
    /// 分からなければ `None`（戻るときは行を指定せずに開く）
    fn preview_current_line(&self, _pane: PaneId) -> Option<usize> {
        None
    }
    /// ジャンプ履歴（FR-3.29 / #1677）。GUI が 1 つ持つ実体を返す。持たない実装
    /// （テストの host・セカンダリ等）は `None` で、`tako jump` は「使えない」と答え、
    /// 行を指定した `OpenFile` は何も積まない
    fn jump_history(&self) -> Option<&tako_core::jump_history::JumpHistory> {
        None
    }
    fn jump_history_mut(&mut self) -> Option<&mut tako_core::jump_history::JumpHistory> {
        None
    }
    /// ロード時に構築済みの Markdown / PDF アウトライン。
    fn preview_outline(&self, _pane: PaneId) -> Option<PreviewOutline> {
        None
    }
    /// 1 始まりのアウトライン項目へジャンプする。
    fn navigate_preview_outline(
        &mut self,
        _pane: PaneId,
        _item: usize,
    ) -> Result<PreviewOutlineTarget, String> {
        Err(crate::HostRefusal::DefaultOutline.into())
    }
    /// PDF プレビュー内のリンク一覧（Issue #271）。
    fn preview_pdf_links(&self, _pane: PaneId) -> Option<tako_core::PdfLinks> {
        None
    }
    /// PDF プレビュー内のリンクをフォローする（Issue #271）。
    fn follow_preview_pdf_link(
        &mut self,
        _pane: PaneId,
        _index: usize,
    ) -> Result<serde_json::Value, String> {
        Err(crate::HostRefusal::DefaultPdfLink.into())
    }
    /// Markdown プレビュー内のリンク一覧（Issue #680）。md プレビューでなければ None。
    fn preview_md_links(&self, _pane: PaneId) -> Option<Vec<tako_core::MdLink>> {
        None
    }
    /// Markdown プレビュー内のリンクをフォローする（Issue #680。http / https のみ開く）。
    fn follow_preview_md_link(
        &mut self,
        _pane: PaneId,
        _index: usize,
    ) -> Result<serde_json::Value, String> {
        Err(crate::HostRefusal::DefaultMarkdownLink.into())
    }
    /// Markdown プレビューのコードブロック全文をクリップボードへ入れる（Issue #680）。
    /// `index` は出現順の 0 始まり（省略時は先頭）。UI のコピーボタンと同じ経路。
    fn copy_preview_code_block(
        &mut self,
        _pane: PaneId,
        _index: Option<usize>,
    ) -> Result<serde_json::Value, String> {
        Err(crate::HostRefusal::DefaultCodeBlockCopy.into())
    }
    /// 表示中ファイルのライブリロード設定（Issue #233）。
    fn preview_reload_enabled(&self) -> bool {
        true
    }
    /// ライブリロードの ON/OFF 切替。監視登録と永続化は実装側の責務。
    /// 既に ON のときの ON は監視の同期をやり直す（#3016。無かった親が戻った dir を付け直す口）
    fn set_preview_reload(&mut self, _enabled: bool) {}
    /// ライブリロードの監視の状態（#3016）。監視が効いているファイルの数と、
    /// 監視できていないファイル・理由の種類。OS 監視を持たないホストは空
    fn preview_watch_status(&self) -> tako_core::PreviewWatchStatus {
        tako_core::PreviewWatchStatus::default()
    }
    /// デコード済みプレビュー画像キャッシュの上限と現在使用量（Issue #258）。
    /// #2009: 実効上限・見えている / 見えていないぶん・ペインごとの持ち分も返す。
    fn preview_cache_stats(&self) -> tako_core::PreviewCacheStats {
        tako_core::PreviewCacheStats::idle(tako_core::PREVIEW_CACHE_DEFAULT_MB * 1024 * 1024)
    }
    /// キャッシュ上限を変更する。実体の LRU eviction と永続化は実装側の責務。
    fn set_preview_cache_budget(&mut self, _max_bytes: u64) {}
    /// プレビュー編集状態（editing, dirty）。編集セッション未開始なら (false, false)。
    fn preview_edit_state(&self, _pane: PaneId) -> Option<(bool, bool)> {
        None
    }
    /// 編集バッファの全文と版を `f` へ貸す（#2045。横断置換が開いているバッファを写す・戻す前に
    /// 中身を確かめる）。全文は保存したらファイルになる中身（`TextBuffer::file_text` = 先頭の BOM
    /// 込み。#3190）。編集セッションが無ければ `f` を呼ばずに `false`
    fn read_preview_buffer(&self, _pane: PaneId, _f: &mut dyn FnMut(&str, u64)) -> bool {
        false
    }
    /// 本文の器から見た可視範囲と、カーソル行がそこに入っているか（#1649）。
    ///
    /// 追従スクロールは内部挙動なので新しい操作は増えないが、**効いているかを
    /// GUI の外から確かめる**口がないと検証できない。カーソルの位置そのものは
    /// [`Self::preview_document`] の `cursor` が持つので、ここは器の側の事実だけ。
    /// 器の寸法を持たないホスト（テストのモック・ヘッドレス）は None のままでよい
    fn preview_viewport(&self, _pane: PaneId) -> Option<serde_json::Value> {
        None
    }
    /// 上限を超えて末尾を省略しているなら、その理由と値（#1660）。
    ///
    /// 省略した表示は編集できない（保存すると元ファイルの末尾を失う）。`tako edit` の応答は
    /// これを `limit` として載せるので、**なぜ編集できないかを CLI / MCP が同じ形で読める**。
    /// 形は `tako_core::preview_limit::Truncation::to_json`（`reason` / `bytes` か `lines` /
    /// `max_bytes` / `max_lines` / `message`）。上限内なら `None`
    fn preview_limit(&self, _pane: PaneId) -> Option<serde_json::Value> {
        None
    }
    /// 読み取り表示の構文の塗り（background）がまだ走っているか（#1916）。
    ///
    /// 開いた直後の本文は平文で、色は塗りが戻ってから付く。`tako edit` の応答は走っている間だけ
    /// `highlighting: true` を載せるので、**色が揃ったかを GUI の外から状態で待てる**
    /// （編集開始の全文の塗りは `document.highlight_pending` が同じ役）
    fn preview_highlighting(&self, _pane: PaneId) -> bool {
        false
    }
    /// いまの表示を塗った構文名（two-face の構文名。#1948）。
    ///
    /// `tako open` の結果と `tako edit` の応答が `syntax` として載せるので、**どの構文で
    /// 塗られたかを GUI の外から読める**（`file_type` は dispatch が言語の同定の正本から引く）。
    /// 塗りが戻る前は塗りと同じ解決をその場で引く。コード表示でなければ `None`
    fn preview_syntax(&self, _pane: PaneId) -> Option<String> {
        None
    }
    /// 編集モード切替。開始時のファイル読み込み・UTF-8 検査は実装側が core API で行う。
    fn set_preview_editing(&mut self, _pane: PaneId, _enabled: bool) -> Result<(), String> {
        Err(crate::HostRefusal::DefaultPreviewEdit.into())
    }
    /// 編集バッファの全文置換。
    fn apply_preview_text(&mut self, _pane: PaneId, _text: String) -> Result<(), String> {
        Err(crate::HostRefusal::DefaultPreviewEdit.into())
    }
    /// 行・桁で指定した範囲の置き換え（#1658）。
    ///
    /// 全文置換（[`Self::apply_preview_text`]）しか無かったので、1 行直すのに
    /// ファイル全体を IPC で送っていた。解けない指定・版違いは本文を触らずに失敗する
    fn edit_preview_range(
        &mut self,
        _pane: PaneId,
        _edit: &tako_core::text_edit::RangeEdit,
    ) -> Result<(), String> {
        Err(crate::HostRefusal::DefaultPreviewEdit.into())
    }
    /// ホバーの答えを GUI のその位置にカードとして出す（#1681。`tako lsp hover --show` /
    /// MCP `tako_lsp` の `show`）。`at` は問い合わせた位置（tako の座標 = 0 起点の行・行内の
    /// UTF-8 バイト）。出せたら `Ok(true)`、その行が描かれていない（画面の外）なら `Ok(false)`。
    /// GUI を持たない host は出さない（`Ok(false)`）
    fn show_lsp_hover(
        &mut self,
        _pane: PaneId,
        _at: tako_core::lsp::completion::At,
        _answer: &crate::lsp::HoverAnswer,
    ) -> Result<bool, String> {
        Ok(false)
    }
    /// 参照検索・呼び出し階層・型階層の結果の置き場（#1685。問い合わせたペインごとに 1 つ）。
    /// GUI が 1 つ持ち、右パネルの references ビューもこれを読む。持たない実装（セカンダリ等）は
    /// `None` で、`tako lsp references` は「使えない」と答える
    fn lsp_xref(&self) -> Option<&tako_core::lsp::xref::XrefStore> {
        None
    }
    /// 同上の書き込み口（結果を置く・ツリーを開閉する・消す）
    fn lsp_xref_mut(&mut self) -> Option<&mut tako_core::lsp::xref::XrefStore> {
        None
    }
    /// 行・桁で指定した**複数の範囲**を 1 回の操作として置き換える（#1682。補完の確定 =
    /// 本文 + 自動 import）。undo 1 回で全部戻る。編集モードでなければ始める（範囲編集と同じ）。
    /// 解けない指定・範囲の重なり・版違いは本文を触らずに失敗する
    /// （`tako_core::text_edit::TextBuffer::replace_position_ranges`）
    fn edit_preview_ranges(
        &mut self,
        _pane: PaneId,
        _edits: &[tako_core::text_edit::RangeEdit],
        _primary: usize,
        _expected_version: Option<u64>,
    ) -> Result<(), String> {
        Err(crate::HostRefusal::DefaultPreviewEdit.into())
    }
    /// 編集カーソルと選択の設定（#1658）。本文は変えない
    fn set_preview_cursor(
        &mut self,
        _pane: PaneId,
        _place: &tako_core::text_edit::CursorPlacement,
    ) -> Result<(), String> {
        Err(crate::HostRefusal::DefaultPreviewEdit.into())
    }
    /// 打鍵 1 つぶんの編集コマンド（#1652。単語・行・ページ単位の移動と削除）。
    ///
    /// GUI の打鍵が通るのと**同じ口**で、CLI `tako edit move` / `delete` と
    /// MCP `tako_preview_move` / `tako_preview_delete` がここを呼ぶ。
    /// `expected_version` が違えば何もせず失敗する
    fn run_preview_command(
        &mut self,
        _pane: PaneId,
        _command: tako_core::platform::editor_keys::EditorCommand,
        _expected_version: Option<u64>,
    ) -> Result<(), String> {
        Err(crate::HostRefusal::DefaultPreviewEdit.into())
    }
    /// 編集バッファの文書状態（#1658）。版・行数・カーソル・選択・undo 履歴。
    ///
    /// 編集系の応答はすべてこれを `document` として載せる
    /// （`dispatch::preview_edit_reply` の 1 実装）。編集セッションが無ければ `None`
    fn preview_document(&self, _pane: PaneId) -> Option<serde_json::Value> {
        None
    }
    /// 編集バッファを保存。外部変更検知を含む保存セマンティクスは core API が担う。
    ///
    /// `force`（#1659）なら外部変更があっても自分の変更で上書きする
    /// （`TextBuffer::save_overwrite`）。成功すれば外部変更の競合は解ける
    fn save_preview(&mut self, _pane: PaneId, _force: bool) -> Result<(), String> {
        Err(crate::HostRefusal::DefaultPreviewEdit.into())
    }
    /// 保存の UI の段（#3026。CLI / MCP の保存と実行の前の保存が background の段を通るときの入口）。
    ///
    /// ローカルの写しへ保存し（[`Self::save_preview`] の前半と同じ口・同じ断り）、SSH 先のファイルなら押し出す
    /// 本文と宛先を写して順番札を取った [`RemotePreviewPush`] を返す（**ssh / sftp は待たない**）。押し出しが
    /// 要らない（ローカルのファイル・#966 の A/B）なら `None` = 保存はここで済んだ。
    /// 既定は SSH 先のプレビューを持たない host（テストの host）= [`Self::save_preview`] のまま
    fn save_preview_place(
        &mut self,
        pane: PaneId,
        force: bool,
    ) -> Result<Option<RemotePreviewPush>, String> {
        self.save_preview(pane, force).map(|()| None)
    }
    /// 押し出しの着地（#3026。UI スレッド）。結果をペインへ反映する（同期の保存の後半と同じ = ヘッダの状態・
    /// 競合の帯・失敗の退避）。転送の間にペインが閉じられた・別のファイルへ差し替わったら反映せず
    /// [`PreviewPushLanding::Gone`]（失敗なら内容の退避だけは済ませる）
    fn land_preview_push(&mut self, pushed: &RemotePreviewPushed) -> PreviewPushLanding {
        PreviewPushLanding::Applied(
            pushed
                .result
                .as_ref()
                .map(|_| ())
                .map_err(RemotePreviewPushed::failure_message),
        )
    }
    /// 編集バッファをディスクの中身で読み直す（#1659。`TextBuffer::reload_from_disk`）。
    /// 成功すれば外部変更の競合は解ける。編集中の変更は undo 1 回で戻せる
    fn revert_preview(&mut self, _pane: PaneId) -> Result<(), String> {
        Err(crate::HostRefusal::DefaultPreviewEdit.into())
    }
    /// ディスク上のファイルと編集バッファの差分（#1659。`TextBuffer::disk_diff`）
    fn preview_disk_diff(&self, _pane: PaneId) -> Result<tako_core::DiskDiff, String> {
        Err(crate::HostRefusal::DefaultPreviewEdit.into())
    }
    /// 外部変更の競合（#1659）。競合していなければ `None`。
    ///
    /// 編集系の応答はこれを `conflict` として載せる（`dispatch::preview_edit_reply` の
    /// 1 実装）ので、**保存が通らない理由と、抜け方を CLI / MCP が同じ形で読める**
    fn preview_conflict(&self, _pane: PaneId) -> Option<PreviewConflict> {
        None
    }
    /// undo（#195）
    fn preview_undo(&mut self, _pane: PaneId) -> Result<bool, String> {
        Err(crate::HostRefusal::DefaultPreviewEdit.into())
    }
    /// redo（#195）
    fn preview_redo(&mut self, _pane: PaneId) -> Result<bool, String> {
        Err(crate::HostRefusal::DefaultPreviewEdit.into())
    }
    /// 自動保存の状態取得（#195）
    fn preview_autosave(&self, _pane: PaneId) -> Option<bool> {
        None
    }
    /// 自動保存の設定変更（#195）
    fn set_preview_autosave(&mut self, _pane: PaneId, _enabled: bool) -> Result<(), String> {
        Err(crate::HostRefusal::DefaultPreviewEdit.into())
    }
    /// 今の検索の条件（#1653）。検索したことが無いペインは `None`（= 既定）。
    /// `PreviewSearch` がクエリを省略したときに引き継ぐ条件の出どころ
    fn preview_search_options(&self, _pane: PaneId) -> Option<SearchOptions> {
        None
    }
    /// 検索クエリの設定とヒット取得（#195）。`options` は dispatch が
    /// [`SearchOptions::resolve`] で決めた条件（#1653）
    fn preview_search(
        &mut self,
        _pane: PaneId,
        _query: Option<String>,
        _options: SearchOptions,
        _direction: Option<&str>,
    ) -> Result<serde_json::Value, String> {
        Err(crate::HostRefusal::DefaultPreviewEdit.into())
    }
    /// 画面の検索欄を開く / 閉じる（#1873）。GUI の ⌘F・Escape と同じ口を通す
    /// （閲覧中の Markdown は閉じると描画へ戻る）。開けないプレビュー（PDF 等）は理由つきで断る
    fn set_preview_search_visible(&mut self, _pane: PaneId, _visible: bool) -> Result<(), String> {
        Err(crate::HostRefusal::DefaultPreviewEdit.into())
    }
    /// 画面の検索欄が開いているか（#1873）。プレビューペインでなければ `None`
    fn preview_search_visible(&self, _pane: PaneId) -> Option<bool> {
        None
    }
    /// 置換（#195）。`options` は省略した項目を既定で埋めた条件（#1653）
    fn preview_replace(
        &mut self,
        _pane: PaneId,
        _query: &str,
        _replacement: &str,
        _all: bool,
        _options: SearchOptions,
    ) -> Result<serde_json::Value, String> {
        Err(crate::HostRefusal::DefaultPreviewEdit.into())
    }
    /// プレビューペインのチェンジログビュー状態（Issue #338）。
    /// `(enabled, commits_json)` を返す。enabled=true ならチェンジログ表示中。
    fn preview_changelog_state(&self, _pane: PaneId) -> Option<bool> {
        None
    }
    /// チェンジログビューの ON/OFF 切替（`None` = 閉じる）。描画は実装側の責務。
    ///
    /// 履歴（`git rev-parse` / `git log`）は dispatch が上限つきで background で取ってから渡す
    /// （#2014）。実装はここで git を起こさない（UI スレッドで呼ばれる）
    fn set_preview_changelog(
        &mut self,
        _pane: PaneId,
        _history: Option<tako_core::git::FileHistory>,
    ) -> Result<(), String> {
        Err(crate::HostRefusal::DefaultChangelog.into())
    }
    /// チェンジログビューの 1 行（コミット）の展開の材料を写す（#2150）。`hash` は完全 / 短縮の
    /// どちらでもよい。実装はここで git を起こさない（UI スレッドで呼ばれる。キャッシュ済みの値だけ）
    fn changelog_diff_target(
        &self,
        _pane: PaneId,
        _hash: &str,
    ) -> Result<ChangelogDiffTarget, String> {
        Err(crate::HostRefusal::DefaultChangelog.into())
    }
    /// チェンジログビューの 1 行の diff を置く / 外す（`None` = 折りたたむ。`hash` は完全なハッシュ）。
    ///
    /// diff（`git diff` / `git diff-tree`）は dispatch が上限つきで background で取ってから渡す
    /// （#2150）。実装はここで git を起こさない（UI スレッドで呼ばれる）
    fn set_changelog_diff(
        &mut self,
        _pane: PaneId,
        _hash: &str,
        _hunks: Option<Vec<tako_core::DiffHunk>>,
    ) -> Result<(), String> {
        Err(crate::HostRefusal::DefaultChangelog.into())
    }
    /// タブ内の既存プレビューペイン（OpenFile の再利用先。VSCode のプレビュータブ相当）
    fn preview_pane_of_tab(&self, _tab: TabId) -> Option<PaneId> {
        None
    }
    /// 開いているファイル（プレビュー・編集中）の一覧（FR-3.32 / #1834）。
    ///
    /// ファイルの移動が**移す前に**読み、`tako_core::file_move::follows` で付け替え先を決める
    fn open_file_paths(&self) -> Vec<(PaneId, std::path::PathBuf)> {
        Vec::new()
    }
    /// ファイル・フォルダを移した**後**の後始末（FR-3.32 / #1834）。
    ///
    /// `follows` のペインを新しいパスへ付け替え（プレビュー・編集バッファ・言語サーバの文書）、
    /// ファイルツリーを読み直す。移動の口は dispatch の `FileOpKind::Move` 1 つで、
    /// GUI の D&D・CLI・MCP のどれから来てもここを 1 回だけ通る
    fn file_moved(
        &mut self,
        _from: &std::path::Path,
        _to: &std::path::Path,
        _follows: &[tako_core::file_move::Follow],
    ) {
    }
    /// ファイル・フォルダを写した**後**の後始末（FR-3.34 / #1860）。ファイルツリーで
    /// 貼り付け先のフォルダを開いて読み直す（2 秒のポーリングを待たずに写したものを見せる）。
    /// コピーの口は dispatch の `FileOpKind::Copy` / `Paste` で、GUI の ⌘V・CLI・MCP の
    /// どれから来ても写したもの 1 つにつき 1 回だけ通る
    fn file_copied(&mut self, _to: &std::path::Path) {}
    /// ファイルツリーのクリップボードの tako 側の中身（⌘C / ⌘X で置いたもの。#1860）。
    /// 切り取り（移動）は OS のクリップボードに印が無いので、ここにしか無い
    fn file_clipboard(&self) -> Option<tako_core::file_clipboard::FileClipboard> {
        None
    }
    fn set_file_clipboard(&mut self, _clip: Option<tako_core::file_clipboard::FileClipboard>) {}
    /// OS のクリップボードへファイルを書く（#1860）。返り値は書いた後の変更番号。
    ///
    /// **既定は書かない**（テストのホストがユーザーのクリップボードを上書きしない）。
    /// GUI だけが境界 B28（`platform::file_clipboard`）へ繋ぐ
    fn os_file_clipboard_write(
        &mut self,
        _paths: &[std::path::PathBuf],
        _cut: bool,
    ) -> Result<u64, String> {
        Err(crate::HostRefusal::DefaultNoOsClipboard.into())
    }
    /// OS のクリップボードのファイル（Finder / エクスプローラーでコピーしたもの。#1860）
    fn os_file_clipboard_read(&self) -> tako_core::file_clipboard::OsFiles {
        tako_core::file_clipboard::OsFiles::default()
    }
    /// 変更番号が `stamp` のまま（tako が書いたまま）なら OS のクリップボードを空にする（#1860。
    /// 切り取りを貼り終えた後に、もう無い場所を指すファイルを残さない）
    fn os_file_clipboard_clear_if(&mut self, _stamp: u64) {}
    /// 動画プレイヤーの操作（"play" / "pause" / "toggle" / "mute" / "unmute" /
    /// "toggle_mute" / "loop_on" / "loop_off" / "toggle_loop"）。
    /// 戻り値は現在の state（"playing" / "paused"）
    fn video_playback(&mut self, _pane: PaneId, _action: &str) -> Result<String, String> {
        Err(crate::HostRefusal::DefaultVideo.into())
    }
    /// 動画のシーク（秒）。戻り値は実際のシーク先の秒数
    fn video_seek(&mut self, _pane: PaneId, _seconds: f64) -> Result<f64, String> {
        Err(crate::HostRefusal::DefaultVideo.into())
    }
    /// 動画の音量設定（0.0〜1.0）。戻り値は設定後の音量
    fn video_volume(&mut self, _pane: PaneId, _volume: f64) -> Result<f64, String> {
        Err(crate::HostRefusal::DefaultVideo.into())
    }
    /// 動画プレイヤーの現在状態（UI のつまみ・時刻表示と同じ値。#484）
    fn video_status(&self, _pane: PaneId) -> Result<VideoStatus, String> {
        Err(crate::HostRefusal::DefaultVideo.into())
    }
}

/// 動画プレイヤーの現在状態。UI のシークバー・時刻表示が使う値をそのまま返す
/// （CLI / MCP と UI の一致を検証・観測できるようにするため。#484）
#[derive(Debug, Clone, PartialEq)]
pub struct VideoStatus {
    /// 再生位置（秒）
    pub position: f64,
    /// 総尺（秒。取得できない場合は 0.0）
    pub duration: f64,
    /// "playing" / "paused"
    pub state: &'static str,
    /// 再生速度
    pub rate: f32,
    /// 音量（0.0〜1.0）
    pub volume: f32,
    pub muted: bool,
    pub looping: bool,
    /// 末尾に到達して停止しているか
    pub ended: bool,
}

// ---------------------------------------------------------------------------
// WebViewHost — Web ビュー wry/WKWebView（9 メソッド）
// ---------------------------------------------------------------------------

pub trait WebViewHost {
    /// ペインに Web ビューが付いているか（#1946。退避ペインの器の判定に使う。
    /// Web ビューを持たない実装の既定は false）
    fn pane_has_webview(&self, _pane: PaneId) -> bool {
        false
    }
    /// Web ビューを生成してペインへ表示する（FR-3.8 / #155）。UI 層で wry WebView を
    /// 生成する。失敗時は Err を返し、呼び出し元がペインを巻き戻す。
    /// 成功時は `{ "id": u64, "pane": u64, "url": String }` を返す
    fn web_open(&mut self, _pane: PaneId, _url: &str) -> Result<Value, String> {
        Err(crate::HostRefusal::DefaultWebView.into())
    }
    /// dock 退避中の Web ビュー `id` をペインへ表示する（FR-3.8 / #155）
    fn web_show(&mut self, _pane: PaneId, _id: u64) -> Result<Value, String> {
        Err(crate::HostRefusal::DefaultWebView.into())
    }
    /// Web ビューの一覧（表示中 + dock 退避中）
    fn web_list(&self) -> Value {
        serde_json::json!([])
    }
    /// Web ビュー操作の対象解決。`id` 優先 → `pane`（表示中のもの）→ 省略時は
    /// 表示中が 1 つだけならそれ。戻り値は (id, 表示中ペイン)
    fn web_target(
        &self,
        _id: Option<u64>,
        _pane: Option<u64>,
    ) -> Result<(u64, Option<PaneId>), String> {
        Err(crate::HostRefusal::DefaultWebView.into())
    }
    /// Web ビュー `id` を完全に破棄する。表示中だった場合はそのペイン ID を返す
    /// （ペイン自体の close は呼び出し元 = dispatch の責務）
    fn web_destroy(&mut self, _id: u64) -> Option<PaneId> {
        None
    }
    /// ナビゲーション（`to` = "back" / "forward" / "reload" / URL）
    fn web_navigate(&mut self, _id: u64, _to: &str) -> Result<Value, String> {
        Err(crate::HostRefusal::DefaultWebView.into())
    }
    /// JS の非同期評価を発行し token を返す（結果は `web_eval_result` で回収）
    fn web_eval(&mut self, _id: u64, _js: &str) -> Result<Value, String> {
        Err(crate::HostRefusal::DefaultWebView.into())
    }
    /// eval 結果の回収。未完なら `{ "pending": true }`
    fn web_eval_result(&mut self, _id: u64, _token: u64) -> Result<Value, String> {
        Err(crate::HostRefusal::DefaultWebView.into())
    }
    /// URL・タイトル・読み込み状態を返す
    fn web_read(&self, _id: u64) -> Result<Value, String> {
        Err(crate::HostRefusal::DefaultWebView.into())
    }
}

// ---------------------------------------------------------------------------
// RemoteHost — リモートアクセス API（6 メソッド）
// ---------------------------------------------------------------------------

/// `remote_start` の本体を UI スレッドの外で走らせる 1 回きりの仕事（#1555）
pub type RemoteStartJob = Box<dyn FnOnce() -> Result<Value, String> + Send>;

/// `remote_stop` の本体を UI スレッドの外で走らせる 1 回きりの仕事（#2630）
pub type RemoteStopJob = Box<dyn FnOnce() -> Result<Value, String> + Send>;

/// `remote_status` の本体を UI スレッドの外で走らせる 1 回きりの仕事（#2630）
pub type RemoteStatusJob = Box<dyn FnOnce() -> Value + Send>;

pub trait RemoteHost {
    /// リモートアクセス API サーバーを起動する。成功時は状態 JSON を返す。
    /// transport は Tailscale Serve のみ。未セットアップなら不足項目を列挙して拒否する（#282）
    fn remote_start(&mut self) -> Result<Value, String> {
        Err(crate::HostRefusal::DefaultRemoteApi.into())
    }
    /// `remote_start` と同じ起動を background で走らせるための仕事（#1555）。
    ///
    /// daemon の起動は子の起動情報を最長 30 秒待ち、しかも子は起動の途中で GUI の IPC へ
    /// 問い合わせる（`AppConnection::new` の probe）。UI スレッドで待つと互いに待ち合い、
    /// 子の読み取りの上限（10 秒）まで GUI が止まる。IPC の受け口と設定画面のボタンは
    /// `prepare_offload` でこれを background へ出す。`None`（既定）= 背景へ出さず同期の腕
    /// （`remote_start`）で答える（daemon を起こさない host に起こす道を作らない）
    fn remote_start_job(&self) -> Option<RemoteStartJob> {
        None
    }
    /// リモートアクセス API サーバーを停止する
    fn remote_stop(&mut self) -> Result<Value, String> {
        Err(crate::HostRefusal::DefaultRemoteApiNotRunning.into())
    }
    /// `remote_stop` と同じ停止を background で走らせるための仕事（#2630）。
    ///
    /// 停止は daemon が畳み終わる（serve の解除を含む）のを最長数秒待ち、止まった後に
    /// 状態（[`Self::remote_status`] と同じ調べ）を読み直す。UI スレッドで待つとその間 GUI が
    /// 止まる（本番の `dispatch:RemoteStop` 247〜349ms）。IPC の受け口と設定画面の「停止」は
    /// `prepare_offload` でこれを background へ出す。`None`（既定）= 同期の腕（`remote_stop`）で答える
    fn remote_stop_job(&self) -> Option<RemoteStopJob> {
        None
    }
    /// リモートアクセス API サーバーの状態を返す
    fn remote_status(&self) -> Value {
        serde_json::json!({ "running": false })
    }
    /// `remote_status` と同じ照会を background で走らせるための仕事（#2630）。
    ///
    /// daemon の稼働中の状態は 2 系統の同居の調査で tailscale の CLI を最大 3 本起こす
    /// （1 本の上限 10 秒）。IPC の受け口と設定画面のリモートタブの読み直しは `prepare_offload` で
    /// これを background へ出す。`None`（既定）= 同期の腕（`remote_status`）で答える
    fn remote_status_job(&self) -> Option<RemoteStatusJob> {
        None
    }
}

// ---------------------------------------------------------------------------
// SystemHost — 更新 / 診断 / ペインログ（11 メソッド）
// ---------------------------------------------------------------------------

/// `tako update`（status / check）の本体を UI スレッドの外で走らせる 1 回きりの仕事（#3018）
pub type UpdateQueryJob = Box<dyn FnOnce() -> Value + Send>;

/// `tako update` の適用系の種類（#3023。`action` = apply / apply-zip / repair）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateApplyKind {
    /// 配布系統に任せる更新（`apply`）
    Apply,
    /// zip で強制的に差し替える更新（`apply-zip`。macOS）
    ApplyZip,
    /// broken-brew の修復（`repair`）
    Repair,
}

impl UpdateApplyKind {
    /// `action` の字面から（適用系でなければ `None`）
    pub fn of(action: &str) -> Option<Self> {
        match action {
            "apply" => Some(Self::Apply),
            "apply-zip" => Some(Self::ApplyZip),
            "repair" => Some(Self::Repair),
            _ => None,
        }
    }
}

/// `tako update` の適用系の本体（確認・判別・ダウンロードと展開・brew）を UI スレッドの外で走らせる
/// 1 回きりの仕事（#3023）
pub type UpdateApplyJob = Box<dyn FnOnce() -> UpdateApplied + Send>;

/// 適用の仕事の答え（#3023）
pub enum UpdateApplied {
    /// そのまま応答する（済んだ・断った。`Err` は利用者へ返す文 = 表示言語）
    Done(Result<Value, String>),
    /// UI スレッドの着地が要る（Windows の `apply` = インストーラーへの引き渡し。layout の保存と書き手の
    /// flush・インストーラーの起動・終了の予約は GUI の状態を書き換える）。着地は
    /// [`SystemHost::update_hand_over`]
    HandOver(UpdateHandOver),
}

/// 着地へ運ぶもの（#3023）
pub struct UpdateHandOver {
    /// 着地の前までに組んだ応答（着地が `installer_started` ほかを足す）
    pub reply: Value,
    /// 着地で使う中身（仕事を渡した host だけが読む = tako-app の検査済みインストーラーと、適用を 1 本ずつに
    /// する札）。tako-control は中身を知らない
    pub payload: Box<dyn std::any::Any + Send>,
}

pub trait SystemHost {
    /// セカンダリモード（Issue #113: 多重起動の後発。復元・layout 書き込み・persist 切替が
    /// 無効化されている）か。診断用に `tako persist` / MCP の応答へ含める
    fn is_secondary(&self) -> bool {
        false
    }
    /// 起動時のレイアウト復元結果（人間可読の 1 行。Issue #30 の診断用）。
    /// 復元を試みていない実装（テストホスト等）では None
    fn persist_restore_report(&self) -> Option<String> {
        None
    }
    /// 起動時の復元で、器（tmux セッション）が無いので刈り込んだペイン（#1858）。
    /// 判断の正本は `crate::layout_reconcile::prune_dead_backends`
    fn persist_restore_pruned(&self) -> Vec<crate::layout_reconcile::PrunedPane> {
        Vec::new()
    }
    /// 復元の直後の全滅ガードの状態（#641。窓・救済の行・連続の記録・退避先）。
    /// 正本は `crate::restore_guard::Window::to_json`。復元しない実装（テストホスト等）では null
    fn restore_guard_status(&self) -> Value {
        Value::Null
    }
    /// 起動時に orphan 自動復帰した tmux セッション数（Issue #191）
    fn recovered_sessions_count(&self) -> usize {
        0
    }
    /// `save_layout` の内訳（#1425）。変化検出キーで capture / 直列化を省けているかを
    /// AI / CLI から確かめられるようにする（設計原則 5「AI フルコントロール」）
    fn layout_save_stats(&self) -> crate::layout::SaveStats {
        crate::layout::SaveStats::default()
    }
    /// orphan 復元で旧 pane ID から新 pane ID を解決する（#210）。
    /// 既存 claude CLI が旧 TAKO_PANE_ID で MCP を呼んだとき、caller_pane を新 ID に変換する
    fn resolve_stale_pane(&self, _stale: PaneId) -> Option<PaneId> {
        None
    }
    /// バックエンド tmux セッション名の事前予約（Issue #112）。
    /// attach は非同期（pending_attach）のため、dispatch 時点では `backend_session` が
    /// まだ無い。spawn 応答の `tmux_session` とカタログの pending 記録のために、
    /// GUI は spawn_session と同じ採番でここで先に確定させる（persist OFF / tmux 不在は None）
    fn reserve_backend_session(&mut self, _pane: PaneId) -> Option<String> {
        None
    }
    /// アプリ内更新の診断情報（Issue #36）。配布系統・バージョン・重複 CLI を JSON で返す
    fn update_status(&self) -> Value {
        serde_json::json!({
            "current_version": "unknown",
            "current_channel": "stable",
            "install_method": "zip",
            "duplicate_cli": [],
        })
    }
    /// `update_status` と同じ照会を background で走らせるための仕事（#3018）。
    ///
    /// 配布系統の判別は Caskroom の外の install なら `brew --version` / `brew list --cask` を起こして待つ。
    /// UI スレッドで待つとその間 GUI が止まる（本番の `dispatch:Update` 581〜903ms）。IPC の受け口は
    /// `prepare_offload` でこれを background へ出す。`None`（既定）= 同期の腕（`update_status`）で答える
    fn update_status_job(&self) -> Option<UpdateQueryJob> {
        None
    }
    /// 更新チェック（#403）。channel で指定したチャンネルの最新版の有無を返す。
    /// None なら全チャンネル同時チェック
    fn update_check(&self, _channel: Option<&str>) -> Value {
        serde_json::json!({ "available": false })
    }
    /// `update_check` と同じ照会を background で走らせるための仕事（#3018）。
    ///
    /// `gh auth token` と GitHub API の GET を待つ。扱いは [`Self::update_status_job`] と同じ
    /// （`None` = 同期の腕 `update_check` で答える）
    fn update_check_job(&self, _channel: Option<&str>) -> Option<UpdateQueryJob> {
        None
    }
    /// 更新の実行（#403）。channel で対象チャンネルを指定（既定 stable）。
    /// UI 層は更新完了後に自動再起動する（dispatch は再起動しない）
    fn update_apply(&mut self, _channel: Option<&str>) -> Result<Value, String> {
        Err(crate::HostRefusal::DefaultUpdate.into())
    }
    /// zip 強制更新（#50）。brew 失敗時のフォールバック。配布系統を問わず zip で更新する
    fn update_apply_zip(&mut self, _channel: Option<&str>) -> Result<Value, String> {
        Err(crate::HostRefusal::DefaultUpdate.into())
    }
    /// broken-brew の修復（#50）。`brew install --cask --force` で台帳を再締結する
    fn update_repair(&mut self) -> Result<Value, String> {
        Err(crate::HostRefusal::DefaultRepair.into())
    }
    /// `update_apply` / `update_apply_zip` / `update_repair` と同じ本体を background で走らせるための仕事（#3023）。
    ///
    /// 適用系は更新の確認（`gh auth token` + GitHub API）・配布系統の判別（brew の子 2 本）・適用の本体
    /// （配布物のダウンロードと展開・`brew upgrade` / `brew install --force`）を待つ。UI スレッドで待つと、
    /// その間 GUI の画面とすべての IPC が止まる。IPC の受け口は `prepare_offload` でこれを background へ出す。
    /// `None`（既定）= 同期の腕（`update_apply` ほか）で答える
    fn update_apply_job(
        &self,
        _kind: UpdateApplyKind,
        _channel: Option<&str>,
    ) -> Option<UpdateApplyJob> {
        None
    }
    /// 適用の仕事の UI スレッドの着地（#3023。[`UpdateApplied::HandOver`] を返した host だけが呼ばれる）。
    /// 既定は組んだ応答をそのまま返す（着地の要る仕事を渡さない host）
    fn update_hand_over(&mut self, hand_over: UpdateHandOver) -> Result<Value, String> {
        Ok(hand_over.reply)
    }
    /// アップデート専用画面を開く（Issue #616）
    fn open_update_window(&mut self) {}
    /// アップデート専用画面が開いているか（Issue #616）
    fn update_window_open(&self) -> bool {
        false
    }
    /// 上部通知カードの状態（Issue #616）。`key` は案内中バージョンの一意キーで、
    /// 「同じバージョンでは再表示しない」の永続化に使う
    fn update_card_status(&self) -> Value {
        serde_json::json!({
            "visible": false,
            "key": Value::Null,
            "dismissed_key": Value::Null,
        })
    }
    /// 通知カードを閉じた / 出し直した（永続化は dispatch 側の責務。Issue #616）
    fn set_update_card_dismissed(&mut self, _dismissed: bool) {}
    /// ペインログの現在設定（Issue #112 B）。GUI はライブの PaneLogManager から返す
    fn pane_log_config(&self) -> tako_core::pane_log::PaneLogConfig {
        crate::settings::load().pane_log_config()
    }
    /// ペインログ設定の反映（`tako logs set`）。GUI はライブの PaneLogManager へ適用する
    fn apply_pane_log_config(&mut self, _config: tako_core::pane_log::PaneLogConfig) {}
    /// 言語サーバの束ね（#1678）。GUI が 1 つ持つ実体を返す。持たない実装
    /// （テストの host・セカンダリ等）は `None` で、`tako lsp` は「使えない」と答える
    fn lsp(&self) -> Option<&crate::lsp::LspManager> {
        None
    }
    /// 編集セッションを持つプレビューペインと、言語サーバとのつながり（#1679）。
    /// `tako lsp diagnostics` がペインから文書の URI を引く。持たない実装は空
    fn lsp_documents(&self) -> Vec<crate::lsp::LspDocument> {
        Vec::new()
    }
    /// 保存時整形（FR-3.33 / #1683）の今の値。**既定 false**（GUI は settings.json の
    /// `lsp_format_on_save` を起動時に読んだ値を持つ）
    fn lsp_format_on_save(&self) -> bool {
        false
    }
    /// 保存時整形の切替（`tako lsp format-on-save on|off`・設定画面）。永続化は実装側の責務
    fn set_lsp_format_on_save(&mut self, _enabled: bool) -> Result<(), String> {
        Err(crate::HostRefusal::DefaultFormatOnSave.into())
    }
    /// 括弧の自動閉じの設定（#1759）の今の値。**既定 true**（GUI は settings.json の
    /// `editor_auto_close` を起動時に読んだ値を持ち、編集を始めるバッファへ渡す）
    fn editor_auto_close(&self) -> bool {
        true
    }
    /// 括弧の自動閉じの切替（`tako edit auto-close on|off`・設定画面）。開いている編集バッファへの
    /// 反映と settings.json への永続化は実装側の責務
    fn set_editor_auto_close(&mut self, _enabled: bool) -> Result<(), String> {
        Err(crate::HostRefusal::DefaultAutoClose.into())
    }
    /// tako mod（FR-2.42 / #1879）の状態。GUI のメモリだけに置く（永続化しない）。
    /// `None` = mod を扱わない（2 つ目のインスタンス・テストのホスト）
    fn claude_mod(&self) -> Option<&tako_core::claude_mod::ModHub> {
        None
    }
    /// 同上の書き込み口（報告の受け取り）
    fn claude_mod_mut(&mut self) -> Option<&mut tako_core::claude_mod::ModHub> {
        None
    }
    /// 設定 `claude_mod` の切替（`tako mod on|off`）。settings.json への永続化は実装側の責務
    fn set_claude_mod_enabled(&mut self, _enabled: bool) -> Result<(), String> {
        Err(crate::HostRefusal::DefaultNoMod.into())
    }
    /// 定型の UI 設定 ui.json の置き場（#1960）。既定は `<data_dir>/claude-mod/ui.json`
    /// （CLI のローカル処理と同じ場所）。テストのホストは自分の一時ファイルを返す
    /// （同じプロセスの並行テストが 1 つの ui.json を取り合わない）
    fn claude_mod_ui_path(&self) -> Option<std::path::PathBuf> {
        tako_core::claude_mod_ui::ui_path()
    }
    /// #749 の自動ハンドオフの tick がこのペインで最後に見た ctx%（取得元つき。#1880）。
    /// `orchestrator self` の `auto_handoff_tick` に載る。tick が見ていないペインは null
    fn handoff_tick_ctx(&self, _pane: PaneId) -> serde_json::Value {
        serde_json::Value::Null
    }
    /// チャットヘッダ（#702）の残量バーが使っている ctx%（ペイン ID → 取得元つき。#1880）。
    /// `tako ui-mode` の `chat_header` に載る。チャット表示でないペインは載らない
    fn chat_header_ctx(&self) -> serde_json::Map<String, serde_json::Value> {
        serde_json::Map::new()
    }
    /// ライブペインの現行ログファイル（Issue #112 B。クローズ済みペインは
    /// `pane_log::latest_for_pane` のファイル名検索にフォールバックする）
    fn pane_log_file(&self, _pane: PaneId) -> Option<std::path::PathBuf> {
        None
    }
}

// ---------------------------------------------------------------------------
// ControlHost — 全サブトレイトを合成するスーパートレイト
// ---------------------------------------------------------------------------

/// dispatch がドメイン状態へ触るためのホスト。UI 層（tako-app）とテストが実装する。
/// 個別の責務は上記サブトレイトに定義されており、ControlHost はそれらの合成。
/// `dyn ControlHost` として dispatch に渡される（シグネチャ不変）
pub trait ControlHost:
    WorkspaceHost
    + SessionHost
    + TmuxHost
    + UiStateHost
    + PreviewHost
    + WebViewHost
    + RemoteHost
    + SystemHost
{
}

/// 全サブトレイトを実装した型は自動的に ControlHost になる
impl<
        T: WorkspaceHost
            + SessionHost
            + TmuxHost
            + UiStateHost
            + PreviewHost
            + WebViewHost
            + RemoteHost
            + SystemHost,
    > ControlHost for T
{
}

/// サーバー（ソケット）単位の回収の既定の本体（#1192）。自分の backend ソケットと
/// 生きている別 tako-app を除外して判定する。器への問い合わせと kill を含むので
/// **UI スレッドで待たない**（#1989。IPC 経由は [`TmuxCleanupJob::Servers`] で background へ）
pub fn cleanup_tmux_servers_default(apply: bool) -> tako_core::tmux_cleanup::ServerCleanupOutcome {
    tako_core::tmux_cleanup::cleanup_servers(
        &tako_core::tmux_backend::socket_name(),
        &tako_core::tmux_cleanup::live_peers(),
        apply,
    )
}

/// 1 つのサーバーの中の orphan セッションの回収の計画（#1989。UI スレッドで集める材料）
#[derive(Debug, Clone)]
pub struct OrphanCleanupPlan {
    /// 対象のソケット
    pub target: String,
    /// 消してはいけないセッション（workspace の器・退避ペインの器・表示中の取り込みビュー）
    pub protected: std::collections::HashSet<String>,
    /// これより最近に動いたセッションは対象外（起動時の猶予。明示の回収は `None`）
    pub min_idle_secs: Option<u64>,
    /// 「閉じたのに残っている器」の印の置き場（#3109。自分の backend のサーバーを回収するときだけ。
    /// A/B の旧腕・セカンダリは `None`）。印の器には猶予を当てず、回収の後で印を片付ける。
    /// 置き場を読むのは [`Self::run`]（background）で、計画（UI スレッド）では読まない
    pub closed_kills: Option<crate::close_kill::PendingKills>,
    /// 印の器だけを回収する（#3109）。起動時の回収が別の tako-app の存在で見送られたが、対象のサーバーを
    /// 共有する相手はいないとき（`tako_core::tmux_cleanup::closed_only_when_blocked`）に、見送りの理由を
    /// 持って `Some`。報告の `skipped` にもこの理由が残る（印の無い器は見送ったまま）
    pub closed_only: Option<tako_core::tmux_cleanup::CleanupSkip>,
}

impl OrphanCleanupPlan {
    /// 回収の本体（器への問い合わせと kill）。**UI スレッドで呼ばないこと**
    pub fn run(self) -> tako_core::tmux_cleanup::CleanupReport {
        let closed = self
            .closed_kills
            .as_ref()
            .map(|store| store.names_for(&self.target))
            .unwrap_or_default();
        let sweep = tako_core::tmux_backend::cleanup_orphans_with(
            &self.target,
            &self.protected,
            self.min_idle_secs,
            &closed,
            self.closed_only.is_some(),
            tako_core::tmux_cleanup::legacy_1188(),
        );
        let mut report = tako_core::tmux_cleanup::CleanupReport::from_sweep(&self.target, &sweep);
        report.skipped = self.closed_only;
        if let Some(store) = &self.closed_kills {
            report.closed_notes =
                crate::close_kill::reconcile(store, &self.target, &self.protected, &sweep);
        }
        report
    }
}

/// background で走らせる tmux の回収（#1989。[`ControlHost::tmux_cleanup_job`] が作る）
#[derive(Debug, Clone)]
pub enum TmuxCleanupJob {
    /// 1 つのサーバーの中の orphan。`Err` = 判定の前に見送った（理由つきの報告）
    Orphans(Result<OrphanCleanupPlan, tako_core::tmux_cleanup::CleanupReport>),
    /// サーバー（ソケット）単位（[`cleanup_tmux_servers_default`]）
    Servers { apply: bool },
}
