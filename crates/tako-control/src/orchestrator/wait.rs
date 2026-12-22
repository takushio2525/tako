//! orchestrator::wait — worker 完了待ちポーリングの一元実装（#83）
//!
//! MCP（`tako_orchestrator_run`）と CLI（`tako orchestrator run` / `watch`）に
//! 重複していたポーリング状態機械をここへ一本化する。Request の実行手段は
//! トランスポートごとに異なる（MCP = dispatch チャネル往復、CLI = IPC 往復）ため、
//! `exec` クロージャとして注入する。
//!
//! sleep を含む同期ブロッキング関数群なので **UI スレッドから呼ばないこと**
//! （MCP ハンドラスレッド / CLI プロセスで呼ぶ）。
//!
//! 判定ヒューリスティック（`screen_looks_busy` / `screen_looks_idle`）は
//! worker「完了」監視用で、`claude_tui` の送達確認用パターンとは目的が異なるため
//! ここに置く（dispatch の idle 補正も本モジュールを参照する）。
//!
//! ## 非同期 run レジストリ（#121）
//!
//! `RunRegistry` は進行中・完了済みの run をプロセス内でグローバルに追跡する。
//! `run_start` で spawn + バックグラウンドポーリングを開始し、`run_status` で
//! 進捗を照会、`run_result` で完了した結果を回収（+ auto_close）する。
//! MCP コール中断で run が孤児化しない（ポーリングスレッドが独立して完走する）。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tako_core::agent_support::Agent;

use crate::protocol::Request;

/// Request 実行係（MCP: `McpSession::exec`、CLI: `send_request`）。
/// Err は「tako へ届かなかった」（IPC 断・再起動中）を含む
pub type Exec<'a> = &'a mut dyn FnMut(Request) -> Result<Value, String>;

/// 完了待ちポーリングの設定
pub struct WatchOptions {
    /// 監視対象 worker のペイン ID
    pub pane_id: u64,
    /// claude の session ID（あれば agents 一次シグナルの精度が上がる）
    pub session_id: Option<String>,
    /// tmux session 名（pane 消滅・IPC 断時のフォールバック追跡。
    /// 生存していれば gone を取り消す = tako 再起動時の誤検知防止）
    pub tmux_session: Option<String>,
    /// None = 無期限（watch の既定）
    pub timeout: Option<Duration>,
    /// ループ開始前の初期待機（run は claude 起動 + プロンプト送達の 20 秒、watch は 0）
    pub initial_delay: Duration,
    /// ポーリング間隔（本番 5 秒。テストは ZERO）
    pub interval: Duration,
}

/// 完了待ちの結果
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WatchOutcome {
    /// worker が入力待ち（= 完了）になった。`ctx_percent` は取得できた場合のみ
    Idle { ctx_percent: Option<u64> },
    /// worker が質問/確認ダイアログ待ちで停止した（#267）。
    /// Idle と同じく入力待ちだが、master 側の対応が異なる
    Question { ctx_percent: Option<u64> },
    /// worker が permission ダイアログ（ツール実行の承認要求）で停止した（#319）。
    /// master は `tako orchestrator respond` で応答する
    PermissionWaiting { permission_dialog: Value },
    /// worker が permission 以外の選択肢ダイアログで停止した（#748）。
    /// `/model` のモデル選択・`/mcp` の一覧・plan モードの実行確認・
    /// AskUserQuestion の質問など。`choice_dialog` は
    /// `claude_tui::ChoiceDialog::to_json()` と同じ形（種別・選択肢・ハイライト）で、
    /// master は `tako orchestrator respond` に番号かラベルを渡して解除する
    ChoiceWaiting { choice_dialog: Value },
    /// worker が異常（API エラー・usage limit 等）で停止した（#157）。
    /// `detail` は検知パターンにマッチした画面上の行
    Error {
        kind: WorkerErrorKind,
        detail: String,
        /// #757: `login_expired` のときの対象アカウント
        /// （`{config_dir, is_default, account}`。dispatch が逆引きした結果）。
        /// 種別がほかのときや逆引きできなかったときは `None`
        account: Option<Value>,
    },
    /// worker が停滞: 実行中子プロセスなし + 画面不変（#224）
    Stalled { detail: String },
    /// worker のエージェント CLI プロセスが死んだ（#390。SIGSEGV 等の突然死）。
    /// tmux セッション（シェル）は生存しているがエージェントの子プロセスが消えた状態。
    /// `resume_command` はレジストリの session ID から組み立てた復旧コマンド
    /// （session ID 未保持なら None）。自動 resume はしない（クラッシュループの
    /// 危険と master の判断を奪わないため。復旧は master が resume_command を実行）
    AgentDead { resume_command: Option<String> },
    /// ペインも tmux session も消滅した
    Gone,
    /// タイムアウトに達した（worker は動き続けている可能性がある）
    Timeout,
}

/// worker 画面から検知した異常停止の種別（#157）。
/// 種別ごとの復帰手段が異なるため、master の自動リカバリの分岐点になる
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerErrorKind {
    /// API エラー（接続断・タイムアウト等）で停止。続行指示の再送で復帰できることが多い
    ApiError,
    /// usage limit 到達で停止（claude の 5h/週次、codex のクレジット）。解除時刻まで待つ必要がある
    UsageLimit,
    /// rate limit 起因の選択ダイアログ（codex のモデル切替提案等）で停止。選択肢への応答で復帰できる
    LimitDialog,
    /// **エージェント CLI の起動そのものが失敗している**（#983 の変更 3）。
    /// 未認証・起動直後の異常終了・ローカル runtime 不在など。
    /// 分類済みの理由と次の一手は `detail` に入る（組み立ては
    /// `orchestrator::agent_cli::AgentCliError::message_in`）
    LaunchFailed,
    /// **時間では解けない利用阻害**で停止（#1106）。座席種別・管理者による無効化・
    /// グループ枠 $0・クレジットの要求・追加利用ぶんの枯渇・組織でのサービス無効。
    /// `UsageLimit` と分けてあるのは助言が正反対になるため —— 待っても解けないので、
    /// 管理者 / プラン / クレジットの対処（= 人）が要る。
    /// 文言の正本は `tako_core::limit_resume::entitlement_block_line`
    EntitlementBlocked,
    /// **ログインが失効した**（#757）。OAuth のリフレッシュトークンが無効化され、
    /// ユーザーが `/login` をやり直すまで 1 リクエストも通らない状態。
    ///
    /// `ApiError` と分けてあるのは助言が正反対になるため —— 実観測では
    /// `API Error: Unable to connect to API (ENOTFOUND / ECONNRESET)` として現れるので
    /// 従来は `resume`（続行ナッジ）を返していたが、**何度ナッジしても永久に復帰しない**
    /// （2026-08-01 / 08-03 / 08-05 に 3 回、master が誤診して空回りした）。
    /// `LaunchFailed` とも分けてある: あちらは「まだ一度も起動できていない」worker で、
    /// こちらは**動いていた worker が途中で失効した**（文脈は残っているので、
    /// 再ログイン後は同じペインで続けられる）。
    /// 文言の正本は `orchestrator::agent_cli::login_expired_line`（仕様は FR-2.39）
    LoginExpired,
    /// **起動も送達も成立したのに、agent 側の理由で実行が始まらなかった**（#1034）。
    ///
    /// 実測はアカウントの適格性の検証待ち（agy）。`LaunchFailed` と分けてあるのは
    /// **時間で解ける**ため —— 導入もログインも直す必要が無く、少し待って
    /// spawn し直せば通る。`UsageLimit` とも違い、待つべき解除時刻が存在しない
    ExecutionRefused,
}

impl WorkerErrorKind {
    /// 全種別（往復・prompt の記載漏れを網羅検査するため）
    pub const ALL: [Self; 7] = [
        Self::ApiError,
        Self::UsageLimit,
        Self::LimitDialog,
        Self::LaunchFailed,
        Self::EntitlementBlocked,
        Self::LoginExpired,
        Self::ExecutionRefused,
    ];

    /// JSON / イベント行に載せる機械可読 slug
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ApiError => "api_error",
            Self::UsageLimit => "usage_limit",
            Self::LimitDialog => "limit_dialog",
            Self::LaunchFailed => "launch_failed",
            Self::EntitlementBlocked => "entitlement_blocked",
            Self::LoginExpired => "login_expired",
            Self::ExecutionRefused => "execution_refused",
        }
    }

    /// slug からの復元（watch が dispatch 応答の error.kind を読む用）
    pub fn from_slug(s: &str) -> Option<Self> {
        match s {
            "api_error" => Some(Self::ApiError),
            "usage_limit" => Some(Self::UsageLimit),
            "limit_dialog" => Some(Self::LimitDialog),
            "launch_failed" => Some(Self::LaunchFailed),
            "entitlement_blocked" => Some(Self::EntitlementBlocked),
            "login_expired" => Some(Self::LoginExpired),
            "execution_refused" => Some(Self::ExecutionRefused),
            _ => None,
        }
    }

    /// master 向けの推奨リカバリアクション（worker_status の JSON にそのまま載せる）
    pub fn recommended_action(self) -> &'static str {
        match self {
            // 続行指示（「続けて」等）を send_input すれば復帰できることが多い
            Self::ApiError => "resume",
            // 解除時刻まで待ってから続行指示する（即時再送しても弾かれる）
            Self::UsageLimit => "wait_reset",
            // ダイアログの選択肢に応答する（send_input でキー送信）
            Self::LimitDialog => "respond_dialog",
            // 起動が成立していないので、続行指示も待機も効かない。
            // detail の次の一手（導入 / ログイン / runtime 起動）を先にやる
            Self::LaunchFailed => "fix_launch",
            // **時間では解けない**（#1106）。ナッジも待機も respawn も効かないので、
            // 管理者 / プラン / クレジットの対処をユーザーへ伝えるのが唯一の前進
            Self::EntitlementBlocked => "needs_human",
            // #757: **resume では絶対に解けない**（実観測で 3 回空回りした）。
            // 待っても・ナッジしても・respawn しても同じ壁に当たるので、
            // ユーザーに `/login` をやり直してもらうのが唯一の前進。
            // `needs_human` と分けてあるのは「誰が何をすれば直るか」が違うため ——
            // 管理者やプランの話ではなく**本人が 1 コマンド打てば直る**ので、
            // master は対象アカウント（`error.config_dir` / `error.account`）を添えて依頼する
            Self::LoginExpired => "relogin",
            // #1034: 一時的な拒否なので**再試行が正解**。作業は 1 文字も進んでいないので
            // 同じ指示をそのまま渡し直してよい（続行ナッジでは復帰しない = ターンが
            // そもそも始まっていないため、spawn し直す側）
            Self::ExecutionRefused => "retry_spawn",
        }
    }
}

/// worker が完了（idle）または消滅（gone）するまでブロックする。
///
/// 判定は `OrchestratorWorkerStatus` を `interval` ごとに呼び、agents 一次シグナル
/// （明示 session_id or 自動解決）なら 3 回、画面推定フォールバックなら 8 回の
/// idle 連続で完了とみなす（サブエージェント完了瞬間の一時 idle 誤検知対策）。
/// gone は 2 回連続で確定するが、`tmux_session` が生存していれば取り消す
/// （tako 再起動中はペイン一覧が空になるため）。
///
/// 停止確定時に画面へ既知のエラーパターン（API エラー・usage limit 等）があれば
/// `Idle` ではなく `Error` を返す（#157）。error 状態（status = "error"）も
/// 「worker が止まっている」ことに変わりはないため idle と同じ streak で確定する。
///
/// `progress` が Some のとき、ポーリングごとに中間状態を更新する（#121 の非同期 run 用）
pub fn wait_for_worker(
    exec: Exec,
    opts: &WatchOptions,
    progress: Option<&Arc<Mutex<RunSnapshot>>>,
) -> WatchOutcome {
    let start = Instant::now();
    let mut deadline = opts.timeout.map(|t| start + t);
    // #2426: spawn が起動待ちを返した run（進捗が `launch_waiting` から始まる = `run_start`）には
    // まだ agent が居ない。初期待ち（agent の起動 + 依頼文の送達）は起きてから置くので先に寝ず、
    // 待っている間は `interval` ごとに読む（先に寝ると、起きた後も閉じられた後も初期待ちのあいだ
    // 進捗が起動待ちのまま残り、起きた直後の待ちも初期待ちの残りぶんへ縮む）
    let started_waiting = progress.is_some_and(|snap| {
        snap.lock()
            .is_ok_and(|s| s.worker_status == "launch_waiting")
    });
    if !started_waiting {
        std::thread::sleep(opts.initial_delay);
    }

    let mut idle_streak: u32 = 0;
    let mut gone_streak: u32 = 0;
    let mut stalled_streak: u32 = 0;
    let mut agent_dead_streak: u32 = 0;
    // #2413: メモリの逼迫で起動を待たされていた（起きたら起動直後の待ちをやり直す）
    let mut launch_waited = started_waiting;

    loop {
        if let Some(dl) = deadline {
            if Instant::now() >= dl {
                return WatchOutcome::Timeout;
            }
        }

        let result = exec(Request::OrchestratorWorkerStatus {
            pane_id: Some(opts.pane_id),
            session_id: opts.session_id.clone(),
            tmux_session: opts.tmux_session.clone(),
            worker: None,
        });

        match result {
            Ok(val) => {
                let status = val["status"].as_str().unwrap_or("unknown");
                // #2413: 起動を待たされている = agent はまだ居ない（画面は素のシェル）。完了と読まず、
                // 待ちの間は時間切れの時計も止める（起きてから `timeout` を数える）
                if status == "launch_waiting" {
                    if let Some(snap) = progress {
                        if let Ok(mut s) = snap.lock() {
                            s.worker_status = status.to_string();
                            s.elapsed_secs = start.elapsed().as_secs();
                        }
                    }
                    idle_streak = 0;
                    gone_streak = 0;
                    stalled_streak = 0;
                    agent_dead_streak = 0;
                    launch_waited = true;
                    deadline = opts.timeout.map(|t| Instant::now() + t);
                    std::thread::sleep(opts.interval);
                    continue;
                }
                // 待っている間に閉じられた（gone）は起きたのではない（下の gone の判定へ進む）
                if status != "gone" && std::mem::take(&mut launch_waited) {
                    // 起きた直後は起動とプロンプト送達の最中（spawn 直後と同じ待ちを置く）。
                    // #2426: 進捗も起動中へ直す（この待ちのあいだ run_status が起動待ちのまま残らない）
                    if let Some(snap) = progress {
                        if let Ok(mut s) = snap.lock() {
                            s.worker_status = "starting".into();
                            s.elapsed_secs = start.elapsed().as_secs();
                        }
                    }
                    deadline = opts.timeout.map(|t| Instant::now() + t);
                    std::thread::sleep(opts.initial_delay);
                    continue;
                }
                let recent = val["recent_output"].as_str().unwrap_or("");
                let source = val["status_source"].as_str().unwrap_or("screen");
                // agents 一次シグナル（明示 or 自動解決）は streak 3、画面推定は streak 8。
                // #1880: tako mod の報告（`mod`）も claude 自身の一次シグナルなので 3
                let need_streak: u32 = if source == "screen" { 8 } else { 3 };

                // 非同期 run 用: 中間スナップショットを更新（#121）
                if let Some(snap) = progress {
                    if let Ok(mut s) = snap.lock() {
                        s.worker_status = status.to_string();
                        s.elapsed_secs = start.elapsed().as_secs();
                    }
                }

                // #390: エージェント CLI プロセスの突然死（SIGSEGV 等）。
                // dispatch がレジストリ + 子プロセス走査から events に agent_dead を
                // 積む。ps のタイミング取りこぼしによる誤爆を防ぐため 2 回連続で確定
                // （dead は安定状態なので連続観測できる）。idle streak を待たない:
                // SIGSEGV 後の画面はシェルプロンプトで idle 判定できないことがあり、
                // 従来はここで永遠に unknown のまま検出不能だった
                let agent_dead_ev = val["events"].as_array().and_then(|evts| {
                    evts.iter()
                        .find(|e| e["kind"].as_str() == Some("agent_dead"))
                        .cloned()
                });
                if let Some(ev) = agent_dead_ev {
                    agent_dead_streak += 1;
                    if agent_dead_streak >= 2 {
                        return WatchOutcome::AgentDead {
                            resume_command: ev["resume_command"].as_str().map(str::to_string),
                        };
                    }
                } else {
                    agent_dead_streak = 0;
                }

                match status {
                    "gone" => {
                        // tmux session が生きていれば pane 消滅は tako 再起動中とみなす
                        if tmux_session_alive(opts.tmux_session.as_deref()) {
                            gone_streak = 0;
                            idle_streak = 0;
                        } else {
                            gone_streak += 1;
                            if gone_streak >= 3 {
                                return WatchOutcome::Gone;
                            }
                        }
                        stalled_streak = 0;
                    }
                    // "error" は「idle + 画面にエラーパターン」の細分類（#157）。
                    // 停止していることは同じなので idle と同じ streak で確定させ、
                    // 確定時にどちらの outcome かを画面から再判定する
                    "idle" | "error" => {
                        gone_streak = 0;
                        stalled_streak = 0;
                        // 画面内容で busy パターンがあれば idle を取り消す
                        if screen_looks_busy(recent) {
                            idle_streak = 0;
                        } else {
                            idle_streak += 1;
                        }
                    }
                    // #224: dispatch が stalled と判定した場合。3 回連続で確定
                    "stalled" => {
                        gone_streak = 0;
                        idle_streak = 0;
                        stalled_streak += 1;
                        if stalled_streak >= 3 {
                            let detail = val["stalled"]
                                .as_object()
                                .and_then(|s| s.get("detail"))
                                .and_then(|d| d.as_str())
                                .unwrap_or(
                                    "busy だが実行中の子プロセスが無く、画面の busy パターンも無い",
                                )
                                .to_string();
                            return WatchOutcome::Stalled { detail };
                        }
                    }
                    // #267: "waiting" は permission ダイアログ等の待機状態。
                    // idle_streak を加算しない（IDLE として発火させない）。
                    // #319: permission_dialog が応答に含まれていれば即発火する
                    // （ダイアログは安定状態で一時的に現れて消えることはない）。
                    // #748: permission 以外の選択肢ダイアログも同様に即発火する
                    // （旧実装は IDLE / question として通知され master が respond へ
                    // 進めなかった。ダイアログ待ちは「完了」ではない）
                    "waiting" => {
                        gone_streak = 0;
                        idle_streak = 0;
                        stalled_streak = 0;
                        if val.get("permission_dialog").is_some_and(|v| !v.is_null()) {
                            return WatchOutcome::PermissionWaiting {
                                permission_dialog: val["permission_dialog"].clone(),
                            };
                        }
                        if let Some(choice_dialog) = dialog_from_status(&val, recent) {
                            return WatchOutcome::ChoiceWaiting { choice_dialog };
                        }
                    }
                    "busy" => {
                        gone_streak = 0;
                        idle_streak = 0;
                        stalled_streak = 0;
                    }
                    _ => {
                        // unknown: 画面内容から推定（判定不能は busy 扱い = 誤 idle 防止）
                        gone_streak = 0;
                        stalled_streak = 0;
                        if screen_looks_busy(recent) {
                            idle_streak = 0;
                        } else if screen_looks_idle(recent) {
                            idle_streak += 1;
                        } else {
                            idle_streak = 0;
                        }
                    }
                }

                if idle_streak >= need_streak {
                    // 停止確定。dispatch が判定済みの error（新 tako-app）を優先し、
                    // 無ければ画面から自力検知する（tako-app 更新前でも watch 単体で
                    // WORKER_ERROR を出せるようにするフォールバック。判定関数は同一）
                    let error = val["error"]
                        .as_object()
                        .and_then(|e| {
                            let kind = WorkerErrorKind::from_slug(e.get("kind")?.as_str()?)?;
                            let detail = e
                                .get("detail")
                                .and_then(|d| d.as_str())
                                .unwrap_or("")
                                .to_string();
                            // #757: 対象アカウントは dispatch が逆引きしたものをそのまま運ぶ
                            // （watch 側で引き直さない = 判定も逆引きも 1 実装）
                            let account = error_account_json(e);
                            Some((kind, detail, account))
                        })
                        .or_else(|| {
                            detect_worker_error(recent).map(|(kind, detail)| (kind, detail, None))
                        });
                    if let Some((kind, detail, account)) = error {
                        return WatchOutcome::Error {
                            kind,
                            detail,
                            account,
                        };
                    }
                    // #577: permission ダイアログは question より具体的な停止種別
                    // （master の対応が `respond` になる）なので question より先に見る。
                    // dispatch の応答を優先し、無ければ画面から自力検知する
                    // （waiting へ格上げしない旧 tako-app に対しても watch 単体で
                    // WORKER_PERMISSION を出せるフォールバック。判定関数は同一）
                    let dialog = match val.get("permission_dialog") {
                        Some(v) if !v.is_null() => Some(v.clone()),
                        _ => permission_dialog_json(recent),
                    };
                    if let Some(permission_dialog) = dialog {
                        return WatchOutcome::PermissionWaiting { permission_dialog };
                    }
                    // #748: permission 以外の選択肢ダイアログ（モデル選択・plan 確認・
                    // AskUserQuestion 等）。question より具体的なので先に見る
                    if let Some(choice_dialog) = dialog_from_status(&val, recent) {
                        return WatchOutcome::ChoiceWaiting { choice_dialog };
                    }
                    // #267: idle 確定後に events から question を判定。
                    // question がある場合は Question で通知（master の対応が異なるため）
                    let has_question = val["events"].as_array().is_some_and(|evts| {
                        evts.iter().any(|e| e["kind"].as_str() == Some("question"))
                    });
                    if has_question {
                        return WatchOutcome::Question {
                            ctx_percent: val["ctx_percent"].as_u64(),
                        };
                    }
                    return WatchOutcome::Idle {
                        ctx_percent: val["ctx_percent"].as_u64(),
                    };
                }
            }
            Err(_) => {
                // 実行エラー = tako が再起動中の可能性。tmux で実在確認
                if tmux_session_alive(opts.tmux_session.as_deref()) {
                    gone_streak = 0;
                } else {
                    gone_streak += 1;
                    // #267: 閾値を 2→3 に引き上げ（一時的な IPC 断での偽 GONE 防止）
                    if gone_streak >= 3 {
                        return WatchOutcome::Gone;
                    }
                }
            }
        }

        std::thread::sleep(opts.interval);
    }
}

/// `orchestrator run` の設定（spawn + 完了待ち + 出力取得 + close）
pub struct RunOptions {
    pub project: String,
    pub prompt: String,
    pub label: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    /// worker のエージェント種別（claude / codex / agy。省略時はプロファイル既定。#120）
    pub agent: Option<String>,
    /// 分割元ペイン ID（`tab` と排他。両方 None は spawn 側でエラー）
    pub pane: Option<u64>,
    /// 子を出すタブ ID
    pub tab: Option<u64>,
    /// 呼び出し元の TAKO_ORCHESTRATOR_ROLE（#109: 複数 master 識別）
    pub caller_role: Option<String>,
    /// 完了待ちタイムアウト
    pub timeout: Duration,
    /// 完了後にペインを自動 close するか
    pub auto_close: bool,
    /// 返す出力の末尾行数
    pub output_lines: usize,
    /// claude 起動 + プロンプト送達の初期待機（本番 20 秒。テストは ZERO）
    pub initial_delay: Duration,
    /// ポーリング間隔（本番 5 秒。テストは ZERO）
    pub interval: Duration,
    /// 委任台帳の task_type（Issue #292。統制語彙。省略時は investigation）
    pub task_type: Option<String>,
    /// アカウント名（accounts.yaml のキー。#504）
    pub account: Option<String>,
}

/// run の起動直後の待ち（claude 起動 + プロンプト送達。MCP の本番値）
pub const RUN_INITIAL_DELAY: Duration = Duration::from_secs(20);
/// run の完了待ちのポーリング間隔（MCP の本番値）
pub const RUN_INTERVAL: Duration = Duration::from_secs(5);

impl RunOptions {
    /// 非同期 run の開始要求へ写す（#1745）。受け口（`ipc::submit`）が
    /// [`RunOptions::from_start_request`] で戻すので、欄を足すときは両方を直す
    /// （往復で欄を落とさないことはテストが見る）
    pub fn start_request(&self) -> Request {
        let millis = |d: Duration| u64::try_from(d.as_millis()).unwrap_or(u64::MAX);
        Request::OrchestratorRunStart {
            project: self.project.clone(),
            prompt: self.prompt.clone(),
            label: self.label.clone(),
            model: self.model.clone(),
            effort: self.effort.clone(),
            agent: self.agent.clone(),
            pane: self.pane,
            tab: self.tab,
            caller_role: self.caller_role.clone(),
            timeout_seconds: self.timeout.as_secs(),
            auto_close: self.auto_close,
            output_lines: self.output_lines as u64,
            task_type: self.task_type.clone(),
            account: self.account.clone(),
            initial_delay_ms: Some(millis(self.initial_delay)),
            interval_ms: Some(millis(self.interval)),
        }
    }

    /// [`RunOptions::start_request`] の逆。開始要求でなければ `None`
    /// （受け口は全要求をここへ通すので、欄を写すのは開始要求のときだけにする）
    pub fn from_start_request(request: &Request) -> Option<Self> {
        let Request::OrchestratorRunStart {
            project,
            prompt,
            label,
            model,
            effort,
            agent,
            pane,
            tab,
            caller_role,
            timeout_seconds,
            auto_close,
            output_lines,
            task_type,
            account,
            initial_delay_ms,
            interval_ms,
        } = request
        else {
            return None;
        };
        Some(Self {
            project: project.clone(),
            prompt: prompt.clone(),
            label: label.clone(),
            model: model.clone(),
            effort: effort.clone(),
            agent: agent.clone(),
            pane: *pane,
            tab: *tab,
            caller_role: caller_role.clone(),
            timeout: Duration::from_secs(*timeout_seconds),
            auto_close: *auto_close,
            output_lines: usize::try_from(*output_lines).unwrap_or(usize::MAX),
            initial_delay: initial_delay_ms.map_or(RUN_INITIAL_DELAY, Duration::from_millis),
            interval: interval_ms.map_or(RUN_INTERVAL, Duration::from_millis),
            task_type: task_type.clone(),
            account: account.clone(),
        })
    }
}

/// spawn + 完了待ち + 出力取得 + close を 1 回で行う（`orchestrator run` の本体）。
/// `on_spawned(pane_id, tmux_session)` は spawn 直後に呼ばれる進捗フック
/// （CLI の経過表示用。不要なら no-op を渡す）。
/// 返り値は `{pane_id, spawned_by, status, output, duration_seconds, closed}`
pub fn run_worker(
    exec: Exec,
    opts: &RunOptions,
    on_spawned: &mut dyn FnMut(u64, Option<&str>),
) -> Result<Value, String> {
    // --- 1. Spawn ---
    let spawn_result = exec(Request::OrchestratorSpawn {
        project: opts.project.clone(),
        prompt: opts.prompt.clone(),
        label: opts.label.clone(),
        model: opts.model.clone(),
        effort: opts.effort.clone(),
        pane: opts.pane,
        tab: opts.tab,
        caller_role: opts.caller_role.clone(),
        agent: opts.agent.clone(),
        caller_pid: None,
        task_type: opts.task_type.clone(),
        account: opts.account.clone(),
        // #822: run は個別上書きを持たない（プロファイルの limit_resume がそのまま効く）
        limit_resume: None,
    })?;
    let pane_id = spawn_result["pane_id"].as_u64().unwrap_or(0);
    let spawned_by = spawn_result["spawned_by"].as_u64().unwrap_or(0);
    let tmux_session = spawn_result["tmux_session"].as_str().map(String::from);
    on_spawned(pane_id, tmux_session.as_deref());
    // #2413: メモリの逼迫で起動を待たされた（完了待ちは起きるまで時計を止めて待つ）
    if let Some(line) = crate::launch_gate::wait_line(&spawn_result["launch_gate"]) {
        eprintln!("{line}");
    }
    // #1997: 待つほどではないが余裕が少ない（spawn の時点の助言）
    for line in crate::spawn_advice::advice_lines(&spawn_result["advice"]) {
        eprintln!("{line}");
    }

    // --- 2. 完了待ち ---
    let start = Instant::now();
    let outcome = wait_for_worker(
        exec,
        &WatchOptions {
            pane_id,
            session_id: None,
            tmux_session: tmux_session.clone(),
            timeout: Some(opts.timeout),
            initial_delay: opts.initial_delay,
            interval: opts.interval,
        },
        None,
    );
    let final_status = match outcome {
        WatchOutcome::Idle { .. } | WatchOutcome::Question { .. } => "completed",
        WatchOutcome::Error { .. } => "worker_error",
        WatchOutcome::Stalled { .. } => "worker_stalled",
        WatchOutcome::PermissionWaiting { .. } => "permission_waiting",
        WatchOutcome::ChoiceWaiting { .. } => "dialog_waiting",
        WatchOutcome::AgentDead { .. } => "worker_dead",
        WatchOutcome::Gone => "error",
        WatchOutcome::Timeout => "timeout",
    };

    // --- 3. 出力取得（dispatch の Read 応答は {"pane", "text"}。#82: 旧実装は
    // "content" を読んでいて常に空だった） ---
    let output = exec(Request::Read {
        pane: Some(pane_id),
        lines: Some(opts.output_lines),
        tmux_session: tmux_session.clone(),
    })
    .ok()
    .and_then(|v| v["text"].as_str().map(String::from))
    .unwrap_or_default();

    // --- 4. 自動 close（run の完了後なので force: true）。
    // エラー / stalled / question / permission / agent 死亡時は close しない
    // （agent 死亡はペインのシェルが resume の実行先になるため残す。#390） ---
    let closed = if opts.auto_close
        && !matches!(
            outcome,
            WatchOutcome::Error { .. }
                | WatchOutcome::Stalled { .. }
                | WatchOutcome::Question { .. }
                | WatchOutcome::PermissionWaiting { .. }
                | WatchOutcome::ChoiceWaiting { .. }
                | WatchOutcome::AgentDead { .. }
        ) {
        exec(Request::Close {
            pane: Some(pane_id),
            force: true,
            caller_role: None,
            caller_pane: None,
        })
        .is_ok()
    } else {
        false
    };

    let mut result = json!({
        "pane_id": pane_id,
        "spawned_by": spawned_by,
        "status": final_status,
        "output": output,
        "duration_seconds": start.elapsed().as_secs(),
        "closed": closed,
        // #1997: spawn の時点の機の余裕と助言（spawn の応答の写し）
        "machine": spawn_result.get("machine").cloned().unwrap_or(Value::Null),
        "advice": spawn_result.get("advice").cloned().unwrap_or_else(|| json!([])),
    });
    if let WatchOutcome::Error {
        kind,
        detail,
        account,
    } = &outcome
    {
        result["error"] = error_json(*kind, detail, account.as_ref());
    }
    if let WatchOutcome::Stalled { detail } = &outcome {
        result["stalled"] = json!({
            "detail": detail,
            "recommended_action": "check_and_resume",
        });
    }
    if matches!(outcome, WatchOutcome::Question { .. }) {
        result["question"] = json!(true);
    }
    if let WatchOutcome::PermissionWaiting {
        ref permission_dialog,
    } = outcome
    {
        result["permission_dialog"] = permission_dialog.clone();
    }
    // #748: permission 以外の選択肢ダイアログ待ち。加えて **どの outcome でも**
    // 画面にダイアログが残っていれば構造を添える（usage limit は #157 の
    // WORKER_ERROR が先に出るので、respond に必要な選択肢一覧がここに必要）
    if let WatchOutcome::ChoiceWaiting { ref choice_dialog } = outcome {
        result["choice_dialog"] = choice_dialog.clone();
    } else if let Some(dialog) = choice_dialog_json(&output) {
        result["choice_dialog"] = dialog;
    }
    if let WatchOutcome::AgentDead { ref resume_command } = outcome {
        result["agent_dead"] = json!({
            "resume_command": resume_command,
            "recommended_action": "resume_session",
        });
    }

    // Issue #242: usage_limit / crash / gone でチェックポイントを Suspended に遷移させる
    let suspend_reason = match &outcome {
        WatchOutcome::Error { kind, .. } => Some(kind.as_str().to_string()),
        WatchOutcome::AgentDead { .. } => Some("agent_dead".to_string()),
        WatchOutcome::Gone => Some("gone".to_string()),
        _ => None,
    };
    if let Some(reason) = suspend_reason {
        if let Ok(Some(task_id)) = crate::task_checkpoints::suspend_by_pane(pane_id, &reason) {
            result["task_suspended"] = json!({
                "task_id": task_id,
                "reason": reason,
            });
        }
    }

    Ok(result)
}

