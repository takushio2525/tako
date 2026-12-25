//! visual-test `save-button-3189`（Issue #3189）: ペインの見出しの「保存」ボタンを**実マウスで**押すと、
//! ⌘S と同じ保存になるか（SSH 先への書き戻し・失敗の表示と退避・保存時整形・押したペインが相手）。
//!
//! 素材は `scripts/test-remote-save-button-3189.sh` が用意する: ログインシェルの `command -v` が答える
//! 偽の ssh / sftp（どこへも繋がず `<TAKO_3189_FAKE_DIR>/remote` を相手のファイルとして読み書きする）と、
//! `rust-analyzer` へ差し替える偽の言語サーバ。節は ssh / sftp の実体が偽物でなければ何もせずに落ちる。
//!
//! 判定は新しい挙動を無条件に主張する。`TAKO_3189_LEGACY=1`（修正前 = 手元の写しへ書いて終わる）は ① の
//! 「SSH 先の中身が変わる」で名指しの FAILED になる。ハンドラの直呼びでは「描かれていない・押しても
//! 発火しない」を見られないので、描いた実矩形（`preview-save-<ペイン>`）の中央を `click_at` で押す。
//! 単独実行は `TAKO_VISUAL_ONLY=save-button-3189`（全節実行には載せない = 偽の ssh / sftp が要る）

use super::*;
use tako_control::protocol::Request as Req;

const LABEL: &str = "save-button-3189";
const HOST: &str = "fakehost3189";
const REMOTE_DIR: &str = "/home/testuser";

/// 保存の頼み方（⌘S と見出しのボタンを同じ場面で比べる）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Vt3189How {
    CmdS,
    Button,
}

/// 保存の後に利用者と CLI / MCP から見えるもの
#[derive(Clone, Debug, PartialEq, Eq)]
struct Vt3189Seen {
    /// 書き戻しの状態（`remote.state`）と失敗の種別
    push: String,
    /// 見出しの文面
    message: Option<String>,
    /// 保存の表示状態
    status: Option<preview::SaveStatus>,
    /// 競合（リモートか・知らせた回数）
    conflict: Option<(bool, u32)>,
    dirty: bool,
}

/// 場面の材料（偽の SSH 先の置き場）
struct Vt3189Fake {
    dir: std::path::PathBuf,
}

