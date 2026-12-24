//! **#3200 の番犬**: SSH 先への保存の状態（送れていない / 途中 / 送れた / 読み取り専用）が、プレビューの見出しに出る。
//!
//! ## なぜ縛るのか
//!
//! #966 はこの表示をターミナルのペインの見出し（`render_pane_header`）へ足した。プレビューのペインは
//! `render_preview_pane` へ先に分かれてそこを通らないので、一度も描かれず、コンパイルもテストも通ったまま
//! 4 か月気づかれなかった。利用者には、送れていない保存が「保存できた」に見えていた。
//!
//! ## 何を確かめるか（逆戻りは file:line を名指して落とす）
//!
//! 1. プレビューの見出し（`render_preview_pane` の `preview-titlebar` の左の列）が、状態を引いて
//!    （`self.preview_remote_save_badge(`）描く（`render_remote_save_badge(`）。描くのはパスより前
//!    （狭いペインでは後ろの要素から切れる）
//! 2. ターミナルのペインの見出し（`render_pane_header`）は SSH 先への保存の状態を読まない（描かれない所に戻さない）
//! 3. 状態の文は `remote_save_ui.rs` の 1 か所だけが使う
//! 4. 送れていない間は、未保存でなくても「保存」ボタンが出る。押した先（`save_preview_from_gui`）は、前の起動の
//!    退避が残っていれば本文の保存より**先に**退避を送る（本文は SSH 先の版なので、保存すると退避ごと編集が消える）
//! 5. 手元の写しへ書けただけの所（`save_preview_local`）は SSH 先のファイルで「保存しました」と言わない。
//!    書き戻しの結果（`apply_remote_push_result`）は、成功と同じ色で出る一時の知らせ（`edit.message`）へ書かない
//!
//! 状態と文の対応は `remote_save_ui` の単体テスト、実際の画面は `scripts/test-remote-stale-pending-3191.sh`
//! （`SHOT_DIR` を渡すと窓を撮って文字を読む）が見る

use std::path::{Path, PathBuf};

const MAIN: &str = "crates/tako-app/src/main.rs";
const PREVIEW: &str = "crates/tako-app/src/preview_render.rs";
const BADGE: &str = "crates/tako-app/src/remote_save_ui.rs";
/// 状態の文（`ui_text::remote_folder`）
const TEXTS: &[&str] = &[
    "preview_unsent",
    "preview_unsent_short",
    "preview_unsent_hint",
    "preview_pushing",
    "preview_pushing_short",
    "preview_pushed",
    "preview_pushed_short",
    "preview_read_only_short",
    "preview_edited_while_resending",
];

// 本番コードの範囲取りは 1 実装（#1420）。切らずにテスト領域だけを潰すので行番号はずれない
#[path = "common/production_range.rs"]
mod production_range;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("リポジトリルート")
}

#[derive(Clone)]
struct Source {
    rel: String,
    code: String,
}

fn source(rel: &str) -> Source {
    let src = std::fs::read_to_string(repo_root().join(rel))
        .unwrap_or_else(|e| panic!("{rel} を読めない: {e}"));
    Source {
        rel: rel.to_string(),
        code: production_range::code_view::without_comments(&production_range::production(
            &src, rel,
        )),
    }
}

/// 状態の文を使うかもしれない tako-app の残りのソース（`MAIN` / `PREVIEW` / `BADGE` と、文の定義は除く）
fn others() -> Vec<Source> {
    let root = repo_root();
    let mut dirs = vec![root.join("crates/tako-app/src")];
    let mut out = Vec::new();
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                dirs.push(path);
                continue;
            }
            let rel = path.strip_prefix(&root).unwrap();
            let rel = rel.to_string_lossy().replace('\\', "/");
            if !rel.ends_with(".rs")
                || [MAIN, PREVIEW, BADGE].contains(&rel.as_str())
                || rel.ends_with("ui_text/remote_folder.rs")
            {
                continue;
            }
            // 名前がどれも無いファイルは、コメントを潰す前に外す
            let raw = std::fs::read_to_string(&path).unwrap();
            if TEXTS.iter().any(|t| raw.contains(t)) {
                out.push(source(&rel));
            }
        }
    }
    out
}

fn line_at(src: &str, at: usize) -> usize {
    src[..at].matches('\n').count() + 1
}

/// `sig` で始まる関数の本体の範囲
fn body_of(src: &Source, sig: &str) -> Result<(usize, usize), String> {
    let missing = || {
        format!(
            "{}:1 `{sig}` が無い（走査の空振り。改名したら番犬も直す）",
            src.rel
        )
    };
    let at = src.code.find(sig).ok_or_else(missing)?;
    let view = production_range::code_view_of(&src.code);
    let open = view[at..].find('{').map(|i| at + i).ok_or_else(missing)?;
    let mut depth = 0usize;
    for (i, b) in view.bytes().enumerate().skip(open) {
        match b {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Ok((open, i));
                }
            }
            _ => {}
        }
    }
    Err(missing())
}

