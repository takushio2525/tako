//! **#2985 の番犬**: tmux が `pane-died` を捨てた器（死んだまま残る）を tako が拾う回収を、
//! 生きているペインを閉じうる形・子プロセスを増やす形・どこからも呼ばれない形へ戻さない。
//!
//! ## 何が起きていたのか
//!
//! tmux 本体の不具合（3.6b で実測・3.8 もソース上同じ）。器 A の `pane-died` フックの `save-buffer` の
//! 待ちが明けた直後（同じイベントループの周回）に器 B のペインが死ぬと、`cmdq_running(NULL)` が
//! 待ち明けで未除去のフックの項目（NOHOOKS）を返し、3.6b の `notify_add`・3.8 の `hooks_event_cb` が
//! B の pane-died を入れない。B は `remain-on-exit on` で死んだまま残り、pane-died は二度と出ないので
//! **器は永久に閉じない**（tako のペインは空のまま残る。CI の実 tmux のテストが 2 回この型で落ちた）。
//!
//! いまは tako が器の一覧（ペインログの取り込みの `list-panes -a` に `#{pane_dead}` / `#{pane_dead_time}` を
//! 相乗り = 子プロセスは増えない）で「死んでから猶予を過ぎても残るペイン」を覚え、2 秒 tick の背景で
//! フックと同じ手順（書き出し → 閉じる瞬間に死んでいるときだけ `kill-pane`）を 1 回の tmux で行う
//! （`tmux_backend::reap_missed_pane_died`）。拾った器は persist.log に 1 行残る。
//!
//! ## ここで止めるもの（逆戻りは file:line を名指して落とす）
//!
//! 1. 回収の argv（`fn reap_dead_pane_args`）の `kill-pane` は、閉じる瞬間の門 `"#{pane_dead}"` の要素の
//!    直後にだけ置く（門を外すと、古い一覧が死んでいると言った生きているペインを閉じる = #3002 と同じ穴）
//! 2. 書き出しの条件はフック（`fn pane_died_conf`）と回収（`fn reap_dead_pane_args`）の両方が
//!    `dump_condition(` の 1 実装を通す（片方だけ #3002 の門が外れない）
//! 3. 器の一覧の書式（`tmux.rs` の `PANE_LOG_PROBE_BATCH_ARGS`）が `#{pane_id}` / `#{pane_dead}` /
//!    `#{pane_dead_time}` を持ち、一覧を読む 2 つの口（`fn pane_log_probe_batch` /
//!    `fn pane_log_probe_and_capture`）が `note_dead_panes(` で覚える（相乗りが外れると回収が何も見ない）
//! 4. tako-app の定期更新が `missed_pane_died_pending(` で確かめてから、背景（`background_executor()`）で
//!    `reap_missed_pane_died(` を persist.log（`diag::persist_log`）を渡して呼ぶ
//! 5. A/B のゲート（`TAKO_2985_LEGACY`）を読むのは製品コードに 1 か所
//! 6. 上の検査が、外した注入（各 1 通り以上）を file:line で名指すこと
//!
//! ## 相方
//!
//! 実 tmux の注入 D（`tmux_backend::pane_died_tests::実tmux_pane_diedが捨てられた器はtakoが猶予の後に書き出してから閉じる`）
//! が、A/B では死んだまま残り・修正後は猶予 + tick の内に書き出してから閉じ・生きている器と猶予の内の器は
//! 閉じないことを見る。門の字面の番犬は #3002 の `issue3002_pane_died_gate_watchdog.rs`。

use std::path::{Path, PathBuf};

const TMUX_BACKEND: &str = "crates/tako-core/src/tmux_backend.rs";
const TMUX: &str = "crates/tako-core/src/tmux.rs";
const MAIN: &str = "crates/tako-app/src/main.rs";

/// 製品コードを持つ 4 クレート（A/B のゲートの数を数える範囲）
const ROOTS: &[&str] = &[
    "crates/tako-core/src",
    "crates/tako-control/src",
    "crates/tako-cli/src",
    "crates/tako-app/src",
];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("リポジトリルート")
}

