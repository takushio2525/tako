//! `tako master --tab` の新しいタブはプロファイルの `cwd` で開く（Issue #2989）。
//!
//! 起動の行に `cd` は入らないので、master / solo の作業フォルダは流し込み先のペインのシェルの
//! cwd で決まる。#2989 前の CLI は solo だけ新しいタブ（`Request::TabNew`）へフォルダを渡し、
//! master は `None`（アプリの既定）を渡していたので、専用プロファイルの master がプロジェクトでなく
//! アプリの既定のフォルダ（多くはホーム）で立った。いまは master / solo とも
//! `tako_control::orchestrator::master_launch::new_tab_cwd` の 1 実装で決める。
//!
//! このファイルは 2 段:
//!
//! - **実経路（unix）**: ビルドした `tako` を偽の GUI（要求を記録して決まった応答を返す Unix domain
//!   socket）へ向けて走らせ、`tab_new` の `cwd` を読む。本物の claude は起こさない（PATH の先頭の
//!   偽物は呼ばれたら印を残すだけ。`tako master` は起動の行を送るだけ）。本番の data dir・GUI へ
//!   届かないよう `TAKO_*` / `CLAUDE*` を全部外して一時の置き場と偽の GUI の口だけを渡す
//! - **番犬（全 OS）**: `src/main.rs` の master / solo の起動の関数が `resolve_launch_target` へ渡す
//!   新しいタブの cwd が、同じ 1 実装（種別だけ違う同じ形の呼び出し）から来ていることを見る。
//!   返答の配送で立てる master（`dispatch.rs` の `launch_master_for_response`）の `TabNew` も同じ。
//!   ずれたら `file:line` で名指しして落ちる
//!
//! 既知の穴（番犬）: 関数の本文は列 0 の `fn` から次の列 0 の `}` まで・引数の切り分けは括弧と
//! 文字列だけを数える素朴な読み。マクロで組んだ呼び出しや別の関数へ包んだ渡し方は見ない

use std::path::Path;

// --- 番犬（全 OS） ---

/// 新しいタブの cwd を `resolve_launch_target` へ渡す起動の関数と、その関数が渡す種別
const LAUNCHERS: &[(&str, &str)] = &[
    ("orchestrator_master", "ProfileKind::Master"),
    ("orchestrator_solo", "ProfileKind::Solo"),
];

/// 1 実装の名前（呼び出しの形で探す）
const ONE_IMPL: &str = "master_launch::new_tab_cwd(";

fn crate_dir() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn line_of(src: &str, offset: usize) -> usize {
    src[..offset].matches('\n').count() + 1
}

