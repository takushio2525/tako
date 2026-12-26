//! **#3205 の番犬**: プレビューのペインの中身を差し替えたとき、前のファイルの SSH 先を持ち越さない。
//!
//! ## なぜ縛るのか
//!
//! SSH 先のファイルのプレビューは手元の写しを映し、「SSH 先のどのファイルか」はペインの側の印
//! （`preview_remote_origins`）が持つ。保存はこの印を見て書き戻す先を決める。修正前は `set_preview` が印を残したまま
//! 中身だけを替えていたので、ローカルのファイルの保存が、前に開いていた SSH 先のファイルを上書きした（応答は「保存済み」）。
//! 印は別の表なので、中身を入れる口を足したときに決め直しを忘れても型では気づけない。
//!
//! ## 何を確かめるか（逆戻りは file:line を名指して落とす）
//!
//! 1. ペインへ中身を入れる `previews.insert(` は表（[`INSERTS`]）の関数だけ。別のファイルへ替わりうる口は、
//!    同じ関数の中で続けて `settle_remote_origin(` を呼ぶ
//! 2. 決め直し（`settle_remote_origin`）は、映しているファイルのパスで写しの表を引き、写しでなければ印・読み取り専用・
//!    書き戻しの状態の 3 つを外す。写しへ戻ったときは印を付け直す
//! 3. 印を付ける口（`set_preview_remote_origin`）は、写しの表へ覚える（忘れると、ジャンプ履歴で戻った後の保存が
//!    手元の写しで終わる）
//! 4. 書き戻しの結果をペインへ反映するのは、そのペインがまだ同じ SSH 先を映しているときだけ。背景の書き戻し
//!    （⌘S・ボタン・自動保存）も同じ着地（`land_preview_push`）を通る
//! 5. 書き戻しの途中に入った 2 回目の保存（`remote_push_again` → `remote_repush_pending`）に触るのは、入れる・着地で拾う・
//!    流す関数（[`WAITING_SAVE_TOUCHERS`]）だけ。前の起動の退避の送り直しの着地（#3200）は、拾った保存を送るか退避する。ペインを閉じる片付けで捨てると、「保存しました」と言った中身が
//!    送られず、退避にも残らない
//!
//! 6. 起動時の復元も、写しを映したら続けて印を決め直す（#3208。印はプロセスの中だけなので、忘れると再起動の後の
//!    保存が手元の写しで終わるのに「保存済み」と答える）。どの SSH 先か分からない写しは、編集の開始も保存も断る
//!
//! 動きそのものは `scripts/test-remote-origin-carryover-3205.sh` と、再起動をまたぐ
//! `scripts/test-restored-remote-origin-3208.sh`（隔離 GUI・偽の ssh / sftp）が見る

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const MAIN: &str = "crates/tako-app/src/main.rs";
const APP_DIR: &str = "crates/tako-app/src";
const SAVE_UI: &str = "crates/tako-app/src/remote_save_ui.rs";

/// ペインへ中身を入れてよい関数（ファイル・関数・印を決め直すか・決め直さなくてよい理由）
const INSERTS: &[(&str, &str, bool, &str)] = &[
    (MAIN, "set_preview", true, ""),
    // 起動時の復元（#3208。前の印は無いが、写しなら付け直す）
    (MAIN, "new", true, ""),
    (
        MAIN,
        "restore_rendered_preview",
        false,
        "編集していた本文の描き直し（パスは編集セッションのもの）",
    ),
    (
        "crates/tako-app/src/sidebar.rs",
        "toggle_preview_mode",
        false,
        "表示の切り替え（パスは映しているもの）",
    ),
    (
        "crates/tako-app/src/sidebar.rs",
        "spawn_preview_load",
        false,
        "読み込みの着地（同じパスを読み込み中のときだけ）",
    ),
    (
        "crates/tako-app/src/sidebar.rs",
        "spawn_md_resume",
        false,
        "描き直しの着地（積んだ表示がまだ出ているときだけ）",
    ),
    (
        "crates/tako-app/src/sidebar.rs",
        "apply_preview_reload",
        false,
        "外部変更の読み直し（同じパスのときだけ）",
    ),
];

