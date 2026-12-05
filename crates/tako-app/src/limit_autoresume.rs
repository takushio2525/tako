//! 利用上限（5h / 週次）後のペイン単位の自動復帰の駆動（Issue #813）。
//!
//! 判断は `tako_core::limit_resume` の純関数、検知は `tako_control::limit_stop` が持つ。
//! ここは 2 秒 tick で材料を集めて判断へ渡し、決まった動作を実行する層。
//!
//! # 2 秒 tick を重くしない
//!
//! 既定 OFF なので、**有効なペインが 1 つも無ければ最初の 1 行で抜ける**。
//! 有効なペインがあるときだけ、そのペインの可視画面（メモリ上のグリッド）を読む。
//! 新しいポーリング・サブプロセス起動は増やさない（#772 / #779 の教訓）。
//!
//! # 動作の分担
//!
//! - idle 型 = 継続ナッジ。既存の `queue_prompt_flow`（送達確認つき。#32 / #790）へ積むだけ
//! - ダイアログ型 = キー送出を伴うので**バックグラウンド**で `respond_via` を通す
//!   （1 回あたり数百 ms のスリープが入るので UI スレッドでは走らせない）。
//!   届き方（in-process / 器越し）は **UI スレッドで**決めて手を持たせる（#1200。
//!   `TerminalSession` はスレッドを越えられないが `PaneAccess` は越えられる）

use std::collections::HashMap;

use tako_control::host::{SessionHost, TmuxHost};
use tako_control::limit_stop::ObservedLimit;
use tako_core::limit_resume::{
    self, HoldReason, LimitStop, LimitStopKind, ResumeAction, ResumeDecision, ResumeInput,
};
use tako_core::PaneId;

use crate::tick_screens::{TickScreens, TickSource};
use crate::TakoApp;

/// codex の構造化レート制限を読み直す間隔（#985）。
///
/// 短くしても意味が無い: 使用率は 1 ターンごとにしか動かず、リセット時刻は枠のあいだ不変。
/// **長くしすぎない**のは、上限に当たったペインが正確な解除時刻を早く得られるようにするため
const CODEX_LIMITS_INTERVAL: std::time::Duration = std::time::Duration::from_secs(60);

/// codex レート制限の読み直しを間引くための状態
#[derive(Debug, Clone, Default)]
pub(crate) struct CodexLimitsScan {
    last: Option<std::time::Instant>,
}

impl CodexLimitsScan {
    /// 読み直す時期か（対象が 1 つも無ければ常に false = 何も起こさない）
    pub(crate) fn due(&self, targets: usize, now: std::time::Instant) -> bool {
        targets > 0
            && self
                .last
                .is_none_or(|t| now.duration_since(t) >= CODEX_LIMITS_INTERVAL)
    }

    pub(crate) fn mark(&mut self, now: std::time::Instant) {
        self.last = Some(now);
    }
}

/// background で codex のレート制限を集める（#985）。
///
/// **プロセス起動を増やさない**のが要点: 呼び出し側が既に採った `ProcessSnapshot` を
/// 1 枚だけ使い回すので、対象が何ペインでも tmux / ps は増えない（#772 / #779 の枠組み）。
/// `lsof` は codex を見つけたペインに 1 回ずつだけ（結果は sticky）
pub(crate) fn scan_codex_limits(
    targets: &[(PaneId, String)],
    snapshot: &tako_control::agents::ProcessSnapshot,
) -> HashMap<PaneId, tako_control::codex_session::RateLimits> {
    let backends: Vec<String> = targets.iter().map(|(_, b)| b.clone()).collect();
    let threads = tako_control::codex_session::resolve_thread_ids_with(&backends, snapshot);
    let mut out = HashMap::new();
    for (pane, backend) in targets {
        let Some(tid) = threads.get(backend) else {
            continue;
        };
        if let Some(rl) =
            tako_control::codex_session::read_turn_state(tid).and_then(|st| st.rate_limits)
        {
            out.insert(*pane, rl);
        }
    }
    out
}

/// ペイン 1 つぶんの自動復帰の追跡状態（1 エピソード = 上限で止まってから復帰するまで）
#[derive(Debug, Clone)]
pub(crate) struct LimitResumeTracker {
    /// このエピソードで最初に上限停止を観測した時刻（unix 秒）。
    /// GUI の再起動・追跡の作り直しをまたいで**告知を最初に見た時刻**を引き継ぐ
    /// （ペインの記憶 `Pane::limit_seen`。#1710）
    pub(crate) first_seen: i64,
    /// この GUI がこのエピソードの追跡を（再）開始した時刻（unix 秒。#1710）。
    /// 追跡を始めた時点でもう解けていた上限は、ここ + 安全マージンで再開する
    pub(crate) tracked_since: i64,
    /// エピソード開始時に解決したリセット時刻（unix 秒）。告知を最初に見た時刻から解く（#1710）。
    /// **途中で更新しない**（画面に残った古いメッセージで復帰予定が後ろへずれないように）。
    /// 例外は構造化ソース（codex の rollout / tako mod）の時刻が後から届いたとき（#1710）
    pub(crate) reset_at: Option<i64>,
    /// `reset_at` が構造化ソースの時刻か（#1710。画面から解いた値は後から届いた構造化ソースの
    /// 時刻で置き換える = GUI の再起動直後は mod の報告がまだ届いていない）
    reset_from_hint: bool,
    /// 停止の型（ダイアログ / idle）
    pub(crate) kind: LimitStopKind,
    /// 検知の根拠になった画面上の 1 行
    pub(crate) message: String,
    /// 直近の画面指紋と、それが変わらなくなった時刻
    fingerprint: u64,
    pub(crate) stable_since: Option<i64>,
    /// このエピソードでの試行回数と直近の試行時刻
    pub(crate) attempts: u32,
    pub(crate) last_attempt: Option<i64>,
    /// バックグラウンドの復帰動作が走っている（二重起動を防ぐ）
    pub(crate) in_flight: bool,
    /// 直近の判断・結果（`tako limit-resume` の state に出す）
    pub(crate) last_outcome: Option<String>,
    /// 告知が画面から消えたのを見た時刻（#2928）。消えても進んだ印が無ければエピソードを捨てない
    pub(crate) notice_lost_since: Option<i64>,
    /// 再開予定の後の見送りを最後に記録した理由と時刻（#2928。同じ理由を毎 tick 書かない）
    logged_hold: Option<(HoldReason, i64)>,
    /// 追跡を作った時刻（#2928。この後に届いた送達 = 人や master が送った = 進んだ印）
    created: std::time::Instant,
    /// 直近の自分の試行の後に中断の案内（生成中）を見たか（#2928。告知が元から消えていた
    /// エピソードは、送っただけ・届いただけでは戻ったと読まず、これを見てから閉じる）
    worked_since_attempt: bool,
    /// 直近の自分の試行の単調時刻（#2928。送達の決着がこの試行のものかを比べる）
    attempt_instant: Option<std::time::Instant>,
    /// 「試行が戻さなかった」を記録した試行の番号（#2928。1 試行に 1 行）
    unresumed_noted: u32,
}

/// バックグラウンドで実行する復帰動作（UI スレッドでは組み立てるだけ）
pub(crate) struct LimitResumeJob {
    pub(crate) pane: PaneId,
    pub(crate) worker_id: String,
    /// tako-app が保持しているペインへの手（#1200）。**UI スレッドで取り出しておく**
    /// （`TerminalSession` はスレッドを越えられないが、この手は越えられる）。
    /// 器が入力送出を持たない環境（psmux = Windows）ではこれが唯一の送り口
    pub(crate) access: Option<tako_core::PaneAccess>,
    /// 器越しの手（GUI が保持していないペイン。`access` が無いときの経路）
    pub(crate) backend_session: Option<String>,
}

/// 監査ログの action 名（#749 の `ctx_handoff_nudge` と同じ場所・同じ形式）
const AUDIT_ACTION: &str = "limit_autoresume";

impl TakoApp {
    /// 自動復帰の対象（有効なペイン）。2 秒 tick の段と、背景で画面を採る計画
    /// （#2647 の `tick_screens::plan`）が同じ 1 実装を引く。
    /// #1945: 退避中のペインも対象（一括で ON にした退避中の master が上限で止まったら
    /// 戻す。端末を持たない退避中 = 再起動後まだ表へ出していないペインは段の中で飛ばす）
    pub(crate) fn limit_resume_targets(&self) -> Vec<PaneId> {
        if tako_core::limit_resume_all::legacy() {
            self.workspace
                .tabs()
                .iter()
                .flat_map(|tab| tab.tree().panes())
                .filter(|p| p.limit_autoresume())
                .map(|p| p.id())
                .collect()
        } else {
            self.workspace
                .all_panes()
                .into_iter()
                .filter(|p| p.limit_autoresume())
                .map(|p| p.id())
                .collect()
        }
    }

