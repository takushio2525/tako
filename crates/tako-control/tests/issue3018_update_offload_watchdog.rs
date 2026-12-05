//! **#3018 の番犬**: `tako update`（status / check）を GUI のメインスレッドで待たない・更新確認の外部の待ちに上限を持つ・
//! `brew` / `gh` を素の名前で起こさない。
//!
//! ## なぜ縛るのか
//!
//! `Request::Update` の status は配布系統の判別（Caskroom の外の install なら `brew --version` と
//! `brew list --cask …`）を **2 回**（判別 + broken-brew の診断）走らせ、check は `gh auth token` と上限を設定していない
//! GitHub API の GET を待っていた。どちらも UI スレッドの同期の dispatch で答えていたので、その間 GUI の画面と
//! すべての IPC が止まった（本番の perf.log の `dispatch:Update` 581〜903ms。子にも HTTP にも上限が無いので、brew や
//! 回線が詰まればその分だけ固まる）。Update は ControlHost の実装（tako-app）で子を起こすので、#2956 の番犬
//! （tako-control / tako-core の呼び出しを辿る）には掛からない。
//!
//! ## 何を確かめるか（逆戻りは file:line を名指して落とす）
//!
//! 1. `prepare_offload` に `Request::Update` の腕があり、host の仕事（`update_status_job()` / `update_check_job(`）を
//!    `OffloadJob::UpdateStatus {` / `OffloadJob::UpdateCheck(` へ包む。A/B（`issue3018_legacy()`）の門を持つ
//! 2. その仕事は background から応答する: `run_reply` が両方を答え、`run_staged` は UI スレッドへの続きを作らない
//! 3. GUI の host（`impl SystemHost for TakoApp`）が `update_status_job` / `update_check_job` で仕事を渡す
//! 4. `update_checker.rs` の本番コードで `brew` / `gh` を素の名前で起こすのは A/B の腕（名前が `_legacy` で終わる関数）
//!    だけ。status / check の経路の関数（[`QUERY_PATH`]）は子を直に起こさず（`Command::new(` / `.output()` /
//!    `.status()` が無い）、brew / gh は PATH で引いた絶対パス（`update_cli(`）を上限つきの門番（`output_within(`）で待つ
//! 5. GitHub API の GET は上限（`timeout_global(`）を持つ
//! 6. status は判別を 1 回だけ行う: `update_status_json` の中の判別の呼び出しは 1 つで、判別をやり直す
//!    `diagnose_broken_brew()` は A/B の腕（`issue3018_legacy()` の直後）にだけ置く
//!
//! 実経路（眠ってから答える偽の brew / gh と答えない偽の GitHub API の隔離 GUI で、perf.log の
//! `メインスレッド専有: dispatch:Update` と並行した `tako list` の待ちを A/B で見る）は PR の本文と
//! `scripts/test-update-offload-3018.sh`。応答の同値（background と同期の腕）と A/B は dispatch.rs の単体テスト
//! `issue3018_*`、上限の打ち切りは update_checker.rs の単体テスト `issue3018_*`

use std::path::{Path, PathBuf};

const DISPATCH: &str = "crates/tako-control/src/dispatch.rs";
const MAIN: &str = "crates/tako-app/src/main.rs";
const CHECKER: &str = "crates/tako-app/src/update_checker.rs";

/// status / check の経路の関数（子を直に起こさない・上限なしで待たない）
const QUERY_PATH: &[&str] = &[
    "update_status_json",
    "update_check_json",
    "detect_install_method_probed",
    "brew_answer",
    "gh_auth_token",
    "check_all_channels_probed",
    "fetch_channels",
];

/// 上限つきの門番で brew / gh を問い合わせる関数（`(関数, 問い合わせる名前)`）
const PROBES: &[(&str, &str)] = &[("brew_answer", "\"brew\""), ("gh_auth_token", "\"gh\"")];

