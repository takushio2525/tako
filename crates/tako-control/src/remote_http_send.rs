//! remote daemon の `/ws` 以外の HTTP 応答の送信の期限（#3056）
//!
//! ## 何が起きていたのか
//!
//! HTTP ワーカー（`remote.rs` の `remote-http-<n>`・既定 4 本）は応答をその場で書き、書き終えるか失敗するまで
//! 戻らない。#3047 は `/ws` の upgrade 後のソケットにだけ送信の期限を当てたので、unix の通常の応答には期限が
//! 無かった（Windows は待ち受けに当てた期限を受け入れた接続が受け継ぐ。macOS は受け継がない = 実測）。
//! スマホが動画・ダウンロード（`remote_files::respond_file` がファイルを読みながら書き出す）の途中で、
//! 接続を閉じずに読むのをやめると、その応答を書くワーカーが止まり続け、4 本そろうと daemon がすべての要求
//! （ペイン一覧・`/api/health`・`/ws` のアップグレード・承認）に答えなくなった。
//!
//! ## いまの形
//!
//! - **要求の頭で期限を当てる**（[`serve`]）: `/ws` 以外の要求は、ハンドラへ渡す前に受け入れた接続のソケットを
//!   接続の 4 つ組から引き当て（境界 B4 `platform::local_endpoint::adopt_upgraded_socket`。#3047 と同じ口）、
//!   送信の期限 [`HTTP_SEND_STALL`]（= `remote_ws_feed::WS_WRITE_STALL` の 30 秒。**送信が 1 バイトも進まない時間**の
//!   上限で、応答を書き終えるまでの時間ではない）を当てる。期限はソケットに付くので tiny_http の書き込みにも効き、
//!   読まない相手への書き込みは期限で失敗してワーカーが戻る。ゆっくりでも読み進める相手は 1 回の書き込みごとに
//!   期限が数え直されるので切らない
//! - **見切った接続は畳む**: tiny_http は書き込みが失敗しても接続を閉じない（相手は足りない本文を待ち続け、
//!   同じ接続の次の応答は途中で切れた本文の後ろへ続く）。応答の送り口 [`respond`] が期限切れを拾い、[`serve`] が
//!   引き当てたソケットを `shutdown` で畳む（相手は EOF を見て取り直す = `<video>` は Range で取り直す）。
//!   呼び手（`remote.rs` の `dispatch_one`）は audit.log へ経路だけを残す（クエリ = ファイルのパスは載せない）
//! - Windows は #3047 で待ち受けに当てた期限を受け入れた接続が受け継ぐので、もとから効いている
//!   （引き当てない = 畳む口は無い。期限の振る舞いは変えない）。UDS（`TAKO_REMOTE_ENDPOINT=unix`）は相手の名前が
//!   無く 4 つ組で引き当てられない（既知の制約。`/ws` と同じ）
//!
//! A/B（`TAKO_3056_LEGACY=1`）は修正前の形 = 期限を当てない。期限の注入（`TAKO_3056_SEND_STALL_MS`）と A/B の env は
//! 検証プロセスの門（`tako_core::paths::is_verification_process`）の内側でだけ読む。
//! 番犬は `tests/issue3056_http_send_stall_watchdog.rs`。

use std::cell::{Cell, RefCell};
use std::io::{self, Write as _};
use std::net::{Ipv4Addr, Shutdown, SocketAddr};
use std::rc::Rc;
use std::time::Duration;

use crate::platform::local_endpoint::{self, AdoptedSocket, Endpoint};

/// #3056 の A/B の env（`1` = 修正前の形 = 期限を当てない）
pub const ISSUE3056_LEGACY_ENV: &str = "TAKO_3056_LEGACY";

/// 送信の期限を縮める注入（ミリ秒。実経路の検証で 30 秒を待たないため）。検証プロセスの外では読まない
pub const SEND_STALL_ENV: &str = "TAKO_3056_SEND_STALL_MS";

/// 送信の期限 = **送信が 1 バイトも進まない時間**の上限。`/ws` の [`crate::remote_ws_feed::WS_WRITE_STALL`] と
/// 同じ値・同じ意味（根拠はそちら: 中継は 32 KB ずつ読むので 2 KB/s あれば 16 秒に 1 回は進む・
/// TCP の再送の待ち 5 回ぶん約 31 秒より短く切らない）
pub const HTTP_SEND_STALL: Duration = crate::remote_ws_feed::WS_WRITE_STALL;

