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
pub fn bind(spec: &EndpointSpec) -> io::Result<(tiny_http::Server, Endpoint)> {
    bind_with_send_stall(spec, crate::remote_ws_feed::listener_send_stall())
}

/// [`bind`] の本体（期限を引数で受ける = テストが腕を選べる）
pub fn bind_with_send_stall(
    spec: &EndpointSpec,
    send_stall: Option<Duration>,
) -> io::Result<(tiny_http::Server, Endpoint)> {
    match spec {
        EndpointSpec::Loopback => {
            let start_err = |e: &dyn std::fmt::Display| {
                io::Error::other(format!("remote API サーバーを起動できない: {e}"))
            };
            // ポート 0 = OS にエフェメラルポートを選ばせる。バインドは 127.0.0.1 限定。
            // tiny_http::Server::http と同じ bind をここで行い、期限を当ててから渡す
            let listener = std::net::TcpListener::bind(SocketAddr::from((LOOPBACK, 0)))
                .map_err(|e| start_err(&e))?;
            if let Some(stall) = send_stall {
                imp::prepare_listener_send_stall(&listener, stall)
                    .map_err(|e| start_err(&format!("送信の期限を当てられない: {e}")))?;
            }
            let server =
                tiny_http::Server::from_listener(listener, None).map_err(|e| start_err(&e))?;
            let port = server
                .server_addr()
                .to_ip()
                .map(|a| a.port())
                .ok_or_else(|| io::Error::other("待ち受けポートを取得できない"))?;
            Ok((server, Endpoint::Loopback(port)))
        }
        EndpointSpec::Unix(path) => {
            let server = imp::bind_unix(path)?;
            Ok((server, Endpoint::Unix(path.clone())))
        }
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
/// - unix: 開いている fd を列挙して `getsockname` / `getpeername` で突き合わせ、`F_DUPFD_CLOEXEC` で複製する
/// - Windows: **引き当てない（None）**。ソケットのハンドルを列挙する口が無く、総当たりで Winsock を呼ぶと
///   ソケットでない同期ハンドル（読み待ちのパイプ等）で I/O の錠を待って固まりうる。送り出しは書き手を
///   別スレッドへ出して進みを見張り（`remote_ws_feed::forward`）、相手の Close は次の書き込みの失敗で知る
/// - UDS: 相手の名前が無く 4 つ組で引き当てられないので、呼び手が呼ばない
pub fn adopt_upgraded_socket(local: SocketAddr, peer: SocketAddr) -> Option<TcpStream> {
    imp::adopt_upgraded_socket(local, peer)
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

    /// 開いている fd から 4 つ組が一致するソケットを探して複製する（#3047。説明は呼び手）
    pub fn adopt_upgraded_socket(local: SocketAddr, peer: SocketAddr) -> Option<TcpStream> {
        for fd in open_fds() {
            if sock_addr(fd, libc::getsockname) != Some(local)
                || sock_addr(fd, libc::getpeername) != Some(peer)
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
            if sock.local_addr().ok() == Some(local) && sock.peer_addr().ok() == Some(peer) {
                return Some(sock);
            }
        }
        None
    }

    /// 開いている fd の一覧（`/dev/fd` = macOS / Linux。読めなければ 0..1024 を総当たりする）
    fn open_fds() -> Vec<libc::c_int> {
        match std::fs::read_dir("/dev/fd") {
            Ok(rd) => rd
                .filter_map(|e| e.ok()?.file_name().to_str()?.parse().ok())
                .collect(),
            Err(_) => (0..1024).collect(),
        }
    }

    type SockNameFn =
        unsafe extern "C" fn(libc::c_int, *mut libc::sockaddr, *mut libc::socklen_t) -> libc::c_int;

    /// fd の自分側 / 相手側の IP アドレス（ソケットでない・IP でない fd は None）
    fn sock_addr(fd: libc::c_int, name: SockNameFn) -> Option<SocketAddr> {
        use std::net::{Ipv6Addr, SocketAddrV6};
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
                let a =
                    unsafe { &*(&ss as *const libc::sockaddr_storage).cast::<libc::sockaddr_in>() };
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

    /// Windows は引き当てない（理由は呼び手 `adopt_upgraded_socket` の説明）
    pub fn adopt_upgraded_socket(_local: SocketAddr, _peer: SocketAddr) -> Option<TcpStream> {
        None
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