/// 素の名前の起動（`Command::new("brew")` ほか）
const BARE_SPAWNS: &[&str] = &["Command::new(\"brew\")", "Command::new(\"gh\")"];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("リポジトリルート")
}

// 本番コードの範囲取りは 1 実装（#1420）。**切らずにテスト領域だけを潰す**ので行番号はずれない
#[path = "common/production_range.rs"]
mod production_range;

/// 本番コードだけの眺め（テスト領域とコメントを同じバイト数の空白へ潰す。文字列は残す）
fn code_of(src: &str, rel: &str) -> String {
    production_range::code_view::without_comments(&production_range::production(src, rel))
}

struct Sources {
    dispatch: String,
    main: String,
    checker: String,
}

fn sources() -> Sources {
    let read = |rel: &str| {
        let src = std::fs::read_to_string(repo_root().join(rel))
            .unwrap_or_else(|e| panic!("{rel} を読めない: {e}"));
        code_of(&src, rel)
    };
    Sources {
        dispatch: read(DISPATCH),
        main: read(MAIN),
        checker: read(CHECKER),
    }
}

/// バイト位置の行番号（1 始まり）
fn line_at(src: &str, at: usize) -> usize {
    src[..at.min(src.len())].matches('\n').count() + 1
}

/// `open` の位置から始まる `{` に対応する `}` の位置（文字列の中の括弧は数えない）
fn block_end(src: &str, open: usize) -> Option<usize> {
    let code = production_range::code_view_of(src);
    let bytes = code.as_bytes();
    let start = code[open..].find('{').map(|i| open + i)?;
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

/// `sig` で始まる関数（か impl）の範囲。見つからなければ `None`
fn span(src: &str, sig: &str) -> Option<(usize, usize)> {
    let at = src.find(sig)?;
    Some((at, block_end(src, at)?))
}

/// 名前が `name` の関数（`fn name(`）の範囲
fn fn_span(src: &str, name: &str) -> Option<(usize, usize)> {
    span(src, &format!("fn {name}("))
}

fn all_at(hay: &str, needle: &str) -> Vec<usize> {
    hay.match_indices(needle).map(|(i, _)| i).collect()
}

/// `body` の中の `needle`（`OffloadJob::…`）で始まる腕。腕は次の `OffloadJob::` まで
fn job_arm_of<'a>(body: &'a str, needle: &str) -> Option<(usize, &'a str)> {
    let at = body.find(needle)?;
    let rest = &body[at + 1..];
    let stop = rest.find("OffloadJob::").map_or(rest.len(), |i| i + 1);
    Some((at, &body[at..at + stop]))
}

/// 位置 `at` を囲む関数の名前（`fn 名前(` を手前へ辿る）
fn enclosing_fn(src: &str, at: usize) -> String {
    let mut name = String::from("(ファイル先頭)");
    for line in src[..at].lines() {
        if let Some(n) = tako_core::source_scan::fn_head_name(line) {
            name = n.to_string();
        }
    }
    name
}

/// 位置 `at` の呼び出しが行頭（字下げの後）から始まるか（`.status()` が鎖の 1 段として置かれている形）
fn line_starts_with_call(src: &str, at: usize) -> bool {
    let line_start = src[..at].rfind('\n').map_or(0, |i| i + 1);
    src[line_start..at].trim().is_empty()
}

/// 位置 `at` の行とその手前 `n` 行（A/B の門の `if …legacy() {` と、その間のコメント行を含む窓）
fn preceding_lines(src: &str, at: usize, n: usize) -> &str {
    let mut from = at;
    for _ in 0..=n {
        match src[..from].rfind('\n') {
            Some(i) => from = i,
            None => return &src[..at],
        }
    }
    &src[from..at]
}