/// #3056 の A/B が立っているか（**門はここ 1 か所**。検証プロセスの外では常に false = 本番では効かない）
pub fn issue3056_legacy() -> bool {
    tako_core::paths::is_verification_process()
        && matches!(
            std::env::var(ISSUE3056_LEGACY_ENV).ok().as_deref(),
            Some("1" | "true" | "on")
        )
}

/// 注入された期限（検証プロセスで [`SEND_STALL_ENV`] に正の整数があるときだけ）
fn injected_stall() -> Option<Duration> {
    if !tako_core::paths::is_verification_process() {
        return None;
    }
    let ms: u64 = std::env::var(SEND_STALL_ENV).ok()?.trim().parse().ok()?;
    (ms > 0).then_some(Duration::from_millis(ms))
}

/// 送り出しの形（A/B の腕ごとの値）。本番は [`SendConfig::current`]、テストは [`SendConfig::for_arm`] で作る
#[derive(Clone, Debug)]
pub struct SendConfig {
    /// 修正前の形か（A/B の旧アーム = 期限を当てない）
    pub legacy: bool,
    /// 送信の期限
    pub stall: Duration,
    /// 同じ引き当てに当てる受信の期限（#3068。`remote_http_recv::RecvConfig::request_stall`。None = 当てない）。
    /// 引き当ては送信の期限のためのものなので、#3056 の旧アーム（引き当てない）では当たらない
    pub recv_stall: Option<Duration>,
}

impl SendConfig {
    /// 今のプロセスの形（A/B の門と注入を引く。daemon は起動時に 1 回だけ呼ぶ）
    pub fn current() -> Self {
        Self::for_arm(
            issue3056_legacy(),
            injected_stall().unwrap_or(HTTP_SEND_STALL),
        )
    }

    /// 腕と期限を指定して作る（受信の期限は当てない）
    pub fn for_arm(legacy: bool, stall: Duration) -> Self {
        Self {
            legacy,
            stall,
            recv_stall: None,
        }
    }

    /// 要求の頭で引き当てたソケットへ受信の期限も当てる（#3068）
    pub fn with_recv_stall(mut self, recv_stall: Option<Duration>) -> Self {
        self.recv_stall = recv_stall;
        self
    }
}

thread_local! {
    /// このスレッドが書いた直近の応答が送信の期限で見切られたか（[`respond`] が立て、[`serve`] が読む）。
    /// ハンドラは要求を受けたワーカーのスレッドで応答を書く（`remote.rs` の `serve_http_requests`）ので、
    /// 印をスレッドに持たせれば応答の書き手すべてへ見張りを引き回さずに済む
    static STALLED: Cell<bool> = const { Cell::new(false) };
    /// いまこのスレッドで捌いている要求の接続に、[`serve`] が送信の期限を当てたか（[`respond`] が
    /// 見切りの止め（[`StallGuard`]）を挟むかを決める。`serve` の外 = `/ws` の断り等では立たない）
    static GUARDED: Cell<bool> = const { Cell::new(false) };
    /// いまこのスレッドで捌いている要求の、[`serve`] が引き当てたソケット（[`abandon_request_body`] が受信側を畳む。
    /// `serve` の外・引き当てない形では None）
    static ARMED: RefCell<Option<Rc<AdoptedSocket>>> = const { RefCell::new(None) };
}

/// 要求の本文を諦めた（受信の期限切れ・読みの誤り・上限超え）ときに、ハンドラが応答の**前に**呼ぶ（#3068）。
///
/// [`serve`] が引き当てた接続の受信側を畳む。tiny_http は要求を捨てるときに残りの本文を読み切ろうとする
/// （`EqualReader` の drop。見切りの止め [`respond_guarded`] は書く前に要求を捨てるので、応答の前に読む）ので、
/// 畳まなければ止まった相手を受信の期限ぶんもう一度待ち、応答が遅れてワーカーも戻らない。畳めば残りの読みは
/// すぐ EOF で終わり、応答は書ける（送信側は開いたまま）。接続は応答の後で tiny_http が閉じる
/// （次の要求のヘッダの読みも EOF になる）。引き当てていない形（Windows・UDS・`serve` の外）では何もしない
/// （Windows の残りの読みは待ち受けから受け継いだ受信の期限で戻る）。畳んだら true
pub fn abandon_request_body() -> bool {
    ARMED.with(|a| {
        a.borrow()
            .as_ref()
            .is_some_and(|s| s.shutdown(Shutdown::Read).is_ok())
    })
}