/// `open`（`(` の直後の位置）から対応する `)` までを、括弧の外の `,` で切る。
/// 返すのは（引数の文字列, その先頭の位置）の並びと、閉じ括弧の次の位置
fn split_args(src: &str, open: usize) -> (Vec<(String, usize)>, usize) {
    let bytes = src.as_bytes();
    let mut depth = 0usize;
    let mut args = Vec::new();
    let mut start = open;
    let mut i = open;
    let mut in_str = false;
    // 引数の位置は先頭の空白・改行を飛ばした所（`file:line` が引数の行を指すように）
    let at = |start: usize, end: usize| {
        start + (src[start..end].len() - src[start..end].trim_start().len())
    };
    while i < bytes.len() {
        let c = bytes[i];
        if in_str {
            if c == b'\\' {
                i += 2;
                continue;
            }
            if c == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        match c {
            b'"' => in_str = true,
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' if depth > 0 => depth -= 1,
            b')' => {
                let last = src[start..i].trim();
                if !last.is_empty() {
                    args.push((last.to_string(), at(start, i)));
                }
                return (args, i + 1);
            }
            b',' if depth == 0 => {
                args.push((src[start..i].trim().to_string(), at(start, i)));
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    (args, bytes.len())
}

/// 列 0 の `fn <name>(` から次の列 0 の `}` までの（開始位置, 本文）
fn fn_body<'a>(src: &'a str, name: &str) -> Option<(usize, &'a str)> {
    let head = format!("\nfn {name}(");
    let start = src.find(&head)? + 1;
    let end = src[start..]
        .find("\n}\n")
        .map_or(src.len(), |e| start + e + 2);
    Some((start, &src[start..end]))
}

/// 列 0 の `fn` / `pub fn` / `pub(crate) fn` で始まる関数のうち、`offset` を含むものの名前
fn enclosing_fn(src: &str, offset: usize) -> Option<String> {
    let before = &src[..offset];
    let mut best: Option<(usize, String)> = None;
    for prefix in ["\nfn ", "\npub fn ", "\npub(crate) fn "] {
        if let Some(pos) = before.rfind(prefix) {
            let name: String = before[pos + prefix.len()..]
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            if best.as_ref().is_none_or(|(p, _)| pos > *p) {
                best = Some((pos, name));
            }
        }
    }
    best.map(|(_, name)| name)
}

/// `let <ident> = …;` の右辺（`;` まで）とその位置
fn let_binding<'a>(body: &'a str, ident: &str) -> Option<(usize, &'a str)> {
    let head = format!("let {ident} = ");
    let start = body.find(&head)? + head.len();
    let end = body[start..].find(';')? + start;
    Some((start, &body[start..end]))
}

/// 新しいタブの cwd として渡す式から、束ねた変数名を取り出す（`x.as_deref()` / `x`）
fn ident_of(arg: &str) -> Option<&str> {
    let ident = arg.strip_suffix(".as_deref()").unwrap_or(arg);
    (ident != "None" && !ident.is_empty() && ident.chars().all(|c| c.is_alphanumeric() || c == '_'))
        .then_some(ident)
}

/// 1 実装の呼び出しの引数（`master_launch::new_tab_cwd(` の直後から）
fn one_impl_args(expr: &str) -> Option<Vec<String>> {
    let at = expr.find(ONE_IMPL)? + ONE_IMPL.len();
    let (args, _) = split_args(expr, at);
    Some(args.into_iter().map(|(a, _)| a).collect())
}

/// CLI（`src/main.rs`）の起動の関数を見る。ずれた箇所を `file:line: 理由` で返す
fn check_cli(src: &str, file: &str) -> Vec<String> {
    let mut errors = Vec::new();
    // `resolve_launch_target(` の呼び出しはすべて登録した起動の関数の中にある
    let mut from = 0;
    while let Some(pos) = src[from..].find("resolve_launch_target(") {
        let at = from + pos;
        from = at + 1;
        // 定義（`fn resolve_launch_target(`）は呼び出しではない
        if src[..at].ends_with("fn ") {
            continue;
        }
        let owner = enclosing_fn(src, at).unwrap_or_default();
        if !LAUNCHERS.iter().any(|(name, _)| *name == owner) {
            errors.push(format!(
                "{file}:{}: `{owner}` が resolve_launch_target を呼んでいる。新しいタブの cwd の渡し方を \
                 見る起動の関数（LAUNCHERS）へ登録し、`{ONE_IMPL}` の 1 実装から渡すこと（#2989）",
                line_of(src, at)
            ));
        }
    }
    for (name, kind) in LAUNCHERS {
        let Some((base, body)) = fn_body(src, name) else {
            errors.push(format!(
                "{file}: 起動の関数 `{name}` が見つからない（LAUNCHERS を直す）"
            ));
            continue;
        };
        let calls: Vec<usize> = body
            .match_indices("resolve_launch_target(")
            .map(|(i, _)| i)
            .collect();
        let [call] = calls.as_slice() else {
            errors.push(format!(
                "{file}:{}: `{name}` の resolve_launch_target の呼び出しが {} 本（1 本を想定）",
                line_of(src, base),
                calls.len()
            ));
            continue;
        };
        let (args, _) = split_args(body, call + "resolve_launch_target(".len());
        let Some((arg, arg_at)) = args.get(1) else {
            errors.push(format!(
                "{file}:{}: `{name}` の resolve_launch_target に新しいタブの cwd の引数が無い",
                line_of(src, base + call)
            ));
            continue;
        };
        let here = line_of(src, base + arg_at);
        let Some(ident) = ident_of(arg) else {
            errors.push(format!(
                "{file}:{here}: `{name}` が新しいタブの cwd に `{arg}` を渡している。\
                 `{ONE_IMPL}{kind}, resolved_cwd.as_deref(), …)` で束ねた変数を渡すこと\
                 （master と solo で渡し方をずらさない。#2989）"
            ));
            continue;
        };
        let Some((bind_at, expr)) = let_binding(body, ident) else {
            errors.push(format!(
                "{file}:{here}: `{name}` が渡す `{ident}` の束縛（let {ident} = …）が見つからない"
            ));
            continue;
        };
        let bind_line = line_of(src, base + bind_at);
        let Some(inner) = one_impl_args(expr) else {
            errors.push(format!(
                "{file}:{bind_line}: `{name}` の `{ident}`（{file}:{here} で resolve_launch_target へ\
                 渡している）が `{ONE_IMPL}…)` を通っていない。master と solo は同じ 1 実装で\
                 新しいタブの cwd を決める（#2989）"
            ));
            continue;
        };
        if !inner.first().is_some_and(|k| k.ends_with(kind)) {
            errors.push(format!(
                "{file}:{bind_line}: `{name}` が `{ONE_IMPL}` へ渡す種別が `{}`（`{kind}` を想定）",
                inner.first().map(String::as_str).unwrap_or("")
            ));
        }
        if inner.get(1).map(String::as_str) != Some("resolved_cwd.as_deref()") {
            errors.push(format!(
                "{file}:{bind_line}: `{name}` が `{ONE_IMPL}` へ渡すプロファイルの cwd が `{}`。\
                 `resolved_cwd.as_deref()`（`resolve_cwd_typed` の結果）を渡すこと（#2989）",
                inner.get(1).map(String::as_str).unwrap_or("")
            ));
        }
        if !body.contains("let resolved_cwd = profile.resolve_cwd_typed()") {
            errors.push(format!(
                "{file}:{}: `{name}` の `resolved_cwd` が `profile.resolve_cwd_typed()` から来ていない",
                line_of(src, base)
            ));
        }
    }
    errors
}

/// 返答の配送で立てる master（`dispatch.rs`）の `TabNew` の cwd も同じ 1 実装を通る
fn check_dispatch(src: &str, file: &str) -> Vec<String> {
    let Some((base, body)) = fn_body(src, "launch_master_for_response") else {
        return vec![format!(
            "{file}: `launch_master_for_response` が見つからない（番犬を直す）"
        )];
    };
    let Some(tab_new) = body.find("Request::TabNew {") else {
        return vec![format!(
            "{file}:{}: `launch_master_for_response` が TabNew を作っていない（番犬を直す）",
            line_of(src, base)
        )];
    };
    let Some(cwd_at) = body[tab_new..].find("cwd:").map(|i| tab_new + i) else {
        return vec![format!(
            "{file}:{}: `launch_master_for_response` の TabNew に cwd が無い",
            line_of(src, base + tab_new)
        )];
    };
    let field_end = body[cwd_at..]
        .find("\n        },")
        .map_or(body.len(), |i| cwd_at + i);
    let field = &body[cwd_at..field_end];
    let ok = one_impl_args(field).is_some_and(|args| {
        args.first()
            .is_some_and(|k| k.ends_with("ProfileKind::Master"))
            && args.get(1).map(String::as_str) == Some("plan.cwd.as_deref()")
    });
    if ok {
        Vec::new()
    } else {
        vec![format!(
            "{file}:{}: 返答の配送で立てる master の TabNew の cwd が \
             `{ONE_IMPL}ProfileKind::Master, plan.cwd.as_deref(), None)` を通っていない（#2989）",
            line_of(src, base + cwd_at)
        )]
    }
}

fn read(rel: &str) -> String {
    let path = crate_dir().join(rel);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{path:?} を読めない: {e}"))
        // 関数の本文の終わり（列 0 の `}`）を行末に依らず見つける
        .replace("\r\n", "\n")
}

const CLI_FILE: &str = "crates/tako-cli/src/main.rs";
const DISPATCH_FILE: &str = "crates/tako-control/src/dispatch.rs";

fn cli_src() -> String {
    read("src/main.rs")
}

fn dispatch_src() -> String {
    read("../tako-control/src/dispatch.rs")
}

#[test]
fn 番犬_masterとsoloは新しいタブのcwdを同じ1実装で渡す() {
    let mut errors = check_cli(&cli_src(), CLI_FILE);
    errors.extend(check_dispatch(&dispatch_src(), DISPATCH_FILE));
    assert!(
        errors.is_empty(),
        "新しいタブの cwd の渡し方がずれた（#2989）:\n{}",
        errors.join("\n")
    );
}

/// 注入: 本物のソースの 1 か所を書き換えると番犬が `file:line` で名指しする（番犬の空振りを防ぐ）
fn inject(src: &str, from: &str, to: &str) -> String {
    assert!(
        src.contains(from),
        "注入の元の字面が見つからない（番犬の注入を今のソースへ合わせる）: {from}"
    );
    src.replacen(from, to, 1)
}

fn assert_named(errors: &[String], file: &str, what: &str) {
    assert!(
        errors.iter().any(|e| {
            e.strip_prefix(file)
                .and_then(|rest| rest.strip_prefix(':'))
                .is_some_and(|rest| {
                    rest.split(':')
                        .next()
                        .is_some_and(|n| n.parse::<usize>().is_ok())
                })
        }),
        "{what}: file:line で名指ししていない: {errors:?}"
    );
}

#[test]
fn 番犬の注入_masterがnoneを渡すと名指す() {
    // #2989 の元の形（master だけ `None` を渡す）
    let src = inject(
        &cli_src(),
        "tab_naming.as_ref(),\n        new_tab_cwd.as_deref(),\n        use_tab,\n        &master_cmd_hint",
        "tab_naming.as_ref(),\n        None,\n        use_tab,\n        &master_cmd_hint",
    );
    let errors = check_cli(&src, CLI_FILE);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].contains("orchestrator_master") && errors[0].contains("`None`"));
    assert_named(&errors, CLI_FILE, "master の None");
}

