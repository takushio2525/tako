//! remote 系（会話の末尾・端末の登録・daemon の admin API・スクロールバック・リモートのセットアップ）の
//! 断り（#2365）。
//!
//! dispatch の `tako_remote_messages` / `tako_remote_devices` / `tako_remote_scrollback` /
//! `tako_remote_setup` と CLI の `tako remote messages / devices / scrollback / setup`（手元の処理）は、以前は
//! `transcript` / `remote` / `remote_auth` / `remote_setup` / `tailscale` の `Err(String)`（日本語の固定文）を
//! そのまま載せていたので、英語表示でも理由だけ日本語で返った。日英の対は [`RemoteRefusal::text_in`] の
//! (バリアント, 言語) の網羅 match の 1 か所に置く（形は [`crate::SessionRefusal`] と同じ）。
//! 日本語は #2365 より前の固定文とバイト一致（`tests/issue1762_dispatch_error_lang.rs` が突き合わせる）。
//!
//! daemon を起こしている途中（#2608 の印が効いている間）の明示の start / stop の断り
//! （`DaemonStarting` / `DaemonStartingStop`。#2613）もここに置く。
//! 隔離中（`TAKO_ISOLATED`）に本物の tailscale の serve を張らなかった断り（`IsolatedServe`。#2619）と、
//! 対話の setup が Tailscale を導入しなかった断り（`IsolatedInstall`。#2624）も同じ形。
//!
//! daemon の起動と停止の断り（既に起動中・旧版を止められない・pid の正体を確かめられない・終わらない ほか。
//! #2365 の続き）もここに置く。`remote::spawn_daemon` / `daemon_stop` / `daemon_force_stop` はこの型を返し、
//! 利用者へ返す口（CLI の stderr・MCP の応答・設定画面とリモートカードの表示）は表示言語で文にする。
//! GUI 起動時の自動復帰が残す記録（persist.log と `last_autostart.detail`）は日本語（[`RemoteRefusal::into_ja`]）。
//! 停止要求が daemon に通らなかった理由は [`ShutdownReject`]、子の `tako remote serve` が起動の前に断った
//! 理由（Tailscale の不足項目・serve の取り合い・到達手段・待ち受け・state ファイル）は [`ServeRefusal`]
//! （子が印つきの 1 行で親へ渡す）。それ以外の子の stderr の文（tailscale の CLI の失敗ほか）と OS の終了要求の
//! 失敗の文は手を加えずに載せる。
//!
//! # 口
//!
//! dispatch と CLI だけが呼ぶ口（`remote::devices_*` / `admin_request` / `scrollback*` /
//! `remote_setup::run_noninteractive`）はこの型を返す。対話のウィザードや起動時の断りも使う口
//! （`transcript::read_messages` / `DeviceRegistry::open` / `revoke` / `set_role` /
//! `remote_setup::decide_variant` / `tailscale::save_variant`）は `String` を返す従来の形を残し、文は
//! **日本語のまま**（起動時の断り・日本語の対話）。dispatch と CLI は型の口（`*_typed`）を通す。
//!
//! daemon の HTTP API（PWA と管理 API）が返す本文の `error` も、この型を daemon の表示言語で文にして
//! 載せる（#2365 の続き。以前は handler 群が日本語の固定文を直に書いていた）。daemon の表示言語は
//! 起動した時点で設定から決まり（#1077）、`tako lang` を切り替えても起こし直すまで前の言語のまま。
//! PWA は `error` を表示に使うだけで、分岐はステータスコードと `kind` / `paste_guard` で行う
//! （日本語の字面に依らない）。daemon の中で型の口（`*_typed`）を呼び、`to_string()` で文にする。
//! 他の受け口（`remote_files` / `remote_tasks` / `remote_cards` / `remote_ssh`）の断りと、本文に載る注記
//! （`can_ssh.note` / `poll`）も同じ形。日英の対を前から持っていたファイル API の `Denial` と tako-core の
//! `ShortcutError` は、その対をそのまま [`RemoteRefusal::FileDenied`] / [`RemoteRefusal::ShortcutRejected`] が
//! 引く。本文の `error_en`（ファイル API・人がやること・コマンドカードの 405 ほか）は従来どおり英語の文で、
//! 中に入る理由（app / リモート側の文・固定の理由）は `error` と同じ表示言語の文のまま入る
//! （日本語表示は本文全体が修正前とバイト一致）。
//!
//! daemon の admin API の断り（端末が登録されていない・昇格は画面からだけ）は、本文の `error` に加えて
//! `kind` を返し、頼んだ側（[`crate::remote::admin_request`]）が `kind` から呼び手の表示言語で
//! 組み直す（daemon と呼び手の表示言語が違ってもそろう）。`kind` の無い本文（旧版の daemon・それ以外の
//! 断り）は `error` を手を加えずに載せる。
//!
//! OS / serde / tmux のエラー文は言語に依らずそのまま載せる。「見つからない」系は英語にも ` not found` を
//! 含め、[`crate::DispatchError::says_not_found`] の当たり方を日英でそろえる。

use tako_core::backend::BackendError;
use tako_core::i18n::Lang;
use tako_core::load_issue::JsonReason;

use crate::DispatchError;

/// daemon の admin API が「登録されていない端末」で断ったときの `kind`（本文の `device_id` と組で返す）
pub const KIND_DEVICE_NOT_REGISTERED: &str = "device_not_registered";

/// serve 経由を名乗る接続を接続元検証（#841）で断ったときの `kind`（本文の `code` = 理由コードと組で返す）。
/// 起動時の自己疎通（#1038）がこれで「届いているが接続元検証で断られている」を見分ける（#2786）
pub const KIND_PEER_UNVERIFIED: &str = "peer_unverified";

/// remote 系の断り。`error` は OS / serde のエラー文（言語に依らずそのまま載せる）、
/// ID・パス・名前は表記のまま埋める
#[derive(Debug, Clone, PartialEq)]
pub enum RemoteRefusal {
    // ---- 会話の末尾（remote messages） ----
    /// 会話 ID の形が不正（パストラバーサル対策で弾いた）
    SessionIdInvalid,
    /// その会話の記録（transcript）が無い
    TranscriptNotFound(String),
    /// 記録を開けない
    TranscriptOpen(String),

    // ---- 端末の登録（devices.json） ----
    /// devices.json を読めない
    DevicesRead(String),
    /// devices.json を JSON として解釈できない（`path` はそのファイル）
    DevicesParse { path: String, reason: JsonReason },
    /// devices.json の中身を組めない（serde のエラー文）
    DevicesBuild(String),
    /// devices.json を書けない
    DevicesWrite(String),
    /// その ID の端末は登録されていない
    DeviceNotRegistered(String),
    /// role の値が不正
    RoleInvalid(String),
    /// 権限を上げる操作は tako の画面からだけ（CLI / MCP / スマホは降格と削除だけ。#1452）
    UpgradeRequiresGui,

    // ---- daemon の admin API ----
    /// リモートサーバー（daemon）が動いていない
    DaemonNotRunning,
    /// daemon の待ち受け先を記録から引けない
    DaemonEndpointUnknown,
    /// 管理トークンを読めない
    AdminTokenRead(String),
    /// daemon と通信できない（`endpoint` は待ち受け先の表記）
    DaemonUnreachable { endpoint: String, error: String },
    /// daemon の応答にヘッダの終わりが無い
    DaemonResponseNoHeader,
    /// daemon の応答にステータス行が無い
    DaemonResponseNoStatus,
    /// daemon の応答の本文を JSON として読めない（serde のエラー文）
    DaemonResponseParse(String),
    /// daemon が 2xx 以外で断った
    DaemonError { status: u16, message: DaemonMessage },

    // ---- スクロールバック ----
    /// 対象指定（ペイン ID / セッション名）が空
    ScrollbackTargetEmpty,
    /// 対象指定からセッション名を取り出せない（`:0.1` のような形）
    ScrollbackTargetNoSession(String),
    /// 器のセッションの履歴を読めない
    ScrollbackUnreadable {
        session: String,
        cause: ScrollbackCause,
    },
    /// ペインの器のセッションを解決できない（CLI の手元の処理 = 稼働中の tako-app へ問い合わせる経路）
    ScrollbackPaneUnresolved(u64),
    /// #972 の A/B（`TAKO_972_LEGACY=1` = 修正前の再現）の断り。修正前の文をそのまま載せる
    ScrollbackLegacy(String),

    // ---- リモートのセットアップ ----
    /// MCP / dispatch へ渡した answers の形が違う（serde のエラー文）
    SetupAnswersInvalid(String),
    /// CLI の `--answers` の JSON を読めない（serde のエラー文）
    SetupAnswersJsonInvalid(String),
    /// Tailscale の系統の指定が不正
    TailscaleVariantInvalid(String),
    /// 自動判定が選んだ系統の名前を解決できない
    TailscaleVariantUnresolved(String),
    /// 系統の選択を保存する置き場（state ディレクトリ）を解決できない
    VariantStateDirUnresolved,
    /// 系統の選択を保存する置き場を作れない
    VariantStateDirCreate(String),
    /// 系統の選択を書けない
    VariantSave(String),
    /// MagicDNS 名を取れない
    MagicDnsMissing,

    // ---- daemon を起こしている途中（#2608 の印が効いている。#2613） ----
    /// 起こしている途中なので、2 本目の daemon を起こさなかった（`tako remote start` / 起動ボタン / MCP）
    DaemonStarting {
        marker: crate::remote_starting::StartingMarker,
        now: u64,
    },
    /// 起こしている途中なので止めなかった（止めても進行中の起動が新版を起こし直す / 止める手掛かりが無い）
    DaemonStartingStop {
        marker: crate::remote_starting::StartingMarker,
        now: u64,
    },

    // ---- 隔離中の serve（#2619） ----
    /// 隔離中（`TAKO_ISOLATED`）なので本物の tailscale の serve を張らなかった
    /// （`tako remote start` / 起動ボタン / MCP / daemon の直起動 / UDS の setup。門は `remote_isolated_serve`）
    IsolatedServe,
    /// 隔離中なので、対話の `tako remote setup` が未導入の Tailscale を導入しなかった（#2624。
    /// 導入器はこの機械全体へ入れる。通すのは `TAKO_REMOTE_ISOLATED_SERVE=1` だけ）
    IsolatedInstall,

