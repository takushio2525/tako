//! localhost 限定の Streamable HTTP トランスポート。

use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::channel::mpsc::UnboundedSender;
use serde_json::{json, Value};
use tako_core::PaneOrigin;

use super::{handle_message, McpSession};
use crate::ipc::IncomingRequest;
use crate::platform::local_endpoint::{self, Endpoint};
use crate::protocol::Request;
use crate::remote_accept::{AcceptConfig, AcceptSupervisor, GaveUp, Next};

/// リクエストボディの上限（暴走・誤接続対策）
const MAX_BODY_BYTES: u64 = 1 << 20;

/// #3067 の A/B の env（`1` = 修正前の形 = accept の誤り 1 回で受けのループを抜け、理由を残さない）
pub const ISSUE3067_LEGACY_ENV: &str = "TAKO_3067_LEGACY";

/// #3079 の A/B の env（`1` = 修正前の形 = 待ち受けを諦めたら受けのループを抜け、ポートが閉じて
/// GUI を再起動するまで `TAKO_MCP_URL` が答えない）
pub const ISSUE3079_LEGACY_ENV: &str = "TAKO_3079_LEGACY";

/// 受けのループの 1 回の待ちの上限。要求が来ればすぐ返る（見張りと張り直しの予定を見る間 = GUI に常駐するので短くしすぎない）
const ACCEPT_WAIT: Duration = Duration::from_secs(1);

/// 諦めた待ち受けを立て直すまでの最短の間（#3079。立て直しの回ごと = 秒。最後の値を繰り返す）。
/// 1 回目の 2 秒は remote daemon の起こし直し（`remote_autostart::BACKOFF_SECS`）の 1 回目と同じ
const REVIVE_WAIT_SECS: &[u64] = &[2, 5, 10, 20, 40, 60];

/// fd 表の空きがこれだけ無ければ、間が過ぎても立て直さない（立て直しても同じ EMFILE でまた諦め、
/// persist.log の行だけが増える）。tiny_http は 1 接続で fd を 2 本使う
const REVIVE_FD_HEADROOM: u64 = 16;

/// fd 表の空きが見えなくても、諦めてからこれだけ待てば立て直す（数えのずれで立て直さないままにしない）
const REVIVE_WAIT_MAX: Duration = Duration::from_secs(300);

/// 立て直しを待つ間に fd 表の空きを見る間
const REVIVE_POLL: Duration = Duration::from_millis(500);

/// 受けのループが persist.log へ書く行のイベントの名前（張り直し・立ち直り・立て直しの成功は監督が書く）
const GAVE_UP: &str = "http_accept_gave_up";
/// 立て直しの試行（#3079）
const REVIVE: &str = "http_accept_revive";
/// 立て直した待ち受けをまた諦めた = 試行の結果の失敗（#3079）
const REVIVE_FAILED: &str = "http_accept_revive_failed";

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

/// #3079 の A/B が立っているか（**門はここ 1 か所**。検証プロセスの外では常に false = 本番では効かない）
pub fn issue3079_legacy() -> bool {
    tako_core::paths::is_verification_process()
        && matches!(
            std::env::var(ISSUE3079_LEGACY_ENV).ok().as_deref(),
            Some("1" | "true" | "on")
        )
}

/// 諦めた待ち受けを同じソケットで立て直す形（#3079）。本番は [`RevivePolicy::current`]、テストは値を縮めて作る
#[derive(Debug, Clone)]
struct RevivePolicy {
    /// 修正前の形（A/B の旧アーム = 諦めたら受けのループを抜け、ポートが閉じる）
    legacy: bool,
    /// 立て直しの回ごとの最短の間（最後の値を繰り返す）
    waits: Vec<Duration>,
    /// 間が過ぎても、fd 表の空きがこれだけ無ければ待つ
    headroom: u64,
    /// 空きが見えなくても、諦めてからこれだけ待てば立て直す
    wait_max: Duration,
    /// 待つ間に空きを見る間
    poll: Duration,
}

impl RevivePolicy {
    /// 今のプロセスの形（#3079 の A/B の門を引く）
    fn current() -> Self {
        Self {
            legacy: issue3079_legacy(),
            waits: REVIVE_WAIT_SECS
                .iter()
                .map(|s| Duration::from_secs(*s))
                .collect(),
            headroom: REVIVE_FD_HEADROOM,
            wait_max: REVIVE_WAIT_MAX,
            poll: REVIVE_POLL,
        }
    }

    /// `attempt` 回目（1 始まり）の立て直しまでの最短の間
    fn wait_for(&self, attempt: u32) -> Duration {
        let at = usize::try_from(attempt.saturating_sub(1)).unwrap_or(usize::MAX);
        self.waits
            .get(at)
            .or(self.waits.last())
            .copied()
            .unwrap_or_default()
    }

