//! **#3147 の番犬**: 待ち受けの fd へ、受け入れのスレッドが閉じる瞬間と重なりうる syscall を当てる形を戻さない・
//! 足さない。
//!
//! ## 何が起きうるのか
//!
//! XNU の close は、閉じる fd の上で別のスレッドが syscall の途中だと、ソケット本体を排出中（`SS_DRAINING`）にして
//! 二度と戻さない。待ち受けのソケット本体は監督の持ち手（`ListenerKeeper`）・張り直した Server と共有しているので、
//! 受け入れのスレッドが accept の誤りか panic で抜けて fd を閉じる瞬間に、見張り（修正前は 250 ms ごとの
//! `getsockname` / `getpeername`）や開いている fd の走査が重なると、持ち手から張り直した受け入れのスレッドも、
//! 暇な後の最初の相手で ECONNABORTED を返して抜ける。GUI 内蔵の MCP の HTTP は同じ持ち手から立て直すので、
//! GUI を再起動するまで直らない。
//!
//! いまは、見張りは受け入れのスレッドの側が立てる印（写しの tiny_http に足した `AcceptThread`）を読み、走査は
//! 札（`FdScan` = `tiny_http::hold_listeners_open`）を持つ間だけ当てる。受け入れのスレッドは札が空くまで待って
//! 閉じるので、重ならない。
//!
//! ## ここで止めるもの（file:line で名指す）
//!
//! 1. 写し（`vendor/tiny_http/src/lib.rs`）: 受け入れのスレッドが待ち受けを `AcceptListener` で持ち、drop で
//!    印を立ててから、札（`hold_listeners_open()`）の内側で閉じる
//! 2. 境界 B4（`platform/local_endpoint.rs`）:
//!    - 名前を読む syscall（`getsockname` / `getpeername` を直に呼ぶ）と `/dev/fd` の列挙は `impl FdScan` の中だけ
//!    - 開いている fd を走査する関数は `FdScan::begin()` で札を取る
//!    - 札を取らない形（`FdScan::ungated()`）は A/B の旧アームだけ
//!    - 見張り（`listener_alive`）は fd に触れず、印（`has_ended()`）を読む
//! 3. 監督（`remote_accept.rs`）: 受け入れのスレッドの生死は `accept_alive` で見る。fd へ当てる修正前の見張り
//!    （`listener_fd_alive`）は、その中の A/B の旧アーム（`if self.cfg.watch_fd {`）だけ
//! 4. 製品コード全体: 自分が持っていない fd へ当てうる口（下の [`FD_TOUCHERS`]）を境界 B4 の外へ足さない。
//!    残しているものは理由つきの許可リスト（[`ALLOWED`]）
//! 5. A/B のゲート（`TAKO_3147_LEGACY`）は 1 か所で、検証プロセスの門の内側
//!
//! ## 残しているもの（重ならない・重なっても害が無い理由）
//!
//! - **持ち手の fd**: 閉じるのは監督の drop だけ。走査がその瞬間に重なるとソケットは排出中になるが、監督が
//!   居なくなった後に張り直す者は居ない
//! - **持ち手からの複製**（`clone_for_server`）: 自分の fd へ、監督が生きている間だけ当てる
//! - **別のプロセス**（`lsof`・`proc_pidfdinfo`）が覗く瞬間は、このプロセスの中の札では止められない
//!
//! ## 相方
//!
//! 振る舞い（macOS）: `remote::accept_tests::issue3147_*`・`mcp::http::tests::accept_error::issue3147_*`（fd を掴む窓を
//! `select` で広げ、修正前の形は張り直した後に答えず、修正後は答える）・`remote_accept::tests::issue3147_*`（見つける
//! 速さは両方の形で同じ）。写しの sha256 は `issue3101_tiny_http_drain_watchdog.rs`。

use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[path = "common/production_range.rs"]
mod production_range;

#[path = "common/call_graph.rs"]
mod call_graph;