    // ---- daemon の起動と停止（`spawn_daemon` / `daemon_stop`。#2365 の続き。以前は `Err(String)` の日本語の固定文） ----
    /// 稼働中の daemon の serve バイナリが今の解決先と違う（入れ替えは stop → start）
    DaemonServeBinaryMismatch { running: String, expected: String },
    /// 稼働中の daemon が今の版のまま動いている
    DaemonAlreadyRunning,
    /// 旧版のまま動いている daemon を止められなかったので入れ替えなかった（`why` は止められなかった理由）
    DaemonRenewStopFailed { pid: u32, why: Box<RemoteRefusal> },
    /// 停止の後も daemon が残っている（[`Self::DaemonRenewStopFailed`] の理由）
    DaemonLingersAfterStop,
    /// PID ファイルは無いが、記録された待ち受けで別の daemon が応答している（中身は待ち受けの表記）
    DaemonListenerBusy(String),
    /// 子の `tako remote serve` を起こせない（OS のエラー文）
    DaemonSpawnFailed(String),
    /// 子の stdout を取れない
    DaemonStdoutUnavailable,
    /// 起動情報を読むスレッドを起こせない（OS のエラー文）
    DaemonReaderThread(String),
    /// 子が起動情報を返さずに終わり、stderr に理由を書いた（子の文。手を加えずに載せる）
    DaemonExitedWithMessage(String),
    /// 子の `tako remote serve` が起動の前に断った（子が印つきの 1 行で渡した理由。#2365 の続き）
    DaemonServeRefused(ServeRefusal),
    /// 子が起動情報も理由も返さずに終わった（中身は終了ステータスの表記）
    DaemonExitedSilently(String),
    /// 子から起動情報が時間内に来なかった
    DaemonStartTimeout,
    /// 画面を外から読める器が無いので daemon を起こさなかった（門は `remote_backend_gate`。#2771）。
    /// `container` はこの OS の器の名前（`tako setup deps install` が入れるもの）、`label` はいまの永続バックエンド
    DaemonNoScreenCapture {
        container: &'static str,
        label: &'static str,
    },
    /// 止める daemon が居ない（PID ファイルが無い）
    StopNoPidFile,
    /// 止める daemon が居ない（PID ファイルの pid は既に終わっている）
    StopAlreadyExited,
    /// PID ファイルの pid が tako remote serve か確かめられないので撃たなかった（手順は打つ OS のもの）
    StopPidUnverified {
        pid: u32,
        inspect: String,
        manual: String,
        remove: String,
    },
    /// 記録された待ち受けが答えた pid が tako の daemon か確かめられないので撃たなかった
    /// （`reach` は待ち受けの表記。記録が無ければ `None`）
    StopStalePidUnverified {
        pid: u32,
        reach: Option<String>,
        inspect: String,
        remove: String,
    },
    /// PID ファイルが無く、応答している待ち受けに停止要求が通らなかった。中身は箱に入れて
    /// `RemoteRefusal` を小さく保つ（`WriteFailure` ほか Err 側で抱える型がある = clippy::result_large_err）
    StopPidlessRefused(Box<PidlessRefusal>),
    /// 停止要求を受け付けた pid は終わったが、記録された待ち受けがまだ応答している
    StopListenerOutlived {
        pid: u32,
        reach: String,
        inspect: String,
    },
    /// 穏当な終了要求の後も終わらない（通常の stop。`--force` を案内する）
    StopTimeoutTryForce {
        pid: u32,
        request: &'static str,
        secs: u64,
        force_request: &'static str,
    },
    /// 終了要求の後も終わらない（state は残した）
    StopStillRunning {
        pid: u32,
        request: &'static str,
        secs: u64,
    },
    /// 終了要求を出せず、相手もまだ生きている（OS の終了要求の失敗の文。手を加えずに載せる）
    StopTerminateFailed(String),
    /// daemon は止まっているが「起動していた」の記録（`tako-remote.desired`）を消せなかった（#3112）。
    /// 残った記録で次の GUI の起動が daemon を起こし直すので成功と答えない。`path` は記録のパス、`error` は
    /// OS のエラー文、`remove` は手で消す手順（打つ OS のもの）、`prior` は stop 自体の断り（もともと止まっていた
    /// ほか。在れば先に載せる。箱に入れて `RemoteRefusal` を小さく保つ）
    StopIntentNotCleared {
        path: String,
        error: String,
        remove: String,
        prior: Option<Box<RemoteRefusal>>,
    },

    // ---- daemon の HTTP API（PWA・管理 API が受け取る本文の `error`。#2365 の続き） ----
    /// 管理 API へ管理トークン無しで来た
    AdminTokenRequired,
    /// 本文に `device_id` が無い
    DeviceIdRequired,
    /// 管理 API に無い経路
    AdminEndpointNotFound,
    /// API に無い経路
    ApiEndpointNotFound,
    /// パスからペイン ID を取り出せない
    PaneIdInvalid,
    /// パスからセッション ID を取り出せない
    SessionIdMalformed,
    /// パスからタブ ID を取り出せない
    TabIdInvalid,
    /// SSH の対象が数値のペイン ID でない
    SshPaneIdNotNumeric,
    /// respond の対象が数値のペイン ID でない
    RespondPaneIdNotNumeric,
    /// respond の本文に `choice` が無い
    ChoiceRequired,
    /// resize の大きさの指定が無い（app 不在の tmux 直の経路）
    ResizeSizeRequired,
    /// 内部のロックが毒（他のスレッドが握ったまま panic した）
    Internal,
    /// tako app が動いていないので、app 経由の操作を断った
    AppNotRunning(AppVia),
    /// タブが一覧に無い（日本語は tako-core の `WorkspaceError::TabNotFound` と同じ文）
    TabNotFound(u64),
    /// ペインを解決できない（中身は渡されたペインの指定の表記）
    PaneNotFound(String),
    /// 鍵らしき文字が入っていたので送らなかった（#2050）
    InputSecretSuspected,
    /// 本文を読めない
    BodyUnreadable,
    /// 本文を JSON として読めない（serde のエラー文）
    BodyJsonInvalid(String),
    /// Origin が daemon の URL と違う（中身はヘッダの値）
    OriginNotAllowed(String),
    /// `Transfer-Encoding` 付きの要求（本文は `Content-Length` で送ること。#3110）
    TransferEncodingNotAccepted,
    /// serve 経由を名乗る接続の接続元を確かめられない（#841）
    PeerUnverified(crate::platform::local_endpoint::PeerReject),
    /// serve 経由でない（`X-Forwarded-For` の無い）アクセス
    ServeOnly,
    /// `X-Forwarded-For` が空
    ForwardedForEmpty,
    /// `X-Forwarded-For` はあるが `X-Forwarded-Host` が無い
    ForwardedHostMissing,
    /// `X-Forwarded-Host` が自ノードの名前と違う（中身は受け取った値）
    ForwardedHostMismatch(String),
    /// 接続元が tailnet のノードではない（中身は接続元の IP）
    PeerNotInTailnet(String),
    /// 接続元の identity を確かめられない（中身は whois のエラー文）
    WhoisFailed(String),
    /// ペアリングされていない端末
    DeviceNotPaired,
    /// 端末の role が足りない
    RoleTooLow {
        required: crate::remote_auth::DeviceRole,
        current: crate::remote_auth::DeviceRole,
    },
    /// 承認 / 拒否の対象の保留中の要求が無い（中身は端末の ID）
    PairingRequestNotPending(String),
    /// WebSocket の要求に tako のサブプロトコルが無い
    WsProtocolRequired,
    /// WebSocket の要求に `pane` のクエリが無い
    WsPaneQueryRequired,
    /// WebSocket の要求に `Sec-WebSocket-Key` が無い
    WsKeyMissing,
    /// アップロードが上限を超えた（中身は上限の MB）
    UploadTooLarge(u64),
    /// アップロードが multipart/form-data でない
    UploadNotMultipart,
    /// multipart にファイルが無い
    UploadNoFile,
    /// multipart に `pane` が無い
    UploadPaneRequired,
    /// multipart のファイルの中身を取り出せない
    UploadDataUnreadable,
    /// ファイル名がパスを含む・空
    UploadFileNameInvalid,
    /// 対象ペインの作業ディレクトリを引けない
    UploadPaneCwdUnknown,
    /// 置き場（`.tako-remote-uploads/`）を作れない（OS のエラー文）
    UploadDirCreate(String),
    /// 置き場がシンボリックリンク
    UploadDirSymlink,
    /// 書き先が既存のシンボリックリンク
    UploadTargetSymlink,
    /// 置き場のパスを解決できない（OS のエラー文）
    UploadPathResolve(String),
    /// ファイルを書けない（OS のエラー文）
    UploadWrite(String),
    /// 書いた先が置き場の外だった
    UploadTraversal,
    /// 置き場に同じ名前が多すぎてずらせない（`名前-99` まで在る。#3055）
    UploadNamesExhausted,
    /// 本文が Content-Length より手前で終わった（相手が途中で閉じた。#3068）
    UploadBodyIncomplete { expected: u64, received: u64 },
    /// 本文が受信の期限のあいだ届かなかった（中身は期限の秒。#3068）
    UploadBodyStalled { secs: u64 },
    /// 本文の読みが失敗した（OS のエラー文。#3068）
    UploadBodyUnreadable(String),
    /// multipart の終わりの区切り（`--<boundary>--`）が無い（本文が途中で切れた。#3068）
    UploadMultipartUnterminated,
    /// tmux を起こせない（OS のエラー文）
    TmuxSpawn(String),
    /// tmux の出力を読むスレッドを起こせない（`stream` は `stdout` / `stderr`）
    TmuxDrainThread { stream: &'static str, error: String },
    /// tmux が時間内に終わらない（`command` は tmux のサブコマンド）
    TmuxTimeout { command: String, secs: u64 },
    /// tmux の終わりを待てない（OS のエラー文）
    TmuxWait(String),
    /// tmux capture-pane が失敗した（tmux 自身の出力は手を加えずに載る）
    TmuxCaptureFailed(String),

    // ---- daemon の HTTP API の他の受け口（remote_files / remote_tasks / remote_cards / remote_ssh。
    // #2365 の続き。以前は各受け口が日本語の固定文を直に書いていた） ----
    /// 受け持つパスだがメソッドが違う（405。英語は本文の `error_en` と同じ文）
    MethodNotAllowed,
    /// 表の role に届かない要求を受け口で断った（コマンドカードの二重の門。#1724）
    RouteRoleTooLow {
        required: crate::remote_auth::DeviceRole,
        current: crate::remote_auth::DeviceRole,
    },
    /// ファイルの読み出しを断った（日英は `remote_files::Denial` の対 = #435）
    FileDenied(crate::remote_files::Denial),
    /// 読んだ時点から中身が変わっていた（中身は理由。空なら括弧を付けない）
    FileConflict(String),
    /// Mac 側に未保存の編集がある
    FileBusyEditing,
    /// テキストとして編集できない（バイナリ・画像・PDF・動画）
    FileNotText,
    /// リモート側が読み取り専用
    FileReadOnly,
    /// 検証子（etag）が付いていない
    FileEtagMissing,
    /// 書き込みの本文が読めない（中身は理由）
    FileBodyUnreadable(String),
    /// 上限を超える内容（中身は上限のバイト数）
    FileTooLarge(u64),
    /// tako app 側が断った（中身は app の理由。daemon で言い換えない）
    FileAppRejected(String),
    /// tako app へ問い合わせできない（中身は理由）
    FileAppUnreachable(String),
    /// リモートへ押し出せず退避した（中身はリモート側の理由）
    FileRemotePending(String),
    /// プレビューペインを用意できなかった（[`Self::FileAppRejected`] の理由）
    PreviewPaneUnavailable,
    /// 取得したファイルの置き場が分からない（[`Self::FileAppRejected`] の理由）
    FetchedFileLocationUnknown,
    /// 適用してから書くまでの窓で中身が変わった（[`Self::FileConflict`] の理由）
    ChangedBeforeSave,
    /// 保存の本文に `text` が無い（[`Self::FileBodyUnreadable`] の理由）
    FileTextRequired,
    /// 送り直しの対象が SSH 先のフォルダでない（[`Self::FileBodyUnreadable`] の理由）
    SshFolderRequired,
    /// ショートカットの操作を断った（日英は tako-core の `ShortcutError` の対）
    ShortcutRejected(tako_core::remote_shortcuts::ShortcutError),
    /// ショートカットを保存できなかった（中身は OS のエラー文）
    ShortcutSave(String),
    /// 人がやることの A/B の legacy 腕（`TAKO_1450B3_LEGACY=1` = スマホからは見えない）
    TasksUnavailable,
    /// パスからタスク id を取り出せない
    TaskIdUnreadable,
    /// コマンドカードの一覧に数値の `pane` が無い
    CardPaneRequired,
    /// パスからカード id を取り出せない
    CardIdUnreadable,
    /// コマンドカードの `index` が 1 始まりの整数でない
    CardIndexInvalid,
    /// パスから順番待ちの受付番号を取り出せない（#1999）
    ResourceJobIdUnreadable,
    /// パスからペイン ID を取り出せない（順番待ちのペインの既定。#1999）
    ResourcePaneIdUnreadable,
    /// 優先度の変更の本文に `priority`（段の名前）が無い（#1999）
    ResourcePriorityRequired,
    /// SSH の要求に `host` が無い
    SshHostRequired,
    /// SSH の `host` に許可していない文字がある
    SshHostInvalid,
    /// SSH の `target` が開き先の語彙に無い
    SshTargetInvalid,
    /// SSH の `target` が文字列でない
    SshTargetNotString,
    /// SSH の `pane` が数値でない
    SshPaneNotNumeric,
    /// `target=pane` なのに対象ペインが無い
    SshPaneRequired,
    /// `remote_dir` に二重引用符がある
    SshRemoteDirQuote,
    /// app 不在のペインの `can_ssh.note`（押せない理由を先に出す）
    SshAppUnavailableNote,
    /// SSH 化できるかの判定が取れないペインの `can_ssh.note`
    SshCapabilityUnknownNote,
    /// SSH の接続を始めた応答の `poll`（次にどこを見ればよいか）
    SshPollNote,
}

/// tako app 経由でしか行えない daemon の操作（[`RemoteRefusal::AppNotRunning`] の括弧の中身）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppVia {
    /// 括弧を付けない「tako app が稼働していない」
    Plain,
    /// スマホからの入力（`POST /api/panes/:id/input`）
    Input,
    /// 承認ダイアログへの応答（`POST /api/panes/:id/respond`）
    Respond,
    /// ペインを閉じる（`POST /api/panes/:id/close`）
    Close,
    /// タブを作る（`POST /api/tabs`）
    TabNew,
    /// master を起こす（`POST /api/tabs/:id/master`）
    MasterLaunch,
    /// 人がやることの操作（`/api/tasks…`）
    Tasks,
    /// コマンドカードの操作（`/api/cards…`）
    Cards,
    /// PC の負荷と順番待ちの操作（`/api/resources…`。#1999）
    Resources,
    /// SSH ホストの一覧（`GET /api/ssh-hosts`）
    SshHosts,
    /// SSH の接続（`POST /api/ssh` / `POST /api/panes/:id/ssh`）
    SshOpen,
}