/// 結果をペインへ反映する口（`apply_remote_push_result`）を呼んでよい関数
const RESULT_CALLERS: &[(&str, &str)] = &[
    // CLI / MCP の保存（背景の段）と GUI の背景の書き戻しの着地。映しているファイルを確かめてから
    (MAIN, "land_preview_push"),
    // 同期の腕（同じ関数の中で宛先を引いて、そのまま待つ = 間に差し替わらない）
    (MAIN, "push_preview_remote_sync"),
    // 送り直しの結果（宛先を映しているペインだけを `panes_with_unsent` で選ぶ）
    ("crates/tako-app/src/ssh_folders.rs", "apply_resent_pending"),
    // 前の起動の退避の送り直しの着地（#3200）。映しているファイルを確かめてから
    (SAVE_UI, "land_stale_resend"),
];

/// 送り終えるのを待っている 2 回目の保存に触ってよい関数
const WAITING_SAVE_TOUCHERS: &[(&str, &str)] = &[
    // 入れる（同じペイン・同じ宛先の前の待ちは、後の保存が置き換える）
    (MAIN, "push_preview_remote_async"),
    // 1 回目の着地で拾う（ペインが閉じた・別のファイルへ移った後でも）
    (MAIN, "land_preview_push"),
    // 流す
    (MAIN, "drain_remote_repush"),
    // 前の起動の退避を送り直している間に入った保存を拾う（#3200）
    (SAVE_UI, "land_stale_resend"),
];
const WAITING_SAVES: &[&str] = &[".remote_push_again", ".remote_repush_pending"];

// 本番コードの範囲取りは 1 実装（#1420）。切らずにテスト領域だけを潰すので行番号はずれない
#[path = "common/production_range.rs"]
mod production_range;

// 関数の本体を探す幅。main.rs の残り全部を毎回眺め直さない（#3129 / #3130 と同じ理由）
#[path = "common/byte_window.rs"]
mod byte_window;
const BODY_WINDOW: usize = 20_000;
/// 中身を入れてから印を決め直すまでの幅（間に置けるのは説明の数行だけ）
const SETTLE_WINDOW: usize = 700;

#[derive(Clone)]
struct Source {
    rel: String,
    code: String,
}

/// tako-app の製品コード（印と中身に触るファイルだけ。セルフテストは外す）。1 回だけ読む
fn app_sources() -> &'static [Source] {
    static S: OnceLock<Vec<Source>> = OnceLock::new();
    S.get_or_init(|| {
        fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    if path.file_name().is_some_and(|n| n != "self_test") {
                        walk(&path, out);
                    }
                } else if path.extension().is_some_and(|e| e == "rs") {
                    out.push(path);
                }
            }
        }
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .expect("リポジトリルート");
        let mut files = Vec::new();
        walk(&root.join(APP_DIR), &mut files);
        files.sort();
        files
            .iter()
            .filter_map(|p| {
                let src = std::fs::read_to_string(p).unwrap();
                // 触る名前がどれも無いファイルは、コメントを潰す前に外す
                [
                    "previews.insert(",
                    "previews\n",
                    "apply_remote_push_result(",
                    WAITING_SAVES[0],
                    WAITING_SAVES[1],
                ]
                .iter()
                .any(|n| src.contains(n))
                .then(|| {
                    let rel = p
                        .strip_prefix(&root)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/");
                    Source {
                        code: production_range::code_view::without_comments(
                            &production_range::production(&src, &rel),
                        ),
                        rel,
                    }
                })
            })
            .collect()
    })
}

fn line_at(src: &str, at: usize) -> usize {
    src[..at].matches('\n').count() + 1
}

/// 位置 `at` を囲む関数の名前
fn enclosing_fn(src: &str, at: usize) -> &str {
    src[..at]
        .lines()
        .rev()
        .find_map(tako_core::source_scan::fn_head_name)
        .unwrap_or("(ファイル先頭)")
}

