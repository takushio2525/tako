//! preview — プレビューペイン（コード / Markdown / 画像 / PDF）の読み込みと整形
//!
//! GPUI 非依存（描画は main.rs 側）。シンタックスハイライトは syntect だが、
//! 将来 tree-sitter へ差し替えられるよう [`Highlighter`] trait で抽象化する
//! （`architecture.md`「コンセプト②の実現」。ユーザー指示）。
//! Markdown は pulldown-cmark でイベントストリームをブロック列へ写す。
//! 画像は生バイトを保持し GPUI 側でデコードする（FR-3.10）。
//! PDF は抽象境界 B12（[`crate::platform::pdf`]）がページを画像へレンダリングする（FR-3.4）。

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak};
use std::time::{Duration, Instant};

use tako_control::protocol::PreviewModeWire;
use tako_core::{
    PdfLinks, PreviewOutline, PreviewOutlineItem, PreviewOutlineTarget, SearchHit, SearchOptions,
    TextBuffer,
};

use crate::platform;

/// 読み込みの上限（巨大ファイルで UI を固めない。超過分は切り詰めて理由と値を明示する）。
/// 値の正本は `tako_core::preview_limit`（#1660。10 MB / 10 万行。編集の上限も同じ）
pub(crate) const MAX_BYTES: usize = tako_core::preview_limit::MAX_BYTES;
const MAX_LINES: usize = tako_core::preview_limit::MAX_LINES;

/// 表示行の版（#1660）。本文の表示行を差し替えるたびに進める。
/// 描画は表示行から行テキスト・行頭を毎フレーム作り直していた（10 万行で 7.8ms）ので、
/// 版が同じなら前のフレームのものを使い回す。0 は使わない（未計算と区別する）
static CONTENT_REV: AtomicU64 = AtomicU64::new(0);

pub(crate) fn next_content_rev() -> u64 {
    CONTENT_REV.fetch_add(1, Ordering::Relaxed) + 1
}

/// プレビューの表示モード（ワイヤ表現 `PreviewModeWire` と 1:1）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewMode {
    Code,
    Markdown,
    Image,
    Pdf,
    Video,
}

impl PreviewMode {
    pub fn to_wire(self) -> PreviewModeWire {
        match self {
            PreviewMode::Code => PreviewModeWire::Code,
            PreviewMode::Markdown => PreviewModeWire::Markdown,
            PreviewMode::Image => PreviewModeWire::Image,
            PreviewMode::Pdf => PreviewModeWire::Pdf,
            PreviewMode::Video => PreviewModeWire::Video,
        }
    }

    pub fn from_wire(wire: PreviewModeWire) -> Self {
        match wire {
            PreviewModeWire::Code => PreviewMode::Code,
            PreviewModeWire::Markdown => PreviewMode::Markdown,
            PreviewModeWire::Image => PreviewMode::Image,
            PreviewModeWire::Pdf => PreviewMode::Pdf,
            PreviewModeWire::Video => PreviewMode::Video,
        }
    }
}

/// ハイライト済みテキストの 1 区間。色はハイライタのテーマ由来（theme 非依存の生 RGB）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub color: Option<tako_core::Rgb>,
    pub bold: bool,
    pub italic: bool,
}

/// ハイライト済みの 1 行
pub type Line = Vec<Span>;

/// Markdown のインライン 1 区間（強調・インラインコード等のスタイルフラグ付き）
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MdSpan {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub strike: bool,
    /// リンクなら md に書かれた遷移先（`None` = リンクではない）。
    /// 装飾（accent + 下線）は `is_some()` で判定し、⌘+クリックで開くかは
    /// `tako_core::md_links::browser_url` の判定に従う（#680）
    pub link_url: Option<String>,
}

impl MdSpan {
    /// リンクの一部か（装飾判定用）
    pub fn is_link(&self) -> bool {
        self.link_url.is_some()
    }
}

/// 表セルの配置（GFM の `:---` / `:---:` / `---:`。FR-3.3）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MdAlign {
    /// 指定なし（`---`）。左寄せで描く
    #[default]
    None,
    Left,
    Center,
    Right,
}

/// 表の 1 セル（インライン装飾を保持する）
pub type MdCell = Vec<MdSpan>;

/// Markdown のブロック（描画単位。FR-3.3）。
///
/// 引用・リストの入れ子は「ブロックを再帰させる」のではなく、各ブロックが自分の
/// 引用深さ・リスト段を持つフラット構造で表す。1 ブロック = 1 描画要素を保てるので
/// 目次ジャンプ（Issue #232）のブロック番号がそのまま子要素の添字になる。
#[derive(Debug, Clone, PartialEq)]
pub struct MdBlock {
    pub kind: MdBlockKind,
    /// 引用のネスト深さ（0 = 引用外）。引用内のリスト・コードブロックも同じ帯に入る
    pub quote_depth: usize,
    /// リストのネスト段（1 = 最上位のリスト項目、0 = リスト外）。
    /// リスト項目に属する段落・コードブロックの字下げにも使う
    pub list_depth: usize,
}

impl MdBlock {
    fn new(kind: MdBlockKind) -> Self {
        Self {
            kind,
            quote_depth: 0,
            list_depth: 0,
        }
    }

    fn nested(kind: MdBlockKind, quote_depth: usize, list_depth: usize) -> Self {
        Self {
            kind,
            quote_depth,
            list_depth,
        }
    }
}

/// ブロックの種別
#[derive(Debug, Clone, PartialEq)]
pub enum MdBlockKind {
    Heading {
        level: u8,
        spans: Vec<MdSpan>,
    },
    Paragraph {
        spans: Vec<MdSpan>,
    },
    /// リスト項目
    ListItem {
        /// 番号付きなら表示番号、箇条書きなら None
        ordered: Option<u64>,
        /// タスクリスト（`- [ ]` / `- [x]`）なら完了フラグ
        task: Option<bool>,
        /// 同じ項目の 2 つ目以降のブロック（マーカーを描かず字下げだけ揃える）
        continuation: bool,
        spans: Vec<MdSpan>,
    },
    /// コードブロック（```lang はハイライトして保持する）
    CodeBlock {
        /// フェンスの info 文字列（言語指定なし / インデントコードは None）
        lang: Option<String>,
        lines: Vec<Line>,
    },
    /// GFM テーブル（Issue #656）
    Table {
        /// 列ごとの配置。列数の正はこの長さ
        align: Vec<MdAlign>,
        header: Vec<MdCell>,
        rows: Vec<Vec<MdCell>>,
    },
    Rule,
}

/// 画像データ（生バイトを保持。GPUI 側で Image::from_bytes してデコードする）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageData {
    pub bytes: Vec<u8>,
    pub format: ImageFileFormat,
    /// ヘッダだけから取得したデコード後の pixel size。SVG など取得不能時は None。
    pub pixel_size: Option<(u32, u32)>,
}

/// 対応画像フォーマット（GPUI の ImageFormat と 1:1 だが GPUI 非依存にする）。
/// 形式の正本は言語の同定の表（`tako_core::file_type`。#1948）
pub use tako_core::file_type::ImageFormat as ImageFileFormat;

/// PDF テキスト行 1 本分（ページ内で改行区切り）
#[derive(Debug, Clone, PartialEq)]
pub struct PdfCharBox {
    pub byte_range: std::ops::Range<usize>,
    /// PDF 座標系での文字バウンディングボックス [x, y, width, height]
    pub bbox: [f64; 4],
}

/// PDF テキスト行 1 本分（ページ内で改行区切り）
#[derive(Debug, Clone, PartialEq)]
pub struct PdfTextLine {
    pub text: String,
    /// PDF 座標系での行バウンディングボックス [x, y, width, height]
    /// （PDF 座標は左下原点。描画時にスクリーン座標に変換する）
    pub bbox: [f64; 4],
    /// 文字単位の矩形。ヒットテストと選択ハイライトはこれを使う
    pub char_boxes: Vec<PdfCharBox>,
}

/// PDF データ（全ページの圧縮 PNG を保持し、表示近傍だけデコードして閲覧）
#[derive(Debug, Clone, PartialEq)]
pub struct PdfData {
    /// 各ページの PNG バイト列（Core Graphics でレンダリング済み）
    pub pages: Vec<Vec<u8>>,
    pub total_pages: usize,
    /// ページごとのテキスト行（テキスト選択用。テキストレイヤがない PDF では空）
    pub text_layers: Vec<Vec<PdfTextLine>>,
    /// ページごとの PDF 座標系でのサイズ [width, height]
    pub page_sizes: Vec<[f64; 2]>,
    /// 現在の PNG を生成した表示条件。ウィンドウ scale・ズーム・幅を量子化して
    /// background 再ラスタライズと PreviewImageCache の世代判定に使う。
    pub raster_key: PdfRasterKey,
    /// ページごとの実ラスタライズ解像度 [pixel width, pixel height]。
    /// 品質検証とキャッシュ整合性の確認に使う。
    pub pixel_sizes: Vec<[u32; 2]>,
    /// PDF アノテーションから抽出したリンク一覧（#271。ロード時に 1 回構築）。
    pub links: Arc<PdfLinks>,
    /// 見えていない間にページ PNG を手放したページ（#2009。空 = 手放していない）。
    ///
    /// 手放したページは `pages[i]` が空になるが、**描画失敗の空ページと違って並びから
    /// 外さない**（同じ寸法の空白で置き、スクロール位置とページ番号を保つ）。
    /// 表に戻したら同じ `raster_key` で全ページを background で再ラスタし、戻ったら空にする
    pub released: Vec<bool>,
}

impl PdfData {
    /// このページを見えていない間に手放したか（#2009）
    pub fn page_released(&self, index: usize) -> bool {
        self.released.get(index).copied().unwrap_or(false)
    }

    /// 手放したページが 1 つでもあるか（#2009。表に戻したら再ラスタする合図）
    pub fn has_released_pages(&self) -> bool {
        self.released.iter().any(|r| *r)
    }

    /// ページを並びに出すか: PNG がある・または手放しただけ（#2009）。
    /// 描画に失敗した空ページだけを外す（#168 からの扱い）
    pub fn page_in_layout(&self, index: usize) -> bool {
        self.pages.get(index).is_some_and(|png| !png.is_empty()) || self.page_released(index)
    }

    /// `keep` の外のページ PNG を手放す（#2009）。手放した bytes を返す
    pub fn release_pages_outside(&mut self, keep: std::ops::Range<usize>) -> u64 {
        let mut freed = 0u64;
        if self.released.len() < self.pages.len() {
            self.released.resize(self.pages.len(), false);
        }
        for (i, png) in self.pages.iter_mut().enumerate() {
            if keep.contains(&i) || png.is_empty() {
                continue;
            }
            freed += png.len() as u64;
            *png = Vec::new();
            self.released[i] = true;
        }
        freed
    }

    /// 抱えているページ PNG の合計 bytes（#2009。`tako preview-cache` の source_bytes）
    pub fn source_bytes(&self) -> u64 {
        self.pages.iter().map(|png| png.len() as u64).sum()
    }
}

/// PDF 再ラスタライズのキャッシュキー（#231 / #234）。
///
/// 連続リサイズやピンチでキーが無制限に増えないよう、表示幅は 64 logical px、
/// device scale と zoom は 1% 単位へ量子化する。対象ピクセル幅は安全上 4096 px を上限とする。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PdfRasterKey {
    pub device_scale_percent: u16,
    pub zoom_percent: u16,
    pub logical_width_bucket: u32,
}

impl PdfRasterKey {
    const WIDTH_BUCKET: u32 = 64;
    const MIN_PIXEL_WIDTH: u32 = 256;
    const MAX_PIXEL_WIDTH: u32 = 4096;

    pub fn for_view(device_scale: f32, zoom: f32, logical_width: f32) -> Self {
        let device_scale_percent = (device_scale.clamp(1.0, 4.0) * 100.0).round() as u16;
        let zoom_percent = (zoom.clamp(0.25, 4.0) * 100.0).round() as u16;
        let width = logical_width.max(1.0).ceil() as u32;
        let logical_width_bucket = width.div_ceil(Self::WIDTH_BUCKET) * Self::WIDTH_BUCKET;
        Self {
            device_scale_percent,
            zoom_percent,
            logical_width_bucket,
        }
    }

    pub fn target_pixel_width(self) -> u32 {
        let width = self.logical_width_bucket as f64
            * f64::from(self.device_scale_percent)
            * f64::from(self.zoom_percent)
            / 10_000.0;
        (width.ceil() as u32).clamp(Self::MIN_PIXEL_WIDTH, Self::MAX_PIXEL_WIDTH)
    }
}

/// background ラスタライズの戻り値。テキストレイヤは scale 非依存なので含めず再利用する。
pub struct PdfRasterizedPages {
    pub pages: Vec<Vec<u8>>,
    pub total_pages: usize,
    pub page_sizes: Vec<[f64; 2]>,
    pub pixel_sizes: Vec<[u32; 2]>,
}

/// 動画のメタ情報 + サムネイル（ffmpeg で抽出）
#[derive(Debug, Clone, PartialEq)]
pub struct VideoData {
    /// サムネイル画像（PNG バイト列。ffmpeg 未インストール時は空）
    pub thumbnail: Vec<u8>,
    /// 動画の長さ（秒。取得できなければ None）
    pub duration: Option<f64>,
    /// 解像度（幅 x 高さ。取得できなければ None）
    pub resolution: Option<(u32, u32)>,
    /// コーデック名（"h264" 等。取得できなければ None）
    pub codec: Option<String>,
    /// ファイルサイズ（バイト）
    pub file_size: u64,
}

/// チェンジログビューの 1 コミットエントリ（Issue #338）
#[derive(Debug, Clone, PartialEq)]
pub struct ChangelogEntry {
    pub commit: tako_core::GitCommit,
    /// diff 展開中なら Some（hunks）。折りたたみ中なら None
    pub expanded_diff: Option<Vec<tako_core::DiffHunk>>,
}

/// チェンジログビュー全体のデータ（Issue #338）
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ChangelogData {
    pub entries: Vec<ChangelogEntry>,
    /// git リポジトリのルートパス（diff 取得時に使う）
    pub repo_root: Option<std::path::PathBuf>,
    /// リポジトリ内の相対パス（diff 取得時に使う）
    pub rel_path: Option<String>,
}

impl ChangelogData {
    /// dispatch が background で取った履歴から組む（#2014。git 管理外は空のまま = 「git 管理外」の表示）
    pub fn from_history(history: tako_core::git::FileHistory) -> Self {
        Self {
            entries: history
                .commits
                .into_iter()
                .map(|commit| ChangelogEntry {
                    commit,
                    expanded_diff: None,
                })
                .collect(),
            repo_root: history.repo_root,
            rel_path: history.rel_path,
        }
    }

    /// 完全 / 短縮のハッシュで 1 行を引く（#338。CLI の `--expand` は短縮も受け付ける）
    pub fn entry(&self, hash: &str) -> Option<&ChangelogEntry> {
        self.entries
            .iter()
            .find(|e| e.commit.hash == hash || e.commit.short_hash == hash)
    }

    /// [`Self::entry`] の書き換え版（#2150。diff を置く / 外す）
    pub fn entry_mut(&mut self, hash: &str) -> Option<&mut ChangelogEntry> {
        self.entries
            .iter_mut()
            .find(|e| e.commit.hash == hash || e.commit.short_hash == hash)
    }
}

/// 読み込み済みのプレビュー内容
#[derive(Debug, Clone, PartialEq)]
pub enum PreviewContent {
    Code(Vec<Line>),
    Markdown(Vec<MdBlock>),
    Image(ImageData),
    Pdf(PdfData),
    Video(VideoData),
    /// background で読み込み中（Issue #168: PDF ラスタライズ / ffmpeg サムネ抽出は
    /// UI スレッドで行わない。完了時に本内容へ差し替わる）
    Loading,
    /// 読めない・バイナリ等（正常系の劣化。ペインは開いたまま理由を表示する）
    Error(String),
}

/// background ライブリロードの完成結果。テキストの元バイト列は、編集中の
/// 自己保存イベントと真の外部変更を区別するためだけに完了時まで保持する。
pub struct ReloadedPreview {
    pub state: PreviewState,
    pub source_bytes: Option<Vec<u8>>,
}

/// ファイル監視の読み直しが background から持ち帰るもの（#3187）
pub struct ReloadRead {
    /// 読み始めた時点の控え。着地のときに基準が動いていたら、読んだ中身は今の基準（自分の
    /// 次の保存など）より古いかもしれないので使わない
    pub begun: tako_core::DiskRead,
    /// 作り直した表示。**本文を編集セッションが持っているペインでは作らない**（`None`）:
    /// 表示は本文から差分で塗る（[`apply_editor_text`]）ので、全文を塗っても捨てるだけ
    pub state: Option<PreviewState>,
    pub source_bytes: Option<Vec<u8>>,
}

/// ファイルの mtime + size ペア。ライブリロード時に内容変更の有無を判定する（#257）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileStamp {
    pub size: u64,
    pub modified: Option<std::time::SystemTime>,
}

impl FileStamp {
    pub fn from_path(path: &Path) -> Option<Self> {
        let meta = std::fs::metadata(path).ok()?;
        Some(Self {
            size: meta.len(),
            modified: meta.modified().ok(),
        })
    }
}

/// プレビューペイン 1 枚分の状態（`TakoApp::previews` の値）
#[derive(Debug, Clone, PartialEq)]
pub struct PreviewState {
    pub path: PathBuf,
    pub mode: PreviewMode,
    pub content: PreviewContent,
    /// プレビューロード時に background で一度だけ構築した目次。
    /// render はこの完成済みデータを参照するだけで再計算しない。
    pub outline: Arc<PreviewOutline>,
    /// 上限超過で切り詰めたなら、その理由と値（フッタと `tako edit` の応答で明示する。#1660）
    pub truncated: Option<tako_core::preview_limit::Truncation>,
    /// 表示行の版（#1660）。`content` を差し替えたら [`next_content_rev`] で進める
    pub content_rev: u64,
    /// ロード時のファイルスタンプ（ライブリロードの変更判定用。#257）
    pub file_stamp: Option<FileStamp>,
    /// この表示行を最後に塗った差分ハイライトの印（#1648）。
    ///
    /// 編集セッションのキャッシュが持つ印と一致するときだけ、表示行を**塗り足せる**。
    /// 表示だけが外から差し替わる経路（Markdown ⇄ Code の切替は `PreviewState` を
    /// 入れ替えるが `EditState` は残す）で、行数が偶然揃ったときに前回の編集を
    /// 取りこぼしたまま差分を重ねるのを防ぐ
    pub highlight_stamp: Option<u64>,
    /// いまの表示行を塗った構文名（#1948。`tako open` / `tako edit` の `syntax`）。
    /// 塗りが戻る前（平文の表示）とコード以外は `None`（[`painted_syntax`] がその場で引く）
    pub syntax: Option<String>,
}

/// コードプレビューの軽量編集セッション（FR-3.5）。表示状態とは分離し、編集モードを
/// OFF にしても未保存バッファを保持する。別ファイルで差し替える前に dirty を検査できる。
#[derive(Debug, Clone)]
pub struct EditState {
    pub buffer: TextBuffer,
    pub editing: bool,
    pub message: Option<String>,
    /// 自動保存の有効状態（既定 true。config.yaml の editor.autosave で変更可能）
    pub autosave: bool,
    /// 自動保存後の表示メッセージ（タイトルバーに「保存済み」等を表示する）
    pub save_status: Option<SaveStatus>,
    /// 検索バーの表示状態
    pub search_visible: bool,
    /// 検索バー内のフォーカス先（検索フィールド or 置換フィールド）
    pub search_focus: SearchFieldFocus,
    /// 検索クエリ
    pub search_query: String,
    /// 検索フィールドのカーソル位置（バイトオフセット）
    pub search_cursor: usize,
    /// 検索ヒット一覧（検索クエリ・条件の変更時と、本文が変わった後の移動時に更新）
    pub search_hits: Vec<SearchHit>,
    /// 検索の条件（#1653。既定 = 大文字小文字を区別する・単語単位なし）。
    /// 検索欄のトグルと `PreviewSearch` の `case_sensitive` / `whole_word` が同じここを書く
    pub search_options: SearchOptions,
    /// `search_hits` を数えたときの文書の版（#1653）。本文が変わっていたら数え直す
    pub search_hits_version: u64,
    /// 現在フォーカス中のヒットインデックス
    pub search_index: usize,
    /// 置換テキスト
    pub replace_text: String,
    /// 置換フィールドのカーソル位置（バイトオフセット）
    pub replace_cursor: usize,
    /// 編集中の差分再ハイライト用の行状態（#1648）。セッションと寿命が同じなので、
    /// ペインを閉じれば一緒に消える
    pub highlight: HighlightCache,
    /// 言語サーバとのつながり（#1678）。セッションと寿命が同じなので、ペインを閉じる・
    /// ファイルを差し替える・編集モードを抜けると `didClose` が走る（落ちた時点で閉じる）
    pub lsp: tako_control::lsp::DocLink,
    /// 言語サーバの診断（#1679）。本体は manager の表で、これは `Arc` の写し
    /// （知らせを受けたときだけ差し替える = 描画のたびにロックを取らない）。
    /// つながりが外れたら捨てる。セッションと寿命が同じなので、ペインを閉じれば一緒に消える
    pub diagnostics: Option<tako_control::lsp::DocDiagnostics>,
    /// 直前の打鍵で表示行のどこを差し替えたか（#1660）。描画はこれを写して
    /// 行テキストを全行作り直さない（10 万行で 1 打鍵 7.2ms）
    pub line_splice: Option<LineSplice>,
    /// 外部変更の競合（#1659）。立っているあいだは**自動保存を止め**（[`Self::autosave_due`]）、
    /// タイトルバーの下の帯で「上書き保存 / 読み直す / 差分」を出す
    pub conflict: Option<DiskConflict>,
    /// 帯で広げている差分（#1659）。広げたときに 1 回だけ作り、競合が変わる・解けると捨てる
    pub conflict_diff: Option<Arc<tako_core::DiskDiff>>,
    /// セッションを開いたときの表示モード（#1661）。編集中の表示はエディタの行（`Code`）に
    /// なるので、編集を抜けたらこれへ戻す（Markdown なら本文から描き直して目次も作り直す）
    pub resume_mode: PreviewMode,
    /// 編集中の目次と、それを作ったときの本文の版（#1661）。作るのは求められたとき
    /// （目次パネルを開いている・CLI / MCP が読む）だけで、版が変わっていたら作り直す
    /// （打鍵ごとには作らない = 10 万行で 1 回 14ms かかる）
    pub source_outline: Option<(u64, Arc<PreviewOutline>)>,
    /// 描画（Markdown）を最後に組んだときの本文の版（#1661）。同じ版を組み直さない
    /// （抜けた後の `tako edit save` は本文を変えないので、描き直すと一瞬読み込み中になるだけ）
    pub rendered_from: Option<u64>,
}

/// 編集中のファイルが外で書き換わった / 消された（#1659）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiskConflict {
    /// `Changed` か `Deleted`
    pub state: tako_core::DiskState,
    /// 利用者へ知らせた回数。検知した 1 回だけ知らせる（状態が変わったらもう 1 回）
    pub notices: u32,
    /// リモート（SSH 先）への書き戻しが競合で断られたものか（#1833。`RemoteErrorKind::Conflict`）。
    ///
    /// ローカルの写しは tako 自身が書くので、写しの保存・監視では解けない
    /// （解けるのは書き戻しが通ったとき = [`EditState::clear_remote_conflict`]）
    pub remote: bool,
}

/// `TAKO_1659_LEGACY=1` で **#1659 前の挙動**へ戻す（同一バイナリで A/B を取る入口）:
/// 競合中も自動保存を止めない（= 500ms ごとに同じ競合を知らせ直す）・未編集の編集セッションも
/// ディスクへ追従しない・未保存のプレビューへ別のファイルを開こうとして断られる。
/// 判定は dispatch の 1 実装（`OpenFile` の差し替え回避も同じ口で戻る）
pub fn external_change_legacy() -> bool {
    tako_control::dispatch::external_change_legacy()
}

/// `TAKO_1833_LEGACY=1` で **#1833 前の挙動**へ戻す（同一バイナリで A/B を取る入口）:
/// 読み直しを undo で戻しても自動保存を止めない（= 外部変更を黙って上書きする）。
/// 隔離の実経路 `scripts/test-external-change-1833.sh` の検出力の実証に使う
pub fn reload_undo_legacy() -> bool {
    static LEGACY: OnceLock<bool> = OnceLock::new();
    *LEGACY.get_or_init(|| std::env::var_os("TAKO_1833_LEGACY").is_some())
}

/// `TAKO_3189_LEGACY=1` で **#3189 前の挙動**へ戻す（同一バイナリで A/B を取る入口）:
/// 見出しの「保存」ボタンが手元の写しへ書いて終わる（SSH 先へ送らない・保存時整形も通らない）。
/// 検証プロセスの門の内側でだけ読む = 本番の GUI では効かない
pub fn save_button_legacy() -> bool {
    tako_core::paths::is_verification_process()
        && matches!(
            std::env::var("TAKO_3189_LEGACY").ok().as_deref(),
            Some("1" | "true" | "on")
        )
}

/// `TAKO_3205_LEGACY=1` で **#3205 前の挙動**へ戻す（同一バイナリで A/B を取る入口）:
/// ペインの中身を差し替えても「SSH 先のどのファイルか」の印が残り、替えた後のファイルの保存が前の SSH 先へも
/// 書かれる。送っている途中の 2 回目の保存は、送り終えたときにペインが持つ中身を送る。
/// 検証プロセスの門の内側でだけ読む = 本番の GUI では効かない
pub fn remote_origin_carryover_legacy() -> bool {
    tako_core::paths::is_verification_process()
        && matches!(
            std::env::var("TAKO_3205_LEGACY").ok().as_deref(),
            Some("1" | "true" | "on")
        )
}

/// `TAKO_1661_LEGACY=1` で **#1661 前の挙動**へ戻す（同一バイナリで A/B を取る入口）:
/// Markdown を編集して抜けてもコード表示のまま（目次も空のまま）・編集中の目次は出ない・
/// レイアウトにも編集中の表示モード（`code`）を書く
pub fn md_edit_resume_legacy() -> bool {
    static LEGACY: OnceLock<bool> = OnceLock::new();
    *LEGACY.get_or_init(|| std::env::var_os("TAKO_1661_LEGACY").is_some())
}

/// `TAKO_1873_LEGACY=1` で **#1873 前の挙動**へ戻す（同一バイナリで A/B を取る入口）:
/// 閲覧中の Markdown で ⌘F 検索をしてエディタの行（`code`）へ落ちた表示が、検索欄を
/// 閉じても描画へ戻らない（目次も空のまま・編集セッションも残る）
pub fn find_restore_legacy() -> bool {
    static LEGACY: OnceLock<bool> = OnceLock::new();
    *LEGACY.get_or_init(|| std::env::var_os("TAKO_1873_LEGACY").is_some())
}

/// 表示行の差し替え 1 回ぶん（#1660）。版 `from_rev` の表示行の `range` を `inserted` 行で
/// 置き換えると版 `to_rev` の表示行になる。描画は、自分が持っている行テキストが
/// `from_rev` のもので、今の表示行が `to_rev` のときだけ写す（それ以外は作り直す）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineSplice {
    pub from_rev: u64,
    pub to_rev: u64,
    pub range: std::ops::Range<usize>,
    pub inserted: usize,
}

/// 検索バー内のフォーカス先
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchFieldFocus {
    Query,
    Replace,
}

/// 検索欄のトグル（#1653）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchToggle {
    /// 大文字小文字を区別する
    CaseSensitive,
    /// 単語単位
    WholeWord,
}

/// 自動保存の表示状態
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveStatus {
    Saved,
    Conflict,
    Error(String),
}

impl EditState {
    pub fn open(preview: &PreviewState) -> Result<Self, String> {
        // 省略した表示を保存すると元ファイルの末尾を失うので断る。**理由と値を必ず言う**
        // （#1660。無言で編集ボタンを消すだけだと、なぜ編集できないかが分からない）
        if let Some(limit) = &preview.truncated {
            return Err(limit.edit_refusal());
        }
        if !matches!(preview.mode, PreviewMode::Code | PreviewMode::Markdown) {
            return Err(tako_control::HostRefusal::NotTextForEdit.into());
        }
        let buffer = TextBuffer::open(&preview.path).map_err(|e| e.to_string())?;
        if buffer.text().contains('\0') {
            return Err(tako_control::HostRefusal::BinaryNotEditable.into());
        }
        Ok(Self {
            buffer,
            editing: true,
            message: None,
            autosave: true,
            save_status: None,
            search_visible: false,
            search_focus: SearchFieldFocus::Query,
            search_query: String::new(),
            search_cursor: 0,
            search_hits: Vec::new(),
            search_options: SearchOptions::DEFAULT,
            search_hits_version: 0,
            search_index: 0,
            replace_text: String::new(),
            replace_cursor: 0,
            highlight: HighlightCache::default(),
            lsp: tako_control::lsp::DocLink::default(),
            diagnostics: None,
            line_splice: None,
            conflict: None,
            conflict_diff: None,
            resume_mode: preview.mode,
            source_outline: None,
            rendered_from: None,
        })
    }

    /// 編集を抜けたら描画（Markdown）へ戻すセッションか（#1661）
    pub fn resumes_rendered(&self) -> bool {
        self.resume_mode == PreviewMode::Markdown && !md_edit_resume_legacy()
    }

    /// 表示にエディタの行（`Code`）が要るか（#1661）。
    ///
    /// 要るのは編集中と、検索欄を開いているあいだ（ヒットはエディタの行の上に描く）。
    /// 元がコード表示ならいつでもエディタの行のまま（#1661 前と同じ）
    pub fn shows_editor_lines(&self) -> bool {
        self.editing || self.search_visible || !self.resumes_rendered()
    }

    /// 検索欄を閉じたら描画（Markdown）へ戻すセッションか（#1873）。
    ///
    /// 閲覧中（編集していない）に描画から開いた検索だけ。編集中に閉じても編集は続くので
    /// エディタの行のまま（描画へ戻すのは編集を抜ける口 = #1661）
    pub fn search_close_resumes_rendered(&self) -> bool {
        !self.editing && self.resumes_rendered() && !find_restore_legacy()
    }

    /// UI スレッドで全文を扱ってよい大きさか（#1661。編集の全文の塗り = #1660 と同じ線引き）。
    /// 境目は表示の行数で数える（末尾の改行の後ろの空行は数えない = `apply_editor_text` と同じ）
    pub fn fits_sync_render(&self) -> bool {
        let text = self.buffer.text();
        let shown_lines = self.buffer.line_count() - usize::from(text.ends_with('\n'));
        shown_lines <= self.highlight.policy.sync_max_lines || sync_seed_forced()
    }

    /// 編集中に目次を出せるか（#1661）。Markdown のファイルを編集しているあいだ
    pub fn offers_source_outline(&self) -> bool {
        self.editing && is_markdown_path(self.buffer.path()) && !md_edit_resume_legacy()
    }

    /// 編集中の目次（#1661）。本文の版が前回と同じなら作り直さない
    pub fn source_outline(&mut self) -> Arc<PreviewOutline> {
        let version = self.buffer.version();
        match &self.source_outline {
            Some((built, outline)) if *built == version => outline.clone(),
            _ => {
                let outline = Arc::new(markdown_source_outline(self.buffer.text()));
                self.source_outline = Some((version, outline.clone()));
                outline
            }
        }
    }

    /// 書き換えずに読む口（`&self` しか無い CLI / MCP の読み取り）。版が合えば使い回す
    pub fn source_outline_snapshot(&self) -> Arc<PreviewOutline> {
        match &self.source_outline {
            Some((built, outline)) if *built == self.buffer.version() => outline.clone(),
            _ => Arc::new(markdown_source_outline(self.buffer.text())),
        }
    }

    /// 外部変更の競合を記録する（#1659）。**知らせるのは新しく分かったときだけ**で、
    /// 同じ状態を何度検知しても回数は増えない（修正前は自動保存が 500ms ごとに
    /// 同じ競合を出し続けた）。知らせたら `true`
    pub fn note_conflict(&mut self, state: tako_core::DiskState) -> bool {
        self.note_conflict_on(state, false)
    }

    /// リモート（SSH 先）への書き戻しが競合で断られた（#1833）。帯・`conflict` の応答・
    /// 知らせる回数・自動保存の停止はローカルの競合と同じ 1 つの口を通る（修正前はヘッダの
    /// 表示だけが「競合」になり、帯にも応答にも載らなかった）。知らせたら `true`
    pub fn note_remote_conflict(&mut self) -> bool {
        self.note_conflict_on(tako_core::DiskState::Changed, true)
    }

    /// 競合の記録の**ただ 1 つの書き手**（#1659 / #1833）。同じ状態・同じ相手（ローカル /
    /// リモート）の競合なら知らせ直さない
    fn note_conflict_on(&mut self, state: tako_core::DiskState, remote: bool) -> bool {
        if self
            .conflict
            .is_some_and(|c| c.state == state && c.remote == remote)
            && !external_change_legacy()
        {
            return false;
        }
        let notices = self.conflict.map_or(0, |c| c.notices).saturating_add(1);
        self.conflict = Some(DiskConflict {
            state,
            notices,
            remote,
        });
        self.save_status = Some(SaveStatus::Conflict);
        // 帯が文面を持つので、ヘッダの一時表示（「保存しました」等）は残さない
        self.message = None;
        self.conflict_diff = None;
        true
    }

    /// 競合が解けた（#1659。上書き・読み直し・外で元に戻された）。解けたら `true`。
    ///
    /// 解かないものが 2 つある（#1833）: リモートの競合（ローカルの写しの保存・監視では
    /// 解けない = [`Self::clear_remote_conflict`]）と、読み直しを undo で戻している間
    /// （監視が「基準と同じ」を見ても本文は外部変更より前の版のまま。保存・読み直し・
    /// redo で `TextBuffer::reload_undone` が外れてから解ける）
    pub fn clear_conflict(&mut self) -> bool {
        if self.conflict.is_some_and(|c| c.remote)
            || (self.buffer.reload_undone() && !reload_undo_legacy())
        {
            return false;
        }
        self.conflict_diff = None;
        if self.conflict.take().is_none() {
            return false;
        }
        if self.save_status == Some(SaveStatus::Conflict) {
            self.save_status = None;
        }
        true
    }

    /// リモートへの書き戻しが通った（#1833）。リモートの競合を解く。解けたら `true`
    pub fn clear_remote_conflict(&mut self) -> bool {
        if !self.conflict.is_some_and(|c| c.remote) {
            return false;
        }
        self.conflict = None;
        self.conflict_diff = None;
        if self.save_status == Some(SaveStatus::Conflict) {
            self.save_status = None;
        }
        true
    }

    /// 読み直しを undo で戻したなら、自動保存を止めて知らせる（#1833）。知らせたら `true`。
    ///
    /// 戻した本文は外部変更より前の版で、基準はディスク（外部変更）と同じなので、自動保存が
    /// 回ると**外部変更を黙って上書きする**（Issue の本体）。自動保存が有効なら外部変更の
    /// 競合として記録する（帯・`conflict` の応答・回数は #1659 と同じ口。競合中は自動保存が
    /// 止まる）。自動保存が無効なら何もしない（保存は利用者の明示の操作 = 既存の挙動のまま）。
    ///
    /// 呼ぶのは undo の後・自動保存を入れたとき・自動保存の直前（[`Self::autosave_due`] も
    /// 同じ条件を見るので、ここを外しても黙って上書きはしない）
    pub fn hold_autosave_if_reload_undone(&mut self) -> bool {
        if !self.autosave || !self.buffer.reload_undone() || reload_undo_legacy() {
            return false;
        }
        self.note_conflict(tako_core::DiskState::Changed)
    }

    /// 保存・読み直しの失敗を競合として読むなら、その状態（#1659）
    pub fn conflict_state_of(error: &tako_core::TextEditError) -> Option<tako_core::DiskState> {
        match error {
            tako_core::TextEditError::ExternalChanged => Some(tako_core::DiskState::Changed),
            tako_core::TextEditError::ExternalDeleted => Some(tako_core::DiskState::Deleted),
            _ => None,
        }
    }

    pub fn dirty(&self) -> bool {
        self.buffer.dirty()
    }

    /// 本文を持っているのはこのセッションか（編集中か、未保存の変更が残っている）。
    ///
    /// ファイル監視はこの間、表示を差し替えずに基準と突き合わせる（#1659）。閲覧中の検索で
    /// 開いただけのセッションは持っていない = 表示ごと差し替わる
    pub fn holds_text(&self) -> bool {
        self.editing || self.dirty()
    }

    /// 今のクエリと条件で数え直す（#1653）。**検索欄の全文検索はここだけ**を通す。
    ///
    /// 1 回の `find_all` で得たヒットを次へ / 前へ・件数表示・ハイライトが使い回す
    /// （修正前は 1 打鍵で `find_all` と `find_next` が全文を 2 回探していた）
    pub fn refresh_search_hits(&mut self) {
        self.search_hits = self
            .buffer
            .find_all(&self.search_query, self.search_options);
        self.search_hits_version = self.buffer.version();
        self.search_index = 0;
    }

    /// 数えた後に本文が変わっていたら数え直す（#1653。古い位置へ飛ばない）
    pub fn ensure_search_hits(&mut self) {
        if self.search_hits_version != self.buffer.version() {
            self.refresh_search_hits();
        }
    }