impl Vt3189Fake {
    fn remote(&self, name: &str) -> std::path::PathBuf {
        self.dir
            .join("remote")
            .join(REMOTE_DIR.trim_start_matches('/'))
            .join(name)
    }
    fn body(&self, name: &str) -> String {
        std::fs::read_to_string(self.remote(name)).unwrap_or_else(|e| format!("（読めない: {e}）"))
    }
    fn write(&self, name: &str, body: &str) {
        std::fs::write(self.remote(name), body).expect("偽の SSH 先へ書ける");
    }
    fn flag(&self, name: &str, value: Option<&str>) {
        let path = self.dir.join(name);
        match value {
            Some(v) => std::fs::write(path, v).expect("偽の sftp の印を置ける"),
            None => {
                let _ = std::fs::remove_file(path);
            }
        }
    }
    /// 偽の sftp が書いた中身の並び（1 行 = 1 回の put。改行は `\n` の字面）
    fn puts(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir.join("put.log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }
    fn clear_puts(&self) {
        let _ = std::fs::remove_file(self.dir.join("put.log"));
    }
    /// いま put の途中か（偽の sftp が眠っている間だけ在る印）
    fn putting(&self) -> bool {
        self.dir.join("putting").exists()
    }
}

fn vt3189_seen(window: WindowHandle<TakoApp>, cx: &mut AsyncApp, pane: PaneId) -> Vt3189Seen {
    window
        .update(cx, |app, _, _| {
            let edit = app.preview_edits.get(&pane);
            Vt3189Seen {
                push: match app.preview_remote_push.get(&pane) {
                    None => "idle".into(),
                    Some(RemotePush::Failed { kind, message }) => {
                        format!("failed/{kind}/{message}")
                    }
                    Some(p) => p.as_str().into(),
                },
                message: edit.and_then(|e| e.message.clone()),
                status: edit.and_then(|e| e.save_status.clone()),
                conflict: edit.and_then(|e| e.conflict).map(|c| (c.remote, c.notices)),
                dirty: edit.is_some_and(|e| e.dirty()),
            }
        })
        .unwrap_or_else(|_| fail(&format!("visual-test {LABEL}: 状態を読めない")))
}

/// 描いた「保存」ボタンの実矩形（描き直してから引く = 前のフレームの矩形を掴まない）
fn vt3189_button(
    any: AnyWindowHandle,
    window: WindowHandle<TakoApp>,
    cx: &mut AsyncApp,
    pane: PaneId,
) -> Option<Bounds<Pixels>> {
    let _ = window.update(cx, |app, _, _| {
        app.panel_click_probe_bounds.borrow_mut().clear();
    });
    notify_and_draw(any, window, cx);
    window
        .update(cx, |app, _, _| {
            app.panel_click_probe_bounds
                .borrow()
                .get(&format!("preview-save-{}", pane.as_u64()))
                .copied()
        })
        .ok()
        .flatten()
}

/// 保存を頼む（ボタンは実マウス・⌘S は実キー）
fn vt3189_save(
    any: AnyWindowHandle,
    window: WindowHandle<TakoApp>,
    cx: &mut AsyncApp,
    pane: PaneId,
    how: Vt3189How,
    step: &str,
) {
    match how {
        Vt3189How::Button => match vt3189_button(any, window, cx, pane) {
            Some(rect) => click_at(any, cx, rect.center()),
            None => fail(&format!(
                "visual-test {LABEL} {step}: 見出しに「保存」ボタンが描かれない（{:?}）",
                vt3189_seen(window, cx, pane)
            )),
        },
        Vt3189How::CmdS => {
            vt3189_focus(window, cx, pane);
            let _ = any.update(cx, |_, w, cx| {
                w.dispatch_keystroke(Keystroke::parse("cmd-s").unwrap(), cx)
            });
        }
    }
}

fn vt3189_focus(window: WindowHandle<TakoApp>, cx: &mut AsyncApp, pane: PaneId) {
    let _ = window.update(cx, |app, _, cx| {
        let _ = app.workspace.active_tab_mut().tree_mut().focus(pane);
        cx.notify();
    });
}

/// 本文の頭へ `text` を差し込んで未保存にする（打鍵の経路は editor-keys の担当なので dispatch で入れる）
fn vt3189_edit(window: WindowHandle<TakoApp>, cx: &mut AsyncApp, pane: PaneId, text: &str) {
    let ok = window
        .update(cx, |app, _, cx| {
            let r = tako_control::dispatch(
                app,
                Req::PreviewEditRange {
                    pane: Some(pane.as_u64()),
                    start_line: 1,
                    start_col: 0,
                    end_line: 1,
                    end_col: 0,
                    text: text.to_string(),
                    expected_version: None,
                },
                PaneOrigin::Cli,
            );
            cx.notify();
            r.map(|_| ()).map_err(|e| e.to_string())
        })
        .unwrap_or_else(|_| Err("窓が無い".into()));
    check(
        ok.is_ok(),
        &format!("visual-test {LABEL}: 本文へ {text:?} を差し込める（{ok:?}）"),
    );
}

fn vt3189_text(window: WindowHandle<TakoApp>, cx: &mut AsyncApp, pane: PaneId) -> String {
    window
        .update(cx, |app, _, _| {
            app.preview_edits
                .get(&pane)
                .map(|e| e.buffer.text().to_string())
        })
        .ok()
        .flatten()
        .unwrap_or_default()
}

/// 編集モードへ入り、自動保存を切る（ボタンが出るのは「未保存 かつ 自動保存 OFF」）
fn vt3189_start_edit(window: WindowHandle<TakoApp>, cx: &mut AsyncApp, pane: PaneId) {
    let r = window
        .update(cx, |app, _, cx| {
            let id = Some(pane.as_u64());
            let r = tako_control::dispatch(
                app,
                Req::PreviewEdit {
                    pane: id,
                    enabled: Some(true),
                },
                PaneOrigin::Cli,
            )
            .and_then(|_| {
                tako_control::dispatch(
                    app,
                    Req::PreviewAutosave {
                        pane: id,
                        enabled: Some(false),
                    },
                    PaneOrigin::Cli,
                )
            });
            cx.notify();
            r.map(|_| ()).map_err(|e| e.to_string())
        })
        .unwrap_or_else(|_| Err("窓が無い".into()));
    check(
        r.is_ok(),
        &format!("visual-test {LABEL}: 編集モードへ入れる（{r:?}）"),
    );
}

/// SSH 先のファイルを `tako remote-folder open-file` と同じ口で開き、編集モードへ入る
async fn vt3189_open_remote(
    any: AnyWindowHandle,
    window: WindowHandle<TakoApp>,
    cx: &mut AsyncApp,
    from: PaneId,
    name: &str,
) -> PaneId {
    vt3189_focus(window, cx, from);
    let opened = window
        .update(cx, |app, _, cx| {
            let r = tako_control::dispatch(
                app,
                Req::RemoteFolder {
                    action: "open-file".into(),
                    host: Some(HOST.into()),
                    path: Some(format!("{REMOTE_DIR}/{name}")),
                    tab: None,
                    focus: Some(true),
                    all: false,
                    force: false,
                    enabled: None,
                    terminal: None,
                },
                PaneOrigin::Cli,
            );
            app.drain_pending_highlights(cx);
            cx.notify();
            r.map_err(|e| e.to_string())
        })
        .unwrap_or_else(|_| Err("窓が無い".into()));
    let pane = match &opened {
        Ok(v) => v["pane"].as_u64().map(PaneId::from_raw),
        Err(_) => None,
    }
    .unwrap_or_else(|| {
        fail(&format!(
            "visual-test {LABEL}: SSH 先の {name} を開けない（{opened:?}）"
        ))
    });
    check(
        wait_for_preview_maps(any, window, cx, pane, false).await,
        &format!("visual-test {LABEL}: {name} の行が描かれる"),
    );
    vt3189_start_edit(window, cx, pane);
    pane
}

/// ローカルのファイルを `from` の**下**へ割って開き、編集モードへ入る（右へ割り続けると見出しが狭くなり、
/// 「保存」ボタンが畳まれる = `header_layout` の `save_button`）
async fn vt3189_open_local(
    any: AnyWindowHandle,
    window: WindowHandle<TakoApp>,
    cx: &mut AsyncApp,
    from: PaneId,
    path: &std::path::Path,
) -> PaneId {
    let opened = window
        .update(cx, |app, _, cx| {
            let r = tako_control::dispatch(
                app,
                Req::OpenFile {
                    pane: Some(from.as_u64()),
                    path: path.display().to_string(),
                    mode: None,
                    direction: Some(tako_control::protocol::Direction::Down),
                    focus: Some(false),
                    new_tab: false,
                    line: None,
                    column: None,
                },
                PaneOrigin::Cli,
            );
            app.drain_pending_highlights(cx);
            cx.notify();
            r.map_err(|e| e.to_string())
        })
        .unwrap_or_else(|_| Err("窓が無い".into()));
    let pane = match &opened {
        Ok(v) => v["pane"].as_u64().map(PaneId::from_raw),
        Err(_) => None,
    }
    .unwrap_or_else(|| {
        fail(&format!(
            "visual-test {LABEL}: {} を開けない（{opened:?}）",
            path.display()
        ))
    });
    check(
        wait_for_preview_maps(any, window, cx, pane, false).await,
        &format!("visual-test {LABEL}: {} の行が描かれる", path.display()),
    );
    vt3189_start_edit(window, cx, pane);
    pane
}

/// ボタンの真ん中を続けて 2 回押す（ダブルクリックの形。2 回目は 1 回目で並びが変わった後の見出しに当たりうる）
fn vt3189_double_press(
    any: AnyWindowHandle,
    window: WindowHandle<TakoApp>,
    cx: &mut AsyncApp,
    pane: PaneId,
    step: &str,
) {
    let at = vt3189_button(any, window, cx, pane)
        .unwrap_or_else(|| {
            fail(&format!(
                "visual-test {LABEL} {step}: 「保存」ボタンが描かれない"
            ))
        })
        .center();
    let _ = any.update(cx, |_, win, cx| {
        win.dispatch_event(
            gpui::PlatformInput::MouseMove(MouseMoveEvent {
                position: at,
                pressed_button: None,
                modifiers: Modifiers::default(),
            }),
            cx,
        )
    });
    let _ = capture_frame(any, cx);
    for click_count in [1, 2] {
        for input in [
            gpui::PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position: at,
                modifiers: Modifiers::default(),
                click_count,
                first_mouse: false,
            }),
            gpui::PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left,
                position: at,
                modifiers: Modifiers::default(),
                click_count,
            }),
        ] {
            let _ = any.update(cx, |_, win, cx| win.dispatch_event(input, cx));
        }
    }
}