/// 1. プレビューの見出しが状態を描く
fn check_preview_header(src: &Source, found: &mut Vec<String>) {
    let (start, end) = match body_of(src, "fn render_preview_pane(") {
        Ok(range) => range,
        Err(e) => return found.push(e),
    };
    let body = &src.code[start..end];
    let at = |needle: &str| body.find(needle);
    let line = |i: usize| line_at(&src.code, start + i);
    let (Some(bar), Some(path)) = (at("\"preview-titlebar\""), at("phv.path_label")) else {
        return found.push(format!(
            "{}:{} 見出しの目印（`\"preview-titlebar\"` / `phv.path_label`）が無い（走査の空振り）",
            src.rel,
            line(0)
        ));
    };
    if at("self.preview_remote_save_badge(").is_none() {
        found.push(format!(
            "{}:{} プレビューの描画が SSH 先への保存の状態（`preview_remote_save_badge`）を引いていない",
            src.rel,
            line(bar)
        ));
    }
    match at("render_remote_save_badge(") {
        Some(i) if bar < i && i < path => {}
        Some(i) => found.push(format!(
            "{}:{} SSH 先への保存の状態は、見出しの中のパスより前に描く（狭いペインで後ろから切れる）",
            src.rel,
            line(i)
        )),
        None => found.push(format!(
            "{}:{} プレビューの見出しが SSH 先への保存の状態（`render_remote_save_badge`）を描いていない",
            src.rel,
            line(bar)
        )),
    }
    let gate = at("(\"preview-save\", pane_id.as_u64())").and_then(|button| {
        let when = body[..button].rfind(".when(")?;
        Some((when, body[when..button].contains("remote_unsent ||")))
    });
    match gate {
        Some((_, true)) => {}
        Some((when, false)) => found.push(format!(
            "{}:{} SSH 先へ送れていない間（`remote_unsent`）に「保存」ボタンが出ない = 見出しから送り直せない",
            src.rel,
            line(when)
        )),
        None => found.push(format!(
            "{}:{} 「保存」ボタン（`preview-save`）が見出しに無い（走査の空振り）",
            src.rel,
            line(bar)
        )),
    }
}

/// 4. 退避の送り直しが、本文の保存より先に来る
fn check_resend_first(main: &Source, found: &mut Vec<String>) {
    let (start, end) = match body_of(main, "fn save_preview_from_gui(") {
        Ok(range) => range,
        Err(e) => return found.push(e),
    };
    let body = &main.code[start..end];
    let resend = body.find("self.resend_stale_push(pane_id, cx)");
    let rest = ["self.save_with_format(", "self.save_preview_local("];
    if resend.is_none_or(|r| rest.iter().any(|c| body.find(c).is_some_and(|i| i < r))) {
        found.push(format!(
            "{}:{} 前の起動の退避を送る（`resend_stale_push`）より先に本文を保存する = 送れなかった編集が消える",
            main.rel,
            line_at(&main.code, start)
        ));
    }
}

/// `sig` の本体に `needle` があれば、その行を `why` で名指す
fn forbid(src: &Source, sig: &str, needles: &[&str], why: &str, found: &mut Vec<String>) {
    let (start, end) = match body_of(src, sig) {
        Ok(range) => range,
        Err(e) => return found.push(e),
    };
    for needle in needles {
        for (i, _) in src.code[start..end].match_indices(needle) {
            found.push(format!(
                "{}:{} {why}（`{needle}`）",
                src.rel,
                line_at(&src.code, start + i)
            ));
        }
    }
}

fn scan(main: &Source, preview: &Source, others: &[Source]) -> Vec<String> {
    let mut found = Vec::new();
    check_preview_header(preview, &mut found);
    check_resend_first(main, &mut found);
    forbid(
        main,
        "fn render_pane_header(",
        &[
            "preview_remote_push",
            "preview_remote_read_only",
            "preview_remote_save_badge(",
            "render_remote_save_badge(",
        ],
        "ターミナルのペインの見出しはプレビューでは描かれない。状態はプレビューの見出しで出す",
        &mut found,
    );
    forbid(
        main,
        "fn apply_remote_push_result(",
        &[".message = Some("],
        "書き戻しの結果を一時の知らせへ書かない（成功と同じ色で出る。状態は `preview_remote_push` へ）",
        &mut found,
    );
    match body_of(main, "fn save_preview_local(") {
        Ok((start, end))
            if !main.code[start..end].contains("preview_remote_origins.contains_key(") =>
        {
            found.push(format!(
                "{}:{} SSH 先のファイルで、手元の写しへ書けただけなのに「保存しました」と言う",
                main.rel,
                line_at(&main.code, start)
            ));
        }
        Ok(_) => {}
        Err(e) => found.push(e),
    }
    for src in [main, preview].into_iter().chain(others) {
        for text in TEXTS {
            for (i, _) in src.code.match_indices(&format!("{text}(")) {
                found.push(format!(
                    "{}:{} 状態の文 `{text}` を使うのは {BADGE} だけ（色と文の対応が分かれる）",
                    src.rel,
                    line_at(&src.code, i)
                ));
            }
        }
    }
    found
}

