//! remote デーモンのローカルエンドポイント（抽象境界 B4）
//!
//! `tako remote serve` のデーモンは「同一マシンからのみ到達できるローカル HTTP
//! エンドポイント」を張り、`tailscale serve` がそれを tailnet へプロキシする。
//! この「ローカルエンドポイント」の実体だけがプラットフォームで異なる…
//! **はずだったが、実測では同じ macOS の中でも tailscaled の導入形態で変わる**（#1038）。
//!
//! - ループバック TCP（`127.0.0.1:<エフェメラルポート>`）= **既定**。
//!   どの tailscaled 変種でも dial できる唯一の形（#1038 / #971）
//! - Unix domain socket（0600）= unix のみの互換経路。`TAKO_REMOTE_ENDPOINT=unix` で選ぶ。
//!   別 OS ユーザーは接続自体が不能になるので分離は強いが、**サンドボックス版の
//!   tailscaled（macOS の GUI 版 Tailscale.app のシステム拡張）は unix socket を
//!   一切 dial できない**ため、その環境では全リクエストが 502 になる
//!
//! ## ループバック TCP の接続元検証（#841 / FR-6.18）
//!
//! TCP は「同一マシンの別ユーザー / 別プロセスも接続できる」。UDS がカーネルで
//! 強制していた同一ユーザー限定がここでは効かないため、`X-Forwarded-For` を
//! identity の根拠として信じる層①（`remote_auth`）には偽装の余地があった。
//! そこで **XFF を読む前に接続元プロセスを引き当てて検証する**（[`verify_peer`]）。
//! 判断材料は 2 つで、どちらも取れなければ**拒否側へ倒す**:
//!
//! 1. **所有者ゲート**（カーネルが答える事実。名前と違って詐称できない）:
//!    接続元ソケットの所有ユーザーが自分自身か root であること。
//!    これで UDS 0600 が持っていた「別 OS ユーザーを排除する」性質が戻る。
//!    **Windows はソケットの所有者を引く手段が無い**ので、この段は強制できない
//!    （[`owner_check_kind`] が `unavailable` を返す。残存リスクは脅威モデル参照）
//! 2. **実行ファイルゲート**: 接続元の実行ファイル名が tailscale デーモンのものであること
//!    （[`looks_like_tailscale_daemon`]）。名前は `procinfo::image_name` で引く。
//!    Windows の `OpenProcess` で開けない接続元（LocalSystem の tailscaled）は在籍表の
//!    名前へ落とす（#2773）。名前しか見ない段なので、引き元が変わってもゲートの強さは同じ
//!
//! 接続元の pid は `procinfo::loopback_tcp_peer` が 4 つ組から引く。**macOS 27 ではソケット表
//! （`pcblist_n`）が呼び手自身のソケットしか返さず**、root の tailscaled も App Store 版の拡張も
//! 引けずに serve 経由が全部 `peer_unresolved` になった（#3010）。表で引けなければ Apple 署名の
//! `/usr/bin/nettop` で同じ 4 つ組の持ち主を引き、所有者ゲートの uid はその pid の実効 uid にする。
//! 引き元が変わっても 2 つのゲートは同じで、どちらでも引けなければ拒否のまま
//!
//! **分岐はプラットフォームではなくエンドポイントの形**で行う。`TAKO_REMOTE_ENDPOINT=unix`
//! を明示した UDS 経路は、同一ユーザー限定をカーネルが強制しているので検証を通さない。
//!
//! 併せて ①バインドは 127.0.0.1 限定（LAN へは出さない）②ポートは毎回
//! エフェメラル ③管理 API は `X-Forwarded-For` が付いていると常に拒否、を維持する。
//!
//! 呼び出し側（`remote.rs`）はこのモジュールだけを見る。`cfg` はこのファイルの内側に閉じる。

use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub use tako_core::platform::procinfo::{ImageName, ImageNameSource, LoopbackPeer, PeerLookup};

/// ループバック TCP の接続先は常に 127.0.0.1（LAN へは出さない）
const LOOPBACK: Ipv4Addr = Ipv4Addr::LOCALHOST;
/// 生存確認の接続タイムアウト。ローカルなので短くてよい
const PROBE_TIMEOUT: Duration = Duration::from_millis(500);

/// 待ち受けの形（bind する前の指定）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EndpointSpec {
    /// Unix domain socket（unix のみ）
    Unix(PathBuf),
    /// 127.0.0.1 のエフェメラルポート
    Loopback,
}

/// 待ち受け中のエンドポイント（bind して確定した実体）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Endpoint {
    Unix(PathBuf),
    Loopback(u16),
}

impl Endpoint {
    /// 人間向けの表示（status / ログ用）。`tailscale serve` の target 表現とは別物
    pub fn describe(&self) -> String {
        match self {
            Self::Unix(p) => format!("unix:{}", p.display()),
            Self::Loopback(port) => format!("127.0.0.1:{port}"),
        }
    }

    /// 種別の短い識別子（JSON 応答用）
    pub fn kind_str(&self) -> &'static str {
        match self {
            Self::Unix(_) => "unix",
            Self::Loopback(_) => "loopback-tcp",
        }
    }

    /// ループバック TCP のポート（UDS なら None）
    pub fn port(&self) -> Option<u16> {
        match self {
            Self::Loopback(p) => Some(*p),
            Self::Unix(_) => None,
        }
    }

    /// UDS のパス（TCP なら None）
    pub fn socket_path(&self) -> Option<&Path> {
        match self {
            Self::Unix(p) => Some(p.as_path()),
            Self::Loopback(_) => None,
        }
    }
}

/// エンドポイントで既に別のデーモンが待ち受けているか。
/// 「接続できる = 生きている」「接続できない = stale」の判定に使う
pub fn probe_alive(endpoint: &Endpoint) -> bool {
    match endpoint {
        Endpoint::Loopback(port) => {
            TcpStream::connect_timeout(&SocketAddr::from((LOOPBACK, *port)), PROBE_TIMEOUT).is_ok()
        }
        Endpoint::Unix(path) => imp::probe_alive_unix(path),
    }
}

/// デーモン側の待ち受けを開始する。UDS は同一ユーザーのみ到達できるよう保護する。
/// 返り値の `Endpoint` が確定した実体（ループバックはここでポートが決まる）。
///
/// Windows のループバック TCP は待ち受けのソケットに**送信の期限**（`remote_ws_feed::listener_send_stall`。
/// #3047）を当てる。受け入れた接続はこの値を受け継ぐ（単体テスト
/// `issue3047_windowsは待ち受けの送信の期限を受け入れた接続が受け継ぐ`）ので、upgrade 後のソケットを
/// 引き当てられない Windows でも、相手が読まなくなった `/ws` とほかの HTTP 応答への書き込みは期限で戻る。
/// **unix は当てない**: macOS は受け入れた接続が受け継がない（実測。単体テスト
/// `issue3047_macosは待ち受けの送信の期限を受け継がない`）ので、[`adopt_upgraded_socket`] で引き当てた
/// ソケットへ当て直す（`/ws` は upgrade 後・ほかの要求は要求の頭 = `remote_http_send::serve`。#3056）
///
/// 受信の期限（#3068）も同じ形: Windows は待ち受けへ当てて受け入れた接続へ受け継がせ（単体テスト
/// `issue3068_windowsは待ち受けの受信の期限を受け入れた接続が受け継ぐ`）、unix は当てない（受け入れた接続の見張り
/// `remote_http_recv::ConnWatch` と、要求の頭で引き当てたソケットへの当て直し = `remote_http_send::serve`）
pub fn bind(spec: &EndpointSpec) -> io::Result<(tiny_http::Server, Endpoint)> {
    bind_with_stalls(
        spec,
        crate::remote_ws_feed::listener_send_stall(),
        crate::remote_http_recv::listener_recv_stall(),
    )
}

/// [`bind`] の本体（送信の期限だけを引数で受ける = テストが腕を選べる。受信の期限は当てない）
pub fn bind_with_send_stall(
    spec: &EndpointSpec,
    send_stall: Option<Duration>,
) -> io::Result<(tiny_http::Server, Endpoint)> {
    bind_with_stalls(spec, send_stall, None)
}

/// [`bind`] の本体（送信・受信の期限を引数で受ける = テストが腕を選べる）
pub fn bind_with_stalls(
    spec: &EndpointSpec,
    send_stall: Option<Duration>,
    recv_stall: Option<Duration>,
) -> io::Result<(tiny_http::Server, Endpoint)> {
    match spec {
        EndpointSpec::Loopback => {
            // ポート 0 = OS にエフェメラルポートを選ばせる。バインドは 127.0.0.1 限定
            let server = bind_loopback(0, send_stall, recv_stall)
                .map_err(|e| io::Error::other(format!("remote API サーバーを起動できない: {e}")))?;
            let port = server
                .server_addr()
                .to_ip()
                .map(|a| a.port())
                .ok_or_else(|| io::Error::other("待ち受けポートを取得できない"))?;
            remember_rebind_recv_stall(port, recv_stall);
            Ok((server, Endpoint::Loopback(port)))
        }
        EndpointSpec::Unix(path) => {
            let server = imp::bind_unix(path)?;
            Ok((server, Endpoint::Unix(path.clone())))
        }
    }
}

/// 127.0.0.1 の `port`（0 = エフェメラル）で待ち受ける。tiny_http::Server::http と同じ bind をここで行い、
/// 期限を当ててから渡す（[`bind`] と [`rebind_same`] の 1 実装）。bind の誤りは OS の番号のまま返す
/// （張り直しの記録が `EADDRINUSE` 等の名前で残せるように。起動の文言は呼び手 [`bind`] が付ける）
fn bind_loopback(
    port: u16,
    send_stall: Option<Duration>,
    recv_stall: Option<Duration>,
) -> io::Result<tiny_http::Server> {
    let listener = std::net::TcpListener::bind(SocketAddr::from((LOOPBACK, port)))?;
    if let Some(stall) = send_stall {
        imp::prepare_listener_send_stall(&listener, stall)
            .map_err(|e| io::Error::new(e.kind(), format!("送信の期限を当てられない: {e}")))?;
    }
    if let Some(stall) = recv_stall {
        imp::prepare_listener_recv_stall(&listener, stall)
            .map_err(|e| io::Error::new(e.kind(), format!("受信の期限を当てられない: {e}")))?;
    }
    tiny_http::Server::from_listener(listener, None).map_err(|e| io::Error::other(e.to_string()))
}

/// 最初の bind で待ち受けへ当てた受信の期限（ポートごと。#3068）。持ち手が無く同じポートへ張り直すとき
/// （[`rebind_same`] = Windows）も同じ値を当てる。張り直しの呼び手（`remote_accept`）は送信の期限だけを持つので、
/// 受信の期限はここで引き継ぐ（登録するのは remote daemon の待ち受け = [`bind`] だけ。MCP の HTTP は
/// `bind` を通らない = 当てない）
static REBIND_RECV_STALL: std::sync::Mutex<Vec<(u16, Duration)>> =
    std::sync::Mutex::new(Vec::new());

fn remember_rebind_recv_stall(port: u16, stall: Option<Duration>) {
    let mut table = REBIND_RECV_STALL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    table.retain(|(p, _)| *p != port);
    if let Some(stall) = stall {
        table.push((port, stall));
    }
}

fn rebind_recv_stall(port: u16) -> Option<Duration> {
    REBIND_RECV_STALL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .find(|(p, _)| *p == port)
        .map(|(_, stall)| *stall)
}

// --- 待ち受けの持ち手と張り直し（#3060）------------------------------------------
// tiny_http の受け入れのスレッドは accept(2) の誤りを 1 回受けると止まり、待ち受けのソケットを閉じる
// （`tiny_http-0.12.0/src/lib.rs` の accept のループ）。panic で居なくなったときも、巻き戻しで同じソケットを閉じる。
// tiny_http は受け入れた接続を外から渡す口を持たないので、daemon は**待ち受けのソケットの複製（持ち手）**を
// 持っておき、受け入れのスレッドが居なくなったら持ち手から同じソケットの新しい Server を立て直す
// （`remote_accept`）。持ち手が開いている間ソケットは閉じないので、ポートもパスも変わらず
// （port ファイル・tailscale serve の向き先はそのまま）、その間に来た接続は待ち行列で待つ

/// 待ち受けのソケットの複製（#3060）。これが開いている間、待ち受けは閉じない
pub struct ListenerKeeper {
    inner: imp::Keeper,
}

/// tiny_http の Server の受け入れのスレッドの見張り（#3060）。誤りで抜けても panic で巻き戻っても、スレッドの側が
/// 印を立てる（`tiny_http::AcceptThread`。写しに足した口。#3147）
pub struct ListenerWatch {
    inner: imp::Watch,
}

/// tiny_http の Server が持っている待ち受けのソケットを引き当て、持ち手（複製）と見張りを返す（#3060）。
///
/// - unix: 開いている fd を列挙し、待ち受けのソケット（`SO_ACCEPTCONN`）で自分側の名前が `endpoint` と同じものを
///   `F_DUPFD_CLOEXEC` で複製する（[`adopt_upgraded_socket`] と同じ引き当て方。待ち受けの名前を持つ待ち受けの
///   ソケットは 1 つしかない）
/// - Windows: **引き当てない（None）**。ハンドルを列挙する口が無い（[`adopt_upgraded_socket`] と同じ理由）。
///   呼び手は誤りを受けたら同じポートへ張り直す（[`rebind_same`]）
///
/// `server` は見張る相手（その待ち受けの受け入れのスレッドを持つ Server）
pub fn adopt_listener(
    server: &tiny_http::Server,
    endpoint: &Endpoint,
) -> Option<(ListenerKeeper, ListenerWatch)> {
    imp::adopt_listener(server, endpoint).map(|(keeper, watch)| {
        (
            ListenerKeeper { inner: keeper },
            ListenerWatch { inner: watch },
        )
    })
}

impl ListenerKeeper {
    /// 持ち手をもう 1 本複製し、同じソケットで新しい tiny_http の Server を立てる（受け入れのスレッドも新しくなる）。
    /// 複製の fd が要るので、fd 表が満杯なら EMFILE で失敗する（呼び手は間を置いてやり直す）
    pub fn spawn_server(&self) -> io::Result<(tiny_http::Server, ListenerWatch)> {
        self.prepare_server()?.start()
    }

    /// [`Self::spawn_server`] の前半: 持ち手を複製するだけで、受け入れのスレッドはまだ立てない（#3067）。
    /// 監督は複製の後・スレッドを立てる前に記録の 1 行を書く（立てた直後のスレッドの accept が、待ち行列に溜まった
    /// 接続のために、予備を手放して空いた fd を先に取ってしまうので）
    pub fn prepare_server(&self) -> io::Result<PreparedServer> {
        let (listener, held) = imp::clone_for_server(&self.inner)?;
        Ok(PreparedServer { listener, held })
    }
}

/// 持ち手から複製した、受け入れのスレッドをまだ立てていない待ち受け（[`ListenerKeeper::prepare_server`]）
pub struct PreparedServer {
    listener: tiny_http::Listener,
    held: imp::HeldFd,
}

impl PreparedServer {
    /// 受け入れのスレッドを立てて Server にする（tiny_http はスレッドを立てられないと panic する。呼び手が受け止める）
    pub fn start(self) -> io::Result<(tiny_http::Server, ListenerWatch)> {
        let (server, inner) = imp::start_server(self.listener, self.held)?;
        Ok((server, ListenerWatch { inner }))
    }
}

