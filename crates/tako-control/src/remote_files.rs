//! リモートからのファイル参照（#1079。リモート刷新 柱 3-E）。
//!
//! スマホから PC のファイルを**見る / プレビューする / 保存する**ための API。
//! 書き戻し（柱 3-F）と SSH 先（柱 3-G）は別 Issue で、ここは読み出しだけを扱う。
//!
//! # 認可の正（このモジュールの本体）
//!
//! 読めるのは **「tako のファイルツリーに現に出ているルートの配下」だけ**。
//! ルートの一覧は daemon が持たず、毎回 tako app へ問い合わせて組む
//! （`Request::TreeFolder { action: "roots" }`）ので、Mac 側でペインを閉じるか
//! ピン留めを外せば**その瞬間に読めなくなる**。daemon 側に独自の許可リストを
//! 育てない = 画面に出ていないものは配らない、を構造で守る。
//!
//! 拒否は 2 段構え（どちらか一方でも通れば拒否）:
//!
//! 1. `check_relative_shape` — **FS に触らない純粋関数**。絶対パス（POSIX / Windows /
//!    UNC の各形）と `..` を含む形を、ホスト OS に関係なく落とす
//! 2. `resolve_in_root` — `canonicalize` してからルート配下かを**コンポーネント単位**で
//!    照合する。ルート内に置かれた symlink が外を指していてもここで落ちる
//!
//! # 監査
//!
//! `audit_payload` が組む JSON には**パス・ファイル名・ルート名を一切載せない**
//! （ペイン内容と同基準。#287 P2-2）。載っていないことは
//! `audit_payloadにパスが混ざらない` と番犬テストが機械検証する。
//!
//! # このモジュールの置き場所
//!
//! HTTP の受け口までここに閉じてあるのは、並行して `remote.rs` を改修している
//! 他の作業とコンフリクトさせないため（#1077 / #1078 / #1080）。`remote.rs` 側の
//! 変更はルータのアーム 1 個・role 表の 1 分岐・IPC を 1 往復する小さなヘルパーだけ。

use crate::remote_auth::DeviceRole;
use serde_json::{json, Value};
use std::path::{Component, Path, PathBuf};

/// ディレクトリ一覧で返すエントリ数の上限（超えたら `truncated` が true）
pub const MAX_ENTRIES: usize = 1000;

/// プレビュー（`/api/files/content`）で返す最大バイト数。
/// これを超えるファイルは本文を返さず「ダウンロードしてください」に倒す
pub const MAX_TEXT_BYTES: u64 = 512 * 1024;

/// ダウンロードの上限。ストリーミングで返すので daemon のメモリは食わないが、
/// スマホ側の事故（数十 GB を掴む）を避けるために上限は設ける
pub const MAX_DOWNLOAD_BYTES: u64 = 512 * 1024 * 1024;

// --- ルート ---

/// ファイルツリーに現に出ているルート 1 件。
///
/// `id` はパスから導く短い不透明値。**URL に絶対パスを載せない**ためで、
/// 秘密ではない（認可は「今のルート一覧に在るか」の照合で行う）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeRoot {
    pub id: String,
    pub path: PathBuf,
    /// 表示名（末尾のフォルダ名）
    pub name: String,
    pub tab: u64,
    pub tab_title: String,
    /// ツリー由来か、全体閲覧の入口か（#1451）
    pub kind: RootKind,
}

/// ローカルのルートの出どころ（#1451）。
///
/// **配下判定の実装は同じ**（`resolve_in_root`）で、違うのは「一覧に載るか」の条件だけ。
/// ここを型で分けておくと、認可の門（`fs` を載せてよい role か）を 1 か所に名指しできる
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RootKind {
    /// tako のファイルツリーに現に出ているフォルダ（#1079。全 role 共通）
    Tree,
    /// ファイルシステム全体の入口（`/`。Windows はドライブごと）。**Manage 以上だけ**
    Fs,
}

impl RootKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tree => "tree",
            Self::Fs => "fs",
        }
    }
}

impl TreeRoot {
    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "name": self.name,
            "tab": self.tab,
            "tab_title": self.tab_title,
            // SSH 先ルート（#1085）と 1 本の一覧に並ぶので、どちら側かを明示する
            "ssh": false,
            // #1451: ツリー由来か全体閲覧の入口か（PWA が節を分けて出す）
            "kind": self.kind.as_str(),
        })
    }
}

/// パスから 12 桁の id を作る（FNV-1a 64bit）。
///
/// 暗号学的強度は要らない: id は秘密ではなく、認可は
/// 「その id が**今の**ルート一覧に在るか」の照合で行うため。
/// 万一衝突しても `roots_from_payload` が接尾辞で分離するので取り違えは起きない
pub fn root_id_of(path: &str) -> String {
    // 切り出し安全: `{:012x}` の 16 進は 12 桁以上の ASCII
    format!("{:012x}", fnv1a64(path.as_bytes()))[..12].to_string()
}

/// FNV-1a 64bit。id（`root_id_of`）と検証子（`content_etag`）が同じ 1 実装を通る。
///
/// 実体は `tako_core::fnv`（#1441 でソケット名も同じ安定ハッシュを使うため寄せた）。
/// 暗号学的強度は**どの用途でも要らない**（理由はそれぞれの doc に書いた）
fn fnv1a64(bytes: &[u8]) -> u64 {
    tako_core::fnv::fnv1a64(bytes)
}

/// tako app の `TreeFolder { action: "roots" }` 応答からルート一覧を組む。
///
/// id が衝突したら（ハッシュ衝突・同一パスが複数タブに出ている）接尾辞で分離する。
/// **同一パスが別タブにも出ている場合は先に出たものだけを残す**
/// （配下のファイルは同じなので、二重に見せる意味がない）
pub fn roots_from_payload(payload: &Value) -> Vec<TreeRoot> {
    let mut out: Vec<TreeRoot> = Vec::new();
    let mut seen_paths: std::collections::HashSet<String> = std::collections::HashSet::new();
    let Some(tabs) = payload["tabs"].as_array() else {
        return out;
    };
    for tab in tabs {
        let tab_id = tab["tab"].as_u64().unwrap_or(0);
        let tab_title = tab["title"].as_str().unwrap_or_default().to_string();
        let Some(roots) = tab["roots"].as_array() else {
            continue;
        };
        for root in roots {
            let Some(path) = root.as_str() else { continue };
            if path.is_empty() || !seen_paths.insert(path.to_string()) {
                continue;
            }
            let base = root_id_of(path);
            let mut id = base.clone();
            let mut n = 1;
            while out.iter().any(|r| r.id == id) {
                id = format!("{base}-{n}");
                n += 1;
            }
            let name = Path::new(path)
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| path.to_string());
            out.push(TreeRoot {
                id,
                path: PathBuf::from(path),
                name,
                tab: tab_id,
                tab_title: tab_title.clone(),
                kind: RootKind::Tree,
            });
        }
    }
    out
}

// --- 拒否の種別 ---

/// 読み出しを断る理由。理由 + 次の一手を日英で返す（#435）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Denial {
    /// 指定された root がツリーに出ていない（消えた / そもそも無い）
    UnknownRoot,
    /// path が絶対パス（POSIX / Windows ドライブ / UNC のいずれか）
    AbsolutePath,
    /// path に `..` が含まれる
    Traversal,
    /// 解決した実体がルートの外（ルート内の symlink が外を指している等）
    EscapesRoot,
    /// 実体が無い
    NotFound,
    /// ディレクトリを期待したのにファイルだった
    NotADirectory,
    /// ファイルを期待したのにディレクトリだった
    NotAFile,
    /// 上限を超える大きさ
    TooLarge,
    /// 読めなかった（権限など）
    Unreadable,
}

impl Denial {
    /// HTTP ステータス。**認可の失敗は必ず 403**（存在の有無を漏らさないため
    /// ツリー外は 404 ではなく 403 に倒す）
    pub fn status(self) -> u16 {
        match self {
            Self::UnknownRoot | Self::AbsolutePath | Self::Traversal | Self::EscapesRoot => 403,
            Self::NotFound => 404,
            Self::NotADirectory | Self::NotAFile => 400,
            Self::TooLarge => 413,
            Self::Unreadable => 500,
        }
    }

    /// 機械可読な種別（PWA の出し分け用）
    pub fn kind(self) -> &'static str {
        match self {
            Self::UnknownRoot => "unknown_root",
            Self::AbsolutePath => "absolute_path",
            Self::Traversal => "traversal",
            Self::EscapesRoot => "escapes_root",
            Self::NotFound => "not_found",
            Self::NotADirectory => "not_a_directory",
            Self::NotAFile => "not_a_file",
            Self::TooLarge => "too_large",
            Self::Unreadable => "unreadable",
        }
    }

    pub fn message_ja(self) -> &'static str {
        match self {
            Self::UnknownRoot => {
                "このフォルダは tako のファイルツリーに出ていません。Mac 側でフォルダを開いてください"
            }
            Self::AbsolutePath => "絶対パスは指定できません。ツリーのルートからの相対パスで指定してください",
            Self::Traversal => "上位フォルダへの参照（..）は指定できません",
            Self::EscapesRoot => "ツリーに出ているフォルダの外は参照できません",
            Self::NotFound => "見つかりません",
            Self::NotADirectory => "フォルダではありません",
            Self::NotAFile => "ファイルではありません",
            Self::TooLarge => "大きすぎるため表示できません。ダウンロードしてください",
            Self::Unreadable => "読み取れませんでした（権限を確認してください）",
        }
    }

    pub fn message_en(self) -> &'static str {
        match self {
            Self::UnknownRoot => {
                "This folder is not shown in tako's file tree. Open it on the Mac first"
            }
            Self::AbsolutePath => {
                "Absolute paths are not allowed; use a path relative to the tree root"
            }
            Self::Traversal => "Parent directory references (..) are not allowed",
            Self::EscapesRoot => "Cannot read outside the folders shown in the tree",
            Self::NotFound => "Not found",
            Self::NotADirectory => "Not a directory",
            Self::NotAFile => "Not a file",
            Self::TooLarge => "Too large to display; download it instead",
            Self::Unreadable => "Could not read it (check permissions)",
        }
    }

    /// エラー応答の本体。`error` は既存 API と同じキー名（PWA が拾う）で daemon の表示言語
    /// （#2365 の続き。以前は常に日本語）、`error_en` は英語
    pub fn to_json(self) -> Value {
        crate::RemoteRefusal::FileDenied(self).kind_body(self.kind())
    }

    /// [`Self::to_json`] の表示言語を明示する形
    pub fn to_json_in(self, lang: tako_core::i18n::Lang) -> Value {
        crate::RemoteRefusal::FileDenied(self).kind_body_in(lang, self.kind())
    }
}

// --- 純粋関数: 相対パスの形の検査（FS に触らない） ---

/// `path` パラメータの形を検査する。**ホスト OS に依存しない**ので
/// macOS 上から Windows 形の攻撃文字列も総当たりで検査できる。
///
/// `/` と `\` の**両方**を区切りとして扱い、どちらかの区切りで `..` になる形を落とす。
/// POSIX では `a\..\b` は traversal ではない（`\` はただの文字）が、
/// 「拒否しすぎる」側は安全で、両 OS で同じ答えになる利点が大きい
/// （代償: `\` や `C:` を名前に含む POSIX のファイルはリモートから開けない）。
///
/// ドライブらしい形は**先頭だけでなく全コンポーネント**で落とす:
/// `PathBuf::push` は Windows で prefix つきの断片を渡すと**それまでのパスを捨てる**ので、
/// `a/C:/x` を素通しにするとルートの外へ出られる（最後の配下判定でも捕まるが、
/// 認可を 1 層に頼らない）
pub fn check_relative_shape(rel: &str) -> Result<(), Denial> {
    if rel.is_empty() {
        return Ok(());
    }
    // NUL・制御文字はパスとして扱わない（ログ・ヘッダ汚染も防ぐ）
    if rel.chars().any(|c| c.is_control()) {
        return Err(Denial::Traversal);
    }
    // POSIX 絶対 / Windows UNC
    if rel.starts_with('/') || rel.starts_with('\\') {
        return Err(Denial::AbsolutePath);
    }
    for part in rel.split(['/', '\\']) {
        if part == ".." {
            return Err(Denial::Traversal);
        }
        // Windows ドライブ（`C:` / `c:x`）。ホスト OS に関係なく落とす
        let b = part.as_bytes();
        if b.len() >= 2 && b[1] == b':' && b[0].is_ascii_alphabetic() {
            return Err(Denial::AbsolutePath);
        }
    }
    Ok(())
}

/// `target` が `root` の**配下**かを判定する純粋関数。
///
/// 文字列の前方一致では `/a/bc` が `/a/b` の配下に見えてしまうので、
/// `Path::starts_with`（コンポーネント単位の比較）を使う
pub fn is_within(root: &Path, target: &Path) -> bool {
    target == root || target.starts_with(root)
}

/// 解決済みのパス（ルート配下であることが確認済み）
#[derive(Debug, Clone)]
pub struct Resolved {
    /// 実体の絶対パス（canonicalize 済み）
    pub path: PathBuf,
    /// ルートからの相対パス（`/` 区切りに正規化。応答と PWA の表示に使う）
    pub rel: String,
    /// 由来のルート
    pub root_id: String,
    /// ルートの表示名（パンくずに出す。**絶対パスは応答に載せない**）
    pub root_name: String,
    /// ルートの canonical パス。配下判定の基準をここに持っておく
    /// （相対パスの深さから逆算すると、深さの数え方を間違えた瞬間に
    /// 「ルートの外を配下と見なす」壊れ方をする）
    pub root_canon: PathBuf,
    /// ツリー由来か全体閲覧か（#1451。応答と一覧の見せ方が変わる）
    pub root_kind: RootKind,
}

