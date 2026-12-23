//! **#3147 / #3162 / #3171 の番犬**: 待ち受けの fd・引き当てた接続の複製・tiny_http が持つ接続の fd へ、閉じる
//! 瞬間と重なりうる syscall を当てる形を戻さない・足さない。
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
//! 受け入れた接続の側にも同じ穴があった（#3162）。要求ごとに引き当てた複製（`adopt_upgraded_socket`）を閉じる瞬間に、
//! ほかのワーカーの引き当て・受信の見張りの列挙が同じ番号に当たると、tiny_http が持つ元の接続が排出中になり、
//! keep-alive の次の要求を待てずに切れる。いまは、引き当ての返り値を包み（`AdoptedSocket`）にして、手放すと同じ札の
//! 内側で閉じる。
//!
//! tiny_http 自身が持つ接続の fd も同じだった（#3171）。1 つの接続に読み側と書き側の 2 本があり、片方を先に閉じるので、
//! 走査が重なると残った方の待つ読み書きが EBADF で返る（書いている途中の大きな応答が切れる・断りの後に本文を
//! 送っている相手の接続が切れる）。いまは、写しの `RefinedTcpStream` の drop がもう 1 枚の札
//! （`tiny_http::hold_connections_open`）の内側で閉じ、走査は 2 枚とも持つ間だけ当てる。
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
//! 5. A/B のゲート（`TAKO_3147_LEGACY` / `TAKO_3162_LEGACY` / `TAKO_3171_LEGACY`）は 1 か所で、検証プロセスの門の内側
//! 6. 引き当てた複製の閉じ方（境界 B4。#3162）:
//!    - 引き当ての公開の口は包み（`AdoptedSocket`）を返し、素の複製を返す `imp` の引き当てはその口からだけ呼ぶ
//!    - 包みの drop は `imp::close_adopted` を通り、札（`FdScan::begin()`）を取ってから閉じる。取らないのは A/B の
//!      旧アーム（`if super::issue3162_legacy() {`）だけ
//!    - 行き詰まりを作らない: 札を持つ関数の中で包みを作らない・手放さない（[`TAKES_HOLD`]）。札
//!      （`hold_listeners_open`）を取るのは境界 B4 の `FdScan::begin` だけ（ほかで持つと、その中の複製の drop が
//!      自分の札を待って止まる）
//! 7. tiny_http が持つ接続の fd の閉じ方（#3171）:
//!    - 写し（`vendor/tiny_http/src/util/refined_tcp_stream.rs`）の `RefinedTcpStream` は、`shutdown` の後に札
//!      （`hold_connections_open()`）を取ってから fd を閉じる
//!    - `FdScan::begin` は「待ち受けの札 → 接続の札」の順に 2 枚取る（逆の順に取る所を作らない）。接続の札を
//!      取らないのは A/B の旧アーム（`issue3171_legacy()`）だけ
//!    - 札を持つ関数の中で tiny_http の要求を手放さない（[`TAKES_HOLD`]）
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
//! 速さは両方の形で同じ）。引き当てた複製は `remote::adopted_close_tests::issue3162_*`（同じ接続の次の要求に答えるか）と
//! `platform::local_endpoint::tests::issue3162_*`（待つ読みの誤りの番号）。tiny_http が持つ接続の fd は
//! `remote::conn_close_tests::issue3171_*`（大きな応答が最後まで届くか）と `mcp::http::conn_close_tests::issue3171_*`
//! （それに加えて、断りの後の残りの本文を受け取るか）。
//! 写しの sha256 は `issue3101_tiny_http_drain_watchdog.rs`。

use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[path = "common/production_range.rs"]
mod production_range;

#[path = "common/call_graph.rs"]
mod call_graph;

const VENDOR: &str = "vendor/tiny_http/src/lib.rs";
const VENDOR_CONN: &str = "vendor/tiny_http/src/util/refined_tcp_stream.rs";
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
        None,
        "hold_connections_open",
        &["CONNECTION_CLOSE", ".lock()"],
        "接続の札が錠を取っていない（走査の間も接続の fd が閉じる。#3171）",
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

/// tiny_http が持つ接続の fd の閉じ方（#3171）
fn vendor_conn_offenders(raw: &str) -> Vec<String> {
    let src = source(VENDOR_CONN, raw);
    in_order(
        VENDOR_CONN,
        &src,
        Some("RefinedTcpStream"),
        "drop",
        &[
            ".shutdown(Shutdown::Read)",
            ".shutdown(Shutdown::Write)",
            "let _closing = crate::hold_connections_open();",
            "self.stream = None;",
        ],
        "接続の fd を札の内側で閉じる形でない（走査の syscall と重なると、もう片方で書いている応答が切れる。#3171）",
    )
}

