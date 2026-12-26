//! 製品のソースを「関数の中に、何が、どの順で出るか」で縛る番犬の道具（#3191 / #3198 の番犬が共有する）。
//!
//! 使う側は `mod production_range;`（本番コードの範囲取りの 1 実装。#1420）を同じ階層に持つ

use std::path::{Path, PathBuf};

use super::production_range;

const PRODUCT_DIRS: &[&str] = &[
    "crates/tako-control/src",
    "crates/tako-app/src",
    "crates/tako-cli/src",
];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("リポジトリルート")
}

pub struct Source {
    pub rel: String,
    pub code: String,
}

pub fn source(rel: &str) -> Source {
    let src = std::fs::read_to_string(repo_root().join(rel))
        .unwrap_or_else(|e| panic!("{rel} を読めない: {e}"));
    Source {
        rel: rel.to_string(),
        code: production_range::code_view::without_comments(&production_range::production(
            &src, rel,
        )),
    }
}

/// 製品のソースのうち、`needles` のどれかが出るもの
pub fn product_sources(needles: &[&str]) -> Vec<Source> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }
    let root = repo_root();
    let mut files = Vec::new();
    for dir in PRODUCT_DIRS {
        walk(&root.join(dir), &mut files);
    }
    files
        .iter()
        // 触る名前がどれも無いファイルは、コメントを潰す前に外す（全ソースの走査を軽くする）
        .filter(|p| {
            let src = std::fs::read_to_string(p).unwrap();
            needles.iter().any(|n| src.contains(n))
        })
        .map(|p| {
            let rel = p.strip_prefix(&root).unwrap();
            source(&rel.to_string_lossy().replace('\\', "/"))
        })
        .collect()
}

pub fn line_at(src: &str, at: usize) -> usize {
    src[..at].matches('\n').count() + 1
}

/// `sig` で始まる関数の本体の範囲
pub fn body_of(src: &Source, sig: &str) -> Result<(usize, usize), String> {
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

/// 位置 `at` を囲む関数の名前
pub fn enclosing_fn(src: &str, at: usize) -> String {
    src[..at]
        .lines()
        .filter_map(tako_core::source_scan::fn_head_name)
        .next_back()
        .unwrap_or("(ファイル先頭)")
        .to_string()
}

/// `name(` の呼び出し（`fn name(` の宣言と、`_name(` のような別の名前の尻尾は除く）
pub fn calls(src: &str, name: &str) -> Vec<usize> {
    src.match_indices(&format!("{name}("))
        .map(|(i, _)| i)
        .filter(|i| {
            let before = &src[..*i];
            !before.ends_with("fn ")
                && !before
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_alphanumeric() || c == '_')
        })
        .collect()
}

/// 関数の中で `needles` がこの順に出る
pub fn require_order(out: &mut Vec<String>, src: &Source, sig: &str, needles: &[&str], why: &str) {
    let (start, end) = match body_of(src, sig) {
        Ok(span) => span,
        Err(e) => return out.push(e),
    };
    let mut from = start;
    for needle in needles {
        match src.code[from..end].find(needle) {
            Some(i) => from += i + needle.len(),
            None => {
                return out.push(format!(
                    "{}:{} `{sig}…` に `{needle}` が（この順で）無い。{why}",
                    src.rel,
                    line_at(&src.code, start)
                ))
            }
        }
    }
}
