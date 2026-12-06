//! **#3002 の番犬**: 器の `pane-died` フックの書き出しと `kill-pane` を、文脈のペインが死んでいる
//! ときだけ走る形（門 `#{pane_dead}`）から外さない。
//!
//! ## 何が起きていたのか
//!
//! 器の `pane-died` フック（`tmux_backend::pane_died_conf`）の `kill-pane` は対象を持たない
//! （`-t '#{hook_pane}'` は展開されないので既定の対象 = フックの文脈に任せる）。フックが走る前に
//! 自分の器が明示の kill で消えていると（別の器のフックの待ちの間に死んで並んだ pane-died を、
//! tako がペインを閉じる経路で先に消した）、tmux はフックの文脈を「いちばん最近使われたセッションの
//! 今のペイン」へ取り直す（3.6b の `notify_insert_hook`・3.8 の `hooks_insert` / `cmd_find_target` の
//! `cmd_find_from_nothing`）。門の無い形は**別の生きている器のペインを閉じ**（中の claude の worker ごと）、
//! **その器の名前で書き出しを作った**（3.6b で実測）。
//!
//! ## ここで止めるもの（逆戻りは file:line を名指して落とす）
//!
//! 1. `crates/tako-core/src/tmux_backend.rs` の製品コードで `kill-pane` を書く行は、どれも門
//!    `if -F '#{pane_dead}' { kill-pane }` の形（#2985 の回収の tmux の argv は、`kill-pane` の直前の要素が
//!    門 `"#{pane_dead}"`）。A/B の腕 `if ungated {` の中だけは修正前の素の `kill-pane`
//! 2. 書き出しの条件（`fn dump_condition` = フックと #2985 の回収の 1 実装）は、A/B の腕の外で
//!    `#{pane_dead}` を頭に組む（生きている器の名前で書き出さない）。フック（`fn pane_died_conf`）はそれを使う
//! 3. A/B のゲート（`TAKO_3002_LEGACY`）を読むのは製品コードに 1 か所（`tmux_backend::issue3002_legacy`）
//! 4. 上の検査が、門を外した注入（5 通り）を file:line で名指すこと
//!
//! ## 相方
//!
//! 実 tmux の再現（隔離ソケット・製品のフックの形・FIFO で窓を開ける注入）は
//! `tmux_backend::pane_died_tests::実tmux_自分の器が先に消えた後のフックは生きている器を閉じず書き出さない`
//! （門つき / 門なしを同じテストで走らせ、門なしで #3002 が再現することも確かめる）。

use std::path::{Path, PathBuf};

const TMUX_BACKEND: &str = "crates/tako-core/src/tmux_backend.rs";

/// 製品コードを持つ 4 クレート（A/B のゲートの数を数える範囲）
const ROOTS: &[&str] = &[
    "crates/tako-core/src",
    "crates/tako-control/src",
    "crates/tako-cli/src",
    "crates/tako-app/src",
];

/// 門つきの `kill-pane`（製品の字面と `format!` の中の字面）
const GATED_KILL: &[&str] = &[
    "if -F '#{pane_dead}' { kill-pane }",
    "if -F '#{{pane_dead}}' {{ kill-pane }}",
];

/// 書き出しの条件の頭の門（`format!` の中の字面と素の字面）
const DUMP_GATE: &[&str] = &["#{{&&:#{{pane_dead}},", "#{&&:#{pane_dead},"];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("リポジトリルート")
}

// 本番コードの範囲取りは 1 実装（#1420）。**切らずにテスト領域だけを潰す**ので行番号はずれない
#[path = "common/production_range.rs"]
mod production_range;

fn read_raw(rel: &str) -> String {
    std::fs::read_to_string(repo_root().join(rel))
        .unwrap_or_else(|e| panic!("{rel} を読めない（消した / 改名したなら番犬も追うこと）: {e}"))
}