/// [`RemoteRefusal::StopPidlessRefused`] の中身（#2365 の続き）
#[derive(Debug, Clone, PartialEq)]
pub struct PidlessRefusal {
    /// 記録された待ち受けの説明（`127.0.0.1:41234` ほか）
    pub reach: String,
    /// 停止要求が通らなかった理由
    pub reason: ShutdownReject,
    /// 待ち受けている相手を確かめるコマンド
    pub inspect: String,
    /// tako の daemon なら止めるコマンド
    pub stop: String,
    /// tako の daemon でなければ記録を消すコマンド
    pub remove: String,
}

/// daemon の管理 API の停止要求（`/api/admin/shutdown`）が通らなかった理由（#2365 の続き）。
/// [`RemoteRefusal::StopPidlessRefused`] の理由として利用者へ返る
#[derive(Debug, Clone, PartialEq)]
pub enum ShutdownReject {
    /// 管理トークンのファイルが無い
    TokenMissing,
    /// 管理トークンを読めない（OS のエラー文）
    TokenUnreadable(String),
    /// 待ち受けの記録が無い
    NoListenerRecord,
    /// daemon へ届かない（`endpoint` は待ち受けの表記）
    Unreachable { endpoint: String, error: String },
    /// 応答にヘッダの終わりが無い
    NoHeaderBoundary,
    /// 応答にステータス行が無い
    NoStatusLine,
    /// 管理トークンが合わない（401）
    TokenMismatch,
    /// 停止要求の受け口が無い（404 = #1599 より前の daemon か tako 以外）
    NoShutdownRoute,
    /// それ以外のステータスで断られた
    NotAccepted(u16),
    /// 応答の本文を JSON として読めない（serde のエラー文）
    BodyUnparsable(String),
    /// 応答に受け付けた印（`shutting_down: true`）が無い
    NoAcceptMark,
    /// 応答に pid が無い
    NoPid,
    /// 畳むと答えたのが確かめた pid とは別の daemon
    OtherDaemon { pid: u32, expected: u32 },
}

/// daemon が断ったときの本文の中身
#[derive(Debug, Clone, PartialEq)]
pub enum DaemonMessage {
    /// `kind` から組み直した断り（呼び手の表示言語で組む）
    Refusal(Box<RemoteRefusal>),
    /// `kind` の無い本文の `error`（daemon の文。手を加えずに載せる）
    Text(String),
    /// 本文に `error` が無い
    Missing,
}

/// スクロールバックを読めなかった理由
#[derive(Debug, Clone, PartialEq)]
pub enum ScrollbackCause {
    /// 器にアウトオブプロセスの画面採取の手段が無い（または器のセッション名として使えない）
    NoCapture,
    /// 器が断った（文は器のエラーの表。tmux 自身の出力は手を加えずに載る）
    Backend(BackendError),
}