// 本番コードの範囲取りは 1 実装（#1420）。**切らずにテスト領域だけを潰す**ので行番号はずれない
#[path = "common/production_range.rs"]
mod production_range;

// 目印の近傍を固定幅で見る窓は端を文字境界まで外側へ広げる（#2043）
#[path = "common/byte_window.rs"]
mod byte_window;

fn read_raw(rel: &str) -> String {
    std::fs::read_to_string(repo_root().join(rel))
        .unwrap_or_else(|e| panic!("{rel} を読めない（消した / 改名したなら番犬も追うこと）: {e}"))
}

/// 本番コードだけの眺め（テスト領域とコメントを同じバイト数の空白へ潰す。文字列は残す）。
/// テストが本番より厚いファイルは下限を下げて読む（#2634 の番犬と同じ扱い）
fn product_view(raw: &str, rel: &str) -> String {
    let floor = if rel == TMUX_BACKEND || rel == TMUX || rel == MAIN {
        0.20
    } else {
        production_range::MIN_COVERAGE
    };
    production_range::code_view::without_comments(&production_range::production_with_floor(
        raw, rel, floor,
    ))
}

/// バイト位置の行番号（1 始まり）
fn line_at(src: &str, at: usize) -> usize {
    src[..at].matches('\n').count() + 1
}

