//! remote_fs — SSH 先のディレクトリ・ファイルを SFTP で読む（#65 / #919）
//!
//! # なぜ russh / ssh2 ではなくシステムの `ssh` / `sftp` を呼ぶのか
//!
//! #919 要件 6 と #65 要件 1 は「認証は既存 SSH 設定を再利用する（`~/.ssh/config`・鍵・
//! **ControlMaster の共有で追加認証なし**）」。ControlMaster は OpenSSH のクライアント間で
//! 共有される私的な多重化プロトコルで、**russh / ssh2 からは相乗りできない**。crate を
//! 採ると `~/.ssh/config` の解決（`Match` / `Include` / `ProxyJump` / `IdentityAgent`）・
//! known_hosts の検証と更新・agent・FIDO 鍵・2FA を tako 側で作り直すことになり、
//! それでも「ユーザーが `ssh <host>` で入れる先に tako だけ入れない」状態が残る。
//!
//! さらに ssh2 は libssh2 + OpenSSL の C 依存を持ち込み、#467（Windows 移植）の
//! クロスビルドを重くする。Windows 10 以降は OpenSSH クライアントを同梱するので、
//! システムの `ssh` / `sftp` を呼ぶ形は両 OS で同じ経路になる。
//!
//! `git.rs` / `tmux.rs` が git / tmux の CLI を子プロセスで呼ぶのと同じ構え。
//!
//! # 何を子プロセスへ出すか
//!
//! - **接続の器**: `ssh -M -N -f`（ControlMaster）。以後の全操作がこのソケットへ相乗りし、
//!   再認証が起きない。パスワードしか無い相手でも、対話 SSH ペインで一度ログインすれば
//!   同じソケットを共有してツリーが開く（#65「パスワード認証しかない場合の UX」）
//! - **ディレクトリ一覧・取得**: `sftp -b -`（バッチ）。**ログインシェルに依存しない**ので
//!   相手が PowerShell（Windows OpenSSH）でも同じ経路で動く（実測済み）
//!
//! # 静かな失敗を作らない（#919）
//!
//! すべての失敗は [`RemoteError`] へ分類して返す。「何が起きたか」（[`RemoteError::summary`]）と
//! 「次に何をすべきか」（[`RemoteError::next_step`]）を型が持つので、呼び出し側が
//! 握り潰しても空の画面にはならない。

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::i18n::Lang;
use crate::platform::support::Note;

mod basis;
pub use basis::BodyBasis;
use basis::Expected;

/// 接続確立（ControlMaster）の待ち上限。ssh の既定（約 75 秒の TCP タイムアウト）だと
/// 「タブが真っ黒のまま無反応」が長すぎて壊れていると誤解される（#919 の実測）
pub const CONNECT_TIMEOUT_SECS: u32 = 10;

/// ControlMaster を維持する秒数。閉じてもしばらく生かしておくと、
/// ツリーの展開ごとに再認証が起きない
pub const CONTROL_PERSIST_SECS: u32 = 600;

/// 1 ディレクトリから読み取る最大エントリ数（巨大ディレクトリの暴走防止。#65 要件 4）
pub const MAX_ENTRIES: usize = 2000;

/// プレビューで取得するファイルサイズの上限（#65 要件 3）
pub const MAX_PREVIEW_BYTES: u64 = 8 * 1024 * 1024;

/// 転送中に相手が黙ったときの見切り（`ServerAliveInterval` × `ServerAliveCountMax` ≒ 15 秒）。
/// `Command` に待ち上限は無いので、**OpenSSH 側の keepalive で切らせる**。
/// これが無いと相手のスリープ・ネットワーク断で sftp が無期限に生き残る
pub const SERVER_ALIVE_INTERVAL_SECS: u32 = 5;
pub const SERVER_ALIVE_COUNT_MAX: u32 = 3;

/// symlink の実体がディレクトリかを確かめる件数の上限（1 ディレクトリあたり）
const MAX_SYMLINK_PROBES: usize = 64;

/// ssh / sftp の待ちの既定の上限（#2973）。接続を張る ssh（ControlMaster = `-N -f`）と sftp のバッチ
/// （多重化の無い Windows では sftp が自分で接続を張る）に掛ける。
///
/// 根拠: TCP の接続は [`CONNECT_TIMEOUT_SECS`]（10 秒）で ssh 自身が切る。鍵交換・認証で相手が黙ったときの
/// 見切りは keepalive（[`SERVER_ALIVE_INTERVAL_SECS`] × [`SERVER_ALIVE_COUNT_MAX`] ≒ 15 秒）が持つ。
/// その和 25 秒に余裕 5 秒。**ssh が自分で切れない形**（ProxyCommand・認証エージェント・ラッパーが返らない・
/// 多重化の master が応答しない）はここで tako が切る。#2973 より前は上限が無く、`tako_remote_folder` の
/// MCP は応答の安全網（300 秒）まで返らなかった
pub const DEFAULT_REMOTE_TIMEOUT: Duration = Duration::from_secs(30);

/// [`DEFAULT_REMOTE_TIMEOUT`] を上書きする env（秒）。0 / 不正 / 空は既定へ落ちる（= 外せない。
/// `probe::parse_timeout_secs` の 1 実装）。遅い回線で伸ばす・検証で縮める口
pub const REMOTE_TIMEOUT_ENV: &str = "TAKO_REMOTE_TIMEOUT_SECS";

/// `ssh -O check` / `ssh -O exit` の上限（#2973）。手元の多重化のソケットへの往復だけで、相手まで行かない。
/// 実測（macOS・OpenSSH・置き場の無いソケットへの `-O check`）は 0.01 秒の桁。ssh の設定の
/// `Match exec` が重いときの余裕を見て 5 秒（[`remote_timeout`] がこれより短ければそちら）
pub const MUX_CONTROL_TIMEOUT: Duration = Duration::from_secs(5);

/// 転送（`get` / `put`）を含む sftp のバッチに足す時間の見込み = この速さを下回る回線は打ち切る（#2973）。
/// 64 KiB/s（≒ 0.5 Mbps）。プレビューの上限 [`MAX_PREVIEW_BYTES`]（8 MiB）なら 128 秒が足される
pub const MIN_TRANSFER_BYTES_PER_SEC: u64 = 64 * 1024;

/// #2973 の A/B の env（`1` = 修正前と同じく ssh / sftp を上限なしの `wait_with_output` で待つ）
pub const ISSUE2973_LEGACY_ENV: &str = "TAKO_2973_LEGACY";

/// #2973 の A/B が立っているか（**門はここ 1 か所**。値を覚えない）
pub fn issue2973_legacy() -> bool {
    matches!(
        std::env::var(ISSUE2973_LEGACY_ENV).ok().as_deref(),
        Some("1" | "true" | "on")
    )
}

/// 接続を張る ssh と sftp のバッチの上限（[`DEFAULT_REMOTE_TIMEOUT`]・env [`REMOTE_TIMEOUT_ENV`]）
pub fn remote_timeout() -> Duration {
    crate::probe::parse_timeout_secs(
        std::env::var(REMOTE_TIMEOUT_ENV).ok().as_deref(),
        DEFAULT_REMOTE_TIMEOUT,
    )
}

/// `ssh -O check` / `-O exit` の上限（[`MUX_CONTROL_TIMEOUT`] と [`remote_timeout`] の短いほう）
pub fn mux_control_timeout() -> Duration {
    remote_timeout().min(MUX_CONTROL_TIMEOUT)
}

/// `bytes` を転送する sftp のバッチの上限（[`remote_timeout`] + `bytes` を [`MIN_TRANSFER_BYTES_PER_SEC`] で送る時間）
pub fn transfer_timeout(bytes: u64) -> Duration {
    remote_timeout() + Duration::from_secs(bytes.div_ceil(MIN_TRANSFER_BYTES_PER_SEC))
}

// --- リモートの位置 ---------------------------------------------------------

/// リモートの 1 か所（ホスト名 = `~/.ssh/config` の Host、パス = SFTP のパス）
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RemoteRef {
    pub host: String,
    pub path: String,
}

impl RemoteRef {
    pub fn new(host: impl Into<String>, path: impl Into<String>) -> Self {
        Self {
            host: host.into(),
            path: path.into(),
        }
    }

    /// 表示用の短い名前（末尾の要素。ルートなら `/`）
    pub fn base_name(&self) -> String {
        base_name(&self.path)
    }

    /// `host:/path` 形式（ログ・一覧の表示用）
    pub fn label(&self) -> String {
        format!("{}:{}", self.host, self.path)
    }
}

/// リモートフォルダがツリーへ載った**経路**（#1041）。
///
/// # なぜ `RemoteRef` に混ぜないか
///
/// `RemoteRef` は同一性のキーで、ツリーの展開状態・取得キャッシュ・プレビューの
/// 出どころ・layout.json の同定に使われる。ここへ経路を混ぜると「自動で開いた home」と
/// 「明示で開いた同じ home」が**別のフォルダとして 2 行並ぶ**。経路は同一性ではなく
/// 属性なので、器（[`RemoteFolder`]）の側に持たせる。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub enum RemoteOrigin {
    /// ユーザーが「リモートからフォルダを開く」で開いた（#919）= 主作業対象。
    /// ツリーではローカルより**前**に出す（#1041）
    Explicit,
    /// ペインの `ssh` 検知による自動追加（#976）。ローカルの**後ろ**に並ぶ。
    ///
    /// **旧い layout.json の既定はこちら**: 経路を記録していなかった世代のファイルは
    /// 明示 / 自動を区別できないので、`Auto` = 従来どおりの並び（全部ローカルの後ろ）
    /// へ倒す。ここを `Explicit` にすると、更新後の初回起動で自動検知ぶんまで
    /// 先頭へ跳ね上がる（#1041 受け入れ条件 5「自動検知の挙動に回帰ゼロ」に反する）
    #[default]
    Auto,
}

impl RemoteOrigin {
    /// ワイヤ表記（応答 JSON・layout.json・CLI の表示）
    pub fn as_str(self) -> &'static str {
        match self {
            RemoteOrigin::Explicit => "explicit",
            RemoteOrigin::Auto => "auto",
        }
    }

    /// 文字列から解釈する。**知らない値は `Auto`**（未来の版が書いた値を読んでも
    /// 並びが暴れないほうを既定にする）
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "explicit" => RemoteOrigin::Explicit,
            _ => RemoteOrigin::Auto,
        }
    }
}

/// ツリーのルートとして開いているリモートフォルダ 1 本（#919 / #1041）。
///
/// 同一性は `remote` だけで決まる（`origin` は属性）。`PartialEq` を導出すると
/// 「同じフォルダなのに経路が違うから別物」になってしまうので、**手で実装する**。
#[derive(Debug, Clone, Eq)]
pub struct RemoteFolder {
    pub remote: RemoteRef,
    pub origin: RemoteOrigin,
}

impl PartialEq for RemoteFolder {
    fn eq(&self, other: &Self) -> bool {
        self.remote == other.remote
    }
}

impl std::hash::Hash for RemoteFolder {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.remote.hash(state);
    }
}

impl RemoteFolder {
    pub fn new(remote: RemoteRef, origin: RemoteOrigin) -> Self {
        Self { remote, origin }
    }

    /// 明示的に開いたフォルダ（#919 / #1041）
    pub fn explicit(remote: RemoteRef) -> Self {
        Self::new(remote, RemoteOrigin::Explicit)
    }

    /// `ssh` 検知による自動追加（#976）
    pub fn auto(remote: RemoteRef) -> Self {
        Self::new(remote, RemoteOrigin::Auto)
    }

    pub fn is_explicit(&self) -> bool {
        self.origin == RemoteOrigin::Explicit
    }
}

/// リモートエントリの種別。SFTP の readdir は **lstat** 相当を返すので
/// symlink はそのまま `Symlink` で来る（実体がディレクトリかは別に確かめる）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteKind {
    File,
    Dir,
    /// 実体を確かめられていない symlink
    Symlink,
    /// mode 文字列が読めなかった（サーバー実装差）。ディレクトリとして開くのは試せる
    Unknown,
}

impl RemoteKind {
    /// ツリーでディレクトリとして扱うか（展開できるか）
    pub fn expandable(self) -> bool {
        matches!(self, RemoteKind::Dir | RemoteKind::Symlink)
    }
}

/// リモートの 1 エントリ
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteEntry {
    pub name: String,
    /// リモート側の絶対パス
    pub path: String,
    pub kind: RemoteKind,
    pub size: u64,
}

impl RemoteEntry {
    pub fn is_dir(&self) -> bool {
        self.kind.expandable()
    }
}

// --- 失敗の分類 -------------------------------------------------------------

/// 失敗の種類。**画面に理由を出すため**の分類なので、ユーザーが取れる次の手が
/// 変わらないものは 1 つにまとめている
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteErrorKind {
    /// `ssh` / `sftp` が見つからない
    ClientMissing,
    /// 名前解決できない
    HostUnresolved,
    /// 到達できない（no route / network unreachable）
    Unreachable,
    /// 接続を拒否された（相手に sshd が居ない・ポート違い）
    Refused,
    /// 接続がタイムアウトした
    Timeout,
    /// 認証できない（鍵が無い・パスワードが要る）
    AuthFailed,
    /// known_hosts と合わない
    HostKeyMismatch,
    /// sftp サブシステムが無い
    SftpUnavailable,
    /// パスが無い
    NotFound,
    /// パスの権限が無い
    PermissionDenied,
    /// ディレクトリではない
    NotDirectory,
    /// サイズ上限を超えた
    TooLarge,
    /// **開いた時点とリモートの実体が食い違っている**（#966。書き戻しを止めた）
    Conflict,
    /// ssh / sftp（**手元のクライアント**）が上限の時間内に返らなかったので打ち切った（#2973）。
    /// ネットワークの相手が黙った形（[`RemoteErrorKind::Timeout`]）は ssh 自身が切るので、ここへ来るのは
    /// ssh が自分で切れない形（ProxyCommand・認証エージェント・多重化の master が応答しない）
    NoResponse,
    /// 応答が読めない・想定外の失敗
    Other,
}

impl RemoteErrorKind {
    /// 種別の全列挙。**足したらここにも足す**（`種別の全列挙に漏れがない` が
    /// 網羅 match で足し忘れを落とす）
    pub const ALL: &'static [RemoteErrorKind] = &[
        RemoteErrorKind::ClientMissing,
        RemoteErrorKind::HostUnresolved,
        RemoteErrorKind::Unreachable,
        RemoteErrorKind::Refused,
        RemoteErrorKind::Timeout,
        RemoteErrorKind::AuthFailed,
        RemoteErrorKind::HostKeyMismatch,
        RemoteErrorKind::SftpUnavailable,
        RemoteErrorKind::NotFound,
        RemoteErrorKind::PermissionDenied,
        RemoteErrorKind::NotDirectory,
        RemoteErrorKind::TooLarge,
        RemoteErrorKind::Conflict,
        RemoteErrorKind::NoResponse,
        RemoteErrorKind::Other,
    ];

    /// 何が起きたか（1 行）
    pub fn summary_note(self) -> Note {
        match self {
            RemoteErrorKind::ClientMissing => Note::new(
                "ssh / sftp コマンドが見つかりません",
                "The ssh / sftp command was not found",
            ),
            RemoteErrorKind::HostUnresolved => Note::new(
                "ホスト名を解決できません",
                "Could not resolve the host name",
            ),
            RemoteErrorKind::Unreachable => {
                Note::new("ホストに到達できません", "The host is unreachable")
            }
            RemoteErrorKind::Refused => Note::new(
                "接続を拒否されました（相手側で SSH が待ち受けていません）",
                "Connection refused (no SSH server is listening)",
            ),
            RemoteErrorKind::Timeout => Note::new(
                "接続がタイムアウトしました（応答がありません）",
                "The connection timed out (no response)",
            ),
            RemoteErrorKind::AuthFailed => {
                Note::new("認証できませんでした", "Authentication failed")
            }
            RemoteErrorKind::HostKeyMismatch => Note::new(
                "ホスト鍵が known_hosts と一致しません",
                "The host key does not match known_hosts",
            ),
            RemoteErrorKind::SftpUnavailable => Note::new(
                "相手側で SFTP サブシステムが使えません",
                "The SFTP subsystem is unavailable on the remote host",
            ),
            RemoteErrorKind::NotFound => {
                Note::new("パスが見つかりません", "The path was not found")
            }
            RemoteErrorKind::PermissionDenied => Note::new(
                "パスへのアクセスが拒否されました",
                "Access to the path was denied",
            ),
            RemoteErrorKind::NotDirectory => {
                Note::new("ディレクトリではありません", "Not a directory")
            }
            RemoteErrorKind::TooLarge => Note::new(
                "ファイルが大きすぎます（プレビュー上限を超えています）",
                "The file is too large to preview",
            ),
            RemoteErrorKind::Conflict => Note::new(
                "開いたときからリモート側が変わっています（上書きしませんでした）",
                "The remote file changed since you opened it (nothing was overwritten)",
            ),
            RemoteErrorKind::NoResponse => Note::new(
                "ssh / sftp が上限の時間内に応答しませんでした（待つのを打ち切りました）",
                "ssh / sftp did not respond within the time limit (tako stopped waiting)",
            ),
            RemoteErrorKind::Other => Note::new("接続に失敗しました", "The connection failed"),
        }
    }

    /// 次に何をすべきか（1 行）。**必ず何か出す**（空にしない）
    pub fn next_step_note(self) -> Note {
        match self {
            RemoteErrorKind::ClientMissing => Note::new(
                "OpenSSH クライアントを入れてください（Windows は「OpenSSH クライアント」の追加機能）",
                "Install the OpenSSH client (on Windows, the \"OpenSSH Client\" optional feature)",
            ),
            RemoteErrorKind::HostUnresolved => Note::new(
                "~/.ssh/config の Host 名と HostName を確認してください",
                "Check the Host and HostName entries in ~/.ssh/config",
            ),
            RemoteErrorKind::Unreachable | RemoteErrorKind::Timeout => Note::new(
                "相手の電源・ネットワーク（VPN / Tailscale）が生きているか確認してください",
                "Check that the host is powered on and the network (VPN / Tailscale) is up",
            ),
            RemoteErrorKind::Refused => Note::new(
                "相手の SSH サーバーとポート番号を確認してください",
                "Check the remote SSH server and its port number",
            ),
            RemoteErrorKind::AuthFailed => Note::new(
                "鍵認証が使えない相手なら、先に「リモート接続」で SSH ペインを開いてログインしてください（接続が共有され、以後ツリーが開けます）",
                "If the host has no key auth, first open an SSH pane from \"Open Remote\" and log in (the connection is shared, so the tree opens afterwards)",
            ),
            RemoteErrorKind::HostKeyMismatch => Note::new(
                "相手を作り直した場合は ~/.ssh/known_hosts の該当行を消してください",
                "If the host was rebuilt, remove its line from ~/.ssh/known_hosts",
            ),
            RemoteErrorKind::SftpUnavailable => Note::new(
                "相手の sshd_config で Subsystem sftp が有効か確認してください",
                "Check that Subsystem sftp is enabled in the remote sshd_config",
            ),
            RemoteErrorKind::NotFound => Note::new(
                "パスの綴りを確認してください",
                "Check the spelling of the path",
            ),
            RemoteErrorKind::PermissionDenied => Note::new(
                "そのパスを読める権限があるか確認してください",
                "Check that you have permission to read that path",
            ),
            RemoteErrorKind::NotDirectory => Note::new(
                "ディレクトリを指定してください",
                "Specify a directory instead",
            ),
            RemoteErrorKind::TooLarge => Note::new(
                "小さいファイルを選ぶか、SSH ペインで直接開いてください",
                "Pick a smaller file, or open it directly in an SSH pane",
            ),
            RemoteErrorKind::Conflict => Note::new(
                "リモートを読み直して編集をやり直すか、こちらの内容で上書きしてよければ強制保存してください（編集内容はローカルに残っています）",
                "Reload the remote file and redo your edit, or force-save to overwrite it with your version (your edit is kept locally)",
            ),
            RemoteErrorKind::NoResponse => Note::new(
                "同じ ssh / sftp を端末で手で実行して、何を待って止まるか（ProxyCommand・認証エージェント・接続の共有（ControlMaster））を確かめてください",
                "Run the same ssh / sftp by hand in a terminal to see what it waits on (ProxyCommand, the auth agent, or the shared connection (ControlMaster))",
            ),
            RemoteErrorKind::Other => Note::new(
                "下の詳細を確認してください",
                "Check the details below",
            ),
        }
    }

    /// 機械可読な種別名（CLI / MCP 応答用）
    pub fn as_str(self) -> &'static str {
        match self {
            RemoteErrorKind::ClientMissing => "client_missing",
            RemoteErrorKind::HostUnresolved => "host_unresolved",
            RemoteErrorKind::Unreachable => "unreachable",
            RemoteErrorKind::Refused => "refused",
            RemoteErrorKind::Timeout => "timeout",
            RemoteErrorKind::AuthFailed => "auth_failed",
            RemoteErrorKind::HostKeyMismatch => "host_key_mismatch",
            RemoteErrorKind::SftpUnavailable => "sftp_unavailable",
            RemoteErrorKind::NotFound => "not_found",
            RemoteErrorKind::PermissionDenied => "permission_denied",
            RemoteErrorKind::NotDirectory => "not_directory",
            RemoteErrorKind::TooLarge => "too_large",
            RemoteErrorKind::Conflict => "conflict",
            RemoteErrorKind::NoResponse => "no_response",
            RemoteErrorKind::Other => "other",
        }
    }
}

/// 失敗（種別 + 相手 + 生の詳細）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteError {
    pub kind: RemoteErrorKind,
    /// 接続先（表示用。`host` または `host:/path`）
    pub target: String,
    /// ssh / sftp が出した文言の要点（そのまま出す = 診断の最後の手がかりを消さない）
    pub detail: String,
}

impl RemoteError {
    pub fn new(
        kind: RemoteErrorKind,
        target: impl Into<String>,
        detail: impl Into<String>,
    ) -> Self {
        Self {
            kind,
            target: target.into(),
            detail: detail.into(),
        }
    }

    /// 何が起きたか（相手つき 1 行）
    pub fn summary(&self) -> String {
        self.summary_in(crate::i18n::lang())
    }

    /// 言語を明示しての要約。**言語グローバルに触らず解決できる**ようにするため、
    /// 実体はこちらの純粋関数に置く（`Note::text_in` と同じ作法）
    pub fn summary_in(&self, lang: Lang) -> String {
        let what = self.kind.summary_note().text_in(lang);
        match lang {
            Lang::Ja => format!("{}: {what}", self.target),
            Lang::En => format!("{}: {what}", self.target),
        }
    }

    /// 次に何をすべきか
    pub fn next_step(&self) -> &'static str {
        self.kind.next_step_note().text()
    }

    pub fn next_step_in(&self, lang: Lang) -> &'static str {
        self.kind.next_step_note().text_in(lang)
    }

    /// 画面・ペインへそのまま出せる複数行（要約 → 次の一手 → 詳細）。
    /// **どの経路で失敗しても空文字にならない**のが要点（#919 の無言失敗対策）
    pub fn report(&self) -> String {
        self.report_in(crate::i18n::lang())
    }

    pub fn report_in(&self, lang: Lang) -> String {
        let mut out = self.summary_in(lang);
        out.push('\n');
        out.push_str(self.next_step_in(lang));
        let detail = self.detail.trim();
        if !detail.is_empty() {
            out.push('\n');
            out.push_str(detail);
        }
        out
    }
}

impl std::fmt::Display for RemoteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.summary())?;
        let detail = self.detail.trim();
        if !detail.is_empty() {
            write!(f, " ({detail})")?;
        }
        Ok(())
    }
}

impl std::error::Error for RemoteError {}

/// ssh / sftp の出力から失敗の種類を決める（純粋関数）。
///
/// 判定順に意味がある: `Permission denied` は認証失敗（`Permission denied (publickey...)`）と
/// パスの権限で同じ語を使うので、**括弧つきの認証方式リスト**があるものを先に認証失敗へ倒す
pub fn classify_output(text: &str) -> RemoteErrorKind {
    let lower = text.to_ascii_lowercase();
    let has = |needle: &str| lower.contains(needle);

    if has("could not resolve hostname")
        || has("name or service not known")
        || has("nodename nor servname")
    {
        return RemoteErrorKind::HostUnresolved;
    }
    if has("connection timed out") || has("operation timed out") || has("timed out") {
        return RemoteErrorKind::Timeout;
    }
    if has("connection refused") {
        return RemoteErrorKind::Refused;
    }
    if has("no route to host") || has("network is unreachable") || has("host is down") {
        return RemoteErrorKind::Unreachable;
    }
    if has("host key verification failed") || has("remote host identification has changed") {
        return RemoteErrorKind::HostKeyMismatch;
    }
    // `Permission denied (publickey,password,...)` = 認証。括弧の中に方式が並ぶのが目印
    if has("permission denied (")
        || has("too many authentication failures")
        || has("no supported authentication methods")
        || has("host key verification")
        || (has("permission denied") && has("publickey"))
    {
        return RemoteErrorKind::AuthFailed;
    }
    if has("subsystem request failed") || has("this service allows sftp connections only") {
        return RemoteErrorKind::SftpUnavailable;
    }
    if has("not found") || has("no such file") {
        return RemoteErrorKind::NotFound;
    }
    if has("not a directory") {
        return RemoteErrorKind::NotDirectory;
    }
    if has("permission denied") {
        return RemoteErrorKind::PermissionDenied;
    }
    if has("batch mode") || has("passphrase") || has("password") {
        // BatchMode で止められた = 対話認証が要る
        return RemoteErrorKind::AuthFailed;
    }
    RemoteErrorKind::Other
}

// --- パス操作（純粋関数） ---------------------------------------------------

/// SFTP の引数として安全な形へ包む。
///
/// OpenSSH の sftp は**二重引用符の中では glob 展開をしない**（OpenSSH 10.2 で実測:
/// `ls "…/.b*"` は `.b*` を literal として扱い not found になる）。空白・`*`・`?`・`[` を
/// 含むパスをそのまま渡すと単語分割と glob 展開の両方に食われるので、常に包む
pub fn quote_sftp_arg(path: &str) -> String {
    let mut out = String::with_capacity(path.len() + 2);
    out.push('"');
    for ch in path.chars() {
        // 引用符の中で意味を持つのはこの 2 つだけ
        if ch == '"' || ch == '\\' {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('"');
    out
}

/// リモートの POSIX パスを連結する（`dir` の末尾スラッシュは吸収する）
pub fn join_remote(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        return name.to_string();
    }
    if dir.ends_with('/') {
        format!("{dir}{name}")
    } else {
        format!("{dir}/{name}")
    }
}

/// 1 つ上のディレクトリ。ルート（`/`）なら None
pub fn parent_remote(path: &str) -> Option<String> {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    match trimmed.rfind('/') {
        // `/foo` → `/`
        Some(0) => Some("/".to_string()),
        Some(idx) => Some(trimmed[..idx].to_string()),
        None => None,
    }
}

/// 末尾の要素（表示名）。ルートは `/` のまま返す
pub fn base_name(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return "/".to_string();
    }
    match trimmed.rfind('/') {
        Some(idx) => trimmed[idx + 1..].to_string(),
        None => trimmed.to_string(),
    }
}

/// SFTP のパスを**相手のシェルが受け取れる形**へ直す。
///
/// Windows の OpenSSH sftp-server はドライブを `/C:/Users/...` の形で見せるが、
/// PowerShell に `/C:/Users/...` を渡すと先頭の `/` でルート相対と解釈されて失敗する。
/// SSH ペインへ `cd` を打つときはこちらを使う
pub fn shell_path(path: &str) -> String {
    let bytes = path.as_bytes();
    // `/C:/...` / `/C:` の形だけ先頭の `/` を落とす
    if bytes.len() >= 3
        && bytes[0] == b'/'
        && bytes[1].is_ascii_alphabetic()
        && bytes[2] == b':'
        && (bytes.len() == 3 || bytes[3] == b'/')
    {
        // 切り出し安全: 先頭は直前で確かめた ASCII の `/`
        return path[1..].to_string();
    }
    path.to_string()
}

/// `sftp -b -` へ流すバッチ本文（1 行 1 コマンド + 終端の `bye`）
pub fn batch_script(commands: &[String]) -> String {
    let mut out = String::new();
    for c in commands {
        out.push_str(c);
        out.push('\n');
    }
    out.push_str("bye\n");
    out
}

/// `sftp> <cmd>` のエコー行かどうか。sftp はバッチモードで受け取った行を
/// **stdout へそのまま echo する**（`-q` でも消えない = 実測）ので、剥がしてから解析する
fn is_echo_line(line: &str) -> bool {
    line.starts_with("sftp> ")
}

/// mode 文字列（`drwxr-xr-x` / Windows の `drwx******`）から種別を読む。
/// mode に見えない場合は None（サーバー実装差で longname の形が違うとき）
fn kind_from_mode(field: &str) -> Option<RemoteKind> {
    let mut chars = field.chars();
    let first = chars.next()?;
    // 残り 9 文字が権限らしいこと（`rwx-` に加え Windows の `*`、setuid の `sStT`）
    let rest: Vec<char> = chars.collect();
    if rest.len() != 9 {
        return None;
    }
    if !rest
        .iter()
        .all(|c| matches!(c, 'r' | 'w' | 'x' | '-' | '*' | 's' | 'S' | 't' | 'T'))
    {
        return None;
    }
    Some(match first {
        'd' => RemoteKind::Dir,
        'l' => RemoteKind::Symlink,
        '-' | 'c' | 'b' | 'p' | 's' => RemoteKind::File,
        _ => return None,
    })
}

/// `ls -la` の 1 行を列へ分解した結果（純粋関数の内部表現）
struct LsRow {
    kind: RemoteKind,
    /// mode 欄（`-rw-r--r--` / Windows の `-rw-******`）
    mode: String,
    size: u64,
    /// 日時欄 3 列をまとめたもの（`Aug 27 14:58` / `Aug 27 2025`）。
    /// **分の分解能しかない**ので単独では競合検知に使わない（#966）
    mtime: String,
    /// 末尾の名前（`ls -l <file>` はフルパスを返すので末尾要素へ寄せる）
    name: String,
}

