//! **#3060 の番犬**: remote daemon が accept(2) の誤り 1 回で降りる形・理由を残さない形・GUI が起動時にしか
//! 立て直さない形を戻さない。
//!
//! ## 何が起きていたのか
//!
//! tiny_http 0.12.0 の受け入れのスレッドは accept の誤り（`EMFILE` / `ECONNABORTED`）を 1 回受けると待ち行列へ
//! 誤りを積んで抜け、待ち受けを閉じる。HTTP ワーカーはそれを「server が閉じた」と読んで全員で降り、`run_daemon` は
//! 後片付けをして終わっていた。理由は audit.log に残らず、GUI が daemon を立て直すのは GUI の起動時の 1 回だけ
//! だったので、スマホは GUI を再起動するまで繋がらなかった。CLI の `tako remote start` から起きた daemon は
//! 打ったシェルの fd の soft 上限（Finder 起動のペインなら 256）のままで、EMFILE に届きやすかった。
//!
//! いまは `remote_accept::AcceptSupervisor` が待ち受けのソケットの持ち手を持ち、誤り・受け入れのスレッドの消失を
//! 見つけたら同じソケットで張り直す（理由を audit.log へ 1 行）。諦めたときだけ理由つきで降り、GUI の 2 秒の確認が
//! 起動時と同じバックオフで起こし直す。
//!
//! ## ここで止めるもの（file:line で名指す）
//!
//! 1. `remote.rs` の `serve_http_requests` は監督（`server.next(`）から受ける。tiny_http の `recv` / `recv_timeout`
//!    を直に呼ばない（誤りを「server が閉じた」と読む修正前の形）
//! 2. `run_daemon`:
//!    - 待ち受け（`local_endpoint::bind(`）を監督（`AcceptSupervisor::new(`）に預けてから共有する（`Arc::new(server)`）
//!    - 自己疎通チェックの間も監督から受ける（`server.recv_timeout(` を直に呼ぶと、その間の誤りを捨てて
//!      「PID は生きているのに何も受けない」になる）
//!    - 待ち受けの前に fd の soft 上限を引き上げる（`audit_fd_limit()`）
//!    - 受信ループの戻り（`let exit = serve_http_requests(`）の後で降りた理由を残す（`record_serve_exit(`）
//! 3. `remote_accept.rs`:
//!    - `AcceptSupervisor::new` は待ち受けを引き当てる（`adopt_listener(`）
//!    - `next` は張り直す（`self.rearm(`）・見張る（`self.watch(`）・誤りを受け持つ（`self.fault(`）・張り直す前の
//!      待ち行列を読む（`try_recv()`）
//!    - `fault` は張り直しを予定する（`st.pending = Some(`）。すぐ諦める（`GiveUpWhy::Legacy`）のは A/B の旧アーム
//!      （`if self.cfg.legacy {`）の中だけ
//!    - `watch` は受け入れのスレッドの生死を見る（`accept_alive`。待ち受けの fd に触れない形の検査は
//!      `issue3147_listener_fd_watchdog`）
//!    - 張り直し・立ち直りの 1 行は `emit` を通し、`emit` は予備の fd を手放して書く（`with_spare_fd(`）。
//!      張り直すのは fd 表が満杯のときなので、予備が無いと audit.log を開けず理由が消える（実測で 6 回中 4 回）。
//!      `run_daemon` の降りた理由も同じく `with_spare_fd(|| record_serve_exit(` で書く
//! 4. GUI（`crates/tako-app/src/remote_panel.rs`）の 2 秒の確認（`refresh_remote_state`）は daemon が居ないときに
//!    起こし直しを判断する（`maybe_recover_remote_daemon(`）。判断は `recover_decision(` の 1 実装で、起こすのは
//!    起動時と同じ `spawn_remote_autostart(`
//! 5. A/B のゲート（`TAKO_3060_LEGACY`）と諦めるまでの時間の注入（`TAKO_3060_GIVE_UP_MS`）は製品コードに 1 か所ずつで、
//!    検証プロセスの門の内側で読む
//! 6. **#3067**: GUI 内蔵の MCP の HTTP（`crates/tako-control/src/mcp/http.rs`・`TAKO_MCP_URL`）も同じ根
//!    （修正前は `for request in server.incoming_requests()` = accept の誤り 1 回で反復が終わり、GUI を再起動するまで
//!    誰も受けない）。受けのループ（`serve_mcp_requests`）は監督（`sup.next(`）から受け、tiny_http の
//!    `incoming_requests()` / `recv` / `recv_timeout` を直に呼ばない。`McpServer::start_with` は待ち受けを監督に預ける
//!    （`AcceptSupervisor::new(`）。諦めた理由は予備の fd を手放して persist.log へ 1 行（`with_spare_fd(` +
//!    `http_accept_gave_up`・`start` の書き先は `crate::diag::persist_log(`）。A/B（`TAKO_3067_LEGACY`）は 1 か所で門の内側
//! 7. **#3079**: MCP の HTTP は GUI の中にあって起こし直す者が居ないので、監督が諦めても受けのループを抜けない
//!    （抜けると監督ごと持ち手が閉じてポートが空き、GUI を再起動するまで `TAKO_MCP_URL` が答えない）。
//!    `serve_mcp_requests` は fd 表の空きと間を待ち（`revive.wait(`）、試行の 1 行（`log(REVIVE,`）を書いてから
//!    同じソケットで立て直す（`sup.revive(`）。また諦めたら試行の結果の 1 行（`log(REVIVE_FAILED,`）。
//!    どの行も予備の fd を手放して書く（`with_spare_fd(|| log(`）。`start` は立て直しの形を A/B の門から引く
//!    （`RevivePolicy::current()`）。A/B（`TAKO_3079_LEGACY`）は 1 か所で門の内側。
//!    `AcceptSupervisor::revive` が手放す Server は背景で drop する（`release_retired_detached(`）。drop は自分の
//!    待ち受けへ connect するので、待ち行列が埋まっていると受けのスレッドが止まる（隔離 GUI で 23 秒）
//! 8. **#3098**: TTL を過ぎた張り直す前の Server の手放し（`prune_locked`。呼び手 `rearm` / `watch` は状態の錠を
//!    持ったまま）と監督の drop も、手放しの口（`self.release_servers(`）を通して背景で drop する
//!    （`release_retired_detached(`）。古い並びを先に手放してから複製を渡す（逆だと、背景が先に複製を手放し終えて
//!    呼び手のスレッドで drop する）。`remote_accept.rs` の中で呼び手のスレッドで drop する
//!    `release_retired(` は、`release_servers` の A/B の旧アーム（`if self.cfg.release_inline {`）の中だけ。
//!    A/B（`TAKO_3098_LEGACY`）は 1 か所で門の内側
//!
//! ## 相方
//!
//! 振る舞い: `remote::accept_tests::issue3060_*`（fd 表の注入で EMFILE と受け入れのスレッドの panic を起こす・
//! A/B の旧アームは降りる）・`remote_accept::tests::issue3060_*`・`platform::local_endpoint::tests::issue3060_*`・
//! `remote_autostart::tests::issue3060_*`・`mcp::http::tests::issue3067_*`（#3067）・
//! `mcp::http::tests::issue3079_*` / `remote_accept::tests::issue3079_*`（#3079）・
//! `remote_accept::tests::issue3098_*`（#3098。待ち行列を埋めて手放しが返るまでを測る・A/B の旧アームは止まる）。