/// `previews` へ入れる所（`.insert(` が次の行へ折り返した形も拾う。`pinned_previews` のような別の名前は除く）
fn preview_inserts(src: &str) -> Vec<usize> {
    src.match_indices("previews")
        .map(|(i, _)| i)
        .filter(|i| {
            !src[..*i]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_alphanumeric() || c == '_')
                && src[i + "previews".len()..]
                    .trim_start()
                    .starts_with(".insert(")
        })
        .collect()
}

/// 関数 `name` の本体の範囲（文字列の中の括弧は数えない）
fn body_of(src: &Source, name: &str) -> Result<(usize, usize), String> {
    let missing = || {
        format!(
            "{}:1 `fn {name}(` が無い（走査の空振り。改名したら番犬も直す）",
            src.rel
        )
    };
    let from = src.code.find(&format!("fn {name}(")).ok_or_else(missing)?;
    let view = production_range::code_view_of(byte_window::after(&src.code, from, BODY_WINDOW));
    let mut depth = 0usize;
    let mut start = None;
    for (i, b) in view.bytes().enumerate() {
        match b {
            b'{' => {
                start.get_or_insert(from + i);
                depth += 1;
            }
            b'}' if start.is_some() => {
                depth -= 1;
                if depth == 0 {
                    return Ok((start.unwrap(), from + i));
                }
            }
            _ => {}
        }
    }
    Err(missing())
}

/// 関数 `name` の本体に `needles` がこの順に出る
fn require_order(out: &mut Vec<String>, src: &Source, name: &str, needles: &[&str], why: &str) {
    let (start, end) = match body_of(src, name) {
        Ok(span) => span,
        Err(e) => return out.push(e),
    };
    let mut from = start;
    for needle in needles {
        match src.code[from..end].find(needle) {
            Some(i) => from += i + needle.len(),
            None => {
                return out.push(format!(
                    "{}:{} `{name}` に `{needle}` が（この順で）無い。{why}（#3205）",
                    src.rel,
                    line_at(&src.code, start)
                ))
            }
        }
    }
}

/// 待っている 2 回目の保存に触る所
fn waiting_save_touches(src: &str) -> Vec<usize> {
    WAITING_SAVES
        .iter()
        .flat_map(|field| src.match_indices(field).map(|(at, _)| at))
        .collect()
}