impl RemoteRefusal {
    /// 表示言語を明示しての文言。(バリアント, 言語) の網羅 match なので、バリアントを足すと
    /// 日英の両方を書くまでコンパイルが通らない。日本語は #2365 より前の固定文とバイト一致
    pub fn text_in(&self, lang: Lang) -> String {
        use Lang::{En, Ja};
        match (self, lang) {
            (Self::SessionIdInvalid, Ja) => {
                "session_id の形式が不正（英数とハイフンのみ）".to_string()
            }
            (Self::SessionIdInvalid, En) => {
                "invalid session_id (letters, digits and hyphens only)".to_string()
            }
            (Self::TranscriptNotFound(id), Ja) => {
                format!("session {id} の transcript が見つからない")
            }
            // ` not found` を含める（`DispatchError::says_not_found` の当たり方を日英でそろえる）
            (Self::TranscriptNotFound(id), En) => {
                format!("transcript of session {id} not found")
            }
            (Self::TranscriptOpen(error), Ja) => format!("transcript を開けない: {error}"),
            (Self::TranscriptOpen(error), En) => format!("cannot open the transcript: {error}"),
            (Self::DevicesRead(error), Ja) => format!("devices.json の読み取りに失敗: {error}"),
            (Self::DevicesRead(error), En) => format!("failed to read devices.json: {error}"),
            (Self::DevicesParse { path, reason }, Ja) => {
                format!(
                    "devices.json の解釈に失敗（{path}）: {}",
                    reason.text_in(lang)
                )
            }
            (Self::DevicesParse { path, reason }, En) => {
                format!(
                    "failed to parse devices.json ({path}): {}",
                    reason.text_in(lang)
                )
            }
            (Self::DevicesBuild(error), Ja) => format!("devices.json の構築に失敗: {error}"),
            (Self::DevicesBuild(error), En) => format!("failed to build devices.json: {error}"),
            (Self::DevicesWrite(error), Ja) => format!("devices.json の書き込みに失敗: {error}"),
            (Self::DevicesWrite(error), En) => format!("failed to write devices.json: {error}"),
            (Self::DeviceNotRegistered(id), Ja) => format!("登録されていないデバイス: {id}"),
            // 日本語が「見つからない」と言わないので、英語も ` not found` を含めない
            (Self::DeviceNotRegistered(id), En) => format!("device is not registered: {id}"),
            (Self::RoleInvalid(role), Ja) => {
                format!("不正な role: {role}（observe / interact / manage / admin）")
            }
            (Self::RoleInvalid(role), En) => {
                format!("invalid role: {role} (observe / interact / manage / admin)")
            }
            (Self::UpgradeRequiresGui, Ja) => {
                "権限を上げる操作は tako の画面（設定 → リモート、または承認\
                 ダイアログ）からのみ行えます。CLI / MCP / スマホからは\
                 降格と削除だけができます"
                    .to_string()
            }
            (Self::UpgradeRequiresGui, En) => {
                "raising a role is only possible from the tako window (Settings → Remote, or the \
                 approval dialog). The CLI / MCP / phone can only lower a role or remove a device"
                    .to_string()
            }
            (Self::DaemonNotRunning, Ja) => "リモートサーバーが起動していない".to_string(),
            (Self::DaemonNotRunning, En) => "the remote server is not running".to_string(),
            (Self::DaemonEndpointUnknown, Ja) => {
                "リモートサーバーの待ち受け先を特定できない（state ファイルが無い）".to_string()
            }
            (Self::DaemonEndpointUnknown, En) => {
                "cannot determine where the remote server listens (no state file)".to_string()
            }
            (Self::AdminTokenRead(error), Ja) => format!("管理トークンの読み取りに失敗: {error}"),
            (Self::AdminTokenRead(error), En) => {
                format!("failed to read the admin token: {error}")
            }
            (Self::DaemonUnreachable { endpoint, error }, Ja) => {
                format!("daemon との通信に失敗 ({endpoint}): {error}")
            }
            (Self::DaemonUnreachable { endpoint, error }, En) => {
                format!("failed to talk to the daemon ({endpoint}): {error}")
            }
            (Self::DaemonResponseNoHeader, Ja) => {
                "daemon の応答が不正（ヘッダ境界なし）".to_string()
            }
            (Self::DaemonResponseNoHeader, En) => {
                "invalid daemon response (no end of headers)".to_string()
            }
            (Self::DaemonResponseNoStatus, Ja) => {
                "daemon の応答が不正（ステータス行なし）".to_string()
            }
            (Self::DaemonResponseNoStatus, En) => {
                "invalid daemon response (no status line)".to_string()
            }
            (Self::DaemonResponseParse(error), Ja) => {
                format!("daemon の応答を解釈できない: {error}")
            }
            (Self::DaemonResponseParse(error), En) => {
                format!("cannot parse the daemon response: {error}")
            }
            (Self::DaemonError { status, message }, Ja) => {
                format!(
                    "daemon がエラーを返した ({status}): {}",
                    message.text_in(lang)
                )
            }
            (Self::DaemonError { status, message }, En) => {
                format!(
                    "the daemon returned an error ({status}): {}",
                    message.text_in(lang)
                )
            }
            (Self::ScrollbackTargetEmpty, Ja) => "ペイン ID / セッション名が空".to_string(),
            (Self::ScrollbackTargetEmpty, En) => "pane ID / session name is empty".to_string(),
            (Self::ScrollbackTargetNoSession(spec), Ja) => {
                format!("対象指定 '{spec}' からセッション名を取り出せない")
            }
            (Self::ScrollbackTargetNoSession(spec), En) => {
                format!("cannot take a session name from the target '{spec}'")
            }
            (Self::ScrollbackUnreadable { session, cause }, Ja) => {
                format!(
                    "セッション {session} の履歴を読めない: {}",
                    cause.text_in(lang)
                )
            }
            (Self::ScrollbackUnreadable { session, cause }, En) => {
                format!(
                    "cannot read the history of session {session}: {}",
                    cause.text_in(lang)
                )
            }
            (Self::ScrollbackPaneUnresolved(id), Ja) => format!(
                "ペイン {id} の器のセッションを解決できない\
                 （tako-app が起動していて、そのペインが器を持っているかを確認する。\
                 セッション名を直接渡すこともできる）"
            ),
            (Self::ScrollbackPaneUnresolved(id), En) => format!(
                "cannot resolve the persistence session of pane {id} (check that tako-app is \
                 running and that the pane has one; you can also pass the session name directly)"
            ),
            // 修正前の再現の文（A/B の腕）なので日英とも手を加えずに載せる
            (Self::ScrollbackLegacy(text), _) => text.clone(),
            (Self::SetupAnswersInvalid(error), Ja) => {
                format!("remote setup answers が不正: {error}")
            }
            (Self::SetupAnswersInvalid(error), En) => {
                format!("invalid remote setup answers: {error}")
            }
            (Self::SetupAnswersJsonInvalid(error), Ja) => format!("answers JSON が不正: {error}"),
            (Self::SetupAnswersJsonInvalid(error), En) => {
                format!("invalid answers JSON: {error}")
            }
            (Self::TailscaleVariantInvalid(key), Ja) => format!(
                "Tailscale 系統の指定が不正です: {key}（auto | gui | standalone）。\
                 standalone を選ぶには tailscaled の LocalAPI socket が必要です"
            ),
            (Self::TailscaleVariantInvalid(key), En) => format!(
                "invalid Tailscale variant: {key} (auto | gui | standalone). \
                 Choosing standalone needs the LocalAPI socket of tailscaled"
            ),
            (Self::TailscaleVariantUnresolved(key), Ja) => {
                format!("Tailscale 系統を解決できない: {key}")
            }
            (Self::TailscaleVariantUnresolved(key), En) => {
                format!("cannot resolve the Tailscale variant: {key}")
            }
            (Self::VariantStateDirUnresolved, Ja) => "state ディレクトリを解決できない".to_string(),
            (Self::VariantStateDirUnresolved, En) => {
                "cannot determine the state directory".to_string()
            }
            (Self::VariantStateDirCreate(error), Ja) => {
                format!("state ディレクトリの作成に失敗: {error}")
            }
            (Self::VariantStateDirCreate(error), En) => {
                format!("failed to create the state directory: {error}")
            }
            (Self::VariantSave(error), Ja) => format!("Tailscale 系統の保存に失敗: {error}"),
            (Self::VariantSave(error), En) => {
                format!("failed to save the Tailscale variant: {error}")
            }
            (Self::MagicDnsMissing, Ja) => "MagicDNS 名を取得できません".to_string(),
            (Self::MagicDnsMissing, En) => "cannot get the MagicDNS name".to_string(),
            // stop を案内しない（#2608 の status と同じ。止めると立ち上がりかけの新版を止めさせる）
            (Self::DaemonStarting { marker, now }, Ja) => format!(
                "{}。2 本目の daemon を起こさないよう、この起動は行いませんでした。\
                 終わるまで待ってから `tako remote status` を読み直してください",
                crate::remote_starting::doing_in(marker, *now, lang)
            ),
            (Self::DaemonStarting { marker, now }, En) => format!(
                "{}. This start was not carried out so as not to launch a second daemon. \
                 Wait for it to finish, then check `tako remote status` again",
                crate::remote_starting::doing_in(marker, *now, lang)
            ),
            (Self::DaemonStartingStop { marker, now }, Ja) => format!(
                "{}。いま止めても進行中の起動が daemon を起こし直すため、止めていません。\
                 終わるまで待ってから `tako remote stop` で止めてください",
                crate::remote_starting::doing_in(marker, *now, lang)
            ),
            (Self::DaemonStartingStop { marker, now }, En) => format!(
                "{}. It was not stopped, because the start in progress would launch the daemon again. \
                 Wait for it to finish, then stop it with `tako remote stop`",
                crate::remote_starting::doing_in(marker, *now, lang)
            ),
            (Self::IsolatedServe, Ja) => format!(
                "隔離中（TAKO_ISOLATED）なので、tailscale の serve を張らずに止めました。\
                 serve はこの機械の Tailscale のノード全体の設定で、隔離の外にある本番の公開や\
                 利用者の serve 設定を書き換えるためです。serve を張らずに試すなら TAKO_REMOTE_TEST_MODE=1、\
                 偽の tailscale で試すなら TAKO_TAILSCALE_BIN=<偽物のパス>、本物の serve まで確かめるなら \
                 {}=1 を付けてください",
                crate::remote_isolated_serve::OPT_IN_ENV
            ),
            (Self::IsolatedServe, En) => format!(
                "Stopped without setting up tailscale serve because this process is isolated (TAKO_ISOLATED). \
                 serve is a machine-wide setting of this Tailscale node, outside the sandbox, so it could \
                 overwrite the live remote access or your own serve config. To try without serve, set \
                 TAKO_REMOTE_TEST_MODE=1; to use a fake tailscale, set TAKO_TAILSCALE_BIN=<path to the fake>; \
                 to exercise the real serve, set {}=1",
                crate::remote_isolated_serve::OPT_IN_ENV
            ),
            (Self::IsolatedInstall, Ja) => format!(
                "隔離中（TAKO_ISOLATED）なので、Tailscale を導入せずに止めました。導入はこの機械全体への\
                 インストールで、隔離の外にあるためです（偽の TAKO_TAILSCALE_BIN では導入器は偽物になりません）。\
                 導入まで確かめるなら {}=1 を付けてください",
                crate::remote_isolated_serve::OPT_IN_ENV
            ),
            (Self::IsolatedInstall, En) => format!(
                "Stopped without installing Tailscale because this process is isolated (TAKO_ISOLATED). \
                 Installing is machine-wide and outside the sandbox (a fake TAKO_TAILSCALE_BIN does not make \
                 the installer fake). To exercise the install, set {}=1",
                crate::remote_isolated_serve::OPT_IN_ENV
            ),
            (Self::DaemonServeBinaryMismatch { running, expected }, Ja) => format!(
                "リモートサーバーは既に起動中ですが、稼働中の serve バイナリ\
                 （{running}）が現在の解決先（{expected}）と異なります。\
                 `tako remote stop` してから `tako remote start` で差し替えてください"
            ),
            (Self::DaemonServeBinaryMismatch { running, expected }, En) => format!(
                "the remote server is already running, but its serve binary ({running}) differs from \
                 the current one ({expected}). Swap it with `tako remote stop`, then `tako remote start`"
            ),
            (Self::DaemonAlreadyRunning, Ja) => "リモートサーバーは既に起動中".to_string(),
            (Self::DaemonAlreadyRunning, En) => "the remote server is already running".to_string(),
            (Self::DaemonRenewStopFailed { pid, why }, Ja) => format!(
                "旧版のまま動いているリモート daemon（PID {pid}）を止められなかったため、\
                 入れ替えていません: {}",
                why.text_in(lang)
            ),
            (Self::DaemonRenewStopFailed { pid, why }, En) => format!(
                "could not stop the remote daemon still running the old version (PID {pid}), \
                 so it was not swapped: {}",
                why.text_in(lang)
            ),
            (Self::DaemonLingersAfterStop, Ja) => "停止後も daemon が残っています".to_string(),
            (Self::DaemonLingersAfterStop, En) => {
                "the daemon is still there after stopping it".to_string()
            }
            (Self::DaemonListenerBusy(endpoint), Ja) => {
                format!("別の daemon が既にこの待ち受けで稼働中です: {endpoint}")
            }
            (Self::DaemonListenerBusy(endpoint), En) => {
                format!("another daemon is already running on this listener: {endpoint}")
            }
            (Self::DaemonSpawnFailed(error), Ja) => format!("デーモンの起動に失敗: {error}"),
            (Self::DaemonSpawnFailed(error), En) => format!("failed to start the daemon: {error}"),
            (Self::DaemonStdoutUnavailable, Ja) => "デーモンの stdout を取得できない".to_string(),
            (Self::DaemonStdoutUnavailable, En) => "cannot get the daemon's stdout".to_string(),
            (Self::DaemonReaderThread(error), Ja) => {
                format!("reader スレッドの起動に失敗: {error}")
            }
            (Self::DaemonReaderThread(error), En) => {
                format!("failed to start the reader thread: {error}")
            }
            // 型で渡らなかった子の `tako remote serve` の文（旧版の子・tailscale の CLI の失敗ほか）は
            // 手を加えずに載せる
            (Self::DaemonExitedWithMessage(detail), _) => detail.clone(),
            (Self::DaemonServeRefused(refusal), _) => refusal.text_in(lang),
            (Self::DaemonExitedSilently(status), Ja) => {
                format!("デーモンが起動情報を返さず終了した（{status}）")
            }
            (Self::DaemonExitedSilently(status), En) => {
                format!("the daemon exited without returning its startup info ({status})")
            }
            (Self::DaemonStartTimeout, Ja) => {
                "デーモンからの起動情報を受信できなかった（30 秒タイムアウト）".to_string()
            }
            (Self::DaemonStartTimeout, En) => {
                "did not receive the startup info from the daemon (timed out after 30 s)".to_string()
            }
            (Self::DaemonNoScreenCapture { container, label }, _) => {
                no_screen_capture_text(container, label, lang)
            }
            (Self::StopNoPidFile, Ja) => {
                "リモートサーバーが起動していない（PID ファイルが無い）".to_string()
            }
            (Self::StopNoPidFile, En) => "the remote server is not running (no PID file)".to_string(),
            (Self::StopAlreadyExited, Ja) => {
                "リモートサーバーが起動していない（プロセスは既に終了）".to_string()
            }
            (Self::StopAlreadyExited, En) => {
                "the remote server is not running (the process has already exited)".to_string()
            }
            (
                Self::StopPidUnverified {
                    pid,
                    inspect,
                    manual,
                    remove,
                },
                Ja,
            ) => format!(
                "{prefix}\n\
                 PID ファイルに記録された PID です。state ファイルは残しました。\n\
                 {indent}この PID の正体を確認する: {inspect}\n\
                 {indent}tako remote serve なら止める: {manual}\n\
                 {indent}tako の daemon でなければ記録を消す: {remove}\n\
                 {indent}そのうえで起動し直す: tako remote start",
                prefix = pid_identity_prefix(*pid, lang),
                indent = "  ",
            ),
            (
                Self::StopPidUnverified {
                    pid,
                    inspect,
                    manual,
                    remove,
                },
                En,
            ) => format!(
                "{prefix}\n\
                 This is the PID recorded in the PID file. The state files were kept.\n\
                 {indent}check what this PID is: {inspect}\n\
                 {indent}if it is tako remote serve, stop it: {manual}\n\
                 {indent}if it is not a tako daemon, remove the record: {remove}\n\
                 {indent}then start it again: tako remote start",
                prefix = pid_identity_prefix(*pid, lang),
                indent = "  ",
            ),
            (
                Self::StopStalePidUnverified {
                    pid,
                    reach,
                    inspect,
                    remove,
                },
                Ja,
            ) => format!(
                "{prefix}\n\
                 記録された待ち受け（{reach}）が答えた PID です。state ファイルは残しました。\n\
                 {indent}この PID の正体を確認する: {inspect}\n\
                 {indent}tako の daemon でなければ記録を消す: {remove}\n\
                 {indent}そのうえで起動し直す: tako remote start",
                prefix = pid_identity_prefix(*pid, lang),
                reach = reach.as_deref().unwrap_or("不明"),
                indent = "  ",
            ),
            (
                Self::StopStalePidUnverified {
                    pid,
                    reach,
                    inspect,
                    remove,
                },
                En,
            ) => format!(
                "{prefix}\n\
                 This is the PID that the recorded listener ({reach}) answered with. The state files were kept.\n\
                 {indent}check what this PID is: {inspect}\n\
                 {indent}if it is not a tako daemon, remove the record: {remove}\n\
                 {indent}then start it again: tako remote start",
                prefix = pid_identity_prefix(*pid, lang),
                reach = reach.as_deref().unwrap_or("unknown"),
                indent = "  ",
            ),
            (Self::StopPidlessRefused(p), Ja) => format!(
                "PID ファイルが無く、記録された待ち受け（{reach}）は応答していますが、\
                 停止要求が通りませんでした: {reason}\n\
                 相手が tako の daemon か確かめられないので、何も止めていません。state ファイルは残しました。\n\
                 {indent}待ち受けている相手を確かめる: {inspect}\n\
                 {indent}tako の daemon なら止める: {stop}\n\
                 {indent}tako の daemon でなければ記録を消す: {remove}\n\
                 {indent}そのうえで起動し直す: tako remote start",
                reach = p.reach,
                reason = p.reason.text_in(lang),
                inspect = p.inspect,
                stop = p.stop,
                remove = p.remove,
                indent = "  ",
            ),
            (Self::StopPidlessRefused(p), En) => format!(
                "there is no PID file, and the recorded listener ({reach}) answers, but the stop request \
                 did not go through: {reason}\n\
                 Cannot confirm that it is a tako daemon, so nothing was stopped. The state files were kept.\n\
                 {indent}check who is listening: {inspect}\n\
                 {indent}if it is a tako daemon, stop it: {stop}\n\
                 {indent}if it is not a tako daemon, remove the record: {remove}\n\
                 {indent}then start it again: tako remote start",
                reach = p.reach,
                reason = p.reason.text_in(lang),
                inspect = p.inspect,
                stop = p.stop,
                remove = p.remove,
                indent = "  ",
            ),
            (Self::StopListenerOutlived { pid, reach, inspect }, Ja) => format!(
                "停止要求を受け付けた PID {pid} は終わりましたが、記録された待ち受け（{reach}）は\
                 まだ応答しています。応答したのは別のプロセスかもしれないので、止めたことにせず\
                 state ファイルを残しました。\n  待ち受けている相手を確かめる: {inspect}"
            ),
            (Self::StopListenerOutlived { pid, reach, inspect }, En) => format!(
                "PID {pid}, which accepted the stop request, has exited, but the recorded listener \
                 ({reach}) still answers. Another process may have answered, so this is not counted as \
                 stopped and the state files were kept.\n  check who is listening: {inspect}"
            ),
            (
                Self::StopTimeoutTryForce {
                    pid,
                    request,
                    secs,
                    force_request,
                },
                Ja,
            ) => format!(
                "PID {pid} が {request} 後 {secs} 秒経っても終了しない。\
                 `tako remote stop --force` で {force_request} を試みてください"
            ),
            (
                Self::StopTimeoutTryForce {
                    pid,
                    request,
                    secs,
                    force_request,
                },
                En,
            ) => format!(
                "PID {pid} did not exit {secs} s after {request}. \
                 Try {force_request} with `tako remote stop --force`"
            ),
            (Self::StopStillRunning { pid, request, secs }, Ja) => format!(
                "PID {pid} が {request} 後 {secs} 秒経っても終了しない。state ファイルは残してあります"
            ),
            (Self::StopStillRunning { pid, request, secs }, En) => format!(
                "PID {pid} did not exit {secs} s after {request}. The state files were kept"
            ),
            // OS の終了要求の失敗の文（境界 `platform::process::terminate` の文）は手を加えずに載せる
            (Self::StopTerminateFailed(error), _) => error.clone(),
            (
                Self::StopIntentNotCleared {
                    path,
                    error,
                    remove,
                    prior,
                },
                Ja,
            ) => format!(
                "{prior}リモートサーバーは止まっていますが、「起動していた」の記録（{path}）を消せませんでした: {error}\n\
                 このままでは、次に tako を起動したときにリモートサーバーが自動で起動し直します。\n\
                 {indent}記録を手で消す: {remove}\n\
                 {indent}または置き場へ書けるようにしてから、もう一度止める: tako remote stop",
                prior = prior_line(prior.as_deref(), lang),
                indent = "  ",
            ),
            (
                Self::StopIntentNotCleared {
                    path,
                    error,
                    remove,
                    prior,
                },
                En,
            ) => format!(
                "{prior}the remote server is stopped, but its \"was running\" record ({path}) could not be \
                 removed: {error}\n\
                 As it is, the remote server will start again automatically the next time tako launches.\n\
                 {indent}remove the record by hand: {remove}\n\
                 {indent}or make the folder writable, then stop it again: tako remote stop",
                prior = prior_line(prior.as_deref(), lang),
                indent = "  ",
            ),
            (Self::AdminTokenRequired, Ja) => "管理 API はローカルの管理トークンが必要".to_string(),
            (Self::AdminTokenRequired, En) => {
                "the admin API needs the local admin token".to_string()
            }
            (Self::DeviceIdRequired, Ja) => "device_id が必要".to_string(),
            (Self::DeviceIdRequired, En) => "device_id is required".to_string(),
            (Self::AdminEndpointNotFound, Ja) => "管理 API エンドポイントが見つからない".to_string(),
            (Self::AdminEndpointNotFound, En) => "admin API endpoint not found".to_string(),
            (Self::ApiEndpointNotFound, Ja) => "API エンドポイントが見つからない".to_string(),
            (Self::ApiEndpointNotFound, En) => "API endpoint not found".to_string(),
            (Self::PaneIdInvalid, Ja) => "無効なペイン ID".to_string(),
            (Self::PaneIdInvalid, En) => "invalid pane ID".to_string(),
            (Self::SessionIdMalformed, Ja) => "無効なセッション ID".to_string(),
            (Self::SessionIdMalformed, En) => "invalid session ID".to_string(),
            (Self::TabIdInvalid, Ja) => "無効なタブ ID".to_string(),
            (Self::TabIdInvalid, En) => "invalid tab ID".to_string(),
            (Self::SshPaneIdNotNumeric, Ja) => {
                "SSH の対象は数値ペイン ID のみ（一覧の id を渡す）".to_string()
            }
            (Self::SshPaneIdNotNumeric, En) => {
                "the SSH target must be a numeric pane ID (pass an id from the list)".to_string()
            }
            (Self::RespondPaneIdNotNumeric, Ja) => {
                "respond は数値ペイン ID のみ（app 稼働時の一覧から取得してください）".to_string()
            }
            (Self::RespondPaneIdNotNumeric, En) => {
                "respond takes a numeric pane ID only (take one from the list while the app is running)"
                    .to_string()
            }
            (Self::ChoiceRequired, Ja) => "choice が必要（番号または yes/no）".to_string(),
            (Self::ChoiceRequired, En) => "choice is required (a number or yes/no)".to_string(),
            (Self::ResizeSizeRequired, Ja) => {
                "cols と rows（正の整数）か reset=true を指定する".to_string()
            }
            (Self::ResizeSizeRequired, En) => {
                "specify cols and rows (positive integers) or reset=true".to_string()
            }
            (Self::Internal, Ja) => "内部エラー".to_string(),
            (Self::Internal, En) => "internal error".to_string(),
            (Self::AppNotRunning(via), Ja) => match via.what_in(lang) {
                Some(what) => format!("tako app が稼働していない（{what}は app 経由のみ）"),
                None => "tako app が稼働していない".to_string(),
            },
            (Self::AppNotRunning(via), En) => match via.what_in(lang) {
                Some(what) => format!("the tako app is not running (the app is required for {what})"),
                None => "the tako app is not running".to_string(),
            },
            (Self::TabNotFound(id), Ja) => format!("タブ {id} が見つからない"),
            (Self::TabNotFound(id), En) => format!("tab {id} not found"),
            (Self::PaneNotFound(pane), Ja) => format!("ペイン '{pane}' が見つからない"),
            (Self::PaneNotFound(pane), En) => format!("pane '{pane}' not found"),
            (Self::InputSecretSuspected, Ja) => {
                "鍵らしき文字が入っている（送っていない）".to_string()
            }
            (Self::InputSecretSuspected, En) => {
                "the text looks like it contains a secret (not sent)".to_string()
            }
            (Self::BodyUnreadable, Ja) => "リクエストボディの読み取りに失敗".to_string(),
            (Self::BodyUnreadable, En) => "failed to read the request body".to_string(),
            (Self::BodyJsonInvalid(error), Ja) => format!("JSON パースエラー: {error}"),
            (Self::BodyJsonInvalid(error), En) => format!("JSON parse error: {error}"),
            (Self::OriginNotAllowed(origin), Ja) => format!("Origin '{origin}' は許可されていない"),
            (Self::OriginNotAllowed(origin), En) => format!("Origin '{origin}' is not allowed"),
            (Self::TransferEncodingNotAccepted, Ja) => {
                "Transfer-Encoding 付きの要求は受け付けない（本文は Content-Length を付けて送ること）"
                    .to_string()
            }
            (Self::TransferEncodingNotAccepted, En) => {
                "requests with Transfer-Encoding are not accepted (send the body with Content-Length)"
                    .to_string()
            }
            (Self::PeerUnverified(reject), Ja) => format!(
                "serve 経由を名乗る接続の接続元を検証できない: {}",
                reject.describe_in(lang)
            ),
            (Self::PeerUnverified(reject), En) => format!(
                "cannot verify the peer of a connection that claims to come through serve: {}",
                reject.describe_in(lang)
            ),
            (Self::ServeOnly, Ja) => "tailscale serve 経由のアクセスのみ受け付ける".to_string(),
            (Self::ServeOnly, En) => "only access through tailscale serve is accepted".to_string(),
            (Self::ForwardedForEmpty, Ja) => "X-Forwarded-For が空".to_string(),
            (Self::ForwardedForEmpty, En) => "X-Forwarded-For is empty".to_string(),
            (Self::ForwardedHostMissing, Ja) => {
                "X-Forwarded-For はあるが X-Forwarded-Host が欠落（serve 経由でない可能性）"
                    .to_string()
            }
            (Self::ForwardedHostMissing, En) => {
                "X-Forwarded-For is present but X-Forwarded-Host is missing (possibly not through serve)"
                    .to_string()
            }
            (Self::ForwardedHostMismatch(host), Ja) => {
                format!("X-Forwarded-Host が期待値と不一致（受信: {host}）")
            }
            (Self::ForwardedHostMismatch(host), En) => {
                format!("X-Forwarded-Host does not match the expected value (received: {host})")
            }
            // 日本語も英語も whois の言い方（`peer not found`）をそのまま括弧に残す
            (Self::PeerNotInTailnet(ip), Ja) => {
                format!("接続元 {ip} は tailnet 上のノードではない（whois: peer not found）")
            }
            (Self::PeerNotInTailnet(ip), En) => {
                format!("the peer {ip} is not a node on the tailnet (whois: peer not found)")
            }
            (Self::WhoisFailed(error), Ja) => format!("接続元の identity 検証に失敗: {error}"),
            (Self::WhoisFailed(error), En) => {
                format!("failed to verify the identity of the peer: {error}")
            }
            (Self::DeviceNotPaired, Ja) => {
                "この端末はペアリングされていない。PWA のペアリング画面から要求してください"
                    .to_string()
            }
            (Self::DeviceNotPaired, En) => {
                "this device is not paired. Request pairing from the pairing screen of the PWA"
                    .to_string()
            }
            (Self::RoleTooLow { required, current }, Ja) => format!(
                "この操作には {} 以上の role が必要（現在: {}）。\
                 role の変更はペアリング画面から要求できます",
                required.as_str(),
                current.as_str()
            ),
            (Self::RoleTooLow { required, current }, En) => format!(
                "this operation needs the {} role or higher (current: {}). \
                 You can request a role change from the pairing screen",
                required.as_str(),
                current.as_str()
            ),
            // 日本語が「見つからない」と言わないので、英語も ` not found` を含めない
            (Self::PairingRequestNotPending(id), Ja) => {
                format!("保留中のペアリング要求が無い: {id}")
            }
            (Self::PairingRequestNotPending(id), En) => {
                format!("there is no pending pairing request: {id}")
            }
            (Self::WsProtocolRequired, Ja) => format!(
                "Sec-WebSocket-Protocol に '{}' が必要",
                crate::remote::WS_PROTOCOL
            ),
            (Self::WsProtocolRequired, En) => format!(
                "Sec-WebSocket-Protocol must include '{}'",
                crate::remote::WS_PROTOCOL
            ),
            (Self::WsPaneQueryRequired, Ja) => "pane クエリが必要".to_string(),
            (Self::WsPaneQueryRequired, En) => "the pane query is required".to_string(),
            (Self::WsKeyMissing, Ja) => "Sec-WebSocket-Key ヘッダが無い".to_string(),
            (Self::WsKeyMissing, En) => "the Sec-WebSocket-Key header is missing".to_string(),
            (Self::UploadTooLarge(mb), Ja) => {
                format!("ファイルサイズが上限 ({mb}MB) を超えています")
            }
            (Self::UploadTooLarge(mb), En) => format!("the file exceeds the size limit ({mb}MB)"),
            (Self::UploadNotMultipart, Ja) => "multipart/form-data が必要です".to_string(),
            (Self::UploadNotMultipart, En) => "multipart/form-data is required".to_string(),
            (Self::UploadNoFile, Ja) => "ファイルが含まれていません".to_string(),
            (Self::UploadNoFile, En) => "the request contains no file".to_string(),
            (Self::UploadPaneRequired, Ja) => "pane パラメータが必要です".to_string(),
            (Self::UploadPaneRequired, En) => "the pane parameter is required".to_string(),
            (Self::UploadDataUnreadable, Ja) => "ファイルデータの読み取りに失敗".to_string(),
            (Self::UploadDataUnreadable, En) => "failed to read the file data".to_string(),
            (Self::UploadFileNameInvalid, Ja) => "不正なファイル名です".to_string(),
            (Self::UploadFileNameInvalid, En) => "invalid file name".to_string(),
            (Self::UploadPaneCwdUnknown, Ja) => {
                "対象ペインの作業ディレクトリが取得できません".to_string()
            }
            (Self::UploadPaneCwdUnknown, En) => {
                "cannot get the working directory of the target pane".to_string()
            }
            (Self::UploadDirCreate(error), Ja) => {
                format!("アップロードディレクトリの作成に失敗: {error}")
            }
            (Self::UploadDirCreate(error), En) => {
                format!("failed to create the upload directory: {error}")
            }
            (Self::UploadDirSymlink, Ja) => {
                "アップロード先がシンボリックリンクのため拒否しました".to_string()
            }
            (Self::UploadDirSymlink, En) => {
                "refused because the upload directory is a symbolic link".to_string()
            }
            (Self::UploadTargetSymlink, Ja) => {
                "既存のシンボリックリンクへの上書きは拒否しました".to_string()
            }
            (Self::UploadTargetSymlink, En) => {
                "refused to overwrite an existing symbolic link".to_string()
            }
            (Self::UploadPathResolve(error), Ja) => format!("パス解決に失敗: {error}"),
            (Self::UploadPathResolve(error), En) => format!("failed to resolve the path: {error}"),
            (Self::UploadWrite(error), Ja) => format!("ファイル書き込みに失敗: {error}"),
            (Self::UploadWrite(error), En) => format!("failed to write the file: {error}"),
            (Self::UploadTraversal, Ja) => "パス traversal が検出されました".to_string(),
            (Self::UploadTraversal, En) => "path traversal detected".to_string(),
            (Self::UploadNamesExhausted, Ja) => {
                "置き場に同じ名前のファイルが多すぎます（名前を変えて送ってください）".to_string()
            }
            (Self::UploadNamesExhausted, En) => {
                "too many files with the same name in the upload folder (send it under another name)"
                    .to_string()
            }
            (Self::UploadBodyIncomplete { expected, received }, Ja) => format!(
                "ファイルが途中で切れています（{expected} バイトのうち {received} バイトしか届いていません。送り直してください）"
            ),
            (Self::UploadBodyIncomplete { expected, received }, En) => format!(
                "the file was cut short (only {received} of {expected} bytes arrived; send it again)"
            ),
            (Self::UploadBodyStalled { secs }, Ja) => format!(
                "ファイルが {secs} 秒届かなかったので受け取りをやめました（通信を確かめて送り直してください）"
            ),
            (Self::UploadBodyStalled { secs }, En) => format!(
                "stopped receiving the file after nothing arrived for {secs}s (check the connection and send it again)"
            ),
            (Self::UploadBodyUnreadable(error), Ja) => {
                format!("ファイルを受け取れませんでした: {error}")
            }
            (Self::UploadBodyUnreadable(error), En) => {
                format!("failed to receive the file: {error}")
            }
            (Self::UploadMultipartUnterminated, Ja) => {
                "ファイルの終わりの区切りがありません（途中で切れた可能性があります。送り直してください）"
                    .to_string()
            }
            (Self::UploadMultipartUnterminated, En) => {
                "the upload has no closing boundary (it may have been cut short; send it again)"
                    .to_string()
            }
            (Self::TmuxSpawn(error), Ja) => format!("tmux コマンドの起動に失敗: {error}"),
            (Self::TmuxSpawn(error), En) => format!("failed to start the tmux command: {error}"),
            (Self::TmuxDrainThread { stream, error }, Ja) => {
                format!("{stream} drain スレッドの起動に失敗: {error}")
            }
            (Self::TmuxDrainThread { stream, error }, En) => {
                format!("failed to start the {stream} drain thread: {error}")
            }
            (Self::TmuxTimeout { command, secs }, Ja) => {
                format!("tmux {command} がタイムアウト（{secs}秒）")
            }
            (Self::TmuxTimeout { command, secs }, En) => {
                format!("tmux {command} timed out ({secs}s)")
            }
            (Self::TmuxWait(error), Ja) => format!("プロセスの待機に失敗: {error}"),
            (Self::TmuxWait(error), En) => format!("failed to wait for the process: {error}"),
            (Self::TmuxCaptureFailed(stderr), Ja) => {
                format!("tmux capture-pane がエラー: {stderr}")
            }
            (Self::TmuxCaptureFailed(stderr), En) => {
                format!("tmux capture-pane failed: {stderr}")
            }
            (Self::MethodNotAllowed, Ja) => "このメソッドには対応していない".to_string(),
            (Self::MethodNotAllowed, En) => "Method not allowed".to_string(),
            (Self::RouteRoleTooLow { required, current }, Ja) => format!(
                "この操作には {} 以上の role が必要（現在: {}）",
                required.as_str(),
                current.as_str()
            ),
            (Self::RouteRoleTooLow { required, current }, En) => format!(
                "this operation needs the {} role or higher (current: {})",
                required.as_str(),
                current.as_str()
            ),
            (Self::FileDenied(denial), Ja) => denial.message_ja().to_string(),
            (Self::FileDenied(denial), En) => denial.message_en().to_string(),
            // 英語は本文の `error_en`（#1084）と同じ文。理由は手を加えずに括弧へ入れる
            (Self::FileConflict(detail), Ja) => {
                let mut text =
                    "このファイルは他で変更されています。読み直してから編集をやり直してください"
                        .to_string();
                if !detail.is_empty() {
                    text.push_str(&format!("（{detail}）"));
                }
                text
            }
            (Self::FileConflict(detail), En) => {
                let mut text = "This file changed elsewhere; reload it and redo your edit".to_string();
                if !detail.is_empty() {
                    text.push_str(&format!(" ({detail})"));
                }
                text
            }
            (Self::FileBusyEditing, Ja) => {
                "Mac 側にこのファイルの未保存の編集があります。先に Mac で保存するか編集を取り消してください"
                    .to_string()
            }
            (Self::FileBusyEditing, En) => {
                "The Mac has unsaved edits to this file; save or discard them there first".to_string()
            }
            (Self::FileNotText, Ja) => {
                "この形式はスマホから編集できません（テキストファイルだけが編集できます）".to_string()
            }
            (Self::FileNotText, En) => {
                "This format cannot be edited from the phone (text files only)".to_string()
            }
            (Self::FileReadOnly, Ja) => "書き込みが許可されていないファイルです".to_string(),
            (Self::FileReadOnly, En) => "This file is not writable".to_string(),
            (Self::FileEtagMissing, Ja) => {
                "検証子（etag）が要ります。ファイルを読み直してから保存してください".to_string()
            }
            (Self::FileEtagMissing, En) => {
                "An etag is required; reload the file before saving".to_string()
            }
            (Self::FileBodyUnreadable(detail), Ja) => {
                format!("リクエストの本文が読めません（{detail}）")
            }
            (Self::FileBodyUnreadable(detail), En) => {
                format!("Could not read the request body ({detail})")
            }
            (Self::FileTooLarge(limit), Ja) => format!("{limit} バイトを超える内容は保存できません"),
            (Self::FileTooLarge(limit), En) => format!("Cannot save more than {limit} bytes"),
            (Self::FileAppRejected(detail), Ja) => {
                format!("Mac 側で保存できませんでした（{detail}）")
            }
            (Self::FileAppRejected(detail), En) => format!("The Mac could not save it ({detail})"),
            (Self::FileAppUnreachable(detail), Ja) => {
                format!("tako app に問い合わせできません: {detail}")
            }
            (Self::FileAppUnreachable(detail), En) => {
                format!("Could not reach the tako app: {detail}")
            }
            (Self::FileRemotePending(detail), Ja) => format!(
                "リモートへ送れませんでした。内容は退避したので、つながったら送り直せます（{detail}）"
            ),
            (Self::FileRemotePending(detail), En) => format!(
                "Could not reach the host; the content is stashed and can be pushed again once \
                 connected ({detail})"
            ),
            (Self::PreviewPaneUnavailable, Ja) => "プレビューペインを用意できなかった".to_string(),
            (Self::PreviewPaneUnavailable, En) => "could not prepare a preview pane".to_string(),
            (Self::FetchedFileLocationUnknown, Ja) => {
                "取得したファイルの置き場が分からない".to_string()
            }
            (Self::FetchedFileLocationUnknown, En) => {
                "the location of the fetched file is unknown".to_string()
            }
            (Self::ChangedBeforeSave, Ja) => "保存の直前に変わりました".to_string(),
            (Self::ChangedBeforeSave, En) => "it changed just before saving".to_string(),
            (Self::FileTextRequired, Ja) => "text が要ります".to_string(),
            (Self::FileTextRequired, En) => "text is required".to_string(),
            (Self::SshFolderRequired, Ja) => "SSH 先のフォルダを指定してください".to_string(),
            (Self::SshFolderRequired, En) => "specify a folder on an SSH host".to_string(),
            (Self::ShortcutRejected(e), Ja) => e.message_ja(),
            (Self::ShortcutRejected(e), En) => e.message_en(),
            (Self::ShortcutSave(error), Ja) => format!("ショートカットを保存できなかった: {error}"),
            (Self::ShortcutSave(error), En) => format!("Could not save the shortcut: {error}"),
            // 英語は本文の `error_en` と同じ文
            (Self::TasksUnavailable, Ja) => "この版にはタスクの画面が無い".to_string(),
            (Self::TasksUnavailable, En) => "Tasks are not available in this build".to_string(),
            (Self::TaskIdUnreadable, Ja) => "タスク id が読み取れない".to_string(),
            (Self::TaskIdUnreadable, En) => "cannot read the task id".to_string(),
            (Self::CardPaneRequired, Ja) => "pane（数値のペイン ID）が必要".to_string(),
            (Self::CardPaneRequired, En) => "pane (a numeric pane ID) is required".to_string(),
            (Self::CardIdUnreadable, Ja) => "カード id が読み取れない".to_string(),
            (Self::CardIdUnreadable, En) => "cannot read the card id".to_string(),
            (Self::CardIndexInvalid, Ja) => "index は 1 始まりの整数".to_string(),
            (Self::CardIndexInvalid, En) => {
                "index must be an integer starting at 1".to_string()
            }
            (Self::ResourceJobIdUnreadable, Ja) => "受付番号が読み取れない".to_string(),
            (Self::ResourceJobIdUnreadable, En) => "cannot read the job number".to_string(),
            (Self::ResourcePaneIdUnreadable, Ja) => "ペイン ID が読み取れない".to_string(),
            (Self::ResourcePaneIdUnreadable, En) => "cannot read the pane ID".to_string(),
            (Self::ResourcePriorityRequired, Ja) => {
                "priority（top / high / normal / low / default）が必要".to_string()
            }
            (Self::ResourcePriorityRequired, En) => {
                "priority (top / high / normal / low / default) is required".to_string()
            }
            (Self::SshHostRequired, Ja) => {
                "host が必要（`GET /api/ssh-hosts` の name を渡す）".to_string()
            }
            (Self::SshHostRequired, En) => {
                "host is required (pass a name from `GET /api/ssh-hosts`)".to_string()
            }
            (Self::SshHostInvalid, Ja) => {
                "host に使えない文字が入っている（英数と . - _ : @ [ ] % + のみ。\
                 ~/.ssh/config の Host 名を渡す）"
                    .to_string()
            }
            (Self::SshHostInvalid, En) => {
                "host contains characters that cannot be used (letters, digits and \
                 . - _ : @ [ ] % + only; pass a Host name from ~/.ssh/config)"
                    .to_string()
            }
            (Self::SshTargetInvalid, Ja) => format!(
                "target が不正（{}）",
                tako_core::remote_open::RemoteOpenTarget::values_hint()
            ),
            (Self::SshTargetInvalid, En) => format!(
                "invalid target ({})",
                tako_core::remote_open::RemoteOpenTarget::values_hint()
            ),
            (Self::SshTargetNotString, Ja) => format!(
                "target は文字列（{}）",
                tako_core::remote_open::RemoteOpenTarget::values_hint()
            ),
            (Self::SshTargetNotString, En) => format!(
                "target must be a string ({})",
                tako_core::remote_open::RemoteOpenTarget::values_hint()
            ),
            (Self::SshPaneNotNumeric, Ja) => {
                "pane は数値ペイン ID（一覧の id を渡す）".to_string()
            }
            (Self::SshPaneNotNumeric, En) => {
                "pane must be a numeric pane ID (pass an id from the list)".to_string()
            }
            (Self::SshPaneRequired, Ja) => {
                "target=pane は対象ペインが必要（`POST /api/panes/<id>/ssh` を使うか pane を渡す）"
                    .to_string()
            }
            (Self::SshPaneRequired, En) => {
                "target=pane needs a target pane (use `POST /api/panes/<id>/ssh` or pass pane)"
                    .to_string()
            }
            (Self::SshRemoteDirQuote, Ja) => "remote_dir に二重引用符は使えない".to_string(),
            (Self::SshRemoteDirQuote, En) => "remote_dir cannot contain double quotes".to_string(),
            (Self::SshAppUnavailableNote, Ja) => {
                "tako app が稼働していないので SSH 接続を開けない（Mac で tako を起動する）"
                    .to_string()
            }
            (Self::SshAppUnavailableNote, En) => {
                "cannot open an SSH connection because the tako app is not running \
                 (start tako on the Mac)"
                    .to_string()
            }
            (Self::SshCapabilityUnknownNote, Ja) => {
                "このペインを SSH 化できるか判定できない（Mac 側の tako が古い可能性がある）"
                    .to_string()
            }
            (Self::SshCapabilityUnknownNote, En) => {
                "cannot tell whether this pane can be turned into SSH \
                 (tako on the Mac may be outdated)"
                    .to_string()
            }
            (Self::SshPollNote, Ja) => {
                "/api/v2/panes の ssh_connect で接続の進み方と失敗の理由が読める".to_string()
            }
            (Self::SshPollNote, En) => {
                "ssh_connect in /api/v2/panes shows how the connection is going and why it failed"
                    .to_string()
            }
        }
    }