/// いまこのスレッドで捌いている要求の接続に当たっている受信の期限（#3068。[`serve`] が引き当てたソケットの
/// SO_RCVTIMEO。引き当てていない・当てていなければ None）。断りの文と audit.log に載せる期限の値を、
/// 実際に当たっている値から取る
pub fn armed_read_timeout() -> Option<Duration> {
    ARMED.with(|a| {
        a.borrow()
            .as_ref()
            .and_then(|s| s.read_timeout().ok().flatten())
    })
}

/// いまこのスレッドで捌いている要求の、[`serve`] が引き当てた複製の fd（テスト専用。#3162 の注入の的）
#[cfg(all(test, target_os = "macos"))]
pub fn armed_fd() -> Option<i32> {
    use std::os::unix::io::AsRawFd;
    ARMED.with(|a| a.borrow().as_ref().map(|s| s.as_raw_fd()))
}

/// 応答を書く（remote daemon の HTTP 応答の送り口は**ここ 1 か所**。番犬が名指す）。
///
/// 送信の期限で見切られたら印を立てて `Ok` を返す（見切った接続は [`serve`] が畳み、呼び手の
/// `dispatch_one` が audit.log へ残す = 個々の書き手は期限切れを知らなくてよい）。それ以外はそのまま返す。
///
/// [`serve`] が期限を当てた接続は [`respond_guarded`] で書く（最初の期限切れで以後の書き込みを止める）。
/// それ以外（A/B の旧アーム・引き当てない Windows / UDS・`serve` の外）は修正前と同じ `request.respond`
pub fn respond<R: io::Read>(
    request: tiny_http::Request,
    response: tiny_http::Response<R>,
) -> io::Result<()> {
    let result = if GUARDED.with(Cell::get) {
        respond_guarded(request, response)
    } else {
        request.respond(response)
    };
    match result {
        Err(e) if is_send_stall(&e) => {
            STALLED.with(|s| s.set(true));
            Ok(())
        }
        other => other,
    }
}

/// 断りを書いて接続を畳む（#3110。`Transfer-Encoding` 付きの要求の断り = `http_transfer_encoding`）。
///
/// [`serve`] が引き当てたソケット（[`ARMED`]）で、断りを書き終えてから受信側と送信側を畳む。引き当てていない形
/// （Windows・UDS・#3056 の旧アーム・`serve` の外）では畳めず、応答の `Connection: close` だけになる。
/// 断りの本文は 100 バイトほどで送信のバッファに収まるので、見切りの止め（[`StallGuard`]）は挟まない
/// （引き当てた接続には送信の期限が当たっているので、読まない相手でも書き込みは期限で戻る）
pub fn respond_closing(
    request: tiny_http::Request,
    headers: &[tiny_http::Header],
    body: Option<&str>,
) -> io::Result<()> {
    let sock = ARMED.with(|a| a.borrow().clone());
    crate::http_transfer_encoding::respond_closing(
        request,
        headers,
        body,
        sock.as_deref().map(|s| &**s),
    )
}

/// tiny_http の `Request::respond` と同じ手順で書く（`raw_print` → `flush`・相手が閉じた誤りは握る）が、
/// 書き手を [`StallGuard`] で包む。
///
/// 包む理由: tiny_http の chunked の書き手（`chunked_transfer::Encoder`。HTTP/1.1 の 32 KB 以上の応答）は、
/// 書き込みが期限で失敗した後の drop で**同じ塊を頭から書き直し、終わりの印も書く**。そのままだと
/// ①読まない相手にはその 2 回の書き込みでそれぞれもう一度期限を待つ（ワーカーが戻るまで期限の約 3 倍）
/// ②相手が読み始めていれば、途中まで届いた塊の後ろへ書き直した塊が続き、壊れた本文が届く。
/// 最初の期限切れで以後の書き込みをその場で断れば、どちらも起きない（届くのは途中で切れた正しい頭だけ）
fn respond_guarded<R: io::Read>(
    request: tiny_http::Request,
    response: tiny_http::Response<R>,
) -> io::Result<()> {
    let version = request.http_version().clone();
    let headers = request.headers().to_vec();
    let head_only = *request.method() == tiny_http::Method::Head;
    let mut writer = StallGuard {
        inner: request.into_writer(),
        tripped: None,
    };
    let printed =
        ignore_client_closing(response.raw_print(&mut writer, version, &headers, head_only, None))
            .and_then(|()| ignore_client_closing(writer.flush()));
    // 見切った事実を先に返す（後に続いた書き込みは止めた側の誤りなので、そちらで上書きしない）
    match writer.tripped {
        Some(kind) => Err(io::Error::from(kind)),
        None => printed,
    }
}