#[test]
fn 番犬の注入_1実装を通らない渡し方を名指す() {
    let cases: &[(&str, &str, &str)] = &[
        // solo が 1 実装を迂回して立てたフォルダを直に渡す（#2989 前の solo の形）
        (
            "let new_tab_cwd = orchestrator::master_launch::new_tab_cwd(\n        orchestrator::ProfileKind::Solo,",
            "let new_tab_cwd = solo_dir.clone().or(orchestrator::master_launch::other(\n        orchestrator::ProfileKind::Solo,",
            "orchestrator_solo",
        ),
        // master が solo の種別で呼ぶ
        (
            "orchestrator::master_launch::new_tab_cwd(\n        orchestrator::ProfileKind::Master,",
            "orchestrator::master_launch::new_tab_cwd(\n        orchestrator::ProfileKind::Solo,",
            "orchestrator_master",
        ),
        // master がプロファイルの cwd を渡さない
        (
            "orchestrator::ProfileKind::Master,\n        resolved_cwd.as_deref(),\n        master_dir.as_deref(),",
            "orchestrator::ProfileKind::Master,\n        None,\n        master_dir.as_deref(),",
            "orchestrator_master",
        ),
    ];
    for (from, to, owner) in cases {
        let errors = check_cli(&inject(&cli_src(), from, to), CLI_FILE);
        assert!(
            errors.iter().any(|e| e.contains(owner)),
            "{owner} の注入を名指ししていない: {errors:?}"
        );
        assert_named(&errors, CLI_FILE, owner);
    }
}