const VENDOR: &str = "vendor/tiny_http/src/lib.rs";
const ENDPOINT: &str = "crates/tako-control/src/platform/local_endpoint.rs";
const ACCEPT: &str = "crates/tako-control/src/remote_accept.rs";

/// 自分が持っていない fd へ当てうる口
const FD_TOUCHERS: &[&str] = &[
    "libc::getsockname",
    "libc::getpeername",
    "libc::proc_pidfdinfo",
    "libc::F_GETFD",
];

/// 境界 B4 の外で [`FD_TOUCHERS`] を使ってよい所（ファイル, 口, 理由）
const ALLOWED: &[(&str, &str, &str)] = &[
    (
        "crates/tako-core/src/platform/fd_inherit.rs",
        "libc::F_GETFD",
        "fork した子の中（fd 表は子のもので、スレッドは 1 本 = 閉じる者と重ならない）",
    ),
    (
        "crates/tako-core/src/platform/procinfo/macos.rs",
        "libc::proc_pidfdinfo",
        "ペインの子孫のプロセスの待ち受けポートを引く（自分のプロセスの fd には当てない）",
    ),
];

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("crates/tako-control の 2 つ上がワークスペースルート")
        .to_path_buf()
}

fn read_rel(rel: &str) -> String {
    std::fs::read_to_string(workspace_root().join(rel))
        .unwrap_or_else(|e| panic!("{rel} が読める（消した / 改名したなら番犬も追うこと）: {e}"))
}

fn source(rel: &str, raw: &str) -> call_graph::Source {
    call_graph::Source::new(rel, &production_range::scan(raw).text)
}

/// 関数の本体（バイト位置）と `fn` の行。同じ名前が 2 つある（unix / Windows の `imp`）ときは `pick` 番目
fn fn_body(
    src: &call_graph::Source,
    owner: Option<&str>,
    name: &str,
    pick: usize,
) -> Option<(usize, usize, usize)> {
    src.fns()
        .iter()
        .filter(|f| f.name == name)
        .filter(|f| match (owner, &f.owner) {
            (None, call_graph::Owner::Free) => true,
            (Some(o), call_graph::Owner::Type(t)) => t == o,
            _ => false,
        })
        .nth(pick)
        .map(|f| (f.body.0, f.body.1 + 1, f.line))
}

fn missing(rel: &str, what: &str) -> String {
    format!("{rel}: `{what}` が無い（改名したなら番犬も追うこと。#3147）")
}

/// 本体に `order` がこの順に並んでいるか
fn in_order(
    rel: &str,
    src: &call_graph::Source,
    owner: Option<&str>,
    name: &str,
    order: &[&str],
    why: &str,
) -> Vec<String> {
    let Some((s, e, line)) = fn_body(src, owner, name, 0) else {
        return vec![missing(rel, &format!("fn {name}"))];
    };
    let mut from = s;
    for needle in order {
        match src.code[from..e].find(needle) {
            Some(at) => from += at + needle.len(),
            None => {
                return vec![format!(
                    "{rel}:{line}（fn {name}）: `{}` がこの順に並んでいない = {why}（#3147）",
                    order.join("` → `")
                )]
            }
        }
    }
    Vec::new()
}

fn vendor_offenders(raw: &str) -> Vec<String> {
    let src = source(VENDOR, raw);
    let mut out = in_order(
        VENDOR,
        &src,
        Some("AcceptListener"),
        "drop",
        &[
            ".store(true",
            "let _closing = hold_listeners_open();",
            "self.listener = None;",
        ],
        "受け入れのスレッドが、印を立ててから札の内側で待ち受けを閉じる形でない（走査の syscall と重なりうる）",
    );
    out.extend(in_order(
        VENDOR,
        &src,
        None,
        "hold_listeners_open",
        &["LISTENER_CLOSE", ".lock()"],
        "札が受け入れのスレッドの閉じる所と同じ錠でない",
    ));
    out.extend(in_order(
        VENDOR,
        &src,
        Some("Server"),
        "from_listener",
        &[
            "let server = AcceptListener {",
            "thread::spawn(",
            "server.accept()",
        ],
        "受け入れのスレッドが待ち受けを `AcceptListener` で持っていない（抜けても印が立たない）",
    ));
    out
}

