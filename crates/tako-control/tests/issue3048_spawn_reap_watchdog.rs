//! **#3048 の番犬**: 起こした子（`std::process::Child`）を wait せずに捨てる形を戻さない。
//!
//! ## 何が起きていたのか
//!
//! 境界 B8（`crates/tako-control/src/platform/os_integration.rs`）の macOS の `spawn_open`
//! （`Command::new("open")…spawn().map(|_| ())`）と `notify`（`Command::new("osascript")…spawn().is_ok()`）は、
//! 起こした子の `Child` をその場で捨てていた。`Child` は drop で wait しない（std の仕様）うえ、tako には子を
//! まとめて刈る仕組み（`waitpid(-1)`・SIGCHLD の無視）が無いので、unix では終わった子がゾンビ（`<defunct>`）
//! として GUI / remote daemon の終了まで残った。リンクの ⌘クリック・既定のアプリで開く・デスクトップ通知の
//! 1 回ごとに 1 つ増え、利用者ごとのプロセス数の上限の枠を占める。
//!
//! 今は境界 B8 の待たずに起こす子はすべて `spawn_reaped` の 1 実装を通り、起こした子は刈り取り係
//! `tako_core::probe::reap_in_background` へ渡る（A/B の旧経路 = `TAKO_3048_LEGACY=1` の腕だけが捨てる）。
//!
//! ## ここで止めるもの
//!
//! 1. [`起こした子を捨てる形が本番コードに無い`] — 4 クレートの本番コード（テスト領域は除く）で、
//!    `.spawn()` の結果（`Child`）を捨てる形を file:line で名指す。捨てる形 =
//!    `.spawn()…map(|_| ())` / `.is_ok()` / `.is_err()`・`let _ = ….spawn()…;`・`….spawn()?;` などの
//!    束縛しない文・`if let Ok(_) = ….spawn()`・`match ….spawn() { Ok(_) => … }`。
//!    捨ててよい理由がある行は `// tako:spawn-drop-ok <理由>` を同じ行か 3 行上までに書く
//! 2. [`境界b8の起こす子は刈り取りの1実装を通る`] — 禁止だけでなく寄せ先も縛る（#1496 の 2 本立て）:
//!    `os_integration.rs` の `.spawn()` は `spawn_reaped` の本文の中だけにあり、その本文は刈り取り係へ渡す
//! 3. [`修正前の形を名指しできる`] — 修正前の形（`spawn_open` / `notify` の捨てる形・寄せ先を通らない起動）の
//!    注入を 1 / 2 が行番号つきで名指し、束縛する・返す・待つ形は名指さないこと
//!
//! ## 相方
//!
//! 子の行方（修正前は `ps -o stat=` が Z のまま・修正後は居なくなる）の実測は `os_integration` の単体テスト
//! `issue3048_修正前の形は起こした子をゾンビのまま残す` / `issue3048_起こした子は刈り取られてゾンビで残らない`
//! （偽の `open` / `osascript` = `TAKO_3048_INJECT_LAUNCHER`。本物は起こさない）。

use std::path::{Path, PathBuf};

#[path = "common/production_range.rs"]
mod production_range;

const OS_INTEGRATION: &str = "crates/tako-control/src/platform/os_integration.rs";

/// 例外の目印（同じ行か 3 行上までのコメントに書く）
const MARKER: &str = "tako:spawn-drop-ok";

/// 引数なしの `spawn()` = `std::process::Command::spawn`（スレッドの `Builder::spawn(f)`・gpui の
/// `cx.spawn(…)` は引数を取るので当たらない）
const NEEDLE: &str = ".spawn()";

/// 結果を捨てるチェーン（`.spawn()` と結果のほどき = `?` / `.expect(…)` / `.map_err(…)` の直後に来たら捨てる形）
const DISCARD_CHAINS: &[&str] = &[".map(|_| ())", ".map(drop)", ".is_ok()", ".is_err()"];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("リポジトリルート")
}

fn read_rel(rel: &str) -> String {
    std::fs::read_to_string(repo_root().join(rel)).unwrap_or_else(|e| panic!("{rel} を読める: {e}"))
}

/// バイト位置の行番号（1 始まり）
fn line_at(text: &str, offset: usize) -> usize {
    text[..offset.min(text.len())].matches('\n').count() + 1
}