/// `ls -la` の 1 行を列へ分解する（純粋関数）。mode が読めない行は None。
///
/// 列の区切りを自前で辿るのは、**名前に空白が入る**（Windows の `Application Data`）ので
/// `splitn` では最後の列を切り出せないため。`?` が入ることもある（`ls -l <file>` の
/// nlink など）ので数値を仮定しない
fn parse_ls_row(line: &str) -> Option<LsRow> {
    let mode = line.split_whitespace().next().unwrap_or_default();
    let kind = kind_from_mode(mode)?;
    // mode の後ろ 7 列（nlink owner group size month day time）を辿って名前へ
    let mut size = 0u64;
    let mut date: Vec<String> = Vec::new();
    let mut skipped = 0usize;
    let mut rest_start = None;
    let mut cursor = mode.len();
    let bytes = line.as_bytes();
    while skipped < 7 && cursor < bytes.len() {
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        let start = cursor;
        while cursor < bytes.len() && !bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        if start == cursor {
            break;
        }
        match skipped {
            // 4 列目（mode から数えて 4 番目）が size
            3 => size = line[start..cursor].parse::<u64>().unwrap_or(0),
            // 5〜7 列目が日時（month day time-or-year）
            4..=6 => date.push(line[start..cursor].to_string()),
            _ => {}
        }
        skipped += 1;
        if skipped == 7 {
            // 残りが名前（先頭の空白だけ落とす。名前中の空白は残す）
            while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                cursor += 1;
            }
            rest_start = Some(cursor);
        }
    }
    let start = rest_start?;
    let name = &line[start..];
    // `ls -l <file>` は名前ではなくフルパスを返す（実測）。その場合は末尾要素を名前にする
    let name = if name.contains('/') {
        base_name(name)
    } else {
        name.to_string()
    };
    Some(LsRow {
        kind,
        mode: mode.to_string(),
        size,
        mtime: date.join(" "),
        name,
    })
}

/// `sftp` の `ls -la <dir>` 出力を解析する（純粋関数）。
///
/// 形は `mode nlink owner group size month day time-or-year name`（9 列目以降が名前 =
/// 空白を含む名前も落とさない）。`.` / `..` は落とす。mode が読めない行は
/// [`RemoteKind::Unknown`] として名前だけ拾う（黙って捨てない）
pub fn parse_ls_long(stdout: &str, dir: &str) -> Vec<RemoteEntry> {
    let mut out = Vec::new();
    for line in stdout.lines() {
        let line = line.trim_end_matches('\r');
        if line.trim().is_empty() || is_echo_line(line) {
            continue;
        }
        // `Can't ls: "..." not found` のような診断行は名前として拾わない
        if line.starts_with("Can't ") || line.starts_with("Couldn't ") {
            continue;
        }
        let Some(row) = parse_ls_row(line) else {
            // mode に見えない = longname の形が違う。行全体を名前として扱う
            let name = line.trim().to_string();
            if name == "." || name == ".." || name.is_empty() {
                continue;
            }
            out.push(RemoteEntry {
                path: join_remote(dir, &name),
                name,
                kind: RemoteKind::Unknown,
                size: 0,
            });
            if out.len() >= MAX_ENTRIES {
                break;
            }
            continue;
        };
        if row.name.is_empty() || row.name == "." || row.name == ".." {
            continue;
        }
        out.push(RemoteEntry {
            path: join_remote(dir, &row.name),
            name: row.name,
            kind: row.kind,
            size: row.size,
        });
        if out.len() >= MAX_ENTRIES {
            break;
        }
    }
    out.sort_by(|a, b| {
        // ディレクトリを先に、次に名前（大文字小文字を無視）— ローカルツリーと同じ並び
        b.is_dir()
            .cmp(&a.is_dir())
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    out
}

/// symlink の実体がディレクトリかを判定する行（`ls -1 <path>/` の結果）。
/// ディレクトリなら中身が並び、ファイルなら `Can't ls:` が出る（実測）
fn probe_says_directory(section: &str) -> bool {
    for line in section.lines() {
        let line = line.trim();
        if line.is_empty() || is_echo_line(line) {
            continue;
        }
        if line.starts_with("Can't ") || line.starts_with("Couldn't ") {
            return false;
        }
        return true;
    }
    // 中身が空のディレクトリ: エラーが出ていないなら開ける
    true
}

/// バッチ出力を `sftp> <cmd>` のエコーで切り分ける（純粋関数）。
/// 返すのは (コマンド, そのコマンドの出力) の並び
pub fn split_batch_sections(stdout: &str) -> Vec<(String, String)> {
    let mut sections: Vec<(String, String)> = Vec::new();
    for line in stdout.lines() {
        if let Some(cmd) = line.strip_prefix("sftp> ") {
            sections.push((cmd.trim().to_string(), String::new()));
        } else if let Some(last) = sections.last_mut() {
            last.1.push_str(line);
            last.1.push('\n');
        }
    }
    sections
}

// --- 子プロセス -------------------------------------------------------------

/// `ssh` の実体（見つからなければ None）。答えは [`SSH_BIN_MEMO`] で覚える（#2980）
pub fn ssh_bin() -> Option<String> {
    resolve_bin("ssh", &SSH_BIN_MEMO)
}

/// `sftp` の実体。答えは [`SFTP_BIN_MEMO`] で覚える（#2980）
pub fn sftp_bin() -> Option<String> {
    resolve_bin("sftp", &SFTP_BIN_MEMO)
}

/// #2980 の A/B の env（`1` = 修正前と同じく、呼ばれるたびにログインシェルで引き直す）
pub const ISSUE2980_LEGACY_ENV: &str = "TAKO_2980_LEGACY";

/// #2980 の A/B が立っているか（**門はここ 1 か所**。値を覚えない）
pub fn issue2980_legacy() -> bool {
    matches!(
        std::env::var(ISSUE2980_LEGACY_ENV).ok().as_deref(),
        Some("1" | "true" | "on")
    )
}

/// ssh の実体の覚え（#2980）。
///
/// unix の [`crate::platform::exe::find`] は覚えを持たず、呼ばれるたびにログインシェル
/// （`$SHELL -l -c 'command -v ssh'` = 利用者の rc を毎回読む）を起こす。リモートフォルダを出している間は
/// 自動復帰の見張り（2 秒 tick ごと・ホストごとの `liveness`）とツリーの読み（`ensure_master`）が
/// ここを通るので、#2976 の実経路の約 25 秒の窓でログインシェルが 18 本起きていた。
/// 失効の決め方は claude の保険の探索の覚え（#1968 の `stale_binary::WHICH_MEMO`）と同じ: 見つかった
/// パスは**まだ実行できる限り**（使うたびに stat 1 回）使い回し、[`BIN_HIT_TTL`] ごとに引き直す
/// （ログインシェルの PATH の変化を拾う）。見つからなかった答えは [`BIN_MISS_TTL`] だけ覚える
/// （後から入れた ssh を拾うまでの最長）。打ち切り（確かめられなかった）は覚えない
static SSH_BIN_MEMO: Mutex<Option<BinMemo>> = Mutex::new(None);

/// sftp の実体の覚え（#2980。扱いは [`SSH_BIN_MEMO`] と同じ）
static SFTP_BIN_MEMO: Mutex<Option<BinMemo>> = Mutex::new(None);

/// 見つかったパスを引き直す間隔（ログインシェルの PATH の手前へ別の ssh が入った = 入れ直しを拾う）
pub const BIN_HIT_TTL: Duration = Duration::from_secs(600);
/// 見つからなかった答えを覚える長さ（入れたばかりの ssh を拾うまでの最長）
pub const BIN_MISS_TTL: Duration = Duration::from_secs(60);

/// 引いた答えと、引いた時刻（#2980）
struct BinMemo {
    at: Instant,
    found: Option<String>,
}

/// 実体を覚えを通して引く（#2980）。A/B の旧経路は覚えを通さずに毎回引く（= 修正前）
fn resolve_bin(name: &str, memo: &Mutex<Option<BinMemo>>) -> Option<String> {
    if issue2980_legacy() {
        return crate::platform::exe::find(name);
    }
    memoized_bin(
        memo,
        Instant::now(),
        |path| crate::platform::exe::is_executable_file(Path::new(path)),
        || crate::platform::exe::find_noting_timeout(name),
    )
}

/// 覚えを通して引く（純粋な判定。テストで時計・在るかの確かめ・探索を差し替える。#2980）。
///
/// - 覚えたパスが [`BIN_HIT_TTL`] より新しく、まだ実行できる（`still_valid`）→ 引かずに返す
/// - 覚えた「見つからない」が [`BIN_MISS_TTL`] より新しい → 引かずに `None`
/// - それ以外は引く。見つかった / 見つからなかったは覚え直す。**打ち切り（確かめられなかった）は覚えない**
///   = 次の呼び手が引き直す（修正前と同じ）。このとき前に覚えたパスがまだ実行できるなら、それを返して
///   次に引き直すのは [`BIN_HIT_TTL`] の後にする（rc が固まっている間に毎回打ち切りを待たない）
///
/// 引いている間もロックを持つ = 同時に呼ばれてもログインシェルは 1 本だけ
fn memoized_bin(
    memo: &Mutex<Option<BinMemo>>,
    now: Instant,
    still_valid: impl Fn(&str) -> bool,
    find: impl FnOnce() -> crate::platform::exe::BoundedFind,
) -> Option<String> {
    let mut memo = memo.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(held) = memo.as_ref() {
        let age = now.saturating_duration_since(held.at);
        match &held.found {
            Some(path) if age < BIN_HIT_TTL && still_valid(path) => return Some(path.clone()),
            None if age < BIN_MISS_TTL => return None,
            _ => {}
        }
    }
    let found = find();
    if found.timeout.is_some() {
        if let Some(held) = memo.as_mut() {
            if let Some(path) = held.found.clone().filter(|p| still_valid(p)) {
                held.at = now;
                return Some(path);
            }
        }
        return None;
    }
    *memo = Some(BinMemo {
        at: now,
        found: found.path.clone(),
    });
    found.path
}

/// ControlMaster のソケット置き場（`<data_dir>/ssh/`）
pub fn control_dir() -> Option<PathBuf> {
    crate::paths::data_dir().map(|d| d.join("ssh"))
}

/// OpenSSH の master が ControlPath の後ろへ足す一時の接尾辞のバイト数（`.` + 16 文字。#2855）。
///
/// master は ControlPath へ直接 bind しない。`<ControlPath>.<16 文字>` へ bind してから
/// link で据える（openssh-portable `mux.c` の `muxserver_listen`: `char rbuf[16+1]` /
/// `xasprintf(&options.control_path, "%s.%s", orig_control_path, rbuf)`）。この一時パスが
/// `sun_path` に収まらないと `unix_listener` が `ENAMETOOLONG` を返し、`EINVAL` /
/// `EADDRINUSE` ではないので `cleanup_exit(255)` になる。つまり**ログインの後に ssh ごと落ちる**
/// （多重化なしへは縮退しない）。ControlPath そのものが `sun_path` 以上なら、繋ぐ前に
/// `fatal("ControlPath too long …")`（同 `muxclient`）
pub const OPENSSH_MUX_TEMP_SUFFIX: usize = 17;

/// ControlPath に使える最大バイト数（macOS 86・Linux 90。#2855）。
///
/// #2855 より前は安全域 92 を使っていて、87〜92 バイトの ControlPath は
/// [`OPENSSH_MUX_TEMP_SUFFIX`] を足すと `sun_path` を超えていた
pub const fn control_path_limit() -> usize {
    crate::platform::unix_socket::max_path_bytes() - OPENSSH_MUX_TEMP_SUFFIX
}

/// ホストごとの ControlPath（`None` = どこにも置けない = 多重化なしで繋ぐ。#2855）。
///
/// 決め方は境界 B35 の [`crate::platform::unix_socket::place_with`]（IPC の受け口と同じ 1 実装）:
///
/// 1. `<data_dir>/ssh/<16 桁>.sock` が [`control_path_limit`] に収まればそこ。macOS の既定
///    （`~/Library/Application Support/tako/ssh/<16 桁>.sock` = 66 + ユーザー名のバイト数）は
///    ユーザー名が 20 バイトまでならここ
/// 2. 収まらなければ `<$TMPDIR>/tako-ssh-<16 桁>.sock` → `/tmp/tako-ssh-<16 桁>.sock` のうち、
///    上限に収まり、置き場に書ける最初の 1 つ（ソケットを作るのは ssh なので、書けない置き場を
///    渡すとログインの後に exit 255 で落ちる = #1040 と同じ形）
/// 3. どれも使えなければ `None`。ControlPath を渡さずに繋ぐ（認証は操作ごとになるが、繋がる）
///
/// ホスト名をハッシュへ落とすのは、`user@host:port` の記号がそのままパスへ出るのを
/// 避けるためと、長いホスト名でソケットのパス長上限を割らないため。
/// 中身は [`control_path_with`]（純関数）
pub fn control_path_in(data_dir: Option<&Path>, host: &str) -> Option<PathBuf> {
    control_path_with(
        data_dir,
        &std::env::temp_dir(),
        control_path_limit_here(),
        host,
        &crate::platform::unix_socket::dir_accepts_socket,
    )
}

/// 実行中のプラットフォームで ControlPath に掛ける上限。
///
/// 多重化の無いプラットフォーム（Windows。#1090）は ControlPath を ssh へ 1 つも渡さないので、
/// `sun_path` も OpenSSH の一時の接尾辞も効かない = 上限を掛けない（第一候補のまま = #2855 の前と
/// 同じ答え）。そこでの答えを読むのは「ソケットが在るか」を見る側だけで、ソケットは作られない
fn control_path_limit_here() -> usize {
    use crate::platform::{ssh_client::multiplexing, support::Platform};
    if multiplexing(Platform::current()) {
        control_path_limit()
    } else {
        usize::MAX
    }
}

/// [`control_path_in`] の中身（**純関数**。`$TMPDIR`・上限・短い置き場の可否を引数で受けるので、
/// 深い `$TMPDIR` や書けない置き場を実ファイルなしで検査できる）
pub fn control_path_with(
    data_dir: Option<&Path>,
    temp_dir: &Path,
    limit: usize,
    host: &str,
    short_dir_usable: &dyn Fn(&Path) -> bool,
) -> Option<PathBuf> {
    let name = format!("{}.sock", short_hash(host));
    crate::platform::unix_socket::place_with(
        data_dir.map(|dir| dir.join("ssh").join(&name)),
        &format!("tako-ssh-{name}"),
        temp_dir,
        limit,
        short_dir_usable,
    )
    .into_usable()
}

/// ホストごとの ControlPath（`None` の意味は [`control_path_in`]）
pub fn control_path(host: &str) -> Option<PathBuf> {
    control_path_in(crate::paths::data_dir().as_deref(), host)
}

/// このホストへの ssh で接続多重化（ControlMaster）を使うか（#1090 の能力 + #2855 の置き場）。
///
/// 能力があっても ControlPath の置き場がどこにも取れなければ使わない。そのときは
/// ControlPath を渡さずに繋ぐので、多重化の無いプラットフォームと同じ縮退になる
/// （[`liveness`] は `Unknown`・ペインの成功の出口は `ssh_progress` の規則 ⑥）
pub fn multiplexing_for(host: &str) -> bool {
    crate::platform::ssh_client::multiplexing_available() && control_path(host).is_some()
}

/// ControlPath の置き場（`<data_dir>/ssh/`）を用意する（#1040）。
///
/// **ssh を起こす経路はすべてこれを先に通す**。作っていたのは `ensure_master`
/// （= ツリー側）だけだったので、まっさらな data_dir で最初に「リモート接続…」を
/// 使うと ssh が `unix_listener: cannot bind to path …: No such file or directory` で
/// **必ず exit 255**（実測 #1040）。ツリーを先に開いていると隠れる形だった
pub fn ensure_control_dir(host: &str) -> std::io::Result<()> {
    // 多重化を使わないプラットフォームでは束ねるソケットそのものが無い（#1090）
    if !crate::platform::ssh_client::multiplexing_available() {
        return Ok(());
    }
    let Some(cp) = control_path(host) else {
        return Ok(());
    };
    match cp.parent() {
        Some(parent) => std::fs::create_dir_all(parent),
        None => Ok(()),
    }
}

/// `-o ControlPath=…` の値。**空白を含むパスは二重引用符で包む**。
///
/// OpenSSH の設定パーサは値を空白で切るので、素のまま渡すと
/// `keyword controlpath extra arguments at end of line` で全操作が失敗する。
/// macOS の既定 data_dir（`~/Library/Application Support/tako`）は空白を含むので
/// **既定構成で必ず踏む**（#833 と同型の罠）
pub fn control_path_option(path: &Path) -> String {
    format!("ControlPath=\"{}\"", path.display())
}

/// リモートファイルのキャッシュ置き場（`<data_dir>/remote-cache/`）
pub fn cache_dir() -> Option<PathBuf> {
    crate::paths::data_dir().map(|d| d.join("remote-cache"))
}

/// 安定した短いハッシュ（FNV-1a 64bit の 16 桁 hex）。
/// 暗号用途ではない（ソケット名の一意化だけ）
pub fn short_hash(s: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x1000_0000_01b3);
    }
    format!("{hash:016x}")
}

/// 共通の `-o` オプション（ControlMaster への相乗り + 待ち上限）
///
/// # 多重化は能力でゲートする（#1090）
///
/// `ControlPath` / `ControlMaster` / `ControlPersist` は
/// [`crate::platform::ssh_client::multiplexing_available`] が真のときだけ渡す。
/// Windows の OpenSSH はこれを実装しておらず、渡すと**接続が成立する前に**
/// `getsockname failed: Not a socket` で死ぬ（しかも `exit -1` = ssh 自身の失敗を
/// 表す 255 ですらない）。ここは SSH 系の**全経路**（対話ペイン・sftp のツリー・
/// ファイルの取得と書き戻し・自動再接続）が通るので、1 箇所で塞げば全部に効く
fn common_opts(host: &str, batch: bool) -> Vec<String> {
    common_opts_with(
        host,
        batch,
        crate::platform::ssh_client::multiplexing_available(),
    )
}

/// [`common_opts`] の中身（多重化の可否を引数で受ける**純粋関数**）。
///
/// 能力を引数にしてあるので **macOS 上から Windows 側の形を検証できる**
/// （`platform::support` / `platform::dpi` と同じ作法）
pub(crate) fn common_opts_with(host: &str, batch: bool, multiplexing: bool) -> Vec<String> {
    let control = if multiplexing {
        control_path(host)
    } else {
        None
    };
    common_opts_for(control.as_deref(), batch)
}

/// `-o` の組み立て（ControlPath を引数で受ける**純関数**）。
///
/// ControlPath が無い（多重化の無いプラットフォーム・置き場がどこにも取れないホスト = #2855）なら
/// `ControlPath` / `ControlMaster` / `ControlPersist` を 1 つも渡さない = 多重化なしで繋ぐ。
/// 待ち上限と keepalive は多重化と無関係なので常に渡す
fn common_opts_for(control: Option<&Path>, batch: bool) -> Vec<String> {
    let mut opts = Vec::new();
    if let Some(cp) = control {
        opts.push("-o".into());
        opts.push(control_path_option(cp));
        opts.push("-o".into());
        opts.push("ControlMaster=auto".into());
        opts.push("-o".into());
        opts.push(format!("ControlPersist={CONTROL_PERSIST_SECS}"));
    }
    opts.push("-o".into());
    opts.push(format!("ConnectTimeout={CONNECT_TIMEOUT_SECS}"));
    opts.push("-o".into());
    opts.push(format!("ServerAliveInterval={SERVER_ALIVE_INTERVAL_SECS}"));
    opts.push("-o".into());
    opts.push(format!("ServerAliveCountMax={SERVER_ALIVE_COUNT_MAX}"));
    if batch {
        // 対話プロンプトで子プロセスが無言で止まるのを構造的に防ぐ
        opts.push("-o".into());
        opts.push("BatchMode=yes".into());
    }
    opts
}

/// SSH ペイン（対話）用の argv。
///
/// ツリー側と**同じ ControlPath** を使うのが要点: 相手がパスワード認証しか持たなくても、
/// ここで一度ログインすればソケットが共有され、以後ツリーが追加認証なしで開く（#65）。
/// ただし**多重化を持たないプラットフォームではその共有が起きない**（#1090。
/// 縮退の説明は [`crate::platform::ssh_client::NO_MULTIPLEXING`]）。
/// `ConnectTimeout` を明示するのは、既定（約 75 秒）だと真っ黒な画面のまま
/// 「何も入力できない」に見えるため（#919 の実測）
pub fn ssh_pane_argv(host: &str, extra: &[String]) -> Vec<String> {
    ssh_pane_argv_with(
        host,
        extra,
        crate::platform::ssh_client::multiplexing_available(),
    )
}

/// [`ssh_pane_argv`] の ssh の実体を呼び手が渡す版（#2961）。
///
/// [`ssh_bin`] は unix でログインシェルの `command -v ssh`（上限 5 秒・覚えなし）を起こすので、
/// GUI の UI スレッドで組む呼び手は background で引いた答えをここへ渡す。`None` は素の `ssh`
/// （起こすときに PATH で引く = [`ssh_pane_argv`] が見つけられなかったときと同じ形）
pub fn ssh_pane_argv_using(ssh: Option<String>, host: &str, extra: &[String]) -> Vec<String> {
    ssh_pane_argv_from(
        ssh,
        host,
        extra,
        crate::platform::ssh_client::multiplexing_available(),
    )
}

/// [`ssh_pane_argv`] の中身（多重化の可否を引数で受ける**純粋関数**）
pub(crate) fn ssh_pane_argv_with(host: &str, extra: &[String], multiplexing: bool) -> Vec<String> {
    ssh_pane_argv_from(ssh_bin(), host, extra, multiplexing)
}

/// argv の組み立て（ssh の実体と多重化の可否を引数で受ける。子プロセスを起こさない）
fn ssh_pane_argv_from(
    ssh: Option<String>,
    host: &str,
    extra: &[String],
    multiplexing: bool,
) -> Vec<String> {
    let mut argv = vec![ssh.unwrap_or_else(|| "ssh".into())];
    argv.extend(common_opts_with(host, false, multiplexing));
    argv.extend(extra.iter().cloned());
    argv.push(host.to_string());
    argv
}

/// 接続前に印字するバナー（#919）。
///
/// **文面の正本はここ 1 箇所**。[`crate::ssh_progress`] が
/// 「端末幅で折り返された続き行」を「ssh が何か言った」と読み違えないために
/// 同じ文面を引く（#1090。`tako: ` の前置きは折り返しの先頭行にしか付かないので、
/// 行の頭だけを見る判定では続き行を tako のものだと分からない）
pub fn pane_connecting_banner(host: &str, lang: Lang) -> String {
    match lang {
        Lang::Ja => format!("tako: {host} へ接続しています…（中止は Ctrl+C）"),
        Lang::En => format!("tako: connecting to {host}… (Ctrl+C to cancel)"),
    }
}

/// tako がこのペインへ印字した文面（**両方の表示言語ぶん**）。
///
/// 両言語を返すのは、ペインを開いたあとに `tako lang` で切り替えられても
/// 折り返しの続き行を見分けられるようにするため（#1090）
pub fn pane_prints(host: &str) -> Vec<String> {
    vec![
        pane_connecting_banner(host, Lang::Ja),
        pane_connecting_banner(host, Lang::En),
    ]
}

/// SSH ペインの失敗行に添えるヒント（種別が分からない場所で使う汎用版）。
///
/// スクリプトの中では ssh の stderr を分類できない（理由は**その上の行に生で出ている**）。
/// なので [`RemoteErrorKind`] の個別ヒントは借りず、よくある原因を 1 行で並べる。
/// 特定の種別のヒントを流用すると、認証失敗に「電源を確認」のような誤った助言が出る
pub fn pane_failure_hint(lang: Lang) -> &'static str {
    match lang {
        Lang::Ja => "ネットワーク（VPN / Tailscale）・相手の電源・~/.ssh/config を確認してください",
        Lang::En => "Check the network (VPN / Tailscale), that the host is on, and ~/.ssh/config",
    }
}

/// ssh 自身の失敗を表す終了コード。**リモートのコマンドの終了コードと区別する**ため
/// これだけを「接続の失敗」として扱う（OpenSSH の man: "ssh exits with 255 if an
/// error occurred"）。リモートシェルが `exit 1` で終わったのを接続失敗と誤報しない
pub const SSH_ERROR_EXIT: i32 = 255;

/// その終了コードは **ssh クライアント自身の失敗**か（純粋関数。#1090）。
///
/// OpenSSH の約束は「リモートコマンド（対話なら**リモートのログインシェル**）の
/// 終了状態、エラーなら 255」。したがって
///
/// - `255` … ssh 自身の失敗
/// - `0..=255` の**それ以外** … 相手のシェルの終了状態かもしれないので**断定しない**
///   （リモートで `exit 1` して抜けた人に「接続に失敗しました」と言わない）
/// - `0..=255` の**外** … POSIX の待機状態としてあり得ない値 = クライアント側の異常。
///   Windows の `ssh.exe` は ControlMaster を渡されると `-1` で落ちる（#1090 の実測）
///
/// **POSIX シェルの `$?` は常に 0..=255** なので、あちらでは `-eq 255` と厳密に
/// 同値になる（`ssh_pane_script` の POSIX 分岐が従来のままでよい根拠。テストで固定）
pub const fn is_client_failure(code: i32) -> bool {
    code == SSH_ERROR_EXIT || code < 0 || code > 255
}

/// SSH ペインのスクリプトが「失敗」と見なす規則（#1090 の A/B のために型で持つ）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SshFailureRule {
    /// [`is_client_failure`] に従う（既定）
    ClientFailure,
    /// `255` だけを失敗と見なす（#1090 以前。`TAKO_1090_LEGACY=1`）
    ExitCode255,
}

/// 実行時の規則（A/B の env をここで吸収する。スクリプトの組み立ては純粋なまま）
pub fn pane_failure_rule() -> SshFailureRule {
    if crate::platform::ssh_client::legacy() {
        SshFailureRule::ExitCode255
    } else {
        SshFailureRule::ClientFailure
    }
}

/// SSH ペインで走らせるスクリプト（純粋関数。**macOS 上でも両方言をテストできる**）。
///
/// #919 の無言失敗を潰すのがこの関数の全目的:
///
/// - **接続前にバナーを出す**: 旧実装は `ssh` を直接ペインのプログラムにしていたため、
///   接続待ちのあいだ画面が**完全に空**だった（実測: TCP ブラックホールで 25 秒間 1 文字も
///   出ない）。打っても何も起きないので「何も入力できない」に見える
/// - **失敗しても消えない**: 旧実装は ssh が即死するとペインごと消え、タブまで閉じた
///   （実測: 名前解決できないホストは 1 秒でタブが消滅）。`255` のときだけ理由を出す
/// - 成功して普通に `exit` した場合は**従来どおり閉じる**（`255` 以外は素通し）
///
/// # #1040: 止まるのではなくローカルのシェルへ落ちる
///
/// 旧実装は `255` のとき「Enter でこのペインを閉じます」と出して入力待ちで止めていた。
/// これは**接続前の失敗**には正しいが、**繋がったあとに回線が切れた**ときも同じ画面に
/// なるため、案内どおり Enter を打ったユーザーがペイン → タブ → そのタブのリモート
/// フォルダを一度に失っていた（実測: `before tabs=2 panes=2` → `after tabs=1 panes=1`。
/// これが「ネットが切れたらタブ閉じてリモート消える」の正体）。
///
/// そこで**ローカルのログインシェルへ落ちる**形にした。ペインは構造的に消えず、理由は
/// 画面に残り、ユーザーはそのまま何でも打てる。そして tako 側は
/// [`crate::ssh_reconnect`] のマーカー（`ssh exit ` で始まる行）でこの状態を見分け、
/// 一度でも繋がっていたペインなら**シェルのプロンプトへ ssh を打ち直す**
///
/// # #1090: 255 以外の失敗で無言にならない
///
/// 「ssh 自身の失敗 = 255」は OpenSSH の約束だが、**Windows の `ssh.exe` は
/// ControlMaster を渡されると `-1` で落ちる**（実測）。`-eq 255` だけを見ていると
/// 理由も次の一手も 1 行も出ないまま、ペインが黙って死ぬ。判定は
/// [`is_client_failure`] へ寄せ、文面には**実際の終了コード**を載せる。
/// どこまでを失敗と見なすかは [`SshFailureRule`] で受け取るので、
/// **この関数は純粋なまま**（A/B の env は [`pane_failure_rule`] が吸収する）
///
/// # #2594: 戻りのシェルにもシェル統合を載せる
///
/// このスクリプトは `$SHELL -l -i -c "/bin/sh -c '…'"` の内側で走り、外側の zsh が統合の
/// `ZDOTDIR` を食っている（[`crate::shell_integration::Relaunch`] の doc）。何もせずに
/// `exec $SHELL -l` すると戻りの zsh にだけ統合が載らず、cwd の追従・コマンドの状態・
/// 履歴の向け直し（#1253）が効かない。`relaunch`（呼び手は
/// [`crate::shell_integration::relaunch`] を渡す）を戻る直前に当て直して、素のペインと
/// 同じ起こし方へ揃える。空なら #2594 前と同じ文字列
pub fn ssh_pane_script(
    dialect: crate::platform::shell_dialect::ShellDialect,
    argv: &[String],
    host: &str,
    cd_to: Option<&str>,
    lang: Lang,
    rule: SshFailureRule,
    relaunch: &crate::shell_integration::Relaunch,
) -> String {
    use crate::platform::shell_dialect::ShellDialect;

    let connecting = pane_connecting_banner(host, lang);
    // 失敗行は**実際の終了コード**を挟んで組む（#1090）。
    // マーカー（`ssh exit `）は前半に入るので、コードが何であれ
    // [`crate::ssh_progress::SCRIPT_FAILURE_MARK`] が拾える
    let (failed_head, failed_tail) = match lang {
        Lang::Ja => (
            format!("tako: {host} への接続に失敗しました（ssh exit "),
            "）。理由は上の行です".to_string(),
        ),
        Lang::En => (
            format!("tako: could not connect to {host} (ssh exit "),
            "). The reason is printed above".to_string(),
        ),
    };
    let failed = format!("{failed_head}{SSH_ERROR_EXIT}{failed_tail}");
    let next = pane_failure_hint(lang);
    // #1040: 「閉じます」ではなく「ローカルへ戻ります」。ここを閉じる案内にすると
    // ユーザーがタブごと失う（モジュール doc の実測）。自動で繋ぎ直すかは tako 側が
    // 決める（一度でも繋がったペインだけ）ので、スクリプトは事実だけを言う
    let hold = match lang {
        Lang::Ja => "tako: このペインはローカルのシェルに戻ります",
        Lang::En => "tako: this pane is returning to your local shell",
    };

    match dialect {
        ShellDialect::Posix => {
            // #1090: POSIX シェルの `$?` は**常に 0..=255**（`wait(2)` の下位 8 bit）なので、
            // [`is_client_failure`] はこの定義域の上で `-eq 255` と厳密に同値になる。
            // つまり広げる余地が無い = **macOS の挙動は 1 バイトも変わらない**
            // （同値であることは `posix_の条件はis_client_failureと同値` が固定する）。
            // 逆に「0 以外」へ広げると、リモートのログインシェルが `exit 1` で
            // 抜けただけのペインに「接続に失敗しました」と出てしまう
            let cmd = argv
                .iter()
                .map(|a| crate::shell::quote_for_shell(a))
                .collect::<Vec<_>>()
                .join(" ");
            let cd = cd_to
                .map(|d| {
                    // リモートで `cd` するのはログイン後なので、ここでは ssh の
                    // リモートコマンドとしては渡さない（相手のシェルが不明なため）。
                    // 呼び出し側が送達経路で打ち込む。ここは記録だけ
                    format!(
                        "printf '%s\\n' {};\n",
                        crate::shell::quote_for_shell(&match lang {
                            Lang::Ja => format!("tako: 開くフォルダ: {d}"),
                            Lang::En => format!("tako: folder: {d}"),
                        })
                    )
                })
                .unwrap_or_default();
            // #2594: 戻る直前に素のペインと同じ統合の env を当て直す（空なら何も足さない）
            let reapply = posix_export_line(&relaunch.env);
            format!(
                "printf '%s\\n' {banner};\n{cd}{cmd}\n                 __tako_code=$?;\n                 if [ \"$__tako_code\" -eq {SSH_ERROR_EXIT} ]; then\n                 printf '%s\\n%s\\n%s\\n' {failed} {next} {hold};\n                 {reapply}exec \"${{SHELL:-/bin/sh}}\" -l;\n                 fi\n",
                banner = crate::shell::quote_for_shell(&connecting),
                failed = crate::shell::quote_for_shell(&failed),
                next = crate::shell::quote_for_shell(next),
                hold = crate::shell::quote_for_shell(hold),
            )
        }
        ShellDialect::PowerShell => {
            let cmd = argv
                .iter()
                .map(|a| ShellDialect::PowerShell.quote_arg(a))
                .collect::<Vec<_>>()
                .join(" ");
            let cd = cd_to
                .map(|d| {
                    format!(
                        "Write-Host {};\n",
                        ShellDialect::PowerShell.quote_arg(&match lang {
                            Lang::Ja => format!("tako: 開くフォルダ: {d}"),
                            Lang::En => format!("tako: folder: {d}"),
                        })
                    )
                })
                .unwrap_or_default();
            // 5.1 と 7 の両方で通る書き方だけを使う（`&&` は 5.1 に無い）。
            //
            // #1090: `$LASTEXITCODE` は i32 で、**255 以外の ssh 自身の失敗が実在する**
            // （ControlMaster を渡した Windows の ssh.exe は `-1` で落ちる）。
            // 判定は [`is_client_failure`] と同じ規則で、加えて `$null`
            // （= ネイティブコマンドが 1 度も走らなかった = 起動できなかった）も失敗とみなす。
            // **0..=255 の中の 0 以外は失敗と断定しない**: 相手のログインシェルが
            // `exit 1` で抜けただけかもしれないため（従来からの不変条件）
            let cond = match rule {
                SshFailureRule::ClientFailure => format!(
                    "$null -eq $__tako_code -or $__tako_code -eq {SSH_ERROR_EXIT} -or $__tako_code -lt 0 -or $__tako_code -gt 255"
                ),
                SshFailureRule::ExitCode255 => {
                    format!("$__tako_code -eq {SSH_ERROR_EXIT}")
                }
            };
            // 文面に実際のコードを載せる（legacy は従来どおり 255 決め打ち）
            let failed_expr = match rule {
                SshFailureRule::ClientFailure => format!(
                    "({head} + $__tako_code + {tail})",
                    head = ShellDialect::PowerShell.quote_arg(&failed_head),
                    tail = ShellDialect::PowerShell.quote_arg(&failed_tail),
                ),
                SshFailureRule::ExitCode255 => ShellDialect::PowerShell.quote_arg(&failed),
            };
            // #2594: 入れ子で起こす PowerShell にも、素のペインと同じ起動引数で統合を読ませる
            // （空なら何も足さない = #2594 前の `-NoLogo` だけ）
            let mut reapply = String::new();
            for arg in &relaunch.powershell_args {
                reapply.push(' ');
                reapply.push_str(&ShellDialect::PowerShell.quote_arg(arg));
            }
            format!(
                "Write-Host {banner};\n{cd}& {cmd};\n                 $__tako_code = $LASTEXITCODE;\n                 if ({cond}) {{\n                 Write-Host {failed_expr};\n                 Write-Host {next};\n                 Write-Host {hold};\n                 & (Get-Process -Id $PID).Path -NoLogo{reapply};\n                 }}\n",
                banner = ShellDialect::PowerShell.quote_arg(&connecting),
                next = ShellDialect::PowerShell.quote_arg(next),
                hold = ShellDialect::PowerShell.quote_arg(hold),
            )
        }
    }
}