/// 開いている fd を走査する関数（札を取る）
const SCANNERS: &[&str] = &[
    "accepted_conns",
    "shutdown_via_slot",
    "adopt_upgraded_socket",
    "adopt_listener",
];

fn endpoint_offenders(raw: &str) -> Vec<String> {
    let src = source(ENDPOINT, raw);
    let mut out = Vec::new();
    let in_scan = |at: usize| {
        src.fns().iter().any(|f| {
            matches!(&f.owner, call_graph::Owner::Type(t) if t == "FdScan")
                && (f.body.0..=f.body.1).contains(&at)
        })
    };
    // 直に当てる口（`name(` = 引数で受けた getsockname / getpeername）は FdScan の中だけ
    for needle in ["libc::getsockname(", "libc::getpeername(", "read_dir("] {
        for (at, _) in src.code.match_indices(needle) {
            if !in_scan(at) {
                out.push(format!(
                    "{ENDPOINT}:{}: `{needle}` を `FdScan` の外で当てている = 受け入れのスレッドが待ち受けを閉じる\
                     瞬間と重なりうる（札を取る走査 `FdScan::begin()` を通すこと。#3147）",
                    src.line_of(at)
                ));
            }
        }
    }
    // 走査する関数は札を取る。同じ名前の関数は「公開の口 → unix の実装 → Windows の実装」の順に並ぶ
    // （`shutdown_via_slot` は公開の口が別の名前なので unix の実装が先頭）
    for name in SCANNERS {
        let unix = usize::from(*name != "shutdown_via_slot");
        let Some((s, e, line)) = fn_body(&src, None, name, unix) else {
            out.push(missing(ENDPOINT, &format!("imp の fn {name}")));
            continue;
        };
        if !src.code[s..e].contains("let scan = FdScan::begin();") {
            out.push(format!(
                "{ENDPOINT}:{line}（fn {name}）: 札（`let scan = FdScan::begin();`）を取らずに開いている fd へ当てている\
                 （#3147）"
            ));
        }
    }
    // 札を取らない形は A/B の旧アームだけ
    for (at, _) in src.code.match_indices("ungated()") {
        let inside = |owner: Option<&str>, name: &str, pick: usize| {
            fn_body(&src, owner, name, pick).is_some_and(|(s, e, _)| (s..e).contains(&at))
        };
        let gated = inside(Some("FdScan"), "begin", 0)
            && src.code[..at]
                .rfind("if crate::remote_accept::issue3147_legacy() {")
                .is_some_and(|g| !src.code[g..at].contains('}'));
        let legacy_watch = inside(None, "listener_fd_alive", 1);
        let definition = src.code[..at].ends_with("fn ");
        if !(gated || legacy_watch || definition) {
            out.push(format!(
                "{ENDPOINT}:{}: 札を取らない走査（`FdScan::ungated()`）が #3147 の A/B の旧アームの外にある（#3147）",
                src.line_of(at)
            ));
        }
    }
    // 見張りは印を読む
    match fn_body(&src, None, "listener_alive", 1) {
        None => out.push(missing(ENDPOINT, "imp の fn listener_alive")),
        Some((s, e, line)) => {
            let body = &src.code[s..e];
            if !body.contains("has_ended()") || body.contains("FdScan") || body.contains("libc::") {
                out.push(format!(
                    "{ENDPOINT}:{line}（fn listener_alive）: 見張りが受け入れのスレッドの印（`has_ended()`）でなく\
                     待ち受けの fd を見ている（250 ms ごとに当たる修正前の形。#3147）"
                ));
            }
        }
    }
    out
}