/// ルート一覧から `root_id` を引き、`rel` を配下のパスとして解決する。
///
/// **認可はここが正**。呼び出し側は必ずこれを通す
pub fn resolve_in_root(roots: &[TreeRoot], root_id: &str, rel: &str) -> Result<Resolved, Denial> {
    let root = roots
        .iter()
        .find(|r| r.id == root_id)
        .ok_or(Denial::UnknownRoot)?;
    check_relative_shape(rel)?;

    // ルート自身も canonicalize する（ルートが symlink でも両辺の基準を揃える）。
    // ルートが消えていれば「ツリーに出ていない」と同じ扱い
    let root_canon = root.path.canonicalize().map_err(|_| Denial::UnknownRoot)?;

    let mut joined = root_canon.clone();
    for part in rel.split(['/', '\\']) {
        if part.is_empty() || part == "." {
            continue;
        }
        joined.push(part);
    }

    // canonicalize が symlink を解決する。ここで外を指していれば落ちる
    let target = joined.canonicalize().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => Denial::NotFound,
        std::io::ErrorKind::PermissionDenied => Denial::Unreadable,
        _ => Denial::NotFound,
    })?;
    if !is_within(&root_canon, &target) {
        return Err(Denial::EscapesRoot);
    }

    let rel_norm = target
        .strip_prefix(&root_canon)
        .map(|p| {
            p.components()
                .filter_map(|c| match c {
                    Component::Normal(s) => Some(s.to_string_lossy().to_string()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("/")
        })
        .unwrap_or_default();

    Ok(Resolved {
        path: target,
        rel: rel_norm,
        root_id: root.id.clone(),
        root_name: root.name.clone(),
        root_canon,
        root_kind: root.kind,
    })
}

// --- ディレクトリ一覧 ---

/// 1 エントリの JSON を組む。`symlink` は symlink_metadata で判定する
/// （リンク自身の種別を出す。開いたときの認可は `resolve_in_root` が別途行う）。
///
/// `check_escape` が false のときは「ルートの外を指す symlink」の判定を**省く**。
/// 全体閲覧（`fs` ルート = `/`）では配下判定が常に真なので、省いても答えは変わらず、
/// エントリ 1 件あたりの `canonicalize`（1 回）が丸ごと消える（#1451）
fn entry_json(name: &str, dir_path: &Path, root_canon: &Path, check_escape: bool) -> Value {
    let full = dir_path.join(name);
    let link_meta = full.symlink_metadata().ok();
    let is_symlink = link_meta
        .as_ref()
        .is_some_and(|m| m.file_type().is_symlink());
    // ルートの外を指す symlink は開けない（`resolve_in_root` が 403 にする）。
    // 一覧の時点で印を付けておくと、PWA が「押しても 403」の行を避けられる
    let escapes = check_escape
        && is_symlink
        && !full
            .canonicalize()
            .is_ok_and(|target| is_within(root_canon, &target));
    // symlink はリンク先の種別で「開けるか」が決まるので metadata（follow）で見る
    let meta = full.metadata().ok();
    // #1451: metadata が引けないのは「権限が無い / リンクが切れている」で、
    // **全体閲覧では普通に起きる**（`/private/var/db` 配下など）。
    // 黙って 0 バイト・更新日時なしの行として混ぜず、読めなかったことを印にする。
    // リンク自身の情報（symlink_metadata）は取れているなら「壊れたリンク」と分かる
    let unreadable = meta.is_none();
    let is_dir = meta
        .as_ref()
        .map(|m| m.is_dir())
        // リンク先を辿れないときはリンク自身の種別へ落とす（辿れる形で出さない）
        .unwrap_or_else(|| link_meta.as_ref().is_some_and(|m| m.is_dir()));
    let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
    let modified = meta
        .as_ref()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs());
    json!({
        "name": name,
        "dir": is_dir,
        "size": if is_dir || unreadable { Value::Null } else { json!(size) },
        "modified": modified,
        "symlink": is_symlink,
        "escapes_root": escapes,
        "hidden": name.starts_with('.'),
        "unreadable": unreadable,
    })
}

/// ディレクトリの中身を返す。並びは**フォルダ先 → 名前順**（サイドバーと同じ感覚）。
///
/// # 実体を問う回数を件数で抑える（#1451）
///
/// 旧実装は**全件**に `symlink_metadata` + `canonicalize` + `metadata`（1 件 3 回）を
/// 掛けてから [`MAX_ENTRIES`] 件へ切っていた。ツリー配下では滅多に当たらなかったが、
/// 全体閲覧では `/usr/share/man/man3` のような**万単位のディレクトリ**を普通に開く。
/// **切ってから実体を問う**ので、問い合わせ回数は件数に関わらず上限で頭打ちになる。
///
/// 並べ替えの順序は変わらない: 名前順は名前だけで決まり、フォルダ先送りは
/// 「切ったあとの 1000 件」の中での並べ替えなので、旧実装の「全件をフォルダ先送りしてから
/// 1000 件」とは**切り取られる集合が変わる**。名前順で先頭 1000 件を見せる方が
/// 「どこまで見えているか」が利用者に分かる（フォルダだけが先に全部来ると、
/// 名前で探している人には途中が消えたように見える）
pub fn list_directory(resolved: &Resolved) -> Result<Value, Denial> {
    let meta = resolved.path.metadata().map_err(|_| Denial::Unreadable)?;
    if !meta.is_dir() {
        return Err(Denial::NotADirectory);
    }
    // 失敗（権限が無い / 途中で消えた）は**必ず理由へ変換する**。
    // ここを `let Ok(..) else { 空の一覧 }` にすると、読めないフォルダが
    // **空のフォルダに見える**（#1451 の番犬が実測で見逃した形。#1399 系の無言禁止）
    let read = std::fs::read_dir(&resolved.path).map_err(|_| Denial::Unreadable)?;
    let mut names: Vec<String> = read
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    // キーの生成は 1 要素 1 回にする（比較ごとに String を作らない）
    names.sort_by_cached_key(|a| a.to_lowercase());

    let truncated = names.len() > MAX_ENTRIES;
    names.truncate(MAX_ENTRIES);

    // 全体閲覧のルートは配下判定が常に真なので、外を指す symlink の検査を省く
    let check_escape = resolved.root_kind != RootKind::Fs;
    let mut entries: Vec<Value> = names
        .iter()
        .map(|n| entry_json(n, &resolved.path, &resolved.root_canon, check_escape))
        .collect();
    entries.sort_by_key(|e| !e["dir"].as_bool().unwrap_or(false));

    Ok(json!({
        "root": resolved.root_id,
        "root_name": resolved.root_name,
        "root_kind": resolved.root_kind.as_str(),
        "path": resolved.rel,
        "entries": entries,
        "truncated": truncated,
        // #1451: 全体閲覧のときだけ絶対パスを載せる（ショートカット登録の宛先）。
        // ツリー由来のルートでは**載せない**: #1079 は「ルート名 + 相対パス」しか
        // 見せない設計で、絶対パスを配ると全体閲覧を許していない端末にも
        // ディスク上の位置が漏れる。OS ごとの区切りを JS で組ませないための値でもある
        "abs": match resolved.root_kind {
            RootKind::Fs => json!(resolved.path.to_string_lossy()),
            RootKind::Tree => Value::Null,
        },
    }))
}

// --- ファイル本文 ---

/// テキストとして読めたか / バイナリか
pub struct FileContent {
    pub text: Option<String>,
    pub size: u64,
    pub binary: bool,
}

/// プレビュー用の本文を読む。UTF-8 として解釈できなければ `binary` に倒す
/// （画像・PDF は PWA が download 経由で開く）
pub fn read_content(resolved: &Resolved) -> Result<FileContent, Denial> {
    let meta = resolved.path.metadata().map_err(|_| Denial::Unreadable)?;
    if meta.is_dir() {
        return Err(Denial::NotAFile);
    }
    let size = meta.len();
    if size > MAX_TEXT_BYTES {
        return Ok(FileContent {
            text: None,
            size,
            binary: false,
        });
    }
    let bytes = std::fs::read(&resolved.path).map_err(|e| match e.kind() {
        std::io::ErrorKind::PermissionDenied => Denial::Unreadable,
        std::io::ErrorKind::NotFound => Denial::NotFound,
        _ => Denial::Unreadable,
    })?;
    // NUL を含む = テキストとして出さない（端末・DOM の汚染を避ける）
    if bytes.contains(&0) {
        return Ok(FileContent {
            text: None,
            size,
            binary: true,
        });
    }
    // UTF-8 として解釈できたときだけ本文にする（複製せずそのまま String へ移す）
    match String::from_utf8(bytes) {
        Ok(text) => Ok(FileContent {
            text: Some(text),
            size,
            binary: false,
        }),
        Err(_) => Ok(FileContent {
            text: None,
            size,
            binary: true,
        }),
    }
}

/// content API の応答を組む。
///
/// `etag` は**書き込みで返してもらう検証子**（#1084）。本文を返せなかったとき
/// （バイナリ・大きすぎる）は付けない = 検証子が無いものは書き込めない
pub fn content_payload(resolved: &Resolved, content: &FileContent) -> Value {
    json!({
        "root": resolved.root_id,
        "root_name": resolved.root_name,
        "root_kind": resolved.root_kind.as_str(),
        "path": resolved.rel,
        "size": content.size,
        "binary": content.binary,
        "truncated": content.text.is_none() && !content.binary,
        "text": content.text,
        "etag": content.text.as_ref().map(|t| content_etag(t.as_bytes())),
        // ローカルのファイルは SSH 先と違って「相手が落ちている」状態が無い
        "ssh": false,
    })
}

/// ダウンロード対象として開く。上限を超えていれば断る
pub fn open_for_download(resolved: &Resolved) -> Result<(std::fs::File, u64), Denial> {
    let meta = resolved.path.metadata().map_err(|_| Denial::Unreadable)?;
    if meta.is_dir() {
        return Err(Denial::NotAFile);
    }
    if meta.len() > MAX_DOWNLOAD_BYTES {
        return Err(Denial::TooLarge);
    }
    let file = std::fs::File::open(&resolved.path).map_err(|e| match e.kind() {
        std::io::ErrorKind::PermissionDenied => Denial::Unreadable,
        std::io::ErrorKind::NotFound => Denial::NotFound,
        _ => Denial::Unreadable,
    })?;
    Ok((file, meta.len()))
}

/// `Content-Disposition` の値を組む。
///
/// ファイル名は**ヘッダに載せる前に必ずここを通す**: 生の名前には改行・引用符・
/// 非 ASCII が入りうるので、ASCII 側は安全な文字だけに落とし、
/// 本来の名前は RFC 5987 の `filename*`（UTF-8 パーセント符号化）で渡す
pub fn content_disposition(file_name: &str) -> String {
    disposition_header("attachment", file_name)
}

/// その場で見せるときの `Content-Disposition`（#1472）。
///
/// `attachment` のままだと `<img>` / `<video>` の src に使えない端末がある。
/// **綴りの組み立ては [`content_disposition`] と同じ 1 実装**（名前の逃がし方を
/// 2 通り持たない）で、変わるのは先頭の語だけ
pub fn content_disposition_inline(file_name: &str) -> String {
    disposition_header("inline", file_name)
}

fn disposition_header(kind: &str, file_name: &str) -> String {
    let ascii: String = file_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let ascii = if ascii.trim_matches('_').is_empty() {
        "download".to_string()
    } else {
        ascii
    };
    let encoded: String = file_name
        .as_bytes()
        .iter()
        .map(|b| {
            if b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_') {
                (*b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect();
    format!("{kind}; filename=\"{ascii}\"; filename*=UTF-8''{encoded}")
}

// ============================================================================
// 部分取得（Range。#1472）
// ============================================================================

/// `Range` ヘッダの解釈結果（**純粋関数の戻り**。I/O をしない）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RangeSpec {
    /// ヘッダが無い / 解釈できない / 複数範囲 → 全体を 200 で返す
    Whole,
    /// `bytes=start-end`（両端を含む・0 起点）→ 206
    Part { start: u64, end: u64 },
    /// 範囲が実体の外 → 416
    Unsatisfiable,
}

/// `Range: bytes=…` を解く（**この 1 実装だけが Range を読む**）。
///
/// 足した理由は #1472: スマホの `<video>` は**まずシークのために部分取得を投げる**
/// （Safari は `bytes=0-1` を撃って `206` が返らないと再生に進まない）。
/// 配信経路は増やさず、既存の `/api/files/download` が同じ認可のまま部分でも返せるようにする。
///
/// 決め事（RFC 7233）:
/// - 単位が `bytes` でない・複数範囲（`,`）・綴りが壊れている → **`Whole`**
///   （Range は「無視してよい」ヘッダなので、断るより全体を返すほうが安全）
/// - `a-b` は両端を含む。`b` が実体を超えたら末尾へ丸める
/// - `a-` は末尾まで。`-n` は**末尾 n バイト**
/// - 始点が実体の外・`-0`・長さ 0 の実体 → `Unsatisfiable`（416）
pub fn parse_range(header: Option<&str>, total: u64) -> RangeSpec {
    let Some(raw) = header else {
        return RangeSpec::Whole;
    };
    let raw = raw.trim();
    let Some(rest) = raw
        .get(..6)
        .filter(|p| p.eq_ignore_ascii_case("bytes="))
        // 切り出し安全: 先頭 6 バイトは直前で確かめた ASCII の `bytes=`
        .map(|_| &raw[6..])
    else {
        return RangeSpec::Whole;
    };
    // 複数範囲は multipart/byteranges が要るので受けない（無視して全体を返す）
    if rest.contains(',') {
        return RangeSpec::Whole;
    }
    let spec = rest.trim();
    let Some((first, last)) = spec.split_once('-') else {
        return RangeSpec::Whole;
    };
    let (first, last) = (first.trim(), last.trim());
    if total == 0 {
        // 長さ 0 の実体はどんな範囲も満たせない
        return RangeSpec::Unsatisfiable;
    }
    if first.is_empty() {
        // 末尾 n バイト
        let Ok(n) = last.parse::<u64>() else {
            return RangeSpec::Whole;
        };
        if n == 0 {
            return RangeSpec::Unsatisfiable;
        }
        return RangeSpec::Part {
            start: total.saturating_sub(n),
            end: total - 1,
        };
    }
    let Ok(start) = first.parse::<u64>() else {
        return RangeSpec::Whole;
    };
    if start >= total {
        return RangeSpec::Unsatisfiable;
    }
    let end = if last.is_empty() {
        total - 1
    } else {
        match last.parse::<u64>() {
            Ok(e) => e.min(total - 1),
            Err(_) => return RangeSpec::Whole,
        }
    };
    if end < start {
        return RangeSpec::Unsatisfiable;
    }
    RangeSpec::Part { start, end }
}

// ============================================================================
// 競合検知の検証子（#1084。リモート刷新 柱 3-F）
// ============================================================================

/// 内容から作る検証子（HTTP の ETag 相当）。読み出しの応答に載せ、
/// 書き込みでは**それをそのまま返してもらう**ことで「スマホが読んだ時点から
/// 中身が変わっていないか」を判定する。
///
/// # なぜスマホに計算させないか
///
/// 指紋をスマホ側で作る形にすると、同じ算法を JavaScript と Rust の両方へ
/// 実装することになり、**片方だけ壊れたときに「競合を見落とす」側へ倒れる**。
/// daemon が作った値を預けて返させるだけなら算法は Rust の中で完結し、
/// 変えたいときも 1 箇所で済む。
///
/// # なぜ暗号学的ハッシュでないか
///
/// これが守るのは「他の誰かの変更を**うっかり**踏み潰さないこと」で、偽造への
/// 耐性は要らない: 検証子を偽れる端末は Interact 以上なので、そもそも本文に
/// 何を書いても通る（偽造で新たに得られる権限が無い）。必要なのは
/// **偶然の一致が起きないこと**だけなので、長さと 64bit の内容ハッシュを併記する
pub fn content_etag(bytes: &[u8]) -> String {
    format!("{}-{:016x}", bytes.len(), fnv1a64(bytes))
}

// ============================================================================
// 全体閲覧のルート（#1451）
// ============================================================================
//
// # 設計: 新しい読み出し経路を作らず、**ルートを 1 件足すだけ**にした
//
// 既存の読み出し・編集・ダウンロードはすべて `?root=<id>&path=<相対>` の形で、
// 認可は [`resolve_in_root`] の 1 実装が正。ここへ「`/` を指すルート」を足すと、
// プレビュー（#1079）/ 編集（#1084）/ pending・push（#1085）が**分岐を 1 つも
// 増やさずにそのまま効く**。`/api/fs?path=<絶対パス>` を新設する案は、
// content / download / PUT / pending / push を全部二重化することになり、
// 「認可は #1079 の 1 実装をそのまま通す」（脅威モデルの明文）を壊すので採らない。
//
// # 認可の門はここ 1 か所
//
// 門は [`allows_full_browse`]（role + A/B）だけで、**`fs` ルートを一覧に載せるか**を
// 決める。載っていなければ `resolve_in_root` が `UnknownRoot` で 403 にするので、
// id を推測して直接叩いても通らない（id は秘密ではなく、認可は一覧との照合で行う）。

/// 全体閲覧のルート id（unix の `/`）。
///
/// ローカルのツリールート id は 12 桁の 16 進、SSH は `s-` 接頭辞なので、
/// **`fs` はどちらとも構造的に衝突しない**（`s` も `fs` の 2 文字目も 16 進に無い）。
/// Windows はドライブごとに `fs-c` / `fs-d` と枝番を付ける
pub const FS_ROOT_ID: &str = "fs";

/// 全体閲覧を許す最低 role（**この定数が認可の正**）。
///
/// 画面の閲覧（Observe）や「ツリーに出ているものを読む」（Interact）と違い、
/// 全体閲覧は**そのユーザーが読めるものすべて**を tailnet 越しに配れる。
/// 危険度は close / resize（= 実質シェルアクセス）と同じ強さなので Manage に置く。
/// role 昇格は Mac 画面の GUI でしか行えない（FR-6.5）ので、
/// 「全体を読める端末 = Mac 所有者がその場で manage を押した端末」が構造で保たれる
pub const FULL_BROWSE_ROLE: DeviceRole = DeviceRole::Manage;

/// #1451 の A/B。`TAKO_1451_LEGACY=1` で**同一バイナリのまま** #1079 の挙動へ戻す
/// （全体閲覧の入口もショートカットも一覧に出ない = ツリー配下だけが見える）
pub fn legacy_1451() -> bool {
    static LEGACY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *LEGACY.get_or_init(|| std::env::var("TAKO_1451_LEGACY").map(|v| v == "1") == Ok(true))
}

/// 全体閲覧を許すか（**純粋関数**。env を読まないので両アームを 1 プロセスで検査できる）
pub fn allows_full_browse(role: DeviceRole, legacy: bool) -> bool {
    !legacy && role >= FULL_BROWSE_ROLE
}

/// `id` が全体閲覧のルートか
pub fn is_fs_root_id(root_id: &str) -> bool {
    root_id == FS_ROOT_ID || root_id.starts_with(&format!("{FS_ROOT_ID}-"))
}

/// 全体閲覧のルート 1 件を組む（**純粋関数**。存在確認は呼び出し側）
fn fs_root_entry(id: String, path: PathBuf, name: String) -> TreeRoot {
    TreeRoot {
        id,
        path,
        name,
        // ツリーのタブに属さない（画面のどのタブでもない）ことを 0 で表す
        tab: 0,
        tab_title: String::new(),
        kind: RootKind::Fs,
    }
}

/// 全体閲覧の入口。unix は `/` の 1 件、Windows は**実在するドライブ**ごと。
///
/// Windows でドライブを列挙するのは、`C:\` だけに固定すると外付け・ネットワーク
/// ドライブが見えないため（`\\?\` の UNC は対象外 = `check_relative_shape` が落とす）
pub fn fs_roots() -> Vec<TreeRoot> {
    #[cfg(windows)]
    {
        let mut out = Vec::new();
        for letter in b'a'..=b'z' {
            let ch = letter as char;
            let path = PathBuf::from(format!("{}:\\", ch.to_ascii_uppercase()));
            if path.is_dir() {
                out.push(fs_root_entry(
                    format!("{FS_ROOT_ID}-{ch}"),
                    path.clone(),
                    path.to_string_lossy().to_string(),
                ));
            }
        }
        out
    }
    #[cfg(not(windows))]
    {
        vec![fs_root_entry(
            FS_ROOT_ID.to_string(),
            PathBuf::from("/"),
            "/".to_string(),
        )]
    }
}

/// ツリーのルートに全体閲覧の入口を**足すかどうか**を決める 1 か所（= 認可の門）。
///
/// 足す側に倒す条件は [`allows_full_browse`] だけ。ここを通さずに `fs` ルートを
/// 組む経路が生えたら番犬（`issue1451_full_fs_watchdog`）が落とす
pub fn local_roots_for(role: DeviceRole, legacy: bool, tree: Vec<TreeRoot>) -> Vec<TreeRoot> {
    let mut out = tree;
    if allows_full_browse(role, legacy) {
        out.extend(fs_roots());
    }
    out
}

// ============================================================================
// SSH 先のルート（#1085。リモート刷新 柱 3-G）
// ============================================================================

/// SSH 先ルートの id 接頭辞。
///
/// ローカルのルート id は 16 進数（+ 衝突時の `-N`）なので `s` で始まることは無く、
/// **id を見ただけでどちら側かが決まる**。取り違えて別の側の認可を使う形にしない
pub const SSH_ID_PREFIX: &str = "s-";

/// `remote-folder open` 済みの SSH 先フォルダ 1 件（ツリーに出ているリモートルート）。
///
/// ローカルの [`TreeRoot`] と対で、**どちらも「Mac の画面に現に出ているもの」**が
/// 認可の正。SSH 側の一覧は `RemoteFolder { action: "list" }` を毎リクエスト引くので、
/// Mac 側でフォルダを閉じればその瞬間に読めなくなる
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshRoot {
    pub id: String,
    pub host: String,
    /// リモート側の絶対パス（Windows の相手は `/C:/Users/...` の形で来る）
    pub path: String,
    /// 表示名（末尾のフォルダ名）
    pub name: String,
    pub tab: u64,
    pub tab_title: String,
    /// ControlMaster が生きているか（#919 の `connected`。false = 切断中）
    pub connected: bool,
    /// ツリー側の読み込み状態（loaded / loading / pending / error: … / なし）
    pub state: Option<String>,
    /// ローカルルートの前か後ろか（#1041。`leading` / `trailing`）。
    /// **並び規則は app の答えをそのまま使う**（daemon 側で二重に決めない）
    pub placement: Option<String>,
}

impl SshRoot {
    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "name": self.name,
            "tab": self.tab,
            "tab_title": self.tab_title,
            // ここから下が SSH 先ルートだけに付く（PWA はこれでバッジを出す）
            "ssh": true,
            "host": self.host,
            "connected": self.connected,
            "state": self.state,
        })
    }
}

/// ホストとリモートパスから id を作る
pub fn ssh_root_id_of(host: &str, path: &str) -> String {
    let key = format!("{host}\u{0}{path}");
    format!(
        "{SSH_ID_PREFIX}{}",
        // 切り出し安全: `{:012x}` の 16 進は 12 桁以上の ASCII
        &format!("{:012x}", fnv1a64(key.as_bytes()))[..12]
    )
}

