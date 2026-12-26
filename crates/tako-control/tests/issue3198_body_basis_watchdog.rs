//! **#3198 の番犬**: SSH 先のファイルの保存が、どの口から来ても「その本文がどの版の続きか」（`BodyBasis`）で
//! 判定される。
//!
//! ## なぜ縛るのか
//!
//! 修正前は、保存の判定が（ホスト, パス）ごとに 1 つの基準（`.tako-base`）を見ていた。基準は送り直しでも進むので、
//! 古い本文からの保存が一致に見え、送れていなかった中身を黙って消した。札（`push_ticket`）は元を渡さないと取れない
//! ので、渡し忘れはコンパイルで落ちる。残るのは**違う元を渡す**こと（いまの写しから作り直す・分からないと言う）で、
//! それをここで縛る。
//!
//! ## 何を確かめるか（逆戻りは file:line を名指して落とす）
//!
//! 1. 製品のコードで保存の口（`push_ticket(` / `save_without_turn(`）を呼ぶ関数は、編集中の本文の元
//!    （`preview_remote_basis(`）を先に取る。元を自分で作る口（`BodyBasis::of_copy(` / `BodyBasis::unknown(`）は
//!    呼ばない（`unknown` は `preview_remote_basis` の受け皿だけ）
//! 2. `preview_remote_basis` は編集バッファが持つ元（`remote_basis()`）を返す
//! 3. 編集セッションを作る（`EditState::open(`）のは `open_edit_session` だけで、そこが SSH 先を追わせる
//!    （`follow_remote(`）
//! 4. `TextBuffer` が写しの中身を取り込む所（読み直し・同じ中身の取り込み）は `take_in(` を通り、元を決め直す。
//!    元を変えずに基準だけを動かしてよいのは、自分が書いた直後の `save_inner` だけ
//! 5. `remote_fs` の書き戻しの本体は、渡された元と SSH 先を比べ、いまの基準を読まない。退避の後始末は中身で選ぶ。
//!    取得は、写しにだけ残る編集を退避してから写しを替える
//! 6. 手の `push` の着地は、開いているペインの表示へ反映する（`note_pending_pushed(`）
//!
//! 動きそのものは `crates/tako-control/tests/issue3198_stale_body.rs`（偽の ssh / sftp）が見る

// 本番コードの範囲取りは 1 実装（#1420）
#[path = "common/fn_scan.rs"]
mod fn_scan;
#[path = "common/production_range.rs"]
mod production_range;
use fn_scan::{calls, enclosing_fn, line_at, product_sources, require_order, source, Source};

const REMOTE_FS: &str = "crates/tako-core/src/remote_fs.rs";
const TEXT_EDIT: &str = "crates/tako-core/src/text_edit.rs";
const MAIN: &str = "crates/tako-app/src/main.rs";
const DISPATCH: &str = "crates/tako-control/src/dispatch.rs";

/// 保存の口
const SAVES: &[&str] = &["push_ticket", "save_without_turn"];

struct Sources {
    products: Vec<Source>,
    remote_fs: Source,
    text_edit: Source,
}

fn sources() -> Sources {
    Sources {
        products: product_sources(&[
            "push_ticket(",
            "save_without_turn(",
            "BodyBasis::",
            "EditState::open(",
            "fn remote_folder_pushed_land(",
        ]),
        remote_fs: source(REMOTE_FS),
        text_edit: source(TEXT_EDIT),
    }
}

/// `name(` を呼んでよいのは `allowed` の関数だけ
fn only_in(out: &mut Vec<String>, src: &Source, name: &str, allowed: &[&str], why: &str) {
    for at in calls(&src.code, name) {
        let func = enclosing_fn(&src.code, at);
        if !allowed.contains(&func.as_str()) {
            out.push(format!(
                "{}:{} `{func}` が `{name}(` を呼んでいる。{why}（#3198）",
                src.rel,
                line_at(&src.code, at)
            ));
        }
    }
}