fn scan(s: &Sources) -> Vec<String> {
    let mut out = Vec::new();

    // 1. prepare_offload の腕
    match span(&s.dispatch, "pub fn prepare_offload(") {
        None => out.push(format!(
            "{DISPATCH}:1 `prepare_offload` が無い（走査の空振り）"
        )),
        Some((start, end)) => {
            let body = &s.dispatch[start..end];
            match body.find("Request::Update {") {
                None => out.push(format!(
                    "{DISPATCH}:{} `prepare_offload` に `Request::Update` の腕が無い。`tako update` の status / check を \
                     UI スレッドで待つ（#3018）。`host.update_status_job()` / `host.update_check_job(` を \
                     `OffloadJob::UpdateStatus` / `OffloadJob::UpdateCheck` へ",
                    line_at(&s.dispatch, start)
                )),
                Some(at) => {
                    let line = line_at(&s.dispatch, start + at);
                    let rest = &body[at + 1..];
                    let arm_end = rest.find("Request::").map_or(rest.len(), |i| i + 1);
                    let arm = &body[at..at + arm_end];
                    for (getter, job) in [
                        ("update_status_job()", "OffloadJob::UpdateStatus {"),
                        ("update_check_job(", "OffloadJob::UpdateCheck("),
                    ] {
                        if !arm.contains(getter) || !arm.contains(job) {
                            out.push(format!(
                                "{DISPATCH}:{line} `Request::Update` の腕が host の仕事（`{getter}`）を `{job}` へ包んでいない（#3018）"
                            ));
                        }
                    }
                    if !arm.contains("issue3018_legacy()") {
                        out.push(format!(
                            "{DISPATCH}:{line} `Request::Update` の腕に A/B の門（`issue3018_legacy()`）が無い（#3018）"
                        ));
                    }
                }
            }
        }
    }

    // 2. background から応答する（UI スレッドへ戻さない）
    match span(&s.dispatch, "fn run_reply(self)") {
        None => out.push(format!("{DISPATCH}:1 `run_reply` が無い（走査の空振り）")),
        Some((start, end)) => {
            let body = &s.dispatch[start..end];
            for needle in ["OffloadJob::UpdateStatus {", "OffloadJob::UpdateCheck("] {
                if !body.contains(needle) {
                    out.push(format!(
                        "{DISPATCH}:{} `run_reply` が `{needle}` を答えていない（background から応答する。#3018）",
                        line_at(&s.dispatch, start)
                    ));
                }
            }
            // status の応答は同期の腕と同じ関数で組む（`window_open` を足す 1 実装）
            if let Some((at, arm)) = job_arm_of(body, "OffloadJob::UpdateStatus {") {
                if !arm.contains("update_status_reply(") {
                    out.push(format!(
                        "{DISPATCH}:{} `run_reply` の `OffloadJob::UpdateStatus` が同期の腕と同じ `update_status_reply(` で\
                         組んでいない（応答の形が分かれる。#3018）",
                        line_at(&s.dispatch, start + at)
                    ));
                }
            }
        }
    }
    match span(&s.dispatch, "pub fn run_staged(self)") {
        None => out.push(format!("{DISPATCH}:1 `run_staged` が無い（走査の空振り）")),
        Some((start, end)) => {
            for needle in ["OffloadJob::UpdateStatus", "OffloadJob::UpdateCheck"] {
                for at in all_at(&s.dispatch[start..end], needle) {
                    out.push(format!(
                        "{DISPATCH}:{} `run_staged` が `{needle}` を UI スレッドへの続きへ回している\
                         （workspace に触らないので `run_reply` から応答する。#3018）",
                        line_at(&s.dispatch, start + at)
                    ));
                }
            }
        }
    }

    // 3. GUI の host が仕事を渡す
    match span(&s.main, "impl SystemHost for TakoApp {") {
        None => out.push(format!(
            "{MAIN}:1 `impl SystemHost for TakoApp` が無い（走査の空振り）"
        )),
        Some((start, end)) => {
            let body = &s.main[start..end];
            for (sig, shared) in [
                (
                    "fn update_status_job(",
                    "update_checker::update_status_json",
                ),
                ("fn update_check_job(", "update_checker::update_check_json"),
            ] {
                match span(body, sig) {
                    None => out.push(format!(
                        "{MAIN}:{} GUI の host が `{sig}` を渡していない（既定の `None` = 準備が同期の腕へ\
                         倒れ、UI スレッドで待つ。#3018）",
                        line_at(&s.main, start)
                    )),
                    Some((f_start, f_end)) => {
                        let f = &body[f_start..f_end];
                        if !f.contains("Some(") || f.contains("None") || !f.contains(shared) {
                            out.push(format!(
                                "{MAIN}:{} GUI の `{sig}` が同期の腕と同じ `{shared}` の仕事を渡していない\
                                 （`Some(Box::new(…))` で返す。#3018）",
                                line_at(&s.main, start + f_start)
                            ));
                        }
                    }
                }
            }
        }
    }

    // 4. brew / gh を素の名前で起こすのは A/B の腕だけ・status / check の経路は子を直に起こさない
    for needle in BARE_SPAWNS {
        for at in all_at(&s.checker, needle) {
            let func = enclosing_fn(&s.checker, at);
            if func.ends_with("_legacy") {
                continue;
            }
            out.push(format!(
                "{CHECKER}:{} `{needle}` を `{func}` で起こしている。GUI は長生きするので素の名前は PATH の空振りを\
                 繰り返す（#2513）。`update_cli(` で引いた絶対パスを上限つきの門番（`output_within(`）で待つ（#3018）。\
                 素の名前は A/B の腕（名前が `_legacy` で終わる関数）だけ",
                line_at(&s.checker, at)
            ));
        }
    }
    for name in QUERY_PATH {
        let Some((start, end)) = fn_span(&s.checker, name) else {
            out.push(format!(
                "{CHECKER}:1 status / check の経路の `fn {name}(` が無い（走査の空振り。改名したら QUERY_PATH も直す）"
            ));
            continue;
        };
        let body = &s.checker[start..end];
        for raw in ["Command::new(", ".output()", ".status()"] {
            for at in all_at(body, raw) {
                // `.status()` は子の待ちの鎖（行頭の `.status()`）だけを数える。`resp.status()`（HTTP の応答の
                // 状態コード）は子を待たない
                if raw == ".status()" && !line_starts_with_call(body, at) {
                    continue;
                }
                out.push(format!(
                    "{CHECKER}:{} status / check の経路の `{name}` が子を直に起こして待っている（`{raw}`）。\
                     上限が無いと brew / gh が詰まれば返らない（#3018）。門番 `output_within(` を通す",
                    line_at(&s.checker, start + at)
                ));
            }
        }
    }
    for (name, cli) in PROBES {
        let Some((start, end)) = fn_span(&s.checker, name) else {
            continue; // 無いことは上で名指し済み
        };
        let body = &s.checker[start..end];
        let line = line_at(&s.checker, start);
        if !body.contains(&format!("update_cli({cli})")) {
            out.push(format!(
                "{CHECKER}:{line} `{name}` が `update_cli({cli})`（PATH で引いた絶対パス = #2513）で起こしていない（#3018）"
            ));
        }
        if !body.contains("output_within(") {
            out.push(format!(
                "{CHECKER}:{line} `{name}` が上限つきの門番 `output_within(` で待っていない（#3018）"
            ));
        }
    }
    match fn_span(&s.checker, "update_cli") {
        None => out.push(format!("{CHECKER}:1 `fn update_cli(` が無い（#3018）")),
        Some((start, end)) => {
            if !s.checker[start..end].contains("find_in_process_path(") {
                out.push(format!(
                    "{CHECKER}:{} `update_cli` が `exe::find_in_process_path(` で引いていない（#2513 / #3018）",
                    line_at(&s.checker, start)
                ));
            }
        }
    }

    // 5. GitHub API の GET は上限を持つ
    if let Some((start, end)) = fn_span(&s.checker, "fetch_channels") {
        let body = &s.checker[start..end];
        if !body.contains("timeout_global(") {
            out.push(format!(
                "{CHECKER}:{} `fetch_channels` の GitHub API の GET に上限（`timeout_global(`）が無い。回線が詰まれば\
                 返らない（#3018）",
                line_at(&s.checker, start)
            ));
        }
    }

    // 6. status は判別を 1 回だけ行う
    if let Some((start, end)) = fn_span(&s.checker, "update_status_json") {
        let body = &s.checker[start..end];
        let detects = all_at(body, "detect_install_method");
        if detects.len() != 1 {
            out.push(format!(
                "{CHECKER}:{} `update_status_json` が配布系統の判別を {} 回呼んでいる（brew の子 2 本 × 回数。1 回の答えから\
                 broken-brew の診断を組む = `broken_brew_diagnosis(`。#3018）",
                line_at(&s.checker, start),
                detects.len()
            ));
        }
        for at in all_at(body, "diagnose_broken_brew()") {
            if !preceding_lines(body, at, 3).contains("issue3018_legacy()") {
                out.push(format!(
                    "{CHECKER}:{} `update_status_json` が判別をやり直す `diagnose_broken_brew()` を A/B の腕の外で\
                     呼んでいる（#3018。判別済みの答えから `broken_brew_diagnosis(` で組む）",
                    line_at(&s.checker, start + at)
                ));
            }
        }
    }
    out
}

