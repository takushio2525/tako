//! localhost 限定の Streamable HTTP トランスポート。

use std::io;
use std::sync::Arc;
use std::time::Duration;

use futures::channel::mpsc::UnboundedSender;
use serde_json::{json, Value};
use tako_core::PaneOrigin;

use super::{handle_message, McpSession};
use crate::ipc::IncomingRequest;
use crate::platform::local_endpoint::Endpoint;
use crate::protocol::Request;
use crate::remote_accept::{AcceptConfig, AcceptSupervisor, GaveUp, Next};

/// リクエストボディの上限（暴走・誤接続対策）
const MAX_BODY_BYTES: u64 = 1 << 20;

/// #3067 の A/B の env（`1` = 修正前の形 = accept の誤り 1 回で受けのループを抜け、理由を残さない）
pub const ISSUE3067_LEGACY_ENV: &str = "TAKO_3067_LEGACY";

/// 受けのループの 1 回の待ちの上限。要求が来ればすぐ返る（見張りと張り直しの予定を見る間 = GUI に常駐するので短くしすぎない）
const ACCEPT_WAIT: Duration = Duration::from_secs(1);

/// 張り直し・諦めの記録の書き先（本番は persist.log）
type AcceptLog = Arc<dyn Fn(&str, Value) + Send + Sync>;

/// #3067 の A/B が立っているか（**門はここ 1 か所**。検証プロセスの外では常に false = 本番では効かない）
pub fn issue3067_legacy() -> bool {
    tako_core::paths::is_verification_process()
        && matches!(
            std::env::var(ISSUE3067_LEGACY_ENV).ok().as_deref(),
            Some("1" | "true" | "on")
        )
}

/// 内蔵 MCP サーバーのハンドル。`url` をペインのシェルへ `TAKO_MCP_URL` として注入する。
/// ポートはプロセス終了時に OS が解放するため明示シャットダウンは持たない
pub struct McpServer {
    url: String,
}

impl McpServer {
    /// 127.0.0.1 の空きポートで Streamable HTTP サーバーを起動する。
    /// 受け取った各操作は IPC と同じ `tx` 経由で UI スレッドへ届く（dispatch 共有）。
    ///
    /// #3067: 待ち受けは remote daemon（#3060）と同じ監督 [`AcceptSupervisor`] に預ける。tiny_http の受け入れの
    /// スレッドは accept の誤り（`EMFILE` / `ECONNABORTED`）を 1 回受けると抜けて待ち受けを閉じ、修正前は受けの
    /// ループ（`incoming_requests()`）も終わって GUI を再起動するまで誰も受けなかった。いまは同じソケット・同じ
    /// ポートで張り直し（`TAKO_MCP_URL` は変わらない）、張り直しと諦めを persist.log へ 1 行ずつ残す
    pub fn start(tx: UnboundedSender<IncomingRequest>, token: String) -> io::Result<Self> {
        let log: AcceptLog = Arc::new(|event: &str, fields: Value| {
            crate::diag::persist_log(&accept_log_line(event, &fields));
        });
        let cfg = AcceptConfig::current_for(issue3067_legacy());
        Self::start_with(tx, token, cfg, log).map(|(server, _)| server)
    }