/// 見張っている受け入れのスレッドがまだ居るか（`Some(false)` = 居なくなった）。
/// この OS では見られないなら None（Windows）。
///
/// **待ち受けの fd へは触れない**（#3147。スレッドの側が立てた印を読むだけ）: macOS は、閉じる fd の上で別の
/// スレッドが syscall の途中だと、持ち手と共有しているソケット本体を排出中にして二度と戻さない。修正前は
/// 250 ms ごとに `getsockname` / `getpeername` を当てていた（[`listener_fd_alive`]）ので、受け入れのスレッドが
/// 抜ける瞬間と重なると、持ち手からの張り直しが効かなくなりえた
pub fn listener_alive(watch: &ListenerWatch) -> Option<bool> {
    imp::listener_alive(&watch.inner)
}

/// 修正前の形の見張り（#3147 の A/B の旧アームだけが呼ぶ）: tiny_http が持つ待ち受けの fd へ syscall を当てて、
/// 閉じたかを見る
pub fn listener_fd_alive(watch: &ListenerWatch) -> Option<bool> {
    imp::listener_fd_alive(&watch.inner)
}

/// テスト専用の注入（#3147。待ち受けの fd に当てた syscall の途中を引き伸ばす）
#[cfg(all(test, unix))]
pub use imp::stretch;

/// 見張りが作られたときの、tiny_http が持つ待ち受けの fd（テスト専用。注入の的）
#[cfg(all(test, unix))]
pub fn watched_fd(watch: &ListenerWatch) -> i32 {
    imp::watched_fd(&watch.inner)
}

/// 持ち手が無いときに、同じ場所へ待ち受けを張り直す（#3060）。ループバックだけ（同じポート）。
/// UDS は `Unsupported`（tiny_http の Server を捨てるとパスごと消えるので、張り直さずに降りる）。
/// `send_stall` は最初の bind と同じ値を渡す（remote daemon は #3047 の期限・MCP の HTTP は None = #3067）。
/// 受信の期限は最初の [`bind`] がこのポートへ当てた値を引き継ぐ（#3068）
pub fn rebind_same(
    endpoint: &Endpoint,
    send_stall: Option<Duration>,
) -> io::Result<tiny_http::Server> {
    match endpoint {
        Endpoint::Loopback(port) => bind_loopback(*port, send_stall, rebind_recv_stall(*port)),
        Endpoint::Unix(_) => Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "UDS の待ち受けは持ち手なしには張り直せない",
        )),
    }
}

/// 待ち受けを立て直した後、捨てる前の tiny_http の Server を手放す（#3060）。
/// UDS の Server は drop でソケットのパスを消す（`tiny_http` の `impl Drop for Server`）ので、同じソケットで
/// 待ち受けている新しい Server まで繋がらなくなる。UDS は drop せずに手放す（待ち行列 1 つぶんのメモリが残る。
/// 共有の参照を 1 つ漏らすので、ほかの持ち主が手放しても drop されない）。
/// ループバックは**呼び手のスレッドで drop する**ので、待ち行列が埋まっていると返らない（下の
/// [`release_retired_detached`]）。監督（`remote_accept`）が呼ぶのは #3098 の A/B の旧アームだけ
pub fn release_retired(server: std::sync::Arc<tiny_http::Server>, endpoint: &Endpoint) {
    match endpoint {
        Endpoint::Loopback(_) => drop(server),
        Endpoint::Unix(_) => std::mem::forget(server),
    }
}

/// 張り直す前の Server をまとめて、呼び手のスレッドで待たずに手放す（#3079）。
///
/// tiny_http の Server は drop で自分の待ち受けへ繋いで受け入れのスレッドを起こそうとする
/// （`impl Drop for Server` の `TcpStream::connect`）。持ち手で同じソケットを共有しているので、待ち行列が
/// 埋まっていると（受け入れのスレッドが居ない間に相手が繋ぎ続けた）その connect は、新しい受け入れのスレッドが
/// 待ち行列を捌くまで返らない。受けのスレッドで drop すると、その新しいスレッドを立てる張り直しそのものが
/// 止まる（隔離 GUI の実測: 立て直しの試行から張り直しまで 23 秒）。ループバックは背景のスレッドで drop し、
/// スレッドを立てられなければ（まれ）その場で drop する（待つ）。UDS は drop しない（[`release_retired`] と同じ）。
/// 呼び手は監督の 3 か所: 立て直し（`revive`・#3079）・TTL の手放し（`prune_locked` = 状態の錠を持ったまま）・
/// 監督の drop（#3098）。手放す Server が 0 個ならスレッドを立てない
pub fn release_retired_detached(
    servers: Vec<std::sync::Arc<tiny_http::Server>>,
    endpoint: &Endpoint,
) {
    if servers.is_empty() {
        return;
    }
    match endpoint {
        Endpoint::Loopback(_) => {
            // 立てられなければ closure ごと drop される = その場で手放す
            let _ = std::thread::Builder::new()
                .name("tako-accept-release".into())
                .spawn(move || drop(servers));
        }
        Endpoint::Unix(_) => servers.into_iter().for_each(std::mem::forget),
    }
}

/// OS の誤りの短い名前（`EMFILE` / `ECONNABORTED` / `WSAEMFILE` 等。audit.log 用）。
/// 知らない番号は `os_error_<番号>`、OS の番号が無い誤りは `ErrorKind` の名前
pub fn os_error_name(e: &io::Error) -> String {
    match e.raw_os_error() {
        Some(n) => imp::errno_name(n).map_or_else(|| format!("os_error_{n}"), str::to_string),
        None => format!("{:?}", e.kind()),
    }
}

/// upgrade した接続・受け入れた接続のソケットを、接続の 4 つ組（自分 = `local`・相手 = `peer`）から引き当てて
/// **複製**する（#3047 / #3056）。
///
/// tiny_http の `Request::upgrade` はソケットを中身の見えない箱で返し、`Request` は受け入れたソケットを見せない
/// ので、そのままでは期限も受信の待ちも当てられない。同じ 4 つ組を持つ生きたソケットは 1 つしかない（複製は
/// 同じソケット）ので、開いているソケットから 4 つ組が一致するものを探して複製する。期限・受信の待ちは
/// ソケットに付くので、複製に当てれば箱の側・tiny_http の側の読み書きにも効く。
/// 呼び手は 2 つ: `/ws` の送り出し（`remote_ws_feed::forward`）と、`/ws` 以外の要求の頭
/// （`remote_http_send::serve`。macOS は待ち受けの期限を受け入れた接続が受け継がないので要求ごとに当てる）。
///
/// - unix: 開いている fd を列挙して `getsockname` / `getpeername` で突き合わせ、`F_DUPFD_CLOEXEC` で複製する。
///   その間は受け入れのスレッドに待ち受けを閉じさせない（`imp::FdScan`。#3147）
/// - Windows: **引き当てない（None）**。ソケットのハンドルを列挙する口が無く、総当たりで Winsock を呼ぶと
///   ソケットでない同期ハンドル（読み待ちのパイプ等）で I/O の錠を待って固まりうる。送り出しは書き手を
///   別スレッドへ出して進みを見張り（`remote_ws_feed::forward`）、相手の Close は次の書き込みの失敗で知る
/// - UDS: 相手の名前が無く 4 つ組で引き当てられないので、呼び手が呼ばない
///
/// 返すのは閉じ方を決めた包み（[`AdoptedSocket`]。#3162）。包むのは走査の札を放した後なので、札を持ったまま
/// 包みを手放す道は無い
pub fn adopt_upgraded_socket(local: SocketAddr, peer: SocketAddr) -> Option<AdoptedSocket> {
    imp::adopt_upgraded_socket(local, peer).map(AdoptedSocket::new)
}

/// #3162 の A/B の env（`1` = 修正前の形 = 引き当てた複製を、走査が終わるのを待たずに閉じる）
pub const ISSUE3162_LEGACY_ENV: &str = "TAKO_3162_LEGACY";

/// #3162 の A/B が立っているか（**門はここ 1 か所**。検証プロセスの外では常に false = 本番では効かない）
pub fn issue3162_legacy() -> bool {
    tako_core::paths::is_verification_process()
        && matches!(
            std::env::var(ISSUE3162_LEGACY_ENV).ok().as_deref(),
            Some("1" | "true" | "on")
        )
}

/// #3171 の A/B の env（`1` = 修正前の形 = tiny_http が接続の fd を、走査が終わるのを待たずに閉じる）
pub const ISSUE3171_LEGACY_ENV: &str = "TAKO_3171_LEGACY";

/// #3171 の A/B が立っているか（**門はここ 1 か所**。検証プロセスの外では常に false = 本番では効かない）。
/// 走査の側が接続の札を取らない形にする（`imp::FdScan::begin`）ので、写しの tiny_http は env を読まない
pub fn issue3171_legacy() -> bool {
    tako_core::paths::is_verification_process()
        && matches!(
            std::env::var(ISSUE3171_LEGACY_ENV).ok().as_deref(),
            Some("1" | "true" | "on")
        )
}

/// 引き当てた接続のソケットの複製（[`adopt_upgraded_socket`]）。`TcpStream` として使い、手放すと、開いている fd の
/// 走査が終わるのを待ってから閉じる（#3162）。
///
/// 待つ理由: macOS は、閉じる fd の上で別のスレッドが syscall の途中だと、複製と共有しているソケット本体を排出中に
/// して二度と戻さない（#3147 の待ち受けと同じ仕組み）。複製の番号は開いている fd の一覧に載るので、ほかのワーカーの
/// 引き当て・受信の見張りの列挙が当たる。重なると tiny_http が持つ元の接続の待つ読みが EBADF で返り、
/// keep-alive の次の要求を待てずに接続が切れた。
///
/// tiny_http が持つ元の fd 2 本を閉じる側は、写しの `RefinedTcpStream` の drop が同じように待つ（#3171）。
///
/// `try_clone` で増やさない（増えた方は待たずに閉じる）。境界の中の走査（`imp::FdScan` を持つ関数）では作らない・
/// 手放さない（走査が終わるのを自分で待って止まる）
pub struct AdoptedSocket {
    sock: std::mem::ManuallyDrop<TcpStream>,
}

impl AdoptedSocket {
    fn new(sock: TcpStream) -> Self {
        Self {
            sock: std::mem::ManuallyDrop::new(sock),
        }
    }
}

impl std::ops::Deref for AdoptedSocket {
    type Target = TcpStream;

    fn deref(&self) -> &TcpStream {
        &self.sock
    }
}

impl Drop for AdoptedSocket {
    fn drop(&mut self) {
        // SAFETY: 取り出すのはここの 1 回だけで、この後 `self.sock` には触れない
        imp::close_adopted(unsafe { std::mem::ManuallyDrop::take(&mut self.sock) });
    }
}

// --- 受け入れた接続の列挙と畳み（#3068）------------------------------------------
// tiny_http は受け入れた接続を外から見せず、要求のヘッダを期限なしで読む。macOS は待ち受けの受信の期限を受け入れた
// 接続が受け継がないので、要求の頭が届かない接続を外から畳むには、開いている fd から受け入れた接続を列挙して
// `shutdown` するしかない（`remote_http_recv::ConnWatch`）。畳むのは fd 表が満杯のとき（= 要求を送らない接続で
// 埋まったとき）なので、空いた fd を要る複製（`F_DUPFD_CLOEXEC`）ではなく、取っておいた fd への `dup2` で掴む

/// 受け入れた接続 1 本（fd と相手の名前。#3068）
pub struct AcceptedConn {
    inner: imp::Accepted,
}

impl AcceptedConn {
    /// 相手の名前（`127.0.0.1:<相手のポート>`。HTTP の要求の `remote_addr` と同じ）
    pub fn peer(&self) -> SocketAddr {
        imp::accepted_peer(&self.inner)
    }
}

/// この OS で受け入れた接続を列挙できるか（unix = true・Windows = false = ハンドルを列挙する口が無い）
pub fn can_list_accepted() -> bool {
    imp::CAN_LIST_ACCEPTED
}

/// 自分側の名前が `local`（待ち受けの名前）の、相手を持つソケット = 受け入れた接続をすべて列挙する。
/// 待ち受け自身・その持ち手は相手を持たないので入らない。fd 表が満杯でも列挙できる（`/dev/fd` を開けなければ
/// fd の soft 上限までを総当たりする）
pub fn accepted_conns(local: SocketAddr) -> Vec<AcceptedConn> {
    imp::accepted_conns(local)
        .into_iter()
        .map(|inner| AcceptedConn { inner })
        .collect()
}

/// 受け入れた接続を畳むための取っておきの fd（#3068）。fd 表が満杯でも、ここへ `dup2` して接続を掴み、
/// 4 つ組を確かめてから `shutdown` できる
pub struct CloseSlot {
    inner: imp::Slot,
}

impl CloseSlot {
    /// 取っておきの fd を 2 本取る（`/dev/null`。unix だけ。Windows は `Unsupported`）
    pub fn new() -> io::Result<Self> {
        imp::Slot::new().map(|inner| Self { inner })
    }
}

/// 受け入れた接続を両方向とも畳む（相手には EOF・tiny_http の接続ごとのスレッドは読みが 0 で戻って抜け、
/// fd 2 本とスレッドが戻る）。列挙の後に fd 番号が閉じて別のものに使い回されていても、掴んだ先の 4 つ組を
/// 確かめてから畳むので別のものは畳まない（`NotFound` を返す）。`slot` が無ければ空いた fd へ複製して畳む
/// （fd 表が満杯なら EMFILE で畳めない）
pub fn shutdown_accepted(
    conn: &AcceptedConn,
    local: SocketAddr,
    slot: Option<&CloseSlot>,
) -> io::Result<()> {
    match slot {
        Some(slot) => imp::shutdown_via_slot(&slot.inner, &conn.inner, local),
        None => match adopt_upgraded_socket(local, conn.peer()) {
            Some(sock) => sock.shutdown(std::net::Shutdown::Both),
            None => Err(io::Error::from(io::ErrorKind::NotFound)),
        },
    }
}

/// 組み立て済みの生 HTTP リクエストを送り、応答全体を文字列で返す（クライアント側）。
/// `read_timeout` が `None` のときは待ち続ける
pub fn request_raw(
    endpoint: &Endpoint,
    request: &str,
    read_timeout: Option<Duration>,
) -> io::Result<String> {
    match endpoint {
        Endpoint::Loopback(port) => {
            let mut stream =
                TcpStream::connect_timeout(&SocketAddr::from((LOOPBACK, *port)), PROBE_TIMEOUT)?;
            if let Some(t) = read_timeout {
                stream.set_read_timeout(Some(t)).ok();
            }
            roundtrip(&mut stream, request)
        }
        Endpoint::Unix(path) => imp::request_raw_unix(path, request, read_timeout),
    }
}

/// 接続済みストリームへ書いて全部読む（TCP / UDS 共通の HTTP/1.1 往復）
fn roundtrip<S: io::Read + io::Write>(stream: &mut S, request: &str) -> io::Result<String> {
    stream.write_all(request.as_bytes())?;
    stream.flush()?;
    let mut response = Vec::new();
    stream.read_to_end(&mut response)?;
    Ok(String::from_utf8_lossy(&response).into_owned())
}

/// エンドポイントのパス長上限（unix の `sun_path` 制約に由来）。
/// 制約が無いプラットフォームでは `None`
pub fn path_byte_limit() -> Option<usize> {
    imp::PATH_BYTE_LIMIT
}

/// この環境で Unix domain socket を待ち受けに使えるか
pub fn unix_supported() -> bool {
    cfg!(unix)
}

