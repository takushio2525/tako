//! **#3016 の番犬**: プレビューのライブリロードの監視の同期を「全か無か」へ戻さない。
//!
//! ## 何が起きていたのか
//!
//! `PreviewFileWatcher::sync_paths` は、まだ監視していない dir を 1 つずつ `watch` し、
//! **1 つでも失敗するとその回に足した dir を全部外して `Err` を返していた**（監視集合も対象も
//! 更新しない）。notify の FSEvents は無いパスの `watch` を断るので、親が消えたプレビュー
//! （消した一時 dir・畳んだ worktree の中のファイルを開いたまま）が 1 枚あると、その dir が毎回
//! 「まだ監視していない dir」に入り、以後の同期がすべて同じ所で失敗して**全プレビューの
//! ライブリロードが黙って止まった**。呼び手（`sync_preview_watches`）は `is_err()` で理由を捨て、
//! persist.log に理由なしの 1 行を同期のたびに積んでいた（本番で 12/01〜12/05 に 120 回）。
//!
//! いまは張れない dir だけを外して理由の種類と一緒に覚え（`failed_dirs`）、無かった親が戻ったときだけ
//! 次の同期で付け直す（`retry_on_sync`）。記録は新しく張れなかった回だけ・理由の種類と件数だけ
//! （`SyncOutcome::log_class`。パスは書かない）。
//!
//! ## ここで止めるもの
//!
//! 1. [`監視の同期は張れない_dir_だけを外す`] — `crates/tako-app/src/preview_watch.rs` の
//!    `fn sync_paths` の A/B の腕（`if issue3016_legacy() {`）の外を file:line で拘束する:
//!    - 途中で抜けない（`return` が無い = 1 つの失敗で同期全体を失敗にしない）
//!    - 張れなかった dir を覚える（`failed_dirs.insert(`）
//!    - 覚えた dir は `retry_on_sync(` が許すときだけ試す（`watch(` より前で判定する）
//!    - 監視集合は dir ごとに足す（`self.watched_dirs = ` でまとめて置き換えない）
//!    - A/B の旧経路（`fn sync_all_or_nothing`）が残っている
//! 2. 呼び手 `crates/tako-app/src/sidebar.rs` の `fn sync_preview_watches` が理由を捨てない
//!    （`.is_err()` で判定せず、`.log_class()` の字面を記録へ渡す）
//! 3. A/B のゲート（`TAKO_3016_LEGACY`）は製品コードに 1 か所
//! 4. [`修正前の形の注入を名指す`] — 1 / 2 の検査が、修正前の形へ戻した注入を file:line で名指すこと
//!    （注入は `cargo test` の中で完結し、ファイルは触らない）
//!
//! ## 相方
//!
//! `preview_watch::tests` の OS 結合テスト（一時 dir に親 2 つ + 消した 1 つ。FSEvents の実イベントで
//! 残りの 2 枚の変更が届くこと・消えた 1 枚だけ外れること・親を作り直すと付け直すこと）。
//! `TAKO_3016_LEGACY=1` で走らせると落ちる。

use std::path::{Path, PathBuf};

#[path = "common/production_range.rs"]
mod production_range;

#[path = "common/call_graph.rs"]
mod call_graph;

const WATCH: &str = "crates/tako-app/src/preview_watch.rs";
const SIDEBAR: &str = "crates/tako-app/src/sidebar.rs";

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crates/tako-control の 2 つ上がワークスペースルート")
        .to_path_buf()
}

fn read_rel(rel: &str) -> String {
    std::fs::read_to_string(workspace_root().join(rel))
        .unwrap_or_else(|e| panic!("{rel} が読める（消した / 改名したなら番犬も追うこと）: {e}"))
}

/// テスト領域を空白へ潰した本文（行番号・バイト位置は原文と同じ）
fn product_text(raw: &str) -> String {
    production_range::scan(raw).text
}

/// 製品の経路で `needle` が現れる位置（原文のバイト位置）をすべて
fn all_in(code: &str, ranges: &[(usize, usize)], needle: &str) -> Vec<usize> {
    ranges
        .iter()
        .flat_map(|&(s, e)| code[s..e].match_indices(needle).map(move |(i, _)| s + i))
        .collect()
}