/// 書き戻しが済む（送っている途中でも、終わった後の押し直し待ちでもない）まで待つ
async fn vt3189_settled(
    any: AnyWindowHandle,
    window: WindowHandle<TakoApp>,
    cx: &mut AsyncApp,
    pane: PaneId,
    step: &str,
) {
    let settled = wait_for_drawn_state(
        window,
        any,
        cx,
        &format!("visual-test {LABEL} {step}: 書き戻しの終わり"),
        state_wait_budget(Duration::from_secs(20), machine_busy()),
        move |app| {
            app.preview_remote_push.get(&pane) != Some(&RemotePush::Uploading)
                && !app.remote_push_again.keys().any(|(p, _)| *p == pane)
        },
    )
    .await;
    check(
        settled,
        &format!("visual-test {LABEL} {step}: 書き戻しが終わる"),
    );
}

/// `ready` が成り立つまで待つ（偽の SSH 先・退避のファイルの側の状態）
async fn vt3189_until(cx: &mut AsyncApp, what: &str, ready: impl Fn() -> bool) {
    let deadline = state_wait_budget(Duration::from_secs(20), machine_busy());
    let started = std::time::Instant::now();
    while !ready() && started.elapsed() < deadline {
        cx.background_executor()
            .timer(Duration::from_millis(20))
            .await;
    }
    check(ready(), &format!("visual-test {LABEL} {what}"));
}

/// ⑨ の場面（送り直しの途中でペインを別のファイルへ差し替える）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Vt3189Left {
    /// 送り直しだけ（途中の保存は無い）→ 届く
    Sent,
    /// 途中でもう一度保存 → 送り直しは届く
    SavedThenSent,
    /// 途中でもう一度保存 → 送り直しも断られる
    SavedThenRefused,
}

/// ⑨ の 1 回分（#3205）。差し替えた後の結末は見出しに出せないので、退避と通知欄で見る
async fn vt3189_left(
    any: AnyWindowHandle,
    window: WindowHandle<TakoApp>,
    cx: &mut AsyncApp,
    fake: &Vt3189Fake,
    from: PaneId,
    plain: &std::path::Path,
    left: Vt3189Left,
) {
    let name = format!("left-{left:?}.txt").to_lowercase();
    let path = format!("{REMOTE_DIR}/{name}");
    let step = format!("⑨ {left:?}");
    let pending = || {
        tako_core::remote_fs::pending_body(HOST, &path)
            .map(|b| String::from_utf8_lossy(&b).into_owned())
    };
    fake.write(&name, "base\n");
    let p = vt3189_open_remote(any, window, cx, from, &name).await;
    fake.flag("fail-put", Some("1"));
    vt3189_edit(window, cx, p, "unsent ");
    vt3189_save(any, window, cx, p, Vt3189How::CmdS, &step);
    vt3189_settled(any, window, cx, p, &step).await;
    fake.flag("fail-put", None);
    let p = vt3189_open_remote(any, window, cx, from, &name).await;
    check(
        vt3189_seen(window, cx, p).push == "pending",
        &format!("visual-test {LABEL} {step}: 前の起動の退避がある形になる（素材の前提）"),
    );
    // 送り直しを始め、途中でもう一度保存し、同じペインで手元のファイルを開く
    fake.flag("slow-put", Some("2"));
    if left == Vt3189Left::SavedThenRefused {
        fake.flag("fail-put", Some("1"));
    }
    vt3189_save(any, window, cx, p, Vt3189How::CmdS, &step);
    vt3189_until(
        cx,
        &format!("{step}: 送り直しの途中になる（素材の前提）"),
        || fake.putting(),
    )
    .await;
    if left != Vt3189Left::Sent {
        vt3189_edit(window, cx, p, "later ");
        vt3189_save(any, window, cx, p, Vt3189How::CmdS, &step);
    }
    let swapped = window
        .update(cx, |app, _, cx| {
            let waiting = app.remote_push_again.keys().any(|(pane, _)| *pane == p);
            app.remote_notice = None;
            let r = tako_control::dispatch(
                app,
                Req::OpenFile {
                    pane: Some(p.as_u64()),
                    path: plain.display().to_string(),
                    mode: None,
                    direction: None,
                    focus: Some(false),
                    new_tab: false,
                    line: None,
                    column: None,
                },
                PaneOrigin::Cli,
            );
            app.drain_pending_highlights(cx);
            cx.notify();
            let pane = r.ok().and_then(|v| v["pane"].as_u64());
            (waiting, pane, app.preview_remote_origins.contains_key(&p))
        })
        .unwrap_or_else(|_| fail(&format!("visual-test {LABEL} {step}: 窓が無い")));
    check(
        swapped == (left != Vt3189Left::Sent, Some(p.as_u64()), false) && fake.putting(),
        &format!("visual-test {LABEL} {step}: 送り直しの途中で差し替わり、SSH 先の印が外れる（{swapped:?}）"),
    );
    // 結末: SSH 先・退避・通知欄
    let (remote, kept) = match left {
        Vt3189Left::Sent => ("unsent base\n", None),
        Vt3189Left::SavedThenSent => ("unsent base\n", Some("later base\n")),
        Vt3189Left::SavedThenRefused => ("base\n", Some("later base\n")),
    };
    vt3189_until(
        cx,
        &format!("{step}: SSH 先が {remote:?}・退避が {kept:?} で落ち着く"),
        || !fake.putting() && fake.body(&name) == remote && pending().as_deref() == kept,
    )
    .await;
    let noticed = wait_for_drawn_state(
        window,
        any,
        cx,
        &format!("visual-test {LABEL} {step}: 着地の終わり"),
        state_wait_budget(Duration::from_secs(20), machine_busy()),
        move |app| {
            app.remote_push_again.is_empty() && app.remote_notice.is_some() == kept.is_some()
        },
    )
    .await;
    let notice = window
        .update(cx, |app, _, _| {
            app.remote_notice.take().map(|n| (n.text, n.is_error))
        })
        .ok()
        .flatten();
    let seen = vt3189_seen(window, cx, p);
    println!(
        "TAKO_VISUAL_PIXEL: {LABEL} {step} body={:?} pending={:?} notice={notice:?} seen={seen:?}",
        fake.body(&name),
        pending()
    );
    vt3189_dump(any, cx, &format!("save-button-3189-9-left-{left:?}.png"));
    check(
        noticed
            && seen.push == "idle"
            && notice
                .as_ref()
                .is_none_or(|(text, is_error)| *is_error && text.contains(&name)),
        &format!(
            "visual-test {LABEL} {step}: 送れていないことを通知欄だけに出し、替えた後のファイルには付けない（{notice:?} / {seen:?}）"
        ),
    );
    fake.flag("slow-put", None);
    fake.flag("fail-put", None);
    if left == Vt3189Left::Sent {
        // 写しも送った版になっている（古い写しへ戻って保存すると、いま送った版を消す）
        let copy = tako_core::remote_fs::cache_dir()
            .map(|d| tako_core::remote_fs::local_cache_path(&d, HOST, &path))
            .and_then(|p| std::fs::read_to_string(p).ok());
        check(
            copy.as_deref() == Some("unsent base\n"),
            &format!("visual-test {LABEL} {step}: 離れていても写しが送った版にそろう（{copy:?}）"),
        );
        return;
    }
    // 残った中身は、開き直して「送り直す」で届く
    let p = vt3189_open_remote(any, window, cx, p, &name).await;
    vt3189_save(any, window, cx, p, Vt3189How::CmdS, &step);
    vt3189_settled(any, window, cx, p, &step).await;
    check(
        fake.body(&name) == "later base\n" && pending().is_none(),
        &format!(
            "visual-test {LABEL} {step}: 残った中身は送り直すと届く（SSH 先 = {:?}）",
            fake.body(&name)
        ),
    );
}