/// 相手が閉じた誤りは成功として扱う（tiny_http の `Request::respond` と同じ集合）
fn ignore_client_closing(result: io::Result<()>) -> io::Result<()> {
    result.or_else(|e| match e.kind() {
        io::ErrorKind::BrokenPipe
        | io::ErrorKind::ConnectionAborted
        | io::ErrorKind::ConnectionRefused
        | io::ErrorKind::ConnectionReset => Ok(()),
        _ => Err(e),
    })
}

/// 最初の期限切れで以後の書き込みを断る書き手の包み（[`respond_guarded`] の説明）
struct StallGuard<W> {
    inner: W,
    /// 期限で見切った（以後の書き込みは下へ流さない）
    tripped: Option<io::ErrorKind>,
}

impl<W: io::Write> StallGuard<W> {
    fn pass<T>(&mut self, op: impl FnOnce(&mut W) -> io::Result<T>) -> io::Result<T> {
        if let Some(kind) = self.tripped {
            return Err(io::Error::from(kind));
        }
        let result = op(&mut self.inner);
        if let Err(e) = &result {
            if is_send_stall(e) {
                self.tripped = Some(e.kind());
            }
        }
        result
    }
}

impl<W: io::Write> io::Write for StallGuard<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.pass(|w| w.write(buf))
    }

    fn flush(&mut self) -> io::Result<()> {
        self.pass(|w| w.flush())
    }
}

/// 送信の期限切れか（unix の `SO_SNDTIMEO` は EAGAIN = `WouldBlock`、Windows は WSAETIMEDOUT = `TimedOut`）
fn is_send_stall(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
    )
}

/// 期限で見切った応答（[`serve`] の戻り値）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stalled {
    /// 見切った接続をどうしたか
    pub close: Close,
}

/// 見切った接続の畳み方（audit.log の `close` に [`Close::code`] で載る）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Close {
    /// 畳んだ（相手は届いていた分のあと EOF を見る）
    Closed,
    /// 受け入れた接続を引き当てていない（Windows・UDS・引き当て損ね）= 相手が閉じるまで残る
    NotAdopted,
    /// `shutdown` が失敗した（OS のエラー番号。相手が先に切った = ENOTCONN など）
    Failed(Option<i32>),
}

impl Close {
    /// audit.log 用の短い識別子
    pub fn code(&self) -> String {
        match self {
            Self::Closed => "closed".to_string(),
            Self::NotAdopted => "not_adopted".to_string(),
            Self::Failed(Some(n)) => format!("shutdown_failed:{n}"),
            Self::Failed(None) => "shutdown_failed".to_string(),
        }
    }
}

/// `/ws` 以外の要求を 1 本捌く: 受け入れた接続へ送信の期限を当ててから `handle` へ渡し、
/// 応答が期限で見切られていたら接続を畳んで `Some` を返す
pub fn serve(
    request: tiny_http::Request,
    endpoint: &Endpoint,
    cfg: &SendConfig,
    handle: impl FnOnce(tiny_http::Request),
) -> Option<Stalled> {
    let armed = arm(endpoint, request.remote_addr().copied(), cfg);
    handle(request);
    armed.finish()
}

/// 1 本の要求の送信の見張り（引き当てたソケットの複製を要求の間だけ持つ。同じ複製を [`ARMED`] にも置く = #3068）。
/// 複製は要求の終わりに閉じる。ほかのワーカーの走査と重ならないように閉じるのは [`AdoptedSocket`] の drop（#3162）
struct Armed {
    sock: Option<Rc<AdoptedSocket>>,
}