    /// 自動復帰の駆動（2 秒 tick から呼ぶ）。
    /// 戻り値はバックグラウンドで実行すべきダイアログ応答ジョブ。
    /// 画面は `screens` から読む（#2647: 定期更新は背景で採った 1 枚を渡す = 画面の組み立てと
    /// 上限の判定を UI スレッドで行わない。定期更新の外は `TickScreens::Live` = その場で読む）
    pub(crate) fn drive_limit_autoresume(&mut self, screens: &TickScreens) -> Vec<LimitResumeJob> {
        // #2928: 見回りの生死を残す（有効なペインが無くても走ったことは残す = 状態照会で
        // 「`mode: auto` と出るのに動いていない」を読める）。止まっていた間（スリープ・UI の専有）は
        // 追跡中のエピソードがあるときだけ記録へ 1 行残す（後から「なぜ撃たなかったか」を追える）
        let legacy = limit_resume::legacy_2928();
        if patrol_stall_injected() {
            return Vec::new();
        }
        let patrol_now = limit_resume::now_unix();
        if let Some(gap) = self.limit_patrol.mark_run(patrol_now) {
            if !legacy {
                for (pane, t) in &self.limit_resume {
                    audit(
                        &worker_id_of(self, *pane),
                        *pane,
                        &format!(
                            "patrol gap: the 2-second patrol did not run for {gap}s \
                             (system sleep / UI stall); resume_at={}",
                            t.due_at()
                        ),
                    );
                }
            }
        }
        // 有効なペインの収集。既定 OFF なので通常運転ではここで終わる（NFR-8）
        let targets = self.limit_resume_targets();
        self.limit_patrol.enabled_panes = targets.len();
        if targets.is_empty() {
            if !self.limit_resume.is_empty() {
                self.limit_resume.clear();
            }
            if !self.limit_seen_absent.is_empty() {
                self.limit_seen_absent.clear();
            }
            return Vec::new();
        }
        // 無効化・消滅したペインの追跡は捨てる（ペイン ID 再利用での取り違え防止）
        self.limit_resume.retain(|id, _| targets.contains(id));
        self.limit_seen_absent.retain(|id, _| targets.contains(id));

        let now = limit_resume::now_unix();
        let tz = limit_resume::local_utc_offset();
        let seen_legacy = limit_resume::legacy_detected_base();
        let mod_now = std::time::Instant::now();
        let mod_legacy = tako_core::claude_mod::s2_legacy();
        let mut jobs = Vec::new();
        for pane in targets {
            let Some(session) = screens.source(&self.terminals, pane) else {
                continue;
            };
            let crate::tick_screens::LimitRead {
                lines,
                fingerprint,
                classified,
            } = session.limit_read();
            // #985: codex は rollout の `rate_limits.resets_at`（epoch）で解除時刻が
            // **書式にもタイムゾーンにも依存せず**分かる。画面の文言パースより確かなので
            // 読めていればそちらを採る。**停止の根拠は画面のまま**（#813 の安全条件）。
            // #1880: claude は tako mod の使用制限（アカウント単位で束ねた値。秒精度）
            let hint = self
                .codex_limits
                .get(&pane)
                .map(tako_control::limit_stop::LimitHint::from_codex)
                .or_else(|| {
                    if mod_legacy {
                        return None;
                    }
                    let limits = self.claude_mod.account_rate_limits(pane.as_u64(), mod_now);
                    (!limits.is_empty())
                        .then(|| tako_control::limit_stop::LimitHint::from_mod(&limits))
                });
            // #1710: 解除時刻は**告知を最初に見た時刻**から解く。記憶はペインの属性
            // （layout.json に載る）なので GUI の再起動・追跡の作り直しをまたぐ
            let seen = if seen_legacy {
                None
            } else {
                self.workspace
                    .pane_anywhere(pane)
                    .and_then(|p| p.limit_seen())
                    .cloned()
            };
            let observed = tako_control::limit_stop::observe_classified(
                &lines,
                classified,
                seen.as_ref(),
                now,
                tz,
                hint.as_ref(),
            );
            if !seen_legacy {
                // `session`（self.terminals の借用）が生きているのでフィールドを分けて渡す
                sync_limit_seen(
                    &mut self.workspace,
                    &mut self.limit_seen_absent,
                    pane,
                    seen.as_ref(),
                    observed.as_ref(),
                    now,
                );
            }
            // #2928: 進んでいる印（中断の案内 = 生成中・このペインへの送達が走っている / 届いた）。
            // 告知が画面から消えたエピソードを「解けた」と読んでよいかの材料
            let busy = tako_control::claude_tui::interrupt_hint_visible(&lines);
            let delivering = self.prompt_flows.iter().any(|f| f.pane == pane);
            let delivered_at = self
                .prompt_delivery_states
                .get(&pane)
                .filter(|(status, _)| status.state == tako_core::prompt_delivery::State::Delivered)
                .map(|(_, at)| *at);
            let obs = PaneObs {
                observed: observed.as_ref(),
                fingerprint,
                busy,
                delivering,
                delivered_at,
            };
            // 入力欄の問い（Some(下書きか) / None = 入力欄が見えない）。ダイアログ中は入力欄自体が
            // 無いので問わない。告知が消えたエピソードは動く直前にだけ問う（その場の読みを毎 tick しない）
            let mut input = || session.analyze_input().map(|s| s.style.is_user_draft());
            let step = step_pane(&mut self.limit_resume, pane, now, &obs, &mut input, legacy);
            if !step.audits.is_empty() {
                let worker_id = worker_id_of(self, pane);
                for line in &step.audits {
                    audit(&worker_id, pane, line);
                }
            }
            let Some(action) = step.action else {
                continue;
            };
            let worker_id = worker_id_of(self, pane);
            match action {
                ResumeAction::Nudge => {
                    let prompt = limit_resume::nudge_prompt();
                    self.queue_prompt_flow(pane, prompt);
                    let tracker = self.limit_resume.get_mut(&pane).expect("直前に挿入済み");
                    tracker.note_attempt(now, "nudge queued");
                    audit(
                        &worker_id,
                        pane,
                        &format!(
                            "nudge queued (attempt {}, reset_at={})",
                            tracker.attempts,
                            reset_display(tracker.reset_at)
                        ),
                    );
                }
                ResumeAction::RespondDialog => {
                    // ダイアログへの応答はキー送出（数百 ms のスリープ込み）なので
                    // バックグラウンドへ回す。到達手段が無ければ触らずに記録だけ残す。
                    // #1200: **in-process を先に見る**（器が入力送出を持たない環境では
                    // 器越しの手が無いので、ここで諦めると Windows で一生応答できない）
                    let access = SessionHost::session(self, pane).map(|s| s.access());
                    let backend_session = TmuxHost::backend_session(self, pane);
                    if access.is_none() && backend_session.is_none() {
                        let tracker = self.limit_resume.get_mut(&pane).expect("直前に挿入済み");
                        tracker.note_attempt(now, "no route (cannot respond)");
                        audit(
                            &worker_id,
                            pane,
                            "skipped: ペインへ届く手が無く、ダイアログへ応答できない",
                        );
                        continue;
                    }
                    let tracker = self.limit_resume.get_mut(&pane).expect("直前に挿入済み");
                    tracker.note_attempt(now, "responding to limit dialog");
                    tracker.in_flight = true;
                    audit(
                        &worker_id,
                        pane,
                        &format!(
                            "responding to limit dialog (attempt {}, reset_at={})",
                            tracker.attempts,
                            reset_display(tracker.reset_at)
                        ),
                    );
                    jobs.push(LimitResumeJob {
                        pane,
                        worker_id,
                        access,
                        backend_session,
                    });
                }
            }
        }
        jobs
    }

    /// ペインで手起動のエージェント CLI が動いていると検出済みか（#1945）。
    /// 材料は会話の検出（claude = `claude agents --json` / codex・agy = プロセス表。
    /// #1076 / #1238 の保持規則つき）で、ここは引くだけ = 新しい走査を増やさない
    pub(crate) fn limit_resume_agent_detected(&self, pane: PaneId) -> bool {
        self.claude_resume_sessions.get(pane).is_some()
            || self.agent_resume_sessions.get(pane).is_some()
    }

    /// 検出済みのペインの集合（`limit_resume_all` の判断へ渡す。workspace を可変で
    /// 借りる前に作っておく）
    fn limit_resume_detected(&self) -> std::collections::HashSet<PaneId> {
        self.workspace
            .all_panes()
            .into_iter()
            .map(|p| p.id())
            .filter(|id| self.limit_resume_agent_detected(*id))
            .collect()
    }

    /// 全体の既定（#1945）を書き換えて settings.json へ残す。一括ボタン・CLI・MCP の
    /// どれも dispatch（`limit_resume_bulk`）からここへ来る
    pub(crate) fn set_limit_resume_all(&mut self, enabled: bool) {
        self.limit_resume_all = enabled;
        if std::env::var_os("TAKO_SELF_TEST").is_none() {
            let mut settings = tako_control::settings::load();
            settings.limit_resume_all = enabled;
            if let Err(e) = tako_control::settings::save(&settings) {
                // 次の起動で既定が戻ってしまうので黙らない（GUI の stderr は誰も読めない = #1399）
                self.notify_ui_op_failed(
                    crate::sidebar::NoticeArea::StatusBar,
                    crate::sidebar::NoticeArm::Issue1945,
                    crate::ui_text::pane_menu::limit_resume_all_save(),
                    None,
                    &e.to_string(),
                );
            }
        }
    }

    /// ステータスバーの一括ボタンの集計を数え直す。変わったら true（呼び出し側が再描画する）。
    ///
    /// 呼ぶのは 2 秒 tick と切り替えの直後だけ（**描画のたびには数えない**）
    pub(crate) fn refresh_limit_resume_summary(&mut self) -> bool {
        let detected = self.limit_resume_detected();
        let next =
            tako_core::limit_resume_all::summarize(&self.workspace, self.limit_resume_all, |id| {
                detected.contains(&id)
            });
        if next == self.limit_resume_summary {
            return false;
        }
        self.limit_resume_summary = next;
        true
    }

    /// 以後にエージェントになったペインへ全体の既定を当てる（#1945）。
    /// 会話の検出が更新された直後に呼ぶ（手起動の claude / codex はここでしか分からない）。
    /// 値を変えたら layout.json の保存が要るので true を返す
    pub(crate) fn adopt_limit_resume_default(&mut self) -> bool {
        if tako_core::limit_resume_all::legacy() || !self.limit_resume_all {
            return false;
        }
        let detected = self.limit_resume_detected();
        let adopted = tako_core::limit_resume_all::adopt_default(
            &mut self.workspace,
            self.limit_resume_all,
            |id| detected.contains(&id),
        );
        for pane in &adopted {
            tako_control::diag::persist_log(&format!(
                "[limit-autoresume] pane={} enabled=true 発生源 all:detected",
                pane.as_u64()
            ));
        }
        !adopted.is_empty()
    }

    /// 復元したエージェントのペインを「決定済み」にする（#1945）。
    /// 保存されていた値は人の選択なので、再起動で全体の既定へ戻さない
    pub(crate) fn mark_restored_limit_resume_decided(&mut self) {
        let detected = self.limit_resume_detected();
        tako_core::limit_resume_all::mark_restored_agents_decided(&mut self.workspace, |id| {
            detected.contains(&id)
        });
    }

    /// ステータスバーの一括ボタン（#1945）。押した向きは集計が決め
    /// （全部 ON なら OFF、それ以外は ON）、CLI / MCP と同じ dispatch を通る
    pub(crate) fn toggle_limit_resume_all(&mut self) {
        self.refresh_limit_resume_summary();
        let next = self.limit_resume_summary.next_enabled();
        if let Err(e) = tako_control::dispatch(
            self,
            tako_control::protocol::Request::LimitResume {
                pane: None,
                enabled: Some(next),
                all: Some(true),
                network: None,
            },
            tako_core::PaneOrigin::User,
        ) {
            // 押した操作の失敗は通知欄へ（#1399 の「弾いたら黙って捨てない」）
            self.notify_ui_dispatch_failed(
                crate::sidebar::NoticeArea::StatusBar,
                crate::sidebar::NoticeArm::Issue1945,
                crate::ui_text::pane_menu::limit_resume_all_toggle_op(next),
                None,
                &e,
            );
        }
        // 属性は layout.json へ載るので、ここで保存して再起動に備える
        self.save_layout();
        self.refresh_limit_resume_summary();
    }