#[test]
fn 番犬の注入_登録していない起動の関数を名指す() {
    let src = format!(
        "{}\nfn orchestrator_extra() {{\n    let _ = resolve_launch_target(None, None, true, \"x\", lang);\n}}\n",
        cli_src()
    );
    let errors = check_cli(&src, CLI_FILE);
    assert!(
        errors.iter().any(|e| e.contains("orchestrator_extra")),
        "{errors:?}"
    );
    assert_named(&errors, CLI_FILE, "未登録の起動の関数");
}

#[test]
fn 番犬の注入_返答の配送のtabnewが1実装を通らないと名指す() {
    let src = dispatch_src();
    let at = src
        .find("cwd: crate::orchestrator::master_launch::new_tab_cwd(")
        .expect("返答の配送の TabNew の cwd");
    let end = at
        + src[at..]
            .find(".map(|p| p.display().to_string()),")
            .expect("末尾")
        + ".map(|p| p.display().to_string()),".len();
    let injected = format!(
        "{}cwd: plan.cwd.as_ref().map(|p| p.display().to_string()),{}",
        &src[..at],
        &src[end..]
    );
    let errors = check_dispatch(&injected, DISPATCH_FILE);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_named(&errors, DISPATCH_FILE, "返答の配送");
}

// --- 実経路（unix） ---

