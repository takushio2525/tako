use gpui::{
    canvas, div, fill, point, prelude::*, px, relative, Bounds, BoxShadow, Context, CursorStyle,
    FontWeight, HighlightStyle, MouseButton, MouseMoveEvent, Pixels, SharedString, StyledText,
    Window,
};
use std::collections::HashMap;
use std::path::PathBuf;
use tako_core::PaneId;

use super::*;

/// 診断の波線の太さ（論理 px。gpui は波の高さをこの 3 倍で描く）
pub(crate) const DIAGNOSTIC_UNDERLINE_THICKNESS: f32 = 1.0;

/// 診断の重大度の色（#1679）。波線と右パネルの印が同じ 1 つを読む。
/// エラー = 赤・警告 = 黄・情報 = 青（accent）・ヒント = 控えめ（Zed / VS Code と同じ並び）
pub(crate) fn diagnostic_color(
    theme: &tako_core::Theme,
    severity: tako_core::lsp::diagnostic::Severity,
) -> tako_core::Rgb {
    use tako_core::lsp::diagnostic::Severity;
    match severity {
        Severity::Error => theme.red,
        Severity::Warning => theme.yellow,
        Severity::Information => theme.accent,
        Severity::Hint => theme.text_muted,
    }
}

/// ライブ更新中の印（#1579）。`●`（U+25CF）のグリフではなく**図形プリミティブの丸**で
/// 描く（フォント次第で大きさ・太さが揺れる形を UI に残さない）。語（`LIVE`）は
/// そのまま文字で出すので、印が読めなくても意味は落ちない
fn live_badge(accent: tako_core::Rgb) -> gpui::Div {
    div()
        .flex_none()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(3.0))
        .text_size(px(9.0))
        .text_color(hsla(accent))
        .child(div().w(px(5.0)).h(px(5.0)).rounded_full().bg(hsla(accent)))
        .child("LIVE")
}

/// Markdown ブロック内の 1 選択行ぶんの選択・検索ハイライト（Issue #656）。
/// 表だけが 1 ブロックに複数行（セル）を持つため、ブロック単位ではなく行単位で渡す
#[derive(Default)]
pub(crate) struct MdLineSel {
    sel_range: Option<(usize, usize)>,
    hit_ranges: Vec<(usize, usize, bool)>,
    /// ⌘ 押下中にホバーしているリンクのバイト範囲（#680。この行に無ければ None）
    hovered_link: Option<std::ops::Range<usize>>,
}

/// コード 1 行の操作の重ね物（選択の範囲・キャレットの桁・⌘ホバー中の識別子の範囲・
/// 対応括弧の桁。#1680 / #1691）
type CodeLineInteraction = (
    Option<(usize, usize)>,
    Option<usize>,
    Option<std::ops::Range<usize>>,
    [Option<usize>; 2],
);

/// コードブロックのコピー成功フィードバックを出しておく時間（#680。カードと同値）
pub(crate) const MD_COPY_FEEDBACK: std::time::Duration = std::time::Duration::from_millis(2200);

/// プレビュー本文の器がとる余白（#826 で定数化）。
///
/// 仮想化した本文（#821 / #826）はこの余白を**リスト側**が持ち、コンテナは
/// 左右だけを持つ。「本文の器の矩形」を器の違いによらず作るときにも要るので、
/// 同じリテラルを散らさず 1 か所に置く
pub(crate) const PREVIEW_BODY_PADDING: f32 = PANE_PADDING + 4.0;

/// プレビュー本文（コード行・行番号・md の段落）の行の高さ（#1772 / #611）。
///
/// 文字サイズに対する**比**で持つ（φ = gpui の `TextStyle` の既定と同じ値なので、
/// 既定の文字サイズでは行ピッチは従来どおり 13pt → 21px）。本文の器が文字サイズと一緒に
/// **継承側で明示する**ので、祖先（ルート）の行高が変わっても本文は動かず、文字サイズを
/// 変えれば行も同じ比で伸び縮みする。ターミナルのセル高（`theme.line_height` =
/// 文字サイズ × 17/13）とは別の値で、コード行をそちらへ詰めるかは #611 の判断事項
pub(crate) const PREVIEW_BODY_LINE_HEIGHT: gpui::DefiniteLength = gpui::phi();

/// 本文の文字サイズをペインへ追従させる前（#1772 以前）へ戻して同じバイナリで A/B を取る
/// 逃げ道（`TAKO_1772_LEGACY=1`）。旧挙動 = 本文はテーマ既定の文字サイズのまま
/// （⌘+ / ⌘- / ⌘0 でペインの文字サイズは変わるのに、字も行の高さも動かない）。
///
/// visual-test 節 `editor-font` の検出力の実証に使う（同じバイナリを 2 回走らせ、
/// 旧挙動の腕だけが名指しで落ちることを見る）。本文の 1 ブロックごとに読むので `OnceLock`
pub(crate) fn preview_font_legacy() -> bool {
    static LEGACY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *LEGACY.get_or_init(|| std::env::var_os("TAKO_1772_LEGACY").is_some())
}

/// 本文の仮想リストを組んだときの材料（#821 / #826 / #1772）
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PreviewBodyBuild {
    /// item 数（コード = 行 / md = ブロック）。変われば作り直す
    pub(crate) count: usize,
    /// 本文の文字サイズ（pt）。変われば全 item の高さを測り直す（#1772）
    pub(crate) font_size: f32,
}

/// 本文の器を行の単位で測った値（#1741。[`TakoApp::preview_row_geometry`] が作る）
#[derive(Debug, Clone, Copy)]
pub(crate) struct PreviewRowGeometry {
    /// いちばん上に見えている行（0 始まり）
    pub(crate) first_visible: usize,
    /// はみ出さずに見える行数（1 以上）。追従の余白とページ移動の歩幅の両方がこれを使う
    pub(crate) visible_lines: usize,
    /// 先頭可視行の上端（ウィンドウ座標）
    pub(crate) first_row_top: Pixels,
    /// 1 行の高さ（描いた行の実寸。まだ 1 行も描いていなければ文字サイズからの見積もり）
    pub(crate) line_height: Pixels,
}

/// コードプレビューの仮想リスト（#821）を切って同じバイナリで A/B を取る逃げ道
/// （`TAKO_821_NO_VIRTUAL_LIST=1`）。旧挙動 = ファイル全行の element を毎フレーム作る。
///
/// 効果測定と、表示異常が出たときに「仮想化のせい」と「行の作り方のせい」を
/// 切り分けるために使う。既定は有効（未設定 = 仮想化する）
pub(crate) fn preview_virtual_list_disabled() -> bool {
    static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *OFF.get_or_init(|| std::env::var_os("TAKO_821_NO_VIRTUAL_LIST").is_some())
}

/// 編集カーソルの追従スクロール（#1649）を切って同じバイナリで A/B を取る逃げ道
/// （`TAKO_1649_LEGACY=1`）。旧挙動 = カーソルが画面外へ出ても器を動かさない。
///
/// visual-test 節 `cursor-follow` の検出力の実証に使う（同じバイナリを 2 回走らせ、
/// `TAKO_VISUAL_PIXEL: cursor-follow …` の行を並べると「追わない」と「追う」の
/// 差がそのまま出る）。`OnceLock` に載せず毎回読むのは、節の途中で倒せるようにするため
pub(crate) fn cursor_follow_legacy() -> bool {
    std::env::var_os("TAKO_1649_LEGACY").is_some()
}

/// 追従の確かめ直し（#2737）を切って同じバイナリで A/B を取る逃げ道（`TAKO_2737_LEGACY=1`）。
/// 旧挙動 = 追従はまだ描いていない行を 1 行ぶんの高さと見積もったまま、描いた後に確かめない
/// （狭いペインで行が折り返すと、器に入る行が見積もりより少なくキャレットが下端の外に残る）
pub(crate) fn follow_recheck_legacy() -> bool {
    std::env::var_os("TAKO_2737_LEGACY").is_some()
}

/// 追従がカーソル行の実寸を見る（#2757）のを切って同じバイナリで A/B を取る逃げ道
/// （`TAKO_2757_LEGACY=1`）。旧挙動 = 先頭は行数だけで決まり、背の高い（長く折り返した）行の
/// 次の行へ ↓ すると、追従と確かめ直しが「先頭を下へ」「余白のために先頭を上へ」を往復して
/// キャレットが器の外に残る
pub(crate) fn follow_fit_legacy() -> bool {
    std::env::var_os("TAKO_2757_LEGACY").is_some()
}

/// 一度描いた行のうち、1 行ぶんより背の高い（器の幅で折り返した）行の実寸（#2757）。
///
/// 描いた行の控え（`preview_text_layouts`）は描くたびに作り直されるので、器の外へ出た行の
/// 実寸は残らない。追従（`editor_scroll::follow_cursor`）がカーソル行を器に入れるには、上へ
/// 出た背の高い行の高さも要る（確かめ直しの時点で上の行を 1 行ぶんと見積もると、余白のために
/// 先頭を戻してカーソル行を器の外へ押し出す）。揃った高さの行は見積もりと同じなので覚えない
/// = 普通のファイルでは空のまま。行の版・文字サイズ・器の幅が変わったら捨てる
#[derive(Default)]
pub(crate) struct RowHeightMemo {
    key: Option<RowHeightKey>,
    tall: HashMap<usize, f32>,
}

#[derive(Clone, Copy, PartialEq)]
struct RowHeightKey {
    /// 行の版（`preview_line_cache_rev` と同じ = 表示行の版と編集バッファの版）
    lines: (u64, Option<u64>),
    font_size: f32,
    width: f32,
}

/// 追従の確かめ直しの回数の上限（#2737）。描いた行の実寸で 1 回寄せ直せばふつうは収まる。
/// 上限は、寄せ直した先の行がまた見積もりで、描くたびに寄せ合う往復を止めるため
const FOLLOW_RECHECK_LIMIT: u8 = 3;

/// 追従の確かめ直しの予約（#2737。ペインごと）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FollowRecheck {
    /// 追従が置いた先頭の行。確かめる前に別の操作（ホイール・目次・次の追従）が器を動かして
    /// いたら、そちらが正なので確かめない
    top: usize,
    /// 残りの回数
    left: u8,
    /// 追従の後に器を描いたか（行の実寸が控えられた = 次の描画の頭で確かめられる）
    painted: bool,
}