    /// バックグラウンドのダイアログ応答が終わったときの後始末（結果の記録）
    pub(crate) fn apply_limit_resume_result(&mut self, pane: PaneId, outcome: String) {
        if let Some(tracker) = self.limit_resume.get_mut(&pane) {
            tracker.in_flight = false;
            tracker.last_outcome = Some(outcome);
        }
    }

    /// `tako limit-resume` / `read` / `worker_status` に載せる実行状態（#813）
    pub(crate) fn limit_resume_state_json(&self, pane: PaneId) -> Option<serde_json::Value> {
        let t = self.limit_resume.get(&pane)?;
        Some(serde_json::json!({
            "stopped_by_limit": true,
            "kind": t.kind.as_str(),
            "message": t.message,
            "detected_at": t.first_seen,
            "reset_at": t.reset_at,
            "resume_at": t.due_at(),
            "attempts": t.attempts,
            "max_attempts": limit_resume::MAX_ATTEMPTS,
            "last_attempt": t.last_attempt,
            "in_flight": t.in_flight,
            "last_outcome": t.last_outcome,
            // #2928: 告知が画面から消えても進んだ印が無ければエピソードを保つ（いつ消えたか）
            "notice_on_screen": t.notice_lost_since.is_none(),
            "notice_lost_since": t.notice_lost_since,
        }))
    }

    /// 見回りの生死と、再開予定を過ぎても 1 回も試していないペイン（#2928）。
    /// `tako orchestrator supervisor status` と `tako limit-resume` の応答に載る
    pub(crate) fn limit_resume_patrol_json(&self) -> serde_json::Value {
        patrol_json(
            &self.limit_patrol,
            &self.limit_resume,
            limit_resume::now_unix(),
        )
    }
}

impl LimitResumeTracker {
    fn new(observed: &ObservedLimit, now: i64, fingerprint: u64) -> Self {
        let stop = &observed.stop;
        Self {
            // #1710: 告知を最初に見た時刻（記憶が無ければ now = これまでどおり）
            first_seen: observed.seen.detected_at,
            tracked_since: now,
            reset_at: stop.reset_at,
            reset_from_hint: observed.reset_from_hint,
            kind: stop.kind,
            message: stop.message.clone(),
            fingerprint,
            stable_since: Some(now),
            attempts: 0,
            last_attempt: None,
            in_flight: false,
            last_outcome: None,
            notice_lost_since: None,
            logged_hold: None,
            created: std::time::Instant::now(),
            worked_since_attempt: false,
            attempt_instant: None,
            unresumed_noted: 0,
        }
    }

    /// 新しい観測を取り込む。`reset_at` はエピソード中に**動かさない**
    /// （画面に残った古い上限メッセージで復帰予定が後ろへずれるのを防ぐ）。
    /// ただし最初に解決できていなかった場合だけは、後から読めたものを採る。
    /// 画面から解いた値は、後から届いた構造化ソースの時刻で置き換える（#1710。
    /// GUI の再起動直後の数 tick は mod の報告がまだ無く、画面の値で追跡が始まる）
    fn observe(&mut self, observed: &ObservedLimit, now: i64, fingerprint: u64) {
        let stop = &observed.stop;
        self.kind = stop.kind;
        self.message = stop.message.clone();
        if self.reset_at.is_none() {
            self.reset_at = stop.reset_at;
            self.reset_from_hint = observed.reset_from_hint;
        } else if observed.reset_from_hint
            && !self.reset_from_hint
            && !limit_resume::legacy_detected_base()
        {
            self.reset_at = stop.reset_at;
            self.reset_from_hint = true;
        }
        self.note_fingerprint(now, fingerprint);
    }

    /// 画面の指紋を取り込む（変わったら静止し始めた時刻を「いま」へ戻す）
    fn note_fingerprint(&mut self, now: i64, fingerprint: u64) {
        if fingerprint == self.fingerprint {
            if self.stable_since.is_none() {
                self.stable_since = Some(now);
            }
        } else {
            self.fingerprint = fingerprint;
            self.stable_since = Some(now);
        }
    }

    /// 再開予定を過ぎた後の見送りを記録へ残す 1 行（#2928）。残さないなら None。
    ///
    /// 理由が変わったとき・同じ理由が [`HOLD_RECORD_REPEAT_SECS`] 続いたときだけ書く
    /// （毎 tick は書かない）。試行上限は 1 度だけ
    fn hold_record(&mut self, decision: ResumeDecision, now: i64) -> Option<String> {
        let ResumeDecision::Hold {
            reason,
            remaining_secs,
        } = decision
        else {
            return None;
        };
        let due = self.due_at();
        if now < due || !reason.worth_recording() {
            return None;
        }
        // 諦めは最後の試行が効くのを待ってから残す（送った直後に書くと、その後に戻ったとき
        // 「諦めた → 戻った」の順に並ぶ。告知が消えていた型では最後の試行の理由の行の後になる）
        if reason == HoldReason::AttemptsExhausted
            && self
                .last_attempt
                .is_some_and(|at| now - at < UNRESUMED_RECORD_AFTER_SECS)
        {
            return None;
        }
        let changed = self.logged_hold.map(|(r, _)| r) != Some(reason);
        let repeat = reason != HoldReason::AttemptsExhausted
            && self
                .logged_hold
                .is_some_and(|(r, at)| r == reason && now - at >= HOLD_RECORD_REPEAT_SECS);
        if !changed && !repeat {
            return None;
        }
        self.logged_hold = Some((reason, now));
        Some(match reason {
            HoldReason::AttemptsExhausted => format!(
                "gave up: {} attempt(s) did not bring the pane back (max {}); resume it by hand \
                 (resume_at={due})",
                self.attempts,
                limit_resume::MAX_ATTEMPTS
            ),
            _ => {
                let next = if remaining_secs > 0 {
                    format!(", next check in {remaining_secs}s")
                } else {
                    String::new()
                };
                format!(
                    "held after resume_at: reason={} (attempt {}/{}, {}s past resume_at={due}{next})",
                    reason.as_str(),
                    self.attempts,
                    limit_resume::MAX_ATTEMPTS,
                    now - due,
                )
            }
        })
    }

    /// 観測時刻を `secs` 秒さかのぼらせ、リセット時刻を差し替える。
    ///
    /// セルフテスト（項目 111）が「リセット時刻を過ぎた状態」を作るための注入口。
    /// #749 が `HandoffNudgeTracker::new(old)` で猶予をさかのぼらせるのと同じ流儀で、
    /// **判断そのもの（`tako_core::limit_resume::decide`）には手を入れない**。
    /// 製品コードからは呼ばれないので release の挙動は変わらない
    pub(crate) fn backdate_for_test(&mut self, secs: i64, reset_at: Option<i64>) {
        self.first_seen -= secs;
        // #1710: 追跡の開始もさかのぼらせる（リセット済みの上限は追跡開始 + マージンで動く）
        self.tracked_since -= secs;
        self.stable_since = self.stable_since.map(|t| t - secs);
        self.reset_at = reset_at;
    }

    fn note_attempt(&mut self, now: i64, outcome: &str) {
        self.attempts += 1;
        self.last_attempt = Some(now);
        self.last_outcome = Some(outcome.to_string());
        self.worked_since_attempt = false;
        self.attempt_instant = Some(std::time::Instant::now());
    }

    fn note_hold(&mut self, decision: ResumeDecision) {
        if let ResumeDecision::Hold {
            reason,
            remaining_secs,
        } = decision
        {
            // 待ちの理由は状態照会で見えれば十分（毎 tick 監査ログへ書かない）
            self.last_outcome = Some(match reason {
                HoldReason::WaitingForReset | HoldReason::RetryBackoff => {
                    format!("{}: あと {remaining_secs} 秒", reason.as_str())
                }
                other => other.as_str().to_string(),
            });
        }
    }

    /// 判断に渡す停止情報。**リセット時刻は追跡状態のもの**（エピソード開始時に確定）で、
    /// 画面から毎 tick パースし直した値ではない
    pub(crate) fn effective_stop(&self) -> LimitStop {
        LimitStop {
            kind: self.kind,
            message: self.message.clone(),
            reset_at: self.reset_at,
        }
    }

    /// このエピソードで復帰を試みてよくなる時刻（unix 秒）。
    /// 追跡を始めた時点でもう解けていたら追跡の開始 + マージン（#1710）
    pub(crate) fn due_at(&self) -> i64 {
        limit_resume::resume_due(&self.effective_stop(), self.first_seen, self.tracked_since)
    }
}

/// 再開予定の後の同じ理由の見送りを、もう一度記録へ残すまでの間隔（#2928）
const HOLD_RECORD_REPEAT_SECS: i64 = limit_resume::RETRY_INTERVAL_SECS;

/// 試行から何秒たったら「この試行は戻さなかった」（告知が消えていた型）・試行の尽き（gave up）を
/// 残すか（#2928。送達の直後の 1 tick はまだ生成中が出ていないことがある。送り直しは
/// `RETRY_INTERVAL_SECS` の後なので、この秒数の後に動き出しても 2 回目は送らない）
const UNRESUMED_RECORD_AFTER_SECS: i64 = 30;

/// 見回りの間隔がこれ以上あいたら、追跡中のエピソードへ「止まっていた」と残す（#2928）
const PATROL_GAP_RECORD_SECS: i64 = 60;

/// 再開予定 + 静止の待ちの上限を過ぎても 1 回も試していないペインを「遅れ」と読むまでの秒数（#2928）
const OVERDUE_GRACE_SECS: i64 = limit_resume::UNSTABLE_TOLERANCE_SECS + 60;

/// 自動復帰の見回りの生死（#2928。TakoApp のフィールド型・揮発）
#[derive(Debug, Clone, Default)]
pub(crate) struct LimitPatrol {
    /// 最後に段が走った時刻（unix 秒。壁時計 = スリープの間も進む）
    pub(crate) last_run_at: Option<i64>,
    /// 最後に走ったときの有効なペインの数
    pub(crate) enabled_panes: usize,
}