#[cfg(unix)]
mod real_path {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixListener;
    use std::path::PathBuf;
    use std::process::{Command, Stdio};
    use std::sync::{Arc, Mutex};

    use serde_json::{json, Value};
    use tako_control::protocol::ResponseEnvelope;
    use tako_core::test_residue::ScratchDir;

    const TAB: u64 = 7;
    const PANE: u64 = 49;

    /// 偽 claude: 呼ばれたら印を残すだけ（`tako master` の preflight は PATH で見つかるかを見る）
    const FAKE_CLAUDE: &str = "#!/bin/sh\necho called >> \"$I2989_CLAUDE_LOG\"\nexit 0\n";

    struct Sandbox {
        dir: ScratchDir,
    }

    struct Run {
        code: i32,
        stderr: String,
        requests: Vec<Value>,
    }

    impl Run {
        /// `tab_new` の要求の並び（新しいタブを作った回数と渡した cwd）
        fn tab_news(&self) -> Vec<&Value> {
            self.requests
                .iter()
                .filter(|r| r["method"] == "tab_new")
                .collect()
        }

        /// 作った新しいタブの cwd（`null` = アプリの既定）。新しいタブは 1 枚のはず
        fn new_tab_cwd(&self) -> Option<PathBuf> {
            let tabs = self.tab_news();
            assert_eq!(tabs.len(), 1, "新しいタブは 1 枚: {:?}", self.requests);
            tabs[0]["params"]["cwd"]
                .as_str()
                .map(|s| real(Path::new(s)))
        }
    }

    /// 比べるのは実体（macOS の一時置き場は `/var` → `/private/var` の別名を持つ。GUI の
    /// `TabNew` も実体へ解いてから開くので、開くフォルダの同一性はこれで見る）
    fn real(p: &Path) -> PathBuf {
        std::fs::canonicalize(p).unwrap_or_else(|e| panic!("{p:?} の実体を取れない: {e}"))
    }