fn scan(sources: &[Source]) -> Vec<String> {
    let mut out = Vec::new();
    for src in sources {
        for at in preview_inserts(&src.code) {
            let name = enclosing_fn(&src.code, at);
            let known = INSERTS
                .iter()
                .find(|(rel, f, ..)| *rel == src.rel && *f == name);
            if known.is_some_and(|(_, _, settles, _)| *settles)
                && !byte_window::after(&src.code, at, SETTLE_WINDOW)
                    .contains("settle_remote_origin(pane, path)")
            {
                out.push(format!(
                    "{}:{} `{name}` がペインへ中身を入れた後に `settle_remote_origin(pane, path)` を呼んでいない。SSH 先の\
                     写しなら、このペインの保存が手元の写しで終わるか、前の SSH 先へ書かれる（#3205 / #3208）",
                    src.rel,
                    line_at(&src.code, at)
                ));
            }
            if known.is_none() {
                out.push(format!(
                    "{}:{} `{name}` がペインへ中身を入れている。別のファイルへ替わるなら続けて `settle_remote_origin(` を呼び、\
                     番犬の表へ足す（呼ばないと、替えた後の保存が前の SSH 先へも書かれる。#3205）",
                    src.rel,
                    line_at(&src.code, at)
                ));
            }
        }
        for (at, _) in src.code.match_indices(".apply_remote_push_result(") {
            let name = enclosing_fn(&src.code, at);
            if !RESULT_CALLERS.contains(&(src.rel.as_str(), name)) {
                out.push(format!(
                    "{}:{} `{name}` が書き戻しの結果を直接ペインへ反映している。`land_preview_push` を通す（待つ間に別の\
                     ファイルへ差し替わっていると、そのファイルの結果として出る。#3205）",
                    src.rel,
                    line_at(&src.code, at)
                ));
            }
        }
        for at in waiting_save_touches(&src.code) {
            let name = enclosing_fn(&src.code, at);
            if !WAITING_SAVE_TOUCHERS.contains(&(src.rel.as_str(), name)) {
                out.push(format!(
                    "{}:{} `{name}` が、送り終えるのを待っている 2 回目の保存に触っている。捨てると「保存しました」と言った\
                     中身が送られず、退避にも残らない（ペインを閉じても着地が送る。#3205）",
                    src.rel,
                    line_at(&src.code, at)
                ));
            }
        }
    }
    let Some(main) = sources.iter().find(|s| s.rel == MAIN) else {
        out.push(format!("{MAIN}:1 が読めない（走査の空振り）"));
        return out;
    };
    require_order(
        &mut out,
        main,
        "set_preview",
        &[
            "previews.insert(pane, state)",
            "settle_remote_origin(pane, path)",
        ],
        "差し替えの後に印を決め直していない = このファイルの保存が前の SSH 先へも書かれる",
    );
    // #3208: どの SSH 先か分からない写しは、書く前に断る
    for (name, then) in [
        ("save_preview_local", "edit.buffer.save()"),
        ("set_preview_editing_local", "preview_edits.insert("),
    ] {
        require_order(
            &mut out,
            main,
            name,
            &[
                "preview_remote_unknown.contains(&pane_id)",
                "return Err(",
                then,
            ],
            "どの SSH 先か分からない写しを断っていない = 手元の写しへ書けただけで「保存済み」と答える",
        );
    }
    require_order(
        &mut out,
        main,
        "settle_remote_origin",
        &[
            "remote_copies.find(shown)",
            "origin_of_copy(shown",
            "set_preview_remote_origin(pane, copy.remote, copy.read_only)",
            "preview_remote_origins.remove(&pane)",
            "preview_remote_read_only.remove(&pane)",
            "preview_remote_push.remove(&pane)",
        ],
        "映しているファイルから印・読み取り専用・書き戻しの状態を決め直していない",
    );
    require_order(
        &mut out,
        main,
        "set_preview_remote_origin",
        &[
            ".remember(&shown.path",
            "preview_remote_origins.insert(pane, remote)",
        ],
        "写しの表へ覚えていない = ジャンプ履歴で写しへ戻った後の保存が手元の写しで終わる",
    );
    require_order(
        &mut out,
        main,
        "land_preview_push",
        &[
            ".remote_push_again",
            "remote_repush_pending.extend(again)",
            "if !self.pane_shows_remote(pane, &pushed.remote)",
            "return",
            "apply_remote_push_result(",
        ],
        "待たせた 2 回目の保存を先に拾っていないか、まだ同じ SSH 先を映しているかを確かめずに結果を反映している",
    );
    require_order(
        &mut out,
        main,
        "start_remote_push",
        &["push.run()", "land_preview_push(&pushed)"],
        "背景の書き戻しの結果が、CLI / MCP と同じ着地を通っていない",
    );
    let Some(save_ui) = sources.iter().find(|s| s.rel == SAVE_UI) else {
        out.push(format!("{SAVE_UI}:1 が読めない（走査の空振り）"));
        return out;
    };
    require_order(
        &mut out,
        save_ui,
        "land_stale_resend",
        &[
            ".remote_push_again",
            "pane_shows_remote(pane_id, remote)",
            "start_remote_push(push, cx)",
            "push.ticket.stash(",
            "if here",
            "apply_remote_push_result(",
        ],
        "送り直しの間に入った保存を送りも退避もしていないか、まだ同じ SSH 先を映しているかを確かめずに結果を反映している",
    );
    out
}

#[test]
fn issue3205_差し替えで前のファイルのssh先を持ち越さない() {
    let found = scan(app_sources());
    assert!(
        found.is_empty(),
        "プレビューの差し替えが前の SSH 先を持ち越しうる:\n{}",
        found.join("\n")
    );
}