/// `RemoteFolder { action: "list" }` の応答から SSH 先ルート一覧を組む。
///
/// 同じ (host, path) が複数タブに出ていたら**先に出たものだけ**を残す
/// （配下は同じなので二重に見せる意味がない。[`roots_from_payload`] と同じ方針）
pub fn ssh_roots_from_payload(payload: &Value) -> Vec<SshRoot> {
    let mut out: Vec<SshRoot> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let Some(tabs) = payload["tabs"].as_array() else {
        return out;
    };
    for tab in tabs {
        let tab_id = tab["tab"].as_u64().unwrap_or(0);
        let tab_title = tab["title"].as_str().unwrap_or_default().to_string();
        let Some(folders) = tab["remote_folders"].as_array() else {
            continue;
        };
        for folder in folders {
            let (Some(host), Some(path)) = (folder["host"].as_str(), folder["path"].as_str())
            else {
                continue;
            };
            if host.is_empty() || path.is_empty() {
                continue;
            }
            let key = format!("{host}\u{0}{path}");
            if !seen.insert(key) {
                continue;
            }
            let base = ssh_root_id_of(host, path);
            let mut id = base.clone();
            let mut n = 1;
            while out.iter().any(|r| r.id == id) {
                id = format!("{base}-{n}");
                n += 1;
            }
            out.push(SshRoot {
                id,
                host: host.to_string(),
                path: path.to_string(),
                name: tako_core::remote_fs::base_name(path),
                tab: tab_id,
                tab_title: tab_title.clone(),
                connected: folder["connected"].as_bool().unwrap_or(false),
                state: folder["state"].as_str().map(str::to_string),
                placement: folder["placement"].as_str().map(str::to_string),
            });
        }
    }
    out
}

/// SSH 先の解決済みパス（開いているリモートルートの配下であることが確認済み）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshResolved {
    pub root_id: String,
    pub root_name: String,
    pub host: String,
    /// リモート側の絶対パス（ルート + 相対パス）
    pub path: String,
    /// ルートからの相対パス（`/` 区切り）
    pub rel: String,
    pub connected: bool,
}

/// SSH 先ルートの配下として `rel` を解決する。
///
/// # 何で閉じているか（ローカルとの違い）
///
/// ローカル（[`resolve_in_root`]）は `canonicalize` で**実体**を見て配下判定できるが、
/// リモートには安く実体を問う手段が無い（sftp の 1 往復が増える）。ここでは
/// ①[`check_relative_shape`] が絶対パス・`..`・制御文字を落とし
/// ②残った要素を 1 つずつ継ぐ、の 2 段で**文字列として**ルート配下に閉じる。
///
/// **相手側の symlink がルートの外を指している場合は追える**（追わない手段が無い）。
/// これは Mac のツリー自身が同じホストに対して持っている権限と同じで、
/// 受容するリスクとして `.agent/threat-model-remote.md` に明記してある。
/// 書き込み側はさらに #966 が「開いた記録が無ければ書かない」で閉じている
pub fn resolve_in_ssh_root(
    roots: &[SshRoot],
    root_id: &str,
    rel: &str,
) -> Result<SshResolved, Denial> {
    let root = roots
        .iter()
        .find(|r| r.id == root_id)
        .ok_or(Denial::UnknownRoot)?;
    check_relative_shape(rel)?;
    let parts: Vec<&str> = rel
        .split(['/', '\\'])
        .filter(|p| !p.is_empty() && *p != ".")
        .collect();
    let mut path = root.path.clone();
    for part in &parts {
        path = tako_core::remote_fs::join_remote(&path, part);
    }
    Ok(SshResolved {
        root_id: root.id.clone(),
        root_name: root.name.clone(),
        host: root.host.clone(),
        path,
        rel: parts.join("/"),
        connected: root.connected,
    })
}

/// 要求されたルートがローカルか SSH 先か（id の接頭辞で決まる）
pub fn is_ssh_root_id(root_id: &str) -> bool {
    root_id.starts_with(SSH_ID_PREFIX)
}

// --- role（経路の宣言表。#1451 で #1449 の作法へ揃えた） ---
//
// # なぜ表にするのか
//
// #1079 は接頭辞一致（`/api/files/` で始まれば Interact）で role を決めていた。
// これは「読み出しだけ」のあいだは十分だったが、#1451 でショートカットの
// **編集**（Manage）が同じ接頭辞の下に生えるので、接頭辞のままだと
// **新しい経路が黙って Interact へ緩む**。#1449 が `LAUNCH_ROUTES` で塞いだのと
// 同じ壊れ方（#1405: 未知の経路が弱い role へこぼれる）なので、同じ形にする。
//
// - [`required_role_for`] はこの表から引く（= 表が実際の認可を決める）
// - 番犬 `tests/issue1451_full_fs_watchdog.rs` が「PWA（`files.jsx`）が呼ぶ
//   `/api/files…` がすべてこの表に在るか」をソース走査で照合する
//
// **表に無い呼び口が生えたら CI が落ちる。**

/// ファイル API の経路 1 本の宣言
#[derive(Debug, Clone, Copy)]
pub struct FileRoute {
    /// HTTP メソッド
    pub method: &'static str,
    /// 具体形のパス（docs・番犬・テストが使う）
    pub path: &'static str,
    /// 必要な role
    pub role: DeviceRole,
    /// 監査ログへ残す種別（`audit_payload` の `kind`）。読み出しは複数種別を
    /// 出し分けるので代表値
    pub audit_kind: &'static str,
}

/// 経路表（**正本**）。
///
/// 読み出し（#1079 / #1084 / #1085）は Interact 据え置きで、
/// **全体閲覧の可否は role ではなく「`fs` ルートを一覧に載せるか」**（[`allows_full_browse`]）が決める。
/// 2 段にしてあるのは、interact 端末が #1079 と同じ範囲を今までどおり読めることを保つため。
///
/// ショートカットは読み書きとも **Manage**: 絶対パスは画面に映らない在庫情報で、
/// 全体閲覧ができない端末へ配る理由が無い（#1080 で `~/.ssh/config` の Host 一覧を
/// GET でも Manage にしたのと同じ判断）
pub const FILE_ROUTES: &[FileRoute] = &[
    FileRoute {
        method: "GET",
        path: "/api/files",
        role: DeviceRole::Interact,
        audit_kind: "list",
    },
    FileRoute {
        method: "GET",
        path: "/api/files/content",
        role: DeviceRole::Interact,
        audit_kind: "content",
    },
    FileRoute {
        method: "PUT",
        path: "/api/files/content",
        role: DeviceRole::Interact,
        audit_kind: "write",
    },
    FileRoute {
        method: "GET",
        path: "/api/files/download",
        role: DeviceRole::Interact,
        audit_kind: "download",
    },
    FileRoute {
        method: "GET",
        path: "/api/files/pending",
        role: DeviceRole::Interact,
        audit_kind: "pending",
    },
    FileRoute {
        method: "POST",
        path: "/api/files/push",
        role: DeviceRole::Interact,
        audit_kind: "push",
    },
    FileRoute {
        method: "GET",
        path: "/api/files/shortcuts",
        role: DeviceRole::Manage,
        audit_kind: "shortcuts",
    },
    FileRoute {
        method: "POST",
        path: "/api/files/shortcuts",
        role: DeviceRole::Manage,
        audit_kind: "shortcut_add",
    },
    FileRoute {
        method: "DELETE",
        path: "/api/files/shortcuts",
        role: DeviceRole::Manage,
        audit_kind: "shortcut_remove",
    },
];

/// このモジュールが受け持つパスか（メソッドを問わない）
pub fn owns_path(path: &str) -> bool {
    FILE_ROUTES.iter().any(|r| r.path == path)
}

/// このモジュールが受け持つパスの必要 role を返す（担当外なら None）。
///
/// **読み出しでも Interact 以上**にしてある（#1079）: 画面の閲覧（Observe）と、
/// ファイルの中身を丸ごと持ち出せることは危険度が別物なので、
/// Mac 側で明示的に昇格した端末にだけ許す。
///
/// メソッドを見るのは #1451 から: 同じパスでも読み（Interact）と
/// ショートカットの編集（Manage）で必要な強さが違う。
/// **表に無いメソッドはこのモジュールの担当外**として `None` を返すので、
/// `remote.rs` 側の「未知の POST は Manage」が従来どおり最後の網になる
pub fn required_role_for_method(method: &str, path: &str) -> Option<DeviceRole> {
    if let Some(role) = FILE_ROUTES
        .iter()
        .find(|r| r.method.eq_ignore_ascii_case(method) && r.path == path)
        .map(|r| r.role)
    {
        return Some(role);
    }
    // **表に無い `/api/files…` は安全側（Manage）へ落とす**。
    // #1079 は接頭辞一致で Interact を返していたので、表へ移した拍子に
    // 「未知の GET が Observe へこぼれる」（#1405）を作らないための床。
    // 受け口が無いので実際には 404 になるが、認可を先に通すことで
    // **将来ここへハンドラを足した人が role を宣言し忘れても弱くならない**
    if path == FILES_PREFIX || path.starts_with(&format!("{FILES_PREFIX}/")) {
        return Some(DeviceRole::Manage);
    }
    None
}

/// ファイル API の接頭辞（床の判定と番犬が使う）
pub const FILES_PREFIX: &str = "/api/files";

/// パスだけで引く下限（`remote.rs` のルータが「このモジュールへ渡すか」を決めるのに使う）。
///
/// **表にあるメソッドのうち最も弱い role** を返す。強い方を返すと、
/// 読み出ししかしない端末が一覧すら引けなくなる
pub fn required_role_for(path: &str) -> Option<DeviceRole> {
    let from_table = FILE_ROUTES
        .iter()
        .filter(|r| r.path == path)
        .map(|r| r.role)
        .min();
    from_table.or_else(|| {
        (path == FILES_PREFIX || path.starts_with(&format!("{FILES_PREFIX}/")))
            .then_some(DeviceRole::Manage)
    })
}

/// このモジュールが受け持つ**書き込み系**のパス（`PUT` / `POST` / `DELETE`）。
///
/// `remote.rs` の `required_role` は「未知の POST は Manage」で安全側に倒しており、
/// その規則を崩さないために**表から導く**（接頭辞一致にすると、将来足した
/// `/api/files/*` の POST が意図せず Interact へ緩む）
pub fn is_write_path(path: &str) -> bool {
    FILE_ROUTES
        .iter()
        .any(|r| r.path == path && !r.method.eq_ignore_ascii_case("GET"))
}

// ============================================================================
// 書き込みが通らなかった理由（#1084 / #1085）
// ============================================================================

/// 書き込みの失敗。[`Denial`] と違って**動的な詳細**（リモートのエラー本文・
/// 退避の有無）を持てる。
///
/// 応答のキーは読み出し側（[`Denial::to_json`]）と揃えてあるので、PWA は
/// `kind` の分岐 1 本でどちらの失敗も扱える
#[derive(Debug, Clone)]
pub struct WriteFailure {
    pub status: u16,
    /// 機械可読な種別。**呼び出し側の固定文字列だけ**（監査の種別と同じ規約で、
    /// パスやファイル名が種別として応答へ混ざる形を型で禁じる）
    pub kind: &'static str,
    /// 理由（文は `RemoteRefusal` の日英の対）。本文の `error` は daemon の表示言語・`error_en` は英語で
    /// 組み、中の詳細（app / リモート側の文・固定の理由）は作った時点の表示言語の文のまま両方へ入る
    /// （日本語表示は修正前とバイト一致。#2365 の続き。以前は日英の文を持ち `error` は常に日本語）
    pub reason: crate::RemoteRefusal,
    /// 応答へ足す追加フィールド（`pending` など）。
    /// `Option` にしてあるのは **`Result` の Err 側を小さく保つため**
    /// （`Result<Value, WriteFailure>` を返す関数が多く、大きいと clippy が咎める）
    pub extra: Option<Box<Value>>,
}

impl WriteFailure {
    fn new(status: u16, kind: &'static str, reason: crate::RemoteRefusal) -> Self {
        Self {
            status,
            kind,
            reason,
            extra: None,
        }
    }

    /// 読んだ時点から中身が変わっている。**上書きしない**
    pub fn conflict(detail: &str) -> Self {
        Self::new(
            409,
            "conflict",
            crate::RemoteRefusal::FileConflict(detail.to_string()),
        )
    }

    /// Mac 側に未保存の編集がある。**踏み潰さない**
    pub fn busy_editing() -> Self {
        Self::new(409, "busy_editing", crate::RemoteRefusal::FileBusyEditing)
    }

    /// テキストとして編集できない（バイナリ・画像・PDF・動画）
    pub fn not_text() -> Self {
        Self::new(400, "not_text", crate::RemoteRefusal::FileNotText)
    }

    /// リモート側が読み取り専用（#966 の `read_only`）
    pub fn read_only() -> Self {
        Self::new(403, "read_only", crate::RemoteRefusal::FileReadOnly)
    }

    /// 検証子が付いていない = 競合を判定できないので書かない
    pub fn missing_etag() -> Self {
        Self::new(400, "missing_etag", crate::RemoteRefusal::FileEtagMissing)
    }

    pub fn bad_body(detail: &str) -> Self {
        Self::new(
            400,
            "bad_body",
            crate::RemoteRefusal::FileBodyUnreadable(detail.to_string()),
        )
    }

    pub fn too_large(limit: u64) -> Self {
        Self::new(413, "too_large", crate::RemoteRefusal::FileTooLarge(limit))
    }

    /// tako app 側が断った（プレビューにできない・編集を開始できない等）。
    /// **理由をそのまま渡す**（daemon で言い換えると原因が消える）
    pub fn app(detail: &str) -> Self {
        Self::new(
            409,
            "app_rejected",
            crate::RemoteRefusal::FileAppRejected(detail.to_string()),
        )
    }

    pub fn app_unreachable(detail: &str) -> Self {
        Self::new(
            503,
            "app_unreachable",
            crate::RemoteRefusal::FileAppUnreachable(detail.to_string()),
        )
    }

    /// リモートへ押し出せず**退避された**（#966）。切断中の保存が無言で消えない
    pub fn remote_pending(remote_kind: &str, detail: &str) -> Self {
        let mut f = Self::new(
            502,
            "remote_pending",
            crate::RemoteRefusal::FileRemotePending(detail.to_string()),
        );
        f.extra = Some(Box::new(
            json!({ "pending": true, "remote_kind": remote_kind }),
        ));
        f
    }

    /// 応答の本文（`error` は daemon の表示言語）
    pub fn to_json(&self) -> Value {
        self.to_json_in(tako_core::i18n::lang())
    }

    /// [`Self::to_json`] の表示言語を明示する形
    pub fn to_json_in(&self, lang: tako_core::i18n::Lang) -> Value {
        let mut out = self.reason.kind_body_in(lang, self.kind);
        if let Some(extra) = self.extra.as_deref().and_then(Value::as_object) {
            for (k, v) in extra {
                out[k] = v.clone();
            }
        }
        out
    }
}

impl From<Denial> for WriteFailure {
    fn from(d: Denial) -> Self {
        Self {
            status: d.status(),
            kind: d.kind(),
            reason: crate::RemoteRefusal::FileDenied(d),
            extra: None,
        }
    }
}

// --- 監査 ---

/// 監査ログに載せる JSON。**パス・ファイル名・ルート名は 1 つも載せない**
/// （ペイン内容と同基準。#287 P2-2）。何をどれだけ持ち出したかだけを残す
pub fn audit_payload(kind: &str, bytes: u64, entries: usize) -> Value {
    json!({
        "kind": kind,
        "bytes": bytes,
        "entries": entries,
    })
}

/// 監査 JSON に載ってよいキー。番犬テストと `audit_payload` の唯一の正
pub const AUDIT_KEYS: &[&str] = &["kind", "bytes", "entries"];

// --- HTTP の受け口 ---
//
// `remote.rs` 側の変更をルータ登録だけに閉じるため、必要な外部作用は
// 引数のクロージャで受け取る（IPC の送信と監査の追記）。おかげでこの層も
// 実 daemon 無しでテストできる。

/// `remote.rs` から渡される外部作用
pub struct FilesDeps<'a> {
    /// tako app へ IPC で問い合わせる
    pub send: &'a dyn Fn(crate::protocol::Request) -> Result<Value, String>,
    /// 監査ログへ 1 行足す（event, extra）
    pub audit: &'a dyn Fn(&str, Value),
    /// 応答に付ける CORS ヘッダ（`remote.rs` の 1 実装をそのまま使う）
    pub cors: Vec<tiny_http::Header>,
    /// この要求を出した端末の role（#1451）。**全体閲覧の門はこの値だけで決まる**
    /// （`remote.rs` の認可が確定させた値をそのまま受け取り、ここで再判定しない）
    pub role: DeviceRole,
}

fn header(name: &[u8], value: &[u8]) -> tiny_http::Header {
    tiny_http::Header::from_bytes(name, value).expect("固定ヘッダ")
}

/// **ファイル名から組んだ値**のように、コード側で固定でないヘッダ。
/// `content_disposition` は安全文字だけへ落とすので実際には失敗しないが、
/// そこが将来壊れたときに daemon のリクエストスレッドを panic させない
/// （落とし込みが効いていることは
/// `content_dispositionはどんな名前でもヘッダとして組める` が別途固定する）
fn header_or(name: &[u8], value: &str, fallback: &[u8]) -> tiny_http::Header {
    tiny_http::Header::from_bytes(name, value.as_bytes()).unwrap_or_else(|_| header(name, fallback))
}

/// JSON 応答。ファイルの中身はすべて機密扱いなので `no-store, private` を必ず付ける
fn respond_json(request: tiny_http::Request, deps: &FilesDeps, status: u16, body: &Value) {
    let mut resp = tiny_http::Response::from_string(body.to_string())
        .with_status_code(status)
        .with_header(header(b"Content-Type", b"application/json"));
    for h in deps.cors.clone() {
        resp = resp.with_header(h);
    }
    resp = resp.with_header(header(b"Cache-Control", b"no-store, private"));
    let _ = crate::remote_http_send::respond(request, resp);
}

fn respond_denial(request: tiny_http::Request, deps: &FilesDeps, denial: Denial) {
    respond_json(request, deps, denial.status(), &denial.to_json());
}