fn accept_offenders(raw: &str) -> Vec<String> {
    let src = source(ACCEPT, raw);
    let mut out = Vec::new();
    let alive = fn_body(&src, Some("AcceptSupervisor"), "accept_alive", 0);
    if alive.is_none() {
        out.push(missing(ACCEPT, "fn accept_alive"));
    }
    for needle in [
        "local_endpoint::listener_fd_alive",
        "local_endpoint::listener_alive",
    ] {
        for (at, _) in src.code.match_indices(needle) {
            let inside = alive.is_some_and(|(s, e, _)| (s..e).contains(&at));
            let legacy_arm = src.code[..at]
                .rfind("if self.cfg.watch_fd {")
                .is_some_and(|g| !src.code[g..at].contains('}'));
            if !inside || (needle.ends_with("_fd_alive") && !legacy_arm) {
                out.push(format!(
                    "{ACCEPT}:{}: `{needle}` を `accept_alive`（fd へ当てるのは A/B の旧アーム \
                     `if self.cfg.watch_fd {{` の中だけ）を通さずに使っている（#3147）",
                    src.line_of(at)
                ));
            }
        }
    }
    for name in ["watch", "prune_locked", "revive"] {
        match fn_body(&src, Some("AcceptSupervisor"), name, 0) {
            None => out.push(missing(ACCEPT, &format!("fn {name}"))),
            Some((s, e, line)) => {
                if !src.code[s..e].contains("self.accept_alive(") {
                    out.push(format!(
                        "{ACCEPT}:{line}（fn {name}）: 受け入れのスレッドの生死を `accept_alive` で見ていない（#3147）"
                    ));
                }
            }
        }
    }
    out
}

/// 製品コードで、境界 B4 と許可リストの外にある [`FD_TOUCHERS`]
fn tree_offenders(files: &[(String, String)]) -> Vec<String> {
    let mut out = Vec::new();
    for (rel, raw) in files {
        if rel == ENDPOINT {
            continue;
        }
        let src = source(rel, raw);
        for needle in FD_TOUCHERS {
            if ALLOWED.iter().any(|(f, n, _)| f == rel && n == needle) {
                continue;
            }
            for (at, _) in src.code.match_indices(needle) {
                out.push(format!(
                    "{rel}:{}: `{needle}` を境界 B4（{ENDPOINT} の `FdScan`）の外で使っている。自分が持っていない fd へ\
                     当てると、受け入れのスレッドが待ち受けを閉じる瞬間と重なりうる。自分の fd だけ・別のプロセスだけなら\
                     理由を書いて許可リストへ足す（#3147）",
                    src.line_of(at)
                ));
            }
        }
    }
    out
}

/// 丸ごとテストのファイル（`#[cfg(test)] mod …;` で取り込まれるので、ファイルの中には cfg が無い）
fn is_test_file(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n == "tests.rs" || n.ends_with("_tests.rs") || n.starts_with("test_"))
}

fn product_files() -> Vec<(String, String)> {
    let root = workspace_root();
    let mut out = Vec::new();
    let mut stack = vec![root.join("crates")];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).expect("crates を読める").flatten() {
            let path = entry.path();
            if path.is_dir() {
                if !path
                    .file_name()
                    .is_some_and(|n| n == "target" || n == "tests")
                {
                    stack.push(path);
                }
            } else if path.extension().is_some_and(|e| e == "rs") && !is_test_file(&path) {
                let raw = std::fs::read_to_string(&path).unwrap_or_default();
                // 速さのため、口の字面が無いファイルは読み解かない
                if FD_TOUCHERS.iter().any(|n| raw.contains(n)) {
                    let rel = path.strip_prefix(&root).expect("ルートの下");
                    out.push((rel.to_string_lossy().replace('\\', "/"), raw));
                }
            }
        }
    }
    out
}

#[test]
fn 待ち受けのfdへ閉じる瞬間と重なるsyscallを当てない() {
    let mut hits = vendor_offenders(&read_rel(VENDOR));
    hits.extend(endpoint_offenders(&read_rel(ENDPOINT)));
    hits.extend(accept_offenders(&read_rel(ACCEPT)));
    let files = product_files();
    hits.extend(tree_offenders(&files));
    assert!(hits.is_empty(), "{}", hits.join("\n"));
    // 許可リストの空振り（消えた・改名した）を残さない
    for (file, needle, why) in ALLOWED {
        assert!(
            files
                .iter()
                .any(|(rel, raw)| rel == file && raw.contains(needle)),
            "許可リストの {file} の `{needle}`（{why}）がもう無い（消すこと）"
        );
    }
}