#[test]
fn issue3200_ssh先への保存の状態はプレビューの見出しに出る() {
    let found = scan(&source(MAIN), &source(PREVIEW), &others());
    assert!(found.is_empty(), "{found:#?}");
    // 走査の空振り: 文の対応の側が実際に全部の文を使っている
    let badge = source(BADGE);
    for text in TEXTS {
        assert!(
            badge.code.contains(&format!("{text}(")),
            "{BADGE} が `{text}` を使っていない"
        );
    }
}

/// `rel` の `from` を `to` へ変えて走査し、`want` を含む指摘が `rel` を名指して出ることを確かめる
fn assert_named(rel: &str, from: &str, to: &str, want: &str) {
    let mut main = source(MAIN);
    let mut preview = source(PREVIEW);
    let target = if rel == MAIN { &mut main } else { &mut preview };
    assert!(target.code.contains(from), "注入の当て先が無い: {from}");
    target.code = target.code.replacen(from, to, 1);
    let found = scan(&main, &preview, &[]);
    assert!(
        found
            .iter()
            .any(|f| f.starts_with(&format!("{rel}:")) && f.contains(want)),
        "注入を名指しできていない（期待 {want}）: {found:#?}"
    );
}

#[test]
fn issue3200_注入_プレビューの見出しから外すと名指す() {
    assert_named(
        PREVIEW,
        "crate::remote_save_ui::render_remote_save_badge(",
        "std::iter::empty::<gpui::AnyElement>().chain(",
        "を描いていない",
    );
    assert_named(
        PREVIEW,
        "self.preview_remote_save_badge(pane_id, dirty)",
        "None::<crate::remote_save_ui::RemoteSaveBadge>",
        "を引いていない",
    );
    // 見出しの外（描画の頭）で組むだけにしても落ちる
    let call = "crate::remote_save_ui::render_remote_save_badge(";
    let mut preview = source(PREVIEW);
    preview.code = preview.code.replacen(call, "drop((", 1).replacen(
        "let theme = self.theme.clone();\n        let body_font_size",
        &format!(
            "let _ = {call});\n        let theme = self.theme.clone();\n        let body_font_size"
        ),
        1,
    );
    assert!(preview.code.contains(call), "注入の当て先が無い");
    let found = scan(&source(MAIN), &preview, &[]);
    assert!(
        found.iter().any(|f| f.contains("パスより前に描く")),
        "{found:#?}"
    );
}

#[test]
fn issue3200_注入_描かれない見出しへ戻すと名指す() {
    let head = "fn render_pane_header(&mut self, pane_id: PaneId, cx: &mut Context<Self>) -> gpui::AnyElement {";
    assert_named(
        MAIN,
        head,
        &format!("{head} let _ = self.preview_remote_push.get(&pane_id);"),
        "プレビューの見出しで出す",
    );
}

#[test]
fn issue3200_注入_成功と同じ色の知らせへ戻すと名指す() {
    let head = "let message = tako_control::RemotePreviewPushed::failure_message(&e);";
    assert_named(
        MAIN,
        head,
        &format!("{head} edit.message = Some(message.clone());"),
        "一時の知らせへ書かない",
    );
    assert_named(
        MAIN,
        "(!self.preview_remote_origins.contains_key(&pane_id))",
        "true",
        "手元の写しへ書けただけ",
    );
}

#[test]
fn issue3200_注入_文をほかで使うと名指す() {
    let head =
        "fn save_preview_local(&mut self, pane_id: PaneId, force: bool) -> Result<(), String> {";
    assert_named(
        MAIN,
        head,
        &format!("{head} let _ = crate::ui_text::remote_folder::preview_pushed();"),
        "`preview_pushed` を使うのは",
    );
}

#[test]
fn issue3200_注入_見出しから送り直せない形を名指す() {
    assert_named(
        PREVIEW,
        "(remote_unsent || (dirty && !autosave))",
        "dirty && !autosave",
        "見出しから送り直せない",
    );
}

#[test]
fn issue3200_注入_退避より先に本文を保存すると名指す() {
    let resend = "!force && self.resend_stale_push(pane_id, cx)";
    assert_named(MAIN, resend, "false", "送れなかった編集が消える");
    // 本文の保存の後ろへ回しても落ちる
    let save = "if self.save_preview_local(pane_id, force).is_ok() {";
    let mut main = source(MAIN);
    assert!(main.code.contains(save), "注入の当て先が無い");
    main.code = main.code.replacen(resend, "false", 1).replacen(
        save,
        &format!("{save} self.resend_stale_push(pane_id, cx);"),
        1,
    );
    let found = scan(&main, &source(PREVIEW), &[]);
    assert!(
        found.iter().any(|f| f.contains("送れなかった編集が消える")),
        "{found:#?}"
    );
}