    /// 検索でヒットへ飛ぶ（#1653 / #1701）。カーソルだけを動かし、本文は変えない。
    ///
    /// `query` を渡せばクエリを差し替える。全文を探すのはクエリか条件が変わったときと、
    /// 本文が変わった後だけで、次へ / 前へは数えたヒットを使い回す（修正前は移動のたびに
    /// 全文を探し直していた = #1653）。`direction` は `"prev"` で前、それ以外（省略を含む）は
    /// 次で、どちらも端からラップする。選択の写しを揃えるのは呼び手（[`search_jump`]）
    pub fn jump_to_search_hit(
        &mut self,
        query: Option<String>,
        options: SearchOptions,
        direction: Option<&str>,
    ) -> SearchJump {
        let conditions_changed = query.is_some() || self.search_options != options;
        if let Some(q) = query {
            self.search_query = q;
        }
        self.search_options = options;
        if conditions_changed {
            self.refresh_search_hits();
        } else {
            self.ensure_search_hits();
        }
        let cursor = self.buffer.cursor();
        let hit = match direction.unwrap_or("next") {
            "prev" => tako_core::text_edit::prev_hit(&self.search_hits, cursor),
            _ => {
                // 今いるヒットの上で「次へ」なら次のヒットへ進む（1 文字先から探す）
                let from = if self.search_hits.is_empty() {
                    0
                } else {
                    cursor
                        + self.buffer.text()[cursor..]
                            .chars()
                            .next()
                            .map(char::len_utf8)
                            .unwrap_or(0)
                };
                tako_core::text_edit::next_hit(&self.search_hits, from)
            }
        }
        .cloned();
        if let Some(hit) = hit {
            self.buffer.set_cursor(hit.start, false);
            self.search_index = self
                .search_hits
                .iter()
                .position(|h| h.start == hit.start)
                .unwrap_or(0);
        }
        let total = self.search_hits.len();
        SearchJump {
            query: self.search_query.clone(),
            total,
            index: if total > 0 { self.search_index + 1 } else { 0 },
        }
    }

    /// 選択の写し（`TakoApp::preview_selections`。選択のハイライトと打鍵の起点）に置く値（#1701）。
    /// 編集バッファの選択（無ければカーソルの 1 点）を行・桁へ写したもの。
    ///
    /// 表示がエディタの行でなければ `None`（描画した Markdown の行・桁は原文の行・桁と違うので
    /// 写さない = `restore_rendered_preview` が選択を持ち越さないのと同じ線引き）
    pub(crate) fn selection_copy(&self) -> Option<crate::PreviewSelection> {
        if !self.shows_editor_lines() {
            return None;
        }
        let head = self.buffer.cursor();
        let anchor = self.buffer.anchor().unwrap_or(head);
        Some(crate::PreviewSelection {
            anchor: self.buffer.line_byte_col(anchor),
            head: self.buffer.line_byte_col(head),
        })
    }

    /// #973: このセッションを自動保存の保留へ入れるべきか（保留の重複は呼び出し側が見る）。
    ///
    /// **「編集した人がフラグを立てる」形をやめ、状態から必要性を導く**ための判定。
    /// 旧実装は編集経路ごとに手で保留フラグを立てていたので、GUI の入力経路だけが
    /// タイマーまで回し、dispatch（CLI / MCP）の編集は保留に入ったまま誰も保存しなかった
    ///
    /// **外部変更の競合中は対象にしない**（#1659）。保存しても断られるだけなので、
    /// 回すと 500ms ごとに同じ競合を知らせ続ける。利用者が 2 択を選ぶまで止める。
    /// **読み直しを undo で戻している間も対象にしない**（#1833。保存は通ってしまい、
    /// 外部変更を黙って上書きする = [`Self::hold_autosave_if_reload_undone`]）
    fn autosave_due(&self) -> bool {
        self.autosave
            && self.editing
            && self.dirty()
            && (self.conflict.is_none() || external_change_legacy())
            // #1833: 読み直しを undo で戻した本文を書くと外部変更を黙って上書きする
            && (!self.buffer.reload_undone() || reload_undo_legacy())
    }
}

/// #973: 自動保存を始めるペインを**編集セッションの状態から**割り出す唯一の判定。
///
/// `pending` に既に入っているペインは返さない（#195 のデバウンス = 保留に入れた
/// 瞬間から 500ms 後に一度だけ保存し、その間の追加編集でタイマーを増やさない）。
/// リモート由来のセッションは `autosave` が既定 OFF（#966）なので自然に外れる
pub fn autosave_due<'a, K>(
    edits: impl IntoIterator<Item = (&'a K, &'a EditState)>,
    pending: &std::collections::HashSet<K>,
) -> Vec<K>
where
    K: Copy + Eq + std::hash::Hash + 'a,
{
    edits
        .into_iter()
        .filter(|(pane, edit)| edit.autosave_due() && !pending.contains(pane))
        .map(|(pane, _)| *pane)
        .collect()
}

/// 検索でヒットへ飛んだ結果（#1701。`PreviewSearch` の応答の `query` / `total` / `index`）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchJump {
    pub query: String,
    pub total: usize,
    /// 今のヒットの番号（1 始まり。ヒットが無ければ 0）
    pub index: usize,
}

/// 選択の写しを編集バッファの選択へ揃える（#1701）。**カーソルを動かした経路はすべてここを通す**
/// （本文を組み直す `refresh_preview_from_editor` も、組み直さずにカーソルだけを動かす
/// 検索のヒットへの移動・定義ジャンプの着地・全選択も）。表示がエディタの行でなければ触らない
pub(crate) fn sync_selection_copy<K>(
    selections: &mut std::collections::HashMap<K, crate::PreviewSelection>,
    pane: K,
    edit: &EditState,
) where
    K: Eq + std::hash::Hash,
{
    if let Some(selection) = edit.selection_copy() {
        selections.insert(pane, selection);
    }
}

/// 検索でヒットへ飛ぶ（#1701）。GUI の検索欄の Enter / ⇧Enter と CLI / MCP の `PreviewSearch` の
/// 1 実装（どちらも `TakoApp::preview_search_local` からここへ来る）。
///
/// **飛んだ後の選択の写しもここで揃える**。修正前は写しを揃えるのが本文の組み直し
/// （検索欄を開いているときだけ通る）の中だけだったので、検索欄を開かない CLI / MCP の検索では
/// キャレットはヒットへ動くのに選択のハイライトが前の場所に残り、次の打鍵の起点
/// （打鍵は写しからバッファの選択を組み直す）も前の場所のままだった
pub(crate) fn search_jump<K>(
    edits: &mut std::collections::HashMap<K, EditState>,
    selections: &mut std::collections::HashMap<K, crate::PreviewSelection>,
    pane: K,
    query: Option<String>,
    options: SearchOptions,
    direction: Option<&str>,
) -> Result<SearchJump, String>
where
    K: Copy + Eq + std::hash::Hash,
{
    let edit = edits
        .get_mut(&pane)
        .ok_or(tako_control::HostRefusal::NotPreviewPane)?;
    let jump = edit.jump_to_search_hit(query, options, direction);
    if !search_selection_legacy() {
        sync_selection_copy(selections, pane, edit);
    }
    Ok(jump)
}

/// `TAKO_1701_LEGACY=1` で **#1701 前の検索**（ヒットへ飛んでも選択の写しを揃えない）へ戻す
/// （同一バイナリで A/B を取る入口。検索欄を開いていれば描き直しの経路が揃えるのは修正前と同じ）
fn search_selection_legacy() -> bool {
    matches!(
        std::env::var("TAKO_1701_LEGACY").ok().as_deref(),
        Some("1" | "true" | "on")
    )
}

/// 編集中も既存の syntect ハイライト基盤を再利用して、読み取り時と同じ色分けで表示する。
///
/// **UI スレッドから 1 打鍵ごとに呼ばれる**ので、全文を塗り直さない（#1648）。
/// 前回の行と再開地点を [`EditState::highlight`] が覚えていて、変わった行の手前から
/// 状態が収束するまでだけ走らせ、残りは前回塗った行をその場で使い回す。
/// 実測（release / 1 打鍵）: 1,087 行 75.5ms → 0.50ms・4,666 行 344.6ms → 0.56ms
///
/// **大きい文書（[`SYNC_FULL_HIGHLIGHT_MAX_LINES`] 行超）では全文を UI スレッドで塗らない**
/// （#1660。10 万行の全文は 2.24 秒かかる）。全文が要るとき（編集の開始・構文セットの
/// 載せ直し・表示が外から差し替わった）は平文で組んで background へ出し
/// （[`EditState::take_seed_request`] → [`seed_editor_highlight`] → [`adopt_editor_seed`]）、
/// それまでの打鍵は変わった行だけ平文で差し替える
pub fn apply_editor_text(preview: &mut PreviewState, edit: &mut EditState) {
    // 前回の行を取り出して差分で書き換える（`Vec<Line>` を作り直さないので
    // 使い回す行は 1 バイトも触らない）。塗り足してよいのは **自分が最後に書いた表示行**
    // だけなので、印が食い違ったら（Code 以外から切り替わった / 表示だけ外から
    // 差し替わった）行も行状態も捨てて全文から組み直す
    // 印は 1 から採番するので、まだ塗っていないキャッシュ（0）が一致することはない
    let 塗り足せる = preview.highlight_stamp == Some(edit.highlight.stamp);
    let (mut lines, shown) = match std::mem::replace(&mut preview.content, PreviewContent::Loading)
    {
        PreviewContent::Code(lines) if 塗り足せる => (lines, None),
        other => {
            edit.highlight.invalidate();
            // 開いた直後の表示行（読み取り表示で塗ったもの）は、本文が同じなら
            // 塗りが戻るまでの仮の表示に使える（色が一瞬消えない）
            let shown = match other {
                PreviewContent::Code(lines) if !edit.buffer.dirty() => Some(lines),
                _ => None,
            };
            (Vec::new(), shown)
        }
    };
    let text = edit.buffer.text();
    edit.highlight.last_splice = None;
    let painted = if 塗り足せる && edit.highlight.plain_pending(lines.len()) {
        // 塗りが background から戻るまでは、変わった行だけ平文で差し替える
        refresh_plain_incremental(text, &mut edit.highlight, &mut lines);
        true
    } else {
        // 境目は表示の行数で数える（`TextBuffer::line_count` は末尾の改行の後ろの空行も
        // 1 行と数えるので、ちょうど 5,000 行のファイルが 5,001 行になって境目を越える）
        let shown_lines = edit.buffer.line_count() - usize::from(text.ends_with('\n'));
        let defer = shown_lines > edit.highlight.policy.sync_max_lines && !sync_seed_forced();
        highlighter().refresh_editor_lines(
            &preview.path,
            text,
            &mut edit.highlight,
            &mut lines,
            !defer,
        )
    };
    if !painted {
        start_plain(text, &mut edit.highlight, &mut lines, shown);
    }
    preview.mode = PreviewMode::Code;
    preview.content = PreviewContent::Code(lines);
    preview.highlight_stamp = Some(edit.highlight.stamp);
    adopt_painted_syntax(preview, &edit.highlight);
    preview.outline = Arc::new(PreviewOutline::default());
    preview.truncated = None;
    let from_rev = preview.content_rev;
    preview.content_rev = next_content_rev();
    edit.line_splice = edit
        .highlight
        .last_splice
        .take()
        .filter(|_| 塗り足せる)
        .map(|(range, inserted)| LineSplice {
            from_rev,
            to_rev: preview.content_rev,
            range,
            inserted,
        });
}

/// 描画が行テキストをどう用意したか（#1660）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineTextsReuse {
    /// 前のフレームのものをそのまま使った（表示行の版が同じ）
    Same,
    /// 直前の打鍵の差し替えを写した（差し替えた行だけ作った）
    Spliced,
    /// 全行から作り直した
    Rebuilt,
}

/// コード表示の行テキスト（選択・コピー・当たり判定の正）を用意する（#1660）。
///
/// 全行から作ると 10 万行で 7.2ms かかり、描画のたびに払っていた。`previous` は前のフレームの
/// 行テキストとその版。版が今の `rev` と同じならそのまま、`splice` がその版から今の版への
/// 差し替えならそこだけ作り、どちらでもなければ全行から作る。**どの経路でも結果は
/// 全行から作ったものと同じ**（`large_file_tests` が突き合わせる）
pub(crate) fn code_line_texts(
    previous: Option<(Vec<String>, u64)>,
    rev: u64,
    splice: Option<&LineSplice>,
    lines: &[Line],
) -> (Vec<String>, LineTextsReuse) {
    let text_of = |line: &Line| line.iter().map(|s| s.text.as_str()).collect::<String>();
    if let Some((mut texts, cached)) = previous {
        if cached == rev && texts.len() == lines.len() {
            return (texts, LineTextsReuse::Same);
        }
        if let Some(splice) = splice.filter(|s| s.from_rev == cached && s.to_rev == rev) {
            let fits = splice.range.end <= texts.len()
                && splice.range.start + splice.inserted <= lines.len()
                && texts.len() - splice.range.len() + splice.inserted == lines.len();
            if fits {
                let fresh = &lines[splice.range.start..splice.range.start + splice.inserted];
                texts.splice(splice.range.clone(), fresh.iter().map(text_of));
                return (texts, LineTextsReuse::Spliced);
            }
        }
    }
    (lines.iter().map(text_of).collect(), LineTextsReuse::Rebuilt)
}

impl EditState {
    /// 全文の塗りを background へ出す番なら、その材料を返す（#1660）。
    ///
    /// 返した時点で「出している」になる（同じ本文で二重に出さない）。結果は
    /// [`adopt_editor_seed`] で取り込む。材料の本文は写し（10 MB で約 1ms）
    pub fn take_seed_request(&mut self) -> Option<SeedRequest> {
        if self.highlight.seed != SeedState::Wanted {
            return None;
        }
        let ticket = SEED_TICKET.fetch_add(1, Ordering::Relaxed) + 1;
        self.highlight.seed = SeedState::InFlight(ticket);
        Some(SeedRequest {
            ticket,
            path: self.buffer.path().to_path_buf(),
            text: self.buffer.text().to_string(),
            policy: self.highlight.policy,
        })
    }

    /// 全文の塗りを background へ出している（または出す番の）間か（#1660。診断・検査用）
    pub fn highlight_pending(&self) -> bool {
        self.highlight.seed != SeedState::Idle
    }
}

/// これより行数の多い文書は、全文の塗りを UI スレッドでやらず background へ出す（#1660）。
///
/// 全文の塗りは 1 行あたり約 20µs（release 実測: 10 万行 2.24 秒・4,666 行 344ms）。
/// **旧上限（5,000 行）以下は #1660 前と同じく UI スレッドで塗る** = もともと編集できた
/// 大きさの挙動は 1 つも変えない。超えた文書だけが background と打鍵ごとの上限を使う
pub(crate) const SYNC_FULL_HIGHLIGHT_MAX_LINES: usize = 5_000;

/// 大きい文書で 1 回の差分の塗りが UI スレッドで走ってよい行数（#1660）。
///
/// 差分の塗りは「状態が収束するまで」走るので、ブロックコメントを開く打鍵のように
/// 収束しない編集では文書の末尾まで行く（10 万行で約 2 秒）。大きい文書ではここで打ち切り、
/// 残りの行は文字だけ正しい平文（または前回の色）のまま background の塗りを待つ。
/// 1 行の塗りは release 実測で 20〜60µs（ブロックコメントの中は数 µs、`use` や doc コメントが
/// 続く区間が重い）。1,000 行では重い区間で 62ms かかったので、1 フレーム（16ms）に
/// 収まる 250 行にする
pub(crate) const PARTIAL_HIGHLIGHT_BUDGET_LINES: usize = 250;

/// 大きい文書の扱い（#1660）。値は定数から取り、テストだけが小さくして境目を跨がせる
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeferPolicy {
    /// これを超える行数なら全文を UI スレッドで塗らない
    pub sync_max_lines: usize,
    /// 大きい文書で 1 回の差分の塗りが走ってよい行数
    pub budget_lines: usize,
}

impl Default for DeferPolicy {
    fn default() -> Self {
        Self {
            sync_max_lines: SYNC_FULL_HIGHLIGHT_MAX_LINES,
            budget_lines: PARTIAL_HIGHLIGHT_BUDGET_LINES,
        }
    }
}

/// 全文の塗りを background へ出す段取り（#1660）
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum SeedState {
    /// 出していない（行状態は全文ぶん揃っている）
    #[default]
    Idle,
    /// 出してほしい（[`EditState::take_seed_request`] が拾う）
    Wanted,
    /// この番号で出している（同じ番号の結果だけを取り込む）
    InFlight(u64),
}

/// background の塗りの番号（#1660）。取り込むのは出した最後の番号の結果だけ
static SEED_TICKET: AtomicU64 = AtomicU64::new(0);

/// background で全文を塗る材料（#1660）
pub struct SeedRequest {
    ticket: u64,
    path: PathBuf,
    text: String,
    policy: DeferPolicy,
}

/// background で全文を塗った結果（#1660）。表示行と、差分の塗りを続けるための行状態
pub struct EditorSeed {
    ticket: u64,
    path: PathBuf,
    lines: Vec<Line>,
    cache: HighlightCache,
}

/// 同期で全文を塗る旧経路へ戻す（`TAKO_1660_SYNC_SEED=1`。同じバイナリで編集開始時の
/// UI 停止を A/B するための口。#815 / #1648 と同じ流儀）
pub(crate) fn sync_seed_forced() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("TAKO_1660_SYNC_SEED").is_some())
}

/// background の塗りの戻りを変える検証専用の注入（`TAKO_1890_INJECT`。#1890）。
/// visual-test の「塗りが戻るのを待つ」待ち（`wait_for_background_highlight`）を、
/// CPU を焼かずに確かめるための口:
///
/// - `slow:<ミリ秒>` … 読み取り表示の塗り（`spawn_highlight`）と編集開始の全文の塗り
///   （`spawn_editor_seed`）を、background へ出す前にその長さだけ遅らせる
///   （debug ビルドや混んだ機で塗りが長引くのと同じ形）
/// - `drop` … 読み取り表示の塗りが戻っても取り込まない（塗られずに終わる回帰の形）
///
/// **未設定の通常起動は変わらない**（env の読みは 1 度だけ）
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct HighlightInject {
    pub(crate) delay: Option<Duration>,
    pub(crate) drop: bool,
}

pub(crate) fn highlight_inject() -> HighlightInject {
    static INJECT: OnceLock<HighlightInject> = OnceLock::new();
    *INJECT
        .get_or_init(|| parse_highlight_inject(std::env::var("TAKO_1890_INJECT").ok().as_deref()))
}

/// `TAKO_1890_INJECT` の値を読む（読めない値は注入なし = 通常起動と同じ）
fn parse_highlight_inject(raw: Option<&str>) -> HighlightInject {
    match raw.map(str::trim) {
        Some("drop") => HighlightInject {
            delay: None,
            drop: true,
        },
        Some(value) => HighlightInject {
            delay: value
                .strip_prefix("slow:")
                .and_then(|ms| ms.trim().parse::<u64>().ok())
                .map(Duration::from_millis),
            drop: false,
        },
        None => HighlightInject::default(),
    }
}

/// background executor 上で呼ぶ: 行状態ごと全文を塗る（#1660）
pub fn seed_editor_highlight(request: SeedRequest) -> EditorSeed {
    let SeedRequest {
        ticket,
        path,
        text,
        policy,
    } = request;
    let mut cache = HighlightCache {
        policy,
        ..HighlightCache::default()
    };
    let mut lines = Vec::new();
    highlighter().refresh_editor_lines(&path, &text, &mut cache, &mut lines, true);
    EditorSeed {
        ticket,
        path,
        lines,
        cache,
    }
}

/// background で塗った結果を取り込む（UI スレッド。#1660）。戻り値 = 表示行を差し替えたか。
///
/// 出した最後の番号でなければ捨てる（別のファイルへ差し替えた・後から出し直した）。
/// 塗っている間に打った分は、塗った本文との差分だけを塗り足す。差分が
/// [`DeferPolicy::budget_lines`] を超えれば打ち切って出し直す（UI スレッドで長く塗らない）
pub fn adopt_editor_seed(
    preview: &mut PreviewState,
    edit: &mut EditState,
    seed: EditorSeed,
) -> bool {
    if edit.highlight.seed != SeedState::InFlight(seed.ticket) || seed.path != preview.path {
        return false;
    }
    let EditorSeed {
        mut lines,
        mut cache,
        ..
    } = seed;
    let text = edit.buffer.text();
    if cache.text != text
        && !highlighter().refresh_editor_lines(&preview.path, text, &mut cache, &mut lines, false)
    {
        // 塗っている間に構文セットを載せ直した等で差分が使えない = 今の本文で出し直す
        edit.highlight.seed = SeedState::Wanted;
        return false;
    }
    edit.highlight = cache;
    edit.line_splice = None;
    preview.mode = PreviewMode::Code;
    preview.content = PreviewContent::Code(lines);
    preview.highlight_stamp = Some(edit.highlight.stamp);
    adopt_painted_syntax(preview, &edit.highlight);
    preview.outline = Arc::new(PreviewOutline::default());
    preview.truncated = None;
    preview.content_rev = next_content_rev();
    true
}

/// 塗りを background へ出す間の表示を平文で組む（#1660）。
///
/// 読み取り表示の行が本文と同じ行数で渡されたら（開いた直後）それを仮の表示に使う
fn start_plain(
    text: &str,
    cache: &mut HighlightCache,
    lines: &mut Vec<Line>,
    shown: Option<Vec<Line>>,
) {
    let starts = line_starts(text);
    *lines = match shown {
        Some(shown) if shown.len() == starts.len() => shown,
        _ => (0..starts.len())
            .map(|i| plain_editor_line(line_at(text, &starts, i)))
            .collect(),
    };
    cache.text.clear();
    cache.text.push_str(text);
    cache.starts = starts;
    cache.checkpoints.clear();
    cache.relit = 0;
    cache.stamp = HIGHLIGHT_STAMP.fetch_add(1, Ordering::Relaxed) + 1;
    if cache.seed == SeedState::Idle {
        cache.seed = SeedState::Wanted;
    }
}

/// 塗りが戻るまでの打鍵: 変わった行だけを平文で差し替える（#1660。syntect を通さない）
fn refresh_plain_incremental(text: &str, cache: &mut HighlightCache, lines: &mut Vec<Line>) {
    let (head, tail, new_starts) = changed_lines(cache, text);
    let (old_len, new_len) = (lines.len(), new_starts.len());
    let fresh: Vec<Line> = (head..new_len - tail)
        .map(|i| plain_editor_line(line_at(text, &new_starts, i)))
        .collect();
    cache.last_splice = Some((head..old_len - tail, fresh.len()));
    lines.splice(head..old_len - tail, fresh);
    cache.text.clear();
    cache.text.push_str(text);
    cache.starts = new_starts;
    cache.relit = 0;
    cache.stamp = HIGHLIGHT_STAMP.fetch_add(1, Ordering::Relaxed) + 1;
}

/// `starts` で区切った `i` 行目（改行込み）
fn line_at<'a>(text: &'a str, starts: &[usize], i: usize) -> &'a str {
    let end = starts.get(i + 1).copied().unwrap_or(text.len());
    &text[starts[i]..end]
}

/// 平文の 1 表示行（行末の改行を落とす = [`SyntectHighlighter::step`] と同じ切り方）
fn plain_editor_line(line: &str) -> Line {
    let visible = line
        .strip_suffix("\r\n")
        .or_else(|| line.strip_suffix('\n'))
        .unwrap_or(line);
    vec![plain_span(visible)]
}

/// 前回の本文から変わった行（#1648 / #1660）。
///
/// 戻り値 = (頭から一致している行数, 尻から一致している行数, 新しい本文の行頭)。
/// 変更点を含む行は「変わった」側へ入れる（一致とみなすのは手前で閉じた行まで）。
/// `cache.starts` は前回の本文の行頭で、表示行と同じ数でなければならない
fn changed_lines(cache: &HighlightCache, text: &str) -> (usize, usize, Vec<usize>) {
    let (old, new) = (cache.text.as_bytes(), text.as_bytes());
    let prefix_bytes = common_prefix_len(old, new);
    let suffix_bytes = common_suffix_len(old, new, old.len().min(new.len()) - prefix_bytes);
    let old_len = cache.starts.len();
    let new_starts = line_starts(text);
    let new_len = new_starts.len();
    let mut head = cache
        .starts
        .partition_point(|&start| start <= prefix_bytes)
        .saturating_sub(1);
    // 尻の一致は「行頭の手前の改行まで共通の尻尾に入っている行」だけ（#1660 で見つけた
    // #1648 の穴）。共通の尻尾が**ちょうど行頭から**始まる旧本文の行は、新本文では
    // 行の途中から始まることがある（行の途中の改行を消す = Backspace で行をつなぐ・
    // Enter の undo）。それを一致と数えると、つないだ行の表示が後半だけになる
    let mut tail = old_len
        - cache
            .starts
            .partition_point(|&start| start <= old.len() - suffix_bytes);
    let both = old_len.min(new_len);
    if head + tail > both {
        head = head.min(both);
        tail = both - head;
    }
    (head, tail, new_starts)
}

impl PreviewState {
    /// 再ハイライトの可能性がある種別か（#815 の構文セット寿命判定）。
    /// Markdown もコードブロックのハイライトで構文セットを使う
    pub fn needs_syntax(&self) -> bool {
        matches!(self.mode, PreviewMode::Code | PreviewMode::Markdown)
    }

    /// Markdown レンダリングへ切り替え可能なファイルか（目アイコントグルの表示判定）
    pub fn markdown_capable(&self) -> bool {
        is_markdown_path(&self.path)
    }

    pub fn file_name(&self) -> String {
        self.path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.path.display().to_string())
    }

    pub fn error(path: &Path, mode: PreviewMode, message: impl Into<String>) -> Self {
        Self {
            path: path.to_path_buf(),
            mode,
            content: PreviewContent::Error(message.into()),
            outline: Arc::new(PreviewOutline::default()),
            truncated: None,
            content_rev: next_content_rev(),
            file_stamp: None,
            highlight_stamp: None,
            syntax: None,
        }
    }

    /// background 読み込み中のプレースホルダ（Issue #168）
    pub fn loading(path: &Path, mode: PreviewMode) -> Self {
        Self {
            path: path.to_path_buf(),
            mode,
            content: PreviewContent::Loading,
            outline: Arc::new(PreviewOutline::default()),
            truncated: None,
            content_rev: next_content_rev(),
            file_stamp: None,
            highlight_stamp: None,
            syntax: None,
        }
    }
}

/// Markdown のプレビューへ行く形式か（言語の同定の正本 `tako_core::file_type`。#1948）
pub fn is_markdown_path(path: &Path) -> bool {
    tako_core::file_type::identify_or_default(path).preview
        == tako_core::open_plan::PreviewRoute::Markdown
}

/// 画像の形式（言語の同定の正本 `tako_core::file_type` の `image` 列。#1948）
pub fn image_format_from_path(path: &Path) -> Option<ImageFileFormat> {
    tako_core::file_type::identify(path)?.image
}

const MAX_IMAGE_BYTES: usize = 50_000_000; // 50 MB

/// 画像ファイルを読み込む（生バイト。デコードは GPUI 側）
pub fn load_image(path: &Path) -> PreviewState {
    let format = match image_format_from_path(path) {
        Some(f) => f,
        None => {
            return PreviewState::error(
                path,
                PreviewMode::Image,
                crate::ui_text::preview::unsupported_image(),
            )
        }
    };
    match std::fs::read(path) {
        Ok(bytes) if bytes.len() > MAX_IMAGE_BYTES => PreviewState::error(
            path,
            PreviewMode::Image,
            crate::ui_text::preview::image_too_large(bytes.len() as f64 / 1_000_000.0),
        ),
        Ok(bytes) => {
            let pixel_size = image::ImageReader::new(std::io::Cursor::new(&bytes))
                .with_guessed_format()
                .ok()
                .and_then(|reader| reader.into_dimensions().ok());
            PreviewState {
                path: path.to_path_buf(),
                mode: PreviewMode::Image,
                content: PreviewContent::Image(ImageData {
                    bytes,
                    format,
                    pixel_size,
                }),
                outline: Arc::new(PreviewOutline::default()),
                truncated: None,
                content_rev: next_content_rev(),
                file_stamp: FileStamp::from_path(path),
                highlight_stamp: None,
                syntax: None,
            }
        }
        Err(e) => PreviewState::error(
            path,
            PreviewMode::Image,
            crate::ui_text::preview::cannot_read(&e.to_string()),
        ),
    }
}

/// PDF の全ページを圧縮 PNG へレンダリングして PreviewState を返す。
/// 描画は抽象境界 B12（[`crate::platform::pdf`]）が OS ごとに担う
pub fn load_pdf(path: &Path, _page: usize) -> PreviewState {
    load_pdf_with_key(path, PdfRasterKey::for_view(2.0, 1.0, 612.0))
}

/// 指定した表示条件で PDF を読み込む。全処理は呼び出し側が background へ載せる。
pub fn load_pdf_with_key(path: &Path, raster_key: PdfRasterKey) -> PreviewState {
    match rasterize_pdf(path, raster_key) {
        Ok(rasterized) => {
            let text_layers = platform::pdf::extract_text_layers(path, rasterized.total_pages)
                .unwrap_or_default();
            let outline =
                platform::pdf::extract_outline(path, rasterized.total_pages).unwrap_or_default();
            let links =
                platform::pdf::extract_links(path, rasterized.total_pages).unwrap_or_default();
            PreviewState {
                path: path.to_path_buf(),
                mode: PreviewMode::Pdf,
                content: PreviewContent::Pdf(PdfData {
                    pages: rasterized.pages,
                    total_pages: rasterized.total_pages,
                    text_layers,
                    page_sizes: rasterized.page_sizes,
                    raster_key,
                    pixel_sizes: rasterized.pixel_sizes,
                    links: Arc::new(links),
                    released: Vec::new(),
                }),
                outline: Arc::new(outline),
                truncated: None,
                content_rev: next_content_rev(),
                file_stamp: FileStamp::from_path(path),
                highlight_stamp: None,
                syntax: None,
            }
        }
        Err(e) => PreviewState::error(path, PreviewMode::Pdf, e),
    }
}

/// PDF ページ画像だけを再生成する。テキスト抽出は初回ロード時だけ行う。
pub fn rasterize_pdf(path: &Path, raster_key: PdfRasterKey) -> Result<PdfRasterizedPages, String> {
    if !platform::pdf::capabilities().rasterize {
        return Err(crate::ui_text::preview::pdf_unsupported_platform().to_string());
    }
    let _span = tako_control::diag::perf_span("pdf_rasterize");
    platform::pdf::render_all_pages(path, raster_key)
}

/// 動画ファイルのプレビュー読み込み（ffmpeg でサムネイル抽出 + メタ情報取得）
pub fn load_video(path: &Path) -> PreviewState {
    let file_size = match std::fs::metadata(path) {
        Ok(m) => m.len(),
        Err(e) => {
            return PreviewState::error(
                path,
                PreviewMode::Video,
                crate::ui_text::preview::cannot_read(&e.to_string()),
            );
        }
    };

    // ffprobe でメタ情報を取得
    let (duration, resolution, codec) = video_probe(path);

    // ffmpeg でサムネイル抽出（10秒時点 or 先頭フレーム）
    let thumbnail = video_thumbnail(path, duration);

    PreviewState {
        path: path.to_path_buf(),
        mode: PreviewMode::Video,
        content: PreviewContent::Video(VideoData {
            thumbnail,
            duration,
            resolution,
            codec,
            file_size,
        }),
        outline: Arc::new(PreviewOutline::default()),
        truncated: None,
        content_rev: next_content_rev(),
        file_stamp: FileStamp::from_path(path),
        highlight_stamp: None,
        syntax: None,
    }
}

/// ffmpeg バイナリの場所（プロセス内で 1 回だけ解決してキャッシュする）。
/// .app バンドルから起動すると PATH が最小構成で Homebrew の ffmpeg が
/// 見えない（tmux_bin() と同じ問題）。同じフォールバック戦略で解決する
fn ffmpeg_bin() -> &'static str {
    static BIN: OnceLock<String> = OnceLock::new();
    BIN.get_or_init(|| {
        resolve_media_bin(
            "ffmpeg",
            "FFMPEG_PATH",
            &[
                "/opt/homebrew/bin/ffmpeg",
                "/usr/local/bin/ffmpeg",
                "/opt/local/bin/ffmpeg",
            ],
        )
    })
}

/// ffprobe バイナリの場所（ffmpeg_bin() と同じ戦略）
fn ffprobe_bin() -> &'static str {
    static BIN: OnceLock<String> = OnceLock::new();
    BIN.get_or_init(|| {
        resolve_media_bin(
            "ffprobe",
            "FFPROBE_PATH",
            &[
                "/opt/homebrew/bin/ffprobe",
                "/usr/local/bin/ffprobe",
                "/opt/local/bin/ffprobe",
            ],
        )
    })
}