/// 追従の確かめ直し（#2737）のために「器を描いた」を控える canvas（何も描かない）。
///
/// 行の実寸は各行の canvas が paint のときに控える（#826 の `preview_text_layouts`）ので、
/// 確かめるのは描き終えた後の次の描画の頭（[`TakoApp::render_preview_pane`] の入口 = 本文を
/// 組み直して控えを空にする前）。控えたら次のフレームを頼む（製品はディスプレイの周期で描き、
/// visual-test は自分で描くので、どちらでも次の描画が来る）
fn follow_recheck_canvas(pane_id: PaneId, cx: &mut Context<TakoApp>) -> gpui::AnyElement {
    let app = cx.entity().downgrade();
    canvas(
        |_, _, _| (),
        move |_, _, window, cx| {
            let Some(entity) = app.upgrade() else {
                return;
            };
            if !entity.update(cx, |app, _| app.note_follow_recheck_painted(pane_id)) {
                return;
            }
            let app = app.clone();
            window.on_next_frame(move |_, cx| {
                if let Some(entity) = app.upgrade() {
                    entity.update(cx, |_, cx| cx.notify());
                }
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
    .into_any_element()
}

/// Markdown プレビューの仮想リスト（#826）を切って同じバイナリで A/B を取る逃げ道
/// （`TAKO_826_NO_MD_VIRTUAL_LIST=1`）。旧挙動 = 全ブロックの element を毎フレーム作る。
///
/// コード側（#821）と別の変数にしてあるのは、表示異常が出たときに
/// 「どちらの仮想化のせいか」を切り分けられるようにするため
pub(crate) fn preview_md_virtual_list_disabled() -> bool {
    static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *OFF.get_or_init(|| std::env::var_os("TAKO_826_NO_MD_VIRTUAL_LIST").is_some())
}

/// 行ジャンプ（#1676）の着地を切って同じバイナリで A/B を取る逃げ道
/// （`TAKO_1676_LEGACY=1`）。旧挙動 = `line` を渡しても「開くだけ」で飛ばない。
///
/// 応答（`line` / `item`）は dispatch が返すので**そこだけ見ても差が出ない**。
/// この腕を立てるとセルフテスト項目 153 が落ちる = 画面まで見ている証拠になる
pub(crate) fn preview_line_reveal_disabled() -> bool {
    static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *OFF.get_or_init(|| std::env::var_os("TAKO_1676_LEGACY").is_some())
}

/// 旧挙動（全行を組む）。1 行の作り方は仮想化と同じ `render_preview_code_line` を
/// 通すので、見た目は完全に一致する
fn return_all_code_lines(
    app: &mut TakoApp,
    pane_id: PaneId,
    count: usize,
    cx: &mut Context<TakoApp>,
) -> Vec<gpui::AnyElement> {
    (0..count)
        .map(|ix| app.render_preview_code_line(pane_id, ix, cx))
        .collect()
}

/// 旧挙動（全ブロックを組む）。1 ブロックの作り方は仮想化と同じ
/// `render_preview_md_block` を通すので、見た目は完全に一致する（#826）
fn return_all_md_blocks(
    app: &mut TakoApp,
    pane_id: PaneId,
    count: usize,
    cx: &mut Context<TakoApp>,
) -> Vec<gpui::AnyElement> {
    (0..count)
        .map(|ix| app.render_preview_md_block(pane_id, ix, cx))
        .collect()
}

/// プレビューペインの Markdown 受け皿（#690）。
///
/// 幾何は [`crate::md_view::render_block`] に任せ、ここは「選択・検索・⌘ホバーの
/// ハイライトを重ねる」「実描画の `TextLayout` を行順に控える」「コードブロックの
/// コピーボタンを差す」の 3 つだけを担う。呼ばれる順序が `md_block_line_texts` の
/// 並びと一致するので、自前のカウンタで選択行情報と突き合わせられる。
struct MdSelectionSink<'a, 'w> {
    app: &'a TakoApp,
    cx: &'a mut Context<'w, TakoApp>,
    pane_id: PaneId,
    lines: &'a [MdLineSel],
    /// 次に描く行（`lines` の添字）
    line: usize,
    layouts: Vec<Option<TextLayout>>,
}

impl MdSelectionSink<'_, '_> {
    /// 検索ヒット → 選択の順に重ねる（選択が上に来る）
    fn add_search_and_sel(
        &self,
        highlights: &mut Vec<(std::ops::Range<usize>, HighlightStyle)>,
        text: &str,
        sel: &MdLineSel,
    ) {
        let theme = &self.app.theme;
        for &(start, end, is_current) in &sel.hit_ranges {
            let s = snap_to_char_boundary(text, start.min(text.len()));
            let e = snap_to_char_boundary(text, end.min(text.len()));
            if s < e {
                highlights.push((
                    s..e,
                    HighlightStyle {
                        background_color: Some(if is_current {
                            hsla_alpha(theme.yellow, 0.5)
                        } else {
                            hsla_alpha(theme.yellow, 0.2)
                        }),
                        ..HighlightStyle::default()
                    },
                ));
            }
        }
        if let Some((start, end)) = sel.sel_range {
            let s = snap_to_char_boundary(text, start.min(text.len()));
            let e = snap_to_char_boundary(text, end.min(text.len()));
            if s < e {
                highlights.push((
                    s..e,
                    HighlightStyle {
                        background_color: Some(hsla_alpha(theme.accent, 0.35)),
                        ..HighlightStyle::default()
                    },
                ));
            }
        }
    }
}

impl crate::md_view::MdTextSink for MdSelectionSink<'_, '_> {
    fn text(
        &mut self,
        text: String,
        mut highlights: Vec<(std::ops::Range<usize>, HighlightStyle)>,
        color: tako_core::Rgb,
        weight: Option<FontWeight>,
    ) -> gpui::AnyElement {
        let empty = MdLineSel::default();
        let sel = self.lines.get(self.line).unwrap_or(&empty);
        // md 由来 → ⌘ホバー → 検索 → 選択の順（merge_highlights は後の指定が勝つ）
        if let Some(range) = sel.hovered_link.as_ref() {
            crate::md_view::push_hovered_link_highlight(
                &mut highlights,
                &text,
                range,
                &self.app.theme,
            );
        }
        self.add_search_and_sel(&mut highlights, &text, sel);
        let styled =
            crate::md_view::styled_line(text, highlights, &self.app.md_text_style(color, weight));
        let layout = styled.layout().clone();
        self.line += 1;
        self.layouts.push(Some(layout));
        styled.into_any_element()
    }

    fn spacer(&mut self) {
        self.line += 1;
        self.layouts.push(None);
    }

    fn code_overlay(&mut self, index: usize) -> Option<crate::md_view::MdCodeOverlay> {
        let app = self.app;
        let pane_id = self.pane_id;
        // ボタンの寸法も本文と同じ文字サイズから（#1772。拡大した本文に既定サイズの
        // ボタンが小さく浮かないように）
        let base = app.preview_body_font_size(pane_id);
        let group = SharedString::from(format!("md-code-{}-{index}", pane_id.as_u64()));
        let element = app.md_code_copy_button(pane_id, index, group.clone(), base, self.cx);
        Some(crate::md_view::MdCodeOverlay { group, element })
    }
}

/// PDF / 画像 / 動画サムネの描画用 gpui::Image キャッシュ（Issue #168）。
/// `gpui::Image::from_bytes` は id 生成のために全バイトのハッシュを計算するので、
/// render 毎に呼ぶと「全ページ PNG の clone + フルハッシュ」が毎フレーム走り、
/// 71 ページ PDF の実測で 1 フレーム p50 96ms（通常 2ms）まで劣化する。
/// path が変わらない限り load 時に 1 回だけ構築した Arc を使い回す
pub(crate) struct PreviewImageCache {
    key: PreviewImageCacheKey,
    /// PDF: ページごと（描画失敗の空ページは None）。画像 / サムネ: 先頭 1 要素
    images: Vec<Option<CachedPreviewImage>>,
    /// PDF テキストレイヤのページごと Arc（paint の canvas クロージャへ毎フレーム
    /// move する分を to_vec から Arc clone に置き換える）
    text_layers: Vec<std::sync::Arc<Vec<preview::PdfTextLine>>>,
}

pub(crate) struct CachedPreviewImage {
    image: std::sync::Arc<gpui::Image>,
    decoded_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct PreviewImageCacheEntryKey {
    pane: PaneId,
    index: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PreviewImageCacheKey {
    Original(PathBuf),
    Pdf(PathBuf, preview::PdfRasterKey),
}

/// 表示ページの前後を先に、表示ページ自身を最後に返す。
/// LRU 予算が近傍 3 ページ分に満たない場合も表示ページを残すための順序。
fn wanted_pdf_image_indices(current: usize, total: usize) -> Vec<usize> {
    if total == 0 {
        return Vec::new();
    }
    let current = current.min(total - 1);
    let mut wanted = Vec::with_capacity(3);
    if current > 0 {
        wanted.push(current - 1);
    }
    if current + 1 < total {
        wanted.push(current + 1);
    }
    wanted.push(current);
    wanted
}

/// PDFKit の文字矩形キャッシュから、現在の UTF-8 選択範囲に含まれる描画矩形を返す。
/// ページ画像とは別の最前面 canvas で使い、画像 sprite に隠れない描画順を保証する。
fn pdf_selection_highlight_bounds(
    data: &preview::PdfData,
    char_bounds: &[Vec<Bounds<Pixels>>],
    selection: &PreviewSelection,
) -> Vec<Bounds<Pixels>> {
    let mut result = Vec::new();
    let mut line_idx = 0usize;
    for page in &data.text_layers {
        for line in page {
            if let Some((start, end)) = selection.range_for_line(line_idx, line.text.len()) {
                if let Some(bounds) = char_bounds.get(line_idx) {
                    result.extend(
                        line.char_boxes
                            .iter()
                            .zip(bounds)
                            .filter(|(ch, bounds)| {
                                ch.byte_range.end > start
                                    && ch.byte_range.start < end
                                    && f32::from(bounds.size.width) > 0.0
                                    && f32::from(bounds.size.height) > 0.0
                            })
                            .map(|(_, bounds)| *bounds),
                    );
                }
            }
            line_idx += 1;
        }
    }
    result
}

/// PDF の描画済み文字矩形を UTF-8 byte 座標へ逆写像する。
///
/// 行間・ページ余白では `None` を返す。従来はどの行にも当たらない座標を文書末尾へ
/// フォールバックしていたため、行間からのドラッグが「先頭から末尾まで」の全選択に
/// 化けていた。ドラッグ中の行間では直前の head を維持し、選択開始時の行間では選択を
/// 開始しない。
pub(super) fn pdf_text_hit_test(
    line_bounds: &[Bounds<Pixels>],
    char_bounds: &[Vec<Bounds<Pixels>>],
    texts: &[String],
    position: Point<Pixels>,
) -> Option<(usize, usize)> {
    for (line_idx, bounds) in line_bounds.iter().enumerate() {
        if position.y < bounds.top() || position.y >= bounds.bottom() {
            continue;
        }
        let line_text = texts.get(line_idx).map(String::as_str).unwrap_or("");
        let chars = char_bounds.get(line_idx).map(Vec::as_slice).unwrap_or(&[]);
        if chars.is_empty() {
            return (!line_text.is_empty()).then_some((line_idx, 0));
        }
        let byte_offsets: Vec<usize> = line_text
            .char_indices()
            .map(|(byte, _)| byte)
            .chain(std::iter::once(line_text.len()))
            .collect();
        for (char_idx, char_bounds) in chars.iter().enumerate() {
            let midpoint = char_bounds.left() + (char_bounds.right() - char_bounds.left()) * 0.5;
            if position.x < midpoint {
                return Some((line_idx, byte_offsets.get(char_idx).copied().unwrap_or(0)));
            }
        }
        return Some((line_idx, line_text.len()));
    }
    None
}

/// PDFKit の左下原点座標を、ズーム・パン適用後のページ画像矩形へ写像する。
///
/// `image_bounds` は GPUI のスクロールで既にパン済みの画面座標なので、倍率と移動量を
/// ここへ二重適用しない。テキスト選択・ハイライトは常に実際の画像矩形へ追従する。
pub(crate) fn pdf_box_to_screen(
    bbox: [f64; 4],
    page_size: [f64; 2],
    image_bounds: Bounds<Pixels>,
) -> Bounds<Pixels> {
    let scale_x = f32::from(image_bounds.size.width) / page_size[0] as f32;
    let scale_y = f32::from(image_bounds.size.height) / page_size[1] as f32;
    Bounds {
        origin: point(
            image_bounds.origin.x + px(bbox[0] as f32 * scale_x),
            image_bounds.origin.y + px((page_size[1] - bbox[1] - bbox[3]) as f32 * scale_y),
        ),
        size: gpui::size(px(bbox[2] as f32 * scale_x), px(bbox[3] as f32 * scale_y)),
    }
}

#[cfg(test)]
mod pdf_hit_test_tests {
    use super::*;

    fn bounds(x: f32, y: f32, width: f32, height: f32) -> Bounds<Pixels> {
        Bounds {
            origin: point(px(x), px(y)),
            size: gpui::size(px(width), px(height)),
        }
    }

    #[test]
    fn pdf行間と余白は文字へ解決しない() {
        let lines = vec![
            bounds(10.0, 10.0, 80.0, 10.0),
            bounds(10.0, 30.0, 80.0, 10.0),
        ];
        let chars = vec![
            vec![bounds(10.0, 10.0, 10.0, 10.0)],
            vec![bounds(10.0, 30.0, 10.0, 10.0)],
        ];
        let texts = vec!["A".to_string(), "B".to_string()];

        assert_eq!(
            pdf_text_hit_test(&lines, &chars, &texts, point(px(15.0), px(25.0))),
            None
        );
        assert_eq!(
            pdf_text_hit_test(&lines, &chars, &texts, point(px(15.0), px(5.0))),
            None
        );
        assert_eq!(
            pdf_text_hit_test(&lines, &chars, &texts, point(px(15.0), px(45.0))),
            None
        );
    }

    #[test]
    fn pdf文字矩形はutf8バイト位置へ解決する() {
        let lines = vec![bounds(10.0, 10.0, 60.0, 12.0)];
        let chars = vec![vec![
            bounds(10.0, 10.0, 20.0, 12.0),
            bounds(30.0, 10.0, 20.0, 12.0),
            bounds(50.0, 10.0, 20.0, 12.0),
        ]];
        let texts = vec!["A日B".to_string()];

        assert_eq!(
            pdf_text_hit_test(&lines, &chars, &texts, point(px(12.0), px(15.0))),
            Some((0, 0))
        );
        assert_eq!(
            pdf_text_hit_test(&lines, &chars, &texts, point(px(32.0), px(15.0))),
            Some((0, 1))
        );
        assert_eq!(
            pdf_text_hit_test(&lines, &chars, &texts, point(px(68.0), px(15.0))),
            Some((0, 5))
        );
    }

    #[test]
    fn pdf文字座標はズームとパン後の画像矩形へ追従する() {
        // 612×792 のページを 150% 相当の 918×1188 へ拡大し、スクロールで
        // 左 120px・上 240px 移動した画面座標を与える。
        let image = bounds(-120.0, -240.0, 918.0, 1188.0);
        let actual = pdf_box_to_screen([72.0, 648.0, 144.0, 72.0], [612.0, 792.0], image);

        assert_eq!(actual, bounds(-12.0, -132.0, 216.0, 108.0));
    }

    #[test]
    fn pdf画像は表示近傍だけを表示ページ優先順で要求する() {
        assert_eq!(wanted_pdf_image_indices(3, 10), vec![2, 4, 3]);
        assert_eq!(wanted_pdf_image_indices(0, 10), vec![1, 0]);
        assert_eq!(wanted_pdf_image_indices(9, 10), vec![8, 9]);
        assert!(wanted_pdf_image_indices(0, 0).is_empty());
    }

    #[test]
    fn pdfリンクのヒットテストはページ画像boundsから正しく判定する() {
        // 612×792 のページが画面座標 (50, 100) に 400×518 で描画されている想定
        let image = bounds(50.0, 100.0, 400.0, 518.0);
        let page_size = [612.0, 792.0];
        // PDF 左下原点で (100, 700, 200, 30) のリンク bbox
        let link_bbox = [100.0, 700.0, 200.0, 30.0];
        let screen = pdf_box_to_screen(link_bbox, page_size, image);

        // リンク矩形の中心をクリック → 含まれる
        let center = point(
            screen.origin.x + screen.size.width / 2.0,
            screen.origin.y + screen.size.height / 2.0,
        );
        assert!(screen.contains(&center));

        // リンク矩形の外 → 含まれない
        let outside = point(px(10.0), px(10.0));
        assert!(!screen.contains(&outside));
    }

    #[test]
    fn pdfリンクはズーム後も正しくヒットする() {
        // 150% ズーム + スクロールオフセット
        let image = bounds(-120.0, -240.0, 918.0, 1188.0);
        let page_size = [612.0, 792.0];
        let link_bbox = [72.0, 648.0, 144.0, 72.0];
        let screen = pdf_box_to_screen(link_bbox, page_size, image);

        let inside = point(screen.origin.x + px(10.0), screen.origin.y + px(10.0));
        assert!(screen.contains(&inside));

        let just_outside = point(screen.origin.x - px(1.0), screen.origin.y + px(10.0));
        assert!(!screen.contains(&just_outside));
    }
}

impl TakoApp {
    /// 検索欄のトグル 1 つ（#1653）。
    ///
    /// 印は SVG で描き（`Aa` を文字で置かない = #1536 / #1579）、何のトグルで今どちらかは
    /// ツールチップの語で出す。押すと `toggle_search_option` が条件を書き換え、クエリを
    /// 打ち直したのと同じ形で件数・ハイライト・最初のヒットを更新する。
    /// 実矩形は visual-test が実マウスで押すために `panel_click_probe_bounds` へ記録する
    /// （キーは `search-toggle-case-<ペイン>` / `search-toggle-word-<ペイン>`）
    fn render_search_toggle(
        &self,
        pane_id: PaneId,
        toggle: preview::SearchToggle,
        active: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = &self.theme;
        let (icon, label, key) = match toggle {
            preview::SearchToggle::CaseSensitive => (
                crate::file_icons::ui_icon::CASE_SENSITIVE,
                crate::ui_text::preview::search_toggle_case(active),
                "search-toggle-case",
            ),
            preview::SearchToggle::WholeWord => (
                crate::file_icons::ui_icon::WHOLE_WORD,
                crate::ui_text::preview::search_toggle_word(active),
                "search-toggle-word",
            ),
        };
        let tip_theme = theme.clone();
        let probe = self.panel_click_probe_bounds.clone();
        let probe_key = format!("{key}-{}", pane_id.as_u64());
        div()
            .id((key, pane_id.as_u64()))
            .relative()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .w(px(18.0))
            .h(px(16.0))
            .rounded_sm()
            .border_1()
            .cursor_pointer()
            .when(active, |d| {
                d.bg(rgba_alpha(theme.accent, 0.3))
                    .border_color(hsla_alpha(theme.accent, 0.8))
            })
            .when(!active, |d| {
                d.border_color(hsla_alpha(theme.accent, 0.0))
                    .hover(|d| d.bg(rgba(theme.surface_highlight)))
            })
            .tooltip(move |_, cx| {
                cx.new(|_| crate::tab_bar::HintTooltip::new(label.to_string(), tip_theme.clone()))
                    .into()
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    this.toggle_search_option(pane_id, toggle);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .child(
                svg()
                    .path(icon)
                    .w(px(12.0))
                    .h(px(12.0))
                    .text_color(if active {
                        hsla(theme.foreground)
                    } else {
                        hsla_alpha(theme.tab_inactive_foreground, 0.8)
                    }),
            )
            // 記録は上書きのみ（render 冒頭でクリアすると空を読む窓ができる。#315）
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, _, _| {
                        probe.borrow_mut().insert(probe_key.clone(), bounds);
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
    }

    /// プレビューの目次の行を押したときの処理（#680 / #1417）。
    ///
    /// `render` のクロージャから切り出してあるのは、**クリックが通る経路そのもの**を
    /// セルフテストから呼ぶため。以前は `if dispatch(..).is_ok()` で `Err` を落として
    /// いたので、その項目へ飛べない（見出しがもう無い / プレビューが別の種類へ
    /// 変わった）ときに**押しても何も起きない**だけだった。成功したときだけ
    /// パネルを閉じる挙動は据え置き、失敗はツリー（#1399）と同じ通知欄へ出す
    pub(crate) fn preview_outline_item_clicked(
        &mut self,
        pane_id: PaneId,
        item_number: usize,
        item_title: &str,
        cx: &mut Context<Self>,
    ) {
        match tako_control::dispatch(
            self,
            tako_control::protocol::Request::PreviewOutline {
                pane: Some(pane_id.as_u64()),
                item: Some(item_number),
            },
            PaneOrigin::User,
        ) {
            Ok(_) => self.preview_navigation_panel = None,
            Err(e) => self.notify_ui_dispatch_failed(
                crate::sidebar::NoticeArea::Preview,
                crate::sidebar::NoticeArm::Issue1417,
                crate::ui_text::preview::op_outline_jump(),
                Some(item_title),
                &e,
            ),
        }
        cx.notify();
    }

    /// プレビューのページ一覧の行を押したときの処理（#271 / #1417）。
    /// 目次と同じ理由でクロージャから切り出してある
    pub(crate) fn preview_page_item_clicked(
        &mut self,
        pane_id: PaneId,
        page: usize,
        cx: &mut Context<Self>,
    ) {
        match tako_control::dispatch(
            self,
            tako_control::protocol::Request::PreviewView {
                pane: Some(pane_id.as_u64()),
                zoom: None,
                zoom_in: false,
                zoom_out: false,
                reset: false,
                page: Some(page),
                pan_x: None,
                pan_y: None,
            },
            PaneOrigin::User,
        ) {
            Ok(_) => self.preview_navigation_panel = None,
            Err(e) => self.notify_ui_dispatch_failed(
                crate::sidebar::NoticeArea::Preview,
                crate::sidebar::NoticeArm::Issue1417,
                crate::ui_text::preview::op_goto_page(),
                Some(&crate::ui_text::preview::page_n(page)),
                &e,
            ),
        }
        cx.notify();
    }

    /// Markdown のコードブロックの「コピー」ボタン（#680 / #1422）。
    ///
    /// 以前は失敗が `eprintln!` 止まりで、**押しても何も起きず成功と見分けが
    /// つかなかった**（コピー成功のフィードバックは出るのに、失敗だけ無言）。
    /// 名前付きにしてあるのは #1417 と同じ理由（セルフテストが押した経路そのものを
    /// 叩ける名前が要る）
    pub(crate) fn preview_code_copy_clicked(
        &mut self,
        pane_id: PaneId,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        match self.copy_preview_code_block(pane_id, Some(index)) {
            Ok(_) => self.flush_pending_clipboard(cx),
            Err(e) => self.notify_ui_op_failed(
                crate::sidebar::NoticeArea::Preview,
                crate::sidebar::NoticeArm::Issue1422,
                crate::ui_text::preview::op_copy_code_block(),
                Some(&crate::ui_text::preview::code_block_n(index)),
                &e,
            ),
        }
    }

    /// 表示幅・device scale に合う PDF 画像を background で用意する。
    /// 64px / 1% 量子化キーが変わった時だけ要求し、連続リサイズは 120ms debounce 後の
    /// 最新要求だけを実行する。結果待ち中は旧画像を拡縮表示して UI を止めない。
    fn ensure_pdf_raster_quality(
        &mut self,
        pane_id: PaneId,
        area: Bounds<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let logical_width = (f32::from(area.size.width) - PREVIEW_BODY_PADDING * 2.0).max(1.0);
        let desired = preview::PdfRasterKey::for_view(
            self.preview_device_scale,
            self.preview_views
                .get(&pane_id)
                .copied()
                .unwrap_or_default()
                .zoom,
            logical_width,
        );
        let Some(state) = self.previews.get(&pane_id) else {
            return;
        };
        let preview::PreviewContent::Pdf(data) = &state.content else {
            return;
        };
        // #2009: 裏でページ PNG を手放していたら、同じ表示条件でも再ラスタする
        if data.raster_key == desired && !data.has_released_pages() {
            return;
        }
        self.pending_pdf_rasters.insert(
            pane_id,
            PendingPdfRaster {
                path: state.path.clone(),
                key: desired,
            },
        );
        if !self.active_pdf_rasters.insert(pane_id) {
            return;
        }

        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(120))
                .await;
            let request =
                match this.update(cx, |app, _| app.pending_pdf_rasters.get(&pane_id).cloned()) {
                    Ok(Some(request)) => request,
                    _ => {
                        let _ = this.update(cx, |app, _| {
                            app.active_pdf_rasters.remove(&pane_id);
                        });
                        break;
                    }
                };

            let path = request.path.clone();
            let key = request.key;
            let result = cx
                .background_executor()
                .spawn(async move {
                    // #1926: ズームした人が描き直しを待っている（初回の読み込みと同じ理由）
                    let _work = crate::platform::user_work::UserWork::begin_load();
                    preview::rasterize_pdf(&path, key)
                })
                .await;

            let retry = this
                .update(cx, |app, cx| {
                    if app.pending_pdf_rasters.get(&pane_id) != Some(&request) {
                        return true;
                    }
                    app.pending_pdf_rasters.remove(&pane_id);
                    app.active_pdf_rasters.remove(&pane_id);
                    match result {
                        Ok(rasterized) => {
                            if let Some(state) = app.previews.get_mut(&pane_id) {
                                if state.path == request.path {
                                    if let preview::PreviewContent::Pdf(data) = &mut state.content {
                                        data.pages = rasterized.pages;
                                        data.total_pages = rasterized.total_pages;
                                        data.page_sizes = rasterized.page_sizes;
                                        data.pixel_sizes = rasterized.pixel_sizes;
                                        data.raster_key = request.key;
                                        // #2009: 全ページが戻った（手放した印を消す）
                                        data.released = Vec::new();
                                        // キャッシュは除去しない。ensure_preview_image_cache が
                                        // 次フレームで raster_key の不一致を検出して再構築する。
                                        // 旧キャッシュは再構築開始まで表示に使い、差し替え時に
                                        // #258 の LRU / GPUI eviction へ送る。(#257 / #258)
                                        cx.notify();
                                    }
                                }
                            }
                        }
                        Err(_) => {
                            // #1422: ユーザーが押していない背景処理なのでバナーは出さず、
                            // 捨てもせず診断へ 1 行だけ残す（失敗した request は直前に
                            // `pending_pdf_rasters` から除いてあるので、同じ要求で
                            // 何行も溜まらない = 1 要求 1 行）
                            Self::log_ui_failure(
                                crate::sidebar::NoticeArea::Preview,
                                crate::sidebar::NoticeArm::Issue1422,
                                "pdf-raster",
                                "operation",
                            );
                        }
                    }
                    false
                })
                .unwrap_or(false);
            if !retry {
                break;
            }
        })
        .detach();
    }

    /// バックグラウンドのグループ（退避タブ #1487 / 由来タブが閉じた平坦な退避 FR-2.15.6）の
    /// 見出し。**タイトルの出どころをここ 1 本にする**（呼び手が「どちらを先に見るか」を
    /// 覚えなくて済む = 片方だけ見て空文字になる事故が構造的に起きない）
    fn background_group_label(&self, tab: TabId) -> String {
        let count = self.background_entries_of_tab(tab).len();
        if let Some(entry) = self.workspace.shelved_tab(tab) {
            return crate::ui_text::panel::shelved_tab_group(
                &truncate_chars(entry.title(), 20),
                count,
            );
        }
        let title = self
            .workspace
            .shelved_panes()
            .iter()
            .find(|p| p.origin_tab() == tab)
            .map(|p| p.origin_tab_title().to_string())
            .unwrap_or_default();
        crate::ui_text::panel::closed_tab_group(&truncate_chars(&title, 20), count)
    }

    fn preview_label(&self, target: PreviewTarget) -> String {
        match target {
            PreviewTarget::Pane(pane_id) => self.pane_preview_label(pane_id),
            PreviewTarget::ClosedGroup(tab) => self.background_group_label(tab),
            PreviewTarget::TmuxWindow(pane_id, win) => {
                let win_name = self
                    .backend_windows
                    .get(&pane_id)
                    .and_then(|ws| ws.iter().find(|w| w.index == win))
                    .map(|w| w.name.clone())
                    .unwrap_or_else(|| format!("{win}"));
                let pane_label = self.pane_preview_label(pane_id);
                format!("{pane_label} · window {win}:{win_name}")
            }
        }
    }

    /// プレビュー対象が中身（サムネイルにできる端末）を持つか。空ならポップアップ /
    /// ピンを出さない（端末なしの単一ペイン・空グループ）
    pub(crate) fn preview_has_content(&self, target: PreviewTarget) -> bool {
        match target {
            PreviewTarget::Pane(pane_id) => self.terminals.contains_key(&pane_id),
            PreviewTarget::ClosedGroup(tab) => self
                .background_entries_of_tab(tab)
                .iter()
                .any(|e| self.terminals.contains_key(&e.pane)),
            PreviewTarget::TmuxWindow(pane_id, win) => {
                self.window_captures.contains_key(&(pane_id, win))
            }
        }
    }

    /// ペインの表示名（title / role > プレビュー名 > OSC タイトル > 既定）。
    /// tmux ビューの行ラベル（`tmux_view_groups`）と同じ優先順位で揃える。
    /// ツリー内・バックグラウンド中のどちらのペインも解決できる
    fn pane_preview_label(&self, pane_id: PaneId) -> String {
        let pane = self
            .workspace
            .tabs()
            .iter()
            .find_map(|t| t.tree().get(pane_id))
            // #1487: 退避タブ配下のペインも解決できるようにする
            .or_else(|| self.workspace.background_pane(pane_id).map(|(p, _, _)| p));
        if let Some(p) = pane {
            match (p.title(), p.role()) {
                (Some(t), Some(r)) => return format!("{t} · {r}"),
                (Some(t), None) => return t.to_string(),
                (None, Some(r)) => return r.to_string(),
                (None, None) => {}
            }
        }
        if let Some(preview) = self.previews.get(&pane_id) {
            return preview.file_name().to_string();
        }
        self.terminals
            .get(&pane_id)
            .and_then(|s| s.title())
            .unwrap_or_else(|| crate::ui_text::common::terminal_fallback_title())
            .to_string()
    }

    /// プレビュー本文（実画面サムネイル）。Pane は端末の現在グリッドをそのまま読む
    /// （リサイズしない＝バックグラウンドのプログラムを乱さない）。ClosedGroup はグループ内の
    /// 全バックグラウンドペインを均等高で縦に積む（FR-2.16.16）。ライブ更新は `on_term_event` が出力ごとに
    /// 呼ぶ `cx.notify()` の再描画で自動的に得られる。
    ///
    /// #1946: `inner` は本文の箱の寸法（余白込み）。ペインは画面**全体**をそこへ収まる
    /// 縮尺で描く（以前は左上から切り取っていたので、大きいペインは一部しか見えなかった）
    fn preview_content(&self, target: PreviewTarget, inner: (f32, f32)) -> gpui::Div {
        let theme = &self.theme;
        let scaled = !crate::drawer::drawer_legacy1946();
        let (inner_w, inner_h) = (
            (inner.0 - PANE_PADDING * 2.0).max(20.0),
            (inner.1 - PANE_PADDING * 2.0).max(20.0),
        );
        let whole = |pane_id: PaneId, max_w: f32, max_h: f32| {
            let (rows, cols, lines) = self.screen_rows_now(pane_id)?;
            self.scaled_grid(pane_id, rows, cols, lines, max_w, max_h)
        };
        match target {
            PreviewTarget::Pane(pane_id) => {
                let body = div()
                    .flex_1()
                    .p(px(PANE_PADDING))
                    .overflow_hidden()
                    .bg(rgba(theme.background));
                match whole(pane_id, inner_w, inner_h).filter(|_| scaled) {
                    Some(grid) => body.flex().items_start().justify_center().child(grid),
                    None => body.children(self.terminal_screen_lines(pane_id, false)),
                }
            }
            PreviewTarget::ClosedGroup(tab) => {
                let mut body = div()
                    .flex_1()
                    .min_h(px(0.0))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p(px(PANE_PADDING))
                    .overflow_hidden()
                    .bg(rgba(theme.background));
                let entries = self.background_entries_of_tab(tab);
                // 1 枚ぶんの箱（均等高から見出しと境目を引く）
                let slot_h = (inner_h / entries.len().max(1) as f32 - 18.0).max(12.0);
                for entry in entries {
                    let lines = match whole(entry.pane, inner_w - 2.0, slot_h).filter(|_| scaled) {
                        Some(grid) => vec![div().flex().justify_center().child(grid)],
                        None => self.terminal_screen_lines(entry.pane, false),
                    };
                    body = body.child(
                        div()
                            .flex_1()
                            .min_h(px(0.0))
                            .flex()
                            .flex_col()
                            .overflow_hidden()
                            .rounded_sm()
                            .border_1()
                            .border_color(hsla_alpha(theme.pane_border, 0.6))
                            .child(
                                div()
                                    .flex_none()
                                    .px_1()
                                    .bg(rgba(theme.tab_bar_background))
                                    .text_size(px(9.0))
                                    .text_color(hsla(theme.tab_inactive_foreground))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(SharedString::from(truncate_chars(&entry.label, 32))),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_h(px(0.0))
                                    .overflow_hidden()
                                    .children(lines),
                            ),
                    );
                }
                body
            }
            PreviewTarget::TmuxWindow(pane_id, win) => {
                let text_style = self.text_style();
                let lines = self
                    .window_captures
                    .get(&(pane_id, win))
                    .cloned()
                    .unwrap_or_default();
                let mut body = div()
                    .flex_1()
                    .p(px(PANE_PADDING))
                    .overflow_hidden()
                    .bg(rgba(theme.background));
                for line in lines {
                    body = body.child(
                        div().whitespace_nowrap().child(
                            StyledText::new(SharedString::from(line))
                                .with_default_highlights(&text_style, Vec::new()),
                        ),
                    );
                }
                body
            }
        }
    }

    /// プレビューの本文ボックス（タイトルバー + 実画面サムネイル）を組む。
    /// ホバーポップアップとピン留めウィンドウで共用する（FR-2.16.13）
    fn preview_body(
        &self,
        target: PreviewTarget,
        live: bool,
        extra_title: Option<gpui::Div>,
        size: (f32, f32),
    ) -> gpui::Div {
        let theme = &self.theme;
        let label = self.preview_label(target);
        let mut titlebar = div()
            .h(px(PIN_TITLE_BAR))
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .gap_1()
            .px_1()
            .bg(rgba(theme.tab_bar_background))
            .text_size(px(11.0))
            .text_color(hsla(theme.tab_inactive_foreground))
            .child(
                div()
                    .flex_1()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(SharedString::from(truncate_chars(&label, 40))),
            );
        if live {
            titlebar = titlebar.child(live_badge(theme.accent));
        }
        if let Some(extra) = extra_title {
            titlebar = titlebar.child(extra);
        }
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(titlebar)
            .child(self.preview_content(target, (size.0, size.1 - PIN_TITLE_BAR)))
    }

    /// ホバーの寸法（#1946）。ペイン 1 枚は画面全体が**読める大きさ**になるよう、窓の 6 割まで
    /// 広げる（元の大きさを超えない）。それ以外・旧挙動は従来の固定寸法
    pub(crate) fn hover_preview_size(
        &self,
        target: PreviewTarget,
        viewport: Size<Pixels>,
    ) -> (f32, f32) {
        let fixed = (PREVIEW_POPUP_W, PREVIEW_POPUP_H);
        let PreviewTarget::Pane(pane_id) = target else {
            return fixed;
        };
        if crate::drawer::drawer_legacy1946() {
            return fixed;
        }
        let Some((cols, lines)) = self.terminals.get(&pane_id).map(|s| s.size()) else {
            return fixed;
        };
        let Some((nat_w, nat_h)) = self.grid_natural_px(pane_id, cols, lines) else {
            return fixed;
        };
        let max_w = (f32::from(viewport.width) * 0.6).max(PREVIEW_POPUP_W);
        let max_h = (f32::from(viewport.height) * 0.6).max(PREVIEW_POPUP_H);
        let pad = PANE_PADDING * 2.0;
        let scale = ((max_w - pad) / nat_w)
            .min((max_h - pad - PIN_TITLE_BAR) / nat_h)
            .min(1.0);
        (
            (nat_w * scale + pad + 2.0).max(PREVIEW_POPUP_W * 0.6),
            nat_h * scale + pad + PIN_TITLE_BAR + 2.0,
        )
    }

    /// ホバープレビューのポップアップ（FR-2.16.13 / FR-2.16.16）。マウス位置の左側に実画面
    /// サムネイルを出す（tmux ビューは右パネルにあるため左へ伸ばす）。読み取り専用（ピン留めは
    /// 行 / カード側のボタン）。ライブ更新は通常の再描画で得られる
    pub(crate) fn render_hover_preview(&self, window: &Window) -> Option<gpui::AnyElement> {
        let hp = self.hover_preview?;
        let theme = &self.theme;
        // 中身を持たない対象（プレビューペイン等でサムネイル無し）はポップアップを出さない
        if !self.preview_has_content(hp.target) {
            return None;
        }
        let viewport = window.viewport_size();
        let (w, h) = self.hover_preview_size(hp.target, viewport);
        // 左に収まらなければマウスの右へ出す（たまり場の左端のカードでも
        // ポップアップがマウスの下に来て、ホバーが外れて消える…を繰り返さない）
        let anchor_x = f32::from(hp.anchor.x);
        let left = if anchor_x - w - 12.0 >= 8.0 {
            anchor_x - w - 12.0
        } else {
            (anchor_x + 16.0).min((f32::from(viewport.width) - w - 8.0).max(8.0))
        };
        let top = f32::from(hp.anchor.y)
            .min((f32::from(viewport.height) - h - 8.0).max(8.0))
            .max(8.0);
        Some(
            div()
                .absolute()
                .left(px(left))
                .top(px(top))
                .w(px(w))
                .h(px(h))
                .rounded_md()
                .overflow_hidden()
                .border_1()
                .border_color(hsla(theme.accent))
                .bg(rgba(theme.background))
                .child(self.preview_body(hp.target, true, None, (w, h)))
                .into_any_element(),
        )
    }

    /// ピン留めされた常駐プレビュー群（FR-2.16.15）。アプリ内フローティングウィンドウとして
    /// 絶対配置で描き、タイトルバー D&D で移動・× で解除。中身（端末グリッド）はライブ更新される。
    /// 対象が消えた（kill 等）ピンはこのフレームでは描かず、次の操作で掃除される
    pub(crate) fn render_pinned_previews(&self, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let theme = self.theme.clone();
        // 借用衝突を避けるため対象リストを先に取り出す（PinnedPreview は Copy）
        let pins: Vec<PinnedPreview> = self.pinned_previews.clone();
        pins.into_iter()
            .filter(|pin| self.preview_has_content(pin.target))
            .map(|pin| {
                let target = pin.target;
                let key = pin_key(target);
                let label = self.preview_label(target);
                div()
                    .id(("pin", key))
                    .absolute()
                    .left(pin.pos.x)
                    .top(pin.pos.y)
                    .w(px(PIN_W))
                    .h(px(PIN_H))
                    .flex()
                    .flex_col()
                    .rounded_md()
                    .overflow_hidden()
                    .border_1()
                    .border_color(hsla(theme.accent))
                    .bg(rgba(theme.background))
                    // ピン上の操作が下のペインへ抜けないようにする
                    .occlude()
                    .child(
                        // タイトルバー = ドラッグ移動ハンドル + ラベル + LIVE + × 解除
                        div()
                            .id(("pin-title", key))
                            .h(px(PIN_TITLE_BAR))
                            .flex_none()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .px_1()
                            .bg(rgba(theme.tab_bar_background))
                            .text_size(px(10.0))
                            .text_color(hsla(theme.tab_inactive_foreground))
                            .cursor(CursorStyle::OpenHand)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                                    if let Some(p) =
                                        this.pinned_previews.iter().find(|p| p.target == target)
                                    {
                                        this.dragging_pin = Some((
                                            target,
                                            point(e.position.x - p.pos.x, e.position.y - p.pos.y),
                                        ));
                                    }
                                    cx.stop_propagation();
                                }),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(SharedString::from(truncate_chars(&label, 28))),
                            )
                            // #1579: 印が**実ピクセルで描かれている**ことを visual-test が
                            // 読むための実矩形（`ui_asset!` の登録漏れは無言で消える = #562）
                            .child(live_badge(theme.accent).relative().child(
                                crate::tab_shape::probe_canvas(
                                    self.panel_click_probe_bounds.clone(),
                                    format!("pin-live-{key}"),
                                ),
                            ))
                            .child(
                                div()
                                    .id(("pin-close", key))
                                    .relative()
                                    .flex_none()
                                    .px_1()
                                    .rounded_sm()
                                    .cursor_pointer()
                                    .text_color(hsla_alpha(theme.tab_inactive_foreground, 0.8))
                                    .flex()
                                    .items_center()
                                    .hover(|d| {
                                        d.bg(rgba_alpha(theme.red, 0.25))
                                            .text_color(hsla(theme.foreground))
                                    })
                                    // 印はグリフではなく描画プリミティブで描く（#1579）。
                                    // 色は svg 自身に置く（`svg()` は親の `text_color` を
                                    // 継承しない = #1491 と同じ罠）
                                    .child(
                                        svg()
                                            .path(crate::file_icons::ui_icon::CLOSE)
                                            .w(px(10.0))
                                            .h(px(10.0))
                                            .text_color(hsla_alpha(
                                                theme.tab_inactive_foreground,
                                                0.8,
                                            )),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.set_pin(target, Some(false));
                                        cx.notify();
                                    }))
                                    .child(crate::tab_shape::probe_canvas(
                                        self.panel_click_probe_bounds.clone(),
                                        format!("pin-close-{key}"),
                                    )),
                            ),
                    )
                    .child(self.preview_content(target, (PIN_W, PIN_H - PIN_TITLE_BAR)))
                    .into_any_element()
            })
            .collect()
    }
    /// ペインの画像キャッシュを論理 LRU と GPUI 解放待ちへ移す（Issue #258）。
    pub(crate) fn remove_preview_image_cache(&mut self, pane_id: PaneId) {
        let Some(cache) = self.preview_image_cache.remove(&pane_id) else {
            return;
        };
        for (index, cached) in cache.images.into_iter().enumerate() {
            self.preview_image_lru.remove(&PreviewImageCacheEntryKey {
                pane: pane_id,
                index,
            });
            if let Some(cached) = cached {
                self.pending_preview_image_evictions.push(cached.image);
            }
        }
    }

    pub(crate) fn evict_preview_image_keys(&mut self, keys: Vec<PreviewImageCacheEntryKey>) {
        for key in keys {
            let Some(cached) = self
                .preview_image_cache
                .get_mut(&key.pane)
                .and_then(|cache| cache.images.get_mut(key.index))
                .and_then(Option::take)
            else {
                continue;
            };
            self.pending_preview_image_evictions.push(cached.image);
        }
    }

    /// GPUI の CPU asset と GPU sprite atlas を同じフレームで除去する。
    pub(crate) fn drain_preview_image_evictions(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for image in std::mem::take(&mut self.pending_preview_image_evictions) {
            let render_image = image.clone().get_render_image(window, cx);
            image.remove_asset(cx);
            if let Some(render_image) = render_image {
                cx.drop_image(render_image, Some(window));
            }
        }
        for frame in std::mem::take(&mut self.pending_video_frame_evictions) {
            cx.drop_image(frame, Some(window));
        }
    }

    pub(crate) fn remove_video_frame_cache(&mut self, pane_id: PaneId) {
        if let Some((_, frame)) = self.video_frame_cache.remove(&pane_id) {
            self.pending_video_frame_evictions.push(frame);
        }
    }

    /// PDF の表示中のページ（0 起点）。描画と同じ決め方: スクロールの先頭の項目、
    /// まだ並べていなければ表示状態のページ（#2009 で描画と掃除が同じ値を使うよう括り出した）
    fn pdf_current_index(&self, pane_id: PaneId, total_pages: usize) -> usize {
        self.preview_scroll_handles
            .get(&pane_id)
            .filter(|handle| handle.bounds_for_item(0).is_some())
            .map(gpui::ScrollHandle::top_item)
            .unwrap_or_else(|| {
                self.preview_views
                    .get(&pane_id)
                    .map(|view| view.page.saturating_sub(1))
                    .unwrap_or(0)
            })
            .min(total_pages.saturating_sub(1))
    }

    /// 1 枚ぶんのデコード済み BGRA の推定 bytes（#258 の LRU の計上と同じ式。#2009 で括り出した）
    fn preview_decoded_estimate(content: &preview::PreviewContent, index: usize) -> u64 {
        match content {
            preview::PreviewContent::Pdf(data) => data
                .pixel_sizes
                .get(index)
                .map(|[w, h]| u64::from(*w) * u64::from(*h) * 4)
                .unwrap_or_else(|| data.pages.get(index).map_or(0, |png| png.len() as u64)),
            preview::PreviewContent::Image(data) => data
                .pixel_size
                .map(|(w, h)| u64::from(w) * u64::from(h) * 4)
                .unwrap_or(data.bytes.len() as u64),
            preview::PreviewContent::Video(data) if !data.thumbnail.is_empty() => data
                .resolution
                .map(|(w, h)| u64::from(w) * u64::from(h) * 4)
                .unwrap_or(data.thumbnail.len() as u64),
            _ => 0,
        }
    }

    /// いま見えているプレビューが描くのに要るデコード済みの量（#2009）。
    /// PDF は表示中のページと前後、画像・動画は 1 枚
    fn preview_visible_need_bytes(&self) -> u64 {
        self.previews
            .iter()
            .filter(|(pane, _)| self.pane_visibility(**pane) != PaneVisibility::Hidden)
            .map(|(pane, state)| match &state.content {
                preview::PreviewContent::Pdf(data) => {
                    let current = self.pdf_current_index(*pane, data.total_pages);
                    wanted_pdf_image_indices(current, data.total_pages)
                        .into_iter()
                        .map(|i| Self::preview_decoded_estimate(&state.content, i))
                        .sum()
                }
                content => Self::preview_decoded_estimate(content, 0),
            })
            .sum()
    }

    /// LRU の実効上限を見えている量へ合わせる（#2009）。下げて追い出したら true。
    /// A/B（TAKO_2009_LEGACY=1）は設定の上限そのまま = 修正前
    pub(crate) fn refresh_preview_budget(&mut self) -> bool {
        let ceiling = self.preview_cache_ceiling;
        let effective = if tako_core::preview_cache::issue2009_legacy() {
            ceiling
        } else {
            tako_core::preview_cache::effective_budget_bytes(
                ceiling,
                self.preview_visible_need_bytes(),
            )
        };
        if self.preview_image_lru.budget_bytes() == effective {
            return false;
        }
        let evicted = self.preview_image_lru.set_budget_bytes(effective);
        let any = !evicted.is_empty();
        self.evict_preview_image_keys(evicted);
        any
    }

    /// 見えていないプレビューを猶予つきで手放す（#2009。2 秒ごとの定期更新から呼ぶ）。
    ///
    /// 「見えている」は描画の経路と同じ判定（[`Self::pane_visibility`] = いずれかの
    /// ウィンドウの表示タブ・ピン・ホバー・開いているドロワー）。描いた時刻では決めない
    /// （ペイン本体はキャッシュビューなので、見えていても描き直さない間がある）。
    /// 手放したら true（呼び手が notify して GPUI の asset / atlas からの解放を流す）
    pub(crate) fn sweep_preview_memory(&mut self, now: std::time::Instant) -> bool {
        if tako_core::preview_cache::issue2009_legacy() {
            return false;
        }
        let mut changed = false;
        let panes: Vec<PaneId> = self.previews.keys().copied().collect();
        for pane in panes {
            if self.pane_visibility(pane) != PaneVisibility::Hidden {
                self.preview_hidden_since.remove(&pane);
                continue;
            }
            let since = *self.preview_hidden_since.entry(pane).or_insert(now);
            if self.preview_released.contains(&pane) {
                // 再生中のまま手放した動画が裏で止まったら、プレイヤーもここで返す
                changed |= self.release_idle_video_player(pane);
                // 裏へ回る直前に始まった再ラスタ（ズーム・リサイズ）が手放した後に戻ると
                // 全ページの PNG が裏のまま戻る。もう一度表示中のページと前後だけにする
                changed |= self.trim_hidden_pdf_pages(pane) > 0;
                continue;
            }
            let hidden_secs = now.saturating_duration_since(since).as_secs();
            if tako_core::preview_cache::release_due(hidden_secs)
                && self.release_hidden_preview(pane)
            {
                changed = true;
            }
        }
        // 閉じたペインの印を残さない
        let previews = &self.previews;
        self.preview_hidden_since
            .retain(|pane, _| previews.contains_key(pane));
        self.preview_released
            .retain(|pane| previews.contains_key(pane));
        self.video_resume
            .retain(|pane, _| previews.contains_key(pane));
        changed |= self.refresh_preview_budget();
        changed
    }

    /// 見えていないプレビュー 1 枚のデコード結果・ラスタ・動画の資源を手放す（#2009）。
    /// 手放すものが無ければ（コード / Markdown 等）何もしないで false
    fn release_hidden_preview(&mut self, pane: PaneId) -> bool {
        let Some(state) = self.previews.get(&pane) else {
            return false;
        };
        if !matches!(
            state.content,
            preview::PreviewContent::Pdf(_)
                | preview::PreviewContent::Image(_)
                | preview::PreviewContent::Video(_)
        ) {
            return false;
        }
        // PDF: 表示中のページと前後の PNG だけ残す（表に戻した最初のフレームで
        // 表示中のページを再ラスタ待ちにしない）。他は表に戻したら background で再ラスタ
        self.trim_hidden_pdf_pages(pane);
        // デコード済み画像（GPUI の asset と GPU テクスチャ）は次の render 冒頭で解放される
        self.remove_preview_image_cache(pane);
        // 動画: 描画用のフレームと CPU の BGRA を返す。止まっているならプレイヤーごと
        self.remove_video_frame_cache(pane);
        if let Some(player) = self.video_players.get_mut(&pane) {
            player.current_bgra = Vec::new();
        }
        self.release_idle_video_player(pane);
        self.preview_released.insert(pane);
        self.preview_released_total = self.preview_released_total.saturating_add(1);
        true
    }

    /// 見えていない PDF のページ PNG を、表示中のページと前後だけにする（#2009）。
    /// 手放した bytes を返す（PDF でない・もう手放してあれば 0）
    fn trim_hidden_pdf_pages(&mut self, pane: PaneId) -> u64 {
        let keep = match self.previews.get(&pane).map(|state| &state.content) {
            Some(preview::PreviewContent::Pdf(data)) => {
                tako_core::preview_cache::pdf_pages_to_keep(
                    self.pdf_current_index(pane, data.total_pages),
                    data.total_pages,
                )
            }
            _ => return 0,
        };
        match self.previews.get_mut(&pane).map(|state| &mut state.content) {
            Some(preview::PreviewContent::Pdf(data)) => data.release_pages_outside(keep),
            _ => 0,
        }
    }

    /// 止まっている動画プレイヤーを返し、再生状態を控える（#2009）。
    /// 再生中（音が鳴っている）なら残す。返したら true
    fn release_idle_video_player(&mut self, pane: PaneId) -> bool {
        if self
            .video_players
            .get(&pane)
            .is_none_or(|player| player.needs_tick())
        {
            return false;
        }
        let Some(player) = self.video_players.remove(&pane) else {
            return false;
        };
        self.video_resume.insert(
            pane,
            VideoResume {
                position: player.current_time,
                rate: player.rate,
                volume: player.volume,
                muted: player.muted,
                looping: player.looping,
                ended: player.ended,
            },
        );
        true
    }

    /// 手放したプレビューを表に戻したときの作り直し（#2009。描画の冒頭で呼ぶ）。
    /// 画像・PDF のデコードは `ensure_preview_image_cache`、PDF の再ラスタは
    /// `ensure_pdf_raster_quality` がいつもの経路で行う。ここは動画プレイヤーだけ開き直す
    fn restore_released_preview(&mut self, pane: PaneId, cx: &mut Context<Self>) {
        self.preview_hidden_since.remove(&pane);
        if !self.preview_released.remove(&pane) {
            return;
        }
        self.preview_restored_total = self.preview_restored_total.saturating_add(1);
        if !self.video_resume.contains_key(&pane) {
            return;
        }
        // 開き直しは CLI / MCP の操作と同じ 1 本（控えた位置・設定で開く）
        match self.ensure_video_player(pane) {
            // シーク直後の絵の取り直しはティッカーが回す
            Ok(()) => self.ensure_video_ticker(cx),
            // ユーザーが押していない背景の作り直しなのでバナーは出さず、診断へ 1 行だけ残す
            // （#1422 の PDF の再ラスタと同じ扱い。控えた再生状態は残るので、再生ボタンや
            // `tako video play` で同じ位置から開き直せる）
            Err(_) => Self::log_ui_failure(
                crate::sidebar::NoticeArea::Preview,
                crate::sidebar::NoticeArm::Issue1422,
                "video-reopen",
                "operation",
            ),
        }
    }

    /// `tako preview-cache` の状態（#258 → #2009。ペインごとの持ち分まで）
    pub(crate) fn preview_memory_stats(
        &self,
        now: std::time::Instant,
    ) -> tako_core::PreviewCacheStats {
        let mut panes: Vec<tako_core::PreviewPaneMemory> = self
            .previews
            .iter()
            .filter_map(|(pane, state)| {
                let (kind, source_bytes) = match &state.content {
                    preview::PreviewContent::Pdf(data) => ("pdf", data.source_bytes()),
                    preview::PreviewContent::Image(data) => ("image", data.bytes.len() as u64),
                    preview::PreviewContent::Video(data) => ("video", data.thumbnail.len() as u64),
                    _ => return None,
                };
                let visible = self.pane_visibility(*pane) != PaneVisibility::Hidden;
                let decoded_bytes = self
                    .preview_image_cache
                    .get(pane)
                    .map(|cache| {
                        cache
                            .images
                            .iter()
                            .flatten()
                            .map(|cached| cached.decoded_bytes)
                            .sum()
                    })
                    .unwrap_or(0);
                let player = self.video_players.get(pane);
                let video_frame_bytes = player.map_or(0, |p| p.current_bgra.len() as u64)
                    + self
                        .video_frame_cache
                        .get(pane)
                        .and_then(|(_, frame)| frame.as_bytes(0))
                        .map_or(0, |bytes| bytes.len() as u64);
                Some(tako_core::PreviewPaneMemory {
                    pane: pane.as_u64(),
                    kind,
                    visible,
                    hidden_secs: self
                        .preview_hidden_since
                        .get(pane)
                        .filter(|_| !visible)
                        .map(|since| now.saturating_duration_since(*since).as_secs()),
                    decoded_bytes,
                    source_bytes,
                    released: self.preview_released.contains(pane),
                    video_player: player.is_some(),
                    video_frame_bytes,
                })
            })
            .collect();
        panes.sort_by_key(|p| p.pane);
        let visible_bytes = panes
            .iter()
            .filter(|p| p.visible)
            .map(|p| p.decoded_bytes)
            .sum();
        let used_bytes = self.preview_image_lru.used_bytes();
        tako_core::PreviewCacheStats {
            max_bytes: self.preview_cache_ceiling,
            used_bytes,
            entries: self.preview_image_lru.len(),
            effective_max_bytes: self.preview_image_lru.budget_bytes(),
            visible_bytes,
            hidden_bytes: used_bytes.saturating_sub(visible_bytes),
            source_bytes: panes.iter().map(|p| p.source_bytes).sum(),
            release_after_secs: tako_core::preview_cache::HIDDEN_RELEASE_AFTER_SECS,
            released_total: self.preview_released_total,
            restored_total: self.preview_restored_total,
            legacy: tako_core::preview_cache::issue2009_legacy(),
            panes,
        }
    }

    /// たまり場カードのサムネイルに使う画像（#1946）。画像そのもの・動画のサムネ・
    /// PDF の現在ページを、本体の描画と同じキャッシュ（LRU）から取り出す。
    /// 返すのは (画像, 横 / 縦)。画像を持たないプレビュー（コード / Markdown 等）は None
    pub(crate) fn preview_thumbnail_image(
        &mut self,
        pane_id: PaneId,
    ) -> Option<(std::sync::Arc<gpui::Image>, f32)> {
        let ratio = |w: u32, h: u32| {
            if w > 0 && h > 0 {
                w as f32 / h as f32
            } else {
                4.0 / 3.0
            }
        };
        let (index, aspect) = match &self.previews.get(&pane_id)?.content {
            preview::PreviewContent::Pdf(data) => {
                let index = self
                    .preview_views
                    .get(&pane_id)
                    .map(|view| view.page.saturating_sub(1))
                    .unwrap_or(0)
                    .min(data.total_pages.saturating_sub(1));
                let aspect = data
                    .pixel_sizes
                    .get(index)
                    .map(|[w, h]| ratio(*w, *h))
                    .unwrap_or(1.0 / 1.414);
                (index, aspect)
            }
            preview::PreviewContent::Image(data) => (
                0,
                data.pixel_size
                    .map(|(w, h)| ratio(w, h))
                    .unwrap_or(4.0 / 3.0),
            ),
            preview::PreviewContent::Video(data) if !data.thumbnail.is_empty() => (
                0,
                data.resolution
                    .map(|(w, h)| ratio(w, h))
                    .unwrap_or(16.0 / 9.0),
            ),
            _ => return None,
        };
        self.ensure_preview_image_cache(pane_id, &[index]);
        let image = self
            .preview_image_cache
            .get(&pane_id)?
            .images
            .get(index)?
            .as_ref()?
            .image
            .clone();
        Some((image, aspect))
    }

    /// 必要なページだけプレビュー画像キャッシュへ遅延追加する（Issue #168 / #258）。
    /// PDF は現在ページの近傍以外を `gpui::Image` 化せず、デコード済み BGRA 推定値を
    /// バイト予算つき LRU へ計上する。
    fn ensure_preview_image_cache(&mut self, pane_id: PaneId, wanted: &[usize]) {
        let Some(state) = self.previews.get(&pane_id) else {
            self.remove_preview_image_cache(pane_id);
            return;
        };
        let cache_matches = self.preview_image_cache.get(&pane_id).is_some_and(|cache| {
            match (&cache.key, &state.content) {
                (PreviewImageCacheKey::Pdf(path, key), preview::PreviewContent::Pdf(data)) => {
                    path == &state.path && *key == data.raster_key
                }
                (PreviewImageCacheKey::Original(path), _) => path == &state.path,
                _ => false,
            }
        });
        if !cache_matches {
            let key_and_lengths = match &state.content {
                preview::PreviewContent::Pdf(data) => Some((
                    PreviewImageCacheKey::Pdf(state.path.clone(), data.raster_key),
                    data.pages.len(),
                    data.text_layers
                        .iter()
                        .map(|lines| std::sync::Arc::new(lines.clone()))
                        .collect(),
                )),
                preview::PreviewContent::Image(_) => Some((
                    PreviewImageCacheKey::Original(state.path.clone()),
                    1,
                    Vec::new(),
                )),
                preview::PreviewContent::Video(data) if !data.thumbnail.is_empty() => Some((
                    PreviewImageCacheKey::Original(state.path.clone()),
                    1,
                    Vec::new(),
                )),
                _ => None,
            };
            self.remove_preview_image_cache(pane_id);
            if let Some((key, image_count, text_layers)) = key_and_lengths {
                self.preview_image_cache.insert(
                    pane_id,
                    PreviewImageCache {
                        key,
                        images: std::iter::repeat_with(|| None).take(image_count).collect(),
                        text_layers,
                    },
                );
            }
        }

        for &index in wanted {
            let entry_key = PreviewImageCacheEntryKey {
                pane: pane_id,
                index,
            };
            if self
                .preview_image_cache
                .get(&pane_id)
                .and_then(|cache| cache.images.get(index))
                .is_some_and(Option::is_some)
            {
                self.preview_image_lru.touch(&entry_key);
                continue;
            }

            let built = match self.previews.get(&pane_id).map(|state| &state.content) {
                Some(content @ preview::PreviewContent::Pdf(data)) => {
                    data.pages.get(index).and_then(|png| {
                        (!png.is_empty()).then(|| CachedPreviewImage {
                            image: std::sync::Arc::new(gpui::Image::from_bytes(
                                gpui::ImageFormat::Png,
                                png.clone(),
                            )),
                            decoded_bytes: Self::preview_decoded_estimate(content, index),
                        })
                    })
                }
                Some(content @ preview::PreviewContent::Image(data)) => {
                    let gpui_format = match data.format {
                        preview::ImageFileFormat::Png => gpui::ImageFormat::Png,
                        preview::ImageFileFormat::Jpeg => gpui::ImageFormat::Jpeg,
                        preview::ImageFileFormat::Gif => gpui::ImageFormat::Gif,
                        preview::ImageFileFormat::WebP => gpui::ImageFormat::Webp,
                        preview::ImageFileFormat::Svg => gpui::ImageFormat::Svg,
                    };
                    Some(CachedPreviewImage {
                        image: std::sync::Arc::new(gpui::Image::from_bytes(
                            gpui_format,
                            data.bytes.clone(),
                        )),
                        decoded_bytes: Self::preview_decoded_estimate(content, 0),
                    })
                }
                Some(content @ preview::PreviewContent::Video(data))
                    if !data.thumbnail.is_empty() =>
                {
                    Some(CachedPreviewImage {
                        image: std::sync::Arc::new(gpui::Image::from_bytes(
                            gpui::ImageFormat::Png,
                            data.thumbnail.clone(),
                        )),
                        decoded_bytes: Self::preview_decoded_estimate(content, 0),
                    })
                }
                _ => None,
            };
            let Some(cached) = built else {
                continue;
            };
            let decoded_bytes = cached.decoded_bytes;
            // #2009: 新しく見えたものが入る前に実効上限を見えている量へ合わせる
            // （古い小さな上限のまま入れると、表示中の画像が入った直後に追い出される）
            if !tako_core::preview_cache::issue2009_legacy() {
                self.refresh_preview_budget();
            }
            if let Some(slot) = self
                .preview_image_cache
                .get_mut(&pane_id)
                .and_then(|cache| cache.images.get_mut(index))
            {
                *slot = Some(cached);
            }
            let evicted = self.preview_image_lru.insert(entry_key, decoded_bytes);
            self.evict_preview_image_keys(evicted);
        }
    }

    pub(crate) fn render_preview_pane(
        &mut self,
        pane_id: PaneId,
        area: gpui::Bounds<gpui::Pixels>,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let theme = self.theme.clone();
        let body_font_size = self.preview_body_font_size(pane_id);
        // #2009: 描かれている = 見えている。裏で手放していたら作り直す
        self.restore_released_preview(pane_id, cx);
        // #2737: 追従の後に描いた行の実寸で確かめ直す（本文を組み直して控えを空にする前）
        self.recheck_preview_follow(pane_id);
        self.ensure_pdf_raster_quality(pane_id, area, cx);
        let wanted_images: Vec<usize> = match self.previews.get(&pane_id).map(|p| &p.content) {
            Some(preview::PreviewContent::Pdf(data)) => {
                let current = self.pdf_current_index(pane_id, data.total_pages);
                wanted_pdf_image_indices(current, data.total_pages)
            }
            Some(preview::PreviewContent::Image(_)) | Some(preview::PreviewContent::Video(_)) => {
                vec![0]
            }
            _ => Vec::new(),
        };
        self.ensure_preview_image_cache(pane_id, &wanted_images);
        // #821 / #826: 仮想化する本文（コード / md）以外を出すことになったら
        // 仮想リスト状態を捨てる。残すと `preview_viewport_bounds` が実際には
        // 描いていない器の矩形を返し、ドラッグ選択のオートスクロールが効かなくなる
        // （モード切替・履歴ビュー）
        if self.preview_changelogs.contains_key(&pane_id)
            || !matches!(
                self.previews.get(&pane_id).map(|p| &p.content),
                Some(preview::PreviewContent::Code(_)) | Some(preview::PreviewContent::Markdown(_))
            )
        {
            self.preview_body_lists.remove(&pane_id);
        }
        // #1661: 編集中の Markdown は原文の行を指す目次を出す。ボタンは常に出し、
        // 項目を組むのは目次パネルを開いているときだけ（打鍵ごとに全文を解かない。
        // 版が変わっていなければ前回のものを使い回す）
        let outline_panel_open =
            self.preview_navigation_panel == Some((pane_id, PreviewNavigationPanel::Outline));
        let editing_outline = self
            .preview_edits
            .get_mut(&pane_id)
            .filter(|edit| edit.offers_source_outline())
            .map(|edit| outline_panel_open.then(|| edit.source_outline()));
        let state = self.previews.get(&pane_id).expect("呼び出し前に確認済み");
        let file_name = state.file_name();
        let path_label = state.path.display().to_string();
        let md_capable = state.markdown_capable();
        let mode = state.mode;
        let truncated = state.truncated;
        let (preview_outline, outline_available) = match editing_outline {
            Some(outline) => (outline.unwrap_or_default(), true),
            None => (state.outline.clone(), !state.outline.is_empty()),
        };
        struct EditSnapshot {
            editing: bool,
            dirty: bool,
            message: Option<String>,
            save_status: Option<preview::SaveStatus>,
            autosave: bool,
            search_visible: bool,
            search_focus: preview::SearchFieldFocus,
            search_query: String,
            search_cursor: usize,
            search_total: usize,
            search_index: usize,
            search_options: tako_core::SearchOptions,
            replace_text: String,
            replace_cursor: usize,
            ime_text: Option<String>,
            conflict: Option<preview::DiskConflict>,
            conflict_diff: Option<std::sync::Arc<tako_core::DiskDiff>>,
        }
        let ime_for_search = self
            .ime
            .as_ref()
            .filter(|ime| ime.pane == pane_id)
            .map(|ime| ime.text.clone());
        let edit_snap = self.preview_edits.get(&pane_id).map(|edit| EditSnapshot {
            editing: edit.editing,
            dirty: edit.dirty(),
            message: edit.message.clone(),
            save_status: edit.save_status.clone(),
            autosave: edit.autosave,
            search_visible: edit.search_visible,
            search_focus: edit.search_focus,
            search_query: edit.search_query.clone(),
            search_cursor: edit.search_cursor,
            // #826: ヒットの実体（`search_hits`）はここで clone しない。
            // 行のハイライト範囲は可視部分を組むときに `preview_edits` から直に引く
            search_total: edit.search_hits.len(),
            search_index: edit.search_index,
            search_options: edit.search_options,
            replace_text: edit.replace_text.clone(),
            replace_cursor: edit.replace_cursor,
            ime_text: if edit.search_visible {
                ime_for_search.clone()
            } else {
                None
            },
            conflict: edit.conflict,
            conflict_diff: edit.conflict_diff.clone(),
        });
        let editing = edit_snap.as_ref().is_some_and(|s| s.editing);
        let dirty = edit_snap.as_ref().is_some_and(|s| s.dirty);
        let edit_message = edit_snap.as_ref().and_then(|s| s.message.clone());
        // #1680: 定義ジャンプの問い合わせ中 / 結果（見つからない等）の一時表示
        let goto_status = self.lsp_goto_header_status(pane_id);
        // #1944: 言語サーバの状態（取得中 / 起動中 / 読み込み中 / 動作中）と、未導入・失敗の帯
        let lsp_badge = self.lsp_status_badge(pane_id);
        let lsp_badge_shown = lsp_badge.is_some();
        // #3200: SSH 先への保存の状態（送れていない / 途中 / 送れた / 読み取り専用。ローカルのファイルは None）
        let remote_save = self.preview_remote_save_badge(pane_id, dirty);
        let remote_save_shown = remote_save.is_some();
        let remote_unsent = remote_save
            .as_ref()
            .is_some_and(|badge| badge.tone == crate::remote_save_ui::Tone::Unsent);
        let lsp_bar = self.render_lsp_status_bar(pane_id, f32::from(area.size.height), &theme, cx);
        // #1686: 名前の変更の欄（右クリックメニューの「名前の変更…」で開く）
        let rename_bar = self.render_lsp_rename_bar(pane_id, &theme, cx);
        // キャレット位置はコード行を組むときに `render_preview_code_line` が
        // その場で引き直す（#821 の仮想リストは TakoApp の描画を伴わずに
        // item を組み直すので、ここでキャプチャすると古い位置が焼き付く）
        let save_status = edit_snap.as_ref().and_then(|s| s.save_status.clone());
        let autosave = edit_snap.as_ref().is_some_and(|s| s.autosave);
        // #1659: 外部変更の競合の帯（タイトルバーの直下）
        let conflict = edit_snap.as_ref().and_then(|s| s.conflict);
        let conflict_bar = edit_snap.as_ref().and_then(|s| {
            let conflict = s.conflict?;
            Some(self.render_conflict_bar(
                pane_id,
                conflict,
                s.conflict_diff.clone(),
                s.autosave,
                &theme,
                cx,
            ))
        });
        let search_visible = edit_snap.as_ref().is_some_and(|s| s.search_visible);
        let search_focus = edit_snap
            .as_ref()
            .map(|s| s.search_focus)
            .unwrap_or(preview::SearchFieldFocus::Query);
        let search_query = edit_snap
            .as_ref()
            .map(|s| s.search_query.clone())
            .unwrap_or_default();
        let search_cursor = edit_snap.as_ref().map(|s| s.search_cursor).unwrap_or(0);
        let search_total = edit_snap.as_ref().map(|s| s.search_total).unwrap_or(0);
        let search_index = edit_snap.as_ref().map(|s| s.search_index).unwrap_or(0);
        let replace_text = edit_snap
            .as_ref()
            .map(|s| s.replace_text.clone())
            .unwrap_or_default();
        let replace_cursor = edit_snap.as_ref().map(|s| s.replace_cursor).unwrap_or(0);
        // 検索欄のトグル（#1653）。検索欄を出していないフレームでは組まない
        let search_toggles = search_visible.then(|| {
            let options = edit_snap
                .as_ref()
                .map(|s| s.search_options)
                .unwrap_or_default();
            (
                self.render_search_toggle(
                    pane_id,
                    preview::SearchToggle::CaseSensitive,
                    options.case_sensitive,
                    cx,
                ),
                self.render_search_toggle(
                    pane_id,
                    preview::SearchToggle::WholeWord,
                    options.whole_word,
                    cx,
                ),
            )
        });
        let editable = matches!(
            &state.content,
            preview::PreviewContent::Code(_) | preview::PreviewContent::Markdown(_)
        ) && truncated.is_none();
        let zoomable = matches!(
            mode,
            preview::PreviewMode::Image | preview::PreviewMode::Pdf
        );
        let preview_view = self
            .preview_views
            .get(&pane_id)
            .copied()
            .unwrap_or_default();
        let preview_zoom = preview_view.zoom;
        let viewport_width = (f32::from(area.size.width) - PREVIEW_BODY_PADDING * 2.0).max(1.0);
        let viewport_height = (f32::from(area.size.height) - PREVIEW_BODY_PADDING * 2.0).max(1.0);

        let pdf_info: Option<(usize, usize)> =
            if let preview::PreviewContent::Pdf(data) = &state.content {
                let current = self
                    .preview_scroll_handles
                    .get(&pane_id)
                    .filter(|handle| handle.bounds_for_item(0).is_some())
                    .map(|handle| handle.top_item() + 1)
                    .unwrap_or(preview_view.page)
                    .clamp(1, data.total_pages.max(1));
                Some((current, data.total_pages))
            } else {
                None
            };
        let navigation_panel = self
            .preview_navigation_panel
            .filter(|(open_pane, _)| *open_pane == pane_id)
            .map(|(_, panel)| panel);

        // 選択状態
        let selection = self.preview_selections.get(&pane_id).cloned();
        let pdf_highlight_bounds = match (&state.content, selection.as_ref()) {
            (preview::PreviewContent::Pdf(data), Some(selection)) => self
                .preview_pdf_char_bounds
                .get(&pane_id)
                .map(|bounds| pdf_selection_highlight_bounds(data, bounds, selection))
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        if pdf_highlight_bounds.is_empty() {
            self.preview_pdf_highlight_paint_count.remove(&pane_id);
        }

        // テキスト行を収集（選択テキスト抽出 + bounds 追跡用）
        let mut line_texts: Vec<String> = Vec::new();
        // Markdown のリンク当たり判定（#680。md 以外は None = 前フレームの残骸を消す）
        let mut md_link_hits: Option<Vec<MdLinkHit>> = None;

        // Code Runner 状態（#453 M4）。#1733: dispatch `RunResolve` の答え（background で取った完成品）を
        // 読むだけ（描画から検出を呼ばない = 番犬 `issue1733_run_menu_watchdog`）
        let run_view = self.run_menu.view(pane_id);
        let run_capable = run_view.is_some_and(|v| v.run_capable());
        let run_has_multiple = run_view.is_some_and(|v| v.profiles.len() >= 2);
        // シェブロンは実行できるか、実行環境の種類があるときは常に出す（設定の入口。#1733）
        let run_chevron = run_capable || run_view.is_some_and(|v| v.runtime_kind.is_some());
        let run_selected = run_view
            .map(|v| v.selected_profile().to_string())
            .unwrap_or_else(|| "default".to_string());
        // 再生ボタンのツールチップ = 実行されるコマンドの全文（P2。#1733 以前は組んでも出していなかった）
        let run_command = run_view
            .and_then(|v| v.selected_row())
            .map(|r| r.command.clone());
        let run_runtime_label = run_view
            .and_then(|v| v.runtime.as_ref())
            .map(|r| r.short_label());
        let run_menu_open = self.run_menu.is_open(pane_id);
        let run_file_path = state.path.clone();
        let is_code_or_md = matches!(
            mode,
            preview::PreviewMode::Code | preview::PreviewMode::Markdown
        );

        // チェンジログビューの判定（Issue #338）
        let changelog_active = self.preview_changelogs.contains_key(&pane_id);
        let changelog_data = self.preview_changelogs.get(&pane_id).cloned();

        // #821 / #826: コード本文と Markdown 本文は仮想リスト（可視部分だけ element を作る）
        let code_body =
            changelog_data.is_none() && matches!(&state.content, preview::PreviewContent::Code(_));
        let md_body = changelog_data.is_none()
            && matches!(&state.content, preview::PreviewContent::Markdown(_));
        let code_virtualized = code_body && !preview_virtual_list_disabled();
        let md_virtualized = md_body && !preview_md_virtual_list_disabled();
        // 器（スクロール・余白・レイアウトの控え）の扱いはコードと md で同じ
        let body_virtualized = code_virtualized || md_virtualized;

        // 本文要素を先に組む（state の借用をここで終える）
        let body: Vec<gpui::AnyElement> = if let Some(cl) = &changelog_data {
            self.render_changelog_body(pane_id, cl, &theme, cx)
        } else {
            match &state.content {
                // #821: コードは**可視行だけ**を組む。全行ぶんの element を毎フレーム
                // 作ると、1 フレームの測定レイアウトノードが taffy の `node_context_data`
                // に残り続け（`TaffyTree::clear` はこれを消さない）、閉じても解放されない
                // ヒープが行数に比例して積み上がる。折り返しがあるので行高は一定でなく、
                // 高さの実測は GPUI の `list`（可変高さ + 遅延計測）へ任せる
                preview::PreviewContent::Code(lines) => {
                    let count = lines.len();
                    // #1660: 行テキストと行頭は表示行から全行ぶん作るので、10 万行では
                    // 1 フレーム 7.8ms かかる。表示行の版が前のフレームと同じなら使い回す
                    // （打鍵・読み込み・塗りの差し替えのたびに版が進む）
                    let rev = state.content_rev;
                    // 行頭の出どころ: 編集セッションのバッファ（その版）か、無ければ表示行。
                    // 閲覧中の ⌘F はセッションを生やすだけで表示行の版を進めないので、
                    // 版だけを見ると表示行から数えた行頭（CRLF では 1 行 1 バイト短い）が残る
                    let source = self
                        .preview_edits
                        .get(&pane_id)
                        .map(|edit| edit.buffer.version());
                    // 行頭が欠けていれば行テキストも使い回さない（両方を同じ版で揃える）
                    let cached = self
                        .preview_line_cache_rev
                        .get(&pane_id)
                        .copied()
                        .filter(|_| self.preview_line_starts.contains_key(&pane_id));
                    let previous = cached.and_then(|(cached_rev, _)| {
                        Some((self.preview_line_texts.remove(&pane_id)?, cached_rev))
                    });
                    let splice = self
                        .preview_edits
                        .get(&pane_id)
                        .and_then(|edit| edit.line_splice.as_ref());
                    let (texts, reuse) = preview::code_line_texts(previous, rev, splice, lines);
                    line_texts = texts;
                    let same_source = cached.is_some_and(|(_, cached)| cached == source);
                    if reuse != preview::LineTextsReuse::Same || !same_source {
                        // 行頭バイトオフセット（検索ヒットの行内範囲を出すのに要る）。
                        // 検索ヒットは編集バッファのバイト位置なので、**同じ本文**から
                        // 数える（#1650。表示用の行テキストは CR を落としてあるため、
                        // そこから足し上げると CRLF ファイルで 1 行ごとにずれる）。
                        // 編集中はバッファの行頭索引（#1660）をそのまま写す（数え直さない）
                        let starts = match self.preview_edits.get(&pane_id) {
                            Some(edit) => edit.buffer.line_starts().to_vec(),
                            None => {
                                let mut starts = Vec::with_capacity(count);
                                let mut doc_offset: usize = 0;
                                for text in &line_texts {
                                    starts.push(doc_offset);
                                    doc_offset += text.len() + 1; // +1 for '\n'
                                }
                                starts
                            }
                        };
                        self.preview_line_starts.insert(pane_id, starts);
                        self.preview_line_cache_rev.insert(pane_id, (rev, source));
                    }
                    // #2757: 背の高い行の覚えは、行の版・文字サイズ・器の幅が同じ間だけ使う
                    self.renew_row_height_memo(pane_id, (rev, source));
                    // 可視行が自分の枠へ書き込む器。索引は常に文書の行番号。
                    // ここで先に入れておくのが要点で、`list` の item は
                    // このあとの prepaint で自分の枠へ書き込む
                    self.preview_text_layouts.insert(pane_id, vec![None; count]);
                    if !code_virtualized {
                        // A/B 計測とトラブルシュート用の旧挙動（全行を組む）。
                        // 1 行の作り方は仮想化と同じ関数を通すので見た目は完全に一致する
                        self.preview_body_lists.remove(&pane_id);
                        // #1676: 仮想化を切った A/B 経路（#821）は `ListState` を
                        // 持たないので、旧来のスクロールハンドルで同じ行へ飛ばす
                        if let Some(item) = self.preview_pending_reveal.remove(&pane_id) {
                            if count > 0 && !preview_line_reveal_disabled() {
                                self.preview_scroll_handles
                                    .entry(pane_id)
                                    .or_default()
                                    .scroll_to_top_of_item(item.min(count - 1));
                            }
                        }
                        return_all_code_lines(self, pane_id, count, cx)
                    } else {
                        let list_state =
                            self.preview_body_list_state(pane_id, PreviewBodyKind::Code, count);
                        let app = cx.entity().downgrade();
                        vec![
                            gpui::list(list_state, move |ix, _window, cx| {
                                let Some(app) = app.upgrade() else {
                                    return div().into_any_element();
                                };
                                app.update(cx, |app, cx| {
                                    app.render_preview_code_line(pane_id, ix, cx)
                                })
                            })
                            .with_sizing_behavior(gpui::ListSizingBehavior::Auto)
                            .py(px(PREVIEW_BODY_PADDING))
                            .flex_1()
                            .into_any_element(),
                            follow_recheck_canvas(pane_id, cx),
                        ]
                    }
                }
                // #826: Markdown も**可視ブロックだけ**を組む（機序はコードと同じ。
                // 全ブロックの element を毎フレーム作ると 1 フレームぶんの測定
                // レイアウトノードが taffy に居座り、閉じても戻らない）。
                // ブロック高さは表・コードブロック・折り返しで不定なので、
                // 高さの実測は `list`（可変高さ + 遅延計測）へ任せる
                preview::PreviewContent::Markdown(blocks) => {
                    // #656: 表は 1 ブロックの中に複数の選択行（セル）を持つので、
                    // 行番号はブロック番号とは別に数える。要素は 1 ブロック = 1 個を
                    // 保つ（目次ジャンプ #232 がブロック番号で子要素を指すため）
                    //
                    // ここでは**要素を作らず**、行テキスト・行頭オフセット・ブロック索引
                    // だけを 1 パスで作る（文字列の連結だけなので taffy ノードは増えない）。
                    // これが選択・コピー・リンク・検索の座標系の正で、可視ブロックの
                    // 組み立て（`render_preview_md_block`）はここから引く
                    let count = blocks.len();
                    let mut doc_offset: usize = 0;
                    let mut line_index: usize = 0;
                    let mut code_blocks: usize = 0;
                    let mut starts: Vec<usize> = Vec::new();
                    let mut index: Vec<MdBlockIndex> = Vec::with_capacity(count);
                    for block in blocks.iter() {
                        let texts = md_block_line_texts(block);
                        let code_index =
                            matches!(block.kind, preview::MdBlockKind::CodeBlock { .. }).then(
                                || {
                                    code_blocks += 1;
                                    code_blocks - 1
                                },
                            );
                        index.push(MdBlockIndex {
                            first_line: line_index,
                            line_count: texts.len(),
                            code_index,
                        });
                        for text in texts {
                            starts.push(doc_offset);
                            doc_offset += text.len() + 1; // +1 for '\n'
                            line_index += 1;
                            line_texts.push(text);
                        }
                    }
                    self.preview_line_starts.insert(pane_id, starts);
                    // #1660: md は毎フレーム組み直すので、コードの使い回しの印を残さない
                    self.preview_line_cache_rev.remove(&pane_id);
                    self.preview_md_block_index.insert(pane_id, index);
                    // 可視ブロックが自分の枠へ書き込む器。索引は常に文書の行番号
                    self.preview_text_layouts
                        .insert(pane_id, vec![None; line_index]);
                    // 当たり判定は「render とまったく同じ並び」でなければ索引が
                    // 食い違うので、CLI / MCP 一覧と同じ純関数から作る（#680）
                    md_link_hits = Some(md_document_links(blocks));
                    if !md_virtualized {
                        // A/B 計測とトラブルシュート用の旧挙動（全ブロックを組む）。
                        // 1 ブロックの作り方は仮想化と同じ関数を通すので見た目は一致する
                        self.preview_body_lists.remove(&pane_id);
                        return_all_md_blocks(self, pane_id, count, cx)
                    } else {
                        let list_state =
                            self.preview_body_list_state(pane_id, PreviewBodyKind::Markdown, count);
                        // #1661: 編集を抜けた直後は、編集中に見ていた節の見出しから描く
                        if let Some(heading) = self.preview_md_resume_heading.remove(&pane_id) {
                            let block = self.previews.get(&pane_id).and_then(|p| {
                                match p.outline.items.get(heading)?.target {
                                    tako_core::PreviewOutlineTarget::MarkdownBlock { block } => {
                                        Some(block)
                                    }
                                    _ => None,
                                }
                            });
                            if let Some(block) = block.filter(|_| count > 0) {
                                list_state.scroll_to(gpui::ListOffset {
                                    item_ix: block.min(count - 1),
                                    offset_in_item: px(0.0),
                                });
                            }
                        }
                        let app = cx.entity().downgrade();
                        vec![gpui::list(list_state, move |ix, _window, cx| {
                            let Some(app) = app.upgrade() else {
                                return div().into_any_element();
                            };
                            app.update(cx, |app, cx| app.render_preview_md_block(pane_id, ix, cx))
                        })
                        .with_sizing_behavior(gpui::ListSizingBehavior::Auto)
                        .py(px(PREVIEW_BODY_PADDING))
                        .flex_1()
                        .into_any_element()]
                    }
                }
                preview::PreviewContent::Image(_) => {
                    // Issue #168: Image はキャッシュ済み（ensure_preview_image_cache）
                    let image = self
                        .preview_image_cache
                        .get(&pane_id)
                        .and_then(|c| c.images.first())
                        .and_then(|i| i.as_ref().map(|cached| cached.image.clone()));
                    match image {
                        Some(image) => {
                            let scaled_width = viewport_width * preview_zoom;
                            let scaled_height = viewport_height * preview_zoom;
                            let canvas_width = viewport_width.max(scaled_width);
                            let canvas_height = viewport_height.max(scaled_height);
                            vec![div()
                                .flex_none()
                                .w(px(canvas_width))
                                .h(px(canvas_height))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    gpui::img(image)
                                        .object_fit(gpui::ObjectFit::Contain)
                                        .w(px(scaled_width))
                                        .h(px(scaled_height)),
                                )
                                .into_any_element()]
                        }
                        None => Vec::new(),
                    }
                }
                preview::PreviewContent::Pdf(data) => {
                    // テキスト行を line_texts に登録（選択テキスト抽出用）
                    let mut global_line_idx: usize = 0;
                    for page_lines in &data.text_layers {
                        for tl in page_lines {
                            line_texts.push(tl.text.clone());
                            global_line_idx += 1;
                        }
                    }
                    let _ = global_line_idx;

                    let mut line_offset: usize = 0;
                    // Issue #168: ページ画像とテキストレイヤは ensure_preview_image_cache が
                    // 構築済み。ここでは Arc clone だけ行う（旧実装は毎フレーム全ページの
                    // PNG clone + Image::from_bytes のフルハッシュで p50 96ms/frame だった）
                    let empty_cache = PreviewImageCache {
                        key: PreviewImageCacheKey::Original(PathBuf::new()),
                        images: Vec::new(),
                        text_layers: Vec::new(),
                    };
                    let cache = self
                        .preview_image_cache
                        .get(&pane_id)
                        .unwrap_or(&empty_cache);
                    data.pages
                        .iter()
                        .enumerate()
                        // 描画に失敗した空ページだけ外す。裏で手放したページ（#2009）は
                        // 同じ寸法の空白で並びに残し、再ラスタが戻るまでの位置を保つ
                        .filter(|(i, _)| data.page_in_layout(*i))
                        .map(|(i, _)| {
                            // ensure_preview_image_cache 直後なので None は起きない想定
                            // （防御: 欠損時は空要素を返し、次フレームの再構築に任せる）
                            let image = cache
                                .images
                                .get(i)
                                .and_then(|img| img.as_ref().map(|cached| cached.image.clone()));
                            let page_text_lines = data.text_layers.get(i);
                            let page_size =
                                data.page_sizes.get(i).copied().unwrap_or([612.0, 792.0]);
                            let page_line_offset = line_offset;
                            let n_lines = page_text_lines.map(|l| l.len()).unwrap_or(0);
                            line_offset += n_lines;

                            let entity = cx.entity().downgrade();
                            let text_lines_for_canvas: std::sync::Arc<Vec<preview::PdfTextLine>> =
                                cache.text_layers.get(i).cloned().unwrap_or_default();
                            let pdf_w = page_size[0];
                            let pdf_h = page_size[1];
                            let scaled_page_width = viewport_width * preview_zoom;
                            let scaled_page_height = if pdf_w > 0.0 {
                                scaled_page_width * (pdf_h / pdf_w) as f32
                            } else {
                                scaled_page_width
                            };
                            let page_canvas_width = viewport_width.max(scaled_page_width);

                            let page_index = i;
                            let hovered_link_bbox: Option<[f64; 4]> = self
                                .preview_pdf_hovered_link
                                .filter(|(pid, _)| *pid == pane_id)
                                .and_then(|(_, link_idx)| data.links.links.get(link_idx))
                                .filter(|link| link.page_index == i)
                                .map(|link| link.bbox);
                            let link_accent = theme.accent;
                            let overlay = canvas(
                                |_, _, _| (),
                                move |bounds, _, window, cx| {
                                    let img_w = f32::from(bounds.size.width) as f64;
                                    let img_h = f32::from(bounds.size.height) as f64;
                                    if img_w <= 0.0 || img_h <= 0.0 {
                                        return;
                                    }
                                    let has_text = !text_lines_for_canvas.is_empty();
                                    let page_line_bounds: Vec<Bounds<Pixels>> = if has_text {
                                        text_lines_for_canvas
                                            .iter()
                                            .map(|line| {
                                                pdf_box_to_screen(line.bbox, [pdf_w, pdf_h], bounds)
                                            })
                                            .collect()
                                    } else {
                                        Vec::new()
                                    };
                                    let page_char_bounds: Vec<Vec<Bounds<Pixels>>> = if has_text {
                                        text_lines_for_canvas
                                            .iter()
                                            .map(|tl| {
                                                tl.char_boxes
                                                    .iter()
                                                    .map(|ch| {
                                                        pdf_box_to_screen(
                                                            ch.bbox,
                                                            [pdf_w, pdf_h],
                                                            bounds,
                                                        )
                                                    })
                                                    .collect()
                                            })
                                            .collect()
                                    } else {
                                        Vec::new()
                                    };

                                    if let Some(e) = entity.upgrade() {
                                        cx.defer(move |cx| {
                                            e.update(cx, |app, cx| {
                                                app.preview_pdf_page_image_bounds
                                                    .entry(pane_id)
                                                    .or_default()
                                                    .insert(page_index, bounds);

                                                if has_text {
                                                    let lines = app
                                                        .preview_line_bounds
                                                        .entry(pane_id)
                                                        .or_default();
                                                    for (j, line_bounds) in
                                                        page_line_bounds.iter().enumerate()
                                                    {
                                                        let idx = page_line_offset + j;
                                                        if lines.len() <= idx {
                                                            lines
                                                                .resize(idx + 1, Bounds::default());
                                                        }
                                                        lines[idx] = *line_bounds;
                                                    }

                                                    let chars = app
                                                        .preview_pdf_char_bounds
                                                        .entry(pane_id)
                                                        .or_default();
                                                    let mut changed = false;
                                                    for (j, line_bounds) in
                                                        page_char_bounds.iter().enumerate()
                                                    {
                                                        let idx = page_line_offset + j;
                                                        if chars.len() <= idx {
                                                            chars.resize(idx + 1, Vec::new());
                                                        }
                                                        if chars[idx] != *line_bounds {
                                                            chars[idx] = line_bounds.clone();
                                                            changed = true;
                                                        }
                                                    }
                                                    if changed {
                                                        cx.notify();
                                                    }
                                                }
                                            });
                                        });
                                    }

                                    // ホバー中リンクの下線ハイライト描画（#315）
                                    if let Some(bbox) = hovered_link_bbox {
                                        let link_bounds =
                                            pdf_box_to_screen(bbox, [pdf_w, pdf_h], bounds);
                                        let underline_h = px(2.0);
                                        let underline = Bounds {
                                            origin: point(
                                                link_bounds.origin.x,
                                                link_bounds.origin.y + link_bounds.size.height
                                                    - underline_h,
                                            ),
                                            size: gpui::size(link_bounds.size.width, underline_h),
                                        };
                                        window.paint_quad(fill(underline, hsla(link_accent)));
                                    }
                                },
                            )
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full();

                            let mut surface = div()
                                .relative()
                                .w(px(scaled_page_width))
                                .h(px(scaled_page_height))
                                .bg(hsla(theme.background));
                            if let Some(image) = image {
                                surface = surface
                                    .child(
                                        gpui::img(image)
                                            .object_fit(gpui::ObjectFit::Contain)
                                            .size_full(),
                                    )
                                    .child(overlay);
                            }

                            div()
                                .flex()
                                .flex_col()
                                .items_center()
                                .flex_none()
                                .w(px(page_canvas_width))
                                .pb_2()
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(hsla_alpha(theme.tab_inactive_foreground, 0.6))
                                        .pb_1()
                                        .child(SharedString::from(format!(
                                            "— {} / {} —",
                                            i + 1,
                                            data.total_pages
                                        ))),
                                )
                                .child(surface)
                                .into_any_element()
                        })
                        .collect()
                }
                preview::PreviewContent::Video(data) => {
                    let mut elements: Vec<gpui::AnyElement> = Vec::new();

                    if let Some(player) = self.video_players.get(&pane_id) {
                        // AVFoundation プレイヤー起動中: キャッシュ済みフレームを表示
                        let gen = player.frame_gen;
                        let need_update = match self.video_frame_cache.get(&pane_id) {
                            Some((cached_gen, _)) => *cached_gen != gen,
                            None => true,
                        };
                        if need_update && !player.current_bgra.is_empty() {
                            let w = player.width;
                            let h = player.height;
                            if let Some(rgba_img) =
                                image::RgbaImage::from_raw(w, h, player.current_bgra.clone())
                            {
                                let frame = image::Frame::new(rgba_img);
                                let render =
                                    std::sync::Arc::new(gpui::RenderImage::new(vec![frame]));
                                if let Some((_, old)) =
                                    self.video_frame_cache.insert(pane_id, (gen, render))
                                {
                                    self.pending_video_frame_evictions.push(old);
                                }
                            }
                        }
                        if let Some((_, ref frame_image)) = self.video_frame_cache.get(&pane_id) {
                            let frame_image = frame_image.clone();
                            elements.push(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        gpui::img(frame_image)
                                            .object_fit(gpui::ObjectFit::Contain)
                                            .max_w_full()
                                            .flex_1(),
                                    )
                                    .into_any_element(),
                            );
                        }
                        let is_playing = player.state == video_player::PlaybackState::Playing;
                        let current_time = player.current_time;
                        let duration = player.duration;
                        let current_rate = player.rate;

                        let time_label: SharedString = format!(
                            "{} / {}",
                            video_player::time_label(current_time),
                            video_player::time_label(duration)
                        )
                        .into();
                        let progress_frac = video_player::progress_fraction(current_time, duration);

                        let is_muted = player.muted;
                        let is_looping = player.looping;
                        // ツールチップの実効幅（時刻表記 + 左右パディング）。
                        // バーからはみ出さないようにこの幅でクランプする
                        let tooltip_width = 44.0;
                        let seek_bar_width = self
                            .video_seek_bar_bounds
                            .get(&pane_id)
                            .map(|b| f32::from(b.size.width))
                            .unwrap_or(0.0);

                        // ホバー時刻ツールチップ
                        let hover_tooltip = self
                            .video_seek_hover
                            .filter(|&(pid, _, _)| pid == pane_id)
                            .map(|(_, hover_sec, hover_x)| {
                                let label: SharedString =
                                    video_player::time_label(hover_sec).into();
                                div()
                                    .absolute()
                                    .bottom(px(16.0))
                                    .left(px(video_player::tooltip_left(
                                        hover_x,
                                        seek_bar_width,
                                        tooltip_width,
                                    )))
                                    .px(px(4.0))
                                    .py(px(1.0))
                                    .rounded(px(3.0))
                                    .bg(hsla_alpha(theme.background, 0.95))
                                    .border_1()
                                    .border_color(hsla_alpha(theme.foreground, 0.3))
                                    .text_size(px(11.0))
                                    .text_color(hsla(theme.foreground))
                                    .child(label)
                            });

                        // シークバー（クリック + ドラッグ対応 + つまみノブ + ホバー時刻）
                        let mut seek_bar = div()
                            .id(("video-seek", pane_id.as_u64()))
                            .relative()
                            .flex_1()
                            .h(px(14.0))
                            // つまみは端で半分はみ出す。左右に逃がし幅を確保して
                            // 隣のボタン・時刻表示に重ならないようにする
                            .mx(px(6.0))
                            .cursor_pointer()
                            .child(
                                div()
                                    .absolute()
                                    .left_0()
                                    .right_0()
                                    .top(px(4.0))
                                    .h(px(6.0))
                                    .rounded(px(3.0))
                                    .bg(hsla_alpha(theme.foreground, 0.2))
                                    .child(
                                        // 再生済み部分。つまみはこの子要素の
                                        // 右端に置き、塗りの先端とズレないようにする
                                        div()
                                            .relative()
                                            .h_full()
                                            .rounded(px(3.0))
                                            .bg(hsla(theme.ansi[4]))
                                            .w(relative(progress_frac))
                                            .child(
                                                div()
                                                    .absolute()
                                                    .top(px(-3.0))
                                                    .right(px(-6.0))
                                                    .w(px(12.0))
                                                    .h(px(12.0))
                                                    .rounded_full()
                                                    .bg(hsla(theme.ansi[4])),
                                            ),
                                    ),
                            )
                            .child({
                                let entity = cx.entity().downgrade();
                                canvas(
                                    |_, _, _| (),
                                    move |bounds, _, _, cx| {
                                        if let Some(e) = entity.upgrade() {
                                            e.update(cx, |app, _| {
                                                app.video_seek_bar_bounds.insert(pane_id, bounds);
                                            });
                                        }
                                    },
                                )
                                .absolute()
                                .size_full()
                            })
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                    // 押した時点で正確シーク。以後の移動は粗い
                                    // シークで追従し、離した位置で再度正確に合わせる
                                    this.video_seek_dragging = Some(pane_id);
                                    this.video_seek_to_position(pane_id, ev.position, true, cx);
                                    this.video_seek_update_hover(pane_id, ev.position, cx);
                                }),
                            )
                            .on_mouse_up(
                                gpui::MouseButton::Left,
                                cx.listener(move |this, ev: &gpui::MouseUpEvent, _, cx| {
                                    this.video_seek_end_drag(Some(ev.position), cx);
                                }),
                            )
                            .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| {
                                if this.video_seek_dragging == Some(pane_id) {
                                    this.video_seek_by_drag(pane_id, ev.position, cx);
                                }
                                this.video_seek_update_hover(pane_id, ev.position, cx);
                            }))
                            .on_mouse_up_out(
                                gpui::MouseButton::Left,
                                cx.listener(move |this, ev: &gpui::MouseUpEvent, _, cx| {
                                    this.video_seek_end_drag(Some(ev.position), cx);
                                }),
                            );
                        if let Some(tooltip) = hover_tooltip {
                            seek_bar = seek_bar.child(tooltip);
                        }

                        // 再生速度ボタン
                        let rates: &[(f32, &str)] =
                            &[(0.5, "0.5x"), (1.0, "1x"), (1.5, "1.5x"), (2.0, "2x")];
                        let speed_buttons =
                            div()
                                .flex()
                                .items_center()
                                .gap(px(2.0))
                                .children(rates.iter().map(|&(rate, label)| {
                                    let is_active = (current_rate - rate).abs() < 0.01;
                                    div()
                                        .id((
                                            "video-rate",
                                            pane_id.as_u64() * 100 + (rate * 10.0) as u64,
                                        ))
                                        .cursor_pointer()
                                        .px(px(4.0))
                                        .py(px(1.0))
                                        .rounded(px(3.0))
                                        .text_size(px(11.0))
                                        .when(is_active, |d| {
                                            d.bg(hsla(theme.ansi[4]))
                                                .text_color(hsla(theme.background))
                                        })
                                        .when(!is_active, |d| {
                                            d.text_color(hsla_alpha(theme.foreground, 0.6))
                                                .hover(|s| s.bg(hsla_alpha(theme.foreground, 0.1)))
                                        })
                                        .child(SharedString::from(label))
                                        .on_click(cx.listener(
                                            move |this, _ev: &gpui::ClickEvent, _, cx| {
                                                if let Some(p) =
                                                    this.video_players.get_mut(&pane_id)
                                                {
                                                    p.set_rate(rate);
                                                    cx.notify();
                                                }
                                            },
                                        ))
                                        .into_any_element()
                                }));

                        // ミュートボタン（絵文字全廃 #217: SVG）
                        let mute_btn = div()
                            .id(("video-mute", pane_id.as_u64()))
                            .cursor_pointer()
                            .px(px(2.0))
                            .py(px(2.0))
                            .rounded(px(3.0))
                            .hover(|s| s.bg(hsla_alpha(theme.foreground, 0.1)))
                            .child(
                                svg()
                                    .path(if is_muted {
                                        crate::file_icons::ui_icon::VOLUME_OFF
                                    } else {
                                        crate::file_icons::ui_icon::VOLUME_ON
                                    })
                                    .w(px(14.0))
                                    .h(px(14.0))
                                    .text_color(hsla_alpha(theme.foreground, 0.8)),
                            )
                            .on_click(cx.listener(move |this, _ev: &gpui::ClickEvent, _, cx| {
                                if let Some(p) = this.video_players.get_mut(&pane_id) {
                                    p.toggle_mute();
                                    cx.notify();
                                }
                            }));

                        // ループトグルボタン
                        let loop_btn = div()
                            .id(("video-loop", pane_id.as_u64()))
                            .cursor_pointer()
                            .text_size(px(11.0))
                            .px(px(4.0))
                            .py(px(1.0))
                            .rounded(px(3.0))
                            .when(is_looping, |d| {
                                d.bg(hsla(theme.ansi[4])).text_color(hsla(theme.background))
                            })
                            .when(!is_looping, |d| {
                                d.text_color(hsla_alpha(theme.foreground, 0.6))
                                    .hover(|s| s.bg(hsla_alpha(theme.foreground, 0.1)))
                            })
                            .child(
                                svg()
                                    .path(crate::file_icons::ui_icon::LOOP_REPEAT)
                                    .w(px(13.0))
                                    .h(px(13.0))
                                    .text_color(if is_looping {
                                        hsla(theme.background)
                                    } else {
                                        hsla_alpha(theme.foreground, 0.7)
                                    }),
                            )
                            .on_click(cx.listener(move |this, _ev: &gpui::ClickEvent, _, cx| {
                                if let Some(p) = this.video_players.get_mut(&pane_id) {
                                    p.toggle_loop();
                                    cx.notify();
                                }
                            }));

                        // コントロールバー: 再生/一時停止 + シークバー + 時間 + 速度 + ミュート + ループ
                        elements.push(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .px_2()
                                .py_1()
                                .bg(hsla_alpha(theme.background, 0.9))
                                .child(
                                    div()
                                        .id(("video-toggle", pane_id.as_u64()))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .w(px(20.0))
                                        .h(px(20.0))
                                        .rounded(px(3.0))
                                        .hover(|s| s.bg(hsla_alpha(theme.foreground, 0.1)))
                                        .child(
                                            svg()
                                                .path(if is_playing {
                                                    crate::file_icons::ui_icon::PAUSE
                                                } else {
                                                    crate::file_icons::ui_icon::PLAY
                                                })
                                                .w(px(14.0))
                                                .h(px(14.0))
                                                .text_color(hsla_alpha(theme.foreground, 0.85)),
                                        )
                                        .on_click(cx.listener(
                                            move |this, _ev: &gpui::ClickEvent, _, cx| {
                                                if let Some(p) =
                                                    this.video_players.get_mut(&pane_id)
                                                {
                                                    p.toggle();
                                                    this.ensure_video_ticker(cx);
                                                    cx.notify();
                                                }
                                            },
                                        )),
                                )
                                .child(seek_bar)
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .text_color(hsla_alpha(theme.foreground, 0.7))
                                        .child(time_label),
                                )
                                .child(speed_buttons)
                                .child(mute_btn)
                                .child(loop_btn)
                                .into_any_element(),
                        );
                    } else {
                        // プレイヤー未起動: ffmpeg サムネイル + 再生ボタン + メタ情報
                        if let Some(image) = self
                            .preview_image_cache
                            .get(&pane_id)
                            .and_then(|c| c.images.first())
                            .and_then(|i| i.as_ref().map(|cached| cached.image.clone()))
                        {
                            // Issue #168: サムネもキャッシュ済み Arc を使う（毎フレームの
                            // from_bytes ハッシュ計算を避ける）
                            elements.push(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .relative()
                                    .p_2()
                                    .child(
                                        gpui::img(image)
                                            .object_fit(gpui::ObjectFit::Contain)
                                            .max_w_full()
                                            .max_h(px(400.0)),
                                    )
                                    .into_any_element(),
                            );
                        }
                        // 再生ボタン
                        elements.push(
                            div()
                                .flex()
                                .justify_center()
                                .p_2()
                                .child(
                                    div()
                                        .id(("video-play", pane_id.as_u64()))
                                        .cursor_pointer()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap_1p5()
                                        .px_4()
                                        .py_1()
                                        .rounded(px(6.0))
                                        .bg(hsla(theme.ansi[4]))
                                        .text_color(hsla(theme.background))
                                        .text_size(px(14.0))
                                        // #1536: 再生の印。絵文字（U+25B6）を異体字
                                        // セレクタでテキスト表示へ倒す書き方をやめ、SVG で描く
                                        .child(
                                            svg()
                                                .path(crate::file_icons::ui_icon::PLAY)
                                                .w(px(12.0))
                                                .h(px(12.0))
                                                .flex_none()
                                                .text_color(hsla(theme.background)),
                                        )
                                        .child(SharedString::from(
                                            crate::ui_text::preview::video_play(),
                                        ))
                                        .on_click(cx.listener(
                                            move |this, _ev: &gpui::ClickEvent, _, cx| {
                                                this.start_video_player(pane_id, cx);
                                            },
                                        )),
                                )
                                .into_any_element(),
                        );
                        // メタ情報
                        let mut info_lines = Vec::new();
                        if let Some((w, h)) = data.resolution {
                            info_lines.push(crate::ui_text::preview::video_resolution(w, h));
                        }
                        if let Some(dur) = data.duration {
                            let mins = dur as u64 / 60;
                            let secs = dur as u64 % 60;
                            info_lines.push(crate::ui_text::preview::video_duration(mins, secs));
                        }
                        if let Some(codec) = &data.codec {
                            info_lines.push(crate::ui_text::preview::video_codec(codec));
                        }
                        let size_mb = data.file_size as f64 / 1_000_000.0;
                        if size_mb >= 1.0 {
                            info_lines.push(crate::ui_text::preview::video_size_mb(size_mb));
                        } else {
                            info_lines.push(crate::ui_text::preview::video_size_kb(
                                data.file_size as f64 / 1_000.0,
                            ));
                        }
                        elements.push(
                            div()
                                .p_2()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .text_size(px(13.0))
                                .text_color(hsla_alpha(theme.foreground, 0.8))
                                .children(info_lines.into_iter().map(|line| {
                                    div().child(SharedString::from(line)).into_any_element()
                                }))
                                .into_any_element(),
                        );
                    }
                    elements
                }
                preview::PreviewContent::Loading => vec![div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .p_2()
                    .text_color(hsla_alpha(theme.foreground, 0.6))
                    .child(SharedString::from(crate::ui_text::preview::loading()))
                    .into_any_element()],
                preview::PreviewContent::Error(message) => vec![div()
                    .p_2()
                    .text_color(hsla(theme.red))
                    .child(SharedString::from(message.clone()))
                    .into_any_element()],
            }
        };

        div()
            .id(("pane", pane_id.as_u64()))
            // #786: 配置は `PaneBody` を包む cached ビューのスタイルが持つ
            .relative()
            .size_full()
            .bg(rgba(theme.background))
            .border(px(PANE_BORDER))
            .rounded(px(7.0))
            .border_color(if focused {
                hsla(theme.accent)
            } else {
                hsla(theme.border_default)
            })
            .when(focused, |d| {
                d.shadow(vec![
                    BoxShadow {
                        color: hsla_alpha(theme.accent, 0.25),
                        offset: point(px(0.), px(0.)),
                        blur_radius: px(0.),
                        spread_radius: px(1.),
                        inset: false,
                    },
                    BoxShadow {
                        color: gpui::hsla(0., 0., 0., 0.35),
                        offset: point(px(0.), px(8.)),
                        blur_radius: px(24.),
                        spread_radius: px(0.),
                        inset: false,
                    },
                ])
            })
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    let _ = this.workspace.active_tab_mut().tree_mut().focus(pane_id);
                    cx.notify();
                }),
            )
            .child({
                // #185: プレビューヘッダ — × を右側に統一 + パス中間省略 + 省略制御
                let preview_w = f32::from(area.size.width);
                let phv = tako_core::PreviewHeaderVisibility::from_width(preview_w);
                let path_max = ((preview_w / 8.0) as usize).clamp(12, 60);
                let path_short = tako_core::truncate_path_middle(&path_label, path_max);
                div()
                    .id(("preview-titlebar", pane_id.as_u64()))
                    .h(px(PANE_TITLE_BAR))
                    .flex_none()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .px(px(8.0))
                    .bg(rgba(if focused {
                        theme.surface_2
                    } else {
                        theme.surface_0
                    }))
                    .border_b_1()
                    .border_color(hsla(if focused {
                        theme.border_default
                    } else {
                        theme.border_subtle
                    }))
                    .text_size(px(11.0))
                    .text_color(hsla(theme.tab_inactive_foreground))
                    .cursor(CursorStyle::OpenHand)
                    .on_drag(
                        PaneDrag { pane: pane_id },
                        self.drag_ghost_builder(DragKind::Pane, truncate_chars(&file_name, 24), cx),
                    )
                    // #185: プレビューヘッダ右クリックメニュー
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.pane_context_menu = Some(PaneContextMenu {
                                pane: pane_id,
                                kind: PaneContextKind::Preview,
                                position: event.position,
                                // プレビューにエージェントは居ない（#1067 の再起動は対象外）
                                restart_modes: Vec::new(),
                                // ヘッダは位置を持たない（LSP の項目は本文の右クリックだけ = #1684）
                                lsp: None,
                            });
                            cx.notify();
                        }),
                    )
                    // 左コンテナ: ファイル情報
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(5.0))
                            .when(phv.file_icon, |d| {
                                d.child(
                                    svg()
                                        .path(match mode {
                                            preview::PreviewMode::Image => {
                                                "icons/file_icons/image.svg"
                                            }
                                            preview::PreviewMode::Pdf => {
                                                "icons/file_icons/book.svg"
                                            }
                                            _ => crate::file_icons::ui_icon::FILE_GENERIC,
                                        })
                                        .w(px(13.0))
                                        .h(px(13.0))
                                        .flex_none()
                                        .text_color(hsla(theme.text_tertiary)),
                                )
                            })
                            .when(phv.file_name, |d| {
                                d.child(
                                    div()
                                        .min_w(px(0.0))
                                        // #1944: 言語サーバの状態が出ているときはファイル名を縮めない
                                        // （1 px でも縮むと省略記号が付く。状態とパスが先に譲る）
                                        // #3200: SSH 先への保存の状態が出ていれば、それが先に読めるよう縮める
                                        .when(lsp_badge_shown && !remote_save_shown, |d| {
                                            d.flex_shrink_0()
                                        })
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .text_color(if focused {
                                            hsla(theme.foreground)
                                        } else {
                                            hsla(theme.tab_inactive_foreground)
                                        })
                                        .child(SharedString::from({
                                            // #1659: 競合は自動保存の設定によらず出す
                                            // （undo / redo が `save_status` を消しても残る）
                                            let suffix = if conflict.is_some() {
                                                crate::ui_text::preview::conflict_suffix()
                                            } else if autosave {
                                                match &save_status {
                                                    Some(preview::SaveStatus::Saved) => {
                                                        crate::ui_text::preview::saved_suffix()
                                                    }
                                                    Some(preview::SaveStatus::Conflict) => {
                                                        crate::ui_text::preview::conflict_suffix()
                                                    }
                                                    Some(preview::SaveStatus::Error(_)) => {
                                                        crate::ui_text::preview::error_suffix()
                                                    }
                                                    None if dirty => " \u{25CF}",
                                                    None => "",
                                                }
                                            } else if dirty {
                                                " \u{25CF}"
                                            } else {
                                                ""
                                            };
                                            format!("{}{suffix}", truncate_chars(&file_name, 36))
                                        })),
                                )
                            })
                            .children(remote_save.into_iter().flat_map(|badge| {
                                crate::remote_save_ui::render_remote_save_badge(
                                    badge, pane_id, preview_w, &theme,
                                )
                            }))
                            .when(phv.path_label, |d| {
                                d.child(
                                    div()
                                        .min_w(px(0.0))
                                        // #1944: 言語サーバの状態が出ているときはパスから先に譲る
                                        // （ファイル名 > 状態 > パス の順で残す）
                                        .flex_shrink(if lsp_badge_shown || remote_save_shown {
                                            50.0
                                        } else {
                                            1.0
                                        })
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .text_color(hsla_alpha(theme.tab_inactive_foreground, 0.6))
                                        .text_size(px(10.0))
                                        .child(SharedString::from(path_short)),
                                )
                            })
                            .children(edit_message.map(|message| {
                                div()
                                    .flex_none()
                                    .text_size(px(10.0))
                                    .text_color(hsla(if dirty {
                                        theme.yellow
                                    } else {
                                        theme.green
                                    }))
                                    .child(SharedString::from(truncate_chars(&message, 36)))
                            }))
                            .children(lsp_badge.map(|(message, tone)| {
                                let busy = tone == crate::lsp_status_ui::BadgeTone::Busy;
                                // パス（重み 50）の次に譲る（ファイル名 > 状態 > パス）
                                div()
                                    .id(("preview-lsp-badge", pane_id.as_u64()))
                                    .min_w(px(0.0))
                                    .max_w(px(320.0))
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .text_size(px(10.0))
                                    .text_color(if busy {
                                        hsla(theme.accent)
                                    } else {
                                        hsla_alpha(theme.tab_inactive_foreground, 0.7)
                                    })
                                    .child(SharedString::from(message))
                            }))
                            .children(goto_status.map(|(message, is_error)| {
                                div()
                                    .id(("preview-goto-status", pane_id.as_u64()))
                                    .flex_none()
                                    .max_w(px(260.0))
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .text_size(px(10.0))
                                    .text_color(hsla(if is_error {
                                        theme.yellow
                                    } else {
                                        theme.accent
                                    }))
                                    .child(SharedString::from(message))
                            }))
                            .when(phv.page_info, |d| {
                                d.children(pdf_info.map(|(current, total)| {
                                    div()
                                        .id(("preview-page-picker", pane_id.as_u64()))
                                        .flex_none()
                                        .px_1()
                                        .rounded_sm()
                                        .cursor_pointer()
                                        .text_size(px(11.0))
                                        .text_color(hsla_alpha(theme.tab_inactive_foreground, 0.6))
                                        .hover(|d| d.bg(rgba(theme.surface_hover)))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|_, _: &MouseDownEvent, _, cx| {
                                                cx.stop_propagation()
                                            }),
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.preview_navigation_panel =
                                                if this.preview_navigation_panel
                                                    == Some((
                                                        pane_id,
                                                        PreviewNavigationPanel::Pages,
                                                    ))
                                                {
                                                    None
                                                } else {
                                                    Some((
                                                        pane_id,
                                                        PreviewNavigationPanel::Pages,
                                                    ))
                                                };
                                            cx.notify();
                                        }))
                                        .child(SharedString::from(format!("{current} / {total}")))
                                }))
                            }),
                    )
                    // 右コンテナ: 操作ボタン（常に表示）
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(4.0))
                            .when(outline_available, |d| {
                                d.child(
                                    div()
                                        .id(("preview-outline-toggle", pane_id.as_u64()))
                                        .relative()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(3.0))
                                        .px_1()
                                        .rounded_sm()
                                        .cursor_pointer()
                                        .text_color(hsla(theme.accent))
                                        .hover(|d| {
                                            d.bg(rgba_alpha(theme.tab_active_background, 0.8))
                                        })
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|_, _: &MouseDownEvent, _, cx| {
                                                cx.stop_propagation()
                                            }),
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.preview_navigation_panel =
                                                if this.preview_navigation_panel
                                                    == Some((
                                                        pane_id,
                                                        PreviewNavigationPanel::Outline,
                                                    ))
                                                {
                                                    None
                                                } else {
                                                    Some((
                                                        pane_id,
                                                        PreviewNavigationPanel::Outline,
                                                    ))
                                                };
                                            cx.notify();
                                        }))
                                        .child(
                                            svg()
                                                .path("icons/file_icons/book.svg")
                                                .w(px(12.0))
                                                .h(px(12.0))
                                                .text_color(hsla(theme.accent)),
                                        )
                                        .child(crate::ui_text::preview::outline_button())
                                        .child(
                                            svg()
                                                .path(crate::file_icons::ui_icon::CHEVRON_DOWN)
                                                .w(px(9.0))
                                                .h(px(9.0))
                                                .text_color(hsla(theme.text_tertiary)),
                                        )
                                        // #1661: visual-test が実マウスで押す実矩形
                                        .child(crate::tab_shape::probe_canvas(
                                            self.panel_click_probe_bounds.clone(),
                                            format!("preview-outline-toggle-{}", pane_id.as_u64()),
                                        )),
                                )
                            })
                            .when(zoomable, |d| {
                                let zoom_out_pane = pane_id;
                                let zoom_in_pane = pane_id;
                                let reset_pane = pane_id;
                                d.child(
                                    div()
                                        .flex_none()
                                        .flex()
                                        .items_center()
                                        .gap(px(2.0))
                                        .rounded_sm()
                                        .border_1()
                                        .border_color(hsla(theme.border_subtle))
                                        .child(
                                            div()
                                                .id(("preview-zoom-out", pane_id.as_u64()))
                                                .p(px(3.0))
                                                .cursor_pointer()
                                                .hover(|d| d.bg(rgba(theme.surface_hover)))
                                                .child(
                                                    svg()
                                                        .path(crate::file_icons::ui_icon::MINUS)
                                                        .w(px(10.0))
                                                        .h(px(10.0))
                                                        .text_color(hsla(theme.text_secondary)),
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let current = this
                                                        .preview_views
                                                        .get(&zoom_out_pane)
                                                        .copied()
                                                        .unwrap_or_default()
                                                        .zoom;
                                                    this.set_preview_zoom_about(
                                                        zoom_out_pane,
                                                        current / tako_core::PREVIEW_ZOOM_STEP,
                                                        None,
                                                        cx,
                                                    );
                                                })),
                                        )
                                        .child(
                                            div()
                                                .id(("preview-zoom-reset", pane_id.as_u64()))
                                                .px(px(3.0))
                                                .cursor_pointer()
                                                .text_size(px(10.0))
                                                .text_color(hsla(theme.text_secondary))
                                                .child(SharedString::from(format!(
                                                    "{}%",
                                                    (preview_zoom * 100.0).round() as u32
                                                )))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    if <TakoApp as PreviewHost>::update_preview_view(
                                                        this,
                                                        reset_pane,
                                                        tako_core::PreviewViewUpdate {
                                                            zoom: Some(tako_core::PreviewZoomCommand::Reset),
                                                            ..tako_core::PreviewViewUpdate::default()
                                                        },
                                                    )
                                                    .is_ok()
                                                    {
                                                        cx.notify();
                                                    }
                                                })),
                                        )
                                        .child(
                                            div()
                                                .id(("preview-zoom-in", pane_id.as_u64()))
                                                .p(px(3.0))
                                                .cursor_pointer()
                                                .hover(|d| d.bg(rgba(theme.surface_hover)))
                                                .child(
                                                    svg()
                                                        .path(crate::file_icons::ui_icon::PLUS)
                                                        .w(px(10.0))
                                                        .h(px(10.0))
                                                        .text_color(hsla(theme.text_secondary)),
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let current = this
                                                        .preview_views
                                                        .get(&zoom_in_pane)
                                                        .copied()
                                                        .unwrap_or_default()
                                                        .zoom;
                                                    this.set_preview_zoom_about(
                                                        zoom_in_pane,
                                                        current * tako_core::PREVIEW_ZOOM_STEP,
                                                        None,
                                                        cx,
                                                    );
                                                })),
                                        ),
                                )
                            })
                            // Code Runner 再生ボタン（#453 M4）+ ドロップダウンのシェブロン（#1733）
                            .when(phv.run_button && is_code_or_md, |d| {
                                let run_path = run_file_path.clone();
                                let run_profile_label = if run_selected == "default" {
                                    crate::ui_text::preview::run_profile_default().to_string()
                                } else {
                                    run_selected.clone()
                                };
                                let tooltip: String = match (&run_command, run_capable) {
                                    (Some(cmd), true) => crate::ui_text::preview::run_tooltip(cmd),
                                    _ => crate::ui_text::preview::run_no_command().to_string(),
                                };
                                let tip_theme = theme.clone();
                                let icon_color = if run_capable {
                                    theme.green
                                } else {
                                    theme.text_faint
                                };
                                let chevron_probe = self.panel_click_probe_bounds.clone();
                                let chevron_key = format!("preview-run-dd-{}", pane_id.as_u64());
                                let play_probe = self.panel_click_probe_bounds.clone();
                                let play_key = format!("preview-run-{}", pane_id.as_u64());
                                d.child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(0.0))
                                        // 再生ボタン本体
                                        .child(
                                            div()
                                                .id(("preview-run", pane_id.as_u64()))
                                                .relative()
                                                .flex()
                                                .flex_row()
                                                .items_center()
                                                .gap_1()
                                                .px_1()
                                                .rounded_sm()
                                                .cursor(if run_capable {
                                                    CursorStyle::PointingHand
                                                } else {
                                                    CursorStyle::default()
                                                })
                                                .when(run_capable, |d| {
                                                    d.hover(|d| {
                                                        d.bg(rgba_alpha(
                                                            theme.tab_active_background,
                                                            0.8,
                                                        ))
                                                    })
                                                })
                                                .tooltip(move |_, cx| {
                                                    cx.new(|_| {
                                                        crate::tab_bar::HintTooltip::new(
                                                            tooltip.clone(),
                                                            tip_theme.clone(),
                                                        )
                                                    })
                                                    .into()
                                                })
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(|_, _: &MouseDownEvent, _, cx| {
                                                        cx.stop_propagation()
                                                    }),
                                                )
                                                .when(run_capable, |d| {
                                                    let path_for_click = run_path.clone();
                                                    d.on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            cx.stop_propagation();
                                                            // 選んだプロファイルは dispatch `Run` が
                                                            // 保存した実行設定から重ねる（#1731 / #1733）
                                                            this.run_preview_file(
                                                                pane_id,
                                                                &path_for_click,
                                                                cx,
                                                            );
                                                        },
                                                    ))
                                                })
                                                .child(
                                                    svg()
                                                        .path(
                                                            crate::file_icons::ui_icon::PLAY,
                                                        )
                                                        .w(px(12.0))
                                                        .h(px(12.0))
                                                        .text_color(hsla(icon_color)),
                                                )
                                                .when(!run_has_multiple, |d| {
                                                    d.child(SharedString::from(
                                                        crate::ui_text::preview::run_button(),
                                                    ))
                                                    .text_color(hsla(icon_color))
                                                })
                                                .when(run_has_multiple, |d| {
                                                    d.child(SharedString::from(
                                                        run_profile_label.clone(),
                                                    ))
                                                    .text_color(hsla(icon_color))
                                                })
                                                // 選んだ実行環境の短いラベル（淡色。幅 360 以上）
                                                .when_some(
                                                    run_runtime_label
                                                        .clone()
                                                        .filter(|_| phv.run_runtime_label),
                                                    |d, label| {
                                                        d.child(
                                                            div()
                                                                .text_size(px(10.5))
                                                                .text_color(hsla(theme.text_faint))
                                                                .child(SharedString::from(label)),
                                                        )
                                                    },
                                                )
                                                // 実矩形（visual-test が実マウスで押す。#1734）
                                                .child(
                                                    canvas(
                                                        |_, _, _| (),
                                                        move |bounds, _, _, _| {
                                                            play_probe
                                                                .borrow_mut()
                                                                .insert(play_key.clone(), bounds);
                                                        },
                                                    )
                                                    .absolute()
                                                    .top_0()
                                                    .left_0()
                                                    .size_full(),
                                                ),
                                        )
                                        // ドロップダウンのシェブロン（実行設定の入口。#1733）
                                        .when(phv.run_chevron && run_chevron, |d| {
                                            d.child(
                                                div()
                                                    .id((
                                                        "preview-run-dd",
                                                        pane_id.as_u64(),
                                                    ))
                                                    .relative()
                                                    .flex()
                                                    .items_center()
                                                    .px(px(2.0))
                                                    .py(px(2.0))
                                                    .rounded_sm()
                                                    .cursor_pointer()
                                                    .when(run_menu_open, |d| {
                                                        d.bg(rgba_alpha(
                                                            theme.tab_active_background,
                                                            0.8,
                                                        ))
                                                    })
                                                    .hover(|d| {
                                                        d.bg(rgba_alpha(
                                                            theme.tab_active_background,
                                                            0.8,
                                                        ))
                                                    })
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(
                                                            move |this,
                                                                  event: &MouseDownEvent,
                                                                  window,
                                                                  cx| {
                                                                cx.stop_propagation();
                                                                this.toggle_run_menu(
                                                                    pane_id,
                                                                    event.position,
                                                                    window.viewport_size(),
                                                                    cx,
                                                                );
                                                            },
                                                        ),
                                                    )
                                                    .child(
                                                        svg()
                                                            .path(
                                                                crate::file_icons::ui_icon::CHEVRON_DOWN,
                                                            )
                                                            .w(px(10.0))
                                                            .h(px(10.0))
                                                            .text_color(hsla(
                                                                theme.text_tertiary,
                                                            )),
                                                    )
                                                    // 実矩形（visual-test が実マウスで押す）
                                                    .child(
                                                        canvas(
                                                            |_, _, _| (),
                                                            move |bounds, _, _, _| {
                                                                chevron_probe
                                                                    .borrow_mut()
                                                                    .insert(
                                                                        chevron_key.clone(),
                                                                        bounds,
                                                                    );
                                                            },
                                                        )
                                                        .absolute()
                                                        .top_0()
                                                        .left_0()
                                                        .size_full(),
                                                    ),
                                            )
                                        }),
                                )
                            })
                            .when(phv.mode_toggle && md_capable && edit_snap.is_none(), |d| {
                                let (icon, label) = match mode {
                                    preview::PreviewMode::Markdown => (None, crate::ui_text::preview::view_as_code()),
                                    preview::PreviewMode::Code => (
                                        Some(crate::file_icons::ui_icon::EYE),
                                        crate::ui_text::preview::view_as_markdown(),
                                    ),
                                    _ => (None, ""),
                                };
                                d.child(
                                    div()
                                        .id(("preview-mode-toggle", pane_id.as_u64()))
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap_1()
                                        .px_1()
                                        .rounded_sm()
                                        .cursor_pointer()
                                        .text_color(hsla(theme.accent))
                                        .hover(|d| {
                                            d.bg(rgba_alpha(theme.tab_active_background, 0.8))
                                        })
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|_, _: &MouseDownEvent, _, cx| {
                                                cx.stop_propagation()
                                            }),
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.toggle_preview_mode(pane_id, cx);
                                        }))
                                        .when(mode == preview::PreviewMode::Markdown, |d| {
                                            d.child(SharedString::from("</>"))
                                        })
                                        .children(icon.map(|p| {
                                            svg()
                                                .path(p)
                                                .w(px(13.0))
                                                .h(px(13.0))
                                                .text_color(hsla(theme.accent))
                                        }))
                                        .child(SharedString::from(label)),
                                )
                            })
                            .when(phv.edit_button && !editing, |d| {
                                d.child(
                                    div()
                                        .id(("preview-changelog-toggle", pane_id.as_u64()))
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap_1()
                                        .px_1()
                                        .rounded_sm()
                                        .cursor_pointer()
                                        .text_color(hsla(if changelog_active {
                                            theme.green
                                        } else {
                                            theme.accent
                                        }))
                                        .hover(|d| {
                                            d.bg(rgba_alpha(theme.tab_active_background, 0.8))
                                        })
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|_, _: &MouseDownEvent, _, cx| {
                                                cx.stop_propagation()
                                            }),
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.toggle_preview_changelog(pane_id, cx);
                                        }))
                                        .child(
                                            svg()
                                                .path(crate::file_icons::ui_icon::GIT_BRANCH)
                                                .w(px(12.0))
                                                .h(px(12.0))
                                                .text_color(hsla(if changelog_active {
                                                    theme.green
                                                } else {
                                                    theme.accent
                                                })),
                                        )
                                        .child(crate::ui_text::preview::history()),
                                )
                            })
                            .when(phv.edit_button && editable, |d| {
                                d.child(
                                    div()
                                        .id(("preview-edit-toggle", pane_id.as_u64()))
                                        .relative()
                                        .px_1()
                                        .rounded_sm()
                                        .cursor_pointer()
                                        .text_color(hsla(if editing {
                                            theme.green
                                        } else {
                                            theme.accent
                                        }))
                                        .hover(|d| {
                                            d.bg(rgba_alpha(theme.tab_active_background, 0.8))
                                        })
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|_, _: &MouseDownEvent, _, cx| {
                                                cx.stop_propagation()
                                            }),
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            if let Err(message) =
                                                this.set_preview_editing_local(pane_id, !editing)
                                            {
                                                if let Some(edit) =
                                                    this.preview_edits.get_mut(&pane_id)
                                                {
                                                    edit.message = Some(message);
                                                }
                                            }
                                            cx.notify();
                                        }))
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap_1()
                                        .child(
                                            svg()
                                                .path(crate::file_icons::ui_icon::PENCIL)
                                                .w(px(12.0))
                                                .h(px(12.0))
                                                .text_color(hsla(if editing {
                                                    theme.green
                                                } else {
                                                    theme.accent
                                                })),
                                        )
                                        .child(if editing { crate::ui_text::preview::editing() } else { crate::ui_text::preview::edit() })
                                        // #1661: visual-test が実マウスで押す実矩形
                                        .child(crate::tab_shape::probe_canvas(
                                            self.panel_click_probe_bounds.clone(),
                                            format!("preview-edit-toggle-{}", pane_id.as_u64()),
                                        )),
                                )
                            })
                            // #3200: SSH 先へ送れていない間は、未保存でなくても送り直せる
                            .when(phv.save_button && (remote_unsent || (dirty && !autosave)), |d| {
                                let key = tako_core::platform::keys::save_preview(
                                    tako_core::platform::support::Platform::current(),
                                );
                                d.child(
                                    div()
                                        .id(("preview-save", pane_id.as_u64()))
                                        .px_1()
                                        .rounded_sm()
                                        .cursor_pointer()
                                        .text_color(hsla(theme.accent))
                                        .hover(|d| {
                                            d.bg(rgba_alpha(theme.tab_active_background, 0.8))
                                        })
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|_, _: &MouseDownEvent, _, cx| {
                                                cx.stop_propagation()
                                            }),
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            // ⌘S と同じ 1 実装へ、押したペインを渡す（#3189）
                                            if !this.save_button_legacy_arm(pane_id, cx) {
                                                this.save_preview_from_gui(pane_id, false, cx);
                                            }
                                        }))
                                        .child(if dirty {
                                            crate::ui_text::preview::save_with_key(key)
                                        } else {
                                            crate::ui_text::remote_folder::preview_resend_with_key(key)
                                        })
                                        // #3189: visual-test が実マウスで押す実矩形
                                        .child(crate::tab_shape::probe_canvas(
                                            self.panel_click_probe_bounds.clone(),
                                            format!("preview-save-{}", pane_id.as_u64()),
                                        )),
                                )
                            })
                            // 閉じるボタン（常に表示。右側に統一 #185）
                            .child(
                                div()
                                    .id(("pane-close", pane_id.as_u64()))
                                    .w(px(18.0))
                                    .h(px(18.0))
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(5.0))
                                    .cursor_pointer()
                                    .hover(|d| d.bg(rgba_alpha(theme.red, 0.25)))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|_, _: &MouseDownEvent, _, cx| {
                                            cx.stop_propagation()
                                        }),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.close_pane_button(
                                            pane_id,
                                            tako_core::pane_log::CloseOrigin::PaneButton,
                                            cx,
                                        );
                                    }))
                                    .child(
                                        svg()
                                            .path(crate::file_icons::ui_icon::CLOSE)
                                            .w(px(13.0))
                                            .h(px(13.0))
                                            .text_color(hsla(theme.text_muted)),
                                    ),
                            ),
                    )
            })
            .children(conflict_bar)
            .children(lsp_bar)
            .children(rename_bar)
            .children(navigation_panel.map(|panel| {
                let (label, rows): (&str, Vec<gpui::AnyElement>) = match panel {
                    PreviewNavigationPanel::Outline => {
                        let rows = preview_outline
                            .items
                            .iter()
                            .enumerate()
                            .map(|(index, item)| {
                                let item_number = index + 1;
                                // 失敗の通知に出す対象名（#1417）。押した見出しの文言を
                                // そのまま出すので「どれが飛べなかったか」が分かる
                                let item_title = item.title.clone();
                                let indent = f32::from(item.level.saturating_sub(1)) * 12.0;
                                div()
                                    .id((
                                        "preview-outline-item",
                                        pane_id
                                            .as_u64()
                                            .wrapping_mul(10_000)
                                            .wrapping_add(item_number as u64),
                                    ))
                                    .relative()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_1()
                                    .pl(px(8.0 + indent))
                                    .pr_2()
                                    .py(px(4.0))
                                    .cursor_pointer()
                                    .text_size(px(11.0))
                                    .text_color(hsla(theme.text_secondary))
                                    .hover(|d| {
                                        d.bg(rgba(theme.surface_hover))
                                            .text_color(hsla(theme.foreground))
                                    })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|_, _: &MouseDownEvent, _, cx| {
                                            cx.stop_propagation()
                                        }),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.preview_outline_item_clicked(
                                            pane_id,
                                            item_number,
                                            &item_title,
                                            cx,
                                        );
                                    }))
                                    .child(
                                        svg()
                                            .path(crate::file_icons::ui_icon::JUMP_ARROW)
                                            .w(px(9.0))
                                            .h(px(9.0))
                                            .flex_none()
                                            .text_color(hsla(theme.text_tertiary)),
                                    )
                                    .child(
                                        div()
                                            .min_w(px(0.0))
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .whitespace_nowrap()
                                            .child(SharedString::from(item.title.clone())),
                                    )
                                    // #1661: visual-test が実マウスで押す実矩形
                                    .child(crate::tab_shape::probe_canvas(
                                        self.panel_click_probe_bounds.clone(),
                                        format!(
                                            "preview-outline-item-{}-{item_number}",
                                            pane_id.as_u64()
                                        ),
                                    ))
                                    .into_any_element()
                            })
                            .collect();
                        (crate::ui_text::preview::outline_section(), rows)
                    }
                    PreviewNavigationPanel::Pages => {
                        let (current, total) = pdf_info.unwrap_or((1, 0));
                        let rows = (1..=total)
                            .map(|page| {
                                div()
                                    .id((
                                        "preview-page-item",
                                        pane_id
                                            .as_u64()
                                            .wrapping_mul(10_000)
                                            .wrapping_add(page as u64),
                                    ))
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_1()
                                    .px_2()
                                    .py(px(4.0))
                                    .cursor_pointer()
                                    .text_size(px(11.0))
                                    .when(page == current, |d| {
                                        d.bg(rgba_alpha(theme.accent, 0.14))
                                            .text_color(hsla(theme.accent))
                                    })
                                    .when(page != current, |d| {
                                        d.text_color(hsla(theme.text_secondary))
                                            .hover(|d| d.bg(rgba(theme.surface_hover)))
                                    })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|_, _: &MouseDownEvent, _, cx| {
                                            cx.stop_propagation()
                                        }),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.preview_page_item_clicked(pane_id, page, cx);
                                    }))
                                    .child(SharedString::from(crate::ui_text::preview::page_n(page)))
                                    .into_any_element()
                            })
                            .collect();
                        (crate::ui_text::preview::goto_page_section(), rows)
                    }
                };
                div()
                    .id(("preview-navigation-panel", pane_id.as_u64()))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .max_h(px(220.0))
                    .overflow_y_scroll()
                    .bg(rgba(theme.surface_1))
                    .border_b_1()
                    .border_color(hsla(theme.border_subtle))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .px_2()
                            .py(px(4.0))
                            .text_size(px(10.0))
                            .text_color(hsla(theme.text_tertiary))
                            .child(label)
                            .child(SharedString::from(crate::ui_text::preview::item_count(rows.len()))),
                    )
                    .children(rows)
            }))
            .when(search_visible, |el| {
                let query_focused = search_focus == preview::SearchFieldFocus::Query;
                let replace_focused = search_focus == preview::SearchFieldFocus::Replace;
                let ime_text = edit_snap.as_ref().and_then(|s| s.ime_text.clone());
                let query_ime = if query_focused {
                    ime_text.clone()
                } else {
                    None
                };
                let replace_ime = if replace_focused { ime_text } else { None };
                let sq = search_query.clone();
                let sq2 = sq.clone();
                let rt = replace_text.clone();
                let sc = search_cursor;
                let rc = replace_cursor;
                let si = search_index;
                let st = search_total;
                el.child(
                    div()
                        .flex()
                        .flex_col()
                        .px_2()
                        .py(px(3.0))
                        .gap(px(2.0))
                        .bg(rgba_alpha(theme.tab_active_background, 0.9))
                        .text_size(px(12.0))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .child(
                                    svg()
                                        .path(crate::file_icons::ui_icon::SEARCH)
                                        .w(px(12.0))
                                        .h(px(12.0))
                                        .text_color(hsla(theme.text_tertiary)),
                                )
                                .child(
                                    div()
                                        .id(("search-query-field", pane_id.as_u64()))
                                        .flex_1()
                                        .px_1()
                                        .py(px(1.0))
                                        .rounded_sm()
                                        .cursor(CursorStyle::IBeam)
                                        .bg(rgba_alpha(
                                            if query_focused {
                                                theme.accent
                                            } else {
                                                theme.tab_active_background
                                            },
                                            if query_focused { 0.2 } else { 0.5 },
                                        ))
                                        .border_1()
                                        .border_color(hsla_alpha(
                                            theme.accent,
                                            if query_focused { 0.6 } else { 0.15 },
                                        ))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                                                if let Some(edit) =
                                                    this.preview_edits.get_mut(&pane_id)
                                                {
                                                    edit.search_focus =
                                                        preview::SearchFieldFocus::Query;
                                                }
                                                cx.stop_propagation();
                                                cx.notify();
                                            }),
                                        )
                                        .child(SharedString::from(render_field_with_cursor(
                                            &sq,
                                            sc,
                                            query_focused,
                                            query_ime.as_deref(),
                                        ))),
                                )
                                .when_some(search_toggles, |el, (case, word)| {
                                    el.child(case).child(word)
                                })
                                .when(st > 0, |el| {
                                    el.child(
                                        div()
                                            .text_size(px(10.0))
                                            .text_color(hsla_alpha(
                                                theme.tab_inactive_foreground,
                                                0.7,
                                            ))
                                            .child(SharedString::from(format!(
                                                "{}/{}",
                                                si + 1,
                                                st
                                            ))),
                                    )
                                })
                                .when(st == 0 && !sq2.is_empty(), |el| {
                                    el.child(
                                        div()
                                            .text_size(px(10.0))
                                            .text_color(hsla(theme.yellow))
                                            .child("0"),
                                    )
                                }),
                        )
                        .when(editing, |el| {
                            el.child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_1()
                                    // #1536: 置換欄の印。絵文字（U+2194）ではなく
                                    // 左右 2 本の矢印を SVG で描く
                                    .child(
                                        svg()
                                            .path(crate::file_icons::ui_icon::SWAP)
                                            .w(px(11.0))
                                            .h(px(11.0))
                                            .flex_none()
                                            .text_color(hsla_alpha(
                                                theme.tab_inactive_foreground,
                                                0.8,
                                            )),
                                    )
                                    .child(
                                        div()
                                            .id(("search-replace-field", pane_id.as_u64()))
                                            .flex_1()
                                            .px_1()
                                            .py(px(1.0))
                                            .rounded_sm()
                                            .cursor(CursorStyle::IBeam)
                                            .bg(rgba_alpha(
                                                if replace_focused {
                                                    theme.accent
                                                } else {
                                                    theme.tab_active_background
                                                },
                                                if replace_focused { 0.2 } else { 0.5 },
                                            ))
                                            .border_1()
                                            .border_color(hsla_alpha(
                                                theme.accent,
                                                if replace_focused { 0.6 } else { 0.15 },
                                            ))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(
                                                    move |this, _: &MouseDownEvent, _, cx| {
                                                        if let Some(edit) =
                                                            this.preview_edits.get_mut(&pane_id)
                                                        {
                                                            edit.search_focus =
                                                                preview::SearchFieldFocus::Replace;
                                                        }
                                                        cx.stop_propagation();
                                                        cx.notify();
                                                    },
                                                ),
                                            )
                                            .child(SharedString::from(render_field_with_cursor(
                                                &rt,
                                                rc,
                                                replace_focused,
                                                replace_ime.as_deref(),
                                            ))),
                                    ),
                            )
                        }),
                )
            })
            .child({
                // テキスト行を保存（選択テキスト抽出用）
                self.preview_line_texts.insert(pane_id, line_texts);
                // bounds 追跡用にリセット（各行の canvas で上書きされる）
                self.preview_line_bounds.insert(pane_id, Vec::new());
                // #315 根治: preview_pdf_page_image_bounds を render のたびにクリアしない。
                // canvas paint の cx.defer() で上書きされるが、クリア→再記録の間の
                // タイミング窓で update_pdf_link_hover が空 map を参照し、ホバーが
                // 効かないバグの根因だった（release ビルドの .app 環境で顕在化）。
                // 古い bounds は同じフレームの paint で上書きされるため実害なし。
                // ペイン削除時は remove_pane_with で除去される。
                //
                // #821 / #826: コード本文と md 本文は body を組む前に器を入れてあり、
                // 可視部分がそこへ自分で書き込む（リストの item は prepaint で走るので、
                // ここで入れ直すと可視ぶんを捨ててしまう）。それ以外の中身
                // （PDF / 画像 / 履歴ビュー）は行レイアウトを持たないので空にする
                if !code_body && !md_body {
                    self.preview_text_layouts.insert(pane_id, Vec::new());
                }
                // #680: md 以外のプレビューへ切り替わったら当たり判定も空にする
                // （行番号は content ごとに意味が変わるため、残すと誤ヒットになる）
                self.preview_md_link_hits
                    .insert(pane_id, md_link_hits.take().unwrap_or_default());
                let scroll_handle = self
                    .preview_scroll_handles
                    .entry(pane_id)
                    .or_default()
                    .clone();

                div()
                    .id(("preview-scroll", pane_id.as_u64()))
                    .flex_1()
                    // #821 / #826: 仮想化した本文は余白を `list` 側へ移す。div スクロールは
                    // 内容を padding の上まで描いて（overflow のクリップは padding box）
                    // 端に半端な行が覗くが、`list` は content box の内側にしか描けない。
                    // 余白ごとリストへ渡すとクリップ位置が旧経路と一致する
                    .when(body_virtualized, |d| d.px(px(PREVIEW_BODY_PADDING)))
                    .when(!body_virtualized, |d| d.p(px(PREVIEW_BODY_PADDING)))
                    // #1772 / #611: 本文の文字サイズと行の高さは**継承側（この器）で**決める。
                    // gpui の `StyledText` は字の大きさと行高を祖先の text style から採り、
                    // `with_default_highlights` へ渡す `TextStyle` のそれは使わない（#947 と
                    // 同じ機序）。ここで指定しないと本文はルートの `theme.font_size` のままで、
                    // ⌘+ / ⌘- / ⌘0 が動かすペインの文字サイズ（`pane_font_sizes`）が効かない
                    .text_size(px(body_font_size))
                    .line_height(PREVIEW_BODY_LINE_HEIGHT)
                    .flex()
                    .flex_col()
                    // #821 / #826: 仮想化した本文は中の `list` が自分でスクロールを持つ。
                    // ここに overflow スクロールを重ねると二重の器になるので付けない
                    .when(!body_virtualized, |d| d.track_scroll(&scroll_handle))
                    .when(zoomable, |d| d.overflow_scroll())
                    .when(!zoomable && !body_virtualized, |d| d.overflow_y_scroll())
                    .cursor(
                        if self
                            .preview_pdf_hovered_link
                            .is_some_and(|(pid, _)| pid == pane_id)
                            || self
                                .preview_md_hovered_link
                                .is_some_and(|(pid, _)| pid == pane_id)
                            || self.code_symbol_hovered_in(pane_id)
                        {
                            CursorStyle::PointingHand
                        } else if mode == preview::PreviewMode::Image {
                            CursorStyle::Arrow
                        } else {
                            CursorStyle::IBeam
                        },
                    )
                    // 非ズーム対象へリスナー自体を登録すると、セルフテストの
                    // dispatch_event が root update 中に listener update を再入させる。
                    // Image / PDF にだけイベント経路を載せる。
                    .when(zoomable, |d| {
                        d.capture_pinch(cx.listener(
                            move |this, event: &gpui::PinchEvent, _, cx| {
                                // GPUI は Pinch 単体では keyboard modality を解除しないため、
                                // bubble の is_hovered 判定ではキーボード操作直後のピンチを
                                // 取りこぼす。capture で受け、対象ペインの実 bounds を自前判定する。
                                let in_pane = this
                                    .preview_scroll_handles
                                    .get(&pane_id)
                                    .is_some_and(|handle| {
                                        handle.bounds().contains(&event.position)
                                    });
                                if !in_pane {
                                    cx.propagate();
                                    return;
                                }
                                let current = this
                                    .preview_views
                                    .get(&pane_id)
                                .copied()
                                .unwrap_or_default()
                                .zoom;
                            let factor = (1.0 + event.delta).max(0.1);
                            this.set_preview_zoom_about(
                                pane_id,
                                current * factor,
                                Some(event.position),
                                cx,
                            );
                            cx.stop_propagation();
                        },
                        ))
                        .on_scroll_wheel(cx.listener(
                            move |this, event: &ScrollWheelEvent, _, cx| {
                                if event.modifiers.platform || event.modifiers.control {
                                let delta = match event.delta {
                                    ScrollDelta::Pixels(delta) => f32::from(delta.y),
                                    ScrollDelta::Lines(delta) => delta.y * 20.0,
                                };
                                let factor = if delta >= 0.0 {
                                    1.0 + delta.abs() * 0.01
                                } else {
                                    1.0 / (1.0 + delta.abs() * 0.01)
                                };
                                let current = this
                                    .preview_views
                                    .get(&pane_id)
                                    .copied()
                                    .unwrap_or_default()
                                    .zoom;
                                this.set_preview_zoom_about(
                                    pane_id,
                                    current * factor,
                                    Some(event.position),
                                    cx,
                                );
                                cx.stop_propagation();
                            }
                            },
                        ))
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            // 修飾 + クリック: Markdown リンクを既定ブラウザで開く（#680）。
                            // ホバー状態を優先し、修飾キー単独押下の直後（ホバー未更新）でも
                            // 位置から引き直して開く。修飾は macOS = cmd / Windows = Ctrl（#763）
                            if crate::keybindings::link_modifier_active(&ev.modifiers)
                                && ev.click_count == 1
                            {
                                let md_index = this
                                    .preview_md_hovered_link
                                    .filter(|(pid, _)| *pid == pane_id)
                                    .map(|(_, idx)| idx)
                                    .or_else(|| this.md_link_at_position(pane_id, ev.position));
                                if let Some(index) = md_index {
                                    this.open_md_link(pane_id, index);
                                    this.preview_md_hovered_link = None;
                                    cx.notify();
                                    return;
                                }
                            }
                            // 修飾 + クリック: PDF リンクを開く（#271。修飾は #763 の 1 実装）
                            if crate::keybindings::link_modifier_active(&ev.modifiers)
                                && ev.click_count == 1
                            {
                                if let Some(link_idx) = this.preview_pdf_hovered_link
                                    .filter(|(pid, _)| *pid == pane_id)
                                    .map(|(_, idx)| idx)
                                {
                                    this.follow_pdf_link(pane_id, link_idx, cx);
                                    this.preview_pdf_hovered_link = None;
                                    cx.notify();
                                    return;
                                }
                                if let Some(idx) = this.pdf_link_at_position(pane_id, ev.position) {
                                    this.follow_pdf_link(pane_id, idx, cx);
                                    cx.notify();
                                    return;
                                }
                            }
                            // #1681: 本文を押したらホバーのカードを閉じる（カードの上の押下は
                            // カードが取る = occlude なのでここへは来ない）
                            if this.lsp_hover.card.is_some() {
                                this.close_lsp_hover();
                            }
                            // 修飾 + クリック: コードの識別子の定義へ飛ぶ（#1680）。識別子の上で
                            // なければ下の選択へ落ちる（修飾なしのクリックはこの枝に入らない）
                            if crate::keybindings::link_modifier_active(&ev.modifiers)
                                && ev.click_count == 1
                            {
                                if let Some((line, range)) =
                                    this.code_symbol_at_position(pane_id, ev.position)
                                {
                                    this.start_lsp_goto(pane_id, line, range.start, ev.position, cx);
                                    return;
                                }
                            }
                            if let Some(pos) = this.preview_hit_test(pane_id, ev.position) {
                                this.preview_selections.insert(
                                    pane_id,
                                    PreviewSelection {
                                        anchor: pos,
                                        head: pos,
                                    },
                                );
                                this.preview_selecting = Some(pane_id);
                                this.sync_editor_selection_from_preview(pane_id);
                                cx.notify();
                            }
                        }),
                    )
                    // #1684: 本文の右クリックでペインのメニュー。識別子の上なら言語サーバの項目を足す
                    // （テキストのプレビューだけ。画像・PDF は従来どおり何もしない）
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            this.on_preview_body_right_click(pane_id, ev, cx);
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(move |this, _ev: &MouseUpEvent, _, _cx| {
                            if this.preview_selecting == Some(pane_id) {
                                this.preview_selecting = None;
                                if this.drag_scroll.as_ref().is_some_and(|s| s.preview) {
                                    this.drag_scroll = None;
                                }
                            }
                        }),
                    )
                    .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| {
                        if this.preview_selecting == Some(pane_id)
                            && ev.pressed_button == Some(MouseButton::Left)
                        {
                            if let Some(pos) = this.preview_hit_test(pane_id, ev.position) {
                                if let Some(sel) = this.preview_selections.get_mut(&pane_id) {
                                    sel.head = pos;
                                }
                                this.sync_editor_selection_from_preview(pane_id);
                                cx.notify();
                            }
                            // ドラッグ選択中の端到達自動スクロール（#309）
                            this.update_preview_drag_scroll(pane_id, ev.position, cx);
                        }
                    }))
                    .children(body)
                    .children(truncated.map(|limit| {
                        div()
                            .pt_2()
                            // #821 / #826: 仮想化した本文では縦の余白がリスト側に
                            // あるので、このフッタは自分で下の余白を持つ
                            .when(body_virtualized, |d| d.pb(px(PREVIEW_BODY_PADDING)))
                            .text_size(px(11.0))
                            .text_color(hsla_alpha(theme.tab_inactive_foreground, 0.8))
                            // #1660: 何を超えたか・上限・編集できないことを必ず言う
                            .child(crate::ui_text::preview::tail_omitted(&limit))
                    }))
            })
            .children((!pdf_highlight_bounds.is_empty()).then(|| {
                let entity = cx.entity().downgrade();
                let count = pdf_highlight_bounds.len();
                let color = hsla_alpha(theme.accent, 0.32);
                canvas(
                    |_, _, _| (),
                    move |overlay_bounds, _, window, cx| {
                        // ページ画像の子 canvas では画像 sprite に隠れる実機回帰があったため、
                        // ペインの最後の子かつ専用 stacking layer として最前面へ描く。
                        // 親と同じ layer では primitive 種別のバッチ順で Quad が PDF の
                        // PolychromeSprite より先に描かれ、発行済みでも完全に隠れる。
                        window.paint_layer(overlay_bounds, |window| {
                            for bounds in &pdf_highlight_bounds {
                                window.paint_quad(fill(*bounds, color));
                            }
                        });
                        if let Some(entity) = entity.upgrade() {
                            entity.update(cx, |app, _| {
                                app.preview_pdf_highlight_paint_count.insert(pane_id, count);
                            });
                        }
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full()
            }))
    }

    /// Markdown 用のテキスト既定スタイル。`StyledText` の run は色とフォントを焼き込むため
    /// （サイズと行高だけが親要素から継承される）、文字色・太さはここで渡す必要がある。
    /// 実体は `md_view`（アップデート詳細画面と共有。#690）
    fn md_text_style(&self, color: tako_core::Rgb, weight: Option<FontWeight>) -> TextStyle {
        crate::md_view::md_text_style(&self.theme, color, weight)
    }

    /// ペインが消えたときにプレビュー由来の状態を**一式**落とす（#821）。
    ///
    /// GUI の close（`remove_pane_with`）と CLI / MCP の close（`detach_session`）が
    /// それぞれ独自にフィールドを列挙していたため、後から足したものが片方だけに
    /// 入る事故が起きていた（実測: CLI / MCP で閉じたコードプレビューは
    /// `preview_line_texts` / `preview_text_layouts` を落とさず、3,884 行の
    /// ファイルなら 1 回の開閉あたり約 0.8 MB がプロセス終了まで残っていた）。
    /// 追加するフィールドはここへ足せば両方へ効く（番犬テストで拘束してある）。
    pub(crate) fn drop_preview_pane_state(&mut self, pane_id: PaneId) {
        self.previews.remove(&pane_id);
        self.preview_edits.remove(&pane_id);
        // #1685: そのペインで検索した参照・階層の結果（閉じたら保持件数が 0 へ戻る）
        self.lsp_xref.remove(pane_id);
        self.preview_views.remove(&pane_id);
        self.preview_scroll_handles.remove(&pane_id);
        self.preview_selections.remove(&pane_id);
        self.preview_line_bounds.remove(&pane_id);
        self.preview_line_texts.remove(&pane_id);
        self.preview_line_starts.remove(&pane_id);
        self.preview_line_cache_rev.remove(&pane_id);
        // #1660: 閉じたペインの全文の塗りは起こさない（起きていても取り込み先が無く捨てる）
        self.pending_editor_seeds
            .retain(|(pane, _)| *pane != pane_id);
        // #1661: 閉じたペインの描き直しも起こさない
        self.pending_md_resumes
            .retain(|(pane, ..)| *pane != pane_id);
        self.preview_text_layouts.remove(&pane_id);
        self.preview_row_heights.remove(&pane_id);
        self.preview_body_lists.remove(&pane_id);
        self.preview_follow_recheck.remove(&pane_id);
        self.preview_pending_reveal.remove(&pane_id);
        self.preview_md_resume_heading.remove(&pane_id);
        self.preview_md_block_index.remove(&pane_id);
        self.preview_changelogs.remove(&pane_id);
        // #1733: 実行ボタンの一覧・開いているメニュー・欄
        self.forget_run_menu(pane_id);
        // #919: リモート由来の記録（ヘッダ表示と保存先の切り替えに使う）
        self.preview_remote_origins.remove(&pane_id);
        // #966: 書き戻しの進行状態。**退避（pending）は消さない**
        // （閉じても「押し出せていない保存」は残り、`push` で再試行できる）。書き戻しの途中に入った 2 回目の保存
        // （`remote_push_again`）も捨てない: 保存した時点で「保存しました」と言っているので、1 回目の着地が拾って
        // 送り、送れなければ退避と通知欄に残る（#3205）
        self.preview_remote_read_only.remove(&pane_id);
        self.preview_remote_unknown.remove(&pane_id);
        self.preview_remote_push.remove(&pane_id);
        self.preview_pdf_char_bounds.remove(&pane_id);
        self.preview_pdf_highlight_paint_count.remove(&pane_id);
        self.preview_pdf_page_image_bounds.remove(&pane_id);
        self.pending_pdf_rasters.remove(&pane_id);
        self.active_pdf_rasters.remove(&pane_id);
        self.remove_preview_image_cache(pane_id);
        self.video_players.remove(&pane_id);
        self.remove_video_frame_cache(pane_id);
        self.video_seek_bar_bounds.remove(&pane_id);
        // #2009: 見えなくなった時刻・手放した印・控えた動画の再生状態
        self.preview_hidden_since.remove(&pane_id);
        self.preview_released.remove(&pane_id);
        self.video_resume.remove(&pane_id);
        self.forget_md_links(pane_id);
        self.forget_lsp_goto(pane_id);
        // #1682: 閉じたペインの補完の一覧を残さない（待っている要求も捨てる）
        self.forget_lsp_completion(pane_id);
    }

    /// プレビュー本文のビューポート矩形（#821 / #826）。
    ///
    /// 仮想化した本文（コード / md）は中の `list` が器なので `ListState` の実測値を、
    /// それ以外はこれまでどおりスクロールハンドルの実測値を返す。ドラッグ選択の
    /// 端到達判定（#309）はどちらの器でも同じ座標系で動く
    pub(crate) fn preview_viewport_bounds(&self, pane_id: PaneId) -> Option<Bounds<Pixels>> {
        if let Some((list, _, _)) = self.preview_body_lists.get(&pane_id) {
            let bounds = list.viewport_bounds();
            if f32::from(bounds.size.height) > 0.0 {
                return Some(bounds);
            }
        }
        self.preview_scroll_handles
            .get(&pane_id)
            .map(gpui::ScrollHandle::bounds)
    }

    /// プレビュー本文の仮想リスト状態（コード = #821 / md = #826）。
    /// item 数が変わったら作り直す。
    ///
    /// ライブリロード（#233）で行数・ブロック数が動いても見ている位置を失わないよう、
    /// 論理スクロール位置（item + item 内オフセット）を作り直しの前後で持ち越す。
    /// **種別が変わったとき（コード ⇄ md のモード切替）は持ち越さない**:
    /// item の意味が「行」から「ブロック」へ変わるので、同じ番号は別の場所を指す
    fn preview_body_list_state(
        &mut self,
        pane_id: PaneId,
        kind: PreviewBodyKind,
        count: usize,
    ) -> gpui::ListState {
        let state = self.preview_body_list_state_inner(pane_id, kind, count);
        self.consume_pending_reveal(pane_id, kind, count, &state);
        state
    }

    /// 開いた直後の着地予約（#1676）を**次の描画で 1 度だけ**効かせて外す。
    ///
    /// `dispatch` の時点では `ListState` がまだ無い（`set_preview` が捨てて、
    /// ここで作り直す）ので、飛ぶのはこの位置になる。`ListState::scroll_to` は
    /// #826 の実測どおり**一度も描かれていない item へも届く**ので、開いた直後の
    /// ファイルでも目的の行へ落ちる。
    ///
    /// 行 → item が 1:1 なのは `Code` だけ（md は 1 item = 1 ブロック）なので、
    /// 種別が合わないときは飛ばずに予約を捨てる。倒す判断そのものは
    /// `tako_core::open_plan::preview_route_with_line` が dispatch 側で済ませている
    fn consume_pending_reveal(
        &mut self,
        pane_id: PaneId,
        kind: PreviewBodyKind,
        count: usize,
        state: &gpui::ListState,
    ) {
        let Some(item) = self.preview_pending_reveal.remove(&pane_id) else {
            return;
        };
        if kind != PreviewBodyKind::Code || count == 0 || preview_line_reveal_disabled() {
            return;
        }
        state.scroll_to(gpui::ListOffset {
            item_ix: item.min(count - 1),
            offset_in_item: px(0.0),
        });
    }

    fn preview_body_list_state_inner(
        &mut self,
        pane_id: PaneId,
        kind: PreviewBodyKind,
        count: usize,
    ) -> gpui::ListState {
        let build = PreviewBodyBuild {
            count,
            font_size: self.preview_body_font_size(pane_id),
        };
        if let Some((state, built_kind, built_for)) = self.preview_body_lists.get(&pane_id) {
            let state = state.clone();
            if *built_kind == kind && *built_for == build {
                return state;
            }
            if *built_kind == kind && built_for.count == count {
                // #1772: 文字サイズだけが変わった。gpui の `list` は**見えている item しか
                // 測り直さない**ので、画面外の行は古い文字サイズの高さのまま総高さと
                // スクロール量の見積もりに残る。`remeasure` は item の同一性を保ったまま
                // 高さだけを捨てる（先頭の可視 item の位置は比で保つ）
                state.remeasure();
            } else {
                let same_kind = *built_kind == kind;
                let keep = state.logical_scroll_top();
                state.reset(count);
                if same_kind && keep.item_ix < count {
                    state.scroll_to(keep);
                }
            }
            self.preview_body_lists
                .insert(pane_id, (state.clone(), kind, build));
            return state;
        }
        // overdraw = 画面外にも描いておく高さ。ドラッグ選択がペインの端を
        // またぐときに「行がまだ無い」状態を避けるため広めに取る
        let state = gpui::ListState::new(count, gpui::ListAlignment::Top, px(600.0));
        self.preview_body_lists
            .insert(pane_id, (state.clone(), kind, build));
        state
    }

    /// プレビュー本文の**器そのもの**の矩形（#826）。
    ///
    /// [`Self::preview_viewport_bounds`] が返すのは仮想リストの内側（余白の内）なので、
    /// 「本文がこの矩形からはみ出していないか」を旧経路（div スクロールの border box）と
    /// 同じ土俵で見るには、リスト側が持っている左右の余白を戻す必要がある
    #[cfg(feature = "visual-test")]
    pub(crate) fn preview_body_bounds(&self, pane_id: PaneId) -> Option<Bounds<Pixels>> {
        if let Some((list, _, _)) = self.preview_body_lists.get(&pane_id) {
            let inner = list.viewport_bounds();
            if f32::from(inner.size.height) > 0.0 {
                let pad = px(PREVIEW_BODY_PADDING);
                return Some(Bounds {
                    origin: gpui::point(inner.origin.x - pad, inner.origin.y),
                    size: gpui::size(inner.size.width + pad * 2.0, inner.size.height),
                });
            }
        }
        self.preview_scroll_handles
            .get(&pane_id)
            .map(gpui::ScrollHandle::bounds)
    }

    /// いま本文のいちばん上に見えている行（#1649。編集を始める瞬間の
    /// キャレットの置き場と、可視範囲の起点に使う）。
    ///
    /// 器は 2 種類ある（#821 の仮想リストと `TAKO_821_NO_VIRTUAL_LIST=1` の div
    /// スクロール）。どちらも 1 item = 1 行なので item 番号と行番号が一致する。
    /// md の器（1 item = 1 ブロック）は行番号で指せないので対象外
    pub(crate) fn preview_first_visible_line(&self, pane_id: PaneId) -> Option<usize> {
        match self.preview_body_lists.get(&pane_id) {
            Some((list, PreviewBodyKind::Code, _)) => Some(list.logical_scroll_top().item_ix),
            Some(_) => None,
            None => {
                let handle = self.preview_scroll_handles.get(&pane_id)?;
                // 子矩形をまだ知らないハンドルの `top_item` は常に 0（= 実際の位置と
                // 無関係）なので、そのまま判断材料にしない
                handle.bounds_for_item(0)?;
                Some(handle.top_item())
            }
        }
    }

    /// 本文の器を**行の単位**で測る（#1741。可視行数の唯一の実装）。
    ///
    /// 追従スクロール（#1649 の [`Self::preview_cursor_viewport`]）・ページ移動の歩幅
    /// （#1652 の `run_editor_command_local`）・IME の 1 フレーム目の見積もり
    /// （`preview_pending_cursor_origin`）がすべてここを通る。測り方が 2 つあると、
    /// 追従が「見えている」と判断した行が画面の外にあったり、Page Down の着地が
    /// 最下段に貼り付いたりする。
    ///
    /// 数えるのは**実際に描いた行の実寸**: 先頭可視行の上端から、`preview_text_layouts` に
    /// 控えた行の高さ（折り返した行はその高さ）を積み、下端が器に収まる行だけを数える
    /// （[`tako_core::editor_scroll::visible_rows`]）。器の高さを `theme.line_height` で
    /// 割ってはいけない: あれはターミナルのセル高（13pt × 1.3 = 17px）で、コード行は本文の器が
    /// 指定する文字サイズ（ペインの文字サイズ。#1772）と [`PREVIEW_BODY_LINE_HEIGHT`]
    /// （φ 倍 = 既定の 13pt で 21px）で組まれる。先頭行は器の上端から
    /// 上余白（`PREVIEW_BODY_PADDING`）ぶん下に描かれ、GPUI の `list` は下の余白の中まで
    /// 描く（クリップは器の矩形）ので、数える下端は器の下端そのもの
    pub(crate) fn preview_row_geometry(&self, pane_id: PaneId) -> Option<PreviewRowGeometry> {
        let first_visible = self.preview_first_visible_line(pane_id)?;
        let bounds = self.preview_viewport_bounds(pane_id)?;
        let painted = self.preview_text_layouts.get(&pane_id);
        let row = |ix: usize| {
            painted
                .and_then(|rows| rows.get(ix))
                .and_then(Option::as_ref)
        };
        let line_height = painted
            .and_then(|rows| rows.iter().flatten().next())
            .map(TextLayout::line_height)
            .unwrap_or_else(|| self.preview_code_line_height_estimate(pane_id));
        // 仮想リストはスクロール状態から出す（`scroll_to` は論理位置を即座に書き換えるので、
        // 次の描画を待たずに連打された ↓ でも正しい位置から数えられる）。div スクロールは
        // 描いた行の位置を使う
        let first_row_top = match self.preview_body_lists.get(&pane_id) {
            Some((list, PreviewBodyKind::Code, _)) => {
                bounds.top() + px(PREVIEW_BODY_PADDING) - list.logical_scroll_top().offset_in_item
            }
            _ => row(first_visible)
                .map(|layout| layout.bounds().top())
                .unwrap_or(bounds.top() + px(PREVIEW_BODY_PADDING)),
        };
        let total = painted.map_or(0, Vec::len);
        let heights = (first_visible..total)
            .map(|ix| row(ix).map(|layout| f32::from(layout.bounds().size.height)));
        let visible_lines = tako_core::editor_scroll::visible_rows(
            f32::from(first_row_top),
            f32::from(bounds.bottom()),
            heights,
            f32::from(line_height),
        );
        Some(PreviewRowGeometry {
            first_visible,
            visible_lines,
            first_row_top,
            line_height,
        })
    }

    /// 行をまだ 1 行も描いていないときの、コード行 1 行の高さの見積もり（#1741）。
    ///
    /// コード行は高さを指定せず、本文の器が指定する文字サイズ（#1772。
    /// [`Self::preview_body_font_size`]）と行の高さ（[`PREVIEW_BODY_LINE_HEIGHT`] =
    /// 文字サイズの φ 倍）で組まれるので、同じ 2 つから計算する。gpui の `StyledText` は
    /// これを**デバイスピクセルへ**丸める（2x の画面で 15pt → 24.5px）が、ここには画面の倍率が
    /// 無いので論理 px で丸める（差は最大で半デバイスピクセル。1 行でも描けば実寸に置き換わる）
    fn preview_code_line_height_estimate(&self, pane_id: PaneId) -> Pixels {
        let font_size = px(self.preview_body_font_size(pane_id));
        let style = gpui::TextStyle {
            font_size: font_size.into(),
            line_height: PREVIEW_BODY_LINE_HEIGHT,
            ..gpui::TextStyle::default()
        };
        // 行高は相対値（φ）で文字サイズは px 指定なので、rem は計算に効かない
        style.line_height_in_pixels(font_size)
    }

    /// プレビュー本文の文字サイズ（pt。#1772）。
    ///
    /// **本文の器（`render_preview_pane` の `preview-scroll`）・md の基準サイズ・
    /// 行の高さの見積もり・仮想リストの測り直しがすべてここから採る 1 実装**。
    /// 値はターミナルと同じペイン単位の文字サイズ（`pane_font_size`）で、⌘+ / ⌘- / ⌘0
    /// （`zoom_focused_pane` → `pane_font_sizes`）とメニュー（CLI `tako menu invoke` /
    /// MCP `tako_menu`）はどちらもそれを動かす。PDF・画像は同じキーが内容ズーム
    /// （FR-3.14）へ分岐するので、この値は動かない。
    ///
    /// 旧実装は本文がこれを読まずルートの `theme.font_size` を継承していたので、
    /// ⌘+ でペインの値は 13 → 16 に変わっても字も行の高さ（21px）も動かなかった
    pub(crate) fn preview_body_font_size(&self, pane_id: PaneId) -> f32 {
        if preview_font_legacy() {
            return self.theme.font_size;
        }
        self.pane_font_size(pane_id)
    }

    /// 編集カーソルの位置と、**行の単位で見た**本文の可視範囲（#1649）。
    ///
    /// 可視範囲は [`Self::preview_row_geometry`]（#1741。ページ移動の歩幅と同じ 1 実装）から
    /// 採る。判断そのものは [`tako_core::editor_scroll`] の純関数が持つ。
    ///
    /// 編集セッションがあってコード本文を出しているときだけ返す。編集は
    /// `apply_editor_text` が必ず `PreviewMode::Code` へ倒すので、編集中の器は常に
    /// コードのリスト（1 item = 1 行）で、item 番号と行番号が一致する。
    /// 閲覧中の ⌘F（編集セッションだけ開く経路）でも同じ器なのでそのまま効く
    pub(crate) fn preview_cursor_viewport(
        &self,
        pane_id: PaneId,
    ) -> Option<(usize, tako_core::editor_scroll::LineViewport)> {
        let edit = self.preview_edits.get(&pane_id)?;
        let preview::PreviewContent::Code(lines) =
            self.previews.get(&pane_id).map(|s| &s.content)?
        else {
            return None;
        };
        let cursor_line = edit.buffer.line_byte_col(edit.buffer.cursor()).0;
        let rows = self.preview_row_geometry(pane_id)?;
        // #2757: カーソル行が器に丸ごと入る、いちばん上の先頭行。追従も #2737 の確かめ直しも
        // ここから同じ値を受け取る（上の行の実寸は覚えから引く = どちらから見ても同じ答え）
        let fit_top = if follow_fit_legacy() {
            None
        } else {
            self.preview_viewport_bounds(pane_id).map(|bounds| {
                let room = f32::from(bounds.bottom() - (bounds.top() + px(PREVIEW_BODY_PADDING)));
                let estimate = f32::from(rows.line_height);
                tako_core::editor_scroll::fit_top(cursor_line, room, |line| {
                    self.preview_row_height(pane_id, line, estimate)
                })
            })
        };
        Some((
            cursor_line,
            tako_core::editor_scroll::LineViewport {
                first_visible: rows.first_visible,
                visible_lines: rows.visible_lines,
                total_lines: lines.len(),
                fit_top,
            },
        ))
    }

    /// 行の実寸（論理 px。#2757）: 今のフレームで描いた行 → 覚えた背の高い行 → 見積もり
    fn preview_row_height(&self, pane_id: PaneId, line: usize, estimate: f32) -> f32 {
        if let Some(layout) = self
            .preview_text_layouts
            .get(&pane_id)
            .and_then(|rows| rows.get(line))
            .and_then(Option::as_ref)
        {
            return f32::from(layout.bounds().size.height);
        }
        self.preview_row_heights
            .get(&pane_id)
            .and_then(|memo| memo.tall.get(&line).copied())
            .unwrap_or(estimate)
    }

    /// 背の高い行の覚えを今の行の版・文字サイズ・器の幅に合わせる（#2757。違えば捨てる）
    fn renew_row_height_memo(&mut self, pane_id: PaneId, lines: (u64, Option<u64>)) {
        if follow_fit_legacy() {
            self.preview_row_heights.remove(&pane_id);
            return;
        }
        let key = RowHeightKey {
            lines,
            font_size: self.preview_body_font_size(pane_id),
            width: self
                .preview_viewport_bounds(pane_id)
                .map_or(0.0, |bounds| f32::from(bounds.size.width)),
        };
        let memo = self.preview_row_heights.entry(pane_id).or_default();
        if memo.key != Some(key) {
            memo.key = Some(key);
            memo.tall.clear();
        }
    }

    /// 描いた行の実寸を覚える（#2757）。1 行ぶんより背の高い行だけ（揃った行は見積もりと同じ）
    fn note_row_height(&mut self, pane_id: PaneId, line: usize, height: f32, single: f32) {
        let Some(memo) = self.preview_row_heights.get_mut(&pane_id) else {
            return;
        };
        if height > single + 0.5 {
            memo.tall.insert(line, height);
        } else {
            memo.tall.remove(&line);
        }
    }

    /// 編集カーソルを可視範囲へ追わせる（#1649）。戻り値 = 実際に器を動かしたか。
    ///
    /// 編集で状態が動く経路はすべて [`TakoApp::refresh_preview_from_editor`] を
    /// 通るので、打鍵・矢印・改行・BS / Del・貼り付け・undo / redo・IME 確定・
    /// CLI / MCP の `PreviewApply` がここ 1 か所で効く。カーソルだけが動く経路
    /// （検索ヒットへの移動・IME の変換開始）は本文を組み直さないので、
    /// そちらからも直接呼ぶ。
    ///
    /// 器へ渡すのは**論理位置**（item 番号）なので、まだ 1 度も描かれていない行へも
    /// 届く（スクロールハンドルの実測矩形しか知らない `scroll_to_item` では
    /// 5,000 行先へ飛べない）。#232 の目次ジャンプと同じ作り
    pub(crate) fn follow_preview_cursor(&mut self, pane_id: PaneId) -> bool {
        if cursor_follow_legacy() {
            return false;
        }
        let Some((cursor_line, view)) = self.preview_cursor_viewport(pane_id) else {
            return false;
        };
        let Some(first) = tako_core::editor_scroll::follow_cursor(
            view,
            cursor_line,
            tako_core::editor_scroll::FOLLOW_MARGIN,
        ) else {
            return false;
        };
        if let Some((list, PreviewBodyKind::Code, _)) = self.preview_body_lists.get(&pane_id) {
            list.scroll_to(gpui::ListOffset {
                item_ix: first,
                offset_in_item: px(0.0),
            });
            // #2737: まだ描いていない行は 1 行ぶんの高さで見積もっている。狭いペインで行が
            // 折り返すと、描いた器に入る行が見積もりより少なくキャレットが下端の外に残る
            // （描画の Markdown で ⌘F → Enter したヒットが隠れる）ので、描いてから確かめ直す
            self.arm_follow_recheck(pane_id, first, FOLLOW_RECHECK_LIMIT);
            true
        } else if let Some(handle) = self.preview_scroll_handles.get(&pane_id) {
            handle.scroll_to_top_of_item(first);
            true
        } else {
            false
        }
    }

    /// 追従の確かめ直しを予約する（#2737。`left` = 残りの回数。0 なら予約を外す）
    fn arm_follow_recheck(&mut self, pane_id: PaneId, top: usize, left: u8) {
        if follow_recheck_legacy() || left == 0 {
            self.preview_follow_recheck.remove(&pane_id);
            return;
        }
        self.preview_follow_recheck.insert(
            pane_id,
            FollowRecheck {
                top,
                left,
                painted: false,
            },
        );
    }

    /// 追従の後に器を描いたと控える（#2737）。戻り値 = 今回はじめて控えた（次のフレームを頼む）
    fn note_follow_recheck_painted(&mut self, pane_id: PaneId) -> bool {
        match self.preview_follow_recheck.get_mut(&pane_id) {
            Some(recheck) if !recheck.painted => {
                recheck.painted = true;
                true
            }
            _ => false,
        }
    }

    /// 追従を描いた後に確かめ直す（#2737）。戻り値 = 器を動かしたか。
    ///
    /// 呼ぶのは描画の頭（[`Self::render_preview_pane`]）で、追従の後に器を描いてから（行の実寸が
    /// 控えられてから）だけ確かめる。動かしたら同じ描画がその位置で組むので描き直しの頼みは
    /// 要らない。判断は追従そのもの（[`Self::follow_preview_cursor`]）と同じ
    /// `tako_core::editor_scroll::follow_cursor` と余白で、可視範囲は描いた行の実寸から数える
    /// （[`Self::preview_row_geometry`]）。見積もりと実寸が同じ（折り返さない）なら何も動かない =
    /// #1741 の追従の判定と #2714 の詰めた余白はそのまま。追従の後に別の操作が器を動かしていたら
    /// 確かめない（ホイールで離れた位置を引き戻さない）
    pub(crate) fn recheck_preview_follow(&mut self, pane_id: PaneId) -> bool {
        if !self
            .preview_follow_recheck
            .get(&pane_id)
            .is_some_and(|recheck| recheck.painted)
        {
            return false;
        }
        let Some(recheck) = self.preview_follow_recheck.remove(&pane_id) else {
            return false;
        };
        let Some((list, PreviewBodyKind::Code, _)) = self.preview_body_lists.get(&pane_id) else {
            return false;
        };
        if list.logical_scroll_top().item_ix != recheck.top {
            return false;
        }
        let Some((cursor_line, view)) = self.preview_cursor_viewport(pane_id) else {
            return false;
        };
        let Some(first) = tako_core::editor_scroll::follow_cursor(
            view,
            cursor_line,
            tako_core::editor_scroll::FOLLOW_MARGIN,
        ) else {
            return false;
        };
        if let Some((list, PreviewBodyKind::Code, _)) = self.preview_body_lists.get(&pane_id) {
            list.scroll_to(gpui::ListOffset {
                item_ix: first,
                offset_in_item: px(0.0),
            });
        }
        self.arm_follow_recheck(pane_id, first, recheck.left - 1);
        true
    }

    /// 仮想リストが並べているのが Markdown ブロックなら、その `ListState`（#826）。
    ///
    /// 目次ジャンプ（#232）のように「ブロック番号で位置を指す」操作は、
    /// スクロールハンドルではなくこちらを通す（未描画のブロックへも飛べる）
    pub(crate) fn preview_md_list(&self, pane_id: PaneId) -> Option<&gpui::ListState> {
        self.preview_body_lists
            .get(&pane_id)
            .filter(|(_, kind, _)| *kind == PreviewBodyKind::Markdown)
            .map(|(list, _, _)| list)
    }

    /// コードプレビューの 1 行を組む（#821 の仮想リストから可視行だけ呼ばれる）。
    ///
    /// 選択・検索・キャレットは**呼ばれた時点の状態**から引き直す。リストは
    /// `TakoApp` の描画を伴わないスクロールでも item を組み直すので、
    /// 呼び出し側でキャプチャした値を使うと 1 フレーム古い状態が焼き付く。
    pub(crate) fn render_preview_code_line(
        &mut self,
        pane_id: PaneId,
        ix: usize,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let empty = || div().into_any_element();
        let Some(preview::PreviewContent::Code(lines)) =
            self.previews.get(&pane_id).map(|s| &s.content)
        else {
            return empty();
        };
        let Some(line) = lines.get(ix) else {
            return empty();
        };
        let number_width = lines.len().to_string().len();
        let text_len = self
            .preview_line_texts
            .get(&pane_id)
            .and_then(|texts| texts.get(ix))
            .map(String::len)
            .unwrap_or_else(|| line.iter().map(|s| s.text.len()).sum());
        let sel_range = self
            .preview_selections
            .get(&pane_id)
            .and_then(|s| s.range_for_line(ix, text_len));
        let edit = self.preview_edits.get(&pane_id);
        let cursor_col = edit
            .filter(|e| e.editing)
            .map(|e| e.buffer.line_byte_col(e.buffer.cursor()))
            .filter(|(l, _)| *l == ix)
            .map(|(_, c)| c);
        // #1691: カーソルの隣の括弧とその対（編集中だけ。答えは版とカーソルが同じあいだ
        // バッファが使い回すので、表示中の行ごとに呼んでも探すのは 1 回）
        let bracket_cols = edit
            .filter(|e| e.editing)
            .and_then(|e| Some((e, e.buffer.bracket_match()?)))
            .map(|(e, found)| {
                found.ordered().map(|at| {
                    let (line, col) = e.buffer.line_byte_col(at);
                    (line == ix).then_some(col)
                })
            })
            .unwrap_or_default();
        let hit_ranges = edit
            .filter(|e| e.search_visible && !e.search_hits.is_empty())
            .and_then(|e| {
                let start = *self.preview_line_starts.get(&pane_id)?.get(ix)?;
                Some(search_hits_for_line(
                    &e.search_hits,
                    e.search_index,
                    start,
                    start + text_len,
                ))
            })
            .unwrap_or_default();
        // #1679: 言語サーバの診断（編集中だけ。写しは知らせのたびに差し替わる）
        let diagnostics = edit
            .filter(|e| e.editing)
            .and_then(|e| e.diagnostics.as_ref())
            .filter(|d| !d.items.is_empty())
            .map(|d| (&*d.items, ix));
        // #821: レイアウトの控えは **paint 時**に入れる。仮想リストは高さの見積もりで
        // item を `layout_as_root` するだけのことがあり、その `TextLayout` は
        // prepaint を通っていないので `bounds()` / `index_for_position()` が
        // panic する（gpui `elements/text.rs` は None を unwrap する）。
        // 実測: 描かれていない行を掴んだ瞬間にプロセスごと abort した
        // #1680: ⌘ホバー中の識別子（装飾は md リンクと同じ 1 実装）
        let hovered = self.code_symbol_hovered_on(pane_id, ix);
        let (element, _layout) = self.preview_code_line_sel(
            line,
            Some((ix + 1, number_width)),
            (sel_range, cursor_col, hovered, bracket_cols),
            &hit_ranges,
            diagnostics,
            Some((cx.entity().downgrade(), pane_id, ix)),
            cx,
        );
        // #821: 仮想リストの item は**伸ばしてくれる親を持たない**（`layout_as_root` で
        // 単独に解かれる）。幅を指定しないと行が content 幅（= 折り返さない最大幅）で
        // 解かれ、長い行の折り返しが消える。実測で 410px 幅の行が 3272px になった。
        // 100% にすると `list` が渡す可用幅へ吸い付き、旧経路（flex 列の stretch）と
        // 同じ幅・同じ折り返しになる
        element.w_full().into_any_element()
    }

    /// Markdown プレビューの 1 ブロックを組む（#826 の仮想リストから可視ブロックだけ呼ばれる）。
    ///
    /// 選択・検索・⌘ホバーは**呼ばれた時点の状態**から引き直す（理由は #821 と同じで、
    /// リストは `TakoApp` の描画を伴わないスクロールでも item を組み直すため）。
    /// 行番号・行頭バイトオフセット・コードブロック番号は render が 1 パスで作った
    /// `preview_md_block_index` / `preview_line_starts` から引くので、全ブロックを
    /// 組んでいたときと同じ座標系になる（`md_block_line_texts` の並びが正）
    pub(crate) fn render_preview_md_block(
        &mut self,
        pane_id: PaneId,
        ix: usize,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let empty = || div().into_any_element();
        let Some(meta) = self
            .preview_md_block_index
            .get(&pane_id)
            .and_then(|index| index.get(ix))
            .copied()
        else {
            return empty();
        };
        let Some(preview::PreviewContent::Markdown(blocks)) =
            self.previews.get(&pane_id).map(|s| &s.content)
        else {
            return empty();
        };
        let Some(block) = blocks.get(ix) else {
            return empty();
        };
        // ⌘ホバー中のリンク（当たり判定は文書全体の行番号で持っている）
        let hovered = self
            .preview_md_hovered_link
            .filter(|(pid, _)| *pid == pane_id)
            .and_then(|(_, idx)| {
                self.preview_md_link_hits
                    .get(&pane_id)
                    .and_then(|links| links.get(idx))
                    .map(|hit| (hit.line, hit.range.clone()))
            });
        let search = self
            .preview_edits
            .get(&pane_id)
            .filter(|e| e.search_visible && !e.search_hits.is_empty());
        let texts = self.preview_line_texts.get(&pane_id);
        let starts = self.preview_line_starts.get(&pane_id);
        let mut sels: Vec<MdLineSel> = Vec::with_capacity(meta.line_count);
        for offset in 0..meta.line_count {
            let line = meta.first_line + offset;
            let text_len = texts
                .and_then(|t| t.get(line))
                .map(String::len)
                .unwrap_or(0);
            let sel_range = self
                .preview_selections
                .get(&pane_id)
                .and_then(|s| s.range_for_line(line, text_len));
            let hit_ranges = search
                .zip(starts.and_then(|s| s.get(line)))
                .map(|(e, start)| {
                    search_hits_for_line(&e.search_hits, e.search_index, *start, start + text_len)
                })
                .unwrap_or_default();
            let hovered_link = hovered
                .as_ref()
                .filter(|(hit_line, _)| *hit_line == line)
                .map(|(_, range)| range.clone());
            sels.push(MdLineSel {
                sel_range,
                hit_ranges,
                hovered_link,
            });
        }
        let (element, layouts) =
            self.preview_md_block_sel(pane_id, block, &sels, meta.code_index, cx);

        // #826: レイアウトの控えは **paint 時**に入れる。仮想リストは高さの見積もりで
        // item を `layout_as_root` するだけのことがあり、その `TextLayout` は prepaint を
        // 通っていないので `bounds()` / `index_for_position()` が panic する（#821 で実測）
        let app = cx.entity().downgrade();
        let first_line = meta.first_line;
        let recorder = canvas(
            |_, _, _| (),
            move |_, _, _window, cx| {
                let Some(app) = app.upgrade() else {
                    return;
                };
                app.update(cx, |app, _| {
                    let Some(slots) = app.preview_text_layouts.get_mut(&pane_id) else {
                        return;
                    };
                    for (offset, layout) in layouts.iter().enumerate() {
                        if let Some(slot) = slots.get_mut(first_line + offset) {
                            *slot = layout.clone();
                        }
                    }
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();

        // #821 と同じ理由で `w_full` が要る（リストの item は伸ばしてくれる親を持たない）。
        // ブロック側は幅を持たず親の stretch に頼っているので、包む器は
        // 旧経路のコンテナと同じ **flex 列**にする（幅・折り返しが変わらない）
        div()
            .w_full()
            .flex()
            .flex_col()
            .relative()
            .child(element)
            .child(recorder)
            .into_any_element()
    }

    /// 選択ハイライト + 検索ヒットハイライト付きコード行。返した TextLayout は
    /// StyledText と共有され、ヒットテストとキャレット位置を実描画の shaping に一致させる。
    ///
    /// `record` を渡すと、**実際に描かれたときだけ** `preview_text_layouts` の
    /// その行の枠へレイアウトを控える（#821）。キャレット用の canvas に相乗りするので
    /// 要素は増えない。prepaint を通っていないレイアウトを外へ出さないための仕組みで、
    /// 出すと `bounds()` の unwrap でプロセスごと落ちる
    #[allow(clippy::too_many_arguments)]
    fn preview_code_line_sel(
        &self,
        line: &preview::Line,
        number: Option<(usize, usize)>,
        interaction: CodeLineInteraction,
        search_hit_ranges: &[(usize, usize, bool)],
        diagnostics: Option<(&[tako_core::lsp::diagnostic::Diagnostic], usize)>,
        record: Option<(gpui::WeakEntity<Self>, PaneId, usize)>,
        _cx: &mut Context<Self>,
    ) -> (gpui::Div, TextLayout) {
        let (sel_range, cursor_col, hovered, bracket_cols) = interaction;
        let theme = &self.theme;
        let mut text = String::new();
        let mut highlights: Vec<(std::ops::Range<usize>, HighlightStyle)> = Vec::new();
        for span in line {
            let start = text.len();
            text.push_str(&span.text);
            let style = HighlightStyle {
                // syntect はダーク配色固定。ライトの面で読める明度へ落とす（#669）
                color: span.color.map(|c| hsla(theme.adapt_syntax_color(c))),
                font_weight: span.bold.then_some(FontWeight::BOLD),
                font_style: span.italic.then_some(FontStyle::Italic),
                ..HighlightStyle::default()
            };
            if span.color.is_some() || span.bold || span.italic {
                highlights.push((start..text.len(), style));
            }
        }
        // #1679: 診断の範囲は**描く文字列そのもの**から切る（行の本文とバイト位置がずれない）
        let line_len = text.len();
        let diagnostic_spans = diagnostics
            .map(|(items, ix)| tako_core::lsp::diagnostic::line_spans(items, ix, &text))
            .unwrap_or_default();
        if text.is_empty() {
            text.push(' ');
        }
        // 行末・空行を指す幅 0 の診断は、行末の外の 1 文字ぶん（空白）の下へ引く
        if text.len() == line_len && diagnostic_spans.iter().any(|d| d.past_end) {
            text.push(' ');
        }
        // 波線は重大度で色を変える。並びは軽い順なので、重なったら重い色が勝つ
        // （`merge_highlights` は後から積んだ装飾で上書きする）。選択・検索は背景色だけなので
        // 同じ文字に重なっても下線は残る
        for span in &diagnostic_spans {
            highlights.push((
                span.range.clone(),
                HighlightStyle {
                    underline: Some(gpui::UnderlineStyle {
                        color: Some(hsla(diagnostic_color(theme, span.severity))),
                        thickness: px(DIAGNOSTIC_UNDERLINE_THICKNESS),
                        wavy: true,
                    }),
                    ..HighlightStyle::default()
                },
            ));
        }
        // #1680: ⌘ホバー中の識別子。構文色 → 診断の波線 → ⌘ホバー → 検索 → 選択の順
        // （merge_highlights は後の指定が勝つ = md の MdSelectionSink と同じ重ね順）
        if let Some(range) = hovered.as_ref() {
            crate::md_view::push_hovered_link_highlight(&mut highlights, &text, range, theme);
        }
        // #1691: 対応括弧の 2 文字（括弧は 1 バイト）。背景だけ塗るので、検索・選択が
        // 重なればそちらが勝ち、構文色と波線は残る
        for col in bracket_cols.into_iter().flatten() {
            if text
                .as_bytes()
                .get(col)
                .is_some_and(u8::is_ascii_punctuation)
            {
                highlights.push((
                    col..col + 1,
                    HighlightStyle {
                        background_color: Some(bracket_match_background(theme)),
                        ..HighlightStyle::default()
                    },
                ));
            }
        }
        // 検索ヒットハイライト（選択より先に追加し、選択が上に重なるようにする）
        for &(start, end, is_current) in search_hit_ranges {
            let s = snap_to_char_boundary(&text, start.min(text.len()));
            let e = snap_to_char_boundary(&text, end.min(text.len()));
            if s < e {
                highlights.push((
                    s..e,
                    HighlightStyle {
                        background_color: Some(if is_current {
                            hsla_alpha(theme.yellow, 0.5)
                        } else {
                            hsla_alpha(theme.yellow, 0.2)
                        }),
                        ..HighlightStyle::default()
                    },
                ));
            }
        }
        // 選択ハイライト
        if let Some((start, end)) = sel_range {
            let s = snap_to_char_boundary(&text, start.min(text.len()));
            let e = snap_to_char_boundary(&text, end.min(text.len()));
            if s < e {
                highlights.push((
                    s..e,
                    HighlightStyle {
                        background_color: Some(hsla_alpha(theme.accent, 0.35)),
                        ..HighlightStyle::default()
                    },
                ));
            }
        }
        let highlights = merge_highlights(highlights);
        let caret_byte = cursor_col.map(|col| snap_to_char_boundary(&text, col.min(text.len())));
        let code_el = StyledText::new(text).with_default_highlights(&self.text_style(), highlights);
        let text_layout = code_el.layout().clone();
        let caret_layout = text_layout.clone();
        let caret_color = hsla(theme.accent);
        let caret_canvas = canvas(
            |_, _, _| (),
            move |_, _, window, cx| {
                // #821: ここまで来た = この行は実際に描かれた（prepaint 済みで
                // bounds が入っている）。控えるのはこの瞬間だけ
                if let Some((entity, pane_id, ix)) = &record {
                    if let Some(entity) = entity.upgrade() {
                        let layout = caret_layout.clone();
                        let height = f32::from(caret_layout.bounds().size.height);
                        let single = f32::from(caret_layout.line_height());
                        entity.update(cx, |app, _| {
                            if let Some(slot) = app
                                .preview_text_layouts
                                .get_mut(pane_id)
                                .and_then(|slots| slots.get_mut(*ix))
                            {
                                *slot = Some(layout);
                            }
                            // #2757: 背の高い行は器の外へ出ても実寸を覚えておく
                            app.note_row_height(*pane_id, *ix, height, single);
                        });
                    }
                }
                if let Some(origin) =
                    caret_byte.and_then(|byte| caret_layout.position_for_index(byte))
                {
                    window.paint_quad(fill(
                        Bounds::new(origin, gpui::size(px(1.5), caret_layout.line_height())),
                        caret_color,
                    ));
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();

        let element =
            if let Some((n, width)) = number {
                let num_label = format!("{n:>width$}  ");
                let num_len = num_label.len();
                div()
                    .flex()
                    .flex_row()
                    .child(div().flex_none().child(
                        StyledText::new(num_label).with_default_highlights(
                            &self.text_style(),
                            vec![(
                                0..num_len,
                                HighlightStyle {
                                    color: Some(hsla_alpha(theme.tab_inactive_foreground, 0.5)),
                                    ..HighlightStyle::default()
                                },
                            )],
                        ),
                    ))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w(px(0.0))
                            .child(code_el)
                            .child(caret_canvas),
                    )
            } else {
                div().relative().child(code_el).child(caret_canvas)
            };
        (element, text_layout)
    }

    /// 選択ハイライト + 検索ヒットハイライト付き Markdown ブロック + 実描画 TextLayout。
    ///
    /// 幾何とテーマ色は [`crate::md_view::render_block`] に一本化してあり（アップデート
    /// 詳細画面と共有。#690）、ここは**インタラクション層**だけを受け皿として足す:
    /// 選択・検索・⌘ホバーのハイライト、TextLayout の控え、コピーボタン。
    ///
    /// `lines` は `md_block_line_texts` と同じ順序・同じ個数の選択行情報。返す TextLayout も
    /// 同じ順序・同じ個数で、ヒットテストと選択の座標系を実描画の shaping に一致させる。
    /// 表だけが 1 ブロック = 複数行（セル）になる（Issue #656）。
    fn preview_md_block_sel(
        &self,
        pane_id: PaneId,
        block: &preview::MdBlock,
        lines: &[MdLineSel],
        code_index: Option<usize>,
        cx: &mut Context<Self>,
    ) -> (gpui::AnyElement, Vec<Option<TextLayout>>) {
        let theme = self.theme.clone();
        // #1772: 見出し・コードブロック・余白・行の高さの基準も本文の文字サイズ
        // （段落の字は本文の器から継承する。ここを `theme.font_size` にすると
        // 拡大しても段落だけが大きく、見出しと行間は既定のまま食い違う）
        let base = self.preview_body_font_size(pane_id);
        let mut sink = MdSelectionSink {
            app: self,
            cx,
            pane_id,
            lines,
            line: 0,
            layouts: Vec::with_capacity(lines.len()),
        };
        let element = crate::md_view::render_block(&theme, base, block, code_index, &mut sink);
        let layouts = sink.layouts;
        debug_assert_eq!(
            layouts.len(),
            lines.len(),
            "描画した行数と選択行数が一致していない（md_block_line_texts と順序を揃える）"
        );
        (element, layouts)
    }

    /// コードブロック右上のコピーボタン（#680）。
    ///
    /// 常時表示だが待機中はアイコンのみ・淡色で控えめにし、ホバーとコピー直後だけ
    /// 濃くする。**「ホバーで初めて現れる」方式（`opacity(0)` + `group_hover`）は
    /// 採らない**: 実機（隔離 GUI + 実マウス）でホバーしても復帰せず、ボタンが
    /// 一度も見えないことを実測したため。見えないボタンは押せないので常時表示が正。
    /// コピー本体は CLI / MCP と同じ `copy_preview_code_block` を通す（開発不変条件）
    fn md_code_copy_button(
        &self,
        pane_id: PaneId,
        index: usize,
        group: SharedString,
        base: f32,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let theme = &self.theme;
        let copied = self.preview_md_copied.is_some_and(|(pid, i, at)| {
            pid == pane_id && i == index && at.elapsed() < MD_COPY_FEEDBACK
        });
        let (icon, color) = if copied {
            (crate::file_icons::ui_icon::CHECK, theme.green)
        } else {
            (crate::file_icons::ui_icon::COPY, theme.text_secondary)
        };
        let icon_size = base * 0.85;
        div()
            .id(("md-code-copy", (pane_id.as_u64() << 20) | index as u64))
            .absolute()
            .top(px(base * 0.25))
            .right(px(base * 0.25))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(base * 0.3))
            .px(px(base * 0.4))
            .py(px(base * 0.2))
            .rounded(px(4.0))
            .border_1()
            .border_color(hsla_alpha(
                if copied {
                    theme.green
                } else {
                    theme.border_default
                },
                if copied { 1.0 } else { 0.7 },
            ))
            .bg(hsla_alpha(
                theme.surface_highlight,
                if copied { 1.0 } else { 0.8 },
            ))
            .text_size(px(base * 0.78))
            .line_height(px(base))
            .text_color(hsla(color))
            // 常時表示だが控えめ（アイコンのみ・淡色）。ホバー・コピー直後だけ濃くする。
            // 「ホバーで初めて現れる」方式（opacity 0 + group_hover）は GPUI で
            // 実機のホバー復帰が発火しないことを実測したので採らない（#680）
            .opacity(if copied { 1.0 } else { 0.55 })
            .group_hover(group, |d| d.opacity(1.0))
            .hover(|d| d.opacity(1.0).bg(hsla(theme.surface_hover)))
            .cursor(CursorStyle::PointingHand)
            .child(
                svg()
                    .path(icon)
                    .w(px(icon_size))
                    .h(px(icon_size))
                    .flex_none()
                    .text_color(hsla(color)),
            )
            // 待機中はアイコンだけ（狭いペインで本文へ被る面積を最小にする）。
            // コピー直後は文字で成功をはっきり伝える
            .children(copied.then(|| SharedString::from(crate::ui_text::preview::code_copied())))
            // 下のプレビューでテキスト選択が始まらないようにする（他のボタンと同じ）
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _: &MouseDownEvent, _, cx| cx.stop_propagation()),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.preview_code_copy_clicked(pane_id, index, cx);
                // フィードバックの終わりで元の見た目へ戻す（2 秒ポーリング待ちにしない）
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(MD_COPY_FEEDBACK).await;
                    let _ = this.update(cx, |app, cx| {
                        if app
                            .preview_md_copied
                            .is_some_and(|(_, _, at)| at.elapsed() >= MD_COPY_FEEDBACK)
                        {
                            app.preview_md_copied = None;
                        }
                        cx.notify();
                    });
                })
                .detach();
                cx.stop_propagation();
                cx.notify();
            }))
            .into_any_element()
    }

    /// チェンジログビューのトグル（Issue #338）。
    ///
    /// CLI / MCP の `tako preview-changelog` と同じ dispatch を通す。開くときの `git rev-parse` /
    /// `git log --follow` は `dispatch_off_ui` で background へ出し、UI スレッドで待たない（#2014）。
    /// 取っている間の重ね押しは無視し、上限に達した等の失敗は通知欄へ知らせる
    pub(crate) fn toggle_preview_changelog(
        &mut self,
        pane_id: PaneId,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self.previews.contains_key(&pane_id) || !self.preview_changelog_pending.insert(pane_id)
        {
            return;
        }
        let request = tako_control::protocol::Request::PreviewChangelog {
            pane: Some(pane_id.as_u64()),
            enabled: Some(!self.preview_changelogs.contains_key(&pane_id)),
            max_count: None,
            expand: None,
        };
        self.dispatch_off_ui(request, PaneOrigin::User, cx, move |app, result, cx| {
            app.preview_changelog_pending.remove(&pane_id);
            if let Err(e) = result {
                app.notify_ui_op_failed(
                    crate::sidebar::NoticeArea::Preview,
                    crate::sidebar::NoticeArm::Issue2014,
                    crate::ui_text::preview::op_changelog(),
                    None,
                    &e.to_string(),
                );
            }
            cx.notify();
        });
        cx.notify();
    }

    /// Code Runner: 再生ボタン / ドロップダウンのプロファイルの行 → dispatch `Run`（#453 M4）。
    /// プロファイルは渡さない: 選んだプロファイルは保存した実行設定（#1731）として dispatch が重ねる
    /// （CLI `tako run <file>` と同じ選び方になる。#1733 で `preview_run_selected` を廃止）
    pub(crate) fn run_preview_file(
        &mut self,
        pane_id: PaneId,
        path: &std::path::Path,
        cx: &mut gpui::Context<Self>,
    ) {
        // 未保存の編集は dispatch `Run` が走らせる前に保存する（#1662。`tako run` /
        // MCP `tako_run` と同じ 1 実装。保存できなければ Err で返り、下の通知欄に出る）
        // #3026: SSH 先のプレビューの未保存の編集は、押し出し（ssh / sftp）を UI スレッドで待たない段を通す
        // （IPC の受け口と同じ `dispatch_off_ui`。ローカルのファイルは準備が `None` = 従来どおりその場で dispatch する）
        let path_text = path.to_string_lossy().to_string();
        self.dispatch_off_ui(
            tako_control::protocol::Request::Run {
                path: path_text.clone(),
                pane: Some(pane_id.as_u64()),
                tab: None,
                profile: None,
                command: None,
                direction: Some(tako_control::protocol::Direction::Down),
                ratio: Some(0.3),
                auto_close: None,
                focus: Some(true),
                // 再生ボタンは保存した実行先（#1734）に従う。無ければ同じファイルの実行ペインを
                // 使い回す（#1657）
                new_pane: None,
            },
            PaneOrigin::User,
            cx,
            move |this, result, cx| this.finish_run_preview_file(pane_id, &path_text, result, cx),
        );
    }

    /// 再生ボタンの `Run` の後始末（#3026 で `run_preview_file` から切り出した。中身は前と同じ）。
    /// 段を通った回は着地の後処理（`after_dispatch`）がペインを立て終えているので、ここの 2 つの列は空
    fn finish_run_preview_file(
        &mut self,
        pane_id: PaneId,
        path: &str,
        result: Result<serde_json::Value, tako_control::DispatchError>,
        cx: &mut gpui::Context<Self>,
    ) {
        match result {
            Ok(_) => {
                for (pane, options) in std::mem::take(&mut self.pending_attach) {
                    if let Err(e) = self.spawn_session(pane, options, cx) {
                        // #1422: ペインは下で消える。無言だと「押したのに何も起きない」
                        // ようにしか見えないので、消す前に理由を通知欄へ出す
                        self.notify_ui_op_failed(
                            crate::sidebar::NoticeArea::Preview,
                            crate::sidebar::NoticeArm::Issue1422,
                            crate::ui_text::preview::op_run_file(),
                            Some(path),
                            &e.to_string(),
                        );
                        self.remove_pane(pane, cx);
                    }
                }
                for (pane, data) in std::mem::take(&mut self.pending_writes) {
                    if let Some(session) = self.terminals.get(&pane) {
                        session.write(data);
                    }
                }
            }
            Err(e) => {
                if let Some(edit) = self.preview_edits.get_mut(&pane_id) {
                    edit.message = Some(format!("{e}"));
                }
            }
        }
        cx.notify();
    }

    /// チェンジログビューの本文描画（Issue #338）
    fn render_changelog_body(
        &self,
        pane_id: PaneId,
        data: &preview::ChangelogData,
        theme: &Theme,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        if data.entries.is_empty() {
            return vec![div()
                .p_4()
                .text_color(hsla_alpha(theme.foreground, 0.5))
                .child(SharedString::from(if data.repo_root.is_none() {
                    crate::ui_text::preview::not_in_git()
                } else {
                    crate::ui_text::preview::no_history()
                }))
                .into_any_element()];
        }
        let mut elements: Vec<gpui::AnyElement> = Vec::new();
        for (idx, entry) in data.entries.iter().enumerate() {
            let c = &entry.commit;
            let is_expanded = entry.expanded_diff.is_some();
            let hash = c.short_hash.clone();
            let commit_hash_full = c.hash.clone();
            elements.push(
                div()
                    .id(("changelog-entry", (pane_id.as_u64() * 10000 + idx as u64)))
                    .flex()
                    .flex_col()
                    .w_full()
                    .border_b_1()
                    .border_color(hsla_alpha(theme.border_default, 0.3))
                    .child(
                        div()
                            .id(("cl-row", (pane_id.as_u64() * 10000 + idx as u64)))
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .px_2()
                            .py_1()
                            .cursor_pointer()
                            .hover(|d| d.bg(rgba_alpha(theme.surface_hover, 0.5)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_changelog_diff(pane_id, &commit_hash_full, cx);
                            }))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_1()
                                    .child(SharedString::from(if is_expanded { "v" } else { ">" }))
                                    .child(
                                        div()
                                            .text_color(hsla(theme.accent))
                                            .child(SharedString::from(hash)),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .overflow_x_hidden()
                                    .child(SharedString::from(c.subject.clone())),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_color(hsla_alpha(theme.foreground, 0.5))
                                    .text_xs()
                                    .child(SharedString::from(format!(
                                        "{} / {}",
                                        c.author, c.date_relative
                                    ))),
                            ),
                    )
                    .when(is_expanded, |d| {
                        let hunks = entry.expanded_diff.as_deref().unwrap_or(&[]);
                        d.child(self.render_changelog_diff(hunks, theme))
                    })
                    .into_any_element(),
            );
        }
        elements
    }

    /// 外部変更の競合の帯（#1659）。タイトルバーの直下に出し、2 択と差分を置く。
    ///
    /// ボタンは CLI / MCP と同じ口を呼ぶ（上書き = `save_preview_from_gui(force)` =
    /// `tako edit save --force`、読み直し = `revert_preview_local` = `tako edit reload`、
    /// 差分 = `TextBuffer::disk_diff` = `tako edit diff`）。印は絵文字を使わず GPUI の矩形で描く。
    ///
    /// リモート（SSH 先）の競合（#1833）は同じ帯に出し、ボタンは上書き保存だけにする。
    /// 差分と読み直しはローカルの写しが相手で、リモートの今の中身を見ない（読み直しは
    /// `remote_revert_unsupported` で断られる）ので、押しても抜けられないボタンを出さない
    fn render_conflict_bar(
        &self,
        pane_id: PaneId,
        conflict: preview::DiskConflict,
        diff: Option<std::sync::Arc<tako_core::DiskDiff>>,
        autosave: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let deleted = conflict.state == tako_core::DiskState::Deleted;
        let remote = conflict.remote;
        let key = pane_id.as_u64();
        // 実矩形は visual-test が実マウスで押すために記録する（キーは `<id>-<ペイン>`。
        // 検索欄のトグルと同じ置き方 = #1653）
        let button = |id: &'static str, label: &'static str| {
            let probe = self.panel_click_probe_bounds.clone();
            let probe_key = format!("{id}-{key}");
            div()
                .id((id, key))
                .relative()
                .flex_none()
                .px(px(6.0))
                .py(px(1.0))
                .rounded_sm()
                .cursor_pointer()
                .border_1()
                .border_color(hsla_alpha(theme.yellow, 0.5))
                .text_color(hsla(theme.foreground))
                .hover(|d| d.bg(rgba_alpha(theme.yellow, 0.2)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|_, _: &MouseDownEvent, _, cx| cx.stop_propagation()),
                )
                .child(label)
                // 記録は上書きのみ（render 冒頭でクリアすると空を読む窓ができる。#315）
                .child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, _, _, _| {
                            probe.borrow_mut().insert(probe_key.clone(), bounds);
                        },
                    )
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
                )
        };
        let message = if remote {
            crate::ui_text::preview::conflict_remote_changed()
        } else if deleted {
            crate::ui_text::preview::conflict_deleted()
        } else {
            crate::ui_text::preview::conflict_changed()
        };
        // 文面の行とボタンの行を分ける（半幅のペインでもボタンに押されて文面が切れない）
        let notice = div()
            .flex()
            .flex_row()
            .items_start()
            .gap(px(6.0))
            .px(px(8.0))
            .pt(px(4.0))
            // 印: 黄色の縦棒（GPUI の矩形。絵文字・記号の字形に頼らない）
            .child(
                div()
                    .flex_none()
                    .mt(px(1.0))
                    .w(px(3.0))
                    .h(px(14.0))
                    .rounded(px(1.5))
                    .bg(hsla(theme.yellow)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .text_color(hsla(theme.foreground))
                    .child(SharedString::from(if autosave {
                        format!(
                            "{message} \u{00B7} {}",
                            crate::ui_text::preview::conflict_autosave_paused()
                        )
                    } else {
                        message.to_string()
                    })),
            );
        let row = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .justify_end()
            .items_center()
            .gap(px(6.0))
            .px(px(8.0))
            .py(px(4.0))
            .when(!remote, |d| {
                d.child(
                    button(
                        "preview-conflict-diff",
                        if diff.is_some() {
                            crate::ui_text::preview::conflict_hide_diff()
                        } else {
                            crate::ui_text::preview::conflict_show_diff()
                        },
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.toggle_conflict_diff(pane_id);
                        cx.notify();
                    })),
                )
            })
            .child(
                button(
                    "preview-conflict-overwrite",
                    if deleted {
                        crate::ui_text::preview::conflict_recreate()
                    } else {
                        crate::ui_text::preview::conflict_overwrite()
                    },
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    // ⌘S と同じ 1 実装（#3189）で、リモート由来なら背景で押し出す（#966）。上書きなので
                    // リモートの競合も踏み越える（#1833。force 無しだと同じ競合で断られる）
                    this.save_preview_from_gui(pane_id, true, cx);
                })),
            )
            .when(!deleted && !remote, |d| {
                d.child(
                    button(
                        "preview-conflict-reload",
                        crate::ui_text::preview::conflict_reload(),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        if let Err(message) = this.revert_preview_local(pane_id) {
                            if let Some(edit) = this.preview_edits.get_mut(&pane_id) {
                                edit.message = Some(message);
                            }
                        }
                        cx.notify();
                    })),
                )
            });
        let body = diff.map(|diff| {
            let legend =
                crate::ui_text::preview::conflict_diff_legend(diff.diff.added, diff.diff.removed);
            div()
                .id(("preview-conflict-diff-body", key))
                .max_h(px(240.0))
                .overflow_y_scroll()
                .border_t_1()
                .border_color(hsla_alpha(theme.yellow, 0.3))
                .child(
                    div()
                        .px_4()
                        .py(px(2.0))
                        .text_xs()
                        .text_color(hsla_alpha(theme.foreground, 0.6))
                        .child(SharedString::from(legend)),
                )
                .child(self.render_changelog_diff(&diff.diff.hunks, theme))
                .when(diff.diff.truncated, |d| {
                    d.child(
                        div()
                            .px_4()
                            .py(px(2.0))
                            .text_xs()
                            .text_color(hsla_alpha(theme.foreground, 0.6))
                            .child(crate::ui_text::preview::conflict_diff_truncated()),
                    )
                })
        });
        div()
            .id(("preview-conflict", key))
            .flex_none()
            .w_full()
            .flex()
            .flex_col()
            .text_size(px(11.0))
            .bg(rgba_alpha(theme.yellow, 0.12))
            .border_b_1()
            .border_color(hsla_alpha(theme.yellow, 0.5))
            .child(notice)
            .child(row)
            .children(body)
            .into_any_element()
    }

    /// チェンジログの diff 展開描画
    fn render_changelog_diff(
        &self,
        hunks: &[tako_core::DiffHunk],
        theme: &Theme,
    ) -> gpui::AnyElement {
        if hunks.is_empty() {
            return div()
                .px_4()
                .py_1()
                .text_color(hsla_alpha(theme.foreground, 0.5))
                .text_xs()
                .child(SharedString::from(crate::ui_text::preview::no_diff()))
                .into_any_element();
        }
        let mut elements: Vec<gpui::AnyElement> = Vec::new();
        for hunk in hunks {
            elements.push(
                div()
                    .px_4()
                    .py(px(1.0))
                    .text_color(hsla_alpha(theme.accent, 0.7))
                    .text_xs()
                    .child(SharedString::from(hunk.header.clone()))
                    .into_any_element(),
            );
            for line in &hunk.lines {
                let (bg, color, prefix) = match line.kind {
                    tako_core::DiffLineKind::Add => {
                        (rgba_alpha(theme.green, 0.15), hsla(theme.green), "+")
                    }
                    tako_core::DiffLineKind::Remove => {
                        (rgba_alpha(theme.red, 0.15), hsla(theme.red), "-")
                    }
                    tako_core::DiffLineKind::Context => (
                        rgba_alpha(theme.background, 0.0),
                        hsla_alpha(theme.foreground, 0.6),
                        " ",
                    ),
                };
                elements.push(
                    div()
                        .px_4()
                        .bg(bg)
                        .text_color(color)
                        .text_xs()
                        .child(SharedString::from(format!("{}{}", prefix, line.content)))
                        .into_any_element(),
                );
            }
        }
        div()
            .w_full()
            .bg(rgba_alpha(theme.surface_1, 0.5))
            .pb_1()
            .children(elements)
            .into_any_element()
    }

    /// 変更履歴の行のクリック = その 1 コミットの diff の展開 / 折りたたみ（Issue #338）。
    ///
    /// CLI / MCP の `tako preview-changelog --expand` と同じ dispatch を通す。展開の `git diff` は
    /// `dispatch_off_ui` で background へ出し、UI スレッドで待たない（#2150）。取っている間の同じ行の
    /// 重ね押しは無視し、上限に達した等の失敗は通知欄へ知らせる
    pub(crate) fn toggle_changelog_diff(
        &mut self,
        pane_id: PaneId,
        hash: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let key = (pane_id, hash.to_string());
        if !self.preview_changelogs.contains_key(&pane_id)
            || !self.preview_changelog_diff_pending.insert(key.clone())
        {
            return;
        }
        let request = tako_control::protocol::Request::PreviewChangelog {
            pane: Some(pane_id.as_u64()),
            enabled: None,
            max_count: None,
            expand: Some(hash.to_string()),
        };
        self.dispatch_off_ui(request, PaneOrigin::User, cx, move |app, result, cx| {
            app.preview_changelog_diff_pending.remove(&key);
            if let Err(e) = result {
                app.notify_ui_op_failed(
                    crate::sidebar::NoticeArea::Preview,
                    crate::sidebar::NoticeArm::Issue2150,
                    crate::ui_text::preview::op_changelog_diff(),
                    None,
                    &e.to_string(),
                );
            }
            cx.notify();
        });
        cx.notify();
    }
}