fn scan(s: &Sources) -> Vec<String> {
    let mut out = Vec::new();

    for src in &s.products {
        // 1. 保存の口へ渡すのは、編集中の本文の元
        for save in SAVES {
            for at in calls(&src.code, save) {
                let func = enclosing_fn(&src.code, at);
                let head = src.code[..at].rfind(&format!("fn {func}(")).unwrap_or(0);
                if !src.code[head..at].contains("preview_remote_basis(") {
                    out.push(format!(
                        "{}:{} `{func}` が、編集中の本文の元（`preview_remote_basis(`）を取らずに `{save}(` を\
                         呼んでいる。古い本文からの保存が、SSH 先の新しい中身を黙って消す（#3198）",
                        src.rel,
                        line_at(&src.code, at)
                    ));
                }
            }
        }
        only_in(
            &mut out,
            src,
            "BodyBasis::of_copy",
            &[],
            "いまの写しから元を作り直すと、本文が読んでいない版の続きになる",
        );
        only_in(
            &mut out,
            src,
            "BodyBasis::unknown",
            &["preview_remote_basis"],
            "元を捨てると、普通の保存まで競合になる",
        );
        // 3. 編集セッションを作る口は 1 つ
        only_in(
            &mut out,
            src,
            "EditState::open",
            &["open_edit_session"],
            "SSH 先の写しだと覚えない編集セッションになる（`open_edit_session(` を通す）",
        );
    }

    // 2・3・6. 1 つしかない口の中身
    for (rel, sig, needles, why) in [
        (
            MAIN,
            "fn preview_remote_basis(",
            &["preview_edits", "remote_basis()"][..],
            "保存へ渡す元が、編集バッファの持つ元でない",
        ),
        (
            MAIN,
            "fn open_edit_session(",
            &["EditState::open(", "follow_remote("][..],
            "編集セッションが SSH 先の写しだと覚えない",
        ),
        (
            DISPATCH,
            "fn remote_folder_pushed_land(",
            &["note_pending_pushed("][..],
            "手の `push` で送れた後も、開いているペインが「送れていません」のまま残る",
        ),
    ] {
        match s.products.iter().find(|src| src.rel == rel) {
            Some(src) => require_order(&mut out, src, sig, needles, why),
            None => out.push(format!(
                "{rel}:1 走査の空振り（`{sig}` のあるソースが無い）"
            )),
        }
    }

    // 4. 写しの中身を取り込む所は元を決め直す
    only_in(
        &mut out,
        &s.text_edit,
        "self.set_baseline",
        &["take_in", "save_inner"],
        "読んだ中身を基準にするなら `take_in(` を通す（本文の元が前の版のまま残る）",
    );
    for (sig, needles, why) in [
        (
            "fn save_inner(",
            &[
                "matches_file(",
                "self.take_in(",
                "write_file(",
                "self.set_baseline(",
            ][..],
            "外で書かれた同じ中身を取り込むときに、元を決め直していない",
        ),
        (
            "fn observe_disk(",
            &["matches_file(", "self.take_in("][..],
            "外で書かれた同じ中身を取り込むときに、元を決め直していない",
        ),
        (
            "fn reload_from(",
            &["self.take_in("][..],
            "読み直した本文が、前の版の続きのままになる",
        ),
        (
            "fn take_in(",
            &["BodyBasis::of_copy(", "self.set_baseline("][..],
            "取り込んだ中身の元を写しから引いていない",
        ),
    ] {
        require_order(&mut out, &s.text_edit, sig, needles, why);
    }

    // 5. 判定・後始末・取得
    let fs = &s.remote_fs;
    for (sig, needles, why) in [
        (
            "fn save_file_against(",
            &["expected.allows(", "on_copy.carries(", "write_baseline("][..],
            "SSH 先を本文の元と比べる / 写しに載っていない中身で基準を進めない、のどちらかが抜けている",
        ),
        (
            "fn settle_pending_after_save(",
            &["is_carried_by(", "remove_pending("][..],
            "書けた中身が引き継いでいない退避まで消す",
        ),
        (
            "fn stash_pending(",
            &["is_carried_by(", "write_slot("][..],
            "別の本文から出た退避を上書きする",
        ),
        (
            "pub fn fetch_file(",
            &["fetch_to_temp(", "place_fetched("][..],
            "写しにだけ残る編集を見る前に、写しへ直に落としている",
        ),
        (
            "fn place_fetched(",
            &["keep_unsent_copy(", "adopt_remote_version("][..],
            "写しにだけ残る編集を退避する前に、写しを替えている",
        ),
    ] {
        require_order(&mut out, fs, sig, needles, why);
    }
    for at in calls(&fs.code, "read_baseline") {
        if enclosing_fn(&fs.code, at) == "save_file_against" {
            out.push(format!(
                "{REMOTE_FS}:{} 書き戻しの本体がいまの基準を読んでいる。送り直しで進んだ基準と比べると、古い本文が一致に見える（#3198）",
                line_at(&fs.code, at)
            ));
        }
    }
    out
}

#[test]
fn issue3198_保存はどの口からでも本文の元で判定する() {
    let found = scan(&sources());
    assert!(
        found.is_empty(),
        "#3198 の配線が欠けている（{} 件）:\n{}",
        found.len(),
        found.join("\n")
    );
}