    /// 立て直してよいか（判定本体 = 純関数）。最短の間が過ぎ、fd 表に空きがある（数えられない OS = Windows は
    /// 間だけで決める）か、上限まで待ったとき
    fn due(&self, attempt: u32, waited: Duration, fd_free: Option<u64>) -> bool {
        if waited < self.wait_for(attempt) {
            return false;
        }
        waited >= self.wait_max || fd_free.is_none_or(|free| free >= self.headroom)
    }

    /// 立て直してよくなるまで待ち、試行の 1 行の欄を返す（待った時間・その時の fd 表の空き）
    fn wait(&self, attempt: u32, after: &GaveUp) -> Value {
        let since = Instant::now();
        loop {
            let waited = since.elapsed();
            let fd_free = tako_core::platform::fd_limit::usage().map(|u| u.remaining());
            if self.due(attempt, waited, fd_free) {
                return json!({
                    "attempt": attempt,
                    "after": after.why.code(),
                    "waited_ms": u64::try_from(waited.as_millis()).unwrap_or(u64::MAX),
                    "fd_free": fd_free,
                });
            }
            std::thread::sleep(self.poll);
        }
    }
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
    ///
    /// #3079: 張り直しても誤りが続いて監督が諦めた後も、受けのスレッドは待ち受けの持ち手を手放さずに待ち、
    /// fd 表に空きが戻ったら同じソケットで立て直す（[`RevivePolicy`]。試行と結果を persist.log へ 1 行ずつ）
    pub fn start(tx: UnboundedSender<IncomingRequest>, token: String) -> io::Result<Self> {
        let log: AcceptLog = Arc::new(|event: &str, fields: Value| {
            crate::diag::persist_log(&accept_log_line(event, &fields));
        });
        let cfg = AcceptConfig::current_for(issue3067_legacy());
        Self::start_with(tx, token, cfg, RevivePolicy::current(), log).map(|(server, _)| server)
    }

    /// [`Self::start`] の本体（腕・立て直しの形・記録の書き先を引数で受ける = テストが選べる）。
    /// 戻り値の JoinHandle は受けのループ（抜けたら諦めた理由を返す。抜けるのは立て直さない諦めだけ）
    fn start_with(
        tx: UnboundedSender<IncomingRequest>,
        token: String,
        cfg: AcceptConfig,
        revive: RevivePolicy,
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
        // 待ち受けの自分側の名前（#3110: 断った接続を 4 つ組で引き当てて畳む）
        let local = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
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
                                handle_http(request, &token, &tx, local);
                            })
                            .ok();
                    },
                    &*log,
                    &revive,
                )
            })?;
        Ok((Self { url }, handle))
    }

    /// 接続先 URL（`TAKO_MCP_URL` として注入する）
    pub fn url(&self) -> &str {
        &self.url
    }
}

/// 受けのループ（#3067 / #3079）。監督の [`AcceptSupervisor::next`] から受け、accept の誤り・受け入れのスレッドの
/// 消失は監督が張り直す。監督が諦めたら理由を残し、待ち受けの持ち手を手放さずに（= ポートを閉じずに）待って、
/// 同じソケットで立て直す（[`AcceptSupervisor::revive`]。GUI の中なので起こし直す者は他に居ない）。
/// 抜けるのは立て直さない諦め（A/B の旧アーム・張り直せない形）だけで、戻り値はその理由
/// （#3067 の A/B の旧アームは誤り 1 回で抜け、修正前と同じく理由を残さない）
fn serve_mcp_requests(
    sup: &AcceptSupervisor,
    mut handle: impl FnMut(tiny_http::Request),
    log: &(dyn Fn(&str, Value) + Send + Sync),
    revive: &RevivePolicy,
) -> Option<GaveUp> {
    loop {
        match sup.next(ACCEPT_WAIT) {
            Next::Request(request) => handle(request),
            Next::Idle => {}
            Next::Fatal => {
                let gave_up = sup.gave_up();
                let Some(why) = gave_up.as_ref().filter(|g| !g.legacy()) else {
                    return gave_up;
                };
                let revives = !revive.legacy && why.why.revivable();
                // 諦めるのは fd 表が満杯のときなので、予備の fd を手放して書く。立て直した後にまた諦めたら、
                // その立て直しの結果（失敗）の 1 行にする
                let failed = sup.revive_attempt();
                if let Some(attempt) = failed {
                    let fields = with_field(why.fields(), "attempt", json!(attempt));
                    sup.with_spare_fd(|| log(REVIVE_FAILED, fields));
                } else {
                    let fields = with_field(why.fields(), "revive", json!(revives));
                    sup.with_spare_fd(|| log(GAVE_UP, fields));
                }
                if !revives {
                    return gave_up;
                }
                // 持ち手を持ったまま待つ（その間に来た接続はカーネルの待ち行列で待ち、立て直した後に答える）
                let attempt = failed.map_or(1, |n| n.saturating_add(1));
                let fields = revive.wait(attempt, why);
                sup.with_spare_fd(|| log(REVIVE, fields));
                if !sup.revive(attempt) {
                    return gave_up;
                }
            }
        }
    }
}