// ==========================================================================
// 非同期 run レジストリ（#121）
// ==========================================================================

/// 進行中の run エントリの中間状態（ポーリングスレッドが更新する）
#[derive(Debug, Clone)]
pub struct RunSnapshot {
    /// 直近の worker_status ポーリング結果（busy / idle / error / gone / unknown）
    worker_status: String,
    /// 経過秒数
    elapsed_secs: u64,
}

/// 完了した run の結果
#[derive(Debug, Clone)]
struct RunCompleted {
    outcome: WatchOutcome,
    elapsed_secs: u64,
}

/// 1 件の run エントリ
struct RunEntry {
    pane_id: u64,
    spawned_by: u64,
    tmux_session: Option<String>,
    auto_close: bool,
    output_lines: usize,
    started_at: Instant,
    /// ポーリングスレッドが定期更新する中間状態
    snapshot: Arc<Mutex<RunSnapshot>>,
    /// 完了時にセットされる
    completed: Arc<Mutex<Option<RunCompleted>>>,
}

/// グローバルな非同期 run レジストリ
struct RunRegistry {
    entries: HashMap<String, RunEntry>,
    next_id: u64,
}

const MAX_COMPLETED_RUNS: usize = 256;

impl RunRegistry {
    fn new() -> Self {
        Self {
            entries: HashMap::new(),
            next_id: 1,
        }
    }

    fn alloc_id(&mut self) -> String {
        let id = self.next_id;
        self.next_id += 1;
        format!("run-{id}")
    }

    /// 結果未回収クライアントがいても完了履歴を無制限保持しない（Issue #258）。
    /// 実行中エントリは対象外とし、完了時刻の代わりに開始時刻が古い順で落とす。
    fn prune_completed(&mut self) {
        let mut completed: Vec<_> = self
            .entries
            .iter()
            .filter_map(|(id, entry)| {
                entry
                    .completed
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .is_some()
                    .then_some((id.clone(), entry.started_at))
            })
            .collect();
        if completed.len() <= MAX_COMPLETED_RUNS {
            return;
        }
        completed.sort_by_key(|(_, started_at)| *started_at);
        let remove_count = completed.len() - MAX_COMPLETED_RUNS;
        for (id, _) in completed.into_iter().take(remove_count) {
            self.entries.remove(&id);
        }
    }
}

fn registry() -> &'static Mutex<RunRegistry> {
    use std::sync::OnceLock;
    static REG: OnceLock<Mutex<RunRegistry>> = OnceLock::new();
    REG.get_or_init(|| Mutex::new(RunRegistry::new()))
}

/// 非同期 run を開始する: spawn してバックグラウンドでポーリングを開始し、
/// `{run_id, pane_id, spawned_by, tmux_session}` を即座に返す。
/// exec はこのスレッドで spawn のみ実行する（ポーリングは別スレッド）。
/// `exec_factory` はポーリングスレッド用の新しい exec を生成する
pub fn run_start(
    exec: Exec,
    opts: &RunOptions,
    exec_factory: impl FnOnce() -> Box<dyn FnMut(Request) -> Result<Value, String> + Send>
        + Send
        + 'static,
) -> Result<Value, String> {
    // spawn（メインスレッドで実行）
    let spawn_result = exec(Request::OrchestratorSpawn {
        project: opts.project.clone(),
        prompt: opts.prompt.clone(),
        label: opts.label.clone(),
        model: opts.model.clone(),
        effort: opts.effort.clone(),
        pane: opts.pane,
        tab: opts.tab,
        caller_role: opts.caller_role.clone(),
        agent: opts.agent.clone(),
        caller_pid: None,
        task_type: opts.task_type.clone(),
        account: opts.account.clone(),
        // #822: run は個別上書きを持たない（プロファイルの limit_resume がそのまま効く）
        limit_resume: None,
    })?;
    let pane_id = spawn_result["pane_id"].as_u64().unwrap_or(0);
    let spawned_by = spawn_result["spawned_by"].as_u64().unwrap_or(0);
    let tmux_session = spawn_result["tmux_session"].as_str().map(String::from);
    // #2413: メモリの逼迫で起動を待たされた（spawn の応答の `launch_gate`）
    let launch_gate = spawn_result
        .get("launch_gate")
        .cloned()
        .unwrap_or(Value::Null);
    let launch_waiting = launch_gate["state"] == "waiting";

    let snapshot = Arc::new(Mutex::new(RunSnapshot {
        worker_status: if launch_waiting {
            "launch_waiting".into()
        } else {
            "starting".into()
        },
        elapsed_secs: 0,
    }));
    let completed = Arc::new(Mutex::new(None));

    let run_id = {
        let mut reg = registry().lock().unwrap_or_else(|e| e.into_inner());
        let id = reg.alloc_id();
        reg.entries.insert(
            id.clone(),
            RunEntry {
                pane_id,
                spawned_by,
                tmux_session: tmux_session.clone(),
                auto_close: opts.auto_close,
                output_lines: opts.output_lines,
                started_at: Instant::now(),
                snapshot: Arc::clone(&snapshot),
                completed: Arc::clone(&completed),
            },
        );
        id
    };

    // ポーリングスレッドを起動
    let timeout = opts.timeout;
    let initial_delay = opts.initial_delay;
    let interval = opts.interval;
    let session_id: Option<String> = None;
    let tmux_for_thread = tmux_session.clone();

    std::thread::Builder::new()
        .name(format!("run-{pane_id}"))
        .spawn(move || {
            let mut exec_fn = exec_factory();
            let start = Instant::now();
            let outcome = wait_for_worker(
                &mut *exec_fn,
                &WatchOptions {
                    pane_id,
                    session_id,
                    tmux_session: tmux_for_thread,
                    timeout: Some(timeout),
                    initial_delay,
                    interval,
                },
                Some(&snapshot),
            );
            let elapsed_secs = start.elapsed().as_secs();
            {
                *completed.lock().unwrap_or_else(|e| e.into_inner()) = Some(RunCompleted {
                    outcome,
                    elapsed_secs,
                });
            }
            let mut reg = registry().lock().unwrap_or_else(|e| e.into_inner());
            // 自分自身を含め最新 256 件だけ残す。run_result と競合しても registry lock
            // によりエントリ参照中の除去は起きない。
            reg.prune_completed();
        })
        .map_err(|e| format!("ポーリングスレッドの起動に失敗: {e}"))?;

    Ok(json!({
        "run_id": run_id,
        "pane_id": pane_id,
        "spawned_by": spawned_by,
        "tmux_session": tmux_session,
        // #2413: `state` が `waiting` なら起動待ち（圧が戻ると起きる。`run_status` で追える）
        "launch_gate": launch_gate,
        // #1997: 機の余裕と、待つほどではないが余裕が少ないときの助言（spawn の応答の写し）
        "machine": spawn_result.get("machine").cloned().unwrap_or(Value::Null),
        "advice": spawn_result.get("advice").cloned().unwrap_or_else(|| json!([])),
    }))
}

/// 非同期 run の進捗を返す。run_id が不明なら Err（文は表示言語 = `Reason` の Display。
/// 呼び手は CLI / MCP の dispatch だけ。#2365）
pub fn run_status(run_id: &str) -> Result<Value, String> {
    let reg = registry().lock().unwrap_or_else(|e| e.into_inner());
    let entry = reg
        .entries
        .get(run_id)
        .ok_or_else(|| crate::Reason::RunIdNotFound(run_id.to_string()).to_string())?;

    let completed = entry.completed.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(c) = completed.as_ref() {
        let status = match &c.outcome {
            WatchOutcome::Idle { .. } | WatchOutcome::Question { .. } => "completed",
            WatchOutcome::Error { .. } => "worker_error",
            WatchOutcome::Stalled { .. } => "worker_stalled",
            WatchOutcome::PermissionWaiting { .. } => "permission_waiting",
            WatchOutcome::ChoiceWaiting { .. } => "dialog_waiting",
            WatchOutcome::AgentDead { .. } => "worker_dead",
            WatchOutcome::Gone => "error",
            WatchOutcome::Timeout => "timeout",
        };
        let mut result = json!({
            "run_id": run_id,
            "pane_id": entry.pane_id,
            "status": status,
            "phase": "finished",
            "elapsed_seconds": c.elapsed_secs,
        });
        if let WatchOutcome::Error {
            kind,
            detail,
            account,
        } = &c.outcome
        {
            result["error"] = error_json(*kind, detail, account.as_ref());
        }
        if let WatchOutcome::Stalled { detail } = &c.outcome {
            result["stalled"] = json!({
                "detail": detail,
                "recommended_action": "check_and_resume",
            });
        }
        return Ok(result);
    }
    drop(completed);

    let snap = entry.snapshot.lock().unwrap_or_else(|e| e.into_inner());
    let mut out = json!({
        "run_id": run_id,
        "pane_id": entry.pane_id,
        "status": snap.worker_status,
        "phase": "running",
        "elapsed_seconds": entry.started_at.elapsed().as_secs(),
    });
    // #2413: 起動待ち（理由・順番・上書きの案内）。待っている間は status が `launch_waiting`
    if let Some(gate) = crate::launch_gate::view(entry.pane_id) {
        if crate::launch_gate::is_waiting(entry.pane_id) {
            out["status"] = json!("launch_waiting");
        } else if out["status"] == "launch_waiting" {
            // #2426: 起こした後、完了待ちのスレッドが読み直すまで進捗は起動待ちのまま。正本の
            // 起動待ち（このプロセスの launch_gate）が立ち上がり中と言うなら起動中と答える
            out["status"] = json!("starting");
        }
        out["launch_gate"] = gate;
    }
    Ok(out)
}

/// 完了した run の結果を回収する。未完了なら `phase: "running"` を返す。
/// 完了済みなら出力取得 + auto_close を行い、レジストリから除去する
pub fn run_result(run_id: &str, exec: Exec) -> Result<Value, String> {
    let reg = registry().lock().unwrap_or_else(|e| e.into_inner());
    let entry = reg
        .entries
        .get(run_id)
        .ok_or_else(|| crate::Reason::RunIdNotFound(run_id.to_string()).to_string())?;

    let completed = entry.completed.lock().unwrap_or_else(|e| e.into_inner());
    if completed.is_none() {
        let snap = entry.snapshot.lock().unwrap_or_else(|e| e.into_inner());
        return Ok(json!({
            "run_id": run_id,
            "pane_id": entry.pane_id,
            "status": snap.worker_status,
            "phase": "running",
            "elapsed_seconds": entry.started_at.elapsed().as_secs(),
        }));
    }
    let c = completed.as_ref().unwrap().clone();
    drop(completed);

    let pane_id = entry.pane_id;
    let spawned_by = entry.spawned_by;
    let tmux_session = entry.tmux_session.clone();
    let auto_close = entry.auto_close;
    let output_lines = entry.output_lines;
    drop(reg);

    let final_status = match &c.outcome {
        WatchOutcome::Idle { .. } | WatchOutcome::Question { .. } => "completed",
        WatchOutcome::Error { .. } => "worker_error",
        WatchOutcome::Stalled { .. } => "worker_stalled",
        WatchOutcome::PermissionWaiting { .. } => "permission_waiting",
        WatchOutcome::ChoiceWaiting { .. } => "dialog_waiting",
        WatchOutcome::AgentDead { .. } => "worker_dead",
        WatchOutcome::Gone => "error",
        WatchOutcome::Timeout => "timeout",
    };

    // 出力取得
    let output = exec(Request::Read {
        pane: Some(pane_id),
        lines: Some(output_lines),
        tmux_session: tmux_session.clone(),
    })
    .ok()
    .and_then(|v| v["text"].as_str().map(String::from))
    .unwrap_or_default();

    // auto_close（エラー / stalled / question / permission / agent 死亡時は close しない）
    let closed = if auto_close
        && !matches!(
            c.outcome,
            WatchOutcome::Error { .. }
                | WatchOutcome::Stalled { .. }
                | WatchOutcome::Question { .. }
                | WatchOutcome::PermissionWaiting { .. }
                | WatchOutcome::ChoiceWaiting { .. }
                | WatchOutcome::AgentDead { .. }
        ) {
        exec(Request::Close {
            pane: Some(pane_id),
            force: true,
            caller_role: None,
            caller_pane: None,
        })
        .is_ok()
    } else {
        false
    };

    // レジストリから除去
    registry()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entries
        .remove(run_id);

    let mut result = json!({
        "run_id": run_id,
        "pane_id": pane_id,
        "spawned_by": spawned_by,
        "status": final_status,
        "output": output,
        "duration_seconds": c.elapsed_secs,
        "closed": closed,
    });
    if let WatchOutcome::Error {
        kind,
        detail,
        account,
    } = &c.outcome
    {
        result["error"] = error_json(*kind, detail, account.as_ref());
    }
    if let WatchOutcome::Stalled { detail } = &c.outcome {
        result["stalled"] = json!({
            "detail": detail,
            "recommended_action": "check_and_resume",
        });
    }
    if matches!(c.outcome, WatchOutcome::Question { .. }) {
        result["question"] = json!(true);
    }
    if let WatchOutcome::PermissionWaiting {
        ref permission_dialog,
    } = c.outcome
    {
        result["permission_dialog"] = permission_dialog.clone();
    }
    // #748: 選択肢ダイアログ（run の完了後照会でも respond できるように構造を返す）
    if let WatchOutcome::ChoiceWaiting { ref choice_dialog } = c.outcome {
        result["choice_dialog"] = choice_dialog.clone();
    } else if let Some(dialog) = choice_dialog_json(&output) {
        result["choice_dialog"] = dialog;
    }
    if let WatchOutcome::AgentDead { ref resume_command } = c.outcome {
        result["agent_dead"] = json!({
            "resume_command": resume_command,
            "recommended_action": "resume_session",
        });
    }
    Ok(result)
}

/// 全 run の一覧を返す（run_status 相当の情報をまとめて）
pub fn run_list() -> Value {
    let reg = registry().lock().unwrap_or_else(|e| e.into_inner());
    let runs: Vec<Value> = reg
        .entries
        .iter()
        .map(|(run_id, entry)| {
            let completed = entry.completed.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(c) = completed.as_ref() {
                let status = match &c.outcome {
                    WatchOutcome::Idle { .. } | WatchOutcome::Question { .. } => "completed",
                    WatchOutcome::Error { .. } => "worker_error",
                    WatchOutcome::Stalled { .. } => "worker_stalled",
                    WatchOutcome::PermissionWaiting { .. } => "permission_waiting",
                    WatchOutcome::ChoiceWaiting { .. } => "dialog_waiting",
                    WatchOutcome::AgentDead { .. } => "worker_dead",
                    WatchOutcome::Gone => "error",
                    WatchOutcome::Timeout => "timeout",
                };
                json!({
                    "run_id": run_id,
                    "pane_id": entry.pane_id,
                    "status": status,
                    "phase": "finished",
                    "elapsed_seconds": c.elapsed_secs,
                })
            } else {
                let snap = entry.snapshot.lock().unwrap_or_else(|e| e.into_inner());
                json!({
                    "run_id": run_id,
                    "pane_id": entry.pane_id,
                    "status": snap.worker_status,
                    "phase": "running",
                    "elapsed_seconds": entry.started_at.elapsed().as_secs(),
                })
            }
        })
        .collect();
    json!({ "runs": runs })
}

/// tmux session が生きているか（tako バックエンドサーバー上）。None は常に false
fn tmux_session_alive(session: Option<&str>) -> bool {
    let Some(session) = session else {
        return false;
    };
    let socket = tako_core::tmux_backend::socket_name();
    tako_core::tmux::session_alive(Some(&socket), session)
}

// --- worker 画面の完了判定ヒューリスティック ---

/// `error` オブジェクトの組み立て（#157 / #757）。
///
/// watch / run / run_result / dispatch が**同じ形**を返すための 1 実装。
/// `account` は `login_expired` のときだけ入る（#757。中身は
/// `orchestrator::login_expired_account` が逆引きした `config_dir` / `account` /
/// `is_default`）。ほかの種別では 1 キーも増えない
pub fn error_json(kind: WorkerErrorKind, detail: &str, account: Option<&Value>) -> Value {
    let mut v = json!({
        "kind": kind.as_str(),
        "detail": detail,
        "recommended_action": kind.recommended_action(),
    });
    if let (Some(obj), Some(account)) = (v.as_object_mut(), account.and_then(Value::as_object)) {
        for (k, val) in account {
            obj.insert(k.clone(), val.clone());
        }
    }
    v
}

/// `tako orchestrator watch` の `WORKER_DIALOG` で、今選ばれている選択肢の行の末尾に付ける印。
///
/// **master が読む印なので表示言語で変えない**（#2365）: master の guide（`guides/monitoring.md`）が
/// この綴りを字面で引いて「今の選択」を見分ける。英語表示の watch でも日本語のまま出し、綴りを
/// 変えるときは guide も一緒に直す（`issue1762_dispatch_error_lang` が guide との一致を見る）
pub const CHOICE_HIGHLIGHT_MARK: &str = "← 現在の選択";

/// 対象アカウントを 1 行へ添える表記（#757）。
///
/// `account=<名前 | -> config_dir=<パス>` の形。名前は accounts.yaml に登録が
/// あるときだけ引けるので、無ければ `-`（**推測で埋めない**）。
/// CLI の `WORKER_ERROR` と supervisor の `SUPERVISOR_DETECTED` が同じ形を使う
pub fn account_suffix(account: &Value) -> String {
    let name = account
        .get("account")
        .and_then(Value::as_str)
        .unwrap_or("-");
    let dir = account
        .get("config_dir")
        .and_then(Value::as_str)
        .unwrap_or("-");
    format!("account={name} config_dir={dir}")
}

/// dispatch の `error` オブジェクトからアカウントの併記だけを取り出す（#757）。
/// キーが 1 つも無ければ `None`（= 逆引きできなかった / 別種別）
fn error_account_json(error: &serde_json::Map<String, Value>) -> Option<Value> {
    let mut out = serde_json::Map::new();
    for key in ["config_dir", "is_default", "account"] {
        if let Some(v) = error.get(key) {
            out.insert(key.to_string(), v.clone());
        }
    }
    (!out.is_empty()).then_some(Value::Object(out))
}

/// 空行を除いた末尾 N 行を返す（新しい行が先頭）
pub fn tail_lines(output: &str, n: usize) -> Vec<&str> {
    output
        .lines()
        .rev()
        .filter(|l| !l.trim().is_empty())
        .take(n)
        .collect()
}

/// 強マーカー（実行中にしか描画されない）を探す範囲。
/// claude TUI のフッターは区切り線・入力欄・区切り線・モデル・ctx・5h・7d・auto mode の
/// 8 行あり、スピナー行は末尾から 9 行目に来る（2026-07-27 実採取）。
/// 旧実装の 5 行では**スピナーに一度も届かず** busy 判定が常に false だった（#571）。
/// スピナー直下に Tip 等が挟まると 12 行目まで下がる実測もあるので余裕を取る
/// （`recent_output` は 30 行）
const BUSY_STRONG_TAIL: usize = 20;

/// 弱マーカー（完了後の画面にも残る一般語）を探す範囲。
/// 広げると `⏺ Searching for 5 patterns, reading 2 files…` のような**完了済み**
/// ツール行に誤爆し、今度は永遠に busy になる（#571 と同じ「不検知」を招く）
const BUSY_WEAK_TAIL: usize = 5;

/// worker の画面が busy（作業中）を示すパターンを含むか。
///
/// マーカーを 2 層に分けて、探す範囲を変える（Issue #571）:
///
/// - **強マーカー** = 実行中にしか描画されない（`esc to interrupt` / `esc to cancel` /
///   スピナー行。バリエーションは `is_spinner` 参照）。誤爆しないので末尾 20 行まで見る
/// - **弱マーカー** = 完了後の出力にも現れる一般語（`Reading` / `Running` 等）。
///   従来どおり末尾 5 行に限定する
///
/// 弱マーカーの「Thinking」は素のままだと agy フッターのモデル名表記
/// 「Claude Opus 4.6 (Thinking)」（常時表示）に誤爆して永遠に busy 判定になるため、
/// claude スピナーの実表示「Thinking…」に限定する（実機検証 2026-07-10 で発見）
pub fn screen_looks_busy(output: &str) -> bool {
    screen_looks_busy_for(output, detect_screen_agent(output))
}

/// 画面がどの TUI のものかを**画面自身から**見分ける（#984）。
///
/// 弱マーカーを agent で分けるには「いまどの CLI を見ているか」が要る。呼び出し側が
/// 知っているなら渡してもらうのが正確だが（レジストリの `agent`）、知らない経路も
/// あるので画面から推測できるようにしておく。**曖昧なら `None`** を返し、
/// 呼び出し側は従来どおり和集合で判定する（推測外れで挙動が変わらない = 回帰ゼロ）。
///
/// 材料は実採取（#120 の表 / #984 の再採取）:
///
/// | 手がかり | agent |
/// |---|---|
/// | `esc to cancel` / `Generating` / `(Thinking)`（モデル名の括弧） | agy |
/// | 入力欄 `›` U+203A / `Working (` | codex |
/// | 入力欄 `❯` U+276F | claude |
///
/// agy を先に見るのは、`(Thinking)` が**常時表示のフッター**で誤爆源そのものだから
/// （#120 で実測。claude の弱マーカー `Thinking…` と紛れる）
pub fn detect_screen_agent(output: &str) -> Option<Agent> {
    let tail = tail_lines(output, BUSY_STRONG_TAIL);
    let has = |needle: &str| tail.iter().any(|l| l.contains(needle));
    if has("esc to cancel") || has("Generating") || has("(Thinking)") {
        return Some(Agent::Agy);
    }
    if has("Working (") || tail.iter().any(|l| l.trim_start().starts_with('›')) {
        return Some(Agent::Codex);
    }
    if tail.iter().any(|l| l.trim_start().starts_with('❯')) {
        return Some(Agent::Claude);
    }
    None
}

/// 画面が busy を示すか。**agent が分かっているならその CLI のマーカーだけを見る**（#984）。
///
/// 和集合を全 agent へ当てていたのが誤検知の構造的な原因だった。実例が
/// agy フッターのモデル名 `Claude Opus 4.6 (Thinking)`（**常時表示**）で、
/// claude スピナーの `Thinking…` に誤爆して worker が永遠に完了しなくなる
/// （#120 で実測・当時は「三点リーダ付きに限定」で凌いだ）。
/// agent 別に分ければ **agy の画面で claude のマーカーを引かない**ので構造で防げる。
///
/// `agent` が `None`（不明）のときは従来どおり和集合 = 挙動不変
pub fn screen_looks_busy_for(output: &str, agent: Option<Agent>) -> bool {
    screen_looks_busy_in(output, agent, legacy_1015())
}

/// 旧挙動かどうかを明示して判定する（#1015 の A/B）。
/// **判断を引数に置く**ので env グローバルを触らずに新旧どちらも検査できる
pub(crate) fn screen_looks_busy_in(output: &str, agent: Option<Agent>, legacy: bool) -> bool {
    let strong = tail_lines(output, BUSY_STRONG_TAIL)
        .iter()
        .any(|l| strong_marker_in(l, agent, legacy));
    if strong {
        return true;
    }
    tail_lines(output, BUSY_WEAK_TAIL)
        .iter()
        .any(|l| weak_marker(l, agent))
}

/// 強マーカー（実行中にしか描画されない）。誤爆しないので広い範囲から探す。
///
/// **ここは agent で分けない**。誤検知の実例（#120 の 6 件）はすべて弱マーカー由来で、
/// 強マーカーが他系統の画面へ現れた記録は無い。逆に分けると
/// 「画面の推測を外したときに本物の busy を見落とす」新しい失敗を作ってしまう
/// （例: claude が busy で `esc to interrupt` を出しているのに、出力本文に
/// `esc to cancel` の文字列が混ざって agy と誤推測されると強マーカーを引けない）
fn strong_marker_in(line: &str, _agent: Option<Agent>, legacy: bool) -> bool {
    line.contains("esc to interrupt")
        || line.contains("esc to cancel")
        || is_spinner(line)
        || codex_running_footer_in(line, legacy)
}

/// codex の「いま走っている」フッター行か（Issue #1015）。
///
/// **`esc to interrupt` を当てにできない**のが要点。codex は自分でフッター行を
/// ペイン幅に合わせて `…` で切るので、語句が長いと打ち切られて消える。
/// 実採取（codex-cli 0.153.0・素の tmux）:
///
/// ```text
/// 100 桁: • Waiting for background terminal (1m 08s • esc to interrupt) · 1 background terminal…
///  44 桁: • Waiting for background terminal (1m 04s •…
/// ```
///
/// 44 桁側は `esc to interrupt` も `… (`（`is_spinner` の目印）も残らないため、
/// 旧実装では busy を引けず、末尾の入力欄 `›` を拾って **idle** と判定していた
/// （#1015 の実害: `WORKER_IDLE` + `prompt_undelivered` の誤検知）。
///
/// 見るのは **`•` で始まる行の `(` の直後が経過時間で、その直後が区切り（`•` / `·` /
/// `)` / `…`）か行末か**だけ。これで
/// 「走っている行」と「履歴として残り続ける行」を切り分けられる:
///
/// | 実採取の行 | 判定 | なぜ |
/// |---|---|---|
/// | `• Waiting for background terminal (1m 04s •…` | busy | `(` の直後が経過時間 |
/// | `• Working (13s • esc to interrupt) · 1 back…` | busy | 同じ（`is_spinner` でも引ける） |
/// | `• Waited for background terminal · sleep 300; …` | **busy にしない** | 完了済みツールの履歴行（括弧なし）。実測で同一画面に 5 回残った |
/// | `─ Worked for 5m 08s ─────` | **busy にしない** | ターン完了の区切り線（`•` で始まらない・括弧なし） |
///
/// 履歴行を busy にすると worker が永遠に完了しなくなる（#571 / #120 の「永久 busy」）
pub(crate) fn codex_running_footer_in(line: &str, legacy: bool) -> bool {
    if legacy {
        return false;
    }
    let t = line.trim_start();
    if !t.starts_with('•') {
        return false;
    }
    t.split('(').skip(1).any(|rest| {
        let Some(n) = elapsed_prefix_len(rest) else {
            return false;
        };
        // 経過時間の**直後**がフッターの区切り（`•` / `·` / `)` / `…`）か行末であること。
        // これが無いと codex の通常メッセージに混ざった `(12s ago)` のような表記を
        // 拾って**永久 busy** になる（誤検知の実害は不検知より大きい。#571 / #120）
        let after = rest[n..].trim_start();
        after.is_empty() || after.starts_with(['•', '·', ')', '…'])
    })
}

/// 先頭の経過時間表記を読み切り、その長さ（バイト数）を返す。
/// 実採取の形: `13s` / `1m 04s` / `1h 22m 18s`（`starts_with_elapsed` は先頭 1 単位だけを
/// 見るので、その後ろに何が続くかを問うにはこちらが要る。#1015）
fn elapsed_prefix_len(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    let mut i = 0;
    let mut units = 0;
    loop {
        let digits_start = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        if i == digits_start {
            break;
        }
        if i < b.len() && matches!(b[i], b'h' | b'm' | b's') {
            i += 1;
            units += 1;
        } else {
            break;
        }
        // 単位のあいだの空白（`1m 04s`）。次が数字のときだけ続ける
        if i + 1 < b.len() && b[i] == b' ' && b[i + 1].is_ascii_digit() {
            i += 1;
            continue;
        }
        break;
    }
    (units > 0).then_some(i)
}

/// #1015 の A/B。`TAKO_1015_LEGACY=1` で**同一バイナリのまま**旧挙動へ戻す
/// （codex の進行中フッターを強マーカーに入れない + 一次シグナルの読めなさを無視する）。
/// 一度だけ読んでキャッシュする（判定は 1 画面あたり数十回呼ばれる）
pub fn legacy_1015() -> bool {
    static LEGACY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *LEGACY.get_or_init(|| std::env::var("TAKO_1015_LEGACY").map(|v| v == "1") == Ok(true))
}

/// 弱マーカー（完了後の出力にも現れる一般語）。末尾の狭い範囲だけを見る。
///
/// **`Thinking` を agy から外す**のがこの関数の要点（上記のフッター誤爆）
fn weak_marker(line: &str, agent: Option<Agent>) -> bool {
    // 3 系統に共通のツール進行語（どの CLI も英語の現在進行形で出す）
    let common = ["Reading", "Editing", "Running", "Writing", "Searching"];
    let hit = |set: &[&str]| set.iter().any(|m| line.contains(m));
    match agent {
        Some(Agent::Claude) => hit(&["Thinking…", "Thinking...", "ing… ("]) || hit(&common),
        Some(Agent::Codex) => {
            hit(&["Working (", "Thinking…", "Thinking...", "ing… ("]) || hit(&common)
        }
        // agy: "Generating" は実採取のスピナー語。Thinking 系は**引かない**
        Some(Agent::Agy) => hit(&["Generating"]) || hit(&common),
        _ => {
            hit(&[
                "Generating",
                "Working (",
                "ing… (",
                "Thinking…",
                "Thinking...",
            ]) || hit(&common)
        }
    }
}

/// スピナー行（作業中にしか描画されない）か。強マーカーとして広い範囲から探す。
///
/// 構造は `<glyph> <語>… (<詳細>)`。**glyph も語も当てにしない**（実測で
/// `✻ ✶ ✳ ✽ ·` が現れ、語も Misting / Sautéing / Cogitating … と毎回変わる）。
/// 見るのは「`… (` の中身が作業中を示すか」だけ。
///
/// 詳細部の実採取バリエーション（#571 の master 実測 2026-07-27 + 本タスクの採取）:
///
/// - `✽ Misting… (10m 49s · ↓ 35.8k tokens)` — 経過時間
/// - `· Misting… (1h 22m 18s)` — 1 時間超えで `Nh` が付く
/// - `✻ Misting… (3m 27s · ↓ 8.4k tokens · thinking with max effort)` — 拡張思考中
/// - `✶ Sautéing… (thinking)` — **経過時間もトークン数も出ない**
/// - codex `Working (12s • Esc to interrupt)`
///
/// 完了行は `✻ Cogitated for 2h 3m 31s` のように**括弧つきの詳細を持たない**ので、
/// 「マーカー直後の括弧の中身」で見分けられる。
/// 拡張思考中は `esc to interrupt` が消えるため、この判定が唯一の busy シグナルになる
fn is_spinner(line: &str) -> bool {
    ["… (", "... (", "Working ("]
        .iter()
        .filter_map(|marker| line.split_once(marker))
        .any(|(_, rest)| spinner_detail_is_running(rest))
}

/// スピナーの括弧内が「作業中」を示すか。
/// `thinking` は**小文字のみ**を見る: agy フッターのモデル名表記
/// 「Claude Opus 4.6 (Thinking)」は常時表示なので、拾うと永遠に busy になる
/// （実機検証 2026-07-10 で踏んだ罠）
fn spinner_detail_is_running(detail: &str) -> bool {
    starts_with_elapsed(detail)
        || detail.starts_with("thinking")
        || detail.starts_with("still thinking")
}

/// 文字列の先頭が経過時間表記（`12s` / `10m 49s` / `1h 22m 18s` 等）か
fn starts_with_elapsed(s: &str) -> bool {
    let digits = s.chars().take_while(|c| c.is_ascii_digit()).count();
    digits > 0 && matches!(s[digits..].chars().next(), Some('s' | 'm' | 'h'))
}