use std::path::{Path, PathBuf};

#[path = "common/production_range.rs"]
mod production_range;

#[path = "common/call_graph.rs"]
mod call_graph;

const REMOTE: &str = "crates/tako-control/src/remote.rs";
const ACCEPT: &str = "crates/tako-control/src/remote_accept.rs";
const PANEL: &str = "crates/tako-app/src/remote_panel.rs";
const MCP_HTTP: &str = "crates/tako-control/src/mcp/http.rs";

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

/// コメント・文字列・テスト領域を潰した眺め
fn source(rel: &str, raw: &str) -> call_graph::Source {
    call_graph::Source::new(rel, &production_range::scan(raw).text)
}

/// 関数の本体（`{` から `}` まで。バイト位置）と `fn` の行
fn fn_body(
    src: &call_graph::Source,
    owner: Option<&str>,
    name: &str,
) -> Option<(usize, usize, usize)> {
    src.fns()
        .iter()
        .filter(|f| f.name == name)
        .find(|f| match (owner, &f.owner) {
            (None, call_graph::Owner::Free) => true,
            (Some(o), call_graph::Owner::Type(t)) => t == o,
            _ => false,
        })
        .map(|f| (f.body.0, f.body.1 + 1, f.line))
}

fn missing(rel: &str, what: &str) -> String {
    format!("{rel}: `{what}` が無い（改名したなら番犬も追うこと。#3060）")
}

/// 関数の本体に要る呼び出し（無ければ `fn` の行で名指す）と、置いてはいけない呼び出し（その行で名指す）
struct Rule<'a> {
    owner: Option<&'a str>,
    name: &'a str,
    need: &'a [(&'a str, &'a str)],
    forbid: &'a [(&'a str, &'a str)],
}

fn check(rel: &str, raw: &str, rules: &[Rule]) -> Vec<String> {
    let src = source(rel, raw);
    let mut out = Vec::new();
    for rule in rules {
        let Some((s, e, line)) = fn_body(&src, rule.owner, rule.name) else {
            out.push(missing(rel, &format!("fn {}", rule.name)));
            continue;
        };
        let body = &src.code[s..e];
        for (needle, why) in rule.need {
            if !body.contains(needle) {
                out.push(format!(
                    "{rel}:{line}（fn {}）: `{needle}` が無い = {why}（#3060）",
                    rule.name
                ));
            }
        }
        for (needle, why) in rule.forbid {
            for (at, _) in body.match_indices(needle) {
                out.push(format!(
                    "{rel}:{}（fn {}）: `{needle}` = {why}（#3060）",
                    src.line_of(s + at),
                    rule.name
                ));
            }
        }
    }
    out
}