#[test]
fn issue3018_tako_updateはメインスレッドで待たず外部の待ちに上限を持つ() {
    let found = scan(&sources());
    assert!(
        found.is_empty(),
        "#3018 の配線が欠けている（{} 件）:\n{}",
        found.len(),
        found.join("\n")
    );
}

#[test]
fn issue3018_走査が空振りしていない() {
    let s = sources();
    // 素の名前の起動が A/B の腕に実際に見えている（0 件なら 4 の走査が無意味に緑になる）
    for needle in BARE_SPAWNS {
        let hits = all_at(&s.checker, needle);
        assert!(!hits.is_empty(), "{CHECKER} の `{needle}` が見えない");
        for at in hits {
            assert!(
                enclosing_fn(&s.checker, at).ends_with("_legacy"),
                "{CHECKER}:{} の `{needle}` を囲む関数が読めていない",
                line_at(&s.checker, at)
            );
        }
    }
    // 経路の関数が実在し、空でない
    for name in QUERY_PATH {
        let (start, end) = fn_span(&s.checker, name)
            .unwrap_or_else(|| panic!("{CHECKER} の `fn {name}(` が見えない"));
        assert!(end > start + 20, "{CHECKER} の `fn {name}(` の本体が空");
    }
}

/// 注入を当てる（`from` が無ければ注入そのものが空振り = 落とす）
fn inject(base: &str, from: &str, to: &str, what: &str) -> String {
    assert!(base.contains(from), "注入「{what}」の当て先が無い: {from}");
    base.replacen(from, to, 1)
}