    /// 従来の `String` の口が返す文（日本語）
    pub fn into_ja(self) -> String {
        self.text_in(Lang::Ja)
    }

    /// 「無効なパラメータ: 」の断りへ載せる（表示言語で組む）
    pub fn invalid(self) -> DispatchError {
        DispatchError::InvalidParams(self.to_string())
    }

    /// 前置きの無い理由の文として載せる（表示言語で組む）
    pub fn operation(self) -> DispatchError {
        DispatchError::Operation(self.to_string())
    }

    /// daemon の admin API の本文の `kind`（頼んだ側が組み直せる断りだけ。それ以外は `None`）
    pub fn admin_kind(&self) -> Option<&'static str> {
        match self {
            Self::DeviceNotRegistered(_) => Some(KIND_DEVICE_NOT_REGISTERED),
            Self::UpgradeRequiresGui => Some(crate::remote_role::DENY_UPGRADE_REQUIRES_GUI),
            _ => None,
        }
    }

    /// daemon の admin API が断るときの本文。`error` は daemon の表示言語（起動した時点で決まる。
    /// 日本語表示は修正前とバイト一致。旧版の頼み手はこれをそのまま出す）で、頼んだ側が組み直せる
    /// 断りは `kind`（と端末の `device_id`）も添える（[`Self::from_admin_body`] が読み、呼び手の
    /// 表示言語で組み直す）
    pub fn admin_body(&self) -> serde_json::Value {
        let mut body = serde_json::json!({ "error": self.to_string() });
        if let Some(kind) = self.admin_kind() {
            body["kind"] = serde_json::json!(kind);
        }
        if let Self::DeviceNotRegistered(id) = self {
            body["device_id"] = serde_json::json!(id);
        }
        body
    }

    /// PWA の API（層①・層②の認可ほか）が断るときの本文。`error` は daemon の表示言語の文で、接続元検証の
    /// 断りだけ `kind`（[`KIND_PEER_UNVERIFIED`]）と理由コードの `code` を添える（#2786。起動時の自己疎通が
    /// 字面に依らず読む = `remote_self_check::peer_reject_of_body`）。それ以外は `{"error": …}` のまま
    pub fn http_body(&self) -> serde_json::Value {
        let mut body = serde_json::json!({ "error": self.to_string() });
        if let Self::PeerUnverified(reject) = self {
            body["kind"] = serde_json::json!(KIND_PEER_UNVERIFIED);
            body["code"] = serde_json::json!(reject.code());
        }
        body
    }

    /// ファイル API・人がやること・コマンドカードの断りの本文（`error` = 表示言語・`error_en` = 英語・
    /// `kind`。PWA は `kind` で出し分け `error` を表示する）。キーの並びは #2365 より前と同じ
    pub fn kind_body(&self, kind: &str) -> serde_json::Value {
        self.kind_body_in(tako_core::i18n::lang(), kind)
    }

    /// [`Self::kind_body`] の表示言語を明示する形（日本語は #2365 より前の本文とバイト一致）
    pub fn kind_body_in(&self, lang: Lang, kind: &str) -> serde_json::Value {
        serde_json::json!({
            "error": self.text_in(lang),
            "error_en": self.text_in(Lang::En),
            "kind": kind,
        })
    }

    /// daemon の admin API の断りの本文を読む（[`Self::admin_kind`] の逆。`kind` が無い・知らない
    /// ものは `error` をそのまま載せる）
    pub fn from_admin_body(body: &serde_json::Value) -> DaemonMessage {
        let kind = body["kind"].as_str();
        if kind == Some(KIND_DEVICE_NOT_REGISTERED) {
            if let Some(id) = body["device_id"].as_str() {
                return DaemonMessage::Refusal(Box::new(Self::DeviceNotRegistered(id.to_string())));
            }
        }
        if kind == Some(crate::remote_role::DENY_UPGRADE_REQUIRES_GUI) {
            return DaemonMessage::Refusal(Box::new(Self::UpgradeRequiresGui));
        }
        match body["error"].as_str() {
            Some(text) => DaemonMessage::Text(text.to_string()),
            None => DaemonMessage::Missing,
        }
    }
}