/// `rel` の `fn name` の行と、A/B の腕・入れ子の関数を除いた本体の範囲
fn view_of(
    graph: &call_graph::Graph,
    rel: &str,
    name: &str,
) -> Option<(usize, Vec<(usize, usize)>)> {
    graph
        .find(rel, name)
        .into_iter()
        .min_by_key(|&f| graph.fns[f].line)
        .map(|f| (graph.fns[f].line, graph.product_ranges(f)))
}

/// 1 の本体（preview_watch.rs の形）: 修正前の全か無かへ戻った箇所を file:line で並べる
fn watch_offenders(raw: &str) -> Vec<String> {
    let graph = call_graph::Graph::build(vec![call_graph::Source::new(WATCH, &product_text(raw))]);
    let src = &graph.sources[0];
    let mut out = Vec::new();
    let Some((line, ranges)) = view_of(&graph, WATCH, "sync_paths") else {
        out.push(format!(
            "{WATCH}: `fn sync_paths` が無い（改名したなら番犬も追うこと）"
        ));
        return out;
    };
    for at in all_in(&src.code, &ranges, "return") {
        out.push(format!(
            "{WATCH}:{}（fn sync_paths）が A/B の腕の外で途中で抜ける = 1 つの dir の失敗で同期全体を失敗にする（全か無か。#3016）",
            src.line_of(at)
        ));
    }
    for at in all_in(&src.code, &ranges, "self.watched_dirs = ") {
        out.push(format!(
            "{WATCH}:{}（fn sync_paths）が監視集合をまとめて置き換える = 張れなかった dir も監視中に数えるか、1 つの失敗で全部を捨てる形になる。dir ごとに `insert` すること（#3016）",
            src.line_of(at)
        ));
    }
    let watches = all_in(&src.code, &ranges, ".watch(");
    let first_watch = watches.first().copied();
    if first_watch.is_none() {
        out.push(format!(
            "{WATCH}:{line}（fn sync_paths）に `.watch(` が無い（形を変えたなら番犬も追うこと）"
        ));
    }
    if all_in(&src.code, &ranges, "failed_dirs.insert(").is_empty() {
        out.push(format!(
            "{WATCH}:{line}（fn sync_paths）が張れなかった dir を覚えていない（`failed_dirs.insert(`）= 失敗した dir を次の同期で毎回叩き直すか、どれが外れたかを返せない（#3016）"
        ));
    }
    match (all_in(&src.code, &ranges, "retry_on_sync(").first(), first_watch) {
        (Some(&retry), Some(watch)) if retry < watch => {}
        (Some(&retry), Some(_)) => out.push(format!(
            "{WATCH}:{}（fn sync_paths）が `.watch(` の後で `retry_on_sync(` を判定している = 覚えた dir を同期のたびに OS の監視 API へ渡す（#3016）",
            src.line_of(retry)
        )),
        (None, _) => out.push(format!(
            "{WATCH}:{line}（fn sync_paths）が覚えた dir を `retry_on_sync(` で判定していない = 張れなかった dir を同期のたびに叩き、同じ失敗を persist.log へ積む（#3016）"
        )),
        (Some(_), None) => {}
    }
    if graph.find(WATCH, "sync_all_or_nothing").is_empty() {
        out.push(format!(
            "{WATCH}: A/B の旧経路 `fn sync_all_or_nothing` が無い（`TAKO_3016_LEGACY=1` で修正前を再現できない）"
        ));
    }
    out
}

/// 2 の本体（sidebar.rs の呼び手）: 理由を捨てる形へ戻った箇所を file:line で並べる
fn caller_offenders(raw: &str) -> Vec<String> {
    let graph =
        call_graph::Graph::build(vec![call_graph::Source::new(SIDEBAR, &product_text(raw))]);
    let src = &graph.sources[0];
    let mut out = Vec::new();
    let Some((line, ranges)) = view_of(&graph, SIDEBAR, "sync_preview_watches") else {
        out.push(format!(
            "{SIDEBAR}: `fn sync_preview_watches` が無い（改名したなら番犬も追うこと）"
        ));
        return out;
    };
    for at in all_in(&src.code, &ranges, ".is_err()") {
        out.push(format!(
            "{SIDEBAR}:{}（fn sync_preview_watches）が同期の結果を `.is_err()` で判定している = 理由を捨て、どの種類の失敗か記録から読めない（#3016）",
            src.line_of(at)
        ));
    }
    if all_in(&src.code, &ranges, ".log_class()").is_empty() {
        out.push(format!(
            "{SIDEBAR}:{line}（fn sync_preview_watches）が `.log_class()` の字面（理由の種類と件数）を記録へ渡していない（#3016）"
        ));
    }
    out
}