/// 本体の中で `order` の呼び出しがこの順に並んでいるか（無いものは `check` が名指す）
fn order(
    rel: &str,
    raw: &str,
    owner: Option<&str>,
    name: &str,
    order: &[&str],
    why: &str,
) -> Vec<String> {
    let src = source(rel, raw);
    let Some((s, e, line)) = fn_body(&src, owner, name) else {
        return vec![missing(rel, &format!("fn {name}"))];
    };
    let body = &src.code[s..e];
    let at: Vec<Option<usize>> = order.iter().map(|n| body.find(n)).collect();
    let mut out = Vec::new();
    for pair in at.windows(2) {
        if let [Some(a), Some(b)] = pair {
            if a > b {
                out.push(format!(
                    "{rel}:{line}（fn {name}）: `{}` の並び（{}）が崩れている = {why}（#3060）",
                    order.join("` → `"),
                    src.line_of(s + b)
                ));
            }
        }
    }
    out
}

fn remote_offenders(raw: &str) -> Vec<String> {
    let mut out = check(
        REMOTE,
        raw,
        &[
            Rule {
                owner: None,
                name: "serve_http_requests",
                need: &[(
                    "server.next(",
                    "受信が待ち受けの監督を通らない（accept の誤りで張り直せない）",
                )],
                forbid: &[
                    (
                        ".recv_timeout(",
                        "tiny_http から直に受けている。accept の誤りを「server が閉じた」と読んで daemon ごと降りる修正前の形",
                    ),
                    (
                        ".recv(",
                        "tiny_http から直に受けている。accept の誤りを「server が閉じた」と読んで daemon ごと降りる修正前の形",
                    ),
                ],
            },
            Rule {
                owner: None,
                name: "run_daemon",
                need: &[
                    (
                        "AcceptSupervisor::new(",
                        "待ち受けを監督に預けていない（accept の誤り 1 回で受け入れのスレッドが止まったまま）",
                    ),
                    (
                        "audit_fd_limit()",
                        "fd の soft 上限を引き上げていない（CLI から起きた daemon が 256 のまま EMFILE に届く）",
                    ),
                    (
                        "let exit = serve_http_requests(",
                        "受信ループが返った理由を受け取っていない",
                    ),
                    (
                        "record_serve_exit(",
                        "降りた理由を audit.log・降りた記録へ残していない（GUI が起こし直せない）",
                    ),
                    (
                        "with_spare_fd(|| record_serve_exit(",
                        "降りた理由を予備の fd を手放さずに書いている（fd 表が満杯で諦めたとき、記録を開けず GUI が起こし直せない）",
                    ),
                ],
                forbid: &[(
                    "server.recv_timeout(",
                    "自己疎通チェックの間に tiny_http から直に受けている。その間の accept の誤りを捨て、\
                     daemon が「PID は生きているのに何も受けない」になる",
                )],
            },
            Rule {
                owner: None,
                name: "record_serve_exit",
                need: &[
                    ("audit_serve(", "降りた理由を audit.log へ残していない"),
                    ("write_daemon_exit(", "降りた記録を書いていない（GUI が起こし直せない）"),
                ],
                forbid: &[],
            },
            Rule {
                owner: None,
                name: "audit_fd_limit",
                need: &[(
                    "raise_at_startup()",
                    "GUI と同じ規則（`fd_limit::raise_at_startup`）で引き上げていない",
                )],
                forbid: &[],
            },
        ],
    );
    out.extend(order(
        REMOTE,
        raw,
        None,
        "run_daemon",
        &[
            "audit_fd_limit()",
            "local_endpoint::bind(",
            "AcceptSupervisor::new(",
            "Arc::new(server)",
            "let exit = serve_http_requests(",
            "record_serve_exit(",
        ],
        "fd の上限を待ち受けの前に引き上げ、待ち受けを監督へ預けてから共有し、受信ループの後で理由を残す",
    ));
    out
}