/// 走査の札の取り方（#3171）: 待ち受け → 接続 の順に 2 枚。接続の札を取らないのは A/B の旧アームだけ
fn scan_hold_offenders(raw: &str) -> Vec<String> {
    let src = source(ENDPOINT, raw);
    in_order(
        ENDPOINT,
        &src,
        Some("FdScan"),
        "begin",
        &[
            "let listeners = tiny_http::hold_listeners_open();",
            "(!super::issue3171_legacy()).then(tiny_http::hold_connections_open);",
            "_listeners: Some(listeners),",
            "_connections: connections,",
        ],
        "走査が「待ち受けの札 → 接続の札」の順に 2 枚取って持つ形でない（tiny_http が接続の fd を閉じる瞬間と\
         重なりうる・取る順が割れると待ち合って止まる。#3171）",
    )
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
        // 引き当てた複製を札なしで閉じるのは #3162 の A/B の旧アームだけ
        let legacy_close = inside(None, "close_adopted", 0)
            && src.code[..at]
                .rfind("if super::issue3162_legacy() {")
                .is_some_and(|g| !src.code[g..at].contains('}'));
        let definition = src.code[..at].ends_with("fn ");
        if !(gated || legacy_watch || legacy_close || definition) {
            out.push(format!(
                "{ENDPOINT}:{}: 札を取らない形（`FdScan::ungated()`）が A/B の旧アームの外にある（#3147 / #3162）",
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

/// 札（`FdScan::begin()`）を取る口・取る口を通るもの。札を持つ関数の中で使うと、自分の札を待って止まる（#3162）
const TAKES_HOLD: &[&str] = &[
    "AdoptedSocket",
    "close_adopted(",
    "super::adopt_upgraded_socket(",
    "super::shutdown_accepted(",
    "super::accepted_conns(",
    "super::adopt_listener(",
    "tiny_http::Request",
];

/// 引き当てた複製の閉じ方（#3162）
fn adopted_offenders(raw: &str) -> Vec<String> {
    let src = source(ENDPOINT, raw);
    // 引き当ての公開の口は包みを返す
    let mut out = in_order(
        ENDPOINT,
        &src,
        None,
        "adopt_upgraded_socket",
        &["imp::adopt_upgraded_socket(", ".map(AdoptedSocket::new)"],
        "引き当てた複製を包み（`AdoptedSocket`）にして返していない（呼び手が札なしで閉じる。#3162）",
    );
    // 素の複製を返す `imp` の引き当ては、その口からだけ呼ぶ
    let public = fn_body(&src, None, "adopt_upgraded_socket", 0);
    for (at, _) in src.code.match_indices("imp::adopt_upgraded_socket(") {
        if !public.is_some_and(|(s, e, _)| (s..e).contains(&at)) {
            out.push(format!(
                "{ENDPOINT}:{}: 素の複製を返す `imp::adopt_upgraded_socket` を公開の口の外で呼んでいる = 札なしで閉じ、\
                 ほかのスレッドの走査と重なると接続が切れる（`adopt_upgraded_socket` を通すこと。#3162）",
                src.line_of(at)
            ));
        }
    }
    // 包みの drop は `close_adopted` を通り、札を取ってから閉じる
    out.extend(in_order(
        ENDPOINT,
        &src,
        Some("AdoptedSocket"),
        "drop",
        &["imp::close_adopted("],
        "包みの drop が札の内側で閉じる口（`imp::close_adopted`）を通っていない（#3162）",
    ));
    out.extend(in_order(
        ENDPOINT,
        &src,
        None,
        "close_adopted",
        &["FdScan::begin()", "drop(sock);", "drop(scan);"],
        "札（`FdScan::begin()`）を取ってから複製を閉じ、閉じてから放す形でない（走査の syscall と重なりうる。#3162）",
    ));
    // 札を持つ関数の中で、もう 1 枚取る口を使わない
    for f in src.fns() {
        let body = &src.code[f.body.0..=f.body.1];
        if f.name == "close_adopted" || !body.contains("FdScan::begin()") {
            continue;
        }
        for needle in TAKES_HOLD {
            for (at, _) in body.match_indices(needle) {
                out.push(format!(
                    "{ENDPOINT}:{}（fn {}）: 札を持つ関数の中で `{needle}` を使っている = 複製の drop か 2 枚目の札が\
                     自分の札を待って止まる（#3162）",
                    src.line_of(f.body.0 + at),
                    f.name
                ));
            }
        }
    }
    out
}

/// 写しの札の口（閉じる側が待つ相手）と、入れた Issue
const HOLDS: [(&str, &str); 2] = [
    ("hold_listeners_open", "#3162"),
    ("hold_connections_open", "#3171"),
];

/// 札を境界 B4 の外で取っている所（持ったまま引き当てた複製・tiny_http の要求を手放すと止まる。#3162 / #3171）
fn hold_offenders(files: &[(String, String)]) -> Vec<String> {
    let mut out = Vec::new();
    for (rel, raw) in files {
        let src = source(rel, raw);
        let begin = (rel == ENDPOINT)
            .then(|| fn_body(&src, Some("FdScan"), "begin", 0))
            .flatten();
        for (hold, issue) in HOLDS {
            for (at, _) in src.code.match_indices(hold) {
                if !begin.is_some_and(|(s, e, _)| (s..e).contains(&at)) {
                    out.push(format!(
                        "{rel}:{}: 札（`tiny_http::{hold}`）を境界 B4 の `FdScan::begin` の外で取っている = 持ったまま\
                         引き当てた複製か tiny_http の要求を手放すと自分を待って止まる（{issue}）",
                        src.line_of(at)
                    ));
                }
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
                if FD_TOUCHERS.iter().any(|n| raw.contains(n))
                    || HOLDS.iter().any(|(hold, _)| raw.contains(hold))
                {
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
    hits.extend(vendor_conn_offenders(&read_rel(VENDOR_CONN)));
    hits.extend(scan_hold_offenders(&read_rel(ENDPOINT)));
    hits.extend(endpoint_offenders(&read_rel(ENDPOINT)));
    hits.extend(adopted_offenders(&read_rel(ENDPOINT)));
    hits.extend(accept_offenders(&read_rel(ACCEPT)));
    let files = product_files();
    hits.extend(tree_offenders(&files));
    hits.extend(hold_offenders(&files));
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
    for (file, issue) in [(ACCEPT, "3147"), (ENDPOINT, "3162"), (ENDPOINT, "3171")] {
        let needle = format!("std::env::var(ISSUE{issue}_LEGACY_ENV)");
        let gate_fn = format!("issue{issue}_legacy");
        let src = source(file, &read_rel(file));
        let at: Vec<usize> = src.code.match_indices(&needle).map(|(i, _)| i).collect();
        assert_eq!(at.len(), 1, "{file} で `{needle}` を読むのは 1 か所");
        let (s, e, line) =
            fn_body(&src, None, &gate_fn, 0).unwrap_or_else(|| panic!("fn {gate_fn}"));
        assert!((s..e).contains(&at[0]), "{file}:{line}");
        let gate = src.code[s..e]
            .find("is_verification_process()")
            .expect("検証プロセスの門");
        assert!(
            s + gate < at[0] && src.code[s + gate..at[0]].contains("&&"),
            "{file}:{line}: 検証プロセスの門の内側で読んでいない = 本番で効く（#{issue}）"
        );
        for (rel, raw) in product_files() {
            assert!(
                rel == file || !raw.contains(&format!("\"TAKO_{issue}_LEGACY\"")),
                "{rel}: env の名前を直に書いている（{file} の `{gate_fn}` を呼ぶこと）"
            );
        }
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
        (
            "引き当てた複製を札を取らずに閉じる（#3162 の修正前の形）",
            ENDPOINT,
            adopted_offenders,
            "            FdScan::begin()\n        };\n",
            "            FdScan::ungated()\n        };\n",
        ),
        (
            "札を取らない閉じ方が旧アームの外にある",
            ENDPOINT,
            endpoint_offenders,
            "            FdScan::begin()\n        };\n",
            "            FdScan::ungated()\n        };\n",
        ),
        (
            "札を放してから複製を閉じる",
            ENDPOINT,
            adopted_offenders,
            "        drop(sock);\n        drop(scan);\n",
            "        drop(scan);\n        drop(sock);\n",
        ),
        (
            "包みの drop がそのまま閉じる",
            ENDPOINT,
            adopted_offenders,
            "        imp::close_adopted(unsafe {",
            "        drop(unsafe {",
        ),
        (
            "引き当ての公開の口が包まずに返す",
            ENDPOINT,
            adopted_offenders,
            "    imp::adopt_upgraded_socket(local, peer).map(AdoptedSocket::new)\n",
            "    imp::adopt_upgraded_socket(local, peer)\n",
        ),
        (
            "接続を畳む口が素の複製を閉じる（#3162 の修正前の形）",
            ENDPOINT,
            adopted_offenders,
            "        None => match adopt_upgraded_socket(local, conn.peer()) {",
            "        None => match imp::adopt_upgraded_socket(local, conn.peer()) {",
        ),
        (
            "札を持つ走査の中で引き当てて手放す（自分を待って止まる）",
            ENDPOINT,
            adopted_offenders,
            "    pub fn accepted_conns(local: SocketAddr) -> Vec<Accepted> {\n        let scan = FdScan::begin();\n",
            "    pub fn accepted_conns(local: SocketAddr) -> Vec<Accepted> {\n        let scan = FdScan::begin();\n        drop(super::adopt_upgraded_socket(local, local));\n",
        ),
        (
            "tiny_http が接続の fd を札を取らずに閉じる（#3171 の修正前の形）",
            VENDOR_CONN,
            vendor_conn_offenders,
            "        let _closing = crate::hold_connections_open();\n",
            "",
        ),
        (
            "tiny_http が接続の fd を drop の後に閉じる（札はもう放している）",
            VENDOR_CONN,
            vendor_conn_offenders,
            "        let _closing = crate::hold_connections_open();\n        self.stream = None;\n",
            "        let _closing = crate::hold_connections_open();\n",
        ),
        (
            "接続の札が錠を取らない",
            VENDOR,
            vendor_offenders,
            "        CONNECTION_CLOSE\n",
            "        LISTENER_CLOSE\n",
        ),
        (
            "走査が接続の札を取らない（#3171 の修正前の形）",
            ENDPOINT,
            scan_hold_offenders,
            "(!super::issue3171_legacy()).then(tiny_http::hold_connections_open);",
            "None;",
        ),
        (
            "走査が接続の札をその場で放す",
            ENDPOINT,
            scan_hold_offenders,
            "                _connections: connections,\n",
            "                _connections: None,\n",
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
            hits.iter().any(|h| h.starts_with(&format!("{rel}:"))
                && ["#3147", "#3162", "#3171"].iter().any(|i| h.contains(i))),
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
    // 境界の外で札を取る形（持ったまま複製・要求を手放すと止まる）
    for (hold, _) in HOLDS {
        let added = [(
            "crates/tako-control/src/remote_http_send.rs".to_string(),
            format!("fn quiet() {{\n    let _open = tiny_http::{hold}();\n}}\n"),
        )];
        let hits = hold_offenders(&added);
        assert!(
            hits.len() == 1
                && hits[0].starts_with("crates/tako-control/src/remote_http_send.rs:2:"),
            "{hits:?}"
        );
    }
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

/// このプロセスで開いている fd の数（一覧を開く 1 本も含む = 差だけを見る）
#[cfg(unix)]
fn open_fd_count() -> usize {
    std::fs::read_dir("/dev/fd").expect("/dev/fd").count()
}

/// 写しの口の振る舞い（#3171）: 札を持つ間は、応答を書き終えた接続の fd を 2 本とも閉じず（相手には終わりが
/// 届いている）、札を放すと閉じる。fd を数えるので子で走らせる
#[cfg(unix)]
#[test]
fn 素のtiny_httpは札を持つ間は接続のfdを閉じず応答の終わりは先に届く() {
    use std::io::{Read, Write};
    if tako_core::run_alone!(素のtiny_httpは札を持つ間は接続のfdを閉じず応答の終わりは先に届く)
    {
        return;
    }
    let server = tiny_http::Server::http("127.0.0.1:0").expect("bind");
    let addr = server.server_addr().to_ip().expect("TCP");
    let before = open_fd_count();
    let mut peer = TcpStream::connect(addr).expect("繋がる");
    peer.set_read_timeout(Some(BUDGET)).expect("読みの期限");
    peer.write_all(b"GET / HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
        .expect("要求を送れる");
    let open = tiny_http::hold_connections_open();
    // 札を持つスレッドで要求を手放すと自分を待って止まるので、受けて答えるのは別のスレッド
    let worker = std::thread::spawn(move || {
        let request = server.recv().expect("要求");
        request
            .respond(tiny_http::Response::from_string("ok"))
            .expect("応答を書ける");
        server
    });
    let mut answer = String::new();
    peer.read_to_string(&mut answer)
        .expect("札を持っていても応答の終わりは届く");
    assert!(answer.ends_with("ok"), "{answer}");
    // 相手 1 本 + 受け入れた側 2 本（読み側・書き側）
    assert_eq!(
        open_fd_count(),
        before + 3,
        "札を持っているのに接続の fd が閉じた"
    );
    drop(open);
    assert!(
        wait_until(|| open_fd_count() == before + 1),
        "札を放しても接続の fd が閉じない: {} 本（繋ぐ前 {before} 本）",
        open_fd_count()
    );
    drop(worker.join().expect("受けるスレッド"));
}