/// pid の正体を確かめられずに停止を中止したときの共通の前置き（正規経路と stale 経路の 1 実装。#329 / #1401）。
/// 診断ログではなく操作の結果なので、何を中止したのかを最初に言う
fn pid_identity_prefix(pid: u32, lang: Lang) -> String {
    match lang {
        Lang::Ja => format!(
            "PID {pid} が tako remote serve であることを確認できません\
             （PID 再利用または検証コマンド実行不能）。安全のため停止操作を中止しました。"
        ),
        Lang::En => format!(
            "cannot confirm that PID {pid} is tako remote serve (the PID was reused, or the check \
             command could not run). Stopped nothing, to be safe."
        ),
    }
}

/// [`RemoteRefusal::StopIntentNotCleared`] の前に載せる stop 自体の断り（無ければ空。在れば同じ言語の文 + 改行。#3112）
fn prior_line(prior: Option<&RemoteRefusal>, lang: Lang) -> String {
    prior.map_or_else(String::new, |p| format!("{}\n", p.text_in(lang)))
}

impl ShutdownReject {
    /// 表示言語を明示しての文言（(バリアント, 言語) の網羅 match。日本語は #2365 より前とバイト一致）
    pub fn text_in(&self, lang: Lang) -> String {
        use Lang::{En, Ja};
        match (self, lang) {
            (Self::TokenMissing, Ja) => "管理トークンも無い".to_string(),
            (Self::TokenMissing, En) => "there is no admin token either".to_string(),
            (Self::TokenUnreadable(error), Ja) => format!("管理トークンを読めない（{error}）"),
            (Self::TokenUnreadable(error), En) => format!("cannot read the admin token ({error})"),
            (Self::NoListenerRecord, Ja) => "待ち受けの記録が無い".to_string(),
            (Self::NoListenerRecord, En) => "there is no record of the listener".to_string(),
            (Self::Unreachable { endpoint, error }, Ja) => {
                format!("daemon へ届かない ({endpoint}): {error}")
            }
            (Self::Unreachable { endpoint, error }, En) => {
                format!("cannot reach the daemon ({endpoint}): {error}")
            }
            (Self::NoHeaderBoundary, Ja) => "daemon の応答が不正（ヘッダ境界なし）".to_string(),
            (Self::NoHeaderBoundary, En) => {
                "invalid daemon response (no header boundary)".to_string()
            }
            (Self::NoStatusLine, Ja) => "daemon の応答が不正（ステータス行なし）".to_string(),
            (Self::NoStatusLine, En) => "invalid daemon response (no status line)".to_string(),
            (Self::TokenMismatch, Ja) => "管理トークンが合わない (401)".to_string(),
            (Self::TokenMismatch, En) => "the admin token does not match (401)".to_string(),
            (Self::NoShutdownRoute, Ja) => {
                "停止要求の受け口が無い (404。#1599 より前の daemon か、tako 以外)".to_string()
            }
            (Self::NoShutdownRoute, En) => {
                "there is no stop endpoint (404: a daemon older than #1599, or not tako)"
                    .to_string()
            }
            (Self::NotAccepted(status), Ja) => {
                format!("daemon が畳む要求を受け付けなかった ({status})")
            }
            (Self::NotAccepted(status), En) => {
                format!("the daemon did not accept the shutdown request ({status})")
            }
            (Self::BodyUnparsable(error), Ja) => format!("daemon の応答を解釈できない: {error}"),
            (Self::BodyUnparsable(error), En) => {
                format!("cannot parse the daemon response: {error}")
            }
            (Self::NoAcceptMark, Ja) => "daemon の応答に受け付けた印が無い".to_string(),
            (Self::NoAcceptMark, En) => {
                "the daemon response has no sign that it accepted".to_string()
            }
            (Self::NoPid, Ja) => "daemon の応答に pid が無い".to_string(),
            (Self::NoPid, En) => "the daemon response has no pid".to_string(),
            (Self::OtherDaemon { pid, expected }, Ja) => format!(
                "畳むと答えたのは別の daemon（PID {pid}）で、確かめた PID {expected} ではない"
            ),
            (Self::OtherDaemon { pid, expected }, En) => format!(
                "the daemon that agreed to shut down is another one (PID {pid}), \
                 not the confirmed PID {expected}"
            ),
        }
    }
}