fn accept_offenders(raw: &str) -> Vec<String> {
    let mut out = check(
        ACCEPT,
        raw,
        &[
            Rule {
                owner: Some("AcceptSupervisor"),
                name: "new",
                need: &[(
                    "adopt_listener(",
                    "待ち受けの持ち手を引き当てていない（張り直すとポートが変わる・待ち受けが閉じる）",
                )],
                forbid: &[],
            },
            Rule {
                owner: Some("AcceptSupervisor"),
                name: "next",
                need: &[
                    ("self.rearm(", "誤りの後に張り直さない"),
                    (
                        "self.watch(",
                        "受け入れのスレッドが誤りを積まずに居なくなる形（panic）を見つけない",
                    ),
                    ("self.fault(", "accept の誤りを受け持たない"),
                    (
                        "try_recv()",
                        "張り直す前に受け入れた keep-alive の接続の要求を読まない（tailscale serve が待ち続ける）",
                    ),
                ],
                forbid: &[],
            },
            Rule {
                owner: Some("AcceptSupervisor"),
                name: "fault",
                need: &[(
                    "st.pending = Some(",
                    "誤りを受けても張り直しを予定しない（誤り 1 回で降りる修正前の形）",
                )],
                forbid: &[],
            },
            Rule {
                owner: Some("AcceptSupervisor"),
                name: "watch",
                need: &[(
                    "self.accept_alive(",
                    "受け入れのスレッドの生死を見ていない",
                )],
                forbid: &[],
            },
            Rule {
                owner: Some("AcceptSupervisor"),
                name: "emit",
                need: &[(
                    "with_spare_fd(",
                    "張り直しの 1 行を予備の fd を手放さずに書いている（張り直すのは fd 表が満杯のときなので、\
                     audit.log を開けず理由が消える = 実測で 6 回中 4 回）",
                )],
                forbid: &[],
            },
            Rule {
                owner: Some("AcceptSupervisor"),
                name: "rearm",
                need: &[
                    (
                        "prepare_server(",
                        "持ち手の複製と受け入れのスレッドの起動を分けていない（立ててから記録を書くと、立てた直後の \
                         accept が予備の空きを先に取り 1 行が消える。#3067）",
                    ),
                    (".start()", "複製した待ち受けの受け入れのスレッドを立てていない"),
                ],
                forbid: &[],
            },
            Rule {
                owner: Some("AcceptSupervisor"),
                name: "revive",
                need: &[(
                    "release_retired_detached(",
                    "立て直しで手放す Server を背景で drop していない（#3079）",
                )],
                forbid: &[(
                    "release_retired(",
                    "立て直しで手放す Server を受けのスレッドで drop している。drop は自分の待ち受けへ connect し、\
                     待ち行列が埋まっていると返らない（隔離 GUI で張り直しまで 23 秒止まった。#3079）",
                )],
            },
            Rule {
                owner: Some("AcceptSupervisor"),
                name: "prune_locked",
                need: &[(
                    "self.release_servers(",
                    "TTL を過ぎた張り直す前の Server を手放しの口（背景で drop する）へ渡していない（#3098）",
                )],
                forbid: &[(
                    "release_retired(",
                    "TTL の手放しを呼び手のスレッドで drop している。呼び手（rearm / watch）は状態の錠を持っているので、\
                     待ち行列が埋まっていると錠を持ったまま connect の期限（macOS のループバックの実測で 1 本あたり\
                     約 8 秒 × 手放す本数）まで止まり、ワーカー全員が錠で待つ（#3098）",
                )],
            },
            Rule {
                owner: Some("AcceptSupervisor"),
                name: "drop",
                need: &[
                    (
                        "self.release_servers(",
                        "監督の drop で張り直す前の Server を手放しの口（背景で drop する）へ渡していない（#3098）",
                    ),
                    (
                        "drop(retired)",
                        "張り直す前の並びを手放さずに複製を渡している（背景が先に複製を手放し終えると、並びが落ちる\
                         所 = 呼び手のスレッドで drop する。#3098）",
                    ),
                ],
                forbid: &[(
                    "release_retired(",
                    "監督の drop で張り直す前の Server を呼び手のスレッドで drop している。降りる途中（remote daemon の\
                     終わり・MCP の HTTP の受けのループの出口）で connect の期限まで止まり、待ち受けが LISTEN のまま\
                     残る（#3098）",
                )],
            },
            Rule {
                owner: Some("AcceptSupervisor"),
                name: "release_servers",
                need: &[(
                    "release_retired_detached(",
                    "張り直す前の Server を背景で手放していない（#3098）",
                )],
                forbid: &[],
            },
        ],
    );
    out.extend(order(
        ACCEPT,
        raw,
        Some("AcceptSupervisor"),
        "prune_locked",
        &["st.retired = Arc::new(keep)", "self.release_servers("],
        "古い並びを手放す前に複製を背景へ渡している（背景が先に複製を手放し終えると、古い並びが落ちる所 = 錠を\
         持ったまま drop する。#3098）",
    ));
    out.extend(order(
        ACCEPT,
        raw,
        Some("AcceptSupervisor"),
        "drop",
        &["drop(retired)", "self.release_servers("],
        "並びを手放す前に複製を背景へ渡している（背景が先に複製を手放し終えると、並びが落ちる所 = 監督の drop の\
         中で drop する。#3098）",
    ));
    // 呼び手のスレッドで drop する手放し（`release_retired(`）は、手放しの口の A/B の旧アームの中だけ（#3098）
    let src = source(ACCEPT, raw);
    let arm = fn_body(&src, Some("AcceptSupervisor"), "release_servers");
    for (at, _) in src.code.match_indices("release_retired(") {
        let inside = arm.is_some_and(|(s, e, _)| {
            (s..e).contains(&at)
                && src.code[s..at]
                    .rfind("if self.cfg.release_inline {")
                    .is_some_and(|g| !src.code[s + g..at].contains('}'))
        });
        if !inside {
            out.push(format!(
                "{ACCEPT}:{}: 張り直す前の Server を呼び手のスレッドで drop している（`release_retired(`）。drop は自分の\
                 待ち受けへ connect し、待ち行列が埋まっていると connect の期限（macOS のループバックの実測で 1 本\
                 あたり約 8 秒 × 手放す本数）まで返らない。手放しの口（`release_servers`）を通して背景で手放す（呼び手のスレッドで drop するのは A/B の旧アーム\
                 `if self.cfg.release_inline {{` の中だけ。#3060 / #3098）",
                src.line_of(at)
            ));
        }
    }
    out.extend(order(
        ACCEPT,
        raw,
        Some("AcceptSupervisor"),
        "rearm",
        &["prepare_server(", "self.emit(", ".start()"],
        "張り直しの 1 行は持ち手の複製の後・受け入れのスレッドを立てる前に書く（立てた直後の accept が予備の空きを\
         先に取り、fd 表が満杯の間の 1 行が消える = 隔離 GUI で 4 回中 1 行・隔離 daemon で 4 回中 2 行。#3067）",
    ));
    // 張り直し・立ち直りの 1 行は `emit` を通す（予備の fd を手放して書く）
    let src = source(ACCEPT, raw);
    for (at, _) in src.code.match_indices("(self.audit)(") {
        let inside_emit = fn_body(&src, Some("AcceptSupervisor"), "emit")
            .is_some_and(|(s, e, _)| (s..e).contains(&at));
        if !inside_emit {
            out.push(format!(
                "{ACCEPT}:{}: 記録を `emit` を通さずに書いている = 予備の fd を手放さず、fd 表が満杯の間は \
                 audit.log を開けず理由が消える（#3060）",
                src.line_of(at)
            ));
        }
    }
    // すぐ諦める（GiveUpWhy::Legacy）のは A/B の旧アームの中だけ
    let src = source(ACCEPT, raw);
    match fn_body(&src, Some("AcceptSupervisor"), "fault") {
        None => out.push(missing(ACCEPT, "fn fault")),
        Some((s, e, _)) => {
            let body = &src.code[s..e];
            for (at, _) in body.match_indices("GiveUpWhy::Legacy") {
                let inside = body[..at]
                    .rfind("if self.cfg.legacy {")
                    .is_some_and(|g| !body[g..at].contains('}'));
                if !inside {
                    out.push(format!(
                        "{ACCEPT}:{}（fn fault）: 誤り 1 回で諦める（`GiveUpWhy::Legacy`）のが A/B の旧アーム\
                         （`if self.cfg.legacy {{`）の外にある = 修正前の形（#3060）",
                        src.line_of(s + at)
                    ));
                }
            }
        }
    }
    out
}