/// 製品コードの 4 クレートで A/B のゲートを読む行
fn gate_reads() -> Vec<String> {
    let mut found = Vec::new();
    for rel in production_range::product_sources() {
        let raw = read_rel(&rel);
        for (i, line) in product_text(&raw).lines().enumerate() {
            if line.contains("std::env::var(ISSUE3016_LEGACY_ENV)")
                || line.contains("std::env::var(\"TAKO_3016_LEGACY\")")
            {
                found.push(format!("{rel}:{}", i + 1));
            }
        }
    }
    found
}

/// `hit` が `rel:<行番号>` で始まるか（行番号の無い「関数が無い」の類は名指しに数えない）
fn names_line_in(hit: &str, rel: &str) -> bool {
    hit.strip_prefix(rel)
        .and_then(|rest| rest.strip_prefix(':'))
        .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
}

#[test]
fn 監視の同期は張れない_dir_だけを外す() {
    let mut hits = watch_offenders(&read_rel(WATCH));
    hits.extend(caller_offenders(&read_rel(SIDEBAR)));
    assert!(hits.is_empty(), "{}", hits.join("\n"));
}

#[test]
fn ab_のゲートは1か所() {
    let found = gate_reads();
    assert_eq!(
        found.len(),
        1,
        "A/B のゲート `TAKO_3016_LEGACY` を読むのは製品コードに 1 か所（preview_watch::issue3016_legacy）: {found:?}"
    );
    assert!(found[0].starts_with(WATCH), "{found:?}");
}

#[test]
fn 修正前の形の注入を名指す() {
    let raw = read_rel(WATCH);
    let cases: &[(&str, &str, &str)] = &[
        (
            "いつも全か無かで同期する",
            "        if issue3016_legacy() {\n            return self.sync_all_or_nothing(desired_targets, desired_dirs);\n        }\n",
            "        return self.sync_all_or_nothing(desired_targets, desired_dirs);\n",
        ),
        (
            "張れなかった dir で同期全体を失敗にする",
            "                Err(failure) => {\n                    self.failed_dirs.insert(dir, failure);\n",
            "                Err(failure) => {\n                    return outcome;\n",
        ),
        (
            "覚えた dir を毎回試す",
            ".is_some_and(|failure| !failure.retry_on_sync(exists))",
            ".is_some_and(|failure| *failure == PreviewWatchFailure::Other)",
        ),
        (
            "監視集合をまとめて置き換える",
            "                    self.watched_dirs.insert(dir);\n",
            "                    self.watched_dirs = desired_dirs.clone();\n",
        ),
    ];
    for &(what, from, to) in cases {
        assert!(
            raw.contains(from),
            "注入の起点が {WATCH} に無い（{what}。形を変えたなら注入も追うこと）: {from}"
        );
        let hits = watch_offenders(&raw.replacen(from, to, 1));
        assert!(
            hits.iter().any(|h| names_line_in(h, WATCH)),
            "注入（{what}）を {WATCH} の file:line で名指せない: {hits:?}"
        );
    }

    let sidebar = read_rel(SIDEBAR);
    let from = "            if let Some(class) = watcher.sync_paths(paths).log_class() {\n";
    let to = "            if watcher.sync_paths(paths).is_err() {\n                let class = String::new();\n";
    assert!(
        sidebar.contains(from),
        "注入の起点が {SIDEBAR} に無い（形を変えたなら注入も追うこと）: {from}"
    );
    let hits = caller_offenders(&sidebar.replacen(from, to, 1));
    let injected_line = sidebar[..sidebar.find(from).unwrap()].lines().count() + 1;
    assert!(
        hits.iter()
            .any(|h| h.starts_with(&format!("{SIDEBAR}:{injected_line}（"))),
        "理由を捨てる注入を {SIDEBAR}:{injected_line} で名指せない: {hits:?}"
    );

    // 今の形は名指さない
    assert!(watch_offenders(&raw).is_empty());
    assert!(caller_offenders(&sidebar).is_empty());
}