/// `open`（`(` / `[` / `{`）に対応する閉じ括弧の位置（コードだけの眺めの上で数える）
fn matching(view: &[u8], open: usize) -> Option<usize> {
    let (o, c) = match view[open] {
        b'(' => (b'(', b')'),
        b'[' => (b'[', b']'),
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

fn skip_ws(view: &[u8], mut p: usize) -> usize {
    while p < view.len() && view[p].is_ascii_whitespace() {
        p += 1;
    }
    p
}

/// `at` を含む文の頭（同じ深さで直前の `;` / `{` / `}` の次）。括弧の中（クロージャの本文など）は飛ばす
fn statement_start(view: &[u8], at: usize) -> usize {
    let mut depth = 0i32;
    let mut i = at;
    while i > 0 {
        i -= 1;
        match view[i] {
            b')' | b']' => depth += 1,
            b'(' | b'[' => depth -= 1,
            b';' | b'{' | b'}' if depth <= 0 => return i + 1,
            _ => {}
        }
    }
    0
}

/// 1 つの名指し（行は 1 始まり）
#[derive(Debug, PartialEq, Eq)]
struct Finding {
    line: usize,
    form: &'static str,
}

/// 本番コード（テスト領域は潰した原文）から、`.spawn()` の結果を捨てる形を探す。
///
/// 見るのはコードだけの眺め（コメント・文字列を潰す = 説明文や期待値の文字列を拾わない）で、
/// 目印（[`MARKER`]）だけは原文のコメントから読む
fn discarded_spawns(production: &str) -> Vec<Finding> {
    let view_text = production_range::code_view_of(production);
    let view = view_text.as_bytes();
    let raw_lines: Vec<&str> = production.lines().collect();
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(rel) = view_text[from..].find(NEEDLE) {
        let at = from + rel;
        from = at + NEEDLE.len();
        let line = line_at(&view_text, at);

        // 結果のほどき（`?` / `.expect(…)` / `.unwrap()` / `.map_err(…)` / `.ok()`）を読み飛ばす
        let mut p = from;
        let mut unwrapped = false;
        loop {
            p = skip_ws(view, p);
            let rest = &view_text[p..];
            if rest.starts_with('?') {
                p += 1;
                unwrapped = true;
            } else if rest.starts_with(".unwrap()") {
                p += ".unwrap()".len();
                unwrapped = true;
            } else if rest.starts_with(".ok()") {
                p += ".ok()".len();
                unwrapped = true;
            } else if let Some(name) = [".expect(", ".map_err(", ".context(", ".with_context("]
                .into_iter()
                .find(|n| rest.starts_with(*n))
            {
                let open = p + name.len() - 1;
                let Some(close) = matching(view, open) else {
                    break;
                };
                p = close + 1;
                unwrapped |= name == ".expect(";
            } else {
                break;
            }
        }
        p = skip_ws(view, p);
        let rest = &view_text[p..];
        let start = statement_start(view, at);
        let stmt = view_text[start..at].trim_start();

        let form = if DISCARD_CHAINS.iter().any(|c| rest.starts_with(c)) {
            Some("結果をその場で捨てる（`.map(|_| ())` / `.is_ok()` / `.is_err()`）")
        } else if stmt.contains("Ok(_) =") {
            Some("`if let Ok(_) = ….spawn()` で捨てる")
        } else if rest.starts_with('{') && stmt.contains("match ") {
            let arms = matching(view, p).map_or("", |close| &view_text[p..close]);
            arms.contains("Ok(_)")
                .then_some("`match ….spawn() { Ok(_) => … }` で捨てる")
        } else if rest.starts_with(';') {
            if stmt.starts_with("let _ ")
                || stmt.starts_with("let _=")
                || stmt.starts_with("let _:")
            {
                Some("`let _ = ….spawn()` で捨てる")
            } else if stmt.starts_with("let ") || stmt.starts_with("return") || stmt.contains(" = ")
            {
                None
            } else if unwrapped {
                // `Result` のまま文にすると must_use の警告になるので、捨てる文は必ずほどいてある。
                // ほどいていない `x.spawn();` は `Child` を返さない別物（`CloseMark::spawn` など）
                Some("束縛しない文で捨てる（`….spawn()?;` / `.expect(…);`）")
            } else {
                None
            }
        } else {
            None
        };
        let Some(form) = form else {
            continue;
        };
        let allowed = (line.saturating_sub(3)..=line)
            .filter_map(|l| l.checked_sub(1).and_then(|i| raw_lines.get(i)))
            .any(|l| l.contains(MARKER));
        if !allowed {
            found.push(Finding { line, form });
        }
    }
    found
}

/// `os_integration.rs` の本番コードで、`fn spawn_reaped` の本文の外にある `.spawn()` の行。
/// 本文が見つからなければ `Err`（寄せ先が消えた）
fn spawns_outside_reaper(production: &str) -> Result<Vec<usize>, String> {
    let view_text = production_range::code_view_of(production);
    let view = view_text.as_bytes();
    let head = view_text
        .find("fn spawn_reaped(")
        .ok_or("`fn spawn_reaped(` が無い（待たずに起こす子の 1 実装が消えた）")?;
    let open = head
        + view_text[head..]
            .find('{')
            .ok_or("`spawn_reaped` の本文の `{` が無い")?;
    let close = matching(view, open).ok_or("`spawn_reaped` の本文が閉じていない")?;
    let body = &view_text[open..close];
    if !body.contains("tako_core::probe::reap_in_background(child)") {
        return Err(format!(
            "{OS_INTEGRATION}:{}: `spawn_reaped` が起こした子を刈り取り係 \
             `tako_core::probe::reap_in_background` へ渡していない",
            line_at(&view_text, head)
        ));
    }
    let mut outside = Vec::new();
    let mut from = 0;
    while let Some(rel) = view_text[from..].find(NEEDLE) {
        let at = from + rel;
        from = at + NEEDLE.len();
        if !(open..close).contains(&at) {
            outside.push(line_at(&view_text, at));
        }
    }
    Ok(outside)
}

/// **1**: 4 クレートの本番コードに、起こした子を捨てる形が無い
#[test]
fn 起こした子を捨てる形が本番コードに無い() {
    let files = production_range::product_sources();
    let test_files = production_range::test_only_files(&files);
    let mut offenders = Vec::new();
    let mut scanned = 0usize;
    for rel in &files {
        if test_files.contains(rel) {
            continue;
        }
        let src = read_rel(rel);
        if !src.contains(NEEDLE) {
            continue;
        }
        scanned += 1;
        let production = production_range::scan(&src).text;
        for f in discarded_spawns(&production) {
            offenders.push(format!("{rel}:{}: {}", f.line, f.form));
        }
    }
    // 走査先を間違えていない（`.spawn()` を持つ本番のファイルが見つかっている）
    assert!(
        scanned >= 10,
        "`.spawn()` を持つ本番のファイルが {scanned} 本しか見つからない（走査先が間違っている）"
    );
    assert!(
        offenders.is_empty(),
        "起こした子（Child）を wait せずに捨てている:\n  {}\n\
         → unix では終わった子がゾンビ（<defunct>）として親の終了まで残る（#3048）。待つなら \
         `tako_core::probe::wait_with_timeout`、待たずに起こすなら刈り取り係 \
         `tako_core::probe::reap_in_background` へ渡す（境界 B8 は `os_integration::spawn_reaped`）。\
         捨ててよい理由があるなら `// {MARKER} <理由>` を書く",
        offenders.join("\n  ")
    );
}

/// **2**: 境界 B8 の `.spawn()` は `spawn_reaped` の本文の中だけ（寄せ先を縛る）
#[test]
fn 境界b8の起こす子は刈り取りの1実装を通る() {
    let src = read_rel(OS_INTEGRATION);
    let production = production_range::production(&src, OS_INTEGRATION);
    let outside = spawns_outside_reaper(&production).unwrap_or_else(|e| panic!("{e}"));
    assert!(
        outside.is_empty(),
        "境界 B8 が `spawn_reaped` を通らずに子を起こしている:\n  {}\n\
         → 待たずに起こす子は `spawn_reaped(&mut cmd)` で起こす（刈り取り係へ渡る = #3048）",
        outside
            .iter()
            .map(|l| format!("{OS_INTEGRATION}:{l}"))
            .collect::<Vec<_>>()
            .join("\n  ")
    );
    // 4 つの口（macOS の open / osascript・Windows の explorer.exe・その他 unix の xdg-open）が寄っている
    let view = production_range::code_view_of(&production);
    assert!(
        view.matches("spawn_reaped(").count() >= 5,
        "{OS_INTEGRATION}: `spawn_reaped(` の呼び手が足りない（定義 1 + 口 4 の想定）"
    );
}

/// **3**: 修正前の形の注入を 1 / 2 が行番号つきで名指し、束縛する・返す・待つ形は名指さない
#[test]
fn 修正前の形を名指しできる() {
    // 修正前の macOS の 2 つの口（main `99cd4ee` の `os_integration.rs` と同じ形）
    let before = "\
fn notify(title: &str, message: &str) -> bool {
    std::process::Command::new(\"osascript\")
        .args([\"-e\", script, message, title])
        .stdin(Stdio::null())
        .spawn()
        .is_ok()
}

fn spawn_open(args: &[&std::ffi::OsStr], what: Launch) -> Result<(), OsIntegrationError> {
    std::process::Command::new(\"open\")
        .args(args)
        .spawn()
        .map(|_| ())
        .map_err(|e| OsIntegrationError::Spawn { what, error: e.to_string() })
}
";
    let found = discarded_spawns(before);
    assert_eq!(
        found.iter().map(|f| f.line).collect::<Vec<_>>(),
        vec![5, 12],
        "修正前の notify（.is_ok()）と spawn_open（.map(|_| ())）を名指せていない: {found:?}"
    );

    // ほかの捨てる形（1 行ずつ。行番号 = 添字 + 1）
    let others = [
        "    let _ = cmd.spawn();",
        "    let _ = cmd.spawn().map_err(|e| e.to_string())?;",
        "    cmd.spawn()?;",
        "    cmd.spawn().expect(\"起こせる\");",
        "    if let Ok(_) = cmd.spawn() { ok = true; }",
        "    let ok = match cmd.spawn() { Ok(_) => true, Err(_) => false };",
        "    cmd.spawn().map_err(|e| e.to_string()).map(|_| ())",
        "    no_console_window(&mut cmd).spawn().is_err()",
    ];
    let text = format!("fn f() {{\n{}\n}}\n", others.join("\n"));
    let found: Vec<usize> = discarded_spawns(&text).iter().map(|f| f.line).collect();
    assert_eq!(
        found,
        (2..2 + others.len()).collect::<Vec<_>>(),
        "捨てる形の名指しが足りない・ずれている"
    );

    // 名指さない形: 束縛する・返す・待つ・刈り取り係へ渡す・`Child` を返さない別物・目印つき
    let fine = "\
fn g() -> std::io::Result<Child> {
    let mut child = cmd.spawn()?;
    let Ok(child) = command.spawn() else { return Err(e); };
    let child = match cmd.spawn() { Ok(child) => child, Err(e) => return Err(e) };
    tako_core::probe::reap_in_background(cmd.spawn()?);
    let out = cmd.spawn().map_err(spawn)?.wait_with_output();
    mark.spawn();
    let _io_thread = event_loop.spawn();
    spawn_reaped(&mut cmd).is_ok();
    // tako:spawn-drop-ok テストの意図した捨て方
    let _ = cmd.spawn();
    cmd.spawn()
}
";
    let found = discarded_spawns(fine);
    assert!(found.is_empty(), "捨てていない形を名指した: {found:?}");

    // 2: 寄せ先を通らない起動を名指す / 刈り取り係へ渡さない寄せ先を名指す
    let bypass = "\
fn spawn_reaped(cmd: &mut std::process::Command) -> std::io::Result<()> {
    let child = cmd.spawn()?;
    tako_core::probe::reap_in_background(child);
    Ok(())
}

fn notify() -> bool {
    let mut child = std::process::Command::new(\"osascript\").spawn().unwrap();
    child.wait().is_ok()
}
";
    assert_eq!(spawns_outside_reaper(bypass), Ok(vec![8]));
    let no_reap = bypass.replace(
        "tako_core::probe::reap_in_background(child);",
        "drop(child);",
    );
    assert!(
        spawns_outside_reaper(&no_reap).is_err(),
        "刈り取り係へ渡さない寄せ先を見逃した"
    );
}