// --- 接続元プロセスの検証（#841）---

/// 検証を切って旧挙動（XFF を無条件に信じる）へ戻す A/B の逃げ道。
/// **本番で使うためのものではない**（回帰の実測と障害時の退避のみ）
const LEGACY_ENV: &str = "TAKO_841_LEGACY";
/// 追加で信頼する接続元の実行ファイル名（カンマ区切り）。
/// tailscale の導入形態は増えうるので、名前の集合を**設置場所に依らず**足せる口を残す
const TRUSTED_PEER_NAMES_ENV: &str = "TAKO_REMOTE_TRUSTED_PEER_NAMES";

/// 接続元プロセスの検証結果（#841）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeerTrust {
    /// 検証の対象外。UDS はカーネルが 0600 で同一ユーザーに限定するので、
    /// 「serve 経由の identity を信じてよい」根拠がエンドポイントの形そのものにある
    NotRequired,
    /// 信頼できる（tailscale デーモンが張った接続）。`name_from` は名前ゲートが見た名前の
    /// 引き元（在籍表へ落ちたかを診断へ残すため。#2773）。`pid_from` は接続元の pid の
    /// 引き元（ソケット表か nettop か。nettop へ落ちたかを診断へ残すため。#3010）
    Trusted {
        name_from: ImageNameSource,
        pid_from: PeerLookup,
    },
    /// 信頼できない
    Rejected(PeerReject),
}

impl PeerTrust {
    /// XFF を identity の根拠として読んでよいか
    pub fn accepts_forwarded_headers(&self) -> bool {
        !matches!(self, Self::Rejected(_))
    }

    /// 拒否理由（拒否でなければ `None`）
    pub fn reject(&self) -> Option<PeerReject> {
        match self {
            Self::Rejected(r) => Some(*r),
            _ => None,
        }
    }
}

/// 拒否の理由コード。**診断ログと status に載るのはこのコードと短い説明だけ**で、
/// ペインの内容・送信テキスト・トークンは決して載せない
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeerReject {
    /// 接続元アドレスが取れない
    NoPeerAddr,
    /// 接続元がループバックでない（127.0.0.1 限定で bind しているので本来起きない）
    NotLoopback,
    /// 接続元ソケットの所有プロセスを特定できない（既に閉じた / 表を引けない）
    Unresolved,
    /// 所有ユーザーが自分でも root でもない（= 別 OS ユーザーのプロセス）
    OwnerUntrusted,
    /// 所有プロセスの実行ファイルを読めない
    ImageUnknown,
    /// 所有プロセスが tailscale デーモンではない
    NotTailscaleDaemon,
}

impl PeerReject {
    /// ログ・JSON 用の安定した理由コード
    pub fn code(&self) -> &'static str {
        match self {
            Self::NoPeerAddr => "no_peer_addr",
            Self::NotLoopback => "not_loopback",
            Self::Unresolved => "peer_unresolved",
            Self::OwnerUntrusted => "owner_untrusted",
            Self::ImageUnknown => "image_unknown",
            Self::NotTailscaleDaemon => "not_tailscale_daemon",
        }
    }

    /// 全バリアント（[`Self::from_code`] の引き当てとテストの網羅に使う）
    pub const ALL: [Self; 6] = [
        Self::NoPeerAddr,
        Self::NotLoopback,
        Self::Unresolved,
        Self::OwnerUntrusted,
        Self::ImageUnknown,
        Self::NotTailscaleDaemon,
    ];

    /// [`Self::code`] の逆引き（知らないコードは `None`）。403 の本文と status の状態ファイルから
    /// 理由を型へ戻す（#2786）
    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|r| r.code() == code)
    }

    /// 人間向けの 1 行説明（応答本文に使う。接続元の詳細は明かさない）。daemon の表示言語で引く
    /// （#2365 の続き。日本語は以前の固定文とバイト一致）
    pub fn describe_in(&self, lang: tako_core::i18n::Lang) -> &'static str {
        use tako_core::i18n::Lang::{En, Ja};
        match (self, lang) {
            (Self::NoPeerAddr, Ja) => "接続元アドレスを取得できない",
            (Self::NoPeerAddr, En) => "cannot get the peer address",
            (Self::NotLoopback, Ja) => "接続元がループバックではない",
            (Self::NotLoopback, En) => "the peer is not on the loopback",
            (Self::Unresolved, Ja) => "接続元プロセスを特定できない",
            (Self::Unresolved, En) => "cannot identify the peer process",
            (Self::OwnerUntrusted, Ja) => "接続元プロセスの所有ユーザーが一致しない",
            (Self::OwnerUntrusted, En) => "the owner of the peer process does not match",
            (Self::ImageUnknown, Ja) => "接続元プロセスの実行ファイルを読めない",
            (Self::ImageUnknown, En) => "cannot read the executable of the peer process",
            (Self::NotTailscaleDaemon, Ja) => "接続元プロセスが tailscale デーモンではない",
            (Self::NotTailscaleDaemon, En) => "the peer process is not the tailscale daemon",
        }
    }
}

/// この接続の `X-Forwarded-For` を identity の根拠として信じてよいか（#841）。
///
/// **分岐はエンドポイントの形で行う**（プラットフォームではない）。`peer` は
/// `tiny_http::Request::remote_addr()` の値で、UDS のときは `None` になる。
///
/// 材料が 1 つでも欠けたら [`PeerTrust::Rejected`] を返す（fail-closed）。
/// 「接続が既に閉じていて所有者を引けない」も拒否側 = 攻撃者が接続を即閉じることで
/// 検証を素通りさせられない
pub fn verify_peer(endpoint: &Endpoint, peer: Option<SocketAddr>) -> PeerTrust {
    verify_peer_naming(
        endpoint,
        peer,
        tako_core::platform::procinfo::loopback_tcp_peer,
        tako_core::platform::procinfo::image_name,
    )
}

/// [`verify_peer`] の本体。`resolve` は 4 つ組から接続元プロセスを引く口で、本番は
/// `procinfo::loopback_tcp_peer`（ソケット表 → nettop の順。#3010）。`name_of` は接続元 pid の
/// 実行ファイル名を引く口で、本番は `procinfo::image_name`（パス → 在籍表の順。#2773）。
/// テストが「root / 別ユーザー / 別の権限境界の接続元」と `OpenProcess` の失敗を注入するために分けてある
fn verify_peer_naming(
    endpoint: &Endpoint,
    peer: Option<SocketAddr>,
    resolve: impl FnOnce(u16, u16) -> Option<LoopbackPeer>,
    name_of: impl FnOnce(u32) -> Option<ImageName>,
) -> PeerTrust {
    let Endpoint::Loopback(local_port) = endpoint else {
        // UDS: 0600 の socket + 0700 の親ディレクトリで別ユーザーは接続自体が不能
        return PeerTrust::NotRequired;
    };
    if legacy_mode() {
        return PeerTrust::NotRequired;
    }
    let Some(peer) = peer else {
        return PeerTrust::Rejected(PeerReject::NoPeerAddr);
    };
    if !peer.ip().is_loopback() || !matches!(peer.ip(), IpAddr::V4(_)) {
        return PeerTrust::Rejected(PeerReject::NotLoopback);
    }
    let Some(found) = resolve(peer.port(), *local_port) else {
        return PeerTrust::Rejected(PeerReject::Unresolved);
    };
    // ① 所有者ゲート: 別 OS ユーザーのプロセスを排除する（UDS 0600 と同じ境界）。
    //    tailscaled は root で動くので root は通す（root は元から何でもできる）
    if let Some(uid) = found.uid {
        if uid != 0 && Some(uid) != tako_core::platform::procinfo::current_uid() {
            return PeerTrust::Rejected(PeerReject::OwnerUntrusted);
        }
    }
    // ② 実行ファイルゲート: 名前で見る（設置場所は環境ごとに違う = 受け入れ条件 4）。
    //    パスでも在籍表でも引けなければ拒否（#2773 の落とし先も fail-closed のまま）
    let Some(image) = name_of(found.pid) else {
        return PeerTrust::Rejected(PeerReject::ImageUnknown);
    };
    if !looks_like_tailscale_daemon(&image.name) {
        return PeerTrust::Rejected(PeerReject::NotTailscaleDaemon);
    }
    PeerTrust::Trusted {
        name_from: image.source,
        pid_from: found.via,
    }
}

/// 実行ファイル名が tailscale デーモンのものか（純関数）。
///
/// **パスでは判定しない**。同じ macOS でも実測でこれだけ散る（2026-09-12）:
///
/// - Homebrew の standalone: `/opt/homebrew/Cellar/tailscale/<版>/bin/tailscaled`
/// - GUI 版のシステム拡張: `/Library/SystemExtensions/<UUID>/…/io.tailscale.ipn.macsys.network-extension`
/// - Windows の既定: `C:\Program Files\Tailscale\tailscaled.exe`
///
/// 版番号・UUID・インストール先がすべて環境依存なので、**不変なのは名前に
/// `tailscale` が入ること**だけ。拡張子と大文字小文字は落として比べる
/// （`procinfo::details_by_name` と同じ畳み方）。
/// 名前に `tailscale` を含まない導入形態は [`KNOWN_DAEMON_NAMES`] に完全一致で持つ（#3010）。
/// 想定外の導入形態は [`TRUSTED_PEER_NAMES_ENV`] で名前を足せる
pub fn looks_like_tailscale_daemon(file_name: &str) -> bool {
    let stem = peer_name_stem(file_name);
    if stem.is_empty() {
        return false;
    }
    if stem.contains("tailscale") {
        return true;
    }
    if known_daemon_name(&stem, tako_core::platform::procinfo::issue3010_legacy()) {
        return true;
    }
    extra_trusted_names().contains(&stem)
}

/// 名前に `tailscale` を含まない tailscale デーモンの実行ファイル名（[`peer_name_stem`] で畳んだ語の
/// **完全一致**。#3010）。
///
/// - `ipnextension`: Mac App Store 版 Tailscale のネットワーク拡張（`IPNExtension.appex`）。
///   App Store 版では tailscaled の本体がこの拡張の中で動き、サンドボックスの中でログインユーザーとして
///   serve の中継の接続を張る（報告 #3010 の 2 つ目の形）。
///
/// 名前のゲートは名前しか見ないので、ここへ足しても強さは `tailscale` を含む名前と同じ
/// （別 OS ユーザーを排除するのは所有者ゲート）。部分一致にはしない
const KNOWN_DAEMON_NAMES: &[&str] = &["ipnextension"];

/// [`KNOWN_DAEMON_NAMES`] に載っているか。`legacy`（`TAKO_3010_LEGACY=1`）は修正前の形 = 数えない
fn known_daemon_name(stem: &str, legacy: bool) -> bool {
    !legacy && KNOWN_DAEMON_NAMES.contains(&stem)
}

/// 所有者ゲートをこの OS で強制できるか（status の `owner_check` に出す）
pub fn owner_check_kind() -> &'static str {
    if cfg!(unix) {
        "uid"
    } else {
        "unavailable"
    }
}

/// 検証が切られているか（A/B の逃げ道。status にも出す）
pub fn legacy_mode() -> bool {
    std::env::var(LEGACY_ENV).is_ok_and(|v| v == "1")
}

/// 実行ファイル名から拡張子と大文字小文字を落とした比較用の語。
///
/// `pub` なのは #1452 の管理 API ゲートが**同じ畳み方**で呼び出し元の名前を
/// 比べるため（`tako-app` / `tako-app.exe` / 大文字混じりを 1 通りに寄せる）。
/// 名前の畳み方が 2 実装に割れると、片方だけ通る形（`Tako-App.exe`）が生まれる
pub fn peer_name_stem(name: &str) -> String {
    let name = name.trim();
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let lower = base.trim().to_ascii_lowercase();
    lower.strip_suffix(".exe").unwrap_or(&lower).to_string()
}