/// A/B の env を読むのは製品コードに 1 か所で、検証プロセスの門より後
#[test]
fn ab_のゲートは1か所で検証プロセスの門の内側() {
    let needle = "std::env::var(ISSUE3147_LEGACY_ENV)";
    let src = source(ACCEPT, &read_rel(ACCEPT));
    let at: Vec<usize> = src.code.match_indices(needle).map(|(i, _)| i).collect();
    assert_eq!(at.len(), 1, "{ACCEPT} で `{needle}` を読むのは 1 か所");
    let (s, e, line) = fn_body(&src, None, "issue3147_legacy", 0).expect("fn issue3147_legacy");
    assert!((s..e).contains(&at[0]), "{ACCEPT}:{line}");
    let gate = src.code[s..e]
        .find("is_verification_process()")
        .expect("検証プロセスの門");
    assert!(
        s + gate < at[0] && src.code[s + gate..at[0]].contains("&&"),
        "{ACCEPT}:{line}: 検証プロセスの門の内側で読んでいない = 本番で効く（#3147）"
    );
    for (rel, raw) in product_files() {
        assert!(
            !raw.contains("\"TAKO_3147_LEGACY\""),
            "{rel}: env の名前を直に書いている（`remote_accept::issue3147_legacy` を呼ぶこと）"
        );
    }
}

