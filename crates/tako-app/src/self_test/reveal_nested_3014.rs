//! visual-test `reveal-nested-3014`（Issue #3014）: 「Finder で表示」を**クリックのハンドラと同じ段**
//! （run loop の素の文脈 = main queue の callout の外で、gpui の App を借用したまま）から押し、
//! AppKit が回す入れ子のイベントループの中で gpui の前景タスクが走っても GUI が落ちないか。
//!
//! 本番の落ち方（.ips 4 本で確定）: `_routeMouseUpEvent` → クリックのハンドラ（App を借用中）→
//! `activateFileViewerSelectingURLs:` → Services の処理の `nextEventMatchingMask:`（入れ子のループ）→
//! main queue に積まれていた gpui の前景タスク → `AsyncApp::update_entity` の `borrow_mut()` →
//! `RefCell already borrowed` → `extern "C"` を跨いで abort。
//!
//! **本物の Finder を出さない**: この節は自分の env を書き換えない（#2400）。起こす側
//! （`scripts/test-reveal-nested-3014.sh`）が GUI の env に次の 2 つを渡し、節は押す前に両方が
//! 効いていることを確かめる（欠けていれば押さずに落ちる）:
//! - `TAKO_3014_INJECT_NESTED_LOOP=task` = 偽の `activateFileViewerSelectingURLs:`（gpui の前景タスクを
//!   1 本積んでから `nextEventMatchingMask:` の入れ子のループを短く回す。検証プロセスの門の内側だけ）
//! - `TAKO_REVEAL_RECORD=<ファイル>` = 偽物の呼び出しと再入の結果を書く先（注入が効かなくても
//!   Finder を開かない安全網）
//!
//! 押し方: 蓋閉じでフレームが組まれなくても回せるよう、メニューの項目の矩形ではなく
//! **メニューの `"reveal"` の腕が呼ぶ関数**（プレビューのペインが持つパスで
//! `reveal_in_file_manager(…, NoticeArea::Preview, …)`）を、run loop のタイマーの callout から
//! `window.update`（= App を借用）の中で呼ぶ（`os_integration::reveal_inject_run_from_event_loop`）。
//! クリックのハンドラと同じく main queue の callout の外なので、修正前の形なら入れ子のループが
//! 積んだ前景タスクを走らせる（= 本番の .ips の経路）。他の入口（ツリーの右クリック・パスのメニュー・
//! 右パネルの添付）も、その項目が呼ぶ関数を同じ段から呼ぶ（CLI / MCP はスクリプトが実の IPC で見る）。
//!
//! 判定は新しい挙動を無条件に主張する: ① 空白 + 日本語の名前で 1 回押す → 偽物が 1 回・積んだ前景タスクが
//! App を借りられる（`ok=1`）② 続けて 2 回押す → 偽物も前景タスクも 2 回 ③ 開いた後に消えたファイル →
//! 偽物は呼ばれず、理由がプレビューの通知に出る ④ 他の入口も同じ。`TAKO_3014_LEGACY=1`（修正前 =
//! 借用の内側で同期に呼ぶ）では ① の途中で GUI ごと落ちる（スクリプトが panic.log で確かめる）。
//! 単独実行は `TAKO_VISUAL_ONLY=reveal-nested-3014`

use super::preview_reveal_2247::vt2247_expect_yield;
use super::*;
use tako_control::platform::os_integration as os;

/// 記録の口の行（偽物 = `fake <パス> yield=<0|1> <種類>` / 再入 = `reentry <種類> nested=<0|1> ok=<0|1>`）
fn vt3014_lines(record: &std::path::Path) -> Vec<String> {
    std::fs::read_to_string(record)
        .unwrap_or_default()
        .lines()
        .map(|l| {
            let cols: Vec<&str> = l.split('\t').collect();
            match cols.as_slice() {
                [m, path, yielded, kind] if *m == os::REVEAL_FAKE_MARK => {
                    format!("fake {path} {yielded} {kind}")
                }
                [m, kind, nested, ok] if *m == os::REVEAL_REENTRY_MARK => {
                    format!("reentry {kind} {nested} {ok}")
                }
                _ => format!("（読めない記録）{l}"),
            }
        })
        .collect()
}

/// 記録が `want` 行になるまで待ち、着いた後も少し待って**余計な行が来ない**ことまで見る。
/// 並べ替えて返す（2 回続けて押したときの偽物と前景タスクの行の前後は run loop の巡りで変わる）。
/// 読んだら空にする
async fn vt3014_settle(cx: &mut AsyncApp, record: &std::path::Path, want: usize) -> Vec<String> {
    let budget = state_wait_budget(Duration::from_secs(10), machine_busy());
    let start = std::time::Instant::now();
    while vt3014_lines(record).len() < want && start.elapsed() < budget {
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }
    cx.background_executor()
        .timer(Duration::from_millis(600))
        .await;
    let mut lines = vt3014_lines(record);
    lines.sort();
    let _ = std::fs::write(record, "");
    lines
}

