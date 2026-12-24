//! dispatch の断り（`DispatchError` の表示）が表示言語に従うことの番犬（Issue #1762）。
//!
//! #1762 以前は表示の前置き（「無効なパラメータ: 」など）を日本語で固定していたので、
//! 英語表示では表示言語で書かれた理由の文と混ざった（「無効なパラメータ: Invalid color value: …」）。
//! ここで固定するのは次の 4 つ:
//! - **全バリアントが日英を持つ**: 英語側にかな・漢字が残らない。バリアントを足すと
//!   [`variant_index`] の網羅 match がコンパイルで落ち、[`samples`] へ足すまで通らない
//! - **日本語は #1762 より前とバイト一致**（[`OLD_JA`] の旧文の表）
//! - `Display` は表示言語のグローバル（`tako_core::i18n::lang()`）で `text_in` を引く
//! - 「見つからない」の読み（`says_not_found`）が日英どちらの表示にも当たる
//!   （リモートの HTTP 層が 404 へ寄せる判定に使う）
//!
//! #2358 で同じ 4 つを、dispatch が理由の文へそのまま載せる tako-core の断り
//! （`PaneTreeError` / `WorkspaceError`）と、dispatch へ届く前に CLI / MCP が手元で出す
//! ペイン未指定の断り（`NoTargetPaneAt`）にも広げた（中ほど）。
//!
//! #2365 で、dispatch と前段（CLI / MCP の引数の組み立て）が自分で組む理由の文（`Reason`）と
//! `orchestrator layout` の値の断り（`tako_core::LayoutParamError`）にも広げた（下半分）。
//! こちらは落ちたときに、日英の対を書いたソースの行（`file:line`）も名指しする。
//! #2365 の 2 本目で、dispatch が理由の文へそのまま載せる tako-core のエラー型（編集・
//! ターミナル・Code Runner・コマンドカード・器・LSP の答えの読み）にも広げた（後半）。
//! #2365 の 3 本目で、保存の断りに添える案内（旧 `preview_recovery_hint`）と、dispatch の個別の文の
//! うちプレビュー・編集・ファイル操作・ペイン / タブ操作の断りを `Reason` へ足した（`Reason` の表と、
//! 案内の 3 状態を見る節）。
//! #2365 の続きで、`tako mod ui` の断り（UiError 一式 = 理由・使える値・枠・形の問題・
//! 書き込みの断り）にも広げた（末尾。1 つの断りの中で日英が混ざらないよう 1 本で移した）。
//! #2365 の続きで、ファイルの移動・コピーの断り（tako-core の `MoveRefusal` / `CopyRefusal` と、
//! それを包む dispatch の「移動できない」「コピーできない」「N 件すべてできなかった」「貼り付けできない
//! （N 件すべて）」）を理由ごと広げた（理由は tako-core のエラー型の節・包みは `Reason` の表と
//! 「包みと理由の全組み合わせ」の節）。
//! #2365 の続きで、action で操作を選ぶツールの断り（不明な action・不明な値・`<操作> には <鍵> が必要`）と、
//! それらのツールが共有する設定の保存・置き場の断りを `Reason` の表へ足した。呼び手が候補を値で渡すので、
//! 旧形の日本語の固定文の書き足しと、渡す候補・案内の日本語は dispatch のソースを読んで名指す（末尾）。
//! #2365 の続きで、MCP の前段（`mcp/request.rs` の引数の組み立てと JSON-RPC の口）と CLI の前段
//! （`tako-cli` の `build_request` とそれが呼ぶ補助）の断りを `Reason` の表へ足した。前段に日本語の
//! 固定文を書き足すと英語表示でもその 1 か所だけ日本語で返るので、前段のソースを読んで名指す（最後）。
//! #2365 の続きで、orchestrator の設定ファイル（projects / accounts / profiles）の読み書きとエージェント名の
//! 検証の断り（`orchestrator::ConfigError`）にも広げた（末尾）。型の口の本体と、それを呼ぶ dispatch の
//! 関数のソースも読んで名指す。
//! #2365 の続きで、dispatch の `op_err` が載せる中身のうち日本語のまま残っていた git の書き込み系
//! （tako-core の `git::GitError`）と GUI の Web ビューの navigate / eval と URL の検査（`HostRefusal`）にも
//! 広げた（末尾）。`op_err` へ日本語の固定文を渡す書き足しも dispatch のソースを読んで名指す。
//! #2365 の続きで、orchestrator の委任台帳（ledger.yaml）・引き継ぎファイルの書き込み・supervisor の
//! set_mode・後任 master の起動コマンド（`ConfigError` の表と型の口の走査）、非同期 run と手順書の断り
//! （`Reason` の表と wait.rs / guide.rs の走査）、設定値の範囲（tako-core の `RangeRefusal`）と
//! paste-guard の許可リスト・規則（`PolicyRefusal`）にも広げた（末尾）。
//! #2365 の続きで、対応マトリクス・設定の移行・使用量の内訳・起動時ロードの予算の断り（`Reason` の表）と、
//! remote 系の断り（会話の末尾・端末の登録・daemon の admin API・スクロールバック・リモートのセットアップ =
//! `RemoteRefusal`）にも広げた（最後）。型の口の本体と、それを呼ぶ dispatch と CLI の口も読んで名指す。
//!
//! このファイルは**独立したテストバイナリ**で、言語グローバルを触るのは
//! `display_follows_the_display_language` の 1 本だけ（ほかは `text_in` で言語を引数に渡す）。

use tako_control::DispatchError as E;
use tako_control::{NoTargetPaneAt, Reason, ReplyNote};
use tako_core::dialog::ConfirmBlock;
use tako_core::i18n::{self, Lang};
use tako_core::load_issue::{YamlProblem, YamlReason};
use tako_core::remote_shortcuts::ShortcutError;
use tako_core::user_task::TaskRefusal;
use tako_core::{
    DiskState, LayoutParamError, PaneId, PaneTreeError, SplitAxis, TabId, WindowId, WorkspaceError,
};

/// バリアントの通し番号。**網羅 match**なので、バリアントを足すとここがコンパイルで落ちる
/// = [`samples`] に足し、[`OLD_JA`] か英語の検査に載せるまで通らない
fn variant_index(e: &E) -> usize {
    match e {
        E::PaneNotFound(_) => 0,
        E::TabNotFound(_) => 1,
        E::NoTargetPane => 2,
        E::NoSession(_) => 3,
        E::InvalidParams(_) => 4,
        E::Operation(_) => 5,
    }
}
const VARIANTS: usize = 6;

/// 全バリアントの見本。理由の文は ASCII にしてある（英語側の検査で理由の文の日本語を拾わないため）
fn samples() -> Vec<E> {
    vec![
        E::PaneNotFound(42),
        E::TabNotFound(7),
        E::NoTargetPane,
        E::NoSession(3),
        E::InvalidParams("Invalid color value: #zz".into()),
        E::Operation("operation failed".into()),
    ]
}

/// #1762 より前の固定文（`#[error(...)]` の書式を [`samples`] の値で展開したもの）
const OLD_JA: [&str; VARIANTS] = [
    "ペイン 42 が見つからない",
    "タブ 7 が見つからない",
    "対象ペインが未指定（--pane 指定か TAKO_PANE_ID が必要）",
    "ペイン 3 にはターミナルセッションがない",
    "無効なパラメータ: Invalid color value: #zz",
    "operation failed",
];

fn has_japanese(s: &str) -> Option<char> {
    s.chars()
        .find(|c| matches!(*c as u32, 0x3000..=0x30FF | 0x4E00..=0x9FFF | 0xFF00..=0xFFEF))
}

#[test]
fn 見本は全バリアントを1つずつ持つ() {
    let mut seen = [false; VARIANTS];
    for e in samples() {
        let i = variant_index(&e);
        assert!(!seen[i], "見本に同じバリアントが 2 つある: {e:?}");
        seen[i] = true;
    }
    let missing: Vec<usize> = (0..VARIANTS).filter(|i| !seen[*i]).collect();
    assert!(
        missing.is_empty(),
        "見本に無いバリアント（通し番号）: {missing:?}"
    );
}

#[test]
fn 全バリアントが日英を持ち英語に日本語が混ざらない() {
    for e in samples() {
        let ja = e.text_in(Lang::Ja);
        let en = e.text_in(Lang::En);
        assert!(!ja.trim().is_empty(), "{e:?} の日本語が空");
        assert!(!en.trim().is_empty(), "{e:?} の英語が空");
        if let Some(c) = has_japanese(&en) {
            panic!("{e:?} の英語に日本語（{c}）が混ざる: {en}");
        }
        // 前置きを持つバリアントは日英で違う文になる（英語の書き忘れで日本語を写していない）
        if !matches!(e, E::Operation(_)) {
            assert_ne!(ja, en, "{e:?} の英語が日本語と同じ文");
        }
    }
}

#[test]
fn 日本語は1762より前の固定文とバイト一致() {
    for e in samples() {
        let want = OLD_JA[variant_index(&e)];
        assert_eq!(e.text_in(Lang::Ja), want, "{e:?}");
    }
}

/// 境界: 理由の文が空・入れ子（`: ` が 2 段）でも前置きを 1 回だけ付けて中身は変えない
#[test]
fn 理由の文が空でも入れ子でも前置きは1回だけ() {
    let empty = E::InvalidParams(String::new());
    assert_eq!(empty.text_in(Lang::Ja), "無効なパラメータ: ");
    assert_eq!(empty.text_in(Lang::En), "invalid parameter: ");
    assert_eq!(E::Operation(String::new()).text_in(Lang::En), "");

    let nested = "Invalid color value: #zz: contains 'z'";
    let e = E::InvalidParams(nested.into());
    assert_eq!(e.text_in(Lang::Ja), format!("無効なパラメータ: {nested}"));
    assert_eq!(e.text_in(Lang::En), format!("invalid parameter: {nested}"));
    // 日本語の理由の文は英語表示でも書き換えない（理由の文の日英は作る側の責務 = #1762 の外）
    let ja_reason = E::InvalidParams("master_ratio は 0.1〜0.9".into());
    assert_eq!(
        ja_reason.text_in(Lang::En),
        "invalid parameter: master_ratio は 0.1〜0.9"
    );
}

/// `Display`（= IPC の受け口が CLI / MCP へ返す文）は表示言語のグローバルで `text_in` を引く。
/// 言語グローバルを触るのはこのバイナリでこの 1 本だけ
#[test]
fn display_follows_the_display_language() {
    let original = i18n::lang();
    for lang in [Lang::Ja, Lang::En] {
        i18n::set_lang(lang);
        for e in samples() {
            assert_eq!(e.to_string(), e.text_in(lang), "{e:?} / {lang:?}");
        }
        // #2358: tako-core の断りと手元のペイン未指定の断りも同じグローバルを引く
        for e in tree_samples() {
            assert_eq!(e.to_string(), e.text_in(lang), "{e:?} / {lang:?}");
        }
        for e in workspace_samples() {
            assert_eq!(e.to_string(), e.text_in(lang), "{e:?} / {lang:?}");
        }
        for at in FRONTS {
            assert_eq!(at.to_string(), at.text_in(lang), "{at:?} / {lang:?}");
        }
        // #2365: dispatch と前段の理由の文・layout の値の断りも同じグローバルを引き、
        // `invalid` / `operation` で載せた断りは前置き + その表示言語の理由の文になる
        for r in reason_samples() {
            assert_eq!(r.to_string(), r.text_in(lang), "{r:?} / {lang:?}");
            let prefix = E::InvalidParams(String::new()).text_in(lang);
            assert_eq!(
                r.clone().invalid().to_string(),
                format!("{prefix}{}", r.text_in(lang)),
                "{r:?} / {lang:?}"
            );
            assert_eq!(r.clone().operation().to_string(), r.text_in(lang));
        }
        for e in layout_samples() {
            assert_eq!(e.to_string(), e.text_in(lang), "{e:?} / {lang:?}");
        }
        // #2365 の 2 本目: dispatch が理由の文へ載せる tako-core のエラー型も同じグローバルを引く
        for c in core_cases() {
            assert_eq!(
                c.value.to_string(),
                c.value.text(lang),
                "{:?} / {lang:?}",
                c.value
            );
        }
        // #2365 の続き: tako mod ui の断り（理由・使える値・形の問題・書き込みの断り）と枠も
        // 同じグローバルを引く（CLI の `tako mod ui` と MCP の action=ui は `message()` = この表示）
        for c in ui_cases() {
            assert_eq!(
                c.value.to_string(),
                c.value.text(lang),
                "{:?} / {lang:?}",
                c.value
            );
        }
        let framed = UiError {
            what: UiReason::HotkeyShape,
            allowed: vec![Allowed::Letters, Allowed::Digits],
        };
        assert_eq!(framed.to_string(), framed.text_in(lang));
        assert_eq!(framed.message(), framed.text_in(lang));
        // setup の answers の断りは枠（ほかの項目の断り）が日本語なので、表示言語に依らず
        // 日本語で引く（1 行に日英を混ぜない）
        let setup = tako_control::setup::SetupAnswers::from_json(
            r#"{"mod_ui": {"buttons": [{"kind": "slash", "value": "bash"}]}}"#,
        )
        .unwrap_err();
        assert_eq!(
            setup,
            "mod_ui: slash で送れるのは許可リストのコマンドだけ。使える値: compact / clear / \
             context / cost / model / effort / tako（ui.json は書いていない）",
            "{lang:?}"
        );
        // #2365 の続き: dispatch の setup 系の断り（MCP の `tako_setup` の answers ほか）は型の口が
        // 表示言語で返す（上の CLI の `tako setup` の従来の口は日本語のまま）
        for (r, _) in setup_refusal_table() {
            assert_eq!(r.to_string(), r.text_in(lang), "{r:?} / {lang:?}");
        }
        for (e, _) in agent_mcp_table() {
            assert_eq!(e.to_string(), e.text_in(lang), "{e:?} / {lang:?}");
        }
        let answers: tako_control::setup::SetupAnswers = serde_json::from_str(
            r#"{"mod_ui": {"buttons": [{"kind": "slash", "value": "bash"}]}}"#,
        )
        .expect("answers の形");
        let typed = answers.validate_typed().expect_err("許可リストの外");
        assert_eq!(typed.to_string(), typed.text_in(lang), "{lang:?}");
        // #2365 の続き: tako mod ui の枠の文・引数の読み方の断り・排他の断り・語彙の説明・
        // 選べる値の一覧も同じグローバルを引く（CLI の表示と MCP の応答はこの表示）
        for (t, _, _) in ui_text_table() {
            assert_eq!(t.to_string(), t.text_in(lang), "{t:?} / {lang:?}");
        }
        for e in CLI_REQUEST_ERRORS {
            assert_eq!(e.to_string(), e.text_in(lang), "{e:?} / {lang:?}");
        }
        for (e, _) in lock_table() {
            assert_eq!(e.to_string(), e.text_in(lang), "{e:?} / {lang:?}");
        }
        assert_eq!(
            tako_core::claude_mod_ui::choices(),
            tako_core::claude_mod_ui::choices_in(lang)
        );
        assert_eq!(
            Preset::Minimal.describe(),
            Preset::Minimal.describe_in(lang)
        );
        // #2365 の続き: tako mod（status / on / off / band / install）の枠・理由の文・置き場の断りも
        // 同じグローバルを引く（MCP の応答と CLI の表示はこの表示）
        for (t, _) in mod_text_table() {
            assert_eq!(t.to_string(), t.text_in(lang), "{t:?} / {lang:?}");
        }
        for (r, _) in off_reason_table() {
            assert_eq!(r.describe(), r.describe_in(lang), "{r:?} / {lang:?}");
        }
        for (c, _) in no_report_table() {
            assert_eq!(c.describe(), c.describe_in(lang), "{c:?} / {lang:?}");
        }
        for (e, _) in install_error_table() {
            assert_eq!(e.to_string(), e.text_in(lang), "{e:?} / {lang:?}");
        }
        for (c, _, _) in conflict_table() {
            assert_eq!(c.describe(), c.describe_in(lang), "{c:?} / {lang:?}");
        }
        for (b, _) in blocked_table() {
            assert_eq!(b.describe(), b.describe_in(lang), "{b:?} / {lang:?}");
        }
        assert_eq!(
            tako_core::paths::NoDataDir.to_string(),
            tako_core::paths::NoDataDir.text_in(lang)
        );
        // dispatch は tako-core の断りを `op_err`（= `Operation(e.to_string())`）で包む。
        // 包んだ表示は理由の文そのもの（前置きは足さない）で、表示言語は 1 つにそろう
        for e in workspace_samples() {
            let wrapped = E::Operation(e.to_string());
            assert_eq!(wrapped.to_string(), e.text_in(lang), "{e:?} / {lang:?}");
        }
    }
    i18n::set_lang(original);
}

/// 「見つからない」の読みは、見つからない系のバリアントの日英どちらの表示にも当たり、
/// ほかのバリアントの前置きには当たらない
#[test]
fn 見つからないの読みは日英どちらの表示にも当たる() {
    for lang in [Lang::Ja, Lang::En] {
        for e in samples() {
            let text = e.text_in(lang);
            let not_found = matches!(e, E::PaneNotFound(_) | E::TabNotFound(_));
            assert_eq!(
                E::says_not_found(&text),
                not_found,
                "{e:?} / {lang:?}: {text}"
            );
        }
    }
    // 理由の文に書かれた「見つからない」（#1762 より前から 404 へ寄せていた形）も当たる
    assert!(E::says_not_found("タスクが見つからない: u-1"));
    assert!(!E::says_not_found("接続が切断された"));
}

// ---- #2358: tako-core の断り（PaneTreeError / WorkspaceError）と手元のペイン未指定の断り ----

/// `PaneTreeError` の通し番号（網羅 match = バリアントを足すとここがコンパイルで落ちる）
fn tree_index(e: &PaneTreeError) -> usize {
    match e {
        PaneTreeError::PaneNotFound(_) => 0,
        PaneTreeError::LastPane => 1,
        PaneTreeError::NoResizableSplit(..) => 2,
    }
}
const TREE_VARIANTS: usize = 3;

fn tree_samples() -> Vec<PaneTreeError> {
    vec![
        PaneTreeError::PaneNotFound(PaneId::from_raw(42)),
        PaneTreeError::LastPane,
        PaneTreeError::NoResizableSplit(PaneId::from_raw(3), SplitAxis::Horizontal),
    ]
}

/// #2358 より前の固定文（`#[error(...)]` の書式を [`tree_samples`] の値で展開したもの）
const TREE_OLD_JA: [&str; TREE_VARIANTS] = [
    "ペイン 42 が見つからない",
    "最後の 1 ペインは閉じられない（タブごと閉じる操作は Workspace 側で行う）",
    "ペイン 3 には Horizontal 軸でリサイズできる分割がない",
];

/// `WorkspaceError` の通し番号（網羅 match）
fn workspace_index(e: &WorkspaceError) -> usize {
    match e {
        WorkspaceError::TabNotFound(_) => 0,
        WorkspaceError::PaneNotFound(_) => 1,
        WorkspaceError::LastTab => 2,
        WorkspaceError::AlreadyInTab(..) => 3,
        WorkspaceError::MoveOntoSelf(_) => 4,
        WorkspaceError::WindowNotFound(_) => 5,
        WorkspaceError::LastWindow => 6,
    }
}
const WORKSPACE_VARIANTS: usize = 7;

fn workspace_samples() -> Vec<WorkspaceError> {
    vec![
        WorkspaceError::TabNotFound(TabId::from_raw(7)),
        WorkspaceError::PaneNotFound(PaneId::from_raw(42)),
        WorkspaceError::LastTab,
        WorkspaceError::AlreadyInTab(PaneId::from_raw(5), TabId::from_raw(2)),
        WorkspaceError::MoveOntoSelf(PaneId::from_raw(5)),
        WorkspaceError::WindowNotFound(WindowId::from_raw(9)),
        WorkspaceError::LastWindow,
    ]
}

/// #2358 より前の固定文（[`workspace_samples`] の値で展開したもの）
const WORKSPACE_OLD_JA: [&str; WORKSPACE_VARIANTS] = [
    "タブ 7 が見つからない",
    "ペイン 42 が見つからない",
    "最後の 1 タブは閉じられない（アプリ終了は UI 層の責務）",
    "ペイン 5 は既にタブ 2 にある",
    "ペイン 5 を自分自身の隣へは移動できない",
    "ウィンドウ 9 が見つからない",
    "最後の 1 ウィンドウは閉じられない",
];

/// 手元で断る口の通し番号（網羅 match）
fn front_index(at: NoTargetPaneAt) -> usize {
    match at {
        NoTargetPaneAt::Cli => 0,
        NoTargetPaneAt::Mcp => 1,
    }
}
const FRONTS: [NoTargetPaneAt; 2] = [NoTargetPaneAt::Cli, NoTargetPaneAt::Mcp];

/// #2358 より前に CLI（`tako-cli` の `target_pane`）と MCP（`mcp::request` の `target_pane`）が
/// 書いていた固定文
const FRONT_OLD_JA: [&str; 2] = [
    "対象ペインを特定できない（--pane を指定するか、tako アプリ内のターミナルで実行する）",
    "対象ペインを特定できない（pane を指定する。呼び出し元ペインの自動特定には TAKO_PANE_ID / X-Tako-Pane が必要）",
];

/// 見本が全バリアントを 1 つずつ持つか（`index` は網羅 match の通し番号）
fn covers_all<T: std::fmt::Debug>(samples: &[T], index: impl Fn(&T) -> usize, n: usize) {
    let mut seen = vec![false; n];
    for e in samples {
        let i = index(e);
        assert!(!seen[i], "見本に同じバリアントが 2 つある: {e:?}");
        seen[i] = true;
    }
    let missing: Vec<usize> = (0..n).filter(|i| !seen[*i]).collect();
    assert!(
        missing.is_empty(),
        "見本に無いバリアント（通し番号）: {missing:?}"
    );
}

/// 日英の両方を持ち、英語に日本語が混ざらず、英語が日本語の写しでないこと
fn bilingual(label: &str, ja: &str, en: &str) {
    assert!(!ja.trim().is_empty(), "{label} の日本語が空");
    assert!(!en.trim().is_empty(), "{label} の英語が空");
    if let Some(c) = has_japanese(en) {
        panic!("{label} の英語に日本語（{c}）が混ざる: {en}");
    }
    assert_ne!(ja, en, "{label} の英語が日本語と同じ文");
}

#[test]
fn core_の断りと手元の断りの見本は全バリアントを1つずつ持つ() {
    covers_all(&tree_samples(), tree_index, TREE_VARIANTS);
    covers_all(&workspace_samples(), workspace_index, WORKSPACE_VARIANTS);
    covers_all(&FRONTS, |at| front_index(*at), FRONTS.len());
}

#[test]
fn core_の断りと手元の断りが日英を持ち英語に日本語が混ざらない() {
    for e in tree_samples() {
        bilingual(
            &format!("{e:?}"),
            &e.text_in(Lang::Ja),
            &e.text_in(Lang::En),
        );
    }
    for e in workspace_samples() {
        bilingual(
            &format!("{e:?}"),
            &e.text_in(Lang::Ja),
            &e.text_in(Lang::En),
        );
    }
    for at in FRONTS {
        bilingual(
            &format!("{at:?}"),
            at.text_in(Lang::Ja),
            at.text_in(Lang::En),
        );
    }
}

#[test]
fn core_の断りと手元の断りの日本語は2358より前の固定文とバイト一致() {
    for e in tree_samples() {
        assert_eq!(e.text_in(Lang::Ja), TREE_OLD_JA[tree_index(&e)], "{e:?}");
    }
    for e in workspace_samples() {
        assert_eq!(
            e.text_in(Lang::Ja),
            WORKSPACE_OLD_JA[workspace_index(&e)],
            "{e:?}"
        );
    }
    for at in FRONTS {
        assert_eq!(
            at.text_in(Lang::Ja),
            FRONT_OLD_JA[front_index(at)],
            "{at:?}"
        );
    }
}

/// 境界: tako-core の断りを dispatch の前置きつきの断りへ入れ子にしても、前置きは 1 回だけで
/// 中身は変えない（言語ごとに `text_in` でそろえて包む）
#[test]
fn core_の断りを入れ子にしても前置きは1回だけ() {
    for lang in [Lang::Ja, Lang::En] {
        let prefix = E::InvalidParams(String::new()).text_in(lang);
        for e in workspace_samples() {
            let inner = e.text_in(lang);
            let outer = E::InvalidParams(inner.clone()).text_in(lang);
            assert_eq!(outer, format!("{prefix}{inner}"), "{e:?} / {lang:?}");
            assert_eq!(outer.matches(prefix.as_str()).count(), 1, "{outer}");
            assert_eq!(E::Operation(inner.clone()).text_in(lang), inner);
        }
    }
}

/// 「見つからない」の読みは tako-core の見つからない系だけに日英どちらでも当たる
/// （リモートの HTTP 層が 404 へ寄せる判定。#2358 より前の日本語の当たり方と同じ）
#[test]
fn core_の断りの見つからないの読みは日英どちらにも当たる() {
    for lang in [Lang::Ja, Lang::En] {
        for e in tree_samples() {
            let text = e.text_in(lang);
            let not_found = matches!(e, PaneTreeError::PaneNotFound(_));
            assert_eq!(
                E::says_not_found(&text),
                not_found,
                "{e:?} / {lang:?}: {text}"
            );
        }
        for e in workspace_samples() {
            let text = e.text_in(lang);
            let not_found = matches!(
                e,
                WorkspaceError::TabNotFound(_)
                    | WorkspaceError::PaneNotFound(_)
                    | WorkspaceError::WindowNotFound(_)
            );
            assert_eq!(
                E::says_not_found(&text),
                not_found,
                "{e:?} / {lang:?}: {text}"
            );
        }
        for at in FRONTS {
            let text = at.text_in(lang);
            assert!(!E::says_not_found(text), "{at:?} / {lang:?}: {text}");
        }
    }
}

// ---- #2365: dispatch と前段の理由の文（Reason）と layout の値の断り（LayoutParamError） ----

/// `Reason` の通し番号（網羅 match = バリアントを足すとここがコンパイルで落ちる）
fn reason_index(r: &Reason) -> usize {
    match r {
        Reason::Missing(_) => 0,
        Reason::Required(_) => 1,
        Reason::NotNonNegInt(_) => 2,
        Reason::NotInteger(_) => 3,
        Reason::NotNumber(_) => 4,
        Reason::NotString(_) => 5,
        Reason::NotBool(_) => 6,
        Reason::ElementNotString(_) => 7,
        Reason::NotStringArray(_) => 8,
        Reason::NotObject(_) => 9,
        Reason::EnvValueNotString { .. } => 10,
        Reason::InvalidDirection(_) => 11,
        Reason::NotTogether(..) => 12,
        Reason::EitherOf(..) => 13,
        Reason::UnknownTool(_) => 14,
        Reason::UnknownParams { .. } => 15,
        Reason::NoToolName => 16,
        Reason::SessionLogNotFound(_) => 17,
        Reason::PaneLogNotFound(_) => 18,
        Reason::TranscriptNotFound(_) => 19,
        Reason::ProjectNotFound(_) => 20,
        Reason::PaneGone => 21,
        Reason::TabGone => 22,
        Reason::TabNotFound(_) => 23,
        Reason::MasterPaneNotFound => 24,
        Reason::BackendSessionNotFound(_) => 25,
        Reason::NoChoiceDialog => 26,
        Reason::ChoiceNotFound { .. } => 27,
        Reason::PasteTargetNotFound(_) => 28,
        Reason::CheckpointNotFound(_) => 29,
        Reason::NotPreviewPane(_) => 30,
        Reason::NotMarkdownPdfPane(_) => 31,
        Reason::NotPdfImagePane(_) => 32,
        Reason::PathNotFound(_) => 33,
        Reason::NotAFile(_) => 34,
        Reason::DirNotFound(_) => 35,
        Reason::AlreadyExists(_) => 36,
        Reason::NotGitRepo => 37,
        Reason::NoGitRepo => 38,
        Reason::EmptyProfileName(_) => 39,
        Reason::ModTakesNoArgs(_) => 40,
        Reason::FocusTarget => 41,
        Reason::ScrollTarget => 42,
        Reason::PasteGuardRuleUsage => 43,
        Reason::PasteGuardPaneOnlyCheck => 44,
        Reason::SearchQuery => 45,
        Reason::DirectionNeedsTarget => 46,
        Reason::MoveDestination => 47,
        Reason::EnvAndUnsetEnv(_) => 48,
        Reason::GatePredicate => 49,
        Reason::CliInvalidDirection(_) => 50,
        Reason::RecoveryHint(_) => 51,
        Reason::SaveRefused { .. } => 52,
        Reason::UnsavedBlocksOpen(_) => 53,
        Reason::NewTabWithDirection => 54,
        Reason::ColumnNeedsLine => 55,
        Reason::CannotOpenFile { .. } => 56,
        Reason::OpenedButNoLine { .. } => 57,
        Reason::JumpUnavailable => 58,
        Reason::InvalidValue { .. } => 59,
        Reason::NotOneOf { .. } => 60,
        Reason::TextOnlyForType(_) => 61,
        Reason::CannotCombine(..) => 62,
        Reason::CannotCombineAll(_) => 63,
        Reason::ExactlyOneOf(..) => 64,
        Reason::AtLeastOneOf(..) => 65,
        Reason::OneOfRequired(..) => 66,
        Reason::ScrollToOrDelta => 67,
        Reason::MirrorScrollUnsupported => 68,
        Reason::NoTerminalSession(_) => 69,
        Reason::DirectionOnlyWithTarget => 70,
        Reason::CannotOpenFolder { .. } => 71,
        Reason::NotAFolder(_) => 72,
        Reason::InvalidFileName => 73,
        Reason::NoParentDir => 74,
        Reason::RenameFailed(_) => 75,
        Reason::CreateFileFailed(_) => 76,
        Reason::CreateDirFailed(_) => 77,
        Reason::AppNameMissing => 78,
        Reason::MoveDestMissing => 79,
        Reason::PasteDestMissing => 80,
        Reason::NoPaths => 81,
        Reason::ManyOpUnsupported(_) => 82,
        Reason::BadCopyId(_) => 83,
        Reason::CopyNotRunning(_) => 84,
        Reason::MoveRefused { .. } => 85,
        Reason::CopyRefused { .. } => 86,
        Reason::AllFailed(_) => 87,
        Reason::PasteAllFailed(_) => 88,
        Reason::NothingToPaste => 89,
        Reason::AlreadyInFolder => 90,
        Reason::UnknownValue { .. } => 91,
        Reason::UnknownActionPlain { .. } => 92,
        Reason::UnknownActionListed { .. } => 93,
        Reason::UnknownLidPowerCondition(_) => 94,
        Reason::ActionNeeds { .. } => 95,
        Reason::ActionNeedsHint { .. } => 96,
        Reason::ThemeSetNeedsMode => 97,
        Reason::ShortcutAddNeedsPath => 98,
        Reason::ShortcutRemoveNeedsPath => 99,
        Reason::SaveSettingsFailed(_) => 100,
        Reason::DataDirUnresolved => 101,
        Reason::UnknownColorKey(_) => 102,
        Reason::ReservedPresetName(_) => 103,
        Reason::PresetNameShape => 104,
        Reason::UnknownTheme { .. } => 105,
        Reason::UnfamiliarAction { .. } => 106,
        // #2365 の続き: MCP の前段
        Reason::ClickShape => 107,
        Reason::ClickCell(_) => 108,
        Reason::AxisXOrY => 109,
        Reason::ReattachWithEnabled => 110,
        Reason::TextNeedsType => 111,
        Reason::InvalidValueBare { .. } => 112,
        Reason::PathOrPaths => 113,
        Reason::InvalidPanelView(_) => 114,
        Reason::CannotParse(..) => 115,
        Reason::AdoptNameMissing => 116,
        Reason::MissingHint { .. } => 117,
        Reason::SetNotObject => 118,
        Reason::ActionMustGive { .. } => 119,
        Reason::ModMcpAction => 120,
        Reason::ModUiArgs(_) => 121,
        Reason::RuleNotBool(_) => 122,
        Reason::RulesShape => 123,
        Reason::PasteGuardOnly(_) => 124,
        Reason::OneOfListed { .. } => 125,
        Reason::JsonEncodeFailed { .. } => 126,
        Reason::FormatRangeIncomplete => 127,
        Reason::UnknownMethod(_) => 128,
        Reason::RequestNotJson => 129,
        Reason::NotJson(_) => 130,
        // #2365 の続き: CLI の前段
        Reason::ResizeOneOf => 131,
        Reason::PasteGuardTextUsage => 132,
        Reason::PasteGuardUnallowId => 133,
        Reason::StdinReadFailed(_) => 134,
        Reason::BadMovement(_) => 135,
        Reason::BadMotion(_) => 136,
        Reason::BadLineOp(_) => 137,
        Reason::ModDryRunOnly => 138,
        Reason::ModBandOnOff => 139,
        Reason::ModOnOffAfterBand => 140,
        Reason::ReattachNeedsPane => 141,
        Reason::ForegroundTarget => 142,
        Reason::FileMoveArgs => 143,
        Reason::FileCopyArgs => 144,
        Reason::CopyOneAtATime => 145,
        Reason::CopyPartlyFailed { .. } => 146,
        Reason::CwdUnreadable(_) => 147,
        Reason::EnvShape(_) => 148,
        Reason::ModReportUnreadable(_) => 149,
        Reason::ModReportNotJson(_) => 150,
        Reason::PositionLine(_) => 151,
        Reason::PositionColumn(_) => 152,
        Reason::RangeShape(_) => 153,
        Reason::ManyPartlyFailed { .. } => 154,
        // #2365 の続き: CLI / MCP のブリッジが GUI へ繋ぐ口（`tako-cli` の ipc.rs）と起動失敗の包み
        Reason::OutsideTako => 155,
        Reason::CannotConnect { .. } => 156,
        Reason::ConnectionCloneFailed(_) => 157,
        Reason::ReplyThreadEnded => 158,
        Reason::RequestEncodeFailed(_) => 159,
        Reason::SendFailed(_) => 160,
        Reason::ReceiveFailed(_) => 161,
        Reason::NoReply => 162,
        Reason::ReplyUnreadable(_) => 163,
        Reason::ReplyTimeout(_) => 164,
        Reason::LaunchPaneUnavailable { .. } => 165,
        // #2365 の続き: dispatch が呼ぶ置き場（acceptance_gates / task_checkpoints / user_tasks）
        Reason::StoreUnreadable { .. } => 166,
        Reason::StoreParseFailed { .. } => 167,
        Reason::StoreDirFailed { .. } => 168,
        Reason::YamlEncodeFailed(_) => 169,
        Reason::JsonSerializeFailed(_) => 170,
        Reason::JsonArgUnreadable(..) => 171,
        Reason::ItemNeedsId(_) => 172,
        Reason::CriterionKindUnreadable(..) => 173,
        Reason::UnknownBare { .. } => 174,
        Reason::UnknownPlain { .. } => 175,
        Reason::CriteriaEmpty => 176,
        Reason::GateNotFound(_) => 177,
        Reason::TaskGoneAfterRespond => 178,
        // #2365 の続き: remote daemon が tako app へ繋ぐ口（remote.rs の AppIpcClient）
        Reason::AppCannotConnect { .. } => 179,
        Reason::AppRequestEncodeFailed(_) => 180,
        Reason::AppNoReply => 181,
        // #2365 の続き: 選択肢ダイアログへの応答・ダイアログ表示中の送信
        Reason::RespondHint { .. } => 182,
        Reason::ScreenCaptureFailed(_) => 183,
        Reason::KeySendFailed { .. } => 184,
        Reason::UnnumberedDialogBlocked(_) => 185,
        Reason::DialogVanishedWhileMoving => 186,
        Reason::CursorNotLanded(_) => 187,
        Reason::ChoiceLabelTruncated { .. } => 188,
        Reason::ChoiceEmpty(_) => 189,
        Reason::ChoiceOutOfRange { .. } => 190,
        Reason::ChoiceNoMatch { .. } => 191,
        Reason::ChoiceAmbiguous { .. } => 192,
        Reason::DialogBlocksSend { .. } => 193,
        // #2365 の続き: orchestrator
        Reason::NotMasterPane { .. } => 194,
        Reason::NotProfileOrProject { .. } => 195,
        Reason::CopyNameMissing => 196,
        Reason::CopyFromMissing => 197,
        Reason::AgentSettingsNeedAgent => 198,
        Reason::EnvEntryShape(_) => 199,
        Reason::CwdNotAbsolute(_) => 200,
        Reason::AccountNeedsConfigOrInherit => 201,
        Reason::AccountNotRegistered(_) => 202,
        Reason::RoleAmbiguous { .. } => 203,
        Reason::MasterPaneAmbiguous(_) => 204,
        Reason::ReportUnavailable(_) => 205,
        Reason::ProjectNotAllowed { .. } => 206,
        Reason::ProjectKeyNotFileName(_) => 207,
        Reason::HomeDirUnknown => 208,
        Reason::ActionExactlyOneOf { .. } => 209,
        Reason::NoHandoffMaterial { .. } => 210,
        Reason::SystemPromptDirFailed(_) => 211,
        Reason::SystemPromptWriteFailed(_) => 212,
        Reason::WorkerRegistryUnreadable(_) => 213,
        // #2365 の続き: 枠が日本語だった設定の保存・リモート閲覧のショートカット
        Reason::UpdateCardSaveFailed(_) => 214,
        Reason::WelcomeSaveFailed(_) => 215,
        Reason::SaveFailed(_) => 216,
        Reason::Shortcut(_) => 217,
        // #2365 の続き: Web ビュー・メニュー
        Reason::UrlEmpty => 218,
        Reason::WebShowNeedsId => 219,
        Reason::WebAlreadyDocked(_) => 220,
        Reason::WebNavigateNeedsTo => 221,
        Reason::MenuOpenCloseUnavailable => 222,
        Reason::MenuNameEmpty => 223,
        Reason::MenuNameAmbiguous { .. } => 224,
        Reason::MenuNotFound { .. } => 225,
        Reason::MenuUndefined => 226,
        Reason::MenuItemPathEmpty => 227,
        Reason::MenuItemAmbiguous { .. } => 228,
        Reason::MenuItemNotFound(_) => 229,
        // #2365 の続き: 個別の値の検証
        Reason::NetworkWithEnabled => 230,
        Reason::AllWithEnabled => 231,
        Reason::PositivePx(_) => 232,
        Reason::OneOfGiven { .. } => 233,
        Reason::PaneNeedsCheckText => 234,
        Reason::AtLeastOne(_) => 235,
        Reason::AutoCloseValue(_) => 236,
        Reason::RunConfigPathWithDefaults => 237,
        Reason::ReadNeedsPaneOrSession => 238,
        Reason::CwdUnavailable => 239,
        Reason::CwdMissing(_) => 240,
        Reason::TmuxResizeShape => 241,
        Reason::NoTmuxSessionOnPane(_) => 242,
        Reason::TmuxSessionNotFound { .. } => 243,
        // #2365 の続き: ジャンプ履歴・LSP・ワークスペース横断検索
        Reason::JumpNoEarlier => 244,
        Reason::JumpNoLater => 245,
        Reason::ChoiceOneBased => 246,
        Reason::ColumnNotCharBoundary { .. } => 247,
        Reason::ChoiceOutsideTargets { .. } => 248,
        Reason::ChoiceOutsideItems { .. } => 249,
        Reason::LimitAtLeastOneCandidate => 250,
        Reason::ItemNeedsResponseId => 251,
        Reason::LspSetOnlyWithOptions => 252,
        Reason::UnknownLspServer { .. } => 253,
        Reason::WorkspaceSearchUnavailable => 254,
        Reason::WorkspaceSearchNeedsQuery => 255,
        Reason::RelativePathNoBase(_) => 256,
        Reason::SearchRootsHomeOnly => 257,
        Reason::OpenNeedsItem => 258,
        Reason::NoShownSearchResults => 259,
        Reason::ItemOutsideResults { .. } => 260,
        // #2365 の続き: 変更履歴
        Reason::ChangelogFileChanged => 261,
        Reason::ChangelogNoRepo => 262,
        Reason::ChangelogNoPath => 263,
        Reason::DiffFileChanged => 264,
        Reason::DiffChangelogChanged(_) => 265,
        Reason::DiffChangelogReplaced => 266,
        // #2365 の続き: リモートフォルダ・config share・scrollback
        Reason::KeyNeeded(_) => 267,
        Reason::RemoteFolderNotOpen(_) => 268,
        Reason::NoPendingPush => 269,
        Reason::ConfigShareLinkNeedsTarget => 270,
        Reason::NoVesselForHistory(_) => 271,
        // #2365 の続き: コマンドカード・Code Runner
        Reason::CardsNeedGui => 272,
        Reason::NoCardOnPane => 273,
        Reason::ClipboardNeedsGui => 274,
        Reason::RunConfigNeedsPath => 275,
        Reason::SaveBeforeRunFailed { .. } => 276,
        Reason::FileUnreadable { .. } => 277,
        Reason::FileReadError { .. } => 278,
        // #2365 の続き: 先取りの答えが無かった断り・git・tmux・動画・ウィンドウ・引き継ぎ
        Reason::AgentCliUnchecked(_) => 279,
        Reason::GitConflictUnchecked => 280,
        Reason::TmuxSessionUnchecked => 281,
        Reason::NoConflict => 282,
        Reason::ServersWithSocket(_) => 283,
        Reason::NotVideoPane => 284,
        Reason::WindowGeometryInvalid(_) => 285,
        Reason::ProfileCwdBroken { .. } => 286,
        // #2365 の続き: ファイルツリー
        Reason::NotAbsolutePath => 287,
        Reason::FolderNotPinned(_) => 288,
        Reason::OneOfReceived { .. } => 289,
        Reason::TreeOnlyActiveTab { .. } => 290,
        Reason::FileTreeClosed => 291,
        Reason::TreePathWithKey => 292,
        Reason::TreeRowNotVisible(_) => 293,
        Reason::TreeNoSelection => 294,
        // #2365 の続き: supervisor・ledger・セッション再起動
        Reason::SupervisorModeValue => 295,
        Reason::SupervisorAction(_) => 296,
        Reason::LedgerPruneNeedsProject => 297,
        Reason::LedgerAction(_) => 298,
        Reason::RestartModeInvalid { .. } => 299,
        Reason::ResumeCommandUnbuildable { .. } => 300,
        Reason::ResumeFilesUnwritable(_) => 301,
        Reason::AgentTerminateFailed { .. } => 302,
        // #2365 の続き: orchestrator の非同期 run・手順書
        Reason::RunIdNotFound(_) => 303,
        Reason::RunStartOutsideReceiver => 304,
        Reason::GuideTopicUnknown { .. } => 305,
        // #2365 の続き: 対応マトリクス・設定の移行・使用量の内訳・起動時ロードの予算
        Reason::AgentUnknown { .. } => 306,
        Reason::SupportStatusUnknown { .. } => 307,
        Reason::PlatformUnknown(_) => 308,
        Reason::MigrateActionUnknown(_) => 309,
        Reason::MigrateSchemaUnknown { .. } => 310,
        Reason::UsageByUnknown { .. } => 311,
        Reason::UsageWindowUnknown { .. } => 312,
        Reason::UsageProjectUnreadable { .. } => 313,
        Reason::UsageIssueUnreadable { .. } => 314,
        Reason::BudgetEntriesMismatch { .. } => 315,
        // #2365 の続き: CLI の手元の処理の断り（CLI `main.rs` / `queue_wrapper::parse_duration`）
        Reason::CurrentDirFailed(_) => 316,
        Reason::CwdNotObtained(_) => 317,
        Reason::WorkerNotInRegistry(_) => 318,
        Reason::LegacyResumeUnbuildable => 319,
        Reason::WorkerCwdUnreachable { .. } => 320,
        Reason::LaunchLineFailed(_) => 321,
        Reason::WatchTargetMissing => 322,
        Reason::UsageShowNeedsGui => 323,
        Reason::QueuePriorityUnknown(_) => 324,
        Reason::QueueDurationUnreadable(_) => 325,
        Reason::QueueDurationUnitUnknown(_) => 326,
        Reason::QueueWaitTooShort => 327,
        Reason::QueueSocketRequired => 328,
        Reason::QueueTokenRequired => 329,
        Reason::RunNoPaneId(_) => 330,
        Reason::RunExitedWithCode(_) => 331,
        Reason::RunWaitTimedOut { .. } => 332,
        Reason::LaunchSetupFailed(_) => 333,
        Reason::ProfileCwdUnreachable { .. } => 334,
        Reason::TabNewNoPane => 335,
        Reason::UserTaskMasterLaunchFailed(_) => 336,
        // #2365 の続き: adopt の判断の断り（`orchestrator::decide_adopt`）
        Reason::AdoptLaunchedDedicated { .. } => 337,
        Reason::AdoptMasterAgentMismatch { .. } => 338,
        // #2365 の続き: 返答の配送の理由（配送の記録へ書いた時点の表示言語で残る）
        Reason::UserTaskOriginUnresolved => 339,
        Reason::UserTaskLaunchPlanDeferred => 340,
        Reason::UserTaskLaunchPlanLost => 341,
        Reason::UserTaskLaunchPaneMissing => 342,
        // #2045: 横断置換の断り
        Reason::ReplaceNeedsReplacement => 343,
        Reason::ReplaceItemAndFile => 344,
        Reason::ReplaceFileNotInResults(_) => 345,
        Reason::ReplaceBusy => 346,
        // #1996: 順番待ちの優先度の変更の断り（`queue::set_job_priority` / dispatch のペイン）
        Reason::QueuePrioritySettingUnknown(_) => 347,
        Reason::QueuePriorityLevelMissing => 348,
        Reason::QueuePriorityTargetMissing => 349,
        Reason::QueuePriorityTargetBoth => 350,
        Reason::QueueJobUnknown(_) => 351,
        // #2365 の続き: CLI の sleep-guard / recover の手元の断り
        Reason::SleepGuardUnknownValue { .. } => 352,
        Reason::SleepGuardUnknownLidPower(_) => 353,
        Reason::RecoverDataDirUnresolved => 354,
        Reason::RecoverGenerationUnknown(_) => 355,
        Reason::RecoverTakoRunning { .. } => 356,
        Reason::RecoverOtherTakoRunning => 357,
        Reason::RecoverBackupUnreadable { .. } => 358,
        Reason::RecoverStashFailed(_) => 359,
        Reason::RecoverWriteFailed(_) => 360,
        Reason::RecoverCopyFailed(_) => 361,
        // #2365 の続き: CLI の `tako queue` の cancel / priority / start が調停役に届かない
        Reason::QueueArbiterOffline => 362,
        // #2743: `tako_send_input` の attachments の写す先（ペインの作業ディレクトリ）が分からない
        Reason::AttachCwdUnknown => 363,
        // #2841: キーの案内で答えるダイアログで、案内の綴りを送れるキー名へ読めない選択肢
        Reason::ChoiceKeyUnreadable(_) => 364,
        // #3026: SSH 先のプレビューの保存の段（実行の前の保存の巡の上限・押し出しの最中に閉じられた）
        Reason::SaveBeforeRunRounds { .. } => 365,
        Reason::PreviewClosedDuringSave { .. } => 366,
        // #3086: スラッシュコマンドの窓の表示中の送信の断り
        Reason::CommandWindowBlocksSend { .. } => 367,
        // #3087: 選択肢として読めないスラッシュコマンドの窓の表示中の送信の断り
        Reason::CommandWindowHidesInput { .. } => 368,
    }
}
const REASON_VARIANTS: usize = 369;

/// 全バリアントの見本（値は ASCII。英語側の検査で値の日本語を拾わないため）
fn reason_samples() -> Vec<Reason> {
    vec![
        Reason::Missing("name".into()),
        Reason::Required("id".into()),
        Reason::NotNonNegInt("pane".into()),
        Reason::NotInteger("delta".into()),
        Reason::NotNumber("ratio".into()),
        Reason::NotString("cwd".into()),
        Reason::NotBool("focus".into()),
        Reason::ElementNotString("command".into()),
        Reason::NotStringArray("paths".into()),
        Reason::NotObject("env".into()),
        Reason::EnvValueNotString {
            key: "env".into(),
            name: "PATH".into(),
        },
        Reason::InvalidDirection("north".into()),
        Reason::NotTogether("click", "text"),
        Reason::EitherOf("pane", "tab"),
        Reason::UnknownTool("tako_nope".into()),
        Reason::UnknownParams {
            tool: "tako_theme".into(),
            unknown: vec!["colour".into(), "hue".into()],
            allowed: vec!["action".into(), "key".into()],
        },
        Reason::NoToolName,
        Reason::SessionLogNotFound("abc12345".into()),
        Reason::PaneLogNotFound(42),
        Reason::TranscriptNotFound("abc12345".into()),
        Reason::ProjectNotFound("web".into()),
        Reason::PaneGone,
        Reason::TabGone,
        Reason::TabNotFound(7),
        Reason::MasterPaneNotFound,
        Reason::BackendSessionNotFound(3),
        Reason::NoChoiceDialog,
        Reason::ChoiceNotFound {
            choice: "9".into(),
            labels: "1. Yes / 2. No".into(),
        },
        Reason::PasteTargetNotFound("/tmp/x".into()),
        Reason::CheckpointNotFound("t-1".into()),
        Reason::NotPreviewPane(5),
        Reason::NotMarkdownPdfPane(5),
        Reason::NotPdfImagePane(5),
        Reason::PathNotFound("/tmp/x".into()),
        Reason::NotAFile("/tmp/x".into()),
        Reason::DirNotFound("/tmp/x".into()),
        Reason::AlreadyExists("/tmp/x".into()),
        Reason::NotGitRepo,
        Reason::NoGitRepo,
        Reason::EmptyProfileName("tako master -2"),
        Reason::ModTakesNoArgs("install".into()),
        Reason::FocusTarget,
        Reason::ScrollTarget,
        Reason::PasteGuardRuleUsage,
        Reason::PasteGuardPaneOnlyCheck,
        Reason::SearchQuery,
        Reason::DirectionNeedsTarget,
        Reason::MoveDestination,
        Reason::EnvAndUnsetEnv("PATH".into()),
        Reason::GatePredicate,
        Reason::CliInvalidDirection("north".into()),
        // #2365 の 3 本目（案内の 3 状態は [`案内の3つの状態と添え方が日英を持ち日本語は旧文と一致`] が全部見る）
        Reason::RecoveryHint(Some(DiskState::Changed)),
        Reason::SaveRefused {
            message: "external change".into(),
            conflict: DiskState::Changed,
        },
        Reason::UnsavedBlocksOpen(None),
        Reason::NewTabWithDirection,
        Reason::ColumnNeedsLine,
        Reason::CannotOpenFile {
            path: "/tmp/x".into(),
            error: "gone".into(),
        },
        Reason::OpenedButNoLine {
            path: "/tmp/x".into(),
            error: "binary".into(),
        },
        Reason::JumpUnavailable,
        Reason::InvalidValue {
            key: "action",
            got: "sideways".into(),
            allowed: "list / back / forward".into(),
        },
        Reason::NotOneOf {
            key: "movement",
            got: "diagonal".into(),
            allowed: "left / right".into(),
        },
        Reason::TextOnlyForType("undo".into()),
        Reason::CannotCombine("tab", "target"),
        Reason::CannotCombineAll("zoom / zoom_in / zoom_out / reset"),
        Reason::ExactlyOneOf("delta", "share"),
        Reason::AtLeastOneOf("title", "role"),
        Reason::OneOfRequired("pane", "tab"),
        Reason::ScrollToOrDelta,
        Reason::MirrorScrollUnsupported,
        Reason::NoTerminalSession(3),
        Reason::DirectionOnlyWithTarget,
        Reason::CannotOpenFolder {
            path: "/tmp/x".into(),
            error: "gone".into(),
        },
        Reason::NotAFolder("/tmp/x".into()),
        Reason::InvalidFileName,
        Reason::NoParentDir,
        Reason::RenameFailed("busy".into()),
        Reason::CreateFileFailed("busy".into()),
        Reason::CreateDirFailed("busy".into()),
        Reason::AppNameMissing,
        Reason::MoveDestMissing,
        Reason::PasteDestMissing,
        Reason::NoPaths,
        Reason::ManyOpUnsupported("rename".into()),
        Reason::BadCopyId("abc".into()),
        Reason::CopyNotRunning(9),
        Reason::MoveRefused {
            refusal: MoveRefusal::NameTaken,
            src: "/tmp/a.txt".into(),
            dest: "/tmp/dst".into(),
        },
        Reason::CopyRefused {
            refusal: CopyRefusal::IntoDescendant,
            src: "/tmp/d".into(),
            dest: "/tmp/d/sub".into(),
        },
        Reason::AllFailed(vec!["reason one".into(), "reason two".into()]),
        Reason::PasteAllFailed(vec!["reason one".into(), "reason two".into()]),
        Reason::NothingToPaste,
        Reason::AlreadyInFolder,
        Reason::UnknownValue {
            key: "action",
            got: "bogus".into(),
            allowed: "status / set".into(),
        },
        Reason::UnknownActionPlain {
            got: "bogus".into(),
            allowed: "list / revoke / role",
        },
        Reason::UnknownActionListed {
            got: "bogus".into(),
            allowed: "status | init | link | unlink | push | pull | list",
        },
        Reason::UnknownLidPowerCondition("bogus".into()),
        Reason::ActionNeeds {
            action: "show".into(),
            key: "task_id",
        },
        Reason::ActionNeedsHint {
            action: "set",
            key: "value",
            hint: "system / ja / en",
        },
        Reason::ThemeSetNeedsMode,
        Reason::ShortcutAddNeedsPath,
        Reason::ShortcutRemoveNeedsPath,
        Reason::SaveSettingsFailed(IoCause::Other("Permission denied (os error 13)".into())),
        Reason::DataDirUnresolved,
        Reason::UnknownColorKey("nosuch".into()),
        Reason::ReservedPresetName("dark".into()),
        Reason::PresetNameShape,
        Reason::UnknownTheme {
            got: "nope".into(),
            presets: vec!["mine".into(), "work".into()],
        },
        Reason::UnfamiliarAction {
            got: "bogus".into(),
            allowed: "check / fix",
        },
        // #2365 の続き: MCP の前段
        Reason::ClickShape,
        Reason::ClickCell("row".into()),
        Reason::AxisXOrY,
        Reason::ReattachWithEnabled,
        Reason::TextNeedsType,
        Reason::InvalidValueBare {
            key: "op",
            got: "bogus".into(),
        },
        Reason::PathOrPaths,
        Reason::InvalidPanelView("bogus".into()),
        Reason::CannotParse(
            "limits",
            "invalid type: string \"x\", expected struct QueueLimits".into(),
        ),
        Reason::AdoptNameMissing,
        Reason::MissingHint {
            key: "action",
            hint: "check / run",
        },
        Reason::SetNotObject,
        Reason::ActionMustGive {
            action: "rename",
            key: "new_name",
        },
        Reason::ModMcpAction,
        Reason::ModUiArgs("unknown field `x`".into()),
        Reason::RuleNotBool("high_entropy".into()),
        Reason::RulesShape,
        Reason::PasteGuardOnly("enabled".into()),
        Reason::OneOfListed {
            key: "target",
            allowed: "new-pane | split | tab".into(),
        },
        Reason::JsonEncodeFailed {
            key: Some("criteria"),
            error: "boom".into(),
        },
        Reason::FormatRangeIncomplete,
        Reason::UnknownMethod("resources/list".into()),
        Reason::RequestNotJson,
        Reason::NotJson("expected value at line 1 column 1".into()),
        // #2365 の続き: CLI の前段
        Reason::ResizeOneOf,
        Reason::PasteGuardTextUsage,
        Reason::PasteGuardUnallowId,
        Reason::StdinReadFailed("stream did not contain valid UTF-8".into()),
        Reason::BadMovement("diagonal".into()),
        Reason::BadMotion("sideways".into()),
        Reason::BadLineOp("shuffle".into()),
        Reason::ModDryRunOnly,
        Reason::ModBandOnOff,
        Reason::ModOnOffAfterBand,
        Reason::ReattachNeedsPane,
        Reason::ForegroundTarget,
        Reason::FileMoveArgs,
        Reason::FileCopyArgs,
        Reason::CopyOneAtATime,
        Reason::CopyPartlyFailed {
            total: 3,
            failed: 2,
        },
        Reason::CwdUnreadable("No such file or directory (os error 2)".into()),
        Reason::EnvShape("NOEQ".into()),
        Reason::ModReportUnreadable("stream did not contain valid UTF-8".into()),
        Reason::ModReportNotJson("expected value at line 1 column 1".into()),
        Reason::PositionLine("x:0".into()),
        Reason::PositionColumn("1:y".into()),
        Reason::RangeShape("1:0".into()),
        Reason::ManyPartlyFailed {
            total: 4,
            failed: 1,
        },
        // #2365 の続き: GUI へ繋ぐ口と起動失敗の包み
        Reason::OutsideTako,
        Reason::CannotConnect {
            socket: "/tmp/tk/none.sock".into(),
            error: "No such file or directory (os error 2)".into(),
        },
        Reason::ConnectionCloneFailed("Bad file descriptor (os error 9)".into()),
        Reason::ReplyThreadEnded,
        Reason::RequestEncodeFailed("key must be a string".into()),
        Reason::SendFailed("Broken pipe (os error 32)".into()),
        Reason::ReceiveFailed("Connection reset by peer (os error 54)".into()),
        Reason::NoReply,
        Reason::ReplyUnreadable("expected value at line 1 column 1".into()),
        Reason::ReplyTimeout(30),
        Reason::LaunchPaneUnavailable {
            cause: "cannot connect".into(),
            cmd_hint: "tako master -fable".into(),
            stale_pane: Some(305),
        },
        // #2365 の続き: 置き場
        Reason::StoreUnreadable {
            file: "user-tasks.yaml",
            error: "Permission denied (os error 13)".into(),
        },
        Reason::StoreParseFailed {
            file: "task_checkpoints.yaml",
            reason: YamlReason::Located {
                kind: YamlProblem::Syntax,
                at: Some((3, 5)),
            },
        },
        Reason::StoreDirFailed {
            file: "user-tasks.yaml",
            error: "Permission denied (os error 13)".into(),
        },
        Reason::YamlEncodeFailed("boom".into()),
        Reason::JsonSerializeFailed("boom".into()),
        Reason::JsonArgUnreadable("criteria", "expected value at line 1 column 1".into()),
        Reason::ItemNeedsId("criterion"),
        Reason::CriterionKindUnreadable("tests".into(), "missing field `type`".into()),
        Reason::UnknownBare {
            key: "phase",
            got: "flying".into(),
        },
        Reason::UnknownPlain {
            key: "kind",
            got: "chore".into(),
            allowed: "approval / review / post / other".into(),
        },
        Reason::CriteriaEmpty,
        Reason::GateNotFound("task-9".into()),
        Reason::TaskGoneAfterRespond,
        // #2365 の続き: remote daemon → app
        Reason::AppCannotConnect {
            socket: "/tmp/tako/control.sock".into(),
            error: "Connection refused (os error 61)".into(),
        },
        Reason::AppRequestEncodeFailed("key must be a string".into()),
        Reason::AppNoReply,
        // #2365 の続き: 選択肢ダイアログへの応答・ダイアログ表示中の送信
        Reason::RespondHint {
            count: 3,
            truncated: false,
        },
        Reason::ScreenCaptureFailed("tmux capture-pane failed".into()),
        Reason::KeySendFailed {
            key: "Enter".into(),
            error: "Broken pipe (os error 32)".into(),
        },
        Reason::UnnumberedDialogBlocked(ConfirmBlock::NoHighlight),
        Reason::DialogVanishedWhileMoving,
        Reason::CursorNotLanded("Yes".into()),
        Reason::ChoiceLabelTruncated {
            position: 2,
            label: "Opus (1M".into(),
            number: 2,
            labels: "1. Default / 2. Opus (1M".into(),
        },
        Reason::ChoiceEmpty("1. Yes / 2. No".into()),
        Reason::ChoiceOutOfRange {
            n: 9,
            count: 2,
            labels: "1. Yes / 2. No".into(),
        },
        Reason::ChoiceNoMatch {
            choice: "maybe".into(),
            truncated: false,
            labels: "1. Yes / 2. No".into(),
        },
        Reason::ChoiceAmbiguous {
            choice: "o".into(),
            hits: 2,
            labels: "1. Yes / 2. No".into(),
        },
        Reason::DialogBlocksSend {
            kind: "usage_limit",
            options: "1. Stop / 2. Switch".into(),
            pane: Some(5),
        },
        // #2365 の続き: orchestrator
        Reason::NotMasterPane {
            pane: 7,
            role: Some("worker:web".into()),
        },
        Reason::NotProfileOrProject {
            name: "nope".into(),
            profiles: vec!["default".into(), "fable".into()],
            projects: vec!["web".into()],
        },
        Reason::CopyNameMissing,
        Reason::CopyFromMissing,
        Reason::AgentSettingsNeedAgent,
        Reason::EnvEntryShape("NOEQ".into()),
        Reason::CwdNotAbsolute("rel/dir".into()),
        Reason::AccountNeedsConfigOrInherit,
        Reason::AccountNotRegistered("work".into()),
        Reason::RoleAmbiguous {
            role: "master:default".into(),
            panes: vec![3, 5],
        },
        Reason::MasterPaneAmbiguous(vec![3, 5]),
        Reason::ReportUnavailable(42),
        Reason::ProjectNotAllowed {
            project: "web".into(),
            allowed: vec!["api".into(), "docs".into()],
        },
        Reason::ProjectKeyNotFileName("a/b".into()),
        Reason::HomeDirUnknown,
        Reason::ActionExactlyOneOf {
            action: "show",
            a: "project",
            b: "profile",
        },
        Reason::NoHandoffMaterial {
            projects_dir: "/tmp/h/projects".into(),
            memo_path: "/tmp/h/default.md".into(),
        },
        Reason::SystemPromptDirFailed("Permission denied (os error 13)".into()),
        Reason::SystemPromptWriteFailed("No space left on device (os error 28)".into()),
        Reason::WorkerRegistryUnreadable("expected value at line 1 column 1".into()),
        // #2365 の続き: 枠が日本語だった設定の保存・リモート閲覧のショートカット
        Reason::UpdateCardSaveFailed(IoCause::Other("Read-only file system (os error 30)".into())),
        Reason::WelcomeSaveFailed(IoCause::DataDirUnresolved),
        Reason::SaveFailed("Permission denied (os error 13)".into()),
        Reason::Shortcut(ShortcutError::NotAbsolute),
        // #2365 の続き: Web ビュー・メニュー
        Reason::UrlEmpty,
        Reason::WebShowNeedsId,
        Reason::WebAlreadyDocked(2),
        Reason::WebNavigateNeedsTo,
        Reason::MenuOpenCloseUnavailable,
        Reason::MenuNameEmpty,
        Reason::MenuNameAmbiguous {
            query: "e".into(),
            candidates: vec!["Edit".into(), "View".into()],
        },
        Reason::MenuNotFound {
            query: "Nope".into(),
            candidates: vec!["File".into(), "Edit".into()],
        },
        Reason::MenuUndefined,
        Reason::MenuItemPathEmpty,
        Reason::MenuItemAmbiguous {
            path: "tab".into(),
            candidates: vec!["File/New Tab".into(), "File/Close Tab".into()],
        },
        Reason::MenuItemNotFound("File/Nope".into()),
        // #2365 の続き: 個別の値の検証
        Reason::NetworkWithEnabled,
        Reason::AllWithEnabled,
        Reason::PositivePx("width"),
        Reason::OneOfGiven {
            key: "mode",
            allowed: "confirm / warn".into(),
            got: "loud".into(),
        },
        Reason::PaneNeedsCheckText,
        Reason::AtLeastOne("max_mb"),
        Reason::AutoCloseValue("sometimes".into()),
        Reason::RunConfigPathWithDefaults,
        Reason::ReadNeedsPaneOrSession,
        Reason::CwdUnavailable,
        Reason::CwdMissing("/tmp/gone".into()),
        Reason::TmuxResizeShape,
        Reason::NoTmuxSessionOnPane(4),
        Reason::TmuxSessionNotFound {
            session: "work".into(),
            socket: None,
        },
        // #2365 の続き: ジャンプ履歴・LSP・ワークスペース横断検索
        Reason::JumpNoEarlier,
        Reason::JumpNoLater,
        Reason::ChoiceOneBased,
        Reason::ColumnNotCharBoundary {
            column: 3,
            line: 2,
            len: 7,
        },
        Reason::ChoiceOutsideTargets {
            choice: 4,
            count: 2,
        },
        Reason::ChoiceOutsideItems {
            choice: 9,
            total: 5,
        },
        Reason::LimitAtLeastOneCandidate,
        Reason::ItemNeedsResponseId,
        Reason::LspSetOnlyWithOptions,
        Reason::UnknownLspServer {
            name: "nope".into(),
            known: "rust-analyzer / pyright".into(),
        },
        Reason::WorkspaceSearchUnavailable,
        Reason::WorkspaceSearchNeedsQuery,
        Reason::RelativePathNoBase("src".into()),
        Reason::SearchRootsHomeOnly,
        Reason::OpenNeedsItem,
        Reason::NoShownSearchResults,
        Reason::ItemOutsideResults { item: 8, total: 3 },
        // #2365 の続き: 変更履歴
        Reason::ChangelogFileChanged,
        Reason::ChangelogNoRepo,
        Reason::ChangelogNoPath,
        Reason::DiffFileChanged,
        Reason::DiffChangelogChanged("unknown commit abc123".into()),
        Reason::DiffChangelogReplaced,
        // #2365 の続き: リモートフォルダ・config share・scrollback
        Reason::KeyNeeded("host"),
        Reason::RemoteFolderNotOpen(Some("devbox:/srv/app".into())),
        Reason::NoPendingPush,
        Reason::ConfigShareLinkNeedsTarget,
        Reason::NoVesselForHistory(9),
        // #2365 の続き: コマンドカード・Code Runner
        Reason::CardsNeedGui,
        Reason::NoCardOnPane,
        Reason::ClipboardNeedsGui,
        Reason::RunConfigNeedsPath,
        Reason::SaveBeforeRunFailed {
            pane: 6,
            error: "Read-only file system (os error 30)".into(),
        },
        Reason::FileUnreadable {
            path: "/tmp/x.py".into(),
            error: "No such file or directory (os error 2)".into(),
        },
        Reason::FileReadError {
            path: "/tmp/x.py".into(),
            error: "Is a directory (os error 21)".into(),
        },
        // #2365 の続き: 先取りの答えが無かった断り・git・tmux・動画・ウィンドウ・引き継ぎ
        Reason::AgentCliUnchecked("codex"),
        Reason::GitConflictUnchecked,
        Reason::TmuxSessionUnchecked,
        Reason::NoConflict,
        Reason::ServersWithSocket("tako-x".into()),
        Reason::NotVideoPane,
        Reason::WindowGeometryInvalid("x is not a number".into()),
        Reason::ProfileCwdBroken {
            error: "cwd does not exist: /tmp/gone".into(),
            profile: "default".into(),
        },
        // #2365 の続き: ファイルツリー
        Reason::NotAbsolutePath,
        Reason::FolderNotPinned("/tmp/a".into()),
        Reason::OneOfReceived {
            key: "action",
            allowed: "add / remove".into(),
            got: "bogus".into(),
        },
        Reason::TreeOnlyActiveTab { active: 1, tab: 2 },
        Reason::FileTreeClosed,
        Reason::TreePathWithKey,
        Reason::TreeRowNotVisible("/tmp/a/b.rs".into()),
        Reason::TreeNoSelection,
        // #2365 の続き: supervisor・ledger・セッション再起動
        Reason::SupervisorModeValue,
        Reason::SupervisorAction("bogus".into()),
        Reason::LedgerPruneNeedsProject,
        Reason::LedgerAction("bogus".into()),
        Reason::RestartModeInvalid {
            raw: "bogus".into(),
            values: "harness | handoff".into(),
        },
        Reason::ResumeCommandUnbuildable {
            pane: 5,
            error: Some("no conversation".into()),
        },
        Reason::ResumeFilesUnwritable("Permission denied (os error 13)".into()),
        Reason::AgentTerminateFailed {
            pid: 4321,
            error: "Operation not permitted (os error 1)".into(),
        },
        Reason::RunIdNotFound("run-9".into()),
        Reason::RunStartOutsideReceiver,
        Reason::GuideTopicUnknown {
            got: "bogus".into(),
            topics: "spawn / watch".into(),
        },
        Reason::AgentUnknown {
            got: "gemini".into(),
            allowed: "claude / codex / agy / local".into(),
        },
        Reason::SupportStatusUnknown {
            got: "broken".into(),
            allowed: "supported / degraded / pending / unsupported".into(),
        },
        Reason::PlatformUnknown("linux".into()),
        Reason::MigrateActionUnknown("apply-all".into()),
        Reason::MigrateSchemaUnknown {
            got: "bogus".into(),
            allowed: "settings | layout".into(),
        },
        Reason::UsageByUnknown {
            got: "branch".into(),
            allowed: "project / issue".into(),
        },
        Reason::UsageWindowUnknown {
            got: "1y".into(),
            allowed: "5h / 7d".into(),
        },
        Reason::UsageProjectUnreadable {
            got: "project:".into(),
            unclassified: "none",
        },
        Reason::UsageIssueUnreadable {
            got: "abc".into(),
            missing: "none",
        },
        Reason::BudgetEntriesMismatch {
            label: ".agent/progress.md".into(),
            before: 21,
            kept: 15,
            archived: 5,
            dropped: 0,
        },
        Reason::CurrentDirFailed("Permission denied (os error 13)".into()),
        Reason::CwdNotObtained("No such file or directory (os error 2)".into()),
        Reason::WorkerNotInRegistry("99".into()),
        Reason::LegacyResumeUnbuildable,
        Reason::WorkerCwdUnreachable {
            cwd: "/tmp/wt".into(),
            error: "No such file or directory (os error 2)".into(),
        },
        Reason::LaunchLineFailed("No such file or directory (os error 2)".into()),
        Reason::WatchTargetMissing,
        Reason::UsageShowNeedsGui,
        Reason::QueuePriorityUnknown("urgent".into()),
        Reason::QueueDurationUnreadable("x".into()),
        Reason::QueueDurationUnitUnknown("d".into()),
        Reason::QueueWaitTooShort,
        Reason::QueueSocketRequired,
        Reason::QueueTokenRequired,
        Reason::RunNoPaneId("run"),
        Reason::RunExitedWithCode(3),
        Reason::RunWaitTimedOut {
            pane: 7,
            secs: 600,
            env: "TAKO_RUN_WAIT_TIMEOUT_SECS",
        },
        Reason::LaunchSetupFailed("Not a directory (os error 20)".into()),
        Reason::ProfileCwdUnreachable {
            cwd: "/tmp/p".into(),
            error: "Permission denied (os error 13)".into(),
        },
        Reason::TabNewNoPane,
        Reason::UserTaskMasterLaunchFailed("the profile's cwd does not exist: /p".into()),
        Reason::AdoptLaunchedDedicated {
            launched_as: "takodev".into(),
            projects: "tako, sub".into(),
            target: "campus".into(),
        },
        Reason::AdoptMasterAgentMismatch {
            current: "codex".into(),
            target: "tako".into(),
            target_agent: "claude".into(),
        },
        Reason::UserTaskOriginUnresolved,
        Reason::UserTaskLaunchPlanDeferred,
        Reason::UserTaskLaunchPlanLost,
        Reason::UserTaskLaunchPaneMissing,
        Reason::ReplaceNeedsReplacement,
        Reason::ReplaceItemAndFile,
        Reason::ReplaceFileNotInResults("src/a.rs".into()),
        Reason::ReplaceBusy,
        Reason::QueuePrioritySettingUnknown("urgent".into()),
        Reason::QueuePriorityLevelMissing,
        Reason::QueuePriorityTargetMissing,
        Reason::QueuePriorityTargetBoth,
        Reason::QueueJobUnknown(4242),
        Reason::SleepGuardUnknownValue {
            flag: "mode",
            got: "bogus".into(),
            allowed: "off / on / while-agents-running",
        },
        Reason::SleepGuardUnknownLidPower("bogus".into()),
        Reason::RecoverDataDirUnresolved,
        Reason::RecoverGenerationUnknown("9".into()),
        Reason::RecoverTakoRunning {
            pid: 4242,
            quit_key: "Cmd+Q".into(),
        },
        Reason::RecoverOtherTakoRunning,
        Reason::RecoverBackupUnreadable {
            path: "/tmp/d/layout.json.bak.1".into(),
            error: "No such file or directory (os error 2)".into(),
        },
        Reason::RecoverStashFailed("Permission denied (os error 13)".into()),
        Reason::RecoverWriteFailed("Permission denied (os error 13)".into()),
        Reason::RecoverCopyFailed("Permission denied (os error 13)".into()),
        Reason::QueueArbiterOffline,
        Reason::AttachCwdUnknown,
        Reason::ChoiceKeyUnreadable("stay in auto mode".into()),
        Reason::SaveBeforeRunRounds { pane: 7, rounds: 8 },
        Reason::PreviewClosedDuringSave {
            pane: 7,
            label: "host:/srv/a.txt".into(),
            error: "timed out".into(),
        },
        Reason::CommandWindowBlocksSend {
            command: "/login".into(),
            options: "1. Claude account / 2. Console".into(),
            pane: Some(7),
        },
        Reason::CommandWindowHidesInput {
            command: "/hooks".into(),
            pane: Some(7),
        },
    ]
}

/// #2365 より前に dispatch・MCP の前段（`mcp/request.rs` / `mcp/mod.rs`）・CLI の前段
/// （`tako-cli` の main.rs）が書いていた固定文を、[`reason_samples`] の値で展開したもの
const REASON_OLD_JA: [&str; REASON_VARIANTS] = [
    "name を指定する",
    "id は必須",
    "pane は非負整数で指定する",
    "delta は整数で指定する",
    "ratio は数値で指定する",
    "cwd は文字列で指定する",
    "focus は真偽値で指定する",
    "command の要素は文字列で指定する",
    "paths は文字列の配列で指定する",
    "env は object（名前 → 値）で指定する",
    "env の値は文字列か null で指定する（PATH）",
    "direction が不正: north（right / down / left / up のいずれか）",
    "click と text は同時に指定しない",
    "pane または tab を指定してください",
    "不明なツール: tako_nope",
    "未知のパラメータ: colour, hue（tako_theme が受け付けるのは action, key のみ）",
    "ツール名（name）が無い",
    "セッション 'abc12345' の端末ログが見つからない（ログ保存が OFF だったか、上限で削除済み）",
    "ペイン 42 のログが見つからない（ログ保存が OFF だったか、上限で削除済み）",
    "セッション abc12345 の会話ログ（~/.claude/projects/ の transcript）が見つからない。claude 側で削除された可能性がある",
    "プロジェクト 'web' が見つからない",
    "ペインが見つからない",
    "タブが見つからない",
    "タブ 7 が見つからない",
    "master/solo ペインが見つからない（pane を明示指定するか、TAKO_ORCHESTRATOR_ROLE を確認してください）",
    "ペイン 3 のバックエンドセッションが見つからない",
    "ペイン画面に選択肢ダイアログが見つからない（既に解消済みか、別の画面状態です）",
    "9 に対応する選択肢が見つからない。選択肢: 1. Yes / 2. No",
    "貼り付け先が見つからない: /tmp/x",
    "チェックポイントが見つからない: t-1",
    "プレビューペインではない: 5",
    "Markdown・PDF プレビューペインではない: 5",
    "PDF・画像プレビューペインではない: 5",
    "パスが存在しない: /tmp/x",
    "ファイルではない: /tmp/x",
    "ディレクトリが存在しない: /tmp/x",
    "既に存在する: /tmp/x",
    "git リポジトリではない",
    "git リポジトリが見つかりません",
    "プロファイル名が空です（例: tako master -2）",
    "install は on / off や ui の引数を取らない",
    "フォーカス先のペイン ID か方向（--left 等）を指定する",
    "--to（絶対位置。0 = 最下部）か --delta（相対行数）を指定する",
    "規則の切替は `tako paste-guard rule <規則名> on|off`",
    "--pane は `tako paste-guard check` だけ",
    "検索語を指定する（tako search <検索語>）",
    "--right/--down/--up/--left は --target と併用する",
    "tab か --target か --new のいずれかを指定する",
    "PATH を --env と --unset-env の両方に渡している",
    "少なくとも 1 つの述語を指定する（--command / --pr-merged / --custom）",
    "不正な方向: north（right / down / left / up）",
    // #2365 の 3 本目（dispatch の `preview_recovery_hint` と個別の文・GUI の `set_preview` の断り）
    HINT_CHANGED_OLD_JA,
    "external change（上書き: tako edit save --force / 読み直し（自分の変更は undo で戻せる）: tako edit reload / 差分: tako edit diff（MCP は tako_preview_save の action=overwrite / reload / diff））",
    "未保存の変更があるため別ファイルを開けない（保存: tako edit save / 変更を捨てる: tako edit reload（MCP は tako_preview_save / action=reload））",
    "new_tab と direction は同時に指定できない（新しいタブには分割元が無い）",
    "column は line と一緒に指定する",
    "ファイルを開けない（/tmp/x: gone）",
    "開いたが行へ飛べない（/tmp/x: binary）",
    "ジャンプ履歴はこの tako では使えない（GUI の中でだけ持つ）",
    "action が不正: sideways（list / back / forward）",
    "movement は left / right のどれか（\"diagonal\" は無い）",
    "text は command=type のときだけ渡す（\"undo\" は打つ文字を取らない）",
    "tab と target は同時に指定できない",
    "zoom / zoom_in / zoom_out / reset は同時に指定できない",
    "delta か share のどちらか一方を指定する",
    "title か role の少なくとも一方を指定する",
    "pane か tab のどちらかが要る",
    "to（絶対位置。0 = 最下部）か delta（相対行数）のどちらか一方を指定する",
    "このホストはバックエンドペインのスクロール表示に対応していない",
    "ペイン 3 にターミナルセッションが無い",
    "direction は target 指定時のみ使える",
    "フォルダを開けない（/tmp/x: gone）",
    "フォルダではない: /tmp/x",
    "無効なファイル名",
    "親ディレクトリが取得できない",
    "リネームに失敗: busy",
    "ファイル作成に失敗: busy",
    "フォルダ作成に失敗: busy",
    "name（アプリ名）を指定する",
    "dest（移動先のフォルダ）を指定する",
    "dest（貼り付け先のフォルダ）を指定する",
    "paths を 1 つ以上指定する",
    "paths で扱えるのは clipboard_copy / clipboard_cut / trash / move / copy（rename）",
    "name は取り消すコピーの番号（copy_progress の id）: abc",
    "番号 9 のコピーは走っていない",
    "移動できない: 移動先に同じ名前がある（上書きしない）（/tmp/a.txt → /tmp/dst）",
    "コピーできない: フォルダを自分の配下へはコピーできない（/tmp/d → /tmp/d/sub）",
    "2 件すべてできなかった: reason one / reason two",
    "貼り付けできない（2 件すべて）: reason one / reason two",
    "貼り付けるファイルがクリップボードに無い",
    "既にそのフォルダにある（何もしていない）",
    "不明な action: \"bogus\"（status / set のいずれか）",
    "不明な action: bogus（list / revoke / role）",
    "不明な action: bogus。status | init | link | unlink | push | pull | list",
    "不明な lid_power_condition: \"bogus\"（ac-only = AC 電源に接続しているときだけ / \
     always = バッテリー駆動でも）",
    "show には task_id が必要",
    "set には value が必要（system / ja / en）",
    "set には mode が必要（dark / light / プリセット名）",
    "add には path が必要（絶対パス）",
    "remove には path が必要（id でも可）",
    "設定の保存に失敗: Permission denied (os error 13)",
    "データディレクトリを解決できない",
    "未知の色キー: nosuch",
    "dark は予約名",
    "名前は [a-z0-9-]{1,32}",
    "未知のテーマ: \"nope\"（target は dark / light / プリセット名。プリセット: mine / work）",
    "未知の action: bogus（check / fix）",
    // #2365 の続き: MCP の前段（`mcp/request.rs` / `mcp/mod.rs` / `mcp/http.rs` と stdio ブリッジ）
    "click は {\"row\": 行, \"col\": 桁}（0 始まりの表示セル）で指定する",
    "click.row を 0 以上の整数で指定する",
    "axis は \"x\" か \"y\" を指定する",
    "enabled と reattach は併用できない（切替か再 attach のどちらか）",
    "text は command=type と組で渡す",
    "op が不正: bogus",
    "path（または paths）を指定する",
    "view が不正: bogus（fleet | orch | git | tasks | diagnostics | references | search | usage | \
     resources。tmux は fleet の旧称）",
    "limits を解釈できない: invalid type: string \"x\", expected struct QueueLimits",
    "name を指定する（プロファイル名 / プロジェクトキー）",
    "action を指定する（check / run）",
    "set はオブジェクト（キー → 値）",
    "rename は new_name を指定する",
    "action は status / on / off / band-on / band-off / ui / install / uninstall のどれか\
     （report は MCP に無い）",
    "action=ui の引数が読めない: unknown field `x`",
    "rules.high_entropy は true / false で指定する",
    "rules は {\"規則名\": true / false} で指定する",
    "enabled は action=paste_guard のときだけ使える",
    "target は new-pane | split | tab のいずれか",
    "criteria の JSON 変換に失敗: boom",
    "範囲の整形は line / column / end_line / end_column の 4 つをそろえて指定する（省略で文書全体）",
    "メソッド resources/list は未対応",
    "リクエストを JSON として解釈できない",
    "JSON として解釈できない: expected value at line 1 column 1",
    // #2365 の続き: CLI の前段（`tako-cli` の `build_request` とそれが呼ぶ補助）
    "--dx / --dy / --share-x / --share-y のどれか 1 つを指定する",
    "文字を渡せるのは `tako paste-guard check|allow|unallow|rule` だけ",
    "外す許可の ID（`tako paste-guard` の allow[].id）か all を渡す",
    "標準入力の読み取りに失敗: stream did not contain valid UTF-8",
    "移動の単位は left / right / up / down / word-left / word-right / line-start / smart-home / \
     line-end / doc-start / doc-end / page-up / page-down のどれか（\"diagonal\" は無い）",
    "削除の単位は char-backward / char-forward / word-backward / word-forward / to-line-start / \
     to-line-end のどれか（\"sideways\" は無い）",
    "行の操作は duplicate-up / duplicate-down / move-up / move-down / indent / outdent / comment / \
     uncomment / toggle-comment のどれか（\"shuffle\" は無い）",
    "--dry-run は install / uninstall にだけ付ける（tako mod install --dry-run）",
    "band には on か off を付ける（tako mod band off で帯を隠す）",
    "on / off は band の後ろにだけ付ける（帯の切替は tako mod band on|off。画面の UI 設定は tako mod ui）",
    "reattach には --pane N（再接続するペインの ID）が要る",
    "ペイン ID か --tab のどちらかを指定する（tako backgrounded で確認）",
    "移すものと移動先のフォルダを指定する（例: tako file move a.txt dst）",
    "コピー元と貼り付け先のフォルダを指定する（例: tako file copy a.txt dst）",
    "コピー元が複数のときは 1 件ずつ送る（file_copy_cli）",
    "3 件中 2 件をコピーできなかった",
    "作業ディレクトリを読めない: No such file or directory (os error 2)",
    "--env は K=V の形で指定する（指定: \"NOEQ\"）",
    "報告を stdin から読めない: stream did not contain valid UTF-8",
    "報告の JSON を読めない: expected value at line 1 column 1",
    "位置は 行:桁 で指定する（行が数値でない: x:0）",
    "位置は 行:桁 で指定する（桁が数値でない: 1:y）",
    "範囲は 行:桁-行:桁 で指定する（`-` が無い: 1:0）",
    "4 件中 1 件をできなかった",
    // #2365 の続き: `tako-cli` の ipc.rs（接続まわり）・`protocol::reply_timeout_message`・
    // main.rs の `launch_failure_message`
    "tako アプリへの接続情報が無い（TAKO_SOCKET / TAKO_TOKEN 未設定・接続情報ファイルも無し）。\
     tako アプリを起動するか、tako 内のターミナルで実行してください",
    "tako アプリへ接続できない（/tmp/tk/none.sock: No such file or directory (os error 2)）",
    "接続の複製に失敗: Bad file descriptor (os error 9)",
    "応答を待つスレッドが途中で終わった",
    "送信の構築に失敗: key must be a string",
    "送信に失敗: Broken pipe (os error 32)",
    "応答の受信に失敗: Connection reset by peer (os error 54)",
    "tako アプリから応答が返らなかった",
    "応答を解釈できない: expected value at line 1 column 1",
    "tako アプリが 30 秒応答しない（接続は受けたが返事が無い = GUI が固まっている可能性。\
     要求は届いているので、GUI が戻ると後から処理されることがある。\
     待つ上限は env TAKO_IPC_TIMEOUT_SECS（秒・0 で上限なし））",
    "起動先ペインを確保できない: cannot connect\n\
     復旧: tako アプリを起動し、その中のターミナルで `tako master -fable` を実行してください\n      \
     このシェルの TAKO_PANE_ID=305 は古い可能性があります: `unset TAKO_PANE_ID` してから再実行してください",
    // #2365 の続き: acceptance_gates.rs / task_checkpoints.rs / user_tasks.rs
    "user-tasks.yaml の読み取りに失敗: Permission denied (os error 13)",
    "task_checkpoints.yaml のパースに失敗: YAML の構文が壊れている（3 行 5 列）",
    "user-tasks.yaml の置き場を作れない: Permission denied (os error 13)",
    "YAML のシリアライズに失敗: boom",
    "JSON シリアライズに失敗: boom",
    "criteria の JSON パースに失敗: expected value at line 1 column 1",
    "criterion に id が必要",
    "criterion kind のパースに失敗 (id=tests): missing field `type`",
    "不明な phase: flying",
    "不明な kind: chore（approval / review / post / other のいずれか）",
    "criteria を 1 つ以上指定する",
    "ゲートが見つからない: task-9",
    "直前に更新したタスクが無い",
    // #2365 の続き: remote.rs の AppIpcClient（日本語の文言が ipc.rs と違っていた 3 つ）
    "tako app へ接続できない (/tmp/tako/control.sock): Connection refused (os error 61)",
    "リクエストの構築に失敗: key must be a string",
    "tako app から応答が返らなかった",
    // #2365 の続き: dispatch の `respond_via` / `resolve_choice_index` / `dialog_send_refusal`
    "応答するには choice に番号（1-3）かラベルの一部を渡す",
    "画面の取得に失敗: tmux capture-pane failed",
    "キー Enter の送信に失敗: Broken pipe (os error 32)",
    "番号なしダイアログで選択カーソルが画面に無くハイライト位置を特定できない（Enter は送らない）\
     （手動で応答してください）",
    "カーソル移動中にダイアログが消えた（応答は送っていません）",
    "選択肢「Yes」へカーソルを移動できなかったため応答を中止した（Enter は送っていません）",
    "選択肢 2 のラベルは画面上で切り詰められているか説明との境目が読めない（`Opus (1M`）ため、\
     ラベル指定では確定できない。番号（--choice 2）で指定する。選択肢: 1. Default / 2. Opus (1M",
    "choice が空。選択肢: 1. Yes / 2. No",
    "choice 9 は範囲外（1-2）。選択肢: 1. Yes / 2. No",
    "「maybe」に一致する選択肢が無い。選択肢: 1. Yes / 2. No",
    "「o」が複数の選択肢に一致する（2件）。番号で指定する。選択肢: 1. Yes / 2. No",
    "選択肢ダイアログ（usage_limit）が表示中のため送信を中止した。\
     入力欄が奪われているので、テキストや Enter はダイアログのキー操作として食われる\
     （数字なら選択が確定してしまう）。選択肢: 1. Stop / 2. Switch。\
     応答は `tako orchestrator respond --pane 5 --choice <番号|ラベル>`\
     （choice を省略すると構造だけ確認できる）",
    // #2365 の続き: dispatch の orchestrator（adopt・profiles・accounts・role の解決・report・spawn・引き継ぎ）
    "ペイン 7 は master ではない（role=worker:web）。adopt は master のペインにだけ効く",
    "'nope' はプロファイルでもプロジェクトでもない。\n\
     プロファイル: default / fable\n\
     プロジェクト: web\n\
     プロジェクトを先に登録するには: tako orchestrator projects add --key nope --cwd <path>",
    "name（複製先）を指定する",
    "from（複製元）を指定する",
    "agent_* 系の設定には agent（対象エージェント名）を指定する",
    "env の形式が不正（KEY=VALUE が必要）: NOEQ",
    "cwd は絶対パスか `~/` から始まる形で指定する（相対パスは起動時に解決できない）: rel/dir",
    "config_dir か inherit のどちらかを指定する\
     （別 config dir なら config_dir、既定の資格情報をそのまま使うなら inherit=true）",
    "アカウント 'work' は登録されていない",
    "role 'master:default' が複数ペインに存在（pane: 3, 5）。--pane で明示指定してください",
    "master/solo ペインが複数（pane: 3, 5）。pid / env / stale map では解決できず、role も曖昧。\
     --pane で明示指定してください",
    "pane 42 の報告を取得できない（backend session 不在または scrollback 空）",
    "プロファイルの projects 制限により、プロジェクト 'web' への spawn は許可されていない（許可: api, docs）",
    "プロジェクトキーがファイル名として使えない: a/b",
    "ホームディレクトリが取得できない",
    "show は project か profile のどちらか一方を指定する",
    // 後ろに tako-core の雛形（`project_handoff_template`）が付く（[`reason_old_ja`]）
    "引き継ぎの材料が無い（プロジェクト単位のファイルも運用メモも空）。\n\
     プロジェクト固有の引き継ぎ: /tmp/h/projects/<project-key>.md\n\
     プロジェクトに紐付かない運用メモ: /tmp/h/default.md\n\
     master は引き継ぎ前に前者へ状態を書き込む必要がある。書式:\n",
    "system prompt の保存先を作れない: Permission denied (os error 13)",
    "system prompt の書き出しに失敗: No space left on device (os error 28)",
    "worker レジストリを読めない: expected value at line 1 column 1",
    // #2365 の続き: 設定の保存（更新通知カード・ウェルカムバナー）・リモート閲覧のショートカット
    "更新通知カードの状態を保存できない: Read-only file system (os error 30)",
    "ウェルカムバナーの状態を保存できない: データディレクトリを解決できない",
    "保存に失敗: Permission denied (os error 13)",
    "絶対パスで指定してください",
    // #2365 の続き: Web ビュー・メニュー
    "URL が空です",
    "id は必須（web list で確認）",
    "Web ビュー 2 は既に dock 退避中",
    "to は必須（back / forward / reload / URL）",
    "この環境の menu open / close は使えません（メニューは OS のメニューバーに載るため \
     tako が開閉できない）。項目の実行は menu invoke が使えます",
    "メニュー名が空",
    "メニュー名 'e' が曖昧です: Edit / View",
    "メニュー 'Nope' が見つかりません（候補: File / Edit）",
    "メニュー定義がありません（GUI が起動していない可能性があります）",
    "項目のパスが空",
    "項目 'tab' が曖昧です: File/New Tab / File/Close Tab",
    "メニュー項目 'File/Nope' が見つかりません（`tako menu list` で一覧できます）",
    // #2365 の続き: 個別の値の検証（limit-resume・panel・paste-guard・logs・run・sessions・tmux）
    "network と enabled は併用できない（全体の設定かペインの設定のどちらか）",
    "all と enabled は併用できない（一覧か設定のどちらか）",
    "width は正の数（px）を指定する",
    "mode は confirm / warn のどれか（指定: loud）",
    "pane は判定する文字（check / text）と一緒に渡す",
    "max_mb は 1 以上を指定する",
    "auto_close は success / always / never のいずれか（指定: \"sometimes\"）",
    "path（実行設定）と ext / command / remove（拡張子既定）は同時に使えない",
    "read には pane または session_id が必要",
    "cwd が取得できない",
    "cwd が存在しない: /tmp/gone",
    "cols と rows の両方を指定するか、reset を使うこと",
    "ペイン 4 に tmux セッションがない（tmux 永続化が無効 / 直接 spawn / 取り込みビューでもない）",
    "tmux セッション work が見つからない（既定サーバー）。対象は `tako tmux list` で確認すること",
    // #2365 の続き: dispatch のジャンプ履歴・LSP・ワークスペース横断検索
    "これより前の履歴は無い",
    "これより先の履歴は無い",
    "choice は 1 始まり（候補の一覧の番号）",
    "column 3 は 2 行目（7 バイト）の文字の境界ではない",
    "choice 4 は候補（2 か所）の外",
    "choice 9 は候補（5 件）の外",
    "limit は 1 以上（返す候補の件数）",
    "item を指定する（応答の id）",
    "set は action=options のときだけ使える",
    "サーバ名が不正: nope（rust-analyzer / pyright）",
    "この tako には右パネルの検索結果が無い（GUI のプライマリで使う。出さない検索は使える）",
    "search には query（検索語）が要る",
    "相対パス src の基準（ペインの cwd）が分からない。絶対パスで渡す",
    "探す範囲がホーム（またはルート）だけになる。フォルダへ cd するか、\
     ファイルツリーにフォルダを足す（tako tree add <フォルダ>）か、path で範囲を渡す",
    "open には item（結果の id。1 始まり）が要る",
    "右パネルに検索結果が無い（tako search <検索語> --show で出してから開く）",
    "item 8 は結果（3 件）の外",
    // #2365 の続き: dispatch の変更履歴
    "変更履歴を取っている間にプレビューのファイルが変わった（履歴を置かない）",
    "リポジトリ情報がない",
    "ファイルパス情報がない",
    "差分を取っている間にプレビューのファイルが変わった（差分を置かない）",
    "差分を取っている間に変更履歴が変わった（unknown commit abc123）",
    "差分を取っている間に変更履歴が入れ替わった（差分を置かない）",
    // #2365 の続き: dispatch のリモートフォルダ・config share・scrollback
    "host が必要",
    "開いていない: devbox:/srv/app（`list` で開いているものを確認できる）",
    "押し出せていない保存はありません（`pending` で確認できます）",
    "link には対象（リポジトリのパスまたは URL）が必要です",
    // 後ろに `reach::no_detached_capture_note` が付く（[`reason_old_ja`]）
    "ペイン 9 は器（永続化バックエンド）を持たないので履歴を読めない: ",
    // #2365 の続き: dispatch のコマンドカード・Code Runner
    "コマンド提案カードは GUI（tako-app）が必要（この接続先には保管庫が無い）",
    "このペインに表示中のコマンドカードが無い",
    "クリップボードへ書き込めない（GUI が必要）",
    "scope / profile / runtime / reset / args / env / cwd / before / board / port / \
     target は path（対象ファイル）と一緒に渡す",
    "実行前の保存に失敗したので実行しない（pane 6: Read-only file system (os error 30)）",
    "ファイルを読めない（/tmp/x.py: No such file or directory (os error 2)）",
    "ファイルの読み取りに失敗（/tmp/x.py: Is a directory (os error 21)）",
    // #2365 の続き: dispatch の先取り・git・tmux・動画・ウィンドウ・引き継ぎ
    "codex の CLI の所在を確かめられなかった（UI スレッドでは確かめない。\
     もう一度呼ぶと確かめ直す）",
    "コンフリクトの状態を確かめられなかった（UI スレッドでは git を待たない。\
     もう一度呼ぶと確かめ直す）",
    "tmux セッションを確かめられなかった（UI スレッドでは tmux を待たない。\
     もう一度呼ぶと確かめ直す）",
    "コンフリクトが発生していません（解消エージェントを起動する状況ではありません）",
    "--servers はソケット置き場全体を対象にするので --socket（tako-x）とは併用できない。\
     1 つのサーバーの中を掃除するなら --servers を外す",
    "対象ペインは動画プレビューではない",
    "ウィンドウの位置・寸法を指定できない: x is not a number",
    "cwd does not exist: /tmp/gone\n  直すには: tako orchestrator profiles set default --cwd <path>（解除は --clear-cwd）",
    // #2365 の続き: dispatch のファイルツリー
    "絶対パスを指定する",
    "指定フォルダはピン留めされていない: /tmp/a",
    "action は add / remove のいずれか（受け取った値: bogus）",
    "ファイルツリーはアクティブタブ（1）のものだけを出す（受け取った tab: 2）",
    "ファイルツリーが閉じている（`tako panel --filetree on` で開く）",
    "path（その行を選ぶ）と key（選んでいる行の上で押す）は同時に指定しない",
    "ファイルツリーに見えていない行: /tmp/a/b.rs（畳んだフォルダの中・リモートの行は選べない）",
    "ファイルツリーの行を選んでいない（先に path で選ぶ）",
    // #2365 の続き: dispatch の supervisor・ledger・セッション再起動
    "mode は auto / notify_only / off のいずれかを指定",
    "supervisor の action は status / set_mode / history のいずれか（不明: 'bogus'）",
    "project（前方一致プレフィックス）は必須",
    "不正な action 'bogus'。使用可能: list, stats, record, amend, prune",
    "mode が不正: \"bogus\"（harness | handoff。省略すると下見だけを返す）",
    "pane 5 の再開コマンドを組めないのでハーネス更新しない: no conversation",
    "再開に要るファイルを書けないので建て直さない: Permission denied (os error 13)",
    "エージェントのプロセス（pid 4321）を終了できなかったので建て直さない: \
     Operation not permitted (os error 1)",
    // #2365 の続き: orchestrator の非同期 run（wait.rs・dispatch の固定文）・手順書（guide.rs）
    "run_id 'run-9' が見つからない",
    "非同期 run の開始は受け口（IPC / MCP）が処理する要求で、dispatch では実行できない",
    "未知の topic: bogus（引けるのは spawn / watch）",
    // #2365 の続き: 対応マトリクス（agent_support.rs / platform）・設定の移行（migrations.rs）・
    // 使用量の内訳（usage.rs）・起動時ロードの予算（context_budget.rs）
    "未知の agent: gemini（claude / codex / agy / local）",
    "未知の状態: broken（supported / degraded / pending / unsupported）",
    "未知のプラットフォーム: linux（macos / windows）",
    "不明な action: apply-all（status | run）",
    "不明なファイル種別: bogus（settings | layout）",
    "不明な by: \"branch\"（project / issue のいずれか）",
    "不明な window: \"1y\"（5h / 7d のいずれか）",
    "読めない project: \"project:\"（<キー> / project:<キー> / profile:<名前> / none）",
    "読めない issue: \"abc\"（番号 / #番号 / none）",
    ".agent/progress.md: 移送でエントリ数が合わない（前 21 / 残 15 + 移送 5）ので書き込まない",
    // #2365 の続き: CLI の手元の処理の断り（CLI `main.rs` / `queue_wrapper::parse_duration`）
    "カレントディレクトリの取得に失敗: Permission denied (os error 13)",
    "cwd が取れない: No such file or directory (os error 2)",
    "worker 99 がレジストリに無い（`tako orchestrator workers --all` の worker_id を指定する）",
    "この worker は修正前の案内を組めない（claude 以外 / 会話 ID 未検出）",
    "worker の作業 dir /tmp/wt に移れない（worktree を消した等）: No such file or directory (os error 2)",
    "起動コマンドを走らせられない: No such file or directory (os error 2)",
    "ペイン ID または --worker を指定してください（tako orchestrator watch <PANE_ID> / --worker <ID>）",
    "tako が動いていないので右パネルには出せない（--show を外すとこのまま読める）",
    "優先度は top / high / normal / low（受け取った値: urgent）",
    "時間を読めない: x（例: 90s / 10m / 1h）",
    "時間の単位を読めない: d（s / m / h）",
    "待ちの上限は 1 秒以上",
    "TAKO_QUEUE_SOCKET が要る（本番の調停役と取り合わないよう、隔離の調停役は明示したときだけ立てる）",
    "TAKO_TOKEN が要る（繋ぐ側の tako queue も同じ値を持つ）",
    "run が pane ID を返さなかった",
    "コマンドが exit code 3 で終了",
    "まだ実行中です（pane 7。600 秒待って打ち切りました。実行は止めていません）。\
     続きは `tako run-interactive-status 7`。上限は TAKO_RUN_WAIT_TIMEOUT_SECS で変えられます",
    "セットアップに失敗: Not a directory (os error 20)",
    "プロファイルの cwd に移動できない: /tmp/p (Permission denied (os error 13))",
    "タブ作成の応答に pane が含まれない",
    "master を起動できない: the profile's cwd does not exist: /p",
    // `orchestrator::decide_adopt` が `format!` で組んでいた断り（#2365 の続き）
    "この master は専用プロファイル 'takodev'（管轄: tako, sub）で起動している。\n\
     会話の途中で system prompt は差し替えられないので、tako 側だけ \
     'campus' へ移すと prompt と状態が食い違う。\n\
     移るには: tako orchestrator handoff（'campus' で後任を立て直す）",
    "master の系統が食い違う（この master は codex / 'tako' は claude）。\n\
     採用だけ通すと引き継ぎの後任が claude で立ち上がる。\n\
     揃えるには: tako orchestrator profiles set tako --master-agent codex",
    // 返答の配送の理由（`user_tasks::UNRESOLVED_ORIGIN_REASON` と dispatch の 3 か所が書いていた文。#2365 の続き）
    "宛先不明: 起票元の master プロファイルを解決できない（呼び出し元の role も spawn 元の master も残っていない）",
    "master の起動の組み立て（CLI の所在確認）を UI スレッドでは待たない（もう一度返答すると組み立て直す）",
    "master の起動の組み立てが着地へ届かなかった",
    "起動したタブのペインを解決できない",
    // #2045 で足した断り（#2365 の後に生まれたので、今の日本語をそのまま固定する）
    "replace には replacement（置換後の文字列。空文字で一致を消す）が要る",
    "item と file は同時に指定できない（1 行か 1 ファイルのどちらか）",
    "結果に src/a.rs の行が無い（結果の path か表示の相対パスで指定する）",
    "前の置換を当てている途中（終わってからもう一度）",
    // #1996: 順番待ちの優先度の変更の断り（この時点の文 = 新設）
    "優先度は top / high / normal / low、既定へ戻すなら default（受け取った値: urgent）",
    "priority には段（top / high / normal / low / default）が要る",
    "priority には受付番号（id）かペイン（pane）のどちらかが要る",
    "受付番号（id）とペイン（pane）はどちらか一方だけ",
    "受付番号 4242 は順番待ちに居ない（`tako queue` で一覧）",
    // #2365 の続き: CLI `main.rs` の sleep-guard / recover が `Err(format!(…))` で組んでいた断り
    "不明な mode: \"bogus\"（off / on / while-agents-running のいずれか）",
    "不明な lid-power-condition: \"bogus\"（ac-only = AC 電源に接続しているときだけ / \
     always = バッテリー駆動でも）",
    "データディレクトリを解決できない（HOME 未設定等）",
    "世代は 1〜3・good・rescued のどれかで指定してください（指定: 9）",
    "tako（pid 4242）が稼働中です。終了（Cmd+Q）してから実行してください（--force で強制実行）",
    "tako が稼働中です（定期保存が復元結果を上書きします）。終了してから実行するか、\
     別のデータディレクトリの tako だと確かなら --force を付けてください",
    "バックアップ /tmp/d/layout.json.bak.1 を読めない: No such file or directory (os error 2)",
    "現在の layout.json の退避に失敗: Permission denied (os error 13)",
    "復元の書き込みに失敗: Permission denied (os error 13)",
    "復元コピーに失敗: Permission denied (os error 13)",
    // #2365 の続き: CLI `main.rs` の `QUEUE_OFFLINE_NOTE`（cancel / priority / start の断りに使っていた）
    "順番待ちは無効（tako が起動していない）",
    // #2743: 新しい理由（#2365 より前の文は無いので今の日本語）
    "添付を写す先（ペインの作業ディレクトリ）が分からない",
    // #2841: 新しい理由（#2365 より前の文は無いので今の日本語）
    "選択肢「stay in auto mode」の確定キーを画面の案内から送れるキー名へ読めないため応答を中止した\
     （キーは送っていません。手動で応答してください）",
    // #3026: 新しい理由（#2365 より前の文は無いので今の日本語）
    "実行前の保存の途中も編集が続いたので、8 回で保存を打ち切り実行しない（pane 7）。編集を止めてから走らせ直す",
    "保存の途中でプレビュー（ペイン 7）が閉じられた。host:/srv/a.txt への書き戻しは失敗した\
     （書きたかった内容は手元に退避した。`tako remote-folder push` で再試行できる）: timed out",
    // #3086: 新しい理由（#2365 より前の文は無いので今の日本語）
    "スラッシュコマンド /login の窓（command_window）が開いているため送信を中止した。\
     AI の問いではなく打ったコマンドの窓で、テキストや Enter は窓のキー操作として食われる\
     （選ぶとログイン・モデル・設定などが替わる）。選択肢: 1. Claude account / 2. Console。\
     閉じるなら `tako send --pane 7 --key Escape`、自分で開いて選ぶなら \
     `tako orchestrator respond --pane 7 --choice <番号|ラベル>`",
    // #3087: 新しい理由（#2365 より前の文は無いので今の日本語）
    "スラッシュコマンド /hooks の窓（command_window）が開いているため送信を中止した。\
     AI の問いではなく打ったコマンドの窓で、入力欄は窓に隠れている\
     （テキストは窓の検索欄・パスの欄などへ入り、Enter は窓の選択や確定になる）。\
     Esc で閉じてから送る: `tako send --pane 7 --key Escape` の後に送り直す\
     （人が開いた窓なら、閉じてよいか先に確かめる）",
];

/// [`REASON_OLD_JA`] の旧文。引き継ぎの材料が無い断りは、dispatch の固定文の後ろに tako-core の雛形
/// （#2365 より前も `project_handoff_template` = 表示言語の雛形を付けていた）が続く。
/// 器を持たないペインの履歴の断りは、後ろに `reach::no_detached_capture_note`（#2365 より前も同じ注記）が続く
fn reason_old_ja(r: &Reason) -> String {
    let fixed = REASON_OLD_JA[reason_index(r)];
    match r {
        Reason::NoHandoffMaterial { .. } => format!(
            "{fixed}{}",
            tako_core::handoff::project_handoff_template_in(Lang::Ja, "<project-key>")
        ),
        Reason::NoVesselForHistory(_) => {
            format!("{fixed}{}", tako_control::reach::no_detached_capture_note())
        }
        _ => fixed.to_string(),
    }
}

/// #2365 より前の `preview_recovery_hint` の 3 つの文（外で消された / 外で変わった / 未保存だけ）
const HINT_DELETED_OLD_JA: &str = "作り直す: tako edit save --force / 差分: tako edit diff（MCP は tako_preview_save の action=overwrite / diff）";
const HINT_CHANGED_OLD_JA: &str = "上書き: tako edit save --force / 読み直し（自分の変更は undo で戻せる）: tako edit reload / 差分: tako edit diff（MCP は tako_preview_save の action=overwrite / reload / diff）";
const HINT_UNSAVED_OLD_JA: &str =
    "保存: tako edit save / 変更を捨てる: tako edit reload（MCP は tako_preview_save / action=reload）";

/// 「見つからない」系（英語にも ` not found` を含める約束のもの）
fn reason_is_not_found(r: &Reason) -> bool {
    matches!(
        r,
        Reason::SessionLogNotFound(_)
            | Reason::PaneLogNotFound(_)
            | Reason::TranscriptNotFound(_)
            | Reason::ProjectNotFound(_)
            | Reason::PaneGone
            | Reason::TabGone
            | Reason::TabNotFound(_)
            | Reason::MasterPaneNotFound
            | Reason::BackendSessionNotFound(_)
            | Reason::NoChoiceDialog
            | Reason::ChoiceNotFound { .. }
            | Reason::PasteTargetNotFound(_)
            | Reason::CheckpointNotFound(_)
            | Reason::GateNotFound(_)
            | Reason::TmuxSessionNotFound { .. }
            | Reason::RunIdNotFound(_)
    )
}

/// `LayoutParamError` の通し番号（網羅 match）
fn layout_index(e: &LayoutParamError) -> usize {
    match e {
        LayoutParamError::UnknownPolicy(_) => 0,
        LayoutParamError::UnknownAlgorithm(_) => 1,
        LayoutParamError::MasterRatio(_) => 2,
        LayoutParamError::MinWorkerCols(_) => 3,
        LayoutParamError::MinWorkerFontScale(_) => 4,
    }
}
const LAYOUT_VARIANTS: usize = 5;

fn layout_samples() -> Vec<LayoutParamError> {
    vec![
        LayoutParamError::UnknownPolicy("golden".into()),
        LayoutParamError::UnknownAlgorithm("mosaic".into()),
        LayoutParamError::MasterRatio(7.0),
        LayoutParamError::MinWorkerCols(5),
        LayoutParamError::MinWorkerFontScale(2.0),
    ]
}

/// #2365 より前の固定文（`spawn_layout.rs` の parse と `dispatch_orchestrator_layout` の検証）
const LAYOUT_OLD_JA: [&str; LAYOUT_VARIANTS] = [
    "不明なレイアウトポリシー: golden（master-reserved / legacy）",
    "不明な配置アルゴリズム: mosaic（grid / spiral）",
    "master_ratio は 0.1〜0.9 で指定してください（指定値: 7）",
    "min_worker_cols は 0（保証しない）か 20〜400 で指定してください（指定値: 5）",
    "min_worker_font_scale は 0.4〜1 で指定してください（指定値: 2）",
];

const DISPATCH_SRC: &str = include_str!("../src/dispatch.rs");
const DISPATCH_PATH: &str = "crates/tako-control/src/dispatch.rs";
const LAYOUT_SRC: &str = include_str!("../../tako-core/src/spawn_layout.rs");
const LAYOUT_PATH: &str = "crates/tako-core/src/spawn_layout.rs";

/// `Debug` の表示からバリアント名を取る（`Missing("name")` → `Missing`）
fn variant_name(debug: &str) -> &str {
    let end = debug
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(debug.len());
    &debug[..end]
}

/// `text_in` の網羅 match で `(Self::<名前>…, <言語>)` の腕が始まる行（1 始まり）。
///
/// 腕は 1 行（`(Self::Missing(key), En) =>`）でも複数行（`Self::UnknownParams { … },` の
/// 次の行に `En,`）でもよい。`=>` までの間に言語の印があるものを採る。
/// 全言語を 1 本で受ける腕（`(Self::TabNotFound(id), lang)` / `(Self::Operation(m), _)`）は
/// どの言語でも当たる
fn arm_line(src: &str, from: &str, variant: &str, lang: Lang) -> Option<usize> {
    let token = match lang {
        Lang::Ja => "Ja",
        Lang::En => "En",
    };
    let lines: Vec<&str> = src.lines().collect();
    let start = lines.iter().position(|l| l.contains(from))?;
    let head = format!("Self::{variant}");
    for i in start..lines.len() {
        let line = lines[i];
        let Some(at) = line.find(&head) else {
            continue;
        };
        // `Self::NotString` が `Self::NotStringArray` に当たらないよう、名前の直後を見る
        let next = line[at + head.len()..].chars().next();
        if matches!(next, Some(c) if c.is_ascii_alphanumeric() || c == '_') {
            continue;
        }
        let mut window = String::new();
        for l in &lines[i..lines.len().min(i + 10)] {
            window.push_str(l);
            window.push('\n');
            if l.contains("=>") {
                break;
            }
        }
        let marks = [
            format!(", {token})"),
            format!("{token},\n"),
            format!(", {token} |"),
            ", lang)".to_string(),
            ", _)".to_string(),
        ];
        if marks.iter().any(|m| window.contains(m.as_str())) {
            return Some(i + 1);
        }
    }
    None
}

/// 落ちたときに添える「日英の対を書いた行」
fn where_written(src: &str, path: &str, from: &str, debug: &str, lang: Lang) -> String {
    where_arm(src, path, from, variant_name(debug), lang)
}

/// [`where_written`] の腕の頭（`Self::` の後ろ）を明示する形
fn where_arm(src: &str, path: &str, from: &str, arm: &str, lang: Lang) -> String {
    match arm_line(src, from, arm, lang) {
        Some(line) => format!("{path}:{line}"),
        None => format!("{path}（{arm} の腕が見つからない）"),
    }
}

/// `Reason` の腕の頭。1 つのバリアントを中身で腕に分けたもの（#2365 の 3 本目の案内の 3 状態）は
/// 中身まで書く（バリアント名だけだと最初の腕 = 外で消されたときの腕を名指ししてしまう）
fn reason_arm(r: &Reason) -> String {
    match r {
        Reason::RecoveryHint(Some(DiskState::Deleted)) => {
            "RecoveryHint(Some(tako_core::DiskState::Deleted)".into()
        }
        Reason::RecoveryHint(Some(_)) => "RecoveryHint(Some(_)".into(),
        Reason::RecoveryHint(None) => "RecoveryHint(None".into(),
        other => variant_name(&format!("{other:?}")).to_string(),
    }
}

/// `Reason` の日英の対を書いた行
fn reason_where(r: &Reason, lang: Lang) -> String {
    where_arm(
        DISPATCH_SRC,
        DISPATCH_PATH,
        "impl Reason {",
        &reason_arm(r),
        lang,
    )
}

/// [`bilingual`] と同じ検査に、腕の行を添える
fn bilingual_at(src: &str, path: &str, from: &str, debug: &str, ja: &str, en: &str) {
    let at = |lang| where_written(src, path, from, debug, lang);
    bilingual_named(at, debug, ja, en);
}

/// [`bilingual_at`] の本体（`at` = 言語ごとの腕の行）
fn bilingual_named(at: impl Fn(Lang) -> String, debug: &str, ja: &str, en: &str) {
    assert!(
        !ja.trim().is_empty(),
        "{debug} の日本語が空（{}）",
        at(Lang::Ja)
    );
    assert!(
        !en.trim().is_empty(),
        "{debug} の英語が空（{}）",
        at(Lang::En)
    );
    if let Some(c) = has_japanese(en) {
        panic!(
            "{debug} の英語に日本語（{c}）が混ざる: {en}（{}）",
            at(Lang::En)
        );
    }
    assert_ne!(ja, en, "{debug} の英語が日本語と同じ文（{}）", at(Lang::En));
}

#[test]
fn 理由の文の見本は全バリアントを1つずつ持つ() {
    covers_all(&reason_samples(), reason_index, REASON_VARIANTS);
    covers_all(&layout_samples(), layout_index, LAYOUT_VARIANTS);
}

#[test]
fn 理由の文が日英を持ち英語に日本語が混ざらない() {
    for r in reason_samples() {
        bilingual_named(
            |lang| reason_where(&r, lang),
            &format!("{r:?}"),
            &r.text_in(Lang::Ja),
            &r.text_in(Lang::En),
        );
    }
    for e in layout_samples() {
        bilingual_at(
            LAYOUT_SRC,
            LAYOUT_PATH,
            "impl LayoutParamError {",
            &format!("{e:?}"),
            &e.text_in(Lang::Ja),
            &e.text_in(Lang::En),
        );
    }
}

#[test]
fn 理由の文の日本語は2365より前の固定文とバイト一致() {
    for r in reason_samples() {
        assert_eq!(
            r.text_in(Lang::Ja),
            reason_old_ja(&r),
            "{r:?}（{}）",
            reason_where(&r, Lang::Ja)
        );
    }
    for e in layout_samples() {
        let debug = format!("{e:?}");
        assert_eq!(
            e.text_in(Lang::Ja),
            LAYOUT_OLD_JA[layout_index(&e)],
            "{debug}（{}）",
            where_written(
                LAYOUT_SRC,
                LAYOUT_PATH,
                "impl LayoutParamError {",
                &debug,
                Lang::Ja
            )
        );
    }
}

/// 番犬自身の検査: 全バリアントの腕の行を日英とも引ける（引けないと名指しが空振りする）
#[test]
fn 理由の文の腕の行を日英とも引ける() {
    for lang in [Lang::Ja, Lang::En] {
        for r in reason_samples().iter().chain(&hint_samples()) {
            assert!(
                arm_line(DISPATCH_SRC, "impl Reason {", &reason_arm(r), lang).is_some(),
                "{r:?} / {lang:?}"
            );
        }
        for e in layout_samples() {
            let debug = format!("{e:?}");
            assert!(
                arm_line(
                    LAYOUT_SRC,
                    "impl LayoutParamError {",
                    variant_name(&debug),
                    lang
                )
                .is_some(),
                "{debug} / {lang:?}"
            );
        }
    }
}

/// 「見つからない」の読み（リモートの 404 寄せ）は、理由の文でも日英で同じ当たり方をする。
/// ダイアログ不在の読み（リモートの承認応答の 409 寄せ）も日英の両方に当たる
#[test]
fn 理由の文の見つからないとダイアログ不在の読みは日英で同じ() {
    for r in reason_samples() {
        for lang in [Lang::Ja, Lang::En] {
            let text = r.text_in(lang);
            assert_eq!(
                E::says_not_found(&text),
                reason_is_not_found(&r),
                "{r:?} / {lang:?}: {text}"
            );
            assert_eq!(
                Reason::says_no_choice_dialog(&text),
                matches!(r, Reason::NoChoiceDialog),
                "{r:?} / {lang:?}: {text}"
            );
            // 前置きつき・前置きなしで載せても読みは変わらない
            let invalid = E::InvalidParams(text.clone()).text_in(lang);
            assert_eq!(E::says_not_found(&invalid), reason_is_not_found(&r));
        }
    }
    for e in layout_samples() {
        for lang in [Lang::Ja, Lang::En] {
            assert!(!E::says_not_found(&e.text_in(lang)), "{e:?} / {lang:?}");
        }
    }
}

/// 境界: 引数を取らないツールの未知のパラメータ（受け付けるものが空）・非有限値の layout
#[test]
fn 理由の文の境界() {
    let none = Reason::UnknownParams {
        tool: "tako_list_panes".into(),
        unknown: vec!["x".into()],
        allowed: Vec::new(),
    };
    assert_eq!(
        none.text_in(Lang::Ja),
        "未知のパラメータ: x（tako_list_panes が受け付けるのは 引数なし のみ）"
    );
    assert_eq!(
        none.text_in(Lang::En),
        "unknown parameter: x (tako_list_panes takes no arguments)"
    );
    let nan = LayoutParamError::MasterRatio(f32::NAN);
    assert_eq!(
        nan.text_in(Lang::Ja),
        "master_ratio は 0.1〜0.9 で指定してください（指定値: NaN）"
    );
    assert_eq!(
        nan.text_in(Lang::En),
        "master_ratio must be between 0.1 and 0.9 (given: NaN)"
    );
    // 理由の文の `TabNotFound` は dispatch の `TabNotFound` と同じ文（写しを持たない）
    for lang in [Lang::Ja, Lang::En] {
        assert_eq!(
            // 固定 ID 安全: 文の表を比べるだけで、タブを採番も探索もしない
            Reason::TabNotFound(7).text_in(lang),
            // 固定 ID 安全: 同上
            E::TabNotFound(7).text_in(lang)
        );
    }
}

// ---- #2365 の 3 本目: 保存の断りに添える案内（旧 `preview_recovery_hint`）の 3 状態と添え方 ----
//
// 英語表示で「英語の断り + 日本語の案内」が混ざって出ていた（#2365 の 2 本目の worker の報告）。
// 案内は 1 つのバリアントを外部変更の状態で 3 つの腕に分けるので、見本の表（1 バリアント 1 つ）
// とは別にここで 3 状態を全部見る

/// 案内の 3 状態（外で消された / 外で変わった / 未保存だけ）
fn hint_samples() -> Vec<Reason> {
    vec![
        Reason::RecoveryHint(Some(DiskState::Deleted)),
        Reason::RecoveryHint(Some(DiskState::Changed)),
        Reason::RecoveryHint(None),
    ]
}

#[test]
fn 案内の3つの状態と添え方が日英を持ち日本語は旧文と一致() {
    let old = [
        HINT_DELETED_OLD_JA,
        HINT_CHANGED_OLD_JA,
        HINT_UNSAVED_OLD_JA,
    ];
    for (r, old) in hint_samples().iter().zip(old) {
        let (ja, en) = (r.text_in(Lang::Ja), r.text_in(Lang::En));
        bilingual_named(|lang| reason_where(r, lang), &format!("{r:?}"), &ja, &en);
        assert_eq!(ja, old, "{r:?}（{}）", reason_where(r, Lang::Ja));
        // 案内のコマンドは英語表示でも同じ綴り（そのまま打ち写せる）
        for command in ["tako edit ", "tako_preview_save", "action="] {
            assert!(
                en.contains(command),
                "{r:?} の英語に {command} が無い: {en}（{}）",
                reason_where(r, Lang::En)
            );
        }
    }
    // 外から変わっていない（Unchanged）は「外で変わった」と同じ腕（#2365 より前の `Some(_)`）
    for lang in [Lang::Ja, Lang::En] {
        assert_eq!(
            Reason::RecoveryHint(Some(DiskState::Unchanged)).text_in(lang),
            Reason::RecoveryHint(Some(DiskState::Changed)).text_in(lang)
        );
    }
    // 添え方: dispatch の保存の断り（`preview_save`）と GUI の差し替えの断り（`set_preview`）。
    // 日本語は #2365 より前の `format!("{message}（{hint}）")` /
    // `format!("未保存の変更があるため別ファイルを開けない（{hint}）")` とバイト一致
    for state in [DiskState::Deleted, DiskState::Changed] {
        let hint = Reason::RecoveryHint(Some(state));
        let refused = Reason::SaveRefused {
            message: "m".into(),
            conflict: state,
        };
        assert_eq!(
            refused.text_in(Lang::Ja),
            format!("m（{}）", hint.text_in(Lang::Ja))
        );
        assert_eq!(
            refused.text_in(Lang::En),
            format!("m ({})", hint.text_in(Lang::En))
        );
    }
    for conflict in [None, Some(DiskState::Deleted), Some(DiskState::Changed)] {
        let hint = Reason::RecoveryHint(conflict);
        let blocked = Reason::UnsavedBlocksOpen(conflict);
        assert_eq!(
            blocked.text_in(Lang::Ja),
            format!(
                "未保存の変更があるため別ファイルを開けない（{}）",
                hint.text_in(Lang::Ja)
            )
        );
        let en = blocked.text_in(Lang::En);
        assert!(
            en.ends_with(&format!("({})", hint.text_in(Lang::En))),
            "{en}"
        );
        assert!(has_japanese(&en).is_none(), "{en}");
    }
}

// ---- #2365 の 2 本目: dispatch が理由の文へそのまま載せる tako-core のエラー型 ----
//
// 編集（TextEdit / RangeEdit / Changes / LineOp）・ターミナル（Session）・Code Runner（Runner）・
// コマンドカード（CommandCard）・器（Backend と InvalidSession の理由）・LSP の答えの読み
// （format / rename の ParseError）。どれも `text_in` の (バリアント, 言語) の網羅 match で、
// 落ちたら日英の対を書いたソースの行（`file:line`）を名指しする

use tako_core::agent_support::Agent;
use tako_core::backend::{BackendError, InvalidSessionReason};
use tako_core::command_card::CommandCardError;
use tako_core::file_copy::CopyRefusal;
use tako_core::file_move::MoveRefusal;
use tako_core::lsp::{
    format::ParseError as FormatParseError, rename::ParseError as RenameParseError,
};
use tako_core::preview_limit::Truncation;
use tako_core::remote_open::{AutoTerminalSkip, PaneSshBlock};
use tako_core::runner::RunnerError;
use tako_core::session_restart::{RelaunchFailure, RestartBlock, SessionRestartMode};
use tako_core::terminal::SessionError;
use tako_core::text_edit::{ChangesError, LineOpError, NotEditable, RangeEditError, TextEditError};

/// 型ごとの `text_in` を 1 つの口で呼ぶ（`InvalidSessionReason::text_in` だけ `&str` を返す）
trait Bilingual: std::fmt::Debug + std::fmt::Display {
    fn text(&self, lang: Lang) -> String;
}

macro_rules! bilingual {
    ($($t:ty),* $(,)?) => {
        $(impl Bilingual for $t {
            fn text(&self, lang: Lang) -> String {
                self.text_in(lang).to_string()
            }
        })*
    };
}

bilingual!(
    TextEditError,
    RangeEditError,
    ChangesError,
    LineOpError,
    SessionError,
    RunnerError,
    CommandCardError,
    BackendError,
    InvalidSessionReason,
    FormatParseError,
    RenameParseError,
    MoveRefusal,
    CopyRefusal,
);

/// 1 つの断りの見本
struct CoreCase {
    value: Box<dyn Bilingual>,
    /// 日英の対を書いたソース（`include_str!`）とその repo 相対パス
    src: &'static str,
    path: &'static str,
    /// `text_in` を持つ `impl` の行（腕はここから下で探す）
    from: &'static str,
    /// 腕の頭の `Self::` の後ろ（`ZeroLine` / `NotEditable(NotEditable::Binary`）
    arm: &'static str,
    /// #2365 より前の固定文（見本の値で展開したもの）
    old_ja: &'static str,
    /// 作り手が組んだ文をそのまま出す腕（日英が同じ文になる）
    passthrough: bool,
}

const TEXT_EDIT_SRC: &str = include_str!("../../tako-core/src/text_edit.rs");
const TEXT_EDIT_PATH: &str = "crates/tako-core/src/text_edit.rs";
const LINE_OPS_SRC: &str = include_str!("../../tako-core/src/text_edit/line_ops.rs");
const LINE_OPS_PATH: &str = "crates/tako-core/src/text_edit/line_ops.rs";
const TERMINAL_SRC: &str = include_str!("../../tako-core/src/terminal.rs");
const TERMINAL_PATH: &str = "crates/tako-core/src/terminal.rs";
const RUNNER_SRC: &str = include_str!("../../tako-core/src/runner.rs");
const RUNNER_PATH: &str = "crates/tako-core/src/runner.rs";
const CARD_SRC: &str = include_str!("../../tako-core/src/command_card.rs");
const CARD_PATH: &str = "crates/tako-core/src/command_card.rs";
const BACKEND_SRC: &str = include_str!("../../tako-core/src/backend/mod.rs");
const BACKEND_PATH: &str = "crates/tako-core/src/backend/mod.rs";
const LSP_FORMAT_SRC: &str = include_str!("../../tako-core/src/lsp/format.rs");
const LSP_FORMAT_PATH: &str = "crates/tako-core/src/lsp/format.rs";
const LSP_RENAME_SRC: &str = include_str!("../../tako-core/src/lsp/rename.rs");
const LSP_RENAME_PATH: &str = "crates/tako-core/src/lsp/rename.rs";
const FILE_MOVE_SRC: &str = include_str!("../../tako-core/src/file_move.rs");
const FILE_MOVE_PATH: &str = "crates/tako-core/src/file_move.rs";
const FILE_COPY_SRC: &str = include_str!("../../tako-core/src/file_copy.rs");
const FILE_COPY_PATH: &str = "crates/tako-core/src/file_copy.rs";
const REMOTE_OPEN_SRC: &str = include_str!("../../tako-core/src/remote_open.rs");
const REMOTE_OPEN_PATH: &str = "crates/tako-core/src/remote_open.rs";
const SESSION_RESTART_SRC: &str = include_str!("../../tako-core/src/session_restart.rs");
const SESSION_RESTART_PATH: &str = "crates/tako-core/src/session_restart.rs";

// 型ごとの通し番号（網羅 match = バリアントを足すとここがコンパイルで落ち、
// [`core_cases`] へ見本と旧文を足すまで通らない）

fn text_edit_index(e: &TextEditError) -> usize {
    match e {
        TextEditError::Read(_) => 0,
        TextEditError::InvalidUtf8 => 1,
        TextEditError::ExternalChanged => 2,
        TextEditError::ExternalDeleted => 3,
        TextEditError::NotEditable(NotEditable::OverLimit(_)) => 4,
        TextEditError::NotEditable(NotEditable::Binary) => 5,
        TextEditError::ReadOnly => 6,
        TextEditError::Write(_) => 7,
    }
}

fn range_edit_index(e: &RangeEditError) -> usize {
    match e {
        RangeEditError::ZeroLine => 0,
        RangeEditError::LineOutOfRange { .. } => 1,
        RangeEditError::ColumnOutOfRange { .. } => 2,
        RangeEditError::NotCharBoundary { .. } => 3,
        RangeEditError::InvertedRange { .. } => 4,
        RangeEditError::VersionMismatch { .. } => 5,
        RangeEditError::Changes(_) => 6,
        RangeEditError::NoPrimaryRange { .. } => 7,
    }
}

fn changes_index(e: &ChangesError) -> usize {
    match e {
        ChangesError::OutOfBounds { .. } => 0,
        ChangesError::Inverted { .. } => 1,
        ChangesError::NotCharBoundary { .. } => 2,
        ChangesError::Overlap { .. } => 3,
        ChangesError::VersionMismatch { .. } => 4,
    }
}

fn line_op_index(e: &LineOpError) -> usize {
    match e {
        LineOpError::NoCommentSyntax { .. } => 0,
    }
}

fn session_index(e: &SessionError) -> usize {
    match e {
        SessionError::Pty(_) => 0,
        SessionError::EventLoop(_) => 1,
    }
}

fn runner_index(e: &RunnerError) -> usize {
    match e {
        RunnerError::NoCommand(_) => 0,
        RunnerError::ProfileNotFound(_) => 1,
        RunnerError::CwdNotFound(_) => 2,
    }
}

fn card_index(e: &CommandCardError) -> usize {
    match e {
        CommandCardError::NoCommands => 0,
        CommandCardError::EmptyCommand { .. } => 1,
        CommandCardError::CommandTooLong { .. } => 2,
        CommandCardError::ControlCharacter { .. } => 3,
        CommandCardError::TooManyCommands { .. } => 4,
        CommandCardError::LabelTooLong { .. } => 5,
        CommandCardError::CardNotFound { .. } => 6,
        CommandCardError::IndexOutOfRange { .. } => 7,
        CommandCardError::StillRunning { .. } => 8,
    }
}

fn backend_index(e: &BackendError) -> usize {
    match e {
        BackendError::Unsupported { .. } => 0,
        BackendError::InvalidSession { .. } => 1,
        BackendError::Operation(_) => 2,
    }
}

fn invalid_session_index(r: &InvalidSessionReason) -> usize {
    match r {
        InvalidSessionReason::Empty => 0,
        InvalidSessionReason::TargetExpression => 1,
        InvalidSessionReason::Whitespace => 2,
        InvalidSessionReason::NotOurs => 3,
    }
}

fn format_parse_index(e: &FormatParseError) -> usize {
    match e {
        FormatParseError::NotArray => 0,
        FormatParseError::Malformed { .. } => 1,
    }
}

fn rename_parse_index(e: &RenameParseError) -> usize {
    match e {
        RenameParseError::NotObject => 0,
        RenameParseError::MalformedChange { .. } => 1,
        RenameParseError::MalformedChanges => 2,
    }
}

fn move_refusal_index(r: &MoveRefusal) -> usize {
    match r {
        MoveRefusal::SourceMissing => 0,
        MoveRefusal::DestNotDir => 1,
        MoveRefusal::NoName => 2,
        MoveRefusal::IntoSelf => 3,
        MoveRefusal::IntoDescendant => 4,
        MoveRefusal::NameTaken => 5,
        MoveRefusal::CrossDevice => 6,
        MoveRefusal::Remote => 7,
        MoveRefusal::WorkspaceRoot => 8,
        MoveRefusal::Io(_) => 9,
    }
}
const MOVE_REFUSALS: usize = 10;

fn copy_refusal_index(r: &CopyRefusal) -> usize {
    match r {
        CopyRefusal::SourceMissing => 0,
        CopyRefusal::DestNotDir => 1,
        CopyRefusal::NoName => 2,
        CopyRefusal::IntoSelf => 3,
        CopyRefusal::IntoDescendant => 4,
        CopyRefusal::NameTaken => 5,
        CopyRefusal::NamesExhausted => 6,
        CopyRefusal::Unreadable(_) => 7,
        CopyRefusal::Unwritable(_) => 8,
        CopyRefusal::Special(_) => 9,
        CopyRefusal::SymlinkPrivilege(_) => 10,
        CopyRefusal::NoSpace => 11,
        CopyRefusal::Io(_) => 12,
        CopyRefusal::Vanished(_) => 13,
        CopyRefusal::NotRun => 14,
        CopyRefusal::Cancelled => 15,
    }
}
const COPY_REFUSALS: usize = 16;

fn ssh_block_index(b: &PaneSshBlock) -> usize {
    match b {
        PaneSshBlock::NoSession => 0,
        PaneSshBlock::AltScreen => 1,
        PaneSshBlock::Running => 2,
        PaneSshBlock::AgentRole => 3,
    }
}
const SSH_BLOCKS: usize = 4;

/// 見本のペイン番号（SSH 化の断りは `pane {pane}` で始まる）
const SSH_BLOCK_PANE: u64 = 7;

/// SSH 化の断りの見本と #2365 より前の固定文（`PaneSshBlock::message` の日本語をペイン 7 で展開したもの）
fn ssh_block_table() -> Vec<(PaneSshBlock, &'static str)> {
    vec![
        (
            PaneSshBlock::NoSession,
            "pane 7 にはターミナルセッションが無い（プレビュー等）ので SSH 化できない。\
             target=split で新しいペインを作って接続する",
        ),
        (
            PaneSshBlock::AltScreen,
            "pane 7 は全画面 TUI を表示中（素のシェルではない）ので SSH 化できない。\
             TUI を終了させるか、target=split で新しいペインを作って接続する",
        ),
        (
            PaneSshBlock::Running,
            "pane 7 はコマンド実行中なので SSH 化できない（入力が実行中の\
             プロセスへ流れる）。終わるのを待つか、target=split で新しいペインを作って接続する",
        ),
        (
            PaneSshBlock::AgentRole,
            "pane 7 は AI エージェントのペインなので SSH 化できない\
             （対話が壊れる）。target=split で新しいペインを作って接続する",
        ),
    ]
}

/// SSH 化の断りを [`Bilingual`] の口へ載せる（`text_in` がペイン番号を受けるので見本の番号を束ねる）。
/// `Display` は利用者へ出す口の `message`（表示言語）
#[derive(Debug)]
struct SshBlockAt(PaneSshBlock);

impl std::fmt::Display for SshBlockAt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0.message(SSH_BLOCK_PANE))
    }
}

impl Bilingual for SshBlockAt {
    fn text(&self, lang: Lang) -> String {
        self.0.text_in(SSH_BLOCK_PANE, lang)
    }
}

fn restart_block_index(b: &RestartBlock) -> usize {
    match b {
        RestartBlock::NoSession => 0,
        RestartBlock::NotAgent => 1,
        RestartBlock::AgentUnsupported { .. } => 2,
        RestartBlock::SessionUnresolved => 3,
        RestartBlock::AgentProcessNotFound => 4,
        RestartBlock::HandoffNeedsMaster => 5,
        RestartBlock::Busy => 6,
        RestartBlock::QueuedMessages => 7,
        RestartBlock::UserDraft => 8,
        RestartBlock::Dialog => 9,
        RestartBlock::ConversationMissing => 10,
        RestartBlock::RestartInProgress => 11,
    }
}
const RESTART_BLOCKS: usize = 12;

fn relaunch_index(f: &RelaunchFailure) -> usize {
    match f {
        RelaunchFailure::ProcessStuck => 0,
        RelaunchFailure::CommandFlowTimeout => 1,
        RelaunchFailure::ConversationNotFound => 2,
        RelaunchFailure::AgentExited => 3,
        RelaunchFailure::PaneClosed => 4,
    }
}
const RELAUNCH_FAILURES: usize = 5;

fn auto_skip_index(s: &AutoTerminalSkip) -> usize {
    match s {
        AutoTerminalSkip::Disabled => 0,
        AutoTerminalSkip::AlreadyConnected { .. } => 1,
    }
}
const AUTO_SKIPS: usize = 2;

/// 見本のペイン番号（会話の再起動の断りと建て直しの失敗は `pane {pane}` を含む）
const RESTART_PANE: u64 = 7;

/// 会話の再起動の断りの見本（断り, mode, 腕の頭, #2365 より前の固定文）。
/// 旧文は origin/main の `RestartBlock::message` の日本語をペイン 7・系統 codex で展開したもの。
/// mode で文が変わるのは系統の未対応とエージェントが居ないときだけなので、その 2 種は両方の mode を持つ
fn restart_block_table() -> Vec<(RestartBlock, SessionRestartMode, &'static str, &'static str)> {
    use SessionRestartMode as M;
    vec![
        (RestartBlock::NoSession, M::Harness, "NoSession", "pane 7 にはターミナルセッションが無い（プレビュー等）ので再起動できない。エージェントが動いているペインを指定する"),
        (RestartBlock::NotAgent, M::Harness, "NotAgent", "pane 7 は AI エージェントのペインではない（role が無い）のでセッション再起動の対象外。`tako list` の role で対象ペインを確認する"),
        (RestartBlock::AgentUnsupported { agent: Agent::Codex }, M::Harness, "AgentUnsupported { agent }, M::Harness", "pane 7 の系統（codex）は tako からの resume に未対応なのでハーネス更新できない（claude のみ）。手動なら codex は `codex resume`、agy は `agy --conversation` を使う。対応状況は `tako agent-support` を参照"),
        (RestartBlock::AgentUnsupported { agent: Agent::Codex }, M::Handoff, "AgentUnsupported { agent }, M::Handoff", "pane 7 の系統（codex）は tako からの引き継ぎ再起動に未対応（claude のみ実測済み）。対応状況は `tako agent-support` を参照"),
        (RestartBlock::SessionUnresolved, M::Harness, "SessionUnresolved", "pane 7 の claude の会話（session_id）を解決できないのでハーネス更新できない（resume 先が分からないまま終了させると会話を失う）。`tako sessions list` で会話を確認し、必要なら `tako sessions resume <id>` を使う"),
        (RestartBlock::AgentProcessNotFound, M::Harness, "AgentProcessNotFound, M::Harness", "pane 7 で動いているエージェント CLI のプロセスが見つからず、シェルが入力待ちとも確かめられないのでハーネス更新できない（終了させる相手が分からないまま resume の行を打つと、動いているエージェントへの指示として入力されてしまう）。すでに終了しているなら `tako sessions resume <id>` で会話を別ペインへ開く"),
        (RestartBlock::AgentProcessNotFound, M::Handoff, "AgentProcessNotFound, M::Handoff", "pane 7 ではエージェントが動いていないので引き継ぎを書かせられない（依頼を受け取る相手が居ない）。同じ会話を戻すなら `tako session-restart --mode harness --pane 7` を使う"),
        (RestartBlock::HandoffNeedsMaster, M::Harness, "HandoffNeedsMaster", "pane 7 は master ペインではないので引き継ぎ再起動できない（引き継ぎファイルの機構は master だけが持つ）。会話を保ったまま建て直すなら mode=harness を使う"),
        (RestartBlock::Busy, M::Harness, "Busy", "pane 7 は生成中 / コマンド実行中なので再起動しない（途中の作業を失う）。終わってからもう一度実行する"),
        (RestartBlock::QueuedMessages, M::Harness, "QueuedMessages", "pane 7 には未送信の指示がキューに残っているので再起動しない（その指示が失われる）。エージェントが処理し終えてからもう一度実行する"),
        (RestartBlock::UserDraft, M::Harness, "UserDraft", "pane 7 の入力欄に下書きが残っているので再起動しない（打ちかけの指示が失われる）。送信するか消してからもう一度実行する"),
        (RestartBlock::Dialog, M::Harness, "Dialog", "pane 7 は選択肢ダイアログを表示中なので再起動しない。`tako orchestrator respond --pane 7` で応答してからもう一度実行する"),
        (RestartBlock::ConversationMissing, M::Harness, "ConversationMissing", "pane 7 の会話の記録（claude の transcript）が見つからないのでハーネス更新できない（終了させてから resume しても `No conversation found` で落ち、会話も画面も失う）。`tako sessions list` で再開できる会話（resumable）を確認する"),
        (RestartBlock::RestartInProgress, M::Harness, "RestartInProgress", "pane 7 の建て直しがまだ終わっていないので重ねて再起動しない（起動し直したばかりのエージェントをまた終了させてしまう）。`tako session-restart --pane 7` の last_restart で進み具合を確かめ、終わってからもう一度実行する"),
    ]
}

/// 建て直しの失敗の見本（失敗, 終了コード, #2365 より前の固定文。ペイン 7 で展開）
fn relaunch_table() -> Vec<(RelaunchFailure, Option<i32>, &'static str)> {
    vec![
        (RelaunchFailure::ProcessStuck, Some(1), "pane 7 のエージェントが SIGKILL 後も終わらないので建て直しを中止した。ペインで直接終了させてから `tako session-restart --mode harness --pane 7` をやり直す"),
        (RelaunchFailure::CommandFlowTimeout, Some(1), "pane 7 のシェルへ再開コマンドを送り届けられなかった（シェルが入力を受け付けない）。ペインの状態を `tako read --pane 7` で確かめ、`tako session-restart --mode harness --pane 7` をやり直す"),
        (RelaunchFailure::ConversationNotFound, Some(1), "pane 7 で再開した claude が「会話が見つからない」で終わった（終了コード 1）。`tako sessions list` で会話の記録（resumable）を確かめ、`tako sessions resume <id>` で開き直す"),
        (RelaunchFailure::AgentExited, Some(1), "pane 7 で再開したエージェントがすぐ終わった（終了コード 1）。`tako read --pane 7` で理由を確かめ、`tako session-restart --mode harness --pane 7` をやり直す"),
        (RelaunchFailure::PaneClosed, Some(1), "pane 7 が建て直しの途中で閉じられた。会話は `tako sessions resume <id>` で別ペインへ開ける"),
        (RelaunchFailure::ConversationNotFound, None, "pane 7 で再開した claude が「会話が見つからない」で終わった。`tako sessions list` で会話の記録（resumable）を確かめ、`tako sessions resume <id>` で開き直す"),
    ]
}

/// リモートフォルダを開いたときに繋がなかった理由の見本（#2365 より前の固定文）
fn auto_skip_table() -> Vec<(AutoTerminalSkip, &'static str)> {
    vec![
        (AutoTerminalSkip::Disabled, "terminal=false が指定されたのでターミナルは繋がない（繋ぐなら `tako remote-folder ssh-pane <host> <path>`）"),
        (AutoTerminalSkip::AlreadyConnected { pane: 7 }, "pane 7 が同じホストへ繋がっているので新しいペインは作らない（別に立てるなら `tako open-in remote <host> --remote-dir <path>`）"),
    ]
}

/// 会話の再起動の断りを [`Bilingual`] の口へ載せる。`Display` は利用者へ出す口の `message`（表示言語）
#[derive(Debug)]
struct RestartBlockAt(RestartBlock, SessionRestartMode);

impl std::fmt::Display for RestartBlockAt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0.message(RESTART_PANE, self.1))
    }
}

impl Bilingual for RestartBlockAt {
    fn text(&self, lang: Lang) -> String {
        self.0.text_in(RESTART_PANE, self.1, lang)
    }
}

/// 建て直しの失敗を [`Bilingual`] の口へ載せる（`last_restart.message` = `message`）
#[derive(Debug)]
struct RelaunchAt(RelaunchFailure, Option<i32>);

impl std::fmt::Display for RelaunchAt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0.message(RESTART_PANE, self.1))
    }
}

impl Bilingual for RelaunchAt {
    fn text(&self, lang: Lang) -> String {
        self.0.text_in(RESTART_PANE, self.1, lang)
    }
}

/// 繋がなかった理由を [`Bilingual`] の口へ載せる（`terminal.note` = `note`）
#[derive(Debug)]
struct AutoSkipNote(AutoTerminalSkip);

impl std::fmt::Display for AutoSkipNote {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0.note())
    }
}

impl Bilingual for AutoSkipNote {
    fn text(&self, lang: Lang) -> String {
        self.0.text_in(lang)
    }
}

/// 移動の断りの見本と #2365 より前の固定文（`MoveRefusal::reason` の日本語。値は ASCII）
fn move_refusal_table() -> Vec<(MoveRefusal, &'static str)> {
    vec![
        (MoveRefusal::SourceMissing, "移す元が見つからない"),
        (MoveRefusal::DestNotDir, "移動先がフォルダではない"),
        (MoveRefusal::NoName, "移す元に名前が無い"),
        (MoveRefusal::IntoSelf, "フォルダを自分自身へは移せない"),
        (
            MoveRefusal::IntoDescendant,
            "フォルダを自分の配下へは移せない",
        ),
        (
            MoveRefusal::NameTaken,
            "移動先に同じ名前がある（上書きしない）",
        ),
        (
            MoveRefusal::CrossDevice,
            "別のボリュームへは移せない（コピーしてから元を消す移動は未対応）",
        ),
        (MoveRefusal::Remote, "リモート（SSH）の項目は移せない"),
        (
            MoveRefusal::WorkspaceRoot,
            "ワークスペースのフォルダ（見出し）は移せない",
        ),
        (
            MoveRefusal::Io("Permission denied (os error 13)".into()),
            "OS が断った: Permission denied (os error 13)",
        ),
    ]
}

/// コピーの断りの見本と #2365 より前の固定文（`CopyRefusal::reason` の日本語。値は ASCII）。
/// `Vanished` / `NotRun` は #2365 より前は `Io` の中身に日本語の文を入れていたもの
/// （`read_error` の NotFound・dispatch の `finish_offload`）で、表示は `Io` の形のまま
fn copy_refusal_table() -> Vec<(CopyRefusal, &'static str)> {
    use std::path::PathBuf;
    vec![
        (CopyRefusal::SourceMissing, "コピー元が見つからない"),
        (CopyRefusal::DestNotDir, "貼り付け先がフォルダではない"),
        (CopyRefusal::NoName, "コピー元に名前が無い"),
        (
            CopyRefusal::IntoSelf,
            "フォルダを自分自身の中へはコピーできない",
        ),
        (
            CopyRefusal::IntoDescendant,
            "フォルダを自分の配下へはコピーできない",
        ),
        (
            CopyRefusal::NameTaken,
            "貼り付け先に同じ名前ができた（上書きしない）",
        ),
        (
            CopyRefusal::NamesExhausted,
            "空いている名前が見つからない（上書きしない）",
        ),
        (
            CopyRefusal::Unreadable(PathBuf::from("/tmp/secret")),
            "読めない項目がある: /tmp/secret",
        ),
        (
            CopyRefusal::Unwritable(PathBuf::from("/tmp/locked")),
            "書き込めない: /tmp/locked",
        ),
        (
            CopyRefusal::Special(PathBuf::from("/tmp/fifo")),
            "特殊なファイル（FIFO・ソケット・デバイス）はコピーできない: /tmp/fifo",
        ),
        (
            CopyRefusal::SymlinkPrivilege(PathBuf::from("/tmp/link")),
            "シンボリックリンクを作る権限が無い（Windows は開発者モードか管理者が要る）: /tmp/link",
        ),
        (CopyRefusal::NoSpace, "空き容量が足りない"),
        (
            CopyRefusal::Io("Permission denied (os error 13)".into()),
            "OS が断った: Permission denied (os error 13)",
        ),
        (
            CopyRefusal::Vanished(PathBuf::from("/tmp/gone")),
            "OS が断った: コピーの途中で見つからなくなった: /tmp/gone",
        ),
        (CopyRefusal::NotRun, "OS が断った: コピーが走らなかった"),
        (CopyRefusal::Cancelled, "取り消した（作りかけは消した）"),
    ]
}

fn io(kind: std::io::ErrorKind, message: &str) -> std::io::Error {
    std::io::Error::new(kind, message.to_string())
}

/// 型ごとの見本（値は ASCII。英語側の検査で値の日本語を拾わないため）
fn text_edit_samples() -> Vec<TextEditError> {
    vec![
        TextEditError::Read(io(std::io::ErrorKind::NotFound, "gone")),
        TextEditError::InvalidUtf8,
        TextEditError::ExternalChanged,
        TextEditError::ExternalDeleted,
        TextEditError::NotEditable(NotEditable::OverLimit(Truncation::Lines { lines: 300_000 })),
        TextEditError::NotEditable(NotEditable::Binary),
        TextEditError::ReadOnly,
        TextEditError::Write(io(std::io::ErrorKind::Other, "disk full")),
    ]
}

fn range_edit_samples() -> Vec<RangeEditError> {
    vec![
        RangeEditError::ZeroLine,
        RangeEditError::LineOutOfRange { line: 9, total: 3 },
        RangeEditError::ColumnOutOfRange {
            line: 2,
            column: 8,
            length: 5,
        },
        RangeEditError::NotCharBoundary { line: 1, column: 2 },
        RangeEditError::InvertedRange {
            start_line: 3,
            start_column: 4,
            end_line: 1,
            end_column: 2,
        },
        RangeEditError::VersionMismatch {
            expected: 5,
            actual: 6,
        },
        RangeEditError::Changes(ChangesError::Overlap {
            first: 1,
            second: 2,
        }),
        RangeEditError::NoPrimaryRange {
            primary: 3,
            count: 2,
        },
    ]
}

fn changes_samples() -> Vec<ChangesError> {
    vec![
        ChangesError::OutOfBounds {
            index: 2,
            start: 10,
            end: 20,
            len: 5,
        },
        ChangesError::Inverted {
            index: 1,
            start: 9,
            end: 3,
        },
        ChangesError::NotCharBoundary { index: 4 },
        ChangesError::Overlap {
            first: 1,
            second: 2,
        },
        ChangesError::VersionMismatch {
            expected: 5,
            actual: 6,
        },
    ]
}

fn card_samples() -> Vec<CommandCardError> {
    vec![
        CommandCardError::NoCommands,
        CommandCardError::EmptyCommand { index: 2 },
        CommandCardError::CommandTooLong {
            index: 1,
            len: 5000,
            max: 4096,
        },
        CommandCardError::ControlCharacter { index: 3 },
        CommandCardError::TooManyCommands { len: 11, max: 10 },
        CommandCardError::LabelTooLong { len: 201, max: 200 },
        CommandCardError::CardNotFound { id: 4 },
        CommandCardError::IndexOutOfRange { index: 5, len: 1 },
        CommandCardError::StillRunning { index: 1, pane: 31 },
    ]
}

const INVALID_SESSION_REASONS: [InvalidSessionReason; 4] = [
    InvalidSessionReason::Empty,
    InvalidSessionReason::TargetExpression,
    InvalidSessionReason::Whitespace,
    InvalidSessionReason::NotOurs,
];

/// 全型の見本と、#2365 より前の固定文（`#[error(...)]` / `write!` の書式を見本の値で展開したもの）
fn core_cases() -> Vec<CoreCase> {
    fn case(
        value: impl Bilingual + 'static,
        (src, path, from): (&'static str, &'static str, &'static str),
        arm: &'static str,
        old_ja: &'static str,
    ) -> CoreCase {
        CoreCase {
            value: Box::new(value),
            src,
            path,
            from,
            arm,
            old_ja,
            passthrough: false,
        }
    }
    let text_edit = (TEXT_EDIT_SRC, TEXT_EDIT_PATH, "impl TextEditError {");
    let range = (TEXT_EDIT_SRC, TEXT_EDIT_PATH, "impl RangeEditError {");
    let changes = (TEXT_EDIT_SRC, TEXT_EDIT_PATH, "impl ChangesError {");
    let line_op = (LINE_OPS_SRC, LINE_OPS_PATH, "impl LineOpError {");
    let session = (TERMINAL_SRC, TERMINAL_PATH, "impl SessionError {");
    let runner = (RUNNER_SRC, RUNNER_PATH, "impl RunnerError {");
    let card = (CARD_SRC, CARD_PATH, "impl CommandCardError {");
    let backend = (BACKEND_SRC, BACKEND_PATH, "impl BackendError {");
    let reason = (BACKEND_SRC, BACKEND_PATH, "impl InvalidSessionReason {");
    let format = (LSP_FORMAT_SRC, LSP_FORMAT_PATH, "impl ParseError {");
    let rename = (LSP_RENAME_SRC, LSP_RENAME_PATH, "impl ParseError {");

    let text_edit_arms: [(&str, &str); 8] = [
        ("Read", "ファイルを読み込めない: gone"),
        ("InvalidUtf8", "UTF-8 テキストではないため編集できない"),
        (
            "ExternalChanged",
            "ファイルが外部で変更されたため保存しなかった",
        ),
        ("ExternalDeleted", "ファイルが外部で削除されている"),
        (
            "NotEditable(NotEditable::OverLimit",
            "ディスクの中身が編集できる上限を超えるため読み直せない: 300,000 行（上限 100,000 行）",
        ),
        (
            "NotEditable(NotEditable::Binary",
            "バイナリファイルは編集できない",
        ),
        // #2365 より前は `Write(io::Error::new(PermissionDenied, "読み取り専用ファイル"))`
        ("ReadOnly", "ファイルへ保存できない: 読み取り専用ファイル"),
        ("Write", "ファイルへ保存できない: disk full"),
    ];
    let range_arms: [(&str, &str); 8] = [
        ("ZeroLine", "行は 1 始まり（0 行目は無い）"),
        ("LineOutOfRange", "行 9 は文書の範囲外（全 3 行）"),
        ("ColumnOutOfRange", "行 2 桁 8 は行の長さ 5 を超えている"),
        ("NotCharBoundary", "行 1 桁 2 は文字の途中を指している"),
        ("InvertedRange", "範囲の終わり 1:2 が始まり 3:4 より前"),
        ("VersionMismatch", "文書の版が違う（指定 5 / 現在 6）"),
        ("Changes", "1 番目と 2 番目の編集の範囲が重なっている"),
        (
            "NoPrimaryRange",
            "置き換える範囲が無いか、カーソルを置く範囲の番号 3 が外（2 件）",
        ),
    ];
    let changes_arms: [(&str, &str); 5] = [
        (
            "OutOfBounds",
            "2 番目の編集の範囲 10..20 が本文（5 バイト）の外",
        ),
        (
            "Inverted",
            "1 番目の編集の範囲 9..3 は始まりが終わりより後ろ",
        ),
        (
            "NotCharBoundary",
            "4 番目の編集の範囲が文字の途中を指している",
        ),
        ("Overlap", "1 番目と 2 番目の編集の範囲が重なっている"),
        ("VersionMismatch", "文書の版が違う（指定 5 / 現在 6）"),
    ];
    let card_arms: [(&str, &str); 9] = [
        ("NoCommands", "コマンドが 1 件も指定されていない"),
        ("EmptyCommand", "空のコマンドは提示できない（2 件目）"),
        ("CommandTooLong", "コマンドが長すぎる（1 件目: 5000 バイト > 上限 4096）"),
        (
            "ControlCharacter",
            "コマンドに制御文字が含まれている（3 件目。改行とタブ以外は不可）",
        ),
        (
            "TooManyCommands",
            "1 カードに載せられるコマンドは 10 件まで（指定: 11 件）",
        ),
        ("LabelTooLong", "ラベルが長すぎる（201 文字 > 上限 200）"),
        ("CardNotFound", "カードが見つからない（id=4）"),
        (
            "IndexOutOfRange",
            "コマンド番号が範囲外（指定: 5、このカードは 1〜1）",
        ),
        (
            "StillRunning",
            "このコマンドはまだ実行中（1 件目・ペイン 31）。終わるか、そのペインを閉じてからもう一度実行する",
        ),
    ];
    let reason_arms: [(&str, &str); 4] = [
        ("Empty", "セッション名が空"),
        (
            "TargetExpression",
            "tmux のターゲット式（session:window.pane）はセッション名として使えない",
        ),
        ("Whitespace", "セッション名に空白・制御文字は使えない"),
        ("NotOurs", "tako が作った器ではない（接頭辞が一致しない）"),
    ];

    let mut out = Vec::new();
    for e in text_edit_samples() {
        let (arm, old) = text_edit_arms[text_edit_index(&e)];
        out.push(case(e, text_edit, arm, old));
    }
    for e in range_edit_samples() {
        let (arm, old) = range_arms[range_edit_index(&e)];
        out.push(case(e, range, arm, old));
    }
    for e in changes_samples() {
        let (arm, old) = changes_arms[changes_index(&e)];
        out.push(case(e, changes, arm, old));
    }
    let e = LineOpError::NoCommentSyntax {
        name: "notes.txt".into(),
    };
    let _ = line_op_index(&e);
    out.push(case(
        e,
        line_op,
        "NoCommentSyntax",
        "notes.txt のコメント記号を知らない（コメントの記号を持たない形式）",
    ));
    for e in [
        SessionError::Pty(io(std::io::ErrorKind::Other, "openpty")),
        SessionError::EventLoop(io(std::io::ErrorKind::Other, "spawn")),
    ] {
        let (arm, old) = [
            ("Pty", "PTY の生成に失敗した"),
            ("EventLoop", "PTY IO スレッドの起動に失敗した"),
        ][session_index(&e)];
        out.push(case(e, session, arm, old));
    }
    for e in [
        RunnerError::NoCommand("hint".into()),
        RunnerError::ProfileNotFound("build".into()),
        RunnerError::CwdNotFound("/tmp/x".into()),
    ] {
        let (arm, old) = [
            ("NoCommand", "実行コマンドが見つからない: hint"),
            (
                "ProfileNotFound",
                "指定されたプロファイル 'build' はファイル内に宣言されていない",
            ),
            ("CwdNotFound", "cwd が存在しない: /tmp/x"),
        ][runner_index(&e)];
        out.push(case(e, runner, arm, old));
    }
    for e in card_samples() {
        let (arm, old) = card_arms[card_index(&e)];
        out.push(case(e, card, arm, old));
    }
    for e in [
        BackendError::Unsupported {
            note: "no detach".into(),
        },
        BackendError::InvalidSession {
            name: "tako-abc:0.0".into(),
            reason: InvalidSessionReason::TargetExpression,
        },
        BackendError::Operation("tmux: no server".into()),
    ] {
        let i = backend_index(&e);
        let (arm, old) = [
            ("Unsupported", "no detach"),
            (
                "InvalidSession",
                "セッション名として不正（tako-abc:0.0）: tmux のターゲット式（session:window.pane）はセッション名として使えない",
            ),
            ("Operation", "tmux: no server"),
        ][i];
        let mut c = case(e, backend, arm, old);
        c.passthrough = i != 1;
        out.push(c);
    }
    for r in INVALID_SESSION_REASONS {
        let (arm, old) = reason_arms[invalid_session_index(&r)];
        out.push(case(r, reason, arm, old));
    }
    for e in [
        FormatParseError::NotArray,
        FormatParseError::Malformed { index: 2 },
    ] {
        let (arm, old) = [
            ("NotArray", "TextEdit の配列ではない"),
            ("Malformed", "2 番目の TextEdit の形が違う"),
        ][format_parse_index(&e)];
        out.push(case(e, format, arm, old));
    }
    for e in [
        RenameParseError::NotObject,
        RenameParseError::MalformedChange { index: 3 },
        RenameParseError::MalformedChanges,
    ] {
        let (arm, old) = [
            ("NotObject", "WorkspaceEdit ではない"),
            ("MalformedChange", "documentChanges の 3 番目の形が違う"),
            ("MalformedChanges", "changes の値が TextEdit の配列ではない"),
        ][rename_parse_index(&e)];
        out.push(case(e, rename, arm, old));
    }
    // #2365 の続き: 移動・コピーの断りの理由（dispatch の「移動できない」「コピーできない」が包む）
    let moves = (FILE_MOVE_SRC, FILE_MOVE_PATH, "impl MoveRefusal {");
    let copies = (FILE_COPY_SRC, FILE_COPY_PATH, "impl CopyRefusal {");
    for (r, old) in move_refusal_table() {
        let arm = variant_name(&format!("{r:?}")).to_string().leak();
        out.push(case(r, moves, arm, old));
    }
    for (r, old) in copy_refusal_table() {
        let arm = variant_name(&format!("{r:?}")).to_string().leak();
        out.push(case(r, copies, arm, old));
    }
    // #2365 の続き: 既存ペインの SSH 化の断り（`list` の `can_ssh.note`・open-in remote の target=pane の断り）
    let ssh = (REMOTE_OPEN_SRC, REMOTE_OPEN_PATH, "impl PaneSshBlock {");
    for (b, old) in ssh_block_table() {
        let arm = variant_name(&format!("{b:?}")).to_string().leak();
        out.push(case(SshBlockAt(b), ssh, arm, old));
    }
    // #2365 の続き: 会話の再起動の断り（`tako session-restart` / MCP の断り・下見の `modes[].message`）と
    // 建て直しの失敗（`last_restart.message`）、リモートフォルダの自動接続の注記（`terminal.note`）
    let restart = (
        SESSION_RESTART_SRC,
        SESSION_RESTART_PATH,
        "pub fn text_in(self, pane: u64, mode: SessionRestartMode",
    );
    for (b, mode, arm, old) in restart_block_table() {
        out.push(case(RestartBlockAt(b, mode), restart, arm, old));
    }
    let relaunch = (
        SESSION_RESTART_SRC,
        SESSION_RESTART_PATH,
        "pub fn text_in(self, pane: u64, exit_code: Option<i32>",
    );
    for (f, code, old) in relaunch_table() {
        let arm = variant_name(&format!("{f:?}")).to_string().leak();
        out.push(case(RelaunchAt(f, code), relaunch, arm, old));
    }
    let skip = (REMOTE_OPEN_SRC, REMOTE_OPEN_PATH, "impl AutoTerminalSkip {");
    for (sk, old) in auto_skip_table() {
        let arm = variant_name(&format!("{sk:?}")).to_string().leak();
        out.push(case(AutoSkipNote(sk), skip, arm, old));
    }
    out
}

/// 落ちたときに添える「日英の対を書いた行」
fn core_where(c: &CoreCase, lang: Lang) -> String {
    match arm_line(c.src, c.from, c.arm, lang) {
        Some(line) => format!("{}:{line}", c.path),
        None => format!("{}（{} の腕が見つからない）", c.path, c.arm),
    }
}

#[test]
fn core_のエラー型の見本は全バリアントを1つずつ持つ() {
    covers_all(&text_edit_samples(), text_edit_index, 8);
    covers_all(&range_edit_samples(), range_edit_index, 8);
    covers_all(&changes_samples(), changes_index, 5);
    covers_all(&card_samples(), card_index, 9);
    covers_all(&INVALID_SESSION_REASONS, invalid_session_index, 4);
    let moves: Vec<MoveRefusal> = move_refusal_table().into_iter().map(|(r, _)| r).collect();
    covers_all(&moves, move_refusal_index, MOVE_REFUSALS);
    let copies: Vec<CopyRefusal> = copy_refusal_table().into_iter().map(|(r, _)| r).collect();
    covers_all(&copies, copy_refusal_index, COPY_REFUSALS);
    let blocks: Vec<PaneSshBlock> = ssh_block_table().into_iter().map(|(b, _)| b).collect();
    covers_all(&blocks, ssh_block_index, SSH_BLOCKS);
    // 会話の再起動の断りは mode ごとの行を持つので、バリアントの網羅は Harness の行で見る
    let restarts: Vec<RestartBlock> = restart_block_table()
        .into_iter()
        .filter(|(_, mode, _, _)| *mode == SessionRestartMode::Harness)
        .map(|(b, ..)| b)
        .collect();
    covers_all(&restarts, restart_block_index, RESTART_BLOCKS);
    let relaunches: Vec<RelaunchFailure> = relaunch_table()
        .into_iter()
        .filter(|(_, code, _)| code.is_some())
        .map(|(f, ..)| f)
        .collect();
    covers_all(&relaunches, relaunch_index, RELAUNCH_FAILURES);
    let skips: Vec<AutoTerminalSkip> = auto_skip_table().into_iter().map(|(sk, _)| sk).collect();
    covers_all(&skips, auto_skip_index, AUTO_SKIPS);
    // 1 つずつ並べた型（LineOp / Session / Runner / Backend / ParseError 2 種）は
    // 見本の数を網羅 match の通し番号の数とそろえる
    let cases = core_cases();
    let count = |from: &str, path: &str| {
        cases
            .iter()
            .filter(|c| c.from == from && c.path == path)
            .count()
    };
    assert_eq!(count("impl LineOpError {", LINE_OPS_PATH), 1);
    assert_eq!(count("impl SessionError {", TERMINAL_PATH), 2);
    assert_eq!(count("impl RunnerError {", RUNNER_PATH), 3);
    assert_eq!(count("impl BackendError {", BACKEND_PATH), 3);
    assert_eq!(count("impl ParseError {", LSP_FORMAT_PATH), 2);
    assert_eq!(count("impl ParseError {", LSP_RENAME_PATH), 3);
}

#[test]
fn core_のエラー型が日英を持ち英語に日本語が混ざらない() {
    for c in core_cases() {
        let debug = format!("{:?}", c.value);
        let (ja, en) = (c.value.text(Lang::Ja), c.value.text(Lang::En));
        let at = |lang| core_where(&c, lang);
        assert!(
            !ja.trim().is_empty(),
            "{debug} の日本語が空（{}）",
            at(Lang::Ja)
        );
        assert!(
            !en.trim().is_empty(),
            "{debug} の英語が空（{}）",
            at(Lang::En)
        );
        if let Some(ch) = has_japanese(&en) {
            panic!(
                "{debug} の英語に日本語（{ch}）が混ざる: {en}（{}）",
                at(Lang::En)
            );
        }
        if c.passthrough {
            assert_eq!(
                ja,
                en,
                "{debug} は作り手の文をそのまま出す（{}）",
                at(Lang::En)
            );
        } else {
            assert_ne!(ja, en, "{debug} の英語が日本語と同じ文（{}）", at(Lang::En));
        }
    }
}

#[test]
fn core_のエラー型の日本語は2365より前の固定文とバイト一致() {
    for c in core_cases() {
        assert_eq!(
            c.value.text(Lang::Ja),
            c.old_ja,
            "{:?}（{}）",
            c.value,
            core_where(&c, Lang::Ja)
        );
    }
}

/// 番犬自身の検査: 全見本の腕の行を日英とも引ける（引けないと名指しが空振りする）
#[test]
fn core_のエラー型の腕の行を日英とも引ける() {
    for c in core_cases() {
        for lang in [Lang::Ja, Lang::En] {
            assert!(
                arm_line(c.src, c.from, c.arm, lang).is_some(),
                "{:?} / {lang:?}: {} の {} 以降に Self::{} の腕が無い",
                c.value,
                c.path,
                c.from,
                c.arm
            );
        }
    }
}

/// 「見つからない」の読み（リモートの 404 寄せ）と「まだ実行中」の読み（リモートの 409 寄せ）は
/// 日英で同じ当たり方をする
#[test]
fn core_のエラー型の見つからないと実行中の読みは日英で同じ() {
    for c in core_cases() {
        let (ja, en) = (c.value.text(Lang::Ja), c.value.text(Lang::En));
        assert_eq!(
            E::says_not_found(&ja),
            E::says_not_found(&en),
            "{:?}: {ja} / {en}（{}）",
            c.value,
            core_where(&c, Lang::En)
        );
        assert_eq!(
            CommandCardError::says_still_running(&ja),
            CommandCardError::says_still_running(&en),
            "{:?}: {ja} / {en}（{}）",
            c.value,
            core_where(&c, Lang::En)
        );
    }
    // 当たるのは見つからない系・実行中だけ（前置きつきで載せても変わらない）
    for lang in [Lang::Ja, Lang::En] {
        let gone = CommandCardError::CardNotFound { id: 4 }.text_in(lang);
        assert!(E::says_not_found(&E::InvalidParams(gone).text_in(lang)));
        let running = CommandCardError::StillRunning { index: 1, pane: 31 }.text_in(lang);
        assert!(CommandCardError::says_still_running(
            &E::Operation(running).text_in(lang)
        ));
        let range = CommandCardError::IndexOutOfRange { index: 5, len: 1 }.text_in(lang);
        assert!(!E::says_not_found(&range) && !CommandCardError::says_still_running(&range));
    }
}

/// 境界: 入れ子（RangeEdit の中の Changes）は中の文をそのまま出し、前置きつきの断りへ
/// 載せても前置きは 1 回だけ。io エラーの原因は `source` で辿れる（表示には足さない）
#[test]
fn core_のエラー型の境界() {
    use std::error::Error as _;
    for lang in [Lang::Ja, Lang::En] {
        let inner = ChangesError::Inverted {
            index: 1,
            start: 9,
            end: 3,
        };
        let outer = RangeEditError::from(inner.clone());
        assert_eq!(outer.text_in(lang), inner.text_in(lang));
        let prefix = E::InvalidParams(String::new()).text_in(lang);
        let shown = E::InvalidParams(outer.text_in(lang)).text_in(lang);
        assert_eq!(shown.matches(prefix.as_str()).count(), 1, "{shown}");
        // 空の名前（InvalidSession の Empty）でも括弧の中が空になるだけで文は崩れない
        let empty = BackendError::InvalidSession {
            name: String::new(),
            reason: InvalidSessionReason::Empty,
        };
        assert!(empty
            .text_in(lang)
            .ends_with(InvalidSessionReason::Empty.text_in(lang)));
    }
    let pty = SessionError::Pty(io(std::io::ErrorKind::Other, "openpty"));
    assert_eq!(
        pty.source().map(|s| s.to_string()).as_deref(),
        Some("openpty")
    );
    let read = TextEditError::Read(io(std::io::ErrorKind::NotFound, "gone"));
    assert!(read.source().is_some());
    assert!(TextEditError::ReadOnly.source().is_none());
}

// ---- #2365 の続き: 移動・コピーの断りの包み（dispatch）と理由（tako-core）の全組み合わせ ----
//
// 包みだけ移すと「英語の包み + 日本語の理由」に混ざる（#2365 の 3 本目の worker の判断）ので、
// 理由ごと 1 本で移した。理由そのものは上の tako-core のエラー型の節が見る。ここでは包み
// （`Reason::MoveRefused` / `CopyRefused` と、それを並べる `AllFailed` / `PasteAllFailed`）へ理由の
// 全バリアントを入れ、1 つの断りの中で言語がそろうこと・日本語が #2365 より前の組み立てと
// バイト一致することを見る。落ちたら包みの腕と理由の腕の両方の行（`file:line`）を名指しする

/// 包みと理由の 1 組（表示用の名前・日英の文・#2365 より前の日本語・名指し）
struct Wrapped {
    debug: String,
    ja: String,
    en: String,
    old_ja: String,
    at: Box<dyn Fn(Lang) -> String>,
}

/// 理由の全バリアントを包んだもの（移動 = `run_file_move` / コピー = `copy_refused_text` の形）
fn wrapped_refusals() -> Vec<Wrapped> {
    let (src, dest) = ("/tmp/src", "/tmp/dest");
    let mut out = Vec::new();
    for (refusal, old) in move_refusal_table() {
        let wrap = Reason::MoveRefused {
            refusal: refusal.clone(),
            src: src.into(),
            dest: dest.into(),
        };
        let arm = variant_name(&format!("{refusal:?}")).to_string();
        out.push(Wrapped {
            debug: format!("{wrap:?}"),
            ja: wrap.text_in(Lang::Ja),
            en: wrap.text_in(Lang::En),
            // #2365 より前の `run_file_move` の `format!("移動できない: {}（{} → {}）", …)`
            old_ja: format!("移動できない: {old}（{src} → {dest}）"),
            at: Box::new(move |lang| {
                format!(
                    "包み {} / 理由 {}",
                    reason_where(&wrap, lang),
                    where_arm(
                        FILE_MOVE_SRC,
                        FILE_MOVE_PATH,
                        "impl MoveRefusal {",
                        &arm,
                        lang
                    )
                )
            }),
        });
    }
    for (refusal, old) in copy_refusal_table() {
        let wrap = Reason::CopyRefused {
            refusal: refusal.clone(),
            src: src.into(),
            dest: dest.into(),
        };
        let arm = variant_name(&format!("{refusal:?}")).to_string();
        out.push(Wrapped {
            debug: format!("{wrap:?}"),
            ja: wrap.text_in(Lang::Ja),
            en: wrap.text_in(Lang::En),
            // #2365 より前の `copy_refused_text` の `format!("コピーできない: {}（{} → {}）", …)`
            old_ja: format!("コピーできない: {old}（{src} → {dest}）"),
            at: Box::new(move |lang| {
                format!(
                    "包み {} / 理由 {}",
                    reason_where(&wrap, lang),
                    where_arm(
                        FILE_COPY_SRC,
                        FILE_COPY_PATH,
                        "impl CopyRefusal {",
                        &arm,
                        lang
                    )
                )
            }),
        });
    }
    out
}

#[test]
fn 移動とコピーの包みと理由の全組み合わせで1つの断りに日英が混ざらない() {
    let wrapped = wrapped_refusals();
    assert_eq!(wrapped.len(), MOVE_REFUSALS + COPY_REFUSALS);
    for w in &wrapped {
        assert_eq!(w.ja, w.old_ja, "{}（{}）", w.debug, (w.at)(Lang::Ja));
        if let Some(c) = has_japanese(&w.en) {
            panic!(
                "{} の英語の断りに日本語（{c}）が混ざる: {}（{}）",
                w.debug,
                w.en,
                (w.at)(Lang::En)
            );
        }
        assert_ne!(w.ja, w.en, "{} の英語が日本語と同じ文", w.debug);
        // 「見つからない」の読み（リモートの 404 寄せ）は包んでも日英で同じ
        assert_eq!(
            E::says_not_found(&w.ja),
            E::says_not_found(&w.en),
            "{}: {} / {}（{}）",
            w.debug,
            w.ja,
            w.en,
            (w.at)(Lang::En)
        );
        // dispatch はこの文を前置きの無い断り（`Operation`）で返す = CLI / MCP の応答そのもの
        for (lang, text) in [(Lang::Ja, &w.ja), (Lang::En, &w.en)] {
            assert_eq!(&E::Operation(text.clone()).text_in(lang), text);
        }
    }
    // 全部断られたときの並べ方（`many_reply` = N 件すべてできなかった / `paste_reply` =
    // 貼り付けできない（N 件すべて））も、並べた 1 件ずつの断りと同じ言語でそろう
    // 1 件ずつの断りの文を並べる包み（`AllFailed` / `PasteAllFailed`）
    type Gather = fn(Vec<String>) -> Reason;
    let alls: [(Gather, &str); 2] = [
        (Reason::AllFailed, "2 件すべてできなかった: "),
        (Reason::PasteAllFailed, "貼り付けできない（2 件すべて）: "),
    ];
    for pair in wrapped.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        for (all, old_head) in alls {
            let ja = all(vec![a.ja.clone(), b.ja.clone()]).text_in(Lang::Ja);
            assert_eq!(ja, format!("{old_head}{} / {}", a.old_ja, b.old_ja));
            let en_reason = all(vec![a.en.clone(), b.en.clone()]);
            let en = en_reason.text_in(Lang::En);
            if let Some(c) = has_japanese(&en) {
                panic!(
                    "{} の英語の断りに日本語（{c}）が混ざる: {en}（{}）",
                    variant_name(&format!("{en_reason:?}")),
                    reason_where(&en_reason, Lang::En)
                );
            }
        }
    }
}

/// 境界: 包みのパスが空・日本語のパス（パスは書き換えず、包みと理由の言語だけが変わる）。
/// 1 件だけ断られたときは並べずにその文をそのまま返す（`many_reply` / `paste_reply`）ので、
/// 件数の包みは 2 件以上でだけ使われる
#[test]
fn 移動とコピーの包みの境界() {
    let empty = Reason::MoveRefused {
        refusal: MoveRefusal::SourceMissing,
        src: String::new(),
        dest: String::new(),
    };
    assert_eq!(
        empty.text_in(Lang::Ja),
        "移動できない: 移す元が見つからない（ → ）"
    );
    assert_eq!(
        empty.text_in(Lang::En),
        "cannot move: the item to move was not found ( → )"
    );
    let named = Reason::CopyRefused {
        refusal: CopyRefusal::NameTaken,
        src: "/tmp/メモ.txt".into(),
        dest: "/tmp/移動先".into(),
    };
    let en = named.text_in(Lang::En);
    let at = reason_where(&named, Lang::En);
    assert!(en.starts_with("cannot copy: "), "{en}（{at}）");
    assert!(
        en.ends_with("(/tmp/メモ.txt → /tmp/移動先)"),
        "{en}（{at}）"
    );
    // パスを除けば日本語は残らない
    let without_paths = en.replace("/tmp/メモ.txt", "").replace("/tmp/移動先", "");
    assert!(has_japanese(&without_paths).is_none(), "{en}（{at}）");
    // 3 件以上でも件数と並びは保つ
    let three = Reason::AllFailed(vec!["a".into(), "b".into(), "c".into()]);
    assert_eq!(three.text_in(Lang::Ja), "3 件すべてできなかった: a / b / c");
    assert_eq!(three.text_in(Lang::En), "all 3 items failed: a / b / c");
}

// ---- #2365 の続き: `tako mod ui` の断り（UiError 一式） ----
//
// 理由（UiReason）・使える値（Allowed）・枠（UiError の「ui.json は書いていない」）・形の問題
// （UiProblem）・書き込みの断り（UpdateError / SaveRefusal）を 1 本で移した（半分だけ移すと
// 1 つの断りの中で日英が混ざる）。どれも `text_in` の (バリアント, 言語) の網羅 match で、
// 落ちたら日英の対を書いたソースの行（`file:line`）を名指しする

use tako_core::claude_mod_ui::{
    Allowed, ButtonField, SaveRefusal, UiError, UiProblem, UiReason, UpdateError,
};

bilingual!(UiReason, UiProblem, Allowed, UpdateError, SaveRefusal);

const MOD_UI_SRC: &str = include_str!("../../tako-core/src/claude_mod_ui.rs");
const MOD_UI_PATH: &str = "crates/tako-core/src/claude_mod_ui.rs";

/// 1 つの断りの見本（ソースは [`MOD_UI_SRC`] で固定）
struct UiCase {
    value: Box<dyn Bilingual>,
    /// `text_in` を持つ `impl` の行（腕はここから下で探す）
    from: &'static str,
    /// 腕の頭の `Self::` の後ろ
    arm: &'static str,
    /// #2365 より前の固定文（見本の値で展開したもの）。単独では出なかった形（「外した」を
    /// 添えてだけ出ていた問題）は `None`（添えた形は [`ui_dropped_old_ja`] で突き合わせる）
    old_ja: Option<&'static str>,
    /// 日英で同じ語をそのまま出す（語彙の語・ボタンの id）
    passthrough: bool,
}

fn ui_reason_index(r: &UiReason) -> usize {
    match r {
        UiReason::IdShape => 0,
        UiReason::LabelEmpty => 1,
        UiReason::LabelControl => 2,
        UiReason::LabelTooWide { .. } => 3,
        UiReason::ShellTooLong { .. } => 4,
        UiReason::ShellControl => 5,
        UiReason::ShellEmpty => 6,
        UiReason::PromptEmpty => 7,
        UiReason::PromptTooLong => 8,
        UiReason::PromptControl => 9,
        UiReason::HotkeyShape => 10,
        UiReason::NotString { .. } => 11,
        UiReason::BadValue { .. } => 12,
        UiReason::NotBool { .. } => 13,
        UiReason::BadListValue { .. } => 14,
        UiReason::ListDuplicate { .. } => 15,
        UiReason::EmptyList { .. } => 16,
        UiReason::MoveToUnreadable => 17,
        UiReason::MoveToRange { .. } => 18,
        UiReason::NeedValue { .. } => 19,
        UiReason::NeedContent { .. } => 20,
        UiReason::NeedId { .. } => 21,
        UiReason::NeedTo { .. } => 22,
        UiReason::SetNeedsKey => 23,
        UiReason::SetKeyUnknown => 24,
        UiReason::PresetNeedsName => 25,
        UiReason::PresetUnknown => 26,
        UiReason::OpUnknown => 27,
        UiReason::AnswersPresetUnknown => 28,
        UiReason::AnswersSetKeyUnknown => 29,
        UiReason::NoSuchButton => 30,
        UiReason::SameAction { .. } => 31,
        UiReason::TooManyButtons => 32,
        UiReason::KindUnknown => 33,
        UiReason::KindNeeded => 34,
        UiReason::SlashNotAllowed => 35,
        UiReason::TakoOpUnknown => 36,
        UiReason::IdTaken => 37,
        UiReason::HotkeyTaken => 38,
        UiReason::Unshaped { .. } => 39,
    }
}
const UI_REASON_VARIANTS: usize = 40;

fn ui_problem_index(p: &UiProblem) -> usize {
    match p {
        UiProblem::SchemaVersion => 0,
        UiProblem::SegmentsEmpty => 1,
        UiProblem::SegmentsDuplicate => 2,
        UiProblem::ItemsEmpty => 3,
        UiProblem::ItemsDuplicate => 4,
        UiProblem::TooManyButtons { .. } => 5,
        UiProblem::DuplicateId { .. } => 6,
        UiProblem::DuplicateHotkey { .. } => 7,
        UiProblem::Field { .. } => 8,
        UiProblem::NotNormalized { .. } => 9,
        UiProblem::NotJson { .. } => 10,
        UiProblem::NotObject => 11,
        UiProblem::UnknownKey { .. } => 12,
        UiProblem::Missing { .. } => 13,
        UiProblem::SectionUnshaped { .. } => 14,
        UiProblem::ButtonsNotArray => 15,
        UiProblem::ButtonUnshaped { .. } => 16,
        UiProblem::SameIdOrHotkey { .. } => 17,
        UiProblem::OverMax { .. } => 18,
        UiProblem::Dropped(_) => 19,
        UiProblem::NotUtf8 => 20,
        UiProblem::ReadIo { .. } => 21,
    }
}
const UI_PROBLEM_VARIANTS: usize = 22;

fn allowed_index(a: &Allowed) -> usize {
    match a {
        Allowed::Word(_) => 0,
        Allowed::Letters => 1,
        Allowed::Digits => 2,
        Allowed::Position => 3,
    }
}

fn update_error_index(e: &UpdateError) -> usize {
    match e {
        UpdateError::Invalid(_) => 0,
        UpdateError::Future { .. } => 1,
        UpdateError::Io(_) => 2,
    }
}

fn save_refusal_index(e: &SaveRefusal) -> usize {
    match e {
        SaveRefusal::Unshaped(_) => 0,
        SaveRefusal::NoDir => 1,
    }
}

/// 理由の見本と #2365 より前の固定文（値は ASCII。英語側の検査で値の日本語を拾わないため）
fn ui_reason_table() -> Vec<(UiReason, &'static str, &'static str)> {
    use UiReason as R;
    vec![
        (R::IdShape, "IdShape", "id は英小文字・数字・`-` の 24 文字まで（先頭は英数字）"),
        (R::LabelEmpty, "LabelEmpty", "label は空にできない（前後の空白も不可）"),
        (R::LabelControl, "LabelControl", "label に改行・制御文字は使えない"),
        (
            R::LabelTooWide { columns: 18 },
            "LabelTooWide",
            "label は 16 桁まで（全角は 2 桁。指定は 18 桁）",
        ),
        (
            R::ShellTooLong { max: 4096 },
            "ShellTooLong",
            "shell のコマンドは 4096 バイトまで",
        ),
        (
            R::ShellControl,
            "ShellControl",
            "shell のコマンドに制御文字は使えない（改行とタブだけ可）",
        ),
        (R::ShellEmpty, "ShellEmpty", "shell のコマンドは空にできない"),
        (R::PromptEmpty, "PromptEmpty", "prompt の文は空にできない"),
        (R::PromptTooLong, "PromptTooLong", "prompt の文は 1000 文字まで"),
        (
            R::PromptControl,
            "PromptControl",
            "prompt の文に制御文字は使えない（改行とタブだけ可）",
        ),
        (R::HotkeyShape, "HotkeyShape", "hotkey は数字 1 字か英小文字 1 字"),
        (
            R::NotString {
                key: "band.segments",
            },
            "NotString",
            "band.segments の値は文字列で渡す",
        ),
        (
            R::BadValue { key: "colors.dim" },
            "BadValue",
            "colors.dim に使えない値",
        ),
        (R::NotBool { key: "band.hidden" }, "NotBool", "band.hidden は真偽"),
        (
            R::BadListValue {
                key: "usage_bar.items",
            },
            "BadListValue",
            "usage_bar.items に使えない値が入っている",
        ),
        (
            R::ListDuplicate {
                key: "band.segments",
            },
            "ListDuplicate",
            "band.segments に同じ値が 2 回ある（並べたい順に 1 回ずつ）",
        ),
        (
            R::EmptyList {
                key: "usage_bar.items",
            },
            "EmptyList",
            "usage_bar.items は 1 つ以上並べる",
        ),
        (R::MoveToUnreadable, "MoveToUnreadable", "移す先の指定が読めない"),
        (R::MoveToRange { len: 4 }, "MoveToRange", "移す先は 1〜4"),
        (
            R::NeedValue { op: "set".into() },
            "NeedValue",
            "set には 値（value） が要る",
        ),
        (
            R::NeedContent {
                op: "button_add".into(),
            },
            "NeedContent",
            "button_add には 中身（value） が要る",
        ),
        (
            R::NeedId {
                op: "button_remove".into(),
            },
            "NeedId",
            "button_remove には ボタンの id（id） が要る",
        ),
        (
            R::NeedTo {
                op: "button_move".into(),
            },
            "NeedTo",
            "button_move には 移す先（to） が要る",
        ),
        (R::SetNeedsKey, "SetNeedsKey", "set にはキー（key）が要る"),
        (R::SetKeyUnknown, "SetKeyUnknown", "set のキーが語彙に無い"),
        (
            R::PresetNeedsName,
            "PresetNeedsName",
            "preset には雛形の名前（value）が要る",
        ),
        (R::PresetUnknown, "PresetUnknown", "雛形の名前が語彙に無い"),
        (R::OpUnknown, "OpUnknown", "op が語彙に無い"),
        (
            R::AnswersPresetUnknown,
            "AnswersPresetUnknown",
            "mod_ui.preset が語彙に無い",
        ),
        (
            R::AnswersSetKeyUnknown,
            "AnswersSetKeyUnknown",
            "mod_ui.set のキーが語彙に無い",
        ),
        (R::NoSuchButton, "NoSuchButton", "その id のボタンは無い"),
        (
            R::SameAction {
                id: "compact".into(),
            },
            "SameAction",
            "同じ動作のボタン（id compact）が既にある。ラベル等を変えるなら button_remove してから足す",
        ),
        (
            R::TooManyButtons,
            "TooManyButtons",
            "ボタンは 8 個まで（どれかを button_remove で外す）",
        ),
        (R::KindUnknown, "KindUnknown", "ボタンの kind が語彙に無い"),
        (
            R::KindNeeded,
            "KindNeeded",
            "ボタンの kind が要る（値が slash / tako の語でないので推せない）",
        ),
        (
            R::SlashNotAllowed,
            "SlashNotAllowed",
            "slash で送れるのは許可リストのコマンドだけ",
        ),
        (R::TakoOpUnknown, "TakoOpUnknown", "tako の操作 id が語彙に無い"),
        (R::IdTaken, "IdTaken", "その id は別のボタンが使っている"),
        (R::HotkeyTaken, "HotkeyTaken", "その hotkey は別のボタンが使っている"),
        (
            R::Unshaped {
                problems: vec![UiProblem::SegmentsEmpty, UiProblem::DuplicateId { index: 2 }],
            },
            "Unshaped",
            "操作の結果が形を満たさない（band.segments が空（隠すなら band.hidden を true にする）; buttons[2].id が前のボタンと重複）",
        ),
    ]
}

/// 形の問題の見本と #2365 より前の固定文
fn ui_problem_table() -> Vec<(UiProblem, &'static str, Option<&'static str>)> {
    use UiProblem as P;
    vec![
        (
            P::SchemaVersion,
            "SchemaVersion",
            Some("schema_version は 1"),
        ),
        (
            P::SegmentsEmpty,
            "SegmentsEmpty",
            Some("band.segments が空（隠すなら band.hidden を true にする）"),
        ),
        (
            P::SegmentsDuplicate,
            "SegmentsDuplicate",
            Some("band.segments に同じ区切りが 2 回ある"),
        ),
        (
            P::ItemsEmpty,
            "ItemsEmpty",
            Some("usage_bar.items が空（消すなら usage_bar.place を off にする）"),
        ),
        (
            P::ItemsDuplicate,
            "ItemsDuplicate",
            Some("usage_bar.items に同じ項目が 2 回ある"),
        ),
        (
            P::TooManyButtons { len: 9 },
            "TooManyButtons",
            Some("buttons が 9 個（8 個まで）"),
        ),
        (
            P::DuplicateId { index: 2 },
            "DuplicateId",
            Some("buttons[2].id が前のボタンと重複"),
        ),
        (
            P::DuplicateHotkey { index: 3 },
            "DuplicateHotkey",
            Some("buttons[3].hotkey が前のボタンと重複"),
        ),
        (
            P::Field {
                index: 1,
                field: ButtonField::Label,
                why: UiReason::LabelControl,
            },
            "Field",
            Some("buttons[1].label: label に改行・制御文字は使えない"),
        ),
        (
            P::NotNormalized {
                index: 0,
                field: ButtonField::Command,
            },
            "NotNormalized",
            Some("buttons[0].action.command: 前後の空白・改行を落とした形で書く"),
        ),
        (
            P::NotJson { line: 3, column: 7 },
            "NotJson",
            Some("JSON として読めない（3 行 7 桁）"),
        ),
        (
            P::NotObject,
            "NotObject",
            Some("最上位が JSON のオブジェクトではない"),
        ),
        (
            P::UnknownKey {
                key: "extra".into(),
            },
            "UnknownKey",
            Some("知らないキー `extra`"),
        ),
        (
            P::Missing { key: "buttons" },
            "Missing",
            Some("buttons が無い"),
        ),
        (
            P::SectionUnshaped { key: "chat" },
            "SectionUnshaped",
            Some("chat が語彙・形に合わない"),
        ),
        (
            P::ButtonsNotArray,
            "ButtonsNotArray",
            Some("buttons が配列ではない"),
        ),
        (P::ButtonUnshaped { index: 4 }, "ButtonUnshaped", None),
        (P::SameIdOrHotkey { index: 5 }, "SameIdOrHotkey", None),
        (P::OverMax { index: 8 }, "OverMax", None),
        (
            P::Dropped(Box::new(P::ButtonUnshaped { index: 4 })),
            "Dropped",
            Some("buttons[4] が語彙・形に合わない（外した）"),
        ),
        (P::NotUtf8, "NotUtf8", Some("UTF-8 として読めない")),
        (
            P::ReadIo {
                kind: "permission denied".into(),
            },
            "ReadIo",
            Some("読み取りに失敗（permission denied）"),
        ),
    ]
}

/// 「外した」を添えてだけ出ていた問題の、#2365 より前の固定文（`lenient_buttons` が組んでいた形）
fn ui_dropped_old_ja() -> Vec<(UiProblem, &'static str)> {
    use UiProblem as P;
    vec![
        (
            P::ButtonUnshaped { index: 4 },
            "buttons[4] が語彙・形に合わない（外した）",
        ),
        (
            P::SameIdOrHotkey { index: 5 },
            "buttons[5] の id か hotkey が前のボタンと重複（外した）",
        ),
        (
            P::OverMax { index: 8 },
            "buttons[8] は 8 個を超えた（外した）",
        ),
        (
            P::Field {
                index: 0,
                field: ButtonField::Hotkey,
                why: UiReason::HotkeyShape,
            },
            "buttons[0].hotkey: hotkey は数字 1 字か英小文字 1 字（外した）",
        ),
        (
            P::NotNormalized {
                index: 2,
                field: ButtonField::Text,
            },
            "buttons[2].action.text: 前後の空白・改行を落とした形で書く（外した）",
        ),
    ]
}

fn ui_allowed_table() -> Vec<(Allowed, &'static str, &'static str)> {
    vec![
        (Allowed::Word("compact".into()), "Word", "compact"),
        (Allowed::Letters, "Letters", "a〜z"),
        (Allowed::Digits, "Digits", "0〜9"),
        (Allowed::Position, "Position", "1〜8 の番号"),
    ]
}

fn ui_update_table() -> Vec<(UpdateError, &'static str, &'static str)> {
    vec![
        (
            UpdateError::Invalid(UiError {
                what: UiReason::OpUnknown,
                allowed: Vec::new(),
            }),
            "Invalid",
            "op が語彙に無い（ui.json は書いていない）",
        ),
        (
            UpdateError::Future { version: 2 },
            "Future",
            "ui.json は新しい tako が書いた形（schema_version 2）なので、この tako では書き換えない（tako を更新する）",
        ),
        (
            UpdateError::Io("disk full".into()),
            "Io",
            "ui.json を書けない: disk full",
        ),
    ]
}

fn ui_save_table() -> Vec<(SaveRefusal, &'static str, &'static str)> {
    vec![
        (
            SaveRefusal::Unshaped(vec![UiProblem::ItemsEmpty, UiProblem::SchemaVersion]),
            "Unshaped",
            "形を満たさない値は書かない（usage_bar.items が空（消すなら usage_bar.place を off にする）; schema_version は 1）",
        ),
        (SaveRefusal::NoDir, "NoDir", "ui.json の置き場が決まらない"),
    ]
}

/// 全型の見本（理由・問題・使える値・書き込みの断り）
fn ui_cases() -> Vec<UiCase> {
    fn case(
        value: impl Bilingual + 'static,
        from: &'static str,
        arm: &'static str,
        old_ja: Option<&'static str>,
    ) -> UiCase {
        UiCase {
            value: Box::new(value),
            from,
            arm,
            old_ja,
            passthrough: false,
        }
    }
    let mut out = Vec::new();
    for (r, arm, old) in ui_reason_table() {
        out.push(case(r, "impl UiReason {", arm, Some(old)));
    }
    for (p, arm, old) in ui_problem_table() {
        out.push(case(p, "impl UiProblem {", arm, old));
    }
    for (a, arm, old) in ui_allowed_table() {
        let word = matches!(a, Allowed::Word(_));
        let mut c = case(a, "impl Allowed {", arm, Some(old));
        c.passthrough = word;
        out.push(c);
    }
    for (e, arm, old) in ui_update_table() {
        out.push(case(e, "impl UpdateError {", arm, Some(old)));
    }
    for (e, arm, old) in ui_save_table() {
        out.push(case(e, "impl SaveRefusal {", arm, Some(old)));
    }
    out
}

/// 落ちたときに添える「日英の対を書いた行」
fn ui_where(from: &str, arm: &str, lang: Lang) -> String {
    match arm_line(MOD_UI_SRC, from, arm, lang) {
        Some(line) => format!("{MOD_UI_PATH}:{line}"),
        None => format!("{MOD_UI_PATH}（{arm} の腕が見つからない）"),
    }
}

/// 枠（`UiError::text_in` の `(使える値が空か, 言語)` の腕）の行
fn ui_frame_where(with_allowed: bool, lang: Lang) -> String {
    let token = match lang {
        Lang::Ja => "Ja",
        Lang::En => "En",
    };
    let head = format!("({}, {token})", !with_allowed);
    let lines: Vec<&str> = MOD_UI_SRC.lines().collect();
    let found = lines
        .iter()
        .position(|l| l.contains("impl UiError {"))
        .and_then(|start| {
            (start..lines.len()).find(|&i| lines[i].trim_start().starts_with(head.as_str()))
        });
    match found {
        Some(i) => format!("{MOD_UI_PATH}:{}", i + 1),
        None => format!("{MOD_UI_PATH}（枠の {head} の腕が見つからない）"),
    }
}

/// 使える値のうち言語ごとに書く範囲（`a〜z` / `1〜8 の番号` 等）の腕の行（語は日英で同じなので除く）
fn ui_allowed_where(allowed: &[Allowed], lang: Lang) -> String {
    let lines: Vec<String> = allowed
        .iter()
        .filter(|a| !matches!(a, Allowed::Word(_)))
        .map(|a| ui_where("impl Allowed {", variant_name(&format!("{a:?}")), lang))
        .collect();
    if lines.is_empty() {
        "-".to_string()
    } else {
        lines.join(", ")
    }
}

#[test]
fn mod_ui_の断りの見本は全バリアントを1つずつ持つ() {
    let reasons: Vec<UiReason> = ui_reason_table().into_iter().map(|(r, ..)| r).collect();
    covers_all(&reasons, ui_reason_index, UI_REASON_VARIANTS);
    let problems: Vec<UiProblem> = ui_problem_table().into_iter().map(|(p, ..)| p).collect();
    covers_all(&problems, ui_problem_index, UI_PROBLEM_VARIANTS);
    let allowed: Vec<Allowed> = ui_allowed_table().into_iter().map(|(a, ..)| a).collect();
    covers_all(&allowed, allowed_index, 4);
    let update: Vec<UpdateError> = ui_update_table().into_iter().map(|(e, ..)| e).collect();
    covers_all(&update, update_error_index, 3);
    let save: Vec<SaveRefusal> = ui_save_table().into_iter().map(|(e, ..)| e).collect();
    covers_all(&save, save_refusal_index, 2);
}

#[test]
fn mod_ui_の断りが日英を持ち英語に日本語が混ざらない() {
    for c in ui_cases() {
        let debug = format!("{:?}", c.value);
        let (ja, en) = (c.value.text(Lang::Ja), c.value.text(Lang::En));
        let at = |lang| ui_where(c.from, c.arm, lang);
        assert!(
            !ja.trim().is_empty(),
            "{debug} の日本語が空（{}）",
            at(Lang::Ja)
        );
        assert!(
            !en.trim().is_empty(),
            "{debug} の英語が空（{}）",
            at(Lang::En)
        );
        if let Some(ch) = has_japanese(&en) {
            panic!(
                "{debug} の英語に日本語（{ch}）が混ざる: {en}（{}）",
                at(Lang::En)
            );
        }
        if c.passthrough {
            assert_eq!(ja, en, "{debug} は語をそのまま出す（{}）", at(Lang::En));
        } else {
            assert_ne!(ja, en, "{debug} の英語が日本語と同じ文（{}）", at(Lang::En));
        }
    }
}

#[test]
fn mod_ui_の断りの日本語は2365より前の固定文とバイト一致() {
    for c in ui_cases() {
        if let Some(old) = c.old_ja {
            assert_eq!(
                c.value.text(Lang::Ja),
                old,
                "{:?}（{}）",
                c.value,
                ui_where(c.from, c.arm, Lang::Ja)
            );
        }
    }
    for (p, old) in ui_dropped_old_ja() {
        let dropped = UiProblem::Dropped(Box::new(p.clone()));
        assert_eq!(
            dropped.text_in(Lang::Ja),
            old,
            "{p:?}（{}）",
            ui_where("impl UiProblem {", "Dropped", Lang::Ja)
        );
        assert!(has_japanese(&dropped.text_in(Lang::En)).is_none(), "{p:?}");
    }
}

/// 番犬自身の検査: 全見本の腕の行と枠の行を日英とも引ける（引けないと名指しが空振りする）
#[test]
fn mod_ui_の断りの腕の行を日英とも引ける() {
    for c in ui_cases() {
        for lang in [Lang::Ja, Lang::En] {
            assert!(
                arm_line(MOD_UI_SRC, c.from, c.arm, lang).is_some(),
                "{:?} / {lang:?}: {MOD_UI_PATH} の {} 以降に Self::{} の腕が無い",
                c.value,
                c.from,
                c.arm
            );
        }
    }
    for with_allowed in [false, true] {
        for lang in [Lang::Ja, Lang::En] {
            let at = ui_frame_where(with_allowed, lang);
            assert!(!at.contains("見つからない"), "{at}");
        }
    }
}

/// 枠（「ui.json は書いていない」「使える値:」）と使える値の範囲（`a〜z` / `1〜8 の番号`）も
/// 理由と同じ言語でそろう。日本語は #2365 より前の `message()` とバイト一致
#[test]
fn mod_ui_の断りの枠と使える値は理由と同じ言語でそろう() {
    let plain = UiError {
        what: UiReason::LabelTooWide { columns: 18 },
        allowed: Vec::new(),
    };
    let hotkey = UiError {
        what: UiReason::HotkeyShape,
        allowed: vec![Allowed::Letters, Allowed::Digits],
    };
    let move_to = UiError {
        what: UiReason::MoveToUnreadable,
        allowed: vec![
            Allowed::Position,
            Allowed::Word("first".into()),
            Allowed::Word("last".into()),
            Allowed::Word("left".into()),
            Allowed::Word("right".into()),
        ],
    };
    for (e, old) in [
        (
            &plain,
            "label は 16 桁まで（全角は 2 桁。指定は 18 桁）（ui.json は書いていない）",
        ),
        (
            &hotkey,
            "hotkey は数字 1 字か英小文字 1 字。使える値: a〜z / 0〜9（ui.json は書いていない）",
        ),
        (
            &move_to,
            "移す先の指定が読めない。使える値: 1〜8 の番号 / first / last / left / right（ui.json は書いていない）",
        ),
    ] {
        let with_allowed = !e.allowed.is_empty();
        assert_eq!(
            e.text_in(Lang::Ja),
            old,
            "{e:?}（{}）",
            ui_frame_where(with_allowed, Lang::Ja)
        );
        let en = e.text_in(Lang::En);
        if let Some(ch) = has_japanese(&en) {
            panic!(
                "{e:?} の英語に日本語（{ch}）が混ざる: {en}（枠 {} / 理由 {} / 使える値 {}）",
                ui_frame_where(with_allowed, Lang::En),
                ui_where(
                    "impl UiReason {",
                    variant_name(&format!("{:?}", e.what)),
                    Lang::En
                ),
                ui_allowed_where(&e.allowed, Lang::En)
            );
        }
        assert!(en.ends_with("(ui.json was not written)"), "{en}");
        assert_eq!(en.contains("Allowed values: "), with_allowed, "{en}");
    }
    assert_eq!(
        hotkey.text_in(Lang::En),
        "hotkey is one digit or one lowercase letter. Allowed values: a-z / 0-9 (ui.json was not written)"
    );
}

/// 一時の ui.json（テストの data dir = #944 の隔離先の中）
fn ui_scratch(name: &str) -> std::path::PathBuf {
    let dir = tako_core::paths::data_dir()
        .expect("テストの data dir")
        .join(format!(
            "issue2365-ui-{name}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default()
        ));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(tako_core::claude_mod_ui::FILENAME)
}

/// 実経路: CLI `tako mod ui` / MCP `tako_mod` の action=ui が通る `claude_mod_ui::run` の断りは、
/// 1 つの応答の中で日英が混ざらない（英語表示に日本語が 1 字も無い・日本語表示は #2365 より前と
/// バイト一致）。MCP は前置き（`DispatchError` の表示）つきで返るので、それも同じ言語でそろう
#[test]
fn mod_ui_の実経路の断りは1つの応答に日英が混ざらない() {
    use serde_json::json;
    use tako_core::claude_mod_ui::{SetKey, ThemeColor, UiRequest, Vocab};
    let path = ui_scratch("lang");
    let req = |v: serde_json::Value| -> UiRequest { serde_json::from_value(v).unwrap() };
    // 9 個目を断らせるために 8 個まで足しておく（既定の compact + 7 個）
    for v in [
        "clear",
        "context",
        "cost",
        "model",
        "effort",
        "tako",
        "split-right",
    ] {
        tako_control::claude_mod_ui::run(&path, &req(json!({"op": "button_add", "value": v})))
            .unwrap();
    }
    let before = std::fs::read(&path).unwrap();
    let ids = "compact / clear / context / cost / model / effort / tako / split-right";
    let colors = ThemeColor::words().join(" / ");
    let keys = SetKey::words().join(" / ");
    let cases: Vec<(serde_json::Value, String)> = vec![
        (
            json!({"op": "button_add", "kind": "javascript", "value": "alert(1)"}),
            "ボタンの kind が語彙に無い。使える値: slash / tako / shell / prompt（ui.json は書いていない）".into(),
        ),
        (
            json!({"op": "button_remove", "id": "nope"}),
            format!("その id のボタンは無い。使える値: {ids}（ui.json は書いていない）"),
        ),
        (
            json!({"op": "button_move", "id": "compact", "to": "middle"}),
            "移す先の指定が読めない。使える値: 1〜8 の番号 / first / last / left / right（ui.json は書いていない）".into(),
        ),
        (
            json!({"op": "button_add", "value": "split-down"}),
            format!("ボタンは 8 個まで（どれかを button_remove で外す）。使える値: {ids}（ui.json は書いていない）"),
        ),
        (
            json!({"op": "set", "key": "colors.dim", "value": "#ff0000"}),
            format!("colors.dim に使えない値。使える値: {colors}（ui.json は書いていない）"),
        ),
        (
            json!({"op": "set", "key": "band.color", "value": "red"}),
            format!("set のキーが語彙に無い。使える値: {keys}（ui.json は書いていない）"),
        ),
        (
            json!({"op": "button_remove"}),
            "button_remove には ボタンの id（id） が要る（ui.json は書いていない）".into(),
        ),
        (
            json!({"op": "set", "key": "band.segments", "value": "pane,pane"}),
            "band.segments に同じ値が 2 回ある（並べたい順に 1 回ずつ）（ui.json は書いていない）"
                .into(),
        ),
    ];
    for (args, old_ja) in &cases {
        let err = tako_control::claude_mod_ui::run(&path, &req(args.clone())).unwrap_err();
        // 名指しは理由・枠・使える値の範囲の腕のすべて（どこに混ざっても行が出る）
        let at = |lang| match &err {
            tako_control::claude_mod_ui::RunError::Invalid(e) => format!(
                "理由 {} / 枠 {} / 使える値 {}",
                ui_where(
                    "impl UiReason {",
                    variant_name(&format!("{:?}", e.what)),
                    lang,
                ),
                ui_frame_where(!e.allowed.is_empty(), lang),
                ui_allowed_where(&e.allowed, lang)
            ),
            other => format!("{other:?}"),
        };
        assert_eq!(&err.text_in(Lang::Ja), old_ja, "{args}（{}）", at(Lang::Ja));
        for lang in [Lang::Ja, Lang::En] {
            // MCP の応答（前置き + 理由の文）
            let shown = E::InvalidParams(err.text_in(lang)).text_in(lang);
            if lang == Lang::En {
                if let Some(ch) = has_japanese(&shown) {
                    panic!(
                        "{args} の英語の応答に日本語（{ch}）が混ざる: {shown}（{}）",
                        at(Lang::En)
                    );
                }
            } else {
                assert!(shown.ends_with(old_ja.as_str()), "{shown}");
            }
        }
    }
    assert_eq!(
        std::fs::read(&path).unwrap(),
        before,
        "断った操作は書かない"
    );
    // 新しい tako が書いた形（書き換えの断り）も同じ
    let mut future: serde_json::Value = serde_json::from_slice(&before).unwrap();
    future["schema_version"] = json!(2);
    std::fs::write(&path, future.to_string()).unwrap();
    let err = tako_control::claude_mod_ui::run(
        &path,
        &req(json!({"op": "set", "key": "usage_bar.place", "value": "off"})),
    )
    .unwrap_err();
    assert_eq!(
        err.text_in(Lang::Ja),
        "ui.json は新しい tako が書いた形（schema_version 2）なので、この tako では書き換えない（tako を更新する）"
    );
    assert!(
        has_japanese(&err.text_in(Lang::En)).is_none(),
        "{}（{}）",
        err.text_in(Lang::En),
        ui_where("impl UpdateError {", "Future", Lang::En)
    );
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

// ---- #2365 の続き: `tako mod ui` の成功の応答の枠・CLI の表示・引数の読み方・置き場・排他の断り ----
//
// 断り（UiError 一式）を移した後に残っていた枠（`applies_to` / `note` / `choices` の説明と `hotkey`）・
// CLI の人向けの表示（`print_mod_ui`）・置き場の断り（`UiText`）・語彙の説明（各型の `describe_in`）・
// 引数の読み方の断り（`CliRequestError`）・排他の断り（`config_io::LockError`）。どれも (バリアント, 言語)
// の網羅 match で、落ちたら日英の対を書いたソースの行（`file:line`）を名指しする

use tako_control::claude_mod_ui::CliRequestError;
use tako_control::config_io::LockError;
use tako_core::claude_mod_ui::{ButtonKind, Preset, SlashCommand, TakoOp, UiText};

const MOD_UI_CONTROL_SRC: &str = include_str!("../src/claude_mod_ui.rs");
const MOD_UI_CONTROL_PATH: &str = "crates/tako-control/src/claude_mod_ui.rs";
const CONFIG_IO_SRC: &str = include_str!("../src/config_io.rs");
const CONFIG_IO_PATH: &str = "crates/tako-control/src/config_io.rs";

/// 1 つの文の見本（日英の文・#2365 より前の日本語・日英の対を書いた行）
struct FrameCase {
    debug: String,
    ja: String,
    en: String,
    old_ja: String,
    at: Box<dyn Fn(Lang) -> String>,
}

fn frame_case(
    debug: String,
    text: impl Fn(Lang) -> String,
    (src, path, from): (&'static str, &'static str, &'static str),
    arm: String,
    old_ja: String,
) -> FrameCase {
    FrameCase {
        debug,
        ja: text(Lang::Ja),
        en: text(Lang::En),
        old_ja,
        at: Box::new(move |lang| match arm_line(src, from, &arm, lang) {
            Some(line) => format!("{path}:{line}"),
            None => format!("{path}（{arm} の腕が見つからない）"),
        }),
    }
}

fn ui_text_index(t: &UiText) -> usize {
    match t {
        UiText::AppliesTo => 0,
        UiText::FutureNote { .. } => 1,
        UiText::HotkeyRule => 2,
        UiText::NoDataDir => 3,
        UiText::Heading { .. } => 4,
        UiText::StateAbsent => 5,
        UiText::StateRepaired { .. } => 6,
        UiText::StateFuture => 7,
        UiText::StateReadError => 8,
        UiText::Changed { .. } => 9,
        UiText::Unchanged { .. } => 10,
        UiText::Allowed { .. } => 11,
        UiText::ButtonsHeading { .. } => 12,
        UiText::ButtonActionsHeading => 13,
        UiText::ShellPromptLine => 14,
        UiText::ExamplesHeading => 15,
    }
}
const UI_TEXT_VARIANTS: usize = 16;

fn cli_request_index(e: CliRequestError) -> usize {
    match e {
        CliRequestError::Usage => 0,
        CliRequestError::ButtonNeedsVerb => 1,
        CliRequestError::FlagsOnlyForAdd => 2,
        CliRequestError::SetNeedsKeyValue => 3,
        CliRequestError::AddNeedsValue => 4,
        CliRequestError::AddTooManyWords => 5,
        CliRequestError::RemoveNeedsId => 6,
        CliRequestError::MoveNeedsIdAndTo => 7,
        CliRequestError::PresetNeedsName => 8,
    }
}
const CLI_REQUEST_VARIANTS: usize = 9;

fn lock_index(e: &LockError) -> usize {
    match e {
        LockError::CreateDir(_) => 0,
        LockError::Open { .. } => 1,
        LockError::Acquire { .. } => 2,
    }
}
const LOCK_VARIANTS: usize = 3;

/// 枠の文の見本と #2365 より前の固定文（`Allowed` は並べる種類かどうかで 2 つ見る）
fn ui_text_table() -> Vec<(UiText, &'static str, &'static str)> {
    let path = || "/tmp/ui.json".to_string();
    vec![
        (
            UiText::AppliesTo,
            "AppliesTo",
            "tako のペインの claude へは次の報告（最大 15 秒）で届く（ui.json は tako の data dir にあり、Claude Code の設定 dir へは書かない）",
        ),
        (
            UiText::FutureNote { version: 99 },
            "FutureNote",
            "新しい tako が書いた形（schema_version 99）。読める範囲で使い、書き換えない",
        ),
        (
            UiText::HotkeyRule,
            "HotkeyRule",
            "数字 1 字か英小文字 1 字（重複不可。省くと空いている英字を選ぶ）",
        ),
        (
            UiText::NoDataDir,
            "NoDataDir",
            "データディレクトリが決まらない（HOME が無い）",
        ),
        (
            UiText::Heading { path: path() },
            "Heading",
            "Claude Code の画面の UI（tako mod）: /tmp/ui.json",
        ),
        (
            UiText::StateAbsent,
            "StateAbsent",
            "（ファイルは無い = 既定で動いている）",
        ),
        (
            UiText::StateRepaired {
                quarantine: "/tmp/ui.json.unreadable.bak".into(),
            },
            "StateRepaired",
            "（読めない部分を既定で動かした。元は /tmp/ui.json.unreadable.bak に残した）",
        ),
        (
            UiText::StateFuture,
            "StateFuture",
            "（新しい tako が書いた形。読める範囲で使い、書き換えない）",
        ),
        (
            UiText::StateReadError,
            "StateReadError",
            "（読めないので既定で動いている）",
        ),
        (
            UiText::Changed { path: path() },
            "Changed",
            "変えた: /tmp/ui.json",
        ),
        (
            UiText::Unchanged { path: path() },
            "Unchanged",
            "変わらない（もうその値）: /tmp/ui.json",
        ),
        (
            UiText::Allowed {
                values: "a / b".into(),
                list: true,
            },
            "Allowed",
            "（a / b から並べる）",
        ),
        (
            UiText::Allowed {
                values: "a / b".into(),
                list: false,
            },
            "Allowed",
            "（a / b）",
        ),
        (
            UiText::ButtonsHeading { count: 2, max: 8 },
            "ButtonsHeading",
            "ボタン（2 / 8 個）:",
        ),
        (
            UiText::ButtonActionsHeading,
            "ButtonActionsHeading",
            "ボタンに使える動作:",
        ),
        (
            UiText::ShellPromptLine,
            "ShellPromptLine",
            "shell  \"<コマンド>\"（新しいペインで実行）・prompt \"<文>\"（入力欄へ入れるだけ）",
        ),
        (UiText::ExamplesHeading, "ExamplesHeading", "例:"),
    ]
}

/// 語彙の説明の #2365 より前の固定文（`describe()` の日本語。並びは各型の `ALL`）
const SLASH_OLD_JA: [&str; 7] = [
    "会話を要約して ctx を空ける",
    "会話を消して新しく始める",
    "ctx の使い方を見る",
    "このセッションの費用を見る",
    "モデルを選び直す",
    "effort を選び直す",
    "tako のサイドバーを開く",
];
const TAKO_OP_OLD_JA: [&str; 9] = [
    "右に新しいペインを開く",
    "下に新しいペインを開く",
    "会話を保ったまま claude を起動し直す",
    "引き継ぎを書かせてセッションを交代する",
    "使用制限が解けたら自動で続ける（on）",
    "使用制限の自動復帰を止める（off）",
    "このペインを裏へ回す",
    "このペインを閉じる",
    "このペインのフォルダを開く",
];
const BUTTON_KIND_OLD_JA: [&str; 4] = [
    "Claude Code の組み込みコマンドを送る（/compact 等。許可リストだけ）",
    "tako の操作を呼ぶ（ペインの右クリックと同じ操作）",
    "書いたコマンドを新しい tako のペインで実行する（4096 バイトまで）",
    "入力欄へ文を入れる（送らない。1000 文字まで）",
];
const PRESET_OLD_JA: [&str; 3] = [
    "既定（ボタンは compact だけ）",
    "おすすめ（ボタン: compact / context / split right / handoff）",
    "最小（帯はペイン名・要注意・ボタンだけ、バーは ctx だけ、チャットの装飾なし）",
];
const SET_KEY_OLD_JA: [&str; 12] = [
    "帯（プロンプトの上の 1 行）を隠す",
    "帯に並べる区切りと順番",
    "使用制限・ctx のバーの置き場（prompt_hint = 入力欄の下の行の末尾）",
    "バーに出す項目と順番",
    "コマンドカードを誰が描くか",
    "チャット風の描画を誰が描くか",
    "発言の吹き出し",
    "コードブロックの下のコピーボタン",
    "ツール呼び出しの要約",
    "強調の色（テーマのキー）",
    "警告の色（テーマのキー）",
    "控えめな文字の色（テーマのキー）",
];

/// 引数の読み方の断りの #2365 より前の固定文（語彙の語の並びは今の語彙から組む）
fn cli_request_old_ja(e: CliRequestError) -> String {
    use tako_core::claude_mod_ui::{SetKey, Vocab};
    let usage = "使い方: tako mod ui [set <キー> <値> | button add [<kind>] <中身> | button remove <id> | button move <id> <先> | preset <名前> | reset]";
    match e {
        CliRequestError::Usage => usage.into(),
        CliRequestError::ButtonNeedsVerb => {
            format!("button の後ろに add / remove / move を付ける。{usage}")
        }
        CliRequestError::FlagsOnlyForAdd => {
            "--label / --hotkey / --id は button add のときだけ使う".into()
        }
        CliRequestError::SetNeedsKeyValue => format!(
            "set にはキーと値が要る（tako mod ui set <キー> <値>）。キー: {}",
            SetKey::words().join(" / ")
        ),
        CliRequestError::AddNeedsValue => format!(
            "button add には中身が要る（例: tako mod ui button add compact）。kind: {}",
            ButtonKind::words().join(" / ")
        ),
        CliRequestError::AddTooManyWords => {
            "コマンド・文は 1 つの引数で渡す（例: tako mod ui button add shell \"npm test\"）"
                .into()
        }
        CliRequestError::RemoveNeedsId => {
            "button remove には id を 1 つ付ける（id は tako mod ui の一覧）".into()
        }
        CliRequestError::MoveNeedsIdAndTo => {
            "button move には id と先を付ける（先: 1〜8 / first / last / left / right）".into()
        }
        CliRequestError::PresetNeedsName => format!(
            "preset には名前を 1 つ付ける: {}",
            Preset::words().join(" / ")
        ),
    }
}

const CLI_REQUEST_ERRORS: [CliRequestError; CLI_REQUEST_VARIANTS] = [
    CliRequestError::Usage,
    CliRequestError::ButtonNeedsVerb,
    CliRequestError::FlagsOnlyForAdd,
    CliRequestError::SetNeedsKeyValue,
    CliRequestError::AddNeedsValue,
    CliRequestError::AddTooManyWords,
    CliRequestError::RemoveNeedsId,
    CliRequestError::MoveNeedsIdAndTo,
    CliRequestError::PresetNeedsName,
];

fn lock_table() -> Vec<(LockError, &'static str)> {
    vec![
        (
            LockError::CreateDir("Permission denied (os error 13)".into()),
            "ディレクトリの作成に失敗: Permission denied (os error 13)",
        ),
        (
            LockError::Open {
                path: "/tmp/ui.json.lock".into(),
                error: "Is a directory (os error 21)".into(),
            },
            "ロックファイルを開けない (/tmp/ui.json.lock): Is a directory (os error 21)",
        ),
        (
            LockError::Acquire {
                path: "/tmp/ui.json.lock".into(),
                error: "Resource busy".into(),
            },
            "ロックの取得に失敗 (/tmp/ui.json.lock): Resource busy",
        ),
    ]
}

/// 語彙の説明の見本（型ごとに `ALL` を回す）
fn describe_cases<T, const N: usize>(
    all: &[T],
    old: [&'static str; N],
    from: &'static str,
    text: fn(T, Lang) -> &'static str,
) -> Vec<FrameCase>
where
    T: Copy + std::fmt::Debug + 'static,
{
    assert_eq!(all.len(), N, "{from} の語彙の数と旧文の表の数が違う");
    all.iter()
        .zip(old)
        .map(|(v, old)| {
            let v = *v;
            frame_case(
                format!("{v:?}.describe_in"),
                move |lang| text(v, lang).to_string(),
                (MOD_UI_SRC, MOD_UI_PATH, from),
                variant_name(&format!("{v:?}")).to_string(),
                old.to_string(),
            )
        })
        .collect()
}

/// 全部の見本（枠の文・語彙の説明 5 型・引数の読み方の断り・排他の断り）
fn frame_cases() -> Vec<FrameCase> {
    use tako_core::claude_mod_ui::{SetKey, Vocab};
    let mut out = Vec::new();
    for (t, arm, old) in ui_text_table() {
        let debug = format!("{t:?}");
        out.push(frame_case(
            debug,
            move |lang| t.text_in(lang),
            (MOD_UI_SRC, MOD_UI_PATH, "impl UiText {"),
            arm.to_string(),
            old.to_string(),
        ));
    }
    out.extend(describe_cases(
        SlashCommand::ALL,
        SLASH_OLD_JA,
        "impl SlashCommand {",
        SlashCommand::describe_in,
    ));
    out.extend(describe_cases(
        TakoOp::ALL,
        TAKO_OP_OLD_JA,
        "impl TakoOp {",
        TakoOp::describe_in,
    ));
    out.extend(describe_cases(
        ButtonKind::ALL,
        BUTTON_KIND_OLD_JA,
        "impl ButtonKind {",
        ButtonKind::describe_in,
    ));
    out.extend(describe_cases(
        Preset::ALL,
        PRESET_OLD_JA,
        "impl Preset {",
        Preset::describe_in,
    ));
    out.extend(describe_cases(
        SetKey::ALL,
        SET_KEY_OLD_JA,
        "impl SetKey {",
        SetKey::describe_in,
    ));
    for e in CLI_REQUEST_ERRORS {
        out.push(frame_case(
            format!("{e:?}"),
            move |lang| e.text_in(lang),
            (
                MOD_UI_CONTROL_SRC,
                MOD_UI_CONTROL_PATH,
                "impl CliRequestError {",
            ),
            variant_name(&format!("{e:?}")).to_string(),
            cli_request_old_ja(e),
        ));
    }
    for (e, old) in lock_table() {
        let arm = variant_name(&format!("{e:?}")).to_string();
        out.push(frame_case(
            format!("{e:?}"),
            move |lang| e.text_in(lang),
            (CONFIG_IO_SRC, CONFIG_IO_PATH, "impl LockError {"),
            arm,
            old.to_string(),
        ));
    }
    out
}

#[test]
fn mod_ui_の枠と表示と引数と排他の見本は全バリアントを持つ() {
    let texts: Vec<usize> = ui_text_table()
        .iter()
        .map(|(t, _, _)| ui_text_index(t))
        .collect();
    let missing: Vec<usize> = (0..UI_TEXT_VARIANTS)
        .filter(|i| !texts.contains(i))
        .collect();
    assert!(
        missing.is_empty(),
        "UiText の見本に無い通し番号: {missing:?}"
    );
    covers_all(
        &CLI_REQUEST_ERRORS,
        |e| cli_request_index(*e),
        CLI_REQUEST_VARIANTS,
    );
    let locks: Vec<LockError> = lock_table().into_iter().map(|(e, _)| e).collect();
    covers_all(&locks, lock_index, LOCK_VARIANTS);
}

/// 落ちたものを全部並べる（1 件目で止めると、ほかの書き忘れが次の実行まで見えない）
fn report_all(failures: Vec<String>) {
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

#[test]
fn mod_ui_の枠と表示と引数と排他が日英を持ち英語に日本語が混ざらない() {
    let mut failures = Vec::new();
    for c in frame_cases() {
        if c.ja.trim().is_empty() || c.en.trim().is_empty() {
            failures.push(format!("{} の文が空（{}）", c.debug, (c.at)(Lang::En)));
        }
        if let Some(ch) = has_japanese(&c.en) {
            failures.push(format!(
                "{} の英語に日本語（{ch}）が混ざる: {}（{}）",
                c.debug,
                c.en,
                (c.at)(Lang::En)
            ));
        } else if c.ja == c.en {
            failures.push(format!(
                "{} の英語が日本語と同じ文（{}）",
                c.debug,
                (c.at)(Lang::En)
            ));
        }
    }
    report_all(failures);
}

#[test]
fn mod_ui_の枠と表示と引数と排他の日本語は2365より前の固定文とバイト一致() {
    let mut failures = Vec::new();
    for c in frame_cases() {
        if c.ja != c.old_ja {
            failures.push(format!(
                "{} の日本語が #2365 より前と違う（{}）\n  want: {}\n  got:  {}",
                c.debug,
                (c.at)(Lang::Ja),
                c.old_ja,
                c.ja
            ));
        }
    }
    report_all(failures);
}

/// 番犬自身の検査: 全見本の腕の行を日英とも引ける（引けないと名指しが空振りする）
#[test]
fn mod_ui_の枠と表示と引数と排他の腕の行を日英とも引ける() {
    for c in frame_cases() {
        for lang in [Lang::Ja, Lang::En] {
            let at = (c.at)(lang);
            assert!(
                !at.contains("腕が見つからない"),
                "{} / {lang:?}: {at}",
                c.debug
            );
        }
    }
}

/// 1 つの応答（`choices` 全体・排他の断りを包んだ `RunError`）の中で言語がそろう。
/// 日本語の `choices` は説明の文が #2365 より前と同じ（説明の文以外 = 語彙の語・数は言語で変わらない）
#[test]
fn mod_ui_の選べる値と排他の断りは1つの応答の中で同じ言語にそろう() {
    use tako_core::claude_mod_ui::choices_in;
    fn strings(v: &serde_json::Value, out: &mut Vec<String>) {
        match v {
            serde_json::Value::String(s) => out.push(s.clone()),
            serde_json::Value::Array(a) => a.iter().for_each(|x| strings(x, out)),
            serde_json::Value::Object(m) => m.values().for_each(|x| strings(x, out)),
            _ => {}
        }
    }
    let mut en = Vec::new();
    strings(&choices_in(Lang::En), &mut en);
    let mixed: Vec<&String> = en.iter().filter(|s| has_japanese(s).is_some()).collect();
    assert!(
        mixed.is_empty(),
        "英語の choices に日本語が混ざる: {mixed:?}"
    );
    let ja = choices_in(Lang::Ja);
    assert_eq!(
        ja["button"]["hotkey"],
        "数字 1 字か英小文字 1 字（重複不可。省くと空いている英字を選ぶ）"
    );
    assert_eq!(ja["presets"][2]["about"], PRESET_OLD_JA[2]);
    // 説明の文を外せば日英で同じ形（語彙の語・数・並び）
    fn without_text(v: &serde_json::Value) -> serde_json::Value {
        match v {
            serde_json::Value::Object(m) => serde_json::Value::Object(
                m.iter()
                    .filter(|(k, _)| k.as_str() != "about" && k.as_str() != "hotkey")
                    .map(|(k, x)| (k.clone(), without_text(x)))
                    .collect(),
            ),
            serde_json::Value::Array(a) => {
                serde_json::Value::Array(a.iter().map(without_text).collect())
            }
            other => other.clone(),
        }
    }
    assert_eq!(without_text(&ja), without_text(&choices_in(Lang::En)));
    // 排他の断りは `RunError::Lock` に包んでも同じ言語のまま（MCP は前置きつきで返る）
    for (e, old) in lock_table() {
        let run = tako_control::claude_mod_ui::RunError::Lock(e.clone());
        assert_eq!(run.text_in(Lang::Ja), old);
        let shown = E::Operation(run.text_in(Lang::En)).text_in(Lang::En);
        assert!(has_japanese(&shown).is_none(), "{shown}");
    }
}

// --- #2365 の続き: tako mod（status / on / off / band / install / uninstall）の枠と理由 -----------
//
// `tako mod band on|off` の応答は `tako mod`（status）の応答そのものに `applies_to` を足した形なので、
// 同じ応答に載る文（注入しない理由 `OffReason`・報告の無い理由 `NoReportCause`・展開の失敗
// `InstallError`・skills の衝突 `Conflict`・置かない理由 `Blocked` / `WriteRefused`・置き場が決まらない
// `paths::NoDataDir`・枠と CLI の表示 `claude_mod::text::ModText`）をまとめて見る。どれも (バリアント, 言語)
// の網羅 match で、落ちたら日英の対を書いたソースの行（`file:line`）を名指しする

use tako_control::claude_mod::text::ModText;
use tako_core::claude_mod::{InstallError, NoReportCause, OffReason};
use tako_core::claude_mod_install::{Blocked, Conflict, WriteRefused};

const CORE_MOD_SRC: &str = include_str!("../../tako-core/src/claude_mod.rs");
const CORE_MOD_PATH: &str = "crates/tako-core/src/claude_mod.rs";
const CORE_MOD_INSTALL_SRC: &str = include_str!("../../tako-core/src/claude_mod_install.rs");
const CORE_MOD_INSTALL_PATH: &str = "crates/tako-core/src/claude_mod_install.rs";
const PATHS_SRC: &str = include_str!("../../tako-core/src/paths.rs");
const PATHS_PATH: &str = "crates/tako-core/src/paths.rs";
const CONTROL_MOD_SRC: &str = include_str!("../src/claude_mod.rs");
const CONTROL_MOD_PATH: &str = "crates/tako-control/src/claude_mod.rs";

/// バリアントの無い型（`NoDataDir` / `WriteRefused`）の `text_in` で、言語の腕（`Ja =>` / `(Self, Ja) =>`）が
/// 始まる行（1 始まり）
fn lang_arm_line(src: &str, from: &str, lang: Lang) -> Option<usize> {
    let token = match lang {
        Lang::Ja => "Ja",
        Lang::En => "En",
    };
    let lines: Vec<&str> = src.lines().collect();
    let start = lines.iter().position(|l| l.contains(from))?;
    let marks = [format!(" {token} =>"), format!(", {token}) =>")];
    (start..lines.len())
        .find(|&i| marks.iter().any(|m| lines[i].contains(m.as_str())))
        .map(|i| i + 1)
}

fn plain_case(
    debug: String,
    text: impl Fn(Lang) -> String,
    (src, path, from): (&'static str, &'static str, &'static str),
    old_ja: String,
) -> FrameCase {
    FrameCase {
        debug,
        ja: text(Lang::Ja),
        en: text(Lang::En),
        old_ja,
        at: Box::new(move |lang| match lang_arm_line(src, from, lang) {
            Some(line) => format!("{path}:{line}"),
            None => format!("{path}（{from} の {lang:?} の腕が見つからない）"),
        }),
    }
}

fn off_reason_index(r: &OffReason) -> usize {
    match r {
        OffReason::AbOff => 0,
        OffReason::Disabled => 1,
        OffReason::NotInstalled => 2,
        OffReason::NoCli => 3,
        OffReason::ClaudeUnknown => 4,
        OffReason::ClaudeTooOld(_) => 5,
        OffReason::NameConflict(_) => 6,
        OffReason::UserDisabled => 7,
    }
}
const OFF_REASON_VARIANTS: usize = 8;

fn no_report_index(c: &NoReportCause) -> usize {
    match c {
        NoReportCause::SafeMode => 0,
        NoReportCause::Bare => 1,
        NoReportCause::BeforeInjection => 2,
        NoReportCause::NotLoaded => 3,
        NoReportCause::Undetermined => 4,
    }
}
const NO_REPORT_VARIANTS: usize = 5;

fn install_error_index(e: &InstallError) -> usize {
    match e {
        InstallError::NoDataDir => 0,
        InstallError::CreateRoot { .. } => 1,
        InstallError::Write(_) => 2,
        InstallError::Replace(_) => 3,
    }
}
const INSTALL_ERROR_VARIANTS: usize = 4;

fn conflict_index(c: &Conflict) -> usize {
    match c {
        Conflict::UserSkillsDir { .. } => 0,
        Conflict::ModifiedCopy => 1,
        Conflict::SkillsSameName { .. } => 2,
        Conflict::InstalledPlugin { .. } => 3,
        Conflict::EnabledPlugin { .. } => 4,
    }
}
const CONFLICT_VARIANTS: usize = 5;

fn blocked_index(b: &Blocked) -> usize {
    match b {
        Blocked::Refused(_) => 0,
        Blocked::Legacy => 1,
        Blocked::Disabled => 2,
        Blocked::ClaudeUnknown => 3,
        Blocked::ClaudeTooOld(_) => 4,
    }
}
const BLOCKED_VARIANTS: usize = 5;

fn mod_text_index(t: &ModText) -> usize {
    match t {
        ModText::AppliesToOnOff => 0,
        ModText::AppliesToBand => 1,
        ModText::AppliesToInstall => 2,
        ModText::AppliesToUninstall => 3,
        ModText::NoHub => 4,
        ModText::UnknownAction { .. } => 5,
        ModText::UnknownInstallAction { .. } => 6,
        ModText::Stale { .. } => 7,
        ModText::BandHiddenByOtherMod => 8,
        ModText::SkillsOutdated => 9,
        ModText::SkillsUserDisabled => 10,
        ModText::SkillsNotInstalled => 11,
        ModText::SkillsNoConfigDir => 12,
        ModText::InstallTargetsFailed => 13,
        ModText::InjectionUnknown { .. } => 14,
        ModText::Injecting => 15,
        ModText::NotInjecting { .. } => 16,
        ModText::NotInjectingBare => 17,
        ModText::VersionLine { .. } => 18,
        ModText::InstallHeading { .. } => 19,
        ModText::SkillsHeading => 20,
        ModText::SkillsLegacy => 21,
        ModText::SkillsWritten => 22,
        ModText::SkillsRemoved => 23,
        ModText::SkillsWritePlanned => 24,
        ModText::SkillsRemovePlanned => 25,
        ModText::BandLegacy => 26,
        ModText::BandLine { .. } => 27,
        ModText::CardsLegacy => 28,
        ModText::CardsPlace { .. } => 29,
        ModText::CardsClickable => 30,
        ModText::CardsNoButtonLegacy => 31,
        ModText::CardsNoClick => 32,
        ModText::PaneBandHidden => 33,
        ModText::PaneBandShown { .. } => 34,
        ModText::PaneBandNotDrawn => 35,
        ModText::PaneCards { .. } => 36,
        ModText::SecondsAgo { .. } => 37,
    }
}
const MOD_TEXT_VARIANTS: usize = 38;

/// 注入しない理由の見本と #2365 より前の固定文
fn off_reason_table() -> Vec<(OffReason, String)> {
    use tako_core::claude_mod::{AB_OFF_ENV, MIN_CLAUDE_VERSION};
    vec![
        (
            OffReason::AbOff,
            format!("{AB_OFF_ENV} が立っている（A/B で注入を止めている）"),
        ),
        (
            OffReason::Disabled,
            "tako mod off で止めている（`tako mod on` で戻る）".into(),
        ),
        (
            OffReason::NotInstalled,
            "mod を data dir へ展開できていない".into(),
        ),
        (
            OffReason::NoCli,
            "実行中の tako の隣に tako CLI が無い".into(),
        ),
        (
            OffReason::ClaudeUnknown,
            "claude の版がまだ分からない（claude が入っていないか判定前）".into(),
        ),
        (
            OffReason::ClaudeTooOld("2.1.280".into()),
            format!("claude 2.1.280 は下限 {MIN_CLAUDE_VERSION} 未満（`claude update` で上がる）"),
        ),
        (
            OffReason::NameConflict(Box::new(Conflict::InstalledPlugin {
                id: "tako@other".into(),
            })),
            "同じ名前の plugin tako@other が入っている（plugins/installed_plugins.json）\
             （利用者の tako を優先し、このペインには注入しない）"
                .into(),
        ),
        (
            OffReason::UserDisabled,
            "Claude Code の /plugin で tako@skills-dir が止められている（利用者の選択を優先）"
                .into(),
        ),
    ]
}

fn no_report_table() -> Vec<(NoReportCause, &'static str)> {
    vec![
        (
            NoReportCause::SafeMode,
            "claude が --safe-mode で起動されていて mod を読まない（--safe-mode を外して起動し直せば載る）",
        ),
        (
            NoReportCause::Bare,
            "claude が --bare で起動されていて mod を読まない（--bare を外して起動し直せば載る）",
        ),
        (
            NoReportCause::BeforeInjection,
            "注入より前から動いていた claude（起動時の環境に tako の注入の印が無い）。\
             新しいペインで claude を起動すれば載る",
        ),
        (
            NoReportCause::NotLoaded,
            "claude には注入が届いているが mod から報告が無い。disableAllHooks / 組織の \
             allowManagedModsOnly で mod が読まれていないか、mod の読み込みに失敗した",
        ),
        (
            NoReportCause::Undetermined,
            "claude は動いているが mod から報告が無い。--safe-mode / --bare / \
             disableAllHooks / 組織の allowManagedModsOnly で mod が読まれていないか、\
             注入より前から動いていた claude",
        ),
    ]
}

fn install_error_table() -> Vec<(InstallError, &'static str)> {
    vec![
        (
            InstallError::NoDataDir,
            "データディレクトリが決まらない（HOME が無い）",
        ),
        (
            InstallError::CreateRoot {
                path: "/tmp/claude-mod".into(),
                error: "Permission denied (os error 13)".into(),
            },
            "/tmp/claude-mod を作れない: Permission denied (os error 13)",
        ),
        (
            InstallError::Write("No space left on device (os error 28)".into()),
            "mod を書き出せない: No space left on device (os error 28)",
        ),
        (
            InstallError::Replace("Directory not empty (os error 66)".into()),
            "mod を差し替えられない: Directory not empty (os error 66)",
        ),
    ]
}

/// 衝突の見本（腕の頭・#2365 より前の固定文）。`UserSkillsDir` は印の有無で腕が 2 本
fn conflict_table() -> Vec<(Conflict, &'static str, &'static str)> {
    vec![
        (
            Conflict::UserSkillsDir { named_tako: true },
            "UserSkillsDir { named_tako: true }",
            "skills/tako は利用者の plugin（tako の管理印が無い）なので触らない",
        ),
        (
            Conflict::UserSkillsDir { named_tako: false },
            "UserSkillsDir { named_tako: false }",
            "skills/tako は利用者のもの（tako の管理印が無い）なので触らない",
        ),
        (
            Conflict::ModifiedCopy,
            "ModifiedCopy",
            "skills/tako の写しに手が入っている（管理印のハッシュと違う）ので上書きしない",
        ),
        (
            Conflict::SkillsSameName {
                dir: "other".into(),
            },
            "SkillsSameName",
            "skills/other が同じ名前の plugin tako を名乗っている",
        ),
        (
            Conflict::InstalledPlugin {
                id: "tako@other".into(),
            },
            "InstalledPlugin",
            "同じ名前の plugin tako@other が入っている（plugins/installed_plugins.json）",
        ),
        (
            Conflict::EnabledPlugin {
                id: "tako@other".into(),
            },
            "EnabledPlugin",
            "同じ名前の plugin tako@other が有効になっている（settings.json の enabledPlugins）",
        ),
    ]
}

fn blocked_table() -> Vec<(Blocked, String)> {
    use tako_core::claude_mod::{AB_OFF_ENV, MIN_CLAUDE_VERSION};
    use tako_core::claude_mod_install::LEGACY_ENV;
    vec![
        (
            Blocked::Refused(WriteRefused {
                dir: "~/.claude".into(),
            }),
            "検証プロセス（テスト・TAKO_ISOLATED・セルフテスト）は一時 dir の外の設定 dir へ書かない: ~/.claude"
                .into(),
        ),
        (
            Blocked::Legacy,
            format!("{LEGACY_ENV} / {AB_OFF_ENV} が立っている（A/B で skills-dir へ入れない）"),
        ),
        (
            Blocked::Disabled,
            "tako mod off で止めている（`tako mod on` で戻る）".into(),
        ),
        (
            Blocked::ClaudeUnknown,
            "claude の版が分からない（claude が入っていないか判定前）ので入れない".into(),
        ),
        (
            Blocked::ClaudeTooOld("2.1.280".into()),
            format!(
                "claude 2.1.280 は下限 {MIN_CLAUDE_VERSION} 未満なので入れない（`claude update` で上がる）"
            ),
        ),
    ]
}

/// 枠と CLI の表示の文の見本と #2365 より前の固定文（引数で文の変わるものは代表を複数）
fn mod_text_table() -> Vec<(ModText, &'static str)> {
    let version = |claude: Option<&str>, min: &str, m: &str, install: &str| ModText::VersionLine {
        claude: claude.map(str::to_string),
        min: min.into(),
        mod_version: m.into(),
        install: install.into(),
    };
    let heading = |install: bool, dry_run: bool, claude: Option<&str>| ModText::InstallHeading {
        install,
        dry_run,
        claude: claude.map(str::to_string),
        min: "2.1.294".into(),
    };
    let band = |request: Option<bool>| ModText::BandLine {
        ctx_percent: 80,
        limit_percent: 90.0,
        request,
    };
    vec![
        (
            ModText::AppliesToOnOff,
            "次に作るペインから（動いている claude には効かない。止めるなら claude を起動し直す）",
        ),
        (
            ModText::AppliesToBand,
            "動いている claude の帯へ次の報告（最大 15 秒）で届く。Claude Code の中で /tako band on|off \
             を後から打てば、そちらが勝つ",
        ),
        (
            ModText::AppliesToInstall,
            "走っている claude にもホットリロードで効く（tako の外の claude では休眠）",
        ),
        (
            ModText::AppliesToUninstall,
            "走っている claude からも外れる。tako のペインには env の注入（S1）で今までどおり読まれる",
        ),
        (
            ModText::NoHub,
            "この tako は mod を扱わない（2 つ目のインスタンス等）",
        ),
        (
            ModText::UnknownAction {
                action: "bogus".into(),
            },
            "未知の action: bogus（status / on / off / band-on / band-off / ui / install / \
             uninstall / report）",
        ),
        (
            ModText::UnknownInstallAction {
                action: "bogus".into(),
            },
            "未知の action: bogus（install / uninstall）",
        ),
        (
            ModText::Stale {
                age_secs: 60,
                fresh_for_secs: 30,
            },
            "最後の報告から 60 秒（30 秒で失効）。claude が終わったか mod が止まった",
        ),
        (
            ModText::BandHiddenByOtherMod,
            "帯は他の mod に隠された（Claude Code の帯のフックが呼ばれていない = 外側の mod が next を\
             呼ばずに帯を描いている）。入力欄の下の行のバーとサイドバー（/tako）はそのまま使える",
        ),
        (
            ModText::SkillsOutdated,
            "tako の写しが古い（tako mod install か次の GUI 起動で差し替わる）",
        ),
        (
            ModText::SkillsUserDisabled,
            "Claude Code の /plugin で tako@skills-dir が止められている（tako のペインでも休眠する）",
        ),
        (
            ModText::SkillsNotInstalled,
            "まだ入れていない（tako mod install / tako setup で入る）",
        ),
        (
            ModText::SkillsNoConfigDir,
            "設定 dir が無い（claude がまだ使っていない。tako は設定 dir を作らない）",
        ),
        (
            ModText::InstallTargetsFailed,
            "置けない（外せない）設定 dir がある（targets の error）",
        ),
        (
            ModText::InjectionUnknown { reason: "x".into() },
            "tako mod: 不明（x）",
        ),
        (ModText::Injecting, "tako mod: 新しく作るペインへ注入する"),
        (
            ModText::NotInjecting { reason: "x".into() },
            "tako mod: 注入しない（x）",
        ),
        (ModText::NotInjectingBare, "tako mod: 注入しない"),
        (
            version(Some("2.1.294"), "2.1.294", "0.8.39", "written"),
            "claude 2.1.294（下限 2.1.294）/ mod 0.8.39 / 展開 written",
        ),
        (
            version(None, "-", "-", "-"),
            "claude 未判定（下限 -）/ mod - / 展開 -",
        ),
        (
            heading(true, true, Some("2.1.294")),
            "tako mod install（dry-run。何も書いていない）: claude 2.1.294（下限 2.1.294）",
        ),
        (
            heading(true, false, None),
            "tako mod install: claude 未判定（下限 2.1.294）",
        ),
        (
            heading(false, true, Some("2.1.294")),
            "tako mod uninstall（dry-run。何も書いていない）: claude 2.1.294（下限 2.1.294）",
        ),
        (
            heading(false, false, Some("2.1.294")),
            "tako mod uninstall: claude 2.1.294（下限 2.1.294）",
        ),
        (ModText::SkillsHeading, "Claude Code の設定 dir（skills/tako）:"),
        (
            ModText::SkillsLegacy,
            "skills: 入れない（TAKO_1959_LEGACY / TAKO_1877_NO_MOD）",
        ),
        (ModText::SkillsWritten, "  → 置いた"),
        (ModText::SkillsRemoved, "  → 外した"),
        (ModText::SkillsWritePlanned, "  → 置く予定"),
        (ModText::SkillsRemovePlanned, "  → 外す予定"),
        (ModText::BandLegacy, "帯: 描かない（TAKO_1877_S3_LEGACY）"),
        (
            band(Some(true)),
            "帯: ctx 80% / 使用制限 90% 以上で ctx・使用制限も出す・隠す（tako mod band on で戻す）",
        ),
        (
            band(Some(false)),
            "帯: ctx 80% / 使用制限 90% 以上で ctx・使用制限も出す・出す",
        ),
        (
            band(None),
            "帯: ctx 80% / 使用制限 90% 以上で ctx・使用制限も出す",
        ),
        (
            ModText::CardsLegacy,
            "カード: ペイン下のカード帯（TAKO_1963_LEGACY）",
        ),
        (
            ModText::CardsPlace {
                place: "auto".into(),
            },
            "カード: 置き場 auto（mod が Claude Code の画面に描いたカードはペイン下のカード帯に出さない）",
        ),
        (
            ModText::CardsClickable,
            "  会話の行のカードの「実行」をクリック 1 回で押せる（全画面の claude）",
        ),
        (
            ModText::CardsNoButtonLegacy,
            "  会話の行のカードにボタンを置かない（TAKO_2159_LEGACY）。帯の ctrl+x → Tab → キーで押す",
        ),
        (
            ModText::CardsNoClick,
            "  クリックを渡していないので、帯の ctrl+x → Tab → キーで押す（クリックで押すなら tako mouse on）",
        ),
        (ModText::PaneBandHidden, "  帯 非表示"),
        (
            ModText::PaneBandShown {
                columns: 120,
                segments: "pane tab".into(),
            },
            "  帯 120 桁: pane tab",
        ),
        (ModText::PaneBandNotDrawn, "  帯 描いていない"),
        (
            ModText::PaneCards {
                ids: "1, 2".into(),
            },
            "  カード [1, 2]",
        ),
        (ModText::SecondsAgo { secs: 3 }, "(3 秒前)"),
    ]
}

/// 全部の見本（tako-core の理由 5 型 + 番人の断り + 置き場の断り + 枠と CLI の表示）
fn mod_band_cases() -> Vec<FrameCase> {
    let mut out = Vec::new();
    for (r, old) in off_reason_table() {
        let arm = variant_name(&format!("{r:?}")).to_string();
        out.push(frame_case(
            format!("OffReason::{r:?}"),
            move |lang| r.describe_in(lang),
            (CORE_MOD_SRC, CORE_MOD_PATH, "impl OffReason {"),
            arm,
            old,
        ));
    }
    for (c, old) in no_report_table() {
        out.push(frame_case(
            format!("NoReportCause::{c:?}"),
            move |lang| c.describe_in(lang).to_string(),
            (CORE_MOD_SRC, CORE_MOD_PATH, "impl NoReportCause {"),
            variant_name(&format!("{c:?}")).to_string(),
            old.to_string(),
        ));
    }
    for (e, old) in install_error_table() {
        let arm = variant_name(&format!("{e:?}")).to_string();
        out.push(frame_case(
            format!("InstallError::{e:?}"),
            move |lang| e.text_in(lang),
            (CORE_MOD_SRC, CORE_MOD_PATH, "impl InstallError {"),
            arm,
            old.to_string(),
        ));
    }
    for (c, arm, old) in conflict_table() {
        out.push(frame_case(
            format!("Conflict::{c:?}"),
            move |lang| c.describe_in(lang),
            (
                CORE_MOD_INSTALL_SRC,
                CORE_MOD_INSTALL_PATH,
                "impl Conflict {",
            ),
            arm.to_string(),
            old.to_string(),
        ));
    }
    for (b, old) in blocked_table() {
        let arm = variant_name(&format!("{b:?}")).to_string();
        out.push(frame_case(
            format!("Blocked::{b:?}"),
            move |lang| b.describe_in(lang),
            (
                CORE_MOD_INSTALL_SRC,
                CORE_MOD_INSTALL_PATH,
                "impl Blocked {",
            ),
            arm,
            old,
        ));
    }
    let refused = WriteRefused {
        dir: "~/.claude".into(),
    };
    out.push(plain_case(
        "WriteRefused".into(),
        move |lang| refused.text_in(lang),
        (
            CORE_MOD_INSTALL_SRC,
            CORE_MOD_INSTALL_PATH,
            "impl WriteRefused {",
        ),
        "検証プロセス（テスト・TAKO_ISOLATED・セルフテスト）は一時 dir の外の設定 dir へ書かない: ~/.claude"
            .into(),
    ));
    out.push(plain_case(
        "paths::NoDataDir".into(),
        |lang| tako_core::paths::NoDataDir.text_in(lang).to_string(),
        (PATHS_SRC, PATHS_PATH, "impl NoDataDir {"),
        "データディレクトリが決まらない（HOME が無い）".into(),
    ));
    for (t, old) in mod_text_table() {
        let arm = variant_name(&format!("{t:?}")).to_string();
        out.push(frame_case(
            format!("ModText::{t:?}"),
            move |lang| t.text_in(lang),
            (CONTROL_MOD_SRC, CONTROL_MOD_PATH, "impl ModText {"),
            arm,
            old.to_string(),
        ));
    }
    out
}

/// 見本の通し番号が型の全バリアントを含むか（同じバリアントの見本が複数あってよい）
fn covers_every<T>(samples: &[T], index: impl Fn(&T) -> usize, n: usize, name: &str) {
    let seen: Vec<usize> = samples.iter().map(index).collect();
    let missing: Vec<usize> = (0..n).filter(|i| !seen.contains(i)).collect();
    assert!(
        missing.is_empty(),
        "{name} の見本に無いバリアント（通し番号）: {missing:?}"
    );
}

#[test]
fn mod_の状態と帯の応答の見本は全バリアントを持つ() {
    let offs: Vec<OffReason> = off_reason_table().into_iter().map(|(r, _)| r).collect();
    covers_every(&offs, off_reason_index, OFF_REASON_VARIANTS, "OffReason");
    let causes: Vec<NoReportCause> = no_report_table().into_iter().map(|(c, _)| c).collect();
    covers_every(
        &causes,
        no_report_index,
        NO_REPORT_VARIANTS,
        "NoReportCause",
    );
    let errors: Vec<InstallError> = install_error_table().into_iter().map(|(e, _)| e).collect();
    covers_every(
        &errors,
        install_error_index,
        INSTALL_ERROR_VARIANTS,
        "InstallError",
    );
    let conflicts: Vec<Conflict> = conflict_table().into_iter().map(|(c, _, _)| c).collect();
    covers_every(&conflicts, conflict_index, CONFLICT_VARIANTS, "Conflict");
    let blocked: Vec<Blocked> = blocked_table().into_iter().map(|(b, _)| b).collect();
    covers_every(&blocked, blocked_index, BLOCKED_VARIANTS, "Blocked");
    let texts: Vec<ModText> = mod_text_table().into_iter().map(|(t, _)| t).collect();
    covers_every(&texts, mod_text_index, MOD_TEXT_VARIANTS, "ModText");
}

#[test]
fn mod_の状態と帯の応答の文が日英を持ち英語に日本語が混ざらない() {
    let mut failures = Vec::new();
    for c in mod_band_cases() {
        if c.ja.trim().is_empty() || c.en.trim().is_empty() {
            failures.push(format!("{} の文が空（{}）", c.debug, (c.at)(Lang::En)));
        }
        if let Some(ch) = has_japanese(&c.en) {
            failures.push(format!(
                "{} の英語に日本語（{ch}）が混ざる: {}（{}）",
                c.debug,
                c.en,
                (c.at)(Lang::En)
            ));
        } else if c.ja == c.en {
            failures.push(format!(
                "{} の英語が日本語と同じ文（{}）",
                c.debug,
                (c.at)(Lang::En)
            ));
        }
    }
    report_all(failures);
}

#[test]
fn mod_の状態と帯の応答の文の日本語は2365より前の固定文とバイト一致() {
    let mut failures = Vec::new();
    for c in mod_band_cases() {
        if c.ja != c.old_ja {
            failures.push(format!(
                "{} の日本語が #2365 より前と違う（{}）\n  want: {}\n  got:  {}",
                c.debug,
                (c.at)(Lang::Ja),
                c.old_ja,
                c.ja
            ));
        }
    }
    report_all(failures);
}

/// 番犬自身の検査: 全見本の腕の行を日英とも引ける（引けないと名指しが空振りする）
#[test]
fn mod_の状態と帯の応答の文の腕の行を日英とも引ける() {
    for c in mod_band_cases() {
        for lang in [Lang::Ja, Lang::En] {
            let at = (c.at)(lang);
            assert!(
                !at.contains("腕が見つからない"),
                "{} / {lang:?}: {at}",
                c.debug
            );
        }
    }
}

// ---- #2365 の続き: action で操作を選ぶツールの断り（呼び手のソースを読む番犬） ----
//
// 不明な action・不明な値・操作に要る引数（`<操作> には <鍵> が必要`）と、それらのツールが共有する
// 設定の保存・置き場の断りの 5 つの族は、dispatch の 80 か所の呼び手が鍵の名前と候補を値で `Reason`
// （`UnknownValue` / `ActionNeeds` ほか）へ渡す。日英の対は上の `Reason` の表で見るが、次の 2 つは
// 表では見えない:
// (1) 呼び手が旧形の日本語の固定文（`DispatchError::InvalidParams(format!("不明な action: …"))`）を
//     書き足す = 英語表示でもその 1 か所だけ日本語で返る
// (2) 呼び手が渡す候補・形の案内（`allowed` / `hint`）に日本語を入れる = 英語の腕がそのまま埋める
// どちらも dispatch のソースを読んで `file:line` で名指す

/// dispatch の本体（単体テストの前まで）の行（1 始まりの行番号つき）。
/// `impl Reason {` の本体（日英の対の表）とコメントの行は外す（そこの日本語は正しい）。
///
/// 単体テストの始まりは `#[cfg(test)]` の次の行が `mod ` の所（[`front_scope_lines`] と同じ読み）。
/// 本体の途中の `#[cfg(test)] fn …`（テスト用の 1 関数）で切ると、その後ろ（ファイルツリー・
/// supervisor・セッション再起動ほか）を見ずに通っていた（#2365 の続きで直した）
fn dispatch_code_lines() -> Vec<(usize, &'static str)> {
    let lines: Vec<&'static str> = DISPATCH_SRC.lines().collect();
    let tests = (0..lines.len())
        .find(|&i| {
            lines[i].starts_with("#[cfg(test)]")
                && lines
                    .get(i + 1)
                    .is_some_and(|next| next.starts_with("mod "))
        })
        .unwrap_or(lines.len());
    let table = lines
        .iter()
        .position(|l| *l == "impl Reason {")
        .expect("dispatch.rs に impl Reason { が無い");
    let table_end = table
        + lines[table..]
            .iter()
            .position(|l| *l == "}")
            .expect("impl Reason の終わりが無い");
    lines[..tests]
        .iter()
        .enumerate()
        .filter(|(i, _)| !(table..=table_end).contains(i))
        .filter(|(_, l)| !l.trim_start().starts_with("//"))
        .map(|(i, l)| (i + 1, *l))
        .collect()
}

/// 1 行の中の文字列リテラルの中身（`"…"`。行をまたぐものは行末まで）
fn line_literals(line: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = None;
    let mut escaped = false;
    for (i, c) in line.char_indices() {
        match start {
            None if c == '"' => start = Some(i + 1),
            None => {}
            Some(_) if escaped => escaped = false,
            Some(_) if c == '\\' => escaped = true,
            Some(s) if c == '"' => {
                out.push(&line[s..i]);
                start = None;
            }
            Some(_) => {}
        }
    }
    if let Some(s) = start {
        out.push(&line[s..]);
    }
    out
}

/// 鍵・操作の名前（`task_id` / `set-color` / `{action}`）
fn is_word(s: &str) -> bool {
    let s = s
        .strip_prefix('{')
        .and_then(|s| s.strip_suffix('}'))
        .unwrap_or(s);
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// 旧形の日本語の固定文なら、その族の名前
fn old_form(lit: &str) -> Option<&'static str> {
    if lit.starts_with("不明な ") {
        return Some("不明な <鍵>: …（Reason::UnknownValue ほか）");
    }
    if lit.starts_with("設定の保存に失敗") {
        return Some("設定の保存に失敗（Reason::SaveSettingsFailed）");
    }
    if lit.starts_with("データディレクトリを解決できない") {
        return Some("データディレクトリを解決できない（Reason::DataDirUnresolved）");
    }
    if lit.starts_with("未知の") {
        return Some("未知の <何か>: …（Reason::UnknownColorKey / UnknownTheme ほか）");
    }
    let (action, rest) = lit.split_once(" には ")?;
    let (key, _) = rest.split_once(" が必要")?;
    (is_word(action) && is_word(key))
        .then_some("<操作> には <鍵> が必要（Reason::ActionNeeds / ActionNeedsHint）")
}

/// 候補・案内を値で受けるバリアント（呼び手の渡す文字列リテラルを見る）
const VALUE_TAKING: [&str; 5] = [
    "Reason::UnknownValue",
    "Reason::UnknownActionPlain",
    "Reason::UnknownActionListed",
    "Reason::UnfamiliarAction",
    "Reason::ActionNeeds",
];

#[test]
fn action_で選ぶツールの断りの旧形の日本語が_dispatch_に残っていない() {
    let mut failures = Vec::new();
    for (line, code) in dispatch_code_lines() {
        for lit in line_literals(code) {
            if let Some(family) = old_form(lit) {
                failures.push(format!(
                    "{DISPATCH_PATH}:{line}: 旧形の日本語の固定文（{family} へ寄せる）: {}",
                    code.trim()
                ));
            }
        }
    }
    report_all(failures);
}

#[test]
fn action_で選ぶツールの断りへ渡す候補と案内に日本語が無い() {
    let lines = dispatch_code_lines();
    let mut failures = Vec::new();
    let mut sites = 0;
    for (k, (line, code)) in lines.iter().enumerate() {
        if !VALUE_TAKING.iter().any(|v| code.contains(v)) {
            continue;
        }
        sites += 1;
        // 組み立ての終わり（`}` を含む行）までの文字列リテラルを見る
        for (at, part) in lines[k..lines.len().min(k + 8)].iter() {
            for lit in line_literals(part) {
                if let Some(c) = has_japanese(lit) {
                    failures.push(format!(
                        "{DISPATCH_PATH}:{at}: 断りへ渡す値に日本語（{c}）がある = 英語表示にも \
                         そのまま出る（{line} 行目からの組み立て）: {}",
                        part.trim()
                    ));
                }
            }
            if part.contains('}') {
                break;
            }
        }
    }
    // 番犬自身の検査: 呼び手を拾えている（#2365 の続きの時点で 57 か所。
    // 大きく減ったら走査の前提 = 1 行に `Reason::<名前>` が書かれる形が崩れている）
    assert!(
        sites >= 50,
        "値で受けるバリアントの呼び手が {sites} 件しか見えない"
    );
    report_all(failures);
}

/// 番犬自身の検査: 旧形の判定は旧文の 5 つの形に当たり、似た別の文には当たらない
#[test]
fn action_で選ぶツールの断りの旧形の判定の境界() {
    for lit in [
        "不明な action: {other:?}（status / set のいずれか）",
        "不明な lid_power_condition: {pc:?}（{}）",
        "設定の保存に失敗: {e}",
        "データディレクトリを解決できない",
        "未知の色キー: {k}",
        "show には task_id が必要",
        "{action} には id が必要",
        "set には mode が必要（dark / light / プリセット名）",
    ] {
        assert!(old_form(lit).is_some(), "{lit}");
    }
    for lit in [
        "不明なツール: {name}",
        "read には pane または session_id が必要",
        "データディレクトリが決まらない（HOME が無い）",
        "unknown action: {got:?} (one of {allowed})",
    ] {
        assert!(old_form(lit).is_none(), "{lit}");
    }
    assert_eq!(
        line_literals(r#"x("a \"b\" c", "d") "tail"#),
        vec![r#"a \"b\" c"#, "d", "tail"]
    );
}

/// 境界: 呼び手が埋める値（打たれた綴り・プリセットの一覧・OS の文）は日英どちらでも同じ形で埋まる
#[test]
fn action_で選ぶツールの断りの値の埋め込みの境界() {
    // 打たれた綴りは Debug の引用（中の引用符はエスケープ）で、日英とも同じ表記
    let quoted = Reason::UnknownValue {
        key: "action",
        got: "a\"b".into(),
        allowed: "x / y".into(),
    };
    assert_eq!(
        quoted.text_in(Lang::Ja),
        "不明な action: \"a\\\"b\"（x / y のいずれか）"
    );
    assert_eq!(
        quoted.text_in(Lang::En),
        "unknown action: \"a\\\"b\" (one of x / y)"
    );
    // プリセットが無いときは「なし」/ none、複数は ` / ` で並べる
    let none = Reason::UnknownTheme {
        got: "x".into(),
        presets: Vec::new(),
    };
    assert!(none.text_in(Lang::Ja).ends_with("プリセット: なし）"));
    assert!(none.text_in(Lang::En).ends_with("presets: none)"));
    let many = Reason::UnknownTheme {
        got: "x".into(),
        presets: vec!["a".into(), "b".into(), "c".into()],
    };
    assert!(many.text_in(Lang::Ja).ends_with("プリセット: a / b / c）"));
    assert!(many.text_in(Lang::En).ends_with("presets: a / b / c)"));
    // 書き出しの口の文は日英とも書き換えずに後ろへ付ける（空でも前置きだけ）
    for e in ["", "Read-only file system (os error 30)"] {
        let r = Reason::SaveSettingsFailed(IoCause::Other(e.into()));
        assert_eq!(r.text_in(Lang::Ja), format!("設定の保存に失敗: {e}"));
        assert_eq!(
            r.text_in(Lang::En),
            format!("failed to save the settings: {e}")
        );
    }
    // 候補の意味（lid_power_condition）は言語ごとに引き、日本語はカタログの説明と同じ文
    assert_eq!(
        tako_control::sleep_guard::PowerCondition::values_hint(),
        tako_control::sleep_guard::PowerCondition::values_hint_in(Lang::Ja)
    );
    assert!(
        has_japanese(&tako_control::sleep_guard::PowerCondition::values_hint_in(
            Lang::En
        ))
        .is_none()
    );
}

// ---- #2365 の続き: MCP の前段・CLI の前段の断り（前段のソースを読む番犬） ----
//
// 前段の断りは `Reason` の表（上）で日英を見る。表では見えないのは、前段に日本語の固定文
// （`return Err("… を指定する".into())` / `format!("… が不正: {x}")`）を**書き足す**こと = 英語表示でも
// その 1 か所だけ日本語で返る。前段のソースを読んで `file:line` で名指す。
// `unreachable!` / `expect` の文（到達しない内部の印）とコメントは見ない

const MCP_REQUEST_SRC: &str = include_str!("../src/mcp/request.rs");
const MCP_REQUEST_PATH: &str = "crates/tako-control/src/mcp/request.rs";
const MCP_MOD_SRC: &str = include_str!("../src/mcp/mod.rs");
const MCP_MOD_PATH: &str = "crates/tako-control/src/mcp/mod.rs";
const MCP_HTTP_SRC: &str = include_str!("../src/mcp/http.rs");
const MCP_HTTP_PATH: &str = "crates/tako-control/src/mcp/http.rs";
const CLI_MAIN_SRC: &str = include_str!("../../tako-cli/src/main.rs");
const CLI_MAIN_PATH: &str = "crates/tako-cli/src/main.rs";

/// 前段の走査の範囲: (path, ソース, 関数の頭)。関数の頭が `None` ならファイルの本体（単体テストの前まで）
const FRONT_SCOPES: &[(&str, &str, Option<&str>)] = &[
    // MCP: 引数の組み立て（ファイル全体）と JSON-RPC の口
    (MCP_REQUEST_PATH, MCP_REQUEST_SRC, None),
    (
        MCP_MOD_PATH,
        MCP_MOD_SRC,
        Some("pub fn handle_message(message: &Value"),
    ),
    (
        MCP_MOD_PATH,
        MCP_MOD_SRC,
        Some("fn call_tool(params: &Value"),
    ),
    (MCP_HTTP_PATH, MCP_HTTP_SRC, Some("fn handle_http(")),
    // CLI: build_request とそれが（関数として）呼ぶ補助
    (
        CLI_MAIN_PATH,
        CLI_MAIN_SRC,
        Some("fn build_request(command: &Command)"),
    ),
    (
        CLI_MAIN_PATH,
        CLI_MAIN_SRC,
        Some("    fn request(&self) -> Result<Request, String> {"),
    ),
    (CLI_MAIN_PATH, CLI_MAIN_SRC, Some("fn parse_position(")),
    (
        CLI_MAIN_PATH,
        CLI_MAIN_SRC,
        Some("fn parse_line_col_range("),
    ),
    (CLI_MAIN_PATH, CLI_MAIN_SRC, Some("fn parse_direction(")),
    (
        CLI_MAIN_PATH,
        CLI_MAIN_SRC,
        Some("fn paste_guard_check_text("),
    ),
    (CLI_MAIN_PATH, CLI_MAIN_SRC, Some("fn read_mod_report(")),
    (CLI_MAIN_PATH, CLI_MAIN_SRC, Some("fn run_config_env(")),
    (CLI_MAIN_PATH, CLI_MAIN_SRC, Some("fn build_criteria_json(")),
    (CLI_MAIN_PATH, CLI_MAIN_SRC, Some("fn file_copy_requests(")),
    (CLI_MAIN_PATH, CLI_MAIN_SRC, Some("fn file_copy_cli(")),
    (CLI_MAIN_PATH, CLI_MAIN_SRC, Some("fn file_many_cli(")),
    (CLI_MAIN_PATH, CLI_MAIN_SRC, Some("fn target_pane(")),
];

/// `src` の走査範囲の行（1 始まりの行番号つき）。関数の頭が見つからなければ `None`
/// （走査の空振り = 改名で番犬が黙って何も見なくなるのを止める）
fn front_scope_lines<'a>(src: &'a str, head: Option<&str>) -> Option<Vec<(usize, &'a str)>> {
    let lines: Vec<&str> = src.lines().collect();
    // 単体テストの mod の始まり（`#[cfg(test)] use …` の 1 行だけの印は始まりではない）
    let tests = (0..lines.len())
        .find(|&i| {
            lines[i].starts_with("#[cfg(test)]")
                && lines
                    .get(i + 1)
                    .is_some_and(|next| next.starts_with("mod "))
        })
        .unwrap_or(lines.len());
    let (start, end) = match head {
        None => (0, tests),
        Some(head) => {
            let start = lines[..tests].iter().position(|l| l.contains(head))?;
            // 関数の終わり = 頭と同じ字下げの `}` の行
            let indent = &lines[start][..lines[start].len() - lines[start].trim_start().len()];
            let close = format!("{indent}}}");
            let len = lines[start..tests].iter().position(|l| *l == close)?;
            (start, start + len + 1)
        }
    };
    Some(
        lines[start..end]
            .iter()
            .enumerate()
            .map(|(i, l)| (start + i + 1, *l))
            .collect(),
    )
}

/// 走査範囲の中で、断りに書き足された日本語の固定文の行（`unreachable!` / `expect` の文と
/// コメントは外す。`unreachable!(` が行をまたぐときは閉じ括弧まで外す）
fn front_japanese(lines: &[(usize, &str)]) -> Vec<(usize, String)> {
    japanese_outside(lines, &["unreachable!(", ".expect("])
}

/// [`front_japanese`] の本体。`internal` の呼び出し（内部の印・診断の出力）の中の日本語は見ない
/// （呼び出しが行をまたぐときは閉じ括弧まで外す）
fn japanese_outside(lines: &[(usize, &str)], internal: &[&str]) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut internal_depth = 0i32;
    for (line, code) in lines {
        let trimmed = code.trim_start();
        if trimmed.starts_with("//") {
            continue;
        }
        let first_internal = internal.iter().filter_map(|m| code.find(m)).min();
        if internal_depth == 0 && first_internal.is_some() {
            internal_depth = 1;
            let from = first_internal.unwrap_or(0);
            // 閉じ括弧がその行に揃っていれば 0 へ戻る（呼び手の括弧も閉じる行は負にしない）
            let tail = &code[from..];
            internal_depth = (internal_depth + tail.matches('(').count() as i32
                - tail.matches(')').count() as i32
                - 1)
            .max(0);
            continue;
        }
        if internal_depth > 0 {
            internal_depth += code.matches('(').count() as i32 - code.matches(')').count() as i32;
            internal_depth = internal_depth.max(0);
            continue;
        }
        for lit in line_literals(code) {
            if let Some(c) = has_japanese(lit) {
                out.push((*line, format!("（{c}）{}", code.trim())));
                break;
            }
        }
    }
    out
}

#[test]
fn mcp_と_cli_の前段の断りに日本語の固定文が無い() {
    let mut failures = Vec::new();
    for (path, src, head) in FRONT_SCOPES {
        let Some(lines) = front_scope_lines(src, *head) else {
            failures.push(format!(
                "{path}: 走査の範囲 `{}` が見つからない（関数の改名で番犬が空振りする。\
                 FRONT_SCOPES を直す）",
                head.unwrap_or("<ファイル全体>")
            ));
            continue;
        };
        for (line, text) in front_japanese(&lines) {
            failures.push(format!(
                "{path}:{line}: 前段の断りに日本語の固定文がある = 英語表示にもそのまま出る \
                 （tako_control::Reason へバリアントを足し、日英の対を text_in に書く）: {text}"
            ));
        }
    }
    report_all(failures);
}

/// 番犬自身の検査: 植えた日本語の断りを名指し、コメント・`unreachable!`（行をまたぐ形も）・
/// `expect` は見逃す。範囲の終わりは頭と同じ字下げの `}` で、隣の関数へはみ出さない
#[test]
fn 前段の番犬は植えた日本語を名指しし内部の印とコメントは見逃す() {
    let src = r#"fn front(x: u8) -> Result<u8, String> {
    // 断りは日英（コメントの日本語は見ない）
    if x == 0 {
        return Err("x を指定する".into());
    }
    let y = Some(x).expect("1 件");
    match x {
        1 => unreachable!(
            "到達しない（内部の印）"
        ),
        2 => return Err(format!("{x} が不正: 範囲の外")),
        _ => {}
    }
    Ok(y)
}
fn next() {
    let _ = "隣の関数（範囲の外）";
}
"#;
    let lines = front_scope_lines(src, Some("fn front(")).expect("頭を引ける");
    let found: Vec<usize> = front_japanese(&lines).into_iter().map(|(l, _)| l).collect();
    assert_eq!(found, vec![4, 11], "植えた 2 か所だけを名指す");
    assert!(front_scope_lines(src, Some("fn absent(")).is_none());
    // ファイル全体（頭なし）は隣の関数も見る
    let whole = front_scope_lines(src, None).expect("全体");
    let found: Vec<usize> = front_japanese(&whole).into_iter().map(|(l, _)| l).collect();
    assert_eq!(found, vec![4, 11, 17]);
}

// ---- #2365 の続き: GUI へ繋ぐ口（接続まわり）と置き場の断り（ソースを読む番犬と tako-core の対） ----
//
// 接続まわり（`tako-cli` の ipc.rs・起動失敗の包み）と置き場（acceptance_gates / task_checkpoints /
// user_tasks と tako-core の `TaskStore`）の断りは `Reason` の表（上）と下の tako-core の対で日英を見る。
// 前段と同じく、表では見えない「日本語の固定文の書き足し」をソースを読んで `file:line` で名指す。
// 置き場のファイルの中身になる文（受け入れ条件の evidence・配送の理由）と master へ運ぶ返答の本文は
// 断りではないので走査の範囲に入れない（関数の頭で範囲を取る）

const IPC_SRC: &str = include_str!("../../tako-cli/src/ipc.rs");
const IPC_PATH: &str = "crates/tako-cli/src/ipc.rs";
const GATES_SRC: &str = include_str!("../src/acceptance_gates.rs");
const GATES_PATH: &str = "crates/tako-control/src/acceptance_gates.rs";
const CHECKPOINTS_SRC: &str = include_str!("../src/task_checkpoints.rs");
const CHECKPOINTS_PATH: &str = "crates/tako-control/src/task_checkpoints.rs";
const USER_TASKS_SRC: &str = include_str!("../src/user_tasks.rs");
const USER_TASKS_PATH: &str = "crates/tako-control/src/user_tasks.rs";
const CORE_USER_TASK_SRC: &str = include_str!("../../tako-core/src/user_task.rs");
const CORE_USER_TASK_PATH: &str = "crates/tako-core/src/user_task.rs";
const LOAD_ISSUE_SRC: &str = include_str!("../../tako-core/src/load_issue.rs");
const LOAD_ISSUE_PATH: &str = "crates/tako-core/src/load_issue.rs";

/// 接続まわり・置き場の走査の範囲
enum Span {
    /// 関数（または impl）の頭から、頭と同じ字下げの `}` まで（[`front_scope_lines`]）
    Item(&'static str),
    /// ファイルの本体（単体テストの前まで）
    Whole,
    /// ファイルの頭から、印を含む行の手前まで（ipc.rs は入れ子の単体テストを持つ `mod deadline` の前で切る）
    Until(&'static str),
}

const CLIENT_STORE_SCOPES: &[(&str, &str, Span)] = &[
    // 接続まわり: 接続情報の解決・接続・往復（unix / windows の両方）
    (IPC_PATH, IPC_SRC, Span::Until("    mod deadline {")),
    (
        CLI_MAIN_PATH,
        CLI_MAIN_SRC,
        Span::Item("fn launch_failure_message("),
    ),
    // 受け入れゲート（evidence を組む execute_command / check_pr_merged は置き場の中身なので外す）
    (
        GATES_PATH,
        GATES_SRC,
        Span::Item("impl AcceptanceGateStore {"),
    ),
    (
        GATES_PATH,
        GATES_SRC,
        Span::Item("fn store_path_or_refuse("),
    ),
    (GATES_PATH, GATES_SRC, Span::Item("fn gate_not_found(")),
    (GATES_PATH, GATES_SRC, Span::Item("pub fn parse_criteria(")),
    (
        GATES_PATH,
        GATES_SRC,
        Span::Item("pub fn set_gate_payload_at("),
    ),
    (
        GATES_PATH,
        GATES_SRC,
        Span::Item("pub fn set_gate_payload("),
    ),
    (
        GATES_PATH,
        GATES_SRC,
        Span::Item("pub fn show_gate_payload_at("),
    ),
    (
        GATES_PATH,
        GATES_SRC,
        Span::Item("pub fn show_gate_payload("),
    ),
    (GATES_PATH, GATES_SRC, Span::Item("pub fn parse_results(")),
    (
        GATES_PATH,
        GATES_SRC,
        Span::Item("pub fn record_results_payload_at("),
    ),
    (
        GATES_PATH,
        GATES_SRC,
        Span::Item("pub fn record_results_payload("),
    ),
    (
        GATES_PATH,
        GATES_SRC,
        Span::Item("pub fn execute_gate_check("),
    ),
    (
        GATES_PATH,
        GATES_SRC,
        Span::Item("pub fn execute_gate_check_at("),
    ),
    // チェックポイント（ファイル全体）
    (CHECKPOINTS_PATH, CHECKPOINTS_SRC, Span::Whole),
    // ユーザータスク（返答の本文は外す。配送の理由は `Reason::UserTask*` = `USER_TASK_DELIVERY_SCOPES` が見る）
    (
        USER_TASKS_PATH,
        USER_TASKS_SRC,
        Span::Item("pub fn load_from("),
    ),
    (USER_TASKS_PATH, USER_TASKS_SRC, Span::Item("pub fn load(")),
    (
        USER_TASKS_PATH,
        USER_TASKS_SRC,
        Span::Item("fn store_path_or_refuse("),
    ),
    (
        USER_TASKS_PATH,
        USER_TASKS_SRC,
        Span::Item("pub fn mutate_at<"),
    ),
    (
        USER_TASKS_PATH,
        USER_TASKS_SRC,
        Span::Item("pub fn mutate<"),
    ),
    (
        USER_TASKS_PATH,
        USER_TASKS_SRC,
        Span::Item("pub fn parse_kind("),
    ),
    (
        USER_TASKS_PATH,
        USER_TASKS_SRC,
        Span::Item("pub fn parse_status("),
    ),
    (
        USER_TASKS_PATH,
        USER_TASKS_SRC,
        Span::Item("pub fn parse_decision("),
    ),
    (
        USER_TASKS_PATH,
        USER_TASKS_SRC,
        Span::Item("pub fn parse_via("),
    ),
    (USER_TASKS_PATH, USER_TASKS_SRC, Span::Item("fn unknown<")),
    (
        USER_TASKS_PATH,
        USER_TASKS_SRC,
        Span::Item("pub fn show_at("),
    ),
    (
        USER_TASKS_PATH,
        USER_TASKS_SRC,
        Span::Item("pub fn respond_at("),
    ),
    // tako-core の置き場の操作（`expect` の内部の印は見ない）
    (
        CORE_USER_TASK_PATH,
        CORE_USER_TASK_SRC,
        Span::Item("impl TaskStore {"),
    ),
    (
        CORE_USER_TASK_PATH,
        CORE_USER_TASK_SRC,
        Span::Item("fn not_found("),
    ),
];

/// 走査の範囲の行。範囲が見つからなければ `None`（改名で番犬が空振りするのを止める）
fn client_store_lines<'a>(src: &'a str, span: &Span) -> Option<Vec<(usize, &'a str)>> {
    match span {
        Span::Item(head) => front_scope_lines(src, Some(head)),
        Span::Whole => front_scope_lines(src, None),
        Span::Until(mark) => {
            let end = src.lines().position(|l| l.contains(mark))?;
            Some(
                src.lines()
                    .take(end)
                    .enumerate()
                    .map(|(i, l)| (i + 1, l))
                    .collect(),
            )
        }
    }
}

fn span_name(span: &Span) -> String {
    match span {
        Span::Item(head) => format!("`{head}`"),
        Span::Whole => "<ファイル全体>".into(),
        Span::Until(mark) => format!("<頭から `{}` の手前まで>", mark.trim()),
    }
}

#[test]
fn 接続まわりと置き場の断りに日本語の固定文が無い() {
    let mut failures = Vec::new();
    for (path, src, span) in CLIENT_STORE_SCOPES {
        let Some(lines) = client_store_lines(src, span) else {
            failures.push(format!(
                "{path}: 走査の範囲 {} が見つからない（改名で番犬が空振りする。\
                 CLIENT_STORE_SCOPES を直す）",
                span_name(span)
            ));
            continue;
        };
        for (line, text) in front_japanese(&lines) {
            failures.push(format!(
                "{path}:{line}: 接続まわり・置き場の断りに日本語の固定文がある = 英語表示にもそのまま出る \
                 （tako_control::Reason へバリアントを足し、日英の対を text_in に書く）: {text}"
            ));
        }
    }
    report_all(failures);
}

/// 番犬自身の検査: 印の手前で切る範囲は印の行と後ろを見ず、印が無ければ空振りとして `None`
#[test]
fn 接続まわりの範囲は印の手前で切る() {
    let src = "fn a() -> String {\n    \"接続できない\".into()\n}\n    mod deadline {\n        let _ = \"テストの文\";\n";
    let lines = client_store_lines(src, &Span::Until("    mod deadline {")).expect("印がある");
    let found: Vec<usize> = front_japanese(&lines).into_iter().map(|(l, _)| l).collect();
    assert_eq!(found, vec![2], "印より前の植えた 1 か所だけを名指す");
    assert!(client_store_lines(src, &Span::Until("mod absent {")).is_none());
}

/// tako-core の置き場の断り（`TaskRefusal`）の通し番号（網羅 match）
fn task_refusal_index(r: &TaskRefusal) -> usize {
    match r {
        TaskRefusal::EmptyTitle => 0,
        TaskRefusal::NothingToUpdate => 1,
        TaskRefusal::ClearTitle => 2,
        TaskRefusal::NotFound(_) => 3,
    }
}
const TASK_REFUSALS: usize = 4;

/// 見本と #2365 より前の固定文（`TaskStore` の操作が書いていた文）
fn task_refusal_table() -> Vec<(TaskRefusal, &'static str)> {
    vec![
        (
            TaskRefusal::EmptyTitle,
            "タイトルが空（一覧で選べないタスクは作れない）",
        ),
        (
            TaskRefusal::NothingToUpdate,
            "更新する項目が 1 つも指定されていない",
        ),
        (TaskRefusal::ClearTitle, "タイトルを空にはできない"),
        (
            TaskRefusal::NotFound("u-9".into()),
            "タスクが見つからない: u-9",
        ),
    ]
}

/// YAML の誤りの種類の通し番号（網羅 match）
fn yaml_problem_index(p: &YamlProblem) -> usize {
    match p {
        YamlProblem::Syntax => 0,
        YamlProblem::Empty => 1,
        YamlProblem::Shape => 2,
    }
}
const YAML_PROBLEMS: usize = 3;

/// 見本と #2365 より前の固定文（`load_issue::yaml_reason` の種類の文）
const YAML_PROBLEM_TABLE: [(YamlProblem, &str); YAML_PROBLEMS] = [
    (YamlProblem::Syntax, "YAML の構文が壊れている"),
    (YamlProblem::Empty, "YAML が空"),
    (YamlProblem::Shape, "YAML の形が期待と違う"),
];

#[test]
fn 置き場の_core_の断りの見本は全バリアントを持ち日英を持ち日本語は2365より前とバイト一致() {
    let refusals: Vec<TaskRefusal> = task_refusal_table().into_iter().map(|(r, _)| r).collect();
    covers_all(&refusals, task_refusal_index, TASK_REFUSALS);
    let problems: Vec<YamlProblem> = YAML_PROBLEM_TABLE.iter().map(|(p, _)| *p).collect();
    covers_all(&problems, yaml_problem_index, YAML_PROBLEMS);
    for (r, old) in task_refusal_table() {
        let debug = format!("{r:?}");
        let at = |lang| {
            where_written(
                CORE_USER_TASK_SRC,
                CORE_USER_TASK_PATH,
                "impl TaskRefusal {",
                &debug,
                lang,
            )
        };
        assert_eq!(r.text_in(Lang::Ja), old, "{debug}（{}）", at(Lang::Ja));
        bilingual_named(at, &debug, &r.text_in(Lang::Ja), &r.text_in(Lang::En));
        // 「見つからない」の読み（リモートの 404 寄せ）は見つからない系だけに日英で当たる
        for lang in [Lang::Ja, Lang::En] {
            assert_eq!(
                E::says_not_found(&r.text_in(lang)),
                matches!(r, TaskRefusal::NotFound(_)),
                "{debug} / {lang:?}"
            );
        }
    }
    for (p, old) in YAML_PROBLEM_TABLE {
        let debug = format!("{p:?}");
        let at = |lang| {
            where_written(
                LOAD_ISSUE_SRC,
                LOAD_ISSUE_PATH,
                "impl YamlProblem {",
                &debug,
                lang,
            )
        };
        assert_eq!(p.text_in(Lang::Ja), old, "{debug}（{}）", at(Lang::Ja));
        bilingual_named(at, &debug, p.text_in(Lang::Ja), p.text_in(Lang::En));
    }
}

/// 境界: パースの理由は位置の有無と A/B の素の文言でも包みと同じ言語にそろい、日本語は
/// persist.log へ流れる `yaml_error_reason`（日本語固定）と同じ文になる
#[test]
fn 置き場のパースの理由は位置の有無と素の文言でも包みと同じ言語() {
    let text = "gates: [\n  - task_id: a\n";
    let e = serde_yaml::from_str::<serde_yaml::Value>(text).expect_err("壊れている");
    let reason = YamlReason::located(&e, text);
    assert_eq!(
        reason.text_in(Lang::Ja),
        tako_core::load_issue::yaml_error_reason(&e, text),
        "日本語は persist.log へ流れる文と同じ"
    );
    let forms = [
        reason,
        YamlReason::Located {
            kind: YamlProblem::Empty,
            at: None,
        },
        YamlReason::Raw("invalid type: integer `5`, expected a sequence".into()),
    ];
    for form in forms {
        let wrapped = |lang| {
            Reason::StoreParseFailed {
                file: "user-tasks.yaml",
                reason: form.clone(),
            }
            .text_in(lang)
        };
        let en = wrapped(Lang::En);
        assert!(has_japanese(&en).is_none(), "{form:?}: {en}");
        assert!(en.starts_with("failed to parse user-tasks.yaml: "), "{en}");
        assert!(wrapped(Lang::Ja).starts_with("user-tasks.yaml のパースに失敗: "));
    }
    assert_eq!(
        YamlReason::Located {
            kind: YamlProblem::Shape,
            at: Some((2, 7)),
        }
        .text_in(Lang::En),
        "the YAML does not have the expected shape (line 2, column 7)"
    );
}

/// 境界: 起動失敗の包みは古い TAKO_PANE_ID が無ければ unset を案内せず、原因の文を言語ごとに
/// そのまま埋める（原因が改行を含んでも包みは 1 回だけ）
#[test]
fn 起動失敗の包みの境界() {
    for lang in [Lang::Ja, Lang::En] {
        let cause = Reason::OutsideTako.text_in(lang);
        let without = Reason::LaunchPaneUnavailable {
            cause: cause.clone(),
            cmd_hint: "tako master".into(),
            stale_pane: None,
        }
        .text_in(lang);
        assert!(!without.contains("unset TAKO_PANE_ID"), "{without}");
        assert!(without.contains(&cause), "{without}");
        assert!(without.contains("`tako master`"), "{without}");
        assert_eq!(without.lines().count(), 2, "{without}");
        let nested = Reason::LaunchPaneUnavailable {
            cause: "a\nb".into(),
            cmd_hint: "tako solo".into(),
            stale_pane: Some(7),
        }
        .text_in(lang);
        assert_eq!(nested.lines().count(), 4, "{nested}");
        assert!(nested.contains("TAKO_PANE_ID=7"), "{nested}");
    }
}

// ---- #2365 の続き: 全部の置き場が共有する書き出し（config_io）・remote daemon → app の接続・
// 置き場の口（settings / discovery / layout）の「データディレクトリを解決できない」 ----
//
// 書き出しの断り（`config_io::WriteError`）は (バリアント, 言語) の網羅 match。`String` を返す口
// （`atomic_write` / `atomic_write_with_backup` / `rotate_backups` / `lock_exclusive`）は日本語のまま
// = persist.log・日本語の枠の呼び手はそのまま使い、表示言語に従う枠を持つ置き場（ゲート・
// チェックポイント・人がやること・実行設定）だけが型の口（`*_typed`）を通す。
// データディレクトリの断りは 5 か所が `config_io::DataDirUnresolved` を `io::Error` に包み、表示は
// 日本語のまま（診断ログ）・利用者へ返す枠は `IoCause` で枠と同じ言語に引く。
// remote daemon → app の 9 行は `Reason`（上の表）へ移した。ここではソースを読んで、日本語の
// 固定文の書き足し・日本語の口の呼び足し・`io::Error` の素の文での包みを `file:line` で名指す

use tako_control::config_io::{DataDirUnresolved, IoCause, WriteError};

const REMOTE_SRC: &str = include_str!("../src/remote.rs");
const REMOTE_PATH: &str = "crates/tako-control/src/remote.rs";
const SETTINGS_SRC: &str = include_str!("../src/settings.rs");
const SETTINGS_PATH: &str = "crates/tako-control/src/settings.rs";
const DISCOVERY_SRC: &str = include_str!("../src/discovery.rs");
const DISCOVERY_PATH: &str = "crates/tako-control/src/discovery.rs";
const LAYOUT_FILE_SRC: &str = include_str!("../src/layout.rs");
const LAYOUT_FILE_PATH: &str = "crates/tako-control/src/layout.rs";
const RUN_CONFIGS_SRC: &str = include_str!("../src/run_configs.rs");
const RUN_CONFIGS_PATH: &str = "crates/tako-control/src/run_configs.rs";
const LSP_MANAGER_SRC: &str = include_str!("../src/lsp/manager.rs");
const LSP_MANAGER_PATH: &str = "crates/tako-control/src/lsp/manager.rs";

/// `WriteError` の通し番号（網羅 match = バリアントを足すとここがコンパイルで落ちる）
fn write_index(e: &WriteError) -> usize {
    match e {
        WriteError::NoParent(_) => 0,
        WriteError::CreateDir(_) => 1,
        WriteError::TmpWrite { .. } => 2,
        WriteError::Rename { .. } => 3,
        WriteError::BackupShift { .. } => 4,
        WriteError::BackupCreate { .. } => 5,
    }
}
const WRITE_VARIANTS: usize = 6;

/// 見本と #2365 より前の固定文（`atomic_write` / `rotate_backups` が書いていた文を見本の値で展開）
fn write_table() -> Vec<(WriteError, &'static str)> {
    vec![
        (
            WriteError::NoParent("/".into()),
            "親ディレクトリがない: /",
        ),
        (
            WriteError::CreateDir("Not a directory (os error 20)".into()),
            "ディレクトリの作成に失敗: Not a directory (os error 20)",
        ),
        (
            WriteError::TmpWrite {
                path: "/tmp/user-tasks.yaml.tmp.42.0".into(),
                error: "Permission denied (os error 13)".into(),
            },
            "一時ファイルの書き込みに失敗 (/tmp/user-tasks.yaml.tmp.42.0): Permission denied (os error 13)",
        ),
        (
            WriteError::Rename {
                from: "/tmp/a.yaml.tmp.42.0".into(),
                to: "/tmp/a.yaml".into(),
                error: "Is a directory (os error 21)".into(),
            },
            "rename に失敗 (/tmp/a.yaml.tmp.42.0 → /tmp/a.yaml): Is a directory (os error 21)",
        ),
        (
            WriteError::BackupShift {
                path: "/tmp/a.yaml.bak.1".into(),
                error: "Is a directory (os error 21)".into(),
            },
            "バックアップの繰り下げに失敗 (/tmp/a.yaml.bak.1): Is a directory (os error 21)",
        ),
        (
            WriteError::BackupCreate {
                path: "/tmp/a.yaml".into(),
                error: "Is a directory (os error 21)".into(),
            },
            "バックアップの作成に失敗 (/tmp/a.yaml): Is a directory (os error 21)",
        ),
    ]
}

#[test]
fn 書き出しの断りは全バリアントが日英を持ち日本語は2365より前の固定文とバイト一致() {
    let errors: Vec<WriteError> = write_table().into_iter().map(|(e, _)| e).collect();
    covers_all(&errors, write_index, WRITE_VARIANTS);
    for (e, old) in write_table() {
        let debug = format!("{e:?}");
        let at = |lang| {
            where_written(
                CONFIG_IO_SRC,
                CONFIG_IO_PATH,
                "impl WriteError {",
                &debug,
                lang,
            )
        };
        assert_eq!(e.text_in(Lang::Ja), old, "{debug}（{}）", at(Lang::Ja));
        bilingual_named(at, &debug, &e.text_in(Lang::Ja), &e.text_in(Lang::En));
    }
}

/// 実ファイル: 日本語で返す口（persist.log・日本語の枠の呼び手が使う）は、型の口の日本語と同じ文を
/// 返す（= 修正前と同じ文）。境界: 親が無い（空のパス）・親の途中がファイル・`.bak.1` が
/// フォルダ（作れない）・`.bak.2` がフォルダ（繰り下げられない）
#[test]
fn 書き出しの日本語の口は型の口の日本語と同じ文を返す() {
    use tako_control::config_io as io;
    let dir = std::env::temp_dir().join(format!("tako-2365-write-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("一時ディレクトリ");

    let mut seen = Vec::new();
    // 親が無い
    let typed = io::atomic_write_typed(std::path::Path::new(""), "x").expect_err("親が無い");
    assert_eq!(typed, WriteError::NoParent(String::new()));
    assert_eq!(
        io::atomic_write(std::path::Path::new(""), "x").expect_err("親が無い"),
        typed.text_in(Lang::Ja)
    );
    seen.push(typed);
    // 親の途中がファイル（フォルダを作れない）
    let blocker = dir.join("blocker");
    std::fs::write(&blocker, "x").expect("ファイル");
    let target = blocker.join("sub").join("a.yaml");
    let typed = io::atomic_write_typed(&target, "x").expect_err("作れない");
    assert!(matches!(typed, WriteError::CreateDir(_)), "{typed:?}");
    assert_eq!(
        io::atomic_write(&target, "x").expect_err("作れない"),
        typed.text_in(Lang::Ja)
    );
    seen.push(typed);
    // `.bak.1` がフォルダ（本体を複製できない）
    let path = dir.join("b.yaml");
    std::fs::write(&path, "v1").expect("本体");
    std::fs::create_dir_all(io::backup_path(&path, 1)).expect("bak.1 をフォルダに");
    let typed = io::atomic_write_with_backup_typed(&path, "v2").expect_err("複製できない");
    let WriteError::BackupCreate { path: named, .. } = &typed else {
        panic!("BackupCreate になる: {typed:?}");
    };
    assert_eq!(named, &path.display().to_string());
    assert_eq!(
        io::atomic_write_with_backup(&path, "v2").expect_err("複製できない"),
        typed.text_in(Lang::Ja)
    );
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "v1",
        "本体は書き換えない"
    );
    seen.push(typed);
    // `.bak.1` がファイルで `.bak.2` がフォルダ（繰り下げられない）
    let path = dir.join("c.yaml");
    std::fs::write(&path, "v1").expect("本体");
    std::fs::write(io::backup_path(&path, 1), "v0").expect("bak.1");
    std::fs::create_dir_all(io::backup_path(&path, 2)).expect("bak.2 をフォルダに");
    let typed = io::rotate_backups_typed(&path).expect_err("繰り下げられない");
    let WriteError::BackupShift { path: named, .. } = &typed else {
        panic!("BackupShift になる: {typed:?}");
    };
    assert_eq!(named, &io::backup_path(&path, 1).display().to_string());
    assert_eq!(
        io::rotate_backups(&path).expect_err("繰り下げられない"),
        typed.text_in(Lang::Ja)
    );
    seen.push(typed);

    for e in &seen {
        let en = e.text_in(Lang::En);
        assert!(has_japanese(&en).is_none(), "{e:?} の英語に日本語: {en}");
    }
    assert!(dir.starts_with(std::env::temp_dir()));
    let _ = std::fs::remove_dir_all(&dir);
}

/// データディレクトリの印: `io::Error` の表示（= persist.log・起動時の警告・日本語の枠）は #2365 より前と
/// バイト一致のまま、利用者へ返す枠は `IoCause` で同じ言語に引ける。素の文字列で包んだ旧形は印として
/// 読まない（5 か所が印で包んでいることは下のソースの番犬が見る）
#[test]
fn データディレクトリの印は表示が日本語のまま中身を表示言語で引ける() {
    let e = DataDirUnresolved.io_error();
    assert_eq!(e.kind(), std::io::ErrorKind::Unsupported);
    assert_eq!(e.to_string(), "データディレクトリを解決できない");
    let cause = IoCause::of(&e);
    assert_eq!(cause, IoCause::DataDirUnresolved);
    assert_eq!(cause.text_in(Lang::Ja), "データディレクトリを解決できない");
    assert_eq!(
        cause.text_in(Lang::En),
        Reason::DataDirUnresolved.text_in(Lang::En)
    );
    assert!(has_japanese(&cause.text_in(Lang::En)).is_none());
    // OS の文は言語に依らずそのまま
    let os = std::io::Error::from_raw_os_error(13);
    assert_eq!(IoCause::of(&os), IoCause::Other(os.to_string()));
    for lang in [Lang::Ja, Lang::En] {
        assert_eq!(IoCause::of(&os).text_in(lang), os.to_string());
    }
    let legacy = std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "データディレクトリを解決できない",
    );
    assert!(matches!(IoCause::of(&legacy), IoCause::Other(_)));
    // settings.json の書き出しの断りに包んでも枠と中身の言語がそろう
    assert_eq!(
        Reason::settings_save_failed(&e).text_in(Lang::Ja),
        "設定の保存に失敗: データディレクトリを解決できない"
    );
    for cause in [
        IoCause::DataDirUnresolved,
        IoCause::Other("Read-only file system (os error 30)".into()),
        IoCause::Other(String::new()),
    ] {
        let r = Reason::SaveSettingsFailed(cause.clone());
        let en = r.text_in(Lang::En);
        assert!(has_japanese(&en).is_none(), "{cause:?}: {en}");
        assert_eq!(
            en,
            format!("failed to save the settings: {}", cause.text_in(Lang::En))
        );
        assert_eq!(
            r.text_in(Lang::Ja),
            format!("設定の保存に失敗: {}", cause.text_in(Lang::Ja))
        );
    }
}

/// 表示言語に従う枠を持つ置き場の書き出し（型の口を通すべき範囲）
const TYPED_WRITE_SCOPES: &[(&str, &str, Span)] = &[
    (
        GATES_PATH,
        GATES_SRC,
        Span::Item("impl AcceptanceGateStore {"),
    ),
    (CHECKPOINTS_PATH, CHECKPOINTS_SRC, Span::Whole),
    (
        USER_TASKS_PATH,
        USER_TASKS_SRC,
        Span::Item("pub fn mutate_at<"),
    ),
    (
        RUN_CONFIGS_PATH,
        RUN_CONFIGS_SRC,
        Span::Item("pub fn update_at<"),
    ),
];

/// 日本語で返す口（型の口 `*_typed` の外側）
const JA_WRITE_CALLS: [&str; 4] = [
    "config_io::lock_exclusive(",
    "config_io::atomic_write(",
    "config_io::atomic_write_with_backup(",
    "config_io::rotate_backups(",
];

#[test]
fn 表示言語に従う置き場は書き出しと排他の日本語の口を呼ばない() {
    let mut failures = Vec::new();
    for (path, src, span) in TYPED_WRITE_SCOPES {
        let Some(lines) = client_store_lines(src, span) else {
            failures.push(format!(
                "{path}: 走査の範囲 {} が見つからない（改名で番犬が空振りする。\
                 TYPED_WRITE_SCOPES を直す）",
                span_name(span)
            ));
            continue;
        };
        for (line, code) in lines {
            if code.trim_start().starts_with("//") {
                continue;
            }
            if let Some(call) = JA_WRITE_CALLS.iter().find(|c| code.contains(*c)) {
                failures.push(format!(
                    "{path}:{line}: 表示言語に従う置き場が日本語の口 `{call}…)` を呼んでいる = 英語表示でも \
                     書き出し・排他の断りが日本語で混ざる（`*_typed` を呼んで `.to_string()` で返す）: {}",
                    code.trim()
                ));
            }
        }
    }
    report_all(failures);
}

/// 書き出し・排他の口・remote daemon → app の接続・データディレクトリの印（日本語の固定文を書かない範囲。
/// 日英の対は `text_in` の網羅 match にだけ置く）
const IO_REFUSAL_SCOPES: &[(&str, &str, Span)] = &[
    (
        CONFIG_IO_PATH,
        CONFIG_IO_SRC,
        Span::Item("pub fn lock_exclusive("),
    ),
    (
        CONFIG_IO_PATH,
        CONFIG_IO_SRC,
        Span::Item("pub fn lock_exclusive_typed("),
    ),
    (
        CONFIG_IO_PATH,
        CONFIG_IO_SRC,
        Span::Item("pub fn atomic_write("),
    ),
    (
        CONFIG_IO_PATH,
        CONFIG_IO_SRC,
        Span::Item("pub fn atomic_write_typed("),
    ),
    (
        CONFIG_IO_PATH,
        CONFIG_IO_SRC,
        Span::Item("pub fn atomic_write_with_backup("),
    ),
    (
        CONFIG_IO_PATH,
        CONFIG_IO_SRC,
        Span::Item("pub fn atomic_write_with_backup_typed("),
    ),
    (
        CONFIG_IO_PATH,
        CONFIG_IO_SRC,
        Span::Item("pub fn rotate_backups("),
    ),
    (
        CONFIG_IO_PATH,
        CONFIG_IO_SRC,
        Span::Item("pub fn rotate_backups_typed("),
    ),
    (
        CONFIG_IO_PATH,
        CONFIG_IO_SRC,
        Span::Item("impl DataDirUnresolved {"),
    ),
    (CONFIG_IO_PATH, CONFIG_IO_SRC, Span::Item("impl IoCause {")),
    (REMOTE_PATH, REMOTE_SRC, Span::Item("impl AppIpcClient {")),
    (SETTINGS_PATH, SETTINGS_SRC, Span::Item("pub fn save(")),
    (DISCOVERY_PATH, DISCOVERY_SRC, Span::Item("pub fn write(")),
    (
        DISCOVERY_PATH,
        DISCOVERY_SRC,
        Span::Item("pub fn write_instance_only("),
    ),
];

#[test]
fn 書き出しと接続と置き場の口の断りに日本語の固定文が無い() {
    let mut failures = Vec::new();
    for (path, src, span) in IO_REFUSAL_SCOPES {
        let Some(lines) = client_store_lines(src, span) else {
            failures.push(format!(
                "{path}: 走査の範囲 {} が見つからない（改名で番犬が空振りする。\
                 IO_REFUSAL_SCOPES を直す）",
                span_name(span)
            ));
            continue;
        };
        for (line, text) in front_japanese(&lines) {
            failures.push(format!(
                "{path}:{line}: 書き出し・接続・置き場の口の断りに日本語の固定文がある = 英語表示にもそのまま出る \
                 （config_io::WriteError / tako_control::Reason へバリアントを足し、日英の対を text_in に書く）: {text}"
            ));
        }
    }
    report_all(failures);
}

/// 置き場の口（settings / discovery / layout）は「データディレクトリを解決できない」を素の文字列で
/// 包まない（印 `config_io::DataDirUnresolved` で包む = 利用者へ返す枠が `IoCause` で表示言語に引ける）
#[test]
fn 置き場の口はデータディレクトリの断りを印で包む() {
    let mut failures = Vec::new();
    for (path, src) in [
        (SETTINGS_PATH, SETTINGS_SRC),
        (DISCOVERY_PATH, DISCOVERY_SRC),
        (LAYOUT_FILE_PATH, LAYOUT_FILE_SRC),
    ] {
        let lines = front_scope_lines(src, None).expect("ファイルの本体");
        for (line, code) in lines {
            if code.trim_start().starts_with("//") {
                continue;
            }
            if line_literals(code)
                .iter()
                .any(|lit| lit.contains("データディレクトリを解決できない"))
            {
                failures.push(format!(
                    "{path}:{line}: データディレクトリの断りを素の文字列で書いている = 利用者へ返す枠が \
                     表示言語で引けない（`config_io::DataDirUnresolved.io_error()` で包む）: {}",
                    code.trim()
                ));
            }
        }
    }
    report_all(failures);
}

/// settings.json の書き出しの口（#3046 で読み変え書きは `mutate` / `try_mutate` へ寄せた）
const SETTINGS_WRITE_CALLS: &[&str] = &[
    "settings::save(",
    "settings::mutate(",
    "settings::try_mutate(",
];

/// 書き出しの口の結果を同じ文の中で `e.to_string()`（= `io::Error` の日本語の表示）のまま
/// 断りへ載せている行（1 始まり）。呼び出しの括弧が閉じた所から文の終わり（`;` で閉じる行）までを見る
/// （`mutate` の閉包の本文の `;` では止まらない。#3046）。最大 80 行
fn settings_save_raw_wraps(src: &str) -> Vec<usize> {
    let lines: Vec<&str> = src.lines().collect();
    let mut out = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        if l.trim_start().starts_with("//") {
            continue;
        }
        // 呼び出しの開き括弧の位置
        let Some(open) = SETTINGS_WRITE_CALLS
            .iter()
            .filter_map(|call| l.find(call).map(|at| at + call.len() - 1))
            .min()
        else {
            continue;
        };
        let mut depth = 0i32;
        let mut closed = false;
        for (j, next) in lines.iter().enumerate().skip(i).take(80) {
            let text = if j == i { &next[open..] } else { next };
            let mut tail = if closed { Some(text) } else { None };
            if !closed {
                for (k, c) in text.char_indices() {
                    match c {
                        '(' => depth += 1,
                        ')' => {
                            depth -= 1;
                            if depth == 0 {
                                closed = true;
                                tail = Some(&text[k..]);
                                break;
                            }
                        }
                        _ => {}
                    }
                }
            }
            let Some(tail) = tail else {
                continue;
            };
            if tail.contains("e.to_string()") && !next.trim_start().starts_with("//") {
                out.push(j + 1);
            }
            if next.trim_end().ends_with(';') {
                break;
            }
        }
    }
    out
}

/// 表示言語に従う枠（`Reason::SaveSettingsFailed` / 素の `Operation` / LSP の `Note`）へ settings.json の
/// 書き出しの断りを載せるときは `IoCause::of(&e)` を通す（素の `e.to_string()` は印を日本語で出す）
#[test]
fn settings_の書き出しの断りを素の文で包まない() {
    let mut failures = Vec::new();
    for (path, src) in [
        (DISPATCH_PATH, DISPATCH_SRC),
        (LSP_MANAGER_PATH, LSP_MANAGER_SRC),
    ] {
        for line in settings_save_raw_wraps(src) {
            failures.push(format!(
                "{path}:{line}: settings.json の書き出しの断りを `e.to_string()` のまま載せている = \
                 データディレクトリの断りが英語表示でも日本語で混ざる（`Reason::settings_save_failed(&e)` か \
                 `config_io::IoCause::of(&e)` を通す）"
            ));
        }
    }
    report_all(failures);
}

/// 番犬自身の検査: 文の終わりで止まり、同じ文の中の素の包みだけを名指す
#[test]
fn settings_の書き出しの走査は文の終わりで止まる() {
    let src = "fn a() {\n    let _ = crate::settings::save(&s);\n    x.map_err(|e| e.to_string());\n    crate::settings::save(&s)\n        .map_err(|e| DispatchError::Operation(e.to_string()))?;\n    // crate::settings::save(&s).map_err(|e| e.to_string())\n}\n";
    assert_eq!(settings_save_raw_wraps(src), vec![5]);
    // #3046: 閉包の本文に `;` がある `mutate` / `try_mutate` も、括弧が閉じた後の包みを名指す
    // （閉包の中の `e.to_string()` = 別の断りは名指さない）
    let src = "fn b() {\n    crate::settings::mutate(|s| {\n        s.x = f().map_err(|e| e.to_string());\n    })\n    .map_err(|e| DispatchError::Operation(e.to_string()))?;\n    crate::settings::try_mutate(|s| s.y = 2)\n        .map_err(|e| Reason::settings_save_failed(&e).operation())??;\n}\n";
    assert_eq!(settings_save_raw_wraps(src), vec![5]);
}

// ---- #2365 の続き: dispatch の個別の断り（選択肢ダイアログ・orchestrator・設定の保存・Web・メニュー・
// 値の検証）のソースを読む番犬 ----
//
// 日英の対は上の `Reason` の表で見る。表では見えないのは、移した断りの近くへ日本語の固定文を
// **書き足す**こと（英語表示でもその 1 か所だけ日本語で返る）。2 つの形で `file:line` を名指す:
// (1) 断りを全部移した関数（[`DISPATCH_REASON_SCOPES`]）は、関数の中に日本語の固定文があれば落とす
//     （`unreachable!` / `expect` の文とコメントは見ない = 前段の番犬と同じ読み方）
// (2) 日本語の残る大きな関数（`dispatch_inner` ほか）の中で移した文（[`DISPATCH_MOVED_OLD_JA`]）は、
//     旧文の断片が dispatch の本体（`impl Reason` の表と単体テストの外）へ戻れば落とす

/// 断りを全部 `Reason` へ移した dispatch の関数（頭）。persist.log・応答の注記など日本語のまま残す文を
/// 持つ関数はここへ入れず、[`DISPATCH_MOVED_OLD_JA`] の断片で見る
const DISPATCH_REASON_SCOPES: &[&str] = &[
    // 選択肢ダイアログへの応答（`tako orchestrator respond`）とダイアログ表示中の送信
    "pub fn respond_via(",
    "fn resolve_choice_index(",
    "fn dialog_blocks_send(",
    "fn dialog_send_refusal(",
    // orchestrator
    "pub fn dispatch_orchestrator_profiles(",
    "fn find_master_pane_strict(",
    "fn finish_orchestrator_report(",
    "pub fn dispatch_orchestrator_handoff_files(",
    "fn resolve_worker_query(",
    // リモート閲覧のショートカット・メニュー
    "pub fn dispatch_remote_shortcuts(",
    "fn require_in_window_menu(",
    "fn resolve_menu_index(",
    "pub fn resolve_menu_item(",
    // 値の検証・cwd・tmux
    "fn send_paste_gate(",
    "fn dispatch_logs_read(",
    "fn git_pane_cwd(",
    "fn tmux_select_window_target(",
    "fn compute_tmux_open_lookup(",
    // #2365 の続き: ジャンプ履歴・LSP・ワークスペース横断検索
    "fn jump(",
    "pub fn lsp_goto_prepare(",
    "fn check_line_column(",
    "fn workspace_search_unavailable(",
    "fn workspace_search_prepare(",
    "fn workspace_search_roots(",
    "fn workspace_search_open(",
    "pub fn lsp_completion_prepare(",
    "pub fn lsp_hover_prepare(",
    "pub fn lsp_server_action(",
    // 変更履歴の差分・リモートフォルダ・config share・scrollback
    "fn preview_changelog_diff_prepare(",
    "fn preview_changelog_diff_land(",
    // #2961: 入れ子の `need_host` / `need_path` を外へ出し、段に分けた関数へ断りを移した
    "fn remote_folder_need_host(",
    "fn remote_folder_need_path(",
    "fn remote_folder_target_tab(",
    "fn remote_folder_close_place(",
    "fn remote_folder_push_reply(",
    "fn remote_folder_inline(",
    "pub fn dispatch_config_share(",
    "fn scrollback_target_session(",
    // コマンドカード・Code Runner
    "fn cards_unsupported(",
    "fn command_card_err(",
    "fn save_previews_before_run(",
    "fn read_file_head(",
    // 先取りの答えが無かった断り・動画・ウィンドウ
    "fn agent_preflight(",
    "fn git_conflict_for(",
    "fn tmux_open_lookup(",
    "fn require_video_preview(",
    "fn window_geometry_op(",
    // ファイルツリー・supervisor・ledger
    "fn dispatch_tree_folder(",
    "fn dispatch_orchestrator_supervisor(",
    "fn dispatch_orchestrator_ledger(",
];

/// 日本語の残る関数の中で移した断りの旧文の断片と、寄せた先のバリアント
const DISPATCH_MOVED_OLD_JA: &[(&str, &str)] = &[
    ("更新通知カードの状態を保存できない", "UpdateCardSaveFailed"),
    ("ウェルカムバナーの状態を保存できない", "WelcomeSaveFailed"),
    ("URL が空です", "UrlEmpty"),
    ("id は必須（web list", "WebShowNeedsId"),
    ("は既に dock 退避中", "WebAlreadyDocked"),
    ("to は必須（back", "WebNavigateNeedsTo"),
    ("は併用できない（全体の設定か", "NetworkWithEnabled"),
    ("は併用できない（一覧か", "AllWithEnabled"),
    ("は正の数（px）", "PositivePx"),
    ("のどれか（指定: ", "OneOfGiven"),
    ("判定する文字（check / text）", "PaneNeedsCheckText"),
    ("は 1 以上を指定する", "AtLeastOne"),
    ("auto_close は success", "AutoCloseValue"),
    (
        "（拡張子既定）は同時に使えない",
        "RunConfigPathWithDefaults",
    ),
    ("cwd が取得できない", "CwdUnavailable"),
    ("cwd が存在しない", "CwdMissing"),
    ("cols と rows の両方", "TmuxResizeShape"),
    ("は master ではない（role=", "NotMasterPane"),
    (
        "はプロファイルでもプロジェクトでもない",
        "NotProfileOrProject",
    ),
    (
        "config_dir か inherit のどちらか",
        "AccountNeedsConfigOrInherit",
    ),
    ("は登録されていない", "AccountNotRegistered"),
    ("への spawn は許可されていない", "ProjectNotAllowed"),
    ("pane または tab を指定してください", "EitherOf"),
    ("引き継ぎの材料が無い", "NoHandoffMaterial"),
    ("system prompt の保存先を作れない", "SystemPromptDirFailed"),
    ("system prompt の書き出しに失敗", "SystemPromptWriteFailed"),
    ("ホームディレクトリが取得できない", "HomeDirUnknown"),
    ("worker レジストリを読めない", "WorkerRegistryUnreadable"),
    // #2365 の続き: LSP の着地・結果（「答えがまだ無い」の内部の取り違えは日本語のまま残す）
    ("か所）の外", "ChoiceOutsideTargets"),
    ("件）の外", "ChoiceOutsideItems / ItemOutsideResults"),
    ("（応答の id）", "ItemNeedsResponseId"),
    // 変更履歴（応答の注記「git 管理外のファイル」は ReplyNote へ移した = 末尾の節で見る）
    ("変更履歴を取っている間に", "ChangelogFileChanged"),
    ("リポジトリ情報がない", "ChangelogNoRepo"),
    ("ファイルパス情報がない", "ChangelogNoPath"),
    // dispatch_inner・リモートフォルダ・コマンドの実行
    ("ソケット置き場全体を対象にする", "ServersWithSocket"),
    ("path（対象ファイル）と一緒に渡す", "RunConfigNeedsPath"),
    ("で開いているものを確認できる", "RemoteFolderNotOpen"),
    ("押し出せていない保存はありません", "NoPendingPush"),
    ("クリップボードへ書き込めない", "ClipboardNeedsGui"),
    // orchestrator（引き継ぎの起動フォルダ・コンフリクト解消）
    ("（解除は --clear-cwd）", "ProfileCwdBroken"),
    ("コンフリクトが発生していません", "NoConflict"),
    // ファイルツリーの選択（応答の注記「リモート（SSH）の行は…」は ReplyNote へ移した = 末尾の節で見る）
    ("ファイルツリーはアクティブタブ", "TreeOnlyActiveTab"),
    ("ファイルツリーが閉じている", "FileTreeClosed"),
    ("選んでいる行の上で押す", "TreePathWithKey"),
    ("ファイルツリーに見えていない行", "TreeRowNotVisible"),
    ("のいずれか（受け取った値: ", "OneOfReceived"),
    ("ファイルツリーの行を選んでいない", "TreeNoSelection"),
    // セッション再起動（persist.log の行は日本語のまま残す）
    ("省略すると下見だけを返す", "RestartModeInvalid"),
    (
        "再開コマンドを組めないのでハーネス更新しない",
        "ResumeCommandUnbuildable",
    ),
    ("再開に要るファイルを書けない", "ResumeFilesUnwritable"),
    ("を終了できなかったので建て直さない", "AgentTerminateFailed"),
];

/// [`DISPATCH_MOVED_OLD_JA`] の断片が dispatch の本体の文字列リテラルにある行（1 始まり）
fn moved_old_ja_hits(lines: &[(usize, &str)]) -> Vec<(usize, &'static str, &'static str)> {
    let mut out = Vec::new();
    for (line, code) in lines {
        for lit in line_literals(code) {
            for (fragment, variant) in DISPATCH_MOVED_OLD_JA {
                if lit.contains(fragment) {
                    out.push((*line, *fragment, *variant));
                }
            }
        }
    }
    out
}

#[test]
fn dispatch_の個別の断りを移した関数に日本語の固定文が無い() {
    let mut failures = Vec::new();
    for head in DISPATCH_REASON_SCOPES {
        let Some(lines) = front_scope_lines(DISPATCH_SRC, Some(head)) else {
            failures.push(format!(
                "{DISPATCH_PATH}: 走査の範囲 `{head}` が見つからない（関数の改名で番犬が空振りする。\
                 DISPATCH_REASON_SCOPES を直す）"
            ));
            continue;
        };
        for (line, text) in front_japanese(&lines) {
            failures.push(format!(
                "{DISPATCH_PATH}:{line}: 断りを Reason へ移した関数（`{head}`）に日本語の固定文がある = \
                 英語表示にもそのまま出る（tako_control::Reason へバリアントを足し、日英の対を text_in に書く）: {text}"
            ));
        }
    }
    report_all(failures);
}

#[test]
fn dispatch_の個別の断りの旧文が本体に戻っていない() {
    let mut failures = Vec::new();
    for (line, fragment, variant) in moved_old_ja_hits(&dispatch_code_lines()) {
        failures.push(format!(
            "{DISPATCH_PATH}:{line}: 移した断りの旧文（「{fragment}」）が日本語の固定文で戻っている = \
             英語表示にもそのまま出る（Reason::{variant} を使う）"
        ));
    }
    report_all(failures);
}

/// 番犬自身の検査: 断片は旧文に当たり、`impl Reason` の表・コメントは見ない。移した関数の範囲は
/// 頭と同じ字下げの `}` で切れる（隣の関数へはみ出さない）
#[test]
fn dispatch_の個別の断りの番犬の境界() {
    let src = r#"fn a() -> Result<(), DispatchError> {
    // 更新通知カードの状態を保存できない（コメントは見ない）
    return Err(DispatchError::Operation(format!("更新通知カードの状態を保存できない: {e}")));
}
fn b() {
    let _ = "cwd が取得できない";
}
"#;
    let lines: Vec<(usize, &str)> = src.lines().enumerate().map(|(i, l)| (i + 1, l)).collect();
    let code: Vec<(usize, &str)> = lines
        .iter()
        .copied()
        .filter(|(_, l)| !l.trim_start().starts_with("//"))
        .collect();
    let hits: Vec<(usize, &str)> = moved_old_ja_hits(&code)
        .into_iter()
        .map(|(line, _, variant)| (line, variant))
        .collect();
    assert_eq!(
        hits,
        vec![(3, "UpdateCardSaveFailed"), (6, "CwdUnavailable")]
    );
    let scoped = front_scope_lines(src, Some("fn a(")).expect("頭を引ける");
    assert_eq!(
        front_japanese(&scoped)
            .into_iter()
            .map(|(l, _)| l)
            .collect::<Vec<_>>(),
        vec![3]
    );
    // 移した関数の表と断片の表は、今の dispatch で全部当たる（改名で空振りしない）
    for head in DISPATCH_REASON_SCOPES {
        assert!(
            front_scope_lines(DISPATCH_SRC, Some(head)).is_some(),
            "{head}"
        );
    }
    // 断片は寄せた先の日本語の腕の文に含まれる（断片の書き間違いで番犬が何も見なくなるのを止める）
    let ja: Vec<String> = reason_samples().iter().map(reason_old_ja).collect();
    for (fragment, variant) in DISPATCH_MOVED_OLD_JA {
        assert!(
            ja.iter().any(|t| t.contains(fragment)),
            "断片「{fragment}」（{variant}）が Reason の日本語の文に無い"
        );
    }
    // 本体の範囲は単体テストの mod まで届く（途中の `#[cfg(test)] fn` で切れて、後ろの関数を
    // 見ずに通らない。#2365 の続き）
    let body = dispatch_code_lines();
    for head in [
        "fn dispatch_tree_selection(",
        "fn dispatch_session_restart(",
    ] {
        assert!(
            body.iter().any(|(_, l)| l.contains(head)),
            "dispatch の本体の範囲に `{head}` が入っていない"
        );
    }
}

/// 境界（#2365 の続き）: 値で腕を分けるもの（リモートフォルダの名前の有無・再開の理由の有無）を、
/// 表の見本に載せていない側も日英で見る。器の注記と「表示中のカードが無い」の読みは枠と同じ言語
#[test]
fn dispatch_の残りの断りの値で分かれる腕の境界() {
    let cases: Vec<(Reason, &str)> = vec![
        (
            Reason::RemoteFolderNotOpen(None),
            "開いていない: リモートフォルダ（`list` で開いているものを確認できる）",
        ),
        (
            Reason::ResumeCommandUnbuildable {
                pane: 5,
                error: None,
            },
            "pane 5 の再開コマンドを組めないのでハーネス更新しない: 理由不明",
        ),
    ];
    let mut failures = Vec::new();
    for (r, old) in &cases {
        let (ja, en) = (r.text_in(Lang::Ja), r.text_in(Lang::En));
        if ja != *old {
            failures.push(format!(
                "{r:?}: 日本語が #2365 より前と違う\n  want: {old}\n  got:  {ja}"
            ));
        }
        if let Some(c) = has_japanese(&en) {
            failures.push(format!("{r:?}: 英語に日本語（{c}）: {en}"));
        }
    }
    // 器を持たないペインの断りに添える注記は枠と同じ言語（日本語は reach の従来の注記そのもの）
    let vessel = Reason::NoVesselForHistory(3);
    assert!(vessel
        .text_in(Lang::Ja)
        .ends_with(&tako_control::reach::no_detached_capture_note()));
    assert!(vessel
        .text_in(Lang::En)
        .ends_with(&tako_control::reach::no_detached_capture_note_in(Lang::En)));
    assert_eq!(
        tako_control::reach::no_detached_capture_note(),
        tako_control::reach::no_detached_capture_note_in(Lang::Ja)
    );
    // 「表示中のコマンドカードが無い」の読み（リモートの 404 寄せ）は日英の両方に当たり、他には当たらない
    for lang in [Lang::Ja, Lang::En] {
        let text = Reason::NoCardOnPane.text_in(lang);
        assert!(Reason::says_no_command_card(&text), "{lang:?}: {text}");
        assert!(Reason::says_no_command_card(
            &E::Operation(text.clone()).text_in(lang)
        ));
        assert!(!Reason::says_no_command_card(
            &Reason::CardsNeedGui.text_in(lang)
        ));
    }
    report_all(failures);
}

/// 境界: 1 つのバリアントが値で腕を分けるもの（下見の案内・切り詰め・応答の案内のペイン・role の有無・
/// 一覧が空・確定を見送る理由・ショートカットの断り・書き出しの口の印・tmux のサーバー）を、表の見本に
/// 載せていない側も日英で見る。日本語は #2365 より前の文とバイト一致
#[test]
fn dispatch_の個別の断りの値で分かれる腕の境界() {
    let cases: Vec<(Reason, String)> = vec![
        (
            Reason::RespondHint {
                count: 2,
                truncated: true,
            },
            "応答するには choice に番号（1-2）を渡す（この画面はラベルが切り詰められているか説明との\
             境目が読めないのでラベル指定は受け付けない）"
                .into(),
        ),
        (
            Reason::UnnumberedDialogBlocked(ConfirmBlock::OutOfRange),
            "番号なしダイアログで選択肢の並びが採取のあいだに変わった（添字が範囲外。Enter は送らない）\
             （手動で応答してください）"
                .into(),
        ),
        (
            Reason::ChoiceNoMatch {
                choice: "x".into(),
                truncated: true,
                labels: "1. Defaul…".into(),
            },
            "「x」に一致する選択肢が無い（この画面はラベルが切り詰められているか説明との境目が読めないので、\
             ラベルでは確定できない。番号で指定する）。選択肢: 1. Defaul…"
                .into(),
        ),
        (
            Reason::DialogBlocksSend {
                kind: "permission",
                options: "1. Yes / 2. No".into(),
                pane: None,
            },
            "選択肢ダイアログ（permission）が表示中のため送信を中止した。入力欄が奪われているので、\
             テキストや Enter はダイアログのキー操作として食われる（数字なら選択が確定してしまう）。\
             選択肢: 1. Yes / 2. No。応答は `tako orchestrator respond --pane <N> --choice <番号|ラベル>`\
             （choice を省略すると構造だけ確認できる）"
                .into(),
        ),
        (
            Reason::NotMasterPane {
                pane: 7,
                role: None,
            },
            "ペイン 7 は master ではない（role=なし）。adopt は master のペインにだけ効く".into(),
        ),
        (
            Reason::NotProfileOrProject {
                name: "x".into(),
                profiles: Vec::new(),
                projects: Vec::new(),
            },
            "'x' はプロファイルでもプロジェクトでもない。\nプロファイル: （なし）\nプロジェクト: （なし）\n\
             プロジェクトを先に登録するには: tako orchestrator projects add --key x --cwd <path>"
                .into(),
        ),
        (
            Reason::UpdateCardSaveFailed(IoCause::DataDirUnresolved),
            "更新通知カードの状態を保存できない: データディレクトリを解決できない".into(),
        ),
        (
            Reason::WelcomeSaveFailed(IoCause::Other(String::new())),
            "ウェルカムバナーの状態を保存できない: ".into(),
        ),
        (
            Reason::TmuxSessionNotFound {
                session: "work".into(),
                socket: Some("tako-x".into()),
            },
            "tmux セッション work が見つからない（socket: tako-x）。対象は `tako tmux list` で確認すること"
                .into(),
        ),
    ];
    let mut failures = Vec::new();
    for (r, old) in &cases {
        let (ja, en) = (r.text_in(Lang::Ja), r.text_in(Lang::En));
        if &ja != old {
            failures.push(format!(
                "{r:?}: 日本語が #2365 より前と違う\n  want: {old}\n  got:  {ja}"
            ));
        }
        if let Some(c) = has_japanese(&en) {
            failures.push(format!("{r:?}: 英語に日本語（{c}）: {en}"));
        }
    }
    // ショートカットの断りは全種を tako-core の日英の対で引く
    for e in [
        ShortcutError::NotAbsolute,
        ShortcutError::NotFound,
        ShortcutError::NotADirectory,
        ShortcutError::TooMany,
        ShortcutError::UnknownShortcut,
        ShortcutError::Builtin,
    ] {
        let r = Reason::Shortcut(e);
        assert_eq!(r.text_in(Lang::Ja), e.message_ja());
        assert_eq!(r.text_in(Lang::En), e.message_en());
        // 「見つかりません」系も英語に ` not found` を含めない（404 寄せの読みを日英でそろえる）
        assert!(!E::says_not_found(&r.text_in(Lang::Ja)));
        assert!(!E::says_not_found(&r.text_in(Lang::En)));
    }
    // 引き継ぎの材料が無い断りの書式（雛形）は枠と同じ言語
    let handoff = Reason::NoHandoffMaterial {
        projects_dir: "/tmp/h".into(),
        memo_path: "/tmp/m.md".into(),
    };
    assert!(handoff
        .text_in(Lang::En)
        .ends_with(&tako_core::handoff::project_handoff_template_in(
            Lang::En,
            "<project-key>"
        )));
    // tmux の既定サーバーの日本語は tako-core の表示（`socket_label`）と同じ文
    let default_server = Reason::TmuxSessionNotFound {
        session: "w".into(),
        socket: None,
    };
    assert!(default_server
        .text_in(Lang::Ja)
        .contains(&tako_core::tmux::socket_label(None)));
    report_all(failures);
}

// ---- #2365 の続き: orchestrator の設定ファイル（projects / accounts / profiles）の読み書きと
// エージェント名の検証の断り（`orchestrator::ConfigError`） ----
//
// 断りの文は `ConfigError::text_in` の (バリアント, 言語) の網羅 match の 1 か所。従来の `String` の口
// （`ProjectsConfig::load` ほか）は日本語のまま = `tako master` の起動の流れ・persist.log・日本語の枠の
// 呼び手はそのまま使い、断りを表示言語で返す dispatch（projects / profiles / accounts / adopt /
// 引き継ぎ / spawn / コンフリクト解消）だけが型の口（`*_typed`）を通す。ここでは
// (1) 全バリアントの日英と旧文のバイト一致、(2) 口の本体に日本語の固定文を書き足していないこと、
// (3) dispatch の対象の関数が日本語の口を呼んで断りに載せていないことを `file:line` で名指す

use tako_control::orchestrator::{
    AccountKeep, CallerLaunch, ConfigError, ConfigFile, OneMClear, ProfileFallback, ProfileKind,
    Quarantine, UnreadableCause, UnreadableProfile, WorkerAgent,
};

const ORCH_MOD_SRC: &str = include_str!("../src/orchestrator/mod.rs");
const ORCH_MOD_PATH: &str = "crates/tako-control/src/orchestrator/mod.rs";
const ORCH_AGENT_SRC: &str = include_str!("../src/orchestrator/agent.rs");
const ORCH_AGENT_PATH: &str = "crates/tako-control/src/orchestrator/agent.rs";
const CONFIG_ERROR_SRC: &str = include_str!("../src/orchestrator/config_error.rs");
const CONFIG_ERROR_PATH: &str = "crates/tako-control/src/orchestrator/config_error.rs";
const LEDGER_SRC: &str = include_str!("../src/orchestrator/ledger.rs");
const LEDGER_PATH: &str = "crates/tako-control/src/orchestrator/ledger.rs";
const HANDOFF_STORE_SRC: &str = include_str!("../src/orchestrator/handoff_store.rs");
const HANDOFF_STORE_PATH: &str = "crates/tako-control/src/orchestrator/handoff_store.rs";

/// `ConfigError` の通し番号（網羅 match = バリアントを足すとここがコンパイルで落ちる）
fn config_error_index(e: &ConfigError) -> usize {
    match e {
        ConfigError::HomeUnresolved => 0,
        ConfigError::Read { .. } => 1,
        ConfigError::Parse { .. } => 2,
        ConfigError::Serialize(_) => 3,
        ConfigError::Lock(_) => 4,
        ConfigError::Write(_) => 5,
        ConfigError::CreateDir(_) => 6,
        ConfigError::CreateProfilesDir(_) => 7,
        ConfigError::WriteDefaultProfile(_) => 8,
        ConfigError::ListProfiles(_) => 9,
        ConfigError::DeleteProfile(_) => 10,
        ConfigError::ProfileNotFound { .. } => 11,
        ConfigError::ProfileExists { .. } => 12,
        ConfigError::DefaultProfileUndeletable(_) => 13,
        ConfigError::InvalidKind(_) => 14,
        ConfigError::ProfileNameEmpty => 15,
        ConfigError::ProfileNameLeadingDot(_) => 16,
        ConfigError::ProfileNameLeadingDash(_) => 17,
        ConfigError::ProfileNameBadChar(_) => 18,
        ConfigError::AccountNotFound(_) => 19,
        ConfigError::AccountInheritWithDir(_) => 20,
        ConfigError::AccountNoConfigDir(_) => 21,
        ConfigError::ProjectNotFound(_) => 22,
        ConfigError::ProjectCwdMissing(_) => 23,
        ConfigError::UnknownAgent(_) => 24,
        ConfigError::MasterAgentUnsupported(_) => 25,
        ConfigError::ProfileMasterAgent(_) => 26,
        ConfigError::ProfileWorkerAgent(_) => 27,
        ConfigError::ProfileCwdMissing { .. } => 28,
        ConfigError::ProfileProjectsUnregistered(_) => 29,
        ConfigError::ProfileEnvReserved(_) => 30,
        ConfigError::CtxThresholdOutOfRange(_) => 31,
        // #2365 の続き: 委任台帳（ledger.yaml）と引き継ぎファイルの書き込み
        ConfigError::LedgerEntryNotFound(_) => 32,
        ConfigError::LedgerOutcomeInvalid(_) => 33,
        ConfigError::HandoffKeyUnusable(_) => 34,
        ConfigError::HandoffDirCreate { .. } => 35,
        // #2365 の続き: 読めないプロファイルの理由（#2256 の系統）
        ConfigError::ProfileUnreadable(_) => 36,
        ConfigError::ProjectProfileNotInherited { .. } => 37,
        ConfigError::ProjectProfileMissing { .. } => 38,
        // #2365 の続き: 専用プロファイルを作らなかった理由（`ProfileGen::Skipped`）
        ConfigError::AutoProfileLegacy => 39,
        ConfigError::ProjectKeyNotProfileName(_) => 40,
        // #2365 の続き: 引き継ぎファイルの移行で原本を退避できない理由（`handoff_store::archive_original`）
        ConfigError::HandoffArchiveDirCreate { .. } => 41,
        ConfigError::HandoffArchiveWrite(_) => 42,
        ConfigError::HandoffArchiveFull => 43,
    }
}
const CONFIG_ERROR_VARIANTS: usize = 44;

/// 見本と #2365 より前の固定文（`orchestrator` の口が書いていた文を見本の値で展開）
fn config_error_table() -> Vec<(ConfigError, &'static str)> {
    let yaml = YamlReason::Located {
        kind: YamlProblem::Syntax,
        at: Some((1, 11)),
    };
    let unknown = || ConfigError::UnknownAgent("gpt".into());
    vec![
        (ConfigError::HomeUnresolved, "ホームディレクトリが取得できない"),
        (
            ConfigError::Read {
                file: ConfigFile::Projects,
                error: "Permission denied (os error 13)".into(),
            },
            "projects.yaml の読み取りに失敗: Permission denied (os error 13)",
        ),
        (
            ConfigError::Read {
                file: ConfigFile::Accounts,
                error: "Permission denied (os error 13)".into(),
            },
            "accounts.yaml の読み取りに失敗: Permission denied (os error 13)",
        ),
        (
            ConfigError::Read {
                file: ConfigFile::Profile,
                error: "Is a directory (os error 21)".into(),
            },
            "プロファイルの読み取りに失敗: Is a directory (os error 21)",
        ),
        (
            ConfigError::Parse {
                file: ConfigFile::Projects,
                reason: yaml.clone(),
            },
            "projects.yaml のパースに失敗: YAML の構文が壊れている（1 行 11 列）",
        ),
        (
            ConfigError::Parse {
                file: ConfigFile::Accounts,
                reason: yaml.clone(),
            },
            "accounts.yaml のパースに失敗: YAML の構文が壊れている（1 行 11 列）",
        ),
        (
            ConfigError::Parse {
                file: ConfigFile::Profile,
                reason: YamlReason::Located {
                    kind: YamlProblem::Shape,
                    at: None,
                },
            },
            "プロファイルのパースに失敗: YAML の形が期待と違う",
        ),
        // #2365 の続き: 委任台帳（`ledger.rs` が書いていた文）
        (
            ConfigError::Read {
                file: ConfigFile::Ledger,
                error: "Permission denied (os error 13)".into(),
            },
            "ledger.yaml の読み取りに失敗: Permission denied (os error 13)",
        ),
        (
            ConfigError::Parse {
                file: ConfigFile::Ledger,
                reason: yaml.clone(),
            },
            "ledger.yaml のパースに失敗: YAML の構文が壊れている（1 行 11 列）",
        ),
        (
            ConfigError::LedgerEntryNotFound("spawn_9".into()),
            "エントリ 'spawn_9' が見つからない",
        ),
        (
            ConfigError::LedgerOutcomeInvalid("bogus".into()),
            "不正な outcome 'bogus'。使用可能: pass, rework, fail",
        ),
        // 引き継ぎファイルの書き込み（`handoff_store.rs` が書いていた文）
        (
            ConfigError::HandoffKeyUnusable("../x".into()),
            "プロジェクトキーがファイル名として使えない: ../x",
        ),
        (
            ConfigError::HandoffDirCreate {
                dir: "/x/handoff/projects".into(),
                error: "Not a directory (os error 20)".into(),
            },
            "引き継ぎの置き場を作れない: /x/handoff/projects (Not a directory (os error 20))",
        ),
        (
            ConfigError::Serialize("x".into()),
            "YAML のシリアライズに失敗: x",
        ),
        (
            ConfigError::Lock(LockError::Open {
                path: "/tmp/p.yaml.lock".into(),
                error: "Is a directory (os error 21)".into(),
            }),
            "ロックファイルを開けない (/tmp/p.yaml.lock): Is a directory (os error 21)",
        ),
        (
            ConfigError::Write(WriteError::NoParent("/".into())),
            "親ディレクトリがない: /",
        ),
        (
            ConfigError::CreateDir("Not a directory (os error 20)".into()),
            "ディレクトリの作成に失敗: Not a directory (os error 20)",
        ),
        (
            ConfigError::CreateProfilesDir("Not a directory (os error 20)".into()),
            "profiles ディレクトリの作成に失敗: Not a directory (os error 20)",
        ),
        (
            ConfigError::WriteDefaultProfile("Permission denied (os error 13)".into()),
            "default.yaml の書き込みに失敗: Permission denied (os error 13)",
        ),
        (
            ConfigError::ListProfiles("Permission denied (os error 13)".into()),
            "プロファイルディレクトリの読み取りに失敗: Permission denied (os error 13)",
        ),
        (
            ConfigError::DeleteProfile("Permission denied (os error 13)".into()),
            "プロファイルの削除に失敗: Permission denied (os error 13)",
        ),
        (
            ConfigError::ProfileNotFound {
                kind: None,
                name: "p".into(),
                path: "/tmp/profiles/p.yaml".into(),
            },
            "プロファイル 'p' が見つからない: /tmp/profiles/p.yaml",
        ),
        (
            ConfigError::ProfileNotFound {
                kind: Some(ProfileKind::Master),
                name: "p".into(),
                path: "/tmp/profiles/p.yaml".into(),
            },
            "master プロファイル 'p' が見つからない: /tmp/profiles/p.yaml",
        ),
        (
            ConfigError::ProfileNotFound {
                kind: Some(ProfileKind::Solo),
                name: "p".into(),
                path: "/tmp/solo-profiles/p.yaml".into(),
            },
            "solo プロファイル 'p' が見つからない: /tmp/solo-profiles/p.yaml",
        ),
        (
            ConfigError::ProfileExists {
                kind: ProfileKind::Master,
                name: "p".into(),
            },
            "master プロファイル 'p' は既に存在する（上書きするなら set を使う）",
        ),
        (
            ConfigError::DefaultProfileUndeletable(ProfileKind::Master),
            "既定プロファイル 'default' は削除できない（tako master が参照する）",
        ),
        (
            ConfigError::DefaultProfileUndeletable(ProfileKind::Solo),
            "既定プロファイル 'default' は削除できない（tako solo が参照する）",
        ),
        (
            ConfigError::InvalidKind("bogus".into()),
            "kind が不正: 'bogus'（master / solo）",
        ),
        (ConfigError::ProfileNameEmpty, "プロファイル名が空"),
        (
            ConfigError::ProfileNameLeadingDot("..".into()),
            "プロファイル名は '.' で始められない: '..'",
        ),
        (
            ConfigError::ProfileNameLeadingDash("-x".into()),
            "プロファイル名は '-' で始められない（起動コマンドのオプションと紛れる）: '-x'",
        ),
        (
            ConfigError::ProfileNameBadChar('/'),
            "プロファイル名に使えない文字が含まれる: '/'（英数字と - _ . のみ）",
        ),
        (
            ConfigError::AccountNotFound("a".into()),
            "アカウント 'a' が accounts.yaml に見つからない",
        ),
        (
            ConfigError::AccountInheritWithDir("a".into()),
            "アカウント 'a' は inherit: true と config_dir を同時に指定している\
             （既定の資格情報を使うなら config_dir を消す）",
        ),
        (
            ConfigError::AccountNoConfigDir("a".into()),
            "アカウント 'a' に config_dir が無い\
             （別 config dir なら config_dir を、既定の資格情報なら inherit: true を指定する）",
        ),
        (
            ConfigError::ProjectNotFound("k".into()),
            "プロジェクト 'k' が projects.yaml に見つからない",
        ),
        (
            ConfigError::ProjectCwdMissing("/x/k".into()),
            "cwd が存在しない: /x/k",
        ),
        (
            unknown(),
            "未対応のエージェント種別 'gpt'（対応: claude / codex / agy）",
        ),
        (
            ConfigError::MasterAgentUnsupported(WorkerAgent::Agy),
            "agy は master 非対応（master は claude / codex のみ。worker としては利用可能）",
        ),
        (
            ConfigError::ProfileMasterAgent(Box::new(unknown())),
            "プロファイルの master_agent が不正: 未対応のエージェント種別 'gpt'（対応: claude / codex / agy）",
        ),
        (
            ConfigError::ProfileMasterAgent(Box::new(ConfigError::MasterAgentUnsupported(
                WorkerAgent::Agy,
            ))),
            "プロファイルの master_agent が不正: agy は master 非対応（master は claude / codex のみ。worker としては利用可能）",
        ),
        (
            ConfigError::ProfileWorkerAgent(Box::new(unknown())),
            "プロファイルの worker_agent が不正: 未対応のエージェント種別 'gpt'（対応: claude / codex / agy）",
        ),
        (
            ConfigError::ProfileCwdMissing {
                expanded: "/h/x".into(),
                raw: "~/x".into(),
            },
            "プロファイルの cwd が存在しない: /h/x（元の指定: ~/x）",
        ),
        (
            ConfigError::ProfileProjectsUnregistered(vec!["a".into(), "b".into()]),
            "プロファイルの projects に projects.yaml に未登録のキーがある: a, b",
        ),
        (
            ConfigError::ProfileEnvReserved(vec!["TAKO_SOCKET".into(), "TAKO_TOKEN".into()]),
            "プロファイルの env に tako 内部変数が含まれている（上書き禁止）: TAKO_SOCKET, TAKO_TOKEN",
        ),
        (
            ConfigError::CtxThresholdOutOfRange(10),
            "ctx_threshold は 50〜60 の範囲で指定する: 10",
        ),
        // #2365 の続き: 読めないプロファイルの理由（`orchestrator/mod.rs` の `profile_base_at` /
        // `check_project_profile_base` / `not_inherited_reason` と `master_launch::load_profile_in` が
        // 書いていた文。原因 2 種 × 退避の 3 通り）
        (
            ConfigError::ProfileUnreadable(unreadable(
                UnreadableCause::Parse(yaml.clone()),
                Some(Quarantine::Moved("/x/default.yaml.unreadable.bak".into())),
            )),
            "/x/default.yaml を読めない（YAML の構文が壊れている（1 行 11 列））。\
             中身は /x/default.yaml.unreadable.bak に退避した",
        ),
        (
            ConfigError::ProfileUnreadable(unreadable(
                UnreadableCause::Read("stream did not contain valid UTF-8".into()),
                Some(Quarantine::Failed),
            )),
            "/x/default.yaml を読めない（読み取りに失敗: stream did not contain valid UTF-8）。\
             退避はできなかったが default.yaml そのものには触っていない",
        ),
        (
            ConfigError::ProfileUnreadable(unreadable(
                UnreadableCause::Read("Permission denied (os error 13)".into()),
                None,
            )),
            "/x/default.yaml を読めない（読み取りに失敗: Permission denied (os error 13)）",
        ),
        (
            not_inherited(),
            "/x/default.yaml を読めない（読み取りに失敗: Permission denied (os error 13)）。\
             default を継承できないので専用プロファイル 'k' は作らなかった\
             （組み込み既定で作ると個人ルール・モデルが抜けたまま残る）。\
             default.yaml を直すと tako migrate run（GUI の次の起動でも自動）で作られる",
        ),
        (
            ConfigError::ProjectProfileMissing {
                not_found: Box::new(ConfigError::ProfileNotFound {
                    kind: None,
                    name: "k".into(),
                    path: "/x/k.yaml".into(),
                }),
                why: Box::new(not_inherited()),
            },
            "プロファイル 'k' が見つからない: /x/k.yaml。\
             /x/default.yaml を読めない（読み取りに失敗: Permission denied (os error 13)）。\
             default を継承できないので専用プロファイル 'k' は作らなかった\
             （組み込み既定で作ると個人ルール・モデルが抜けたまま残る）。\
             default.yaml を直すと tako migrate run（GUI の次の起動でも自動）で作られる",
        ),
        // `ensure_project_profile` が `format!` / 固定文で組んでいた `Skipped` の理由（#2365 の続き）
        (
            ConfigError::AutoProfileLegacy,
            "TAKO_1453_LEGACY=1 のため自動生成しない",
        ),
        (
            ConfigError::ProjectKeyNotProfileName(Box::new(ConfigError::ProfileNameBadChar('@'))),
            "プロジェクトキーをプロファイル名にできない: \
             プロファイル名に使えない文字が含まれる: '@'（英数字と - _ . のみ）",
        ),
        // `handoff_store::archive_original` が `format!` / 固定文で組んでいた退避の断り（#2365 の続き）
        (
            ConfigError::HandoffArchiveDirCreate {
                dir: "/tmp/tako-x/handoff/archive".into(),
                error: "Permission denied (os error 13)".into(),
            },
            "退避先を作れない: /tmp/tako-x/handoff/archive (Permission denied (os error 13))",
        ),
        (
            ConfigError::HandoffArchiveWrite("No space left on device (os error 28)".into()),
            "退避に失敗: No space left on device (os error 28)",
        ),
        (ConfigError::HandoffArchiveFull, "退避先の連番が埋まっている"),
    ]
}

/// 読めないプロファイルの理由の見本（`/x/default.yaml`）
fn unreadable(cause: UnreadableCause, quarantine: Option<Quarantine>) -> UnreadableProfile {
    UnreadableProfile {
        path: "/x/default.yaml".into(),
        cause,
        quarantine,
    }
}

/// #1825 の「作らなかった」の見本（読むだけの経路の理由 = 退避の文なし）
fn not_inherited() -> ConfigError {
    ConfigError::ProjectProfileNotInherited {
        key: "k".into(),
        why: Box::new(ConfigError::ProfileUnreadable(unreadable(
            UnreadableCause::Read("Permission denied (os error 13)".into()),
            None,
        ))),
    }
}

#[test]
fn orchestrator_の設定の断りは全バリアントが日英を持ち日本語は2365より前の固定文とバイト一致() {
    let table = config_error_table();
    let samples: Vec<ConfigError> = table.iter().map(|(e, _)| e.clone()).collect();
    covers_every(
        &samples,
        config_error_index,
        CONFIG_ERROR_VARIANTS,
        "ConfigError",
    );
    let mut failures = Vec::new();
    for (e, old) in &table {
        let (ja, en) = (e.text_in(Lang::Ja), e.text_in(Lang::En));
        // 落ちたときは日英の対を書いた行（`file:line`）を添える
        let debug = format!("{e:?}");
        let at = |lang| {
            where_written(
                CONFIG_ERROR_SRC,
                CONFIG_ERROR_PATH,
                "impl ConfigError {",
                &debug,
                lang,
            )
        };
        if ja != *old {
            failures.push(format!(
                "{e:?}: 日本語が #2365 より前と違う（{}）\n  want: {old}\n  got:  {ja}",
                at(Lang::Ja)
            ));
        }
        if let Some(c) = has_japanese(&en) {
            failures.push(format!(
                "{e:?}: 英語に日本語（{c}）が混ざる（{}）: {en}",
                at(Lang::En)
            ));
        }
        if ja == en {
            failures.push(format!(
                "{e:?}: 日英が同じ文（英語の書き忘れ。{}）: {en}",
                at(Lang::En)
            ));
        }
        // 日本語の口が使う文は日本語の文そのもの
        if e.clone().into_ja() != ja {
            failures.push(format!("{e:?}: into_ja が text_in(Ja) と違う"));
        }
    }
    report_all(failures);
}

/// 「見つからない」系は英語にも ` not found` を含む（リモートの HTTP 層が 404 へ寄せる判定を日英でそろえる）。
/// 包み（`ProfileMasterAgent` ほか）の枠は表示言語で、中身も同じ言語になる
#[test]
fn orchestrator_の設定の断りの見つからないの読みと包みの言語() {
    for e in [
        ConfigError::ProfileNotFound {
            kind: Some(ProfileKind::Solo),
            name: "p".into(),
            path: "/tmp/p.yaml".into(),
        },
        ConfigError::ProfileNotFound {
            kind: None,
            name: "p".into(),
            path: "/tmp/p.yaml".into(),
        },
        ConfigError::AccountNotFound("a".into()),
        ConfigError::ProjectNotFound("k".into()),
        ConfigError::LedgerEntryNotFound("spawn_9".into()),
    ] {
        for lang in [Lang::Ja, Lang::En] {
            let text = e.text_in(lang);
            assert!(E::says_not_found(&text), "{lang:?}: {text}");
        }
    }
    let wrapped = ConfigError::ProfileWorkerAgent(Box::new(ConfigError::UnknownAgent("x".into())));
    assert_eq!(
        wrapped.text_in(Lang::En),
        "invalid worker_agent in the profile: unsupported agent kind 'x' (supported: claude / codex / agy)"
    );
    // dispatch へ載せる口は枠（invalid parameter:）と中身を同じ言語で組む
    assert_eq!(
        E::InvalidParams(wrapped.text_in(Lang::En)).text_in(Lang::En),
        "invalid parameter: invalid worker_agent in the profile: unsupported agent kind 'x' \
         (supported: claude / codex / agy)"
    );
}

/// 型の口と、それを日本語で包む従来の口の本体（日本語の固定文を書かない範囲。文は `ConfigError` にだけ置く）
const CONFIG_REFUSAL_SCOPES: &[(&str, &str, Span)] = &[
    (
        ORCH_MOD_PATH,
        ORCH_MOD_SRC,
        Span::Item("impl AccountsConfig {"),
    ),
    (ORCH_MOD_PATH, ORCH_MOD_SRC, Span::Item("fn resolve_entry(")),
    (
        ORCH_MOD_PATH,
        ORCH_MOD_SRC,
        Span::Item("impl ProjectsConfig {"),
    ),
    (
        ORCH_MOD_PATH,
        ORCH_MOD_SRC,
        Span::Item("    pub fn resolve_master_agent_typed("),
    ),
    (
        ORCH_MOD_PATH,
        ORCH_MOD_SRC,
        Span::Item("    pub fn resolve_worker_agent_typed("),
    ),
    (
        ORCH_MOD_PATH,
        ORCH_MOD_SRC,
        Span::Item("    pub fn resolve_cwd_typed(&self) ->"),
    ),
    (
        ORCH_MOD_PATH,
        ORCH_MOD_SRC,
        Span::Item("    pub fn validate_projects_with("),
    ),
    (
        ORCH_MOD_PATH,
        ORCH_MOD_SRC,
        Span::Item("    pub fn validate_env_typed("),
    ),
    (
        ORCH_MOD_PATH,
        ORCH_MOD_SRC,
        Span::Item("    pub fn resolve_master_account_typed("),
    ),
    (
        ORCH_MOD_PATH,
        ORCH_MOD_SRC,
        Span::Item("    pub fn resolved_env_plan_for_master_typed("),
    ),
    (
        ORCH_MOD_PATH,
        ORCH_MOD_SRC,
        Span::Item("    pub fn load_typed(name: &str)"),
    ),
    (
        ORCH_MOD_PATH,
        ORCH_MOD_SRC,
        Span::Item("    pub fn save(&self, name: &str)"),
    ),
    (
        ORCH_MOD_PATH,
        ORCH_MOD_SRC,
        Span::Item("    pub fn mutate_named<"),
    ),
    (
        ORCH_MOD_PATH,
        ORCH_MOD_SRC,
        Span::Item("    pub fn mutate_named_typed<"),
    ),
    (
        ORCH_MOD_PATH,
        ORCH_MOD_SRC,
        Span::Item("pub fn build_master_cmd_typed("),
    ),
    (
        ORCH_MOD_PATH,
        ORCH_MOD_SRC,
        Span::Item("pub fn build_master_cmd_in_typed("),
    ),
    // 委任台帳（台帳の中身の集計・spawn の自動記録の task_type の検証は断りの外 = 走査しない）
    (LEDGER_PATH, LEDGER_SRC, Span::Item("impl Ledger {")),
    (
        LEDGER_PATH,
        LEDGER_SRC,
        Span::Item("pub fn record_model_actual("),
    ),
    (
        LEDGER_PATH,
        LEDGER_SRC,
        Span::Item("fn validate_outcome_typed("),
    ),
    (
        LEDGER_PATH,
        LEDGER_SRC,
        Span::Item("pub fn record_outcome_typed("),
    ),
    (
        LEDGER_PATH,
        LEDGER_SRC,
        Span::Item("pub fn amend_entry_typed("),
    ),
    // 引き継ぎファイルの書き込み（自動移行の persist.log の文は外す）
    (
        HANDOFF_STORE_PATH,
        HANDOFF_STORE_SRC,
        Span::Item("pub fn write_project_handoff_typed("),
    ),
    (
        HANDOFF_STORE_PATH,
        HANDOFF_STORE_SRC,
        Span::Item("pub fn write_profile_memo_typed("),
    ),
    (
        HANDOFF_STORE_PATH,
        HANDOFF_STORE_SRC,
        Span::Item("fn write_file_typed("),
    ),
    // 引き継ぎファイルの移行で原本を退避する口（#2365 の続き）
    (
        HANDOFF_STORE_PATH,
        HANDOFF_STORE_SRC,
        Span::Item("fn archive_original("),
    ),
    (
        ORCH_MOD_PATH,
        ORCH_MOD_SRC,
        Span::Item("    pub fn load_from_or_default_typed("),
    ),
    (
        ORCH_MOD_PATH,
        ORCH_MOD_SRC,
        Span::Item("pub fn ensure_solo_defaults_typed("),
    ),
    (
        ORCH_MOD_PATH,
        ORCH_MOD_SRC,
        Span::Item("fn solo_profile_path("),
    ),
    (
        ORCH_MOD_PATH,
        ORCH_MOD_SRC,
        Span::Item("pub fn load_solo_profile("),
    ),
    (
        ORCH_MOD_PATH,
        ORCH_MOD_SRC,
        Span::Item("fn read_profile_file("),
    ),
    (
        ORCH_MOD_PATH,
        ORCH_MOD_SRC,
        Span::Item("fn write_profile_file("),
    ),
    (
        ORCH_MOD_PATH,
        ORCH_MOD_SRC,
        Span::Item("fn mutate_profile_at<"),
    ),
    (
        ORCH_MOD_PATH,
        ORCH_MOD_SRC,
        Span::Item("pub fn validate_master_agent_typed("),
    ),
    (ORCH_MOD_PATH, ORCH_MOD_SRC, Span::Item("fn profile_path(")),
    (
        ORCH_MOD_PATH,
        ORCH_MOD_SRC,
        Span::Item("impl ProfileKind {"),
    ),
    (
        ORCH_MOD_PATH,
        ORCH_MOD_SRC,
        Span::Item("pub fn validate_profile_name_typed("),
    ),
    (
        ORCH_MOD_PATH,
        ORCH_MOD_SRC,
        Span::Item("pub fn list_profiles_of_typed("),
    ),
    (
        ORCH_MOD_PATH,
        ORCH_MOD_SRC,
        Span::Item("pub fn load_profile_of_typed("),
    ),
    (
        ORCH_MOD_PATH,
        ORCH_MOD_SRC,
        Span::Item("pub fn mutate_profile_of_typed<"),
    ),
    (
        ORCH_MOD_PATH,
        ORCH_MOD_SRC,
        Span::Item("pub fn create_profile_of_typed("),
    ),
    (
        ORCH_MOD_PATH,
        ORCH_MOD_SRC,
        Span::Item("pub fn create_profile_at("),
    ),
    (
        ORCH_MOD_PATH,
        ORCH_MOD_SRC,
        Span::Item("pub fn delete_profile_of_typed("),
    ),
    (
        ORCH_MOD_PATH,
        ORCH_MOD_SRC,
        Span::Item("pub fn delete_profile_at("),
    ),
    (
        ORCH_MOD_PATH,
        ORCH_MOD_SRC,
        Span::Item("pub fn ensure_defaults_typed() ->"),
    ),
    // #2365 の続き: 読めないプロファイルの理由（#2256 の系統）を組む口。文は `ConfigError` /
    // `UnreadableProfile` / `ProfileFallback` の 1 か所にだけ置く
    (
        ORCH_MOD_PATH,
        ORCH_MOD_SRC,
        Span::Item("pub fn project_profile_base() ->"),
    ),
    (
        ORCH_MOD_PATH,
        ORCH_MOD_SRC,
        Span::Item("pub fn profile_base_at("),
    ),
    (ORCH_MOD_PATH, ORCH_MOD_SRC, Span::Item("fn unreadable_at(")),
    (
        ORCH_MOD_PATH,
        ORCH_MOD_SRC,
        Span::Item("fn read_profile_base_at("),
    ),
    (
        ORCH_MOD_PATH,
        ORCH_MOD_SRC,
        Span::Item("pub fn check_project_profile_base("),
    ),
    (
        ORCH_MOD_PATH,
        ORCH_MOD_SRC,
        Span::Item("pub fn read_for_judgment("),
    ),
    (
        ORCH_MOD_PATH,
        ORCH_MOD_SRC,
        Span::Item("fn load_for_display_at("),
    ),
    (
        ORCH_MOD_PATH,
        ORCH_MOD_SRC,
        Span::Item("fn not_inherited_reason("),
    ),
    (
        ORCH_MOD_PATH,
        ORCH_MOD_SRC,
        Span::Item("fn missing_project_profile_reason_from("),
    ),
    // #2365 の続き: 専用プロファイルを作らなかった理由（`ProfileGen::Skipped`）を組む口
    (
        ORCH_MOD_PATH,
        ORCH_MOD_SRC,
        Span::Item("pub fn ensure_project_profile("),
    ),
    (
        MASTER_LAUNCH_PATH,
        MASTER_LAUNCH_SRC,
        Span::Item("pub fn load_profile_in("),
    ),
    (
        MASTER_LAUNCH_PATH,
        MASTER_LAUNCH_SRC,
        Span::Item("pub fn load_solo_in("),
    ),
    (
        MASTER_LAUNCH_PATH,
        MASTER_LAUNCH_SRC,
        Span::Item("pub fn load_caller_profile("),
    ),
    (
        MASTER_LAUNCH_PATH,
        MASTER_LAUNCH_SRC,
        Span::Item("pub fn load_default_at("),
    ),
    (GUIDE_PATH, GUIDE_SRC, Span::Item("pub fn json(")),
    (
        DIAGNOSTICS_PATH,
        DIAGNOSTICS_SRC,
        Span::Item("fn profiles_item(lang: Lang)"),
    ),
    (
        ORCH_AGENT_PATH,
        ORCH_AGENT_SRC,
        Span::Item("    pub fn parse_typed("),
    ),
    (
        CONFIG_ERROR_PATH,
        CONFIG_ERROR_SRC,
        Span::Item("    pub fn into_ja("),
    ),
    (
        CONFIG_ERROR_PATH,
        CONFIG_ERROR_SRC,
        Span::Item("    pub fn invalid("),
    ),
    (
        CONFIG_ERROR_PATH,
        CONFIG_ERROR_SRC,
        Span::Item("    pub fn operation("),
    ),
];

#[test]
fn orchestrator_の設定の口の本体に日本語の固定文が無い() {
    let mut failures = Vec::new();
    for (path, src, span) in CONFIG_REFUSAL_SCOPES {
        let Some(lines) = client_store_lines(src, span) else {
            failures.push(format!(
                "{path}: 走査の範囲 {} が見つからない（改名で番犬が空振りする。\
                 CONFIG_REFUSAL_SCOPES を直す）",
                span_name(span)
            ));
            continue;
        };
        for (line, text) in front_japanese(&lines) {
            failures.push(format!(
                "{path}:{line}: orchestrator の設定の口に日本語の固定文がある = 英語表示にもそのまま出る \
                 （orchestrator::ConfigError へバリアントを足し、日英の対を text_in に書く）: {text}"
            ));
        }
    }
    report_all(failures);
}

/// 断りを表示言語で返す dispatch の関数（orchestrator の設定を読み書きする所）
const CONFIG_DISPATCH_SCOPES: &[&str] = &[
    "pub fn dispatch_orchestrator_projects(",
    "pub fn dispatch_orchestrator_projects_mcp(",
    "fn dispatch_orchestrator_adopt(",
    "pub fn dispatch_orchestrator_profiles(",
    "pub fn dispatch_orchestrator_accounts(",
    "fn dispatch_orchestrator_handoff(",
    "fn dispatch_git_resolve_agent(",
    "fn dispatch_orchestrator_spawn(",
    // #2646: spawn は段に分かれた（設定の読み = 配置の段・応答と persist.log = 記録の段）
    "fn spawn_place(",
    "fn record(self) -> SpawnRecorded",
    // #2365 の続き: 委任台帳・引き継ぎファイルの書き込み・supervisor の set_mode
    "fn dispatch_orchestrator_ledger(",
    "pub fn dispatch_orchestrator_handoff_files(",
    "fn dispatch_orchestrator_supervisor(",
];

/// 日本語で返す口（型の口 `*_typed` の外側）。`.path(` は名前を取る `ProfileKind::path`
const JA_CONFIG_CALLS: [&str; 30] = [
    "ProjectsConfig::load()",
    "ProjectsConfig::mutate(",
    "AccountsConfig::load()",
    "AccountsConfig::mutate(",
    "accounts.resolve(",
    "config.resolve(",
    ".resolve_cwd(",
    ".resolve_worker_agent(",
    ".resolve_master_agent()",
    ".validate_env()",
    ".resolved_env_plan_for_master()",
    "Profile::load(",
    "load_profile_of(",
    "mutate_profile_of(",
    "create_profile_of(",
    "delete_profile_of(",
    "list_profiles_of(",
    "validate_master_agent(",
    "ProfileKind::parse(",
    "WorkerAgent::parse(",
    "ensure_defaults()",
    ".path(name)",
    // #2365 の続き: 委任台帳・引き継ぎファイルの書き込み・supervisor・後任 master の起動コマンド
    "Ledger::load()",
    "Ledger::mutate(",
    "ledger::record_outcome(",
    "ledger::amend_entry(",
    "write_project_handoff(",
    "write_profile_memo(",
    "mutate_named(",
    "build_master_cmd(",
];

/// 文（呼び出しの行から `;` で終わる行まで）が断りを捨てている（`.ok()` / `unwrap_or` / `is_ok`）か
fn statement_discards_error(lines: &[(usize, &str)], at: usize) -> bool {
    let mut stmt = String::new();
    for (_, code) in &lines[at..] {
        stmt.push_str(code);
        if code.trim_end().ends_with(';') || code.trim_end().ends_with('{') {
            break;
        }
    }
    [".ok()", "unwrap_or", ".is_ok()", ".is_err()", "if let Ok("]
        .iter()
        .any(|d| stmt.contains(d))
}

/// dispatch の対象の関数の中で、日本語の口を呼んで断りに載せている行
fn ja_config_calls(lines: &[(usize, &str)]) -> Vec<(usize, &'static str, String)> {
    let mut out = Vec::new();
    for (i, (line, code)) in lines.iter().enumerate() {
        if code.trim_start().starts_with("//") {
            continue;
        }
        if let Some(call) = JA_CONFIG_CALLS.iter().find(|c| code.contains(*c)) {
            if !statement_discards_error(lines, i) {
                out.push((*line, *call, code.trim().to_string()));
            }
        }
    }
    out
}

#[test]
fn dispatch_は設定の断りを日本語の口から載せない() {
    let mut failures = Vec::new();
    for head in CONFIG_DISPATCH_SCOPES {
        let Some(lines) = front_scope_lines(DISPATCH_SRC, Some(head)) else {
            failures.push(format!(
                "{DISPATCH_PATH}: 走査の範囲 `{head}` が見つからない（関数の改名で番犬が空振りする。\
                 CONFIG_DISPATCH_SCOPES を直す）"
            ));
            continue;
        };
        for (line, call, code) in ja_config_calls(&lines) {
            failures.push(format!(
                "{DISPATCH_PATH}:{line}: 断りを表示言語で返す関数（`{head}`）が日本語の口 `{call}…)` の断りを \
                 載せている = 英語表示でも中身だけ日本語で混ざる（`*_typed` を呼んで ConfigError::operation / \
                 invalid で載せる）: {code}"
            ));
        }
    }
    report_all(failures);
}

/// 番犬自身の検査: 日本語の口を呼んで断りに載せた行だけを名指し、断りを捨てる文（`.ok()` /
/// `unwrap_or`）・型の口・コメントは見逃す
#[test]
fn dispatch_の設定の断りの番犬の境界() {
    let src = r#"fn a() -> Result<(), DispatchError> {
    // ProjectsConfig::load() はコメント
    let c = orchestrator::ProjectsConfig::load().map_err(DispatchError::Operation)?;
    let ok = orchestrator::ProjectsConfig::load()
        .map(|c| c.projects.len())
        .unwrap_or(0);
    let t = orchestrator::ProjectsConfig::load_typed().map_err(ConfigError::operation)?;
    let a = profile
        .resolve_worker_agent(agent)
        .map_err(DispatchError::InvalidParams)?;
    let b = profile.resolve_worker_agent_typed(agent).map_err(ConfigError::invalid)?;
}
"#;
    let lines = front_scope_lines(src, Some("fn a(")).expect("頭を引ける");
    let found: Vec<usize> = ja_config_calls(&lines)
        .into_iter()
        .map(|(l, _, _)| l)
        .collect();
    assert_eq!(found, vec![3, 9], "日本語の口の 2 か所だけを名指す");
}

// ---- #2365 の続き: 読めないプロファイルの理由（#2256 の系統） ----
//
// 起動・継承元・表示・判定の経路がプロファイルを読めないときの理由は persist.log（日本語の診断ログ）と
// 共有する日本語の `String` だったので、英語表示でも `warnings`・断り・CLI の警告の行・check-health の
// 括弧の中だけ日本語のまま混ざった。いまは型（`UnreadableProfile` / `ProfileFallback` と `ConfigError` の
// 3 種）で持ち、利用者へ返す口は表示言語、persist.log と日本語の枠（`tako setup` の要約・移行の記録）は
// `text_in(Lang::Ja)` で組む（スマホの「+ master」= `master_launch::plan` と引き継ぎの後任 =
// `ProfileFallback::Successor` も #2365 の続きで表示言語へ移した = 下の節）。ここでは
// (1) 全バリアントの日英と旧文のバイト一致（`ConfigError` の分は上の表）、
// (2) 口の本体に日本語の固定文を書き足していないこと（上の CONFIG_REFUSAL_SCOPES）、
// (3) 利用者へ返す口で日本語に固定して組むのは persist.log の行だけであること、
// を `file:line` で名指す

const MASTER_LAUNCH_SRC: &str = include_str!("../src/orchestrator/master_launch.rs");
const MASTER_LAUNCH_PATH: &str = "crates/tako-control/src/orchestrator/master_launch.rs";
// `GUIDE_SRC` / `DIAGNOSTICS_SRC` はこのファイルの後ろの節で定義済み（同じファイルを指す）

/// `ProfileFallback` の通し番号（網羅 match = バリアントを足すとここがコンパイルで落ちる）
fn profile_fallback_index(f: &ProfileFallback) -> usize {
    match f {
        ProfileFallback::DefaultLaunch { .. } => 0,
        ProfileFallback::CallerLaunch { .. } => 1,
        ProfileFallback::Adopt { .. } => 2,
        ProfileFallback::Guide(_) => 3,
        ProfileFallback::Display(_) => 4,
        ProfileFallback::Successor { .. } => 5,
    }
}
const PROFILE_FALLBACK_VARIANTS: usize = 6;

/// 見本と #2365 より前の固定文（`master_launch.rs` / `dispatch.rs` / `guide.rs` / `orchestrator/mod.rs` が
/// 書いていた文を見本の値で展開）
fn profile_fallback_table() -> Vec<(ProfileFallback, &'static str)> {
    let moved = || {
        unreadable(
            UnreadableCause::Parse(YamlReason::Located {
                kind: YamlProblem::Syntax,
                at: Some((5, 1)),
            }),
            Some(Quarantine::Moved("/x/default.yaml.unreadable.bak".into())),
        )
    };
    let read_only = || {
        unreadable(
            UnreadableCause::Read("Permission denied (os error 13)".into()),
            None,
        )
    };
    vec![
        (
            ProfileFallback::DefaultLaunch {
                why: moved(),
                kind: ProfileKind::Master,
            },
            "/x/default.yaml を読めない（YAML の構文が壊れている（5 行 1 列））。\
             中身は /x/default.yaml.unreadable.bak に退避した。\
             default.yaml の個人ルール（prompt_blocks）・モデルなどの設定を使わず、\
             組み込み既定で master を立てる。default.yaml を直すと次の起動から効く",
        ),
        (
            ProfileFallback::DefaultLaunch {
                why: moved(),
                kind: ProfileKind::Solo,
            },
            "/x/default.yaml を読めない（YAML の構文が壊れている（5 行 1 列））。\
             中身は /x/default.yaml.unreadable.bak に退避した。\
             default.yaml の個人ルール（prompt_blocks）・モデルなどの設定を使わず、\
             組み込み既定で solo を立てる。default.yaml を直すと次の起動から効く",
        ),
        (
            ProfileFallback::CallerLaunch {
                why: moved(),
                name: "default".into(),
                launching: CallerLaunch::Worker,
            },
            "/x/default.yaml を読めない（YAML の構文が壊れている（5 行 1 列））。\
             中身は /x/default.yaml.unreadable.bak に退避した。\
             呼び出し元 master のプロファイル 'default' の設定（worker のモデル・effort・\
             agent・アカウント・env・projects の制限）を使わず、組み込み既定で worker を\
             立てる。直すと次から効く",
        ),
        (
            ProfileFallback::CallerLaunch {
                why: moved(),
                name: "default".into(),
                launching: CallerLaunch::ConflictResolver,
            },
            "/x/default.yaml を読めない（YAML の構文が壊れている（5 行 1 列））。\
             中身は /x/default.yaml.unreadable.bak に退避した。\
             呼び出し元 master のプロファイル 'default' の設定（worker のモデル・effort・\
             agent・アカウント・env・projects の制限）を使わず、組み込み既定で \
             コンフリクト解消エージェント を立てる。直すと次から効く",
        ),
        (
            ProfileFallback::Adopt {
                why: read_only(),
                launched_as: "default".into(),
            },
            "/x/default.yaml を読めない（読み取りに失敗: Permission denied (os error 13)）。\
             起動時のプロファイル 'default' の代わりに組み込み既定と比べて採用を判断した\
             （system prompt・master の系統の食い違いの判断が実際と違いうる）。直すと次の採用から効く",
        ),
        (
            ProfileFallback::Guide(read_only()),
            "/x/default.yaml を読めない（読み取りに失敗: Permission denied (os error 13)）。\
             手順書の値（引き継ぎの閾値など）はこのファイルではなく組み込み既定で組み立てた。\
             個人ルールの on-demand 部（local-rules）は読めていない。直すと次の呼び出しから効く",
        ),
        (
            ProfileFallback::Display(read_only()),
            "/x/default.yaml を読めない（読み取りに失敗: Permission denied (os error 13)）。\
             表示している値はこのファイルではなく組み込み既定。直すと次の呼び出しから効く",
        ),
        // 引き継ぎの後任（#2233 の `load_successor_profile` が `format!` で組んでいた文）
        (
            ProfileFallback::Successor {
                name: "p".into(),
                why: Box::new(ConfigError::ProfileNotFound {
                    kind: None,
                    name: "p".into(),
                    path: "/x/p.yaml".into(),
                }),
            },
            "後任 master のプロファイル 'p' を読めない（プロファイル 'p' が見つからない: /x/p.yaml）。\
             引き継ぎは止めずに、個人ルール（prompt_blocks）・モデル・アカウントなどの設定を使わない\
             組み込み既定で後任を立てる。プロファイルを直すと次の起動から効く",
        ),
    ]
}

#[test]
fn 読めないプロファイルの知らせは全バリアントが日英を持ち日本語は2365より前の固定文とバイト一致() {
    let table = profile_fallback_table();
    let samples: Vec<ProfileFallback> = table.iter().map(|(f, _)| f.clone()).collect();
    covers_every(
        &samples,
        profile_fallback_index,
        PROFILE_FALLBACK_VARIANTS,
        "ProfileFallback",
    );
    let mut failures = Vec::new();
    for (f, old) in &table {
        let (ja, en) = (f.text_in(Lang::Ja), f.text_in(Lang::En));
        let debug = format!("{f:?}");
        let at = |lang| {
            where_written(
                CONFIG_ERROR_SRC,
                CONFIG_ERROR_PATH,
                "impl ProfileFallback {",
                &debug,
                lang,
            )
        };
        if ja != *old {
            failures.push(format!(
                "{f:?}: 日本語が #2365 より前と違う（{}）\n  want: {old}\n  got:  {ja}",
                at(Lang::Ja)
            ));
        }
        if let Some(c) = has_japanese(&en) {
            failures.push(format!(
                "{f:?}: 英語に日本語（{c}）が混ざる（{}）: {en}",
                at(Lang::En)
            ));
        }
        if ja == en {
            failures.push(format!(
                "{f:?}: 日英が同じ文（英語の書き忘れ。{}）: {en}",
                at(Lang::En)
            ));
        }
    }
    report_all(failures);
}

/// 利用者へ返す口（応答の `warnings`・断り・CLI の警告の行・本人の system prompt・check-health）。
/// この中で日本語に固定して組んでよいのは persist.log の行だけ（`Lang::Ja` / `into_ja()` の行の
/// 3 行上から 1 行下までに `persist_log(` がある = 折り返した persist.log の文か、その直前で組む
/// `let ja = …`）
const PROFILE_REASON_USER_SCOPES: &[(&str, &str, &str)] = &[
    (
        DISPATCH_PATH,
        DISPATCH_SRC,
        "pub fn dispatch_orchestrator_projects(",
    ),
    (
        DISPATCH_PATH,
        DISPATCH_SRC,
        "fn dispatch_orchestrator_adopt(",
    ),
    // #3017: self の応答の `warnings` は組む段 `SelfSeed::finish` が組む
    (DISPATCH_PATH, DISPATCH_SRC, "impl SelfSeed {"),
    (
        DISPATCH_PATH,
        DISPATCH_SRC,
        "fn dispatch_git_resolve_agent(",
    ),
    (
        DISPATCH_PATH,
        DISPATCH_SRC,
        "fn dispatch_orchestrator_spawn(",
    ),
    // #2646: spawn の応答の `warnings` と persist.log の行は記録の段が組む
    (
        DISPATCH_PATH,
        DISPATCH_SRC,
        "fn record(self) -> SpawnRecorded",
    ),
    (
        DISPATCH_PATH,
        DISPATCH_SRC,
        "fn dispatch_orchestrator_supervisor(",
    ),
    (
        MASTER_LAUNCH_PATH,
        MASTER_LAUNCH_SRC,
        "pub fn load_profile_in(",
    ),
    // #2365 の続き: スマホの「+ master」・返答の配送（`plan`）と引き継ぎの後任
    (
        MASTER_LAUNCH_PATH,
        MASTER_LAUNCH_SRC,
        "pub fn load_profile_typed(",
    ),
    (MASTER_LAUNCH_PATH, MASTER_LAUNCH_SRC, "pub fn plan("),
    (
        MASTER_LAUNCH_PATH,
        MASTER_LAUNCH_SRC,
        "pub fn load_successor_profile(",
    ),
    (
        DISPATCH_PATH,
        DISPATCH_SRC,
        "fn dispatch_orchestrator_handoff(",
    ),
    (
        MASTER_LAUNCH_PATH,
        MASTER_LAUNCH_SRC,
        "pub fn load_solo_in(",
    ),
    (
        MASTER_LAUNCH_PATH,
        MASTER_LAUNCH_SRC,
        "pub fn load_caller_profile(",
    ),
    (GUIDE_PATH, GUIDE_SRC, "pub fn json("),
    (
        DIAGNOSTICS_PATH,
        DIAGNOSTICS_SRC,
        "fn profiles_item(lang: Lang)",
    ),
    (CLI_MAIN_PATH, CLI_MAIN_SRC, "fn orchestrator_master("),
    (CLI_MAIN_PATH, CLI_MAIN_SRC, "fn orchestrator_solo("),
    (CLI_MAIN_PATH, CLI_MAIN_SRC, "fn orchestrator_guide_local("),
];

/// 範囲の中で、persist.log の行・stderr の診断（`eprintln!`）の外で日本語に固定して組んでいる行
/// （診断ログは日本語のまま = `.agent/conventions.md`。#2365 の続きで引き継ぎの事前信頼の失敗の
/// stderr の行が型から `text_in(Lang::Ja)` で組むようになったので `eprintln!` も外す）
fn ja_fixed_outside_log(lines: &[(usize, &str)]) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    for (i, (line, code)) in lines.iter().enumerate() {
        if code.trim_start().starts_with("//") {
            continue;
        }
        if !(code.contains("Lang::Ja") || code.contains("into_ja()")) {
            continue;
        }
        let logged = lines[i.saturating_sub(3)..(i + 2).min(lines.len())]
            .iter()
            .any(|(_, l)| l.contains("persist_log(") || l.contains("eprintln!("));
        if !logged {
            out.push((*line, code.trim().to_string()));
        }
    }
    out
}

fn scan_profile_reason_user_scopes(sources: &[(&str, &str, &str)]) -> Vec<String> {
    let mut failures = Vec::new();
    for (path, src, head) in sources {
        let Some(lines) = front_scope_lines(src, Some(head)) else {
            failures.push(format!(
                "{path}: 走査の範囲 `{head}` が見つからない（改名で番犬が空振りする。\
                 PROFILE_REASON_USER_SCOPES を直す）"
            ));
            continue;
        };
        for (line, code) in ja_fixed_outside_log(&lines) {
            failures.push(format!(
                "{path}:{line}: 利用者へ返す口（`{head}`）が読めないプロファイルの理由を日本語に固定して組んでいる \
                 = 英語表示でも理由だけ日本語で混ざる（表示言語の `to_string()` / `text_in(lang)` で組む。\
                 日本語で組むのは persist.log の行と stderr の診断だけ）: {code}"
            ));
        }
    }
    failures
}

#[test]
fn 読めないプロファイルの理由を利用者へ返す口は日本語に固定しない() {
    report_all(scan_profile_reason_user_scopes(PROFILE_REASON_USER_SCOPES));
}

/// 番犬自身の検査（本物のソースへ注入）: 応答・CLI の行・本文へ日本語に固定した理由を戻すと
/// その行を名指し、persist.log の行は見逃す。口の本体へ旧い日本語の固定文を戻すと上の走査が名指す
#[test]
fn 読めないプロファイルの理由の番犬は注入を名指す() {
    // (注入先のファイル, 範囲の頭, 注入元, 注入後)
    let injections: [(&str, &str, &str, &str, &str); 6] = [
        (
            DISPATCH_PATH,
            DISPATCH_SRC,
            "fn record(self) -> SpawnRecorded",
            "\"message\": w.to_string(),",
            "\"message\": w.text_in(Lang::Ja),",
        ),
        (
            DISPATCH_PATH,
            DISPATCH_SRC,
            "fn dispatch_orchestrator_supervisor(",
            "v[\"warnings\"] = json!([note.to_string()]);",
            "v[\"warnings\"] = json!([note.text_in(Lang::Ja)]);",
        ),
        (
            GUIDE_PATH,
            GUIDE_SRC,
            "pub fn json(",
            "super::ProfileFallback::Guide(why).to_string()",
            "super::ProfileFallback::Guide(why).text_in(tako_core::i18n::Lang::Ja)",
        ),
        (
            CLI_MAIN_PATH,
            CLI_MAIN_SRC,
            "fn orchestrator_master(",
            "let load_warning = load_warning.map(|w| w.text_in(lang));",
            "let load_warning = load_warning.map(|w| w.text_in(Lang::Ja));",
        ),
        // #2365 の続き: 引き継ぎの後任（前任への応答・後任の system prompt）と `plan`（スマホの「+ master」）
        (
            DISPATCH_PATH,
            DISPATCH_SRC,
            "fn dispatch_orchestrator_handoff(",
            "let load_warning = load_warning.map(|w| w.to_string());",
            "let load_warning = load_warning.map(|w| w.text_in(Lang::Ja));",
        ),
        (
            MASTER_LAUNCH_PATH,
            MASTER_LAUNCH_SRC,
            "pub fn plan(",
            "let warning = warning.map(|w| w.text_in(lang));",
            "let warning = warning.map(|w| w.text_in(Lang::Ja));",
        ),
    ];
    for (path, src, head, from, to) in injections {
        // 範囲の頭より後ろの最初の 1 か所へ注入する（CLI の `tako master` / `tako solo` は同じ行を持つ）
        let start = src
            .find(head)
            .unwrap_or_else(|| panic!("{path}: 範囲の頭が無い: {head}"));
        let at = start
            + src[start..]
                .find(from)
                .unwrap_or_else(|| panic!("{path}: 範囲の中に注入元が無い: {from}"));
        let injected = format!("{}{to}{}", &src[..at], &src[at + from.len()..]);
        let want = injected[..at].lines().count().max(1);
        let found = scan_profile_reason_user_scopes(&[(path, injected.as_str(), head)]);
        assert_eq!(
            found.len(),
            1,
            "{path}: 注入（{to}）を 1 件だけ名指すはず: {found:?}"
        );
        assert!(
            found[0].starts_with(&format!("{path}:{want}:")),
            "{path}: 名指した行が違う（want {want}）: {}",
            found[0]
        );
    }

    // 口の本体へ旧い日本語の固定文を戻す（#2256 の read_for_judgment の形）
    let from = "(!legacy_silent_default_2256()).then(|| unreadable_at(&path, cause)),";
    assert_eq!(
        ORCH_MOD_SRC.matches(from).count(),
        1,
        "注入元が 1 か所でない"
    );
    let injected = ORCH_MOD_SRC.replacen(
        from,
        "(!legacy_silent_default_2256()).then(|| format!(\"{} を読めない（{cause:?}）\", path.display())),",
        1,
    );
    let lines =
        client_store_lines(&injected, &Span::Item("pub fn read_for_judgment(")).expect("範囲");
    let found = front_japanese(&lines);
    let want = injected
        .lines()
        .position(|l| l.contains("を読めない（{cause:?}）"))
        .map(|i| i + 1)
        .expect("注入した行");
    assert_eq!(
        found.iter().map(|(l, _)| *l).collect::<Vec<_>>(),
        vec![want],
        "{ORCH_MOD_PATH}: 口の本体の日本語の固定文を名指していない: {found:?}"
    );
}

// ---- #2365 の続き: スマホの「+ master」・返答の配送（`master_launch::plan`）の断り ----
//
// `plan` は daemon の `POST /api/tabs/:id/master` と返答の配送（起票 master が居ないときの起動）が呼ぶ
// 組み立ての 1 実装。以前は String 版の口（`into_ja`）と日本語の固定文で断りを組み、英語表示でも
// 断りが日本語のまま返った。いまは CLI の `tako master` と同じ型の口 + `text_in(lang)`・`Reason` で組む。
// ここでは `plan` の本体に (1) 日本語の口（`into_ja` で包む String 版）の呼び出し、(2) 日本語の固定文、
// が無いことと、返答の配送の枠（「master を起動できない」）が `Reason` を通ることを `file:line` で名指す

/// `plan` の本体が呼んではいけない日本語の口（dispatch の [`JA_CONFIG_CALLS`] に `plan` が呼ぶ口を足す）
const PLAN_JA_CALLS: [&str; 4] = [
    ".validate_projects()",
    "master_remote_control_decision(",
    ".message()",
    "load_profile(",
];

fn scan_plan_body(src: &str) -> Vec<String> {
    let Some(lines) = front_scope_lines(src, Some("pub fn plan(")) else {
        return vec![format!(
            "{MASTER_LAUNCH_PATH}: 走査の範囲 `pub fn plan(` が見つからない（改名で番犬が空振りする）"
        )];
    };
    let mut failures = Vec::new();
    for (line, call, code) in ja_config_calls(&lines) {
        failures.push(format!(
            "{MASTER_LAUNCH_PATH}:{line}: `plan` が日本語の口 `{call}…)` の断りを返している = スマホの \
             「+ master」・返答の配送で英語表示でも断りが日本語（`*_typed` + `text_in(lang)` で組む）: {code}"
        ));
    }
    for (i, (line, code)) in lines.iter().enumerate() {
        if code.trim_start().starts_with("//") {
            continue;
        }
        if let Some(call) = PLAN_JA_CALLS.iter().find(|c| code.contains(*c)) {
            if !statement_discards_error(&lines, i) {
                failures.push(format!(
                    "{MASTER_LAUNCH_PATH}:{line}: `plan` が日本語の口 `{call}…)` を呼んでいる \
                     （型の口 + `text_in(lang)` / `message_in(lang)` で組む）: {}",
                    code.trim()
                ));
            }
        }
    }
    for (line, text) in front_japanese(&lines) {
        failures.push(format!(
            "{MASTER_LAUNCH_PATH}:{line}: `plan` の本体に日本語の固定文がある = 英語表示にもそのまま出る \
             （`Reason` / `ConfigError` の日英の対で組む）: {text}"
        ));
    }
    failures
}

/// 返答の配送の枠（組み立ての断りを包む「master を起動できない」）が `Reason` を通っていない行
fn scan_user_task_launch_frame(src: &str) -> Vec<String> {
    let head = "fn launch_master_for_response(";
    let Some(lines) = front_scope_lines(src, Some(head)) else {
        return vec![format!(
            "{DISPATCH_PATH}: 走査の範囲 `{head}` が見つからない（改名で番犬が空振りする）"
        )];
    };
    let mut failures = Vec::new();
    if !lines
        .iter()
        .any(|(_, l)| l.contains("Reason::UserTaskMasterLaunchFailed("))
    {
        failures.push(format!(
            "{DISPATCH_PATH}:{}: 返答の配送が組み立ての断りを `Reason::UserTaskMasterLaunchFailed` で包んでいない",
            lines[0].0
        ));
    }
    for (line, code) in &lines {
        if !code.trim_start().starts_with("//") && code.contains("\"master を起動できない") {
            failures.push(format!(
                "{DISPATCH_PATH}:{line}: 返答の配送の枠を日本語に固定して組んでいる = 英語表示でも \
                 配送の記録の理由が日本語（`Reason::UserTaskMasterLaunchFailed` で組む）: {}",
                code.trim()
            ));
        }
    }
    failures
}

#[test]
fn plan_と返答の配送の枠は表示言語で断る() {
    let mut failures = scan_plan_body(MASTER_LAUNCH_SRC);
    failures.extend(scan_user_task_launch_frame(DISPATCH_SRC));
    report_all(failures);
}

/// 番犬自身の検査（本物のソースへ注入）: `plan` を String 版の口・日本語の固定文へ戻す / 返答の配送の
/// 枠を `format!` の日本語へ戻すと、それぞれ注入した行を名指す
#[test]
fn plan_と返答の配送の枠の番犬は注入を名指す() {
    // (注入元, 注入後, 名指す行の目印)
    let plan_injections: [(&str, &str, &str); 4] = [
        (
            "profile.validate_env_typed().map_err(|e| e.text_in(lang))?;",
            "profile.validate_env()?;",
            "profile.validate_env()?;",
        ),
        (
            ".validate_projects_typed()",
            ".validate_projects()",
            ".validate_projects()",
        ),
        (
            "orchestrator::agent_cli::preflight(agent).map_err(|e| e.message_in(lang))?;",
            "orchestrator::agent_cli::preflight(agent).map_err(|e| e.message())?;",
            "e.message())?",
        ),
        (
            "orchestrator::config_dir().ok_or_else(|| crate::Reason::HomeDirUnknown.text_in(lang))?;",
            "orchestrator::config_dir().ok_or(\"ホームディレクトリが取得できない\")?;",
            "ホームディレクトリが取得できない",
        ),
    ];
    for (from, to, mark) in plan_injections {
        assert_eq!(
            MASTER_LAUNCH_SRC.matches(from).count(),
            1,
            "注入元が 1 か所でない: {from}"
        );
        let injected = MASTER_LAUNCH_SRC.replacen(from, to, 1);
        let want = injected
            .lines()
            .position(|l| l.contains(mark))
            .map(|i| i + 1)
            .expect("注入した行");
        let found = scan_plan_body(&injected);
        assert!(
            !found.is_empty()
                && found
                    .iter()
                    .all(|f| f.starts_with(&format!("{MASTER_LAUNCH_PATH}:{want}:"))),
            "注入（{to}）の行 {want} だけを名指すはず: {found:?}"
        );
    }
    assert!(
        scan_plan_body(MASTER_LAUNCH_SRC).is_empty(),
        "本物のソースで名指している"
    );

    let from = "Some(Reason::UserTaskMasterLaunchFailed(e).to_string()),";
    assert_eq!(
        DISPATCH_SRC.matches(from).count(),
        1,
        "注入元が 1 か所でない"
    );
    let injected = DISPATCH_SRC.replacen(from, "Some(format!(\"master を起動できない: {e}\")),", 1);
    let want = injected
        .lines()
        .position(|l| l.contains("Some(format!(\"master を起動できない"))
        .map(|i| i + 1)
        .expect("注入した行");
    let found = scan_user_task_launch_frame(&injected);
    assert!(
        found
            .iter()
            .any(|f| f.starts_with(&format!("{DISPATCH_PATH}:{want}:"))),
        "返答の配送の枠の注入（行 {want}）を名指していない: {found:?}"
    );
    assert!(
        scan_user_task_launch_frame(DISPATCH_SRC).is_empty(),
        "本物のソースで名指している"
    );
}

// ---- #2365 の続き: GUI 側の口（ControlHost の実装）が組む断り（`HostRefusal`） ----
//
// dispatch は `host.*` の `Err(String)` を `Operation` / `InvalidParams` の中身としてそのまま載せる。
// GUI（tako-app の `impl *Host for TakoApp` と、そこから呼ぶ補助）が文を日本語で固定すると、英語表示でも
// 理由だけ日本語で返る。日英の対は `tako_control::HostRefusal` に置き、ここで
// (1) 表（全バリアントが日英・日本語は #2365 より前の固定文とバイト一致・見つからないの読み）と
// (2) GUI のソースを読んで、日本語の断りの書き足しを `file:line` で名指す。
// tako-app はバイナリ crate なので型は引けない = ソースをファイルとして読む

use tako_control::HostRefusal;

const HOST_REFUSAL_SRC: &str = include_str!("../src/host_refusal.rs");
const HOST_REFUSAL_PATH: &str = "crates/tako-control/src/host_refusal.rs";

/// バリアントの通し番号。**網羅 match**なので、バリアントを足すとここがコンパイルで落ちる
/// = [`host_refusal_table`] に旧文（か新しい日本語）を足すまで通らない
fn host_refusal_index(r: &HostRefusal) -> usize {
    match r {
        HostRefusal::NotPreviewPane => 0,
        HostRefusal::ZoomNeedsPdfOrImage => 1,
        HostRefusal::PageOutOfRange { .. } => 2,
        HostRefusal::ImagePageOnlyOne => 3,
        HostRefusal::LinesUncountable => 4,
        HostRefusal::LineMissing { .. } => 5,
        HostRefusal::NotCodePreview => 6,
        HostRefusal::NotMarkdownOutline => 7,
        HostRefusal::NotPdfOutline => 8,
        HostRefusal::NotMarkdownPreview => 9,
        HostRefusal::NotPdfPreview => 10,
        HostRefusal::LinkIndexOutOfRange { .. } => 11,
        HostRefusal::LinkNotBrowsable(_) => 12,
        HostRefusal::NoCodeBlock => 13,
        HostRefusal::CodeBlockOutOfRange { .. } => 14,
        HostRefusal::EditNotStarted => 15,
        HostRefusal::EditingOff => 16,
        HostRefusal::NotTextForEdit => 17,
        HostRefusal::BinaryNotEditable => 18,
        HostRefusal::SearchBarNeedsText => 19,
        HostRefusal::ChangelogOff => 20,
        HostRefusal::CommitNotFound(_) => 21,
        HostRefusal::NoPreviewInPane => 22,
        HostRefusal::VideoPlayerNotRunning => 23,
        HostRefusal::BadRate(_) => 24,
        HostRefusal::RateOutOfRange(_) => 25,
        HostRefusal::UnknownVideoAction(_) => 26,
        HostRefusal::WebViewNotFound { .. } => 27,
        HostRefusal::WebViewShown(_) => 28,
        HostRefusal::NoWebViewInPane(_) => 29,
        HostRefusal::NoShownWebView => 30,
        HostRefusal::ManyShownWebViews(_) => 31,
        HostRefusal::WindowNotReady => 32,
        HostRefusal::SettingsNotSaved(_) => 33,
        HostRefusal::NoBackendSession(_) => 34,
        HostRefusal::AttachClientAlive(_) => 35,
        HostRefusal::BackendSessionEnded { .. } => 36,
        HostRefusal::NoPendingPaste => 37,
        HostRefusal::PasteTargetClosed(_) => 38,
        HostRefusal::NotTerminalPane(_) => 39,
        HostRefusal::NotChatPane => 40,
        HostRefusal::ChatNotLoaded => 41,
        HostRefusal::NoAssistantMessage => 42,
        HostRefusal::MessageOutOfRange { .. } => 43,
        HostRefusal::MessageGone => 44,
        HostRefusal::NoCodeBlockInMessage => 45,
        HostRefusal::NothingToCopy => 46,
        HostRefusal::FileTreeClosed => 47,
        HostRefusal::WebViewNotReady { .. } => 48,
        HostRefusal::WebBackFailed(_) => 49,
        HostRefusal::WebForwardFailed(_) => 50,
        HostRefusal::WebReloadFailed(_) => 51,
        HostRefusal::WebLoadFailed(_) => 52,
        HostRefusal::WebEvalFailed(_) => 53,
        HostRefusal::UrlEmpty => 54,
        HostRefusal::UrlHasWhitespace(_) => 55,
        HostRefusal::UrlHasControlChar(_) => 56,
        HostRefusal::WebViewParentDetached => 57,
        HostRefusal::VideoOpen(_) => 58,
        HostRefusal::DefaultNoClick => 59,
        HostRefusal::DefaultNoFileTree => 60,
        HostRefusal::DefaultReattachNeedsGui => 61,
        HostRefusal::DefaultChatCopy => 62,
        HostRefusal::DefaultWelcomeNeedsGui => 63,
        HostRefusal::DefaultZoom => 64,
        HostRefusal::DefaultLineJump => 65,
        HostRefusal::DefaultGotoDefinition => 66,
        HostRefusal::DefaultFormat => 67,
        HostRefusal::DefaultOutline => 68,
        HostRefusal::DefaultPdfLink => 69,
        HostRefusal::DefaultMarkdownLink => 70,
        HostRefusal::DefaultCodeBlockCopy => 71,
        HostRefusal::DefaultPreviewEdit => 72,
        HostRefusal::DefaultChangelog => 73,
        HostRefusal::DefaultNoOsClipboard => 74,
        HostRefusal::DefaultVideo => 75,
        HostRefusal::DefaultWebView => 76,
        HostRefusal::DefaultRemoteApi => 77,
        HostRefusal::DefaultRemoteApiNotRunning => 78,
        HostRefusal::DefaultUpdate => 79,
        HostRefusal::DefaultRepair => 80,
        HostRefusal::DefaultFormatOnSave => 81,
        HostRefusal::DefaultAutoClose => 82,
        HostRefusal::DefaultNoMod => 83,
        HostRefusal::UrlScriptScheme(_) => 84,
        HostRefusal::UrlSchemeUnsupported(_) => 85,
        HostRefusal::UrlUnparsable(_) => 86,
    }
}
const HOST_REFUSAL_VARIANTS: usize = 87;

/// (断り, #2365 より前に GUI が組んでいた日本語の固定文)。中身で腕を分けるもの
/// （`LinkIndexOutOfRange` の total・`WebViewNotFound` の案内）は両方を載せる
fn host_refusal_table() -> Vec<(HostRefusal, String)> {
    use HostRefusal as H;
    vec![
        (H::NotPreviewPane, "プレビューペインではない".into()),
        (
            H::ZoomNeedsPdfOrImage,
            "ズーム操作は PDF・画像プレビューだけに対応する".into(),
        ),
        (
            H::PageOutOfRange { page: 9, total: 3 },
            "ページ範囲外: 9（全 3 ページ）".into(),
        ),
        (
            H::ImagePageOnlyOne,
            "画像プレビューの page は 1 だけ指定できる".into(),
        ),
        (H::LinesUncountable, "テキストとして行を数えられない".into()),
        (
            H::LineMissing { line: 12, count: 4 },
            "12 行目は無い（全 4 行）".into(),
        ),
        (
            H::NotCodePreview,
            "コード表示のプレビューではない（Markdown のレンダリング表示・画像・PDF には原文の行が無い）"
                .into(),
        ),
        (H::NotMarkdownOutline, "Markdown アウトラインの対象ではない".into()),
        (H::NotPdfOutline, "PDF アウトラインの対象ではない".into()),
        (H::NotMarkdownPreview, "Markdown プレビューではない".into()),
        (H::NotPdfPreview, "PDF プレビューではない".into()),
        (
            H::LinkIndexOutOfRange {
                index: 7,
                total: Some(2),
            },
            "リンクインデックス範囲外: 7（全 2 件）".into(),
        ),
        (
            H::LinkIndexOutOfRange {
                index: 7,
                total: None,
            },
            "リンクインデックス範囲外: 7".into(),
        ),
        (
            H::LinkNotBrowsable("file:///etc/hosts".into()),
            "ブラウザで開けないリンク（http / https のみ対応）: file:///etc/hosts".into(),
        ),
        (H::NoCodeBlock, "コードブロックが無い".into()),
        (
            H::CodeBlockOutOfRange { index: 5, total: 2 },
            "コードブロック範囲外: 5（全 2 個。0 始まり）".into(),
        ),
        (H::EditNotStarted, "編集モードを開始していない".into()),
        (H::EditingOff, "編集モードが無効".into()),
        (
            H::NotTextForEdit,
            "テキスト以外のプレビューは編集できない".into(),
        ),
        (H::BinaryNotEditable, "バイナリファイルは編集できない".into()),
        (
            H::SearchBarNeedsText,
            "テキスト以外のプレビュー（PDF・画像・動画）は検索欄を開けない".into(),
        ),
        (H::ChangelogOff, "チェンジログビューが有効ではない".into()),
        (
            H::CommitNotFound("nope".into()),
            "コミット nope が見つからない".into(),
        ),
        (H::NoPreviewInPane, "対象ペインにプレビューが無い".into()),
        (H::VideoPlayerNotRunning, "動画プレイヤーが起動していない".into()),
        (H::BadRate("fast".into()), "不正な速度値: fast".into()),
        (H::RateOutOfRange(9.5), "速度は 0.1〜4.0 の範囲: 9.5".into()),
        (
            H::UnknownVideoAction("rewind".into()),
            "不明なアクション: rewind".into(),
        ),
        (
            H::WebViewNotFound {
                id: 4,
                list_hint: true,
            },
            "Web ビュー 4 が見つからない（web list で確認）".into(),
        ),
        (
            H::WebViewNotFound {
                id: 4,
                list_hint: false,
            },
            "Web ビュー 4 が見つからない".into(),
        ),
        (H::WebViewShown(4), "Web ビュー 4 は表示中".into()),
        (
            H::NoWebViewInPane(8),
            "ペイン 8 に Web ビューは表示されていない".into(),
        ),
        (
            H::NoShownWebView,
            "表示中の Web ビューが無い（id か pane で指定）".into(),
        ),
        (
            H::ManyShownWebViews(3),
            "表示中の Web ビューが 3 個ある（id か pane で指定）".into(),
        ),
        (
            H::WindowNotReady,
            "ウィンドウ初期化前のため Web ビューを作れない（直後に再試行）".into(),
        ),
        (
            H::SettingsNotSaved(IoCause::Other("Permission denied (os error 13)".into())),
            "設定を保存できない: Permission denied (os error 13)".into(),
        ),
        (
            H::SettingsNotSaved(IoCause::DataDirUnresolved),
            format!(
                "設定を保存できない: {}",
                Reason::DataDirUnresolved.text_in(Lang::Ja)
            ),
        ),
        (
            H::NoBackendSession(6),
            "ペイン 6 は tmux のセッションを持たない（再 attach できるのは tmux 永続化のペインだけ）"
                .into(),
        ),
        (
            H::AttachClientAlive(6),
            "ペイン 6 の attach クライアントは動いている（再 attach は不要）".into(),
        ),
        (
            H::BackendSessionEnded {
                pane: 6,
                name: "tako-6".into(),
            },
            "ペイン 6 のセッション tako-6 は終わっている（再 attach できない。ペインは閉じてよい）"
                .into(),
        ),
        (H::NoPendingPaste, "確認待ちの貼り付けが無い".into()),
        (
            H::PasteTargetClosed(2),
            "送り先のペイン 2 が閉じている（貼り付けは捨てた）".into(),
        ),
        (H::NotTerminalPane(2), "ペイン 2 は端末ではない".into()),
        (H::NotChatPane, "チャット表示のペインではない".into()),
        (H::ChatNotLoaded, "会話がまだ読めていない".into()),
        (
            H::NoAssistantMessage,
            "assistant の発話がまだ無い（--message で指定できる）".into(),
        ),
        (
            H::MessageOutOfRange { index: 9, total: 3 },
            "メッセージ範囲外: 9（全 3 件。0 始まり）".into(),
        ),
        (H::MessageGone, "その発話はもう表示されていない".into()),
        (H::NoCodeBlockInMessage, "この発話にコードブロックが無い".into()),
        (H::NothingToCopy, "コピーする本文が無い".into()),
        (H::FileTreeClosed, "ファイルツリーが閉じている".into()),
        // #2365 の続き（`op_err` の中身）: Web ビューの navigate / eval と URL の検査（`webview.rs`）。
        // 生成前の断りは #2365 より前から `ui_text::webdock::not_ready` で日英だった（英語も下の検査で旧文と比べる）
        (
            H::WebViewNotReady {
                id: 3,
                state: "creating".into(),
            },
            "Web ビュー 3 はまだ開いていない（state = creating。web list の state が ready になってから。\
             held / failed は navigate で開き直す）"
                .into(),
        ),
        (
            H::WebBackFailed("no history".into()),
            "back 失敗: no history".into(),
        ),
        (
            H::WebForwardFailed("no history".into()),
            "forward 失敗: no history".into(),
        ),
        (
            H::WebReloadFailed("WebView2 error".into()),
            "reload 失敗: WebView2 error".into(),
        ),
        (
            H::WebLoadFailed("WebView2 error".into()),
            "URL 読み込み失敗: WebView2 error".into(),
        ),
        (
            H::WebEvalFailed("WebView2 error".into()),
            "eval 失敗: WebView2 error".into(),
        ),
        (H::UrlEmpty, "URL が空です".into()),
        (
            H::UrlHasWhitespace("https://a b".into()),
            "URL に空白文字が含まれています（NSURL が解釈できない）: https://a b".into(),
        ),
        (
            H::UrlHasControlChar("https://a\u{1}b".into()),
            "URL に制御文字が含まれています（NSURL が解釈できない）: https://a\u{1}b".into(),
        ),
        // #2937（#2365 より後に足した断り = 旧文は無いので新しい日本語）
        (
            H::UrlScriptScheme("javascript".into()),
            "javascript: の URL は Web ビューで開かない（ページの外から任意のスクリプトを走らせる形になる）。\
             開いているページで JavaScript を走らせるなら tako web eval '<式>'"
                .into(),
        ),
        (
            H::UrlSchemeUnsupported("mailto".into()),
            "mailto: の URL は Web ビューで開けない（開ける scheme は http / https / file / data / about）。\
             Web ページなら https:// から書く"
                .into(),
        ),
        (
            H::UrlUnparsable("https://a:b".into()),
            "URL を解釈できない（Web ビュー（NSURL）が受け付けない形）: https://a:b。\
             ホスト名とポート番号の書き方を確かめる（例: http://localhost:3000）"
                .into(),
        ),
        // #2365 の続き（GUI 側）: 旧 `webview::detached_parent_error` と `video_player` の文
        (
            H::WebViewParentDetached,
            "Web ビューの親（tako の窓）が閉じているので Web ビューを作れない。\
             tako の窓を開いてから開き直す（#1837）"
                .into(),
        ),
        (
            H::VideoOpen(tako_control::VideoRefusal::LoadFailed),
            "動画の読み込みに失敗した".into(),
        ),
        // 口の既定の実装（`host.rs`。届くのは GUI の居ないホスト = `examples/mcp_host` だけ）
        (H::DefaultNoClick, "このホストはクリックを渡せない".into()),
        (H::DefaultNoFileTree, "このホストはファイルツリーを持たない".into()),
        (H::DefaultReattachNeedsGui, "tako アプリ（GUI）が居ないので再 attach できない".into()),
        (H::DefaultChatCopy, "チャットビューのコピーは未対応".into()),
        (H::DefaultWelcomeNeedsGui, "ボタンを押す GUI が居ない".into()),
        (H::DefaultZoom, "PDF・画像プレビューのズームは未対応".into()),
        (H::DefaultLineJump, "行ジャンプは未対応".into()),
        (H::DefaultGotoDefinition, "定義ジャンプは未対応".into()),
        (H::DefaultFormat, "整形は未対応".into()),
        (H::DefaultOutline, "アウトラインナビゲーションは未対応".into()),
        (H::DefaultPdfLink, "PDF リンクフォローは未対応".into()),
        (H::DefaultMarkdownLink, "Markdown リンクフォローは未対応".into()),
        (H::DefaultCodeBlockCopy, "コードブロックのコピーは未対応".into()),
        (H::DefaultPreviewEdit, "プレビュー編集は未対応".into()),
        (H::DefaultChangelog, "チェンジログビューは未対応".into()),
        (H::DefaultNoOsClipboard, "このホストは OS のクリップボードを使わない".into()),
        (H::DefaultVideo, "動画再生は未対応".into()),
        (H::DefaultWebView, "Web ビューはこの環境では使えない".into()),
        (H::DefaultRemoteApi, "リモートアクセス API はこの環境では使えない".into()),
        (H::DefaultRemoteApiNotRunning, "リモートアクセス API サーバーが起動していない".into()),
        (H::DefaultUpdate, "この環境では更新を実行できない".into()),
        (H::DefaultRepair, "この環境では修復を実行できない".into()),
        (H::DefaultFormatOnSave, "保存時整形の設定は未対応".into()),
        (H::DefaultAutoClose, "括弧の自動閉じの設定は未対応".into()),
        (H::DefaultNoMod, "この tako は mod を扱わない".into()),
    ]
}

/// `HostRefusal` の日英の対を書いた行
fn host_refusal_where(r: &HostRefusal, lang: Lang) -> String {
    where_written(
        HOST_REFUSAL_SRC,
        HOST_REFUSAL_PATH,
        "impl HostRefusal {",
        &format!("{r:?}"),
        lang,
    )
}

#[test]
fn gui_側の口の断りは全バリアントが日英を持ち日本語は2365より前の固定文とバイト一致() {
    let table = host_refusal_table();
    let samples: Vec<HostRefusal> = table.iter().map(|(r, _)| r.clone()).collect();
    covers_every(
        &samples,
        host_refusal_index,
        HOST_REFUSAL_VARIANTS,
        "HostRefusal",
    );
    let mut failures = Vec::new();
    for (r, old) in &table {
        let (ja, en) = (r.text_in(Lang::Ja), r.text_in(Lang::En));
        if ja != *old {
            failures.push(format!(
                "{}: {r:?} の日本語が #2365 より前と違う\n  want: {old}\n  got:  {ja}",
                host_refusal_where(r, Lang::Ja)
            ));
        }
        if let Some(c) = has_japanese(&en) {
            failures.push(format!(
                "{}: {r:?} の英語に日本語（{c}）が混ざる: {en}",
                host_refusal_where(r, Lang::En)
            ));
        }
        if en.trim().is_empty() || ja == en {
            failures.push(format!(
                "{}: {r:?} の英語が空か日本語と同じ文（英語の書き忘れ）: {en}",
                host_refusal_where(r, Lang::En)
            ));
        }
        // GUI は `String::from` / `?` で載せる = 組んだその場の表示言語の文（言語のグローバルは
        // `display_follows_the_display_language` が動かすので、日英のどちらかであることだけを見る）
        let shown = String::from(r.clone());
        if shown != ja && shown != en {
            failures.push(format!(
                "{r:?}: String への変換が日英どちらの文とも違う: {shown}"
            ));
        }
    }
    report_all(failures);
}

/// 「見つからない」系は英語にも ` not found` を含む（リモートの HTTP 層が 404 へ寄せる判定を日英でそろえる）。
/// 設定の保存の断りは中身（データディレクトリを解決できない）も枠と同じ言語になる
#[test]
fn gui_側の口の断りの見つからないの読みと中身の言語() {
    let not_found = [
        HostRefusal::CommitNotFound("abc".into()),
        HostRefusal::WebViewNotFound {
            id: 1,
            list_hint: true,
        },
        HostRefusal::WebViewNotFound {
            id: 1,
            list_hint: false,
        },
    ];
    for r in &not_found {
        for lang in [Lang::Ja, Lang::En] {
            let text = r.text_in(lang);
            assert!(E::says_not_found(&text), "{lang:?}: {text}");
        }
    }
    // 見つからない系でないものは英語でも当たらない（404 へ寄せすぎない）
    for (r, _) in host_refusal_table() {
        if matches!(
            r,
            HostRefusal::CommitNotFound(_) | HostRefusal::WebViewNotFound { .. }
        ) {
            continue;
        }
        for lang in [Lang::Ja, Lang::En] {
            let text = r.text_in(lang);
            assert!(!E::says_not_found(&text), "{r:?} {lang:?}: {text}");
        }
    }
    let unresolved = HostRefusal::SettingsNotSaved(IoCause::DataDirUnresolved).text_in(Lang::En);
    assert!(has_japanese(&unresolved).is_none(), "{unresolved}");
    assert!(
        unresolved.starts_with("cannot save the settings: "),
        "{unresolved}"
    );
    // dispatch が載せる枠（operation failed: など）と中身が同じ言語でそろう
    let wrapped = E::Operation(HostRefusal::EditNotStarted.text_in(Lang::En)).text_in(Lang::En);
    assert!(has_japanese(&wrapped).is_none(), "{wrapped}");
}

/// GUI 側の口の本体（tako-app）: (path, 関数か impl の頭)。頭から、頭と同じ字下げの `}` まで
const HOST_IMPL_SCOPES: &[(&str, &str)] = &[
    (
        "crates/tako-app/src/main.rs",
        "impl WorkspaceHost for TakoApp {",
    ),
    (
        "crates/tako-app/src/main.rs",
        "impl SessionHost for TakoApp {",
    ),
    ("crates/tako-app/src/main.rs", "impl TmuxHost for TakoApp {"),
    (
        "crates/tako-app/src/main.rs",
        "impl UiStateHost for TakoApp {",
    ),
    (
        "crates/tako-app/src/main.rs",
        "impl PreviewHost for TakoApp {",
    ),
    (
        "crates/tako-app/src/main.rs",
        "impl RemoteHost for TakoApp {",
    ),
    (
        "crates/tako-app/src/main.rs",
        "impl WebViewHost for TakoApp {",
    ),
    (
        "crates/tako-app/src/main.rs",
        "impl SystemHost for TakoApp {",
    ),
    // 口がそのまま委ねる補助（断りの文は口の断りとして CLI / MCP へ届く）
    (
        "crates/tako-app/src/main.rs",
        "    fn answer_pending_paste(",
    ),
    (
        "crates/tako-app/src/main.rs",
        "    fn set_preview_editing_local(",
    ),
    (
        "crates/tako-app/src/main.rs",
        "    fn apply_preview_text_local(",
    ),
    (
        "crates/tako-app/src/main.rs",
        "    fn edit_preview_range_local(",
    ),
    (
        "crates/tako-app/src/main.rs",
        "    fn edit_preview_ranges_local(",
    ),
    (
        "crates/tako-app/src/main.rs",
        "    fn set_preview_cursor_local(",
    ),
    ("crates/tako-app/src/main.rs", "    fn save_preview_local("),
    (
        "crates/tako-app/src/main.rs",
        "    fn revert_preview_local(",
    ),
    (
        "crates/tako-app/src/main.rs",
        "    fn push_preview_remote_sync(",
    ),
    ("crates/tako-app/src/main.rs", "    fn preview_undo_local("),
    ("crates/tako-app/src/main.rs", "    fn preview_redo_local("),
    (
        "crates/tako-app/src/main.rs",
        "    fn open_preview_search_bar(",
    ),
    (
        "crates/tako-app/src/main.rs",
        "    fn preview_search_local(",
    ),
    (
        "crates/tako-app/src/main.rs",
        "    fn preview_replace_local(",
    ),
    (
        "crates/tako-app/src/main.rs",
        "    fn run_preview_command_local(",
    ),
    ("crates/tako-app/src/main.rs", "    fn ensure_video_player("),
    ("crates/tako-app/src/main.rs", "    fn create_webview("),
    (
        "crates/tako-app/src/chat_view.rs",
        "    pub(crate) fn chat_copy_dispatch(",
    ),
    (
        "crates/tako-app/src/chat_view.rs",
        "    pub(crate) fn copy_chat_message(",
    ),
    (
        "crates/tako-app/src/click_forward.rs",
        "    pub(crate) fn click_direct_pane(",
    ),
    (
        "crates/tako-app/src/sidebar.rs",
        "    pub(crate) fn host_set_tree_selection(",
    ),
    (
        "crates/tako-app/src/preview.rs",
        "    pub fn open(preview: &PreviewState)",
    ),
    (
        "crates/tako-app/src/preview.rs",
        "pub(crate) fn search_jump<K>(",
    ),
    // #2365 の続き（`op_err` の中身）: `web_navigate` / `web_eval` / `web_open` が委ねる Web ビューの口
    ("crates/tako-app/src/webview.rs", "    pub fn queued("),
    ("crates/tako-app/src/webview.rs", "    fn not_ready_error("),
    ("crates/tako-app/src/webview.rs", "    pub fn navigate("),
    ("crates/tako-app/src/webview.rs", "    fn navigate_pending("),
    ("crates/tako-app/src/webview.rs", "    pub fn eval("),
    ("crates/tako-app/src/webview.rs", "    pub fn retry("),
    ("crates/tako-app/src/webview.rs", "pub fn validate_url("),
    // #2365 の続き: 口の既定の実装（`host.rs`。GUI の居ないホスト = `examples/mcp_host` に届く）
    ("crates/tako-control/src/host.rs", "pub trait SessionHost {"),
    ("crates/tako-control/src/host.rs", "pub trait TmuxHost {"),
    ("crates/tako-control/src/host.rs", "pub trait UiStateHost {"),
    ("crates/tako-control/src/host.rs", "pub trait PreviewHost {"),
    ("crates/tako-control/src/host.rs", "pub trait WebViewHost {"),
    ("crates/tako-control/src/host.rs", "pub trait RemoteHost {"),
    ("crates/tako-control/src/host.rs", "pub trait SystemHost {"),
];

/// 断りではない日本語の呼び出し（診断の出力 = persist.log / stderr は日本語のまま。内部の印も）
const HOST_INTERNAL_CALLS: [&str; 6] = [
    "unreachable!(",
    ".expect(",
    "eprintln!(",
    "persist_diag(",
    "persist_log(",
    "webview_parent_diag(",
];

/// まだ移していない断りと、断りではない応答の注記（文の断片, 理由）。**断片がソースから消えたら
/// ここから外す**（下の番犬が「古い」と落とす = 表が縮む方向にしか動かない）
const HOST_DEFERRED: [(&str, &str); 1] = [(
    "結果は action=eval_result で回収",
    "web_eval の成功の応答の注記（断りではない）",
)];

/// `start..` の範囲（頭と同じ字下げの `}` まで）。tako-app のソースは途中に `#[cfg(test)] mod` の
/// 宣言を持つので、[`front_scope_lines`] の「単体テストの前まで」の切り方は使わない
fn item_lines<'a>(src: &'a str, head: &str) -> Option<Vec<(usize, &'a str)>> {
    let lines: Vec<&str> = src.lines().collect();
    let start = lines.iter().position(|l| l.contains(head))?;
    let indent = &lines[start][..lines[start].len() - lines[start].trim_start().len()];
    let close = format!("{indent}}}");
    let len = lines[start..].iter().position(|l| *l == close)?;
    Some(
        lines[start..=start + len]
            .iter()
            .enumerate()
            .map(|(i, l)| (start + i + 1, *l))
            .collect(),
    )
}

/// GUI 側の口の走査範囲の中で、断りに書かれた日本語の固定文の行（診断の出力・内部の印・
/// [`HOST_DEFERRED`] は外す）
fn host_japanese(lines: &[(usize, &str)]) -> Vec<(usize, String)> {
    japanese_outside(lines, &HOST_INTERNAL_CALLS)
        .into_iter()
        .filter(|(_, text)| !HOST_DEFERRED.iter().any(|(frag, _)| text.contains(frag)))
        .collect()
}

fn read_repo_file(path: &str) -> String {
    let full = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(path);
    std::fs::read_to_string(&full).unwrap_or_else(|e| panic!("{path} が読めない: {e}"))
}

#[test]
fn gui_側の口の本体に日本語の断りの固定文が無い() {
    let mut failures = Vec::new();
    let mut deferred_seen = [false; HOST_DEFERRED.len()];
    for (path, head) in HOST_IMPL_SCOPES {
        let src = read_repo_file(path);
        let Some(lines) = item_lines(&src, head) else {
            failures.push(format!(
                "{path}: 走査の範囲 `{head}` が見つからない（改名で番犬が空振りする。HOST_IMPL_SCOPES を直す）"
            ));
            continue;
        };
        for (line, text) in host_japanese(&lines) {
            failures.push(format!(
                "{path}:{line}: GUI 側の口の断りに日本語の固定文がある = dispatch がそのまま載せ、英語表示にも出る \
                 （tako_control::HostRefusal へバリアントを足し、日英の対を text_in に書く）: {text}"
            ));
        }
        for (i, (frag, _)) in HOST_DEFERRED.iter().enumerate() {
            if lines.iter().any(|(_, code)| code.contains(frag)) {
                deferred_seen[i] = true;
            }
        }
    }
    for (i, (frag, why)) in HOST_DEFERRED.iter().enumerate() {
        if !deferred_seen[i] {
            failures.push(format!(
                "HOST_DEFERRED の `{frag}`（{why}）がもうソースに無い = 移し終えたので表から外す"
            ));
        }
    }
    report_all(failures);
}

/// 番犬自身の検査: 植えた日本語の断りを名指し、診断の出力（行をまたぐ `eprintln!` も）・`expect`・
/// コメント・[`HOST_DEFERRED`] は見逃す。範囲は頭と同じ字下げの `}` までで、隣へはみ出さない
#[test]
fn gui_側の口の番犬は植えた日本語を名指しし診断と注記は見逃す() {
    let src = r#"impl PreviewHost for TakoApp {
    fn a(&mut self) -> Result<(), String> {
        // コメントの日本語は見ない
        eprintln!(
            "warning: 設定を保存できない: {e}"
        );
        let p = self.previews.get(&pane).expect("確認済み");
        if p.is_none() {
            return Err("プレビューペインではない".into());
        }
        let t = codes.get(i).ok_or(HostRefusal::NoCodeBlock)?;
        Err(format!("{n} 件が範囲外"))
    }
    fn b(&self) -> Value {
        json!({ "hint": "結果は action=eval_result で回収（未完なら pending: true）" })
    }
}
fn outside() {
    let _ = "範囲の外";
}
"#;
    let lines = item_lines(src, "impl PreviewHost for TakoApp {").expect("頭を引ける");
    let found: Vec<usize> = host_japanese(&lines).into_iter().map(|(l, _)| l).collect();
    assert_eq!(found, vec![9, 12], "植えた 2 か所だけを名指す");
    assert!(item_lines(src, "impl Absent for TakoApp {").is_none());
}

// ---- #2365 の続き: 会話のカタログ・会話の再開・端末ログの断り（`SessionRefusal`）と、OS の設定・統合の
// 操作（フルディスクアクセス・スリープ防止 / 蓋閉じ継続・シェル統合）の断り（`OsRefusal` + tako-core の
// `shell_integration::SiError`） ----
//
// dispatch の `sessions` / `logs` / 会話を保った再起動の下見と `tako_fda` / `tako_sleep_guard` /
// `tako_shell_integration` は、これらの口の `Err(String)`（日本語の固定文）を素通ししていた。日英の対は
// 3 つの型の `text_in` の網羅 match に置き、従来の `String` の口は日本語のまま（persist.log・復元の内訳・
// CLI の手元の表示）、dispatch だけが型の口（`*_typed`）を通す。ここでは
// (1) 全バリアントの日英と旧文のバイト一致、(2) 型の口の本体の断りの組み立て（`Err(` / `.map_err(` /
// `.ok_or(`）に日本語の固定文を書き足していないこと、(3) dispatch が日本語の口を呼んで断りに載せて
// いないことを `file:line` で名指す。成功の応答の注記（`Ok` の文・warnings・osascript のスクリプト）は
// 断りではないので見ない

use tako_control::platform::lid::{LidError, Rail};
use tako_control::platform::os_integration::{Launch, OsFeature, OsIntegrationError};
use tako_control::{OsRefusal, SessionRefusal};
use tako_core::shell_integration::{Delivery, SiError};

const SESSIONS_SRC: &str = include_str!("../src/sessions.rs");
const SESSIONS_PATH: &str = "crates/tako-control/src/sessions.rs";
const RESUME_LAUNCH_SRC: &str = include_str!("../src/resume_launch.rs");
const RESUME_LAUNCH_PATH: &str = "crates/tako-control/src/resume_launch.rs";
const WORKER_MCP_SRC: &str = include_str!("../src/worker_mcp.rs");
const WORKER_MCP_PATH: &str = "crates/tako-control/src/worker_mcp.rs";
// フルディスクアクセスの型の口 `open_settings_typed` は #2859 で境界 B15 へ移した（`fda.rs` は re-export）
const FDA_SRC: &str = include_str!("../src/platform/fda.rs");
const FDA_PATH: &str = "crates/tako-control/src/platform/fda.rs";
const SLEEP_GUARD_SRC: &str = include_str!("../src/sleep_guard.rs");
const SLEEP_GUARD_PATH: &str = "crates/tako-control/src/sleep_guard.rs";
const SHELL_INTEGRATION_SRC: &str = include_str!("../src/shell_integration.rs");
const SHELL_INTEGRATION_PATH: &str = "crates/tako-control/src/shell_integration.rs";
const CORE_SHELL_INTEGRATION_SRC: &str = include_str!("../../tako-core/src/shell_integration.rs");
const CORE_SHELL_INTEGRATION_PATH: &str = "crates/tako-core/src/shell_integration.rs";
const SESSION_REFUSAL_SRC: &str = include_str!("../src/session_refusal.rs");
const SESSION_REFUSAL_PATH: &str = "crates/tako-control/src/session_refusal.rs";
const OS_REFUSAL_SRC: &str = include_str!("../src/os_refusal.rs");
const OS_REFUSAL_PATH: &str = "crates/tako-control/src/os_refusal.rs";

/// `SessionRefusal` の通し番号（網羅 match = バリアントを足すとここがコンパイルで落ちる）
fn session_refusal_index(r: &SessionRefusal) -> usize {
    match r {
        SessionRefusal::CatalogHomeUnresolved => 0,
        SessionRefusal::CatalogRead(_) => 1,
        SessionRefusal::CatalogParse(_) => 2,
        SessionRefusal::SessionNotFound(_) => 3,
        SessionRefusal::SessionAmbiguous { .. } => 4,
        SessionRefusal::InvalidSessionId => 5,
        SessionRefusal::ResumeUnsupported(_) => 6,
        SessionRefusal::TranscriptMissing(_) => 7,
        SessionRefusal::Config(_) => 8,
        SessionRefusal::MasterAgentNotClaude { .. } => 9,
        SessionRefusal::PromptDir(_) => 10,
        SessionRefusal::PromptWrite(_) => 11,
        SessionRefusal::McpSettingsDir { .. } => 12,
        SessionRefusal::McpSettingsWrite(_) => 13,
        SessionRefusal::LogUnreadable { .. } => 14,
        // #2365 の続き: 突然死からの復旧（`resume_launch::registry_resume_launch`）
        SessionRefusal::DeathResumeClaudeOnly(_) => 15,
        SessionRefusal::DeathResumeNoSession => 16,
        SessionRefusal::DeathResumeUnbuildable => 17,
    }
}
const SESSION_REFUSAL_VARIANTS: usize = 18;

/// 見本と #2365 より前の固定文（sessions / resume_launch / worker_mcp / pane_log が書いていた文を見本の値で展開）
fn session_refusal_table() -> Vec<(SessionRefusal, String)> {
    let yaml = YamlReason::Located {
        kind: YamlProblem::Syntax,
        at: Some((1, 11)),
    };
    vec![
        (
            SessionRefusal::CatalogHomeUnresolved,
            "ホームディレクトリが取得できない".into(),
        ),
        (
            SessionRefusal::CatalogRead("Permission denied (os error 13)".into()),
            "sessions.yaml の読み取りに失敗: Permission denied (os error 13)".into(),
        ),
        (
            SessionRefusal::CatalogParse(yaml.clone()),
            format!("sessions.yaml のパースに失敗: {}", yaml.text_in(Lang::Ja)),
        ),
        (
            SessionRefusal::SessionNotFound("nope".into()),
            "セッション 'nope' がカタログに見つからない（tako sessions list で確認）".into(),
        ),
        (
            SessionRefusal::SessionAmbiguous {
                prefix: "aaaa".into(),
                count: 2,
                candidates: vec!["aaaa1111".into(), "aaaa2222".into()],
            },
            "セッション 'aaaa' の候補が 2 件ある（もう少し長い ID を指定）: aaaa1111, aaaa2222"
                .into(),
        ),
        (
            SessionRefusal::InvalidSessionId,
            "session_id の形式が不正".into(),
        ),
        (
            SessionRefusal::ResumeUnsupported("local".into()),
            "agent 'local' のセッションは resume 非対応（対応: claude / codex / agy）".into(),
        ),
        (
            SessionRefusal::TranscriptMissing("aaaa1111".into()),
            "会話 aaaa1111 の記録（claude の transcript）が見つからない。\
             削除されたか、登録されていない設定 dir にある（`tako orchestrator accounts list`）"
                .into(),
        ),
        (
            SessionRefusal::Config(ConfigError::ProfileEnvReserved(vec!["TAKO_SOCKET".into()])),
            "プロファイルの env に tako 内部変数が含まれている（上書き禁止）: TAKO_SOCKET".into(),
        ),
        (
            SessionRefusal::MasterAgentNotClaude {
                profile: "codexm".into(),
                agent: "codex".into(),
            },
            "プロファイル 'codexm' のエージェントは codex なので claude の会話を\
             その組み立てで再開できない（`tako sessions resume <id>` で開く）"
                .into(),
        ),
        (
            SessionRefusal::PromptDir("Not a directory (os error 20)".into()),
            "system prompt の保存先を作れない: Not a directory (os error 20)".into(),
        ),
        (
            SessionRefusal::PromptWrite("Is a directory (os error 21)".into()),
            "system prompt の書き出しに失敗: Is a directory (os error 21)".into(),
        ),
        (
            SessionRefusal::McpSettingsDir {
                dir: "/tmp/x2365".into(),
                error: "Permission denied (os error 13)".into(),
            },
            "/tmp/x2365 を作れない: Permission denied (os error 13)".into(),
        ),
        (
            SessionRefusal::McpSettingsWrite(WriteError::NoParent("/x2365".into())),
            "親ディレクトリがない: /x2365".into(),
        ),
        (
            SessionRefusal::LogUnreadable {
                path: "/tmp/c1.log".into(),
                error: "Permission denied (os error 13)".into(),
            },
            "ログを読めない (/tmp/c1.log): Permission denied (os error 13)".into(),
        ),
        (
            SessionRefusal::DeathResumeClaudeOnly(Some("codex".into())),
            "突然死からの復旧は claude の worker だけ（この worker は codex）".into(),
        ),
        (
            SessionRefusal::DeathResumeNoSession,
            "この worker は会話 ID が未検出なので再開できない（起動直後に落ちた・まだ走査されていない）"
                .into(),
        ),
        (
            SessionRefusal::DeathResumeUnbuildable,
            "この worker の系統は spawn と同じ組み立てで再開できない".into(),
        ),
    ]
}

/// `OsRefusal` の通し番号
fn os_refusal_index(r: &OsRefusal) -> usize {
    match r {
        OsRefusal::FdaPanelUnopenable => 0,
        OsRefusal::FdaMacOnly => 1,
        OsRefusal::BatteryFloorOutOfRange(_) => 2,
        OsRefusal::LidUnsupported => 3,
        OsRefusal::OsascriptFailed(_) => 4,
        OsRefusal::UserCanceled => 5,
        OsRefusal::SudoersInstallFailed(_) => 6,
        OsRefusal::UnknownShellIntegrationAction(_) => 7,
        OsRefusal::ShellIntegration(_) => 8,
        OsRefusal::SudoersRemoveFailed(_) => 9,
        OsRefusal::LidTeardownFailed(_) => 10,
        OsRefusal::BatterySettingsUnopenable(_) => 11,
        OsRefusal::BatterySettingsMacOnly => 12,
        OsRefusal::Integration(_) => 13,
    }
}
const OS_REFUSAL_VARIANTS: usize = 14;

/// `SiError`（tako-core）の通し番号
fn si_error_index(e: &SiError) -> usize {
    match e {
        SiError::WriteScripts(_) => 0,
        SiError::NothingToUninstall(Delivery::Automatic) => 1,
        SiError::NothingToUninstall(Delivery::Launch) => 2,
        SiError::ProfileUnreadable { .. } => 3,
        SiError::BackupFailed { .. } => 4,
        SiError::ProfileDeleteFailed { .. } => 5,
        SiError::ProfileRewriteFailed { .. } => 6,
    }
}
const SI_ERROR_VARIANTS: usize = 7;

fn si_error_table() -> Vec<(SiError, &'static str)> {
    let at = |path: &str| {
        (
            path.to_string(),
            "Permission denied (os error 13)".to_string(),
        )
    };
    let (p, e) = at("C:/Users/winuser/Documents/PowerShell/profile.ps1");
    vec![
        (
            SiError::WriteScripts("Not a directory (os error 20)".into()),
            "統合スクリプトを書き出せません: Not a directory (os error 20)",
        ),
        (
            SiError::NothingToUninstall(Delivery::Automatic),
            "この環境のシェル統合は環境変数の注入だけで完結するため、解除する配置がありません",
        ),
        (
            SiError::NothingToUninstall(Delivery::Launch),
            "この環境のシェル統合は tako がペインの PowerShell を起こすときの起動引数で読ませるため、\
             解除する配置がありません（以前の版が $PROFILE に置いた管理ブロックも残っていません）",
        ),
        (
            SiError::ProfileUnreadable {
                path: p.clone(),
                error: e.clone(),
            },
            "C:/Users/winuser/Documents/PowerShell/profile.ps1 を読めません: Permission denied (os error 13)",
        ),
        (
            SiError::BackupFailed {
                path: format!("{p}.pre-v1.bak"),
                error: e.clone(),
            },
            "退避に失敗したので取り除かない（C:/Users/winuser/Documents/PowerShell/profile.ps1.pre-v1.bak）: \
             Permission denied (os error 13)",
        ),
        (
            SiError::ProfileDeleteFailed {
                path: p.clone(),
                error: e.clone(),
            },
            "C:/Users/winuser/Documents/PowerShell/profile.ps1 を削除できません: Permission denied (os error 13)",
        ),
        (
            SiError::ProfileRewriteFailed { path: p, error: e },
            "C:/Users/winuser/Documents/PowerShell/profile.ps1 を書き換えられません: Permission denied (os error 13)",
        ),
    ]
}

fn os_refusal_table() -> Vec<(OsRefusal, &'static str)> {
    vec![
        (
            OsRefusal::FdaPanelUnopenable,
            "システム設定のフルディスクアクセスパネルを開けませんでした",
        ),
        (
            OsRefusal::FdaMacOnly,
            "フルディスクアクセスは macOS 専用の機能です",
        ),
        (
            OsRefusal::BatteryFloorOutOfRange(1),
            "残量下限は 5〜90 の範囲で指定してください（指定値: 1）",
        ),
        (
            OsRefusal::LidUnsupported,
            "この OS では蓋閉じ継続に対応していません",
        ),
        (
            OsRefusal::OsascriptFailed("No such file or directory (os error 2)".into()),
            "osascript の実行に失敗: No such file or directory (os error 2)",
        ),
        (OsRefusal::UserCanceled, "ユーザーがキャンセルしました"),
        (
            OsRefusal::SudoersInstallFailed("ERROR: visudo".into()),
            "sudoers 登録に失敗: ERROR: visudo",
        ),
        (
            OsRefusal::UnknownShellIntegrationAction("bogus".into()),
            "不明な action: \"bogus\"（status / install / uninstall のいずれか）",
        ),
        (
            OsRefusal::ShellIntegration(SiError::NothingToUninstall(Delivery::Automatic)),
            "この環境のシェル統合は環境変数の注入だけで完結するため、解除する配置がありません",
        ),
        // ---- #2365 の続き: 枠と中身（`platform::lid` / `os_integration`）を一緒に移したもの ----
        (
            OsRefusal::SudoersRemoveFailed("ERROR: rm".into()),
            "sudoers 削除に失敗: ERROR: rm",
        ),
        (
            OsRefusal::LidTeardownFailed(LidError::WriteSetting {
                rail: Rail::Ac,
                rc: 5,
            }),
            "蓋閉じ継続の解除に失敗: 蓋の設定を書けません（Ac, rc=5）",
        ),
        (
            OsRefusal::BatterySettingsUnopenable(OsIntegrationError::Spawn {
                what: Launch::Url,
                error: "No such file or directory (os error 2)".into(),
            }),
            "System Settings を開けません: URL を開けない: No such file or directory (os error 2)",
        ),
        (OsRefusal::BatterySettingsMacOnly, "macOS 以外では非対応"),
        (
            OsRefusal::Integration(OsIntegrationError::TrashFailed(
                "No such file or directory (os error 2)".into(),
            )),
            "ゴミ箱への移動に失敗: No such file or directory (os error 2)",
        ),
    ]
}

/// 表の 1 行の検査（日本語は旧文とバイト一致・英語に日本語が無い・日英が違う・`into_ja` は日本語の文）
fn check_refusal_row(
    failures: &mut Vec<String>,
    what: String,
    old: &str,
    ja: String,
    en: String,
    into_ja: String,
) {
    if ja != old {
        failures.push(format!(
            "{what}: 日本語が #2365 より前と違う\n  want: {old}\n  got:  {ja}"
        ));
    }
    if let Some(c) = has_japanese(&en) {
        failures.push(format!("{what}: 英語に日本語（{c}）が混ざる: {en}"));
    }
    if ja == en {
        failures.push(format!("{what}: 日英が同じ文（英語の書き忘れ）: {en}"));
    }
    if into_ja != ja {
        failures.push(format!("{what}: into_ja が text_in(Ja) と違う"));
    }
}

#[test]
fn 会話とosの設定の断りは全バリアントが日英を持ち日本語は2365より前の固定文とバイト一致() {
    let sessions = session_refusal_table();
    let samples: Vec<SessionRefusal> = sessions.iter().map(|(r, _)| r.clone()).collect();
    covers_every(
        &samples,
        session_refusal_index,
        SESSION_REFUSAL_VARIANTS,
        "SessionRefusal",
    );
    let os = os_refusal_table();
    let samples: Vec<OsRefusal> = os.iter().map(|(r, _)| r.clone()).collect();
    covers_every(&samples, os_refusal_index, OS_REFUSAL_VARIANTS, "OsRefusal");
    let si = si_error_table();
    let samples: Vec<SiError> = si.iter().map(|(e, _)| e.clone()).collect();
    covers_every(&samples, si_error_index, SI_ERROR_VARIANTS, "SiError");

    let mut failures = Vec::new();
    for (r, old) in &sessions {
        // 日英の対を書いた行を添える（#2365 の続き: 落ちたときに腕を名指す）
        let at = |lang| {
            where_written(
                SESSION_REFUSAL_SRC,
                SESSION_REFUSAL_PATH,
                "impl SessionRefusal {",
                &format!("{r:?}"),
                lang,
            )
        };
        check_refusal_row(
            &mut failures,
            format!("{r:?}（日本語 {} / 英語 {}）", at(Lang::Ja), at(Lang::En)),
            old,
            r.text_in(Lang::Ja),
            r.text_in(Lang::En),
            r.clone().into_ja(),
        );
    }
    for (r, old) in &os {
        check_refusal_row(
            &mut failures,
            format!("{r:?}"),
            old,
            r.text_in(Lang::Ja),
            r.text_in(Lang::En),
            r.clone().into_ja(),
        );
    }
    for (e, old) in &si {
        check_refusal_row(
            &mut failures,
            format!("{e:?}"),
            old,
            e.text_in(Lang::Ja),
            e.text_in(Lang::En),
            e.clone().into_ja(),
        );
    }
    report_all(failures);
}

/// 「見つからない」系は英語にも ` not found` を含む（リモートの HTTP 層が 404 へ寄せる判定を日英でそろえる）。
/// 候補が複数・形式の不正は「見つからない」ではない。包み（`Config` / `PromptDir` ほか）の中身も同じ言語
#[test]
fn 会話とosの設定の断りの見つからないの読みと包みの言語() {
    for r in [
        SessionRefusal::SessionNotFound("nope".into()),
        SessionRefusal::TranscriptMissing("aaaa1111".into()),
    ] {
        for lang in [Lang::Ja, Lang::En] {
            let text = r.text_in(lang);
            assert!(E::says_not_found(&text), "{lang:?}: {text}");
        }
    }
    for r in [
        SessionRefusal::SessionAmbiguous {
            prefix: "aaaa".into(),
            count: 2,
            candidates: vec!["aaaa1111".into(), "aaaa2222".into()],
        },
        SessionRefusal::InvalidSessionId,
    ] {
        for lang in [Lang::Ja, Lang::En] {
            let text = r.text_in(lang);
            assert!(!E::says_not_found(&text), "{lang:?}: {text}");
        }
    }
    // 包みの文は中身の型の表と同じ文（2 か所に書いて食い違わない）
    let config = ConfigError::ProfileNotFound {
        kind: Some(ProfileKind::Master),
        name: "p".into(),
        path: "/tmp/p.yaml".into(),
    };
    let wrapped = SessionRefusal::Config(config.clone());
    let write = WriteError::NoParent("/x".into());
    for lang in [Lang::Ja, Lang::En] {
        assert_eq!(wrapped.text_in(lang), config.text_in(lang));
        assert_eq!(
            SessionRefusal::McpSettingsWrite(write.clone()).text_in(lang),
            write.text_in(lang)
        );
        assert_eq!(
            SessionRefusal::PromptDir("e".into()).text_in(lang),
            Reason::SystemPromptDirFailed("e".into()).text_in(lang)
        );
        assert_eq!(
            OsRefusal::UnknownShellIntegrationAction("x".into()).text_in(lang),
            Reason::UnknownValue {
                key: "action",
                got: "x".into(),
                allowed: "status / install / uninstall".into(),
            }
            .text_in(lang)
        );
    }
    // dispatch へ載せる口は枠（invalid parameter:）と中身を同じ言語で組む
    assert_eq!(
        E::InvalidParams(OsRefusal::BatteryFloorOutOfRange(91).text_in(Lang::En)).text_in(Lang::En),
        "invalid parameter: the battery floor must be between 5 and 90 (got: 91)"
    );
}

/// 断りの組み立ての中の日本語の固定文（`Err(` / `.map_err(` / `.ok_or(` / `.ok_or_else(` の呼び出しの
/// 閉じ括弧まで）。成功の応答の注記（`Ok` の文・warnings・スクリプトの中身）とコメントは見ない
fn refusal_japanese(lines: &[(usize, &str)]) -> Vec<(usize, String)> {
    const MARKS: [&str; 4] = ["Err(", ".map_err(", ".ok_or(", ".ok_or_else("];
    let mut out = Vec::new();
    let mut depth = 0i32;
    for (line, code) in lines {
        if code.trim_start().starts_with("//") {
            continue;
        }
        // 断りの組み立ての中か（行をまたぐときは閉じ括弧まで）
        let from = if depth > 0 {
            Some(0)
        } else {
            MARKS.iter().filter_map(|m| code.find(m)).min()
        };
        let Some(from) = from else {
            continue;
        };
        let tail = &code[from..];
        depth =
            (depth + tail.matches('(').count() as i32 - tail.matches(')').count() as i32).max(0);
        if let Some(c) = line_literals(tail).iter().find_map(|lit| has_japanese(lit)) {
            out.push((*line, format!("（{c}）{}", code.trim())));
        }
    }
    out
}

/// 型の口の本体（断りの文は `SessionRefusal` / `OsRefusal` / `SiError` にだけ置く）
const SESSION_OS_REFUSAL_SCOPES: &[(&str, &str, Span)] = &[
    (
        SESSIONS_PATH,
        SESSIONS_SRC,
        Span::Item("    pub fn load_from_typed("),
    ),
    (
        SESSIONS_PATH,
        SESSIONS_SRC,
        Span::Item("    pub fn load_typed("),
    ),
    (
        SESSIONS_PATH,
        SESSIONS_SRC,
        Span::Item("    pub fn resolve_id_typed("),
    ),
    (
        SESSIONS_PATH,
        SESSIONS_SRC,
        Span::Item("pub fn list_payload_typed("),
    ),
    (
        SESSIONS_PATH,
        SESSIONS_SRC,
        Span::Item("pub fn show_payload_typed("),
    ),
    (
        SESSIONS_PATH,
        SESSIONS_SRC,
        Span::Item("pub fn resume_command_typed("),
    ),
    (
        SESSIONS_PATH,
        SESSIONS_SRC,
        Span::Item("fn resume_command_with_env("),
    ),
    (
        RESUME_LAUNCH_PATH,
        RESUME_LAUNCH_SRC,
        Span::Item("    pub fn materialize_typed("),
    ),
    (
        RESUME_LAUNCH_PATH,
        RESUME_LAUNCH_SRC,
        Span::Item("pub fn resume_launch_typed("),
    ),
    (
        RESUME_LAUNCH_PATH,
        RESUME_LAUNCH_SRC,
        Span::Item("pub fn resume_launch_in_typed("),
    ),
    (
        RESUME_LAUNCH_PATH,
        RESUME_LAUNCH_SRC,
        Span::Item("fn no_transcript("),
    ),
    (
        RESUME_LAUNCH_PATH,
        RESUME_LAUNCH_SRC,
        Span::Item("pub fn worker_resume_launch_typed("),
    ),
    (
        RESUME_LAUNCH_PATH,
        RESUME_LAUNCH_SRC,
        Span::Item("fn resume_profile_launch("),
    ),
    (
        RESUME_LAUNCH_PATH,
        RESUME_LAUNCH_SRC,
        Span::Item("fn resume_worker_launch("),
    ),
    (
        RESUME_LAUNCH_PATH,
        RESUME_LAUNCH_SRC,
        Span::Item("fn load_profile_for_resume("),
    ),
    (
        WORKER_MCP_PATH,
        WORKER_MCP_SRC,
        Span::Item("    pub fn materialize_typed("),
    ),
    (
        WORKER_MCP_PATH,
        WORKER_MCP_SRC,
        Span::Item("fn write_settings("),
    ),
    (
        ORCH_MOD_PATH,
        ORCH_MOD_SRC,
        Span::Item("pub fn build_master_cmd_with_plan_in_typed("),
    ),
    (FDA_PATH, FDA_SRC, Span::Item("pub fn open_settings_typed(")),
    (
        SLEEP_GUARD_PATH,
        SLEEP_GUARD_SRC,
        Span::Item("pub fn parse_battery_floor_typed("),
    ),
    (
        SLEEP_GUARD_PATH,
        SLEEP_GUARD_SRC,
        Span::Item("pub fn prepare_lid_control_typed("),
    ),
    (
        SLEEP_GUARD_PATH,
        SLEEP_GUARD_SRC,
        Span::Item("pub fn install_sudoers_typed("),
    ),
    (
        SLEEP_GUARD_PATH,
        SLEEP_GUARD_SRC,
        Span::Item("pub fn teardown_lid_control_typed("),
    ),
    (
        SLEEP_GUARD_PATH,
        SLEEP_GUARD_SRC,
        Span::Item("pub fn remove_sudoers_typed("),
    ),
    // #2365 の続き: 結果を型で返す口（`LidControlDone`。CLI の行が表示言語で組む）
    (
        SLEEP_GUARD_PATH,
        SLEEP_GUARD_SRC,
        Span::Item("pub fn prepare_lid_control_done("),
    ),
    (
        SLEEP_GUARD_PATH,
        SLEEP_GUARD_SRC,
        Span::Item("pub fn teardown_lid_control_done("),
    ),
    (
        SLEEP_GUARD_PATH,
        SLEEP_GUARD_SRC,
        Span::Item("pub fn remove_sudoers_done("),
    ),
    (
        SLEEP_GUARD_PATH,
        SLEEP_GUARD_SRC,
        Span::Item("pub fn open_battery_settings_typed("),
    ),
    (
        SHELL_INTEGRATION_PATH,
        SHELL_INTEGRATION_SRC,
        Span::Item("pub fn run_typed("),
    ),
    (
        CORE_SHELL_INTEGRATION_PATH,
        CORE_SHELL_INTEGRATION_SRC,
        Span::Item("pub fn install_typed("),
    ),
    (
        CORE_SHELL_INTEGRATION_PATH,
        CORE_SHELL_INTEGRATION_SRC,
        Span::Item("pub fn uninstall_typed("),
    ),
    (
        CORE_SHELL_INTEGRATION_PATH,
        CORE_SHELL_INTEGRATION_SRC,
        Span::Item("pub fn strip_legacy_block_typed("),
    ),
    (
        SESSION_REFUSAL_PATH,
        SESSION_REFUSAL_SRC,
        Span::Item("    pub fn operation("),
    ),
    (
        OS_REFUSAL_PATH,
        OS_REFUSAL_SRC,
        Span::Item("    pub fn invalid("),
    ),
    (
        OS_REFUSAL_PATH,
        OS_REFUSAL_SRC,
        Span::Item("    pub fn operation("),
    ),
];

#[test]
fn 会話とosの設定の型の口の断りに日本語の固定文が無い() {
    let mut failures = Vec::new();
    for (path, src, span) in SESSION_OS_REFUSAL_SCOPES {
        let Some(lines) = client_store_lines(src, span) else {
            failures.push(format!(
                "{path}: 走査の範囲 {} が見つからない（改名で番犬が空振りする。\
                 SESSION_OS_REFUSAL_SCOPES を直す）",
                span_name(span)
            ));
            continue;
        };
        for (line, text) in refusal_japanese(&lines) {
            failures.push(format!(
                "{path}:{line}: 型の口の断りに日本語の固定文がある = 英語表示にもそのまま出る \
                 （SessionRefusal / OsRefusal / SiError へバリアントを足し、日英の対を text_in に書く）: {text}"
            ));
        }
    }
    report_all(failures);
}

/// dispatch が呼んではいけない日本語の口（型の口 `*_typed` の外側）。蓋閉じ継続の解除・Battery の
/// 設定を開く口とファイル操作（`os_integration`）は、中身の `platform::lid` / `os_integration` の文と
/// 一緒に移した（#2365 の続き）
const JA_SESSION_OS_CALLS: [&str; 17] = [
    "sessions::list_payload(",
    "sessions::show_payload(",
    "SessionCatalog::load()",
    ".resolve_id(",
    "resume_launch::resume_launch(",
    "resume_launch::resume_launch_in(",
    ".materialize()",
    "fda::open_settings()",
    "sleep_guard::parse_battery_floor(",
    "sleep_guard::prepare_lid_control()",
    "shell_integration::run(",
    "sleep_guard::teardown_lid_control()",
    "sleep_guard::open_battery_settings()",
    "os_integration::reveal(",
    "os_integration::open_default(",
    "os_integration::open_with(",
    "os_integration::move_to_trash(",
];

/// dispatch の本体で、日本語の口を呼んで断りに載せている行（断りを捨てる文は見ない）
fn ja_session_os_calls(lines: &[(usize, &str)]) -> Vec<(usize, &'static str, String)> {
    let mut out = Vec::new();
    for (i, (line, code)) in lines.iter().enumerate() {
        if code.trim_start().starts_with("//") {
            continue;
        }
        if let Some(call) = JA_SESSION_OS_CALLS.iter().find(|c| code.contains(*c)) {
            if !statement_discards_error(lines, i) {
                out.push((*line, *call, code.trim().to_string()));
            }
        }
    }
    out
}

#[test]
fn dispatch_は会話とosの設定の断りを日本語の口から載せない() {
    let lines = dispatch_code_lines();
    let mut failures = Vec::new();
    for (line, call, code) in ja_session_os_calls(&lines) {
        failures.push(format!(
            "{DISPATCH_PATH}:{line}: dispatch が日本語の口 `{call}…)` の断りを載せている = 英語表示でも \
             中身だけ日本語で混ざる（`*_typed` を呼んで SessionRefusal / OsRefusal の operation / invalid で載せる）: {code}"
        ));
    }
    report_all(failures);
}

/// 番犬自身の検査: 断りの組み立ての中の日本語（行をまたぐ `Err(format!(` も）だけを名指し、
/// `Ok` の文・warnings・コメント・断りを捨てる文は見逃す
#[test]
fn 会話とosの設定の番犬の境界() {
    let src = r#"pub fn a_typed() -> Result<String, OsRefusal> {
    // Err("コメントの日本語は見ない")
    warnings.push(format!("既定プロファイルで再開した"));
    if x {
        return Ok("この OS では追加の権限も登録も不要です".to_string());
    }
    let p = path().ok_or("ホームディレクトリが取得できない")?;
    let q = run().map_err(|e| OsRefusal::OsascriptFailed(e.to_string()))?;
    Err(format!(
        "sudoers 登録に失敗: {}",
        detail
    ))
}
"#;
    let lines = front_scope_lines(src, Some("pub fn a_typed(")).expect("頭を引ける");
    let found: Vec<usize> = refusal_japanese(&lines)
        .into_iter()
        .map(|(l, _)| l)
        .collect();
    assert_eq!(found, vec![7, 10], "断りの日本語の 2 か所だけを名指す");

    let dispatch = r#"fn d() {
    // crate::sessions::show_payload(&id) はコメント
    let a = crate::sessions::show_payload(&id).map_err(DispatchError::Operation)?;
    let catalog = crate::sessions::SessionCatalog::load().ok();
    let b = crate::sessions::show_payload_typed(&id).map_err(SessionRefusal::operation)?;
    crate::shell_integration::run(action.as_deref()).map_err(DispatchError::InvalidParams)
}
"#;
    let lines = front_scope_lines(dispatch, Some("fn d(")).expect("頭を引ける");
    let found: Vec<usize> = ja_session_os_calls(&lines)
        .into_iter()
        .map(|(l, _, _)| l)
        .collect();
    assert_eq!(found, vec![3, 6], "日本語の口の 2 か所だけを名指す");
}

// ---- #2365 の続き: 更新の口（tako-app の `update_checker`）と、tako-core の文を GUI がそのまま返す 5 系統
// （`open_plan` の行・桁・行指定 = `PlanRefusal`・`PreviewViewState::apply` = `ViewRefusal`・
// `PreviewOutline::target` = `OutlineRefusal`・`preview_limit::Truncation::edit_refusal`・`mouse_forward` の
// クリック = `ClickRefusal`）と、変更履歴の取得の打ち切り（`git::HistoryTimedOut`） ----
//
// 以前は GUI（と dispatch）がこれらの日本語の固定文をそのまま返していた。日英の対は各型の `text_in` の
// 網羅 match に置き、`Display` / `From<_> for String` は組んだその場の表示言語。更新の口の型
// （`UpdateRefusal` / `UpdateNote` / `CheckError` / `InstallerError`）は tako-app（バイナリ）にあるので、
// 表の検査は tako-app の単体テスト（`update_checker::tests::更新の口の断りは全バリアントが日英を持ち…`）が
// 持ち、ここでは (1) tako-core の型の全バリアントの日英と旧文のバイト一致、(2) 断りの組み立て（`Err(` /
// `.map_err(` / `.ok_or(`）に日本語の固定文を書き足していないことを `file:line` で名指す

use tako_core::git::HistoryTimedOut;
use tako_core::mouse_forward::{ClickRefusal, Encoding, TakoReason};
use tako_core::open_plan::{PlanRefusal, PreviewRoute};
use tako_core::{OutlineRefusal, ViewRefusal};

const OPEN_PLAN_SRC: &str = include_str!("../../tako-core/src/open_plan.rs");
const OPEN_PLAN_PATH: &str = "crates/tako-core/src/open_plan.rs";
const PREVIEW_VIEW_SRC: &str = include_str!("../../tako-core/src/preview_view.rs");
const PREVIEW_VIEW_PATH: &str = "crates/tako-core/src/preview_view.rs";
const PREVIEW_OUTLINE_SRC: &str = include_str!("../../tako-core/src/preview_outline.rs");
const PREVIEW_OUTLINE_PATH: &str = "crates/tako-core/src/preview_outline.rs";
const PREVIEW_LIMIT_SRC: &str = include_str!("../../tako-core/src/preview_limit.rs");
const PREVIEW_LIMIT_PATH: &str = "crates/tako-core/src/preview_limit.rs";
const MOUSE_FORWARD_SRC: &str = include_str!("../../tako-core/src/mouse_forward.rs");
const MOUSE_FORWARD_PATH: &str = "crates/tako-core/src/mouse_forward.rs";
const GIT_SRC: &str = include_str!("../../tako-core/src/git.rs");
const GIT_PATH: &str = "crates/tako-core/src/git.rs";
const UPDATE_CHECKER_SRC: &str = include_str!("../../tako-app/src/update_checker.rs");
const UPDATE_CHECKER_PATH: &str = "crates/tako-app/src/update_checker.rs";
const INSTALLER_UPDATE_SRC: &str = include_str!("../../tako-app/src/platform/installer_update.rs");
const INSTALLER_UPDATE_PATH: &str = "crates/tako-app/src/platform/installer_update.rs";

/// 通し番号（網羅 match = バリアントを足すと見本の表を足すまでここが E0004 で落ちる）
fn plan_refusal_index(r: &PlanRefusal) -> usize {
    match r {
        PlanRefusal::LineNotOneBased => 0,
        PlanRefusal::ColumnNotOneBased => 1,
        PlanRefusal::NoLinesIn(_) => 2,
    }
}
const PLAN_REFUSAL_VARIANTS: usize = 3;

fn view_refusal_index(r: &ViewRefusal) -> usize {
    match r {
        ViewRefusal::ZoomOutOfRange => 0,
        ViewRefusal::PageZero => 1,
        ViewRefusal::PanNotFinite => 2,
    }
}
const VIEW_REFUSAL_VARIANTS: usize = 3;

fn outline_refusal_index(r: &OutlineRefusal) -> usize {
    match r {
        OutlineRefusal::ItemZero => 0,
        OutlineRefusal::OutOfRange { .. } => 1,
    }
}
const OUTLINE_REFUSAL_VARIANTS: usize = 2;

fn click_refusal_index(r: &ClickRefusal) -> usize {
    match r {
        ClickRefusal::NotForwarded(_) => 0,
        ClickRefusal::Unrepresentable { .. } => 1,
        ClickRefusal::ContainerUnresolved => 2,
    }
}
const CLICK_REFUSAL_VARIANTS: usize = 3;

fn truncation_index(t: &Truncation) -> usize {
    match t {
        Truncation::Bytes { .. } => 0,
        Truncation::Lines { .. } => 1,
    }
}
const TRUNCATION_VARIANTS: usize = 2;

/// 見本と #2365 より前の日本語（旧実装の固定文を同じ値で組んだ文）
fn plan_refusal_table() -> Vec<(PlanRefusal, &'static str)> {
    vec![
        (
            PlanRefusal::LineNotOneBased,
            "行番号は 1 始まり（0 以下は指定できない）",
        ),
        (
            PlanRefusal::ColumnNotOneBased,
            "桁番号は 1 始まり（0 以下は指定できない）",
        ),
        (
            PlanRefusal::NoLinesIn(PreviewRoute::Image),
            "行を指定して開けるのはテキスト（code / markdown）だけ: image",
        ),
        (
            PlanRefusal::NoLinesIn(PreviewRoute::Pdf),
            "行を指定して開けるのはテキスト（code / markdown）だけ: pdf",
        ),
    ]
}

fn view_refusal_table() -> Vec<(ViewRefusal, &'static str)> {
    vec![
        (
            ViewRefusal::ZoomOutOfRange,
            "ズーム倍率は 25%〜400% の範囲で指定する",
        ),
        (ViewRefusal::PageZero, "ページは 1 以上で指定する"),
        (ViewRefusal::PanNotFinite, "パン量は有限の数で指定する"),
    ]
}

fn outline_refusal_table() -> Vec<(OutlineRefusal, &'static str)> {
    vec![
        (
            OutlineRefusal::ItemZero,
            "アウトライン項目は 1 以上で指定する",
        ),
        (
            OutlineRefusal::OutOfRange { item: 9, total: 3 },
            "アウトライン項目の範囲外: 9（全 3 件）",
        ),
    ]
}

fn click_refusal_table() -> Vec<(ClickRefusal, &'static str)> {
    vec![
        (
            ClickRefusal::NotForwarded(TakoReason::NotRequested),
            "このペインのアプリはマウス報告を要求していない（not_requested）。シェル・less 等へのクリックは意味を持たないので渡さない",
        ),
        (
            ClickRefusal::NotForwarded(TakoReason::CopyMode),
            "器のペインが copy mode 中（copy_mode）。渡すと copy mode のキーとして解釈される",
        ),
        (
            ClickRefusal::NotForwarded(TakoReason::Unresolved),
            "クリックを渡せない（unresolved）",
        ),
        (
            ClickRefusal::NotForwarded(TakoReason::Disabled),
            "クリックを渡せない（disabled）",
        ),
        (
            ClickRefusal::Unrepresentable {
                row: 0,
                col: 300,
                encoding: Encoding::X10,
            },
            "座標 (row 0, col 300) は内側アプリの報告形式（X10）で表せない",
        ),
        (
            ClickRefusal::ContainerUnresolved,
            "器へ問い合わせられない（unresolved）",
        ),
    ]
}

fn truncation_refusal_table() -> Vec<(Truncation, &'static str)> {
    vec![
        (
            Truncation::Bytes { size: 12_345_678 },
            "大きさが上限を超えるため末尾を省略して表示しており、編集できない: 12.3 MB（上限 10 MB）",
        ),
        (
            Truncation::Lines { lines: 100_001 },
            "行数が上限を超えるため末尾を省略して表示しており、編集できない: 100,001 行（上限 100,000 行）",
        ),
    ]
}

const TIMED_OUT_OLD: &str = "変更履歴の取得を 3 秒で打ち切った（`git diff` が返らない。巨大なリポジトリ・ネットワーク上のフォルダ・ロック中の git を疑う。上限は env TAKO_CHANGELOG_GIT_TIMEOUT_SECS）";

fn timed_out_sample() -> HistoryTimedOut {
    HistoryTimedOut {
        step: "diff",
        budget: std::time::Duration::from_secs(3),
    }
}

/// 1 行の検査（日本語は旧文とバイト一致・英語に日本語が無い・英語の書き忘れが無い・
/// 「見つからない」の読みが日英でそろう）
fn check_core_row(
    failures: &mut Vec<String>,
    at_ja: String,
    at_en: String,
    what: String,
    old: &str,
    ja: &str,
    en: &str,
) {
    if ja != old {
        failures.push(format!(
            "{at_ja}: {what} の日本語が #2365 より前と違う\n  want: {old}\n  got:  {ja}"
        ));
    }
    if let Some(c) = has_japanese(en) {
        failures.push(format!(
            "{at_en}: {what} の英語に日本語（{c}）が混ざる: {en}"
        ));
    }
    if en.trim().is_empty() || ja == en {
        failures.push(format!(
            "{at_en}: {what} の英語が空か日本語と同じ文（英語の書き忘れ）: {en}"
        ));
    }
    if E::says_not_found(ja) != E::says_not_found(en) {
        failures.push(format!(
            "{at_en}: {what} の「見つからない」の読みが日英で違う\n  ja: {ja}\n  en: {en}"
        ));
    }
}

#[test]
fn 更新の口とcoreの文の断りは全バリアントが日英を持ち日本語は2365より前の固定文とバイト一致() {
    let plan = plan_refusal_table();
    covers_every(
        &plan.iter().map(|(r, _)| *r).collect::<Vec<_>>(),
        plan_refusal_index,
        PLAN_REFUSAL_VARIANTS,
        "PlanRefusal",
    );
    let view = view_refusal_table();
    covers_every(
        &view.iter().map(|(r, _)| *r).collect::<Vec<_>>(),
        view_refusal_index,
        VIEW_REFUSAL_VARIANTS,
        "ViewRefusal",
    );
    let outline = outline_refusal_table();
    covers_every(
        &outline.iter().map(|(r, _)| *r).collect::<Vec<_>>(),
        outline_refusal_index,
        OUTLINE_REFUSAL_VARIANTS,
        "OutlineRefusal",
    );
    let click = click_refusal_table();
    covers_every(
        &click.iter().map(|(r, _)| *r).collect::<Vec<_>>(),
        click_refusal_index,
        CLICK_REFUSAL_VARIANTS,
        "ClickRefusal",
    );
    let truncation = truncation_refusal_table();
    covers_every(
        &truncation.iter().map(|(t, _)| *t).collect::<Vec<_>>(),
        truncation_index,
        TRUNCATION_VARIANTS,
        "Truncation",
    );

    let mut failures = Vec::new();
    let at = |src: &str, path: &str, from: &str, debug: String, lang: Lang| {
        where_written(src, path, from, &debug, lang)
    };
    for (r, old) in plan {
        let d = format!("{r:?}");
        check_core_row(
            &mut failures,
            at(
                OPEN_PLAN_SRC,
                OPEN_PLAN_PATH,
                "impl PlanRefusal {",
                d.clone(),
                Lang::Ja,
            ),
            at(
                OPEN_PLAN_SRC,
                OPEN_PLAN_PATH,
                "impl PlanRefusal {",
                d.clone(),
                Lang::En,
            ),
            d,
            old,
            &r.text_in(Lang::Ja),
            &r.text_in(Lang::En),
        );
    }
    for (r, old) in view {
        let d = format!("{r:?}");
        check_core_row(
            &mut failures,
            at(
                PREVIEW_VIEW_SRC,
                PREVIEW_VIEW_PATH,
                "impl ViewRefusal {",
                d.clone(),
                Lang::Ja,
            ),
            at(
                PREVIEW_VIEW_SRC,
                PREVIEW_VIEW_PATH,
                "impl ViewRefusal {",
                d.clone(),
                Lang::En,
            ),
            d,
            old,
            &r.text_in(Lang::Ja),
            &r.text_in(Lang::En),
        );
    }
    for (r, old) in outline {
        let d = format!("{r:?}");
        check_core_row(
            &mut failures,
            at(
                PREVIEW_OUTLINE_SRC,
                PREVIEW_OUTLINE_PATH,
                "impl OutlineRefusal {",
                d.clone(),
                Lang::Ja,
            ),
            at(
                PREVIEW_OUTLINE_SRC,
                PREVIEW_OUTLINE_PATH,
                "impl OutlineRefusal {",
                d.clone(),
                Lang::En,
            ),
            d,
            old,
            &r.text_in(Lang::Ja),
            &r.text_in(Lang::En),
        );
    }
    for (r, old) in click {
        let d = format!("{r:?}");
        check_core_row(
            &mut failures,
            at(
                MOUSE_FORWARD_SRC,
                MOUSE_FORWARD_PATH,
                "impl ClickRefusal {",
                d.clone(),
                Lang::Ja,
            ),
            at(
                MOUSE_FORWARD_SRC,
                MOUSE_FORWARD_PATH,
                "impl ClickRefusal {",
                d.clone(),
                Lang::En,
            ),
            d,
            old,
            &r.text_in(Lang::Ja),
            &r.text_in(Lang::En),
        );
        // 理由の語（`not_requested` ほか）は日英どちらにも入る（呼び手・検証が語で読む）
        if let ClickRefusal::NotForwarded(reason) = r {
            for lang in [Lang::Ja, Lang::En] {
                let text = r.text_in(lang);
                if !text.contains(reason.as_str()) {
                    failures.push(format!(
                        "{r:?} {lang:?}: 理由の語 {} が無い: {text}",
                        reason.as_str()
                    ));
                }
            }
        }
    }
    for (t, old) in truncation {
        let d = format!("{t:?}");
        check_core_row(
            &mut failures,
            at(
                PREVIEW_LIMIT_SRC,
                PREVIEW_LIMIT_PATH,
                "pub fn edit_refusal_in(",
                d.clone(),
                Lang::Ja,
            ),
            at(
                PREVIEW_LIMIT_SRC,
                PREVIEW_LIMIT_PATH,
                "pub fn edit_refusal_in(",
                d.clone(),
                Lang::En,
            ),
            d,
            old,
            &t.edit_refusal_in(Lang::Ja),
            &t.edit_refusal_in(Lang::En),
        );
        // `tako edit` の応答の `limit.message` も同じ言語の同じ文
        if t.to_json_in(Lang::En)["message"] != t.edit_refusal_in(Lang::En).as_str() {
            failures.push(format!(
                "{t:?}: limit.message が edit_refusal_in(En) と違う"
            ));
        }
    }
    let timed = timed_out_sample();
    let timed_at = format!(
        "{GIT_PATH}:{}",
        GIT_SRC
            .lines()
            .position(|l| l.contains("impl HistoryTimedOut {"))
            .map_or(0, |i| i + 1)
    );
    check_core_row(
        &mut failures,
        timed_at.clone(),
        timed_at,
        "HistoryTimedOut".into(),
        TIMED_OUT_OLD,
        &timed.text_in(Lang::Ja),
        &timed.text_in(Lang::En),
    );
    // 段の名前と上限の env は日英どちらにも入る（スクリプト・単体テストが読む）
    for lang in [Lang::Ja, Lang::En] {
        let text = timed.text_in(lang);
        for needle in ["`git diff`", tako_core::git::CHANGELOG_TIMEOUT_ENV] {
            if !text.contains(needle) {
                failures.push(format!("HistoryTimedOut {lang:?}: {needle} が無い: {text}"));
            }
        }
    }
    report_all(failures);
}

/// 断りの組み立てに日本語の固定文を書き足してはいけない本体（日英の対は各型の `text_in` にだけ置く）。
/// 更新の口は GUI の口（`impl SystemHost for TakoApp`）が委ねる先 = HOST_IMPL_SCOPES の外なのでここで見る
const UPDATE_CORE_SCOPES: &[(&str, &str, Span)] = &[
    (
        OPEN_PLAN_PATH,
        OPEN_PLAN_SRC,
        Span::Item("pub fn preview_route_with_line("),
    ),
    (
        OPEN_PLAN_PATH,
        OPEN_PLAN_SRC,
        Span::Item("pub fn clamp_line("),
    ),
    (
        OPEN_PLAN_PATH,
        OPEN_PLAN_SRC,
        Span::Item("pub fn clamp_column("),
    ),
    (
        PREVIEW_VIEW_PATH,
        PREVIEW_VIEW_SRC,
        Span::Item("    pub fn apply("),
    ),
    (
        PREVIEW_OUTLINE_PATH,
        PREVIEW_OUTLINE_SRC,
        Span::Item("    pub fn target("),
    ),
    (
        MOUSE_FORWARD_PATH,
        MOUSE_FORWARD_SRC,
        Span::Item("pub fn click_tmux("),
    ),
    (
        MOUSE_FORWARD_PATH,
        MOUSE_FORWARD_SRC,
        Span::Item("pub fn click_pair("),
    ),
    (GIT_PATH, GIT_SRC, Span::Item("pub fn file_history(")),
    (GIT_PATH, GIT_SRC, Span::Item("pub fn commit_file_diff(")),
    (
        UPDATE_CHECKER_PATH,
        UPDATE_CHECKER_SRC,
        Span::Item("    pub fn parse_typed("),
    ),
    (
        UPDATE_CHECKER_PATH,
        UPDATE_CHECKER_SRC,
        Span::Item("pub fn repair_brew_typed("),
    ),
    (
        UPDATE_CHECKER_PATH,
        UPDATE_CHECKER_SRC,
        Span::Item("pub fn check_all_channels("),
    ),
    (
        UPDATE_CHECKER_PATH,
        UPDATE_CHECKER_SRC,
        Span::Item("pub fn update_target("),
    ),
    (
        UPDATE_CHECKER_PATH,
        UPDATE_CHECKER_SRC,
        Span::Item("fn run_route("),
    ),
    (
        UPDATE_CHECKER_PATH,
        UPDATE_CHECKER_SRC,
        Span::Item("fn refusal("),
    ),
    (
        UPDATE_CHECKER_PATH,
        UPDATE_CHECKER_SRC,
        Span::Item("fn update_via_installer("),
    ),
    (
        UPDATE_CHECKER_PATH,
        UPDATE_CHECKER_SRC,
        Span::Item("fn update_via_homebrew("),
    ),
    (
        UPDATE_CHECKER_PATH,
        UPDATE_CHECKER_SRC,
        Span::Item("fn update_via_zip("),
    ),
    (
        UPDATE_CHECKER_PATH,
        UPDATE_CHECKER_SRC,
        Span::Item("pub fn restart_app("),
    ),
    (
        INSTALLER_UPDATE_PATH,
        INSTALLER_UPDATE_SRC,
        Span::Item("pub fn download("),
    ),
    (
        INSTALLER_UPDATE_PATH,
        INSTALLER_UPDATE_SRC,
        Span::Item("pub fn launch("),
    ),
];

#[test]
fn 更新の口とcoreの文の断りの組み立てに日本語の固定文が無い() {
    let mut failures = Vec::new();
    for (path, src, span) in UPDATE_CORE_SCOPES {
        let Some(lines) = client_store_lines(src, span) else {
            failures.push(format!(
                "{path}: 走査の範囲 {} が見つからない（改名で番犬が空振りする。UPDATE_CORE_SCOPES を直す）",
                span_name(span)
            ));
            continue;
        };
        for (line, text) in refusal_japanese(&lines) {
            failures.push(format!(
                "{path}:{line}: 断りの組み立てに日本語の固定文がある = 英語表示にもそのまま出る \
                 （UpdateRefusal / PlanRefusal / ViewRefusal / OutlineRefusal / ClickRefusal へバリアントを足し、\
                 日英の対を text_in に書く）: {text}"
            ));
        }
    }
    report_all(failures);
}

// ---- #2365 の続き: OS のシェルに委ねる操作（`platform::os_integration` / `platform::finder_reveal`）と
// 蓋閉じ継続の上書き・復元（`platform::lid`）の断り ----
//
// dispatch の Finder / エクスプローラーで表示・既定アプリ / 指定のアプリで開く・ゴミ箱へ移す・
// 蓋閉じ継続の解除・System Settings の Battery を開くは、以前は中身の `Err(String)`（日本語の固定文）を
// 素通ししていた。枠（`OsRefusal`）だけ移すと 1 つの断りに日英が混ざるので、中身の型
// （`OsIntegrationError` / `LidError` と、その中で引く tako-core の `UrlBlocked` / `JsonReason`）と
// 一緒に移した。Windows の `ShellExecuteW` / `SHFileOperationW` の説明と電源プランの文も `cfg` の外の
// 表に置いたので、macOS のこのテストで日英を検査できる。

use tako_control::platform::os_integration::{shell_execute_reason, shfileop_reason};
use tako_core::load_issue::{JsonProblem, JsonReason};
use tako_core::url_guard::UrlBlocked;

const OS_INTEGRATION_SRC: &str = include_str!("../src/platform/os_integration.rs");
const OS_INTEGRATION_PATH: &str = "crates/tako-control/src/platform/os_integration.rs";
const FINDER_REVEAL_SRC: &str = include_str!("../src/platform/finder_reveal.rs");
const FINDER_REVEAL_PATH: &str = "crates/tako-control/src/platform/finder_reveal.rs";
const LID_SRC: &str = include_str!("../src/platform/lid.rs");
const LID_PATH: &str = "crates/tako-control/src/platform/lid.rs";
const URL_GUARD_SRC: &str = include_str!("../../tako-core/src/url_guard.rs");
const URL_GUARD_PATH: &str = "crates/tako-core/src/url_guard.rs";

/// `OsIntegrationError` の通し番号（網羅 match = バリアントを足すとここがコンパイルで落ちる）
fn os_integration_index(e: &OsIntegrationError) -> usize {
    match e {
        OsIntegrationError::UrlBlocked(_) => 0,
        OsIntegrationError::Spawn { .. } => 1,
        OsIntegrationError::Unsupported(_) => 2,
        OsIntegrationError::OpenCommandFailed(_) => 3,
        OsIntegrationError::UrlHandlerFailed(_) => 4,
        OsIntegrationError::UrlExitStatus { .. } => 5,
        OsIntegrationError::OsascriptSpawn(_) => 6,
        OsIntegrationError::AppPickCanceled => 7,
        OsIntegrationError::AppPathEmpty => 8,
        OsIntegrationError::TrashFailed(_) => 9,
        OsIntegrationError::TrashNoName(_) => 10,
        OsIntegrationError::AppKitUnavailable => 11,
        OsIntegrationError::WorkspaceUnavailable => 12,
        OsIntegrationError::NulInString => 13,
        OsIntegrationError::NsStringFailed => 14,
        OsIntegrationError::NulInPath(_) => 15,
        OsIntegrationError::FileUrlFailed(_) => 16,
        OsIntegrationError::RecordPathUnreadable => 17,
        OsIntegrationError::RecordWrite { .. } => 18,
        OsIntegrationError::PathHasNul => 19,
        OsIntegrationError::PathHasQuote => 20,
        OsIntegrationError::Absolutize(_) => 21,
        OsIntegrationError::PathMissing(_) => 22,
        OsIntegrationError::ShellExecute { .. } => 23,
        OsIntegrationError::TrashShellOp(_) => 24,
        OsIntegrationError::TrashAborted => 25,
    }
}

const OS_INTEGRATION_VARIANTS: usize = 26;

/// `LidError` の通し番号
fn lid_error_index(e: &LidError) -> usize {
    match e {
        LidError::RecordRead { .. } => 0,
        LidError::RecordMalformed { .. } => 1,
        LidError::DataDirUnresolved => 2,
        LidError::NothingToRestore => 3,
        LidError::BadSchemeGuid(_) => 4,
        LidError::Lock(_) => 5,
        LidError::Write(_) => 6,
        LidError::Serialize(_) => 7,
        LidError::ActiveScheme(_) => 8,
        LidError::ReadSetting { .. } => 9,
        LidError::WriteSetting { .. } => 10,
        LidError::ApplyScheme(_) => 11,
        LidError::Unsupported => 12,
    }
}

const LID_ERROR_VARIANTS: usize = 13;

/// `Launch` の通し番号
fn launch_index(l: &Launch) -> usize {
    match l {
        Launch::Finder => 0,
        Launch::Explorer => 1,
        Launch::DefaultApp => 2,
        Launch::App(_) => 3,
        Launch::TextEditor => 4,
        Launch::Url => 5,
        Launch::NewInstance => 6,
        Launch::AppPicker => 7,
    }
}

/// `OsFeature` の通し番号
fn os_feature_index(f: &OsFeature) -> usize {
    match f {
        OsFeature::Reveal => 0,
        OsFeature::OpenDefault => 1,
        OsFeature::OpenWith => 2,
        OsFeature::AppPicker => 3,
        OsFeature::TextEditor => 4,
        OsFeature::NewInstance => 5,
        OsFeature::Trash => 6,
    }
}

/// `UrlBlocked` の通し番号
fn url_blocked_index(b: &UrlBlocked) -> usize {
    match b {
        UrlBlocked::NoScheme => 0,
        UrlBlocked::DriveLetter => 1,
        UrlBlocked::Scheme => 2,
        UrlBlocked::ControlChar => 3,
        UrlBlocked::NoHost => 4,
    }
}

/// `JsonProblem` の通し番号
fn json_problem_index(p: &JsonProblem) -> usize {
    match p {
        JsonProblem::Syntax => 0,
        JsonProblem::Eof => 1,
        JsonProblem::Data => 2,
        JsonProblem::Io => 3,
    }
}

/// 見本と、#2365 より前の固定文（`os_integration` / `finder_reveal` の macOS・Windows・その他の実装の文）
fn os_integration_table() -> Vec<(OsIntegrationError, &'static str)> {
    use OsIntegrationError as O;
    let e = || "No such file or directory (os error 2)".to_string();
    vec![
        (
            O::UrlBlocked(UrlBlocked::Scheme),
            "この URL は開けない（許可していないスキーム）",
        ),
        (
            O::Spawn {
                what: Launch::DefaultApp,
                error: e(),
            },
            "デフォルトアプリで開けない: No such file or directory (os error 2)",
        ),
        (
            O::Unsupported(OsFeature::Trash),
            "ゴミ箱への移動はこのプラットフォームでは未対応です",
        ),
        (
            O::OpenCommandFailed(e()),
            "open コマンドの実行に失敗: No such file or directory (os error 2)",
        ),
        (
            O::UrlHandlerFailed(e()),
            "URL ハンドラの実行に失敗: No such file or directory (os error 2)",
        ),
        (
            O::UrlExitStatus {
                status: "exit status: 1".into(),
                url: "https://example.com/".into(),
            },
            "URL を開けない（終了コード exit status: 1）: https://example.com/",
        ),
        (
            O::OsascriptSpawn(e()),
            "osascript 起動に失敗: No such file or directory (os error 2)",
        ),
        (O::AppPickCanceled, "アプリ選択がキャンセルされた"),
        (O::AppPathEmpty, "アプリパスが空"),
        (
            O::TrashFailed(e()),
            "ゴミ箱への移動に失敗: No such file or directory (os error 2)",
        ),
        (
            O::TrashNoName("/".into()),
            "ゴミ箱への移動に失敗: 名前が無い: /",
        ),
        (
            O::AppKitUnavailable,
            "Finder を開けない: AppKit を読み込めない",
        ),
        (
            O::WorkspaceUnavailable,
            "Finder を開けない: NSWorkspace を使えない",
        ),
        (O::NulInString, "NUL を含む文字列"),
        (O::NsStringFailed, "NSString を作れない"),
        (O::NulInPath("/tmp/a".into()), "NUL を含むパス: /tmp/a"),
        (
            O::FileUrlFailed("/tmp/a".into()),
            "ファイルの URL を作れない: /tmp/a",
        ),
        (
            O::RecordPathUnreadable,
            "ファイルの URL からパスを読み戻せない",
        ),
        (
            O::RecordWrite {
                path: "/tmp/x/reveal.log".into(),
                error: e(),
            },
            "記録を書けない（/tmp/x/reveal.log）: No such file or directory (os error 2)",
        ),
        (O::PathHasNul, "パスに NUL 文字が含まれている"),
        (O::PathHasQuote, "パスに引用符が含まれている"),
        (
            O::Absolutize("The system cannot find the path specified. (os error 3)".into()),
            "パスを絶対化できない: The system cannot find the path specified. (os error 3)",
        ),
        (
            O::PathMissing(r"C:\tmp\a.txt".into()),
            r"パスが存在しない: C:\tmp\a.txt",
        ),
        (
            O::ShellExecute {
                what: Launch::Url,
                code: 31,
            },
            "URL を開けない: この種類のファイルに関連付けられたアプリが無い",
        ),
        (
            O::TrashShellOp(0x78),
            "ごみ箱への移動に失敗: アクセスが拒否された",
        ),
        (O::TrashAborted, "ごみ箱への移動が取り消された"),
    ]
}

/// 枠（何をしようとしたか）の全種と、#2365 より前の `spawn_open` / `shell_execute` の文
fn launch_table() -> Vec<(Launch, &'static str)> {
    vec![
        (Launch::Finder, "Finder を開けない: e"),
        (Launch::Explorer, "エクスプローラーを開けない: e"),
        (Launch::DefaultApp, "デフォルトアプリで開けない: e"),
        (
            Launch::App("Preview".into()),
            "アプリ 'Preview' で開けない: e",
        ),
        (Launch::TextEditor, "テキストエディタで開けない: e"),
        (Launch::Url, "URL を開けない: e"),
        (Launch::NewInstance, "アプリを起動できない: e"),
        (Launch::AppPicker, "アプリ選択ダイアログを開けない: e"),
    ]
}

/// 未対応の操作の全種と、#2365 より前の `unsupported(…)` の文（Windows の新規プロセス起動も同じ文）
fn os_feature_table() -> Vec<(OsFeature, &'static str)> {
    vec![
        (
            OsFeature::Reveal,
            "ファイルマネージャでの表示はこのプラットフォームでは未対応です",
        ),
        (
            OsFeature::OpenDefault,
            "既定アプリで開く操作はこのプラットフォームでは未対応です",
        ),
        (
            OsFeature::OpenWith,
            "アプリを指定して開く操作はこのプラットフォームでは未対応です",
        ),
        (
            OsFeature::AppPicker,
            "アプリ選択ダイアログはこのプラットフォームでは未対応です",
        ),
        (
            OsFeature::TextEditor,
            "テキストエディタで開く操作はこのプラットフォームでは未対応です",
        ),
        (
            OsFeature::NewInstance,
            "アプリの新規プロセス起動はこのプラットフォームでは未対応です",
        ),
        (
            OsFeature::Trash,
            "ゴミ箱への移動はこのプラットフォームでは未対応です",
        ),
    ]
}

/// URL の検査の理由の全種と、#2365 より前の `guarded_url` の文
fn url_blocked_table() -> Vec<(UrlBlocked, &'static str)> {
    vec![
        (
            UrlBlocked::NoScheme,
            "この URL は開けない（スキームが無い）",
        ),
        (
            UrlBlocked::DriveLetter,
            "この URL は開けない（スキームではなくドライブレター）",
        ),
        (
            UrlBlocked::Scheme,
            "この URL は開けない（許可していないスキーム）",
        ),
        (
            UrlBlocked::ControlChar,
            "この URL は開けない（制御文字入り）",
        ),
        (UrlBlocked::NoHost, "この URL は開けない（ホスト部が無い）"),
    ]
}

/// `ShellExecuteW` の戻り値の全種（と表に無い値）と、#2365 より前の `describe_shell_execute_error` の文
const SHELL_EXECUTE_OLD: [(isize, &str); 12] = [
    (0, "メモリまたはリソース不足"),
    (2, "ファイルが見つからない"),
    (3, "パスが見つからない"),
    (5, "アクセスが拒否された"),
    (8, "メモリ不足"),
    (26, "共有違反"),
    (27, "ファイルの関連付けが不完全または無効"),
    (28, "タイムアウト"),
    (29, "DDE トランザクションに失敗"),
    (31, "この種類のファイルに関連付けられたアプリが無い"),
    (32, "関連付けられた DLL が見つからない"),
    (1155, "ShellExecuteW が 1155 を返した"),
];

/// `SHFileOperationW` の戻り値の全種（と表に無い値）と、#2365 より前の `describe_shfileop_error` の文
const SHFILEOP_OLD: [(i32, &str); 8] = [
    (0x71, "同じファイルを指している"),
    (0x74, "ルートディレクトリは操作できない"),
    (0x75, "操作が取り消された"),
    (0x78, "アクセスが拒否された"),
    (0x79, "パスが MAX_PATH（260 文字）を超えている"),
    (0x7C, "パスが不正"),
    (0x402, "パスが見つからない（または不正）"),
    (0x10, "SHFileOperationW が 0x10 を返した"),
];

/// 見本と、#2365 より前の `platform::lid` の文（Windows の電源プランの文を含む）
fn lid_error_table() -> Vec<(LidError, String)> {
    let lock = LockError::Acquire {
        path: "/d/lid-guard.json.lock".into(),
        error: "Resource temporarily unavailable (os error 35)".into(),
    };
    let write = WriteError::NoParent("/x".into());
    vec![
        (
            LidError::RecordRead {
                path: "/d/lid-guard.json".into(),
                error: "Permission denied (os error 13)".into(),
            },
            "記録を読めません（/d/lid-guard.json）: Permission denied (os error 13)".into(),
        ),
        (
            LidError::RecordMalformed {
                path: "/d/lid-guard.json".into(),
                reason: JsonReason::Located {
                    kind: JsonProblem::Syntax,
                    line: 1,
                    column: 2,
                },
                quarantined: Some("/d/lid-guard.json.unreadable.bak".into()),
            },
            "蓋閉じ継続の記録を解釈できません（/d/lid-guard.json）: JSON の構文が壊れている（1 行 2 列）。\
             内容は /d/lid-guard.json.unreadable.bak へ退避しました"
                .into(),
        ),
        (
            LidError::DataDirUnresolved,
            "データディレクトリが解決できません".into(),
        ),
        (LidError::NothingToRestore, "戻す記録がありません".into()),
        (
            LidError::BadSchemeGuid("zz".into()),
            "記録の GUID を解釈できません: zz".into(),
        ),
        // ロック・書き出しの文は `config_io` の表（そちらの節が #2365 より前の文と突き合わせる）
        (LidError::Lock(lock.clone()), lock.text_in(Lang::Ja)),
        (LidError::Write(write.clone()), write.text_in(Lang::Ja)),
        // 日本語は serde の文言のまま（#2365 より前の `e.to_string()`）
        (
            LidError::Serialize("key must be a string".into()),
            "key must be a string".into(),
        ),
        (
            LidError::ActiveScheme(2),
            "PowerGetActiveScheme に失敗（rc=2）".into(),
        ),
        (
            LidError::ReadSetting {
                rail: Rail::Ac,
                rc: 2,
            },
            "蓋の設定を読めません（Ac, rc=2）".into(),
        ),
        (
            LidError::WriteSetting {
                rail: Rail::Dc,
                rc: 5,
            },
            "蓋の設定を書けません（Dc, rc=5）".into(),
        ),
        (
            LidError::ApplyScheme(5),
            "電源プランを適用できません（rc=5）".into(),
        ),
        (
            LidError::Unsupported,
            "この OS では蓋の設定を扱えません".into(),
        ),
    ]
}

/// 表の 1 行の検査（日本語は旧文とバイト一致・英語に日本語が無い・日英が違う）。落ちたら日英の対を
/// 書いた行（`file:line`）を添える
fn check_os_row(
    failures: &mut Vec<String>,
    what: &str,
    at: &dyn Fn(Lang) -> String,
    old: &str,
    ja: &str,
    en: &str,
) {
    if ja != old {
        failures.push(format!(
            "{}: {what}: 日本語が #2365 より前と違う\n  want: {old}\n  got:  {ja}",
            at(Lang::Ja)
        ));
    }
    if let Some(c) = has_japanese(en) {
        failures.push(format!(
            "{}: {what}: 英語に日本語（{c}）が混ざる: {en}",
            at(Lang::En)
        ));
    }
    if ja == en {
        failures.push(format!(
            "{}: {what}: 日英が同じ文（英語の書き忘れ）: {en}",
            at(Lang::En)
        ));
    }
    // 「見つからない」系は英語にも ` not found` を含める（リモートの HTTP 層が 404 へ寄せる判定）
    if E::says_not_found(ja) && !E::says_not_found(en) {
        failures.push(format!(
            "{}: {what}: 日本語は「見つからない」なのに英語に ` not found` が無い: {en}",
            at(Lang::En)
        ));
    }
}

#[test]
fn osのシェル連携と蓋閉じ継続の断りは全バリアントが日英を持ち日本語は2365より前の固定文とバイト一致(
) {
    let mut failures = Vec::new();

    let table = os_integration_table();
    let samples: Vec<OsIntegrationError> = table.iter().map(|(e, _)| e.clone()).collect();
    covers_every(
        &samples,
        os_integration_index,
        OS_INTEGRATION_VARIANTS,
        "OsIntegrationError",
    );
    for (e, old) in &table {
        let debug = format!("{e:?}");
        let at = |lang| {
            where_written(
                OS_INTEGRATION_SRC,
                OS_INTEGRATION_PATH,
                "impl OsIntegrationError {",
                &debug,
                lang,
            )
        };
        let (ja, en) = (e.text_in(Lang::Ja), e.text_in(Lang::En));
        check_os_row(&mut failures, &debug, &at, old, &ja, &en);
        if e.clone().into_ja() != ja {
            failures.push(format!("{debug}: into_ja が text_in(Ja) と違う"));
        }
    }

    // 枠の全種（`Spawn` で包んで見る）・未対応の全種・URL の検査の全種
    let launches = launch_table();
    covers_every(
        &launches.iter().map(|(l, _)| l.clone()).collect::<Vec<_>>(),
        launch_index,
        8,
        "Launch",
    );
    for (what, old) in &launches {
        let e = OsIntegrationError::Spawn {
            what: what.clone(),
            error: "e".into(),
        };
        let debug = format!("{what:?}");
        let at = |lang| {
            where_written(
                OS_INTEGRATION_SRC,
                OS_INTEGRATION_PATH,
                "impl Launch {",
                &debug,
                lang,
            )
        };
        check_os_row(
            &mut failures,
            &debug,
            &at,
            old,
            &e.text_in(Lang::Ja),
            &e.text_in(Lang::En),
        );
    }
    let features = os_feature_table();
    covers_every(
        &features.iter().map(|(f, _)| *f).collect::<Vec<_>>(),
        os_feature_index,
        7,
        "OsFeature",
    );
    for (feature, old) in &features {
        let e = OsIntegrationError::Unsupported(*feature);
        let debug = format!("{feature:?}");
        let at = |lang| {
            where_written(
                OS_INTEGRATION_SRC,
                OS_INTEGRATION_PATH,
                "impl OsFeature {",
                &debug,
                lang,
            )
        };
        check_os_row(
            &mut failures,
            &debug,
            &at,
            old,
            &e.text_in(Lang::Ja),
            &e.text_in(Lang::En),
        );
    }
    let blocked = url_blocked_table();
    covers_every(
        &blocked.iter().map(|(b, _)| *b).collect::<Vec<_>>(),
        url_blocked_index,
        5,
        "UrlBlocked",
    );
    for (reason, old) in &blocked {
        let e = OsIntegrationError::UrlBlocked(*reason);
        let debug = format!("{reason:?}");
        let at = |lang| {
            where_written(
                URL_GUARD_SRC,
                URL_GUARD_PATH,
                "impl UrlBlocked {",
                &debug,
                lang,
            )
        };
        check_os_row(
            &mut failures,
            &debug,
            &at,
            old,
            &e.text_in(Lang::Ja),
            &e.text_in(Lang::En),
        );
        // 診断ログへ流す従来の口（`as_str` / Display）は日本語のまま
        if format!("この URL は開けない（{reason}）") != *old {
            failures.push(format!(
                "{debug}: UrlBlocked の Display が #2365 より前と違う"
            ));
        }
    }

    // Windows の戻り値の説明（cfg の外の表 = macOS でも検査できる）
    for (code, old) in SHELL_EXECUTE_OLD {
        let at = |_| format!("{OS_INTEGRATION_PATH}（shell_execute_reason の {code} の腕）");
        check_os_row(
            &mut failures,
            &format!("ShellExecuteW {code}"),
            &at,
            old,
            &shell_execute_reason(code, Lang::Ja),
            &shell_execute_reason(code, Lang::En),
        );
    }
    for (code, old) in SHFILEOP_OLD {
        let at = |_| format!("{OS_INTEGRATION_PATH}（shfileop_reason の 0x{code:X} の腕）");
        check_os_row(
            &mut failures,
            &format!("SHFileOperationW 0x{code:X}"),
            &at,
            old,
            &shfileop_reason(code, Lang::Ja),
            &shfileop_reason(code, Lang::En),
        );
    }

    let lid = lid_error_table();
    let samples: Vec<LidError> = lid.iter().map(|(e, _)| e.clone()).collect();
    covers_every(&samples, lid_error_index, LID_ERROR_VARIANTS, "LidError");
    for (e, old) in &lid {
        let debug = format!("{e:?}");
        let at = |lang| where_written(LID_SRC, LID_PATH, "impl LidError {", &debug, lang);
        let (ja, en) = (e.text_in(Lang::Ja), e.text_in(Lang::En));
        check_os_row(&mut failures, &debug, &at, old, &ja, &en);
        if e.clone().into_ja() != ja {
            failures.push(format!("{debug}: into_ja が text_in(Ja) と違う"));
        }
    }

    // JSON の理由（tako-core。lid の記録の解釈が包みと同じ言語で引く）
    let problems = [
        (JsonProblem::Syntax, "JSON の構文が壊れている（3 行 5 列）"),
        (JsonProblem::Eof, "JSON が途中で切れている（3 行 5 列）"),
        (JsonProblem::Data, "JSON の形が期待と違う（3 行 5 列）"),
        (JsonProblem::Io, "読み取りに失敗（3 行 5 列）"),
    ];
    covers_every(
        &problems.iter().map(|(p, _)| *p).collect::<Vec<_>>(),
        json_problem_index,
        4,
        "JsonProblem",
    );
    for (kind, old) in problems {
        let r = JsonReason::Located {
            kind,
            line: 3,
            column: 5,
        };
        let debug = format!("{kind:?}");
        let at = |lang| {
            where_written(
                LOAD_ISSUE_SRC,
                LOAD_ISSUE_PATH,
                "impl JsonProblem {",
                &debug,
                lang,
            )
        };
        check_os_row(
            &mut failures,
            &debug,
            &at,
            old,
            &r.text_in(Lang::Ja),
            &r.text_in(Lang::En),
        );
    }
    report_all(failures);
}

/// 包み（`OsRefusal` の解除・Battery・ファイル操作 / `LidError` のロック・書き出し）の文は中身の型の表と
/// 同じ言語で組む・「見つからない」系は英語にも ` not found` を含む・JSON の理由は serde の誤りから
/// 採ると #2365 より前の `json_reason` と同じ・素の文言の A/B（`TAKO_2230_LEGACY`）の形は日英で同じ
#[test]
fn osのシェル連携と蓋閉じ継続の断りの包みと見つからないの読み() {
    let inner = OsIntegrationError::Spawn {
        what: Launch::Url,
        error: "e".into(),
    };
    let lid = LidError::WriteSetting {
        rail: Rail::Ac,
        rc: 5,
    };
    let lock = LockError::CreateDir("e".into());
    let write = WriteError::NoParent("/x".into());
    for lang in [Lang::Ja, Lang::En] {
        assert_eq!(
            OsRefusal::Integration(inner.clone()).text_in(lang),
            inner.text_in(lang)
        );
        assert!(OsRefusal::BatterySettingsUnopenable(inner.clone())
            .text_in(lang)
            .ends_with(&inner.text_in(lang)));
        assert!(OsRefusal::LidTeardownFailed(lid.clone())
            .text_in(lang)
            .ends_with(&lid.text_in(lang)));
        assert_eq!(
            LidError::Lock(lock.clone()).text_in(lang),
            lock.text_in(lang)
        );
        assert_eq!(
            LidError::Write(write.clone()).text_in(lang),
            write.text_in(lang)
        );
    }
    // 英語表示の枠と中身が 1 つの断りで混ざらない（dispatch の載せ方そのまま）
    let en = E::Operation(OsRefusal::LidTeardownFailed(lid).text_in(Lang::En)).text_in(Lang::En);
    assert_eq!(
        en,
        "failed to stop staying awake with the lid closed: cannot write the lid setting (Ac, rc=5)"
    );

    // 「見つからない」系（ファイル / パス / DLL が見つからない）は英語にも ` not found`
    for e in [
        OsIntegrationError::ShellExecute {
            what: Launch::DefaultApp,
            code: 2,
        },
        OsIntegrationError::ShellExecute {
            what: Launch::DefaultApp,
            code: 3,
        },
        OsIntegrationError::ShellExecute {
            what: Launch::DefaultApp,
            code: 32,
        },
        OsIntegrationError::TrashShellOp(0x402),
    ] {
        let en = e.text_in(Lang::En);
        assert!(E::says_not_found(&en), "{e:?}: {en}");
    }
    // 「パスが存在しない」は dispatch の `Reason::PathNotFound` と同じ文（日英とも）
    for lang in [Lang::Ja, Lang::En] {
        assert_eq!(
            OsIntegrationError::PathMissing("/x".into()).text_in(lang),
            Reason::PathNotFound("/x".into()).text_in(lang)
        );
    }

    // JSON の理由: serde の誤りから採る形は #2365 より前の `json_reason` と同じ（日本語）
    for body in ["", "{", "not json", "{\"a\":}"] {
        let err = serde_json::from_str::<serde_json::Value>(body).expect_err("壊れている");
        let r = JsonReason::located(&err);
        assert_eq!(
            r.text_in(Lang::Ja),
            tako_core::load_issue::json_reason(&err),
            "{body:?}"
        );
        assert!(has_japanese(&r.text_in(Lang::En)).is_none(), "{body:?}");
    }
    let raw = JsonReason::Raw("expected value at line 1 column 1".into());
    assert_eq!(raw.text_in(Lang::Ja), raw.text_in(Lang::En));
}

/// lid.rs の走査の範囲（ファイルの本体から、残留復元を飛ばす理由 = 診断ログだけへ流す
/// `should_clear_residual` を除く）
fn lid_scope_lines() -> ScopeLines {
    let whole = front_scope_lines(LID_SRC, None)?;
    let skip = front_scope_lines(LID_SRC, Some("pub fn should_clear_residual("))?;
    let (from, to) = (skip.first()?.0, skip.last()?.0);
    Some(
        whole
            .into_iter()
            .filter(|(line, _)| *line < from || *line > to)
            .collect(),
    )
}

/// 走査の範囲の行（行番号, 中身）。範囲が見つからなければ `None`
type ScopeLines = Option<Vec<(usize, &'static str)>>;

/// 断りの組み立ての中の日本語（`OsIntegrationError` / `LidError` の外に書いた文）を名指す範囲
fn os_lid_scopes() -> Vec<(&'static str, ScopeLines)> {
    vec![
        (
            OS_INTEGRATION_PATH,
            front_scope_lines(OS_INTEGRATION_SRC, None),
        ),
        (
            FINDER_REVEAL_PATH,
            front_scope_lines(FINDER_REVEAL_SRC, None),
        ),
        (LID_PATH, lid_scope_lines()),
    ]
}

#[test]
fn osのシェル連携と蓋閉じ継続の断りの組み立てに日本語の固定文が無い() {
    let mut failures = Vec::new();
    for (path, lines) in os_lid_scopes() {
        let Some(lines) = lines else {
            failures.push(format!(
                "{path}: 走査の範囲が見つからない（改名で番犬が空振りする。os_lid_scopes を直す）"
            ));
            continue;
        };
        for (line, text) in refusal_japanese(&lines) {
            failures.push(format!(
                "{path}:{line}: 断りの組み立てに日本語の固定文がある = 英語表示にもそのまま出る \
                 （OsIntegrationError / LidError へバリアントを足し、日英の対を text_in に書く）: {text}"
            ));
        }
    }
    report_all(failures);
}

/// 番犬自身の検査: lid.rs の範囲は残留復元の skip 理由（診断ログ）を外し、それ以外は外さない
#[test]
fn osのシェル連携と蓋閉じ継続の番犬の境界() {
    let lines = lid_scope_lines().expect("lid.rs の範囲を引ける");
    let has = |needle: &str| lines.iter().any(|(_, code)| code.contains(needle));
    assert!(!has("のためスキップ"), "skip 理由（診断ログ）は範囲の外");
    assert!(has("fn read_from("), "記録の読み取りは範囲の中");
    assert!(has("fn restore("), "復元は範囲の中");
    assert!(has("pub(super) fn apply("), "OS ごとの実装は範囲の中");
    // 範囲の中に植えた日本語の断りは名指される（`map_err` の閉包の中・行をまたぐ `Err(format!(`）
    let planted = "fn a() -> Result<(), LidError> {\n    let x = f().map_err(|e| LidError::Serialize(format!(\"書けない: {e}\")))?;\n    Err(LidError::BadSchemeGuid(format!(\n        \"解釈できない: {}\",\n        s\n    )))\n}\n";
    let lines = front_scope_lines(planted, Some("fn a(")).expect("頭を引ける");
    let found: Vec<usize> = refusal_japanese(&lines)
        .into_iter()
        .map(|(l, _)| l)
        .collect();
    assert_eq!(found, vec![2, 4], "断りの日本語の 2 か所だけを名指す");
}

// ---- #2365 の続き: setup 系の断り（`SetupRefusal`）と codex / agy への MCP 登録の断り（`AgentMcpError`） ----
//
// dispatch の `tako_setup_mcp` / `tako_setup` / `tako_setup_changes` / `tako_agents_sync_rules` /
// `tako_setup_deps` / `tako_setup_models` / `tako_setup_bootstrap`（系統名・status・handoff）は、以前は
// dispatch 自身の日本語の固定文（claude への MCP 登録・子の `tako setup`・answers）と、中身の口
// （`setup` / `agents_sync` / `setup_deps` / `setup_bootstrap` / `agent_mcp`）の `Err(String)` を素通し
// していた。日英の対は 2 つの型の `text_in` の網羅 match に置き、従来の `String` の口は日本語のまま
// （CLI の `tako setup` は枠が日本語 = FR-2.42.21）、dispatch だけが型の口（`*_typed`）を通す。ここでは
// (1) 全バリアントの日英と旧文のバイト一致・「見つからない」の読みが日英で同じ、(2) 型の口の本体の断りの
// 組み立て（`Err(` / `.map_err(` / `.ok_or(`）に日本語の固定文を書き足していないこと、(3) dispatch が
// 日本語の口を呼んで断りに載せていないことを `file:line` で名指す。成功の応答の注記（`Ok` の文 =
// 依存の `skipped` の detail・子の打ち切りの note・同期の未設定の message）は断りではないので見ない。
//
// bootstrap の install（インストーラの取得と実行）/ path / undo-path は、中身の tako-core の断り（profile の
// PATH ブロック `PathBlockError`・tako CLI の symlink `LinkError`・Windows のユーザー PATH `UserPathError`）と
// 一緒に移した。Windows だけが組む文も `cfg` の外の表に置いたので、macOS のこのテストで日英を見る。型の口の
// 本体が tako-core の日本語の口（`String` を返す従来の口）や `into_ja` を呼んで中身を日本語へ戻していないことも
// `file:line` で名指す

use tako_control::agent_mcp::AgentMcpError;
use tako_control::setup_refusal::FetchDetail;
use tako_control::SetupRefusal;
use tako_core::platform::user_path::UserPathError;
use tako_core::shell_profile::PathBlockError;
use tako_core::tako_cli_path::LinkError;

const SETUP_REFUSAL_SRC: &str = include_str!("../src/setup_refusal.rs");
const SETUP_REFUSAL_PATH: &str = "crates/tako-control/src/setup_refusal.rs";
const AGENT_MCP_SRC: &str = include_str!("../src/agent_mcp.rs");
const AGENT_MCP_PATH: &str = "crates/tako-control/src/agent_mcp.rs";
const SETUP_SRC: &str = include_str!("../src/setup.rs");
const SETUP_PATH: &str = "crates/tako-control/src/setup.rs";
const AGENTS_SYNC_SRC: &str = include_str!("../src/agents_sync.rs");
const AGENTS_SYNC_PATH: &str = "crates/tako-control/src/agents_sync.rs";
const SETUP_DEPS_SRC: &str = include_str!("../src/setup_deps.rs");
const SETUP_DEPS_PATH: &str = "crates/tako-control/src/setup_deps.rs";
const SETUP_BOOTSTRAP_SRC: &str = include_str!("../src/setup_bootstrap.rs");
const SETUP_BOOTSTRAP_PATH: &str = "crates/tako-control/src/setup_bootstrap.rs";
const SHELL_PROFILE_SRC: &str = include_str!("../../tako-core/src/shell_profile.rs");
const SHELL_PROFILE_PATH: &str = "crates/tako-core/src/shell_profile.rs";
const TAKO_CLI_PATH_SRC: &str = include_str!("../../tako-core/src/tako_cli_path.rs");
const TAKO_CLI_PATH_PATH: &str = "crates/tako-core/src/tako_cli_path.rs";
const USER_PATH_SRC: &str = include_str!("../../tako-core/src/platform/user_path.rs");
const USER_PATH_PATH: &str = "crates/tako-core/src/platform/user_path.rs";

/// `SetupRefusal` の通し番号（網羅 match = バリアントを足すとここがコンパイルで落ちる）
fn setup_refusal_index(r: &SetupRefusal) -> usize {
    use SetupRefusal as S;
    match r {
        S::ClaudeMcpAddSpawn(_) => 0,
        S::ClaudeMcpAddFailed { .. } => 1,
        S::McpConfigRead { .. } => 2,
        S::McpConfigNotJson { .. } => 3,
        S::McpServersNotObject => 4,
        S::McpConfigDirCreate { .. } => 5,
        S::McpConfigSerialize(_) => 6,
        S::McpConfigWrite { .. } => 7,
        S::AnswersMalformed(_) => 8,
        S::AnswersEncode(_) => 9,
        S::SetupSpawn(_) => 10,
        S::SetupStdinUnavailable => 11,
        S::AnswersSend(_) => 12,
        S::SetupWaitFailed(_) => 13,
        S::SetupFailed { .. } => 14,
        S::SelectedAgent(_) => 15,
        S::ProviderPlanKey(_) => 16,
        S::InstructionEmpty => 17,
        S::ProjectKeyEmpty => 18,
        S::ProjectCwdEmpty(_) => 19,
        S::LaunchAgent(_) => 20,
        S::ModUi(_) => 21,
        S::SleepMode(_) => 22,
        S::SleepPower(_) => 23,
        S::Profile(_) => 24,
        S::ConfigHomeUnresolved => 25,
        S::ConfigRead(_) => 26,
        S::ConfigParse(_) => 27,
        S::ChangelogParse(_) => 28,
        S::ChangelogPlatform { .. } => 29,
        S::SyncSourceUnset => 30,
        S::SyncSourceMissing(_) => 31,
        S::SyncSourceRead(_) => 32,
        S::SyncSourceEmpty => 33,
        S::UnknownDep { .. } => 34,
        S::DepInstallerSpawn { .. } => 35,
        S::DepInstallerFailed { .. } => 36,
        S::DepMissingAfterInstall { .. } => 37,
        S::UnknownBootstrapAgent { .. } => 38,
        S::BootstrapHomeUnresolved => 39,
        S::InstallDuringSelfTest => 40,
        S::InstallNotDelegable { .. } => 41,
        S::NoDownloader => 42,
        S::InstallerToolSpawn { .. } => 43,
        S::InstallerFetchFailed { .. } => 44,
        S::InstallerUnreadable(_) => 45,
        S::NotAnInstaller { .. } => 46,
        S::InstallerOutOfMemory { .. } => 47,
        S::InstallerKilled { .. } => 48,
        S::InstallerFailed { .. } => 49,
        S::InstalledButMissing { .. } => 50,
        S::ShellProfileUnknown { .. } => 51,
        S::ShellProfileUnknownForUndo => 52,
        S::UserPathNotReflected { .. } => 53,
        S::PathBlock(_) => 54,
        S::CliLink(_) => 55,
        S::UserPath(_) => 56,
        S::AnswersUnreadable { .. } => 57,
        S::AnswersEmpty(_) => 58,
        S::DepElevationDeclined { .. } => 59,
        S::DepSourceUnreachable { .. } => 60,
        S::DepInstallerTooOld { .. } => 61,
        S::DepWingetFailed { .. } => 62,
        S::ClaudeMcpTimedOut { .. } => 63,
        S::McpConfigContended { .. } => 64,
    }
}

const SETUP_REFUSAL_VARIANTS: usize = 65;

/// tako-core の 3 型（bootstrap の path / undo-path の中身）の通し番号
fn path_block_index(e: &PathBlockError) -> usize {
    match e {
        PathBlockError::NoDirs => 0,
        PathBlockError::Read { .. } => 1,
        PathBlockError::CreateDir { .. } => 2,
        PathBlockError::Write { .. } => 3,
    }
}

const PATH_BLOCK_VARIANTS: usize = 4;

fn link_error_index(e: &LinkError) -> usize {
    match e {
        LinkError::Create { .. } => 0,
        LinkError::Replace { .. } => 1,
        LinkError::Remove { .. } => 2,
        LinkError::SymlinkUnsupported { .. } => 3,
    }
}

const LINK_ERROR_VARIANTS: usize = 4;

fn user_path_index(e: &UserPathError) -> usize {
    match e {
        UserPathError::Unsupported => 0,
        UserPathError::Spawn { .. } => 1,
        UserPathError::Failed { .. } => 2,
        UserPathError::BadOutput { .. } => 3,
        UserPathError::VerificationProcess => 4,
    }
}

const USER_PATH_VARIANTS: usize = 5;

/// `AgentMcpError` の通し番号
fn agent_mcp_index(e: &AgentMcpError) -> usize {
    match e {
        AgentMcpError::CliNotFound { .. } => 0,
        AgentMcpError::ScopeUnsupported { .. } => 1,
        AgentMcpError::Spawn { .. } => 2,
        AgentMcpError::CommandFailed { .. } => 3,
        AgentMcpError::NotReflected { .. } => 4,
        AgentMcpError::NotSupportedHere { .. } => 5,
        AgentMcpError::TimedOut { .. } => 6,
        AgentMcpError::ConfigWrite { .. } => 7,
        AgentMcpError::ConfigContended { .. } => 8,
    }
}

const AGENT_MCP_VARIANTS: usize = 9;

/// `tako mod ui` に断られる answers（slash に許可リストの外のコマンド）の実物の `UiError`
fn mod_ui_refusal() -> tako_core::claude_mod_ui::UiError {
    let answers: tako_core::claude_mod_ui::UiAnswers =
        serde_json::from_str(r#"{"buttons": [{"kind": "slash", "value": "bash"}]}"#)
            .expect("answers の形");
    tako_core::claude_mod_ui::check_answers(&answers).expect_err("許可リストの外は断られる")
}

/// 見本と、#2365 より前の固定文（dispatch・`setup` / `agents_sync` / `setup_deps` / `setup_bootstrap` の
/// `format!` を見本の値で展開したもの）
fn setup_refusal_table() -> Vec<(SetupRefusal, String)> {
    use SetupRefusal as S;
    let e = || "No such file or directory (os error 2)".to_string();
    let enoent = e();
    let broken_json =
        serde_json::from_str::<serde_json::Value>("{ \"mcpServers\": ").expect_err("壊れている");
    let broken_yaml_text = "setup: [broken\n";
    let broken_yaml =
        serde_yaml::from_str::<serde_yaml::Value>(broken_yaml_text).expect_err("壊れている");
    let json_reason = tako_core::load_issue::json_error_reason(&broken_json);
    let yaml_reason = tako_core::load_issue::yaml_error_reason(&broken_yaml, broken_yaml_text);
    vec![
        (
            S::ClaudeMcpAddSpawn(e()),
            format!("claude mcp add の実行に失敗: {enoent}"),
        ),
        (
            S::ClaudeMcpAddFailed {
                status: "exit status: 1".into(),
                stderr: "boom\n".into(),
            },
            "claude mcp add が失敗 (exit exit status: 1): boom\n".into(),
        ),
        (
            S::McpConfigRead {
                path: "/h/.claude.json".into(),
                error: e(),
            },
            format!("/h/.claude.json の読み取りに失敗: {enoent}"),
        ),
        (
            S::McpConfigNotJson {
                path: "/h/.mcp.json".into(),
                reason: tako_core::load_issue::JsonReason::of(&broken_json),
            },
            format!(
                "/h/.mcp.json を JSON として解釈できないので書き換えを中止した（{json_reason}）。\
                 内容を直すか退避してからやり直してください"
            ),
        ),
        (S::McpServersNotObject, "mcpServers がオブジェクトでない".into()),
        (
            S::McpConfigDirCreate {
                path: "/h/p".into(),
                error: e(),
            },
            format!("/h/p の作成に失敗: {enoent}"),
        ),
        (
            S::McpConfigSerialize("e".into()),
            "JSON のシリアライズに失敗: e".into(),
        ),
        (
            S::McpConfigWrite {
                path: "/h/.mcp.json".into(),
                error: e(),
            },
            format!("/h/.mcp.json への書き込みに失敗: {enoent}"),
        ),
        (
            S::AnswersMalformed("invalid type: integer `1`, expected a string".into()),
            "setup answers が不正: invalid type: integer `1`, expected a string".into(),
        ),
        (
            S::AnswersEncode("e".into()),
            "setup answers の JSON 化に失敗: e".into(),
        ),
        (
            S::SetupSpawn(e()),
            format!("tako setup の起動に失敗: {enoent}"),
        ),
        (
            S::SetupStdinUnavailable,
            "tako setup の標準入力を開けない".into(),
        ),
        (
            S::AnswersSend("Broken pipe (os error 32)".into()),
            "setup answers の送信に失敗: Broken pipe (os error 32)".into(),
        ),
        (
            S::SetupWaitFailed("e".into()),
            "tako setup の完了待ちに失敗: e".into(),
        ),
        (
            S::SetupFailed {
                code: 3,
                output: "out".into(),
            },
            "tako setup が失敗しました (exit=3): out".into(),
        ),
        (
            S::SelectedAgent("x".into()),
            "selected_agent は claude / codex / agy のいずれかです: x".into(),
        ),
        (
            S::ProviderPlanKey("x".into()),
            "provider_plans のキーは claude / gpt / google のいずれかです: x".into(),
        ),
        (
            S::InstructionEmpty,
            "instruction_content は空にできません".into(),
        ),
        (S::ProjectKeyEmpty, "projects のキーは空にできません".into()),
        (
            S::ProjectCwdEmpty("k".into()),
            "projects.k.cwd は空にできません".into(),
        ),
        (
            S::LaunchAgent("x".into()),
            "launch_agent は claude / codex / agy / none のいずれかです: x".into(),
        ),
        (
            S::ModUi(mod_ui_refusal()),
            "mod_ui: slash で送れるのは許可リストのコマンドだけ。使える値: compact / clear / \
             context / cost / model / effort / tako（ui.json は書いていない）"
                .into(),
        ),
        (
            S::SleepMode("x".into()),
            "sleep_guard.mode は off / on / while-agents-running のいずれかです: x".into(),
        ),
        (
            S::SleepPower("x".into()),
            "sleep_guard.power は ac-only / always のいずれかです: x".into(),
        ),
        (
            S::Profile(ConfigError::ProfileMasterAgent(Box::new(
                ConfigError::UnknownAgent("x".into()),
            ))),
            "プロファイルの master_agent が不正: 未対応のエージェント種別 'x'（対応: claude / codex / agy）"
                .into(),
        ),
        (
            S::ConfigHomeUnresolved,
            "ホームディレクトリが取得できない（$HOME 未設定）".into(),
        ),
        (
            S::ConfigRead(e()),
            format!("config.yaml の読み取りに失敗: {enoent}"),
        ),
        (
            S::ConfigParse(YamlReason::of(&broken_yaml, broken_yaml_text)),
            format!("config.yaml のパースに失敗: {yaml_reason}"),
        ),
        (
            S::ChangelogParse(YamlReason::of(&broken_yaml, broken_yaml_text)),
            format!("changes.yaml のパースに失敗: {yaml_reason}"),
        ),
        (
            S::ChangelogPlatform {
                revision: 7,
                value: "linux".into(),
            },
            "changes.yaml revision 7 の platforms に未知の値: linux（macos / windows）".into(),
        ),
        (
            S::SyncSourceUnset,
            "共通ルールの正本パスが設定されていません。\n\
             tako setup で設定するか、--source オプションで指定してください"
                .into(),
        ),
        (
            S::SyncSourceMissing("/h/rules.md".into()),
            "正本ファイルが見つかりません: /h/rules.md\n\
             ファイルを作成するか、tako setup で正本のパスを設定してください"
                .into(),
        ),
        (
            S::SyncSourceRead(e()),
            format!("正本ファイルの読み取りに失敗: {enoent}"),
        ),
        (S::SyncSourceEmpty, "正本ファイルが空です".into()),
        (
            S::UnknownDep {
                got: "x".into(),
                allowed: "tmux / gh".into(),
            },
            "不明な依存: \"x\"（この環境の対象は tmux / gh）".into(),
        ),
        (
            S::DepInstallerSpawn {
                program: "/opt/homebrew/bin/brew".into(),
                error: e(),
            },
            format!("/opt/homebrew/bin/brew を起動できません: {enoent}"),
        ),
        (
            S::DepInstallerFailed {
                command: "brew install tmux".into(),
                code: 1,
                log: "  Error: x \n".into(),
            },
            "brew install tmux が失敗しました（exit 1）。上に出ているエラーを確認してください\nError: x"
                .into(),
        ),
        (
            S::DepMissingAfterInstall {
                command: "brew install tmux".into(),
                bin: "tmux".into(),
            },
            "brew install tmux は正常終了しましたが tmux が見つかりません。\n\
             ターミナルを開き直してから `tako setup deps` で確認してください"
                .into(),
        ),
        (
            S::UnknownBootstrapAgent {
                got: "x".into(),
                allowed: "claude / codex / agy".into(),
            },
            "不明なエージェント: \"x\"（claude / codex / agy のいずれか）".into(),
        ),
        (
            S::BootstrapHomeUnresolved,
            "ホームディレクトリを特定できません（HOME が未設定）".into(),
        ),
        (
            S::InstallDuringSelfTest,
            "セルフテスト中は実インストールを行いません（dry_run でのみ呼べます）".into(),
        ),
        (
            S::InstallNotDelegable {
                os: "linux".into(),
                command: INSTALL_CMD.into(),
            },
            format!(
                "この環境では tako が自動インストールを代行できません（{}）。\n\
                 次のコマンドを自分で実行してから `tako setup` をやり直してください:\n  {}",
                "linux", INSTALL_CMD,
            ),
        ),
        (
            S::NoDownloader,
            "curl も wget も見つかりません。どちらかを導入してから再実行してください\n\
             （macOS なら通常 curl が標準で入っています）"
                .into(),
        ),
        (
            S::InstallerToolSpawn {
                program: "/usr/bin/curl".into(),
                error: e(),
            },
            format!("{} を起動できません: {enoent}", "/usr/bin/curl"),
        ),
        (
            S::InstallerFetchFailed {
                url: INSTALL_URL.into(),
                detail: FetchDetail::Stderr("curl: (6) Could not resolve host: claude.ai".into()),
            },
            old_fetch_failed("（curl: (6) Could not resolve host: claude.ai）"),
        ),
        (
            S::InstallerFetchFailed {
                url: INSTALL_URL.into(),
                detail: FetchDetail::Exit {
                    program: "/usr/bin/curl".into(),
                    code: 22,
                },
            },
            old_fetch_failed(&format!("（{} が exit {}）", "/usr/bin/curl", 22)),
        ),
        (
            S::InstallerUnreadable(e()),
            format!("取得したインストーラを読めません: {enoent}"),
        ),
        (
            S::NotAnInstaller {
                url: INSTALL_URL.into(),
            },
            format!(
                "取得した内容がインストーラではありません（{} が HTML かエラーページを返しています）。\n\
                 社内プロキシやネットワーク制限が疑われます。ブラウザで {} を開いて中身を確認するか、\n\
                 ネットワークを変えて再実行してください",
                INSTALL_URL, INSTALL_URL
            ),
        ),
        (
            S::InstallerOutOfMemory {
                log: "  Killed \n".into(),
            },
            format!(
                "インストールがメモリ不足で中断されました（exit 137）。\
                 空きメモリを増やしてから再実行してください{}",
                "\nKilled"
            ),
        ),
        (
            S::InstallerKilled {
                code: 143,
                log: String::new(),
            },
            format!(
                "インストールが途中で強制終了しました（exit {}）。\
                 もう一度実行するか、上に出ているメッセージを確認してください{}",
                143, ""
            ),
        ),
        (
            S::InstallerFailed {
                product: "Codex CLI".into(),
                code: 1,
                troubleshoot_url: "https://learn.chatgpt.com/docs/codex/cli".into(),
                log: "error: x\n".into(),
            },
            format!(
                "{} のインストーラが失敗しました（exit {}）。上に出ているエラーを確認してください。\
                 解決しない場合は {} を参照してください{}",
                "Codex CLI", 1, "https://learn.chatgpt.com/docs/codex/cli", "\nerror: x"
            ),
        ),
        (
            S::InstalledButMissing {
                launcher: "~/.local/bin/claude".into(),
                command: INSTALL_CMD.into(),
            },
            format!(
                "インストーラは正常終了しましたが {} が見つかりません。\n\
                 `{}` を手で実行して、出力に出るエラーを確認してください",
                "~/.local/bin/claude", INSTALL_CMD
            ),
        ),
        // #2557 で案内の行を改めた（1 行目は #2365 より前のまま）: sh の `export PATH="~/…:$PATH"` を
        // やめ、足すディレクトリ（`$HOME/…` の式・重複なし）だけを並べ、構文はそのシェルの書き方に任せる
        (
            S::ShellProfileUnknown {
                shell: "/usr/bin/false".into(),
                dirs: vec!["$HOME/.local/bin".into()],
            },
            format!(
                "使っているシェル（{}）の設定ファイルが分かりません。\n\
                 次のディレクトリを PATH の先頭へ足す設定を、そのシェルの書き方で\
                 ご自身のシェルの設定ファイルへ追加してください（$HOME はホームディレクトリ）:\n{}",
                "/usr/bin/false", "  $HOME/.local/bin"
            ),
        ),
        (
            S::ShellProfileUnknown {
                shell: String::new(),
                dirs: vec!["$HOME/.local/bin".into(), "/opt/tako/bin".into()],
            },
            format!(
                "使っているシェル（{}）の設定ファイルが分かりません。\n\
                 次のディレクトリを PATH の先頭へ足す設定を、そのシェルの書き方で\
                 ご自身のシェルの設定ファイルへ追加してください（$HOME はホームディレクトリ）:\n{}",
                "不明", "  $HOME/.local/bin\n  /opt/tako/bin"
            ),
        ),
        // home の外だけなら `$HOME` の注記を添えない
        (
            S::ShellProfileUnknown {
                shell: "/bin/tcsh".into(),
                dirs: vec!["/opt/tako/bin".into()],
            },
            format!(
                "使っているシェル（{}）の設定ファイルが分かりません。\n\
                 次のディレクトリを PATH の先頭へ足す設定を、そのシェルの書き方で\
                 ご自身のシェルの設定ファイルへ追加してください:\n{}",
                "/bin/tcsh", "  /opt/tako/bin"
            ),
        ),
        (
            S::ShellProfileUnknownForUndo,
            "使っているシェルの設定ファイルが分かりません".into(),
        ),
        (
            S::UserPathNotReflected {
                dir: "~\\.local\\bin".into(),
            },
            format!(
                "ユーザー PATH へ {} を追加できませんでした（書き込み後も反映されていません）。\n\
                 設定 → システム → バージョン情報 → 環境変数 から手で追加してください",
                "~\\.local\\bin"
            ),
        ),
        (
            S::PathBlock(PathBlockError::Write {
                path: "/h/.zprofile".into(),
                error: e(),
            }),
            format!("{} へ書けません: {enoent}", "/h/.zprofile"),
        ),
        (
            S::CliLink(LinkError::Remove {
                path: "/h/.local/bin/tako".into(),
                error: e(),
            }),
            format!("{} を削除できません: {enoent}", "/h/.local/bin/tako"),
        ),
        (
            S::UserPath(UserPathError::Unsupported),
            "このプラットフォームにはプロセス外に永続する PATH がありません（profile 経路を使ってください）"
                .into(),
        ),
        // #2789 で足した断り（#2365 より前の文は無いので、足した時点の日本語を固定する）
        (
            S::AnswersUnreadable {
                source: tako_control::setup::AnswersSource::File("/h/answers.json".into()),
                reason: tako_core::text::TextDecodeError::Utf16WithoutBom { big_endian: false },
            },
            "setup answers（ファイル /h/answers.json）を読めません: BOM の無い UTF-16LE に見えます\
             （NUL のバイトを含みます）。UTF-8 で保存し直してください（PowerShell なら `Out-File -Encoding utf8`）"
                .into(),
        ),
        (
            S::AnswersEmpty(tako_control::setup::AnswersSource::Stdin),
            "setup answers（標準入力）が空です。JSON のオブジェクトを渡してください（既定のままなら `{}`）"
                .into(),
        ),
        // #2433 で足した winget の断り（#2365 より前の文は無いので、足した時点の日本語を固定する）
        (
            S::DepElevationDeclined { bin: "git".into() },
            "git の導入は管理者の確認（UAC）で取り消されました。\
             入れるときは、もう一度実行して確認の画面で「はい」を選んでください"
                .into(),
        ),
        (
            S::DepSourceUnreachable {
                command: "winget install --id Git.Git".into(),
                code: "0x80072EFD".into(),
                log: "  InternetOpenUrl() failed. \n".into(),
            },
            "winget install --id Git.Git が取得元に届きませんでした（exit 0x80072EFD）。\
             ネットワークとプロキシの設定を確かめてから、もう一度実行してください\nInternetOpenUrl() failed."
                .into(),
        ),
        (
            S::DepInstallerTooOld {
                command: "winget install --id Git.Git".into(),
                log: String::new(),
            },
            "winget が tako の渡す引数を受け付けませんでした（版が古い可能性があります）。\
             Microsoft Store の「アプリ インストーラー」を更新してから、もう一度実行してください: winget install --id Git.Git"
                .into(),
        ),
        (
            S::DepWingetFailed {
                command: "winget install --id Git.Git".into(),
                code: "0x8A150006".into(),
                log: "Installer failed with exit code: 1".into(),
            },
            "winget install --id Git.Git が失敗しました（exit 0x8A150006）。上に出ているエラーを確認してください\n\
             Installer failed with exit code: 1"
                .into(),
        ),
        // #2967 で足した（#2365 より後なので「前の固定文」は今の日本語）
        (
            S::ClaudeMcpTimedOut {
                step: "add".into(),
                waited_secs: 15,
            },
            "claude mcp add が 15 秒で応答しなかったので打ち切りました（MCP の登録は確かめられませんでした）。\
             次の一手: 同じコマンド（claude mcp add）を端末で手で実行して止まる理由（ログイン・ネットワーク・設定ファイルの錠）を\
             確かめてから、tako setup-mcp をやり直してください"
                .into(),
        ),
        // #3061 で足した（#2365 より後なので「前の固定文」は今の日本語）
        (
            S::McpConfigContended {
                path: "/h/.claude.json".into(),
                attempts: 5,
            },
            "/h/.claude.json を書き換えようとするたびに claude 自身が書き換えていたので、5 回で諦めました\
             （claude の書き込みを消さないため、何も書いていません）。\
             次の一手: 動いている claude が落ち着いてから tako setup-mcp をやり直してください"
                .into(),
        ),
    ]
}

/// 見本の公式インストーラ（取得元と 1 行）
const INSTALL_URL: &str = "https://claude.ai/install.sh";
const INSTALL_CMD: &str = "curl -fsSL https://claude.ai/install.sh | bash";

/// #2365 より前の `fetch_installer` の取得失敗の文（`detail` は括弧つきの添え書き）
fn old_fetch_failed(detail: &str) -> String {
    format!(
        "インストーラを取得できませんでした: {}\n\
         {}\n\
         ネットワーク接続とプロキシ設定を確認してから再実行してください。\n\
         社内プロキシ環境では {} へのアクセス許可が要ることがあります",
        INSTALL_URL, detail, INSTALL_URL,
    )
}

/// tako-core の profile の PATH ブロックの断りの見本と、#2365 より前の `shell_profile` の固定文
fn path_block_table() -> Vec<(PathBlockError, String)> {
    let enoent = "No such file or directory (os error 2)";
    let p = "/h/.zprofile";
    vec![
        (
            PathBlockError::NoDirs,
            "PATH へ通すディレクトリが 1 つもありません".into(),
        ),
        (
            PathBlockError::Read {
                path: p.into(),
                error: enoent.into(),
            },
            format!("{} を読めません: {enoent}", p),
        ),
        (
            PathBlockError::CreateDir {
                path: "/h".into(),
                error: enoent.into(),
            },
            format!("{} を作成できません: {enoent}", "/h"),
        ),
        (
            PathBlockError::Write {
                path: p.into(),
                error: enoent.into(),
            },
            format!("{} へ書けません: {enoent}", p),
        ),
    ]
}

/// tako CLI の symlink の断りの見本と、#2365 より前の `tako_cli_path` の固定文（Windows だけの
/// `SymlinkUnsupported` は、io::Error に包んだ文を「作成できません」が包んでいた形のまま）
fn link_error_table() -> Vec<(LinkError, String)> {
    let enoent = "No such file or directory (os error 2)";
    let l = "/h/.local/bin/tako";
    vec![
        (
            LinkError::Create {
                path: l.into(),
                error: enoent.into(),
            },
            format!("{} を作成できません: {enoent}", l),
        ),
        (
            LinkError::Replace {
                path: l.into(),
                error: enoent.into(),
            },
            format!("{} を置き換えられません: {enoent}", l),
        ),
        (
            LinkError::Remove {
                path: l.into(),
                error: enoent.into(),
            },
            format!("{} を削除できません: {enoent}", l),
        ),
        (
            LinkError::SymlinkUnsupported {
                path: "C:\\Users\\winuser\\.local\\bin\\tako".into(),
            },
            // 外側の `{} を作成できません: {e}` の `{e}` に、io::Error に包んだ内側の文が入っていた
            format!(
                "{} を作成できません: {} への symlink はこの OS では張れません（ユーザー環境変数 Path を使います）",
                "C:\\Users\\winuser\\.local\\bin\\tako", "C:\\Users\\winuser\\.local\\bin\\tako"
            ),
        ),
    ]
}

/// Windows のユーザー PATH の断りの見本と、#2365 より前の `user_path` の固定文
fn user_path_table() -> Vec<(UserPathError, String)> {
    vec![
        (
            UserPathError::Unsupported,
            "このプラットフォームにはプロセス外に永続する PATH がありません（profile 経路を使ってください）"
                .into(),
        ),
        (
            UserPathError::Spawn {
                program: "powershell.exe".into(),
                error: "Access is denied. (os error 5)".into(),
            },
            format!(
                "{} を起動できません: {}",
                "powershell.exe", "Access is denied. (os error 5)"
            ),
        ),
        (
            UserPathError::Failed {
                code: 1,
                stderr: "Access is denied.".into(),
            },
            format!(
                "PowerShell がユーザー PATH の操作に失敗しました（exit {}）: {}",
                1, "Access is denied."
            ),
        ),
        (
            UserPathError::BadOutput {
                output: "TAKO_KIND=ExpandString".into(),
            },
            format!(
                "ユーザー PATH の読み出し結果を解釈できません: {:?}",
                "TAKO_KIND=ExpandString"
            ),
        ),
        // #2959 で足した断り（#2365 より後に生まれたので、旧い固定文は今の日本語の文そのもの）
        (
            UserPathError::VerificationProcess,
            "検証用の起動（TAKO_ISOLATED・セルフテスト・テスト）なので、利用者全体のレジストリの\
             ユーザー環境変数 Path へは書きません（#2959）"
                .into(),
        ),
    ]
}

/// 見本と、#2365 より前の `Display` の文
fn agent_mcp_table() -> Vec<(AgentMcpError, String)> {
    use AgentMcpError as A;
    let codex = WorkerAgent::Codex;
    vec![
        (
            A::CliNotFound { agent: codex },
            "codex CLI が見つからないので MCP 登録できません。次の一手: codex を導入して PATH を通してから \
             tako setup-mcp --agent codex をやり直してください（導入の案内: https://developers.openai.com/codex/cli）"
                .into(),
        ),
        (
            A::ScopeUnsupported {
                agent: WorkerAgent::Agy,
                scope: "project",
            },
            "agy は scope=project の MCP 登録に対応していません（ユーザーグローバルのみ）。\
             次の一手: --project を外して tako setup-mcp --agent agy を実行してください"
                .into(),
        ),
        (
            A::Spawn {
                agent: codex,
                detail: "Permission denied (os error 13)".into(),
            },
            "codex mcp add を起動できませんでした（Permission denied (os error 13)）。\
             次の一手: which codex でパスを確認し、実行権限があるか見てください"
                .into(),
        ),
        (
            A::CommandFailed {
                agent: codex,
                code: None,
                stderr: "  bad flag \n".into(),
            },
            "codex mcp add が失敗しました (exit signal): bad flag。\
             次の一手: 同じコマンドを手で実行して出力を確認してください（codex mcp add --help）"
                .into(),
        ),
        (
            A::NotReflected { agent: codex },
            "codex mcp add は成功したのに codex mcp list に tako が現れません（書式非対応・バージョン差の疑い）。\
             次の一手: codex --version と codex mcp list の出力を添えて tako の Issue へ報告してください"
                .into(),
        ),
        (
            A::NotSupportedHere {
                agent: WorkerAgent::Claude,
            },
            "claude の MCP 登録はこの経路では扱いません（claude は dispatch::setup_mcp が担当）".into(),
        ),
        // #2967 で足した（#2365 より後なので「前の固定文」は今の日本語）
        (
            A::TimedOut {
                agent: codex,
                step: "mcp list".into(),
                waited_secs: 15,
            },
            "codex mcp list が 15 秒で応答しなかったので打ち切りました（MCP の登録は確かめられませんでした）。\
             次の一手: 同じコマンド（codex mcp list）を端末で手で実行して止まる理由（ログイン・ネットワーク・設定ファイルの錠）を\
             確かめてから、tako setup-mcp --agent codex をやり直してください"
                .into(),
        ),
        // #3061 で足した（#2365 より後なので「前の固定文」は今の日本語）
        (
            A::ConfigWrite {
                agent: codex,
                path: "/h/.codex/config.toml".into(),
                error: "No space left on device (os error 28)".into(),
            },
            "codex の設定ファイル /h/.codex/config.toml を更新できませんでした（No space left on device (os error 28)）。\
             元の設定はそのまま残っています。\
             次の一手: 置き場の権限とディスクの空きを確かめてから tako setup-mcp --agent codex をやり直してください"
                .into(),
        ),
        (
            A::ConfigContended {
                agent: codex,
                path: "/h/.codex/config.toml".into(),
                attempts: 5,
            },
            "codex の設定ファイル /h/.codex/config.toml を書き換えようとするたびに codex 自身が書き換えていたので、\
             5 回で諦めました（codex の書き込みを消さないため、何も書いていません）。\
             次の一手: 動いている codex が落ち着いてから tako setup-mcp --agent codex をやり直してください"
                .into(),
        ),
    ]
}

/// [`check_os_row`] に、「見つからない」の読みが日英で**同じ**こと（英語だけ ` not found` を含めて
/// 404 へ寄るのも許さない）を足した 1 行の検査
fn check_setup_row(
    failures: &mut Vec<String>,
    what: &str,
    at: &dyn Fn(Lang) -> String,
    old: &str,
    ja: &str,
    en: &str,
) {
    check_os_row(failures, what, at, old, ja, en);
    if E::says_not_found(en) && !E::says_not_found(ja) {
        failures.push(format!(
            "{}: {what}: 日本語は「見つからない」と言わないのに英語に ` not found` がある \
             （リモートの HTTP 層が英語表示だけ 404 へ寄せる）: {en}",
            at(Lang::En)
        ));
    }
}

#[test]
fn setup系の断りは全バリアントが日英を持ち日本語は2365より前の固定文とバイト一致() {
    let mut failures = Vec::new();

    let table = setup_refusal_table();
    covers_every(
        &table.iter().map(|(r, _)| r.clone()).collect::<Vec<_>>(),
        setup_refusal_index,
        SETUP_REFUSAL_VARIANTS,
        "SetupRefusal",
    );
    for (r, old) in &table {
        let debug = format!("{r:?}");
        let at = |lang| {
            where_written(
                SETUP_REFUSAL_SRC,
                SETUP_REFUSAL_PATH,
                "impl SetupRefusal {",
                &debug,
                lang,
            )
        };
        let (ja, en) = (r.text_in(Lang::Ja), r.text_in(Lang::En));
        check_setup_row(&mut failures, &debug, &at, old, &ja, &en);
        if r.clone().into_ja() != ja {
            failures.push(format!("{debug}: into_ja が text_in(Ja) と違う"));
        }
    }

    let table = agent_mcp_table();
    covers_every(
        &table.iter().map(|(e, _)| e.clone()).collect::<Vec<_>>(),
        agent_mcp_index,
        AGENT_MCP_VARIANTS,
        "AgentMcpError",
    );
    for (e, old) in &table {
        let debug = format!("{e:?}");
        let at = |lang| {
            where_written(
                AGENT_MCP_SRC,
                AGENT_MCP_PATH,
                "    pub fn text_in(&self, lang: tako_core::i18n::Lang) -> String {",
                &debug,
                lang,
            )
        };
        let (ja, en) = (e.text_in(Lang::Ja), e.text_in(Lang::En));
        check_setup_row(&mut failures, &debug, &at, old, &ja, &en);
    }

    // bootstrap の path / undo-path の中身（tako-core の 3 型）
    let table = path_block_table();
    covers_every(
        &table.iter().map(|(e, _)| e.clone()).collect::<Vec<_>>(),
        path_block_index,
        PATH_BLOCK_VARIANTS,
        "PathBlockError",
    );
    for (e, old) in &table {
        let debug = format!("{e:?}");
        let at = |lang| {
            where_written(
                SHELL_PROFILE_SRC,
                SHELL_PROFILE_PATH,
                "impl PathBlockError {",
                &debug,
                lang,
            )
        };
        let (ja, en) = (e.text_in(Lang::Ja), e.text_in(Lang::En));
        check_setup_row(&mut failures, &debug, &at, old, &ja, &en);
        if e.clone().into_ja() != ja {
            failures.push(format!("{debug}: into_ja が text_in(Ja) と違う"));
        }
    }
    let table = link_error_table();
    covers_every(
        &table.iter().map(|(e, _)| e.clone()).collect::<Vec<_>>(),
        link_error_index,
        LINK_ERROR_VARIANTS,
        "LinkError",
    );
    for (e, old) in &table {
        let debug = format!("{e:?}");
        let at = |lang| {
            where_written(
                TAKO_CLI_PATH_SRC,
                TAKO_CLI_PATH_PATH,
                "impl LinkError {",
                &debug,
                lang,
            )
        };
        let (ja, en) = (e.text_in(Lang::Ja), e.text_in(Lang::En));
        check_setup_row(&mut failures, &debug, &at, old, &ja, &en);
        if e.clone().into_ja() != ja {
            failures.push(format!("{debug}: into_ja が text_in(Ja) と違う"));
        }
    }
    let table = user_path_table();
    covers_every(
        &table.iter().map(|(e, _)| e.clone()).collect::<Vec<_>>(),
        user_path_index,
        USER_PATH_VARIANTS,
        "UserPathError",
    );
    for (e, old) in &table {
        let debug = format!("{e:?}");
        let at = |lang| {
            where_written(
                USER_PATH_SRC,
                USER_PATH_PATH,
                "impl UserPathError {",
                &debug,
                lang,
            )
        };
        let (ja, en) = (e.text_in(Lang::Ja), e.text_in(Lang::En));
        check_setup_row(&mut failures, &debug, &at, old, &ja, &en);
        if e.clone().into_ja() != ja {
            failures.push(format!("{debug}: into_ja が text_in(Ja) と違う"));
        }
    }
    report_all(failures);
}

/// 包み（answers の `mod_ui: ` / profile の断り / config.yaml・changes.yaml のパース / MCP 設定の JSON）は
/// 中身の型と同じ言語で組む・導入器の出力の添え方（空なら添えない）・dispatch の載せ方で 1 つの断りに
/// 日英が混ざらない・answers の検証は型の口が表示言語、従来の口が日本語
#[test]
fn setup系の断りの包みと載せ方() {
    let ui = mod_ui_refusal();
    let profile = ConfigError::ProfileWorkerAgent(Box::new(ConfigError::UnknownAgent("x".into())));
    let broken = "a: [\n";
    let yaml = serde_yaml::from_str::<serde_yaml::Value>(broken).expect_err("壊れている");
    let reason = YamlReason::of(&yaml, broken);
    let json = serde_json::from_str::<serde_json::Value>("{").expect_err("壊れている");
    let json_reason = tako_core::load_issue::JsonReason::of(&json);
    for lang in [Lang::Ja, Lang::En] {
        assert!(SetupRefusal::ModUi(ui.clone())
            .text_in(lang)
            .ends_with(&ui.text_in(lang)));
        assert_eq!(
            SetupRefusal::Profile(profile.clone()).text_in(lang),
            profile.text_in(lang)
        );
        assert!(SetupRefusal::ConfigParse(reason.clone())
            .text_in(lang)
            .ends_with(&reason.text_in(lang)));
        assert!(SetupRefusal::McpConfigNotJson {
            path: "/x".into(),
            reason: json_reason.clone(),
        }
        .text_in(lang)
        .contains(&json_reason.text_in(lang)));
        // 導入器の出力が空なら添えない（改行で終わらない）
        let quiet = SetupRefusal::DepInstallerFailed {
            command: "brew install tmux".into(),
            code: 1,
            log: " \n ".into(),
        }
        .text_in(lang);
        assert!(!quiet.contains('\n'), "{quiet:?}");
    }
    // dispatch の載せ方そのまま（`invalid` = 前置き + 理由。前置きと理由の言語がそろう）
    assert_eq!(
        E::InvalidParams(SetupRefusal::SelectedAgent("x".into()).text_in(Lang::En))
            .text_in(Lang::En),
        "invalid parameter: selected_agent must be one of claude / codex / agy: x"
    );
    assert_eq!(
        E::InvalidParams(SetupRefusal::SelectedAgent("x".into()).text_in(Lang::Ja))
            .text_in(Lang::Ja),
        "無効なパラメータ: selected_agent は claude / codex / agy のいずれかです: x"
    );
    // answers の検証: 型の口は中身の型を返し、従来の口（CLI の `tako setup`）は日本語の文
    let answers: tako_control::setup::SetupAnswers =
        serde_json::from_str(r#"{"sleep_guard": {"power": "battery"}}"#).expect("answers の形");
    let typed = answers.validate_typed().expect_err("power の値が不正");
    assert_eq!(typed, SetupRefusal::SleepPower("battery".into()));
    assert_eq!(answers.validate().expect_err("同じ断り"), typed.into_ja());

    // bootstrap: 中身の型（tako-core）を包む断りは中身と同じ言語で組む・インストーラの出力の添え方
    // （空なら添えない）・従来の口（tako-core の `String` の口）は日本語
    let block = PathBlockError::NoDirs;
    let link = LinkError::SymlinkUnsupported {
        path: "C:\\x".into(),
    };
    let user = UserPathError::Failed {
        code: 1,
        stderr: "e".into(),
    };
    for lang in [Lang::Ja, Lang::En] {
        assert_eq!(
            SetupRefusal::from(block.clone()).text_in(lang),
            block.text_in(lang)
        );
        assert_eq!(
            SetupRefusal::from(link.clone()).text_in(lang),
            link.text_in(lang)
        );
        assert_eq!(
            SetupRefusal::from(user.clone()).text_in(lang),
            user.text_in(lang)
        );
        for quiet in [
            SetupRefusal::InstallerOutOfMemory { log: " \n".into() },
            SetupRefusal::InstallerKilled {
                code: 130,
                log: String::new(),
            },
        ] {
            let text = quiet.text_in(lang);
            assert!(!text.contains('\n'), "{text:?}");
        }
    }
    // 英語の「1 個 / N 個」と `$HOME` の注記（#2557）
    let one = SetupRefusal::ShellProfileUnknown {
        shell: String::new(),
        dirs: vec!["$HOME/.local/bin".into()],
    };
    assert_eq!(
        one.text_in(Lang::En),
        "cannot tell which settings file your shell (unknown) uses.\n\
         Add the following directory to the front of PATH in your shell's settings file, \
         written in that shell's own syntax ($HOME is your home directory):\n  $HOME/.local/bin"
    );
    let two = SetupRefusal::ShellProfileUnknown {
        shell: "/bin/tcsh".into(),
        dirs: vec!["/opt/tako/bin".into(), "/opt/x/bin".into()],
    };
    assert!(two.text_in(Lang::En).contains(
        "Add the following directories to the front of PATH in your shell's settings file, \
         written in that shell's own syntax:\n  /opt/tako/bin\n  /opt/x/bin"
    ));
    // 従来の口（tako-core）: 日本語の文
    let home = std::env::temp_dir().join(format!("tako-2365b-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).expect("一時の HOME");
    assert_eq!(
        tako_core::shell_profile::ensure_dirs_on_path_in(
            &home,
            tako_core::shell_profile::ShellKind::Zsh,
            &[],
            None
        )
        .expect_err("空は断る"),
        block.text_in(Lang::Ja)
    );
    assert_eq!(
        tako_core::shell_profile::ensure_dirs_on_path_in_typed(
            &home,
            tako_core::shell_profile::ShellKind::Zsh,
            &[],
            None
        )
        .expect_err("空は断る"),
        PathBlockError::NoDirs
    );
    let _ = std::fs::remove_dir_all(&home);
    assert_eq!(
        tako_core::platform::user_path::parse_read_output("x").expect_err("目印が無い"),
        UserPathError::BadOutput { output: "x".into() }.text_in(Lang::Ja)
    );
}

/// 型の口の本体（断りの文は `SetupRefusal` / `AgentMcpError` / `ConfigError` にだけ置く）
const SETUP_REFUSAL_SCOPES: &[(&str, &str, Span)] = &[
    (
        DISPATCH_PATH,
        DISPATCH_SRC,
        Span::Item("pub fn setup_mcp_typed("),
    ),
    (
        DISPATCH_PATH,
        DISPATCH_SRC,
        Span::Item("pub fn setup_mcp_agents("),
    ),
    (
        DISPATCH_PATH,
        DISPATCH_SRC,
        Span::Item("fn setup_mcp_via_cli("),
    ),
    (
        DISPATCH_PATH,
        DISPATCH_SRC,
        Span::Item("fn setup_mcp_direct("),
    ),
    // #3061: 直書きの本体と旧 settings.json の掃除は `_with` / `_at` へ移った
    (
        DISPATCH_PATH,
        DISPATCH_SRC,
        Span::Item("fn setup_mcp_direct_with("),
    ),
    (
        DISPATCH_PATH,
        DISPATCH_SRC,
        Span::Item("fn clean_legacy_settings_json_at("),
    ),
    (
        DISPATCH_PATH,
        DISPATCH_SRC,
        Span::Item("fn run_setup_cli_within("),
    ),
    (
        SETUP_PATH,
        SETUP_SRC,
        Span::Item("    pub fn validate_typed("),
    ),
    (
        SETUP_PATH,
        SETUP_SRC,
        Span::Item("pub fn config_yaml_path_typed("),
    ),
    (
        SETUP_PATH,
        SETUP_SRC,
        Span::Item("pub fn load_config_typed("),
    ),
    (
        SETUP_PATH,
        SETUP_SRC,
        Span::Item("pub fn load_config_from_typed("),
    ),
    (SETUP_PATH, SETUP_SRC, Span::Item("fn parse_changes(")),
    (SETUP_PATH, SETUP_SRC, Span::Item("fn changes_for_typed(")),
    (
        SETUP_PATH,
        SETUP_SRC,
        Span::Item("pub fn changes_status_typed("),
    ),
    (
        AGENTS_SYNC_PATH,
        AGENTS_SYNC_SRC,
        Span::Item("pub fn sync_rules("),
    ),
    (
        AGENTS_SYNC_PATH,
        AGENTS_SYNC_SRC,
        Span::Item("pub fn check_sync_status("),
    ),
    (
        AGENTS_SYNC_PATH,
        AGENTS_SYNC_SRC,
        Span::Item("pub fn run_sync_typed("),
    ),
    (
        AGENTS_SYNC_PATH,
        AGENTS_SYNC_SRC,
        Span::Item("pub fn status_typed("),
    ),
    (
        SETUP_DEPS_PATH,
        SETUP_DEPS_SRC,
        Span::Item("pub fn install_typed("),
    ),
    (
        SETUP_DEPS_PATH,
        SETUP_DEPS_SRC,
        Span::Item("fn run_installer("),
    ),
    (
        SETUP_BOOTSTRAP_PATH,
        SETUP_BOOTSTRAP_SRC,
        Span::Item("pub fn parse_agent_typed("),
    ),
    (
        SETUP_BOOTSTRAP_PATH,
        SETUP_BOOTSTRAP_SRC,
        Span::Item("fn home_dir_typed("),
    ),
    (
        SETUP_BOOTSTRAP_PATH,
        SETUP_BOOTSTRAP_SRC,
        Span::Item("fn install_plan_for_typed("),
    ),
    (
        SETUP_BOOTSTRAP_PATH,
        SETUP_BOOTSTRAP_SRC,
        Span::Item("pub fn status_for_typed("),
    ),
    (
        SETUP_BOOTSTRAP_PATH,
        SETUP_BOOTSTRAP_SRC,
        Span::Item("fn status_with("),
    ),
    (
        SETUP_BOOTSTRAP_PATH,
        SETUP_BOOTSTRAP_SRC,
        Span::Item("pub fn handoff_plan_for_typed("),
    ),
    // bootstrap の install / path / undo-path（BOOTSTRAP_TYPED_HEADS）と中身の tako-core の 3 型
    (
        SETUP_BOOTSTRAP_PATH,
        SETUP_BOOTSTRAP_SRC,
        Span::Item("pub fn install_for_typed("),
    ),
    (
        SETUP_BOOTSTRAP_PATH,
        SETUP_BOOTSTRAP_SRC,
        Span::Item("fn fetch_installer("),
    ),
    (
        SETUP_BOOTSTRAP_PATH,
        SETUP_BOOTSTRAP_SRC,
        Span::Item("fn run_installer("),
    ),
    (
        SETUP_BOOTSTRAP_PATH,
        SETUP_BOOTSTRAP_SRC,
        Span::Item("fn ensure_tako_cli_link("),
    ),
    (
        SETUP_BOOTSTRAP_PATH,
        SETUP_BOOTSTRAP_SRC,
        Span::Item("fn ensure_dirs_on_path("),
    ),
    (
        SETUP_BOOTSTRAP_PATH,
        SETUP_BOOTSTRAP_SRC,
        Span::Item("pub fn ensure_path_for_typed("),
    ),
    (
        SETUP_BOOTSTRAP_PATH,
        SETUP_BOOTSTRAP_SRC,
        Span::Item("fn ensure_user_path("),
    ),
    (
        SETUP_BOOTSTRAP_PATH,
        SETUP_BOOTSTRAP_SRC,
        Span::Item("fn ensure_user_path_dirs("),
    ),
    (
        SETUP_BOOTSTRAP_PATH,
        SETUP_BOOTSTRAP_SRC,
        Span::Item("pub fn undo_path_for_typed("),
    ),
    (
        SETUP_BOOTSTRAP_PATH,
        SETUP_BOOTSTRAP_SRC,
        Span::Item("fn undo_user_path("),
    ),
    // tako-core はファイルの本体ごと（Windows の `imp` も字面で見る）
    (SHELL_PROFILE_PATH, SHELL_PROFILE_SRC, Span::Whole),
    (TAKO_CLI_PATH_PATH, TAKO_CLI_PATH_SRC, Span::Whole),
    (USER_PATH_PATH, USER_PATH_SRC, Span::Whole),
];

/// bootstrap の install / path / undo-path の型の口の本体（dispatch から下の段）
const BOOTSTRAP_TYPED_HEADS: [&str; 10] = [
    "pub fn install_for_typed(",
    "fn fetch_installer(",
    "fn run_installer(",
    "fn ensure_tako_cli_link(",
    "fn ensure_dirs_on_path(",
    "pub fn ensure_path_for_typed(",
    "fn ensure_user_path(",
    "fn ensure_user_path_dirs(",
    "pub fn undo_path_for_typed(",
    "fn undo_user_path(",
];

/// 型の口の本体が呼んではいけない口（tako-core と setup_bootstrap の `String` を返す日本語の口・
/// 型を日本語の文へ戻す `into_ja` / `Lang::Ja`）。呼ぶと中身だけ日本語のまま型の口を通り抜ける
const JA_BOOTSTRAP_INNER_CALLS: [&str; 12] = [
    "shell_profile::ensure_dirs_on_path_in(",
    "shell_profile::ensure_dir_on_path_in(",
    "shell_profile::remove_from_profile_in(",
    "tako_cli_path::ensure_link(",
    "tako_cli_path::remove_link(",
    "user_path::read()",
    "user_path::write(",
    "install_plan_for(",
    "home_dir()",
    "into_ja",
    "Lang::Ja",
    "parse_read_output(",
];

/// 型の口の本体で、日本語の口を呼んで断りに載せている行（断りを捨てる文は見ない）
fn ja_bootstrap_inner_calls(lines: &[(usize, &str)]) -> Vec<(usize, &'static str, String)> {
    let mut out = Vec::new();
    for (i, (line, code)) in lines.iter().enumerate() {
        if code.trim_start().starts_with("//") {
            continue;
        }
        if let Some(call) = JA_BOOTSTRAP_INNER_CALLS.iter().find(|c| code.contains(*c)) {
            if !statement_discards_error(lines, i) {
                out.push((*line, *call, code.trim().to_string()));
            }
        }
    }
    out
}

#[test]
fn bootstrap_の型の口は中身の日本語の口を呼ばない() {
    let mut failures = Vec::new();
    for head in BOOTSTRAP_TYPED_HEADS {
        let Some(lines) = front_scope_lines(SETUP_BOOTSTRAP_SRC, Some(head)) else {
            failures.push(format!(
                "{SETUP_BOOTSTRAP_PATH}: 走査の範囲 `{head}` が見つからない\
                 （改名で番犬が空振りする。BOOTSTRAP_TYPED_HEADS を直す）"
            ));
            continue;
        };
        for (line, call, code) in ja_bootstrap_inner_calls(&lines) {
            failures.push(format!(
                "{SETUP_BOOTSTRAP_PATH}:{line}: 型の口が日本語の口 `{call}` を呼んでいる = 英語表示でも \
                 中身だけ日本語で混ざる（tako-core の `*_typed` を呼び、SetupRefusal の包みで載せる）: {code}"
            ));
        }
    }
    report_all(failures);
}

#[test]
fn setup系の型の口の断りに日本語の固定文が無い() {
    let mut failures = Vec::new();
    for (path, src, span) in SETUP_REFUSAL_SCOPES {
        let Some(lines) = client_store_lines(src, span) else {
            failures.push(format!(
                "{path}: 走査の範囲 {} が見つからない（改名で番犬が空振りする。SETUP_REFUSAL_SCOPES を直す）",
                span_name(span)
            ));
            continue;
        };
        for (line, text) in refusal_japanese(&lines) {
            failures.push(format!(
                "{path}:{line}: 型の口の断りに日本語の固定文がある = 英語表示にもそのまま出る \
                 （SetupRefusal へバリアントを足し、日英の対を text_in に書く）: {text}"
            ));
        }
    }
    report_all(failures);
}

/// dispatch が呼んではいけない日本語の口（型の口 `*_typed` の外側）。`setup_mcp(&` は claude への
/// MCP 登録の日本語の口（定義の行 `pub fn setup_mcp(tako_binary` には当たらない）
const JA_SETUP_CALLS: [&str; 14] = [
    "setup_mcp(&",
    "setup::changes_status()",
    "setup::load_config()",
    "setup_bootstrap::parse_agent(",
    "setup_bootstrap::status_for(",
    "setup_bootstrap::handoff_plan_for(",
    "setup_bootstrap::install_for(",
    "setup_bootstrap::ensure_path_for(",
    "setup_bootstrap::undo_path_for(",
    "setup_deps::install(",
    "agents_sync::run_sync(",
    "agents_sync::status()",
    "WorkerAgent::parse(",
    ".validate().map_err(",
];

/// dispatch の本体で、日本語の口を呼んで断りに載せている行（断りを捨てる文は見ない）
fn ja_setup_calls(lines: &[(usize, &str)]) -> Vec<(usize, &'static str, String)> {
    let mut out = Vec::new();
    for (i, (line, code)) in lines.iter().enumerate() {
        if code.trim_start().starts_with("//") {
            continue;
        }
        if let Some(call) = JA_SETUP_CALLS.iter().find(|c| code.contains(*c)) {
            if !statement_discards_error(lines, i) {
                out.push((*line, *call, code.trim().to_string()));
            }
        }
    }
    out
}

/// dispatch の setup 系の分岐（`Request::SetupMcp` から `Request::AgentsSyncRules` の終わりまで）と、
/// その先の関数（claude への MCP 登録・子の `tako setup`）。`orchestrator layout` の config.yaml の
/// 読み書き（`setup::load_config()` / `mutate_config`）は別の行（#2365 の表の「config.yaml 1」）
fn setup_dispatch_lines() -> Vec<(usize, &'static str)> {
    let all = dispatch_code_lines();
    let mut out = Vec::new();
    let mut inside = false;
    for (line, code) in all.iter().copied() {
        // 始まりは `dispatch_inner` の同期の腕の字面（#2961 で `prepare_offload` にも `Request::SetupMcp {`
        // の腕ができたので、ガードの無い形だけを印にする）
        if code.contains("Request::SetupMcp { scope, pane, agent } =>")
            || code.contains("Request::SetupChanges =>")
        {
            inside = true;
        }
        // 次の分岐の頭で止める（頭の行は範囲に入れない）
        if code.contains("Request::VideoPlayback {") || code.contains("Request::SleepGuard {") {
            inside = false;
        }
        if inside {
            out.push((line, code));
        }
    }
    // 分岐の外へ出した応答の 1 実装（同期の腕と background のジョブが通る）も範囲に入れる
    // （#2433 の `setup_deps_reply`・#2956 の `setup_bootstrap_reply` / `setup_models_reply`・
    // #2961 の `setup_mcp_prepare` / `setup_mcp_reply` / `setup_run_reply`）
    for head in [
        "pub fn setup_mcp_typed(",
        "pub fn setup_mcp_agents(",
        "fn run_setup_cli_within(",
        "fn setup_deps_reply(",
        "fn setup_bootstrap_reply(",
        "fn setup_models_reply(",
        "fn setup_mcp_prepare(",
        "fn setup_mcp_reply(",
        "fn setup_run_reply(",
    ] {
        out.extend(front_scope_lines(DISPATCH_SRC, Some(head)).unwrap_or_default());
    }
    out
}

#[test]
fn dispatch_はsetup系の断りを日本語の口から載せない() {
    let lines = setup_dispatch_lines();
    assert!(
        lines.iter().any(|(_, c)| c.contains("Request::AgentsSyncRules {")),
        "dispatch の setup 系の分岐を引けない（範囲の印の改名で番犬が空振りする。setup_dispatch_lines を直す）"
    );
    let mut failures = Vec::new();
    for (line, call, code) in ja_setup_calls(&lines) {
        failures.push(format!(
            "{DISPATCH_PATH}:{line}: dispatch が日本語の口 `{call}…)` の断りを載せている = 英語表示でも \
             中身だけ日本語で混ざる（`*_typed` を呼んで SetupRefusal / ConfigError の operation / invalid で載せる）: {code}"
        ));
    }
    report_all(failures);
}

/// 番犬自身の検査: 型の口の範囲と dispatch の範囲が引け、植えた日本語・日本語の口の呼び足しを
/// 名指し、断りを捨てる文と定義の行は見逃す
#[test]
fn setup系の番犬の境界() {
    let lines = setup_dispatch_lines();
    let has = |needle: &str| lines.iter().any(|(_, code)| code.contains(needle));
    assert!(has("Request::SetupMcp {"), "setup-mcp の分岐は範囲の中");
    assert!(has("Request::SetupRun {"), "tako setup の分岐は範囲の中");
    assert!(
        has("fn run_setup_cli_within("),
        "子の tako setup は範囲の中"
    );
    // #2961: 分岐の外へ出した応答の 1 実装も範囲の中（`prepare_offload` の腕から範囲を始めない）
    assert!(
        has("SetupRefusal::AnswersMalformed("),
        "tako setup の答えの検査（`setup_run_reply`）は範囲の中"
    );
    assert!(
        !has("if !sync_arm_offload_legacy()"),
        "`prepare_offload` の腕は範囲の外（そこの setup-mcp の腕から範囲が始まっていない）"
    );
    assert!(!has("Request::VideoPlayback {"), "動画の分岐は範囲の外");
    assert!(
        !has("Request::SleepGuard {"),
        "スリープ防止の分岐は範囲の外"
    );

    let src = r#"fn d() {
    // crate::setup_deps::install(dep) はコメント
    let a = crate::setup_deps::install(dep, opts).map_err(DispatchError::Operation)?;
    let kind = WorkerAgent::parse(name).ok();
    let b = crate::setup_deps::install_typed(dep, opts).map_err(SetupRefusal::operation)?;
    let r = setup_mcp(&tako_bin, scope)?;
    parsed.validate().map_err(DispatchError::InvalidParams)?;
}
pub fn setup_mcp(tako_binary: &str) -> Result<(), String> {
    Err(SetupRefusal::SyncSourceRead(format!("正本ファイルの読み取りに失敗: {e}")))
}
"#;
    let d = front_scope_lines(src, Some("fn d(")).expect("頭を引ける");
    let found: Vec<usize> = ja_setup_calls(&d).into_iter().map(|(l, _, _)| l).collect();
    assert_eq!(found, vec![3, 6, 7], "日本語の口の 3 か所だけを名指す");
    let f = front_scope_lines(src, Some("pub fn setup_mcp(")).expect("頭を引ける");
    assert!(ja_setup_calls(&f).is_empty(), "定義の行は呼び出しではない");
    let found: Vec<usize> = refusal_japanese(&f).into_iter().map(|(l, _)| l).collect();
    assert_eq!(found, vec![10], "型の中へ書き戻した日本語を名指す");

    // bootstrap の型の口: 範囲が引け、中身の日本語の口の呼び足しを名指し、捨てる文とコメントは見逃す
    for head in BOOTSTRAP_TYPED_HEADS {
        assert!(
            front_scope_lines(SETUP_BOOTSTRAP_SRC, Some(head)).is_some(),
            "{head} の範囲を引けない"
        );
    }
    assert!(
        has("crate::setup_bootstrap::install_for_typed("),
        "bootstrap の install は dispatch の範囲の中"
    );
    let src = r#"fn ensure_dirs_on_path(home: &Path) -> Result<Value, SetupRefusal> {
    // shell_profile::ensure_dirs_on_path_in(home) はコメント
    let a = shell_profile::ensure_dirs_on_path_in(home, shell, dirs, None).map_err(|e| SetupRefusal::InstallerUnreadable(e))?;
    let on = user_path::read().map(|v| v.raw).unwrap_or_default();
    let b = shell_profile::ensure_dirs_on_path_in_typed(home, shell, dirs, None)?;
    let c = tako_cli_path::remove_link_typed(link).map_err(LinkError::into_ja);
    let d = install_plan_for(agent)?;
}
"#;
    let d = front_scope_lines(src, Some("fn ensure_dirs_on_path(")).expect("頭を引ける");
    let found: Vec<usize> = ja_bootstrap_inner_calls(&d)
        .into_iter()
        .map(|(l, _, _)| l)
        .collect();
    assert_eq!(found, vec![3, 6, 7], "日本語の口の 3 か所だけを名指す");
}

// ---- #2365 の続き: dispatch の `op_err` が載せる中身（git の書き込み系・Web ビュー・固定文） ----
//
// `op_err` は中身の `Display` をそのまま `Operation` の文にする。中身の大半（`PaneTreeError` /
// `WorkspaceError` / `HostRefusal`）は日英済みで、日本語のまま残っていたのは次の 3 つだった:
// (1) tako-core の git の書き込み系（`git.rs`。commit / pull / push / stage / unstage / ブランチの作成と
//     切替 / マージ / 中止と、ブランチ名の検証）→ `tako_core::git::GitError`（型の口 `*_typed`）
// (2) GUI の Web ビューの navigate / eval と URL の検査（`webview.rs`）→ `HostRefusal`（上の GUI 側の口の節）
// (3) dispatch が `op_err("…")` へ渡していた日本語の固定文 2 つ（どちらも届かない経路）
// ここでは (1) の表（全バリアントが日英・日本語は #2365 より前の固定文とバイト一致・見つからないの読みが
// 日英で同じ）と、(1) の型の口の本体・dispatch の git の口・(3) の書き足しを `file:line` で名指す。
// git 自身の stderr（`GitError::Failed`）は外部の出力なので日英とも同じ文をそのまま載せる

// git.rs のソース（`GIT_SRC` / `GIT_PATH`）は変更履歴の打ち切りの節（#2541）と同じものを使う
use tako_core::git::GitError;

/// `GitError` の通し番号（網羅 match = バリアントを足すとここがコンパイルで落ちる）
fn git_error_index(e: &GitError) -> usize {
    match e {
        GitError::Spawn(_) => 0,
        GitError::Failed(_) => 1,
        GitError::EmptyCommitMessage => 2,
        GitError::BranchNameEmpty => 3,
        GitError::BranchNameLeadingDash => 4,
        GitError::BranchNameSpace => 5,
        GitError::BranchNameChar(_) => 6,
        GitError::BranchNameDots => 7,
        GitError::BranchNameSlash => 8,
        GitError::BranchNameEnd => 9,
        GitError::BranchNameDotComponent => 10,
        GitError::BranchMissing(_) => 11,
        GitError::BranchExists(_) => 12,
        GitError::StartPointMissing(_) => 13,
        GitError::MergeFailed => 14,
        GitError::NothingToAbort => 15,
        GitError::CommitUnparsable(_) => 16,
    }
}

const GIT_ERROR_VARIANTS: usize = 17;

/// 見本と、#2365 より前の `git.rs` の固定文（`Failed` は git の stderr = 枠の無い素通し）
fn git_error_table() -> Vec<(GitError, String)> {
    let enoent = "No such file or directory (os error 2)";
    let stderr = "fatal: pathspec 'nope.txt' did not match any files";
    vec![
        (
            GitError::Spawn(enoent.into()),
            format!("git を実行できない: {enoent}"),
        ),
        (GitError::Failed(stderr.into()), stderr.into()),
        (
            GitError::EmptyCommitMessage,
            "コミットメッセージが空です".into(),
        ),
        (GitError::BranchNameEmpty, "ブランチ名が空です".into()),
        (
            GitError::BranchNameLeadingDash,
            "ブランチ名を - で始めることはできません".into(),
        ),
        (
            GitError::BranchNameSpace,
            "ブランチ名に空白・制御文字は使えません".into(),
        ),
        (
            GitError::BranchNameChar('~'),
            "ブランチ名に ~ は使えません".into(),
        ),
        (
            GitError::BranchNameDots,
            "ブランチ名に .. や @{ は使えません".into(),
        ),
        (
            GitError::BranchNameSlash,
            "ブランチ名の / の使い方が不正です".into(),
        ),
        (
            GitError::BranchNameEnd,
            "ブランチ名を . や .lock で終わらせることはできません".into(),
        ),
        (
            GitError::BranchNameDotComponent,
            "ブランチ名の各要素を . で始めることはできません".into(),
        ),
        (
            GitError::BranchMissing("nope".into()),
            "ブランチ 'nope' が見つかりません".into(),
        ),
        (
            GitError::BranchExists("main".into()),
            "ブランチ 'main' はすでに存在します".into(),
        ),
        (
            GitError::StartPointMissing("nope".into()),
            "基点 'nope' が見つかりません".into(),
        ),
        (GitError::MergeFailed, "マージに失敗しました".into()),
        (
            GitError::NothingToAbort,
            "中止できる操作が進行中ではありません".into(),
        ),
        // コミットの詳細（`show_commit`。#2365 の 2 本目の続き）
        (
            GitError::CommitUnparsable("HEAD..HEAD".into()),
            "コミット HEAD..HEAD の情報を解析できない".into(),
        ),
    ]
}

#[test]
fn gitの書き込み系の断りは全バリアントが日英を持ち日本語は2365より前の固定文とバイト一致() {
    let table = git_error_table();
    covers_every(
        &table.iter().map(|(e, _)| e.clone()).collect::<Vec<_>>(),
        git_error_index,
        GIT_ERROR_VARIANTS,
        "GitError",
    );
    let mut failures = Vec::new();
    for (e, old) in &table {
        let debug = format!("{e:?}");
        let at = |lang| where_written(GIT_SRC, GIT_PATH, "impl GitError {", &debug, lang);
        let (ja, en) = (e.text_in(Lang::Ja), e.text_in(Lang::En));
        if let GitError::Failed(stderr) = e {
            // git の stderr は tako の文ではない: 日英とも手を加えずにそのまま
            if ja != *stderr || en != *stderr {
                failures.push(format!(
                    "{}: {debug}: git の stderr に手を加えている\n  ja: {ja}\n  en: {en}",
                    at(Lang::En)
                ));
            }
        } else {
            check_setup_row(&mut failures, &debug, &at, old, &ja, &en);
        }
        if e.clone().into_ja() != ja {
            failures.push(format!("{debug}: into_ja が text_in(Ja) と違う"));
        }
    }
    report_all(failures);
}

/// git の書き込み系の型の口の本体（断りの文は `GitError` にだけ置く）
const GIT_TYPED_HEADS: [&str; 16] = [
    "fn run_git_typed(",
    "fn run_git_raw_typed(",
    "pub fn validate_branch_name_typed(",
    "pub fn stage_typed(",
    "pub fn unstage_typed(",
    "pub fn commit_typed(",
    "pub fn pull_typed(",
    "pub fn push_typed(",
    "fn resolve_checkout_target(",
    "pub fn checkout_preview_typed(",
    "pub fn checkout_typed(",
    "pub fn create_branch_typed(",
    "pub fn merge_preview_typed(",
    "pub fn merge_typed(",
    "pub fn abort_operation_typed(",
    "pub fn show_commit_typed(",
];

/// 型の口の本体が呼んではいけない口（`String` を返す日本語の口・型を日本語の文へ戻す `into_ja` /
/// `Lang::Ja`）。呼んで断りに載せると、中身だけ日本語のまま型の口を通り抜ける
const JA_GIT_INNER_CALLS: [&str; 5] = [
    "run_git(",
    "run_git_raw(",
    "validate_branch_name(",
    "into_ja",
    "Lang::Ja",
];

/// 型の口の本体で、日本語の口を呼んで断りに載せている行（断りを捨てる文 = 下見の材料は見ない）
fn ja_git_inner_calls(lines: &[(usize, &str)]) -> Vec<(usize, &'static str, String)> {
    let mut out = Vec::new();
    for (i, (line, code)) in lines.iter().enumerate() {
        if code.trim_start().starts_with("//") {
            continue;
        }
        if let Some(call) = JA_GIT_INNER_CALLS.iter().find(|c| code.contains(*c)) {
            if !statement_discards_error(lines, i) {
                out.push((*line, *call, code.trim().to_string()));
            }
        }
    }
    out
}

#[test]
fn gitの型の口の断りに日本語の固定文が無く日本語の口を呼ばない() {
    let mut failures = Vec::new();
    for head in GIT_TYPED_HEADS {
        let Some(lines) = front_scope_lines(GIT_SRC, Some(head)) else {
            failures.push(format!(
                "{GIT_PATH}: 走査の範囲 `{head}` が見つからない（改名で番犬が空振りする。GIT_TYPED_HEADS を直す）"
            ));
            continue;
        };
        for (line, text) in refusal_japanese(&lines) {
            failures.push(format!(
                "{GIT_PATH}:{line}: git の型の口の断りに日本語の固定文がある = 英語表示にもそのまま出る \
                 （GitError へバリアントを足し、日英の対を text_in に書く）: {text}"
            ));
        }
        for (line, call, code) in ja_git_inner_calls(&lines) {
            failures.push(format!(
                "{GIT_PATH}:{line}: git の型の口が日本語の口 `{call}` を呼んでいる = 英語表示でも中身だけ \
                 日本語で混ざる（`*_typed` を呼ぶ）: {code}"
            ));
        }
    }
    report_all(failures);
}

/// dispatch が呼んではいけない git の日本語の口（型の口 `*_typed` の外側）
const JA_GIT_CALLS: [&str; 13] = [
    "git::commit(",
    "git::pull(",
    "git::push(",
    "git::stage(",
    "git::unstage(",
    "git::create_branch(",
    "git::abort_operation(",
    "git::checkout_preview(",
    "git::checkout(",
    "git::merge_preview(",
    "git::merge(",
    "git::validate_branch_name(",
    "git::show_commit(",
];

/// dispatch の git の書き込み系（`git_write_reply` と、そこから呼ぶ切替・マージの下見と実行）と
/// コミットの詳細（`run_git_show`）
const GIT_DISPATCH_HEADS: [&str; 4] = [
    "fn git_write_reply(",
    "fn run_git_checkout(",
    "fn run_git_merge(",
    "fn run_git_show(",
];

fn ja_git_calls(lines: &[(usize, &str)]) -> Vec<(usize, &'static str, String)> {
    let mut out = Vec::new();
    for (i, (line, code)) in lines.iter().enumerate() {
        if code.trim_start().starts_with("//") {
            continue;
        }
        if let Some(call) = JA_GIT_CALLS.iter().find(|c| code.contains(*c)) {
            if !statement_discards_error(lines, i) {
                out.push((*line, *call, code.trim().to_string()));
            }
        }
    }
    out
}

#[test]
fn dispatch_はgitの断りを日本語の口から載せない() {
    let mut failures = Vec::new();
    for head in GIT_DISPATCH_HEADS {
        let Some(lines) = front_scope_lines(DISPATCH_SRC, Some(head)) else {
            failures.push(format!(
                "{DISPATCH_PATH}: 走査の範囲 `{head}` が見つからない（改名で番犬が空振りする。GIT_DISPATCH_HEADS を直す）"
            ));
            continue;
        };
        for (line, call, code) in ja_git_calls(&lines) {
            failures.push(format!(
                "{DISPATCH_PATH}:{line}: dispatch が git の日本語の口 `{call}…)` の断りを載せている = 英語表示でも \
                 中身だけ日本語で混ざる（`*_typed` を呼んで op_err で載せる）: {code}"
            ));
        }
    }
    report_all(failures);
}

/// dispatch の本体で `op_err(` に日本語の固定文を渡している行（`op_err` は中身をそのまま文にするので、
/// 日本語の固定文は英語表示にもそのまま出る）
fn op_err_japanese(lines: &[(usize, &str)]) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    for (line, code) in lines {
        let Some(at) = code.find("op_err(") else {
            continue;
        };
        if let Some(c) = line_literals(&code[at..])
            .iter()
            .find_map(|lit| has_japanese(lit))
        {
            out.push((*line, format!("（{c}）{}", code.trim())));
        }
    }
    out
}

#[test]
fn dispatch_は_op_err_に日本語の固定文を渡さない() {
    let mut failures = Vec::new();
    for (line, text) in op_err_japanese(&dispatch_code_lines()) {
        failures.push(format!(
            "{DISPATCH_PATH}:{line}: `op_err` に日本語の固定文を渡している = 英語表示にもそのまま出る \
             （Reason へバリアントを足すか、日英済みの断り（DispatchError / Reason / tako-core の型）を使う）: {text}"
        ));
    }
    report_all(failures);
}

/// Web ビューの口（`webview.rs` と GUI の `impl WebViewHost`）は断りを日本語へ戻さない（stderr の診断は
/// 口の外 = 描画の側で日本語を引く）
#[test]
fn web_ビューの口は断りを日本語へ戻さない() {
    let mut failures = Vec::new();
    let webview = read_repo_file("crates/tako-app/src/webview.rs");
    let main = read_repo_file("crates/tako-app/src/main.rs");
    let scopes: [(&str, &str, &str); 8] = [
        (
            "crates/tako-app/src/webview.rs",
            &webview,
            "    pub fn queued(",
        ),
        (
            "crates/tako-app/src/webview.rs",
            &webview,
            "    fn not_ready_error(",
        ),
        (
            "crates/tako-app/src/webview.rs",
            &webview,
            "    pub fn navigate(",
        ),
        (
            "crates/tako-app/src/webview.rs",
            &webview,
            "    fn navigate_pending(",
        ),
        (
            "crates/tako-app/src/webview.rs",
            &webview,
            "    pub fn eval(",
        ),
        (
            "crates/tako-app/src/webview.rs",
            &webview,
            "    pub fn retry(",
        ),
        (
            "crates/tako-app/src/webview.rs",
            &webview,
            "pub fn validate_url(",
        ),
        (
            "crates/tako-app/src/main.rs",
            &main,
            "impl WebViewHost for TakoApp {",
        ),
    ];
    for (path, src, head) in scopes {
        let Some(lines) = item_lines(src, head) else {
            failures.push(format!(
                "{path}: 走査の範囲 `{head}` が見つからない（改名で番犬が空振りする）"
            ));
            continue;
        };
        for (line, code) in lines {
            if code.trim_start().starts_with("//") {
                continue;
            }
            if code.contains("Lang::Ja") || code.contains("into_ja") {
                failures.push(format!(
                    "{path}:{line}: Web ビューの口が断りを日本語へ戻している = CLI / MCP の英語表示でも \
                     日本語で返る（HostRefusal をそのまま `?` で載せる）: {}",
                    code.trim()
                ));
            }
        }
    }
    report_all(failures);
}

/// 番犬自身の検査: 範囲が引け、植えた日本語・日本語の口の呼び足し・`op_err` の固定文を名指し、
/// 断りを捨てる文（下見の材料）・コメント・定義の行は見逃す
#[test]
fn op_err_の中身の番犬の境界() {
    for head in GIT_TYPED_HEADS {
        assert!(
            front_scope_lines(GIT_SRC, Some(head)).is_some(),
            "{head} の範囲を引けない"
        );
    }
    for head in GIT_DISPATCH_HEADS {
        let lines = front_scope_lines(DISPATCH_SRC, Some(head)).expect("dispatch の git の口");
        assert!(
            lines.iter().any(|(_, c)| c.contains("_typed(")),
            "{head} が型の口を呼んでいない（範囲が空振りしている）"
        );
    }
    let src = r#"pub fn commit_typed(repo: &Path, message: &str) -> Result<String, GitError> {
    // run_git(repo) はコメント
    let changed = run_git(repo, &["diff"]).unwrap_or_default();
    if message.is_empty() {
        return Err(GitError::Failed("コミットメッセージが空です".into()));
    }
    let a = run_git(repo, &["commit"])?;
    let b = validate_branch_name(message).map_err(|e| GitError::Failed(e))?;
    run_git_typed(repo, &["commit"]).map_err(GitError::into_ja)
}
"#;
    let lines = front_scope_lines(src, Some("pub fn commit_typed(")).expect("頭を引ける");
    let found: Vec<usize> = refusal_japanese(&lines)
        .into_iter()
        .map(|(l, _)| l)
        .collect();
    assert_eq!(found, vec![5], "型の中へ書き戻した日本語を名指す");
    let found: Vec<usize> = ja_git_inner_calls(&lines)
        .into_iter()
        .map(|(l, _, _)| l)
        .collect();
    assert_eq!(
        found,
        vec![7, 8, 9],
        "日本語の口の 3 か所だけを名指す（下見の材料は見逃す）"
    );

    let src = r#"fn run_git_checkout(repo: &Path) -> Result<Value, DispatchError> {
    let p = tako_core::git::checkout_preview_typed(repo, branch).map_err(op_err)?;
    let out = tako_core::git::checkout(repo, branch).map_err(op_err)?;
    let ok = tako_core::git::validate_branch_name(branch).is_ok();
    let t = ws.get_tab(tid).ok_or_else(|| op_err("タブが見つかりません"))?;
    let u = ws.get_tab(tid).ok_or(DispatchError::TabNotFound(raw))?;
    Err(op_err(e))
}
"#;
    let lines: Vec<(usize, &str)> = src.lines().enumerate().map(|(i, l)| (i + 1, l)).collect();
    let found: Vec<usize> = ja_git_calls(&lines)
        .into_iter()
        .map(|(l, _, _)| l)
        .collect();
    assert_eq!(found, vec![3], "日本語の口の呼び出しだけを名指す");
    let found: Vec<usize> = op_err_japanese(&lines)
        .into_iter()
        .map(|(l, _)| l)
        .collect();
    assert_eq!(found, vec![5], "op_err の日本語の固定文だけを名指す");
}

/// 生成前の断り（#724）は #2365 より前から `ui_text::webdock::not_ready` で日英だった。`HostRefusal` へ
/// 移しても英語も 1 バイトも変えない
#[test]
fn web_ビューの生成前の断りは移す前の英語ともバイト一致() {
    let r = HostRefusal::WebViewNotReady {
        id: 3,
        state: "creating".into(),
    };
    assert_eq!(
        r.text_in(Lang::En),
        "Web view 3 is not open yet (state = creating). Wait until its state in web list is ready; \
         reopen a held or failed one with navigate"
    );
}

// ---- #2365 の続き: orchestrator の非同期 run・手順書（`Reason`）と、設定値の範囲・paste-guard の
// 許可リストと規則（tako-core の `RangeRefusal` / `PolicyRefusal`） ----
//
// 委任台帳・引き継ぎファイルの書き込み・supervisor・後任 master の起動コマンドは `ConfigError` の表と
// その走査（上の orchestrator の設定の節）へ足した。ここでは
// (1) tako-core の 2 型の全バリアントが日英を持ち日本語は #2365 より前の固定文とバイト一致、
// (2) 検証の口と非同期 run・手順書の口の本体に日本語の固定文を書き足していないこと（`file:line`）を見る。
// これらの口は `String` を返すまま文を表示言語で引く（`TaskRefusal` と同じ作法 = 呼び手が dispatch と、
// 表示言語を設定から読んでから呼ぶ CLI の手元の処理だけ）

use tako_core::paste_guard::PolicyRefusal;
use tako_core::setting_range::RangeRefusal;

const WAIT_SRC: &str = include_str!("../src/orchestrator/wait.rs");
const WAIT_PATH: &str = "crates/tako-control/src/orchestrator/wait.rs";
const GUIDE_SRC: &str = include_str!("../src/orchestrator/guide.rs");
const GUIDE_PATH: &str = "crates/tako-control/src/orchestrator/guide.rs";
const SETTING_RANGE_SRC: &str = include_str!("../../tako-core/src/setting_range.rs");
const SETTING_RANGE_PATH: &str = "crates/tako-core/src/setting_range.rs";
const PREVIEW_CACHE_SRC: &str = include_str!("../../tako-core/src/preview_cache.rs");
const PREVIEW_CACHE_PATH: &str = "crates/tako-core/src/preview_cache.rs";
const SCROLLBACK_SRC: &str = include_str!("../../tako-core/src/scrollback.rs");
const SCROLLBACK_PATH: &str = "crates/tako-core/src/scrollback.rs";
const REDRAW_LIMIT_SRC: &str = include_str!("../../tako-core/src/redraw_limit.rs");
const REDRAW_LIMIT_PATH: &str = "crates/tako-core/src/redraw_limit.rs";
const PASTE_GUARD_SRC: &str = include_str!("../../tako-core/src/paste_guard.rs");
const PASTE_GUARD_PATH: &str = "crates/tako-core/src/paste_guard.rs";

/// `RangeRefusal` の通し番号（網羅 match = バリアントを足すとここがコンパイルで落ちる）
fn range_refusal_index(r: &RangeRefusal) -> usize {
    match r {
        RangeRefusal::PreviewCacheMb => 0,
        RangeRefusal::ScrollbackLines => 1,
        RangeRefusal::UnfocusedFps => 2,
    }
}
const RANGE_REFUSALS: usize = 3;

/// 見本と #2365 より前の固定文（`preview_cache_bytes` / `validate_lines` / `validate_fps` が書いていた文）
const RANGE_REFUSAL_TABLE: [(RangeRefusal, &str); RANGE_REFUSALS] = [
    (
        RangeRefusal::PreviewCacheMb,
        "max_mb は 256〜8192 の範囲で指定する",
    ),
    (
        RangeRefusal::ScrollbackLines,
        "lines は 100〜100000 の範囲で指定する（既定 10000）",
    ),
    (
        RangeRefusal::UnfocusedFps,
        "unfocused_fps は 1〜60 の範囲で指定する（既定 30。フォーカス中のペインは常に 60）",
    ),
];

/// `PolicyRefusal` の通し番号（網羅 match）
fn policy_refusal_index(r: &PolicyRefusal) -> usize {
    match r {
        PolicyRefusal::AllowListFull { .. } => 0,
        PolicyRefusal::UnallowIdForm(_) => 1,
        PolicyRefusal::UnallowNoMatch(_) => 2,
        PolicyRefusal::UnallowAmbiguous { .. } => 3,
        PolicyRefusal::UnknownRule(_) => 4,
    }
}
const POLICY_REFUSALS: usize = 5;

/// 見本と #2365 より前の固定文（`Policy::allow_text` / `unallow` / `set_rule` が書いていた文）
fn policy_refusal_table() -> Vec<(PolicyRefusal, String)> {
    let rules: Vec<&str> = tako_core::paste_guard::Rule::ALL
        .iter()
        .map(|r| r.as_str())
        .collect();
    vec![
        (
            PolicyRefusal::AllowListFull {
                now: 199,
                adding: 2,
            },
            "許可リストは 200 件まで（今 199 件・足す 2 件）".to_string(),
        ),
        (
            PolicyRefusal::UnallowIdForm("xy".into()),
            "外す行は ID（16 進 4 文字以上）か all で指定する（指定: xy）".to_string(),
        ),
        (
            PolicyRefusal::UnallowNoMatch("abcd".into()),
            "許可リストに ID abcd の行が無い".to_string(),
        ),
        (
            PolicyRefusal::UnallowAmbiguous {
                id: "abcd".into(),
                hits: 2,
            },
            "ID abcd に 2 行が当たる（もっと長く指定する）".to_string(),
        ),
        (
            PolicyRefusal::UnknownRule("bogus".into()),
            format!("規則 bogus は無い（{}）", rules.join(" / ")),
        ),
    ]
}

#[test]
fn 設定値の範囲とpaste_guardの断りは全バリアントが日英を持ち日本語は2365より前とバイト一致() {
    let ranges: Vec<RangeRefusal> = RANGE_REFUSAL_TABLE.iter().map(|(r, _)| *r).collect();
    covers_all(&ranges, range_refusal_index, RANGE_REFUSALS);
    for (r, old) in RANGE_REFUSAL_TABLE {
        let debug = format!("{r:?}");
        let at = |lang| {
            where_written(
                SETTING_RANGE_SRC,
                SETTING_RANGE_PATH,
                "impl RangeRefusal {",
                &debug,
                lang,
            )
        };
        assert_eq!(r.text_in(Lang::Ja), old, "{debug}（{}）", at(Lang::Ja));
        bilingual_named(at, &debug, &r.text_in(Lang::Ja), &r.text_in(Lang::En));
    }
    let table = policy_refusal_table();
    let policies: Vec<PolicyRefusal> = table.iter().map(|(r, _)| r.clone()).collect();
    covers_all(&policies, policy_refusal_index, POLICY_REFUSALS);
    for (r, old) in &table {
        let debug = format!("{r:?}");
        let at = |lang| {
            where_written(
                PASTE_GUARD_SRC,
                PASTE_GUARD_PATH,
                "impl PolicyRefusal {",
                &debug,
                lang,
            )
        };
        assert_eq!(&r.text_in(Lang::Ja), old, "{debug}（{}）", at(Lang::Ja));
        bilingual_named(at, &debug, &r.text_in(Lang::Ja), &r.text_in(Lang::En));
        // 「見つからない」の読み（リモートの 404 寄せ）には日英とも当たらない（日本語が「無い」で言うため）
        for lang in [Lang::Ja, Lang::En] {
            assert!(!E::says_not_found(&r.text_in(lang)), "{debug} / {lang:?}");
        }
    }
}

/// 検証の口と非同期 run・手順書の口（日本語の固定文を書かない範囲）。`internal` は走査から外す呼び出し
/// （手順書の `warnings` = 読めないプロファイルを既定で組んだことの注記は断りではない）
const RUN_VALUE_SCOPES: &[(&str, &str, &str, &[&str])] = &[
    (
        WAIT_PATH,
        WAIT_SRC,
        "pub fn run_status(",
        &["unreachable!(", ".expect("],
    ),
    (
        WAIT_PATH,
        WAIT_SRC,
        "pub fn run_result(",
        &["unreachable!(", ".expect("],
    ),
    (
        GUIDE_PATH,
        GUIDE_SRC,
        "pub fn json(",
        &["unreachable!(", ".expect(", "unreadable.map("],
    ),
    (
        PREVIEW_CACHE_PATH,
        PREVIEW_CACHE_SRC,
        "pub fn preview_cache_bytes(",
        &["unreachable!(", ".expect("],
    ),
    (
        SCROLLBACK_PATH,
        SCROLLBACK_SRC,
        "pub fn validate_lines(",
        &["unreachable!(", ".expect("],
    ),
    (
        REDRAW_LIMIT_PATH,
        REDRAW_LIMIT_SRC,
        "pub fn validate_fps(",
        &["unreachable!(", ".expect("],
    ),
    (
        PASTE_GUARD_PATH,
        PASTE_GUARD_SRC,
        "    pub fn allow_text(",
        &["unreachable!(", ".expect("],
    ),
    (
        PASTE_GUARD_PATH,
        PASTE_GUARD_SRC,
        "    pub fn unallow(",
        &["unreachable!(", ".expect("],
    ),
    (
        PASTE_GUARD_PATH,
        PASTE_GUARD_SRC,
        "    pub fn set_rule(",
        &["unreachable!(", ".expect("],
    ),
    // dispatch の非同期 run の開始の断り（受け口を通らずに届いたとき）
    (
        DISPATCH_PATH,
        DISPATCH_SRC,
        "        Request::OrchestratorRunStart { .. } =>",
        &["unreachable!(", ".expect("],
    ),
];

/// 範囲の行。dispatch の `match` の腕（`=>` で始まる 1 行）はその行だけ
fn run_value_lines<'a>(src: &'a str, head: &str) -> Option<Vec<(usize, &'a str)>> {
    if head.trim_end().ends_with("=>") {
        let at = src.lines().position(|l| l.contains(head))?;
        // 腕の式が終わる行（`,` で終わる）まで
        let lines: Vec<(usize, &str)> = src
            .lines()
            .enumerate()
            .skip(at)
            .map(|(i, l)| (i + 1, l))
            .collect();
        let end = lines
            .iter()
            .position(|(_, l)| l.trim_end().ends_with(','))
            .map_or(lines.len(), |i| i + 1);
        return Some(lines[..end].to_vec());
    }
    front_scope_lines(src, Some(head))
}

#[test]
fn 非同期runと手順書と設定値の検証の口に日本語の固定文が無い() {
    let mut failures = Vec::new();
    for (path, src, head, internal) in RUN_VALUE_SCOPES {
        let Some(lines) = run_value_lines(src, head) else {
            failures.push(format!(
                "{path}: 走査の範囲 `{}` が見つからない（改名で番犬が空振りする。RUN_VALUE_SCOPES を直す）",
                head.trim()
            ));
            continue;
        };
        for (line, text) in japanese_outside(&lines, internal) {
            failures.push(format!(
                "{path}:{line}: 断りに日本語の固定文がある = 英語表示にもそのまま出る \
                 （Reason / tako-core の RangeRefusal・PolicyRefusal へバリアントを足し、日英の対を \
                 text_in に書く）: {text}"
            ));
        }
    }
    report_all(failures);
}

/// 番犬自身の検査: 手順書の `warnings`（`unreadable.map(` の中）は見逃し、断りへ書き戻した日本語と、
/// dispatch の腕の固定文だけを名指す
#[test]
fn 非同期runと手順書の番犬の境界() {
    let src = r#"pub fn json(topic: Option<&str>) -> Result<Value, String> {
    let warning = unreadable.map(|why| {
        format!(
            "{why}。手順書の値は組み込み既定で組み立てた"
        )
    });
    let g = find(t).ok_or_else(|| format!("未知の topic: {t}"))?;
    Ok(json!({}))
}
fn dispatch() {
    match request {
        Request::OrchestratorRunStart { .. } => Err(DispatchError::Operation(
            "dispatch では実行できない".into(),
        )),
        Request::Other => Ok(()),
    }
}
"#;
    let lines = run_value_lines(src, "pub fn json(").expect("頭を引ける");
    let found: Vec<usize> =
        japanese_outside(&lines, &["unreachable!(", ".expect(", "unreadable.map("])
            .into_iter()
            .map(|(l, _)| l)
            .collect();
    assert_eq!(found, vec![7], "断りの 1 か所だけを名指し、注記は見逃す");
    let lines = run_value_lines(src, "        Request::OrchestratorRunStart { .. } =>")
        .expect("腕を引ける");
    let found: Vec<usize> = japanese_outside(&lines, &["unreachable!(", ".expect("])
        .into_iter()
        .map(|(l, _)| l)
        .collect();
    assert_eq!(found, vec![13], "腕の固定文だけを名指し、隣の腕は見ない");
}

/// CLI の `tako orchestrator ledger`（手元の処理）も台帳の断りを型の口から表示言語で組む
/// （出口の枠 `error:` と同じ言語。日本語の口を呼ぶと英語表示でも中身だけ日本語で出る）
#[test]
fn cli_の台帳の手元の処理は日本語の口を呼ばない() {
    let Some(lines) = front_scope_lines(CLI_MAIN_SRC, Some("fn ledger_cli(")) else {
        panic!(
            "{CLI_MAIN_PATH}: 走査の範囲 `fn ledger_cli(` が見つからない（改名で番犬が空振りする）"
        );
    };
    let mut failures = Vec::new();
    for (line, call, code) in ja_config_calls(&lines) {
        failures.push(format!(
            "{CLI_MAIN_PATH}:{line}: CLI の台帳の手元の処理が日本語の口 `{call}…)` の断りを返している \
             = 英語表示でも中身だけ日本語で出る（`*_typed` を呼んで表示言語で文字列にする）: {code}"
        ));
    }
    if !lines.iter().any(|(_, l)| l.contains("init_local_lang()")) {
        failures.push(format!(
            "{CLI_MAIN_PATH}: `fn ledger_cli(` が表示言語を設定から決めていない（init_local_lang() を呼ぶ）"
        ));
    }
    report_all(failures);
}

// ---- #2365 の続き: 対応マトリクス・設定の移行・使用量の内訳・起動時ロードの予算（`Reason` の表）と、
// remote 系（会話の末尾・端末の登録・daemon の admin API・スクロールバック・リモートのセットアップ =
// `RemoteRefusal`） ----

use tako_control::platform::local_endpoint::PeerReject;
use tako_control::remote_auth::DeviceRole;
use tako_control::remote_files::Denial;
use tako_control::remote_refusal::{
    AppVia, DaemonMessage, PidlessRefusal, ScrollbackCause, ServeRefusal, ShutdownReject,
};
use tako_control::remote_starting::StartingMarker;
use tako_control::tailscale::MissingItem;
use tako_control::RemoteRefusal;

const REMOTE_REFUSAL_SRC: &str = include_str!("../src/remote_refusal.rs");
const REMOTE_REFUSAL_PATH: &str = "crates/tako-control/src/remote_refusal.rs";
const AGENT_SUPPORT_SRC: &str = include_str!("../src/agent_support.rs");
const AGENT_SUPPORT_PATH: &str = "crates/tako-control/src/agent_support.rs";
const PLATFORM_MOD_SRC: &str = include_str!("../src/platform/mod.rs");
const PLATFORM_MOD_PATH: &str = "crates/tako-control/src/platform/mod.rs";
const MIGRATIONS_SRC: &str = include_str!("../src/migrations.rs");
const MIGRATIONS_PATH: &str = "crates/tako-control/src/migrations.rs";
const USAGE_SRC: &str = include_str!("../src/usage.rs");
const USAGE_PATH: &str = "crates/tako-control/src/usage.rs";
const CONTEXT_BUDGET_SRC: &str = include_str!("../src/context_budget.rs");
const CONTEXT_BUDGET_PATH: &str = "crates/tako-control/src/context_budget.rs";
const TRANSCRIPT_SRC: &str = include_str!("../src/transcript.rs");
const TRANSCRIPT_PATH: &str = "crates/tako-control/src/transcript.rs";
const REMOTE_AUTH_SRC: &str = include_str!("../src/remote_auth.rs");
const REMOTE_AUTH_PATH: &str = "crates/tako-control/src/remote_auth.rs";
const TAILSCALE_SRC: &str = include_str!("../src/tailscale.rs");
const TAILSCALE_PATH: &str = "crates/tako-control/src/tailscale.rs";
const REMOTE_SETUP_SRC: &str = include_str!("../src/remote_setup.rs");
const REMOTE_SETUP_PATH: &str = "crates/tako-control/src/remote_setup.rs";

/// `RemoteRefusal` の通し番号（網羅 match = バリアントを足すとここがコンパイルで落ちる）
fn remote_refusal_index(r: &RemoteRefusal) -> usize {
    match r {
        RemoteRefusal::SessionIdInvalid => 0,
        RemoteRefusal::TranscriptNotFound(_) => 1,
        RemoteRefusal::TranscriptOpen(_) => 2,
        RemoteRefusal::DevicesRead(_) => 3,
        RemoteRefusal::DevicesParse { .. } => 4,
        RemoteRefusal::DevicesBuild(_) => 5,
        RemoteRefusal::DevicesWrite(_) => 6,
        RemoteRefusal::DeviceNotRegistered(_) => 7,
        RemoteRefusal::RoleInvalid(_) => 8,
        RemoteRefusal::UpgradeRequiresGui => 9,
        RemoteRefusal::DaemonNotRunning => 10,
        RemoteRefusal::DaemonEndpointUnknown => 11,
        RemoteRefusal::AdminTokenRead(_) => 12,
        RemoteRefusal::DaemonUnreachable { .. } => 13,
        RemoteRefusal::DaemonResponseNoHeader => 14,
        RemoteRefusal::DaemonResponseNoStatus => 15,
        RemoteRefusal::DaemonResponseParse(_) => 16,
        RemoteRefusal::DaemonError { .. } => 17,
        RemoteRefusal::ScrollbackTargetEmpty => 18,
        RemoteRefusal::ScrollbackTargetNoSession(_) => 19,
        RemoteRefusal::ScrollbackUnreadable { .. } => 20,
        RemoteRefusal::ScrollbackPaneUnresolved(_) => 21,
        RemoteRefusal::ScrollbackLegacy(_) => 22,
        RemoteRefusal::SetupAnswersInvalid(_) => 23,
        RemoteRefusal::SetupAnswersJsonInvalid(_) => 24,
        RemoteRefusal::TailscaleVariantInvalid(_) => 25,
        RemoteRefusal::TailscaleVariantUnresolved(_) => 26,
        RemoteRefusal::VariantStateDirUnresolved => 27,
        RemoteRefusal::VariantStateDirCreate(_) => 28,
        RemoteRefusal::VariantSave(_) => 29,
        RemoteRefusal::MagicDnsMissing => 30,
        RemoteRefusal::DaemonStarting { .. } => 31,
        RemoteRefusal::DaemonStartingStop { .. } => 32,
        RemoteRefusal::IsolatedServe => 33,
        RemoteRefusal::IsolatedInstall => 34,
        RemoteRefusal::AdminTokenRequired => 35,
        RemoteRefusal::DeviceIdRequired => 36,
        RemoteRefusal::AdminEndpointNotFound => 37,
        RemoteRefusal::ApiEndpointNotFound => 38,
        RemoteRefusal::PaneIdInvalid => 39,
        RemoteRefusal::SessionIdMalformed => 40,
        RemoteRefusal::TabIdInvalid => 41,
        RemoteRefusal::SshPaneIdNotNumeric => 42,
        RemoteRefusal::RespondPaneIdNotNumeric => 43,
        RemoteRefusal::ChoiceRequired => 44,
        RemoteRefusal::ResizeSizeRequired => 45,
        RemoteRefusal::Internal => 46,
        RemoteRefusal::AppNotRunning(_) => 47,
        RemoteRefusal::TabNotFound(_) => 48,
        RemoteRefusal::PaneNotFound(_) => 49,
        RemoteRefusal::InputSecretSuspected => 50,
        RemoteRefusal::BodyUnreadable => 51,
        RemoteRefusal::BodyJsonInvalid(_) => 52,
        RemoteRefusal::OriginNotAllowed(_) => 53,
        RemoteRefusal::PeerUnverified(_) => 54,
        RemoteRefusal::ServeOnly => 55,
        RemoteRefusal::ForwardedForEmpty => 56,
        RemoteRefusal::ForwardedHostMissing => 57,
        RemoteRefusal::ForwardedHostMismatch(_) => 58,
        RemoteRefusal::PeerNotInTailnet(_) => 59,
        RemoteRefusal::WhoisFailed(_) => 60,
        RemoteRefusal::DeviceNotPaired => 61,
        RemoteRefusal::RoleTooLow { .. } => 62,
        RemoteRefusal::PairingRequestNotPending(_) => 63,
        RemoteRefusal::WsProtocolRequired => 64,
        RemoteRefusal::WsPaneQueryRequired => 65,
        RemoteRefusal::WsKeyMissing => 66,
        RemoteRefusal::UploadTooLarge(_) => 67,
        RemoteRefusal::UploadNotMultipart => 68,
        RemoteRefusal::UploadNoFile => 69,
        RemoteRefusal::UploadPaneRequired => 70,
        RemoteRefusal::UploadDataUnreadable => 71,
        RemoteRefusal::UploadFileNameInvalid => 72,
        RemoteRefusal::UploadPaneCwdUnknown => 73,
        RemoteRefusal::UploadDirCreate(_) => 74,
        RemoteRefusal::UploadDirSymlink => 75,
        RemoteRefusal::UploadTargetSymlink => 76,
        RemoteRefusal::UploadPathResolve(_) => 77,
        RemoteRefusal::UploadWrite(_) => 78,
        RemoteRefusal::UploadTraversal => 79,
        RemoteRefusal::TmuxSpawn(_) => 80,
        RemoteRefusal::TmuxDrainThread { .. } => 81,
        RemoteRefusal::TmuxTimeout { .. } => 82,
        RemoteRefusal::TmuxWait(_) => 83,
        RemoteRefusal::TmuxCaptureFailed(_) => 84,
        RemoteRefusal::MethodNotAllowed => 85,
        RemoteRefusal::RouteRoleTooLow { .. } => 86,
        RemoteRefusal::FileDenied(_) => 87,
        RemoteRefusal::FileConflict(_) => 88,
        RemoteRefusal::FileBusyEditing => 89,
        RemoteRefusal::FileNotText => 90,
        RemoteRefusal::FileReadOnly => 91,
        RemoteRefusal::FileEtagMissing => 92,
        RemoteRefusal::FileBodyUnreadable(_) => 93,
        RemoteRefusal::FileTooLarge(_) => 94,
        RemoteRefusal::FileAppRejected(_) => 95,
        RemoteRefusal::FileAppUnreachable(_) => 96,
        RemoteRefusal::FileRemotePending(_) => 97,
        RemoteRefusal::PreviewPaneUnavailable => 98,
        RemoteRefusal::FetchedFileLocationUnknown => 99,
        RemoteRefusal::ChangedBeforeSave => 100,
        RemoteRefusal::FileTextRequired => 101,
        RemoteRefusal::SshFolderRequired => 102,
        RemoteRefusal::ShortcutRejected(_) => 103,
        RemoteRefusal::ShortcutSave(_) => 104,
        RemoteRefusal::TasksUnavailable => 105,
        RemoteRefusal::TaskIdUnreadable => 106,
        RemoteRefusal::CardPaneRequired => 107,
        RemoteRefusal::CardIdUnreadable => 108,
        RemoteRefusal::CardIndexInvalid => 109,
        RemoteRefusal::SshHostRequired => 110,
        RemoteRefusal::SshHostInvalid => 111,
        RemoteRefusal::SshTargetInvalid => 112,
        RemoteRefusal::SshTargetNotString => 113,
        RemoteRefusal::SshPaneNotNumeric => 114,
        RemoteRefusal::SshPaneRequired => 115,
        RemoteRefusal::SshRemoteDirQuote => 116,
        RemoteRefusal::SshAppUnavailableNote => 117,
        RemoteRefusal::SshCapabilityUnknownNote => 118,
        RemoteRefusal::SshPollNote => 119,
        RemoteRefusal::ResourceJobIdUnreadable => 120,
        RemoteRefusal::ResourcePaneIdUnreadable => 121,
        RemoteRefusal::ResourcePriorityRequired => 122,
        RemoteRefusal::DaemonServeBinaryMismatch { .. } => 123,
        RemoteRefusal::DaemonAlreadyRunning => 124,
        RemoteRefusal::DaemonRenewStopFailed { .. } => 125,
        RemoteRefusal::DaemonLingersAfterStop => 126,
        RemoteRefusal::DaemonListenerBusy(_) => 127,
        RemoteRefusal::DaemonSpawnFailed(_) => 128,
        RemoteRefusal::DaemonStdoutUnavailable => 129,
        RemoteRefusal::DaemonReaderThread(_) => 130,
        RemoteRefusal::DaemonExitedWithMessage(_) => 131,
        RemoteRefusal::DaemonExitedSilently(_) => 132,
        RemoteRefusal::DaemonStartTimeout => 133,
        RemoteRefusal::StopNoPidFile => 134,
        RemoteRefusal::StopAlreadyExited => 135,
        RemoteRefusal::StopPidUnverified { .. } => 136,
        RemoteRefusal::StopStalePidUnverified { .. } => 137,
        RemoteRefusal::StopPidlessRefused(_) => 138,
        RemoteRefusal::StopListenerOutlived { .. } => 139,
        RemoteRefusal::StopTimeoutTryForce { .. } => 140,
        RemoteRefusal::StopStillRunning { .. } => 141,
        RemoteRefusal::StopTerminateFailed(_) => 142,
        RemoteRefusal::DaemonNoScreenCapture { .. } => 143,
        RemoteRefusal::UploadNamesExhausted => 144,
        RemoteRefusal::DaemonServeRefused(_) => 145,
        RemoteRefusal::UploadBodyIncomplete { .. } => 146,
        RemoteRefusal::UploadBodyStalled { .. } => 147,
        RemoteRefusal::UploadBodyUnreadable(_) => 148,
        RemoteRefusal::UploadMultipartUnterminated => 149,
        RemoteRefusal::StopIntentNotCleared { .. } => 150,
        RemoteRefusal::TransferEncodingNotAccepted => 151,
    }
}
const REMOTE_REFUSAL_VARIANTS: usize = 152;

/// `ShutdownReject` の通し番号（網羅 match = 足すとここがコンパイルで落ちる）
fn shutdown_reject_index(r: &ShutdownReject) -> usize {
    match r {
        ShutdownReject::TokenMissing => 0,
        ShutdownReject::TokenUnreadable(_) => 1,
        ShutdownReject::NoListenerRecord => 2,
        ShutdownReject::Unreachable { .. } => 3,
        ShutdownReject::NoHeaderBoundary => 4,
        ShutdownReject::NoStatusLine => 5,
        ShutdownReject::TokenMismatch => 6,
        ShutdownReject::NoShutdownRoute => 7,
        ShutdownReject::NotAccepted(_) => 8,
        ShutdownReject::BodyUnparsable(_) => 9,
        ShutdownReject::NoAcceptMark => 10,
        ShutdownReject::NoPid => 11,
        ShutdownReject::OtherDaemon { .. } => 12,
    }
}
const SHUTDOWN_REJECT_VARIANTS: usize = 13;

/// 停止の断りの見本の手順（unix の形。中身は呼び手が組んだ文をそのまま埋める）
const PS_4242: &str = "ps -p 4242 -o args=";
const LSOF_41234: &str = "lsof -nP -iTCP:41234 -sTCP:LISTEN";
const RM_PID: &str = "rm /tmp/state/tako-remote.pid";
const RM_PORT: &str = "rm /tmp/state/tako-remote.port";
/// 正規経路と stale 経路の中止の前置き（#2365 より前の `remote::pid_identity_refusal` の文）
const PID_4242_UNVERIFIED: &str = "PID 4242 が tako remote serve であることを確認できません\
     （PID 再利用または検証コマンド実行不能）。安全のため停止操作を中止しました。";

/// `AppVia` / `PeerReject` の通し番号（網羅 match = 足すとここがコンパイルで落ちる）
fn app_via_index(v: &AppVia) -> usize {
    match v {
        AppVia::Plain => 0,
        AppVia::Input => 1,
        AppVia::Respond => 2,
        AppVia::Close => 3,
        AppVia::TabNew => 4,
        AppVia::MasterLaunch => 5,
        AppVia::Tasks => 6,
        AppVia::Cards => 7,
        AppVia::SshHosts => 8,
        AppVia::SshOpen => 9,
        AppVia::Resources => 10,
    }
}
/// ファイル API の `Denial` / tako-core の `ShortcutError` の通し番号（`FileDenied` / `ShortcutRejected` が
/// 包む日英の対。網羅 match = 足すとここがコンパイルで落ちる）
fn denial_index(d: &Denial) -> usize {
    match d {
        Denial::UnknownRoot => 0,
        Denial::AbsolutePath => 1,
        Denial::Traversal => 2,
        Denial::EscapesRoot => 3,
        Denial::NotFound => 4,
        Denial::NotADirectory => 5,
        Denial::NotAFile => 6,
        Denial::TooLarge => 7,
        Denial::Unreadable => 8,
    }
}
fn shortcut_error_index(e: &ShortcutError) -> usize {
    match e {
        ShortcutError::NotAbsolute => 0,
        ShortcutError::NotFound => 1,
        ShortcutError::NotADirectory => 2,
        ShortcutError::TooMany => 3,
        ShortcutError::UnknownShortcut => 4,
        ShortcutError::Builtin => 5,
    }
}
fn peer_reject_index(r: &PeerReject) -> usize {
    match r {
        PeerReject::NoPeerAddr => 0,
        PeerReject::NotLoopback => 1,
        PeerReject::Unresolved => 2,
        PeerReject::OwnerUntrusted => 3,
        PeerReject::ImageUnknown => 4,
        PeerReject::NotTailscaleDaemon => 5,
    }
}

/// 起こしている途中の印の見本（#2613 の断りの表に使う）
fn starting_marker(via: &str, previous_pid: Option<u32>) -> StartingMarker {
    StartingMarker {
        at: 1000,
        pid: 4242,
        via: via.into(),
        previous_pid,
    }
}

/// `DaemonMessage` / `ScrollbackCause` の通し番号（網羅 match）
fn daemon_message_index(m: &DaemonMessage) -> usize {
    match m {
        DaemonMessage::Refusal(_) => 0,
        DaemonMessage::Text(_) => 1,
        DaemonMessage::Missing => 2,
    }
}
fn scrollback_cause_index(c: &ScrollbackCause) -> usize {
    match c {
        ScrollbackCause::NoCapture => 0,
        ScrollbackCause::Backend(_) => 1,
    }
}

const EACCES: &str = "Permission denied (os error 13)";
const TMUX_NO_SERVER: &str = "no server running on /private/tmp/tmux-501/tako-x";

/// 見本と #2365 より前の固定文（`transcript.rs` / `remote.rs` / `remote_auth.rs` / `remote_role.rs` /
/// `remote_setup.rs` / `tailscale.rs` / dispatch / CLI が書いていた文）。中身の文（OS・serde・tmux）は ASCII
fn remote_refusal_table() -> Vec<(RemoteRefusal, String)> {
    let note = tako_control::reach::no_detached_capture_note();
    let mut rows = vec![
        (
            RemoteRefusal::SessionIdInvalid,
            "session_id の形式が不正（英数とハイフンのみ）".into(),
        ),
        (
            RemoteRefusal::TranscriptNotFound("abc-1".into()),
            "session abc-1 の transcript が見つからない".into(),
        ),
        (
            RemoteRefusal::TranscriptOpen(EACCES.into()),
            format!("transcript を開けない: {EACCES}"),
        ),
        (
            RemoteRefusal::DevicesRead(EACCES.into()),
            format!("devices.json の読み取りに失敗: {EACCES}"),
        ),
        (
            RemoteRefusal::DevicesParse {
                path: "/tmp/s/devices.json".into(),
                reason: JsonReason::Located {
                    kind: JsonProblem::Eof,
                    line: 2,
                    column: 0,
                },
            },
            "devices.json の解釈に失敗（/tmp/s/devices.json）: JSON が途中で切れている（2 行 0 列）"
                .into(),
        ),
        (
            RemoteRefusal::DevicesBuild("key must be a string".into()),
            "devices.json の構築に失敗: key must be a string".into(),
        ),
        (
            RemoteRefusal::DevicesWrite(EACCES.into()),
            format!("devices.json の書き込みに失敗: {EACCES}"),
        ),
        (
            RemoteRefusal::DeviceNotRegistered("dev-1".into()),
            "登録されていないデバイス: dev-1".into(),
        ),
        (
            RemoteRefusal::RoleInvalid("boss".into()),
            "不正な role: boss（observe / interact / manage / admin）".into(),
        ),
        (
            RemoteRefusal::UpgradeRequiresGui,
            "権限を上げる操作は tako の画面（設定 → リモート、または承認ダイアログ）からのみ行えます。\
             CLI / MCP / スマホからは降格と削除だけができます"
                .into(),
        ),
        (
            RemoteRefusal::DaemonNotRunning,
            "リモートサーバーが起動していない".into(),
        ),
        (
            RemoteRefusal::DaemonEndpointUnknown,
            "リモートサーバーの待ち受け先を特定できない（state ファイルが無い）".into(),
        ),
        (
            RemoteRefusal::AdminTokenRead(EACCES.into()),
            format!("管理トークンの読み取りに失敗: {EACCES}"),
        ),
        (
            RemoteRefusal::DaemonUnreachable {
                endpoint: "127.0.0.1:50123".into(),
                error: "Connection refused (os error 61)".into(),
            },
            "daemon との通信に失敗 (127.0.0.1:50123): Connection refused (os error 61)".into(),
        ),
        (
            RemoteRefusal::DaemonResponseNoHeader,
            "daemon の応答が不正（ヘッダ境界なし）".into(),
        ),
        (
            RemoteRefusal::DaemonResponseNoStatus,
            "daemon の応答が不正（ステータス行なし）".into(),
        ),
        (
            RemoteRefusal::DaemonResponseParse("expected value at line 1 column 1".into()),
            "daemon の応答を解釈できない: expected value at line 1 column 1".into(),
        ),
        (
            RemoteRefusal::DaemonError {
                status: 404,
                message: DaemonMessage::Refusal(Box::new(RemoteRefusal::DeviceNotRegistered(
                    "dev-1".into(),
                ))),
            },
            "daemon がエラーを返した (404): 登録されていないデバイス: dev-1".into(),
        ),
        (
            RemoteRefusal::ScrollbackTargetEmpty,
            "ペイン ID / セッション名が空".into(),
        ),
        (
            RemoteRefusal::ScrollbackTargetNoSession(":0.1".into()),
            "対象指定 ':0.1' からセッション名を取り出せない".into(),
        ),
        (
            RemoteRefusal::ScrollbackUnreadable {
                session: "tako-x".into(),
                cause: ScrollbackCause::NoCapture,
            },
            format!("セッション tako-x の履歴を読めない: {note}"),
        ),
        (
            RemoteRefusal::ScrollbackPaneUnresolved(7),
            "ペイン 7 の器のセッションを解決できない（tako-app が起動していて、そのペインが器を持っているかを\
             確認する。セッション名を直接渡すこともできる）"
                .into(),
        ),
        (
            RemoteRefusal::ScrollbackLegacy("tmux capture-pane failed".into()),
            "tmux capture-pane failed".into(),
        ),
        (
            RemoteRefusal::SetupAnswersInvalid(
                "invalid type: string \"x\", expected a boolean".into(),
            ),
            "remote setup answers が不正: invalid type: string \"x\", expected a boolean".into(),
        ),
        (
            RemoteRefusal::SetupAnswersJsonInvalid("EOF while parsing a value".into()),
            "answers JSON が不正: EOF while parsing a value".into(),
        ),
        (
            RemoteRefusal::TailscaleVariantInvalid("bogus".into()),
            "Tailscale 系統の指定が不正です: bogus（auto | gui | standalone）。\
             standalone を選ぶには tailscaled の LocalAPI socket が必要です"
                .into(),
        ),
        (
            RemoteRefusal::TailscaleVariantUnresolved("bogus".into()),
            "Tailscale 系統を解決できない: bogus".into(),
        ),
        (
            RemoteRefusal::VariantStateDirUnresolved,
            "state ディレクトリを解決できない".into(),
        ),
        (
            RemoteRefusal::VariantStateDirCreate("File exists (os error 17)".into()),
            "state ディレクトリの作成に失敗: File exists (os error 17)".into(),
        ),
        (
            RemoteRefusal::VariantSave(EACCES.into()),
            format!("Tailscale 系統の保存に失敗: {EACCES}"),
        ),
        (
            RemoteRefusal::MagicDnsMissing,
            "MagicDNS 名を取得できません".into(),
        ),
        // #2613 で足した断り（#2365 より前の文は無いので、日本語の見本を固定する）
        (
            RemoteRefusal::DaemonStarting {
                marker: starting_marker("autostart", Some(77)),
                now: 1007,
            },
            "GUI 起動時の自動復帰がリモート daemon を新版へ入れ替えている途中です（旧版の PID 77・開始から 7 秒）。\
             2 本目の daemon を起こさないよう、この起動は行いませんでした。\
             終わるまで待ってから `tako remote status` を読み直してください"
                .into(),
        ),
        (
            RemoteRefusal::DaemonStartingStop {
                marker: starting_marker("cli", None),
                now: 1003,
            },
            "`tako remote start`がリモート daemon を起動している途中です（開始から 3 秒）。\
             いま止めても進行中の起動が daemon を起こし直すため、止めていません。\
             終わるまで待ってから `tako remote stop` で止めてください"
                .into(),
        ),
        // #2619 で足した断り（#2365 より前の文は無いので、日本語の見本を固定する）
        (
            RemoteRefusal::IsolatedServe,
            "隔離中（TAKO_ISOLATED）なので、tailscale の serve を張らずに止めました。\
             serve はこの機械の Tailscale のノード全体の設定で、隔離の外にある本番の公開や\
             利用者の serve 設定を書き換えるためです。serve を張らずに試すなら TAKO_REMOTE_TEST_MODE=1、\
             偽の tailscale で試すなら TAKO_TAILSCALE_BIN=<偽物のパス>、本物の serve まで確かめるなら \
             TAKO_REMOTE_ISOLATED_SERVE=1 を付けてください"
                .into(),
        ),
        // #2624 で足した断り（#2365 より前の文は無いので、日本語の見本を固定する）
        (
            RemoteRefusal::IsolatedInstall,
            "隔離中（TAKO_ISOLATED）なので、Tailscale を導入せずに止めました。導入はこの機械全体への\
             インストールで、隔離の外にあるためです（偽の TAKO_TAILSCALE_BIN では導入器は偽物になりません）。\
             導入まで確かめるなら TAKO_REMOTE_ISOLATED_SERVE=1 を付けてください"
                .into(),
        ),
        // ---- daemon の起動と停止（#2365 の続き。旧文は remote.rs の spawn_daemon / daemon_stop_impl /
        // stop_verified_daemon / stale_stop_refusal / pidless_stop_refusal ほかが書いていた文） ----
        (
            RemoteRefusal::DaemonServeBinaryMismatch {
                running: "/opt/old/tako".into(),
                expected: "/Applications/tako.app/Contents/MacOS/tako".into(),
            },
            "リモートサーバーは既に起動中ですが、稼働中の serve バイナリ\
             （/opt/old/tako）が現在の解決先（/Applications/tako.app/Contents/MacOS/tako）と異なります。\
             `tako remote stop` してから `tako remote start` で差し替えてください"
                .into(),
        ),
        (
            RemoteRefusal::DaemonAlreadyRunning,
            "リモートサーバーは既に起動中".into(),
        ),
        (
            RemoteRefusal::DaemonRenewStopFailed {
                pid: 4242,
                why: Box::new(RemoteRefusal::DaemonLingersAfterStop),
            },
            "旧版のまま動いているリモート daemon（PID 4242）を止められなかったため、\
             入れ替えていません: 停止後も daemon が残っています"
                .into(),
        ),
        (
            RemoteRefusal::DaemonLingersAfterStop,
            "停止後も daemon が残っています".into(),
        ),
        (
            RemoteRefusal::DaemonListenerBusy("127.0.0.1:41234".into()),
            "別の daemon が既にこの待ち受けで稼働中です: 127.0.0.1:41234".into(),
        ),
        (
            RemoteRefusal::DaemonSpawnFailed(EACCES.into()),
            format!("デーモンの起動に失敗: {EACCES}"),
        ),
        (
            RemoteRefusal::DaemonStdoutUnavailable,
            "デーモンの stdout を取得できない".into(),
        ),
        (
            RemoteRefusal::DaemonReaderThread("Resource temporarily unavailable (os error 35)".into()),
            "reader スレッドの起動に失敗: Resource temporarily unavailable (os error 35)".into(),
        ),
        (
            RemoteRefusal::DaemonExitedWithMessage("Tailscale is not running".into()),
            "Tailscale is not running".into(),
        ),
        (
            // 中身の文は `ServeRefusal` の表が見る。ここは包んでも同じ文になること
            RemoteRefusal::DaemonServeRefused(ServeRefusal::ServeForeign),
            "tailscale serve に tako 管理外の設定があります（パス分けハンドラ等）。\
             上書きを避けるため起動を中止しました。`tailscale serve status` で確認してください"
                .into(),
        ),
        (
            RemoteRefusal::DaemonExitedSilently("exit status: 1".into()),
            "デーモンが起動情報を返さず終了した（exit status: 1）".into(),
        ),
        (
            RemoteRefusal::DaemonStartTimeout,
            "デーモンからの起動情報を受信できなかった（30 秒タイムアウト）".into(),
        ),
        (
            // #2771 で足した断り（#2365 より前の固定文は無いので、足したときの日本語を固定する）
            RemoteRefusal::DaemonNoScreenCapture {
                container: "psmux",
                label: "none",
            },
            "リモートサーバーはペインの画面を tako の外から読むので、画面を読める器（psmux）が要ります\
             （いまの永続バックエンド: none）。入っていなければ `tako setup deps install` で入れてから、\
             もう一度 `tako remote start` を実行してください"
                .into(),
        ),
        (
            RemoteRefusal::StopNoPidFile,
            "リモートサーバーが起動していない（PID ファイルが無い）".into(),
        ),
        (
            RemoteRefusal::StopAlreadyExited,
            "リモートサーバーが起動していない（プロセスは既に終了）".into(),
        ),
        (
            RemoteRefusal::StopPidUnverified {
                pid: 4242,
                inspect: PS_4242.into(),
                manual: "kill 4242".into(),
                remove: RM_PID.into(),
            },
            format!(
                "{PID_4242_UNVERIFIED}\n\
                 PID ファイルに記録された PID です。state ファイルは残しました。\n\
                 \x20 この PID の正体を確認する: {PS_4242}\n\
                 \x20 tako remote serve なら止める: kill 4242\n\
                 \x20 tako の daemon でなければ記録を消す: {RM_PID}\n\
                 \x20 そのうえで起動し直す: tako remote start"
            ),
        ),
        (
            RemoteRefusal::StopStalePidUnverified {
                pid: 4242,
                reach: None,
                inspect: PS_4242.into(),
                remove: RM_PORT.into(),
            },
            format!(
                "{PID_4242_UNVERIFIED}\n\
                 記録された待ち受け（不明）が答えた PID です。state ファイルは残しました。\n\
                 \x20 この PID の正体を確認する: {PS_4242}\n\
                 \x20 tako の daemon でなければ記録を消す: {RM_PORT}\n\
                 \x20 そのうえで起動し直す: tako remote start"
            ),
        ),
        (
            RemoteRefusal::StopPidlessRefused(Box::new(PidlessRefusal {
                reach: "127.0.0.1:41234".into(),
                reason: ShutdownReject::TokenMissing,
                inspect: LSOF_41234.into(),
                stop: "kill <PID>".into(),
                remove: RM_PORT.into(),
            })),
            format!(
                "PID ファイルが無く、記録された待ち受け（127.0.0.1:41234）は応答していますが、\
                 停止要求が通りませんでした: 管理トークンも無い\n\
                 相手が tako の daemon か確かめられないので、何も止めていません。state ファイルは残しました。\n\
                 \x20 待ち受けている相手を確かめる: {LSOF_41234}\n\
                 \x20 tako の daemon なら止める: kill <PID>\n\
                 \x20 tako の daemon でなければ記録を消す: {RM_PORT}\n\
                 \x20 そのうえで起動し直す: tako remote start"
            ),
        ),
        (
            RemoteRefusal::StopListenerOutlived {
                pid: 4242,
                reach: "127.0.0.1:41234".into(),
                inspect: LSOF_41234.into(),
            },
            format!(
                "停止要求を受け付けた PID 4242 は終わりましたが、記録された待ち受け（127.0.0.1:41234）は\
                 まだ応答しています。応答したのは別のプロセスかもしれないので、止めたことにせず\
                 state ファイルを残しました。\n  待ち受けている相手を確かめる: {LSOF_41234}"
            ),
        ),
        (
            RemoteRefusal::StopTimeoutTryForce {
                pid: 4242,
                request: "SIGTERM",
                secs: 5,
                force_request: "SIGKILL",
            },
            "PID 4242 が SIGTERM 後 5 秒経っても終了しない。\
             `tako remote stop --force` で SIGKILL を試みてください"
                .into(),
        ),
        (
            RemoteRefusal::StopStillRunning {
                pid: 4242,
                request: "SIGKILL",
                secs: 5,
            },
            "PID 4242 が SIGKILL 後 5 秒経っても終了しない。state ファイルは残してあります".into(),
        ),
        (
            RemoteRefusal::StopTerminateFailed("Operation not permitted (os error 1)".into()),
            "Operation not permitted (os error 1)".into(),
        ),
        // ---- daemon の HTTP API（#2365 の続き。旧文は remote.rs の handler 群・remote_auth.rs の identify /
        // approve / deny・local_endpoint.rs の PeerReject::describe が書いていた文） ----
        (
            RemoteRefusal::AdminTokenRequired,
            "管理 API はローカルの管理トークンが必要".into(),
        ),
        (RemoteRefusal::DeviceIdRequired, "device_id が必要".into()),
        (
            RemoteRefusal::AdminEndpointNotFound,
            "管理 API エンドポイントが見つからない".into(),
        ),
        (
            RemoteRefusal::ApiEndpointNotFound,
            "API エンドポイントが見つからない".into(),
        ),
        (RemoteRefusal::PaneIdInvalid, "無効なペイン ID".into()),
        (RemoteRefusal::SessionIdMalformed, "無効なセッション ID".into()),
        (RemoteRefusal::TabIdInvalid, "無効なタブ ID".into()),
        (
            RemoteRefusal::SshPaneIdNotNumeric,
            "SSH の対象は数値ペイン ID のみ（一覧の id を渡す）".into(),
        ),
        (
            RemoteRefusal::RespondPaneIdNotNumeric,
            "respond は数値ペイン ID のみ（app 稼働時の一覧から取得してください）".into(),
        ),
        (
            RemoteRefusal::ChoiceRequired,
            "choice が必要（番号または yes/no）".into(),
        ),
        (
            RemoteRefusal::ResizeSizeRequired,
            "cols と rows（正の整数）か reset=true を指定する".into(),
        ),
        (RemoteRefusal::Internal, "内部エラー".into()),
        (
            RemoteRefusal::AppNotRunning(AppVia::Plain),
            "tako app が稼働していない".into(),
        ),
        (
            RemoteRefusal::AppNotRunning(AppVia::Input),
            "tako app が稼働していない（リモートからの入力は app 経由のみ）".into(),
        ),
        (
            RemoteRefusal::AppNotRunning(AppVia::Respond),
            "tako app が稼働していない（リモートからの承認応答は app 経由のみ）".into(),
        ),
        (
            RemoteRefusal::AppNotRunning(AppVia::Close),
            "tako app が稼働していない（リモートからの close は app 経由のみ）".into(),
        ),
        (
            RemoteRefusal::AppNotRunning(AppVia::TabNew),
            "tako app が稼働していない（リモートからのタブ作成は app 経由のみ）".into(),
        ),
        (
            RemoteRefusal::AppNotRunning(AppVia::MasterLaunch),
            "tako app が稼働していない（リモートからの master 起動は app 経由のみ）".into(),
        ),
        (
            RemoteRefusal::AppNotRunning(AppVia::Tasks),
            "tako app が稼働していない（タスクの操作は app 経由のみ）".into(),
        ),
        (
            RemoteRefusal::AppNotRunning(AppVia::Cards),
            "tako app が稼働していない（コマンドカードの操作は app 経由のみ）".into(),
        ),
        (
            RemoteRefusal::AppNotRunning(AppVia::Resources),
            "tako app が稼働していない（順番待ちの操作は app 経由のみ）".into(),
        ),
        (RemoteRefusal::TabNotFound(7), "タブ 7 が見つからない".into()),
        (
            RemoteRefusal::PaneNotFound("=tako-x:0.0".into()),
            "ペイン '=tako-x:0.0' が見つからない".into(),
        ),
        (
            RemoteRefusal::InputSecretSuspected,
            "鍵らしき文字が入っている（送っていない）".into(),
        ),
        (
            RemoteRefusal::BodyUnreadable,
            "リクエストボディの読み取りに失敗".into(),
        ),
        (
            RemoteRefusal::BodyJsonInvalid("expected value at line 1 column 1".into()),
            "JSON パースエラー: expected value at line 1 column 1".into(),
        ),
        (
            RemoteRefusal::OriginNotAllowed("https://evil.example".into()),
            "Origin 'https://evil.example' は許可されていない".into(),
        ),
        // #3110（新設。2365 より前には無い断り）
        (
            RemoteRefusal::TransferEncodingNotAccepted,
            "Transfer-Encoding 付きの要求は受け付けない（本文は Content-Length を付けて送ること）".into(),
        ),
        (
            RemoteRefusal::PeerUnverified(PeerReject::NoPeerAddr),
            "serve 経由を名乗る接続の接続元を検証できない: 接続元アドレスを取得できない".into(),
        ),
        (
            RemoteRefusal::PeerUnverified(PeerReject::NotLoopback),
            "serve 経由を名乗る接続の接続元を検証できない: 接続元がループバックではない".into(),
        ),
        (
            RemoteRefusal::PeerUnverified(PeerReject::Unresolved),
            "serve 経由を名乗る接続の接続元を検証できない: 接続元プロセスを特定できない".into(),
        ),
        (
            RemoteRefusal::PeerUnverified(PeerReject::OwnerUntrusted),
            "serve 経由を名乗る接続の接続元を検証できない: 接続元プロセスの所有ユーザーが一致しない"
                .into(),
        ),
        (
            RemoteRefusal::PeerUnverified(PeerReject::ImageUnknown),
            "serve 経由を名乗る接続の接続元を検証できない: 接続元プロセスの実行ファイルを読めない"
                .into(),
        ),
        (
            RemoteRefusal::PeerUnverified(PeerReject::NotTailscaleDaemon),
            "serve 経由を名乗る接続の接続元を検証できない: 接続元プロセスが tailscale デーモンではない"
                .into(),
        ),
        (
            RemoteRefusal::ServeOnly,
            "tailscale serve 経由のアクセスのみ受け付ける".into(),
        ),
        (RemoteRefusal::ForwardedForEmpty, "X-Forwarded-For が空".into()),
        (
            RemoteRefusal::ForwardedHostMissing,
            "X-Forwarded-For はあるが X-Forwarded-Host が欠落（serve 経由でない可能性）".into(),
        ),
        (
            RemoteRefusal::ForwardedHostMismatch("evil.tail0000.ts.net".into()),
            "X-Forwarded-Host が期待値と不一致（受信: evil.tail0000.ts.net）".into(),
        ),
        (
            RemoteRefusal::PeerNotInTailnet("100.64.0.9".into()),
            "接続元 100.64.0.9 は tailnet 上のノードではない（whois: peer not found）".into(),
        ),
        (
            RemoteRefusal::WhoisFailed("exit status 1".into()),
            "接続元の identity 検証に失敗: exit status 1".into(),
        ),
        (
            RemoteRefusal::DeviceNotPaired,
            "この端末はペアリングされていない。PWA のペアリング画面から要求してください".into(),
        ),
        (
            RemoteRefusal::RoleTooLow {
                required: DeviceRole::Manage,
                current: DeviceRole::Observe,
            },
            "この操作には manage 以上の role が必要（現在: observe）。\
             role の変更はペアリング画面から要求できます"
                .into(),
        ),
        (
            RemoteRefusal::PairingRequestNotPending("dev-1".into()),
            "保留中のペアリング要求が無い: dev-1".into(),
        ),
        (
            RemoteRefusal::WsProtocolRequired,
            "Sec-WebSocket-Protocol に 'tako-remote' が必要".into(),
        ),
        (RemoteRefusal::WsPaneQueryRequired, "pane クエリが必要".into()),
        (
            RemoteRefusal::WsKeyMissing,
            "Sec-WebSocket-Key ヘッダが無い".into(),
        ),
        (
            RemoteRefusal::UploadTooLarge(20),
            "ファイルサイズが上限 (20MB) を超えています".into(),
        ),
        (
            RemoteRefusal::UploadNotMultipart,
            "multipart/form-data が必要です".into(),
        ),
        (RemoteRefusal::UploadNoFile, "ファイルが含まれていません".into()),
        (
            RemoteRefusal::UploadPaneRequired,
            "pane パラメータが必要です".into(),
        ),
        (
            RemoteRefusal::UploadDataUnreadable,
            "ファイルデータの読み取りに失敗".into(),
        ),
        (RemoteRefusal::UploadFileNameInvalid, "不正なファイル名です".into()),
        (
            RemoteRefusal::UploadPaneCwdUnknown,
            "対象ペインの作業ディレクトリが取得できません".into(),
        ),
        (
            RemoteRefusal::UploadDirCreate(EACCES.into()),
            format!("アップロードディレクトリの作成に失敗: {EACCES}"),
        ),
        (
            RemoteRefusal::UploadDirSymlink,
            "アップロード先がシンボリックリンクのため拒否しました".into(),
        ),
        (
            RemoteRefusal::UploadTargetSymlink,
            "既存のシンボリックリンクへの上書きは拒否しました".into(),
        ),
        (
            RemoteRefusal::UploadPathResolve(EACCES.into()),
            format!("パス解決に失敗: {EACCES}"),
        ),
        (
            RemoteRefusal::UploadWrite(EACCES.into()),
            format!("ファイル書き込みに失敗: {EACCES}"),
        ),
        (
            RemoteRefusal::UploadTraversal,
            "パス traversal が検出されました".into(),
        ),
        (
            RemoteRefusal::UploadNamesExhausted,
            "置き場に同じ名前のファイルが多すぎます（名前を変えて送ってください）".into(),
        ),
        // #3068（新設。2365 より前には無い断り）
        (
            RemoteRefusal::UploadBodyIncomplete {
                expected: 2048,
                received: 1000,
            },
            "ファイルが途中で切れています（2048 バイトのうち 1000 バイトしか届いていません。送り直してください）"
                .into(),
        ),
        (
            RemoteRefusal::UploadBodyStalled { secs: 30 },
            "ファイルが 30 秒届かなかったので受け取りをやめました（通信を確かめて送り直してください）".into(),
        ),
        (
            RemoteRefusal::UploadBodyUnreadable("Connection reset by peer (os error 54)".into()),
            "ファイルを受け取れませんでした: Connection reset by peer (os error 54)".into(),
        ),
        (
            RemoteRefusal::UploadMultipartUnterminated,
            "ファイルの終わりの区切りがありません（途中で切れた可能性があります。送り直してください）".into(),
        ),
        // #3112（新設。2365 より前には無い断り）。stop 自体の断りが無い（止めた）形と、在る（もともと止まっていた）形
        (
            RemoteRefusal::StopIntentNotCleared {
                path: "/tmp/state/tako-remote.desired".into(),
                error: EACCES.into(),
                remove: "rm /tmp/state/tako-remote.desired".into(),
                prior: None,
            },
            format!(
                "リモートサーバーは止まっていますが、「起動していた」の記録（/tmp/state/tako-remote.desired）を\
                 消せませんでした: {EACCES}\n\
                 このままでは、次に tako を起動したときにリモートサーバーが自動で起動し直します。\n\
                 \x20 記録を手で消す: rm /tmp/state/tako-remote.desired\n\
                 \x20 または置き場へ書けるようにしてから、もう一度止める: tako remote stop"
            ),
        ),
        (
            RemoteRefusal::StopIntentNotCleared {
                path: "/tmp/state/tako-remote.desired".into(),
                error: EACCES.into(),
                remove: "rm /tmp/state/tako-remote.desired".into(),
                prior: Some(Box::new(RemoteRefusal::StopNoPidFile)),
            },
            format!(
                "リモートサーバーが起動していない（PID ファイルが無い）\n\
                 リモートサーバーは止まっていますが、「起動していた」の記録（/tmp/state/tako-remote.desired）を\
                 消せませんでした: {EACCES}\n\
                 このままでは、次に tako を起動したときにリモートサーバーが自動で起動し直します。\n\
                 \x20 記録を手で消す: rm /tmp/state/tako-remote.desired\n\
                 \x20 または置き場へ書けるようにしてから、もう一度止める: tako remote stop"
            ),
        ),
        (
            RemoteRefusal::TmuxSpawn("No such file or directory (os error 2)".into()),
            "tmux コマンドの起動に失敗: No such file or directory (os error 2)".into(),
        ),
        (
            RemoteRefusal::TmuxDrainThread {
                stream: "stdout",
                error: "Resource temporarily unavailable (os error 35)".into(),
            },
            "stdout drain スレッドの起動に失敗: Resource temporarily unavailable (os error 35)".into(),
        ),
        (
            RemoteRefusal::TmuxDrainThread {
                stream: "stderr",
                error: "Resource temporarily unavailable (os error 35)".into(),
            },
            "stderr drain スレッドの起動に失敗: Resource temporarily unavailable (os error 35)".into(),
        ),
        (
            RemoteRefusal::TmuxTimeout {
                command: "capture-pane".into(),
                secs: 5,
            },
            "tmux capture-pane がタイムアウト（5秒）".into(),
        ),
        (
            RemoteRefusal::TmuxWait("Interrupted system call (os error 4)".into()),
            "プロセスの待機に失敗: Interrupted system call (os error 4)".into(),
        ),
        (
            RemoteRefusal::TmuxCaptureFailed("can't find pane: %9\n".into()),
            "tmux capture-pane がエラー: can't find pane: %9\n".into(),
        ),
    ];
    rows.extend(remote_receiver_table());
    rows
}

/// daemon の HTTP API の他の受け口（`remote_files` / `remote_tasks` / `remote_cards` / `remote_ssh`）の見本と、
/// #2365 より前に各受け口が書いていた固定文（ファイル API の `Denial` と `ShortcutError` は前から持っていた
/// 日本語の対）。中身の文（app / OS の理由）は ASCII
fn remote_receiver_table() -> Vec<(RemoteRefusal, String)> {
    let mut rows: Vec<(RemoteRefusal, String)> = vec![
        (
            RemoteRefusal::AppNotRunning(AppVia::SshHosts),
            "tako app が稼働していない（SSH ホスト一覧は app 経由のみ）".into(),
        ),
        (
            RemoteRefusal::AppNotRunning(AppVia::SshOpen),
            "tako app が稼働していない（リモートからの SSH 接続は app 経由のみ）".into(),
        ),
        (
            RemoteRefusal::MethodNotAllowed,
            "このメソッドには対応していない".into(),
        ),
        (
            RemoteRefusal::RouteRoleTooLow {
                required: DeviceRole::Interact,
                current: DeviceRole::Observe,
            },
            "この操作には interact 以上の role が必要（現在: observe）".into(),
        ),
        (
            RemoteRefusal::FileConflict(String::new()),
            "このファイルは他で変更されています。読み直してから編集をやり直してください".into(),
        ),
        (
            RemoteRefusal::FileConflict("remote changed".into()),
            "このファイルは他で変更されています。読み直してから編集をやり直してください\
             （remote changed）"
                .into(),
        ),
        (
            RemoteRefusal::FileBusyEditing,
            "Mac 側にこのファイルの未保存の編集があります。先に Mac で保存するか編集を取り消してください"
                .into(),
        ),
        (
            RemoteRefusal::FileNotText,
            "この形式はスマホから編集できません（テキストファイルだけが編集できます）".into(),
        ),
        (
            RemoteRefusal::FileReadOnly,
            "書き込みが許可されていないファイルです".into(),
        ),
        (
            RemoteRefusal::FileEtagMissing,
            "検証子（etag）が要ります。ファイルを読み直してから保存してください".into(),
        ),
        (
            RemoteRefusal::FileBodyUnreadable("EOF while parsing".into()),
            "リクエストの本文が読めません（EOF while parsing）".into(),
        ),
        (
            RemoteRefusal::FileTooLarge(524288),
            "524288 バイトを超える内容は保存できません".into(),
        ),
        (
            RemoteRefusal::FileAppRejected("no preview".into()),
            "Mac 側で保存できませんでした（no preview）".into(),
        ),
        (
            RemoteRefusal::FileAppUnreachable("broken pipe".into()),
            "tako app に問い合わせできません: broken pipe".into(),
        ),
        (
            RemoteRefusal::FileRemotePending("no route to host".into()),
            "リモートへ送れませんでした。内容は退避したので、つながったら送り直せます（no route to host）"
                .into(),
        ),
        (
            RemoteRefusal::PreviewPaneUnavailable,
            "プレビューペインを用意できなかった".into(),
        ),
        (
            RemoteRefusal::FetchedFileLocationUnknown,
            "取得したファイルの置き場が分からない".into(),
        ),
        (
            RemoteRefusal::ChangedBeforeSave,
            "保存の直前に変わりました".into(),
        ),
        (RemoteRefusal::FileTextRequired, "text が要ります".into()),
        (
            RemoteRefusal::SshFolderRequired,
            "SSH 先のフォルダを指定してください".into(),
        ),
        (
            RemoteRefusal::ShortcutSave(EACCES.into()),
            format!("ショートカットを保存できなかった: {EACCES}"),
        ),
        (
            RemoteRefusal::TasksUnavailable,
            "この版にはタスクの画面が無い".into(),
        ),
        (
            RemoteRefusal::TaskIdUnreadable,
            "タスク id が読み取れない".into(),
        ),
        (
            RemoteRefusal::CardPaneRequired,
            "pane（数値のペイン ID）が必要".into(),
        ),
        (
            RemoteRefusal::CardIdUnreadable,
            "カード id が読み取れない".into(),
        ),
        (
            RemoteRefusal::CardIndexInvalid,
            "index は 1 始まりの整数".into(),
        ),
        (
            RemoteRefusal::ResourceJobIdUnreadable,
            "受付番号が読み取れない".into(),
        ),
        (
            RemoteRefusal::ResourcePaneIdUnreadable,
            "ペイン ID が読み取れない".into(),
        ),
        (
            RemoteRefusal::ResourcePriorityRequired,
            "priority（top / high / normal / low / default）が必要".into(),
        ),
        (
            RemoteRefusal::SshHostRequired,
            "host が必要（`GET /api/ssh-hosts` の name を渡す）".into(),
        ),
        (
            RemoteRefusal::SshHostInvalid,
            "host に使えない文字が入っている（英数と . - _ : @ [ ] % + のみ。\
             ~/.ssh/config の Host 名を渡す）"
                .into(),
        ),
        (
            RemoteRefusal::SshTargetInvalid,
            "target が不正（split | tab | pane）".into(),
        ),
        (
            RemoteRefusal::SshTargetNotString,
            "target は文字列（split | tab | pane）".into(),
        ),
        (
            RemoteRefusal::SshPaneNotNumeric,
            "pane は数値ペイン ID（一覧の id を渡す）".into(),
        ),
        (
            RemoteRefusal::SshPaneRequired,
            "target=pane は対象ペインが必要（`POST /api/panes/<id>/ssh` を使うか pane を渡す）".into(),
        ),
        (
            RemoteRefusal::SshRemoteDirQuote,
            "remote_dir に二重引用符は使えない".into(),
        ),
        (
            RemoteRefusal::SshAppUnavailableNote,
            "tako app が稼働していないので SSH 接続を開けない（Mac で tako を起動する）".into(),
        ),
        (
            RemoteRefusal::SshCapabilityUnknownNote,
            "このペインを SSH 化できるか判定できない（Mac 側の tako が古い可能性がある）".into(),
        ),
        (
            RemoteRefusal::SshPollNote,
            "/api/v2/panes の ssh_connect で接続の進み方と失敗の理由が読める".into(),
        ),
    ];
    // ファイル API の読み出しの断り（#435 から日英の対を持つ。日本語は `message_ja` の旧文）
    for (d, old) in [
        (
            Denial::UnknownRoot,
            "このフォルダは tako のファイルツリーに出ていません。Mac 側でフォルダを開いてください",
        ),
        (
            Denial::AbsolutePath,
            "絶対パスは指定できません。ツリーのルートからの相対パスで指定してください",
        ),
        (
            Denial::Traversal,
            "上位フォルダへの参照（..）は指定できません",
        ),
        (
            Denial::EscapesRoot,
            "ツリーに出ているフォルダの外は参照できません",
        ),
        (Denial::NotFound, "見つかりません"),
        (Denial::NotADirectory, "フォルダではありません"),
        (Denial::NotAFile, "ファイルではありません"),
        (
            Denial::TooLarge,
            "大きすぎるため表示できません。ダウンロードしてください",
        ),
        (
            Denial::Unreadable,
            "読み取れませんでした（権限を確認してください）",
        ),
    ] {
        rows.push((RemoteRefusal::FileDenied(d), old.into()));
    }
    // ショートカットの断り（tako-core の日英の対。日本語は `message_ja` の旧文）
    for (e, old) in [
        (
            ShortcutError::NotAbsolute,
            "絶対パスで指定してください".to_string(),
        ),
        (
            ShortcutError::NotFound,
            "そのフォルダが見つかりません".to_string(),
        ),
        (
            ShortcutError::NotADirectory,
            "フォルダではありません".to_string(),
        ),
        (
            ShortcutError::TooMany,
            "ショートカットは 64 件までです".to_string(),
        ),
        (
            ShortcutError::UnknownShortcut,
            "そのショートカットは登録されていません".to_string(),
        ),
        (
            ShortcutError::Builtin,
            "既定のショートカットは削除できません".to_string(),
        ),
    ] {
        rows.push((RemoteRefusal::ShortcutRejected(e), old));
    }
    rows
}

/// 包みの組み合わせ（daemon の本文の 3 形・スクロールバックの理由の 2 形）と #2365 より前の文
fn remote_wrapped_table() -> Vec<(RemoteRefusal, String)> {
    let backend = BackendError::Operation(TMUX_NO_SERVER.into());
    vec![
        (
            RemoteRefusal::DaemonError {
                status: 403,
                message: DaemonMessage::Refusal(Box::new(RemoteRefusal::UpgradeRequiresGui)),
            },
            "daemon がエラーを返した (403): 権限を上げる操作は tako の画面（設定 → リモート、または\
             承認ダイアログ）からのみ行えます。CLI / MCP / スマホからは降格と削除だけができます"
                .into(),
        ),
        (
            RemoteRefusal::DaemonError {
                status: 400,
                message: DaemonMessage::Text("device_id required".into()),
            },
            "daemon がエラーを返した (400): device_id required".into(),
        ),
        (
            RemoteRefusal::DaemonError {
                status: 500,
                message: DaemonMessage::Missing,
            },
            "daemon がエラーを返した (500): 不明なエラー".into(),
        ),
        (
            RemoteRefusal::ScrollbackUnreadable {
                session: "tako-x".into(),
                cause: ScrollbackCause::Backend(backend),
            },
            format!("セッション tako-x の履歴を読めない: {TMUX_NO_SERVER}"),
        ),
    ]
}

#[test]
fn remote系の断りは全バリアントが日英を持ち日本語は2365より前の固定文とバイト一致() {
    let table = remote_refusal_table();
    covers_every(
        &table.iter().map(|(r, _)| r.clone()).collect::<Vec<_>>(),
        remote_refusal_index,
        REMOTE_REFUSAL_VARIANTS,
        "RemoteRefusal",
    );
    let wrapped = remote_wrapped_table();
    let mut messages = Vec::new();
    let mut causes = Vec::new();
    for (r, _) in table.iter().chain(&wrapped) {
        match r {
            RemoteRefusal::DaemonError { message, .. } => messages.push(message.clone()),
            RemoteRefusal::ScrollbackUnreadable { cause, .. } => causes.push(cause.clone()),
            _ => {}
        }
    }
    covers_every(&messages, daemon_message_index, 3, "DaemonMessage");
    covers_every(&causes, scrollback_cause_index, 2, "ScrollbackCause");
    let mut vias = Vec::new();
    let mut rejects = Vec::new();
    let mut denials = Vec::new();
    let mut shortcut_errors = Vec::new();
    for (r, _) in &table {
        match r {
            RemoteRefusal::AppNotRunning(via) => vias.push(*via),
            RemoteRefusal::PeerUnverified(reject) => rejects.push(*reject),
            RemoteRefusal::FileDenied(d) => denials.push(*d),
            RemoteRefusal::ShortcutRejected(e) => shortcut_errors.push(*e),
            _ => {}
        }
    }
    covers_every(&vias, app_via_index, 11, "AppVia");
    covers_every(&rejects, peer_reject_index, 6, "PeerReject");
    covers_every(&denials, denial_index, 9, "Denial");
    covers_every(&shortcut_errors, shortcut_error_index, 6, "ShortcutError");

    let mut failures = Vec::new();
    for (r, old) in table.iter().chain(&wrapped) {
        let debug = format!("{r:?}");
        let at = |lang| {
            where_written(
                REMOTE_REFUSAL_SRC,
                REMOTE_REFUSAL_PATH,
                "impl RemoteRefusal {",
                &debug,
                lang,
            )
        };
        let (ja, en) = (r.text_in(Lang::Ja), r.text_in(Lang::En));
        if let RemoteRefusal::ScrollbackLegacy(text)
        | RemoteRefusal::DaemonExitedWithMessage(text)
        | RemoteRefusal::StopTerminateFailed(text) = r
        {
            // 修正前の再現（A/B の腕）・子の `tako remote serve` の stderr・OS の終了要求の失敗の文は
            // tako が組まない: 日英とも手を加えずにそのまま
            if ja != *text || en != *text {
                failures.push(format!(
                    "{}: {debug}: 修正前の再現の文に手を加えている\n  ja: {ja}\n  en: {en}",
                    at(Lang::En)
                ));
            }
        } else {
            check_setup_row(&mut failures, &debug, &at, old, &ja, &en);
        }
        if r.clone().into_ja() != ja {
            failures.push(format!("{debug}: into_ja が text_in(Ja) と違う"));
        }
    }
    report_all(failures);
}

/// daemon の admin API の本文（`admin_body`）を頼んだ側（`from_admin_body`）が読み直すと、同じ断りに戻る。
/// `error` は daemon の表示言語（日本語表示は修正前と同じ文。#2365 の続き）、`kind` の無い本文は
/// `error` をそのまま載せる
#[test]
fn daemonの断りの本文はkindで呼び手の言語に組み直せる() {
    let mut failures = Vec::new();
    for r in [
        RemoteRefusal::DeviceNotRegistered("dev-1".into()),
        RemoteRefusal::UpgradeRequiresGui,
    ] {
        let body = r.admin_body();
        // 表示言語はテストの外（並列のテスト）が決めるので、日英どちらかの文であることを見る
        let error = body["error"].as_str().unwrap_or_default();
        if error != r.text_in(Lang::Ja) && error != r.text_in(Lang::En) {
            failures.push(format!(
                "{r:?}: 本文の error が日英どちらの文でもない: {body}"
            ));
        }
        match RemoteRefusal::from_admin_body(&body) {
            DaemonMessage::Refusal(back) if *back == r => {}
            other => failures.push(format!("{r:?}: 本文 {body} を読み直すと {other:?}")),
        }
    }
    // kind の無い本文（旧版の daemon・それ以外の断り）は error をそのまま、error も無ければ「不明」
    let plain = serde_json::json!({ "error": "device_id が必要" });
    if RemoteRefusal::from_admin_body(&plain) != DaemonMessage::Text("device_id が必要".into()) {
        failures.push(format!(
            "kind の無い本文 {plain} の error をそのまま載せていない"
        ));
    }
    if RemoteRefusal::from_admin_body(&serde_json::json!({})) != DaemonMessage::Missing {
        failures.push("error の無い本文を「不明」にしていない".into());
    }
    // kind が登録されていない端末なのに device_id が無い本文は組み直さない（error をそのまま）
    let partial = serde_json::json!({ "error": "x", "kind": "device_not_registered" });
    if RemoteRefusal::from_admin_body(&partial) != DaemonMessage::Text("x".into()) {
        failures.push(format!("device_id の無い本文 {partial} を組み直している"));
    }
    report_all(failures);
}

const REMOTE_ROLE_SRC: &str = include_str!("../src/remote_role.rs");
const REMOTE_ROLE_PATH: &str = "crates/tako-control/src/remote_role.rs";

/// daemon の HTTP API（PWA・管理 API）が本文の `error` へ載せる断りを組む範囲（#2365 の続き）。
/// handler 群と、そこへ断りの文を渡す remote.rs / remote_auth.rs / remote_role.rs の口。
/// 他の受け口（`remote_files` / `remote_tasks` / `remote_cards` / `remote_ssh`）はファイルの全体を
/// [`REMOTE_RECEIVER_FILES`] で見る
const REMOTE_HTTP_SCOPES: &[(&str, &str, &str)] = &[
    (REMOTE_PATH, REMOTE_SRC, "fn refuse("),
    (REMOTE_PATH, REMOTE_SRC, "fn forwarded_identity("),
    (REMOTE_PATH, REMOTE_SRC, "fn authorize_device("),
    (REMOTE_PATH, REMOTE_SRC, "fn identify_tailnet("),
    (REMOTE_PATH, REMOTE_SRC, "fn tmux_output_with_timeout("),
    (REMOTE_PATH, REMOTE_SRC, "fn tmux_capture_pane("),
    (REMOTE_PATH, REMOTE_SRC, "fn check_request_origin("),
    (REMOTE_PATH, REMOTE_SRC, "fn read_json_body("),
    (REMOTE_PATH, REMOTE_SRC, "fn app_request("),
    (REMOTE_PATH, REMOTE_SRC, "fn input_reply("),
    (REMOTE_PATH, REMOTE_SRC, "fn dispatch_send("),
    (REMOTE_PATH, REMOTE_SRC, "fn dispatch_respond("),
    (REMOTE_PATH, REMOTE_SRC, "fn dispatch_close("),
    (REMOTE_PATH, REMOTE_SRC, "fn handle_request_v2("),
    (REMOTE_PATH, REMOTE_SRC, "fn handle_admin_api("),
    (REMOTE_PATH, REMOTE_SRC, "fn handle_ssh_open("),
    (REMOTE_PATH, REMOTE_SRC, "fn handle_api_v2_routes("),
    (REMOTE_PATH, REMOTE_SRC, "fn handle_master_profiles("),
    (REMOTE_PATH, REMOTE_SRC, "fn handle_tab_new("),
    (REMOTE_PATH, REMOTE_SRC, "fn handle_tab_master("),
    (REMOTE_PATH, REMOTE_SRC, "fn app_dispatch("),
    (REMOTE_PATH, REMOTE_SRC, "fn handle_upload("),
    (REMOTE_PATH, REMOTE_SRC, "fn store_upload("),
    (REMOTE_PATH, REMOTE_SRC, "fn upload_refusal("),
    (REMOTE_PATH, REMOTE_SRC, "fn store_upload_legacy("),
    (REMOTE_PATH, REMOTE_SRC, "fn parse_multipart("),
    (REMOTE_PATH, REMOTE_SRC, "fn handle_ws_v2("),
    (REMOTE_AUTH_PATH, REMOTE_AUTH_SRC, "pub fn identify("),
    (
        REMOTE_AUTH_PATH,
        REMOTE_AUTH_SRC,
        "    pub fn approve_typed(",
    ),
    (REMOTE_AUTH_PATH, REMOTE_AUTH_SRC, "    pub fn deny_typed("),
    (REMOTE_ROLE_PATH, REMOTE_ROLE_SRC, "pub fn decide("),
];

/// HTTP の本文ではない出力（persist.log の行・デスクトップ通知・届かない印）。この中の日本語は見ない
const REMOTE_HTTP_INTERNAL: &[&str] = &[
    "unreachable!(",
    ".expect(",
    "persist_log(",
    "notify_desktop(",
];

/// handler 群が呼んではならない日本語の口（`String` を返す従来の口。断りが日本語で固定される）。
/// `.message_ja(` はファイル API の `Denial` / tako-core の `ShortcutError` の日本語の片側
/// （受け口は `RemoteRefusal::FileDenied` / `ShortcutRejected` を通して表示言語で組む）
const JA_HTTP_CALLS: [&str; 6] = [
    ".approve(",
    ".deny(",
    ".revoke(",
    "read_messages(",
    "list_agents_with_panes(",
    ".message_ja(",
];

/// 1 つの範囲の違反（日本語の固定文と日本語の口の呼び出し）を `file:line` つきで並べる
fn remote_http_failures(path: &str, src: &str, head: &str) -> Vec<String> {
    let Some(lines) = run_value_lines(src, head) else {
        return vec![format!(
            "{path}: 走査の範囲 `{}` が見つからない（改名で番犬が空振りする。REMOTE_HTTP_SCOPES を直す）",
            head.trim()
        )];
    };
    remote_http_line_failures(path, &lines)
}

/// [`remote_http_failures`] の本体（行番号つきの行を受ける）
fn remote_http_line_failures(path: &str, lines: &[(usize, &str)]) -> Vec<String> {
    let mut out = Vec::new();
    for (line, text) in japanese_outside(lines, REMOTE_HTTP_INTERNAL) {
        out.push(format!(
            "{path}:{line}: daemon の HTTP の本文に日本語の固定文がある = 英語表示の daemon でもそのまま \
             PWA / 管理 API へ出る（RemoteRefusal へバリアントを足し、日英の対を text_in に書く）: {text}"
        ));
    }
    for (line, code) in lines {
        let code_part = code.split("//").next().unwrap_or("");
        for call in JA_HTTP_CALLS {
            if code_part.contains(call) {
                out.push(format!(
                    "{path}:{line}: daemon の HTTP の口が日本語の口 `{call}…` を呼んでいる = 英語表示の daemon でも \
                     断りが日本語で返る（`*_typed` を呼ぶ）: {}",
                    code.trim()
                ));
            }
        }
    }
    out
}

#[test]
fn daemonのhttpの断りに日本語の固定文が無く日本語の口を呼ばない() {
    let mut failures = Vec::new();
    for (path, src, head) in REMOTE_HTTP_SCOPES {
        failures.extend(remote_http_failures(path, src, head));
    }
    report_all(failures);
}

/// 番犬自身の検査: 本物のソースへ素の文・日本語の口を植え戻すと、植えた行を `file:line` で名指す
#[test]
fn daemonのhttpの番犬は本物のソースへ植えた日本語の断りを名指す() {
    let cases: &[(&str, &str, &str, &str, &str)] = &[
        (
            REMOTE_PATH,
            REMOTE_SRC,
            "fn handle_tab_master(",
            "return refuse(request, 400, crate::RemoteRefusal::TabIdInvalid);",
            r#"return respond(request, 400, Some(json!({ "error": "無効なタブ ID" }).to_string()));"#,
        ),
        (
            REMOTE_PATH,
            REMOTE_SRC,
            "fn handle_api_v2_routes(",
            "_ => refuse(request, 404, crate::RemoteRefusal::ApiEndpointNotFound),",
            r#"_ => respond(request, 404, Some(json!({ "error": "API エンドポイントが見つからない" }).to_string())),"#,
        ),
        (
            REMOTE_PATH,
            REMOTE_SRC,
            "fn app_dispatch(",
            ".ok_or_else(|| (503u16, crate::RemoteRefusal::AppNotRunning(via).to_string()))?;",
            r#".ok_or_else(|| (503u16, format!("tako app が稼働していない（{via:?}は app 経由のみ）")))?;"#,
        ),
        (
            REMOTE_PATH,
            REMOTE_SRC,
            "fn read_json_body(",
            ".map_err(|_| crate::RemoteRefusal::BodyUnreadable.to_string())?;",
            r#".map_err(|_| "リクエストボディの読み取りに失敗".to_string())?;"#,
        ),
        (
            REMOTE_PATH,
            REMOTE_SRC,
            "fn handle_admin_api(",
            ".approve_typed(device_id, role, &requester);",
            ".approve(device_id, role, &requester);",
        ),
        (
            REMOTE_PATH,
            REMOTE_SRC,
            "fn handle_api_v2_routes(",
            "crate::transcript::read_messages_typed(",
            "crate::transcript::read_messages(",
        ),
        (
            REMOTE_AUTH_PATH,
            REMOTE_AUTH_SRC,
            "pub fn identify(",
            "return Err(RemoteRefusal::ForwardedForEmpty);",
            r#"return Err("X-Forwarded-For が空".into());"#,
        ),
        (
            REMOTE_ROLE_PATH,
            REMOTE_ROLE_SRC,
            "pub fn decide(",
            "message: crate::RemoteRefusal::UpgradeRequiresGui.to_string(),",
            r#"message: "権限を上げる操作は tako の画面からのみ".to_string(),"#,
        ),
    ];
    let mut failures = Vec::new();
    for (path, src, head, from, to) in cases {
        if src.matches(from).count() != 1 {
            failures.push(format!(
                "{path}: 植える元 `{from}` が 1 か所ではない（{} か所。番犬の検査の前提が崩れた）",
                src.matches(from).count()
            ));
            continue;
        }
        let at = src.find(from).unwrap_or(0);
        let line = src[..at].matches('\n').count() + 1;
        let injected = src.replacen(from, to, 1);
        let named = format!("{path}:{line}:");
        let got = remote_http_failures(path, &injected, head);
        if !got.iter().any(|f| f.starts_with(&named)) {
            failures.push(format!(
                "{path}:{line}: `{to}` を植えても番犬が名指さない（{head}）: {got:?}"
            ));
        }
    }
    // 植えていない本物のソースは名指さない（上の検査が空振りでないことの対照）
    for (path, src, head) in REMOTE_HTTP_SCOPES {
        let got = remote_http_failures(path, src, head);
        if !got.is_empty() {
            failures.push(format!(
                "{path}: 植えていないのに名指した（{head}）: {got:?}"
            ));
        }
    }
    report_all(failures);
}

const REMOTE_FILES_SRC: &str = include_str!("../src/remote_files.rs");
const REMOTE_FILES_PATH: &str = "crates/tako-control/src/remote_files.rs";
const REMOTE_TASKS_SRC: &str = include_str!("../src/remote_tasks.rs");
const REMOTE_TASKS_PATH: &str = "crates/tako-control/src/remote_tasks.rs";
const REMOTE_CARDS_SRC: &str = include_str!("../src/remote_cards.rs");
const REMOTE_CARDS_PATH: &str = "crates/tako-control/src/remote_cards.rs";
const REMOTE_SSH_SRC: &str = include_str!("../src/remote_ssh.rs");
const REMOTE_SSH_PATH: &str = "crates/tako-control/src/remote_ssh.rs";

/// daemon の HTTP API の他の受け口（#2365 の続き）。単体テストの mod より前の**ファイル全体**を見る
/// （受け口を足しても範囲の登録を忘れて素通りしない）。`except` は HTTP の本文ではない日本語を持つ範囲
/// （ファイル API の `Denial` の日本語の対 = #435。`RemoteRefusal::FileDenied` がこれを引く）
const REMOTE_RECEIVER_FILES: &[(&str, &str, &[&str])] = &[
    (
        REMOTE_FILES_PATH,
        REMOTE_FILES_SRC,
        &["    pub fn message_ja(self)"],
    ),
    (REMOTE_TASKS_PATH, REMOTE_TASKS_SRC, &[]),
    (REMOTE_CARDS_PATH, REMOTE_CARDS_SRC, &[]),
    (REMOTE_SSH_PATH, REMOTE_SSH_SRC, &[]),
];

/// 1 つの受け口のファイルの違反を `file:line` つきで並べる
fn remote_receiver_failures(path: &str, src: &str, except: &[&str]) -> Vec<String> {
    let all = front_scope_lines(src, None).unwrap_or_default();
    let mut skip = std::collections::BTreeSet::new();
    for head in except {
        let Some(lines) = front_scope_lines(src, Some(head)) else {
            return vec![format!(
                "{path}: 外す範囲 `{}` が見つからない（改名で番犬が広く外す / 空振りする。\
                 REMOTE_RECEIVER_FILES を直す）",
                head.trim()
            )];
        };
        skip.extend(lines.iter().map(|(line, _)| *line));
    }
    let lines: Vec<(usize, &str)> = all
        .into_iter()
        .filter(|(line, _)| !skip.contains(line))
        .collect();
    remote_http_line_failures(path, &lines)
}

#[test]
fn daemonの他の受け口の断りと注記に日本語の固定文が無く日本語の口を呼ばない() {
    let mut failures = Vec::new();
    for (path, src, except) in REMOTE_RECEIVER_FILES {
        failures.extend(remote_receiver_failures(path, src, except));
    }
    report_all(failures);
}

/// 番犬自身の検査: 4 つの受け口の本物のソースへ素の文・日本語の口を植え戻すと、植えた行を `file:line` で
/// 名指す。植えていない本物のソースは名指さない（対照）
#[test]
fn daemonの他の受け口の番犬は本物のソースへ植えた日本語の断りを名指す() {
    let cases: &[(&str, &str, &[&str], &str, &str)] = &[
        (
            REMOTE_FILES_PATH,
            REMOTE_FILES_SRC,
            &["    pub fn message_ja(self)"],
            r#"&crate::RemoteRefusal::MethodNotAllowed.kind_body("method_not_allowed"),"#,
            r#"&json!({ "error": "このメソッドには対応していない", "kind": "method_not_allowed" }),"#,
        ),
        (
            REMOTE_FILES_PATH,
            REMOTE_FILES_SRC,
            &["    pub fn message_ja(self)"],
            "WriteFailure::conflict(&crate::RemoteRefusal::ChangedBeforeSave.to_string())",
            r#"WriteFailure::conflict("保存の直前に変わりました")"#,
        ),
        (
            REMOTE_FILES_PATH,
            REMOTE_FILES_SRC,
            &["    pub fn message_ja(self)"],
            "crate::RemoteRefusal::ShortcutRejected(e).kind_body(e.kind()),",
            r#"json!({ "error": e.message_ja(), "kind": e.kind() }),"#,
        ),
        (
            REMOTE_FILES_PATH,
            REMOTE_FILES_SRC,
            &["    pub fn message_ja(self)"],
            ".map_err(|_| crate::RemoteRefusal::BodyUnreadable.to_string())?;",
            r#".map_err(|_| "リクエストボディの読み取りに失敗".to_string())?;"#,
        ),
        (
            REMOTE_TASKS_PATH,
            REMOTE_TASKS_SRC,
            &[],
            "&crate::RemoteRefusal::TasksUnavailable.kind_body(\"not_found\"),",
            r#"&json!({ "error": "この版にはタスクの画面が無い", "kind": "not_found" }),"#,
        ),
        (
            REMOTE_CARDS_PATH,
            REMOTE_CARDS_SRC,
            &[],
            "\"error\": crate::RemoteRefusal::CardIndexInvalid.to_string(),",
            r#""error": "index は 1 始まりの整数","#,
        ),
        (
            REMOTE_SSH_PATH,
            REMOTE_SSH_SRC,
            &[],
            "return Err(SshRequestError::bad(crate::RemoteRefusal::SshHostRequired));",
            r#"return Err(SshRequestError::bad("host が必要"));"#,
        ),
        (
            REMOTE_SSH_PATH,
            REMOTE_SSH_SRC,
            &[],
            "\"note\": crate::RemoteRefusal::SshCapabilityUnknownNote.to_string(),",
            r#""note": "このペインを SSH 化できるか判定できない","#,
        ),
        (
            REMOTE_SSH_PATH,
            REMOTE_SSH_SRC,
            &[],
            ".map_err(|_| (500u16, crate::RemoteRefusal::Internal.to_string()))?",
            r#".map_err(|_| (500u16, "内部エラー".to_string()))?"#,
        ),
    ];
    let mut failures = Vec::new();
    for (path, src, except, from, to) in cases {
        if src.matches(from).count() != 1 {
            failures.push(format!(
                "{path}: 植える元 `{from}` が 1 か所ではない（{} か所。番犬の検査の前提が崩れた）",
                src.matches(from).count()
            ));
            continue;
        }
        let at = src.find(from).unwrap_or(0);
        let line = src[..at].matches('\n').count() + 1;
        let injected = src.replacen(from, to, 1);
        let named = format!("{path}:{line}:");
        let got = remote_receiver_failures(path, &injected, except);
        if !got.iter().any(|f| f.starts_with(&named)) {
            failures.push(format!(
                "{path}:{line}: `{to}` を植えても番犬が名指さない: {got:?}"
            ));
        }
    }
    // 外す範囲を消すと `Denial` の日本語の対まで名指す（外す範囲が効いていることの対照）
    let got = remote_receiver_failures(REMOTE_FILES_PATH, REMOTE_FILES_SRC, &[]);
    if got.is_empty() {
        failures.push(
            "外す範囲を消しても `Denial::message_ja` の日本語を名指さない（走査が空振り）".into(),
        );
    }
    for (path, src, except) in REMOTE_RECEIVER_FILES {
        let got = remote_receiver_failures(path, src, except);
        if !got.is_empty() {
            failures.push(format!("{path}: 植えていないのに名指した: {got:?}"));
        }
    }
    report_all(failures);
}

// ─────────── SSH 化の断りの 409 の読み（#2365 の続き） ───────────
//
// 既存ペインの SSH 化の断り（`PaneSshBlock`）は GUI の dispatch が `Operation` に載せて返し、IPC を越えると
// 文字列になる。remote daemon（`remote_ssh::is_refusal`）はその文を「dispatch の正常な拒否 = 409」と
// 「経路の故障 = 502（IPC の接続を捨てる）」へ分けるので、断りの文を表示言語に従わせても読みが
// 取り残されないこと（日英のどの文でも 409）と、読みが型の 1 実装を通ることを見る

/// 読みの本体（`PaneSshBlock::says_blocked`）の行
fn says_blocked_where() -> String {
    match REMOTE_OPEN_SRC
        .lines()
        .position(|l| l.contains("pub fn says_blocked("))
    {
        Some(i) => format!("{REMOTE_OPEN_PATH}:{}", i + 1),
        None => format!("{REMOTE_OPEN_PATH}（says_blocked が見つからない）"),
    }
}

/// SSH 化の断りの日英の対を書いた行
fn ssh_block_where(b: PaneSshBlock, lang: Lang) -> String {
    where_arm(
        REMOTE_OPEN_SRC,
        REMOTE_OPEN_PATH,
        "impl PaneSshBlock {",
        variant_name(&format!("{b:?}")),
        lang,
    )
}

#[test]
fn ssh化の断りは日英のどの文でも409と読める() {
    let mut failures = Vec::new();
    for (b, _) in ssh_block_table() {
        for lang in [Lang::Ja, Lang::En] {
            let text = b.text_in(SSH_BLOCK_PANE, lang);
            // dispatch は `Operation` に載せて返す = IPC の向こうに届く文はその表示
            let wire = E::Operation(text.clone()).text_in(lang);
            if !PaneSshBlock::says_blocked(&wire) {
                failures.push(format!(
                    "{}: {b:?} / {lang:?} の文を SSH 化の断りと読めない = remote daemon が 409 ではなく 502 を返して \
                     IPC の接続を捨てる（文に `{}` を入れる。読みは {}）: {text}",
                    ssh_block_where(b, lang),
                    PaneSshBlock::NEXT_STEP,
                    says_blocked_where()
                ));
            }
            if E::says_not_found(&wire) {
                failures.push(format!(
                    "{}: {b:?} / {lang:?} の文が「見つからない」の読みに当たる（404 寄せの口で別の断りに化ける）: {text}",
                    ssh_block_where(b, lang)
                ));
            }
        }
    }
    // 当たるのは SSH 化の断りだけ（ペイン解決の失敗・daemon 自身の注記には当たらない）
    for lang in [Lang::Ja, Lang::En] {
        for other in [
            E::PaneNotFound(42).text_in(lang),
            E::NoSession(42).text_in(lang),
            RemoteRefusal::SshAppUnavailableNote.text_in(lang),
            RemoteRefusal::SshCapabilityUnknownNote.text_in(lang),
        ] {
            if PaneSshBlock::says_blocked(&other) {
                failures.push(format!(
                    "{}: SSH 化の断りでない文を SSH 化の断りと読む: {other}",
                    says_blocked_where()
                ));
            }
        }
    }
    report_all(failures);
}

/// `remote_ssh::is_refusal` の本体の違反を `file:line` つきで並べる。
/// SSH 化の断りは型の 1 実装（`PaneSshBlock::says_blocked`）で読み、字面（`"target=split"` / 日本語の
/// 「SSH 化できない」）を直に書かない（断りの文を変えたときに読みだけが取り残される）
fn is_refusal_failures(src: &str) -> Vec<String> {
    let Some(lines) = front_scope_lines(src, Some("fn is_refusal(")) else {
        return vec![format!(
            "{REMOTE_SSH_PATH}: `fn is_refusal(` が見つからない（改名したなら番犬の範囲を直す）"
        )];
    };
    let code = |text: &str| text.split("//").next().unwrap_or("").to_string();
    let mut out = Vec::new();
    if !lines
        .iter()
        .any(|(_, text)| code(text).contains("PaneSshBlock::says_blocked("))
    {
        let head = lines.first().map(|(line, _)| *line).unwrap_or(0);
        out.push(format!(
            "{REMOTE_SSH_PATH}:{head}: is_refusal が SSH 化の断りを `PaneSshBlock::says_blocked` で読んでいない \
             = 断りの文と読みが別々に変わり、英語表示の断りが 409 から 502 へ逆戻りしうる"
        ));
    }
    for (line, text) in &lines {
        if code(text).contains('"') {
            out.push(format!(
                "{REMOTE_SSH_PATH}:{line}: is_refusal が断りの字面を直に読んでいる（読みは \
                 `PaneSshBlock::says_blocked` / `DispatchError::says_not_found` の 1 実装へ寄せる）: {}",
                text.trim()
            ));
        }
    }
    out
}

#[test]
fn daemonのssh化の断りの409の読みは型の1実装を通る() {
    report_all(is_refusal_failures(REMOTE_SSH_SRC));
}

/// 番犬自身の検査: `is_refusal` の本物のソースへ字面の読みを植え戻すと、植えた行を `file:line` で名指す
#[test]
fn is_refusalの番犬は本物のソースへ植えた字面の読みを名指す() {
    let from = "tako_core::remote_open::PaneSshBlock::says_blocked(err)";
    let mut failures = Vec::new();
    if REMOTE_SSH_SRC.matches(from).count() != 1 {
        failures.push(format!(
            "{REMOTE_SSH_PATH}: 植える元 `{from}` が 1 か所ではない（{} か所。番犬の検査の前提が崩れた）",
            REMOTE_SSH_SRC.matches(from).count()
        ));
    } else {
        let at = REMOTE_SSH_SRC.find(from).unwrap_or(0);
        let line = REMOTE_SSH_SRC[..at].matches('\n').count() + 1;
        // #2365 より前の字面の読み・日本語だけの読み
        for to in [
            r#"err.contains("target=split")"#,
            r#"err.contains("SSH 化できない")"#,
        ] {
            let injected = REMOTE_SSH_SRC.replacen(from, to, 1);
            let named = format!("{REMOTE_SSH_PATH}:{line}:");
            let got = is_refusal_failures(&injected);
            if !got.iter().any(|f| f.starts_with(&named)) {
                failures.push(format!(
                    "{REMOTE_SSH_PATH}:{line}: `{to}` を植えても番犬が名指さない: {got:?}"
                ));
            }
        }
    }
    // 植えていない本物のソースは名指さない（対照）
    let got = is_refusal_failures(REMOTE_SSH_SRC);
    if !got.is_empty() {
        failures.push(format!("植えていないのに名指した: {got:?}"));
    }
    report_all(failures);
}

/// 型の口の本体（断りの文は `Reason` / `RemoteRefusal` にだけ置く。日本語の固定文を書かない範囲）。
/// `internal` は走査から外す呼び出し（`Ok` の値の注記 = 系統を決めた理由・各段の message）
const USAGE_REMOTE_SCOPES: &[(&str, &str, &str, &[&str])] = &[
    (
        AGENT_SUPPORT_PATH,
        AGENT_SUPPORT_SRC,
        "pub fn report(",
        &["unreachable!(", ".expect("],
    ),
    (
        PLATFORM_MOD_PATH,
        PLATFORM_MOD_SRC,
        "pub fn report(",
        &["unreachable!(", ".expect("],
    ),
    (
        MIGRATIONS_PATH,
        MIGRATIONS_SRC,
        "pub fn report_json(",
        &["unreachable!(", ".expect("],
    ),
    (
        USAGE_PATH,
        USAGE_SRC,
        "    pub fn parsed_typed(",
        &["unreachable!(", ".expect("],
    ),
    (
        USAGE_PATH,
        USAGE_SRC,
        "    pub fn filters_typed(",
        &["unreachable!(", ".expect("],
    ),
    (
        CONTEXT_BUDGET_PATH,
        CONTEXT_BUDGET_SRC,
        "pub fn fix(",
        &["unreachable!(", ".expect("],
    ),
    (
        TRANSCRIPT_PATH,
        TRANSCRIPT_SRC,
        "pub fn read_messages_typed(",
        &["unreachable!(", ".expect("],
    ),
    (
        REMOTE_AUTH_PATH,
        REMOTE_AUTH_SRC,
        "    pub fn open_typed(",
        &["unreachable!(", ".expect("],
    ),
    (
        REMOTE_AUTH_PATH,
        REMOTE_AUTH_SRC,
        "    fn save_typed(",
        &["unreachable!(", ".expect("],
    ),
    (
        REMOTE_AUTH_PATH,
        REMOTE_AUTH_SRC,
        "    pub fn revoke_typed(",
        &["unreachable!(", ".expect("],
    ),
    (
        REMOTE_AUTH_PATH,
        REMOTE_AUTH_SRC,
        "    pub fn set_role_typed(",
        &["unreachable!(", ".expect("],
    ),
    (
        REMOTE_PATH,
        REMOTE_SRC,
        "pub fn admin_request(",
        &["unreachable!(", ".expect("],
    ),
    (
        REMOTE_PATH,
        REMOTE_SRC,
        "pub fn devices_set_role(",
        &["unreachable!(", ".expect("],
    ),
    (
        REMOTE_PATH,
        REMOTE_SRC,
        "pub fn devices_list(",
        &["unreachable!(", ".expect("],
    ),
    (
        REMOTE_PATH,
        REMOTE_SRC,
        "pub fn devices_revoke(",
        &["unreachable!(", ".expect("],
    ),
    (
        REMOTE_PATH,
        REMOTE_SRC,
        "pub(crate) fn parse_scrollback_target(",
        &["unreachable!(", ".expect("],
    ),
    (
        REMOTE_PATH,
        REMOTE_SRC,
        "pub fn scrollback(",
        &["unreachable!(", ".expect("],
    ),
    (
        REMOTE_PATH,
        REMOTE_SRC,
        "pub fn scrollback_session(",
        &["unreachable!(", ".expect("],
    ),
    (
        REMOTE_PATH,
        REMOTE_SRC,
        "fn resolve_scrollback_session(",
        &["unreachable!(", ".expect("],
    ),
    (
        TAILSCALE_PATH,
        TAILSCALE_SRC,
        "pub fn save_variant_typed(",
        &["unreachable!(", ".expect("],
    ),
    (
        REMOTE_SETUP_PATH,
        REMOTE_SETUP_SRC,
        "pub fn decide_variant_typed(",
        &["unreachable!(", ".expect(", "reason: "],
    ),
    (
        REMOTE_SETUP_PATH,
        REMOTE_SETUP_SRC,
        "pub fn run_noninteractive(",
        &["unreachable!(", ".expect(", "message: "],
    ),
];

/// 型の口が呼んではならない日本語の口（`String` を返す従来の口。断りの文が日本語で固定される）
const JA_REMOTE_CALLS: [&str; 7] = [
    "read_messages(",
    "DeviceRegistry::open(",
    ".save()",
    ".revoke(",
    ".set_role(",
    "save_variant(",
    "decide_variant(",
];

/// 行の中の日本語の口の呼び出し（コメントは外す）
fn ja_remote_calls(lines: &[(usize, &str)]) -> Vec<(usize, &'static str, String)> {
    let mut out = Vec::new();
    for (line, code) in lines {
        let code_part = code.split("//").next().unwrap_or("");
        for call in JA_REMOTE_CALLS {
            if code_part.contains(call) {
                out.push((*line, call, code.trim().to_string()));
            }
        }
    }
    out
}

#[test]
fn 使用量と対応表と移行とremote系の型の口に日本語の固定文が無く日本語の口を呼ばない() {
    let mut failures = Vec::new();
    for (path, src, head, internal) in USAGE_REMOTE_SCOPES {
        let Some(lines) = run_value_lines(src, head) else {
            failures.push(format!(
                "{path}: 走査の範囲 `{}` が見つからない（改名で番犬が空振りする。USAGE_REMOTE_SCOPES を直す）",
                head.trim()
            ));
            continue;
        };
        for (line, text) in japanese_outside(&lines, internal) {
            failures.push(format!(
                "{path}:{line}: 断りに日本語の固定文がある = 英語表示にもそのまま出る \
                 （Reason / RemoteRefusal へバリアントを足し、日英の対を text_in に書く）: {text}"
            ));
        }
        for (line, call, code) in ja_remote_calls(&lines) {
            failures.push(format!(
                "{path}:{line}: 型の口が日本語の口 `{call}…` を呼んでいる = 英語表示でも断りが日本語で返る \
                 （`*_typed` を呼ぶ）: {code}"
            ));
        }
    }
    report_all(failures);
}

/// dispatch の remote 系の腕と、CLI の手元の処理（`tako remote messages / devices / scrollback / setup`）は
/// 型の口を通り、CLI は呼ぶ前に表示言語を設定から決める
#[test]
fn dispatchとcliのremote系の口は日本語の口を呼ばない() {
    let mut failures = Vec::new();
    // #2961: RemoteSetup / RemoteScrollback の腕の本体は、同期の腕と background の腕が通る 1 実装
    // （`remote_setup_reply` / `remote_scrollback_reply`）へ移った。#3032 で RemoteMessages も同じく
    // `remote_messages_reply` へ移った。腕の値ではなくその関数を見る
    for head in [
        "fn remote_messages_reply(",
        "fn remote_setup_reply(",
        "fn remote_scrollback_reply(",
    ] {
        let Some(lines) = front_scope_lines(DISPATCH_SRC, Some(head)) else {
            failures.push(format!(
                "{DISPATCH_PATH}: 走査の範囲 `{}` が見つからない（改名で番犬が空振りする）",
                head.trim()
            ));
            continue;
        };
        for (line, call, code) in ja_remote_calls(&lines) {
            failures.push(format!(
                "{DISPATCH_PATH}:{line}: dispatch が日本語の口 `{call}…` を呼んでいる: {code}"
            ));
        }
        for (line, text) in japanese_outside(&lines, &["unreachable!(", ".expect("]) {
            failures.push(format!(
                "{DISPATCH_PATH}:{line}: dispatch の remote 系の腕に日本語の固定文がある: {text}"
            ));
        }
    }
    for head in [
        "fn remote_devices(",
        "fn remote_messages(",
        "fn remote_scrollback(",
        "fn remote_setup_cli(",
    ] {
        let Some(lines) = front_scope_lines(CLI_MAIN_SRC, Some(head)) else {
            failures.push(format!(
                "{CLI_MAIN_PATH}: 走査の範囲 `{head}` が見つからない（改名で番犬が空振りする）"
            ));
            continue;
        };
        for (line, call, code) in ja_remote_calls(&lines) {
            failures.push(format!(
                "{CLI_MAIN_PATH}:{line}: CLI の手元の処理が日本語の口 `{call}…` を呼んでいる \
                 = 英語表示でも断りが日本語で出る: {code}"
            ));
        }
        for (line, text) in japanese_outside(&lines, &["unreachable!(", ".expect("]) {
            failures.push(format!(
                "{CLI_MAIN_PATH}:{line}: CLI の手元の処理の断りに日本語の固定文がある: {text}"
            ));
        }
        if !lines.iter().any(|(_, l)| l.contains("init_local_lang()")) {
            failures.push(format!(
                "{CLI_MAIN_PATH}: `{head}` が表示言語を設定から決めていない（init_local_lang() を呼ぶ）"
            ));
        }
    }
    report_all(failures);
}

/// 番犬自身の検査: 型の口へ書き戻した日本語の固定文と日本語の口の呼び出しを名指し、`Ok` の値の注記
/// （`message: ` / `reason: `）とコメントは見逃す
#[test]
fn 使用量とremote系の番犬の境界() {
    let src = r#"pub fn run_noninteractive(answers: &A) -> Result<Value, RemoteRefusal> {
    // 断りは表示言語（コメントの日本語は見ない）
    result.steps.push(Step {
        message: format!("固定 URL: {ts_url}"),
    });
    let decision = decide_variant(answers.tailscale.as_deref())?;
    let dns = status.dns.ok_or_else(|| "MagicDNS 名を取得できません".to_string())?;
    let typed = decide_variant_typed(None)?;
    Ok(json!({}))
}
fn next() {
    let _ = "隣の関数（範囲の外）";
}
"#;
    let lines = run_value_lines(src, "pub fn run_noninteractive(").expect("頭を引ける");
    let ja: Vec<usize> = japanese_outside(&lines, &["unreachable!(", ".expect(", "message: "])
        .into_iter()
        .map(|(l, _)| l)
        .collect();
    assert_eq!(
        ja,
        vec![7],
        "断りの固定文だけを名指し、注記とコメントと隣は見逃す"
    );
    let calls: Vec<(usize, &str)> = ja_remote_calls(&lines)
        .into_iter()
        .map(|(l, c, _)| (l, c))
        .collect();
    assert_eq!(
        calls,
        vec![(6, "decide_variant(")],
        "日本語の口だけを名指し、型の口（*_typed）は見逃す"
    );
}

// ---- #2365 の続き: tmux のセッション操作（kill / resize / select-window / open / 器へのクリック）・
// エディタへの打鍵（edit type）・言語サーバの初期化オプション・worker の解決とレジストリの読み取り・
// worker 配置の設定（orchestrator layout の config.yaml）・エージェント一覧（remote agents）----
//
// 修正前は dispatch が tako-core の `tmux.rs`（`resolve_session_socket` / `friendly_error` と、tmux を
// 起こして待った失敗）・`editor_keys.rs`・`init_options.rs` と、tako-control の `registry.rs`・`setup.rs`・
// `agents.rs` の `Err(String)`（日本語の固定文）を素通ししていた。tmux 自身の stderr（`TmuxRunError::Failed`）
// は外部の出力なので日英とも同じ文をそのまま載せる（パスらしいトークンだけは伏せる = #1190）。
// ここでは各型の表（全バリアントが日英・日本語は #2365 より前の固定文とバイト一致）と、型の口の本体・
// dispatch の口に日本語の固定文と日本語の口の呼び出しが無いことを `file:line` で名指す

use tako_control::agents::AgentScanError;
use tako_control::orchestrator::registry::RegistryError;
use tako_control::setup::SetupConfigError;
use tako_control::SetupRefusal as Sr;
use tako_core::lsp::init_options::OptionRefusal;
use tako_core::platform::editor_keys::TypeRefusal;
use tako_core::tmux::{TmuxAction, TmuxCause, TmuxRefusal, TmuxRunError};

const TMUX_SRC: &str = include_str!("../../tako-core/src/tmux.rs");
const TMUX_PATH: &str = "crates/tako-core/src/tmux.rs";
const EDITOR_KEYS_SRC: &str = include_str!("../../tako-core/src/platform/editor_keys.rs");
const EDITOR_KEYS_PATH: &str = "crates/tako-core/src/platform/editor_keys.rs";
const INIT_OPTIONS_SRC: &str = include_str!("../../tako-core/src/lsp/init_options.rs");
const INIT_OPTIONS_PATH: &str = "crates/tako-core/src/lsp/init_options.rs";
const REGISTRY_SRC: &str = include_str!("../src/orchestrator/registry.rs");
const REGISTRY_PATH: &str = "crates/tako-control/src/orchestrator/registry.rs";
const AGENTS_SRC: &str = include_str!("../src/agents.rs");
const AGENTS_PATH: &str = "crates/tako-control/src/agents.rs";

fn tmux_run_index(e: &TmuxRunError) -> usize {
    match e {
        TmuxRunError::Failed(_) => 0,
        TmuxRunError::TimedOut(_) => 1,
        TmuxRunError::Spawn(_) => 2,
    }
}

fn tmux_action_index(a: &TmuxAction) -> usize {
    match a {
        TmuxAction::KillSession(_) => 0,
        TmuxAction::KillWindow(_) => 1,
        TmuxAction::ResizeWindow(_) => 2,
        TmuxAction::ResetWindowSize(_) => 3,
        TmuxAction::SelectWindow(_) => 4,
    }
}

fn tmux_cause_index(c: &TmuxCause) -> usize {
    match c {
        TmuxCause::NoServer => 0,
        TmuxCause::NoSession => 1,
        TmuxCause::NoWindow => 2,
        TmuxCause::Unreachable => 3,
        TmuxCause::Silent => 4,
        TmuxCause::Other(_) => 5,
    }
}

fn tmux_refusal_index(r: &TmuxRefusal) -> usize {
    match r {
        TmuxRefusal::SessionNowhere { .. } => 0,
        TmuxRefusal::Failed { .. } => 1,
    }
}

fn type_refusal_index(r: &TypeRefusal) -> usize {
    match r {
        TypeRefusal::Empty => 0,
        TypeRefusal::TooLong(_) => 1,
    }
}

fn option_refusal_index(r: &OptionRefusal) -> usize {
    match r {
        OptionRefusal::KeyShape(_) => 0,
        OptionRefusal::NotAssignment(_) => 1,
    }
}

fn registry_error_index(e: &RegistryError) -> usize {
    match e {
        RegistryError::HomeUnresolved => 0,
        RegistryError::Read(_) => 1,
        RegistryError::Parse(_) => 2,
        RegistryError::NotFound(_) => 3,
        RegistryError::Ambiguous { .. } => 4,
    }
}

fn setup_config_index(e: &SetupConfigError) -> usize {
    match e {
        SetupConfigError::Load(_) => 0,
        SetupConfigError::Lock(_) => 1,
        SetupConfigError::Serialize(_) => 2,
        SetupConfigError::Write(_) => 3,
    }
}

fn agent_scan_index(e: &AgentScanError) -> usize {
    match e {
        AgentScanError::ScanFailed => 0,
        AgentScanError::NotUtf8(_) => 1,
        AgentScanError::NotJson(_) => 2,
        AgentScanError::NotArray => 3,
    }
}

const TMUX_EACCES: &str = "Permission denied (os error 13)";
const TMUX_ENOENT: &str = "No such file or directory (os error 2)";
const TMUX_FRAME: &str = "。対象は `tako tmux list` で確認すること";

/// tmux の断りの見本 1 行（見本の Debug・日英の文・#2365 より前の日本語・日英の対を書いた行）
struct TmuxRow {
    debug: String,
    ja: String,
    en: String,
    old: String,
    at: String,
}

/// tmux の断りの見本と #2365 より前の日本語
fn tmux_rows() -> Vec<TmuxRow> {
    let mut rows = Vec::new();
    let mut push = |debug: String, ja: String, en: String, old: String, at: String| {
        rows.push(TmuxRow {
            debug,
            ja,
            en,
            old,
            at,
        });
    };
    let run_at =
        |debug: &str, lang| where_written(TMUX_SRC, TMUX_PATH, "impl TmuxRunError {", debug, lang);
    for (e, old) in [
        (
            TmuxRunError::TimedOut(5),
            "tmux が 5 秒応答しないので打ち切った".to_string(),
        ),
        (
            TmuxRunError::Spawn(TMUX_EACCES.into()),
            format!("tmux を実行できない: {TMUX_EACCES}"),
        ),
    ] {
        let debug = format!("{e:?}");
        let at = run_at(&debug, Lang::En);
        push(debug, e.text_in(Lang::Ja), e.text_in(Lang::En), old, at);
    }
    let action_at =
        |debug: &str, lang| where_written(TMUX_SRC, TMUX_PATH, "impl TmuxAction {", debug, lang);
    for (a, old) in [
        (TmuxAction::KillSession("x".into()), "セッション x の kill"),
        (TmuxAction::KillWindow(4), "window 4 の kill"),
        (TmuxAction::ResizeWindow(9), "window 9 のリサイズ"),
        (TmuxAction::ResetWindowSize(9), "window 9 のサイズ解除"),
        (TmuxAction::SelectWindow(9), "window 9 の選択"),
    ] {
        let debug = format!("{a:?}");
        let at = action_at(&debug, Lang::En);
        push(
            debug,
            a.text_in(Lang::Ja),
            a.text_in(Lang::En),
            old.to_string(),
            at,
        );
    }
    let cause_at =
        |debug: &str, lang| where_written(TMUX_SRC, TMUX_PATH, "impl TmuxCause {", debug, lang);
    for (c, old) in [
        (
            TmuxCause::NoServer,
            "tmux サーバー（socket: tk）が動いていない",
        ),
        (
            TmuxCause::NoSession,
            "tmux セッション s が socket: tk に無い",
        ),
        (
            TmuxCause::NoWindow,
            "その window が tmux セッション s（socket: tk）に無い",
        ),
        (
            TmuxCause::Unreachable,
            "tmux サーバー（socket: tk）へ接続できない",
        ),
        (
            TmuxCause::Silent,
            "tmux が理由を返さずに失敗した（socket: tk）",
        ),
        (
            TmuxCause::Other(TmuxRunError::Failed(
                "lost server /tmp/tmux-0/x oops".into(),
            )),
            "tmux が失敗した（socket: tk）: lost server <path> oops",
        ),
        (
            TmuxCause::Other(TmuxRunError::TimedOut(5)),
            "tmux が失敗した（socket: tk）: tmux が 5 秒応答しないので打ち切った",
        ),
    ] {
        let debug = format!("{c:?}");
        let at = cause_at(&debug, Lang::En);
        push(
            debug,
            c.text_in(Lang::Ja, Some("tk"), "s"),
            c.text_in(Lang::En, Some("tk"), "s"),
            old.to_string(),
            at,
        );
    }
    let refusal_at =
        |debug: &str, lang| where_written(TMUX_SRC, TMUX_PATH, "impl TmuxRefusal {", debug, lang);
    let nowhere = TmuxRefusal::SessionNowhere {
        session: "mywork".into(),
        backend: "tako".into(),
    };
    let debug = format!("{nowhere:?}");
    let at = refusal_at(&debug, Lang::En);
    push(
        debug,
        nowhere.text_in(Lang::Ja),
        nowhere.text_in(Lang::En),
        format!(
            "tmux セッション mywork が見つからない（既定サーバーと tako バックエンド\
             （socket: tako）のどちらにも無い）{TMUX_FRAME}"
        ),
        at,
    );
    // 生の失敗を包んだ全文（修正前の `friendly_error` と同じ判定・同じ詰め方）
    for (action, socket, session, raw, old) in [
        (
            TmuxAction::KillWindow(4),
            Some("tkrev0909"),
            "tako-02695e295bb1",
            TmuxRunError::Failed(
                "error connecting to /private/tmp/tmux-501/default (No such file or directory)"
                    .into(),
            ),
            format!("window 4 の kill に失敗した: tmux サーバー（socket: tkrev0909）が動いていない{TMUX_FRAME}"),
        ),
        (
            TmuxAction::SelectWindow(9),
            None,
            "mywork",
            TmuxRunError::Failed("can't find window: 9".into()),
            format!("window 9 の選択に失敗した: その window が tmux セッション mywork（既定サーバー）に無い{TMUX_FRAME}"),
        ),
        (
            TmuxAction::KillSession("x".into()),
            Some("s"),
            "x",
            TmuxRunError::Failed("can't find session: x".into()),
            format!("セッション x の kill に失敗した: tmux セッション x が socket: s に無い{TMUX_FRAME}"),
        ),
        (
            TmuxAction::ResizeWindow(2),
            None,
            "x",
            TmuxRunError::Failed("lost server /tmp/tmux-0/x oops".into()),
            format!("window 2 のリサイズに失敗した: tmux が失敗した（既定サーバー）: lost server <path> oops{TMUX_FRAME}"),
        ),
        (
            TmuxAction::ResetWindowSize(2),
            None,
            "x",
            TmuxRunError::Failed("   ".into()),
            format!("window 2 のサイズ解除に失敗した: tmux が理由を返さずに失敗した（既定サーバー）{TMUX_FRAME}"),
        ),
        (
            TmuxAction::KillSession("x".into()),
            Some("s"),
            "x",
            TmuxRunError::TimedOut(5),
            format!("セッション x の kill に失敗した: tmux が失敗した（socket: s）: tmux が 5 秒応答しないので打ち切った{TMUX_FRAME}"),
        ),
        (
            TmuxAction::KillWindow(1),
            Some("s"),
            "x",
            TmuxRunError::Spawn(TMUX_ENOENT.into()),
            format!("window 1 の kill に失敗した: tmux サーバー（socket: s）へ接続できない{TMUX_FRAME}"),
        ),
        (
            TmuxAction::KillWindow(1),
            Some("s"),
            "x",
            TmuxRunError::Spawn(TMUX_EACCES.into()),
            format!("window 1 の kill に失敗した: tmux が失敗した（socket: s）: tmux を実行できない: {TMUX_EACCES}{TMUX_FRAME}"),
        ),
        (
            TmuxAction::SelectWindow(3),
            Some("s"),
            "x",
            TmuxRunError::Failed("session not found: x".into()),
            format!("window 3 の選択に失敗した: tmux セッション x が socket: s に無い{TMUX_FRAME}"),
        ),
    ] {
        let r = tako_core::tmux::friendly_error(action, socket, session, &raw);
        let debug = format!("{r:?}");
        let at = refusal_at("Failed", Lang::En);
        push(debug, r.text_in(Lang::Ja), r.text_in(Lang::En), old, at);
    }
    rows
}

#[test]
fn tmuxの断りは全バリアントが日英を持ち日本語は2365より前の固定文とバイト一致() {
    covers_every(
        &[
            TmuxRunError::Failed("x".into()),
            TmuxRunError::TimedOut(5),
            TmuxRunError::Spawn("x".into()),
        ],
        tmux_run_index,
        3,
        "TmuxRunError",
    );
    covers_every(
        &[
            TmuxAction::KillSession("x".into()),
            TmuxAction::KillWindow(1),
            TmuxAction::ResizeWindow(1),
            TmuxAction::ResetWindowSize(1),
            TmuxAction::SelectWindow(1),
        ],
        tmux_action_index,
        5,
        "TmuxAction",
    );
    covers_every(
        &[
            TmuxCause::NoServer,
            TmuxCause::NoSession,
            TmuxCause::NoWindow,
            TmuxCause::Unreachable,
            TmuxCause::Silent,
            TmuxCause::Other(TmuxRunError::TimedOut(1)),
        ],
        tmux_cause_index,
        6,
        "TmuxCause",
    );
    covers_every(
        &[
            TmuxRefusal::SessionNowhere {
                session: "x".into(),
                backend: "y".into(),
            },
            tako_core::tmux::friendly_error(
                TmuxAction::KillWindow(1),
                None,
                "x",
                &TmuxRunError::Failed("can't find window: 1".into()),
            ),
        ],
        tmux_refusal_index,
        2,
        "TmuxRefusal",
    );
    let mut failures = Vec::new();
    for TmuxRow {
        debug,
        ja,
        en,
        old,
        at,
    } in tmux_rows()
    {
        let at = |_: Lang| at.clone();
        check_setup_row(&mut failures, &debug, &at, &old, &ja, &en);
        // ソケットのパス・ホームのパスを応答へ出さない（#927 / #1190）
        if en.contains("/private/") || en.contains("/tmp/") {
            failures.push(format!("{debug}: 英語にパスが出る: {en}"));
        }
    }
    // tmux 自身の stderr は外部の出力: 日英とも手を加えずにそのまま
    let raw = TmuxRunError::Failed("can't find session: x".into());
    if raw.text_in(Lang::Ja) != "can't find session: x"
        || raw.text_in(Lang::En) != "can't find session: x"
    {
        failures.push(format!(
            "{}: tmux の stderr に手を加えている",
            where_written(
                TMUX_SRC,
                TMUX_PATH,
                "impl TmuxRunError {",
                "Failed",
                Lang::En
            )
        ));
    }
    for e in [
        TmuxRunError::TimedOut(5),
        TmuxRunError::Spawn(TMUX_EACCES.into()),
        raw,
    ] {
        if e.clone().into_ja() != e.text_in(Lang::Ja) {
            failures.push(format!("{e:?}: into_ja が text_in(Ja) と違う"));
        }
    }
    report_all(failures);
}

#[test]
fn 打鍵と初期化オプションとレジストリとconfig_yamlとエージェント一覧の断りは全バリアントが日英を持ち日本語は2365より前とバイト一致(
) {
    let mut failures = Vec::new();

    let types = [
        (
            TypeRefusal::Empty,
            "command=type には打つ文字（text）が要る".to_string(),
        ),
        (
            TypeRefusal::TooLong(1001),
            "command=type は 1 回 1000 文字まで（1001 文字）。\
             長い本文は tako edit replace-range（MCP は tako_preview_edit_range）で入れる"
                .to_string(),
        ),
    ];
    covers_every(
        &types.iter().map(|(r, _)| r.clone()).collect::<Vec<_>>(),
        type_refusal_index,
        2,
        "TypeRefusal",
    );
    for (r, old) in &types {
        let debug = format!("{r:?}");
        let at = |lang| {
            where_written(
                EDITOR_KEYS_SRC,
                EDITOR_KEYS_PATH,
                "impl TypeRefusal {",
                &debug,
                lang,
            )
        };
        check_setup_row(
            &mut failures,
            &debug,
            &at,
            old,
            &r.text_in(Lang::Ja),
            &r.text_in(Lang::En),
        );
    }

    let options = [
        (
            OptionRefusal::KeyShape("bad key".into()),
            "キーの形が不正: \"bad key\"（ドット区切りの経路。例: cargo.targetDir）".to_string(),
        ),
        // CLI の `--set` の読み取り（`parse_assignment`。#2365 の続きで型へ）
        (
            OptionRefusal::NotAssignment("cargo.targetDir".into()),
            "--set は KEY=VALUE の形: \"cargo.targetDir\"（例: cargo.targetDir=false）".to_string(),
        ),
    ];
    covers_every(
        &options.iter().map(|(r, _)| r.clone()).collect::<Vec<_>>(),
        option_refusal_index,
        2,
        "OptionRefusal",
    );
    for (r, old) in &options {
        let debug = format!("{r:?}");
        let at = |lang| {
            where_written(
                INIT_OPTIONS_SRC,
                INIT_OPTIONS_PATH,
                "impl OptionRefusal {",
                &debug,
                lang,
            )
        };
        check_setup_row(
            &mut failures,
            &debug,
            &at,
            old,
            &r.text_in(Lang::Ja),
            &r.text_in(Lang::En),
        );
    }

    let yaml = YamlReason::Located {
        kind: YamlProblem::Syntax,
        at: Some((2, 1)),
    };
    let registry = [
        (
            RegistryError::HomeUnresolved,
            "ホームディレクトリが取得できない".to_string(),
        ),
        (
            RegistryError::Read(TMUX_EACCES.into()),
            format!("workers.yaml の読み取りに失敗: {TMUX_EACCES}"),
        ),
        (
            RegistryError::Parse(yaml.clone()),
            format!("workers.yaml のパースに失敗: {}", yaml.text_in(Lang::Ja)),
        ),
        (
            RegistryError::NotFound("nosuch".into()),
            "worker 'nosuch' がレジストリに見つからない（tako orchestrator workers で確認）"
                .to_string(),
        ),
        (
            RegistryError::Ambiguous {
                id: "1".into(),
                candidates: vec!["10".into(), "11".into()],
            },
            "worker '1' の候補が 2 件ある（完全な ID を指定）: 10, 11".to_string(),
        ),
    ];
    covers_every(
        &registry.iter().map(|(e, _)| e.clone()).collect::<Vec<_>>(),
        registry_error_index,
        5,
        "RegistryError",
    );
    for (e, old) in &registry {
        let debug = format!("{e:?}");
        let at = |lang| {
            where_written(
                REGISTRY_SRC,
                REGISTRY_PATH,
                "impl RegistryError {",
                &debug,
                lang,
            )
        };
        check_setup_row(
            &mut failures,
            &debug,
            &at,
            old,
            &e.text_in(Lang::Ja),
            &e.text_in(Lang::En),
        );
        if e.clone().into_ja() != e.text_in(Lang::Ja) {
            failures.push(format!("{debug}: into_ja が text_in(Ja) と違う"));
        }
    }

    let write = WriteError::TmpWrite {
        path: "/x/config.yaml.tmp".into(),
        error: TMUX_EACCES.into(),
    };
    let configs = [
        (
            SetupConfigError::Load(Sr::ConfigHomeUnresolved),
            Sr::ConfigHomeUnresolved.text_in(Lang::Ja),
        ),
        (
            SetupConfigError::Lock(LockError::CreateDir(TMUX_EACCES.into())),
            format!("ディレクトリの作成に失敗: {TMUX_EACCES}"),
        ),
        (
            SetupConfigError::Serialize("bad".into()),
            "YAML のシリアライズに失敗: bad".to_string(),
        ),
        (
            SetupConfigError::Write(write.clone()),
            write.text_in(Lang::Ja),
        ),
    ];
    covers_every(
        &configs.iter().map(|(e, _)| e.clone()).collect::<Vec<_>>(),
        setup_config_index,
        4,
        "SetupConfigError",
    );
    for (e, old) in &configs {
        let debug = format!("{e:?}");
        let at = |lang| {
            where_written(
                SETUP_SRC,
                SETUP_PATH,
                "impl SetupConfigError {",
                &debug,
                lang,
            )
        };
        check_setup_row(
            &mut failures,
            &debug,
            &at,
            old,
            &e.text_in(Lang::Ja),
            &e.text_in(Lang::En),
        );
        if e.clone().into_ja() != e.text_in(Lang::Ja) {
            failures.push(format!("{debug}: into_ja が text_in(Ja) と違う"));
        }
    }

    let agents = [
        (
            AgentScanError::ScanFailed,
            "claude agents --json の実行に失敗（claude CLI が見つからないか異常終了）".to_string(),
        ),
        (
            AgentScanError::NotUtf8("invalid utf-8 sequence of 1 bytes from index 0".into()),
            "出力が UTF-8 でない: invalid utf-8 sequence of 1 bytes from index 0".to_string(),
        ),
        (
            AgentScanError::NotJson("expected value at line 1 column 1".into()),
            "JSON パースエラー: expected value at line 1 column 1".to_string(),
        ),
        (
            AgentScanError::NotArray,
            "claude agents --json の出力が配列でない".to_string(),
        ),
    ];
    covers_every(
        &agents.iter().map(|(e, _)| e.clone()).collect::<Vec<_>>(),
        agent_scan_index,
        4,
        "AgentScanError",
    );
    for (e, old) in &agents {
        let debug = format!("{e:?}");
        let at = |lang| {
            where_written(
                AGENTS_SRC,
                AGENTS_PATH,
                "impl AgentScanError {",
                &debug,
                lang,
            )
        };
        check_setup_row(
            &mut failures,
            &debug,
            &at,
            old,
            &e.text_in(Lang::Ja),
            &e.text_in(Lang::En),
        );
        if e.clone().into_ja() != e.text_in(Lang::Ja) {
            failures.push(format!("{debug}: into_ja が text_in(Ja) と違う"));
        }
    }
    report_all(failures);
}

/// 型の口の本体（断りの文は上の型にだけ置く）と、そこが呼んではならない日本語の口
/// （`String` を返す従来の口・型を日本語の文へ戻す `into_ja` / `Lang::Ja`）
const TMUX_GIT_SCOPES: &[(&str, &str, &str, &[&str])] = &[
    (
        TMUX_PATH,
        TMUX_SRC,
        "fn run_bounded(",
        &["into_ja", "Lang::Ja"],
    ),
    (
        TMUX_PATH,
        TMUX_SRC,
        "pub fn kill_session(",
        &["run_tmux(", "into_ja", "Lang::Ja"],
    ),
    (
        TMUX_PATH,
        TMUX_SRC,
        "pub fn kill_window(",
        &["run_tmux(", "into_ja", "Lang::Ja"],
    ),
    (
        TMUX_PATH,
        TMUX_SRC,
        "pub fn resize_window(",
        &["run_tmux(", "into_ja", "Lang::Ja"],
    ),
    (
        TMUX_PATH,
        TMUX_SRC,
        "pub fn reset_window_size(",
        &["run_tmux(", "into_ja", "Lang::Ja"],
    ),
    (
        TMUX_PATH,
        TMUX_SRC,
        "pub fn select_window(",
        &["run_tmux(", "into_ja", "Lang::Ja"],
    ),
    (
        TMUX_PATH,
        TMUX_SRC,
        "pub(crate) fn resolve_session_socket_with(",
        &["into_ja", "Lang::Ja"],
    ),
    (
        TMUX_PATH,
        TMUX_SRC,
        "pub fn friendly_error(",
        &["into_ja", "Lang::Ja"],
    ),
    (
        MOUSE_FORWARD_PATH,
        MOUSE_FORWARD_SRC,
        "pub fn click_tmux(",
        &["send_tmux(", "into_ja", "Lang::Ja"],
    ),
    (
        EDITOR_KEYS_PATH,
        EDITOR_KEYS_SRC,
        "    pub fn typed(",
        &["into_ja", "Lang::Ja"],
    ),
    (
        INIT_OPTIONS_PATH,
        INIT_OPTIONS_SRC,
        "pub fn validate_key(",
        &["into_ja", "Lang::Ja"],
    ),
    (
        INIT_OPTIONS_PATH,
        INIT_OPTIONS_SRC,
        "pub fn apply(",
        &["into_ja", "Lang::Ja"],
    ),
    (
        INIT_OPTIONS_PATH,
        INIT_OPTIONS_SRC,
        "pub fn parse_assignment(",
        &["into_ja", "Lang::Ja"],
    ),
    (
        REGISTRY_PATH,
        REGISTRY_SRC,
        "    pub fn load_from_typed(",
        &["load_from(", "Self::parse(", "into_ja", "Lang::Ja"],
    ),
    (
        REGISTRY_PATH,
        REGISTRY_SRC,
        "    pub fn load_typed(",
        &["load_from(", "into_ja", "Lang::Ja"],
    ),
    (
        REGISTRY_PATH,
        REGISTRY_SRC,
        "    pub fn resolve_typed(",
        &["into_ja", "Lang::Ja"],
    ),
    (
        SETUP_PATH,
        SETUP_SRC,
        "pub fn mutate_config_at_typed<",
        &[
            "load_config_from(",
            "lock_exclusive(",
            "atomic_write_with_backup(",
            "into_ja",
            "Lang::Ja",
        ],
    ),
    (
        SETUP_PATH,
        SETUP_SRC,
        "pub fn mutate_config_typed<",
        &[
            "config_yaml_path(",
            "mutate_config_at(",
            "into_ja",
            "Lang::Ja",
        ],
    ),
    (
        AGENTS_PATH,
        AGENTS_SRC,
        "pub fn list_agents_scoped_typed(",
        &["into_ja", "Lang::Ja"],
    ),
    (
        AGENTS_PATH,
        AGENTS_SRC,
        "pub fn list_agents_with_panes_typed(",
        &[
            "list_agents_with_freshness(",
            "list_agents_scoped(",
            "into_ja",
            "Lang::Ja",
        ],
    ),
];

/// 走査範囲の中で日本語の口を呼んで断りに載せている行（断りを捨てる文は見ない）
fn ja_inner_calls<'a>(lines: &[(usize, &str)], calls: &[&'a str]) -> Vec<(usize, &'a str, String)> {
    let mut out = Vec::new();
    for (i, (line, code)) in lines.iter().enumerate() {
        let code_part = code.split("//").next().unwrap_or("");
        if code.trim_start().starts_with("//") {
            continue;
        }
        if let Some(call) = calls.iter().find(|c| code_part.contains(*c)) {
            if !statement_discards_error(lines, i) {
                out.push((*line, *call, code.trim().to_string()));
            }
        }
    }
    out
}

#[test]
fn tmuxと打鍵とレジストリほかの型の口に日本語の固定文が無く日本語の口を呼ばない() {
    let mut failures = Vec::new();
    for (path, src, head, calls) in TMUX_GIT_SCOPES {
        let Some(lines) = front_scope_lines(src, Some(head)) else {
            failures.push(format!(
                "{path}: 走査の範囲 `{}` が見つからない（改名で番犬が空振りする。TMUX_GIT_SCOPES を直す）",
                head.trim()
            ));
            continue;
        };
        for (line, text) in refusal_japanese(&lines) {
            failures.push(format!(
                "{path}:{line}: 型の口の断りに日本語の固定文がある = 英語表示にもそのまま出る \
                 （型へバリアントを足し、日英の対を text_in に書く）: {text}"
            ));
        }
        for (line, call, code) in ja_inner_calls(&lines, calls) {
            failures.push(format!(
                "{path}:{line}: 型の口が日本語の口 `{call}` を呼んでいる = 英語表示でも中身だけ \
                 日本語で混ざる（型の口を呼ぶ）: {code}"
            ));
        }
    }
    report_all(failures);
}

/// dispatch の口（tmux の 5 つの本体・worker の解決と一覧・配置の設定・エージェント一覧・初期化オプション）が
/// 呼んではならない日本語の口と、型を日本語の文へ戻す呼び出し
const JA_DISPATCH_CALLS: [&str; 7] = [
    "WorkerRegistry::load()",
    "reg.resolve(",
    "setup::mutate_config(",
    "setup::load_config()",
    "agents::list_agents_with_panes(",
    "into_ja",
    "Lang::Ja",
];

const TMUX_DISPATCH_HEADS: [&str; 10] = [
    "fn tmux_error(",
    "fn tmux_kill_reply(",
    "fn tmux_resize_reply(",
    "fn tmux_select_window_reply(",
    "fn compute_tmux_open_lookup(",
    "fn pane_click_tmux_reply(",
    "fn resolve_worker_query(",
    "fn finish_workers_list(",
    "fn dispatch_orchestrator_layout(",
    "fn remote_agents_reply(",
];

#[test]
fn dispatchのtmuxとworkerの解決と配置の設定とエージェント一覧の口は日本語の口を呼ばない() {
    let mut failures = Vec::new();
    for head in TMUX_DISPATCH_HEADS
        .iter()
        .copied()
        .chain(["pub fn lsp_server_action("])
    {
        let Some(lines) = front_scope_lines(DISPATCH_SRC, Some(head)) else {
            failures.push(format!(
                "{DISPATCH_PATH}: 走査の範囲 `{head}` が見つからない（改名で番犬が空振りする。TMUX_DISPATCH_HEADS を直す）"
            ));
            continue;
        };
        for (line, call, code) in ja_inner_calls(&lines, &JA_DISPATCH_CALLS) {
            failures.push(format!(
                "{DISPATCH_PATH}:{line}: dispatch が日本語の口 `{call}` の断りを載せている = 英語表示でも \
                 中身だけ日本語で混ざる（型の口を呼んで表示言語の文で載せる）: {code}"
            ));
        }
        for (line, text) in japanese_outside(&lines, &["unreachable!(", ".expect(", "eprintln!("]) {
            failures.push(format!(
                "{DISPATCH_PATH}:{line}: dispatch の断りに日本語の固定文がある = 英語表示にもそのまま出る \
                 （tako-core の型 / Reason へ寄せる）: {text}"
            ));
        }
    }
    // エディタへの打鍵（`edit type`）の腕: 型を日本語の文へ戻さない
    let lines: Vec<(usize, &str)> = DISPATCH_SRC
        .lines()
        .enumerate()
        .map(|(i, l)| (i + 1, l))
        .collect();
    match lines
        .iter()
        .position(|(_, l)| l.contains("EditorCommand::typed("))
    {
        None => failures.push(format!(
            "{DISPATCH_PATH}: `EditorCommand::typed(` が見つからない（改名で番犬が空振りする）"
        )),
        Some(at) => {
            for (line, code) in &lines[at..(at + 3).min(lines.len())] {
                if code.contains("into_ja") || code.contains("Lang::Ja") {
                    failures.push(format!(
                        "{DISPATCH_PATH}:{line}: 打鍵の断りを日本語の文へ戻している: {}",
                        code.trim()
                    ));
                }
            }
        }
    }
    report_all(failures);
}

/// 番犬自身の検査: 型の口へ書き戻した日本語の固定文と日本語の口の呼び出しを名指し、
/// 断りを捨てる文・コメント・型の口（`*_typed`）は見逃す
#[test]
fn tmuxとレジストリほかの番犬の境界() {
    let src = r#"pub fn kill_session(socket: Option<&str>, name: &str) -> Result<(), TmuxRunError> {
    // 断りは表示言語（コメントの日本語は見ない）
    let _ = run_tmux(socket, &["has-session"]).ok();
    run_tmux_typed(socket, &["kill-session"]).map(|_| ())?;
    run_tmux(socket, &["kill-session"]).map(|_| ())?;
    Err(format!("tmux セッション {name} が無い"))
}
fn next() {
    let _ = "隣の関数（範囲の外）";
}
"#;
    let lines = front_scope_lines(src, Some("pub fn kill_session(")).expect("頭を引ける");
    let ja: Vec<usize> = refusal_japanese(&lines)
        .into_iter()
        .map(|(l, _)| l)
        .collect();
    assert_eq!(
        ja,
        vec![6],
        "断りの固定文だけを名指し、コメントと隣は見逃す"
    );
    let calls: Vec<(usize, &str)> = ja_inner_calls(&lines, &["run_tmux(", "into_ja"])
        .into_iter()
        .map(|(l, c, _)| (l, c))
        .collect();
    assert_eq!(
        calls,
        vec![(5, "run_tmux(")],
        "日本語の口だけを名指し、捨てる文と型の口（*_typed）は見逃す"
    );
}

// ---- #2365 の続き: AI 系設定の共有（`tako config` / MCP `tako_config_share`）と CLI の手元の処理
// （`tako orchestrator watch --worker`・`tako lsp options --set` の読み取り・`tako remote agents`）----
//
// 修正前は dispatch の `dispatch_config_share` が `config_share`（`mod.rs` / `portable.rs` / `guard.rs`）の
// `Err(String)`（日本語の固定文）を素通しし、CLI の手元の 3 か所は日本語の口（`WorkerRegistry::load` /
// `resolve`・`parse_assignment`・`list_agents_with_panes`）と枠の固定文で断っていた。ここでは
// `ShareRefusal` / `GitError` の表（全バリアントが日英・日本語は #2365 より前の固定文とバイト一致）と、
// 型の口の本体・dispatch・CLI の口に日本語の固定文と日本語の口の呼び出しが無いことを `file:line` で名指す

use tako_control::config_share::guard::Finding;
use tako_control::config_share::{GitError as ShareGitError, ShareRefusal};

const CONFIG_SHARE_SRC: &str = include_str!("../src/config_share/mod.rs");
const CONFIG_SHARE_PATH: &str = "crates/tako-control/src/config_share/mod.rs";
const PORTABLE_SRC: &str = include_str!("../src/config_share/portable.rs");
const PORTABLE_PATH: &str = "crates/tako-control/src/config_share/portable.rs";
const SHARE_REFUSAL_SRC: &str = include_str!("../src/config_share/refusal.rs");
const SHARE_REFUSAL_PATH: &str = "crates/tako-control/src/config_share/refusal.rs";

fn share_git_index(e: &ShareGitError) -> usize {
    match e {
        ShareGitError::Spawn { .. } => 0,
        ShareGitError::Failed { .. } => 1,
    }
}

fn share_refusal_index(r: &ShareRefusal) -> usize {
    match r {
        ShareRefusal::DataDirUnresolved => 0,
        ShareRefusal::HomeUnresolved => 1,
        ShareRefusal::CwdUnresolved(_) => 2,
        ShareRefusal::StateRead { .. } => 3,
        ShareRefusal::StateParse { .. } => 4,
        ShareRefusal::StateSerialize(_) => 5,
        ShareRefusal::StateRemove(_) => 6,
        ShareRefusal::Write(_) => 7,
        ShareRefusal::NotLinked => 8,
        ShareRefusal::LinkedNotGit(_) => 9,
        ShareRefusal::Git(_) => 10,
        ShareRefusal::CommitNoIdent(_) => 11,
        ShareRefusal::PullDiverged { .. } => 12,
        ShareRefusal::FileUnreadable { .. } => 13,
        ShareRefusal::YamlParse(_) => 14,
        ShareRefusal::YamlEmit(_) => 15,
        ShareRefusal::JsonParse(_) => 16,
        ShareRefusal::JsonEmit(_) => 17,
        ShareRefusal::SecretsFound(_) => 18,
        ShareRefusal::InitNotEmpty(_) => 19,
        ShareRefusal::CreateDir(_) => 20,
        ShareRefusal::LinkTargetEmpty => 21,
        ShareRefusal::CloneDestNotEmpty(_) => 22,
        ShareRefusal::CloneParentUnresolved => 23,
        ShareRefusal::DirNotFound(_) => 24,
        ShareRefusal::LinkNotGit(_) => 25,
        ShareRefusal::CreateDirAt { .. } => 26,
        ShareRefusal::WriteFailed { .. } => 27,
        ShareRefusal::RemoveFailed { .. } => 28,
        ShareRefusal::ManifestSerialize(_) => 29,
        ShareRefusal::ManifestWrite(_) => 30,
        ShareRefusal::ReadmeWrite(_) => 31,
        ShareRefusal::GitignoreWrite(_) => 32,
        ShareRefusal::RelativePath(_) => 33,
    }
}
const SHARE_REFUSAL_VARIANTS: usize = 34;

const SHARE_EACCES: &str = "Permission denied (os error 13)";
const SHARE_REPO: &str = "/tmp/t2365/tako-config-sync";
const SHARE_STATE: &str = "/tmp/t2365/data/config-share.json";

fn share_git_failed() -> ShareGitError {
    ShareGitError::Failed {
        args: "pull --ff-only".into(),
        stderr: "fatal: '/tmp/t2365/nope.git' does not appear to be a git repository".into(),
    }
}

fn share_git_commit() -> ShareGitError {
    ShareGitError::Failed {
        args: "commit -m x".into(),
        stderr: "Author identity unknown\n\n*** Please tell me who you are.".into(),
    }
}

/// `config_share::GitError` の見本と #2365 より前の文（`config_share::git` の固定文を見本の値で展開したもの）
fn share_git_table() -> Vec<(ShareGitError, String)> {
    vec![
        (
            ShareGitError::Spawn {
                args: "init".into(),
                error: "No such file or directory (os error 2)".into(),
            },
            "git の実行に失敗 (init): No such file or directory (os error 2)".to_string(),
        ),
        (
            share_git_failed(),
            "git pull --ff-only が失敗しました:\n\
             fatal: '/tmp/t2365/nope.git' does not appear to be a git repository"
                .to_string(),
        ),
    ]
}

/// `ShareRefusal` の見本と #2365 より前の文（`config_share` / `portable` / `guard` の固定文を見本の値で
/// 展開したもの。値は ASCII = 英語側の検査で値の日本語を拾わない）
fn share_refusal_table() -> Vec<(ShareRefusal, String)> {
    vec![
        (
            ShareRefusal::DataDirUnresolved,
            "データディレクトリを解決できません".into(),
        ),
        (
            ShareRefusal::HomeUnresolved,
            "ホームディレクトリを解決できません（$HOME 未設定）".into(),
        ),
        (
            ShareRefusal::CwdUnresolved("No such file or directory (os error 2)".into()),
            "カレントディレクトリを解決できません: No such file or directory (os error 2)".into(),
        ),
        (
            ShareRefusal::StateRead {
                path: SHARE_STATE.into(),
                error: SHARE_EACCES.into(),
            },
            format!("配線状態の読み取りに失敗 ({SHARE_STATE}): {SHARE_EACCES}"),
        ),
        (
            ShareRefusal::StateParse {
                path: SHARE_STATE.into(),
                reason: JsonReason::Located {
                    kind: JsonProblem::Syntax,
                    line: 1,
                    column: 2,
                },
            },
            format!("配線状態のパースに失敗 ({SHARE_STATE}): JSON の構文が壊れている（1 行 2 列）"),
        ),
        (
            ShareRefusal::StateSerialize("key must be a string".into()),
            "配線状態のシリアライズに失敗: key must be a string".into(),
        ),
        (
            ShareRefusal::StateRemove(SHARE_EACCES.into()),
            format!("配線状態の削除に失敗: {SHARE_EACCES}"),
        ),
        (
            ShareRefusal::Write(WriteError::TmpWrite {
                path: "/tmp/t2365/data/config-share.json.tmp.1.0".into(),
                error: SHARE_EACCES.into(),
            }),
            format!(
                "一時ファイルの書き込みに失敗 (/tmp/t2365/data/config-share.json.tmp.1.0): {SHARE_EACCES}"
            ),
        ),
        (
            ShareRefusal::NotLinked,
            "設定共有が未配線です。`tako config init` で新規リポジトリを作るか、\n\
             `tako config link <パス|URL>` で既存リポジトリに繋いでください"
                .into(),
        ),
        (
            ShareRefusal::LinkedNotGit(SHARE_REPO.into()),
            format!(
                "配線先が git リポジトリではありません: {SHARE_REPO}\n\
                 `tako config link <パス|URL>` で繋ぎ直してください"
            ),
        ),
        (
            ShareRefusal::Git(share_git_failed()),
            "git pull --ff-only が失敗しました:\n\
             fatal: '/tmp/t2365/nope.git' does not appear to be a git repository"
                .into(),
        ),
        (
            ShareRefusal::CommitNoIdent(share_git_commit()),
            "git commit -m x が失敗しました:\nAuthor identity unknown\n\n*** Please tell me who you are.\
             \n\nこのデバイスに git の名前が未設定です。次を実行してから再試行してください:\n  \
             git config --global user.name \"あなたの名前\"\n  \
             git config --global user.email \"you@example.com\""
                .into(),
        ),
        (
            ShareRefusal::PullDiverged {
                git: share_git_failed(),
                repo: SHARE_REPO.into(),
            },
            format!(
                "git pull --ff-only が失敗しました:\n\
                 fatal: '/tmp/t2365/nope.git' does not appear to be a git repository\n\n\
                 両方のデバイスで同じ設定を変更した可能性があります。次のどちらかで解決してください:\n\
                 1. 共有リポジトリで解決する:\n   \
                    cd {SHARE_REPO} && git pull --rebase   # 競合したら中身を直して git rebase --continue\n\
                 2. このデバイスの内容を正とする:\n   \
                    cd {SHARE_REPO} && git rebase --abort（実行中なら）→ tako config push\n\
                 解決後にもう一度 `tako config pull` を実行してください"
            ),
        ),
        (
            ShareRefusal::FileUnreadable {
                path: "tako/orchestrator/accounts.yaml".into(),
                error: SHARE_EACCES.into(),
            },
            format!("読み取りに失敗 (tako/orchestrator/accounts.yaml): {SHARE_EACCES}"),
        ),
        (
            ShareRefusal::YamlParse(YamlReason::Located {
                kind: YamlProblem::Syntax,
                at: Some((2, 1)),
            }),
            "YAML のパースに失敗: YAML の構文が壊れている（2 行 1 列）".into(),
        ),
        (
            ShareRefusal::YamlEmit("infinite recursion".into()),
            "YAML の出力に失敗: infinite recursion".into(),
        ),
        (
            ShareRefusal::JsonParse(JsonReason::Located {
                kind: JsonProblem::Eof,
                line: 3,
                column: 1,
            }),
            "JSON のパースに失敗: JSON が途中で切れている（3 行 1 列）".into(),
        ),
        (
            ShareRefusal::JsonEmit("key must be a string".into()),
            "JSON の出力に失敗: key must be a string".into(),
        ),
        (
            ShareRefusal::SecretsFound(vec![
                Finding {
                    path: "claude/CLAUDE.md".into(),
                    line: 3,
                    kind: "secret-looking assignment",
                },
                Finding {
                    path: "tako/settings.json".into(),
                    line: 7,
                    kind: "GitHub personal access token",
                },
            ]),
            "秘匿情報らしき内容が共有対象に含まれています。取り除いてから再実行してください:\n  \
             - claude/CLAUDE.md:3 (secret-looking assignment)\n  \
             - tako/settings.json:7 (GitHub personal access token)"
                .into(),
        ),
        (
            ShareRefusal::InitNotEmpty(SHARE_REPO.into()),
            format!(
                "{SHARE_REPO} は空でないディレクトリで、git リポジトリでもありません。\n\
                 別の場所を --path で指定するか、そこで git init してから `tako config link` してください"
            ),
        ),
        (
            ShareRefusal::CreateDir("Not a directory (os error 20)".into()),
            "ディレクトリの作成に失敗: Not a directory (os error 20)".into(),
        ),
        (
            ShareRefusal::LinkTargetEmpty,
            "リポジトリのパスまたは URL を指定してください".into(),
        ),
        (
            ShareRefusal::CloneDestNotEmpty(SHARE_REPO.into()),
            format!("clone 先 {SHARE_REPO} が空ではありません。--path で別の場所を指定してください"),
        ),
        (
            ShareRefusal::CloneParentUnresolved,
            "clone 先の親ディレクトリを解決できません".into(),
        ),
        (
            ShareRefusal::DirNotFound(SHARE_REPO.into()),
            format!("ディレクトリが見つかりません: {SHARE_REPO}"),
        ),
        (
            ShareRefusal::LinkNotGit(SHARE_REPO.into()),
            format!(
                "{SHARE_REPO} は git リポジトリではありません。\n\
                 新規に作るなら `tako config init --path {SHARE_REPO}` を使ってください"
            ),
        ),
        (
            ShareRefusal::CreateDirAt {
                path: format!("{SHARE_REPO}/tako"),
                error: SHARE_EACCES.into(),
            },
            format!("ディレクトリの作成に失敗 ({SHARE_REPO}/tako): {SHARE_EACCES}"),
        ),
        (
            ShareRefusal::WriteFailed {
                path: format!("{SHARE_REPO}/claude/CLAUDE.md"),
                error: SHARE_EACCES.into(),
            },
            format!("書き込みに失敗 ({SHARE_REPO}/claude/CLAUDE.md): {SHARE_EACCES}"),
        ),
        (
            ShareRefusal::RemoveFailed {
                path: format!("{SHARE_REPO}/claude/old.md"),
                error: SHARE_EACCES.into(),
            },
            format!("削除に失敗 ({SHARE_REPO}/claude/old.md): {SHARE_EACCES}"),
        ),
        (
            ShareRefusal::ManifestSerialize("infinite recursion".into()),
            "manifest の生成に失敗: infinite recursion".into(),
        ),
        (
            ShareRefusal::ManifestWrite("Is a directory (os error 21)".into()),
            "manifest の書き込みに失敗: Is a directory (os error 21)".into(),
        ),
        (
            ShareRefusal::ReadmeWrite(SHARE_EACCES.into()),
            format!("README の書き込みに失敗: {SHARE_EACCES}"),
        ),
        (
            ShareRefusal::GitignoreWrite(SHARE_EACCES.into()),
            format!("gitignore の書き込みに失敗: {SHARE_EACCES}"),
        ),
        // #3084 で足した断り（#2365 より後なので、日本語は足したときの文）
        (
            ShareRefusal::RelativePath("share".into()),
            "相対パス share は使えません。絶対パスか `~/` から始まる形で指定してください".into(),
        ),
    ]
}

#[test]
fn config_shareの断りは全バリアントが日英を持ち日本語は2365より前の固定文とバイト一致() {
    let mut failures = Vec::new();
    let gits = share_git_table();
    covers_every(
        &gits.iter().map(|(e, _)| e.clone()).collect::<Vec<_>>(),
        share_git_index,
        2,
        "config_share::GitError",
    );
    for (e, old) in &gits {
        let debug = format!("{e:?}");
        let at = |lang| {
            where_written(
                SHARE_REFUSAL_SRC,
                SHARE_REFUSAL_PATH,
                "impl GitError {",
                &debug,
                lang,
            )
        };
        check_setup_row(
            &mut failures,
            &debug,
            &at,
            old,
            &e.text_in(Lang::Ja),
            &e.text_in(Lang::En),
        );
    }
    let table = share_refusal_table();
    covers_every(
        &table.iter().map(|(r, _)| r.clone()).collect::<Vec<_>>(),
        share_refusal_index,
        SHARE_REFUSAL_VARIANTS,
        "ShareRefusal",
    );
    for (r, old) in &table {
        let debug = format!("{r:?}");
        let at = |lang| {
            where_written(
                SHARE_REFUSAL_SRC,
                SHARE_REFUSAL_PATH,
                "impl ShareRefusal {",
                &debug,
                lang,
            )
        };
        check_setup_row(
            &mut failures,
            &debug,
            &at,
            old,
            &r.text_in(Lang::Ja),
            &r.text_in(Lang::En),
        );
        // dispatch へ載せる口（`operation`）は表示言語の文をそのまま運ぶ
        let shown = r.clone().operation().text_in(Lang::En);
        if shown != r.to_string() {
            failures.push(format!(
                "{debug}: operation() が表示言語の文と違う（{SHARE_REFUSAL_PATH}）: {shown}"
            ));
        }
    }
    // commit の「名前が未設定」の見分けは git の出力（と引数）だけを見る（枠の日本語に依らない）
    if !share_git_commit().mentions("tell me who you are")
        || share_git_failed().mentions("empty ident")
    {
        failures.push(format!(
            "{SHARE_REFUSAL_PATH}: GitError::mentions が git の出力を見ていない"
        ));
    }
    report_all(failures);
}

/// 型の口の本体（断りの文は `refusal.rs` の型にだけ置く）と、そこが呼んではならない日本語の口
/// （`String` を返す書き出しの口・日本語の serde の理由・型を日本語の文へ戻す `into_ja` / `Lang::Ja`）
const CONFIG_SHARE_SCOPES: &[(&str, &str, &str, &[&str])] = &[
    (
        CONFIG_SHARE_PATH,
        CONFIG_SHARE_SRC,
        "fn data_dir(",
        &["into_ja", "Lang::Ja"],
    ),
    (
        CONFIG_SHARE_PATH,
        CONFIG_SHARE_SRC,
        "fn home_dir(",
        &["into_ja", "Lang::Ja"],
    ),
    (
        CONFIG_SHARE_PATH,
        CONFIG_SHARE_SRC,
        "pub fn load_state(",
        &["json_error_reason(", "json_reason(", "into_ja", "Lang::Ja"],
    ),
    (
        CONFIG_SHARE_PATH,
        CONFIG_SHARE_SRC,
        "fn save_state(",
        &["atomic_write(", "into_ja", "Lang::Ja"],
    ),
    (
        CONFIG_SHARE_PATH,
        CONFIG_SHARE_SRC,
        "fn linked_repo(",
        &["into_ja", "Lang::Ja"],
    ),
    (
        CONFIG_SHARE_PATH,
        CONFIG_SHARE_SRC,
        "fn git(",
        &["into_ja", "Lang::Ja"],
    ),
    (
        CONFIG_SHARE_PATH,
        CONFIG_SHARE_SRC,
        "pub fn export_content(",
        &["into_ja", "Lang::Ja"],
    ),
    (
        CONFIG_SHARE_PATH,
        CONFIG_SHARE_SRC,
        "pub fn import_content(",
        &["into_ja", "Lang::Ja"],
    ),
    (
        CONFIG_SHARE_PATH,
        CONFIG_SHARE_SRC,
        "fn write_manifest(",
        &["into_ja", "Lang::Ja"],
    ),
    (
        CONFIG_SHARE_PATH,
        CONFIG_SHARE_SRC,
        "pub fn init(",
        &["into_ja", "Lang::Ja"],
    ),
    (
        CONFIG_SHARE_PATH,
        CONFIG_SHARE_SRC,
        "pub fn link(",
        &["into_ja", "Lang::Ja"],
    ),
    (
        CONFIG_SHARE_PATH,
        CONFIG_SHARE_SRC,
        "pub fn unlink(",
        &["into_ja", "Lang::Ja"],
    ),
    (
        CONFIG_SHARE_PATH,
        CONFIG_SHARE_SRC,
        "fn expand_path(",
        &["into_ja", "Lang::Ja"],
    ),
    (
        CONFIG_SHARE_PATH,
        CONFIG_SHARE_SRC,
        "pub fn status(",
        &["into_ja", "Lang::Ja"],
    ),
    (
        CONFIG_SHARE_PATH,
        CONFIG_SHARE_SRC,
        "pub fn push(",
        &["guard::describe(", "into_ja", "Lang::Ja"],
    ),
    (
        CONFIG_SHARE_PATH,
        CONFIG_SHARE_SRC,
        "pub fn pull(",
        &["atomic_write_with_backup(", "into_ja", "Lang::Ja"],
    ),
    (
        PORTABLE_PATH,
        PORTABLE_SRC,
        "pub fn strip_local_fields(",
        &[
            "yaml_error_reason(",
            "json_error_reason(",
            "into_ja",
            "Lang::Ja",
        ],
    ),
    (
        PORTABLE_PATH,
        PORTABLE_SRC,
        "pub fn restore_local_fields(",
        &[
            "yaml_error_reason(",
            "json_error_reason(",
            "into_ja",
            "Lang::Ja",
        ],
    ),
];

#[test]
fn config_shareの型の口に日本語の固定文が無く日本語の口を呼ばない() {
    let mut failures = Vec::new();
    for (path, src, head, calls) in CONFIG_SHARE_SCOPES {
        let Some(lines) = front_scope_lines(src, Some(head)) else {
            failures.push(format!(
                "{path}: 走査の範囲 `{}` が見つからない（改名で番犬が空振りする。CONFIG_SHARE_SCOPES を直す）",
                head.trim()
            ));
            continue;
        };
        for (line, text) in refusal_japanese(&lines) {
            failures.push(format!(
                "{path}:{line}: 型の口の断りに日本語の固定文がある = 英語表示にもそのまま出る \
                 （ShareRefusal へバリアントを足し、日英の対を text_in に書く）: {text}"
            ));
        }
        for (line, call, code) in ja_inner_calls(&lines, calls) {
            failures.push(format!(
                "{path}:{line}: 型の口が日本語の口 `{call}` を呼んでいる = 英語表示でも中身だけ \
                 日本語で混ざる（型の口を呼ぶ）: {code}"
            ));
        }
    }
    report_all(failures);
}

/// `head` の行から `end` を含む行の手前まで（関数の一部の枝だけを見る）
fn block_lines<'a>(src: &'a str, head: &str, end: &str) -> Option<Vec<(usize, &'a str)>> {
    let lines: Vec<(usize, &str)> = src.lines().enumerate().map(|(i, l)| (i + 1, l)).collect();
    let start = lines.iter().position(|(_, l)| l.contains(head))?;
    let stop = lines[start + 1..]
        .iter()
        .position(|(_, l)| l.contains(end))
        .map(|at| start + 1 + at)?;
    Some(lines[start..stop].to_vec())
}

/// dispatch の `tako_config_share` の口と CLI の手元の処理（`tako config`・`orchestrator watch --worker`・
/// `lsp options --set`・`remote agents`）が呼んではならない日本語の口と、型を日本語の文へ戻す呼び出し
const JA_SHARE_CLI_CALLS: [&str; 7] = [
    "DispatchError::Operation)",
    "WorkerRegistry::load()",
    "reg.resolve(",
    "list_agents_with_panes(",
    "parse_assignment(item)?",
    "into_ja",
    "Lang::Ja",
];

/// CLI の走査の範囲（関数の頭・枝の頭と終わり・`init_local_lang()` が要るか）
type CliScope = (&'static str, Option<(&'static str, &'static str)>, bool);

#[test]
fn dispatchのconfig_shareとcliの手元の処理は日本語の口を呼ばない() {
    let mut failures = Vec::new();
    // dispatch の口: 断りを型のまま表示言語の文で載せる
    match front_scope_lines(DISPATCH_SRC, Some("pub fn dispatch_config_share(")) {
        None => failures.push(format!(
            "{DISPATCH_PATH}: 走査の範囲 `pub fn dispatch_config_share(` が見つからない"
        )),
        Some(lines) => {
            for (line, call, code) in ja_inner_calls(&lines, &JA_SHARE_CLI_CALLS) {
                failures.push(format!(
                    "{DISPATCH_PATH}:{line}: dispatch が config share の断りを `{call}` で載せている \
                     = 英語表示でも日本語で混ざる（ShareRefusal::operation で載せる）: {code}"
                ));
            }
            if !lines
                .iter()
                .any(|(_, l)| l.contains("ShareRefusal::operation"))
            {
                failures.push(format!(
                    "{DISPATCH_PATH}: dispatch_config_share が断りを ShareRefusal::operation で載せていない"
                ));
            }
        }
    }
    // CLI の手元の処理: 型の口を呼び、呼ぶ前に表示言語を設定から決める
    let cli_scopes: [CliScope; 4] = [
        ("fn config_share_local(", None, false),
        (
            "fn orchestrator_watch(",
            Some((
                "let pane = if let Some(worker_id) = worker {",
                "    } else {",
            )),
            true,
        ),
        ("fn remote_agents(", None, true),
        (
            "fn request(&self) -> Result<Request, String> {",
            Some((
                "Self::Options { name, set, .. } => {",
                "Request::LspServer {",
            )),
            false,
        ),
    ];
    for (head, block, needs_init) in cli_scopes {
        let lines = match block {
            None => front_scope_lines(CLI_MAIN_SRC, Some(head)),
            Some((from, end)) => block_lines(CLI_MAIN_SRC, from, end),
        };
        let Some(lines) = lines else {
            failures.push(format!(
                "{CLI_MAIN_PATH}: 走査の範囲 `{head}` が見つからない（改名で番犬が空振りする）"
            ));
            continue;
        };
        for (line, call, code) in ja_inner_calls(&lines, &JA_SHARE_CLI_CALLS) {
            failures.push(format!(
                "{CLI_MAIN_PATH}:{line}: CLI の手元の処理が日本語の口 `{call}` を呼んでいる \
                 = 英語表示でも断りが日本語で出る: {code}"
            ));
        }
        for (line, text) in japanese_outside(&lines, &["unreachable!(", ".expect(", "eprintln!("]) {
            failures.push(format!(
                "{CLI_MAIN_PATH}:{line}: CLI の手元の処理の断りに日本語の固定文がある: {text}"
            ));
        }
        if needs_init && !lines.iter().any(|(_, l)| l.contains("init_local_lang()")) {
            failures.push(format!(
                "{CLI_MAIN_PATH}: `{head}` が表示言語を設定から決めていない（init_local_lang() を呼ぶ）"
            ));
        }
    }
    report_all(failures);
}

/// 番犬自身の検査: 枝の切り出しは `head` の行から `end` の手前までで、見つからなければ空振りを言う
#[test]
fn config_shareとcliの手元の番犬の境界() {
    let src = "fn f() {\n    let pane = if let Some(w) = worker {\n        a();\n    } else {\n        b();\n    };\n}\n";
    let lines = block_lines(src, "let pane = if let Some(w) = worker {", "    } else {")
        .expect("枝を切り出せる");
    assert_eq!(
        lines.iter().map(|(l, _)| *l).collect::<Vec<_>>(),
        vec![2, 3],
        "枝の頭から else の手前まで"
    );
    assert!(block_lines(src, "無い頭", "    } else {").is_none());
    let calls: Vec<(usize, &str)> = ja_inner_calls(
        &[
            (1, "    result.map_err(DispatchError::Operation)"),
            (
                2,
                "    result.map_err(config_share::ShareRefusal::operation)",
            ),
        ],
        &JA_SHARE_CLI_CALLS,
    )
    .into_iter()
    .map(|(l, c, _)| (l, c))
    .collect();
    assert_eq!(
        calls,
        vec![(1, "DispatchError::Operation)")],
        "素の String を載せる形だけを名指す"
    );
}

// ---- #2365 の続き: GUI 側（git パネル・「このアプリで開く…」・プレビューのリンク・更新の差し替えと再起動・
// 動画・ファイルのクリップボード・Web ビューの親） ----
//
// 修正前は GUI の UI と GUI の口が日本語の `String` の口（`git::commit` ほか・`os_integration::open_url` /
// `open_with_dialog` / `open_new_instance`）を直に呼び、tako-app の他モジュール（`video_player`・
// `webview::detached_parent_error`）と、GUI だけが呼ぶ境界（`platform::file_clipboard::write`・tako-core の
// `bundle_install::replace_bundle_in_place`）が日本語の固定文で断っていたので、英語表示でも git パネル・
// 通知欄・CLI / MCP の応答（`tako_video_*` / `web open` / ファイルのコピーの `os_note` / プレビューのリンク /
// 更新）に日本語が出た。ここでは
// (1) 新しい型（`VideoRefusal` / `ClipboardWriteError` / `BundleError` + `SwapCause`）の表（全バリアントが
//     日英・日本語は #2365 より前の固定文とバイト一致）
// (2) 境界と tako-app の他モジュールの本体の断りの組み立てに日本語の固定文が無いこと
// (3) GUI の呼び手が日本語の口を呼ばず、断りを `Lang::Ja` / `into_ja` で日本語へ戻していないこと
//     （診断 = stderr / persist.log へ日本語で残す呼び出しは見ない）
// を `file:line` で名指す

use tako_control::platform::file_clipboard::ClipboardWriteError;
use tako_control::VideoRefusal;
use tako_core::platform::bundle_install::{BundleError, SwapCause};

const FILE_CLIPBOARD_SRC: &str = include_str!("../src/platform/file_clipboard.rs");
const FILE_CLIPBOARD_PATH: &str = "crates/tako-control/src/platform/file_clipboard.rs";
const BUNDLE_SRC: &str = include_str!("../../tako-core/src/platform/bundle_install.rs");
const BUNDLE_PATH: &str = "crates/tako-core/src/platform/bundle_install.rs";

fn video_refusal_index(r: &VideoRefusal) -> usize {
    match r {
        VideoRefusal::PathNotUtf8 => 0,
        VideoRefusal::NulInString => 1,
        VideoRefusal::ObjcNull { .. } => 2,
        VideoRefusal::UrlUnbuildable => 3,
        VideoRefusal::PlayerItemUnbuildable => 4,
        VideoRefusal::VideoOutputUnbuildable => 5,
        VideoRefusal::PlayerUnbuildable => 6,
        VideoRefusal::LoadFailed => 7,
        VideoRefusal::MacOnly => 8,
    }
}
const VIDEO_REFUSAL_VARIANTS: usize = 9;

fn clipboard_write_index(e: &ClipboardWriteError) -> usize {
    match e {
        ClipboardWriteError::NoFiles => 0,
        ClipboardWriteError::NulInText => 1,
        ClipboardWriteError::NsStringFailed => 2,
        ClipboardWriteError::AppKitUnavailable => 3,
        ClipboardWriteError::PasteboardUnavailable => 4,
        ClipboardWriteError::NulInPath(_) => 5,
        ClipboardWriteError::FileUrlFailed(_) => 6,
        ClipboardWriteError::ItemCreateFailed => 7,
        ClipboardWriteError::ItemWriteFailed => 8,
        ClipboardWriteError::WriteFailed => 9,
        ClipboardWriteError::ClipboardBusy => 10,
        ClipboardWriteError::GlobalAllocFailed => 11,
        ClipboardWriteError::GlobalLockFailed => 12,
        ClipboardWriteError::SetDataFailed(_) => 13,
        ClipboardWriteError::EmptyFailed(_) => 14,
        ClipboardWriteError::Unsupported => 15,
    }
}
const CLIPBOARD_WRITE_VARIANTS: usize = 16;

fn bundle_error_index(e: &BundleError) -> usize {
    match e {
        BundleError::SourceMissing(_) => 0,
        BundleError::DestInvalid(_) => 1,
        BundleError::InstallFailed { .. } => 2,
        BundleError::SwapFailed { .. } => 3,
        BundleError::BackupFailed { .. } => 4,
        BundleError::AsideFailed { .. } => 5,
        BundleError::PlaceFailed { .. } => 6,
        BundleError::ParentMissing(_) => 7,
        BundleError::StagingCreateFailed { .. } => 8,
        BundleError::DittoSpawn(_) => 9,
        BundleError::CopyFailed(_) => 10,
    }
}
const BUNDLE_ERROR_VARIANTS: usize = 11;

fn swap_cause_index(c: &SwapCause) -> usize {
    match c {
        SwapCause::NulInPath => 0,
        SwapCause::Os(_) => 1,
    }
}

const GUI_EPERM: &str = "Operation not permitted (os error 1)";
const GUI_APP: &str = "/Applications/tako.app";

/// `video_player` の見本と #2365 より前の文
fn video_refusal_table() -> Vec<(VideoRefusal, String)> {
    vec![
        (VideoRefusal::PathNotUtf8, "パスが UTF-8 でない".into()),
        (VideoRefusal::NulInString, "CString 変換失敗".into()),
        (
            VideoRefusal::ObjcNull {
                class: "NSString".into(),
                selector: "stringWithUTF8String:".into(),
            },
            "NSString stringWithUTF8String: が null を返した".into(),
        ),
        (VideoRefusal::UrlUnbuildable, "URL を生成できない".into()),
        (
            VideoRefusal::PlayerItemUnbuildable,
            "AVPlayerItem を生成できない".into(),
        ),
        (
            VideoRefusal::VideoOutputUnbuildable,
            "AVPlayerItemVideoOutput を生成できない".into(),
        ),
        (
            VideoRefusal::PlayerUnbuildable,
            "AVPlayer を生成できない".into(),
        ),
        (VideoRefusal::LoadFailed, "動画の読み込みに失敗した".into()),
        (VideoRefusal::MacOnly, "動画再生は macOS でのみ対応".into()),
    ]
}

/// `platform::file_clipboard` の見本と #2365 より前の文（macOS / Windows / その他の実装の固定文）
fn clipboard_write_table() -> Vec<(ClipboardWriteError, String)> {
    let path = "/tmp/t2365/a b.txt";
    let win = "The handle is invalid. (os error 6)";
    vec![
        (ClipboardWriteError::NoFiles, "書くファイルが無い".into()),
        (ClipboardWriteError::NulInText, "NUL を含む文字列".into()),
        (
            ClipboardWriteError::NsStringFailed,
            "NSString を作れない".into(),
        ),
        (
            ClipboardWriteError::AppKitUnavailable,
            "NSPasteboard が使えない（AppKit を読み込めない）".into(),
        ),
        (
            ClipboardWriteError::PasteboardUnavailable,
            "ペーストボードを開けない".into(),
        ),
        (
            ClipboardWriteError::NulInPath(path.into()),
            format!("NUL を含むパス: {path}"),
        ),
        (
            ClipboardWriteError::FileUrlFailed(path.into()),
            format!("ファイルの URL を作れない: {path}"),
        ),
        (
            ClipboardWriteError::ItemCreateFailed,
            "ペーストボードの項目を作れない".into(),
        ),
        (
            ClipboardWriteError::ItemWriteFailed,
            "ペーストボードの項目に書けない".into(),
        ),
        (
            ClipboardWriteError::WriteFailed,
            "ペーストボードへ書けない".into(),
        ),
        (
            ClipboardWriteError::ClipboardBusy,
            "クリップボードを開けない（ほかのアプリが使っている）".into(),
        ),
        (
            ClipboardWriteError::GlobalAllocFailed,
            "GlobalAlloc に失敗".into(),
        ),
        (
            ClipboardWriteError::GlobalLockFailed,
            "GlobalLock に失敗".into(),
        ),
        (
            ClipboardWriteError::SetDataFailed(win.into()),
            format!("SetClipboardData に失敗: {win}"),
        ),
        (
            ClipboardWriteError::EmptyFailed(win.into()),
            format!("クリップボードを空にできない: {win}"),
        ),
        (
            ClipboardWriteError::Unsupported,
            "この OS ではファイルのクリップボードに未対応（tako の中だけで貼れる）".into(),
        ),
    ]
}

/// `bundle_install` の見本と #2365 より前の文（`<dest>` を見本の値で展開したもの）
fn bundle_error_table() -> Vec<(BundleError, String)> {
    let staged = "/tmp/t2365/tako.app";
    let dest = || GUI_APP.to_string();
    let e = || GUI_EPERM.to_string();
    vec![
        (
            BundleError::SourceMissing(staged.into()),
            format!("差し替え元が見つかりません: {staged}"),
        ),
        (
            BundleError::DestInvalid("/".into()),
            "置き場のパスが不正です: /".into(),
        ),
        (
            BundleError::InstallFailed {
                dest: dest(),
                error: e(),
            },
            format!("{GUI_APP} への設置に失敗: {GUI_EPERM}（{GUI_APP} は変更していません）"),
        ),
        (
            BundleError::SwapFailed {
                dest: dest(),
                cause: SwapCause::Os(e()),
            },
            format!("{GUI_APP} の入れ替えに失敗: {GUI_EPERM}（{GUI_APP} は変更していません）"),
        ),
        (
            BundleError::BackupFailed {
                dest: dest(),
                error: e(),
            },
            format!("{GUI_APP} のバックアップに失敗: {GUI_EPERM}"),
        ),
        (
            BundleError::AsideFailed {
                dest: dest(),
                error: e(),
            },
            format!("{GUI_APP} の退避に失敗: {GUI_EPERM}（{GUI_APP} は変更していません）"),
        ),
        (
            BundleError::PlaceFailed {
                dest: dest(),
                error: e(),
            },
            format!("{GUI_APP} への設置に失敗: {GUI_EPERM}"),
        ),
        (
            BundleError::ParentMissing("/".into()),
            "置き場の親ディレクトリが取れません: /".into(),
        ),
        (
            BundleError::StagingCreateFailed {
                parent: "/Applications".into(),
                error: e(),
            },
            format!(
                "作業用ディレクトリの作成に失敗: {GUI_EPERM}（/Applications に書き込めますか）"
            ),
        ),
        (
            BundleError::DittoSpawn("No such file or directory (os error 2)".into()),
            "ditto の実行に失敗: No such file or directory (os error 2)".into(),
        ),
        (
            BundleError::CopyFailed("ditto: /tmp/t2365/x: No space left on device".into()),
            "バンドルの複製に失敗: ditto: /tmp/t2365/x: No space left on device".into(),
        ),
    ]
}

#[test]
fn gui側の動画とクリップボードと差し替えの断りは全バリアントが日英を持ち日本語は2365より前の固定文とバイト一致(
) {
    let mut failures = Vec::new();

    let videos = video_refusal_table();
    covers_every(
        &videos.iter().map(|(r, _)| r.clone()).collect::<Vec<_>>(),
        video_refusal_index,
        VIDEO_REFUSAL_VARIANTS,
        "VideoRefusal",
    );
    for (r, old) in &videos {
        let debug = format!("{r:?}");
        let at = |lang| {
            where_written(
                HOST_REFUSAL_SRC,
                HOST_REFUSAL_PATH,
                "impl VideoRefusal {",
                &debug,
                lang,
            )
        };
        let (ja, en) = (r.text_in(Lang::Ja), r.text_in(Lang::En));
        check_setup_row(&mut failures, &debug, &at, old, &ja, &en);
        // GUI の口は枠を持たずに中身をそのまま載せる（`HostRefusal::VideoOpen`）
        for lang in [Lang::Ja, Lang::En] {
            if HostRefusal::VideoOpen(r.clone()).text_in(lang) != r.text_in(lang) {
                failures.push(format!(
                    "{HOST_REFUSAL_PATH}: HostRefusal::VideoOpen({debug}) が中身と違う文を返す（{lang:?}）"
                ));
            }
        }
    }

    let clips = clipboard_write_table();
    covers_every(
        &clips.iter().map(|(e, _)| e.clone()).collect::<Vec<_>>(),
        clipboard_write_index,
        CLIPBOARD_WRITE_VARIANTS,
        "ClipboardWriteError",
    );
    for (e, old) in &clips {
        let debug = format!("{e:?}");
        let at = |lang| {
            where_written(
                FILE_CLIPBOARD_SRC,
                FILE_CLIPBOARD_PATH,
                "impl ClipboardWriteError {",
                &debug,
                lang,
            )
        };
        let (ja, en) = (e.text_in(Lang::Ja), e.text_in(Lang::En));
        check_setup_row(&mut failures, &debug, &at, old, &ja, &en);
    }

    let bundles = bundle_error_table();
    covers_every(
        &bundles.iter().map(|(e, _)| e.clone()).collect::<Vec<_>>(),
        bundle_error_index,
        BUNDLE_ERROR_VARIANTS,
        "BundleError",
    );
    for (e, old) in &bundles {
        let debug = format!("{e:?}");
        let at = |lang| where_written(BUNDLE_SRC, BUNDLE_PATH, "impl BundleError {", &debug, lang);
        let (ja, en) = (e.text_in(Lang::Ja), e.text_in(Lang::En));
        check_setup_row(&mut failures, &debug, &at, old, &ja, &en);
    }
    // 入れ替えの理由: NUL は tako の文（日英）、OS の理由は io のエラーの文をそのまま
    let causes = [
        (
            SwapCause::NulInPath,
            "パスに NUL が含まれています".to_string(),
        ),
        (SwapCause::Os(GUI_EPERM.into()), GUI_EPERM.to_string()),
    ];
    covers_every(
        &causes.iter().map(|(c, _)| c.clone()).collect::<Vec<_>>(),
        swap_cause_index,
        2,
        "SwapCause",
    );
    for (c, old) in &causes {
        let debug = format!("{c:?}");
        let at = |lang| where_written(BUNDLE_SRC, BUNDLE_PATH, "impl SwapCause {", &debug, lang);
        let (ja, en) = (c.text_in(Lang::Ja), c.text_in(Lang::En));
        if let SwapCause::Os(error) = c {
            if ja != *error || en != *error {
                failures.push(format!(
                    "{}: {debug}: OS の理由に手を加えている\n  ja: {ja}\n  en: {en}",
                    at(Lang::En)
                ));
            }
        } else {
            check_setup_row(&mut failures, &debug, &at, old, &ja, &en);
        }
    }
    report_all(failures);
}

/// 境界と tako-app の他モジュールの本体（断りの組み立てに日本語の固定文を置かない。`None` = 単体テストの
/// 前までの全体 = macOS / Windows / その他の実装をまとめて見る）
const GUI_SIDE_BODIES: &[(&str, Option<&str>)] = &[
    (BUNDLE_PATH, None),
    (FILE_CLIPBOARD_PATH, None),
    ("crates/tako-app/src/video_player.rs", None),
    (
        "crates/tako-app/src/webview.rs",
        Some("pub fn detached_parent_error("),
    ),
];

#[test]
fn gui側の境界とtako_appの他モジュールの断りに日本語の固定文が無い() {
    let mut failures = Vec::new();
    for (path, head) in GUI_SIDE_BODIES {
        let src = read_repo_file(path);
        let Some(lines) = front_scope_lines(&src, *head) else {
            failures.push(format!(
                "{path}: 走査の範囲 `{}` が見つからない（改名で番犬が空振りする。GUI_SIDE_BODIES を直す）",
                head.unwrap_or("（全体）")
            ));
            continue;
        };
        let mut found = refusal_japanese(&lines);
        // 断りを返すだけの関数（`detached_parent_error`）は本体の日本語の固定文すべてを見る
        if head.is_some() {
            found.extend(front_japanese(&lines));
        }
        found.sort();
        found.dedup();
        for (line, text) in found {
            failures.push(format!(
                "{path}:{line}: 断りに日本語の固定文がある = 英語表示にもそのまま出る \
                 （VideoRefusal / ClipboardWriteError / BundleError / HostRefusal へバリアントを足し、\
                 日英の対を text_in に書く）: {text}"
            ));
        }
    }
    report_all(failures);
}

/// `lines` の中で、`tokens` を断りの組み立てに使っている行（`internal` = 診断の出力の呼び出しの中は見ない。
/// 呼び出しが行をまたぐときは閉じ括弧まで外す）。`Lang::Ja` / `into_ja` で断りを日本語へ戻す書き戻しを拾う
fn tokens_outside<'a>(
    lines: &[(usize, &str)],
    tokens: &[&'a str],
    internal: &[&str],
) -> Vec<(usize, &'a str, String)> {
    let mut out = Vec::new();
    let mut internal_depth = 0i32;
    for (line, code) in lines {
        let code_part = code.split("//").next().unwrap_or("");
        if code.trim_start().starts_with("//") {
            continue;
        }
        let first_internal = internal.iter().filter_map(|m| code_part.find(m)).min();
        if internal_depth == 0 {
            if let Some(from) = first_internal {
                let tail = &code_part[from..];
                internal_depth =
                    (tail.matches('(').count() as i32 - tail.matches(')').count() as i32).max(0);
                continue;
            }
        } else {
            internal_depth +=
                code_part.matches('(').count() as i32 - code_part.matches(')').count() as i32;
            internal_depth = internal_depth.max(0);
            continue;
        }
        if let Some(token) = tokens.iter().find(|t| code_part.contains(*t)) {
            out.push((*line, *token, code.trim().to_string()));
        }
    }
    out
}

/// 断りを日本語へ戻す書き方
const JA_WRITEBACK: [&str; 2] = ["Lang::Ja", "into_ja"];

/// GUI の git パネルが呼んではならない日本語の口（`String` を返す従来の口）
const JA_GIT_PANEL_CALLS: [&str; 12] = [
    "git::stage(",
    "git::unstage(",
    "git::commit(",
    "git::pull(",
    "git::push(",
    "git::validate_branch_name(",
    "git::checkout_preview(",
    "git::checkout(",
    "git::create_branch(",
    "git::merge_preview(",
    "git::merge(",
    "git::abort_operation(",
];

/// GUI の呼び手（path, 関数の頭 = `None` は単体テストの前までの全体, 呼んではならない日本語の口）
type GuiCallerScope = (&'static str, Option<&'static str>, &'static [&'static str]);

const GUI_CALLER_SCOPES: &[GuiCallerScope] = &[
    (
        "crates/tako-app/src/right_panel.rs",
        None,
        &JA_GIT_PANEL_CALLS,
    ),
    (
        "crates/tako-app/src/sidebar.rs",
        Some("fn pick_app_and_open("),
        &["open_with_dialog("],
    ),
    (
        "crates/tako-app/src/main.rs",
        Some("    fn follow_preview_md_link("),
        &["os_integration::open_url("],
    ),
    (
        "crates/tako-app/src/main.rs",
        Some("    fn follow_preview_pdf_link("),
        &["os_integration::open_url("],
    ),
    (
        "crates/tako-app/src/main.rs",
        Some("    fn os_file_clipboard_write("),
        &[],
    ),
    (
        "crates/tako-app/src/main.rs",
        Some("    fn ensure_video_player("),
        &[],
    ),
    (
        "crates/tako-app/src/main.rs",
        Some("    fn start_video_player("),
        &[],
    ),
    (
        "crates/tako-app/src/main.rs",
        Some("    fn create_webview("),
        &[],
    ),
    (
        "crates/tako-app/src/main.rs",
        Some("    fn take_webview_build_job("),
        &[],
    ),
    (
        "crates/tako-app/src/webview.rs",
        Some("    fn build_view("),
        &[],
    ),
    (
        "crates/tako-app/src/webview.rs",
        Some("    pub fn focus("),
        &[],
    ),
    (
        "crates/tako-app/src/update_checker.rs",
        Some("fn update_via_zip("),
        &[],
    ),
    (
        "crates/tako-app/src/update_checker.rs",
        Some("pub fn restart_app("),
        &["open_new_instance("],
    ),
];

#[test]
fn gui側の呼び手は日本語の口を呼ばず断りを日本語へ戻さない() {
    let mut failures = Vec::new();
    for (path, head, calls) in GUI_CALLER_SCOPES {
        let src = read_repo_file(path);
        let lines = match head {
            None => front_scope_lines(&src, None),
            Some(head) => item_lines(&src, head),
        };
        let Some(lines) = lines else {
            failures.push(format!(
                "{path}: 走査の範囲 `{}` が見つからない（改名で番犬が空振りする。GUI_CALLER_SCOPES を直す）",
                head.unwrap_or("（全体）")
            ));
            continue;
        };
        for (line, call, code) in ja_inner_calls(&lines, calls) {
            failures.push(format!(
                "{path}:{line}: GUI が日本語の口 `{call}` を呼んでいる = 英語表示でも断りが日本語で出る \
                 （型の口 *_typed を呼ぶ）: {code}"
            ));
        }
        for (line, token, code) in tokens_outside(&lines, &JA_WRITEBACK, &HOST_INTERNAL_CALLS) {
            failures.push(format!(
                "{path}:{line}: GUI が断りを `{token}` で日本語へ戻している = 英語表示でも日本語で出る \
                 （診断の出力の中だけ日本語にしてよい）: {code}"
            ));
        }
    }
    report_all(failures);
}

/// 番犬自身の検査: 書き戻しは診断の出力の外だけを名指し（行をまたぐ `eprintln!` の中は見逃す）、
/// 日本語の口は `*_typed` を見逃す
#[test]
fn gui側の呼び手の番犬の境界() {
    let src = [
        (
            1,
            "        let out = tako_core::git::commit_typed(repo, &m, all);",
        ),
        (
            2,
            "        let out = tako_core::git::commit(repo, &m, all);",
        ),
        (3, "        eprintln!("),
        (4, "            \"失敗: {}\","),
        (5, "            e.text_in(tako_core::i18n::Lang::Ja)"),
        (6, "        );"),
        (7, "        webview_parent_diag(&reason.text_in(Lang::Ja));"),
        (8, "        return Err(reason.text_in(Lang::Ja));"),
        (9, "        // コメントの Lang::Ja は見ない"),
    ];
    let calls: Vec<usize> = ja_inner_calls(&src, &JA_GIT_PANEL_CALLS)
        .into_iter()
        .map(|(l, _, _)| l)
        .collect();
    assert_eq!(calls, vec![2], "日本語の口だけを名指し、型の口は見逃す");
    let writebacks: Vec<usize> = tokens_outside(&src, &JA_WRITEBACK, &HOST_INTERNAL_CALLS)
        .into_iter()
        .map(|(l, _, _)| l)
        .collect();
    assert_eq!(writebacks, vec![8], "診断の出力の外の書き戻しだけを名指す");
}

// ---- #2365 の続き: 応答の注記（`ReplyNote`）と、CLI の手元の断り・同じ出力に並ぶ行 ----
//
// dispatch が `Ok` の応答の値へ載せる注記（`note` / `warnings` / `placement_reason` ほか）と、CLI が手元の
// 処理で断りと同じ出力に並べる行は `ReplyNote`、CLI の手元の断りは `Reason`（上の表）が日英を持つ。ここでは
// (1) `ReplyNote` の全バリアントの日英と、#2365 より前の固定文とのバイト一致（腕の行を名指す）
// (2) 注記を移した dispatch の関数に日本語の固定文が無い・移した旧文が dispatch の本体へ戻っていない
// (3) CLI `main.rs`: 移し終えた関数に日本語の固定文が無い・断り（`Err` / `ok_or` / `map_err` の括弧の中と
//     `error:` の行）に日本語の固定文が無い（まだ移していない関数は [`CLI_REFUSAL_DEFERRED`] に理由つき）
// を見る

use tako_core::ctx_usage::ScreenAgainst;

const REPLY_NOTE_SRC: &str = include_str!("../src/reply_note.rs");
const REPLY_NOTE_PATH: &str = "crates/tako-control/src/reply_note.rs";

use tako_control::worker_mcp::CodexConfigError;

/// `ReplyNote` の通し番号（網羅 match）
fn reply_note_index(n: &ReplyNote) -> usize {
    match n {
        ReplyNote::ChangelogUntracked => 0,
        ReplyNote::DiskDiffDisk(_) => 1,
        ReplyNote::DiskDiffEditing(_) => 2,
        ReplyNote::TreeRemoteRowStays => 3,
        ReplyNote::AutosuggestAppliesTo => 4,
        ReplyNote::AutosuggestNote => 5,
        ReplyNote::ModelsApplyCommand => 6,
        ReplyNote::BatterySettingsOpened => 7,
        ReplyNote::SetupTimedOut => 8,
        ReplyNote::SoloLimitResumeScope => 9,
        ReplyNote::CodexBypassSandboxOff => 10,
        ReplyNote::ProfileRemoteControlBlocked { .. } => 11,
        ReplyNote::AccountsDefaultConfigDir(_) => 12,
        ReplyNote::PolicySameTabNoGuarantee => 13,
        ReplyNote::PolicySameTabNoShrink(_) => 14,
        ReplyNote::PolicySameTabShrink { .. } => 15,
        ReplyNote::SelfProfileDefaulted { .. } => 16,
        ReplyNote::CtxThresholdClamped { .. } => 17,
        ReplyNote::PreviousMasterClosedBySuccessor => 18,
        ReplyNote::PreviousMasterKept => 19,
        ReplyNote::FontFitShort { .. } => 20,
        ReplyNote::FontFitShrunk { .. } => 21,
        ReplyNote::PlacementWindowTooNarrow { .. } => 22,
        ReplyNote::PlacementOverflowTab { .. } => 23,
        ReplyNote::PlacementNewTab { .. } => 24,
        ReplyNote::SpawnRemoteControlBlocked { .. } => 25,
        ReplyNote::ModTurnWithoutDialog(_) => 26,
        ReplyNote::PermissionDialogUnreported { .. } => 27,
        ReplyNote::StalledWithoutChildren => 28,
        ReplyNote::StaleNoBackend => 29,
        ReplyNote::SessionRestartHarness => 30,
        ReplyNote::SessionRestartHandoff => 31,
        ReplyNote::ResumeNoProfileRecord => 32,
        ReplyNote::ResumingWorker { .. } => 33,
        ReplyNote::ErrorLabel => 34,
        ReplyNote::WarningLabel => 35,
        ReplyNote::InfoLabel => 36,
        ReplyNote::TelemetryRecent(_) => 37,
        ReplyNote::TelemetryQueued(_) => 38,
        ReplyNote::TelemetryLog(_) => 39,
        ReplyNote::FdaGranted => 40,
        ReplyNote::FdaNotGranted => 41,
        ReplyNote::FdaDialogMayAppear => 42,
        ReplyNote::FdaHowToGrant => 43,
        ReplyNote::FdaSettingsOpened => 44,
        ReplyNote::RunInteractiveStarted { .. } => 45,
        ReplyNote::RunStarted { .. } => 46,
        ReplyNote::RunSavedBefore(_) => 47,
        ReplyNote::RunWaitBudget(_) => 48,
        ReplyNote::FdaNotApplicable => 49,
        ReplyNote::FdaGrantedDescription => 50,
        ReplyNote::FdaNotGrantedDescription => 51,
        ReplyNote::McpPathMissing(_) => 52,
        ReplyNote::OneMModelWarning { .. } => 53,
        ReplyNote::MasterLaunched(_) => 54,
        ReplyNote::SoloLaunched(_) => 55,
        ReplyNote::LaunchTabNamed { .. } => 56,
        ReplyNote::LaunchNewTab(_) => 57,
        ReplyNote::LaunchInline(_) => 58,
        ReplyNote::LaunchProfile { .. } => 59,
        ReplyNote::LimitResumeOn => 60,
        ReplyNote::WorkerPolicyInherit { .. } => 61,
        ReplyNote::WorkerPolicyInheritNonClaude { .. } => 62,
        ReplyNote::WorkerPolicyFixed { .. } => 63,
        ReplyNote::WorkerPolicyDelegate => 64,
        ReplyNote::ProjectsRestriction(_) => 65,
        ReplyNote::TreeFoldersAdded(_) => 66,
        ReplyNote::SoloMode => 67,
        ReplyNote::MasterAccount { .. } => 68,
        ReplyNote::MasterAccountDefault(_) => 69,
        ReplyNote::RemoteControlEnableHint(_) => 70,
        ReplyNote::SandboxBypassHint(_) => 71,
        ReplyNote::StalePaneIdRemapped { .. } => 72,
        ReplyNote::PaneIdMismatch { .. } => 73,
        ReplyNote::UnsetPaneIdHint => 74,
        ReplyNote::CallerPaneUnknownStale(_) => 75,
        ReplyNote::CallerPaneUnknownUnset => 76,
        ReplyNote::LaunchingInNewTab => 77,
        ReplyNote::SshDetectionNoGui => 78,
        // #2365 の続き: 他モジュールが組む注記（profile_warnings / adopt / ctx の窓 / 会話の再開 / worker の MCP）
        ReplyNote::ProfileProjectUnregistered(_) => 79,
        ReplyNote::ProfileAccountUnregistered { .. } => 80,
        ReplyNote::AdoptGenericTarget(_) => 81,
        ReplyNote::AdoptPromptDiffers { .. } => 82,
        ReplyNote::CtxModDrift { .. } => 83,
        ReplyNote::CtxTranscriptDrift { .. } => 84,
        ReplyNote::ResumeProfileMissing { .. } => 85,
        ReplyNote::ResumeWorkerAccountUnresolved { .. } => 86,
        ReplyNote::ResumeConfigDirPinned(_) => 87,
        ReplyNote::ResumeCodexHomePinned { .. } => 88,
        ReplyNote::McpSettingsUnwritable(_) => 89,
        ReplyNote::McpSettingsNoDataDir => 90,
        ReplyNote::McpKeepMissing(_) => 91,
        ReplyNote::McpSettingsOverridden => 92,
        ReplyNote::McpCodexHomeUnresolved => 93,
        ReplyNote::McpCodexConfigUnreadable(_) => 94,
        ReplyNote::McpCodexKeepMissing(_) => 95,
        ReplyNote::McpCodexNameInexpressible(_) => 96,
        // #2365 の続き: orchestrator の応答の warnings に並ぶ別モジュールの注記（引き継ぎの移行・モデルの食い違い）
        ReplyNote::HandoffMigrationDeferred(_) => 97,
        ReplyNote::HandoffMigrationWriteFailed(_) => 98,
        ReplyNote::HandoffMigrationArchiveFailed(_) => 99,
        ReplyNote::HandoffMigrationMemoKept => 100,
        ReplyNote::ModelMismatch { .. } => 101,
        ReplyNote::WorkerModelMismatch { .. } => 102,
        // #2365 の続き: 引き継ぎの応答のほかの文（移行の 1 行サマリ・運用メモの肥大）と workers の再送コマンド
        ReplyNote::HandoffMigrated { .. } => 103,
        ReplyNote::ProfileMemoOversized { .. } => 104,
        ReplyNote::ResendCommand { .. } => 105,
        // #2365 の続き: CLI の人向けの表示（projects / guide の一覧 / sessions resume / todo show）
        ReplyNote::ProjectsNone => 106,
        ReplyNote::ProjectsAddHint => 107,
        ReplyNote::ProjectWorkerMcp(_) => 108,
        ReplyNote::ProjectAdded { .. } => 109,
        ReplyNote::ProjectProfileCreated(_) => 110,
        ReplyNote::ProjectProfileSkipped(_) => 111,
        ReplyNote::ProjectProfileNoteMissing => 112,
        ReplyNote::ProjectRemoved(_) => 113,
        ReplyNote::ProjectMcpNone => 114,
        ReplyNote::ProjectMcpAdded(_) => 115,
        ReplyNote::ProjectMcpRemoved(_) => 116,
        ReplyNote::ProjectMcpConfigured { .. } => 117,
        ReplyNote::ProjectMcpKept(_) => 118,
        ReplyNote::ProjectMcpDenied(_) => 119,
        ReplyNote::ProjectMcpShadowed(_) => 120,
        ReplyNote::ProjectMcpCodexDenied(_) => 121,
        ReplyNote::ProjectMcpCodexShadowed(_) => 122,
        ReplyNote::GuideCount(_) => 123,
        ReplyNote::GuideRow { .. } => 124,
        ReplyNote::SessionResumed { .. } => 125,
        ReplyNote::TodoAttachment { .. } => 126,
        ReplyNote::TodoCopyText { .. } => 127,
        ReplyNote::TodoLink(_) => 128,
        ReplyNote::TodoResponse { .. } => 129,
        ReplyNote::TodoDelivery { .. } => 130,
        ReplyNote::TodosNone => 131,
        ReplyNote::TodoDue(_) => 132,
        ReplyNote::TodoReplies(_) => 133,
        ReplyNote::TodoOpenCount(_) => 134,
        ReplyNote::TodoExpandedNone => 135,
        ReplyNote::TodoPanelVisible(_) => 136,
        ReplyNote::SessionsNone => 137,
        ReplyNote::SessionNotResumable => 138,
        ReplyNote::SessionsPendingHeader => 139,
        ReplyNote::SessionsListHint => 140,
        ReplyNote::SessionLinkAccount(_) => 141,
        ReplyNote::SessionLinkNone(_) => 142,
        ReplyNote::SessionLinkEnableHint => 143,
        // #2365 の続き: sleep-guard・recover・orchestrator watch の人向けの行
        ReplyNote::SleepGuardSource { .. } => 144,
        ReplyNote::SleepGuardIdleSleep(_) => 145,
        ReplyNote::SleepGuardMode(_) => 146,
        ReplyNote::SleepGuardPower(_) => 147,
        ReplyNote::SleepGuardAcPower(_) => 148,
        ReplyNote::SleepGuardLid(_) => 149,
        ReplyNote::SleepGuardLidUnknown => 150,
        ReplyNote::SleepGuardLidModeSudoers { .. } => 151,
        ReplyNote::SleepGuardLidMode(_) => 152,
        ReplyNote::SleepGuardLidUnsupported => 153,
        ReplyNote::SleepGuardLidApplied(_) => 154,
        ReplyNote::SleepGuardLidPower(_) => 155,
        ReplyNote::SleepGuardBattery { .. } => 156,
        ReplyNote::SleepGuardBatteryUnknown => 157,
        ReplyNote::SleepGuardLidSkip(_) => 158,
        ReplyNote::SleepGuardDisplayOff => 159,
        ReplyNote::SleepGuardSettingsChanged { .. } => 160,
        ReplyNote::LidSudoersSetupStart => 161,
        ReplyNote::LidSudoersSetupContent => 162,
        ReplyNote::LidSudoersPasswordPrompt => 163,
        ReplyNote::LidEnableStart => 164,
        ReplyNote::LidSleepModeSet(_) => 165,
        ReplyNote::LidRemoveHint => 166,
        ReplyNote::RecoverMissing => 167,
        ReplyNote::RecoverAge(_) => 168,
        ReplyNote::RecoverAgeUnknown => 169,
        ReplyNote::RecoverLayoutSummary { .. } => 170,
        ReplyNote::RecoverLayoutUnreadable { .. } => 171,
        ReplyNote::RecoverWipeoutLabel => 172,
        ReplyNote::RecoverWipeouts { .. } => 173,
        ReplyNote::RecoverHowTo { .. } => 174,
        ReplyNote::RecoverRestartNote => 175,
        ReplyNote::RecoverTmuxNote => 176,
        ReplyNote::RecoverGoodNote => 177,
        ReplyNote::RecoverRescuedNote => 178,
        ReplyNote::RecoverCurrentUnreadable(_) => 179,
        ReplyNote::RecoverStashed(_) => 180,
        ReplyNote::RecoverRestored { .. } => 181,
        ReplyNote::RecoverLaunchNote => 182,
        ReplyNote::RecoverMergedHeader(_) => 183,
        ReplyNote::RecoverMergedTab { .. } => 184,
        ReplyNote::RecoverSkippedHeader(_) => 185,
        ReplyNote::RecoverSkippedTab { .. } => 186,
        ReplyNote::RecoverUntrustedMerged(_) => 187,
        ReplyNote::RecoverMergedTotal { .. } => 188,
        ReplyNote::WatchLabelTruncated => 189,
        ReplyNote::WatchNoteUnnumbered => 190,
        ReplyNote::WatchNoteCursorOffscreen => 191,
        ReplyNote::WatchNoteLabelsTruncated => 192,
        ReplyNote::WatchChoicePlaceholder => 193,
        ReplyNote::WatchAgentDeadDetail => 194,
        ReplyNote::WatchResumeUnbuildable => 195,
        // #2365 の続き: CLI の `tako queue`（状況・cancel / start / priority / limits）と `tako usage` の
        // 人向けの表示。調停役が組む文は日本語なら応答の文そのまま（`QueueWaitReason` / `QueueEta` ほか）
        ReplyNote::QueueOfflineNote => 196,
        ReplyNote::QueueUnresponsiveNote(_) => 197,
        ReplyNote::QueueCancelled { .. } => 198,
        ReplyNote::QueueAgentAlreadyStarted(_) => 199,
        ReplyNote::QueueAgentStartNow { .. } => 200,
        ReplyNote::QueueLimits(_) => 201,
        ReplyNote::QueuePriorityFrom { .. } => 202,
        ReplyNote::QueuePanePriorityChanged { .. } => 203,
        ReplyNote::QueueJobPriorityChanged { .. } => 204,
        ReplyNote::QueuePriorityRunningNote(_) => 205,
        ReplyNote::QueueNotArbiter(_) => 206,
        ReplyNote::QueueSectionHead { .. } => 207,
        ReplyNote::QueuePane(_) => 208,
        ReplyNote::QueueMemoryPeak { .. } => 209,
        ReplyNote::QueuePending { .. } => 210,
        ReplyNote::QueueRunningFlags { .. } => 211,
        ReplyNote::QueueRunningRow(_) => 212,
        ReplyNote::QueueWaitingRow(_) => 213,
        ReplyNote::QueueHeadReason(_) => 214,
        ReplyNote::QueueRecent { .. } => 215,
        ReplyNote::QueueGaveUp { .. } => 216,
        ReplyNote::QueueGaveUpWhy(_) => 217,
        ReplyNote::QueueBehindHead(_) => 218,
        ReplyNote::QueueHolder(_) => 219,
        ReplyNote::QueueOwnerExternal(_) => 220,
        ReplyNote::QueueMachineUnavailable(_) => 221,
        ReplyNote::QueueMemoryLine(_) => 222,
        ReplyNote::QueueCpuLine { .. } => 223,
        ReplyNote::QueueHeavyNone => 224,
        ReplyNote::QueueHeavyHeader(_) => 225,
        ReplyNote::QueuePanesHeader => 226,
        ReplyNote::QueuePaneRow { .. } => 227,
        ReplyNote::QueueExternalLine { .. } => 228,
        ReplyNote::QueueScanLine { .. } => 229,
        ReplyNote::QueueLaunchesHead { .. } => 230,
        ReplyNote::QueueLaunchWaitingRow(_) => 231,
        ReplyNote::QueueLaunchStartingRow { .. } => 232,
        ReplyNote::QueueJobserverActive { .. } => 233,
        ReplyNote::QueueJobserverRecount { .. } => 234,
        ReplyNote::QueueJobserverFollower(_) => 235,
        ReplyNote::QueueJobserverOff { .. } => 236,
        ReplyNote::QueueWaitReason { .. } => 237,
        ReplyNote::QueueEta { .. } => 238,
        ReplyNote::QueueStartEta { .. } => 239,
        ReplyNote::UsageIndexBuilt { .. } => 240,
        ReplyNote::UsageHeader => 241,
        ReplyNote::UsageNotRecording(_) => 242,
        ReplyNote::UsageNoObservations => 243,
        ReplyNote::UsageLoginLine { .. } => 244,
        ReplyNote::UsageWindowRest { .. } => 245,
        ReplyNote::UsageAmount { .. } => 246,
        ReplyNote::UsageShareHeadNote { .. } => 247,
        ReplyNote::UsageMoreGroups(_) => 248,
        ReplyNote::UsageNoUsageInPeriod => 249,
        ReplyNote::UsageOutsideLabel => 250,
        ReplyNote::UsageEstimatedLabel => 251,
        ReplyNote::UsageShareUnavailable(_) => 252,
        ReplyNote::UsageShareLine(_) => 253,
        ReplyNote::UsageRecorded { .. } => 254,
        ReplyNote::UsageUnreadableLines(_) => 255,
        ReplyNote::UsageBy(_) => 256,
        ReplyNote::UsageNoteLabel => 257,
        ReplyNote::UsageNotePrice(_) => 258,
        ReplyNote::UsageNoteUnpriced(_) => 259,
        ReplyNote::UsageNoteShareScope { .. } => 260,
        ReplyNote::UsageNoteOutside => 261,
        ReplyNote::UsageNoteMissing(_) => 262,
        ReplyNote::UsageNoteCodexMissing(_) => 263,
        ReplyNote::UsageNoteCodex => 264,
        ReplyNote::UsageNoteUnestimated => 265,
        ReplyNote::UsageNoteIndexLocked => 266,
        ReplyNote::UsageNoteIndexPending { .. } => 267,
        // #2365 の続き: `tako queue <コマンド>` の進みの行（`queue_wrapper::run` の stderr）
        ReplyNote::QueueWaitLine(_) => 268,
        ReplyNote::QueueAheadOf { .. } => 269,
        ReplyNote::QueueStarted { .. } => 270,
        ReplyNote::QueueNoCommand => 271,
        ReplyNote::QueueSpawnFailed { .. } => 272,
        ReplyNote::QueueRunOffline => 273,
        ReplyNote::QueueRunUnresponsive(_) => 274,
        ReplyNote::QueueRunRejected(_) => 275,
        ReplyNote::QueueCancelledWhileWaiting => 276,
        ReplyNote::QueueLeftOnSignal => 277,
        ReplyNote::QueueGaveUpAfter { .. } => 278,
        ReplyNote::QueueRunLost { .. } => 279,
        ReplyNote::QueueStoppingCancelled(_) => 280,
        // #2365 の続き: `tako search`（横断検索・置換・置換の取り消し）と `tako jump` の人向けの表示の枠
        ReplyNote::SearchOpened { .. } => 281,
        ReplyNote::SearchCleared(_) => 282,
        ReplyNote::SearchPanelEmpty => 283,
        ReplyNote::SearchRunning(_) => 284,
        ReplyNote::SearchFailed(_) => 285,
        ReplyNote::SearchNotFound(_) => 286,
        ReplyNote::SearchFound { .. } => 287,
        ReplyNote::SearchStoppedLimit(_) => 288,
        ReplyNote::SearchStoppedTime(_) => 289,
        ReplyNote::SearchCancelled => 290,
        ReplyNote::SearchMore(_) => 291,
        ReplyNote::SearchSkipped { .. } => 292,
        ReplyNote::ReplaceRowStatus(_) => 293,
        ReplyNote::ReplaceNotApplied { .. } => 294,
        ReplyNote::ReplaceViaBuffer { .. } => 295,
        ReplyNote::ReplaceMoreLines(_) => 296,
        ReplyNote::UndoHeader { .. } => 297,
        ReplyNote::UndoBackup(_) => 298,
        ReplyNote::JumpHistoryEmpty => 299,
        ReplyNote::JumpPaneClosed => 300,
        ReplyNote::JumpSkippedMissing(_) => 301,
        ReplyNote::JumpReopened => 302,
        ReplyNote::JumpNothingToMove => 303,
        // #2365 の続き: `tako context-budget`（check / fix）と `tako test-residue` の人向けの表示の枠
        ReplyNote::BudgetHeader { .. } => 304,
        ReplyNote::BudgetItemRow { .. } => 305,
        ReplyNote::BudgetOver { .. } => 306,
        ReplyNote::BudgetWithin => 307,
        ReplyNote::BudgetProposal { .. } => 308,
        ReplyNote::BudgetDryRun => 309,
        ReplyNote::BudgetUnchanged(_) => 310,
        ReplyNote::BudgetMoved { .. } => 311,
        ReplyNote::BudgetBytes { .. } => 312,
        ReplyNote::BudgetAgedOut(_) => 313,
        ReplyNote::BudgetToArchive(_) => 314,
        ReplyNote::BudgetFilesChanged(_) => 315,
        ReplyNote::ResidueTempDir(_) => 316,
        ReplyNote::ResidueNone => 317,
        ReplyNote::ResidueTotal { .. } => 318,
        ReplyNote::ResidueKindRow { .. } => 319,
        ReplyNote::ResidueSkipped { .. } => 320,
        ReplyNote::ResidueRecheck => 321,
        ReplyNote::ResidueRemoved { .. } => 322,
        ReplyNote::ResidueRemovable { .. } => 323,
        ReplyNote::ResidueApplyHint => 324,
        // #2365 の続き: `tako remote start` / `stop` / `status` の人向けの表示の枠
        ReplyNote::RemoteRenewed(_) => 325,
        ReplyNote::RemoteQrSaved(_) => 326,
        ReplyNote::RemoteQrScan => 327,
        ReplyNote::RemoteQrFailed(_) => 328,
        ReplyNote::RemoteUrlPermanent => 329,
        ReplyNote::RemotePhoneTailscale => 330,
        ReplyNote::RemotePairingDialog => 331,
        ReplyNote::RemoteAutoRestore => 332,
        ReplyNote::RemoteStopped => 333,
        ReplyNote::RemoteAutostartFailed { .. } => 334,
        ReplyNote::RemoteAutostartNextStep => 335,
        // #2841: watch のキーの案内で答えるダイアログの注記と、auto mode の確認の案内
        ReplyNote::WatchNoteKeyDialog => 336,
        ReplyNote::WatchNoteKeyHintOffscreen => 337,
        ReplyNote::DialogAutoModeUnchecked => 338,
        // #2891: 既定の worker の起動に使われない worker_model / worker_effort
        ReplyNote::WorkerSettingUnused { .. } => 339,
        // #2904: 蓋閉じ継続の上書きの持ち主
        ReplyNote::SleepGuardLidHolder(_) => 340,
        // #2907: worker ポリシーの行を spawn の値から組む（上の段が決める / 解決できない）
        ReplyNote::WorkerPolicyResolved { .. } => 341,
        ReplyNote::WorkerPolicyUnresolved { .. } => 342,
        // #2912: claude の起動の行で渡す tako の MCP の設定ファイルを書けない / 置き場が無い
        ReplyNote::McpLaunchUnwritable(_) => 343,
        ReplyNote::McpLaunchNoDataDir => 344,
        // #3026: SSH 先のプレビューの押し出しの最中にペインが閉じられた（書き戻しは済んだ）
        ReplyNote::PreviewClosedDuringSave { .. } => 345,
        // #3086: スラッシュコマンドの窓の案内
        ReplyNote::DialogCommandWindow => 346,
        // #3142: 蓋閉じ継続が効いているのにディスプレイを消していない理由
        ReplyNote::SleepGuardDisplayKept(_) => 347,
    }
}
const REPLY_NOTE_VARIANTS: usize = 348;

/// 見本の Remote Control の理由・次の一手（中身は `claude_remote` の日英の `Note`）
const RC_REASON: tako_core::platform::support::Note =
    tako_core::platform::support::Note::new("理由", "the reason");
const RC_NEXT: tako_core::platform::support::Note =
    tako_core::platform::support::Note::new("次の一手", "the next step");

/// 見本と #2365 より前の固定文（dispatch / resume_launch / CLI `main.rs` が書いていた文を見本の値で展開）。
/// 中身で腕を分けるバリアント（`SelfProfileDefaulted` / `PermissionDialogUnreported`）は両方の値を並べる
fn reply_note_table() -> Vec<(ReplyNote, String)> {
    vec![
        (ReplyNote::ChangelogUntracked, "git 管理外のファイル".into()),
        (ReplyNote::DiskDiffDisk("a.rs".into()), "a.rs（ディスク）".into()),
        (ReplyNote::DiskDiffEditing("a.rs".into()), "a.rs（編集中）".into()),
        (
            ReplyNote::TreeRemoteRowStays,
            "リモート（SSH）の行はキーで動かさない".into(),
        ),
        (
            ReplyNote::AutosuggestAppliesTo,
            "既存ペインを含む tako 内の zsh（次のプロンプトから反映）".into(),
        ),
        (
            ReplyNote::AutosuggestNote,
            "ユーザーが自前で zsh-autosuggestions を導入しているペインでは \
                    tako は注入せず、この設定も効かない（二重注入ガード）。\
                    Tab 確定が働くのはゴースト表示中かつカーソルが行末のときだけで、\
                    それ以外の Tab は従来の補完のまま（tab=false にすると常に補完）"
                .into(),
        ),
        (
            ReplyNote::ModelsApplyCommand,
            "tako orchestrator profiles set <プロファイル> --model <id> --effort <値>".into(),
        ),
        (
            ReplyNote::BatterySettingsOpened,
            "System Settings の Battery を開きました".into(),
        ),
        (
            ReplyNote::SetupTimedOut,
            "tako setup が上限内に終わらなかったので打ち切った。\
                     ターミナルで tako setup を実行して続きを確認すること"
                .into(),
        ),
        (
            ReplyNote::SoloLimitResumeScope,
            "solo プロファイルは worker を spawn しないので、limit_resume が効くのは `tako solo` で立てた本人のペインだけです（worker への配布はありません）。\n  ペイン単位で切り替えるには `tako limit-resume on --pane <id>` を使ってください".into(),
        ),
        (
            ReplyNote::CodexBypassSandboxOff,
            "codex は承認スキップとサンドボックス解除が同じフラグ（--dangerously-bypass-approvals-and-sandbox）なので、bypass_sandbox が false のあいだ skip_permissions は効きません（コマンド実行に承認プロンプトが出ます）。\n  外す場合は `--bypass-sandbox true`（サンドボックスと承認が両方無効になります）".into(),
        ),
        (
            ReplyNote::ProfileRemoteControlBlocked {
                detail: "ANTHROPIC_API_KEY".into(),
                reason: RC_REASON,
                next_step: RC_NEXT,
            },
            "remote_control: true ですが、この環境では有効にできません（ANTHROPIC_API_KEY）。\n  理由 / 次の一手"
                .into(),
        ),
        (
            ReplyNote::AccountsDefaultConfigDir("/Users/testuser/.claude".into()),
            "config_dir '/Users/testuser/.claude' は claude の既定パスです。既定パスを明示指定すると \
             CLAUDE_CONFIG_DIR が設定された状態になり、claude が Keychain の別エントリ\
             （ハッシュ付き）を見に行くため既存ログインが未ログイン扱いになります。\
             既定の資格情報をそのまま使うなら inherit=true で登録してください（#512）"
                .into(),
        ),
        (
            ReplyNote::PolicySameTabNoGuarantee,
            "worker は常に spawn 元と同じタブへ置く（タブ分けなし）。桁数の保証なし（min_worker_cols=0）".into(),
        ),
        (
            ReplyNote::PolicySameTabNoShrink(80),
            "worker は常に spawn 元と同じタブへ置く（タブ分けなし）。下限 80 桁を割っても自動縮小はしない（auto_shrink_font=false）".into(),
        ),
        (
            ReplyNote::PolicySameTabShrink {
                min_cols: 80,
                floor_pct: 60,
            },
            "worker は常に spawn 元と同じタブへ置く（タブ分けなし）。下限 80 桁を割るときは worker ペインのフォントを自動で縮め、床は既定サイズの 60%（届かなければ床で置き cols_short を立てる）".into(),
        ),
        (
            ReplyNote::SelfProfileDefaulted {
                pane: 5,
                role: "null".into(),
                profile: "default".into(),
                solo_pane: false,
            },
            "pane 5（role=null）の profile が default へ落ちている: master / solo のペインではない。\
             master を名指しするか、`--pane` を省いて呼び出し元を解決させる"
                .into(),
        ),
        (
            ReplyNote::SelfProfileDefaulted {
                pane: 6,
                role: "orchestrator-solo:tako".into(),
                profile: "default".into(),
                solo_pane: true,
            },
            "pane 6（role=orchestrator-solo:tako）の profile が default へ落ちている: \
             solo の profile は起動時の env（`solo:<名前>`）にしか無く、ペインの role ラベルからは解けない。\
             master を名指しするか、`--pane` を省いて呼び出し元を解決させる"
                .into(),
        ),
        (
            ReplyNote::CtxThresholdClamped {
                raw: 99,
                value: 60,
                min: 50,
                max: 60,
            },
            "ctx_threshold=99 は値域外のため 60 へ丸めた（50〜60）".into(),
        ),
        (
            ReplyNote::PreviousMasterClosedBySuccessor,
            "後任 master が引き継ぎ確認後に閉じる".into(),
        ),
        (
            ReplyNote::PreviousMasterKept,
            "旧 master ペインを特定できなかったため閉じない".into(),
        ),
        (
            ReplyNote::FontFitShort {
                pct: 60,
                size: "7.2pt".into(),
                cols: 58,
                min_cols: 80,
            },
            "同じタブに置いた。フォントを床の 60%（7.2pt）まで縮めたが 58 桁で下限 80 桁に届かない。\n  直すには: ウィンドウを広げる / worker を減らす / tako orchestrator layout --min-worker-cols <桁>".into(),
        ),
        (
            ReplyNote::FontFitShrunk {
                pct: 75,
                size: "9.0pt".into(),
                cols: 80,
                min_cols: 80,
            },
            "同じタブに置き、worker ペインのフォントを 75%（9.0pt）へ縮めて 80 桁を確保した（下限 80 桁）".into(),
        ),
        (
            ReplyNote::PlacementWindowTooNarrow {
                full_cols: 70,
                min_cols: 80,
            },
            "ウィンドウ幅がそもそも下限に届かない（タブ全幅 70 桁 < 下限 80 桁）ので同じタブへ置いた。\n  直すには: ウィンドウを広げる / 文字サイズを下げる / tako orchestrator layout --min-worker-cols <桁>".into(),
        ),
        (
            ReplyNote::PlacementOverflowTab {
                predicted: 60,
                min_cols: 80,
                tab: 3,
                cols: 120,
            },
            "同じタブへ置くと worker ペインが 60 桁（下限 80 桁）になるので、\n  すでにこの master の worker が居るタブ 3 へ置いた（120 桁）".into(),
        ),
        (
            ReplyNote::PlacementNewTab {
                predicted: 60,
                min_cols: 80,
            },
            "同じタブへ置くと worker ペインが 60 桁（下限 80 桁）になるので、新しいタブへ置いた。\n  同じタブへ詰めたいときは: tako orchestrator layout --min-worker-cols <桁>（0 で保証しない）".into(),
        ),
        (
            ReplyNote::SpawnRemoteControlBlocked {
                detail: "ANTHROPIC_API_KEY".into(),
                reason: RC_REASON,
                next_step: RC_NEXT,
            },
            "remote_control: true ですが有効にできませんでした（ANTHROPIC_API_KEY）。理由 / 次の一手"
                .into(),
        ),
        (
            ReplyNote::ModTurnWithoutDialog("permission".into()),
            "mod は permission を報告しているが、画面に選択肢ダイアログが見えない\
             （respond は画面のダイアログを読むので、画面に出るまで応答できない）"
                .into(),
        ),
        (
            ReplyNote::PermissionDialogUnreported {
                turn: "busy".into(),
                classic_events_off: true,
            },
            "画面に権限ダイアログがあるが mod は busy（classic 系のイベントが mod へ届かない環境\
             （classic_events=false）では、ルールの無い ask の権限ダイアログを mod から拾えない\
             （ask ルール由来なら次の報告 = 1 秒以内で揃う）。画面の検出を採用）"
                .into(),
        ),
        (
            ReplyNote::PermissionDialogUnreported {
                turn: "busy".into(),
                classic_events_off: false,
            },
            "画面に権限ダイアログがあるが mod は busy（mod の報告がまだ追いついていない。画面の検出を採用）"
                .into(),
        ),
        (
            ReplyNote::StalledWithoutChildren,
            "busy と判定されたが実行中の子プロセスが無く、画面の busy パターンも無い".into(),
        ),
        (
            ReplyNote::StaleNoBackend,
            "バックエンドセッションなし（stale 検知対象外）".into(),
        ),
        (
            ReplyNote::SessionRestartHarness,
            "エージェントのプロセスを終了させ、落ちてシェルが戻ったのを確かめてから \
             元の起動と同じ引数 + --resume の行を送達確認つきで送る（会話はそのまま続く）。\
             送った後もすぐ落ちないかを見張り、結果は tako session-restart の last_restart に出る"
                .into(),
        ),
        (
            ReplyNote::SessionRestartHandoff,
            "引き継ぎの書き直しと tako_orchestrator_handoff の呼び出しを master へ依頼した。\
             後任 master が同じタブに立ち、引き継ぎを確認してから前任のペインを閉じる \
             （前任を閉じるのは後任なので、後任の起動が失敗しても master を失わない）。\
             依頼が届いたかは tako session-restart の handoff_delivery に出る"
                .into(),
        ),
        (
            ReplyNote::ResumeNoProfileRecord,
            "spawn した master のプロファイルの記録が無い（#2470 より前に spawn した worker）ので、\
             既定プロファイルの設定で組んだ"
                .into(),
        ),
        (
            ReplyNote::ResumingWorker {
                worker: "7".into(),
                session: "0123abcd".into(),
                profile: "tako".into(),
            },
            "worker 7 の会話（0123abcd…）を spawn と同じ起動で戻します（プロファイル: tako）".into(),
        ),
        (ReplyNote::ErrorLabel, "エラー".into()),
        (ReplyNote::WarningLabel, "警告".into()),
        (ReplyNote::InfoLabel, "[情報]".into()),
        (ReplyNote::TelemetryRecent(3), "  直近のレポート件数: 3".into()),
        (ReplyNote::TelemetryQueued(2), "  未送信キュー: 2".into()),
        (ReplyNote::TelemetryLog("/tmp/t.log".into()), "  ログ: /tmp/t.log".into()),
        (ReplyNote::FdaGranted, "[OK] フルディスクアクセス: 付与済み".into()),
        (ReplyNote::FdaNotGranted, "[任意] フルディスクアクセス: 未付与".into()),
        (
            ReplyNote::FdaDialogMayAppear,
            "  フォルダアクセス時に macOS の許可ダイアログが表示されることがあります".into(),
        ),
        (
            ReplyNote::FdaHowToGrant,
            "  付与方法: tako fda open → システム設定で tako を追加".into(),
        ),
        (
            ReplyNote::FdaSettingsOpened,
            "システム設定を開きました。tako を「フルディスクアクセス」に追加してください".into(),
        ),
        (
            ReplyNote::RunInteractiveStarted {
                pane: 7,
                status: "running".into(),
            },
            "pane 7 で対話コマンドを起動しました（status: running）".into(),
        ),
        (
            ReplyNote::RunStarted {
                pane: 7,
                command: "cargo test".into(),
            },
            "pane 7 でコマンドを実行中（command: cargo test）".into(),
        ),
        (
            ReplyNote::RunSavedBefore("3, 5".into()),
            "実行前に未保存の編集を保存しました（pane 3, 5）".into(),
        ),
        (ReplyNote::RunWaitBudget(600), "終わるまで最長 600 秒待ちます".into()),
        (
            ReplyNote::FdaNotApplicable,
            "macOS 以外のプラットフォームでは TCC は適用されません".into(),
        ),
        (
            ReplyNote::FdaGrantedDescription,
            "フルディスクアクセスが付与済みです。フォルダアクセスの許可ダイアログは表示されません"
                .into(),
        ),
        (
            ReplyNote::FdaNotGrantedDescription,
            "フルディスクアクセスが未付与です。フォルダアクセス時に許可ダイアログが表示されることがあります"
                .into(),
        ),
        // ---- `tako master` / `tako solo` の起動の流れ（CLI `main.rs` の 2 行の出力は改行で 1 つに） ----
        (
            ReplyNote::McpPathMissing("/x/tako".into()),
            "[警告] MCP 登録パスが消失しています: /x/tako\n        \
             tako MCP なしで起動します。tako setup-mcp で修復してください。"
                .into(),
        ),
        // #2918: 解除の案内はモデルを決めた段から組む（旧文は `<プロファイル名> --clear-model` 固定）。
        // 値はどの方言でも引用の要らない語にする（Windows の CI でも同じ文になる）
        (
            ReplyNote::OneMModelWarning {
                source: "master".into(),
                model: "claude-opus-4-6[1m]".into(),
                clear: Box::new(OneMClear::Model {
                    profile: "p1".into(),
                    kind: ProfileKind::Master,
                }),
            },
            "[警告] master のモデル 'claude-opus-4-6[1m]' は 1M コンテキスト版のため、Pro プランでは起動できない可能性があります（Max / API プラン向け）。\n  \
             起動に失敗する場合は `tako orchestrator profiles set p1 --clear-model` で解除してください"
                .into(),
        ),
        (
            ReplyNote::OneMModelWarning {
                source: "solo".into(),
                model: "claude-opus-4-6[1m]".into(),
                clear: Box::new(OneMClear::Model {
                    profile: "p1".into(),
                    kind: ProfileKind::Solo,
                }),
            },
            "[警告] solo のモデル 'claude-opus-4-6[1m]' は 1M コンテキスト版のため、Pro プランでは起動できない可能性があります（Max / API プラン向け）。\n  \
             起動に失敗する場合は `tako orchestrator profiles set p1 --solo --clear-model` で解除してください"
                .into(),
        ),
        (
            ReplyNote::OneMModelWarning {
                source: "worker".into(),
                model: "claude-w[1m]".into(),
                clear: Box::new(OneMClear::WorkerModel {
                    profile: "p1".into(),
                }),
            },
            "[警告] worker のモデル 'claude-w[1m]' は 1M コンテキスト版のため、Pro プランでは起動できない可能性があります（Max / API プラン向け）。\n  \
             起動に失敗する場合は `tako orchestrator profiles set p1 --clear-worker-model` で解除してください"
                .into(),
        ),
        (
            ReplyNote::OneMModelWarning {
                source: "worker".into(),
                model: "claude-w[1m]".into(),
                clear: Box::new(OneMClear::AgentModel {
                    profile: "p1".into(),
                    agent: WorkerAgent::Claude,
                }),
            },
            "[警告] worker のモデル 'claude-w[1m]' は 1M コンテキスト版のため、Pro プランでは起動できない可能性があります（Max / API プラン向け）。\n  \
             起動に失敗する場合は `tako orchestrator profiles set p1 --agent claude --clear-agent-model` で解除してください"
                .into(),
        ),
        (
            ReplyNote::OneMModelWarning {
                source: "worker".into(),
                model: "claude-w[1m]".into(),
                clear: Box::new(OneMClear::AccountModel {
                    account: "acct".into(),
                    keep: Some(AccountKeep {
                        config_dir: None,
                        inherit: true,
                        description: None,
                        default_effort: Some("low".into()),
                    }),
                }),
            },
            "[警告] worker のモデル 'claude-w[1m]' は 1M コンテキスト版のため、Pro プランでは起動できない可能性があります（Max / API プラン向け）。\n  \
             このモデルはアカウント 'acct' の default_model から来ています。起動に失敗する場合は \
             `tako orchestrator accounts add acct --inherit --default-effort low` で default_model を外してください（このアカウントを使う他のプロファイルにも効きます）"
                .into(),
        ),
        (
            ReplyNote::OneMModelWarning {
                source: "worker".into(),
                model: "claude-w[1m]".into(),
                clear: Box::new(OneMClear::AccountModel {
                    account: "acct".into(),
                    keep: None,
                }),
            },
            "[警告] worker のモデル 'claude-w[1m]' は 1M コンテキスト版のため、Pro プランでは起動できない可能性があります（Max / API プラン向け）。\n  \
             このモデルはアカウント 'acct' の default_model から来ています。起動に失敗する場合は \
             アカウントの default_model を外してください（今の設定は `tako orchestrator accounts show acct`）"
                .into(),
        ),
        (
            ReplyNote::MasterLaunched("<loc>".into()),
            "master を起動しました: <loc>".into(),
        ),
        (
            ReplyNote::SoloLaunched("<loc>".into()),
            "solo を起動しました: <loc>".into(),
        ),
        (
            ReplyNote::LaunchTabNamed {
                title: "p2365".into(),
                pane: 7,
            },
            "タブ 'p2365'（ペイン 7）".into(),
        ),
        (ReplyNote::LaunchNewTab(7), "新しいタブ（ペイン 7）".into()),
        (ReplyNote::LaunchInline(7), "ペイン 7（インライン）".into()),
        (
            ReplyNote::LaunchProfile {
                profile: "d".into(),
                agent: "claude".into(),
                model: "(claude CLI default)".into(),
                effort: "high".into(),
            },
            "プロファイル: d（エージェント: claude、モデル: (claude CLI default)、effort: high）".into(),
        ),
        (
            ReplyNote::LimitResumeOn,
            "リミット後の自動復帰: 有効（プロファイル既定。#1140）".into(),
        ),
        (
            ReplyNote::WorkerPolicyInherit {
                model: "m".into(),
                effort: "high".into(),
            },
            "worker モデルポリシー: inherit（master と同じ m / high）".into(),
        ),
        (
            ReplyNote::WorkerPolicyInheritNonClaude {
                agent: "codex".into(),
                model: "m".into(),
                effort: "max".into(),
            },
            "worker モデルポリシー: inherit（master は codex のため claude worker へは非継承: m / max）"
                .into(),
        ),
        (
            ReplyNote::WorkerPolicyFixed {
                model: "m".into(),
                effort: "max".into(),
            },
            "worker モデルポリシー: fixed（m / max）".into(),
        ),
        (
            ReplyNote::WorkerPolicyDelegate,
            "worker モデルポリシー: delegate（master が判断）".into(),
        ),
        (
            ReplyNote::ProjectsRestriction("a, b".into()),
            "projects 制限: a, b".into(),
        ),
        (
            ReplyNote::TreeFoldersAdded("proj".into()),
            "ファイルツリーに追加: proj".into(),
        ),
        (
            ReplyNote::SoloMode,
            "モード: solo（オーケストレーション無し・1 対 1 対話・worker spawn 禁止）".into(),
        ),
        (
            ReplyNote::MasterAccount {
                name: "acct".into(),
                config_dir: "/tmp/c".into(),
            },
            "アカウント: acct（config dir: /tmp/c）".into(),
        ),
        (
            ReplyNote::MasterAccountDefault("acct".into()),
            "アカウント: acct（既定の資格情報 / CLAUDE_CONFIG_DIR 未設定）".into(),
        ),
        (
            ReplyNote::RemoteControlEnableHint(
                "tako orchestrator profiles set d --remote-control true".into(),
            ),
            "  有効にする場合: tako orchestrator profiles set d --remote-control true".into(),
        ),
        (
            ReplyNote::SandboxBypassHint(
                "tako orchestrator profiles set d --bypass-sandbox true".into(),
            ),
            "  外す場合: tako orchestrator profiles set d --bypass-sandbox true".into(),
        ),
        (
            ReplyNote::StalePaneIdRemapped { old: 5, pane: 7 },
            "[情報] TAKO_PANE_ID=5 は旧世代のペイン ID です（アプリ再起動をまたいだ値）\n  \
             現世代のペイン 7 へ読み替えて起動します"
                .into(),
        ),
        (
            ReplyNote::PaneIdMismatch { old: 5, pane: 7 },
            "[情報] TAKO_PANE_ID=5 は呼び出し元ペインと一致しません（シェルが古い値を持っています）\n  \
             実際の呼び出し元ペイン 7 で起動します"
                .into(),
        ),
        (
            ReplyNote::UnsetPaneIdHint,
            "  このシェルを使い続けるなら: unset TAKO_PANE_ID".into(),
        ),
        (
            ReplyNote::CallerPaneUnknownStale(5),
            "[情報] 呼び出し元ペインを特定できません（TAKO_PANE_ID=5 は現在の tako に無い古い値）".into(),
        ),
        (
            ReplyNote::CallerPaneUnknownUnset,
            "[情報] 呼び出し元ペインを特定できません（TAKO_PANE_ID 未設定）".into(),
        ),
        (
            ReplyNote::LaunchingInNewTab,
            "  新しいタブを作ってそこで起動します".into(),
        ),
        // ---- GUI の居ないホスト（host.rs の既定）の応答の値 ----
        (
            ReplyNote::SshDetectionNoGui,
            "GUI が接続していないので検知状態を読めない".into(),
        ),
        // ---- 他モジュールが組む注記（#2365 の続き。`orchestrator::profile_warnings` / `decide_adopt`・
        // `claude_ctx::window_warning`・`resume_launch`・`worker_mcp` が `format!` で組んでいた文） ----
        (
            ReplyNote::ProfileProjectUnregistered("ghost".into()),
            "プロジェクト 'ghost' は projects.yaml に登録されていません（この状態では起動時にエラーになります）。\n  \
             `tako orchestrator projects add ghost <パス>` で登録してください"
                .into(),
        ),
        (
            ReplyNote::ProfileAccountUnregistered {
                label: "worker_account".into(),
                name: "acct".into(),
            },
            "worker_account のアカウント 'acct' は accounts.yaml に登録されていません（この状態では起動時にエラーになります）。\n  \
             `tako orchestrator accounts add acct --inherit` で登録してください"
                .into(),
        ),
        (
            ReplyNote::AdoptGenericTarget("g".into()),
            "'g' は管轄プロジェクトを持たない汎用プロファイル（projects 未指定）。\
             引き継ぎの宛先は変わるが管轄は決まらない"
                .into(),
        ),
        (
            ReplyNote::AdoptPromptDiffers {
                target: "tako".into(),
                launched_as: "default".into(),
            },
            "'tako' は起動時の 'default' と違う system prompt を持っている\
             （個別の prompt_blocks / system_prompt）。走っている会話の prompt は\
             差し替えられないので、prompt ごと 'tako' にしたいときは \
             tako orchestrator handoff で立て直す"
                .into(),
        ),
        (
            ReplyNote::CtxModDrift {
                delta: 6,
                percent: 6,
                against: ScreenAgainst::ModelWindow,
            },
            "ctx% の画面と mod の報告が 6 ポイントずれています\
             （mod の値 6% を採用。statusLine の更新待ちなら次のターンで揃います。\
             揃わなければ画面の読み取りか mod の報告を疑う）"
                .into(),
        ),
        (
            ReplyNote::CtxTranscriptDrift {
                delta: -26,
                window: 1_000_000,
                against: ScreenAgainst::ModelWindow,
            },
            "ctx% の画面と transcript が -26 ポイントずれています\
             （transcript 側で使った文脈窓 1000000。上流が窓の決め方を変えた合図。\
             画面の値を採用しています）"
                .into(),
        ),
        // #3164 で足した文（差を圧縮の窓の割合と取ったとき・圧縮の窓が分からないとき）
        (
            ReplyNote::CtxModDrift {
                delta: 3,
                percent: 19,
                against: ScreenAgainst::CompactWindow {
                    window: 400_000,
                    percent: 48,
                },
            },
            "ctx% の画面と mod の報告が 3 ポイントずれています\
             （mod の値 19% を採用。差は自動圧縮の窓 400000 に対する 48% と比べたもの。\
             どちらかの更新待ちなら次のターンで揃います。\
             揃わなければ画面の読み取りか mod の報告を疑う）"
                .into(),
        ),
        (
            ReplyNote::CtxModDrift {
                delta: 43,
                percent: 28,
                against: ScreenAgainst::CompactUnknown,
            },
            "ctx% の画面と mod の報告が 43 ポイントずれています\
             （mod の値 28% を採用。自動圧縮の窓が分からないので、画面がその窓に対する\
             割合を出しているだけかもしれません = その場合はどちらの値も正しい。\
             どちらかの更新待ちなら次のターンで揃います）"
                .into(),
        ),
        (
            ReplyNote::CtxTranscriptDrift {
                delta: 4,
                window: 1_000_000,
                against: ScreenAgainst::CompactWindow {
                    window: 400_000,
                    percent: 30,
                },
            },
            "ctx% の画面と transcript が 4 ポイントずれています\
             （差は自動圧縮の窓 400000 に対する 30% と比べたもの。\
             どちらかの更新待ちなら次のターンで揃います。揃わなければ上流が窓の決め方を変えた合図。\
             文脈窓 1000000 に対する transcript の値を採用しています）"
                .into(),
        ),
        (
            ReplyNote::CtxTranscriptDrift {
                delta: 22,
                window: 1_000_000,
                against: ScreenAgainst::CompactUnknown,
            },
            "ctx% の画面と transcript が 22 ポイントずれています\
             （transcript 側で使った文脈窓 1000000。自動圧縮の窓が分からないので、画面が\
             その窓に対する割合を出しているだけかもしれません = その場合はどちらの値も正しい。\
             そうでなければ上流が窓の決め方を変えた合図。画面の値を採用しています）"
                .into(),
        ),
        (
            ReplyNote::ResumeProfileMissing {
                kind: ProfileKind::Master,
                name: "ghost".into(),
            },
            "master プロファイル 'ghost' が見つからないので既定プロファイルの設定で再開した\
             （`tako master ghost` のようにラベルだけで起動した master と同じ組み立て）"
                .into(),
        ),
        (
            ReplyNote::ResumeProfileMissing {
                kind: ProfileKind::Solo,
                name: "ghost".into(),
            },
            "solo プロファイル 'ghost' が見つからないので既定プロファイルの設定で再開した\
             （`tako solo ghost` のようにラベルだけで起動した master と同じ組み立て）"
                .into(),
        ),
        (
            ReplyNote::ResumeWorkerAccountUnresolved {
                name: "acct".into(),
                why: ConfigError::AccountNotFound("acct".into()),
            },
            "worker のアカウント 'acct' を引けないので、プロファイルの env だけで再開した: \
             アカウント 'acct' が accounts.yaml に見つからない"
                .into(),
        ),
        (
            ReplyNote::ResumeConfigDirPinned("/tmp/c".into()),
            "プロファイルの設定 dir（/tmp/c）に会話の記録が無いので、記録のある設定 dir で再開した".into(),
        ),
        (
            ReplyNote::ResumeCodexHomePinned {
                current: "/tmp/a".into(),
                home: "/tmp/b".into(),
            },
            "プロファイルの CODEX_HOME（/tmp/a）に会話の記録が無いので、記録のある置き場（/tmp/b）で再開した"
                .into(),
        ),
        (
            ReplyNote::McpSettingsUnwritable(SessionRefusal::McpSettingsDir {
                dir: "/tmp/d".into(),
                error: "Permission denied (os error 13)".into(),
            }),
            "user scope の MCP を止める設定ファイルを書けなかったので、今回は全部持ち込んで起動する: \
             /tmp/d を作れない: Permission denied (os error 13)"
                .into(),
        ),
        (
            ReplyNote::McpSettingsNoDataDir,
            "user scope の MCP を止める設定ファイルの置き場が無いので、今回は全部持ち込んで起動する: \
             データディレクトリを特定できない"
                .into(),
        ),
        (
            ReplyNote::McpKeepMissing("coplay-mcp".into()),
            "プロジェクトの mcp_servers の 'coplay-mcp' は user scope にもプロジェクトの .mcp.json にも\
             見つからない（今は何も足されない）"
                .into(),
        ),
        (
            ReplyNote::McpSettingsOverridden,
            "プロファイルの worker_agents.claude.args に --settings があるため、\
             user scope の MCP を止める設定が効かない（claude は後ろの --settings だけを読む）"
                .into(),
        ),
        (
            ReplyNote::McpCodexHomeUnresolved,
            "codex の設定の置き場（CODEX_HOME）を決められないので、\
             今回は user 設定の MCP を全部持ち込んで起動する"
                .into(),
        ),
        (
            ReplyNote::McpCodexConfigUnreadable(CodexConfigError::Read {
                path: "/tmp/c/config.toml".into(),
                error: "Permission denied (os error 13)".into(),
            }),
            "codex の設定を読めないので、今回は user 設定の MCP に何も足さずに起動する: \
             /tmp/c/config.toml を読めない: Permission denied (os error 13)"
                .into(),
        ),
        (
            ReplyNote::McpCodexConfigUnreadable(CodexConfigError::Toml {
                path: "/tmp/c/config.toml".into(),
                error: "TOML parse error at line 1, column 15".into(),
            }),
            "codex の設定を読めないので、今回は user 設定の MCP に何も足さずに起動する: \
             /tmp/c/config.toml を TOML として読めない: TOML parse error at line 1, column 15"
                .into(),
        ),
        (
            ReplyNote::McpCodexKeepMissing("coplay-mcp".into()),
            "プロジェクトの mcp_servers の 'coplay-mcp' は codex の config.toml にも\
             プロジェクトの .codex/config.toml にも見つからない（今は何も足されない）"
                .into(),
        ),
        (
            ReplyNote::McpCodexNameInexpressible("my.server".into()),
            "codex の -c は名前の '.' や空白などを表せないので、'my.server' は止めずに持ち込む".into(),
        ),
        // ---- orchestrator の応答の warnings に並ぶ別モジュールの注記（#2365 の続き。
        // `handoff_store::ensure_migrated` と `tako_core::model_check::mismatch_warning` が組んでいた文）
        (
            ReplyNote::HandoffMigrationDeferred(ConfigError::Read {
                file: ConfigFile::Projects,
                error: "Permission denied (os error 13)".into(),
            }),
            "projects.yaml が読めないため移行を見送った: \
             projects.yaml の読み取りに失敗: Permission denied (os error 13)"
                .into(),
        ),
        (
            ReplyNote::HandoffMigrationWriteFailed(ConfigError::HandoffKeyUnusable("a/b".into())),
            "プロジェクトキーがファイル名として使えない: a/b".into(),
        ),
        (
            ReplyNote::HandoffMigrationArchiveFailed(ConfigError::HandoffArchiveFull),
            "移行前のファイルを退避できないため中止した: 退避先の連番が埋まっている".into(),
        ),
        (
            ReplyNote::HandoffMigrationMemoKept,
            "移せないプロジェクトがあったため運用メモの書き換えを中止した（原本は退避済み）".into(),
        ),
        (
            ReplyNote::ModelMismatch {
                declared: "claude-opus-5-5".into(),
                actual: "claude-opus-5".into(),
                account: Some("univ".into()),
            },
            "モデルの食い違い: 宣言 claude-opus-5-5 → 実際 claude-opus-5（アカウント univ の \
             entitlement かモデルの廃止で claude が別のモデルへ解決した。ledger は実際のモデルで集計する）"
                .into(),
        ),
        // アカウントを引けなければ名指ししない
        (
            ReplyNote::ModelMismatch {
                declared: "claude-opus-5-5".into(),
                actual: "claude-opus-5".into(),
                account: None,
            },
            "モデルの食い違い: 宣言 claude-opus-5-5 → 実際 claude-opus-5（entitlement \
             かモデルの廃止で claude が別のモデルへ解決した。ledger は実際のモデルで集計する）"
                .into(),
        ),
        (
            ReplyNote::WorkerModelMismatch {
                worker_id: "w1".into(),
                pane: 12,
                declared: "claude-opus-5-5".into(),
                actual: "claude-opus-5".into(),
                account: Some("univ".into()),
            },
            "worker w1（pane 12）: モデルの食い違い: 宣言 claude-opus-5-5 → 実際 claude-opus-5\
             （アカウント univ の entitlement かモデルの廃止で claude が別のモデルへ解決した。\
             ledger は実際のモデルで集計する）"
                .into(),
        ),
        // ---- 引き継ぎの応答のほかの文と workers の再送コマンド（#2365 の続き。
        // `MigrationOutcome::summary`・`tako_core::handoff::profile_memo_warning`・`registry::resend_command`
        // が組んでいた文）
        (
            ReplyNote::HandoffMigrated {
                profile: "p".into(),
                moved: vec!["alpha".into(), "beta".into()],
                kept_lines: 3,
                archived_to: Some("/tmp/h/archive/p-1.md".into()),
            },
            "handoff/p.md をプロジェクト単位へ自動移行しました（#915）: alpha, beta / \
             共通置き場に 3 行を残し、移行前のファイルは /tmp/h/archive/p-1.md へ退避"
                .into(),
        ),
        // 移した先が無い・退避先が無いときの埋め字
        (
            ReplyNote::HandoffMigrated {
                profile: "p".into(),
                moved: Vec::new(),
                kept_lines: 0,
                archived_to: None,
            },
            "handoff/p.md をプロジェクト単位へ自動移行しました（#915）: 移動なし / \
             共通置き場に 0 行を残し、移行前のファイルは (退避なし) へ退避"
                .into(),
        ),
        (
            ReplyNote::ProfileMemoOversized {
                profile: "p".into(),
                lines: 81,
            },
            "プロファイル運用メモ handoff/p.md が 81 行あります（目安 80 行）。\
             プロジェクト固有の内容は handoff/projects/<project-key>.md へ移してください\
             （そこは管轄する master だけへ渡ります）"
                .into(),
        ),
        (
            ReplyNote::ResendCommand { pane: 41 },
            "tako send --pane 41 '<同じ依頼文>'".into(),
        ),
        // ---- #2365 の続き: CLI の人向けの表示（旧文は origin/main の `main.rs` の `println!` /
        // `eprintln!` を見本の値で展開し、呼び手に残した字下げ・桁揃えの空白を外したもの） ----
        (
            ReplyNote::ProjectsNone,
            "登録済みプロジェクトはありません。".into(),
        ),
        (
            ReplyNote::ProjectsAddHint,
            "追加: tako orchestrator projects add --key <名前> --cwd <パス>".into(),
        ),
        (
            ReplyNote::ProjectWorkerMcp("foo, nosuch".into()),
            "worker の MCP: tako + foo, nosuch".into(),
        ),
        (
            ReplyNote::ProjectAdded {
                key: "alpha".into(),
                cwd: "/w/alpha".into(),
            },
            "追加しました: alpha → /w/alpha".into(),
        ),
        (
            ReplyNote::ProjectProfileCreated("/o/profiles/alpha.yaml".into()),
            "専用プロファイルを作りました: /o/profiles/alpha.yaml（default から継承）".into(),
        ),
        (
            ReplyNote::ProjectProfileSkipped("the reason".into()),
            "専用プロファイルは作りませんでした: the reason".into(),
        ),
        (ReplyNote::ProjectProfileNoteMissing, "理由不明".into()),
        (ReplyNote::ProjectRemoved("beta".into()), "削除しました: beta".into()),
        (ReplyNote::ProjectMcpNone, "（なし）".into()),
        (ReplyNote::ProjectMcpAdded("foo".into()), "足しました: foo".into()),
        (
            ReplyNote::ProjectMcpRemoved("foo, nosuch".into()),
            "外しました: foo, nosuch".into(),
        ),
        (
            ReplyNote::ProjectMcpConfigured {
                key: "alpha".into(),
                list: "foo".into(),
            },
            "alpha の worker へ持ち込む user scope の MCP: foo".into(),
        ),
        (
            ReplyNote::ProjectMcpKept("foo".into()),
            "今 spawn すると持ち込む: tako + foo".into(),
        ),
        (
            ReplyNote::ProjectMcpDenied("zed".into()),
            "止める（user scope）: zed".into(),
        ),
        (
            ReplyNote::ProjectMcpShadowed("bar".into()),
            "プロジェクトの .mcp.json と同名なので止めない: bar".into(),
        ),
        (
            ReplyNote::ProjectMcpCodexDenied("baz".into()),
            "codex の worker で止める（config.toml）: baz".into(),
        ),
        (
            ReplyNote::ProjectMcpCodexShadowed("qux".into()),
            "codex: プロジェクトの .codex/config.toml と同名なので止めない: qux".into(),
        ),
        (ReplyNote::GuideCount(16), "引ける手順書: 16 件".into()),
        (
            ReplyNote::GuideRow {
                topic: "context-budget".into(),
                bytes: 1050,
                est_tokens: 807,
                title: "Startup Load Budget".into(),
            },
            "context-budget     1050 bytes / 約   807 tok  Startup Load Budget".into(),
        ),
        // 列の幅を超える値（16 文字を超える topic・6 桁を超える bytes）は詰めずにそのまま
        (
            ReplyNote::GuideRow {
                topic: "a-very-long-topic-name".into(),
                bytes: 1_234_567,
                est_tokens: 123_456,
                title: "T".into(),
            },
            "a-very-long-topic-name 1234567 bytes / 約 123456 tok  T".into(),
        ),
        (
            ReplyNote::SessionResumed {
                pane: 2,
                head: "0123abcd".into(),
                cwd: "/w/alpha".into(),
            },
            "復元しました: ペイン 2（session 0123abcd…, cwd /w/alpha）".into(),
        ),
        (
            ReplyNote::TodoAttachment {
                path: "/w/a.txt".into(),
                exists: true,
            },
            "添付: /w/a.txt".into(),
        ),
        (
            ReplyNote::TodoAttachment {
                path: "/nonexistent/x.png".into(),
                exists: false,
            },
            "添付: /nonexistent/x.png（見つからない）".into(),
        ),
        (
            ReplyNote::TodoCopyText {
                label: "msg".into(),
                head: "hello world".into(),
            },
            "コピー用[msg]: hello world".into(),
        ),
        (
            ReplyNote::TodoLink("https://example.com/pr/1".into()),
            "リンク: https://example.com/pr/1".into(),
        ),
        (
            ReplyNote::TodoResponse {
                stamp: "11:02".into(),
                via: "pc".into(),
                decision: "needs_change".into(),
                first_line: "line1".into(),
            },
            "返答 11:02 [pc] needs_change: line1".into(),
        ),
        (
            ReplyNote::TodoDelivery {
                state: "failed".into(),
                reason: Some("no destination".into()),
                pane: "-".into(),
            },
            "配送: failed（no destination） pane:-".into(),
        ),
        (
            ReplyNote::TodoDelivery {
                state: "delivered".into(),
                reason: None,
                pane: "7".into(),
            },
            "配送: delivered pane:7".into(),
        ),
        // #2365 の続き: todo list / expand / collapse・sessions list / link の枠（字下げは呼び手）
        (ReplyNote::TodosNone, "ユーザータスクが無い".into()),
        (
            ReplyNote::TodoDue("2026-11-05".into()),
            "期限:2026-11-05".into(),
        ),
        (ReplyNote::TodoReplies(3), "返答:3".into()),
        (ReplyNote::TodoOpenCount(0), "未完了 0 件".into()),
        (ReplyNote::TodoOpenCount(12), "未完了 12 件".into()),
        (ReplyNote::TodoExpandedNone, "(なし)".into()),
        (ReplyNote::TodoPanelVisible(true), "表示".into()),
        (ReplyNote::TodoPanelVisible(false), "非表示".into()),
        (
            ReplyNote::SessionsNone,
            "カタログにセッションが無い（claude ペインの検出後に記録される）".into(),
        ),
        (ReplyNote::SessionNotResumable, "（resume 不可）".into()),
        (
            ReplyNote::SessionsPendingHeader,
            "--- session 未検出の spawn 記録（codex / agy・起動直後の claude）---".into(),
        ),
        (
            ReplyNote::SessionsListHint,
            "(resume: tako sessions resume <id> / 詳細: tako sessions show <id>)".into(),
        ),
        (
            ReplyNote::SessionLinkAccount("univ".into()),
            "アカウント: univ（このアカウントでログインした端末からだけ開けます）".into(),
        ),
        (
            ReplyNote::SessionLinkNone("not_connected".into()),
            "公式リンクはありません（state: not_connected）".into(),
        ),
        (
            ReplyNote::SessionLinkEnableHint,
            "有効にする場合: tako orchestrator profiles set <名前> --remote-control true → 起動し直す"
                .into(),
        ),
        // #2365 の続き: sleep-guard の行（字下げは呼び手）
        (
            ReplyNote::SleepGuardSource { from_app: true },
            "取得元: tako アプリ（IPC）".into(),
        ),
        (
            ReplyNote::SleepGuardSource { from_app: false },
            "取得元: この CLI プロセス（tako アプリは未起動）".into(),
        ),
        (
            ReplyNote::SleepGuardIdleSleep(true),
            "idle-sleep: アサーション保持中".into(),
        ),
        (
            ReplyNote::SleepGuardIdleSleep(false),
            "idle-sleep: アサーション未保持".into(),
        ),
        (
            ReplyNote::SleepGuardMode("while-agents-running".into()),
            "モード: while-agents-running".into(),
        ),
        (
            ReplyNote::SleepGuardPower("ac-only".into()),
            "電源条件: ac-only".into(),
        ),
        (ReplyNote::SleepGuardAcPower(true), "AC 電源: 接続中".into()),
        (ReplyNote::SleepGuardAcPower(false), "AC 電源: 未接続".into()),
        (ReplyNote::SleepGuardLid(true), "蓋: 閉".into()),
        (ReplyNote::SleepGuardLid(false), "蓋: 開".into()),
        (
            ReplyNote::SleepGuardLidUnknown,
            "蓋: 不明（この OS では開閉を検知できません）".into(),
        ),
        (
            ReplyNote::SleepGuardLidModeSudoers {
                mode: "off".into(),
                installed: true,
            },
            "蓋閉じ防止: off (sudoers: 登録済み)".into(),
        ),
        (
            ReplyNote::SleepGuardLidModeSudoers {
                mode: "off".into(),
                installed: false,
            },
            "蓋閉じ防止: off (sudoers: 未登録)".into(),
        ),
        (
            ReplyNote::SleepGuardLidMode("while-agents-running".into()),
            "蓋閉じ防止: while-agents-running".into(),
        ),
        (
            ReplyNote::SleepGuardLidUnsupported,
            "蓋閉じ防止: この OS では対応していません".into(),
        ),
        (ReplyNote::SleepGuardLidApplied(true), "蓋閉じ継続の適用: 有効".into()),
        (ReplyNote::SleepGuardLidApplied(false), "蓋閉じ継続の適用: 無効".into()),
        (
            ReplyNote::SleepGuardLidPower("always".into()),
            "蓋閉じ継続の電源条件: always".into(),
        ),
        (
            ReplyNote::SleepGuardBattery {
                percent: 57,
                floor: 20,
            },
            "バッテリー残量: 57%（下限 20%）".into(),
        ),
        (
            ReplyNote::SleepGuardBatteryUnknown,
            "バッテリー残量: 不明（この機械では取得できません）".into(),
        ),
        (
            ReplyNote::SleepGuardLidSkip("no-agents".into()),
            "蓋閉じ継続が効かない理由: no-agents".into(),
        ),
        (
            ReplyNote::SleepGuardDisplayOff,
            "ディスプレイ: 消灯済み（蓋閉じ中）".into(),
        ),
        // #3142 で足した行（#2365 より前の固定文は無い = 今の日本語を固定する）
        (
            ReplyNote::SleepGuardDisplayKept(
                tako_control::platform::lid::DisplaySleepSkip::ExternalDisplay,
            ),
            "ディスプレイ: 蓋閉じ中も消さない（外部ディスプレイを使用中）".into(),
        ),
        (
            ReplyNote::SleepGuardDisplayKept(
                tako_control::platform::lid::DisplaySleepSkip::DisplaysUnknown,
            ),
            "ディスプレイ: 蓋閉じ中も消さない（外部ディスプレイの有無を調べられない）".into(),
        ),
        (
            ReplyNote::SleepGuardDisplayKept(
                tako_control::platform::lid::DisplaySleepSkip::Verification,
            ),
            "ディスプレイ: 蓋閉じ中も消さない（検証用の起動は本物の画面を消さない）".into(),
        ),
        // #2904 で足した行（#2365 より前の固定文は無い = 今の日本語を固定する）
        (
            ReplyNote::SleepGuardLidHolder(tako_control::platform::lid::LidHolder::Mine),
            "蓋閉じ継続の上書きの持ち主: この tako（設定 off・エージェントの一段落・終了で戻す）".into(),
        ),
        (
            ReplyNote::SleepGuardLidHolder(tako_control::platform::lid::LidHolder::OtherTako),
            "蓋閉じ継続の上書きの持ち主: 同じデータディレクトリの別の tako（この tako は戻さない）"
                .into(),
        ),
        (
            ReplyNote::SleepGuardLidHolder(tako_control::platform::lid::LidHolder::Stale),
            "蓋閉じ継続の上書きの持ち主: もう居ない tako（異常終了の残り。隔離でなく他の tako が居なければ戻す）"
                .into(),
        ),
        (
            ReplyNote::SleepGuardLidHolder(tako_control::platform::lid::LidHolder::NoRecord),
            "蓋閉じ継続の上書きの持ち主: 記録なし（tako 以外か別のデータディレクトリの tako。この tako は戻さない）"
                .into(),
        ),
        (
            ReplyNote::SleepGuardSettingsChanged {
                mode: "on".into(),
                power: "always".into(),
                lid_sleep: "off".into(),
                lid_power: "ac-only".into(),
                floor: 20,
            },
            "設定を変更しました: mode=on, power=always, lid-sleep=off, lid-power=ac-only, \
             lid-battery-floor=20%"
                .into(),
        ),
        (
            ReplyNote::LidSudoersSetupStart,
            "蓋閉じ防止の sudoers 登録を行います...".into(),
        ),
        (
            ReplyNote::LidSudoersSetupContent,
            "登録内容: pmset -a disablesleep 0/1 のみ NOPASSWD".into(),
        ),
        (
            ReplyNote::LidSudoersPasswordPrompt,
            "管理者パスワードの入力ダイアログが表示されます。".into(),
        ),
        (ReplyNote::LidEnableStart, "蓋閉じ防止を有効にします...".into()),
        (
            ReplyNote::LidSleepModeSet("while-agents-running".into()),
            "lid-sleep-mode を while-agents-running に設定しました。".into(),
        ),
        (
            ReplyNote::LidSleepModeSet("off".into()),
            "lid-sleep-mode を off に設定しました。".into(),
        ),
        (
            ReplyNote::LidRemoveHint,
            "解除: tako sleep-guard remove-lid-sleep".into(),
        ),
        // #2365 の続き: recover の一覧・案内・復元と合流の結果（字下げ・桁揃えは呼び手）
        (ReplyNote::RecoverMissing, "（無し）".into()),
        (ReplyNote::RecoverAge(0), "0 秒前".into()),
        (ReplyNote::RecoverAge(59), "59 秒前".into()),
        (ReplyNote::RecoverAge(60), "1 分前".into()),
        (ReplyNote::RecoverAge(3599), "59 分前".into()),
        (ReplyNote::RecoverAge(3600), "1 時間前".into()),
        (ReplyNote::RecoverAge(86399), "23 時間前".into()),
        (ReplyNote::RecoverAge(86400), "1 日前".into()),
        (ReplyNote::RecoverAge(864000), "10 日前".into()),
        (ReplyNote::RecoverAgeUnknown, "更新時刻不明".into()),
        (
            ReplyNote::RecoverLayoutSummary {
                tabs: 3,
                panes: 7,
                age: "5 s ago".into(),
            },
            "3 タブ / 7 ペイン（5 s ago 更新）".into(),
        ),
        (
            ReplyNote::RecoverLayoutUnreadable {
                error: "bad".into(),
                age: "5 s ago".into(),
            },
            "読めない: bad（5 s ago 更新）".into(),
        ),
        (ReplyNote::RecoverWipeoutLabel, "復元の直後の全滅".into()),
        (
            ReplyNote::RecoverWipeouts {
                count: 1,
                skip_after: 2,
            },
            "連続 1 回（2 回続くと次の起動は復元を見送る）".into(),
        ),
        (
            ReplyNote::RecoverHowTo {
                quit_key: "Cmd+Q".into(),
            },
            "復元するには: tako を終了（Cmd+Q）してから `tako recover --apply <世代>` →".into(),
        ),
        (
            ReplyNote::RecoverRestartNote,
            "tako を再起動すると復元されたレイアウトで立ち上がります。".into(),
        ),
        (
            ReplyNote::RecoverTmuxNote,
            "実体の tmux セッションが生きていれば、実行中プロセスごと画面に戻ります。".into(),
        ),
        (
            ReplyNote::RecoverGoodNote,
            "（good = 最後に復元へ成功した良品。`tako recover --apply good` で戻せます）".into(),
        ),
        (
            ReplyNote::RecoverRescuedNote,
            "（rescued = 復元の直後に全ペインが終わったので退避した構成。\
             `tako recover --apply rescued` で戻せます）"
                .into(),
        ),
        (
            ReplyNote::RecoverCurrentUnreadable("bad".into()),
            "現在の layout.json を読めないので、バックアップより後のタブは合流しない: bad".into(),
        ),
        (
            ReplyNote::RecoverStashed("/tmp/d/layout.json.pre-recover".into()),
            "現在の layout.json → /tmp/d/layout.json.pre-recover へ退避".into(),
        ),
        (
            ReplyNote::RecoverRestored {
                name: "layout.json.bak.1".into(),
                tabs: 2,
                panes: 5,
            },
            "layout.json.bak.1（2 タブ / 5 ペイン）→ layout.json へ復元しました。".into(),
        ),
        (
            ReplyNote::RecoverLaunchNote,
            "tako を起動すると、このレイアウトで復元されます。".into(),
        ),
        (
            ReplyNote::RecoverMergedHeader(2),
            "バックアップより後に作られたタブを 2 枚合流しました:".into(),
        ),
        (
            ReplyNote::RecoverMergedTab {
                id: 9,
                title: "work".into(),
                panes: 3,
                alive: 3,
                dead: 0,
                duplicates: 0,
            },
            "タブ 9「work」: 3 ペイン（tmux セッションあり 3）".into(),
        ),
        (
            ReplyNote::RecoverMergedTab {
                id: 9,
                title: "work".into(),
                panes: 4,
                alive: 1,
                dead: 2,
                duplicates: 1,
            },
            "タブ 9「work」: 4 ペイン（tmux セッションあり 1・終わっている 2\
             （master / worker のペインは起動時に外し、ほかは開き直す）・\
             バックアップ側にあるペイン 1 を除いた）"
                .into(),
        ),
        (
            ReplyNote::RecoverSkippedHeader(1),
            "合流しなかったタブ 1 枚:".into(),
        ),
        (
            ReplyNote::RecoverSkippedTab {
                id: 4,
                title: "old".into(),
                reason: SkipReason::AllDead,
            },
            "タブ 4「old」: master / worker のペインで、tmux セッションがすべて終わっている".into(),
        ),
        (
            ReplyNote::RecoverSkippedTab {
                id: 4,
                title: "old".into(),
                reason: SkipReason::AlreadyInBackup,
            },
            "タブ 4「old」: どのペインもバックアップの側にある".into(),
        ),
        (
            ReplyNote::RecoverUntrustedMerged(Untrusted::NoAnswer),
            "（tmux に問い合わせられない（サーバー未起動・ソケットが無い等）ので、\
             tmux セッションの生死は確かめずに合流しました）"
                .into(),
        ),
        (
            ReplyNote::RecoverUntrustedMerged(Untrusted::NoLayoutSession),
            "（tmux の一覧に layout の器が 1 つも無い（layout を書いたのと別のサーバーかもしれない）\
             ので、tmux セッションの生死は確かめずに合流しました）"
                .into(),
        ),
        (
            ReplyNote::RecoverMergedTotal { tabs: 4, panes: 9 },
            "合流後: 4 タブ / 9 ペイン".into(),
        ),
        // #2365 の続き: orchestrator watch の説明文（ラベル・`WORKER_*`・現在の選択の印は呼び手のまま）
        (ReplyNote::WatchLabelTruncated, "[切り詰め]".into()),
        (
            ReplyNote::WatchNoteUnnumbered,
            "番号キーは無反応なダイアログ（tako が矢印移動で応答する）".into(),
        ),
        (
            ReplyNote::WatchNoteCursorOffscreen,
            "ダイアログがペインより高く選択カーソルが画面外（番号で応答する）".into(),
        ),
        (
            ReplyNote::WatchNoteLabelsTruncated,
            "ラベルが切り詰められている（respond はラベルではなく番号で）".into(),
        ),
        (ReplyNote::WatchChoicePlaceholder, "<番号|ラベル>".into()),
        (
            ReplyNote::WatchAgentDeadDetail,
            "エージェント CLI プロセスが終了している（SIGSEGV 等の突然死の疑い）".into(),
        ),
        (
            ReplyNote::WatchResumeUnbuildable,
            "(session ID 未記録のため resume コマンドを組み立てられない)".into(),
        ),
        // #2365 の続き: CLI `main.rs` の `tako queue`（`QUEUE_OFFLINE_NOTE` / `queue_unresponsive_note` /
        // `queue_cli` / `print_queue_*` / `queue_priority_text` / `queue_owner_text` / `print_jobserver_section` /
        // `print_launches_section`）・`queue_wrapper::gave_up_lines_in` / `human_secs_in`、`tako usage`（`usage_local` /
        // `usage_amount` / `usage_share_footer` / `usage_text`）と `usage::payload_in` の注記・案内の文。
        // 部品（`mem` / `eta` ほか）は呼び手が同じ言語で組んで渡すので、見本は ASCII（英語の検査に掛からない）
        (
            ReplyNote::QueueOfflineNote,
            "順番待ちは無効（tako が起動していない）".into(),
        ),
        (
            ReplyNote::QueueUnresponsiveNote(15),
            "順番待ちの状況は読めない（tako が 15 秒応答しない = GUI が固まっている可能性。\
             tako queue <コマンド> は待たずに走る）"
                .into(),
        ),
        (
            ReplyNote::QueueCancelled {
                id: "4243".into(),
                label: "cargo test".into(),
                waiting: true,
            },
            "取り消した: 4243 cargo test — 待ちから外した（その tako queue は 125 で終わる）".into(),
        ),
        (
            ReplyNote::QueueCancelled {
                id: "4242".into(),
                label: "cargo build".into(),
                waiting: false,
            },
            "取り消した: 4242 cargo build — 子を止める（SIGTERM → 10 秒で SIGKILL）".into(),
        ),
        (
            ReplyNote::QueueAgentAlreadyStarted("5".into()),
            "ペイン 5 の agent はもう起こしている".into(),
        ),
        (
            ReplyNote::QueueAgentStartNow {
                pane: "5".into(),
                waited_s: 75,
                reason: Some("why".into()),
            },
            "ペイン 5 の agent を今すぐ起こす（待ち 1 分 15 秒・待っていた理由: why）".into(),
        ),
        (
            ReplyNote::QueueAgentStartNow {
                pane: "5".into(),
                waited_s: 5,
                reason: None,
            },
            "ペイン 5 の agent を今すぐ起こす（待ち 5 秒）".into(),
        ),
        (
            ReplyNote::QueueLimits(Box::new(tako_control::reply_note::QueueLimitsFields {
                max_jobs: "3".into(),
                reserve_gb: "3.6".into(),
                swap_guard_gb: "4".into(),
                swap_growth: None,
                max_wait_min: "120".into(),
                jobserver: "on".into(),
                configured: None,
            })),
            "同時 3 件・予約 3.6 GB・swap の警戒線 4 GB・待ちの上限 120 分・cargo の札 on（すべて機に合わせた既定）"
                .into(),
        ),
        (
            ReplyNote::QueueLimits(Box::new(tako_control::reply_note::QueueLimitsFields {
                max_jobs: "3".into(),
                reserve_gb: "3.6".into(),
                swap_guard_gb: "2".into(),
                swap_growth: Some(("256".into(), "120".into())),
                max_wait_min: "30".into(),
                jobserver: "on".into(),
                configured: None,
            })),
            "同時 3 件・予約 3.6 GB・swap の警戒線 2 GB（直近 120 秒で 256 MB 以上増えたら待つ）・\
             待ちの上限 30 分・cargo の札 on（すべて機に合わせた既定）"
                .into(),
        ),
        (
            ReplyNote::QueueLimits(Box::new(tako_control::reply_note::QueueLimitsFields {
                max_jobs: "2".into(),
                reserve_gb: "3.6".into(),
                swap_guard_gb: "4".into(),
                swap_growth: None,
                max_wait_min: "120".into(),
                jobserver: "-".into(),
                configured: Some("max_jobs=2".into()),
            })),
            "同時 2 件・予約 3.6 GB・swap の警戒線 4 GB・待ちの上限 120 分・cargo の札 -（設定: max_jobs=2）"
                .into(),
        ),
        (
            ReplyNote::QueuePriorityFrom {
                priority: "high".into(),
                from: "pane".into(),
                aged_from: None,
            },
            "high（ペインの既定）".into(),
        ),
        (
            ReplyNote::QueuePriorityFrom {
                priority: "high".into(),
                from: "job".into(),
                aged_from: Some("normal".into()),
            },
            "high（処理に付けた段 normal から待ちで上がった）".into(),
        ),
        (
            ReplyNote::QueuePriorityFrom {
                priority: "low".into(),
                from: "role".into(),
                aged_from: None,
            },
            "low（役割の既定）".into(),
        ),
        (
            ReplyNote::QueuePanePriorityChanged {
                pane: 3,
                priority: "low".into(),
                jobs: 2,
            },
            "ペイン 3 から出る処理の優先度の既定を low にした（順番待ちの中のそのペインの処理 2 件）".into(),
        ),
        (
            ReplyNote::QueueJobPriorityChanged {
                id: "4243".into(),
                label: "cargo test".into(),
                priority: "top".into(),
                position: Some(1),
            },
            "優先度: 4243 cargo test → top・待ち 1 番目".into(),
        ),
        (
            ReplyNote::QueueJobPriorityChanged {
                id: "4242".into(),
                label: "cargo build".into(),
                priority: "low".into(),
                position: None,
            },
            "優先度: 4242 cargo build → low".into(),
        ),
        (
            ReplyNote::QueuePriorityRunningNote(
                "走っている処理は止めない（優先度は待ちの並びにだけ効く）".into(),
            ),
            "走っている処理は止めない（優先度は待ちの並びにだけ効く）".into(),
        ),
        (
            ReplyNote::QueueNotArbiter(Some(tako_control::queue::NOT_ARBITER.into())),
            "順番待ち: この tako は順番待ちの調停役ではない".into(),
        ),
        (
            ReplyNote::QueueNotArbiter(None),
            "順番待ち: この tako は調停役ではない".into(),
        ),
        (
            ReplyNote::QueueSectionHead {
                running: 1,
                max_jobs: "3".into(),
                waiting: 2,
                reserve_gb: "3.6".into(),
                unmanaged: None,
            },
            "順番待ち: 実行 1 / 上限 3・待ち 2（予約 3.6 GB）".into(),
        ),
        (
            ReplyNote::QueueSectionHead {
                running: 1,
                max_jobs: "3".into(),
                waiting: 2,
                reserve_gb: "3.6".into(),
                unmanaged: Some("1".into()),
            },
            "順番待ち: 実行 1 / 上限 3・待ち 2（予約 3.6 GB）・順番待ちを通っていない重い処理 1".into(),
        ),
        (ReplyNote::QueuePane("3".into()), "ペイン 3".into()),
        (
            ReplyNote::QueueMemoryPeak {
                used: "1.2 GB".into(),
                peak: "2.0 GB".into(),
            },
            "1.2 GB（最大 2.0 GB）".into(),
        ),
        (
            ReplyNote::QueuePending {
                pending: "1.5 GB".into(),
                estimate: "3.5 GB".into(),
            },
            "まだ使っていない見込み 1.5 GB（見込み 3.5 GB）".into(),
        ),
        (
            ReplyNote::QueueRunningFlags {
                stalled: true,
                cancelling: true,
            },
            "停滞（枠を返した）・取り消し中".into(),
        ),
        (
            ReplyNote::QueueRunningFlags {
                stalled: false,
                cancelling: true,
            },
            "取り消し中".into(),
        ),
        (
            ReplyNote::QueueRunningRow(Box::new(tako_control::reply_note::QueueRunningRowFields {
                id: "4242".into(),
                label: "cargo build".into(),
                pane: Some("3".into()),
                ran_s: 65,
                progress: "  12/345".into(),
                mem: Some("1.2 GB".into()),
                pending: Some("pend".into()),
                share: "4".into(),
                flags: Some("flag".into()),
                eta: Some("eta".into()),
            })),
            "実行  4242  cargo build  ペイン 3  1 分 5 秒  12/345  1.2 GB  pend  取り分 4  [flag]  — eta"
                .into(),
        ),
        (
            ReplyNote::QueueRunningRow(Box::new(tako_control::reply_note::QueueRunningRowFields {
                id: "4242".into(),
                label: "cargo build".into(),
                pane: None,
                ran_s: 5,
                progress: String::new(),
                mem: None,
                pending: None,
                share: "4".into(),
                flags: None,
                eta: None,
            })),
            "実行  4242  cargo build  5 秒  取り分 4".into(),
        ),
        (
            ReplyNote::QueueWaitingRow(Box::new(tako_control::reply_note::QueueWaitingRowFields {
                position: "1".into(),
                id: "4243".into(),
                label: "cargo test".into(),
                pane: Some("3".into()),
                priority: "normal".into(),
                waited_s: 3,
                start: Some("start".into()),
                reason: Some("why".into()),
            })),
            "待ち 1  4243  cargo test  ペイン 3  normal  待ち 3 秒・start  — why".into(),
        ),
        (
            ReplyNote::QueueWaitingRow(Box::new(tako_control::reply_note::QueueWaitingRowFields {
                position: "2".into(),
                id: "4244".into(),
                label: "cargo clippy".into(),
                pane: None,
                priority: "low".into(),
                waited_s: 3700,
                start: None,
                reason: None,
            })),
            "待ち 2  4244  cargo clippy  low  待ち 1 時間 1 分".into(),
        ),
        (
            ReplyNote::QueueHeadReason("why".into()),
            "先頭が待つ理由: why".into(),
        ),
        (
            ReplyNote::QueueRecent {
                id: "4240".into(),
                label: "cargo build".into(),
                exit: Some("0".into()),
                ran_s: 125,
                peak: Some("2.0 GB".into()),
            },
            "直近: 4240  cargo build  終了 0（2 分 5 秒・最大 2.0 GB）".into(),
        ),
        (
            ReplyNote::QueueRecent {
                id: "4240".into(),
                label: "cargo build".into(),
                exit: None,
                ran_s: 125,
                peak: None,
            },
            "直近: 4240  cargo build  wrapper が消えた（2 分 5 秒）".into(),
        ),
        (
            ReplyNote::QueueGaveUp {
                id: "4239".into(),
                label: "cargo test".into(),
                waited_s: 7200,
                reason: Some("why".into()),
            },
            "直近の諦め: 4239  cargo test  待ち 2 時間 0 分  — why".into(),
        ),
        (
            ReplyNote::QueueGaveUpWhy("why".into()),
            "待っていた理由: why".into(),
        ),
        (
            ReplyNote::QueueBehindHead("why".into()),
            "前に並んでいる処理の後（先頭: why）".into(),
        ),
        (
            ReplyNote::QueueHolder(Box::new(tako_control::reply_note::QueueHolderFields {
                id: "4240".into(),
                label: "cargo build".into(),
                used: Some("1.2 GB".into()),
                peak: Some("2.0 GB".into()),
                pending: Some("1.5 GB".into()),
                estimate: Some("3.5 GB".into()),
                estimate_from: Some("history".into()),
                peak_passed: true,
                stalled: true,
            })),
            "押さえていた処理: 4240 cargo build（使用 1.2 GB・最大 2.0 GB・まだ使っていない見込み 1.5 GB・\
             見込み 3.5 GB（過去の記録）・ピーク後・停滞）"
                .into(),
        ),
        (
            ReplyNote::QueueHolder(Box::new(tako_control::reply_note::QueueHolderFields {
                id: "4241".into(),
                label: "cargo test".into(),
                used: None,
                peak: None,
                pending: None,
                estimate: Some("2.0 GB".into()),
                estimate_from: Some("shape".into()),
                peak_passed: false,
                stalled: false,
            })),
            "押さえていた処理: 4241 cargo test（使用 未計測・見込み 2.0 GB（同じ形の記録））".into(),
        ),
        (
            ReplyNote::QueueHolder(Box::new(tako_control::reply_note::QueueHolderFields {
                id: "4241".into(),
                label: "cargo test".into(),
                used: Some("512 MB".into()),
                peak: None,
                pending: None,
                estimate: Some("2.0 GB".into()),
                estimate_from: None,
                peak_passed: false,
                stalled: false,
            })),
            "押さえていた処理: 4241 cargo test（使用 512 MB・見込み 2.0 GB（区分の既定））".into(),
        ),
        (ReplyNote::QueueOwnerExternal(None), "tako の外".into()),
        (
            ReplyNote::QueueOwnerExternal(Some("Terminal".into())),
            "tako の外（Terminal）".into(),
        ),
        (
            ReplyNote::QueueMachineUnavailable(Some(
                "この OS ではまだ採れない（Windows は #2000 で対応）".into(),
            )),
            "機の状態: この OS ではまだ採れない（Windows は #2000 で対応）".into(),
        ),
        (
            ReplyNote::QueueMachineUnavailable(None),
            "機の状態: 採れない".into(),
        ),
        (
            ReplyNote::QueueMemoryLine(Box::new(tako_control::reply_note::QueueMemoryLineFields {
                used: "20.1 GB".into(),
                total: "36.0 GB".into(),
                app: "10.0 GB".into(),
                wired: "3.0 GB".into(),
                compressed: "2.0 GB".into(),
                available: "15.9 GB".into(),
                swap: Some(("1.0 GB".into(), "2.0 GB".into())),
                swap_growth: None,
                pressure: Some("normal".into()),
            })),
            "メモリ 20.1 GB / 36.0 GB（app 10.0 GB・wired 3.0 GB・圧縮 2.0 GB・空き 15.9 GB）  \
             swap 1.0 GB / 2.0 GB  メモリ圧 normal"
                .into(),
        ),
        (
            ReplyNote::QueueMemoryLine(Box::new(tako_control::reply_note::QueueMemoryLineFields {
                used: "20.1 GB".into(),
                total: "36.0 GB".into(),
                app: "10.0 GB".into(),
                wired: "3.0 GB".into(),
                compressed: "2.0 GB".into(),
                available: "15.9 GB".into(),
                swap: Some(("9.8 GB".into(), "11.0 GB".into())),
                swap_growth: Some(("0".into(), "118".into())),
                pressure: Some("normal".into()),
            })),
            "メモリ 20.1 GB / 36.0 GB（app 10.0 GB・wired 3.0 GB・圧縮 2.0 GB・空き 15.9 GB）  \
             swap 9.8 GB / 11.0 GB（直近 118 秒で +0 MB）  メモリ圧 normal"
                .into(),
        ),
        (
            ReplyNote::QueueMemoryLine(Box::new(tako_control::reply_note::QueueMemoryLineFields {
                used: "20.1 GB".into(),
                total: "36.0 GB".into(),
                app: "10.0 GB".into(),
                wired: "3.0 GB".into(),
                compressed: "2.0 GB".into(),
                available: "15.9 GB".into(),
                swap: None,
                swap_growth: None,
                pressure: None,
            })),
            "メモリ 20.1 GB / 36.0 GB（app 10.0 GB・wired 3.0 GB・圧縮 2.0 GB・空き 15.9 GB）".into(),
        ),
        (
            ReplyNote::QueueCpuLine {
                cpu: "35%".into(),
                cores: 18,
                load: Some("3.1 / 2.5 / 2.0".into()),
            },
            "CPU 35%（18 コア）  load 3.1 / 2.5 / 2.0".into(),
        ),
        (
            ReplyNote::QueueCpuLine {
                cpu: "?".into(),
                cores: 0,
                load: None,
            },
            "CPU ?（0 コア）".into(),
        ),
        (ReplyNote::QueueHeavyNone, "重い処理: なし".into()),
        (ReplyNote::QueueHeavyHeader(2), "重い処理 2 件:".into()),
        (
            ReplyNote::QueuePanesHeader,
            "ペインの上位（メモリの多い順）:".into(),
        ),
        (
            ReplyNote::QueuePaneRow {
                memory: "2.0 GB".into(),
                agent_mb: "1.0 GB".into(),
                heavy_mb: "512 MB".into(),
                owner: "owner".into(),
                agent: Some("claude".into()),
            },
            "2.0 GB（agent 1.0 GB・重い処理 512 MB）  owner  claude".into(),
        ),
        (
            ReplyNote::QueueExternalLine {
                memory: "3.0 GB".into(),
                processes: 12,
                heavy: 1,
            },
            "tako の外: 3.0 GB・12 本（重い処理 1 件）".into(),
        ),
        (
            ReplyNote::QueueScanLine {
                processes: 400,
                readable: 390,
                age_ms: 1500,
            },
            "走査: 400 本（読めた 390）・1.5 秒前".into(),
        ),
        (
            ReplyNote::QueueLaunchesHead {
                waiting: 1,
                starting: 1,
            },
            "agent の起動待ち: 待ち 1・立ち上がり中 1（逼迫が解けると起きる。今すぐ起こすには \
             tako queue start <ペイン>）"
                .into(),
        ),
        (
            ReplyNote::QueueLaunchWaitingRow(Box::new(tako_control::reply_note::QueueLaunchWaitingRowFields {
                position: "1".into(),
                pane: "5".into(),
                kind: "worker".into(),
                label: "w".into(),
                priority: "normal".into(),
                waited_s: 30,
                reason: "why".into(),
            })),
            "待ち 1  ペイン 5  worker  w  normal  待ち 30 秒  — why".into(),
        ),
        (
            ReplyNote::QueueLaunchStartingRow {
                pane: "6".into(),
                kind: "master".into(),
                label: "m".into(),
                since_s: 4,
                memory: Some("300 MB".into()),
            },
            "立ち上がり中  ペイン 6  master  m  4秒  300 MB".into(),
        ),
        (
            ReplyNote::QueueJobserverActive {
                free: "10".into(),
                tokens: "18".into(),
                holders: Some(3),
            },
            "cargo の札: 空き 10 / 18（札を持ちうる cargo 系 3 本）".into(),
        ),
        (
            ReplyNote::QueueJobserverRecount {
                free_before: "16".into(),
                added: true,
                count: 2,
                over: false,
            },
            "直近の数え直し: 空き 16 → +2（誰も持っていないのに足りない分を足した）".into(),
        ),
        (
            ReplyNote::QueueJobserverRecount {
                free_before: "16".into(),
                added: false,
                count: 1,
                over: true,
            },
            "直近の数え直し: 空き 16 → -1（多すぎた分を抜いた）".into(),
        ),
        (
            ReplyNote::QueueJobserverFollower("18".into()),
            "cargo の札: 先行の tako の札を使う（総数 18）".into(),
        ),
        (
            ReplyNote::QueueJobserverOff {
                code: Some("setting".into()),
                ja: "設定 resources.jobserver が off（`tako queue limits --jobserver on` で戻す）".into(),
            },
            "cargo の札: 配っていない — 設定 resources.jobserver が off（`tako queue limits --jobserver on` で戻す）"
                .into(),
        ),
        (
            ReplyNote::QueueWaitReason {
                code: Some("memory".into()),
                ja: "空きメモリ不足（空き 1.0 GB・必要 3.5 GB・予約 3.6 GB）".into(),
            },
            "空きメモリ不足（空き 1.0 GB・必要 3.5 GB・予約 3.6 GB）".into(),
        ),
        (
            ReplyNote::QueueEta {
                ja: "あと約 9 分（前回 10 分）".into(),
                state: "remaining".into(),
                remaining_s: Some(540),
                previous_s: Some(600),
                from_progress: false,
                progress: None,
                ran_s: 60,
            },
            "あと約 9 分（前回 10 分）".into(),
        ),
        (
            ReplyNote::QueueEta {
                ja: "あと約 4 分（進み 120/345 からの見込み）".into(),
                state: "remaining".into(),
                remaining_s: Some(240),
                previous_s: None,
                from_progress: true,
                progress: Some((120, 345)),
                ran_s: 130,
            },
            "あと約 4 分（進み 120/345 からの見込み）".into(),
        ),
        (
            ReplyNote::QueueEta {
                ja: "前回より長くかかっている（経過 12 分・前回 10 分）".into(),
                state: "overrun".into(),
                remaining_s: None,
                previous_s: Some(600),
                from_progress: false,
                progress: None,
                ran_s: 720,
            },
            "前回より長くかかっている（経過 12 分・前回 10 分）".into(),
        ),
        (
            ReplyNote::QueueEta {
                ja: "経過 45 秒（見込みなし）".into(),
                state: "unknown".into(),
                remaining_s: None,
                previous_s: None,
                from_progress: false,
                progress: None,
                ran_s: 45,
            },
            "経過 45 秒（見込みなし）".into(),
        ),
        (
            ReplyNote::QueueStartEta {
                ja: "開始まで約 19 分".into(),
                start_s: 1140,
            },
            "開始まで約 19 分".into(),
        ),
        (
            ReplyNote::QueueStartEta {
                ja: "空き次第すぐ開始の見込み".into(),
                start_s: 0,
            },
            "空き次第すぐ開始の見込み".into(),
        ),
        (
            ReplyNote::UsageIndexBuilt {
                files: 120,
                mb: 300,
                elapsed_ms: 4200,
            },
            "使用量の索引を作った（会話記録 120 本・300 MB を 4.2 秒。次からは追記された分だけを読む）".into(),
        ),
        (
            ReplyNote::UsageHeader,
            "利用制限の観測（tako mod の報告と codex の rollout。% か解除時刻が変わったときだけ記録）と使用量の内訳"
                .into(),
        ),
        (
            ReplyNote::UsageNotRecording(Some("TAKO_2192_S1_LEGACY".into())),
            "記録していない（TAKO_2192_S1_LEGACY が立っている）".into(),
        ),
        (
            ReplyNote::UsageNotRecording(None),
            "記録していない（A/B の env が立っている）".into(),
        ),
        (
            ReplyNote::UsageNoObservations,
            "まだ観測が無い。tako mod の効いた claude のペインが利用制限を報告すると記録が始まる\
             （mod の状態は tako mod）"
                .into(),
        ),
        (
            ReplyNote::UsageLoginLine {
                label: "A".into(),
                codex: false,
                login: "0123456789ab".into(),
                config_dir: false,
                observations: 3,
                sessions: Some(2),
            },
            "ログイン A（鍵 0123456789ab）  観測 3 点・会話 2 本".into(),
        ),
        (
            ReplyNote::UsageLoginLine {
                label: "B".into(),
                codex: true,
                login: "ba9876543210".into(),
                config_dir: true,
                observations: 0,
                sessions: None,
            },
            "ログイン B（codex・鍵 ba9876543210 = 資格情報を読めず設定 dir で束ねた）  観測 0 点".into(),
        ),
        (
            ReplyNote::UsageWindowRest {
                resets: "12:02".into(),
                expired: false,
                observed: "11:12".into(),
                observations: 2,
            },
            "解除 12:02  最新の観測 11:12（2 点）".into(),
        ),
        (
            ReplyNote::UsageWindowRest {
                resets: "11:01".into(),
                expired: true,
                observed: "11:02".into(),
                observations: 1,
            },
            "解除 11:01（過ぎた = 今の窓の値ではない）  最新の観測 11:02（1 点）".into(),
        ),
        (
            ReplyNote::UsageAmount {
                usd: "$12.35".into(),
                tokens: "1.23".into(),
                output: "4.6".into(),
                responses: 10,
                sessions: 2,
                unpriced: Some("5".into()),
            },
            "API 換算 $12.35・トークン 1.23（出力 4.6）・応答 10・会話 2・単価不明 5".into(),
        ),
        (
            ReplyNote::UsageAmount {
                usd: "$0.00".into(),
                tokens: "0".into(),
                output: "0".into(),
                responses: 0,
                sessions: 0,
                unpriced: None,
            },
            "API 換算 $0.00・トークン 0（出力 0）・応答 0・会話 0".into(),
        ),
        (
            ReplyNote::UsageShareHeadNote { period: false },
            "（% は今の窓のうち各段が使った分・+ は推定）".into(),
        ),
        (
            ReplyNote::UsageShareHeadNote { period: true },
            "（% は期間に重なる窓の延べ・+ は推定）".into(),
        ),
        (
            ReplyNote::UsageMoreGroups(3),
            "ほか 3 件（--limit で増やせる）".into(),
        ),
        (
            ReplyNote::UsageNoUsageInPeriod,
            "この期間の使用量は無い".into(),
        ),
        (
            ReplyNote::UsageOutsideLabel,
            "tako の外（区間にローカルの使用量が無いのに増えた分）".into(),
        ),
        (
            ReplyNote::UsageEstimatedLabel,
            "推定の合計（観測の区間の外 = 最後の観測より後・観測の無い窓）".into(),
        ),
        (
            ReplyNote::UsageShareUnavailable("5h".into()),
            "5h の按分: このログインの観測が無いので % を出していない".into(),
        ),
        (
            ReplyNote::UsageShareLine(Box::new(tako_control::reply_note::UsageShareLineFields {
                label: "7d".into(),
                head: tako_control::UsageShareHead::Latest(12.0),
                allocated: 12.0,
                outside: 0.0,
                estimated: None,
                per_usd: None,
                per_tokens: Some("16.7".into()),
                intervals: 3,
                quartiles: None,
                unestimated_usd: None,
            })),
            "7d の按分: 今の窓 12.0% = 段 12.0 + tako の外 0.0・1% あたり トークン 16.7（区間 3 本）".into(),
        ),
        (
            ReplyNote::UsageShareLine(Box::new(tako_control::reply_note::UsageShareLineFields {
                label: "5h".into(),
                head: tako_control::UsageShareHead::Period(30.0),
                allocated: 25.0,
                outside: 5.0,
                estimated: Some(0.4),
                per_usd: Some(1.5),
                per_tokens: None,
                intervals: 4,
                quartiles: Some((1.2, 1.8)),
                unestimated_usd: Some(0.75),
            })),
            "5h の按分: 期間の延べ 30.0% = 段 25.0 + tako の外 5.0・推定 +0.4・1% あたり API 換算 $1.50\
             （区間 4 本・直近の窓の四分位 $1.20〜$1.80）・% へ直せない API 換算 $0.75"
                .into(),
        ),
        (
            ReplyNote::UsageShareLine(Box::new(tako_control::reply_note::UsageShareLineFields {
                label: "7d".into(),
                head: tako_control::UsageShareHead::NoWindow,
                allocated: 0.0,
                outside: 0.0,
                estimated: None,
                per_usd: Some(2.0),
                per_tokens: None,
                intervals: 1,
                quartiles: None,
                unestimated_usd: None,
            })),
            "7d の按分: 観測した今の窓が無い = 段 0.0 + tako の外 0.0・1% あたり API 換算 $2.00（区間 1 本）".into(),
        ),
        (
            ReplyNote::UsageRecorded {
                observations: 3,
                from: "11:02".into(),
                to: "11:12".into(),
            },
            "記録 3 点（11:02 〜 11:12）".into(),
        ),
        (
            ReplyNote::UsageUnreadableLines(2),
            "読めない行 2 行を飛ばした（書きかけ・壊れた行）".into(),
        ),
        (
            ReplyNote::UsageBy("issue".into()),
            "段: issue（既定は project）".into(),
        ),
        (ReplyNote::UsageNoteLabel, "注".into()),
        (
            ReplyNote::UsageNotePrice("2026-10-15".into()),
            "api_usd は API 換算（モデル別の単価 × 5 成分。単価表 2026-10-15）で、サブスクリプションの請求額ではない"
                .into(),
        ),
        (
            ReplyNote::UsageNoteUnpriced("gpt-x / o9".into()),
            "単価表に無いモデル（gpt-x / o9）は API 換算に含めず unpriced_tokens に数えた".into(),
        ),
        (
            ReplyNote::UsageNoteShareScope { period: false },
            "limit_share は観測した % の増分を、観測点の間の区間の使用量（API 換算）の比で段へ配った値。\
             範囲は枠（5h / 7d）ごとの今の窓の、期間に重なる分。今の窓を丸ごと見るときは段の合計 + tako の外 = 最新の観測"
                .into(),
        ),
        (
            ReplyNote::UsageNoteShareScope { period: true },
            "limit_share は観測した % の増分を、観測点の間の区間の使用量（API 換算）の比で段へ配った値。\
             範囲は期間に重なるすべての窓の延べ（窓をまたぐと 100% を超えうる）"
                .into(),
        ),
        (
            ReplyNote::UsageNoteOutside,
            "outside（tako の外）は区間にローカルの使用量が無いのに % が増えた分（claude.ai・別の PC など）。\
             estimated（推定）は観測の区間の外（最後の観測より後・観測の無い窓）の使用量を、直近 7 日の区間の \
             1% あたりの API 換算の中央値で割った値"
                .into(),
        ),
        (
            ReplyNote::UsageNoteMissing(vec![
                ("A".into(), "5h".into()),
                ("B".into(), "5h / 7d".into()),
            ]),
            "観測の無いログインと枠は % を出していない: ログイン A（5h）・ログイン B（5h / 7d）。\
             tako mod の効いた claude のペインが利用制限を報告すると記録が始まる"
                .into(),
        ),
        (
            ReplyNote::UsageNoteCodexMissing(vec![("C".into(), "5h".into())]),
            "codex のログインで rollout の rate_limits にその枠が出ていないものは % を出していない: \
             ログイン C（5h）（プランが週の枠だけ等）"
                .into(),
        ),
        (
            ReplyNote::UsageNoteCodex,
            "codex は rollout の token_count の累積の差分を使用量に、rate_limits を観測にして過去の分まで配る。\
             codex のモデルは単価表に無いので API 換算は出ず、% は生トークンの比で配る。rollout はどのログインで\
             使ったかを持たないので、過去の分も今の auth.json のログインへ寄せる"
                .into(),
        ),
        (
            ReplyNote::UsageNoteUnestimated,
            "unestimated_usd / unestimated_tokens は観測の区間の外の使用量のうち、係数が無く % へ直せなかった分"
                .into(),
        ),
        (
            ReplyNote::UsageNoteIndexLocked,
            "ほかの更新（CLI / GUI の背景）が索引を読み進めている最中なので、今ある索引で答えた".into(),
        ),
        (
            ReplyNote::UsageNoteIndexPending { files: 12, mb: 340 },
            "索引はまだ読み途中（残り 12 本・340 MB）。GUI が背景で続ける（CLI は tako usage で追いつく）"
                .into(),
        ),
        // #2365 の続き: `tako queue <コマンド>` の進みの行（`queue_wrapper::waiting_line` / `run_with` /
        // `run_direct` が直書きしていた文。前置き `tako queue: ` は呼び手）。部品（`start` / `why` / `head`）は
        // 呼び手が同じ言語で組んで渡すので、見本は ASCII
        (
            ReplyNote::QueueWaitLine(Box::new(tako_control::reply_note::QueueWaitLineFields {
                position: 1,
                waiting: 3,
                running: 3,
                max_jobs: 3,
                unmanaged: 1,
                waited_s: 72,
                start: None,
                why: "why".into(),
            })),
            "待ち 1 番目（待ち 3 件・実行 3/3・tako の外 1・1 分 12 秒）— why".into(),
        ),
        (
            ReplyNote::QueueWaitLine(Box::new(tako_control::reply_note::QueueWaitLineFields {
                position: 2,
                waiting: 2,
                running: 1,
                max_jobs: 3,
                unmanaged: 0,
                waited_s: 5,
                start: Some("start".into()),
                why: "why".into(),
            })),
            "待ち 2 番目（待ち 2 件・実行 1/3・5 秒・start）— why".into(),
        ),
        (
            ReplyNote::QueueAheadOf {
                ahead: 2,
                head: Some("head".into()),
            },
            "前に 2 件（先頭: head）".into(),
        ),
        (
            ReplyNote::QueueAheadOf {
                ahead: 1,
                head: None,
            },
            "前に 1 件".into(),
        ),
        (
            ReplyNote::QueueStarted {
                waited_s: 72,
                share: 6,
            },
            "開始（待ち 1 分 12 秒・取り分 6）".into(),
        ),
        (
            ReplyNote::QueueStarted {
                waited_s: 5,
                share: 0,
            },
            "開始（待ち 5 秒）".into(),
        ),
        (
            ReplyNote::QueueNoCommand,
            "走らせるコマンドが無い（例: tako queue cargo build）".into(),
        ),
        (
            ReplyNote::QueueSpawnFailed {
                program: "nosuch".into(),
                error: "No such file or directory (os error 2)".into(),
            },
            "nosuch を起動できない: No such file or directory (os error 2)".into(),
        ),
        (
            ReplyNote::QueueRunOffline,
            "tako が起動していないので、順番待ちせずに走らせる".into(),
        ),
        (
            ReplyNote::QueueRunUnresponsive(30),
            "tako が 30 秒応答しないので、順番待ちせずに走らせる（GUI が固まっている可能性）".into(),
        ),
        (
            ReplyNote::QueueRunRejected("unknown action".into()),
            "順番待ちを受けていない（unknown action）ので、そのまま走らせる".into(),
        ),
        (
            ReplyNote::QueueCancelledWhileWaiting,
            "待っている間に取り消された".into(),
        ),
        (ReplyNote::QueueLeftOnSignal, "待ちから外れた（シグナル）".into()),
        (
            ReplyNote::QueueGaveUpAfter {
                waiting: 3,
                waited_s: 1800,
            },
            "3 件待ちのまま 30 分 0 秒 たったので諦める。空いたらもう一度（`tako queue` で状況）".into(),
        ),
        (
            ReplyNote::QueueRunLost {
                unresponsive: true,
                grace_s: 60,
            },
            "順番待ちの調停役が応答しないまま 60 秒たったので、待たずに走らせる".into(),
        ),
        (
            ReplyNote::QueueRunLost {
                unresponsive: false,
                grace_s: 60,
            },
            "順番待ちの調停役を見失ったまま 60 秒たったので、待たずに走らせる".into(),
        ),
        (
            ReplyNote::QueueStoppingCancelled(10),
            "取り消されたので子を止める（SIGTERM → 10 秒で SIGKILL）".into(),
        ),
        // #2365 の続き: `tako search` / `tako jump` の枠（#2365 より前の `main.rs` の直書きを見本の値で展開した文）
        (
            ReplyNote::SearchOpened {
                path: "src/a.rs".into(),
                line: "12".into(),
                column: "3".into(),
                landing: "new-pane".into(),
            },
            "開いた: src/a.rs:12:3（new-pane）".into(),
        ),
        (
            ReplyNote::SearchCleared(true),
            "右パネルの検索結果を閉じた".into(),
        ),
        (
            ReplyNote::SearchCleared(false),
            "閉じる検索結果は無かった".into(),
        ),
        (
            ReplyNote::SearchPanelEmpty,
            "右パネルに検索結果は無い（tako search <検索語> --show で出す）".into(),
        ),
        (
            ReplyNote::SearchRunning("foo".into()),
            "検索中: foo".into(),
        ),
        (
            ReplyNote::SearchFailed("bad regex".into()),
            "検索できなかった: bad regex".into(),
        ),
        (
            ReplyNote::SearchNotFound("40".into()),
            "見つからなかった（40 ファイルを探した）".into(),
        ),
        (
            ReplyNote::SearchFound {
                total: 7,
                files: "3".into(),
                ms: "12".into(),
            },
            "7 件（3 ファイル・12 ms）".into(),
        ),
        (
            ReplyNote::SearchStoppedLimit(5000),
            "上限 5000 件で打ち切り（--path で範囲を狭めるか検索語を絞る）".into(),
        ),
        (
            ReplyNote::SearchStoppedTime(10),
            "所要の上限（10 秒）で打ち切り".into(),
        ),
        (
            ReplyNote::SearchCancelled,
            "取り消された（次の検索が始まった / 閉じられた）".into(),
        ),
        (
            ReplyNote::SearchMore(93),
            "ほか 93 件（--limit 0 で全部）".into(),
        ),
        (
            ReplyNote::SearchSkipped {
                binary: 1,
                too_large: 0,
                unreadable: 2,
            },
            "探していない: バイナリ 1・読めない 2".into(),
        ),
        (
            ReplyNote::SearchSkipped {
                binary: 0,
                too_large: 4,
                unreadable: 0,
            },
            "探していない: 大きすぎる 4".into(),
        ),
        (
            ReplyNote::ReplaceRowStatus("stale".into()),
            "（stale）".into(),
        ),
        (
            ReplyNote::ReplaceNotApplied {
                path: "b.txt".into(),
                reason: "read-only".into(),
            },
            "当てない: b.txt — read-only".into(),
        ),
        (
            ReplyNote::ReplaceViaBuffer {
                pane: "5".into(),
                path: "a.rs".into(),
            },
            "編集中のペイン 5 に当てる: a.rs".into(),
        ),
        (
            ReplyNote::ReplaceMoreLines(3),
            "ほか 3 行（--limit 0 で全部）".into(),
        ),
        (
            ReplyNote::UndoHeader {
                id: "2".into(),
                query: "foo".into(),
                replacement: "bar".into(),
            },
            "置換 #2（foo → bar）".into(),
        ),
        (
            ReplyNote::UndoBackup("/tmp/x".into()),
            "（退避: /tmp/x）".into(),
        ),
        (
            ReplyNote::JumpHistoryEmpty,
            "ジャンプ履歴は空（行を指定して開くと積まれる: tako open <file> --line <行>）".into(),
        ),
        (
            ReplyNote::JumpPaneClosed,
            "（ペインは閉じた。戻ると開き直す）".into(),
        ),
        (
            ReplyNote::JumpSkippedMissing("a.rs:3".into()),
            "読み飛ばした（ファイルが無い）: a.rs:3".into(),
        ),
        (
            ReplyNote::JumpReopened,
            "（閉じたペインの項目なので開き直した）".into(),
        ),
        (
            ReplyNote::JumpNothingToMove,
            "移れる履歴が無い".into(),
        ),
        // #2365 の続き: context-budget / test-residue の枠（旧文は `main.rs` の書式をそのまま展開）
        (
            ReplyNote::BudgetHeader {
                items: 5,
                tokens: 51234,
            },
            "起動時ロード: 5 項目 / 概算 51234 トークン".into(),
        ),
        (
            ReplyNote::BudgetItemRow {
                path: "~/w/AGENTS.md".into(),
                bytes: 1234,
                tokens: 308,
                kind: "agents_guide".into(),
            },
            format!(
                "{:<40} {:>7} bytes / 約 {:>6} tok  [{}]",
                "~/w/AGENTS.md", 1234, 308, "agents_guide"
            ),
        ),
        (
            ReplyNote::BudgetOver {
                metric: "entries".into(),
                actual: 25,
                limit: 20,
                note: "N".into(),
            },
            "超過 entries: 25 > 20（N）".into(),
        ),
        (ReplyNote::BudgetWithin, "予算内".into()),
        (
            ReplyNote::BudgetProposal {
                path: "AGENTS.md".into(),
                next_step: "S".into(),
            },
            "提案 AGENTS.md: S".into(),
        ),
        (ReplyNote::BudgetDryRun, "（dry-run: 書き込まない）".into()),
        (
            ReplyNote::BudgetUnchanged("p.md".into()),
            "p.md: 変更なし（予算内）".into(),
        ),
        (
            ReplyNote::BudgetMoved {
                path: "p.md".into(),
                before: 25,
                kept: 20,
                archived: 5,
                preserved: true,
            },
            "p.md: 25 件 → 残 20 件 / archive へ 5 件（総数保存: はい）".into(),
        ),
        (
            ReplyNote::BudgetMoved {
                path: "p.md".into(),
                before: 25,
                kept: 20,
                archived: 4,
                preserved: false,
            },
            "p.md: 25 件 → 残 20 件 / archive へ 4 件（総数保存: いいえ）".into(),
        ),
        (
            ReplyNote::BudgetBytes {
                before: 2000,
                after: 1500,
                tokens_before: 500,
                tokens_after: 375,
            },
            "2000 → 1500 bytes（約 500 → 375 トークン）".into(),
        ),
        (
            ReplyNote::BudgetAgedOut(2),
            "保持期間を過ぎて archive から削除: 2 行".into(),
        ),
        (
            ReplyNote::BudgetToArchive("- 2026-10-01 #1 a".into()),
            "移送予定 - 2026-10-01 #1 a".into(),
        ),
        (ReplyNote::BudgetFilesChanged(1), "変更したファイル: 1".into()),
        (
            ReplyNote::ResidueTempDir("/tmp/".into()),
            "一時ディレクトリ: /tmp/".into(),
        ),
        (ReplyNote::ResidueNone, "残骸はありません".into()),
        (
            ReplyNote::ResidueTotal {
                count: 4,
                bytes: "5 B".into(),
            },
            "残骸: 4 件 / 5 B".into(),
        ),
        (
            ReplyNote::ResidueKindRow {
                prefix: "tako-test-data-".into(),
                width: 23,
                count: 2,
                bytes: "1.5 KB".into(),
                removable: 1,
                note: "N".into(),
            },
            format!(
                "{:<23} {:>5} 件 / {:>9}（消せる 1）  N",
                "tako-test-data-", 2, "1.5 KB"
            ),
        ),
        (
            ReplyNote::ResidueSkipped {
                count: 1,
                detail: "D".into(),
            },
            "見送り 1 件: D".into(),
        ),
        (
            ReplyNote::ResidueRecheck,
            "消す直前の再判定で対象から外れた".into(),
        ),
        (
            ReplyNote::ResidueRemoved {
                count: 2,
                bytes: "3 B".into(),
                failed: 0,
                error: None,
            },
            "消した: 2 件 / 3 B（失敗 0）".into(),
        ),
        (
            ReplyNote::ResidueRemoved {
                count: 1,
                bytes: "3 B".into(),
                failed: 1,
                error: Some("Permission denied (os error 13)".into()),
            },
            "消した: 1 件 / 3 B（失敗 1: Permission denied (os error 13)）".into(),
        ),
        (
            ReplyNote::ResidueRemovable {
                count: 1,
                bytes: "3 B".into(),
            },
            "消せる: 1 件 / 3 B（まだ 1 つも消していない）".into(),
        ),
        (
            ReplyNote::ResidueApplyHint,
            "いま消す: tako test-residue --apply".into(),
        ),
        // #2365 の続き: remote start / stop / status の枠（旧文は `main.rs` の書式をそのまま展開。
        // 行頭の改行と字下げは呼び手が付ける）
        (
            ReplyNote::RemoteRenewed(4242),
            "旧版のまま動いていたリモート daemon（PID 4242）を止めて、新版で起動し直しました。".into(),
        ),
        (
            ReplyNote::RemoteQrSaved("/tmp/s/tako-remote-qr.png".into()),
            "QR コードを生成しました: /tmp/s/tako-remote-qr.png".into(),
        ),
        (ReplyNote::RemoteQrScan, "スマホでスキャンしてください。".into()),
        (
            ReplyNote::RemoteQrFailed("disk full".into()),
            "QR コード画像の生成に失敗: disk full".into(),
        ),
        (
            ReplyNote::RemoteUrlPermanent,
            "この URL は恒久固定で secret を含みません（Tailscale MagicDNS 名。tailnet 内限定）。".into(),
        ),
        (
            ReplyNote::RemotePhoneTailscale,
            "スマホ側にも Tailscale アプリを入れ、同じアカウントでログインしてください。".into(),
        ),
        (
            ReplyNote::RemotePairingDialog,
            "初回アクセス時は Mac の画面にペアリング承認ダイアログが表示されます。".into(),
        ),
        (
            ReplyNote::RemoteAutoRestore,
            "tako や Mac を再起動しても、この状態は自動で戻ります（`tako remote stop` で解除）。".into(),
        ),
        (ReplyNote::RemoteStopped, "リモートサーバーを停止しました".into()),
        (
            ReplyNote::RemoteAutostartFailed {
                attempts: 5,
                detail: "D".into(),
            },
            "前回の起動状態へ自動で戻せませんでした（5 回試行）: D".into(),
        ),
        (
            ReplyNote::RemoteAutostartNextStep,
            "次の一手: `tako remote start` で手動起動できます".into(),
        ),
        // #2841: 新しい注記（#2365 より前の文は無いので今の日本語）
        (
            ReplyNote::WatchNoteKeyDialog,
            "番号もカーソルも無くキーの案内で答えるダイアログ（tako が選んだ選択肢のキーを 1 つ送る）"
                .into(),
        ),
        (
            ReplyNote::WatchNoteKeyHintOffscreen,
            "ダイアログがペインより高くキーの案内が画面外（選択肢は実測の既定の並び。番号で応答する）"
                .into(),
        ),
        (
            ReplyNote::DialogAutoModeUnchecked,
            "worker の claude は auto mode だが、その安全確認（サーバー側）がこのセッションでは使えない\
             （原因は title。ANTHROPIC_BASE_URL のゲートウェイ経由・実験的 beta の無効化・組織の方針など）。\
             「stay in auto mode」（Enter）= auto mode のまま進める。以後は確認が要る操作ごとに承認\
             ダイアログ（WORKER_PERMISSION。既定は No）が出るので 1 件ずつ respond する。\
             「leave for accept edits mode and stop」（shift+Tab）= accept edits mode へ移ってこの\
             ターンを止める（安全確認なしで編集や作業フォルダ内の rm / mv が通る。許可モードが変わるので\
             利用者に確かめる）。「cancel」（Esc）= このターンを止める（auto mode のまま。次に確認が要る\
             操作でまた同じ確認が出る）。worker を止めずに進めるなら stay in auto mode"
                .into(),
        ),
        // #2891: 新しい注記（#2365 より前の文は無いので今の日本語。見本は Issue の再現 1 = setup の既定 +
        // `--worker-effort medium`）
        (
            ReplyNote::WorkerSettingUnused {
                profile: "default".into(),
                setting: tako_control::orchestrator::UnusedWorkerSetting {
                    field: tako_control::orchestrator::WorkerLaunchField::Effort,
                    value: "medium".into(),
                    reason: tako_control::orchestrator::UnusedWorkerReason::Policy,
                    policy: tako_control::orchestrator::WorkerModelPolicy::Inherit,
                    agent: tako_control::orchestrator::WorkerAgent::Claude,
                    effective: Some("high".into()),
                    source: tako_control::orchestrator::LaunchValueSource::AgentConfig,
                    account: None,
                },
            },
            "worker_effort（medium）は worker_model_policy が inherit のあいだ使われません（使うのは fixed のときだけ）。\
             既定の worker（claude）の effort は high（worker_agents.claude.effort）です。\n  \
             変えるなら `tako orchestrator profiles set default --agent claude --agent-effort medium`"
                .into(),
        ),
        // #2907: 新しい注記（#2365 より前の文は無いので今の日本語。見本は Issue の再現 = setup の既定 +
        // `--agent claude --agent-effort medium` と、未登録のアカウント）
        (
            ReplyNote::WorkerPolicyResolved {
                policy: tako_control::orchestrator::WorkerModelPolicy::Inherit,
                worker: Box::new(tako_control::orchestrator::DefaultWorkerLaunch {
                    agent: tako_control::orchestrator::WorkerAgent::Claude,
                    model: "(claude CLI default)".into(),
                    model_value: None,
                    effort: "medium".into(),
                    model_origin: None,
                    effort_origin: Some(tako_control::orchestrator::WorkerValueOrigin::AgentConfig(
                        tako_control::orchestrator::WorkerAgent::Claude,
                    )),
                }),
            },
            "worker モデルポリシー: inherit（worker の既定: (claude CLI default) / medium。effort は worker_agents.claude）"
                .into(),
        ),
        (
            ReplyNote::WorkerPolicyUnresolved {
                policy: tako_control::orchestrator::WorkerModelPolicy::Fixed,
                why: tako_control::orchestrator::ConfigError::AccountNotFound("acct".into()),
            },
            "worker モデルポリシー: fixed（worker の既定を決められない: アカウント 'acct' が accounts.yaml に見つからない）"
                .into(),
        ),
        // #2912: 新しい注記（#2365 より前の文は無いので今の日本語）
        (
            ReplyNote::McpLaunchUnwritable(SessionRefusal::McpSettingsDir {
                dir: "/tmp/d".into(),
                error: "Permission denied (os error 13)".into(),
            }),
            "tako の MCP を起動の行で渡す設定ファイルを書けなかったので、今回は claude の設定 dir の\
             登録に頼って起動する（登録が無ければ tako のツールが出ない）: \
             /tmp/d を作れない: Permission denied (os error 13)"
                .into(),
        ),
        (
            ReplyNote::McpLaunchNoDataDir,
            "tako の MCP を起動の行で渡す設定ファイルの置き場が無いので、今回は claude の設定 dir の\
             登録に頼って起動する（登録が無ければ tako のツールが出ない）: データディレクトリを特定できない"
                .into(),
        ),
        // #3026: 新しい注記（#2365 より前の文は無いので今の日本語）
        (
            ReplyNote::PreviewClosedDuringSave {
                pane: 7,
                label: "host:/srv/a.txt".into(),
            },
            "保存の途中でプレビュー（ペイン 7）が閉じられた。host:/srv/a.txt への書き戻しは済んでいる".into(),
        ),
        // #3086: 新しい注記（#2365 より前の文は無いので今の日本語）
        (
            ReplyNote::DialogCommandWindow,
            "スラッシュコマンド（slash_command）が開いた Claude Code のローカルの窓で、AI の問いではない\
             （人か送り手が打ったコマンド）。選ぶとログイン・既定のモデル・設定などが替わるので、自分で\
             開いたのでなければ選ばず人に任せる。閉じるなら keys: [\"Escape\"]（CLI は \
             tako send --pane <N> --key Escape）。自分で開いて選ぶなら respond で番号かラベルを明示する"
                .into(),
        ),
    ]
}

/// #2365 の続き: `resend_command` はコピーして打つコマンドなので、日英で違うのはプレースホルダだけ
/// （本体・引用・ペイン番号は同じ）。運用メモの肥大の英語は、前から表示言語で組んでいた旧
/// `tako_core::handoff::profile_memo_warning_in` の英語の腕とバイト一致（英語表示の出力も変えない）
#[test]
fn 再送コマンドは日英でプレースホルダだけが違い肥大の英語は旧文と一致() {
    for pane in [0u64, 41, u64::MAX] {
        let n = ReplyNote::ResendCommand { pane };
        let (ja, en) = (n.text_in(Lang::Ja), n.text_in(Lang::En));
        assert_eq!(
            ja,
            format!("tako send --pane {pane} '<同じ依頼文>'"),
            "{}",
            reply_note_where(&n, Lang::Ja)
        );
        assert_eq!(
            en,
            ja.replace("<同じ依頼文>", "<same prompt>"),
            "{}: プレースホルダ以外が日本語と違う",
            reply_note_where(&n, Lang::En)
        );
    }
    let n = ReplyNote::ProfileMemoOversized {
        profile: "p".into(),
        lines: 81,
    };
    assert_eq!(
        n.text_in(Lang::En),
        "The profile operating memo handoff/p.md is 81 lines (target 80). Move project-specific \
         content into handoff/projects/<project-key>.md, which only reaches the master that owns \
         that project",
        "{}",
        reply_note_where(&n, Lang::En)
    );
}

/// `ReplyNote` の日英の対を書いた行
fn reply_note_where(n: &ReplyNote, lang: Lang) -> String {
    where_written(
        REPLY_NOTE_SRC,
        REPLY_NOTE_PATH,
        "impl ReplyNote {",
        &format!("{n:?}"),
        lang,
    )
}

#[test]
fn 応答の注記は全バリアントが日英を持ち日本語は2365より前の固定文とバイト一致() {
    let table = reply_note_table();
    let samples: Vec<ReplyNote> = table.iter().map(|(n, _)| n.clone()).collect();
    covers_every(&samples, reply_note_index, REPLY_NOTE_VARIANTS, "ReplyNote");
    let mut failures = Vec::new();
    for (n, old) in &table {
        let (ja, en) = (n.text_in(Lang::Ja), n.text_in(Lang::En));
        if ja != *old {
            failures.push(format!(
                "{}: {n:?} の日本語が #2365 より前と違う\n  want: {old}\n  got:  {ja}",
                reply_note_where(n, Lang::Ja)
            ));
        }
        if let Some(c) = has_japanese(&en) {
            failures.push(format!(
                "{}: {n:?} の英語に日本語（{c}）が混ざる: {en}",
                reply_note_where(n, Lang::En)
            ));
        }
        if en.trim().is_empty() || ja == en {
            failures.push(format!(
                "{}: {n:?} の英語が空か日本語と同じ文（英語の書き忘れ）: {en}",
                reply_note_where(n, Lang::En)
            ));
        }
        // dispatch は `to_string()` で載せる = 組んだその場の表示言語の文（言語のグローバルは
        // `display_follows_the_display_language` が動かすので、日英のどちらかであることだけを見る）
        let shown = String::from(n.clone());
        if shown != ja && shown != en {
            failures.push(format!(
                "{n:?}: String への変換が日英どちらの文とも違う: {shown}"
            ));
        }
    }
    report_all(failures);
}

/// 注記の中身の言語: Remote Control の理由・次の一手（日英の `Note`）は枠と同じ言語で載る。
/// 突然死からの復旧の断りの「agent 未記録」も同じ言語（記録の無い worker）
#[test]
fn 応答の注記の中身は枠と同じ言語で載る() {
    for lang in [Lang::Ja, Lang::En] {
        for n in [
            ReplyNote::ProfileRemoteControlBlocked {
                detail: "ANTHROPIC_API_KEY".into(),
                reason: RC_REASON,
                next_step: RC_NEXT,
            },
            ReplyNote::SpawnRemoteControlBlocked {
                detail: "ANTHROPIC_API_KEY".into(),
                reason: RC_REASON,
                next_step: RC_NEXT,
            },
        ] {
            let text = n.text_in(lang);
            assert!(
                text.contains(RC_REASON.text_in(lang)) && text.contains(RC_NEXT.text_in(lang)),
                "{lang:?} の枠に別の言語の中身が載る: {text}"
            );
        }
        let none = SessionRefusal::DeathResumeClaudeOnly(None).text_in(lang);
        match lang {
            Lang::Ja => assert!(none.contains("agent 未記録"), "{none}"),
            Lang::En => assert!(has_japanese(&none).is_none(), "{none}"),
        }
    }
}

/// 注記を全部 `ReplyNote` へ移した dispatch の関数（頭）。persist.log・GUI の stderr の診断は
/// 日本語のまま残すので外して読む
const DISPATCH_NOTE_SCOPES: &[&str] = &[
    "fn effective_policy_text(",
    "fn describe_font_fit(",
    "fn plan_worker_placement(",
    "fn disk_diff_json(",
    "fn preview_changelog_land(",
    "fn finish_stale_status(",
    "fn dispatch_tree_selection(",
    "fn run_setup_cli_within(",
    // #2365 の続き: 引き継ぎファイルの管理（`handoffs` の list / show / write / migrate）
    "fn dispatch_orchestrator_handoff_files(",
];

/// 走査の中で見ない呼び出し（診断の出力・内部の印）
const DISPATCH_NOTE_INTERNAL: [&str; 4] =
    ["unreachable!(", ".expect(", "persist_log(", "eprintln!("];

/// 日本語の残る関数（`dispatch_inner` ほか）の中で移した注記の旧文の断片と、寄せた先のバリアント
const DISPATCH_NOTE_OLD_JA: &[(&str, &str)] = &[
    ("git 管理外のファイル", "ChangelogUntracked"),
    ("（ディスク）", "DiskDiffDisk"),
    ("（編集中）", "DiskDiffEditing"),
    ("行はキーで動かさない", "TreeRemoteRowStays"),
    ("次のプロンプトから反映", "AutosuggestAppliesTo"),
    ("二重注入ガード", "AutosuggestNote"),
    ("<プロファイル> --model", "ModelsApplyCommand"),
    ("Battery を開きました", "BatterySettingsOpened"),
    ("上限内に終わらなかったので打ち切った", "SetupTimedOut"),
    ("worker への配布はありません", "SoloLimitResumeScope"),
    ("skip_permissions は効きません", "CodexBypassSandboxOff"),
    (
        "この環境では有効にできません",
        "ProfileRemoteControlBlocked",
    ),
    ("は claude の既定パスです", "AccountsDefaultConfigDir"),
    ("（タブ分けなし）", "PolicySameTab*"),
    ("の profile が", "SelfProfileDefaulted"),
    ("ペインの role ラベルからは解けない", "SelfProfileDefaulted"),
    ("は値域外のため", "CtxThresholdClamped"),
    ("引き継ぎ確認後に閉じる", "PreviousMasterClosedBySuccessor"),
    ("特定できなかったため閉じない", "PreviousMasterKept"),
    ("フォントを床の", "FontFitShort"),
    ("桁を確保した", "FontFitShrunk"),
    ("そもそも下限に届かない", "PlacementWindowTooNarrow"),
    ("の worker が居るタブ", "PlacementOverflowTab"),
    ("新しいタブへ置いた", "PlacementNewTab"),
    ("有効にできませんでした", "SpawnRemoteControlBlocked"),
    ("画面に選択肢ダイアログが見えない", "ModTurnWithoutDialog"),
    ("画面の検出を採用", "PermissionDialogUnreported"),
    ("画面の busy パターンも無い", "StalledWithoutChildren"),
    ("stale 検知対象外", "StaleNoBackend"),
    ("last_restart に出る", "SessionRestartHarness"),
    ("handoff_delivery に出る", "SessionRestartHandoff"),
    // #2365 の続き: 引き継ぎの応答のほかの文と workers の再送コマンド（旧文は dispatch の外が組んでいた。
    // self / handoff の応答を組む関数へ直書きで戻すのを止める）
    ("をプロジェクト単位へ自動移行しました", "HandoffMigrated"),
    ("行あります", "ProfileMemoOversized"),
    ("<同じ依頼文>", "ResendCommand"),
];

/// dispatch の外で応答の値の注記を組む口（path, ソース, 頭）。中身を全部 `ReplyNote` へ移したもの
const NOTE_ITEM_SCOPES: &[(&str, &str, &str)] = &[
    (
        "crates/tako-control/src/fda.rs",
        include_str!("../src/fda.rs"),
        "impl FdaStatus {",
    ),
    // #2365 の続き: 他モジュールが組む注記（プロファイルの参照・採用の判断・ctx の窓・会話の再開・worker の MCP）
    (ORCH_MOD_PATH, ORCH_MOD_SRC, "pub fn profile_warnings("),
    (ORCH_MOD_PATH, ORCH_MOD_SRC, "pub fn one_m_model_note("),
    (
        ORCH_MOD_PATH,
        ORCH_MOD_SRC,
        "pub fn worker_one_m_model_note(",
    ),
    // #2925: プロファイル本人の `[1m]`（profiles show と master / solo の起動の警告が共有）
    (
        ORCH_MOD_PATH,
        ORCH_MOD_SRC,
        "pub fn profile_one_m_model_note(",
    ),
    (ORCH_MOD_PATH, ORCH_MOD_SRC, "pub fn decide_adopt("),
    (CLAUDE_CTX_PATH, CLAUDE_CTX_SRC, "pub fn window_warning("),
    (
        RESUME_LAUNCH_PATH,
        RESUME_LAUNCH_SRC,
        "pub fn registry_resume_launch_in(",
    ),
    (
        RESUME_LAUNCH_PATH,
        RESUME_LAUNCH_SRC,
        "fn load_profile_for_resume(",
    ),
    (RESUME_LAUNCH_PATH, RESUME_LAUNCH_SRC, "fn worker_env_plan("),
    (RESUME_LAUNCH_PATH, RESUME_LAUNCH_SRC, "fn pin_config_dir("),
    (RESUME_LAUNCH_PATH, RESUME_LAUNCH_SRC, "fn pin_codex_home("),
    (WORKER_MCP_PATH, WORKER_MCP_SRC, "pub fn settings_file_for("),
    (WORKER_MCP_PATH, WORKER_MCP_SRC, "    pub fn materialized("),
    (WORKER_MCP_PATH, WORKER_MCP_SRC, "pub fn prepare("),
    (WORKER_MCP_PATH, WORKER_MCP_SRC, "pub fn prepare_from("),
    (WORKER_MCP_PATH, WORKER_MCP_SRC, "pub fn codex_servers("),
    (
        WORKER_MCP_PATH,
        WORKER_MCP_SRC,
        "pub fn prepare_codex_from(",
    ),
    // #2365 の続き: orchestrator の応答の warnings に並ぶ別モジュールの注記（引き継ぎの移行・モデルの食い違い）
    (
        HANDOFF_STORE_PATH,
        HANDOFF_STORE_SRC,
        "pub fn ensure_migrated(",
    ),
    (REGISTRY_PATH, REGISTRY_SRC, "pub fn model_warning("),
    (REGISTRY_PATH, REGISTRY_SRC, "impl ModelObservation {"),
    (REGISTRY_PATH, REGISTRY_SRC, "pub fn list_payload("),
    // #2365 の続き: 引き継ぎの応答のほかの文（移行の 1 行サマリ・運用メモの肥大）と workers の再送コマンド
    (
        HANDOFF_STORE_PATH,
        HANDOFF_STORE_SRC,
        "impl MigrationOutcome {",
    ),
    (
        HANDOFF_STORE_PATH,
        HANDOFF_STORE_SRC,
        "pub fn memo_warning(",
    ),
    (
        HANDOFF_STORE_PATH,
        HANDOFF_STORE_SRC,
        "pub fn collect_bundle(",
    ),
    (
        CORE_HANDOFF_PATH,
        CORE_HANDOFF_SRC,
        "pub fn profile_memo_oversized(",
    ),
    (REGISTRY_PATH, REGISTRY_SRC, "pub fn resend_command("),
];

const CLAUDE_CTX_SRC: &str = include_str!("../src/claude_ctx.rs");
const CLAUDE_CTX_PATH: &str = "crates/tako-control/src/claude_ctx.rs";
/// 運用メモの肥大の判定（文は `ReplyNote::ProfileMemoOversized` へ移した = 判定だけが残る）
const CORE_HANDOFF_SRC: &str = include_str!("../../tako-core/src/handoff.rs");
const CORE_HANDOFF_PATH: &str = "crates/tako-core/src/handoff.rs";

/// 番犬自身の検査（本物のソースへ注入）: 他モジュールが組む注記の口へ日本語の固定文を戻すと、
/// その行を `file:line` で名指す（#2365 の続き。注入しない元のソースは上の走査が 0 件で通る）
#[test]
fn 他モジュールが組む注記の口へ日本語の固定文を戻すと名指す() {
    // (path, ソース, 範囲の頭, 注入元, 注入後)
    let injections: [(&str, &str, &str, &str, &str); 13] = [
        (
            ORCH_MOD_PATH,
            ORCH_MOD_SRC,
            "pub fn profile_warnings(",
            "warnings.push(crate::ReplyNote::ProfileProjectUnregistered(key.clone()));",
            "warnings.push(format!(\"プロジェクト '{key}' は projects.yaml に登録されていません\"));",
        ),
        (
            ORCH_MOD_PATH,
            ORCH_MOD_SRC,
            "pub fn decide_adopt(",
            "warnings.push(crate::ReplyNote::AdoptGenericTarget(",
            "warnings.push(crate::ReplyNote::AdoptGenericTarget(format!(\"は汎用プロファイル: \") + &",
        ),
        (
            CLAUDE_CTX_PATH,
            CLAUDE_CTX_SRC,
            "pub fn window_warning(",
            "Some(crate::ReplyNote::CtxTranscriptDrift {",
            "Some(format!(\"ctx% の画面と transcript が {delta} ポイントずれています\")) { {",
        ),
        (
            RESUME_LAUNCH_PATH,
            RESUME_LAUNCH_SRC,
            "fn pin_config_dir(",
            "current.display().to_string(),",
            "format!(\"プロファイルの設定 dir（{}）に会話の記録が無い\", current.display()),",
        ),
        (
            WORKER_MCP_PATH,
            WORKER_MCP_SRC,
            "pub fn prepare_codex_from(",
            "warnings.push(ReplyNote::McpCodexNameInexpressible(name));",
            "warnings.push(format!(\"codex の -c は名前を表せないので '{name}' は止めずに持ち込む\"));",
        ),
        // #2365 の続き: 引き継ぎの移行・モデルの食い違い
        (
            HANDOFF_STORE_PATH,
            HANDOFF_STORE_SRC,
            "pub fn ensure_migrated(",
            ".push(crate::ReplyNote::HandoffMigrationMemoKept);",
            ".push(\"移せないプロジェクトがあったため運用メモの書き換えを中止した\".into());",
        ),
        (
            HANDOFF_STORE_PATH,
            HANDOFF_STORE_SRC,
            "pub fn ensure_migrated(",
            ".push(crate::ReplyNote::HandoffMigrationDeferred(e));",
            ".push(format!(\"projects.yaml が読めないため移行を見送った: {e}\"));",
        ),
        (
            REGISTRY_PATH,
            REGISTRY_SRC,
            "pub fn model_warning(",
            "declared: entry.model.clone()?,",
            "declared: format!(\"宣言 {}\", entry.model.clone()?),",
        ),
        (
            REGISTRY_PATH,
            REGISTRY_SRC,
            "pub fn list_payload(",
            "worker_id: id.clone(),",
            "worker_id: format!(\"{id}（pane）\"),",
        ),
        // #2365 の続き: 移行の 1 行サマリ・運用メモの肥大・再送コマンド
        (
            HANDOFF_STORE_PATH,
            HANDOFF_STORE_SRC,
            "impl MigrationOutcome {",
            "kept_lines: self.kept_lines,",
            "kept_lines: self.kept_lines, note: format!(\"共通置き場に {} 行を残し\", self.kept_lines),",
        ),
        (
            HANDOFF_STORE_PATH,
            HANDOFF_STORE_SRC,
            "pub fn memo_warning(",
            "profile: profile.to_string(),",
            "profile: format!(\"プロファイル運用メモ {profile}\"),",
        ),
        (
            CORE_HANDOFF_PATH,
            CORE_HANDOFF_SRC,
            "pub fn profile_memo_oversized(",
            "(lines > PROFILE_MEMO_SOFT_LIMIT_LINES).then_some(lines)",
            "(lines > PROFILE_MEMO_SOFT_LIMIT_LINES).then(|| format!(\"{lines} 行あります\"))",
        ),
        (
            REGISTRY_PATH,
            REGISTRY_SRC,
            "pub fn resend_command(",
            "Some(crate::ReplyNote::ResendCommand { pane: entry.pane })",
            "Some(format!(\"tako send --pane {} '<同じ依頼文>'\", entry.pane))",
        ),
    ];
    for (path, src, head, from, to) in injections {
        let start = src
            .find(head)
            .unwrap_or_else(|| panic!("{path}: 範囲の頭が無い: {head}"));
        let at = start
            + src[start..]
                .find(from)
                .unwrap_or_else(|| panic!("{path}: 範囲の中に注入元が無い: {from}"));
        let injected = format!("{}{to}{}", &src[..at], &src[at + from.len()..]);
        let want = injected[..at].lines().count().max(1);
        let lines = item_lines(&injected, head).expect("範囲");
        let found = japanese_outside(&lines, &DISPATCH_NOTE_INTERNAL);
        assert_eq!(
            found.iter().map(|(l, _)| *l).collect::<Vec<_>>(),
            vec![want],
            "{path}: 注入（{to}）を {path}:{want} として 1 件だけ名指すはず: {found:?}"
        );
    }
}

#[test]
fn 注記を移したdispatchの関数に日本語の固定文が無く旧文も戻っていない() {
    let mut failures = Vec::new();
    for (path, src, head) in NOTE_ITEM_SCOPES {
        let Some(lines) = item_lines(src, head) else {
            failures.push(format!(
                "{path}: 走査の範囲 `{head}` が見つからない（改名で番犬が空振りする。NOTE_ITEM_SCOPES を直す）"
            ));
            continue;
        };
        for (line, text) in japanese_outside(&lines, &DISPATCH_NOTE_INTERNAL) {
            failures.push(format!(
                "{path}:{line}: 注記を ReplyNote へ移した口（`{head}`）に日本語の固定文がある = \
                 英語表示にもそのまま出る（tako_control::ReplyNote へバリアントを足す）: {text}"
            ));
        }
    }
    for head in DISPATCH_NOTE_SCOPES {
        let Some(lines) = front_scope_lines(DISPATCH_SRC, Some(head)) else {
            failures.push(format!(
                "{DISPATCH_PATH}: 走査の範囲 `{head}` が見つからない（関数の改名で番犬が空振りする。\
                 DISPATCH_NOTE_SCOPES を直す）"
            ));
            continue;
        };
        for (line, text) in japanese_outside(&lines, &DISPATCH_NOTE_INTERNAL) {
            failures.push(format!(
                "{DISPATCH_PATH}:{line}: 注記を ReplyNote へ移した関数（`{head}`）に日本語の固定文がある = \
                 英語表示にもそのまま出る（tako_control::ReplyNote へバリアントを足し、日英の対を text_in に書く）: {text}"
            ));
        }
    }
    for (line, code) in dispatch_code_lines() {
        for lit in line_literals(code) {
            for (fragment, variant) in DISPATCH_NOTE_OLD_JA {
                if lit.contains(fragment) {
                    failures.push(format!(
                        "{DISPATCH_PATH}:{line}: 移した注記の旧文（「{fragment}」）が日本語の固定文で戻っている = \
                         英語表示にもそのまま出る（ReplyNote::{variant} を使う）"
                    ));
                }
            }
        }
    }
    report_all(failures);
}

/// 型で返す注記を応答の文にする口（path, ソース, 頭）。ここで `text_in(Lang::Ja)` に固定すると
/// 表示言語を無視して日本語の文が応答へ載る（persist.log / stderr の行は日本語のままでよいので外す）。
/// `self` と引き継ぎ（`SelfSeed::finish` / `dispatch_orchestrator_handoff`）は
/// `PROFILE_REASON_USER_SCOPES` が同じ走査で見る
const NOTE_LANG_FIXED_SCOPES: &[(&str, &str, &str)] = &[
    (
        DISPATCH_PATH,
        DISPATCH_SRC,
        "pub fn dispatch_orchestrator_handoff_files(",
    ),
    (
        HANDOFF_STORE_PATH,
        HANDOFF_STORE_SRC,
        "impl MigrationOutcome {",
    ),
    (
        HANDOFF_STORE_PATH,
        HANDOFF_STORE_SRC,
        "pub fn memo_warning(",
    ),
    (
        HANDOFF_STORE_PATH,
        HANDOFF_STORE_SRC,
        "pub fn collect_bundle(",
    ),
    (REGISTRY_PATH, REGISTRY_SRC, "pub fn resend_command("),
    (REGISTRY_PATH, REGISTRY_SRC, "pub fn list_payload("),
];

fn scan_note_lang_fixed(sources: &[(&str, &str, &str)]) -> Vec<String> {
    let mut failures = Vec::new();
    for (path, src, head) in sources {
        let Some(lines) = front_scope_lines(src, Some(head)) else {
            failures.push(format!(
                "{path}: 走査の範囲 `{head}` が見つからない（改名で番犬が空振りする。NOTE_LANG_FIXED_SCOPES を直す）"
            ));
            continue;
        };
        for (line, code) in ja_fixed_outside_log(&lines) {
            failures.push(format!(
                "{path}:{line}: 注記を応答の文にする口（`{head}`）が日本語に固定して組んでいる = \
                 英語表示でも日本語の文が載る（表示言語の `String::from` / `to_string()` で組む。\
                 日本語で組むのは persist.log の行と stderr の診断だけ）: {code}"
            ));
        }
    }
    failures
}

/// #2365 の続き: 移行の 1 行サマリ・運用メモの肥大・再送コマンドを応答の文にする口は表示言語で組む
#[test]
fn 移行のサマリと肥大と再送コマンドを応答の文にする口は表示言語で組む() {
    report_all(scan_note_lang_fixed(NOTE_LANG_FIXED_SCOPES));
}

/// 番犬自身の検査（本物のソースへ注入）: 言語を無視して日本語に固定すると、その行を `file:line` で名指す
#[test]
fn 移行のサマリと再送コマンドの口で言語を無視すると名指す() {
    let injections: [(&str, &str, &str, &str, &str); 3] = [
        (
            REGISTRY_PATH,
            REGISTRY_SRC,
            "pub fn list_payload(",
            "resend_command(e).map(String::from)",
            "resend_command(e).map(|n| n.text_in(tako_core::i18n::Lang::Ja))",
        ),
        (
            DISPATCH_PATH,
            DISPATCH_SRC,
            "pub fn dispatch_orchestrator_handoff_files(",
            ".filter_map(|o| o.summary().map(String::from))",
            ".filter_map(|o| o.summary().map(|n| n.text_in(Lang::Ja)))",
        ),
        (
            HANDOFF_STORE_PATH,
            HANDOFF_STORE_SRC,
            "pub fn collect_bundle(",
            "memo_warning: memo.as_deref().and_then(|m| memo_warning(profile, m)),",
            "memo_warning: memo.as_deref().and_then(|m| memo_warning(profile, m)).map(|n| n.text_in(Lang::Ja)),",
        ),
    ];
    for (path, src, head, from, to) in injections {
        let start = src
            .find(head)
            .unwrap_or_else(|| panic!("{path}: 範囲の頭が無い: {head}"));
        let at = start
            + src[start..]
                .find(from)
                .unwrap_or_else(|| panic!("{path}: 範囲の中に注入元が無い: {from}"));
        let injected = format!("{}{to}{}", &src[..at], &src[at + from.len()..]);
        let want = injected[..at].lines().count().max(1);
        let found = scan_note_lang_fixed(&[(path, injected.as_str(), head)]);
        assert_eq!(
            found.len(),
            1,
            "{path}: 注入（{to}）を 1 件だけ名指すはず: {found:?}"
        );
        assert!(
            found[0].starts_with(&format!("{path}:{want}: ")),
            "{path}: 注入（{to}）を {path}:{want} として名指すはず: {found:?}"
        );
    }
}

/// CLI `main.rs` の関数のうち、断りと同じ出力に並ぶ行まで全部 `Reason` / `ReplyNote` へ移したもの（頭）
const CLI_NOTE_SCOPES: &[&str] = &[
    "fn setup_mcp_local(",
    "fn orchestrator_resume(",
    "fn run_launch_line(",
    "fn telemetry_local(",
    "fn fda_local(",
    "fn context_budget_local(",
    "fn queue_run_cli(",
    "fn run_interactive_wait(",
    "fn run_wait(",
    "fn wait_run_pane(",
    "fn run_wait_timed_out_message(",
    "    fn message(&self) -> Option<String> {",
    // #2365: check-health 一式（行は `HealthText` から引く）
    "fn check_health_cli(",
    "fn print_check_health(",
    "fn print_check_health_mod(",
    "fn fd_limit_line(",
    "fn fd_container_line(",
    "fn print_ipc_section(",
    "fn ipc_recovery_lines(",
    "fn pipe_line(",
    "fn local_gui_report(",
    "fn alive_unreachable_next(",
    // #2365: `tako master` / `tako solo` の起動の流れ（断りは `Reason`・型の口、行は `ReplyNote`）
    "fn check_mcp_health_warning(",
    "fn print_master_env(",
    "fn print_remote_control_state(",
    "fn print_sandbox_state(",
    "fn orchestrator_master(",
    "fn orchestrator_solo(",
    "fn launch_profile_line(",
    "fn launch_location(",
    "fn resolve_launch_target(",
    "fn new_tab_target(",
    // #2365: 人向けの表示の枠（projects / guide の一覧 / sessions resume / todo show。行は `ReplyNote`）
    "fn orchestrator_projects_cli(",
    "fn print_project_mcp(",
    "fn orchestrator_guide_local(",
    "fn print_sessions_resume(",
    "fn print_todo_detail(",
    "fn todo_response_text(",
    // #2365: 同じく todo list / expand / collapse・sessions list / link の枠
    "fn print_todo_list(",
    "fn print_todo_expanded(",
    "fn print_sessions_list(",
    "fn print_sessions_link(",
    // #2365: sleep-guard 一式・recover 一式（断りも `Reason` へ）・orchestrator watch の説明文
    "fn sleep_guard_status_state(",
    "fn sleep_guard_local(",
    "fn recover_local(",
    "fn pad_cols(",
    "fn recover_list(",
    "fn recover_apply(",
    "fn print_recover_merge(",
    "fn orchestrator_watch(",
    // #2365: `tako queue`（状況・cancel / start / priority / limits）と `tako usage` の人向けの表示
    // （調停役が組む文は日本語なら応答の文そのまま、英語は応答の構造の欄から）
    "fn queue_wait_reason(",
    "fn queue_eta(",
    "fn queue_cli(",
    "fn queue_status_cli(",
    "fn print_queue_limits(",
    "fn queue_priority_text(",
    "fn print_queue_priority(",
    "fn print_queue_section(",
    "fn queue_owner_text(",
    "fn print_queue_status(",
    "fn print_jobserver_section(",
    "fn print_launches_section(",
    "fn usage_local(",
    "fn usage_group_name(",
    "fn usage_amount(",
    "fn usage_share_footer(",
    "fn usage_text(",
    // #2365: `tako search`（横断検索・置換・置換の取り消し）と `tako jump` の人向けの表示の枠
    // （行の中身は GUI が表示言語で組んだ応答の値）
    "fn print_search(",
    "fn print_replace(",
    "fn print_undo(",
    "fn print_jump(",
    // #2365: `tako context-budget`（check / fix）と `tako test-residue` の人向けの表示の枠
    // （予算の理由文・直し方は応答の値、残骸の種別の説明と判定の理由は tako-core の日英の対）
    "fn print_context_budget_check(",
    "fn print_context_budget_proposals(",
    "fn print_context_budget_fix(",
    "fn test_residue_local(",
    // #2365: `tako remote start` / `stop` / `status` の人向けの表示の枠（旧版・起こしている途中・自己検査の
    // 停止の説明は `remote_generation` / `remote_starting` / `remote_serve` の `*_in`）
    "fn remote_start(",
    "fn remote_stop(",
    "fn remote_status(",
];

/// CLI `main.rs` でまだ断りに日本語の固定文を持つ関数（頭, 理由）。**断りを移し終えたら外す**
/// （下の番犬が「古い」と落とす = 表が縮む方向にしか動かない）。Issue #2365 の段 1 の表と同じ切り分け
const CLI_REFUSAL_DEFERRED: &[(&str, &str)] = &[
    (
        "fn lsp_server_local(",
        "届かない内部の断り（呼び手が LspServer の要求だけを渡す）",
    ),
    (
        "fn run_list(",
        "届かない内部の断り（呼び手が run --list の要求だけを渡す）",
    ),
];

/// 行の `//` から後ろ（文字列リテラルの中の `//` は外さない）
fn strip_line_comment(line: &str) -> &str {
    let mut in_str = false;
    let mut escaped = false;
    let mut prev_slash = false;
    for (i, c) in line.char_indices() {
        if in_str {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_str = false;
            }
            continue;
        }
        match c {
            '"' => {
                in_str = true;
                prev_slash = false;
            }
            '/' if prev_slash => return &line[..i - 1],
            '/' => prev_slash = true,
            _ => prev_slash = false,
        }
    }
    line
}

/// 断りの口（`Err(` / `.ok_or(` / `.ok_or_else(` / `.map_err(`）の括弧の中にある、日本語を含む文字列
/// リテラルの行と、`eprintln!("error: …")` / `eprintln!("エラー…")` の行の日本語。括弧の対応は文字列
/// リテラルの中を数えず、行をまたいで追う。コメントは見ない
fn japanese_in_refusals(lines: &[(usize, &str)]) -> Vec<(usize, String)> {
    const OPENERS: [&str; 4] = ["Err(", ".ok_or(", ".ok_or_else(", ".map_err("];
    let mut out: Vec<(usize, String)> = Vec::new();
    let mut depth = 0usize;
    let mut in_str = false;
    for (line, raw) in lines {
        let trimmed = raw.trim_start();
        if trimmed.starts_with("//") {
            continue;
        }
        let code = strip_line_comment(raw);
        let mut flagged = false;
        if code.contains("eprintln!(\"error:") || code.contains("eprintln!(\"エラー") {
            if let Some(c) = line_literals(code).into_iter().find_map(has_japanese) {
                out.push((*line, format!("（{c}）{}", raw.trim())));
                flagged = true;
            }
        }
        let mut lit_start = if in_str { Some(0) } else { None };
        let mut escaped = false;
        let chars: Vec<(usize, char)> = code.char_indices().collect();
        let mut i = 0;
        while i < chars.len() {
            let (pos, c) = chars[i];
            if in_str {
                if escaped {
                    escaped = false;
                } else if c == '\\' {
                    escaped = true;
                } else if c == '"' {
                    in_str = false;
                    let lit = &code[lit_start.unwrap_or(0)..pos];
                    if depth > 0 && !flagged {
                        if let Some(ch) = has_japanese(lit) {
                            out.push((*line, format!("（{ch}）{}", raw.trim())));
                            flagged = true;
                        }
                    }
                }
                i += 1;
                continue;
            }
            if c == '"' {
                in_str = true;
                lit_start = Some(pos + 1);
                i += 1;
                continue;
            }
            if depth == 0 {
                let opener = OPENERS.iter().find(|op| code[pos..].starts_with(**op));
                if let Some(op) = opener {
                    // `Err(` は識別子の途中（`MyErr(`）を外す
                    let prev = code[..pos].chars().next_back();
                    let inside_ident = op.starts_with('E')
                        && prev.is_some_and(|p| p.is_alphanumeric() || p == '_');
                    if !inside_ident {
                        depth = 1;
                        i += op.chars().count();
                        continue;
                    }
                }
            } else if c == '(' {
                depth += 1;
            } else if c == ')' {
                depth -= 1;
            }
            i += 1;
        }
        // 行をまたぐ文字列リテラル（`\` の継続）は行末までを見る
        if in_str && depth > 0 && !flagged {
            if let Some(ch) = has_japanese(&code[lit_start.unwrap_or(0)..]) {
                out.push((*line, format!("（{ch}）{}", raw.trim())));
            }
        }
    }
    out
}

/// CLI `main.rs` の本体（単体テストの mod の前まで）の行
fn cli_code_lines() -> Vec<(usize, &'static str)> {
    front_scope_lines(CLI_MAIN_SRC, None).expect("CLI main.rs の本体を引ける")
}

#[test]
fn cli_の手元の断りと移した関数に日本語の固定文が無い() {
    let mut failures = Vec::new();
    for head in CLI_NOTE_SCOPES {
        let Some(lines) = front_scope_lines(CLI_MAIN_SRC, Some(head)) else {
            failures.push(format!(
                "{CLI_MAIN_PATH}: 走査の範囲 `{head}` が見つからない（関数の改名で番犬が空振りする。\
                 CLI_NOTE_SCOPES を直す）"
            ));
            continue;
        };
        for (line, text) in front_japanese(&lines) {
            failures.push(format!(
                "{CLI_MAIN_PATH}:{line}: 断りと行を移した CLI の関数（`{head}`）に日本語の固定文がある = \
                 英語表示にもそのまま出る（断りは tako_control::Reason、行は tako_control::ReplyNote へ）: {text}"
            ));
        }
    }
    // まだ移していない関数の範囲は外す（表から外したら見る）
    let mut deferred: Vec<(usize, usize, usize)> = Vec::new();
    for (i, (head, _)) in CLI_REFUSAL_DEFERRED.iter().enumerate() {
        match front_scope_lines(CLI_MAIN_SRC, Some(head)) {
            Some(lines) => {
                let (first, last) = (lines[0].0, lines[lines.len() - 1].0);
                deferred.push((i, first, last));
            }
            None => failures.push(format!(
                "{CLI_MAIN_PATH}: CLI_REFUSAL_DEFERRED の `{head}` が見つからない（改名なら直す・消えたなら外す）"
            )),
        }
    }
    let mut deferred_hit = vec![false; CLI_REFUSAL_DEFERRED.len()];
    for (line, text) in japanese_in_refusals(&cli_code_lines()) {
        if let Some((i, _, _)) = deferred
            .iter()
            .find(|(_, first, last)| (*first..=*last).contains(&line))
        {
            deferred_hit[*i] = true;
            continue;
        }
        failures.push(format!(
            "{CLI_MAIN_PATH}:{line}: CLI の手元の断りに日本語の固定文がある = 英語表示でも `error: <日本語>` で出る \
             （tako_control::Reason へバリアントを足し、front_err で表示言語の文にする）: {text}"
        ));
    }
    for (i, (head, why)) in CLI_REFUSAL_DEFERRED.iter().enumerate() {
        if !deferred_hit[i] {
            failures.push(format!(
                "CLI_REFUSAL_DEFERRED の `{head}`（{why}）にもう日本語の断りが無い = 移し終えたので表から外す"
            ));
        }
    }
    report_all(failures);
}

/// 番犬自身の検査: 断りの括弧の中（行をまたぐ形も）と `error:` の行の日本語だけを名指し、括弧の外
/// （`Err(e) => eprintln!(…)` の後ろ）・型の口・コメント・`MyErr(` は見逃す
#[test]
fn cli_の手元の断りの番犬の境界() {
    let src = [
        (1, "    let p = x.ok_or(\"ペインが無い\")?;"),
        (
            2,
            "    let q = y.map_err(|e| front_err(Reason::CwdNotObtained(e.to_string())))?;",
        ),
        (3, "        Err(e) => eprintln!(\"QR を作れない: {e}\"),"),
        (4, "    return Err(format!("),
        (5, "        \"世代は 1〜3 で指定（指定: {g}）\""),
        (6, "    ));"),
        (7, "    eprintln!(\"error: 優先度が読めない\");"),
        (8, "    eprintln!(\"error: {}\", front_err(e));"),
        (9, "    // Err(\"コメントの日本語は見ない\")"),
        (10, "    let r = MyErr(\"識別子の途中\");"),
        (11, "    let s = z.ok_or_else(|| \"continued \\"),
        (12, "        文字列\".to_string())?;"),
        (
            13,
            "    let t = w.ok_or(Reason::QueueTokenRequired); // 断り（コメント）",
        ),
    ];
    let found: Vec<usize> = japanese_in_refusals(&src)
        .into_iter()
        .map(|(l, _)| l)
        .collect();
    assert_eq!(found, vec![1, 5, 7, 12], "植えた 4 か所だけを名指す");
    assert_eq!(strip_line_comment("a // b"), "a ");
    assert_eq!(strip_line_comment("\"x // y\" // z"), "\"x // y\" ");
}

// ---- #2365 の続き: sleep-guard / recover の行の中身の型と、watch の現在の選択の印 ----
//
// CLI の sleep-guard / recover の行（`ReplyNote`）に載る中身 = レイアウトの読めない理由
// （`LayoutError`）・合流しなかった理由（`SkipReason`）・生死を確かめなかった理由（`Untrusted`）・
// 蓋閉じ継続の効かない理由（`LidSkipReason`）・蓋閉じ防止の登録 / 解除の結果（`LidControlDone`）は
// 各型の `text_in` / `label_in` / `describe_in` が日英を持つ。日本語は #2365 より前の文
// （persist.log・`tako persist` の診断・応答の `text` / `result` は今も日本語の口でこの文）とバイト一致

use tako_control::layout::LayoutError;
use tako_control::layout_reconcile::{SkipReason, Untrusted};
use tako_control::sleep_guard::{LidControlDone, LidSkipReason, ThermalState};

const LAYOUT_RECONCILE_SRC: &str = include_str!("../src/layout_reconcile.rs");
const LAYOUT_RECONCILE_PATH: &str = "crates/tako-control/src/layout_reconcile.rs";
const MONITORING_GUIDE: &str = include_str!("../src/orchestrator/guides/monitoring.md");

fn layout_error_index(e: &LayoutError) -> usize {
    match e {
        LayoutError::NotFound => 0,
        LayoutError::Io(_) => 1,
        LayoutError::Parse(_) => 2,
        LayoutError::Version(_) => 3,
        LayoutError::Empty => 4,
        LayoutError::DuplicateId => 5,
        LayoutError::InvalidAxis => 6,
        LayoutError::Workspace => 7,
    }
}

fn lid_skip_index(r: &LidSkipReason) -> usize {
    match r {
        LidSkipReason::ModeOff => 0,
        LidSkipReason::SetupRequired => 1,
        LidSkipReason::NoAgents => 2,
        LidSkipReason::NoAcPower => 3,
        LidSkipReason::BatteryFloor { .. } => 4,
        LidSkipReason::BatteryUnknown => 5,
        LidSkipReason::Thermal(_) => 6,
    }
}

fn lid_done_index(d: &LidControlDone) -> usize {
    match d {
        LidControlDone::SudoersInstalled(_) => 0,
        LidControlDone::SudoersRemoved(_) => 1,
        LidControlDone::SudoersAbsent => 2,
        LidControlDone::NoSetupNeeded => 3,
        LidControlDone::PowerPlanRestored => 4,
        LidControlDone::NotEnabled => 5,
    }
}

/// [`bilingual_at`] の日本語の側に、#2365 より前の文とのバイト一致を足す
fn bilingual_old(src: &str, path: &str, from: &str, debug: &str, ja: &str, en: &str, old: &str) {
    assert_eq!(
        ja,
        old,
        "{}: {debug} の日本語が #2365 より前と違う",
        where_written(src, path, from, debug, Lang::Ja)
    );
    bilingual_at(src, path, from, debug, ja, en);
}

#[test]
fn recoverとsleep_guardの行の中身の型は日英を持ち日本語は2365より前と一致() {
    // レイアウトの読めない理由（`Display` = persist.log・`tako persist` の診断の文も同じ）
    let layout = [
        (
            LayoutError::NotFound,
            "レイアウトファイルが無い（初回起動または明示クローズ・OFF 切替後）",
        ),
        (
            LayoutError::Io("Permission denied (os error 13)".into()),
            "レイアウトファイルを読めない: Permission denied (os error 13)",
        ),
        (
            LayoutError::Parse(tako_core::load_issue::JsonReason::Located {
                kind: tako_core::load_issue::JsonProblem::Eof,
                line: 1,
                column: 1,
            }),
            "レイアウトファイルを解釈できない（破損）: JSON が途中で切れている（1 行 1 列）",
        ),
        (
            LayoutError::Version(9),
            "フォーマットバージョン不一致（ファイル=9, 対応=1）",
        ),
        (LayoutError::Empty, "タブが空"),
        (
            LayoutError::DuplicateId,
            "ペイン / タブ ID が重複している（破損・継ぎ接ぎされたファイル）",
        ),
        (LayoutError::InvalidAxis, "分割軸が不正"),
        (LayoutError::Workspace, "ワークスペースを再構成できない"),
    ];
    let samples: Vec<&LayoutError> = layout.iter().map(|(e, _)| e).collect();
    covers_every(&samples, |e| layout_error_index(e), 8, "LayoutError");
    for (e, old) in &layout {
        let debug = format!("{e:?}");
        let (ja, en) = (e.text_in(Lang::Ja), e.text_in(Lang::En));
        bilingual_old(
            LAYOUT_FILE_SRC,
            LAYOUT_FILE_PATH,
            "impl LayoutError {",
            &debug,
            &ja,
            &en,
            old,
        );
        assert_eq!(
            e.to_string(),
            *old,
            "{debug}: Display（診断の文）が変わった"
        );
    }
    // 合流しなかった理由・生死を確かめなかった理由（`label` = persist.log の行の文も同じ）
    for (r, old) in [
        (
            SkipReason::AllDead,
            "master / worker のペインで、tmux セッションがすべて終わっている",
        ),
        (
            SkipReason::AlreadyInBackup,
            "どのペインもバックアップの側にある",
        ),
    ] {
        let debug = format!("{r:?}");
        let (ja, en) = (r.label_in(Lang::Ja), r.label_in(Lang::En));
        bilingual_old(
            LAYOUT_RECONCILE_SRC,
            LAYOUT_RECONCILE_PATH,
            "impl SkipReason {",
            &debug,
            ja,
            en,
            old,
        );
        assert_eq!(r.label(), old, "{debug}: persist.log の文が変わった");
    }
    for (u, old) in [
        (
            Untrusted::NoAnswer,
            "tmux に問い合わせられない（サーバー未起動・ソケットが無い等）",
        ),
        (
            Untrusted::NoLayoutSession,
            "tmux の一覧に layout の器が 1 つも無い（layout を書いたのと別のサーバーかもしれない）",
        ),
    ] {
        let debug = format!("{u:?}");
        let (ja, en) = (u.label_in(Lang::Ja), u.label_in(Lang::En));
        bilingual_old(
            LAYOUT_RECONCILE_SRC,
            LAYOUT_RECONCILE_PATH,
            "impl Untrusted {",
            &debug,
            ja,
            en,
            old,
        );
        assert_eq!(u.label(), old, "{debug}: persist.log の文が変わった");
    }
    // 蓋閉じ継続の効かない理由（`describe` = 応答の `text` も同じ日本語）
    let skip = [
        (LidSkipReason::ModeOff, "未設定"),
        (
            LidSkipReason::SetupRequired,
            "sudoers 未登録（tako setup --lid-sleep で登録）",
        ),
        (LidSkipReason::NoAgents, "エージェント待機中のため無効"),
        (
            LidSkipReason::NoAcPower,
            "AC 未接続のため無効（tako sleep-guard set --lid-power-condition always でバッテリーでも継続）",
        ),
        (
            LidSkipReason::BatteryFloor {
                percent: 15,
                floor: 20,
            },
            "バッテリー残量 15% が下限 20% 以下のため解除",
        ),
        (
            LidSkipReason::BatteryUnknown,
            "バッテリー残量を取得できないため解除（安全弁）",
        ),
        (
            LidSkipReason::Thermal(ThermalState::Serious),
            "本体が高温（serious）のため解除",
        ),
    ];
    let samples: Vec<&LidSkipReason> = skip.iter().map(|(r, _)| r).collect();
    covers_every(&samples, |r| lid_skip_index(r), 7, "LidSkipReason");
    for (r, old) in &skip {
        let debug = format!("{r:?}");
        let (ja, en) = (r.describe_in(Lang::Ja), r.describe_in(Lang::En));
        bilingual_old(
            SLEEP_GUARD_SRC,
            SLEEP_GUARD_PATH,
            "pub fn describe_in(",
            &debug,
            &ja,
            &en,
            old,
        );
        assert_eq!(r.describe(), *old, "{debug}: 応答の text が変わった");
    }
    // 蓋閉じ防止の登録 / 解除の結果（`into_ja` = 応答の `result` も同じ日本語。macOS の登録・削除は
    // osascript の出力をそのまま出す = 見本は管理者権限のスクリプトが echo する行）
    let done = [
        (
            LidControlDone::SudoersInstalled("OK: sudoers 登録完了".into()),
            "OK: sudoers 登録完了",
        ),
        (
            LidControlDone::SudoersRemoved("OK: sudoers 削除完了・disablesleep 解除".into()),
            "OK: sudoers 削除完了・disablesleep 解除",
        ),
        (
            LidControlDone::SudoersAbsent,
            "sudoers は未登録です（削除不要）",
        ),
        (
            LidControlDone::NoSetupNeeded,
            "この OS では追加の権限も登録も不要です（電源プランの設定で実現します）",
        ),
        (
            LidControlDone::PowerPlanRestored,
            "蓋閉じ継続を解除し、電源プランの設定を元へ戻しました",
        ),
        (
            LidControlDone::NotEnabled,
            "蓋閉じ継続は有効化されていません（解除不要）",
        ),
    ];
    let samples: Vec<&LidControlDone> = done.iter().map(|(d, _)| d).collect();
    covers_every(&samples, |d| lid_done_index(d), 6, "LidControlDone");
    for (d, old) in &done {
        let debug = format!("{d:?}");
        let (ja, en) = (d.text_in(Lang::Ja), d.text_in(Lang::En));
        bilingual_old(
            SLEEP_GUARD_SRC,
            SLEEP_GUARD_PATH,
            "impl LidControlDone {",
            &debug,
            &ja,
            &en,
            old,
        );
        assert_eq!(
            d.clone().into_ja(),
            *old,
            "{debug}: 応答の result が変わった"
        );
    }
}

/// `tako orchestrator watch` の現在の選択の印は master が読む印なので両言語で同じ綴り。
/// guide の monitoring が字面で引く綴りと一致し、CLI は定数から引く（日本語の固定文で書き戻すと
/// `CLI_NOTE_SCOPES` の番犬が名指す）
#[test]
fn watchの現在の選択の印はguideが引く綴りと同じ() {
    let mark = tako_control::orchestrator::wait::CHOICE_HIGHLIGHT_MARK;
    assert!(
        MONITORING_GUIDE.contains(&format!("`{mark}`")),
        "crates/tako-control/src/orchestrator/guides/monitoring.md: watch の印 `{mark}` を引いていない \
         （綴りを変えたなら guide も直す）"
    );
    assert!(
        CLI_MAIN_SRC.contains("wait::CHOICE_HIGHLIGHT_MARK"),
        "{CLI_MAIN_PATH}: watch の現在の選択の印を定数から引いていない"
    );
}

// ---- #2365 の続き: `tako queue` と `tako usage` の行の中身 ----
//
// 調停役（GUI）が組む文（待つ理由・見込み・札を配らない理由・`note`）は応答の値のまま変えない。日本語の
// 表示はその文をそのまま、英語は同じ応答の構造の欄（`reason` / `code` / `eta` / `start_s`）から組む。
// ここでは (1) 中身の口（`human_secs_in` / `gave_up_lines_in` / `usage_notes`）の日本語が #2365 より前の
// 文と一致し英語に日本語が混ざらない (2) 理由の種類を足したら英語の書き忘れで落ちる (3) 調停役の `note` の
// 字面が英語の腕の前提と同じ、を見る

use serde_json::{json, Value};

const QUEUE_WRAPPER_SRC: &str = include_str!("../src/queue_wrapper.rs");
const QUEUE_WRAPPER_PATH: &str = "crates/tako-control/src/queue_wrapper.rs";
const QUEUE_SRC: &str = include_str!("../src/queue.rs");
const QUEUE_PATH: &str = "crates/tako-control/src/queue.rs";
const JOBSERVER_SRC: &str = include_str!("../src/jobserver.rs");
const JOBSERVER_PATH: &str = "crates/tako-control/src/jobserver.rs";

#[test]
fn queueの時間と諦めの説明の日本語は2365より前と一致し英語に日本語が無い() {
    use tako_control::queue_wrapper::{gave_up_lines_in, human_secs_in};
    for (secs, old) in [
        (0, "0 秒"),
        (59, "59 秒"),
        (60, "1 分 0 秒"),
        (3599, "59 分 59 秒"),
        (3600, "1 時間 0 分"),
        (7325, "2 時間 2 分"),
    ] {
        assert_eq!(
            human_secs_in(secs, Lang::Ja),
            old,
            "{QUEUE_WRAPPER_PATH}: {secs} 秒"
        );
        let en = human_secs_in(secs, Lang::En);
        assert!(
            has_japanese(&en).is_none(),
            "{QUEUE_WRAPPER_PATH}: 英語 {en}"
        );
    }
    let holders = json!([
        {"id": 4240, "label": "cargo build", "memory_mb": 1229, "peak_mb": 2048, "pending_mb": 1536,
         "estimate_mb": 3584, "estimate_from": "history", "peak_passed": true, "stalled": true},
        {"id": 4241, "label": "cargo test", "pending_mb": 0, "estimate_mb": 2048, "estimate_from": "shape"},
    ]);
    // 自分の理由で待っていた（`reason` ≠ ahead）/ 前に並ぶ処理の後（先頭の理由）/ 理由を返さない旧い調停役
    let cases = [
        (
            json!({"reason": "memory", "text": "空きメモリ不足（空き 1.0 GB）", "holders": holders}),
            vec![
                "待っていた理由: 空きメモリ不足（空き 1.0 GB）",
                "押さえていた処理: 4240 cargo build（使用 1.2 GB・最大 2.0 GB・まだ使っていない見込み 1.5 GB・\
                 見込み 3.5 GB（過去の記録）・ピーク後・停滞）",
                "押さえていた処理: 4241 cargo test（使用 未計測・見込み 2.0 GB（同じ形の記録））",
            ],
        ),
        (
            json!({"reason": "ahead", "head_reason": "max_jobs", "head_text": "同時数の上限（実行 3 / 上限 3）"}),
            vec!["待っていた理由: 前に並んでいる処理の後（先頭: 同時数の上限（実行 3 / 上限 3））"],
        ),
        (json!({"holders": []}), vec![]),
    ];
    for (resp, old) in cases {
        assert_eq!(
            gave_up_lines_in(&resp, Lang::Ja),
            old,
            "{QUEUE_WRAPPER_PATH}: {resp}"
        );
        let en = gave_up_lines_in(&resp, Lang::En);
        assert_eq!(
            en.len(),
            old.len(),
            "{QUEUE_WRAPPER_PATH}: 英語の行数 {en:?}"
        );
        for line in en {
            assert!(
                has_japanese(&line).is_none(),
                "{QUEUE_WRAPPER_PATH}: 英語 {line}"
            );
        }
    }
}

/// 待つ理由の種類（`WaitReason` の全種と起動待ちの「判断待ち」）と札を配らない理由（`jobserver::Off`）は、
/// 英語で種類ごとの文を持つ（足した種類を英語で書き忘れると、種類の名前がそのまま出る = ここで落ちる）
#[test]
fn queueの理由の種類はどれも英語の文を持つ() {
    use tako_core::queue::WaitReason;
    let reasons = [
        WaitReason::Regather,
        WaitReason::TargetDir,
        WaitReason::PressureCritical,
        WaitReason::PressureWarn,
        WaitReason::Swap { used_mb: 4096 },
        WaitReason::SwapGrowth {
            used_mb: 10240,
            grew_mb: 3072,
            span_s: 40,
        },
        WaitReason::MaxJobs {
            running: 3,
            unmanaged: 1,
            max: 3,
        },
        WaitReason::Memory {
            available_mb: 1024,
            need_mb: 3584,
            reserve_mb: 3686,
            pending_mb: 0,
            estimate_mb: 3584,
        },
        WaitReason::Ahead,
        WaitReason::OvertakeLimit { max: 3 },
    ];
    // 種類を足したら E0004 = この表に見本を足す
    for r in &reasons {
        match r {
            WaitReason::Regather
            | WaitReason::TargetDir
            | WaitReason::PressureCritical
            | WaitReason::PressureWarn
            | WaitReason::Swap { .. }
            | WaitReason::SwapGrowth { .. }
            | WaitReason::MaxJobs { .. }
            | WaitReason::Memory { .. }
            | WaitReason::Ahead
            | WaitReason::OvertakeLimit { .. } => {}
        }
    }
    let mut codes: Vec<(String, String)> = reasons
        .iter()
        .map(|r| (r.code().to_string(), r.text()))
        .collect();
    codes.push(("pending".into(), "判断待ち".into()));
    use tako_control::jobserver::Off;
    let offs = [
        Off::Setting,
        Off::Legacy,
        Off::Unsupported,
        Off::NoPlace,
        Off::Error("No such file or directory (os error 2)".into()),
    ];
    for o in &offs {
        match o {
            Off::Setting | Off::Legacy | Off::Unsupported | Off::NoPlace | Off::Error(_) => {}
        }
    }
    let mut failures = Vec::new();
    for (code, ja) in &codes {
        let n = ReplyNote::QueueWaitReason {
            code: Some(code.clone()),
            ja: ja.clone(),
        };
        let en = n.text_in(Lang::En);
        if en == *code || has_japanese(&en).is_some() {
            failures.push(format!(
                "{}: 待つ理由 `{code}` の英語が無い（種類の名前のまま / 日本語）: {en}",
                reply_note_where(&n, Lang::En)
            ));
        }
        if n.text_in(Lang::Ja) != *ja {
            failures.push(format!("待つ理由 `{code}` の日本語が調停役の文と違う"));
        }
    }
    for o in &offs {
        let n = ReplyNote::QueueJobserverOff {
            code: Some(o.code().into()),
            ja: o.text(),
        };
        let en = n.text_in(Lang::En);
        if en.ends_with(&format!("— {}", o.code())) || has_japanese(&en).is_some() {
            failures.push(format!(
                "{}: 札を配らない理由 `{}` の英語が無い: {en}",
                reply_note_where(&n, Lang::En),
                o.code()
            ));
        }
        if n.text_in(Lang::Ja) != format!("cargo の札: 配っていない — {}", o.text()) {
            failures.push(format!(
                "札を配らない理由 `{}` の日本語が調停役の文と違う",
                o.code()
            ));
        }
    }
    // `Off` の外で組む節（番人が居ない `not_started` ほか）も、`jobserver.rs` が書く `"code": "…"` は全部
    // 英語の文を持つ（足した種類の書き忘れをここで落とす）
    let literal_codes: Vec<&str> = JOBSERVER_SRC
        .split("\"code\": \"")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .collect();
    assert!(
        literal_codes.contains(&"not_started"),
        "{JOBSERVER_PATH}: 番人が居ない節の `code` を拾えない（字面が変わったならここを直す）"
    );
    for code in literal_codes {
        let n = ReplyNote::QueueJobserverOff {
            code: Some(code.into()),
            ja: "-".into(),
        };
        let en = n.text_in(Lang::En);
        if en.ends_with(&format!("— {code}")) || has_japanese(&en).is_some() {
            failures.push(format!(
                "{}: 札を配らない理由 `{code}`（{JOBSERVER_PATH}）の英語が無い: {en}",
                reply_note_where(&n, Lang::En)
            ));
        }
    }
    report_all(failures);
}

/// `tako queue` の「直近の諦め」の下の行と `tako usage` の注記を組む口は、文を型（`ReplyNote`）から引く
/// （日本語の固定文を書き戻すと英語表示にもそのまま出る = 行を名指して落とす）
#[test]
fn queueとusageの中身の口に日本語の固定文が無い() {
    let mut failures = Vec::new();
    for (path, src, head) in [
        (
            QUEUE_WRAPPER_PATH,
            QUEUE_WRAPPER_SRC,
            "pub fn gave_up_lines_in(",
        ),
        // `tako queue <コマンド>` の進みの行（stderr の待ち・開始・諦め・素通しの理由）
        (
            QUEUE_WRAPPER_PATH,
            QUEUE_WRAPPER_SRC,
            "pub fn waiting_line(",
        ),
        (QUEUE_WRAPPER_PATH, QUEUE_WRAPPER_SRC, "fn run_with("),
        (QUEUE_WRAPPER_PATH, QUEUE_WRAPPER_SRC, "fn run_direct("),
        (USAGE_PATH, USAGE_SRC, "pub fn usage_notes("),
        (USAGE_PATH, USAGE_SRC, "pub fn notes_in("),
    ] {
        let Some(lines) = front_scope_lines(src, Some(head)) else {
            failures.push(format!(
                "{path}: 走査の範囲 `{head}` が見つからない（関数の改名で番犬が空振りする。この表を直す）"
            ));
            continue;
        };
        for (line, text) in front_japanese(&lines) {
            failures.push(format!(
                "{path}:{line}: `{head}` に日本語の固定文がある = 英語表示にもそのまま出る \
                 （文は tako_control::ReplyNote へ）: {text}"
            ));
        }
    }
    report_all(failures);
}

const USAGE_PANEL_SRC: &str = include_str!("../../tako-app/src/usage_panel.rs");
const USAGE_PANEL_PATH: &str = "crates/tako-app/src/usage_panel.rs";
const RESOURCES_TEXT_SRC: &str = include_str!("../../tako-app/src/ui_text/resources.rs");
const RESOURCES_TEXT_PATH: &str = "crates/tako-app/src/ui_text/resources.rs";

/// `tako queue <コマンド>` の進みの行・右パネルの usage ビュー・resources ビューの待つ理由は表示言語で組む
/// （#2365 の続き）。言語を `Lang::Ja` に固定して組む（= 旧い日本語の口の形）と英語表示でもその文だけ
/// 日本語で出るので、行を名指して落とす。usage ビューの本体に日本語の固定文も置かない（画面の文は
/// `ui_text` の `tr!`）。resources の待つ理由の英語は CLI と同じ `ReplyNote::QueueWaitReason` から引く
/// （画面だけの英語の表を書き戻すと CLI と文がずれる = 字面を持つ行を名指して落とす）
#[test]
fn queueの進みの行とusageビューとresourcesの待つ理由は表示言語で組む() {
    let mut failures = Vec::new();
    let fixed_ja = |lines: &[(usize, &str)]| -> Vec<(usize, String)> {
        lines
            .iter()
            .filter(|(_, raw)| {
                let code = strip_line_comment(raw);
                !code.trim_start().starts_with("//") && code.contains("Lang::Ja")
            })
            .map(|(n, raw)| (*n, raw.trim().to_string()))
            .collect()
    };
    for head in [
        "pub fn waiting_line(",
        "fn run_with(",
        "fn run_direct(",
        "pub fn gave_up_lines_in(",
    ] {
        let Some(lines) = front_scope_lines(QUEUE_WRAPPER_SRC, Some(head)) else {
            failures.push(format!(
                "{QUEUE_WRAPPER_PATH}: 走査の範囲 `{head}` が見つからない（改名ならこの表を直す）"
            ));
            continue;
        };
        for (line, text) in fixed_ja(&lines) {
            failures.push(format!(
                "{QUEUE_WRAPPER_PATH}:{line}: `{head}` が言語を日本語に固定して組む = `tako queue <コマンド>` の\
                 英語表示にもその文だけ日本語で出る（`opts.lang` を渡す）: {text}"
            ));
        }
    }
    let panel = front_scope_lines(USAGE_PANEL_SRC, None).expect("usage_panel.rs の本体を引ける");
    for (line, text) in fixed_ja(&panel) {
        failures.push(format!(
            "{USAGE_PANEL_PATH}:{line}: usage ビューが言語を日本語に固定して組む = 英語表示でも「万」「直近 7 日」\
             ほかが出る（`tako_core::i18n::lang()` を渡す）: {text}"
        ));
    }
    for (line, text) in front_japanese(&panel) {
        failures.push(format!(
            "{USAGE_PANEL_PATH}:{line}: usage ビューの本体に日本語の固定文がある = 英語表示にもそのまま出る \
             （画面の文は ui_text の tr! へ）: {text}"
        ));
    }
    match front_scope_lines(RESOURCES_TEXT_SRC, Some("pub fn wait_reason(")) {
        Some(lines) => {
            if !lines
                .iter()
                .any(|(_, l)| l.contains("ReplyNote::QueueWaitReason"))
            {
                failures.push(format!(
                    "{RESOURCES_TEXT_PATH}: `wait_reason` が CLI と同じ `ReplyNote::QueueWaitReason` を通らない"
                ));
            }
            for (line, raw) in &lines {
                let code = strip_line_comment(raw);
                if code.trim_start().starts_with("//") {
                    continue;
                }
                if let Some(lit) = line_literals(code).into_iter().next() {
                    failures.push(format!(
                        "{RESOURCES_TEXT_PATH}:{line}: `wait_reason` が自前の文（\"{lit}\"）を持つ = CLI の \
                         `ReplyNote::QueueWaitReason` と文がずれる: {}",
                        raw.trim()
                    ));
                }
            }
        }
        None => failures.push(format!(
            "{RESOURCES_TEXT_PATH}: `pub fn wait_reason(` が見つからない（改名ならこの番犬を直す）"
        )),
    }
    report_all(failures);
}

/// #2365 の続き: `tako search`（横断検索・置換・置換の取り消し）と `tako jump` の人向けの表示の枠は表示言語
/// （`cli_lang()`）で組み、言語を日本語に固定しない（日本語の固定文そのものは `CLI_NOTE_SCOPES` の番犬が見る）
#[test]
fn searchとjumpの人向けの表示は表示言語で組む() {
    let mut failures = Vec::new();
    for head in [
        "fn print_search(",
        "fn print_replace(",
        "fn print_undo(",
        "fn print_jump(",
    ] {
        let Some(lines) = front_scope_lines(CLI_MAIN_SRC, Some(head)) else {
            failures.push(format!(
                "{CLI_MAIN_PATH}: 走査の範囲 `{head}` が見つからない（改名ならこの表を直す）"
            ));
            continue;
        };
        let code: Vec<(usize, &str)> = lines
            .iter()
            .map(|(n, raw)| (*n, strip_line_comment(raw)))
            .filter(|(_, code)| !code.trim_start().starts_with("//"))
            .collect();
        if !code.iter().any(|(_, c)| c.contains("cli_lang()")) {
            failures.push(format!(
                "{CLI_MAIN_PATH}: `{head}` が表示言語（`cli_lang()`）を引かない = 枠の言語が設定に従わない"
            ));
        }
        for (line, c) in code.iter().filter(|(_, c)| c.contains("Lang::Ja")) {
            failures.push(format!(
                "{CLI_MAIN_PATH}:{line}: `{head}` が言語を日本語に固定して組む = 英語表示にもその枠だけ日本語で\
                 出る（`cli_lang()` を渡す）: {}",
                c.trim()
            ));
        }
    }
    report_all(failures);
}

/// #2365 の続き: `tako context-budget`（check / fix）と `tako test-residue` の人向けの表示の枠も表示言語
/// （`cli_lang()`）で組む。残骸の種別の説明と判定の理由は tako-core の日英の対を表示言語で引き、応答の JSON 用の
/// 日本語の口（`Verdict::detail()` / `Note::ja()`）を表示に使わない（日本語の固定文そのものは `CLI_NOTE_SCOPES` の
/// 番犬が見る）
#[test]
fn context_budgetとtest_residueの人向けの表示は表示言語で組む() {
    let mut failures = Vec::new();
    for head in [
        "fn print_context_budget_check(",
        "fn print_context_budget_proposals(",
        "fn print_context_budget_fix(",
        "fn test_residue_local(",
    ] {
        let Some(lines) = front_scope_lines(CLI_MAIN_SRC, Some(head)) else {
            failures.push(format!(
                "{CLI_MAIN_PATH}: 走査の範囲 `{head}` が見つからない（改名ならこの表を直す）"
            ));
            continue;
        };
        let code: Vec<(usize, &str)> = lines
            .iter()
            .map(|(n, raw)| (*n, strip_line_comment(raw)))
            .filter(|(_, code)| !code.trim_start().starts_with("//"))
            .collect();
        if !code.iter().any(|(_, c)| c.contains("cli_lang()")) {
            failures.push(format!(
                "{CLI_MAIN_PATH}: `{head}` が表示言語（`cli_lang()`）を引かない = 枠の言語が設定に従わない"
            ));
        }
        for (line, c) in code.iter().filter(|(_, c)| {
            c.contains("Lang::Ja") || c.contains(".detail()") || c.contains(".ja()")
        }) {
            failures.push(format!(
                "{CLI_MAIN_PATH}:{line}: `{head}` が言語を日本語に固定して組む = 英語表示にもその文だけ日本語で\
                 出る（`cli_lang()` を渡す・判定の理由は `detail_in`・種別の説明は `note.text_in`）: {}",
                c.trim()
            ));
        }
    }
    report_all(failures);
}

const TEST_RESIDUE_SRC: &str = include_str!("../../tako-core/src/test_residue.rs");
const TEST_RESIDUE_PATH: &str = "crates/tako-core/src/test_residue.rs";

/// 残骸の判定の通し番号（網羅 match = 判定を足すと見本の表を足すまでここが E0004 で落ちる）
fn residue_verdict_index(v: &tako_core::test_residue::Verdict) -> usize {
    use tako_core::test_residue::Verdict;
    match v {
        Verdict::Own => 0,
        Verdict::Stale => 1,
        Verdict::InUse => 2,
        Verdict::ReusedPid => 3,
        Verdict::Unknown => 4,
    }
}
const RESIDUE_VERDICT_VARIANTS: usize = 5;

/// 判定の理由の #2365 より前の固定文（旧 `Verdict::detail`）
fn residue_verdict_table() -> Vec<(tako_core::test_residue::Verdict, &'static str)> {
    use tako_core::test_residue::Verdict;
    vec![
        (
            Verdict::Own,
            "このプロセス自身の置き場（終了時に自分で消す）",
        ),
        (Verdict::Stale, "所有プロセスが居ない = 消せる"),
        (Verdict::InUse, "所有プロセスが生きている = 使用中"),
        (
            Verdict::ReusedPid,
            "pid は生きているが dir より後に始まった = pid 再利用（見送る）",
        ),
        (
            Verdict::Unknown,
            "所有プロセスの生死を判定できない（見送る）",
        ),
    ]
}

/// 種別の説明の #2365 より前の固定文（旧 `KINDS[].note`。接頭辞, 文）
const RESIDUE_KIND_NOTES: &[(&str, &str)] = &[
    ("tako-test-data-", "cargo test の data dir（#944 の隔離先）"),
    (
        "tako-agent-config-",
        "検証プロセスの外部エージェント設定・シェル履歴（#1253 の隔離先）",
    ),
    (
        "tako-test-scratch-",
        "テスト本体が作る使い捨ての作業ディレクトリの親（#1312 の ScratchDir）",
    ),
    (
        "tako-test-orchestrator-",
        "cargo test のオーケストレーター設定（tako_control::orchestrator の隔離先）",
    ),
    (
        "tako-test-supervisor-",
        "cargo test の supervisor 監査ログ（tako_control::orchestrator の隔離先）",
    ),
];

/// #2365 の続き: 残骸の判定の理由（`Verdict::detail_in`）と種別の説明（`KINDS[].note`）は日英を持ち、
/// 日本語は #2365 より前の固定文とバイト一致。応答の JSON に載る日本語の口（`detail()` / `note.ja()`）も前のまま
#[test]
fn 残骸の判定の理由と種別の説明は日英を持ち日本語は2365より前と同じ() {
    let verdicts = residue_verdict_table();
    covers_every(
        &verdicts.iter().map(|(v, _)| *v).collect::<Vec<_>>(),
        residue_verdict_index,
        RESIDUE_VERDICT_VARIANTS,
        "test_residue::Verdict",
    );
    let mut failures = Vec::new();
    for (v, old) in verdicts {
        let d = format!("{v:?}");
        let at = |lang| {
            where_written(
                TEST_RESIDUE_SRC,
                TEST_RESIDUE_PATH,
                "impl Verdict {",
                &d,
                lang,
            )
        };
        check_core_row(
            &mut failures,
            at(Lang::Ja),
            at(Lang::En),
            format!("Verdict::{d}"),
            old,
            v.detail_in(Lang::Ja),
            v.detail_in(Lang::En),
        );
        if v.detail() != old {
            failures.push(format!(
                "{}: Verdict::{d} の応答の JSON 用の文（`detail()`）が #2365 より前と違う: {}",
                at(Lang::Ja),
                v.detail()
            ));
        }
    }
    let kinds = tako_core::test_residue::KINDS;
    if kinds.len() != RESIDUE_KIND_NOTES.len() {
        failures.push(format!(
            "{TEST_RESIDUE_PATH}: KINDS が {} 種で表は {} 種（種別を足したら旧文の表にも足す）",
            kinds.len(),
            RESIDUE_KIND_NOTES.len()
        ));
    }
    for kind in kinds {
        // 名指しは `prefix: "<接頭辞>"` の行の次（`note:` の行）
        let at = TEST_RESIDUE_SRC
            .lines()
            .position(|l| l.contains(&format!("prefix: \"{}\"", kind.prefix)))
            .map(|i| format!("{TEST_RESIDUE_PATH}:{}", i + 2))
            .unwrap_or_else(|| {
                format!("{TEST_RESIDUE_PATH}（{} の行が見つからない）", kind.prefix)
            });
        let Some((_, old)) = RESIDUE_KIND_NOTES.iter().find(|(p, _)| *p == kind.prefix) else {
            failures.push(format!("{at}: {} の旧文が表に無い", kind.prefix));
            continue;
        };
        check_core_row(
            &mut failures,
            at.clone(),
            at,
            format!("KINDS[{}].note", kind.prefix),
            old,
            kind.note.ja(),
            kind.note.en(),
        );
    }
    report_all(failures);
}

/// 調停役が `priority` の応答に載せる `note` は 1 種類だけ（英語はその意味を固定文で言う）。調停役の文を
/// 変えたら英語の腕（`ReplyNote::QueuePriorityRunningNote`）も直す
#[test]
fn queueの優先度の注記は調停役の文と同じ前提() {
    let note = "走っている処理は止めない（優先度は待ちの並びにだけ効く）";
    assert_eq!(
        QUEUE_SRC.matches("v[\"note\"] = json!(").count(),
        1,
        "{QUEUE_PATH}: priority の応答の `note` が 1 種類でなくなった（英語の腕を見直す）"
    );
    assert!(
        QUEUE_SRC.contains(&format!("v[\"note\"] = json!(\"{note}\")")),
        "{QUEUE_PATH}: priority の応答の `note` の文が変わった（`QueuePriorityRunningNote` の英語を直す）"
    );
    let n = ReplyNote::QueuePriorityRunningNote(note.into());
    assert_eq!(n.text_in(Lang::Ja), note);
    assert!(has_japanese(&n.text_in(Lang::En)).is_none());
}

/// `tako usage` の注記（応答の `notes`）は組み上がった応答から組む 1 実装。日本語は #2365 より前に
/// `usage::payload_in` が直書きしていた文と並びが同じで、英語に日本語が混ざらない
#[test]
fn usageの注記は応答から組み日本語は2365より前と一致() {
    use tako_control::usage::usage_notes;
    let share = |kind: &str, available: bool, scope: &str| json!({"kind": kind, "available": available, "scope": scope, "unestimated_usd": 0.5});
    let usage =
        |shares: Vec<Value>| json!({"range": {}, "total": {}, "groups": [], "limit_share": shares});
    // ログインの鍵の順（内訳の並び）は応答の並び（最初に見えた順）と違う
    let payload = json!({
        "index": {"enabled": true, "update": {"caught_up": false, "pending_files": 12, "pending_bytes": 340u64 * 1024 * 1024}},
        "price_table_as_of": "2026-10-15",
        "unpriced_models": ["gpt-x", "o9"],
        "logins": [
            {"label": "A", "login": "ffff", "agent": "claude",
             "usage": usage(vec![share("seven_day", true, "period"), share("five_hour", false, "period")])},
            {"label": "B", "login": "aaaa", "agent": "claude",
             "usage": usage(vec![share("five_hour", false, "period"), share("seven_day", false, "period")])},
            {"label": "C", "login": "cccc", "agent": "codex",
             "usage": usage(vec![share("five_hour", false, "period")])},
            {"label": "D", "login": "dddd", "agent": "claude"},
        ],
    });
    let old = [
        "api_usd は API 換算（モデル別の単価 × 5 成分。単価表 2026-10-15）で、サブスクリプションの請求額ではない",
        "単価表に無いモデル（gpt-x / o9）は API 換算に含めず unpriced_tokens に数えた",
        "limit_share は観測した % の増分を、観測点の間の区間の使用量（API 換算）の比で段へ配った値。\
         範囲は期間に重なるすべての窓の延べ（窓をまたぐと 100% を超えうる）",
        "outside（tako の外）は区間にローカルの使用量が無いのに % が増えた分（claude.ai・別の PC など）。\
         estimated（推定）は観測の区間の外（最後の観測より後・観測の無い窓）の使用量を、直近 7 日の区間の \
         1% あたりの API 換算の中央値で割った値",
        "観測の無いログインと枠は % を出していない: ログイン B（5h / 7d）・ログイン A（5h）。\
         tako mod の効いた claude のペインが利用制限を報告すると記録が始まる",
        "codex のログインで rollout の rate_limits にその枠が出ていないものは % を出していない: \
         ログイン C（5h）（プランが週の枠だけ等）",
        "codex は rollout の token_count の累積の差分を使用量に、rate_limits を観測にして過去の分まで配る。\
         codex のモデルは単価表に無いので API 換算は出ず、% は生トークンの比で配る。rollout はどのログインで\
         使ったかを持たないので、過去の分も今の auth.json のログインへ寄せる",
        "unestimated_usd / unestimated_tokens は観測の区間の外の使用量のうち、係数が無く % へ直せなかった分",
        "索引はまだ読み途中（残り 12 本・340 MB）。GUI が背景で続ける（CLI は tako usage で追いつく）",
    ];
    let notes = usage_notes(&payload);
    let ja: Vec<String> = notes.iter().map(|n| n.text_in(Lang::Ja)).collect();
    assert_eq!(ja, old, "{USAGE_PATH}: usage_notes の日本語・並び");
    for n in &notes {
        let en = n.text_in(Lang::En);
        assert!(
            has_japanese(&en).is_none(),
            "{}: {en}",
            reply_note_where(n, Lang::En)
        );
    }
    // 今の窓だけ・ほかの更新が読み進めている最中・単価表に無いモデルが無い
    let mut current = payload.clone();
    current["unpriced_models"] = json!([]);
    current["logins"] = json!([{"label": "A", "login": "a", "agent": "claude",
        "usage": usage(vec![json!({"kind": "seven_day", "available": true, "scope": "current_window"})])}]);
    current["index"]["update"] = json!({"stopped": "locked", "caught_up": false});
    let ja: Vec<String> = usage_notes(&current)
        .iter()
        .map(|n| n.text_in(Lang::Ja))
        .collect();
    assert_eq!(
        ja,
        [
            old[0].to_string(),
            "limit_share は観測した % の増分を、観測点の間の区間の使用量（API 換算）の比で段へ配った値。\
             範囲は枠（5h / 7d）ごとの今の窓の、期間に重なる分。今の窓を丸ごと見るときは段の合計 + tako の外 = 最新の観測"
                .to_string(),
            old[3].to_string(),
            "ほかの更新（CLI / GUI の背景）が索引を読み進めている最中なので、今ある索引で答えた".to_string(),
        ],
        "{USAGE_PATH}: 今の窓・読み進めの最中"
    );
    // 索引を切っている（A/B）応答には注記が無い
    assert!(usage_notes(&json!({"index": {"enabled": false}})).is_empty());
}

/// `tako usage` の段の名前の言い換え（応答の `groups[].name` = 日本語の口）は日英を持ち、日本語は
/// #2365 より前の `report::group_name` の文と一致する（英語表示は応答の `key` から組み直す）
#[test]
fn usageの段の名前の言い換えは日英を持ち日本語は2365より前と一致() {
    use tako_core::usage::report::{group_name, group_name_in, By, GroupKey};
    let empty = GroupKey::default();
    let profile = GroupKey {
        profile: Some("ops".into()),
        ..GroupKey::default()
    };
    let session = GroupKey {
        session: Some("0123456789abcdef".into()),
        label: Some("fix".into()),
        ..GroupKey::default()
    };
    let cases = [
        (By::Login, &empty, "合計"),
        (By::Account, &empty, "不明"),
        (By::Project, &empty, "未分類"),
        (By::Project, &profile, "プロファイル: ops"),
        (By::Issue, &empty, "未分類 Issue なし"),
        (By::TaskType, &empty, "種別なし"),
        (By::Session, &session, "01234567 手動 未分類 fix"),
        (By::Role, &empty, "手動"),
        (By::Model, &empty, "-"),
    ];
    for (by, key, old) in cases {
        assert_eq!(group_name_in(by, key, Lang::Ja), old, "{by:?}");
        assert_eq!(group_name(by, key), old, "{by:?}: 日本語の口");
        let en = group_name_in(by, key, Lang::En);
        assert!(has_japanese(&en).is_none(), "{by:?}: 英語 {en}");
    }
}

// ---- #2365 の続き: check-health 一式（`HealthText`）と、`tako setup --check` と共有する診断 ----
//
// check-health の CLI の表示・dispatch の `issues`・環境診断（`diagnostics.rs` = `tako setup --check` と
// 同じ行）の文は `HealthText` が日英を持つ。他モジュールの文（setup_bootstrap / shell_integration /
// setup_deps / setup_remaining / tako-core の理由）は各モジュールの `_in(lang)` が持つ。ここでは
// (1) `HealthText` の全バリアントの日英と、#2365 より前の固定文とのバイト一致（腕の行を名指す）
// (2) 診断・dispatch の check-health・`tako setup --check` の組み立てに日本語の固定文が無く、
//     日本語の口（`Lang::Ja` 固定・`_in` の無い旧い口）を呼んでいない
// (3) 共有する他モジュールの `_in(lang)` の英語に日本語が混ざらない
// を見る

use tako_control::{ContainerLimitNote, HealthText};

const HEALTH_TEXT_SRC: &str = include_str!("../src/health_text.rs");
const HEALTH_TEXT_PATH: &str = "crates/tako-control/src/health_text.rs";
const DIAGNOSTICS_SRC: &str = include_str!("../src/diagnostics.rs");
const DIAGNOSTICS_PATH: &str = "crates/tako-control/src/diagnostics.rs";
const SETUP_CLI_SRC: &str = include_str!("../../tako-cli/src/setup.rs");
const SETUP_CLI_PATH: &str = "crates/tako-cli/src/setup.rs";

/// `HealthText` の通し番号（網羅 match）
fn health_text_index(t: &HealthText) -> usize {
    use HealthText as H;
    match t {
        H::UnknownReason => 0,
        H::Unknown => 1,
        H::LoginShellWaitHint => 2,
        H::AuthUnknown { .. } => 3,
        H::StepUnknown { .. } => 4,
        H::AgentUnknown { .. } => 5,
        H::AgentCliUnconfirmed(_) => 6,
        H::AgentCliNone => 7,
        H::AgentCliNoneHint => 8,
        H::AgentCliReady(_) => 9,
        H::AgentDone(_) => 10,
        H::AgentStatusUnreadable { .. } => 11,
        H::AgentsUnconfirmed { .. } => 12,
        H::AgentsHeading => 13,
        H::AgentsNoneFound => 14,
        H::AgentsDetected(_) => 15,
        H::SignedIn => 16,
        H::SignedOut => 17,
        H::PlanUnknown => 18,
        H::AgentDetectedLine { .. } => 19,
        H::AgentUnconfirmedLine { .. } => 20,
        H::RoleCodex => 21,
        H::RoleAgy => 22,
        H::DepNotFound { .. } => 23,
        H::DepPurpose(_) => 24,
        H::DepOptionalNote => 25,
        H::FdaGranted => 26,
        H::FdaNotGranted => 27,
        H::FdaNotGrantedDetail => 28,
        H::McpRegistered(_) => 29,
        H::McpPathGone(_) => 30,
        H::McpRegisteredPath(_) => 31,
        H::McpRepairHint => 32,
        H::McpClaudeUnconfirmed { .. } => 33,
        H::McpNotRegistered(_) => 34,
        H::McpEnvMissing(_) => 35,
        H::McpNoTools => 36,
        H::McpReinstall(_) => 37,
        H::McpUnknown(_) => 38,
        H::ConfigNoHome => 39,
        H::ConfigNotCreated => 40,
        H::ConfigUnreadable(_) => 41,
        H::SetupIncomplete => 42,
        H::SetupDone(_) => 43,
        H::UpdateLatest(_) => 44,
        H::UpdatePending(_) => 45,
        H::UpdateUnknown(_) => 46,
        H::UpdateUnapplied(_) => 47,
        H::DefaultAgent(_) => 48,
        H::Plans(_) => 49,
        H::InstructionsExist(_) => 50,
        H::InstructionsMissing(_) => 51,
        H::SyncNotConfigured => 52,
        H::SyncUpToDate => 53,
        H::SyncOutdated => 54,
        H::SyncSourceMissing(_) => 55,
        H::SyncOther(_) => 56,
        H::SyncFailed(_) => 57,
        H::SleepOff => 58,
        H::SleepOn { .. } => 59,
        H::LidOff => 60,
        H::LidSudoersMissing => 61,
        H::LidOn => 62,
        H::ShareLinked(_) => 63,
        H::ShareLinkedUsage => 64,
        H::ShareBroken(_) => 65,
        H::ShareRelink(_) => 66,
        H::ShareUnlinked => 67,
        H::ShareManaged { .. } => 68,
        H::ShareAdopt(_) => 69,
        H::ShareDuplicate => 70,
        H::ShareFresh(_) => 71,
        H::ShareFreshWhat => 72,
        H::ShareFreshSafe => 73,
        H::ProfilesCount { .. } => 74,
        H::ProfilesNone => 75,
        H::ProfilesFailed(_) => 76,
        H::RemoteStoppedUnexpectedly => 77,
        H::RemoteStartHint => 78,
        H::RemoteStopped => 79,
        H::RemoteUnreachable => 80,
        H::RemoteStatusHint => 81,
        H::RemoteRunning(_) => 82,
        H::IpcUp => 83,
        H::IpcDown => 84,
        H::IpcDownReason(_) => 85,
        H::IpcNoDataDir => 86,
        H::IpcTooDeep => 87,
        H::IpcPathTooLong { .. } => 88,
        H::IpcShallowerHint => 89,
        H::IpcAppNotRunning => 90,
        H::CliPathUnconfirmed(_) => 91,
        H::VersionUnconfirmed { .. } => 92,
        H::VersionMismatch { .. } => 93,
        H::TmuxMissing => 94,
        H::PersistOff => 95,
        H::IpcNotBoundTooLong { .. } => 96,
        H::IpcNotBound(_) => 97,
        H::IpcDetachedStuck { .. } => 98,
        H::IpcDetached { .. } => 99,
        H::PipeDown { .. } => 100,
        H::FdRaiseFailed { .. } => 101,
        H::FdNearExhaustion { .. } => 102,
        H::FdContainerNear { .. } => 103,
        H::FdContainerUnreachable { .. } => 104,
        H::EncodingPinGaveUp { .. } => 105,
        H::ModNoReport { .. } => 106,
        H::AppUnreachable(_) => 107,
        H::ConnectionUnreachable(_) => 108,
        H::AppUnreachableRefusal => 109,
        H::Healthy(_) => 110,
        H::Versions { .. } => 111,
        H::FdUsage { .. } => 112,
        H::FdRaised { .. } => 113,
        H::FdAlreadyEnough(_) => 114,
        H::FdHardCapped(_) => 115,
        H::FdFailed(_) => 116,
        H::FdLegacy => 117,
        H::ContainerNotRunning => 118,
        H::ContainerUnreachable(_) => 119,
        H::ContainerUsage { .. } => 120,
        H::ContainerRaised(_) => 121,
        H::ContainerPredates(_) => 122,
        H::ContainerLegacy => 123,
        H::ContainerLaunchValue => 124,
        H::IpcEndpoint(_) => 125,
        H::IpcErrorLine(_) => 126,
        H::WatchCounts { .. } => 127,
        H::WatchLastRebind { .. } => 128,
        H::WatchRebindError(_) => 129,
        H::PipeDownLine { .. } => 130,
        H::PipeOk(_) => 131,
        H::PipeOkWithOutages { .. } => 132,
        H::PipeLastRecovery { .. } => 133,
        H::FixedPathHeld(_) => 134,
        H::FixedPathReclaimed(_) => 135,
        H::GuiAliveUnreachable { .. } => 136,
        H::SocketRefused => 137,
        H::SocketMissing => 138,
        H::NotConnected => 139,
        H::GuiNotRunning(_) => 140,
        H::GuiReachable(_) => 141,
        H::NextStep(_) => 142,
        H::StartTako => 143,
        H::AliveUnreachableNext { .. } => 144,
        H::SetupCheckTitle => 145,
        H::NoteSeparator => 146,
        // #2912: アカウントごとの設定 dir の tako の MCP
        H::McpAccount { .. } => 147,
        H::McpAccountRegisterHint { .. } => 148,
    }
}
const HEALTH_TEXT_VARIANTS: usize = 149;

/// 見本と #2365 より前の固定文（diagnostics / dispatch / CLI `main.rs` / setup.rs が書いていた文を見本の値で展開）。
/// 値は英語の検査が日本語の混入を値のせいにしないよう ASCII だけで書く。中身で腕を分けるバリアントは両方を並べる。
/// `IpcNotBoundTooLong` だけは旧文の途中に字下げの空白 13 個ずつが紛れ込んでいた（`\` の継続が抜けていた）ので、
/// 空白を外した形を正とする（意図した差。PR に書く）
fn health_text_table() -> Vec<(HealthText, String)> {
    use HealthText as H;
    let s = |v: &str| v.to_string();
    vec![
        (H::UnknownReason, s("理由不明")),
        (H::Unknown, s("不明")),
        (H::LoginShellWaitHint, s(".zprofile などのログインシェルの設定が入力を待っていないか確かめてください")),
        (H::AuthUnknown { secs: 10 }, s("認証: 不明（10 秒で応答なし）")),
        (H::StepUnknown { install: true, secs: 5 }, s("導入: 不明（ログインシェルが 5 秒で応答なし）")),
        (H::StepUnknown { install: false, secs: 5 }, s("PATH: 不明（ログインシェルが 5 秒で応答なし）")),
        (H::AgentUnknown { agent: s("claude"), text: s("X") }, s("claude のX")),
        (H::AgentCliUnconfirmed(s("claude X")), s("エージェント CLI の導入: 使える系統を確かめられません（claude X）")),
        (H::AgentCliNone, s("エージェント CLI の導入: 使える系統がありません")),
        (H::AgentCliNoneHint, s("         tako setup を実行すると、ここから最後まで案内します")),
        (H::AgentCliReady(s("claude / codex")), s("エージェント CLI の導入: 使える系統 claude / codex（導入 / PATH / ログイン）")),
        (H::AgentDone(s("claude")), s("claude: 完了")),
        (H::AgentStatusUnreadable { agent: s("agy"), error: s("boom") }, s("agy: 確認できません（boom）")),
        (H::AgentsUnconfirmed { names: s("claude / agy"), secs: 5 }, s("claude / agy を確かめられません（ログインシェルが 5 秒で応答なし）")),
        (H::AgentsHeading, s("  エージェント CLI:")),
        (H::AgentsNoneFound, s("claude / codex / agy のいずれも見つかりません")),
        (H::AgentsDetected(s("claude")), s("検出: claude")),
        (H::SignedIn, s("認証済み")),
        (H::SignedOut, s("未認証")),
        (H::PlanUnknown, s("プラン不明")),
        (H::AgentDetectedLine { agent: s("claude"), path: s("/opt/fake/bin/claude"), auth: s("max") }, s("    [検出] claude: /opt/fake/bin/claude（max）")),
        (H::AgentUnconfirmedLine { agent: s("agy"), secs: 5 }, s("    [警告] agy: 確かめられません（ログインシェルが 5 秒で応答なし）")),
        (H::RoleCodex, s("Codex: master 起動時にも一時注入")),
        (H::RoleAgy, s("agy: worker 専用（master は非対応）")),
        (H::DepNotFound { bin: s("tmux"), required: false }, s("tmux: 見つかりません（任意）")),
        (H::DepNotFound { bin: s("tmux"), required: true }, s("tmux: 見つかりません（必須）")),
        (H::DepPurpose(s("git panel")), s("      用途: git panel")),
        (H::DepOptionalNote, s("      無くても tako 自体は動きますが、上記の機能が使えません")),
        (H::FdaGranted, s("フルディスクアクセス: 付与済み（許可ダイアログは表示されません）")),
        (H::FdaNotGranted, s("フルディスクアクセス: 未付与（推奨）")),
        (
            H::FdaNotGrantedDetail,
            [
                "      macOS が「tako.app から、ほかのアプリからのデータへのアクセス権を",
                "      求められています」と頻繁に表示する原因です。フルディスクアクセスを",
                "      付与すると、このダイアログが出なくなります。",
                "      設定方法: システム設定 → プライバシーとセキュリティ → フルディスクアクセス → tako を追加",
                "      付与方法: tako fda open でシステム設定を開き、tako を追加してください",
            ]
            .join("\n"),
        ),
        (H::McpRegistered(s("Claude")), s("Claude MCP: tako が登録済み")),
        (H::McpPathGone(s("codex")), s("codex MCP: 登録済みだがパスが消失しています")),
        (H::McpRegisteredPath(s("/opt/tako mcp serve")), s("         登録パス: /opt/tako mcp serve")),
        (H::McpRepairHint, s("         tako setup または tako setup-mcp で修復できます")),
        (H::McpClaudeUnconfirmed { label: s("claude mcp list"), secs: 10 }, s("Claude MCP: 登録状態を確認できません（claude mcp list が 10 秒で応答なし）")),
        (H::McpNotRegistered(s("agy")), s("agy MCP: tako が未登録（tako setup-mcp で登録できます）")),
        (H::McpEnvMissing(s("codex")), s("codex MCP: 登録済みだが tako と通信する env の転送設定がありません")),
        (H::McpNoTools, s("         そのままだとツールが 0 個になります")),
        (H::McpReinstall(s("codex")), s("         tako setup-mcp --agent codex で入れ直せます")),
        (H::McpUnknown(s("agy")), s("agy MCP: 登録状態を確認できません（agy mcp list を手で確認してください）")),
        (H::ConfigNoHome, s("config.yaml: 置き場を特定できません（HOME が未設定）")),
        (H::ConfigNotCreated, s("config.yaml: 未作成")),
        (H::ConfigUnreadable(s("bad yaml")), s("config.yaml: 読めません（bad yaml）")),
        (H::SetupIncomplete, s("セットアップ: 未完了")),
        (H::SetupDone(Some(s("2026-11-01T00:00:00Z"))), s("セットアップ: 完了済み (2026-11-01T00:00:00Z)")),
        (H::SetupDone(None), s("セットアップ: 完了済み (日時不明)")),
        (H::UpdateLatest(12), s("アップデート追従: 最新（rev 12）")),
        (H::UpdatePending(3), s("アップデート追従: 未適用の setup 変更が 3 件（tako setup --changes で詳細）")),
        (H::UpdateUnknown(s("io")), s("アップデート追従: 確認できません（io）")),
        (H::UpdateUnapplied(12), s("アップデート追従: 未適用（現在の setup リビジョンは 12）")),
        (H::DefaultAgent(s("claude")), s("既定エージェント: claude")),
        (H::Plans(s("anthropic=max")), s("申告・検出プラン: anthropic=max")),
        (H::InstructionsExist(s("~/.claude/CLAUDE.md")), s("~/.claude/CLAUDE.md: 存在します")),
        (H::InstructionsMissing(s("~/.claude/CLAUDE.md")), s("~/.claude/CLAUDE.md: 未作成")),
        (H::SyncNotConfigured, s("エージェント共通ルール同期: 未設定")),
        (H::SyncUpToDate, s("エージェント共通ルール同期: 最新")),
        (H::SyncOutdated, s("エージェント共通ルール同期: ずれあり（tako agents sync-rules で同期）")),
        (H::SyncSourceMissing(s("~/rules.md")), s("エージェント共通ルール同期: 正本が見つからない (~/rules.md)")),
        (H::SyncOther(s("weird")), s("エージェント共通ルール同期: weird")),
        (H::SyncFailed(s("io")), s("エージェント共通ルール同期: 確認失敗 (io)")),
        (H::SleepOff, s("スリープ防止: 無効（tako sleep-guard set --mode while-agents-running で有効化）")),
        (H::SleepOn { mode: s("while-agents-running"), power: s("ac-only") }, s("スリープ防止: mode=while-agents-running, power=ac-only")),
        (H::LidOff, s("蓋閉じ防止: 未設定（tako sleep-guard install-lid-sleep で有効化）")),
        (H::LidSudoersMissing, s("蓋閉じ防止: while-agents-running だが sudoers 未登録（tako sleep-guard install-lid-sleep で登録）")),
        (H::LidOn, s("蓋閉じ防止: while-agents-running")),
        (H::ShareLinked(s("git@x:y.git")), s("  [OK] 設定共有: 配線済み（git@x:y.git）")),
        (H::ShareLinkedUsage, s("       差分は `tako config status`、同期は `tako config push` / `pull`")),
        (H::ShareBroken(s("/x")), s("  [警告] 設定共有: 配線先が git リポジトリではありません（/x）")),
        (H::ShareRelink(s("tako config link /x")), s("         `tako config link /x` で繋ぎ直せます")),
        (H::ShareUnlinked, s("  [情報] 設定共有: 未配線")),
        (H::ShareManaged { path: s("~/.claude"), repo: s("git@x"), same: true }, s("         ~/.claude は既に git@x で管理されています（tako の置き場と一致）")),
        (H::ShareManaged { path: s("~/.claude"), repo: s("git@x"), same: false }, s("         ~/.claude は既に git@x で管理されています（tako の置き場とは別）")),
        (H::ShareAdopt(s("tako config link git@x")), s("         同じリポジトリへ相乗りするなら `tako config link git@x`")),
        (H::ShareDuplicate, s("         別のリポジトリを作ると同じ内容が 2 箇所に並びます（二重管理）")),
        (H::ShareFresh(s("tako config init")), s("  [情報] 設定共有: 未配線（複数デバイスで同じ AI 設定を使うなら `tako config init`）")),
        (H::ShareFreshWhat, s("         claude のグローバル指示と tako の宣言的設定を git 1 本で共有します")),
        (H::ShareFreshSafe, s("         秘匿情報とこのマシン固有の状態は共有対象から構造的に外れます")),
        (H::ProfilesCount { count: 2, shown: s("default, work"), rest: 0 }, s("プロファイル: 2 個（default, work）")),
        (H::ProfilesNone, s("プロファイル: 未作成（tako master で自動生成されます）")),
        (H::ProfilesFailed(s("io")), s("プロファイル: 確認失敗 (io)")),
        (H::RemoteStoppedUnexpectedly, s("リモート公開: 前回は公開していましたが、いまは止まっています")),
        (H::RemoteStartHint, s("         tako remote start で公開し直せます")),
        (H::RemoteStopped, s("リモート公開: 停止中（スマホから使うなら tako remote start）")),
        (H::RemoteUnreachable, s("リモート公開: 稼働中ですが tailnet からは届いていません")),
        (H::RemoteStatusHint, s("         tako remote status で詳細を確認できます")),
        (H::RemoteRunning(123), s("リモート公開: 稼働中（pid 123）")),
        (H::IpcUp, s("IPC の受け口: 立っています（tako CLI / MCP が届きます）")),
        (H::IpcDown, s("IPC の受け口: 立っていません（tako CLI / MCP は届きません）")),
        (H::IpcDownReason(Some(s("EADDRINUSE"))), s("         理由: EADDRINUSE")),
        (H::IpcDownReason(None), s("         理由: 理由不明")),
        (H::IpcNoDataDir, s("IPC の受け口: データディレクトリを特定できません")),
        (H::IpcTooDeep, s("IPC の受け口: データディレクトリが深すぎます（tako CLI / MCP は届きません）")),
        (H::IpcPathTooLong { bytes: 120, limit: 104 }, s("         ソケットパスが 120 バイトで上限 104 バイトを超えています")),
        (H::IpcShallowerHint, s("         もっと浅い TAKO_DATA_DIR で起動し直してください")),
        (H::IpcAppNotRunning, s("IPC の受け口: 届きません（tako アプリが起動していません）")),
        (H::CliPathUnconfirmed(5), s("tako CLI が PATH に在るかを確かめられない（ログインシェルが 5 秒で応答しない）。.zprofile などのログインシェルの設定が入力を待っていないか確かめること（#1533）")),
        (H::VersionUnconfirmed { label: s("tako --version"), secs: 5 }, s("CLI バージョンを確かめられない（`tako --version` が 5 秒で応答しない）")),
        (H::VersionMismatch { cli: Some(s("0.8.38")), app: s("0.8.39") }, s("CLI バージョン (0.8.38) とアプリバージョン (0.8.39) が不一致。build-app.sh --install で最新の CLI をインストールすること")),
        (H::VersionMismatch { cli: None, app: s("0.8.39") }, s("CLI バージョン (不明) とアプリバージョン (0.8.39) が不一致。build-app.sh --install で最新の CLI をインストールすること")),
        (H::TmuxMissing, s("tmux がインストールされていない。タブ構成の保存・復元は機能するが、実行中プロセス・画面内容の復元（完全復元）は使えない。brew install tmux でインストール可能")),
        (H::PersistOff, s("セッション永続化が無効。tako persist on で有効にすると、tako 再起動時にプロセスと画面内容が復元される")),
        (H::IpcNotBoundTooLong { bytes: 120, limit: 104 }, s("IPC の受け口が立っていない（tako CLI / MCP は届かない）: データディレクトリが深く、ソケットパスが 120 バイトで上限 104 バイトを超えている。もっと浅い TAKO_DATA_DIR で起動し直すこと")),
        (H::IpcNotBound(Some(s("EADDRINUSE"))), s("IPC の受け口が立っていない（tako CLI / MCP は届かない）: EADDRINUSE")),
        (H::IpcNotBound(None), s("IPC の受け口が立っていない（tako CLI / MCP は届かない）: 理由不明")),
        (H::IpcDetachedStuck { reason: s("R"), error: s("E"), secs: 2 }, s("IPC の受け口がソケットのパスから切り離されている（tako CLI / MCP の stdio は届かない）: R・張り直せない（E）。2 秒ごとにやり直す。戻らなければ tako を再起動する（#2002）")),
        (H::IpcDetached { reason: s("R"), secs: 2 }, s("IPC の受け口がソケットのパスから切り離されている（tako CLI / MCP の stdio は届かない）: R。同じデータディレクトリで別の tako が動いていないか確かめる。そのファイルが消えれば 2 秒以内に張り直す（#2002）")),
        (H::PipeDown { error: Some(s("E")), streak: 3, max_secs: 30 }, s("IPC の名前付きパイプの待ち受けを作れていない（tako CLI / MCP の stdio は届かない）: E・3 回続けて失敗。間を置いて（最長 30 秒ごとに）作り直している。戻らなければ tako を再起動する（#2361）")),
        (H::FdRaiseFailed { error: Some(s("EPERM")), soft: Some(256) }, s("起動時にファイル記述子（fd）の上限を引き上げられなかった（EPERM）。soft 256 のまま動いているので、ペインが増えると tako CLI / MCP が届かなくなる。tako を再起動しても直らなければ launchctl limit maxfiles で上限を確かめる（#2359）")),
        (H::FdRaiseFailed { error: None, soft: None }, s("起動時にファイル記述子（fd）の上限を引き上げられなかった（理由不明）。soft ? のまま動いているので、ペインが増えると tako CLI / MCP が届かなくなる。tako を再起動しても直らなければ launchctl limit maxfiles で上限を確かめる（#2359）")),
        (H::FdNearExhaustion { open: 170, soft: 200, percent: 85, remaining: 30, per_pane: 4, not_raised: Some(s("hard_capped")) }, s("ファイル記述子（fd）の使用が上限に近い: 170 / 200 本（85%・残り 30 本）。上限に達すると tako CLI / MCP が届かなくなり（繋がっても GUI がすぐ閉じる）、新しいペインも開けない。使っていないペイン・タブを閉じること（1 ペインで約 4 本）。起動時に上限を引き上げていない（hard_capped）。ペインの数に比べて多すぎるなら漏れの疑いがあるので persist.log を添えて報告する（#2359）")),
        (H::FdNearExhaustion { open: 170, soft: 200, percent: 85, remaining: 30, per_pane: 4, not_raised: None }, s("ファイル記述子（fd）の使用が上限に近い: 170 / 200 本（85%・残り 30 本）。上限に達すると tako CLI / MCP が届かなくなり（繋がっても GUI がすぐ閉じる）、新しいペインも開けない。使っていないペイン・タブを閉じること（1 ペインで約 4 本）。ペインの数に比べて多すぎるなら漏れの疑いがあるので persist.log を添えて報告する（#2359）")),
        (H::FdContainerNear { pid: 77, open: 210, soft: 256, percent: 82, remaining: 46, per_pane: 3, limit: ContainerLimitNote::Raised }, s("器の tmux サーバー（pid 77）のファイル記述子（fd）の使用が上限に近い: 210 / 256 本（82%・残り 46 本）。上限に達すると器に新しいペインを作れず（create window failed: fork failed: Too many open files）、器への問い合わせ（画面の読み取り・生死の確認）もすべて返らなくなる。使っていないペインを閉じること（器の 1 ペインで約 3 本）（#2367）")),
        (H::FdContainerNear { pid: 77, open: 210, soft: 256, percent: 82, remaining: 46, per_pane: 3, limit: ContainerLimitNote::Predates { soft: 256, capacity: 83 } }, s("器の tmux サーバー（pid 77）のファイル記述子（fd）の使用が上限に近い: 210 / 256 本（82%・残り 46 本）。上限に達すると器に新しいペインを作れず（create window failed: fork failed: Too many open files）、器への問い合わせ（画面の読み取り・生死の確認）もすべて返らなくなる。使っていないペインを閉じること（器の 1 ペインで約 3 本）。このサーバーは fd の上限の引き上げより前に起きたので起動時の 256 のまま（約 83 ペインで詰まる）。上がるのは次にサーバーが起きたとき（器のセッションがすべて終わった後。tako を再起動しても器は残るので上がらない）（#2367）")),
        (H::FdContainerNear { pid: 77, open: 210, soft: 256, percent: 82, remaining: 46, per_pane: 3, limit: ContainerLimitNote::Legacy }, s("器の tmux サーバー（pid 77）のファイル記述子（fd）の使用が上限に近い: 210 / 256 本（82%・残り 46 本）。上限に達すると器に新しいペインを作れず（create window failed: fork failed: Too many open files）、器への問い合わせ（画面の読み取り・生死の確認）もすべて返らなくなる。使っていないペインを閉じること（器の 1 ペインで約 3 本）。TAKO_2367_LEGACY のため引き上げた値を渡していない（#2367）")),
        (H::FdContainerNear { pid: 77, open: 210, soft: 256, percent: 82, remaining: 46, per_pane: 3, limit: ContainerLimitNote::LaunchValue(None) }, s("器の tmux サーバー（pid 77）のファイル記述子（fd）の使用が上限に近い: 210 / 256 本（82%・残り 46 本）。上限に達すると器に新しいペインを作れず（create window failed: fork failed: Too many open files）、器への問い合わせ（画面の読み取り・生死の確認）もすべて返らなくなる。使っていないペインを閉じること（器の 1 ペインで約 3 本）。tako 自身が起動時に上限を引き上げていない（記録なし）ので器も起動時の値のまま（#2367）")),
        (H::FdContainerUnreachable { reason: s("R"), last: Some((77, Some(256), Some(300))), per_pane: 3 }, s("器の tmux サーバーに問い合わせが届かない（R）。fd の上限に届いたサーバーは生きたまま、すべての問い合わせをこう返す（tmux 3.6b）。前に読めたサーバー（pid 77）は soft 256・いまの使用数は 300 本。上限に届いているなら、使っていないペインを閉じると戻る（器の 1 ペインで約 3 本）（#2367）")),
        (H::FdContainerUnreachable { reason: s("R"), last: None, per_pane: 3 }, s("器の tmux サーバーに問い合わせが届かない（R）。fd の上限に届いたサーバーは生きたまま、すべての問い合わせをこう返す（tmux 3.6b）。上限に届いているなら、使っていないペインを閉じると戻る（器の 1 ペインで約 3 本）（#2367）")),
        (H::EncodingPinGaveUp { pane: 4, reasons: s("shell: E") }, s("ペイン 4 の文字コードを UTF-8 に固定できなかった（shell: E）。このペインで UTF-8 のバイト列を書く子（type・CRT の printf 等）の出力は化ける。そのペインで chcp 65001 を実行すると直る（#2092）")),
        (H::ModNoReport { count: 2, lines: s("a / b") }, s("claude が動いているのに mod の報告が無いペインが 2 個（a / b）。詳しくは tako mod")),
        (H::AppUnreachable(s("refused")), s("tako アプリへ届かない（refused）")),
        (H::ConnectionUnreachable(s("refused")), s("接続: 届かない（refused）")),
        (H::AppUnreachableRefusal, s("tako アプリへ届かない（上の ipc 節が受け口の実測）")),
        (H::Healthy(true), s("健全性: 問題なし")),
        (H::Healthy(false), s("健全性: 指摘あり")),
        (H::Versions { app: s("0.8.39"), cli: Some(s("0.8.39")) }, s("バージョン: app=0.8.39 cli=0.8.39")),
        (H::Versions { app: s("0.8.39"), cli: None }, s("バージョン: app=0.8.39 cli=不明")),
        (H::FdUsage { open: s("121"), soft: s("10240"), percent: s("1") }, s("fd: 121 / 10240 本（1%）")),
        (H::FdRaised { launch: s("256"), soft: s("10240") }, s("起動時 256 → 10240 に引き上げ（ペインのシェルには 256）")),
        (H::FdAlreadyEnough(s("10240")), s("起動時から 10240（引き上げは不要）")),
        (H::FdHardCapped(s("200")), s("hard が 200 で引き上げられない（起動時のまま）")),
        (H::FdFailed(Some(s("EPERM"))), s("引き上げに失敗（EPERM）")),
        (H::FdFailed(None), s("引き上げに失敗（理由不明）")),
        (H::FdLegacy, s("引き上げない（TAKO_2359_LEGACY）")),
        (H::ContainerNotRunning, s("器の tmux サーバー: 起きていない")),
        (H::ContainerUnreachable(Some(s("R"))), s("器の tmux サーバー: 問い合わせが届かない（R）")),
        (H::ContainerUnreachable(None), s("器の tmux サーバー: 問い合わせが届かない（理由不明）")),
        (H::ContainerUsage { open: s("90"), soft: s("10240"), percent: s("0") }, s("器の tmux サーバー: 90 / 10240 本（0%）")),
        (H::ContainerRaised(s("10240")), s("引き上げた値を受け継いだ（器のペインのシェルには 10240）")),
        (H::ContainerPredates(s("83")), s("引き上げより前に起きたので起動時のまま（約 83 ペインで詰まる。次にサーバーが起きたとき上がる）")),
        (H::ContainerLegacy, s("引き上げない（TAKO_2367_LEGACY）")),
        (H::ContainerLaunchValue, s("tako が引き上げていないので起動時のまま")),
        (H::IpcEndpoint(s("/tmp/x.sock")), s("  受け口: /tmp/x.sock")),
        (H::IpcErrorLine(s("E")), s("  理由: E")),
        (H::WatchCounts { secs: 2, checks: 10, rebinds: 1 }, s("  見張り: 2 秒ごと・確認 10 回・張り直し 1 回")),
        (H::WatchLastRebind { secs_ago: 5, reason: s("R") }, s("（最後: 5 秒前・R）")),
        (H::WatchRebindError(s("E")), s("  張り直せない理由: E")),
        (H::PipeDownLine { streak: 3, error: Some(s("E")), retry_ms: 500, max_secs: 30 }, s("  パイプの待ち受け: 作れていない（3 回続けて失敗・E）。500 ms 後に作り直す（最長 30 秒ごと）。この間は tako CLI / MCP の stdio が届かない（#2361）")),
        (H::PipeOk(30), s("  パイプの待ち受け: 正常（作れなければ最長 30 秒ごとに作り直す）")),
        (H::PipeOkWithOutages { outages: 2, failures: 5 }, s("  パイプの待ち受け: 正常・これまでに途切れ 2 回（作れなかった 5 回）")),
        (H::PipeLastRecovery { secs_ago: 7, failures: 3, error: s("E") }, s("（最後: 7 秒前に 3 回続けて作れなかった後に戻った・E）")),
        (H::FixedPathHeld(s("R")), s("  固定パス: 生きた受け口が居たので奪わずに一時パスで立てた（R）。同じデータディレクトリの別の tako が動いている = このウィンドウはセカンダリ（#2360）")),
        (H::FixedPathReclaimed(s("R")), s("  固定パス: 起動時に残骸を消して張り直した（R）（#2360）")),
        (H::GuiAliveUnreachable { pid: 9, why: s("W") }, s("  GUI: 動いている（pid 9）のに受け口が応答しない（W）")),
        (H::SocketRefused, s("ソケットファイルはあるが誰も受けていない")),
        (H::SocketMissing, s("ソケットファイルが無い")),
        (H::NotConnected, s("繋がらない")),
        (H::GuiNotRunning(9), s("  GUI: 動いていない（接続情報の pid 9 は居ない）")),
        (H::GuiReachable(9), s("  GUI: 動いている（pid 9）・受け口にも繋がる（届かない理由は「接続:」の行）")),
        (H::NextStep(s("N")), s("  次の一手: N")),
        (H::StartTako, s("tako を起動する")),
        (H::AliveUnreachableNext { windows: true, secs: 30 }, s("tako はパイプの待ち受けを作れなければ最長 30 秒ごとに作り直す。少し待って tako check-health をもう一度。戻らなければ tako を再起動する（#2361）")),
        (H::AliveUnreachableNext { windows: false, secs: 2 }, s("tako は受け口を 2 秒ごとに確かめて張り直す。少し待って tako check-health をもう一度。戻らなければ tako を再起動する（#2002）")),
        (H::SetupCheckTitle, s("tako セットアップ 環境チェック")),
        (H::NoteSeparator, s("・")),
        // #2912: 新しい文（#2365 より前の文は無いので今の日本語）。起動の行で渡す / 渡さない × 登録の 4 状態
        (H::McpAccount { account: s("univ"), launch: true, state: tako_control::agent_mcp::AccountMcpState::Registered }, s("Claude MCP（アカウント univ）: tako が起こす claude には起動の行で渡す（この設定 dir の登録もある）")),
        (H::McpAccount { account: s("univ"), launch: true, state: tako_control::agent_mcp::AccountMcpState::Missing }, s("Claude MCP（アカウント univ）: tako が起こす claude には起動の行で渡す（この設定 dir に登録は無いので、手で開いた claude には tako のツールが出ない）")),
        (H::McpAccount { account: s("univ"), launch: true, state: tako_control::agent_mcp::AccountMcpState::PathGone }, s("Claude MCP（アカウント univ）: tako が起こす claude には起動の行で渡すが、この設定 dir の登録はパスが消えている（手で開いた claude の tako が起きない）")),
        (H::McpAccount { account: s("univ"), launch: true, state: tako_control::agent_mcp::AccountMcpState::Unreadable }, s("Claude MCP（アカウント univ）: tako が起こす claude には起動の行で渡す（この設定 dir の .claude.json は読めない）")),
        (H::McpAccount { account: s("univ"), launch: false, state: tako_control::agent_mcp::AccountMcpState::Registered }, s("Claude MCP（アカウント univ）: この設定 dir に tako が登録済み")),
        (H::McpAccount { account: s("univ"), launch: false, state: tako_control::agent_mcp::AccountMcpState::Missing }, s("Claude MCP（アカウント univ）: この設定 dir に tako が未登録 = このアカウントで起こした claude から tako のツールが見えない")),
        (H::McpAccount { account: s("univ"), launch: false, state: tako_control::agent_mcp::AccountMcpState::PathGone }, s("Claude MCP（アカウント univ）: この設定 dir の登録はパスが消えている = このアカウントで起こした claude の tako が起きない")),
        (H::McpAccount { account: s("univ"), launch: false, state: tako_control::agent_mcp::AccountMcpState::Unreadable }, s("Claude MCP（アカウント univ）: この設定 dir の .claude.json を読めない（tako の登録を確かめられない）")),
        (H::McpAccountRegisterHint { config_dir: Some(s("~/.claude-b")) }, s("         この設定 dir へ登録するには: CLAUDE_CONFIG_DIR=~/.claude-b tako setup-mcp")),
        (H::McpAccountRegisterHint { config_dir: None }, s("         この設定 dir へ登録するには: env -u CLAUDE_CONFIG_DIR tako setup-mcp")),
    ]
}

/// `HealthText` の日英の対を書いた行
fn health_text_where(t: &HealthText, lang: Lang) -> String {
    where_written(
        HEALTH_TEXT_SRC,
        HEALTH_TEXT_PATH,
        "impl HealthText {",
        &format!("{t:?}"),
        lang,
    )
}

#[test]
fn check_healthの文は全バリアントが日英を持ち日本語は2365より前の固定文とバイト一致() {
    let table = health_text_table();
    let samples: Vec<HealthText> = table.iter().map(|(t, _)| t.clone()).collect();
    covers_every(
        &samples,
        health_text_index,
        HEALTH_TEXT_VARIANTS,
        "HealthText",
    );
    let mut failures = Vec::new();
    for (t, old) in &table {
        let (ja, en) = (t.text_in(Lang::Ja), t.text_in(Lang::En));
        if ja != *old {
            failures.push(format!(
                "{}: {t:?} の日本語が #2365 より前と違う\n  want: {old}\n  got:  {ja}",
                health_text_where(t, Lang::Ja)
            ));
        }
        if let Some(c) = has_japanese(&en) {
            failures.push(format!(
                "{}: {t:?} の英語に日本語（{c}）が混ざる: {en}",
                health_text_where(t, Lang::En)
            ));
        }
        if en.trim().is_empty() || ja == en {
            failures.push(format!(
                "{}: {t:?} の英語が空か日本語と同じ文（英語の書き忘れ）: {en}",
                health_text_where(t, Lang::En)
            ));
        }
        let shown = t.to_string();
        if shown != ja && shown != en {
            failures.push(format!(
                "{t:?}: 表示（to_string）が日英どちらの文とも違う: {shown}"
            ));
        }
    }
    report_all(failures);
}

/// 診断（`diagnostics.rs`）の本体のうち、日本語の口として残す関数（頭）。網羅 match の日英の表・
/// `tako setup` の本体が呼ぶ日本語の口（中で `Lang::Ja` を渡すだけ）・他所が組んだ行のラベルを
/// 日英のどちらでも読む `status_from_line`
const DIAG_JA_KEPT: &[&str] = &[
    "fn status_from_line(",
    "    pub fn label(self) -> &'static str {",
    "    pub fn label_in(self, lang: Lang) -> &'static str {",
    "    pub fn to_json(&self) -> Value {",
    "pub fn config_share_lines(",
];

/// check-health を組む dispatch の関数（頭）
const DISPATCH_HEALTH_SCOPES: &[&str] = &[
    "fn collect_check_health_ctx(",
    "fn finish_check_health(",
    "fn ipc_describe(",
    "fn ipc_fixed_path_describe(",
    "fn ipc_watch_describe(",
    "fn ipc_pipe_issue(",
    "fn ipc_watch_issue(",
    "fn fd_limit_describe(",
    "fn fd_limit_issues(",
    "fn fd_limit_container_issues(",
    "fn terminal_queries_section(",
    "fn encoding_pin_issues(",
    "fn ipc_health_issue(",
];

/// 診断・check-health の組み立てで呼んではいけない日本語の口（`_in(lang)` の無い旧い口と `Lang::Ja` の固定）
const HEALTH_JA_CALLS: &[&str] = &[
    "Lang::Ja",
    ".step_description()",
    "Remaining::new(",
    ".title()",
    "::render(",
    ".noting_state(",
    ".unrunnable_text()",
    ".unconfirmed_text()",
    "UNRUNNABLE_HINT",
    "degraded_warning(",
    "check_line()",
    "tako_cli_path_check_line()",
    "tako_cli_path_json()",
    "config_share_lines(",
    "health_issue()",
    "claude_mod::health_issues)",
    "claude_mod::health_issues(",
    "occupant.reason()",
    "c.reason()",
    ".reason.reason()",
];

/// 走査範囲の中で、日本語の文字リテラル（`'・'` の形）を書いた行（コメントは外す）。
/// 文字列リテラルを読む [`line_literals`] は `'` を見ないので、ここで拾う
fn japanese_char_literals(lines: &[(usize, &str)]) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    for (line, raw) in lines {
        let chars: Vec<char> = strip_line_comment(raw).chars().collect();
        let hit = chars
            .windows(3)
            .any(|w| w[0] == '\'' && w[2] == '\'' && has_japanese(&w[1].to_string()).is_some());
        if hit {
            out.push((*line, raw.trim().to_string()));
        }
    }
    out
}

/// 走査範囲の中で、日本語の口の呼び出しを書いた行（コメントは外す）
fn health_ja_calls(lines: &[(usize, &str)]) -> Vec<(usize, &'static str, String)> {
    let mut out = Vec::new();
    for (line, raw) in lines {
        let code = strip_line_comment(raw);
        if code.trim_start().starts_with("//") {
            continue;
        }
        if let Some(call) = HEALTH_JA_CALLS.iter().find(|c| code.contains(**c)) {
            out.push((*line, *call, raw.trim().to_string()));
        }
    }
    out
}

/// 診断の本体（単体テストの mod の前まで）から、日本語の口として残す関数の行を除いたもの
fn diagnostics_scope_lines() -> Vec<(usize, &'static str)> {
    let all = front_scope_lines(DIAGNOSTICS_SRC, None).expect("diagnostics.rs の本体を引ける");
    let kept: Vec<(usize, usize)> = DIAG_JA_KEPT
        .iter()
        .map(|head| {
            let lines = item_lines(DIAGNOSTICS_SRC, head).unwrap_or_else(|| {
                panic!(
                    "{DIAGNOSTICS_PATH}: DIAG_JA_KEPT の `{head}` が見つからない（改名なら直す）"
                )
            });
            (lines[0].0, lines[lines.len() - 1].0)
        })
        .collect();
    all.into_iter()
        .filter(|(line, _)| !kept.iter().any(|(a, b)| (*a..=*b).contains(line)))
        .collect()
}

/// 診断に載る内部の印（日本語のまま残す）
const HEALTH_INTERNAL: [&str; 4] = [
    "unreachable!(",
    ".expect(",
    "debug_assert!(",
    "persist_log(",
];

/// 走査範囲の中の日本語（文字列リテラル + 文字リテラル。内部の印とコメントは外す）
fn health_japanese(lines: &[(usize, &str)]) -> Vec<(usize, String)> {
    let mut out = japanese_outside(lines, &HEALTH_INTERNAL);
    out.extend(japanese_char_literals(lines));
    out.sort();
    out.dedup_by_key(|(line, _)| *line);
    out
}

#[test]
fn check_healthと診断の組み立てに日本語の固定文と日本語の口が無い() {
    let mut failures = Vec::new();
    let diag = diagnostics_scope_lines();
    for (line, text) in health_japanese(&diag) {
        failures.push(format!(
            "{DIAGNOSTICS_PATH}:{line}: 診断（check-health と `tako setup --check` の行）に日本語の固定文がある = \
             英語表示にもそのまま出る（tako_control::HealthText へバリアントを足す）: {text}"
        ));
    }
    for (line, call, text) in health_ja_calls(&diag) {
        failures.push(format!(
            "{DIAGNOSTICS_PATH}:{line}: 診断が日本語の口（`{call}`）を呼ぶ = 英語表示でもその文だけ日本語で出る \
             （`_in(lang)` の口へ表示言語を渡す）: {text}"
        ));
    }
    for head in DISPATCH_HEALTH_SCOPES {
        let Some(lines) = front_scope_lines(DISPATCH_SRC, Some(head)) else {
            failures.push(format!(
                "{DISPATCH_PATH}: 走査の範囲 `{head}` が見つからない（関数の改名で番犬が空振りする。\
                 DISPATCH_HEALTH_SCOPES を直す）"
            ));
            continue;
        };
        for (line, text) in health_japanese(&lines) {
            failures.push(format!(
                "{DISPATCH_PATH}:{line}: check-health を組む関数（`{head}`）に日本語の固定文がある = \
                 英語表示にもそのまま出る（tako_control::HealthText へバリアントを足す）: {text}"
            ));
        }
        for (line, call, text) in health_ja_calls(&lines) {
            failures.push(format!(
                "{DISPATCH_PATH}:{line}: check-health を組む関数（`{head}`）が日本語の口（`{call}`）を呼ぶ: {text}"
            ));
        }
    }
    // CLI の表示（日本語の固定文は `CLI_NOTE_SCOPES` の番犬が見る）は `Lang::Ja` で固定しない
    for head in [
        "fn check_health_cli(",
        "fn print_check_health(",
        "fn print_check_health_mod(",
        "fn fd_limit_line(",
        "fn fd_container_line(",
        "fn print_ipc_section(",
        "fn ipc_recovery_lines(",
        "fn pipe_line(",
        "fn local_gui_report(",
        "fn alive_unreachable_next(",
    ] {
        let lines = front_scope_lines(CLI_MAIN_SRC, Some(head))
            .unwrap_or_else(|| panic!("{CLI_MAIN_PATH}: `{head}` が見つからない"));
        for (line, text) in japanese_char_literals(&lines) {
            failures.push(format!(
                "{CLI_MAIN_PATH}:{line}: check-health の表示（`{head}`）に日本語の文字リテラルがある = 英語表示にもそのまま出る: {text}"
            ));
        }
        for (line, call, text) in health_ja_calls(&lines) {
            failures.push(format!(
                "{CLI_MAIN_PATH}:{line}: check-health の表示（`{head}`）が日本語の口（`{call}`）を呼ぶ: {text}"
            ));
        }
    }
    // `tako setup --check`（見出し・末尾の残り作業）
    match front_scope_lines(SETUP_CLI_SRC, Some("pub fn run_check(")) {
        Some(lines) => {
            for (line, text) in health_japanese(&lines) {
                failures.push(format!(
                    "{SETUP_CLI_PATH}:{line}: `tako setup --check` に日本語の固定文がある = 英語表示にもそのまま出る \
                     （tako_control::HealthText へ）: {text}"
                ));
            }
            for (line, call, text) in health_ja_calls(&lines) {
                failures.push(format!(
                    "{SETUP_CLI_PATH}:{line}: `tako setup --check` が日本語の口（`{call}`）を呼ぶ: {text}"
                ));
            }
            if !lines.iter().any(|(_, l)| l.contains("init_local_lang()")) {
                failures.push(format!(
                    "{SETUP_CLI_PATH}: `run_check` が診断を組む前に表示言語を決めていない（init_local_lang）= \
                     英語の設定でも既定の言語で出る"
                ));
            }
        }
        None => failures.push(format!(
            "{SETUP_CLI_PATH}: `pub fn run_check(` が見つからない（改名なら直す）"
        )),
    }
    // GUI へ届かないときの CLI の手元の診断も、組む前に表示言語を決める
    let local = front_scope_lines(CLI_MAIN_SRC, Some("fn check_health_cli(")).unwrap_or_default();
    let init_at = local
        .iter()
        .find(|(_, l)| l.contains("init_local_lang()"))
        .map(|(n, _)| *n);
    let collect_at = local
        .iter()
        .find(|(_, l)| l.contains("diagnostics::collect()"))
        .map(|(n, _)| *n);
    if !matches!((init_at, collect_at), (Some(i), Some(c)) if i < c) {
        failures.push(format!(
            "{CLI_MAIN_PATH}: `check_health_cli` が手元の診断（diagnostics::collect）を組む前に表示言語を決めていない \
             （init_local_lang = {init_at:?} / collect = {collect_at:?}）"
        ));
    }
    report_all(failures);
}

/// 番犬自身の検査: 日本語の固定文と日本語の口を名指し、コメント・内部の印・`_in` の口は見逃す
#[test]
fn check_healthの番犬の境界() {
    let src = [
        (1, "    let a = HealthText::IpcUp.text_in(lang);"),
        (2, "    let b = \"IPC の受け口: 立っています\";"),
        (3, "    // コメントの「日本語」と Lang::Ja は見ない"),
        (
            4,
            "    let c = slot.take().expect(\"背景の問い合わせが答えを置いている\");",
        ),
        (5, "    let d = state.step_description();"),
        (6, "    let e = state.step_description_in(lang);"),
        (7, "    let f = Remaining::new(kind);"),
        (8, "    let g = Remaining::new_in(kind, lang);"),
        (9, "    let h = x.text_in(Lang::Ja);"),
        (
            10,
            "    let i = crate::remote_serve::degraded_warning_in(&fields, lang);",
        ),
        (11, "        line.push('・');"),
        (12, "        let sep = '/'; // '・' はコメント"),
    ];
    let ja: Vec<usize> = japanese_outside(&src, &HEALTH_INTERNAL)
        .into_iter()
        .map(|(l, _)| l)
        .collect();
    assert_eq!(ja, vec![2], "日本語の固定文だけを名指す");
    let chars: Vec<usize> = japanese_char_literals(&src)
        .into_iter()
        .map(|(l, _)| l)
        .collect();
    assert_eq!(
        chars,
        vec![11],
        "日本語の文字リテラルだけを名指し、コメントの中は見逃す"
    );
    let calls: Vec<usize> = health_ja_calls(&src)
        .into_iter()
        .map(|(l, _, _)| l)
        .collect();
    assert_eq!(
        calls,
        vec![5, 7, 9],
        "日本語の口だけを名指し、`_in` の口は見逃す"
    );
}

/// 共有する文の 1 件の検査（日本語は従来の口と同じ・英語に日本語が混ざらない・英語の書き忘れが無い）
fn check_shared(failures: &mut Vec<String>, what: &str, ja_old: &str, ja: &str, en: &str) {
    if ja != ja_old {
        failures.push(format!(
            "{what}: 日本語が従来の口と違う\n  want: {ja_old}\n  got:  {ja}"
        ));
    }
    if let Some(c) = has_japanese(en) {
        failures.push(format!("{what}: 英語に日本語（{c}）が混ざる: {en}"));
    }
    if en.trim().is_empty() != ja.trim().is_empty() || (ja == en && has_japanese(ja).is_some()) {
        failures.push(format!("{what}: 英語が空か日本語と同じ文: {en}"));
    }
}

/// 診断と共有する他モジュールの文（`_in(lang)`）: 英語に日本語が混ざらず、日本語は従来の口と同じ
#[test]
fn 診断と共有する他モジュールの文は表示言語で組む() {
    use tako_control::setup_bootstrap::{self, Step};
    use tako_control::setup_remaining::{self, Remaining, RemainingKind};
    use tako_core::ipc_socket::{ListenerCheck, Occupant};
    use tako_core::platform::agent_install::AgentKind;
    let mut f = Vec::new();
    for agent in AgentKind::ALL {
        for step in [Step::Install, Step::Path, Step::Auth, Step::Ready] {
            check_shared(
                &mut f,
                &format!("Step::{step:?}.describe_for_in({agent:?})"),
                &step.describe_for(agent),
                &step.describe_for_in(agent, Lang::Ja),
                &step.describe_for_in(agent, Lang::En),
            );
        }
        check_shared(
            &mut f,
            &format!("account_label_in({agent:?})"),
            setup_bootstrap::account_label(agent),
            setup_bootstrap::account_label_in(agent, Lang::Ja),
            setup_bootstrap::account_label_in(agent, Lang::En),
        );
    }
    let kinds = [
        RemainingKind::AgentInstall(AgentKind::Claude),
        RemainingKind::AgentPath(AgentKind::Codex),
        RemainingKind::AgentPathByHand(AgentKind::Agy),
        RemainingKind::AgentLogin(AgentKind::Claude),
        RemainingKind::AgentMissing,
        RemainingKind::AgentStatusUnknown,
        RemainingKind::Mcp {
            agent: "claude".into(),
        },
        RemainingKind::Dep { bin: "tmux".into() },
        RemainingKind::ShellIntegration,
    ];
    for kind in &kinds {
        check_shared(
            &mut f,
            &format!("{kind:?}.title_in"),
            &kind.title(),
            &kind.title_in(Lang::Ja),
            &kind.title_in(Lang::En),
        );
        check_shared(
            &mut f,
            &format!("{kind:?}.default_detail_in"),
            &kind.default_detail().join("\n"),
            &kind.default_detail_in(Lang::Ja).join("\n"),
            &kind.default_detail_in(Lang::En).join("\n"),
        );
    }
    let items: Vec<Remaining> = kinds.iter().cloned().map(Remaining::new).collect();
    let items_en: Vec<Remaining> = kinds
        .iter()
        .cloned()
        .map(|k| Remaining::new_in(k, Lang::En))
        .collect();
    check_shared(
        &mut f,
        "setup_remaining::render_in",
        &setup_remaining::render(&items).join("\n"),
        &setup_remaining::render_in(&items, Lang::Ja).join("\n"),
        &setup_remaining::render_in(&items_en, Lang::En).join("\n"),
    );
    check_shared(
        &mut f,
        "tailscale::unrunnable_hint_in",
        tako_control::tailscale::UNRUNNABLE_HINT,
        tako_control::tailscale::unrunnable_hint_in(Lang::Ja),
        tako_control::tailscale::unrunnable_hint_in(Lang::En),
    );
    check_shared(
        &mut f,
        "setup_deps::unrunnable_line_in",
        &tako_control::setup_deps::unrunnable_line("tailscale", "/opt/x"),
        &tako_control::setup_deps::unrunnable_line_in("tailscale", "/opt/x", Lang::Ja),
        &tako_control::setup_deps::unrunnable_line_in("tailscale", "/opt/x", Lang::En),
    );
    for platform in [
        tako_core::platform::support::Platform::MacOs,
        tako_core::platform::support::Platform::Windows,
    ] {
        for dep in tako_control::setup_deps::deps(platform) {
            for (what, note) in [("purpose", dep.purpose), ("hint", dep.hint)] {
                check_shared(
                    &mut f,
                    &format!("{platform:?} の {} の {what}", dep.bin),
                    note.ja(),
                    note.text_in(Lang::Ja),
                    note.text_in(Lang::En),
                );
            }
        }
    }
    let degraded = serde_json::json!({ "degraded": { "reason": "R", "next_step": "N" } });
    check_shared(
        &mut f,
        "remote_serve::degraded_warning_in",
        &tako_control::remote_serve::degraded_warning(&degraded).unwrap_or_default(),
        &tako_control::remote_serve::degraded_warning_in(&degraded, Lang::Ja).unwrap_or_default(),
        &tako_control::remote_serve::degraded_warning_in(&degraded, Lang::En).unwrap_or_default(),
    );
    for (injected, by_hand) in [
        (Some(std::path::Path::new("/opt/tako/bin")), None),
        (
            Some(std::path::Path::new("/opt/tako/bin")),
            Some("/opt/x".to_string()),
        ),
        (None, None),
        (None, Some("/opt/x".to_string())),
    ] {
        let (level_ja, ja) =
            setup_bootstrap::tako_cli_in_path_issue(injected, by_hand.clone(), Lang::Ja);
        let (level_en, en) =
            setup_bootstrap::tako_cli_in_path_issue(injected, by_hand.clone(), Lang::En);
        if level_ja != level_en {
            f.push(format!(
                "tako_cli_in_path_issue: level が言語で変わる（{level_ja} / {level_en}）"
            ));
        }
        check_shared(
            &mut f,
            &format!("tako_cli_in_path_issue({injected:?}, {by_hand:?})"),
            &ja,
            &ja,
            &en,
        );
    }
    for by_hand in [false, true] {
        let ja = setup_bootstrap::tako_cli_link_issue("/opt/x", by_hand, Lang::Ja);
        check_shared(
            &mut f,
            &format!("tako_cli_link_issue({by_hand})"),
            &ja,
            &ja,
            &setup_bootstrap::tako_cli_link_issue("/opt/x", by_hand, Lang::En),
        );
    }
    for c in [
        ListenerCheck::Ours,
        ListenerCheck::Missing,
        ListenerCheck::ReplacedDead,
        ListenerCheck::ForeignLive,
        ListenerCheck::NotSocket,
    ] {
        check_shared(
            &mut f,
            &format!("ListenerCheck::{c:?}.reason_in"),
            c.reason(),
            c.reason_in(Lang::Ja),
            c.reason_in(Lang::En),
        );
    }
    for o in [
        Occupant::Vacant,
        Occupant::Live,
        Occupant::Busy { pid: 42 },
        Occupant::Dead,
    ] {
        check_shared(
            &mut f,
            &format!("Occupant::{o:?}.reason_in"),
            &o.reason(),
            &o.reason_in(Lang::Ja),
            &o.reason_in(Lang::En),
        );
    }
    let na = tako_core::platform::fd_limit::NOT_APPLICABLE_REASON;
    check_shared(
        &mut f,
        "fd_limit::NOT_APPLICABLE_REASON",
        na.ja(),
        na.text_in(Lang::Ja),
        na.text_in(Lang::En),
    );
    report_all(f);
}

// ---- 事前信頼を書き込めなかった理由（`orchestrator::agent::TrustWriteError`。#2365 の続き） ----
//
// spawn の応答の `warnings[]`（`kind: trust_write_failed`）の `message` は前から表示言語だったが、`detail`
// は `ensure_trusted_in`（claude / codex / agy の書き手）が組んだ日本語の `String` のままだった。
// (1) 全バリアントの日英と旧文のバイト一致、(2) 書き手と応答を組む口の本体に日本語の固定文を
// 書き足していないこと（stderr の診断 `eprintln!` は日本語のまま = 外す）を `file:line` で名指す

use tako_control::orchestrator::agent::TrustWriteError;

const CLAUDE_TUI_SRC: &str = include_str!("../src/claude_tui.rs");
const CLAUDE_TUI_PATH: &str = "crates/tako-control/src/claude_tui.rs";

/// `TrustWriteError` の通し番号（網羅 match = バリアントを足すとここがコンパイルで落ちる）
fn trust_write_index(e: &TrustWriteError) -> usize {
    match e {
        TrustWriteError::ClaudeConfigPathUnknown => 0,
        TrustWriteError::HomeUnresolved => 1,
        TrustWriteError::Read { .. } => 2,
        TrustWriteError::Parse { .. } => 3,
        TrustWriteError::TopLevelNotObject { .. } => 4,
        TrustWriteError::FieldNotObject { .. } => 5,
        TrustWriteError::FieldNotArray { .. } => 6,
        TrustWriteError::DirCreate(_) => 7,
        TrustWriteError::DirCreateAt { .. } => 8,
        TrustWriteError::Serialize(_) => 9,
        TrustWriteError::Write { .. } => 10,
        TrustWriteError::Replace { .. } => 11,
        TrustWriteError::Contended { .. } => 12,
    }
}
const TRUST_WRITE_VARIANTS: usize = 13;

/// 見本と #2365 より前の固定文（`claude_tui` / `orchestrator::agent` の書き手が `format!` で組んでいた文）
fn trust_write_table() -> Vec<(TrustWriteError, &'static str)> {
    let denied = || "Permission denied (os error 13)".to_string();
    vec![
        (
            TrustWriteError::ClaudeConfigPathUnknown,
            "claude の設定ファイル（.claude.json）の場所を特定できない",
        ),
        (
            TrustWriteError::HomeUnresolved,
            "ホームディレクトリを特定できない",
        ),
        (
            TrustWriteError::Read {
                path: "/tmp/tako-x/.codex/config.toml".into(),
                error: denied(),
            },
            "/tmp/tako-x/.codex/config.toml を読めない: Permission denied (os error 13)",
        ),
        (
            TrustWriteError::Parse {
                path: "/tmp/tako-x/.claude.json".into(),
                reason: JsonReason::Located {
                    kind: JsonProblem::Syntax,
                    line: 1,
                    column: 2,
                },
            },
            "/tmp/tako-x/.claude.json を解釈できない: JSON の構文が壊れている（1 行 2 列）",
        ),
        (
            TrustWriteError::TopLevelNotObject {
                path: "/tmp/tako-x/.claude.json".into(),
            },
            "/tmp/tako-x/.claude.json のトップレベルがオブジェクトでない",
        ),
        (
            TrustWriteError::FieldNotObject {
                path: "/tmp/tako-x/.claude.json".into(),
                field: "projects".into(),
            },
            "/tmp/tako-x/.claude.json の projects がオブジェクトでない",
        ),
        (
            TrustWriteError::FieldNotObject {
                path: "/tmp/tako-x/.claude.json".into(),
                field: "projects./work/proj".into(),
            },
            "/tmp/tako-x/.claude.json の projects./work/proj がオブジェクトでない",
        ),
        (
            TrustWriteError::FieldNotArray {
                path: "/tmp/tako-x/settings.json".into(),
                field: "trustedWorkspaces".into(),
            },
            "/tmp/tako-x/settings.json の trustedWorkspaces が配列でない",
        ),
        (
            TrustWriteError::DirCreate(denied()),
            "ディレクトリの作成に失敗: Permission denied (os error 13)",
        ),
        (
            TrustWriteError::DirCreateAt {
                dir: "/tmp/tako-x/cfg".into(),
                error: denied(),
            },
            "/tmp/tako-x/cfg のディレクトリを作れない: Permission denied (os error 13)",
        ),
        (
            TrustWriteError::Serialize("key must be a string".into()),
            "設定を直列化できない: key must be a string",
        ),
        (
            TrustWriteError::Write {
                path: "/tmp/tako-x/.claude.json.tako-tmp".into(),
                error: denied(),
            },
            "/tmp/tako-x/.claude.json.tako-tmp を書けない: Permission denied (os error 13)",
        ),
        (
            TrustWriteError::Replace {
                path: "/tmp/tako-x/.claude.json".into(),
                error: denied(),
            },
            "/tmp/tako-x/.claude.json を置換できない: Permission denied (os error 13)",
        ),
        // #3045 で足した理由（#2365 より後なので旧文は無い = 今の日本語を固定する）
        (
            TrustWriteError::Contended {
                path: "/tmp/tako-x/.claude.json".into(),
                attempts: 5,
            },
            "/tmp/tako-x/.claude.json は書き換える間に他の書き手が書き換え続けたので書かなかった（5 回試した）",
        ),
    ]
}

#[test]
fn 事前信頼の理由は全バリアントが日英を持ち日本語は2365より前の固定文とバイト一致() {
    let table = trust_write_table();
    let samples: Vec<TrustWriteError> = table.iter().map(|(e, _)| e.clone()).collect();
    covers_every(
        &samples,
        trust_write_index,
        TRUST_WRITE_VARIANTS,
        "TrustWriteError",
    );
    let mut failures = Vec::new();
    for (e, old) in &table {
        let (ja, en) = (e.text_in(Lang::Ja), e.text_in(Lang::En));
        let debug = format!("{e:?}");
        let at = |lang| {
            where_written(
                ORCH_AGENT_SRC,
                ORCH_AGENT_PATH,
                "impl TrustWriteError {",
                &debug,
                lang,
            )
        };
        if ja != *old {
            failures.push(format!(
                "{e:?}: 日本語が #2365 より前と違う（{}）\n  want: {old}\n  got:  {ja}",
                at(Lang::Ja)
            ));
        }
        if let Some(c) = has_japanese(&en) {
            failures.push(format!(
                "{e:?}: 英語に日本語（{c}）が混ざる（{}）: {en}",
                at(Lang::En)
            ));
        }
        if ja == en {
            failures.push(format!("{e:?}: 英語が日本語と同じ文（{}）", at(Lang::En)));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// 事前信頼の理由を組む口（path, ソース, 頭）。中身を全部 `TrustWriteError` へ移したもの
const TRUST_WRITE_SCOPES: &[(&str, &str, &str)] = &[
    (ORCH_AGENT_PATH, ORCH_AGENT_SRC, "fn ensure_codex_trusted("),
    (
        ORCH_AGENT_PATH,
        ORCH_AGENT_SRC,
        "fn ensure_codex_trusted_at(",
    ),
    (ORCH_AGENT_PATH, ORCH_AGENT_SRC, "fn ensure_agy_trusted("),
    (ORCH_AGENT_PATH, ORCH_AGENT_SRC, "fn ensure_agy_trusted_at("),
    (CLAUDE_TUI_PATH, CLAUDE_TUI_SRC, "pub fn ensure_trusted_in("),
    (CLAUDE_TUI_PATH, CLAUDE_TUI_SRC, "fn ensure_trusted_at("),
    (CLAUDE_TUI_PATH, CLAUDE_TUI_SRC, "fn write_claude_json("),
    // spawn の応答の `detail` を組む口（stderr の診断 `eprintln!` は日本語のまま = 走査で外す）
    (DISPATCH_PATH, DISPATCH_SRC, "fn launch_warning("),
];

#[test]
fn 事前信頼の理由を組む口に日本語の固定文が無い() {
    let mut failures = Vec::new();
    for (path, src, head) in TRUST_WRITE_SCOPES {
        let Some(lines) = item_lines(src, head) else {
            failures.push(format!(
                "{path}: 走査の範囲 `{head}` が見つからない（改名で番犬が空振りする。TRUST_WRITE_SCOPES を直す）"
            ));
            continue;
        };
        for (line, text) in japanese_outside(&lines, &DISPATCH_NOTE_INTERNAL) {
            failures.push(format!(
                "{path}:{line}: 事前信頼の理由を TrustWriteError へ移した口（`{head}`）に日本語の固定文がある = \
                 英語表示の spawn の応答の detail にもそのまま出る（TrustWriteError へバリアントを足す）: {text}"
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// 番犬自身の検査（本物のソースへ注入）: 事前信頼の書き手と応答を組む口へ日本語の固定文を戻すと、
/// その行を `file:line` で名指す（注入しない元のソースは上の走査が 0 件で通る）
#[test]
fn 事前信頼の理由の口へ日本語の固定文を戻すと名指す() {
    // (path, ソース, 範囲の頭, 注入元, 注入後)
    let injections: [(&str, &str, &str, &str, &str); 3] = [
        (
            ORCH_AGENT_PATH,
            ORCH_AGENT_SRC,
            "fn ensure_codex_trusted_at(",
            ".map_err(|e| TrustWriteError::DirCreate(e.to_string()))?;",
            ".map_err(|e| format!(\"ディレクトリの作成に失敗: {e}\"))?;",
        ),
        (
            CLAUDE_TUI_PATH,
            CLAUDE_TUI_SRC,
            "fn write_claude_json(",
            ".map_err(|e| TrustWriteError::Serialize(e.to_string()))?;",
            ".map_err(|e| format!(\"設定を直列化できない: {e}\"))?;",
        ),
        (
            DISPATCH_PATH,
            DISPATCH_SRC,
            "fn launch_warning(",
            "\"detail\": detail.to_string(),",
            "\"detail\": format!(\"{}（詳細）\", detail),",
        ),
    ];
    for (path, src, head, from, to) in injections {
        let start = src
            .find(head)
            .unwrap_or_else(|| panic!("{path}: 範囲の頭が無い: {head}"));
        let at = start
            + src[start..]
                .find(from)
                .unwrap_or_else(|| panic!("{path}: 範囲の中に注入元が無い: {from}"));
        let injected = format!("{}{to}{}", &src[..at], &src[at + from.len()..]);
        let want = injected[..at].lines().count().max(1);
        let lines = item_lines(&injected, head).expect("範囲");
        let found = japanese_outside(&lines, &DISPATCH_NOTE_INTERNAL);
        assert_eq!(
            found.iter().map(|(l, _)| *l).collect::<Vec<_>>(),
            vec![want],
            "{path}: 注入（{to}）を {path}:{want} として 1 件だけ名指すはず: {found:?}"
        );
    }
}

// ---- #2365 の続き: 移行の記録の理由（`tako migrate status` / MCP `tako_migrate` の `reason`） ----
//
// `FileOutcome::{Unreadable, Refused, Failed}` の理由は日英の対（`tako_core::migration::OutcomeReason`）で、
// 組む側は型の `text_in` で日英の両方を持たせる。ここでは (1) 組む型（tako-core の `PlanError` /
// `MigrateTextError` / `FileFailure`・tako-control の `MigrateReason` / `setup::SetupRelocateError`）の
// 全バリアントの日英と、#2365 より前の固定文とのバイト一致（腕の行を名指す）、(2) 組む口に日本語の
// 固定文が無いこと、(3) 応答の JSON の `reason` が表示言語の文（`.text()`）で、persist.log だけが
// 日本語（`.ja()`）であることを見る

use tako_control::migrations::MigrateReason;
use tako_control::setup::SetupRelocateError;
use tako_core::migration::{FileFailure, MigrateTextError, OutcomeReason, PlanError};

// `MIGRATIONS_SRC` / `SETUP_SRC` は上の節（#2365 の setup 系・移行の断り）と共有する
const CORE_MIGRATION_SRC: &str = include_str!("../../tako-core/src/migration.rs");
const CORE_MIGRATION_PATH: &str = "crates/tako-core/src/migration.rs";

fn plan_error_index(e: &PlanError) -> usize {
    match e {
        PlanError::FromFuture { .. } => 0,
        PlanError::MissingStep { .. } => 1,
        PlanError::NotAdvancing { .. } => 2,
        PlanError::Overshoot { .. } => 3,
        PlanError::Cycle => 4,
    }
}
const PLAN_ERRORS: usize = 5;

fn file_failure_index(e: &FileFailure) -> usize {
    match e {
        FileFailure::Read(_) => 0,
        FileFailure::BackupFailed { .. } => 1,
        FileFailure::WriteFailed { .. } => 2,
    }
}
const FILE_FAILURES: usize = 3;

fn migrate_reason_index(r: &MigrateReason) -> usize {
    match r {
        MigrateReason::ProfileUnreadable(_) => 0,
        MigrateReason::ProjectsUnreadable(_) => 1,
        MigrateReason::YamlRebuild(_) => 2,
        MigrateReason::MarkerMoveTouchesOtherLines => 3,
        MigrateReason::ProfileBaseUnreadable(_) => 4,
    }
}
const MIGRATE_REASONS: usize = 5;

fn setup_relocate_index(e: &SetupRelocateError) -> usize {
    match e {
        SetupRelocateError::Archive { .. } => 0,
        SetupRelocateError::ReadDir { .. } => 1,
        SetupRelocateError::Walk { .. } => 2,
        SetupRelocateError::FileType { .. } => 3,
        SetupRelocateError::CreateDir { .. } => 4,
        SetupRelocateError::Copy { .. } => 5,
    }
}
const SETUP_RELOCATE_ERRORS: usize = 6;

/// 見本の YAML の読めない理由（中身は #2230 の「種類と位置」。#2365 より前から日英の対）
fn sample_yaml_reason() -> YamlReason {
    YamlReason::Located {
        kind: YamlProblem::Syntax,
        at: Some((3, 5)),
    }
}

/// 見本と #2365 より前の固定文（`migration.rs` の `PlanError::message` が組んでいた文を見本の値で展開）
fn plan_error_table() -> Vec<(PlanError, &'static str)> {
    vec![
        (
            PlanError::FromFuture {
                current: 9,
                target: 3,
            },
            "ファイルの形式（v9）が この tako が知る形式（v3）より新しい。tako を更新してください",
        ),
        (
            PlanError::MissingStep { from: 1, target: 3 },
            "v1 から v3 へ進む移行手順が登録されていない",
        ),
        (
            PlanError::NotAdvancing { from: 2, to: 2 },
            "移行手順の版数が進んでいない（v2 -> v2）",
        ),
        (
            PlanError::Overshoot {
                reached: 4,
                target: 3,
            },
            "移行手順が v4 で止まり目標 v3 に届かない",
        ),
        (PlanError::Cycle, "移行手順が循環している"),
    ]
}

/// `migrate_file_outcome` / `write_with_backup` が `format!` で組んでいた文（見本の値で展開）
fn file_failure_table() -> Vec<(FileFailure, &'static str)> {
    vec![
        (
            FileFailure::Read(OutcomeReason::verbatim("Permission denied (os error 13)")),
            "読み取りに失敗: Permission denied (os error 13)",
        ),
        (
            FileFailure::BackupFailed {
                backup: "/tmp/a.json.pre-v1.bak".into(),
                cause: OutcomeReason::verbatim("Read-only file system (os error 30)"),
            },
            "退避に失敗したので移行しない (/tmp/a.json.pre-v1.bak): Read-only file system (os error 30)",
        ),
        (
            FileFailure::WriteFailed {
                backup: "/tmp/a.json.pre-v1.bak".into(),
                cause: OutcomeReason::verbatim("No space left on device (os error 28)"),
            },
            "書き込みに失敗: No space left on device (os error 28)（旧内容は /tmp/a.json.pre-v1.bak に残る）",
        ),
    ]
}

/// `migrations.rs` の手順・#1981・#1825 が組んでいた文（見本の値で展開。中身の `YamlReason` /
/// `ConfigError` は #2365 より前から日英の対なので、日本語の中身はその `text_in(Lang::Ja)`）
fn migrate_reason_table() -> Vec<(MigrateReason, String)> {
    let yaml = sample_yaml_reason().text_in(Lang::Ja);
    let why = ConfigError::Read {
        file: ConfigFile::Projects,
        error: "Permission denied (os error 13)".into(),
    };
    vec![
        (
            MigrateReason::ProfileUnreadable(sample_yaml_reason()),
            format!("プロファイルとして読めない: {yaml}"),
        ),
        (
            MigrateReason::ProjectsUnreadable(sample_yaml_reason()),
            format!("projects.yaml として読めない: {yaml}"),
        ),
        (
            MigrateReason::YamlRebuild("unexpected end of input".into()),
            "YAML の再構成に失敗: unexpected end of input".into(),
        ),
        (
            MigrateReason::MarkerMoveTouchesOtherLines,
            "区切りの行以外が変わる書き換えになったので書かない（#1981）".into(),
        ),
        (
            MigrateReason::ProfileBaseUnreadable(why.clone()),
            format!(
                "{}。default を継承できないので作らない",
                why.text_in(Lang::Ja)
            ),
        ),
    ]
}

/// `setup::relocate_setup_dir` / `walk` が `format!` で組んでいた文（見本の値で展開）
fn setup_relocate_table() -> Vec<(SetupRelocateError, &'static str)> {
    let e = || "Permission denied (os error 13)".to_string();
    vec![
        (
            SetupRelocateError::Archive {
                from: "/h/.tako-setup".into(),
                to: "/h/.tako-setup.pre-v1.bak".into(),
                error: e(),
            },
            "旧 setup ディレクトリの退避に失敗（/h/.tako-setup -> /h/.tako-setup.pre-v1.bak）: Permission denied (os error 13)",
        ),
        (
            SetupRelocateError::ReadDir {
                path: "/h/s".into(),
                error: e(),
            },
            "/h/s を読めない: Permission denied (os error 13)",
        ),
        (
            SetupRelocateError::Walk {
                path: "/h/s".into(),
                error: e(),
            },
            "/h/s の走査に失敗: Permission denied (os error 13)",
        ),
        (
            SetupRelocateError::FileType {
                path: "/h/s/a".into(),
                error: e(),
            },
            "/h/s/a の種別を読めない: Permission denied (os error 13)",
        ),
        (
            SetupRelocateError::CreateDir {
                path: "/d/setup".into(),
                error: e(),
            },
            "/d/setup を作れない: Permission denied (os error 13)",
        ),
        (
            SetupRelocateError::Copy {
                from: "/h/s/a".into(),
                to: "/d/setup/a".into(),
                error: e(),
            },
            "/h/s/a を /d/setup/a へ写せない: Permission denied (os error 13)",
        ),
    ]
}

/// 日本語は旧文とバイト一致・英語は日本語を含まない・英語は日本語と違う・`OutcomeReason` の対が同じ文
fn check_outcome_texts(
    failures: &mut Vec<String>,
    at: impl Fn(Lang) -> String,
    debug: &str,
    ja: String,
    en: String,
    old: &str,
    pair: OutcomeReason,
) {
    if ja != old {
        failures.push(format!(
            "{}: {debug} の日本語が #2365 より前と違う\n  want: {old}\n  got:  {ja}",
            at(Lang::Ja)
        ));
    }
    if let Some(c) = has_japanese(&en) {
        failures.push(format!(
            "{}: {debug} の英語に日本語（{c}）が混ざる: {en}",
            at(Lang::En)
        ));
    }
    if en.trim().is_empty() || ja == en {
        failures.push(format!(
            "{}: {debug} の英語が空か日本語と同じ文（英語の書き忘れ）: {en}",
            at(Lang::En)
        ));
    }
    if pair.ja() != ja || pair.en() != en {
        failures.push(format!(
            "{debug}: 記録の理由（OutcomeReason）が型の文と違う: {pair:?}"
        ));
    }
}

#[test]
fn 移行の記録の理由は全バリアントが日英を持ち日本語は2365より前の固定文とバイト一致() {
    let mut failures = Vec::new();

    let plan = plan_error_table();
    let samples: Vec<PlanError> = plan.iter().map(|(e, _)| e.clone()).collect();
    covers_every(&samples, plan_error_index, PLAN_ERRORS, "PlanError");
    for (e, old) in &plan {
        let debug = format!("{e:?}");
        let at = |lang| {
            where_written(
                CORE_MIGRATION_SRC,
                CORE_MIGRATION_PATH,
                "impl PlanError {",
                &debug,
                lang,
            )
        };
        let reason = MigrateTextError::Plan(e.clone()).reason();
        check_outcome_texts(
            &mut failures,
            at,
            &debug,
            e.text_in(Lang::Ja),
            e.text_in(Lang::En),
            old,
            reason,
        );
    }

    // 手順の失敗（中身の理由は手順が日英の対で渡す）
    let step = MigrateTextError::Step {
        from: 1,
        to: 2,
        reason: OutcomeReason::new("こわれた", "broken"),
    };
    let at = |lang| {
        where_written(
            CORE_MIGRATION_SRC,
            CORE_MIGRATION_PATH,
            "impl MigrateTextError {",
            "Step",
            lang,
        )
    };
    check_outcome_texts(
        &mut failures,
        at,
        "MigrateTextError::Step",
        step.text_in(Lang::Ja),
        step.text_in(Lang::En),
        "v1 -> v2 の移行に失敗: こわれた",
        step.reason(),
    );

    let files = file_failure_table();
    let samples: Vec<FileFailure> = files.iter().map(|(e, _)| e.clone()).collect();
    covers_every(&samples, file_failure_index, FILE_FAILURES, "FileFailure");
    for (e, old) in &files {
        let debug = format!("{e:?}");
        let at = |lang| {
            where_written(
                CORE_MIGRATION_SRC,
                CORE_MIGRATION_PATH,
                "impl FileFailure {",
                &debug,
                lang,
            )
        };
        check_outcome_texts(
            &mut failures,
            at,
            &debug,
            e.text_in(Lang::Ja),
            e.text_in(Lang::En),
            old,
            e.reason(),
        );
    }

    let migrate = migrate_reason_table();
    let samples: Vec<MigrateReason> = migrate.iter().map(|(e, _)| e.clone()).collect();
    covers_every(
        &samples,
        migrate_reason_index,
        MIGRATE_REASONS,
        "MigrateReason",
    );
    for (e, old) in &migrate {
        let debug = format!("{e:?}");
        let at = |lang| {
            where_written(
                MIGRATIONS_SRC,
                MIGRATIONS_PATH,
                "impl MigrateReason {",
                &debug,
                lang,
            )
        };
        check_outcome_texts(
            &mut failures,
            at,
            &debug,
            e.text_in(Lang::Ja),
            e.text_in(Lang::En),
            old,
            e.reason(),
        );
    }

    let setup = setup_relocate_table();
    let samples: Vec<SetupRelocateError> = setup.iter().map(|(e, _)| e.clone()).collect();
    covers_every(
        &samples,
        setup_relocate_index,
        SETUP_RELOCATE_ERRORS,
        "SetupRelocateError",
    );
    for (e, old) in &setup {
        let debug = format!("{e:?}");
        let at = |lang| {
            where_written(
                SETUP_SRC,
                SETUP_PATH,
                "impl SetupRelocateError {",
                &debug,
                lang,
            )
        };
        let ja = e.text_in(Lang::Ja);
        let en = e.text_in(Lang::En);
        let pair = OutcomeReason::of(|lang| e.text_in(lang));
        check_outcome_texts(&mut failures, at, &debug, ja, en, old, pair);
    }
    report_all(failures);
}

/// 記録の理由の対の口: 型の文から組んだ対は言語ごとに引ける・外から来た文（OS のエラー文）は
/// 日英同じ・`io::Error` に載せた対は書き込みの失敗の理由まで同じ対のまま届く
#[test]
fn 移行の記録の理由の対は言語ごとに引けて書き手の断りの対も届く() {
    let pair = OutcomeReason::new("日本語", "english");
    assert_eq!(pair.text_in(Lang::Ja), "日本語");
    assert_eq!(pair.text_in(Lang::En), "english");
    let raw = OutcomeReason::verbatim("Permission denied (os error 13)");
    assert_eq!(raw.ja(), raw.en());
    // 書き手（`config_io`）が載せた対は `io::Error` を通っても対のまま（文は日本語 = 従来の文）
    let io = OutcomeReason::new("書けない", "cannot write").into_io_error();
    assert_eq!(io.to_string(), "書けない");
    let back = OutcomeReason::from_io(&io);
    assert_eq!(back, OutcomeReason::new("書けない", "cannot write"));
    // 載っていない io::Error は OS の文をそのまま（日英同じ）
    let plain = std::io::Error::other("os says no");
    assert_eq!(
        OutcomeReason::from_io(&plain),
        OutcomeReason::verbatim("os says no")
    );
}

/// 移行の記録の理由を組む口（path, ソース, 頭）。日本語の固定文を書かず、型の `text_in` から組む。
/// persist.log の行（`persist_log(`）は日本語のまま残すので外して読む
const MIGRATION_REASON_SCOPES: &[(&str, &str, &str)] = &[
    (
        CORE_MIGRATION_PATH,
        CORE_MIGRATION_SRC,
        "fn migrate_file_outcome(",
    ),
    (
        CORE_MIGRATION_PATH,
        CORE_MIGRATION_SRC,
        "pub fn write_with_backup(",
    ),
    (MIGRATIONS_PATH, MIGRATIONS_SRC, "fn json_ok<"),
    (MIGRATIONS_PATH, MIGRATIONS_SRC, "fn yaml_ok<"),
    (MIGRATIONS_PATH, MIGRATIONS_SRC, "fn profile_unreadable("),
    (MIGRATIONS_PATH, MIGRATIONS_SRC, "fn yaml_rebuild_failed("),
    (
        MIGRATIONS_PATH,
        MIGRATIONS_SRC,
        "fn strip_legacy_default_model(",
    ),
    (MIGRATIONS_PATH, MIGRATIONS_SRC, "fn pin_sandbox_bypass("),
    (
        MIGRATIONS_PATH,
        MIGRATIONS_SRC,
        "pub fn adopt_worker_mcp_usage_in(",
    ),
    (MIGRATIONS_PATH, MIGRATIONS_SRC, "fn append_marker_move("),
    (
        MIGRATIONS_PATH,
        MIGRATIONS_SRC,
        "fn project_profile_reports(",
    ),
    (MIGRATIONS_PATH, MIGRATIONS_SRC, "fn handoff_reports("),
    (MIGRATIONS_PATH, MIGRATIONS_SRC, "fn setup_reports("),
    (
        MIGRATIONS_PATH,
        MIGRATIONS_SRC,
        "fn powershell_profile_reports_for(",
    ),
    (MIGRATIONS_PATH, MIGRATIONS_SRC, "fn webview2_reports_for("),
    (
        MIGRATIONS_PATH,
        MIGRATIONS_SRC,
        "impl MigrationIo for ConfigIo {",
    ),
    (MIGRATIONS_PATH, MIGRATIONS_SRC, "fn file_json("),
    (SETUP_PATH, SETUP_SRC, "pub fn relocate_setup_dir("),
    (SETUP_PATH, SETUP_SRC, "fn walk("),
];

/// 範囲の中で、日本語の固定文の行と、言語を日本語に固定して組む行（persist.log の行は外す）
fn scan_migration_reason(sources: &[(&str, &str, &str)]) -> Vec<String> {
    let mut failures = Vec::new();
    for (path, src, head) in sources {
        let Some(lines) = front_scope_lines(src, Some(head)) else {
            failures.push(format!(
                "{path}: 走査の範囲 `{head}` が見つからない（改名で番犬が空振りする。MIGRATION_REASON_SCOPES を直す）"
            ));
            continue;
        };
        for (line, text) in japanese_outside(&lines, &DISPATCH_NOTE_INTERNAL) {
            failures.push(format!(
                "{path}:{line}: 移行の記録の理由を組む口（`{head}`）に日本語の固定文がある = 英語表示の \
                 `tako migrate status` にもそのまま出る（型の text_in から OutcomeReason を組む）: {text}"
            ));
        }
        for (line, code) in ja_fixed_outside_log(&lines) {
            failures.push(format!(
                "{path}:{line}: 移行の記録の理由を日本語に固定して組んでいる = 英語表示でも理由だけ日本語 \
                 （`OutcomeReason::of(|lang| …text_in(lang))` で日英の両方を持たせる）: {code}"
            ));
        }
    }
    failures
}

/// 応答の JSON（`file_json`）の `reason` は表示言語の文。日本語（`.ja()`）で載せてよいのは
/// `reason_ja` の鍵だけ（`Created` の日英の鍵）
fn scan_file_json_reason(src: &str) -> Vec<String> {
    let head = "fn file_json(";
    let Some(lines) = front_scope_lines(src, Some(head)) else {
        return vec![format!(
            "{MIGRATIONS_PATH}: 走査の範囲 `{head}` が見つからない（改名で番犬が空振りする）"
        )];
    };
    let mut failures = Vec::new();
    for (line, code) in &lines {
        if code.trim_start().starts_with("//") || !code.contains("\"reason\".into()") {
            continue;
        }
        if !code.contains(".text()") {
            failures.push(format!(
                "{MIGRATIONS_PATH}:{line}: 応答の `reason` を表示言語の文（`.text()`）で載せていない = \
                 英語表示の `tako migrate status` に日本語の理由が出る: {}",
                code.trim()
            ));
        }
    }
    failures
}

#[test]
fn 移行の記録の理由を組む口に日本語の固定文が無く応答は表示言語で載せる() {
    let mut failures = scan_migration_reason(MIGRATION_REASON_SCOPES);
    failures.extend(scan_file_json_reason(MIGRATIONS_SRC));
    report_all(failures);
}

/// 番犬自身の検査（本物のソースへ注入）: 組む口へ日本語の固定文を戻す・言語を日本語に固定する・
/// 応答の `reason` を日本語で載せると、その行を `file:line` で名指す
#[test]
fn 移行の記録の理由の口へ日本語を戻すと名指す() {
    let injections: [(&str, &str, &str, &str, &str); 4] = [
        (
            CORE_MIGRATION_PATH,
            CORE_MIGRATION_SRC,
            "fn migrate_file_outcome(",
            "reason: FileFailure::Read(OutcomeReason::from_io(&e)).reason(),",
            "reason: OutcomeReason::verbatim(format!(\"読み取りに失敗: {e}\")),",
        ),
        (
            MIGRATIONS_PATH,
            MIGRATIONS_SRC,
            "fn project_profile_reports(",
            "reason: OutcomeReason::of(|lang| reason.text_in(lang)),",
            "reason: OutcomeReason::verbatim(reason.text_in(tako_core::i18n::Lang::Ja)),",
        ),
        (
            SETUP_PATH,
            SETUP_SRC,
            "fn walk(",
            "SetupRelocateError::ReadDir { path, error }",
            "SetupRelocateError::ReadDir { path: format!(\"{path} を読めない\"), error }",
        ),
        (
            MIGRATIONS_PATH,
            MIGRATIONS_SRC,
            "fn file_json(",
            "map.insert(\"reason\".into(), reason.text().into());\n        }\n        FileOutcome::Absent",
            "map.insert(\"reason\".into(), reason.ja().into());\n        }\n        FileOutcome::Absent",
        ),
    ];
    for (path, src, head, from, to) in injections {
        let start = src
            .find(head)
            .unwrap_or_else(|| panic!("{path}: 範囲の頭が無い: {head}"));
        let at = start
            + src[start..]
                .find(from)
                .unwrap_or_else(|| panic!("{path}: 範囲の中に注入元が無い: {from}"));
        let injected = format!("{}{to}{}", &src[..at], &src[at + from.len()..]);
        let want = injected[..at].lines().count().max(1);
        let mut found = scan_migration_reason(&[(path, injected.as_str(), head)]);
        if head == "fn file_json(" {
            found = scan_file_json_reason(&injected);
        }
        assert!(
            !found.is_empty()
                && found
                    .iter()
                    .all(|f| f.starts_with(&format!("{path}:{want}: "))),
            "{path}: 注入（{to}）を {path}:{want} として名指すはず: {found:?}"
        );
    }
}

/// 返答の配送の理由（`Reason::UserTask*`。#2365 の続き）を組む口。配送の記録は書いた時点の
/// 表示言語で残るので、日本語の固定文を書かない（persist.log の `log_user_task_delivery` は slug だけ）
const USER_TASK_DELIVERY_SCOPES: &[(&str, &str, &str)] = &[
    (DISPATCH_PATH, DISPATCH_SRC, "    fn refused_on_ui(self)"),
    (DISPATCH_PATH, DISPATCH_SRC, "pub fn user_task_launch_land("),
    (
        DISPATCH_PATH,
        DISPATCH_SRC,
        "fn deliver_user_task_response(",
    ),
    (
        DISPATCH_PATH,
        DISPATCH_SRC,
        "fn launch_master_for_response(",
    ),
    (
        USER_TASKS_PATH,
        USER_TASKS_SRC,
        "pub fn unresolved_delivery(",
    ),
];

fn scan_user_task_delivery(sources: &[(&str, &str, &str)]) -> Vec<String> {
    let mut failures = Vec::new();
    for (path, src, head) in sources {
        let Some(lines) = front_scope_lines(src, Some(head)) else {
            failures.push(format!(
                "{path}: 走査の範囲 `{head}` が見つからない（改名で番犬が空振りする。USER_TASK_DELIVERY_SCOPES を直す）"
            ));
            continue;
        };
        for (line, text) in japanese_outside(&lines, &DISPATCH_NOTE_INTERNAL) {
            failures.push(format!(
                "{path}:{line}: 返答の配送の理由を組む口（`{head}`）に日本語の固定文がある = 英語表示でも \
                 配送の記録の理由が日本語（`Reason::UserTask*` で組む）: {text}"
            ));
        }
    }
    failures
}

#[test]
fn 返答の配送の理由を組む口に日本語の固定文が無い() {
    report_all(scan_user_task_delivery(USER_TASK_DELIVERY_SCOPES));
}

/// 番犬自身の検査（本物のソースへ注入）: 配送の理由を日本語の固定文へ戻すと名指す
#[test]
fn 返答の配送の理由へ日本語の固定文を戻すと名指す() {
    let injections: [(&str, &str, &str, &str, &str); 2] = [
        (
            DISPATCH_PATH,
            DISPATCH_SRC,
            "fn launch_master_for_response(",
            "Some(Reason::UserTaskLaunchPaneMissing.to_string()),",
            "Some(\"起動したタブのペインを解決できない\".into()),",
        ),
        (
            DISPATCH_PATH,
            DISPATCH_SRC,
            "    fn refused_on_ui(self)",
            "Some(Reason::UserTaskLaunchPlanDeferred.to_string()),",
            "Some(\"master の起動の組み立てを UI スレッドでは待たない\".into()),",
        ),
    ];
    for (path, src, head, from, to) in injections {
        let start = src
            .find(head)
            .unwrap_or_else(|| panic!("{path}: 範囲の頭が無い: {head}"));
        let at = start
            + src[start..]
                .find(from)
                .unwrap_or_else(|| panic!("{path}: 範囲の中に注入元が無い: {from}"));
        let injected = format!("{}{to}{}", &src[..at], &src[at + from.len()..]);
        let want = injected[..at].lines().count().max(1);
        let found = scan_user_task_delivery(&[(path, injected.as_str(), head)]);
        assert_eq!(
            found.len(),
            1,
            "{path}: 注入（{to}）を 1 件だけ名指すはず: {found:?}"
        );
        assert!(
            found[0].starts_with(&format!("{path}:{want}: ")),
            "{path}: 注入（{to}）を {path}:{want} として名指すはず: {found:?}"
        );
    }
}

/// #2365 の続き: `tako remote start` / `stop` / `status` の人向けの表示も表示言語（`cli_lang()`）で組む。
/// 旧版・起こしている途中・自己検査の停止の説明は応答の日本語の値（`["detail"]` / `degraded`）をそのまま
/// 出さず、同じ応答の構造の欄から `*_in` で組む（日本語の固定文そのものは `CLI_NOTE_SCOPES` の番犬が見る）。
/// 自動復帰の失敗の理由（`last_autostart` の `detail`）は GUI が記録した文なのでそのまま載せてよい
#[test]
fn remoteのstartとstopとstatusの人向けの表示は表示言語で組む() {
    let mut failures = Vec::new();
    for head in ["fn remote_start(", "fn remote_stop(", "fn remote_status("] {
        let Some(lines) = front_scope_lines(CLI_MAIN_SRC, Some(head)) else {
            failures.push(format!(
                "{CLI_MAIN_PATH}: 走査の範囲 `{head}` が見つからない（改名ならこの表を直す）"
            ));
            continue;
        };
        let code: Vec<(usize, &str)> = lines
            .iter()
            .map(|(n, raw)| (*n, strip_line_comment(raw)))
            .filter(|(_, code)| !code.trim_start().starts_with("//"))
            .collect();
        if !code.iter().any(|(_, c)| c.contains("cli_lang()")) {
            failures.push(format!(
                "{CLI_MAIN_PATH}: `{head}` が表示言語（`cli_lang()`）を引かない = 行の言語が設定に従わない"
            ));
        }
        for (line, c) in code.iter().filter(|(_, c)| {
            c.contains("Lang::Ja")
                || c.contains("into_ja")
                || c.contains("[\"detail\"]")
                || c.contains("[\"degraded\"]")
                || c.contains("get(\"degraded\")")
        }) {
            failures.push(format!(
                "{CLI_MAIN_PATH}:{line}: `{head}` が日本語に固定した文を出す = 英語表示にもその行だけ日本語で出る\
                 （応答の `detail` / `degraded` は日本語の値。`remote_generation::detail_of_status_in` / \
                 `remote_starting::detail_of_status_in` / `remote_serve::degraded_warning_in` で組む。\
                 `spawn_daemon` / `daemon_stop` の断りは `into_ja()` でなく `text_in(lang)`）: {}",
                c.trim()
            ));
        }
    }
    report_all(failures);
}

/// #2365 の続き: 旧版の daemon（`remote_generation::stale_detail_in`）・起こしている途中（`remote_starting::detail_in`）・
/// 自己検査の停止（`remote_serve::degraded_warning_in` の `stale`）の説明は日英を持ち、日本語は #2365 より前の
/// 固定文とバイト一致。応答の値（`serve_generation.detail` / `starting.detail` / `degraded`）は日本語のまま、
/// 応答の構造の欄から組み直した文（`*_of_status_in`）は直接組んだ文と同じ
#[test]
fn remoteの旧版と起こしている途中と自己検査の停止の説明は日英を持ち日本語は2365より前と同じ() {
    use serde_json::json;
    use tako_control::remote_generation::{self as generation, Basis, Generation};
    use tako_control::remote_serve;
    use tako_control::remote_starting::{self as starting, StartingMarker};
    let mut f = Vec::new();

    // 旧版 / 実行ファイルの消失（#2518）。根拠（basis）は文に出ない
    let bin = "/opt/t/tako";
    for (g, old) in [
        (
            Generation::Replaced(Basis::Stamp),
            "稼働中のリモート daemon（PID 42）は旧版のまま動いています: /opt/t/tako は daemon の起動後に\
             差し替えられました。`tako remote start` で新版へ入れ替わります（GUI を起動したときは自動で入れ替わります）",
        ),
        (
            Generation::Replaced(Basis::ChangeTime),
            "稼働中のリモート daemon（PID 42）は旧版のまま動いています: /opt/t/tako は daemon の起動後に\
             差し替えられました。`tako remote start` で新版へ入れ替わります（GUI を起動したときは自動で入れ替わります）",
        ),
        (
            Generation::Missing,
            "稼働中のリモート daemon（PID 42）の実行ファイル /opt/t/tako がもうありません。\
             tako を入れ直してから `tako remote start` で入れ替えてください",
        ),
    ] {
        let what = format!("remote_generation::stale_detail_in({g:?})");
        let ja = generation::stale_detail_in(g, bin, 42, Lang::Ja).unwrap_or_default();
        let en = generation::stale_detail_in(g, bin, 42, Lang::En).unwrap_or_default();
        check_shared(&mut f, &what, old, &ja, &en);
        let status = json!({
            "pid": 42,
            "serve_binary": bin,
            "serve_generation": generation::status_field(g, bin, 42),
        });
        if status["serve_generation"]["detail"] != old {
            f.push(format!(
                "{what}: 応答の `serve_generation.detail` が #2365 より前の日本語と違う: {}",
                status["serve_generation"]["detail"]
            ));
        }
        for (lang, want) in [(Lang::Ja, &ja), (Lang::En, &en)] {
            let rebuilt = generation::detail_of_status_in(&status, lang).unwrap_or_default();
            if &rebuilt != want {
                f.push(format!(
                    "{what}: 応答の欄から組み直した {lang:?} の文が違う\n  want: {want}\n  got:  {rebuilt}"
                ));
            }
        }
    }
    for g in [Generation::Current(Basis::Stamp), Generation::Unknown] {
        let status = json!({
            "pid": 42,
            "serve_binary": bin,
            "serve_generation": generation::status_field(g, bin, 42),
        });
        if generation::detail_of_status_in(&status, Lang::En).is_some() {
            f.push(format!("remote_generation: {g:?} なのに旧版の 1 行を組む"));
        }
    }

    // 起こしている途中（#2608）。経路の名前は `via_label_in` の日英
    for (via, previous_pid, old) in [
        (
            "autostart",
            Some(7),
            "GUI 起動時の自動復帰がリモート daemon を新版へ入れ替えている途中です（旧版の PID 7・開始から 3 秒）",
        ),
        (
            "cli",
            None,
            "`tako remote start`がリモート daemon を起動している途中です（開始から 3 秒）",
        ),
    ] {
        let marker = StartingMarker {
            at: 1000,
            pid: 1,
            via: via.to_string(),
            previous_pid,
        };
        let old = format!(
            "{old}。新しい daemon は待ち受けを開いてから PID ファイルを書くまで数十秒かかることがあり、\
             その間は `running: false` に見えます。止めたり起動し直したりせず、しばらく待ってから \
             `tako remote status` を読み直してください"
        );
        let what = format!("remote_starting::detail_in({via})");
        let ja = starting::detail_in(&marker, 1003, Lang::Ja);
        let en = starting::detail_in(&marker, 1003, Lang::En);
        check_shared(&mut f, &what, &old, &ja, &en);
        if starting::detail(&marker, 1003) != old {
            f.push(format!("{what}: 日本語の口（`detail`）が #2365 より前と違う"));
        }
        let field = starting::status_field(&marker, 1003, None);
        if field["detail"] != old.as_str() {
            f.push(format!(
                "{what}: 応答の `starting.detail` が #2365 より前の日本語と違う: {}",
                field["detail"]
            ));
        }
        for (lang, want) in [(Lang::Ja, &ja), (Lang::En, &en)] {
            let rebuilt = starting::detail_of_status_in(&field, lang).unwrap_or_default();
            if &rebuilt != want {
                f.push(format!(
                    "{what}: 応答の欄から組み直した {lang:?} の文が違う\n  want: {want}\n  got:  {rebuilt}"
                ));
            }
        }
    }
    if starting::detail_of_status_in(&serde_json::Value::Null, Lang::En).is_some() {
        f.push("remote_starting: `starting` の欄が無いのに 1 行を組む".into());
    }

    // 自己検査の停止（#1049）: 応答の `degraded` は日本語のまま、1 行は表示言語
    let health: remote_serve::ServeHealth = serde_json::from_value(json!({
        "ok": true, "checked_at": 1, "state": "ok", "target": "http://127.0.0.1:1"
    }))
    .expect("自己検査の結果を読める");
    let fields = remote_serve::status_fields(Some(&health), 1001, 10);
    let reason = "serve 設定の自己検査が 1000 秒前から更新されていません（daemon の検査スレッドが止まっている可能性）";
    let next = "`tako remote stop && tako remote start` で立て直してください";
    if fields["degraded"]["reason"] != reason || fields["degraded"]["next_step"] != next {
        f.push(format!(
            "remote_serve::status_fields: 応答の `degraded` が #2365 より前の日本語と違う: {}",
            fields["degraded"]
        ));
    }
    check_shared(
        &mut f,
        "remote_serve::degraded_warning_in（stale）",
        &format!("リモート公開が機能していません: {reason}\n  次の一手: {next}"),
        &remote_serve::degraded_warning_in(&fields, Lang::Ja).unwrap_or_default(),
        &remote_serve::degraded_warning_in(&fields, Lang::En).unwrap_or_default(),
    );
    report_all(f);
}

/// 停止要求が daemon に通らなかった理由（`ShutdownReject`）の見本と #2365 より前の文
/// （`remote.rs` の `shutdown_acceptor_pid` / `post_admin_shutdown` / `ask_pidless_shutdown` /
/// `shutdown_accepted` / `request_admin_shutdown` が書いていた文）。中身の文（OS・serde）は ASCII
fn shutdown_reject_table() -> Vec<(ShutdownReject, String)> {
    vec![
        (ShutdownReject::TokenMissing, "管理トークンも無い".into()),
        (
            ShutdownReject::TokenUnreadable(EACCES.into()),
            format!("管理トークンを読めない（{EACCES}）"),
        ),
        (
            ShutdownReject::NoListenerRecord,
            "待ち受けの記録が無い".into(),
        ),
        (
            ShutdownReject::Unreachable {
                endpoint: "127.0.0.1:41234".into(),
                error: "Connection refused (os error 61)".into(),
            },
            "daemon へ届かない (127.0.0.1:41234): Connection refused (os error 61)".into(),
        ),
        (
            ShutdownReject::NoHeaderBoundary,
            "daemon の応答が不正（ヘッダ境界なし）".into(),
        ),
        (
            ShutdownReject::NoStatusLine,
            "daemon の応答が不正（ステータス行なし）".into(),
        ),
        (
            ShutdownReject::TokenMismatch,
            "管理トークンが合わない (401)".into(),
        ),
        (
            ShutdownReject::NoShutdownRoute,
            "停止要求の受け口が無い (404。#1599 より前の daemon か、tako 以外)".into(),
        ),
        (
            ShutdownReject::NotAccepted(500),
            "daemon が畳む要求を受け付けなかった (500)".into(),
        ),
        (
            ShutdownReject::BodyUnparsable("expected value at line 1 column 1".into()),
            "daemon の応答を解釈できない: expected value at line 1 column 1".into(),
        ),
        (
            ShutdownReject::NoAcceptMark,
            "daemon の応答に受け付けた印が無い".into(),
        ),
        (ShutdownReject::NoPid, "daemon の応答に pid が無い".into()),
        (
            ShutdownReject::OtherDaemon {
                pid: 7,
                expected: 42,
            },
            "畳むと答えたのは別の daemon（PID 7）で、確かめた PID 42 ではない".into(),
        ),
    ]
}

#[test]
fn daemonの停止要求が通らなかった理由は全バリアントが日英を持ち日本語は2365より前の固定文とバイト一致(
) {
    let table = shutdown_reject_table();
    covers_every(
        &table.iter().map(|(r, _)| r.clone()).collect::<Vec<_>>(),
        shutdown_reject_index,
        SHUTDOWN_REJECT_VARIANTS,
        "ShutdownReject",
    );
    let mut failures = Vec::new();
    for (r, old) in &table {
        let debug = format!("{r:?}");
        let at = |lang| {
            where_written(
                REMOTE_REFUSAL_SRC,
                REMOTE_REFUSAL_PATH,
                "impl ShutdownReject {",
                &debug,
                lang,
            )
        };
        check_setup_row(
            &mut failures,
            &debug,
            &at,
            old,
            &r.text_in(Lang::Ja),
            &r.text_in(Lang::En),
        );
        // 利用者へ返るのは PID ファイルの無い停止の断りの中（理由の文がそのまま入る）
        let wrapped = RemoteRefusal::StopPidlessRefused(Box::new(PidlessRefusal {
            reach: "127.0.0.1:41234".into(),
            reason: r.clone(),
            inspect: LSOF_41234.into(),
            stop: "kill <PID>".into(),
            remove: RM_PORT.into(),
        }));
        for lang in [Lang::Ja, Lang::En] {
            if !wrapped.text_in(lang).contains(&r.text_in(lang)) {
                failures.push(format!(
                    "{}: {debug}: 停止の断りの中に同じ表示言語の理由が入っていない",
                    at(lang)
                ));
            }
        }
        if let Some(c) = has_japanese(&wrapped.text_in(Lang::En)) {
            failures.push(format!(
                "{}: {debug}: 英語の停止の断りに日本語（{c}）が混ざる",
                at(Lang::En)
            ));
        }
    }
    // 待ち受けの記録が無い stale 経路（`reach: None`）と、入れ替えで止められなかった理由が型の断りのとき
    let stale = RemoteRefusal::StopStalePidUnverified {
        pid: 4242,
        reach: Some("127.0.0.1:41234".into()),
        inspect: PS_4242.into(),
        remove: RM_PORT.into(),
    };
    let renew = RemoteRefusal::DaemonRenewStopFailed {
        pid: 4242,
        why: Box::new(RemoteRefusal::StopPidUnverified {
            pid: 4242,
            inspect: PS_4242.into(),
            manual: "kill 4242".into(),
            remove: RM_PID.into(),
        }),
    };
    for r in [stale, renew] {
        if let Some(c) = has_japanese(&r.text_in(Lang::En)) {
            failures.push(format!("{r:?}: 英語に日本語（{c}）が混ざる"));
        }
        if !r.text_in(Lang::Ja).starts_with(if matches!(r, RemoteRefusal::StopStalePidUnverified { .. }) {
            PID_4242_UNVERIFIED
        } else {
            "旧版のまま動いているリモート daemon（PID 4242）を止められなかったため、入れ替えていません: "
        }) {
            failures.push(format!("{r:?}: 日本語の文の頭が #2365 より前と違う: {}", r.text_in(Lang::Ja)));
        }
    }
    report_all(failures);
}

/// daemon の起動と停止（`remote.rs`）の断りは型（`RemoteRefusal` / `ShutdownReject`）を通り、日本語の固定文を
/// 直に組まない（#2365 の続き）。日本語の文字を含む文字列リテラルを見つけたら、その文の頭（直前の `;` / `{` /
/// `}` から）が `eprintln!(`（stderr の診断 = 日本語のまま）でなければ名指す
const DAEMON_LIFECYCLE_FNS: &[&str] = &[
    "pub fn spawn_daemon()",
    "pub fn daemon_stop()",
    "pub fn daemon_force_stop()",
    "fn refuse_stop_while_starting()",
    "fn forget_if_stopped(",
    "fn daemon_stop_impl(",
    "fn stop_verified_daemon(",
    "fn request_then_wait(",
    "fn still_running_after(",
    "fn request_admin_shutdown(",
    "fn send_admin_shutdown(",
    "fn post_admin_shutdown(",
    "fn shutdown_accepted(",
    "fn shutdown_acceptor_pid(",
    "fn ask_pidless_shutdown(",
    "fn pidless_stop_refusal(",
    "fn pidless_listener_outlived(",
    "fn stale_stop_refusal(",
    "fn stop_stale_generation(",
    "fn kill_stale_daemon(",
];

fn daemon_lifecycle_violations(src: &str) -> Vec<String> {
    japanese_literal_violations(
        src,
        DAEMON_LIFECYCLE_FNS,
        &[],
        "利用者へ返る断りは `RemoteRefusal` / `ShutdownReject` の腕に置く（英語表示に日本語が混ざる。#2365）",
    )
}

/// `remote.rs` の関数の本文にある日本語の文字列リテラルを file:line で名指す。stderr の診断（`eprintln!`）と、
/// `allow` に (関数, 断片) で載せた応答の値は日本語のまま = 名指さない
fn japanese_literal_violations(
    src: &str,
    heads: &[&str],
    allow: &[(&str, &str)],
    hint: &str,
) -> Vec<String> {
    let mut out = Vec::new();
    for head in heads {
        let Some(lines) = front_scope_lines(src, Some(head)) else {
            out.push(format!("{REMOTE_PATH}:0 — `{head}` が無い（走査の空振り）"));
            continue;
        };
        // コメントを落とした本文を 1 本の文字列にして、行番号を引けるように持つ
        let mut code = String::new();
        let mut starts = Vec::new();
        for (no, line) in &lines {
            starts.push((code.len(), *no));
            code.push_str(strip_line_comment(line));
            code.push('\n');
        }
        let line_of = |at: usize| {
            starts
                .iter()
                .rev()
                .find(|(off, _)| *off <= at)
                .map(|(_, no)| *no)
                .unwrap_or(0)
        };
        let bytes = code.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] != b'"' {
                i += 1;
                continue;
            }
            // 文字列リテラルの終わり（`\"` は飛ばす）
            let open = i;
            let mut j = i + 1;
            while j < bytes.len() && bytes[j] != b'"' {
                j += if bytes[j] == b'\\' { 2 } else { 1 };
            }
            let literal = &code[open..j.min(code.len())];
            if has_japanese(literal).is_some() {
                let stmt = code[..open]
                    .rfind([';', '{', '}'])
                    .map(|k| k + 1)
                    .unwrap_or(0);
                let allowed = allow
                    .iter()
                    .any(|(fn_head, fragment)| fn_head == head && literal.contains(fragment));
                if !code[stmt..open].contains("eprintln!(") && !allowed {
                    out.push(format!(
                        "{REMOTE_PATH}:{} — `{head}` が日本語の固定文を直に組んでいる。{hint}: {}",
                        line_of(open),
                        literal.chars().take(40).collect::<String>()
                    ));
                }
            }
            i = j + 1;
        }
    }
    out
}

#[test]
fn remoteのdaemonの起動と停止の断りは型を通る() {
    let found = daemon_lifecycle_violations(REMOTE_SRC);
    assert!(found.is_empty(), "{}", found.join("\n"));
}

#[test]
fn remoteのdaemonの起動と停止の断りを日本語の固定文へ戻すと名指す() {
    // 注入 1: #2365 より前の「既に起動中」
    let injected = REMOTE_SRC.replacen(
        "return Err(crate::RemoteRefusal::DaemonAlreadyRunning);",
        "return Err(\"リモートサーバーは既に起動中\".to_string());",
        1,
    );
    assert_ne!(injected, REMOTE_SRC, "注入「既に起動中」の対象が無い");
    let found = daemon_lifecycle_violations(&injected);
    assert!(
        found
            .iter()
            .any(|o| o.contains("`pub fn spawn_daemon()`") && !o.contains(":0 ")),
        "注入「既に起動中」を名指しできていない: {found:?}"
    );
    // 注入 2: 停止要求の理由を日本語の固定文で組む（複数行の format!）
    let injected = REMOTE_SRC.replacen(
        "401 => return Err(ShutdownReject::TokenMismatch),",
        "401 => return Err(ShutdownReject::BodyUnparsable(format!(\n            \"管理トークンが合わない ({})\", 401\n        ))),",
        1,
    );
    assert_ne!(injected, REMOTE_SRC, "注入「401」の対象が無い");
    let found = daemon_lifecycle_violations(&injected);
    assert!(
        found
            .iter()
            .any(|o| o.contains("`fn shutdown_acceptor_pid(`")),
        "注入「401」を名指しできていない: {found:?}"
    );
    // 陽性対照: stderr の診断（`eprintln!`）は日本語のまま = 名指さない
    assert!(
        REMOTE_SRC.contains("eprintln!(\n            \"stale な待ち受けを検出しました"),
        "陽性対照（spawn_daemon の stderr の診断）が見つからない"
    );
}

/// 子の `tako remote serve`（`run_daemon`）の起動の前の段（#2365 の続き）。断りは `ServeRefusal` の腕に置き、
/// 子は印つきの 1 行で親へ渡す（親が表示言語で文にする）
const SERVE_PREFLIGHT_FNS: &[&str] = &[
    "pub fn run_daemon()",
    "fn establish_tailscale_serve(",
    "fn setup_incomplete_error(",
    "pub fn parse_endpoint_spec(",
    "pub fn unreachable_refusal(",
    "fn gate_refused(",
];

/// 起動を止めない注記（自己検査が結論を出せなかった理由 = 起動情報の値。日本語のまま）
const SERVE_PREFLIGHT_ALLOW: &[(&str, &str)] = &[("pub fn run_daemon()", "自己疎通チェックが")];

fn serve_preflight_violations(src: &str) -> Vec<String> {
    japanese_literal_violations(
        src,
        SERVE_PREFLIGHT_FNS,
        SERVE_PREFLIGHT_ALLOW,
        "子の起動の前の断りは `ServeRefusal` の腕に置く（親が表示言語で文にする。英語表示に日本語が混ざる。#2365）",
    )
}

#[test]
fn 子のremote_serveの起動の前の断りは型を通る() {
    let mut found = serve_preflight_violations(REMOTE_SRC);
    // 許可の断片が消えたら許可も消す（古い許可が後から入った日本語を見逃さないように）
    for (head, fragment) in SERVE_PREFLIGHT_ALLOW {
        if !REMOTE_SRC.contains(fragment) {
            found.push(format!(
                "{REMOTE_PATH}: `{head}` の許可「{fragment}」がもう使われていない（消す）"
            ));
        }
    }
    assert!(found.is_empty(), "{}", found.join("\n"));
}

#[test]
fn 子のremote_serveの起動の前の断りを日本語の固定文へ戻すと名指す() {
    // 注入 1: serve の取り合いを #2365 より前の `io::Error` の固定文へ
    let injected = REMOTE_SRC.replacen(
        "return Err(serve_refused(ServeRefusal::ServeForeign));",
        "return Err(io::Error::other(\n                \"tailscale serve に tako 管理外の設定があります\",\n            ));",
        1,
    );
    assert_ne!(injected, REMOTE_SRC, "注入「serve の取り合い」の対象が無い");
    let found = serve_preflight_violations(&injected);
    assert!(
        found
            .iter()
            .any(|o| o.contains("`fn establish_tailscale_serve(`") && !o.contains(":0 ")),
        "注入「serve の取り合い」を名指しできていない: {found:?}"
    );
    // 注入 2: 器の門（#2771）を #2365 より前の形（子の表示言語の文で渡す）の複数行の format! へ
    let injected = REMOTE_SRC.replacen(
        "crate::remote_backend_gate::check_current().map_err(gate_refused)?;",
        "return Err(io::Error::other(format!(\n            \"永続バックエンド（{}）にアウトオブプロセス到達手段が無い\", 0\n        )));",
        1,
    );
    assert_ne!(injected, REMOTE_SRC, "注入「到達手段」の対象が無い");
    let found = serve_preflight_violations(&injected);
    assert!(
        found.iter().any(|o| o.contains("`pub fn run_daemon()`")),
        "注入「到達手段」を名指しできていない: {found:?}"
    );
    // 陽性対照: stderr の診断（張り替えの進み）と許可した注記（自己検査の理由）は名指さない
    assert!(
        REMOTE_SRC.contains("\"以前の tako の serve 設定を検出しました"),
        "陽性対照（establish_tailscale_serve の stderr の診断）が見つからない"
    );
    assert!(
        REMOTE_SRC.contains("ServeReachability::Unknown(\"自己疎通チェックが中断された\""),
        "陽性対照（run_daemon の自己検査の注記）が見つからない"
    );
    assert!(serve_preflight_violations(REMOTE_SRC).is_empty());
}

/// `ServeRefusal` の通し番号（網羅 match = 足すとここがコンパイルで落ちる）
fn serve_refusal_index(r: &ServeRefusal) -> usize {
    match r {
        ServeRefusal::EndpointUnixUnsupported => 0,
        ServeRefusal::EndpointInvalid { .. } => 1,
        ServeRefusal::SocketPathTooLong { .. } => 2,
        ServeRefusal::SocketBusy { .. } => 3,
        ServeRefusal::PortFileUnwritable { .. } => 4,
        ServeRefusal::NoScreenCapture { .. } => 5,
        ServeRefusal::IsolatedServe => 6,
        ServeRefusal::TailscaleSetupIncomplete { .. } => 7,
        ServeRefusal::TailscaleCliUnresolved => 8,
        ServeRefusal::TsNetUrlUnresolved => 9,
        ServeRefusal::ServeOccupied { .. } => 10,
        ServeRefusal::ServeForeign => 11,
        ServeRefusal::PidFileUnwritable { .. } => 12,
        ServeRefusal::TokenFileUnwritable { .. } => 13,
        ServeRefusal::UrlFileUnwritable { .. } => 14,
        ServeRefusal::BackendUnreachable { .. } => 15,
    }
}
const SERVE_REFUSAL_VARIANTS: usize = 16;

const OS_EACCES: &str = "Permission denied (os error 13)";
const LONG_SOCK: &str = "/tmp/x/tako-remote.sock";

/// 日本語は #2365 より前の `remote.rs`（`run_daemon` / `establish_tailscale_serve` / `setup_incomplete_error` /
/// `parse_endpoint_spec` / `unreachable_advice`）の文を見本の値で展開したもの
fn serve_refusal_table() -> Vec<(ServeRefusal, String)> {
    vec![
        (
            ServeRefusal::EndpointUnixUnsupported,
            "TAKO_REMOTE_ENDPOINT=unix はこの OS では使えません（Unix domain socket の\
             serve target が無いため）。指定を外すとループバック TCP で待ち受けます"
                .into(),
        ),
        (
            ServeRefusal::EndpointInvalid {
                value: "http".into(),
            },
            "TAKO_REMOTE_ENDPOINT の値が不正です: http（tcp | unix）".into(),
        ),
        (
            ServeRefusal::SocketPathTooLong {
                bytes: 120,
                limit: 103,
                path: LONG_SOCK.into(),
            },
            format!(
                "socket パスが長すぎます（120 バイト、上限 103）。\
                 TAKO_REMOTE_STATE_DIR でより短いパスを指定してください: {LONG_SOCK}"
            ),
        ),
        (
            ServeRefusal::SocketBusy {
                path: LONG_SOCK.into(),
            },
            format!("別の daemon が既にこの socket で稼働中です: {LONG_SOCK}"),
        ),
        (
            ServeRefusal::PortFileUnwritable {
                error: OS_EACCES.into(),
            },
            format!("ポートファイルの書き出しに失敗: {OS_EACCES}"),
        ),
        (
            // 器の門（#2771）。以前は子が `RemoteRefusal::DaemonNoScreenCapture` を文にして載せていた（同じ文）
            ServeRefusal::NoScreenCapture {
                container: "psmux".into(),
                label: "none".into(),
            },
            "リモートサーバーはペインの画面を tako の外から読むので、画面を読める器（psmux）が要ります\
             （いまの永続バックエンド: none）。入っていなければ `tako setup deps install` で入れてから、\
             もう一度 `tako remote start` を実行してください"
                .into(),
        ),
        (
            // 以前は子が `RemoteRefusal::IsolatedServe` を文にして載せていた（同じ文）
            ServeRefusal::IsolatedServe,
            RemoteRefusal::IsolatedServe.text_in(Lang::Ja),
        ),
        (
            ServeRefusal::TailscaleSetupIncomplete {
                missing: vec![
                    MissingItem::NotLoggedIn,
                    MissingItem::BackendNotRunning("Stopped".into()),
                    MissingItem::HttpsNotEnabled,
                ],
            },
            "Tailscale のセットアップが完了していないため、remote サーバーを起動できません。\n\
             不足項目:\n\
             \x20 - Tailscale にログインしていない（tailscale up でブラウザ認証）\n\
             \x20 - Tailscale の接続が有効でない（状態: Stopped。tailscale up で再接続）\n\
             \x20 - tailnet の HTTPS 証明書が未有効\
             （https://login.tailscale.com/admin/dns で MagicDNS と HTTPS Certificates を有効化）\n\
             `tako remote setup` を実行してください。"
                .into(),
        ),
        (
            ServeRefusal::TailscaleCliUnresolved,
            "tailscale CLI パスを解決できない".into(),
        ),
        (
            ServeRefusal::TsNetUrlUnresolved,
            "ts.net URL を解決できない".into(),
        ),
        (
            ServeRefusal::ServeOccupied {
                target: "http://localhost:3000".into(),
            },
            "tailscale serve に既存の設定があります（HTTPS:443 → http://localhost:3000）。\
             ユーザー設定を壊さないため上書きしません。tako の以前の設定の残骸で\
             あれば `tailscale serve --https=443 off` で解除してください"
                .into(),
        ),
        (
            ServeRefusal::ServeForeign,
            "tailscale serve に tako 管理外の設定があります（パス分けハンドラ等）。\
             上書きを避けるため起動を中止しました。`tailscale serve status` で確認してください"
                .into(),
        ),
        (
            ServeRefusal::PidFileUnwritable {
                error: OS_EACCES.into(),
            },
            format!("PID ファイルの書き出しに失敗: {OS_EACCES}"),
        ),
        (
            ServeRefusal::TokenFileUnwritable {
                error: OS_EACCES.into(),
            },
            format!("トークンファイルの書き出しに失敗: {OS_EACCES}"),
        ),
        (
            ServeRefusal::UrlFileUnwritable {
                error: OS_EACCES.into(),
            },
            format!("URL ファイルの書き出しに失敗: {OS_EACCES}"),
        ),
        (
            ServeRefusal::BackendUnreachable {
                target: format!("unix:{LONG_SOCK}"),
                port: None,
            },
            format!(
                "tailscale serve は HTTPS:443 → unix:{LONG_SOCK} を向いていますが、tailscaled が\
                 その待ち受け先へ接続できていません（HTTP 502）。\n\
                 macOS の GUI 版 Tailscale（Tailscale.app のシステム拡張）はサンドボックスのため\
                 **どの Unix domain socket も dial できません**（実測 #1038）。\n\
                 次の一手: `TAKO_REMOTE_ENDPOINT=unix` の指定を外して `tako remote stop && tako remote start` を\
                 実行してください（既定のループバック TCP なら GUI 版でも通ります）。"
            ),
        ),
        (
            ServeRefusal::BackendUnreachable {
                target: "http://127.0.0.1:41234".into(),
                port: Some(41234),
            },
            "tailscale serve は HTTPS:443 → http://127.0.0.1:41234 を向いていますが、tailscaled が\
             その待ち受け先へ接続できていません（HTTP 502）。\n\
             次の一手: 127.0.0.1:41234 に別のプロセスが割り込んでいないか\
             （`tako remote status` の endpoint と `tailscale serve status` の向き先が一致するか）、\
             `tailscale serve --https=443 off` で設定を消してから `tako remote start` をやり直してください。"
                .into(),
        ),
    ]
}

#[test]
fn 子のremote_serveの起動の前の断りは全バリアントが日英を持ち日本語は2365より前の固定文とバイト一致(
) {
    let table = serve_refusal_table();
    covers_every(
        &table.iter().map(|(r, _)| r.clone()).collect::<Vec<_>>(),
        serve_refusal_index,
        SERVE_REFUSAL_VARIANTS,
        "ServeRefusal",
    );
    let mut failures = Vec::new();
    for (r, old) in &table {
        let debug = format!("{r:?}");
        let at = |lang| {
            where_written(
                REMOTE_REFUSAL_SRC,
                REMOTE_REFUSAL_PATH,
                "impl ServeRefusal {",
                &debug,
                lang,
            )
        };
        let (ja, en) = (r.text_in(Lang::Ja), r.text_in(Lang::En));
        check_setup_row(&mut failures, &debug, &at, old, &ja, &en);
        // 親が利用者へ返すのは `RemoteRefusal::DaemonServeRefused` に包んだ形（中身と同じ文）
        let wrapped = RemoteRefusal::DaemonServeRefused(r.clone());
        if wrapped.text_in(Lang::Ja) != ja || wrapped.text_in(Lang::En) != en {
            failures.push(format!(
                "{}: {debug}: 包んだ断りの文が中身と違う",
                at(Lang::En)
            ));
        }
        // 子から親へは JSON で渡る（往復して同じ型に戻る）
        match serde_json::to_value(r).map(serde_json::from_value::<ServeRefusal>) {
            Ok(Ok(back)) if back == *r => {}
            other => failures.push(format!("{debug}: JSON の往復で同じ型に戻らない: {other:?}")),
        }
    }
    // 器の門（#2771）は子が型で渡しても、門の型（setup の器の段と同じ）と日英とも同じ文になる
    let gate = RemoteRefusal::DaemonNoScreenCapture {
        container: "psmux",
        label: "none",
    };
    let passed = ServeRefusal::NoScreenCapture {
        container: "psmux".into(),
        label: "none".into(),
    };
    for lang in [Lang::Ja, Lang::En] {
        if gate.text_in(lang) != passed.text_in(lang) {
            failures.push(format!(
                "{lang:?}: 器の門の断りが子から渡した形と門の型で違う"
            ));
        }
    }
    report_all(failures);
}

/// `MissingItem` の通し番号（網羅 match = 足すとここがコンパイルで落ちる）
fn missing_item_index(m: &MissingItem) -> usize {
    match m {
        MissingItem::CliNotFound => 0,
        MissingItem::DaemonNotRunning => 1,
        MissingItem::NotLoggedIn => 2,
        MissingItem::BackendNotRunning(_) => 3,
        MissingItem::HttpsNotEnabled => 4,
    }
}

/// Tailscale の不足項目の 1 行は、対話の setup・setup の手順の値（`describe()` = 日本語のまま）と、子の起動前の
/// 断りの中（`describe_in` = 親の表示言語）の両方に出る
#[test]
fn tailscaleの不足項目は日英を持ち日本語は2365より前と同じ() {
    let table: Vec<(MissingItem, &str)> = vec![
        (
            MissingItem::CliNotFound,
            "Tailscale が未導入（App Store 版アプリ または brew install tailscale）",
        ),
        (
            MissingItem::DaemonNotRunning,
            "Tailscale デーモンが起動していない（アプリを起動するか tailscaled を起動）",
        ),
        (
            MissingItem::NotLoggedIn,
            "Tailscale にログインしていない（tailscale up でブラウザ認証）",
        ),
        (
            MissingItem::BackendNotRunning("Stopped".into()),
            "Tailscale の接続が有効でない（状態: Stopped。tailscale up で再接続）",
        ),
        (
            MissingItem::HttpsNotEnabled,
            "tailnet の HTTPS 証明書が未有効\
             （https://login.tailscale.com/admin/dns で MagicDNS と HTTPS Certificates を有効化）",
        ),
    ];
    covers_every(
        &table.iter().map(|(m, _)| m.clone()).collect::<Vec<_>>(),
        missing_item_index,
        5,
        "MissingItem",
    );
    let mut failures = Vec::new();
    for (m, old) in &table {
        let debug = format!("{m:?}");
        let at = |lang| {
            where_written(
                TAILSCALE_SRC,
                TAILSCALE_PATH,
                "impl MissingItem {",
                &debug,
                lang,
            )
        };
        let (ja, en) = (m.describe_in(Lang::Ja), m.describe_in(Lang::En));
        check_setup_row(&mut failures, &debug, &at, old, &ja, &en);
        if m.describe() != ja {
            failures.push(format!(
                "{}: {debug}: describe() が日本語の腕と違う",
                at(Lang::Ja)
            ));
        }
    }
    report_all(failures);
}

/// GUI 起動時の自動復帰（`remote_panel.rs`）は、断りを記録（persist.log・`last_autostart.detail`）へは日本語
/// （`into_ja`）、画面（`start_error`・通知）へは表示言語（`to_string`）で載せる（#2365 の続き。記録の文は
/// `tako remote status` の JSON の値 = 日英で変えない）
const REMOTE_PANEL_PATH: &str = "crates/tako-app/src/remote_panel.rs";

fn autostart_record_violations(panel: &str) -> Vec<String> {
    let mut out = Vec::new();
    let Some(at) = panel.find("RequestOrigin::Autostart") else {
        return vec![format!("{REMOTE_PANEL_PATH}:0 — 自動復帰の起動（`RequestOrigin::Autostart`）が無い（走査の空振り）")];
    };
    let line = panel[..at].lines().count();
    let window: String = panel[at..].lines().take(90).collect::<Vec<_>>().join("\n");
    if !window.contains("Err(refusal) => (refusal.clone().into_ja(), refusal.to_string())") {
        out.push(format!(
            "{REMOTE_PANEL_PATH}:{line} — 自動復帰の断りを記録には日本語（`into_ja`）・画面には表示言語（`to_string`）で\
             分けていない。英語表示の GUI で persist.log と `last_autostart.detail`（status の JSON の値）が英語になる（#2365）"
        ));
    }
    for (needle, what) in [
        ("LastAutostart::failed(", "諦めた記録"),
        ("log_attempt_failure(", "再試行の記録"),
    ] {
        if !window.contains(needle) {
            out.push(format!(
                "{REMOTE_PANEL_PATH}:{line} — {what}（`{needle}`）が見つからない（走査の空振り）"
            ));
        }
    }
    if !window.contains("start_error = Some(shown.clone())") {
        out.push(format!(
            "{REMOTE_PANEL_PATH}:{line} — 諦めたときに画面へ出す断りが表示言語の文（`shown`）でない（#2365）"
        ));
    }
    out
}

#[test]
fn 自動復帰の記録は日本語のまま画面は表示言語() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../")
        .join(REMOTE_PANEL_PATH);
    let panel = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{} を読めない: {e}", path.display()));
    let found = autostart_record_violations(&panel);
    assert!(found.is_empty(), "{}", found.join("\n"));
    // 注入: 記録まで表示言語の文で残す形は名指す
    let injected = panel.replacen(
        "Err(refusal) => (refusal.clone().into_ja(), refusal.to_string())",
        "Err(refusal) => (refusal.to_string(), refusal.to_string())",
        1,
    );
    assert_ne!(injected, panel, "注入の対象が無い");
    assert!(
        !autostart_record_violations(&injected).is_empty(),
        "記録を表示言語で残す形を名指しできていない"
    );
}