fn panel_offenders(raw: &str) -> Vec<String> {
    check(
        PANEL,
        raw,
        &[
            Rule {
                owner: Some("TakoApp"),
                name: "refresh_remote_state",
                need: &[
                    (
                        "recover_facts",
                        "daemon が居ないときに降りた記録を読んでいない",
                    ),
                    (
                        "maybe_recover_remote_daemon(",
                        "2 秒の確認が daemon の起こし直しを判断しない（GUI を再起動するまで戻らない修正前の形）",
                    ),
                ],
                forbid: &[],
            },
            Rule {
                owner: Some("TakoApp"),
                name: "maybe_recover_remote_daemon",
                need: &[
                    ("recover_decision(", "判断が `recover_decision` の 1 実装を通らない"),
                    (
                        "spawn_remote_autostart(",
                        "起動時の自動復帰と同じ試行・バックオフ・記録を通らない",
                    ),
                ],
                forbid: &[],
            },
            Rule {
                owner: Some("TakoApp"),
                name: "spawn_remote_autostart",
                need: &[(
                    "recover_pending.take()",
                    "起こし直しの理由を受け取らない（起動時の 1 回の止めで弾かれる）",
                )],
                forbid: &[],
            },
        ],
    )
}

/// #3067: GUI 内蔵の MCP の HTTP の受け口
fn mcp_http_offenders(raw: &str) -> Vec<String> {
    const DIRECT: &str = "tiny_http から直に受けている。accept の誤り 1 回で受けのループが抜け、GUI を再起動するまで \
                          TAKO_MCP_URL が答えない修正前の形（#3067）";
    let mut out = check(
        MCP_HTTP,
        raw,
        &[
            Rule {
                owner: None,
                name: "serve_mcp_requests",
                need: &[
                    (
                        "sup.next(",
                        "MCP の HTTP の受けが待ち受けの監督を通らない（accept の誤りで張り直せない。#3067）",
                    ),
                    (
                        "with_spare_fd(|| log(GAVE_UP,",
                        "諦めた理由を残さない・予備の fd を手放さずに書く（fd 表が満杯で persist.log を開けず理由が消える。#3067）",
                    ),
                    (
                        "sup.revive(",
                        "諦めた後に同じソケットで立て直さない（GUI を再起動するまで TAKO_MCP_URL が答えない。#3079）",
                    ),
                    (
                        "revive.wait(",
                        "立て直す前に fd 表の空きと間を待たない（埋まったまま立て直してはすぐ諦め、persist.log を行で押し流す。#3079）",
                    ),
                    (
                        "with_spare_fd(|| log(REVIVE,",
                        "立て直しの試行を残さない・予備の fd を手放さずに書く（#3079）",
                    ),
                    (
                        "with_spare_fd(|| log(REVIVE_FAILED,",
                        "立て直した待ち受けをまた諦めた結果を残さない・予備の fd を手放さずに書く（#3079）",
                    ),
                ],
                forbid: &[
                    ("incoming_requests()", DIRECT),
                    (".recv_timeout(", DIRECT),
                    (".recv(", DIRECT),
                ],
            },
            Rule {
                owner: Some("McpServer"),
                name: "start_with",
                need: &[
                    (
                        "AcceptSupervisor::new(",
                        "MCP の HTTP の待ち受けを監督に預けていない（accept の誤り 1 回で受け入れのスレッドが止まったまま。#3067）",
                    ),
                    (
                        "serve_mcp_requests(",
                        "MCP の HTTP の受けのループが監督を通る 1 実装を使っていない（#3067）",
                    ),
                ],
                forbid: &[
                    ("incoming_requests()", DIRECT),
                    (".recv_timeout(", DIRECT),
                    (".recv(", DIRECT),
                ],
            },
            Rule {
                owner: Some("McpServer"),
                name: "start",
                need: &[
                    (
                        "crate::diag::persist_log(",
                        "張り直し・諦めの記録を persist.log へ書いていない（理由が残らない。#3067）",
                    ),
                    (
                        "AcceptConfig::current_for(issue3067_legacy())",
                        "MCP の HTTP の腕を #3067 の A/B の門から引いていない（#3067）",
                    ),
                    (
                        "RevivePolicy::current()",
                        "MCP の HTTP の立て直しの形を #3079 の A/B の門から引いていない（#3079）",
                    ),
                ],
                forbid: &[],
            },
        ],
    );
    // 立て直しの試行の 1 行は、待った後・立て直す（張り直しの 1 行が出る）前に書く
    out.extend(order(
        MCP_HTTP,
        raw,
        None,
        "serve_mcp_requests",
        &["revive.wait(", "log(REVIVE,", "sup.revive("],
        "立て直しの試行の 1 行が待つ前か立て直した後に出る（試行と結果の並びが読めない。#3079）",
    ));
    out
}