/// 本番コードだけの眺め（テスト領域とコメントを同じバイト数の空白へ潰す。文字列は残す）。
/// tmux_backend.rs はテストが本番より厚いので下限を下げて読む（#2634 の番犬と同じ扱い）
fn product_view(raw: &str, rel: &str) -> String {
    let floor = if rel == TMUX_BACKEND {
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

/// 関数の本体と、その中の A/B の腕（`if ungated {` の then 側）の範囲（バイト位置）
struct FnView {
    head: usize,
    body: (usize, usize),
    ab_arms: Vec<(usize, usize)>,
}

/// `head`（`fn 名前(` の字面）で始まる関数を読む。無ければ None
fn fn_view(src: &str, head: &str) -> Option<FnView> {
    let at = src.find(head)?;
    let end = block_end(src, at)?;
    // 引数の並びの後ろの本体の `{`（引数の型に `{` は無い）
    let open = at + src[at..].find(") -> String {")? + ") -> String ".len();
    let mut ab_arms = Vec::new();
    let mut from = open;
    while let Some(i) = src[from..end].find("if ungated {") {
        let arm = from + i;
        let Some(arm_end) = block_end(src, arm) else {
            break;
        };
        ab_arms.push((arm, arm_end));
        from = arm_end;
    }
    Some(FnView {
        head: at,
        body: (open, end),
        ab_arms,
    })
}

/// 1 と 2 の本体: 本文（注入で差し替えられる）から、門を外した箇所を file:line で並べる
fn offenders(raw: &str) -> Vec<String> {
    let src = product_view(raw, TMUX_BACKEND);
    let mut out = Vec::new();
    let conf = fn_view(&src, "pub fn pane_died_conf(");
    let cond = fn_view(&src, "fn dump_condition(");
    for (name, view) in [("pane_died_conf", &conf), ("dump_condition", &cond)] {
        match view {
            None => out.push(format!(
                "{TMUX_BACKEND}: `fn {name}(… ) -> String {{` が無い（改名・形を変えたなら番犬も追うこと）"
            )),
            Some(v) if v.ab_arms.is_empty() => out.push(format!(
                "{TMUX_BACKEND}:{}（fn {name}）に A/B の腕 `if ungated {{` が無い（TAKO_3002_LEGACY=1 で修正前の形へ戻せない。形を変えたなら番犬も追うこと）",
                line_at(&src, v.head)
            )),
            Some(_) => {}
        }
    }
    let in_ab_arm = |at: usize| {
        [&conf, &cond]
            .into_iter()
            .flatten()
            .any(|v| v.ab_arms.iter().any(|&(s, e)| s <= at && at <= e))
    };

    // 1. kill-pane を書く行はどれも門の形（フックの字面 = 同じ行の門 / tmux の argv = 直前の要素の門）
    let mut offset = 0usize;
    let mut prev_line = "";
    for line in src.split_inclusive('\n') {
        let kills = line.matches("kill-pane").count();
        if kills > 0 && !in_ab_arm(offset) {
            let gated: usize = GATED_KILL.iter().map(|g| line.matches(g).count()).sum();
            let argv_gated = kills == 1 && prev_line.contains("\"#{pane_dead}\"");
            if gated < kills && !argv_gated {
                out.push(format!(
                    "{TMUX_BACKEND}:{}: 門の無い `kill-pane`（{}）= フックの文脈が別の器へ取り直されたとき、生きている器のペインを閉じる。`if -F '#{{pane_dead}}' {{ kill-pane }}` の形（argv なら直前の要素を `\"#{{pane_dead}}\"` の門）にすること（#3002）",
                    line_at(&src, offset),
                    line.trim()
                ));
            }
        }
        if !line.trim().is_empty() {
            prev_line = line;
        }
        offset += line.len();
    }

    // 2. 書き出しの条件の頭は #{pane_dead}（`fn dump_condition` の A/B の腕の外）・フックはそれを使う
    if let Some(v) = &cond {
        let (s, e) = v.body;
        let mut gated_dump = false;
        let mut offset = s;
        for line in src[s..e].split_inclusive('\n') {
            if !in_ab_arm(offset) && DUMP_GATE.iter().any(|g| line.contains(g)) {
                gated_dump = true;
            }
            offset += line.len();
        }
        if !gated_dump {
            out.push(format!(
                "{TMUX_BACKEND}:{}（fn dump_condition）: 書き出しの条件の頭に `#{{pane_dead}}` が無い = フックの文脈が別の生きている器へ取り直されたとき、その器の名前で書き出す。A/B の腕の外で `#{{&&:#{{pane_dead}},…}}` と組むこと（#3002）",
                line_at(&src, v.head)
            ));
        }
    }
    if let Some(v) = &conf {
        let (s, e) = v.body;
        if !src[s..e].contains("dump_condition(") {
            let at = src[s..e].find("  if -F '").map_or(v.head, |i| s + i);
            out.push(format!(
                "{TMUX_BACKEND}:{}（fn pane_died_conf）: 書き出しの条件を `dump_condition(` から取っていない = 書き出しの条件の頭の門（#{{pane_dead}}）を通らない（#3002）",
                line_at(&src, at)
            ));
        }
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
fn 器のpane_diedフックは文脈のペインが死んでいるときだけ書き出して閉じる() {
    let hits = offenders(&read_raw(TMUX_BACKEND));
    assert!(hits.is_empty(), "{}", hits.join("\n"));
}

#[test]
fn ab_のゲートは1か所() {
    let mut found = Vec::new();
    for (rel, raw) in product_files() {
        // 全ファイルを見るので下限は持たない（テスト領域を潰すだけ。#2980 の番犬と同じ読み方）
        for (i, line) in production_range::scan(&raw).text.lines().enumerate() {
            if line.contains("std::env::var(\"TAKO_3002_LEGACY\")") {
                found.push(format!("{rel}:{}", i + 1));
            }
        }
    }
    assert_eq!(
        found.len(),
        1,
        "A/B のゲート `TAKO_3002_LEGACY` を読むのは製品コードに 1 か所（tmux_backend::issue3002_legacy）: {found:?}"
    );
    assert!(found[0].starts_with(TMUX_BACKEND), "{found:?}");
}

#[test]
fn 門を外した注入を名指す() {
    let raw = read_raw(TMUX_BACKEND);
    let cases: &[(&str, &str, &str)] = &[
        (
            "門の定数を素の kill-pane へ",
            "const PANE_DIED_KILL: &str = \"if -F '#{pane_dead}' { kill-pane }\";",
            "const PANE_DIED_KILL: &str = \"kill-pane\";",
        ),
        (
            "フックの字面へ素の kill-pane を直書き",
            "  {kill}\n}} ; set -g remain-on-exit on",
            "  kill-pane\n}} ; set -g remain-on-exit on",
        ),
        (
            "A/B の腕の外（既定の腕）で素の kill-pane を選ぶ",
            "    } else {\n        PANE_DIED_KILL\n    };",
            "    } else {\n        \"kill-pane\"\n    };",
        ),
        (
            "フックが書き出しの条件を 1 実装から取らない",
            "    let dump_if = dump_condition(ungated);",
            "    let dump_if = String::from(\"1\");",
        ),
        (
            "書き出しの条件から #{pane_dead} を外す",
            "format!(\"#{{&&:#{{pane_dead}},{last_vessel_pane}}}\")",
            "last_vessel_pane.clone()",
        ),
    ];
    for &(what, from, to) in cases {
        assert!(
            raw.contains(from),
            "注入の起点が {TMUX_BACKEND} に無い（{what}。形を変えたなら注入も追うこと）: {from}"
        );
        let injected = raw.replacen(from, to, 1);
        let hits = offenders(&injected);
        // 名指す行は注入した行（注入の中で `kill-pane` を持つ行。無ければ最初の空でない行）か、
        // 書き出しの条件の行。位置は差し替えの起点から数える（同じ字面が他に在っても取り違えない）
        let line_of_to = {
            let at = raw.find(from).expect("注入の起点");
            let target = to
                .lines()
                .position(|l| l.contains("kill-pane"))
                .or_else(|| to.lines().position(|l| !l.trim().is_empty()))
                .unwrap_or(0);
            raw[..at].matches('\n').count() + 1 + target
        };
        let named_line = hits.iter().any(|h| {
            h.starts_with(&format!("{TMUX_BACKEND}:{line_of_to}:"))
                || (what.contains("書き出し")
                    && h.starts_with(&format!("{TMUX_BACKEND}:"))
                    && h.contains("書き出しの条件"))
        });
        assert!(
            named_line,
            "注入（{what}）を {TMUX_BACKEND} の file:line で名指せない（期待の行 {line_of_to}）: {hits:?}"
        );
    }
    // A/B の腕の中の素の kill-pane は名指さない（修正前の形へ戻す腕）
    assert!(
        offenders(&raw).is_empty(),
        "今の形を名指した: {:?}",
        offenders(&raw)
    );
}
