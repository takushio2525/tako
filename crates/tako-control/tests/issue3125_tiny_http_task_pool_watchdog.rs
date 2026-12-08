//! #3125 の番犬: 待ち行列に溜まった接続を一度に受け入れても、tiny_http の接続ごとのスレッドの溜まり
//! （`TaskPool`）が要求を積み残さない。
//!
//! ## 何が起きていたのか
//!
//! tiny_http 0.12.0（crates.io の最新）の `TaskPool::spawn` は、待っているスレッドの数（`waiting_tasks`）が
//! 0 でなければ、仕事を列へ積んでスレッドを 1 本起こすだけだった。待っている数が減るのは、起こされたスレッドが
//! 列の錠を取り直した後なので、受け入れのスレッドが接続を続けて受け入れると、同じ待ち手を 2 回以上あてにして、
//! 取り手の居ない仕事が列に残る。先に取られた仕事が読み終わらない接続（keep-alive で次の要求を待つ・何も
//! 送らない）だと、残った仕事（= 後ろの接続の要求）は、別の接続の仕事が終わってスレッドが空くまで誰も読まない。
//!
//! 待ち行列に溜まった接続を一度に受け入れるのは、受け入れのスレッドを立て直した直後（#3060 / #3067 / #3079）。
//! GUI 内蔵の MCP HTTP では、待ち受けを諦めている間に来た要求に、立て直した後も答えず、CI の macOS で
//! `mcp::http::tests::accept_error::issue3079_諦めた後もfd表が空けば同じポートでinitializeに答える` が
//! 読みの上限（20 秒）まで待って間欠的に落ちた。
//!
//! ## いまの形
//!
//! tiny_http の写し（`vendor/tiny_http/`・#3101）へ `TaskPool::spawn` の差分（上流 PR tiny-http/tiny-http#291 と
//! 同じ）を当てた。列に積むのは「待っている数 > 列に残っている仕事の数」のときだけで、残りはスレッドを足して
//! 走らせる（待っている数の増減は列の錠の内側だけで起きるので、列に積んだ仕事には必ず取り手が居る）。
//! 差分・理由・外す条件は `vendor/tiny_http/PATCHES.md`。
//!
//! ## この番犬が見ること
//!
//! - 写しの `TaskPool::spawn` が、列に残っている仕事の数と待っているスレッドの数を比べて決める
//!   （修正前の `waiting_tasks == 0` の判定へ戻っていない）。壊れる順序を決定的に作る上流 PR の回帰テストは
//!   写しの中にあるが、写しは member ではないので tako の CI では走らない。形はここで見る
//! - 振る舞い: 素の tiny_http で、何も送らない接続（溜まりの最初のスレッド数 4 の前後 = 4〜6 本）と要求を
//!   書いた接続 1 本を待ち行列に溜めてから受け入れを始めても、要求に答える。修正前の判定の写しでは
//!   何も送らない接続 4 本で 20 回中 17 回答えなかった（PATCHES.md の実測）
//!
//! GUI 内蔵の MCP HTTP の立て直しの経路（諦めている間に来た要求に立て直した後で答える）は
//! `mcp::http::tests::accept_error::issue3079_*`。時間は「待つ上限」にだけ使い、実時間を比べる assert は
//! 置かない（`tests/test_timing_watchdog.rs`）

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// 応答を待つ上限（混み合った CI を見込む。届けば待たない）
const BUDGET: Duration = Duration::from_secs(20);

/// 待ち行列に溜める、何も送らない接続の本数。tiny_http の溜まりが最初に立てるスレッドは 4 本
/// （`MIN_THREADS`）で、修正前はその 4 本が何も送らない接続で塞がった後ろの要求をいちばん積み残した
const SILENT: [usize; 3] = [4, 5, 6];

/// 同じ形を繰り返す回数（修正前の判定は 1 回ごとに高い率で積み残すので、繰り返せば必ず踏む）
const ROUNDS: usize = 10;

/// 後ろに並べる要求（`Connection: close` = 答えたら閉じる）
const REQUEST: &str =
    "POST /t3125 HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}";