/// 環境変数で足された信頼名（カンマ区切り。空要素は無視）
fn extra_trusted_names() -> Vec<String> {
    std::env::var(TRUSTED_PEER_NAMES_ENV)
        .ok()
        .map(|v| {
            v.split(',')
                .map(peer_name_stem)
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(unix)]
mod imp {
    use super::*;
    use std::os::unix::io::FromRawFd;
    use std::os::unix::net::UnixStream;

    /// macOS の `sun_path` は 104 バイト。余裕を見て 100 で弾く
    pub const PATH_BYTE_LIMIT: Option<usize> = Some(100);

    pub fn probe_alive_unix(endpoint: &Path) -> bool {
        UnixStream::connect(endpoint).is_ok()
    }

    pub fn bind_unix(endpoint: &Path) -> io::Result<tiny_http::Server> {
        let server = tiny_http::Server::http_unix(endpoint)
            .map_err(|e| io::Error::other(format!("remote API サーバーを起動できない: {e}")))?;
        // socket を 0600 に制限（別 OS ユーザーの接続を遮断）
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(endpoint, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| io::Error::other(format!("socket パーミッションの設定に失敗: {e}")))?;
        Ok(server)
    }

    /// unix は待ち受けに送信の期限を当てない（#3047）。macOS は受け入れた接続が受け継がない
    /// （実測・単体テスト `issue3047_macosは待ち受けの送信の期限を受け継がない`）ので、
    /// [`adopt_upgraded_socket`] で引き当てたソケットへ当てる（`/ws` は upgrade 後・ほかの要求は要求の頭。#3056）
    pub fn prepare_listener_send_stall(
        _listener: &std::net::TcpListener,
        _stall: Duration,
    ) -> io::Result<()> {
        Ok(())
    }

    /// unix は待ち受けに受信の期限も当てない（#3068。macOS は受け継がない = 単体テスト
    /// `issue3068_macosは待ち受けの受信の期限を受け継がない`）。要求の頭までは受け入れた接続の見張り
    /// （`remote_http_recv::ConnWatch`）、要求の頭の後は引き当てたソケットへ当てる（`remote_http_send::serve`）
    pub fn prepare_listener_recv_stall(
        _listener: &std::net::TcpListener,
        _stall: Duration,
    ) -> io::Result<()> {
        Ok(())
    }

    /// 受け入れた接続を列挙できる（`/dev/fd` か fd の総当たり）
    pub const CAN_LIST_ACCEPTED: bool = true;

    /// 受け入れた接続 1 本（#3068）
    pub struct Accepted {
        fd: libc::c_int,
        peer: SocketAddr,
    }

    pub fn accepted_peer(conn: &Accepted) -> SocketAddr {
        conn.peer
    }

    /// 自分側の名前が `local` で相手を持つソケットを列挙する（#3068。説明は呼び手）
    pub fn accepted_conns(local: SocketAddr) -> Vec<Accepted> {
        let scan = FdScan::begin();
        scan.open_fds()
            .into_iter()
            .filter(|fd| scan.sock_addr(*fd, libc::getsockname) == Some(local))
            .filter_map(|fd| {
                scan.sock_addr(fd, libc::getpeername)
                    .map(|peer| Accepted { fd, peer })
            })
            .collect()
    }

    /// 取っておきの fd（#3068）。`null` は `/dev/null`、`slot` は接続を掴む先（普段は `null` の複製）
    pub struct Slot {
        null: std::fs::File,
        slot: std::fs::File,
    }

    impl Slot {
        pub fn new() -> io::Result<Self> {
            // どちらも FD_CLOEXEC つき（std の open / try_clone）
            let null = std::fs::File::open("/dev/null")?;
            let slot = null.try_clone()?;
            Ok(Self { null, slot })
        }
    }

    /// `dup2` の後に FD_CLOEXEC を戻す（`dup2` は新しい fd の FD_CLOEXEC を落とす = 子へ漏らさない）
    fn dup2_cloexec(from: libc::c_int, to: libc::c_int) -> io::Result<()> {
        // SAFETY: dup2 は `to` を `from` の複製へ置き換えるだけ（`to` は自分が持つ取っておきの fd）
        if unsafe { libc::dup2(from, to) } < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: 自分が持つ fd の記述子フラグを書くだけ
        unsafe { libc::fcntl(to, libc::F_SETFD, libc::FD_CLOEXEC) };
        Ok(())
    }

    /// 取っておきの fd へ接続を掴み、4 つ組を確かめてから畳む（#3068。説明は呼び手 `shutdown_accepted`）。
    /// `dup2` は空いた fd を要らない（`slot` を置き換える）ので、fd 表が満杯でも掴める
    pub fn shutdown_via_slot(slot: &Slot, conn: &Accepted, local: SocketAddr) -> io::Result<()> {
        use std::os::unix::io::AsRawFd;
        let at = slot.slot.as_raw_fd();
        // `conn.fd` の番号は列挙の後に待ち受けへ使い回されうる（#3147）
        let scan = FdScan::begin();
        dup2_cloexec(conn.fd, at)?;
        // 列挙の後に fd 番号が閉じて別のものに使い回されていれば、掴んだ先の 4 つ組が違う = 畳まない
        let result = if scan.sock_addr(at, libc::getsockname) == Some(local)
            && scan.sock_addr(at, libc::getpeername) == Some(conn.peer)
        {
            // SAFETY: `at` は今掴んだ受け入れた接続（自分の fd）。shutdown はソケットに効く（同じソケットの
            // ほかの fd = tiny_http の 2 本の読み書きも EOF / EPIPE になる）
            if unsafe { libc::shutdown(at, libc::SHUT_RDWR) } == 0 {
                Ok(())
            } else {
                Err(io::Error::last_os_error())
            }
        } else {
            Err(io::Error::from(io::ErrorKind::NotFound))
        };
        // 掴んだ接続を手放す（`slot` を `/dev/null` の複製へ戻す = 接続の参照を残さない）
        dup2_cloexec(slot.null.as_raw_fd(), at)?;
        result
    }

    /// 取っておきの fd が今掴んでいる相手（テスト用。`/dev/null` へ戻っていれば None）
    #[cfg(test)]
    pub fn slot_peer_for_test(slot: &Slot) -> Option<SocketAddr> {
        use std::os::unix::io::AsRawFd;
        FdScan::begin().sock_addr(slot.slot.as_raw_fd(), libc::getpeername)
    }

    /// 開いている fd から 4 つ組が一致するソケットを探して複製する（#3047。説明は呼び手）
    pub fn adopt_upgraded_socket(local: SocketAddr, peer: SocketAddr) -> Option<TcpStream> {
        let scan = FdScan::begin();
        for fd in scan.open_fds() {
            if scan.sock_addr(fd, libc::getsockname) != Some(local)
                || scan.sock_addr(fd, libc::getpeername) != Some(peer)
            {
                continue;
            }
            // 4 つ組が一致した = 呼び手の接続のソケット（呼び手が要求・箱を持っている間は閉じない）
            // SAFETY: fcntl(F_DUPFD_CLOEXEC) は新しい fd を返すだけで元の fd に触れない
            let dup = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 0) };
            if dup < 0 {
                return None;
            }
            // SAFETY: dup は今作った自分の fd（所有を TcpStream へ渡す）
            let sock = unsafe { TcpStream::from_raw_fd(dup) };
            // 突き合わせてから複製するまでの間に、別のスレッドがその fd 番号を閉じて別のものを開き直しうる
            // （HTTP ワーカーは要求ごとに引くので #3056 で回数が増えた）。複製で確かめ直し、違えば次の fd を見る
            // （違った複製はここで閉じる = 札の内側。返す複製は呼び手が包んで `close_adopted` で閉じる）
            if sock.local_addr().ok() == Some(local) && sock.peer_addr().ok() == Some(peer) {
                return Some(sock);
            }
        }
        None
    }

    /// 引き当てた複製を閉じる（#3162。説明は呼び手 `AdoptedSocket`）。札を取る = 走査が終わるのを待ち、閉じ終えるまで
    /// 次の走査を始めさせない
    pub fn close_adopted(sock: TcpStream) {
        let scan = if super::issue3162_legacy() {
            FdScan::ungated()
        } else {
            FdScan::begin()
        };
        // 札を放すより前に閉じる（引数は局所変数より後に手放されるので、明示しないと札の外で閉じる）
        drop(sock);
        drop(scan);
    }

    /// 待ち受けの持ち手（#3060。説明は呼び手 `ListenerKeeper`）
    pub enum Keeper {
        Tcp {
            listener: std::net::TcpListener,
            name: Vec<u8>,
        },
        Unix {
            listener: std::os::unix::net::UnixListener,
            name: Vec<u8>,
        },
    }

    /// tiny_http が持つ待ち受けの fd と、そのときの自分側の名前（`getsockname` の生のバイト列）。
    /// 読むのは #3147 の A/B の旧アーム（[`listener_fd_alive`]）だけ
    pub struct HeldFd {
        fd: libc::c_int,
        name: Vec<u8>,
    }

    /// 受け入れのスレッドの見張り（#3147。印はスレッドの側が立てる）
    pub struct Watch {
        accept: tiny_http::AcceptThread,
        held: HeldFd,
    }

    fn watch(server: &tiny_http::Server, held: HeldFd) -> Watch {
        Watch {
            accept: server.accept_thread(),
            held,
        }
    }

    /// 複製した待ち受けで Server を立てる（説明は呼び手 `PreparedServer::start`）
    pub fn start_server(
        listener: tiny_http::Listener,
        held: HeldFd,
    ) -> io::Result<(tiny_http::Server, Watch)> {
        let server = tiny_http::Server::from_listener(listener, None)
            .map_err(|e| io::Error::other(format!("待ち受けを立て直せない: {e}")))?;
        let watch = watch(&server, held);
        Ok((server, watch))
    }

    /// 待ち受けのソケットを引き当てて複製する（#3060。説明は呼び手 `adopt_listener`）
    pub fn adopt_listener(
        server: &tiny_http::Server,
        endpoint: &Endpoint,
    ) -> Option<(Keeper, Watch)> {
        let scan = FdScan::begin();
        for fd in scan.open_fds() {
            if !scan.is_listening(fd) || !scan.names_endpoint(fd, endpoint) {
                continue;
            }
            let Some(name) = scan.raw_sock_name(fd) else {
                continue;
            };
            // SAFETY: fcntl(F_DUPFD_CLOEXEC) は新しい fd を返すだけで元の fd に触れない
            let dup = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 0) };
            if dup < 0 {
                return None;
            }
            // 突き合わせてから複製するまでに fd 番号が閉じて開き直されうる（adopt_upgraded_socket と同じ）。
            // 複製で確かめ直し、違えば閉じて次の fd を見る
            if !scan.is_listening(dup)
                || scan.raw_sock_name(dup).as_deref() != Some(name.as_slice())
            {
                // SAFETY: dup は今作った自分の fd
                unsafe { libc::close(dup) };
                continue;
            }
            // SAFETY: dup は今作った自分の fd（所有を待ち受けの型へ渡す）
            let keeper = match endpoint {
                Endpoint::Loopback(_) => Keeper::Tcp {
                    listener: unsafe { std::net::TcpListener::from_raw_fd(dup) },
                    name: name.clone(),
                },
                Endpoint::Unix(_) => Keeper::Unix {
                    listener: unsafe { std::os::unix::net::UnixListener::from_raw_fd(dup) },
                    name: name.clone(),
                },
            };
            return Some((keeper, watch(server, HeldFd { fd, name })));
        }
        None
    }

    /// 持ち手をもう 1 本複製して tiny_http へ渡す形にする
    pub fn clone_for_server(keeper: &Keeper) -> io::Result<(tiny_http::Listener, HeldFd)> {
        use std::os::unix::io::AsRawFd;
        match keeper {
            Keeper::Tcp { listener, name } => {
                let dup = listener.try_clone()?;
                let fd = dup.as_raw_fd();
                Ok((
                    dup.into(),
                    HeldFd {
                        fd,
                        name: name.clone(),
                    },
                ))
            }
            Keeper::Unix { listener, name } => {
                let dup = listener.try_clone()?;
                let fd = dup.as_raw_fd();
                Ok((
                    dup.into(),
                    HeldFd {
                        fd,
                        name: name.clone(),
                    },
                ))
            }
        }
    }

    pub fn listener_alive(watch: &Watch) -> Option<bool> {
        Some(!watch.accept.has_ended())
    }

    /// 見張っている fd がまだ同じ待ち受けか（閉じていれば EBADF で false。
    /// 番号が別のものに使い回されていても、待ち受けでない・名前が違うので false）。#3147 の A/B の旧アームだけ
    pub fn listener_fd_alive(watch: &Watch) -> Option<bool> {
        let scan = FdScan::ungated();
        let HeldFd { fd, name } = &watch.held;
        Some(scan.raw_sock_name(*fd).as_deref() == Some(name.as_slice()) && scan.is_listening(*fd))
    }

    #[cfg(test)]
    pub fn watched_fd(watch: &Watch) -> libc::c_int {
        watch.held.fd
    }

    /// 自分が持っていない fd（開いている fd の走査・列挙の後に使い回されうる番号）へ syscall を当てる間の札（#3147）。
    ///
    /// XNU の close は、閉じる fd で別のスレッドが syscall の途中だと、ソケット本体を排出中（`SS_DRAINING`）にして
    /// 二度と戻さない。待ち受けのソケット本体は持ち手・張り直した Server と共有しているので、受け入れのスレッドが
    /// 抜けて fd を閉じる瞬間に走査が重なると、張り直した受け入れのスレッドも暇な後の最初の相手で ECONNABORTED を
    /// 返して抜ける。札を持つ間は受け入れのスレッドが閉じるのを待つ（`tiny_http::hold_listeners_open`）ので重ならない。
    ///
    /// 引き当てた複製（`AdoptedSocket`）を閉じるのも同じ札を取る（[`close_adopted`]。#3162）。受け入れた接続の
    /// ソケット本体は tiny_http の側の fd と共有しているので、重なると接続の側が同じく排出中になる。
    ///
    /// tiny_http が受け入れた接続の fd を閉じるのも待たせる（もう 1 枚の札 `tiny_http::hold_connections_open`。#3171）。
    /// tiny_http は 1 つの接続に fd を 2 本（読み側・書き側）持ち、片方を先に閉じる。走査が重なると残った方の待つ
    /// 読み書きが EBADF で返り、書いている途中の大きな応答が切れる。2 枚取るのはここだけ・順はいつも「待ち受け → 接続」で、
    /// tiny_http の閉じる側はどちらか 1 枚しか取らないので、待ち合って止まることは無い。
    ///
    /// 番号で待ち受けの fd を飛ばす形にしないのは、飛ばすかを決めてから当てるまでに閉じられうるのと、閉じた直後に
    /// 同じ番号が受け入れた接続へ使い回されると、その接続を引き当て損ねるため。待ち受けの札は同時に 1 本のスレッドしか
    /// 持てないので、走査どうしも重ならない（走査の中で開いた複製を閉じるのも重ならない）。持ったまま取り直さない
    /// （自分を待つ）= 札を持つ関数の中で `AdoptedSocket`・tiny_http の要求を作らない・手放さない
    struct FdScan {
        _listeners: Option<tiny_http::ListenersOpen>,
        _connections: Option<tiny_http::ConnectionsOpen>,
    }

    impl FdScan {
        /// 札を取る（A/B の旧アーム = 取らずに当てる修正前の形）
        fn begin() -> Self {
            if crate::remote_accept::issue3147_legacy() {
                return Self::ungated();
            }
            let listeners = tiny_http::hold_listeners_open();
            let connections = (!super::issue3171_legacy()).then(tiny_http::hold_connections_open);
            Self {
                _listeners: Some(listeners),
                _connections: connections,
            }
        }

        /// 札を取らない（修正前の形。#3147 / #3162 の A/B の旧アームだけ）
        fn ungated() -> Self {
            Self {
                _listeners: None,
                _connections: None,
            }
        }

        /// 待ち受けのソケットか（fd が閉じている・ソケットでないなら false）。
        ///
        /// macOS は `getsockopt(SO_ACCEPTCONN)` を読めない（ENOPROTOOPT = 実測）ので、**自分側の名前を持ち、
        /// 相手を持たない**（`getpeername` が ENOTCONN）ことで見分ける。受け入れた接続・繋いだ接続は相手を持ち、
        /// ファイル・パイプは `getsockname` が ENOTSOCK で落ちる。待ち受けの名前（ポート・パス）を持つ
        /// 繋いでいないソケットは、待ち受けが開いている間は他に作れない（bind が EADDRINUSE）
        fn is_listening(&self, fd: libc::c_int) -> bool {
            if self.raw_sock_name(fd).is_none() {
                return false;
            }
            // SAFETY: sockaddr_storage は全ゼロが有効な値。長さを渡して書いてもらうだけ
            let mut ss: libc::sockaddr_storage = unsafe { std::mem::zeroed() };
            let mut len = std::mem::size_of::<libc::sockaddr_storage>() as libc::socklen_t;
            // SAFETY: ss と len は呼び出しの間生きている。fd が閉じていれば EBADF が返るだけ
            let rc = unsafe {
                libc::getpeername(
                    fd,
                    (&mut ss as *mut libc::sockaddr_storage).cast(),
                    &mut len,
                )
            };
            rc != 0 && io::Error::last_os_error().raw_os_error() == Some(libc::ENOTCONN)
        }

        /// 自分側の名前が `endpoint` か（ループバックはポート・UDS はパス）
        fn names_endpoint(&self, fd: libc::c_int, endpoint: &Endpoint) -> bool {
            match endpoint {
                Endpoint::Loopback(port) => {
                    self.sock_addr(fd, libc::getsockname)
                        == Some(SocketAddr::from((LOOPBACK, *port)))
                }
                Endpoint::Unix(path) => {
                    // 借りて名前を読むだけ（ManuallyDrop で閉じない）。UDS でなければ local_addr が誤りを返す
                    // SAFETY: fd は開いている（is_listening が確かめた）。所有は移さない
                    let borrowed = std::mem::ManuallyDrop::new(unsafe {
                        std::os::unix::net::UnixListener::from_raw_fd(fd)
                    });
                    borrowed
                        .local_addr()
                        .ok()
                        .and_then(|a| a.as_pathname().map(Path::to_path_buf))
                        .is_some_and(|p| p == *path)
                }
            }
        }

        /// `getsockname` の生のバイト列（同じソケットかを見分ける。ソケットでなければ None）
        fn raw_sock_name(&self, fd: libc::c_int) -> Option<Vec<u8>> {
            #[cfg(test)]
            stretch::touch(fd);
            // SAFETY: sockaddr_storage は全ゼロが有効な値。長さを渡して書いてもらうだけ
            let mut ss: libc::sockaddr_storage = unsafe { std::mem::zeroed() };
            let mut len = std::mem::size_of::<libc::sockaddr_storage>() as libc::socklen_t;
            // SAFETY: ss と len は呼び出しの間生きている。fd が閉じていれば EBADF が返るだけ
            if unsafe {
                libc::getsockname(
                    fd,
                    (&mut ss as *mut libc::sockaddr_storage).cast(),
                    &mut len,
                )
            } != 0
            {
                return None;
            }
            let len = (len as usize).min(std::mem::size_of::<libc::sockaddr_storage>());
            // SAFETY: ss は len バイトまで書かれている（上で上限へ丸めた）
            let bytes = unsafe {
                std::slice::from_raw_parts((&ss as *const libc::sockaddr_storage).cast::<u8>(), len)
            };
            Some(bytes.to_vec())
        }

        /// 開いている fd の一覧（`/dev/fd` = macOS / Linux）。読めなければ（fd 表が満杯 = `/dev/fd` を開く fd が無い）
        /// fd の soft 上限まで（上限 65536）を総当たりする（#3068: 修正前は 0..1024 だけで、soft を引き上げた daemon の
        /// 1024 番より上の接続を満杯のときに見落とした）
        fn open_fds(&self) -> Vec<libc::c_int> {
            match std::fs::read_dir("/dev/fd") {
                Ok(rd) => rd
                    .filter_map(|e| e.ok()?.file_name().to_str()?.parse().ok())
                    .collect(),
                Err(_) => (0..fd_soft_limit()).collect(),
            }
        }

        /// fd の自分側 / 相手側の IP アドレス（ソケットでない・IP でない fd は None）
        fn sock_addr(&self, fd: libc::c_int, name: SockNameFn) -> Option<SocketAddr> {
            use std::net::{Ipv6Addr, SocketAddrV6};
            #[cfg(test)]
            stretch::touch(fd);
            // SAFETY: sockaddr_storage は全ゼロが有効な値。長さを渡して書いてもらうだけ
            let mut ss: libc::sockaddr_storage = unsafe { std::mem::zeroed() };
            let mut len = std::mem::size_of::<libc::sockaddr_storage>() as libc::socklen_t;
            // SAFETY: ss と len は呼び出しの間生きている。fd が閉じていれば EBADF が返るだけ
            if unsafe {
                name(
                    fd,
                    (&mut ss as *mut libc::sockaddr_storage).cast(),
                    &mut len,
                )
            } != 0
            {
                return None;
            }
            match libc::c_int::from(ss.ss_family) {
                libc::AF_INET => {
                    // SAFETY: ss_family が AF_INET なら sockaddr_in として読める
                    let a = unsafe {
                        &*(&ss as *const libc::sockaddr_storage).cast::<libc::sockaddr_in>()
                    };
                    Some(SocketAddr::from((
                        Ipv4Addr::from(u32::from_be(a.sin_addr.s_addr)),
                        u16::from_be(a.sin_port),
                    )))
                }
                libc::AF_INET6 => {
                    // SAFETY: ss_family が AF_INET6 なら sockaddr_in6 として読める
                    let a = unsafe {
                        &*(&ss as *const libc::sockaddr_storage).cast::<libc::sockaddr_in6>()
                    };
                    Some(SocketAddr::V6(SocketAddrV6::new(
                        Ipv6Addr::from(a.sin6_addr.s6_addr),
                        u16::from_be(a.sin6_port),
                        a.sin6_flowinfo,
                        a.sin6_scope_id,
                    )))
                }
                _ => None,
            }
        }
    }

    /// errno の名前（#3060。accept(2) と待ち受けの立て直しが返しうるもの）
    pub fn errno_name(n: i32) -> Option<&'static str> {
        Some(match n {
            libc::EMFILE => "EMFILE",
            libc::ENFILE => "ENFILE",
            libc::ENOMEM => "ENOMEM",
            libc::ENOBUFS => "ENOBUFS",
            libc::ECONNABORTED => "ECONNABORTED",
            libc::EAGAIN => "EAGAIN",
            libc::EINTR => "EINTR",
            libc::EINVAL => "EINVAL",
            libc::EBADF => "EBADF",
            libc::ENOTSOCK => "ENOTSOCK",
            libc::EOPNOTSUPP => "EOPNOTSUPP",
            libc::EPERM => "EPERM",
            libc::EPROTO => "EPROTO",
            libc::EADDRINUSE => "EADDRINUSE",
            libc::EACCES => "EACCES",
            _ => return None,
        })
    }

    /// fd の soft 上限（読めなければ 1024・上限 65536）
    fn fd_soft_limit() -> libc::c_int {
        // SAFETY: rlimit は全ゼロが有効な値。getrlimit は書くだけ
        let mut rl: libc::rlimit = unsafe { std::mem::zeroed() };
        // SAFETY: rl は呼び出しの間生きている
        if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut rl) } != 0 {
            return 1024;
        }
        libc::c_int::try_from(rl.rlim_cur.min(65536)).unwrap_or(1024)
    }

    type SockNameFn =
        unsafe extern "C" fn(libc::c_int, *mut libc::sockaddr, *mut libc::socklen_t) -> libc::c_int;

    pub fn request_raw_unix(
        endpoint: &Path,
        request: &str,
        read_timeout: Option<Duration>,
    ) -> io::Result<String> {
        let mut stream = UnixStream::connect(endpoint)?;
        if let Some(t) = read_timeout {
            stream.set_read_timeout(Some(t)).ok();
        }
        super::roundtrip(&mut stream, request)
    }

    /// 注入（テスト専用・#3147）: 決めた fd へ次に当てる syscall の**途中**を引き伸ばす。
    ///
    /// XNU の close は、閉じる fd で別のスレッドが syscall の途中だと、複製の fd が共有するソケット本体を排出中
    /// （`SS_DRAINING`）にして二度と戻さない。`getsockname` の途中は数百ナノ秒なので、重なりを当てるのに総当たりが
    /// 要る。ここでは同じ fd を `select` の例外の組で掴む（待ち受けの例外は立たないので、閉じられるか期限まで
    /// fd の上で syscall の途中のままになる）。CPU は使わない
    #[cfg(test)]
    pub mod stretch {
        use std::sync::{Mutex, PoisonError};
        use std::time::Duration;

        struct State {
            /// まだ掴んでいない的（1 本につき 1 回だけ掴む）
            targets: Vec<libc::c_int>,
            hold: Duration,
            /// 掴み始めた fd（順）
            held: Vec<libc::c_int>,
        }

        static STATE: Mutex<State> = Mutex::new(State {
            targets: Vec::new(),
            hold: Duration::ZERO,
            held: Vec::new(),
        });

        /// `fds` のそれぞれへ次に当てる syscall を 1 回だけ、最長 `hold` 引き伸ばす（`run_alone!` の子の中で使う）
        pub fn arm(fds: &[libc::c_int], hold: Duration) {
            assert!(
                tako_core::test_child::in_alone_child(),
                "fd を掴む注入は run_alone! の子の中だけ（他のテストの待ち受けに当たる）"
            );
            let mut st = STATE.lock().unwrap_or_else(PoisonError::into_inner);
            st.targets = fds.to_vec();
            st.hold = hold;
            st.held.clear();
        }

        /// 掴み始めた fd（= 待ち受けの fd へ syscall を当てた者が居る）
        pub fn held() -> Vec<libc::c_int> {
            STATE
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .held
                .clone()
        }

        /// ポート `port` の待ち受けの fd（tiny_http が持つ 1 本 + 持ち手）
        pub fn listening_fds(port: u16) -> Vec<libc::c_int> {
            let local = super::SocketAddr::from((super::LOOPBACK, port));
            let scan = super::FdScan::begin();
            scan.open_fds()
                .into_iter()
                .filter(|fd| {
                    scan.sock_addr(*fd, libc::getsockname) == Some(local)
                        && scan.sock_addr(*fd, libc::getpeername).is_none()
                })
                .collect()
        }

        /// `connect` で繋いだ接続を tiny_http が受け入れて持つ fd 2 本（accept の fd, その `try_clone`。#3171）。
        /// `budget` のうちに 2 本にならなければ None。
        ///
        /// 2 本は番号の若い順で見分ける（空いている番号の若い方から取るので、間に fd が閉じなければ accept が先）。
        /// 列挙は `/dev/fd` を開いて閉じるので、受け入れと重なると順が逆になる（見張りと並べた実測で 2000 回中
        /// 158 回）。札を持ったまま繋いでほかの走査を待たせ、ここも `/dev/fd` を開かずに番号を順に見る
        pub fn accepted_halves<T>(
            budget: Duration,
            connect: impl FnOnce() -> (T, super::SocketAddr),
        ) -> Option<(T, [libc::c_int; 2])> {
            let scan = super::FdScan::begin();
            let (conn, me) = connect();
            let deadline = std::time::Instant::now() + budget;
            loop {
                let fds: Vec<libc::c_int> = (0..libc::FD_SETSIZE as libc::c_int)
                    .filter(|fd| scan.sock_addr(*fd, libc::getpeername) == Some(me))
                    .collect();
                if let [accepted, cloned] = fds[..] {
                    return Some((conn, [accepted, cloned]));
                }
                if std::time::Instant::now() >= deadline {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        }

        /// fd へ syscall を当てる直前に呼ばれる
        pub(super) fn touch(fd: libc::c_int) {
            let hold = {
                let mut st = STATE.lock().unwrap_or_else(PoisonError::into_inner);
                let Some(at) = st.targets.iter().position(|t| *t == fd) else {
                    return;
                };
                st.targets.remove(at);
                st.held.push(fd);
                st.hold
            };
            // SAFETY: fd_set は全ゼロが空の組。fd は FD_SETSIZE より小さい（テストの子の若い番号）。
            // select は組と期限を読み書きするだけで、fd の中身には触れない
            unsafe {
                assert!((fd as usize) < libc::FD_SETSIZE);
                let mut except: libc::fd_set = std::mem::zeroed();
                libc::FD_SET(fd, &mut except);
                let mut limit = libc::timeval {
                    tv_sec: hold.as_secs() as libc::time_t,
                    tv_usec: hold.subsec_micros() as libc::suseconds_t,
                };
                libc::select(
                    fd + 1,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    &mut except,
                    &mut limit,
                );
            }
        }
    }
}

#[cfg(not(unix))]
mod imp {
    use super::*;

    pub const PATH_BYTE_LIMIT: Option<usize> = None;

    /// Windows の tailscale には unix socket の serve target が無く（#971）、
    /// AF_UNIX にも `SO_PEERCRED` 相当が無いので UDS 経路は用意しない。
    /// ループバック TCP が唯一の形（縮退ではなくその OS での正しい形）
    pub fn probe_alive_unix(_endpoint: &Path) -> bool {
        false
    }

    pub fn bind_unix(_endpoint: &Path) -> io::Result<tiny_http::Server> {
        Err(io::Error::other(UNSUPPORTED))
    }

    /// 待ち受けのソケットへ送信の期限（SO_SNDTIMEO）を当てる（#3047。受け入れた接続が受け継ぐ =
    /// 単体テスト `issue3047_windowsは待ち受けの送信の期限を受け入れた接続が受け継ぐ`）
    pub fn prepare_listener_send_stall(
        listener: &std::net::TcpListener,
        stall: Duration,
    ) -> io::Result<()> {
        use std::os::windows::io::{AsRawSocket, FromRawSocket};
        // SAFETY: 待ち受けのソケットを借りて SO_SNDTIMEO を当てるだけ（ManuallyDrop で閉じない）。
        // setsockopt は待ち受けのソケットにもそのまま効く
        let borrowed = std::mem::ManuallyDrop::new(unsafe {
            TcpStream::from_raw_socket(listener.as_raw_socket())
        });
        borrowed.set_write_timeout(Some(stall))
    }

    /// 待ち受けのソケットへ受信の期限（SO_RCVTIMEO）を当てる（#3068。受け入れた接続が受け継ぐ =
    /// 単体テスト `issue3068_windowsは待ち受けの受信の期限を受け入れた接続が受け継ぐ`）。
    /// tiny_http はヘッダの読みの期限切れ（WSAETIMEDOUT = `TimedOut`）に 408 を返して接続を閉じる
    pub fn prepare_listener_recv_stall(
        listener: &std::net::TcpListener,
        stall: Duration,
    ) -> io::Result<()> {
        use std::os::windows::io::{AsRawSocket, FromRawSocket};
        // SAFETY: 待ち受けのソケットを借りて SO_RCVTIMEO を当てるだけ（ManuallyDrop で閉じない）
        let borrowed = std::mem::ManuallyDrop::new(unsafe {
            TcpStream::from_raw_socket(listener.as_raw_socket())
        });
        borrowed.set_read_timeout(Some(stall))
    }

    /// Windows は受け入れた接続を列挙しない（ハンドルを列挙する口が無い = `adopt_upgraded_socket` と同じ理由）。
    /// 受信の期限は待ち受けから受け継がせる
    pub const CAN_LIST_ACCEPTED: bool = false;

    /// Windows は列挙しない（#3068）
    pub enum Accepted {}

    pub fn accepted_peer(conn: &Accepted) -> SocketAddr {
        match *conn {}
    }

    pub fn accepted_conns(_local: SocketAddr) -> Vec<Accepted> {
        Vec::new()
    }

    /// Windows は取っておきの fd を作らない（#3068）
    pub enum Slot {}

    impl Slot {
        pub fn new() -> io::Result<Self> {
            Err(io::Error::from(io::ErrorKind::Unsupported))
        }
    }

    pub fn shutdown_via_slot(slot: &Slot, _conn: &Accepted, _local: SocketAddr) -> io::Result<()> {
        match *slot {}
    }

    /// Windows は引き当てない（理由は呼び手 `adopt_upgraded_socket` の説明）
    pub fn adopt_upgraded_socket(_local: SocketAddr, _peer: SocketAddr) -> Option<TcpStream> {
        None
    }

    /// 引き当てないので呼ばれない（走査も札も無い = ふつうに閉じる）
    pub fn close_adopted(sock: TcpStream) {
        drop(sock);
    }

    /// Windows は待ち受けの持ち手を作らない（#3060。呼び手は `rebind_same` で同じポートへ張り直す）
    pub enum Keeper {}

    /// Windows は見張らない（#3060。受け入れのスレッドが誤りを積まずに居なくなる形は拾えない = 既知の制約）
    pub enum Watch {}

    /// 持ち手が無いので、複製した待ち受けも無い
    pub enum HeldFd {}

    pub fn start_server(
        _listener: tiny_http::Listener,
        held: HeldFd,
    ) -> io::Result<(tiny_http::Server, Watch)> {
        match held {}
    }

    pub fn adopt_listener(
        _server: &tiny_http::Server,
        _endpoint: &Endpoint,
    ) -> Option<(Keeper, Watch)> {
        None
    }

    pub fn clone_for_server(keeper: &Keeper) -> io::Result<(tiny_http::Listener, HeldFd)> {
        match *keeper {}
    }

    pub fn listener_alive(watch: &Watch) -> Option<bool> {
        match *watch {}
    }

    pub fn listener_fd_alive(watch: &Watch) -> Option<bool> {
        match *watch {}
    }

    /// Winsock の誤りの名前（#3060。accept と待ち受けの立て直しが返しうるもの）
    pub fn errno_name(n: i32) -> Option<&'static str> {
        Some(match n {
            10004 => "WSAEINTR",
            10009 => "WSAEBADF",
            10013 => "WSAEACCES",
            10022 => "WSAEINVAL",
            10024 => "WSAEMFILE",
            10035 => "WSAEWOULDBLOCK",
            10038 => "WSAENOTSOCK",
            10045 => "WSAEOPNOTSUPP",
            10048 => "WSAEADDRINUSE",
            10050 => "WSAENETDOWN",
            10053 => "WSAECONNABORTED",
            10054 => "WSAECONNRESET",
            10055 => "WSAENOBUFS",
            10093 => "WSANOTINITIALISED",
            _ => return None,
        })
    }

    pub fn request_raw_unix(
        _endpoint: &Path,
        _request: &str,
        _read_timeout: Option<Duration>,
    ) -> io::Result<String> {
        Err(io::Error::other(UNSUPPORTED))
    }

    const UNSUPPORTED: &str = "この環境では Unix domain socket を待ち受けに使えません。\
        ループバック TCP（既定）をお使いください";
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #3047: Windows は待ち受けに当てた送信の期限を、受け入れた接続が受け継ぐ（upgrade 後のソケットを
    /// 引き当てない Windows で、詰まった `/ws` の書き手のスレッドを OS の期限で戻すのはこの受け継ぎ）
    #[cfg(windows)]
    #[test]
    fn issue3047_windowsは待ち受けの送信の期限を受け入れた接続が受け継ぐ() {
        let stall = Duration::from_millis(1500);
        let listener = std::net::TcpListener::bind(SocketAddr::from((LOOPBACK, 0))).expect("bind");
        imp::prepare_listener_send_stall(&listener, stall).expect("待ち受けへ当てられる");
        let addr = listener.local_addr().expect("addr");
        let _client = TcpStream::connect(addr).expect("connect");
        let (accepted, _) = listener.accept().expect("accept");
        let got = accepted
            .write_timeout()
            .expect("読める")
            .expect("受け入れた接続が送信の期限を受け継いでいない");
        assert!(
            got.abs_diff(stall) < Duration::from_millis(20),
            "受け継いだ期限が違う: {got:?}（当てたのは {stall:?}）"
        );
    }

    /// #3047: macOS は待ち受けに当てた送信の期限を受け入れた接続が**受け継がない**（実測）。
    /// だから unix は待ち受けに当てず、upgrade 後に引き当てたソケットへ当てる。
    /// これが受け継ぐように変わったら、unix の引き当て（`adopt_upgraded_socket`）は期限のためには要らなくなる
    #[cfg(target_os = "macos")]
    #[test]
    fn issue3047_macosは待ち受けの送信の期限を受け継がない() {
        use std::os::unix::io::{AsRawFd, FromRawFd};
        let listener = std::net::TcpListener::bind(SocketAddr::from((LOOPBACK, 0))).expect("bind");
        // SAFETY: 待ち受けの fd を借りて SO_SNDTIMEO を当てるだけ（ManuallyDrop で閉じない）
        let borrowed =
            std::mem::ManuallyDrop::new(unsafe { TcpStream::from_raw_fd(listener.as_raw_fd()) });
        borrowed
            .set_write_timeout(Some(Duration::from_millis(1500)))
            .expect("待ち受けへ当てられる");
        let _client = TcpStream::connect(listener.local_addr().unwrap()).expect("connect");
        let (accepted, _) = listener.accept().expect("accept");
        assert_eq!(accepted.write_timeout().expect("読める"), None);
    }

    /// #3047: upgrade 後のソケットを接続の 4 つ組から引き当てて複製できる（unix）。
    /// 複製に当てた期限は同じソケット = 元の側にも効く
    #[cfg(unix)]
    #[test]
    fn issue3047_接続の4つ組から同じソケットを引き当てる() {
        let listener = std::net::TcpListener::bind(SocketAddr::from((LOOPBACK, 0))).expect("bind");
        let local = listener.local_addr().expect("addr");
        let client = TcpStream::connect(local).expect("connect");
        let (accepted, peer) = listener.accept().expect("accept");
        assert_eq!(peer, client.local_addr().unwrap());
        let dup = adopt_upgraded_socket(local, peer).expect("4 つ組が一致するソケットを引き当てる");
        assert_eq!(dup.local_addr().unwrap(), local);
        assert_eq!(dup.peer_addr().unwrap(), peer);
        // 複製に当てた期限が元のソケットにも見える（同じソケット）
        dup.set_write_timeout(Some(Duration::from_millis(700)))
            .unwrap();
        assert_eq!(
            accepted.write_timeout().unwrap(),
            Some(Duration::from_millis(700))
        );
        // 無い 4 つ組は None
        let nowhere = SocketAddr::from((LOOPBACK, 1));
        assert!(adopt_upgraded_socket(local, nowhere).is_none());
    }

    /// 引き当てた複製を別のスレッドの列挙が掴んでいる間に手放した後、受け入れた接続の**待つ読み**が返す誤りの番号
    /// （読みの期限は 300 ms・相手は何も送らない）
    #[cfg(target_os = "macos")]
    fn read_error_after_overlapped_drop() -> Option<i32> {
        use std::io::Read as _;
        use std::os::unix::io::AsRawFd as _;
        let listener = std::net::TcpListener::bind(SocketAddr::from((LOOPBACK, 0))).expect("bind");
        let local = listener.local_addr().expect("addr");
        let _client = TcpStream::connect(local).expect("connect");
        let (mut accepted, peer) = listener.accept().expect("accept");
        accepted
            .set_read_timeout(Some(Duration::from_millis(300)))
            .expect("読みの期限");
        let dup = adopt_upgraded_socket(local, peer).expect("引き当てる");
        let fd = dup.as_raw_fd();
        stretch::arm(&[fd], Duration::from_secs(3));
        let scan = std::thread::spawn(move || accepted_conns(local).len());
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        while stretch::held() != [fd] {
            assert!(
                std::time::Instant::now() < deadline,
                "列挙が複製の fd に当たらない（注入が効いていない）"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        // 掴む者が syscall に入り切るまで
        std::thread::sleep(Duration::from_millis(300));
        drop(dup);
        let e = accepted
            .read(&mut [0u8; 1])
            .expect_err("相手は何も送らず、閉じてもいない");
        scan.join().expect("列挙");
        e.raw_os_error()
    }

    /// #3162: 引き当てた複製は、開いている fd の走査が終わってから閉じる = 受け入れた接続の待つ読みは期限まで待てる
    #[cfg(target_os = "macos")]
    #[test]
    fn issue3162_列挙が掴んでいる間に複製を手放しても接続の待つ読みは期限まで待つ() {
        if tako_core::run_alone!(issue3162_列挙が掴んでいる間に複製を手放しても接続の待つ読みは期限まで待つ)
        {
            return;
        }
        assert_eq!(read_error_after_overlapped_drop(), Some(libc::EAGAIN));
    }

    /// A/B（#3162 の旧アーム = 修正前の形）: 走査が重なると接続のソケットが排出中になり、待つ読みは EBADF で返る
    #[cfg(target_os = "macos")]
    #[test]
    fn issue3162_ab_の旧アームは接続の待つ読みがebadfで返る() {
        if tako_core::run_alone!(issue3162_ab_の旧アームは接続の待つ読みがebadfで返る)
        {
            return;
        }
        std::env::set_var(ISSUE3162_LEGACY_ENV, "1");
        assert_eq!(read_error_after_overlapped_drop(), Some(libc::EBADF));
    }

    /// #3162: 引き当て損ね・相手が切った接続の引き当て・手放した後のどれでも札を残さない（残すと、次の走査も
    /// 受け入れのスレッドの後始末も止まる）
    #[cfg(unix)]
    #[test]
    fn issue3162_引き当て損ねても相手が切っていても札を残さない() {
        let listener = std::net::TcpListener::bind(SocketAddr::from((LOOPBACK, 0))).expect("bind");
        let local = listener.local_addr().expect("addr");
        let client = TcpStream::connect(local).expect("connect");
        let (accepted, peer) = listener.accept().expect("accept");
        let (tx, rx) = std::sync::mpsc::channel();
        // 止まった形をハングではなく FAILED にするため、別のスレッドで通して上限つきで待つ
        std::thread::spawn(move || {
            let nowhere = SocketAddr::from((LOOPBACK, 1));
            assert!(adopt_upgraded_socket(local, nowhere).is_none());
            let kept = adopt_upgraded_socket(local, peer).expect("引き当てる");
            drop(client);
            // 複製を 1 本持ったまま、もう 1 本を引き当てて手放す（相手が切った後は引き当たらないこともある）
            drop(adopt_upgraded_socket(local, peer));
            drop(accepted);
            // 複製が最後の 1 本でも同じ
            drop(kept);
            assert!(adopt_upgraded_socket(local, peer).is_none());
            let _ = tx.send(accepted_conns(local).len());
        });
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(30)),
            Ok(0),
            "札を持ったまま複製を手放して止まった"
        );
    }

    /// #3068: Windows は待ち受けに当てた受信の期限を、受け入れた接続が受け継ぐ（受け入れた接続を列挙できない
    /// Windows で、要求を送らない相手の読みを OS の期限で戻すのはこの受け継ぎ）
    #[cfg(windows)]
    #[test]
    fn issue3068_windowsは待ち受けの受信の期限を受け入れた接続が受け継ぐ() {
        let stall = Duration::from_millis(1500);
        let listener = std::net::TcpListener::bind(SocketAddr::from((LOOPBACK, 0))).expect("bind");
        imp::prepare_listener_recv_stall(&listener, stall).expect("待ち受けへ当てられる");
        let addr = listener.local_addr().expect("addr");
        let _client = TcpStream::connect(addr).expect("connect");
        let (accepted, _) = listener.accept().expect("accept");
        let got = accepted
            .read_timeout()
            .expect("読める")
            .expect("受け入れた接続が受信の期限を受け継いでいない");
        assert!(
            got.abs_diff(stall) < Duration::from_millis(20),
            "受け継いだ期限が違う: {got:?}（当てたのは {stall:?}）"
        );
    }

    /// #3068: macOS は待ち受けに当てた受信の期限も受け入れた接続が**受け継がない**（実測）。だから unix は
    /// 受け入れた接続を見張って畳む（`remote_http_recv::ConnWatch`）。受け継ぐように変わったら見張りは要らなくなる
    #[cfg(target_os = "macos")]
    #[test]
    fn issue3068_macosは待ち受けの受信の期限を受け継がない() {
        use std::os::unix::io::{AsRawFd, FromRawFd};
        let listener = std::net::TcpListener::bind(SocketAddr::from((LOOPBACK, 0))).expect("bind");
        // SAFETY: 待ち受けの fd を借りて SO_RCVTIMEO を当てるだけ（ManuallyDrop で閉じない）
        let borrowed =
            std::mem::ManuallyDrop::new(unsafe { TcpStream::from_raw_fd(listener.as_raw_fd()) });
        borrowed
            .set_read_timeout(Some(Duration::from_millis(1500)))
            .expect("待ち受けへ当てられる");
        let _client = TcpStream::connect(listener.local_addr().unwrap()).expect("connect");
        let (accepted, _) = listener.accept().expect("accept");
        assert_eq!(accepted.read_timeout().expect("読める"), None);
    }

    /// #3068: 受け入れた接続を列挙する（待ち受け自身と、同じ機械から繋いだ側のソケットは入らない）
    #[cfg(unix)]
    #[test]
    fn issue3068_受け入れた接続だけを列挙する() {
        let listener = std::net::TcpListener::bind(SocketAddr::from((LOOPBACK, 0))).expect("bind");
        let local = listener.local_addr().expect("addr");
        let c1 = TcpStream::connect(local).expect("connect");
        let c2 = TcpStream::connect(local).expect("connect");
        let (_a1, p1) = listener.accept().expect("accept");
        let (_a2, p2) = listener.accept().expect("accept");
        assert_eq!(
            (p1, p2),
            (c1.local_addr().unwrap(), c2.local_addr().unwrap())
        );
        let mut peers: Vec<SocketAddr> = accepted_conns(local)
            .iter()
            .map(AcceptedConn::peer)
            .collect();
        peers.sort_by_key(SocketAddr::port);
        let mut want = vec![p1, p2];
        want.sort_by_key(SocketAddr::port);
        assert_eq!(
            peers, want,
            "受け入れた 2 本だけ（待ち受けと繋いだ側は入らない）"
        );
        assert!(can_list_accepted());
    }

    /// #3068: 受け入れた接続を畳むと、その接続を読み待ちのスレッド（tiny_http の接続ごとのスレッドの形）が EOF で戻り、
    /// 相手も EOF を見る。掴んだ取っておきの fd は畳んだ後に手放す（接続の参照を残さない）
    #[cfg(unix)]
    #[test]
    fn issue3068_取っておきのfdで畳むと読み待ちのスレッドが戻る() {
        use std::io::Read;
        let listener = std::net::TcpListener::bind(SocketAddr::from((LOOPBACK, 0))).expect("bind");
        let local = listener.local_addr().expect("addr");
        let mut client = TcpStream::connect(local).expect("connect");
        let (accepted, peer) = listener.accept().expect("accept");
        let reader = std::thread::spawn(move || {
            let mut accepted = accepted;
            let mut buf = [0u8; 16];
            accepted.read(&mut buf).map_err(|e| e.kind())
        });
        let slot = CloseSlot::new().expect("取っておきの fd");
        let conn = accepted_conns(local)
            .into_iter()
            .find(|c| c.peer() == peer)
            .expect("受け入れた接続");
        shutdown_accepted(&conn, local, Some(&slot)).expect("畳める");
        assert_eq!(
            reader.join().expect("読み手"),
            Ok(0),
            "読み待ちが EOF で戻る"
        );
        client
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let mut buf = [0u8; 16];
        assert_eq!(client.read(&mut buf).expect("相手は EOF を見る"), 0);
        // 取っておきの fd は `/dev/null` へ戻っている（接続の 4 つ組を持たない）
        assert_eq!(imp::slot_peer_for_test(&slot.inner), None);
    }

    /// #3068: 列挙の後に接続が閉じて fd 番号が別の接続に使い回されても、別の接続は畳まない
    #[cfg(unix)]
    #[test]
    fn issue3068_使い回された番号の別の接続は畳まない() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind(SocketAddr::from((LOOPBACK, 0))).expect("bind");
        let local = listener.local_addr().expect("addr");
        let _c1 = TcpStream::connect(local).expect("connect");
        let (a1, p1) = listener.accept().expect("accept");
        let stale = accepted_conns(local)
            .into_iter()
            .find(|c| c.peer() == p1)
            .expect("1 本目");
        drop(a1);
        // 2 本目は（多くの場合）1 本目の fd 番号を使い回す
        let mut c2 = TcpStream::connect(local).expect("connect");
        let (mut a2, _) = listener.accept().expect("accept");
        let slot = CloseSlot::new().expect("取っておきの fd");
        assert!(
            shutdown_accepted(&stale, local, Some(&slot)).is_err(),
            "閉じた接続の番号では畳まない（使い回された先の 4 つ組が違う / 閉じている）"
        );
        // 2 本目はそのまま使える
        c2.write_all(b"ping").unwrap();
        a2.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let mut buf = [0u8; 4];
        a2.read_exact(&mut buf).expect("2 本目は畳まれていない");
        assert_eq!(&buf, b"ping");
    }

    /// #3068: fd 表が満杯でも取っておきの fd で畳める（空いた fd を要る複製では畳めない）
    #[cfg(unix)]
    #[test]
    fn issue3068_fd表が満杯でも取っておきのfdで畳める() {
        // fd の上限を下げるので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(issue3068_fd表が満杯でも取っておきのfdで畳める) {
            return;
        }
        use std::io::Read;
        let listener = std::net::TcpListener::bind(SocketAddr::from((LOOPBACK, 0))).expect("bind");
        let local = listener.local_addr().expect("addr");
        let mut client = TcpStream::connect(local).expect("connect");
        let (_accepted, peer) = listener.accept().expect("accept");
        let slot = CloseSlot::new().expect("取っておきの fd");
        let mut filled = crate::test_fd_fill::fill();
        // 満杯でも列挙できる（`/dev/fd` を開けないので soft の上限まで総当たり）
        let conns = accepted_conns(local);
        let conn = conns
            .iter()
            .find(|c| c.peer() == peer)
            .expect("満杯でも受け入れた接続を列挙できる");
        let dup = shutdown_accepted(conn, local, None);
        assert!(
            dup.is_err(),
            "空いた fd を要る複製は満杯だと畳めない: {dup:?}"
        );
        shutdown_accepted(conn, local, Some(&slot)).expect("取っておきの fd なら満杯でも畳める");
        filled.restore();
        client
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let mut buf = [0u8; 4];
        assert_eq!(client.read(&mut buf).expect("相手は EOF を見る"), 0);
    }

    #[test]
    fn ループバックはバインドでポートが確定し表示できる() {
        let (server, ep) = bind(&EndpointSpec::Loopback).expect("bind できる");
        let port = ep.port().expect("ポートがある");
        assert!(port > 0, "エフェメラルポートが割り当たる");
        assert_eq!(ep, Endpoint::Loopback(port));
        assert_eq!(ep.describe(), format!("127.0.0.1:{port}"));
        assert_eq!(ep.kind_str(), "loopback-tcp");
        assert!(ep.socket_path().is_none());
        // バインド先は 127.0.0.1 限定（LAN へ露出しない）
        let addr = server.server_addr().to_ip().expect("ip アドレス");
        assert_eq!(addr.ip().to_string(), "127.0.0.1");
        drop(server);
    }

    #[test]
    fn 待ち受けていないループバックポートはprobeでfalse() {
        // **解放したてのエフェメラルポートを使わない**: OS がすぐ再利用するので
        // 並列テストや混んだ CI では「別の誰かが listen 中」になりうる（実際 CI で落ちた）。
        // 特権ポートの 1 番なら非 root では bind できず、接続は拒否（またはタイムアウト）
        // に落ちるので、どちらの経路でも false が返る
        assert!(!probe_alive(&Endpoint::Loopback(1)));
    }

    #[test]
    fn 存在しないudsパスはprobeでfalse() {
        let missing = std::env::temp_dir().join(format!(
            "tako-local-endpoint-absent-{}.sock",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&missing);
        assert!(!probe_alive(&Endpoint::Unix(missing)));
    }

    #[test]
    fn 待ち受け中のループバックはprobeでtrue() {
        let (server, ep) = bind(&EndpointSpec::Loopback).expect("bind できる");
        assert!(probe_alive(&ep));
        drop(server);
    }

    // --- 待ち受けの持ち手と張り直し（#3060）---

    /// tiny_http が持つ待ち受けを引き当てて持ち手を作り、見張りは tiny_http の受け入れのスレッドが居なくなる
    /// （Server を捨てる）と false になる。持ち手が開いている間は同じポートで新しい Server を立てて答える
    #[cfg(unix)]
    #[test]
    fn issue3060_待ち受けを引き当てて同じポートで立て直せる() {
        use std::io::{Read, Write};
        let (server, ep) = bind(&EndpointSpec::Loopback).expect("bind できる");
        let (keeper, watch) = adopt_listener(&server, &ep).expect("待ち受けを引き当てる");
        assert_eq!(listener_alive(&watch), Some(true));
        // tiny_http の Server を捨てる = 受け入れのスレッドが抜けて待ち受けの fd を閉じる
        drop(server);
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while listener_alive(&watch) != Some(false) && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(listener_alive(&watch), Some(false), "閉じたのを見つけない");
        // 持ち手が開いているのでポートは生きている（待ち行列に入る）
        assert!(probe_alive(&ep));
        let (again, watch2) = keeper.spawn_server().expect("同じソケットで立て直す");
        assert_eq!(listener_alive(&watch2), Some(true));
        let port = ep.port().expect("ポート");
        let client = std::thread::spawn(move || {
            let mut s = TcpStream::connect((LOOPBACK, port)).expect("繋がる");
            s.write_all(b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
                .expect("送れる");
            let mut out = String::new();
            let _ = s.read_to_string(&mut out);
            out
        });
        let request = again
            .recv_timeout(Duration::from_secs(20))
            .expect("受ける")
            .expect("要求が来る");
        request
            .respond(tiny_http::Response::from_string("again"))
            .expect("答える");
        assert!(client.join().expect("相手").ends_with("again"));
    }

    /// UDS の待ち受けも引き当てる（自分側の名前 = パスで突き合わせる）
    #[cfg(unix)]
    #[test]
    fn issue3060_udsの待ち受けも引き当てる() {
        let dir = tako_core::test_residue::ScratchDir::new("le3060");
        let sock = dir.path().join("s");
        let (server, ep) = bind(&EndpointSpec::Unix(sock.clone())).expect("UDS で待ち受ける");
        let (_keeper, watch) = adopt_listener(&server, &ep).expect("UDS の待ち受けを引き当てる");
        assert_eq!(listener_alive(&watch), Some(true));
        // 別のパスは引き当てない
        assert!(adopt_listener(&server, &Endpoint::Unix(dir.path().join("other"))).is_none());
        drop(server);
    }

    /// 張り直す前の UDS の Server を手放してもパスは消えない（tiny_http の Server は drop でパスを消す）。
    /// ループバックは drop する（受け入れのスレッドを止める）
    #[cfg(unix)]
    #[test]
    fn issue3060_張り直す前のudsのserverを手放してもパスは残る() {
        let dir = tako_core::test_residue::ScratchDir::new("le3060r");
        let sock = dir.path().join("s");
        let (server, ep) = bind(&EndpointSpec::Unix(sock.clone())).expect("UDS で待ち受ける");
        release_retired(std::sync::Arc::new(server), &ep);
        assert!(sock.exists(), "手放したらパスが消えた");
        // 比較: drop するとパスは消える（tiny_http の振る舞い。これが変わったら手放し方を見直す）
        let sock2 = dir.path().join("t");
        let (server2, _) = bind(&EndpointSpec::Unix(sock2.clone())).expect("UDS で待ち受ける");
        drop(server2);
        assert!(
            !sock2.exists(),
            "tiny_http の Server の drop がパスを消さなくなった"
        );
    }

    /// 持ち手が無いときの張り直し（Windows の経路）: 空いた同じポートへ張り直す。UDS は張り直さない
    #[test]
    fn issue3060_持ち手なしは空いた同じポートへ張り直す() {
        let (server, ep) = bind(&EndpointSpec::Loopback).expect("bind できる");
        // 受け入れのスレッドが抜けて待ち受けを閉じるのは drop の後（非同期）。空くまでやり直す（本番も間を置いてやり直す）
        drop(server);
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        let again = loop {
            match rebind_same(&ep, crate::remote_ws_feed::listener_send_stall()) {
                Ok(s) => break s,
                Err(e) if std::time::Instant::now() < deadline => {
                    assert_eq!(e.kind(), io::ErrorKind::AddrInUse, "{e}");
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(e) => panic!("同じポートへ張り直せない: {e}"),
            }
        };
        let port = again.server_addr().to_ip().expect("ip").port();
        assert_eq!(Some(port), ep.port());
        let Err(err) = rebind_same(&Endpoint::Unix(PathBuf::from("/nonexistent/s")), None) else {
            panic!("UDS を張り直した");
        };
        assert_eq!(err.kind(), io::ErrorKind::Unsupported);
    }

    /// 張り直しの記録は OS の誤りを短い名前で残す（知らない番号・番号の無い誤りも 1 語）
    #[test]
    fn issue3060_誤りの名前は短い識別子() {
        #[cfg(unix)]
        {
            assert_eq!(
                os_error_name(&io::Error::from_raw_os_error(libc::EMFILE)),
                "EMFILE"
            );
            assert_eq!(
                os_error_name(&io::Error::from_raw_os_error(libc::ECONNABORTED)),
                "ECONNABORTED"
            );
        }
        #[cfg(windows)]
        {
            assert_eq!(
                os_error_name(&io::Error::from_raw_os_error(10024)),
                "WSAEMFILE"
            );
            assert_eq!(
                os_error_name(&io::Error::from_raw_os_error(10053)),
                "WSAECONNABORTED"
            );
        }
        assert_eq!(
            os_error_name(&io::Error::from_raw_os_error(99_999)),
            "os_error_99999"
        );
        assert_eq!(os_error_name(&io::Error::other("x")), "Other");
    }

    // --- 接続元プロセスの検証（#841）---

    /// テスト中だけ環境変数を差し替える（drop で必ず戻す）。
    /// env はプロセスに 1 つなので、呼ぶのは `run_alone!` を通した子の中だけ（#2400。以前は
    /// モジュールの `ENV_LOCK` で囲んでいたが、同じ env を読む `remote` のテストは別のロックだった）
    struct EnvGuard(&'static str, Option<String>);
    impl EnvGuard {
        fn set(key: &'static str, value: &str) -> Self {
            tako_core::test_child::assert_alone("EnvGuard::set");
            let old = std::env::var(key).ok();
            std::env::set_var(key, value);
            Self(key, old)
        }
    }
    impl Drop for EnvGuard {
        fn drop(&mut self) {
            // tako:env-write-ok 戻すだけ（作る側の set が assert_alone で子の中を確かめている）
            match &self.1 {
                Some(v) => std::env::set_var(self.0, v),
                None => std::env::remove_var(self.0),
            }
        }
    }

    /// 自分自身へループバック接続を張り、その接続を検証にかける（drop で閉じる）
    struct SelfConnection {
        _listener: std::net::TcpListener,
        _accepted: std::net::TcpStream,
        client: std::net::TcpStream,
        endpoint: Endpoint,
    }
    impl SelfConnection {
        fn new() -> Self {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("listen");
            let port = listener.local_addr().expect("addr").port();
            let client = std::net::TcpStream::connect(("127.0.0.1", port)).expect("connect");
            let (accepted, _) = listener.accept().expect("accept");
            Self {
                _listener: listener,
                _accepted: accepted,
                client,
                endpoint: Endpoint::Loopback(port),
            }
        }
        fn peer(&self) -> Option<SocketAddr> {
            self.client.local_addr().ok()
        }
        /// 自分の実行ファイル名（信頼名の追加で「正規の tailscaled」を代理する）
        fn own_image_name() -> String {
            std::env::current_exe()
                .ok()
                .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                .expect("自分の実行ファイル名")
        }
    }

    #[test]
    fn tailscaleデーモンの名前判定は設置場所に依らない() {
        // env を書き換えるので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(tailscaleデーモンの名前判定は設置場所に依らない)
        {
            return;
        }
        std::env::remove_var(TRUSTED_PEER_NAMES_ENV);
        // 実測で確認した 3 系統（Homebrew standalone / macOS GUI のシステム拡張 / Windows）
        assert!(looks_like_tailscale_daemon("tailscaled"));
        assert!(looks_like_tailscale_daemon(
            "io.tailscale.ipn.macsys.network-extension"
        ));
        assert!(looks_like_tailscale_daemon("tailscaled.exe"));
        assert!(looks_like_tailscale_daemon("Tailscale.EXE"), "大小は無視");
        assert!(looks_like_tailscale_daemon("tailscale-ipn.exe"));
        // 名前が違えば通さない
        assert!(!looks_like_tailscale_daemon("evil"));
        assert!(!looks_like_tailscale_daemon("bash"));
        assert!(!looks_like_tailscale_daemon(""));
        // 想定外の導入形態は環境変数で足せる（設置場所ではなく**名前**を足す口）
        let _env = EnvGuard::set(TRUSTED_PEER_NAMES_ENV, " ts-proxy.exe ,, other ");
        assert!(looks_like_tailscale_daemon("ts-proxy"));
        assert!(looks_like_tailscale_daemon("other.exe"));
        assert!(!looks_like_tailscale_daemon("evil"));
    }

    #[test]
    fn udsエンドポイントは接続元検証を通さない() {
        // **プラットフォームではなくエンドポイントの形**で分岐する（受け入れ条件 4）。
        // UDS は socket 0600 + 親 0700 で別ユーザーの接続自体が起きない
        let uds = Endpoint::Unix(PathBuf::from("/tmp/x.sock"));
        assert_eq!(verify_peer(&uds, None), PeerTrust::NotRequired);
        assert_eq!(
            verify_peer(&uds, Some("127.0.0.1:1".parse().expect("addr"))),
            PeerTrust::NotRequired
        );
        assert!(verify_peer(&uds, None).accepts_forwarded_headers());
    }

    #[test]
    fn tailscaledでないローカルプロセスの接続は拒否される() {
        // env を書き換えるので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(tailscaledでないローカルプロセスの接続は拒否される)
        {
            return;
        }
        std::env::remove_var(LEGACY_ENV);
        std::env::remove_var(TRUSTED_PEER_NAMES_ENV);
        let conn = SelfConnection::new();
        // このテストプロセスは tailscaled ではない = 実行ファイルゲートで落ちる
        assert_eq!(
            verify_peer(&conn.endpoint, conn.peer()),
            PeerTrust::Rejected(PeerReject::NotTailscaleDaemon),
            "所有者は自分なので所有者ゲートは通り、名前で落ちる"
        );
        assert!(!verify_peer(&conn.endpoint, conn.peer()).accepts_forwarded_headers());
    }

    #[test]
    fn 信頼名に載せた接続元は通る() {
        // env を書き換えるので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(信頼名に載せた接続元は通る) {
            return;
        }
        std::env::remove_var(LEGACY_ENV);
        let conn = SelfConnection::new();
        // 「正規の tailscaled からの接続」の代理（実 tailscaled は root で動くので
        // テストからは起こせない。名前の集合だけを差し替えて経路全体を通す）
        let _env = EnvGuard::set(TRUSTED_PEER_NAMES_ENV, &SelfConnection::own_image_name());
        assert_eq!(
            verify_peer(&conn.endpoint, conn.peer()),
            PeerTrust::Trusted {
                name_from: ImageNameSource::Image,
                pid_from: PeerLookup::SocketList,
            },
            "所有者ゲート + 実行ファイルゲートの両方を通れば信頼する。\
             自分のプロセスは開けるので、名前は従来どおりパスから引く（#2773 の落とし先を通らない）"
        );
    }

    // --- OpenProcess で開けない接続元の名前（#2773）---

    /// `OpenProcess` の失敗を注入した名前の引き方（在籍表は `roster` を渡す）。
    /// 落とし先の判定は本番と同じ `procinfo::resolve_image_name` の 1 実装
    fn open_fails(
        roster: impl FnOnce() -> Option<Vec<tako_core::platform::procinfo::ProcEntry>>,
    ) -> impl FnOnce(u32) -> Option<ImageName> {
        move |pid| tako_core::platform::procinfo::resolve_image_name(pid, None, roster)
    }

    /// 在籍表に 1 行だけ載せる（`pid` の実行ファイル名が `name`）
    fn roster_of(
        pid: u32,
        name: &str,
    ) -> impl FnOnce() -> Option<Vec<tako_core::platform::procinfo::ProcEntry>> {
        let name = name.to_string();
        move || {
            Some(vec![tako_core::platform::procinfo::ProcEntry {
                pid,
                ppid: 4,
                name,
            }])
        }
    }

    #[test]
    fn 開けない接続元は在籍表の名前でtailscaledと分かれば通る() {
        // env を読む（LEGACY / 信頼名）ので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(開けない接続元は在籍表の名前でtailscaledと分かれば通る)
        {
            return;
        }
        std::env::remove_var(LEGACY_ENV);
        std::env::remove_var(TRUSTED_PEER_NAMES_ENV);
        let conn = SelfConnection::new();
        // 接続元の pid は本物（自分）を表から引く。名前だけを「OpenProcess で開けず、
        // 在籍表には tailscaled.exe と載っている」= 非昇格から見た LocalSystem の tailscaled にする
        let me = std::process::id();
        assert_eq!(
            verify_peer_naming(
                &conn.endpoint,
                conn.peer(),
                tako_core::platform::procinfo::loopback_tcp_peer,
                open_fails(roster_of(me, "tailscaled.exe"))
            ),
            PeerTrust::Trusted {
                name_from: ImageNameSource::Roster,
                pid_from: PeerLookup::SocketList,
            },
            "OpenProcess で開けなくても、在籍表の名前が tailscaled なら通す（#2773）"
        );
    }

    #[test]
    fn 開けない接続元は在籍表の名前が別名なら断る() {
        // env を読む（LEGACY / 信頼名）ので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(開けない接続元は在籍表の名前が別名なら断る) {
            return;
        }
        std::env::remove_var(LEGACY_ENV);
        std::env::remove_var(TRUSTED_PEER_NAMES_ENV);
        let conn = SelfConnection::new();
        let me = std::process::id();
        assert_eq!(
            verify_peer_naming(
                &conn.endpoint,
                conn.peer(),
                tako_core::platform::procinfo::loopback_tcp_peer,
                open_fails(roster_of(me, "evil.exe"))
            ),
            PeerTrust::Rejected(PeerReject::NotTailscaleDaemon),
            "落とし先の名前も同じ名前ゲートにかける"
        );
    }

    #[test]
    fn 開けない接続元は在籍表でも引けなければ断る() {
        // env を読む（LEGACY / 信頼名）ので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(開けない接続元は在籍表でも引けなければ断る) {
            return;
        }
        std::env::remove_var(LEGACY_ENV);
        std::env::remove_var(TRUSTED_PEER_NAMES_ENV);
        let conn = SelfConnection::new();
        let me = std::process::id();
        // 在籍表そのものが取れない（Toolhelp の失敗 / 在籍表を持たない OS）
        assert_eq!(
            verify_peer_naming(
                &conn.endpoint,
                conn.peer(),
                tako_core::platform::procinfo::loopback_tcp_peer,
                open_fails(|| None)
            ),
            PeerTrust::Rejected(PeerReject::ImageUnknown),
            "パスでも在籍表でも引けなければ今までどおり断る（fail-closed）"
        );
        // 在籍表は取れたが、その pid が載っていない（引いた直後に居なくなった）
        assert_eq!(
            verify_peer_naming(
                &conn.endpoint,
                conn.peer(),
                tako_core::platform::procinfo::loopback_tcp_peer,
                open_fails(roster_of(me.wrapping_add(1), "tailscaled.exe"))
            ),
            PeerTrust::Rejected(PeerReject::ImageUnknown),
            "別の pid の tailscaled を接続元と取り違えない"
        );
        // 載っているが名前が空
        assert_eq!(
            verify_peer_naming(
                &conn.endpoint,
                conn.peer(),
                tako_core::platform::procinfo::loopback_tcp_peer,
                open_fails(roster_of(me, "  "))
            ),
            PeerTrust::Rejected(PeerReject::ImageUnknown),
            "名前の無い行を名前として使わない"
        );
    }

    /// 本物の在籍表で落とし先が当たるか（#2773）。Windows は Toolhelp の `szExeFile` から
    /// 自分の名前を引けて信頼名の宣言で通る。在籍表を持たない OS は今までどおり
    /// `ImageUnknown`（Windows 以外の挙動は変えない）
    #[test]
    fn 開けない接続元の落とし先は本物の在籍表を引く() {
        // env を書き換えるので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(開けない接続元の落とし先は本物の在籍表を引く)
        {
            return;
        }
        std::env::remove_var(LEGACY_ENV);
        let conn = SelfConnection::new();
        let _env = EnvGuard::set(TRUSTED_PEER_NAMES_ENV, &SelfConnection::own_image_name());
        let trust = verify_peer_naming(
            &conn.endpoint,
            conn.peer(),
            tako_core::platform::procinfo::loopback_tcp_peer,
            open_fails(tako_core::platform::procinfo::snapshot_checked),
        );
        if tako_core::platform::procinfo::snapshot_supported() {
            assert_eq!(
                trust,
                PeerTrust::Trusted {
                    name_from: ImageNameSource::Roster,
                    pid_from: PeerLookup::SocketList,
                },
                "在籍表から自分の実行ファイル名を引けるはず"
            );
        } else {
            assert_eq!(
                trust,
                PeerTrust::Rejected(PeerReject::ImageUnknown),
                "在籍表を持たない OS は落とし先が無い = 従来どおり断る"
            );
        }
    }

    #[test]
    fn 材料が無ければ拒否側へ倒れる() {
        // env を書き換えるので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(材料が無ければ拒否側へ倒れる) {
            return;
        }
        std::env::remove_var(LEGACY_ENV);
        let ep = Endpoint::Loopback(40001);
        // 接続元アドレスが取れない
        assert_eq!(
            verify_peer(&ep, None),
            PeerTrust::Rejected(PeerReject::NoPeerAddr)
        );
        // ループバック以外（bind は 127.0.0.1 限定なので本来起きないが fail-closed）
        assert_eq!(
            verify_peer(&ep, Some("10.0.0.1:40002".parse().expect("addr"))),
            PeerTrust::Rejected(PeerReject::NotLoopback)
        );
        // 存在しない接続（= 接続が既に閉じた後と同じ）。
        // **攻撃者が接続を即閉じても素通りしない**ことをここで固定する
        assert_eq!(
            verify_peer(&ep, Some("127.0.0.1:40002".parse().expect("addr"))),
            PeerTrust::Rejected(PeerReject::Unresolved)
        );
    }

    #[test]
    fn 閉じた接続でも所有者を取り違えない() {
        // env を書き換えるので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(閉じた接続でも所有者を取り違えない) {
            return;
        }
        std::env::remove_var(LEGACY_ENV);
        std::env::remove_var(TRUSTED_PEER_NAMES_ENV);
        // ブロックを抜けた時点で両端が閉じる。
        // 実測（macOS）: 閉じた直後の 4 つ組は TIME_WAIT として表に残り、所有者は
        // **元の持ち主のまま**引ける。4 つ組が予約されているあいだ別プロセスが
        // 同じ組を名乗ることはできないので、取り違えは起きない。
        // 表から消えたあとは `Unresolved` = 拒否側（`材料が無ければ拒否側へ倒れる`）
        let (endpoint, peer) = {
            let conn = SelfConnection::new();
            (conn.endpoint.clone(), conn.peer())
        };
        let trust = verify_peer(&endpoint, peer);
        assert!(
            matches!(
                trust,
                PeerTrust::Rejected(PeerReject::NotTailscaleDaemon)
                    | PeerTrust::Rejected(PeerReject::Unresolved)
            ),
            "閉じた接続が信頼へ転ぶことは無い: {trust:?}"
        );
    }

    #[test]
    fn 検証結果はキャッシュしない() {
        // env を書き換えるので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(検証結果はキャッシュしない) {
            return;
        }
        std::env::remove_var(LEGACY_ENV);
        std::env::remove_var(TRUSTED_PEER_NAMES_ENV);
        let conn = SelfConnection::new();
        assert_eq!(
            verify_peer(&conn.endpoint, conn.peer()),
            PeerTrust::Rejected(PeerReject::NotTailscaleDaemon)
        );
        // 同じ接続でも**毎回引き直す**。`procinfo::image_path` は「いまのファイル名」を
        // 返す（#936）ので、pid が別の実行ファイルに置き換わった直後から結果が変わる。
        // キャッシュを挟むと、その瞬間だけ古い判定で通してしまう
        let _env = EnvGuard::set(TRUSTED_PEER_NAMES_ENV, &SelfConnection::own_image_name());
        assert_eq!(
            verify_peer(&conn.endpoint, conn.peer()),
            PeerTrust::Trusted {
                name_from: ImageNameSource::Image,
                pid_from: PeerLookup::SocketList,
            },
            "同じ接続でも材料が変われば判定も変わる（= 前回の答えを使い回していない）"
        );
    }

    #[test]
    fn legacyは検証を切って旧挙動へ戻す() {
        // env を書き換えるので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(legacyは検証を切って旧挙動へ戻す) {
            return;
        }
        std::env::remove_var(TRUSTED_PEER_NAMES_ENV);
        let conn = SelfConnection::new();
        assert!(matches!(
            verify_peer(&conn.endpoint, conn.peer()),
            PeerTrust::Rejected(_)
        ));
        let _env = EnvGuard::set(LEGACY_ENV, "1");
        assert!(legacy_mode());
        assert_eq!(
            verify_peer(&conn.endpoint, conn.peer()),
            PeerTrust::NotRequired,
            "A/B の逃げ道: 検証前の挙動（XFF を無条件に信じる）を再現する"
        );
    }

    // --- ソケット表で引けず nettop で引いた接続元（#3010）---

    /// 4 つ組から引いた接続元（nettop の口の形）を返す解決器
    #[cfg(unix)]
    fn resolved(pid: u32, uid: u32) -> impl FnOnce(u16, u16) -> Option<LoopbackPeer> {
        move |_, _| {
            Some(LoopbackPeer {
                pid,
                uid: Some(uid),
                via: PeerLookup::Nettop,
            })
        }
    }

    /// 実行ファイル名をパスから引けた形
    #[cfg(unix)]
    fn named(name: &str) -> impl FnOnce(u32) -> Option<ImageName> {
        let name = name.to_string();
        move |_| {
            Some(ImageName {
                name,
                source: ImageNameSource::Image,
            })
        }
    }

    /// 報告（#3010）の 2 つの形と、従来どおり断る形を、同じ 2 つのゲートに通す。
    /// 接続元の引き方（ソケット表 → nettop）は tako-core の `procinfo` の単体テストが実物で押さえる
    #[cfg(unix)]
    #[test]
    fn nettopで引いた接続元も所有者と名前のゲートを通る() {
        // env を読む（LEGACY / 信頼名）ので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(nettopで引いた接続元も所有者と名前のゲートを通る)
        {
            return;
        }
        std::env::remove_var(LEGACY_ENV);
        std::env::remove_var(TRUSTED_PEER_NAMES_ENV);
        std::env::remove_var(tako_core::platform::procinfo::ISSUE3010_LEGACY_ENV);
        let ep = Endpoint::Loopback(61064);
        let peer = Some("127.0.0.1:61464".parse().expect("addr"));
        let me = tako_core::platform::procinfo::current_uid().expect("unix は uid を引ける");
        let trusted = PeerTrust::Trusted {
            name_from: ImageNameSource::Image,
            pid_from: PeerLookup::Nettop,
        };
        // 1) Homebrew 版: root の tailscaled
        assert_eq!(
            verify_peer_naming(&ep, peer, resolved(412, 0), named("tailscaled")),
            trusted,
            "root の tailscaled は通る"
        );
        // 2) App Store 版: ログインユーザーで動くサンドボックスの中の拡張
        assert_eq!(
            verify_peer_naming(&ep, peer, resolved(977, me), named("IPNExtension")),
            trusted,
            "App Store 版の拡張（IPNExtension）は通る"
        );
        // 3) 別 OS ユーザーのプロセスは名前が tailscaled でも断る（所有者ゲート）
        let other = if me == 501 { 502 } else { 501 };
        assert_eq!(
            verify_peer_naming(&ep, peer, resolved(66, other), named("tailscaled")),
            PeerTrust::Rejected(PeerReject::OwnerUntrusted),
            "別 uid の偽 tailscaled は通さない"
        );
        assert_eq!(
            verify_peer_naming(&ep, peer, resolved(66, other), named("IPNExtension")),
            PeerTrust::Rejected(PeerReject::OwnerUntrusted),
            "別 uid の偽 IPNExtension も通さない"
        );
        // 4) 同じユーザーでも tailscale でないプロセスは断る（名前ゲート）
        for name in ["python3", "curl", "IPNExtension-evil", "ipnext"] {
            assert_eq!(
                verify_peer_naming(&ep, peer, resolved(77, me), named(name)),
                PeerTrust::Rejected(PeerReject::NotTailscaleDaemon),
                "`{name}` は tailscale デーモンではない（完全一致でしか足さない）"
            );
        }
        // 5) どの口でも引けなければ従来どおり断る（fail-closed）
        assert_eq!(
            verify_peer_naming(&ep, peer, |_, _| None, named("tailscaled")),
            PeerTrust::Rejected(PeerReject::Unresolved)
        );
        // 6) 引けたが名前を読めない（引いた直後に居なくなった）
        assert_eq!(
            verify_peer_naming(&ep, peer, resolved(412, 0), |_| None),
            PeerTrust::Rejected(PeerReject::ImageUnknown)
        );
    }

    /// App Store 版の名前は完全一致で、A/B（`TAKO_3010_LEGACY=1`）は修正前の形 = 数えない
    #[test]
    fn app_store版の拡張の名前は完全一致で数える() {
        assert!(known_daemon_name(&peer_name_stem("IPNExtension"), false));
        assert!(known_daemon_name(
            &peer_name_stem("ipnextension.exe"),
            false
        ));
        assert!(!known_daemon_name(&peer_name_stem("IPNExtension"), true));
        assert!(!known_daemon_name(&peer_name_stem("IPNExtension2"), false));
        assert!(!known_daemon_name(
            &peer_name_stem("my-ipnextension"),
            false
        ));
        assert!(!known_daemon_name("", false));
    }

    #[test]
    fn 理由コードは安定していて中身を明かさない() {
        for r in [
            PeerReject::NoPeerAddr,
            PeerReject::NotLoopback,
            PeerReject::Unresolved,
            PeerReject::OwnerUntrusted,
            PeerReject::ImageUnknown,
            PeerReject::NotTailscaleDaemon,
        ] {
            assert!(!r.code().is_empty());
            assert!(r.code().is_ascii(), "コードはログ・JSON 用の ascii");
            for lang in [tako_core::i18n::Lang::Ja, tako_core::i18n::Lang::En] {
                let text = r.describe_in(lang);
                assert!(!text.is_empty());
                // 接続元のパス・IP・pid は説明に載せない（診断ログへ漏らさない）
                assert!(!text.contains('/'));
                assert!(!text.contains("127."));
            }
        }
        assert_eq!(
            PeerReject::NotTailscaleDaemon.code(),
            "not_tailscale_daemon"
        );
    }

    #[test]
    fn 所有者ゲートの種類はプラットフォームで決まる() {
        // unix はソケットの所有ユーザーを引けるので強制できる。
        // Windows は引く手段が無いので「強制できない」と名乗る（status に出る）
        assert_eq!(
            owner_check_kind(),
            if cfg!(unix) { "uid" } else { "unavailable" }
        );
    }

    #[test]
    fn udsの表示は接頭辞unixを持つ() {
        let ep = Endpoint::Unix(PathBuf::from("/tmp/x.sock"));
        assert_eq!(ep.describe(), "unix:/tmp/x.sock");
        assert_eq!(ep.kind_str(), "unix");
        assert!(ep.port().is_none());
        assert_eq!(ep.socket_path(), Some(Path::new("/tmp/x.sock")));
    }
}
