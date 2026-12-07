//! 選択肢の並びの行頭のスクロールの印と「残り N 件」の行を読む（Issue #3088）
//!
//! # 症状（tako 0.8.44 / Claude Code 2.1.323 の写し）
//!
//! claude はペインより長い選択肢の並びを数行の窓でスクロールさせて描き、窓の外に続きが
//! あることを**選択カーソルの列の矢印**（`↓ 3. Fable` / `↑ 4. …`）と、並びの端の
//! **「残り N 件」の行**（`… +2 models` / `↓ 33 more`）で示す。修正前の `dialog` は:
//!
//! - 番号つきの判定が先頭の ASCII 数字を要求するので、`↓ 3.` を番号つきの行と読めず、
//!   /model の並びが見えている 2 行で切れた（3 番目の Fable を respond で選べない）
//! - 上下とも印の付いた窓（`↑ 4.` / `❯ 5.` / `↓ 6.`）では並びが 1 行になり、選択肢ダイアログと
//!   読まずにカーソル行を入力欄と読んだ（外部の報告の形）
//! - 番号なしの並び（/config）は、兄弟と同じ桁に描かれる `↓ 33 more` を選択肢に入れていた
//!
//! # fixture
//!
//! - `issue3088-model-120.txt` / `issue3088-config-120.txt`: Claude Code 2.1.323 の実画面の写し
//!   （一時の設定 dir・120 桁。個人情報なし）
//! - `issue3088-model-scrolled.txt`: 上の /model の写しの見出しを使って組み立てた「カーソルが
//!   5 番目で上下とも印の付いた窓」（この形の写しは無い。外部の報告の形を本体の描き方 =
//!   フォーカス中は `❯`・窓の下に続きがあれば `↓`・上に続きがあれば `↑` で組んだ）
//!
//! A/B は `TAKO_3088_LEGACY=1`（legacy の腕は `run_alone!` の子で観る）。env は
//! `paths::is_verification_process()` の門の内側でだけ読む（本番の GUI では効かない）

use tako_core::dialog::{
    detect_choice_list, ChoiceList, HiddenCount, HiddenOptions, ISSUE3088_LEGACY_ENV,
};

const MODEL_120: &str = include_str!("fixtures/issue3088-model-120.txt");
const MODEL_SCROLLED: &str = include_str!("fixtures/issue3088-model-scrolled.txt");
const CONFIG_120: &str = include_str!("fixtures/issue3088-config-120.txt");

const LEGACY_ENV: &str = ISSUE3088_LEGACY_ENV;

fn detect(screen: &str) -> Option<ChoiceList> {
    let rows: Vec<&str> = screen.lines().collect();
    detect_choice_list(&rows)
}

#[track_caller]
fn expect_list(name: &str, screen: &str) -> ChoiceList {
    detect(screen).unwrap_or_else(|| panic!("{name}: 選択肢ダイアログを検知できない"))
}

/// `(番号, ラベルの先頭の語, ハイライト)` の並び（ラベルは説明列まで入るので先頭の語で比べる）
fn heads(list: &ChoiceList) -> Vec<(Option<u32>, String, bool)> {
    list.options
        .iter()
        .map(|o| {
            let head = o.label.split("  ").next().unwrap_or_default().to_string();
            (o.number, head, o.highlighted)
        })
        .collect()
}

fn expect(rows: &[(Option<u32>, &str, bool)]) -> Vec<(Option<u32>, String, bool)> {
    rows.iter()
        .map(|(n, l, h)| (*n, l.to_string(), *h))
        .collect()
}

/// 受け入れ条件 1: /model の窓の 3 行目（`↓ 3. Fable`）も並びに入り、隠れた続き（2 件）を申告する
#[test]
fn issue3088_modelの窓の端の印つきの行を並びに入れ隠れた続きを申告する() {
    if std::env::var_os(LEGACY_ENV).is_some() {
        return;
    }
    let list = expect_list("model-120", MODEL_120);
    assert!(list.numbered);
    assert_eq!(
        heads(&list),
        expect(&[
            (Some(1), "Default (recommended) ✔", true),
            (Some(2), "Opus", false),
            (Some(3), "Fable", false),
        ]),
    );
    assert!(
        list.options[2].label.contains("Fable 5.2 · Most capable"),
        "3 行目のラベルが印の後ろから読めていない: {:?}",
        list.options[2].label
    );
    assert!(
        list.options.iter().all(|o| !o.label_truncated),
        "`… +2 models` をラベルへ結合して切り詰めの申告を立てている: {:?}",
        list.options
    );
    assert_eq!(
        list.hidden,
        HiddenOptions {
            above: HiddenCount::None,
            below: HiddenCount::Known(2),
        }
    );
    assert_eq!(
        list.header.first().map(String::as_str),
        Some("Select model")
    );
}