/// 子の `tako remote serve`（`remote::run_daemon`）が起動の前に断った理由（#2365 の続き）。
///
/// 子は親（`remote::spawn_daemon`）が env [`crate::remote::SERVE_REFUSAL_ENV`] で頼んだときだけ、これを
/// 印つきの JSON 1 行で stderr へ渡す（[`crate::remote::serve_failure_text`]）。親は型へ戻して
/// [`RemoteRefusal::DaemonServeRefused`] にし、利用者へ返す口は親の表示言語、自動復帰の記録は日本語で文にする。
/// 頼まれていない（手で叩いた・旧版の親）ときの子の文は従来どおり（器の門 = #2771 は子の表示言語、それ以外は
/// #2365 より前の日本語の固定文とバイト一致）。
/// 中に入る OS のエラー文と tailscale の状態名は言語に依らずそのまま載せる
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ServeRefusal {
    /// `TAKO_REMOTE_ENDPOINT=unix` をこの OS で頼まれた（Unix domain socket の serve target が無い）
    EndpointUnixUnsupported,
    /// `TAKO_REMOTE_ENDPOINT` の値を読めない
    EndpointInvalid { value: String },
    /// 待ち受けの socket のパスが OS の上限より長い
    SocketPathTooLong {
        bytes: usize,
        limit: usize,
        path: String,
    },
    /// 待ち受けの socket で別の daemon が応答している
    SocketBusy { path: String },
    /// ポートファイルを書けない（OS のエラー文）
    PortFileUnwritable { error: String },
    /// 画面を外から読める器が無い（門は `remote_backend_gate`。#2771。文は [`RemoteRefusal::DaemonNoScreenCapture`]
    /// と同じ）。`container` はこの OS の器の名前、`label` はいまの永続バックエンド
    NoScreenCapture { container: String, label: String },
    /// 隔離中に本物の tailscale の serve を張らなかった（[`RemoteRefusal::IsolatedServe`] と同じ文）
    IsolatedServe,
    /// Tailscale の setup の不足項目がある
    TailscaleSetupIncomplete {
        missing: Vec<crate::tailscale::MissingItem>,
    },
    /// tailscale CLI のパスを決められない
    TailscaleCliUnresolved,
    /// ts.net の URL を決められない
    TsNetUrlUnresolved,
    /// tailscale serve に tako でない向き先の設定がある
    ServeOccupied { target: String },
    /// tailscale serve に tako の管理外の形の設定がある（パス分けハンドラ等）
    ServeForeign,
    /// PID ファイルを書けない（OS のエラー文）
    PidFileUnwritable { error: String },
    /// 管理トークンのファイルを書けない（OS のエラー文）
    TokenFileUnwritable { error: String },
    /// 公開 URL のファイルを書けない（OS のエラー文）
    UrlFileUnwritable { error: String },
    /// tailscale serve から待ち受けへ届かない（HTTP 502）。`port` が無いのは Unix domain socket
    BackendUnreachable { target: String, port: Option<u16> },
}