impl LimitPatrol {
    /// 走ったことを残す。前回から [`PATROL_GAP_RECORD_SECS`] 以上あいていたらその秒数を返す
    pub(crate) fn mark_run(&mut self, now: i64) -> Option<i64> {
        let gap = self
            .last_run_at
            .map(|prev| now - prev)
            .filter(|gap| *gap >= PATROL_GAP_RECORD_SECS);
        self.last_run_at = Some(now);
        gap
    }
}

/// 見回りの生死の応答（#2928。[`TakoApp::limit_resume_patrol_json`] の本体 = 単体テストが時刻を注入する）
pub(crate) fn patrol_json(
    patrol: &LimitPatrol,
    trackers: &LimitResumeTrackers,
    now: i64,
) -> serde_json::Value {
    let last = patrol.last_run_at;
    let mut overdue: Vec<(PaneId, i64, Option<String>)> = trackers
        .iter()
        .filter(|(_, t)| t.attempts == 0 && now >= t.due_at() + OVERDUE_GRACE_SECS)
        .map(|(p, t)| (*p, t.due_at(), t.last_outcome.clone()))
        .collect();
    overdue.sort_by_key(|(p, _, _)| *p);
    serde_json::json!({
        "alive": limit_resume::patrol_alive(last, now),
        "last_run_at": last,
        "seconds_since_last_run": last.map(|at| now - at),
        "stale_after_secs": limit_resume::PATROL_STALE_SECS,
        "enabled_panes": patrol.enabled_panes,
        "stopped_panes": trackers.len(),
        "overdue": overdue
            .into_iter()
            .map(|(p, due, outcome)| serde_json::json!({
                "pane": p.as_u64(),
                "resume_at": due,
                "overdue_secs": now - due,
                "last_outcome": outcome,
            }))
            .collect::<Vec<_>>(),
    })
}

/// 見回りが止まっている状態を作る注入（#2928。検証プロセスの中だけ = 本番の GUI では効かない）
fn patrol_stall_injected() -> bool {
    tako_core::paths::is_verification_process()
        && std::env::var_os("TAKO_2928_INJECT_PATROL_STALL").is_some()
}

/// 1 ペインの 1 tick の材料（UI スレッドで集めたもの。I/O を含まない）
pub(crate) struct PaneObs<'a> {
    /// 画面が上限の停止を示しているか（告知が見えなければ None）
    pub(crate) observed: Option<&'a ObservedLimit>,
    /// 画面の指紋
    pub(crate) fingerprint: u64,
    /// 生成中の強いシグナル（中断の案内）が出ているか
    pub(crate) busy: bool,
    /// このペインへの送達フローが走っているか
    pub(crate) delivering: bool,
    /// このペインへの送達が直近で「届いた」と決着した時刻
    pub(crate) delivered_at: Option<std::time::Instant>,
}

/// 1 ペインの 1 tick の結論
#[derive(Debug, Default)]
pub(crate) struct PaneStep {
    /// 行う復帰動作（呼び手が実行して `note_attempt` する）
    pub(crate) action: Option<ResumeAction>,
    /// 監査記録（`supervisor.log`）へ書く行
    pub(crate) audits: Vec<String>,
}

/// 1 ペインの 1 tick を進める（#2928 で駆動から切り出した。2 秒 tick と単体テストが同じ 1 実装を通る）。
///
/// `input` は入力欄の問い（`Some(人の下書きか)` / `None` = 入力欄が見えない）。告知が見えている
/// idle 型では毎 tick（背景で採った 1 枚から）、告知が消えたエピソードでは動く直前にだけ問う。
///
/// `legacy`（`TAKO_2928_LEGACY=1`）は修正前: 告知が見えない tick でエピソードを捨て
/// （試行が 0 回なら記録なし）、静止を上限なく待ち、見送りを記録しない
pub(crate) fn step_pane(
    trackers: &mut LimitResumeTrackers,
    pane: PaneId,
    now: i64,
    obs: &PaneObs,
    input: &mut dyn FnMut() -> Option<bool>,
    legacy: bool,
) -> PaneStep {
    let Some(observed) = obs.observed else {
        return step_notice_absent(trackers, pane, now, obs, input, legacy);
    };
    // 入力欄に人間の下書きがあるか。ダイアログ中は入力欄自体が無いので見ない
    let user_draft = matches!(observed.stop.kind, LimitStopKind::Idle) && input().unwrap_or(false);
    let tracker = trackers
        .entry(pane)
        .or_insert_with(|| LimitResumeTracker::new(observed, now, obs.fingerprint));
    tracker.observe(observed, now, obs.fingerprint);
    if !legacy {
        tracker.notice_lost_since = None;
    }
    if tracker.in_flight {
        return PaneStep::default(); // バックグラウンドの応答が走っている
    }
    // 判断に渡すのは**追跡状態**（エピソード開始時に確定したリセット時刻）で、
    // 毎 tick パースし直した `stop` ではない。画面には古い上限メッセージが
    // 残るので、都度パースを渡すと復帰予定が後ろへずれ続ける
    let effective = tracker.effective_stop();
    let decision = limit_resume::decide_in(
        &ResumeInput {
            enabled: true,
            stop: Some(&effective),
            now,
            first_seen: tracker.first_seen,
            tracked_since: tracker.tracked_since,
            stable_since: tracker.stable_since,
            attempts: tracker.attempts,
            last_attempt: tracker.last_attempt,
            user_draft,
            agent_busy: obs.busy,
        },
        legacy,
    );
    settle(tracker, decision, now, legacy)
}

/// 判断を結論へ（見送りなら状態照会の `last_outcome` と、再開予定の後なら記録の 1 行）
fn settle(
    tracker: &mut LimitResumeTracker,
    decision: ResumeDecision,
    now: i64,
    legacy: bool,
) -> PaneStep {
    if let Some(action) = decision.action() {
        return PaneStep {
            action: Some(action),
            audits: Vec::new(),
        };
    }
    tracker.note_hold(decision);
    let audits = if legacy {
        Vec::new()
    } else {
        tracker.hold_record(decision, now).into_iter().collect()
    };
    PaneStep {
        action: None,
        audits,
    }
}

/// 告知が画面に見えない tick（#2928）。
///
/// 修正前は「上限ではなくなった = エピソード終了」として追跡を捨てていた（試行が 0 回なら
/// 記録も残さない）。claude 2.1.323 以降は上限に達してもターンを**普通に締めて**終わり
/// （transcript に API エラーが残らない）、上限の告知は画面の表示にしか出ない。告知が
/// 描き直し・スクロール・表示の入れ替わりで見えなくなると、リセットを過ぎても誰も再開せず、
/// なぜ撃たなかったかも残らなかった（11/16 の 4 ペインが 01:10〜12:00 止まった型）。
///
/// ここでは**進んだ印**（中断の案内 = 生成中・このペインへの送達）が見えたときだけ
/// エピソードを閉じ、見えなければ追跡を保って再開予定に継続のナッジを送る
/// （ダイアログは画面に無いのでナッジ。送る直前に入力欄が見えることと下書きが無いことを確かめる）。
/// 試行の後も、自分の送達が終わるまでに生成中が見えなければ（送達の失敗・届いたのに入力欄で
/// 止まったまま）閉じずに理由を 1 行残し、間隔を空けて `max_attempts` まで送り直す
fn step_notice_absent(
    trackers: &mut LimitResumeTrackers,
    pane: PaneId,
    now: i64,
    obs: &PaneObs,
    input: &mut dyn FnMut() -> Option<bool>,
    legacy: bool,
) -> PaneStep {
    let mut step = PaneStep::default();
    let Some(tracker) = trackers.get_mut(&pane) else {
        return step;
    };
    // 告知が元から消えていたエピソードの試行の後（11/16 の型①）。告知が見えないのは試行の前から
    // なので「上限を抜けた」印にならない。自分の試行の後に中断の案内（生成中）を見たときだけ閉じ、
    // 送っただけ・届いただけ（入力欄で止まったまま）なら間隔を空けて送り直す（`max_attempts` まで）。
    // 生成中は送達の途中にも出るので、送達を待つ前に拾っておく
    let lost_episode = !legacy && tracker.attempts > 0 && tracker.notice_lost_since.is_some();
    if lost_episode && obs.busy {
        tracker.worked_since_attempt = true;
    }
    // 自分の試行の後: 送達・応答が走っている間は待つ（#2928 前は走っていても閉じていた）
    if tracker.attempts > 0 && !legacy && (obs.delivering || tracker.in_flight) {
        return step;
    }
    if legacy || (tracker.attempts > 0 && !lost_episode) {
        // 告知が見えていた試行の後で告知が消えた = 上限ではなくなった = エピソード終了。
        // 次に止まったら 1 からやり直す
        let prev = trackers.remove(&pane).expect("直前に引けた");
        if prev.attempts > 0 {
            step.audits.push(format!(
                "recovered: pane left the usage limit state after {} attempt(s)",
                prev.attempts
            ));
        }
        return step;
    }
    if lost_episode {
        if tracker.worked_since_attempt {
            let prev = trackers.remove(&pane).expect("直前に引けた");
            step.audits.push(format!(
                "recovered: the agent started working after {} attempt(s) (resume_at={})",
                prev.attempts,
                prev.due_at()
            ));
            return step;
        }
        if let Some(line) = unresumed_record(tracker, obs, now) {
            step.audits.push(line);
        }
        return step_notice_lost(tracker, now, obs, input, step);
    }
    let progressed = if obs.busy {
        Some("the agent is working again (interrupt hint on screen)")
    } else if obs.delivering || obs.delivered_at.is_some_and(|at| at > tracker.created) {
        Some("a prompt was sent to the pane")
    } else {
        None
    };
    if let Some(why) = progressed {
        let prev = trackers.remove(&pane).expect("直前に引けた");
        step.audits.push(format!(
            "ended without an attempt: the limit notice left the screen and {why} (resume_at={})",
            prev.due_at()
        ));
        return step;
    }
    if tracker.notice_lost_since.is_none() {
        tracker.notice_lost_since = Some(now);
        step.audits.push(format!(
            "notice left the screen with no sign of work; keeping the episode \
             (kind={}, resume_at={})",
            tracker.kind.as_str(),
            tracker.due_at()
        ));
    }
    step_notice_lost(tracker, now, obs, input, step)
}

