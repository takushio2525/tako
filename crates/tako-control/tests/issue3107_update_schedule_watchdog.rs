//! **#3107 の番犬**: アプリ内の自動更新確認（起動時 + 24 時間ごと）の待ちを、スリープ中に進まない timer
//! 1 本で取らない。
//!
//! ## なぜ縛るのか
//!
//! 自動確認のループは `check_all_channels()` の後に `cx.background_executor().timer(wait)` で 24 時間（失敗は
//! 1 時間・レート制限は解除時刻まで）を待っていた。GPUI の macOS の timer は `dispatch_after(DISPATCH_TIME_NOW +
//! 期間)` で、その時計（`mach_absolute_time`）はスリープ中に進まない。毎晩眠るノートでは「24 時間ごと」が
//! 実時間で 2〜3 日おきになり、夜間リリースの通知がその分遅れていた。修正後は期限を壁時計（unix 秒）で持ち、
//! 短い周期で起きて `update_checker::schedule_step` で比べる（FR-2.21.13）。
//!
//! ## 何を確かめるか（逆戻りは file:line を名指して落とす）
//!
//! 1. 待ちの全長（`CHECK_INTERVAL` / `RETRY_INTERVAL` / `retry_due_at(`）を tako-app の本番コードで使うのは
//!    `update_checker.rs` だけ（ループが全長を timer へ直に渡す形へ戻らない）
//! 2. main.rs の自動確認のループ（`update_checker::auto_check_enabled()` の `if` の本体）は
//!    `update_checker::schedule_step(` で判定し、`.timer(` に渡すのは `ScheduleStep::Sleep(nap)` の `nap` だけ。
//!    次の予定を `update_checker::publish_schedule(` で status へ載せる
//! 3. 検証の口（`TAKO_3107_*`）は `update_checker.rs` の定数でだけ字面を持ち、`std::env::var` で直に読まない
//!    （門 = `verification_env` / `verification_env_in` の内側でだけ読む = 本番の GUI では効かない）
//!
//! 期限の判定そのもの（「起きていた時間は 1 時間・壁時計では 25 時間」・時計の戻り・レート制限の解除時刻・
//! 毎晩眠るノートの 7 日間）は update_checker.rs の単体テスト `issue3107_*`、実経路（隔離 GUI で壁時計を
//! ずらして確認が走るかを A/B で見る）は `scripts/test-update-schedule-3107.sh`

use std::path::{Path, PathBuf};

#[path = "common/production_range.rs"]
mod production_range;

const MAIN: &str = "crates/tako-app/src/main.rs";
const CHECKER: &str = "crates/tako-app/src/update_checker.rs";
const APP_SRC: &str = "crates/tako-app/src";

/// 待ちの全長（tako-app の本番コードで使ってよいのは [`CHECKER`] だけ）
const LONG_WAITS: &[&str] = &["CHECK_INTERVAL", "RETRY_INTERVAL", "retry_due_at"];

/// 検証の口の定数名（`std::env::var(` で直に読まない）
const VERIFICATION_ENVS: &[&str] = &[
    "ISSUE3107_LEGACY_ENV",
    "AUTO_CHECK_OPT_IN_ENV",
    "POLL_OVERRIDE_ENV",
    "CLOCK_JUMP_ENV",
];

/// ループの目印（この `if` の本体が自動確認のループ）
const LOOP_GATE: &str = "update_checker::auto_check_enabled()";

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("リポジトリルート")
}

fn read_rel(rel: &str) -> String {
    std::fs::read_to_string(repo_root().join(rel)).unwrap_or_else(|e| panic!("{rel} を読める: {e}"))
}

/// 本番コードのコードだけの眺め（テスト領域・コメント・文字列を潰す。バイト長と行番号は原文と同じ）
fn production_view(src: &str, rel: &str) -> String {
    production_range::code_view_of(&production_range::production(src, rel))
}

/// バイト位置の行番号（1 始まり）
fn line_at(text: &str, offset: usize) -> usize {
    text[..offset.min(text.len())].matches('\n').count() + 1
}