impl ServeRefusal {
    /// 表示言語を明示しての文言（(バリアント, 言語) の網羅 match。日本語は #2365 より前とバイト一致）
    pub fn text_in(&self, lang: Lang) -> String {
        use crate::remote::ENDPOINT_ENV;
        use Lang::{En, Ja};
        match (self, lang) {
            (Self::EndpointUnixUnsupported, Ja) => format!(
                "{ENDPOINT_ENV}=unix はこの OS では使えません（Unix domain socket の\
                 serve target が無いため）。指定を外すとループバック TCP で待ち受けます"
            ),
            (Self::EndpointUnixUnsupported, En) => format!(
                "{ENDPOINT_ENV}=unix is not available on this OS (it has no Unix domain socket \
                 serve target). Remove the setting to listen on loopback TCP"
            ),
            (Self::EndpointInvalid { value }, Ja) => {
                format!("{ENDPOINT_ENV} の値が不正です: {value}（tcp | unix）")
            }
            (Self::EndpointInvalid { value }, En) => {
                format!("invalid value for {ENDPOINT_ENV}: {value} (tcp | unix)")
            }
            (Self::SocketPathTooLong { bytes, limit, path }, Ja) => format!(
                "socket パスが長すぎます（{bytes} バイト、上限 {limit}）。\
                 TAKO_REMOTE_STATE_DIR でより短いパスを指定してください: {path}"
            ),
            (Self::SocketPathTooLong { bytes, limit, path }, En) => format!(
                "the socket path is too long ({bytes} bytes, limit {limit}). \
                 Set a shorter path with TAKO_REMOTE_STATE_DIR: {path}"
            ),
            (Self::SocketBusy { path }, Ja) => {
                format!("別の daemon が既にこの socket で稼働中です: {path}")
            }
            (Self::SocketBusy { path }, En) => {
                format!("another daemon is already running on this socket: {path}")
            }
            (Self::PortFileUnwritable { error }, Ja) => {
                format!("ポートファイルの書き出しに失敗: {error}")
            }
            (Self::PortFileUnwritable { error }, En) => {
                format!("failed to write the port file: {error}")
            }
            (Self::NoScreenCapture { container, label }, _) => {
                no_screen_capture_text(container, label, lang)
            }
            (Self::IsolatedServe, _) => RemoteRefusal::IsolatedServe.text_in(lang),
            (Self::TailscaleSetupIncomplete { missing }, Ja) => format!(
                "Tailscale のセットアップが完了していないため、remote サーバーを起動できません。\n\
                 不足項目:\n{}\n\
                 `tako remote setup` を実行してください。",
                missing_lines(missing, lang)
            ),
            (Self::TailscaleSetupIncomplete { missing }, En) => format!(
                "Tailscale is not fully set up, so the remote server cannot start.\n\
                 Missing:\n{}\n\
                 Run `tako remote setup`.",
                missing_lines(missing, lang)
            ),
            (Self::TailscaleCliUnresolved, Ja) => "tailscale CLI パスを解決できない".to_string(),
            (Self::TailscaleCliUnresolved, En) => {
                "cannot resolve the path of the tailscale CLI".to_string()
            }
            (Self::TsNetUrlUnresolved, Ja) => "ts.net URL を解決できない".to_string(),
            (Self::TsNetUrlUnresolved, En) => "cannot resolve the ts.net URL".to_string(),
            (Self::ServeOccupied { target }, Ja) => format!(
                "tailscale serve に既存の設定があります（HTTPS:443 → {target}）。\
                 ユーザー設定を壊さないため上書きしません。tako の以前の設定の残骸で\
                 あれば `tailscale serve --https=443 off` で解除してください"
            ),
            (Self::ServeOccupied { target }, En) => format!(
                "tailscale serve already has a setting (HTTPS:443 → {target}). It is not \
                 overwritten, to keep your setting. If it is left over from an earlier tako, \
                 remove it with `tailscale serve --https=443 off`"
            ),
            (Self::ServeForeign, Ja) => {
                "tailscale serve に tako 管理外の設定があります（パス分けハンドラ等）。\
                 上書きを避けるため起動を中止しました。`tailscale serve status` で確認してください"
                    .to_string()
            }
            (Self::ServeForeign, En) => "tailscale serve has a setting that tako does not manage \
                 (path handlers or similar). Start was stopped so that it is not overwritten. \
                 Check it with `tailscale serve status`"
                .to_string(),
            (Self::PidFileUnwritable { error }, Ja) => {
                format!("PID ファイルの書き出しに失敗: {error}")
            }
            (Self::PidFileUnwritable { error }, En) => {
                format!("failed to write the PID file: {error}")
            }
            (Self::TokenFileUnwritable { error }, Ja) => {
                format!("トークンファイルの書き出しに失敗: {error}")
            }
            (Self::TokenFileUnwritable { error }, En) => {
                format!("failed to write the token file: {error}")
            }
            (Self::UrlFileUnwritable { error }, Ja) => {
                format!("URL ファイルの書き出しに失敗: {error}")
            }
            (Self::UrlFileUnwritable { error }, En) => {
                format!("failed to write the URL file: {error}")
            }
            (Self::BackendUnreachable { target, port }, Ja) => {
                let common = format!(
                    "tailscale serve は HTTPS:443 → {target} を向いていますが、tailscaled が\
                     その待ち受け先へ接続できていません（HTTP 502）。"
                );
                match port {
                    None => format!(
                        "{common}\n\
                         macOS の GUI 版 Tailscale（Tailscale.app のシステム拡張）はサンドボックスのため\
                         **どの Unix domain socket も dial できません**（実測 #1038）。\n\
                         次の一手: `{ENDPOINT_ENV}=unix` の指定を外して `tako remote stop && tako remote start` を\
                         実行してください（既定のループバック TCP なら GUI 版でも通ります）。"
                    ),
                    Some(port) => format!(
                        "{common}\n\
                         次の一手: 127.0.0.1:{port} に別のプロセスが割り込んでいないか\
                         （`tako remote status` の endpoint と `tailscale serve status` の向き先が一致するか）、\
                         `tailscale serve --https=443 off` で設定を消してから `tako remote start` をやり直してください。"
                    ),
                }
            }
            (Self::BackendUnreachable { target, port }, En) => {
                let common = format!(
                    "tailscale serve points HTTPS:443 to {target}, but tailscaled cannot connect \
                     to that listener (HTTP 502)."
                );
                match port {
                    None => format!(
                        "{common}\n\
                         The GUI Tailscale for macOS (the Tailscale.app system extension) is sandboxed \
                         and **cannot dial any Unix domain socket** (measured in #1038).\n\
                         Next step: remove the `{ENDPOINT_ENV}=unix` setting and run \
                         `tako remote stop && tako remote start` (the default loopback TCP works with \
                         the GUI version too)."
                    ),
                    Some(port) => format!(
                        "{common}\n\
                         Next step: check that no other process took 127.0.0.1:{port} (that the endpoint \
                         in `tako remote status` matches the target in `tailscale serve status`), then \
                         remove the setting with `tailscale serve --https=443 off` and run \
                         `tako remote start` again."
                    ),
                }
            }
        }
    }
}

/// 画面を外から読める器が無い断りの文（#2771）。門の型（[`RemoteRefusal::DaemonNoScreenCapture`]）と、子がそれを
/// 親へ渡す型（[`ServeRefusal::NoScreenCapture`]）が同じ文を出す（言語の網羅 match）
fn no_screen_capture_text(container: &str, label: &str, lang: Lang) -> String {
    match lang {
        Lang::Ja => format!(
            "リモートサーバーはペインの画面を tako の外から読むので、画面を読める器（{container}）が要ります\
             （いまの永続バックエンド: {label}）。入っていなければ `tako setup deps install` で入れてから、\
             もう一度 `tako remote start` を実行してください"
        ),
        Lang::En => format!(
            "The remote server reads pane screens from outside tako, so it needs a session container \
             that can capture them ({container}; current persistence backend: {label}). If it is not \
             installed, run `tako setup deps install`, then run `tako remote start` again"
        ),
    }
}

/// 不足項目の行（`  - ` で始まる 1 項目 1 行。日本語は #2365 より前とバイト一致）
fn missing_lines(missing: &[crate::tailscale::MissingItem], lang: Lang) -> String {
    missing
        .iter()
        .map(|m| format!("  - {}", m.describe_in(lang)))
        .collect::<Vec<_>>()
        .join("\n")
}

impl std::fmt::Display for ServeRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text_in(tako_core::i18n::lang()))
    }
}

impl std::error::Error for ServeRefusal {}

impl DaemonMessage {
    /// 表示言語を明示しての文言。日本語は #2365 より前とバイト一致
    pub fn text_in(&self, lang: Lang) -> String {
        match (self, lang) {
            (Self::Refusal(r), _) => r.text_in(lang),
            // daemon の文は手を加えずに載せる
            (Self::Text(text), _) => text.clone(),
            (Self::Missing, Lang::Ja) => "不明なエラー".to_string(),
            (Self::Missing, Lang::En) => "unknown error".to_string(),
        }
    }
}

impl AppVia {
    /// 「…は app 経由のみ」の操作の名前（[`Self::Plain`] は括弧を付けないので `None`）。
    /// 日本語は #2365 より前の固定文とバイト一致（close だけ英単語の後ろに空白が入っていた）
    pub fn what_in(self, lang: Lang) -> Option<&'static str> {
        use Lang::{En, Ja};
        match (self, lang) {
            (Self::Plain, _) => None,
            (Self::Input, Ja) => Some("リモートからの入力"),
            (Self::Input, En) => Some("remote input"),
            (Self::Respond, Ja) => Some("リモートからの承認応答"),
            (Self::Respond, En) => Some("answering dialogs remotely"),
            (Self::Close, Ja) => Some("リモートからの close "),
            (Self::Close, En) => Some("closing panes remotely"),
            (Self::TabNew, Ja) => Some("リモートからのタブ作成"),
            (Self::TabNew, En) => Some("creating tabs remotely"),
            (Self::MasterLaunch, Ja) => Some("リモートからの master 起動"),
            (Self::MasterLaunch, En) => Some("launching a master remotely"),
            (Self::Tasks, Ja) => Some("タスクの操作"),
            (Self::Tasks, En) => Some("task operations"),
            (Self::Cards, Ja) => Some("コマンドカードの操作"),
            (Self::Cards, En) => Some("command card operations"),
            (Self::Resources, Ja) => Some("順番待ちの操作"),
            (Self::Resources, En) => Some("queue operations"),
            (Self::SshHosts, Ja) => Some("SSH ホスト一覧"),
            (Self::SshHosts, En) => Some("listing SSH hosts"),
            (Self::SshOpen, Ja) => Some("リモートからの SSH 接続"),
            (Self::SshOpen, En) => Some("opening SSH connections remotely"),
        }
    }
}

impl ScrollbackCause {
    /// 表示言語を明示しての文言（日本語は #2365 より前とバイト一致）
    pub fn text_in(&self, lang: Lang) -> String {
        match self {
            Self::NoCapture => crate::reach::no_detached_capture_note_in(lang),
            Self::Backend(e) => e.text_in(lang),
        }
    }
}

impl std::fmt::Display for RemoteRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text_in(tako_core::i18n::lang()))
    }
}

impl std::error::Error for RemoteRefusal {}