#[test]
fn acceptの誤りで降りる形と理由を残さない形を戻さない() {
    let mut hits = remote_offenders(&read_rel(REMOTE));
    hits.extend(accept_offenders(&read_rel(ACCEPT)));
    hits.extend(panel_offenders(&read_rel(PANEL)));
    hits.extend(mcp_http_offenders(&read_rel(MCP_HTTP)));
    assert!(hits.is_empty(), "{}", hits.join("\n"));
}

/// `env` を読む行が製品コードに 1 か所（`owner` のファイル）で、その関数の中で検証プロセスの門より後にあるか
fn gate_offenders(owner: &str, needle: &str, fn_name: &str) -> Vec<String> {
    let mut found = Vec::new();
    let dir = workspace_root().join("crates");
    let mut stack = vec![dir];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_dir() {
                if p.file_name().is_some_and(|n| n == "target" || n == "tests") {
                    continue;
                }
                stack.push(p);
            } else if p.extension().is_some_and(|e| e == "rs") {
                let raw = std::fs::read_to_string(&p).unwrap_or_default();
                let text = production_range::scan(&raw).text;
                let rel = p
                    .strip_prefix(workspace_root())
                    .unwrap_or(&p)
                    .to_string_lossy()
                    .replace('\\', "/");
                for (i, line) in text.lines().enumerate() {
                    if line.contains(needle) {
                        found.push(format!("{rel}:{}", i + 1));
                    }
                }
            }
        }
    }
    let mut out = Vec::new();
    if found.len() != 1 || !found[0].starts_with(owner) {
        out.push(format!(
            "`{needle}` を読むのは製品コードに 1 か所（{owner} の fn {fn_name}）: {found:?}（#3060）"
        ));
    }
    let src = source(owner, &read_rel(owner));
    match fn_body(&src, None, fn_name) {
        None => out.push(missing(owner, &format!("fn {fn_name}"))),
        Some((s, e, line)) => {
            let body = &src.code[s..e];
            let gate = body.find("is_verification_process()");
            let read = body.find("std::env::var(");
            let inside = match (gate, read) {
                (Some(g), Some(r)) if g < r => {
                    let between = &body[g..r];
                    between.contains("&&") || between.contains("return None")
                }
                _ => false,
            };
            if !inside {
                out.push(format!(
                    "{owner}:{line}（fn {fn_name}）: env を検証プロセスの門（`is_verification_process()`）の内側で\
                     読んでいない = 本番で効く（#3060）"
                ));
            }
        }
    }
    out
}

#[test]
fn ab_のゲートと注入は1か所で検証プロセスの門の内側() {
    let mut hits = gate_offenders(
        ACCEPT,
        "std::env::var(ISSUE3060_LEGACY_ENV)",
        "issue3060_legacy",
    );
    hits.extend(gate_offenders(
        ACCEPT,
        "std::env::var(GIVE_UP_ENV)",
        "injected_give_up",
    ));
    hits.extend(gate_offenders(
        MCP_HTTP,
        "std::env::var(ISSUE3067_LEGACY_ENV)",
        "issue3067_legacy",
    ));
    hits.extend(gate_offenders(
        MCP_HTTP,
        "std::env::var(ISSUE3079_LEGACY_ENV)",
        "issue3079_legacy",
    ));
    hits.extend(gate_offenders(
        ACCEPT,
        "std::env::var(ISSUE3098_LEGACY_ENV)",
        "issue3098_legacy",
    ));
    assert!(hits.is_empty(), "{}", hits.join("\n"));
}

/// 注入した本文で、差し替えた行（`to` の先頭）の行番号
fn line_of_injected(text: &str, to: &str) -> usize {
    let at = text.find(to).expect("差し替えた");
    text[..at].matches('\n').count() + 1
}