/// 戻りのシェルへ当て直す env を 1 行の `export` にする（#2594。純粋関数）。
///
/// 空なら空文字（= #2594 前の文字列から 1 バイトも変えない）。値は要るときに単引用符で囲む
/// （`quote_for_shell`。macOS の既定 data dir は `Application Support` の空白を含み、
/// `PROMPT_COMMAND` は `source '<パス>'` で単引用符を含む）。名前はシェルの変数名として通るものだけを使う
/// （組の出どころは tako 自身の表だが、名前が崩れていたら 1 行ごと壊れるので落とす）
fn posix_export_line(env: &[(String, String)]) -> String {
    let pairs: Vec<String> = env
        .iter()
        .filter(|(k, _)| is_shell_name(k))
        .map(|(k, v)| format!("{k}={}", crate::shell::quote_for_shell(v)))
        .collect();
    if pairs.is_empty() {
        return String::new();
    }
    format!("export {};\n                 ", pairs.join(" "))
}

/// POSIX シェルの変数名として通るか（英字か `_` で始まり、英数字と `_` だけ）
fn is_shell_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// ssh / sftp の起動・待ちの失敗（#2973）
#[derive(Debug)]
enum CaptureError {
    /// 起こせない（実行ファイルが無い等）・待ちそのものに失敗した
    Spawn(String),
    /// 上限の時間内に返らなかったので打ち切った（子と孫は止めた）。`label` はパスを含まない名札（#927）
    TimedOut {
        label: &'static str,
        waited_secs: u64,
    },
}

impl CaptureError {
    /// 分類済みの失敗へ（起こせない = [`RemoteErrorKind::ClientMissing`]・打ち切り = [`RemoteErrorKind::NoResponse`]）
    fn into_remote(self, target: &str, bin: &str) -> RemoteError {
        match self {
            CaptureError::Spawn(e) => RemoteError::new(
                RemoteErrorKind::ClientMissing,
                target,
                format!("{bin}: {e}"),
            ),
            CaptureError::TimedOut { label, waited_secs } => RemoteError::new(
                RemoteErrorKind::NoResponse,
                target,
                format!("{label} ({waited_secs} s)"),
            ),
        }
    }
}

/// ssh / sftp を起こし、**上限つきで**待つ（#2973。`budget` は呼び手が待つものごとに決める =
/// [`remote_timeout`] / [`mux_control_timeout`] / [`transfer_timeout`]）。
///
/// 待ちは `probe::wait_with_timeout` の 1 実装（子が終わった後のパイプの読み切りにも予算が掛かる）。
/// 子には自分のプロセスグループを率いさせるので、打ち切ると ProxyCommand・ラッパーが起こした孫まで止まる
/// （unix。Windows は待ちの 1 実装の入れ物 = Job Object が止める = #2462）。接続を張る ssh（`-N -f`）は
/// 認証の後に自分で `setsid` して離れる（OpenSSH の `daemon(3)`）ので、張れた master は打ち切りの巻き添えに
/// ならない。sftp のバッチは別スレッドで書き込む（読まない子へ書き込みが詰まっても上限が効く）。
/// A/B（[`ISSUE2973_LEGACY_ENV`]）は修正前の上限なしの `wait_with_output`
fn spawn_capture(
    bin: &str,
    args: &[String],
    stdin_text: Option<&str>,
    budget: Duration,
    label: &'static str,
) -> Result<Output, CaptureError> {
    let mut cmd = Command::new(bin);
    cmd.args(args)
        .stdin(if stdin_text.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // Windows でコンソールウィンドウを出さない（#586 と同じ理由）
    crate::platform::process::no_console_window(&mut cmd);
    if issue2973_legacy() {
        let spawn = |e: std::io::Error| CaptureError::Spawn(e.to_string());
        let mut child = cmd.spawn().map_err(spawn)?;
        if let Some(text) = stdin_text {
            use std::io::Write;
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(text.as_bytes());
            }
        }
        let out = child.wait_with_output().map_err(spawn)?;
        return Ok(Output {
            status_ok: out.status.success(),
            code: out.status.code(),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        });
    }
    crate::platform::process::lead_own_group(&mut cmd);
    let mut spawned =
        crate::probe::spawn_for_wait(&mut cmd).map_err(|e| CaptureError::Spawn(e.to_string()))?;
    if let Some(text) = stdin_text {
        if let Some(mut stdin) = spawned.child.stdin.take() {
            let text = text.to_string();
            // 作れない（資源切れ）ときは書き込みを諦める = 閉じた標準入力で sftp がすぐ失敗する
            let _ = std::thread::Builder::new()
                .name("tako-sftp-batch".into())
                .spawn(move || {
                    use std::io::Write;
                    let _ = stdin.write_all(text.as_bytes());
                });
        }
    }
    match crate::probe::wait_with_timeout(spawned, label, budget) {
        crate::probe::Outcome::Done {
            status,
            stdout,
            stderr,
        } => Ok(Output {
            status_ok: status.success(),
            code: status.code(),
            stdout: String::from_utf8_lossy(&stdout).into_owned(),
            stderr: String::from_utf8_lossy(&stderr).into_owned(),
        }),
        crate::probe::Outcome::TimedOut { waited, .. } => Err(CaptureError::TimedOut {
            label,
            waited_secs: waited.as_secs(),
        }),
        crate::probe::Outcome::Failed { reason, .. } => Err(CaptureError::Spawn(reason)),
    }
}

#[derive(Debug)]
struct Output {
    status_ok: bool,
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

impl Output {
    /// 失敗の詳細に出す文言（stderr 優先、無ければ stdout の診断行）
    fn diagnosis(&self) -> String {
        let err = self.stderr.trim();
        if !err.is_empty() {
            return first_lines(err, 4);
        }
        let diag: Vec<&str> = self
            .stdout
            .lines()
            .map(str::trim)
            .filter(|l| l.starts_with("Can't ") || l.starts_with("Couldn't "))
            .collect();
        if !diag.is_empty() {
            return diag.join("\n");
        }
        match self.code {
            Some(c) => format!("exit {c}"),
            None => "終了コードなし".to_string(),
        }
    }

    fn classify(&self) -> RemoteErrorKind {
        let mut text = self.stderr.clone();
        text.push('\n');
        text.push_str(&self.stdout);
        classify_output(&text)
    }
}

fn first_lines(text: &str, n: usize) -> String {
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .take(n)
        .collect::<Vec<_>>()
        .join("\n")
}

/// ControlMaster が生きているか（`ssh -O check`）。
///
/// **多重化が無いプラットフォームでは常に false**（ソケットが存在しないので
/// 「生きている master」という状態自体が無い）。接続の可否を知りたい呼び出し側は
/// [`liveness`] を使うこと: そちらは「判定できない」を `Unknown` として返すので、
/// 切断と取り違えて再接続を撃ち続ける形にならない（#1090）
pub fn master_alive(host: &str) -> bool {
    matches!(master_check(host), Ok(true))
}

/// `ssh -O check` の答え（[`master_alive`] の本体）。**`Err` は上限で返らなかったときだけ**（#2973。
/// [`RemoteErrorKind::NoResponse`] = 理由と次の一手つき）。起こせない・非ゼロ終了は「生きていない」
fn master_check(host: &str) -> Result<bool, RemoteError> {
    if !crate::platform::ssh_client::multiplexing_available() {
        return Ok(false);
    }
    let Some(ssh) = ssh_bin() else {
        return Ok(false);
    };
    let Some(cp) = control_path(host) else {
        return Ok(false);
    };
    if !cp.exists() {
        return Ok(false);
    }
    let args = vec![
        "-O".to_string(),
        "check".to_string(),
        "-o".to_string(),
        control_path_option(&cp),
        host.to_string(),
    ];
    match spawn_capture(&ssh, &args, None, mux_control_timeout(), "ssh -O check") {
        Ok(out) => Ok(out.status_ok),
        Err(CaptureError::Spawn(_)) => Ok(false),
        Err(e) => Err(e.into_remote(host, &ssh)),
    }
}

/// ホストへの接続が「いま使えるか」（#1090）。
///
/// 多重化が使えるプラットフォームでは ControlMaster のソケットが答えになるが、
/// **多重化が無いプラットフォームには持続する接続そのものが無い**ので、
/// 「繋がっている / 切れている」を安く判定する材料が存在しない。
/// そこを `false` で埋めると「常に切断」と読まれ、ツリーの状態表示が嘘になり
/// 自動再接続（#1040）が延々と走る。**判定できないことを型で言う**
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Liveness {
    /// 接続が生きている（ControlMaster が応答した）
    Live,
    /// 接続が死んでいる（ソケットが無い / 応答しない）
    Dead,
    /// 判定できない（多重化が無い・ControlPath の置き場が無いので見るべきソケットが無い）
    Unknown,
}

impl Liveness {
    /// JSON へ載せる形（`Unknown` は `null`）
    pub fn as_bool(self) -> Option<bool> {
        match self {
            Self::Live => Some(true),
            Self::Dead => Some(false),
            Self::Unknown => None,
        }
    }
}

/// ホストへの接続の生死（[`Liveness`] の doc を参照）。
///
/// ControlPath の置き場が無いホスト（#2855）も、多重化の無いプラットフォームと同じく
/// `Unknown`。`Dead` で埋めると自動再接続（#1040）が撃ち続ける。
///
/// **ソケットの stat 1 回ではない**: unix は ssh の実体をログインシェルの `command -v ssh` で引き
/// （上限 `login_shell_timeout`）、ソケットが在れば `ssh -O check` を起こして上限 `mux_control_timeout`
/// まで待つ。GUI の UI スレッドから呼ばない（自動再接続の見張りは背景の段で呼ぶ = #2976）
pub fn liveness(host: &str) -> Liveness {
    liveness_checked(host).unwrap_or(Liveness::Dead)
}

/// [`liveness`] に**打ち切りの理由**を添えた口（#2973）。`ssh -O check` が上限で返らなかったときだけ
/// `Err`（[`RemoteErrorKind::NoResponse`]）。[`liveness`] はそれを `Dead` と読む（応答しない master は
/// 張り直す = 自動再接続 #1040 の回復の形）。`tako_remote_folder` の `list` は理由を応答へ載せる
pub fn liveness_checked(host: &str) -> Result<Liveness, RemoteError> {
    if !multiplexing_for(host) {
        return Ok(Liveness::Unknown);
    }
    Ok(if master_check(host)? {
        Liveness::Live
    } else {
        Liveness::Dead
    })
}

/// ControlMaster を落とす（`ssh -O exit`）。閉じるときに呼ぶ。
/// 多重化が無いプラットフォームでは落とす器が無いので何もしない（#1090）。
///
/// 落とせなかった（起こせない・非ゼロ終了）は従来どおり黙る（`ControlPersist` の後に master は自分で消える）。
/// **`ssh -O exit` が上限で返らなかったときだけ** `Err`（#2973。[`RemoteErrorKind::NoResponse`]）
pub fn close_master(host: &str) -> Result<(), RemoteError> {
    if !crate::platform::ssh_client::multiplexing_available() {
        return Ok(());
    }
    let Some(ssh) = ssh_bin() else {
        return Ok(());
    };
    let Some(cp) = control_path(host) else {
        return Ok(());
    };
    if !cp.exists() {
        return Ok(());
    }
    let args = vec![
        "-O".to_string(),
        "exit".to_string(),
        "-o".to_string(),
        control_path_option(&cp),
        host.to_string(),
    ];
    match spawn_capture(&ssh, &args, None, mux_control_timeout(), "ssh -O exit") {
        Err(e @ CaptureError::TimedOut { .. }) => Err(e.into_remote(host, &ssh)),
        _ => Ok(()),
    }
}

/// ControlMaster を確立する（既に生きていれば何もしない）。
///
/// `BatchMode=yes` なのでパスワードを聞かれる相手では失敗する。その場合の次の一手は
/// [`RemoteErrorKind::AuthFailed`] の `next_step`（対話 SSH ペインで先にログイン）が持つ
pub fn ensure_master(host: &str) -> Result<(), RemoteError> {
    // 多重化が無いプラットフォームでは束ねる器を作らない（#1090）。
    // **失敗検知が消えるわけではない**: 直後に走る sftp / ssh 自身が同じ分類済み
    // エラー（[`RemoteError`]）を返すので、「フォルダを開く前に失敗を捕まえる」
    // という #919 の契約はそのまま成立する。違うのは「認証が 1 回で済むか」だけ。
    // ControlPath の置き場がどこにも取れないホストも同じ扱い（#2855）
    if !multiplexing_for(host) {
        return Ok(());
    }
    if master_alive(host) {
        return Ok(());
    }
    let Some(ssh) = ssh_bin() else {
        return Err(RemoteError::new(
            RemoteErrorKind::ClientMissing,
            host,
            "ssh",
        ));
    };
    let Some(cp) = control_path(host) else {
        // 上の判定の後に置き場が使えなくなった（`$TMPDIR` が消えた等）。多重化なしで続ける
        return Ok(());
    };
    if let Err(e) = ensure_control_dir(host) {
        return Err(RemoteError::new(
            RemoteErrorKind::Other,
            host,
            format!("{}: {e}", cp.display()),
        ));
    }
    // 残骸ソケット（マスターが死んでいるのにファイルだけ残る）は消してから張る
    if cp.exists() {
        let _ = std::fs::remove_file(&cp);
    }
    let mut args = vec![
        "-o".to_string(),
        control_path_option(&cp),
        "-o".to_string(),
        "ControlMaster=yes".to_string(),
        "-o".to_string(),
        format!("ControlPersist={CONTROL_PERSIST_SECS}"),
        "-o".to_string(),
        format!("ConnectTimeout={CONNECT_TIMEOUT_SECS}"),
        // #1040: master にも keepalive を付ける。**これが無いと切断を誰も検知しない**。
        // `ServerAlive*` は多重化の master 側の設定で、相乗りしている slave
        // （= SSH ペインの ssh）は自分では送らない。実測（ブラックホール 66 秒）では
        // master 有りのペインが最後まで切断に気づかず、無言で凍ったままだった
        "-o".to_string(),
        format!("ServerAliveInterval={SERVER_ALIVE_INTERVAL_SECS}"),
        "-o".to_string(),
        format!("ServerAliveCountMax={SERVER_ALIVE_COUNT_MAX}"),
        "-o".to_string(),
        "BatchMode=yes".to_string(),
        // 対話セッションは張らない（器だけ作る）
        "-N".to_string(),
        "-f".to_string(),
    ];
    args.push(host.to_string());
    let out = spawn_capture(&ssh, &args, None, remote_timeout(), "ssh -N -f")
        .map_err(|e| e.into_remote(host, &ssh))?;
    if !out.status_ok {
        return Err(RemoteError::new(out.classify(), host, out.diagnosis()));
    }
    Ok(())
}

/// sftp のバッチを 1 回走らせる（転送を含まない = 上限は [`remote_timeout`]）
fn sftp_batch(host: &str, target: &str, commands: &[String]) -> Result<Output, RemoteError> {
    sftp_batch_within(host, target, commands, remote_timeout())
}

/// sftp のバッチを 1 回走らせる（上限を呼び手が決める = 転送は [`transfer_timeout`]。#2973）
fn sftp_batch_within(
    host: &str,
    target: &str,
    commands: &[String],
    budget: Duration,
) -> Result<Output, RemoteError> {
    let Some(sftp) = sftp_bin() else {
        return Err(RemoteError::new(
            RemoteErrorKind::ClientMissing,
            target,
            "sftp",
        ));
    };
    let mut args = common_opts(host, true);
    args.push("-b".into());
    args.push("-".into());
    args.push(host.to_string());
    let script = batch_script(commands);
    spawn_capture(&sftp, &args, Some(&script), budget, "sftp -b -")
        .map_err(|e| e.into_remote(target, &sftp))
}

/// 接続を確立し、リモートのホームディレクトリ（sftp の初期 cwd）を返す。
///
/// **フォルダを開く前にここで失敗を捕まえる**のが #919 の要点: ペインを作ってから
/// ssh に失敗させると、ペインの死とともに理由も消える
pub fn connect(host: &str) -> Result<String, RemoteError> {
    ensure_master(host)?;
    let out = sftp_batch(host, host, &["pwd".to_string()])?;
    if !out.status_ok {
        return Err(RemoteError::new(out.classify(), host, out.diagnosis()));
    }
    for line in out.stdout.lines() {
        if let Some(rest) = line.trim().strip_prefix("Remote working directory:") {
            return Ok(rest.trim().to_string());
        }
    }
    // 文言が読めなくても接続自体は成立している。ルートを返して先へ進める
    Ok("/".to_string())
}

/// ディレクトリを一覧する。symlink は実体がディレクトリかまで確かめる
pub fn list_dir(host: &str, path: &str) -> Result<Vec<RemoteEntry>, RemoteError> {
    let target = format!("{host}:{path}");
    ensure_master(host)?;
    let cmd = format!("ls -la {}", quote_sftp_arg(path));
    let out = sftp_batch(host, &target, &[cmd])?;
    if !out.status_ok {
        return Err(RemoteError::new(out.classify(), target, out.diagnosis()));
    }
    let mut entries = parse_ls_long(&out.stdout, path);

    // symlink の実体を 1 回のバッチでまとめて確かめる
    let links: Vec<String> = entries
        .iter()
        .filter(|e| e.kind == RemoteKind::Symlink)
        .take(MAX_SYMLINK_PROBES)
        .map(|e| e.path.clone())
        .collect();
    if !links.is_empty() {
        let probes: Vec<String> = links
            .iter()
            // `-` 前置 = 失敗しても後続を打ち切らない（sftp のバッチ規則）
            .map(|p| format!("-ls -1 {}", quote_sftp_arg(&format!("{p}/"))))
            .collect();
        if let Ok(probe_out) = sftp_batch(host, &target, &probes) {
            let sections = split_batch_sections(&probe_out.stdout);
            for (link, (_, body)) in links.iter().zip(sections.iter()) {
                if !probe_says_directory(body) {
                    if let Some(e) = entries.iter_mut().find(|e| &e.path == link) {
                        e.kind = RemoteKind::File;
                    }
                }
            }
        }
    }
    Ok(entries)
}

/// リモートファイルの写しを置くローカルのパス（純粋関数）。
///
/// 拡張子を保つのはプレビューの種別判定が拡張子を見るため。パスをハッシュへ落とすのは
/// リモートのディレクトリ構造をローカルへ再現しないため（深いパス・記号を持ち込まない）
pub fn local_cache_path(cache: &Path, host: &str, path: &str) -> PathBuf {
    cache
        .join(short_hash(host))
        .join(format!("{}-{}", short_hash(path), base_name(path)))
}

/// 手元の写しが指す SSH 先のファイル（[`RemoteCopies`]）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteCopy {
    pub remote: RemoteRef,
    /// 書けないと分かっている（[`RemoteStat::writable_hint`] が偽）
    pub read_only: bool,
}

/// 開いた写し（手元のパス）から SSH 先を引く表（#3205）。
///
/// プレビューが映すのは手元の写しなので、「いま映しているファイルの保存を SSH 先へも送るか」は
/// **映しているパス**から決まる。ペインの側に印だけを持つと、ペインの中身が別のファイルへ替わっても前の印が残り、
/// 替えた後のファイルの中身を前の SSH 先へ書く。逆に、替えるときに印を消すだけだと、写しへ戻ったとき
/// （ジャンプ履歴の戻る / 進む）に印が付かず、保存が手元の写しで終わる。
///
/// 写しのパスは（ホスト, パス）ごとに 1 つ（[`local_cache_path`]）なので、表は開いた SSH 先のファイルの数だけ持つ
#[derive(Debug, Default)]
pub struct RemoteCopies {
    by_path: std::collections::HashMap<PathBuf, RemoteCopy>,
}

impl RemoteCopies {
    /// `shown`（プレビューが映している写しのパス）が `remote` の写しだと覚える。開き直しは素性を新しい方へ替える
    pub fn remember(&mut self, shown: &Path, remote: RemoteRef, read_only: bool) {
        self.by_path
            .insert(shown.to_path_buf(), RemoteCopy { remote, read_only });
    }

    /// `shown` が写しなら SSH 先のファイル（手元のファイルなら `None`）
    pub fn find(&self, shown: &Path) -> Option<&RemoteCopy> {
        self.by_path.get(shown)
    }
}

/// 写しの SSH 先の記録（`<写し>.tako-origin`。#3208）。
///
/// [`RemoteCopies`] はプロセスの中だけなので、tako を起動し直すと、復元したプレビューの写しがどの SSH 先の
/// ファイルかを引けない（保存が手元の写しで終わるのに「保存済み」と答えていた）。写しの名前はパスのハッシュで
/// 元へ戻せないため、基準（[`baseline_path`]）と同じく写しの隣に残す
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CopyOriginRecord {
    pub host: String,
    pub path: String,
    /// 取得した時点で書けないと分かっていた（[`RemoteStat::writable_hint`] が偽）
    pub read_only: bool,
}

/// プレビューが映しているパスの正体（[`origin_of_copy`]）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CopyOrigin {
    /// 手元のファイル
    Local,
    /// SSH 先のファイルの写し
    Copy(RemoteCopy),
    /// SSH 先のファイルの写しだが、どのファイルかが分からない。保存を通すと「手元の写しへ書けただけ」を
    /// 保存できたと言うことになるので、編集も保存も断る
    Unknown,
}

/// 写しの SSH 先の記録の置き場
fn origin_record_path(copy: &Path) -> PathBuf {
    PathBuf::from(format!("{}.tako-origin", copy.display()))
}

/// 写しの SSH 先を記録する（[`fetch_file`] が写しを置いたときに呼ぶ）
fn write_origin_record(copy: &Path, record: &CopyOriginRecord) -> std::io::Result<()> {
    let json = serde_json::to_vec_pretty(record).map_err(std::io::Error::other)?;
    crate::platform::fs_meta::save_replacing(&origin_record_path(copy), &json)
}

/// #3208 の A/B の env（`1` = 修正前の形 = SSH 先の記録を書かず、読まない）
pub const ISSUE3208_LEGACY_ENV: &str = "TAKO_3208_LEGACY";

/// 検証プロセスの門の内側でだけ読む = 本番の GUI では効かない
pub fn issue3208_legacy() -> bool {
    crate::paths::is_verification_process()
        && std::env::var(ISSUE3208_LEGACY_ENV).ok().as_deref() == Some("1")
}

/// `shown` が写しなら、どの SSH 先のファイルか（#3208。[`RemoteCopies`] に無いパスで呼ぶ）。
///
/// 記録は**そのまま信じない**: 記録の（ホスト, パス）から作った写しのパスが `shown` と一致したときだけ使う。
/// 壊れている・読めない・合わない記録なら [`CopyOrigin::Unknown`]。記録が無い（#3208 より前の版が開いた）写しは、
/// 開いている SSH 先のフォルダ（`folders`）の直下にあるファイルだと写しのパスで確かめられたときだけ決める。
/// 読むのは小さなファイル 1 つで、SSH 先へは繋ぎに行かない
pub fn origin_of_copy(shown: &Path, folders: impl FnOnce() -> Vec<RemoteRef>) -> CopyOrigin {
    match cache_dir() {
        Some(cache) if !issue3208_legacy() => origin_of_copy_in(&cache, shown, folders),
        _ => CopyOrigin::Local,
    }
}

fn origin_of_copy_in(
    cache: &Path,
    shown: &Path,
    folders: impl FnOnce() -> Vec<RemoteRef>,
) -> CopyOrigin {
    let Some(copy) = as_copy_path(cache, shown) else {
        return CopyOrigin::Local;
    };
    let is_this = |remote: &RemoteRef| local_cache_path(cache, &remote.host, &remote.path) == copy;
    let record = match std::fs::read(origin_record_path(&copy)) {
        Ok(json) => json,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let name = copy.file_name().and_then(|n| n.to_str()).unwrap_or("");
            let base = name.get(COPY_HASH_LEN + 1..).unwrap_or("");
            let found = folders()
                .into_iter()
                .map(|f| RemoteRef::new(f.host, join_remote(&f.path, base)))
                .find(is_this);
            return match found {
                // 書けるかは分からない。書けないファイルは保存のときの素性で断る（`save_file_against`）
                Some(remote) => CopyOrigin::Copy(RemoteCopy {
                    remote,
                    read_only: false,
                }),
                None => CopyOrigin::Unknown,
            };
        }
        Err(e) => {
            tracing::warn!("写しの SSH 先の記録を読めない: {e}");
            return CopyOrigin::Unknown;
        }
    };
    match serde_json::from_slice::<CopyOriginRecord>(&record) {
        Ok(r) if is_this(&RemoteRef::new(r.host.clone(), r.path.clone())) => {
            CopyOrigin::Copy(RemoteCopy {
                remote: RemoteRef::new(r.host, r.path),
                read_only: r.read_only,
            })
        }
        Ok(_) => {
            tracing::warn!("写しの SSH 先の記録が別のファイルを指している");
            CopyOrigin::Unknown
        }
        Err(e) => {
            // 素の文言は値（ホスト・パス）を引用しうるので、種類と位置だけにする（#2230）
            let reason = crate::load_issue::json_error_reason(&e);
            tracing::warn!("写しの SSH 先の記録が壊れている: {reason}");
            CopyOrigin::Unknown
        }
    }
}

/// [`short_hash`] の桁数
const COPY_HASH_LEN: usize = 16;

/// `shown` が写しの置き場の形（`<cache>/<ホストのハッシュ>/<パスのハッシュ>-<名前>`）なら、`cache` から組み直した
/// パスを返す。置き場までの書き方だけが違うパス（シンボリックリンク越し）も同じ写しとして扱う
fn as_copy_path(cache: &Path, shown: &Path) -> Option<PathBuf> {
    use crate::platform::path::canonicalize;
    let is_hash = |s: &str| s.len() == COPY_HASH_LEN && s.bytes().all(|b| b.is_ascii_hexdigit());
    let name = shown.file_name()?.to_str()?;
    let host_dir = shown.parent()?;
    let host = host_dir.file_name()?.to_str()?;
    if !is_hash(host)
        || !name.get(..COPY_HASH_LEN).is_some_and(is_hash)
        || name.as_bytes().get(COPY_HASH_LEN) != Some(&b'-')
    {
        return None;
    }
    let root = host_dir.parent()?;
    let same_root = root == cache
        || matches!((canonicalize(root), canonicalize(cache)), (Ok(a), Ok(b)) if a == b);
    same_root.then(|| cache.join(host).join(name))
}

