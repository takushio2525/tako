//! **#3190 の番犬**: 先頭の BOM を持つ所が編集バッファの印だけになっている。
//!
//! 編集バッファの本文（`TextBuffer::text`）は先頭の BOM を含まない。ファイルの中身として使うのは
//! `TextBuffer::file_text` で、取り違えると BOM が消える（SSH 先への書き戻し）か、検索の指紋と
//! 合わずに断られる（横断置換）。どちらも GUI の中なので単体テストからは見えない。言語サーバは
//! ディスクの中身を自分で読むので、素で読むと 1 行目の桁だけがずれる
//!
//! 持ち方そのもの（保存したバイト列・位置）は `tako-core` の `tests/issue3190_bom.rs` と
//! `text_edit/bom.rs` の単体、言語サーバとの往復は `issue3190_lsp_bom.rs` が見る

use std::ops::Range;
use std::path::Path;

use tako_core::source_scan::fn_head_name;

// 本番コードの範囲取りは 1 実装（#1420）。**切らずにテスト領域だけを潰す**
#[path = "common/production_range.rs"]
mod production_range;

use production_range::code_view::{code_view, without_comments_checked};

const APP: &str = "crates/tako-app/src/main.rs";
const LSP: &str = "crates/tako-control/src/lsp/manager.rs";

fn read(rel: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(rel);
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{rel} を読めない: {e}"))
}

/// 本番コードの眺め（コメントを潰したもの）と、関数の本体の範囲（波括弧の対応で取る）
struct Source {
    rel: &'static str,
    view: String,
    code: String,
}

impl Source {
    fn new(rel: &'static str, src: &str) -> Self {
        let prod = production_range::production(src, rel);
        Self {
            rel,
            view: without_comments_checked(&prod, rel),
            code: code_view(&prod),
        }
    }

    fn body(&self, name: &str) -> Range<usize> {
        let mut offset = 0;
        for line in self.code.split_inclusive('\n') {
            let start = offset;
            offset += line.len();
            if fn_head_name(line.trim_start()) != Some(name) {
                continue;
            }
            let open = start + self.code[start..].find('{').expect("関数の本体");
            let mut depth = 0usize;
            for (i, byte) in self.code[open..].bytes().enumerate() {
                match byte {
                    b'{' => depth += 1,
                    b'}' if depth == 1 => return open..open + i + 1,
                    b'}' => depth -= 1,
                    _ => {}
                }
            }
        }
        panic!(
            "{}:1 `fn {name}` が見つからない（改名したなら番犬の名前も直すこと。#3190）",
            self.rel
        );
    }

    fn line_at(&self, offset: usize) -> usize {
        self.view[..offset].matches('\n').count() + 1
    }
}

/// GUI がバッファをファイルの中身として渡す 2 か所は、BOM を付け直した全文を渡す
fn check_app(src: &str) -> Result<(), String> {
    let source = Source::new(APP, src);
    for (name, why) in [
        (
            "preview_remote_payload",
            "SSH 先へ書き戻すと、相手のファイルから BOM が消える",
        ),
        (
            "read_preview_buffer",
            "横断置換が検索の指紋（全バイト）と合わず、BOM 付きのファイルを断る",
        ),
    ] {
        let body = source.body(name);
        let line = source.line_at(body.start);
        let text = &source.view[body];
        if !text.contains(".file_text()") || text.contains(".text()") {
            return Err(format!(
                "{APP}:{line} `fn {name}` が `TextBuffer::file_text` ではなく本文を渡している。{why}（#3190）"
            ));
        }
    }
    Ok(())
}

/// 言語サーバの側がディスクの文書を読む口は `read_document` だけ
fn check_lsp(src: &str) -> Result<(), String> {
    let source = Source::new(LSP, src);
    let reader = source.body("read_document");
    if !source.view[reader.clone()].contains("text_edit::file_body(") {
        return Err(format!(
            "{LSP}:{} `fn read_document` が編集バッファと同じ本文（`text_edit::file_body`）を返していない（#3190）",
            source.line_at(reader.start)
        ));
    }
    for needle in ["fs::read(", "fs::read_to_string("] {
        for (at, _) in source.view.match_indices(needle) {
            if !reader.contains(&at) {
                return Err(format!(
                    "{LSP}:{} 文書を `read_document` を通さずに読んでいる。BOM 付きのファイルで 1 行目の桁がずれる（#3190）",
                    source.line_at(at)
                ));
            }
        }
    }
    Ok(())
}

#[test]
fn バッファをファイルの中身として渡す所はbomを付け直す() {
    check_app(&read(APP)).unwrap_or_else(|broken| panic!("{broken}"));
}

#[test]
fn 言語サーバの側は編集バッファと同じ本文を読む() {
    check_lsp(&read(LSP)).unwrap_or_else(|broken| panic!("{broken}"));
}

/// 検出力: 直す前の形へ戻す注入を 1 つずつ当てると、その行を名指して落ちる
#[test]
fn 直す前の形へ戻すと落ちる() {
    let app = read(APP);
    for (from, to) in [
        (
            ".file_text()\n                .into_owned()\n                .into_bytes()",
            ".text()\n                .as_bytes()\n                .to_vec()",
        ),
        ("f(&edit.buffer.file_text(), ", "f(edit.buffer.text(), "),
    ] {
        assert_eq!(app.matches(from).count(), 1, "注入の相手が無い: {from}");
        let broken = check_app(&app.replace(from, to)).expect_err(from);
        assert!(broken.starts_with(&format!("{APP}:")), "{broken}");
    }
    let lsp = read(LSP);
    for (from, to) in [
        ("read_document(&main).ok()", "std::fs::read(&main).ok()"),
        (
            "tako_core::text_edit::file_body(&String::from_utf8_lossy(&bytes)).to_string()",
            "String::from_utf8_lossy(&bytes).into_owned()",
        ),
    ] {
        assert_eq!(lsp.matches(from).count(), 1, "注入の相手が無い: {from}");
        let broken = check_lsp(&lsp.replace(from, to)).expect_err(from);
        assert!(broken.starts_with(&format!("{LSP}:")), "{broken}");
    }
}