/// 監督の欄に 1 つ足す（諦めの行の「立て直すか」・立て直しの失敗の行の「何回目の結果か」）
fn with_field(mut fields: Value, key: &str, value: Value) -> Value {
    if let Some(map) = fields.as_object_mut() {
        map.insert(key.into(), value);
    }
    fields
}

/// persist.log の 1 行（イベントの名前と監督の欄 = 原因・errno の名前・回数・間だけ。URL・トークン・本文は載せない）
fn accept_log_line(event: &str, fields: &Value) -> String {
    let what = match event {
        "http_accept_rearm" => "待ち受けを張り直した",
        "http_accept_rearm_failed" => "待ち受けを張り直せなかった（間を置いてやり直す）",
        "http_accept_recovered" => "張り直した待ち受けが持った",
        GAVE_UP if fields["revive"] == true => {
            "待ち受けを諦めた（ポートは持ったまま。fd 表に空きが戻ったら同じ TAKO_MCP_URL で立て直す。stdio の tako mcp serve は影響なし）"
        }
        GAVE_UP => {
            "待ち受けを諦めた（GUI を再起動するまで TAKO_MCP_URL は答えない。stdio の tako mcp serve は影響なし）"
        }
        REVIVE => "諦めた待ち受けを同じポートで立て直す（試行）",
        "http_accept_revived" => "立て直した待ち受けが持った（試行の結果）",
        REVIVE_FAILED => "立て直した待ち受けをまた諦めた（試行の結果。間を置いてやり直す）",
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

/// `Transfer-Encoding` 付きの要求の断り（#3110）。本文を読まずに 411 + `Connection: close` で返し、受け入れた接続を
/// 4 つ組で引き当てて畳む（引き当てない Windows は `Connection: close` だけ）
fn refuse_transfer_encoding(request: tiny_http::Request, local: SocketAddr) {
    let sock = request
        .remote_addr()
        .copied()
        .and_then(|peer| local_endpoint::adopt_upgraded_socket(local, peer));
    if let Err(e) =
        crate::http_transfer_encoding::respond_closing(request, &[], None, sock.as_deref())
    {
        tracing::debug!("MCP 応答の送信に失敗: {e}");
    }
}

/// `local` は待ち受けの自分側の名前（`127.0.0.1:<port>`。断った接続を 4 つ組で引き当てるのに使う）
fn handle_http(
    mut request: tiny_http::Request,
    token: &str,
    tx: &UnboundedSender<IncomingRequest>,
    local: SocketAddr,
) {
    // #3110: Transfer-Encoding 付きの要求は本文を 1 バイトも読まずに断り、接続を畳む（Origin・トークンの検証より前。
    // chunked の読み残しが同じ接続の次の要求として読まれる型を塞ぐ。説明は `http_transfer_encoding`）
    if crate::http_transfer_encoding::refuses(&request) {
        return refuse_transfer_encoding(request, local);
    }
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
        // #3079: 立て直す諦めは「同じ TAKO_MCP_URL で立て直す」と書く（立て直さない形 = A/B は従来の文言）
        let revives = accept_log_line(
            "http_accept_gave_up",
            &json!({"why": "budget", "revive": true}),
        );
        assert!(
            revives.contains("同じ TAKO_MCP_URL で立て直す"),
            "{revives}"
        );
        let stays = accept_log_line(
            "http_accept_gave_up",
            &json!({"why": "budget", "revive": false}),
        );
        assert!(stays.contains("GUI を再起動するまで"), "{stays}");
        for (event, what) in [
            ("http_accept_revive", "（試行）"),
            ("http_accept_revived", "（試行の結果）"),
            ("http_accept_revive_failed", "（試行の結果。"),
        ] {
            let line = accept_log_line(
                event,
                &json!({"attempt": 1, "after": "budget", "waited_ms": 2000, "fd_free": 40}),
            );
            assert!(
                line.starts_with(&format!("MCP の HTTP: {event} ")),
                "{line}"
            );
            assert!(line.contains(what), "{line}");
            for secret in ["127.0.0.1", "/mcp", "Bearer", "\n"] {
                assert!(!line.contains(secret), "{secret:?} が載った: {line}");
            }
        }
    }

    /// #3079 の A/B の門は検証プロセスの内側だけで env を読む（本番では効かない = 諦めたら必ず立て直す）。
    /// env を読む行が門（`is_verification_process() &&`）の後ろにあることは番犬
    /// `issue3060_daemon_accept_error_watchdog` の `ab_のゲートと注入は1か所で検証プロセスの門の内側` が見る
    #[test]
    fn issue3079_ab_の門は検証プロセスの内側だけ() {
        if tako_core::run_alone!(issue3079_ab_の門は検証プロセスの内側だけ) {
            return;
        }
        assert!(!RevivePolicy::current().legacy, "env の無い本番の形");
        std::env::set_var(ISSUE3079_LEGACY_ENV, "1");
        assert_eq!(
            issue3079_legacy(),
            tako_core::paths::is_verification_process()
        );
        assert_eq!(
            RevivePolicy::current().legacy,
            tako_core::paths::is_verification_process()
        );
        std::env::remove_var(ISSUE3079_LEGACY_ENV);
        assert!(!issue3079_legacy());
    }

    /// 立て直すまでの間は回ごとに延び、最後の値で止まる。間が過ぎても fd 表の空きが足りなければ待ち、
    /// 数えられない OS は間だけで決め、上限まで待てば空きが見えなくても立て直す
    #[test]
    fn issue3079_立て直しは間とfd表の空きで決める() {
        let policy = RevivePolicy::current();
        let secs = |s| Duration::from_secs(s);
        assert_eq!(policy.wait_for(0), secs(2));
        assert_eq!(policy.wait_for(1), secs(2));
        assert_eq!(policy.wait_for(2), secs(5));
        assert_eq!(policy.wait_for(6), secs(60));
        assert_eq!(policy.wait_for(99), secs(60));
        // 間の前は空きがあっても待つ
        assert!(!policy.due(1, Duration::from_millis(1999), Some(1000)));
        // 間が過ぎ、空きが足りれば立て直す / 足りなければ待つ / 数えられなければ立て直す
        assert!(policy.due(1, secs(2), Some(REVIVE_FD_HEADROOM)));
        assert!(!policy.due(1, secs(2), Some(REVIVE_FD_HEADROOM - 1)));
        assert!(!policy.due(1, secs(299), Some(0)));
        assert!(policy.due(1, secs(2), None));
        // 上限まで待てば、空きが見えなくても立て直す（数えのずれで立て直さないままにしない）
        assert!(policy.due(1, REVIVE_WAIT_MAX, Some(0)));
        let empty = RevivePolicy {
            waits: Vec::new(),
            ..RevivePolicy::current()
        };
        assert_eq!(empty.wait_for(3), Duration::ZERO);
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

        /// 立て直しの形を縮めたもの（#3079。間は 100ms・空きを見る間は 20ms・空きの下限は本番と同じ）
        fn quick_revive(legacy: bool) -> RevivePolicy {
            RevivePolicy {
                legacy,
                waits: vec![Duration::from_millis(100)],
                headroom: REVIVE_FD_HEADROOM,
                wait_max: BUDGET * 4,
                poll: Duration::from_millis(20),
            }
        }

        /// fd 表を空けた後に要る本数の下限。いちばん多いテストで相手のソケット 121 本（テストのプロセス側）+
        /// 立て直した待ち受けが受け入れる側 2 本ずつ（tiny_http の accept と `try_clone`）≈ 360 本に余裕を見る
        const RAISED_SOFT_MIN: u64 = 1024;

        /// 本番の GUI と同じ fd の上限で走らせる（#3104）。GUI は内蔵 MCP を起こす前に soft を引き上げる
        /// （`fd_limit::raise_at_startup` = #2359）が、テストの子は走らせた環境の soft のまま（CI の macOS は
        /// launchd の既定 256）。その soft のままだと、`fill` を戻した後に立て直した待ち受けが、テストの繋いだ
        /// ままの相手（遅いランナーほど溜まる）を受け入れるだけで fd 表が再び溢れ、受け入れ直後の `try_clone` の
        /// panic が `initialize` の接続ごと閉じていた（CI の macOS でだけ間欠的に「答えない」）。`fill` は呼んだ
        /// 時点の soft を覚えるので、埋めるのは引き上げた値から下げ、戻すのも引き上げた値へ
        fn raise_fd_limit_like_gui() {
            assert!(
                tako_core::test_child::in_alone_child(),
                "fd の上限を変えるのは run_alone! の子の中だけ"
            );
            let report = tako_core::platform::fd_limit::raise_at_startup();
            let soft = tako_core::platform::fd_limit::usage().map(|u| u.soft);
            assert!(
                soft.is_some_and(|s| s >= RAISED_SOFT_MIN),
                "fd の soft を {RAISED_SOFT_MIN} 以上へ上げられない（hard が低い環境）。この soft のままでは \
                 fd 表を空けた後も繋いだままの相手で溢れ、検査が間欠になる: soft={soft:?} {}",
                report.log_line()
            );
        }

        impl Mcp {
            fn start(cfg: AcceptConfig) -> Self {
                Self::start_reviving(cfg, quick_revive(false))
            }

            fn start_reviving(cfg: AcceptConfig, revive: RevivePolicy) -> Self {
                raise_fd_limit_like_gui();
                let scratch = tako_core::test_residue::ScratchDir::new("mcp-http-3067");
                let log_file = scratch.path().join("persist.log");
                let events: Events = Arc::new(Mutex::new(Vec::new()));
                let (sink, file) = (Arc::clone(&events), log_file.clone());
                // persist.log の行とメモリ上の配列は同じ錠の内側で足す（#3125。ファイルにだけ先に見える窓があると、
                // `logged` で待った直後の `named` が空を返した）。読む側の `logged` も同じ錠を取る
                let log: AcceptLog = Arc::new(move |event: &str, fields: Value| {
                    let mut events = sink
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    crate::diag::append_log_at(&file, &accept_log_line(event, &fields));
                    events.push((event.to_string(), fields));
                });
                let (tx, rx) = futures::channel::mpsc::unbounded();
                let (server, handle) =
                    McpServer::start_with(tx, TOKEN.into(), cfg, revive, log).expect("起動");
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

            /// persist.log（ファイル）に書けた `event` の行数。記録の口と同じ錠の内側で読む（ファイルと `named` の
            /// 配列が同じ時点を指す = #3125）
            fn logged(&self, event: &str) -> usize {
                let _same_moment = self
                    .events
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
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
            send_initialize(&mut s) && answered_initialize(&mut s)
        }

        /// 繋いだ接続へ `initialize` の POST を書く（fd を新しく使わない）
        fn send_initialize(s: &mut TcpStream) -> bool {
            let request = format!(
                "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {TOKEN}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{INITIALIZE}",
                INITIALIZE.len()
            );
            s.write_all(request.as_bytes()).is_ok()
        }

        /// 書いた `initialize` に 200 と初期化の結果が返ったか（読みの期限 20 秒）
        fn answered_initialize(s: &mut TcpStream) -> bool {
            answered_within(s, Duration::from_secs(20))
        }

        /// [`answered_initialize`] の本体（読みの期限を選べる）
        fn answered_within(s: &mut TcpStream, limit: Duration) -> bool {
            s.set_read_timeout(Some(limit)).expect("読みの期限");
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

        /// 新しい接続で `initialize` を 1 回送り、`limit` のうちに 200 と結果が返るか
        #[cfg(target_os = "macos")]
        fn asks_initialize(port: u16, limit: Duration) -> bool {
            let Ok(mut s) = TcpStream::connect(("127.0.0.1", port)) else {
                return false;
            };
            send_initialize(&mut s) && answered_within(&mut s, limit)
        }

        /// #3147: 見張りの周期が待ち受けの fd の上で syscall の途中の間に、受け入れのスレッドを accept の誤りで
        /// 抜けさせ、張り直した後を `then` で確かめる（腕は本番と同じ口で引く）。注入の説明は `test_listener_drain`
        #[cfg(target_os = "macos")]
        fn drained_mcp(touches: bool, then: impl FnOnce(&crate::test_listener_drain::Side<'_>)) {
            use crate::test_listener_drain as drain;
            let mut cfg = AcceptConfig::current_for(issue3067_legacy());
            cfg.backoff_first = drain::BACKOFF;
            cfg.backoff_max = drain::BACKOFF;
            let mcp = Mcp::start(cfg);
            assert!(initialize_ok(mcp.port), "注入の前に答える");
            let rearms = || mcp.named("http_accept_rearm");
            let ask = |limit| asks_initialize(mcp.port, limit);
            let side = drain::Side {
                port: mcp.port,
                rearms: &rearms,
                ask: &ask,
            };
            // tiny_http が持つ 1 本と持ち手のどちらかは外から見分けられないので両方を的にする（見張りが触れるのは
            // tiny_http が持つ方だけ）
            let fds = crate::platform::local_endpoint::stretch::listening_fds(mcp.port);
            assert_eq!(fds.len(), 2, "tiny_http の 1 本 + 持ち手: {fds:?}");
            drain::rearm_while_touched(&side, &fds, drain::Toucher::Watch { touches });
            then(&side);
            assert!(!mcp.returned(), "受けのループが抜けた");
        }

        /// 受け入れ条件 1（#3147・GUI 内蔵の MCP の HTTP）: 見張りは待ち受けの fd に触れず、張り直した待ち受けは
        /// 暇な後の `initialize` に毎回答える
        #[cfg(target_os = "macos")]
        #[test]
        fn issue3147_見張りは待ち受けのfdに触れず張り直した後もinitializeに答える() {
            if tako_core::run_alone!(issue3147_見張りは待ち受けのfdに触れず張り直した後もinitializeに答える)
            {
                return;
            }
            drained_mcp(false, crate::test_listener_drain::assert_answers);
        }

        /// A/B（#3147 の旧アーム = 修正前の形・GUI 内蔵の MCP の HTTP）: 見張りの syscall が受け入れのスレッドの
        /// 閉じる瞬間と重なると、張り直した待ち受けは暇な後の `initialize` で ECONNABORTED で抜けて答えない
        #[cfg(target_os = "macos")]
        #[test]
        fn issue3147_ab_の旧アームは見張りが重なると張り直してもinitializeに答えない() {
            if tako_core::run_alone!(issue3147_ab_の旧アームは見張りが重なると張り直してもinitializeに答えない)
            {
                return;
            }
            std::env::set_var(crate::remote_accept::ISSUE3147_LEGACY_ENV, "1");
            drained_mcp(true, crate::test_listener_drain::assert_drained);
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

        /// 空きを 0 本にしたまま相手が繋ぎ続け（張り直すたびに EMFILE）、諦めの 1 行が出るか受けのループが抜けるまで回す
        fn connect_until_gave_up(
            mcp: &Mcp,
            pre: Vec<fill::PreSocket>,
        ) -> (Vec<TcpStream>, Vec<fill::PreSocket>) {
            connect_until(mcp, pre, 50, || {
                mcp.returned() || !mcp.named(GAVE_UP).is_empty()
            })
        }

        /// 相手のソケットを `pace_ms` ごとに 1 本ずつ繋ぎ、`done` になったら止める。繋いだ接続と**繋がずに残った
        /// ソケット**を両方返す（残りを途中で閉じると fd 表に空きができ、満杯のつもりの注入が崩れる）。
        /// `done` は fd 表が満杯でも判定できるもの（メモリ上のイベント）で書く（ファイルは EMFILE で開けない）
        fn connect_until(
            mcp: &Mcp,
            pre: Vec<fill::PreSocket>,
            pace_ms: u64,
            mut done: impl FnMut() -> bool,
        ) -> (Vec<TcpStream>, Vec<fill::PreSocket>) {
            let mut held = Vec::new();
            let mut rest = pre.into_iter();
            while !done() {
                let Some(socket) = rest.next() else {
                    break;
                };
                held.push(socket.connect(mcp.port).expect("待ち行列へ繋がる"));
                std::thread::sleep(Duration::from_millis(pace_ms));
            }
            (held, rest.collect())
        }

        /// EMFILE の止まり方は fd の空きの偶奇で 2 つに分かれる（#3060 と同じ）。どちらでも理由を持つ
        fn emfile_shaped(cause: &Cause) -> bool {
            matches!(cause, Cause::AcceptError { errno } if errno == "EMFILE")
                || *cause == Cause::AcceptThreadGone
        }

        /// A/B（#3079 の旧アーム = 修正前の形）: EMFILE が続いて諦めるまでの時間を過ぎたら、理由
        /// （`http_accept_gave_up`）を persist.log へ 1 行残して受けのループを抜け、ポートが閉じる。上限を戻しても
        /// 答えない（GUI を再起動するまで `TAKO_MCP_URL` は答えない）
        #[test]
        fn issue3079_ab_の旧アームは諦めたら抜けて放しても答えない() {
            if tako_core::run_alone!(issue3079_ab_の旧アームは諦めたら抜けて放しても答えない)
            {
                return;
            }
            let mut cfg = AcceptConfig::for_arm(false);
            cfg.give_up_after = Duration::from_millis(600);
            let mcp = Mcp::start_reviving(cfg, quick_revive(true));
            let pre: Vec<fill::PreSocket> = (0..60).map(|_| fill::PreSocket::new()).collect();
            let gap = fill::PreSocket::new();
            let mut filled = fill::fill();
            let held = connect_until_gave_up(&mcp, pre);
            assert!(wait_until(|| mcp.returned()), "諦めない");
            assert!(mcp.named(REVIVE).is_empty(), "旧アームが立て直しを試した");
            // 抜けた後はポートが閉じている（諦めている間に来た接続は断られる）
            assert!(gap.connect(mcp.port).is_err(), "抜けた後も繋がった");
            filled.restore();
            assert!(!initialize_ok(mcp.port), "抜けた後も答えた");
            // 諦めた 1 行も fd 表が満杯の間に書く（予備の fd を手放して書く）。立て直さない形の文言
            assert_eq!(mcp.logged("http_accept_gave_up"), 1);
            assert_eq!(mcp.logged("http_accept_revive"), 0, "旧アームが立て直した");
            let line = std::fs::read_to_string(&mcp.log_file).unwrap_or_default();
            assert!(!line.contains(TOKEN), "トークンが persist.log に載った");
            assert!(line.contains("GUI を再起動するまで"), "{line}");
            let gave = mcp.join().expect("諦めた理由");
            assert_eq!(gave.why, GiveUpWhy::Budget);
            assert!(emfile_shaped(&gave.cause), "{gave:?}");
            assert!(!gave.legacy());
            drop(held);
        }

        /// 受け入れ条件 1・2（#3079）: 諦めた後も受けのループは抜けずにポートを持ったまま待ち、fd 表に空きが
        /// 戻るまでは立て直さない。空くと同じポートで立て直して `initialize` に 200 を返し、試行と結果を
        /// persist.log へ 1 行ずつ残す。諦めている間に来た要求も、立て直した後に同じ接続で答える
        /// （#3125: 立て直した直後に待ち行列の相手を一度に受け入れると、tiny_http の接続ごとのスレッドの溜まりが
        /// 同じ待ち手を 2 回あてにし、繋いだままの相手（`held`）の後ろのこの要求を積み残していた = CI の macOS で
        /// 読みの上限まで答えない間欠。写しの `TaskPool::spawn` を直した。番犬 `tests/issue3125_tiny_http_task_pool_watchdog.rs`）
        #[test]
        fn issue3079_諦めた後もfd表が空けば同じポートでinitializeに答える() {
            if tako_core::run_alone!(issue3079_諦めた後もfd表が空けば同じポートでinitializeに答える)
            {
                return;
            }
            let mut cfg = AcceptConfig::for_arm(false);
            cfg.give_up_after = Duration::from_millis(600);
            cfg.settle = Duration::from_millis(300);
            let mcp = Mcp::start(cfg);
            assert!(initialize_ok(mcp.port), "注入の前に答える");
            let pre: Vec<fill::PreSocket> = (0..60).map(|_| fill::PreSocket::new()).collect();
            let gap = fill::PreSocket::new();
            let mut filled = fill::fill();
            let held = connect_until_gave_up(&mcp, pre);
            // fd 表が満杯の間はファイルを開けないので、メモリ上のイベントで待つ（ファイルは空けた後に数える）
            assert!(
                wait_until(|| !mcp.named(GAVE_UP).is_empty()),
                "諦めない: {:?}",
                mcp.events.lock().unwrap()
            );
            assert!(
                !mcp.returned(),
                "諦めたら受けのループが抜けた（ポートが閉じる）"
            );
            // 諦めている間もポートは開いている: 来た要求は待ち行列で待つ（fd を新しく使わない相手のソケット）
            let mut gap = gap.connect(mcp.port).expect("諦めている間も繋がる");
            assert!(send_initialize(&mut gap), "諦めている間に要求を書けない");
            // fd 表が満杯の間は立て直さない（数えられる OS だけ。間 = 100ms の数倍を見る）
            if tako_core::platform::fd_limit::usage().is_some() {
                std::thread::sleep(Duration::from_millis(600));
                assert!(
                    mcp.named(REVIVE).is_empty(),
                    "fd 表が満杯なのに立て直した: {:?}",
                    mcp.named(REVIVE)
                );
            }
            filled.restore();
            assert!(
                answered_initialize(&mut gap),
                "諦めている間に来た要求に、立て直した後も答えない"
            );
            assert!(
                initialize_ok(mcp.port),
                "空いた後の initialize に同じポートで答えない"
            );
            assert!(
                wait_until(|| mcp.logged("http_accept_revived") >= 1),
                "立て直しの結果を残さない: {:?}",
                mcp.events.lock().unwrap()
            );
            let tried = mcp.named("http_accept_revive");
            assert_eq!(tried.len(), 1, "試行は 1 回で足りる: {tried:?}");
            assert_eq!(tried[0]["attempt"], 1);
            assert_eq!(tried[0]["after"], "budget");
            if tako_core::platform::fd_limit::usage().is_some() {
                assert!(
                    tried[0]["fd_free"]
                        .as_u64()
                        .is_some_and(|free| free >= REVIVE_FD_HEADROOM),
                    "空きが戻る前に試した: {tried:?}"
                );
            }
            let revived = mcp.named("http_accept_revived");
            assert_eq!(revived[0]["attempt"], 1, "{revived:?}");
            assert_eq!(mcp.logged("http_accept_revive"), 1);
            assert_eq!(mcp.logged("http_accept_revive_failed"), 0);
            let text = std::fs::read_to_string(&mcp.log_file).unwrap_or_default();
            assert!(text.contains("同じ TAKO_MCP_URL で立て直す"), "{text}");
            for secret in [TOKEN, "127.0.0.1", "/mcp", "Bearer"] {
                assert!(!text.contains(secret), "{secret:?} が persist.log に載った");
            }
            assert!(!mcp.returned());
            assert_eq!(
                mcp.logged(GAVE_UP),
                1,
                "諦めの 1 行が fd 表の満杯の間に書けていない"
            );
            drop(held);
        }

        /// エッジ（#3079）: fd 表が埋まったまま空きを待つ上限を過ぎると立て直しを試し、また諦めたらその試行の結果
        /// （`http_accept_revive_failed`・何回目か）を 1 行残して次の回へ進む。空いたら同じポートで答える
        /// （#3125: 空いた後の `initialize` も、立て直した直後の一斉受け入れで繋いだままの相手の後ろに積み残され、
        /// CI の macOS で読みの上限まで答えない間欠があった。写しの `TaskPool::spawn` を直した）
        #[test]
        fn issue3079_埋まったまま試してまた諦めたら結果を残して次の回へ進む() {
            if tako_core::run_alone!(issue3079_埋まったまま試してまた諦めたら結果を残して次の回へ進む)
            {
                return;
            }
            let mut cfg = AcceptConfig::for_arm(false);
            cfg.give_up_after = Duration::from_millis(400);
            cfg.settle = Duration::from_millis(300);
            // 空きが見えなくても 150ms 待てば試す（= 埋まったまま試す）
            let revive = RevivePolicy {
                wait_max: Duration::from_millis(150),
                ..quick_revive(false)
            };
            let mcp = Mcp::start_reviving(cfg, revive);
            let pre: Vec<fill::PreSocket> = (0..120).map(|_| fill::PreSocket::new()).collect();
            let mut filled = fill::fill();
            // 立て直した待ち受けにも相手が繋ぎ続ける（張り直すたびに EMFILE）。試行が 1 回失敗するまで
            let held = connect_until(&mcp, pre, 30, || !mcp.named(REVIVE_FAILED).is_empty());
            assert!(
                wait_until(|| !mcp.named(REVIVE_FAILED).is_empty()),
                "埋まったままの試行がまた諦めた結果を残さない: {:?}",
                mcp.events.lock().unwrap()
            );
            assert!(!mcp.returned(), "また諦めたら受けのループが抜けた");
            let failed = mcp.named(REVIVE_FAILED);
            assert_eq!(failed[0]["attempt"], 1, "{failed:?}");
            assert!(
                matches!(
                    failed[0]["why"].as_str(),
                    Some("budget" | "too_many_rearms")
                ),
                "{failed:?}"
            );
            assert_eq!(mcp.named(GAVE_UP).len(), 1, "最初の諦めだけが gave_up");
            filled.restore();
            assert!(
                initialize_ok(mcp.port),
                "空いた後の initialize に同じポートで答えない"
            );
            assert!(
                wait_until(|| mcp.logged("http_accept_revived") >= 1),
                "立て直しの結果を残さない: {:?}",
                mcp.events.lock().unwrap()
            );
            // 試行の回は 1 つずつ進み、成功の結果は最後の回を名指す
            let tried: Vec<u64> = mcp
                .named("http_accept_revive")
                .iter()
                .filter_map(|t| t["attempt"].as_u64())
                .collect();
            assert!(tried.len() >= 2, "次の回へ進まない: {tried:?}");
            assert!(
                tried.windows(2).all(|w| w[1] == w[0] + 1),
                "回が 1 つずつ進まない: {tried:?}"
            );
            let revived = mcp.named("http_accept_revived");
            assert_eq!(
                revived[0]["attempt"].as_u64(),
                tried.last().copied(),
                "{revived:?}"
            );
            // 試行の行の数 = 結果の行の数（失敗 + 成功）。fd 表が満杯の間の行もファイルへ届いている
            assert_eq!(
                mcp.logged(REVIVE),
                mcp.logged(REVIVE_FAILED) + mcp.logged("http_accept_revived"),
                "試行と結果の行が対にならない"
            );
            assert_eq!(mcp.logged(REVIVE), tried.len(), "試行の行が消えた");
            drop(held);
        }
    }
}

/// #3110 の `Transfer-Encoding` 付きの要求の断りのテスト（認証の前に断る・chunked の読み残しが次の要求として
/// 読まれない・断った接続を読まない・`Content-Length` の要求は今までどおり通る）
#[cfg(test)]
mod transfer_encoding_tests;

/// #3171 の tiny_http の接続の fd の閉じ方のテスト（読み側・書き側の fd を閉じる瞬間へ走査を重ね、大きな応答と
/// 断りが最後まで届くことを、本物の受け口で確かめる）。macOS のソケットだけの形
#[cfg(all(test, target_os = "macos"))]
mod conn_close_tests;