/// 告知が消えたまま保っているエピソードの判断（#2928）。上限のダイアログは画面にもう無いので
/// 入力欄へナッジを送る型に寄せ、動く直前にだけ入力欄を問う
fn step_notice_lost(
    tracker: &mut LimitResumeTracker,
    now: i64,
    obs: &PaneObs,
    input: &mut dyn FnMut() -> Option<bool>,
    mut step: PaneStep,
) -> PaneStep {
    tracker.kind = LimitStopKind::Idle;
    tracker.note_fingerprint(now, obs.fingerprint);
    let effective = tracker.effective_stop();
    let mut decision = limit_resume::decide_in(
        &ResumeInput {
            enabled: true,
            stop: Some(&effective),
            now,
            first_seen: tracker.first_seen,
            tracked_since: tracker.tracked_since,
            stable_since: tracker.stable_since,
            attempts: tracker.attempts,
            last_attempt: tracker.last_attempt,
            user_draft: false,
            agent_busy: obs.busy,
        },
        false,
    );
    // 動く直前にだけ入力欄を問う（その場の読みを毎 tick しない）
    if decision.action().is_some() {
        let held = |reason| ResumeDecision::Hold {
            reason,
            remaining_secs: 0,
        };
        match input() {
            None => decision = held(HoldReason::NoInputBox),
            Some(true) => decision = held(HoldReason::UserDraft),
            Some(false) => {}
        }
    }
    let mut settled = settle(tracker, decision, now, false);
    step.audits.append(&mut settled.audits);
    step.action = settled.action;
    step
}

/// 告知が消えていたエピソードで、自分の試行の送達が終わり試行から [`UNRESUMED_RECORD_AFTER_SECS`]
/// たっても生成中が見えなかったときの 1 行（#2928）。1 試行に 1 度だけ。送達が `Delivered` で
/// 決着したか（届いたのに動かない）と、決着を確かめられなかったか（送達の失敗・未確認）を分けて残す
fn unresumed_record(tracker: &mut LimitResumeTracker, obs: &PaneObs, now: i64) -> Option<String> {
    let since = now - tracker.last_attempt.unwrap_or(now);
    if tracker.unresumed_noted >= tracker.attempts || since < UNRESUMED_RECORD_AFTER_SECS {
        return None;
    }
    tracker.unresumed_noted = tracker.attempts;
    let delivered = obs
        .delivered_at
        .zip(tracker.attempt_instant)
        .is_some_and(|(at, attempt)| at >= attempt);
    let how = if delivered {
        "was delivered but the agent did not start working"
    } else {
        "was not confirmed as delivered"
    };
    let next = if tracker.attempts < limit_resume::MAX_ATTEMPTS {
        format!(
            "next attempt in {}s",
            (limit_resume::RETRY_INTERVAL_SECS - since).max(0)
        )
    } else {
        "no attempts left".to_string()
    };
    Some(format!(
        "attempt {}/{} did not bring the pane back: the nudge {how}; {next} (resume_at={})",
        tracker.attempts,
        limit_resume::MAX_ATTEMPTS,
        tracker.due_at()
    ))
}