/// ⑧ の 1 回分（プレビューは 1 枚を使い回すので、`from` の表示は差し替わる）
async fn vt3189_stale(
    any: AnyWindowHandle,
    window: WindowHandle<TakoApp>,
    cx: &mut AsyncApp,
    fake: &Vt3189Fake,
    from: PaneId,
    how: Vt3189How,
) {
    let name = format!("stale-{how:?}.txt").to_lowercase();
    let path = format!("{REMOTE_DIR}/{name}");
    let step = format!("⑧ {how:?}");
    fake.write(&name, "base\n");
    let p = vt3189_open_remote(any, window, cx, from, &name).await;
    fake.flag("fail-put", Some("1"));
    vt3189_edit(window, cx, p, "unsent ");
    vt3189_save(any, window, cx, p, how, &step);
    vt3189_settled(any, window, cx, p, &step).await;
    // 開き直すと、前の起動の退避を見つけたときと同じ状態になる（`set_preview_remote_origin`）
    let p = vt3189_open_remote(any, window, cx, from, &name).await;
    let opened = vt3189_seen(window, cx, p);
    check(
        opened.push == "pending" && vt3189_text(window, cx, p) == "base\n",
        &format!("visual-test {LABEL} {step}: 退避が残るファイルの本文は SSH 先の版（素材の前提。{opened:?}）"),
    );
    // 断られても退避は残り、もう一度押せる
    vt3189_save(any, window, cx, p, how, &step);
    vt3189_settled(any, window, cx, p, &step).await;
    let refused = vt3189_seen(window, cx, p);
    vt3189_dump(any, cx, &format!("save-button-3189-8-stale-{how:?}.png"));
    check(
        refused.push == "pending"
            && tako_core::remote_fs::pending_body(HOST, &path).as_deref() == Some(b"unsent base\n"),
        &format!("visual-test {LABEL} {step}: 送り直しを断られても退避は残る（{refused:?}）"),
    );
    fake.flag("fail-put", None);
    vt3189_save(any, window, cx, p, how, &step);
    vt3189_settled(any, window, cx, p, &step).await;
    println!(
        "TAKO_VISUAL_PIXEL: {LABEL} {step} body={:?} seen={:?}",
        fake.body(&name),
        vt3189_seen(window, cx, p)
    );
    check(
        fake.body(&name) == "unsent base\n" && !tako_core::remote_fs::has_pending(HOST, &path),
        &format!(
            "visual-test {LABEL} {step}: 送れなかった編集が SSH 先に載る（SSH 先 = {:?}）",
            fake.body(&name)
        ),
    );
    let shown = wait_for_drawn_state(
        window,
        any,
        cx,
        &format!("visual-test {LABEL} {step}: 送った中身が画面に出る"),
        state_wait_budget(Duration::from_secs(20), machine_busy()),
        move |app| {
            app.preview_edits
                .get(&p)
                .is_some_and(|e| e.buffer.text() == "unsent base\n")
        },
    )
    .await;
    check(
        shown,
        &format!(
            "visual-test {LABEL} {step}: 送った中身が画面に出る（本文 = {:?}）",
            vt3189_text(window, cx, p)
        ),
    );
    // 続けて編集して保存しても、送り直した編集が残る
    vt3189_edit(window, cx, p, "more ");
    vt3189_save(any, window, cx, p, how, &step);
    vt3189_settled(any, window, cx, p, &step).await;
    check(
        fake.body(&name) == "more unsent base\n",
        &format!(
            "visual-test {LABEL} {step}: 続けて保存しても送り直した編集が消えない（SSH 先 = {:?}）",
            fake.body(&name)
        ),
    );
}

