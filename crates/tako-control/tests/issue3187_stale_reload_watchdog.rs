//! **#3187 の番犬**: ファイル監視の読み直しが、自分の次の保存より古い中身で本文を巻き戻さない。
//!
//! ## 何が起きていたのか（修正前）
//!
//! 自動保存 S1 の変更通知で始まった読み直しが S1 の中身を読み、その間に次の自動保存 S2 が通る。
//! S2 の通知が UI スレッドへ届く前に着地すると、世代がまだ進んでいないので検査を通り、
//! 「外で S1 に書き換えられた」と読んで本文と基準を S1 へ戻した（直前に打った文字が消え、
//! 打ち続けると外で誰も触っていないのに競合になる）。
//!
//! ## ここで止める 3 つ
//!
//! 1. [`読み始める前に控えて着地で突き合わせる`] — 控え（`DiskRead::begin`）は background へ出す前、
//!    突き合わせ（`is_stale`）は本文・基準・表示を触る前。捨てたら読み直す
//! 2. [`基準を書き換える口は1つ`] — 基準だけを動かして印を進め忘れると、1 の突き合わせが素通りする
//! 3. [`背景で読んだ中身を渡す口は着地だけ`] — 控えを見ない 2 つ目の着地を作らない
//!
//! 順番の注入（着地の並べ方を全部たどる）は `tako_core::text_edit::disk_read` の単体、
//! 実経路（隔離 GUI へ打ち続ける）は `scripts/test-typing-reload-3187.sh`。

use std::path::{Path, PathBuf};

use tako_core::source_scan::fn_head_name;

// 本番コードの範囲取りは 1 実装（#1420）。**切らずにテスト領域だけを潰す**
#[path = "common/production_range.rs"]
mod production_range;

use production_range::code_view::{code_view, without_comments_checked};

const CORE: &str = "crates/tako-core/src/text_edit.rs";
/// `text_edit` の子モジュールの置き場（親の private な欄に触れるので、同じ決まりで見る）
const CORE_MODULES: &str = "crates/tako-core/src/text_edit";
/// 子モジュールで許す本番コードの割合の下限。順番の注入のテストが本体の何倍もある
/// （`disk_read.rs` は本番 13%）ので、既定の 30% では範囲取りの失敗と区別できない
const MODULE_FLOOR: f64 = 0.05;
const SIDEBAR: &str = "crates/tako-app/src/sidebar.rs";

/// 本番コードの眺め（コメントを潰したもの）。`code` は波括弧を数える用
struct Source {
    rel: String,
    code: String,
    view: String,
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("リポジトリルート")
}

fn source_from(rel: &str, src: &str) -> Source {
    view_of(rel, &production_range::production(src, rel))
}

/// テスト領域を潰し終えた本文から眺めを作る（合成した短いソースもここへ渡す）
fn view_of(rel: &str, prod: &str) -> Source {
    Source {
        rel: rel.to_string(),
        code: code_view(prod),
        view: without_comments_checked(prod, rel),
    }
}

fn source(rel: &str) -> Source {
    let src = std::fs::read_to_string(repo_root().join(rel))
        .unwrap_or_else(|e| panic!("{rel} を読めない: {e}"));
    source_from(rel, &src)
}

impl Source {
    /// 関数の本体のバイト範囲（波括弧の対応で取る）
    fn body(&self, name: &str) -> Result<std::ops::Range<usize>, String> {
        let mut offset = 0;
        for line in self.code.split_inclusive('\n') {
            let start = offset;
            offset += line.len();
            if fn_head_name(line.trim_start()) != Some(name) {
                continue;
            }
            let Some(open) = self.code[start..].find('{').map(|i| i + start) else {
                break;
            };
            let mut depth = 0usize;
            for (i, byte) in self.code[open..].bytes().enumerate() {
                match byte {
                    b'{' => depth += 1,
                    b'}' if depth == 1 => return Ok(open..open + i + 1),
                    b'}' => depth -= 1,
                    _ => {}
                }
            }
        }
        Err(format!(
            "{}:1 `fn {name}` が見つからない（改名したなら番犬の名前も直すこと。#3187）",
            self.rel
        ))
    }

    fn line_at(&self, offset: usize) -> usize {
        self.view[..offset].matches('\n').count() + 1
    }

    /// `name` の本体で、`first` が `then` のどれよりも前にあること
    fn must_precede(
        &self,
        name: &str,
        first: &str,
        then: &[&str],
        why: &str,
    ) -> Result<(), String> {
        let range = self.body(name)?;
        let text = &self.view[range.clone()];
        let head = self.line_at(range.start);
        let Some(at) = text.find(first) else {
            return Err(format!(
                "{}:{head} `fn {name}` が `{first}` を通っていない。\n{why}",
                self.rel
            ));
        };
        for later in then {
            let Some(found) = text.find(later) else {
                return Err(format!(
                    "{}:{head} `fn {name}` に `{later}` が無い（形を変えたならこの番犬も直す）",
                    self.rel
                ));
            };
            if found < at {
                return Err(format!(
                    "{}:{} `fn {name}` が `{first}` より前に `{later}` を通っている。\n{why}",
                    self.rel,
                    self.line_at(range.start + found)
                ));
            }
        }
        Ok(())
    }

    /// `needle` を含む行のうち、許した関数の外にあるもの
    fn outside(&self, needle: &str, allowed: &[&str]) -> Vec<String> {
        let allowed: Vec<_> = allowed.iter().filter_map(|n| self.body(n).ok()).collect();
        self.view
            .match_indices(needle)
            .filter(|(at, _)| !allowed.iter().any(|range| range.contains(at)))
            .map(|(at, _)| format!("{}:{}", self.rel, self.line_at(at)))
            .collect()
    }
}