/// 受け入れた接続のソケットを引き当てて送信の期限を当てる（引き当てられなければ何もしない）
fn arm(endpoint: &Endpoint, peer: Option<SocketAddr>, cfg: &SendConfig) -> Armed {
    // 前の要求の印を持ち越さない（期限切れの後に panic した要求など）
    STALLED.with(|s| s.set(false));
    GUARDED.with(|g| g.set(false));
    if cfg.legacy {
        // A/B の旧アーム: 修正前の形 = 期限を当てない
        return Armed { sock: None };
    }
    let sock = match (endpoint, peer) {
        (Endpoint::Loopback(port), Some(peer)) => local_endpoint::adopt_upgraded_socket(
            SocketAddr::from((Ipv4Addr::LOCALHOST, *port)),
            peer,
        ),
        _ => None,
    };
    let sock = sock.filter(|s| s.set_write_timeout(Some(cfg.stall)).is_ok());
    // #3068: 同じ引き当てに受信の期限も当てる（本文の読み・tiny_http が要求を捨てるときの残りの本文の読み・
    // 同じ接続の次の要求のヘッダの読み。macOS は待ち受けの期限を受け入れた接続が受け継がないので要求ごとに当てる）
    if let (Some(s), Some(recv)) = (&sock, cfg.recv_stall) {
        let _ = s.set_read_timeout(Some(recv));
    }
    // 期限を当てた接続だけ、送り口が見切りの止めを挟む（Windows・UDS は修正前と同じ書き方のまま）
    GUARDED.with(|g| g.set(sock.is_some()));
    let sock = sock.map(Rc::new);
    ARMED.with(|a| *a.borrow_mut() = sock.clone());
    Armed { sock }
}

impl Drop for Armed {
    fn drop(&mut self) {
        // 要求の外（`/ws` の断り等）の応答へ止めを持ち越さない（ハンドラが panic しても戻す）
        GUARDED.with(|g| g.set(false));
        // 引き当てたソケットの複製を要求の外へ持ち越さない（#3068）
        ARMED.with(|a| a.borrow_mut().take());
    }
}