#[test]
fn issue3198_走査が空振りしていない() {
    let s = sources();
    let count = |name: &str| -> usize {
        s.products
            .iter()
            .map(|src| calls(&src.code, name).len())
            .sum()
    };
    assert_eq!(count("push_ticket"), 1, "札を取る口が見えていない");
    assert_eq!(count("save_without_turn"), 1, "同期の腕が見えていない");
    assert_eq!(
        count("EditState::open"),
        1,
        "編集セッションを作る口が見えていない"
    );
}

/// `rel` のソースへ注入（`from` → `to`）を当てると、`want` を含む指摘が `rel` の名指しで出る
fn assert_named(rel: &str, from: &str, to: &str, want: &str) {
    let mut s = sources();
    let src = match rel {
        REMOTE_FS => &mut s.remote_fs,
        TEXT_EDIT => &mut s.text_edit,
        _ => s
            .products
            .iter_mut()
            .find(|src| src.rel == rel)
            .expect("製品のソース"),
    };
    assert!(src.code.contains(from), "注入の当て先が無い: {from}");
    src.code = src.code.replacen(from, to, 1);
    let found = scan(&s);
    assert!(
        found
            .iter()
            .any(|f| f.starts_with(&format!("{rel}:")) && f.contains(want)),
        "注入（{from} → {to}）を名指しできていない（期待 {want}）: {found:#?}"
    );
}

#[test]
fn issue3198_注入_新しい保存の口が本文の元を渡さないと名指す() {
    // 新しい口を足した形（いまの写しから元を作る・分からないで済ませる）
    for made in [
        "tako_core::remote_fs::BodyBasis::of_copy(&remote, &bytes)",
        "tako_core::remote_fs::BodyBasis::unknown(&remote)",
    ] {
        let new_way = format!(
            "fn save_from_new_way(&mut self) {{ let basis = {made}; \
             let ticket = tako_core::remote_fs::push_ticket(&basis, &bytes); }}\n    \
             fn preview_remote_push_place("
        );
        for want in ["`push_ticket(`", "BodyBasis::"] {
            assert_named(MAIN, "fn preview_remote_push_place(", &new_way, want);
        }
    }
    // いまの口が元を取らなくなった形
    assert_named(
        MAIN,
        "let basis = self.preview_remote_basis(pane_id, &remote);\n        let ticket",
        "let basis = self.stale.clone();\n        let ticket",
        "`preview_remote_push_place`",
    );
    assert_named(
        MAIN,
        "let basis = self.preview_remote_basis(pane_id, &remote);\n        self.preview_remote_push",
        "let basis = self.stale.clone();\n        self.preview_remote_push",
        "`push_preview_remote_sync`",
    );
}

#[test]
fn issue3198_注入_編集セッションがssh先を追わないと名指す() {
    assert_named(
        MAIN,
        "edit.buffer.follow_remote(remote);\n        }\n        Ok(edit)",
        "}\n        Ok(edit)",
        "fn open_edit_session(",
    );
    assert_named(
        MAIN,
        "let mut edit = self.open_edit_session(pane_id)?;",
        "let mut edit = preview::EditState::open(state)?;",
        "EditState::open(",
    );
    for (from, to, want) in [
        (
            "self.take_in(bytes);",
            "self.set_baseline(bytes);",
            "`reload_from`",
        ),
        (
            "self.take_in(current.to_vec());",
            "self.set_baseline(current.to_vec());",
            "`observe_disk`",
        ),
        (
            "self.take_in(current);",
            "self.set_baseline(current);",
            "fn save_inner(",
        ),
    ] {
        assert_named(TEXT_EDIT, from, to, want);
    }
}

#[test]
fn issue3198_注入_判定と後始末と取得を外すと名指す() {
    for (from, to, want) in [
        (
            ".filter(|_| !expected.allows(&now))",
            "",
            "fn save_file_against(",
        ),
        (
            "if on_copy.carries(&mark) || issue3198_legacy() {",
            "{",
            "fn save_file_against(",
        ),
        (
            "let on_copy = basis::on_copy(remote);",
            "let on_copy = basis::on_copy(remote); let base = read_baseline(host, path);",
            "いまの基準を読んでいる",
        ),
        (
            "if !is_newer_than_save(slot.order, order) && slot.is_carried_by(&dir, &carried) {",
            "if !is_newer_than_save(slot.order, order) {",
            "fn settle_pending_after_save(",
        ),
        (
            ".filter(|slot| slot.is_carried_by(&dir, &carried))",
            "",
            "fn stash_pending(",
        ),
        (
            "keep_unsent_copy(remote, local, &now)?;",
            "",
            "fn place_fetched(",
        ),
    ] {
        assert_named(REMOTE_FS, from, to, want);
    }
    assert_named(
        DISPATCH,
        "host.note_pending_pushed(&report);",
        "",
        "fn remote_folder_pushed_land(",
    );
}