/// 控え・突き合わせ・読み直しの配線（合成したソースでも同じ検査を通す）
fn check_landing(sidebar: &Source) -> Result<(), String> {
    sidebar.must_precede(
        "spawn_preview_reload",
        "DiskRead::begin(",
        &[
            "background_executor()",
            "read_reload_source(",
            "load_for_reload(",
        ],
        "読み始めてから控えると、読んでいる間に通った保存を見分けられない（#3187）",
    )?;
    sidebar.must_precede(
        "apply_preview_reload",
        ".is_stale(",
        &[
            "observe_disk(",
            "refresh_disk_state()",
            "reload_from(",
            "note_conflict(",
            "self.preview_edits.remove(",
            "self.previews.insert(",
        ],
        "今の基準より古いかもしれない中身で本文・基準・表示を触る = 直前に打った文字が消える（#3187）",
    )?;
    // 捨てたら読み直す（捨てたままだと、その間の外の変更に気づかない）
    sidebar.must_precede(
        "spawn_preview_reload",
        "&& !reread)",
        &["app.spawn_preview_reload("],
        "捨てた読み直しをやり直していない（世代が同じだと外の変更に気づかないまま終わる。#3187）",
    )
}

#[test]
fn 読み始める前に控えて着地で突き合わせる() {
    if let Err(broken) = check_landing(&source(SIDEBAR)) {
        panic!("{broken}");
    }
}

#[test]
fn 基準を書き換える口は1つ() {
    let core = source(CORE);
    core.body("set_baseline").unwrap_or_else(|e| panic!("{e}"));
    core.must_precede(
        "set_baseline",
        "self.baseline = ",
        &["self.baseline_mark = "],
        "基準を動かしたのに印を進めていない（読み直しが古い中身を着地させる。#3187）",
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let mut offenders = core.outside(".baseline = ", &["set_baseline"]);
    let mut modules = 0;
    for entry in std::fs::read_dir(repo_root().join(CORE_MODULES)).expect("text_edit の子") {
        let name = entry.unwrap().file_name().into_string().unwrap();
        if !name.ends_with(".rs") {
            continue;
        }
        let rel = format!("{CORE_MODULES}/{name}");
        let src = std::fs::read_to_string(repo_root().join(&rel)).unwrap();
        let prod = production_range::production_with_floor(&src, &rel, MODULE_FLOOR);
        offenders.extend(view_of(&rel, &prod).outside(".baseline = ", &[]));
        modules += 1;
    }
    assert!(modules >= 6, "子モジュールを見つけていない: {modules}");
    assert!(
        offenders.is_empty(),
        "基準を `TextBuffer::set_baseline` を通さずに書き換えている（印が進まず、読んでいる間の\n\
         保存を読み直しが見分けられない。#3187）:\n{}",
        offenders.join("\n")
    );
}

#[test]
fn 背景で読んだ中身を渡す口は着地だけ() {
    let mut offenders = Vec::new();
    for rel in [
        "crates/tako-app/src/main.rs",
        "crates/tako-app/src/preview.rs",
        "crates/tako-app/src/preview_render.rs",
        SIDEBAR,
        "crates/tako-control/src/dispatch.rs",
    ] {
        let src = source(rel);
        for needle in [".observe_disk(", ".reload_from("] {
            offenders.extend(src.outside(needle, &["apply_preview_reload"]));
        }
    }
    assert!(
        offenders.is_empty(),
        "読み済みの中身を編集バッファへ渡す口が増えている。読み始めの控え（`DiskRead`）と\n\
         突き合わせてから渡すこと。ディスクの今の中身でよければ `refresh_disk_state` /\n\
         `reload_from_disk` を使う（#3187）:\n{}",
        offenders.join("\n")
    );
}

/// 検出力: 直す前の形へ戻す注入を 1 つずつ当てると、その行を名指して落ちる
#[test]
fn 直す前の形へ戻すと落ちる() {
    let src = std::fs::read_to_string(repo_root().join(SIDEBAR)).unwrap();
    let inject = |from: &str, to: &str| {
        assert!(src.contains(from), "注入の相手が無い: {from}");
        check_landing(&source_from(SIDEBAR, &src.replace(from, to)))
    };
    for (what, from, to) in [
        (
            "着地で突き合わせない",
            "loaded.begun.is_stale(",
            "loaded.begun.ignored(",
        ),
        (
            "控えを採らない",
            "tako_core::DiskRead::begin(",
            "no_ticket(",
        ),
        (
            "捨てたまま読み直さない",
            "(latest_generation == generation && !reread)",
            "latest_generation == generation",
        ),
    ] {
        let broken = inject(from, to).expect_err(what);
        assert!(
            broken.starts_with(&format!("{SIDEBAR}:")),
            "{what}: {broken}"
        );
    }
    // 突き合わせを後ろへ回した形（名指すのは先に通った行）
    let late = view_of(
        SIDEBAR,
        "fn apply_preview_reload() {\n    b.observe_disk(x);\n    if a.is_stale(y) {}\n}\n",
    );
    let broken = late
        .must_precede("apply_preview_reload", ".is_stale(", &["observe_disk("], "")
        .expect_err("後ろへ回しても通る");
    assert!(broken.starts_with(&format!("{SIDEBAR}:2 ")), "{broken}");
}