#[test]
fn issue3205_走査が空振りしていない() {
    for (rel, name, swaps, why) in INSERTS {
        let src = app_sources().iter().find(|s| s.rel == *rel).unwrap();
        assert!(
            preview_inserts(&src.code)
                .into_iter()
                .any(|at| enclosing_fn(&src.code, at) == *name),
            "表の `{name}`（{rel}）が中身を入れていない（消えたなら表からも外す）"
        );
        assert!(*swaps || !why.is_empty(), "`{name}` に替わらない理由が無い");
    }
    for (rel, name) in RESULT_CALLERS {
        let src = app_sources().iter().find(|s| s.rel == *rel).unwrap();
        assert!(
            src.code
                .match_indices(".apply_remote_push_result(")
                .any(|(at, _)| enclosing_fn(&src.code, at) == *name),
            "表の `{name}`（{rel}）が結果を反映していない（消えたなら表からも外す）"
        );
    }
    for (rel, name) in WAITING_SAVE_TOUCHERS {
        let src = app_sources().iter().find(|s| s.rel == *rel).unwrap();
        assert!(
            waiting_save_touches(&src.code)
                .into_iter()
                .any(|at| enclosing_fn(&src.code, at) == *name),
            "表の `{name}`（{rel}）が待っている保存に触っていない（消えたなら表からも外す）"
        );
    }
    // 折り返した形も拾い、別の名前の尻尾は数えない
    assert_eq!(preview_inserts("self.previews\n    .insert(a, b)"), vec![5]);
    assert!(preview_inserts("self.pinned_previews.insert(a)").is_empty());
}

/// 注入を当てた源で走査し、`want_in` の行を名指す指摘が出ることを確かめる
fn assert_named(rel: &str, from: &str, to: &str, want_in: &str) {
    let mut sources = app_sources().to_vec();
    let src = sources.iter_mut().find(|s| s.rel == rel).unwrap();
    assert!(src.code.contains(from), "注入の当て先が無い: {from}");
    src.code = src.code.replacen(from, to, 1);
    let line = line_at(&src.code, src.code.find(want_in).expect("名指す行がある"));
    let want = format!("{rel}:{line} ");
    let found = scan(&sources);
    assert!(
        found.iter().any(|f| f.starts_with(&want)),
        "注入を名指しできていない（期待 {want}）: {found:#?}"
    );
}

#[test]
fn issue3205_注入_差し替えで印を決め直さない修正前の形を名指す() {
    let mut sources = app_sources().to_vec();
    let main = sources.iter_mut().find(|s| s.rel == MAIN).unwrap();
    let call = "self.settle_remote_origin(pane, path);";
    assert!(main.code.contains(call), "注入の当て先が無い");
    main.code = main.code.replacen(call, "", 1);
    let (start, _) = body_of(main, "set_preview").unwrap();
    let want = format!("{MAIN}:{} ", line_at(&main.code, start));
    let found = scan(&sources);
    assert!(
        found.iter().any(|f| f.starts_with(&want)),
        "注入を名指しできていない（期待 {want}）: {found:#?}"
    );
}

#[test]
fn issue3208_注入_復元で印を付け忘れると名指す() {
    let mut sources = app_sources().to_vec();
    let main = sources.iter_mut().find(|s| s.rel == MAIN).unwrap();
    let call = "app.settle_remote_origin(pane, path);";
    assert!(main.code.contains(call), "注入の当て先が無い");
    main.code = main.code.replacen(call, "", 1);
    let insert = preview_inserts(&main.code)
        .into_iter()
        .find(|at| enclosing_fn(&main.code, *at) == "new")
        .expect("復元が中身を入れている");
    let want = format!("{MAIN}:{} ", line_at(&main.code, insert));
    let found = scan(&sources);
    assert!(
        found.iter().any(|f| f.starts_with(&want)),
        "注入を名指しできていない（期待 {want}）: {found:#?}"
    );
}