/// 外部バイナリの解決（tmux_bin() と同じフォールバック: env → PATH → 既知パス → ログインシェル）
fn resolve_media_bin(name: &str, env_var: &str, known_paths: &[&str]) -> String {
    if let Some(bin) = std::env::var_os(env_var) {
        if !bin.is_empty() {
            return bin.to_string_lossy().into_owned();
        }
    }
    // #586: GUI プロセスから走るのでコンソールウィンドウを出させない（以下 3 箇所）
    if tako_core::platform::process::no_console_window(&mut std::process::Command::new(name))
        .arg("-version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
    {
        return name.into();
    }
    for candidate in known_paths {
        if std::path::Path::new(candidate).is_file() {
            return (*candidate).into();
        }
    }
    // ログインシェルの `command -v` は境界 B16 の上限つきの 1 実装（#1533。ここで直に起こすと
    // rc が入力を待つ形でプレビューの解決が返らない）。Windows は上の `-version` が PATH を見ている
    #[cfg(unix)]
    if let Some(path) = tako_core::platform::exe::find(name) {
        return path;
    }
    name.into()
}

/// ffprobe で動画のメタ情報を取得する。ffprobe が無ければすべて None
fn video_probe(path: &Path) -> (Option<f64>, Option<(u32, u32)>, Option<String>) {
    let output = tako_core::platform::process::no_console_window(&mut std::process::Command::new(
        ffprobe_bin(),
    ))
    .args([
        "-v",
        "quiet",
        "-print_format",
        "json",
        "-show_format",
        "-show_streams",
    ])
    .arg(path)
    .output();
    let output = match output {
        Ok(o) if o.status.success() => o.stdout,
        _ => return (None, None, None),
    };
    let json: serde_json::Value = match serde_json::from_slice(&output) {
        Ok(v) => v,
        Err(_) => return (None, None, None),
    };

    let duration = json["format"]["duration"]
        .as_str()
        .and_then(|s| s.parse::<f64>().ok());

    let video_stream = json["streams"].as_array().and_then(|streams| {
        streams
            .iter()
            .find(|s| s["codec_type"].as_str() == Some("video"))
    });

    let resolution = video_stream.and_then(|s| {
        let w = s["width"].as_u64()? as u32;
        let h = s["height"].as_u64()? as u32;
        Some((w, h))
    });

    let codec = video_stream
        .and_then(|s| s["codec_name"].as_str())
        .map(|s| s.to_string());

    (duration, resolution, codec)
}

/// ffmpeg でサムネイルを抽出する。seek 位置は 10 秒 or 動画の 10% or 先頭
fn video_thumbnail(path: &Path, duration: Option<f64>) -> Vec<u8> {
    let seek = match duration {
        Some(d) if d > 10.0 => "10".to_string(),
        Some(d) if d > 1.0 => format!("{:.1}", d * 0.1),
        _ => "0".to_string(),
    };
    let output = tako_core::platform::process::no_console_window(&mut std::process::Command::new(
        ffmpeg_bin(),
    ))
    .args(["-ss", &seek, "-i"])
    .arg(path)
    .args([
        "-frames:v",
        "1",
        "-f",
        "image2pipe",
        "-vcodec",
        "png",
        "-vf",
        "scale='min(800,iw)':'min(600,ih)':force_original_aspect_ratio=decrease",
        "-",
    ])
    .output();
    match output {
        Ok(o) if o.status.success() && !o.stdout.is_empty() => o.stdout,
        _ => Vec::new(),
    }
}

/// ファイルを読み込んでプレビュー状態を作る（テスト用。本番は load_fast + background highlight）
#[cfg(test)]
pub fn load(path: &Path, mode: PreviewMode) -> PreviewState {
    match mode {
        PreviewMode::Image => return load_image(path),
        PreviewMode::Pdf => return load_pdf(path, 0),
        PreviewMode::Video => return load_video(path),
        _ => {}
    }
    let (text, truncated) = match read_text(path) {
        Ok(pair) => pair,
        Err(message) => return PreviewState::error(path, mode, message),
    };
    let (content, outline, syntax) = match mode {
        PreviewMode::Markdown => {
            let (blocks, outline) = markdown_document(&text);
            (PreviewContent::Markdown(blocks), outline, None)
        }
        PreviewMode::Code => {
            let (lines, syntax) = highlight_text_with_syntax(path, &text);
            (
                PreviewContent::Code(lines),
                PreviewOutline::default(),
                Some(syntax),
            )
        }
        PreviewMode::Image | PreviewMode::Pdf | PreviewMode::Video => unreachable!(),
    };
    PreviewState {
        path: path.to_path_buf(),
        mode,
        content,
        outline: Arc::new(outline),
        truncated,
        content_rev: next_content_rev(),
        file_stamp: FileStamp::from_path(path),
        highlight_stamp: None,
        syntax,
    }
}

/// 高速ロード（UI スレッド用）: ファイルを読むが syntect ハイライトはスキップする。
/// Code モードは平文（色なし）を返し、呼び出し側が background で [`highlight_text`] を
/// 走らせて差し替える。Markdown の初回ロードは Issue #232 以降、本文と目次を同時に
/// background で完成させるため、本番の set_preview からはこの関数を呼ばない。
/// Image / Pdf モードは専用ローダーに委譲する。
/// 戻り値の `Option<String>` は Code モードの生テキスト（background ハイライト用）
pub fn load_fast(path: &Path, mode: PreviewMode) -> (PreviewState, Option<String>) {
    match mode {
        PreviewMode::Image => return (load_image(path), None),
        PreviewMode::Pdf => return (load_pdf(path, 0), None),
        PreviewMode::Video => return (load_video(path), None),
        _ => {}
    }
    let (text, truncated) = match read_text(path) {
        Ok(pair) => pair,
        Err(message) => {
            return (PreviewState::error(path, mode, message), None);
        }
    };
    let (content, outline, raw) = match mode {
        PreviewMode::Markdown => {
            let (blocks, outline) = markdown_document(&text);
            (PreviewContent::Markdown(blocks), outline, None)
        }
        PreviewMode::Code => {
            let lines = text.lines().map(|l| vec![plain_span(l)]).collect();
            (
                PreviewContent::Code(lines),
                PreviewOutline::default(),
                Some(text),
            )
        }
        PreviewMode::Image | PreviewMode::Pdf | PreviewMode::Video => unreachable!(),
    };
    (
        PreviewState {
            path: path.to_path_buf(),
            mode,
            content,
            outline: Arc::new(outline),
            truncated,
            content_rev: next_content_rev(),
            file_stamp: FileStamp::from_path(path),
            highlight_stamp: None,
            syntax: None,
        },
        raw,
    )
}

/// ライブリロード用の完成版を作る。ファイル I/O・Markdown パース・syntect・
/// 画像読み込み・PDF ラスタライズのすべてを呼び出し側の background executor で行う。
pub fn load_for_reload(
    path: &Path,
    mode: PreviewMode,
    pdf_raster_key: Option<PdfRasterKey>,
) -> ReloadedPreview {
    let (state, source_bytes) = match mode {
        PreviewMode::Image => (load_image(path), None),
        PreviewMode::Pdf => (
            load_pdf_with_key(
                path,
                pdf_raster_key.unwrap_or_else(|| PdfRasterKey::for_view(2.0, 1.0, 612.0)),
            ),
            None,
        ),
        // 動画はライブリロード対象外だが、呼び出し誤りでも安全に完成状態を返す。
        PreviewMode::Video => (load_video(path), None),
        PreviewMode::Code | PreviewMode::Markdown => {
            let (text, truncated, source) = match read_text_source(path) {
                Ok(loaded) => loaded,
                Err(message) => {
                    return ReloadedPreview {
                        state: PreviewState::error(path, mode, message),
                        source_bytes: None,
                    };
                }
            };
            let (content, outline, syntax) = match mode {
                PreviewMode::Code => {
                    let (lines, syntax) = highlight_text_with_syntax(path, &text);
                    (
                        PreviewContent::Code(lines),
                        PreviewOutline::default(),
                        Some(syntax),
                    )
                }
                PreviewMode::Markdown => {
                    let (blocks, outline) = markdown_document(&text);
                    (PreviewContent::Markdown(blocks), outline, None)
                }
                _ => unreachable!(),
            };
            (
                PreviewState {
                    path: path.to_path_buf(),
                    mode,
                    content,
                    outline: Arc::new(outline),
                    truncated,
                    content_rev: next_content_rev(),
                    file_stamp: FileStamp::from_path(path),
                    highlight_stamp: None,
                    syntax,
                },
                truncated.is_none().then_some(source),
            )
        }
    };
    ReloadedPreview {
        state,
        source_bytes,
    }
}

/// 編集中のペインの読み直しで要る分（基準と突き合わせる中身）だけを読む（#3187）。
///
/// 編集できない中身（読めない・バイナリ・上限を超えた）は `None` = [`load_for_reload`] の
/// `source_bytes` と同じ答え
pub fn read_reload_source(path: &Path) -> Option<Vec<u8>> {
    let (_, truncated, source) = read_text_source(path).ok()?;
    truncated.is_none().then_some(source)
}

pub fn live_reload_supported(mode: PreviewMode) -> bool {
    matches!(
        mode,
        PreviewMode::Code | PreviewMode::Markdown | PreviewMode::Image | PreviewMode::Pdf
    )
}

/// background executor 上で呼ぶ: syntect ハイライトだけを実行して行列を返す。
/// 本番の塗りは構文名つきの [`highlight_text_with_syntax`]（#1948）で、これは名前の要らない
/// テスト・計測が使う
#[cfg_attr(not(test), allow(dead_code))]
pub fn highlight_text(path: &Path, text: &str) -> Vec<Line> {
    highlighter().highlight(path, text)
}

/// [`highlight_text`] に塗った構文名を添える（#1948。[`PreviewState::syntax`] へ記録する）
pub fn highlight_text_with_syntax(path: &Path, text: &str) -> (Vec<Line>, String) {
    highlighter().0.highlight_named(path, text)
}

/// 上限超過の理由（#1660）。`None` なら全文を読んだ
type Truncated = Option<tako_core::preview_limit::Truncation>;

/// テキストとして読む。バイナリ（NUL 含有）は明示エラー、上限超過は切り詰める
fn read_text(path: &Path) -> Result<(String, Truncated), String> {
    read_text_source(path).map(|(text, truncated, _)| (text, truncated))
}

/// 上限 + 1 byte だけ読み、巨大ファイルを丸ごとメモリへ載せずに省略判定する。
fn read_text_source(path: &Path) -> Result<(String, Truncated, Vec<u8>), String> {
    let file = std::fs::File::open(path)
        .map_err(|e| crate::ui_text::preview::cannot_read(&e.to_string()))?;
    // 超えたときに「何 MB だったか」を言うための実寸（読めなければ読んだ量で言う）
    let file_size = file.metadata().ok().map(|meta| meta.len());
    let mut bytes = Vec::with_capacity(MAX_BYTES.min(64 * 1024) + 1);
    file.take((MAX_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|e| crate::ui_text::preview::cannot_read(&e.to_string()))?;
    let read = bytes.len();
    bytes.truncate(MAX_BYTES);
    if bytes.contains(&0) {
        return Err(crate::ui_text::preview::binary_file().into());
    }
    // 表示する本文は編集バッファと同じ（先頭の BOM を外す）。食い違うと、プレビューで選んだ位置や
    // `tako open` の桁が、編集へ移ったときに 1 行目だけずれる（#3190）
    let mut text = tako_core::text_edit::file_body(&String::from_utf8_lossy(&bytes)).to_string();
    let lines = text.lines().count();
    let truncated = tako_core::preview_limit::Truncation::judge(read, file_size, lines);
    if lines > MAX_LINES {
        text = text.lines().take(MAX_LINES).collect::<Vec<_>>().join("\n");
    }
    Ok((text, truncated, bytes))
}

/// シンタックスハイライタの抽象（差し替え点。現実装は syntect、将来 tree-sitter）
pub trait Highlighter: Send + Sync {
    /// パス（拡張子・1 行目）から構文を推定して全行をハイライトする。
    /// 本番の塗りは構文名も要るので [`highlight_text_with_syntax`] を通る（#1948）
    #[cfg_attr(not(test), allow(dead_code))]
    fn highlight(&self, path: &Path, text: &str) -> Vec<Line>;
    /// 言語トークン（``` の info 文字列）からのハイライト（Markdown のコードブロック用）
    fn highlight_lang(&self, lang: &str, text: &str) -> Vec<Line>;
}

/// 構文セットを載せたままにしておく猶予（最後に使ってからの長さ。#815）。
/// 編集の連続打鍵とライブリロードの連投で毎回ロードし直さないための幅で、これを過ぎたら
/// プレビューを開いたままでも手放す（描画済みの色は [`PreviewContent`] 側が持っている）。
pub const SYNTAX_IDLE_GRACE: Duration = Duration::from_secs(30);

/// 構文セットの寿命（#815）。
///
/// 実費は `SyntaxSet` の器（実測 1.04 MB / ロード 0.6〜1.2 ms）ではなく、**ハイライトした
/// 言語ごとに遅延コンパイルされる正規表現**にある（実測: Rust +5.1 MB・bash +10.9 MB・
/// Markdown +10.9 MB・TypeScript +32.0 MB。18 言語を通すと 149 MB まで積み上がる）。
/// これはセットの内側に溜まり、syntect には言語単位で捨てる API が無い。
/// つまり**捨てられる単位はセット全体だけ**なので、「借用が 1 枚も無く、最後の使用から
/// [`SYNTAX_IDLE_GRACE`] 経過したら丸ごと解放する」寿命管理にしている。
/// 実体は下のグローバル 1 個だが、テストが並列でも決定的になるようローカルに作れる形にしてある
struct SyntaxCache {
    /// 生存追跡。借用チケットが 1 枚でも生きていれば upgrade できる
    weak: Weak<SyntectHighlighter>,
    /// 猶予中の保持。これを手放しても、実際の解放は最後のチケットが落ちた時
    keep: Option<Arc<SyntectHighlighter>>,
    last_use: Option<Instant>,
}

impl SyntaxCache {
    const fn new() -> Self {
        Self {
            weak: Weak::new(),
            keep: None,
            last_use: None,
        }
    }

    /// 借りる。載っていなければここでロードする（実測 0.6〜1.2 ms）
    fn acquire(&mut self, now: Instant) -> SyntaxLease {
        self.last_use = Some(now);
        if let Some(arc) = self.weak.upgrade() {
            self.keep = Some(Arc::clone(&arc));
            return SyntaxLease(arc);
        }
        let arc = Arc::new(SyntectHighlighter::new());
        self.weak = Arc::downgrade(&arc);
        self.keep = Some(Arc::clone(&arc));
        SyntaxLease(arc)
    }

    /// 猶予を過ぎていれば保持を手放す。戻り値 = このターンで手放したか。
    /// 借用が残っていれば実解放はそのチケットが落ちた時まで自動的に待つ
    fn release_idle(&mut self, now: Instant, text_preview_open: bool) -> bool {
        if self.keep.is_none() {
            return false;
        }
        let idle = self
            .last_use
            .map_or(Duration::MAX, |t| now.saturating_duration_since(t));
        if !syntax_release_due(idle, text_preview_open) {
            return false;
        }
        self.keep = None;
        true
    }

    /// 構文セットが今メモリに載っているか（保持していなくても、借用中なら載っている）
    fn resident(&self) -> bool {
        self.weak.strong_count() > 0
    }
}

static SYNTAX_CACHE: Mutex<SyntaxCache> = Mutex::new(SyntaxCache::new());

fn syntax_cache() -> MutexGuard<'static, SyntaxCache> {
    SYNTAX_CACHE.lock().unwrap_or_else(|e| e.into_inner())
}

/// ハイライタの借用チケット（#815）。**これが生きている間は構文セットが解放されない**ので、
/// background のハイライト実行中に足元が消えることが型として起こり得ない。
pub struct SyntaxLease(Arc<SyntectHighlighter>);

impl Highlighter for SyntaxLease {
    fn highlight(&self, path: &Path, text: &str) -> Vec<Line> {
        self.0.highlight(path, text)
    }

    fn highlight_lang(&self, lang: &str, text: &str) -> Vec<Line> {
        self.0.highlight_lang(lang, text)
    }
}

impl SyntaxLease {
    /// 編集中の差分再ハイライト（#1648）。`lines` をその場で更新する。
    /// 全文版（[`Highlighter::highlight`]）と同じ [`SyntectHighlighter::step`] を通るので
    /// 塗り分けは一致する。
    ///
    /// `allow_full` が偽なら、差分が使えないとき全文へ落ちずに何もしないで `false` を返す
    /// （#1660。大きい文書の全文は background で塗る）
    pub fn refresh_editor_lines(
        &self,
        path: &Path,
        text: &str,
        cache: &mut HighlightCache,
        lines: &mut Vec<Line>,
        allow_full: bool,
    ) -> bool {
        self.0.refresh(path, text, cache, lines, allow_full)
    }
}

/// 既定ハイライタを借りる。載っていなければここでロードする（実測 0.6〜1.2 ms）
pub fn highlighter() -> SyntaxLease {
    syntax_cache().acquire(Instant::now())
}

/// 保持を手放してよいか（純関数。テストが実時間を待たないための切り出し）
pub(crate) fn syntax_release_due(idle: Duration, text_preview_open: bool) -> bool {
    // テキストのプレビューが 1 枚も無ければ猶予を待たない（閉じた直後に返す）
    !text_preview_open || idle >= SYNTAX_IDLE_GRACE
}

/// 解放をやめて旧挙動（プロセス常駐）へ戻す逃げ道（`TAKO_815_NO_SYNTAX_RELEASE=1`）。
/// #815 の効果を同じバイナリで A/B するためのもの（#786 / #787 / #803 と同じ流儀）
pub(crate) fn syntax_release_disabled() -> bool {
    static OFF: OnceLock<bool> = OnceLock::new();
    *OFF.get_or_init(|| std::env::var_os("TAKO_815_NO_SYNTAX_RELEASE").is_some())
}

/// 使っていない構文セットを手放す（2 秒 tick から呼ぶ。#815）。
/// 実際の解放は最後の [`SyntaxLease`] が落ちた時点で起こるので、ハイライト中に呼んでも安全。
/// 戻り値 = このターンで保持を手放したか
pub fn release_idle_syntax(now: Instant, text_preview_open: bool) -> bool {
    if syntax_release_disabled() {
        return false;
    }
    syntax_cache().release_idle(now, text_preview_open)
}

/// 構文セットが今メモリに載っているか（診断・セルフテスト用）
pub fn syntax_resident() -> bool {
    syntax_cache().resident()
}

/// テーマ側のハイライタ。tako の [`Highlighter`] trait と名前が衝突するので別名で持つ
type ThemeHighlighter<'a> = syntect::highlighting::Highlighter<'a>;

/// ハイライト中の作業状態（1 行進めるたびに更新される）
struct LineState {
    parse: syntect::parsing::ParseState,
    highlight: syntect::highlighting::HighlightState,
}

/// 再開地点へ保存する縮約状態（#1648）。
///
/// `HighlightState` は**スコープスタックから決定的に再構築できる**（syntect の
/// `HighlightState::new` が同じ計算をする）ので保存しない。`ParseState` は復元できないので持つ。
/// 実測: 1 地点あたり 1,669 → 925 バイト
#[derive(Clone, PartialEq)]
struct SavedState {
    parse: syntect::parsing::ParseState,
    path: syntect::parsing::ScopeStack,
}

impl SavedState {
    fn of(state: &LineState) -> Self {
        Self {
            parse: state.parse.clone(),
            path: state.highlight.path.clone(),
        }
    }

    fn restore(&self, theme: &ThemeHighlighter) -> LineState {
        LineState {
            parse: self.parse.clone(),
            highlight: syntect::highlighting::HighlightState::new(theme, self.path.clone()),
        }
    }

    /// 作業状態がこの再開地点と同じところへ戻ったか（clone せずに突き合わせる）
    fn matches(&self, state: &LineState) -> bool {
        self.parse == state.parse && self.path == state.highlight.path
    }
}

/// 再開地点を打つ間隔（行）。
///
/// 1 打鍵の再ハイライトは「直前の再開地点まで戻る助走 + 変わった行 + 次の再開地点まで」なので
/// **狭いほど速く、広いほど省メモリ**。4,666 行の Rust で実測（release / 1 打鍵あたり）:
/// 32 行 = 4.74ms・16 行 = 2.10ms・8 行 = 0.56ms・4 行 = 0.40ms。
/// 再開地点の実費は 1 地点 925 バイトなので、8 行間隔で 0.54 MB・4 行間隔で 1.08 MB。
/// 目標（1 打鍵 1ms 未満）を満たす中で最も省メモリな 8 を採る
const HIGHLIGHT_STRIDE: usize = 8;

/// 構文セットの世代（#1648）。[`SYNTAX_IDLE_GRACE`] で手放して載せ直すと、
/// 行状態が指すコンテキスト ID の意味が変わりうるので、世代を跨いだキャッシュは捨てる
static SYNTAX_GENERATION: AtomicU64 = AtomicU64::new(0);

/// 編集中の再ハイライトを「変わった行 + 状態が収束するまでの後続行」へ絞る行状態キャッシュ（#1648）。
///
/// 1 打鍵ごとに全文を syntect へ通すと 4,666 行で 344ms（release 実測）かかり、UI スレッドが
/// 打鍵のたびに固まる。syntect は行の切れ目の状態を持ち回れるので、**変わった行の手前から
/// 状態が元へ収束するまでだけ**走らせ、残りは前回塗った行をそのまま使い回す。
/// 寿命は編集セッション（[`EditState`]）と同じ = ペインを閉じれば一緒に消える
#[derive(Clone, Default)]
pub struct HighlightCache {
    /// 構文セットの世代（載せ直しを跨いだ状態は使えない）
    generation: u64,
    /// 塗った構文セットの種類（#1935。行数の境目を跨いで入れ替わったら全文を塗り直す）
    variant: crate::syntax_prefilter::Variant,
    /// 解決した構文の名前。1 行目の shebang で変わりうるので毎回照合する
    syntax: String,
    /// 直前にハイライトしたテキスト（変わった範囲の突き合わせに使う）
    text: String,
    /// 行の開始バイト（`text` の行数と同じ長さ）
    starts: Vec<usize>,
    /// 再開地点。`(行番号, その行を読む直前の状態)` の昇順で、先頭は必ず行 0
    checkpoints: Vec<(usize, Arc<SavedState>)>,
    /// 直近の更新で実際に走らせた行数（受け入れ条件の観測点）
    relit: usize,
    /// この行状態が対応する表示行の印（[`PreviewState::highlight_stamp`] と突き合わせる）
    stamp: u64,
    /// 全文の塗りを background へ出す段取り（#1660）
    seed: SeedState,
    /// 大きい文書の扱い（#1660）
    policy: DeferPolicy,
    /// 直近の更新で表示行のどこを差し替えたか（#1660。`(旧の範囲, 入れた行数)`）。
    /// 全文を組み直した更新では `None`
    last_splice: Option<(std::ops::Range<usize>, usize)>,
}

impl HighlightCache {
    /// 塗りが background から戻るのを待っている平文の表示か（#1660）。
    /// 行状態が 1 つも無く、前回の本文の行頭が表示行と同じ数だけある
    fn plain_pending(&self, shown_lines: usize) -> bool {
        self.seed != SeedState::Idle
            && self.checkpoints.is_empty()
            && self.starts.len() == shown_lines
    }

    /// 大きい文書の境目を小さくする（テスト専用。#1660 の境目を小さな文書で跨がせる）
    #[cfg(test)]
    pub(crate) fn set_policy(&mut self, policy: DeferPolicy) {
        self.policy = policy;
    }

    /// 直近の更新で実際に再ハイライトした行数。
    /// **全文へ戻す退行はこの値が行数そのものになる**ので、番犬はここを見る（#1648）。
    /// 差分化は「速いこと」ではなく「塗る行が少ないこと」でしか機械検査できない
    /// （実時間の assert は環境で揺れるので禁止）ため、観測点を製品側に置いてある
    #[allow(dead_code, reason = "検査のための観測点。製品コードからは読まない")]
    pub fn relit(&self) -> usize {
        self.relit
    }

    /// 保持している再開地点の数（メモリ実費の観測点。同上）
    #[allow(dead_code, reason = "検査のための観測点。製品コードからは読まない")]
    pub fn checkpoints(&self) -> usize {
        self.checkpoints.len()
    }

    /// 次に呼ばれたら全文から塗り直す。表示行が自分の書いたものでなくなったときに使う
    fn invalidate(&mut self) {
        self.checkpoints.clear();
    }

    /// 表示行を塗った構文名（#1948）。全文をまだ塗っていない（平文で待っている）なら `None`
    fn painted_syntax(&self) -> Option<&str> {
        (!self.checkpoints.is_empty() && !self.syntax.is_empty()).then_some(self.syntax.as_str())
    }
}

/// 表示行と行状態の対応を示す印（#1648）。0 は「まだ塗っていない」
static HIGHLIGHT_STAMP: AtomicU64 = AtomicU64::new(0);

// 本文を診断へ出さない（`.agent/conventions.md`）。EditState ごと `{:?}` される経路があるので
// 行数と構文名だけを見せる
impl std::fmt::Debug for HighlightCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HighlightCache")
            .field("syntax", &self.syntax)
            .field("lines", &self.starts.len())
            .field("checkpoints", &self.checkpoints.len())
            .field("relit", &self.relit)
            .field("seed", &self.seed)
            .finish()
    }
}

/// 差分化をやめて旧挙動（1 打鍵ごとに全文）へ戻す逃げ道（`TAKO_1648_FULL_HIGHLIGHT=1`）。
/// #1648 の効果を同じバイナリで A/B するためのもの（#815 / #786 / #787 と同じ流儀）
pub(crate) fn full_highlight_forced() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("TAKO_1648_FULL_HIGHLIGHT").is_some())
}

/// `.ino`（Arduino のスケッチ）を C++ の構文で塗るのをやめ、#1949 以前の Plain Text へ戻す
/// 逃げ道（`TAKO_1949_LEGACY=1`）。同じバイナリで A/B するためのもの（#815 / #1648 と同じ流儀）
pub(crate) fn ino_highlight_legacy() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("TAKO_1949_LEGACY").is_ok_and(|v| v == "1"))
}

/// 既存の構文への別名（`.h` = C++・`.pde` = Java・`.jsonc` = JSON・`.json5` = JavaScript）と
/// `.m` / `.h` の本文の判定をやめ、#1953 以前へ戻す逃げ道（`TAKO_1953_LEGACY=1`）。
/// 同じバイナリで A/B するためのもの（#1949 と同じ流儀）
pub(crate) fn syntax_alias_legacy() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("TAKO_1953_LEGACY").is_ok_and(|v| v == "1"))
}

/// 言語の同定の正本（`tako_core::file_type`）の行が名指す構文（two-face の構文名。#1948）。
///
/// A/B: `legacy_1949`（`TAKO_1949_LEGACY=1`）は `.ino` の行（#1949）だけを外して Plain Text へ、
/// `legacy_1953`（`TAKO_1953_LEGACY=1`）は別名の行（[`tako_core::file_type::ALIASES_1953`]）を
/// 外して #1953 以前へ戻す。ほかの行は変わらない
fn table_syntax(
    row: &tako_core::file_type::FileType,
    legacy_1949: bool,
    legacy_1953: bool,
) -> Option<&'static str> {
    if legacy_1949 && row.id == tako_core::file_type::ARDUINO {
        return None;
    }
    if legacy_1953 && tako_core::file_type::ALIASES_1953.contains(&row.id) {
        return None;
    }
    row.syntax
}

/// パスと本文から名指される構文（two-face の構文名）。本文の手掛かり（`.m` / `.h`。#1953）→
/// 言語の同定の正本の行（#1948）の順。`None` = two-face の表に任せる
fn named_syntax(
    path: &Path,
    text: &str,
    legacy_1949: bool,
    legacy_1953: bool,
) -> Option<&'static str> {
    (!legacy_1953)
        .then(|| tako_core::file_type::syntax_by_content(path, text))
        .flatten()
        .or_else(|| {
            tako_core::file_type::identify(path)
                .and_then(|row| table_syntax(row, legacy_1949, legacy_1953))
        })
}

/// いまの表示行を塗った構文名（#1948。CLI / MCP の `syntax` = `ControlHost::preview_syntax`）。
///
/// 塗った時点で記録した名前（[`PreviewState::syntax`]）を先に見るので、塗った後の
/// 問い合わせは構文セットを借りない（#815 の解放を問い合わせで延ばさない）。
/// 塗りが戻る前（開いた直後の平文・大きい文書の全文の塗り待ち）は、**塗りと同じ解決**
/// （同じ関数・同じ本文の頭 = 1 行目と、本文の手掛かりを探す
/// [`tako_core::file_type::SNIFF_LINES`] 行。#1953）をその場で引く。コード表示でなければ `None`
pub fn painted_syntax(preview: &PreviewState, edit: Option<&EditState>) -> Option<String> {
    let PreviewContent::Code(lines) = &preview.content else {
        return None;
    };
    if preview.mode != PreviewMode::Code {
        return None;
    }
    if let Some(name) = &preview.syntax {
        return Some(name.clone());
    }
    let joined: String;
    let head: &str = match edit {
        Some(edit) => edit.buffer.text(),
        None => {
            joined = lines
                .iter()
                .take(tako_core::file_type::SNIFF_LINES)
                .map(|line| {
                    line.iter()
                        .map(|span| span.text.as_str())
                        .collect::<String>()
                })
                .collect::<Vec<_>>()
                .join("\n");
            &joined
        }
    };
    Some(
        highlighter()
            .0
            .syntax_for_path(&preview.path, head)
            .name
            .clone(),
    )
}

/// 編集の塗りが使った構文名を表示へ写す（#1948。全文の塗り待ちの平文なら `None`）
fn adopt_painted_syntax(preview: &mut PreviewState, cache: &HighlightCache) {
    let painted = cache.painted_syntax();
    if preview.syntax.as_deref() != painted {
        preview.syntax = painted.map(str::to_owned);
    }
}

/// 行の開始バイト（[`syntect::util::LinesWithEndings`] と同じ切り方）
fn line_starts(text: &str) -> Vec<usize> {
    let mut starts = Vec::new();
    let mut offset = 0usize;
    for line in syntect::util::LinesWithEndings::from(text) {
        starts.push(offset);
        offset += line.len();
    }
    starts
}

/// 先頭から何バイト一致しているか。1 打鍵でもファイル末尾の編集なら全長を舐めるので、
/// 8 バイトずつ比べてから端数を詰める（1 バイトずつだと 1 MB で ms 級になる）
fn common_prefix_len(a: &[u8], b: &[u8]) -> usize {
    let limit = a.len().min(b.len());
    let mut i = 0;
    while i + 8 <= limit {
        let (x, y) = (&a[i..i + 8], &b[i..i + 8]);
        if x != y {
            break;
        }
        i += 8;
    }
    while i < limit && a[i] == b[i] {
        i += 1;
    }
    i
}

/// 末尾から何バイト一致しているか（`limit` = 先頭一致分を除いた残り）
fn common_suffix_len(a: &[u8], b: &[u8], limit: usize) -> usize {
    let mut i = 0;
    while i + 8 <= limit {
        let (x, y) = (
            &a[a.len() - i - 8..a.len() - i],
            &b[b.len() - i - 8..b.len() - i],
        );
        if x != y {
            break;
        }
        i += 8;
    }
    while i < limit && a[a.len() - 1 - i] == b[b.len() - 1 - i] {
        i += 1;
    }
    i
}

/// syntect 実装（bat / delta と同系の定番。純 Rust 構成 = regex-fancy）
pub struct SyntectHighlighter {
    /// 小さい入力の塗りと構文の解決に使う構文セット = 元の正規表現（#1935）
    syntaxes: syntect::parsing::SyntaxSet,
    /// 大きい入力（[`crate::syntax_prefilter::plain_max_lines`] 行超）の塗りに使う、正規表現へ
    /// 前置きを足した構文セット（#1917 / #1935）。大きい入力を初めて塗るときに載せる
    prefiltered: OnceLock<syntect::parsing::SyntaxSet>,
    /// TS / TSX だけ前置き付きの構文セット（TS を埋め込む Svelte / Vue の大きい入力。#1935）
    ts_only: OnceLock<syntect::parsing::SyntaxSet>,
    theme: syntect::highlighting::Theme,
    /// この構文セットの世代（#1648。[`HighlightCache`] の有効性判定に使う）
    generation: u64,
}

impl SyntectHighlighter {
    fn new() -> Self {
        // bat 由来の拡張構文セット（TOML・TypeScript・Dockerfile 等 213 構文。#320）+ two-face に
        // 無い構文（PowerShell。#1954 = `syntax_extra`）の 214 構文。
        // 小さい入力は元の正規表現で塗る（前置きのコンパイルの固定費を取り返せない。#1935）
        let syntaxes = crate::syntax_prefilter::plain_set();
        let mut themes = syntect::highlighting::ThemeSet::load_defaults().themes;
        let theme = themes
            .remove("base16-eighties.dark")
            .or_else(|| themes.into_values().next())
            .unwrap_or_default();
        Self {
            syntaxes,
            prefiltered: OnceLock::new(),
            ts_only: OnceLock::new(),
            theme,
            generation: SYNTAX_GENERATION.fetch_add(1, Ordering::Relaxed) + 1,
        }
    }

    /// `syntax` の `lines` 行の入力を塗る構文セットとその種類（#1917 / #1935）。
    /// 大きい入力は TS などの正規表現を「当たらない行で VM を起こさない」等価形へ書き換えた
    /// 構文セットで塗る（1 MB の TS 5.9 → 1.8 秒・JavaScript 3.8 → 1.9 秒）。小さい入力は
    /// 前置きのコンパイルの固定費を取り返せないので元の正規表現で塗る（UI スレッドで塗る
    /// チャットのコードブロック・エディタの全文の塗り直しの冷えた 1 回目を重くしない）。
    /// 境目は構文ごとの損益分岐（TS 50 行〜HTML 10,000 行）
    fn set_for(
        &self,
        syntax: &str,
        lines: usize,
    ) -> (
        &syntect::parsing::SyntaxSet,
        crate::syntax_prefilter::Variant,
    ) {
        use crate::syntax_prefilter::Variant;
        let variant = crate::syntax_prefilter::variant_for(syntax, lines);
        let set = match variant {
            Variant::Plain => &self.syntaxes,
            Variant::All => self
                .prefiltered
                .get_or_init(crate::syntax_prefilter::syntax_set),
            Variant::TsOnly => self
                .ts_only
                .get_or_init(crate::syntax_prefilter::ts_only_set),
        };
        (set, variant)
    }