impl Armed {
    /// 応答を書き終えた後に呼ぶ。期限で見切られていたら接続を畳む
    fn finish(self) -> Option<Stalled> {
        if !STALLED.with(|s| s.replace(false)) {
            return None;
        }
        // 途中で切れた本文の後ろへ次の応答を続けさせない・相手に足りない本文を待たせない
        let close = match &self.sock {
            None => Close::NotAdopted,
            Some(s) => match s.shutdown(Shutdown::Both) {
                Ok(()) => Close::Closed,
                Err(e) => Close::Failed(e.raw_os_error()),
            },
        };
        Some(Stalled { close })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn issue3056_期限切れの種類だけを拾う() {
        assert!(is_send_stall(&io::Error::from(io::ErrorKind::WouldBlock)));
        assert!(is_send_stall(&io::Error::from(io::ErrorKind::TimedOut)));
        // 相手が閉じた（tiny_http が握り潰す）・ほかの失敗は期限切れではない
        for kind in [
            io::ErrorKind::BrokenPipe,
            io::ErrorKind::ConnectionReset,
            io::ErrorKind::Other,
        ] {
            assert!(!is_send_stall(&io::Error::from(kind)), "{kind:?}");
        }
    }

    #[test]
    fn issue3056_期限は_ws_と同じ30秒() {
        assert_eq!(HTTP_SEND_STALL, crate::remote_ws_feed::WS_WRITE_STALL);
        assert_eq!(HTTP_SEND_STALL, Duration::from_secs(30));
        let cfg = SendConfig::for_arm(false, Duration::from_millis(250));
        assert!(!cfg.legacy);
        assert_eq!(cfg.stall, Duration::from_millis(250));
    }

    #[test]
    fn issue3056_畳み方の記録はファイルのパスを含まない短い識別子() {
        assert_eq!(Close::Closed.code(), "closed");
        assert_eq!(Close::NotAdopted.code(), "not_adopted");
        assert_eq!(Close::Failed(Some(57)).code(), "shutdown_failed:57");
        assert_eq!(Close::Failed(None).code(), "shutdown_failed");
    }

    /// 決まったバイト数を受けた所で 1 回だけ期限切れ（`WouldBlock`）を返し、その後はすべて受ける書き手
    /// （送り手が期限で見切った直後に、読み手が読み始めた形）
    struct Stutter {
        got: Vec<u8>,
        budget: usize,
        stalled: bool,
    }

    impl io::Write for Stutter {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            if !self.stalled && self.budget == 0 {
                self.stalled = true;
                return Err(io::ErrorKind::WouldBlock.into());
            }
            let n = if self.stalled {
                buf.len()
            } else {
                buf.len().min(self.budget)
            };
            if !self.stalled {
                self.budget -= n;
            }
            self.got.extend_from_slice(&buf[..n]);
            Ok(n)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// tiny_http の本物の応答の書き出し（`Response::raw_print`。HTTP/1.1 の 32 KB 以上は chunked）を、
    /// 塊の途中で 1 回だけ期限切れを返す書き手へ書く。`guard` なら [`StallGuard`] で包む
    fn print_with_stutter(body: &[u8], budget: usize, guard: bool) -> (Vec<u8>, io::Result<()>) {
        let response = tiny_http::Response::from_data(body.to_vec());
        let version = tiny_http::HTTPVersion(1, 1);
        let mut out = Stutter {
            got: Vec::new(),
            budget,
            stalled: false,
        };
        let result = if guard {
            let mut w = StallGuard {
                inner: &mut out,
                tripped: None,
            };
            response.raw_print(&mut w, version, &[], false, None)
        } else {
            response.raw_print(&mut out, version, &[], false, None)
        };
        (out.got, result)
    }

    /// CI の macOS で一度落ちた形（`issue3056_ゆっくりでも読み進める…` の本文が途中で壊れた）を決定的に再現する。
    /// tiny_http の chunked の書き手（`chunked_transfer::Encoder`）は、書き込みが期限で失敗した後の drop で
    /// 同じ塊を頭から書き直し、終わりの印も書く。止め（`StallGuard`）があれば、届くのは正しい頭だけ。
    /// 止めの無い形の主張は依存の振る舞いの記録: tiny_http / chunked_transfer がこれをしなくなったら落ちる
    /// （そのときは止めが要らなくなったかを見直す）
    #[test]
    fn issue3056_見切った後は塊を書き直さず届くのは正しい頭だけ() {
        let body: Vec<u8> = (0..100_000u32).map(|i| (i % 251) as u8).collect();
        let (full, ok) = print_with_stutter(&body, usize::MAX, true);
        assert!(ok.is_ok());
        assert!(
            String::from_utf8_lossy(&full).contains("Transfer-Encoding: chunked"),
            "100 KB の応答は chunked で書かれる（確かめの前提）"
        );
        // 塊の途中（頭 + 数個の塊の後ろの半端な位置）で見切る
        let budget = 50_003;
        let (guarded, result) = print_with_stutter(&body, budget, true);
        assert_eq!(
            result.map_err(|e| e.kind()),
            Err(io::ErrorKind::WouldBlock),
            "見切りは送り口へ期限切れとして返る"
        );
        assert_eq!(guarded.len(), budget, "見切った後に 1 バイトも書いていない");
        assert!(
            full.starts_with(&guarded),
            "止めのある形で届くのは正しい頭だけ"
        );
        let (unguarded, _) = print_with_stutter(&body, budget, false);
        assert!(
            unguarded.len() > budget && !full.starts_with(&unguarded),
            "止めの無い形は見切った後に塊を書き直して本文が壊れる（{} バイト）",
            unguarded.len()
        );
    }

    #[test]
    fn issue3056_注入と_ab_は検証プロセスの中でだけ読む() {
        // env を書き換えるので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(issue3056_注入と_ab_は検証プロセスの中でだけ読む)
        {
            return;
        }
        // テストプロセスは検証プロセス（門の内側）
        assert!(tako_core::paths::is_verification_process());
        std::env::remove_var(ISSUE3056_LEGACY_ENV);
        std::env::remove_var(SEND_STALL_ENV);
        let cfg = SendConfig::current();
        assert!(!cfg.legacy);
        assert_eq!(cfg.stall, HTTP_SEND_STALL);

        std::env::set_var(ISSUE3056_LEGACY_ENV, "1");
        std::env::set_var(SEND_STALL_ENV, "1500");
        let cfg = SendConfig::current();
        assert!(cfg.legacy);
        assert_eq!(cfg.stall, Duration::from_millis(1500));

        // 解釈できない・0 の注入は既定へ倒す（期限を外す口にしない）
        for bad in ["0", "", "abc", "-5"] {
            std::env::set_var(SEND_STALL_ENV, bad);
            assert_eq!(SendConfig::current().stall, HTTP_SEND_STALL, "{bad:?}");
        }
    }
}