/// worker の画面が idle（入力欄プロンプト表示 = 入力待ち）を示すか。
/// プロンプト文字は claude `❯` / codex `›` / agy `>` の和集合（Issue #120）。
/// ASCII の `>` は「`>` 単独 or `> `＋内容」のみ入力欄とみなす（PS2 等との誤検知対策）。
/// いずれの TUI もプロンプトの下にフッター（区切り線・モデル情報・ctx% 等）が
/// 1〜6 行あるため、末尾 10 行の範囲でチェックする
pub fn screen_looks_idle(output: &str) -> bool {
    tail_lines(output, 10).iter().any(|l| {
        let t = l.trim_start();
        t.starts_with('❯') || t.starts_with('›') || t == ">" || t.starts_with("> ")
    })
}

// --- 背景作業が残ったままの入力待ち（Issue #1273 / #289 の再発） ---

/// 背景作業の残りを申告する状態行の suffix（#1273）。
///
/// claude 2.1.258 は入力欄の 1 つ上の状態行へ `` ` · ${内訳} still running` `` を継ぎ足す。
/// **継ぎ足すのはターンが終わっているときだけ**で、背景作業の完了を待って
/// 止まっているあいだは同じ行が完了待ちの案内に変わり、**この suffix は付かない**
/// （実物の描画コードで確認: 継ぎ足しの条件が「完了待ちの案内を出していない」で
/// ガードされている）。この描き分けがそのまま
/// 「終わった（= idle）」と「待っている（= busy）」の区別になるので、
/// **こちらで完了待ちの文言を照合する必要は無い**（#1015 の「語で判定しない」）。
/// 万一 suffix と完了待ちが同時に出る設定があっても、
/// そのときは生成中の目印が出ているので [`screen_looks_busy`] が先に止める
const BACKGROUND_STILL_RUNNING: &str = " still running";

/// 内訳の 1 項目として認める語（数を伴わない形。#1273）。
/// claude の内訳生成は「`<数> <名詞>`」が大半で、数を持たないのはこれらだけ
const BACKGROUND_ITEM_WORDS: [&str; 3] = ["dreaming", "auto-mode scan", "ultraplan"];

/// 内訳（`1 shell, 1 monitor` / `3 background tasks` 等）が claude の生成する形か（#1273）。
///
/// **文言では判定しない**（#1015 の規約）。claude 側の生成は
/// 「`<数> <名詞>` をカンマで連ねる」か、数を持たない少数の固定語のどちらかなので、
/// **その構造**だけを見る。会話本文にたまたま `· … still running` があっても、
/// 内訳の位置が数で始まっていなければ拾わない
fn looks_like_background_items(summary: &str) -> bool {
    if summary.is_empty() || summary.chars().count() > 64 {
        return false;
    }
    summary.split(',').all(|part| {
        let part = part.trim();
        if part.is_empty() {
            return false;
        }
        if BACKGROUND_ITEM_WORDS.iter().any(|w| part.contains(w)) {
            return true;
        }
        // `1 shell` / `2 shells` / `<glyph> 3 cloud sessions`。
        // **数は先頭**（装飾グリフ 1 つだけ読み飛ばす）で、その後ろに名詞が要る。
        // 「どこかに数がある」で通すと本文の `· step 3 still running` を拾う
        let mut words = part.split_whitespace();
        let Some(first) = words.next() else {
            return false;
        };
        let count = match first.chars().any(char::is_alphanumeric) {
            true => first,
            false => words.next().unwrap_or_default(),
        };
        !count.is_empty() && count.chars().all(|c| c.is_ascii_digit()) && words.next().is_some()
    })
}

/// 画面が申告している「まだ生きている背景作業」の内訳（#1273 / #1277）。
///
/// 例（claude）: `✻ Worked for 1m 11s · done 2:54 PM · 1 shell, 1 monitor still running`
/// → `Some("1 shell, 1 monitor")`
///
/// **系統は画面から見分ける**（#984 の `detect_screen_agent`）。呼び出し側が
/// レジストリの宣言を持っているなら [`background_work_summary_for`] へ渡すほうが正確。
///
/// **狭いペイン**: claude はこの行を 2 桁の字下げで折り返すので、つないで読む（#1721）。
/// 幅で `…` に切られて申告ごと落ちると `None` になる（#1015 と同じ制約。codex / agy は
/// 自分で切る）。取れないときは呼び出し側が従来どおり一次シグナルを信じる = 安全側に倒れる
pub fn background_work_summary(output: &str) -> Option<String> {
    background_work_summary_for(output, detect_screen_agent(output))
}

/// 画面が申告している背景作業の内訳を、**その系統の申告の形**で読む（#1277）。
///
/// 申告の形は系統ごとに別物で、実採取はこの 3 つ:
///
/// | 系統 | 申告（実採取） | 読み取り |
/// |---|---|---|
/// | claude 2.1.258 | `✻ Worked for 1m 11s · done 2:54 PM · 1 shell, 1 monitor still running` | `1 shell, 1 monitor` |
/// | codex-cli 0.154.0 | `1 background terminal running · /ps to view · /stop to close` | `1 background terminal` |
/// | Antigravity CLI 1.2.0 | `? for shortcuts   Claude Opus 4.6 (Thinking) · 1 task(s) · /tasks` | `1 task(s)` |
///
/// **申告が読めても「ターンが終わった」ことにはならない**（系統差は
/// [`declaration_implies_turn_end`]）。ここが返すのは
/// 「画面がいま何本の背景作業を申告しているか」だけで、
/// `worker_status` の `background_work` フィールドがそのまま使う
pub fn background_work_summary_for(output: &str, agent: Option<Agent>) -> Option<String> {
    background_work_summary_in(output, agent, legacy_1277())
}

/// 旧挙動かどうかを明示して読む（#1277 の A/B）。
/// **判断を引数に置く**ので env グローバルを触らずに新旧どちらも検査できる
pub(crate) fn background_work_summary_in(
    output: &str,
    agent: Option<Agent>,
    legacy: bool,
) -> Option<String> {
    background_work_summary_with(output, agent, legacy, legacy_1721())
}

/// [`background_work_summary_in`] に #1721 の A/B（折り返しをつないで読むか）も引数で渡す版。
/// **判断を引数に置く**ので env グローバルを触らずに新旧どちらも検査できる
/// （結合テストの番犬からも呼ぶので公開している）
pub fn background_work_summary_with(
    output: &str,
    agent: Option<Agent>,
    legacy: bool,
    legacy_wrap: bool,
) -> Option<String> {
    // 旧挙動: 系統を問わず claude の状態行だけを読む（codex / agy は常に None）
    if legacy {
        return claude_background_work_summary_in(output, legacy_wrap);
    }
    match agent {
        Some(Agent::Codex) => codex_background_work_summary(output),
        Some(Agent::Agy) => agy_background_work_summary(output),
        // claude と**系統不明**は claude の状態行を読む（#1273 から挙動不変）。
        // ローカル LLM（#991）は系統そのものが成立していないので同じ扱い
        _ => claude_background_work_summary_in(output, legacy_wrap),
    }
}

/// claude の状態行から内訳を読む（#1273 の実装 + #1721 の折り返し）。
///
/// 1 行に収まった申告は #1273 の読み方のまま（**挙動は変えない**）。読めなかったときだけ、
/// 狭いペインで claude が折り返した行をつなぎ直して同じ読み方を当てる（#1721）。
/// `legacy_wrap = true`（`TAKO_1721_LEGACY=1`）でつなぎ直しをしない = 修正前
pub(crate) fn claude_background_work_summary_in(output: &str, legacy_wrap: bool) -> Option<String> {
    let one_line = tail_lines(output, BUSY_STRONG_TAIL)
        .iter()
        .find_map(|line| background_declaration(line));
    if one_line.is_some() || legacy_wrap {
        return one_line;
    }
    // 下の行から見る（1 行の読み方の `tail_lines` と同じ向き = 画面のいちばん新しい申告を採る）。
    // **申告が画面の最後のメッセージであること**も求める（前のターンの申告を読まない）
    let lines: Vec<&str> = output.lines().collect();
    claude_wrapped_lines(output)
        .iter()
        .rev()
        .filter(|(_, end)| nothing_after_turn_end(&lines, *end))
        .find_map(|(line, _)| background_declaration(line))
}

/// ターンの終わりの行（物理行 `end` で終わる）より下、入力欄までに claude の新しい
/// メッセージが無いか（#1721）。
///
/// ## なぜ要るか
///
/// 狭いペインでは**生成中の目印も切れる**。実採取（claude 2.1.301・36 桁・次のターンを生成中）:
///
/// ```text
/// ✻ Crunched for 0s · done 6:20 PM · 1     ← 前のターンの申告（折り返し）
///   shell still running
///
/// ❯ Reply slowly: 60                       ← 次のターンの依頼
///
/// ✳ Gitifying…                             ← スピナー（経過時間と `esc to interrupt` が落ちる）
///   ⎿  Tip: Running multiple Claude
/// ────────────────────────────────────
/// ❯
/// ────────────────────────────────────
///   ⏵⏵ auto mode on · 1 shell · esc…       ← `esc to interrupt` も `…` で切れる
/// ```
///
/// `screen_looks_busy` はこの画面で何も引けない。前のターンの申告をつないで読むと
/// **生成中を入力待ちと誤報する**（つなぐ前は読めなかったので busy のままだった）。
/// claude は申告をターンが終わったときにしか描かないので、申告が入力欄の直前の
/// メッセージである（下に依頼 `❯ …` もスピナーも無い）ことまで見れば取り違えない。
///
/// 間に置いてよいのは空行・入力欄の枠（`─` だけの行）・英数字で始まる行（tako mod の帯
/// `tako | pane 2 [ compact ] [-]`）だけ。claude のメッセージの頭（`❯` / `⏺` / スピナーの印）と
/// その字下げの続き（`⎿  Tip:` 等）があれば前のターンの申告とみなす。語ではなく形で見る（#1015）
fn nothing_after_turn_end(lines: &[&str], end: usize) -> bool {
    let Some(input) = lines.iter().rposition(|l| l.trim_start().starts_with('❯')) else {
        return false;
    };
    if input <= end {
        return false;
    }
    lines[end + 1..input].iter().all(|l| {
        let t = l.trim();
        t.is_empty()
            || t.chars().all(|c| c == '─')
            || l.chars().next().is_some_and(char::is_alphanumeric)
    })
}

/// 1 行（または折り返しをつないだ論理行）から背景作業の内訳を読む（#1273）
fn background_declaration(line: &str) -> Option<String> {
    let head = line.rsplit_once(BACKGROUND_STILL_RUNNING)?.0;
    // 状態行の組み立ては ` · <内訳> still running`。
    // **区切りが無い行は本文とみなす**（`rsplit_once` は `·` が無ければ None）
    let summary = head.rsplit_once('·')?.1.trim();
    looks_like_background_items(summary).then(|| summary.to_string())
}

/// claude が幅で折り返した行の続きの字下げ（#1721）。
///
/// claude はメッセージの行を「印（`✻` / `⏺` 等）+ 空白 + 本文」で描き、本文が幅に収まらないと
/// **本文の桁（2 桁目）へ字下げした行**へ語の切れ目で送る。実採取（claude 2.1.301・
/// 一時の設定 dir + 偽 API・器あり）:
///
/// ```text
/// 50 桁: ✻ Brewed for 0s · done 6:10 PM · 1 shell still
///          running
/// 36 桁: ✻ Crunched for 0s · done 6:11 PM · 1
///          shell still running
/// ```
///
/// 36 桁では内訳が `· 1` と `shell still running` に割れ、どちらの物理行も
/// ` · <内訳> still running` の形にならないので 1 行の読み方では拾えない
/// （Issue #1721 の 37 桁の worker がこれで永久 busy になっていた）
const CLAUDE_WRAP_INDENT: &str = "  ";

/// 1 つの論理行としてつなぐ続きの行の上限（#1721）。
/// 申告の行は 70 字前後（`✻ Worked for 1m 11s · done 2:54 PM · 1 shell, 1 monitor still running`）
/// なので、20 桁でも 4〜5 行に収まる。上限は本文の長い段落を延々とつながないための歯止め
const CLAUDE_WRAP_MAX_CONTINUATIONS: usize = 6;

/// 画面の末尾（[`BUSY_STRONG_TAIL`] 個の非空行の範囲）で、claude が折り返した行を
/// 論理行へつなぎ直す（#1721）。
///
/// 頭 = 字下げの無い行、続き = [`CLAUDE_WRAP_INDENT`] ちょうどの字下げの後に文字が来る行。
/// 返すのは**続きを 1 行以上つないだ論理行だけ**（1 行に収まった行は 1 行の読み方が既に見ている）と、
/// その最後の物理行の位置。空行は折り返しの途中には入らないので、空行で論理行は切れる。
///
/// つないだ結果に申告の形（` · <数で始まる内訳> still running`）を要求するのは
/// [`background_declaration`] の側なので、フッター（`  ⏵⏵ …` も 2 桁の字下げ）を
/// 区切り線へつないでも申告には化けない
fn claude_wrapped_lines(output: &str) -> Vec<(String, usize)> {
    let lines: Vec<&str> = output.lines().collect();
    // 末尾 BUSY_STRONG_TAIL 個の非空行が始まる物理行（1 行の読み方と同じ範囲を見る）
    let start = lines
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, l)| !l.trim().is_empty())
        .take(BUSY_STRONG_TAIL)
        .last()
        .map_or(lines.len(), |(i, _)| i);
    let is_head = |l: &str| l.chars().next().is_some_and(|c| !c.is_whitespace());
    let is_continuation = |l: &str| {
        l.strip_prefix(CLAUDE_WRAP_INDENT)
            .and_then(|rest| rest.chars().next())
            .is_some_and(|c| !c.is_whitespace())
    };
    let mut joined = Vec::new();
    let mut i = start;
    while i < lines.len() {
        if !is_head(lines[i]) {
            i += 1;
            continue;
        }
        let mut logical = lines[i].trim_end().to_string();
        let mut next = i + 1;
        while next < lines.len()
            && next - i <= CLAUDE_WRAP_MAX_CONTINUATIONS
            && is_continuation(lines[next])
        {
            logical.push(' ');
            logical.push_str(lines[next].trim());
            next += 1;
        }
        if next > i + 1 {
            joined.push((logical, next - 1));
        }
        i = next;
    }
    joined
}

/// 背景作業の申告が**幅で切られて読めない**画面か（#1721）。
///
/// claude は入力欄の下の状態行（`⏵⏵ auto mode on · 1 shell · ← for agents`）をペイン幅で切る。
/// 切り方は 2 通りを実採取した（claude 2.1.301）:
///
/// | 桁 | 状態行 | 切れの印 |
/// |---|---|---|
/// | 36 | `⏵⏵ auto mode on · 1 shell · ← f…` | 行末の `…` |
/// | 24 | `⏵⏵ auto mode on · 1` | 最後の項目が数だけ（名詞ごと落ちる。Issue #1721 の `· 1` と同じ形） |
///
/// この行も背景作業の件数を載せるので、ここが切れていてターンの終わりの行からも申告が
/// 読めないときは「背景作業だけが残っている」とも「そうでない」とも言えない。そのときに
/// 一次シグナルの busy を覆さなかった理由を `idle_override_blocked` へ残すための判定
/// （**覆す根拠には使わない**）。語ではなく形で見る（#1015）。
///
/// 見るのは**入力欄より下の行**だけ（会話本文の `…` で終わる行を拾わない）
fn claude_status_line_truncated(output: &str) -> bool {
    let lines: Vec<&str> = output.lines().collect();
    let Some(input) = lines.iter().rposition(|l| l.trim_start().starts_with('❯')) else {
        return false;
    };
    lines[input + 1..].iter().any(|l| {
        let t = l.trim_end();
        // 数だけの項目は claude の状態行には無い（件数は必ず `<数> <名詞>`）= 名詞が切られた
        let bare_count = t
            .rsplit_once(" · ")
            .is_some_and(|(_, last)| !last.is_empty() && last.chars().all(|c| c.is_ascii_digit()));
        t.ends_with('…') || bare_count
    })
}

/// codex / agy のフッター行を ` · ` 区切りの項目へ割る（#1277）。
///
/// どちらの TUI も申告を**フッターの 1 項目**として置くので、
/// 「行のどこかに語がある」ではなく「項目そのものが申告の形か」で見られる
/// （本文に同じ語が出ても項目にはならない = #1015 の「語で判定しない」と同じ考え）
fn footer_items(line: &str) -> impl Iterator<Item = &str> {
    line.split(" · ").map(str::trim)
}

/// `<数> <名詞>` の形の項目を、数が 1 以上のときだけ返す（#1277）。
///
/// 数を先頭に要求するのは claude 側 [`looks_like_background_items`] と同じ理由
/// （「どこかに数がある」で通すと本文の `step 3` を拾う）。
/// **0 は申告ではない**ので落とす（実採取では 0 本になった瞬間に項目ごと消える）
fn counted_item(item: &str, nouns: &[&str]) -> Option<String> {
    let (count, noun) = item.split_once(' ')?;
    let n: u32 = count.parse().ok()?;
    (n > 0 && nouns.contains(&noun)).then(|| item.to_string())
}

/// codex の申告を読む（実採取・codex-cli 0.154.0。#1277）。
///
/// ```text
///   1 background terminal running · /ps to view · /stop to close
/// ```
///
/// **生成中のフッターにも同じ項目が付く**（#120 採取の
/// `• Working (3s • esc to interrupt) · 1 background terminal running` /
/// #1015 採取の 100 桁 `… (1m 08s • esc to interrupt) · 1 background terminal…`）。
/// つまりこの項目は「背景作業が在る」しか言っていないので、
/// ターンの終了は一次シグナル（rollout の `task_complete`）に任せる。
///
/// 行が codex の UI 部品であることを構造で確かめる（本文の同語に当たらない）:
/// 案内つきの独立行（`/ps`）か、走っているフッター行（`•` 始まり）のどちらか。
/// **狭いペインでは codex が行末を `…` で切る**ので項目が壊れて `None` になる
/// （claude と同じ制約 = 取れないときは申告なしとして扱う）
fn codex_background_work_summary(output: &str) -> Option<String> {
    tail_lines(output, BUSY_STRONG_TAIL)
        .iter()
        .find_map(|line| {
            let is_codex_ui = line.contains("/ps") || line.trim_start().starts_with('•');
            if !is_codex_ui {
                return None;
            }
            footer_items(line).find_map(|item| {
                let head = item.strip_suffix(" running")?;
                counted_item(head, &["background terminal", "background terminals"])
            })
        })
}

/// agy の申告を読む（実採取・Antigravity CLI 1.2.0。#1277）。
///
/// ```text
/// ? for shortcuts        Claude Opus 4.6 (Thinking) · 1 task(s) · /tasks
/// ```
///
/// **入力欄の下の実況行**（`● [07:15:49] sleep 600 running`）は読まない:
/// 実行中のコマンド全文が載るので、`worker_status` の応答や persist.log へ
/// 流すと作業内容がそのまま出てしまう（#927 と同じ配慮）。
/// フッターの件数だけで master の判断には足りる。
///
/// この項目もタスクが在るあいだ**常時**出る（生成中も同じ）ので、
/// ターンの終了は一次シグナル（実況 JSONL の終端）に任せる
fn agy_background_work_summary(output: &str) -> Option<String> {
    tail_lines(output, BUSY_STRONG_TAIL)
        .iter()
        .find_map(|line| {
            if !line.contains("/tasks") {
                return None;
            }
            // 実採取は `1 task(s)`。単数・複数の別表記も構造として認める
            // （**採ったのは `task(s)` の形だけ**なので、他は保険）
            footer_items(line).find_map(|item| counted_item(item, &["task(s)", "task", "tasks"]))
        })
}

/// その系統の「背景作業の申告」が**ターンの終了**まで含意するか（#1273 / #1277）。
///
/// claude 2.1.258 だけが `· <内訳> still running` を**ターンが終わっている行にだけ**
/// 継ぎ足す（背景作業の完了を待って止まっているあいだは `Waiting for … to finish` に
/// なり suffix が付かない = 実物の描画コードで確認）。だから claude では
/// **画面の申告が一次シグナルの busy を覆す根拠になる**。
///
/// codex 0.154.0 / agy 1.2.0 の申告は「背景作業が在る」しか言っておらず、
/// **生成中も同じ項目が出る**（#1277 実採取 + #120 / #1015 の採取）。
/// これを覆す根拠に使うと、フッターが幅で切られて `screen_looks_busy` が
/// 引けない場面で偽 idle が出る（#1015 で実際に起きた事故と同じ形）。
///
/// そして両系統は**そもそも覆す必要が無い**: 一次シグナル
/// （codex = rollout の `task_complete` / agy = 実況 JSONL の終端 `PLANNER_RESPONSE`）が
/// 背景作業が生きたままでもターン終了で idle へ落ちることを実測した（#1277）。
/// 能力そのものは 3 系統とも `Supported`（`agent_support::MATRIX`）で、
/// **違うのは経路だけ**という宣言がここ
fn declaration_implies_turn_end(agent: Agent) -> bool {
    match agent {
        Agent::Claude => true,
        // 一次シグナルがターン終了で idle へ落ちるので画面で覆さない（#1277 実測）
        Agent::Codex | Agent::Agy => false,
        // 系統そのものが成立していない（#991）
        Agent::Local => false,
    }
}

/// 一次シグナルが busy でも、画面が「ターンは終わっていて入力待ち・残っているのは
/// 背景作業だけ」と決定的に言っているか（#1273）。言えるなら背景作業の内訳を返す。
///
/// ## なぜ要るか
///
/// claude 2.1.258 の `agents --json` は `isLoading || delegatedActive` で状態を決めるので、
/// **背景シェル / Monitor が生きているあいだ busy を返し続ける**（2026-09-09 実測）。
/// tako 側にはそこから idle へ戻る経路が無く、watch が `WORKER_IDLE` を出せなかった。
/// #289 は同じ症状を「tako の `has_running_children` 補正が原因」と推定して直したが、
/// 実際の生 status が busy だったのでその補正には一度も入らない（推定が実測されていなかった）。
///
/// ## 判定の優先順位（誤発火を増やさないための順序）
///
/// 1. **生成中の目印が 1 つでもあれば一次シグナルを疑わない**（`screen_looks_busy`）。
///    claude は生成中も入力欄を描くので、空の `❯` があるだけでは入力待ちと言えない
///    （既存テストが `screen_looks_idle(CLAUDE_BUSY_SCREEN_V2)` = true を固定している）
/// 2. **折りたたみ画面は根拠にしない**（本文が欠けているので busy 側へ倒す）
/// 3. **入力欄が実在し、人の下書きが無い**こと（Issue の決定的兆候）。
///    「空か」は**文字列だけでは決まらない**: claude は空欄へ AI のゴースト提案を
///    dim で描くので、文面リストでは網羅できない（#1297 の本番 4 ペインがこれで
///    永久 busy になっていた）。属性つきの `input_status.style` を
///    [`classify_input_draft`] へ渡して決める
/// 4. **背景作業の残存が画面から読める**こと。ここまで揃って初めて
///    「一次シグナルの busy は背景作業のせいだ」と説明がつく。説明がつかない busy は
///    そのままにする
pub fn input_waiting_with_background_work(
    output: &str,
    collapsed: bool,
    agent: Option<Agent>,
    input_style: Option<tako_core::InputStyle>,
) -> BackgroundIdle {
    input_waiting_with_background_work_in(
        output,
        collapsed,
        agent,
        input_style,
        legacy_1273(),
        legacy_1297(),
    )
}

/// 旧挙動かどうかを明示して判定する（#1273 / #1297 の A/B）。
/// **判断を引数に置く**ので env グローバルを触らずに新旧どちらも検査できる
/// （公開関数はこれに [`legacy_1273`] / [`legacy_1297`] を渡すだけ = env が唯一の差になる）。
/// 申告の読み方の A/B（#1277 / #1721）は中で env を読む。読み方の新旧は
/// [`background_work_summary_with`] の引数で検査する
pub fn input_waiting_with_background_work_in(
    output: &str,
    collapsed: bool,
    agent: Option<Agent>,
    input_style: Option<tako_core::InputStyle>,
    legacy: bool,
    legacy_ghost: bool,
) -> BackgroundIdle {
    if legacy {
        return BackgroundIdle::No;
    }
    // 系統の宣言（#982）。まず能力そのもの、次に**その系統の申告の意味**を見る
    let Some(agent) = agent else {
        return BackgroundIdle::No;
    };
    if !tako_core::agent_support::supports(
        agent,
        tako_core::agent_support::keys::WORKER_IDLE_WITH_BACKGROUND,
    ) {
        return BackgroundIdle::No;
    }
    // 画面の申告が「ターンが終わった」まで言っている系統だけが覆せる（#1277）。
    // codex / agy は申告が状態しか言わない代わりに一次シグナルが idle へ落ちるので、
    // ここを通さなくても能力は満たされている
    if !declaration_implies_turn_end(agent) {
        return BackgroundIdle::No;
    }
    if collapsed {
        return BackgroundIdle::No;
    }
    // **判定器はパイプライン全体で同じものを使う**: ここだけ agent 指定版を使うと、
    // dispatch が idle と言った画面を watch の再検査（`screen_looks_busy`）が busy と読み、
    // idle_streak が永久に積まれない形になる
    if screen_looks_busy(output) {
        return BackgroundIdle::No;
    }
    let lines: Vec<String> = output.lines().map(str::to_string).collect();
    // 入力欄が実在すること + 選択肢ダイアログではないこと（`input_line` のガード）。
    // 中身が「人の下書き」かどうかは**属性込み**で決める（#1297）
    let Some(input) = crate::claude_tui::input_line(&lines) else {
        return BackgroundIdle::No;
    };
    let draft = classify_input_draft_in(input, input_style, legacy_ghost);
    if draft == InputDraft::Present {
        return BackgroundIdle::No;
    }
    // #1721 の A/B（`TAKO_1721_LEGACY=1`）は申告の読み方（折り返しをつなぐか）と下の理由の
    // 両方を修正前へ戻す。読み方の新旧は `background_work_summary_with` の引数で検査する
    let legacy_wrap = legacy_1721();
    let Some(work) = background_work_summary_with(output, Some(agent), legacy_1277(), legacy_wrap)
    else {
        // 入力待ちに見えて生成中の目印も無いのに申告が読めない。状態行が幅で切れていれば
        // それを理由として残す（#1721。覆さないのは従来どおり = 読めないものは根拠にしない）
        if !legacy_wrap && claude_status_line_truncated(output) {
            return BackgroundIdle::StatusLineTruncated;
        }
        return BackgroundIdle::No;
    };
    match draft {
        InputDraft::Absent => BackgroundIdle::Waiting(work),
        // 素の tmux capture 経路（属性が取れない）。従来どおり覆さないが、
        // 「ゴースト提案かもしれない」ことを応答から読めるようにする（#1297）
        InputDraft::Indistinguishable => BackgroundIdle::DraftIndistinguishable(work),
        InputDraft::Present => BackgroundIdle::No,
    }
}

/// 一次シグナルの busy を画面で覆せるかの判定結果（#1273。#1297 で理由つきへ）。
///
/// 旧実装は `Option<String>` で「覆せる / 覆せない」しか返せず、**覆せなかった理由**が
/// 応答から消えていた。#1297 の本番 4 ペインはどれも「覆せない」側だったのに、
/// master にはその理由（入力欄の文字がゴースト提案かもしれない）が見えず、
/// watch のタイムアウトでしか気づけなかった
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackgroundIdle {
    /// 覆してよい（値は背景作業の内訳）
    Waiting(String),
    /// 覆さない（系統が違う / 生成中 / 折りたたみ / 申告なし / 人の下書きあり）
    No,
    /// 入力欄に文字はあるが**属性が取れず**、人の下書きと claude の AI ゴースト提案を
    /// 見分けられないので覆さない（#1297。値は背景作業の内訳 = 報告用）
    DraftIndistinguishable(String),
    /// 入力待ちに見えるが、背景作業の申告が読めず状態行も幅で切れているので覆さない（#1721）
    StatusLineTruncated,
}

impl BackgroundIdle {
    /// 覆すなら背景作業の内訳
    pub fn overriding(&self) -> Option<&str> {
        match self {
            Self::Waiting(w) => Some(w.as_str()),
            _ => None,
        }
    }

    /// 覆せなかった理由コード（`worker_status` の `idle_override_blocked`）。
    /// 覆したとき・理由を名指しできないときは None
    pub fn blocked_reason(&self) -> Option<&'static str> {
        match self {
            Self::DraftIndistinguishable(_) => Some(INPUT_DRAFT_UNREADABLE),
            Self::StatusLineTruncated => Some(STATUS_LINE_TRUNCATED),
            _ => None,
        }
    }
}

/// `idle_despite_primary_busy` を倒せなかった理由コード（#1721）。
///
/// 意味は「入力待ちに見えて生成中の目印も無いが、背景作業の申告（ターンの終わりの行の
/// `· <内訳> still running`）が読めず、入力欄の下の状態行もペイン幅で切れている
/// （行末の `…` か、名詞が落ちて数だけになった最後の項目）」。
/// 背景作業だけが残っているのかを画面から決められないので覆さない。ペインを広げると読める
pub const STATUS_LINE_TRUNCATED: &str = "status_line_truncated";

/// `idle_despite_primary_busy` を倒せなかった理由コード（#1297）。
///
/// 意味は「入力欄に文字はあるが、それが人の下書きか claude の AI ゴースト提案かを
/// **属性が取れないので決められない**」。安全側（= 覆さない）に倒しているだけで、
/// 本当に人が打っているとは限らない
pub const INPUT_DRAFT_UNREADABLE: &str = "input_draft_unreadable";

/// 入力欄の中身が「人の下書き」かどうかの分類（#1297）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputDraft {
    /// 下書きなし（空 / プレースホルダ / AI のゴースト提案だけ）
    Absent,
    /// 人が打った下書きがある
    Present,
    /// 文字はあるが属性が取れず、下書きとゴースト提案を見分けられない
    Indistinguishable,
}

/// 入力欄の中身を属性込みで分類する（#1297）。
///
/// ## なぜ文字列だけでは足りないか
///
/// claude は入力欄が空のとき **AI のゴースト提案**（薄字）を描く。文面は
/// 「CI が緑になったら merge して…」のような任意の自然文なので、
/// `INPUT_PLACEHOLDERS` のような文言リストでは原理的に網羅できない。
/// 文字列だけで見ると「人の下書きがある」と読めてしまい、#1273 の
/// 「背景作業つき入力待ちを idle と読む」腕がまるごと死ぬ（本番 pane 1636 /
/// 1761 / 1775 / 1784 で実際に死んでいた）。
///
/// ## 属性の読み方
///
/// `style` は `tako_read_pane` の `input_status.style` と**同じ 1 実装**
/// （`tako_core::screen::analyze_input_line`）が出す。`Ghost`（全部 dim）と
/// `None`（空）は下書きなし、`User` / `Mixed`（通常輝度が 1 文字でもある）は
/// 下書きあり = 覆さない（#1273 の安全側を維持）。
///
/// `style` が `None`（属性の取れない素の tmux capture 経路）のときだけ
/// 従来の文字列判定へ落ち、空でなければ [`InputDraft::Indistinguishable`]。
/// **「読めない = 覆さない」**なので劣化はしても誤報は増えない（#1015 と同じ作法）
pub fn classify_input_draft(content: &str, style: Option<tako_core::InputStyle>) -> InputDraft {
    classify_input_draft_in(content, style, legacy_1297())
}

/// 旧挙動かどうかを明示して分類する（#1297 の A/B）。
/// `legacy_ghost = true` で属性を**一切見ない** = 文字列だけの旧判定に戻る
pub fn classify_input_draft_in(
    content: &str,
    style: Option<tako_core::InputStyle>,
    legacy_ghost: bool,
) -> InputDraft {
    if let Some(style) = style.filter(|_| !legacy_ghost) {
        return if style.is_user_draft() {
            InputDraft::Present
        } else {
            InputDraft::Absent
        };
    }
    if crate::claude_tui::input_content_is_empty(content) {
        InputDraft::Absent
    } else if legacy_ghost {
        // 旧挙動は「空でない = 下書きあり」で打ち切っていた（理由も残さない）
        InputDraft::Present
    } else {
        InputDraft::Indistinguishable
    }
}