/// 注入した源の行番号（`needle` の最初の出現）
fn line_of(src: &str, needle: &str) -> usize {
    line_at(src, src.find(needle).expect("注入した箇所がある"))
}

fn assert_named(found: &[String], want: &str, what: &str) {
    assert!(
        found.iter().any(|f| f.starts_with(want)),
        "注入「{what}」を名指しできていない（期待 {want}）: {found:#?}"
    );
}

#[test]
fn issue3018_注入_準備の腕を外すと名指す() {
    let s = sources();
    let base = &s.dispatch;
    let (start, _) = span(base, "pub fn prepare_offload(").unwrap();
    let dispatch = inject(
        base,
        "Request::Update { action, channel }\n            if !issue3018_legacy()",
        "Request::UpdateGone { action, channel }\n            if !issue3018_legacy()",
        "準備の腕を外す",
    );
    let found = scan(&Sources {
        dispatch,
        ..sources()
    });
    assert_named(
        &found,
        &format!("{DISPATCH}:{}", line_at(base, start)),
        "準備の腕を外す",
    );
}

#[test]
fn issue3018_注入_ab門を外すと名指す() {
    let s = sources();
    let dispatch = inject(
        &s.dispatch,
        "            if !issue3018_legacy()\n                && matches!",
        "            if true\n                && matches!",
        "A/B の門を外す",
    );
    let line = line_of(
        &dispatch,
        "Request::Update { action, channel }\n            if true",
    );
    let found = scan(&Sources {
        dispatch,
        ..sources()
    });
    assert_named(&found, &format!("{DISPATCH}:{line}"), "A/B の門を外す");
}

