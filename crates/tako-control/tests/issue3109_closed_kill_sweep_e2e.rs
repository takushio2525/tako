//! 閉じたのに残っている器（#3109）を起動時の回収が拾う e2e（実 tmux・このプロセス専用の器）。
//!
//! 明示 close の kill が再試行まで失敗すると、器に「閉じたのに残っている器」の印が残る。起動時の回収
//! （`OrphanCleanupPlan::run`）は印の器にだけ猶予（直近 1 時間に動いたセッションは触らない = #113）を
//! 当てずに kill し、印の無い器は猶予で守る。使用中へ戻った器（protected）は印があっても kill せず、
//! 印を外す。修正前の形（印を渡さない計画 = A/B の旧腕と同じ）は、動き続ける器を猶予で見送る。
//!
//! 器は `tmux_e2e::socket_for` のプロセス専用のソケットに立てる（本番の器・ほかのテストに触らない）。

use std::collections::HashSet;

use tako_control::close_kill::{PendingKill, PendingKills};
use tako_control::OrphanCleanupPlan;

#[path = "common/tmux_e2e.rs"]
mod tmux_e2e;

fn socket() -> &'static str {
    tmux_e2e::socket_for("3109")
}

/// 借りたセッションを必ず返す（このプロセスの最後の 1 本なら器ごと畳む）
struct Sessions(Vec<String>);

impl Drop for Sessions {
    fn drop(&mut self) {
        for session in &self.0 {
            tmux_e2e::release_session(socket(), session);
        }
    }
}

fn alive(session: &str) -> bool {
    tako_core::tmux::has_session(Some(socket()), session)
}

/// 起動時の回収と同じ形の計画（猶予 1 時間）
fn startup_plan(
    protected: &HashSet<String>,
    closed_kills: Option<PendingKills>,
) -> OrphanCleanupPlan {
    OrphanCleanupPlan {
        target: socket().to_string(),
        protected: protected.clone(),
        min_idle_secs: Some(3600),
        closed_kills,
        closed_only: None,
    }
}

#[test]
fn 印の器だけを猶予の外で回収し印の無い生きた器は残す() {
    if !tako_core::tmux_test_gate::real_tmux() {
        return;
    }
    let pid = std::process::id();
    let marked = format!("tako-3109m{pid}");
    let live = format!("tako-3109l{pid}");
    let back_in_use = format!("tako-3109p{pid}");
    let sessions = Sessions(vec![marked.clone(), live.clone(), back_in_use.clone()]);
    for session in &sessions.0 {
        // 中で動き続けるもの（activity は今 = 猶予の内側）
        if let Err(diag) = tmux_e2e::new_session(socket(), &["-d", "-s", session, "sleep 300"]) {
            panic!("器を立てられない: {diag}");
        }
    }
    let dir = tako_core::test_residue::ScratchDir::new("issue3109-sweep");
    let store = PendingKills::at(dir.path().join(tako_control::close_kill::PENDING_DIR));
    let protected = HashSet::from([back_in_use.clone()]);

    // 修正前の形（印を渡さない計画）: 動き続ける器は猶予で見送られ、閉じた器が残る
    let before = startup_plan(&protected, None).run();
    assert!(
        before.killed.is_empty(),
        "印を渡さない回収は猶予の内側を触らない: {before:?}"
    );
    assert!(alive(&marked), "修正前の形では閉じた器が残る");

    // 印: 閉じたのに残っている器 / 使用中へ戻った器 / もう無い器
    for (session, pane) in [(&marked, 1), (&back_in_use, 2)] {
        store
            .put(&PendingKill::new(socket(), session, pane, "close:gui"))
            .unwrap();
    }
    store
        .put(&PendingKill::new(
            socket(),
            &format!("tako-3109g{pid}"),
            3,
            "close:gui",
        ))
        .unwrap();
    assert_eq!(store.names_for(socket()).len(), 3);

    let after = startup_plan(&protected, Some(store.clone())).run();
    assert_eq!(
        after.killed,
        vec![marked.clone()],
        "印の器だけを猶予の外で kill する: {after:?}"
    );
    assert!(after.failed.is_empty(), "{after:?}");
    assert!(!alive(&marked), "閉じた器が消えた");
    assert!(alive(&live), "印の無い生きた器は猶予で守る");
    assert!(
        alive(&back_in_use),
        "使用中へ戻った器は印があっても kill しない"
    );
    assert!(
        store.load().marks.is_empty(),
        "kill した・使用中へ戻った・もう無い の印はすべて外れる: {:?}",
        store.load()
    );
    assert_eq!(after.closed_notes.len(), 3, "{:?}", after.closed_notes);
    assert!(
        after
            .closed_notes
            .iter()
            .any(|l| l.contains(&marked) && l.contains("kill した")),
        "{:?}",
        after.closed_notes
    );
    assert!(
        after
            .closed_notes
            .iter()
            .any(|l| l.contains(&back_in_use) && l.contains("使用中へ戻っている")),
        "{:?}",
        after.closed_notes
    );
    drop(sessions);
}

/// 起動時の回収が別の tako-app の存在で見送られた（このサーバーを共有する相手はいない）とき、
/// 印の器**だけ**を回収する。猶予を外した計画（`min_idle_secs: None`）でも印の無い器には触らない
#[test]
fn 見送られた起動時の回収は印の器だけを拾う() {
    if !tako_core::tmux_test_gate::real_tmux() {
        return;
    }
    let pid = std::process::id();
    let marked = format!("tako-3109cm{pid}");
    let unmarked = format!("tako-3109cu{pid}");
    let sessions = Sessions(vec![marked.clone(), unmarked.clone()]);
    for session in &sessions.0 {
        if let Err(diag) = tmux_e2e::new_session(socket(), &["-d", "-s", session, "sleep 300"]) {
            panic!("器を立てられない: {diag}");
        }
    }
    let dir = tako_core::test_residue::ScratchDir::new("issue3109-closed-only");
    let store = PendingKills::at(dir.path().join(tako_control::close_kill::PENDING_DIR));
    store
        .put(&PendingKill::new(socket(), &marked, 1, "close:gui"))
        .unwrap();
    let skip = tako_core::tmux_cleanup::CleanupSkip::OtherTakoRunning { pids: vec![1] };
    let report = OrphanCleanupPlan {
        target: socket().to_string(),
        protected: HashSet::new(),
        min_idle_secs: None,
        closed_kills: Some(store.clone()),
        closed_only: Some(skip.clone()),
    }
    .run();
    assert_eq!(report.killed, vec![marked.clone()], "{report:?}");
    assert_eq!(report.skipped, Some(skip), "見送りの理由は報告に残る");
    assert!(!alive(&marked));
    assert!(alive(&unmarked), "印の無い器は見送ったまま");
    assert!(store.load().marks.is_empty());
    drop(sessions);
}