    /// [`Self::start`] の本体（腕と記録の書き先を引数で受ける = テストが選べる）。
    /// 戻り値の JoinHandle は受けのループ（抜けたら諦めた理由を返す）
    fn start_with(
        tx: UnboundedSender<IncomingRequest>,
        token: String,
        cfg: AcceptConfig,
        log: AcceptLog,
    ) -> io::Result<(Self, std::thread::JoinHandle<Option<GaveUp>>)> {
        let server = tiny_http::Server::http("127.0.0.1:0")
            .map_err(|e| io::Error::other(format!("MCP HTTP サーバーを起動できない: {e}")))?;
        let port = server
            .server_addr()
            .to_ip()
            .ok_or_else(|| io::Error::other("MCP サーバーのポートを特定できない"))?
            .port();
        let url = format!("http://127.0.0.1:{port}/mcp");
        let token = Arc::new(token);
        // 持ち手を引き当て、受け入れのスレッドが止まったら同じソケットで張り直す（失敗しない）。
        // 持ち手が無い Windows は同じポートへ張り直す（送信の期限は最初の bind と同じく当てない）
        let sink = Arc::clone(&log);
        let sup = AcceptSupervisor::new(server, &Endpoint::Loopback(port), cfg)
            .with_audit(move |event, fields| sink(event, fields));
        let handle = std::thread::Builder::new()
            .name("tako-mcp-http".into())
            .spawn(move || {
                serve_mcp_requests(
                    &sup,
                    |request| {
                        let tx = tx.clone();
                        let token = Arc::clone(&token);
                        std::thread::Builder::new()
                            .name("tako-mcp-req".into())
                            .spawn(move || {
                                handle_http(request, &token, &tx);
                            })
                            .ok();
                    },
                    &*log,
                )
            })?;
        Ok((Self { url }, handle))
    }

    /// 接続先 URL（`TAKO_MCP_URL` として注入する）
    pub fn url(&self) -> &str {
        &self.url
    }
}

/// 受けのループ（#3067）。監督の [`AcceptSupervisor::next`] から受け、accept の誤り・受け入れのスレッドの消失は
/// 監督が張り直す。諦めたときだけ理由を残して抜ける（GUI を再起動するまで答えない = 起こし直す者は居ない）。
/// 戻り値は諦めた理由（A/B の旧アームは誤り 1 回で抜け、修正前と同じく理由を残さない）
fn serve_mcp_requests(
    sup: &AcceptSupervisor,
    mut handle: impl FnMut(tiny_http::Request),
    log: &(dyn Fn(&str, Value) + Send + Sync),
) -> Option<GaveUp> {
    loop {
        match sup.next(ACCEPT_WAIT) {
            Next::Request(request) => handle(request),
            Next::Idle => {}
            Next::Fatal => {
                let gave_up = sup.gave_up();
                if let Some(why) = gave_up.as_ref().filter(|g| !g.legacy()) {
                    // 諦めるのは fd 表が満杯のときなので、予備の fd を手放して書く
                    sup.with_spare_fd(|| log("http_accept_gave_up", why.fields()));
                }
                return gave_up;
            }
        }
    }
}

/// persist.log の 1 行（イベントの名前と監督の欄 = 原因・errno の名前・回数・間だけ。URL・トークン・本文は載せない）
fn accept_log_line(event: &str, fields: &Value) -> String {
    let what = match event {
        "http_accept_rearm" => "待ち受けを張り直した",
        "http_accept_rearm_failed" => "待ち受けを張り直せなかった（間を置いてやり直す）",
        "http_accept_recovered" => "張り直した待ち受けが持った",
        "http_accept_gave_up" => {
            "待ち受けを諦めた（GUI を再起動するまで TAKO_MCP_URL は答えない。stdio の tako mcp serve は影響なし）"
        }
        _ => "待ち受けの記録",
    };
    format!("MCP の HTTP: {event} {what} {fields}")
}

fn header_value(request: &tiny_http::Request, name: &'static str) -> Option<String> {
    request
        .headers()
        .iter()
        .find(|h| h.field.equiv(name))
        .map(|h| h.value.as_str().to_string())
}

fn respond(request: tiny_http::Request, status: u16, body: Option<String>) {
    let result = match body {
        Some(body) => {
            let header =
                tiny_http::Header::from_bytes(&b"Content-Type"[..], &b"application/json"[..])
                    .expect("固定値のヘッダ構築は失敗しない");
            // 応答サイズは既知なので常に Content-Length で送る。tiny_http の既定は
            // 32KB 超で chunked に切り替わり、チャンク境界がマルチバイト文字の途中に
            // 落ちると素朴なクライアントの read_to_string が壊れる（ツールカタログが
            // 32KB を超えた際にセルフテストで顕在化）
            request.respond(
                tiny_http::Response::from_string(body)
                    .with_chunked_threshold(usize::MAX)
                    .with_header(header)
                    .with_status_code(status),
            )
        }
        None => request.respond(tiny_http::Response::empty(status)),
    };
    if let Err(e) = result {
        tracing::debug!("MCP 応答の送信に失敗: {e}");
    }
}