/// 押下の中身（App を借用した中で呼ぶ関数）
type Vt3014Act = Box<dyn FnOnce(&mut TakoApp, &mut Context<TakoApp>)>;

/// `act` を、クリックのハンドラと同じ段（run loop の素の文脈で App を借用したまま）から走らせる
fn vt3014_press(
    window: WindowHandle<TakoApp>,
    cx: &AsyncApp,
    how: &str,
    act: impl FnOnce(&mut TakoApp, &mut Context<TakoApp>) + 'static,
) {
    let mut async_cx = cx.clone();
    let queued = os::reveal_inject_run_from_event_loop(Box::new(move || {
        let _ = window.update(&mut async_cx, |app, _, cx| {
            act(app, cx);
            cx.notify();
        });
    }));
    check(
        queued,
        &format!("visual-test reveal-nested-3014 {how}: 押下を run loop の素の文脈へ積める"),
    );
}

/// プレビューのメニューの「Finder で表示」（`"reveal"` の腕と同じく、ペインが持つパスを共有の入口へ）
fn vt3014_press_preview_menu(
    window: WindowHandle<TakoApp>,
    cx: &AsyncApp,
    pane: PaneId,
    how: &str,
) {
    vt3014_press(window, cx, how, move |app, _| {
        if let Some(path) = app.previews.get(&pane).map(|s| s.path.clone()) {
            app.reveal_in_file_manager(
                &path,
                crate::sidebar::NoticeArea::Preview,
                crate::sidebar::NoticeArm::Issue2247,
            );
        }
    });
}

/// ファイルをこのプレビューのペインへ出す（`pane` が None なら `from` の右に新しく開く）。
/// 描画は待たず、プレビューの状態がそのファイルになるのを待つ（蓋閉じでもフレームに頼らない）
async fn vt3014_show(
    window: WindowHandle<TakoApp>,
    cx: &mut AsyncApp,
    from: PaneId,
    pane: Option<PaneId>,
    path: &std::path::Path,
) -> PaneId {
    let target = pane.unwrap_or(from);
    let opened = window
        .update(cx, |app, _, cx| {
            let r = tako_control::dispatch(
                app,
                tako_control::protocol::Request::OpenFile {
                    pane: Some(target.as_u64()),
                    path: path.display().to_string(),
                    mode: None,
                    direction: pane
                        .is_none()
                        .then_some(tako_control::protocol::Direction::Right),
                    focus: Some(false),
                    new_tab: false,
                    line: None,
                    column: None,
                },
                PaneOrigin::Cli,
            );
            app.drain_pending_highlights(cx);
            cx.notify();
            r.ok()
                .and_then(|v| v["pane"].as_u64())
                .map(PaneId::from_raw)
        })
        .ok()
        .flatten()
        .unwrap_or_else(|| {
            fail(&format!(
                "visual-test reveal-nested-3014: {} を開けない",
                path.display()
            ))
        });
    let want = path.to_path_buf();
    let shown = wait_for_app_state(
        window,
        cx,
        &format!(
            "visual-test reveal-nested-3014: {} のプレビュー",
            path.display()
        ),
        state_wait_budget(Duration::from_secs(10), machine_busy()),
        move |app| app.previews.get(&opened).is_some_and(|s| s.path == want),
    )
    .await;
    check(
        shown,
        &format!(
            "visual-test reveal-nested-3014: {} がプレビューのペインに載る",
            path.display()
        ),
    );
    opened
}