/// バックグラウンドで実行する本体（UI スレッドから呼ばないこと）。
///
/// 1. ダイアログの構造を**下見**する（`choice` 省略 = 送信しない）
/// 2. 安全な選択肢をラベルで選ぶ（無ければ何も送らずに諦める）
/// 3. そのラベルで応答する（送出経路・検証・persist.log の監査は `respond` と同じ）
pub(crate) fn run_limit_resume_job(job: &LimitResumeJob) -> String {
    let caller = Some("limit-autoresume");
    // #1200: 届き方は in-process（UI スレッドで取り出した手）を先に使う。
    // 器が入力送出を持たない環境（psmux = Windows）では器越しの手が存在しない
    let access: Box<dyn tako_control::reach::DialogAccess> = match &job.access {
        Some(access) => Box::new(tako_control::reach::LiveDialogAccess::new(access.clone())),
        None => {
            let hint = job.backend_session.as_deref().unwrap_or_default();
            match tako_control::reach::detached_session(hint) {
                Some((session, detached)) => Box::new(
                    tako_control::reach::DetachedDialogAccess::new(session, detached),
                ),
                None => {
                    let msg = format!(
                        "dialog probe failed: {}",
                        tako_control::reach::no_detached_access_note()
                    );
                    audit(&job.worker_id, job.pane, &msg);
                    return msg;
                }
            }
        }
    };
    let respond = |choice: Option<&str>| {
        tako_control::dispatch::respond_via(access.as_ref(), job.pane.as_u64(), choice, caller)
    };
    let probe = match respond(None) {
        Ok(v) => v,
        Err(e) => {
            let msg = format!("dialog probe failed: {e}");
            audit(&job.worker_id, job.pane, &msg);
            return msg;
        }
    };
    // 下見の時点で種別が usage_limit でなければ触らない（画面が入れ替わった）
    if probe.get("kind").and_then(|k| k.as_str()) != Some("usage_limit") {
        let msg = format!(
            "aborted: ダイアログが usage_limit ではなくなっている（kind={}）",
            probe
                .get("kind")
                .and_then(|k| k.as_str())
                .unwrap_or("unknown")
        );
        audit(&job.worker_id, job.pane, &msg);
        return msg;
    }
    let options: Vec<(Option<u32>, String)> = probe
        .get("options")
        .and_then(|o| o.as_array())
        .map(|a| {
            a.iter()
                .map(|o| {
                    (
                        o.get("number").and_then(|n| n.as_u64()).map(|n| n as u32),
                        o.get("label")
                            .and_then(|l| l.as_str())
                            .unwrap_or("")
                            .to_string(),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    let Some((_, label)) = limit_resume::safe_choice(&options) else {
        let msg = format!(
            "aborted: 安全に選べる選択肢が無い（{}）",
            options
                .iter()
                .map(|(_, l)| l.as_str())
                .collect::<Vec<_>>()
                .join(" / ")
        );
        audit(&job.worker_id, job.pane, &msg);
        return msg;
    };
    // 番号ではなくラベルで応答する（選択肢の並びが版で変わっても課金系を掴まない）
    match respond(Some(label)) {
        Ok(v) => {
            let resolved = v.get("resolved").and_then(|r| r.as_bool()).unwrap_or(false);
            let msg = format!("responded: 「{label}」 resolved={resolved}");
            audit(&job.worker_id, job.pane, &msg);
            msg
        }
        Err(e) => {
            let msg = format!("respond failed: {e}");
            audit(&job.worker_id, job.pane, &msg);
            msg
        }
    }
}

/// 告知の記憶（#1710）をペインへ書き戻す。規則は `limit_resume::step_seen` の 1 実装
/// （消えたまま 10 分続いたら捨てる）。書き換えはペインの属性なので、同じ tick の
/// `save_layout` が layout.json へ落とす
fn sync_limit_seen(
    workspace: &mut tako_core::Workspace,
    absent: &mut LimitSeenAbsence,
    pane: PaneId,
    current: Option<&limit_resume::LimitSeen>,
    observed: Option<&ObservedLimit>,
    now: i64,
) {
    let step = limit_resume::step_seen(
        current,
        observed.map(|o| &o.seen),
        absent.get(&pane).copied(),
        now,
    );
    match step.absent_since {
        Some(since) => {
            absent.insert(pane, since);
        }
        None => {
            absent.remove(&pane);
        }
    }
    if let Some(write) = step.write {
        if let Some(p) = workspace.pane_anywhere_mut(pane) {
            p.set_limit_seen(write);
        }
    }
}

/// 監査記録（`<data_dir>/supervisor.log`。#749 の ctx_handoff_nudge と同じ場所）
fn audit(worker_id: &str, pane: PaneId, detail: &str) {
    tako_control::orchestrator::supervisor::audit_log(
        worker_id,
        pane.as_u64(),
        AUDIT_ACTION,
        detail,
    );
}

/// 監査ログに出す識別子（role があればそれ、無ければペイン ID）
fn worker_id_of(app: &TakoApp, pane: PaneId) -> String {
    app.workspace
        .tabs()
        .iter()
        .flat_map(|t| t.tree().panes())
        .find(|p| p.id() == pane)
        .and_then(|p| p.role().map(str::to_string))
        .unwrap_or_else(|| format!("pane:{}", pane.as_u64()))
}

fn reset_display(reset_at: Option<i64>) -> String {
    reset_at.map(|v| v.to_string()).unwrap_or("unknown".into())
}

/// 追跡状態の入れ物（TakoApp のフィールド型）
pub(crate) type LimitResumeTrackers = HashMap<PaneId, LimitResumeTracker>;

/// 告知が画面から消えたのを最初に見た時刻（#1710。TakoApp のフィールド型）。
/// ペインの記憶を捨てるまでの猶予を数えるためだけの非永続の状態
pub(crate) type LimitSeenAbsence = HashMap<PaneId, i64>;

#[cfg(test)]
mod tests {
    use super::*;

    fn stop(kind: LimitStopKind, reset_at: Option<i64>) -> LimitStop {
        LimitStop {
            kind,
            message: "Your limit will reset at 3am.".into(),
            reset_at,
        }
    }

    /// 画面から解いた観測（告知を最初に見た時刻 = `detected_at`）
    fn seen_at(kind: LimitStopKind, reset_at: Option<i64>, detected_at: i64) -> ObservedLimit {
        ObservedLimit {
            stop: stop(kind, reset_at),
            seen: limit_resume::LimitSeen {
                notice: "0000000000000001".into(),
                detected_at,
            },
            reset_from_hint: false,
        }
    }

    /// 構造化ソース（tako mod / codex の rollout）の時刻つきの観測
    fn hinted(kind: LimitStopKind, reset_at: i64, detected_at: i64) -> ObservedLimit {
        ObservedLimit {
            reset_from_hint: true,
            ..seen_at(kind, Some(reset_at), detected_at)
        }
    }

    fn input(t: &LimitResumeTracker, stop: &LimitStop, now: i64) -> ResumeDecision {
        limit_resume::decide(&ResumeInput {
            enabled: true,
            stop: Some(stop),
            now,
            first_seen: t.first_seen,
            tracked_since: t.tracked_since,
            stable_since: t.stable_since,
            attempts: t.attempts,
            last_attempt: t.last_attempt,
            user_draft: false,
            agent_busy: false,
        })
    }

    #[test]
    fn issue813_リセット時刻はエピソード中に動かない() {
        let mut t = LimitResumeTracker::new(&seen_at(LimitStopKind::Idle, Some(1_000), 0), 0, 1);
        // 画面に別の（古い）時刻が出ても最初の解決を保つ
        t.observe(&seen_at(LimitStopKind::Idle, Some(90_000), 0), 10, 1);
        assert_eq!(t.reset_at, Some(1_000));
        // 最初に解決できていなければ後から読めたものを採る
        let mut t2 = LimitResumeTracker::new(&seen_at(LimitStopKind::Idle, None, 0), 0, 1);
        t2.observe(&seen_at(LimitStopKind::Idle, Some(1_000), 0), 10, 1);
        assert_eq!(t2.reset_at, Some(1_000));
    }

    /// 判断へ渡すのは追跡状態であって、毎 tick の再パースではない。
    /// これを取り違えると「画面に残った古い上限メッセージ」で復帰予定が
    /// 後ろへずれ続け、リセット時刻を過ぎても永遠に発動しない（実測で踏んだ）
    #[test]
    fn issue813_判断は追跡状態のリセット時刻を使う() {
        let mut t = LimitResumeTracker::new(&seen_at(LimitStopKind::Idle, Some(1_000), 0), 0, 1);
        // 画面からは「まだ先のリセット時刻」が読めても、
        t.observe(&seen_at(LimitStopKind::Idle, Some(90_000), 0), 10, 1);
        // 判断に渡す停止情報は最初に確定した値のまま
        assert_eq!(t.effective_stop().reset_at, Some(1_000));
        assert_eq!(t.due_at(), 1_000 + limit_resume::SAFETY_MARGIN_SECS);
        // 実際に発動できる（画面由来の 90_000 を使っていたら待ち続ける）
        let decision = input(&t, &t.effective_stop(), 2_000);
        assert_eq!(decision.action(), Some(ResumeAction::Nudge));
    }

    #[test]
    fn issue813_画面が変わると静止時刻がやり直しになる() {
        let s = seen_at(LimitStopKind::Dialog, Some(0), 100);
        let mut t = LimitResumeTracker::new(&s, 100, 1);
        assert_eq!(t.stable_since, Some(100));
        t.observe(&s, 110, 1);
        assert_eq!(t.stable_since, Some(100), "同じ画面なら静止時刻は動かない");
        t.observe(&s, 120, 2);
        assert_eq!(t.stable_since, Some(120), "画面が変わったらやり直し");
    }

    #[test]
    fn issue813_試行の記録が状態に残る() {
        let mut t = LimitResumeTracker::new(&seen_at(LimitStopKind::Idle, Some(1_000), 0), 0, 1);
        assert_eq!(t.attempts, 0);
        t.note_attempt(2_000, "nudge queued");
        assert_eq!(t.attempts, 1);
        assert_eq!(t.last_attempt, Some(2_000));
        assert_eq!(t.last_outcome.as_deref(), Some("nudge queued"));
        // 復帰予定はリセット時刻 + 安全マージン
        assert_eq!(t.due_at(), 1_000 + limit_resume::SAFETY_MARGIN_SECS);
    }

    #[test]
    fn issue813_待ちの理由は残り秒つきで状態に出る() {
        let mut t = LimitResumeTracker::new(&seen_at(LimitStopKind::Idle, Some(1_000), 0), 0, 1);
        t.note_hold(ResumeDecision::Hold {
            reason: HoldReason::WaitingForReset,
            remaining_secs: 42,
        });
        assert_eq!(
            t.last_outcome.as_deref(),
            Some("waiting_for_reset: あと 42 秒")
        );
        t.note_hold(ResumeDecision::Hold {
            reason: HoldReason::UserDraft,
            remaining_secs: 0,
        });
        assert_eq!(t.last_outcome.as_deref(), Some("user_draft"));
    }

    // --- #1710: 告知の検知時刻と追跡のやり直し ---

    /// 2026-09-25 07:00 JST（Issue の実例の解除時刻）
    const RESET: i64 = 1_790_287_200;
    /// 9/24 12:31 JST（上限に当たった = 告知を最初に見た）
    const DETECTED: i64 = RESET - (18 * 3600 + 29 * 60);
    /// 9/25 12:43 JST（GUI を再起動して追跡を作り直した）
    const RESTART: i64 = RESET + 5 * 3600 + 43 * 60;

    /// GUI の再起動で作り直した追跡は、告知の検知時刻（記憶）を引き継ぎ、
    /// リセット済みなら「作り直した時刻 + マージン」に再開する
    #[test]
    fn issue1710_作り直した追跡はリセット済みなら今からマージン後に動く() {
        // 記憶の時刻から解いた解除時刻 = 9/25 07:00（もう過ぎている）
        let t = LimitResumeTracker::new(
            &seen_at(LimitStopKind::Idle, Some(RESET), DETECTED),
            RESTART,
            1,
        );
        assert_eq!(t.first_seen, DETECTED, "告知の検知時刻を引き継ぐ");
        assert_eq!(t.tracked_since, RESTART);
        assert_eq!(
            t.due_at(),
            RESTART + limit_resume::SAFETY_MARGIN_SECS,
            "過去の解除時刻ではなく、作り直した時刻 + マージン"
        );
        // 画面の静止（10 秒）を待ってもまだマージンの中
        assert_eq!(
            input(&t, &t.effective_stop(), RESTART + limit_resume::STABLE_SECS),
            ResumeDecision::Hold {
                reason: HoldReason::WaitingForReset,
                remaining_secs: limit_resume::SAFETY_MARGIN_SECS - limit_resume::STABLE_SECS,
            }
        );
        // マージンを過ぎたら発動する（翌日まで待たない）
        assert_eq!(
            input(
                &t,
                &t.effective_stop(),
                RESTART + limit_resume::SAFETY_MARGIN_SECS
            )
            .action(),
            Some(ResumeAction::Nudge)
        );
    }

    /// GUI の再起動直後は mod の報告がまだ届いておらず、画面の値で追跡が始まる。
    /// 後から届いた構造化ソースの時刻（絶対時刻）は画面の値を置き換える
    #[test]
    fn issue1710_後から届いた構造化ソースの時刻は画面の値を置き換える() {
        // 記憶が無い（告知が GUI の停止中に出た）ので画面は「明日の 7 時」へ解ける
        let mut t = LimitResumeTracker::new(
            &seen_at(LimitStopKind::Idle, Some(RESET + 86_400), RESTART),
            RESTART,
            1,
        );
        assert_eq!(
            t.due_at(),
            RESET + 86_400 + limit_resume::SAFETY_MARGIN_SECS
        );
        // 15 秒後に mod の報告が届く（resets_at = 9/25 07:00 = もう過ぎている）
        t.observe(
            &hinted(LimitStopKind::Idle, RESET, RESTART),
            RESTART + 15,
            1,
        );
        assert_eq!(t.reset_at, Some(RESET), "構造化ソースの時刻を採る");
        assert_eq!(
            t.due_at(),
            RESTART + limit_resume::SAFETY_MARGIN_SECS,
            "リセット済みなので追跡の開始 + マージン"
        );
        // 一度採った構造化ソースの時刻は、画面の値で上書きしない
        t.observe(
            &seen_at(LimitStopKind::Idle, Some(RESET + 86_400), RESTART),
            RESTART + 17,
            1,
        );
        assert_eq!(t.reset_at, Some(RESET));
        // 構造化ソースどうしでも途中では動かさない（#813 の「エピソード中に動かない」）
        t.observe(
            &hinted(LimitStopKind::Idle, RESET + 3_600, RESTART),
            RESTART + 19,
            1,
        );
        assert_eq!(t.reset_at, Some(RESET));
    }

    /// 構造化ソースの時刻で始まった追跡は今までどおり（#985 / #1880 の回帰なし）
    #[test]
    fn issue1710_構造化ソースで始まった追跡は動かない() {
        let future = RESTART + 3_600;
        let mut t =
            LimitResumeTracker::new(&hinted(LimitStopKind::Idle, future, RESTART), RESTART, 1);
        t.observe(
            &seen_at(LimitStopKind::Idle, Some(RESET), RESTART),
            RESTART + 2,
            1,
        );
        assert_eq!(t.reset_at, Some(future));
        assert_eq!(t.due_at(), future + limit_resume::SAFETY_MARGIN_SECS);
    }

    /// セルフテスト（項目 111）の注入口は追跡の開始もさかのぼらせる。
    /// さかのぼらせないと「リセット済み」の状態でもマージンぶん待ってしまう
    #[test]
    fn issue1710_さかのぼりの注入口は追跡の開始も動かす() {
        let now = RESTART;
        let mut t = LimitResumeTracker::new(&seen_at(LimitStopKind::Idle, None, now), now, 1);
        t.backdate_for_test(3_600, Some(now - 600));
        assert_eq!(t.tracked_since, now - 3_600);
        assert!(
            t.due_at() <= now,
            "注入した状態で今すぐ動けない: due={} now={now}",
            t.due_at()
        );
    }

    // --- #2928: 2 秒 tick を模した時計で `step_pane` を回す ---

    /// 11/16 の型の時刻（検知 01:08 相当・リセットはその 52 分後 = 02:00 相当）
    const T0: i64 = 1_795_000_000;
    const RESET_2928: i64 = T0 + 52 * 60;
    const PANE_2928: u64 = 3624;

    /// 1 tick の画面（告知の観測・指紋・中断の案内）
    type Screen = (Option<ObservedLimit>, u64, bool);

    struct Sim {
        trackers: LimitResumeTrackers,
        /// 復帰動作を返した時刻
        acted: Vec<i64>,
        /// 記録（supervisor.log へ書く行）
        audits: Vec<(i64, String)>,
    }

    /// 1 tick の観測（画面 + このペインへの送達）
    struct Tick {
        observed: Option<ObservedLimit>,
        fingerprint: u64,
        busy: bool,
        delivering: bool,
        delivered_at: Option<std::time::Instant>,
    }

    /// `start..=end` を 2 秒ずつ回す（送達は無い）
    fn sim(
        legacy: bool,
        start: i64,
        end: i64,
        mut screen: impl FnMut(i64) -> Screen,
        input_answer: Option<bool>,
    ) -> Sim {
        sim_with(
            legacy,
            start,
            end,
            |now: i64, _: &[i64]| {
                let (observed, fingerprint, busy) = screen(now);
                Tick {
                    observed,
                    fingerprint,
                    busy,
                    delivering: false,
                    delivered_at: None,
                }
            },
            input_answer,
        )
    }

    /// `start..=end` を 2 秒ずつ回す。`tick` は時刻とそれまでに動いた時刻から、その tick の観測を返す。
    /// 動いたら呼び手と同じく `note_attempt` する
    fn sim_with(
        legacy: bool,
        start: i64,
        end: i64,
        mut tick: impl FnMut(i64, &[i64]) -> Tick,
        input_answer: Option<bool>,
    ) -> Sim {
        let pane = PaneId::from_raw(PANE_2928);
        let mut s = Sim {
            trackers: HashMap::new(),
            acted: Vec::new(),
            audits: Vec::new(),
        };
        let mut now = start;
        while now <= end {
            let t = tick(now, &s.acted);
            let obs = PaneObs {
                observed: t.observed.as_ref(),
                fingerprint: t.fingerprint,
                busy: t.busy,
                delivering: t.delivering,
                delivered_at: t.delivered_at,
            };
            let mut input = || input_answer;
            let step = step_pane(&mut s.trackers, pane, now, &obs, &mut input, legacy);
            s.audits.extend(step.audits.into_iter().map(|a| (now, a)));
            if step.action.is_some() {
                s.trackers
                    .get_mut(&pane)
                    .expect("動いたなら追跡がある")
                    .note_attempt(now, "nudge queued");
                s.acted.push(now);
            }
            now += 2;
        }
        s
    }

    fn notice() -> ObservedLimit {
        seen_at(LimitStopKind::Idle, Some(RESET_2928), T0)
    }

    fn due_2928() -> i64 {
        RESET_2928 + limit_resume::SAFETY_MARGIN_SECS
    }

    /// 送達フローが走る秒数（試行の tick から）
    const DELIVERY_SECS: i64 = 4;

    /// 11/16 の型①（告知は T0+20 分で消え、入力欄で待つ）に、試行ごとの送達と動き出しを重ねた観測。
    /// 送達フローは試行から [`DELIVERY_SECS`] 走る。`delivered` = `Delivered` で決着するか（しなければ、
    /// 決着した送達は追跡より前の古い 1 件だけ）。`works(n, secs)` = n 回目（1 始まり）の試行の
    /// secs 秒後に中断の案内（生成中）が出ているか
    fn type1(
        delivered: bool,
        works: impl Fn(usize, i64) -> bool,
    ) -> impl FnMut(i64, &[i64]) -> Tick {
        let vanish = T0 + 20 * 60;
        let before = std::time::Instant::now();
        let mut settled: Vec<std::time::Instant> = Vec::new();
        move |now: i64, acted: &[i64]| -> Tick {
            if now < vanish {
                return Tick {
                    observed: Some(notice()),
                    fingerprint: 1,
                    busy: false,
                    delivering: false,
                    delivered_at: None,
                };
            }
            let last = acted.last().copied();
            if last.is_some_and(|a| now >= a + DELIVERY_SECS) && settled.len() < acted.len() {
                settled.push(std::time::Instant::now());
            }
            let delivered_at = if delivered {
                settled.last().copied().or(Some(before))
            } else {
                Some(before)
            };
            Tick {
                observed: None,
                fingerprint: 2,
                busy: last.is_some_and(|a| works(acted.len(), now - a)),
                delivering: last.is_some_and(|a| now < a + DELIVERY_SECS),
                delivered_at,
            }
        }
    }

    /// 動いた時刻が `n` 回目（0 始まり）の試行の予定（再開予定 + 間隔 × n）の直後か
    fn acted_on_schedule(acted: &[i64]) -> bool {
        acted.iter().enumerate().all(|(n, at)| {
            let planned = due_2928() + limit_resume::RETRY_INTERVAL_SECS * n as i64;
            (planned..planned + 2).contains(at)
        })
    }

    /// 11/16 の型 ①: 上限の告知は検知の後しばらく見えていたが、再開予定より前に画面から消え、
    /// その後は入力欄で待ったまま何も起きない（claude 2.1.323 は上限でターンを普通に締める =
    /// 告知は表示にしか出ない）。修正前は告知が消えた tick で追跡を捨て（試行 0 回なので記録も無い）、
    /// 10 時間たっても 1 回も再開しない。修正後は再開予定でナッジを 1 回送り、消えたことも残る。
    /// ナッジが届いてエージェントが動き出したら、そこで閉じて 2 回目は送らない
    #[test]
    fn issue2928_告知が再開予定より前に消えても再開予定でナッジする() {
        let vanish = T0 + 20 * 60;
        let end = T0 + 11 * 3600;
        let works_after_first = |n: usize, secs: i64| n == 1 && (2..60).contains(&secs);
        let fixed = sim_with(false, T0, end, type1(true, works_after_first), Some(false));
        assert_eq!(
            fixed.acted.len(),
            1,
            "再開予定で 1 回だけ動く: {:?} / 記録 {:?}",
            fixed.acted,
            fixed.audits
        );
        let at = fixed.acted[0];
        assert!(
            (due_2928()..due_2928() + 2).contains(&at),
            "再開予定 {} の直後に動く: {at}",
            due_2928()
        );
        assert!(
            fixed
                .audits
                .iter()
                .any(|(t, a)| *t == vanish && a.contains("notice left the screen")),
            "告知が消えたことが記録に残る: {:?}",
            fixed.audits
        );
        assert!(
            fixed
                .audits
                .iter()
                .any(|(_, a)| a
                    .starts_with("recovered: the agent started working after 1 attempt(s)")),
            "動き出したら閉じたことが残る: {:?}",
            fixed.audits
        );
        assert!(fixed.trackers.is_empty(), "動き出したらエピソードを閉じる");
        let legacy = sim_with(true, T0, end, type1(true, works_after_first), Some(false));
        assert!(
            legacy.acted.is_empty(),
            "修正前（TAKO_2928_LEGACY）は 1 回も再開しない: {:?}",
            legacy.acted
        );
        assert!(legacy.audits.is_empty(), "修正前は記録も残らない");
        assert!(
            legacy.trackers.is_empty(),
            "修正前は追跡ごと消える = 12:00 の状態照会が空"
        );
    }

    /// 型①で、ナッジの送達が決着しない（失敗・未確認）場合も、届いたのに入力欄で止まったままの場合も、
    /// `recovered` で閉じずに試行ごとの理由を残し、間隔を空けて送り直して 3 回で諦めを 1 行残す
    #[test]
    fn issue2928_告知が消えた型で動き出さなければ送り直して3回で諦める() {
        let end = T0 + 11 * 3600;
        let max = limit_resume::MAX_ATTEMPTS;
        for (delivered, how) in [
            (false, "the nudge was not confirmed as delivered"),
            (
                true,
                "the nudge was delivered but the agent did not start working",
            ),
        ] {
            let s = sim_with(false, T0, end, type1(delivered, |_, _| false), Some(false));
            assert_eq!(
                s.acted.len() as u32,
                max,
                "送達の決着 {delivered}: {max} 回送る: {:?} / 記録 {:?}",
                s.acted,
                s.audits
            );
            assert!(
                acted_on_schedule(&s.acted),
                "送達の決着 {delivered}: 再開予定から間隔を空けて送る: {:?}",
                s.acted
            );
            for n in 1..=max {
                let head = format!("attempt {n}/{max} did not bring the pane back: {how}");
                assert_eq!(
                    s.audits
                        .iter()
                        .filter(|(_, a)| a.starts_with(&head))
                        .count(),
                    1,
                    "送達の決着 {delivered}: {n} 回目の理由が 1 行: {:?}",
                    s.audits
                );
            }
            assert!(
                !s.audits.iter().any(|(_, a)| a.starts_with("recovered")),
                "送達の決着 {delivered}: 戻ったと読まない: {:?}",
                s.audits
            );
            assert_eq!(
                s.audits
                    .iter()
                    .filter(|(_, a)| a.starts_with(&format!("gave up: {max} attempt(s)")))
                    .count(),
                1,
                "送達の決着 {delivered}: 諦めは 1 行: {:?}",
                s.audits
            );
            let pos = |prefix: &str| s.audits.iter().position(|(_, a)| a.starts_with(prefix));
            let last_reason = pos(&format!("attempt {max}/{max} did not bring the pane back"));
            let gave_up = pos("gave up:");
            assert!(
                last_reason.is_some() && gave_up > last_reason,
                "送達の決着 {delivered}: 諦めは最後の試行の理由の後: {:?}",
                s.audits
            );
            let t = s
                .trackers
                .get(&PaneId::from_raw(PANE_2928))
                .expect("諦めた後も追跡は残る（状態照会で見える）");
            assert_eq!(t.last_outcome.as_deref(), Some("attempts_exhausted"));
        }
    }

    /// 型①で、自分のナッジの後に生成中（中断の案内）が見えたら `recovered` で閉じ、次を送らない。
    /// 生成中が送達の途中にしか見えない短いターンも、1 回目は届かず 2 回目で動き出した場合も同じ
    #[test]
    fn issue2928_告知が消えた型で動き出したら閉じて送り直さない() {
        let end = T0 + 11 * 3600;
        type Case = (&'static str, bool, fn(usize, i64) -> bool, usize);
        let cases: [Case; 3] = [
            (
                "送達の後に動き出す",
                true,
                |n, secs| n == 1 && (6..60).contains(&secs),
                1,
            ),
            (
                "送達の途中だけ生成中が見える短いターン",
                true,
                |n, secs| n == 1 && secs == 2,
                1,
            ),
            (
                "1 回目は届かず 2 回目で動き出す",
                false,
                |n, secs| n == 2 && (2..60).contains(&secs),
                2,
            ),
        ];
        for (label, delivered, works, attempts) in cases {
            let s = sim_with(false, T0, end, type1(delivered, works), Some(false));
            assert_eq!(
                s.acted.len(),
                attempts,
                "{label}: {attempts} 回で止める: {:?} / 記録 {:?}",
                s.acted,
                s.audits
            );
            assert!(acted_on_schedule(&s.acted), "{label}: {:?}", s.acted);
            let recovered =
                format!("recovered: the agent started working after {attempts} attempt(s)");
            assert_eq!(
                s.audits
                    .iter()
                    .filter(|(_, a)| a.starts_with(&recovered))
                    .count(),
                1,
                "{label}: 閉じた記録が 1 行: {:?}",
                s.audits
            );
            assert_eq!(
                s.audits
                    .iter()
                    .filter(|(_, a)| a.contains("did not bring the pane back"))
                    .count(),
                attempts - 1,
                "{label}: 戻さなかった試行だけ理由が残る: {:?}",
                s.audits
            );
            assert!(
                !s.audits.iter().any(|(_, a)| a.starts_with("gave up")),
                "{label}: {:?}",
                s.audits
            );
            assert!(s.trackers.is_empty(), "{label}: エピソードを閉じる");
        }
    }

    /// 11/16 の型 ②: 告知は見えたまま、画面の 1 行が毎 tick 変わる（時計・残り時間・経過秒）。
    /// 修正前は 10 時間 `screen_unstable` のまま動かず記録も無い。修正後は再開予定 + 猶予で動き、
    /// 再開予定を過ぎて待った理由が記録に残る
    #[test]
    fn issue2928_画面が変わり続けても再開予定と猶予を過ぎたらナッジする() {
        let screen = |now: i64| -> Screen { (Some(notice()), now as u64, false) };
        let end = T0 + 11 * 3600;
        let fixed = sim(false, T0, end, screen, Some(false));
        let first = *fixed.acted.first().expect("修正後は動く");
        let tolerance = due_2928() + limit_resume::UNSTABLE_TOLERANCE_SECS;
        assert!(
            (tolerance..tolerance + 2).contains(&first),
            "再開予定 + 猶予 {tolerance} の直後に動く: {first}"
        );
        assert!(
            fixed
                .audits
                .iter()
                .any(|(_, a)| a.contains("held after resume_at: reason=screen_unstable")),
            "再開予定の後に待った理由が残る: {:?}",
            fixed.audits
        );
        let legacy = sim(true, T0, end, screen, Some(false));
        assert!(legacy.acted.is_empty(), "修正前は 1 回も動かない");
        assert!(legacy.audits.is_empty(), "修正前は記録も残らない");
        let t = legacy
            .trackers
            .get(&PaneId::from_raw(PANE_2928))
            .expect("修正前も追跡は残っている");
        assert_eq!(t.attempts, 0);
        assert_eq!(
            t.last_outcome.as_deref(),
            Some("screen_unstable"),
            "修正前の状態照会 = Issue の `attempts: 0` / `screen_unstable`"
        );
    }

    /// 試行は `MAX_ATTEMPTS` まで間隔を空けて続き、尽きたら 1 度だけ記録に残る
    #[test]
    fn issue2928_試行が尽きたらその旨を一度だけ残す() {
        let screen = |_: i64| -> Screen { (Some(notice()), 1, false) };
        let end = due_2928() + 4 * 3600;
        let fixed = sim(false, T0, end, screen, Some(false));
        assert_eq!(fixed.acted.len() as u32, limit_resume::MAX_ATTEMPTS);
        let gave_up: Vec<_> = fixed
            .audits
            .iter()
            .filter(|(_, a)| a.starts_with("gave up:"))
            .collect();
        assert_eq!(gave_up.len(), 1, "尽きた記録は 1 行: {:?}", fixed.audits);
        assert!(gave_up[0].1.contains("3 attempt(s)"), "{}", gave_up[0].1);
        let legacy = sim(true, T0, end, screen, Some(false));
        assert_eq!(legacy.acted.len() as u32, limit_resume::MAX_ATTEMPTS);
        assert!(
            legacy
                .audits
                .iter()
                .all(|(_, a)| !a.starts_with("gave up:")),
            "修正前は尽きても何も残らない"
        );
    }

    /// 告知が消えたのが「作業が進んだ」からなら、エピソードを閉じて送らない（理由つきで残す）
    #[test]
    fn issue2928_進んだ印があれば告知が消えてもナッジしない() {
        let vanish = T0 + 20 * 60;
        // 中断の案内が出ている = 生成中
        let busy = |now: i64| -> Screen {
            if now < vanish {
                (Some(notice()), 1, false)
            } else {
                (None, now as u64, true)
            }
        };
        let s = sim(false, T0, T0 + 3 * 3600, busy, Some(false));
        assert!(s.acted.is_empty(), "生成中へは送らない: {:?}", s.acted);
        assert!(s.trackers.is_empty(), "エピソードを閉じる");
        assert!(
            s.audits
                .iter()
                .any(|(t, a)| *t == vanish && a.starts_with("ended without an attempt")),
            "{:?}",
            s.audits
        );

        // このペインへの送達が追跡の後に届いた（人や master が送った）
        let pane = PaneId::from_raw(PANE_2928);
        let mut trackers: LimitResumeTrackers = HashMap::new();
        let seen = notice();
        let mut no_input = || Some(false);
        let obs = PaneObs {
            observed: Some(&seen),
            fingerprint: 1,
            busy: false,
            delivering: false,
            delivered_at: None,
        };
        let _ = step_pane(&mut trackers, pane, T0, &obs, &mut no_input, false);
        let later = std::time::Instant::now() + std::time::Duration::from_secs(1);
        let gone = PaneObs {
            observed: None,
            fingerprint: 2,
            busy: false,
            delivering: false,
            delivered_at: Some(later),
        };
        let step = step_pane(&mut trackers, pane, T0 + 60, &gone, &mut no_input, false);
        assert!(step.action.is_none());
        assert!(trackers.is_empty());
        assert!(
            step.audits[0].contains("a prompt was sent to the pane"),
            "{:?}",
            step.audits
        );
    }

    /// 告知が消えたエピソードで入力欄が見えない（シェルへ戻った等）なら送らず、理由を残す
    #[test]
    fn issue2928_入力欄が見えなければ送らず理由を残す() {
        let vanish = T0 + 20 * 60;
        let screen = |now: i64| -> Screen {
            if now < vanish {
                (Some(notice()), 1, false)
            } else {
                (None, 2, false)
            }
        };
        let s = sim(false, T0, due_2928() + 600, screen, None);
        assert!(s.acted.is_empty());
        assert!(
            s.audits
                .iter()
                .any(|(_, a)| a.contains("held after resume_at: reason=no_input_box")),
            "{:?}",
            s.audits
        );
        // 人の下書きがあれば上書きしない
        let draft = sim(false, T0, due_2928() + 600, screen, Some(true));
        assert!(draft.acted.is_empty());
        assert!(draft
            .audits
            .iter()
            .any(|(_, a)| a.contains("reason=user_draft")));
    }

    /// 自分のナッジの送達が走っている間は告知が消えても閉じない。終わったら「戻った」と残す
    #[test]
    fn issue2928_自分の送達が走っている間はエピソードを閉じない() {
        let pane = PaneId::from_raw(PANE_2928);
        let mut trackers: LimitResumeTrackers = HashMap::new();
        let seen = notice();
        let mut idle = || Some(false);
        let shown = PaneObs {
            observed: Some(&seen),
            fingerprint: 1,
            busy: false,
            delivering: false,
            delivered_at: None,
        };
        let _ = step_pane(&mut trackers, pane, T0, &shown, &mut idle, false);
        let step = step_pane(&mut trackers, pane, due_2928(), &shown, &mut idle, false);
        assert_eq!(step.action, Some(ResumeAction::Nudge));
        trackers
            .get_mut(&pane)
            .unwrap()
            .note_attempt(due_2928(), "nudge queued");
        let delivering = PaneObs {
            observed: None,
            fingerprint: 2,
            busy: false,
            delivering: true,
            delivered_at: None,
        };
        let step = step_pane(
            &mut trackers,
            pane,
            due_2928() + 2,
            &delivering,
            &mut idle,
            false,
        );
        assert!(step.audits.is_empty() && trackers.contains_key(&pane));
        let done = PaneObs {
            delivering: false,
            ..delivering
        };
        let step = step_pane(&mut trackers, pane, due_2928() + 4, &done, &mut idle, false);
        assert!(trackers.is_empty());
        assert!(
            step.audits[0].starts_with("recovered:"),
            "{:?}",
            step.audits
        );
    }

    /// 見回りの間隔があいたら、その秒数を返す（追跡中のエピソードへ 1 行残す材料）
    #[test]
    fn issue2928_見回りの間隔があいたら秒数を返す() {
        let mut p = LimitPatrol::default();
        assert_eq!(p.mark_run(1_000), None, "初回は比べる相手が無い");
        assert_eq!(p.mark_run(1_002), None);
        assert_eq!(
            p.mark_run(1_002 + PATROL_GAP_RECORD_SECS),
            Some(PATROL_GAP_RECORD_SECS)
        );
        assert_eq!(p.last_run_at, Some(1_002 + PATROL_GAP_RECORD_SECS));
    }

    /// 見回りが止まっている状態（最後に走ってから時間がたった）を注入すると、応答が止まっていると読め、
    /// 再開予定を過ぎても試していないペインが `overdue` に出る
    #[test]
    fn issue2928_見回りが止まっていると応答で読める() {
        let pane = PaneId::from_raw(PANE_2928);
        let mut trackers: LimitResumeTrackers = HashMap::new();
        let seen = notice();
        let mut idle = || Some(false);
        let shown = PaneObs {
            observed: Some(&seen),
            fingerprint: 1,
            busy: false,
            delivering: false,
            delivered_at: None,
        };
        let _ = step_pane(&mut trackers, pane, T0, &shown, &mut idle, false);
        let mut patrol = LimitPatrol::default();
        // 01:08 相当で最後に走り、そのまま止まった
        patrol.mark_run(T0);
        patrol.enabled_panes = 1;
        // 生きている間（最後に走ってから 2 秒）
        let alive = patrol_json(&patrol, &trackers, T0 + 2);
        assert_eq!(alive["alive"], true);
        assert_eq!(alive["overdue"].as_array().map(Vec::len), Some(0));
        // 12:00 相当: 見回りは 01:08 から走っておらず、再開予定を大きく過ぎたペインが残っている
        let noon = T0 + 11 * 3600;
        let stalled = patrol_json(&patrol, &trackers, noon);
        assert_eq!(stalled["alive"], false, "{stalled}");
        assert_eq!(stalled["seconds_since_last_run"], noon - T0);
        assert_eq!(stalled["stopped_panes"], 1);
        let overdue = &stalled["overdue"][0];
        assert_eq!(overdue["pane"], PANE_2928);
        assert_eq!(overdue["resume_at"], due_2928());
        assert_eq!(overdue["overdue_secs"], noon - due_2928());
        // 一度も走っていない見回りも止まっていると読む
        let never = patrol_json(&LimitPatrol::default(), &HashMap::new(), noon);
        assert_eq!(never["alive"], false);
        assert!(never["last_run_at"].is_null());
    }
}