fn handle_http(
    mut request: tiny_http::Request,
    token: &str,
    tx: &UnboundedSender<IncomingRequest>,
) {
    // Origin 検証: ブラウザからの DNS リバインディング対策（MCP 仕様の要請）。
    // 非ブラウザクライアントは通常 Origin を送らない
    if let Some(origin) = header_value(&request, "origin") {
        let local = [
            "http://127.0.0.1",
            "http://localhost",
            "https://127.0.0.1",
            "https://localhost",
        ]
        .iter()
        .any(|prefix| origin.starts_with(prefix));
        if !local {
            return respond(request, 403, None);
        }
    }
    // Bearer トークン認証（FR-2.3.4。アプリ外プロセスの拒否）
    let authorized =
        header_value(&request, "authorization").is_some_and(|v| v == format!("Bearer {token}"));
    if !authorized {
        return respond(request, 401, None);
    }
    // Streamable HTTP の必須経路は POST のみ実装（GET の SSE ストリームは任意機能のため
    // 405 を返す。サーバー発のリクエスト・通知を持たないため不要）
    if *request.method() != tiny_http::Method::Post {
        return respond(request, 405, None);
    }
    let caller_pane = header_value(&request, "x-tako-pane").and_then(|v| v.parse().ok());
    let mut body = String::new();
    {
        use std::io::Read as _;
        if request
            .as_reader()
            .take(MAX_BODY_BYTES)
            .read_to_string(&mut body)
            .is_err()
        {
            return respond(request, 400, None);
        }
    }
    let Ok(message) = serde_json::from_str::<Value>(&body) else {
        let error = json!({
            "jsonrpc": "2.0",
            "id": null,
            "error": {
                "code": -32700,
                "message": crate::dispatch::Reason::RequestNotJson.to_string(),
            },
        });
        return respond(request, 400, Some(error.to_string()));
    };
    // 受け口へ渡すのは IPC の接続スレッドと同じ 1 実装（#1745。非同期 run の開始もそこで受ける）
    let mut exec = |req: Request| -> Result<Value, String> {
        crate::ipc::submit(tx, req, PaneOrigin::Mcp).map_err(|e| e.to_string())
    };
    let caller_role = header_value(&request, "x-tako-role").map(|v| v.to_string());
    let mut session = McpSession {
        caller_pane,
        caller_role,
        connected: true,
        exec: &mut exec,
    };
    match handle_message(&message, &mut session) {
        Some(response) => respond(request, 200, Some(response.to_string())),
        // notification（initialized 等）には 202 Accepted を返す（Streamable HTTP 仕様）
        None => respond(request, 202, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// persist.log の 1 行はイベントの名前と監督の欄だけ（URL・トークン・本文を載せない）
    #[test]
    fn issue3067_記録の行はイベントと監督の欄だけ() {
        let fields = json!({
            "cause": "accept_error",
            "errno": "EMFILE",
            "streak": 1,
            "delay_ms": 50,
            "generation": 1,
            "via": "keeper",
        });
        let line = accept_log_line("http_accept_rearm", &fields);
        assert!(
            line.starts_with("MCP の HTTP: http_accept_rearm 待ち受けを張り直した {"),
            "{line}"
        );
        assert!(line.contains(r#""errno":"EMFILE""#), "{line}");
        for secret in ["127.0.0.1", "/mcp", "Bearer", "\n"] {
            assert!(!line.contains(secret), "{secret:?} が載った: {line}");
        }
        let gave_up = accept_log_line("http_accept_gave_up", &json!({"why": "budget"}));
        assert!(gave_up.contains("GUI を再起動するまで"), "{gave_up}");
    }

    /// A/B の門は検証プロセスの内側だけで env を読む（本番では効かない）
    #[test]
    fn issue3067_ab_の門は検証プロセスの内側だけ() {
        if tako_core::run_alone!(issue3067_ab_の門は検証プロセスの内側だけ) {
            return;
        }
        std::env::set_var(ISSUE3067_LEGACY_ENV, "1");
        assert_eq!(
            issue3067_legacy(),
            tako_core::paths::is_verification_process()
        );
        assert!(AcceptConfig::current_for(issue3067_legacy()).legacy);
        std::env::remove_var(ISSUE3067_LEGACY_ENV);
        assert!(!issue3067_legacy());
    }

    /// fd 表を埋める注入で、実の受け口（`start_with` + 本番のハンドラ）の accept に誤りを返させる
    #[cfg(unix)]
    mod accept_error {
        use super::*;
        use crate::remote_accept::{Cause, GiveUpWhy};
        use crate::test_fd_fill as fill;
        use std::io::{Read, Write};
        use std::net::TcpStream;
        use std::sync::Mutex;
        use std::time::Instant;

        type Events = Arc<Mutex<Vec<(String, Value)>>>;

        /// 状態を待つ上限（CI の遅さを見込む。満たせば待たない）
        const BUDGET: Duration = Duration::from_secs(30);

        const TOKEN: &str = "t3067";

        const INITIALIZE: &str = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"t3067","version":"0"}}}"#;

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

        struct Mcp {
            port: u16,
            events: Events,
            /// 本番と同じ書き手（`diag` の 1 行ごとに開いて閉じる追記）で書いた persist.log
            log_file: std::path::PathBuf,
            _scratch: tako_core::test_residue::ScratchDir,
            /// UI スレッドの代わり（initialize は UI スレッドを通らずに答える）
            _rx: futures::channel::mpsc::UnboundedReceiver<IncomingRequest>,
            handle: Option<std::thread::JoinHandle<Option<GaveUp>>>,
        }

        impl Mcp {
            fn start(cfg: AcceptConfig) -> Self {
                let scratch = tako_core::test_residue::ScratchDir::new("mcp-http-3067");
                let log_file = scratch.path().join("persist.log");
                let events: Events = Arc::new(Mutex::new(Vec::new()));
                let (sink, file) = (Arc::clone(&events), log_file.clone());
                let log: AcceptLog = Arc::new(move |event: &str, fields: Value| {
                    crate::diag::append_log_at(&file, &accept_log_line(event, &fields));
                    sink.lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .push((event.to_string(), fields));
                });
                let (tx, rx) = futures::channel::mpsc::unbounded();
                let (server, handle) =
                    McpServer::start_with(tx, TOKEN.into(), cfg, log).expect("起動");
                let port = server
                    .url()
                    .strip_prefix("http://127.0.0.1:")
                    .and_then(|rest| rest.strip_suffix("/mcp"))
                    .and_then(|p| p.parse().ok())
                    .expect("URL のポート");
                Self {
                    port,
                    events,
                    log_file,
                    _scratch: scratch,
                    _rx: rx,
                    handle: Some(handle),
                }
            }

            fn named(&self, event: &str) -> Vec<Value> {
                self.events
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .iter()
                    .filter(|(e, _)| e == event)
                    .map(|(_, v)| v.clone())
                    .collect()
            }

            /// persist.log（ファイル）に書けた `event` の行数
            fn logged(&self, event: &str) -> usize {
                std::fs::read_to_string(&self.log_file)
                    .unwrap_or_default()
                    .lines()
                    .filter(|l| l.contains(&format!("MCP の HTTP: {event} ")))
                    .count()
            }

            /// 受けのループが抜けたか（= 修正前なら GUI を再起動するまで誰も受けない）
            fn returned(&self) -> bool {
                self.handle.as_ref().is_none_or(|h| h.is_finished())
            }

            fn join(mut self) -> Option<GaveUp> {
                self.handle
                    .take()
                    .expect("回っている")
                    .join()
                    .expect("受けのループ")
            }
        }

        /// `TAKO_MCP_URL` へ `initialize` を POST して 200 と初期化の結果が返るか
        fn initialize_ok(port: u16) -> bool {
            let Ok(mut s) = TcpStream::connect(("127.0.0.1", port)) else {
                return false;
            };
            let request = format!(
                "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {TOKEN}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{INITIALIZE}",
                INITIALIZE.len()
            );
            if s.write_all(request.as_bytes()).is_err() {
                return false;
            }
            s.set_read_timeout(Some(Duration::from_secs(20)))
                .expect("読みの期限");
            let mut out = Vec::new();
            let _ = s.read_to_end(&mut out);
            let out = String::from_utf8_lossy(&out);
            out.starts_with("HTTP/1.1 200") && out.contains("\"protocolVersion\"")
        }

        /// 受け入れ条件 1・2: accept が EMFILE を返しても受けのループは抜けず、張り直すたびに理由を persist.log へ
        /// 1 行残す。上限を戻すと次の `initialize` に答える（URL = ポートは変わらない）
        #[test]
        fn issue3067_acceptがemfileを返しても次のinitializeに答える() {
            if tako_core::run_alone!(issue3067_acceptがemfileを返しても次のinitializeに答える)
            {
                return;
            }
            let mut cfg = AcceptConfig::for_arm(false);
            cfg.settle = Duration::from_millis(300);
            let mcp = Mcp::start(cfg);
            assert!(initialize_ok(mcp.port), "注入の前に答える");

            let mut pre = [fill::PreSocket::new(), fill::PreSocket::new()].into_iter();
            let mut filled = fill::fill();
            // 空きは 0 本。相手が繋ぐたびに受け口の accept が EMFILE を返す（張り直した待ち受けでも）
            let mut held = Vec::new();
            for round in 1..=2 {
                held.push(
                    pre.next()
                        .expect("相手のソケット")
                        .connect(mcp.port)
                        .expect("待ち行列へ繋がる"),
                );
                assert!(
                    wait_until(|| mcp.named("http_accept_rearm").len() >= round),
                    "{round} 回目の accept の誤りで張り直さない: {:?}",
                    mcp.events.lock().unwrap()
                );
                assert!(!mcp.returned(), "accept の誤りで受けのループが抜けた");
            }
            let rearm = mcp.named("http_accept_rearm");
            assert!(
                rearm.iter().all(|r| r["errno"] == "EMFILE"
                    && r["cause"] == "accept_error"
                    && r["via"] == "keeper"),
                "{rearm:?}"
            );
            filled.restore();
            // fd 表が満杯の間も、張り直すたびに 1 行が persist.log（ファイル）へ届いている（予備の fd を手放して書く）
            assert_eq!(
                mcp.logged("http_accept_rearm"),
                rearm.len(),
                "fd 表が満杯の間の張り直しの記録が persist.log から消えた"
            );
            assert!(
                initialize_ok(mcp.port),
                "上限を戻した後の initialize に答えない"
            );
            assert!(
                wait_until(|| mcp.logged("http_accept_recovered") >= 1),
                "立ち直りを残さない"
            );
            assert!(!mcp.returned());
            drop(held);
        }

        /// A/B: 修正前の形は accept の誤り 1 回で受けのループが抜け、上限を戻しても答えない。理由も残さない
        #[test]
        fn issue3067_ab_の旧アームは誤り1回で受けが止まる() {
            if tako_core::run_alone!(issue3067_ab_の旧アームは誤り1回で受けが止まる)
            {
                return;
            }
            let mcp = Mcp::start(AcceptConfig::for_arm(true));
            assert!(initialize_ok(mcp.port), "注入の前に答える");
            let pre = fill::PreSocket::new();
            let mut filled = fill::fill();
            let _held = pre.connect(mcp.port).expect("待ち行列へ繋がる");
            assert!(wait_until(|| mcp.returned()), "旧アームが誤りで抜けない");
            filled.restore();
            assert!(!initialize_ok(mcp.port), "抜けた後も答えた");
            assert!(mcp.events.lock().unwrap().is_empty());
            assert_eq!(mcp.logged("http_accept"), 0, "修正前は理由を残さない");
            let gave = mcp.join().expect("諦めた理由");
            assert_eq!(gave.why, GiveUpWhy::Legacy);
        }

        /// 受け入れのスレッドが誤りを積まずに居なくなる形（accept の後の tiny_http の `try_clone` が EMFILE で panic）も、
        /// 見張りが待ち受けの fd の閉じたのを見つけて張り直し、上限を戻すと答える
        #[test]
        fn issue3067_受け入れのスレッドがpanicで居なくなっても答える() {
            if tako_core::run_alone!(issue3067_受け入れのスレッドがpanicで居なくなっても答える)
            {
                return;
            }
            let mcp = Mcp::start(AcceptConfig::for_arm(false));
            assert!(initialize_ok(mcp.port));
            let mut filled = fill::fill();
            filled.free(2);
            // 相手の接続が 1 本・受け口の accept が 1 本を使い、tiny_http の try_clone が EMFILE で panic する
            let _lost = TcpStream::connect(("127.0.0.1", mcp.port)).expect("繋がる");
            assert!(
                wait_until(|| !mcp.named("http_accept_rearm").is_empty()),
                "誤りを積まずに居なくなった受け入れのスレッドを見つけない: {:?}",
                mcp.events.lock().unwrap()
            );
            assert_eq!(
                mcp.named("http_accept_rearm")[0]["cause"],
                "accept_thread_gone"
            );
            assert!(!mcp.returned());
            filled.restore();
            assert!(
                initialize_ok(mcp.port),
                "張り直した後の initialize に答えない"
            );
        }

        /// EMFILE が続いて諦めるまでの時間を過ぎたら、理由（`http_accept_gave_up`）を persist.log へ 1 行残して抜ける
        #[test]
        fn issue3067_誤りが続けば諦めた理由を残して抜ける() {
            if tako_core::run_alone!(issue3067_誤りが続けば諦めた理由を残して抜ける)
            {
                return;
            }
            let mut cfg = AcceptConfig::for_arm(false);
            cfg.give_up_after = Duration::from_millis(600);
            let mcp = Mcp::start(cfg);
            let pre: Vec<fill::PreSocket> = (0..60).map(|_| fill::PreSocket::new()).collect();
            let mut filled = fill::fill();
            // 空きは 0 本のまま相手が繋ぎ続ける（張り直すたびに EMFILE）
            let mut held = Vec::new();
            for socket in pre {
                if mcp.returned() {
                    break;
                }
                held.push(socket.connect(mcp.port).expect("待ち行列へ繋がる"));
                std::thread::sleep(Duration::from_millis(50));
            }
            assert!(wait_until(|| mcp.returned()), "諦めない");
            filled.restore();
            // 諦めた 1 行も fd 表が満杯の間に書く（予備の fd を手放して書く）
            assert_eq!(mcp.logged("http_accept_gave_up"), 1);
            let line = std::fs::read_to_string(&mcp.log_file).unwrap_or_default();
            assert!(!line.contains(TOKEN), "トークンが persist.log に載った");
            let gave = mcp.join().expect("諦めた理由");
            assert_eq!(gave.why, GiveUpWhy::Budget);
            // EMFILE の止まり方は fd の空きの偶奇で 2 つに分かれる（#3060 と同じ）。どちらでも理由を持って抜ける
            assert!(
                matches!(&gave.cause, Cause::AcceptError { errno } if errno == "EMFILE")
                    || gave.cause == Cause::AcceptThreadGone,
                "{gave:?}"
            );
            assert!(!gave.legacy());
            drop(held);
        }
    }
}