    /// 構文の解決は小さい入力用の構文セットで行うので、塗る構文セットの同じ構文へ引き直す
    /// （2 つの構文セットは構文・文脈の並びが同じで、正規表現の文字列だけが違う。#1935）
    fn same_syntax_in<'a>(
        set: &'a syntect::parsing::SyntaxSet,
        syntax: &'a syntect::parsing::SyntaxReference,
    ) -> &'a syntect::parsing::SyntaxReference {
        set.find_syntax_by_name(&syntax.name).unwrap_or(syntax)
    }

    /// 読み取り / 編集で共用する構文解決。本文の手掛かり（`.m` = MATLAB / Objective-C。#1953）→
    /// 言語の同定の正本（`tako_core::file_type`）の行が構文を名指していればそれ（#1948）。
    /// 無ければ構文セット（two-face = bat 由来の 213 構文 + PowerShell。#1954）の表を
    /// ファイル名 → 拡張子 → shebang（1 行目）の優先順で引く。
    /// ファイル名を先に試すのは CMakeLists.txt 等の拡張子が汎用（.txt）でも
    /// ファイル名で特定できるケースを拾うため。
    fn syntax_for_path<'a>(
        &'a self,
        path: &Path,
        text: &str,
    ) -> &'a syntect::parsing::SyntaxReference {
        if let Some(syn) = named_syntax(path, text, ino_highlight_legacy(), syntax_alias_legacy())
            .and_then(|name| self.syntaxes.find_syntax_by_name(name))
        {
            return syn;
        }
        let file_name = path.file_name().and_then(|v| v.to_str());
        // ファイル名での解決を先に試す（CMakeLists.txt・Dockerfile・Makefile 等）
        if let Some(syn) = file_name.and_then(|name| self.syntaxes.find_syntax_by_extension(name)) {
            return syn;
        }
        let extension = path
            .extension()
            .and_then(|value| value.to_str())
            .map(str::to_ascii_lowercase);
        extension
            .as_deref()
            .and_then(|ext| self.syntaxes.find_syntax_by_extension(ext))
            .or_else(|| {
                text.lines()
                    .next()
                    .and_then(|line| self.syntaxes.find_syntax_by_first_line(line))
            })
            .unwrap_or_else(|| self.syntaxes.find_syntax_plain_text())
    }

    /// 全文を塗り、塗った構文名を添える（#1948。読み取り表示とライブリロードの塗り）
    fn highlight_named(&self, path: &Path, text: &str) -> (Vec<Line>, String) {
        let syntax = self.syntax_for_path(path, text);
        (self.run(syntax, text), syntax.name.clone())
    }

    /// 1 行分の初期状態（まだ 1 行も読んでいない地点）
    fn initial_state(
        &self,
        syntax: &syntect::parsing::SyntaxReference,
        theme: &ThemeHighlighter,
    ) -> LineState {
        LineState {
            parse: syntect::parsing::ParseState::new(syntax),
            highlight: syntect::highlighting::HighlightState::new(
                theme,
                syntect::parsing::ScopeStack::new(),
            ),
        }
    }

    /// **1 行だけ**進める。全文ハイライトも編集中の差分ハイライトもここを通る（#1648）。
    ///
    /// 1 行の計算を 1 実装に閉じてあるので、「全文で塗った色」と「差分で塗った色」が
    /// 食い違うことが構造的に起こらない（食い違いは見た目の退行として表に出る）。
    /// `load_defaults_newlines` の構文は改行込みの入力を前提にする。`str::lines()` で
    /// 改行を落とすと shell の shebang 後などで状態遷移が閉じず、標準言語でも行全体が
    /// 同じ色になる。パーサには改行を渡し、UI の 1 行要素からは末尾改行だけ除く。
    fn step(
        &self,
        set: &syntect::parsing::SyntaxSet,
        theme: &ThemeHighlighter,
        state: &mut LineState,
        line: &str,
    ) -> Line {
        let regions = match state.parse.parse_line(line, set) {
            Ok(ops) => syntect::highlighting::HighlightIterator::new(
                &mut state.highlight,
                &ops[..],
                line,
                theme,
            )
            .collect::<Vec<_>>(),
            // ハイライト失敗行は素のテキストへ劣化（表示を欠けさせない）
            Err(_) => return vec![plain_span(line.trim_end_matches(['\r', '\n']))],
        };
        let visible_len = line
            .strip_suffix("\r\n")
            .or_else(|| line.strip_suffix('\n'))
            .map_or(line.len(), str::len);
        let mut remaining = visible_len;
        regions
            .into_iter()
            .filter_map(|(style, fragment)| {
                if remaining == 0 {
                    return None;
                }
                let len = fragment.len().min(remaining);
                remaining -= len;
                Some(Span {
                    // 切り出し安全: region は行を隙間なく覆い、len は断片の端か改行の直前 = 文字境界
                    text: fragment[..len].to_string(),
                    color: Some(tako_core::Rgb {
                        r: style.foreground.r,
                        g: style.foreground.g,
                        b: style.foreground.b,
                    }),
                    bold: style
                        .font_style
                        .contains(syntect::highlighting::FontStyle::BOLD),
                    italic: style
                        .font_style
                        .contains(syntect::highlighting::FontStyle::ITALIC),
                })
            })
            .collect()
    }

    fn run(&self, syntax: &syntect::parsing::SyntaxReference, text: &str) -> Vec<Line> {
        use syntect::util::LinesWithEndings;
        let (set, _) = self.set_for(&syntax.name, text.lines().count());
        let syntax = Self::same_syntax_in(set, syntax);
        let theme = ThemeHighlighter::new(&self.theme);
        let mut state = self.initial_state(syntax, &theme);
        LinesWithEndings::from(text)
            .map(|line| self.step(set, &theme, &mut state, line))
            .collect()
    }

    /// 編集中の再ハイライト（#1648）。`lines` をその場で差し替え、実際に走らせた行数を
    /// `cache.relit` へ記録する。キャッシュが使えない条件（初回・構文が変わった・
    /// 構文セットを載せ直した・塗る構文セットが前置きの有無で入れ替わった・行数が食い違う）
    /// なら全文へ落ちる
    fn refresh(
        &self,
        path: &Path,
        text: &str,
        cache: &mut HighlightCache,
        lines: &mut Vec<Line>,
        allow_full: bool,
    ) -> bool {
        let syntax = self.syntax_for_path(path, text);
        let (set, variant) = self.set_for(&syntax.name, text.lines().count());
        let syntax = Self::same_syntax_in(set, syntax);
        let reusable = !full_highlight_forced()
            && cache.generation == self.generation
            && cache.variant == variant
            && cache.syntax == syntax.name
            && !cache.checkpoints.is_empty()
            && cache.starts.len() == lines.len();
        if reusable {
            self.refresh_incremental(set, text, cache, lines);
        } else if allow_full {
            self.refresh_full(set, syntax, text, cache, lines);
            cache.variant = variant;
        } else {
            return false;
        }
        cache.stamp = HIGHLIGHT_STAMP.fetch_add(1, Ordering::Relaxed) + 1;
        true
    }

    /// 全文を走らせてキャッシュを作り直す
    fn refresh_full(
        &self,
        set: &syntect::parsing::SyntaxSet,
        syntax: &syntect::parsing::SyntaxReference,
        text: &str,
        cache: &mut HighlightCache,
        lines: &mut Vec<Line>,
    ) {
        use syntect::util::LinesWithEndings;
        let theme = ThemeHighlighter::new(&self.theme);
        let mut state = self.initial_state(syntax, &theme);
        let mut checkpoints = vec![(0usize, Arc::new(SavedState::of(&state)))];
        lines.clear();
        for (index, line) in LinesWithEndings::from(text).enumerate() {
            if index > 0 && index % HIGHLIGHT_STRIDE == 0 {
                checkpoints.push((index, Arc::new(SavedState::of(&state))));
            }
            lines.push(self.step(set, &theme, &mut state, line));
        }
        cache.generation = self.generation;
        cache.syntax.clear();
        cache.syntax.push_str(&syntax.name);
        cache.starts = line_starts(text);
        cache.checkpoints = checkpoints;
        cache.relit = lines.len();
        cache.text.clear();
        cache.text.push_str(text);
        // 全文ぶんの行状態が揃った = background へ出す必要は無い（出している分の結果は捨てる）
        cache.seed = SeedState::Idle;
    }

    /// 変わった行の手前から、状態が前回と同じところへ収束するまでだけ走らせる。
    ///
    /// 収束したら残りの行は**前回塗った結果をそのまま使う**（`lines` の後半は動かさない）。
    /// ブロックコメントを開く打鍵のように状態が最後まで戻らない編集では、
    /// 収束しないまま末尾まで走る = 全文と同じコストになる（原理的な最悪で、これは正しい）。
    ///
    /// ただし**大きい文書（[`DeferPolicy::sync_max_lines`] 超）では [`DeferPolicy::budget_lines`]
    /// 行で打ち切る**（#1660。10 万行の末尾まで走ると UI スレッドが約 2 秒止まる）。
    /// 打ち切った後ろは文字だけ正しい行（前回の色 / 平文）にして、全文の塗りを
    /// background へ出す印（`SeedState::Wanted`）を立てる
    fn refresh_incremental(
        &self,
        set: &syntect::parsing::SyntaxSet,
        text: &str,
        cache: &mut HighlightCache,
        lines: &mut Vec<Line>,
    ) {
        let new = text.as_bytes();
        let old_len = lines.len();
        let (head, tail, new_starts) = changed_lines(cache, text);
        let new_len = new_starts.len();
        let budget = (new_len > cache.policy.sync_max_lines && !sync_seed_forced())
            .then_some(cache.policy.budget_lines);

        let resume = cache
            .checkpoints
            .partition_point(|(line, _)| *line <= head)
            .saturating_sub(1);
        let start = cache.checkpoints[resume].0;
        // 直前の再開地点が上限以上手前 = 前回の打ち切りで行状態を捨てた区間の編集（#1660）。
        // ここから塗り直すと、background の塗りが戻るまで打鍵ごとに上限ぶん
        // （250 行 ≒ 5〜15ms）払い続けるので、変わった行を平文で差し替えて色は塗りに任せる
        if budget.is_some_and(|limit| head - start >= limit) {
            let tail_new = new_len - tail;
            let fresh: Vec<Line> = (head..tail_new)
                .map(|i| plain_editor_line(line_at(text, &new_starts, i)))
                .collect();
            cache.last_splice = Some((head..old_len - tail, fresh.len()));
            lines.splice(head..old_len - tail, fresh);
            cache.checkpoints.truncate(resume + 1);
            cache.relit = 0;
            cache.starts = new_starts;
            cache.text.clear();
            cache.text.push_str(text);
            if cache.seed == SeedState::Idle {
                cache.seed = SeedState::Wanted;
            }
            return;
        }
        let theme = ThemeHighlighter::new(&self.theme);
        let mut state = cache.checkpoints[resume].1.restore(&theme);

        // 行番号のずれ（行が増えた編集なら負、減った編集なら正）
        let shift = old_len as isize - new_len as isize;
        let mut candidates = cache.checkpoints[resume + 1..].iter().peekable();
        let mut fresh: Vec<Line> = Vec::new();
        let mut fresh_points: Vec<(usize, Arc<SavedState>)> = Vec::new();
        let mut last_point = start;
        let mut cursor = start;
        // 打ち切った地点（old 側の行番号, その再開地点の添字）
        let mut stopped: Option<(usize, usize)> = None;
        // 上限で打ち切ったか（#1660。大きい文書だけ）
        let mut exhausted = false;

        while cursor < new_len {
            if budget.is_some_and(|limit| cursor - start >= limit) {
                exhausted = true;
                break;
            }
            let mirrored = cursor as isize + shift;
            // 末尾の一致領域へ入っていて、old 側の再開地点と状態が揃ったらそこで打ち切る
            if cursor + tail >= new_len && mirrored >= 0 {
                let mirrored = mirrored as usize;
                while candidates.peek().is_some_and(|(line, _)| *line < mirrored) {
                    candidates.next();
                }
                if let Some((line, saved)) = candidates.peek() {
                    if *line == mirrored && saved.matches(&state) {
                        let index = cache.checkpoints.partition_point(|(l, _)| *l < mirrored);
                        stopped = Some((mirrored, index));
                        break;
                    }
                }
            }
            if cursor > start && cursor - last_point >= HIGHLIGHT_STRIDE {
                fresh_points.push((cursor, Arc::new(SavedState::of(&state))));
                last_point = cursor;
            }
            let end = new_starts.get(cursor + 1).copied().unwrap_or(new.len());
            let line = &text[new_starts[cursor]..end];
            fresh.push(self.step(set, &theme, &mut state, line));
            cursor += 1;
        }

        cache.relit = cursor - start;
        if exhausted {
            // 打ち切った行から後ろ（#1660）。尻の一致領域に入っていれば文字は前回と同じなので
            // 前回の行をずらして使い、変わった範囲の途中なら平文で埋めてから尻へつなぐ
            let tail_new = new_len - tail;
            let old_stop = if cursor >= tail_new {
                (cursor as isize + shift) as usize
            } else {
                fresh.extend(
                    (cursor..tail_new).map(|i| plain_editor_line(line_at(text, &new_starts, i))),
                );
                old_len - tail
            };
            cache.last_splice = Some((start..old_stop, fresh.len()));
            lines.splice(start..old_stop, fresh);
            // 打ち切った先の行状態は分からない = 手前の再開地点だけ残す
            let mut points = cache.checkpoints[..=resume].to_vec();
            points.append(&mut fresh_points);
            cache.checkpoints = points;
            cache.starts = new_starts;
            cache.text.clear();
            cache.text.push_str(text);
            if cache.seed == SeedState::Idle {
                cache.seed = SeedState::Wanted;
            }
            return;
        }
        let old_stop = stopped.map_or(old_len, |(line, _)| line);
        cache.last_splice = Some((start..old_stop, fresh.len()));
        lines.splice(start..old_stop, fresh);

        let mut points = cache.checkpoints[..=resume].to_vec();
        points.append(&mut fresh_points);
        if let Some((_, index)) = stopped {
            // 使い回す後半は行番号だけずらす（状態そのものは同じ Arc を共有する）
            for (line, saved) in &cache.checkpoints[index..] {
                let line = (*line as isize - shift) as usize;
                // 行を削った編集では打ち切り地点が再開地点と重なることがある。
                // そのとき状態は同じ（そうでなければ打ち切っていない）ので 1 つにまとめ、
                // 再開地点の列を**昇順かつ一意**に保つ（`partition_point` の前提）
                if points.last().is_some_and(|(last, _)| *last >= line) {
                    continue;
                }
                points.push((line, Arc::clone(saved)));
            }
        }
        cache.checkpoints = points;
        cache.starts = new_starts;
        cache.text.clear();
        cache.text.push_str(text);
    }
}

fn plain_span(text: &str) -> Span {
    Span {
        text: text.to_string(),
        color: None,
        bold: false,
        italic: false,
    }
}

impl Highlighter for SyntectHighlighter {
    fn highlight(&self, path: &Path, text: &str) -> Vec<Line> {
        self.run(self.syntax_for_path(path, text), text)
    }

    fn highlight_lang(&self, lang: &str, text: &str) -> Vec<Line> {
        self.run(self.syntax_for_token(lang), text)
    }
}

impl SyntectHighlighter {
    /// Markdown のコードブロックの言語トークン（```` ```cpp ````）から構文を特定する。
    /// 言語の同定の正本の別名（```` ```ino ```` = C++。#1949 / ```` ```jsonc ```` = JSON。#1953）→
    /// two-face のトークンの順（#1948）
    fn syntax_for_token(&self, lang: &str) -> &syntect::parsing::SyntaxReference {
        tako_core::file_type::by_fence_token(lang)
            .and_then(|row| table_syntax(row, ino_highlight_legacy(), syntax_alias_legacy()))
            .and_then(|name| self.syntaxes.find_syntax_by_name(name))
            .or_else(|| self.syntaxes.find_syntax_by_token(lang))
            .unwrap_or_else(|| self.syntaxes.find_syntax_plain_text())
    }
}

/// パース中に持ち回る構造の状態。`flush` がここを見てブロック種別を決める
#[derive(Default)]
struct MdParseState {
    /// リストのネスト（None = 箇条書き、Some(n) = 番号付きの次番号）
    lists: Vec<Option<u64>>,
    quote_depth: usize,
    heading: Option<u8>,
    /// 直近の `- [ ]` / `- [x]` マーカー（項目の先頭ブロックにだけ効く）
    task: Option<bool>,
    /// 今のリスト項目でまだブロックを出していない（= マーカーを描く番）
    item_pending_marker: bool,
}

/// Markdown をブロック列へパースする（FR-3.3）。GFM テーブルは表構造として保持し、
/// HTML など未対応の構造はテキストとして段落へ劣化させ、内容を落とさない。
/// Markdown のパーサオプション（描画と編集中の目次が同じものを使う。#1661）
fn markdown_options() -> pulldown_cmark::Options {
    use pulldown_cmark::Options;
    let mut options = Options::empty();
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TASKLISTS);
    // Issue #656: 表を表構造として受け取る（従来は素のテキストへ潰れていた）
    options.insert(Options::ENABLE_TABLES);
    options
}

fn parse_markdown_blocks(text: &str) -> Vec<MdBlock> {
    use pulldown_cmark::{CodeBlockKind, Event, Parser, Tag, TagEnd};

    let options = markdown_options();
    // Issue #1202: 先頭の UTF-8 BOM を落としてから渡す。BOM が `#` の直前に居ると
    // pulldown-cmark は行頭の `#` を見出しと認識せず、**1 行目だけ**生テキストで出る。
    // Windows は BOM 付き UTF-8 が既定で作られる場面が多い（PowerShell 5.1 の
    // `Set-Content -Encoding UTF8` / メモ帳）ので遭遇率が高い。
    // ここは Markdown の唯一の入口（プレビュー / チャット / 更新ノート / md_view が通る）。
    // **剥がすのはパーサへ渡す本文だけ**で、編集・保存が持つ生テキストには触らないので
    // BOM 付きファイルを保存し直しても BOM は消えない
    let parser = Parser::new_ext(tako_core::text::strip_bom(text), options);

    let mut blocks: Vec<MdBlock> = Vec::new();
    let mut spans: Vec<MdSpan> = Vec::new();
    let (mut bold, mut italic, mut strike) = (0u32, 0u32, 0u32);
    // リンクは深さカウンタではなく遷移先のスタックで持つ（⌘+クリックで開くため。#680）。
    // md にリンクの入れ子は無いが、閉じ忘れの入力でも `last()` が現在のリンクを指す
    let mut link_urls: Vec<String> = Vec::new();
    let mut state = MdParseState::default();
    // コードブロック蓄積（lang, 本文）
    let mut code: Option<(Option<String>, String)> = None;
    // 表の蓄積（Some の間はセル単位でスパンを回収する）
    let mut table: Option<MdTableBuilder> = None;

    let push_span = |spans: &mut Vec<MdSpan>,
                     text: &str,
                     code_span: bool,
                     bold: u32,
                     italic: u32,
                     strike: u32,
                     link: Option<&str>| {
        if text.is_empty() {
            return;
        }
        spans.push(MdSpan {
            text: text.to_string(),
            bold: bold > 0,
            italic: italic > 0,
            code: code_span,
            strike: strike > 0,
            link_url: link.map(str::to_string),
        });
    };
    // 段落・見出し等の区切りで溜まったスパンをブロック化する
    fn flush(blocks: &mut Vec<MdBlock>, spans: &mut Vec<MdSpan>, state: &mut MdParseState) {
        if spans.is_empty() {
            return;
        }
        let spans = std::mem::take(spans);
        let kind = if let Some(level) = state.heading {
            MdBlockKind::Heading { level, spans }
        } else if let Some(counter) = state.lists.last() {
            let first = state.item_pending_marker;
            state.item_pending_marker = false;
            MdBlockKind::ListItem {
                ordered: counter.map(|n| n.saturating_sub(1)),
                task: if first { state.task.take() } else { None },
                continuation: !first,
                spans,
            }
        } else {
            MdBlockKind::Paragraph { spans }
        };
        blocks.push(MdBlock::nested(kind, state.quote_depth, state.lists.len()));
    }

    for event in parser {
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                flush(&mut blocks, &mut spans, &mut state);
                state.heading = Some(level as u8);
            }
            Event::End(TagEnd::Heading(_)) => {
                flush(&mut blocks, &mut spans, &mut state);
                state.heading = None;
            }
            Event::Start(Tag::List(start)) => {
                flush(&mut blocks, &mut spans, &mut state);
                state.lists.push(start);
            }
            Event::End(TagEnd::List(_)) => {
                flush(&mut blocks, &mut spans, &mut state);
                state.lists.pop();
            }
            Event::Start(Tag::Item) => {
                flush(&mut blocks, &mut spans, &mut state);
                if let Some(Some(counter)) = state.lists.last_mut() {
                    *counter += 1;
                }
                state.item_pending_marker = true;
                state.task = None;
            }
            Event::End(TagEnd::Item) => {
                flush(&mut blocks, &mut spans, &mut state);
                // 中身が空の項目（`-` だけの行）でもマーカーは残す
                if state.item_pending_marker {
                    flush_empty_item(&mut blocks, &mut state);
                }
            }
            Event::Start(Tag::BlockQuote(_)) => {
                flush(&mut blocks, &mut spans, &mut state);
                state.quote_depth += 1;
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                flush(&mut blocks, &mut spans, &mut state);
                state.quote_depth = state.quote_depth.saturating_sub(1);
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                flush(&mut blocks, &mut spans, &mut state);
                let lang = match kind {
                    CodeBlockKind::Fenced(info) => info
                        .split_whitespace()
                        .next()
                        .filter(|token| !token.is_empty())
                        .map(str::to_string),
                    CodeBlockKind::Indented => None,
                };
                code = Some((lang, String::new()));
            }
            Event::End(TagEnd::CodeBlock) => {
                if let Some((lang, body)) = code.take() {
                    let body = body.strip_suffix('\n').unwrap_or(&body);
                    let lines = highlighter().highlight_lang(lang.as_deref().unwrap_or(""), body);
                    let kind = MdBlockKind::CodeBlock { lang, lines };
                    // リスト項目の中のコードブロックも項目の続きとして字下げする
                    state.item_pending_marker = false;
                    blocks.push(MdBlock::nested(kind, state.quote_depth, state.lists.len()));
                }
            }
            Event::Start(Tag::Table(alignments)) => {
                flush(&mut blocks, &mut spans, &mut state);
                spans.clear();
                table = Some(MdTableBuilder::new(&alignments));
            }
            Event::End(TagEnd::Table) => {
                if let Some(builder) = table.take() {
                    state.item_pending_marker = false;
                    blocks.push(MdBlock::nested(
                        builder.finish(),
                        state.quote_depth,
                        state.lists.len(),
                    ));
                }
            }
            Event::Start(Tag::TableHead) => {
                if let Some(builder) = table.as_mut() {
                    builder.in_head = true;
                }
            }
            Event::End(TagEnd::TableHead) => {
                if let Some(builder) = table.as_mut() {
                    builder.end_row();
                    builder.in_head = false;
                }
            }
            Event::Start(Tag::TableRow) => {}
            Event::End(TagEnd::TableRow) => {
                if let Some(builder) = table.as_mut() {
                    builder.end_row();
                }
            }
            Event::Start(Tag::TableCell) => spans.clear(),
            Event::End(TagEnd::TableCell) => {
                if let Some(builder) = table.as_mut() {
                    builder.push_cell(std::mem::take(&mut spans));
                }
            }
            Event::Start(Tag::Paragraph) => {
                flush(&mut blocks, &mut spans, &mut state);
            }
            Event::End(TagEnd::Paragraph) => {
                flush(&mut blocks, &mut spans, &mut state);
            }
            Event::Start(Tag::Strong) => bold += 1,
            Event::End(TagEnd::Strong) => bold = bold.saturating_sub(1),
            Event::Start(Tag::Emphasis) => italic += 1,
            Event::End(TagEnd::Emphasis) => italic = italic.saturating_sub(1),
            Event::Start(Tag::Strikethrough) => strike += 1,
            Event::End(TagEnd::Strikethrough) => strike = strike.saturating_sub(1),
            Event::Start(Tag::Link { dest_url, .. }) => link_urls.push(dest_url.to_string()),
            Event::End(TagEnd::Link) => {
                link_urls.pop();
            }
            Event::Rule => {
                flush(&mut blocks, &mut spans, &mut state);
                blocks.push(MdBlock::new(MdBlockKind::Rule));
            }
            Event::Text(t) => {
                if let Some((_, body)) = code.as_mut() {
                    body.push_str(&t);
                } else {
                    push_span(
                        &mut spans,
                        &t,
                        false,
                        bold,
                        italic,
                        strike,
                        link_urls.last().map(String::as_str),
                    );
                }
            }
            Event::Code(t) => push_span(
                &mut spans,
                &t,
                true,
                bold,
                italic,
                strike,
                link_urls.last().map(String::as_str),
            ),
            Event::SoftBreak | Event::HardBreak => push_span(
                &mut spans,
                " ",
                false,
                bold,
                italic,
                strike,
                link_urls.last().map(String::as_str),
            ),
            // チェックボックスは描画側が図形で描く（絵文字全廃 #217）。ここでは状態だけ持つ
            Event::TaskListMarker(done) => state.task = Some(done),
            // HTML 等はインラインテキストとして劣化（内容を落とさない）
            Event::Html(t) | Event::InlineHtml(t) => push_span(
                &mut spans,
                &t,
                false,
                bold,
                italic,
                strike,
                link_urls.last().map(String::as_str),
            ),
            _ => {}
        }
    }
    flush(&mut blocks, &mut spans, &mut state);
    blocks
}

/// 中身が空のリスト項目（`- [ ]` だけ / `-` だけ）でもマーカー行を残す
fn flush_empty_item(blocks: &mut Vec<MdBlock>, state: &mut MdParseState) {
    let Some(counter) = state.lists.last() else {
        return;
    };
    state.item_pending_marker = false;
    blocks.push(MdBlock::nested(
        MdBlockKind::ListItem {
            ordered: counter.map(|n| n.saturating_sub(1)),
            task: state.task.take(),
            continuation: false,
            spans: Vec::new(),
        },
        state.quote_depth,
        state.lists.len(),
    ));
}

/// 等幅フォントでの表示幅の近似（全角 = 2、半角 = 1）。表の列幅の初期配分に使うだけなので
/// East Asian Width の厳密判定までは要らない（Issue #656）
pub fn md_display_width(text: &str) -> usize {
    text.chars()
        .map(|c| {
            let cp = c as u32;
            let wide = matches!(cp,
                0x1100..=0x115F      // ハングル字母
                | 0x2E80..=0x303E    // CJK 部首・記号
                | 0x3041..=0x33FF    // かな・注音・囲み CJK
                | 0x3400..=0x4DBF    // CJK 拡張 A
                | 0x4E00..=0x9FFF    // CJK 統合漢字
                | 0xA000..=0xA4CF    // イ文字
                | 0xAC00..=0xD7A3    // ハングル音節
                | 0xF900..=0xFAFF    // CJK 互換漢字
                | 0xFE30..=0xFE6F    // CJK 互換形
                | 0xFF00..=0xFF60    // 全角形
                | 0xFFE0..=0xFFE6
                | 0x1F300..=0x1FAFF  // 絵文字（幅 2 で数える）
                | 0x20000..=0x3FFFD  // CJK 拡張 B 以降
            );
            if wide {
                2
            } else {
                1
            }
        })
        .sum()
}

/// 表の列幅の比（合計 1.0）。内容の表示幅から決めるが、極端な比率にならないよう
/// 1 列あたり 4〜30 文字相当へ丸め、さらにセルの左右パディング相当を全列へ一律に足す。
/// パディング分を足さないと「短いが折り返せない語」（`dark` 等）の列が痩せすぎて
/// 1 語が 2 行に割れる。狭いペインでも全列が見えるよう flex で伸縮させる前提の
/// 初期配分なので、厳密な実測幅ではなく表示幅の近似で足りる（Issue #656）
pub fn md_table_column_shares(header: &[MdCell], rows: &[Vec<MdCell>], columns: usize) -> Vec<f32> {
    if columns == 0 {
        return Vec::new();
    }
    let cell_width = |cell: &MdCell| -> usize {
        cell.iter()
            .map(|span| md_display_width(&span.text))
            .sum::<usize>()
    };
    let mut widths = vec![0usize; columns];
    for row in std::iter::once(header).chain(rows.iter().map(Vec::as_slice)) {
        for (index, cell) in row.iter().enumerate().take(columns) {
            widths[index] = widths[index].max(cell_width(cell));
        }
    }
    // セル左右パディング（描画側の `base * 0.6` × 2）を文字幅へ換算した分
    const PADDING_COLUMNS: f32 = 2.0;
    let weighted: Vec<f32> = widths
        .iter()
        .map(|w| (*w).clamp(4, 30) as f32 + PADDING_COLUMNS)
        .collect();
    let total: f32 = weighted.iter().sum();
    if total <= 0.0 {
        return vec![1.0 / columns as f32; columns];
    }
    weighted.iter().map(|w| w / total).collect()
}

/// 箇条書きマーカーの字形（絵文字を使わず図形で描く。#217 の絵文字全廃に従う）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MdBullet {
    /// 塗りの丸（第 1 階層）
    Dot,
    /// 中抜きの丸（第 2 階層）
    Ring,
    /// 塗りの四角（第 3 階層以降）
    Square,
}

/// リストのネスト段（1 始まり）からマーカー字形を決める
pub fn md_bullet_for_depth(list_depth: usize) -> MdBullet {
    match list_depth {
        0 | 1 => MdBullet::Dot,
        2 => MdBullet::Ring,
        _ => MdBullet::Square,
    }
}

/// インライン列の中のリンクを「連結テキスト上のバイト範囲 + 遷移先」で返す（#680）。
///
/// 範囲の原点は `md_block_line_texts` が作る 1 行分のテキスト（= スパンの text を
/// 連結したもの）で、テキスト選択・ヒットテストと同じ座標系。`**強調**` 混在で
/// 1 リンクが複数スパンに割れるので、同じ遷移先が隣接していれば 1 本へ束ねる。
pub fn md_link_ranges(spans: &[MdSpan]) -> Vec<(std::ops::Range<usize>, String)> {
    let mut out: Vec<(std::ops::Range<usize>, String)> = Vec::new();
    let mut offset = 0usize;
    for span in spans {
        let start = offset;
        offset += span.text.len();
        let Some(url) = span.link_url.as_deref() else {
            continue;
        };
        match out.last_mut() {
            Some((range, prev)) if prev == url && range.end == start => range.end = offset,
            _ => out.push((start..offset, url.to_string())),
        }
    }
    out
}