/// リモートファイルをローカルのキャッシュへ落とし、パスと素性を返す。
///
/// プレビューは**この実体（ローカル）**を開くので、構文色・md・画像・PDF・目次・リンクの
/// 既存スタックがそのまま効く。サイズ上限は [`MAX_PREVIEW_BYTES`]（#65 要件 3）。
///
/// 素性（mode）も返すのは、**書けないファイルを読み取り専用として見せる**ため（#966）
pub fn fetch_file(
    host: &str,
    path: &str,
    max_bytes: u64,
) -> Result<(PathBuf, Option<RemoteStat>), RemoteError> {
    let target = format!("{host}:{path}");
    ensure_master(host)?;

    // サイズを先に見る（大きいファイルを掴んでから気づくのを避ける）
    let listing = sftp_batch(host, &target, &[format!("ls -la {}", quote_sftp_arg(path))])?;
    if !listing.status_ok {
        return Err(RemoteError::new(
            listing.classify(),
            target,
            listing.diagnosis(),
        ));
    }
    let stat = parse_stat(&listing.stdout);
    if let Some(stat) = &stat {
        if kind_from_mode(&stat.mode) == Some(RemoteKind::Dir) {
            return Err(RemoteError::new(
                RemoteErrorKind::NotDirectory,
                target,
                "ディレクトリはプレビューできない",
            ));
        }
        if stat.size > max_bytes {
            return Err(RemoteError::new(
                RemoteErrorKind::TooLarge,
                target,
                format!("{} バイト > 上限 {} バイト", stat.size, max_bytes),
            ));
        }
    }

    let Some(dir) = cache_dir() else {
        return Err(RemoteError::new(
            RemoteErrorKind::Other,
            target,
            "data_dir を解決できない",
        ));
    };
    let local = local_cache_path(&dir, host, path);
    if let Some(host_dir) = local.parent() {
        if let Err(e) = std::fs::create_dir_all(host_dir) {
            return Err(RemoteError::new(
                RemoteErrorKind::Other,
                target,
                format!("{}: {e}", host_dir.display()),
            ));
        }
    }
    // 転送の上限は大きさから（素性が読めなければ上限いっぱい。#2973）
    let bytes = stat.as_ref().map_or(max_bytes, |s| s.size.min(max_bytes));
    // 写しへ直に落とさない: 写しにだけ残る編集を退避する前に消してしまう（#3198）
    let fetched = fetch_to_temp(host, path, bytes)?;
    let placed = place_fetched(&RemoteRef::new(host, path), &local, &fetched);
    let _ = std::fs::remove_file(&fetched);
    placed.map_err(|e| {
        RemoteError::new(
            RemoteErrorKind::Other,
            target.clone(),
            format!("手元の写しを置き換えられない: {e}"),
        )
    })?;
    // 起動し直した後に、この写しがどの SSH 先のファイルかを引けるようにする（#3208）。書けなくても開くのは
    // 止めない（起動し直した後は「分からない」に倒れて、保存を断る）
    if !issue3208_legacy() {
        let record = CopyOriginRecord {
            host: host.to_string(),
            path: path.to_string(),
            read_only: stat.as_ref().and_then(RemoteStat::writable_hint) == Some(false),
        };
        if let Err(e) = write_origin_record(&local, &record) {
            tracing::warn!("写しの SSH 先を記録できない {target}: {e}");
        }
    }
    Ok((local, stat))
}

/// 手元の写しと基準を置き換える間の錠（取得が重なっても、写しと基準が別の版の組にならない）。
/// 持ったまま ssh / sftp を待たない
fn copy_files() -> std::sync::MutexGuard<'static, ()> {
    static FILES: Mutex<()> = Mutex::new(());
    FILES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// 取れた中身（`fetched`）を手元の写しにする。写しにだけ残る編集は、先に退避する（#3198）
fn place_fetched(remote: &RemoteRef, local: &Path, fetched: &Path) -> std::io::Result<()> {
    let _files = copy_files();
    let now = std::fs::read(fetched)?;
    if !issue3198_legacy() {
        keep_unsent_copy(remote, local, &now)?;
    }
    adopt_remote_version(remote, &now, || {
        // 名前の付け替えなら、sftp が付けた権限（SSH 先の mode）ごと移る
        std::fs::rename(fetched, local).or_else(|_| std::fs::copy(fetched, local).map(|_| ()))
    })
}

/// 手元の写しを SSH 先の版（`bytes`）へ置き換える（[`copy_files`] を持って呼ぶ。`put` = 写しを書く）。
///
/// **書いた中身がいまの SSH 先の内容**なので、ここで競合検知の基準を進める（#966）。編集を始めるときに作るのでは
/// なく置き換えのたびに更新するのは、「リモートを読み直して競合を解消する」導線（もう一度 open-file する）が
/// そのまま効くようにするため。写し → 基準の順に書く: 間で落ちても「新しい写し + 前の基準」で、続きから保存しても
/// SSH 先が変わっていれば競合になる。逆だと前の編集が新しい版の続きに見えて、黙って上書きする
fn adopt_remote_version(
    remote: &RemoteRef,
    bytes: &[u8],
    put: impl FnOnce() -> std::io::Result<()>,
) -> std::io::Result<()> {
    // 写しより先に決める（写しの監視がすぐ読みに来る。[`BodyBasis::of_copy`]）
    basis::set_copy(&BodyBasis::at(remote, Some(ContentMark::of(bytes))));
    put()?;
    if let Err(e) = write_baseline(&remote.host, &remote.path, bytes) {
        tracing::warn!("開いた時点の記録を作れない {}: {e}", remote.label());
    }
    Ok(())
}

/// 手元の写しが、SSH 先の元の版（基準）とも今の版（`now`）とも違い、退避にも無いなら、送れていない編集として
/// 退避する（#3198）。前の版が SSH 先へ送らずに保存した編集（#3189 / #3208）と、書き戻しの途中で終わった編集が
/// 写しにだけ残る。
///
/// 基準が無い写しは退避しない（編集できなかった版が置いた写しで、SSH 先が変わっただけかを見分けられない）。
/// 書き戻しの最中なら、その中身は札の持ち主が送るか退避する
fn keep_unsent_copy(remote: &RemoteRef, local: &Path, now: &[u8]) -> std::io::Result<()> {
    let copy = match std::fs::read(local) {
        Ok(copy) => copy,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    let Some(base) = read_baseline(&remote.host, &remote.path) else {
        return Ok(());
    };
    if copy == base || copy == now || is_pushing(remote) {
        return Ok(());
    }
    let Some(dir) = pending_dir() else {
        return Err(std::io::Error::other("data_dir を解決できない"));
    };
    std::fs::create_dir_all(&dir)?;
    let mark = ContentMark::of(&copy);
    let _files = pending_files();
    let slots = pending_slots(&dir, remote);
    if slots
        .iter()
        .any(|slot| matches!(slot.content(&dir), Ok(Some(kept)) if kept == mark))
    {
        return Ok(());
    }
    let order = capture_order();
    write_slot(
        &dir,
        &free_slot(&slots, remote, order),
        &copy,
        &PendingWrite {
            id: String::new(),
            host: remote.host.clone(),
            path: remote.path.clone(),
            kind: PENDING_UNSENT.to_string(),
            error: Note::new(
                "SSH 先へ送れたか分からない編集が手元の写しにだけ残っていた / 送るなら tako remote-folder push",
                "An edit that may never have been sent was only in the local copy / run tako remote-folder push to send it",
            )
            .text()
            .to_string(),
            at: unix_secs(),
            attempts: 0,
            size: copy.len() as u64,
            base: Some(ContentMark::of(&base)),
            order: Some(order),
        },
    )
}

// --- 書き戻し（#966。リモートフォルダ段階 2） -------------------------------
//
// # 「キャッシュを本物と思って保存する」事故を何で置き換えたか
//
// 段階 1（#919）は編集を**構造的に禁じて**いた。本体は `remote-cache/` に落ちた
// ローカルの写しなので、止めないと「保存できた気になる」（リモートには何も書かれない）。
// 禁止を外す代わりに置いたのがこの節の 3 つ:
//
// 1. **アトミックな書き戻し**: 同じディレクトリへ一時ファイルを `put` してから
//    `rename` で被せる（OpenSSH の `posix-rename@openssh.com` は既存を上書きする =
//    Linux / Windows の実機で実測）。途中で切れても**元のファイルは壊れない**
// 2. **競合検知**: 「開いた時点の内容」を [`baseline_path`] に持ち、書く前に
//    リモートの実体と突き合わせる。**サイズと mtime ではなく内容そのもの**を見る
//    （`ls -la` の日時は分の分解能しかなく、同じ分・同じサイズの書き換えを見逃す）
// 3. **失われない失敗**: 押し出しに失敗したら「書きたかった内容」をローカルへ退避し
//    （[`PushTicket::save`]）、[`push_pending`] で再試行できる。
//    切断中の保存が無言で消えないのはこれ
//
// # mode を戻すのはなぜか
//
// `put` は元のファイルの mode を引き継がない（実測: `-rwxr-xr-x` が `-rw-r--r--` に
// なる）。`rename` で被せると**実行権が落ちる**ので、POSIX として読める mode なら
// 書き戻したあとに `chmod` で戻す。Windows の sftp-server は mode 欄が `-rw-******`
// で意味を持たない（`chmod` は成功するが効かない = 実測）ので送らない

/// リモートの 1 ファイルの素性。競合検知の材料と、書けるかの見立てに使う
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteStat {
    pub size: u64,
    /// `ls -la` の日時欄（`Aug 27 14:58` / `Aug 27 2025`）。
    /// **分の分解能しかない**ので単独では競合検知に使わない
    pub mtime: String,
    /// mode 欄（`-rw-r--r--` / Windows の `-rw-******`）
    pub mode: String,
}

impl RemoteStat {
    /// 書き込めそうか。`Some(false)` は「**どの位置にも `w` が無い** = 確実に書けない」、
    /// `Some(true)` は「どこかに `w` がある」、`None` は「mode が読めない」
    /// （Windows の `*` 埋め）。
    ///
    /// 所有者が自分かは sftp からは分からないので、`Some(true)` は
    /// **書ける保証ではない**（実際の可否は書いてみて分類する）。
    /// 使い道は「確実に書けないものを読み取り専用として見せる」側だけ
    pub fn writable_hint(&self) -> Option<bool> {
        writable_hint(&self.mode)
    }

    /// `chmod` で戻すべき 8 進数 mode（POSIX として読めるときだけ）
    pub fn octal_mode(&self) -> Option<String> {
        octal_mode(&self.mode)
    }
}

/// mode 欄から「確実に書けないか」を読む（純粋関数）。[`RemoteStat::writable_hint`] の実体
pub fn writable_hint(mode: &str) -> Option<bool> {
    let perms: Vec<char> = mode.chars().skip(1).collect();
    if perms.len() != 9 {
        return None;
    }
    // Windows の sftp-server は権限を `*` で埋める = 判定材料が無い
    if perms.contains(&'*') {
        return None;
    }
    Some(perms.contains(&'w'))
}

/// mode 欄を 8 進数へ（純粋関数）。`*` が混ざる（Windows）・長さが違うときは None
pub fn octal_mode(mode: &str) -> Option<String> {
    let perms: Vec<char> = mode.chars().skip(1).collect();
    if perms.len() != 9 || perms.contains(&'*') {
        return None;
    }
    let mut digits = String::new();
    for chunk in perms.chunks(3) {
        let mut v = 0u8;
        if chunk[0] == 'r' {
            v += 4;
        }
        if chunk[1] == 'w' {
            v += 2;
        }
        // 実行ビットは `x` に加えて setuid / setgid / sticky の小文字（`s` / `t`）でも立つ。
        // 大文字（`S` / `T`）は実行ビットが落ちている形
        if matches!(chunk[2], 'x' | 's' | 't') {
            v += 1;
        }
        digits.push((b'0' + v) as char);
    }
    Some(digits)
}

/// 書き戻し用の一時パス（純粋関数）。
///
/// **同じディレクトリ**に置くのが要点: `rename` は同一ファイルシステム内でしか
/// 成立しないので、`/tmp` へ置いてから被せることはできない。
/// 名前をドット始まりにするのは、失敗して残ってもツリーの既定表示（#550）で
/// 目に入らないようにするため
pub fn temp_remote_path(path: &str) -> String {
    let name = base_name(path);
    let tmp = format!(".{}.tako-{}.tmp", name, short_hash(path));
    match parent_remote(path) {
        Some(dir) => join_remote(&dir, &tmp),
        None => join_remote("/", &tmp),
    }
}

/// 競合の説明（純粋関数）。同じなら None。
/// **何がどう変わったか**を出す（「変わりました」だけだと次の一手を選べない）
pub fn conflict_detail(baseline: &[u8], current: &[u8]) -> Option<String> {
    ContentMark::of(baseline).conflict_detail(current)
}

/// 中身の印（大きさと SHA-256）。競合の検知が「元にした中身」と SSH 先を比べる材料（#3191）。
///
/// 退避（[`PendingWrite`]）は中身ではなく印を持つ。中身を 3 つ目のファイルに置くと、書いている途中で
/// 落ちた退避が「新しい基準 + 古い本文」になりえて、比べても競合にならない組が残る。印なら `.json` の
/// 1 回の置き換えで、本文より後に決まる
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ContentMark {
    pub size: u64,
    pub sha256: String,
}

impl ContentMark {
    pub fn of(bytes: &[u8]) -> Self {
        use sha2::Digest as _;
        let digest = sha2::Sha256::digest(bytes);
        Self {
            size: bytes.len() as u64,
            sha256: digest.iter().map(|b| format!("{b:02x}")).collect(),
        }
    }

    /// 元にした中身と `current` の違いの説明。同じなら None
    pub fn conflict_detail(&self, current: &[u8]) -> Option<String> {
        self.difference(&Self::of(current))
    }

    fn difference(&self, now: &Self) -> Option<String> {
        if self == now {
            return None;
        }
        Some(if self.size == now.size {
            format!("サイズは同じ（{} バイト）だが内容が違う", now.size)
        } else {
            format!("開いた時点 {} バイト → 現在 {} バイト", self.size, now.size)
        })
    }
}

/// 「開いた時点のリモート内容」の置き場。[`fetch_file`] が落とす作業用の写しの隣。
///
/// ファイルとして持つのは ①8MiB までの内容をメモリに抱えない ②tako を再起動しても
/// 競合検知が続けられる ③ペインを閉じても再試行できる、の 3 つのため
pub fn baseline_path(host: &str, path: &str) -> Option<PathBuf> {
    let local = local_cache_path(&cache_dir()?, host, path);
    // 拡張子を**置き換えず後ろへ足す**（`README.md` → `README.md.tako-base`）。
    // `with_extension` だと `a.b.c` と `a.b.d` が同じ名前へ落ちうる
    Some(PathBuf::from(format!("{}.tako-base", local.display())))
}

/// 開いた時点の内容を記録する（編集セッションを作るときに呼ぶ）
pub fn write_baseline(host: &str, path: &str, bytes: &[u8]) -> std::io::Result<()> {
    let Some(base) = baseline_path(host, path) else {
        return Err(std::io::Error::other("data_dir を解決できない"));
    };
    if let Some(dir) = base.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(base, bytes)
}

/// 開いた時点の内容（無ければ None = 競合を判定する材料が無い）
pub fn read_baseline(host: &str, path: &str) -> Option<Vec<u8>> {
    std::fs::read(baseline_path(host, path)?).ok()
}

/// 書き戻しの結果（応答に載せる）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveReport {
    /// 書いたバイト数
    pub bytes: u64,
    /// 一時ファイル + rename を通ったか（常に true。false になる経路は作っていない）
    pub atomic: bool,
    /// `chmod` で戻した mode（POSIX として読めなかったときは None）
    pub mode_restored: Option<String>,
    /// 書き戻した後のリモートの素性（読めたときだけ）
    pub stat: Option<RemoteStat>,
    /// 競合検知でリモートの内容を実際に取って突き合わせたか
    /// （false = 開いた時点と同じサイズ・同じ内容だと分かる材料が無く force で通した）
    pub verified: bool,
    /// 書いた中身の印
    pub mark: ContentMark,
    /// 書いた中身が引き継いでいない、送れていない保存がまだ残っているか（#3198）
    pub unsent_left: bool,
}

/// 1 ファイルの素性を読む（`ls -la <path>` 1 回）
pub fn stat_file(host: &str, path: &str) -> Result<RemoteStat, RemoteError> {
    let target = format!("{host}:{path}");
    ensure_master(host)?;
    let out = sftp_batch(host, &target, &[format!("ls -la {}", quote_sftp_arg(path))])?;
    if !out.status_ok {
        return Err(RemoteError::new(out.classify(), target, out.diagnosis()));
    }
    parse_stat(&out.stdout).ok_or_else(|| {
        RemoteError::new(
            RemoteErrorKind::Other,
            target,
            format!("ls の出力を解析できない: {}", first_lines(&out.stdout, 2)),
        )
    })
}

/// `ls -la <file>` の出力から素性を読む（純粋関数）
pub fn parse_stat(stdout: &str) -> Option<RemoteStat> {
    for line in stdout.lines() {
        let line = line.trim_end_matches('\r');
        if line.trim().is_empty() || is_echo_line(line) {
            continue;
        }
        if line.starts_with("Can't ") || line.starts_with("Couldn't ") {
            continue;
        }
        if let Some(row) = parse_ls_row(line) {
            if row.name == "." || row.name == ".." {
                continue;
            }
            return Some(RemoteStat {
                size: row.size,
                mtime: row.mtime,
                mode: row.mode,
            });
        }
    }
    None
}

/// リモートのファイルへ書き戻す（#966）。
///
/// 手順は 3 バッチ:
///
/// 1. `ls -la` で素性を読む（消えていれば競合、ディレクトリなら拒否、
///    上限を超える大きさに化けていれば競合）
/// 2. `get` で**現在の内容**を取り、開いた時点（[`baseline_path`]）と突き合わせる。
///    食い違えば書かずに [`RemoteErrorKind::Conflict`] を返す（`force` で上書き可）
/// 3. 一時ファイルへ `put` → `rename` で被せる → POSIX mode なら `chmod` で戻す →
///    `ls -la` で書けたことを確かめる
///
/// 成功したら開いた時点の記録を**書いた内容へ更新し**（次の保存の基準になる）、書いた中身が引き継いでいる
/// 送れなかった退避を消す（[`settle_pending_after_save`]。#3191 / #3198）。
///
/// 比べる相手は `expected`（書く中身が元にした版）で、いまの基準（[`baseline_path`]）ではない。基準は写しと一緒に
/// 進むので、それと比べると「元にした後で SSH 先が変わった」ことが見えない（送り直し = #3191・編集中の本文 =
/// #3198）。`order` = 書く中身を写した順番（[`capture_order`]）。
///
/// 製品の保存はこれを直に呼ばず [`PushTicket::save`] を通す（順番と、失敗したときの退避がそこにある）。
///
/// **UI スレッドで呼ばないこと**（ネットワーク I/O。GUI は背景へ投げる）
fn save_file_against(
    remote: &RemoteRef,
    bytes: &[u8],
    force: bool,
    expected: &Expected,
    order: u64,
) -> Result<SaveReport, RemoteError> {
    let (host, path) = (remote.host.as_str(), remote.path.as_str());
    let target = format!("{host}:{path}");
    ensure_master(host)?;

    // (1) 素性
    let stat = stat_file(host, path)?;
    if kind_from_mode(&stat.mode) == Some(RemoteKind::Dir) {
        return Err(RemoteError::new(
            RemoteErrorKind::NotDirectory,
            target,
            "ディレクトリへは書き戻せない",
        ));
    }
    // 書けないファイルは編集の開始で断っているが、前の版が残した写しの復元では書けるかが分からない（#3208）。
    // `rename` はディレクトリに書ければ通るので、ここで見ないと読み取り専用のファイルを置き換えてしまう
    if !force && stat.writable_hint() == Some(false) && !issue3208_legacy() {
        return Err(RemoteError::new(
            RemoteErrorKind::PermissionDenied,
            target,
            format!("読み取り専用のファイル（{}）", stat.mode),
        ));
    }

    // (2) 競合検知
    let mut verified = false;
    match &expected.base {
        Some(base) => {
            if stat.size > MAX_PREVIEW_BYTES {
                // 開いた時点は上限以下だったので、上限超えは変わった証拠
                if !force {
                    return Err(RemoteError::new(
                        RemoteErrorKind::Conflict,
                        target,
                        format!(
                            "リモート側が上限を超える大きさ（{} バイト）に変わっている",
                            stat.size
                        ),
                    ));
                }
            } else {
                // 大きさは分からない（競合を見るための取得）ので、プレビューの上限ぶんの転送を見込む（#2973）
                let current = fetch_to_temp(host, path, MAX_PREVIEW_BYTES)?;
                let read = std::fs::read(&current);
                let _ = std::fs::remove_file(&current);
                let current = read.map_err(|e| {
                    RemoteError::new(
                        RemoteErrorKind::Other,
                        target.clone(),
                        format!("取得した内容を読めない: {e}"),
                    )
                })?;
                verified = true;
                let now = ContentMark::of(&current);
                if let Some(detail) = base.difference(&now).filter(|_| !expected.allows(&now)) {
                    // 書こうとしている中身がもう載っている（置き換えた直後に回線が切れた保存の送り直し）
                    // なら、相手の変更ではない（#3191）
                    let already_there = current == bytes && !issue3191_legacy();
                    if !force && !already_there {
                        return Err(RemoteError::new(RemoteErrorKind::Conflict, target, detail));
                    }
                }
            }
        }
        None if !force => {
            return Err(RemoteError::new(
                RemoteErrorKind::Conflict,
                target,
                "開いた時点の内容が分からない（競合を判定できない）",
            ));
        }
        None => {}
    }

    // (3) 一時ファイルへ put → rename で被せる
    let local = write_temp(bytes).map_err(|e| {
        RemoteError::new(
            RemoteErrorKind::Other,
            target.clone(),
            format!("一時ファイルを作れない: {e}"),
        )
    })?;
    let remote_tmp = temp_remote_path(path);
    let mode_restored = stat.octal_mode();
    let mut commands = vec![
        format!(
            "put {} {}",
            quote_sftp_arg(&local.to_string_lossy()),
            quote_sftp_arg(&remote_tmp)
        ),
        format!(
            "rename {} {}",
            quote_sftp_arg(&remote_tmp),
            quote_sftp_arg(path)
        ),
    ];
    if let Some(octal) = &mode_restored {
        commands.push(format!("chmod {octal} {}", quote_sftp_arg(path)));
    }
    commands.push(format!("ls -la {}", quote_sftp_arg(path)));
    let out = sftp_batch_within(
        host,
        &target,
        &commands,
        transfer_timeout(bytes.len() as u64),
    );
    let _ = std::fs::remove_file(&local);
    let out = out?;
    if !out.status_ok {
        // 一時ファイルが残っていたら片付ける（`-` 前置 = 失敗しても打ち切らない）
        let _ = sftp_batch(
            host,
            &target,
            &[format!("-rm {}", quote_sftp_arg(&remote_tmp))],
        );
        return Err(RemoteError::new(out.classify(), target, out.diagnosis()));
    }

    // 次の保存の基準を「いま書いた内容」へ進める。写しに載っているのがこの中身の続きでなければ進めない
    // （前の起動の退避を送り直した回に進めると、SSH 先の古い版から開いた本文の保存が一致に見える。#3198）
    let mark = ContentMark::of(bytes);
    let on_copy = basis::on_copy(remote);
    if on_copy.carries(&mark) || issue3198_legacy() {
        if let Err(e) = write_baseline(host, path, bytes) {
            // ここで失敗しても書き戻し自体は成立している。起動し直した後の保存が
            // 競合の側へ倒れるだけなので、握り潰さず detail へ出す
            tracing::warn!("開いた時点の記録を更新できない {target}: {e}");
        }
        on_copy.note_landed(order, &mark);
    }
    settle_pending_after_save(remote, &mark, &expected.own, order);
    Ok(SaveReport {
        mark,
        unsent_left: has_pending(host, path),
        bytes: bytes.len() as u64,
        atomic: true,
        mode_restored,
        stat: parse_stat(&out.stdout),
        verified,
    })
}

// --- 同じリモートファイルへの書き戻しの順番（#3026） ------------------------------
//
// 書き戻し（[`save_file`]）は ssh / sftp を待つので UI スレッドの外で走る。GUI の ⌘S・自動保存（背景の押し出し）と
// CLI / MCP の保存（#3026 で背景の段へ移した）が同じファイルへ重なると、2 本の転送が並んで走り、
// **新しい本文の書き戻しが先に終わったとき古い本文が後から被さる**（競合検知の基準 = 開いた時点の記録も
// 同じ取り合いになり、先に書いた側の変更を「外での変更」と読む）。
//
// そこで同じ（ホスト, パス）への書き戻しは**札の順に 1 本ずつ**走らせる。札は押し出す本文を写したのと
// 同じ時点（UI スレッド）で取るので、札の順 = 本文の新しさの順。最後に書かれるのは常に最後に写した本文になる
//
// 退避の書き込みと後始末も札を持っている間に済ませる（[`PushTicket::save`]。#3191）。札を落としてから
// 退避すると、先に失敗した古い本文が、後から成功した新しい本文の後に退避として残る。退避の送り直しも
// 同じ札を取る（[`push_pending`] / [`resend_pending`]）

/// 前の札が 1 歩も進まないまま、ここまで待ったら諦める（漏れた札で後ろが永久に待たないための保険）。
/// 前の書き戻し 1 本の上限（接続・素性・取得・転送・後片付けのバッチ）の和なので、正常な前の札では届かない
fn push_turn_stall_budget() -> Duration {
    remote_timeout() * 4 + transfer_timeout(MAX_PREVIEW_BYTES) * 2
}

/// 1 つのファイルの札の行列（`next` = 次に配る番号・`serving` = 書いてよい番号・`done_early` = 順番より先に
/// 落とされた札）
#[derive(Default)]
struct PushLane {
    next: u64,
    serving: u64,
    done_early: std::collections::BTreeSet<u64>,
}

/// 札の行列の置き場（ファイルごとの行列と、番が進んだことを知らせる合図）
type PushLanes = (
    Mutex<std::collections::HashMap<RemoteRef, PushLane>>,
    std::sync::Condvar,
);

fn push_lanes() -> &'static PushLanes {
    static LANES: std::sync::OnceLock<PushLanes> = std::sync::OnceLock::new();
    LANES.get_or_init(Default::default)
}

/// 同じファイルへの書き戻しが走っているか、番を待っているか
fn is_pushing(remote: &RemoteRef) -> bool {
    let (lanes, _) = push_lanes();
    lanes
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .contains_key(remote)
}

/// 同じリモートファイルへの書き戻しの行列の 1 番（#3026）。**落とした（書き終えた・使わずに捨てた）ところで
/// 次の番になる**
#[derive(Debug)]
struct LaneTurn {
    key: RemoteRef,
    seq: u64,
    /// 本文を写した順番（退避と保存の成功のどちらが新しいかを比べる。[`capture_order`]）
    order: u64,
}

impl LaneTurn {
    fn take(remote: &RemoteRef) -> Self {
        let (lanes, _) = push_lanes();
        let mut lanes = lanes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let lane = lanes.entry(remote.clone()).or_default();
        let seq = lane.next;
        lane.next += 1;
        // 行列の錠の中で決める = 同じファイルの札の番号と順番が食い違わない
        let order = capture_order();
        Self {
            key: remote.clone(),
            seq,
            order,
        }
    }
}

/// 編集中の本文の書き戻しの順番札（#3026）。[`push_ticket`] で取り、[`PushTicket::save`] で書く
#[derive(Debug)]
pub struct PushTicket {
    turn: LaneTurn,
    basis: BodyBasis,
}

/// 札を取る（**UI スレッドで、押し出す本文を手元の写しへ書いて写したのと同じ時点で**呼ぶ。待たない・I/O しない）。
///
/// `basis` は**その本文の**元（`TextBuffer::remote_basis`）。SSH 先が変わったかの判定と、片付けてよい退避の判定が
/// これだけを見るので、渡さずに書く口は作れない（#3198）
pub fn push_ticket(basis: &BodyBasis, bytes: &[u8]) -> PushTicket {
    let turn = LaneTurn::take(basis.remote());
    note_on_copy(basis, turn.order, bytes);
    PushTicket {
        turn,
        basis: basis.clone(),
    }
}

/// 写しに載った中身を、本文の元へ覚える（保存の印は書き戻しより前に付ける: 書き戻しの途中で写しを読んだ
/// ほかのペインが、その続きだと分かる）
fn note_on_copy(basis: &BodyBasis, order: u64, bytes: &[u8]) {
    basis.note_saved(order, &ContentMark::of(bytes));
    basis::set_copy(basis);
}

/// 本文を写した順番（UNIX ナノ秒。同じプロセスの中では必ず増える）。
///
/// 札の番号（`seq`）は行列が空になると 0 へ戻り、tako を起動し直しても 0 へ戻るので、ファイルに残る退避とは
/// 比べられない。時計が戻ったぶんは [`is_newer_than_save`] が見る
fn capture_order() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = unix_nanos(std::time::SystemTime::now());
    let mut last = LAST.load(Ordering::Relaxed);
    loop {
        let next = now.max(last.saturating_add(1));
        match LAST.compare_exchange_weak(last, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return next,
            Err(seen) => last = seen,
        }
    }
}

impl LaneTurn {
    /// 自分の番（前の札がすべて落とされた）まで待つ（**UI スレッドで呼ばない**）。前の札が
    /// [`push_turn_stall_budget`] のあいだ 1 歩も進まなければ [`RemoteErrorKind::NoResponse`] で諦める
    fn wait_turn(&self) -> Result<(), RemoteError> {
        self.wait_turn_within(push_turn_stall_budget())
    }