#[test]
fn 修正前の形の注入を名指す() {
    type Check = fn(&str) -> Vec<String>;
    // (説明, ファイル, 検査, 元, 先)
    let cases: &[(&str, &str, Check, &str, &str)] = &[
        (
            "受け入れのスレッドが札を取らずに閉じる",
            VENDOR,
            vendor_offenders,
            "        let _closing = hold_listeners_open();\n",
            "",
        ),
        (
            "受け入れのスレッドが印を立てない",
            VENDOR,
            vendor_offenders,
            "            .store(true, std::sync::atomic::Ordering::Release);\n",
            "            .load(std::sync::atomic::Ordering::Acquire);\n",
        ),
        (
            "受け入れのスレッドが素の待ち受けを持つ（上流の形）",
            VENDOR,
            vendor_offenders,
            "        let server = AcceptListener {",
            "        let _unused = AcceptListener {",
        ),
        (
            "見張りが待ち受けの fd を見る（修正前の形）",
            ENDPOINT,
            endpoint_offenders,
            "        Some(!watch.accept.has_ended())\n",
            "        listener_fd_alive(watch)\n",
        ),
        (
            "列挙が札を取らない（修正前の形）",
            ENDPOINT,
            endpoint_offenders,
            "    pub fn accepted_conns(local: SocketAddr) -> Vec<Accepted> {\n        let scan = FdScan::begin();\n",
            "    pub fn accepted_conns(local: SocketAddr) -> Vec<Accepted> {\n        let scan = FdScan::ungated();\n",
        ),
        (
            "引き当てが札を取らない（修正前の形）",
            ENDPOINT,
            endpoint_offenders,
            "    pub fn adopt_upgraded_socket(local: SocketAddr, peer: SocketAddr) -> Option<TcpStream> {\n        let scan = FdScan::begin();\n",
            "    pub fn adopt_upgraded_socket(local: SocketAddr, peer: SocketAddr) -> Option<TcpStream> {\n        let scan = FdScan::ungated();\n",
        ),
        (
            "FdScan の外で名前を読む",
            ENDPOINT,
            endpoint_offenders,
            "    pub fn accepted_peer(conn: &Accepted) -> SocketAddr {\n        conn.peer\n",
            "    pub fn accepted_peer(conn: &Accepted) -> SocketAddr {\n        unsafe { libc::getpeername(conn.fd, std::ptr::null_mut(), std::ptr::null_mut()) };\n        conn.peer\n",
        ),
        (
            "立て直した Server の待ち受けの fd の名前を札なしで読む",
            ENDPOINT,
            endpoint_offenders,
            "        let watch = watch(&server, held);\n",
            "        unsafe { libc::getsockname(held.fd, std::ptr::null_mut(), std::ptr::null_mut()) };\n        let watch = watch(&server, held);\n",
        ),
        (
            "札を取る門が旧アームの外でも札を取らない",
            ENDPOINT,
            endpoint_offenders,
            "            if crate::remote_accept::issue3147_legacy() {\n                return Self::ungated();\n            }\n",
            "            return Self::ungated();\n",
        ),
        (
            "監督の見張りが fd へ当てる（修正前の形）",
            ACCEPT,
            accept_offenders,
            "        if self.accept_alive(st.watch.as_ref()) == Some(false) {",
            "        if st.watch.as_ref().and_then(local_endpoint::listener_fd_alive) == Some(false) {",
        ),
        (
            "旧アームの外で fd へ当てる",
            ACCEPT,
            accept_offenders,
            "        watch.and_then(local_endpoint::listener_alive)\n",
            "        watch.and_then(local_endpoint::listener_fd_alive)\n",
        ),
        (
            "TTL の手放しが fd へ当てる（修正前の形）",
            ACCEPT,
            accept_offenders,
            "                && self.accept_alive(r.watch.as_ref()) != Some(true)",
            "                && r.watch.as_ref().and_then(local_endpoint::listener_fd_alive) != Some(true)",
        ),
    ];
    for (what, rel, check, from, to) in cases {
        let raw = read_rel(rel);
        assert!(check(&raw).is_empty(), "今の形を名指している: {rel}");
        assert!(
            raw.contains(from),
            "注入の起点が {rel} に無い（{what}。形を変えたなら注入も追うこと）: {from}"
        );
        let hits = check(&raw.replacen(from, to, 1));
        assert!(
            hits.iter()
                .any(|h| h.starts_with(&format!("{rel}:")) && h.contains("#3147")),
            "注入（{what}）を名指せない: {hits:?}"
        );
    }
    // 境界の外へ走査を足した形
    let added = [(
        "crates/tako-control/src/remote_http_recv.rs".to_string(),
        "fn peek(fd: i32) {\n    unsafe { libc::getpeername(fd, std::ptr::null_mut(), std::ptr::null_mut()) };\n}\n"
            .to_string(),
    )];
    let hits = tree_offenders(&added);
    assert!(
        hits.len() == 1 && hits[0].starts_with("crates/tako-control/src/remote_http_recv.rs:2:"),
        "{hits:?}"
    );
}

/// 待つ上限（混み合った CI を見込む。満たせば待たない）
const BUDGET: Duration = Duration::from_secs(30);

fn wait_until(mut cond: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + BUDGET;
    loop {
        if cond() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// 写しの口の振る舞い: 受け入れのスレッドが抜けたことは、待ち受けが閉じる前に分かる。札を持つ間は閉じず
/// （新しい接続が待ち行列へ入る）、札を放すと閉じる
#[test]
fn 素のtiny_httpは札を持つ間は待ち受けを閉じず抜けたことは先に分かる() {
    let server = tiny_http::Server::http("127.0.0.1:0").expect("bind");
    let addr = server.server_addr().to_ip().expect("TCP");
    let accept = server.accept_thread();
    assert!(!accept.has_ended(), "受け入れている間は居る");
    let open = tiny_http::hold_listeners_open();
    // drop は自分の待ち受けへ繋いで受け入れのスレッドを起こす
    drop(server);
    assert!(
        wait_until(|| accept.has_ended()),
        "抜けたことが、閉じるのを待たせている間に分からない"
    );
    assert!(
        TcpStream::connect(addr).is_ok(),
        "札を持っているのに待ち受けが閉じた"
    );
    drop(open);
    assert!(
        wait_until(|| TcpStream::connect(addr).is_err()),
        "札を放しても待ち受けが閉じない"
    );
}