fn vt3189_dump(any: AnyWindowHandle, cx: &mut AsyncApp, name: &str) {
    if let Ok(dir) = std::env::var("TAKO_VISUAL_DUMP_DIR") {
        if let Some((frame, _)) = capture_frame(any, cx) {
            let _ = std::fs::create_dir_all(&dir);
            let _ = frame.save(std::path::Path::new(&dir).join(name));
        }
    }
}

pub(super) async fn save_button_3189_visual(
    any: AnyWindowHandle,
    window: WindowHandle<TakoApp>,
    cx: &mut AsyncApp,
) {
    inject_section_failure(LABEL);
    // 本物の SSH 先へ繋がない: 素材の置き場と、ssh / sftp の実体が偽物であることを先に確かめる
    let Some(dir) = std::env::var_os("TAKO_3189_FAKE_DIR").map(std::path::PathBuf::from) else {
        fail(&format!(
            "visual-test {LABEL}: TAKO_3189_FAKE_DIR が無い（本物の ssh へ繋ぎうるので始めない。\
             scripts/test-remote-save-button-3189.sh から走らせる）"
        ));
    };
    let stubs = std::env::var("TAKO_3189_FAKE_BIN").unwrap_or_default();
    let bins = [
        tako_core::remote_fs::ssh_bin(),
        tako_core::remote_fs::sftp_bin(),
    ];
    check(
        !stubs.is_empty()
            && bins
                .iter()
                .all(|b| b.as_deref().is_some_and(|b| b.starts_with(&stubs))),
        &format!("visual-test {LABEL}: ssh / sftp の実体が偽物でない（{bins:?}）ので始めない"),
    );
    let fake = Vt3189Fake { dir };
    let anchor = ensure_fresh_scene(window, cx, LABEL).await;
    let _ = window.update(cx, |app, _, cx| {
        app.drawer_visible = false;
        app.panel_visible = false;
        cx.notify();
    });
    let tmp = std::env::temp_dir().join(format!("tako-visual-{LABEL}-{}", std::process::id()));
    remove_on_fail(&tmp);
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(tmp.join("src")).expect("visual-test save-button-3189 の一時 dir");

    // ① SSH 先のファイルを編集して「保存」を押すと、SSH 先の中身が変わる
    fake.write("a.txt", "one\n");
    let a = vt3189_open_remote(any, window, cx, anchor, "a.txt").await;
    check(
        vt3189_button(any, window, cx, a).is_none(),
        &format!("visual-test {LABEL} ①: 未編集なら「保存」ボタンは出ない"),
    );
    vt3189_edit(window, cx, a, "A1 ");
    vt3189_dump(any, cx, "save-button-3189-1-dirty.png");
    vt3189_save(any, window, cx, a, Vt3189How::Button, "①");
    vt3189_settled(any, window, cx, a, "①").await;
    let seen = vt3189_seen(window, cx, a);
    println!(
        "TAKO_VISUAL_PIXEL: {LABEL} ① body={:?} seen={seen:?}",
        fake.body("a.txt")
    );
    vt3189_dump(any, cx, "save-button-3189-1-saved.png");
    check(
        fake.body("a.txt") == "A1 one\n",
        &format!(
            "visual-test {LABEL} ①: 「保存」ボタンで SSH 先の中身が変わる（SSH 先 = {:?}・見出し = {:?}）",
            fake.body("a.txt"),
            seen.message
        ),
    );
    check(
        seen.push == "saved" && !seen.dirty,
        &format!("visual-test {LABEL} ①: 書き戻しが saved になり未保存が解ける（{seen:?}）"),
    );
    // ⌘S でも同じ形になる（文面・状態）
    vt3189_edit(window, cx, a, "A2 ");
    vt3189_save(any, window, cx, a, Vt3189How::CmdS, "① ⌘S");
    vt3189_settled(any, window, cx, a, "① ⌘S").await;
    let by_key = vt3189_seen(window, cx, a);
    check(
        fake.body("a.txt") == "A2 A1 one\n" && by_key == seen,
        &format!(
            "visual-test {LABEL} ①: ⌘S と同じ見え方になる（ボタン = {seen:?} / ⌘S = {by_key:?}）"
        ),
    );

    // ② 送れないとき: 失敗の表示と退避が ⌘S と同じ。相手は元のまま
    fake.write("fail.txt", "base\n");
    let f = vt3189_open_remote(any, window, cx, a, "fail.txt").await;
    let path = format!("{REMOTE_DIR}/fail.txt");
    let mut failures = Vec::new();
    for how in [Vt3189How::CmdS, Vt3189How::Button] {
        let step = format!("② {how:?}");
        fake.flag("fail-put", Some("1"));
        vt3189_edit(window, cx, f, "x");
        let want = vt3189_text(window, cx, f);
        let before = fake.body("fail.txt");
        vt3189_save(any, window, cx, f, how, &step);
        vt3189_settled(any, window, cx, f, &step).await;
        let seen = vt3189_seen(window, cx, f);
        let kept = tako_core::remote_fs::pending_body(HOST, &path)
            .map(|b| String::from_utf8_lossy(&b).into_owned());
        println!("TAKO_VISUAL_PIXEL: {LABEL} {step} seen={seen:?} pending={kept:?}");
        check(
            fake.body("fail.txt") == before,
            &format!("visual-test {LABEL} {step}: 送れなければ SSH 先は元のまま"),
        );
        check(
            seen.push.starts_with("failed/"),
            &format!("visual-test {LABEL} {step}: 失敗として見える（{seen:?}）"),
        );
        check(
            kept.as_deref() == Some(want.as_str()),
            &format!("visual-test {LABEL} {step}: 書きたかった内容が退避される（{kept:?}）"),
        );
        failures.push(seen);
        // #3200: 未保存の印は解けているが、送れていない間は見出しのボタンが残る。編集を足さずに押し直すと送れる
        check(
            vt3189_button(any, window, cx, f).is_some(),
            &format!("visual-test {LABEL} {step}: 送れなかった後も見出しから送り直せる（#3200）"),
        );
        vt3189_dump(any, cx, &format!("save-button-3189-2-unsent-{how:?}.png"));
        fake.flag("fail-put", None);
        vt3189_save(any, window, cx, f, how, &step);
        vt3189_settled(any, window, cx, f, &step).await;
        check(
            fake.body("fail.txt") == vt3189_text(window, cx, f)
                && !tako_core::remote_fs::has_pending(HOST, &path)
                && vt3189_seen(window, cx, f).push == "saved",
            &format!("visual-test {LABEL} {step}: 送れるようになれば書けて、退避が消える"),
        );
        check(
            vt3189_button(any, window, cx, f).is_none(),
            &format!("visual-test {LABEL} {step}: 送れたらボタンは消える（#3200）"),
        );
    }
    check(
        failures[0] == failures[1],
        &format!("visual-test {LABEL} ②: 失敗の見え方が ⌘S と同じ（{failures:?}）"),
    );
    vt3189_dump(any, cx, "save-button-3189-2-after-fail.png");

    // ③ 送っている途中で押す: 終わってから最新の本文を 1 回だけ押し直す（⌘S と同じ）
    fake.write("busy.txt", "base\n");
    let b = vt3189_open_remote(any, window, cx, f, "busy.txt").await;
    fake.clear_puts();
    fake.flag("slow-put", Some("2"));
    vt3189_edit(window, cx, b, "1");
    vt3189_save(any, window, cx, b, Vt3189How::Button, "③ 1 回目");
    vt3189_until(
        cx,
        "③: 1 回目を送っている途中になる（素材の前提）",
        || fake.putting(),
    )
    .await;
    vt3189_edit(window, cx, b, "2");
    vt3189_save(any, window, cx, b, Vt3189How::Button, "③ 途中の 1 回");
    vt3189_edit(window, cx, b, "3");
    vt3189_save(any, window, cx, b, Vt3189How::Button, "③ 途中の 2 回目");
    vt3189_settled(any, window, cx, b, "③").await;
    fake.flag("slow-put", None);
    println!(
        "TAKO_VISUAL_PIXEL: {LABEL} ③ puts={:?} seen={:?}",
        fake.puts(),
        vt3189_seen(window, cx, b)
    );
    check(
        fake.puts() == ["1base\\n", "321base\\n"] && fake.body("busy.txt") == "321base\n",
        &format!(
            "visual-test {LABEL} ③: 途中で押した分は、終わってから最新の本文を 1 回だけ送る（{:?}）",
            fake.puts()
        ),
    );

    // ④ 続けて 2 回押す: 最新の本文だけが送られる。送れないときも内容は退避に残る。
    // 1 回目で「保存」が消えて「編集中」がその位置へ動くので、2 回目はそちらに当たって編集モードを抜ける
    // （#3189 の前からの並び。ここでは縛らず、観測だけ残す）
    let busy = format!("{REMOTE_DIR}/busy.txt");
    for refused in [false, true] {
        let step = if refused {
            "④ 送れない"
        } else {
            "④ 送れる"
        };
        fake.clear_puts();
        fake.flag("fail-put", refused.then_some("1"));
        vt3189_edit(window, cx, b, "4");
        let want = vt3189_text(window, cx, b);
        let before = fake.body("busy.txt");
        vt3189_double_press(any, window, cx, b, step);
        vt3189_settled(any, window, cx, b, step).await;
        fake.flag("fail-put", None);
        let seen = vt3189_seen(window, cx, b);
        let editing = window
            .update(cx, |app, _, _| {
                app.preview_edits.get(&b).is_some_and(|e| e.editing)
            })
            .unwrap_or_default();
        let kept = tako_core::remote_fs::pending_body(HOST, &busy)
            .map(|b| String::from_utf8_lossy(&b).into_owned());
        println!(
            "TAKO_VISUAL_PIXEL: {LABEL} {step} puts={:?} editing={editing} pending={kept:?} seen={seen:?}",
            fake.puts()
        );
        if refused {
            check(
                fake.body("busy.txt") == before
                    && kept.as_deref() == Some(want.as_str())
                    && seen.push.starts_with("failed/"),
                &format!(
                    "visual-test {LABEL} {step}: 続けて 2 回押しても、送れなかった内容は退避に残る（{kept:?} / {seen:?}）"
                ),
            );
        } else {
            let line = want.replace('\n', "\\n");
            check(
                fake.body("busy.txt") == want
                    && fake.puts().iter().all(|p| *p == line)
                    && seen.push == "saved"
                    && !seen.dirty,
                &format!(
                    "visual-test {LABEL} {step}: 続けて 2 回押しても最新の本文だけが送られる（{seen:?}）"
                ),
            );
        }
        vt3189_start_edit(window, cx, b);
    }
    // 退避を片付ける（書けたらそれより前の退避は消える = #3191）
    vt3189_edit(window, cx, b, "5");
    vt3189_save(any, window, cx, b, Vt3189How::Button, "④ 後始末");
    vt3189_settled(any, window, cx, b, "④ 後始末").await;
    check(
        fake.body("busy.txt") == vt3189_text(window, cx, b)
            && !tako_core::remote_fs::has_pending(HOST, &busy),
        &format!("visual-test {LABEL} ④: 次に書けたら退避が消える"),
    );

    // ⑤ 競合: 相手が外で変わったら断られて帯が出る。競合が出ている間に押しても上書きしない
    fake.write("busy.txt", "changed outside\n");
    vt3189_edit(window, cx, b, "6");
    vt3189_save(any, window, cx, b, Vt3189How::Button, "⑤ 1 回目");
    vt3189_settled(any, window, cx, b, "⑤ 1 回目").await;
    let first = vt3189_seen(window, cx, b);
    vt3189_edit(window, cx, b, "7");
    vt3189_save(any, window, cx, b, Vt3189How::Button, "⑤ 競合中");
    vt3189_settled(any, window, cx, b, "⑤ 競合中").await;
    let second = vt3189_seen(window, cx, b);
    vt3189_edit(window, cx, b, "8");
    vt3189_save(any, window, cx, b, Vt3189How::CmdS, "⑤ 競合中の ⌘S");
    vt3189_settled(any, window, cx, b, "⑤ 競合中の ⌘S").await;
    let by_key = vt3189_seen(window, cx, b);
    println!("TAKO_VISUAL_PIXEL: {LABEL} ⑤ first={first:?} second={second:?} by_key={by_key:?}");
    vt3189_dump(any, cx, "save-button-3189-5-conflict.png");
    check(
        fake.body("busy.txt") == "changed outside\n",
        &format!("visual-test {LABEL} ⑤: 競合中に押しても SSH 先の変更を上書きしない"),
    );
    check(
        first.conflict == Some((true, 1)) && second.conflict == Some((true, 1)),
        &format!(
            "visual-test {LABEL} ⑤: SSH 先の競合として知らせ、知らせは 1 回だけ（{first:?} / {second:?}）"
        ),
    );
    check(
        [&first, &second, &by_key].iter().all(|s| s.message.is_none()),
        &format!(
            "visual-test {LABEL} ⑤: 競合が解けていない間は「保存しました」を出さない（#3200。{first:?} / {second:?} / {by_key:?}）"
        ),
    );
    check(
        second == by_key,
        &format!(
            "visual-test {LABEL} ⑤: 競合中に押した見え方が ⌘S と同じ（ボタン = {second:?} / ⌘S = {by_key:?}）"
        ),
    );
    notify_and_draw(any, window, cx);
    let overwrite = window
        .update(cx, |app, _, _| {
            app.panel_click_probe_bounds
                .borrow()
                .get(&format!("preview-conflict-overwrite-{}", b.as_u64()))
                .copied()
        })
        .ok()
        .flatten()
        .unwrap_or_else(|| {
            fail(&format!(
                "visual-test {LABEL} ⑤: 帯の「上書き保存」が描かれない"
            ))
        });
    click_at(any, cx, overwrite.center());
    vt3189_settled(any, window, cx, b, "⑤ 上書き").await;
    let seen = vt3189_seen(window, cx, b);
    check(
        fake.body("busy.txt") == vt3189_text(window, cx, b)
            && seen.conflict.is_none()
            && seen.push == "saved",
        &format!(
            "visual-test {LABEL} ⑤: 帯の「上書き保存」は SSH 先まで上書きして競合が解ける（{seen:?}）"
        ),
    );

    // ⑧ 前の起動で送れなかった保存（#3200）: 開き直した本文は SSH 先の版で、送れなかった編集は退避にしか無い。
    // 編集せずにボタン / ⌘S を押すと、本文ではなく退避を送り、送った中身が画面に出る
    for how in [Vt3189How::Button, Vt3189How::CmdS] {
        vt3189_stale(any, window, cx, &fake, b, how).await;
    }
    // ⑨ 送り直しの途中でペインを別のファイルへ差し替える（#3205）: 途中で保存した中身は捨てず、送れていないことは
    // 通知欄に出す
    let swap = tmp.join("swap.txt");
    std::fs::write(&swap, "swap\n").expect("差し替える相手");
    for left in [
        Vt3189Left::Sent,
        Vt3189Left::SavedThenSent,
        Vt3189Left::SavedThenRefused,
    ] {
        vt3189_left(any, window, cx, &fake, b, &swap, left).await;
    }
    // プレビューは 1 枚を使い回すので、⑥ の相手を開き直す
    let b = vt3189_open_remote(any, window, cx, b, "busy.txt").await;

    // ⑥ フォーカスが別のペインにあっても、押したペインのファイルが保存される（ローカルの対照も兼ねる）
    let plain = tmp.join("plain.txt");
    std::fs::write(&plain, "local\n").expect("ローカルの素材");
    let local = vt3189_open_local(any, window, cx, anchor, &plain).await;
    check(
        local != b,
        &format!("visual-test {LABEL} ⑥: 別のペインに開く（素材の前提）"),
    );
    let local_puts = fake.puts().len();
    vt3189_edit(window, cx, b, "9");
    vt3189_edit(window, cx, local, "L1 ");
    vt3189_focus(window, cx, local);
    vt3189_save(any, window, cx, b, Vt3189How::Button, "⑥ SSH 先");
    vt3189_settled(any, window, cx, b, "⑥ SSH 先").await;
    let focused = window
        .update(cx, |app, _, _| app.focused_pane())
        .unwrap_or(anchor);
    let disk = || std::fs::read_to_string(&plain).unwrap_or_default();
    println!(
        "TAKO_VISUAL_PIXEL: {LABEL} ⑥ remote={:?} local={:?} focused_is_local={}",
        fake.body("busy.txt"),
        disk(),
        focused == local
    );
    check(
        fake.body("busy.txt") == vt3189_text(window, cx, b),
        &format!("visual-test {LABEL} ⑥: 押したペイン（フォーカスは別）の SSH 先が変わる"),
    );
    check(
        focused == local && disk() == "local\n" && vt3189_seen(window, cx, local).dirty,
        &format!("visual-test {LABEL} ⑥: フォーカスのある別のペインは保存されず未保存のまま"),
    );
    vt3189_dump(any, cx, "save-button-3189-6-other-focused.png");
    // ローカルのファイルのボタン（フォーカスは SSH 先のペイン）: 写しではなく本物のファイルへ書く
    vt3189_focus(window, cx, b);
    vt3189_save(any, window, cx, local, Vt3189How::Button, "⑥ ローカル");
    let seen = vt3189_seen(window, cx, local);
    println!(
        "TAKO_VISUAL_PIXEL: {LABEL} ⑥ ローカル disk={:?} seen={seen:?}",
        disk()
    );
    check(
        disk() == "L1 local\n"
            && !seen.dirty
            && seen.push == "idle"
            && seen.message.as_deref() == Some(crate::ui_text::preview::saved_message()),
        &format!("visual-test {LABEL} ⑥: ローカルの「保存」は従来どおり（{seen:?}）"),
    );
    check(
        fake.puts().len() == local_puts + 1,
        &format!("visual-test {LABEL} ⑥: ローカルの保存は SSH 先へ何も送らない"),
    );

    // ⑦ 保存時整形が ON なら、ボタンでも整形してから保存する（偽サーバは行末の空白を消す）。
    // 整形できないとき（broken.rs = 偽サーバが断る）は ⌘S と同じく、そのまま保存して理由を出す
    let server_bin = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|d| d.to_path_buf()))
        .map(|d| d.join(format!("tako-lsp-fake{}", std::env::consts::EXE_SUFFIX)))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| {
            fail(&format!(
                "visual-test {LABEL}: 偽サーバが無い（cargo build -p tako-control --bin tako-lsp-fake を先に）"
            ))
        });
    std::fs::write(tmp.join("Cargo.toml"), "[package]\nname = \"v\"\n").expect("Cargo.toml");
    let rs = tmp.join("src").join("main.rs");
    std::fs::write(&rs, "fn main() {}\n").expect("main.rs");
    let broken = tmp.join("src").join("broken.rs");
    std::fs::write(&broken, "fn broken() {}\n").expect("broken.rs");
    let rules = tmp.join("format-rules.json");
    std::fs::write(
        &rules,
        r#"[{"uri_suffix":"broken.rs","error":{"code":-32603,"message":"fake3189 refuses"}}]"#,
    )
    .expect("偽サーバの整形の規則");
    // 言語サーバへ引き継がれる（節の終わりで戻す）
    std::env::set_var("TAKO_LSP_FAKE_FORMAT", &rules);
    let server = vt_lsp_override(window, cx, vt_lsp_server_of(&rs), Some(&server_bin));
    let set_on = |cx: &mut AsyncApp, on: bool| {
        // 設定ファイルは書かない（実行中の値だけ）。前の回の注記も消す
        let _ = window.update(cx, |app, _, _| {
            app.lsp_format_on_save = on;
            app.lsp_goto.status = None;
        });
    };
    let code = vt3189_open_local(any, window, cx, b, &rs).await;
    let refused = vt3189_open_local(any, window, cx, local, &broken).await;
    let mut shapes = Vec::new();
    for (code, rs, how, on) in [
        (code, &rs, Vt3189How::CmdS, true),
        (code, &rs, Vt3189How::Button, true),
        (code, &rs, Vt3189How::Button, false),
        (refused, &broken, Vt3189How::CmdS, true),
        (refused, &broken, Vt3189How::Button, true),
    ] {
        let formats = on && code != refused;
        let step = format!(
            "⑦ {how:?} on={on}{}",
            if code == refused {
                " サーバが断る"
            } else {
                ""
            }
        );
        set_on(cx, on);
        vt3189_edit(window, cx, code, "// note   \n");
        let typed = vt3189_text(window, cx, code);
        // ボタンはフォーカスの無いペインを押す（⌘S はフォーカスのあるペインが相手）
        vt3189_focus(window, cx, b);
        vt3189_save(any, window, cx, code, how, &step);
        let saved = wait_for_drawn_state(
            window,
            any,
            cx,
            &format!("visual-test {LABEL} {step}: 保存の終わり"),
            state_wait_budget(Duration::from_secs(30), machine_busy()),
            move |app| {
                app.lsp_format.pending.is_none()
                    && app.preview_edits.get(&code).is_some_and(|e| !e.dirty())
            },
        )
        .await;
        check(saved, &format!("visual-test {LABEL} {step}: 保存が終わる"));
        let disk = std::fs::read_to_string(rs).unwrap_or_default();
        let note = window
            .update(cx, |app, _, _| {
                app.lsp_goto
                    .status
                    .as_ref()
                    .map(|(pane, text, error, _)| (*pane == code, text.clone(), *error))
            })
            .ok()
            .flatten();
        println!("TAKO_VISUAL_PIXEL: {LABEL} {step} disk={disk:?} note={note:?}");
        let formatted: String = typed
            .lines()
            .map(|l| format!("{}\n", l.trim_end()))
            .collect();
        let want = if formats { &formatted } else { &typed };
        check(
            &disk == want,
            &format!("visual-test {LABEL} {step}: ディスクの中身（{disk:?} / 期待 {want:?}）"),
        );
        shapes.push(note);
    }
    check(
        shapes[0].as_ref().map(|s| s.0) == Some(true),
        &format!("visual-test {LABEL} ⑦: ⌘S の整形の注記が保存したペインに出る（{shapes:?}）"),
    );
    check(
        shapes[0] == shapes[1] && shapes[2].is_none(),
        &format!("visual-test {LABEL} ⑦: 整形の注記が ⌘S と同じで、OFF なら出ない（{shapes:?}）"),
    );
    check(
        shapes[3] == shapes[4]
            && shapes[4]
                .as_ref()
                .is_some_and(|(here, text, _)| *here && text.contains("fake3189 refuses")),
        &format!(
            "visual-test {LABEL} ⑦: 整形できないときも ⌘S と同じ理由を出して保存する（{shapes:?}）"
        ),
    );
    set_on(cx, false);
    vt_lsp_override(window, cx, server, None);
    std::env::remove_var("TAKO_LSP_FAKE_FORMAT");

    println!(
        "TAKO_VISUAL_3189: remote / fail / busy / double / conflict / stale / left / focus / local / format OK"
    );
    let _ = window.update(cx, |app, _, cx| {
        for pane in [a, f, b, local, code, refused] {
            app.preview_edits.remove(&pane);
        }
        cx.notify();
    });
    let _ = std::fs::remove_dir_all(&tmp);
}