/// 受け入れ条件 2: 上端に `↑ 4.` があり、カーソルが 5 番目の窓でも選択肢ダイアログとして読む
#[test]
fn issue3088_上下とも印の付いた窓も選択肢ダイアログとして読む() {
    if std::env::var_os(LEGACY_ENV).is_some() {
        return;
    }
    let list = expect_list("model-scrolled", MODEL_SCROLLED);
    assert!(list.numbered);
    assert_eq!(
        heads(&list),
        expect(&[
            (Some(4), "Sonnet", false),
            (Some(5), "Haiku", true),
            (Some(6), "Opus 4.6", false),
        ]),
    );
    assert_eq!(list.highlighted, Some(1));
    assert!(list.cursor_row.is_some());
    // 上の 3 件は番号から、下の 1 件は「残り N 件」の行から読める
    assert_eq!(
        list.hidden,
        HiddenOptions {
            above: HiddenCount::Known(3),
            below: HiddenCount::Known(1),
        }
    );
    assert_eq!(
        list.header.first().map(String::as_str),
        Some("Select model")
    );
}

/// 受け入れ条件 3: /config の `↓ 33 more` は選択肢に入らず、隠れた件数として返る
#[test]
fn issue3088_configの残りの行を選択肢にせず件数で返す() {
    if std::env::var_os(LEGACY_ENV).is_some() {
        return;
    }
    let list = expect_list("config-120", CONFIG_120);
    assert!(!list.numbered);
    assert_eq!(
        heads(&list),
        expect(&[
            (None, "Auto-compact", true),
            (None, "Idle compaction", false),
            (None, "Continue automatically at usage limit", false),
            (None, "Switch models when a message is flagged", false),
            (None, "Show tips", false),
            (None, "Reduce motion", false),
        ]),
    );
    assert!(
        list.options.iter().all(|o| !o.label.contains("more")),
        "`↓ 33 more` が選択肢に入っている: {:?}",
        list.options
    );
    assert_eq!(
        list.hidden,
        HiddenOptions {
            above: HiddenCount::None,
            below: HiddenCount::Known(33),
        }
    );
}

/// 同一バイナリの A/B: `TAKO_3088_LEGACY=1` で修正前（/model が 2 行・上下に印の付いた窓を
/// 読まない・/config に `↓ 33 more` が入る）へ戻る
#[test]
fn issue3088_legacyでは印の行を落とし残りの行を選択肢にする() {
    if tako_core::run_alone!(issue3088_legacyでは印の行を落とし残りの行を選択肢にする)
    {
        return;
    }
    std::env::set_var(LEGACY_ENV, "1");
    // legacy の腕は門の内側（テストプロセス = 検証プロセス）で効いている
    assert!(tako_core::paths::is_verification_process());

    let model = expect_list("model-120", MODEL_120);
    assert_eq!(
        heads(&model),
        expect(&[
            (Some(1), "Default (recommended) ✔", true),
            (Some(2), "Opus", false),
        ]),
        "legacy の /model は見えている 2 行で切れる（A/B の腕が効いていない）"
    );
    assert_eq!(model.hidden, HiddenOptions::default());

    assert!(
        detect(MODEL_SCROLLED).is_none(),
        "legacy は上下とも印の付いた窓を選択肢ダイアログと読まない"
    );

    let config = expect_list("config-120", CONFIG_120);
    assert_eq!(config.options.len(), 7);
    assert_eq!(
        config.options.last().map(|o| o.label.as_str()),
        Some("↓ 33 more")
    );
    eprintln!(
        "[3088-ab] legacy: /model -> 2 行 / 上下に印の窓 -> null / /config -> 7 行（↓ 33 more 入り）"
    );
}

/// 門の外（検証プロセスでない = 本番の GUI と同じ判定）では `TAKO_3088_LEGACY=1` を読まず、
/// 修正後の形のまま。`TAKO_1253_LEGACY=1` は `is_verification_process()` を false にする
/// 既存の口で、ほかの判定には効かない
#[test]
fn issue3088_legacyのenvは検証プロセスの外では効かない() {
    if tako_core::run_alone!(issue3088_legacyのenvは検証プロセスの外では効かない) {
        return;
    }
    std::env::set_var("TAKO_1253_LEGACY", "1");
    std::env::set_var(LEGACY_ENV, "1");
    assert!(
        !tako_core::paths::is_verification_process(),
        "門を閉じられていない（この検査に検出力が無い）"
    );

    let model = expect_list("model-120", MODEL_120);
    assert_eq!(
        model.options.iter().map(|o| o.number).collect::<Vec<_>>(),
        vec![Some(1), Some(2), Some(3)],
        "門の外で legacy の env が効いている（/model が 2 行に戻った）"
    );
    assert_eq!(model.hidden.below, HiddenCount::Known(2));
    assert!(
        detect(MODEL_SCROLLED).is_some(),
        "門の外で legacy の env が効いている（上下に印の窓を読まない）"
    );
    let config = expect_list("config-120", CONFIG_120);
    assert_eq!(
        config.options.len(),
        6,
        "門の外で legacy の env が効いている（`↓ 33 more` が選択肢に入った）"
    );
    eprintln!("[3088-gate] 門の外: /model -> 3 行 / 上下に印の窓 -> 検知 / /config -> 6 行");
}