/// 現在ツリーに出ているルート + （許されていれば）全体閲覧の入口を組む。
///
/// ツリーのルートは**毎リクエスト取り直す**のが要点: daemon 側に許可リストを
/// 溜めると、Mac 側で閉じたフォルダが読めたままになる。
///
/// **#1451 の認可の門はここ 1 か所**。`fs` ルートを足すかどうかを
/// [`local_roots_for`]（= role と A/B だけを見る純粋関数）に委ね、
/// 読み出し・プレビュー・ダウンロード・書き込みのすべてがこの 1 本を通る。
/// 一覧に載らなければ [`resolve_in_root`] が `UnknownRoot` で 403 にするので、
/// id を直接叩いても通らない
fn current_roots(deps: &FilesDeps) -> Result<Vec<TreeRoot>, String> {
    let payload = (deps.send)(crate::protocol::Request::TreeFolder {
        action: "roots".to_string(),
        path: None,
        tab: None,
        pane: None,
        limit: None,
    })?;
    Ok(local_roots_for(
        deps.role,
        legacy_1451(),
        roots_from_payload(&payload),
    ))
}

/// 添付の解決（#1450 B3）に使うルート一覧。**門（[`local_roots_for`]）を通った結果**を返す。
///
/// `remote_tasks` はファイル API の受け口を持たない（= `FilesDeps` を組む理由が無い）ので、
/// 必要な 2 つだけを受ける薄い入口をここに置く。**認可の判断はこの下の
/// [`current_roots`] 1 本のまま**で、タスク側に写しを作らない
pub fn roots_for(
    send: &dyn Fn(crate::protocol::Request) -> Result<Value, String>,
    role: DeviceRole,
) -> Result<Vec<TreeRoot>, String> {
    current_roots(&FilesDeps {
        send,
        // ルートを引くだけなので監査には残らない（読み出しの監査は各受け口が出す）
        audit: &|_, _| {},
        cors: Vec::new(),
        role,
    })
}

/// 現在ツリーに出ている SSH 先フォルダを app から取り直す（#1085）。
///
/// ローカルと同じ理由で**毎リクエスト**引く: Mac 側でフォルダを閉じれば
/// その瞬間に読めなくなる（daemon 側に許可リストを溜めない）
fn current_ssh_roots(deps: &FilesDeps) -> Result<Vec<SshRoot>, String> {
    let payload = (deps.send)(crate::protocol::Request::RemoteFolder {
        action: "list".to_string(),
        host: None,
        path: None,
        tab: None,
        focus: None,
        all: false,
        force: false,
        enabled: None,
        terminal: None,
    })?;
    Ok(ssh_roots_from_payload(&payload))
}

// ============================================================================
// 書き込み（#1084 / #1085）
// ============================================================================
//
// # なぜ daemon が自分でファイルへ書かないか
//
// 書き戻しの難しいところ（アトミックな置き換え・**内容そのもの**での競合検知・
// mode の復元・押し出せなかった保存の退避）は #966 が PC 側に実装してある。
// daemon が自分で書くとその保証を 2 つ持つことになり、**片方だけ直る**形になる。
// ここでは PC 側の編集経路（`PreviewEdit` → `PreviewApply` → `PreviewSave`）を
// そのまま通し、daemon は「認可」と「スマホが読んだ時点との突き合わせ」だけを持つ。
//
// # 競合検知が 2 段あるのはなぜか（窓が違う）
//
// - **スマホが読んだ → 保存を送った**の窓: 検証子（[`content_etag`]）で見る。
//   PC 側はこの窓を見られない（編集セッションの基準は「編集を始めた時点」なので、
//   保存の直前に開くと必ず「変わっていない」に見える）
// - **適用した → 書いた**の窓: PC 側の `TextBuffer::save`（ローカル）と
//   `remote_fs::save_file`（リモート）が見る
//
// どちらか一方だと素通りする組み合わせが残るので、両方通す。

/// 書き込み対象として用意できたプレビューペイン
struct PreviewTarget {
    pane: u64,
    /// プレビューの種別（code / markdown / image / pdf / video）
    mode: String,
    /// 呼ぶ前から編集モードだったか（**後で戻すため**に覚えておく）
    was_editing: bool,
    dirty: bool,
}

/// そのパスを既にプレビューしているペインを探す。
///
/// 見つかれば `OpenFile` を呼ばずに済む = **Mac のレイアウトを触らない**
/// （スマホからの保存でユーザーのプレビューペインが差し替わるのを避ける）
fn find_preview_pane(deps: &FilesDeps, abs: &str) -> Result<Option<(u64, String)>, String> {
    let list = (deps.send)(crate::protocol::Request::List)?;
    let Some(tabs) = list["tabs"].as_array() else {
        return Ok(None);
    };
    for tab in tabs {
        let Some(panes) = tab["panes"].as_array() else {
            continue;
        };
        for pane in panes {
            if same_file(pane["preview"]["path"].as_str(), abs) {
                if let Some(id) = pane["id"].as_u64() {
                    let mode = pane["preview"]["mode"]
                        .as_str()
                        .unwrap_or_default()
                        .to_string();
                    return Ok(Some((id, mode)));
                }
            }
        }
    }
    Ok(None)
}