#[test]
fn 修正前の形の注入を名指す() {
    let remote = read_rel(REMOTE);
    let accept = read_rel(ACCEPT);
    let panel = read_rel(PANEL);
    let mcp_http = read_rel(MCP_HTTP);
    assert!(
        remote_offenders(&remote).is_empty()
            && accept_offenders(&accept).is_empty()
            && panel_offenders(&panel).is_empty()
            && mcp_http_offenders(&mcp_http).is_empty(),
        "今の形を名指している（番犬の誤検知）"
    );
    // (説明, ファイル, 元, 先, 差し替えた行で名指すか)
    let cases: &[(&str, &str, &str, &str, bool)] = &[
        (
            "受信ループが tiny_http から直に受ける（修正前）",
            REMOTE,
            "match server.next(std::time::Duration::from_millis(200)) {",
            "match server.recv_timeout(std::time::Duration::from_millis(200)) {",
            true,
        ),
        (
            "自己疎通チェックの間に tiny_http から直に受ける",
            REMOTE,
            "if let crate::remote_accept::Next::Request(request) =\n                server.next(std::time::Duration::from_millis(50))\n            {",
            "if let Ok(Some(request)) = server.recv_timeout(std::time::Duration::from_millis(50)) {",
            true,
        ),
        (
            "待ち受けを監督に預けない",
            REMOTE,
            "    let server = crate::remote_accept::AcceptSupervisor::new(\n        server,\n        &endpoint,\n        crate::remote_accept::AcceptConfig::current(),\n    )\n    .with_audit(audit_serve)\n",
            "",
            false,
        ),
        (
            "fd の上限を引き上げない",
            REMOTE,
            "    audit_fd_limit();\n",
            "",
            false,
        ),
        (
            "降りた理由を残さない",
            REMOTE,
            "    server.with_spare_fd(|| record_serve_exit(&exit));\n",
            "",
            false,
        ),
        (
            "誤り 1 回で諦める",
            ACCEPT,
            "        if self.cfg.legacy {\n            return give_up(&mut st, cause, GiveUpWhy::Legacy, None);\n        }\n",
            "        return give_up(&mut st, cause, GiveUpWhy::Legacy, None);\n",
            true,
        ),
        (
            "張り直しを予定しない",
            ACCEPT,
            "        st.pending = Some(Pending {\n            cause,\n            due: now + delay,\n            delay,\n        });\n        Next::Idle\n    }\n\n    /// 見張りが先に見つけた",
            "        let _ = (cause, delay);\n        Next::Idle\n    }\n\n    /// 見張りが先に見つけた",
            false,
        ),
        (
            "受け入れのスレッドの消失を見張らない",
            ACCEPT,
            "        if let Some(next) = self.watch(generation, now) {\n            return next;\n        }\n",
            "",
            false,
        ),
        (
            "待ち受けの持ち手を引き当てない",
            ACCEPT,
            "            local_endpoint::adopt_listener(&server, endpoint)\n",
            "            None\n",
            false,
        ),
        (
            "張り直しの 1 行を予備の fd を手放さずに書く",
            ACCEPT,
            "        self.with_spare_fd(|| (self.audit)(event, fields));\n",
            "        (self.audit)(event, fields);\n",
            false,
        ),
        (
            "張り直しの 1 行を受け入れのスレッドを立てた後に書く（#3067 の前の順）",
            ACCEPT,
            "            Some(keeper) => keeper.prepare_server().map(Made::Prepared),\n",
            "            Some(keeper) => keeper.spawn_server().map(Made::Started),\n",
            false,
        ),
        (
            "記録を emit を通さずに書く",
            ACCEPT,
            "        self.emit(\n            \"http_accept_recovered\",",
            "        (self.audit)(\n            \"http_accept_recovered\",",
            true,
        ),
        (
            "降りた理由を予備の fd を手放さずに書く",
            REMOTE,
            "    server.with_spare_fd(|| record_serve_exit(&exit));\n",
            "    record_serve_exit(&exit);\n",
            false,
        ),
        (
            "GUI が 2 秒の確認で起こし直さない",
            PANEL,
            "                if let Some(facts) = recover {\n                    app.maybe_recover_remote_daemon(facts, cx);\n                }\n",
            "                let _ = recover;\n",
            false,
        ),
        (
            "MCP の HTTP の受けのループが tiny_http の incoming_requests() で回る（修正前。#3067）",
            MCP_HTTP,
            "        match sup.next(ACCEPT_WAIT) {",
            "        for request in server.incoming_requests() {",
            true,
        ),
        (
            "MCP の HTTP の受けのループが tiny_http から直に受ける（#3067）",
            MCP_HTTP,
            "        match sup.next(ACCEPT_WAIT) {",
            "        match server.recv_timeout(ACCEPT_WAIT) {",
            true,
        ),
        (
            "MCP の HTTP の待ち受けを監督に預けない（#3067）",
            MCP_HTTP,
            "        let sup = AcceptSupervisor::new(server, &Endpoint::Loopback(port), cfg)\n",
            "        let sup = Plain::new(server, &Endpoint::Loopback(port), cfg)\n",
            false,
        ),
        (
            "MCP の HTTP が諦めた理由を残さない（#3067）",
            MCP_HTTP,
            "                    sup.with_spare_fd(|| log(GAVE_UP, fields));\n",
            "                    let _ = fields;\n",
            false,
        ),
        (
            "MCP の HTTP が諦めた理由を予備の fd を手放さずに書く（#3067）",
            MCP_HTTP,
            "                    sup.with_spare_fd(|| log(GAVE_UP, fields));\n",
            "                    log(GAVE_UP, fields);\n",
            false,
        ),
        (
            "MCP の HTTP が諦めた後に立て直さない（修正前 = ポートが閉じる。#3079）",
            MCP_HTTP,
            "                if !sup.revive(attempt) {\n                    return gave_up;\n                }\n",
            "                return gave_up;\n",
            false,
        ),
        (
            "MCP の HTTP が fd 表の空きと間を待たずに立て直す（#3079）",
            MCP_HTTP,
            "                let fields = revive.wait(attempt, why);\n",
            "                let fields = json!({ \"attempt\": attempt });\n",
            false,
        ),
        (
            "MCP の HTTP が立て直しの試行を残さない（#3079）",
            MCP_HTTP,
            "                sup.with_spare_fd(|| log(REVIVE, fields));\n",
            "                let _ = fields;\n",
            false,
        ),
        (
            "MCP の HTTP が立て直しの失敗の結果を残さない（#3079）",
            MCP_HTTP,
            "                    sup.with_spare_fd(|| log(REVIVE_FAILED, fields));\n",
            "                    let _ = fields;\n",
            false,
        ),
        (
            "MCP の HTTP が立て直しの試行の 1 行を立て直した後に書く（#3079）",
            MCP_HTTP,
            "                sup.with_spare_fd(|| log(REVIVE, fields));\n                if !sup.revive(attempt) {\n                    return gave_up;\n                }\n",
            "                if !sup.revive(attempt) {\n                    return gave_up;\n                }\n                sup.with_spare_fd(|| log(REVIVE, fields));\n",
            false,
        ),
        (
            "MCP の HTTP の立て直しの形を #3079 の門から引かない（#3079）",
            MCP_HTTP,
            "Self::start_with(tx, token, cfg, RevivePolicy::current(), log)",
            "Self::start_with(tx, token, cfg, RevivePolicy::fixed(), log)",
            false,
        ),
        (
            "立て直しで手放す Server を受けのスレッドで drop する（#3079 の途中の形）",
            ACCEPT,
            "        local_endpoint::release_retired_detached(release, &self.endpoint);\n",
            "        for s in release {\n            local_endpoint::release_retired(s, &self.endpoint);\n        }\n",
            false,
        ),
        (
            "TTL の手放しを呼び手のスレッドで drop する（#3098 の修正前の形 = 錠を持ったまま）",
            ACCEPT,
            "release.push(Arc::clone(&r.server));\n            } else {\n                keep.push(Arc::clone(r));",
            "local_endpoint::release_retired(Arc::clone(&r.server), &self.endpoint);\n            } else {\n                keep.push(Arc::clone(r));",
            true,
        ),
        (
            "TTL の手放しを背景へ渡さない（#3098）",
            ACCEPT,
            "        st.retired = Arc::new(keep);\n        self.release_servers(release);\n",
            "        st.retired = Arc::new(keep);\n        drop(release);\n",
            false,
        ),
        (
            "TTL の手放しで古い並びを手放す前に複製を渡す（#3098）",
            ACCEPT,
            "        st.retired = Arc::new(keep);\n        self.release_servers(release);\n",
            "        self.release_servers(release);\n        st.retired = Arc::new(keep);\n",
            false,
        ),
        (
            "監督の drop で呼び手のスレッドで drop する（#3098 の修正前の形）",
            ACCEPT,
            "let release = retired.iter().map(|r| Arc::clone(&r.server)).collect();",
            "for r in retired.iter() { local_endpoint::release_retired(Arc::clone(&r.server), &self.endpoint); } let release = Vec::new();",
            true,
        ),
        (
            "監督の drop で並びを手放す前に複製を渡す（#3098）",
            ACCEPT,
            "        drop(retired);\n        self.release_servers(release);\n",
            "        self.release_servers(release);\n        drop(retired);\n",
            false,
        ),
        (
            "手放しの口が A/B の旧アームの外でも呼び手のスレッドで drop する（#3098）",
            ACCEPT,
            "local_endpoint::release_retired_detached(servers, &self.endpoint);",
            "for server in servers { local_endpoint::release_retired(server, &self.endpoint); }",
            true,
        ),
        (
            "MCP の HTTP の記録を persist.log へ書かない（#3067）",
            MCP_HTTP,
            "            crate::diag::persist_log(&accept_log_line(event, &fields));\n",
            "            let _ = accept_log_line(event, &fields);\n",
            false,
        ),
    ];
    for &(what, rel, from, to, at_line) in cases {
        let base = match rel {
            REMOTE => &remote,
            ACCEPT => &accept,
            MCP_HTTP => &mcp_http,
            _ => &panel,
        };
        assert!(
            base.contains(from),
            "注入の起点が {rel} に無い（{what}。形を変えたなら注入も追うこと）: {from}"
        );
        let injected = base.replacen(from, to, 1);
        let hits = match rel {
            REMOTE => remote_offenders(&injected),
            ACCEPT => accept_offenders(&injected),
            MCP_HTTP => mcp_http_offenders(&injected),
            _ => panel_offenders(&injected),
        };
        let want = if at_line {
            format!("{rel}:{}", line_of_injected(&injected, to))
        } else {
            format!("{rel}:")
        };
        assert!(
            hits.iter()
                .any(|h| h.starts_with(&want) && h.contains("#3060")),
            "注入（{what}）を {want} で名指せない: {hits:?}"
        );
    }
}