/// コードブロックの装飾なし論理テキスト（コピー用。行は `\n` 区切り）。
///
/// ハイライトのスパン分割・色を落として元のコードへ戻す。インデントと空行は
/// そのまま残る（`md_block_line_texts` のコードブロック行と同一の文字列）
pub fn md_code_block_text(lines: &[Line]) -> String {
    lines
        .iter()
        .map(|line| {
            line.iter()
                .map(|span| span.text.as_str())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// 表の組み立て。列数は必ずヘッダ（= 配置指定）の長さに正規化するので、
/// 行ごとにセル数が違う壊れた表でもグリッドがずれない（Issue #656）
struct MdTableBuilder {
    align: Vec<MdAlign>,
    header: Vec<MdCell>,
    rows: Vec<Vec<MdCell>>,
    row: Vec<MdCell>,
    in_head: bool,
}

impl MdTableBuilder {
    fn new(alignments: &[pulldown_cmark::Alignment]) -> Self {
        use pulldown_cmark::Alignment;
        Self {
            align: alignments
                .iter()
                .map(|a| match a {
                    Alignment::None => MdAlign::None,
                    Alignment::Left => MdAlign::Left,
                    Alignment::Center => MdAlign::Center,
                    Alignment::Right => MdAlign::Right,
                })
                .collect(),
            header: Vec::new(),
            rows: Vec::new(),
            row: Vec::new(),
            in_head: false,
        }
    }

    fn push_cell(&mut self, cell: MdCell) {
        self.row.push(cell);
    }

    fn end_row(&mut self) {
        let row = std::mem::take(&mut self.row);
        if row.is_empty() {
            return;
        }
        if self.in_head {
            self.header = row;
        } else {
            self.rows.push(row);
        }
    }

    fn finish(mut self) -> MdBlockKind {
        // 未確定の行（End(TableRow) が来ない壊れた入力）も取りこぼさない
        self.end_row();
        let columns = self
            .align
            .len()
            .max(self.header.len())
            .max(self.rows.iter().map(Vec::len).max().unwrap_or(0))
            .max(1);
        self.align.resize(columns, MdAlign::None);
        let fit = |mut row: Vec<MdCell>| {
            row.resize(columns, Vec::new());
            row
        };
        MdBlockKind::Table {
            align: self.align,
            header: fit(self.header),
            rows: self.rows.into_iter().map(fit).collect(),
        }
    }
}

/// Markdown 本文とアウトラインを 1 回のロードで完成させる（Issue #232）。
/// アウトラインの対象は描画ブロック番号なので、クリック時に再パースせず直接スクロールできる。
fn markdown_document(text: &str) -> (Vec<MdBlock>, PreviewOutline) {
    let blocks = parse_markdown_blocks(text);
    let items = blocks
        .iter()
        .enumerate()
        .filter_map(|(block, entry)| {
            let MdBlockKind::Heading { level, spans } = &entry.kind else {
                return None;
            };
            let title = spans
                .iter()
                .map(|span| span.text.as_str())
                .collect::<String>()
                .trim()
                .to_string();
            (!title.is_empty()).then_some(PreviewOutlineItem {
                title,
                level: *level,
                target: PreviewOutlineTarget::MarkdownBlock { block },
            })
        })
        .collect();
    (blocks, PreviewOutline::new(items))
}

/// 編集セッションの本文から Markdown の表示を組む（#1661。編集を抜けたときの描き直し）。
///
/// ディスクから読むのではなく**本文**から組むので、未保存のまま抜けても書いたとおりに
/// 描かれ、目次も書き換えた見出しで作り直される。上限（#1660）はファイルから読むときと
/// 同じ判定で切り詰める（打鍵で上限を越えた本文を丸ごと描かない）
pub fn markdown_from_text(path: &Path, text: &str) -> PreviewState {
    let (text, truncated) = limit_text(text);
    let (blocks, outline) = markdown_document(&text);
    PreviewState {
        path: path.to_path_buf(),
        mode: PreviewMode::Markdown,
        content: PreviewContent::Markdown(blocks),
        outline: Arc::new(outline),
        truncated,
        content_rev: next_content_rev(),
        file_stamp: FileStamp::from_path(path),
        highlight_stamp: None,
        syntax: None,
    }
}

/// レイアウト（`layout.json`）へ書く表示モード（#1661）。
///
/// 編集中の表示（`Code`）ではなく、**編集を抜けたら戻るモード**を書く。再起動で
/// 編集セッションは戻らないので、`code` を書くと Markdown がコード表示のまま戻ってくる
pub fn layout_mode(preview: &PreviewState, edit: Option<&EditState>) -> PreviewMode {
    match edit {
        Some(edit) if edit.resumes_rendered() => PreviewMode::Markdown,
        _ => preview.mode,
    }
}

/// 読み込みの上限（#1660）を本文へ掛ける。判定は [`read_text_source`] と同じ
/// `Truncation::judge`（バイトの超過を先に見る）
fn limit_text(text: &str) -> (std::borrow::Cow<'_, str>, Truncated) {
    let lines = text.lines().count();
    let truncated =
        tako_core::preview_limit::Truncation::judge(text.len(), Some(text.len() as u64), lines);
    if truncated.is_none() {
        return (std::borrow::Cow::Borrowed(text), None);
    }
    let end = text.floor_char_boundary(MAX_BYTES);
    let cut = &text[..end];
    let cut = if cut.lines().count() > MAX_LINES {
        cut.lines().take(MAX_LINES).collect::<Vec<_>>().join("\n")
    } else {
        cut.to_string()
    };
    (std::borrow::Cow::Owned(cut), truncated)
}

/// 編集中の目次（#1661）。見出しの行（1 始まり）を指す。
///
/// **項目の並びとタイトルは [`markdown_document`] の目次と同じ規則**で作る（同じパーサ・
/// 同じオプション・BOM の剥がし方・タイトルの組み方・空の見出しを落とす）。同じ本文なら
/// k 番目どうしが同じ見出しを指し、`markdown_outlines_agree` テストが突き合わせる。
/// 描画ブロックは組まない（コードブロックの色付けもしない）ので、全文を描くより軽い
/// （実測 release・同じパーサとオプションで見出しだけを走査: 5,000 行 0.58ms / 10 万行 13.8ms）
pub fn markdown_source_outline(text: &str) -> PreviewOutline {
    use pulldown_cmark::{Event, Parser, Tag, TagEnd};

    let body = tako_core::text::strip_bom(text);
    let mut items = Vec::new();
    // 見出しの中なら（level, 行, タイトル）
    let mut heading: Option<(u8, usize, String)> = None;
    // 行は前回の位置から数え足す（毎回先頭から数えない）
    let (mut line, mut counted) = (1usize, 0usize);
    for (event, range) in Parser::new_ext(body, markdown_options()).into_offset_iter() {
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                line += body.as_bytes()[counted..range.start]
                    .iter()
                    .filter(|b| **b == b'\n')
                    .count();
                counted = range.start;
                heading = Some((level as u8, line, String::new()));
            }
            Event::End(TagEnd::Heading(_)) => {
                if let Some((level, at, title)) = heading.take() {
                    let title = title.trim();
                    if !title.is_empty() {
                        items.push(PreviewOutlineItem {
                            title: title.to_string(),
                            level,
                            target: PreviewOutlineTarget::SourceLine { line: at },
                        });
                    }
                }
            }
            // タイトルへ入るものは描画の見出しのスパンと同じ（`parse_markdown_blocks`）
            Event::Text(t) | Event::Code(t) | Event::Html(t) | Event::InlineHtml(t) => {
                if let Some((_, _, title)) = heading.as_mut() {
                    title.push_str(&t);
                }
            }
            Event::SoftBreak | Event::HardBreak => {
                if let Some((_, _, title)) = heading.as_mut() {
                    title.push(' ');
                }
            }
            _ => {}
        }
    }
    PreviewOutline::new(items)
}

/// Markdown ブロックだけを必要とする経路（アウトライン不要のとき）。
///
/// アップデート詳細画面のリリースノート（#690）と単体テストが使う。
/// **md のパースはこの 1 本（`pulldown-cmark`）が正**で、表示側が独自に解くことはしない。
pub fn markdown_blocks(text: &str) -> Vec<MdBlock> {
    parse_markdown_blocks(text)
}

/// 表示品質確認用の代表 Markdown（Issue #656）。全ブロック種別・全見出しレベル・
/// 配置指定つき表・ネスト引用・深いリスト・タスクリストを 1 本に収めてある。
/// 単体テストと visual-test（実ピクセル検査）が同じ内容を見るため定数で共有する。
#[cfg(any(test, feature = "visual-test"))]
pub const MARKDOWN_SHOWCASE: &str = include_str!("../resources/fixtures/markdown-showcase.md");

#[cfg(test)]
mod tests {
    use super::*;

    fn is_pdf_path(path: &Path) -> bool {
        matches!(
            path.extension().and_then(|e| e.to_str()),
            Some(ext) if ext.eq_ignore_ascii_case("pdf")
        )
    }

    fn is_video_path(path: &Path) -> bool {
        matches!(
            path.extension().and_then(|e| e.to_str()),
            Some(ext) if matches!(
                ext.to_ascii_lowercase().as_str(),
                "mp4" | "webm" | "mov" | "avi" | "mkv"
            )
        )
    }

    #[test]
    fn rustコードがハイライトされる() {
        let dir = std::env::temp_dir().join(format!("tako-preview-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("main.rs");
        std::fs::write(&path, "fn main() {\n    let x = 1;\n}\n").unwrap();
        let state = load(&path, PreviewMode::Code);
        let PreviewContent::Code(lines) = &state.content else {
            panic!("Code になる: {:?}", state.content);
        };
        assert_eq!(lines.len(), 3);
        // キーワード `fn` が複数スパンに分かれ、色が付く
        assert!(lines[0].len() > 1, "1 行目が複数スパンに分かれる");
        assert!(lines[0].iter().any(|s| s.color.is_some()));
        assert_eq!(
            lines[0].iter().map(|s| s.text.as_str()).collect::<String>(),
            "fn main() {"
        );
        assert!(state.truncated.is_none());
        assert!(!state.markdown_capable());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #1202: 先頭に UTF-8 BOM が付いた Markdown でも **1 行目の見出しが H1 になる**。
    ///
    /// BOM が `#` の直前に居ると pulldown-cmark は行頭の `#` を見出しと認識せず、
    /// 1 行目だけ生テキストの段落になる（2 行目以降は正しく描かれるので気付きにくい）。
    /// Windows は BOM 付き UTF-8 が既定で作られる場面が多い
    /// （PowerShell 5.1 の `Set-Content -Encoding UTF8` / メモ帳）
    #[test]
    fn bom付きmarkdownでも先頭行が見出しになる() {
        let body = "# sample project\n\n## Sections\n\n本文\n";
        let with_bom = format!("\u{feff}{body}");
        // 先頭 3 バイトが EF BB BF であること（PowerShell が作る形と同じ）
        assert_eq!(&with_bom.as_bytes()[..3], &[0xEF, 0xBB, 0xBF]);

        let bom = markdown_blocks(&with_bom);
        let plain = markdown_blocks(body);
        // BOM の有無でブロック列が 1 つも変わらない
        assert_eq!(
            format!("{bom:?}"),
            format!("{plain:?}"),
            "BOM の有無でパース結果が変わっている"
        );
        assert!(
            matches!(
                &bom[0].kind,
                MdBlockKind::Heading { level: 1, spans } if spans[0].text == "sample project"
            ),
            "1 行目が H1 になっていない: {:?}",
            bom[0]
        );
        // 2 行目以降は元から効いていた（回帰していないことの確認）
        assert!(bom.iter().any(
            |b| matches!(&b.kind, MdBlockKind::Heading { level: 2, spans }
                if spans[0].text == "Sections")
        ));
    }

    /// #1202 のエッジ: BOM しかない / BOM + 空行 + 見出し / 文中の U+FEFF
    #[test]
    fn bomのエッジケースで壊れない() {
        // BOM だけ = 空文書（panic せず空のブロック列）
        assert!(markdown_blocks("\u{feff}").is_empty());
        // BOM + 空行 + 見出し（BOM の行に本文が無い形）
        let blocks = markdown_blocks("\u{feff}\n# 後ろの見出し\n");
        assert!(
            matches!(
                &blocks[0].kind,
                MdBlockKind::Heading { level: 1, spans } if spans[0].text == "後ろの見出し"
            ),
            "BOM + 空行のあとの見出しが H1 になっていない: {blocks:?}"
        );
        // 文中の U+FEFF は本文として残す（剥がすのは先頭 1 個だけ）
        let inline = markdown_blocks("段落\u{feff}中\n");
        let MdBlockKind::Paragraph { spans } = &inline[0].kind else {
            panic!("段落になる: {inline:?}");
        };
        assert!(
            spans.iter().any(|s| s.text.contains('\u{feff}')),
            "文中の U+FEFF まで落としている: {spans:?}"
        );
    }

    #[test]
    fn markdownがブロックへパースされる() {
        let text = "# 見出し\n\n本文 **強調** と `code`。\n\n- 項目1\n- 項目2\n\n```rust\nfn f() {}\n```\n\n---\n";
        let blocks = markdown_blocks(text);
        assert!(matches!(
            &blocks[0].kind,
            MdBlockKind::Heading { level: 1, spans } if spans[0].text == "見出し"
        ));
        let MdBlockKind::Paragraph { spans } = &blocks[1].kind else {
            panic!("段落になる: {:?}", blocks[1]);
        };
        assert!(spans.iter().any(|s| s.bold && s.text == "強調"));
        assert!(spans.iter().any(|s| s.code && s.text == "code"));
        let items: Vec<_> = blocks
            .iter()
            .filter_map(|b| match &b.kind {
                MdBlockKind::ListItem { ordered, spans, .. } => {
                    Some((*ordered, spans[0].text.clone()))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            items,
            vec![(None, "項目1".to_string()), (None, "項目2".to_string())]
        );
        assert!(blocks
            .iter()
            .any(|b| matches!(&b.kind, MdBlockKind::CodeBlock { lang, lines }
                if lang.as_deref() == Some("rust") && !lines.is_empty())));
        assert!(blocks.iter().any(|b| matches!(b.kind, MdBlockKind::Rule)));
    }

    /// Issue #656: GFM テーブルが表構造として保持され、配置指定も残る
    #[test]
    fn gfmテーブルが表構造へパースされる() {
        let text = "| 左 | 中央 | 右 |\n|:---|:---:|---:|\n| a | `b` | **c** |\n| d |  | f |\n";
        let blocks = markdown_blocks(text);
        let table = blocks
            .iter()
            .find_map(|b| match &b.kind {
                MdBlockKind::Table {
                    align,
                    header,
                    rows,
                } => Some((align, header, rows)),
                _ => None,
            })
            .expect("表ブロックになる");
        let (align, header, rows) = table;
        assert_eq!(align, &vec![MdAlign::Left, MdAlign::Center, MdAlign::Right]);
        assert_eq!(header.len(), 3);
        assert_eq!(header[1][0].text, "中央");
        assert_eq!(rows.len(), 2);
        // セル内のインライン装飾は保持される
        assert!(rows[0][1].iter().any(|s| s.code && s.text == "b"));
        assert!(rows[0][2].iter().any(|s| s.bold && s.text == "c"));
        // 空セルは空スパン列（列数はヘッダに合わせて正規化）
        assert_eq!(rows[1].len(), 3);
        assert!(rows[1][1].is_empty());
    }

    /// 行ごとにセル数が違う壊れた表でも列数を正規化してグリッドを崩さない
    #[test]
    fn 列数が揃わない表は正規化される() {
        let text = "| a | b | c |\n|---|---|---|\n| 1 |\n| 1 | 2 | 3 | 4 |\n";
        let blocks = markdown_blocks(text);
        let MdBlockKind::Table {
            align,
            header,
            rows,
        } = &blocks
            .iter()
            .find(|b| matches!(b.kind, MdBlockKind::Table { .. }))
            .expect("表ブロックになる")
            .kind
        else {
            unreachable!()
        };
        let columns = align.len();
        assert_eq!(header.len(), columns);
        for row in rows {
            assert_eq!(row.len(), columns, "全行が同じ列数へ揃う");
        }
    }

    /// タスクリストはテキストではなく状態として持つ（描画側が図形で描く）
    #[test]
    fn タスクリストは完了状態を持つ() {
        let blocks = markdown_blocks("- [x] done\n- [ ] todo\n- plain\n");
        let tasks: Vec<_> = blocks
            .iter()
            .filter_map(|b| match &b.kind {
                MdBlockKind::ListItem { task, spans, .. } => {
                    Some((*task, spans[0].text.trim().to_string()))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            tasks,
            vec![
                (Some(true), "done".to_string()),
                (Some(false), "todo".to_string()),
                (None, "plain".to_string()),
            ]
        );
        // 旧実装は "[x] " をテキストへ混ぜていた。混ざっていないことを固定する
        assert!(blocks.iter().all(|b| match &b.kind {
            MdBlockKind::ListItem { spans, .. } => !spans.iter().any(|s| s.text.contains("[x]")),
            _ => true,
        }));
    }

    /// 引用のネストと、引用の中のリスト・コードブロックが引用深さを持つ
    #[test]
    fn 引用の深さが各ブロックに載る() {
        let blocks = markdown_blocks("> 外側\n>\n> > 内側\n>\n> - 引用内リスト\n\n平文\n");
        let depths: Vec<_> = blocks
            .iter()
            .map(|b| {
                (
                    b.quote_depth,
                    match &b.kind {
                        MdBlockKind::Paragraph { spans } => spans[0].text.clone(),
                        MdBlockKind::ListItem { spans, .. } => spans[0].text.clone(),
                        other => format!("{other:?}"),
                    },
                )
            })
            .collect();
        assert_eq!(depths[0], (1, "外側".to_string()));
        assert_eq!(depths[1], (2, "内側".to_string()));
        assert_eq!(depths[2], (1, "引用内リスト".to_string()));
        assert_eq!(depths[3], (0, "平文".to_string()));
    }

    /// リスト項目の 2 つ目以降のブロックはマーカーを重複させない
    #[test]
    fn リスト項目内の継続ブロックはマーカーを出さない() {
        let blocks = markdown_blocks("- 一段落目\n\n  二段落目\n\n  ```sh\n  ls\n  ```\n");
        let items: Vec<_> = blocks
            .iter()
            .filter_map(|b| match &b.kind {
                MdBlockKind::ListItem {
                    continuation,
                    spans,
                    ..
                } => Some((*continuation, spans[0].text.clone(), b.list_depth)),
                _ => None,
            })
            .collect();
        assert_eq!(items[0], (false, "一段落目".to_string(), 1));
        assert_eq!(items[1], (true, "二段落目".to_string(), 1));
        // 項目内のコードブロックもリスト段を持ち、字下げが揃う
        assert!(blocks
            .iter()
            .any(|b| matches!(&b.kind, MdBlockKind::CodeBlock { .. }) && b.list_depth == 1));
    }

    #[test]
    fn md_display_widthは全角を2で数える() {
        assert_eq!(md_display_width("dark"), 4);
        assert_eq!(md_display_width("既定値"), 6);
        assert_eq!(md_display_width("UI テーマ"), 3 + 6);
        // 記号・アクセント付きラテンは半角扱い
        assert_eq!(md_display_width("café"), 4);
        assert_eq!(md_display_width(""), 0);
    }

    /// Issue #656: 短くて折り返せない列（`dark`）が痩せて 1 語 2 行に割れないこと。
    /// パディング相当を足さない旧実装ではこの列の取り分が足りなかった
    #[test]
    fn md_table_column_sharesは短い列にも取り分を残す() {
        let cell = |text: &str| -> MdCell {
            vec![MdSpan {
                text: text.to_string(),
                ..MdSpan::default()
            }]
        };
        let header = vec![cell("コマンド"), cell("既定値"), cell("説明")];
        let rows = vec![
            vec![
                cell("tako autosuggest"),
                cell("dark"),
                cell("UI テーマの切替。引数なしで現在値"),
            ],
            vec![cell("tako lang"), cell("auto"), cell("表示言語")],
        ];
        let shares = md_table_column_shares(&header, &rows, 3);
        assert_eq!(shares.len(), 3);
        assert!((shares.iter().sum::<f32>() - 1.0).abs() < 1e-5);
        // 450px 相当の表幅で「dark」(4 文字 ≒ 34px) + パディング 16px が入ること
        let table_width = 450.0;
        let value_column = shares[1] * table_width;
        assert!(
            value_column >= 50.0,
            "既定値の列が痩せすぎ: {value_column:.1}px"
        );
        // 一番広い列が全体を占有しない（他列が読める幅を保つ）
        assert!(shares[2] < 0.7, "説明の列が占有しすぎ: {}", shares[2]);
        // 列数だけ渡して中身が空でも均等割りで返る
        let empty = md_table_column_shares(&[], &[], 3);
        assert_eq!(empty.len(), 3);
        assert!((empty[0] - 1.0 / 3.0).abs() < 1e-5);
        assert!(md_table_column_shares(&[], &[], 0).is_empty());
    }

    #[test]
    fn md_bullet_for_depthは階層で字形を変える() {
        assert_eq!(md_bullet_for_depth(1), MdBullet::Dot);
        assert_eq!(md_bullet_for_depth(2), MdBullet::Ring);
        assert_eq!(md_bullet_for_depth(3), MdBullet::Square);
        assert_eq!(md_bullet_for_depth(9), MdBullet::Square);
    }

    /// 言語指定なしフェンスは lang=None（描画側が等幅の素表示にする）
    #[test]
    fn 言語指定なしコードフェンス() {
        let blocks = markdown_blocks("```\nplain text\n```\n");
        assert!(blocks.iter().any(|b| matches!(
            &b.kind,
            MdBlockKind::CodeBlock { lang: None, lines } if !lines.is_empty()
        )));
    }

    /// 代表 md（フィクスチャ）に全要素が含まれ、全部パースできること
    #[test]
    fn 代表フィクスチャに全ブロック種別が含まれる() {
        let blocks = markdown_blocks(MARKDOWN_SHOWCASE);
        let mut seen = std::collections::BTreeSet::new();
        let mut heading_levels = std::collections::BTreeSet::new();
        for block in &blocks {
            seen.insert(match &block.kind {
                MdBlockKind::Heading { level, .. } => {
                    heading_levels.insert(*level);
                    "heading"
                }
                MdBlockKind::Paragraph { .. } => "paragraph",
                MdBlockKind::ListItem { .. } => "list",
                MdBlockKind::CodeBlock { .. } => "code",
                MdBlockKind::Table { .. } => "table",
                MdBlockKind::Rule => "rule",
            });
        }
        for kind in ["heading", "paragraph", "list", "code", "table", "rule"] {
            assert!(seen.contains(kind), "{kind} がフィクスチャに無い");
        }
        assert_eq!(
            heading_levels,
            (1u8..=6).collect(),
            "H1〜H6 すべてがフィクスチャに要る"
        );
        // 引用・タスク・言語なしフェンス・配置指定つき表も揃っていること
        assert!(blocks.iter().any(|b| b.quote_depth >= 2), "ネスト引用");
        assert!(blocks.iter().any(|b| b.list_depth >= 3), "深いネストリスト");
        assert!(blocks
            .iter()
            .any(|b| matches!(&b.kind, MdBlockKind::ListItem { task: Some(_), .. })));
        assert!(blocks
            .iter()
            .any(|b| matches!(&b.kind, MdBlockKind::CodeBlock { lang: None, .. })));
        assert!(blocks.iter().any(|b| matches!(
            &b.kind,
            MdBlockKind::Table { align, .. }
                if align.contains(&MdAlign::Center) && align.contains(&MdAlign::Right)
        )));
        // #680: ⌘+クリックの検証に必要な「開けるリンク」と「開けないリンク」が両方要る
        let urls: Vec<String> = blocks
            .iter()
            .flat_map(|b| match &b.kind {
                MdBlockKind::Heading { spans, .. }
                | MdBlockKind::Paragraph { spans }
                | MdBlockKind::ListItem { spans, .. } => md_link_ranges(spans),
                MdBlockKind::Table { header, rows, .. } => std::iter::once(header)
                    .chain(rows.iter())
                    .flat_map(|row| row.iter())
                    .flat_map(|cell| md_link_ranges(cell))
                    .collect(),
                _ => Vec::new(),
            })
            .map(|(_, url)| url)
            .collect();
        assert!(
            urls.iter()
                .filter(|u| tako_core::md_links::browser_url(u).is_some())
                .count()
                >= 2,
            "開ける http(s) リンクが 2 本以上要る: {urls:?}"
        );
        for expected in ["#", "./", "javascript:"] {
            assert!(
                urls.iter().any(|u| u.starts_with(expected)),
                "開けないリンク（{expected}）がフィクスチャに無い: {urls:?}"
            );
        }
    }

    #[test]
    fn markdownアウトラインは重複見出しを別位置へ保持する() {
        let (blocks, outline) =
            markdown_document("# 概要\n\n本文\n\n## 詳細\n\n説明\n\n## 詳細\n\n再掲\n");
        assert_eq!(blocks.len(), 6);
        assert_eq!(outline.items.len(), 3);
        assert_eq!(outline.items[0].title, "概要");
        assert_eq!(outline.items[0].level, 1);
        assert_eq!(
            outline.items[0].target,
            PreviewOutlineTarget::MarkdownBlock { block: 0 }
        );
        assert_eq!(outline.items[1].title, "詳細");
        assert_eq!(outline.items[2].title, "詳細");
        assert_ne!(outline.items[1].target, outline.items[2].target);
    }

    #[test]
    fn markdown見出しなしは空アウトラインになる() {
        let (_, outline) = markdown_document("本文だけ\n\n- 項目\n");
        assert!(outline.is_empty());
    }

    #[test]
    fn 番号付きリストとネスト() {
        let blocks = markdown_blocks("1. one\n2. two\n   - sub\n");
        let items: Vec<_> = blocks
            .iter()
            .filter_map(|b| match &b.kind {
                MdBlockKind::ListItem { ordered, spans, .. } => {
                    Some((b.list_depth, *ordered, spans[0].text.clone()))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            items,
            vec![
                (1, Some(1), "one".to_string()),
                (1, Some(2), "two".to_string()),
                (2, None, "sub".to_string()),
            ]
        );
    }

    /// 開始番号を指定した番号付きリスト（`5.` から始まる）でも表示番号が続く
    #[test]
    fn 番号付きリストの開始番号を尊重する() {
        let blocks = markdown_blocks("5. five\n6. six\n");
        let numbers: Vec<_> = blocks
            .iter()
            .filter_map(|b| match &b.kind {
                MdBlockKind::ListItem { ordered, .. } => *ordered,
                _ => None,
            })
            .collect();
        assert_eq!(numbers, vec![5, 6]);
    }

    #[test]
    fn バイナリと不在は明示エラーになる() {
        let dir = std::env::temp_dir().join(format!("tako-preview-bin-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("bin.dat");
        std::fs::write(&path, [0u8, 159, 146, 150]).unwrap();
        // 実装が組んだ文言とカタログの比較は言語を固定した区間の中で行う（#1274）
        crate::ui_text::tests_support::for_each_lang(|| {
            let state = load(&path, PreviewMode::Code);
            assert!(
                matches!(&state.content, PreviewContent::Error(m) if m == crate::ui_text::preview::binary_file())
            );
        });
        let state = load(&dir.join("no-such.txt"), PreviewMode::Code);
        assert!(matches!(&state.content, PreviewContent::Error(_)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #3187: 編集中の読み直しは全文の色分けを作らずに中身だけ読む。突き合わせる中身は
    /// 表示ごと作り直す読み直し（`load_for_reload`）と同じ答えになる
    #[test]
    fn 編集中の読み直しの中身は表示ごとの読み直しと同じ() {
        let dir = tako_core::test_residue::ScratchDir::new("reload-source-3187");
        let over_lines = "x\n".repeat(MAX_LINES + 1);
        for (name, bytes, editable) in [
            ("text.rs", &b"fn main() {}\n"[..], true),
            ("empty.rs", &b""[..], true),
            ("crlf-bom.txt", &b"\xEF\xBB\xBFa\r\nb\r\n"[..], true),
            // UTF-8 でない中身は渡す（読み直しが断って競合として知らせる = #1659）
            ("sjis.txt", &b"\x82\xA0\n"[..], true),
            ("binary.rs", &b"a\0b"[..], false),
            ("over.txt", over_lines.as_bytes(), false),
        ] {
            let path = dir.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            let source = read_reload_source(&path);
            assert_eq!(source.as_deref(), editable.then_some(bytes), "{name}");
            let full = load_for_reload(&path, PreviewMode::Code, None).source_bytes;
            assert_eq!(source, full, "{name}");
        }
        assert_eq!(read_reload_source(&dir.path().join("missing.rs")), None);
    }

    /// #3190: 表示の 1 行目と編集の 1 行目は同じ文字から始まる（プレビューで選んだ位置・
    /// `tako open` の桁が、編集へ移ってもずれない）。突き合わせに渡す中身は全バイトのまま
    #[test]
    fn bom付きのファイルは表示と編集で1行目が揃う() {
        let dir = tako_core::test_residue::ScratchDir::new("bom-columns-3190");
        for (name, file, first) in [
            ("a.py", "\u{feff}x = 1\n", "x = 1"),
            ("a.json", "\u{feff}{\"a\": 1}\r\n", "{\"a\": 1}"),
            ("only.txt", "\u{feff}", ""),
            ("two.txt", "\u{feff}\u{feff}x\n", "\u{feff}x"),
            ("none.txt", "x\n", "x"),
        ] {
            let path = dir.path().join(name);
            std::fs::write(&path, file).unwrap();
            let state = load(&path, PreviewMode::Code);
            let PreviewContent::Code(lines) = &state.content else {
                panic!("{name}: コードとして開かない");
            };
            let shown: String = lines
                .first()
                .map(|line| line.iter().map(|span| span.text.as_str()).collect())
                .unwrap_or_default();
            assert_eq!(shown, first, "{name}: 表示");
            let edit = EditState::open(&state).unwrap();
            let edited = edit.buffer.text().lines().next().unwrap_or_default();
            assert_eq!(edited, first, "{name}: 編集");
            assert_eq!(edit.buffer.file_text(), file, "{name}");
            assert_eq!(
                read_reload_source(&path).as_deref(),
                Some(file.as_bytes()),
                "{name}"
            );
        }
    }

    /// #3187: 本文を持つのは編集中か未保存のセッションだけ。閲覧中の検索で開いただけの
    /// セッションは持たない = 外の変更で表示ごと差し替わる（中身だけの読み直しにしない）
    #[test]
    fn 本文を持つのは編集中か未保存のセッションだけ() {
        let dir = tako_core::test_residue::ScratchDir::new("holds-text-3187");
        let path = dir.path().join("a.rs");
        std::fs::write(&path, "a\n").unwrap();
        let mut edit = EditState::open(&load(&path, PreviewMode::Code)).unwrap();
        assert!(edit.holds_text(), "編集中");
        edit.editing = false;
        assert!(!edit.holds_text(), "閲覧中の検索だけ");
        edit.buffer.insert("x");
        assert!(edit.holds_text(), "編集を抜けても未保存の変更が残っている");
    }

    #[test]
    fn ライブリロードは完成状態を作り巨大ファイルを上限で止める() {
        let dir = std::env::temp_dir().join(format!("tako-preview-reload-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("note.md");
        std::fs::write(&path, "# 変更後\n").unwrap();

        let loaded = load_for_reload(&path, PreviewMode::Markdown, None);
        assert!(matches!(
            &loaded.state.content,
            PreviewContent::Markdown(blocks)
                if matches!(&blocks[0].kind, MdBlockKind::Heading { spans, .. }
                    if spans[0].text == "変更後")
        ));
        assert_eq!(
            loaded.source_bytes.as_deref(),
            Some("# 変更後\n".as_bytes())
        );

        std::fs::write(&path, vec![b'x'; MAX_BYTES + 128]).unwrap();
        let huge = load_for_reload(&path, PreviewMode::Code, None);
        assert_eq!(
            huge.state.truncated,
            Some(tako_core::preview_limit::Truncation::Bytes {
                size: (MAX_BYTES + 128) as u64
            })
        );
        assert!(huge.source_bytes.is_none());
        assert!(matches!(huge.state.content, PreviewContent::Code(_)));

        std::fs::remove_file(&path).unwrap();
        let deleted = load_for_reload(&path, PreviewMode::Markdown, None);
        assert!(matches!(deleted.state.content, PreviewContent::Error(_)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ライブリロード対象はテキスト・画像・pdfに限る() {
        assert!(live_reload_supported(PreviewMode::Code));
        assert!(live_reload_supported(PreviewMode::Markdown));
        assert!(live_reload_supported(PreviewMode::Image));
        assert!(live_reload_supported(PreviewMode::Pdf));
        assert!(!live_reload_supported(PreviewMode::Video));
    }

    /// 性能計測（通常テストでは走らせない）: `cargo test -p tako-app --release -- --ignored --nocapture perf_`
    #[test]
    #[ignore = "性能計測（--release で --ignored 指定のとき手動実行）"]
    fn perf_ハイライト計測() {
        use std::time::Instant;
        let src_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/main.rs");

        let t0 = Instant::now();
        let hl = highlighter();
        let init = t0.elapsed();
        eprintln!("[perf] SyntaxSet+Theme ロード: {:?}", init);

        let text = std::fs::read_to_string(&src_path).unwrap();
        let lines = text.lines().count().min(MAX_LINES);
        let capped: String = text.lines().take(MAX_LINES).collect::<Vec<_>>().join("\n");

        let t1 = Instant::now();
        let out = hl.highlight(&src_path, &capped);
        eprintln!(
            "[perf] highlight main.rs（{} 行）: {:?}（{} 行出力）",
            lines,
            t1.elapsed(),
            out.len()
        );

        // 2 回目（SyntaxSet ロード済み）の load() 全体 = 旧同期経路
        let t2 = Instant::now();
        let state = load(&src_path, PreviewMode::Code);
        eprintln!(
            "[perf] load() 同期全体: {:?} truncated={:?}",
            t2.elapsed(),
            state.truncated
        );

        // load_fast = UI スレッドが払うコスト（ファイル読み + 平文化のみ）
        let t2b = Instant::now();
        let (fast_state, raw) = load_fast(&src_path, PreviewMode::Code);
        eprintln!(
            "[perf] load_fast() UI コスト: {:?} truncated={:?} raw={}bytes",
            t2b.elapsed(),
            fast_state.truncated,
            raw.as_ref().map(|s| s.len()).unwrap_or(0)
        );

        // Markdown: このリポジトリの requirements.md（大きめの実物）
        let md_path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.agent/requirements.md");
        if md_path.is_file() {
            let md = std::fs::read_to_string(&md_path).unwrap();
            let t3 = Instant::now();
            let blocks = markdown_blocks(&md);
            eprintln!(
                "[perf] markdown_blocks requirements.md（{} bytes）: {:?}（{} ブロック）",
                md.len(),
                t3.elapsed(),
                blocks.len()
            );
        }
    }

    /// 構文の塗りをテストスレッドで直接呼んだ所要（#1916。GUI 内の塗りと比べる側）。
    /// 入力は `TAKO_1916_PERF_FILE`（GUI に開かせるのと同じファイル）、回数は
    /// `TAKO_1916_PERF_ROUNDS`（既定 2）。`scripts/test-highlight-app-nap-1916.sh` が呼ぶ
    #[test]
    #[ignore = "性能計測（--release で --ignored 指定のとき手動実行）"]
    fn perf_塗りの所要_テストスレッド() {
        let Some(path) = std::env::var_os("TAKO_1916_PERF_FILE").map(PathBuf::from) else {
            eprintln!("[perf] 1916: TAKO_1916_PERF_FILE が無いので測らない");
            return;
        };
        let rounds: usize = std::env::var("TAKO_1916_PERF_ROUNDS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(2);
        let text = std::fs::read_to_string(&path).expect("計測の入力");
        for round in 1..=rounds {
            let t0 = std::time::Instant::now();
            let lines = highlight_text(&path, &text);
            eprintln!(
                "[perf] 1916 test-thread round={round} ms={} lines={}",
                t0.elapsed().as_millis(),
                lines.len()
            );
        }
    }

    /// 大きいファイルの編集計測（#1660）。`TAKO_1660_PERF_FILE` があればそのファイル、
    /// 無ければ main.rs の行を巡回して 10 万行 / 10 MB を合成する。
    /// `cargo test -p tako-app --release -- --ignored --nocapture perf_大きいファイル`
    #[test]
    #[ignore = "性能計測（--release で --ignored 指定のとき手動実行）"]
    fn perf_大きいファイルの編集計測() {
        use std::time::Instant;
        fn rss_kb() -> u64 {
            let mut ps = std::process::Command::new("ps");
            let out = tako_core::platform::process::no_console_window(&mut ps)
                .args(["-o", "rss=", "-p", &std::process::id().to_string()])
                .output()
                .expect("ps");
            String::from_utf8_lossy(&out.stdout)
                .trim()
                .parse()
                .unwrap_or(0)
        }
        fn stats(label: &str, mut samples: Vec<Duration>) {
            samples.sort();
            let median = samples[samples.len() / 2];
            let worst = *samples.last().unwrap();
            eprintln!(
                "[perf] {label}: 中央値 {median:?} / 最悪 {worst:?}（{} 回）",
                samples.len()
            );
        }
        let dir = std::env::temp_dir().join(format!("tako-perf-1660-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = match std::env::var_os("TAKO_1660_PERF_FILE") {
            Some(p) => {
                let src = PathBuf::from(p);
                let dst = dir.join(src.file_name().unwrap());
                std::fs::copy(&src, &dst).unwrap();
                dst
            }
            None => {
                let src = std::fs::read_to_string(
                    Path::new(env!("CARGO_MANIFEST_DIR")).join("src/main.rs"),
                )
                .unwrap();
                let pool: Vec<&str> = src.lines().collect();
                let mut text = String::with_capacity(10_000_000);
                for i in 0..100_000 {
                    // 1 行 100 バイト（改行込み）= 10 万行でちょうど 10 MB
                    let base: String = pool[i % pool.len()].chars().take(80).collect();
                    let mut line = base;
                    line.push_str(" //");
                    let mut cut = line.len().min(99);
                    while !line.is_char_boundary(cut) {
                        cut -= 1;
                    }
                    line.truncate(cut);
                    while line.len() < 99 {
                        line.push('~');
                    }
                    text.push_str(&line);
                    text.push('\n');
                }
                let dst = dir.join("large.rs");
                std::fs::write(&dst, &text).unwrap();
                dst
            }
        };
        let bytes = std::fs::metadata(&path).unwrap().len();
        let _warm = highlighter();
        let rss0 = rss_kb();

        let t = Instant::now();
        let (mut preview, raw) = load_fast(&path, PreviewMode::Code);
        eprintln!(
            "[perf] load_fast（UI）: {:?} / {} バイト / truncated={:?}",
            t.elapsed(),
            bytes,
            preview.truncated
        );
        let raw = raw.unwrap();
        let t = Instant::now();
        let lines = highlight_text(&path, &raw);
        eprintln!(
            "[perf] highlight_text（background）: {:?} / {} 行",
            t.elapsed(),
            lines.len()
        );
        preview.content = PreviewContent::Code(lines);
        let rss_view = rss_kb();

        let refused = EditState::open(&preview).err();
        eprintln!("[perf] EditState::open の判定: {refused:?}");
        let t = Instant::now();
        let mut edit = EditState::open(&preview).unwrap();
        let open_buffer = t.elapsed();
        let t = Instant::now();
        apply_editor_text(&mut preview, &mut edit);
        eprintln!(
            "[perf] 編集開始（UI）: TextBuffer::open {open_buffer:?} + 初回 apply_editor_text {:?}（塗り待ち={}）",
            t.elapsed(),
            edit.highlight_pending()
        );
        // background の全文の塗り（TAKO_1660_SYNC_SEED=1 なら上で UI スレッドが塗っている）
        if let Some(request) = edit.take_seed_request() {
            let t = Instant::now();
            let seed = seed_editor_highlight(request);
            let seeded = t.elapsed();
            let t = Instant::now();
            adopt_editor_seed(&mut preview, &mut edit, seed);
            eprintln!(
                "[perf] 全文の塗り（background）{seeded:?} + 取り込み（UI）{:?}",
                t.elapsed()
            );
        }
        let rss_edit = rss_kb();

        // 描画 1 回ぶんの O(行数) の下ごしらえ（preview_render の Code 枝と同じ処理）。
        // #1660 から表示行の版が同じフレームは使い回すので、これを払うのは本文が変わった
        // フレームだけ（行頭は編集バッファの索引を写す）
        let frame = |preview: &PreviewState, edit: &EditState| {
            let PreviewContent::Code(lines) = &preview.content else {
                unreachable!()
            };
            let texts: Vec<String> = lines
                .iter()
                .map(|line| line.iter().map(|s| s.text.as_str()).collect::<String>())
                .collect();
            let starts = edit.buffer.line_starts().to_vec();
            let layouts: Vec<Option<Arc<()>>> = vec![None; lines.len()];
            std::hint::black_box((texts, starts, layouts));
        };
        let mut frames = Vec::new();
        for _ in 0..20 {
            let t = Instant::now();
            frame(&preview, &edit);
            frames.push(t.elapsed());
        }
        stats("描画の下ごしらえ（全行から作り直すとき）", frames);

        let total_lines = edit.buffer.line_count();
        for (label, line) in [
            ("先頭", 10usize),
            ("中央", total_lines / 2),
            ("末尾", total_lines.saturating_sub(10)),
        ] {
            let at = edit.buffer.offset_for_line_byte_col(line, 4);
            edit.buffer.set_cursor(at, false);
            let mut keys = Vec::new();
            let mut sel = Vec::new();
            let mut utf16 = Vec::new();
            let mut visible = Vec::new();
            let mut spliced = Vec::new();
            let PreviewContent::Code(lines) = &preview.content else {
                unreachable!()
            };
            let mut shown = Some((
                code_line_texts(None, preview.content_rev, None, lines).0,
                preview.content_rev,
            ));
            for _ in 0..200 {
                let t = Instant::now();
                edit.buffer.insert("x");
                apply_editor_text(&mut preview, &mut edit);
                keys.push(t.elapsed());
                // 描画の下ごしらえ（打鍵 1 回 = 差し替えを写す経路 + 行頭の写し）
                let t = Instant::now();
                let PreviewContent::Code(lines) = &preview.content else {
                    unreachable!()
                };
                let (texts, reuse) = code_line_texts(
                    shown.take(),
                    preview.content_rev,
                    edit.line_splice.as_ref(),
                    lines,
                );
                assert_eq!(reuse, LineTextsReuse::Spliced);
                std::hint::black_box(edit.buffer.line_starts().to_vec());
                shown = Some((texts, preview.content_rev));
                spliced.push(t.elapsed());
                // 選択の往復（sync_editor_selection_from_preview / from_editor）
                let t = Instant::now();
                let head = edit.buffer.cursor();
                let (l, c) = edit.buffer.line_byte_col(head);
                let back = edit.buffer.offset_for_line_byte_col(l, c);
                std::hint::black_box(edit.buffer.line_byte_col(back));
                sel.push(t.elapsed());
                // IME の selected_text_range / text_for_range（UTF-16 換算）
                let t = Instant::now();
                let units = crate::byte_to_utf16_offset(edit.buffer.text(), head);
                std::hint::black_box(crate::utf16_to_byte_offset(edit.buffer.text(), units));
                utf16.push(t.elapsed());
                // 表示中の 40 行がそれぞれカーソル行かを問う（render_preview_code_line）
                let t = Instant::now();
                for _ in 0..40 {
                    std::hint::black_box(edit.buffer.line_byte_col(edit.buffer.cursor()));
                }
                visible.push(t.elapsed());
            }
            stats(
                &format!("{label}: 1 打鍵（insert + apply_editor_text）"),
                keys,
            );
            stats(
                &format!("{label}: 1 打鍵ぶんの描画の下ごしらえ（差し替えを写す）"),
                spliced,
            );
            stats(&format!("{label}: 選択の往復（行・桁 ⇄ バイト）"), sel);
            stats(&format!("{label}: IME の UTF-16 換算（往復）"), utf16);
            stats(&format!("{label}: 表示中 40 行のカーソル行判定"), visible);
            let mut enters = Vec::new();
            for _ in 0..20 {
                let t = Instant::now();
                edit.buffer.newline();
                apply_editor_text(&mut preview, &mut edit);
                enters.push(t.elapsed());
            }
            stats(&format!("{label}: Enter（行数が変わる）"), enters);
            let t = Instant::now();
            let dirty = edit.dirty();
            eprintln!("[perf] {label}: dirty() {:?}（{dirty}）", t.elapsed());
        }
        // 最悪の打鍵: 先頭でブロックコメントを開く（状態が末尾まで収束しない）
        edit.buffer.set_cursor(0, false);
        let t = Instant::now();
        edit.buffer.insert("/*");
        apply_editor_text(&mut preview, &mut edit);
        eprintln!(
            "[perf] 最悪の打鍵（先頭で /* を開く）: {:?}（UI で塗った行 {} / 塗り待ち={}）",
            t.elapsed(),
            edit.highlight.relit(),
            edit.highlight_pending()
        );
        if let Some(request) = edit.take_seed_request() {
            let seed = seed_editor_highlight(request);
            let t = Instant::now();
            adopt_editor_seed(&mut preview, &mut edit, seed);
            eprintln!("[perf] 最悪の打鍵の後の取り込み（UI）: {:?}", t.elapsed());
        }
        edit.buffer.set_cursor(0, false);
        edit.buffer.delete_forward();
        edit.buffer.delete_forward();
        apply_editor_text(&mut preview, &mut edit);
        while let Some(request) = edit.take_seed_request() {
            adopt_editor_seed(&mut preview, &mut edit, seed_editor_highlight(request));
        }
        let rss_keys = rss_kb();
        eprintln!(
            "[perf] undo: 深さ {} / 履歴 {} バイト",
            edit.buffer.undo_depth(),
            edit.buffer.undo_history_bytes()
        );
        let mut undos = Vec::new();
        while edit.buffer.can_undo() {
            let t = Instant::now();
            edit.buffer.undo();
            let undone = t.elapsed();
            apply_editor_text(&mut preview, &mut edit);
            let took = t.elapsed();
            if took > Duration::from_millis(10) {
                eprintln!(
                    "[perf] 遅い undo: {took:?}（undo 本体 {undone:?} / UI で塗った行 {} / 塗り待ち={} / 深さ残り {}）",
                    edit.highlight.relit(),
                    edit.highlight_pending(),
                    edit.buffer.undo_depth()
                );
            }
            undos.push(took);
        }
        stats("undo 1 回（+ apply_editor_text）", undos);
        let original = std::fs::read(&path).unwrap();
        assert_eq!(
            edit.buffer.text().as_bytes(),
            original.as_slice(),
            "undo で元に戻る"
        );
        edit.buffer.insert("y");
        let t = Instant::now();
        edit.buffer.save().unwrap();
        eprintln!("[perf] 保存: {:?}", t.elapsed());
        eprintln!(
            "[perf] RSS: 起動 {} KB → 表示 {} KB（+{}）→ 編集開始 {} KB（+{}）→ 打鍵後 {} KB（+{}）",
            rss0,
            rss_view,
            rss_view.saturating_sub(rss0),
            rss_edit,
            rss_edit.saturating_sub(rss_view),
            rss_keys,
            rss_keys.saturating_sub(rss_edit)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn markdown判定はパス拡張子から() {
        assert!(is_markdown_path(Path::new("/a/README.md")));
        assert!(is_markdown_path(Path::new("/a/B.Markdown")));
        assert!(!is_markdown_path(Path::new("/a/main.rs")));
    }

    #[test]
    fn 画像フォーマット判定() {
        assert_eq!(
            image_format_from_path(Path::new("/a/icon.png")),
            Some(ImageFileFormat::Png)
        );
        assert_eq!(
            image_format_from_path(Path::new("/a/photo.JPG")),
            Some(ImageFileFormat::Jpeg)
        );
        assert_eq!(
            image_format_from_path(Path::new("/a/anim.gif")),
            Some(ImageFileFormat::Gif)
        );
        assert_eq!(
            image_format_from_path(Path::new("/a/modern.webp")),
            Some(ImageFileFormat::WebP)
        );
        assert_eq!(
            image_format_from_path(Path::new("/a/vector.svg")),
            Some(ImageFileFormat::Svg)
        );
        assert_eq!(image_format_from_path(Path::new("/a/main.rs")), None);
    }

    #[test]
    fn pdf判定() {
        assert!(is_pdf_path(Path::new("/a/doc.pdf")));
        assert!(is_pdf_path(Path::new("/a/DOC.PDF")));
        assert!(!is_pdf_path(Path::new("/a/main.rs")));
    }

    #[test]
    fn pdfラスタキーはretina表示幅を実ピクセルへ変換する() {
        let key = PdfRasterKey::for_view(2.0, 1.0, 930.0);
        assert_eq!(key.logical_width_bucket, 960);
        assert_eq!(key.target_pixel_width(), 1920);

        let zoomed = PdfRasterKey::for_view(2.0, 1.5, 930.0);
        assert_eq!(zoomed.target_pixel_width(), 2880);
        assert_ne!(key, zoomed);
    }

    #[test]
    fn pdfラスタキーは連続リサイズを64px単位へ量子化する() {
        let a = PdfRasterKey::for_view(2.0, 1.0, 901.0);
        let b = PdfRasterKey::for_view(2.0, 1.0, 950.0);
        let c = PdfRasterKey::for_view(2.0, 1.0, 970.0);
        assert_eq!(a, b);
        assert_ne!(b, c);
    }

    #[test]
    fn 動画ファイル判定() {
        assert!(is_video_path(Path::new("/a/clip.mp4")));
        assert!(is_video_path(Path::new("/a/CLIP.MP4")));
        assert!(is_video_path(Path::new("/a/v.webm")));
        assert!(is_video_path(Path::new("/a/v.mov")));
        assert!(is_video_path(Path::new("/a/v.avi")));
        assert!(is_video_path(Path::new("/a/v.mkv")));
        assert!(!is_video_path(Path::new("/a/main.rs")));
        assert!(!is_video_path(Path::new("/a/photo.png")));
    }

    #[test]
    fn 不在動画ファイルはエラー() {
        let state = load(Path::new("/tmp/no-such-video.mp4"), PreviewMode::Video);
        assert_eq!(state.mode, PreviewMode::Video);
        assert!(matches!(&state.content, PreviewContent::Error(_)));
    }

    #[test]
    fn 存在する動画ファイルはvideoモードになる() {
        let dir = std::env::temp_dir().join(format!("tako-preview-video-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // ダミーファイル（ffmpeg は動かないが file_size は取れる）
        let path = dir.join("test.mp4");
        std::fs::write(&path, b"dummy-video-content").unwrap();
        let state = load(&path, PreviewMode::Video);
        assert_eq!(state.mode, PreviewMode::Video);
        match &state.content {
            PreviewContent::Video(data) => {
                assert_eq!(data.file_size, 19);
                // ffmpeg/ffprobe が無い環境ではサムネイル空・メタ情報 None
                // （テスト環境に ffmpeg がある場合はダミーなのでやはり空/None）
            }
            other => panic!("Video になる: {:?}", other),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 画像ファイルの読み込み() {
        let dir = std::env::temp_dir().join(format!("tako-preview-img-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // 最小の有効な PNG（1x1 透明ピクセル）
        let png_bytes: Vec<u8> = vec![
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, // PNG signature
            0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52, // IHDR
            0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, // 1x1
            0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4, 0x89, // RGBA
            0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, // IDAT
            0x78, 0x9C, 0x62, 0x00, 0x00, 0x00, 0x02, 0x00, 0x01, 0xE5, // data
            0x27, 0xDE, 0xFC, // checksum
            0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, // IEND
            0xAE, 0x42, 0x60, 0x82,
        ];
        let path = dir.join("test.png");
        std::fs::write(&path, &png_bytes).unwrap();
        let state = load(&path, PreviewMode::Image);
        assert_eq!(state.mode, PreviewMode::Image);
        match &state.content {
            PreviewContent::Image(data) => {
                assert_eq!(data.format, ImageFileFormat::Png);
                assert_eq!(data.bytes, png_bytes);
            }
            other => panic!("Image になる: {:?}", other),
        }
        // 不在ファイルはエラー
        let state = load(&dir.join("no-such.png"), PreviewMode::Image);
        assert!(matches!(&state.content, PreviewContent::Error(_)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// テスト用 PDF を組み立てる。`contents` の 1 要素が 1 ページのコンテンツストリームで、
    /// 各ページから Helvetica を `/F1` で参照できる。
    ///
    /// #521 以前は macOS のシステム PDF を探して無ければ skip していたが、
    /// それだと「レンダラが動く」ことを CI でも Windows でも確かめられない
    fn build_test_pdf(contents: &[&str]) -> Vec<u8> {
        let n = contents.len();
        // 番号割り当て: 1=Catalog / 2=Pages / 3..=2+n=Page / 3+n..=2+2n=Contents / 3+2n=Font
        let font_num = 3 + 2 * n;
        let mut objects: Vec<Vec<u8>> = Vec::new();
        objects.push(b"<< /Type /Catalog /Pages 2 0 R >>".to_vec());
        let kids: String = (0..n).map(|i| format!("{} 0 R ", 3 + i)).collect();
        objects.push(
            format!("<< /Type /Pages /Kids [{}] /Count {n} >>", kids.trim_end()).into_bytes(),
        );
        for i in 0..n {
            objects.push(
                format!(
                    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents {} 0 R \
                     /Resources << /Font << /F1 {font_num} 0 R >> >> >>",
                    3 + n + i
                )
                .into_bytes(),
            );
        }
        for content in contents {
            objects.push(
                format!(
                    "<< /Length {} >>\nstream\n{content}\nendstream",
                    content.len()
                )
                .into_bytes(),
            );
        }
        objects.push(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec());

        let mut pdf = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::with_capacity(objects.len());
        for (i, body) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            pdf.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
            pdf.extend_from_slice(body);
            pdf.extend_from_slice(b"\nendobj\n");
        }
        let xref_at = pdf.len();
        let size = objects.len() + 1;
        pdf.extend_from_slice(format!("xref\n0 {size}\n0000000000 65535 f \n").as_bytes());
        for offset in &offsets {
            pdf.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
        }
        pdf.extend_from_slice(
            format!("trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{xref_at}\n%%EOF\n")
                .as_bytes(),
        );
        pdf
    }

    /// 手放しの単体（#2009）: 表示中のページと前後だけ PNG を残し、手放したページは
    /// 並びに残る。描画に失敗した空ページは手放したことにならず、並びからも外れる
    #[test]
    fn pdfは手放したページを並びに残して元データを返す() {
        let mut data = PdfData {
            pages: vec![
                vec![1; 10],
                vec![2; 20],
                Vec::new(),
                vec![4; 40],
                vec![5; 50],
            ],
            total_pages: 5,
            text_layers: vec![Vec::new(); 5],
            page_sizes: vec![[612.0, 792.0]; 5],
            raster_key: PdfRasterKey::for_view(2.0, 1.0, 612.0),
            pixel_sizes: vec![[100, 100]; 5],
            links: Arc::new(PdfLinks::default()),
            released: Vec::new(),
        };
        assert_eq!(data.source_bytes(), 120);
        assert!(!data.has_released_pages());
        // 描画に失敗した空ページ（2）は手放していない = 並びから外れる（#168 からの扱い）
        assert!(!data.page_in_layout(2));

        let freed = data.release_pages_outside(tako_core::preview_cache::pdf_pages_to_keep(3, 5));
        assert_eq!(freed, 10 + 20, "表示中（3）と前後（2・4）以外の PNG を返す");
        assert!(data.has_released_pages());
        assert_eq!(data.source_bytes(), 90);
        for i in [0, 1] {
            assert!(data.page_released(i));
            assert!(data.pages[i].is_empty());
            assert!(data.page_in_layout(i), "手放したページ {i} は並びに残る");
        }
        for i in [3, 4] {
            assert!(!data.page_released(i));
            assert!(data.page_in_layout(i));
        }
        assert!(
            !data.page_released(2) && !data.page_in_layout(2),
            "失敗した空ページは手放しの印を付けない"
        );
        // もう一度手放しても返すものは無い（冪等）
        assert_eq!(data.release_pages_outside(3..5), 0);
    }

    /// 一意な置き場（#1666。並行する別の cargo test と名前を取り合わない）へ PDF を書き、
    /// 置き場ごと返す。置き場はスコープを抜けると（panic でも）消える
    fn write_test_pdf(
        tag: &str,
        file: &str,
        contents: &[&str],
    ) -> (tako_core::test_residue::ScratchDir, PathBuf) {
        let dir = tako_core::test_residue::ScratchDir::new(&format!("pdf-{tag}"));
        let path = dir.join(file);
        std::fs::write(&path, build_test_pdf(contents)).unwrap();
        (dir, path)
    }

    /// PDF レンダラを持つ環境（macOS / Windows）でだけ意味のある検査。
    /// それ以外では「理由つきエラーになる」ことだけを確かめる
    fn skip_unless_rasterizable() -> bool {
        if crate::platform::pdf::capabilities().rasterize {
            return false;
        }
        eprintln!("[skip] この環境には PDF レンダラが無い");
        true
    }

    #[test]
    fn pdfのページレンダリング() {
        if skip_unless_rasterizable() {
            return;
        }
        let (_dir, pdf_path) = write_test_pdf(
            "render",
            "render.pdf",
            &[
                "BT /F1 24 Tf 72 700 Td (Page One) Tj ET 0.2 0.4 0.8 rg 72 400 200 100 re f",
                "BT /F1 24 Tf 72 700 Td (Page Two) Tj ET 0.8 0.2 0.2 rg 72 400 200 100 re f",
                "BT /F1 24 Tf 72 700 Td (Page Three) Tj ET",
            ],
        );

        let state = load(&pdf_path, PreviewMode::Pdf);
        match &state.content {
            PreviewContent::Pdf(data) => {
                assert_eq!(data.total_pages, 3, "全ページを数える");
                assert_eq!(data.pages.len(), 3, "全ページをラスタライズする");
                for (i, page) in data.pages.iter().enumerate() {
                    assert!(!page.is_empty(), "{i} ページ目が空でない");
                    // 切り出し安全: page は PNG のバイト列（Vec<u8>）
                    assert_eq!(&page[..4], &[0x89, 0x50, 0x4E, 0x47], "{i} ページ目が PNG");
                }
                // MediaBox は 612x792 pt。px @96DPI のまま入っていれば 816x1056 になる
                for size in &data.page_sizes {
                    assert!(
                        (size[0] - 612.0).abs() < 0.5 && (size[1] - 792.0).abs() < 0.5,
                        "page_sizes は PDF 座標系（pt）: got {size:?}"
                    );
                }
                // pixel_sizes は raster_key の目標幅と一致し、縦はアスペクト比どおり
                let expected_w = data.raster_key.target_pixel_width();
                for pixels in &data.pixel_sizes {
                    assert_eq!(pixels[0], expected_w, "目標ピクセル幅どおり");
                    let expected_h = (792.0 * f64::from(expected_w) / 612.0).ceil() as u32;
                    assert!(
                        pixels[1].abs_diff(expected_h) <= 1,
                        "縦はアスペクト比どおり: got {pixels:?}, want ~{expected_h}"
                    );
                }
            }
            other => panic!("Pdf になる: {other:?}"),
        }
    }

    /// ズームを上げると実ラスタライズ解像度が上がる（ぼやけた拡大にならない）
    #[test]
    fn pdfのズームでラスタライズ解像度が上がる() {
        if skip_unless_rasterizable() {
            return;
        }
        let (_dir, pdf_path) =
            write_test_pdf("zoom", "zoom.pdf", &["BT /F1 24 Tf 72 700 Td (Zoom) Tj ET"]);

        let low = rasterize_pdf(&pdf_path, PdfRasterKey::for_view(1.0, 1.0, 612.0)).unwrap();
        let high = rasterize_pdf(&pdf_path, PdfRasterKey::for_view(1.0, 3.0, 612.0)).unwrap();
        assert!(
            high.pixel_sizes[0][0] > low.pixel_sizes[0][0] * 2,
            "3 倍ズームで横解像度が伸びる: {} -> {}",
            low.pixel_sizes[0][0],
            high.pixel_sizes[0][0]
        );
        assert!(
            high.pages[0].len() > low.pages[0].len(),
            "高解像度側の PNG が大きい"
        );
        // 論理サイズ（pt）はズームに依らない
        assert_eq!(low.page_sizes[0], high.page_sizes[0]);
    }

    /// 壊れた PDF・0 ページ PDF はパニックせず理由つきの Error になる
    #[test]
    fn 壊れたpdfと0ページpdfはエラーになる() {
        let dir = tako_core::test_residue::ScratchDir::new("pdf-broken");

        let broken = dir.join("broken.pdf");
        std::fs::write(&broken, b"%PDF-1.4\nthis is not a valid pdf body").unwrap();
        assert!(
            matches!(
                load(&broken, PreviewMode::Pdf).content,
                PreviewContent::Error(_)
            ),
            "壊れた PDF はエラー"
        );

        let zero_pages = dir.join("zero.pdf");
        std::fs::write(&zero_pages, build_test_pdf(&[])).unwrap();
        assert!(
            matches!(
                load(&zero_pages, PreviewMode::Pdf).content,
                PreviewContent::Error(_)
            ),
            "0 ページ PDF はエラー"
        );

        let missing = dir.join("no-such.pdf");
        assert!(
            matches!(
                load(&missing, PreviewMode::Pdf).content,
                PreviewContent::Error(_)
            ),
            "不在ファイルはエラー"
        );
    }

    /// テキストレイヤ・目次・リンクは取れないプラットフォームがある（#693）。
    /// 取れない側でも Err ではなく空が返り、描画側が正常系として扱えること
    #[test]
    fn 取れない付加情報は空で返る() {
        let caps = crate::platform::pdf::capabilities();
        let (_dir, pdf_path) = write_test_pdf(
            "caps",
            "caps.pdf",
            &["BT /F1 14 Tf 72 700 Td (Hello) Tj ET"],
        );
        if !caps.text_layer {
            let layers = crate::platform::pdf::extract_text_layers(&pdf_path, 1).unwrap();
            assert!(layers.iter().all(|page| page.is_empty()));
        }
        if !caps.outline {
            assert!(crate::platform::pdf::extract_outline(&pdf_path, 1)
                .unwrap()
                .is_empty());
        }
        if !caps.links {
            assert!(crate::platform::pdf::extract_links(&pdf_path, 1)
                .unwrap()
                .is_empty());
        }
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn pdfテキストレイヤ抽出() {
        // 手動構築 PDF（英語テキストのみ）で extract_text_layers が動くか。
        // T* に使う leading は TL で明示する
        let (_dir, pdf_path) = write_test_pdf(
            "text",
            "test_text.pdf",
            &["BT /F1 14 Tf 14 TL 72 700 Td (Hello World) Tj T* (Second Line) Tj ET"],
        );

        let layers = crate::platform::pdf::extract_text_layers(&pdf_path, 1)
            .expect("PDFKit のテキスト抽出は成功する");
        assert_eq!(layers.len(), 1, "1 ページ分");
        let page = &layers[0];
        assert!(page.len() >= 2, "2 行のテキストがある: {page:?}");
        let all_text: String = page
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            all_text.contains("Hello World"),
            "Hello World を含む: got {all_text:?}"
        );
        assert!(all_text.contains("Second Line"));
        // 全行の bbox と各文字矩形が非ゼロで、表示座標への変換元として使えること
        assert!(
            page.iter().all(|line| line.bbox[2] > 0.0
                && line.bbox[3] > 0.0
                && line.char_boxes.len() == line.text.chars().count()
                && line
                    .char_boxes
                    .iter()
                    .all(|char_box| char_box.bbox[2] > 0.0 && char_box.bbox[3] > 0.0)),
            "全行・全文字の bbox の幅・高さが正: {page:?}"
        );
        assert!(
            page[0]
                .char_boxes
                .iter()
                .zip(&page[1].char_boxes)
                .any(|(first, second)| first.bbox[1] != second.bbox[1]),
            "2 行の文字矩形は異なる y 座標を持つ"
        );
    }

    #[test]
    fn pdfテキストなしでもクラッシュしない() {
        if skip_unless_rasterizable() {
            return;
        }
        // テキストレイヤのない PDF（灰色矩形のみ）
        let (_dir, pdf_path) = write_test_pdf(
            "notext",
            "notext.pdf",
            &["q 0.8 0.8 0.8 rg 100 600 200 100 re f Q"],
        );

        // クラッシュせずに読めること
        let state = load(&pdf_path, PreviewMode::Pdf);
        match &state.content {
            PreviewContent::Pdf(data) => {
                assert_eq!(data.total_pages, 1);
                // テキストレイヤは空（またはテキストなし）
                let text_count: usize = data.text_layers.iter().map(|p| p.len()).sum();
                assert_eq!(text_count, 0, "テキストなし PDF ではテキスト行がゼロ");
            }
            other => panic!("Pdf になる: {other:?}"),
        }
    }

    fn 色数(lines: &[Line]) -> usize {
        lines
            .iter()
            .flat_map(|line| line.iter())
            .filter_map(|span| span.color)
            .map(|color| (color.r, color.g, color.b))
            .collect::<std::collections::HashSet<_>>()
            .len()
    }

    #[test]
    fn 読み取りと編集で標準言語セットのシンタックスハイライトを使う() {
        // 置き場は一意（#1666。固定名だと並行する別の cargo test の後始末に fixture を消される）
        let scratchpad = tako_core::test_residue::ScratchDir::new("editor-highlight-1666");
        let fixtures = [
            ("sample.rs", "fn main() { let answer = 42; }\n"),
            (
                "sample.py",
                "def greet(name):\n    return f\"Hello {name}\"\n",
            ),
            (
                "sample.cpp",
                "#include <iostream>\nint main() { return 0; }\n",
            ),
            // #1949: Arduino のスケッチ（C++ として塗る）
            (
                "sample.ino",
                "void setup() {\n  pinMode(LED_BUILTIN, OUTPUT);\n}\n",
            ),
            ("sample.js", "const answer = () => 42;\n"),
            ("sample.ts", "const answer: number = 42;\n"),
            (
                "sample.sh",
                "#!/bin/sh\nfor value in one two; do echo \"$value\"; done\n",
            ),
        ];

        for (name, source) in fixtures {
            let path = scratchpad.join(name);
            std::fs::write(&path, source).unwrap();

            let mut preview = load(&path, PreviewMode::Code);
            let read_colors = match &preview.content {
                PreviewContent::Code(lines) => 色数(lines),
                other => panic!("{name} の読み取り表示は Code になる: {other:?}"),
            };
            assert!(read_colors > 1, "{name} の読み取り表示に複数の構文色が付く");

            let mut edit = EditState::open(&preview).expect("編集を開始できる");
            apply_editor_text(&mut preview, &mut edit);
            let edit_colors = match &preview.content {
                PreviewContent::Code(lines) => 色数(lines),
                other => panic!("{name} の編集表示は Code になる: {other:?}"),
            };
            assert!(edit_colors > 1, "{name} の編集表示に複数の構文色が付く");
            assert_eq!(
                edit_colors, read_colors,
                "読み取りと編集で同じ構文判定を使う"
            );
        }
    }
    // --- #1648: 編集中の再ハイライトを差分化する ----------------------------

    /// 同じテキストを全文で塗り直した結果（差分の正解）
    fn 全文の行(path: &Path, text: &str) -> Vec<Line> {
        highlighter().highlight(path, text)
    }

    fn 表示行(preview: &PreviewState) -> &[Line] {
        match &preview.content {
            PreviewContent::Code(lines) => lines,
            other => panic!("編集中の表示は Code になる: {other:?}"),
        }
    }

    fn 検証用ディレクトリ(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "tako-1648-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&dir).expect("一時ディレクトリを作れる");
        dir
    }

    /// 編集セッションを開いて 1 度塗った状態にする
    fn 編集を開く(dir: &Path, name: &str, source: &str) -> (PreviewState, EditState) {
        let path = dir.join(name);
        std::fs::write(&path, source).unwrap();
        let mut preview = load(&path, PreviewMode::Code);
        let mut edit = EditState::open(&preview).expect("テキストなら編集セッションを開ける");
        apply_editor_text(&mut preview, &mut edit);
        (preview, edit)
    }

    /// 打鍵のたびに「差分で塗った結果」と「全文で塗り直した結果」を突き合わせる
    fn 打鍵して照合(
        preview: &mut PreviewState,
        edit: &mut EditState,
        ラベル: &str,
        操作: impl FnOnce(&mut TextBuffer),
    ) {
        操作(&mut edit.buffer);
        apply_editor_text(preview, edit);
        let 期待 = 全文の行(&preview.path, edit.buffer.text());
        assert_eq!(
            表示行(preview),
            期待.as_slice(),
            "{ラベル}: 差分ハイライトの結果が全文ハイライトと一致する"
        );
    }

    /// 中央の行の行末オフセット（行をまたぐ編集を作りやすくするための目印）
    fn 中央の行末(text: &str) -> usize {
        let 行頭: Vec<usize> = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
        let 中央 = 行頭[行頭.len() / 2];
        text[中央..]
            .find('\n')
            .map_or(text.len(), |offset| 中央 + offset)
    }

    /// #1648 受け入れ条件 2: 見た目（塗り分け）が 1 トークンも変わらない。
    /// 差分で塗った `Vec<Line>` が、同じテキストを全文で塗った `Vec<Line>` と完全一致すること
    #[test]
    fn 差分ハイライトの結果は全文ハイライトとバイト一致する() {
        let dir = 検証用ディレクトリ("parity");
        let 素材 = [
            (
                "sample.rs",
                "//! 見出し\nuse std::fmt;\n\n/// 説明\nfn main() {\n    let answer = 42;\n    println!(\"{answer}\");\n}\n",
            ),
            (
                "sample.py",
                "import sys\n\n\ndef greet(name):\n    \"\"\"docstring\"\"\"\n    return f\"Hello {name}\"\n\n\nprint(greet(sys.argv[1]))\n",
            ),
            (
                "sample.md",
                "# 見出し\n\n本文と `コード`。\n\n```rust\nfn main() {}\n```\n\n- 箇条書き\n- 2 つ目\n",
            ),
        ];

        for (name, source) in 素材 {
            let (mut preview, mut edit) = 編集を開く(&dir, name, source);
            assert_eq!(
                表示行(&preview),
                全文の行(&preview.path, source).as_slice(),
                "{name}: 編集を開いた直後（全文）も読み取りと同じ結果になる"
            );

            打鍵して照合(
                &mut preview,
                &mut edit,
                &format!("{name} 中央の行末へ 1 文字"),
                |b| {
                    let at = 中央の行末(b.text());
                    b.set_cursor(at, false);
                    b.insert("x");
                },
            );
            打鍵して照合(
                &mut preview,
                &mut edit,
                &format!("{name} 改行を入れる"),
                |b| {
                    let at = 中央の行末(b.text());
                    b.set_cursor(at, false);
                    b.newline();
                },
            );
            打鍵して照合(
                &mut preview,
                &mut edit,
                &format!("{name} BS で 1 文字消す"),
                |b| {
                    let at = 中央の行末(b.text());
                    b.set_cursor(at, false);
                    b.delete_backward();
                },
            );
            打鍵して照合(
                &mut preview,
                &mut edit,
                &format!("{name} 先頭へ挿入"),
                |b| {
                    b.set_cursor(0, false);
                    b.insert("// 先頭\n");
                },
            );
            打鍵して照合(
                &mut preview,
                &mut edit,
                &format!("{name} 末尾へ追記"),
                |b| {
                    let at = b.text().len();
                    b.set_cursor(at, false);
                    b.insert("// 末尾\n");
                },
            );
            // 状態が末尾まで収束しない編集（原理的な最悪ケース。全文と同じコストになるが結果は正しい）
            打鍵して照合(
                &mut preview,
                &mut edit,
                &format!("{name} ブロックコメントを開く"),
                |b| {
                    b.set_cursor(0, false);
                    b.insert("/*\n");
                },
            );
            打鍵して照合(
                &mut preview,
                &mut edit,
                &format!("{name} 複数行を貼り付け"),
                |b| {
                    let at = 中央の行末(b.text());
                    b.set_cursor(at, false);
                    b.insert("\nlet a = 1;\nlet b = 2;\nlet c = 3;");
                },
            );
            打鍵して照合(
                &mut preview,
                &mut edit,
                &format!("{name} 行をまるごと消す"),
                |b| {
                    let text = b.text().to_string();
                    let 行頭: Vec<usize> = std::iter::once(0)
                        .chain(text.match_indices('\n').map(|(i, _)| i + 1))
                        .collect();
                    let 消す先頭 = 行頭[行頭.len() / 2];
                    let 消す末尾 = text[消す先頭..]
                        .find('\n')
                        .map_or(text.len(), |offset| 消す先頭 + offset + 1);
                    b.replace_range(消す先頭..消す末尾, "");
                },
            );
            打鍵して照合(
                &mut preview,
                &mut edit,
                &format!("{name} 全選択して差し替え"),
                |b| {
                    b.select_all();
                    b.insert("fn replaced() -> u8 { 7 }\n");
                },
            );
            打鍵して照合(
                &mut preview,
                &mut edit,
                &format!("{name} 空にする"),
                |b| {
                    b.select_all();
                    b.delete_backward();
                },
            );
            打鍵して照合(
                &mut preview,
                &mut edit,
                &format!("{name} 空から書き戻す"),
                |b| {
                    b.insert(source);
                },
            );
        }

        std::fs::remove_dir_all(&dir).ok();
    }

    /// #1648: 表示行だけが外から差し替わる経路（Markdown ⇄ Code の切替は `PreviewState` を
    /// 入れ替えるが `EditState` は残す）で、前回の編集を取りこぼしたまま差分を重ねないこと。
    /// **行数が偶然揃う**ので、行数の照合だけでは防げない
    #[test]
    fn 表示行が外から差し替わったら差分をあきらめて塗り直す() {
        let dir = 検証用ディレクトリ("swap");
        // 再開地点が複数できる長さにする（HIGHLIGHT_STRIDE 行に満たないと停止判定が
        // 働かず毎回全行を塗るので、取りこぼしそのものが起きない）
        let source: String = (0..40)
            .map(|i| format!("- 箇条書き {i} alpha。\n"))
            .collect();
        let source = source.as_str();
        let (mut preview, mut edit) = 編集を開く(&dir, "swap.md", source);

        // **中央の行**を 1 文字だけ編集する（行数は変わらない = 行数の照合はすり抜ける）。
        // あとで別の行を打つので、この行の編集が表示から落ちたら気づける
        let 中央 = 中央の行末(edit.buffer.text());
        edit.buffer.set_cursor(中央, false);
        edit.buffer.insert("x");
        apply_editor_text(&mut preview, &mut edit);
        let 編集後 = edit.buffer.text().to_string();

        // 表示だけをファイルから読み直したものへ差し替える（切替から戻ってきた形）
        preview = load(&preview.path, PreviewMode::Code);
        assert_eq!(
            表示行(&preview).len(),
            source.lines().count(),
            "差し替えた表示はファイルの行数（編集後と同じ行数）になる"
        );

        // ここから**別の行**（先頭）へ 1 文字足す。差分だけを重ねる実装は、
        // 差し替えで消えた中央の行の編集を取りこぼしたまま先頭行だけ塗り直す
        edit.buffer.set_cursor(0, false);
        edit.buffer.insert("y");
        apply_editor_text(&mut preview, &mut edit);
        assert_ne!(edit.buffer.text(), 編集後, "2 文字目まで入っている");
        assert_eq!(
            表示行(&preview),
            全文の行(&preview.path, edit.buffer.text()).as_slice(),
            "表示が外から差し替わっても、次の打鍵でバッファ全体と一致する表示に戻る"
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    /// #1648 受け入れ条件 1 / 番犬: 1 打鍵の再ハイライトが「変わった行 + 収束までの後続行」
    /// だけになる。**全文を毎回渡す形へ戻すとこの値が行数そのものになって落ちる**
    #[test]
    fn 一打鍵の再ハイライトは変わった行の周辺だけを走る() {
        let dir = 検証用ディレクトリ("scope");
        let source: String = (0..5_000)
            .map(|i| format!("let value{i} = {i};\n"))
            .collect();
        let (mut preview, mut edit) = 編集を開く(&dir, "large.rs", &source);
        assert_eq!(
            edit.highlight.relit(),
            5_000,
            "編集を開いた直後は全文を塗る（ここだけは 5,000 行走る）"
        );

        let 上限 = 2 * HIGHLIGHT_STRIDE;
        for 回 in 0..5 {
            let at = 中央の行末(edit.buffer.text());
            edit.buffer.set_cursor(at, false);
            edit.buffer.insert("x");
            apply_editor_text(&mut preview, &mut edit);
            assert!(
                edit.highlight.relit() <= 上限,
                "{回} 打鍵目の再ハイライトは {上限} 行以内（実際 {} 行 / 全 5,000 行）",
                edit.highlight.relit()
            );
        }

        // 4 ケース目のバイト一致（5,000 行）もここで見る
        assert_eq!(
            表示行(&preview),
            全文の行(&preview.path, edit.buffer.text()).as_slice(),
            "5,000 行でも差分ハイライトが全文ハイライトと一致する"
        );

        // 行が増減しても再開地点の行番号がずれない（次の打鍵も絞られたままになる）
        let at = 中央の行末(edit.buffer.text());
        edit.buffer.set_cursor(at, false);
        edit.buffer.newline();
        apply_editor_text(&mut preview, &mut edit);
        assert!(
            edit.highlight.relit() <= 上限,
            "改行を挟んだ後も {上限} 行以内（実際 {} 行）",
            edit.highlight.relit()
        );
        assert_eq!(
            表示行(&preview),
            全文の行(&preview.path, edit.buffer.text()).as_slice(),
            "改行後も全文ハイライトと一致する"
        );
        assert_eq!(表示行(&preview).len(), 5_001, "行数は改行した分だけ増える");
        // 再開地点が編集のたびに増え続けない（境界で密になるだけで、間隔は保たれる）
        let 再開地点 = edit.highlight.checkpoints();
        let 上限の地点数 = 5_001 / HIGHLIGHT_STRIDE + 8;
        assert!(
            再開地点 <= 上限の地点数,
            "再開地点は {上限の地点数} 個以内（実際 {再開地点} 個 / 5,001 行）"
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    // --- #973: 自動保存の対象を状態から導く ---------------------------------

    /// 実ファイルから編集セッションを作る（`EditState::open` は実 `TextBuffer` を要求する）
    fn edit_session(dir: &Path, name: &str) -> EditState {
        let path = dir.join(name);
        std::fs::write(&path, "alpha bravo charlie\n").unwrap();
        let state = load(&path, PreviewMode::Code);
        EditState::open(&state).expect("テキストなら編集セッションを開ける")
    }

    fn autosave_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "tako-autosave-973-{}-{tag}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// #1659: 外部変更の競合中は自動保存を止め、知らせるのは新しく分かったときだけ
    #[test]
    fn 競合中は自動保存の対象にせず同じ競合は1回だけ知らせる() {
        let dir = autosave_dir("conflict-1659");
        let pending = std::collections::HashSet::new();
        let mut edit = edit_session(&dir, "conflict.txt");
        edit.buffer.set_text("mine\n".into());
        assert_eq!(autosave_due([(&1u64, &edit)], &pending), vec![1]);

        // 検知した 1 回だけ知らせる（自動保存の失敗・監視・手動保存の失敗のどれでも同じ口）
        assert!(edit.note_conflict(tako_core::DiskState::Changed));
        for _ in 0..10 {
            assert!(!edit.note_conflict(tako_core::DiskState::Changed));
        }
        assert_eq!(edit.conflict.map(|c| c.notices), Some(1));
        assert_eq!(edit.save_status, Some(SaveStatus::Conflict));
        assert!(
            autosave_due([(&1u64, &edit)], &pending).is_empty(),
            "競合中は自動保存の対象にしない（500ms ごとの競合を出し続けない）"
        );

        // 状態が変わった（書き換わった → 消された）ら、それは新しい事実なのでもう 1 回
        assert!(edit.note_conflict(tako_core::DiskState::Deleted));
        assert_eq!(edit.conflict.map(|c| c.notices), Some(2));

        // 解けたら（上書き・読み直し）自動保存の対象へ戻り、次の競合はまた 1 回目から
        assert!(edit.clear_conflict());
        assert!(!edit.clear_conflict(), "解けた後に解いても何も起きない");
        assert_eq!(edit.save_status, None);
        assert_eq!(autosave_due([(&1u64, &edit)], &pending), vec![1]);
        assert!(edit.note_conflict(tako_core::DiskState::Changed));
        assert_eq!(edit.conflict.map(|c| c.notices), Some(1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #1833: 読み直しを undo で戻したら、自動保存 ON なら止めて競合として 1 回知らせる。
    /// 監視が「基準と同じ」を見ても解かず、読み直しをやり直す / 保存すると解ける
    #[test]
    fn issue1833_読み直しを戻すと自動保存を止めて知らせる() {
        let dir = autosave_dir("reload-undo-1833");
        let pending = std::collections::HashSet::new();
        let mut edit = edit_session(&dir, "reload.txt");
        let path = edit.buffer.path().to_path_buf();
        edit.buffer.set_text("mine\n".into());
        std::fs::write(&path, "external\n").unwrap();
        edit.buffer.reload_from_disk().unwrap();
        assert!(!edit.hold_autosave_if_reload_undone(), "戻していない");

        // undo 1 回 = 読み直しを戻す。自動保存の対象から外れ、競合として 1 回だけ知らせる
        assert!(edit.buffer.undo());
        assert!(edit.dirty());
        assert!(
            autosave_due([(&1u64, &edit)], &pending).is_empty(),
            "戻した本文を自動保存で書くと外部変更を黙って上書きする"
        );
        assert!(edit.hold_autosave_if_reload_undone());
        assert_eq!(
            edit.conflict,
            Some(DiskConflict {
                state: tako_core::DiskState::Changed,
                notices: 1,
                remote: false,
            })
        );
        // undo をもう 1 回（読み直しの前の編集まで戻る）でも知らせ直さない・止まったまま
        assert!(edit.buffer.undo());
        assert!(!edit.hold_autosave_if_reload_undone());
        assert_eq!(edit.conflict.map(|c| c.notices), Some(1));
        // 監視が「基準と同じ」を見ても帯は消さない（本文は外部変更より前の版のまま）
        assert_eq!(
            edit.buffer.observe_disk(Some(b"external\n")),
            tako_core::DiskState::Unchanged
        );
        assert!(!edit.clear_conflict());
        assert!(edit.conflict.is_some());

        // redo 2 回で読み直しをやり直すと印が外れ、解ける
        assert!(edit.buffer.redo());
        assert!(edit.buffer.redo());
        assert!(!edit.buffer.reload_undone());
        assert!(!edit.dirty());
        assert!(edit.clear_conflict());

        // 戻して明示の保存（上書き）をすると印が外れ、自動保存の対象へ戻る
        assert!(edit.buffer.undo());
        assert!(edit.hold_autosave_if_reload_undone());
        edit.buffer.save_overwrite().unwrap();
        assert!(edit.clear_conflict());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "mine\n");
        edit.buffer.set_text("more\n".into());
        assert_eq!(autosave_due([(&1u64, &edit)], &pending), vec![1]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #1833: 自動保存 OFF なら読み直しを戻しても何もしない（明示の保存は従来どおり通る）。
    /// 読み直しを含まない undo では自動保存は止まらない
    #[test]
    fn issue1833_自動保存offと読み直しの無いundoでは止めない() {
        let dir = autosave_dir("reload-undo-off-1833");
        let pending = std::collections::HashSet::new();
        let mut edit = edit_session(&dir, "off.txt");
        let path = edit.buffer.path().to_path_buf();
        edit.autosave = false;
        edit.buffer.set_text("mine\n".into());
        std::fs::write(&path, "external\n").unwrap();
        edit.buffer.reload_from_disk().unwrap();
        assert!(edit.buffer.undo());
        assert!(!edit.hold_autosave_if_reload_undone());
        assert!(edit.conflict.is_none());
        edit.buffer.save().unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "mine\n");

        // 外部変更の無い普通の undo
        let mut plain = edit_session(&dir, "plain.txt");
        plain.buffer.set_text("one\n".into());
        plain.buffer.set_text("two\n".into());
        assert!(plain.buffer.undo());
        assert!(!plain.hold_autosave_if_reload_undone());
        assert_eq!(autosave_due([(&1u64, &plain)], &pending), vec![1]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #1833: リモートの競合はローカルと同じ口（帯・回数・自動保存の停止）で、ローカルの写しの
    /// 保存・監視（`clear_conflict`）では解けず、書き戻しが通ったときだけ解ける
    #[test]
    fn issue1833_リモートの競合は書き戻しが通るまで解けない() {
        let dir = autosave_dir("remote-1833");
        let pending = std::collections::HashSet::new();
        let mut edit = edit_session(&dir, "remote.txt");
        edit.buffer.set_text("mine\n".into());
        assert!(edit.note_remote_conflict());
        assert!(!edit.note_remote_conflict(), "同じ競合は 1 回だけ知らせる");
        assert_eq!(
            edit.conflict,
            Some(DiskConflict {
                state: tako_core::DiskState::Changed,
                notices: 1,
                remote: true,
            })
        );
        assert_eq!(edit.save_status, Some(SaveStatus::Conflict));
        assert!(
            autosave_due([(&1u64, &edit)], &pending).is_empty(),
            "競合中は自動保存の対象にしない"
        );
        assert!(!edit.clear_conflict(), "写しの保存・監視では解けない");
        assert!(edit.conflict.is_some());
        assert!(edit.clear_remote_conflict());
        assert!(edit.conflict.is_none());
        assert_eq!(edit.save_status, None);
        assert!(!edit.clear_remote_conflict());
        // ローカルの競合は書き戻しの成功では解かない
        assert!(edit.note_conflict(tako_core::DiskState::Changed));
        assert!(!edit.clear_remote_conflict());
        assert!(edit.clear_conflict());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #1659: 保存・読み直しの失敗を競合と読むのは型だけ（文面の部分一致で判定しない）
    #[test]
    fn 競合と読む失敗は外部変更と削除だけ() {
        use tako_core::TextEditError;
        assert_eq!(
            EditState::conflict_state_of(&TextEditError::ExternalChanged),
            Some(tako_core::DiskState::Changed)
        );
        assert_eq!(
            EditState::conflict_state_of(&TextEditError::ExternalDeleted),
            Some(tako_core::DiskState::Deleted)
        );
        assert_eq!(
            EditState::conflict_state_of(&TextEditError::InvalidUtf8),
            None
        );
        assert_eq!(
            EditState::conflict_state_of(&TextEditError::Write(std::io::Error::other("x"))),
            None
        );
    }

    #[test]
    fn 自動保存はautosaveと編集中とdirtyが揃ったときだけ対象になる() {
        let dir = autosave_dir("gate");
        let pending = std::collections::HashSet::new();

        // 開いただけ = まだ dirty でない（`EditState::open` の既定は autosave: true）
        let clean = edit_session(&dir, "clean.txt");
        assert!(clean.autosave, "既定は自動保存 ON");
        assert!(
            autosave_due([(&1u64, &clean)], &pending).is_empty(),
            "dirty でない"
        );

        // 編集した = 対象
        let mut dirty = edit_session(&dir, "dirty.txt");
        dirty.buffer.set_text("changed".into());
        assert_eq!(autosave_due([(&1u64, &dirty)], &pending), vec![1]);

        // 自動保存 OFF（#966 のリモート既定もこの形）= 対象外
        let mut off = dirty.clone();
        off.autosave = false;
        assert!(
            autosave_due([(&1u64, &off)], &pending).is_empty(),
            "autosave OFF"
        );

        // 編集モードを抜けたセッション（未保存バッファは保持される）= 対象外
        let mut viewing = dirty.clone();
        viewing.editing = false;
        assert!(
            autosave_due([(&1u64, &viewing)], &pending).is_empty(),
            "編集中でない"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 保留中のペインは重ねて対象にしない() {
        // #195 のデバウンス: 保留に入れた瞬間から 500ms 後に一度だけ保存する。
        // 保留中の追加編集でタイマーを増やすと 1 編集ごとに保存が走ってしまう
        let dir = autosave_dir("debounce");
        let mut edit = edit_session(&dir, "a.txt");
        edit.buffer.set_text("changed".into());
        let pending: std::collections::HashSet<u64> = [7u64].into_iter().collect();
        assert!(autosave_due([(&7u64, &edit)], &pending).is_empty());
        assert_eq!(autosave_due([(&8u64, &edit)], &pending), vec![8]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 複数ペインのうち条件を満たすものだけを返す() {
        // 「誰が編集したか」ではなく状態から導くので、CLI が汚したペインと
        // GUI が汚したペインを区別しない（#973 の構造的な直し方）
        let dir = autosave_dir("multi");
        let mut a = edit_session(&dir, "a.txt");
        a.buffer.set_text("A".into());
        let b = edit_session(&dir, "b.txt"); // dirty でない
        let mut c = edit_session(&dir, "c.txt");
        c.buffer.set_text("C".into());
        c.autosave = false;
        let mut d = edit_session(&dir, "d.txt");
        d.buffer.set_text("D".into());

        let pending = std::collections::HashSet::new();
        let mut due = autosave_due(
            [(&1u64, &a), (&2u64, &b), (&3u64, &c), (&4u64, &d)],
            &pending,
        );
        due.sort();
        assert_eq!(due, vec![1, 4]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    // --- #1661: Markdown の編集を抜けたら描画へ戻す ---------------------------

    /// 目次の (レベル, タイトル) の並び
    fn outline_heads(outline: &PreviewOutline) -> Vec<(u8, String)> {
        outline
            .items
            .iter()
            .map(|item| (item.level, item.title.clone()))
            .collect()
    }

    /// 編集中の目次は描画の目次と**同じ並び・同じタイトル**になる（k 番目どうしが同じ見出し）。
    /// 編集を抜けたときの「見ていた節」の対応づけと、CLI / MCP の項目番号がこれに乗っている
    #[test]
    fn markdown_outlines_agree() {
        let cases = [
            MARKDOWN_SHOWCASE.to_string(),
            // setext・引用とリストの中の見出し・空の見出し・装飾とコードと HTML 入りの見出し
            "Setext\n===\n\nSub\n---\n\n> # 引用の中\n\n- ## リストの中\n\n#\n\n## *強調* と `code` と <b>html</b> と [link](http://x)\n".to_string(),
            // フェンスの中の `#` は見出しではない
            "# A\n\n```sh\n# comment\n```\n\n## B\n".to_string(),
            // BOM（#1202）と CRLF
            "\u{feff}# 先頭\r\n\r\n## 次\r\n".to_string(),
            // 複数行の setext（改行は空白 1 つになる）
            "one\ntwo\n===\n".to_string(),
        ];
        for text in &cases {
            let (_, rendered) = markdown_document(text);
            let source = markdown_source_outline(text);
            assert_eq!(
                outline_heads(&source),
                outline_heads(&rendered),
                "描画の目次と編集中の目次が食い違う: {text:?}"
            );
            assert!(source
                .items
                .iter()
                .all(|item| matches!(item.target, PreviewOutlineTarget::SourceLine { .. })));
        }
        // 確かめた並びが空振りでないこと（showcase は見出しを全レベル含む）
        assert!(markdown_source_outline(MARKDOWN_SHOWCASE).len() >= 6);
    }

    /// 編集中の目次は見出しの原文の行（1 始まり）を指す。CRLF・BOM でも行はずれない
    #[test]
    fn 編集中の目次は見出しの原文の行を指す() {
        let lines = |text: &str| -> Vec<usize> {
            markdown_source_outline(text)
                .items
                .iter()
                .map(|item| match item.target {
                    PreviewOutlineTarget::SourceLine { line } => line,
                    other => panic!("原文の行ではない: {other:?}"),
                })
                .collect()
        };
        let doc = "# A\n\ntext\n\n## B\n```\n# not\n```\nSetext\n===\n";
        assert_eq!(lines(doc), vec![1, 5, 9]);
        assert_eq!(lines(&doc.replace('\n', "\r\n")), vec![1, 5, 9]);
        assert_eq!(lines(&format!("\u{feff}{doc}")), vec![1, 5, 9]);
        assert!(lines("本文だけ\n").is_empty());
    }

    /// 描き直しは**本文**から組む（ディスクの中身ではない = 未保存の見出しも目次に出る）
    #[test]
    fn 本文から組んだmarkdownの目次は本文の見出しになる() {
        let dir = tako_core::test_residue::ScratchDir::new("md-resume-1661");
        let path = dir.join("note.md");
        std::fs::write(&path, "# Disk\n").unwrap();
        let state = markdown_from_text(&path, "# Buffer\n\n## Sub\n");
        assert_eq!(state.mode, PreviewMode::Markdown);
        assert!(matches!(state.content, PreviewContent::Markdown(_)));
        assert_eq!(
            outline_heads(&state.outline),
            vec![(1, "Buffer".to_string()), (2, "Sub".to_string())]
        );
        assert_eq!(state.truncated, None);
        assert!(
            state.file_stamp.is_some(),
            "ライブリロードの比較に使うスタンプを持つ"
        );
    }

    /// 上限（#1660）を越えた本文はファイルから読むときと同じ判定で切り詰める
    #[test]
    fn 本文から組むときも上限で切り詰める() {
        let text: String = (0..MAX_LINES + 5).map(|i| format!("line {i}\n")).collect();
        let (cut, truncated) = limit_text(&text);
        assert_eq!(
            truncated,
            Some(tako_core::preview_limit::Truncation::Lines {
                lines: MAX_LINES + 5
            })
        );
        assert_eq!(cut.lines().count(), MAX_LINES);
        let (same, none) = limit_text("# small\n");
        assert_eq!((same.as_ref(), none), ("# small\n", None));
    }

    /// 描画から開いたセッションは抜けたら描画へ戻る。エディタの行が要るのは編集中と検索欄だけ
    #[test]
    fn 描画から開いた編集セッションの表示の判定() {
        let dir = tako_core::test_residue::ScratchDir::new("md-resume-1661");
        let md = dir.join("note.md");
        std::fs::write(&md, "# T\n").unwrap();
        let mut edit = EditState::open(&load(&md, PreviewMode::Markdown)).unwrap();
        assert_eq!(edit.resume_mode, PreviewMode::Markdown);
        assert!(edit.resumes_rendered());
        assert!(edit.shows_editor_lines(), "編集中はエディタの行");
        assert!(edit.offers_source_outline(), "編集中の md は目次を出す");
        edit.editing = false;
        assert!(!edit.shows_editor_lines(), "抜けたら描画");
        assert!(!edit.offers_source_outline(), "抜けたら描画の目次へ戻る");
        edit.search_visible = true;
        assert!(edit.shows_editor_lines(), "検索欄はエディタの行の上に描く");

        // コード表示から開いたら今までどおり（抜けてもエディタの行のまま）
        let code = load(&md, PreviewMode::Code);
        let mut edit = EditState::open(&code).unwrap();
        edit.editing = false;
        assert!(!edit.resumes_rendered());
        assert!(edit.shows_editor_lines());
        // md ではないファイルは編集中でも目次を出さない
        let rs = dir.join("main.rs");
        std::fs::write(&rs, "fn main() {}\n").unwrap();
        let edit = EditState::open(&load(&rs, PreviewMode::Code)).unwrap();
        assert!(!edit.offers_source_outline());
    }

    /// 検索欄を閉じたら描画へ戻すのは、閲覧中に描画から開いたセッションだけ（#1873）
    #[test]
    fn 検索欄を閉じたら描画へ戻すセッションの判定() {
        let dir = tako_core::test_residue::ScratchDir::new("md-find-1873");
        let md = dir.join("note.md");
        std::fs::write(&md, "# T\n\nneedle\n").unwrap();
        // 閲覧中の ⌘F（`editing = false` で開く）
        let mut edit = EditState::open(&load(&md, PreviewMode::Markdown)).unwrap();
        edit.editing = false;
        edit.search_visible = true;
        assert!(edit.shows_editor_lines(), "開いているあいだはエディタの行");
        assert!(edit.search_close_resumes_rendered(), "閉じたら描画へ");
        // 編集中に開いた検索は、閉じても編集を保つ（描画へ戻すのは編集を抜ける口）
        edit.editing = true;
        assert!(!edit.search_close_resumes_rendered());
        // コード表示から開いた md・コードのファイルは今までどおり
        let mut code = EditState::open(&load(&md, PreviewMode::Code)).unwrap();
        code.editing = false;
        assert!(!code.search_close_resumes_rendered());
        let rs = dir.join("main.rs");
        std::fs::write(&rs, "fn needle() {}\n").unwrap();
        let mut rs = EditState::open(&load(&rs, PreviewMode::Code)).unwrap();
        rs.editing = false;
        assert!(!rs.search_close_resumes_rendered());
    }

    // --- #1701: 検索で飛んだあとの選択の写し -------------------------------------

    /// 編集セッション 1 つと、それの選択の写しを 1 ペイン分だけ並べる
    /// （`TakoApp` の `preview_edits` / `preview_selections` と同じ形）
    fn search_scene(
        edit: EditState,
    ) -> (
        std::collections::HashMap<u64, EditState>,
        std::collections::HashMap<u64, crate::PreviewSelection>,
    ) {
        let mut selections = std::collections::HashMap::new();
        sync_selection_copy(&mut selections, 1, &edit);
        (std::collections::HashMap::from([(1, edit)]), selections)
    }

    fn copy_of(selections: &std::collections::HashMap<u64, crate::PreviewSelection>) -> Sel {
        selections.get(&1).map(|s| (s.anchor, s.head))
    }

    type Sel = Option<((usize, usize), (usize, usize))>;

    /// CLI / MCP の `PreviewSearch`（検索欄は開かない）で飛んだあと、選択の写しがヒットへ揃う。
    /// 修正前（A/B の旧腕 `TAKO_1701_LEGACY=1`）は写しが前の選択のまま残り、ここが落ちる
    #[test]
    fn issue1701_検索で飛んだあとの選択の写しはヒットと一致する() {
        let dir = tako_core::test_residue::ScratchDir::new("search-selection-1701");
        let path = dir.join("a.rs");
        std::fs::write(&path, "alpha beta\ngamma delta\nfoo bar foo\n").unwrap();
        let mut edit = EditState::open(&load(&path, PreviewMode::Code)).unwrap();
        // 1 行目の "alpha beta" を選んだ状態（写しも揃っている = ハイライトが出ている）
        edit.buffer.set_selection(0, 10);
        let (mut edits, mut selections) = search_scene(edit);
        assert_eq!(copy_of(&selections), Some(((0, 0), (0, 10))));

        let jump = search_jump(
            &mut edits,
            &mut selections,
            1,
            Some("foo".into()),
            SearchOptions::DEFAULT,
            None,
        )
        .unwrap();
        assert_eq!((jump.query.as_str(), jump.total, jump.index), ("foo", 2, 1));
        let buffer = &edits[&1].buffer;
        assert_eq!(
            buffer.line_byte_col(buffer.cursor()),
            (2, 0),
            "最初のヒット"
        );
        assert_eq!(buffer.anchor(), None, "飛ぶと選択は外れる");
        assert_eq!(
            copy_of(&selections),
            Some(((2, 0), (2, 0))),
            "写しもヒットへ揃う（前の選択 = 1 行目のハイライトを残さない）"
        );
        // 打鍵は写しからバッファの選択を組み直す（`sync_editor_selection_from_preview`）ので、
        // 組み直した位置もヒットに一致する（= 次の打鍵が前の場所から始まらない）
        let head = selections[&1].head;
        assert_eq!(
            buffer.offset_for_line_byte_col(head.0, head.1),
            buffer.cursor()
        );

        // 次へ / 前へ（クエリ省略 = 今の検索の続き）も同じ口で揃う
        let jump = search_jump(
            &mut edits,
            &mut selections,
            1,
            None,
            SearchOptions::DEFAULT,
            Some("next"),
        )
        .unwrap();
        assert_eq!((jump.total, jump.index), (2, 2));
        assert_eq!(copy_of(&selections), Some(((2, 8), (2, 8))));
        let jump = search_jump(
            &mut edits,
            &mut selections,
            1,
            None,
            SearchOptions::DEFAULT,
            Some("prev"),
        )
        .unwrap();
        assert_eq!((jump.total, jump.index), (2, 1));
        assert_eq!(copy_of(&selections), Some(((2, 0), (2, 0))));
    }

    /// ヒットが無ければカーソルも写しも動かない（選択も残る）。プレビューでなければ断る
    #[test]
    fn issue1701_ヒットが無い検索は選択を動かさない() {
        let dir = tako_core::test_residue::ScratchDir::new("search-selection-1701");
        let path = dir.join("a.txt");
        std::fs::write(&path, "alpha beta\n").unwrap();
        let mut edit = EditState::open(&load(&path, PreviewMode::Code)).unwrap();
        edit.buffer.set_selection(6, 10);
        let (mut edits, mut selections) = search_scene(edit);
        let jump = search_jump(
            &mut edits,
            &mut selections,
            1,
            Some("zzz".into()),
            SearchOptions::DEFAULT,
            None,
        )
        .unwrap();
        assert_eq!((jump.total, jump.index), (0, 0));
        assert_eq!(
            (edits[&1].buffer.anchor(), edits[&1].buffer.cursor()),
            (Some(6), 10)
        );
        assert_eq!(copy_of(&selections), Some(((0, 6), (0, 10))));

        let missing = search_jump(
            &mut edits,
            &mut selections,
            2,
            Some("alpha".into()),
            SearchOptions::DEFAULT,
            None,
        );
        // 断りの文は組んだその場の表示言語（#2365）。言語のグローバルは他のテストが動かすので日英のどちらかで見る
        let refusal = tako_control::HostRefusal::NotPreviewPane;
        assert!(
            matches!(&missing, Err(m) if *m == refusal.text_in(tako_core::i18n::Lang::Ja)
                || *m == refusal.text_in(tako_core::i18n::Lang::En)),
            "{missing:?}"
        );
    }

    /// 閲覧中（編集していない）のコード表示でも写しは揃う。描画中の Markdown は
    /// 写しが描画の行・桁なので書き換えない（`restore_rendered_preview` と同じ線引き）
    #[test]
    fn issue1701_閲覧中のコードは揃え描画中のmarkdownは書き換えない() {
        let dir = tako_core::test_residue::ScratchDir::new("search-selection-1701");
        let rs = dir.join("main.rs");
        std::fs::write(&rs, "fn main() {}\nfn needle() {}\n").unwrap();
        let mut code = EditState::open(&load(&rs, PreviewMode::Code)).unwrap();
        code.editing = false;
        let (mut edits, mut selections) = search_scene(code);
        search_jump(
            &mut edits,
            &mut selections,
            1,
            Some("needle".into()),
            SearchOptions::DEFAULT,
            None,
        )
        .unwrap();
        assert_eq!(copy_of(&selections), Some(((1, 3), (1, 3))));

        let md = dir.join("note.md");
        std::fs::write(&md, "# T\n\nneedle\n").unwrap();
        let mut rendered = EditState::open(&load(&md, PreviewMode::Markdown)).unwrap();
        rendered.editing = false;
        assert!(!rendered.shows_editor_lines());
        let mut edits = std::collections::HashMap::from([(1, rendered)]);
        // 描画のブロックの行・桁で選んでいる（エディタの行・桁ではない）
        let mut selections = std::collections::HashMap::from([(
            1,
            crate::PreviewSelection {
                anchor: (0, 0),
                head: (0, 1),
            },
        )]);
        search_jump(
            &mut edits,
            &mut selections,
            1,
            Some("needle".into()),
            SearchOptions::DEFAULT,
            None,
        )
        .unwrap();
        assert_eq!(copy_of(&selections), Some(((0, 0), (0, 1))));
    }

    /// 編集中の目次は本文の版が同じあいだ作り直さない（打鍵ごとに全文を解かない）
    #[test]
    fn 編集中の目次は版が変わったときだけ作り直す() {
        let dir = tako_core::test_residue::ScratchDir::new("md-resume-1661");
        let md = dir.join("note.md");
        std::fs::write(&md, "# One\n").unwrap();
        let mut edit = EditState::open(&load(&md, PreviewMode::Markdown)).unwrap();
        let first = edit.source_outline();
        assert!(
            Arc::ptr_eq(&first, &edit.source_outline()),
            "同じ版なら使い回す"
        );
        assert!(Arc::ptr_eq(&first, &edit.source_outline_snapshot()));
        edit.buffer.set_text("# One\n\n## Two\n".into());
        let second = edit.source_outline();
        assert!(!Arc::ptr_eq(&first, &second));
        assert_eq!(second.len(), 2);
        // 版が進んだのに作り直していない写しは読まない（`&self` の口は作って返す）
        edit.buffer.set_text("# Only\n".into());
        assert_eq!(edit.source_outline_snapshot().len(), 1);
    }

    /// レイアウトへは編集中の表示（Code）ではなく、抜けたら戻るモードを書く
    #[test]
    fn レイアウトには抜けた先の表示モードを書く() {
        let dir = tako_core::test_residue::ScratchDir::new("md-resume-1661");
        let md = dir.join("note.md");
        std::fs::write(&md, "# T\n").unwrap();
        let mut shown = load(&md, PreviewMode::Markdown);
        let mut edit = EditState::open(&shown).unwrap();
        apply_editor_text(&mut shown, &mut edit);
        assert_eq!(shown.mode, PreviewMode::Code, "編集中の表示はエディタの行");
        assert_eq!(layout_mode(&shown, Some(&edit)), PreviewMode::Markdown);
        assert_eq!(layout_mode(&shown, None), PreviewMode::Code);
        let code = load(&md, PreviewMode::Code);
        let edit = EditState::open(&code).unwrap();
        assert_eq!(layout_mode(&code, Some(&edit)), PreviewMode::Code);
    }
}

/// 言語の同定を `tako_core::file_type` へ寄せる前後の全数一致（#1948）
#[cfg(test)]
mod file_type_parity_tests;

/// #1953 の検査用の本文（単体と visual-test `syntax-alias` で共用）
#[cfg(any(test, feature = "visual-test"))]
pub(crate) mod alias_samples_1953;

/// #1954 の検査用の本文（単体と visual-test `extra-syntax` で共用）
#[cfg(any(test, feature = "visual-test"))]
pub(crate) mod extra_samples_1954;

#[cfg(test)]
mod syntax_resolution_tests {
    use super::*;

    /// #1935: 塗る構文セットは入力の行数で選ぶ（境目以下は元の正規表現・超えたら前置き付き）。
    /// どちらで塗っても色は同じで、エディタは境目を跨いだら行状態を使わず全文から塗り直す
    #[test]
    fn 塗る構文セットは行数で選び境目の両側で色が同じ() {
        use crate::syntax_prefilter::Variant;
        let limit = crate::syntax_prefilter::plain_max_lines("TypeScript");
        let hl = SyntectHighlighter::new();
        let variant = |syntax: &str, lines: usize| hl.set_for(syntax, lines).1;
        assert_eq!(
            variant("TypeScript", limit),
            Variant::Plain,
            "境目ちょうどは元"
        );
        assert_eq!(
            variant("TypeScript", limit + 1),
            Variant::All,
            "境目を超えたら前置き付き"
        );
        assert_eq!(
            variant("CSS", limit + 1),
            Variant::Plain,
            "境目は構文ごと（CSS は 1,600 行）"
        );
        // TS を埋め込む Vue は TS だけ前置き付き（#1917 と同じ。中の CSS / JS のコンパイル費を足さない）
        assert_eq!(variant("Vue Component", limit + 1), Variant::TsOnly);
        assert_eq!(variant("Vue Component", limit), Variant::Plain);
        // 塗りの所要を debug でも小さく保つため、短い行を並べる
        let unit = "a = f(b, `c`); // d\n";
        let big = unit.repeat(limit + 1);
        let path = Path::new("sample.ts");
        let by_run = hl.highlight(path, &big);
        // 同じ本文を元の正規表現の構文セットで 1 行ずつ塗ったもの
        let theme = ThemeHighlighter::new(&hl.theme);
        let syntax = hl.syntaxes.find_syntax_by_name("TypeScript").unwrap();
        let mut state = hl.initial_state(syntax, &theme);
        let by_plain: Vec<Line> = syntect::util::LinesWithEndings::from(big.as_str())
            .map(|line| hl.step(&hl.syntaxes, &theme, &mut state, line))
            .collect();
        assert!(by_run == by_plain, "前置き付きで塗った色が元と違う");
        // エディタ: 境目以下で塗った行状態は、境目を跨いだら使わず全文から塗り直す
        let mut cache = HighlightCache::default();
        let mut lines = Vec::new();
        assert!(hl.refresh(path, &unit.repeat(limit), &mut cache, &mut lines, true));
        assert_eq!(cache.variant, Variant::Plain);
        assert!(hl.refresh(path, &big, &mut cache, &mut lines, true));
        assert_eq!(cache.variant, Variant::All);
        assert_eq!(cache.relit(), limit + 1, "全文から塗り直していない");
        assert!(lines == by_run, "境目を跨いだ後の塗りが全文の塗りと違う");
    }

    fn assert_syntax(filename: &str, expected: &str) {
        let hl = SyntectHighlighter::new();
        let path = std::path::Path::new(filename);
        let syn = hl.syntax_for_path(path, "");
        assert_eq!(
            syn.name, expected,
            "{filename} は {expected} に解決されるべき（実際: {}）",
            syn.name
        );
    }

    #[test]
    fn data_formats() {
        assert_syntax("Cargo.toml", "TOML");
        assert_syntax("Cargo.lock", "TOML");
        assert_syntax("pyproject.toml", "TOML");
        assert_syntax("test.yaml", "YAML");
        assert_syntax("test.yml", "YAML");
        assert_syntax("test.json", "JSON");
        assert_syntax("test.ini", "INI");
        assert_syntax(".env", "DotENV");
        assert_syntax("test.csv", "Separated Values");
        assert_syntax("test.xml", "XML");
    }

    #[test]
    fn systems_languages() {
        assert_syntax("test.rs", "Rust");
        assert_syntax("test.c", "C");
        assert_syntax("test.cpp", "C++");
        assert_syntax("test.go", "Go");
        assert_syntax("test.swift", "Swift");
        assert_syntax("test.kt", "Kotlin");
        assert_syntax("test.java", "Java");
    }

    /// #1949: Arduino のスケッチは C++ で塗る（大文字の拡張子でも）
    #[test]
    fn arduinoのスケッチはcppで塗る() {
        assert_syntax("sketch.ino", "C++");
        assert_syntax("Sketch.INO", "C++");
    }

    /// #1949: 寄せ先は A/B（`TAKO_1949_LEGACY=1`）で `.ino` だけが外れ、他の行は変わらない
    #[test]
    fn inoの寄せ先はabで外れる() {
        use tako_core::file_type::{by_extension, by_fence_token, by_file_name};
        let row = |ext: &str| by_extension(ext).unwrap_or_else(|| panic!("{ext} の行が無い"));
        // #1953 の A/B（第 3 引数）は `.ino` に効かない
        for legacy_1953 in [false, true] {
            assert_eq!(table_syntax(row("ino"), false, legacy_1953), Some("C++"));
            assert_eq!(table_syntax(row("ino"), true, legacy_1953), None);
        }
        for legacy in [false, true] {
            assert_eq!(table_syntax(row("jsx"), legacy, false), Some("JavaScript"));
            assert_eq!(table_syntax(row("mjs"), legacy, false), Some("JavaScript"));
            // two-face が知っている拡張子は表で名指さない
            assert_eq!(table_syntax(row("mts"), legacy, false), None);
            let just = by_file_name("Justfile").expect("Justfile の行");
            assert_eq!(table_syntax(just, legacy, false), Some("Makefile"));
        }
        for token in ["ino", "Arduino", "INO"] {
            let row = by_fence_token(token).expect("コードブロックの別名");
            assert_eq!(table_syntax(row, false, false), Some("C++"));
            assert_eq!(table_syntax(row, true, false), None);
        }
        // 構文セットが知っている名前は別名に置かない（`find_syntax_by_token` が当たる）
        assert!(by_fence_token("cpp").is_none());
    }

    /// #1948: 言語の同定の正本が名指す構文は、すべて構文セットに在る（綴りを違えると
    /// 黙って two-face 任せへ落ちるので、ここで落とす）。構文の数は #815 の常駐の前提
    #[test]
    fn 表が名指す構文は構文セットに在る() {
        let hl = SyntectHighlighter::new();
        let mut named = 0usize;
        for row in tako_core::file_type::TABLE {
            if let Some(name) = row.syntax {
                named += 1;
                assert!(
                    hl.syntaxes.find_syntax_by_name(name).is_some(),
                    "{}: 構文 {name} が構文セットに無い",
                    row.id
                );
            }
        }
        assert!(named >= 6, "表が名指す構文が縮退している: {named}");
        // 本文の手掛かりが名指す構文も（#1953）
        for name in tako_core::file_type::CONTENT_SYNTAXES {
            assert!(
                hl.syntaxes.find_syntax_by_name(name).is_some(),
                "本文の判定の構文 {name} が構文セットに無い"
            );
        }
        // two-face の 213 + two-face に無い構文（#1954 = PowerShell）
        assert_eq!(
            hl.syntaxes.syntaxes().len(),
            213 + crate::syntax_extra::NAMES.len(),
            "構文の数が変わった（#815 の常駐と #1948 の全数一致の前提）"
        );
    }

    /// #1953: 既存の構文への別名と `.m` / `.h` の本文の判定で塗る構文
    #[test]
    fn 別名と本文の判定で塗る構文() {
        use super::alias_samples_1953::*;
        let hl = SyntectHighlighter::new();
        let resolve =
            |path: &str, text: &str| hl.syntax_for_path(Path::new(path), text).name.clone();
        for (path, text, expected) in [
            ("geo.h", C_HEADER, "C++"),
            ("GEO.H", C_HEADER, "C++"),
            ("empty.h", "", "C++"),
            ("Counter.h", OBJC_HEADER, "Objective-C"),
            ("solve.m", MATLAB_SOURCE, "MATLAB"),
            ("SOLVE.M", MATLAB_SOURCE, "MATLAB"),
            ("Counter.m", OBJC_SOURCE, "Objective-C"),
            // 手掛かりが無ければ今のまま（two-face の Objective-C）
            (
                "plot.m",
                "x = linspace(0, 1, 10);\nplot(x, x.^2)\n",
                "Objective-C",
            ),
            ("empty.m", "", "Objective-C"),
            ("sketch.pde", PROCESSING_SKETCH, "Java"),
            ("settings.jsonc", JSONC_SETTINGS, "JSON"),
            ("renovate.json5", JSON5_CONFIG, "JavaScript"),
            // `.S` / `.s` は寄せない（x86_64 Assembly は ARM の `@` コメントを invalid にする = #1953）
            (
                "boot.S",
                "    .text\n_start:\n    mov r0, #1  @ ARM\n",
                "Plain Text",
            ),
            ("start.s", "    mov x0, #1  // ARM64\n", "Plain Text"),
            // `.hpp` 等の C++ の拡張子は two-face でも C++（変わらない）
            ("geo.hpp", OBJC_HEADER, "C++"),
        ] {
            assert_eq!(resolve(path, text), expected, "{path}");
        }
        // Markdown のコードブロックの別名
        for (token, expected) in [
            ("pde", "Java"),
            ("processing", "Java"),
            ("jsonc", "JSON"),
            ("json5", "JavaScript"),
        ] {
            assert_eq!(hl.syntax_for_token(token).name, expected, "```{token}");
        }
    }

    /// #1954: two-face に構文が無かった PowerShell の 3 つの拡張子が、足した構文で塗られる。
    /// 複数の構文色・ダークの面で消える字句が 0（`invalid` を地の色で描くテーマなので、
    /// 構文の取り違えはここで出る）・`file_type` も同じ行（`powershell`）
    #[test]
    fn powershellの3つの拡張子は足した構文で塗られる() {
        use super::extra_samples_1954::*;
        let hl = SyntectHighlighter::new();
        let dark = tako_core::theme::Theme::for_mode(tako_core::theme::ThemeMode::Dark);
        for (path, text, min_colors) in [
            ("pack.ps1", PS_SCRIPT, 6),
            ("Slug.psm1", PS_MODULE, 4),
            ("Slug.psd1", PS_MANIFEST, 3),
            ("Hasher.ps1", PS_CSHARP_HEREDOC, 4),
            ("PACK.PS1", PS_SCRIPT, 6),
        ] {
            let path = Path::new(path);
            assert_eq!(
                hl.syntax_for_path(path, text).name,
                "PowerShell",
                "{path:?}"
            );
            assert_eq!(
                tako_core::file_type::identify(path).map(|row| row.id),
                Some("powershell"),
                "{path:?}"
            );
            let (lines, name) = hl.highlight_named(path, text);
            assert_eq!(name, "PowerShell");
            assert_eq!(lines.len(), text.lines().count(), "{path:?}");
            let colors = lines
                .iter()
                .flatten()
                .filter_map(|span| span.color)
                .map(|c| (c.r, c.g, c.b))
                .collect::<std::collections::HashSet<_>>()
                .len();
            assert!(colors >= min_colors, "{path:?}: {colors} 色");
            let faint: Vec<&str> = lines
                .iter()
                .flatten()
                .filter(|span| !span.text.trim().is_empty())
                .filter(|span| {
                    span.color
                        .is_some_and(|c| c.contrast_ratio(dark.background) < 1.5)
                })
                .map(|span| span.text.as_str())
                .collect();
            assert!(faint.is_empty(), "{path:?}: ダークで消える字句 {faint:?}");
        }
        // ヒアドキュメントの中の C#（two-face の C# へ結んだ参照）と、`-match` の正規表現
        // （two-face の Regular Expression）が、それぞれの構文で塗られる（結べていない参照は
        // 塗る途中で panic する）
        let syntax = hl.syntaxes.find_syntax_by_name("PowerShell").unwrap();
        let mut parse = syntect::parsing::ParseState::new(syntax);
        let mut stack = syntect::parsing::ScopeStack::new();
        let mut seen = std::collections::BTreeSet::new();
        let text = format!("{PS_SCRIPT}{PS_CSHARP_HEREDOC}");
        for line in syntect::util::LinesWithEndings::from(&text) {
            for (_, op) in parse.parse_line(line, &hl.syntaxes).unwrap() {
                stack.apply(&op).unwrap();
                for scope in stack.as_slice() {
                    let scope = scope.build_string();
                    if scope.starts_with("source.cs") || scope.starts_with("source.regexp") {
                        seen.insert(scope);
                    }
                }
            }
        }
        assert!(seen.iter().any(|s| s.starts_with("source.cs")), "{seen:?}");
        assert!(
            seen.iter().any(|s| s.starts_with("source.regexp")),
            "{seen:?}"
        );
    }

    /// #1954 の境界: 空の `.ps1` と、1 行目が shebang の拡張子なしのスクリプト
    #[test]
    fn 空のps1とshebangのpwsh() {
        let hl = SyntectHighlighter::new();
        let (lines, name) = hl.highlight_named(Path::new("empty.ps1"), "");
        assert_eq!(name, "PowerShell");
        assert!(lines
            .iter()
            .flatten()
            .all(|span| span.text.trim().is_empty()));
        let script = "#!/usr/bin/env pwsh\nWrite-Host 'hi'\n";
        assert_eq!(
            hl.syntax_for_path(Path::new("deploy"), script).name,
            "PowerShell"
        );
    }

    /// #1953: A/B（`TAKO_1953_LEGACY=1`）は別名の行と本文の判定だけを外し、#1953 以前へ戻す
    #[test]
    fn 別名の寄せ先はabで外れる() {
        use super::alias_samples_1953::*;
        let named = |path: &str, text: &str, legacy: bool| {
            named_syntax(Path::new(path), text, false, legacy)
        };
        for (path, text, new) in [
            ("geo.h", C_HEADER, "C++"),
            ("Counter.h", OBJC_HEADER, "Objective-C"),
            ("solve.m", MATLAB_SOURCE, "MATLAB"),
            ("Counter.m", OBJC_SOURCE, "Objective-C"),
            ("sketch.pde", PROCESSING_SKETCH, "Java"),
            ("settings.jsonc", JSONC_SETTINGS, "JSON"),
            ("renovate.json5", JSON5_CONFIG, "JavaScript"),
        ] {
            assert_eq!(named(path, text, false), Some(new), "{path}");
            assert_eq!(named(path, text, true), None, "{path}: 旧は two-face 任せ");
        }
        // 旧（two-face 任せ）の行き先 = #1953 以前の色
        let hl = SyntectHighlighter::new();
        let two_face = |ext: &str| {
            hl.syntaxes
                .find_syntax_by_extension(ext)
                .map(|s| s.name.as_str())
        };
        assert_eq!(two_face("h"), Some("Objective-C"));
        assert_eq!(two_face("m"), Some("Objective-C"));
        for ext in ["pde", "json5", "jsonc", "s"] {
            assert_eq!(two_face(ext), None, "{ext}");
        }
        // ほかの行（#1949 の `.ino`・#1948 の `.jsx`）は #1953 の A/B で変わらない
        for (path, expected) in [("sketch.ino", "C++"), ("App.jsx", "JavaScript")] {
            assert_eq!(named(path, "", true), Some(expected), "{path}");
        }
        for token in ["pde", "jsonc", "json5"] {
            let row = tako_core::file_type::by_fence_token(token).expect("別名");
            assert!(table_syntax(row, false, false).is_some(), "```{token}");
            assert_eq!(table_syntax(row, false, true), None, "```{token}");
        }
    }

    /// #1953: JSON5 を JSON の構文で塗ると JSON5 にしか無い書き方が `invalid` になり、テーマが
    /// 地の色で描くのでダークで字が消える。JavaScript で塗った今は 1 字句も消えない
    #[test]
    fn json5の字がダークで消えない() {
        use super::alias_samples_1953::{JSON5_CONFIG, JSONC_SETTINGS};
        let hl = SyntectHighlighter::new();
        let dark = tako_core::theme::Theme::for_mode(tako_core::theme::ThemeMode::Dark);
        let faint = |lines: &[Line]| -> Vec<String> {
            lines
                .iter()
                .flatten()
                .filter(|span| !span.text.trim().is_empty())
                .filter(|span| {
                    span.color
                        .is_some_and(|c| c.contrast_ratio(dark.background) < 1.5)
                })
                .map(|span| span.text.clone())
                .collect()
        };
        let painted = hl.highlight(Path::new("renovate.json5"), JSON5_CONFIG);
        assert_eq!(faint(&painted), Vec::<String>::new());
        let colors: std::collections::HashSet<(u8, u8, u8)> = painted
            .iter()
            .flatten()
            .filter_map(|span| span.color)
            .map(|c| (c.r, c.g, c.b))
            .collect();
        assert!(colors.len() > 3, "JSON5 が複数の色で塗られる: {colors:?}");
        // JSON の構文（Issue の当初案）なら消える字句がある = JavaScript へ寄せた理由
        let json = hl.syntaxes.find_syntax_by_name("JSON").expect("JSON");
        let as_json = hl.run(json, JSON5_CONFIG);
        assert!(
            faint(&as_json).len() > 10,
            "JSON の構文で消える字句: {:?}",
            faint(&as_json)
        );
        // JSONC は JSON の構文で消える字句が無い（コメント・末尾カンマ）
        let jsonc = hl.highlight(Path::new("settings.jsonc"), JSONC_SETTINGS);
        assert_eq!(faint(&jsonc), Vec::<String>::new());
    }

    /// 検査用の一時 dir（`name` ごとに別）
    fn painted_fixture(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("tako-1948-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// #1948: 応答の `syntax` は、塗った時点の記録を先に見て、記録が無い間（開いた直後の平文）は
    /// 塗りと同じ解決をその場で引く。コード表示でなければ `None`
    #[test]
    fn 塗った構文名は記録を先に見て無ければ塗りと同じ解決を引く() {
        let dir = painted_fixture("painted");
        let sketch = dir.join("sketch.ino");
        std::fs::write(&sketch, "void setup() {}\n").unwrap();
        let script = dir.join("runme");
        std::fs::write(&script, "#!/usr/bin/env python3\nprint(1)\n").unwrap();
        // 開いた直後は平文で記録が無い → 塗りと同じ解決
        let (mut preview, raw) = load_fast(&sketch, PreviewMode::Code);
        assert_eq!(preview.syntax, None);
        assert_eq!(painted_syntax(&preview, None).as_deref(), Some("C++"));
        // 拡張子なしは表示行の 1 行目（shebang）で決まる = 塗りと同じ
        let (plain, _) = load_fast(&script, PreviewMode::Code);
        assert_eq!(painted_syntax(&plain, None).as_deref(), Some("Python"));
        // 塗りは構文名を添える。記録があればそれを返す（引き直さない = 違う名前を置くとそれが出る）
        let (lines, syntax) = highlight_text_with_syntax(&sketch, &raw.unwrap());
        assert_eq!(syntax, "C++");
        preview.content = PreviewContent::Code(lines);
        preview.syntax = Some("Recorded".into());
        assert_eq!(painted_syntax(&preview, None).as_deref(), Some("Recorded"));
        // コード表示でなければ None
        let rendered = markdown_from_text(&dir.join("doc.md"), "# 見出し\n");
        assert_eq!(painted_syntax(&rendered, None), None);
        let loading = PreviewState::loading(&sketch, PreviewMode::Code);
        assert_eq!(painted_syntax(&loading, None), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #1948: 編集の塗りが使った構文名が表示へ写る（1 行目を shebang にすると変わる）。
    /// ライブリロードの塗りも構文名を記録する
    #[test]
    fn 編集とリロードの塗りの構文名が表示へ写る() {
        let dir = painted_fixture("edit");
        let path = dir.join("runme");
        std::fs::write(&path, "echo hi\n").unwrap();
        let mut preview = load(&path, PreviewMode::Code);
        assert_eq!(preview.syntax.as_deref(), Some("Plain Text"));
        let mut edit = EditState::open(&preview).unwrap();
        apply_editor_text(&mut preview, &mut edit);
        assert_eq!(
            painted_syntax(&preview, Some(&edit)).as_deref(),
            Some("Plain Text")
        );
        edit.buffer
            .set_text("#!/usr/bin/env python3\nprint(1)\n".into());
        apply_editor_text(&mut preview, &mut edit);
        assert_eq!(preview.syntax.as_deref(), Some("Python"));
        assert_eq!(
            painted_syntax(&preview, Some(&edit)).as_deref(),
            Some("Python")
        );
        let sketch = dir.join("sketch.ino");
        let missing = load_for_reload(&sketch, PreviewMode::Code, None);
        assert_eq!(missing.state.syntax, None, "読めないファイルは塗らない");
        std::fs::write(&sketch, "void loop() {}\n").unwrap();
        let reloaded = load_for_reload(&sketch, PreviewMode::Code, None);
        assert_eq!(reloaded.state.syntax.as_deref(), Some("C++"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #1949: Markdown の ```ino / ```arduino が ```cpp と同じ塗りになる
    #[test]
    fn markdownのinoとarduinoのコードブロックはcppと同じに塗る() {
        let body = "void setup() {\n  pinMode(LED_BUILTIN, OUTPUT); // 出力\n}\n";
        let lines_of = |token: &str| {
            let blocks = markdown_blocks(&format!("```{token}\n{body}```\n"));
            blocks
                .into_iter()
                .find_map(|b| match b.kind {
                    MdBlockKind::CodeBlock { lines, .. } => Some(lines),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("```{token} のコードブロックが無い"))
        };
        let cpp = lines_of("cpp");
        let colors = cpp
            .iter()
            .flatten()
            .filter_map(|span| span.color)
            .map(|c| (c.r, c.g, c.b))
            .collect::<std::collections::HashSet<_>>();
        assert!(colors.len() > 1, "```cpp に複数の構文色が付く");
        for token in ["ino", "arduino"] {
            assert_eq!(lines_of(token), cpp, "```{token} は ```cpp と同じ塗り");
        }
    }

    #[test]
    fn web_languages() {
        assert_syntax("test.js", "JavaScript");
        assert_syntax("test.jsx", "JavaScript");
        assert_syntax("test.mjs", "JavaScript");
        assert_syntax("test.ts", "TypeScript");
        assert_syntax("test.tsx", "TypeScriptReact");
        assert_syntax("test.html", "HTML");
        assert_syntax("test.css", "CSS");
        assert_syntax("test.php", "PHP");
    }

    #[test]
    fn scripting_languages() {
        assert_syntax("test.py", "Python");
        assert_syntax("test.rb", "Ruby");
        assert_syntax("test.lua", "Lua");
        assert_syntax("test.sh", "Bourne Again Shell (bash)");
    }

    #[test]
    fn build_and_config_files() {
        assert_syntax("Dockerfile", "Dockerfile");
        assert_syntax("Makefile", "Makefile");
        assert_syntax("CMakeLists.txt", "CMake");
        assert_syntax("test.cmake", "CMake");
        assert_syntax(".gitignore", "Git Ignore");
        assert_syntax(".editorconfig", "INI");
        assert_syntax("test.sql", "SQL");
        assert_syntax("test.diff", "Diff");
        assert_syntax("test.md", "Markdown");
    }

    #[test]
    fn filename_based_fallbacks() {
        assert_syntax("Cargo.lock", "TOML");
        assert_syntax("Pipfile", "TOML");
        assert_syntax(".gitattributes", "Git Attributes");
        assert_syntax(".dockerignore", "Git Ignore");
        assert_syntax(".eslintrc", "JSON");
        assert_syntax("Justfile", "Makefile");
    }

    #[test]
    fn shebang_detection() {
        let hl = SyntectHighlighter::new();
        let path = std::path::Path::new("script");
        let syn = hl.syntax_for_path(path, "#!/bin/bash\necho hello");
        assert_ne!(syn.name, "Plain Text", "shebang で構文が特定される");
    }

    /// #815 で構文セットの寿命に手を入れたので、#320 の対応言語が縮退していないことを
    /// **登録済み拡張子の全数**で押さえる（軽い既定セットへ落とす案を採ると必ず落ちる）
    #[test]
    fn 登録済み拡張子は全数が構文へ解決する() {
        let hl = SyntectHighlighter::new();
        let mut checked = 0usize;
        let mut missing: Vec<String> = Vec::new();
        for syntax in hl.syntaxes.syntaxes() {
            for ext in &syntax.file_extensions {
                checked += 1;
                if hl.syntaxes.find_syntax_by_extension(ext).is_none() {
                    missing.push(ext.clone());
                }
            }
        }
        assert!(missing.is_empty(), "解決できない拡張子: {missing:?}");
        // two-face（bat 由来）の規模。syntect 同梱の既定セットは 75 構文 / 拡張子も
        // 半分以下なので、セットを差し替えたらこの下限で気づける
        assert!(
            hl.syntaxes.syntaxes().len() >= 200,
            "構文数が縮退している: {}",
            hl.syntaxes.syntaxes().len()
        );
        assert!(checked >= 550, "拡張子の登録数が縮退している: {checked}");
    }
}

/// Issue #815: 構文セットの寿命（使っている間だけ載せ、使い終われば手放す）。
///
/// グローバルは並列テストで他のテストと衝突するため、判定はローカルの
/// [`SyntaxCache`] に対して行う（同じ実装をグローバルが薄く包んでいる）。
#[cfg(test)]
mod syntax_lifetime_tests {
    use super::*;

    #[test]
    fn 解放判定はプレビューの有無と猶予で決まる() {
        // プレビューが 1 枚も無ければ猶予を待たない
        assert!(syntax_release_due(Duration::ZERO, false));
        // 開いている間は猶予まで保持する（編集の連続打鍵で毎回ロードし直さない）
        assert!(!syntax_release_due(Duration::ZERO, true));
        assert!(!syntax_release_due(
            SYNTAX_IDLE_GRACE - Duration::from_millis(1),
            true
        ));
        assert!(syntax_release_due(SYNTAX_IDLE_GRACE, true));
    }

    #[test]
    fn 借用中は保持を手放しても解放されない() {
        let mut cache = SyntaxCache::new();
        let now = Instant::now();
        let lease = cache.acquire(now);
        assert!(cache.resident(), "借りた直後は載っている");

        // プレビュー 0 枚 = 即時解放の条件でも、借用が生きている間は解放されない
        assert!(cache.release_idle(now, false), "保持は手放す");
        assert!(
            cache.resident(),
            "借用チケットが生きている間は構文セットが残る（background ハイライトの足元）"
        );

        // ハイライトは借用中ずっと成立する
        let lines = lease.highlight(Path::new("a.rs"), "fn main() {}\n");
        assert_eq!(lines.len(), 1);

        drop(lease);
        assert!(!cache.resident(), "最後の借用が落ちた時点で解放される");
    }

    #[test]
    fn 猶予内は載せたまま_猶予を過ぎたら手放す() {
        let mut cache = SyntaxCache::new();
        let now = Instant::now();
        drop(cache.acquire(now));
        assert!(cache.resident());

        // プレビューを開いたまま・猶予内 = 保持（再ハイライトが速い）
        assert!(!cache.release_idle(now + Duration::from_secs(1), true));
        assert!(cache.resident());

        // 猶予を過ぎたら開いたままでも手放す（借用は無いので即解放）
        assert!(cache.release_idle(now + SYNTAX_IDLE_GRACE, true));
        assert!(!cache.resident());
        // 2 回目は「もう手放している」ので false（tick が毎回仕事をしない）
        assert!(!cache.release_idle(now + SYNTAX_IDLE_GRACE, true));
    }

    #[test]
    fn 解放後に借り直しても同じ色が出る() {
        let mut cache = SyntaxCache::new();
        let now = Instant::now();
        let sample = "fn main() {\n    let x = 1; // コメント\n}\n";

        let before = cache.acquire(now).highlight(Path::new("sample.rs"), sample);
        assert!(cache.release_idle(now, false));
        assert!(!cache.resident(), "解放されている");

        let after = cache.acquire(now).highlight(Path::new("sample.rs"), sample);
        assert!(cache.resident(), "借り直しでロードし直される");
        assert_eq!(before, after, "再ロード後も色・区切りが一致する");
        // 色が実際に付いていること（両方とも素のテキストでは検査にならない）
        assert!(
            before.iter().flatten().any(|s| s.color.is_some()),
            "ハイライトの色が付いている"
        );
    }

    #[test]
    fn 借用が重なっても構文セットは1つ() {
        let mut cache = SyntaxCache::new();
        let now = Instant::now();
        let a = cache.acquire(now);
        let b = cache.acquire(now);
        assert!(
            Arc::ptr_eq(&a.0, &b.0),
            "同時に借りたチケットは同じ構文セットを指す（二重ロードしない）"
        );
        drop(a);
        assert!(cache.resident(), "1 枚残っていれば載ったまま");
        drop(b);
        assert!(cache.release_idle(now, false));
        assert!(!cache.resident());
    }

    #[test]
    fn グローバル経路も借用と解放が成立する() {
        // グローバルは他のテストと共有なので、「借りたら載る」だけを見る
        // （解放の判定はローカル cache 側のテストが担う）
        let lease = highlighter();
        assert!(syntax_resident(), "借りている間は載っている");
        let lines = lease.highlight(Path::new("g.rs"), "fn main() {}\n");
        assert_eq!(lines.len(), 1);
    }
}

/// Issue #669: コードプレビューの構文色がライトテーマの面で読めること。
///
/// サンプル値ではなく**実ハイライタの出力を全走査**して検証する（構文セットや
/// syntect の既定テーマが変わっても穴が空かないように）。
#[cfg(test)]
mod light_theme_contrast_tests {
    use super::*;
    use tako_core::theme::{Theme, ThemeMode};

    const RUST_SAMPLE: &str = r#"use std::collections::HashMap;

/// ドキュメントコメント
pub fn main() -> Result<(), String> {
    let mut map: HashMap<&str, u32> = HashMap::new();
    map.insert("answer", 42);
    if let Some(v) = map.get("answer") {
        println!("{v} {:?}", 3.14_f32);
    }
    Ok(())
}
"#;

    const PYTHON_SAMPLE: &str = r#"import os
from typing import Optional

# コメント
class Greeter:
    """docstring"""

    def __init__(self, name: str = "world") -> None:
        self.name = name

    def greet(self) -> Optional[str]:
        return f"hello {self.name}" if os.environ.get("OK") else None
"#;

    const CPP_SAMPLE: &str = r#"#include <string>
#include <vector>

// コメント
namespace demo {
template <typename T>
class Box {
 public:
  explicit Box(T value) : value_(std::move(value)) {}
  const T& get() const noexcept { return value_; }

 private:
  T value_;
};
}  // namespace demo
"#;

    /// ハイライト結果に現れる構文色をすべて集める
    fn syntax_colors(filename: &str, text: &str) -> Vec<tako_core::Rgb> {
        let hl = SyntectHighlighter::new();
        let mut colors: Vec<tako_core::Rgb> = hl
            .highlight(Path::new(filename), text)
            .iter()
            .flat_map(|line| line.iter())
            .filter_map(|span| span.color)
            .collect();
        colors.sort_by_key(|c| (c.r, c.g, c.b));
        colors.dedup();
        colors
    }

    const SAMPLES: [(&str, &str); 3] = [
        ("sample.rs", RUST_SAMPLE),
        ("sample.py", PYTHON_SAMPLE),
        ("sample.cpp", CPP_SAMPLE),
    ];

    /// 受け入れ条件 1: ライトの実描画面（コードプレビュー本体 = `background`、
    /// Markdown のコードブロック = `mantle`）に対して全構文色が 4.5:1 以上
    #[test]
    fn 代表言語の構文色がライトの実描画面で読める明度になる() {
        let light = Theme::for_mode(ThemeMode::Light);
        for (name, text) in SAMPLES {
            let colors = syntax_colors(name, text);
            assert!(colors.len() > 1, "{name} に複数の構文色が付く");
            for (surface_name, surface) in
                [("background", light.background), ("mantle", light.mantle)]
            {
                for raw in &colors {
                    let after = light.adapt_syntax_color(*raw).contrast_ratio(surface);
                    assert!(
                        after >= 4.5,
                        "{name} の {} が {surface_name} で AA 未達: 変換前 {:.2}:1 → 変換後 {after:.2}:1",
                        raw.to_hex(),
                        raw.contrast_ratio(surface)
                    );
                }
            }
        }
    }

    /// 受け入れ条件 2: ダークテーマの色は 1 ビットも変わらない
    #[test]
    fn ダークテーマの構文色は変換されない() {
        let dark = Theme::for_mode(ThemeMode::Dark);
        for (name, text) in SAMPLES {
            for raw in syntax_colors(name, text) {
                assert_eq!(
                    dark.adapt_syntax_color(raw),
                    raw,
                    "{name} の {} がダークで変換された",
                    raw.to_hex()
                );
            }
        }
    }

    /// エッジ: 構文情報が無い入力（プレーンテキスト / 不明拡張子 / 空ファイル）でも
    /// 変換が破綻せず、色が付くならライトで読めること
    #[test]
    fn 構文情報のない入力でも破綻しない() {
        let light = Theme::for_mode(ThemeMode::Light);
        for (name, text) in [
            ("notes.txt", "ただの平文\nsecond line\n"),
            ("data.unknownext", "no syntax for this\n"),
            ("empty.rs", ""),
            ("empty.txt", ""),
        ] {
            let lines = SyntectHighlighter::new().highlight(Path::new(name), text);
            // 空ファイルは 0 行、平文は行数どおり（表示が欠けない）
            assert_eq!(lines.len(), text.lines().count(), "{name} の行数");
            for raw in syntax_colors(name, text) {
                let after = light
                    .adapt_syntax_color(raw)
                    .contrast_ratio(light.background);
                assert!(
                    after >= 4.5,
                    "{name} の {} が AA 未達: {after:.2}:1",
                    raw.to_hex()
                );
            }
        }
    }
    // --- #680: リンクの遷移先保持とコードブロックのコピー本文 ---

    /// パースしたブロック列から (行内テキスト, リンク範囲) を取り出す小道具
    fn spans_of(md: &str) -> Vec<MdSpan> {
        let blocks = markdown_blocks(md);
        blocks
            .into_iter()
            .flat_map(|b| match b.kind {
                MdBlockKind::Heading { spans, .. }
                | MdBlockKind::Paragraph { spans }
                | MdBlockKind::ListItem { spans, .. } => spans,
                _ => Vec::new(),
            })
            .collect()
    }

    #[test]
    fn リンクは遷移先を保持する() {
        let spans = spans_of("見て [tako](https://github.com/takushio2525/tako) ね\n");
        let link: Vec<_> = spans.iter().filter(|s| s.is_link()).collect();
        assert_eq!(link.len(), 1, "リンクスパンは 1 つ");
        assert_eq!(link[0].text, "tako");
        assert_eq!(
            link[0].link_url.as_deref(),
            Some("https://github.com/takushio2525/tako")
        );
        // リンク外のスパンには遷移先が漏れない
        assert!(spans
            .iter()
            .filter(|s| !s.is_link())
            .all(|s| s.link_url.is_none()));
    }

    #[test]
    fn リンク範囲は連結テキスト上のバイト範囲になる() {
        let spans = spans_of("あ [tako](https://example.com) い\n");
        let text: String = spans.iter().map(|s| s.text.as_str()).collect();
        let ranges = md_link_ranges(&spans);
        assert_eq!(ranges.len(), 1);
        let (range, url) = &ranges[0];
        assert_eq!(url, "https://example.com");
        // 日本語混在でもバイト範囲がリンク文字列そのものを指す
        assert_eq!(&text[range.clone()], "tako");
    }

    #[test]
    fn リンク内の装飾は一本の範囲へ束ねる() {
        let spans = spans_of("[**太字**と普通](https://example.com)\n");
        let text: String = spans.iter().map(|s| s.text.as_str()).collect();
        // 装飾で 2 スパンに割れている前提を明示（束ねの意味がある入力か）
        assert!(spans.iter().filter(|s| s.is_link()).count() >= 2);
        let ranges = md_link_ranges(&spans);
        assert_eq!(ranges.len(), 1, "同じ遷移先の隣接スパンは 1 本になる");
        assert_eq!(&text[ranges[0].0.clone()], "太字と普通");
    }

    #[test]
    fn 隣接する別リンクは別範囲になる() {
        let spans = spans_of("[a](https://a.example)[b](https://b.example)\n");
        let ranges = md_link_ranges(&spans);
        assert_eq!(ranges.len(), 2);
        assert_eq!(ranges[0].1, "https://a.example");
        assert_eq!(ranges[1].1, "https://b.example");
        assert_eq!(
            ranges[0].0.end, ranges[1].0.start,
            "範囲は隣接して重ならない"
        );
    }

    #[test]
    fn 相対パスやアンカーも遷移先として保持する() {
        // 保持はする（一覧に出す）。開くかどうかは md_links::browser_url が決める
        let spans = spans_of("[章へ](#section) [ファイル](./doc/readme.md)\n");
        let urls: Vec<_> = spans.iter().filter_map(|s| s.link_url.as_deref()).collect();
        assert_eq!(urls, vec!["#section", "./doc/readme.md"]);
        assert!(urls
            .iter()
            .all(|u| tako_core::md_links::browser_url(u).is_none()));
    }

    #[test]
    fn リンクの無い文書では範囲が空() {
        let spans = spans_of("ただの段落 `code` **強調**\n");
        assert!(md_link_ranges(&spans).is_empty());
    }

    #[test]
    fn コードブロックのコピー本文は空行とインデントを保つ() {
        let md = "```python\ndef f():\n    return 1\n\n\nprint(f())\n```\n";
        let blocks = markdown_blocks(md);
        let MdBlockKind::CodeBlock { lines, .. } = &blocks[0].kind else {
            panic!("コードブロックがある: {blocks:?}");
        };
        assert_eq!(
            md_code_block_text(lines),
            "def f():\n    return 1\n\n\nprint(f())"
        );
    }

    #[test]
    fn 空のコードブロックのコピー本文は空文字列() {
        let blocks = markdown_blocks("```\n```\n");
        let MdBlockKind::CodeBlock { lines, .. } = &blocks[0].kind else {
            panic!("コードブロックがある: {blocks:?}");
        };
        assert_eq!(md_code_block_text(lines), "");
    }

    #[test]
    fn コードブロック内のリンク風文字列はリンクにならない() {
        // ``` の中は素のテキスト = ⌘+クリックの対象にしない（コピー対象のみ）
        let blocks = markdown_blocks("```\nsee [x](https://example.com)\n```\n");
        let MdBlockKind::CodeBlock { lines, .. } = &blocks[0].kind else {
            panic!("コードブロックがある");
        };
        assert_eq!(md_code_block_text(lines), "see [x](https://example.com)");
    }

    #[test]
    fn 表セル内のリンクも範囲が取れる() {
        let md = "| 名前 | 先 |\n| --- | --- |\n| tako | [repo](https://example.com/r) |\n";
        let blocks = markdown_blocks(md);
        let MdBlockKind::Table { rows, .. } = &blocks[0].kind else {
            panic!("表がある: {blocks:?}");
        };
        let cell = &rows[0][1];
        let ranges = md_link_ranges(cell);
        assert_eq!(ranges.len(), 1);
        assert_eq!(ranges[0].1, "https://example.com/r");
        let text: String = cell.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(&text[ranges[0].0.clone()], "repo");
    }
}

/// #1660: 大きい文書の編集。全文の塗りを UI スレッドでやらず background へ出し、
/// 1 回の差分の塗りを上限で打ち切る。**文字は常に本文と一致し、色だけが後から揃う**
/// ことを、境目を小さくした文書（`DeferPolicy` をテストだけ差し替える）で確かめる
#[cfg(test)]
mod large_file_tests {
    use super::*;

    /// 検証専用の注入（#1890）は書いた値だけを効かせ、読めない値は通常起動と同じにする
    #[test]
    fn 塗りの注入は書いた値だけを効かせる() {
        let none = HighlightInject::default();
        assert_eq!(parse_highlight_inject(None), none);
        assert_eq!(
            parse_highlight_inject(Some("slow:90000")),
            HighlightInject {
                delay: Some(Duration::from_secs(90)),
                drop: false,
            }
        );
        assert_eq!(
            parse_highlight_inject(Some(" drop ")),
            HighlightInject {
                delay: None,
                drop: true,
            }
        );
        for unreadable in ["", "slow", "slow:", "slow:abc", "fast:10", "1"] {
            assert_eq!(
                parse_highlight_inject(Some(unreadable)),
                none,
                "{unreadable:?}"
            );
        }
    }

    /// 境目を 20 行・上限を 8 行にする（60 行の文書で境目を跨ぐ）
    const 小さい境目: DeferPolicy = DeferPolicy {
        sync_max_lines: 20,
        budget_lines: 8,
    };

    fn 置き場(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "tako-1660-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn 素材(lines: usize) -> String {
        (0..lines)
            .map(|i| format!("fn f{i}() {{ let s = \"v{i}\"; }} // {i}\n"))
            .collect()
    }

    /// 境目を差し替えてから編集を始める（`EditState::open` の直後・最初の塗りの前）
    fn 開く(dir: &Path, source: &str, policy: DeferPolicy) -> (PreviewState, EditState) {
        let path = dir.join("large.rs");
        std::fs::write(&path, source).unwrap();
        let mut preview = load(&path, PreviewMode::Code);
        let mut edit = EditState::open(&preview).unwrap();
        edit.highlight.set_policy(policy);
        apply_editor_text(&mut preview, &mut edit);
        (preview, edit)
    }

    fn 表示の文字(preview: &PreviewState) -> Vec<String> {
        let PreviewContent::Code(lines) = &preview.content else {
            panic!("編集中の表示は Code になる");
        };
        lines
            .iter()
            .map(|line| line.iter().map(|s| s.text.as_str()).collect())
            .collect()
    }

    fn 本文の行(text: &str) -> Vec<String> {
        syntect::util::LinesWithEndings::from(text)
            .map(|line| {
                line.strip_suffix("\r\n")
                    .or_else(|| line.strip_suffix('\n'))
                    .unwrap_or(line)
                    .to_string()
            })
            .collect()
    }

    fn 全文の塗り(preview: &PreviewState, edit: &EditState) -> Vec<Line> {
        highlighter().highlight(&preview.path, edit.buffer.text())
    }

    fn 表示行(preview: &PreviewState) -> &[Line] {
        match &preview.content {
            PreviewContent::Code(lines) => lines,
            _ => panic!("編集中の表示は Code になる"),
        }
    }

    /// background の塗りを最後まで回す（取り込み → 出し直しが無くなるまで）
    fn 塗りを揃える(preview: &mut PreviewState, edit: &mut EditState) {
        for _ in 0..8 {
            let Some(request) = edit.take_seed_request() else {
                return;
            };
            adopt_editor_seed(preview, edit, seed_editor_highlight(request));
        }
        panic!("塗りが揃わない（出し直しが止まらない）");
    }

    #[test]
    fn 大きい文書は編集開始で全文をuiスレッドで塗らずbackgroundへ出す() {
        let dir = 置き場("defer");
        let source = 素材(60);
        let (mut preview, mut edit) = 開く(&dir, &source, 小さい境目);
        assert_eq!(edit.highlight.relit(), 0, "UI スレッドでは 1 行も塗らない");
        assert!(
            edit.highlight_pending(),
            "全文の塗りを background へ出す印が立つ"
        );
        assert_eq!(表示の文字(&preview), 本文の行(edit.buffer.text()));
        // 開いた直後（本文 = 読み取り表示）は読み取り表示の色を仮に使う（色が一瞬消えない）
        assert_eq!(表示行(&preview), 全文の塗り(&preview, &edit).as_slice());

        let request = edit.take_seed_request().expect("出す材料がある");
        assert!(
            edit.take_seed_request().is_none(),
            "同じ本文で二重に出さない"
        );

        // 塗っている間の打鍵は平文で差し替わる（syntect を通さない = relit 0）
        for (ラベル, at) in [
            ("先頭", 3),
            ("中央", source.len() / 2),
            ("末尾", source.len() - 2),
        ] {
            edit.buffer.set_cursor(at, false);
            edit.buffer.insert("x");
            apply_editor_text(&mut preview, &mut edit);
            assert_eq!(
                edit.highlight.relit(),
                0,
                "{ラベル}: 塗りを待つ間は塗らない"
            );
            assert_eq!(
                表示の文字(&preview),
                本文の行(edit.buffer.text()),
                "{ラベル}"
            );
        }
        edit.buffer.newline();
        apply_editor_text(&mut preview, &mut edit);
        assert_eq!(表示の文字(&preview), 本文の行(edit.buffer.text()), "改行");

        // 取り込むと、塗っている間に打った分を差分で塗り足す。先頭と末尾で打ったので
        // 差分が上限（8 行）を超え、打ち切って今の本文で出し直す = 揃うまで回すと一致する
        assert!(adopt_editor_seed(
            &mut preview,
            &mut edit,
            seed_editor_highlight(request)
        ));
        assert_eq!(表示の文字(&preview), 本文の行(edit.buffer.text()));
        assert!(edit.highlight_pending(), "差分が上限を超えたので出し直す");
        塗りを揃える(&mut preview, &mut edit);
        assert!(!edit.highlight_pending());
        assert_eq!(表示行(&preview), 全文の塗り(&preview, &edit).as_slice());

        // 以後は #1648 の差分の塗り（上限の内側で収束する）
        edit.buffer.set_cursor(10, false);
        edit.buffer.insert("y");
        apply_editor_text(&mut preview, &mut edit);
        assert!(edit.highlight.relit() <= 2 * HIGHLIGHT_STRIDE);
        assert_eq!(表示行(&preview), 全文の塗り(&preview, &edit).as_slice());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn 書き換えた後で編集を始めても表示は平文で本文と一致する() {
        let dir = 置き場("dirty");
        let (mut preview, mut edit) = 開く(&dir, &素材(60), 小さい境目);
        塗りを揃える(&mut preview, &mut edit);
        edit.buffer.insert("z");
        // 表示だけを外から差し替える（Markdown ⇄ Code の切替から戻った形。本文は dirty）
        preview = load(&preview.path, PreviewMode::Code);
        apply_editor_text(&mut preview, &mut edit);
        assert_eq!(edit.highlight.relit(), 0);
        assert_eq!(表示の文字(&preview), 本文の行(edit.buffer.text()));
        塗りを揃える(&mut preview, &mut edit);
        assert_eq!(表示行(&preview), 全文の塗り(&preview, &edit).as_slice());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn 取り込むのは出した最後の番号の結果だけ() {
        let dir = 置き場("ticket");
        let (mut preview, mut edit) = 開く(&dir, &素材(60), 小さい境目);
        let stale = seed_editor_highlight(edit.take_seed_request().unwrap());
        // 同じペインで編集セッションを作り直す（別ファイルへ差し替えて戻った形）
        let (mut preview2, mut edit2) = 開く(&dir, &素材(61), 小さい境目);
        assert!(
            !adopt_editor_seed(&mut preview2, &mut edit2, stale),
            "古いセッションの番号の結果は取り込まない"
        );
        assert!(
            edit2.highlight_pending(),
            "新しいセッションは自分の塗りを待ったまま"
        );
        塗りを揃える(&mut preview2, &mut edit2);
        assert_eq!(表示行(&preview2), 全文の塗り(&preview2, &edit2).as_slice());
        塗りを揃える(&mut preview, &mut edit);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn 大きい文書の差分の塗りは上限で打ち切り残りはbackgroundで揃う() {
        let dir = 置き場("budget");
        let (mut preview, mut edit) = 開く(&dir, &素材(60), 小さい境目);
        塗りを揃える(&mut preview, &mut edit);
        // 先頭でブロックコメントを開く = 状態が末尾まで収束しない編集
        edit.buffer.set_cursor(0, false);
        edit.buffer.insert("/*");
        apply_editor_text(&mut preview, &mut edit);
        assert!(
            edit.highlight.relit() <= 小さい境目.budget_lines,
            "1 回に塗るのは上限まで（実際 {} 行）",
            edit.highlight.relit()
        );
        assert!(
            edit.highlight_pending(),
            "打ち切ったら残りを background へ出す"
        );
        assert_eq!(表示の文字(&preview), 本文の行(edit.buffer.text()));
        // 閉じる前の打鍵も文字は正しい（打ち切った先は平文 / 前回の色）。
        // 打ち切った地点より上限以上先の編集は塗り直さない（塗りが戻るまで毎打鍵
        // 上限ぶん払い続けない）
        edit.buffer.set_cursor(edit.buffer.text().len() - 1, false);
        edit.buffer.insert("*/");
        apply_editor_text(&mut preview, &mut edit);
        assert_eq!(
            edit.highlight.relit(),
            0,
            "打ち切った先の編集は UI で塗らない"
        );
        assert!(edit.highlight_pending());
        assert_eq!(表示の文字(&preview), 本文の行(edit.buffer.text()));
        塗りを揃える(&mut preview, &mut edit);
        assert_eq!(表示行(&preview), 全文の塗り(&preview, &edit).as_slice());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn 構文セットを載せ直しても大きい文書をuiスレッドで塗らない() {
        let dir = 置き場("generation");
        let (mut preview, mut edit) = 開く(&dir, &素材(60), 小さい境目);
        塗りを揃える(&mut preview, &mut edit);
        // 30 秒の解放（#815）で載せ直した形 = 行状態の世代が合わない
        edit.highlight.generation = u64::MAX;
        edit.buffer.insert("q");
        apply_editor_text(&mut preview, &mut edit);
        assert_eq!(
            edit.highlight.relit(),
            0,
            "全文へ落ちずに background へ出す"
        );
        assert_eq!(表示の文字(&preview), 本文の行(edit.buffer.text()));
        塗りを揃える(&mut preview, &mut edit);
        assert_eq!(表示行(&preview), 全文の塗り(&preview, &edit).as_slice());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn 境目以下の文書は従来どおりuiスレッドで全文を塗る() {
        let dir = 置き場("small");
        let (preview, edit) = 開く(&dir, &素材(20), 小さい境目);
        assert_eq!(edit.highlight.relit(), 20, "ちょうど境目は同期で塗る");
        assert!(!edit.highlight_pending());
        assert_eq!(表示行(&preview), 全文の塗り(&preview, &edit).as_slice());
        // 既定の境目は旧上限（5,000 行）= もともと編集できた大きさは #1660 前と同じ
        assert_eq!(DeferPolicy::default().sync_max_lines, 5_000);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// #1648 の穴（#1660 で見つけた）: 行の途中の改行を消す編集（Backspace で行をつなぐ・
    /// Enter の undo）で、つないだ行の表示が後半だけになっていた。構文の状態が行頭と
    /// 同じになる平文で、再開地点（8 行ごと）の前後の行をすべて試す
    #[test]
    fn 行をつないでも表示が後半だけにならない() {
        let dir = 置き場("join");
        let source: String = (0..40).map(|i| format!("line {i} text\n")).collect();
        let path = dir.join("join.txt");
        for line in 5..=18 {
            std::fs::write(&path, &source).unwrap();
            let mut preview = load(&path, PreviewMode::Code);
            let mut edit = EditState::open(&preview).unwrap();
            apply_editor_text(&mut preview, &mut edit);
            // Backspace で line 行目を前の行へつなぐ
            let start = edit.buffer.offset_for_line_byte_col(line, 0);
            edit.buffer.set_cursor(start, false);
            edit.buffer.delete_backward();
            apply_editor_text(&mut preview, &mut edit);
            assert_eq!(
                表示の文字(&preview),
                本文の行(edit.buffer.text()),
                "{line} 行目を Backspace でつないだ"
            );
            // 行の途中で改行して undo で戻す
            edit.buffer
                .set_cursor(edit.buffer.offset_for_line_byte_col(line, 4), false);
            edit.buffer.newline();
            apply_editor_text(&mut preview, &mut edit);
            assert!(edit.buffer.undo());
            apply_editor_text(&mut preview, &mut edit);
            assert_eq!(
                表示の文字(&preview),
                本文の行(edit.buffer.text()),
                "{line} 行目の改行を undo した"
            );
            assert_eq!(表示行(&preview), 全文の塗り(&preview, &edit).as_slice());
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 固定シードの疑似乱数（xorshift64*）
    struct Rng(u64);

    impl Rng {
        fn below(&mut self, n: usize) -> usize {
            let mut x = self.0;
            x ^= x >> 12;
            x ^= x << 25;
            x ^= x >> 27;
            self.0 = x;
            (x.wrapping_mul(0x2545_F491_4F6C_DD1D) % n as u64) as usize
        }
    }

    #[test]
    fn ランダムな編集と塗りの取り込みの順序でも文字は常に本文と一致する() {
        let dir = 置き場("prop");
        for seed in 0..4u64 {
            let mut rng = Rng(0x1660_1000 + seed);
            let (mut preview, mut edit) = 開く(&dir, &素材(60), 小さい境目);
            // 出したまま握っている結果（取り込みが遅れる / 古くなる経路を作る）
            let mut held: Vec<EditorSeed> = Vec::new();
            // 描画が持ち越す行テキスト（前のフレームのもの）と、写しで済んだ回数
            let mut shown: Option<(Vec<String>, u64)> = None;
            let mut spliced = 0usize;
            for step in 0..300 {
                let len = edit.buffer.text().len();
                let pos = if len == 0 { 0 } else { rng.below(len + 1) };
                edit.buffer.set_cursor(pos, false);
                match rng.below(9) {
                    0 => edit.buffer.insert("x"),
                    1 => edit.buffer.insert("/*"),
                    2 => edit.buffer.insert("*/"),
                    3 => edit.buffer.insert("\"\n"),
                    4 => edit.buffer.newline(),
                    5 => edit.buffer.delete_backward(),
                    6 => {
                        edit.buffer.undo();
                    }
                    7 => {
                        edit.buffer.redo();
                    }
                    // #1653: 置換は大文字小文字の区別 × 単語単位の 4 条件と 1 件 / 全件を混ぜる
                    // （どれも `apply_edit` を通るので、塗りと行テキストの差し替えも同じ経路）
                    _ => {
                        let options = SearchOptions {
                            case_sensitive: rng.below(2) == 0,
                            whole_word: rng.below(2) == 0,
                        };
                        let query = ["let", "LET", "fn", "s"][rng.below(4)];
                        let replacement = ["let ", "\n", "Let\n//"][rng.below(3)];
                        let _ = if rng.below(2) == 0 {
                            edit.buffer.replace_all(query, replacement, options)
                        } else {
                            edit.buffer.replace_next(query, replacement, options)
                        };
                    }
                }
                apply_editor_text(&mut preview, &mut edit);
                assert_eq!(
                    表示の文字(&preview),
                    本文の行(edit.buffer.text()),
                    "seed {seed} step {step}: 表示の文字が本文とずれた"
                );
                // 描画の行テキスト（差し替えを写す経路）も全行から作ったものと一致する
                let (texts, reuse) = code_line_texts(
                    shown.take(),
                    preview.content_rev,
                    edit.line_splice.as_ref(),
                    表示行(&preview),
                );
                assert_eq!(
                    texts,
                    表示の文字(&preview),
                    "seed {seed} step {step}: 描画の行テキスト（{reuse:?}）"
                );
                spliced += usize::from(reuse == LineTextsReuse::Spliced);
                shown = Some((texts, preview.content_rev));
                if let Some(request) = edit.take_seed_request() {
                    held.push(seed_editor_highlight(request));
                }
                // 握っている結果をばらばらの順で取り込む（古い番号は捨てられる）
                if !held.is_empty() && rng.below(3) == 0 {
                    let index = rng.below(held.len());
                    let seed_result = held.swap_remove(index);
                    adopt_editor_seed(&mut preview, &mut edit, seed_result);
                    assert_eq!(
                        表示の文字(&preview),
                        本文の行(edit.buffer.text()),
                        "seed {seed} step {step}: 取り込み後に表示の文字が本文とずれた"
                    );
                    if let Some(request) = edit.take_seed_request() {
                        held.push(seed_editor_highlight(request));
                    }
                }
            }
            assert!(
                spliced > 100,
                "seed {seed}: 差し替えを写す経路を通っていない（{spliced} 回）"
            );
            // 残りを取り込み切ると、色も全文の塗りと一致する
            for seed_result in held.drain(..) {
                adopt_editor_seed(&mut preview, &mut edit, seed_result);
            }
            塗りを揃える(&mut preview, &mut edit);
            if edit.highlight.checkpoints() == 0 && !edit.highlight_pending() {
                // 境目以下へ縮んで同期で塗った形（ここに来ることはあるが、比べ方は同じ）
            }
            assert_eq!(
                表示行(&preview),
                全文の塗り(&preview, &edit).as_slice(),
                "seed {seed}: 塗りを揃えたら全文の塗りと一致する"
            );
        }
        std::fs::remove_dir_all(&dir).ok();
    }
}