fn is_ident(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// `word` が識別子として（前後が識別子の文字でない位置に）現れる行
fn word_lines(view: &str, word: &str) -> Vec<usize> {
    let bytes = view.as_bytes();
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(rel) = view[from..].find(word) {
        let at = from + rel;
        from = at + word.len();
        let before_ok = at == 0 || !is_ident(bytes[at - 1]);
        let after_ok = from >= bytes.len() || !is_ident(bytes[from]);
        if before_ok && after_ok {
            out.push(line_at(view, at));
        }
    }
    out
}

/// `open` の `{` / `(` に対応する閉じ括弧の位置
fn matching(view: &[u8], open: usize) -> Option<usize> {
    let (o, c) = match view[open] {
        b'(' => (b'(', b')'),
        b'{' => (b'{', b'}'),
        _ => return None,
    };
    let mut depth = 0usize;
    for (i, &b) in view.iter().enumerate().skip(open) {
        if b == o {
            depth += 1;
        } else if b == c {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
    }
    None
}

/// 1. 待ちの全長を [`CHECKER`] の外で使っている箇所（`(識別子, 行)`）
fn long_wait_uses(view: &str) -> Vec<(&'static str, usize)> {
    LONG_WAITS
        .iter()
        .flat_map(|w| word_lines(view, w).into_iter().map(move |l| (*w, l)))
        .collect()
}

/// 2. 自動確認のループの違反（行つきの文。空なら合格）
fn loop_violations(view: &str) -> Vec<String> {
    let Some(gate) = view.find(LOOP_GATE) else {
        return vec![format!(
            "`{LOOP_GATE}` の `if` が見つからない（ループの判定を 1 か所から外した）"
        )];
    };
    let bytes = view.as_bytes();
    let Some(open) = view[gate..].find('{').map(|r| gate + r) else {
        return vec![format!("{}: ループの本体が無い", line_at(view, gate))];
    };
    let Some(close) = matching(bytes, open) else {
        return vec![format!(
            "{}: ループの本体の閉じ括弧が無い",
            line_at(view, open)
        )];
    };
    let body = &view[open..close];
    let mut out = Vec::new();
    for need in [
        "update_checker::schedule_step(",
        "update_checker::publish_schedule(",
        "ScheduleStep::Sleep(nap)",
    ] {
        if !body.contains(need) {
            out.push(format!(
                "{}: 自動確認のループに `{need}` が無い（期限を壁時計で比べていない）",
                line_at(view, open)
            ));
        }
    }
    let mut from = 0;
    while let Some(rel) = body[from..].find(".timer(") {
        let at = from + rel;
        let arg_open = at + ".timer".len();
        let Some(arg_close) = matching(body.as_bytes(), arg_open) else {
            break;
        };
        let arg = body[arg_open + 1..arg_close].trim();
        if arg != "nap" {
            out.push(format!(
                "{}: 自動確認のループが `.timer({arg})` で待つ（渡してよいのは `ScheduleStep::Sleep(nap)` の `nap` だけ）",
                line_at(view, open + at)
            ));
        }
        from = arg_close;
    }
    out
}

/// 3. 検証の口を門の外（`std::env::var(` / `var_os(`）で直に読む箇所（`(定数, 行)`）
fn direct_env_reads(view: &str) -> Vec<(&'static str, usize)> {
    let mut out = Vec::new();
    for name in VERIFICATION_ENVS {
        for call in ["env::var(", "env::var_os("] {
            let needle = format!("{call}{name}");
            let mut from = 0;
            while let Some(rel) = view[from..].find(&needle) {
                let at = from + rel;
                out.push((*name, line_at(view, at)));
                from = at + needle.len();
            }
        }
    }
    out
}

/// tako-app/src の本番の `.rs`（リポジトリルートからの相対パス。ファイル丸ごとのテストは除く）
fn app_sources() -> Vec<String> {
    let all: Vec<String> = production_range::product_sources()
        .into_iter()
        .filter(|f| f.starts_with(&format!("{APP_SRC}/")))
        .collect();
    let test_only = production_range::test_only_files(&all);
    all.into_iter().filter(|f| !test_only.contains(f)).collect()
}

/// 本番コードのコードだけの眺め（下限の判定なし = 小さいファイルも走査する。行番号は原文と同じ）
fn scan_view(src: &str) -> String {
    production_range::code_view_of(&production_range::scan(src).text)
}

#[test]
fn issue3107_待ちの全長はupdate_checkerの外で使わない() {
    let files = app_sources();
    assert!(
        files.iter().any(|f| f == MAIN) && files.iter().any(|f| f == CHECKER),
        "tako-app のソースを列挙できていない: {} 本",
        files.len()
    );
    let mut found = Vec::new();
    for rel in files.iter().filter(|f| f.as_str() != CHECKER) {
        let view = scan_view(&read_rel(rel));
        for (word, line) in long_wait_uses(&view) {
            found.push(format!("{rel}:{line}: `{word}`"));
        }
    }
    assert!(
        found.is_empty(),
        "#3107: 自動確認の待ちの全長を update_checker.rs の外で使っている（timer 1 本で待つ形へ戻る）。\
         期限は `CheckSchedule::after` で壁時計に直し、ループは `schedule_step` で比べる:\n{}",
        found.join("\n")
    );
    // 正本の側には在る（名前を変えて番犬が空振りする形を落とす）
    let checker = production_view(&read_rel(CHECKER), CHECKER);
    for word in LONG_WAITS {
        assert!(
            !word_lines(&checker, word).is_empty(),
            "{CHECKER} に `{word}` が無い（番犬の見る名前を更新する）"
        );
    }
}

#[test]
fn issue3107_自動確認のループは壁時計の期限で比べる() {
    let view = production_view(&read_rel(MAIN), MAIN);
    let found = loop_violations(&view);
    assert!(
        found.is_empty(),
        "#3107: {MAIN} の自動確認のループ:\n{}",
        found
            .iter()
            .map(|f| format!("{MAIN}:{f}"))
            .collect::<Vec<_>>()
            .join("\n")
    );
}

#[test]
fn issue3107_検証の口は門の内側でだけ読む() {
    let src = read_rel(CHECKER);
    let view = production_view(&src, CHECKER);
    let found = direct_env_reads(&view);
    assert!(
        found.is_empty(),
        "#3107: 検証の口を `verification_env` の門の外で読んでいる（本番の GUI でも効いてしまう）:\n{}",
        found
            .iter()
            .map(|(name, line)| format!("{CHECKER}:{line}: `{name}`"))
            .collect::<Vec<_>>()
            .join("\n")
    );
    // 字面 `TAKO_3107_` を持つのは定数の定義だけ（原文の本番コードで数える）
    let production = production_range::production(&src, CHECKER);
    let literal_lines: Vec<(usize, &str)> = production
        .lines()
        .enumerate()
        .filter(|(_, l)| l.contains("\"TAKO_3107_"))
        .map(|(i, l)| (i + 1, l.trim()))
        .collect();
    assert_eq!(
        literal_lines.len(),
        VERIFICATION_ENVS.len(),
        "`TAKO_3107_*` の字面の数が定数の数と合わない: {literal_lines:?}"
    );
    for (line, text) in &literal_lines {
        assert!(
            text.starts_with("const ") || text.starts_with("pub const "),
            "{CHECKER}:{line}: `TAKO_3107_*` の字面を定数の外で使っている: {text}"
        );
    }
    // 定数はすべて門を通して読まれている（定義の外に 1 回以上現れる）
    for name in VERIFICATION_ENVS {
        assert!(
            word_lines(&view, name).len() >= 2,
            "{CHECKER}: `{name}` を定義しただけで読んでいない（番犬の見る名前を更新する）"
        );
    }
}

// ------------------------------------------------------------------- 注入（番犬が盲でないこと）

/// 修正前のループの形（`timer(wait)` で全長を待つ）
const INJECTED_OLD_LOOP: &str = r#"
fn f() {
    if update_checker::auto_check_enabled() {
        cx.spawn(async move |this, cx| loop {
            let wait = match result {
                Ok(_) => update_checker::CHECK_INTERVAL,
                Err(e) => e.retry_duration(),
            };
            cx.background_executor().timer(wait).await;
        })
        .detach();
    }
}
"#;

/// 修正後の形に、全長をそのまま待つ timer を 1 本足した形
const INJECTED_EXTRA_TIMER: &str = r#"
fn f() {
    if update_checker::auto_check_enabled() {
        cx.spawn(async move |this, cx| {
            update_checker::publish_schedule(schedule);
            match update_checker::schedule_step(&schedule, now, awake, poll, legacy) {
                update_checker::ScheduleStep::Sleep(nap) => {
                    cx.background_executor().timer(nap).await;
                }
                _ => {}
            }
            cx.background_executor().timer(Duration::from_secs(86400)).await;
        })
        .detach();
    }
}
"#;

#[test]
fn issue3107_注入_修正前のループの形を名指す() {
    let view = production_range::code_view_of(INJECTED_OLD_LOOP);
    let found = loop_violations(&view);
    assert!(
        found.iter().any(|f| f.contains("schedule_step")),
        "schedule_step の欠落を名指さない: {found:?}"
    );
    assert!(
        found.iter().any(|f| f.contains(".timer(wait)")),
        "全長の timer を名指さない: {found:?}"
    );
    let uses = long_wait_uses(&view);
    assert_eq!(uses, vec![("CHECK_INTERVAL", 6)], "全長の定数を名指さない");
}

#[test]
fn issue3107_注入_足した長いtimerを名指す() {
    let view = production_range::code_view_of(INJECTED_EXTRA_TIMER);
    let found = loop_violations(&view);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("Duration::from_secs(86400)"), "{found:?}");
    // 目印が消えたら（判定を 1 か所から外したら）落ちる
    let no_gate = production_range::code_view_of(&INJECTED_EXTRA_TIMER.replace(LOOP_GATE, "cond"));
    assert!(loop_violations(&no_gate)[0].contains("見つからない"));
}

#[test]
fn issue3107_注入_門の外の読みと似た名前() {
    let view = production_range::code_view_of(
        "fn f() { let a = std::env::var(CLOCK_JUMP_ENV); let b = std::env::var_os(ISSUE3107_LEGACY_ENV); }\n\
         fn g() { let c = verification_env(POLL_OVERRIDE_ENV); }\n",
    );
    assert_eq!(
        direct_env_reads(&view),
        vec![("ISSUE3107_LEGACY_ENV", 1), ("CLOCK_JUMP_ENV", 1)]
    );
    // 似た名前（`CLAUDE_SESSION_CHECK_INTERVAL`）とコメント・文字列は数えない
    let view = production_range::code_view_of(
        "const CLAUDE_SESSION_CHECK_INTERVAL: u8 = 1; // CHECK_INTERVAL\nfn f() { let s = \"RETRY_INTERVAL\"; }\n",
    );
    assert!(
        long_wait_uses(&view).is_empty(),
        "{:?}",
        long_wait_uses(&view)
    );
}