/// #1273 の A/B。`TAKO_1273_LEGACY=1` で**同一バイナリのまま**旧挙動へ戻す
/// （一次シグナルの busy を画面で覆さない = 背景シェルが残るあいだ永久 busy）
pub fn legacy_1273() -> bool {
    static LEGACY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *LEGACY.get_or_init(|| std::env::var("TAKO_1273_LEGACY").map(|v| v == "1") == Ok(true))
}

/// #1297 の A/B。`TAKO_1297_LEGACY=1` で**同一バイナリのまま**旧挙動へ戻す
/// （入力欄の属性を見ず文字列だけで判定する = ゴースト提案があると覆せない）
pub fn legacy_1297() -> bool {
    static LEGACY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *LEGACY.get_or_init(|| std::env::var("TAKO_1297_LEGACY").map(|v| v == "1") == Ok(true))
}

/// #1721 の A/B。`TAKO_1721_LEGACY=1` で**同一バイナリのまま**旧挙動へ戻す
/// （狭いペインで折り返した申告をつながず、幅で切れた画面の理由も出さない =
/// 背景作業が残るあいだ busy のまま・`idle_override_blocked` は null）
pub fn legacy_1721() -> bool {
    static LEGACY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *LEGACY.get_or_init(|| std::env::var("TAKO_1721_LEGACY").map(|v| v == "1") == Ok(true))
}

/// #1277 の A/B。`TAKO_1277_LEGACY=1` で**同一バイナリのまま**旧挙動へ戻す
/// （codex / agy の申告を読まず、`background_work` が両系統で null のまま）
pub fn legacy_1277() -> bool {
    static LEGACY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *LEGACY.get_or_init(|| std::env::var("TAKO_1277_LEGACY").map(|v| v == "1") == Ok(true))
}

/// #757 の A/B。`TAKO_757_LEGACY=1` で**同一バイナリのまま**旧挙動へ戻す
/// （ログイン失効を専用種別として検知せず、画面に `API Error` が残っていれば
/// `api_error` + `resume`、無ければ検知なし = idle に見える）。
///
/// **ゲートは検知段の側に置く**（`login_expired_line` の中ではない）。文言の正本は
/// #983 の起動時未認証検知も使っているので、述語ごと無効化すると #757 と無関係な
/// `launch_failed` の腕まで一緒に変わり、A/B が「何を測ったのか」を言えなくなる
pub fn legacy_757() -> bool {
    static LEGACY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *LEGACY.get_or_init(|| std::env::var("TAKO_757_LEGACY").map(|v| v == "1") == Ok(true))
}

/// ログイン失効を探す画面末尾の行数（#757）。`api_error`（15 行）と同じ
/// 「いまの阻害」窓にそろえてある。スクロールバックへ流れた古い失効行や、
/// agent 自身が読んだコード・ドキュメントの引用を拾わないための歯止め
const LOGIN_EXPIRED_TAIL: usize = 15;

/// 画面テキストに permission ダイアログが実在すれば、その構造化 JSON を返す（#319 / #577）。
///
/// `worker_status` の `permission_dialog` フィールドと watch のフォールバック判定で
/// **同じ関数・同じ形**を使うための入口（形が食い違うと master 側の分岐が壊れる）。
/// 実在検査の厳密さは `claude_tui::detect_permission_dialog` が担保する
pub fn permission_dialog_json(output: &str) -> Option<Value> {
    let lines: Vec<String> = output.lines().map(|l| l.to_string()).collect();
    let dialog = crate::claude_tui::detect_permission_dialog(&lines)?;
    Some(json!({
        "command": dialog.command,
        "options": dialog.options,
        "highlighted": dialog.highlighted,
    }))
}

/// 画面テキストに選択肢ダイアログが実在すれば、その構造化 JSON を返す（#748）。
///
/// `permission_dialog_json` と同じく **worker_status / read / watch が同じ関数・
/// 同じ形**を通るための入口。permission も含めた全種別を返す（種別は `kind`）
pub fn choice_dialog_json(output: &str) -> Option<Value> {
    let lines: Vec<String> = output.lines().map(|l| l.to_string()).collect();
    crate::claude_tui::detect_choice_dialog(&lines).map(|d| d.to_json())
}

/// `worker_status` 応答（新 tako-app）→ 画面テキスト（旧 tako-app へのフォールバック）の
/// 順で選択肢ダイアログを取り出す（#748）。
///
/// permission 種別は `PermissionWaiting` が先に扱うので除外する
/// （両方の outcome を出すと master が respond を二重に打つ）。
/// tako が自動承諾する trust / bypass も除外する（待てば消えるので停止通知しない）
fn dialog_from_status(val: &Value, recent: &str) -> Option<Value> {
    let dialog = match val.get("choice_dialog") {
        Some(v) if !v.is_null() => v.clone(),
        _ => choice_dialog_json(recent)?,
    };
    let kind = dialog.get("kind").and_then(|k| k.as_str()).unwrap_or("");
    if kind == "permission" || dialog.get("auto_accepted").and_then(|b| b.as_bool()) == Some(true) {
        return None;
    }
    Some(dialog)
}

/// TUI が折りたたみ状態（「N new messages (click) ↓」等で途中省略されている）かを検出する。
/// claude TUI は長いツール実行後に出力を折りたたみ、最終的に「95 new messages (click) ↓」
/// のような表示になる。この状態では read_pane / capture-pane のどちらでも最新の会話が取れない
pub fn screen_is_collapsed(output: &str) -> bool {
    output
        .lines()
        .any(|l| l.contains("new messages") && l.contains("click"))
}

/// worker 画面から異常停止パターンを検知する（#157）。
/// 返り値は（種別, マッチした行の trim 済みテキスト）。
/// **idle（停止）確定後の画面に対して使う**こと — busy 中の呼び出しは
/// 自動リトライやツール実行ログへの誤検知を招く。パターンはすべて
/// 実採取画面由来（claude / codex。2026-07-12〜13 の夜間バッチ等）。
///
/// 検知の優先順位は復帰コストの高い順:
/// limit ダイアログ > login_expired > usage_limit > entitlement_blocked >
/// limit_dialog > api_error
/// （codex は limit 到達時に limit メッセージとモデル切替ダイアログが同時に出るため、
/// 本質である limit 到達を優先する。usage_limit と entitlement_blocked の文言は
/// 排他なので、この 2 つの間では順序が結果に出ない = #1106）。
///
/// **`login_expired` を上限メッセージより先に見る理由**（#757）: ログイン失効は
/// 上限ダイアログの背後に隠れていることがあり（`You've hit your session limit` を
/// 解除した直後に初めて露出する = 実観測）、解除後もメッセージ行は画面に残る。
/// 上限を先に取ると**残骸のメッセージで `wait_reset` を返し続ける**ので、
/// 解除時刻を待っても永久に復帰しない（#757 の二段で詰まる形）。
/// ただし**ライブのダイアログ（段 0）には勝たせない** —— ダイアログは応答が要る UI で、
/// その応答こそが失効を露出させる。さらに「上限行のほうが新しい」ときは見送るので、
/// 古い失効行が現在の上限停止を奪うことも無い。
///
/// **種別は変えない**（#748 で一度 limit ダイアログを `limit_dialog` へ寄せる案を試したが、
/// codex の limit 画面が supervisor の「解除まで待つ」復旧から外れて即再発するため戻した）。
/// 代わりに、対処ダイアログの**選択肢構造**は `worker_status` / watch の
/// `choice_dialog` に載るので、master は WORKER_ERROR を受けた後 respond で確定できる
pub fn detect_worker_error(output: &str) -> Option<(WorkerErrorKind, String)> {
    detect_worker_error_at(output, None, legacy_757())
}

/// [`detect_worker_error`] に**画面全体**を添える形（worker_status 用。#1847）。
///
/// 窓（末尾 15 / 30 行）で見る規則は `output`（worker_status の `recent_output` = 末尾 30 行）の
/// まま変えず、入力欄を錨にした接続エラーの判定（段 3'）だけを `whole_screen` で行う。
/// 背の高いペインでは会話とフッターのあいだが空行で埋まり、エラーの頭の行が末尾 30 行の外へ出る
pub fn detect_worker_error_on(
    output: &str,
    whole_screen: Option<&str>,
) -> Option<(WorkerErrorKind, String)> {
    detect_worker_error_at(output, whole_screen, legacy_757())
}

/// [`detect_worker_error`] の A/B 用の入口。`legacy_login_expired` に true を渡すと
/// #757 前（失効を `api_error` / 検知なしへ落とす）へ戻る
/// （公開関数は [`legacy_757`] を渡すだけなので、env が唯一の差になる）
pub fn detect_worker_error_in(
    output: &str,
    legacy_login_expired: bool,
) -> Option<(WorkerErrorKind, String)> {
    detect_worker_error_at(output, None, legacy_login_expired)
}

fn detect_worker_error_at(
    output: &str,
    whole_screen: Option<&str>,
    legacy_login_expired: bool,
) -> Option<(WorkerErrorKind, String)> {
    // tail_lines は新しい行が先頭 = 最初のマッチが画面最下部に最も近い
    let lines = tail_lines(output, 30);
    // 折り返しを結合した論理行（#1123）。**物理行で外れたときだけ**見る二段目で、
    // claude TUI が自分で折り返した見出し（狭いペインでは 3〜4 行に割れる）を
    // 1 本へ戻してから同じ規則へ通す。結合は候補を増やすだけなので、
    // 折り返しの無い画面では 1 ビットも変わらない
    let unwrapped = tako_core::limit_resume::unwrapped_tail_of(output, 30);

    // 0. claude の limit 対処ダイアログ（#748。実文言はバイナリ内文字列より）。
    //    メッセージ行がスクロールアウトしてダイアログだけ見えている場合でも
    //    「limit 到達で止まっている」と分かるようにする（無いと idle = 完了に見える）
    // 見出しも選択肢も狭いペインでは折り返されるので、物理行 → 論理行の順に見る（#1123）
    let limit_dialog_line = |pool: &mut dyn Iterator<Item = &str>| -> Option<String> {
        let seen: Vec<&str> = pool.collect();
        if !seen.iter().any(|l| l.contains("What do you want to do?")) {
            return None;
        }
        seen.iter()
            .find(|l| {
                l.contains("Stop and wait for limit to reset")
                    || l.contains("Wait for limit to reset")
            })
            .map(|l| l.trim().to_string())
    };
    if let Some(l) = limit_dialog_line(&mut lines.iter().copied())
        .or_else(|| limit_dialog_line(&mut unwrapped.iter().map(String::as_str)))
    {
        return Some((WorkerErrorKind::UsageLimit, l));
    }

    // 0b. ログイン失効（#757）。**時間でもナッジでも解けず、ユーザーの `/login` が要る**。
    //    文言の正本は `agent_cli::login_expired_line`（起動時の未認証検知と同じ 1 か所。
    //    どちらの種別になるかは呼び出し側のゲートで決まる —— 送達の証拠がまだ無い worker は
    //    `launch_failed`、動いていた worker が途中で失効したのがこちら）。
    //
    //    窓は末尾 15 行（`api_error` と同じ「いまの阻害」窓）。画面には agent の作業出力も
    //    流れるので、古い失効行やコード・ドキュメントの引用まで遡ると誤検知が増える。
    //    物理行 → 論理行の順で見るのは #1123 と同じ理由（狭いペインでは
    //    `Login expired · Please run /login` が中黒で割れる）
    let login_hit = if legacy_login_expired {
        None
    } else {
        let login_tail = tail_lines(output, LOGIN_EXPIRED_TAIL);
        let newest = |pool: &[&str]| -> Option<(usize, String)> {
            pool.iter()
                .position(|l| crate::orchestrator::agent_cli::login_expired_line(l))
                .map(|i| (i, pool[i].trim().to_string()))
        };
        // **上限行のほうが新しければ見送る**。再ログイン後に上限へ当たった画面では
        // 失効行が上に残っているので、そこで `relogin` を返すと今度は上限側が黙る
        let limit_is_newer = |login_idx: usize, pool: &[&str]| -> bool {
            pool.iter()
                .position(|l| {
                    tako_core::limit_resume::is_limit_exhausted_line(l)
                        || tako_core::limit_resume::entitlement_block_line(l)
                })
                .is_some_and(|limit_idx| limit_idx < login_idx)
        };
        newest(&login_tail)
            .filter(|(idx, _)| !limit_is_newer(*idx, &login_tail))
            .or_else(|| {
                // 論理行（折り返しの結合）側。同じ窓・同じ規則へ通す
                let joined = tako_core::limit_resume::unwrapped_tail_of(output, LOGIN_EXPIRED_TAIL);
                let pool: Vec<&str> = joined.iter().map(String::as_str).collect();
                newest(&pool).filter(|(idx, _)| !limit_is_newer(*idx, &pool))
            })
    };
    if let Some((_, line)) = login_hit {
        return Some((WorkerErrorKind::LoginExpired, line));
    }

    // 1. usage limit 到達（claude / codex）。
    //    **文言の正本は `tako_core::limit_resume::is_limit_exhausted_line`**（#1093）で、
    //    ステータスバーのメーターも同じ規則を通る（判定が 2 か所へ散ると
    //    「自動復帰は動いたのにメーターは `--`」のような食い違いが起きる）。
    //    受ける形は claude の見出しテンプレート `You've hit your <名前>limit…`
    //    （`session limit` / `weekly limit` / `Opus limit` / 支出上限 …）+ codex の
    //    `You've hit your usage limit.` + 旧来の `usage limit reached` / `limit reached … reset`。
    //    「… limit reached, now using …」は自動モデル切替の告知なので正本側で除外している
    for l in &lines {
        if tako_core::limit_resume::is_limit_exhausted_line(l) {
            return Some((WorkerErrorKind::UsageLimit, l.trim().to_string()));
        }
    }
    // 1'. 同じ規則を**折り返しを結合した論理行**にも当てる（#1123）。
    //    返すメッセージも結合後の 1 本なので、`limit_stop` 側の `parse_reset_at` が
    //    別行へ落ちた `resets 5:50am` をそのまま読める
    for l in &unwrapped {
        if tako_core::limit_resume::is_limit_exhausted_line(l) {
            return Some((WorkerErrorKind::UsageLimit, l.trim().to_string()));
        }
    }

    // 1b. **時間では解けない**利用阻害（#1106）。座席種別・管理者による無効化・
    //    グループ枠 $0・クレジットの要求・追加利用ぶんの枯渇・組織でのサービス無効。
    //    文言の正本は `tako_core::limit_resume::entitlement_block_line` で、
    //    **`is_limit_exhausted_line` とは排他**（core 側のテストが固定している）。
    //    受けないと `None` = idle = 「作業完了」に見えてしまい、しかも待っても
    //    直らないので人が気づくまで永久に止まったままになる（#1093 と同じ形の実害）。
    //    上限（1.）より後に見るのは #1093 / #1096 の判定へ 1 ビットも影響させないため
    //    （排他なので順序は結果に出ない）
    for l in &lines {
        if tako_core::limit_resume::entitlement_block_line(l) {
            return Some((WorkerErrorKind::EntitlementBlocked, l.trim().to_string()));
        }
    }
    // 1b'. 阻害の文言も狭いペインでは割れる（#1123）。上限（1'.）より後に見るのは
    //    物理行のときと同じ理由（2 つの規則は排他なので順序は結果に出ない）
    for l in &unwrapped {
        if tako_core::limit_resume::entitlement_block_line(l) {
            return Some((WorkerErrorKind::EntitlementBlocked, l.trim().to_string()));
        }
    }

    // 2. rate limit 起因の選択ダイアログ（codex のモデル切替提案。実採取画面:
    //    「Approaching rate limits / Switch to gpt-… / Press enter to confirm」）。
    //    「Press enter to confirm」単独は通常の確認ダイアログにもあるため使わない
    for l in &lines {
        if l.contains("Approaching rate limits") {
            return Some((WorkerErrorKind::LimitDialog, l.trim().to_string()));
        }
    }

    // 3. API エラー（claude。「API Error: Connection closed mid-response. …」等）。
    //    エラー行はプロンプト直上に出るため末尾 15 行に限定する
    //    （復帰後の作業完了時にスクロールバック上へ残った古いエラー行への誤検知を抑える）。
    //    「Retrying in 4 seconds… (attempt 3/10)」が見えている間は自動リトライ中 =
    //    まだ停止と確定しない
    let tail15 = tail_lines(output, 15);
    if tail15.iter().any(|l| l.contains("Retrying")) {
        return None;
    }
    for l in &tail15 {
        if l.contains("API Error") {
            return Some((WorkerErrorKind::ApiError, l.trim().to_string()));
        }
    }

    // 3'. 末尾 15 行の窓の外へ押し出された**接続系の**エラー（#1847）。狭いペインではエラーの
    //    行もフッター（区切り線・入力欄・ステータスライン・帯）も折り返して増え、締めの行が
    //    2 行に割れたり通知行（#2157）が挟まったりすると、エラーの頭の行が 15 行の外へ出る
    //    （status が idle・recommended_action が null のまま = 9/29 の回線断で 7 体を朝まで放置）。
    //    ネット復帰の再開（#2112）と**同じ判定**（入力欄を錨に上へ辿る `net_stop::detect`）を通し、
    //    止まっていると言えるとき（生成中でない・最後の項目が人の発言でない・同じターンに
    //    失効 / 上限 / 阻害の行が無い）だけ採る。これで status と再開の判定が食い違わない。
    //    錨で辿るので窓は要らず、材料は画面全体（`whole_screen`）があればそれを使う
    if !tako_core::dialog::legacy_1847() {
        let screen: Vec<String> = whole_screen
            .unwrap_or(output)
            .lines()
            .map(str::to_string)
            .collect();
        if let crate::net_stop::NetScreen::Stopped(stop) = crate::net_stop::detect(&screen) {
            return Some((WorkerErrorKind::ApiError, stop.message));
        }
    }

    None
}

// --- #243: 質問検知・モデル切替検知・context_high ---

/// worker イベントの種別（worker_status の events 配列に載せる。#243）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkerEventKind {
    /// worker が質問している（idle + 画面末尾に質問パターン）
    Question,
    /// worker が permission ダイアログで停止している（#319）
    PermissionDialog,
    /// worker が permission 以外の選択肢ダイアログで停止している（#748）。
    /// `dialog_kind` は種別 slug（usage_limit / plan_confirm / select / trust / bypass /
    /// auto_mode_unchecked / command_window = 人が打ったスラッシュコマンドの窓 #3086）
    ChoiceDialog {
        dialog_kind: String,
        recommended_action: String,
    },
    /// claude の自動モデル切替が発生した
    ModelSwitched { from: String, to: String },
    /// ctx 使用率が閾値（60%）を超えた
    ContextHigh { percent: u64 },
    /// spawn 後にプロンプトが届いていない疑い（#390）。
    /// レジストリ登録済み claude worker で transcript（session_id）未観測のまま
    /// 猶予時間を超過し、かつ画面が busy でない・実行中子プロセスも無い場合に発火
    PromptUndelivered { seconds_since_spawn: i64 },
    /// spawn 後の猶予を過ぎたが、**この系統には送達を裏づける一次シグナルが無い**（#983）。
    ///
    /// `PromptUndelivered` と分けてあるのは、未達だと断定できないから。
    /// supervisor の自動再送（`recover_prompt_undelivered`）は `prompt_undelivered`
    /// だけを見るので、こちらでは撃たれない = 二重指示事故にならない。
    /// **黙る代わりに「確かめてから再送する」次の一手を出す**のがこのイベントの役目
    PromptDeliveryUnverified {
        seconds_since_spawn: i64,
        /// 一次シグナルを持たない系統の名前（claude / codex / agy / …）
        agent: String,
    },
    /// エージェント CLI プロセスの死亡疑い（#390。SIGSEGV 等の突然死）。
    /// レジストリ登録済み worker で session_id 検出済み（= 一度は起動した）なのに
    /// tmux セッション配下の実行中子プロセスが消えた場合に発火。
    /// `resume_command` があれば claude --resume で文脈ごと復旧できる
    AgentDead { resume_command: Option<String> },
    /// 人間が busy 中に打った指示が claude のメッセージキューに未送信のまま残っている（#572）。
    /// 入力欄自体は空なので Enter 単独送達では発火しない（`Up` で取り出してから送る）。
    /// tako は idle が続けば自動で送り出すが、キューはペインが消えると失われるため
    /// master にも知らせる（ペインを閉じる前に消化させる判断材料）
    QueuedMessagesPending,
}

/// worker_status の events 配列に載せる 1 イベント
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerEvent {
    pub kind: WorkerEventKind,
}

impl WorkerEvent {
    pub fn to_json(&self) -> Value {
        match &self.kind {
            WorkerEventKind::Question => json!({ "kind": "question" }),
            WorkerEventKind::PermissionDialog => json!({ "kind": "permission_dialog" }),
            WorkerEventKind::ChoiceDialog {
                dialog_kind,
                recommended_action,
            } => json!({
                "kind": "choice_dialog",
                "dialog_kind": dialog_kind,
                "recommended_action": recommended_action,
            }),
            WorkerEventKind::ModelSwitched { from, to } => {
                json!({ "kind": "model_switched", "from": from, "to": to })
            }
            WorkerEventKind::ContextHigh { percent } => {
                json!({ "kind": "context_high", "percent": percent })
            }
            WorkerEventKind::PromptUndelivered {
                seconds_since_spawn,
            } => {
                json!({
                    "kind": "prompt_undelivered",
                    "seconds_since_spawn": seconds_since_spawn,
                    "recommended_action": "resend_prompt",
                })
            }
            WorkerEventKind::PromptDeliveryUnverified {
                seconds_since_spawn,
                agent,
            } => {
                json!({
                    "kind": "prompt_delivery_unverified",
                    "seconds_since_spawn": seconds_since_spawn,
                    "agent": agent,
                    // **resend_prompt にしない**: 未達と確定していないので、
                    // 自動で撃つと同じ依頼を二度渡すことになる（#1015 の事故）
                    "recommended_action": "verify_then_resend",
                })
            }
            WorkerEventKind::AgentDead { resume_command } => {
                json!({
                    "kind": "agent_dead",
                    "resume_command": resume_command,
                    "recommended_action": "resume_session",
                })
            }
            WorkerEventKind::QueuedMessagesPending => {
                json!({
                    "kind": "queued_messages_pending",
                    "recommended_action": "wait_for_delivery",
                })
            }
        }
    }
}

/// worker の画面が「質問している」パターンを含むか検出する（#243）。
/// **idle 確定後の画面に対して使う**こと。busy 中の質問は質問ではなく作業中。
///
/// パターンは実採取画面由来:
/// - claude: 「? 」で始まる行（確認質問）、末尾が「?」の行（自由質問）
/// - claude: 選択肢パターン（「1.」「2.」が連続する行）
/// - claude / codex: 「Should I」「Would you like」「Do you want」等の決まり文句
/// - 誤発火防止: 「? for shortcuts」（agy フッター）は除外
pub fn detect_worker_question(output: &str) -> bool {
    let lines = tail_lines(output, 15);

    for l in &lines {
        let t = l.trim();
        // agy フッターの「? for shortcuts」を除外
        if t.contains("? for shortcuts") {
            continue;
        }
        // 「? 」で始まる行（claude の yes/no 確認）
        if t.starts_with("? ") {
            return true;
        }
    }

    // 質問の決まり文句（末尾 15 行に 1 つでもあれば）
    for l in &lines {
        let t = l.trim();
        if t.contains("Should I ")
            || t.contains("Would you like")
            || t.contains("Do you want")
            || t.contains("Which ")
            || t.contains("Shall I ")
        {
            return true;
        }
        // 末尾が ? または ？ の行（「?」単独はフッター由来の可能性があるので除外）
        if t.len() > 1
            && (t.ends_with('?') || t.ends_with('\u{ff1f}'))
            && !t.contains("? for shortcuts")
        {
            return true;
        }
    }

    // 選択肢パターン: 「1. ...」「2. ...」が末尾 10 行に複数行ある
    let choice_count = tail_lines(output, 10)
        .iter()
        .filter(|l| {
            let t = l.trim().trim_start_matches(['›', ' ']);
            // 「N. テキスト」パターン（N は 1〜9）
            t.len() > 2
                && t.as_bytes()[0].is_ascii_digit()
                && t.as_bytes()[1] == b'.'
                && t.as_bytes()[2] == b' '
        })
        .count();
    if choice_count >= 2 {
        return true;
    }

    false
}

/// 自動モデル切替の告知行を検出し、from/to を返す（#243）。
/// パターン: 「{model} limit reached, now using {model}」
/// 既存の detect_worker_error では除外（worker は止まらない）されていた情報を、
/// events として master に通知する
pub fn detect_model_switched(output: &str) -> Option<(String, String)> {
    let lines = tail_lines(output, 30);
    for l in &lines {
        // 「Claude Opus 4.6 limit reached, now using Claude Sonnet 4.5」
        // 「5-hour limit reached, now using Claude Sonnet 4.5」
        if let Some(pos) = l.find("limit reached, now using") {
            let from = l[..pos].trim().trim_start_matches("⎿ ").trim().to_string();
            let to = l[pos + "limit reached, now using".len()..]
                .trim()
                .to_string();
            if !to.is_empty() {
                return Some((from, to));
            }
        }
    }
    None
}

/// context_high の閾値（%）
pub const CONTEXT_HIGH_THRESHOLD: u32 = 60;

/// worker_status の応答から events 配列を構築する（#243）。`ctx_percent` には閾値と比べる値
/// （#3144 の `ctx_usage::CtxResolution::judged`。モデルの窓ではなく圧縮の窓に対する割合を含む）を渡す。
/// 画面の末尾（`recent_output`）だけでダイアログも判定する形（テスト・単体の呼び出し用）
pub fn collect_worker_events(
    status: &str,
    recent_output: Option<&str>,
    ctx_percent: Option<u32>,
) -> Vec<WorkerEvent> {
    collect_worker_events_on(status, recent_output, recent_output, ctx_percent)
}