fn task_pool_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("リポジトリのルート")
        .join("vendor/tiny_http/src/util/task_pool.rs")
}

/// `start` で始まる関数の本体（字下げ 4 の `}` まで）
fn fn_body<'a>(src: &'a str, start: &str) -> &'a str {
    let from = src
        .find(start)
        .unwrap_or_else(|| panic!("{start} が見つからない"));
    let len = src[from..]
        .find("\n    }\n")
        .unwrap_or_else(|| panic!("{start} の終わりが見つからない"));
    &src[from..from + len]
}

#[test]
fn 写しのspawnは列に残っている仕事の数と待ち手の数を比べる() {
    let path = task_pool_path();
    let src = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{} を読めない: {e}", path.display()));
    let spawn = fn_body(&src, "pub fn spawn(");
    assert!(
        spawn.contains("self.dispatch(&mut queue, code);"),
        "spawn は列の錠を取って dispatch へ渡す:\n{spawn}"
    );
    let dispatch = fn_body(&src, "fn dispatch(");
    assert!(
        dispatch
            .contains("if self.sharing.waiting_tasks.load(Ordering::Acquire) <= queue.len() {"),
        "列に残っている仕事が待ち手を使い切っていたらスレッドを足す（上流 PR #291 の判定）:\n{dispatch}"
    );
    assert!(
        !src.contains("waiting_tasks.load(Ordering::Acquire) == 0"),
        "修正前の判定（待ち手が 0 でなければ積む = 同じ待ち手を 2 回あてにする）へ戻っていない"
    );
}

/// 待ち行列に何も送らない接続 `silent` 本と要求を書いた接続 1 本を溜めてから受け入れを始め、要求への応答の
/// 状態コードを返す（上限のうちに頭が届かなければ None）
fn answered_after_burst(silent: usize) -> Option<u16> {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("待ち受けの名前").port();
    // 受け入れのスレッドが居ない間に繋ぐ = 待ち行列に溜まる（立て直す前の形）
    let held: Vec<TcpStream> = (0..silent)
        .map(|_| TcpStream::connect(("127.0.0.1", port)).expect("待ち行列へ繋がる"))
        .collect();
    let mut request = TcpStream::connect(("127.0.0.1", port)).expect("待ち行列へ繋がる");
    request
        .write_all(REQUEST.as_bytes())
        .expect("要求を書ける");
    // ここで受け入れのスレッドが立ち、溜まった接続を一度に受け入れる
    let server = Arc::new(tiny_http::Server::from_listener(listener, None).expect("立てる"));
    let responder = {
        let server = Arc::clone(&server);
        std::thread::spawn(move || {
            if let Ok(Some(rq)) = server.recv_timeout(BUDGET) {
                let _ = rq.respond(tiny_http::Response::empty(200));
            }
        })
    };
    request.set_read_timeout(Some(BUDGET)).expect("読みの上限");
    let mut out = Vec::new();
    let _ = request.read_to_end(&mut out);
    // 何も送らない接続を閉じる（塞いでいたスレッドが抜ける。修正前に積み残した仕事もここで読まれる）
    drop(held);
    let _ = responder.join();
    let text = String::from_utf8_lossy(&out);
    text.strip_prefix("HTTP/1.1 ")
        // 切り出し安全: get は文字境界でなければ None を返す（panic しない）。状態コードは ASCII の 3 桁
        .and_then(|rest| rest.get(..3))
        .and_then(|code| code.parse().ok())
}

/// 素の tiny_http（写し）: 待ち行列に溜まった接続を一度に受け入れても、何も送らない接続の後ろの要求に答える
#[test]
fn 素のtiny_httpは待ち行列に溜まった接続を一度に受け入れても要求を積み残さない() {
    for round in 1..=ROUNDS {
        for silent in SILENT {
            assert_eq!(
                answered_after_burst(silent),
                Some(200),
                "{round} 回目: 何も送らない接続 {silent} 本の後ろの要求に答えない（接続ごとのスレッドの溜まりが列に積み残した）"
            );
        }
    }
}