#[test]
fn issue3018_注入_guiのhostが仕事を渡さないと名指す() {
    let s = sources();
    let main = inject(
        &s.main,
        "Some(Box::new(update_checker::update_status_json))",
        "None",
        "status の仕事を渡さない",
    );
    let (start, _) = span(&main, "impl SystemHost for TakoApp {").unwrap();
    let (f_start, _) = span(&main[start..], "fn update_status_job(").unwrap();
    let line = line_at(&main, start + f_start);
    let found = scan(&Sources { main, ..sources() });
    assert_named(&found, &format!("{MAIN}:{line}"), "status の仕事を渡さない");
}

#[test]
fn issue3018_注入_brewを素の名前で上限なしに戻すと名指す() {
    let s = sources();
    let (start, end) = fn_span(&s.checker, "brew_answer").unwrap();
    let body = &s.checker[start..end];
    let from = "    let Some(program) = update_cli(\"brew\") else {\n        return BrewAnswer::No;\n    };";
    assert!(body.contains(from), "注入の当て先が brew_answer の中に無い");
    let checker = inject(
        &s.checker,
        from,
        "    let _ = std::process::Command::new(\"brew\").args(args).status();\n    let program = String::new();",
        "brew を素の名前・上限なしで起こす",
    );
    let line = line_of(
        &checker,
        "    let _ = std::process::Command::new(\"brew\").args(args).status();",
    );
    let found = scan(&Sources {
        checker,
        ..sources()
    });
    assert_named(
        &found,
        &format!("{CHECKER}:{line}"),
        "brew を素の名前・上限なしで起こす",
    );
}

#[test]
fn issue3018_注入_github_apiの上限を外すと名指す() {
    let s = sources();
    let checker = inject(
        &s.checker,
        "config = config.timeout_global(Some(budget));",
        "config = config.http_status_as_error(false);",
        "GitHub API の上限を外す",
    );
    let (start, _) = fn_span(&checker, "fetch_channels").unwrap();
    let line = line_at(&checker, start);
    let found = scan(&Sources {
        checker,
        ..sources()
    });
    assert_named(
        &found,
        &format!("{CHECKER}:{line}"),
        "GitHub API の上限を外す",
    );
}

#[test]
fn issue3018_注入_statusで判別をやり直すと名指す() {
    let s = sources();
    let checker = inject(
        &s.checker,
        "        broken_brew_diagnosis(method)\n",
        "        diagnose_broken_brew()\n",
        "status で判別をやり直す",
    );
    let (start, end) = fn_span(&checker, "update_status_json").unwrap();
    let body = &checker[start..end];
    // 2 つ目の `diagnose_broken_brew()`（A/B の腕の外 = 注入したほう）
    let at = all_at(body, "diagnose_broken_brew()")[1];
    let line = line_at(&checker, start + at);
    let found = scan(&Sources {
        checker,
        ..sources()
    });
    assert_named(
        &found,
        &format!("{CHECKER}:{line}"),
        "status で判別をやり直す",
    );
}