#[test]
fn issue3208_注入_ssh先が分からない写しを断らないと名指す() {
    for name in ["save_preview_local", "set_preview_editing_local"] {
        let mut sources = app_sources().to_vec();
        let main = sources.iter_mut().find(|s| s.rel == MAIN).unwrap();
        let (start, end) = body_of(main, name).unwrap();
        let gate = "preview_remote_unknown.contains(&pane_id)";
        let at = start + main.code[start..end].find(gate).expect("注入の当て先");
        main.code.replace_range(at..at + gate.len(), "never()");
        let want = format!("{MAIN}:{} ", line_at(&main.code, start));
        let found = scan(&sources);
        assert!(
            found.iter().any(|f| f.starts_with(&want)),
            "注入を名指しできていない（期待 {want}）: {found:#?}"
        );
    }
}

#[test]
fn issue3205_注入_中身を入れる口を足すと名指す() {
    let added = "self.previews.insert(pane, injected_3205);";
    assert_named(
        MAIN,
        "fn pane_shows_remote(",
        &format!("fn swap_in(&mut self) {{ {added} }}\n    fn pane_shows_remote("),
        added,
    );
}

#[test]
fn issue3205_注入_背景の書き戻しが結果を直接反映すると名指す() {
    let direct =
        "this.apply_remote_push_result(pushed.pane, &pushed.remote, pushed.result.clone())";
    assert_named(MAIN, "this.land_preview_push(&pushed)", direct, direct);
}

#[test]
fn issue3205_注入_ペインを閉じる片付けで待っている保存を捨てると名指す() {
    let mut sources = app_sources().to_vec();
    // 片付けの関数を持つファイルは、直した後は待ちに触らないので走査の対象に居ない。修正前の形を足して見る
    let rel = "crates/tako-app/src/preview_render.rs";
    let dropped = "self.remote_push_again.retain(|(pane, _), _| *pane != pane_id);";
    sources.retain(|s| s.rel != rel);
    sources.push(Source {
        rel: rel.into(),
        code: format!(
            "impl TakoApp {{\n    pub(crate) fn drop_preview_pane_state(&mut self, pane_id: PaneId) {{\n        {dropped}\n    }}\n}}\n"
        ),
    });
    let found = scan(&sources);
    assert!(
        found
            .iter()
            .any(|f| f.starts_with(&format!("{rel}:3 `drop_preview_pane_state` "))),
        "注入を名指しできていない: {found:#?}"
    );
}

#[test]
fn issue3205_注入_送り直しの間に入った保存を捨てると名指す() {
    for (kept, dropped) in [
        ("self.start_remote_push(push, cx);", "drop(push);"),
        (
            "push.ticket.stash(&push.bytes, &error)",
            "Ok::<(), String>(())",
        ),
    ] {
        let mut sources = app_sources().to_vec();
        let ui = sources.iter_mut().find(|s| s.rel == SAVE_UI).unwrap();
        assert!(ui.code.contains(kept), "注入の当て先が無い: {kept}");
        ui.code = ui.code.replacen(kept, dropped, 1);
        let (start, _) = body_of(ui, "land_stale_resend").unwrap();
        let want = format!("{SAVE_UI}:{} ", line_at(&ui.code, start));
        let found = scan(&sources);
        assert!(
            found.iter().any(|f| f.starts_with(&want)),
            "注入を名指しできていない（期待 {want}）: {found:#?}"
        );
    }
}

#[test]
fn issue3205_注入_写しの表へ覚えないと名指す() {
    let mut sources = app_sources().to_vec();
    let main = sources.iter_mut().find(|s| s.rel == MAIN).unwrap();
    assert!(
        main.code.contains(".remember(&shown.path"),
        "注入の当て先が無い"
    );
    main.code = main
        .code
        .replacen(".remember(&shown.path", ".find(&shown.path", 1);
    let (start, _) = body_of(main, "set_preview_remote_origin").unwrap();
    let want = format!("{MAIN}:{} ", line_at(&main.code, start));
    let found = scan(&sources);
    assert!(
        found.iter().any(|f| f.starts_with(&want)),
        "注入を名指しできていない（期待 {want}）: {found:#?}"
    );
}