/// `open` 以降の最初の `{` に対応する `}` の位置（文字列の中の括弧は数えない）
fn block_end(src: &str, open: usize) -> Option<usize> {
    let code = production_range::code_view_of(src);
    let bytes = code.as_bytes();
    let start = open + code[open..].find('{')?;
    let mut depth = 0usize;
    for (i, b) in bytes.iter().enumerate().skip(start) {
        match b {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// `head`（`fn 名前(` など）で始まる関数の本体の範囲（バイト位置）
fn fn_body(src: &str, head: &str) -> Option<(usize, usize)> {
    let at = src.find(head)?;
    Some((at, block_end(src, at)?))
}

/// 1 と 2 の本体（tmux_backend.rs）
fn backend_offenders(raw: &str) -> Vec<String> {
    let src = product_view(raw, TMUX_BACKEND);
    let mut out = Vec::new();
    match fn_body(&src, "pub fn reap_dead_pane_args(") {
        None => out.push(format!(
            "{TMUX_BACKEND}: `pub fn reap_dead_pane_args(` が無い（改名したなら番犬も追うこと）"
        )),
        Some((s, e)) => {
            let body = &src[s..e];
            // 1. kill-pane の要素の直前の要素が閉じる瞬間の門
            let lines: Vec<&str> = body.lines().collect();
            let mut kills = 0;
            for (i, line) in lines.iter().enumerate() {
                if !line.contains("kill-pane") {
                    continue;
                }
                kills += 1;
                let prev = lines[..i].iter().rev().find(|l| !l.trim().is_empty());
                if !prev.is_some_and(|p| p.contains("\"#{pane_dead}\"")) {
                    let at = s + body.find(line).unwrap_or(0);
                    out.push(format!(
                        "{TMUX_BACKEND}:{}（fn reap_dead_pane_args）: `kill-pane` の直前の要素が閉じる瞬間の門 `\"#{{pane_dead}}\"` でない = 古い一覧が死んでいると言った生きているペインを閉じる（#2985 / #3002）",
                        line_at(&src, at)
                    ));
                }
            }
            if kills == 0 {
                out.push(format!(
                    "{TMUX_BACKEND}:{}（fn reap_dead_pane_args）に `kill-pane` が無い = 回収が器を閉じない（#2985。形を変えたなら番犬も追うこと）",
                    line_at(&src, s)
                ));
            }
            // 2. 書き出しの条件はフックと同じ 1 実装
            if !body.contains("dump_condition(false)") {
                out.push(format!(
                    "{TMUX_BACKEND}:{}（fn reap_dead_pane_args）が書き出しの条件を `dump_condition(false)` から取らない = フックと別の条件（#3002 の門が外れうる）",
                    line_at(&src, s)
                ));
            }
        }
    }
    match fn_body(&src, "pub fn pane_died_conf(") {
        Some((s, e)) if !src[s..e].contains("dump_condition(") => out.push(format!(
            "{TMUX_BACKEND}:{}（fn pane_died_conf）が書き出しの条件を `dump_condition(` から取らない（フックと回収の 1 実装）",
            line_at(&src, s)
        )),
        Some(_) => {}
        None => out.push(format!("{TMUX_BACKEND}: `pub fn pane_died_conf(` が無い")),
    }
    out
}

/// 3 の本体（tmux.rs）
fn listing_offenders(raw: &str) -> Vec<String> {
    let src = product_view(raw, TMUX);
    let mut out = Vec::new();
    match src.find("const PANE_LOG_PROBE_BATCH_ARGS") {
        None => out.push(format!(
            "{TMUX}: `const PANE_LOG_PROBE_BATCH_ARGS` が無い（改名したなら番犬も追うこと）"
        )),
        Some(at) => {
            let end = src[at..].find("];").map_or(src.len(), |i| at + i);
            for field in ["#{pane_id}", "#{pane_dead}", "#{pane_dead_time}"] {
                if !src[at..end].contains(field) {
                    out.push(format!(
                        "{TMUX}:{}: 器の一覧の書式に `{field}` が無い = 回収（#2985）が死んだペインを見られない",
                        line_at(&src, at)
                    ));
                }
            }
        }
    }
    for head in [
        "pub fn pane_log_probe_batch(",
        "pub fn pane_log_probe_and_capture(",
    ] {
        match fn_body(&src, head) {
            None => out.push(format!("{TMUX}: `{head}` が無い（改名したなら番犬も追うこと）")),
            Some((s, e)) if !src[s..e].contains("note_dead_panes(") => out.push(format!(
                "{TMUX}:{}（{head}…）が器の一覧で見えた死んだペインを `note_dead_panes(` で覚えない = 回収（#2985）への相乗りが外れる",
                line_at(&src, s)
            )),
            Some(_) => {}
        }
    }
    out
}

/// 4 の本体（tako-app の定期更新）
fn tick_offenders(raw: &str) -> Vec<String> {
    let src = product_view(raw, MAIN);
    let mut out = Vec::new();
    let Some(pending) = src.find("tmux_backend::missed_pane_died_pending(") else {
        return vec![format!(
            "{MAIN}: 定期更新が `tmux_backend::missed_pane_died_pending(` で回収が要るかを確かめていない（#2985）"
        )];
    };
    // 確かめた直後の背景の仕事で回収する（UI スレッドで tmux を待たない）
    let window = byte_window::after(&src, pending, 1200);
    let reap = window.find("tmux_backend::reap_missed_pane_died(");
    let bg = window.find("background_executor()");
    match (bg, reap) {
        (Some(b), Some(r)) if b < r => {
            if !window[r..].contains("persist_log") {
                out.push(format!(
                    "{MAIN}:{}: 回収（`reap_missed_pane_died(`）へ persist.log（`diag::persist_log`）を渡していない = 拾った器が見えない（#2985）",
                    line_at(&src, pending + r)
                ));
            }
        }
        _ => out.push(format!(
            "{MAIN}:{}: `missed_pane_died_pending(` の後に背景（`background_executor()`）で `reap_missed_pane_died(` を呼んでいない（UI スレッドで tmux を待つ・回収されない。#2985）",
            line_at(&src, pending)
        )),
    }
    out
}

fn product_files() -> Vec<(String, String)> {
    production_range::product_sources()
        .into_iter()
        .filter(|rel| ROOTS.iter().any(|r| rel.starts_with(r)))
        .map(|rel| {
            let raw = read_raw(&rel);
            (rel, raw)
        })
        .collect()
}

#[test]
fn 取りこぼした器の回収は門の直後でだけ閉じ器の一覧に相乗りし定期更新から背景で呼ばれる() {
    let mut hits = backend_offenders(&read_raw(TMUX_BACKEND));
    hits.extend(listing_offenders(&read_raw(TMUX)));
    hits.extend(tick_offenders(&read_raw(MAIN)));
    assert!(hits.is_empty(), "{}", hits.join("\n"));
}

#[test]
fn ab_のゲートは1か所() {
    let mut found = Vec::new();
    for (rel, raw) in product_files() {
        // 全ファイルを見るので下限は持たない（テスト領域を潰すだけ。#2980 の番犬と同じ読み方）
        for (i, line) in production_range::scan(&raw).text.lines().enumerate() {
            if line.contains("std::env::var(\"TAKO_2985_LEGACY\")") {
                found.push(format!("{rel}:{}", i + 1));
            }
        }
    }
    assert_eq!(
        found.len(),
        1,
        "A/B のゲート `TAKO_2985_LEGACY` を読むのは製品コードに 1 か所（tmux_backend::issue2985_legacy）: {found:?}"
    );
    assert!(found[0].starts_with(TMUX_BACKEND), "{found:?}");
}

/// 注入を当てて、検査がそのファイルの file:line で名指すか
fn assert_named(
    rel: &str,
    raw: &str,
    what: &str,
    from: &str,
    to: &str,
    check: fn(&str) -> Vec<String>,
) {
    assert!(
        raw.contains(from),
        "注入の起点が {rel} に無い（{what}。形を変えたなら注入も追うこと）: {from}"
    );
    let hits = check(&raw.replacen(from, to, 1));
    assert!(
        hits.iter().any(|h| h.starts_with(&format!("{rel}:"))),
        "注入（{what}）を {rel} の file:line で名指せない: {hits:?}"
    );
}

#[test]
fn 外した注入を名指す() {
    let backend = read_raw(TMUX_BACKEND);
    // 1. 閉じる瞬間の門を外す（kill-pane の直前の要素を別の条件へ）
    assert_named(
        TMUX_BACKEND,
        &backend,
        "閉じる前の #{pane_dead} の確かめを外す",
        "        \"#{pane_dead}\".into(),\n        format!(\"kill-pane -t {pane}\"),",
        "        \"1\".into(),\n        format!(\"kill-pane -t {pane}\"),",
        backend_offenders,
    );
    // 名指す行は kill-pane の行
    {
        let injected = backend.replacen(
            "        \"#{pane_dead}\".into(),\n        format!(\"kill-pane -t {pane}\"),",
            "        \"1\".into(),\n        format!(\"kill-pane -t {pane}\"),",
            1,
        );
        let kill_line = injected[..injected
            .find("        format!(\"kill-pane -t {pane}\"),")
            .expect("kill-pane の行")]
            .matches('\n')
            .count()
            + 1;
        let hits = backend_offenders(&injected);
        assert!(
            hits.iter()
                .any(|h| h.starts_with(&format!("{TMUX_BACKEND}:{kill_line}（"))),
            "門を外した kill-pane の行（{kill_line}）を名指せない: {hits:?}"
        );
    }
    // 2. 回収の書き出しの条件をフックと別にする
    assert_named(
        TMUX_BACKEND,
        &backend,
        "回収の書き出しの条件を 1 実装から外す",
        "    let dump_if = dump_condition(false);",
        "    let dump_if = String::from(\"1\");",
        backend_offenders,
    );
    // 3. 相乗りを外す
    let tmux = read_raw(TMUX);
    assert_named(
        TMUX,
        &tmux,
        "器の一覧の書式から #{pane_dead_time} を外す",
        "\\t#{pane_dead_time}",
        "",
        listing_offenders,
    );
    assert_named(
        TMUX,
        &tmux,
        "一覧を読む口が死んだペインを覚えない",
        "crate::tmux_backend::note_dead_panes(",
        "let _ = (",
        listing_offenders,
    );
    // 4. 定期更新から外す・UI スレッドで呼ぶ
    let main = read_raw(MAIN);
    assert_named(
        MAIN,
        &main,
        "定期更新が回収を呼ばない",
        "tako_core::tmux_backend::reap_missed_pane_died(",
        "drop(",
        tick_offenders,
    );
    // 今の形は名指さない
    let mut hits = backend_offenders(&backend);
    hits.extend(listing_offenders(&tmux));
    hits.extend(tick_offenders(&main));
    assert!(hits.is_empty(), "今の形を名指した: {hits:?}");
}