pub(super) async fn reveal_nested_visual(
    any: AnyWindowHandle,
    window: WindowHandle<TakoApp>,
    cx: &mut AsyncApp,
) {
    const LABEL: &str = "reveal-nested-3014";
    let _ = any;
    inject_section_failure(LABEL);
    if !cfg!(target_os = "macos") {
        println!(
            "TAKO_VISUAL_PIXEL: {LABEL} SKIPPED（AppKit の入れ子のイベントループは macOS だけ）"
        );
        return;
    }
    // 本物の Finder を出さない: 記録の口と注入の両方が効いていなければ押さない
    let Some(record) = std::env::var_os("TAKO_REVEAL_RECORD")
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
    else {
        fail(&format!(
            "visual-test {LABEL}: TAKO_REVEAL_RECORD が無い（押すと本物の Finder が出うるので押さない。\
             scripts/test-reveal-nested-3014.sh から走らせる）"
        ));
    };
    let inject = os::reveal_inject_nested_loop();
    check(
        inject == Some(os::RevealReentry::Task),
        &format!(
            "visual-test {LABEL}: 注入（TAKO_3014_INJECT_NESTED_LOOP=task）が効いていない（{inject:?}）ので押さない"
        ),
    );
    let _ = std::fs::write(&record, "");

    let anchor = ensure_fresh_scene(window, cx, LABEL).await;
    let tmp = std::env::temp_dir().join(format!("tako-visual-{LABEL}-{}", std::process::id()));
    // fail() の経路でも消える（#2051）
    remove_on_fail(&tmp);
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).expect("visual-test reveal-nested-3014 の一時 dir");
    // 比べるのはプレビューが持つ形（dispatch が正規化した実体のパス = /private/var/… 等）
    let tmp = tako_core::platform::path::canonicalize(&tmp).expect("一時 dir を正規化できる");
    let spaced = tmp.join("空白 と 日本語.md");
    let gone = tmp.join("消える.md");
    for (p, body) in [
        (&spaced, "# 空白 と 日本語\n\n本文\n"),
        (&gone, "# 消える\n\n本文\n"),
    ] {
        std::fs::write(p, body).expect("fixture を書ける");
    }
    let pane = vt3014_show(window, cx, anchor, None, &spaced).await;
    let yielded = format!("yield={}", u8::from(vt2247_expect_yield()));
    let fake = |p: &std::path::Path| format!("fake {} {yielded} task", p.display());
    // 前景タスクは偽物の入れ子のループの**後**に走る（main queue の callout の中のループは main queue を
    // 回さない）ので nested=0。借りられた = ok=1
    let reentry = "reentry task nested=0 ok=1".to_string();

    // ① プレビューのメニュー（空白 + 日本語の名前）を 1 回: 偽物が 1 回・前景タスクが App を借りられる
    vt3014_press_preview_menu(window, cx, pane, "①");
    let lines = vt3014_settle(cx, &record, 2).await;
    println!("TAKO_VISUAL_PIXEL: {LABEL} ① preview-menu lines={lines:?}");
    check(
        lines == vec![fake(&spaced), reentry.clone()],
        &format!(
            "visual-test {LABEL} ①: プレビューのメニューから偽物へ 1 回・前景タスクが借用できる（{lines:?}）"
        ),
    );

    // ② 続けて 2 回押す（2 回目は 1 回目の入れ子のループが終わる前に積まれる）
    vt3014_press_preview_menu(window, cx, pane, "② 1 回目");
    vt3014_press_preview_menu(window, cx, pane, "② 2 回目");
    let lines = vt3014_settle(cx, &record, 4).await;
    println!("TAKO_VISUAL_PIXEL: {LABEL} ② twice lines={lines:?}");
    check(
        lines
            == vec![
                fake(&spaced),
                fake(&spaced),
                reentry.clone(),
                reentry.clone(),
            ],
        &format!("visual-test {LABEL} ②: 続けて 2 回押すと偽物も前景タスクも 2 回（{lines:?}）"),
    );

    // ③ 開いた後に消えたファイル: 偽物は呼ばず、理由をプレビューの通知へ出す（失敗は同期で返る）
    let gone_pane = vt3014_show(window, cx, anchor, Some(pane), &gone).await;
    std::fs::remove_file(&gone).expect("fixture を消せる");
    let _ = window.update(cx, |app, _, _| app.remote_notice = None);
    vt3014_press_preview_menu(window, cx, gone_pane, "③");
    let lines = vt3014_settle(cx, &record, 0).await;
    let notice = window
        .update(cx, |app, _, _| {
            app.remote_notice.as_ref().map(|n| n.text.clone())
        })
        .ok()
        .flatten();
    println!("TAKO_VISUAL_PIXEL: {LABEL} ③ gone lines={lines:?} notice={notice:?}");
    check(
        lines.is_empty(),
        &format!("visual-test {LABEL} ③: 消えたファイルでは偽物を呼ばない（{lines:?}）"),
    );
    check(
        notice.as_deref().is_some_and(|n| n.contains("存在しない")),
        &format!(
            "visual-test {LABEL} ③: 消えたファイルの理由をプレビューの通知へ出す（{notice:?}）"
        ),
    );

    // ④ 同じ操作の他の入口（ツリーの右クリック・ターミナルのパスの cmd+右クリック・右パネルの添付）も
    //    同じ段から押して落ちない
    let entries: [(&str, Vt3014Act); 3] = [
        ("tree", {
            let p = spaced.clone();
            Box::new(move |app, cx| app.handle_context_action("reveal", &p, false, cx))
        }),
        ("path-link", {
            let p = spaced.clone();
            Box::new(move |app, cx| app.handle_path_link_action("reveal", &p, false, anchor, cx))
        }),
        ("task-attachment", {
            let p = spaced.display().to_string();
            Box::new(move |app, cx| app.user_task_reveal(&p, cx))
        }),
    ];
    for (what, act) in entries {
        let how = format!("④ {what}");
        vt3014_press(window, cx, &how, act);
        let lines = vt3014_settle(cx, &record, 2).await;
        println!("TAKO_VISUAL_PIXEL: {LABEL} ④ {what} lines={lines:?}");
        check(
            lines == vec![fake(&spaced), reentry.clone()],
            &format!("visual-test {LABEL} {how}: 偽物へ 1 回・前景タスクが借用できる（{lines:?}）"),
        );
    }

    let _ = std::fs::remove_dir_all(&tmp);
}