    impl Sandbox {
        fn new() -> Self {
            // 偽の GUI の socket が macOS の上限（104 バイト）に収まるよう短い名前にする
            let dir = ScratchDir::new("i2989");
            for d in ["data", "disc", "home", "tmp", "bin", "w", "proj"] {
                std::fs::create_dir_all(dir.path().join(d)).expect("砂場を作れる");
            }
            std::fs::write(
                dir.path().join("data/settings.json"),
                "{\"language\":\"ja\"}",
            )
            .expect("settings.json を書ける");
            let claude = dir.path().join("bin/claude");
            std::fs::write(&claude, FAKE_CLAUDE).expect("偽 claude を書ける");
            std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755))
                .expect("実行権を付けられる");
            let sb = Self { dir };
            // cwd あり / なし / 無いフォルダ の 3 つを master と solo の両方に置く
            let proj = sb.path().join("proj");
            let missing = sb.path().join("nope");
            for kind in ["profiles", "solo-profiles"] {
                let at = sb.path().join("data/orchestrator").join(kind);
                std::fs::create_dir_all(&at).expect("プロファイルの置き場");
                for (name, body) in [
                    ("p2989", format!("cwd: '{}'\n", proj.display())),
                    ("n2989", "effort: high\n".to_string()),
                    ("m2989", format!("cwd: '{}'\n", missing.display())),
                ] {
                    std::fs::write(at.join(format!("{name}.yaml")), body)
                        .expect("プロファイルを書ける");
                }
            }
            sb
        }

        fn path(&self) -> &Path {
            self.dir.path()
        }

        /// 要求を記録し、メソッドごとに決まった `result` を返す偽の GUI。
        /// `resolve_pane` は `null`（呼び出し元ペインが解けない = #567 の新しいタブへの退避）
        fn fake_gui(&self, tag: &str) -> (PathBuf, Arc<Mutex<Vec<Value>>>) {
            let path = self.path().join(format!("{tag}.sock"));
            let listener = UnixListener::bind(&path).expect("受け口を作れる");
            let seen = Arc::new(Mutex::new(Vec::new()));
            let log = Arc::clone(&seen);
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    let Ok(stream) = stream else { return };
                    let mut line = String::new();
                    let _ = BufReader::new(stream.try_clone().expect("複製できる"))
                        .read_line(&mut line);
                    let request: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
                    let result = match request["method"].as_str() {
                        Some("tab_new") => json!({ "tab": TAB, "pane": PANE }),
                        Some("tab_rename") => json!({ "tab": TAB, "title": "w" }),
                        Some("list") => json!({ "tabs": [] }),
                        _ => Value::Null,
                    };
                    log.lock().unwrap().push(request);
                    let reply = ResponseEnvelope::ok(1, result);
                    let mut stream = stream;
                    let _ = writeln!(
                        stream,
                        "{}",
                        serde_json::to_string(&reply).expect("応答を組める")
                    );
                }
            });
            (path, seen)
        }

        /// `tako <args>` を偽の GUI へ向けて走らせる（cwd は砂場の `w` = 呼び出したフォルダ）
        fn run(&self, tag: &str, args: &[&str], legacy: bool) -> Run {
            let (socket, seen) = self.fake_gui(tag);
            let mut command = Command::new(env!("CARGO_BIN_EXE_tako"));
            command
                .args(args)
                .current_dir(self.path().join("w"))
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            for (key, _) in std::env::vars_os() {
                let key = key.to_string_lossy().to_string();
                if key.starts_with("TAKO_") || key.starts_with("CLAUDE") || key == "CODEX_HOME" {
                    command.env_remove(key);
                }
            }
            command
                .env(
                    "PATH",
                    format!("{}:/usr/bin:/bin", self.path().join("bin").display()),
                )
                .env("SHELL", "/bin/sh")
                .env("TAKO_ISOLATED", "1")
                .env("TAKO_DATA_DIR", self.path().join("data"))
                .env("TAKO_DISCOVERY_DIR", self.path().join("disc"))
                .env("HOME", self.path().join("home"))
                .env("TMPDIR", self.path().join("tmp"))
                .env("TAKO_SOCKET", &socket)
                .env("TAKO_TOKEN", "t")
                .env("I2989_CLAUDE_LOG", self.path().join("claude.log"));
            if legacy {
                command.env("TAKO_2989_LEGACY", "1");
            }
            let out = command.output().expect("tako が終わる");
            let requests = seen.lock().unwrap().clone();
            let run = Run {
                code: out.status.code().unwrap_or(-1),
                stderr: String::from_utf8_lossy(&out.stderr).to_string(),
                requests,
            };
            eprintln!(
                "[2989] tako {} (legacy={legacy}): code={} tab_new={:?}\nstderr:\n{}",
                args.join(" "),
                run.code,
                run.tab_news()
                    .iter()
                    .map(|r| r["params"]["cwd"].clone())
                    .collect::<Vec<_>>(),
                run.stderr
            );
            assert!(
                !self.path().join("claude.log").exists(),
                "tako {} が claude を自分で起こした",
                args.join(" ")
            );
            run
        }
    }

    /// 受け入れ条件 1: cwd を持つプロファイルの `tako master -<名前> --tab` の新しいタブは
    /// プロファイルの cwd で開く。修正前（`TAKO_2989_LEGACY=1`）はアプリの既定（`cwd` なし）
    #[test]
    fn masterの新しいタブはプロファイルのcwdで開く() {
        let sb = Sandbox::new();
        let proj = real(&sb.path().join("proj"));
        let after = sb.run("ma", &["master", "-p2989", "--tab"], false);
        assert_eq!(after.code, 0, "{}", after.stderr);
        assert_eq!(after.new_tab_cwd(), Some(proj.clone()));
        let before = sb.run("mb", &["master", "-p2989", "--tab"], true);
        assert_eq!(before.code, 0, "{}", before.stderr);
        assert_eq!(
            before.new_tab_cwd(),
            None,
            "A/B の旧挙動（#2989 前）はアプリの既定で開く"
        );
        // solo は修正の前後で同じくプロファイルの cwd（揃った）
        let solo = sb.run("sa", &["solo", "-p2989", "--tab"], false);
        assert_eq!(solo.code, 0, "{}", solo.stderr);
        assert_eq!(solo.new_tab_cwd(), Some(proj));
    }

    /// #567: 呼び出し元ペインが解けず新しいタブへ立てる経路（`--tab` なし）も同じ 1 実装を通る
    #[test]
    fn 呼び出し元不明の新しいタブもプロファイルのcwdで開く() {
        let sb = Sandbox::new();
        let proj = real(&sb.path().join("proj"));
        for (tag, command) in [("mf", "master"), ("sf", "solo")] {
            let run = sb.run(tag, &[command, "-p2989"], false);
            assert_eq!(run.code, 0, "{command}: {}", run.stderr);
            assert!(
                run.requests.iter().any(|r| r["method"] == "resolve_pane"),
                "{command}: 呼び出し元ペインを問い合わせていない（--tab なしの経路を踏んでいない）"
            );
            assert_eq!(run.new_tab_cwd(), Some(proj.clone()), "{command}");
        }
    }

    /// 受け入れ条件 2 の境界 1: cwd の無いプロファイル。master は今と同じアプリの既定
    /// （#2989 の Issue の指定）、solo は呼び出したフォルダ（タブ名を付けたフォルダ = #2127）。
    /// 修正の前後で変わらない（A/B の両腕で同じ）
    #[test]
    fn cwdの無いプロファイルは今と同じ既定() {
        let sb = Sandbox::new();
        let caller = real(&sb.path().join("w"));
        for legacy in [false, true] {
            let master = sb.run(
                &format!("mn{}", u8::from(legacy)),
                &["master", "-n2989", "--tab"],
                legacy,
            );
            assert_eq!(master.code, 0, "{}", master.stderr);
            assert_eq!(master.new_tab_cwd(), None, "legacy={legacy}");
        }
        let solo = sb.run("sn", &["solo", "-n2989", "--tab"], false);
        assert_eq!(solo.code, 0, "{}", solo.stderr);
        assert_eq!(solo.new_tab_cwd(), Some(caller));
    }

    /// 受け入れ条件 2 の境界 2: 無いフォルダを cwd に持つプロファイルは、master も solo も
    /// タブを作る前に同じ理由で断る（空のタブを残さない）
    #[test]
    fn 無いcwdはmasterもsoloもタブを作る前に同じ理由で断る() {
        let sb = Sandbox::new();
        let missing = sb.path().join("nope").display().to_string();
        let master = sb.run("mm", &["master", "-m2989", "--tab"], false);
        let solo = sb.run("sm", &["solo", "-m2989", "--tab"], false);
        for (name, run) in [("master", &master), ("solo", &solo)] {
            assert_ne!(run.code, 0, "{name}: 無いフォルダで立った");
            assert!(run.tab_news().is_empty(), "{name}: 断る前にタブを作った");
            assert!(
                run.stderr.contains("プロファイルの cwd が存在しない")
                    && run.stderr.contains(&missing),
                "{name}: 理由が違う: {}",
                run.stderr
            );
        }
        let reason = |s: &str| {
            s.lines()
                .find(|l| l.contains("プロファイルの cwd が存在しない"))
                .map(str::to_string)
        };
        assert_eq!(
            reason(&master.stderr),
            reason(&solo.stderr),
            "master と solo で理由の行が違う"
        );
        assert_eq!(master.code, solo.code);
    }
}