/// app が言うプレビューのパスと、認可で解決した実体が**同じファイルか**。
///
/// 文字列の一致では取りこぼす: `OpenFile` 経由のペインは canonicalize 済みのパスを
/// 持つが、他の経路（GUI のツリーから開いた等）は素のパスのことがあり、macOS では
/// `/var/...` と `/private/var/...` のように**同じファイルが別の文字列**になる。
/// 取りこぼすと既存のペインを見つけられず `OpenFile` を呼ぶので、
/// **ユーザーが見ているプレビューを差し替えてしまう**
fn same_file(reported: Option<&str>, abs: &str) -> bool {
    let Some(reported) = reported else {
        return false;
    };
    if reported == abs {
        return true;
    }
    match (
        std::path::Path::new(reported).canonicalize(),
        std::path::Path::new(abs).canonicalize(),
    ) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// そのペインのプレビュー種別（`List` の `preview.mode`）。
///
/// **`open-file` の応答の `mode` は使えない**: あれは `ls -la` の権限欄
/// （`-rw-r--r--`）で上書きされているので、プレビュー種別として読むと
/// 「テキストではない」と誤判定して編集を断ってしまう（#1085 の実 SSH 検証で実測）
fn preview_mode_of_pane(deps: &FilesDeps, pane: u64) -> Option<String> {
    let list = (deps.send)(crate::protocol::Request::List).ok()?;
    for tab in list["tabs"].as_array()? {
        for p in tab["panes"].as_array()? {
            if p["id"].as_u64() == Some(pane) {
                return p["preview"]["mode"].as_str().map(str::to_string);
            }
        }
    }
    None
}

/// 編集モードの現在状態を読む（`enabled` 省略 = 状態取得だけ。
/// **編集セッションを作らない**ので、これ自体は Mac 側の状態を変えない）
fn preview_edit_state(deps: &FilesDeps, pane: u64) -> Result<(bool, bool), String> {
    let v = (deps.send)(crate::protocol::Request::PreviewEdit {
        pane: Some(pane),
        enabled: None,
    })?;
    Ok((
        v["editing"].as_bool().unwrap_or(false),
        v["dirty"].as_bool().unwrap_or(false),
    ))
}

/// ローカルのファイルを載せたプレビューペインを用意する
fn ensure_local_preview(deps: &FilesDeps, abs: &str) -> Result<PreviewTarget, WriteFailure> {
    let existing = find_preview_pane(deps, abs).map_err(|e| WriteFailure::app_unreachable(&e))?;
    let (pane, mode) = match existing {
        // 既にそのファイルを出しているペインがあれば**そのまま使う**
        // （`OpenFile` を通すと、同じタブの他のプレビューを差し替えてしまう）
        Some(found) => found,
        None => {
            let opened = (deps.send)(crate::protocol::Request::OpenFile {
                pane: None,
                path: abs.to_string(),
                mode: None,
                direction: None,
                // **フォーカスは奪わない**（Mac で作業中のユーザーの入力先を変えない）
                focus: Some(false),
                new_tab: false,
                line: None,
                column: None,
            })
            .map_err(|e| WriteFailure::app(&e))?;
            let pane = opened["pane"].as_u64().ok_or_else(|| {
                WriteFailure::app(&crate::RemoteRefusal::PreviewPaneUnavailable.to_string())
            })?;
            (
                pane,
                opened["mode"].as_str().unwrap_or_default().to_string(),
            )
        }
    };
    let (was_editing, dirty) = preview_edit_state(deps, pane).map_err(|e| WriteFailure::app(&e))?;
    Ok(PreviewTarget {
        pane,
        mode,
        was_editing,
        dirty,
    })
}

/// テキストとして編集していい種別か。
///
/// 拡張子の表を daemon 側に持たない（**app の分類をそのまま使う**）ので、
/// 対応形式が増えても食い違わない
fn mode_is_text(mode: &str) -> bool {
    matches!(mode, "code" | "markdown")
}

/// PC 側の編集経路を通して保存する。
///
/// 呼ぶ前に編集モードでなかったときは**終わったら戻す**（スマホからの保存で
/// Mac のプレビューが編集モードのまま残らない）。戻す失敗は無視する
/// （保存自体は済んでいるので、そこで失敗と言うと再送を促してしまう）
fn apply_and_save(
    deps: &FilesDeps,
    target: &PreviewTarget,
    text: &str,
) -> Result<Value, WriteFailure> {
    // 途中で失敗しても**必ず**戻す（`?` で抜けると編集モードのまま残る）
    let result = (|| {
        (deps.send)(crate::protocol::Request::PreviewEdit {
            pane: Some(target.pane),
            enabled: Some(true),
        })
        .map_err(|e| WriteFailure::app(&e))?;
        (deps.send)(crate::protocol::Request::PreviewApply {
            pane: Some(target.pane),
            text: text.to_string(),
        })
        .map_err(|e| WriteFailure::app(&e))?;
        (deps.send)(crate::protocol::Request::PreviewSave {
            pane: Some(target.pane),
            // スマホの保存は外部変更を踏み越えない（検証子の突き合わせと同じ考え方。#1659）
            force: false,
        })
        .map_err(|e| WriteFailure::app(&e))
    })();
    if !target.was_editing {
        let _ = (deps.send)(crate::protocol::Request::PreviewEdit {
            pane: Some(target.pane),
            enabled: Some(false),
        });
    }
    result
}

/// 届いた本文 `posted` から、ファイルへ書く全文を作る（#3192）。
///
/// スマホの編集欄は CRLF と単独の CR を LF に直して返すので、改行と先頭の BOM を `current`
/// （検証子で「スマホが読んだもの」と確かめた今の全文）へ合わせ直す。応答の `size` と `etag` も
/// **ここで返した中身から作る**（届いた本文から作ると、続けて保存したときに競合と言って断ってしまう）
fn content_to_write(current: &str, posted: &str) -> Result<String, WriteFailure> {
    let text = tako_core::text_edit::restore_file(current, posted);
    if text.len() as u64 > MAX_TEXT_BYTES {
        // 改行を戻した分で上限を超えるなら書かない（書くと次から開けなくなる）
        return Err(WriteFailure::too_large(MAX_TEXT_BYTES));
    }
    Ok(text)
}

/// ローカルのファイルへ書く（#1084）
fn write_local(
    deps: &FilesDeps,
    resolved: &Resolved,
    text: &str,
    etag: &str,
) -> Result<Value, WriteFailure> {
    if text.len() as u64 > MAX_TEXT_BYTES {
        return Err(WriteFailure::too_large(MAX_TEXT_BYTES));
    }
    // (1) スマホが読んだ時点と同じか（**上書きの前に**見る）
    let current = read_content(resolved)?;
    let Some(current_text) = current.text.as_deref() else {
        return Err(if current.binary {
            WriteFailure::not_text()
        } else {
            WriteFailure::too_large(MAX_TEXT_BYTES)
        });
    };
    if content_etag(current_text.as_bytes()) != etag {
        return Err(WriteFailure::conflict(""));
    }
    let text = content_to_write(current_text, text)?;

    // (2) 書き先のプレビューペインを用意する
    let abs = resolved.path.display().to_string();
    let target = ensure_local_preview(deps, &abs)?;
    if !mode_is_text(&target.mode) {
        return Err(WriteFailure::not_text());
    }
    if target.dirty {
        return Err(WriteFailure::busy_editing());
    }

    // (3) PC 側の編集経路で保存する
    let result = apply_and_save(deps, &target, &text);
    match result {
        Ok(out) => {
            // 保存時整形（#1683）が中身を変えたら、書かれたのは渡した全文ではない。読み直した本文と
            // その検証子を**対で**返し、画面の本文を差し替えさせる（検証子だけ新しくすると、画面に無い
            // 変更の上へ次の保存が黙って書く）
            let formatted = (out["format"]["status"] == "formatted")
                .then(|| read_content(resolved).ok()?.text)
                .flatten();
            let written = formatted.as_deref().unwrap_or(&text);
            let mut body = json!({
                "saved": true,
                "pane": target.pane,
                "path": resolved.rel,
                "root": resolved.root_id,
                "size": written.len(),
                "etag": content_etag(written.as_bytes()),
                "dirty": out["dirty"].as_bool().unwrap_or(false),
            });
            if let Some(formatted) = &formatted {
                body["text"] = json!(formatted);
            }
            Ok(body)
        }
        // 適用してから書くまでの窓で変わっていた場合。**事実で分類する**
        // （app のエラー文言に依存しない: 文言は i18n で変わりうる）
        Err(failure) => Err(match read_content(resolved) {
            Ok(after)
                if after
                    .text
                    .as_deref()
                    .map(|t| content_etag(t.as_bytes()) != etag)
                    .unwrap_or(false) =>
            {
                WriteFailure::conflict(&crate::RemoteRefusal::ChangedBeforeSave.to_string())
            }
            _ => failure,
        }),
    }
}

/// SSH 先のファイルを取得してプレビューへ載せる（#1085）。
///
/// **取得のたびに #966 の競合検知の基準が進む**（`fetch_file` が
/// `write_baseline` する）ので、読み出しでも書き込みでもここを通す
fn open_ssh_preview(deps: &FilesDeps, target: &SshResolved) -> Result<Value, WriteFailure> {
    (deps.send)(crate::protocol::Request::RemoteFolder {
        action: "open-file".to_string(),
        host: Some(target.host.clone()),
        path: Some(target.path.clone()),
        tab: None,
        // フォーカスは奪わない（ローカルの `OpenFile` と同じ）
        focus: Some(false),
        all: false,
        force: false,
        enabled: None,
        terminal: None,
    })
    .map_err(|e| WriteFailure::app(&e))
}

/// 退避されている押し出しを引く（`host` / `path` で絞る）
fn ssh_pending(deps: &FilesDeps, host: Option<&str>, path: Option<&str>) -> Result<Value, String> {
    (deps.send)(crate::protocol::Request::RemoteFolder {
        action: "pending".to_string(),
        host: host.map(str::to_string),
        path: path.map(str::to_string),
        tab: None,
        focus: None,
        all: false,
        force: false,
        enabled: None,
        terminal: None,
    })
}

/// SSH 先のファイルへ書く（#1085）。
///
/// #966 の保証（アトミックな置き換え・内容での競合検知・mode 復元・退避）は
/// `PreviewSave` の中で走る。ここが足すのは「スマホが読んだ時点との突き合わせ」だけで、
/// **`force` は受け取らない**（スマホから競合を踏み潰す操作は出さない）
fn write_ssh(
    deps: &FilesDeps,
    target: &SshResolved,
    text: &str,
    etag: &str,
) -> Result<Value, WriteFailure> {
    if text.len() as u64 > MAX_TEXT_BYTES {
        return Err(WriteFailure::too_large(MAX_TEXT_BYTES));
    }
    // (1) いまのリモートの内容を取り直す（= キャッシュと競合検知の基準が進む）。
    //
    // **相手へ届かないとここで落ちる**。そのときは「読んだときのペイン」が
    // まだ在れば、そこへ適用して保存し **#966 の退避へ回す**（切断中の保存を
    // 無言で捨てない = #1085 受け入れ 2）。ペインが無ければ書き先が分からないので
    // 理由を返して断る（写しへ書くだけの「保存できた気になる」は作らない）
    let opened = match open_ssh_preview(deps, target) {
        Ok(v) => v,
        Err(fetch_failure) => return stash_offline_write(deps, target, text, etag, fetch_failure),
    };
    if opened["read_only"].as_bool().unwrap_or(false) {
        return Err(WriteFailure::read_only());
    }
    let pane = opened["pane"].as_u64().ok_or_else(|| {
        WriteFailure::app(&crate::RemoteRefusal::PreviewPaneUnavailable.to_string())
    })?;
    let cached = opened["cached_path"].as_str().ok_or_else(|| {
        WriteFailure::app(&crate::RemoteRefusal::FetchedFileLocationUnknown.to_string())
    })?;
    let current = read_cached_text(std::path::Path::new(cached))?;
    if content_etag(current.as_bytes()) != etag {
        return Err(WriteFailure::conflict(""));
    }
    let text = content_to_write(&current, text)?;
    let mode = preview_mode_of_pane(deps, pane).unwrap_or_default();
    if !mode_is_text(&mode) {
        return Err(WriteFailure::not_text());
    }
    let (was_editing, dirty) = preview_edit_state(deps, pane).map_err(|e| WriteFailure::app(&e))?;
    if dirty {
        return Err(WriteFailure::busy_editing());
    }

    // (2) PC 側の編集経路で保存する（SFTP の書き戻しはこの中）
    let target_pane = PreviewTarget {
        pane,
        mode: mode.clone(),
        was_editing,
        dirty,
    };
    match apply_and_save(deps, &target_pane, &text) {
        Ok(out) => Ok(write_success(target, &text, pane, &out)),
        // 押し出せなかったときは **内容が退避されている**（#966）。
        // 種別は退避の記録から取る = app のエラー文言に依存しない
        Err(failure) => Err(classify_ssh_write_failure(deps, target, failure)),
    }
}

/// 相手へ届かないときの保存を **#966 の退避へ回す**（#1085 受け入れ 2）。
///
/// 再取得できないので「いまのリモートの内容」とは突き合わせられない。代わりに
/// **前回取得できた内容**（写し）と検証子を突き合わせる: これは #966 が押し出しの
/// ときに使う基準（baseline）と同じものなので、`push` の時点で改めて
/// リモートと突き合わされる = 競合の判定が緩まない。
///
/// 書き先は「そのリモートファイルを出しているペイン」だけ。**新しく開かない**
/// （リモート由来の紐付けが無いペインへ書くと、写しへ書けただけで
/// 「保存できた」と言う #966 が禁じた事故に戻る）
fn stash_offline_write(
    deps: &FilesDeps,
    target: &SshResolved,
    text: &str,
    etag: &str,
    fetch_failure: WriteFailure,
) -> Result<Value, WriteFailure> {
    let Some((pane, cached, mode)) = find_remote_preview_pane(deps, &target.host, &target.path)
    else {
        return Err(fetch_failure);
    };
    // 前回取得できた内容と突き合わせる（スマホが読んだのはこれ）
    let current = read_cached_text(std::path::Path::new(&cached))?;
    if content_etag(current.as_bytes()) != etag {
        return Err(WriteFailure::conflict(""));
    }
    let text = content_to_write(&current, text)?;
    if !mode_is_text(&mode) {
        return Err(WriteFailure::not_text());
    }
    let (was_editing, dirty) = preview_edit_state(deps, pane).map_err(|e| WriteFailure::app(&e))?;
    if dirty {
        return Err(WriteFailure::busy_editing());
    }
    let pane_target = PreviewTarget {
        pane,
        mode,
        was_editing,
        dirty,
    };
    match apply_and_save(deps, &pane_target, &text) {
        // 取り直しには失敗したが押し出しは通った（その隙に回線が戻った）。
        // #966 の `save_file` が baseline とリモートを突き合わせた上で書いているので、
        // **これは本物の成功**。失敗と言うと利用者に再送させてしまう
        Ok(out) => Ok(write_success(target, &text, pane, &out)),
        Err(failure) => Err(classify_ssh_write_failure(deps, target, failure)),
    }
}

/// SSH 先への書き込みが通ったときの応答（`write_ssh` と `stash_offline_write` で共用）。
/// `text` は実際に書いた全文（[`content_to_write`]。SSH 先の保存に保存時整形は挟まらない）
fn write_success(target: &SshResolved, text: &str, pane: u64, out: &Value) -> Value {
    json!({
        "saved": true,
        "pane": pane,
        "path": target.rel,
        "root": target.root_id,
        "size": text.len(),
        "etag": content_etag(text.as_bytes()),
        "dirty": out["dirty"].as_bool().unwrap_or(false),
        // #966 の書き戻し状態（idle / uploading / saved / failed / pending）
        "remote": out["remote"].clone(),
    })
}

/// そのリモートファイルを出しているペインを探す（`List` の `preview.remote`）。
///
/// 返すのは (ペイン, 写しのローカルパス, プレビュー種別)。
/// **写しのパスで照合しない**のが要点: 写しのパスはキャッシュの実装詳細なので、
/// リモートの位置（host + path）で突き合わせる
fn find_remote_preview_pane(
    deps: &FilesDeps,
    host: &str,
    path: &str,
) -> Option<(u64, String, String)> {
    let list = (deps.send)(crate::protocol::Request::List).ok()?;
    for tab in list["tabs"].as_array()? {
        for p in tab["panes"].as_array()? {
            let preview = &p["preview"];
            if preview["remote"]["host"].as_str() == Some(host)
                && preview["remote"]["path"].as_str() == Some(path)
            {
                return Some((
                    p["id"].as_u64()?,
                    preview["path"].as_str()?.to_string(),
                    preview["mode"].as_str().unwrap_or_default().to_string(),
                ));
            }
        }
    }
    None
}

/// 押し出しの失敗を退避の記録から分類する。
///
/// `conflict` なら「読み直してやり直す」、それ以外は「つながったら送り直せる」。
/// 記録が無ければ app の理由をそのまま返す（保存自体が始まっていない場合）
fn classify_ssh_write_failure(
    deps: &FilesDeps,
    target: &SshResolved,
    failure: WriteFailure,
) -> WriteFailure {
    let Ok(pending) = ssh_pending(deps, Some(&target.host), Some(&target.path)) else {
        return failure;
    };
    let Some(entry) = pending["pending"].as_array().and_then(|a| a.first()) else {
        return failure;
    };
    let kind = entry["kind"].as_str().unwrap_or_default();
    let detail = entry["error"].as_str().unwrap_or_default();
    if kind == "conflict" {
        WriteFailure::conflict(detail)
    } else {
        WriteFailure::remote_pending(kind, detail)
    }
}

/// SFTP で落ちてきた写しをテキストとして読む。
///
/// パスは**app が返したもの**（`cached_path`）なので、ここは認可の対象ではない
/// （ユーザー入力から組んだパスは 1 バイトも混ざらない）。判定は読み出し側
/// （[`read_content`]）と同じ規則にしてある
fn read_cached_text(path: &std::path::Path) -> Result<String, WriteFailure> {
    let bytes = std::fs::read(path).map_err(|e| WriteFailure::app(&format!("{e}")))?;
    if bytes.contains(&0) {
        return Err(WriteFailure::not_text());
    }
    String::from_utf8(bytes).map_err(|_| WriteFailure::not_text())
}

/// `/api/files*` の受け口。role の検査は呼び出し側（`remote.rs` の共通経路）が済ませている
pub fn handle_files_request(
    mut request: tiny_http::Request,
    path: &str,
    url_full: &str,
    deps: &FilesDeps,
) {
    let method = request.method().clone();
    let root_param = query_value(url_full, "root");
    let rel = query_value(url_full, "path").unwrap_or_default();

    match (&method, path) {
        // --- 読み出し（#1079 / SSH 先は #1085） ---
        (tiny_http::Method::Get, "/api/files") => {
            let (status, body) = read_listing(deps, root_param.as_deref(), &rel);
            respond_json(request, deps, status, &body)
        }
        (tiny_http::Method::Get, "/api/files/content") => {
            let (status, body) = read_file_content(deps, root_param.as_deref(), &rel);
            respond_json(request, deps, status, &body)
        }
        (tiny_http::Method::Get, "/api/files/download") => {
            // `?disposition=inline` は**同じ経路の見せ方の指定**（新しい受け口ではない）。
            // 認可も解決も上の 3 本とまったく同じ 1 実装を通る（#1472）
            let inline = query_value(url_full, "disposition").as_deref() == Some("inline");
            respond_download(request, deps, root_param.as_deref(), &rel, inline)
        }
        // --- 押し出せていない保存（#1085 / #966） ---
        (tiny_http::Method::Get, "/api/files/pending") => {
            let (status, body) = read_pending(deps, root_param.as_deref());
            respond_json(request, deps, status, &body)
        }

        // --- ショートカット（#1451。role は Manage = `FILE_ROUTES`） ---
        (tiny_http::Method::Get, "/api/files/shortcuts") => {
            let (status, body) = read_shortcuts(deps);
            respond_json(request, deps, status, &body)
        }
        (tiny_http::Method::Post, "/api/files/shortcuts") => {
            let body = match read_json_body(&mut request) {
                Ok(v) => v,
                Err(e) => {
                    let f = WriteFailure::bad_body(&e);
                    return respond_json(request, deps, f.status, &f.to_json());
                }
            };
            let (status, out) = add_shortcut(deps, &body);
            respond_json(request, deps, status, &out)
        }
        (tiny_http::Method::Delete, "/api/files/shortcuts") => {
            // 宛先は query（`?id=…`）で受ける。DELETE のボディは中継で落ちうる
            let id = query_value(url_full, "id").or_else(|| query_value(url_full, "path"));
            let (status, out) = remove_shortcut(deps, id.as_deref());
            respond_json(request, deps, status, &out)
        }

        // --- 書き込み（#1084 / SSH 先は #1085） ---
        (tiny_http::Method::Put, "/api/files/content") => {
            let body = match read_json_body(&mut request) {
                Ok(v) => v,
                Err(e) => {
                    let f = WriteFailure::bad_body(&e);
                    return respond_json(request, deps, f.status, &f.to_json());
                }
            };
            let (status, out) = write_file_content(deps, root_param.as_deref(), &rel, &body);
            respond_json(request, deps, status, &out)
        }
        (tiny_http::Method::Post, "/api/files/push") => {
            let body = match read_json_body(&mut request) {
                Ok(v) => v,
                Err(e) => {
                    let f = WriteFailure::bad_body(&e);
                    return respond_json(request, deps, f.status, &f.to_json());
                }
            };
            let (status, out) = push_pending(deps, root_param.as_deref(), &rel, &body);
            respond_json(request, deps, status, &out)
        }

        // 受け持つパスだがメソッドが違う（405）と、そもそも無いパス（404）を分ける
        (_, p) if owns_path(p) => respond_json(
            request,
            deps,
            405,
            &crate::RemoteRefusal::MethodNotAllowed.kind_body("method_not_allowed"),
        ),
        _ => respond_json(
            request,
            deps,
            404,
            &json!({ "error": crate::RemoteRefusal::ApiEndpointNotFound.to_string() }),
        ),
    }
}

// ============================================================================
// ショートカット（#1451）
// ============================================================================
//
// 正本は [`tako_core::remote_shortcuts`]（CLI / MCP と同じ 1 実装）。ここは
// **HTTP の受け口と「どこへ飛ぶか」の解決**だけを持つ。
//
// 認可: 読み書きとも Manage（[`FILE_ROUTES`]）。ショートカットは行き先の宣言で
// あって読める範囲を広げないが、**絶対パスは画面に映らない在庫情報**なので、
// 全体閲覧ができない端末へ配らない。

use tako_core::remote_shortcuts::{Shortcut, ShortcutError};

/// ショートカットの絶対パスを「どのルートの・どの相対パスか」へ解決する。
///
/// **純粋関数**（`roots` を引数で受ける）なので、Windows のドライブ形も
/// macOS から検査できる。当たるルートが無ければ `None` =
/// PWA は「今は開けない」と出す（黙って押せない行にしない）
pub fn shortcut_target(roots: &[TreeRoot], path: &str) -> Option<(String, String)> {
    let target = Path::new(path);
    let pick = |kind: RootKind| -> Option<(String, String)> {
        let mut best: Option<(&TreeRoot, String)> = None;
        for root in roots.iter().filter(|r| r.kind == kind) {
            let Ok(rel) = target.strip_prefix(&root.path) else {
                continue;
            };
            let rel = rel
                .components()
                .filter_map(|c| match c {
                    Component::Normal(s) => Some(s.to_string_lossy().to_string()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("/");
            // 同じ種別で複数当たるなら**より深いルート**（= 相対が短い方）を採る。
            // Windows でドライブが複数あるときに正しい方を選ぶための規則
            if best.as_ref().is_none_or(|(_, cur)| rel.len() < cur.len()) {
                best = Some((root, rel));
            }
        }
        best.map(|(root, rel)| (root.id.clone(), rel))
    };
    // **全体閲覧のルートを優先する**。ツリーのルートの方が相対パスは短くなるが、
    // そちらを選ぶと**飛び先が「今ツリーに何を開いているか」に左右される**
    // （Mac 側でそのフォルダを閉じた瞬間にショートカットが 403 になる = 実測）。
    // ショートカットは manage 端末の道具で、その端末には必ず `fs` ルートが出るので、
    // 常に `fs` を宛先にすれば**ツリーの開閉に関わらず同じ場所へ飛ぶ**。
    // `fs` が無いとき（A/B の legacy 腕など）だけツリー側へ落とす
    pick(RootKind::Fs).or_else(|| pick(RootKind::Tree))
}

/// ショートカット 1 件の応答。`root` / `path` は**飛び先**（PWA はこれをそのまま使う）
fn shortcut_json(s: &Shortcut, roots: &[TreeRoot]) -> Value {
    let mut out = s.to_json();
    match shortcut_target(roots, &s.path) {
        Some((root, rel)) => {
            out["root"] = json!(root);
            out["path"] = json!(rel);
            out["available"] = json!(true);
        }
        None => {
            out["available"] = json!(false);
        }
    }
    out
}

/// 現在の時刻（UNIX 秒）。正本側は引数で受け取るので、env を読むのはここだけ
fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// ショートカットの一覧（既定 + 登録分）。
///
/// 飛び先の解決に使うルートは**そのリクエストの role で組んだもの**なので、
/// 全体閲覧を許されていない端末では `available: false` になる（門は 1 か所のまま）
fn read_shortcuts(deps: &FilesDeps) -> (u16, Value) {
    let roots = match current_roots(deps) {
        Ok(r) => r,
        Err(e) => return app_unreachable(&e),
    };
    let file = crate::data_files::load_remote_shortcuts();
    let list = file.listing(tako_core::paths::home_dir().as_deref());
    let items: Vec<Value> = list.iter().map(|s| shortcut_json(s, &roots)).collect();
    (deps.audit)("files", audit_payload("shortcuts", 0, items.len()));
    (200, json!({ "shortcuts": items }))
}

/// 失敗の応答（読み出しの [`Denial`] とキー名を揃えるので PWA の分岐は 1 本のまま）
fn shortcut_failure(e: ShortcutError) -> (u16, Value) {
    (
        e.status(),
        crate::RemoteRefusal::ShortcutRejected(e).kind_body(e.kind()),
    )
}

/// ショートカットを足す（冪等）。`path` は絶対パス
fn add_shortcut(deps: &FilesDeps, body: &Value) -> (u16, Value) {
    let Some(path) = body["path"].as_str().filter(|s| !s.is_empty()) else {
        return shortcut_failure(ShortcutError::NotAbsolute);
    };
    let name = body["name"].as_str();
    let roots = match current_roots(deps) {
        Ok(r) => r,
        Err(e) => return app_unreachable(&e),
    };
    // GUI（MCP / CLI）と同じファイルを別プロセスから書くので、錠の内側で読み・足し・書く（#3046）
    let added = match crate::data_files::try_mutate_remote_shortcuts(|file| {
        file.add(Path::new(path), name, now_secs())
    }) {
        Ok(Ok(s)) => s,
        Ok(Err(e)) => return shortcut_failure(e),
        Err(e) => return shortcut_save_failed(&e),
    };
    (deps.audit)("files", audit_payload("shortcut_add", 0, 1));
    (200, json!({ "shortcut": shortcut_json(&added, &roots) }))
}

/// ショートカットを消す。`id` でも `path` でも指せる
fn remove_shortcut(deps: &FilesDeps, id: Option<&str>) -> (u16, Value) {
    let Some(key) = id.filter(|s| !s.is_empty()) else {
        return shortcut_failure(ShortcutError::UnknownShortcut);
    };
    let home = tako_core::paths::home_dir();
    let removed = match crate::data_files::try_mutate_remote_shortcuts(|file| {
        file.remove(key, home.as_deref())
    }) {
        Ok(Ok(s)) => s,
        Ok(Err(e)) => return shortcut_failure(e),
        Err(e) => return shortcut_save_failed(&e),
    };
    (deps.audit)("files", audit_payload("shortcut_remove", 0, 1));
    (200, json!({ "removed": removed.id }))
}

/// ショートカットを書けなかったときの応答（追加・削除で共通）
fn shortcut_save_failed(e: &std::io::Error) -> (u16, Value) {
    (
        500,
        json!({
            "error": crate::RemoteRefusal::ShortcutSave(e.to_string()).to_string(),
            "error_en": "Could not save the shortcut",
            "kind": "save_failed",
        }),
    )
}

/// ルート一覧（`root` 省略）またはディレクトリ一覧
fn read_listing(deps: &FilesDeps, root: Option<&str>, rel: &str) -> (u16, Value) {
    match root {
        // ローカルと SSH 先を**ツリーに出ている並び**で 1 本の一覧にする（#1041）
        None => {
            let local = match current_roots(deps) {
                Ok(r) => r,
                Err(e) => return app_unreachable(&e),
            };
            // SSH 先が引けない（app が古い等）ときはローカルだけ返す
            // = ファイルビューごと開けなくならない
            let ssh = current_ssh_roots(deps).unwrap_or_default();
            let mut roots: Vec<Value> = Vec::with_capacity(local.len() + ssh.len());
            roots.extend(
                ssh.iter()
                    .filter(|r| r.placement.as_deref() != Some("trailing"))
                    .map(SshRoot::to_json),
            );
            roots.extend(local.iter().map(TreeRoot::to_json));
            roots.extend(
                ssh.iter()
                    .filter(|r| r.placement.as_deref() == Some("trailing"))
                    .map(SshRoot::to_json),
            );
            (deps.audit)("files", audit_payload("roots", 0, roots.len()));
            (200, json!({ "roots": roots }))
        }
        Some(root) if is_ssh_root_id(root) => {
            let roots = match current_ssh_roots(deps) {
                Ok(r) => r,
                Err(e) => return app_unreachable(&e),
            };
            let target = match resolve_in_ssh_root(&roots, root, rel) {
                Ok(t) => t,
                Err(d) => return (d.status(), d.to_json()),
            };
            match ssh_list_directory(deps, &target) {
                Ok(body) => {
                    let entries = body["entries"].as_array().map(Vec::len).unwrap_or(0);
                    (deps.audit)("files", audit_payload("ssh_list", 0, entries));
                    (200, body)
                }
                Err(f) => (f.status, f.to_json()),
            }
        }
        Some(root) => {
            let roots = match current_roots(deps) {
                Ok(r) => r,
                Err(e) => return app_unreachable(&e),
            };
            match resolve_in_root(&roots, root, rel).and_then(|r| list_directory(&r)) {
                Ok(body) => {
                    let entries = body["entries"].as_array().map(Vec::len).unwrap_or(0);
                    (deps.audit)("files", audit_payload("list", 0, entries));
                    (200, body)
                }
                Err(d) => (d.status(), d.to_json()),
            }
        }
    }
}

/// プレビュー用の本文
fn read_file_content(deps: &FilesDeps, root: Option<&str>, rel: &str) -> (u16, Value) {
    let Some(root) = root else {
        return (Denial::UnknownRoot.status(), Denial::UnknownRoot.to_json());
    };
    if is_ssh_root_id(root) {
        let roots = match current_ssh_roots(deps) {
            Ok(r) => r,
            Err(e) => return app_unreachable(&e),
        };
        let target = match resolve_in_ssh_root(&roots, root, rel) {
            Ok(t) => t,
            Err(d) => return (d.status(), d.to_json()),
        };
        return match ssh_content_payload(deps, &target) {
            Ok(body) => {
                let sent = body["size"].as_u64().unwrap_or(0);
                (deps.audit)("files", audit_payload("ssh_content", sent, 0));
                (200, body)
            }
            Err(f) => (f.status, f.to_json()),
        };
    }
    let roots = match current_roots(deps) {
        Ok(r) => r,
        Err(e) => return app_unreachable(&e),
    };
    match resolve_in_root(&roots, root, rel).and_then(|r| read_content(&r).map(|c| (r, c))) {
        Ok((resolved, content)) => {
            let sent = content.text.as_ref().map(|t| t.len() as u64).unwrap_or(0);
            (deps.audit)("files", audit_payload("content", sent, 0));
            (200, content_payload(&resolved, &content))
        }
        Err(d) => (d.status(), d.to_json()),
    }
}

/// 押し出せていない保存の一覧（#966 の `pending` をそのまま見せる）
fn read_pending(deps: &FilesDeps, root: Option<&str>) -> (u16, Value) {
    // `root` 指定があればそのホストだけに絞る（省略で全件）
    let host = match root {
        Some(root) if is_ssh_root_id(root) => match current_ssh_roots(deps) {
            Ok(roots) => match roots.iter().find(|r| r.id == root) {
                Some(r) => Some(r.host.clone()),
                None => return (Denial::UnknownRoot.status(), Denial::UnknownRoot.to_json()),
            },
            Err(e) => return app_unreachable(&e),
        },
        _ => None,
    };
    match ssh_pending(deps, host.as_deref(), None) {
        Ok(body) => {
            let n = body["pending"].as_array().map(Vec::len).unwrap_or(0);
            (deps.audit)("files", audit_payload("pending", 0, n));
            (200, body)
        }
        Err(e) => app_unreachable(&e),
    }
}

/// 書き込み（ローカル / SSH 先の両方）
fn write_file_content(
    deps: &FilesDeps,
    root: Option<&str>,
    rel: &str,
    body: &Value,
) -> (u16, Value) {
    let Some(root) = root else {
        return (Denial::UnknownRoot.status(), Denial::UnknownRoot.to_json());
    };
    let Some(text) = body["text"].as_str() else {
        let f = WriteFailure::bad_body(&crate::RemoteRefusal::FileTextRequired.to_string());
        return (f.status, f.to_json());
    };
    // 検証子が無ければ**書かない**（競合を判定できないまま上書きしない）
    let Some(etag) = body["etag"].as_str().filter(|e| !e.is_empty()) else {
        let f = WriteFailure::missing_etag();
        return (f.status, f.to_json());
    };

    let result = if is_ssh_root_id(root) {
        match current_ssh_roots(deps) {
            Ok(roots) => match resolve_in_ssh_root(&roots, root, rel) {
                Ok(target) => write_ssh(deps, &target, text, etag),
                Err(d) => Err(d.into()),
            },
            Err(e) => Err(WriteFailure::app_unreachable(&e)),
        }
    } else {
        match current_roots(deps) {
            Ok(roots) => match resolve_in_root(&roots, root, rel) {
                Ok(resolved) => write_local(deps, &resolved, text, etag),
                Err(d) => Err(d.into()),
            },
            Err(e) => Err(WriteFailure::app_unreachable(&e)),
        }
    };
    match result {
        Ok(out) => {
            (deps.audit)("files", audit_payload("write", text.len() as u64, 0));
            (200, out)
        }
        Err(f) => {
            // 書けなかったことも残す（何をどれだけ**書こうとしたか**だけ。パスは載せない）
            (deps.audit)("files", audit_payload("write_denied", text.len() as u64, 0));
            (f.status, f.to_json())
        }
    }
}

/// 退避されている保存を送り直す（#966 の `push`）。
///
/// **`force` は受け取らない**: 競合を承知で踏み潰す操作をスマホから出さない
/// （読み直して編集をやり直す導線だけを残す）
fn push_pending(deps: &FilesDeps, root: Option<&str>, rel: &str, body: &Value) -> (u16, Value) {
    // 対象は root + path（省略で全件）。root は SSH 先ルートだけ
    let root = root.or_else(|| body["root"].as_str());
    let rel = if rel.is_empty() {
        body["path"].as_str().unwrap_or_default()
    } else {
        rel
    };
    let target = match root {
        Some(root) if is_ssh_root_id(root) => {
            let roots = match current_ssh_roots(deps) {
                Ok(r) => r,
                Err(e) => return app_unreachable(&e),
            };
            match resolve_in_ssh_root(&roots, root, rel) {
                Ok(t) => Some(t),
                Err(d) => return (d.status(), d.to_json()),
            }
        }
        Some(_) => {
            let f = WriteFailure::bad_body(&crate::RemoteRefusal::SshFolderRequired.to_string());
            return (f.status, f.to_json());
        }
        None => None,
    };
    // path 省略のときはホストだけで絞る（そのフォルダの分をまとめて送り直す）
    let (host, path) = match &target {
        Some(t) if t.rel.is_empty() => (Some(t.host.as_str()), None),
        Some(t) => (Some(t.host.as_str()), Some(t.path.as_str())),
        None => (None, None),
    };
    let sent = (deps.send)(crate::protocol::Request::RemoteFolder {
        action: "push".to_string(),
        host: host.map(str::to_string),
        path: path.map(str::to_string),
        tab: None,
        focus: None,
        all: false,
        force: false,
        enabled: None,
        terminal: None,
    });
    match sent {
        Ok(out) => {
            (deps.audit)("files", audit_payload("push", 0, 0));
            (200, out)
        }
        Err(e) => {
            (deps.audit)("files", audit_payload("push_failed", 0, 0));
            // 送り直しの失敗は「なぜ送れないか」がそのまま次の一手になる
            let f = WriteFailure::remote_pending("", &e);
            (f.status, f.to_json())
        }
    }
}

/// SSH 先のディレクトリ一覧（`RemoteFolder { action: "ls" }` を proxy して、
/// ローカルの一覧と**同じ形**へ揃える）
fn ssh_list_directory(deps: &FilesDeps, target: &SshResolved) -> Result<Value, WriteFailure> {
    let listed = (deps.send)(crate::protocol::Request::RemoteFolder {
        action: "ls".to_string(),
        host: Some(target.host.clone()),
        path: Some(target.path.clone()),
        tab: None,
        focus: None,
        all: false,
        force: false,
        enabled: None,
        terminal: None,
    })
    .map_err(|e| WriteFailure::app(&e))?;
    let mut entries: Vec<Value> = listed["entries"]
        .as_array()
        .map(|a| a.as_slice())
        .unwrap_or_default()
        .iter()
        .filter_map(|e| {
            let name = e["name"].as_str()?;
            let kind = e["kind"].as_str().unwrap_or("unknown");
            let is_dir = kind == "dir";
            Some(json!({
                "name": name,
                "dir": is_dir,
                "size": if is_dir { Value::Null } else { e["size"].clone() },
                // `ls -la` の日時は分の分解能しかないので出さない（#966 の教訓）
                "modified": Value::Null,
                "symlink": kind == "symlink",
                // リモート側の実体は安く辿れないので印は付けない（脅威モデル参照）
                "escapes_root": false,
                "hidden": name.starts_with('.'),
            }))
        })
        .collect();
    let truncated = entries.len() > MAX_ENTRIES;
    entries.truncate(MAX_ENTRIES);
    Ok(json!({
        "root": target.root_id,
        "root_name": target.root_name,
        "path": target.rel,
        "ssh": true,
        "host": target.host,
        "connected": target.connected,
        "entries": entries,
        "truncated": truncated,
    }))
}

/// SSH 先のファイル本文（`open-file` で取得 → 写しを読む）。
///
/// 読み出しでも `open-file` を通すのは #966 の設計に合わせるため:
/// 取得のたびに競合検知の基準が進むので、**読み直せば競合が解ける**
/// （「読み直してやり直す」の導線がそのまま効く）
fn ssh_content_payload(deps: &FilesDeps, target: &SshResolved) -> Result<Value, WriteFailure> {
    let opened = open_ssh_preview(deps, target)?;
    let cached = opened["cached_path"].as_str().ok_or_else(|| {
        WriteFailure::app(&crate::RemoteRefusal::FetchedFileLocationUnknown.to_string())
    })?;
    let size = opened["size"].as_u64();
    let pane = opened["pane"].as_u64();
    // 種別は**ペインから**引く（`opened["mode"]` は `ls -la` の権限欄なので使えない）
    let mode = pane
        .and_then(|p| preview_mode_of_pane(deps, p))
        .unwrap_or_default();
    let read_only = opened["read_only"].as_bool().unwrap_or(false);
    let pending = opened["pending_write"].as_bool().unwrap_or(false);
    let text = read_cached_text(std::path::Path::new(cached)).ok();
    let size = size
        .or_else(|| text.as_ref().map(|t| t.len() as u64))
        .unwrap_or(0);
    Ok(json!({
        "root": target.root_id,
        "root_name": target.root_name,
        "path": target.rel,
        "ssh": true,
        "host": target.host,
        "size": size,
        "binary": text.is_none(),
        "truncated": false,
        "text": text,
        "etag": text.as_ref().map(|t| content_etag(t.as_bytes())),
        // 書けないものは編集させない（#966。mode のどこにも `w` が無いとき）
        "read_only": read_only || !mode_is_text(&mode),
        // 前のセッションで押し出せていない保存が残っている（#966）
        "pending_write": pending,
        "pane": pane,
    }))
}

/// ダウンロード（ローカル / SSH 先の両方。ストリーミング）。
///
/// #1472 で 2 つだけ増えた。**経路も認可も 1 バイトも変えていない**:
/// - `Range: bytes=…` があれば部分（206）で返す（`<video>` のシーク）
/// - `?disposition=inline` なら `Content-Type` を実体の型にして `inline` で返す
///   （`<img>` / `<video>` の src に使えるようにする）
fn respond_download(
    request: tiny_http::Request,
    deps: &FilesDeps,
    root: Option<&str>,
    rel: &str,
    inline: bool,
) {
    let range = request
        .headers()
        .iter()
        .find(|h| h.field.equiv("Range"))
        .map(|h| h.value.as_str().to_string());
    let Some(root) = root else {
        return respond_denial(request, deps, Denial::UnknownRoot);
    };
    if is_ssh_root_id(root) {
        let roots = match current_ssh_roots(deps) {
            Ok(r) => r,
            Err(e) => {
                let (status, body) = app_unreachable(&e);
                return respond_json(request, deps, status, &body);
            }
        };
        let target = match resolve_in_ssh_root(&roots, root, rel) {
            Ok(t) => t,
            Err(d) => return respond_denial(request, deps, d),
        };
        match prepare_ssh_download(deps, &target) {
            Ok((file, name, size)) => {
                (deps.audit)("files", audit_payload("ssh_download", size, 0));
                respond_file(request, deps, file, &name, size, range.as_deref(), inline)
            }
            Err(f) => respond_json(request, deps, f.status, &f.to_json()),
        }
        return;
    }
    let roots = match current_roots(deps) {
        Ok(r) => r,
        Err(e) => {
            let (status, body) = app_unreachable(&e);
            return respond_json(request, deps, status, &body);
        }
    };
    match resolve_in_root(&roots, root, rel).and_then(|r| open_for_download(&r).map(|f| (r, f))) {
        Ok((resolved, (file, size))) => {
            let name = resolved
                .path
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "download".to_string());
            (deps.audit)("files", audit_payload("download", size, 0));
            respond_file(request, deps, file, &name, size, range.as_deref(), inline)
        }
        Err(d) => respond_denial(request, deps, d),
    }
}

/// SSH 先のファイルをダウンロード用に開く（**応答は組まない**）。
///
/// `tiny_http::Request` は応答で消費されるので、失敗しうる処理はここで
/// 先に終わらせてから 1 回だけ応答する（request を Result に載せて持ち回すと
/// エラー型が大きくなり、呼び出し側の分岐も追いにくい）
fn prepare_ssh_download(
    deps: &FilesDeps,
    target: &SshResolved,
) -> Result<(std::fs::File, String, u64), WriteFailure> {
    let opened = open_ssh_preview(deps, target)?;
    let cached = opened["cached_path"].as_str().ok_or_else(|| {
        WriteFailure::app(&crate::RemoteRefusal::FetchedFileLocationUnknown.to_string())
    })?;
    let file = std::fs::File::open(cached).map_err(|e| WriteFailure::app(&format!("{e}")))?;
    let size = file.metadata().map(|m| m.len()).unwrap_or(0);
    Ok((file, tako_core::remote_fs::base_name(&target.path), size))
}

/// ファイルをストリーミングする（ローカルと SSH 先・全体と部分で **1 実装**）。
///
/// 全体でも部分でも `Response` を組み立てるのはここだけ。
/// **`Read` を丸ごとメモリへ載せない**（全体は `from_file`・部分は `Take` で、
/// どちらも tiny_http が読みながら書き出す = 300 MB でも常駐量は増えない）
fn respond_file(
    request: tiny_http::Request,
    deps: &FilesDeps,
    file: std::fs::File,
    name: &str,
    size: u64,
    range: Option<&str>,
    inline: bool,
) {
    use std::io::{Read as _, Seek as _};

    // インライン表示のときだけ実体の型を名乗る（表は `tako_core::open_plan` の 1 本）
    let ctype = if inline {
        tako_core::open_plan::media_type(std::path::Path::new(name))
            .unwrap_or("application/octet-stream")
    } else {
        "application/octet-stream"
    };
    let disposition = if inline {
        content_disposition_inline(name)
    } else {
        content_disposition(name)
    };
    let fallback: &[u8] = if inline { b"inline" } else { b"attachment" };
    // 共通ヘッダ。`Accept-Ranges` は**常に**出す（出さないと `<video>` がシークを諦める）
    let mut common = vec![
        header(b"Content-Type", ctype.as_bytes()),
        header_or(b"Content-Disposition", &disposition, fallback),
        header(b"Accept-Ranges", b"bytes"),
        header(b"Cache-Control", b"no-store, private"),
    ];
    common.extend(deps.cors.clone());

    // 実体（全体 / 部分 / 満たせない）を選ぶ。**組み立てと送出は下の 1 か所だけ**
    // （応答経路を枝ごとに書くと、`no-store` のような共通ヘッダを付け忘れる枝ができる）
    let mut file = file;
    let spec = parse_range(range, size);
    // シークできない実体（あり得ないが）は全体へ倒す = 無言で切らない
    let seeked = match spec {
        RangeSpec::Part { start, .. } => file.seek(std::io::SeekFrom::Start(start)).is_ok(),
        _ => true,
    };
    let (status, reader, len, content_range): (
        u16,
        Box<dyn std::io::Read + Send>,
        u64,
        Option<String>,
    ) = match spec {
        RangeSpec::Part { start, end } if seeked => {
            let len = end - start + 1;
            (
                206,
                Box::new(file.take(len)),
                len,
                Some(format!("bytes {start}-{end}/{size}")),
            )
        }
        RangeSpec::Unsatisfiable => (
            416,
            Box::new(std::io::empty()),
            0,
            Some(format!("bytes */{size}")),
        ),
        _ => (200, Box::new(file), size, None),
    };

    let mut resp = tiny_http::Response::new(
        tiny_http::StatusCode(status),
        common,
        reader,
        Some(len as usize),
        None,
    );
    if let Some(range) = content_range {
        resp = resp.with_header(header_or(b"Content-Range", &range, b"bytes */0"));
    }
    let _ = crate::remote_http_send::respond(request, resp);
}

/// tako app へ届かなかった（両方の読み出し経路で共有する応答）
fn app_unreachable(detail: &str) -> (u16, Value) {
    let f = WriteFailure::app_unreachable(detail);
    (f.status, f.to_json())
}

/// リクエストボディを JSON として読む（上限つき）。
///
/// `remote.rs` にも同名の関数があるが、このモジュールを**単体でテストできる**形に
/// 保つため写しを持つ（`query_value` / `percent_decode` と同じ方針）。
/// #1450 B3（`remote_tasks`）も**この 1 実装を使う**（3 本目の写しを増やさない）
pub(crate) fn read_json_body(request: &mut tiny_http::Request) -> Result<Value, String> {
    use std::io::Read as _;
    let mut body = String::new();
    request
        .as_reader()
        .take(MAX_BODY_BYTES)
        .read_to_string(&mut body)
        .map_err(|_| crate::RemoteRefusal::BodyUnreadable.to_string())?;
    if body.trim().is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_str(&body)
        .map_err(|e| crate::RemoteRefusal::BodyJsonInvalid(e.to_string()).to_string())
}

/// 書き込みのボディ上限。
///
/// 保存 1 回で運ぶのは本文だけ（読んだ時点の内容は**検証子**で預けるので
/// 往復で 2 倍にならない）。本文の上限 `MAX_TEXT_BYTES` に JSON の
/// 符号化ぶんの余裕を足した値にしてある
pub const MAX_BODY_BYTES: u64 = 4 * MAX_TEXT_BYTES;

/// クエリ 1 個を取り出す（`remote.rs` の `query_param` と同じ意味論。
/// このモジュールを単体でテストできるよう写しを持つ）。
///
/// #1450 B3（`remote_tasks`）も**この 1 実装を使う**（3 本目の写しを増やさない）
pub(crate) fn query_value(url: &str, key: &str) -> Option<String> {
    let qs = url.split_once('?')?.1;
    for pair in qs.split('&') {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        if k == key {
            return Some(percent_decode(v));
        }
    }
    None
}

/// `%XX` と `+` を戻す。**認可の検査より前に**必ず通す
/// （符号化したまま検査すると `%2e%2e` が `..` を素通りさせる）
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
                match u8::from_str_radix(hex, 16) {
                    Ok(b) => {
                        out.push(b);
                        i += 3;
                    }
                    Err(_) => {
                        out.push(bytes[i]);
                        i += 1;
                    }
                }
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    // --- テスト用の実ファイル木 ---
    //
    // 実パスは環境ごとに違うので、期待値には**一時ディレクトリからの相対位置**しか書かない
    // （実ユーザー名・実ホームパスをリポジトリへ入れない。#927）

    struct Fixture {
        dir: PathBuf,
        roots: Vec<TreeRoot>,
    }

    impl Fixture {
        /// `root/`（公開）と `outside/`（非公開）を作り、`root/escape` を
        /// `outside` への symlink にする
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "tako-1079-{tag}-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            let root = dir.join("root");
            let outside = dir.join("outside");
            std::fs::create_dir_all(root.join("sub")).expect("root/sub");
            std::fs::create_dir_all(&outside).expect("outside");
            std::fs::write(root.join("hello.txt"), "こんにちは\n").expect("hello");
            std::fs::write(root.join("sub").join("nested.txt"), "nested\n").expect("nested");
            std::fs::write(outside.join("secret.txt"), "SECRET\n").expect("secret");
            #[cfg(unix)]
            std::os::unix::fs::symlink(&outside, root.join("escape")).expect("symlink");

            let payload = json!({
                "tabs": [{
                    "tab": 1,
                    "title": "テスト",
                    "roots": [root.display().to_string()],
                }]
            });
            let roots = roots_from_payload(&payload);
            assert_eq!(roots.len(), 1, "ルートが 1 件組めていること");
            Self { dir, roots }
        }

        fn root_id(&self) -> &str {
            &self.roots[0].id
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            // 一時ディレクトリ配下であることを確かめてから消す（#511 の事故の教訓）
            assert!(
                self.dir.starts_with(std::env::temp_dir()),
                "一時ディレクトリ配下以外は消さない"
            );
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    // --- 受け入れ条件 1: ツリー外を 403 で拒否（総当たり） ---

    /// 「ツリーの外を指す」あらゆる形。**1 つでも通れば認可が破れている**。
    /// FS に依らない形（絶対 / traversal）はホスト OS に関係なく落ちる必要がある
    const ESCAPE_ATTEMPTS: &[(&str, Denial)] = &[
        // 素の traversal
        ("..", Denial::Traversal),
        ("../", Denial::Traversal),
        ("../outside/secret.txt", Denial::Traversal),
        ("sub/../../outside/secret.txt", Denial::Traversal),
        ("./../../outside/secret.txt", Denial::Traversal),
        ("a/b/c/../../../../outside/secret.txt", Denial::Traversal),
        // Windows 区切りでの traversal（POSIX 上でも落とす）
        ("..\\outside\\secret.txt", Denial::Traversal),
        ("sub\\..\\..\\outside", Denial::Traversal),
        // POSIX 絶対パス
        ("/etc/passwd", Denial::AbsolutePath),
        ("/", Denial::AbsolutePath),
        ("//etc/passwd", Denial::AbsolutePath),
        // Windows ドライブ / UNC
        ("C:\\Windows\\System32\\config\\SAM", Denial::AbsolutePath),
        ("c:/Windows", Denial::AbsolutePath),
        ("C:relative", Denial::AbsolutePath),
        ("\\\\server\\share\\x", Denial::AbsolutePath),
        ("\\etc\\passwd", Denial::AbsolutePath),
        // 先頭でない位置のドライブ形（`PathBuf::push` が Windows で全部捨てる）
        ("sub/C:/Windows", Denial::AbsolutePath),
        ("sub\\D:x", Denial::AbsolutePath),
        ("a/b/Z:", Denial::AbsolutePath),
        // 制御文字（ヘッダ・ログ汚染）
        ("a\nb", Denial::Traversal),
        ("a\rb", Denial::Traversal),
        ("a\0b", Denial::Traversal),
    ];

    #[test]
    fn ツリー外を指すあらゆる形が拒否される() {
        let fx = Fixture::new("escape");
        for (attempt, expected) in ESCAPE_ATTEMPTS {
            let got = resolve_in_root(&fx.roots, fx.root_id(), attempt);
            let err = got
                .as_ref()
                .err()
                .copied()
                .unwrap_or_else(|| panic!("素通りした: {attempt:?}"));
            assert_eq!(err, *expected, "拒否の理由が違う: {attempt:?}");
            assert_eq!(err.status(), 403, "認可の失敗は 403: {attempt:?}");
        }
    }

    #[test]
    fn 符号化された形も復号してから検査される() {
        // `%2e%2e` を復号せずに検査すると traversal が素通りする
        for raw in [
            "/api/files?root=r&path=%2e%2e%2fsecret.txt",
            "/api/files?root=r&path=..%2Fsecret.txt",
            "/api/files?root=r&path=%2Fetc%2Fpasswd",
        ] {
            let decoded = query_value(raw, "path").expect("path が取れる");
            assert!(
                check_relative_shape(&decoded).is_err(),
                "復号後に拒否されるべき: {raw}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn 一覧はルート外を指すsymlinkに印を付ける() {
        let fx = Fixture::new("escapemark");
        let listed =
            list_directory(&resolve_in_root(&fx.roots, fx.root_id(), "").unwrap()).unwrap();
        let entries = listed["entries"].as_array().unwrap();
        let escape = entries
            .iter()
            .find(|e| e["name"] == "escape")
            .expect("symlink が一覧に出る");
        assert_eq!(escape["symlink"], true);
        assert_eq!(
            escape["escapes_root"], true,
            "押しても 403 になる行だと分かる印が要る"
        );
        // ルート内の普通のフォルダには印を付けない
        let sub = entries.iter().find(|e| e["name"] == "sub").unwrap();
        assert_eq!(sub["escapes_root"], false);
        assert_eq!(sub["symlink"], false);
    }

    #[cfg(unix)]
    #[test]
    fn ルート内のsymlinkが外を指していたら拒否される() {
        let fx = Fixture::new("symlink");
        // symlink 自身も、その先のファイルも読めてはいけない
        for attempt in ["escape", "escape/secret.txt"] {
            let err = resolve_in_root(&fx.roots, fx.root_id(), attempt)
                .err()
                .unwrap_or_else(|| panic!("symlink 越えが素通りした: {attempt}"));
            assert_eq!(err, Denial::EscapesRoot, "attempt={attempt}");
            assert_eq!(err.status(), 403);
        }
    }

    #[test]
    fn ツリーに出ていないルートは拒否される() {
        let fx = Fixture::new("unknown");
        // 実在 id の綴り違い。**大文字化した id は使わない**: id は 12 桁の小文字
        // 16 進なので (10/16)^12 ≒ 1/280 の割合で数字だけになり、その回は
        // `to_uppercase()` が元と同じ綴り = 実在の id になる（#1229 の真因）。
        // 代わりに長さで必ず外れる形（1 文字短い / 1 文字長い）を置き、
        // 前方一致・後方一致で通してしまう実装も落とす。
        // 大小文字の区別は `ルートidの照合は大小文字を区別する` が別に見る
        let too_short = fx.root_id()[..fx.root_id().len() - 1].to_string();
        let too_long = format!("{}0", fx.root_id());
        for bogus in [
            "",
            "deadbeefdead",
            "../",
            too_short.as_str(),
            too_long.as_str(),
        ] {
            let err = resolve_in_root(&fx.roots, bogus, "hello.txt")
                .err()
                .unwrap_or_else(|| panic!("未知のルートが素通りした: {bogus:?}"));
            assert_eq!(err, Denial::UnknownRoot, "bogus={bogus:?}");
            assert_eq!(err.status(), 403);
        }
    }

    #[test]
    fn ルートidの照合は大小文字を区別する() {
        let fx = Fixture::new("case");
        // fixture のルートは pid 由来のパスなので id の綴りが毎回変わる。
        // ここで見たいのは照合の大小文字区別だけなので、**英字を含む id を据える**
        // （毎回変わる id に「大文字化すれば必ず別物」を期待すると #1229 になる）
        let mut roots = fx.roots.clone();
        roots[0].id = "a1b2c3d4e5f6".to_string();
        assert!(
            resolve_in_root(&roots, "a1b2c3d4e5f6", "hello.txt").is_ok(),
            "据えた id そのものは読める"
        );
        let err = resolve_in_root(&roots, "A1B2C3D4E5F6", "hello.txt")
            .expect_err("大文字の id が素通りした");
        assert_eq!(err, Denial::UnknownRoot);
        assert_eq!(err.status(), 403);
    }

    #[test]
    fn root_idは小文字16進で数字だけにもなりうる() {
        // 「id を大文字化すれば必ず別の綴りになる」は**成り立たない**。
        // 実測（#1229）: これを前提にしたテストは 1000 回中 4 回落ちていた。
        // 入力は固定なので、この検査自体は偶然に依らない
        let all_digits = root_id_of("/tako-1229/2020");
        assert_eq!(
            all_digits, "502281113308",
            "root_id_of の作り方を変えたら、数字だけになる入力を探し直してここへ据えること"
        );
        assert_eq!(
            all_digits.to_uppercase(),
            all_digits,
            "数字だけの id は大文字化しても変わらない"
        );
        for path in ["", "/tako-1229/0", "/tako-1229/2020"] {
            let id = root_id_of(path);
            assert_eq!(id.len(), 12, "id={id}");
            assert!(
                id.chars()
                    .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
                "id は小文字 16 進であること: {id}"
            );
        }
    }

    #[test]
    fn ルートが消えていれば読めなくなる() {
        let fx = Fixture::new("gone");
        // 「ツリーに出ている」ことが認可の正なので、実体が消えれば即座に読めない
        assert!(resolve_in_root(&fx.roots, fx.root_id(), "hello.txt").is_ok());
        std::fs::remove_dir_all(fx.dir.join("root")).expect("root を消す");
        assert_eq!(
            resolve_in_root(&fx.roots, fx.root_id(), "hello.txt").err(),
            Some(Denial::UnknownRoot)
        );
    }

    #[test]
    fn 配下のファイルとフォルダは読める() {
        let fx = Fixture::new("allow");
        for ok in [
            "",
            ".",
            "hello.txt",
            "sub",
            "sub/nested.txt",
            "./sub/nested.txt",
        ] {
            let r = resolve_in_root(&fx.roots, fx.root_id(), ok)
                .unwrap_or_else(|e| panic!("読めるはず: {ok:?} -> {e:?}"));
            assert!(r
                .path
                .starts_with(fx.dir.join("root").canonicalize().unwrap()));
        }
        let listed =
            list_directory(&resolve_in_root(&fx.roots, fx.root_id(), "").unwrap()).unwrap();
        let names: Vec<&str> = listed["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["name"].as_str().unwrap())
            .collect();
        assert!(names.contains(&"hello.txt"), "names={names:?}");
        assert!(names.contains(&"sub"), "names={names:?}");
        // フォルダはすべてファイルより前に並ぶ
        let dirs: Vec<bool> = listed["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["dir"].as_bool().unwrap())
            .collect();
        let first_file = dirs.iter().position(|d| !d).unwrap_or(dirs.len());
        assert!(
            dirs[first_file..].iter().all(|d| !d),
            "フォルダとファイルが混ざっている: {names:?}"
        );
    }

    #[test]
    fn 本文とダウンロードが読める() {
        let fx = Fixture::new("read");
        let resolved = resolve_in_root(&fx.roots, fx.root_id(), "hello.txt").unwrap();
        let content = read_content(&resolved).unwrap();
        assert_eq!(content.text.as_deref(), Some("こんにちは\n"));
        assert!(!content.binary);
        let (_, size) = open_for_download(&resolved).unwrap();
        assert_eq!(size, "こんにちは\n".len() as u64);
        // ディレクトリは本文にもダウンロードにもならない
        let dir = resolve_in_root(&fx.roots, fx.root_id(), "sub").unwrap();
        assert_eq!(read_content(&dir).err(), Some(Denial::NotAFile));
        assert_eq!(open_for_download(&dir).err(), Some(Denial::NotAFile));
        // ファイルは一覧にならない
        assert_eq!(list_directory(&resolved).err(), Some(Denial::NotADirectory));
    }

    #[test]
    fn バイナリは本文を返さない() {
        let fx = Fixture::new("binary");
        std::fs::write(fx.dir.join("root").join("bin.dat"), [0u8, 1, 2, 255]).unwrap();
        let resolved = resolve_in_root(&fx.roots, fx.root_id(), "bin.dat").unwrap();
        let content = read_content(&resolved).unwrap();
        assert!(content.binary);
        assert!(content.text.is_none(), "バイナリの本文は返さない");
    }

    // --- 受け入れ条件 2: role ---

    #[test]
    fn ファイルapiはinteract以上を要求する() {
        for p in ["/api/files", "/api/files/content", "/api/files/download"] {
            assert_eq!(required_role_for(p), Some(DeviceRole::Interact), "path={p}");
        }
        // #1451: 表に無い `/api/files…` は**安全側（Manage）**。
        // 接頭辞で Interact を返していた #1079 の形より強い = 未知の経路が緩まない
        assert_eq!(
            required_role_for("/api/files/anything"),
            Some(DeviceRole::Manage),
            "表に無いパスは安全側へ落ちる"
        );
        assert_eq!(
            required_role_for_method("GET", "/api/files/anything"),
            Some(DeviceRole::Manage),
            "未知の GET が Observe へこぼれない（#1405）"
        );
        // Observe では足りない = 403 になる
        assert!(
            DeviceRole::Observe < DeviceRole::Interact,
            "Observe では足りない"
        );
        assert!(DeviceRole::Interact >= DeviceRole::Interact);
        assert!(DeviceRole::Manage >= DeviceRole::Interact);
        assert!(DeviceRole::Admin >= DeviceRole::Interact);
    }

    #[test]
    fn 未知のメソッドの下限は言わない() {
        // このモジュールが言うのは「下限は Interact」だけ。
        // POST / PUT を安全側（Manage）に倒すかは `remote.rs` の順序が決める（#1079）
        assert_eq!(required_role_for("/api/files"), Some(DeviceRole::Interact));
        assert!(
            DeviceRole::Manage > DeviceRole::Interact,
            "Manage の方が強い"
        );
    }

    #[test]
    fn 担当外のパスには口を出さない() {
        for p in [
            "/api/panes",
            "/api/health",
            "/api/filesystem",
            "/api/file",
            "/api/upload",
        ] {
            assert_eq!(required_role_for(p), None, "path={p}");
        }
    }

    // --- 受け入れ条件 4: 監査にパスが出ない ---

    #[test]
    fn audit_payloadにパスが混ざらない() {
        // 実パスに現れうる特徴的な断片を入れても、監査 JSON には 1 バイトも出ない
        let payload = audit_payload("download", 4096, 0);
        let serialized = payload.to_string();
        for marker in ["/", "\\", ".txt", "root", "path", "name", "file"] {
            assert!(
                !serialized.contains(marker),
                "監査 JSON にパスらしき断片が出た: {marker:?} in {serialized}"
            );
        }
        let keys: std::collections::BTreeSet<&str> = payload
            .as_object()
            .expect("オブジェクト")
            .keys()
            .map(String::as_str)
            .collect();
        let allowed: std::collections::BTreeSet<&str> = AUDIT_KEYS.iter().copied().collect();
        assert_eq!(keys, allowed, "監査キーは許可リストと一致すること");
    }

    #[test]
    fn audit_payloadは持ち出し量だけを残す() {
        let p = audit_payload("content", 1234, 0);
        assert_eq!(p["kind"], "content");
        assert_eq!(p["bytes"], 1234);
        assert_eq!(p["entries"], 0);
    }

    // --- 純粋関数の性質 ---

    #[test]
    fn is_withinは兄弟を配下と誤認しない() {
        assert!(is_within(Path::new("/a/b"), Path::new("/a/b")));
        assert!(is_within(Path::new("/a/b"), Path::new("/a/b/c")));
        // 文字列の前方一致だと通ってしまう形
        assert!(!is_within(Path::new("/a/b"), Path::new("/a/bc")));
        assert!(!is_within(Path::new("/a/b"), Path::new("/a/b-x/y")));
        assert!(!is_within(Path::new("/a/b"), Path::new("/a")));
    }

    #[test]
    fn 空と単なるドットは配下として許す() {
        assert!(check_relative_shape("").is_ok());
        assert!(check_relative_shape(".").is_ok());
        assert!(check_relative_shape("./a/b").is_ok());
        assert!(
            check_relative_shape("a..b").is_ok(),
            "名前の中の .. は traversal ではない"
        );
        assert!(check_relative_shape("..a").is_ok());
        assert!(check_relative_shape("a/..b/c").is_ok());
    }

    #[test]
    fn content_dispositionはヘッダを壊せない() {
        // 改行・引用符・セミコロンを入れてもヘッダの構造が壊れない
        let evil = "a\"; drop\r\nX-Evil: 1\r\n\r\n.txt";
        let got = content_disposition(evil);
        assert!(!got.contains('\r') && !got.contains('\n'), "got={got}");
        assert!(!got.contains("X-Evil: 1;"), "got={got}");
        // ASCII 側は安全文字だけ
        let ascii = got
            .split('"')
            .nth(1)
            .expect("filename=\"...\" がある")
            .to_string();
        assert!(
            ascii
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')),
            "ascii={ascii}"
        );
        // 非 ASCII は filename* に UTF-8 で載る
        let jp = content_disposition("報告書.pdf");
        assert!(jp.contains("filename*=UTF-8''"), "jp={jp}");
        assert!(jp.contains("%E5%A0%B1"), "jp={jp}");
        // 安全文字が 1 つも無い名前でも空にならない
        assert!(content_disposition("///").contains("\"download\""));
    }

    /// #1472: インライン版は**同じ組み立て**で先頭の語だけが違う
    #[test]
    fn inlineのdispositionは組み立てを共有する() {
        let att = content_disposition("報告書.pdf");
        let inl = content_disposition_inline("報告書.pdf");
        assert!(att.starts_with("attachment; "), "att={att}");
        assert!(inl.starts_with("inline; "), "inl={inl}");
        assert_eq!(
            att.trim_start_matches("attachment; "),
            inl.trim_start_matches("inline; "),
            "名前の逃がし方が 2 通りに割れている"
        );
        // ヘッダを壊せないのも同じ（1 実装なので当然だが、外れたら落とす）
        let evil = content_disposition_inline("a\"; drop\r\nX-Evil: 1\r\n\r\n.txt");
        assert!(!evil.contains('\r') && !evil.contains('\n'), "evil={evil}");
    }

    /// #1472: `Range` の解釈（**この 1 実装だけが Range を読む**）
    #[test]
    fn rangeの解釈() {
        use RangeSpec::*;
        const TOTAL: u64 = 1000;
        // ヘッダが無い / 単位が違う / 複数範囲 / 壊れている → 全体
        assert_eq!(parse_range(None, TOTAL), Whole);
        assert_eq!(parse_range(Some("items=0-9"), TOTAL), Whole);
        assert_eq!(parse_range(Some("bytes=0-9,20-29"), TOTAL), Whole);
        assert_eq!(parse_range(Some("bytes=abc"), TOTAL), Whole);
        assert_eq!(parse_range(Some("bytes=x-9"), TOTAL), Whole);
        assert_eq!(parse_range(Some("bytes=0-x"), TOTAL), Whole);
        // 通常の範囲（両端を含む）
        assert_eq!(
            parse_range(Some("bytes=0-1"), TOTAL),
            Part { start: 0, end: 1 }
        );
        assert_eq!(
            parse_range(Some("BYTES=100-199"), TOTAL),
            Part {
                start: 100,
                end: 199
            },
            "単位の綴りは大文字小文字を問わない"
        );
        // 終端が実体を超えたら末尾へ丸める
        assert_eq!(
            parse_range(Some("bytes=990-99999"), TOTAL),
            Part {
                start: 990,
                end: 999
            }
        );
        // 開いた範囲は末尾まで
        assert_eq!(
            parse_range(Some("bytes=999-"), TOTAL),
            Part {
                start: 999,
                end: 999
            }
        );
        // 末尾 n バイト
        assert_eq!(
            parse_range(Some("bytes=-10"), TOTAL),
            Part {
                start: 990,
                end: 999
            }
        );
        assert_eq!(
            parse_range(Some("bytes=-99999"), TOTAL),
            Part { start: 0, end: 999 },
            "実体より長い suffix は先頭で止める"
        );
        // 満たせない
        assert_eq!(parse_range(Some("bytes=1000-"), TOTAL), Unsatisfiable);
        assert_eq!(parse_range(Some("bytes=1000-1009"), TOTAL), Unsatisfiable);
        assert_eq!(parse_range(Some("bytes=-0"), TOTAL), Unsatisfiable);
        assert_eq!(
            parse_range(Some("bytes=0-0"), 0),
            Unsatisfiable,
            "長さ 0 の実体"
        );
        assert_eq!(
            parse_range(None, 0),
            Whole,
            "Range が無ければ 0 バイトでも 200"
        );
    }

    /// #1472: 部分の長さが「両端を含む」勘定になっている（オフバイワン検出）
    #[test]
    fn 部分の長さは両端を含む() {
        for (spec, want_len) in [
            ("bytes=0-0", 1u64),
            ("bytes=0-1", 2),
            ("bytes=0-999", 1000),
            ("bytes=-1", 1),
            ("bytes=500-", 500),
        ] {
            let RangeSpec::Part { start, end } = parse_range(Some(spec), 1000) else {
                panic!("{spec}: 部分にならない");
            };
            assert_eq!(end - start + 1, want_len, "{spec}");
            assert!(end < 1000, "{spec}: 終端が実体の外");
        }
    }

    #[test]
    fn content_dispositionはどんな名前でもヘッダとして組める() {
        // 落とし込みが効いていれば tiny_http が必ず受理する = fallback へ落ちない
        let long = "x".repeat(300);
        for name in [
            "ok.txt",
            "報告書.pdf",
            "a\"; X-Evil: 1\r\n\r\n.txt",
            "\u{0}\u{1}\u{7f}",
            "///",
            "スペース あり.txt",
            "emoji-\u{1F600}.png",
            long.as_str(),
        ] {
            let value = content_disposition(name);
            assert!(
                tiny_http::Header::from_bytes(&b"Content-Disposition"[..], value.as_bytes())
                    .is_ok(),
                "ヘッダとして組めない: name={name:?} value={value}"
            );
        }
    }

    #[test]
    fn percent_decodeは壊れた入力でも落ちない() {
        assert_eq!(percent_decode("a%2Fb"), "a/b");
        assert_eq!(percent_decode("a+b"), "a b");
        assert_eq!(percent_decode("%zz"), "%zz");
        assert_eq!(percent_decode("%2"), "%2");
        assert_eq!(percent_decode(""), "");
        assert_eq!(percent_decode("%E6%97%A5"), "日");
    }

    #[test]
    fn ルート一覧はidを重複させず同じパスを二重に出さない() {
        let payload = json!({
            "tabs": [
                { "tab": 1, "title": "A", "roots": ["/w/one", "/w/two"] },
                // 別タブに同じパスが出ていても 1 件だけ
                { "tab": 2, "title": "B", "roots": ["/w/one", "/w/three"] },
            ]
        });
        let roots = roots_from_payload(&payload);
        assert_eq!(roots.len(), 3, "{roots:?}");
        let ids: std::collections::HashSet<&str> = roots.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids.len(), 3, "id が重複している: {roots:?}");
        assert_eq!(roots[0].name, "one");
        assert_eq!(roots[0].tab, 1);
        assert_eq!(roots[2].tab, 2);
        // 空・壊れた payload でも落ちない
        assert!(roots_from_payload(&json!({})).is_empty());
        assert!(roots_from_payload(&json!({ "tabs": [{ "tab": 1 }] })).is_empty());
    }

    #[test]
    fn root_idは決定的で12桁() {
        let a = root_id_of("/w/project");
        assert_eq!(a.len(), 12);
        assert_eq!(a, root_id_of("/w/project"));
        assert_ne!(a, root_id_of("/w/project2"));
        // パスの断片が id から復元できない（URL に絶対パスを載せない目的）
        assert!(!a.contains("project"));
    }

    // --- 検証子（#1084） ---

    #[test]
    fn 検証子は内容が変われば変わる() {
        let a = content_etag(b"hello\n");
        assert_eq!(a, content_etag(b"hello\n"), "同じ内容なら同じ");
        assert_ne!(a, content_etag(b"hello!\n"), "1 文字違えば変わる");
        // 長さが同じでも内容が違えば変わる（長さだけの比較へ退化していない）
        assert_ne!(content_etag(b"abcdef"), content_etag(b"abcdeg"));
        // 内容が同じでも長さが違えば変わる（ハッシュ衝突の保険として長さを併記している）
        assert!(a.starts_with("6-"), "長さが先頭に出る: {a}");
        assert_eq!(content_etag(b""), format!("0-{:016x}", fnv1a64(b"")));
    }

    #[test]
    fn 検証子は日本語でも決定的() {
        let text = "日本語の本文\nと 2 行目\n";
        assert_eq!(content_etag(text.as_bytes()), content_etag(text.as_bytes()));
        assert_ne!(
            content_etag(text.as_bytes()),
            content_etag("日本語の本文\nと 3 行目\n".as_bytes())
        );
    }

    // --- SSH 先のルート（#1085） ---

    fn ssh_payload() -> Value {
        json!({
            "tabs": [
                {
                    "tab": 1,
                    "title": "作業",
                    "remote_folders": [
                        {
                            "host": "linuxbox",
                            "path": "/home/testuser/proj",
                            "label": "linuxbox:/home/testuser/proj",
                            "state": "loaded",
                            "connected": true,
                            "placement": "leading",
                        },
                        {
                            "host": "winbox",
                            "path": "/C:/Users/winuser/dev",
                            "label": "winbox:/C:/Users/winuser/dev",
                            "state": "loaded",
                            "connected": false,
                            "placement": "trailing",
                        }
                    ],
                },
                {
                    // 同じ (host, path) が別タブにも出ている = 1 件に畳む
                    "tab": 2,
                    "title": "別タブ",
                    "remote_folders": [{
                        "host": "linuxbox",
                        "path": "/home/testuser/proj",
                        "connected": true,
                    }],
                }
            ]
        })
    }

    #[test]
    fn ssh先ルートは重複を畳んで並ぶ() {
        let roots = ssh_roots_from_payload(&ssh_payload());
        assert_eq!(roots.len(), 2, "同じ (host, path) は 1 件: {roots:?}");
        assert_eq!(roots[0].host, "linuxbox");
        assert_eq!(roots[0].name, "proj");
        assert!(roots[0].connected);
        assert_eq!(roots[0].placement.as_deref(), Some("leading"));
        // Windows の相手は `/C:/...` で来る（表示名は末尾だけ）
        assert_eq!(roots[1].name, "dev");
        assert!(!roots[1].connected, "切断中も一覧には出る");
    }

    #[test]
    fn ssh先ルートのidはローカルと取り違えない() {
        let roots = ssh_roots_from_payload(&ssh_payload());
        for r in &roots {
            assert!(is_ssh_root_id(&r.id), "SSH 先の id: {}", r.id);
        }
        // ローカルの id は 16 進数なので `s` で始まることが構造的に無い
        for path in ["/w/a", "/w/b", "/Users/testuser/dev/tako", "/"] {
            let id = root_id_of(path);
            assert!(!is_ssh_root_id(&id), "ローカルの id が SSH に見える: {id}");
            assert!(
                id.chars().all(|c| c.is_ascii_hexdigit()),
                "ローカルの id は 16 進数: {id}"
            );
        }
    }

    #[test]
    fn ssh先の相対パスは配下に閉じる() {
        let roots = ssh_roots_from_payload(&ssh_payload());
        let id = roots[0].id.clone();

        // 配下は解決できる
        let ok = resolve_in_ssh_root(&roots, &id, "src/main.rs").expect("配下");
        assert_eq!(ok.path, "/home/testuser/proj/src/main.rs");
        assert_eq!(ok.rel, "src/main.rs");
        assert_eq!(ok.host, "linuxbox");
        // ルート自身
        let root_self = resolve_in_ssh_root(&roots, &id, "").expect("ルート自身");
        assert_eq!(root_self.path, "/home/testuser/proj");
        assert_eq!(root_self.rel, "");

        // 外へ出る形はすべて落ちる（ローカルと同じ純粋関数を通っている）
        for bad in [
            "..",
            "../secret",
            "src/../../secret",
            "/etc/passwd",
            "\\\\server\\share",
            "C:/Windows",
            "src/C:/Windows",
            "src\\..\\..\\secret",
            "src/\u{0}etc",
        ] {
            let denied = resolve_in_ssh_root(&roots, &id, bad).expect_err(bad);
            assert_eq!(denied.status(), 403, "{bad} は 403: {denied:?}");
        }

        // ツリーに出ていないルートは拒否
        let unknown = resolve_in_ssh_root(&roots, "s-000000000000", "x").expect_err("未知");
        assert_eq!(unknown, Denial::UnknownRoot);
    }

    #[test]
    fn ssh先のルートが閉じられれば読めなくなる() {
        let roots = ssh_roots_from_payload(&ssh_payload());
        let id = roots[0].id.clone();
        assert!(resolve_in_ssh_root(&roots, &id, "src").is_ok());
        // Mac 側でフォルダを閉じた = 一覧から消えた状態
        let closed = ssh_roots_from_payload(&json!({ "tabs": [] }));
        assert_eq!(
            resolve_in_ssh_root(&closed, &id, "src"),
            Err(Denial::UnknownRoot),
            "一覧から消えたら同じ id でも読めない"
        );
    }

    // --- 書き込みの role と失敗の形（#1084 / #1085） ---

    // --- ショートカットの飛び先（#1451） ---

    fn root_for(id: &str, path: &str, kind: RootKind) -> TreeRoot {
        TreeRoot {
            id: id.to_string(),
            path: PathBuf::from(path),
            name: path.to_string(),
            tab: 0,
            tab_title: String::new(),
            kind,
        }
    }

    /// 実測で見つけた回帰（#1451）: ツリーのルートの方が相対パスは短いので、
    /// 「深い方を採る」だけだと**飛び先がツリーの開閉に左右される**
    /// （Mac 側でそのフォルダを閉じた瞬間にショートカットが 403 になる）
    #[test]
    fn ショートカットの飛び先は全体閲覧のルートを選ぶ() {
        let roots = vec![
            root_for("aaaaaaaaaaaa", "/home/testuser", RootKind::Tree),
            root_for(FS_ROOT_ID, "/", RootKind::Fs),
        ];
        let (root, rel) = shortcut_target(&roots, "/home/testuser/dev/proj").expect("解決できる");
        assert_eq!(
            root, FS_ROOT_ID,
            "ツリーのルートを選んでいる（開閉に左右される）"
        );
        assert_eq!(rel, "home/testuser/dev/proj");

        // `fs` が無いとき（legacy 腕）だけツリー側へ落ちる
        let only_tree = vec![root_for("aaaaaaaaaaaa", "/home/testuser", RootKind::Tree)];
        let (root, rel) = shortcut_target(&only_tree, "/home/testuser/dev").expect("解決できる");
        assert_eq!(root, "aaaaaaaaaaaa");
        assert_eq!(rel, "dev");

        // どこにも当たらなければ None（PWA は「今は開けない」と出す）
        assert!(shortcut_target(&only_tree, "/elsewhere/x").is_none());
    }

    /// 全体閲覧のルートが複数（Windows のドライブ）なら、深い方 = 相対が短い方を選ぶ。
    ///
    /// **Windows でしか回せない**: 配下判定は `Path::strip_prefix`（= コンポーネント単位）で、
    /// `\\` が区切りかどうかはホスト OS が決める。macOS では `D:\work\proj` が
    /// 1 コンポーネントになるので、この形は Windows のランナーでだけ意味を持つ
    #[cfg(windows)]
    #[test]
    fn 複数のドライブからは深い方を選ぶ() {
        let roots = vec![
            root_for("fs-c", "C:\\", RootKind::Fs),
            root_for("fs-d", "D:\\", RootKind::Fs),
        ];
        let (root, _) = shortcut_target(&roots, "D:\\work\\proj").expect("解決できる");
        assert_eq!(root, "fs-d");
    }

    #[test]
    fn 書き込みパスは明示列挙されている() {
        assert!(is_write_path("/api/files/content"));
        assert!(is_write_path("/api/files/push"));
        // 列挙外は書き込み扱いにしない（`remote.rs` 側で Manage のまま残る）
        for p in [
            "/api/files",
            "/api/files/download",
            "/api/files/pending",
            "/api/files/wipe",
            "/api/files/content/x",
        ] {
            assert!(!is_write_path(p), "{p} が書き込み扱いになっている");
        }
        // 本文を書き換える経路は読み出しと同じ Interact 以上（#1084 / #1085）
        for (m, p) in [("PUT", "/api/files/content"), ("POST", "/api/files/push")] {
            assert_eq!(
                required_role_for_method(m, p),
                Some(DeviceRole::Interact),
                "{m} {p}"
            );
        }
        // #1451: ショートカットの編集は Manage（読み出しより強い）
        assert!(is_write_path("/api/files/shortcuts"));
        for m in ["POST", "DELETE"] {
            assert_eq!(
                required_role_for_method(m, "/api/files/shortcuts"),
                Some(DeviceRole::Manage),
                "{m} /api/files/shortcuts"
            );
        }
    }

    #[test]
    fn 書き込みの失敗は理由と次の一手を日英で返す() {
        let cases = vec![
            (WriteFailure::conflict(""), 409, "conflict"),
            (WriteFailure::busy_editing(), 409, "busy_editing"),
            (WriteFailure::not_text(), 400, "not_text"),
            (WriteFailure::read_only(), 403, "read_only"),
            (WriteFailure::missing_etag(), 400, "missing_etag"),
            (WriteFailure::too_large(MAX_TEXT_BYTES), 413, "too_large"),
            // 詳細（app / remote 側の理由）は**そのまま通す**ので、
            // 日英の検査には ASCII の詳細を使う（下で通し方を別に固定する）
            (
                WriteFailure::remote_pending("unreachable", "no route to host"),
                502,
                "remote_pending",
            ),
        ];
        for (f, status, kind) in cases {
            assert_eq!(f.status, status, "{kind}");
            // `error` は daemon の表示言語（#2365 の続き）、`error_en` は常に英語
            let body = f.to_json_in(tako_core::i18n::Lang::Ja);
            assert_eq!(body["kind"].as_str(), Some(kind));
            let ja = body["error"].as_str().unwrap_or_default();
            let en = body["error_en"].as_str().unwrap_or_default();
            assert!(!ja.is_empty() && !en.is_empty(), "{kind} は日英とも要る");
            assert!(
                ja.chars().any(|c| c as u32 > 0x3000),
                "{kind} の日本語が英語のまま: {ja}"
            );
            assert!(en.is_ascii(), "{kind} の英語に日本語が混ざる: {en}");
            let en_body = f.to_json_in(tako_core::i18n::Lang::En);
            assert_eq!(en_body["error"].as_str(), Some(en), "{kind} の英語表示");
            assert_eq!(en_body["error_en"].as_str(), Some(en), "{kind}");
            assert_eq!(en_body["kind"].as_str(), Some(kind), "{kind}");
        }
        // 退避されたことは機械可読に載る（PWA が「送り直す」を出す材料）
        let pending = WriteFailure::remote_pending("unreachable", "x").to_json();
        assert_eq!(pending["pending"].as_bool(), Some(true));
        assert_eq!(pending["remote_kind"].as_str(), Some("unreachable"));

        // remote / app 側の理由は**言い換えず**日英どちらにもそのまま入る
        // （daemon で書き直すと「なぜ送れないか」が消える）
        let detail = "ssh: connect to host … port 22: Operation timed out";
        for body in [
            WriteFailure::remote_pending("unreachable", detail).to_json(),
            WriteFailure::conflict(detail).to_json(),
            WriteFailure::app(detail).to_json(),
        ] {
            for key in ["error", "error_en"] {
                assert!(
                    body[key].as_str().unwrap_or_default().contains(detail),
                    "{key} に理由が入っていない: {body}"
                );
            }
        }
    }

    #[test]
    fn パスの拒否はそのまま書き込みの失敗になる() {
        // 読み出しの拒否種別が書き込み側で消えない（403 が 500 に化けない等）
        for d in [
            Denial::UnknownRoot,
            Denial::Traversal,
            Denial::AbsolutePath,
            Denial::EscapesRoot,
            Denial::NotFound,
        ] {
            let f: WriteFailure = d.into();
            assert_eq!(f.status, d.status(), "{d:?}");
            assert_eq!(f.kind, d.kind(), "{d:?}");
        }
    }

    #[test]
    fn テキストとして編集できる種別だけを通す() {
        assert!(mode_is_text("code"));
        assert!(mode_is_text("markdown"));
        for mode in ["image", "pdf", "video", "changelog", ""] {
            assert!(!mode_is_text(mode), "{mode} を編集可にしている");
        }
    }

    #[test]
    fn 本文の応答に検証子が載る() {
        let fx = Fixture::new("etag");
        let resolved = resolve_in_root(&fx.roots, fx.root_id(), "hello.txt").expect("解決");
        let content = read_content(&resolved).expect("読める");
        let body = content_payload(&resolved, &content);
        let etag = body["etag"].as_str().expect("検証子が載る");
        assert_eq!(etag, content_etag("こんにちは\n".as_bytes()));
        assert_eq!(body["ssh"].as_bool(), Some(false));

        // バイナリ・大きすぎるものには検証子を付けない = 書き込めない
        let bin = fx.dir.join("root").join("bin.dat");
        std::fs::write(&bin, [0u8, 1, 2]).expect("bin");
        let resolved = resolve_in_root(&fx.roots, fx.root_id(), "bin.dat").expect("解決");
        let content = read_content(&resolved).expect("読める");
        let body = content_payload(&resolved, &content);
        assert!(body["etag"].is_null(), "バイナリに検証子を付けない");
    }
}