    /// [`Self::wait_turn`] の上限を呼び手が決める形（単体テストが短い上限で諦めを確かめる）
    fn wait_turn_within(&self, stall: Duration) -> Result<(), RemoteError> {
        let (lanes, turn) = push_lanes();
        let mut guard = lanes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut last_serving = None;
        let mut deadline = Instant::now() + stall;
        loop {
            let Some(lane) = guard.get(&self.key) else {
                // 自分の札が生きている間は行列が消えない（消えていたら番を待つ相手もいない）
                return Ok(());
            };
            if lane.serving == self.seq {
                return Ok(());
            }
            // 前の札が進んだら待ちの上限を数え直す（行列が長いだけで諦めない）
            if last_serving != Some(lane.serving) {
                last_serving = Some(lane.serving);
                deadline = Instant::now() + stall;
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(RemoteError::new(
                    RemoteErrorKind::NoResponse,
                    self.key.label(),
                    format!(
                        "同じファイルへの前の書き戻しが {} 秒進まない（順番を待つのを諦めた）",
                        stall.as_secs()
                    ),
                ));
            }
            guard = turn
                .wait_timeout(guard, deadline - now)
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
    }
}

impl PushTicket {
    /// 自分の番まで待つ（[`LaneTurn::wait_turn`]。書き戻さずに順番だけを確かめるとき）
    pub fn wait_turn(&self) -> Result<(), RemoteError> {
        self.turn.wait_turn()
    }

    /// 自分の番を待って書き戻し、**退避の後始末まで済ませる**（#3191。UI スレッドで呼ばない）。
    ///
    /// GUI の ⌘S・自動保存・帯の上書き保存も、CLI / MCP とスマホの保存も、ここを通る 1 か所:
    ///
    /// - 書けたら、この本文が引き継いでいる退避を消す（[`settle_pending_after_save`]）
    /// - 書けなければ、書きたかった中身と**元にした中身の印**を退避する（切断中の保存が無言で消えない = #966）
    ///
    /// 札は後始末まで持ったままなので、次の札の保存は後始末の済んだ退避を見る
    pub fn save(self, bytes: &[u8], force: bool) -> Result<SaveReport, RemoteError> {
        self.save_within(bytes, force, push_turn_stall_budget())
    }

    /// [`Self::save`] の、番を待つ上限を呼び手が決める形（テストが短い上限で「後から取った札が先に諦める」
    /// 順番を作る）
    pub fn save_within(
        self,
        bytes: &[u8],
        force: bool,
        stall: Duration,
    ) -> Result<SaveReport, RemoteError> {
        let turn = self.turn.wait_turn_within(stall);
        save_or_stash(&self.basis, bytes, force, turn, self.turn.order)
    }

