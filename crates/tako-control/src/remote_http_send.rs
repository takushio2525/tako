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

use std::cell::Cell;
use std::io;
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpStream};
use std::time::Duration;

use crate::platform::local_endpoint::{self, Endpoint};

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
}

impl SendConfig {
    /// 今のプロセスの形（A/B の門と注入を引く。daemon は起動時に 1 回だけ呼ぶ）
    pub fn current() -> Self {
        Self::for_arm(
            issue3056_legacy(),
            injected_stall().unwrap_or(HTTP_SEND_STALL),
        )
    }

    /// 腕と期限を指定して作る
    pub fn for_arm(legacy: bool, stall: Duration) -> Self {
        Self { legacy, stall }
    }
}

thread_local! {
    /// このスレッドが書いた直近の応答が送信の期限で見切られたか（[`respond`] が立て、[`serve`] が読む）。
    /// ハンドラは要求を受けたワーカーのスレッドで応答を書く（`remote.rs` の `serve_http_requests`）ので、
    /// 印をスレッドに持たせれば応答の書き手すべてへ見張りを引き回さずに済む
    static STALLED: Cell<bool> = const { Cell::new(false) };
}

/// 応答を書く（remote daemon の HTTP 応答の送り口は**ここ 1 か所**。番犬が名指す）。
///
/// 送信の期限で見切られたら印を立てて `Ok` を返す（見切った接続は [`serve`] が畳み、呼び手の
/// `dispatch_one` が audit.log へ残す = 個々の書き手は期限切れを知らなくてよい）。それ以外はそのまま返す
pub fn respond<R: io::Read>(
    request: tiny_http::Request,
    response: tiny_http::Response<R>,
) -> io::Result<()> {
    match request.respond(response) {
        Err(e) if is_send_stall(&e) => {
            STALLED.with(|s| s.set(true));
            Ok(())
        }
        other => other,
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

/// 1 本の要求の送信の見張り（引き当てたソケットの複製を要求の間だけ持つ）
struct Armed {
    sock: Option<TcpStream>,
}

/// 受け入れた接続のソケットを引き当てて送信の期限を当てる（引き当てられなければ何もしない）
fn arm(endpoint: &Endpoint, peer: Option<SocketAddr>, cfg: &SendConfig) -> Armed {
    // 前の要求の印を持ち越さない（期限切れの後に panic した要求など）
    STALLED.with(|s| s.set(false));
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
    Armed {
        sock: sock.filter(|s| s.set_write_timeout(Some(cfg.stall)).is_ok()),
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