/// 検索/置換フィールドのテキストにカーソル（|）と IME 未確定テキストを差し込んで
/// 表示用文字列を作る。`ime_text` が Some の場合はカーソル位置に [未確定] を挿入する。
fn render_field_with_cursor(
    text: &str,
    cursor: usize,
    focused: bool,
    ime_text: Option<&str>,
) -> String {
    if !focused {
        if text.is_empty() {
            return " ".into();
        }
        return text.to_string();
    }
    // カーソルはバイト位置。クエリだけ差し替わる経路（`tako preview-search`）では文字の
    // 途中を指したまま残るので、文字境界へ丸めてから分ける（#1728。末尾超えは末尾へ寄る）
    let (before, after) = text.split_at(text.floor_char_boundary(cursor));
    if let Some(ime) = ime_text.filter(|t| !t.is_empty()) {
        return format!("{before}[{ime}]{after}");
    }
    if text.is_empty() {
        "|".to_string()
    } else {
        format!("{before}|{after}")
    }
}

/// 対応括弧の強調の背景（#1691）。選択（accent）・検索（yellow）と見分けがつく色
fn bracket_match_background(theme: &tako_core::Theme) -> gpui::Hsla {
    hsla_alpha(theme.teal, 0.4)
}

/// 検索ヒットのうち行に重なる部分を行内バイト範囲のリストとして返す。
/// `is_current` が true のヒットは `(start, end, true)` で区別する。
/// `line_start` / `line_end` は文書全体のバイト位置。
fn search_hits_for_line(
    hits: &[tako_core::SearchHit],
    current_index: usize,
    line_start: usize,
    line_end: usize,
) -> Vec<(usize, usize, bool)> {
    let mut result = Vec::new();
    for (i, hit) in hits.iter().enumerate() {
        if hit.end <= line_start || hit.start >= line_end {
            continue;
        }
        let s = hit.start.max(line_start) - line_start;
        let e = hit.end.min(line_end) - line_start;
        result.push((s, e, i == current_index));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #1650: 行頭オフセットが改行コードの長さを仮定しない。
    ///
    /// 編集中の行頭は `TextBuffer` の行頭索引（#1660）を写すので、それが描画の行
    /// （syntect の `LinesWithEndings` の切り方）と添字で対応することを見る。
    /// 末尾が改行で終わる本文では索引の方が 1 つ多い（その後ろの空行 = カーソルを置ける）が、
    /// 描画は添字で引くだけなので困らない
    #[test]
    fn 行頭オフセットがcrlfでもバッファのバイト位置と一致する() {
        let starts_of = |text: &str| {
            tako_core::TextBuffer::from_text(std::path::PathBuf::from("/tmp/x.rs"), text.into())
                .line_starts()
                .to_vec()
        };
        for text in ["abc\r\ndef\r\n", "abc\ndef\n", "a\r\nb\nc", "", "x"] {
            let starts = starts_of(text);
            let lines: Vec<&str> = syntect::util::LinesWithEndings::from(text).collect();
            assert!(starts.len() >= lines.len(), "{text:?} の行数");
            for (i, start) in starts.iter().take(lines.len()).enumerate() {
                assert!(text[*start..].starts_with(lines[i]), "{text:?} の {i} 行目");
            }
        }
        // CRLF では行区切りが 2 バイト（旧実装の「表示文字数 + 1」は 0, 4, 8 だった）
        assert_eq!(starts_of("abc\r\ndef\r\nghi"), vec![0, 5, 10]);
        assert_eq!(starts_of("abc\ndef\nghi"), vec![0, 4, 8]);
    }

    #[test]
    fn render_field_cursor_and_ime() {
        assert_eq!(render_field_with_cursor("abc", 1, true, None), "a|bc");
        assert_eq!(render_field_with_cursor("abc", 0, true, None), "|abc");
        assert_eq!(render_field_with_cursor("", 0, true, None), "|");
        assert_eq!(render_field_with_cursor("abc", 0, false, None), "abc");
        assert_eq!(render_field_with_cursor("", 0, false, None), " ");
        assert_eq!(
            render_field_with_cursor("ab", 1, true, Some("変換")),
            "a[変換]b"
        );
        assert_eq!(render_field_with_cursor("ab", 1, true, Some("")), "a|b");
    }

    // ---- #1728: 実行コマンドの見出しは文字境界で切る ----

    /// Issue #1728 の例 1（68 バイト / 32 文字。60 バイト目が「終」の途中）
    const RUN_CMD_EX1: &str = "python3 'aデータ解析結果のまとめレポート最終版.py'";
    /// Issue #1728 の例 2（63 バイト / 37 文字。40 バイト目が「析」の途中）
    const RUN_CMD_EX2: &str = "python3 'report_最終版_データ解析結果まとめ_v2.py'";
    /// 4 バイト文字（58 バイト。40 バイト目が絵文字の途中）
    const RUN_CMD_EMOJI: &str = "sh './🎉🎉🎉🎉🎉🎉🎉🎉🎉🎉🎉🎉.sh'";

    /// 実行メニュー（40）/ ツールチップ（60）が呼ぶ切り詰め
    fn cut(cmd: &str, max: usize) -> String {
        tako_core::text::truncate_chars(cmd, max)
    }

    /// 結果が「入力の先頭を文字境界で切ったもの（切ったなら末尾に `…`）」で、
    /// `…` を含めて `max` 文字以内であること
    fn assert_cut_on_char_boundary(cmd: &str, max: usize, out: &str) {
        let head = out.strip_suffix('…').unwrap_or(out);
        assert!(
            cmd.starts_with(head),
            "{cmd:?} の先頭になっていない: {out:?}"
        );
        assert!(
            cmd.is_char_boundary(head.len()),
            "{cmd:?} を {} バイト目（文字の途中）で切った",
            head.len()
        );
        assert!(
            out.chars().count() <= max,
            "{max} 文字を超えた（{} 文字）: {out:?}",
            out.chars().count()
        );
        if out != cmd {
            assert!(out.ends_with('…'), "切ったのに `…` が付いていない: {out:?}");
        }
    }

    #[test]
    fn 実行コマンドの見出しはissueの例1で落ちない() {
        for max in [60, 40] {
            let out = cut(RUN_CMD_EX1, max);
            assert_cut_on_char_boundary(RUN_CMD_EX1, max, &out);
        }
    }

    #[test]
    fn 実行コマンドの見出しはissueの例2で落ちない() {
        for max in [40, 60] {
            let out = cut(RUN_CMD_EX2, max);
            assert_cut_on_char_boundary(RUN_CMD_EX2, max, &out);
        }
    }

    #[test]
    fn 実行コマンドの見出しは絵文字の途中で切らない() {
        let out = cut(RUN_CMD_EMOJI, 40);
        assert_cut_on_char_boundary(RUN_CMD_EMOJI, 40, &out);
        // 22 文字しかないので切らない
        assert_eq!(out, RUN_CMD_EMOJI);
        // 文字数の上限を割り込ませると絵文字の手前で切れる
        let short = cut(RUN_CMD_EMOJI, 10);
        assert_cut_on_char_boundary(RUN_CMD_EMOJI, 10, &short);
        assert_eq!(short, "sh './🎉🎉🎉…");
    }

    #[test]
    fn 実行コマンドの見出しは上限ちょうどなら切らない() {
        // ちょうど 40 文字（うち 30 文字が 3 バイト文字）は切らずにそのまま出す
        let exact = format!("python3 '{}'", "あ".repeat(30));
        assert_eq!(exact.chars().count(), 40);
        assert_eq!(cut(&exact, 40), exact);
        // 1 文字あふれたら `…` を含めて 40 文字へ収める
        let over = format!("python3 '{}'", "あ".repeat(31));
        let out = cut(&over, 40);
        assert_cut_on_char_boundary(&over, 40, &out);
        assert_eq!(out.chars().count(), 40);
        assert_eq!(out, format!("python3 '{}…", "あ".repeat(30)));
    }

    #[test]
    fn 実行コマンドの見出しはasciiだけでも上限内で切る() {
        let short = "python3 ./main.py";
        assert_eq!(cut(short, 40), short);
        let long = format!("python3 ./{}.py", "a".repeat(50));
        let out = cut(&long, 40);
        assert_cut_on_char_boundary(&long, 40, &out);
        assert_eq!(out, format!("python3 ./{}…", "a".repeat(29)));
    }

    #[test]
    fn 実行コマンドの見出しは空と結合文字でも落ちない() {
        assert_eq!(cut("", 40), "");
        // 濁点を合成文字で書いた「が」（macOS のファイル名は NFD で届くことがある）。
        // 基底文字と濁点のあいだで切れることはあるが（見た目の欠け）、落ちはしない
        let nfd = format!("python3 '{}.py'", "か\u{3099}".repeat(20));
        for max in [40, 41, 42] {
            let out = cut(&nfd, max);
            assert_cut_on_char_boundary(&nfd, max, &out);
        }
    }

    /// 全位置の総当たり: どの上限で切っても落ちず、文字境界で終わる
    #[test]
    fn 実行コマンドの見出しはどの上限でも文字境界で終わる() {
        let nfd = format!("python3 '{}.py'", "か\u{3099}".repeat(20));
        for cmd in [RUN_CMD_EX1, RUN_CMD_EX2, RUN_CMD_EMOJI, nfd.as_str()] {
            for max in 1..=cmd.len() + 1 {
                let out = cut(cmd, max);
                assert_cut_on_char_boundary(cmd, max, &out);
            }
        }
    }

    /// #1728: 検索欄のカーソルが文字の途中を指していても落ちない
    /// （`tako preview-search` はクエリだけ差し替え、カーソルは据え置く）
    #[test]
    fn 検索欄のカーソルが文字の途中でも落ちない() {
        // 「ab」を打ってカーソル 2 → クエリだけ「あいう」へ差し替わった状態
        assert_eq!(render_field_with_cursor("あいう", 2, true, None), "|あいう");
        assert_eq!(
            render_field_with_cursor("あいう", 4, true, Some("変換")),
            "あ[変換]いう"
        );
        // 末尾を越えたカーソルは末尾へ寄せる（従来どおり）
        assert_eq!(
            render_field_with_cursor("あいう", 99, true, None),
            "あいう|"
        );
    }

    /// Issue #656: 表のセルは同じ y 帯に横並びになるので、ヒットテストは x で
    /// セルを選び分けなければならない（旧実装は最初に当たった左端セルへ寄っていた）
    #[test]
    fn 同じy帯の行はxで選び分けられる() {
        let cell = |left: f32, width: f32| {
            Bounds::new(point(px(left), px(100.0)), gpui::size(px(width), px(18.0)))
        };
        let candidates = vec![
            (3, cell(10.0, 60.0)),
            (4, cell(80.0, 60.0)),
            (5, cell(150.0, 60.0)),
        ];
        // 各セルの内側
        assert_eq!(pick_line_by_x(&candidates, px(30.0)), Some(3));
        assert_eq!(pick_line_by_x(&candidates, px(100.0)), Some(4));
        assert_eq!(pick_line_by_x(&candidates, px(180.0)), Some(5));
        // セルの隙間（パディング）は近い方へ寄る
        assert_eq!(pick_line_by_x(&candidates, px(72.0)), Some(3));
        assert_eq!(pick_line_by_x(&candidates, px(78.0)), Some(4));
        // 右端よりさらに右は最後のセル、左端より左は最初のセル
        assert_eq!(pick_line_by_x(&candidates, px(900.0)), Some(5));
        assert_eq!(pick_line_by_x(&candidates, px(0.0)), Some(3));
        // 候補なし
        assert_eq!(pick_line_by_x(&[], px(10.0)), None);
        // 単一候補（通常の本文行）はつねにその行
        assert_eq!(pick_line_by_x(&[(7, cell(10.0, 60.0))], px(999.0)), Some(7));
    }

    #[test]
    fn horizontal_gapは行の内側で0になる() {
        let bounds = Bounds::new(point(px(10.0), px(0.0)), gpui::size(px(20.0), px(10.0)));
        assert_eq!(horizontal_gap(&bounds, px(15.0)), 0.0);
        assert_eq!(horizontal_gap(&bounds, px(10.0)), 0.0);
        assert_eq!(horizontal_gap(&bounds, px(30.0)), 0.0);
        assert_eq!(horizontal_gap(&bounds, px(5.0)), 5.0);
        assert_eq!(horizontal_gap(&bounds, px(40.0)), 10.0);
    }

    /// Issue #1016: 小文字化でバイト長が変わる文字（`İ` = U+0130）を含む本文でも、
    /// `find_all` のヒットは元テキスト基準なので、行内へ落とした位置が文字境界に載る。
    /// 位置がずれていると、ここで切り出す本文が文字の途中を割って panic する
    #[test]
    fn 検索ハイライトが伸びる文字を含む行でも文字境界に載る() {
        let text = "İstanbul needle\nneedle İ needle";
        let buffer =
            tako_core::TextBuffer::from_text(std::path::PathBuf::from("u1016"), text.into());
        // 大文字小文字を区別しない検索（#1653 で既定ではなくなった側）が #1016 の経路
        let ignore_case = tako_core::SearchOptions {
            case_sensitive: false,
            whole_word: false,
        };
        let hits = buffer.find_all("NEEDLE", ignore_case);
        assert_eq!(hits.len(), 3);

        let mut highlighted = Vec::new();
        let mut line_start = 0;
        for line in text.split('\n') {
            let line_end = line_start + line.len();
            for (s, e, _) in search_hits_for_line(&hits, 0, line_start, line_end) {
                // ずれていれば slice がここで panic する
                highlighted.push(line[s..e].to_string());
            }
            line_start = line_end + 1; // 改行ぶん
        }
        assert_eq!(highlighted, vec!["needle", "needle", "needle"]);
    }

    #[test]
    fn search_hits_line_intersection() {
        use tako_core::SearchHit;
        let hits = vec![
            SearchHit { start: 2, end: 5 },
            SearchHit { start: 8, end: 11 },
            SearchHit { start: 14, end: 17 },
        ];
        let r = search_hits_for_line(&hits, 1, 0, 6);
        assert_eq!(r, vec![(2, 5, false)]);
        let r = search_hits_for_line(&hits, 1, 7, 13);
        assert_eq!(r, vec![(1, 4, true)]);
        let r = search_hits_for_line(&hits, 0, 20, 30);
        assert!(r.is_empty());
        let r = search_hits_for_line(&hits, 0, 4, 9);
        assert_eq!(r, vec![(0, 1, true), (4, 5, false)]);
    }

    // --- #1649: 編集カーソルの追従スクロール ------------------------------

    /// 算術（`tako_core::editor_scroll`）が出した先頭可視行を、器
    /// （`gpui::ListState`）が**その論理位置として受け取る**ことを実機の器で確かめる。
    ///
    /// ここが噛み合っていないと、純関数が正しくても画面は動かない
    /// （`scroll_to_item` 系は描画済みの子矩形しか知らないので 5,000 行先へ飛べない）。
    /// `ListState` は `App` を要らない部分だけで組めるので、窓なしで測れる
    #[test]
    fn 追従の結果を器の論理位置として渡せる() {
        use tako_core::editor_scroll::{follow_cursor, visible_rows, LineViewport, FOLLOW_MARGIN};

        let list = gpui::ListState::new(5000, gpui::ListAlignment::Top, px(600.0));
        // 旧挙動（`scroll_to` を 1 度も呼ばない）は先頭のまま
        assert_eq!(list.logical_scroll_top().item_ix, 0);

        // 先頭行の上端から器の下端まで 600px・1 行 18px = 33 行見えている状態で 4,900 行目へ飛ぶ
        let view = LineViewport {
            first_visible: 0,
            visible_lines: visible_rows(14.0, 614.0, std::iter::repeat_n(Some(18.0), 40), 18.0),
            total_lines: 5000,
            fit_top: None,
        };
        assert_eq!(view.visible_lines, 33);
        let first = follow_cursor(view, 4900, FOLLOW_MARGIN).expect("画面外なので動く");
        list.scroll_to(gpui::ListOffset {
            item_ix: first,
            offset_in_item: px(0.0),
        });
        assert_eq!(
            list.logical_scroll_top().item_ix,
            first,
            "器が論理位置を受け取っていない"
        );
        let moved = LineViewport {
            first_visible: list.logical_scroll_top().item_ix,
            ..view
        };
        assert!(moved.contains(4900), "追従後もカーソル行が見えない");
        assert_eq!(moved.last_visible() - 4900, FOLLOW_MARGIN);
        // 収束する（次のフレームでもう一度判断しても動かさない）
        assert_eq!(follow_cursor(moved, 4900, FOLLOW_MARGIN), None);
    }

    /// 最終行で Enter を連打したときの形（行が増えながらカーソルが末尾を追う）。
    /// 末尾より先へ器を送らないことと、追従が収束することを見る
    #[test]
    fn 最終行の改行連打で末尾より先へ送らない() {
        use tako_core::editor_scroll::{follow_cursor, LineViewport, FOLLOW_MARGIN};

        let visible = 10;
        let mut first = 0usize;
        for total in 5..40 {
            // 改行を打った直後 = カーソルは最終行、行数は total
            let view = LineViewport {
                first_visible: first,
                visible_lines: visible,
                total_lines: total,
                fit_top: None,
            };
            let cursor = total - 1;
            if let Some(next) = follow_cursor(view, cursor, FOLLOW_MARGIN) {
                first = next;
            }
            let moved = LineViewport {
                first_visible: first,
                ..view
            };
            assert!(moved.contains(cursor), "total={total} で最終行が見えない");
            assert!(
                first <= view.max_first_visible(),
                "total={total} で末尾より先へ送った（first={first}）"
            );
            assert_eq!(
                follow_cursor(moved, cursor, FOLLOW_MARGIN),
                None,
                "total={total} で振動する"
            );
        }
    }
}