/// [`collect_worker_events`] の本体。dispatch の finish_worker_status から呼ばれる。
///
/// 選択肢ダイアログだけは `dialog_screen`（画面全体）で判定する（#1847）。狭いペインの
/// ダイアログは末尾 30 行に収まらず、`choice_dialog` フィールドは画面全体で見つけたのに
/// events は見つけない、という食い違いを作らないため。質問・モデル切替は従来どおり末尾で見る
pub fn collect_worker_events_on(
    status: &str,
    recent_output: Option<&str>,
    dialog_screen: Option<&str>,
    ctx_percent: Option<u32>,
) -> Vec<WorkerEvent> {
    let mut events = Vec::new();
    let stopped = status == "idle" || status == "error" || status == "waiting";

    // permission ダイアログの実在（#319 / #577）。question より具体的な状態なので
    // 先に判定し、両方を出さない（master が respond ではなく通常の質問応答へ
    // 流れるのを防ぐ。permission ダイアログの文面は "Do you want to proceed?" 等で
    // question パターンにも必ず掛かる）
    // #748: 種別つきで 1 回だけ検知する（permission / それ以外を同じ構造検知から出す）
    let dialog = if stopped {
        dialog_screen.and_then(|out| {
            let lines: Vec<String> = out.lines().map(|l| l.to_string()).collect();
            crate::claude_tui::detect_choice_dialog(&lines)
        })
    } else {
        None
    };
    let permission = dialog
        .as_ref()
        .is_some_and(|d| d.kind == crate::claude_tui::DialogKind::Permission);

    // question: idle / error / waiting 時のみ（busy 中の質問文言はまだ作業途中）。
    // #748: ダイアログが実在するときは question を出さない（permission 限定だった）。
    // ダイアログ待ちを「質問」として通知すると master は本文へ返信しようとして
    // 送達が入力欄と混線する（#748 の観測 2 / 4）
    if stopped && dialog.is_none() {
        if let Some(out) = recent_output {
            if detect_worker_question(out) {
                events.push(WorkerEvent {
                    kind: WorkerEventKind::Question,
                });
            }
        }
    }

    // permission_dialog: 停止側の状態で画面に permission ダイアログがあれば記録
    // （#319。#577 で `waiting` 限定をやめた: claude agents は waiting を返さないので
    // status が idle のまま permission 待ちになる経路がある）
    if permission {
        events.push(WorkerEvent {
            kind: WorkerEventKind::PermissionDialog,
        });
    } else if let Some(d) = dialog.as_ref() {
        // #748: permission 以外の選択肢ダイアログ（usage limit の対処選択・モデル選択・
        // plan 確認・AskUserQuestion 等）も種別つきで通知する
        events.push(WorkerEvent {
            kind: WorkerEventKind::ChoiceDialog {
                dialog_kind: d.kind.as_str().to_string(),
                recommended_action: d.kind.recommended_action().to_string(),
            },
        });
    }

    // model_switched: status に関係なく画面に告知があれば記録
    if let Some(out) = recent_output {
        if let Some((from, to)) = detect_model_switched(out) {
            events.push(WorkerEvent {
                kind: WorkerEventKind::ModelSwitched { from, to },
            });
        }
    }

    // context_high: 閾値超えなら
    if let Some(pct) = ctx_percent {
        if pct >= CONTEXT_HIGH_THRESHOLD {
            events.push(WorkerEvent {
                kind: WorkerEventKind::ContextHigh {
                    percent: pct as u64,
                },
            });
        }
    }

    events
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use super::*;

    #[test]
    fn run_registryは実行中を残して完了履歴を上限まで削減する() {
        let mut registry = RunRegistry::new();
        for index in 0..(MAX_COMPLETED_RUNS + 4) {
            registry.entries.insert(
                format!("done-{index}"),
                RunEntry {
                    pane_id: index as u64,
                    spawned_by: 0,
                    tmux_session: None,
                    auto_close: false,
                    output_lines: 1,
                    started_at: Instant::now(),
                    snapshot: Arc::new(Mutex::new(RunSnapshot {
                        worker_status: "idle".into(),
                        elapsed_secs: 0,
                    })),
                    completed: Arc::new(Mutex::new(Some(RunCompleted {
                        outcome: WatchOutcome::Idle { ctx_percent: None },
                        elapsed_secs: 0,
                    }))),
                },
            );
        }
        registry.entries.insert(
            "running".into(),
            RunEntry {
                // 固定 ID 安全: 実行の台帳（RunRegistry）の削減だけを見るテストで、ペインを引かない
                pane_id: 999,
                spawned_by: 0,
                tmux_session: None,
                auto_close: false,
                output_lines: 1,
                started_at: Instant::now(),
                snapshot: Arc::new(Mutex::new(RunSnapshot {
                    worker_status: "busy".into(),
                    elapsed_secs: 0,
                })),
                completed: Arc::new(Mutex::new(None)),
            },
        );

        registry.prune_completed();

        assert_eq!(registry.entries.len(), MAX_COMPLETED_RUNS + 1);
        assert!(registry.entries.contains_key("running"));
    }

    /// ❯ プロンプトつきの idle 画面
    const IDLE_SCREEN: &str = "作業が完了しました\n❯ \n──────\nmodel: opus";
    /// busy パターンつきの画面
    const BUSY_SCREEN: &str = "Thinking…\nesc to interrupt";

    /// 応答列を順に返す exec モック。受け取った Request も記録する
    struct ExecScript {
        responses: VecDeque<Result<Value, String>>,
        seen: Vec<Request>,
    }

    impl ExecScript {
        fn new(responses: Vec<Result<Value, String>>) -> Self {
            Self {
                responses: responses.into(),
                seen: Vec::new(),
            }
        }
    }

    fn status(status: &str, recent: &str, source: &str) -> Result<Value, String> {
        Ok(json!({
            "status": status,
            "recent_output": recent,
            "status_source": source,
            "ctx_percent": 42,
        }))
    }

    fn watch_opts(pane_id: u64, timeout: Option<Duration>) -> WatchOptions {
        WatchOptions {
            pane_id,
            session_id: None,
            // None にして実 tmux への生存確認をスキップする（単体テスト用）
            tmux_session: None,
            timeout,
            initial_delay: Duration::ZERO,
            interval: Duration::ZERO,
        }
    }

    fn run_wait(script: &mut ExecScript, opts: &WatchOptions) -> WatchOutcome {
        let mut exec = |req: Request| {
            script.seen.push(req);
            script
                .responses
                .pop_front()
                .expect("スクリプトの応答が尽きた")
        };
        wait_for_worker(&mut exec, opts, None)
    }

    /// #2413: 起動待ちの worker（画面は素のシェル）を完了と読まない。起きた直後の 1 回は
    /// spawn 直後と同じく待ち直して読み捨て、その後は通常の判定へ戻る
    #[test]
    fn issue2413_起動待ちの間は完了と読まず_起きたら待ち直す() {
        let mut script = ExecScript::new(vec![
            status("launch_waiting", "% ", "screen"),
            status("launch_waiting", "% ", "screen"),
            status("launch_waiting", "% ", "screen"),
            status("idle", "% ", "screen"),
            status("idle", IDLE_SCREEN, "agents"),
            status("idle", IDLE_SCREEN, "agents"),
            status("idle", IDLE_SCREEN, "agents"),
        ]);
        let outcome = run_wait(&mut script, &watch_opts(1, Some(Duration::from_secs(60))));
        assert!(matches!(outcome, WatchOutcome::Idle { .. }), "{outcome:?}");
        assert!(script.responses.is_empty(), "起きた直後の 1 回を読み捨てる");
    }

    /// #2413 の受け入れ条件 1（run）: spawn が起動待ちを返したら、run の開始の応答に `launch_gate` を載せ、
    /// 待っている間の `run_status` は `launch_waiting`（理由つき）。起動待ちが無くなれば通常の状態へ戻る
    #[test]
    fn issue2413_runの開始と状態は起動待ちを返す() {
        use tako_core::queue::MachineView;
        use tako_core::resources::Pressure;
        crate::launch_gate::enable_for_test(
            Some(MachineView {
                total_mb: 36 * 1024,
                available_mb: Some(20 * 1024),
                pressure: Some(Pressure::Warn),
                swap_used_mb: Some(0),
                swap_growth: None,
            }),
            Duration::from_secs(60),
        );
        let pane = 77_413;
        let held = crate::launch_gate::request(crate::launch_gate::LaunchRequest {
            pane,
            kind: crate::launch_gate::LaunchKind::Spawn,
            agent: "claude".into(),
            label: "r".into(),
            role: None,
            action: crate::launch_gate::LaunchAction::Command {
                command: "claude".into(),
                prompt: None,
            },
        });
        let gate = match held {
            crate::launch_gate::Decision::Wait(v) => v,
            crate::launch_gate::Decision::Now(_) => panic!("warn で起こした"),
        };
        let mut exec = |_req: Request| -> Result<Value, String> {
            Ok(json!({ "pane_id": pane, "spawned_by": 1, "launch_gate": gate.clone() }))
        };
        let opts = RunOptions {
            project: "p".into(),
            prompt: "x".into(),
            label: None,
            model: None,
            effort: None,
            agent: None,
            pane: Some(1),
            tab: None,
            caller_role: None,
            timeout: Duration::from_secs(60),
            auto_close: false,
            output_lines: 10,
            initial_delay: Duration::from_millis(10),
            interval: Duration::from_millis(10),
            task_type: None,
            account: None,
        };
        // 完了待ちのスレッド: 起動待ちを 3 回見てから消える（gone で終わる = スレッドを残さない）
        let started = run_start(&mut exec, &opts, || {
            let mut n = 0u32;
            Box::new(move |_req: Request| {
                n += 1;
                Ok(json!({ "status": if n <= 3 { "launch_waiting" } else { "gone" } }))
            })
        })
        .unwrap();
        assert_eq!(started["launch_gate"]["state"], "waiting");
        assert_eq!(started["launch_gate"]["code"], "pressure_warn");
        let run_id = started["run_id"].as_str().unwrap().to_string();
        let st = run_status(&run_id).unwrap();
        assert_eq!(st["status"], "launch_waiting", "{st}");
        assert_eq!(st["launch_gate"]["position"], 1);
        // 上書きで起こした後（tick が Starting にする前は起こすと決めた = まだ待ちの印）も、状態は理由つきで読める
        crate::launch_gate::start_now(pane).unwrap();
        assert_eq!(
            run_status(&run_id).unwrap()["launch_gate"]["state"],
            "starting"
        );
    }

    /// #2426 の完了待ちの台本: 呼ばれるたびに回数を `calls` へ送り、`woke` が立つまでは `launch_waiting`、
    /// 立った後は `after` を返す。初期待ちは本番（20 秒）より長い 1 時間 = 先に寝る版はここで止まる
    fn issue2426_起動待ちから始まるrun(
        after: &'static str,
    ) -> (
        Arc<Mutex<RunSnapshot>>,
        Arc<std::sync::atomic::AtomicBool>,
        std::sync::mpsc::Receiver<u32>,
        std::sync::mpsc::Receiver<WatchOutcome>,
    ) {
        use std::sync::atomic::{AtomicBool, Ordering};
        // run_start が spawn の応答の起動待ちを見て作るのと同じ進捗
        let snapshot = Arc::new(Mutex::new(RunSnapshot {
            worker_status: "launch_waiting".into(),
            elapsed_secs: 0,
        }));
        let woke = Arc::new(AtomicBool::new(false));
        let (calls_tx, calls) = std::sync::mpsc::channel();
        let (done_tx, done) = std::sync::mpsc::channel();
        let snap = Arc::clone(&snapshot);
        let woke_poll = Arc::clone(&woke);
        std::thread::spawn(move || {
            let mut n = 0u32;
            let mut exec = move |_req: Request| -> Result<Value, String> {
                n += 1;
                let _ = calls_tx.send(n);
                let status = if woke_poll.load(Ordering::SeqCst) {
                    after
                } else {
                    "launch_waiting"
                };
                Ok(json!({ "status": status }))
            };
            let opts = WatchOptions {
                initial_delay: Duration::from_secs(3600),
                interval: Duration::from_millis(5),
                ..watch_opts(1, None)
            };
            let _ = done_tx.send(wait_for_worker(&mut exec, &opts, Some(&snap)));
        });
        (snapshot, woke, calls, done)
    }

    /// #2426（実 GUI の e2e ④）: spawn が起動待ちを返した run の完了待ちは、初期待ちを先に寝ずに
    /// 待っている間も読み、起きたのを見たら進捗を `starting` へ直してから初期待ちを置く。修正前は初期待ちを
    /// 先に寝て、起きた後も進捗が `launch_waiting` のまま残った（見張りの 30 秒は固まりの番で、所要は比べない）
    #[test]
    fn issue2426_起動待ちから始まったrunは初期待ちを先に寝ず_起きたら進捗を起動中へ直す() {
        use std::sync::atomic::Ordering;
        let guard = Duration::from_secs(30);
        let (snapshot, woke, calls, _done) = issue2426_起動待ちから始まるrun("busy");
        // 待っている間に 2 回読む（初期待ちを先に寝る版はここで止まる）
        for want in 1..=2 {
            assert_eq!(
                calls.recv_timeout(guard).ok(),
                Some(want),
                "orchestrator/wait.rs の wait_for_worker が起動待ちの run で初期待ちを先に寝た"
            );
        }
        assert_eq!(snapshot.lock().unwrap().worker_status, "launch_waiting");
        woke.store(true, Ordering::SeqCst);
        // 起きたのを見る 1 回 → 進捗は起動中（その後の初期待ち 1 時間のあいだ読み直さない）。
        // 状態で待つ（5 ms × 6000 = 30 秒は固まりの番）
        let mut status = String::new();
        for _ in 0..6000 {
            status = snapshot.lock().unwrap().worker_status.clone();
            if status != "launch_waiting" {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            status, "starting",
            "起きた後の進捗が起動待ちのまま（run_status が launch_waiting を返し続ける）"
        );
    }

    /// #2426 のエッジケース: 起動待ちのまま閉じられた run（gone）は起きたと読まない = 初期待ちを置かず、
    /// 進捗を `starting` にせず、gone の判定（3 回）で終わる
    #[test]
    fn issue2426_起動待ちのまま閉じたrunは起きたと読まずに終わる() {
        use std::sync::atomic::Ordering;
        let (snapshot, woke, calls, done) = issue2426_起動待ちから始まるrun("gone");
        assert_eq!(calls.recv_timeout(Duration::from_secs(30)).ok(), Some(1));
        woke.store(true, Ordering::SeqCst);
        let outcome = done.recv_timeout(Duration::from_secs(30));
        assert_eq!(
            outcome.ok(),
            Some(WatchOutcome::Gone),
            "閉じたのを起きたと読んで初期待ちに入った（orchestrator/wait.rs の wait_for_worker）"
        );
        assert_eq!(snapshot.lock().unwrap().worker_status, "gone");
    }

    #[test]
    fn agentsソースのidleは3回連続で完了と判定する() {
        let mut script = ExecScript::new(vec![
            status("idle", IDLE_SCREEN, "agents"),
            status("idle", IDLE_SCREEN, "agents"),
            status("idle", IDLE_SCREEN, "agents"),
        ]);
        let outcome = run_wait(&mut script, &watch_opts(7, None));
        assert_eq!(
            outcome,
            WatchOutcome::Idle {
                ctx_percent: Some(42)
            }
        );
        assert_eq!(script.seen.len(), 3);
    }

    #[test]
    fn 画面推定のidleは8回連続を要求する() {
        let mut responses: Vec<_> = (0..8)
            .map(|_| status("unknown", IDLE_SCREEN, "screen"))
            .collect();
        responses.push(status("unknown", IDLE_SCREEN, "screen")); // 予備（呼ばれないはず）
        let mut script = ExecScript::new(responses);
        let outcome = run_wait(&mut script, &watch_opts(7, None));
        assert!(matches!(outcome, WatchOutcome::Idle { .. }));
        assert_eq!(script.seen.len(), 8);
    }

    #[test]
    fn busy画面はidle判定を取り消す() {
        // idle(busy 画面) が挟まると streak が振り出しに戻る
        let mut script = ExecScript::new(vec![
            status("idle", IDLE_SCREEN, "agents"),
            status("idle", IDLE_SCREEN, "agents"),
            status("idle", BUSY_SCREEN, "agents"),
            status("idle", IDLE_SCREEN, "agents"),
            status("idle", IDLE_SCREEN, "agents"),
            status("idle", IDLE_SCREEN, "agents"),
        ]);
        let outcome = run_wait(&mut script, &watch_opts(7, None));
        assert!(matches!(outcome, WatchOutcome::Idle { .. }));
        assert_eq!(script.seen.len(), 6);
    }

    #[test]
    fn goneは3回連続で消滅と判定する() {
        // #267: 閾値を 2→3 に引き上げ（一時的な IPC 断での偽 GONE 防止）
        let mut script = ExecScript::new(vec![
            status("gone", "", "none"),
            status("gone", "", "none"),
            status("gone", "", "none"),
        ]);
        let outcome = run_wait(&mut script, &watch_opts(7, None));
        assert_eq!(outcome, WatchOutcome::Gone);
    }

    #[test]
    fn 実行エラーも3回連続でgoneと判定する() {
        let mut script = ExecScript::new(vec![
            Err("IPC 断".into()),
            Err("IPC 断".into()),
            Err("IPC 断".into()),
        ]);
        let outcome = run_wait(&mut script, &watch_opts(7, None));
        assert_eq!(outcome, WatchOutcome::Gone);
    }

    #[test]
    fn タイムアウトで打ち切る() {
        let mut script = ExecScript::new(vec![]);
        let outcome = run_wait(&mut script, &watch_opts(7, Some(Duration::ZERO)));
        assert_eq!(outcome, WatchOutcome::Timeout);
        assert!(script.seen.is_empty());
    }

    #[test]
    fn run_workerはreadのtextをoutputへ写す() {
        // #82 回帰テスト: dispatch の Read 応答（{"pane","text"}）の text が
        // output に入ること。spawn → idle×3 → read → close の順で応答を組む
        let mut script = ExecScript::new(vec![
            Ok(json!({ "pane_id": 9, "spawned_by": 1, "tmux_session": "tako-w9" })),
            status("idle", IDLE_SCREEN, "agents"),
            status("idle", IDLE_SCREEN, "agents"),
            status("idle", IDLE_SCREEN, "agents"),
            Ok(json!({ "pane": 9, "text": "worker の成果テキスト" })),
            Ok(json!({ "closed": 9 })),
        ]);
        let opts = RunOptions {
            project: "demo".into(),
            prompt: "やって".into(),
            label: None,
            model: None,
            effort: None,
            agent: None,
            pane: Some(1),
            tab: None,
            caller_role: None,
            timeout: Duration::from_secs(60),
            auto_close: true,
            output_lines: 200,
            initial_delay: Duration::ZERO,
            interval: Duration::ZERO,
            task_type: None,
            account: None,
        };
        let mut spawned = None;
        let result = {
            let mut exec = |req: Request| {
                script.seen.push(req);
                script
                    .responses
                    .pop_front()
                    .expect("スクリプトの応答が尽きた")
            };
            run_worker(&mut exec, &opts, &mut |pane, tmux| {
                spawned = Some((pane, tmux.map(String::from)));
            })
            .expect("run_worker は成功する")
        };
        assert_eq!(result["status"], "completed");
        assert_eq!(result["output"], "worker の成果テキスト");
        assert_eq!(result["pane_id"], 9);
        assert_eq!(result["closed"], true);
        assert_eq!(spawned, Some((9, Some("tako-w9".to_string()))));
        // Read は spawn の tmux_session を引き継ぎ、末尾行数を渡す
        assert!(script.seen.iter().any(|r| matches!(
            r,
            Request::Read { pane: Some(9), lines: Some(200), tmux_session: Some(s) } if s == "tako-w9"
        )));
        // 完了後は force close
        assert!(script.seen.iter().any(|r| matches!(
            r,
            Request::Close {
                pane: Some(9),
                force: true,
                caller_role: None,
                caller_pane: None,
            }
        )));
    }

    #[test]
    fn run_workerはタイムアウト時も途中結果を返す() {
        let mut script = ExecScript::new(vec![
            Ok(json!({ "pane_id": 9, "spawned_by": 1, "tmux_session": null })),
            Ok(json!({ "pane": 9, "text": "途中経過" })),
            Ok(json!({ "closed": 9 })),
        ]);
        let opts = RunOptions {
            project: "demo".into(),
            prompt: "やって".into(),
            label: None,
            model: None,
            effort: None,
            agent: None,
            pane: Some(1),
            tab: None,
            caller_role: None,
            timeout: Duration::ZERO,
            auto_close: true,
            output_lines: 50,
            initial_delay: Duration::ZERO,
            interval: Duration::ZERO,
            task_type: None,
            account: None,
        };
        let result = {
            let mut exec = |req: Request| {
                script.seen.push(req);
                script
                    .responses
                    .pop_front()
                    .expect("スクリプトの応答が尽きた")
            };
            run_worker(&mut exec, &opts, &mut |_, _| {}).expect("成功する")
        };
        assert_eq!(result["status"], "timeout");
        assert_eq!(result["output"], "途中経過");
    }

    #[test]
    fn 画面判定ヒューリスティックはフッター越しのプロンプトを拾う() {
        assert!(screen_looks_idle(IDLE_SCREEN));
        assert!(!screen_looks_idle("Thinking…\nまだ作業中"));
        assert!(screen_looks_busy(BUSY_SCREEN));
        assert!(!screen_looks_busy(IDLE_SCREEN));
        // #571: 強マーカーはフッター越し（末尾 5 行より前）でも拾う。
        // 旧実装はここを拾えず、claude の busy 判定が常に false だった
        let behind_footer = format!("esc to interrupt\n{}", "行\n".repeat(6));
        assert!(screen_looks_busy(&behind_footer));
        // ただし強マーカーの届く範囲にも限りがある（recent_output の 30 行内）
        let far_above = format!("esc to interrupt\n{}", "行\n".repeat(25));
        assert!(!screen_looks_busy(&far_above));
        // 弱マーカーは従来どおり末尾 5 行限定（完了済みツール行への誤爆防止）
        let weak_behind_footer = format!("Running tests\n{}", "行\n".repeat(6));
        assert!(!screen_looks_busy(&weak_behind_footer));
    }

    // --- #571: 実採取した claude TUI 画面（2026-07-27。フッター 8 行） ---

    /// **作業中**の claude。スピナー `✽ Misting… (10m 49s …)` は末尾から 9 行目にあり、
    /// 旧実装（末尾 5 行）では一度も届かなかった
    const CLAUDE_BUSY_SCREEN_V2: &str = "\
⏺ 実測プローブ用に、本番の生画面を採取します。\n\
\n\
⏺ Searching for 5 patterns, reading 2 files, calling tako, running 13\n\
  shell commands…\n\
\n\
✽ Misting… (10m 49s · ↓ 35.8k tokens)\n\
\n\
──────────────────────────────────────────────────────────────────────\n\
❯ \n\
──────────────────────────────────────────────────────────────────────\n\
  [Opus 5 · MAX]  🔧 worker: tako:571\n\
  ctx  23% ██░░░░░░░░\n\
  5h   20% ██░░░░░░░░ (→2h33m)\n\
  7d   16% █░░░░░░░░░ (→5d10h)\n\
  ⏵⏵ auto mode on (shift+tab to cycle) · ← for agents";

    /// **入力待ち**の claude。完了行は `✻ Cogitated for …` で括弧つき経過時間を持たない
    const CLAUDE_IDLE_SCREEN_V2: &str = "\
  エディタは時間をおけば戻る見込みです。今すぐ\n\
  再試行するか、少し待ってから続行するかご指示ください。\n\
\n\
✻ Cogitated for 2h 3m 31s\n\
         new task? /clear to save 500k tokens\n\
──────────────────────────────────────────────\n\
❯ \n\
──────────────────────────────────────────────\n\
  [Opus 5 (1M context) · MAX]  🔧 worker: bu…\n\
  ctx  50% █████░░░░░\n\
  5h   36% ███░░░░░░░ (→2h06m)\n\
  7d    7% ░░░░░░░░░░ (→6d20h)\n\
  ⏵⏵ auto mode on (shift+tab to cycle) · ← f…";

    /// **入力待ち**だが、会話部分に完了済みツール行（`⏺ Reading …`）が残っている画面。
    /// 弱マーカーの探索範囲を広げると、この画面が永遠に busy になる（#571 と同じ「不検知」）
    const CLAUDE_IDLE_WITH_TOOL_LOG_SCREEN: &str = "\
⏺ Reading 3 files, Running 2 shell commands, Writing 1 file…\n\
  ⎿  完了しました\n\
\n\
✻ Cogitated for 1m 2s\n\
──────────────────────────────────────────────\n\
❯ \n\
──────────────────────────────────────────────\n\
  [Opus 5 · MAX]  🔧 worker: tako:571\n\
  ctx  23% ██░░░░░░░░\n\
  5h   20% ██░░░░░░░░ (→2h33m)\n\
  7d   16% █░░░░░░░░░ (→5d10h)\n\
  ⏵⏵ auto mode on (shift+tab to cycle) · ← for agents";

    #[test]
    fn 実採取claude画面のbusyとidleを取り違えない() {
        // 修正前はここが false（= 画面 busy 判定が完全に盲目）だった
        assert!(
            screen_looks_busy(CLAUDE_BUSY_SCREEN_V2),
            "スピナーはフッター 8 行の向こうにある"
        );
        assert!(
            !screen_looks_busy(CLAUDE_IDLE_SCREEN_V2),
            "完了行 `Cogitated for` を busy と読まない"
        );
        assert!(screen_looks_idle(CLAUDE_IDLE_SCREEN_V2));
        // busy 中も ❯ は見えている（wait_for_worker / dispatch は busy を優先する構造）
        assert!(screen_looks_idle(CLAUDE_BUSY_SCREEN_V2));
    }

    #[test]
    fn 完了済みツールログのある入力待ち画面をbusyと誤判定しない() {
        assert!(
            !screen_looks_busy(CLAUDE_IDLE_WITH_TOOL_LOG_SCREEN),
            "Reading / Running / Writing は完了行にも出る弱マーカー。範囲を広げてはいけない"
        );
        assert!(screen_looks_idle(CLAUDE_IDLE_WITH_TOOL_LOG_SCREEN));
    }

    #[test]
    fn スピナー判定は括弧の中身で作業中を見分ける() {
        // 語には依存しない（claude のスピナー語は毎回変わる）
        assert!(screen_looks_busy("✽ Herding… (3s)"));
        assert!(screen_looks_busy("✽ Puzzling... (1m 12s · ↑ 2k tokens)"));
        assert!(screen_looks_busy("• Working (3s • esc to interrupt)"));
        // 経過時間で始まらない括弧には反応しない
        assert!(!screen_looks_busy("結果をまとめました… (詳細は下記)"));
        assert!(!screen_looks_busy(
            "  Output written on main.pdf (10 pages)"
        ));
        assert!(!screen_looks_busy("  5h   20% ██░░░░░░░░ (→2h33m)"));
    }

    /// #571 で master が応急監視中に実測した「画面判定を破る表示状態」（2026-07-27）。
    /// どれか 1 つでも busy と読めないと、画面フォールバック経路が偽 IDLE を出す
    #[test]
    fn masterが実測したスピナーの全バリエーションをbusyと読む() {
        let busy_samples = [
            // 拡張思考中は esc to interrupt が消える
            "✻ Misting… (3m 27s · ↓ 8.4k tokens · thinking with max effort)",
            "✳ Misting… (6m 30s · still thinking with max effort)",
            // 経過時間もトークン数も出ない形
            "✶ Sautéing… (thinking)",
            // 1 時間超えで Nh が付く
            "· Sautéing… (1h 7m 16s)",
            // glyph は ✻ ✶ ✳ ✽ · と揺れる
            "✽ Baking… (12s)",
            "· Misting… (1h 22m 18s)",
        ];
        for s in busy_samples {
            assert!(screen_looks_busy(s), "busy と読めていない: {s}");
        }

        // 逆方向: idle でのみ観測される行を busy と読まない
        let idle_samples = [
            "✻ Baked for 10m 55s",
            "✻ Cogitated for 2h 3m 31s",
            "                         new task? /clear to save 500k tokens",
        ];
        for s in idle_samples {
            assert!(!screen_looks_busy(s), "busy と誤読している: {s}");
        }
        // agy フッターのモデル名（常時表示）に誤爆しない
        assert!(!screen_looks_busy(
            "? for shortcuts   Claude Opus 4.6 (Thinking)"
        ));
    }

    #[test]
    fn 拡張思考中のスピナーはフッター越しでも拾う() {
        // 実配置（スピナー → Tip ブロック → 区切り線 → 入力欄 → フッター 5 行）で
        // 末尾から 12 行目に来るケース。ここを外すと偽 IDLE になる
        let screen = "\
⏺ 調査を続けます\n\
\n\
✶ Sautéing… (thinking)\n\
  ⎿  Tip: Use /clear to start\n\
     fresh when switching topics\n\
     and free up context\n\
\n\
─────────────────────────────────\n\
❯ \n\
─────────────────────────────────\n\
  [Opus 5 · MAX]  🔧 worker: tako:571\n\
  ctx  43% ████░░░░░░\n\
  5h   38% ███░░░░░░░ (→1h21m)\n\
  7d   20% ██░░░░░░░░ (→5d09h)\n\
  ⏵⏵ auto mode on (shift+tab to cycle) · ← for agents";
        assert!(screen_looks_busy(screen));
        // 入力欄は見えているが busy が優先される
        assert!(screen_looks_idle(screen));
    }

    /// codex 0.144.1 の実採取画面（Issue #120）
    const CODEX_IDLE_SCREEN: &str =
        "• DONE_PROBE\n› Summarize recent commits\n  gpt-5.6-sol high · /work/dir";
    const CODEX_BUSY_SCREEN: &str = "• Working (3s • esc to interrupt) · 1 background terminal running\n› Summarize recent commits\n  gpt-5.6-sol high · /work/dir";

    /// agy 1.1.0 の実採取画面（Issue #120）。フッターのモデル名表記
    /// 「Claude Opus 4.6 (Thinking)」は**常時表示**のため、busy 判定が
    /// これに誤爆しないことが完了検知の生命線（実機検証 2026-07-10 で発見した回帰）
    const AGY_IDLE_SCREEN: &str =
        "● Bash(echo done)\n  完了しました\n────\n>\n────\n? for shortcuts   Claude Opus 4.6 (Thinking)";
    const AGY_BUSY_SCREEN: &str =
        "▸ Thought Process\n⣻  Generating...\n────\n>\n────\nesc to cancel   Claude Opus 4.6 (Thinking)";

    #[test]
    fn codexとagyの画面判定() {
        assert!(screen_looks_idle(CODEX_IDLE_SCREEN), "codex の › を拾う");
        assert!(!screen_looks_busy(CODEX_IDLE_SCREEN));
        assert!(screen_looks_busy(CODEX_BUSY_SCREEN), "Working ( を拾う");

        assert!(screen_looks_idle(AGY_IDLE_SCREEN), "agy の > 単独行を拾う");
        assert!(
            !screen_looks_busy(AGY_IDLE_SCREEN),
            "フッターのモデル名 (Thinking) に誤爆しない"
        );
        assert!(
            screen_looks_busy(AGY_BUSY_SCREEN),
            "Generating / esc to cancel を拾う"
        );
        // busy 中も > は見えるが busy 判定が優先される（wait_for_worker の構造）
        assert!(screen_looks_idle(AGY_BUSY_SCREEN));
        // claude スピナーの実表示（Thinking…）は引き続き busy と判定する
        assert!(screen_looks_busy("✻ Thinking…\n出力中"));
    }

    #[test]
    fn ascii山括弧はリダイレクト行を入力欄と誤認しない() {
        assert!(!screen_looks_idle("$ echo foo >file\ndone"));
        assert!(!screen_looks_idle(">>append"));
        assert!(screen_looks_idle("some output\n> "));
    }

    // --- #157: 異常検知（detect_worker_error / WatchOutcome::Error） ---

    /// claude の API エラー停止画面（2026-07-12〜13 夜間バッチの実採取メッセージ）
    const API_ERROR_SCREEN: &str = "⏺ 実装を続けます\n\n  ⎿  API Error: Connection closed mid-response. The response above may be incomplete.\n\n──────\n❯ \n──────\n  ctx 42%";
    /// claude の API エラー自動リトライ中（まだ停止と確定しない）
    const API_RETRYING_SCREEN: &str =
        "  ⎿  API Error (Connection error.) · Retrying in 4 seconds… (attempt 3/10)\n\n❯ \n──────";
    /// codex の usage limit 停止画面（実採取。limit メッセージ + モデル切替ダイアログ同時表示）
    const CODEX_LIMIT_SCREEN: &str = "■ You've hit your usage limit. Upgrade to Pro\n(https://chatgpt.com/explore/pro), visit\nhttps://chatgpt.com/codex/settings/usage to purchase more credits or\ntry again at 4:24 AM.\n\n\n  Approaching rate limits\n  Switch to gpt-5.4-mini for lower credit usage?\n\n› 1. Switch to gpt-5.4-mini\n  2. Keep current model\n  3. Keep current model (never show again)\n\n  Press enter to confirm or esc to go back";
    /// claude の usage limit 停止画面（旧形式の文言）
    const CLAUDE_LIMIT_SCREEN: &str =
        "Claude usage limit reached. Your limit will reset at 4pm (Asia/Tokyo).\n\n❯ \n──────";

    #[test]
    fn detect_worker_errorはapiエラー停止を検知する() {
        let (kind, detail) = detect_worker_error(API_ERROR_SCREEN).expect("検知される");
        assert_eq!(kind, WorkerErrorKind::ApiError);
        assert!(detail.contains("API Error: Connection closed mid-response"));
        assert_eq!(kind.as_str(), "api_error");
        assert_eq!(kind.recommended_action(), "resume");
    }

    #[test]
    fn detect_worker_errorは自動リトライ中を停止と確定しない() {
        assert_eq!(detect_worker_error(API_RETRYING_SCREEN), None);
    }

    #[test]
    fn detect_worker_errorはusage_limitをダイアログより優先する() {
        // codex は limit 到達時に limit メッセージと切替ダイアログが同時に出る。
        // 本質は limit 到達なので usage_limit として報告する
        let (kind, detail) = detect_worker_error(CODEX_LIMIT_SCREEN).expect("検知される");
        assert_eq!(kind, WorkerErrorKind::UsageLimit);
        assert!(detail.contains("hit your usage limit"));
        assert_eq!(kind.recommended_action(), "wait_reset");

        let (kind, _) = detect_worker_error(CLAUDE_LIMIT_SCREEN).expect("検知される");
        assert_eq!(kind, WorkerErrorKind::UsageLimit);
    }

    #[test]
    fn detect_worker_errorはダイアログ単独をlimit_dialogとして検知する() {
        let dialog_only = "  Approaching rate limits\n  Switch to gpt-5.4-mini for lower credit usage?\n\n› 1. Switch to gpt-5.4-mini\n  2. Keep current model\n\n  Press enter to confirm or esc to go back";
        let (kind, _) = detect_worker_error(dialog_only).expect("検知される");
        assert_eq!(kind, WorkerErrorKind::LimitDialog);
        assert_eq!(kind.recommended_action(), "respond_dialog");
    }

    // --- #757: ログイン失効（login_expired） ---

    /// #757 の実観測 3 文言を、実採取どおりのペイン画面の形（ツール結果の罫線 +
    /// 入力欄）へ載せたもの。**個人情報はプレースホルダ**（#927）
    const LOGIN_EXPIRED_SCREENS: [(&str, &str); 3] = [
        (
            "refresh token",
            "⏺ テストを実行します\n\n  ⎿  OAuth refresh token is no longer valid; run /login to re-authenticate\n\n──────\n❯ \n──────",
        ),
        (
            "Login expired の見出し",
            "⏺ 実装を続けます\n\n  ⎿  Login expired · Please run /login\n\n──────\n❯ \n──────",
        ),
        (
            "後半だけ",
            "⏺ 差分を確認します\n\n  ⎿  Please run /login\n\n──────\n❯ \n──────",
        ),
    ];

    #[test]
    fn detect_worker_errorはログイン失効を別種として検知する() {
        for (label, screen) in LOGIN_EXPIRED_SCREENS {
            let (kind, detail) =
                detect_worker_error(screen).unwrap_or_else(|| panic!("{label}: 検知されない"));
            assert_eq!(kind, WorkerErrorKind::LoginExpired, "{label}");
            assert_eq!(kind.as_str(), "login_expired", "{label}");
            // **resume ではない**（#757 の実害はここが resume だったこと）
            assert_eq!(kind.recommended_action(), "relogin", "{label}");
            assert!(!detail.is_empty(), "{label}: 画面上の行が空");
        }
    }

    /// #757 の受け入れ条件 3: 真のネットワーク断は従来どおり `api_error` / `resume`
    #[test]
    fn detect_worker_errorは接続断をログイン失効へ倒さない() {
        let enotfound = "⏺ 実装を続けます\n\n  ⎿  API Error: Unable to connect to API (ENOTFOUND api.anthropic.com)\n\n──────\n❯ \n──────";
        let econnreset = "⏺ 実装を続けます\n\n  ⎿  API Error: Unable to connect to API (ECONNRESET)\n\n──────\n❯ \n──────";
        for screen in [enotfound, econnreset, API_ERROR_SCREEN] {
            let (kind, _) = detect_worker_error(screen).expect("検知される");
            assert_eq!(kind, WorkerErrorKind::ApiError, "{screen}");
            assert_eq!(kind.recommended_action(), "resume");
        }
    }

    /// #757 の受け入れ条件 2 の後半: 上限ダイアログを解除すると失効へ遷移する。
    /// **ダイアログが出ているあいだは `usage_limit`**（応答が要る UI が最優先）で、
    /// 解除後は上限メッセージが画面に残っていても失効を返す
    #[test]
    fn detect_worker_errorは上限ダイアログ解除後にログイン失効へ遷移する() {
        let with_dialog = "■ You've hit your session limit.\n\n  What do you want to do?\n\n› 1. Stop and wait for limit to reset\n  2. Upgrade plan\n\n  Press enter to confirm";
        let (kind, _) = detect_worker_error(with_dialog).expect("検知される");
        assert_eq!(
            kind,
            WorkerErrorKind::UsageLimit,
            "ダイアログが出ているあいだは応答が要る = usage_limit のまま"
        );

        // ダイアログに応答した直後の画面。上限のメッセージ行は残り、その下に失効が出る
        let after_dialog = "■ You've hit your session limit.\n\n⏺ 続けます\n\n  ⎿  OAuth refresh token is no longer valid; run /login to re-authenticate\n\n──────\n❯ \n──────";
        let (kind, detail) = detect_worker_error(after_dialog).expect("検知される");
        assert_eq!(
            kind,
            WorkerErrorKind::LoginExpired,
            "解除後は失効へ遷移する（残った上限メッセージで wait_reset を返し続けない）"
        );
        assert!(detail.contains("OAuth refresh token"));
    }

    /// 逆向き: 再ログイン後に上限へ当たった画面（失効行が**上に残っている**）では
    /// 上限を勝たせる。位置の比較をしないと、古い失効行が現在の上限停止を奪う
    #[test]
    fn detect_worker_errorは新しい上限をログイン失効より優先する() {
        let relogged_then_limit = "  ⎿  Please run /login\n\n⏺ 再ログインしました。続けます\n\n■ You've hit your session limit. Your limit will reset at 4pm.\n\n──────\n❯ \n──────";
        let (kind, detail) = detect_worker_error(relogged_then_limit).expect("検知される");
        assert_eq!(kind, WorkerErrorKind::UsageLimit);
        assert!(detail.contains("session limit"));
    }

    /// スクロールバックに残っているだけの失効行（現在の入力欄は正常）は検知しない。
    /// 画面には agent 自身の作業出力が流れるので、窓を広げると
    /// 「コードやドキュメントの引用」で誤検知する（#983 が `command not found` で踏んだ形）
    #[test]
    fn detect_worker_errorは窓の外の失効行を検知しない() {
        let mut lines = vec!["  ⎿  Please run /login".to_string()];
        // 15 行の窓の外へ押し出す（空行は tail_lines が除くので詰め物も実体のある行にする）
        for i in 0..20 {
            lines.push(format!("⏺ 手順 {i} を実行しました"));
        }
        lines.push("──────".into());
        lines.push("❯ ".into());
        lines.push("──────".into());
        assert_eq!(detect_worker_error(&lines.join("\n")), None);
    }

    /// 狭いペインで中黒の前後が割れた形（#1123 の折り返し）も 1 本へ戻して読む
    #[test]
    fn detect_worker_errorは折り返した失効の見出しも読む() {
        let wrapped = "⏺ 実装を続けます\n\n  ⎿  Login\n     expired ·\n     Please run\n     /login\n\n──────\n❯ \n──────";
        let (kind, _) = detect_worker_error(wrapped).expect("検知される");
        assert_eq!(kind, WorkerErrorKind::LoginExpired);
    }

    /// 英日どちらの UI 文言が周りにあっても判定は変わらない
    /// （失効の文言そのものは agent が英語で出すが、周囲は worker の作業言語になる）
    #[test]
    fn detect_worker_errorはログイン失効を周囲の言語に依らず読む() {
        for around in ["作業を続けます", "Continuing the task"] {
            let screen = format!(
                "⏺ {around}\n\n  ⎿  Login expired · Please run /login\n\n──────\n❯ \n──────"
            );
            let (kind, _) = detect_worker_error(&screen).expect("検知される");
            assert_eq!(kind, WorkerErrorKind::LoginExpired, "{around}");
        }
    }

    /// A/B の既定側（引数で旧挙動を指定できることの確認。env を触らないぶん）。
    /// legacy では失効を種別として拾わず、画面に残る `API Error` 行へ落ちる
    #[test]
    fn detect_worker_errorのlegacy腕はログイン失効をapi_errorへ落とす() {
        let both = "⏺ 実装を続けます\n\n  ⎿  API Error: Unable to connect to API (ENOTFOUND api.anthropic.com)\n  ⎿  OAuth refresh token is no longer valid; run /login to re-authenticate\n\n──────\n❯ \n──────";
        let (kind, _) = detect_worker_error_in(both, false).expect("検知される");
        assert_eq!(kind, WorkerErrorKind::LoginExpired, "既定は失効を分離する");

        let (kind, detail) = detect_worker_error_in(both, true).expect("検知される");
        assert_eq!(
            kind,
            WorkerErrorKind::ApiError,
            "legacy は #757 前の分類（api_error + resume）へ戻る"
        );
        assert_eq!(kind.recommended_action(), "resume");
        assert!(detail.contains("API Error"));
    }

    /// `error` オブジェクトの形（#757）。アカウントの併記は
    /// **`login_expired` のときだけ**入り、ほかの種別では 1 キーも増えない
    #[test]
    fn error_jsonはログイン失効のときだけアカウントを載せる() {
        let account = json!({
            "config_dir": "/tmp/tako-test/.claude-alt",
            "is_default": false,
            "account": "alt",
        });
        let v = error_json(
            WorkerErrorKind::LoginExpired,
            "Please run /login",
            Some(&account),
        );
        assert_eq!(v["kind"], "login_expired");
        assert_eq!(v["recommended_action"], "relogin");
        assert_eq!(v["account"], "alt");
        assert_eq!(v["config_dir"], "/tmp/tako-test/.claude-alt");
        assert_eq!(v["is_default"], false);
        assert_eq!(
            account_suffix(&account),
            "account=alt config_dir=/tmp/tako-test/.claude-alt"
        );

        let plain = error_json(WorkerErrorKind::ApiError, "API Error: x", None);
        assert_eq!(
            plain.as_object().map(serde_json::Map::len),
            Some(3),
            "アカウント無しのときにキーが増えている: {plain}"
        );
        // 逆引きできなかったときは `-` で埋める（**推測の名前を出さない**）
        assert_eq!(
            account_suffix(&json!({ "config_dir": "/tmp/x", "account": null })),
            "account=- config_dir=/tmp/x"
        );
    }

    // --- #1106: 時間では解けない利用阻害（entitlement_blocked） ---

    /// claude 2.1.258 の `dCt` / `pCt` / `Par` から採った実文言（6 分類 / 8 文言）を、
    /// 実採取どおりのペイン画面の形（前置きの罫線 + 入力欄）に載せたもの
    const ENTITLEMENT_SCREENS: [(&str, &str); 8] = [
        (
            "seat_type_credits",
            "  ⎿  Your seat type doesn't include usage credits",
        ),
        (
            "seat_type_usage",
            "  ⎿  Your seat type doesn't include usage",
        ),
        (
            "seat_type_extra",
            "  ⎿  Your seat type doesn't include extra usage",
        ),
        (
            "admin_disabled",
            "  ⎿  Your usage allocation has been disabled by your admin",
        ),
        ("group_zero", "  ⎿  Your group's usage limit is set to $0"),
        (
            "fable_credits",
            "  ⎿  Fable 5 requires usage credits. Run /usage-credits to continue.",
        ),
        ("extra_usage", "  ⎿  You're out of extra usage"),
        (
            "service_disabled",
            "  ⎿  This service is disabled for your org",
        ),
    ];

    #[test]
    fn detect_worker_errorは時間で解けない阻害を別種として検知する() {
        for (name, headline) in ENTITLEMENT_SCREENS {
            let screen = format!("⏺ 実装を進めます\n\n{headline}\n\n──────\n❯ \n──────\n  ctx 42%");
            let (kind, detail) = detect_worker_error(&screen)
                .unwrap_or_else(|| panic!("{name}: 検知されない（idle = 作業完了に見える）"));
            assert_eq!(
                kind,
                WorkerErrorKind::EntitlementBlocked,
                "{name}: 種別が違う（detail={detail}）"
            );
            // 助言は「解除まで待つ」ではなく「人の対処が要る」
            assert_eq!(kind.recommended_action(), "needs_human", "{name}");
            assert_eq!(kind.as_str(), "entitlement_blocked", "{name}");
            // detail は実文言（master がそのままユーザーへ見せられること）
            assert_eq!(detail, headline.trim(), "{name}");
        }
    }

    #[test]
    fn detect_worker_errorは時間で解ける上限を阻害へ倒さない() {
        // #1093 / #1096 の回帰。ここが entitlement_blocked へ倒れると
        // 自動復帰（#813）が丸ごと死ぬ
        for screen in [
            CODEX_LIMIT_SCREEN,
            CLAUDE_LIMIT_SCREEN,
            "You've hit your session limit · resets 7:50pm (Asia/Tokyo)\n\n❯ \n──────",
            "You're out of usage credits · resets 7:50pm (Asia/Tokyo)\n\n❯ \n──────",
            // `out of usage credits` を含むので #1096 の規則で受ける（#1106 の対象外）
            "Your organization is out of usage credits. Contact your admin to add more.\n❯ ",
        ] {
            let (kind, _) = detect_worker_error(screen).expect("検知される");
            assert_eq!(kind, WorkerErrorKind::UsageLimit, "{screen}");
        }
    }

    /// codex 0.153.0 / agy 1.1.25 のバイナリから採った実文言（#1107）
    const ENTITLEMENT_SCREENS_CODEX_AGY: [(&str, &str); 5] = [
        ("codex_out_of_credits", "You're out of credits."),
        (
            "codex_workspace_refill",
            "Your workspace is out of credits. Ask your workspace owner to refill in order to continue.",
        ),
        (
            "codex_spend_cap",
            "You hit your spend cap set in your workspace. Increase your spend cap to continue.",
        ),
        ("agy_out_of_credits", "AI: Out of credits"),
        (
            "agy_no_license",
            "No license available for this project and location. Contact your administrator to setup Gemini Enterprise for this project.",
        ),
    ];

    #[test]
    fn detect_worker_errorはcodexとagyの阻害も別種として検知する() {
        for (name, headline) in ENTITLEMENT_SCREENS_CODEX_AGY {
            // codex / agy の入力欄プロンプト（`›` / `>`）を含む実画面の形
            let screen =
                format!("• 実装を進めます\n\n{headline}\n\n› \n  gpt-5.2-codex · /work/dir");
            let (kind, detail) = detect_worker_error(&screen)
                .unwrap_or_else(|| panic!("{name}: 検知されない（idle = 作業完了に見える）"));
            assert_eq!(
                kind,
                WorkerErrorKind::EntitlementBlocked,
                "{name}: 種別が違う（detail={detail}）"
            );
            assert_eq!(kind.recommended_action(), "needs_human", "{name}");
        }
    }

    #[test]
    fn detect_worker_errorはcodexのworkspace_credit_limitを阻害へ倒す() {
        // 見出しは `reached your <名前>limit` のテンプレートにも当たるが、
        // 対処の選択肢に「待つ」出口が無い（`Notify owner?` だけ）ので
        // `usage_limit`（解除まで待つ）ではなく阻害として返す（#1107）
        let screen = "  Approaching rate limits\n  You've reached your workspace credit limit\n  Your workspace is out of credits. Ask your workspace owner to add more. Notify owner?\n\n› ";
        let (kind, _) = detect_worker_error(screen).expect("検知される");
        assert_eq!(kind, WorkerErrorKind::EntitlementBlocked);
        // codex の通常の上限画面（#985 の実採取）は従来どおり usage_limit のまま
        let (kind, _) = detect_worker_error(CODEX_LIMIT_SCREEN).expect("検知される");
        assert_eq!(kind, WorkerErrorKind::UsageLimit);
    }

    #[test]
    fn worker_error_kindのslugは往復し全種別が推奨アクションを持つ() {
        for kind in WorkerErrorKind::ALL {
            assert_eq!(
                WorkerErrorKind::from_slug(kind.as_str()),
                Some(kind),
                "{} の往復が壊れている",
                kind.as_str()
            );
            assert!(!kind.recommended_action().is_empty(), "{:?}", kind);
        }
        // slug は種別ごとに一意（`from_slug` の分岐が重なっていない）
        let mut slugs: Vec<&str> = WorkerErrorKind::ALL.iter().map(|k| k.as_str()).collect();
        slugs.sort_unstable();
        let count = slugs.len();
        slugs.dedup();
        assert_eq!(slugs.len(), count, "slug が重複している");
        assert_eq!(WorkerErrorKind::from_slug("unknown_kind"), None);
    }

    /// master の system prompt が**全種別**の対処を書いていること（#1106）。
    /// 種別を増やしたのに prompt を直さないと、master は未知の kind を受けて
    /// 対処を推測する（= #748 で「usage_limit なら待つ」と食い違い続けた形）
    #[test]
    fn master_promptは全ての異常種別の対処を書いている() {
        // #1154: 種別ごとの対処表は手順書（topic `monitoring`）側にある。prompt だけを
        // 見ると記述の存在を見落とすので、master が到達できる本文の全体を見る
        let prompt = crate::orchestrator::guide::master_corpus();
        for kind in WorkerErrorKind::ALL {
            assert!(
                prompt.contains(kind.as_str()),
                "master prompt に種別 `{}` の記載が無い",
                kind.as_str()
            );
            assert!(
                prompt.contains(kind.recommended_action()),
                "master prompt に `{}` の推奨アクション `{}` の記載が無い",
                kind.as_str(),
                kind.recommended_action()
            );
        }
    }

    #[test]
    fn detect_worker_errorは正常画面と自動モデル切替に誤検知しない() {
        // 正常な完了画面
        assert_eq!(detect_worker_error(IDLE_SCREEN), None);
        assert_eq!(detect_worker_error(CODEX_IDLE_SCREEN), None);
        assert_eq!(detect_worker_error(AGY_IDLE_SCREEN), None);
        // 自動モデル切替の告知（worker は止まらない）
        assert_eq!(
            detect_worker_error(
                "⎿ Claude Opus 4.6 limit reached, now using Claude Sonnet 4.5\n\n❯ \n──────"
            ),
            None
        );
        // 「Press enter to confirm」単独（通常の確認ダイアログ）
        assert_eq!(
            detect_worker_error("Do you trust this folder?\n❯ 1. Yes\n  Press enter to confirm"),
            None
        );
    }

    /// #1123: 幅 25 桁で上限に当たった画面（2026-09-04 の実採取）。
    /// claude が自分で折り返すので、どの物理行も #1093 の規則に当たらない
    const WRAPPED_LIMIT_SCREEN: &str = "⏺ 実装を進めます\n\n  \u{23bf}  You've hit your\n     session limit ·\n     resets 5:50am\n     (Asia/Tokyo)\n     /usage-credits to\n     request more usage\n     from your admin.\n\n─────────────────────────\n❯ \n─────────────────────────";

    #[test]
    fn issue1123_折り返した上限見出しをusage_limitとして検知する() {
        // 前提: 物理行はどれも当たらない（#1123 の実害そのもの）
        for l in WRAPPED_LIMIT_SCREEN.lines() {
            assert!(
                !tako_core::limit_resume::is_limit_exhausted_line(l),
                "物理行が単体で当たるなら前提が違う: {l}"
            );
        }
        let (kind, message) =
            detect_worker_error(WRAPPED_LIMIT_SCREEN).expect("折り返した見出しが検知されない");
        assert_eq!(kind, WorkerErrorKind::UsageLimit);
        assert!(
            message.contains("hit your session limit") && message.contains("resets 5:50am"),
            "根拠が結合後の 1 本になっていない（`limit_stop` の解除時刻パースが空振りする）: {message}"
        );
    }

    #[test]
    fn issue1123_折り返した阻害はentitlement_blockedのまま() {
        // 排他は結合後も保たれる（混ざると自動復帰が「解除まで待つ」で空撃ちする）
        let screen = WRAPPED_LIMIT_SCREEN.replace(
            "  \u{23bf}  You've hit your\n     session limit ·\n     resets 5:50am\n     (Asia/Tokyo)\n     /usage-credits to\n     request more usage\n     from your admin.",
            "  \u{23bf}  Your seat type\n     doesn't include\n     usage credits",
        );
        let (kind, _) = detect_worker_error(&screen).expect("検知される");
        assert_eq!(kind, WorkerErrorKind::EntitlementBlocked);
    }

    #[test]
    fn issue1123_折り返しても正常画面や自動切替に誤検知しない() {
        // 結合は候補を増やすだけなので、止まっていない画面を上限にしてはいけない
        for screen in [
            "⏺ 実装が完了しました。\n  テストは全て緑です。\n\n─────────────────────────\n❯ \n─────────────────────────",
            "  \u{23bf}  Opus limit\n     reached, now using\n     Sonnet\n\n─────────────────────────\n❯ \n─────────────────────────",
            "  \u{23bf}  You've used 90%\n     of your session\n     limit\n\n─────────────────────────\n❯ \n─────────────────────────",
            "  \u{23bf}  You're close to\n     your weekly limit\n\n─────────────────────────\n❯ \n─────────────────────────",
        ] {
            assert_eq!(
                detect_worker_error(screen),
                None,
                "止まっていない画面を検知した: {screen}"
            );
        }
    }

    #[test]
    fn detect_worker_errorは復帰後にスクロールバックへ流れた古いapiエラーを無視する() {
        // エラー行の後に 15 行以上の新しい出力 → 末尾 15 行から外れて検知しない
        let recovered = format!(
            "  ⎿  API Error: Connection closed mid-response. The response above may be incomplete.\n{}❯ \n──────",
            "後続の作業出力行\n".repeat(15)
        );
        assert_eq!(detect_worker_error(&recovered), None);
    }

    #[test]
    fn watchはエラー停止でworker_errorを返す() {
        // dispatch が status="error" + error オブジェクトを返す（新 tako-app 経路）。
        // agents ソース相当なので 3 回で確定
        let error_resp = || -> Result<Value, String> {
            Ok(json!({
                "status": "error",
                "recent_output": API_ERROR_SCREEN,
                "status_source": "agents-auto",
                "ctx_percent": 42,
                "error": {
                    "kind": "api_error",
                    "detail": "API Error: Connection closed mid-response. The response above may be incomplete.",
                    "recommended_action": "resume",
                },
            }))
        };
        let mut script = ExecScript::new(vec![error_resp(), error_resp(), error_resp()]);
        let outcome = run_wait(&mut script, &watch_opts(7, None));
        match outcome {
            WatchOutcome::Error { kind, detail, .. } => {
                assert_eq!(kind, WorkerErrorKind::ApiError);
                assert!(detail.contains("Connection closed mid-response"));
            }
            other => panic!("Error になるはず: {other:?}"),
        }
        assert_eq!(script.seen.len(), 3);
    }

    #[test]
    fn watchは旧appのidle応答でも画面からエラーを自力検知する() {
        // 旧 tako-app は error 判定を知らず status="idle" を返す。
        // watch 側の detect_worker_error フォールバックで WORKER_ERROR になる
        let mut script = ExecScript::new(vec![
            status("idle", API_ERROR_SCREEN, "agents"),
            status("idle", API_ERROR_SCREEN, "agents"),
            status("idle", API_ERROR_SCREEN, "agents"),
        ]);
        let outcome = run_wait(&mut script, &watch_opts(7, None));
        assert!(matches!(
            outcome,
            WatchOutcome::Error {
                kind: WorkerErrorKind::ApiError,
                ..
            }
        ));
    }

    #[test]
    fn watchは正常idleでエラーを誤発火しない() {
        // 受け入れ条件 3: 既存 WORKER_IDLE の挙動が壊れていない
        let mut script = ExecScript::new(vec![
            status("idle", IDLE_SCREEN, "agents"),
            status("idle", IDLE_SCREEN, "agents"),
            status("idle", IDLE_SCREEN, "agents"),
        ]);
        let outcome = run_wait(&mut script, &watch_opts(7, None));
        assert_eq!(
            outcome,
            WatchOutcome::Idle {
                ctx_percent: Some(42)
            }
        );
    }

    #[test]
    fn run_workerはエラー停止でworker_errorを返しauto_closeしない() {
        let mut script = ExecScript::new(vec![
            Ok(json!({ "pane_id": 9, "spawned_by": 1, "tmux_session": null })),
            status("error", API_ERROR_SCREEN, "agents"),
            status("error", API_ERROR_SCREEN, "agents"),
            status("error", API_ERROR_SCREEN, "agents"),
            Ok(json!({ "pane": 9, "text": "エラー直前までの出力" })),
            // auto_close: true でも Close は呼ばれない（応答を積まないことで検証）
        ]);
        let opts = RunOptions {
            project: "demo".into(),
            prompt: "やって".into(),
            label: None,
            model: None,
            effort: None,
            agent: None,
            pane: Some(1),
            tab: None,
            caller_role: None,
            timeout: Duration::from_secs(60),
            auto_close: true,
            output_lines: 200,
            initial_delay: Duration::ZERO,
            interval: Duration::ZERO,
            task_type: None,
            account: None,
        };
        let result = {
            let mut exec = |req: Request| {
                script.seen.push(req);
                script
                    .responses
                    .pop_front()
                    .expect("スクリプトの応答が尽きた")
            };
            run_worker(&mut exec, &opts, &mut |_, _| {}).expect("成功する")
        };
        assert_eq!(result["status"], "worker_error");
        assert_eq!(result["error"]["kind"], "api_error");
        assert_eq!(result["error"]["recommended_action"], "resume");
        assert_eq!(result["closed"], false);
        assert!(
            !script
                .seen
                .iter()
                .any(|r| matches!(r, Request::Close { .. })),
            "エラー停止時は auto_close しない"
        );
    }

    // --- #121: 非同期 run レジストリのテスト ---

    #[test]
    fn run_startは即座にrun_idを返す() {
        let spawn_resp = Ok(json!({ "pane_id": 42, "spawned_by": 1, "tmux_session": "tako-w42" }));
        let script = std::sync::Arc::new(std::sync::Mutex::new(ExecScript::new(vec![spawn_resp])));
        let script_for_factory = script.clone();

        let opts = RunOptions {
            project: "demo".into(),
            prompt: "やって".into(),
            label: None,
            model: None,
            effort: None,
            agent: None,
            pane: Some(1),
            tab: None,
            caller_role: None,
            timeout: Duration::from_millis(100),
            auto_close: true,
            output_lines: 50,
            initial_delay: Duration::ZERO,
            interval: Duration::ZERO,
            task_type: None,
            account: None,
        };

        let result = {
            let mut s = script.lock().unwrap();
            let mut exec = |req: Request| {
                s.seen.push(req);
                s.responses.pop_front().expect("応答が尽きた")
            };
            run_start(&mut exec, &opts, move || {
                // ポーリング用: すぐに idle を返す
                let idle_responses: Vec<Result<Value, String>> = (0..3)
                    .map(|_| status("idle", IDLE_SCREEN, "agents"))
                    .collect();
                let inner_script = std::sync::Arc::clone(&script_for_factory);
                let mut responses: VecDeque<Result<Value, String>> = idle_responses.into();
                Box::new(move |_req: Request| -> Result<Value, String> {
                    let _ = inner_script; // keep alive
                    responses.pop_front().unwrap_or(Ok(json!({})))
                })
            })
            .expect("run_start は成功する")
        };

        assert_eq!(result["pane_id"], 42);
        assert!(result["run_id"].as_str().unwrap().starts_with("run-"));
        assert_eq!(result["tmux_session"], "tako-w42");
    }

    #[test]
    fn run_statusはrunning中にphase_runningを返す() {
        let spawn_resp = Ok(json!({ "pane_id": 99, "spawned_by": 1, "tmux_session": null }));
        let opts = RunOptions {
            project: "demo".into(),
            prompt: "test".into(),
            label: None,
            model: None,
            effort: None,
            agent: None,
            pane: Some(1),
            tab: None,
            caller_role: None,
            timeout: Duration::from_secs(60),
            auto_close: true,
            output_lines: 50,
            initial_delay: Duration::from_secs(9999),
            interval: Duration::from_secs(9999),
            task_type: None,
            account: None,
        };

        let result = {
            let mut responses: VecDeque<Result<Value, String>> = vec![spawn_resp].into();
            let mut exec = |_: Request| responses.pop_front().unwrap_or(Ok(json!({})));
            run_start(&mut exec, &opts, || {
                Box::new(|_: Request| -> Result<Value, String> { Ok(json!({})) })
            })
            .unwrap()
        };
        let run_id = result["run_id"].as_str().unwrap();

        // initial_delay が 9999 秒なのでまだ running
        std::thread::sleep(Duration::from_millis(10));
        let status = run_status(run_id).unwrap();
        assert_eq!(status["phase"], "running");
        assert_eq!(status["pane_id"], 99);
    }

    #[test]
    fn run_listは全run一覧を返す() {
        let list = run_list();
        assert!(list["runs"].is_array());
    }

    // --- #1745: 非同期 run の開始要求（受け口へ Request として運ぶ） ---

    #[test]
    fn run_optionsは開始要求を往復しても欄を落とさない() {
        // 片道で欄が落ちると、stdio ブリッジ経由の run だけ設定が効かなくなる
        let opts = RunOptions {
            project: "p".into(),
            prompt: "q".into(),
            label: Some("l".into()),
            model: Some("m".into()),
            effort: Some("e".into()),
            agent: Some("codex".into()),
            pane: Some(3),
            tab: Some(4),
            caller_role: Some("master:x".into()),
            timeout: Duration::from_secs(90),
            auto_close: false,
            output_lines: 77,
            initial_delay: Duration::from_millis(1500),
            interval: Duration::from_millis(250),
            task_type: Some("docs".into()),
            account: Some("sub".into()),
        };
        let request = opts.start_request();
        let back = RunOptions::from_start_request(&request).expect("開始要求として戻る");
        assert_eq!(back.start_request(), request);
        // IPC に載る JSON の往復でも同じ
        let wire: Request =
            serde_json::from_str(&serde_json::to_string(&request).unwrap()).unwrap();
        assert_eq!(wire, request);
    }

    #[test]
    fn 開始要求の待ち時間を省くとrunの既定になる() {
        let request: Request = serde_json::from_value(json!({
            "method": "orchestrator_run_start",
            "params": {
                "project": "p",
                "prompt": "q",
                "timeout_seconds": 60,
                "auto_close": true,
                "output_lines": 10,
            },
        }))
        .unwrap();
        let opts = RunOptions::from_start_request(&request).expect("開始要求として戻る");
        assert_eq!(opts.initial_delay, RUN_INITIAL_DELAY);
        assert_eq!(opts.interval, RUN_INTERVAL);
        assert_eq!(opts.timeout, Duration::from_secs(60));
    }

    #[test]
    fn 開始要求でなければnoneを返す() {
        let request = Request::OrchestratorRunStatus {
            run_id: Some("run-1".into()),
        };
        assert!(
            RunOptions::from_start_request(&request).is_none(),
            "進捗照会を開始要求として読んだ"
        );
    }

    // --- #224: stalled 検出 ---

    fn stalled_resp() -> Result<Value, String> {
        Ok(json!({
            "status": "stalled",
            "recent_output": "❯ \n──────\nmodel: opus",
            "status_source": "agents-auto",
            "ctx_percent": 42,
            "stalled": {
                "detail": "busy だが実行中の子プロセスが無く、画面の busy パターンも無い",
                "recommended_action": "check_and_resume",
            },
        }))
    }

    #[test]
    fn stalledは3回連続で確定する() {
        let mut script = ExecScript::new(vec![stalled_resp(), stalled_resp(), stalled_resp()]);
        let outcome = run_wait(&mut script, &watch_opts(7, None));
        match outcome {
            WatchOutcome::Stalled { detail } => {
                assert!(detail.contains("子プロセス"), "detail に根拠が含まれる");
            }
            other => panic!("Stalled になるはず: {other:?}"),
        }
        assert_eq!(script.seen.len(), 3);
    }

    #[test]
    fn stalledはbusyで中断してリセットされる() {
        let mut script = ExecScript::new(vec![
            stalled_resp(),
            stalled_resp(),
            status("busy", BUSY_SCREEN, "agents"),
            stalled_resp(),
            stalled_resp(),
            stalled_resp(),
        ]);
        let outcome = run_wait(&mut script, &watch_opts(7, None));
        assert!(matches!(outcome, WatchOutcome::Stalled { .. }));
        assert_eq!(script.seen.len(), 6, "busy で中断後に 3 回で確定");
    }

    #[test]
    fn stalledはidleで中断してリセットされる() {
        let mut script = ExecScript::new(vec![
            stalled_resp(),
            stalled_resp(),
            status("idle", IDLE_SCREEN, "agents"),
            status("idle", IDLE_SCREEN, "agents"),
            status("idle", IDLE_SCREEN, "agents"),
        ]);
        let outcome = run_wait(&mut script, &watch_opts(7, None));
        assert!(
            matches!(outcome, WatchOutcome::Idle { .. }),
            "idle の streak が優先して確定する"
        );
    }

    // --- #224: 折りたたみ検出 ---

    #[test]
    fn 折りたたみ画面を検出する() {
        assert!(screen_is_collapsed(
            "⏺ some output\n\n95 new messages (click) ↓\n\n❯ \n──────"
        ));
        assert!(!screen_is_collapsed(IDLE_SCREEN));
        assert!(!screen_is_collapsed(BUSY_SCREEN));
    }

    // --- #224: run_worker で stalled を扱う ---

    #[test]
    fn run_workerはstalledでworker_stalledを返しauto_closeしない() {
        let mut script = ExecScript::new(vec![
            Ok(json!({ "pane_id": 9, "spawned_by": 1, "tmux_session": null })),
            stalled_resp(),
            stalled_resp(),
            stalled_resp(),
            Ok(json!({ "pane": 9, "text": "停滞中の出力" })),
        ]);
        let opts = RunOptions {
            project: "demo".into(),
            prompt: "やって".into(),
            label: None,
            model: None,
            effort: None,
            agent: None,
            pane: Some(1),
            tab: None,
            caller_role: None,
            timeout: Duration::from_secs(60),
            auto_close: true,
            output_lines: 200,
            initial_delay: Duration::ZERO,
            interval: Duration::ZERO,
            task_type: None,
            account: None,
        };
        let result = {
            let mut exec = |req: Request| {
                script.seen.push(req);
                script
                    .responses
                    .pop_front()
                    .expect("スクリプトの応答が尽きた")
            };
            run_worker(&mut exec, &opts, &mut |_, _| {}).expect("成功する")
        };
        assert_eq!(result["status"], "worker_stalled");
        assert_eq!(result["stalled"]["recommended_action"], "check_and_resume");
        assert_eq!(result["closed"], false);
        assert!(
            !script
                .seen
                .iter()
                .any(|r| matches!(r, Request::Close { .. })),
            "stalled 時は auto_close しない"
        );
    }

    // --- #243: 質問検知・モデル切替検知・context_high ---

    /// claude が質問している画面（実採取。AskUserQuestion 相当の選択肢表示）
    const QUESTION_CHOICE_SCREEN: &str = "\
このリポジトリにはテストが見つかりませんでした。\n\
テストを追加しますか？\n\n\
❯ 1. はい、ユニットテストを追加する\n\
  2. いいえ、スキップする\n\
  3. 後で自分で追加する\n\n\
❯ \n──────\n  ctx 42%";

    /// claude が自由形式の質問をしている画面（実採取。全角？で終わる行）
    const QUESTION_FREE_SCREEN: &str = "\
実装を進めるにあたり確認があります。\n\n\
データベースのマイグレーションは先に実行しておくべきですか\u{ff1f}\n\n\
❯ \n──────\n  ctx 28%";

    /// claude の ? で始まる確認質問（実採取。信頼確認ダイアログ相当）
    const QUESTION_CONFIRM_SCREEN: &str = "\
? Do you trust the files in this folder?\n\
❯ 1. Yes\n\
  2. No\n\n\
  Press enter to confirm";

    /// claude の Should I 質問パターン
    const QUESTION_SHOULD_SCREEN: &str = "\
変更をコミットしました。\n\n\
Should I also update the documentation?\n\n\
❯ \n──────";

    /// 自動モデル切替の告知画面（実採取。worker は停止しない）
    const MODEL_SWITCHED_SCREEN: &str = "\
⎿ Claude Opus 4.6 limit reached, now using Claude Sonnet 4.5\n\n\
⏺ 続けて実装します\n\n\
❯ \n──────\n  ctx 65%";

    /// 正常完了画面（質問なし。既存 IDLE_SCREEN と同等）
    const NORMAL_DONE_SCREEN: &str = "\
実装が完了しました。変更をコミットし、テストも全緑です。\n\n\
❯ \n──────\nmodel: opus · ctx 42%";

    #[test]
    fn detect_worker_questionは選択肢パターンを検知する() {
        assert!(detect_worker_question(QUESTION_CHOICE_SCREEN));
    }

    #[test]
    fn detect_worker_questionは自由形式の質問を検知する() {
        assert!(detect_worker_question(QUESTION_FREE_SCREEN));
    }

    #[test]
    fn detect_worker_questionは確認質問を検知する() {
        assert!(detect_worker_question(QUESTION_CONFIRM_SCREEN));
    }

    #[test]
    fn detect_worker_questionはshould_iパターンを検知する() {
        assert!(detect_worker_question(QUESTION_SHOULD_SCREEN));
    }

    #[test]
    fn detect_worker_questionは正常完了画面で誤発火しない() {
        assert!(!detect_worker_question(NORMAL_DONE_SCREEN));
        assert!(!detect_worker_question(IDLE_SCREEN));
        assert!(!detect_worker_question(CODEX_IDLE_SCREEN));
    }

    #[test]
    fn detect_worker_questionはagyフッターの問号に誤発火しない() {
        assert!(!detect_worker_question(AGY_IDLE_SCREEN));
        assert!(!detect_worker_question(AGY_BUSY_SCREEN));
    }

    #[test]
    fn detect_worker_questionはbusy画面で誤発火しない() {
        assert!(!detect_worker_question(BUSY_SCREEN));
    }

    #[test]
    fn detect_model_switchedはモデル切替を検出する() {
        let (from, to) = detect_model_switched(MODEL_SWITCHED_SCREEN).expect("検知される");
        assert_eq!(from, "Claude Opus 4.6");
        assert_eq!(to, "Claude Sonnet 4.5");
    }

    #[test]
    fn detect_model_switchedは5h_limit形式も検出する() {
        let screen = "5-hour limit reached, now using Claude Sonnet 4.5\n\n❯ \n──────";
        let (from, to) = detect_model_switched(screen).expect("検知される");
        assert_eq!(from, "5-hour");
        assert_eq!(to, "Claude Sonnet 4.5");
    }

    #[test]
    fn detect_model_switchedは正常画面で誤発火しない() {
        assert_eq!(detect_model_switched(IDLE_SCREEN), None);
        assert_eq!(detect_model_switched(CODEX_IDLE_SCREEN), None);
        assert_eq!(detect_model_switched(AGY_IDLE_SCREEN), None);
        assert_eq!(detect_model_switched(NORMAL_DONE_SCREEN), None);
    }

    #[test]
    fn collect_worker_eventsは質問イベントを返す() {
        let events = collect_worker_events("idle", Some(QUESTION_CHOICE_SCREEN), Some(42u32));
        assert!(events.iter().any(|e| e.kind == WorkerEventKind::Question));
        assert!(!events
            .iter()
            .any(|e| matches!(e.kind, WorkerEventKind::ContextHigh { .. })));
    }

    #[test]
    fn collect_worker_eventsはbusy時に質問を検出しない() {
        let events = collect_worker_events("busy", Some(QUESTION_CHOICE_SCREEN), Some(42u32));
        assert!(!events.iter().any(|e| e.kind == WorkerEventKind::Question));
    }

    #[test]
    fn collect_worker_eventsはモデル切替を返す() {
        let events = collect_worker_events("idle", Some(MODEL_SWITCHED_SCREEN), Some(65u32));
        assert!(events
            .iter()
            .any(|e| matches!(&e.kind, WorkerEventKind::ModelSwitched { .. })));
        assert!(events
            .iter()
            .any(|e| matches!(e.kind, WorkerEventKind::ContextHigh { percent: 65 })));
    }

    #[test]
    fn collect_worker_eventsはcontext_highを返す() {
        let events = collect_worker_events("idle", Some(IDLE_SCREEN), Some(75u32));
        assert_eq!(events.len(), 1);
        assert!(matches!(
            events[0].kind,
            WorkerEventKind::ContextHigh { percent: 75 }
        ));
    }

    #[test]
    fn collect_worker_eventsは閾値未満でcontext_highを返さない() {
        let events = collect_worker_events("idle", Some(IDLE_SCREEN), Some(59u32));
        assert!(events.is_empty());
    }

    #[test]
    fn collect_worker_eventsは正常完了でイベントなし() {
        let events = collect_worker_events("idle", Some(NORMAL_DONE_SCREEN), Some(42u32));
        assert!(events.is_empty());
    }

    #[test]
    fn collect_worker_eventsは複数イベントを同時に返す() {
        let events = collect_worker_events("idle", Some(MODEL_SWITCHED_SCREEN), Some(65u32));
        assert_eq!(events.len(), 2);
    }

    #[test]
    fn collect_worker_eventsはoutput_noneで空() {
        let events: Vec<WorkerEvent> = collect_worker_events("idle", None, None);
        assert!(events.is_empty());
    }

    #[test]
    fn worker_eventのto_jsonは期待する形式を出力する() {
        let q = WorkerEvent {
            kind: WorkerEventKind::Question,
        };
        assert_eq!(q.to_json()["kind"], "question");

        let ms = WorkerEvent {
            kind: WorkerEventKind::ModelSwitched {
                from: "Opus".into(),
                to: "Sonnet".into(),
            },
        };
        let j = ms.to_json();
        assert_eq!(j["kind"], "model_switched");
        assert_eq!(j["from"], "Opus");
        assert_eq!(j["to"], "Sonnet");

        let ch = WorkerEvent {
            kind: WorkerEventKind::ContextHigh { percent: 70 },
        };
        let j = ch.to_json();
        assert_eq!(j["kind"], "context_high");
        assert_eq!(j["percent"], 70);
    }

    // --- #267: watch 誤検知修正のテスト ---

    /// ツール実行中の画面（Docker latexmk）。"Running" が末尾 5 行より上に流れた状態。
    /// 実採取: 長い出力で busy パターンが tail 5 から外れるケース
    const TOOL_RUNNING_SCROLLED_SCREEN: &str = "\
Running 1 shell command...\n\
\n\
  $ docker run --rm -v \"$(pwd):/work\" texlive:latest latexmk -pdf main.tex\n\
\n\
  This is XeTeX, Version 3.141592653\n\
  Output written on main.pdf (10 pages)\n\
  Latexmk: All targets (main.pdf) are up to date\n\
  Transcript written on main.log\n\
  Build complete.\n\
  Done.";

    /// permission ダイアログ待ちの画面（実採取相当）
    const PERMISSION_DIALOG_SCREEN: &str = "\
? Claude requested permissions to write to .../main.aux\n\
  (suspicious Windows path pattern)\n\
❯ 1. Allow once\n\
  2. Always allow\n\
  3. Deny\n\n\
  Press enter to confirm";

    #[test]
    fn 症状2_ツール実行中に偽idleを出さない() {
        // dispatch が "busy"（has_children=true）を返す場面を再現。
        // screen_looks_busy が tail 5 で Running を拾えなくても dispatch が busy なら OK
        let mut script = ExecScript::new(vec![
            status("busy", TOOL_RUNNING_SCROLLED_SCREEN, "agents-auto"),
            status("busy", TOOL_RUNNING_SCROLLED_SCREEN, "agents-auto"),
            status("busy", TOOL_RUNNING_SCROLLED_SCREEN, "agents-auto"),
            status("idle", IDLE_SCREEN, "agents-auto"),
            status("idle", IDLE_SCREEN, "agents-auto"),
            status("idle", IDLE_SCREEN, "agents-auto"),
        ]);
        let outcome = run_wait(&mut script, &watch_opts(7, None));
        assert!(
            matches!(outcome, WatchOutcome::Idle { .. }),
            "busy 中は idle_streak が上がらず、idle 3 連続で初めて完了する"
        );
        assert_eq!(script.seen.len(), 6);
    }

    #[test]
    fn 症状2_screen_looks_busyはtail5より上のrunningを拾えない() {
        // busy パターンが tail 5 から外れた画面で screen_looks_busy が false になることを確認
        // （このため dispatch 側の正規化が必要）
        assert!(
            !screen_looks_busy(TOOL_RUNNING_SCROLLED_SCREEN),
            "tail 5 に Running が入っていないため false"
        );
    }

    #[test]
    fn 症状3_waitingステータスはidle_streakを加算しない() {
        // dispatch が "waiting" を返す場面。idle_streak が上がらないことを確認
        let mut script = ExecScript::new(vec![
            status("waiting", PERMISSION_DIALOG_SCREEN, "agents-auto"),
            status("waiting", PERMISSION_DIALOG_SCREEN, "agents-auto"),
            status("waiting", PERMISSION_DIALOG_SCREEN, "agents-auto"),
            status("waiting", PERMISSION_DIALOG_SCREEN, "agents-auto"),
            status("idle", IDLE_SCREEN, "agents-auto"),
            status("idle", IDLE_SCREEN, "agents-auto"),
            status("idle", IDLE_SCREEN, "agents-auto"),
        ]);
        let outcome = run_wait(&mut script, &watch_opts(7, None));
        assert!(
            matches!(outcome, WatchOutcome::Idle { .. }),
            "waiting 中は idle_streak が加算されず、waiting 解消後の idle 3 連続で完了"
        );
        assert_eq!(script.seen.len(), 7);
    }

    #[test]
    fn 症状3_questionイベント付きidleはquestionを返す() {
        // dispatch が idle + events に question を含む応答を返す場面
        let question_resp = || -> Result<Value, String> {
            Ok(json!({
                "status": "idle",
                "recent_output": QUESTION_CONFIRM_SCREEN,
                "status_source": "agents-auto",
                "ctx_percent": 42,
                "events": [{"kind": "question"}],
            }))
        };
        let mut script = ExecScript::new(vec![question_resp(), question_resp(), question_resp()]);
        let outcome = run_wait(&mut script, &watch_opts(7, None));
        assert!(
            matches!(
                outcome,
                WatchOutcome::Question {
                    ctx_percent: Some(42)
                }
            ),
            "events に question があれば Question を返す: {outcome:?}"
        );
    }

    #[test]
    fn 症状4_has_promptなしでもagents_idleで完了を検出する() {
        // agents が "idle" を返すが画面にプロンプトが見えない場面。
        // 旧実装では !has_prompt で busy に上書きされ完了を拾えなかった
        // → dispatch 側の修正で idle のまま通る（テストは dispatch 経由でなく
        //   watch ループの idle 解釈を検証。dispatch 側は dispatch テストで担保）
        let no_prompt_screen = "実装が完了しました\n\n95 new messages (click)";
        let mut script = ExecScript::new(vec![
            status("idle", no_prompt_screen, "agents-auto"),
            status("idle", no_prompt_screen, "agents-auto"),
            status("idle", no_prompt_screen, "agents-auto"),
        ]);
        let outcome = run_wait(&mut script, &watch_opts(7, None));
        assert!(
            matches!(outcome, WatchOutcome::Idle { .. }),
            "dispatch が idle を返せば watch は素直に idle_streak を加算する"
        );
    }

    #[test]
    fn 症状1_gone2連続ではまだ発火しない() {
        // #267: 閾値 3。2 連続の後に busy に戻れば gone しない
        let mut script = ExecScript::new(vec![
            status("gone", "", "none"),
            status("gone", "", "none"),
            status("busy", BUSY_SCREEN, "agents"),
            status("idle", IDLE_SCREEN, "agents"),
            status("idle", IDLE_SCREEN, "agents"),
            status("idle", IDLE_SCREEN, "agents"),
        ]);
        let outcome = run_wait(&mut script, &watch_opts(7, None));
        assert!(
            matches!(outcome, WatchOutcome::Idle { .. }),
            "2 連続の gone で発火せず、復帰後に idle で完了する"
        );
    }

    #[test]
    fn collect_worker_eventsはwaiting時も質問を検出する() {
        // #748: 判定対象を「本文で質問している画面」に差し替えた。
        // 旧 fixture（QUESTION_CONFIRM_SCREEN）は字面が**信頼ダイアログそのもの**で、
        // ダイアログ待ちを question として通知していた（master が本文へ返信しようとする
        // = #748 の観測 2）。ダイアログは種別つきの choice_dialog で通知する
        let events = collect_worker_events("waiting", Some(QUESTION_FREE_SCREEN), Some(42u32));
        assert!(events.iter().any(|e| e.kind == WorkerEventKind::Question));
    }

    #[test]
    fn issue748_ダイアログ待ちはquestionではなくchoice_dialogで通知する() {
        // 信頼ダイアログ（tako が自動承諾する種別）は question を出さない
        let events = collect_worker_events("waiting", Some(QUESTION_CONFIRM_SCREEN), None);
        assert!(
            !events.iter().any(|e| e.kind == WorkerEventKind::Question),
            "ダイアログ実在時に question は出さない: {events:?}"
        );
        let dialog = events
            .iter()
            .find_map(|e| match &e.kind {
                WorkerEventKind::ChoiceDialog {
                    dialog_kind,
                    recommended_action,
                } => Some((dialog_kind.clone(), recommended_action.clone())),
                _ => None,
            })
            .expect("choice_dialog イベントが出る");
        assert_eq!(dialog, ("trust".to_string(), "auto_accept".to_string()));
    }

    #[test]
    fn issue748_選択肢ダイアログでwatchがdialog_waitingを返す() {
        // モデル選択ダイアログ（permission でも limit でもない）で停止した worker。
        // 旧実装は WORKER_IDLE / question として通知していた（#748 の観測 2）
        let model_select = "\
▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔\n\
   Select model\n\
   Switch between Claude models.\n\n\
     1. Default (recommended)  Opus 5\n\
   ❯ 2. Opus (1M context)      Opus 5 with 1M context\n\
     3. Sonnet                 Sonnet 5\n\n\
   Enter to set as default · Esc to cancel";
        let mut script = ExecScript::new(vec![
            status("idle", model_select, "agents"),
            status("idle", model_select, "agents"),
            status("idle", model_select, "agents"),
        ]);
        let outcome = run_wait(&mut script, &watch_opts(7, None));
        let WatchOutcome::ChoiceWaiting { choice_dialog } = outcome else {
            panic!("ChoiceWaiting を返す（修正前は Idle）: {outcome:?}");
        };
        assert_eq!(choice_dialog["kind"], "select");
        assert_eq!(choice_dialog["numbered"], true);
        assert_eq!(choice_dialog["highlighted"], 1);
        assert_eq!(choice_dialog["options"].as_array().unwrap().len(), 3);
        assert_eq!(choice_dialog["recommended_action"], "respond");
    }

    #[test]
    fn issue1263_auto_mode確認でwatchがdialog_waitingを返す() {
        // 実採取（2026-09-09 の worker ペイン）。番号つき 3 択の**下に空の入力欄**が
        // 描かれる形で、修正前は choice_dialog が null のまま
        // WORKER_IDLE も WORKER_DIALOG も出せなかった（#1263）
        let teach = r#"  Teach auto mode about your environment?

  Auto mode works better when it knows your environment. Takes about a minute.

  ❯ 1. Yes
    2. Not now
    3. Don't show again

  Enter to confirm · Esc to cancel
────────────────────────────────────────────────────────────────────────
❯
────────────────────────────────────────────────────────────────────────
  claude-opus-5 · ctx 12%"#;
        let mut script = ExecScript::new(vec![
            status("idle", teach, "agents"),
            status("idle", teach, "agents"),
            status("idle", teach, "agents"),
        ]);
        let outcome = run_wait(&mut script, &watch_opts(7, None));
        let WatchOutcome::ChoiceWaiting { choice_dialog } = outcome else {
            panic!("ChoiceWaiting を返す（修正前は Idle）: {outcome:?}");
        };
        assert_eq!(choice_dialog["kind"], "select");
        assert_eq!(choice_dialog["numbered"], true);
        assert_eq!(choice_dialog["highlighted"], 0);
        assert_eq!(choice_dialog["cursor_visible"], true);
        assert_eq!(choice_dialog["recommended_action"], "respond");
        let options = choice_dialog["options"].as_array().expect("options");
        assert_eq!(options.len(), 3);
        assert_eq!(options[2]["number"], 3);
        assert_eq!(options[2]["label"], "Don't show again");
        // question としては通知しない（master が本文へ返信しようとするのを防ぐ。#748）
        let events = collect_worker_events("idle", Some(teach), None);
        assert!(
            !events.iter().any(|e| e.kind == WorkerEventKind::Question),
            "ダイアログ実在時に question は出さない: {events:?}"
        );
    }

    #[test]
    fn issue1447_previewパネルつきの三択でwatchがdialog_waitingを返す() {
        // 実採取（2026-09-13 / claude 2.1.258 / 60 桁）。AskUserQuestion の
        // `preview` つきは選択肢の**右**へ枠つきの副画面を描く。修正前は
        // choice_dialog を組めず、watch が WORKER_DIALOG も WORKER_IDLE も
        // 出さないまま 30 分でタイムアウトしていた（#1447）
        let preview = "  Made 1 scratchpad edit +149, pushed to feat/62-link-share,\n  created PR #66, ran 33 shell commands\n\n────────────────────────────────────────────────────────────\n ☐ AWS 適用\n\n│ #62 のコード・テスト・ドキュメントは完了して PR #66\n│ を出しました。残るのは AWS への適用（DynamoDB\n│ テーブル・IAM・Lambda 更新・CloudFront\n│ のビヘイビア）ですが、このセッションでは AWS\n│ の書き込み系コマンドがすべて自動モードの分類器にブロックさ\n│ れています。どう進めますか？\n\n❯ 1. 権限を許可して私が流す（    ┌────────────────────────┐\n    推奨）                       │ 許可が要る aws         │\n  2. 自分で流す                  ├─── ✂ ─── 17 lines hidden\n  3. AWS は後回し、PR            ┤\n    だけ進める                   └────────────────────────┘\n\n                                 Notes: press n to add notes\n\n────────────────────────────────────────────────────────────\n  Chat about this\n\nEnter to select · ↑/↓ to navigate · n to add notes · Esc to\ncancel";
        let mut script = ExecScript::new(vec![
            status("idle", preview, "agents"),
            status("idle", preview, "agents"),
            status("idle", preview, "agents"),
        ]);
        let outcome = run_wait(&mut script, &watch_opts(7, None));
        let WatchOutcome::ChoiceWaiting { choice_dialog } = outcome else {
            panic!("ChoiceWaiting を返す（修正前は Idle も出ない）: {outcome:?}");
        };
        assert_eq!(choice_dialog["kind"], "select");
        assert_eq!(choice_dialog["numbered"], true);
        assert_eq!(choice_dialog["highlighted"], 0);
        assert_eq!(choice_dialog["cursor_visible"], true);
        assert_eq!(choice_dialog["recommended_action"], "respond");
        let options = choice_dialog["options"].as_array().expect("options");
        assert_eq!(options.len(), 3, "{options:?}");
        assert_eq!(options[1]["number"], 2);
        assert_eq!(options[1]["label"], "自分で流す");
        // 副画面の枠がラベルへ混ざっていない（master がここを読んで respond する）
        assert_eq!(options[0]["label"], "権限を許可して私が流す（推奨）");
        assert_eq!(choice_dialog["labels_truncated"], false);
        // 本文の質問（question）としては通知しない（#748 と同じ扱い）
        let events = collect_worker_events("idle", Some(preview), None);
        assert!(
            !events.iter().any(|e| e.kind == WorkerEventKind::Question),
            "ダイアログ実在時に question は出さない: {events:?}"
        );
    }

    #[test]
    fn issue1143_狭いモデルセレクタでもwatchがdialog_waitingを返す() {
        // 実採取（claude 2.1.258 / 25 桁 × 40 行）。ダイアログがペインより高いので
        // 選択カーソルもキー案内も画面に無く、ラベルは `…` で切り詰められている。
        // 修正前は choice_dialog を組めず WORKER_IDLE として通知していた（#1143）
        let narrow = r#"▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔
   Select model
   Switch between
   Claude models. Your
   pick becomes the
   default for new
   sessions.

     1. Defaul…  Opus
                 5
                 with
                 1M co
                 ntext
     2. Opus (…  Opus
                 5
                 with
                 1M co
                 ntext ↓"#;
        let mut script = ExecScript::new(vec![
            status("idle", narrow, "agents"),
            status("idle", narrow, "agents"),
            status("idle", narrow, "agents"),
        ]);
        let outcome = run_wait(&mut script, &watch_opts(7, None));
        let WatchOutcome::ChoiceWaiting { choice_dialog } = outcome else {
            panic!("ChoiceWaiting を返す（修正前は Idle）: {outcome:?}");
        };
        assert_eq!(choice_dialog["kind"], "select");
        assert_eq!(choice_dialog["numbered"], true);
        assert_eq!(choice_dialog["recommended_action"], "respond");
        // カーソルが画面外なのでハイライトは持たない（でっち上げない）
        assert_eq!(choice_dialog["cursor_visible"], false);
        assert!(choice_dialog["highlighted"].is_null());
        // master が「ラベルでは選べない」と分かる
        assert_eq!(choice_dialog["labels_truncated"], true);
        let options = choice_dialog["options"].as_array().unwrap();
        assert_eq!(options.len(), 2);
        assert_eq!(options[0]["number"], 1);
        assert_eq!(options[0]["label"], "Defaul…");
        assert_eq!(options[0]["label_truncated"], true);
    }

    /// #3086: idle の worker が人の打ったスラッシュコマンドの窓（Claude Code 2.1.323 の `/login` の写し）
    /// で止まったら、watch は黙らずに WORKER_DIALOG を返し、kind で窓だと分かる（respond を勧めない）。
    /// 選択肢は今までどおり返る（#748 / #1143 の「master が意図して respond で選べる」を残す）
    #[test]
    fn issue3086_人が開いた窓でwatchは窓と分かる形でdialog_waitingを返す() {
        let login = include_str!("../../tests/fixtures/issue3086-login-120.txt");
        let mut script = ExecScript::new(vec![
            status("idle", login, "agents"),
            status("idle", login, "agents"),
            status("idle", login, "agents"),
        ]);
        let outcome = run_wait(&mut script, &watch_opts(7, None));
        let WatchOutcome::ChoiceWaiting { choice_dialog } = outcome else {
            panic!("窓でも黙らず ChoiceWaiting を返す: {outcome:?}");
        };
        assert_eq!(choice_dialog["kind"], "command_window");
        assert_eq!(choice_dialog["slash_command"], "/login");
        assert_eq!(choice_dialog["recommended_action"], "needs_human");
        assert!(choice_dialog["note"]
            .as_str()
            .is_some_and(|n| !n.is_empty()));
        assert_eq!(choice_dialog["options"].as_array().unwrap().len(), 3);
        assert_eq!(choice_dialog["numbered"], true);
        // worker_status の events も同じ種別・推奨（question にはしない）
        let events = collect_worker_events("idle", Some(login), None);
        assert!(
            !events.iter().any(|e| e.kind == WorkerEventKind::Question),
            "窓を本文の質問として通知しない: {events:?}"
        );
        let dialog = events
            .iter()
            .find_map(|e| match &e.kind {
                WorkerEventKind::ChoiceDialog {
                    dialog_kind,
                    recommended_action,
                } => Some((dialog_kind.clone(), recommended_action.clone())),
                _ => None,
            })
            .expect("choice_dialog イベントが出る");
        assert_eq!(
            dialog,
            ("command_window".to_string(), "needs_human".to_string())
        );
    }

    #[test]
    fn issue748_自動承諾するダイアログはdialog_waitingにしない() {
        // trust / bypass は tako が承諾するので停止通知しない（待てば消える）。
        // 誤って ChoiceWaiting にすると spawn 直後の信頼ダイアログで watch が
        // 即座に「停止」と報告してしまう
        let trust = "\
 Quick safety check: Is this a project you created or one you trust?\n\
 ❯ 1. Yes, I trust this folder\n\
   2. No, exit\n\n\
 Enter to confirm · Esc to cancel";
        let mut script = ExecScript::new(vec![
            status("waiting", trust, "agents"),
            status("waiting", trust, "agents"),
            status("waiting", trust, "agents"),
            status("idle", IDLE_SCREEN, "agents"),
            status("idle", IDLE_SCREEN, "agents"),
            status("idle", IDLE_SCREEN, "agents"),
        ]);
        let outcome = run_wait(&mut script, &watch_opts(7, None));
        assert!(
            matches!(outcome, WatchOutcome::Idle { .. }),
            "信頼ダイアログ中は待ち続け、消えてから idle: {outcome:?}"
        );
    }

    // --- #577: permission ダイアログ待ちを WORKER_PERMISSION として通知する ---

    /// Issue #577 の再現画面（brace expansion を含む Bash 実行の承認要求）
    const PERMISSION_SCREEN_577: &str = "\
⏺ Running 1 shell command…\n\
──────────────────────────────────────────\n\
 Bash command\n\
   for i in {1..12}; do echo $i; sleep 1; done; echo done\n\
 Contains brace_expression\n\
 Do you want to proceed?\n\
 ❯ 1. Yes\n\
   2. Yes, and don't ask again for echo commands\n\
   3. No, and tell Claude what to do differently (esc)\n\
 Esc to cancel · Tab to amend · ctrl+e to explain";

    #[test]
    fn issue577_dispatchがidleでも画面から検知してpermissionを返す() {
        // 旧 tako-app（waiting へ格上げしない dispatch）に対するフォールバック。
        // permission_dialog フィールドが無くても watch 単体で判定できる
        let mut script = ExecScript::new(vec![
            status("idle", PERMISSION_SCREEN_577, "agents"),
            status("idle", PERMISSION_SCREEN_577, "agents"),
            status("idle", PERMISSION_SCREEN_577, "agents"),
        ]);
        let outcome = run_wait(&mut script, &watch_opts(7, None));
        let WatchOutcome::PermissionWaiting { permission_dialog } = outcome else {
            panic!("WORKER_PERMISSION を返す（修正前は Question）: {outcome:?}");
        };
        assert_eq!(permission_dialog["options"].as_array().unwrap().len(), 3);
        assert!(permission_dialog["command"]
            .as_str()
            .unwrap()
            .contains("for i in {1..12}"));
    }

    #[test]
    fn issue577_waitingとpermission_dialogなら即座に発火する() {
        // dispatch が格上げ済みなら streak を待たない（ダイアログは安定状態）
        let mut script = ExecScript::new(vec![Ok(json!({
            "status": "waiting",
            "recent_output": PERMISSION_SCREEN_577,
            "status_source": "agents",
            "permission_dialog": { "command": "cmd", "options": ["Yes", "No"], "highlighted": 0 },
        }))]);
        let outcome = run_wait(&mut script, &watch_opts(7, None));
        assert!(matches!(outcome, WatchOutcome::PermissionWaiting { .. }));
        assert_eq!(script.seen.len(), 1, "1 回の照会で発火する");
    }

    #[test]
    fn issue577_本物の質問はquestionのまま() {
        let question_resp = || -> Result<Value, String> {
            Ok(json!({
                "status": "idle",
                "recent_output": QUESTION_CONFIRM_SCREEN,
                "status_source": "agents",
                "ctx_percent": 42,
                "events": [{"kind": "question"}],
            }))
        };
        let mut script = ExecScript::new(vec![question_resp(), question_resp(), question_resp()]);
        let outcome = run_wait(&mut script, &watch_opts(7, None));
        assert!(
            matches!(outcome, WatchOutcome::Question { .. }),
            "ダイアログが無ければ Question のまま: {outcome:?}"
        );
    }

    #[test]
    fn issue577_通常のidleはidleのまま() {
        // #571 の非回帰
        let mut script = ExecScript::new(vec![
            status("idle", IDLE_SCREEN, "agents"),
            status("idle", IDLE_SCREEN, "agents"),
            status("idle", IDLE_SCREEN, "agents"),
        ]);
        let outcome = run_wait(&mut script, &watch_opts(7, None));
        assert!(matches!(outcome, WatchOutcome::Idle { .. }), "{outcome:?}");
    }

    #[test]
    fn issue577_collect_worker_eventsはダイアログ時にquestionを出さない() {
        // permission ダイアログの文面は question パターンにも掛かる。両方出すと
        // master が respond ではなく通常の質問応答へ流れる
        for status in ["idle", "waiting"] {
            let events = collect_worker_events(status, Some(PERMISSION_SCREEN_577), None);
            let kinds: Vec<_> = events.iter().map(|e| e.kind.clone()).collect();
            assert!(
                kinds.contains(&WorkerEventKind::PermissionDialog),
                "{status}: {kinds:?}"
            );
            assert!(
                !kinds.contains(&WorkerEventKind::Question),
                "{status}: {kinds:?}"
            );
        }
        // busy 中は停止側の判定をしない
        assert!(collect_worker_events("busy", Some(PERMISSION_SCREEN_577), None).is_empty());
    }
}

#[cfg(test)]
mod issue984_screen_markers {
    use super::*;

    /// agy の実画面（#120 の採取に基づく再構成）。**フッターのモデル名が常時 `(Thinking)`**。
    /// 入力欄は ASCII `>`。これが誤検知 #1 / #2 の現場
    const AGY_IDLE: &str = "\
Done. I updated the config and verified the build.

────────────────────────────────────────────
> 
────────────────────────────────────────────
  Claude Opus 4.6 (Thinking)   ctx 12%   /help for commands";

    /// agy が実際に作業中の画面（スピナー語は `Generating`・中断は `esc to cancel`）
    const AGY_BUSY: &str = "\
⣻ Generating...

────────────────────────────────────────────
>
────────────────────────────────────────────
  Claude Opus 4.6 (Thinking)   esc to cancel";

    /// claude の idle 画面。**2026-08-27 に実採取**したもの
    /// （実ユーザー名・メール・組織名はプレースホルダへ置換。#927）。
    /// 入力欄は行頭の `❯` + プレースホルダ文で、下にフッターが 5 行続く
    const CLAUDE_IDLE: &str = "\
⏺ Finished the refactor.

                                                    ◉ xhigh · /effort
────────────────────────────────────────────────────────────────────
❯ Try \"write a test for <filepath>\"
────────────────────────────────────────────────────────────────────
  [Opus 5 (1M context) · xH]  ▸ 2.1.232 (親: claude)
  ctx   0% ░░░░░░░░░░
  5h   --
  7d   --
  ⏵⏵ bypass permissions on (shift+tab to cycle) · ← for agents";

    /// claude が拡張思考中（`esc to interrupt` が消えスピナーだけが残る形。#571 の実採取）
    const CLAUDE_BUSY: &str = "\
✻ Misting… (3m 27s · ↓ 8.4k tokens · thinking with max effort)

────────────────────────────────────────────────────────────────────
❯
────────────────────────────────────────────────────────────────────
  [Opus 5 (1M context) · xH]
  ctx  12% █░░░░░░░░░";

    /// codex の idle 画面。**2026-08-27 に codex-cli 0.150.1 で実採取**
    /// （入力欄は行頭の `›` + プレースホルダ文。下に 1 行のフッター）
    const CODEX_IDLE: &str = "\
• You have 1 usage limit reset available. Run /usage to use one.

› Ask Codex to do anything

  gpt-5.6-sol high · /private/tmp";

    /// codex が作業中（`Working (Ns • Esc to interrupt)`。#120 の実採取）
    const CODEX_BUSY: &str = "\
• Working (12s • Esc to interrupt)

› Ask Codex to do anything

  gpt-5.6-sol high · /private/tmp";

    /// **agy 1.1.22 の実採取（2026-08-27）**。承諾後の idle 画面で、
    /// `(Thinking)` が**バナーとフッターバーの 2 箇所**に出る。
    /// これが誤検知 #1（#120）の現場そのもの。メールはプレースホルダへ置換（#927）
    const AGY_IDLE_REAL: &str = "\
  ▄▀▀▄        Antigravity CLI 1.1.22
  ▀▀▀▀▀▀       testuser@example.com (Google AI Pro)
  ▀▀▀▀▀▀▀▀      Claude Opus 4.6 (Thinking)
  ▄▀▀    ▀▀▄     /tmp/probe

────────────────────────────────────────────────────────────────────
>
────────────────────────────────────────────────────────────────────
? for shortcuts                          Claude Opus 4.6 (Thinking)";

    /// **agy の信頼ダイアログの実採取**。選択カーソルが `>` なので
    /// 「入力欄がある = idle」と読める形。フッターの `(Thinking)` も出ている
    const AGY_TRUST_REAL: &str = "\
Accessing workspace:

/tmp/probe

Do you trust the contents of this project?

Antigravity CLI requires permission to read, edit, and execute files here.

> Yes, I trust this folder
  No, exit

  ↑/↓ Navigate · enter Confirm
                                          Claude Opus 4.6 (Thinking)";

    /// **実採取の idle 画面で busy にならない**（誤検知 #1 の回帰検査）。
    /// `(Thinking)` が 2 箇所あっても busy にしない
    #[test]
    fn agyの実採取idle画面でbusyにならない() {
        assert_eq!(detect_screen_agent(AGY_IDLE_REAL), Some(Agent::Agy));
        assert!(
            !screen_looks_busy(AGY_IDLE_REAL),
            "agy の実 idle 画面で busy 判定になっている（#120 の誤検知が再発）"
        );
        assert!(
            screen_looks_idle(AGY_IDLE_REAL),
            "入力欄 > を idle と読めていない"
        );
        // 信頼ダイアログ待ちも busy ではない（人間 / PromptFlow の承諾待ち）
        assert!(!screen_looks_busy(AGY_TRUST_REAL));
    }

    // ─── #1015: codex の背景ターミナル待ちを idle と誤読しない ──────────
    //
    // 実採取（codex-cli 0.153.0・素の tmux・2026-09-09）。同じ状態を 2 つの幅で採り、
    // **codex 自身が行末を `…` で切る**ことを確かめてある。パスは
    // `/private/tmp/probe` へ置換（#927。ユーザー名は含まれていない）

    /// 背景ターミナル待ち（100 桁）。`esc to interrupt` が残っている = 旧実装でも busy
    const CODEX_BG_WAIT_WIDE: &str = "\
• コマンドは起動済みです。現在はまだ実行中で、完了出力を待っています。

• Waiting for background terminal (1m 08s • esc to interrupt) · 1 background terminal running · /ps…
  └ sleep 300; echo DONE1015


› Ask Codex to do anything

  gpt-5.6-sol high · /private/tmp/probe";

    /// **同じ状態を 44 桁のペインで採ったもの**（#1015 の現場）。
    /// codex が行を切ったので `esc to interrupt` も `… (` も残っていない
    const CODEX_BG_WAIT_NARROW: &str = "\
• コマンドはセッション内で実行中です。引き続
  き待機します。

• Waiting for background terminal (1m 04s •…
  └ sleep 300; echo DONE1015


› Ask Codex to do anything

  gpt-5.6-sol high · /private/tmp/probe";

    /// **完了済みツールの履歴行**（`Waited for` = 過去形・括弧なし）。
    /// 実測では同一スクロールバックに 5 回残り、ターン完了後も消えない。
    /// ここを busy にすると worker が永遠に完了しなくなる（#571 / #120 の「永久 busy」）
    const CODEX_BG_DONE_NARROW: &str = "\
• Waited for background terminal · sleep
300; echo DONE1015

• 完了しました。終了コードは 0、出力は
  DONE1015 です。ファイルは変更していませ
  ん。

─ Worked for 5m 08s ────────────────────────


› Ask Codex to do anything

  gpt-5.6-sol high · /private/tmp/probe";

    #[test]
    fn i1015_codex_の背景ターミナル待ちをbusyと読む() {
        for (label, screen) in [
            ("100 桁", CODEX_BG_WAIT_WIDE),
            ("44 桁", CODEX_BG_WAIT_NARROW),
        ] {
            assert_eq!(detect_screen_agent(screen), Some(Agent::Codex), "{label}");
            assert!(
                screen_looks_busy_in(screen, Some(Agent::Codex), false),
                "{label}: 背景ターミナル待ちを busy と読めていない（#1015）"
            );
            // 入力欄 `›` は出ているので idle にも見える。**busy が勝つ**ことが要点
            assert!(screen_looks_idle(screen), "{label}: 入力欄は出ている");
        }
        // 旧挙動（A/B）: 44 桁側だけが busy を引けない = #1015 の観測そのもの
        assert!(
            screen_looks_busy_in(CODEX_BG_WAIT_WIDE, Some(Agent::Codex), true),
            "100 桁は旧実装でも esc to interrupt を引ける"
        );
        assert!(
            !screen_looks_busy_in(CODEX_BG_WAIT_NARROW, Some(Agent::Codex), true),
            "旧実装は 44 桁で busy を引けない（この差が #1015 の原因）"
        );
    }

    #[test]
    fn i1015_完了済みの背景ターミナル履歴はbusyにしない() {
        // `Waited for background terminal`（過去形）と `Worked for 5m 08s` は
        // 画面に残り続けるので、busy にすると完了を永久に検知できない
        assert!(
            !screen_looks_busy_in(CODEX_BG_DONE_NARROW, Some(Agent::Codex), false),
            "履歴行を busy と誤読している（永久 busy になる。#571 / #120）"
        );
        assert!(
            screen_looks_idle(CODEX_BG_DONE_NARROW),
            "完了後の入力欄を idle と読めていない"
        );
        // 行単位でも確かめる（判定の境目を固定する）
        assert!(!codex_running_footer_in(
            "• Waited for background terminal · sleep",
            false
        ));
        assert!(!codex_running_footer_in(
            "─ Worked for 5m 08s ────────────────────────",
            false
        ));
        assert!(!codex_running_footer_in(
            "• You have 3 usage limit resets available. Run /usage to use one.",
            false
        ));
        assert!(codex_running_footer_in(
            "• Waiting for background terminal (1m 04s •…",
            false
        ));
        assert!(codex_running_footer_in("• Working (13s • esc to…", false));
        // `•` で始まらない行は対象外（他系統の出力に `(12s` が混ざっても引かない）
        assert!(!codex_running_footer_in("  ran in (12s)", false));
        // 経過時間の**直後**が区切りでない = codex の通常メッセージ（永久 busy の芽）
        assert!(!codex_running_footer_in(
            "• コマンドを起動しました (12s ago)",
            false
        ));
        assert!(!codex_running_footer_in(
            "• 待機しました (3m elapsed)",
            false
        ));
        // 実採取のフッターは 3 種の区切りで終わる
        assert!(codex_running_footer_in(
            "• Working (12s • Esc to interrupt)",
            false
        ));
        assert!(codex_running_footer_in(
            "• Waiting for background terminal (1h 22m 18s)",
            false
        ));
        assert!(codex_running_footer_in("• Working (2m 34s", false));
    }

    #[test]
    fn i1015_経過時間の読み切り() {
        // `starts_with_elapsed` は先頭 1 単位だけを見るので、後続を問うには長さが要る
        assert_eq!(elapsed_prefix_len("13s • esc"), Some(3));
        assert_eq!(elapsed_prefix_len("1m 04s •…"), Some(6));
        assert_eq!(elapsed_prefix_len("1h 22m 18s)"), Some(10));
        assert_eq!(elapsed_prefix_len("12s ago)"), Some(3));
        assert_eq!(elapsed_prefix_len("thinking)"), None);
        assert_eq!(
            elapsed_prefix_len("8.4k tokens"),
            None,
            "単位が h/m/s でない"
        );
    }

    /// #1015 で**採らなかった案**: Issue 本文が提案した「`Waiting for…` /
    /// `Waited for background terminal` の文言を busy として扱う」実装。
    /// これが駄目なことを機械で示すために置いてある（下のテストで使う）
    fn codex_footer_by_wording(line: &str) -> bool {
        line.contains("Waiting for") || line.contains("Waited for background terminal")
    }

    #[test]
    fn i1015_注入_文言で判定する実装は履歴行に誤爆する() {
        // 回帰を隠していないことの確認: 文言判定なら**完了後の画面まで busy** になり、
        // worker の完了を永久に検知できなくなる（#571 / #120 で踏んだ形）
        assert!(
            CODEX_BG_DONE_NARROW.lines().any(codex_footer_by_wording),
            "文言判定は完了済みの履歴行にも当たる（永久 busy の回帰）"
        );
        // 採った実装（`•` + 括弧の直後が経過時間）は当たらない
        assert!(!CODEX_BG_DONE_NARROW
            .lines()
            .any(|l| codex_running_footer_in(l, false)));
        // 走っている行にはどちらも当たる（文言判定が「弱い」のではなく「広すぎる」）
        assert!(CODEX_BG_WAIT_NARROW.lines().any(codex_footer_by_wording));
        assert!(CODEX_BG_WAIT_NARROW
            .lines()
            .any(|l| codex_running_footer_in(l, false)));
    }

    #[test]
    fn i1015_注入_経過時間まで切られた行は新経路でも引けない() {
        // 限界を明示する: さらに狭いペインで `(1m 04s` まで切られると経過時間が
        // 残らないので、新経路でも busy を引けない。**ここを語句で埋めない**のが
        // #1015 の判断（履歴行と区別できず永久 busy へ戻る）。
        // 代わりに送達側は「rollout を読めたときだけ未達と断定する」で守ってある
        let screen = "• Waiting for background terminal…\n\n› Ask Codex to do anything\n";
        assert!(
            !screen_looks_busy_in(screen, Some(Agent::Codex), false),
            "経過時間が無い行を busy と読んでいる（履歴行にも当たる実装になっている）"
        );
    }

    #[test]
    fn i1015_既存のcodex画面の判定は変わらない() {
        // 受け入れ条件 7: 本当に入力待ちの画面は従来どおり idle のまま
        assert!(!screen_looks_busy_in(CODEX_IDLE, Some(Agent::Codex), false));
        assert!(screen_looks_idle(CODEX_IDLE));
        assert!(screen_looks_busy_in(CODEX_BUSY, Some(Agent::Codex), false));
        // 新旧で差が出ないこと（この画面群は #1015 の変更の影響を受けない）
        for screen in [CODEX_IDLE, CODEX_BUSY, CLAUDE_IDLE, AGY_IDLE_REAL] {
            assert_eq!(
                screen_looks_busy_in(screen, detect_screen_agent(screen), false),
                screen_looks_busy_in(screen, detect_screen_agent(screen), true),
                "既存画面の判定が #1015 で変わっている:\n{screen}"
            );
        }
    }

    #[test]
    fn 画面からagentを見分ける() {
        assert_eq!(detect_screen_agent(AGY_IDLE), Some(Agent::Agy));
        assert_eq!(detect_screen_agent(AGY_BUSY), Some(Agent::Agy));
        assert_eq!(detect_screen_agent(CLAUDE_IDLE), Some(Agent::Claude));
        assert_eq!(detect_screen_agent(CODEX_IDLE), Some(Agent::Codex));
        assert_eq!(detect_screen_agent(CODEX_BUSY), Some(Agent::Codex));
        // 手がかりが無ければ推測しない（呼び出し側は和集合へ落ちる）
        assert_eq!(detect_screen_agent("$ ls\nfoo bar\n$ "), None);
    }

    /// **誤検知 #1 / #2（#120 の実測）**: agy フッターのモデル名 `(Thinking)` は
    /// 常時表示なので、これで busy になると worker が永遠に完了しない
    #[test]
    fn agyのモデル名thinkingでbusyにならない() {
        assert!(
            !screen_looks_busy(AGY_IDLE),
            "agy フッターの (Thinking) で busy になっている（#120 の誤検知が再発）"
        );
        assert!(!screen_looks_busy_for(AGY_IDLE, Some(Agent::Agy)));
        // agent を明示しても、claude の Thinking マーカーは agy 画面へ当てない
        let footer_only = "  Claude Opus 4.6 (Thinking)   ctx 5%";
        assert!(!screen_looks_busy_for(footer_only, Some(Agent::Agy)));
    }

    /// agy が本当に作業中なら検知する（緩めすぎていないことの対）
    #[test]
    fn agyの実作業はbusyと判定する() {
        assert!(screen_looks_busy(AGY_BUSY));
        assert!(screen_looks_busy_for(AGY_BUSY, Some(Agent::Agy)));
    }

    /// **誤検知 #5**: ASCII `>` は PS2 プロンプト等と紛れる。
    /// 「`>` 単独 or `> `+内容」に限る（既存仕様の固定）
    #[test]
    fn ascii_プロンプトの誤検知を広げない() {
        assert!(screen_looks_idle(AGY_IDLE));
        // 引用や比較演算子は入力欄ではない
        assert!(!screen_looks_idle("if (a >b) {\n  return 1;\n}"));
        assert!(!screen_looks_idle("value=>result"));
        // PS2 の継続プロンプトは `> ` なので idle に見えるのは既存仕様どおり
        assert!(screen_looks_idle("> "));
    }

    /// claude 経路に回帰が無いこと（受け入れ条件 3）。
    /// **agent 別分離の前後で claude の判定が 1 つも変わらない**
    #[test]
    fn claude経路の判定は変わらない() {
        assert!(screen_looks_busy(CLAUDE_BUSY));
        assert!(screen_looks_busy_for(CLAUDE_BUSY, Some(Agent::Claude)));
        assert!(!screen_looks_busy(CLAUDE_IDLE));
        assert!(screen_looks_idle(CLAUDE_IDLE));
        // claude のツール進行語は従来どおり弱マーカー
        for w in [
            "Reading foo.rs",
            "Editing bar.rs",
            "Running tests",
            "Writing out",
            "Searching",
        ] {
            assert!(
                screen_looks_busy_for(w, Some(Agent::Claude)),
                "{w} が busy にならない"
            );
        }
        assert!(screen_looks_busy_for(
            "✻ Thinking… (2m 1s)",
            Some(Agent::Claude)
        ));
    }

    #[test]
    fn codexの実作業はbusyと判定する() {
        assert!(screen_looks_busy(CODEX_BUSY));
        assert!(screen_looks_busy_for(CODEX_BUSY, Some(Agent::Codex)));
        assert!(!screen_looks_busy(CODEX_IDLE));
        assert!(screen_looks_idle(CODEX_IDLE));
    }

    /// agent 不明のときは**従来どおり和集合**（推測外れで挙動が変わらない）
    #[test]
    fn agent不明なら従来の和集合() {
        assert!(screen_looks_busy_for("✻ Thinking… (1s)", None));
        assert!(screen_looks_busy_for("⣻ Generating...", None));
        assert!(screen_looks_busy_for("Working (3s", None));
        assert!(screen_looks_busy_for("esc to cancel", None));
        assert!(screen_looks_busy_for("esc to interrupt", None));
    }
}

/// 背景作業の申告を系統別に読む（Issue #1277 = #1273 の横展開）。
///
/// **fixture は隔離 tmux 上の実 CLI からの採取**（2026-09-11。
/// codex-cli 0.154.0 / Antigravity CLI 1.2.0）。どちらも「背景作業を残したまま
/// ターンを終わらせる」1 ターンを実際に走らせて `capture-pane` で採り、
/// 実パス・実ユーザー名は置換した（#927）
#[cfg(test)]
mod issue1277_background_declarations {
    use super::*;

    /// codex: 背景ターミナルが生きたままの入力待ち（**実採取**）。
    /// 申告は入力欄の 1 つ上に `1 background terminal running · /ps to view · /stop to close`
    const CODEX_IDLE_WITH_BG: &str = "\
• You have 2 usage limit resets available. Run /usage to use one.

› Start the command `sleep 600` with your exec tool and immediately yield WITHOUT waiting
  done

• done

  1 background terminal running · /ps to view · /stop to close

› Ask Codex to do anything

  gpt-5.6-sol high · Context 96% left · weekly 5% left";

    /// codex: 背景ターミナルが終了した直後（**実採取**。`sleep 600` を kill してから 2 秒で
    /// 申告行だけが消え、`/ps` の履歴セルは残る）
    const CODEX_IDLE_NO_BG: &str = "\
• done

/ps

Background terminals

  • sleep 600

› Ask Codex to do anything

  gpt-5.6-sol high · Context 96% left · weekly 4% left";

    /// codex: 生成中でも同じ項目がフッターへ付く（#120 の実採取画面）。
    /// **申告だけではターン終了を言えない**根拠がこれ
    const CODEX_BUSY_WITH_BG: &str = "\
• Working (3s • esc to interrupt) · 1 background terminal running
› Summarize recent commits
  gpt-5.6-sol high · /work/dir";

    /// agy: 背景タスクが生きたままの入力待ち（**実採取**）。
    /// フッター右端に `· 1 task(s) · /tasks`、入力欄の下に実況行が 1 本
    const AGY_IDLE_WITH_BG: &str = "\
○ Bash(sleep 600) (ctrl+o to expand)

  done

────────────────────────────────
>
────────────────────────────────
  ● [07:15:49] sleep 600 running
────────────────────────────────
? for shortcuts                    Claude Opus 4.6 (Thinking) · 1 task(s) · /tasks";

    /// agy: 背景タスクが終わった直後（**実採取**。タスクが 0 本になると
    /// フッターの項目も実況行もまとめて消える）
    const AGY_IDLE_NO_BG: &str = "\
● Bash(sleep 600) (ctrl+o to expand)

  done

  sleep 600 のバックグラウンドタスクが正常終了しました（exit code 0）。

────────────────────────────────
>
────────────────────────────────
? for shortcuts                    Claude Opus 4.6 (Thinking)";

    /// agy: 生成中（**実採取**。背景タスクの終了で起き上がった直後の画面）。
    /// 実採取の瞬間はタスクが 0 本だったので、申告つきの生成中は
    /// **同じ 2 つの実採取を組み合わせて**作る（下の `agy_busy_with_bg`）
    const AGY_BUSY: &str = "\
● Bash(sleep 600) (ctrl+o to expand)

  done
⣾  Working...
└ Tip: Press ctrl+g to open an external editor for long prompts.
────────────────────────────────
>
────────────────────────────────
esc to cancel                      Claude Opus 4.6 (Thinking)";

    /// 生成中 + 背景タスクありの画面（実採取 2 枚の合成。
    /// フッターの申告は `AGY_IDLE_WITH_BG` から、生成中の目印は `AGY_BUSY` から）
    fn agy_busy_with_bg() -> String {
        AGY_BUSY.replace(
            "esc to cancel                      Claude Opus 4.6 (Thinking)",
            "esc to cancel                      Claude Opus 4.6 (Thinking) · 1 task(s) · /tasks",
        )
    }

    #[test]
    fn codexの申告を内訳として読む() {
        assert_eq!(
            background_work_summary_in(CODEX_IDLE_WITH_BG, Some(Agent::Codex), false),
            Some("1 background terminal".to_string())
        );
        // 生成中でも同じ項目が出る = 申告は「在る」しか言っていない
        assert_eq!(
            background_work_summary_in(CODEX_BUSY_WITH_BG, Some(Agent::Codex), false),
            Some("1 background terminal".to_string())
        );
        // 0 本に戻れば申告は消える（`/ps` の履歴セルは残るが内訳にはしない）
        assert_eq!(
            background_work_summary_in(CODEX_IDLE_NO_BG, Some(Agent::Codex), false),
            None
        );
    }

    #[test]
    fn agyの申告を内訳として読む() {
        assert_eq!(
            background_work_summary_in(AGY_IDLE_WITH_BG, Some(Agent::Agy), false),
            Some("1 task(s)".to_string())
        );
        assert_eq!(
            background_work_summary_in(&agy_busy_with_bg(), Some(Agent::Agy), false),
            Some("1 task(s)".to_string())
        );
        assert_eq!(
            background_work_summary_in(AGY_IDLE_NO_BG, Some(Agent::Agy), false),
            None
        );
    }

    /// **実行中のコマンド全文を内訳にしない**（#927）。
    /// agy は入力欄の下へ `● [07:15:49] sleep 600 running` を出すが、
    /// ここを読むと作業内容が `worker_status` の応答へそのまま出る
    #[test]
    fn agyの実況行のコマンド名を内訳にしない() {
        let got = background_work_summary_in(AGY_IDLE_WITH_BG, Some(Agent::Agy), false);
        assert_eq!(got.as_deref(), Some("1 task(s)"));
        assert!(
            !got.unwrap().contains("sleep"),
            "実況行のコマンド名を拾っている（診断の応答へ作業内容が漏れる）"
        );
    }

    /// 申告が読めても**ターン終了の根拠にはしない**（#1277 の要点）。
    /// codex / agy は一次シグナルがターン終了で idle へ落ちるので覆す必要が無く、
    /// 覆すと幅で切られた画面で偽 idle を出す（#1015 と同じ事故）
    #[test]
    fn codexとagyの申告では一次シグナルのbusyを覆さない() {
        for (label, screen, agent) in [
            ("codex", CODEX_IDLE_WITH_BG, Agent::Codex),
            ("agy", AGY_IDLE_WITH_BG, Agent::Agy),
        ] {
            assert_eq!(
                input_waiting_with_background_work_in(
                    screen,
                    false,
                    Some(agent),
                    None,
                    false,
                    false
                ),
                BackgroundIdle::No,
                "{label}: 申告を覆す根拠に使っている"
            );
        }
        // claude は従来どおり覆せる（回帰していないこと）
        let claude = "✻ Worked for 1m 11s · done 2:54 PM · 1 shell, 1 monitor still running\n❯ \n";
        assert_eq!(
            input_waiting_with_background_work_in(
                claude,
                false,
                Some(Agent::Claude),
                None,
                false,
                false
            )
            .overriding(),
            Some("1 shell, 1 monitor")
        );
    }

    /// 実採取の 3 状態（申告あり / 生成中 / 0 本）で**画面の busy 判定が変わらない**こと。
    /// ここが崩れると一次シグナルの idle が画面で busy へ覆され、
    /// 背景作業が残るあいだ worker が完了しなくなる（#1273 の症状の逆流）
    #[test]
    fn 申告があっても画面はbusyに見えない() {
        for (label, screen) in [
            ("codex 申告あり", CODEX_IDLE_WITH_BG),
            ("codex 0 本", CODEX_IDLE_NO_BG),
            ("agy 申告あり", AGY_IDLE_WITH_BG),
            ("agy 0 本", AGY_IDLE_NO_BG),
        ] {
            assert!(
                !screen_looks_busy(screen),
                "{label}: 申告を busy マーカーと読んでいる（一次シグナルの idle が覆る）"
            );
            assert!(screen_looks_idle(screen), "{label}: 入力欄を拾えていない");
        }
        // 生成中は従来どおり busy（申告があっても優先順位 1 が先に止める）
        assert!(screen_looks_busy(CODEX_BUSY_WITH_BG));
        assert!(screen_looks_busy(&agy_busy_with_bg()));
    }

    /// 折りたたみ表示では画面を根拠にしない（#224 / #1273 の優先順位 2）。
    /// codex / agy はそもそも覆さないので、折りたたみでも結果は同じ = None
    #[test]
    fn 折りたたみでも判定は変わらない() {
        for (label, screen, agent) in [
            ("codex", CODEX_IDLE_WITH_BG, Agent::Codex),
            ("agy", AGY_IDLE_WITH_BG, Agent::Agy),
        ] {
            assert_eq!(
                input_waiting_with_background_work_in(
                    screen,
                    true,
                    Some(agent),
                    None,
                    false,
                    false
                ),
                BackgroundIdle::No,
                "{label}: 折りたたみで判定が変わった"
            );
        }
    }

    /// 系統を渡さない経路は claude の状態行を読む（#1273 から挙動不変）。
    /// codex / agy の画面は claude の語彙を持たないので `None`
    #[test]
    fn 系統不明なら従来どおりclaudeの状態行だけを読む() {
        assert_eq!(
            background_work_summary_in(CODEX_IDLE_WITH_BG, None, false),
            None
        );
        assert_eq!(
            background_work_summary_in(AGY_IDLE_WITH_BG, None, false),
            None
        );
    }

    /// 画面から系統を見分ける経路（`background_work_summary` の 1 引数版）でも読めること。
    /// dispatch はレジストリの宣言を優先するが、宣言が無い worker はこの経路を通る
    #[test]
    fn 画面から系統を見分けても読める() {
        assert_eq!(detect_screen_agent(CODEX_IDLE_WITH_BG), Some(Agent::Codex));
        assert_eq!(detect_screen_agent(AGY_IDLE_WITH_BG), Some(Agent::Agy));
        assert_eq!(
            background_work_summary(CODEX_IDLE_WITH_BG),
            Some("1 background terminal".to_string())
        );
        assert_eq!(
            background_work_summary(AGY_IDLE_WITH_BG),
            Some("1 task(s)".to_string())
        );
    }

    /// A/B（`TAKO_1277_LEGACY=1` 相当）: 旧挙動では codex / agy の申告を読まない。
    /// **同一バイナリのまま**旧挙動が再現できることを固定する
    #[test]
    fn 旧挙動では両系統の申告を読まない() {
        assert_eq!(
            background_work_summary_in(CODEX_IDLE_WITH_BG, Some(Agent::Codex), true),
            None,
            "legacy で codex の申告を読んでいる"
        );
        assert_eq!(
            background_work_summary_in(AGY_IDLE_WITH_BG, Some(Agent::Agy), true),
            None,
            "legacy で agy の申告を読んでいる"
        );
        // claude は legacy でも読める（#1273 の腕は #1277 の A/B の対象外）
        let claude = "✻ Worked for 12s · done 2:54 PM · 2 shells still running\n❯ \n";
        assert_eq!(
            background_work_summary_in(claude, Some(Agent::Claude), true),
            Some("2 shells".to_string())
        );
    }

    /// 本文にたまたま同じ語が出ても内訳にしない（#1015 の「語で判定しない」）。
    /// 申告は**フッターの項目**なので、行が UI 部品であることまで見る
    #[test]
    fn 本文の同語を申告と読まない() {
        // ① 項目の形になっていない（文の途中に語がある）
        let codex_prose = "\
• I left 1 background terminal running for you, as requested.
› Ask Codex to do anything
  gpt-5.6-sol high · Context 96% left";
        assert_eq!(
            background_work_summary_in(codex_prose, Some(Agent::Codex), false),
            None,
            "本文の `1 background terminal running` を項目として読んでいる"
        );
        // ② 項目の形そのものが本文の 1 行として出た（agent が申告を書き写した）。
        // **UI 部品の行だけを見る**ので拾わない
        let codex_echo = "\
⏺ Status:
1 background terminal running
› Ask Codex to do anything
  gpt-5.6-sol high · Context 96% left";
        assert_eq!(
            background_work_summary_in(codex_echo, Some(Agent::Codex), false),
            None,
            "本文が書き写した申告を UI の申告と読んでいる（`/ps` も `•` も無い行）"
        );
        let agy_prose = "\
  There are 2 tasks left in the queue.
────────────────────────────────
>
────────────────────────────────
? for shortcuts                    Claude Opus 4.6 (Thinking)";
        assert_eq!(
            background_work_summary_in(agy_prose, Some(Agent::Agy), false),
            None,
            "本文の `2 tasks` を項目として読んでいる"
        );
    }
}

/// #1721: 狭いペインで claude が折り返した申告をつないで読む。
///
/// 写しの形は実採取（2026-11-01 / claude 2.1.301・一時の設定 dir + 偽 Messages API・
/// 器あり・隔離 GUI の 50 / 36 / 24 桁）。画面全体の写しは `dispatch` の #1721 の節にある
#[cfg(test)]
mod issue1721_wrapped_declarations {
    use super::*;

    /// 折り返しの位置ごとに同じ内訳が読める（20 桁で 4 行に割れる長い内訳も含む）
    #[test]
    fn i1721_折り返しの位置によらず内訳を読む() {
        let cases = [
            // 内訳の途中（36 桁の実採取）
            (
                "✻ Crunched for 0s · done 6:12 PM · 1\n  shell still running",
                "1 shell",
            ),
            // `still` と `running` のあいだ（50 桁の実採取）
            (
                "✻ Brewed for 0s · done 6:10 PM · 1 shell still\n  running",
                "1 shell",
            ),
            // 3 行（24 桁の実採取）
            (
                "✻ Brewed for 0s · done\n  6:16 PM · 1 shell\n  still running",
                "1 shell",
            ),
            // 区切りの直後で割れ、内訳がカンマで続く
            (
                "✻ Worked for 1m 11s · done 2:54 PM ·\n  1 shell, 1 monitor still running",
                "1 shell, 1 monitor",
            ),
            (
                "✻ Worked for 1m 11s ·\n  done 2:54 PM · 1\n  shell, 1 monitor\n  still running",
                "1 shell, 1 monitor",
            ),
        ];
        for (turn_end, want) in cases {
            let screen =
                format!("⏺ RUN-DONE\n\n{turn_end}\n\n──────────\n❯\n──────────\n  ⏵⏵ auto mode on");
            assert_eq!(
                claude_background_work_summary_in(&screen, false).as_deref(),
                Some(want),
                "{turn_end}"
            );
            assert_eq!(
                claude_background_work_summary_in(&screen, true),
                None,
                "修正前の読み方（1 行ずつ）では読めない形のはず: {turn_end}"
            );
        }
    }

    /// 申告より下に次の依頼やスピナーがある = 前のターンの申告なので読まない。
    /// 間が空行・枠・tako の帯だけなら読む
    #[test]
    fn i1721_申告が最後のメッセージのときだけ読む() {
        let turn_end = "✻ Crunched for 0s · done 6:20 PM · 1\n  shell still running\n";
        let input = "────────\n❯\n────────\n  ⏵⏵ auto mode on · 1 shell · esc…";
        for (between, want) in [
            ("\n", Some("1 shell")),
            ("\ntako | pane 2 [ compact ]       [-]\n\n", Some("1 shell")),
            ("\n❯ Reply slowly: 60\n\n✳ Gitifying…\n", None),
            (
                "\n· Wrangling…\n  ⎿  Tip: Start with small features\n",
                None,
            ),
            ("\n⏺ Background command completed\n", None),
            ("\n  ⎿  Tip: indented leftovers\n", None),
        ] {
            let screen = format!("⏺ RUN-DONE\n\n{turn_end}{between}{input}");
            assert_eq!(
                claude_background_work_summary_in(&screen, false).as_deref(),
                want,
                "{screen}"
            );
        }
        // 入力欄が無い画面（申告の下に入力欄が来ない）も読まない
        assert_eq!(claude_background_work_summary_in(turn_end, false), None);
    }

    /// 1 行に収まった申告は #1273 の読み方のまま（つなぎ直しは読めなかったときだけ）
    #[test]
    fn i1721_一行の申告は従来どおり読む() {
        let screen = "✻ Worked for 1m 11s · done 2:54 PM · 1 shell, 1 monitor still running\n❯ \n";
        assert_eq!(
            claude_background_work_summary_in(screen, false).as_deref(),
            Some("1 shell, 1 monitor")
        );
        assert_eq!(
            claude_background_work_summary_in(screen, true).as_deref(),
            Some("1 shell, 1 monitor")
        );
    }

    /// 空行・字下げの深い行・字下げの無い行ではつながない（折り返しの続きではない）
    #[test]
    fn i1721_折り返しの続きでない行はつながない() {
        for screen in [
            // 空行を挟む
            "✻ Crunched for 0s · done 6:12 PM · 1\n\n  shell still running\n❯\n",
            // 4 桁の字下げ（コードブロック等）
            "✻ Crunched for 0s · done 6:12 PM · 1\n    shell still running\n❯\n",
            // 字下げの無い行（別の段落）
            "✻ Crunched for 0s · done 6:12 PM · 1\nshell still running\n❯\n",
        ] {
            assert_eq!(
                claude_background_work_summary_in(screen, false),
                None,
                "{screen}"
            );
        }
    }

    /// 状態行の切れの印は入力欄より下だけを見る（本文の `…` で終わる行・`· 3` を拾わない）
    #[test]
    fn i1721_状態行の切れは入力欄より下だけで見る() {
        assert!(claude_status_line_truncated(
            "❯\n  ⏵⏵ auto mode on · 1 shell · ← f…"
        ));
        assert!(claude_status_line_truncated("❯\n  ⏵⏵ auto mode on · 1"));
        assert!(!claude_status_line_truncated(
            "❯\n  ⏵⏵ auto mode on · 1 shell · ← for agents"
        ));
        assert!(!claude_status_line_truncated(
            "⏺ Reading files…\n⏺ step · 3\n❯\n  ⏵⏵ auto mode on"
        ));
        assert!(!claude_status_line_truncated("⏺ no input box here · 3"));
    }
}