    /// 書き戻さずに退避だけする（#3205）。待っている間に SSH 先が自分の別の版へ進み、送るとそれを黙って消すと
    /// 分かっている中身に使う。元にした中身は記録しない = 接続が戻っても自動では送らず、人が送るまで残る
    pub fn stash(self, bytes: &[u8], error: &RemoteError) -> std::io::Result<()> {
        let lineage = Expected {
            base: None,
            own: self.basis.expected().own,
        };
        stash_pending(self.basis.remote(), bytes, error, &lineage, self.turn.order)
    }
}

/// 自分の番を待って、退避 1 件（`id`）を送る（[`push_pending`] / [`resend_pending`] の本体。#3191）
fn send_pending(remote: &RemoteRef, id: &str, by: PushBy) -> Result<Pushed, RemoteError> {
    let lane = LaneTurn::take(remote);
    let turn = lane.wait_turn();
    // 退避は**番が来てから**読む（待っている間の保存が置き換えたり消したりする）
    let Some((entry, bytes, order)) = load_pending(remote, id) else {
        return turn.map(|()| Pushed::Gone);
    };
    if matches!(by, PushBy::Reconnect) && !entry.resends_on_reconnect() {
        return Ok(Pushed::LeftToHand(ContentMark::of(&bytes)));
    }
    let (force, base) = match (by, entry.base) {
        (PushBy::Reconnect, base) => (false, base),
        (PushBy::Hand { force }, Some(base)) => (force, Some(base)),
        // 元にした中身を持たない退避を人が送るときは、#3191 より前と同じくいまの基準と比べる
        (PushBy::Hand { force }, None) => (
            force,
            read_baseline(&remote.host, &remote.path).map(|b| ContentMark::of(&b)),
        ),
    };
    let result =
        turn.and_then(|()| save_file_against(remote, &bytes, force, &Expected::only(base), order));
    if let Err(e) = &result {
        // 失敗しても退避は残す（試行回数と理由だけ進める）
        note_pending_failure(remote, id, e, order);
    }
    result.map(|report| Pushed::Sent(report, bytes))
}

/// 番を待たずに書き戻す（同期の保存 = UI スレッドで走る腕だけ。後始末は [`PushTicket::save`] と同じ）。
///
/// 先に取られた札の持ち主は、UI スレッドが次に空くまで走り出さないことがある（GUI の ⌘S は foreground の
/// 仕事から background へ出る）。UI スレッドで番を待つと、進まない札を上限まで待って画面が止まる
pub fn save_without_turn(
    basis: &BodyBasis,
    bytes: &[u8],
    force: bool,
) -> Result<SaveReport, RemoteError> {
    let order = capture_order();
    note_on_copy(basis, order, bytes);
    save_or_stash(basis, bytes, force, Ok(()), order)
}

/// 書き戻し、書けなければ退避する（保存の後始末の 1 実装。#3191）
fn save_or_stash(
    basis: &BodyBasis,
    bytes: &[u8],
    force: bool,
    turn: Result<(), RemoteError>,
    order: u64,
) -> Result<SaveReport, RemoteError> {
    let remote = basis.remote();
    // 転送の前に写す（番を待つ間に前の保存が書けていれば、それが元になっている）
    let lineage = if issue3198_legacy() {
        Expected::only(read_baseline(&remote.host, &remote.path).map(|b| ContentMark::of(&b)))
    } else {
        let lineage = basis.expected();
        if turn.is_ok() && basis.is_on_copy() {
            drop_foreign_baseline(remote, &lineage);
        }
        lineage
    };
    let result = turn.and_then(|()| save_file_against(remote, bytes, force, &lineage, order));
    match &result {
        Ok(report) => basis.note_landed(order, &report.mark),
        // **ここが「切断中の保存が無言で消えない」の実体**（#966）
        Err(e) => {
            if let Err(io) = stash_pending(remote, bytes, e, &lineage, order) {
                eprintln!("warning: 退避できない {}: {io}", remote.label());
            }
        }
    }
    result
}

/// 写しに載せた本文が元にしていない版の基準を捨てる（別のペインの保存で進んだ後に、上書き保存で写しを替えた）。
/// 残すと、書けずに起動し直した後、この本文がその版の続きに見えて黙って上書きする（#3198）
fn drop_foreign_baseline(remote: &RemoteRef, lineage: &Expected) {
    let foreign = read_baseline(&remote.host, &remote.path)
        .is_some_and(|kept| !lineage.allows(&ContentMark::of(&kept)));
    if let Some(path) = baseline_path(&remote.host, &remote.path).filter(|_| foreign) {
        if let Err(e) = std::fs::remove_file(&path) {
            tracing::warn!("古い基準を消せない {}: {e}", remote.label());
        }
    }
}

/// 退避を送るきっかけ
#[derive(Debug, Clone, Copy)]
enum PushBy {
    /// 接続が戻った（自動）。元にした中身と比べられる退避だけを、競合を踏み潰さずに送る
    Reconnect,
    /// 人・AI が頼んだ（`tako remote-folder push`・スマホの「送り直す」）
    Hand { force: bool },
}

/// 退避 1 件を送ろうとした結末（SSH 先へ書けなかったときは `Err`）
enum Pushed {
    /// 書いた結果と、書いた中身
    Sent(SaveReport, Vec<u8>),
    /// 退避がもう無い（番を待っている間に、より新しい保存が書けた・別の送り直しが送った）
    Gone,
    /// 人が決める退避なので、自動では送らなかった（[`PendingWrite::resends_on_reconnect`]。
    /// 退避には触っていない）。退避の中身の印を添える
    LeftToHand(ContentMark),
}

impl Drop for LaneTurn {
    fn drop(&mut self) {
        let (lanes, turn) = push_lanes();
        let mut lanes = lanes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(lane) = lanes.get_mut(&self.key) {
            if lane.serving == self.seq {
                lane.serving += 1;
                while lane.done_early.remove(&lane.serving) {
                    lane.serving += 1;
                }
            } else {
                // 順番より先に落とされた（使わずに捨てた）札は、番が来たところで飛ばす
                lane.done_early.insert(self.seq);
            }
            if lane.serving == lane.next {
                lanes.remove(&self.key);
            }
        }
        drop(lanes);
        turn.notify_all();
    }
}

/// リモートの現在の内容を一時ファイルへ落とす（写しは汚さない）。`expected` = 見込む大きさ（転送の上限を決める）
fn fetch_to_temp(host: &str, path: &str, expected: u64) -> Result<PathBuf, RemoteError> {
    let target = format!("{host}:{path}");
    let dir = temp_dir_for_writes().map_err(|e| {
        RemoteError::new(
            RemoteErrorKind::Other,
            target.clone(),
            format!("一時ディレクトリを作れない: {e}"),
        )
    })?;
    let local = dir.join(format!("cur-{}", temp_token()));
    let _ = std::fs::remove_file(&local);
    let out = sftp_batch_within(
        host,
        &target,
        &[format!(
            "get {} {}",
            quote_sftp_arg(path),
            quote_sftp_arg(&local.to_string_lossy())
        )],
        transfer_timeout(expected),
    )?;
    if !out.status_ok || !local.exists() {
        return Err(RemoteError::new(out.classify(), target, out.diagnosis()));
    }
    Ok(local)
}

/// 書き戻す内容を置く一時ファイル
fn write_temp(bytes: &[u8]) -> std::io::Result<PathBuf> {
    let dir = temp_dir_for_writes()?;
    let local = dir.join(format!("put-{}", temp_token()));
    std::fs::write(&local, bytes)?;
    Ok(local)
}

/// プロセス内で一意な一時ファイル名。
///
/// **内容やパスから作ってはいけない**: 2 枚のペインが同時に保存すると同じ名前へ
/// 落ちて、片方の内容がもう片方のファイルへ書かれる（同じ大きさのファイルで踏む）
fn temp_token() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    format!(
        "{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    )
}

fn temp_dir_for_writes() -> std::io::Result<PathBuf> {
    let dir = match cache_dir() {
        Some(d) => d.join("tmp"),
        None => std::env::temp_dir().join("tako-remote-tmp"),
    };
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

// --- 送れなかった保存の退避と再試行（#966 受け入れ条件 3） -------------------

/// 押し出せなかった保存 1 件。**内容そのものは隣の `.body` に置く**（JSON に
/// 埋めると 8MiB のテキストが 1 行になり、壊れたときに手で救えない）
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PendingWrite {
    /// 退避のファイル名（拡張子を除く）。記録には書かず、読んだときに埋める
    #[serde(skip)]
    id: String,
    pub host: String,
    pub path: String,
    /// 最後の失敗の種別（[`RemoteErrorKind::as_str`]）
    #[serde(default)]
    pub kind: String,
    /// 最後の失敗理由（要約 + 次の一手）
    #[serde(default)]
    pub error: String,
    /// 記録した時刻（UNIX 秒）
    #[serde(default)]
    pub at: u64,
    /// 試行回数
    #[serde(default)]
    pub attempts: u32,
    /// 書きたい内容のバイト数
    #[serde(default)]
    pub size: u64,
    /// 元にした中身の印（#3191。送り直しはこれと SSH 先を比べる）。
    /// 無い = #3191 より前の版が書いた退避。自動では送らず、人の `push` に任せる
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<ContentMark>,
    /// 書きたい中身を写した順番（#3191。[`capture_order`]）。無ければ `.body` の更新時刻で代える
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<u64>,
}

impl PendingWrite {
    pub fn label(&self) -> String {
        format!("{}:{}", self.host, self.path)
    }

    /// 接続が戻ったときに自動で送るか（#3191）。送らないのは、元にした中身と比べられない退避と、
    /// いちど競合になった退避と、開き直しで写しから拾った退避（[`PENDING_UNSENT`]）。競合は SSH 先が元と同じ
    /// 中身へ戻っていても送らない（中身の比べだけだと、相手が自分の変更を取り消した後に、人が採らないと決めた
    /// 版が載る）。拾った編集は、人が開き直して SSH 先の版を見ているので、送るかを人が決める
    pub fn resends_on_reconnect(&self) -> bool {
        let by_hand = [RemoteErrorKind::Conflict.as_str(), PENDING_UNSENT];
        (self.base.is_some() && !by_hand.contains(&self.kind.as_str())) || issue3191_legacy()
    }
}

/// 開き直しのときに手元の写しから拾った退避の種別（[`PendingWrite::kind`]。#3198）。送ろうとして失敗したのではない
pub const PENDING_UNSENT: &str = "unsent";

/// #3191 の A/B の env（`1` = 修正前の形 = 保存の成功が退避を残し、送り直しが元にした中身を見ず、
/// 札も取らない）
pub const ISSUE3191_LEGACY_ENV: &str = "TAKO_3191_LEGACY";

/// #3191 の A/B が立っているか（検証プロセスの外では常に false = 本番の GUI では効かない）
pub fn issue3191_legacy() -> bool {
    crate::paths::is_verification_process()
        && std::env::var(ISSUE3191_LEGACY_ENV).ok().as_deref() == Some("1")
}

/// #3198 の A/B の env（`1` = 修正前の形 = 保存は本文の元ではなくいまの基準と比べ、成功は前の退避を中身を見ずに消す）
pub const ISSUE3198_LEGACY_ENV: &str = "TAKO_3198_LEGACY";

/// #3198 の A/B が立っているか（検証プロセスの外では常に false）。#3191 の修正前の形は #3198 の修正前でもある
pub fn issue3198_legacy() -> bool {
    issue3191_legacy()
        || (crate::paths::is_verification_process()
            && std::env::var(ISSUE3198_LEGACY_ENV).ok().as_deref() == Some("1"))
}

/// 退避のファイルを読み書きする間の錠（`.body` と `.json` の組が別のスレッドの書き込みと混ざらない）。
/// 持ったまま ssh / sftp を待たない
fn pending_files() -> std::sync::MutexGuard<'static, ()> {
    static FILES: Mutex<()> = Mutex::new(());
    FILES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// 退避の置き場（`<data_dir>/remote-cache/pending/`）
pub fn pending_dir() -> Option<PathBuf> {
    Some(cache_dir()?.join("pending"))
}

/// 退避の識別子（host + path で決まる）。同じファイルの 2 件目以降は後ろに写した順番が付く（[`free_slot`]）
pub fn pending_id(host: &str, path: &str) -> String {
    format!("{}-{}", short_hash(host), short_hash(path))
}

/// 退避 1 件の置き場。
///
/// 同じ本文から出た退避は 1 件で、後の失敗が置き換える。**別の本文から出たものは並べて残す**（#3198。前の起動で
/// 送れなかった保存が残るファイルを開き直し、その編集もまた送れなかったとき、片方がもう片方を消さない）
struct PendingSlot {
    id: String,
    /// 中身を写した順番（[`pending_order`]）
    order: u64,
}

impl PendingSlot {
    /// 本文の印。本文が無ければ（記録だけが残った）`None`、読めなければ `Err`
    fn content(&self, dir: &Path) -> std::io::Result<Option<ContentMark>> {
        match std::fs::read(dir.join(format!("{}.body", self.id))) {
            Ok(body) => Ok(Some(ContentMark::of(&body))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// `carried` の中身を引き継いでいる本文が、これを置き換えて・片付けてよいか。
    /// 中身を読めないものは触らない。本文が無いもの（記録だけ）は失うものが無い
    fn is_carried_by(&self, dir: &Path, carried: &[ContentMark]) -> bool {
        issue3198_legacy()
            || match self.content(dir) {
                Ok(Some(mark)) => carried.contains(&mark),
                Ok(None) => true,
                Err(_) => false,
            }
    }
}

/// このファイルの退避を全部（写した順で新しいものが先。[`pending_files`] を持って呼ぶ）
fn pending_slots(dir: &Path, remote: &RemoteRef) -> Vec<PendingSlot> {
    let first = pending_id(&remote.host, &remote.path);
    let mut slots: Vec<PendingSlot> = pending_ids(dir, &first)
        .into_iter()
        .filter_map(|id| pending_order(dir, &id).map(|order| PendingSlot { id, order }))
        .collect();
    slots.sort_by(|a, b| b.order.cmp(&a.order).then_with(|| a.id.cmp(&b.id)));
    slots
}

/// `first` のファイルの退避の識別子（`{first}` と `{first}-{順番}`。識別子は決まった長さなので、別のファイルの
/// ものは混ざらない）
fn pending_ids(dir: &Path, first: &str) -> std::collections::BTreeSet<String> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let id = name
                .strip_suffix(".body")
                .or_else(|| name.strip_suffix(".json"))?;
            let rest = id.strip_prefix(first)?;
            (rest.is_empty() || rest.starts_with('-')).then(|| id.to_string())
        })
        .collect()
}

/// 新しい退避を置く識別子
fn free_slot(slots: &[PendingSlot], remote: &RemoteRef, order: u64) -> String {
    let first = pending_id(&remote.host, &remote.path);
    if slots.iter().any(|slot| slot.id == first) {
        format!("{first}-{order:016x}")
    } else {
        first
    }
}

/// 押し出せなかった保存を退避する（いま写した中身・いまの基準として）。
///
/// 製品の保存は [`PushTicket::save`] が自分で退避するので、これは呼ばない（退避そのものを作るテストの口）
pub fn record_pending(
    host: &str,
    path: &str,
    bytes: &[u8],
    error: &RemoteError,
) -> std::io::Result<()> {
    let base = read_baseline(host, path).map(|b| ContentMark::of(&b));
    stash_pending(
        &RemoteRef::new(host, path),
        bytes,
        error,
        &Expected::only(base),
        capture_order(),
    )
}

/// 押し出せなかった保存を退避する。**ここが「無言で消えない」の実体**。
///
/// 同じ本文から出た退避（`lineage` が引き継いでいる中身）は、後から写した中身が置き換える。**もっと新しい中身が
/// もう退避されていれば置き換えない**（番を待つのを諦めた新しい保存の後で、前の札の古い保存が失敗する順番がある。
/// #3191）。別の本文から出た退避には触らず、隣に並べる（#3198）
fn stash_pending(
    remote: &RemoteRef,
    bytes: &[u8],
    error: &RemoteError,
    lineage: &Expected,
    order: u64,
) -> std::io::Result<()> {
    let Some(dir) = pending_dir() else {
        return Err(std::io::Error::other("data_dir を解決できない"));
    };
    std::fs::create_dir_all(&dir)?;
    let legacy = issue3191_legacy();
    let mark = ContentMark::of(bytes);
    let mut carried = lineage.own.clone();
    // 別のペインがこの中身を読み直して続きを保存していれば、そちらの新しい中身も同じ本文の続き
    let on_copy = basis::on_copy(remote);
    if on_copy.carries(&mark) {
        carried.extend(on_copy.expected().own);
    }
    carried.push(mark);
    let _files = pending_files();
    let slots = pending_slots(&dir, remote);
    let mine: Vec<&PendingSlot> = slots
        .iter()
        .filter(|slot| slot.is_carried_by(&dir, &carried))
        .collect();
    if !legacy
        && mine
            .iter()
            .any(|slot| is_newer_than_save(slot.order, order))
    {
        return Ok(());
    }
    let id = match mine.first() {
        Some(slot) => slot.id.clone(),
        None => free_slot(&slots, remote, order),
    };
    let attempts = read_pending(&dir, &id).map(|p| p.attempts).unwrap_or(0) + 1;
    write_slot(
        &dir,
        &id,
        bytes,
        &PendingWrite {
            id: String::new(),
            host: remote.host.clone(),
            path: remote.path.clone(),
            kind: error.kind.as_str().to_string(),
            error: format!("{} / {}", error.summary(), error.next_step()),
            at: unix_secs(),
            attempts,
            size: bytes.len() as u64,
            base: lineage.base.clone().filter(|_| !legacy),
            order: (!legacy).then_some(order),
        },
    )?;
    // 引き継いだ中身の退避がほかにもあれば、いま書いた 1 件に含まれている
    for slot in mine.iter().skip(1) {
        remove_pending(&dir, &slot.id);
    }
    Ok(())
}

/// 退避 1 件を書く。本文 → 記録の順に置き換える: 間で落ちても「新しい本文 + 前の記録」で、前の記録の印は
/// 新しい本文の元より古いので、送り直しは競合の側へ倒れる
fn write_slot(dir: &Path, id: &str, bytes: &[u8], entry: &PendingWrite) -> std::io::Result<()> {
    crate::platform::fs_meta::save_replacing(&dir.join(format!("{id}.body")), bytes)?;
    write_pending(dir, id, entry)
}

fn write_pending(dir: &Path, id: &str, entry: &PendingWrite) -> std::io::Result<()> {
    let json = serde_json::to_vec_pretty(entry).map_err(std::io::Error::other)?;
    crate::platform::fs_meta::save_replacing(&dir.join(format!("{id}.json")), &json)
}

/// 送り直しの失敗を記録する（理由・時刻・試行回数だけを進める。本文・元にした中身の印・順番は変えない）。
/// 送っている間に別の中身へ置き換わっていたら触らない
fn note_pending_failure(remote: &RemoteRef, id: &str, error: &RemoteError, order: u64) {
    let Some(dir) = pending_dir() else { return };
    let _files = pending_files();
    if pending_order(&dir, id) != Some(order) {
        return;
    }
    let Some(mut entry) = read_pending(&dir, id) else {
        return;
    };
    entry.kind = error.kind.as_str().to_string();
    entry.error = format!("{} / {}", error.summary(), error.next_step());
    entry.at = unix_secs();
    entry.attempts += 1;
    if let Err(e) = write_pending(&dir, id, &entry) {
        tracing::warn!("退避の理由を更新できない {}: {e}", remote.label());
    }
}

/// このファイルの退避を全部捨てる（修正前の送り直しとテストの後片付け）
pub fn clear_pending(host: &str, path: &str) {
    let Some(dir) = pending_dir() else { return };
    let _files = pending_files();
    for id in pending_ids(&dir, &pending_id(host, path)) {
        remove_pending(&dir, &id);
    }
}

fn remove_pending(dir: &Path, id: &str) {
    let _ = std::fs::remove_file(dir.join(format!("{id}.json")));
    let _ = std::fs::remove_file(dir.join(format!("{id}.body")));
}

/// 中身（`mark`）が SSH 先へ書けたので、**その中身が引き継いでいる、それより前に送れなかった退避**を消す
/// （#3191。後始末はここ 1 か所）。`carried` = 同じ本文が前に保存した中身。
///
/// 残すと、次に接続が戻ったとき自動の送り直しが古い中身を送る。引き継いでいない退避は残す: 前の起動で送れなかった
/// 保存があるファイルを SSH 先の版から開いて編集した回に、書けた中身は送れなかった保存を含んでいない（#3198）。
/// `order`（書けた中身を写した順番）より新しい退避も残す: 番を待つのを諦めた新しい保存の退避を、前の札の
/// 古い保存の成功が消さない
fn settle_pending_after_save(
    remote: &RemoteRef,
    mark: &ContentMark,
    carried: &[ContentMark],
    order: u64,
) {
    if issue3191_legacy() {
        return;
    }
    let Some(dir) = pending_dir() else { return };
    let mut carried = carried.to_vec();
    carried.push(mark.clone());
    let _files = pending_files();
    for slot in pending_slots(&dir, remote) {
        if !is_newer_than_save(slot.order, order) && slot.is_carried_by(&dir, &carried) {
            remove_pending(&dir, &slot.id);
        }
    }
}

/// 退避の中身を写した順番。順番を持たない退避（#3191 より前の版・読めない記録）は本文の更新時刻で代え、
/// 本文が無ければ（記録だけが残った）いちばん古い扱い。退避が無ければ None
fn pending_order(dir: &Path, id: &str) -> Option<u64> {
    if let Some(order) = read_pending(dir, id).and_then(|p| p.order) {
        return Some(order);
    }
    match std::fs::metadata(dir.join(format!("{id}.body"))).and_then(|m| m.modified()) {
        Ok(at) => Some(unix_nanos(at)),
        Err(_) => dir.join(format!("{id}.json")).exists().then_some(0),
    }
}

/// 退避（`kept`）が、`saved` に写した保存より新しいか。
/// いまより先の順番は時計が戻った跡（前に動いていた tako が書いた）なので、新しいとは読まない
fn is_newer_than_save(kept: u64, saved: u64) -> bool {
    kept > saved && kept <= capture_order()
}

/// 退避 1 件（`id`）の記録・本文・順番（本文が無ければ None）
fn load_pending(remote: &RemoteRef, id: &str) -> Option<(PendingWrite, Vec<u8>, u64)> {
    let dir = pending_dir()?;
    let _files = pending_files();
    let bytes = std::fs::read(dir.join(format!("{id}.body"))).ok()?;
    let order = pending_order(&dir, id)?;
    let entry = read_pending(&dir, id).unwrap_or_else(|| PendingWrite {
        id: id.to_string(),
        host: remote.host.clone(),
        path: remote.path.clone(),
        kind: RemoteErrorKind::Other.as_str().to_string(),
        error: String::new(),
        at: 0,
        attempts: 0,
        size: bytes.len() as u64,
        base: None,
        order: None,
    });
    Some((entry, bytes, order))
}

/// 退避の一覧（新しいものが先）。**読めない断片は落とさず error として出す**
pub fn list_pending() -> Vec<PendingWrite> {
    let Some(dir) = pending_dir() else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out: Vec<PendingWrite> = Vec::new();
    let _files = pending_files();
    for e in entries.flatten() {
        let p = e.path();
        if p.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        let Some(id) = p.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        match read_pending(&dir, id) {
            Some(entry) => out.push(entry),
            None => out.push(PendingWrite {
                id: id.to_string(),
                host: String::new(),
                path: p.display().to_string(),
                kind: RemoteErrorKind::Other.as_str().to_string(),
                error: "退避の記録を読めない（内容は隣の .body に残っている）".into(),
                at: 0,
                attempts: 0,
                size: 0,
                base: None,
                order: None,
            }),
        }
    }
    out.sort_by(|a, b| {
        (b.at.cmp(&a.at))
            .then_with(|| a.path.cmp(&b.path))
            .then_with(|| b.order.cmp(&a.order))
    });
    out
}

/// この位置に押し出せていない保存が残っているか（応答へ載せる安価な確認）
pub fn has_pending(host: &str, path: &str) -> bool {
    let first = pending_id(host, path);
    pending_dir().is_some_and(|dir| {
        dir.join(format!("{first}.body")).exists()
            || pending_ids(&dir, &first)
                .iter()
                .any(|id| dir.join(format!("{id}.body")).exists())
    })
}

/// 退避された内容（2 件以上あれば、いちばん後に写したもの）
pub fn pending_body(host: &str, path: &str) -> Option<Vec<u8>> {
    let dir = pending_dir()?;
    let _files = pending_files();
    pending_slots(&dir, &RemoteRef::new(host, path))
        .iter()
        .find_map(|slot| std::fs::read(dir.join(format!("{}.body", slot.id))).ok())
}

fn read_pending(dir: &Path, id: &str) -> Option<PendingWrite> {
    let text = std::fs::read_to_string(dir.join(format!("{id}.json"))).ok()?;
    let mut entry: PendingWrite = serde_json::from_str(&text).ok()?;
    entry.id = id.to_string();
    Some(entry)
}

/// 1 つのファイルの退避を押し出す（人が画面で頼んだ再試行）。書いた結果と、書いた中身を返す。
///
/// 2 件以上あれば [`push_all_pending`] と同じ順で全部送ってみる。1 件でも書けたら `Ok`（残りは
/// [`SaveReport::unsent_left`]）
pub fn push_pending(
    host: &str,
    path: &str,
    force: bool,
) -> Result<(SaveReport, Vec<u8>), RemoteError> {
    let mut sent = Vec::new();
    let mut report = send_by_hand(Some(host), Some(path), force, &mut |_, body| sent = body);
    // 送れたものが 2 件以上なら、最後のものが SSH 先に載っている
    if let Some((_, saved)) = report.sent.pop() {
        return Ok((saved, sent));
    }
    let refused = report.kept.into_iter().find_map(|kept| kept.error);
    Err(refused.unwrap_or_else(|| no_pending(host, path)))
}

/// 退避を押し出す（人・AI が頼んだ再試行 = `tako remote-folder push`・スマホの「送り直す」）。
/// `host` / `path` を省くと全件。押し出せたら退避を捨てる。
///
/// 比べる相手は退避が持つ**元にした中身**で、同じファイルの保存と同じ札の順に走る（#3191）。同じファイルに 2 件
/// 以上あれば新しいものから送り、`force` が効くのは 1 件だけにする（全部に効かせると、後から送ったほうが、いま送った
/// ものを黙って消す。#3198）
pub fn push_all_pending(host: Option<&str>, path: Option<&str>, force: bool) -> ResendReport {
    send_by_hand(host, path, force, &mut |_, _| {})
}

fn send_by_hand(
    host: Option<&str>,
    path: Option<&str>,
    force: bool,
    on_sent: &mut dyn FnMut(&RemoteRef, Vec<u8>),
) -> ResendReport {
    let mut report = ResendReport::default();
    let mut tried: std::collections::HashSet<RemoteRef> = Default::default();
    for entry in pending_newest_first(|e| {
        host.is_none_or(|h| e.host == h) && path.is_none_or(|p| e.path == p)
    }) {
        let remote = RemoteRef::new(entry.host.clone(), entry.path.clone());
        let force = force && tried.insert(remote.clone());
        let result = if issue3191_legacy() {
            push_pending_before_3191(&entry.host, &entry.path, force)
        } else {
            send_pending(&remote, &entry.id, PushBy::Hand { force })
        };
        report.take(remote, &entry, result, on_sent);
    }
    report.finish()
}

/// 当てはまる退避を、写した順で新しいものから
fn pending_newest_first(pick: impl Fn(&PendingWrite) -> bool) -> Vec<PendingWrite> {
    let mut entries: Vec<PendingWrite> = list_pending()
        .into_iter()
        // 記録を読めない断片は、どのファイルのものか分からないので送らない
        .filter(|e| !e.host.is_empty() && pick(e))
        .collect();
    let dir = pending_dir().unwrap_or_default();
    entries.sort_by_key(|e| std::cmp::Reverse(pending_order(&dir, &e.id)));
    entries
}

/// 送り直した退避の中身を、手元の写しにも書く（#3200。送れた直後に呼ぶ）。
///
/// 前の起動の退避が残るファイルの写しは **SSH 先の前の版**で、送れなかった編集は退避にしか無い。写しを放っておくと
/// 画面に古い版が残り、そこから編集して保存すると競合になる
pub fn refresh_copy_after_push(remote: &RemoteRef, sent: &[u8]) -> std::io::Result<()> {
    let Some(dir) = cache_dir() else {
        return Err(std::io::Error::other("data_dir を解決できない"));
    };
    let _files = copy_files();
    adopt_remote_version(remote, sent, || {
        std::fs::write(local_cache_path(&dir, &remote.host, &remote.path), sent)
    })
}

fn no_pending(host: &str, path: &str) -> RemoteError {
    RemoteError::new(
        RemoteErrorKind::NotFound,
        format!("{host}:{path}"),
        "退避された内容が無い（すでに押し出したか、退避を捨てた）",
    )
}

/// 修正前の送り直し（A/B の `TAKO_3191_LEGACY=1`）: いまの基準と比べ、札を取らない
fn push_pending_before_3191(host: &str, path: &str, force: bool) -> Result<Pushed, RemoteError> {
    let bytes = pending_body(host, path).ok_or_else(|| no_pending(host, path))?;
    let remote = RemoteRef::new(host, path);
    let base = read_baseline(host, path).map(|b| ContentMark::of(&b));
    match save_file_against(
        &remote,
        &bytes,
        force,
        &Expected::only(base),
        capture_order(),
    ) {
        Ok(report) => {
            clear_pending(host, path);
            Ok(Pushed::Sent(report, bytes))
        }
        Err(e) => {
            let _ = record_pending(host, path, &bytes, &e);
            Err(e)
        }
    }
}

/// 送り直しで送れずに残った 1 件（#3191）
#[derive(Debug, Clone)]
pub struct KeptPending {
    pub remote: RemoteRef,
    /// 退避の中身の印（どのペインの保存だったかを見分ける。読めなければ `None`）
    pub mark: Option<ContentMark>,
    /// 送れなかった理由。`None` = 人が決める退避なので、送ろうとしていない
    /// （[`PendingWrite::resends_on_reconnect`]）
    pub error: Option<RemoteError>,
    /// 前に記録した理由と違うか（切断で退避したものが、送ってみたら競合だった等）。
    /// 同じ理由で残り続けているものを、接続が戻るたびに強く知らせ直さないため
    pub news: bool,
}

/// 退避を送り直した結果（接続が戻った自動の送り直し・手の `push`。#3191）
#[derive(Debug, Clone, Default)]
pub struct ResendReport {
    pub sent: Vec<(RemoteRef, SaveReport)>,
    pub kept: Vec<KeptPending>,
}

impl ResendReport {
    /// 全部を試し終えた時点で、退避が残っているかを付け直す（同じファイルの残りが後から送れた回）
    fn finish(mut self) -> Self {
        for (remote, saved) in &mut self.sent {
            saved.unsent_left = has_pending(&remote.host, &remote.path);
        }
        self
    }

    fn take(
        &mut self,
        remote: RemoteRef,
        entry: &PendingWrite,
        result: Result<Pushed, RemoteError>,
        on_sent: &mut dyn FnMut(&RemoteRef, Vec<u8>),
    ) {
        match result {
            Ok(Pushed::Sent(saved, body)) => {
                on_sent(&remote, body);
                self.sent.push((remote, saved));
            }
            Ok(Pushed::Gone) => {}
            Ok(Pushed::LeftToHand(mark)) => self.kept.push(KeptPending {
                remote,
                mark: Some(mark),
                error: None,
                news: false,
            }),
            Err(error) => self.kept.push(KeptPending {
                mark: load_pending(&remote, &entry.id).map(|(_, body, _)| ContentMark::of(&body)),
                remote,
                news: entry.kind != error.kind.as_str(),
                error: Some(error),
            }),
        }
    }
}

/// 接続が戻ったホストの退避を、自動で送り直す（#1040 / #3191。**UI スレッドで呼ばない**）。
///
/// 送るのは、元にした中身から SSH 先が変わっていないものだけ。変わっていれば `conflict` として残す。
/// いちど競合になった退避と、元にした中身を持たない退避は触らずに残す。どれも [`list_pending`] と
/// `push` で人が扱える
pub fn resend_pending(host: &str) -> ResendReport {
    let mut report = ResendReport::default();
    for entry in pending_newest_first(|e| e.host == host) {
        let remote = RemoteRef::new(entry.host.clone(), entry.path.clone());
        let result = if issue3191_legacy() {
            push_pending_before_3191(&entry.host, &entry.path, false)
        } else {
            send_pending(&remote, &entry.id, PushBy::Reconnect)
        };
        report.take(remote, &entry, result, &mut |_, _| {});
    }
    report.finish()
}

fn unix_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn unix_nanos(at: std::time::SystemTime) -> u64 {
    at.duration_since(std::time::UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// キャッシュに落ちたファイルか（プレビューの編集を止める判定に使う）
pub fn is_cached_remote(path: &Path) -> bool {
    match cache_dir() {
        Some(dir) => path.starts_with(dir),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- #2980: ssh / sftp の実体の覚え（純粋な判定。時計・在るかの確かめ・探索を差し替える） ----

    use crate::platform::exe::BoundedFind;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const SSH_PATH: &str = "/opt/fake/bin/ssh";

    fn found(path: Option<&str>) -> BoundedFind {
        BoundedFind {
            path: path.map(str::to_string),
            timeout: None,
        }
    }

    fn timed_out() -> BoundedFind {
        BoundedFind {
            path: None,
            timeout: Some(crate::probe::TimeoutNotice {
                label: "sh -l -c command -v ssh".to_string(),
                waited_secs: 5,
            }),
        }
    }

    /// 探索の回数を数えながら `answer` を返す探索
    fn counting<'a>(
        calls: &'a AtomicUsize,
        answer: impl Fn() -> BoundedFind + 'a,
    ) -> impl FnOnce() -> BoundedFind + 'a {
        move || {
            calls.fetch_add(1, Ordering::SeqCst);
            answer()
        }
    }

    #[test]
    fn issue2980_見つかったパスは実行できる限り引き直さない() {
        let memo = Mutex::new(None);
        let calls = AtomicUsize::new(0);
        let t0 = Instant::now();
        let valid = |_: &str| true;
        assert_eq!(
            memoized_bin(&memo, t0, valid, counting(&calls, || found(Some(SSH_PATH)))),
            Some(SSH_PATH.to_string())
        );
        // 2 秒 tick を 299 回（≒ 10 分の手前まで）呼んでも引かない
        for tick in 1..300u64 {
            let now = t0 + Duration::from_secs(tick * 2);
            assert_eq!(
                memoized_bin(
                    &memo,
                    now,
                    valid,
                    counting(&calls, || found(Some(SSH_PATH)))
                ),
                Some(SSH_PATH.to_string())
            );
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1, "引いたのは最初の 1 回だけ");
        // BIN_HIT_TTL を過ぎたら引き直す（ログインシェルの PATH の変化を拾う）
        let later = t0 + BIN_HIT_TTL;
        assert_eq!(
            memoized_bin(
                &memo,
                later,
                valid,
                counting(&calls, || found(Some("/usr/bin/ssh")))
            ),
            Some("/usr/bin/ssh".to_string()),
            "引き直した答えへ替わる"
        );
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn issue2980_覚えたパスが消えたらその場で引き直す() {
        let memo = Mutex::new(None);
        let calls = AtomicUsize::new(0);
        let t0 = Instant::now();
        memoized_bin(
            &memo,
            t0,
            |_| true,
            counting(&calls, || found(Some(SSH_PATH))),
        );
        // ssh を消した（stat が通らない）→ 次の呼び出しで引き直す。消えたままなら「見つからない」
        let gone = |p: &str| p != SSH_PATH;
        let now = t0 + Duration::from_secs(2);
        assert_eq!(
            memoized_bin(&memo, now, gone, counting(&calls, || found(None))),
            None
        );
        assert_eq!(
            calls.load(Ordering::SeqCst),
            2,
            "消えたのでその場で引き直した"
        );
    }

    #[test]
    fn issue2980_見つからない答えは_miss_ttl_だけ覚えて入れ直しを拾う() {
        let memo = Mutex::new(None);
        let calls = AtomicUsize::new(0);
        let t0 = Instant::now();
        let valid = |_: &str| true;
        assert_eq!(
            memoized_bin(&memo, t0, valid, counting(&calls, || found(None))),
            None
        );
        // BIN_MISS_TTL の内は引かない（2 秒 tick ごとにログインシェルを起こさない）
        let mut tick = 1u64;
        while Duration::from_secs(tick * 2) < BIN_MISS_TTL {
            let now = t0 + Duration::from_secs(tick * 2);
            assert_eq!(
                memoized_bin(
                    &memo,
                    now,
                    valid,
                    counting(&calls, || found(Some(SSH_PATH)))
                ),
                None
            );
            tick += 1;
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        // 過ぎたら引き直し、入れ直した ssh を拾う
        assert_eq!(
            memoized_bin(
                &memo,
                t0 + BIN_MISS_TTL,
                valid,
                counting(&calls, || found(Some(SSH_PATH)))
            ),
            Some(SSH_PATH.to_string())
        );
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn issue2980_打ち切りは覚えず次の呼び手が引き直す() {
        let memo = Mutex::new(None);
        let calls = AtomicUsize::new(0);
        let t0 = Instant::now();
        let valid = |_: &str| true;
        assert_eq!(
            memoized_bin(&memo, t0, valid, counting(&calls, timed_out)),
            None
        );
        // 覚えていないので、次の呼び出しは引き直す（修正前と同じ）
        assert_eq!(
            memoized_bin(
                &memo,
                t0 + Duration::from_secs(2),
                valid,
                counting(&calls, || found(Some(SSH_PATH)))
            ),
            Some(SSH_PATH.to_string())
        );
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn issue2980_引き直しが打ち切られたら持っていたパスを使い続ける() {
        let memo = Mutex::new(None);
        let calls = AtomicUsize::new(0);
        let t0 = Instant::now();
        let valid = |_: &str| true;
        memoized_bin(&memo, t0, valid, counting(&calls, || found(Some(SSH_PATH))));
        // HIT_TTL を過ぎて引き直したが打ち切られた → 持っていた（まだ実行できる）パスを返す
        let t1 = t0 + BIN_HIT_TTL;
        assert_eq!(
            memoized_bin(&memo, t1, valid, counting(&calls, timed_out)),
            Some(SSH_PATH.to_string())
        );
        // 次に引き直すのは、そこから HIT_TTL の後（rc が固まっている間に毎回打ち切りを待たない）
        assert_eq!(
            memoized_bin(
                &memo,
                t1 + Duration::from_secs(2),
                valid,
                counting(&calls, timed_out)
            ),
            Some(SSH_PATH.to_string())
        );
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        // 持っていたパスも消えていれば「見つからない」（覚えは書き換えない = 次も引き直す）
        let gone = |p: &str| p != SSH_PATH;
        assert_eq!(
            memoized_bin(&memo, t1 + BIN_HIT_TTL, gone, counting(&calls, timed_out)),
            None
        );
        assert_eq!(calls.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn issue2980_同時に呼ばれてもログインシェルは1本だけ() {
        let memo = std::sync::Arc::new(Mutex::new(None));
        let calls = std::sync::Arc::new(AtomicUsize::new(0));
        let start = std::sync::Arc::new(std::sync::Barrier::new(8));
        let handles: Vec<_> = (0..8)
            .map(|_| {
                let (memo, calls, start) = (memo.clone(), calls.clone(), start.clone());
                std::thread::spawn(move || {
                    start.wait();
                    memoized_bin(
                        &memo,
                        Instant::now(),
                        |_| true,
                        || {
                            calls.fetch_add(1, Ordering::SeqCst);
                            // ログインシェルの代役（引いている間に他の呼び手が来る）
                            std::thread::sleep(Duration::from_millis(50));
                            found(Some(SSH_PATH))
                        },
                    )
                })
            })
            .collect();
        for h in handles {
            assert_eq!(h.join().expect("呼び手"), Some(SSH_PATH.to_string()));
        }
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "引いている間はロックを持つ"
        );
    }

    #[test]
    fn 引用符で包むと空白と_glob_が_literal_になる() {
        assert_eq!(quote_sftp_arg("/home/a b"), "\"/home/a b\"");
        assert_eq!(quote_sftp_arg("/tmp/*.rs"), "\"/tmp/*.rs\"");
        // 引用符とバックスラッシュだけ逃がす
        assert_eq!(quote_sftp_arg("/a\"b"), "\"/a\\\"b\"");
        assert_eq!(quote_sftp_arg("/a\\b"), "\"/a\\\\b\"");
    }

    #[test]
    fn パス操作() {
        assert_eq!(join_remote("/home/x", "a.rs"), "/home/x/a.rs");
        assert_eq!(join_remote("/", "a.rs"), "/a.rs");
        assert_eq!(parent_remote("/home/x/a"), Some("/home/x".into()));
        assert_eq!(parent_remote("/home"), Some("/".into()));
        assert_eq!(parent_remote("/"), None);
        assert_eq!(base_name("/home/x/a.rs"), "a.rs");
        assert_eq!(base_name("/"), "/");
        assert_eq!(base_name("/home/x/"), "x");
    }

    #[test]
    fn windows_のドライブパスはシェル用に先頭スラッシュを落とす() {
        // sftp-server が見せる形 → PowerShell が受け取れる形
        assert_eq!(shell_path("/C:/Users/user/dev"), "C:/Users/user/dev");
        assert_eq!(shell_path("/C:"), "C:");
        // POSIX パスは触らない
        assert_eq!(shell_path("/home/user"), "/home/user");
        // 1 文字ディレクトリを誤爆しない
        assert_eq!(shell_path("/C/Users"), "/C/Users");
    }

    /// 実測した Linux（OpenSSH sftp）の `ls -la` 出力
    const LINUX_LS: &str = "\
sftp> ls -la \"/home/user\"
drwxr-xr-x   11 user      user          4096 May 28 12:50 .
drwxr-xr-x    3 root     root         4096 Apr 29 09:58 ..
-rw-------    1 user      user          1673 May 27 10:42 .bash_history
-rw-r--r--    1 user      user           220 Jan  7  2022 .bash_logout
drwxrwxr-x    3 user      user          4096 May 20 09:39 .local
lrwxrwxrwx    1 root     root            7 Apr 25 16:48 link-to-bin
sftp> bye
";

    /// 実測した Windows（OpenSSH sftp-server）の `ls -la` 出力。
    /// owner / group が `-`、mode の権限部が `*`、**名前に空白**が入る
    const WINDOWS_LS: &str = "\
sftp> ls -la \"/C:/Users/user\"
drwx******    1 -        -               0 Aug  5  2025 AppData
drwx******    1 -        -               0 Aug  5  2025 Application Data
-rw-******    1 -        -        12845056 Aug 22 03:43 NTUSER.DAT
drwx******    1 -        -           49152 Aug 23 22:34 dev
";

    #[test]
    fn linux_の_ls_出力を解析する() {
        let entries = parse_ls_long(LINUX_LS, "/home/user");
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        // `.` `..` と `sftp>` エコーは落ちる。ディレクトリ・symlink が先
        assert_eq!(
            names,
            vec![".local", "link-to-bin", ".bash_history", ".bash_logout"]
        );
        let local = entries.iter().find(|e| e.name == ".local").unwrap();
        assert_eq!(local.kind, RemoteKind::Dir);
        assert_eq!(local.path, "/home/user/.local");
        let link = entries.iter().find(|e| e.name == "link-to-bin").unwrap();
        assert_eq!(link.kind, RemoteKind::Symlink);
        let hist = entries.iter().find(|e| e.name == ".bash_history").unwrap();
        assert_eq!(hist.kind, RemoteKind::File);
        assert_eq!(hist.size, 1673);
    }

    #[test]
    fn windows_の_ls_出力は名前の空白を落とさない() {
        let entries = parse_ls_long(WINDOWS_LS, "/C:/Users/user");
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["AppData", "Application Data", "dev", "NTUSER.DAT"]
        );
        let spaced = entries
            .iter()
            .find(|e| e.name == "Application Data")
            .unwrap();
        assert_eq!(spaced.kind, RemoteKind::Dir);
        assert_eq!(spaced.path, "/C:/Users/user/Application Data");
        let dat = entries.iter().find(|e| e.name == "NTUSER.DAT").unwrap();
        assert_eq!(dat.size, 12_845_056);
    }

    #[test]
    fn ls_をファイルに掛けるとフルパスが返るので末尾要素を名前にする() {
        // 実測: `ls -l /etc/hostname` → nlink が `?`、名前はフルパス
        let out = "sftp> ls -la \"/etc/hostname\"\n\
                   -rw-r--r--    ? 0        0              15 Apr 29 09:58 /etc/hostname\n";
        let entries = parse_ls_long(out, "");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "hostname");
        assert_eq!(entries[0].size, 15);
        assert_eq!(entries[0].kind, RemoteKind::File);
    }

    #[test]
    fn 診断行はエントリにしない() {
        let out = "sftp> ls -la \"/no/such\"\nCan't ls: \"/no/such\" not found\n";
        assert!(parse_ls_long(out, "/no/such").is_empty());
    }

    #[test]
    fn mode_に見えない行も名前として拾う() {
        // サーバー実装差で longname の形が違っても黙って捨てない
        let out = "sftp> ls -la \"/x\"\nweird-entry\n";
        let entries = parse_ls_long(out, "/x");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "weird-entry");
        assert_eq!(entries[0].kind, RemoteKind::Unknown);
    }

    #[test]
    fn 実測した失敗文言を分類する() {
        // すべて OpenSSH 10.2 の実出力（#919 の before 実測より）
        assert_eq!(
            classify_output(
                "ssh: Could not resolve hostname nope.invalid: nodename nor servname provided, or not known"
            ),
            RemoteErrorKind::HostUnresolved
        );
        assert_eq!(
            classify_output("ssh: connect to host 10.0.0.1 port 22: Operation timed out"),
            RemoteErrorKind::Timeout
        );
        assert_eq!(
            classify_output("ssh: connect to host localhost port 22: Connection refused"),
            RemoteErrorKind::Refused
        );
        assert_eq!(
            classify_output(
                "user@host: Permission denied (publickey,password,keyboard-interactive)."
            ),
            RemoteErrorKind::AuthFailed
        );
        assert_eq!(
            classify_output("Host key verification failed."),
            RemoteErrorKind::HostKeyMismatch
        );
        assert_eq!(
            classify_output("subsystem request failed on channel 0"),
            RemoteErrorKind::SftpUnavailable
        );
        assert_eq!(
            classify_output("Can't ls: \"/no/such\" not found"),
            RemoteErrorKind::NotFound
        );
        assert_eq!(
            classify_output("ssh: connect to host h port 22: No route to host"),
            RemoteErrorKind::Unreachable
        );
    }

    #[test]
    fn 認証失敗とパス権限を取り違えない() {
        // 括弧つきの方式リスト = 認証
        assert_eq!(
            classify_output("Permission denied (publickey)."),
            RemoteErrorKind::AuthFailed
        );
        // パス側の権限は PermissionDenied
        assert_eq!(
            classify_output("Couldn't stat remote file: Permission denied"),
            RemoteErrorKind::PermissionDenied
        );
    }

    #[test]
    fn 失敗の報告は常に理由と次の一手を持つ() {
        // 静かな失敗を型で禁じる: どの種別でも空にならない
        for kind in [
            RemoteErrorKind::ClientMissing,
            RemoteErrorKind::HostUnresolved,
            RemoteErrorKind::Unreachable,
            RemoteErrorKind::Refused,
            RemoteErrorKind::Timeout,
            RemoteErrorKind::AuthFailed,
            RemoteErrorKind::HostKeyMismatch,
            RemoteErrorKind::SftpUnavailable,
            RemoteErrorKind::NotFound,
            RemoteErrorKind::PermissionDenied,
            RemoteErrorKind::NotDirectory,
            RemoteErrorKind::TooLarge,
            RemoteErrorKind::Other,
        ] {
            for lang in [Lang::Ja, Lang::En] {
                let err = RemoteError::new(kind, "win:/tmp", "detail here");
                let report = err.report_in(lang);
                assert!(
                    report.lines().count() >= 3,
                    "{kind:?}/{lang:?} の報告が 3 行未満: {report}"
                );
                assert!(!kind.summary_note().text_in(lang).is_empty());
                assert!(!kind.next_step_note().text_in(lang).is_empty());
                assert!(report.contains("win:/tmp"));
                assert!(report.contains("detail here"));
                assert!(!kind.as_str().is_empty());
            }
        }
    }

    #[test]
    fn バッチ本文は必ず_bye_で終わる() {
        let script = batch_script(&["pwd".into(), "ls -la \"/x\"".into()]);
        assert_eq!(script, "pwd\nls -la \"/x\"\nbye\n");
    }

    #[test]
    fn バッチ出力をコマンド単位に切り分ける() {
        let out =
            "sftp> -ls -1 \"/a/\"\n/a/x\n/a/y\nsftp> -ls -1 \"/b/\"\nCan't ls: \"/b/\" not found\n";
        let sections = split_batch_sections(out);
        assert_eq!(sections.len(), 2);
        assert_eq!(sections[0].0, "-ls -1 \"/a/\"");
        assert!(probe_says_directory(&sections[0].1));
        assert!(!probe_says_directory(&sections[1].1));
    }

    #[test]
    fn 中身が空のディレクトリも開けると判定する() {
        assert!(probe_says_directory(""));
        assert!(probe_says_directory("sftp> -ls -1 \"/empty/\"\n"));
    }

    #[test]
    fn ssh_ペインの_argv_はツリーと同じ_controlpath_を通る() {
        // 追加認証なしの共有（#65 / #919 要件 6）はここが一致していることが前提。
        // **多重化が使えるプラットフォームの形**（= macOS。#1090 で明示化した）
        let argv = ssh_pane_argv_with("win", &["-t".to_string()], true);
        assert_eq!(argv.last().unwrap(), "win");
        let joined = argv.join(" ");
        assert!(joined.contains("ControlMaster=auto"), "{joined}");
        assert!(joined.contains("ControlPersist="), "{joined}");
        assert!(
            joined.contains(&format!("ConnectTimeout={CONNECT_TIMEOUT_SECS}")),
            "{joined}"
        );
        assert!(joined.contains("-t"), "{joined}");
        if let Some(cp) = control_path("win") {
            assert!(joined.contains(&cp.display().to_string()), "{joined}");
        }
        // 対話ペインは BatchMode を立てない（パスワードを聞けなくなる）
        assert!(!joined.contains("BatchMode"), "{joined}");
    }

    /// #1090: 多重化を持たないプラットフォーム（Windows）へは
    /// ControlMaster 系を **1 つも** 渡さない。渡すと接続が成立する前に
    /// `getsockname failed: Not a socket` で死ぬ（実測）
    #[test]
    fn 多重化が無いプラットフォームへは_controlmaster_を渡さない() {
        for batch in [false, true] {
            let opts = common_opts_with("win", batch, false).join(" ");
            assert!(!opts.contains("ControlMaster"), "{opts}");
            assert!(!opts.contains("ControlPath"), "{opts}");
            assert!(!opts.contains("ControlPersist"), "{opts}");
            // 待ち上限と keepalive は多重化とは無関係なので残る
            assert!(
                opts.contains(&format!("ConnectTimeout={CONNECT_TIMEOUT_SECS}")),
                "{opts}"
            );
            assert!(
                opts.contains(&format!("ServerAliveInterval={SERVER_ALIVE_INTERVAL_SECS}")),
                "{opts}"
            );
            assert_eq!(opts.contains("BatchMode=yes"), batch, "{opts}");
        }
        let argv = ssh_pane_argv_with("win", &["-t".to_string()], false).join(" ");
        assert!(!argv.contains("Control"), "{argv}");
        assert!(argv.contains("-t"), "{argv}");
    }

    /// #1090: **配線の検査**。実行時の `common_opts` / `ssh_pane_argv` が
    /// 宣言（`multiplexing(Platform::current())`）どおりの形を組むか。
    /// これが無いと「宣言は直したが呼び出し側が能力を見ていない」を取り逃がす。
    /// **macOS で走らせれば ControlMaster が渡ることの実行時確認**にもなる
    #[test]
    fn 実行時の_argv_は現在のプラットフォームの宣言に従う() {
        use crate::platform::ssh_client::multiplexing;
        use crate::platform::support::Platform;
        let expected = multiplexing(Platform::current());
        for batch in [false, true] {
            assert_eq!(
                common_opts("win", batch),
                common_opts_with("win", batch, expected),
                "platform={:?} batch={batch}",
                Platform::current()
            );
        }
        let extra = vec!["-t".to_string()];
        assert_eq!(
            ssh_pane_argv("win", &extra),
            ssh_pane_argv_with("win", &extra, expected)
        );
        assert_eq!(
            ssh_pane_argv("win", &extra)
                .join(" ")
                .contains("ControlMaster=auto"),
            expected
        );
    }

    /// 能力の宣言と実際に組む argv がずれていないこと（両プラットフォームぶん）
    #[test]
    fn 多重化の宣言と組む_argv_が一致する() {
        use crate::platform::ssh_client::multiplexing;
        use crate::platform::support::Platform;
        for platform in [Platform::MacOs, Platform::Windows] {
            let mux = multiplexing(platform);
            let opts = common_opts_with("win", true, mux).join(" ");
            assert_eq!(
                opts.contains("ControlMaster=auto"),
                mux,
                "{platform:?}: {opts}"
            );
        }
    }

    #[test]
    fn ssh_ペインのスクリプトは接続前にバナーを出し失敗時だけ残る() {
        use crate::platform::shell_dialect::ShellDialect;
        let argv = vec!["/usr/bin/ssh".to_string(), "win".to_string()];
        for lang in [Lang::Ja, Lang::En] {
            let posix = ssh_pane_script(
                ShellDialect::Posix,
                &argv,
                "win",
                None,
                lang,
                SshFailureRule::ClientFailure,
                &crate::shell_integration::Relaunch::default(),
            );
            // 接続前のバナー（旧実装は完全な空画面だった。#919 の実測）
            assert!(posix.contains("printf"), "{posix}");
            assert!(posix.contains("win"), "{posix}");
            // ssh 自身の失敗（255）だけ拾う = リモートの `exit 1` を誤報しない
            assert!(posix.contains(&format!("-eq {SSH_ERROR_EXIT}")), "{posix}");
            // #1040: 失敗しても閉じずローカルのログインシェルへ落ちる
            // （入力待ちで止めると、案内どおり Enter を打った人がタブごと失う）
            assert!(
                !posix.contains("read -r"),
                "閉じる案内が残っている: {posix}"
            );
            assert!(posix.contains("exec \"${SHELL:-/bin/sh}\" -l"), "{posix}");
            assert!(posix.contains(pane_failure_hint(lang)), "{posix}");
            // 切断の見分けに使うマーカー（`ssh_reconnect::detect_disconnect`）
            assert!(
                posix.contains(crate::ssh_progress::SCRIPT_FAILURE_MARK),
                "{posix}"
            );

            let ps = ssh_pane_script(
                ShellDialect::PowerShell,
                &argv,
                "win",
                None,
                lang,
                SshFailureRule::ClientFailure,
                &crate::shell_integration::Relaunch::default(),
            );
            assert!(ps.contains("Write-Host"), "{ps}");
            assert!(ps.contains("$LASTEXITCODE"), "{ps}");
            assert!(ps.contains(&format!("-eq {SSH_ERROR_EXIT}")), "{ps}");
            assert!(!ps.contains("ReadLine"), "閉じる案内が残っている: {ps}");
            // 走っている PowerShell 自身を対話で立て直す（実行ファイルの場所を仮定しない）
            assert!(ps.contains("Get-Process -Id $PID"), "{ps}");
            assert!(
                ps.contains(crate::ssh_progress::SCRIPT_FAILURE_MARK),
                "{ps}"
            );
            // 5.1 に無い `&&` は使わない（`default_shell()` が 5.1 へ落ちうる）
            assert!(!ps.contains("&&"), "{ps}");
        }
    }

    /// #1090: 「ssh 自身の失敗」の定義。**POSIX の定義域では従来と厳密に同値**
    #[test]
    fn posix_の条件は_is_client_failure_と同値() {
        // POSIX シェルの `$?` が取りうる全域
        for code in 0..=255 {
            assert_eq!(
                is_client_failure(code),
                code == SSH_ERROR_EXIT,
                "code={code}"
            );
        }
        // 定義域の外はクライアント側の異常（Windows の ssh.exe は -1 で落ちる）
        assert!(is_client_failure(-1));
        assert!(is_client_failure(256));
        assert!(is_client_failure(i32::MIN));
        // リモートのシェルが返しうる値は失敗と断定しない
        assert!(!is_client_failure(0));
        assert!(!is_client_failure(1));
        assert!(!is_client_failure(130)); // Ctrl+C
    }

    /// #1090: PowerShell 分岐は 255 以外の ssh 自身の失敗（`-1`）も拾う。
    /// **legacy へ戻すと拾わなくなる**（検出力）
    #[test]
    fn powershell_の失敗判定は_255_以外も拾う() {
        use crate::platform::shell_dialect::ShellDialect;
        let argv = vec!["ssh.exe".to_string(), "win".to_string()];
        let now = ssh_pane_script(
            ShellDialect::PowerShell,
            &argv,
            "win",
            None,
            Lang::Ja,
            SshFailureRule::ClientFailure,
            &crate::shell_integration::Relaunch::default(),
        );
        assert!(now.contains("$__tako_code -lt 0"), "{now}");
        assert!(now.contains("$__tako_code -gt 255"), "{now}");
        // 起動できず `$LASTEXITCODE` が付かなかった場合も失敗として扱う
        assert!(now.contains("$null -eq $__tako_code"), "{now}");
        // 文面には**実際の**終了コードが載る（255 決め打ちにしない）
        assert!(now.contains("+ $__tako_code +"), "{now}");
        assert!(
            now.contains(crate::ssh_progress::SCRIPT_FAILURE_MARK),
            "{now}"
        );

        let legacy = ssh_pane_script(
            ShellDialect::PowerShell,
            &argv,
            "win",
            None,
            Lang::Ja,
            SshFailureRule::ExitCode255,
            &crate::shell_integration::Relaunch::default(),
        );
        assert!(!legacy.contains("-lt 0"), "{legacy}");
        assert!(!legacy.contains("$null -eq"), "{legacy}");
        assert!(
            legacy.contains(&format!("-eq {SSH_ERROR_EXIT}")),
            "{legacy}"
        );
        // legacy は #1090 以前の文面のまま（255 決め打ち）
        assert!(legacy.contains("ssh exit 255"), "{legacy}");
    }

    /// #1090: POSIX 側は 1 バイトも変えない（macOS の挙動不変を固定する）
    #[test]
    fn posix_のスクリプトは規則を変えても同じ文字列() {
        use crate::platform::shell_dialect::ShellDialect;
        let argv = vec!["/usr/bin/ssh".to_string(), "win".to_string()];
        for lang in [Lang::Ja, Lang::En] {
            let a = ssh_pane_script(
                ShellDialect::Posix,
                &argv,
                "win",
                None,
                lang,
                SshFailureRule::ClientFailure,
                &crate::shell_integration::Relaunch::default(),
            );
            let b = ssh_pane_script(
                ShellDialect::Posix,
                &argv,
                "win",
                None,
                lang,
                SshFailureRule::ExitCode255,
                &crate::shell_integration::Relaunch::default(),
            );
            assert_eq!(a, b);
            assert!(a.contains(&format!("-eq {SSH_ERROR_EXIT}")), "{a}");
            assert!(a.contains("ssh exit 255"), "{a}");
        }
    }

    /// #1090: 多重化が無いプラットフォームでは生死を「判定できない」と言う
    #[test]
    fn liveness_は判定できないときに_unknown_を返す() {
        assert_eq!(Liveness::Live.as_bool(), Some(true));
        assert_eq!(Liveness::Dead.as_bool(), Some(false));
        // `null` として JSON へ出る = 「切断」と読まれない
        assert_eq!(Liveness::Unknown.as_bool(), None);
    }

    #[test]
    fn ssh_ペインのスクリプトは開くフォルダを見せる() {
        use crate::platform::shell_dialect::ShellDialect;
        let argv = vec!["ssh".to_string(), "win".to_string()];
        let with = ssh_pane_script(
            ShellDialect::Posix,
            &argv,
            "win",
            Some("/srv/app"),
            Lang::Ja,
            SshFailureRule::ClientFailure,
            &crate::shell_integration::Relaunch::default(),
        );
        assert!(with.contains("/srv/app"), "{with}");
        let without = ssh_pane_script(
            ShellDialect::Posix,
            &argv,
            "win",
            None,
            Lang::Ja,
            SshFailureRule::ClientFailure,
            &crate::shell_integration::Relaunch::default(),
        );
        assert!(!without.contains("/srv/app"), "{without}");
    }

    #[test]
    fn ssh_ペインのスクリプトは引数を引用する() {
        use crate::platform::shell_dialect::ShellDialect;
        // 空白入りのパス（macOS の既定 data_dir 由来の ControlPath）が語割れしない
        let argv = vec![
            "/usr/bin/ssh".to_string(),
            "-o".to_string(),
            "ControlPath=\"/a b/c.sock\"".to_string(),
            "win".to_string(),
        ];
        let posix = ssh_pane_script(
            ShellDialect::Posix,
            &argv,
            "win",
            None,
            Lang::Ja,
            SshFailureRule::ClientFailure,
            &crate::shell_integration::Relaunch::default(),
        );
        // 単引用符で 1 語に括られている（`/a b/c.sock` が 2 語へ割れない）
        assert!(posix.contains("'-o'") || posix.contains("-o"), "{posix}");
        assert!(posix.contains("'ControlPath=\"/a b/c.sock\"'"), "{posix}");
    }

    /// #2594 の検査に使う「当て直す組」。値に空白と単引用符を混ぜる（macOS の既定 data dir と
    /// `PROMPT_COMMAND` の実物の形）
    fn relaunch_2594() -> crate::shell_integration::Relaunch {
        crate::shell_integration::Relaunch {
            env: vec![
                ("ZDOTDIR".into(), "/a b/shell-integration/zsh".into()),
                (
                    "PROMPT_COMMAND".into(),
                    "source '/a b/shell-integration/tako.bash'".into(),
                ),
                ("XDG_DATA_DIRS".into(), "/a b/fish-data:/usr/share".into()),
                // 名前として通らない組は落とす（1 行ごと壊さない）
                ("BAD NAME".into(), "x".into()),
            ],
            powershell_args: vec![
                "-NoExit".into(),
                "-EncodedCommand".into(),
                "QQBCAEMA".into(),
            ],
        }
    }

    /// #2594: 戻る直前（失敗の枝の中・`exec` の直前）に統合の env を当て直す。
    /// 空の組との差はその 1 行だけ = 空なら #2594 前と同じ文字列
    #[test]
    fn 戻りのシェルへ統合を当て直すのは失敗の枝の_exec_の直前だけ() {
        use crate::platform::shell_dialect::ShellDialect;
        let argv = vec!["/usr/bin/ssh".to_string(), "win".to_string()];
        for lang in [Lang::Ja, Lang::En] {
            let script = |relaunch: &crate::shell_integration::Relaunch| {
                ssh_pane_script(
                    ShellDialect::Posix,
                    &argv,
                    "win",
                    Some("/srv/app"),
                    lang,
                    SshFailureRule::ClientFailure,
                    relaunch,
                )
            };
            let legacy = script(&crate::shell_integration::Relaunch::default());
            let now = script(&relaunch_2594());
            assert!(!legacy.contains("export "), "{legacy}");
            let export = "export ZDOTDIR='/a b/shell-integration/zsh' \
                          PROMPT_COMMAND='source '\\''/a b/shell-integration/tako.bash'\\''' \
                          XDG_DATA_DIRS='/a b/fish-data:/usr/share';\n                 ";
            assert!(now.contains(export), "{now}");
            assert!(!now.contains("BAD NAME"), "{now}");
            // 差は export の 1 行だけ（空なら #2594 前と 1 バイトも変わらない）
            assert_eq!(now.replacen(export, "", 1), legacy);
            // 置き場所: 失敗の枝の中で、戻りの `exec` の直前（接続中の ssh には何も足さない）
            let at = now.find("export ").unwrap();
            assert!(
                now.find(&format!("-eq {SSH_ERROR_EXIT} ]; then")).unwrap() < at,
                "{now}"
            );
            assert_eq!(
                now.find("exec \"${SHELL:-/bin/sh}\" -l").unwrap(),
                at + export.len(),
                "{now}"
            );

            let ps_script = |relaunch: &crate::shell_integration::Relaunch| {
                ssh_pane_script(
                    ShellDialect::PowerShell,
                    &argv,
                    "win",
                    None,
                    lang,
                    SshFailureRule::ClientFailure,
                    relaunch,
                )
            };
            let ps_legacy = ps_script(&crate::shell_integration::Relaunch::default());
            let ps_now = ps_script(&relaunch_2594());
            let args = " '-NoExit' '-EncodedCommand' 'QQBCAEMA'";
            assert!(
                ps_now.contains(&format!("& (Get-Process -Id $PID).Path -NoLogo{args};")),
                "{ps_now}"
            );
            assert_eq!(ps_now.replacen(args, "", 1), ps_legacy);
            assert!(
                ps_legacy.contains("& (Get-Process -Id $PID).Path -NoLogo;"),
                "{ps_legacy}"
            );
        }
    }

    /// #2594: 実際に `/bin/sh` で走らせて、戻りのシェルが当て直した組を**そのまま**受け取る
    /// （空白・単引用符の引用が崩れない）。ssh の代わりに exit 255 で落ちるコマンド、
    /// 戻りのシェルの代わりに env を印字して終わる偽物を使う
    #[cfg(unix)]
    #[test]
    fn 戻りのシェルは当て直した組をそのまま受け取る() {
        use crate::platform::shell_dialect::ShellDialect;
        use std::os::unix::fs::PermissionsExt;
        let scratch = crate::test_residue::ScratchDir::new("ssh-relaunch-2594");
        let fake_shell = scratch.path().join("fake-shell");
        std::fs::write(
            &fake_shell,
            "#!/bin/sh\n\
             printf 'ZDOTDIR=%s\\n' \"${ZDOTDIR-<unset>}\"\n\
             printf 'PROMPT_COMMAND=%s\\n' \"${PROMPT_COMMAND-<unset>}\"\n\
             printf 'XDG_DATA_DIRS=%s\\n' \"${XDG_DATA_DIRS-<unset>}\"\n\
             printf 'ARGS=%s\\n' \"$*\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&fake_shell, std::fs::Permissions::from_mode(0o755)).unwrap();
        let argv = vec!["/bin/sh".to_string(), "-c".to_string(), "exit 255".into()];
        let run = |relaunch: &crate::shell_integration::Relaunch| {
            let script = ssh_pane_script(
                ShellDialect::Posix,
                &argv,
                "win",
                None,
                Lang::En,
                SshFailureRule::ClientFailure,
                relaunch,
            );
            let mut cmd = std::process::Command::new("/bin/sh");
            cmd.arg("-c")
                .arg(&script)
                .env("SHELL", &fake_shell)
                .env_remove("ZDOTDIR")
                .env_remove("PROMPT_COMMAND")
                .env_remove("XDG_DATA_DIRS")
                .stdin(std::process::Stdio::null());
            // 子プロセスの起動は境界 B14 を通す（`#[cfg(unix)]` だが番犬 platform_parity の約束に揃える）
            crate::platform::process::no_console_window(&mut cmd);
            let out = cmd.output().expect("/bin/sh を起こせる");
            String::from_utf8_lossy(&out.stdout).into_owned()
        };
        let now = run(&relaunch_2594());
        assert!(
            now.contains("ZDOTDIR=/a b/shell-integration/zsh\n"),
            "{now}"
        );
        assert!(
            now.contains("PROMPT_COMMAND=source '/a b/shell-integration/tako.bash'\n"),
            "{now}"
        );
        assert!(
            now.contains("XDG_DATA_DIRS=/a b/fish-data:/usr/share\n"),
            "{now}"
        );
        // ログインシェルとして起こす形（`-l`）は変えない
        assert!(now.contains("ARGS=-l\n"), "{now}");
        // 空の組（= #2594 前）は何も当て直さない = 戻りのシェルに統合の env が届かない
        let legacy = run(&crate::shell_integration::Relaunch::default());
        assert!(legacy.contains("ZDOTDIR=<unset>\n"), "{legacy}");
        assert!(legacy.contains("ARGS=-l\n"), "{legacy}");
    }

    /// 実行中の `$TMPDIR` で決まる答え。**`$TMPDIR` の深さに依らず**、OpenSSH の一時の接尾辞を
    /// 足しても `sun_path` に収まる（#2855。一巡の番犬の子 = 深い `$TMPDIR` でも走る）
    #[test]
    fn ホストごとに_controlpath_が分かれる() {
        let limit = control_path_limit_here();
        let a = control_path("alpha").expect("`/tmp` か `$TMPDIR` には置ける");
        let b = control_path("beta").expect("`/tmp` か `$TMPDIR` には置ける");
        assert_ne!(a, b);
        for p in [&a, &b] {
            let bytes = crate::platform::unix_socket::path_bytes(p);
            assert!(
                bytes <= limit,
                "ControlPath が {bytes} バイトで上限 {limit} を超える（$TMPDIR {} バイト）: {}",
                crate::platform::unix_socket::path_bytes(&std::env::temp_dir()),
                p.display()
            );
        }
        assert_eq!(short_hash("alpha").len(), 16);
    }

    /// macOS の上限（`sun_path` 104 − 終端 1 − OpenSSH の一時の接尾辞 17）
    const MAC_LIMIT: usize =
        crate::platform::unix_socket::SUN_PATH_BSD - 1 - OPENSSH_MUX_TEMP_SUFFIX;

    fn usable(_: &Path) -> bool {
        true
    }

    fn unusable(_: &Path) -> bool {
        false
    }

    /// 長さ `bytes` の `$TMPDIR` 相当（存在しなくてよい = 純関数へ渡すだけ）
    fn tmp_of(bytes: usize) -> PathBuf {
        PathBuf::from(format!("/{}", "d".repeat(bytes - 1)))
    }

    #[test]
    fn controlpath_の上限は_openssh_の一時の接尾辞のぶんを残す() {
        // master は `<ControlPath>.<16 文字>` へ bind してから link する（mux.c の muxserver_listen）
        assert_eq!(OPENSSH_MUX_TEMP_SUFFIX, ".".len() + 16);
        assert_eq!(MAC_LIMIT, 86);
        assert_eq!(
            control_path_limit() + OPENSSH_MUX_TEMP_SUFFIX,
            crate::platform::unix_socket::max_path_bytes()
        );
        // 第一候補は上限ちょうどまで使い、1 バイト超えたら短い置き場へ倒す
        let name_len = "/ssh/".len() + 16 + ".sock".len();
        let at = tmp_of(MAC_LIMIT - name_len);
        let cp = control_path_with(Some(&at), &tmp_of(20), MAC_LIMIT, "win", &usable)
            .expect("上限ちょうどは置ける");
        assert_eq!(crate::platform::unix_socket::path_bytes(&cp), MAC_LIMIT);
        assert!(cp.starts_with(&at), "{}", cp.display());
        let over = tmp_of(MAC_LIMIT - name_len + 1);
        let cp = control_path_with(Some(&over), &tmp_of(20), MAC_LIMIT, "win", &usable)
            .expect("短い置き場へ倒せる");
        assert!(cp.starts_with(tmp_of(20)), "{}", cp.display());
    }

    #[test]
    fn 深い_tmpdir_でも上限に収まる置き場へ倒す() {
        for tmp_bytes in [75, 94, 113, 300] {
            let tmp = tmp_of(tmp_bytes);
            let data = tmp.join("tako-test-data-12345");
            // #2855 の前の答え（`$TMPDIR` へ長さを見ずに逃がす）は sun_path そのものを超えていた
            let legacy = tmp.join(format!("tako-ssh-{}.sock", short_hash("alpha")));
            assert!(
                crate::platform::unix_socket::path_bytes(&legacy)
                    > crate::platform::unix_socket::SUN_PATH_BSD - 1,
                "前提: $TMPDIR {tmp_bytes} バイトの旧い答えは上限を超える"
            );
            let a = control_path_with(Some(&data), &tmp, MAC_LIMIT, "alpha", &usable)
                .expect("`/tmp` へ倒せる");
            let b = control_path_with(Some(&data), &tmp, MAC_LIMIT, "beta", &usable)
                .expect("`/tmp` へ倒せる");
            assert_eq!(a.parent(), Some(Path::new("/tmp")), "{}", a.display());
            assert_ne!(a, b);
            for p in [&a, &b] {
                assert!(crate::platform::unix_socket::path_bytes(p) <= MAC_LIMIT);
            }
        }
    }

    #[test]
    fn 書けない短い置き場は飛ばし_どこにも置けなければ多重化なし() {
        let long = PathBuf::from(format!("/tmp/{}", "x".repeat(120)));
        let shallow = tmp_of(20);
        // `$TMPDIR` に書けなければ `/tmp`
        let only_tmp = |dir: &Path| dir == Path::new("/tmp");
        let cp = control_path_with(Some(&long), &shallow, MAC_LIMIT, "win", &only_tmp)
            .expect("`/tmp` へ倒せる");
        assert_eq!(cp.parent(), Some(Path::new("/tmp")), "{}", cp.display());
        // どちらにも書けない
        assert_eq!(
            control_path_with(Some(&long), &shallow, MAC_LIMIT, "win", &unusable),
            None
        );
        // `/tmp` にも収まらない上限（`/tmp/tako-ssh-<16 桁>.sock` = 35 バイト）
        assert_eq!(
            control_path_with(Some(&long), &shallow, 34, "win", &usable),
            None
        );
        // 第一候補は呼び手（ensure_control_dir）が作る dir なので、短い置き場の可否は見ない
        let home = PathBuf::from("/Users/testuser/Library/Application Support/tako");
        assert!(control_path_with(Some(&home), &shallow, MAC_LIMIT, "win", &unusable).is_some());
    }

    #[test]
    fn ホスト名が長くても記号を含んでも長さは変わらない() {
        let tmp = tmp_of(94);
        let data = tmp.join("tako-test-data-12345");
        let hosts = [
            "win".to_string(),
            "testuser@example.com:2222".to_string(),
            format!("{}.example.com", "h".repeat(300)),
            "ホスト 名;$(rm -rf x)\"'`".to_string(),
        ];
        let paths: Vec<PathBuf> = hosts
            .iter()
            .map(|h| {
                control_path_with(Some(&data), &tmp, MAC_LIMIT, h, &usable)
                    .expect("`/tmp` へ倒せる")
            })
            .collect();
        for p in &paths {
            assert_eq!(
                crate::platform::unix_socket::path_bytes(p),
                "/tmp/tako-ssh-".len() + 16 + ".sock".len(),
                "{}",
                p.display()
            );
            assert!(p.to_string_lossy().is_ascii(), "{}", p.display());
        }
        let unique: std::collections::BTreeSet<&PathBuf> = paths.iter().collect();
        assert_eq!(unique.len(), paths.len(), "{paths:?}");
    }

    /// 置き場が取れないとき（`None`）は ControlPath を渡さない = 多重化なしで繋ぐ（#2855）。
    /// 置き場の 1 実装（[`control_path`]）と、`-o` を組む側・生死の判定が同じ答えを見ている
    #[test]
    fn 置き場が無いホストは多重化なしの形と判定になる() {
        let src = include_str!("remote_fs.rs");
        let production = src.split("#[cfg(test)]\nmod tests {").next().unwrap_or(src);
        // 生死の判定は置き場まで見る（能力だけを見ると `Dead` で埋めて自動再接続が撃ち続ける）。
        // #2973 から `liveness` は打ち切りの理由つきの `liveness_checked` へ委ねる（判定はそちらの 1 実装）
        let liveness_body = production
            .split_once("pub fn liveness(host: &str) -> Liveness {")
            .map(|(_, rest)| rest.split("\n}\n").next().unwrap_or(""))
            .unwrap_or("");
        assert!(
            liveness_body.contains("liveness_checked(host)"),
            "liveness が liveness_checked へ委ねていない: {liveness_body}"
        );
        let checked_body = production
            .split_once("pub fn liveness_checked(host: &str) -> Result<Liveness, RemoteError> {")
            .map(|(_, rest)| rest.split("\n}\n").next().unwrap_or(""))
            .unwrap_or("");
        assert!(
            checked_body.contains("if !multiplexing_for(host) {"),
            "liveness_checked が置き場の有無を見ていない: {checked_body}"
        );
        let ensure_body = production
            .split_once("pub fn ensure_master(host: &str) -> Result<(), RemoteError> {")
            .map(|(_, rest)| rest.split("\n}\n").next().unwrap_or(""))
            .unwrap_or("");
        assert!(
            ensure_body.contains("if !multiplexing_for(host) {"),
            "ensure_master が置き場の有無を見ていない: {ensure_body}"
        );
        // `-o` を組む側は置き場の 1 実装（`control_path`）の答えを使う
        let opts_body = production
            .split_once("pub(crate) fn common_opts_with(")
            .map(|(_, rest)| rest.split("\n}\n").next().unwrap_or(""))
            .unwrap_or("");
        assert!(
            opts_body.contains("control_path(host)")
                && opts_body.contains("common_opts_for(control.as_deref(), batch)"),
            "common_opts_with が置き場の答えで -o を組んでいない: {opts_body}"
        );
        // 置き場が無ければ多重化の -o を 1 つも渡さない。待ち上限と keepalive は残る
        for batch in [false, true] {
            let none = common_opts_for(None, batch).join(" ");
            assert!(!none.contains("Control"), "{none}");
            assert!(
                none.contains(&format!("ConnectTimeout={CONNECT_TIMEOUT_SECS}")),
                "{none}"
            );
            assert_eq!(none.contains("BatchMode=yes"), batch, "{none}");
            let cp = PathBuf::from("/tmp/tako-ssh-0123456789abcdef.sock");
            let some = common_opts_for(Some(&cp), batch).join(" ");
            for want in [
                control_path_option(&cp),
                "ControlMaster=auto".to_string(),
                format!("ControlPersist={CONTROL_PERSIST_SECS}"),
            ] {
                assert!(some.contains(&want), "{want} が無い: {some}");
            }
        }
    }

    #[test]
    fn 空白を含む_data_dir_でも_controlpath_が壊れない() {
        // macOS の既定 data_dir は `Application Support` を含む。素のまま `-o` へ渡すと
        // OpenSSH が `keyword controlpath extra arguments at end of line` で全操作を
        // 失敗させる（実測。#833 と同型の罠）
        let dir = PathBuf::from("/Users/u/Library/Application Support/tako");
        let cp = control_path_in(Some(&dir), "win").expect("既定の data_dir は上限に収まる");
        assert!(cp.to_string_lossy().contains(' '), "{}", cp.display());
        let opt = control_path_option(&cp);
        assert!(opt.starts_with("ControlPath=\""), "{opt}");
        assert!(opt.ends_with('"'), "{opt}");
        // 引用符の中に収まっている = 空白で切られない
        let inner = opt
            .trim_start_matches("ControlPath=\"")
            .trim_end_matches('"');
        assert_eq!(inner, cp.display().to_string());
    }

    #[test]
    fn 長すぎる_data_dir_では短い置き場へ逃がす() {
        // unix domain socket のパス長上限を割ると bind に失敗して接続できない
        let long = PathBuf::from(format!("/tmp/{}", "x".repeat(120)));
        let tmp = tmp_of(48);
        let cp = control_path_with(Some(&long), &tmp, MAC_LIMIT, "win", &usable)
            .expect("`$TMPDIR` へ倒せる");
        assert!(!cp.starts_with(&long), "{}", cp.display());
        assert_eq!(cp.parent(), Some(tmp.as_path()), "{}", cp.display());
        assert!(
            cp.file_name()
                .map(|n| n.to_string_lossy().starts_with("tako-ssh-"))
                .unwrap_or(false),
            "{}",
            cp.display()
        );
        // data_dir が解決できないときも同じ逃げ場
        assert_eq!(
            control_path_with(None, &tmp, MAC_LIMIT, "win", &usable),
            Some(cp)
        );
    }

    /// 多重化の無いプラットフォーム（Windows）は ControlPath を渡さないので上限を掛けない
    /// （#2855 の前と同じ = 第一候補のまま）。macOS 上からも宣言の形を確かめる
    #[test]
    fn 多重化の無いプラットフォームでは_controlpath_の上限を掛けない() {
        use crate::platform::{ssh_client::multiplexing, support::Platform};
        let expected = if multiplexing(Platform::current()) {
            control_path_limit()
        } else {
            usize::MAX
        };
        assert_eq!(control_path_limit_here(), expected);
        let long = PathBuf::from(format!("/tmp/{}", "x".repeat(120)));
        let cp = control_path_with(Some(&long), &tmp_of(48), usize::MAX, "win", &unusable)
            .expect("上限が無ければ第一候補");
        assert!(cp.starts_with(&long), "{}", cp.display());
    }

    #[test]
    fn 全ての_ssh_呼び出しが引用済みの_controlpath_を使う() {
        // 番犬: `ControlPath=` を自前で組み立てる箇所が増えたら落とす。
        // 1 箇所でも素のままだと空白入り data_dir の環境で全操作が無言で失敗する
        let src = include_str!("remote_fs.rs");
        let raw = src.matches("format!(\"ControlPath=").count();
        assert_eq!(
            raw, 1,
            "ControlPath の組み立ては control_path_option 1 箇所に集約する（見つかった箇所: {raw}）"
        );
    }

    #[test]
    fn エントリ数は上限で打ち切る() {
        let mut out = String::from("sftp> ls -la \"/big\"\n");
        for i in 0..(MAX_ENTRIES + 50) {
            out.push_str(&format!(
                "-rw-r--r--    1 u        g               1 Jan  1  2020 f{i}\n"
            ));
        }
        assert_eq!(parse_ls_long(&out, "/big").len(), MAX_ENTRIES);
    }

    // --- 書き戻し（#966） ---------------------------------------------------

    #[test]
    fn 種別の全列挙に漏れがない() {
        // 網羅 match: 種別を足すとここがコンパイルエラーになるので、
        // ALL への追加を忘れたまま素通りできない（#966 で Conflict を足したときの学び）
        for kind in RemoteErrorKind::ALL {
            let tag = match kind {
                RemoteErrorKind::ClientMissing => "client_missing",
                RemoteErrorKind::HostUnresolved => "host_unresolved",
                RemoteErrorKind::Unreachable => "unreachable",
                RemoteErrorKind::Refused => "refused",
                RemoteErrorKind::Timeout => "timeout",
                RemoteErrorKind::AuthFailed => "auth_failed",
                RemoteErrorKind::HostKeyMismatch => "host_key_mismatch",
                RemoteErrorKind::SftpUnavailable => "sftp_unavailable",
                RemoteErrorKind::NotFound => "not_found",
                RemoteErrorKind::PermissionDenied => "permission_denied",
                RemoteErrorKind::NotDirectory => "not_directory",
                RemoteErrorKind::TooLarge => "too_large",
                RemoteErrorKind::Conflict => "conflict",
                RemoteErrorKind::NoResponse => "no_response",
                RemoteErrorKind::Other => "other",
            };
            assert_eq!(tag, kind.as_str(), "as_str と全列挙が食い違う: {kind:?}");
        }
        assert_eq!(
            RemoteErrorKind::ALL.len(),
            15,
            "種別を足したら ALL にも足す（網羅テストが回らなくなる）"
        );
    }

    /// #2973: 上限は待つものごとに決まる（相手まで行かない `ssh -O` は短く、転送は大きさから）
    #[test]
    fn issue2973_上限は待つものごとに決まる() {
        // 既定の根拠: ssh 自身が切る接続（10 秒）+ keepalive の見切り（5 × 3 秒）+ 余裕 5 秒
        assert_eq!(
            DEFAULT_REMOTE_TIMEOUT,
            Duration::from_secs(
                u64::from(CONNECT_TIMEOUT_SECS)
                    + u64::from(SERVER_ALIVE_INTERVAL_SECS * SERVER_ALIVE_COUNT_MAX)
                    + 5
            )
        );
        assert!(mux_control_timeout() <= MUX_CONTROL_TIMEOUT);
        assert!(mux_control_timeout() <= remote_timeout());
        assert_eq!(transfer_timeout(0), remote_timeout());
        assert_eq!(
            transfer_timeout(1),
            remote_timeout() + Duration::from_secs(1)
        );
        // プレビューの上限（8 MiB）を 64 KiB/s で送る時間 = 128 秒
        assert_eq!(
            transfer_timeout(MAX_PREVIEW_BYTES),
            remote_timeout() + Duration::from_secs(128)
        );
        // 0 / 不正 / 空は既定へ落ちる（= 外せない。probe と同じ 1 実装）
        for raw in [Some("0"), Some("x"), Some(""), None] {
            assert_eq!(
                crate::probe::parse_timeout_secs(raw, DEFAULT_REMOTE_TIMEOUT),
                DEFAULT_REMOTE_TIMEOUT,
                "{raw:?}"
            );
        }
    }

    /// #2973: 返らない ssh / sftp は上限で打ち切り、子と孫を止めて「応答なし」（理由と次の一手）を返す
    #[cfg(unix)]
    #[test]
    fn issue2973_返らないクライアントは上限で打ち切り孫まで止める() {
        let scratch = crate::test_residue::ScratchDir::new("remote-fs-2973");
        let pid_file = scratch.path().join("grandchild.pid");
        // 孫（`sleep`）を抱えて自分も返らない = ProxyCommand・ラッパーが返らない形
        let script = format!("sleep 30 & echo $! > '{}'; wait", pid_file.display());
        let args = vec!["-c".to_string(), script];
        let err = spawn_capture(
            "/bin/sh",
            &args,
            None,
            Duration::from_millis(300),
            "ssh -O check",
        )
        .expect_err("上限で打ち切る");
        assert!(
            matches!(
                err,
                CaptureError::TimedOut {
                    label: "ssh -O check",
                    waited_secs: 0
                }
            ),
            "{err:?}"
        );
        let remote = err.into_remote("host-a", "/usr/bin/ssh");
        assert_eq!(remote.kind, RemoteErrorKind::NoResponse);
        assert_eq!(remote.kind.as_str(), "no_response");
        assert_eq!(remote.detail, "ssh -O check (0 s)");
        let ja = remote.report_in(Lang::Ja);
        let en = remote.report_in(Lang::En);
        assert!(
            ja.contains("host-a: ssh / sftp が上限の時間内に応答しませんでした"),
            "{ja}"
        );
        assert!(ja.contains("手で実行"), "次の一手が無い: {ja}");
        assert!(en.contains("did not respond within the time limit"), "{en}");
        assert!(en.contains("by hand"), "次の一手が無い: {en}");
        // 名札にも詳細にも実行ファイルのパスを載せない（#927）
        assert!(!remote.detail.contains("/usr/bin"), "{}", remote.detail);

        // 孫はグループへの TERM（猶予の後は KILL）で消える
        let pid: i32 = std::fs::read_to_string(&pid_file)
            .expect("孫の pid が書かれている")
            .trim()
            .parse()
            .expect("pid");
        let mut gone = false;
        for _ in 0..50 {
            // SAFETY: シグナル 0 は存在の確かめだけでプロセスにもメモリにも触れない
            if unsafe { libc::kill(pid, 0) } != 0 {
                gone = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(gone, "打ち切った ssh の孫（pid {pid}）が残っている");
    }

    /// #2973: sftp のバッチは標準入力で渡る（書き込みを別スレッドへ出しても中身は変わらない）
    #[cfg(unix)]
    #[test]
    fn issue2973_sftpのバッチは標準入力で渡る() {
        let args = vec!["-c".to_string(), "cat".to_string()];
        let out = spawn_capture(
            "/bin/sh",
            &args,
            Some("pwd\nls -la \"/tmp\"\n"),
            Duration::from_secs(30),
            "sftp -b -",
        )
        .expect("返る");
        assert!(out.status_ok);
        assert_eq!(out.stdout, "pwd\nls -la \"/tmp\"\n");
    }

    /// #2973: 起こせないクライアントは従来どおり「見つからない」（応答なしと混ぜない）
    #[test]
    fn issue2973_起こせないクライアントは見つからないと言う() {
        let err = spawn_capture(
            "/nonexistent-2973/ssh",
            &[],
            None,
            Duration::from_secs(5),
            "ssh -N -f",
        )
        .expect_err("起こせない");
        assert!(matches!(err, CaptureError::Spawn(_)), "{err:?}");
        let remote = err.into_remote("host-a", "/nonexistent-2973/ssh");
        assert_eq!(remote.kind, RemoteErrorKind::ClientMissing);
        assert!(
            remote.detail.starts_with("/nonexistent-2973/ssh: "),
            "{}",
            remote.detail
        );
    }

    #[test]
    fn 素性は_ls_の_mode_と日時とサイズを拾う() {
        // Linux（実測の形）
        let stat = parse_stat(
            "sftp> ls -la \"/tmp/t/target.txt\"\n\
             -rwxr-xr-x    1 user     user           16 Aug 27 14:57 /tmp/t/target.txt\n",
        )
        .expect("解析できる");
        assert_eq!(stat.size, 16);
        assert_eq!(stat.mode, "-rwxr-xr-x");
        assert_eq!(stat.mtime, "Aug 27 14:57");
        // Windows（実測の形。owner / group が `-`、権限が `*` 埋め）
        let win = parse_stat(
            "sftp> ls -la \"/C:/Users/u/t/target.txt\"\n\
             -rw-******    1 -        -              22 Aug 27 14:58 target.txt\n",
        )
        .expect("解析できる");
        assert_eq!(win.size, 22);
        assert_eq!(win.mode, "-rw-******");
        // 診断行だけなら None（黙って 0 バイトの素性を作らない）
        assert!(parse_stat("sftp> ls -la \"/nope\"\nCan't ls: \"/nope\" not found\n").is_none());
    }

    #[test]
    fn 書けないファイルだけを読み取り専用と見なす() {
        // どの位置にも w が無い = 確実に書けない
        assert_eq!(writable_hint("-r--r--r--"), Some(false));
        assert_eq!(writable_hint("-rw-r--r--"), Some(true));
        assert_eq!(writable_hint("----------"), Some(false));
        // Windows の `*` 埋めは判定材料が無い（読み取り専用にはしない）
        assert_eq!(writable_hint("-rw-******"), None);
        assert_eq!(writable_hint("*********"), None);
        // 形が違うものも None
        assert_eq!(writable_hint("-rw-"), None);
    }

    #[test]
    fn mode_を_8_進数へ戻す() {
        assert_eq!(octal_mode("-rwxr-xr-x").as_deref(), Some("755"));
        assert_eq!(octal_mode("-rw-r--r--").as_deref(), Some("644"));
        assert_eq!(octal_mode("-rw-------").as_deref(), Some("600"));
        // setuid / sticky の小文字は実行ビットが立っている形
        assert_eq!(octal_mode("-rwsr-xr-x").as_deref(), Some("755"));
        // 大文字は実行ビットが落ちている
        assert_eq!(octal_mode("-rwSr-xr-x").as_deref(), Some("655"));
        // Windows は送らない（chmod は成功するが効かない = 実測）
        assert_eq!(octal_mode("-rw-******"), None);
    }

    #[test]
    fn 書き戻しの一時パスは同じディレクトリのドット始まり() {
        // rename は同一ファイルシステム内でしか成立しないので、必ず同じディレクトリ
        let tmp = temp_remote_path("/srv/app/README.md");
        assert!(
            tmp.starts_with("/srv/app/."),
            "同じディレクトリのドット始まりでない: {tmp}"
        );
        assert!(tmp.ends_with(".tmp"), "{tmp}");
        assert!(tmp.contains("README.md"), "元の名前が分かる: {tmp}");
        // ルート直下でも壊れない
        assert!(temp_remote_path("/a.txt").starts_with("/."));
        // Windows のドライブ表記
        let win = temp_remote_path("/C:/Users/u/dev/a.txt");
        assert!(win.starts_with("/C:/Users/u/dev/."), "{win}");
        // パスごとに違う（別ファイルの保存が同じ一時ファイルを踏まない）
        assert_ne!(
            temp_remote_path("/a/README.md"),
            temp_remote_path("/b/README.md")
        );
    }

    #[test]
    fn 競合は何がどう変わったかを言う() {
        assert_eq!(conflict_detail(b"same", b"same"), None);
        // サイズが同じで内容が違う = mtime とサイズだけでは見逃す形
        let same_size = conflict_detail(b"abcd", b"abce").expect("競合");
        assert!(same_size.contains("サイズは同じ"), "{same_size}");
        let grown = conflict_detail(b"ab", b"abcd").expect("競合");
        assert!(grown.contains("2") && grown.contains("4"), "{grown}");
    }

    #[test]
    fn 開いた時点の記録は作業用の写しと別のファイルへ置く() {
        let cache = std::path::Path::new("/cache");
        let local = local_cache_path(cache, "win", "/C:/Users/u/a.md");
        // 拡張子は保つ（プレビューの種別判定が見る）
        assert!(local.to_string_lossy().ends_with("-a.md"), "{local:?}");
        // 別のパスは別の写しへ（同名ファイルがぶつからない）
        assert_ne!(local, local_cache_path(cache, "win", "/C:/Users/u/b/a.md"));
        // 別のホストも分かれる
        assert_ne!(local, local_cache_path(cache, "other", "/C:/Users/u/a.md"));
    }

    /// #3205: プレビューが映しているパスから SSH 先を引く（ペインの中身が替わったら、これで印を決め直す）
    #[test]
    fn 写しのパスからだけssh先を引ける() {
        let cache = Path::new("/cache");
        let a = RemoteRef::new("web", "/srv/app/a.txt");
        let c = RemoteRef::new("db", "/srv/app/a.txt");
        let copy_a = local_cache_path(cache, &a.host, &a.path);
        let copy_c = local_cache_path(cache, &c.host, &c.path);
        let mut copies = RemoteCopies::default();
        assert_eq!(copies.find(&copy_a), None, "開いていない写し");
        copies.remember(&copy_a, a.clone(), false);
        copies.remember(&copy_c, c.clone(), true);

        // 同じパスでもホストが違えば別の写し
        assert_eq!(copies.find(&copy_a).map(|f| &f.remote), Some(&a));
        assert_eq!(copies.find(&copy_c).map(|f| &f.remote), Some(&c));
        // 手元のファイルは、名前が同じでも・SSH 先と同じパスでも写しではない
        for local in ["/work/a.txt", "/srv/app/a.txt"] {
            assert_eq!(copies.find(Path::new(local)), None, "{local}");
        }
        let same_name = Path::new("/work").join(copy_a.file_name().unwrap());
        assert_eq!(
            copies.find(&same_name),
            None,
            "写しと同じ名前のローカルのファイル"
        );

        // 開き直しは素性を新しい方へ替える（書けるようになった・書けなくなった）
        copies.remember(&copy_c, c, false);
        assert_eq!(copies.find(&copy_c).map(|f| f.read_only), Some(false));
    }

    /// #3208 の写しと記録を砂場へ置く
    fn copy_with_record(cache: &Path, remote: &RemoteRef, record: Option<&[u8]>) -> PathBuf {
        let copy = local_cache_path(cache, &remote.host, &remote.path);
        std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
        std::fs::write(&copy, "x\n").unwrap();
        if let Some(record) = record {
            std::fs::write(origin_record_path(&copy), record).unwrap();
        }
        copy
    }

    fn no_folders() -> Vec<RemoteRef> {
        Vec::new()
    }

    #[test]
    fn issue3208_記録から写しのssh先を引ける() {
        let dir = crate::test_residue::ScratchDir::new("origin-3208");
        let cache = dir.path();
        for read_only in [false, true] {
            let remote = RemoteRef::new("web", "/srv/app/日本 語.txt");
            let copy = copy_with_record(cache, &remote, None);
            let record = CopyOriginRecord {
                host: remote.host.clone(),
                path: remote.path.clone(),
                read_only,
            };
            write_origin_record(&copy, &record).unwrap();
            let known = CopyOrigin::Copy(RemoteCopy { remote, read_only });
            assert_eq!(origin_of_copy_in(cache, &copy, no_folders), known);
            // 写しが消えていても、どのファイルだったかは分かる
            std::fs::remove_file(&copy).unwrap();
            assert_eq!(origin_of_copy_in(cache, &copy, no_folders), known);
        }
    }

    #[test]
    fn issue3208_信じられない記録は別のファイルを指さずに分からないと答える() {
        let dir = crate::test_residue::ScratchDir::new("origin-3208");
        let cache = dir.path();
        let remote = RemoteRef::new("web", "/srv/app/a.txt");
        // 記録が無ければ推せる場所にあっても、壊れた記録があるなら推さない
        let folders = || vec![RemoteRef::new("web", "/srv/app")];
        for bad in [
            &b""[..],
            b"{\"host\":\"web\",\"pa",
            b"\xff\xfe",
            // 別のファイル・別のホスト・欄が足りない
            br#"{"host":"web","path":"/srv/app/b.txt","read_only":false}"#,
            br#"{"host":"db","path":"/srv/app/a.txt","read_only":false}"#,
            br#"{"host":"web","path":"/srv/app/a.txt"}"#,
        ] {
            let copy = copy_with_record(cache, &remote, Some(bad));
            assert_eq!(
                origin_of_copy_in(cache, &copy, folders),
                CopyOrigin::Unknown,
                "{}",
                String::from_utf8_lossy(bad)
            );
        }
    }

    /// 前の版が開いた写し（記録が無い）
    #[test]
    fn issue3208_記録の無い写しは開いているフォルダの直下だけ決める() {
        let dir = crate::test_residue::ScratchDir::new("origin-3208");
        let cache = dir.path();
        let folders = || {
            vec![
                RemoteRef::new("db", "/srv/app"),
                RemoteRef::new("web", "/srv/app"),
                RemoteRef::new("web", "/"),
            ]
        };
        for (path, known) in [
            ("/srv/app/a.txt", true),
            ("/top.txt", true),
            ("/srv/app/sub/a.txt", false),
            ("/etc/a.txt", false),
        ] {
            let remote = RemoteRef::new("web", path);
            let copy = copy_with_record(cache, &remote, None);
            let want = if known {
                CopyOrigin::Copy(RemoteCopy {
                    remote,
                    read_only: false,
                })
            } else {
                CopyOrigin::Unknown
            };
            assert_eq!(origin_of_copy_in(cache, &copy, folders), want, "{path}");
            assert_eq!(
                origin_of_copy_in(cache, &copy, no_folders),
                CopyOrigin::Unknown
            );
        }
    }

    #[test]
    fn issue3208_手元のファイルは写しと言わない() {
        let dir = crate::test_residue::ScratchDir::new("origin-3208");
        let cache = dir.path().join("remote-cache");
        let copy = copy_with_record(&cache, &RemoteRef::new("web", "/a.txt"), None);
        let elsewhere = dir.path().join("work").join(copy.file_name().unwrap());
        for local in [
            Path::new("/work/a.txt"),
            Path::new("a.txt"),
            Path::new("/"),
            // 写しと同じ名前・同じ 2 段の形でも、置き場の外なら手元のファイル
            &elsewhere,
            &dir.path().join("x/0123456789abcdef/0123456789abcdef-a.txt"),
            // 退避の本文は写しではない
            &cache.join("pending/0123456789abcdef.body"),
        ] {
            assert_eq!(
                origin_of_copy_in(&cache, local, no_folders),
                CopyOrigin::Local,
                "{}",
                local.display()
            );
        }
    }

    /// 置き場までの書き方が違うパス（レイアウトが覚えた綴り）でも同じ写し
    #[cfg(unix)]
    #[test]
    fn issue3208_シンボリックリンク越しの写しも引ける() {
        let dir = crate::test_residue::ScratchDir::new("origin-3208");
        let cache = dir.path().join("real");
        let remote = RemoteRef::new("web", "/srv/a.txt");
        let copy = copy_with_record(&cache, &remote, None);
        std::os::unix::fs::symlink(&cache, dir.path().join("link")).unwrap();
        let shown = dir
            .path()
            .join("link")
            .join(copy.strip_prefix(&cache).unwrap());
        assert!(matches!(
            origin_of_copy_in(&cache, &shown, || vec![RemoteRef::new("web", "/srv")]),
            CopyOrigin::Copy(RemoteCopy { remote: r, .. }) if r == remote
        ));
    }

    #[test]
    fn 退避の識別子はホストとパスで決まる() {
        // 同じファイルを何度保存しても退避が増えない
        assert_eq!(pending_id("win", "/a/b.md"), pending_id("win", "/a/b.md"));
        assert_ne!(pending_id("win", "/a/b.md"), pending_id("win", "/a/c.md"));
        assert_ne!(pending_id("win", "/a/b.md"), pending_id("lin", "/a/b.md"));
    }

    #[test]
    fn 書き戻しの_sftp_バッチは一時ファイルへ入れて_rename_で被せる() {
        // 直接 put で被せると、途中で切れたときに**元のファイルが壊れる**。
        // 組み立ての順序をここで固定する（put → rename → chmod → 確認）
        let path = "/srv/app/run.sh";
        let tmp = temp_remote_path(path);
        let commands = vec![
            format!(
                "put {} {}",
                quote_sftp_arg("/local/tmp"),
                quote_sftp_arg(&tmp)
            ),
            format!("rename {} {}", quote_sftp_arg(&tmp), quote_sftp_arg(path)),
            format!("chmod 755 {}", quote_sftp_arg(path)),
            format!("ls -la {}", quote_sftp_arg(path)),
        ];
        let script = batch_script(&commands);
        let put = script.find("put ").expect("put がある");
        let rename = script.find("rename ").expect("rename がある");
        let chmod = script.find("chmod ").expect("chmod がある");
        assert!(put < rename && rename < chmod, "順序が違う:\n{script}");
        // 対象を直接開く `put ... "/srv/app/run.sh"` が無いこと（= 非アトミックな上書き）
        assert!(
            !script.contains(&format!(
                "put {} {}",
                quote_sftp_arg("/local/tmp"),
                quote_sftp_arg(path)
            )),
            "対象を直接 put している:\n{script}"
        );
        assert!(script.ends_with("bye\n"));
    }

    #[test]
    fn 一時ファイル名はプロセス内で一意() {
        // 内容やパスから作ると、同じ大きさの 2 ファイルを同時に保存したときに
        // 片方の内容がもう片方へ書かれる
        let a = temp_token();
        let b = temp_token();
        assert_ne!(a, b, "同じ名前が 2 回出た: {a}");
        assert!(a.starts_with(&format!("{}-", std::process::id())), "{a}");
    }

    /// 札の行列（テストごとに別のファイル名 = 並んで走るテストの行列と混ざらない）
    fn lane_len(host: &str, path: &str) -> Option<(u64, u64)> {
        let (lanes, _) = push_lanes();
        let lanes = lanes.lock().unwrap();
        lanes
            .get(&RemoteRef::new(host, path))
            .map(|l| (l.serving, l.next))
    }

    fn lane(host: &str, path: &str) -> LaneTurn {
        LaneTurn::take(&RemoteRef::new(host, path))
    }

    /// #3026: 同じファイルへの書き戻しは札を取った順に 1 本ずつ（後から取った札が先に待ち始めても追い越さない）
    #[test]
    fn issue3026_同じファイルの書き戻しは札の順に走る() {
        let host = "issue3026-order";
        let path = "/srv/a.txt";
        let tickets: Vec<LaneTurn> = (0..4).map(|_| lane(host, path)).collect();
        let order = std::sync::Arc::new(Mutex::new(Vec::new()));
        let mut handles = Vec::new();
        // 後ろの札から先に待たせる（スレッドの起きる順に頼らない）
        for (i, ticket) in tickets.into_iter().enumerate().rev() {
            let order = order.clone();
            handles.push(std::thread::spawn(move || {
                ticket.wait_turn().expect("番が来る");
                order.lock().unwrap().push(i);
                // 書き戻しの間（札を持っている間）に次の札が入り込まないことを見る窓
                std::thread::sleep(Duration::from_millis(20));
                drop(ticket);
            }));
            std::thread::sleep(Duration::from_millis(10));
        }
        for h in handles {
            h.join().unwrap();
        }
        assert_eq!(*order.lock().unwrap(), vec![0, 1, 2, 3]);
        assert_eq!(lane_len(host, path), None, "済んだ行列が残っている");
    }

    /// #3026: 使わずに捨てた札（転送の前に落とされたジョブ）で後ろが待ち続けない
    #[test]
    fn issue3026_使わずに捨てた札は飛ばす() {
        let host = "issue3026-skip";
        let path = "/srv/b.txt";
        let first = lane(host, path);
        let second = lane(host, path);
        let third = lane(host, path);
        // 順番より先に 2 枚目を捨てる → 1 枚目が済めば 3 枚目の番
        drop(second);
        assert_eq!(lane_len(host, path), Some((0, 3)));
        let waiter = std::thread::spawn(move || {
            third
                .wait_turn_within(Duration::from_secs(5))
                .map(|()| third)
        });
        std::thread::sleep(Duration::from_millis(30));
        first.wait_turn().expect("先頭はすぐ番");
        drop(first);
        let third = waiter.join().unwrap().expect("捨てた札を飛ばして番が来る");
        drop(third);
        assert_eq!(lane_len(host, path), None);
        // 別のファイルの札は互いに待たない
        let x = lane(host, "/srv/x.txt");
        let y = lane(host, "/srv/y.txt");
        y.wait_turn_within(Duration::from_millis(1))
            .expect("別のファイルの札は待たない");
        drop((x, y));
    }

    /// #3026: 前の札が進まないまま上限を過ぎたら諦める（漏れた札で後ろが永久に待たない）
    #[test]
    fn issue3026_前の札が進まなければ上限で諦める() {
        let host = "issue3026-stall";
        let path = "/srv/c.txt";
        let stuck = lane(host, path);
        let next = lane(host, path);
        let err = next
            .wait_turn_within(Duration::from_millis(150))
            .expect_err("前が進まないので諦める");
        assert_eq!(err.kind, RemoteErrorKind::NoResponse);
        assert!(err.detail.contains("前の書き戻し"), "{}", err.detail);
        drop(next);
        drop(stuck);
        assert_eq!(lane_len(host, path), None);
    }

    /// 退避の置き場を使い捨ての data dir にする（`run_alone!` の子の中だけで呼ぶ）
    fn pending_sandbox(tag: &str) -> crate::test_residue::ScratchDir {
        crate::test_child::assert_alone("pending_sandbox");
        let dir = crate::test_residue::ScratchDir::new(tag);
        std::env::set_var("TAKO_DATA_DIR", dir.path());
        std::env::remove_var(ISSUE3191_LEGACY_ENV);
        dir
    }

    fn cut() -> RemoteError {
        RemoteError::new(RemoteErrorKind::NoResponse, "h:/a.txt", "切れた")
    }

    fn a_txt() -> RemoteRef {
        RemoteRef::new("h", "/a.txt")
    }

    /// 1 つの本文が続けて保存した中身（`v0` から始めて、並べた順に引き継いでいる）
    fn body(saved: &[&str]) -> Expected {
        Expected {
            base: Some(ContentMark::of(b"v0")),
            own: saved
                .iter()
                .map(|s| ContentMark::of(s.as_bytes()))
                .collect(),
        }
    }

    const SAME_BODY: &[&str] = &["v1", "v2", "v3", "before", "now", "kept"];

    fn stash(text: &str, order: u64) {
        stash_pending(&a_txt(), text.as_bytes(), &cut(), &body(SAME_BODY), order).unwrap();
    }

    /// 同じ本文の保存が書けた
    fn settle(remote: &RemoteRef, order: u64) {
        let saved = ContentMark::of(b"saved");
        settle_pending_after_save(remote, &saved, &body(SAME_BODY).own, order);
    }

    fn kept_body() -> Option<String> {
        pending_body("h", "/a.txt").map(|b| String::from_utf8(b).unwrap())
    }

    /// #3205: 送らずに退避だけした中身は、前の退避を置き換えて残り、接続が戻っても自動では送らない。札も返す
    #[test]
    fn issue3205_送らずに退避だけした中身は人が送るまで残る() {
        if crate::run_alone!(issue3205_送らずに退避だけした中身は人が送るまで残る)
        {
            return;
        }
        let _dir = pending_sandbox("issue3205-stash");
        stash("v1", capture_order());
        assert!(list_pending()[0].resends_on_reconnect(), "素材の前提");
        let basis = BodyBasis::at(&a_txt(), Some(ContentMark::of(b"v0")));
        push_ticket(&basis, b"v1");
        let ticket = push_ticket(&basis, b"v2");
        let conflict = RemoteError::new(RemoteErrorKind::Conflict, "h:/a.txt", "編集された");
        ticket.stash(b"v2", &conflict).unwrap();
        assert_eq!(kept_body().as_deref(), Some("v2"));
        let kept = &list_pending()[0];
        assert_eq!(kept.kind, RemoteErrorKind::Conflict.as_str());
        assert!(!kept.resends_on_reconnect());
        assert_eq!(lane_len("h", "/a.txt"), None, "札が残ると次の保存が待つ");
    }

    /// #3191: 退避を消す・置き換えるのは、それより新しい中身だけ（順番を注入して両方向を見る）
    #[test]
    fn issue3191_退避は写した順で新しいものだけが残る() {
        if crate::run_alone!(issue3191_退避は写した順で新しいものだけが残る) {
            return;
        }
        let _dir = pending_sandbox("issue3191-order");
        let (first, second, third) = (capture_order(), capture_order(), capture_order());
        assert!(first < second && second < third);

        // 新しい中身（2 番目）が先に退避された後で、古い中身（1 番目）が失敗・成功しても残る
        stash("v2", second);
        stash("v1", first);
        assert_eq!(kept_body().as_deref(), Some("v2"), "古い失敗が置き換えた");
        settle(&a_txt(), first);
        assert_eq!(kept_body().as_deref(), Some("v2"), "古い成功が消した");
        // 後の失敗は置き換え、試行回数を引き継ぐ
        stash("v3", third);
        assert_eq!(kept_body().as_deref(), Some("v3"));
        assert_eq!(list_pending()[0].attempts, 2);
        // 別のファイル・別のホストの保存の成功では消えない
        settle(&RemoteRef::new("h", "/b.txt"), capture_order());
        settle(&RemoteRef::new("other", "/a.txt"), capture_order());
        assert!(has_pending("h", "/a.txt"));
        // 同じ中身（送り直しの成功）か、それより新しい保存の成功で消える
        settle(&a_txt(), third);
        assert!(!has_pending("h", "/a.txt") && list_pending().is_empty());
    }

    /// #3191: 時計が戻った・記録が読めない退避でも、いま書けた / 書けなかった中身を取り違えない
    #[test]
    fn issue3191_時計が戻った跡と読めない記録の退避() {
        if crate::run_alone!(issue3191_時計が戻った跡と読めない記録の退避) {
            return;
        }
        let dir = pending_sandbox("issue3191-clock");
        let year = 365 * 24 * 60 * 60 * 1_000_000_000u64;
        // 前に動いていた tako が、進んだ時計で書いた退避。いまの失敗は捨てずに置き換える
        stash("before", capture_order() + year);
        stash("now", capture_order());
        assert_eq!(kept_body().as_deref(), Some("now"));
        // いまの成功では片付く
        stash("before", capture_order() + year);
        settle(&a_txt(), capture_order());
        assert!(!has_pending("h", "/a.txt"));

        // 記録（.json）が壊れた退避: 本文は残り、自動では送らず、後の保存の成功で片付く
        stash("kept", capture_order());
        let json = dir
            .path()
            .join("remote-cache/pending")
            .join(format!("{}.json", pending_id("h", "/a.txt")));
        std::fs::write(&json, "{ 途中で切れた").unwrap();
        let (entry, text, _) =
            load_pending(&a_txt(), &pending_id("h", "/a.txt")).expect("本文は読める");
        assert_eq!(text, b"kept");
        assert!(!entry.resends_on_reconnect());
        settle(&a_txt(), capture_order());
        assert!(!json.exists() && !has_pending("h", "/a.txt"));
    }

    /// #3191: 送り直しの失敗は理由だけを進める（元にした中身の印と順番を、いまの基準で書き換えない）
    #[test]
    fn issue3191_送り直しの失敗は元にした中身の印を変えない() {
        if crate::run_alone!(issue3191_送り直しの失敗は元にした中身の印を変えない)
        {
            return;
        }
        let _dir = pending_sandbox("issue3191-note");
        let order = capture_order();
        stash("v1", order);
        let before = list_pending().remove(0);
        // 開き直しで基準が進んでいても
        write_baseline("h", "/a.txt", b"other").unwrap();
        let conflict = RemoteError::new(RemoteErrorKind::Conflict, "h:/a.txt", "違う");
        note_pending_failure(&a_txt(), &pending_id("h", "/a.txt"), &conflict, order);
        let after = list_pending().remove(0);
        assert_eq!((after.kind.as_str(), after.attempts), ("conflict", 2));
        assert!(
            before.resends_on_reconnect() && !after.resends_on_reconnect(),
            "競合になった退避は人が決める"
        );
        assert_eq!((&after.base, after.order), (&before.base, before.order));
        assert_eq!(after.base, Some(ContentMark::of(b"v0")));
        // 送っている間に別の中身へ置き換わっていたら、古い送り直しの理由を付けない
        stash("v2", capture_order());
        note_pending_failure(&a_txt(), &pending_id("h", "/a.txt"), &conflict, order);
        assert_eq!(list_pending()[0].kind, "no_response");
    }

    /// #3191: 前の版が書いた記録（2 欄が無い）がそのまま読め、書いた記録は前の版の欄を全部持つ
    #[test]
    fn issue3191_前の版の退避の記録が読める() {
        let old = r#"{ "host": "h", "path": "/a.txt", "kind": "timeout", "error": "e",
                       "at": 1700000000, "attempts": 3, "size": 2 }"#;
        let entry: PendingWrite = serde_json::from_str(old).expect("読める");
        assert_eq!((entry.attempts, entry.size), (3, 2));
        assert!(entry.base.is_none() && entry.order.is_none());
        assert!(
            !entry.resends_on_reconnect(),
            "元が分からないものは自動で送らない"
        );
        // 欄が無いまま書き直しても、前の版と同じ欄の組
        let v = serde_json::to_value(&entry).unwrap();
        assert_eq!(v, serde_json::from_str::<serde_json::Value>(old).unwrap());
    }

    /// #3198: 別の本文から出た退避は並べて残し、片付けるのは自分が引き継いでいるものだけ
    #[test]
    fn issue3198_別の本文の退避には触らない() {
        if crate::run_alone!(issue3198_別の本文の退避には触らない) {
            return;
        }
        let sandbox = pending_sandbox("issue3198-slots");
        let dir = sandbox.path().join("remote-cache/pending");
        let bodies = || {
            let mut kept: Vec<String> = pending_slots(&dir, &a_txt())
                .iter()
                .map(|slot| std::fs::read_to_string(dir.join(format!("{}.body", slot.id))).unwrap())
                .collect();
            kept.sort();
            kept
        };
        let fail = |text: &str, lineage: &Expected| {
            stash_pending(&a_txt(), text.as_bytes(), &cut(), lineage, capture_order()).unwrap();
        };
        fail("old", &body(&["old"]));
        fail("edit", &body(&["edit"]));
        fail("edit2", &body(&["edit", "edit2"]));
        assert_eq!(bodies(), ["edit2", "old"]);
        // 2 件目が 1 件目の置き場を奪わず、別のファイルの退避とも混ざらない
        assert!(dir
            .join(format!("{}.body", pending_id("h", "/a.txt")))
            .exists());
        assert_eq!(list_pending().len(), 2);
        let other = RemoteRef::new("h", "/b.txt");
        stash_pending(&other, b"b", &cut(), &body(&["b"]), capture_order()).unwrap();
        assert_eq!(bodies().len(), 2);
        // 引き継いでいる中身だけを片付ける
        settle_pending_after_save(
            &a_txt(),
            &ContentMark::of(b"edit3"),
            &body(&["edit", "edit2"]).own,
            capture_order(),
        );
        assert_eq!(bodies(), ["old"]);
        assert_eq!(pending_body("h", "/a.txt").as_deref(), Some(&b"old"[..]));
        clear_pending("h", "/a.txt");
        assert!(!has_pending("h", "/a.txt") && has_pending("h", "/b.txt"));
        // 読めない本文は消さない（unix の権限で作れる形だけ確かめる）
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            fail("locked", &body(&["locked"]));
            let locked = dir.join(format!("{}.body", pending_id("h", "/a.txt")));
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
            settle(&a_txt(), capture_order());
            assert!(locked.exists());
        }
    }

    /// #3198: 開き直しの置き換えは、写しにだけある編集を先に退避する
    #[test]
    fn issue3198_写しにだけある編集を退避してから置き換える() {
        if crate::run_alone!(issue3198_写しにだけある編集を退避してから置き換える)
        {
            return;
        }
        let dir = pending_sandbox("issue3198-place");
        let copy = local_cache_path(&cache_dir().unwrap(), "h", "/a.txt");
        std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
        let place = |now: &str| {
            let fetched = dir.path().join("fetched");
            std::fs::write(&fetched, now).unwrap();
            place_fetched(&a_txt(), &copy, &fetched).unwrap();
            assert_eq!(std::fs::read_to_string(&copy).unwrap(), now);
            assert_eq!(
                read_baseline("h", "/a.txt").as_deref(),
                Some(now.as_bytes())
            );
            list_pending().len()
        };
        assert_eq!(place("v0"), 0, "写しが無い");
        assert_eq!(place("v1"), 0, "編集していない写し");
        std::fs::write(&copy, "edit").unwrap();
        // 書き戻しの最中なら、その中身は札の持ち主が送るか退避する
        let pushing = lane("h", "/a.txt");
        assert_eq!(place("v1"), 0, "書き戻しの最中");
        drop(pushing);
        std::fs::write(&copy, "edit").unwrap();
        assert_eq!(place("v2"), 1);
        let kept = list_pending().remove(0);
        assert_eq!(kept.kind, PENDING_UNSENT);
        assert_eq!(kept.base, Some(ContentMark::of(b"v1")), "編集が元にした版");
        assert!(!kept.resends_on_reconnect());
        std::fs::write(&copy, "edit").unwrap();
        assert_eq!(place("v2"), 1, "同じ中身は 1 件");
        // 退避できないなら置き換えない
        std::fs::write(&copy, "edit2").unwrap();
        let pending = pending_dir().unwrap();
        std::fs::remove_dir_all(&pending).unwrap();
        std::fs::write(&pending, "").unwrap();
        let fetched = dir.path().join("fetched");
        std::fs::write(&fetched, "v3").unwrap();
        assert!(place_fetched(&a_txt(), &copy, &fetched).is_err());
        assert_eq!(std::fs::read_to_string(&copy).unwrap(), "edit2");
    }

    /// #3198: 上書き保存で写しを替えた本文が書けなかったら、別の本文が進めた基準を残さない
    #[test]
    fn issue3198_元にしていない版の基準は捨てる() {
        if crate::run_alone!(issue3198_元にしていない版の基準は捨てる) {
            return;
        }
        let _dir = pending_sandbox("issue3198-foreign");
        let copy = local_cache_path(&cache_dir().unwrap(), "h", "/a.txt");
        std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
        write_baseline("h", "/a.txt", b"v0").unwrap();
        // 自分の元・自分が保存した中身なら残す
        drop_foreign_baseline(&a_txt(), &body(&["v1"]));
        write_baseline("h", "/a.txt", b"v1").unwrap();
        drop_foreign_baseline(&a_txt(), &body(&["v1"]));
        assert_eq!(read_baseline("h", "/a.txt").as_deref(), Some(&b"v1"[..]));
        drop_foreign_baseline(&a_txt(), &body(&["edit"]));
        assert_eq!(read_baseline("h", "/a.txt"), None);
    }

    #[test]
    fn issue3191_中身の印は大きさとsha256() {
        let empty = ContentMark::of(b"");
        assert_eq!(empty.size, 0);
        assert_eq!(
            empty.sha256,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(empty.conflict_detail(b""), None);
        assert!(empty.conflict_detail(b"x").is_some());
    }
}
