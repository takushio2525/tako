# conventions.md — 規約（命名・エラー・ログ）

> 仕様策定フェーズの最小版。コード着手（Phase 0〜1）で実態に合わせて拡充する。

## 命名規則（Rust 標準に従う）

| 対象 | 規則 | 例 |
|---|---|---|
| クレート | kebab-case、`tako-` 接頭辞 | `tako-core`, `tako-cli` |
| モジュール / 関数 / ファイル | snake_case | `pane_tree.rs`, `split_pane()` |
| 型 / trait | PascalCase | `PaneTree`, `TerminalSession` |
| 定数 | SCREAMING_SNAKE_CASE | `DEFAULT_SCROLLBACK` |
| 環境変数 | `TAKO_` 接頭辞 | `TAKO_PANE_ID` |
| CLI サブコマンド | 小文字 1 単語 | `tako split` |
| MCP ツール | `tako_` 接頭辞 + snake_case | `tako_split_pane` |

## エラーハンドリング

- ライブラリクレート（core / control）: `thiserror` で型付きエラー、`Result` を返す
- バイナリ（app / cli）: 境界で `anyhow` 可
- `unwrap()` / `expect()` は「論理的に到達不能」な場合のみ。理由をコメントに書く

## ログ

- `tracing` クレート。レベル: `debug` / `info` / `warn` / `error`
- **ペイン内容・送信テキスト・`TAKO_TOKEN` をログに書かない**（ユーザーの入力・秘密情報を含むため）
- **設定・データファイルの値も書かない**: 読めない理由は serde の素の文言を使わず
  `tako_core::load_issue::{json_error_reason, yaml_error_reason}`（種類と行・列）で組む
  （個人ルールや鍵らしき値が混じる。#2230。下の「読めない理由にファイルの中身を載せない」）

## フォーマット / Lint

- `cargo fmt`（rustfmt デフォルト）+ `cargo clippy -- -D warnings` を CI で強制

## ドキュメント

- 仕様書は `.agent/`（日本語）。コードコメントも日本語
- 仕様変更時は該当する `.agent/*.md` を**同一コミット**で更新する
- **Markdown の表のセルに書く `|` は `\|` にする（コードスパンの中でも）**（Issue #2051）。GFM は
  inline より先に行を `|` で割るので、`` `tako mouse [on|off]` `` のままだとセルがはみ出し、
  GitHub・docs サイト・tako のプレビューのどれもがはみ出した分を描かない。列が足りない行は空セル
  （`|  |`）で揃える。番犬 `crates/tako-control/tests/issue2051_md_table_columns_watchdog.rs` が
  リポジトリの全 md（`fixtures/` を除く）を見て `file:line` で落とす
- 公開サイト（`docs/`）のアクセス解析タグは `docs/astro.config.mjs` の Starlight `head` に
  置き、**ID はファイル冒頭の定数 1 か所**（`GA_MEASUREMENT_ID` / `ADSENSE_PUBLISHER_ID`）で持つ。
  GA4 は `takushio2525.com` 一族で 1 プロパティを共有し、AdSense は所有権確認の meta だけ
  （広告は出さないので `adsbygoogle.js` は入れない。`ads.txt` はルートドメイン側に 1 つで足りる）
- **Cookie 同意（Consent Mode v2）は takushio2525.com 一族で 1 実装を共有する**（Issue #1639）。
  docs 側が持つのは 2 つだけ: Starlight `head` の
  `https://takushio2525.com/consent/consent.js` 1 本（**`data-ga-id` に `GA_MEASUREMENT_ID`・
  `async` なし**。basic 型 = Issue #1855）と、フッター（`docs/src/components/FooterLegal.astro`）の
  プライバシーポリシーと「Cookie 設定」。gtag.js は consent.js が地域と同意を見て自分で差し込む
  （EEA・英国・スイス・国が不明なら同意まで読まない）ので、**gtag.js の script・inline の
  `gtag('config', …)`・保険の `consent default` を head に置かない**（置くと二重に計測され、
  EEA でも同意の前に Google へ送られる）。バナー本体・国判定・ポリシー本文・組み込み手順は
  ハブ側（takushio2525.com リポの `.agent/consent-integration.md`）が正本なので docs には置かない。
  フッターのリンクは**素の `<a>`** で書く（consent.js が document の click を拾って
  `preventDefault()` するため、フレームワークのリンク部品だと遷移が先に走る）

## UI 文字列の i18n（Issue #435）

UI 表示言語は日英切替（既定 = OS ロケール、`tako lang` / MCP `tako_lang` /
パレット「表示言語を切替」で手動切替）。実装規約:

- **新機能の UI 文字列は必ず日英両方を用意する**。GUI に描画する文章を render コードへ
  直書きせず、`crates/tako-app/src/ui_text/` の機能別モジュールに
  `pub fn key() -> &'static str { tr!("日本語", "English") }` で追加する
  （動的文言は `tr!(format!(..), format!(..))` で `String` を返す。選ばれた側だけ評価される）
- 関数名がロケールキー（例: `sleep_guard::chip_active` → キー `sleep_guard.chip_active`）。
  モジュールの `catalog_has_both_languages_and_no_emoji` テストに新文字列を追加する
  （非空・絵文字なし・英語側に日本語が残っていないことを機械検査）
- **メニュー名・項目名に `/` を入れない**（日英とも。#1820）。`tako menu invoke` / MCP
  `tako_menu` のパス区切りが `/` なので、含めた項目は AI から名指しできない（「ライト / ダークを
  切替」が実際に invoke できなかった）。2 つを並べるときは「・」で書く。番犬は
  `app_menu_tests::メニューの名前にパス区切りが無い`（両 OS の文言を file:line で名指し）と
  `全項目がtako_menu_invokeで名指しできる`（実メニューの全項目を日英で `resolve_menu_item` へ通す）
- **パレットの固定コマンドの表記はメニューを正とする**（日英とも。#1830 / #2322）。同じ操作の
  メニュー項目があるなら、そのラベル（末尾の「…」を除く）か、その後ろに括弧の補足を 1 つ足した形
  （「表示モードを切替（かんたん・ターミナル）」）にし、2 つを並べるときは `/` ではなく「・」/「, 」で書く。
  固定コマンド（`main.rs` の `PALETTE_COMMANDS`）を足したら、`app_menu_tests` の対の表
  （`palette_menu_twins`）か、理由つきの例外の表（`PALETTE_WITHOUT_MENU_TWIN`）のどちらかへ載せる。
  番犬は `パレットの固定コマンドはメニューの対か例外に分類されている` /
  `パレットの項目はメニューと同じ表記` / `パレットの項目名は空でなくスラッシュを使わない` /
  `パレットの項目は旧来の打ち方で引ける`（食い違いは `ui_text/palette.rs` の行で名指す）。
  ui_text の外でメニューの項目名を写す案内（tako-core の `next_step`）は
  `表示モードの案内はメニューの項目名をそのまま書く`、docs のパレットの再現と地の文の
  「表示モードを…」は `crates/tako-control/tests/issue2322_palette_docs_watchdog.rs`
  （ui_text のソースを読む形。docs だけの PR でも `docs-watchdogs` が拾う = #2084）が見る
- **パレットの項目の表記を変えたら、旧表記の全文を検索だけに効く別名へ足す**（#2340）。パレットは
  打って探す道具なので、表記を揃えるたびに覚えた語（「切り替え」「view」「ライト/ダーク」）で
  引けなくなるのは後退になる。別名は `ui_text::palette::cmd_aliases`（表示言語ごと。**表示はしない**）で、
  絞り込み（`PaletteItem::matches`）はラベルか別名のどちらかに当たれば残す（候補は 1 件のまま）。
  旧表記の全文を置くのは、部分一致なので旧表記で引けていた打ち方（頭から打ちかけた
  「表示モードを切り」も）がすべてそのまま引けるから。別名は旧来の語を戻すためだけにあり、
  思いつきで増やさない: `app_menu_tests` の `PALETTE_OLD_LABELS` に (id, 言語, 外れた Issue と PR,
  旧表記, 旧表記でだけ引けていた打ち方) を足す。番犬は `パレットの別名は外れた旧表記の表と一致する`
  （表にあるのに別名が無い・根拠の無い別名）/ `パレットの別名は空でなくラベルとほかの別名に含まれない`
  （ラベルに含まれる別名は余計）/ `パレットの項目は表記を揃える前の打ち方でも引ける` /
  `パレットの絞り込みは別名とラベルの両方に当たっても1件だけ出す`（食い違いは
  `ui_text/palette.rs` の `cmd_aliases` の行で名指す）。メニューの名前・`tako menu invoke` の
  解決は別名を持たない（表記の正本はメニューのまま）
- **右パネルのビューを足したら、表示メニューの「パネル」とパレットの入口を足すか、置かない理由を
  書く**（#2341）。ビューの語彙の正本は `PanelViewWire::VALUES` で CLI / MCP は追従するが、
  メニューとパレットは手で足すので、tasks（#1450）と usage（#2203）はパレットにだけ入って
  メニューから辿れなかった。表は `app_menu_tests` の `PANEL_VIEW_ENTRIES`（ビューの値, メニューの
  アクション名か理由, パレットの id か理由。並びは `VALUES` の順）で、メニューの項目名は
  「X ビュー」（英語 "X View"）。番犬は `右パネルのビューはメニューとパレットの入口か理由に載っている`
  （値を足して表に無いと `VALUES` の行で名指す）/ `メニューのパネルの項目はビューの表と同じ並びで
  そのビューを開く`（日英の実メニューと `on_action` の `toggle_panel_view`）/
  `パレットのパネルの項目はビューの表と同じ並びでそのビューを開く`
- **対象は「画面に描画される文字列」のみ**。診断ログ（eprintln / persist.log）・
  dispatch / CLI / MCP のエラーメッセージ・AI へのプロンプトは対象外（現状維持 = 日本語可）
- **例外: dispatch の断りの前置き（`DispatchError` の表示）は表示言語に従う**（#1762）。
  CLI / MCP の応答文はその表示そのものなので、前置きを日本語で固定すると表示言語で書かれた
  理由の文と混ざる（英語表示の「無効なパラメータ: Invalid color value: …」）。日英の対は
  `DispatchError::text_in` の (バリアント, 言語) の網羅 match 1 か所で、`Display` は
  `i18n::lang()` でそこを引く（バリアントを足したら日英の両方を書く。番犬は
  `crates/tako-control/tests/issue1762_dispatch_error_lang.rs`）。理由の文の日英化は作る側の任意のまま。
  GUI を経由せず CLI が dispatch を直呼びする枝は表示言語を初期化していないことがあるので、
  断りは `to_string()` ではなく `local_dispatch_err`（tako-cli）で文字列にする。断りの文から
  「見つからない」を読む呼び手（リモートの 404 への寄せ）は `DispatchError::says_not_found` を通す
- 同じ形を **tako-core の `PaneTreeError` / `WorkspaceError`**（dispatch が `op_err` で理由の文に
  そのまま載せる）と、**dispatch へ届く前のペイン未指定の断り**（CLI の `--pane` も
  TAKO_PANE_ID も無い・MCP の `pane` も呼び出し元も無い）にも広げた（#2358）。前者は各型の
  `text_in`、後者は口ごとに文が違うので `tako_control::NoTargetPaneAt::{Cli, Mcp}::text_in` が
  日英の対の 1 か所。CLI は手元で `peek_lang_setting().resolve()` を引き、MCP は
  `i18n::lang()`。番犬は同じ `issue1762_dispatch_error_lang.rs`
- さらに **dispatch と前段（CLI / MCP の引数の組み立て）が自分で組む理由の文**と
  **`orchestrator layout` の値の断り**にも広げた（#2365。利用者が目にする頻度の高いものから。
  残りは #2365 の続き）。日英の対は `tako_control::Reason::text_in`（引数の不足・型・未知の
  パラメータ・不明なツール・「見つからない」系・プレビューペインの種別・パスの存在・git・CLI の
  前段）と `tako_core::LayoutParamError::text_in` の 1 か所ずつ。dispatch は
  `Reason::X.invalid()` / `.operation()` で `InvalidParams` / `Operation` に載せる。理由の文は
  **組んだ時点の表示言語**で文字列になるので、GUI を経由せず dispatch を直呼びする CLI の枝は
  呼ぶ前に `init_local_lang()`（tako-cli）で表示言語を決め、CLI の前段の断りは `front_err`
  （同じ解決）で文字列にする。MCP の stdio ブリッジは前段の断りを自分で組むので、呼び出し元
  ペインの有無に依らず起動時に設定から表示言語を決める（#2358 は呼び出し元が無いときだけだった）。
  「見つからない」系は英語にも ` not found` を含め（`says_not_found` の当たり方を日英でそろえる）、
  ダイアログ不在の読み（リモートの承認応答の 409）は `Reason::says_no_choice_dialog` を通す。
  番犬は同じ `issue1762_dispatch_error_lang.rs`（落ちたら日英の対を書いた行を `file:line` で名指す）
- #2365 の 2 本目で、**dispatch が理由の文へそのまま載せる tako-core のエラー型**も同じ形にした:
  `TextEditError` / `RangeEditError` / `ChangesError` / `LineOpError`（編集）・`SessionError`・
  `RunnerError`・`CommandCardError`・`BackendError`（と `InvalidSessionReason`）・LSP の答えの読みの
  `lsp::format::ParseError` / `lsp::rename::ParseError`。各型の `text_in` が日英の対の 1 か所で、
  `thiserror` の `#[error]` は使わない（`Display` は `i18n::lang()` で `text_in` を引き、
  `source` は手で書く）。作り手が日本語の文を値で渡していたもの（読み取り専用の保存・読み直せない
  中身・器の名前の理由）は文ではなく**バリアントで渡す**（`TextEditError::ReadOnly` /
  `NotEditable` / `InvalidSessionReason`）。カードの「まだ実行中」（リモートの 409 寄せ）は
  `CommandCardError::says_still_running` で日英どちらにも当てる（目印は `still_running_mark(lang)`）。
  `BackendError::Unsupported` / `Operation` は作り手が組んだ文をそのまま出す（器の CLI の文の
  日英は #2365 の続き）。番犬は同じ `issue1762_dispatch_error_lang.rs`（後半の節）
- #2365 の 3 本目で、**保存の断りに添える抜け方の案内**（`Reason::RecoveryHint`。旧
  `dispatch::preview_recovery_hint`）と、それを添える 2 つの断り（dispatch の保存 =
  `Reason::SaveRefused`・GUI の `set_preview` の差し替え = `Reason::UnsavedBlocksOpen`）、
  dispatch の個別の文のうち**プレビュー・編集・ファイル操作・ペイン / タブ操作の断り**を `Reason` へ
  足した。案内を文字列で後から括弧に入れると「英語の断り + 日本語の案内」が混ざるので、
  **添える側ごとバリアントにする**（括弧も表示言語で変わる）。同じ形の文は鍵の名前を
  `&'static str` で渡す 1 つのバリアントへ寄せる（`InvalidValue` = `<key> が不正: …` /
  `CannotCombine` = `<a> と <b> は同時に指定できない` / `ExactlyOneOf` / `AtLeastOneOf` /
  `OneOfRequired` / `NotOneOf`）。移動・コピーの断り（`tako_core::file_move::MoveRefusal` /
  `file_copy::CopyRefusal` と、それを包む「移動できない」「コピーできない」「N 件すべてできなかった」）は
  **理由ごと**続きで移した（下の項。包みだけ移すと英語の包み + 日本語の理由に混ざる）
- #2365 の続きで、**`tako mod ui` の断り（`tako_core::claude_mod_ui` の UiError 一式）**も同じ形にした。
  1 つの断りが理由・使える値・枠（「ui.json は書いていない」「使える値:」）からなるので、半分だけ
  移すと日英が混ざる = **1 本で移す**: 理由は `UiReason`、使える値は `Allowed`（語彙の語・id は日英で
  同じ `Word`、範囲の `a〜z` / `0〜9` / `1〜8 の番号` は言語ごと）、形の問題は `UiProblem`、書き込みの
  断りは `UpdateError` / `SaveRefusal`。どれも `text_in` の網羅 match で、`UiError::text_in` が
  3 つを同じ言語でそろえて組む（`message()` / `Display` は `i18n::lang()`）。tako-control の
  `RunError` は型を持つ（`Invalid(UiError)` / `Refused(UpdateError)` / `Lock`）。
  **言語を固定する口**: setup（`--answers` の検証・`run_setup_stage`・`--review` の対話）は枠が
  日本語なので `text_in(Lang::Ja)`（`--answers` の読み取りの段 = 符号化と空の断り
  `SetupRefusal::AnswersUnreadable` / `AnswersEmpty` は #2789 から表示言語）、persist.log の記録（と重複除けの鍵）・`tako migrate` の
  `validate_text` も日本語。`tako mod ui` の成功の応答の枠（`applies_to` / `note` / `choices` の説明・
  `hotkey`）・CLI の人向けの表示（`print_mod_ui`）・引数の読み方の断り（`cli_request` =
  `CliRequestError`）・置き場の断り（`default_path` = `UiText::NoDataDir`）・排他の断り
  （`RunError::Lock` = `config_io::LockError`）は #2365 の続きで表示言語へ移した（枠の文は
  `tako_core::claude_mod_ui::UiText`、語彙の説明は各型の `describe_in`）。枠と一緒に `problems` も
  表示言語で載せる。setup の対話（`review_mod_ui`）は枠が日本語なので `describe_in(Lang::Ja)`。
  `config_io::lock_exclusive` はほかの呼び手が日本語の枠へ載せるので日本語のまま返し、型で受けたい
  呼び手は `lock_exclusive_typed`。
  番犬は同じ `issue1762_dispatch_error_lang.rs`（末尾の節。実経路 `claude_mod_ui::run` の断りで
  英語表示に日本語が 1 字も無いことも見る）
- #2365 の続きで、**`tako mod`（status / on / off / band on|off / install / uninstall）の応答と CLI の表示**も
  移した。band の応答は status の応答そのものに `applies_to` を足した形なので、同じ応答に載る文を 1 本で
  移す: 注入しない理由 `OffReason`・報告の無い理由 `NoReportCause`・展開の失敗 `InstallError`（tako-core の
  `claude_mod`）、skills の衝突 `Conflict`・置かない理由 `Blocked`・書き込みの番人の断り `WriteRefused`
  （`claude_mod_install`）、置き場が決まらない断り `paths::NoDataDir`（mod の展開・mod の UI 設定・usage の
  3 か所が引く 1 本）、枠と CLI の表示 `tako_control::claude_mod::text::ModText`。理由は文字列ではなく
  値で持つ（`OffReason::NameConflict` は衝突そのもの・`Blocked::Refused` は `WriteRefused`）= 応答を
  組むときの言語で引く。**言語を固定する口**: 応答の組み立て（`status_ctx(host, lang)` /
  `claude_mod_install::status_json(…, lang)`）は言語を引数で受け、`tako mod` の段は表示言語、
  枠が日本語の `tako check-health`（dispatch の `collect_check_health_ctx` と CLI の
  `print_check_health_mod`）は日本語を渡す。setup の行・persist.log・GUI の stderr の診断も日本語。
  CLI の表示の行は `text::status_lines` / `skills_lines` の 1 本（CLI は出力だけ）で、枠の言語は
  `settings::peek_lang_setting()`。番犬は同じ `issue1762_dispatch_error_lang.rs`（末尾の節）、実経路は
  `tests/issue2365_mod_band_lang.rs`（GUI 無しのホストへ `claude_mod::run` を渡し、英語表示の応答と断りに
  日本語が 1 字も無いことを見る。修正前の木でもそのままコンパイルできる口だけで書いてある = A/B に使える）。
  mod の報告を受ける `report` の断り・skills の書き込みの失敗の文（`write_copy` ほか）は日本語のまま
- #2365 の続きで、**ファイルの移動・コピーの断り**を理由ごと移した: 理由は tako-core の
  `MoveRefusal::text_in` / `CopyRefusal::text_in`（`reason()` / `Display` は `i18n::lang()`）、包みは
  dispatch の `Reason::MoveRefused` / `CopyRefused`（「移動できない」「コピーできない」）と、全部断られた
  ときに並べる `Reason::AllFailed`（N 件すべてできなかった）/ `PasteAllFailed`（貼り付けできない
  （N 件すべて））。包みは理由を**値で持って同じ言語で引く**（文字列で受けると作った時点の言語に固まる）。
  `Io(String)` の中身は OS のエラー文だけにする（tako が書く文を入れると英語表示に日本語が残る）ので、
  旧 `Io` に入れていた「コピーの途中で見つからなくなった」「コピーが走らなかった」は `CopyRefusal::Vanished` /
  `NotRun` にした（表示は旧 `Io` の形のまま・分類 `slug` は `io` のまま）。文言で判定する呼び手
  （GUI の `is_copy_cancelled`・visual-test・単体テスト・検証スクリプト）は日英どちらの形とも突き合わせる。
  番犬は同じ `issue1762_dispatch_error_lang.rs`（tako-core のエラー型の節 + 包みと理由の全組み合わせ）、
  実経路は `tests/issue2365_move_copy_lang.rs`（GUI 無しのホストへ dispatch を渡し、移動・コピー・
  まとめた操作・貼り付けの断りで英語表示に日本語が 1 字も無いことと日本語の旧文とのバイト一致を見る）
- #2365 の続きで、**action で操作を選ぶツールの断り**（`tako_theme` / `tako_lang` / `tako_task_gate` …の
  不明な action・不明な値・`<操作> には <鍵> が必要`）と、それらのツールが共有する設定の保存・置き場の
  断りを `Reason` へ移した: `UnknownValue`（`不明な <鍵>: "<値>"（… のいずれか）`）/ `UnknownActionPlain` /
  `UnknownActionListed` / `UnfamiliarAction`（旧形の言い回しの違い 3 つ）/ `UnknownLidPowerCondition` /
  `ActionNeeds` / `ActionNeedsHint` / `SaveSettingsFailed` / `DataDirUnresolved` と、案内に言葉を含む 3 つ
  （`ThemeSetNeedsMode` / `ShortcutAddNeedsPath` / `ShortcutRemoveNeedsPath`）、`tako_theme` の残り 4 つ。
  呼び手は鍵の名前と候補を**値で渡す**（候補・形の案内は ASCII だけ。言葉が要る案内はバリアントにする）。
  候補に意味を添える `PowerCondition::values_hint` は MCP カタログの説明に載るので日本語のままにし、
  断りは `values_hint_in(lang)` で表示言語の意味を添える。番犬は同じ `issue1762_dispatch_error_lang.rs`
  （`Reason` の表 + 末尾の節が dispatch のソースを読み、旧形の日本語の固定文の書き足しと、呼び手が渡す候補・
  案内の日本語を `file:line` で名指す）、実経路は `tests/issue2365_action_reasons_lang.rs`（GUI 無しの
  ホストへ IPC と同じ形の要求を渡し、68 ケースで英語表示に日本語が無いことと日本語の旧文との一致を見る）
- #2365 の続きで、**MCP の前段**（`mcp/request.rs` の引数の組み立て・`mcp/mod.rs` の未対応のメソッド・
  `mcp/http.rs` と stdio ブリッジの「JSON として解釈できない」）と **CLI の前段**（`tako-cli` の
  `build_request` とそれが呼ぶ補助 = 位置・範囲の綴り・標準入力・`tako mod` の引数・`file move|copy` の
  引数と終わりの行・`--env`）の断りを `Reason` へ移した（48 種）。既存の形で書ける文は既存のバリアントへ
  寄せる（`action が不正` = `InvalidValue`・`<操作> には <鍵> が必要` = `ActionNeeds`・
  `pane か direction` = `ExactlyOneOf`・`action は … のどれか` = `NotOneOf`）。名前表を持つ文
  （編集の綴り・`tako_mod` の action・整形の範囲の鍵 `dispatch::LSP_FORMAT_RANGE_KEYS`）は表をバリアントの
  中で引く。`tako_panel` の view の候補の旧称の説明は MCP カタログの説明に載るので `values_hint()` は
  日本語のまま、断りは `PanelViewWire::values_hint_in(lang)`。MCP の前段は `Reason::…to_string()`
  （GUI の表示言語 / ブリッジが起動時に設定から決めた言語）、CLI の前段は `front_err`。番犬は同じ
  `issue1762_dispatch_error_lang.rs`（`Reason` の表 + 最後の節が前段のソースを読み、日本語の固定文の
  書き足しを `file:line` で名指す。走査の範囲は `FRONT_SCOPES`）、実経路は tako-cli の
  `tests/issue2365_front_lang.rs`（ビルドした `tako` を一時の data dir で叩き、CLI 19 + MCP 31 ケース（JSON-RPC の口 2 つを含む）で
  英語表示に日本語が無いことと日本語の旧文とのバイト一致を見る。`TAKO_2365_FRONT_BIN` で修正前の
  バイナリを叩ける = A/B）。文言で判定していた検証スクリプト（`test-reattach-1857.sh` /
  `test-claude-mod-1879.sh`）は日英どちらの形とも突き合わせる
- #2365 の続きで、**GUI へ繋ぐ口**（`tako-cli` の `ipc.rs` = tako の外・接続できない・応答しない・
  応答が返らない / 壊れている、`protocol::reply_timeout_message`、`tako master` / `tako solo` の起動失敗の
  包み `launch_failure_message`）と **dispatch が呼ぶ置き場**（`acceptance_gates` / `task_checkpoints` /
  `user_tasks` の読み取り・パース・書き出し・語彙・見つからない）の断りを `Reason` へ移した（24 種）。
  CLI は GUI へ送るだけの枝で表示言語のグローバルを決めないので、接続まわりの断りは
  `settings::client_lang()`（`peek_lang_setting` の解決を 1 プロセス 1 回だけ覚える。GUI は使わない）で
  `text_in` を引く。置き場の断りは `Reason::…to_string()`（GUI / ブリッジの表示言語）で、手元で置き場を
  開く `tako task gate` は `init_local_lang()` で先に決める。パースの理由は `load_issue::YamlReason`
  （種類と行・列だけ = #2230）を包みと同じ言語で引き、persist.log へ流れる `yaml_error_reason` は日本語の
  まま。tako-core の `TaskStore` の断りは `user_task::TaskRefusal`（同じ網羅 match の形）。置き場の
  ファイルの中身になる文（受け入れ条件の evidence・配送の理由 `UNRESOLVED_ORIGIN_REASON`）と master へ
  運ぶ返答の本文は断りではないので日本語のまま。番犬は同じ `issue1762_dispatch_error_lang.rs`
  （`Reason` の表 + 末尾の節が `CLIENT_STORE_SCOPES` の範囲のソースを読む）、実経路は tako-cli の
  `tests/issue2365_front_lang.rs` の後半（偽の GUI = 黙る・閉じる・壊れた行を返す受け口と、壊れた・読めない
  ゲートの置き場を CLI / MCP で叩く。`TAKO_2365_FRONT_BIN` で A/B）と tako-control の
  `tests/issue2365_store_lang.rs`（GUI 無しのホストへ todo / チェックポイント / ゲートの要求を渡す）
- #2365 の続きで、**全部の置き場が共有する書き出し**（`config_io` の 6 文）・**remote daemon が tako app へ
  繋ぐ口**（`remote.rs` の `AppIpcClient` の 9 行）・**置き場の口の「データディレクトリを解決できない」**
  （settings / discovery / layout の 5 か所）を移した。`config_io` は断りを `WriteError`（網羅 match）で持ち、
  **`String` を返す口（`atomic_write` / `atomic_write_with_backup` / `rotate_backups` / `lock_exclusive`）は
  日本語のまま**（persist.log と日本語の枠の呼び手 = sessions / orchestrator / setup ほかはそのまま使う）。
  表示言語に従う枠を持つ置き場（ゲート・チェックポイント・人がやること・実行設定）は型の口（`*_typed`）を
  呼んで `.to_string()` で返す（**1 つの断りの枠と中身の言語をそろえる**。枠が日本語のままの呼び手を型の口へ
  移すと逆に混ざるので、枠を移すときに一緒に移す）。データディレクトリの断りは 5 か所が
  `config_io::DataDirUnresolved` を `io::Error` に包み、`io::Error` の表示は日本語のまま（起動時の警告・
  persist.log・`tako persist` の診断）。利用者へ返す枠（`Reason::SaveSettingsFailed` = `Reason::settings_save_failed(&e)`・
  `tako run-default` の素の文・LSP の初期化オプションの `Note`）は `config_io::IoCause::of(&e)` で枠と同じ言語に
  引く。remote の口は内部で `Reason` を型のまま返し、文にするのは `roundtrip_detailed` の 1 か所（表示言語は
  ipc.rs と同じ `settings::client_lang()`）。9 行のうち日本語が ipc.rs と同じ 4 種（5 行）は同じバリアント、
  文言が違っていた 3 種（4 行。`tako app へ接続できない (…)` ほか）は日本語を修正前とそろえるため別のバリアント
  （`AppCannotConnect` / `AppRequestEncodeFailed` / `AppNoReply`。英語は同じ意味の文を引く）。
  番犬は同じ `issue1762_dispatch_error_lang.rs` の末尾の節（`WriteError` の表・置き場が日本語の口を呼んで
  いないか `TYPED_WRITE_SCOPES`・書き出し / 接続 / 置き場の口の日本語の固定文・データディレクトリの素の
  文字列・`settings::save(` の結果を `e.to_string()` で包む形）、実経路は `tests/issue2365_store_lang.rs` の
  書き出しのケース（ロック・世代バックアップの位置にフォルダ・書き込めないフォルダ）と `remote.rs` の単体
  テスト（実ソケットで繋がらない・答えない・壊れた行）
- #2365 の続きで、**dispatch の個別の断り**のうち利用者が目にする頻度の高い領域を移した（62 種）:
  選択肢ダイアログへの応答（`respond_via` / `resolve_choice_index` の断りと、`choice` を省いた下見の
  `hint` = `RespondHint`）とダイアログ表示中の送信の断り（`DialogBlocksSend`）、orchestrator（adopt・
  profiles copy / set・accounts add / remove・role の解決・report・spawn・引き継ぎファイル・引き継ぎ・
  worker レジストリ）、枠が日本語だった設定の保存（更新通知カード・ウェルカムバナー = `IoCause` で中身も
  同じ言語）、リモート閲覧のショートカット（理由は tako-core の `ShortcutError` の日英の対）、Web ビュー、
  メニュー、値の検証（limit-resume・panel・paste-guard・logs・auto_close・実行設定・tmux）。選択肢の一覧の
  切り詰めの印は `Reason::choice_labels(dialog, lang)` で表示言語のものを付ける。番号なしダイアログで確定を
  見送る理由（tako-core の `ConfirmBlock::note`）は日本語のまま persist.log と共有し、断りの英語は
  `Reason::UnnumberedDialogBlocked` の腕で引く。「見つかりません」系（メニュー・ショートカット）は日本語が
  「見つからない」を含まないので英語も ` not found` を含めない（`says_not_found` の当たり方を日英でそろえる）。
  GUI を経由せず dispatch を直呼びする CLI の枝（`tako orchestrator handoffs` / `tako remote shortcuts`）は
  `init_local_lang()` を先に呼ぶ（表示言語のグローバルの既定は英語）。番犬は同じ
  `issue1762_dispatch_error_lang.rs`（`Reason` の表 + 末尾の節 = 断りを全部移した関数 `DISPATCH_REASON_SCOPES`
  の日本語の固定文と、日本語の残る関数へ戻った旧文 `DISPATCH_MOVED_OLD_JA` を `file:line` で名指す）、
  実経路は `tests/issue2365_dispatch_reasons_lang.rs`（GUI 無しのホストへ IPC と同じ形の要求を渡し、
  応答は画面とキーを差し替えた `DialogAccess` を `respond_via` へ渡す）。persist.log・応答の注記
  （adopt の判断の注記・accounts の既定パスの警告）・check-health の診断は対象外（日本語のまま）
- #2365 の続きで、**dispatch の本体に残っていた断り**を移して仕上げた（59 種）: ジャンプ履歴の動かなかった
  `reason`、LSP（choice / column / limit / item の値・`tako lsp` の上書きとサーバ名）、ワークスペース横断検索、
  変更履歴の 1 行の展開、リモートフォルダ（`<key> が必要` = `KeyNeeded`）・config share・scrollback
  （器の注記は `reach::no_detached_capture_note_in(lang)` で枠と同じ言語）、コマンドカード（リモートの 404 寄せは
  `Reason::says_no_command_card` で日英を読む）・Code Runner、先取り（#1984）の答えが無かったときの
  「確かめられなかった」3 種、コンフリクト解消・tmux・動画・ウィンドウ・引き継ぎの起動フォルダ、ファイルツリー、
  supervisor・ledger・セッション再起動。**内部の取り違え**（利用者の入力では起きない = 呼び手の書き間違いでしか
  出ない）は `expect` / `unreachable!` と同じ扱いで日本語のまま残す: `run_staged` で走らせる 16 種・
  「〜の答えがまだ無い」7 種と「展開の準備ができなかった」・「〜が受けるのは〜だけ」と経路（via）の 6 種・
  「書き込みでない要求」2 種・非同期 run の開始・ボタンの中身・カードの登録直後・実行設定でない要求・
  resume コマンドの組み立て・`find_tab` 直後のタブ。ユーザータスクの配送の理由（置き場の中身）・setup 系
  （`setup_mcp` / `tako setup` の起動と answers）・`map_err` で素通しする他モジュールの文（`LINE_ONE_BASED`・
  `window_bounds` の理由ほか）も対象外。番犬は同じ節に足し、本体の範囲は単体テストの `mod` の始まりまで
  （途中の `#[cfg(test)] fn` で切れて後ろを見ていなかったのを直した）。実経路は
  `tests/issue2365_dispatch_rest_lang.rs`（unix。GUI 無しのホストへ IPC の受け口と同じ 3 段で要求を通す）
- #2365 の続きで、**dispatch が素通ししていた orchestrator の設定ファイルの断り**（projects.yaml / accounts.yaml /
  profiles の読み書き・プロファイル名と種別・エージェント名の検証・プロファイルの env / cwd / projects /
  master_agent / worker_agent・ctx_threshold の範囲）を `tako_control::orchestrator::ConfigError`（網羅 match）へ
  移した。`config_io` と同じく **`String` を返す従来の口（`ProjectsConfig::load` / `Profile::load` /
  `WorkerAgent::parse` ほか）は日本語のまま**（`tako master` / `tako solo` の起動の流れ・persist.log・
  `tako setup` はそのまま使う。自動生成の `ProfileGen` の理由はのちに型へ移した = 下の項）。断りを表示言語で返す dispatch の関数
  （`orchestrator projects` / `profiles` / `accounts`・adopt・引き継ぎ・spawn・コンフリクト解消）だけが
  型の口（`*_typed`）を呼び、`ConfigError::operation` / `invalid` で載せる（一覧の壊れたエントリの `error` も
  同じ言語）。「見つからない」系の英語は ` not found` を含む。setup 系（`setup models` / `setup_mcp` の
  エージェント名）は対象外（`ProfileGen` の理由と読めないプロファイルの warnings は下の #2256 の系統の節）。番犬は同じ
  `issue1762_dispatch_error_lang.rs` の末尾の節（`ConfigError` の表・型の口の本体の日本語の固定文
  `CONFIG_REFUSAL_SCOPES`・対象の dispatch の関数が日本語の口を呼んで断りに載せていないか
  `CONFIG_DISPATCH_SCOPES`）、実経路は `tests/issue2365_orchestrator_config_lang.rs`（unix。置き場を一時の場所へ
  向けて CLI / MCP と同じ dispatch の関数と、GUI 無しのホストへの spawn / adopt を日英で断らせる）
- #2365 の続きで、**GUI 側の口（ControlHost の実装）が組む断り**を `tako_control::HostRefusal`（網羅 match・
  48 種）へ移した。dispatch は `host.*` の `Err(String)` をそのまま載せるので、文の言語は GUI（tako-app の
  `impl *Host for TakoApp` と、口がそのまま委ねる補助 = プレビュー編集の `*_local`・貼り付けの確認・
  クリック・チャットのコピー・ファイルツリー・`EditState::open`・`search_jump`）が決める。GUI は
  `HostRefusal::…` を `?` / `.into()` で返し（`From<HostRefusal> for String` = 組んだその場の表示言語）、
  dispatch 側は変えない。dispatch に同じ文の型が既にあるもの（`プレビューペインではない: <id>` =
  `Reason::NotPreviewPane`・`ペイン <id> が見つからない` = `DispatchError::PaneNotFound`）はそちらを使う。
  設定の保存の中身は `config_io::IoCause::of(&e)` で枠と同じ言語。「見つからない」系（コミット・Web ビュー）は
  英語に ` not found` を含む。**中身が他モジュールの文の断りは枠だけ移さない**（混ざるため）: 更新の口
  （`update_apply` / `apply_zip` / `repair` = `update_checker::CheckError` ほか）・`remote_start` / `stop`
  （`remote.rs`）・tako-core の文（`open_plan` の行の丸め・`PreviewViewState::apply`・アウトライン・
  `preview_limit` の編集の断り・`mouse_forward`）・`webview.rs` の生成の理由は Issue #2365 の表の残り（更新の口と tako-core の文はのちに移した = 下の項）。
  番犬は同じ `issue1762_dispatch_error_lang.rs` の末尾の節（`HostRefusal` の表と、GUI のソースを読んで
  日本語の断りの書き足しを `file:line` で名指す `HOST_IMPL_SCOPES`。診断の出力 = `eprintln!` / persist.log と
  まだ移していない断片 `HOST_DEFERRED` は外し、断片がソースから消えたら表から外すよう落とす）
- #2365 の続きで、**会話のカタログ・会話の再開・端末ログの断り**（sessions.yaml の読み取り / パース・ID の
  前方一致・resume の組み立て = `resume_launch` と worker の MCP の設定ファイルの書き出し・`tako logs read`）を
  `tako_control::SessionRefusal`（網羅 match）へ、**OS の設定・統合の操作の断り**（フルディスクアクセス・
  残量下限・蓋閉じ継続の登録・シェル統合）を `tako_control::OsRefusal` と tako-core の
  `shell_integration::SiError` へ移した。形は `ConfigError` と同じで、**`String` を返す従来の口は日本語のまま**
  （persist.log・復元の内訳・`tako orchestrator resume`・CLI の `tako fda` / `sleep-guard` /
  `shell-integration` = GUI を通さない手元の処理で表示全体が日本語）。dispatch の `sessions list / show /
  resume / link`・`logs read`・会話を保った再起動（下見の `resume_error` と実行の書き出し）・`tako_fda` /
  `tako_sleep_guard` / `tako_shell_integration` だけが型の口（`*_typed`）を通す。`pane_log::read_tail` は
  OS のエラーを返し、文は呼び手（`SessionRefusal::LogUnreadable`）が組む。「見つからない」系
  （カタログ・会話の記録）の英語は ` not found` を含む。**蓋閉じ継続の解除と Battery の設定を開く口は
  中身が `platform::lid` / `os_integration` の文なので移していない**（それと一緒に移す = のちに移した。下の項）。`Ok` の文
  （手段の説明・削除不要）と resume の warnings は応答の注記なので対象外。番犬は同じ
  `issue1762_dispatch_error_lang.rs` の末尾の節（3 つの型の表・型の口の断りの組み立て = `Err(` / `.map_err(` /
  `.ok_or(` の中の日本語を名指す `SESSION_OS_REFUSAL_SCOPES`・dispatch が日本語の口を呼んでいないか
  `JA_SESSION_OS_CALLS`）、実経路は `tests/issue2365_sessions_os_lang.rs`（unix。カタログ・置き場を一時の
  場所へ向けて GUI 無しのホストへ dispatch を日英で通す。OS の設定を本当に変える操作は叩かない）
- #2365 の続きで、**更新の口**（CLI / MCP `tako update apply` / `apply-zip` / `repair` と GUI の更新画面）と、
  **tako-core の文を GUI がそのまま返していた 5 系統**・**変更履歴の取得の打ち切り**を移した。更新の口は枠
  （「更新チェックに失敗」「<チャンネル>の新しいバージョンが見つからない」）と中身（確認の失敗
  `update_checker::CheckError` = 中身も `NetworkCause` / `ParseCause` のバリアント・brew / zip / 再起動の断り・
  Windows の `installer_update::InstallerError`）を 1 本で `update_checker::UpdateRefusal`（網羅 match）へ寄せ、
  GUI の口は `update_checker::update_target(channel)?` を呼ぶだけ（枠の組み立てを main.rs に置かない）。
  成功の `message`（Homebrew / ZIP / インストーラー / 修復）は `UpdateNote`、`update check` の
  `rate_limit_note` と残り時間（旧 `ui_text::update::eta_*`）は言語を引数で受ける `rate_limit_note_in` /
  `reset_eta_in`。`perform_update` / `perform_update_zip` / `repair_brew` / `restart_app` は `String` を返す口の
  ままで、文は組んだその場の表示言語（型で受けるなら `repair_brew_typed`）。zip へ切り替える印
  `[zip-fallback-available]`（`ZIP_FALLBACK_MARK`）は日英で同じ。`bundle_install::replace_bundle_in_place` の文は
  枠を持たずにそのまま出す（`UpdateRefusal::BundleReplace`。日英は Issue #2365 の残り）。tako-core の 5 系統は
  `open_plan::PlanRefusal`（行・桁の 1 始まり = 旧 `LINE_ONE_BASED` / `COLUMN_ONE_BASED` の定数は消した・
  行を持たない種別）・`ViewRefusal`（ズーム / ページ / パン）・`OutlineRefusal`・`Truncation::edit_refusal_in`
  （`to_json_in` の `limit.message` も同じ文）・`mouse_forward::ClickRefusal`（渡さない理由・表せない座標・
  器へ問い合わせられない。どの文も理由の語を含む）で、各口は型で返し、`String` の口へは
  `From<_> for String`（その場の表示言語）で `?` のまま載る。dispatch の行・桁の検査と CLI の前段
  （`tako open --line 0`）も同じ `PlanRefusal`（CLI は `front_err` と同じ解決）。変更履歴の打ち切りは
  `git::HistoryTimedOut::text_in`（段の名前と上限の env は日英どちらにも入る）。文言で判定していた
  `scripts/test-changelog-expand-2150.sh`（H / M）と `scripts/test-open-line-1676.sh` は日英どちらの形とも
  突き合わせる。番犬は同じ `issue1762_dispatch_error_lang.rs` の末尾の節（tako-core の 6 型の表と、
  断りの組み立てに日本語の固定文を書き足していないかを見る `UPDATE_CORE_SCOPES`）と、更新の口の型の表は
  tako-app の `update_checker::tests::更新の口の断りは全バリアントが日英を持ち日本語は2365より前と一致`
- #2365 の続きで、**OS のシェルに委ねる操作**（Finder / エクスプローラーで表示・既定アプリ / 指定のアプリで
  開く・ゴミ箱へ移す = dispatch の `FileOpKind::Reveal` / `OpenDefault` / `OpenWith` / `Trash` とまとめたゴミ箱）と
  **蓋閉じ継続の解除**（`remove-lid-sleep`）・**System Settings の Battery を開く口**（`open-battery-settings`）を、
  枠と中身を一緒に移した。中身は `platform::os_integration::OsIntegrationError`（macOS の `open` / osascript /
  Finder への頼み = `platform::finder_reveal`・Windows の explorer / `ShellExecuteW` / `SHFileOperationW`・
  その他 unix の未対応。何をしようとしたかの `Launch`・未対応の操作の `OsFeature`・Windows の戻り値の説明
  `shell_execute_reason` / `shfileop_reason` も含めて**実装の `cfg` の外**に置く = macOS の単体テストで Windows の
  文の日英も検査できる）と `platform::lid::LidError`（記録の読み書き・解釈 = JSON の理由は tako-core の
  `load_issue::JsonReason`・Windows の電源プラン）。URL の検査の理由は tako-core の `UrlBlocked::text_in`
  （`as_str` / Display は日本語のまま = 診断ログ）。枠は `OsRefusal`（`SudoersRemoveFailed` /
  `LidTeardownFailed` / `BatterySettingsUnopenable` / `BatterySettingsMacOnly`、ファイル操作は枠を持たず中身を
  そのまま載せる `Integration`）。**`String` を返す従来の口（`os_integration::reveal` / `open_default` /
  `open_with` / `move_to_trash` / `open_url` ほか・`lid::set_stay_awake` / `clear_residual`・
  `sleep_guard::teardown_lid_control` / `remove_sudoers` / `open_battery_settings`）は日本語のまま**（GUI の UI・
  CLI の手元の処理・persist.log はそのまま使う）。dispatch だけが型の口（`*_typed`）を通す。URL を開く口は
  検査（`guarded_url`）を型の口の本体に置き、`String` の口は型の口へ委ねるだけ（#1376 の番犬が両方を見る）。
  「パスが存在しない」は `Reason::PathNotFound` と同じ文（英語も同じ）、Windows の「見つからない」系
  （`ShellExecuteW` の 2 / 3 / 32・`SHFileOperationW` の 0x402）の英語は ` not found` を含む。`Ok` の文
  （解除の結果・sudoers 未登録・Battery を開いた）と残留復元を飛ばす理由（`should_clear_residual` = 診断ログ）は
  対象外。番犬は同じ `issue1762_dispatch_error_lang.rs` の末尾の節（`OsIntegrationError` / `LidError` /
  `Launch` / `OsFeature` / `UrlBlocked` / `JsonProblem` と戻り値の説明の表・`os_integration.rs` /
  `finder_reveal.rs` / `lid.rs` の断りの組み立ての日本語の固定文・`JA_SESSION_OS_CALLS` に dispatch が
  呼んではいけない日本語の口を 6 つ足した）、実経路は `tests/issue2365_os_integration_lang.rs`（macOS。`PATH` を
  空の dir・Finder の記録先を無い dir・ゴミ箱の代わりの置き場を無い dir へ向けた注入で断らせ、GUI 無しの
  ホストへ dispatch を日英で通す。最初に「無いアプリ名で開く」で注入が効いたことを確かめてから先へ進む。
  蓋閉じ継続の解除は sudoers の登録の有無で経路が変わるので叩かない）
- #2365 の続きで、**dispatch の setup 系の断り**（MCP の `tako_setup_mcp` / `tako_setup` / `tako_setup_changes` /
  `tako_agents_sync_rules` / `tako_setup_deps` / `tako_setup_models` / `tako_setup_bootstrap` の系統名・status・
  handoff、設定画面の MCP 登録・同期）を、dispatch 自身の文（claude への MCP 登録 = `setup_mcp_via_cli` /
  `setup_mcp_direct`・子の `tako setup` の起動と完了待ち・answers）と中身の口の文（`setup::SetupAnswers::validate` /
  `load_config` / changes.yaml・`agents_sync`・`setup_deps::install` と導入器・`setup_bootstrap` の系統名とホーム）を
  一緒に `tako_control::SetupRefusal`（40 種・網羅 match）へ移した。codex / agy への MCP 登録の断りは
  `agent_mcp::AgentMcpError::text_in`（Display は表示言語）、エージェント名は orchestrator の `ConfigError`
  （`WorkerAgent::parse_typed`・プロファイルの `resolve_*_agent_typed`）。**`String` を返す従来の口は日本語のまま**
  （CLI の `tako setup` / `tako setup bootstrap` / `tako setup deps` / `tako agents sync-rules` は枠が日本語の手元の
  処理 = FR-2.42.21。`dispatch::setup_mcp` も CLI の `tako setup` が使うので日本語の口のまま・dispatch は
  `setup_mcp_typed`）。CLI の `tako setup` は `AgentMcpError` を `text_in(Lang::Ja)` で引く。CLI の `tako setup-mcp` は
  dispatch の `setup_mcp_agents` を手元で呼ぶので、先に `init_local_lang()` を呼ぶ（呼ばないと日本語表示の人へ
  理由だけ英語 = 静的既定）。子の `tako setup` の出力（`SetupFailed` の中身）は setup の枠なので日本語のまま
  （外部コマンドの出力と同じ扱い）。「見つかりません」系（正本ファイル・導入後のコマンド）は日本語が
  「見つからない」を含まないので英語も ` not found` を含めない（`CliNotFound` は含める）。`Ok` の文（依存の
  `skipped` の detail・子の打ち切りの `note`・同期の未設定の `message`）は対象外。番犬は同じ
  `issue1762_dispatch_error_lang.rs` の末尾の節（2 つの型の表・「見つからない」の読みが日英で同じ・型の口の本体の
  断りの組み立ての日本語の固定文 `SETUP_REFUSAL_SCOPES`・dispatch の setup 系の分岐が日本語の口を呼んでいないか
  `JA_SETUP_CALLS`）、実経路は `tests/issue2365_setup_lang.rs`（unix。`HOME` / data dir / orchestrator dir を一時へ・
  `PATH` を空・`SHELL` を `/usr/bin/false` にして claude / codex / agy / brew を引けなくし（引けたら止まる）、壊れた
  `~/.claude.json` / フォルダの `~/.claude.json` / 壊れた config.yaml / 無い・空の正本 / `HOME` を外す注入で断らせ、
  GUI 無しのホストへ dispatch を日英で通す。answers が通る形は叩かない = 子の `tako setup` を起こさない）
- #2365 の続きで、**`tako_setup_bootstrap` の install / path / undo-path の断り**を中身ごと移した: インストーラの
  取得と実行（`install_for_typed` → `fetch_installer` / `run_installer`。セルフテスト中・代行できない環境・取得手段が
  無い / 起動できない・取得の失敗（取得手段の stderr か終了コードを `FetchDetail` で添える）・中身がインストーラでない・
  終了コード 137 / 128 以上 / その他・入ったのに引けない）と PATH 通し（`ensure_path_for_typed` / `undo_path_for_typed` →
  `ensure_dirs_on_path` / `ensure_user_path_dirs`。シェルの設定ファイルが分からない（表で見る。unix では #2550 から
  `$SHELL` が設定されていて種別の分からないシェルで届く = 実経路は `tests/issue2550_unknown_shell_path.rs`）・Windows のユーザー PATH へ書いても入らない）は `SetupRefusal` の 17 種、中身の tako-core の断りは `shell_profile::PathBlockError`（profile の PATH
  ブロック）・`tako_cli_path::LinkError`（tako CLI の symlink。Windows だけの「symlink を張れない」も `cfg` の外）・
  `platform::user_path::UserPathError`（Windows の PowerShell の起動・失敗・出力の解釈と、unix の非対応）で、
  `SetupRefusal` は包むだけ（`PathBlock` / `CliLink` / `UserPath`）。tako-core の口も `*_typed`（`ensure_dirs_on_path_in_typed` /
  `remove_from_profile_in_typed` / `ensure_link_typed` / `remove_link_typed` / `read_typed` / `write_typed` /
  `parse_read_output_typed`）を足し、**`String` を返す従来の口は日本語のまま**（CLI の `tako setup bootstrap` と
  `tako setup` の段・起動時の symlink の張り直し `repair_dangling`）。型の口の本体は tako-core の日本語の口・`into_ja` /
  `Lang::Ja` を呼ばない（番犬 `bootstrap_の型の口は中身の日本語の口を呼ばない` = `BOOTSTRAP_TYPED_HEADS` /
  `JA_BOOTSTRAP_INNER_CALLS`）。インストーラ・取得手段の出力と OS のエラー文は言語に依らずそのまま載せる。
  「見つかりません」（取得手段・入ったのに引けない）は日本語が「見つからない」を含まないので英語も ` not found` を
  含めない（`cannot be located`）。応答の注記（`Ok` の `note`）は対象外。実経路は `tests/issue2365_bootstrap_lang.rs`
  （unix。`HOME` / data / orchestrator / `CLAUDE_CONFIG_DIR` / `TMPDIR` を一時へ・`PATH` を空・`SHELL` は
  `command -v` に砂場の偽物だけを答える偽のログインシェル（名前で profile の種別が決まる）にし、**本物のインストーラを
  取らない・走らせない**: 取得は偽の curl（HTML / 偽のインストーラを書くか失敗する）、実行は偽の bash / sh（取得物を
  読まずに終了コードだけ返す）。フォルダの `.zprofile`・書けないホーム・`HOME` を外す注入で断らせ、GUI 無しのホストへ
  dispatch を日英で通す。最初に claude / codex / agy / brew / curl / wget / bash / sh を引けないことを確かめる）
- #2365 の続きで、**dispatch の `op_err` が載せる中身**のうち日本語のまま残っていたものを移した（`op_err` は
  中身の `Display` をそのまま `Operation` の文にする。PaneTree / Workspace = #2358・GUI の Web ビューの選び方 =
  `HostRefusal` は日英済みだった）: tako-core の git の書き込み系（`git.rs` の commit / pull / push / stage / unstage /
  ブランチの作成と切替 / マージ / 中止とその下見・ブランチ名の検証）は `git::GitError`（16 種・網羅 match）と型の口
  `*_typed`（`commit_typed` / `checkout_preview_typed` / `validate_branch_name_typed` ほか。内部の `run_git_typed` /
  `run_git_raw_typed`）。**`String` を返す従来の口は日本語のまま**（GUI の git パネル `right_panel.rs` が直に呼ぶ）で、
  dispatch（`git_write_reply` / `run_git_checkout` / `run_git_merge`）だけが型の口を通る。git 自身の stderr は
  `GitError::Failed` で日英とも手を加えずに載せる（git のロケールの言語のまま = 外部の出力）。「見つかりません」系
  （ブランチ・基点）は日本語が「見つからない」を含まないので英語も ` not found` を含めない（`does not exist`）。
  checkout / merge の下見の `blockers`（`Ok` の応答の値）は対象外。GUI の Web ビューの navigate / eval と URL の検査
  （`webview.rs` の `navigate` / `navigate_pending` / `eval` / `validate_url` と生成前の断り = 旧
  `ui_text::webdock::not_ready`）は `HostRefusal` の 9 種を返す型にし、GUI の口は `?` で載せる（`queued` の URL の
  検査 = `web open` も同じ文）。描画の側の stderr の診断（戻る / 進むボタンの失敗）だけは `text_in(Lang::Ja)` で
  日本語のまま。生成の断り `detached_parent_error`（persist.log と同じ文）は Issue #2365 の表の残り。dispatch が
  `op_err("…")` へ渡していた日本語の固定文 2 つ（届かない経路）は `DispatchError::TabNotFound` /
  `Reason::ResumeCommandUnbuildable` へ寄せた。番犬は同じ `issue1762_dispatch_error_lang.rs`（`HostRefusal` の表と
  `HOST_IMPL_SCOPES` に webview.rs の口を足した・末尾の節 = `GitError` の表・型の口の本体の日本語の固定文と日本語の口の
  呼び出し `GIT_TYPED_HEADS` / `JA_GIT_INNER_CALLS`・dispatch の git の口 `JA_GIT_CALLS`・`op_err` へ渡す日本語の
  固定文・Web ビューの口の `Lang::Ja`）、実経路は `tests/issue2365_op_err_lang.rs`（一時のリポジトリで CLI / MCP と
  同じ background の本体 `OffloadJob::GitWrite` を日英で走らせる。`LANG=C` で git の stderr を英語に固定）
- #2365 の続きで、**orchestrator の委任台帳・引き継ぎファイルの書き込み・supervisor の set_mode・後任 master の起動
  コマンド**の断りを `ConfigError` へ寄せた（`ConfigFile::Ledger` と 4 種 = `LedgerEntryNotFound` /
  `LedgerOutcomeInvalid` / `HandoffKeyUnusable` / `HandoffDirCreate`。型の口は `Ledger::load_typed` / `mutate_typed`・
  `record_outcome_typed` / `amend_entry_typed`・`write_project_handoff_typed` / `write_profile_memo_typed`・
  `Profile::mutate_named_typed`・`build_master_cmd_typed` / `build_master_cmd_in_typed`）。**`String` を返す従来の口は
  日本語のまま**（spawn の自動記録・実際のモデルの書き込み・引き継ぎの自動移行 = stderr / persist.log）で、dispatch と
  CLI の `tako orchestrator ledger`（手元の処理。`gate_cli` と同じく `init_local_lang()` で出口の枠 `error:` と言語を
  そろえる）だけが型の口を通る。spawn の自動記録の `task_type` の検証（`validate_task_type`）は stderr の警告にしか
  出ないので対象外。非同期 run の照会・回収の「run_id が見つからない」・dispatch の「非同期 run の開始は受け口が処理
  する」・手順書の「未知の topic」は `Reason` の 3 種（`wait.rs` / `guide.rs` は `String` の口のまま文を表示言語で
  引く = 呼び手は dispatch と、表示言語を設定から読んでから呼ぶ CLI の手元の処理だけ）。手順書の `warnings`
  （読めないプロファイルを既定で組んだ注記）は下の #2256 の系統の節（`ProfileFallback::Guide`）。tako-core の設定値の範囲（`preview_cache_bytes` /
  `scrollback::validate_lines` / `redraw_limit::validate_fps`）は `setting_range::RangeRefusal`、paste-guard の
  許可リストと規則（`Policy::allow_text` / `unallow` / `set_rule`）は `paste_guard::PolicyRefusal`（`TaskRefusal` と
  同じく `Result<_, String>` のまま `Display` が表示言語。呼び手は dispatch と、文を捨てて既定へ倒す GUI の起動時の
  読み込みだけ）。置き場（gates / checkpoints / user_tasks）は #2497 で日英済みだった（dispatch の直渡しのままでも
  中身が `Reason` / `TaskRefusal` の `Display`）。番犬は同じ `issue1762_dispatch_error_lang.rs`（`ConfigError` / `Reason`
  の表・`CONFIG_REFUSAL_SCOPES` / `CONFIG_DISPATCH_SCOPES` / `JA_CONFIG_CALLS` を広げ、落ちたときは日英の対の行を
  `file:line` で添える・末尾の節 = `RangeRefusal` / `PolicyRefusal` の表と `RUN_VALUE_SCOPES`・CLI の `ledger_cli`）、
  実経路は `tests/issue2365_ledger_values_lang.rs`（GUI 無しのホストへ MCP と同じ dispatch を日英で通す 20 ケース）
- #2365 の続きで、**対応マトリクス（`agent_support::report` / `platform::report`）・設定の移行
  （`migrations::report_json`）・使用量の内訳（`UsageQuery::parsed` / `filters`）・起動時ロードの予算
  （`context_budget::fix`）**の知らない値の断りを `Reason` の 10 種へ寄せた（`Result<_, String>` のまま `Display` が
  表示言語。呼び手は dispatch と、表示言語を設定から決めてから呼ぶ CLI の手元の処理だけ。usage の単体テストは
  型の口 `parsed_typed` / `filters_typed` で日本語を明示して見る）。**remote 系**（会話の末尾・端末の一覧 / 失効 /
  降格・daemon の admin API・スクロールバック・リモートのセットアップ）は新しい `tako_control::RemoteRefusal`
  （31 種 + 包みの `DaemonMessage` / `ScrollbackCause`）。dispatch と CLI だけが呼ぶ口（`remote::devices_*` /
  `admin_request` / `scrollback` / `scrollback_session` / `parse_scrollback_target` / `remote_setup::run_noninteractive`）は
  この型を返し、起動時の断り・対話のウィザードも使う口（`transcript::read_messages` / `DeviceRegistry::open` / `revoke` /
  `set_role` / `remote_setup::decide_variant` / `tailscale::save_variant`）は**日本語の `String` の口を残して**
  型の口 `*_typed` を足した（起動時の断り・日本語の対話のウィザード。daemon の HTTP の本文は下の項で型の口へ移した）。
  daemon の admin API は断りの本文の `error` と並べて `kind`（`device_not_registered` + `device_id` / 既存の
  `upgrade_requires_gui`）を返し、頼んだ側が `RemoteRefusal::from_admin_body` で**呼び手の表示言語で組み直す**
  （daemon の表示言語は起動した時点のまま。`kind` の無い本文 = 旧版の daemon・その他の断りは `error` をそのまま）。
  GUI の設定 → リモートの断り（`admin_request` を直に呼ぶ）も画面の表示言語になる。CLI の `tako remote messages /
  devices / scrollback / setup --answers` は `init_local_lang()` で出口の枠と言語をそろえる（対話のウィザードは日本語の
  まま）。各段の `message` と系統を決めた `reason`（`Ok` の値）は対象外。番犬は同じ `issue1762_dispatch_error_lang.rs`
  の末尾の節（`Reason` の表・`RemoteRefusal` の表と包みの組み合わせ・本文の往復・`USAGE_REMOTE_SCOPES` /
  `JA_REMOTE_CALLS`・dispatch と CLI の remote 系の口）、実経路は `tests/issue2365_usage_remote_lang.rs`
  （GUI 無しのホストへ MCP と同じ dispatch を日英で通す 27 ケース。偽の tailscale と一時の state / tmux ソケット）
- #2365 の続きで、**tmux のセッション操作**（kill / resize / select-window / open / 器へのクリック）の断りを tako-core の
  `tmux::TmuxRefusal`（どこにも無いセッション / 失敗 = `TmuxAction` × `TmuxCause`）と `TmuxRunError`（tmux を起こして
  待った失敗 = stderr・打ち切り・起動できない）へ寄せた。`kill_session` / `kill_window` / `resize_window` /
  `reset_window_size` / `select_window` / `resolve_session_socket` / `friendly_error` は**名前を変えずに型を返す**
  （offload の番犬が `tmux::kill_session(` などの綴りで UI スレッドを見ているので `*_typed` へ逃がさない。
  診断へ載せる GUI / backend の呼び手は `into_ja` で従来の日本語）。失敗の判定（サーバーが動いていない・
  セッション / window が無い・接続できない・理由なし・その他）は**修正前と同じ日本語の生の文**で行う
  （表示言語で判定が変わらない）。tmux 自身の stderr は外部の出力で日英とも同じ（パスらしいトークンだけ伏せる）。
  ほかに、コミットの詳細（`git::show_commit_typed` / `GitError::CommitUnparsable`）・エディタへの打鍵
  （`EditorCommand::typed` → `TypeRefusal`）・言語サーバの初期化オプションのキーの形（`init_options::OptionRefusal`。
  CLI の `--set` の読み取り `parse_assignment` も次のスライスで同じ型を返す形へ）・worker の解決とレジストリの
  読み取り（`WorkerRegistry::load_typed` / `load_from_typed` / `resolve_typed` → `RegistryError`）・worker 配置の設定の
  config.yaml（`setup::mutate_config_typed` → `SetupConfigError`。読むだけは既存の `load_config_typed`）・エージェント
  一覧（`agents::list_agents_with_panes_typed` → `AgentScanError`）。`String` を返す従来の口は日本語のまま
  （stderr / persist.log / CLI の手元の処理）。番犬は同じ `issue1762_dispatch_error_lang.rs` の末尾の節（各型の表と
  `friendly_error` の全文の表・`TMUX_GIT_SCOPES`・`TMUX_DISPATCH_HEADS` / `JA_DISPATCH_CALLS`）と git の節
  （`show_commit_typed` / `run_git_show`）、実経路は `tests/issue2365_tmux_git_lang.rs`（本物の tmux を一時の
  `TMUX_TMPDIR` で起こし、失敗の形はソケット名で選ぶ偽の tmux。偽の claude とログインシェル）
- #2365 の続きで、**AI 系設定の共有**（CLI `tako config` / MCP `tako_config_share`）の断りを
  `config_share::ShareRefusal`（33 種）と `GitError`（git を起動できない / 失敗 + git 自身の stderr）へ寄せた
  （`config_share/refusal.rs`）。`config_share` の口（`init` / `link` / `unlink` / `status` / `push` / `pull` /
  `load_state` / `export_content` / `import_content`・`portable::strip_local_fields` / `restore_local_fields`）は
  呼び手が dispatch だけなので、日本語の `String` の口を残さず**その場で型を返す**。応答の値に載る誤り文
  （`push` の `push_error`・`status` の `files[].error`）も同じ型から表示言語で組む。`hint`（`Ok` の値）と既定の
  コミットメッセージ（`[改善] tako 設定共有を更新` = git へ書く値。断りの git の引数にもそのまま出る）は対象外。
  commit の「名前が未設定」の見分けは `GitError::mentions`（git の出力と引数だけを見る = 修正前の文全体の
  `contains` と同じ範囲）。CLI の手元の処理も 3 か所を型へ: `tako orchestrator watch --worker`
  （`init_local_lang()` + `load_typed` / `resolve_typed`。枠は `Reason::WorkerRegistryUnreadable`）・
  `tako lsp options --set` の読み取り（`parse_assignment` が `OptionRefusal`（`NotAssignment` を足した）を返す）・
  `tako remote agents`（`list_agents_with_panes_typed`）。番犬は同じ `issue1762_dispatch_error_lang.rs` の末尾の節
  （`ShareRefusal` / `GitError` の表・`CONFIG_SHARE_SCOPES`・`JA_SHARE_CLI_CALLS`・dispatch と CLI の口）、実経路は
  `tests/issue2365_config_share_lang.rs`（`dispatch_config_share` を日英で叩く。置き場・git の設定・リモートは一時の
  場所 = 無いパスと bare。git の包み `TAKO_GIT_BIN` を外して「起動できない」を作る）
- #2365 の続きで、**断りではない文**（dispatch が `Ok` の応答の値へ載せる注記 = `note` / `warnings` /
  `placement_reason` / `applies_to` / `effective_policy` / `previous_master_close` ほかと、CLI が手元の処理で断りと
  同じ出力に並べる行 = `tako orchestrator resume` の案内・`tako telemetry` / `tako fda` の状態・`tako run --wait` の
  進み具合）を `tako_control::ReplyNote`（`reply_note.rs`。網羅 match・`Display` は組んだその場の表示言語）へ、
  **CLI `main.rs` が自分で組んでいた断り**（`error: …` に出る文。watch の対象なし・resume・`usage --show`・`queue` の
  優先度と待ちの上限（`queue_wrapper::parse_duration` は `Reason` を返す）と `queue serve` の env・`run --wait`・
  cwd が取れない 2 種・標準入力）を `Reason` の 17 種へ、突然死からの復旧の断り（`resume_launch::registry_resume_launch`
  は呼び手が CLI だけなので**その場で型を返す**）を `SessionRefusal` の 3 種へ寄せた。CLI は `cli_lang()`
  （= `front_err` と同じ解決。グローバルに触らない）で文を引き、型の口の `Display` を使う枝（resume・fda の `to_json`）
  だけ先に `init_local_lang()`。中身に他モジュールの文を載せる注記（`profile_warnings`・`window_warning`・
  `launch.warnings` の中身）はのちに中身ごと移した（下の項。読めないプロファイルの理由 = #2256 の系統は下の節）。番犬は同じ `issue1762_dispatch_error_lang.rs`
  の末尾の節（`ReplyNote` の表・`DISPATCH_NOTE_SCOPES` / `DISPATCH_NOTE_OLD_JA`・CLI の `CLI_NOTE_SCOPES` と
  **断りの括弧の中（`Err` / `ok_or` / `ok_or_else` / `map_err`）と `error:` の行の日本語**を main.rs 全体で見る走査。
  まだ移していない関数は `CLI_REFUSAL_DEFERRED` に理由つきで並べ、移し終えたら外さないと落ちる）、実経路は
  `crates/tako-cli/tests/issue2365_cli_local_lang.rs`（GUI 無しの CLI を日英で叩く。A/B は `TAKO_2365_CLI_BIN`）
- #2365 の続きで、**check-health 一式**（CLI の表示・`--json`・dispatch の `issues` と節の理由・MCP
  `tako_check_health`）と、字面を共有する**環境診断**（`diagnostics.rs` = `tako setup --check` の行と末尾の残り作業）を
  表示言語へ移した。`--check` は「setup は日本語」の枠から外し、check-health と同じ言語で出す（setup 系の断り
  `SetupRefusal` と揃える。`tako setup` の本体 = 段の進行と末尾の要約は日本語のまま）。文は `tako_control::HealthText`
  （`health_text.rs`。網羅 match）、他モジュールが組む共有の文は各モジュールの `_in(lang)` の口
  （`setup_bootstrap::{Step::describe_for_in, account_label_in, new_tab_note_in, tako_cli_path_json_in}`・
  `tako_cli_path_check_line` / `tako_cli_in_path_issue` / `tako_cli_link_issue` / `shell_integration::check_line` は
  言語を引数で受ける・`setup_deps` の `*_in` と `DepPromptIo::lang`・依存表の用途 / 案内は日英の `Note`・
  `setup_remaining::{title_in, default_detail_in, Remaining::new_in, noting_state_in, render_in}`・tako-core の
  `ListenerCheck` / `Occupant::reason_in`・`Placement::health_issue_in`・`fd_limit::NOT_APPLICABLE_REASON` は `Note`）。
  `tako setup` の本体と persist.log は日本語の旧い口のまま。診断の正本 `diagnostics::collect` は**入口で 1 回**
  `i18n::lang()` を読んで引き回す（GUI はそのまま、GUI を通さない CLI = 届かないときの check-health と
  `setup --check` は先に `init_local_lang()`）。中身が外から来る文（remote daemon が自己検査で書いた理由・
  起動時に記録した窓の置き先の理由・Windows の文字コード固定を諦めた理由・OS / tmux のエラー文・型の口の無い
  `pending_changes` / `current_revision` / `agents_sync::status` の失敗）はそのまま載せる。プロファイルの
  一覧の失敗は型の口（`list_profiles_of_typed` + `ConfigError::text_in`）で行と同じ言語に組む（#2256 の系統の節）。
  番犬は同じ `issue1762_dispatch_error_lang.rs` の末尾の節（`HealthText` の表・`diagnostics.rs` の本体 /
  dispatch の `DISPATCH_HEALTH_SCOPES` / CLI / `run_check` の日本語の固定文と文字リテラル・日本語の口
  `HEALTH_JA_CALLS` の呼び出し）
- #2365 の続きで、**`tako master` / `tako solo` の起動の流れ**（CLI `main.rs` の断り・案内の行・起動先の
  解決の `[情報]`）と **ControlHost の口の既定の実装**（`host.rs`。GUI の居ないホスト = `examples/mcp_host` だけに
  届く）を表示言語へ移した。起動の流れは**最初に** `init_local_lang()` で言語を決める（以前は移行より後・
  cwd 移動の後に決めていたので、日本語表示でも移行の知らせだけ英語で混ざり、断りは日本語で固定されていた）。
  断りは `Reason`（`LaunchSetupFailed` / `ProfileCwdUnreachable` / `TabNewNoPane`）と型の口
  （`*_typed` + `ConfigError::text_in`・足した口は `validate_projects_typed` / `load_solo_profile_typed` /
  `master_launch::{load_profile_in, load_solo_in}` / `one_m_model_warning_in`。最後のものは #2925 で
  `profiles show` と共有の `profile_one_m_model_note` へ寄せて外した）、行は `ReplyNote`、既定の断りは
  `HostRefusal::Default*`。`profile_warnings` はのちに型で返す形へ移した（下の項。スマホの「+ master」=
  `master_launch::plan`・引き継ぎの後任はのちに移した = 下の項）。読めないプロファイルの理由（#2256 の系統）は次の節。mcp_host は起動時に設定から表示言語を決め、`tako lang` の切り替えもその場で
  反映する（GUI と同じ）。番犬は同じ `issue1762_dispatch_error_lang.rs`（`CLI_NOTE_SCOPES` と
  `HOST_IMPL_SCOPES` に起動の流れの関数・host.rs の trait を足した）、実経路は
  `crates/tako-cli/tests/issue2365_master_solo_lang.rs`（GUI 無しの CLI を日英で叩く。A/B は
  `TAKO_2365_MASTER_BIN`）
- #2365 の続きで、**読めないプロファイルの理由（#2256 の系統）**を表示言語へ移した。以前は persist.log
  （日本語の診断ログ）と共有する日本語の `String` だったので、英語表示でも応答の `warnings`・断り・CLI の
  警告の行・check-health の `profiles: check failed (…)` の括弧の中だけ日本語のまま混ざった。いまは型で持つ:
  理由の芯は `orchestrator::UnreadableProfile`（パス・原因 `UnreadableCause` = 読めない / YAML を解釈できない・
  退避の結果 `Quarantine`）、止めずに組み込み既定で進む経路の知らせは `ProfileFallback`
  （`DefaultLaunch` = `tako master` / `tako solo`・`CallerLaunch` = spawn / コンフリクト解消・`Adopt`・`Guide`・
  `Display` = `orchestrator self` / `supervisor status`）、#1825 の「作らなかった」は
  `ConfigError::ProjectProfileNotInherited`（`ProfileGen::NotInherited` の理由・adopt の断り）、
  `tako master -<key>` の「見つからない」+ 理由は `ConfigError::ProjectProfileMissing`（どれも
  `config_error.rs` の網羅 match）。**利用者へ返す口は表示言語**（dispatch は `to_string()` = `i18n::lang()`、
  CLI は `text_in(lang)`。`tako master` / `tako solo` は本人の system prompt の Detail も同じ言語）、**persist.log は
  `text_in(Lang::Ja)`**（`[spawn]` / `[git-resolve]` は直前の `let ja = …` で組んで 1 行の形を保つ）。日本語のまま
  なのは日本語の枠（`tako setup` の要約・移行の記録 `FileOutcome::Failed`・自動復帰の `[limit-autoresume]` の行）。
  スマホの「+ master」と引き継ぎの後任は次の項。
  CLI の guide / `projects add` の警告の行の見出しは `ReplyNote::WarningLabel`（`projects add` の他の行は
  日本語のまま = 各コマンドの人向けの表示の残り）。番犬は同じ `issue1762_dispatch_error_lang.rs`（`ConfigError` の
  表へ 3 種・`ProfileFallback` の表・読み込み口の本体の日本語の固定文 = `CONFIG_REFUSAL_SCOPES` に足した範囲・
  **利用者へ返す口で日本語に固定して組むのは persist.log の行だけ** = `PROFILE_REASON_USER_SCOPES`、本物の
  ソースへの注入で `file:line` を名指す）、実経路は `tests/issue2365_profile_unreadable_lang.rs`（unix。GUI 無しの
  ホストへ spawn / 解消 / adopt / guide / self / supervisor / projects add / check-health を日英で）と
  `crates/tako-cli/tests/issue2365_profile_unreadable_cli_lang.rs`（GUI 無しの CLI を日英で）
- #2365 の続きで、**引き継ぎの後任の起動**と**スマホの「+ master」・返答の配送の組み立て（`master_launch::plan`）**を
  表示言語へ移した。以前はどちらも日本語の文で組んでいたので、英語表示でも前任への応答の `warnings`・後任 /
  起こした master の system prompt の `Detail:`・`plan` の断り（daemon の `POST /api/tabs/:id/master` の `error`）・
  返答の配送の記録の理由が日本語のまま混ざった。後任の「専用プロファイルを読めないので組み込み既定で立てる」は
  `ProfileFallback::Successor`（中身は `tako master` と同じ読み込み `master_launch::load_profile_typed` の断り =
  `ConfigError`）で持ち、`load_successor_profile` は `LaunchProfile` を返す（`SuccessorProfile` は外した）。
  起動フォルダの注意は `tako_core::handoff::successor_cwd_warning_in(lang, …)`（既定の口は表示言語）。`plan` は
  `tako master` の CLI と同じ型の口 + `text_in(lang)`（足した口は `master_remote_control_decision_typed`）と
  `Reason`（`HomeDirUnknown` / `SystemPromptDirFailed` / `SystemPromptWriteFailed`）で組み、言語は呼んだ時点の
  `i18n::lang()`（daemon は起動時に設定から決める = #1077・返答の配送は GUI の表示言語）。返答の配送の枠
  「master を起動できない: …」は `Reason::UserTaskMasterLaunchFailed`（配送の記録は書いた時点の表示言語のまま残る）。
  persist.log は日本語のまま。日本語の `load_profile`（呼び手が無くなった）は外した。残りの配送の理由
  （宛先不明 `UNRESOLVED_ORIGIN_REASON`・起動したタブのペインを解けない・UI スレッドでは待たない）と
  引き継ぎファイルの移行の `warnings`（`handoff_store::ensure_migrated`）は Issue #2365 の表の残り。番犬は同じ
  `issue1762_dispatch_error_lang.rs`（`ProfileFallback` / `Reason` の表・`PROFILE_REASON_USER_SCOPES` に `plan` /
  `load_profile_typed` / `load_successor_profile` / `dispatch_orchestrator_handoff`・`plan` の本体の日本語の口と
  固定文と配送の枠 = `plan_と返答の配送の枠は表示言語で断る`、本物のソースへの注入で `file:line` を名指す）、
  実経路は `tests/issue2365_successor_plan_lang.rs`（unix。GUI 無しのホストへ引き継ぎ・`plan`・返答の配送を日英で。
  `TAKO_2365_DUMP=<path>` で全出力を書き出して修正前後を突き合わせる）
- #2365 の続きで、**remote daemon の HTTP API の本文の `error`**（PWA と管理 API。`remote.rs` の handler 群と、
  そこへ文を渡す認証の層・本文の JSON・tmux の往復・IPC の往復・アップロード・WebSocket）を表示言語へ移した。
  以前は handler 群が日本語の固定文を直に書いていたので、英語表示の daemon でも「無効なタブ ID」「タブ N が
  見つからない」「この操作には … 以上の role が必要」などが日本語のまま PWA へ出た。文は `RemoteRefusal` の
  50 種（+ 「…は app 経由のみ」の操作名 `AppVia`・接続元の検証の理由 `PeerReject::describe_in`）に置き、handler は
  `refuse(request, status, RemoteRefusal::…)`（本文は `{"error": …}` の 1 実装）か、`String` を返す補助の中で
  `.to_string()` する。言語は daemon の表示言語（起動時に設定から決まる = #1077。`tako lang` を切り替えても
  daemon を起こし直すまで前の言語）。admin API の `admin_body` の `error` も同じ言語（`kind` からの組み直しは
  従来どおり呼び手の言語）。日本語表示の本文とステータスコードは修正前とバイト一致。PWA は `error` を表示に
  使うだけで、分岐はステータスコードと `kind` / `paste_guard`（日本語の字面に依らない）。足した型の口は
  `DeviceRegistry::approve_typed` / `deny_typed`、`remote_auth::identify` は `RemoteRefusal` を返す。
  **英語表示の GUI で最後のタブの最後のペインを PWA から閉じると 502 で IPC を捨てていた**（`dispatch_close` が
  `LastPane` / 「最後」の部分一致で 409 を判定していた）ので、`says_last_pane`（`WorkspaceError::LastTab` の日英の
  正本の文を読む）で日本語表示と同じ 409 にそろえた。デスクトップ通知・whois の解釈の失敗の中身は Issue #2365 の
  表の残り。番犬は同じ `issue1762_dispatch_error_lang.rs`（`RemoteRefusal` の表に旧文 + `AppVia` / `PeerReject` の
  網羅・`REMOTE_HTTP_SCOPES` の 28 範囲の日本語の固定文と日本語の口 `JA_HTTP_CALLS`・本物のソースへの注入 8 通りで
  `file:line` を名指す）
- 同じ続きで、daemon の HTTP API の**他の受け口**（`remote_files` = ファイルの閲覧・保存・ショートカット /
  `remote_tasks` / `remote_cards` / `remote_ssh` = SSH の要求の検査・app 不在）の本文の `error` と、本文に載る注記
  （`/api/v2/panes` の `can_ssh.note`・SSH の接続を始めた応答の `poll`）も daemon の表示言語へ移した（`RemoteRefusal`
  に 35 種 + `AppVia::{SshHosts, SshOpen}`）。ファイル API の `Denial`（#435）と tako-core の `ShortcutError` は
  前から日英の対を持っていたのに本文の `error` が常に日本語の片側だったので、対をそのまま
  `RemoteRefusal::FileDenied` / `ShortcutRejected` が引く。書き込みの失敗 `WriteFailure` は日英の文の代わりに
  `reason: RemoteRefusal` を持ち、`SshRequestError` も `message` の代わりに `reason` を持つ。本文の形
  （`error` / `error_en` / `kind` の並び）は `RemoteRefusal::kind_body` の 1 実装で、`error_en` は従来どおり英語。
  中に入る詳細（app / リモート側の文・固定の理由）は作った時点の表示言語の文のまま `error` と `error_en` の両方へ
  入る（日本語表示は本文全体が修正前とバイト一致）。`kind` とステータスコードは変えていない。PWA はこれらの
  `error` / `note` / `poll` を表示に使うだけで、分岐は `kind` / ステータス / `can_ssh.ok`（字面に依らない）。番犬は
  同じファイルの `REMOTE_RECEIVER_FILES`（4 つの受け口の**ファイル全体**を見る。外すのは `Denial::message_ja` の
  範囲だけ。日本語の口に `.message_ja(` を足した）と、本物のソースへの注入 9 通りで `file:line` を名指す
- 同じ続きで、**既存ペインの SSH 化の断り**（tako-core の `PaneSshBlock`。`tako list` / MCP `tako_list_panes` /
  `/api/v2/panes` の `can_ssh.note` と、`tako open-in remote --target pane` / MCP `tako_open_remote` / PWA の
  SSH 接続の断り）を表示言語へ移した。日英の対は `PaneSshBlock::text_in(pane, lang)` の網羅 match、利用者へ
  返す口の `message(pane)` は `i18n::lang()`（GUI の dispatch が組むので GUI の表示言語）。`reason` の slug は
  変えていない。remote daemon は dispatch の断りを文字列でしか受け取れない（`RpcError` は code と message
  だけ）ので、SSH 化の断りを 409（正常な拒否）と読むのは型の 1 実装 `PaneSshBlock::says_blocked`（日英
  どちらの文にも入る次の一手 `PaneSshBlock::NEXT_STEP` = `target=split` を目印にする。表示言語の違う GUI・
  #2365 より前の GUI の日本語の文にも当たる）で、`remote_ssh::is_refusal` はこれを呼ぶ。番犬は同じ
  `issue1762_dispatch_error_lang.rs`（tako-core の型の表に 4 種の旧文・日英のどの文でも 409 と読めること・
  `is_refusal` が字面を直に読まないこと = 本物のソースへの注入で `file:line` を名指す）
- 同じ続きで、**会話の再起動の断りと建て直しの失敗**（tako-core の `session_restart::RestartBlock` 12 種 +
  系統の未対応 / エージェント不在の mode の分岐・`RelaunchFailure` 5 種）と、**リモートフォルダの自動接続の注記**
  （`remote_open::AutoTerminalSkip` 2 種）を表示言語へ移した。出る口は `tako session-restart` / MCP
  `tako_session_restart` の断りと下見の `modes[].message`・`last_restart.message`、`tako remote-folder open` /
  MCP `tako_remote_folder` の応答の `terminal.note`（GUI の通知はこれを包む）。日英の対は
  `RestartBlock::text_in(pane, mode, lang)` / `RelaunchFailure::text_in(pane, exit_code, lang)` /
  `AutoTerminalSkip::text_in(lang)` の網羅 match、利用者へ返す口の `message` / `note` は `i18n::lang()`
  （GUI の dispatch が組むので GUI の表示言語）。`reason` の slug は変えていない。persist.log の行は slug だけで
  日本語のまま。建て直しの失敗のバナー（`ui_text::stale`）は前から日英。英語の「会話が見つからない」系は
  ` not found` を含め、`DispatchError::says_not_found` の当たり方を日英でそろえた。番犬は同じ
  `issue1762_dispatch_error_lang.rs`（tako-core の型の表に 14 + 6 + 2 行の旧文。旧文は origin/main のソースから
  展開した値）
- 同じ続きで、**orchestrator の設定の理由（読み取り以外）**と**他モジュールが組む注記**を表示言語へ移した。
  組む側は文字列ではなく型を返し、呼び手が言語を決める: 専用プロファイルを作らなかった理由
  （`ProfileGen::Skipped` = `projects add` の `profile_note`）は `ConfigError`（`AutoProfileLegacy` /
  `ProjectKeyNotProfileName` と置き場・書き込みの断り）、adopt の断り（`decide_adopt` の `Refused`）は
  `Reason::{AdoptLaunchedDedicated, AdoptMasterAgentMismatch}`、adopt の警告・プロファイルの参照の警告
  （`profile_warnings` = profiles list / show / set の `warnings`）・ctx の窓のずれ（`claude_ctx::window_warning` =
  `orchestrator self` / `worker_status` の `warnings`）・会話の再開の食い違い（`resume_launch` の `warnings` =
  `tako sessions resume` / 会話の再起動の下見 / `tako orchestrator resume` の警告の行）・worker の MCP の知らせ
  （`worker_mcp` の `warnings` = spawn の `warnings[].message`・`projects mcp` の `warnings`）は `ReplyNote` の
  18 種（中身の `ConfigError` / `SessionRefusal` / `worker_mcp::CodexConfigError` も同じ言語で組む）。
  応答・CLI の行は表示言語、**persist.log（`[spawn]` / `[git resolve]` / `[restore]` / セッション再起動）と
  `tako migrate` の記録は `text_in(Lang::Ja)`** で修正前とバイト一致。機械可読の値（`kind` / `mode` /
  `profile_generation` ほか）は変えていない。番犬は同じ `issue1762_dispatch_error_lang.rs`（`Reason` / `ConfigError` /
  `ReplyNote` の表に旧文・注記を組む口の本体を `NOTE_ITEM_SCOPES` / `CONFIG_REFUSAL_SCOPES` に足し、本物の
  ソースへの注入で `file:line` を名指す）
- 同じ続きで、**orchestrator の応答の `warnings` に並ぶ別モジュールの注記の残り 3 つ**も型で返す。引き継ぎファイルの
  自動移行（`handoff_store::ensure_migrated` の `MigrationOutcome::warnings`）は `ReplyNote` の 4 種
  （`HandoffMigrationDeferred` / `WriteFailed` / `ArchiveFailed` / `MemoKept`。原本を退避できない理由は
  `ConfigError::{HandoffArchiveDirCreate, HandoffArchiveWrite, HandoffArchiveFull}`）で持ち、応答の JSON
  （`handoff_migration` / `handoffs migrate` の `migrations`）へは `serialize_with` で表示言語の文の配列として書き出す
  （形は文字列の配列のまま）。モデルの食い違い（#1638）は `ReplyNote::{ModelMismatch, WorkerModelMismatch}`
  （`registry::model_warning` / `ModelObservation::warning`。tako-core の `model_check::mismatch_warning` は外した）。
  spawn の事前信頼の書き込み失敗の `detail` は `orchestrator::agent::TrustWriteError`（13 種 = #3045 の `Contended` を含む。claude / codex / agy の
  書き手 = `claude_tui::ensure_trusted_in` / `ensure_trusted_at` / `write_claude_json` と `ensure_codex_trusted*` /
  `ensure_agy_trusted*`）で、`message` と同じ表示言語。**persist.log（実際のモデルの観測の行）・`tako migrate` の記録
  （`FileOutcome::Failed`）・stderr の診断（`launch_warning` / 引き継ぎの事前信頼の失敗）は `text_in(Lang::Ja)`** で
  修正前とバイト一致。番犬は同じ `issue1762_dispatch_error_lang.rs`（`ConfigError` / `ReplyNote` の表と
  `TrustWriteError` の節。読めないプロファイルの理由の番犬 `ja_fixed_outside_log` は `eprintln!` の行も診断として外す）
- 同じ続きで、**引き継ぎの応答のほかの文と `workers` 一覧の `resend_command`** も型で返す。移行の 1 行サマリ
  （`MigrationOutcome::summary` = `handoffs migrate` の `summaries`）は `ReplyNote::HandoffMigrated`、運用メモの肥大
  （`handoffs` の list / show / write の `warning`・`orchestrator self` と引き継ぎの `warnings`）は
  `ReplyNote::ProfileMemoOversized`（組む口は `handoff_store::memo_warning`。tako-core には判定
  `handoff::profile_memo_oversized` だけを残し、文の `profile_memo_warning(_in)` は外した。この文は前から表示言語で
  組んでいたので出力は日英とも変わらない）、未達 worker への再送コマンドは `ReplyNote::ResendCommand`
  （`registry::resend_command`）。**再送コマンドはコピーして打つので表示言語に従うのはプレースホルダだけ**
  （日本語 `<同じ依頼文>` / 英語 `<same prompt>`。本体・引用・ペイン番号は同じ。`worker_status` には前から
  `resend_command` の鍵が無い）。番犬は同じ `issue1762_dispatch_error_lang.rs`（`ReplyNote` の表に旧文・
  `NOTE_ITEM_SCOPES` と dispatch の `handoffs` の関数・応答の文にする口で `text_in(Lang::Ja)` に固定するのを名指す
  `NOTE_LANG_FIXED_SCOPES`）
- 同じ続きで、**返答の配送の理由**と**移行の記録の理由**も表示言語へ移した。配送の理由（宛先不明・UI スレッドでは
  組み立てを待たない・組み立てが着地へ届かない・起こしたタブのペインを解けない）は `Reason::UserTask*` の 4 種で、
  配送の記録（`user-tasks.yaml` の `delivery.reason`）へは**書いた時点の表示言語**で残る（`tako todo respond` /
  MCP `tako_todo` / PWA の `POST /api/tasks/<id>/respond` と一覧・右パネル・`tako todo show` の `配送:` 行が同じ文を
  読む。記録の形は変えていない = 移行は要らない）。正本の名前 `user_tasks::UNRESOLVED_ORIGIN_REASON` は残し、
  中身を `Reason::UserTaskOriginUnresolved` にした（#1466 の番犬が名前を見る）。移行の記録の
  `FileOutcome::{Unreadable, Refused, Failed}` の理由は `String` から日英の対 `tako_core::migration::OutcomeReason`
  へ替え、`Validator` / `Step::apply` の失敗も同じ型にした。組む側は型の `text_in` で日英の両方を持たせる:
  tako-core は `PlanError` / `MigrateTextError` / `FileFailure`（読み取り・退避・書き込みの失敗）、tako-control は
  `migrations::MigrateReason`（手順の途中で読めない・YAML の再構成・#1981 の区切り・#1825 の作らなかった理由）と
  `setup::SetupRelocateError`（#1019 の置き場の移設）、中身が前から日英の型のもの（`JsonReason` / `YamlReason` /
  `ConfigError` / `ReplyNote` / `SiError` / `RelocateError` / mod の `UiProblem`）はその `text_in`。書き手
  （`config_io::atomic_write_typed` の `WriteError`）の断りは `OutcomeReason::into_io_error` で `io::Error` に載せて
  tako-core の退避・書き込みの理由まで日英の対のまま届く。**`tako migrate status` / MCP `tako_migrate` の `reason` は
  表示言語（`.text()`）、persist.log（`移行できず:` / `移行を中止:`）と `tako setup` の行（枠が日本語）は `.ja()`** で
  修正前とバイト一致。番犬は同じ `issue1762_dispatch_error_lang.rs`（`Reason` の表に 4 種・移行の記録の型 5 つの
  旧文の表・`MIGRATION_REASON_SCOPES` と `file_json` の `reason` の走査・`USER_TASK_DELIVERY_SCOPES`）
- 同じ続きで、**CLI の人向けの表示（JSON でない出力の枠・見出し・ラベル）のうち orchestrator・会話・todo の系統**も
  表示言語へ移した: `tako orchestrator projects` の list / add / remove / mcp・`tako orchestrator guide` の一覧
  （件数の見出しと「約 N tok」の行）・`tako sessions resume` の「復元しました」の行・`tako todo show`（add / update /
  done / dismiss / respond も同じ表示）の添付・コピー用・リンク・返答・配送の行。文は `ReplyNote` の 25 種
  （`Project*` / `GuideCount` / `GuideRow` / `SessionResumed` / `Todo*`）で、CLI は `cli_lang()` で組む。**字下げ・
  桁揃えの空白は呼び手**（`main.rs`）が付け、guide の行の桁揃えだけは型の中（英語は `~N` を 6 桁で右寄せ = 英語の
  行どうしで列が揃う）。`--json` の出力・応答の値・終了コードは変えていない。番犬は同じ
  `issue1762_dispatch_error_lang.rs`（`ReplyNote` の旧文の表に 28 行・`CLI_NOTE_SCOPES` に 6 つの関数）と、実経路の
  `crates/tako-cli/tests/issue2365_cli_human_lang.rs`（unix。ビルドした `tako` を日英で叩き、todo / sessions は決まった
  応答を返す偽の GUI を立てる。英語表示に日本語が無いこと・日本語表示が #2365 より前とバイト一致・`--json` が日英で
  同じこと。A/B は `TAKO_2365_HUMAN_BIN`）
- 続けて **`tako todo list` / `expand` / `collapse` と `tako sessions list` / `link` の枠**も移した（空のときの文・
  `期限:` / `返答:` のラベル・「未完了 N 件」・「(なし)」・「表示」/「非表示」・「（resume 不可）」・pending の見出し・
  末尾の resume の案内・`アカウント:`・「公式リンクはありません」と入れ方の案内）。文は `ReplyNote` の 13 種
  （`Todos*` / `TodoDue` ほか・`Sessions*` / `SessionLink*`）で、`sessions link` の表示は `print_sessions_link` へ
  切り出した。`expanded:` / `panel:` / `view:` のラベルとコマンドの本体は両言語で同じ（値と案内のプレースホルダだけ
  表示言語）。番犬は `issue1762_dispatch_error_lang.rs`（旧文の表に 15 行・`CLI_NOTE_SCOPES` に 4 つの関数）と、
  実経路の `crates/tako-cli/tests/issue2365_cli_todo_sessions_lang.rs`（偽の GUI の応答で URL の有無・空・pending まで
  通す。A/B は同じ `TAKO_2365_HUMAN_BIN`）。`sessions link --json` の `remote_link.enable_command` のプレースホルダ
  （`<名前>`）は応答の値なので、まだ日本語のまま
- 続けて **`tako sleep-guard`・`tako recover` 一式・`tako orchestrator watch` の説明文**も移した。sleep-guard は状態の行・
  設定の変更の行・蓋閉じ防止の登録 / 解除の行と `set` の断り、recover は世代の一覧（「（無し）」・経過・「読めない:」・
  復元の直後の全滅の行 = ラベルを 20 桁へ揃えるのは呼び手の `pad_cols`）・復元の案内・復元と合流の結果と断り。文は
  `ReplyNote` の 52 種（`SleepGuard*` / `Lid*` / `Recover*` / `Watch*`）と `Reason` の 10 種（`SleepGuardUnknown*` /
  `Recover*`）で、行に載る中身は各型が日英を持つ: `LayoutError::text_in`（`Parse` の中身は `JsonReason` = 種類と位置）・
  `SkipReason` / `Untrusted::label_in`・`LidSkipReason::describe_in`・登録 / 解除の結果 `sleep_guard::LidControlDone`
  （`*_done` の口が返す。macOS は osascript の出力を持ち、日本語の表示はそれをそのまま出す）。persist.log の行
  （`MergeReport::log_line`・`LayoutError` の `Display`）・`status` の JSON の `description` / `lid_skip_reason.text`・
  dispatch の応答の `result`（`LidControlDone::into_ja`）は #2365 より前の日本語のまま。**watch の `WORKER_*` と
  `detail:` / `action:` / `respond:` / `resume:` / `note:` ほかのラベルは master が読む印なので両言語で同じ**で、現在の
  選択の印 `← 現在の選択` も guide の monitoring が字面で引くので日本語のまま（正本 `orchestrator::wait::
  CHOICE_HIGHLIGHT_MARK`。guide との一致は番犬が見る）。表示言語に従うのは切り詰めの印・`note:` の説明・`respond:` の
  プレースホルダ・`WORKER_DEAD` の説明だけ。番犬は `issue1762_dispatch_error_lang.rs`（旧文の表に `ReplyNote` 69 行・
  `Reason` 10 行・中身の型 25 行・`CLI_NOTE_SCOPES` に 8 つの関数・`CLI_REFUSAL_DEFERRED` から sleep-guard / recover の
  3 つを外した）と、実経路の `crates/tako-cli/tests/issue2365_cli_sleep_recover_watch_lang.rs`（unix。偽の GUI で
  sleep-guard の状態と watch のダイアログ / 突然死、偽の osascript で登録 / 解除、一時の data dir の世代で recover を
  日英で叩く。A/B は同じ `TAKO_2365_HUMAN_BIN`）
- 続けて **`tako queue`（状況・cancel / start / priority / limits）と `tako usage` の人向けの表示**も移した。文は
  `ReplyNote` の 72 種（`Queue*` / `Usage*`）と `Reason::QueueArbiterOffline`（cancel / priority / start が調停役に
  届かない）。**調停役（GUI）が組む文は応答の値のまま変えない**: 待つ理由（`text` / `head_text` / `blocked.text` /
  起動待ちの `reason`）・見込み（`eta.text` / `start_text`）・札を配らない理由・priority の `note`・調停役でない理由・
  機の状態を採れない理由は、日本語の表示では応答の文をそのまま出し、英語の表示では同じ応答の構造の欄（`reason` /
  `code` / `eta` / `start_s`）から組む（`ReplyNote::QueueWaitReason` / `QueueEta` / `QueueStartEta` /
  `QueueJobserverOff` ほか。待つ理由の英語は種類だけを言う = 応答に数値の欄が無い。右パネルの resources ビュー
  （#1995）と同じ方針）。usage の注記（`notes`）は組み上がった応答から組む 1 実装 `usage::usage_notes` にし、作る側は
  その日本語を応答へ載せ、`tako usage` の英語の表示は応答から組み直す（`--show` の GUI の答えでも同じ）。`hint` は
  `ReplyNote::UsageNoObservations`、段の名前の言い換え（未分類・Issue なし ほか）は `report::group_name_in`
  （日本語の口 `group_name` = 応答の `name`）。数の書き方は `usage::display::tokens_in`（英語は K / M / B）・
  `range_label_in`、時間は `queue_wrapper::human_secs_in`、諦めた処理の説明は `gave_up_lines_in`（言語を受けない口は
  日本語の口 = `tako queue <コマンド>` の進みの行と右パネルの usage ビューが今も呼ぶ）。`--json` の出力（GUI に届かない
  ときの `note` を含む）は #2365 より前の日本語のまま。番犬は `issue1762_dispatch_error_lang.rs`（旧文の表に
  `ReplyNote` 103 行・`Reason` 1 行・`CLI_NOTE_SCOPES` に 17 の関数・中身の口 `gave_up_lines_in` / `usage_notes` の
  固定文と日本語・待つ理由と札を配らない理由の種類ごとの英語・priority の `note` の字面・注記の並び・段の名前）と、
  実経路の `crates/tako-cli/tests/issue2365_cli_queue_usage_lang.rs`（unix。偽の調停役 `TAKO_QUEUE_SOCKET` の応答・
  届かない口・黙る口 + `TAKO_IPC_TIMEOUT_SECS=1`、一時の設定 dir の偽の会話記録と観測で usage を日英で叩く。
  A/B は同じ `TAKO_2365_HUMAN_BIN`、`I2365Q_DUMP=<dir>` で全ケースの出力を書き出す）
- 表示言語の正は `tako_core::i18n`（グローバル）。設定値（system / ja / en）は
  settings.json の `language`。言語に依存する単体テストは相対比較
  （`結果 == カタログ関数()`）で書き、`set_lang` を触る検査は
  `ui_text::tests_support::check_ja_en` に集約する（並列テストの競合防止）
- **相対比較でも「比較の 2 点が同じ言語」は保証されない**（#1274）。言語依存の関数を
  1 つのテストで 2 回以上呼ぶなら、`tests_support::for_each_lang` / `with_lang` /
  `check_ja_en` の**区間の中**で比較するか、本体の先頭で `tests_support::lang_guard()`
  を束縛する（ロックの外だと、2 回の読み取りのあいだに別スレッドのテストが言語を
  切り替えて別言語同士を比べる）。番犬は `ui_text::lang_watchdog`、
  競合の再現は `ui_text_lang_race`（A/B は `TAKO_1274_LEGACY=1`）
- **言語グローバルを読む処理には言語を引数で受ける版を必ず添える**
  （`Note::text` / `text_in`、`gate` / `gate_in`、`autosuggest_hint_texts` /
  `autosuggest_hint_texts_for`）。1 つの出力を組み立てる間に `i18n::lang()` を
  複数回読むと、その隙に言語が切り替わったとき日英が混ざる。**解決は入口で 1 回**にして
  以降は引数で引き回す（#608）
- **テストは言語グローバルに触らない**（上の `_in` / `_for` 版を使う）。
  グローバルへの追従そのものが検査対象のときだけ `i18n::testing::lang_guard()` を取る。
  cargo test は同一バイナリのテストを並列実行するので、素で `set_lang` すると
  確率的に落ちる（#608 実測: 該当 3 本だけの反復で 26% が失敗）

## 絵文字を出さない（UI も CLI 出力も。Issue #217 / #1536 / #1578）

tako が出す文字に絵文字を置かない（ユーザーの確定方針）。理由は**安っぽく見える**ことと、
**フォント依存で描画が揺れる**こと（同じ字が環境によってカラー絵文字・白黒グリフ・
豆腐のどれにもなる）。端末ではこれに**セル幅が 2 になったり 1 になったりする**ことが
乗るので、桁を揃えた出力が環境ごとに崩れる。

- **判定の正本は `tako_core::emoji::is_emoji` の 1 実装**（Unicode の Emoji プロパティ）。
  `×`（U+00D7）・`●`（U+25CF）・`→`（U+2192）のような純粋なテキスト記号は対象外
- **GUI（`crates/tako-app/src`）**: 印が要る場所は `gpui::svg()` + `file_icons::ui_icon`。
  番犬は `issue1536_no_emoji_ui_watchdog`
- **CLI 出力（`crates/tako-cli/src` / `crates/tako-control/src`）**: 印は**文字ラベル**にする。
  語彙の正本は `crates/tako-cli/src/setup.rs` で、`[OK]` / `[情報]` / `[警告]` / `[不足]` /
  `[任意]` / `[失敗]` を使う（新しい綴りを増やさない）。番犬は
  `issue1578_no_emoji_cli_watchdog`
- 走査は `crates/tako-control/tests/common/emoji_scan.rs` の **1 実装**を両番犬が共有する。
  見るのは**本番コードの文字列リテラルの中身だけ**（コメントと `#[cfg(test)]` は対象外・
  `\u{XXXX}` 表記も復号する）
- 残さざるを得ないものは**番犬の `ALLOW` へ「ファイル × 文字 × 件数 × 理由」で載せる**。
  現状の例外は 2 つだけで、どちらも**人の画面に出ない文字**:
  claude TUI を再現するセルフテストの画面データ（#1536）と、
  AI だけが読む MCP ツールカタログの説明文（#1578）

## リリース配布物の命名規約（Issue #594 / #595）

配布アセットの命名は**リリース側（`scripts/release.sh`）と更新チェック側
（`tako-app::update_checker`）の両方が同じ規則で判定する**。食い違うと
「Windows クライアントが macOS の zip を掴む」「自 OS 用アセットが無いのに
更新ありと通知する」事故になる（#595 の背景）。

```text
tako-<tag>-<platform>-<arch>.<ext>

tako-v0.5.13-macos-arm64.zip        macOS / Apple Silicon
tako-v0.6.0-test.1-macos-arm64.zip  テスト版（タグに `-` と `.` を含む）
tako-v0.6.0-windows-x86_64.exe      Windows インストーラー（#587）
tako-v0.6.0-windows-x86_64.zip      Windows ポータブル版
```

- `<platform>` = `macos` / `windows`、`<arch>` = `arm64` / `x86_64`。
  **別名（`win` / `aarch64` / `amd64`）は使わない・受け付けない**
  （規則外のファイルを配布物と誤認しないための厳格一致）
- **判定ロジックの正は `crates/tako-core/src/platform/release_assets.rs` の 1 箇所**。
  シェル側 `scripts/lib/release-assets.sh` はリリーススクリプト用の写しで、
  両者の一致は同期テスト（`cargo test -p tako-core release_assets`）が機械検証する。
  規則を変えるときは **Rust を直してからシェルを合わせる**（片方だけだとテストが落ちる）
- 新しい配布形式（`.msi` 等）を足すときは `extensions()` に追加する。
  **追加し忘れると更新チェックがそのアセットを見落とし、利用者に更新が届かない**
- 更新候補は「最新リリース」ではなく**自分の環境向けアセットを含む最新リリース**。
  該当アセットが無いリリースは読み飛ばす（#595）。この規則により、
  macOS 先行リリース + Windows アセット後付けの運用をしても
  Windows 側に「更新はあるがダウンロードできない」通知が出ない

## CHANGELOG / リリースノートのプラットフォーム表記（Issue #594）

リリースノートは **Mac / Windows で分けず、単一ノート + プラットフォーム明示**で運用する
（VS Code / Zed 等クロスプラットフォームアプリの主流方式。2026-07-27 ユーザー承認済み）。

### 項目タグ

CHANGELOG.md の項目は、**種別タグの直後**にプラットフォームタグを置く。
共通の変更は無印（大多数はこれ）。

```markdown
- [修正] [Windows] ConPTY のリサイズ追従を修正 (#123)
- [機能追加] [macOS] Touch ID でのロック解除に対応 (#124)
- [改善] 更新チェックを自 OS アセット基準にする (#595)   ← 共通なので無印
```

**タグは commit の件名に書く**。夜間リリース（`scripts/nightly-release.sh`）は
commit 件名から CHANGELOG の節を自動生成するので、件名に無いタグはノートに出ない:

```
[修正] [Windows] ConPTY のリサイズ追従を修正 (#123)
```

### 手書きの項目は最上段の `## [Unreleased]` へ（Issue #1593）

PR で CHANGELOG へ手書きの項目を足すときは、**最初の版の節より上にある 1 つだけの
`## [Unreleased]`** の下へ書く（無ければそこに作る。版の節の間に新しい Unreleased を作らない）。
夜間リリースはその Unreleased を最上段に空で残し、中身を新しい版の節の末尾へ移す
（`scripts/lib/changelog.sh`）ので、書いた項目はその夜の版のリリースノートに載る。
手動リリースで版の節を書くときも、版の節は Unreleased の**下**に置く。2 つ目の Unreleased や
版の節より下の Unreleased は番犬 `issue1593_changelog_unreleased_watchdog` が file:line で落とす。

### リリースノートの構成

`scripts/release.sh` が CHANGELOG と**実アセット**から自動生成する。手で書かない。

1. `## tako <tag>` + CHANGELOG 該当節
2. **ダウンロード表**（アセットがある OS の行だけ。Windows 版が無い間は macOS のみ）
3. OS 別インストール手順（その OS の配布物があるときだけ）
4. **Known limitations (Windows)** — #515 のサポートマトリクスから
   `tako platform --platform windows --known-limitations` で生成。
   Windows 版の配布物が含まれるときだけ付く。**機能が Windows 対応すると節から自動的に消える**
5. Claude Code 連携

生成物なので**表示言語設定に依存しない**（日英を必ず併記する）。

### macOS 先行リリース → Windows 版の後付け

同じタグにアセットを足す運用を正式手順とする（#595 のフィルタと対で成立する）:

```sh
gh release upload v0.6.0 dist/tako-v0.6.0-windows-x86_64.exe --clobber
scripts/release.sh --update-notes v0.6.0   # 実アセットを読み直してノートを作り直す
```

アセットを足した時点で、Windows クライアントの更新チェックに初めてそのリリースが見える。
生成結果の確認は `scripts/release.sh --notes-only`（ビルドも公開もしない）。

## コマンド案内の規約（Issue #322）

ユーザー体験の設計原則。setup に限らず、CLI 出力・system prompt・docs のすべてに適用する。

- **常に最も簡単な形のコマンドを提案する**: 既定値で済む引数・オプションを付けて見せない
  （例: `tako master -default` とせず `tako master`。プロファイル引数は default 以外の
  ときだけ表示する。実装は `orchestrator::launch_command` が正）
- **ユーザーが触れるコマンドを少なく・簡単に**: 標準フローは引数なしで完結させる
  （例: `tako setup` 単体で完結）。`--yes` / `--answers` 等のフラグは自動化・上級者向けの
  逃げ道として互換維持するが、標準の案内には出さない
- **機能追加は既定動作を賢くする方向で**: 新しい `--オプション` を増やして解決しない。
  分岐が必要なら検出値 → 前回値 → 既定値で自動解決する（#262 の質問ゼロ setup と同じ路線）
- **設定より対話**: 設定ファイルの編集やフラグ操作を案内する前に、「master に日本語で
  頼めば済む」導線を優先して示す（例: プロファイル調整・プロジェクト登録）
- **素のコマンドで対話まで完結する**: `tako setup` / `tako master` のような素のコマンドで、
  対話を通じて何でもできる状態を既定にする。対話 agent の起動は省略しない（Issue #391）。
  `--` オプションは「詳しい人が、わかったうえで付ける」上級者レイヤであり、既定の
  ユーザー体験はオプションなしで完結すること。CLI 設計時にこれを判断基準にする

## tmux ターゲットの完全一致指定（Issue #866）

tmux の `-t` は**前方一致**で解決するので、tako は取り違えを防ぐために
`=name`（完全一致）を渡している（#181 / #32）。ただし `tmux` の名前で入っている
CLI が**本物の tmux とは限らない**（Windows は winget の `marlocarlo.psmux` が
`tmux.exe` を配置する）。

- **`=` を自分で書かない**。`tako_core::tmux::exact_target`（`=name` / `=session:0.0`）と
  `session_pane_target`（`=session:`。target-pane 系は末尾コロン必須 = #32）を通す。
  付けるかどうかは `tmux -V` の申告から 1 度だけ決まる（`TmuxTargetSyntax`）
- 番犬テスト `tmuxの完全一致ターゲットの直書きが境界の外に残っていない`
  （`crates/tako-control/tests/platform_parity.rs`）が `format!("=…")` の直書きを
  名指しで落とす
- **なぜ macOS では気づけないか**: psmux は `kill-session -t =name` を解釈せず、
  **5.1 秒ブロックしたうえで exit 1**（1 つも消えない）。素の `-t name` なら 181ms で
  対象だけが消え、前方一致だけの `-t kee` は**何も消さない**（実測。psmux は素の
  名前でも完全一致）。macOS の tmux は `=` で正しく動くので、テストも含めて全部緑になる
- 「本物の tmux か」を条件にしたいときも `tako_core::tmux::announces_only_tmux` を通す
  （版数文字列の判定を 2 か所に持たない）。attach / send-keys まで tmux 決め打ちの
  検証（セルフテスト 59〜62 / 68 / 73）だけがこの条件を使ってよい

## `canonicalize` の結果を持ち回らない（Issue #970）

`Path::canonicalize` は Windows で **verbatim 形式**（`\\?\C:\Users\…`）を返す。これは
Win32 のパス正規化と `MAX_PATH` 制限を無効にする**入口指定**であって、他のプログラムへ
渡したり画面へ出したりする形ではない。

- **解決結果を保存する / 子プロセスへ渡す / 応答へ出すなら
  `tako_core::platform::path::canonicalize`（境界 B26）を通す**。比較キーを作るだけなら
  `canonicalize_or_self`（`unwrap_or_else(|_| path.clone())` の置き換え）を使う
- 番犬テスト `canonicalizeの直呼びが境界の外に残っていない`
  （`crates/tako-control/tests/platform_parity.rs`）が**ファイルごとの件数**で見張る。
  トラバーサル判定（`remote_files` / `remote` のアップロード）と比較キー専用の解決、
  テスト内の直呼びは表に理由つきで載っている。**増やすときは理由を書く**
- **「比較キー専用」が免罪符になるのは両辺を同じ関数で解決するときだけ**
  （Issue #1569）。`config_share::env::probe_path` は `canonicalize` の戻り
  （`\\?\C:\repo\home\.claude`）を `git rev-parse --show-toplevel` の戻り
  （`C:/repo`）へ `Path::strip_prefix` していた。`strip_prefix` は**成分単位**で
  比べるので `Prefix(VerbatimDisk('C'))` と `Prefix(Disk('C'))` は別物になり、
  同じ場所を指していても必ず `Err` → `unwrap_or_default()` が `repo_rel` を
  **黙って空文字**にする（`tako config` の外部管理検出が Windows で常に誤答）
- **出どころが違う 2 つのパスを突き合わせるなら
  `tako_core::platform::path::relative_under`**（`strip_prefix` を使わない）。
  verbatim prefix を**無条件で**落とし、`/` と `\` の両方を区切りとして割り、
  ドライブ文字だけ大小を無視する。剥がす条件を付けないのは、戻り値が相対表記で
  **Win32 へ渡らない**ため（`strip_verbatim_str` の保留条件は「剥がした結果を
  Win32 へ渡す」ときの話）。`cfg` を書かないので macOS から Windows 形を検査できる
- **なぜ macOS では気づけないか**: unix の `canonicalize` は prefix を付けないので、
  テストも含めて全部緑になる。Windows では `tako open-in dir <repo>` したタブの cwd が
  シェル統合の `\` → `/` 置換で **`///?/C:/…`（実在しないパス）**になり、
  `git rev-parse --show-toplevel` を回す `Command::current_dir` が起動に失敗して
  **そのタブの git 操作が全滅**していた（`tako list` / `recent` / `pane_current_path` の
  表示にも `\\?\` が漏れる）。git 自身は verbatim を扱えるので、壊れているのは
  prefix そのものではなく**潰した後の形**
- **剥がさない場合がある**: verbatim を外すと Win32 の正規化が復活するので、
  意味が変わる形（`MAX_PATH` 超え / `/` を含む / `.` `..` や空の成分 / 末尾が `.` か
  空白の成分 / `NUL` などの予約デバイス名 / ボリューム GUID 形）は verbatim のまま返す。
  **剥がして別の場所を指すより、既知の不具合が残るほうが安全**という判断
- 発信側（`shell-integration/tako.ps1` の `__takoStripVerbatim`）でも剥がす。シェルが
  verbatim な作業ディレクトリを**継承する**経路が残るため: `Set-Location` は verbatim を
  拒否する（FileSystem プロバイダが `Cannot find path` を返す = 実測）ので、入り口は
  **`CreateProcess` へ渡る cwd だけ** — tako 自身が verbatim な cwd で起動された場合と、
  #970 より前の版が保存した layout の cwd で開き直した場合。それを見られるのは OSC を出す
  スクリプトだけ。ただし**入口の代わりにはならない**（prefix は cwd 以外にも漏れる）。
  順序（置換より前に剥がす）は番犬 `osc7を組む前にverbatimを剥がしている` が固定する

## 「ディレクトリか」の判定はリンクを辿る側に揃える（Issue #1398）

`DirEntry::file_type()` と `Path::symlink_metadata` は**リンクを辿らない**、
`std::fs::metadata` と `Path::is_dir` / `is_file` は**辿る**。同じパスについて 2 つの層が
逆を向くと、片方が「ファイル」として見せて片方が「ファイルではない」と弾く =
**押しても何も起きない**画面になる（#1398 の実害。ファイルツリーだけが `file_type()` で、
開く側 = `OpenFile` / `open_plan::route` / `tako file open-in-tako` は全部辿る側だった。
#1399 と重なって理由も出なかった）。

- **表示・振り分け・開く判定はすべて「辿った先の種別」で決める**。ツリーは
  `filetree::entry_is_dir` の 1 実装（リンクのときだけ追加で `metadata`）を通す。
  Windows のジャンクションも `std::fs::metadata` が辿るので cfg の分岐は要らない
- 辿れないリンク（切れたリンク・`ELOOP`）は**ファイル行のまま**にする。中身を出せない
  ものをディレクトリとして見せると「展開しても空」= 理由の出ない静かな失敗に戻る。
  ファイル行なら押したときに `OpenFile` が理由を返し、#1399 の通知欄に出る
- 辿ると**同じ実体へ戻る展開**が起こり得る。深さ上限（`MAX_DEPTH`）だけに頼らず
  canonical パスの照合で打ち切り、**打ち切りを行として見せる**
  （`RowNote::Error`。上の「弾いたら黙って捨てない」と同じ方針）
- 「辿らない」ことに意味がある場所（削除・移動の対象決定、トラバーサル判定）は
  辿らない側のままにし、**なぜ辿らないかをその場に書く**
- 番犬 `crates/tako-control/tests/issue1398_tree_symlink_watchdog.rs` が両側を縛る
  （ツリーが `file_type()` へ戻る / 開く側が `symlink_metadata` へ動く、のどちらも落ちる）

## ホーム解決と `~` 短縮の入口は 1 本（Issue #870 / #893）

ホームは **`tako_core::paths::home_dir()`**（`HOME` → `%USERPROFILE%`）、
表示用の `~` 短縮は **`tako_core::paths::shorten_home()`**（純粋版 `shorten_home_with`）
だけを通す。番犬 `crates/tako-control/tests/home_dir_watchdog.rs` が
**ワークスペース全体**（`crates/**/*.rs`。`src/` も `tests/` も）を走査して落とす。

- **`std::env::var("HOME")` を単独で読まない**。`HOME` は Windows に通常無いので、
  その経路は**必ず `None` を返す = その機能がまるごと落ちる**。#870 は
  ターミナルリンクの `~/` がこれで無反応になり、棚卸ししたら同型が 15 箇所あった（#893）
- **macOS では気づけない**: `HOME` は必ず立っているのでテストも実機も全部緑になる。
  だから「壊れているか」ではなく「正本を通しているか」を機械で見張る形にしてある
- 例外は番犬の `ALLOWED_HOME` に**ファイル名 + needle の組**で載っている。
  `cfg(windows)` の中で**ネイティブの `%USERPROFILE%` を名指しで**欲しい場所
  （PowerShell の `$PROFILE`・Windows 版インストーラの置き場）は `USERPROFILE` の
  直読みだけを許す（`home_dir()` は `HOME` を優先するので、Git Bash から起動した
  Windows で意図がずれる）。**`HOME` の直読みはそこでも禁止**
- テストが `HOME` を差し替えるなら `tako_control::test_home::HomeGuard`
  （`Drop` で必ず戻す）を使う。手書きの復元は **panic した回だけ漏れる**
- **「`cfg(test)` の中だけ許す」という走査は書かない**: テスト本文の文字列リテラルに
  `{` が 1 つあるだけで波括弧の対応が崩れ、そのファイルの残り全部が例外になる
  （= 本番コードの直読みを見逃す）。数え違いが「見逃す」側へ倒れる検査は番犬にならない
- **codex の置き場（`CODEX_HOME`）も入口は 1 本**: `tako_control::codex_session::codex_home()`
  （値だけを持つとき = env 計画の export は `codex_home_value`）。**空・空白だけは未設定と同じ**
  `~/.codex`（Windows の PowerShell は `$null` を空文字列で渡す）。素の `var_os("CODEX_HOME")` は
  空を置き場として join し作業 dir の `config.toml` / `AGENTS.md` / `auth.json` を見るので、
  正本の外の素の読み出しは番犬 `issue2798_codex_home_resolution_watchdog` が file:line で落とす（#2798）
- **codex の置き場の下のパスは `codex_home()` から組み、ホームへ `.codex` を join しない**（#2810）。
  `home.join(".codex/AGENTS.md")` の形は空でない `CODEX_HOME`（例: `D:\codex`）を見ないので、診断・setup の
  置き場とずれる（共通ルールの同期の書き先と導入計画の本体の置き場がこれで残っていた）。tako-core は
  tako-control に依存できないので、tako-core の側は**解決済みの値を引数で受ける**
  （`InstallRecipe::payload_dir_in(home, codex_home)`。根は `payload_root`）。本番コードで中身が `.codex` で
  始まる文字列リテラルは同じ番犬が file:line で落とし、codex の置き場ではない `.codex`（プロジェクトの
  `.codex/config.toml` など）は番犬の `ALLOWED_DOT_CODEX` に理由つきで載せる

`~` 短縮を各所で組み立てると、同じ規則が**別々に劣化する**。移送前は 10 か所にあって、
①ホーム解決の欠け（Windows で 1 つも縮まらない）②ホーム自身の扱い（`~` を出す実装と
`~/` を出す実装が混在）③文字列の前方一致なのでホーム `/Users/alice` のとき
`/Users/alice2/dev` が `~2/dev` へ化ける、の 3 つを別々に持っていた。

- 区切りは**元の文字を残す**（`~/dev` / `~\dev`）。表示用なので OS の見た目に合わせる
- **可搬表記は別物**: `config_share::env` の `abbreviate_home` は #513 でデバイス間へ
  持ち出す形（区切りを `/` へ正規化する）を作るので、表示用の短縮とは役目が違う。
  番犬の `ALLOWED_SHORTEN` に理由つきで載せてある

## 文字列をバイト位置で切らない（Issue #1728 / #1746 / #1756 / #1757 / #2043 / #1790 / #3031）

文字列の添字（`&s[..N]` / `&s[a..]`）と `s.len()` は**バイト**で数える。UTF-8 では日本語が
1 文字 3 バイト・絵文字が 4 バイトなので、文字を数えたつもりの位置は多バイト文字の途中に
当たりうる。添字が途中に当たると `byte index N is not a char boundary` で **panic** する
（描画中なら GUI ごと落ち、CLI なら exit 101）。**ASCII だけで試すと必ず緑になる**ので、
気づくのは日本語のファイル名や出力を渡されたとき。同じ型が続いた:

- #1728: プレビューのツールチップと実行メニューが `&cmd[..60]` / `&plan.command[..40]`
  （日本語のファイル名で描画中に落ちた）
- #1746: `tako task gate show` が証拠を `&ev[..120]` で切った（日本語の出力で exit 101）
- #1756: テーマ色の検査が `hex.len() != 6`（**バイト長の比較**）のあと `&hex[0..2]` で切った。
  「赤色」は 3 バイト × 2 = 6 バイトなので長さの検査を通り、切るところで落ちた
- #1757: peer 送達の確認が控えたファイル長で `&raw[len..]` と追記分を切っていた
  （書き直されたファイルでは文字の途中を指す）。チャットのモデル名の `label[..1]`
  （空なら範囲外・非 ASCII なら文字の途中）

書くときの決まり:

- **表示の切り詰めは `tako_core::text::truncate_chars(s, max)` の 1 本**を通す（`…` 込みで
  `max` 文字以内・数えるのは `char`・表示幅は見ない）。`chars().take(n)` + `…` を自前で
  書かない（#1757 で tako-app の `truncate` と context_budget の私有版を、#1790 で
  `truncate_path_middle` の末尾省略・remote_autostart の `trim_detail`・sessions の
  `prompt_head` を、#2217 で右パネルの `git_feedback_text` を寄せた）。`…` を上限の**外**に
  付ける契約（内容 `max` 文字 + `…`）は上限を `max + 1` で渡す（transcript の 1 行要約
  `summary_line`・`trim_detail`・`prompt_head`・`git_feedback_text`）。
  内容がちょうど `max + 1` 文字なら切らずに原文を返す（同じ幅で末尾が欠けない）
- **長さの比較も文字で数える**: 「6 桁か」「上限を超えたか」を `s.len()` で見ない。
  `s.chars().count()` か、1 文字ずつ検査しながら数える（#1756 の `parse_hex_color`）。
  `len()` を使うのは**バイトの予算**（IPC のサイズ・ファイルの大きさ）を見るときだけ
- 分けるなら位置を文字境界へ丸めてから: `s.floor_char_boundary(i)` → `split_at`
  （#1728 の検索欄）。**外から来た位置**（控えたファイル長・差し替えられたカーソル）は
  `s.get(i..)` で受け、`None`（範囲外か文字の途中）を「位置が無効」として扱う
  （#1757 の peer_messaging は縮んだときと同じく全文を見る）
- 先頭の 1 文字を変えるなら `chars()` で取る（#1757 の `capitalize_first`）
- ASCII と分かっている位置（直前の `starts_with('-')`・ASCII の区切り文字を `find` した
  位置・自分で作った 16 進文字列）は添字で切ってよい。番犬の視界にある場所では、同じ行か
  1 行上に `// 切り出し安全: <理由>` を書く
- **番犬・テストで目印の近傍を固定の幅で見るなら `tests/common/byte_window.rs` を通す**（#2043）:
  `after(src, at, 400)` / `before(src, at, 1200)` / `head(s, 80)`。端を**外側へ**文字境界まで
  広げる（最大 3 バイト）。`&src[at..at + 400]` は日本語のコメントを 1 行足しただけの無関係な PR で
  panic する（#2020 の `agent_resume_watchdog`）。手で `while !is_char_boundary(end) { end -= 1 }`
  と内側へ丸めるのも採らない（端にあった目印が窓から外れ、番犬が黙って見なくなる向き）
- **製品ファイルの `#[cfg(test)]` の窓は std の丸めで外側へ広げる**（#1790。`byte_window` は
  `crates/*/tests/` からしか `#[path]` で取り込めない）: 終端は `&src[at..src.ceil_char_boundary(at + 1200)]`、
  始端は `src.floor_char_boundary(at.saturating_sub(N))`、見つからないときの上限は
  `.unwrap_or(body.ceil_char_boundary(8000))`。幅が末尾を越えても文字列の端で止まる
- 本番コードで丸めるなら `floor_char_boundary` / `ceil_char_boundary` を直接書く（手書きの
  `while !is_char_boundary` は結果が同じでも番犬から丸めに見えない。#1790 で 4 か所を置き換えた）。
  `Vec` / スライスの切り出しは、型が書けるなら宣言に型を書く（`let bytes: Vec<u8> = …`）と番犬が
  文字列ではないと読める

機械強制は 4 本。`crates/tako-control/tests/issue1728_byte_truncate_watchdog.rs` は
`preview_render.rs` の先頭からの範囲添字を**すべて**落とし、
`issue1746_cli_byte_slice_watchdog.rs` は tako-cli の範囲添字に**丸めか理由コメント**を
求める。範囲添字の検出と分類は共有部品 `crates/tako-control/tests/common/range_index.rs` の
1 実装（#1757 / #1790）なので、番犬を足すときはこれを `#[path]` で取り込む（検出器を写さない）。
`issue2043_byte_window_watchdog.rs` は `crates/*/tests/` の**固定幅の窓**（終端が「起点 + 固定値」・
始端が「終点 − 固定値」・先頭から固定値まで。`.get(a..b)` も同じ）に `byte_window` か丸めか
理由コメントを求める。2026-10-16 の洗い出しで直したのは 10 ファイル 12 か所。
`issue1790_byte_index_repo_watchdog.rs` は**製品ファイル全体**（`crates/*/src/` の `.rs` すべて）を
見る。本番の領域は**危ない型**（固定幅の窓・境界が数値リテラルそのもの・`.min(` を含む・
`len()` から引く）に、テストの領域（`#[cfg(test)]` の中と `#[cfg(test)] mod x;` で読むファイル）は
`crates/*/tests/` と同じ固定幅の窓に、丸めか理由コメントを求める。`[i + 1..]`（`find` した区切りの
次）のような可変の位置は数えない（既知の穴。多くは ASCII の区切りで、全部に理由を書かせると
理由コメントが読まれなくなる）。2026-10-16 の仕分けは 100 件（直した 10 = 偽 LSP 1・テストの窓 5・
手書きの丸めの置き換え 4 / 宣言に型を書いた 14 / 理由コメント 60 / 分類器が文字列ではないと
読めるようになった 16）で、本番の経路で多バイト文字で落ちうるものは 0 件だった
（偽 LSP の `%xx` の復号だけが `%` の直後の日本語で panic した）。

形と受け手の分類（`range_index::sites`）は 2 本の番犬が共有する。受け手が文字列ではないと読めるもの
（**行の窓**）は通す: 宣言の型が `Vec` / スライス / 配列・`vec![…]` / `collect::<Vec<…>>()` /
`….to_vec()` / `….as_bytes()` / `[0u8; 512]` で作った・切り出しの直後が `.iter()` / `.join(` 等・
受け手が `….as_bytes()`。起点が `enumerate()` / `position(` の添字なら行の窓と読むのはテストの窓だけ
（本番では `s.bytes().enumerate()` の位置で文字列を切る形まで通してしまう）

**`split_at` 系も同じ**（#3031）: `s.split_at(n)` / `split_at_mut(n)` / `split_off(n)` / `truncate(n)` は
受け手が文字列なら `n` が文字の途中で panic する。#3031 は verbatim の判定 `path.split_at(prefix.len())`
（前置きの長さで切ってから一致を見る）が、ドライブ直下が日本語のパス（`C:\作業\repo` の 8 バイト目 =
「業」の途中）で落ちた（Windows の `canonicalize` を通る操作と worker の信頼の鍵の全部が届く）。
切る前に境界を確かめる: 境界でなければ切らないなら `s.split_at_checked(n)?` / `s.get(..n)`、
丸めてよいなら `s.split_at(s.floor_char_boundary(n))`。#1790 の番犬は本番の領域の `split_at` 系のうち
**数値の長さで切る形**（数値・定数の位置・`.min(`・`len()` から引く / 割る・**受け手とは別の値の長さ**）を
落とす（`range_index::cut_sites`）。通すのは位置の丸め・`split_at_checked`・手前 5 行以内の
`.is_char_boundary(`・受け手を削った長さ（`s.trim_end().len()` / `s.len() - s.trim_start().len()`）・
`Vec` / スライスの受け手（宣言の型・同じファイルの構造体のフィールドの型）・理由コメント。
`find` / `rfind` の答えの変数で切る形（`rest.split_at(at)`）は範囲添字と同じく数えない（既知の穴）

## 一括 dismiss に食われないクリック要素の作り方（Issue #496 / #503）

ルート div の `on_mouse_down` は `clear_text_input_focus()` を呼び、テキスト入力フラグと
メニュー開閉状態をまとめて落とす（#503 の「キー入力が奪われたまま残る」対策 +
メニュー外クリックで閉じる dismiss 経路）。GPUI の配送は **`mouse_down` → `mouse_up` →
`click`** の順なので、次の規約を守らないとクリックが構造的に死ぬ。

- **`clear_text_input_focus()` が落とす状態に依存して描かれるクリック要素は、必ず
  `on_mouse_down` で `cx.stop_propagation()` する**。守らないと押下の mouse_down で
  自分が消え、`on_click` が一度も発火しない（#496 のコンフリクト解消エージェント 3 択が
  merge 時から GUI で動いていなかった。CLI / MCP の同じ dispatch は動くので気付けない）
- トグルボタン（開閉を反転する側）も同じ。守らないと mouse_down で `false` に落ちた直後に
  `on_click` が `!false` = `true` にするので、**開いた状態から閉じられない**
- 実装の正は `starter.rs` のプロファイル選択メニュー（項目に `stop_propagation`、
  背面に全画面 dismiss div）と、git コミット入力欄（`right_panel.rs`）
- 回帰は**合成マウス**で押さえる。`self_test::click_at` が実 OS マウスと同じ
  `PlatformInput`（MouseMove → MouseDown → MouseUp）を流すので、GPUI のヒットテストと
  リスナー配線まで通る。ハンドラを直呼びするテストではこの型のバグを検出できない

## アプリ内テキスト入力は `TextField` を通す（Issue #1450 / #1459）

ターミナルの外（右パネル・サイドバー）にある手書きのテキスト入力は、**本文の `String` +
バイトオフセットのキャレット**という同じ状態を持ち、`floor_char_boundary` で境界へ丸めてから
backspace / delete / 左右 / Home / End / 挿入をする同じコードになる。放っておくと画面が増える
たびにコピーで増え、**片方だけ直した境界バグがもう片方に残る**（#494 の panic が典型で、
右パネルには移送前まで同型の実装が 2 本あった）。

- 状態は `tako-app` の `text_field::TextField`（GPUI 非依存）に持たせ、編集は
  `handle_edit_key` / `insert` / `backspace` / `move_*` を通す。画面側でキャレットを動かさない
- **キーの割り当てはここに置かない**。`enter` が改行か送信か、`escape` が何を閉じるか、
  `⌘V` をどう捌くかは画面ごとに違う。各画面は自分の割り当てを先に見て、**残りを渡す**
  （`handle_edit_key` の戻り値は「編集操作だったか」であって「打鍵を消費したか」ではない）
- 描画で本文を前後に割るときは `split_at_caret()`（丸めが中に閉じている）。生のカーソルを
  `split_at` へ渡すと文字の途中で切って panic し、GPUI の描画中なのでアプリごと落ちる
- 丸めの `floor_char_boundary` は `text_field.rs` の**非公開関数**（#1459）。外へ公開すると
  「呼び出し側で丸めてから自前で drain する」実装が再び生える
- 上限に当たったら `insert` が `false` を返す。**黙って捨てずに理由を画面へ出す**（#1399 系）
- 番犬は `crates/tako-control/tests/issue1450b2_tasks_panel_watchdog.rs`。
  `tasks_panel.rs` / `right_panel.rs` に `floor_char_boundary` / `.drain(` / `char_indices()`
  が現れたら `file:line` で名指しする（**猶予表は空** = 走査は全面適用）
- **打鍵を握る入力欄を足したら IME の宛先（`AppTextInput`）にも載せる**（#561 / #1725 / #1750。
  同じ型が 3 回起きた）。載せないと英数モードでは動いて見えるのに、かなモードでは GPUI が印字キーを
  IME へ先に渡すので**変換だけがターミナルへ流れる**（目視では気づけない）。`app_text_input` の
  優先順位は `handle_key` と同じ順、打鍵・⌘V・IME の確定・unmark の 4 経路は 1 つの挿入関数、
  閉じる出口は `discard_app_text_ime` でその欄宛ての変換を捨てる。番犬は
  `issue1725_tree_inline_input_watchdog`（ツリー）/ `issue1750_palette_web_ime_watchdog`（パレット・Web の 2 欄）

## UI に絵文字を使わない・印は描画プリミティブで描く（Issue #217 / #1536 / #1579）

tako が描く UI に絵文字を置かない（ユーザーの確定方針）。理由は 2 つで、**安っぽく見える**ことと
**フォント依存で描画が揺れる**こと（同じ文字が環境によってカラー絵文字・白黒グリフ・豆腐の
どれにもなる）。

- 印が要る場所は `gpui::svg()` に **SVG のパス**を渡す。アセットは
  `crates/tako-app/assets/icons/ui/*.svg`・定数は `file_icons::ui_icon`。
  **定数を足したら `EMBEDDED_ASSETS` の `ui_asset!` にも足す**
  （漏れると描画時に無言で消える。`file_icons` の埋め込み検査が落とす = #562）
- 色は `svg()` へ `.text_color(...)` で渡す（アセット側の `stroke` / `fill` は目印で、
  GPUI はマスクとして描く）。寸法は `.w(px(..)).h(px(..))` で**必ず明示する**
  （文字と違って親の `text_size` では決まらない）
- 意味が文字で足りるものは**短い文字ラベル**にする。印 + 語で出すなら、カタログ
  （`ui_text`）には**語だけ**を置き、印は render 側で `svg()` を横に並べる
  （カタログへ記号を混ぜると日英の両方に同じ記号が写って増える）
- **異体字セレクタで逃げない**。`▶\u{fe0e}` のように「絵文字をテキスト表示へ倒す」書き方は
  フォント次第で効かないので、番犬は U+25B6 を絵文字として落とす（#1536 で実在した形）
- **絵文字でなくても、印として置くなら止める**（#1579）。`×`（U+00D7）を閉じるボタンに、
  `●`（U+25CF）をライブ印に、`⎇`（U+2387）を tmux バッジに使うのは、Emoji プロパティを
  持たなくても**意味を字形に預ける**形になる。`⎇` は多くのフォントに無く豆腐（□）になり、
  `×` / `●` は太さ・大きさ・ベースライン位置がフォントごとに違うので、隣に並べた
  `svg()` のアイコンと揃わない
- **同じ文字を文中の記号として使うのは正しい**（「20 × 300ms」「612×792 のページ」「A → B」・
  罫線）。だから #1579 は #1536 と違って「ソースのどこにあっても落とす」形にはしない
- **ユーザーのデータは対象外**（タブ名に付けた絵文字・ターミナルの中身・ペインログ）。
  tako が「描く文字」と「預かる文字」を混ぜない

### 機械強制

- 判定の正本は **`tako_core::emoji::is_emoji` の 1 実装**（Unicode の Emoji プロパティ。
  U+1F000〜U+1FAFF と U+2600〜U+27BF は**ブロックごと**採る意図的な過剰検出）。
  `ui_text` のカタログ検査（`all_texts_have_both_languages_and_no_emoji`）と番犬
  `issue1536_no_emoji_ui_watchdog` の**両方がこれを呼ぶ**ので、片方だけ範囲が動かない
- 番犬は `crates/tako-app/src` の全 `.rs` を走査し、**本番コードの文字列リテラルの中身だけ**を
  見る（テスト領域は `production_range::scan`・コメントは `code_view::literals_only` が落とす）。
  `\u{XXXX}` の書き方も復号して見るので、生の文字を避けても素通りしない
- **コメントは対象外**。規約や理由の説明文に禁止文字そのものを書けなくなるため
- 例外は `ALLOW` へ **ファイル × 文字 × 件数 × 理由**で載せる。件数まで持つので、
  同じファイルに別の絵文字が増えても・同じ絵文字が 1 個増えても落ちる。
  現状の例外は `main.rs` のセルフテストが流し込む**ターミナル / claude TUI の画面データ**だけ
  （その文字が出ること自体が検証対象なので消せない）
- **印代わりのグリフ**（#1579）は判定も走査も別に持つ。判定は
  `tako_core::emoji::is_icon_glyph`（`is_emoji` と**同じ 1 ファイル**に置く。範囲の議論を
  1 箇所へ集めるため）、番犬は `issue1579_ui_glyph_icon_watchdog`。表は**明示**で持ち、
  範囲では採らない（`▾` U+25BE / `▸` U+25B8 は `●` と同じブロックにいるのに診断メッセージで
  使われている。**足すときは実測してから足す**）
- #1579 の番犬が見るのは**画面へ出る 2 経路だけ**: GPUI の子要素シンク
  （`CHILD_SINKS` = `.child(..)` / `.children(..)`。綴り違いの抜け道を残さないよう表で持つ）へ
  渡る文字列リテラルと、`crates/tako-app/src/ui_text/` 配下の本番リテラル
  （カタログは全文が画面へ出る）。
  この絞り込みのおかげで**許可リストが 1 件も要らない** —— セルフテストの check ラベル
  （`"ペインの × ボタンで kill"`）や診断メッセージは素通りする。
  例外を足したくなったら、それは UI へ印を出そうとしている合図
- 印を実際に描けているかは**実ピクセルで確かめる**（`ui_asset!` の登録漏れは GPUI が
  無言で何も描かない = #562）。`bash scripts/test-glyph-icon-1579.sh`
  （visual-test の `TAKO_VISUAL_ONLY=glyph-icon` 節。ピン留めプレビューのタイトルバーに
  ライブ印と閉じるが並ぶので 1 枚で両方読める）

## UI アニメーションは「いつ終わるか」を決めてから足す（Issue #945）

GPUI の `AnimationElement` は、**アニメーションが終わっていないフレームで毎回**
`window.request_animation_frame()` を呼ぶ（`gpui/src/elements/animation.rs` の
`if !done { window.request_animation_frame(); }`）。つまり動いているアニメーションが
1 個でもあるあいだ、**アプリはアイドルフレームに到達しない** —— #782 / #786 / #801 /
#803 で削った「毎フレームの固定費」がそこで丸ごと復活する。

- **`Animation::new(..).repeat()` は永久に `done` にならない**。状態に紐づけて
  `repeat()` を出すなら、その状態が**必ず短時間で解ける**ことまで確かめる。
  タブの実行中ドット（#217）は `CommandState::Running` に紐づいていたが、
  エージェント（claude / codex）はフォアグラウンドで走り続けるのでセッションが
  終わるまで解けず、脈動が恒久化していた（実測: 出力ゼロのペイン 1 枚で
  tako 自身が **19.09% → 2.93%**）
- 「走り始めた」ような**合図**は oneshot（`repeat()` なし）で有限回にする。
  GPUI は完了フレームで `done` を立てて要求を止め、以後 `delta` は 1.0 に貼り付く。
  **`delta = 0.0` と `1.0` の見た目を同じにしておく**こと（そうしないと脈動が
  終わった瞬間に色が飛ぶ）。実装の正は `tab_bar.rs` の `tab_dot_opacity`
- **再開は element state の寿命に任せる**。GPUI は「そのフレームで描かれなかった
  element state」を捨てるので、条件が false になって要素ごと消えれば、次に true へ
  戻ったとき同じ id でも状態は作り直される（= アニメーションがやり直される）
- 回帰は**アニメーターが計算した値**で押さえる。「実際に描かれたフレーム数」は
  ディスプレイリンクが動かない環境（蓋閉じ・ヘッドレス）で両アームとも 0 になり、
  検出力が消える。「時間を空けて描き直しても値が動かない」= `done` = 要求も止まっている、
  と言い切れる（セルフテスト項目 128）

## OS で変わる値は「両方の列を持つ 1 枚の表」にする（Issue #1655 / #1616）

`cfg(windows)` で本体を出し分けると、**macOS のビルドにもう片方が存在しない**ので、
macOS の単体から「Windows でどうなるか」を 1 マスも検査できない。Windows 実機の
CI ジョブでしか分からない値になり、壊れたことに気づくのが遅れる。

- **表は両 OS ぶんを 1 枚に持ち、`Platform` を引数で受ける純粋関数から引く**
  （`platform::support::MATRIX` / `platform::keys` / `platform::runner_defaults` が同じ形）。
  実行中の OS を見るのは `Platform::current()` を呼ぶ**入口の 1 行だけ**で、
  その中身が唯一の `cfg!` になる
- **同じ値の行は 1 回だけ書く**（`same(…)`）。差がある行だけを `split(…)` で書くと、
  表を読んだときに**差分がそのまま目に入る**
- **その OS で「置かない」と決めた行は表から消さない**。消すと「知らない」と
  「置かないと決めた」の区別が付かず、理由もユーザーへ届かない。理由を
  `Note`（日英）で持たせ、案内へそのまま載せる（対応マトリクスと同じ思想）
- **Windows へ渡すコマンド片は PowerShell 5.1 でも通る形だけ**にする。実行ペインは
  `platform::shell::run_pane_command` が起こす PowerShell で、既定シェルが pwsh 7 で
  なければ同梱の `powershell.exe`（5.1）へ落ちる。`&&` は pwsh 7 専用なので
  `;` + `if ($?) { … }` で書き、パスは `./` ではなく `.\`、生成物は `.exe` を付ける

## リポジトリの .ps1 は「5.1 で読める」か「理由を出して止まる」かを先頭で決める（Issue #2329）

Windows に最初から入っているのは Windows PowerShell 5.1 だけで、5.1 は **BOM の無い `.ps1` を
ANSI コードページ**（英語版 = CP1252 / 日本語版 = CP932）として読む。BOM の無い UTF-8 で日本語を
書くと、文字列やコメントの境目が崩れて構文エラーになる（CP932 では改行まで食われ、構文エラーも
出さずに次の行が消えることもある）。#2329 の着手時は installer の 5 本がすべてそうだった
（`verify-assets.ps1` は CP1252 で 22 件 / CP932 で 27 件）。リリースの経路は pwsh 7 だけなので
気づけない。そこで `.ps1` / `.psm1` はどれも次のどちらかにする:

- **(A) 5.1 でも読める = UTF-8 with BOM で保存する**。利用者（tako をインストールする人）が
  自分の手で走らせうるものはこちら。5.1（.NET Framework 4.x）に無い API も呼ばない
  （例: `[System.IO.Path]::GetRelativePath` は .NET Core 2.0 から。番犬が綴りで名指しする）
- **(B) pwsh 7 必須 = 1 行目を `#Requires -Version 7.0` にする**。開発者・CI・リリース作業だけが
  走らせるものはこちら。5.1 は構文解析のエラーより先に #Requires を確かめ、
  `ScriptRequiresUnmatchedPSVersion` で理由を出して止まる。**1 行目**に置くのは、それより前に
  非 ASCII があると ANSI の復号で行ごと食われうるため（2 行目以降の #Requires は番犬が認めない）。
  #Requires の塊と `<# .SYNOPSIS … #>` の間には**空行を 1 行**置く（行コメントが help の直前に
  隣接すると Get-Help が help を拾わず構文だけを返す。`# tako:run:` の行も同じ）
- どちらか迷ったら (A) に倒す。例外は番犬の `EXEMPT` の表だけ（理由を必ず書く）

| ファイル | 走らせる人（根拠） | 判断 |
|---|---|---|
| `installer/windows/build-installer.ps1` | CI（`release-windows.yml` の `pwsh -File`）と `release-windows.ps1`・`commands.md` の `pwsh -File` | (B) |
| `installer/windows/release-windows.ps1` | CI が使えないときのリリース作業（`AGENTS.md` / `release.sh` / `nightly-release.sh` の案内が `pwsh -File`） | (B) |
| `installer/windows/make-icon.ps1` | 開発者（`.ico` はコミット済み。`commands.md` の `pwsh -File`） | (B) |
| `installer/windows/lib/release-assets.ps1` | 上の 3 本と `verify-assets.ps1` が dot-source・`release_assets.rs` のテストが pwsh で | (B) |
| `installer/windows/lib/verify-assets.ps1` | CI（`shell: pwsh` で dot-source）と `release-windows.ps1`・`license_bundle_watchdog` が pwsh で | (B) |
| `installer/windows/lib/user-path.ps1` | `verify-assets.ps1` と `scripts/windows/test-setup-windows-2767.ps1` が dot-source（CI だけ。#2767） | (B) |
| `scripts/windows/test-setup-windows-2767.ps1` | CI の windows ジョブ（`ci.yml` の `pwsh -File`。#2767） | (B) |
| `scripts/windows/measure-window.ps1` | 開発者の実機計測。本文の Usage が `powershell -File`（5.1）で、もともと 5.1 向けに ASCII で書いてある | (A) |
| `scripts/windows/check-powershell51.ps1` | CI の windows ジョブが `shell: powershell`（5.1）で走らせる | (A) |
| `crates/tako-core/shell-integration/tako.ps1` | tako がペインの PowerShell（5.1 を含む）を起こすときにテキストとして読ませる（#2432。それまでは利用者の `$PROFILE` から読んでいた）。リポジトリの写しは `include_str!` のテンプレートで ASCII（番犬あり）、書き出し時に BOM を付ける | 例外（`EXEMPT`） |

- 番犬 `crates/tako-control/tests/powershell51_watchdog.rs` が全 `.ps1` を走査し、どちらでもない
  ファイルを名指しして落とす（新しく足したものにも当たる）。pwsh があれば
  `scripts/windows/check-powershell51.ps1` を走らせ、5.1 の読み方を写して（BOM が無ければ CP1252 と
  CP932 で復号して構文解析）宣言どおりかを見る
- 5.1 の実物での確認は CI の windows ジョブの段（`shell: powershell`）。(B) は一時 dir へ写した複製を
  `powershell.exe -File` で起こし、理由を出して止まるところまで見る。手元で同じことを見るには
  `pwsh -File scripts/windows/check-powershell51.ps1`（5.1 の読み方の写し）

## 器の中のシェルへ渡す前提は「名前の推測」に頼らない（Issue #1105）

器（tmux / psmux）のサーバーは**最初のクライアントの環境を引き継ぎ**、後続の
セッションもその stale な値を使う（実測: `ZDOTDIR=A` で起動したサーバー上に
`ZDOTDIR=B` のプロセスからセッションを作ると、中のシェルは A を見る。
`-e` で渡せば B を見る）。だから器の中のシェルに何かを伝えたいときは:

- **`new-session -e` で作成時に固定する**。正本は `backend::session_pinned_pairs`。
  「呼び出し元プロセスごとに違う値」はすべてここへ載せる。載せ忘れると、同じ socket 名に
  別インスタンスのサーバーが残っている環境でだけ**黙って**壊れる（#1105 はシェル統合の
  置き場がこれで、cwd 追従と コマンド状態が両方死んだ）
- **`options.env` を舐めるだけでは足りない**。シェル統合の env は
  `TerminalSession::spawn` が**外側 PTY**（= 器のクライアント）の env へ足すので、
  `wrap_options` からは見えない。正本（`shell_integration::env()`）から直接引くこと
- **「自分は tako の器の中か」を名前の接頭辞で推測させない**。#1105 まで統合スクリプトは
  `$TMUX` のソケット basename が `tako*` かで判定しており、`TAKO_TMUX_SOCKET` に
  別の名前を与えると OSC を DCS で包まず tmux に飲まれていた。tako が名前を明示する
  （`BACKEND_SOCKET_ENV`）ので、スクリプトはそれと突き合わせる。接頭辞は
  「この env を渡さない古い tako」用のフォールバックとしてだけ残す
- **検証スクリプトのソケット名も同じ罠を踏む**。使い捨てのソケットに `tk…` のような
  名前を付けると、製品が壊れていなくても OSC 系の項目だけが落ちて「main の回帰」に
  見える（#1105 の起票がまさにこれ）。**器のソケット名は `tako` で始める**か、
  診断行（項目 60 の `backend_socket_env`）で伝わっているかを確かめる
- 落ちたときに切り分けられるよう、診断は**段ごとの材料**を出す（#796）:
  器の label / 素通し設定の実値 / 置き場の期待値とセッションの実値 / サーバーの継承値 /
  器の同一性 / OSC 133 の状態 / ペイン末尾 / 待った時間 / load

## 実行ファイルの解決は「起動できる形」だけを返す（Issue #1372）

境界 B16（`tako_core::platform::exe`）は「どこに在るか（`find`）」と
「それは実行できるか（`is_executable_file`）」の 2 つの答えを持つ。
**この 2 つを食い違わせない**。`find` が返したパスは必ず `is_executable_file` を満たす。

- Windows の判定材料は**拡張子が `PATHEXT` に在るか**の 1 本（実行ビットという概念が無い）。
  `find` 側も同じ `has_executable_extension` を通し、**土台をそのまま採るのは
  名前が既に `PATHEXT` の拡張子を持つときだけ**にする（`psmux.exe` はそのまま、
  `claude` は `PATHEXT` の順序に従う）
- 「在れば採る」にすると **npm でグローバル導入した CLI が壊れる**。cmd-shim は
  `<name>`（`#!/bin/sh` のスクリプト）/ `<name>.cmd` / `<name>.ps1` の 3 つを置くので、
  裸のスクリプトが `.cmd` より先に採られて `Command::new` が
  「有効な Win32 アプリケーションではありません」で落ちる。**`tako setup` の「見つかった」
  判定だけは通る**ので「未検出」より原因が分かりにくい形になる（#1372 は claude / agy が全滅）
- **起動できないものは `None` を返す**（見つけたことにしない）。`.ps1` しか無い導入も同じ
  （既定の `PATHEXT` に `.PS1` は無い = 直接は起動できない）
- 素の名前へのフォールバック（`Command::new("gh")`）は **`.exe` しか足さない**
  （`std/src/sys/process/windows.rs` の `resolve_exe`。PATH 探索では拡張子が 1 つも
  無いときに `.exe` を足すだけ / パス指定は `.exe` を試して無ければ**足す前のパスを
  そのまま渡す**）。「Windows でも解決できる」の根拠にしてよいのは `.exe` の導入だけで、
  `platform_parity.rs` の B16 免除もその範囲で書く
- 判定は OS 非依存の純粋関数（`find_in_windows_path` / `resolve_with_pathext` /
  `has_executable_extension`）に置き、**macOS 上で走るテストで固定する**。
  整合テスト（`find` の戻り値が必ず `is_executable_file` を満たす）は
  パス指定の経路まで含めて拘束する
- **unix も同じ契約**（#1533 から）。`find` はログインシェルの `command -v` の答えのうち
  **実行できる絶対パスの行だけ**を採る（`pick_found_path`）。修正前は出力を丸ごと返していたので、
  シェルの組み込み（`command -v printf` → `printf`）・別名の定義・rc の挨拶文が「見つかった」に化けた。
  パス（`/` を含む名前）はシェルへ渡さずにその場で `is_executable_file` で確かめる

## 長生きするプロセスは素の名前で子を起こし続けない（Issue #2513）

素の名前（`Command::new("tailscale")`）は起こすたびに `posix_spawnp` が PATH を手前から試し、
**空振り 1 回ごとにカーネルが親の実行ファイルのままの子を一瞬作る**。install の差し替え
（`bundle_install` の `.tako-replace-<pid>`）で親の実行ファイルが消えた後は、その子を
AppleSystemPolicy が読めずに 1 本ずつ拒否する。記録されるパスは exec 先ではなく**親の**
実行ファイル（一時置き場のパス）なので、「tako が一時置き場から起こされている」と読み違えやすい。

- 実物（#2513）: install をまたいで生き残った `tako remote serve` daemon の serve 監視
  （30 秒ごとに `tailscale` を 2 回）が、PATH の手前 11 エントリで空振りして **22 本 / 31 秒**。
  daemon は GUI の再起動では入れ替わらないので、daemon を止めるまで 15 時間続いた
- **周期的に・長く子を起こす口は、起こす前に絶対パスへ寄せる**。引き方は境界 B16 の
  `exe::find_in_process_path`（このプロセスの PATH を `posix_spawnp` と同じ順で見る・子を起こさない）。
  tailscale は検出の正本（`tailscale::pick_candidate`）が引いた絶対パスを答えに載せる
  （A/B は `TAKO_2513_LEGACY=1`・番犬 `crates/tako-control/tests/issue2513_tailscale_spawn_path_watchdog.rs`）
- 再現は実行中のプロセスを本物の `install_bundle_in_place` で差し替え、
  `log show --predicate 'eventMessage CONTAINS "<作業 dir>"'` の `would not allow process` を数える
  （絶対パスの spawn と PATH で当たった 1 回は記録されない・差し替えない対照は 0 件）。
  **差し替えは対象のプロセスの起動から 1 秒以上置く**（#2538 の実測: 起動の 0.3 秒後に差し替えたプロセスは
  その後の空振りが 1 件も拒否されず、1 秒後なら空振りの数だけ拒否される = 起動の直後に差し替える再現は
  修正前でも 0 件の偽の対照になる）
- **GUI も同じ**（#2519）: git / tmux の場所の解決（`bin_resolve`）が PATH で当たった名前を素の名前のまま
  持っていたので、2 秒ごとの定期更新（tmux 一覧・ファイルツリー・git・ペインログ）が install から GUI の
  再起動までの間 **876〜1,448 件 / install** の拒否を積んだ（本番の GUI の PATH は `/opt/homebrew/bin` が
  12 番目 = 1 回 11 本）。いまの形と、持った絶対パスが古くならないか:
  - **git / tmux**（`git_bin()` / `tmux_bin()`）: PATH の段は `find_in_process_path` で引いた絶対パスで
    `--version` を試し、通ればそれを `bin_resolve::Held` に持つ。持つのは PATH のエントリを繋いだパス
    （symlink を解かない）なので `brew upgrade` をまたいでも同じ場所を指す。起こす直前に `Held::current` が
    stat 1 回で在るかを見て、消えていたら素の名前へ戻る（= 修正前の起こし方）。起動後に PATH の手前へ
    別の版が入っても GUI の再起動までは持った場所を使う（既知の場所・ログインシェルの段が前から持つ
    性質と同じ。tmux は動いている器のサーバーと版が揃い続ける側に倒れる）
  - **それ以外の周期の口**（codex / agy の会話 ID の `lsof` = 30 秒ごと × ペイン・スリープ防止の
    `sudo` / `pmset`）: `exe::resolve_for_spawn` で**起こすたびに**引き直す（子を起こさず
    ディレクトリを順に見るだけ。持たないので古くならない）
  - GUI のプロセスの PATH は起動時の値のまま変わらない（tako-app は自分の PATH を書き換えない）。
    変わるのはファイルシステムの側だけなので、上の 2 つで素の名前と同じ場所に当たる
  - **PATH で引けない素の名前は unix では起こさない**（開け直し。10/30 の本番）: Dock から起こした GUI の
    PATH は `/usr/bin:/bin:/usr/sbin:/sbin` の 4 エントリ。remote daemon の稼働中は 2 秒ごとの
    `refresh_remote_state` が `remote::daemon_status` を 2 回（そのまま + `admin_request` の中）呼び、
    そのたびに `survey_variants` → `find_tailscale` → `tailscale::pick_candidate` が「引けなければ素の名前の
    まま試す」で `tailscale --version` を起こして 4 エントリぶん空振りしていた（答えは後ろの固定の候補で
    決まる無駄撃ち。差し替えの後は 2 秒ごとに 4 件 × 2 = 1,220 件 / 315 秒）。`find_in_process_path` は
    `posix_spawnp` と同じ PATH を同じ順で見るので、引けない名前を起こしても空振りして「無い」に終わるだけ。
    素の名前のまま試すのは引けないことが「PATH に無い」を意味しないとき（Windows・A/B）だけ
    （`tailscale::try_unresolved_bare`）。起こさなかった素の名前も、動く候補が無ければ最後にログインシェルで
    引き直す（#1816 の段は変わらない）。PATH の相対エントリ・空エントリにだけ在る CLI は試さない
  - **アプリ内更新の `brew` / `gh`**（#3018）: 1 日 1 回と見ていたが、本番では 6 時間おきに `tako update` が
    叩かれていた。いまは `update_checker::update_cli` が `find_in_process_path` で引いた絶対パスを
    上限つきの門番（`agent_probe::output_within`・10 秒）で待ち（PATH に無ければ起こさない）、適用・修復の
    `brew` も `resolve_for_spawn` で起こす。素の名前は A/B（`TAKO_3018_LEGACY=1`）の腕（`*_legacy`）だけ
    （番犬 `crates/tako-control/tests/issue3018_update_offload_watchdog.rs`）
  - 縛らない口: ユーザー操作で 1 回（`open` / `osascript` / Code Runner / LSP の起動）・オプトインの送信（telemetry の `hostname` 等）・macOS で届かない落ち先
    （`agents` の `ps` は libproc が先に答える）・既に絶対パスかログインシェルで引く口（claude・ssh・
    ffmpeg・`/bin/ps`・`/usr/bin/ditto`）。ログインシェルで引く口を周期の経路から呼ぶなら、答え（絶対パス）を
    覚えて毎回ログインシェルを起こさない（claude = #1968 の `stale_binary::WHICH_MEMO`・ssh / sftp = #2980 の
    `remote_fs::SSH_BIN_MEMO`。まだ実行できる限り使い回し・600 秒で引き直し・見つからないは 60 秒。
    #2980 はログインシェルの打ち切りを覚えない = `exe::find_noting_timeout` で見分ける）。remote daemon の `hostname` はスマホの要求ごと（#2518 の範囲）。
    起動時に 1 回だけの口（`bin_resolve` の素の名前の `--version`・`backend` の `psmux -V`）は
    install の差し替えより前に終わるので縛らない
  - **洗い出しは実測で裏を取る**: 静的な洗い出し（#2522）は「どの状態で周期に乗るか」（remote daemon の
    稼働中だけ等）を落としやすい。隔離 GUI へ `posix_spawn` / `posix_spawnp` を横取りする dylib を
    `DYLD_INSERT_LIBRARIES` で積むと（cargo の debug ビルドは hardened runtime ではないので効く）、
    起こした名前・結果・呼び手のスタックが取れる。本番の状態（daemon の稼働等）は隔離 data dir の
    中で偽装する（`TAKO_REMOTE_STATE_DIR` を明示しないと隔離 GUI は自分専用の一時 dir を見る）
  - A/B は `TAKO_2519_LEGACY=1`（ゲートは `exe::issue2519_legacy` の 1 か所）。番犬
    `crates/tako-control/tests/issue2519_gui_spawn_path_watchdog.rs` が、git / tmux を絶対パスで持つこと
    （実ファイルと実 PATH）・周期の口の表・本番コードの素の `git` / `tmux` のリテラル・remote の状態の更新が
    通る口の表（`REMOTE_REFRESH`）・PATH に無い素の名前の tailscale を起こさないこと（相対エントリの先の
    偽物が印を残すかで見る）を file:line で見る。**周期の口を足したら表（`PERIODIC` / `REMOTE_REFRESH`）にも載せる**
  - **生死だけを知りたい口は `remote::daemon_status` を引かない**（#2539）: `daemon_status` は表示の欄
    （2 系統の同居の警告）のために `tailscale::survey_variants` で tailscale の CLI を最大 3 本
    （`--version` / `status --json` / `--socket … status --json`）起こす。GUI の 2 秒ごとの状態の更新は
    `remote::poll_admin_state`（生死は `remote::daemon_running` = PID ファイルと生存確認だけ。死んだ daemon の
    残骸の掃除は `daemon_status` と同じ `liveness` の 1 実装）を通り、`admin_request` と端末の操作
    （`devices_list` / `devices_revoke` / `devices_set_role`）も `daemon_running` で見る。修正前は daemon の
    稼働中、1 tick に 2 回（そのまま + `admin_request` の中）= 2 秒ごとに 6 本で、GUI はその結果を使っていなかった。
    `tako remote status` / MCP `tako_remote_status` は今も `daemon_status`（引いた時点で系統を調べる = 検知の
    遅れは無い）。A/B は `TAKO_2539_LEGACY=1`・番犬 `crates/tako-control/tests/issue2539_remote_poll_tailscale_watchdog.rs`
    （走査 + 偽の tailscale での実測）・実測の手順は `scripts/measure-remote-poll-2539.sh`
- **`tako queue` の包みも同じ**（#2538）: install の前から順番待ちしていた旧版の包みが、install の終わりで
  枠が空いた瞬間に利用者のコマンドを素の名前で起こし、PATH の空振りの数だけ拒否された（10/30 の 20:30 と
  21:23 の 2 回とも、待っていた包み 2 つ × 41 本 = 82 件。41 は包みを起こしたペインの PATH で cargo より前に
  あるエントリの数）。install の手順の側ではないことは、拒否の塊の時刻が待っていた包みの開始と秒まで一致し、
  差し替えの後に受け付けた包みは 0 件だったことで確かめた。周期ではなく待ち明けの 1 回だが、待ちは install を
  またぐ:
  - 受付の前に `exe::pin_before_wait` で argv[0] を引いて持ち（`queue_wrapper::Program`）、待ち明けも待たずに
    走る経路もそこを起こす。起こす時点で消えていれば素の名前（= 修正前の起こし方）
  - GUI の口（`find_in_process_path`）と違い、PATH の相対・空エントリも `posix_spawnp` と同じ順に見て、そこで
    先に当たるなら引かない（包みはカレントディレクトリを変えないので `./node_modules/.bin` 等は子に当たる。
    読み飛ばして後ろの絶対エントリへ寄せると、打った名前とは別の実行ファイルを起こす）
  - argv[0] は `CommandExt::arg0` で打った形のまま渡す（`ps`・`$0`・argv[0] で振る舞いを決める rustup の
    proxy）。`tako queue --json` の label は argv から組むので変わらない
  - A/B は `TAKO_2519_LEGACY=1`（「長生きするプロセスの素の名前の起動へ戻す」で同じ意味）。番犬
    `crates/tako-control/tests/issue2538_queue_wrapper_spawn_path_watchdog.rs` が `Command::new` の場所・
    受付より前に引くこと（file:line）と、待ちの間に PATH の手前へ入った別物を起こさないこと（実ファイル・
    実 PATH）を見る

## OS に何かを「開かせる」前に形を確かめる（Issue #1376 / #1371）

境界 B8（`os_integration::open_url`）が呼ぶのは **OS の既定ハンドラ**（macOS の `open` /
Windows の `ShellExecuteW`）で、これは「URL を開く API」ではなく**何でも開く API**。
`file:///…`・UNC パス（`\\host\share\payload.exe`）・`C:\payload.exe`・`/usr/bin/…` を
渡せば素直に起動する。tako が開く文字列は**全部が第三者由来**（画面 / md / PDF の
リンク注釈 / 提案チップ）なので、渡す前に形を確かめるのは任意ではない。

- **判定は `tako_core::url_guard` の 1 実装**。経路ごとに `starts_with("http")` を
  書かない（書いた瞬間に「片方だけ緩い」が生まれる = #1376 の PDF と提案チップがそれ）
- **2 段で守る**。経路側（`check_browser_url` = http / https）+ 境界側
  （`check_os_handler_url` = 許可集合）。片方を 1 行外しても穴にならない形にする
- **許可集合を増やすのは「tako 自身が組み立てた URL」だけ**。呼び出し元の棚卸しを
  `OS_HANDLER_SCHEMES` の doc へ書いてから足す
- **1 文字のスキームは URL と見ない**（ドライブレター）。RFC 3986 上は合法でも
  実在しないので、通すとローカルの実行ファイルが「URL」になる
- **弾いたら黙って捨てない**。GUI の `eprintln!` は誰も読めないので「押しても無言」に
  なる（#1283 と同じ穴）。共有の通知欄（`remote_notice`）へ `tr!` を通した 1 行を出す
- **UI から dispatch を呼ぶ画面はすべて同じ通知欄**（#1399 / #1417）。`let _ = dispatch(..)` /
  `if result.is_ok()` で `Err` を捨てると、**ごみ箱移動やリネームの失敗が無言**になる
  （ラベルは削除を約束しているのに消えず理由も出ない / 打った名前ごと消える）。
  出し口は `sidebar::notify_ui_failure` の 1 実装で、リモート行（#919）と同じ
  `set_remote_notice` へ寄せる。**画面は増えても口は増やさない**: 画面の区別は
  `sidebar::NoticeArea`（persist.log の `area=` と A/B の逃げ道の選択に使う）だけで持ち、
  呼ぶのは `notify_ui_dispatch_failed` 1 本にする（#1417 で右パネルの tmux window 切替と
  プレビューの目次 / ページ移動を同じ口へ寄せた）。番犬は `issue1399_tree_notice_watchdog`
  （UI モジュールの dispatch 呼び出しを走査し、捨てている箇所を file:line で名指す。
  `KNOWN_DISCARDED` は #1417 で**空**になった = 新しい画面で捨てたら必ず落ちる）
- **通知欄は高さで止め、ツリーの通知はパスを縮める**（#2760）。dispatch の文面は CLI / MCP と同じ
  （絶対パス入り）なので、ツリーの通知は `notify_ui_failure` の中で `tree_notice_text`（正本
  `tako_core::paths::shorten_paths_in_text` = ルートからの相対・ルートの外はホームを `~`・括弧の中の
  `A → A` は `A`）を通してから出す。**dispatch の文面のほうを縮めない**（CLI / MCP の応答の値が
  変わる）。通知欄は `NOTICE_MAX_H`（本文 `NOTICE_MAX_LINES` 行）で止まり、超えた分は中でスクロール
  （`notice_scroll`）。新しい種類の長い通知を足しても、ツリーの行を窓の外へ押し出さない。
  番犬 `issue2760_tree_notice_height_watchdog`
- **ペインの頭に積む帯は本文を全部隠さない**（#2751）。理由の文（長いパス・取得の失敗の詳細）を載せる帯は、
  狭いペインで折り返すと高さいっぱいまで伸びる。言語サーバの帯は文の器に高さの上限
  （`lsp_status_ui::bar_text_max_h` = ペインの高さの 1/3 まで・本文がペインの高さの半分を下回らない範囲）を置き、
  超えた分は器の中でスクロール、**ボタンの行は器の外**（はみ出しても押せる）。文を縮めて画面と
  `tako lsp status` の文をずらすのではなく、高さで止める。番犬 `issue2751_lsp_band_cap_watchdog`
- **クリックの中身は `render` のクロージャから切り出す**（#1417）。合成マウスイベントは
  GPUI へ届かないことがあるので、`on_click` の中に直接書くと**押した経路をセルフテストから
  叩けない**（前後比較が取れない = #1399 で「その間の 1 行」が未検証として残った形）。
  名前を付けて `on_click` はそれを呼ぶだけにし、セルフテストは同じ名前を叩く
- **診断へリンク文字列そのものを出さない**。PDF / 画面の中身はペイン内容に相当するので、
  `persist.log` へ載せてよいのは理由の分類（`UrlBlocked`）だけ。dispatch 由来の失敗は
  `DispatchError::class()`（#1399）が分類を返すので、本文（パス・OS のエラー文）は
  通知欄にだけ出して診断には載せない
- 「シェルを経路に置かない」（#1371）はこれとは**別の話**。あちらは URL が途中で
  切れない話で、スキームの検査にはならない。両方が要る

## 起こした子は `Child` ごと捨てない（Issue #3048）

std の `Child` は drop で wait しない。tako には子をまとめて刈る仕組み（`waitpid(-1)`・SIGCHLD の無視）が
無いので、長生きするプロセス（GUI・remote daemon）が `.spawn()` の結果を捨てると、unix では終わった子が
ゾンビ（`<defunct>`）として親の終了まで残る（境界 B8 の `open` / `osascript` がリンクの ⌘クリック・通知の
1 回ごとに 1 つ残していた）。

- 待つなら上限つきの待ち（`tako_core::probe::wait_with_timeout`）、待たずに起こすなら刈り取り係
  （`tako_core::probe::reap_in_background`）へ渡す。境界 B8 は `os_integration::spawn_reaped` の 1 実装を通す
- 捨てる形（`.spawn()…map(|_| ())` / `.is_ok()` / `.is_err()`・`let _ = ….spawn()`・束縛しない
  `….spawn()?;`・`Ok(_)` で受ける `if let` / `match`）は番犬 `issue3048_spawn_reap_watchdog` が
  file:line で名指す。捨ててよい理由があるなら `// tako:spawn-drop-ok <理由>` を同じ行か 3 行上までに書く

## 他人の設定ファイルを読むときは「属さない位置」を持つ（Issue #1400）

`~/.ssh/config` のような**行の並びで塊が切り替わる**設定を読むとき、状態を
「いま開いている塊」の 1 値（`Option<T>`）で持つと、**知らないディレクティブが
塊を切り替えたときに気づけない**。#1400 はそれで、`Match` 行を `_ => {}` で
素通りさせていたため以降の `User` / `Port` が直前の `Host` へ付き、
`prod` の接続 argv が `ssh -p 2222 root@prod` へ化けていた（本物の `ssh prod` は
`Match host bastion` に一致しないのでその設定を使わない = **tako だけが別の宛先・
別ユーザーへ繋ぐ**）。パース結果は表示専用ではなく `dispatch::remote_ssh_argv` が
実際の argv にするので、誤読はそのまま接続先の誤りになる。

- **状態は 2 値以上で持つ**（`tako_core::ssh_config::Section` = `Unattached` / `Hosts`）。
  塊を切り替えるディレクティブ（`Match` / `Include`）は「どの `Host` にも属さない位置」へ
  倒し、以降の設定を**捨てる**。取りこぼす側へ倒すのは意図的で、
  **繋ぎ先が変わるより既定のまま繋ぐほうが安全**
- **キーワードは最初のトークンで切る**。行全体の最初の `=` で割ると、値に `=` を含む行
  （`Match exec "test -f a=b"`）でキーワードが読めず、その塊の切り替えが**まるごと抜ける**
- **`Include` は塊を閉じてから読む**。OpenSSH は取り込んだ側の `Host` 行が親ファイルの
  残りの解釈まで変えるので、親の塊を開いたまま続けると「取り込み先の Host 向けの設定」を
  親の Host へ付けてしまう（= 同じ穴の再発）
- **コメントと実装が食い違っていたら、まずどちらが正かを決める**。`Host web1 web2` は
  コメントが「各パターンを独立したエントリ」と言う一方で実装は先頭 1 つで `break` しており、
  `web2` が一覧から消えていた（コメント側を正として実装を合わせた）
- **読めなかった取り込みは黙って飛ばさない**。ただし**最上位のファイルが無いのは正常**
  （ssh config を持たないユーザー）なので警告しない。診断は
  [`SshConfigParse::warnings`] へ**返す**形にしてテストがログ無しで固定できるようにし、
  パスは `paths::shorten_home` を通す（実ホームを生で出さない = #927）
- **既知の限界**（doc コメントにも書いてある）: `Include` の `[...]` 文字クラスは展開しない /
  `~user` は解決しない / glob の照合は大文字小文字を区別する
- 番犬は `crates/tako-control/tests/issue1400_ssh_config_watchdog.rs`（6 つのアームが揃って
  いること・`Match` が塊を閉じること・`Host` のパターン走査に `break` が無いこと・
  `Section` が 2 値のままであること・**dispatch 側の argv の組み立てが tako-core の結合
  テストの写しと合っていること**）。挙動は `ssh_config::issue1400_tests::*`

## 「届き方」は型で分け、in-process を先に見る（Issue #1200）

ペインへ届く経路は 2 つしかない（`reach` の説明）。**tako-app が保持している
（in-process）**か、**器越し（detached）**か。`PaneReach` はこれを網羅 match で
扱わせるためにあるが、**その型を通らない経路を書くと規律が消える**。

#1200 はそれだった: `respond`（選択肢ダイアログへの応答）は入口でバックエンド
セッション名を必須にし、`reach::detached_session` へ直行していた。tmux は
`send-keys` でアウトオブプロセスにも送れるので macOS では成功してしまい、
**psmux（Windows）では生きているペインに対して必ず失敗**していた
（psmux は `detached_capture` を持つが**入力送出を持たない**）。器なしのペイン
（`TAKO_PERSIST=0`）には最初から応答できなかった。

### 書くときの決まり

- **ペインへ届く操作は必ず in-process を先に試す**。`reach` の入口
  （`PaneReach::resolve` / `dialog_access`）を通し、`tako_core::backend` の
  `detached()` を直接引かない
- **経路ごとに手順を書き分けない**。「画面を読む」「キーを送る」の 2 手だけを
  trait（`reach::DialogAccess`）で抽象し、検証・再試行・監査ログは
  1 実装（`dispatch::respond_via`）が両経路で共有する。書き分けると
  「macOS では番号キーで確定するが Windows では Enter も要る」のような差が生まれる
- **in-process のキー送出は自分で PTY へ書く**。器越しはキー名（`Enter` / `Down`）を
  器が解釈するが、in-process では落とす必要がある。語彙の正本は
  `tako_core::backend::key_name_bytes` の 1 箇所で、**落とせない名前は推測せず
  エラーにする**（適当なバイト列はダイアログを誤操作する）
- **`TerminalSession` はスレッドを越えられない**（`&mut` を要る操作を持つ）。
  バックグラウンドで走る応答ループ（#813 の自動復帰は数百 ms のスリープを挟む）へは
  `TerminalSession::access()` の `PaneAccess`（共有できるものだけを持つ手）を
  **UI スレッドで取り出して**渡す
- **どちらで届いたかを監査ログへ残す**（`[dialog-respond] route=in-process|detached`）。
  残っていないと「送ったのに効かない」の切り分けが画面の推測になる

### 残る縮退は 1 マスへ宣言する

psmux は入力送出を持たないので、**tako-app が保持していないペイン**（GUI 不在・
ペイン消失）へは Windows では応答できない。これは直せない差なので
`platform::support` の `tako_orchestrator_respond` を `Degraded` + 根拠つきで宣言する
（`Supported` のままにすると `PlatformFacts` 経由で system prompt へ誤情報が流れる）。

## 器へ渡した env は「器の中の全シェル」へ配られる（Issue #1199）

#1105 の続き。`new-session -e VAR=VAL` で固定した値は**そのセッションの中だけ**に
届く、という前提は**psmux では成り立たない**。実測（#1199）:

- psmux の `-e` は**サーバーのグローバル環境**へ入る（`show-environment -g` に
  `TAKO_PANE_ID` / `TAKO_OSC_SINK` が並ぶ。`show-environment -t <別セッション>` でも同じ値）
- psmux は**プリウォーム済みのシェルの一団**（`tmux server -s __warm__ …`）を持っており、
  その環境も同じ表から作られる。cwd はユーザーのホーム

つまり **tako がペイン固有として渡した値は、そのペインのシェル以外にも渡っている**。
「パスだけの待ち合わせ」（`<data_dir>/osc/<pane>.osc`）はこれで壊れた: ウォームプールの
シェルが同じファイルへ `OSC 7 <ホーム>` を書き、tako がペインをリサイズするたび
（psmux はプールもクライアントの寸法へ合わせるのでプロンプトが描き直る）
**ペインの cwd がホームへ巻き戻っていた**（#1199 = 機能不能。ファイルツリー・
ステータスバー・`tako list` の `panes[].cwd` が誤ったフォルダを指す）。

### 書くときの決まり

- **器の中で「自分だけの置き場」を env で決めない**。ペイン固有のはずの値は器の中で
  共有されている前提で設計する。待ち合わせ先には**書き手の同一性**を載せる
  （側路は `<pane>@p<pid>.osc`。規則の正本は `tako_core::osc_sink::resolve_writer_path`
  で、統合スクリプトはその写し。番犬 `osc_sink_writer_watchdog` が両方を突き合わせる）
- **同一性は器が割り振ったものを使う**。`TMUX_PANE` は器の実装次第で
  セッションを跨いで重複しうる（psmux はセッションごとにサーバープロセスを持つので
  `%0` が複数あり得る）。**pid は OS が一意にする**ので、器へ `#{pane_pid}` を 1 回聞くのが確実
- **器への問い合わせを増やさない**。`#{pane_pid}` は tty を引く既存の 1 回
  （`tmux_backend::pane_facts`）から一緒に採る
- **解決は冪等にして、解決後の値を env へ書き戻す**。ペインの中で起こした子シェル
  （入れ子の pwsh・ユーザー自身の tmux）が同じファイルを共有できないと、
  そこだけ cwd 追従が死ぬ
- **解決前のパスも読み続ける**。器を跨いで生き延びたペイン（`survives_app_exit`）の
  シェルは**更新前のスクリプト**を読み込んだままなので、そのシェルが起き直るまでは
  解決前のパスへ書く

### 切り分け方（実測で効いた手順）

1. tako 側の値（`tako list` の `panes[].cwd`）と**器の値**（`#{pane_current_path}`）を
   同じ瞬間に並べる。器が正しければ「情報は失われていない = tako の取り込みが壊れている」
2. **待ち合わせファイルの中身を毎段で 16 進で見る**。#1199 は「ホームの初回束
   （`133;A` + `OSC 7 <ホーム>` + `133;B`）へ**戻る**」が決め手だった
3. **ペインのシェルだけ黙らせる**（`tako send --pane N '$global:__takoSink = $null'`）。
   それでもファイルが復活するなら、書き手はペインのシェルではない。
   プロセスを止めずに書き手を切り分けられる（実機のプロセスを触らない）

## 「保留フラグ」と「それを回す人」を分けない（Issue #973）

`Context` が要る後処理（タイマー・PTY 起動・背景ジョブ）を dispatch から始めたいとき、
**「フラグを立てる関数」と「それを見て回す関数」を分けて呼び出し側に両方書かせる形**を
作らないこと。片方を呼び忘れた経路が**無音で死ぬ**（フラグは立つので状態は「保留中」に
見え、失敗もエラーも出ない）。

- #973 の実物: プレビュー編集の自動保存が `schedule_autosave`（保留フラグ）と
  `start_autosave_timer`（500ms 後に保存）に分かれており、後者を呼ぶのは GUI の入力経路
  （キー / ペースト / IME）だけだった。dispatch 経路（`edit replace` / `apply` / `undo` /
  `redo` = CLI / MCP）は保留に入ったまま誰も保存せず、`EditState::open` の既定が
  `autosave: true` なのに**一度も自動保存されなかった**（利用者からは「自動保存 ON なのに
  保存されていない」= データを失いかねない見え方）
- **入口は 1 本にする**。フラグとタイマーを同じ関数の中で始めれば呼び忘れが起きない
  （`drive_autosave`）
- できるなら**フラグそのものをやめて状態から導く**。「編集した人が申告する」のではなく
  「autosave が有効 + 編集中 + dirty なセッション」を毎回数えれば、**新しい編集経路は
  何もしなくてよい**（判定の正は `preview::autosave_due`。#966 のリモート既定 OFF のような
  例外も 1 箇所で効く）。判定を呼び出し側で書き直すと規則が 2 つ並ぶので番犬で止める
- 消化するのは**すべての経路が通る 1 箇所**へ置く。dispatch なら IPC の 1 ターンの後処理
  （`pending_attach` / `pending_writes` / `pending_highlights` と同じ場所）。番犬
  `crates/tako-control/tests/preview_autosave_watchdog.rs` が「フラグを立てる箇所が 1 つ」
  「それは入口の中」「IPC の 1 ターンが消化する」「旧 2 本立てが復活していない」を見る
- 検証は**フラグではなく結果**で押さえる。「保留に入った」ことを見るテストは旧実装でも
  通ってしまうので、**実 CLI でディスクの中身が変わるところまで**見る（セルフテスト項目 141。
  dispatch を直接叩くと消化する側を検証できない）

## CLI の出力はパイプの切断で panic させない（Issue #1758 / #1805）

**tako-core / tako-control / tako-cli / tako-app の `println!` / `print!` / `eprintln!` / `eprint!` は
std の版ではなく、各クレートの根の `#[macro_use] mod stdio;` が定義する同名マクロを指し、
実体はどれも `tako_core::stdio` の 1 実装（`out` / `err`）。** Rust は SIGPIPE を無視した
状態で main に入るので、std の版は読み手が先に閉じたパイプへの書き込み（EPIPE）で panic する。
修正前の実測: `tako agent-support --json | head -1` で panic メッセージ 2 つ
（`failed printing to stdout: Broken pipe` + `メインスレッドが異常終了した`）と終了コード 101。
93 バイトしか出さない `agent-support --agent claude --status unsupported` でも `| head -0` なら同じ。
Windows には SIGPIPE が無く、同じ場面は `ERROR_NO_DATA` = `ErrorKind::BrokenPipe` の Err で返る。
#1758 は tako-cli の出力だけを直したので、CLI の経路で走るライブラリ側の出力は残っていた
（#1805 の実測: stderr の読み手が閉じていると `tako task gate check` が
`acceptance_gates.rs` の `[gate check] command:` で panic し、終了コード 101・結果は stdout へ
1 バイトも出ない。同じ panic で `tako mcp serve` も `tools/call tako_task_gate_check` に
応答せず 101 で落ちていた）。

- **標準出力の切断 → そこで打ち切って終了コード 0**（ripgrep と同じ）。`resume_unwind` で
  巻き戻すので panic メッセージは出ず、`Drop` は panic のときと同じく走る。`main` が印
  （`tako_core::stdio::StdoutClosed`）を見て 0 を返す
- **標準エラーの切断 → その行を捨てて続ける**。打ち切ると `error: …` の後の 1 が 0 に化ける
- それ以外の書き込みエラー（書き先のディスクが一杯 等）は std と同じく panic
- **規則はプロセスの入口が採ったときだけ効く**: `tako` の main は両方
  （`stop_quietly_on_closed_stdout` / `drop_lines_on_closed_stderr`）、`tako-mcp` は標準エラーだけ
  （ブリッジの stdout はプロトコルの通り道で、書き込みの失敗はブリッジ自身が `Result` で扱う）。
  GUI（tako-app）は別の **GUI の規則**を採る（下の節 = #2936）。**テストのビルドは採らないので
  std の版と同じ**（テストハーネスの出力の捕捉もそのまま効く）
- **SIGPIPE を既定へ戻す案は採らない**: Windows に効かない / 同じバイナリの
  `tako remote serve`（起動情報を読んだ親が stdio のパイプを捨てる daemon）が 1 行の出力で
  プロセスごと死ぬ / `tako mcp serve` の終わり方が「シグナル死」になる

### `tako mcp serve` の終わり方（#1805 で決めた）

stdin の EOF → 0 / **クライアントが stdout の読み手を先に閉じた → 静かに 0**（痕跡は
persist.log へ `mcp serve: クライアントが stdout を閉じたので終わる` の 1 行。中身は書かない）/
それ以外の失敗 → `error: …` を出して 1。#1805 の前は読み手が閉じると
`error: stdout への書き込みに失敗: Broken pipe (os error 32)` を出して 1 だった。
クライアントの切断は tako の失敗ではないので、stdin の EOF と同じ扱いにそろえた。

クライアント側に影響が無い根拠（2026-10-18 の実測。接続の閉じ方を記録する偽 MCP サーバで）:
claude 2.1.301 のヘルスチェック（`claude mcp get`）は `tools/list` の直後に **SIGINT**、
codex 0.154.0 はセッションの終わりに **SIGTERM**、agy はセッションの終わりに **stdin を先に
閉じる**（stdout はまだ書ける = 修正前後とも EOF の経路で 0）。どのクライアントも
「生きたまま stdout だけを閉じて終了コードを読む」閉じ方をしない。この経路に入るのは
クライアントが落ちた / 殺されたとき（stdin と stdout が同時に閉じる）で、そのときは
終了コードを読む親がもう居ない。

### GUI の出力は書けない標準エラーで落とさない（Issue #2936）

**tako-app の main は 2 文目（`mark_product_process` の直後）で `tako_core::stdio::adopt_gui_rule()`
を採る。** GUI の規則は標準出力・標準エラーとも、書き込みの失敗を**種類によらず**捨てて続ける
（GUI の stdout / stderr は診断を流すだけで、読み手が居なくても失敗ではない）。std の版が黙って
捨てるのは「ハンドルが無い」（unix の EBADF / Windows の `ERROR_INVALID_HANDLE` = エクスプローラーから
起こした GUI）だけで、それ以外は panic して GUI ごと落ちていた。実測（11/16・Windows）: 予約タスクから
`Start-Process` で起こした GUI（親がすぐ終わり、受け継いだ std ハンドルが書けない別物を指した）が
器の取り合いの警告（`backend/psmux.rs` の `wrap_spawn`）で
`failed printing to stderr: アクセスが拒否されました。 (os error 5)` を出して落ちた。macOS でも
stderr の読み手が先に閉じたパイプなら EPIPE で同じことが起きる。

- 書けた分の出力は std の版と 1 バイトも変わらない（同じハンドル・同じ書式・同じ同期の書き込み。
  パイプ / ファイルへ向けた出力の新旧の一致はテストが見る）
- tako-core / tako-control の出力も GUI のプロセスでは同じ規則が効く（同じ `tako_core::stdio` を通る）
- A/B は `TAKO_2936_LEGACY=1`（採らない = 修正前の形）
- **比べて採らなかった案**: 起動時に stderr を検査して NUL へ向け直す案は、起動の後で壊れる場合
  （親が後から閉じたパイプ）を守れない。全 `eprintln!` を `let _ = writeln!(…)` へ置き換える案は、
  数が多く（tako-app だけで 1,200 か所超）後から足す行を書き方で縛るしかない。マクロの差し替えなら
  後から足す行も宣言の順だけで同じ口を通る。stderr を自前のパイプへ差し替えて転送する案は、
  終了の直前の行を落とし、GUI の stderr を受け継いだ子が GUI より長生きすると転送の先が消える
- 残り: gpui ほか外部のクレートの出力は差し替えが届かない（gpui の `eprintln!` はビルド時の
  環境変数 `TRACK_THREAD_BORROWS` を立てたときだけ、`println!` は macOS の未知の外観の 1 行だけで、
  普段の経路には無い）
- 番犬 `crates/tako-control/tests/issue2936_gui_stdio_watchdog.rs`: main の 2 文目・規則を採るのは
  GUI の入口だけ・GUI のプロセスのクレートの本番コードで標準出力・標準エラーのハンドルを直に取る
  場所の凍結表（`writeln!(io::stderr(), …).unwrap()` を名指す）・本番コードの `dbg!`。どれも
  `file:line` で名指す
- 実際に書けない標準エラー（読み手を閉じたパイプ・読み取り専用のハンドル = Windows の
  `ERROR_ACCESS_DENIED`）で走り切ることは、`crates/tako-core/tests/issue2936_gui_stdio.rs`
  （器の取り合いの警告）と tako-app の `stdio::tests`（代表の `eprintln!`）が子プロセスで見る
  （子の補助は `tako_core::test_child::run_broken_stderr_cases`。Windows は CI の名指しの段）

### 書くときの決まり

- `std::println!` / `std::eprintln!` と綴って差し替えを迂回しない（実体の `tako_core::stdio`
  だけが例外）。`#[macro_use] mod stdio;` は `tako-cli/src/main.rs`・`tako-cli/src/lib.rs`・
  `tako-control/src/lib.rs`・`tako-core/src/lib.rs`・`tako-app/src/main.rs` の**最初の `mod` 宣言**に
  置く（マクロは宣言より後ろにしか効かず、順を崩すと前にあるモジュールが黙って std の版へ戻る）。
  `src/bin/` の実行ファイルの根は lib の差し替えが届かない別のクレートなので、素の出力マクロを
  使わない（`tako-mcp` は `writeln!` で書いて失敗を捨てる）。番犬は
  `crates/tako-cli/tests/issue1758_broken_pipe.rs` の `出力マクロの宣言が他のmodより先にある` と
  `crates/tako-cli/tests/issue1805_lib_stdio.rs` の `ライブラリ側でstdの出力マクロを名指さない`
  （どちらも `file:line` で名指す。`tako-lsp-fake` は対象外）
- 入口のスレッド（`tako-main`）以外から標準出力へ出すなら、その join 側でも `StdoutClosed` を見る
  （見ずに `expect` するとそこで panic メッセージが出る）
- `stdout()` を自分で握って書く経路（`mcp serve` の `writeln!`）は従来どおり `Result` で返し、
  `BrokenPipe` だけを切断として扱う（`mcp_bridge::Stop`）
- 切断の扱いは実バイナリを起こす統合テスト（`issue1758_broken_pipe.rs` / `issue1805_lib_stdio.rs`）が、
  **子を起こす前に読み手を閉じたパイプ**（最初の書き込みで必ず EPIPE）と、パイプの容量を超える
  出力の 1 行読みで見る

## 外部コマンドを待つときは上限を持つ（Issue #1503）

**`Command::output()` / `Child::wait_with_output()` を「相手は必ず返る」前提で書かないこと。**
待ち時間の上限が無いので、相手が固まると呼んだ側も固まる。しかも probe（読み取りの
問い合わせ）は普段 0.1 秒で返るので、**壊れるまで誰も気づかない**。

- #1503 の実物: `tako setup` のエージェント CLI probe が全部 `.output()` だった。
  **`claude mcp list` は登録済みの MCP サーバへ 1 台ずつ繋いで健全性を見る**ので、
  サーバが 1 つ無応答だと返らなくなる。#1500 の棚卸し R4 では `tako setup` が
  **無言で 6 分固まり続け**、dispatch（GUI / MCP 経路）はボタンが永久に回った
- **待ちの 1 実装を通す**（`tako_core::probe::wait_with_timeout` /
  `output_with_timeout`）。呼び手が `.output()` を 1 行書き戻すだけで上限は消えるので、
  番犬 `issue1503_probe_timeout_watchdog` が素の `.output()` を file:line で落とし、
  **寄せ先が実際に呼んでいること**も同時に見る（#1496 の 2 本立て）
- **上限は絶対値で置き、根拠を実測で書く**。#1503 の既定 15 秒は
  `claude mcp list` の実測（MCP 13 サーバ登録の実機で 4.57 / 4.71 / 5.26 秒）の約 3 倍。
  「なんとなく」の値は伸ばす理由も縮める理由も後から作れない
- **上限を外す指定を作らない**。env（`TAKO_SETUP_PROBE_TIMEOUT_SECS`）は値を変えるだけで、
  **0 / 不正 / 空は既定へ落とす**。「0 = 無制限」を用意すると設定 1 つで症状が戻る
- **打ち切ったら必ず知らせる**。症状は「固まる」より先に「何も出ない」だった。
  文面（`[確認できません] {何を}（{N} 秒応答なし）`）と読み取り（`parse_notices`）を
  **同じ場所**に置くと、CLI が出した行を dispatch が拾って応答 JSON へ載せられる
  （開発不変条件: UI で分かることは MCP / CLI からも分かる）
- **読み切りにも同じ予算を掛ける**。`Command::output()` は子が終わっても、
  子が残した孫がパイプの書き手として居ると `read_to_end` から返らない。
  吸い出しは別スレッドへ出して **join しない**（join した時点で上限が無意味になる）。
  「少しだけ出してから固まる子」はパイプが詰まるので、`try_wait` のポーリングだけでも足りない
- **上限を持つ自前の待ちも残さない**（#1797）。`tailscale::run_tailscale_within` は上限こそ
  持っていたが、子が終わった後に吸い出しスレッドを **join していた**ので、tailscale が孫を残して
  終わると（孫がパイプの書き手のまま）上限を持たずに固まった。上限の有無だけでなく読み切りまで
  1 実装を通す。名札を自分で組み直す（`--socket <パス>` を載せない = #927）ときは `Outcome` の
  中身だけを受け取り、子の起動は寄せ先に任せる（番犬
  `crates/tako-control/tests/issue1797_tailscale_detect_single_source.rs`）
- **打ち切るのは読み取りだけの問い合わせに限る**。書き込み
  （`claude mcp add` は `~/.claude.json` を書く）を途中で kill すると利用者の設定を
  壊しうるので、#1503 では probe だけを打ち切る（残りは `.agent/plans` ではなく Issue で追う）
- **検証は状態で書く**（`.agent/conventions.md`「効果を測る単体テストは実時間で比べない」）。
  見るのは `Outcome` がどれか・応答に `timed_out` が載るか・**打ち切った子が残っていないか**で、
  所要そのものは assert にしない（実経路テストは外側の締め切りで殺し、所要は証拠として出す）
- **`OnceLock` の初期化の中で待つときは、待ちが他のスレッドへ伝染する**（#2151）。`git_bin()` /
  `tmux_bin()` の初回の解決（`tako_core::bin_resolve`）は `--version` とログインシェルの
  `command -v` を上限なしに待っており、rc が固まると最初に引いたスレッドだけでなく
  **同じ値を引く全スレッドが**初期化の完了を待った。初期化の全体に締め切りを 1 本置き
  （既定 5 秒・`TAKO_BIN_RESOLVE_TIMEOUT_SECS`。外せない）、子プロセスの段には残りだけを渡す。
  打ち切ったら次の段へ進み（最後は素の名前 = PATH）、理由を persist.log へ 1 行残す。tako-core は
  persist.log の書き手を持たないので、受け口は tako-app / tako CLI の main が
  `bin_resolve::set_notice_sink` で渡す（番犬 `crates/tako-control/tests/issue2151_bin_resolve_watchdog.rs`、
  実経路 `bash scripts/test-bin-resolve-timeout-2151.sh`、A/B `TAKO_2151_LEGACY=1`）
- **ログインシェル（`$SHELL -l -c …`）に尋ねるときは境界 B16 の 1 実装を通す**（#1532 / #1533）。
  実行ファイルの検出（`platform::exe::find`）とログインシェルの PATH の読み取りが上限なしの
  `.output()` で、`.zprofile` などが入力を待つ・眠り続けると setup・check-health・GUI の CLI 検出・
  stale binary・自動命名などの呼び手が無言で固まった。尋ねる口は `platform::exe::ask_login_shell`
  の 1 つだけで、`find` / `find_bounded` / `find_with_timeout` / `login_shell_path` / `bin_resolve` が
  そこを通る。上限は `probe::login_shell_timeout()`（既定 5 秒・`TAKO_LOGIN_SHELL_TIMEOUT_SECS`。外せない）。
  ログインシェルは**自分のプロセスグループ**で起こし（`probe::group_output_with_timeout`）、打ち切ったら
  rc が起こした孫ごと畳む（直接の子だけを kill すると `sleep` / `read` の孫が残る）。
  **打ち切ったら「見つからない / 未導入 / PATH に無い」と言わない**: 表示する呼び手（setup・
  `--check`・check-health・依存の検出）は `find_bounded` / `LoginShellPath` の `timeout` を受け取り、
  「確認できません（ログインシェルが N 秒で応答なし）」と言い分け、導入や PATH の書き込みへ進まない
  （`BootstrapState::step_unconfirmed` / `DepStatus::unconfirmed`）。`Option` しか返さない `find` は
  打ち切りを persist.log へ名前ごとに 1 行残す（受け口は `bin_resolve::set_notice_sink`）。番犬
  `crates/tako-control/tests/issue1533_login_shell_timeout_watchdog.rs`、実経路
  `bash scripts/test-login-shell-timeout-1532.sh`、A/B `TAKO_1532_LEGACY=1`
- **打ち切ったログインシェルのグループは TERM → 猶予 → KILL で畳む**（#2633）。いきなりグループごと
  SIGKILL すると rc の途中の処理が後片付けを走らせられない（`.zprofile` の `pyenv rehash` が持つ
  `shims/.pyenv-shim` が残り、以後のログインシェルの rehash がそれを 60 秒待つ。上限 5 秒の問い合わせは
  自分では片付けられず、残っている間の問い合わせが全部打ち切りになる = 修正前の実測で check-health の
  後続 5 本が全部「5 秒で応答なし」）。`probe::kill_on_timeout` はグループを率いる子ならグループへ
  **SIGTERM を 1 回だけ**送り（直接の子にも SIGKILL を送らない）、呼び手へはその場で返す。猶予
  （`probe::GROUP_TERM_GRACE` = 1 秒）の見張りと残りへの SIGKILL は刈り取り係
  `probe::reap_group_in_background` が持ち、**頭は判定が済むまで刈り取らない**（刈り取るとグループの番号が
  空いて別のグループへ SIGKILL を送りうる）。生き死には `kill(-pgid, 0)`（macOS は刈り取り前の頭だけだと
  EPERM・刈り取った後は ESRCH）。グループの判定・送り方・見張りの OS 差は境界 B5
  `tako_core::platform::process`（`signal_own_group` / `await_group_or_kill` / `kill_group`。#2860）が持ち、
  probe は A/B のゲートと猶予の値を渡して呼ぶだけ。番犬 `crates/tako-control/tests/issue2633_probe_group_term_watchdog.rs`、
  実経路 `bash scripts/measure-shutdown-hup-2633.sh`（`ONLY=c`）、A/B `TAKO_2633_LEGACY=1`
- **待つ子は既定のシグナルマスク（空）で起こす**（#2979）。子のマスクは起こしたスレッドから受け継がれ、
  GUI の背景の段（GCD のスレッド）は TERM / INT / HUP ほか 20 種をブロックしているので、そのまま起こすと
  上の打ち切りの SIGTERM が届かず、いつも猶予の後の SIGKILL になる。`probe::spawn_for_wait` は境界 B5 の
  `spawn_with_default_sigmask` の中で起こす（`spawn` の間だけスレッドのマスクを空にしてガードの drop で戻す。
  `pre_exec` で戻すと std が fork 経路へ落ちて spawn 1 回が約 0.65 ms 重くなる）。打ち切りで TERM を受ける子
  （`lead_own_group` で起こす子）は `spawn_for_wait` で起こし、素の `.spawn()` / `.output()` にしない。番犬
  `crates/tako-control/tests/issue2979_child_sigmask_watchdog.rs`、実経路 `bash scripts/test-child-sigmask-2979.sh`、
  A/B `TAKO_2979_LEGACY=1`
- **ログインシェルの起こし方はシェル種別の表 `platform::exe::login_invocation` の 1 実装で決める**（#2577）。
  tcsh / csh は `-l` を唯一の引数としてしか受け付けず、`$SHELL -l -c …` が毎回 `Unknown option: '-l'` で
  落ちていた（探索・PATH の読み取り・CLI の子のすべて。修正前の砂場の check-health でログインシェルでだけ
  通る PATH の claude も、プロセスの PATH の `/usr/bin/git` も見つからない）。csh / tcsh（名前か symlink の先の
  名前）は argv[0] を `-<名>`（login(1) と同じログインシェルの印）にして `-c 'exec /bin/sh -c $argv[1]:q' <片>`
  で起こす = 本物のログインと同じ順で `.login` を読み、POSIX の片は `/bin/sh` が走らせる。それ以外
  （sh / bash / zsh / dash / ksh / fish ほか）は `-l -c` のまま。`child_cmd::ChildCmd` は argv[0] の欄を
  持たないので、`ChildCmd::command` が args の並びから `exe::login_arg0` で当てる。`-l` と `-c` を並べた argv を
  表と A/B の旧経路（`_legacy`）の外に書くと番犬
  `crates/tako-control/tests/issue2577_csh_login_shell_watchdog.rs` が file:line で落とす（本物の tcsh の実経路も
  同じファイル）。A/B `TAKO_2577_LEGACY=1`。明示コマンドの無い対話のペインのシェル（`platform::shell::default_shell`
  = `$SHELL -l`）はこの表を通さない（#1945）。**明示コマンドを持つペイン**（`platform::shell::login_shell_command`）は
  csh 系だけ表の行を引き、PTY の子へ argv[0] を渡す口が無いぶん `exec -a` を持つシェルの段を挟む
  （`posix_argv0_command`。候補 `ARGV0_TRAMPOLINES` = `/bin` → `/usr/bin` → `/usr/local/bin` の zsh / bash から在るもの。
  macOS は `/bin/zsh -fc 'exec -a "$0" "$@"'`。どれも無ければ argv[0] なしの非ログインの `-c` で起こす）。
  器（tmux）の内側コマンドの 1 行は default-shell（`$SHELL`）が `-c` で解釈するので、csh 系なら `shell::quote_for_csh`（単引用符の中の `!` と改行の前に `\`）で組む（#2597。番犬
  `crates/tako-control/tests/issue2597_csh_pane_command_watchdog.rs`・A/B `TAKO_2597_LEGACY=1`）
- **子プロセスでない相手を聞き直して待つときも同じ**（#1662）。`tako run --wait` は実行ペインの
  終わりを IPC で 2 秒ごとに聞き直す無限ループで、サーバーを走らせると永久に返らなかった。
  聞き直しは `tako_core::probe::poll_with_timeout` の 1 実装を通す（眠りは残り時間で頭打ち・
  上限に達した回も打ち切る前に 1 回は聞く）。単体テストは時計と眠りを差し替えて
  「上限ちょうど」「踏み越えない」を固定し、判定を外す回帰が**固まらずに落ちる**よう
  聞き直しの回数に頭打ちを入れる。打ち切ったら「まだ実行中」を返し、相手（実行）は止めない
- **大きな取得物の HTTP は「接続の上限 + 無通信の上限」で縛り、全体の時間で切らない**（#3023 / #3033）。
  ureq 3.3.0 の段の上限は前の段の終わりから数える（`CallTimings::next_timeout` は今の段の期限と前の段の期限の
  早いほうを使う）ので、応答の頭の上限 `timeout_recv_response` を付けると本文の受け取りも頭を受け取った時刻から
  その秒数で切られ、本文の上限 `timeout_recv_body` は 1 回の待ちの上限にしかならない（#3033: インストーラーと
  言語サーバの取得が、届き続けていても頭から 30 秒で切られうった）。配布物の zip・Windows のインストーラー・
  言語サーバの取得は共有モジュール `tako_control::download_limits` の 1 実装を通す: 接続は `timeout_resolve` /
  `timeout_connect`、接続の後の受け取り（応答の頭・本文・TLS の握手の読み）は TCP の上に被せた `IdleCap` が
  1 回の待ちを無通信の上限（`IDLE_TIMEOUT` = 60 秒）まで縮める（`DownloadLimits::agent` / `Plan::for_download`）。
  打ち切りの理由は `Stop`（接続できない / 受け取りが途絶えた）で分け、呼び手の断りへ秒数つきで寄せる。
  小さな API の GET（GitHub API の JSON・remote の自己疎通）は全体の上限 `timeout_global` でよい。
  段の上限を A/B の腕（`download_limits::legacy_agent`）の外に書く・`IdleCap` を 2 つ目に定義する・インストーラーと
  言語サーバの取得が共有の組を通らないと、番犬 `crates/tako-control/tests/issue3033_download_body_timeout_watchdog.rs`
  が file:line で落とす。A/B `TAKO_3033_LEGACY=1`（検証プロセスだけ・修正前の段の上限）、検証専用の秒数の上書き
  `TAKO_3033_DOWNLOAD_TIMEOUT_SECS`、実経路 `bash scripts/test-download-timeout-3033.sh`

## テストの偽の実行ファイルは作った時点で空打ちしてから上限つきで待つ（Issue #2222）

**テストが書いたスタブ（偽の claude / git / tmux / ログインシェル・模擬 TUI）を、短い上限の中で
初めて exec しないこと。** macOS は**新しいファイル**（新しい inode）の初回の exec に検査を挟み、
その検査は**システム全体で 1 本ずつ**進む。

- 実測: 単独で 0.13〜0.34 秒・2 回目は 4〜9 ms。6 本同時なら最後は 1.7 秒、他の worker のビルドと
  重なると 6 秒（#2180 / #1838）。**コピーも新しいファイルなので検査を受け**、同じパスへの上書き
  （inode が変わらない）は受けない（#2222）。load average とは連動せず、列の長さで決まる
- 別々のテストの間欠 3 件の真因がこれだった: bin_resolve の 1 秒の締め切りで pid を書く前に kill
  （#2180）・結合テストの子の中の 2 秒（#2185）・setup の打ち切りテストの 30 秒（#1838。stderr が空 =
  1 行目の `echo` より前の exec の段で止まっていた）。手元の静かな状態では 1000 回回しても出ない
- **書くときは 1 実装を通す**: Rust は `tako_core::fake_exec::write_script(path, text)`、シェルは
  `scripts/lib/fake-exec.sh` の `fake_exec_warm <スタブ>...`。どちらも 2 行目に空打ちの行
  （`tako-fake-exec-warm` を受けたら本文を走らせずに終わる）を差し込み、実行権を付けて 1 回空打ちする。
  空打ちの待ちも上限つき（Rust は `probe::output_with_timeout` = `platform_parity` の起動件数を
  増やさない・シェルは perl の alarm）。**コピーして置くたびに掛け直す**（`cp … && fake_exec_warm <コピー>`）
- **判定は空打ちに頼らない**。空打ちは前提を整えるだけで、上限内に終わらなかった回は stderr へ
  1 行残して進む。スタブが pid や印を書く前に打ち切られうる形なら、「書かれていない = その前に
  打ち切られた」として扱う分岐を残す（#2180 の `assert_reaped`）
- **通す対象**: 時計（テストの上限・製品の probe の上限・`wait_until` の締め切り）の内側で、作りたての
  スタブを初めて exec するテスト。上限の無い待ち（`.status()` / `.output()`）・上限が 60 秒以上・
  「打ち切られること」だけを見るスタブ（遅れても答えが変わらない）には要らないが、通しても害は無い。
  **迷ったら通す**。LSP の取得で展開した物（毎回新しいファイル）は上限を本番の既定 120 秒に揃えて
  ある（#2509）のでこの節の対象外
- **cargo が作る実行ファイルも同じ**（#2228）: `CARGO_BIN_EXE_*`（偽の言語サーバ `tako-lsp-fake`・
  製品の `tako`）と、その写し（`fs::copy(FAKE, …)`）は cargo が作り直すたび・写すたびに新しいファイルで、
  検査は**大きさに比例**する（実測: 2 MB の偽サーバ 0.16〜0.35 秒・12 MB の `tako-mcp` 0.33〜0.54 秒・
  83 MB の debug の `tako` 1.4〜1.5 秒）。作り直した直後に最初に走るテストのバイナリが払う。
  時計の前に `tako_core::fake_exec::warm_binary(<パス>)` を呼ぶ（ファイルごとにプロセスで 1 回・
  同時の呼び手は済むまで待つ・写しは写した直後にもう 1 回）。テスト専用の実行ファイルは `main` の
  1 文目で `fake_exec::enter_test_binary()` を呼ぶ（空打ちで本文を走らせない・注入を受ける）。
  製品の `tako` は空打ちの引数を知らない引数として断るが exec の段は済む。注入は製品の CLI の `main`
  にも debug ビルドだけ入れてある。A/B は `TAKO_2228_LEGACY=1`
- **A/B と注入**（Rust / シェル共通）: `TAKO_2222_LEGACY=1` は空打ちしない（修正前の形）。
  `TAKO_2222_INJECT_FIRST_EXEC_MS=<ms>` は各スタブの**初回の exec だけ**を遅らせる（印は
  `<スタブ>.first-exec` = ファイルごと。コピーは新しいファイルとしてもう 1 度遅れる = 本物と同じ扱い）。
  cargo の実行ファイルの印は「ファイルの識別と検査の終わる時刻」で、作り直せば初回に戻り、終わる前の
  他の exec も同じ時刻まで待つ。
  CPU を焼かずに「検査の列が長い回」を作れるので、上限より長い値を入れて「修正前は落ち・修正後は
  通る」を並べる
- **GUI のセルフテストの節も同じ**（#2228）: 節が使うスタブ（#601 の段のユーザーの `tako`・
  `run-dropdown-1733` の偽の python）は `mod self_test` の `write_fake_exec(cx, &path, text).await` で書く
  （中は `fake_exec::write_script`。空打ちは background で待つ = UI スレッドを止めない）。節の中で
  `from_mode(0o755)` 等の実行権を直に付けると番犬 `issue2228_cargo_bin_first_exec_watchdog` が
  file:line で名指す（スタブでない物は `// tako:fake-exec-ok <理由>`）
- **スクリプトは「素の chmod を増やさない」で縛る**（#2228）: 「空打ちが要るのに通していない」は静的に
  見分けられない（実行権を付ける箇所の大半はディレクトリの権限の戻し・上限の無い待ち・打ち切りだけを
  見るスタブ。#2222 の棚卸し）ので、要否ではなく形で縛る。テストのスクリプト（`test-*.sh`）で
  スタブに実行権を付けるのは `fake_exec_warm` だけにし、素の `chmod +x` / `chmod 755` は
  #2228 の時点の数を `shell_scripts.rs` の `RAW_CHMOD_EXEC_FROZEN` に凍結した（減らすのは自由・
  増やすと番犬 `テストのスタブは素のchmodではなく空打ちの補助で実行権を付ける` が file:line で名指す。
  表に無いスクリプトは 0）。スタブでない物は `# tako:chmod-ok <理由>`。偽の言語サーバは名指しが字面で
  決まるので、番犬 `issue2228_cargo_bin_first_exec_watchdog` が「名指す e2e は空打ちを呼ぶ」「偽サーバの
  `main` の 1 文目」を縛る

## テストのシェルは合図を `stty` の後に出す（Issue #2920）

PTY の子に `stty raw -echo` 等を打たせ、合図（プロンプトの印 `133;A`・`…READY`）を待ってから書くテストは、
**合図を `stty` の後に出す**（`stty raw -echo; printf '<印>'; exec cat > …`）。合図が先だと、待ちを抜けた送信が
raw になる前の端末へ届く回に ICRNL が `\r` を `\n` に変え（エコーも混ざり）、製品の差ではなくテストの窓で
比べたバイトが崩れる（#2920: `issue2826_プロンプトを出したシェルへは…` が CI の macOS で間欠的に落ちた・
印と `stty` の間の `sleep 0.3` の注入で毎回落ちる）。raw にした後に届いた入力は読み手（`cat` 等）が起きるまで
端末の入力キューに raw のまま残るので、合図の意味は変わらない。番犬 `issue2920_ready_mark_before_stty_watchdog`
が、同じ行で合図が端末のモードを変える `stty` より前にある行を file:line で名指す（`crates/` の `.rs` と
`scripts/` の `.sh`。意図して残す形は `tako:stty-order-ok <理由>`）

## テストの「存在しない ID」は採番器から取る（Issue #1868）

**テストで「無いペイン / タブ / ウィンドウ」を `305` / `9999` のような決め打ちの数値で表さないこと。**
ペイン・タブ・ウィンドウの ID はそれぞれ**プロセス全体で共有**の採番器で振られ、テストのバイナリは
1 プロセスで数千のテストを並列に走らせる。決め打ちの値は、同じバイナリの他のテストが何枚作ったか
しだいで、**そのテスト自身の Workspace に実在しうる**。

- 実物: #1860 でテストが増えた後、dispatch のテストが stale のつもりの `305` を引き当て、CI の
  3 並列で毎回落ちた（2ecab5d）。#1868 でテストの領域全体を洗い出して寄せた
- **書くときは 1 実装を通す**: `tako_core::unused_id::{pane, tab, window}()`。採番器から 1 つ取って
  返すだけ（ペインもタブも作らない）で、採番器は単調増加なので**以後どこにも振られない**。復元
  （`Pane::restore` / `TabId::from_raw` / `WindowId::from_raw`）は採番器を ID の先へ進めてから使うので、
  既に Workspace に居る ID とも重ならない
- **`u64::MAX` 系の定数は使わない**: `TabId::from_raw` / `WindowId::from_raw` / `Pane::restore` は
  採番器を `fetch_max(id + 1)` で進める。`u64::MAX` が dispatch を通って届くと採番器が張り付き、
  次の採番で 0 へ巻き戻って同じプロセスの全テストの ID が重複し始める
- **ペインを採番しない純粋な表は固定値のまま**: 固定値だけで組んだ入力を関数へ渡すテストの
  「無いもの」は、`unused_id` の値が表の小さい固定値（`PaneId::from_raw(2)`）と重なりうる
  （プロセスの最初の方は採番器も小さい）。表に無い固定値を使い、同じ行か 1 行上に
  `// 固定 ID 安全: <理由>` を書く
- **共有のテスト用レジストリへ積むペイン番号も採番器から取る（#2239）**: `orchestrator::registry`
  の `registry_path()` は `#[cfg(test)]` ではプロセスに 1 つの一時ファイルで、spawn のテストも
  採番したペインをそこへ登録する。`record_spawn` は同じペインの active を `superseded` へ倒し、
  `find_active_by_pane` は新しい方を返すので、決め打ちの番号（`7801` 等）を鍵に積むと、
  spawn のテストがその番号を採番した回だけ取り違える（「無いもの」ではないので番犬は見ない）。
  鍵のペインは `unused_id::pane()` で取り、worker ID・tmux 名もそこから組む（`format!("q{pane}")`）。
  専用の一時ファイル（`temp_registry_file` + `*_at`）で測るテストは固定値のままでよい
- **共有のテスト用レジストリで比べるのは自分のエントリだけ（#2248）**: 同じファイルへ並列の
  テストが別のペインを登録し、一覧のテスト（`issue390_workersリストがdispatchで返る`）の GC
  （`sweep_dead`）が見えないペインの active へ `dead_since` を刻む。ファイル全体の前後比較は
  その回だけ落ちる。積んだエントリを引いて比べ、GC の欄 `dead_since` は外す
  （`pty死亡はmark_closed_by_originで倒さない` が両方の書き手を毎回挟んで確かめる）。
  ファイルへ書かないこと自体を測るなら、専用の一時ファイル（`*_at`）の入口で測る
- **番犬**: `crates/tako-control/tests/issue1868_stale_id_watchdog.rs` が、テストの領域
  （`production_range` と同じ読み）で ID の位置（`PaneId::from_raw(N)` 等と `pane` / `tab` /
  `group_tab` / `preview` / `active_tab` … の欄と `tabs: vec![N, …]` の要素）にある整数リテラルのうち、
  「無いもの」の文脈にあるものを
  `file:line` で落とす。文脈 = assert / `matches!` の中の `PaneNotFound(N)` 等・`stale` / `ghost` /
  `gone` / `missing` などの名前で束ねる・同じ行か文の直上のコメントの「存在しない」「stale」等・
  同じ数字が 3 桁以上並ぶ形（`9_999`）。**引数の位置だけで ID と分かる形**
  （`collect_worker_status_ctx(&host, 999_999)`）と JSON の `"pane": N` は見ない（既知の穴）ので、
  この節で縛る

## 自分のテストバイナリを子で起こすなら、目印は行の途中から拾う（Issue #2248）

**子のテスト（`current_exe()` を `--exact <名前> --nocapture` で起こす）が `println!` した目印を、
親は行頭一致（`strip_prefix("目印")` / `starts_with("目印")`）で読まないこと。**
直列の libtest（`--test-threads=1`、または親から受け継いだ env `RUST_TEST_THREADS=1`）は
`test <名前> ... ` を改行せずに出すので、子の 1 行目がその後ろへつながる。

- 実物: issue2035 / issue2048 のテストは CI（env なし = 並列）では緑で、`RUST_TEST_THREADS=1` を
  渡した全体テストでだけ落ちた（#2248）
- **書き方**: 目印は `split_once("目印")` で拾い、子は `--test-threads=1` で起こす（出力の形が親の
  env に依らず 1 つに決まり、直した読み方が毎回の CI で試される）。先例は `ipc.rs` の `run_fd_child`・
  `test_write_isolation.rs`・`issue2151_git_bin_oncelock.rs`。子の結果をファイルへ書かせる形
  （LSP の e2e）・`contains("1 passed")` で見る形はこの問題を持たない
- **番犬**: `crates/tako-control/tests/issue2248_child_marker_watchdog.rs` が、子を起こすファイル
  （`current_exe()` と `"--exact"` を含む）で、`--exact` で名指しした子のテストの本体が
  `print!` / `println!` で出す書式文字列の頭を `.strip_prefix("…")` / `.starts_with("…")` で読む行を
  `file:line` で落とす。本当に行頭に来るなら同じ行か 1 行上に `// 行頭一致安全: <理由>`。
  子の名前を引数や変数で渡す形と、目印を定数で書く形は見ない（既知の穴）

## テストの結果を走らせた人の env で変えない（Issue #2391）

**製品の env 読み（`TAKO_ISOLATED` / `TAKO_SELF_TEST` / `TAKO_TMUX_SOCKET` / `TAKO_DATA_DIR` 等）を
通るテストは、走らせた人の env をそのまま読まない。** worker は CLI の検証で
`TAKO_ISOLATED=1 TAKO_DATA_DIR=<短い一時 dir>` を付けたシェルから `cargo test` も回すので、
CI（env なし）では緑のテストが手元でだけ落ちる（偽の赤）か、検査ごと抜けて緑になる（偽の緑）。

- 実物: `tmux_cleanup` の「自分の環境からの復元は socket_name と一致する」は `TAKO_ISOLATED=1` の下で
  必ず落ちていた（一括隔離 = tako-app の `main` を通らないテストプロセスで `tako-iso-<pid>` と `tako` を
  比べる）。usage の番犬 3 本は `TAKO_DATA_DIR=/tmp/…` で「一時ディレクトリの外」と落ち、
  `paths` / `migrations` の 2 本は `TAKO_DATA_DIR` があると検査を飛ばしていた
- **書き方**: 判定を純粋関数に分けてあるなら env を引数で渡して表で見る（`resolve_socket_name(pid, env)`）。
  実 env を読む入口そのものを見るなら、親が `env_remove` してから値を組んだ子プロセス（自分のテスト
  バイナリを `--exact <名前> --test-threads=1 --nocapture`）で測る。結合テストは
  `tests/common/detached_env.rs` の `rerun_without`。目印は上の #2248 の形で拾う
- **やらない**: 走らせた人の env を見て検査を飛ばす（`if var_os(…).is_some() { return }`）/
  `set_var` でプロセス全体の env を揃える（並列に走る他のテストが同じ env を読む）
- lib の `src/` で子を起こすと `platform_parity` のコンソール窓の件数表に載る（製品の起動ではない旨の理由を書く）

## CLI のテストは呼び出し元ペインの env を読まない（Issue #1716）

**`tako` の実行ファイルの単体テスト（`crates/tako-cli/src/main.rs` ほか）は、テストのビルドでは
`caller_pane` が env（`TAKO_PANE_ID`）を読まず、既定で「呼び出し元なし」（CI と同じ）を返す。**
上の #2391 の CLI 版。`build_request` の `target_pane` は `--pane` が無ければ呼び出し元へ倒れるので、
`--pane` を省略したテストは tako の中（シェルが env を継承している）でだけ通り CI で落ちていた。

- 実物: PR #1706 の `openの行と桁は1始まりで負値と0を弾く` が `--pane` を省略し、worker の手元では通り
  CI の macOS / Windows で「対象ペインを特定できない」と落ちた
- **書き方**: 呼び出し元ありの腕を見るテストは `test_caller::with_caller(Some(n), || …)` で名指しする
  （値はスレッドごとなので並走する他のテストへ漏れない）。有無の両方は `issue1958_both_caller_arms`。
  `TAKO_TAB_ID` は tako-cli のどこも読まない（呼び出し元の手掛かりは `TAKO_PANE_ID` だけ）
- **番犬**: `crates/tako-cli/tests/issue1716_caller_pane_env_watchdog.rs` が、差し替えを迂回する経路
  （`TAKO_PANE_ID` の直読み・lib の中からの `caller_pane()`・実行ファイルのモジュールからの
  `ipc::caller_pane` の名指し）と、製品の `tako` を子で起こすのに `TAKO_PANE_ID` / `TAKO_SOCKET` を
  外す形（両方の `env_remove` / `env_clear()` / `TAKO_` の一掃）を持たない結合テストを `file:line` で
  落とす。意図して製品の読みを見る行・env を外さずに起こしてよい起動（器の段として登録するだけ等）は
  同じ行か 1 行上に `// tako:caller-env-ok <理由>`。
  env の名前を定数で渡す読み・結合テストの起動箇所ごとの区別は見ない（既知の穴）

## lib のテストで A/B の env を立てない（Issue #2395）

**`crates/*/src` のテストで、製品が実行時に読む env（A/B の `TAKO_*_LEGACY`・置き場の差し替え）を
`std::env::set_var` で立てないこと。** env はプロセスに 1 つで、lib のテストは 1 プロセスで並列に走る。
立てている間に並走する別のテストが同じ env を読むと、そのテストまで旧挙動で走る。
上の #2391 の節の「`set_var` でプロセス全体の env を揃えない」を、テスト自身が A/B を切り替える形へ広げたもの。

- 実物: usage の索引のテストが A/B で `TAKO_2192_S5_LEGACY=1` を立てて走査した窓に、隣の
  `codexの過去の観測から窓ごとに区間按分できる` の更新が重なり、codex を 1 本も読まずに
  `agent: codex` が出ず Windows CI で落ちた（#2395。CI ログでは 2 本の完了が 0.3 ms 差）
- **書き方**: 判定の関数を「env を読む入口」と「値を引数で受ける本体」に分け、テストは本体へ
  値を渡す（usage の `Indexer::walk` → `walk_with(s5_legacy)`・`claude_mod::lookup` の `legacy`）。
  env から値への配線は**結合テスト（`tests/*.rs` = 別プロセス）の 1 本の中**で順に見る
  （`issue2204_usage_codex_watchdog.rs` の実経路）
- **番犬**: `crates/tako-control/tests/issue2204_usage_codex_watchdog.rs` の
  `libのテストはusageの読むenvを書き換えない` が、`crates/*/src` の `set_var(` / `remove_var(` の
  第 1 引数が usage の読む env（S1 / S2 / S5 の A/B・`CONFIG_DIRS_ENV`・`CODEX_HOMES_ENV`）を指す行を
  `file:line` で落とす。usage 以外の env と、テストのコード全体の書き換えは下の #2400 の番犬が見る
  （こちらは usage の env なら製品のコードの書き換えも、`run_alone!` の子の中の書き換えも落とす）

## テストはプロセスの env を書き換えない（書くならその 1 本だけの子で。Issue #2400）

**テスト（`crates/*/src` の `#[cfg(test)]` と `crates/*/tests`）は `std::env::set_var` / `remove_var` で
プロセスの env を書き換えない。** env はプロセスに 1 つで、`cargo test` は 1 つのテストバイナリの中で
テストを並列に走らせる。lib のテストは crate ごとに数千本が 1 プロセスに乗り、モジュールごとの
`Mutex` は**別のモジュールの読み手**を止めない。上の #2391 は「走らせた人の env で結果を変えない」、
#2395 は「lib のテストで usage の A/B を立てない」。この節はその全体版（どの env でも、結合テストでも）。

- 実物: `remote` のテストが `TEST_ENV_LOCK` の下で `TAKO_841_LEGACY=1` を立てた窓に、
  `platform::local_endpoint` のテストが別の `ENV_LOCK` の下で `verify_peer` を引き、
  「tailscaled でない接続は拒否」が `NotRequired` に化けて落ちた（窓を広げる注入で 3/3）。
  `HomeGuard`（`HOME`）・setup の `TAKO_DATA_DIR`・`TAKO_USER_TASKS_FILE` は並走する全部のテストの
  置き場を差し替えていた
- **書き方（上から順に）**: ① 判定を純粋関数に分けられるなら値を引数で渡す（#2395 の `walk_with`。
  usage の env はこれしか通らない）。② env を読む入口そのものを見るなら、テストの頭で
  `if tako_core::run_alone!(<テスト名>) { return; }` を通す（`tako_core::test_child`。親は自分の
  テストバイナリを `--exact <名前> --include-ignored --test-threads=1` で起こし直し、子が 1 本を
  通したことだけを見る。子のプロセスには他のテストが居ないので本文の `set_var` は漏れない）。
  親が env を外すだけなら `rerun_alone(<名前>, &[外す env])`（結合テストは #2391 の `rerun_without`）
- **書き換えるヘルパ**（`HomeGuard::set` / `t1479_env` / `EnvGuard::set` / `LegacyEnv::set`）は頭で
  `tako_core::test_child::assert_alone("<名前>")` を呼ぶ。子の外で呼ばれたら panic するので、
  呼び出し側が `run_alone!` を通し忘れても漏れる前に名指しされる
- **プロセス共有の置き場も env と同じ（#3071）**: テストの `orchestrator::config_dir()`
  （`tako-test-orchestrator-<pid>`）はプロセスに 1 つで、その `accounts.yaml` はロックを取らずに読む口が
  多い（`tako mod` の skills の対象・worker の MCP の絞り込み・master の起動コマンド）。そこへ書くテストは
  頭で `run_alone!` を通す（子は自分の pid の置き場を使う）。番は `AccountsConfig::save_to_typed` と
  `with_test_accounts` の頭の `assert_shared_accounts_write_alone`（子の外で書くと書く前に panic）。
  実物: #2413 の継ぎ目のテストが載せた一時アカウントを #2663 のテストの同期の腕だけが読んで応答が
  食い違い、別のロック同士だった #761 の handoff のテストの後始末が `master_account_*` の
  accounts.yaml を消していた（どちらも窓を広げる注入で 3/3）
- **`profiles/` / `solo-profiles/` も同じ（#3099）**: プロファイルの一覧と中身もロックを取らずに読む口が
  多い（`tako check-health` の profiles の項目・role からの既定の配布・master の起動コマンド）。プロファイルを
  作る・変える・消すテストは頭で `run_alone!` を通す。番は 2 段: 型の書き口（`write_profile_file` /
  `create_profile_at` / `mutate_profile_at` / `delete_profile_at`・移行の書き手）の頭の
  `assert_shared_profiles_write_alone`（子の外なら錠のファイルも置く前に panic）と、生の `fs::write` /
  `remove_file` を見る番犬 `crates/tako-control/tests/issue3099_shared_profiles_write_watchdog.rs`
  （置き場のパスを作る関数が子の入口・番より前に書くと `file:line`）。置き場を消して作るヘルパは頭で番を呼ぶ。
  親の置き場には隔離先の初期化が `ensure_defaults` と同じ種を先にまく（最初の種まきが 2 つの腕の間に入ると
  「まだ無い」→「default」と答えが変わるため。子は空の置き場から始まる）。実物: #1453 の adopt のテストが
  作って消したプロファイルを `diagnostics` の 2 つの腕の片方だけが読んで落ち、#1453 の自動生成のテストは
  共有の `default.yaml` に個人ルールと cwd を書いたまま戻していなかった。projects.yaml は広げていない
  （親の書き手は `with_test_project` の `TEST_PROJECT_LOCK` の下で足して消すだけで、一覧全体を読む読み手も
  同じロックの持ち主。ロックを取らない読み手はプロファイルに載ったキーだけを引く = 2026-12 の実測）
- **やらない**: モジュールごとの `Mutex` で書き換えを囲んで済ませる（同じロックを取らない読み手が
  別のモジュールに居る）。直列化は最後の手段で、使うなら下の目印に理由を書く
- **番犬**: `crates/tako-control/tests/issue2400_test_env_write_watchdog.rs` が、テストの中の
  `set_var(` / `remove_var(` を `file:line` で落とす。通すのは 3 つだけ:
  (a) `crates/*/tests/*.rs` でテストが 1 本だけのバイナリ（2 本目を足すと落ちる）
  (b) 囲む関数が書き換えより前に `run_alone!` / `rerun_alone` / `assert_alone` / `rerun_without` を通す
  (c) 書き換えの段落か囲む関数の doc に `// tako:env-write-ok <理由>`（例: バイナリの全テストが
  同じ `serial()` で 1 本ずつ走る・読み手が全部先に通す OnceLock で値は 1 つ）。コメントと文字列の中は数えない
- **(c) で通しても、同じ関数の中で手で戻す形は落とす（#2520）**: `set_var(K, ..)` … `remove_var(K)` を
  1 つの関数に並べると、間で panic したとき戻らない。ロックは毒になっても次のテストが取るので、同じ
  バイナリで後に走るテストが書き換えた値を読んで連鎖で落ち、本当の失敗を隠す（実物: `issue1977` の
  旧腕に panic を注入すると、後の 2 本が `TAKO_1977_LEGACY=1` のまま走って落ちた）。「1 本ずつ走る」の
  目印は並走を防ぐだけなので、A/B の旧腕のように env を立てて戻すテストは (b) の `run_alone!` で子の中に
  閉じる（戻しは要らない）。親で書くしかないなら `Drop` で戻す（panic でも走る）。「起こした子プロセスが
  親の env を継ぐか」を測るテストも `run_alone!` で足りる（子のテストプロセスがそのまま起こす側の親に
  なる。`pane_term_env` の TERM / COLORTERM。書き換えるヘルパは頭で `assert_alone`。#2525）。番犬は目印で
  通した書き換えのうち、いちばん内側の同じ関数で同じ env を `;` を挟んで書き直すものを `file:line` で
  落とし、既にある同じ形は `KNOWN_RESTORE_PAIRS` に件数と理由で縛る（#2525 で 5 ファイルを子の中へ
  寄せ、残るのは全テストの頭の `serial()` が消すので漏れない `issue2092_pin_hold` の 1 対だけ）
- 製品のコード（`TAKO_SELF_TEST` のセルフテスト・visual-test・`main` の一括隔離）は範囲外

## テストの「誰も受けないソケット」は listen せずに作る（Issue #2458）

**テストが残骸のソケット（ファイルはあるが誰も受けない）を作るとき、`UnixListener::bind` で
張ってすぐ drop しない。** drop しても、同じテストバイナリの別のテストがその瞬間に起こした子が
fd の写しを握っていれば、ソケットは listen したまま生きていて connect が通る。fork から exec までの
子は CLOEXEC の fd も写しで持ち（exec で閉じる）、macOS の std は `socket()` と CLOEXEC を別の
syscall で立てるので posix_spawn の子へも隙に渡る（`tako-core::platform::fd_inherit` の #1768 と同じ機構）。

- 実物: `ipc::tests::issue2360_誰も受けない残骸は繋ぎ直した後に残骸と読む` が、負荷の高い全体実行で
  残骸を `Live` と読んで落ちた。drop 直後に connect する計測では、単独 3,354 回中 0 回・
  tako-control の lib 全体と並走で 39,532 回中 11 回 / 40,100 回中 18 回繋がった（握り手は 1 ms
  未満で放す = exec で閉じる子）。同じ全体実行で交互に回すと、listen して drop は 19,998 回中 6 回・
  listen しない作り方は 19,997 回中 0 回。drop の前に `try_clone()` で写しを握る注入で、CI と同じ
  assert（`left: Live`）が毎回落ちる
- **書き方**: bind だけして listen しないソケットで作る（`ipc.rs` の `unlistened_socket`）。写しを
  誰が握っていても connect は ECONNREFUSED で、落ちたプロセスの残骸と同じ返り方になる。テストは
  写しを握ったまま判定して、この性質そのものを毎回確かめる
- **番犬**: `crates/tako-control/tests/issue2360_socket_liveness_watchdog.rs` の
  `残骸はlistenした受け口のdropで作らない` が、`crates/*/{src,tests}` の 1 行に `drop(` と
  `UnixListener::bind(` が並ぶ形を `file:line` で落とす（コメントと文字列の中は数えない）

## プロセスの生死は境界の 1 実装で決める（Issue #1557 / #1581）

**「その pid は生きているか」を自前で書かない。`tako_core::platform::process::pid_alive`
だけが答える**（unix は `kill(pid, 0)`、Windows は終了コード（`procinfo::exit_code`）を先に問い、
言えなければ `procinfo::snapshot_checked` の在籍 = #2275）。

自前で書くと `#[cfg(not(unix))]` の腕が要り、そこは決まって**無条件 `false` か
無条件 `true`** になる。どちらも Windows でだけ全件を静かに誤り、macOS の単体テストは
緑のまま通る（`remote.rs` の `is_process_alive` は非 unix で常に `false` を返し、
`is_process_aliveは存在しないpidをfalseで返す` は**何を渡しても通る偽の緑**だった）。

- 境界は unix でも 2 点を引き受ける。**自前実装はどちらも落とす**:
  `EPERM`（別ユーザーのプロセス）は「居る」・`pid_t` の範囲外は「居ない」
  （`pid as libc::pid_t` は `u32::MAX` を -1 =「全プロセス」へ潰すので、
  `kill` が成功して存在しない pid が生きて見える）
- **`ports::process_alive` は生死の答えではない**。あれは tmux ソケットの回収専用で、
  非 unix では「何も回収しない側へ倒す」ために常に `true` を返す（#1253）。
  掃除や停止の判定に流用すると Windows で 1 件も動かない
- 走査で何千回も引くなら、境界と**同じ材料**（`procinfo::snapshot_checked`）を 1 度取って
  キャッシュしてよい（`test_residue::OwnerProbe::alive`）。ただし判定を置く場所は
  関数 1 つに保ち、呼び出し側へ `#[cfg]` を撒かない
- **起動時刻が読めることは生きている証拠にならない**（#2284）。Windows は終わったプロセスでも
  オブジェクトが残る間（誰かがハンドルを持つ間）は `procinfo::start_time_unix` が答える。
  「起動時刻が取れた = 生きている」と読むなら `process::live_start_time_unix` を通す
  （終了コードで終わったと言えれば `None`。読み方は `process::exited` の 1 実装 = #2275 と同じ境界）
- **看取った pid を「死んだ pid」として読むテストは、看取った子の押さえ（`process::ReapedChild`）を
  持ったまま読む**（#2284）。Windows は子のハンドルがすべて閉じた直後に pid を別のプロセスへ
  再利用しうるので、`Child` を drop してから読むと pid を取った別プロセスの生存を読む
  （Windows CI の `platform::lid::tests::実プロセスの生死を引ける` の間欠。起動時刻は看取りと同じ秒）。
  押さえを持つ間はオブジェクトが「終了済みだが残る」状態に留まり、`pid_alive` は終了コードで
  「居ない」と答える。再利用の注入は `TAKO_2284_INJECT_REUSE=1`（`procinfo::ENV_INJECT_2284_REUSE`）。
  **例外は読み手が別プロセスで在籍表だけを見る形**（`crates/tako-core/tests/test_data_residue.rs` の
  掃除役の子 → `test_residue::OwnerProbe`。#2387）: Windows の在籍表はハンドルが残る終了済みの子を
  載せうる（#2275）ので、押さえを持ったまま読ませると「居る」と読まれる。注入の台帳もプロセスの
  中に閉じていて、その形には届かない
- ゾンビは `pid_alive` では「居る」。**停止の待ち合わせには使わない**
  （`tako_control::platform::process::has_terminated` がゾンビ込みで担う）
- 番犬: `crates/tako-control/tests/issue1557_pid_alive_boundary_watchdog.rs`
  （`libc::kill(…, 0)` の直書きと `ports::process_alive` の流用を `file:line` で名指す。
  停止の `libc::kill(…, SIGTERM)` には当たらない）

### 「生きている」は「その相手だ」ではない（Issue #1616）

pid が生きていることを確かめても、**相手が誰かはまだ分かっていない**。pid は再利用されるので、
不可逆な操作（kill / state の掃除）へ進むには**正体の照合**が別に要る。

- 材料を引くのは境界の 1 実装（`tako_core::platform::procinfo::observe_identity` =
  コマンドライン / 実行ファイル / 起動時刻）で、突き合わせは純関数（`judge_identity`）。
  **呼び出し側に「どの材料がこの OS で引けるか」を知らせない**
  （コマンドラインは unix では引けず、起動時刻は macOS / Windows のみ）
- 結論は 3 値（`Confirmed` / `Mismatch` / `Unknown`）で、**`Unknown` を `Confirmed` 側へ
  倒さない**。材料が 1 つも引けないのは「本物だった」ではないので、進んでよいかは
  `IdentityVerdict::confirmed()`（`Confirmed` のときだけ true）で読む
- 実行ファイルは**名前だけ**で比べる（`stem_of`）。symlink 越しの起動・`versions/<版>` の
  実体・8.3 短縮名で、同じプロセスが別のパスに見える。起動時刻は**片側**で照合する
  （`started_before_record`: 記録 + `START_TIME_SLACK_SECS` より後に起動 = pid の再利用。
  記録より前ならどれだけ前でも本人 = 記録は本人が生きている間に書くので）。
  #2466 以前は両側 ±5 秒で、起動 → 記録の書き出しが遅い本人を別物と判定した
- **OS ごとの腕は `cfg!` で分ける**（`#[cfg]` ではない）。`#[cfg]` だと片方しか
  コンパイルされず、macOS で開発しているあいだ Windows 側の綴りが黙って腐る。
  腕の中身（`remote.rs` の `boundary_identity_confirmed`）を OS 分岐の無い関数に
  しておけば、**Windows で使われる判定を macOS の単体テストで実測できる**
- #1616 の実物: `verify_pid_identity` は照合がまるごと `#[cfg(unix)]` の中にあり、
  Windows は末尾の `true` へ直行 = **「生きている pid はすべて tako の daemon」**だった。
  事故になっていなかったのは `is_process_alive` が非 unix で無条件 `false`（#1557）
  だったから = **穴がもう 1 つの穴で塞がれていた**形で、境界へ寄せた #1596 で露出した。
  停止の Windows 実装（#1599）が先に入れば、pid を再利用した無関係なプロセスを撃つ
- 番犬: `crates/tako-control/tests/issue1616_windows_pid_identity_watchdog.rs`
  （素通り・`#[cfg]` の腕・自前判定へ戻した形・`Unknown` の反転を `file:line` で名指す）
- **正体の照合を実プロセスで測るテストの子は、spawn が返った後に exec し直さないものにする**
  （#2874）。macOS の `/bin/sh` は選んだシェル（`/private/var/select/sh` = bash）へ exec し直す
  shim で、その execve の最中（spawn から約 1 ms 後の約 0.2 ms）は args を読めない
  （KERN_PROCARGS2 が EIO / EINVAL。`ps -o args=` は終了コード 0 のまま `(sh)` だけを返す）。
  照合は「読めない = 確かめられない = false」と正しく答えるので、判定の `ps` がその窓に重なった回
  だけテストが落ちる（実測: 静かな機械で 3000 回に 3 回）。`tako remote serve` に見せたい子は
  `/bin/sleep` を `CommandExt::arg0` で起こす（`/bin/sleep`・`/bin/bash` は spawn の直後から
  読める = 300 回とも窓 0）。本物の daemon は exec し直しを `main` の最初で済ませ、PID ファイルは
  その後に書くので、停止の照合がこの窓に当たることはない（テストだけの問題）

### 材料が採れなかった回は「不在」ではない（Issue #1597）

**生死を列挙で読む判定は、「列挙に失敗した」と「その列挙に載っていない」を別の値で持つ。**
Windows の在籍列挙（Toolhelp）は失敗すると**空の `Vec`** を返すので、そのまま読むと
1 回の失敗で**全 pid が不在**に見える。`test_residue` はそれを `Owner::Dead` と読み、
`sweep_in` が**並行して走る別 worker の test dir まで消しに行く**（#625 の事故クラス）。

- 境界が 3 値を返す: `procinfo::snapshot_checked()` が `Some(procs)`（列挙できた）と
  `None`（失敗した / **そもそも手段が無い OS**）。手段の有無は `snapshot_supported()` が
  答えるので、呼び出し側は「失敗」と「この OS では列挙しない」を取り違えない
  （後者は pid ごとに `pid_alive` へ聞けばよく、見送る必要は無い）
- **空の在籍表は失敗として畳む**。呼び出したプロセス自身が必ず載るので「成功したが 0 件」は
  在り得ず、0 件をそのまま読むと失敗と同じ結果になる（畳むのは `snapshot_checked` と
  `test_residue::Roster::from_snapshot` の 2 段）
- 倒す先は**「消せない・撃てない」側**で固定する。`pid_alive` は**「居る」**と答え
  （この答えは掃除と停止の手前に置かれる）、`OwnerProbe` は `Owner::Unknown` = 見送る
- lossy な `procinfo::snapshot()` は残してよいが、**「居ないこと」を根拠に消す / 撃つ判断には
  使わない**（「居るものを列挙して絞る」用途はそのままでよい）
- 読み方は **cfg で割れない純粋関数**に置く（`platform::process::alive_in_snapshot` /
  `test_residue::Roster`）。Windows の腕を macOS から単体で回せないと、事故の再現も
  修正の実測もできない
- 番犬 `crates/tako-control/tests/issue1597_snapshot_failure_watchdog.rs`（構造 5 本 +
  規則そのものを呼ぶ 1 本）。実プロセスの A/B は `TAKO_1597_ROSTER`
  （`fail` = 列挙の失敗 / `empty` = #1597 以前の読み方。**テストプロセスでだけ効く**）で、
  `crates/tako-core/tests/test_data_residue.rs` が生きている子の置き場を使って測る

## 代行できない 1 件で、代行できる 10 件を捨てない（Issue #1501）

**段を並べた処理で「人しかできない 1 件」に当たったら、そこで `Err` を返して
終わらせないこと。** 残りの段が全部飛ぶ。詰まりは**人へ残る作業**として型で積み、
やれる段を全部やってから最後にまとめて出して **exit 0** で終える。

- #1501 の実物: `tako setup` は bootstrap [3/3] の認証段（ブラウザ操作なので
  tako は代行しない = #1129）で `Err` を返していた。**認証は一番手前の段**なので、
  新品の Mac では依存導入・MCP 登録・指示ファイル・`profiles/default.yaml`・
  テンプレ展開が**1 つも走らず**、「setup を走らせても何も整わない」が既定の結末だった
  （#1500 の棚卸し R1 / R2 / R3 で 3 通りすべて exit 1 を実測）
- **型で積む**。段の戻り値を `Result<(), _>` から
  「やれたこと + 残ったこと」（`Vec<Remaining>` / `BootstrapOutcome`）へ変える。
  `Result` を返す形に戻ると、呼び出し側の `?` **1 文字**で元の壊れ方へ戻る
- **残り 1 件には「人が次に打つ 1 行」を必ず添える**（#322 の最簡形）。
  添えられない種別を作らない（`RemainingKind::command()` が `None` を返す種別は、
  代わりに理由の行を出す = 無言で消さない）
- **同じ道は 1 本にまとめる**。同じ詰まりは複数の段から積まれる（認証は bootstrap 段と
  エージェント選択の 2 か所）。畳み込み・並び順・文面は純粋関数 1 本
  （`setup_remaining::summarize` / `render`）に閉じ、CLI は積んで表示するだけ
- **「完了しました」と言い切るのは残り 0 件のときだけ**。残りがあるのに完了と言うと、
  利用者は整っていないことに気づけない
- 止める側（`Err`）に残してよいのは**設定の破損と書き出しの失敗**だけ。番犬
  `crates/tako-control/tests/issue1501_setup_continue_watchdog.rs` が
  「`run_setup` が自分で `Err` を作って早期 return しない」「段が `Result` を返さない」を
  `file:line` で落とす。A/B（`TAKO_1501_LEGACY=1`）は 1 か所の env ゲートに閉じる

## `occlude()` はスクロールも止める（Issue #576 / #961）

GPUI の `Window::hit_test` は hitbox を手前から走査し、`HitboxBehavior::BlockMouse`
（= `InteractiveElement::occlude`）に当たった時点で **break** する。積まれなかった祖先は
`mouse_hit_test.ids` に入らないので、

- `hitbox.is_hovered()` → false（これが `occlude()` の狙い）
- **`hitbox.should_handle_scroll()` → false**（こちらは巻き添え）

の両方が false になる。`overflow_x_scroll` / `overflow_y_scroll` の既定ハンドラも
`InteractiveElement::on_scroll_wheel` も発火条件が `should_handle_scroll()` なので、
**スクロール領域の中で `occlude()` する子を置くと、その子の上ではホイールが死ぬ**。

実例（#961）: #576 がタブピルへ `occlude()` を付けたことで、#208 のタブバー横スクロールが
**丸ごと効かなくなった**（ピルは領域のほぼ全面を覆うため、事実上どこでも効かない）。
`occlude()` を外す修正は Windows の `on_hit_test_window_control` が
祖先の `WindowControlArea::Drag` を拾って #576 を再発させるので採れない
（`block_mouse_except_scroll()` も `ids` には積まれたままなので同じく再発する）。

したがって:

- **スクロール領域の中で `occlude()` するなら、その要素自身が `on_scroll_wheel` で
  スクロールを中継する**。実装の正は `tab_bar.rs` の `TabScrollOcclude::occlude_scrolling`
- 中継の計算は **GPUI 既定と同じ意味論**にする（横 delta があればそれ、無ければ縦 delta を
  横へ回す / offset は足すだけでクランプは prepaint に任せる）。ずれると
  「子の上」と「隙間の上」で挙動が食い違う
- 回帰は**実 `PlatformInput` のホイール**で押さえる（ハンドラ直呼びでは hit test を通らず
  この型のバグを検出できない）。**動かしてから 1 フレーム描いてから**流すこと
  （`should_handle_scroll` はフレーム構築時の hit test を見る）

## セルフテストの待ち条件の書き方（Issue #796）

隔離セルフテスト（`TAKO_ISOLATED=1 TAKO_SELF_TEST=1`）は worker の完了判定に使うので、
**同じソースなら同じ結果になる**ことが前提になる。時間で待つ検査はこの前提を壊す。

- **「出るもの」を待つのに固定時間を使わない**。`wait(cx, N).await` の直後に
  `check(focused_contains(...))` と書くのは禁止で、`wait_for_focused_text`
  （状態到達まで待ち、上限で偽 + 診断を出す）を使う。CI で毎回走る番犬テスト
  `selftest_wait_watchdog` が違反を名指しで落とす
- **否定検査には必ずアンカーを置く**。「出ないこと」だけを固定時間後に見ると、
  出力が来る前に通ってしまう（偽 PASS）。`absent_after_anchor(anchor, forbidden)` で
  「先に必ず出るもの」を待ってから禁止文字列の不在を見る
- **待つ文字列は「その状態でしか出ないもの」にする**。画面は消えないので、前段で
  同じ文字列を出していると即マッチして偽の待ち条件になる（#601 は A / B 両フェーズの
  プロンプトが `ST601>` で同一だったため、B の起動待ちが A の残り表示に当たり、
  続く入力が起動前のシェルへ流れて「解決順を変えない」が偽 FAILED になっていた →
  `ST601A>` / `ST601B>` に分離）。
  **ただし「画面は消えない」は通常画面の話で、alt screen の TUI では成り立たない**
  （#1175）。claude の TUI はスクロールし、長い貼り付けは `[Pasted text #N]` に畳む
  ので、一度流れた本文はビューポートから消える。次項を参照
  - **入力予測のゴーストは確定後と同じ文字列を確定前から画面に出す**（#2689）。項目 41c-2 は
    「Tab → 固定 800ms → Enter」の後に `TAKO600-ghost-ok` をアンカーにしていたが、それは Tab の前から
    ゴーストとして出ているので、シェルの処理が 800ms に間に合わない回は処理前の画面（案内つき）で判定して
    落ち（load 16 で 1 回）、Tab が効かなくても通る偽 PASS の余地もあった。Enter の結果は**実行の後に
    しか出ないもの**（echo の出力の行 = 行全体の一致）を状態で待って確かめる（`tab_enter_41c`）
  - **Enter の直前に入力の効果を固定時間で待たない**（#2689）。PTY は打鍵の順を保つので待ちは要らず、
    固定待ちは上のアンカーの空振りを覆い隠すだけ。番犬 `selftest_wait_watchdog` の
    `fixed_wait_before_enter` が「固定待ちの次のコードの行が Enter を押す `press…`」を名指す
    （A/B の旧経路など意図して残す形は、その行か直前のコメント行に `tako:fixed-wait-enter-ok <理由>`）
- **実シェルのペインへ側路（`feed_osc_bytes`）で実行状態を注入する前に、シェルの最初のプロンプトを状態で待つ**
  （#2478）。シェルの統合は `133;A` を precmd（プロンプトの直前 = rc を読み終えた後）で出すので、固定時間で
  「起動が落ち着いた」とみなすと、rc の読み込みが遅れた回は遅れて届いた実シェルの `133;A` が注入した Running を
  Idle へ上書きする。項目 128 は固定 1500ms で、load 20 の回に脈動の途中で要素ごと消え、不透明度が Running のうちに
  最後に描いたフレームの値（0.692）で止まって「全長を過ぎたら止まる」で落ちていた（注入で再現: `prompts=0->1->2`・
  `state_late=Some(Idle)`・late が `early_last` のまま）。
  注入の前に `shell_marks().prompts >= 1` を `wait_for_app_state` で待ち、測り終えたら state と prompts が注入の
  直後から動いていないことも確かめて、崩れた回は「前提が崩れた」と名指す。番犬 `selftest_wait_watchdog` の
  `inject_before_first_prompt` が「ペインの誕生から注入までに `shell_marks` を読むコードの行が無い」を名指す
  （意図して残す形は `tako:osc-inject-ok <理由>`）。A/B は `TAKO_2478_LEGACY=1`、注入は
  `TAKO_2478_INJECT=slow-shell:<ファイル>`（GUI が検証用ペインの ID をそのファイルへ書き、`scripts/test-selftest-128-2478.sh`
  が置く `.zshrc` が `TAKO_PANE_ID` の一致するペインでだけ 3 秒眠る）。**検証用ペインへの印を env で渡さない**:
  器（tmux）越しのペインのシェルへ届く env は `session_pinned_pairs` の許可リスト（ペイン ID・統合の置き場 等）に
  限られ、`options.env` に足しただけの値は届かない（最初の試みで実測）
- **実 claude の「発話の内容」はビューポートから採らない**（#1175）。項目 101c は
  「引き継ぎ本文が後任へ届いた」を `visible_lines()` から探していたが、本文は
  claude の TUI では**起動直後に 1 度だけ流れる User 発話**なので、後任が数分喋れば
  確実に画面外へ出る（実測: `3m 58s · ↓ 14.1k tokens` 喋った時点で不在）。
  負荷とは無関係で、**後任が長く働くほど確実に落ちる**。証拠は流れない場所 =
  後任の **transcript**（`chat_state(pane).messages`。項目 95c と同じ経路）から採る。
  - **役割で分ける**。引き継ぎプロンプトの本文には手順として「『引き継ぎ完了』と
    報告する」が入っているので、役割を見ないと**渡したプロンプト自身**を後任の申告と
    読み違える（実測: 旧の画面判定は `saw_done=true`、transcript の Assistant 限定は
    `false`。後任はまだ申告していなかったので後者が正しい）
  - **前提はその項目のあいだだけ自分で作る**。`chat_state` を埋める定期更新
    （`collect_chat_targets`）は **GUI モードでしか回らず**、live 解決は**tmux
    バックエンドのセッション名**をキーにする。セルフテストはどちらも既定 OFF
    （`TAKO_ISOLATED=1` が `TAKO_PERSIST=0` を置く）なので、起動レシピに前提を
    負わせず `Request::Persist` と `ui_mode` を項目内で上げて戻す（95c / 97c と同じ形）
  - **ビューポートが正しい証拠源のものまで移さない**。信頼ダイアログの承諾（毎周期の
    駆動）・**未送信**の入力欄の検査（45c は送っていないので transcript に無い）・
    `pane_display_for` の遷移（95c / 97c）はどれも「いまどうなっているか」を問うている
  - 診断行に**証拠源**を出す（`marker_source=transcript` / `chat=<User 数>/<全数>`）。
    `chat=none` = 証拠源が立ち上がらなかった、で「届かなかった」と区別できる

  番犬テスト `実claudeの発話をビューポートで判定していない` が違反行を名指しで落とす
  （実 claude の e2e ブロックの中で、**画面から採った値を周期をまたいで溜める**
  `|=` を見る。溜めるのは「一度でも見えたか」を問うている印で、それはビューポートでは
  答えられない。旧経路を再現する `legacy` アームは対象外）
- **前提が整うのを待ってから本題を検査する**。分割直後のペインはシェル起動の子プロセスを
  抱えていることがあり、「素のアイドルなペイン」を前提にした検査は前提の成立を待つ
  （#732 の cmd+W 確認ダイアログ）
- **「打ったコマンドが画面に残ったまま」は窓の長さより先に Enter の宛先を疑う**（#1938）。
  `type_text` は 80 文字を超える本文を `session.paste` で PTY へ直に書き、Enter だけを
  `handle_key` へ通すので、Enter が宛先の判断（ツリーの行の選択 = FR-3.40 の Enter・パレット・
  アプリ内の入力欄）に吸われると「本文は画面にあるのに確定しない」になる。項目 154 は 1 巡目に
  右クリックで立った行の選択が残っていて、窓を伸ばしても成立しなかった（Issue の見立ての
  「Enter が効く前に窓が切れた」ではなかった）。落ちたときは `command_state`（Idle のまま =
  シェルが確定していない）・`active_tree_selection`・フォーカスを診断行に出して切り分ける
- **対話シェルが自分で回すループを「^C 1 回で止まる」前提にしない**（#2355）。
  `while …; do printf …; sleep 0.010; done` は周ごとの `sleep` を別のプロセスグループの前景ジョブで
  起こすので、`sleep` が終わってからシェルが端末を取り戻すまでの隙間に ^C が落ちると SIGINT は
  どこにも届かずループが続く（tako を通さない素の zsh で 450 回中 9 回。混んだ機ほど隙間が伸びる）。
  項目 154 の E4 はその直後の打鍵を「見えない入力欄に吸われた」と読み違えていた（打鍵は端末へ
  届いていた）。止めるループは POSIX では `( … )` で包み（サブシェルが前景に居続けるので ^C が
  必ず届く。ループが走り出してから送る同じ測り方で 0 / 150）、次の行を打つ前に
  `command_state` が Running を抜けるのを状態で待つ。止める必要が無ければ項目 155 のように
  自然に終わる長さにする
- **「画面の外まで遡って無いこと」を見る否定検査は、器越しなら器の履歴まで読み、範囲の錨を置く**
  （#2371）。器越しのペインは tako のグリッドに器の画面しか残らない（器が外側の端末を alt screen で
  使うので tako 側の履歴が増えない = `history=0`）。前の項目が器を ON のまま戻さないので、後半の
  項目のペインは既定で器越しになる。項目 154 は漏れの判定をグリッドの履歴で探していたので、出力を
  流している最中に漏れたエコーは器の画面の外へ押し出され、溜まった入力は E4 の ctrl-c で捨てられ、
  漏れていても通っていた（注入で実測）。判定は `st2371_assert_no_leak` の 1 実装を通す: グリッド +
  器の履歴（`reach::detached_capture` → `capture_history_joined`。セルフテストでは隔離ソケット）を読み、
  項目の頭でペインに打った錨（`st2371_scan_anchor`）が読んだ範囲に入っていなければ・器が読めなければ
  「無い」と読まずに落とす。どこで見つけたか（グリッド / 器の履歴）を失敗文で名指す
- **リトライで隠すなら上限と記録を必ず付ける**。上限まで待って駄目なら偽にする
  （検出力は固定待ちと同じか強い）。諦めたときは `TAKO_SELF_TEST_WAIT_TIMEOUT`
  に待った実測時間・画面末尾・実行環境を出す
- **失敗ログには実行環境を残す**。`TAKO_APP_SELF_TEST_ENV` に profile / feature 構成 /
  load average / 経過を出す（`--features visual-test` は gpui の leak-detection を
  有効にするので、同じソースでも数割遅い = 固定待ちがここでだけ落ちていた）
- **レイアウト・スクロールの幾何を読む前は「汚してから 1 フレーム描く」**（`notify_and_draw`）。
  #786 でペイン本体とクロームは `AnyView::cached` になったので、dirty でないフレームは
  子ビューを描き直さない = 幾何がキャッシュのまま残る。製品経路（IPC / MCP の dispatch
  ループ）は dispatch のあとに `cx.notify()` してから**レイアウトを変える Request なら
  その場で 1 フレーム描く**（#1370）ので、**直接 `dispatch` を呼ぶ検証側も同じ順序にする**。
  守らないと「操作が効いていない」ように見え、2 秒ポーリングの notify がたまたま挟まった
  回だけ通る（#232 の PDF アウトラインジャンプが #786 以降フレークになっていた実例）
- **例外は「製品側が描くこと」そのものを検査する項目だけ**（#1370 の項目 22b）。
  この項目は実 CLI を打って IPC ループを通し、`notify_and_draw` を**呼ばずに**
  `session.size()` が新しい取り分へ届くのを状態待ちで見る。検証側が描くと
  `TAKO_1370_LEGACY=1` でも通ってしまい検出力が丸ごと消えるので、
  「待つ前に汚して描く」という上の作法をここへ当ててはいけない。
  不変条件は番犬 `issue1370_ipc_redraw_watchdog` の
  `セルフテスト項目22bは描かずに待つ` が守る（`notify_and_draw` /
  `wait_for_drawn_state` の混入を file:line で名指しする）
- **`dispatch` 直呼びで md / PDF / 動画を開いたら `drain_pending_preview_loads` も自分で
  呼ぶ**。この 3 つは background ロードのキューへ積まれるだけで、実際に回すのは
  **UI 経路と IPC 受信ループ**。呼ばないと `Loading` のまま待ち続け、「他の何かが
  たまたま回した」回だけ通る（#826 で visual-test の md / md ストレス / PDF の
  3 か所がこれだった。`main` のバイナリでも同じ場所で落ちることを実測して確認）
- **ペインへ打つコマンドの env 代入は必ずクオートを通す**。値を素の `format!` で
  埋めると、data dir が既定の `~/Library/Application Support/tako` のとき
  `ZDOTDIR=…/Application` までが代入・`Support/…` がコマンド名として割れ、
  意図したプログラムが起動しない。`self_test::shell_env_command`（値を
  `tako_core::shell::quote_for_shell` へ通す）を使う。番犬テスト
  `selftest_env_assignment_watchdog` が違反行を名指しで落とす（#833）。
  **隔離起動（`TAKO_ISOLATED=1`）の data dir は `/tmp` 配下で空白が無い**ので、
  隔離検証だけを回していると踏めない = main 由来の確定失敗として残る。
  項目 41c / 41d の隔離 HOME はディレクトリ名に空白を入れてあり、
  `HOME=` / `PATH=` 側は毎回の隔離セルフテストで踏む
- **注入した fixture の状態は「守る」か「毎回作り直す」かを決めてから `await` を挟む**。
  検証用の会話・状態を注入したペインは 2 秒 tick の定期更新が**正しく**現実と
  突き合わせて消す（チャットの fixture は実 claude が動いていないので
  `apply_chat_refresh` が `chat_panes` から落とす）。注入から検査までに `await` が
  1 つでもあれば tick が挟まるので、`pin_chat_fixture` のように**読み取り対象から
  外して race を無くす**（判定そのものは変えない）。項目 98（#725）は MCP を 3 回
  往復するあいだに会話が消え、決定的に失敗して以降の項目が一切走らなくなっていた（#853）。
  番犬テスト `chat_fixture_pin_watchdog` が pin の欠落と順序違いを落とす。
  項目 115（#830）は pin を呼ばずに 81 発話の描画を `await` で待っていたので、tick が挟まった回だけ
  会話が消えて `display=Starter` のまま描画待ちが切れていた（混んだ機で 21 回中 3 回。#2727）。
  #2727 から同じ番犬が「注入した会話（`session_id` が `selftest-` / `visual-`）を入れた同期区間
  （前後の `.await` の間）で pin していない」も名指す。入れてから次の `.await` までに会話を片付ける
  （`chat_panes.clear()` / `.remove(`）注入は tick が割り込めないので名指さない。守られているのに規則が
  見分けられない形（pin 済みのペインへの入れ直し・最後の読み取りまで `.await` を挟まない・検査の直前の
  積み直し）は、その行か直前のコメント行に `tako:chat-fixture-ok <理由>` を書く（#2747 で既知の残りの表は
  空 = 削除。visual-test #745 は pin 漏れだったので直した）。守りを確かめるときは tick を運に任せず、
  項目 98 / 115・visual-test #745 のように `collect_chat_targets` → `load_chat_refresh` → `apply_chat_refresh` を
  その場で 1 周回して会話が残るかを見る。pin したペインを節の後も使い続けるなら、節の後片付けで
  `chat_fixture_panes` から外す（#745 = フォーカス中の元のペインを使う）。会話の配置を測る検査は、測る時点で
  会話が `chat_panes` に残っていることも見る（消える前に 1 度描かれた `chat_text_index` / `chat_body_lists` は
  会話が消えても残るので、#745 の表の検査は会話が無いまま古い配置を測って素通りした = 偽の PASS。#2747）
- **PTY へ書く Enter は CR（`\r`）**。端末が Enter として送るのは CR で、PowerShell
  （PSReadLine）は素の LF を**継続行（`>>`）の開始**と解釈するので打ち込んだコマンドが
  確定しない。POSIX 側は tty の ICANON + ICRNL が CR も LF も改行へ倒すため、
  **CR に寄せれば両方の方言で通る**（方言差ではないので `ShellDialect` ではなく
  `self_test::pty_line`（本文 + CR）に置いてある）。項目 94（#702 alt screen）は
  `format!("{cmd}\n")` のせいで Windows において確定失敗し、**94 以降（チャット操作 /
  準備中 / 設定画面 / limit-resume）が 1 つも走らない**状態だった（#897）。番犬テスト
  `selftest_pty_enter_watchdog` が `.write(…)` の**括弧の釣り合いで式を切り出して**
  違反行を名指しで落とす（項目 94 は `format!(` と `"{}\n",` が別の行にあり、
  行単位の走査では見つからなかった）
- **1 つの `check` に条件を積み上げない**。`&&` 連鎖は「どれで落ちたか」が出力から
  確定できず、原因の切り分けに実機の再現待ちが要る。経路ごとに `check` を割り、
  診断行には**判定に使った材料そのもの**（応答本文・状態の有無）を出す
  （#853 で `list` / `code` / `markdown` の 3 本へ分割した）
- **再描画の回数を数える検査は「測る窓が汚れていないこと」を先に確かめる**。
  `pane_body_renders` / `pane_header_renders` / `chrome_renders` は**アプリ全体の
  カウンタ**なので、窓のあいだにアプリ全体を汚す `cx.notify()`（2 秒 tick 等）が
  挟まると可視ペイン全部が描き直り、**製品の不具合と区別が付かない数字**になる
  （項目 110 の `body +2 header +2` は「意図的な全体 notify」と同じ値。#858。
  項目 108 は同じ穴で `chrome +2` になり load 27 で FAILED / load 14 で ok。#995）。
  時間で動くもの（ヘッダの時計 #803）と持ち越し（`term_pending_app`）は測る前に
  窓の外へ出し、外から来る汚れは**検出してやり直す**（上限つき・各試行を記録・
  全滅なら FAILED）。上限の回数は `state_wait_budget` と同じ方針で混み具合に応じて
  **伸ばすだけ**（`guard_attempts`）。
  **汚れの証人は「測る量の外側」から選ぶ**のが肝（#995）。測る量そのものを証人に
  すると、外から来た汚れと本物の回帰が同じ数字になって区別できない:
  - 項目 110（測るのは**ヘッダ**）→ 証人は `chrome_renders`
    （キャッシュしたクローム 4 枚は**アプリ全体が汚れたときだけ**描き直る
    = 可視ペインの枚数に依らない）
  - 項目 108（測るのは**クローム**）→ 証人は `pane_body_renders` の増分が **2 以上**
    （出力を流したのは 1 ペインだけなので、2 枚目の本体が描き直れば全体が汚れた証拠）。
    ヘッダは `TAKO_803_NO_HEADER_CACHE=1` だと毎フレーム描き直るので証人にしない

  判定は純粋関数（`redraw_window_clean`）・窓の作り方は 1 実装
  （`measure_output_redraw`）に寄せてあるので、同じ形の検査を足すときは
  `RedrawSubject` を 1 つ増やすだけでよい。やり直しが本物の回帰を隠さないことは
  「窓が汚れていない状態で増分が出る」注入（110 = `TAKO_858_INJECT=header` /
  108 = `TAKO_995_INJECT=chrome`）で毎回確かめられる
- **打ち込む fixture は「ペインの実寸が届いてから」描く。高さが要るなら専用タブへ**（#1162）。
  端末は既定の 80x24 で作られ、実寸はレイアウトが走ったフレームで初めて届く
  （ビューは `AnyView::cached` なので dirty でないフレームは描き直さない = #786）。
  順序を揃えないと **fixture を 80x24 の格子へ描いてから実寸へ縮む**ので、
  収まる回と収まらない回が入れ替わる。項目 102（#1131 の 25 桁ダイアログ = 13 行）は
  実測 `size=(58, 9)` のペインで箱の上端と `❯ 1.` が画面の外へ出て `shown=false` になり、
  分類は無罪なのに **103 以降が 1 つも走らなくなっていた**（`load` と対応しなかった理由も
  これ = 混み具合ではなく先行項目が残したレイアウト次第）。読む前に
  `notify_and_draw` で 1 フレーム描き、**高さが要る fixture のペインは専用タブに 1 枚で作る**
  （`TabNew` = 全高。最後のペインを閉じればタブごと畳まれるので後片付けも増えない。
  項目 813 の `make_fixture_pane` と同じ手）。分割で作っていた終了状態
  （分割元のタブがアクティブ・分割元にフォーカス）は `Focus` で戻す
- **dispatch の応答は固定回数の窓で待たない**（#1162）。`for _ in 0..20 { wait(cx, 300) }` は
  「20 回 × 300ms = 固定 6 秒」の予算で、混んだ機では応答の形になる前に使い切る。
  `wait_for_dispatch_state`（`wait_for_app_state` の `&mut TakoApp` 版）で状態を待ち、
  上限は `state_wait_budget` で機の混み具合に応じて**伸ばすだけ**にする
  （縮めない = 環境で判定が緩くならない / 4 倍で打ち切る = 回帰があるとき待ち続けない）。
  番犬テスト `dispatchの応答を固定窓で待っていない` が違反行を名指しで落とす
- **「増えた数」を固定窓で測らない**（#1153）。総数の差分は、窓のあいだに
  **関係のない何かが減る**と成立しない。項目 657 は `MenuInvoke` の直後 2.4 秒のうちに
  先行項目の検証用ペインがコマンド終了で畳まれ、`invoked=true tabs=8->4` = アクションは
  発火しているのに `tabs().len() > before` が偽になっていた（#1124 の実測）。
  **作ったものの ID が押す前の集合に無いか**で見れば、他のタブ・ペインの増減に依らない
  （注入 `TAKO_1153_INJECT=tabgone` の実測: `tabs=9->9 new_tab=Some(33)` で新経路は通る）。
  番犬テスト `固定窓のあいだに増えた数を測っていない` が違反行を名指しで落とす。
  「N 行増える」を固定窓で測る形も同じ穴で、**混み具合で 1 行の間隔が伸びる** fixture
  （POSIX の `sleep` は 1 行ごとに fork + exec が入る）では窓を使い切る → 状態待ち +
  `state_wait_budget`。**窓を伸ばしたら、窓の長さに比例する上限（再確認の回数など）も
  同じ率で伸ばす**（項目 113 の合図の往復の上限 = 窓 / 再確認の間隔 + 2。#1153 で率に寄せ、#2344 で
  定数の上乗せをやめた）
- **「省いた数 ≥ 渡した数」のような比で判定しない**（#2344）。比は fixture の 1 行の間隔や
  端末の描き方（tmux は描き直しの 7〜8 割にカーソルの制御列を付ける）で決まる量で、製品の
  性質ではない。項目 113 はこれで 4 回中 3 回落ちていた。**構成上必ず成り立つ上限**（不可視の
  ペインで合図が往復するのは再確認の間隔に 1 回）・**その検出力が立っていること**（上限を超える
  数の合図が届いた）・**分類の確認**（必ず渡す往復が出力に比例しない）の 3 本へ割り、判定は
  純粋関数（`hidden_delivery_verdict`）にして実測の数値で単体テストする。A/B は
  `TAKO_2344_LEGACY=1`（分類を戻す = ③ で落ちる）・`TAKO_2344_INJECT=nogate`（ゲートを外す =
  ① で落ちる）
- **表示状態を読む前に「材料が揺れていないか」を状態で待つ**（#1153）。
  `pane_display` の材料はどれも時間で解ける途中状態を持つ: `command_state` は
  OSC 133 D が届くまで `Running` / `busy_children` は sleep_guard の 2 秒 tick が
  更新するまで真 / 生成直後の猶予（#720）が生きていれば `Preparing`。
  **とくに猶予は role を付けると長い方（`SettleKind::Agent` = 25 秒）へ切り替わる**
  （`PaneSettle::state`）ので、role を貼った直後に 1 回読む形は
  `display=preparing` / `settling=true` / `reason=null` を読んで**25 秒間ずっと**落ちる
  （#1153 / #1124 の実測。`prune_pane_settle` の 2 秒 tick が追いつく前に読むと踏む）。
  **混み具合と単調に対応しない**（load 1.63 の静かな機でも落ちた）ので、待ちの長さでは
  なく状態で待つ。診断行には材料そのもの（`pane_display_diag` = `display` / `reason` /
  `state` / `has_role` / `busy_children` / `released` / `settling`）と `waited=` を毎回出す。
  **作ったばかりのペインがスターターに着くのを待つ場面も同じ**（#2013）: 項目 93 (c)（#694 の
  判定表）は 40 × 100ms の固定 4 秒窓で、混んだ機ではシェルの起動（OSC 133 の Idle）と
  `busy_children` の 2 秒 tick が窓に収まらず、窓が切れた直後の診断が `state=Idle busy=false`
  （= 待てば着いていた）で落ちていた。`wait_for_app_state` + `state_wait_budget`（素の上限 15 秒）
  へ寄せ、旧の窓は A/B の腕として**予算の値**で残す（`TAKO_2013_LEGACY=1`。注入は
  `TAKO_2013_INJECT=late|never`、診断行は `TAKO_SELF_TEST_2013`）。この形（「読む → 抜ける →
  待つ」で待ちがループの末尾にある）は `for` の直後の行が `wait` の形だけを見る既存の番犬を
  すり抜けていたので、#2013 は `pane_display_for` を本文に持つ固定回数ループを名指しする番犬を
  入れた（項目 94（#702）/ 97（#720）の残りは既知リストで段階導入）。**#1902 でこの番犬を
  下の「回数の窓で待たない」へ一般化し、既知リストもそちらへ移した**
- **回数の窓で待たない**（#1902。#1890 と #2013 の一般化）。`for _ in 0..N { …; 成立なら
  break / return; 待つ }` は「N 回 × 待ち」の**固定の予算**で、窓の長さがビルド（debug は桁で
  遅い）と混み具合に追従しない。#1890 の `large-file-decor` は窓を release の塗りだけで決めて
  いたので、入った時点から debug では一度も通っていなかった。**待っている相手が何であれ同じ穴**
  なので、判定式の needle ではなく形で見る。
  - **background の仕事を待つなら `wait_for_background_state` の 1 実装**: `probe` が
    `BackgroundWait::{Landed, Running, Settled}` を返し、**走っている間だけ**待つ（上限は止まった
    ときの保険 = `state_wait_budget`）。**走り終えたのに揃わなければ**（`Settled` が
    `BACKGROUND_SETTLE_POLLS` 周期続けば）上限まで待たずにその場で偽 = 検出力は回数の窓より強い。
    「走っている」は製品が既に持つ印から採る（プレビューは `preview_background_running` =
    `Loading`・`view_highlights_running`・PDF の `pending_pdf_rasters` / `active_pdf_rasters`、
    tasks は `list_poll.inflight` / `status_inflight` / `sending`、hover は `lsp_hover.inflight`）。
    **積んだだけの仕事は走っていない**: 読み込みと塗りの待ち行列（`pending_preview_loads` /
    `pending_highlights` 等）は描画では流れない（#826）ので、流し忘れは `Settled` で即座に落ちる。
    相手が別プロセスで「走っている」を言えないとき（偽サーバの診断）は `Landed` / `Running`
    だけを返す（= 状態待ち + 伸びる上限）。節が dispatch を直に呼んで開いた読み込みは、呼び手が
    開いた直後に `drain_pending_preview_loads` を流す（IPC の `after_dispatch` の代わり。UI の経路の
    後の待ちでは流さない = 製品の流し忘れを試験が隠さない）。`probe` は読むだけなので、製品の処理を
    試験の手で回さない（動画の末尾判定は製品と同じ ticker `ensure_video_ticker` に回させる）
  - **画面の静止を撮り直して待つなら `wait_for_quiet_frame` の 1 実装**（#1902 の 2 回目）: 毎周期
    1 フレーム描いて撮り、**前の周期の絵と同じ**で `ready` が真なら `QuietFrame::Quiet`。動いている
    相手（シェルのプロンプトの再描画・画像のデコード・フォントの組み直し）は「走っている」を
    言えないので、上限は `state_wait_budget` の保険（上限まで動けば `Moving`・撮れなければ
    `NoCapture`）。A/B・注入・診断行は `wait_for_background_state` と同じ口（静止 = `outcome=Landed`）
  - **シェルの出力・状態（PTY）を待つなら `wait_for_pty_state` の 1 実装**（#1902 の 3 回目）: 画面の
    文字・OSC 133 のコマンド状態・OSC 7 の cwd・alt screen・ペインログの書き出し・fd の回収は
    「走っている」を外から言えないので 2 値（揃った / まだ）で待つ（上限は `state_wait_budget` の保険）。
    `probe` は `FnMut(&mut TakoApp, &mut Window) -> bool` で**毎周期**呼ぶ（ツリーの根の同期・セル座標の
    解決・表示の推移の記録・一過性の状態を掴んだら覚える、を中に書ける）。**判定は待ちの戻り値で行う**:
    注入は観測だけを遅らせるので、`probe` が外の変数へ写した値は遅らせた回も揃って見える（写した値で
    判定すると旧の窓でも通ってしまい A/B にならない）。観点ごとに判定を持つ節（#64）は観点の判定の後に
    戻り値の判定を置く（揃わずに上限へ届いた回はどれかの観点が先に名指しで落ちる）。判定のラベルが別なら
    待ちも分ける（#566 のマーカーと #775 の台帳）。「決まった長さだけ追って、その間に悪い絵が出ないか」
    を見る周回（#720 の押下後 140 × 50ms）は待ちではなく観測の窓なので寄せない（既知リストの計測）
  - A/B は `TAKO_1902_LEGACY=<項目>`（旧の回数の窓 = 予算の値 `text_wait_budget(回数, 間隔, 素の上限)`
    で残す）、注入は `TAKO_1902_INJECT=late|never[:<項目>…]`（**観測だけ**を遅らせる）、診断行は
    `TAKO_SELF_TEST_1902`（`item=` / `outcome=` / `waited=` / `budget=` / `polls=` / `legacy=` /
    `capped=` / `inject=`）。塗りそのものの遅れは製品側の `TAKO_1890_INJECT=slow:<ms>`、塗りを
    捨てるのは `drop`。実経路は `scripts/test-background-wait-1902.sh`（`TAKO_ISO_PROFILE=debug|release`）。
    不等式（旧の窓 < 注入の遅れ = 旧の窓 + 5 秒 < 新の素の上限）は
    `背景待ちの注入の遅れは旧の窓を超えて新の上限に収まる` が**ソースから採った全呼び出し**に対して検査する
  - 番犬 `回数の窓で待っていない` が、main.rs の `mod self_test` と `src/self_test/*.rs` の
    固定回数（`for … in 0..`）のループのうち、本文（インデントで閉じ括弧まで）に**待ち**
    （`wait(cx, ` / `.timer(` / `sleep(cx, ` / `thread::sleep(`）と**抜け**（`break` / `return`）を
    両方持つものを `ファイル:行（キー）` で名指しする。キーは「ファイル名: ループの後の最初の
    `check(` / `fail(` のラベル」（無ければ「ファイル名: fn <囲む関数>」）。#1902 の時点の残りは
    既知リスト `KNOWN_COUNT_WINDOWS`（キーと分類 = 別プロセス / UI / 計測・観測。background と
    画面の静止は 2 回目、PTY は 3 回目の移送で 0 件）で段階導入する（減る方向にしか動かさない）。#1162 / #1153 / #1165 /
    #1180 / #771 の needle 別の番犬はそれぞれの寄せ先を案内するために残す（形の番犬が上位）
  - **上限が固定値の状態待ち**（`wait_for_preview_state(…, Duration::from_secs(3), …)`）は
    回数の窓ではないのでこの番犬には当たらない = 下の #1837 の番犬の担当（形が違うので並べる）
- **状態待ちの関数でも上限を固定値で渡さない**（#1837）。「巨大ファイル後に通常表示へ復帰」
  （#1660）は `wait_for_preview_state` で状態を待っていたが、**上限が固定 3 秒**で混み具合に
  伸びないので、load 30〜50 の機ではファイルの監視 → 読み込み → 差し替えが 3 秒の外へ出て
  落ちた（#1835 の worker の実測。main でも再現）。上限は `state_wait_budget`（を通す関数。
  ここは `restore_1660_budget` = 素の上限 10 秒）で決めて変数で渡す。旧の上限は A/B の腕として
  予算の値で残す（`TAKO_1837_LEGACY=wait`。注入は `TAKO_1837_INJECT=late|never`、診断行は
  `TAKO_SELF_TEST_1837`）。この形は「`wait` の直後に読む」「固定回数のループ」を見る既存の
  番犬に当たらないので、番犬 `プレビューの状態待ちを固定の上限で待っていない` が
  `wait_for_preview_state` の引数（クロージャの手前まで）に `Duration::from_secs(` /
  `from_millis(` を書いた呼び出しを名指しで落とす。#1837 の時点の残り 18 か所は既知リスト
  `KNOWN_FIXED_PREVIEW_WAITS` で段階導入（減る方向にしか動かさない）
- **画面のエコーを固定窓で待たない**（#1165）。`for _ in 0..8 { wait(cx, 800).await;
  ok = focused_contains(…) }` は「リトライループで延ばしてある」ように見えて**予算が
  固定**（8 × 800ms = 6.4 秒）で、混み具合に追従しない。項目 1b（TERM / COLORTERM 注入）が
  load 12.9 でこれを使い切り、**最初の項目なので 1c 以降が 1 つも走らなかった**
  （#1165 の実測）。`type_until_focused_text`（状態待ち + `state_wait_budget` の上限 +
  上限つきの送り直し）へ寄せる。**送り直しに Ctrl-C を挟まない**のは、待っている相手が
  自分で終わる短命なコマンドだからで、進んでいる最中に殺すと判定が却って不安定になる
  （画面を保持し続ける fixture を扱う項目 102 は Ctrl-C を挟む = 事情が違う）。
  番犬テスト `固定窓のあいだに画面の文字列を待っていない` が違反行を名指しで落とす。
  **既存の番犬（`画面の文字列を待つ検査は固定待ちに依存していない`。#796）は固定待ちの
  「直後」しか見ないので、リトライループに包むと見逃す**——アンカーは #1153 の
  「`for _ in 0..N {` の次行が `wait(cx,`」を共有し、肯定形かどうかの判定
  （`has_positive_focused_contains`）も 1 実装を共有する
- **打ち込んだ CLI の結果を固定の予算で待たない**（#1353 / #1364）。ペインへ打った
  `tako …` が判定できる形になるまでには**シェル起動 → CLI プロセス起動 → IPC →
  dispatch → アプリの状態更新**の 4 段が乗る。`wait(cx, 800).await;` の直後に
  `window.update` で状態を読む形も、`for _ in 0..60 { wait(cx, 100).await; … }` の
  固定窓も、混み具合に追従しないので使い切れば**その項目以降が 1 つも走らない**
  （項目 44 = 固定 1 秒が load 103 で・項目 22 = 固定 800ms / 項目 63 = 固定 6 秒窓が
  load 96 で。#1353 は origin/main のバイナリでも落ちた）。
  `wait_for_app_state` + `cli_state_budget`（旧の固定予算を A/B のために残したまま、
  新経路は `state_wait_budget` で伸ばす）へ寄せる。番犬テスト
  `打ち込んだcliの結果を固定予算で待っていない` が違反行を名指しで落とす。
  **既存の番犬（#796）は「固定待ちの直後 3 行が `check(`」×「肯定形の
  `focused_contains`」の 2 条件しか見ない**ので、待ちのあとに `let … =` が挟まる形と
  判定材料が状態読み（`display_offset()` 等）の形は**二重に対象外**だった。
  - **アンカーは「打ち込んだ CLI コマンド」**（手前に `type_text` + `{cli}`）。
    待つ相手がアプリの中ではなく**別プロセスの往復**だとソースから言えるのがこの形で、
    `window.update` の中で操作まで済ませている形（待つ相手が居ない）を巻き込まない境界
  - **A/B の腕は「旧の形」ではなく「旧の予算の値」で表す**（`cli_state_budget` の
    `legacy_window`）。旧の形をコードに残さないので、番犬に legacy の除外が要らない
  - **混み具合は人工負荷では再現できない**。`yes` を 68 本立てて load 134 まで上げても
    短命な CLI の起動は遅れず、旧の腕（固定 800ms）が `waited=0.1s` で通った（実測）。
    Issue が観測した**遅れる材料そのもの**を注入する（`inject_cli_wait` の
    `late` = 旧の予算 + 5 秒 / `never` = ずっと観測しない = **新経路でも落ちるのが正しい**）。
    不等式（旧の予算 < 注入の遅れ < 新の素の上限）は単体テストが全呼び出しに対して検査する
    （呼び出しは**ソースから採る** = `cli_wait_budgets`。手で並べた表は移送のたびにズレる）
  - **一度に全部を移さない**。残りは `KNOWN_FIXED_CLI_WAITS`（`check` のラベルがキー）で
    段階導入する。リストは**減る方向にしか動かせない**（直したのに残っていると
    staleness 検査が落ちる）。**#1375 で残り 16 件を移して空になった**ので、
    新しく混入した形はリストへ足さずに移送する
  - **移送先は 1 実装**（`wait_for_cli_state`。#1375）。`item`（A/B のキー）/
    `legacy_window`（旧の固定予算。固定窓なら **N × M の総和**）/ `base`（新の素の上限）を
    渡すと、A/B の口・注入・診断行（`TAKO_SELF_TEST_1375`）までまとめて付く。
    `TAKO_1375_LEGACY=18,73f` のように**項目ごと**に旧の腕へ戻せる
    （`check` は 1 つ目の失敗でプロセスごと止まるので、全部戻すといちばん早い項目しか
    観測できない = #1173 と同じ理由）
  - **「分割して新ペインを操作する」形は前提を 2 段に割る**（#1375 の項目 47 / 47b /
    73c / 73f）。①分割の着地（`split_focus_new_pane` = 打つ前のペインと違うペインへ
    フォーカスが移る・**作られた ID を返す**）②その ID が素のアイドルになる、の順で
    どちらも状態で待つ。以降の検査はフォーカスではなく**返った ID** を見る。
    項目 73f の旧実装は 60 × 250ms の固定 15 秒窓で ①② を同時に待っていて、
    高負荷（load-after 101.64）の隔離セルフテストで実際に落ちた
    （`TAKO_APP_SELF_TEST_FAILED: 73f: split で新ペインへフォーカスが移らない`
    = **以降の項目が 1 つも走らない**）。さらに旧実装は**分割コマンドを打ったあとに**
    「分割前のフォーカス」を読んでいたので、分割が先に着地した回は比較相手が新ペイン
    そのものになり、窓を使い切るまで真にならなかった（待ちを伸ばしても直らない形）
- **描画・レイアウト由来の状態は「毎周期 1 フレーム描いて」待つ**（#1364）。
  `pane_text_areas`（= 1 度でも描かれたペイン）のような材料は、**dirty でない
  フレームでは更新されない**（#786 で本体とクロームは `AnyView::cached`）。
  `tako split` のような IPC / dispatch 由来のレイアウト変更は、製品経路では受信ループが
  `cx.notify()` してから次フレームを描くが、**セルフテストの待ちの中では誰も汚さない**
  ので待っても永久に届かない。`wait_for_drawn_state`（毎周期 notify + draw・観測だけを
  予算で待つ）を使う。
  実測（#1364 の項目 63）: 新ペインは `born=true` のあと 24.4 秒待っても
  `pane_text_areas` に載らず、**描かれないペインのシェルは 1 行も出さない**ので
  マーカーも出なかった。旧実装はここを**分割元のペイン**で見ていたため
  `painted=true` の偽陽性になり、原因が「マーカーが出ない」に見えていた
  （真因は待ち不足ではなく**証拠源の取り違え + 再描画の不発**。製品側の再描画不発は #1370。
  **ただし項目 22 の `tree().layout()` の取り分は dispatch で同期更新されるので #1370 とは別**
  = 別途の調査で確定。描画内でしか更新されないのは cols / rows 側）。
  **証拠源は作った ID のペインから採る**（フォーカスで追うと、新ペインのコマンドが
  終わった瞬間に分割元へ戻って証拠源が入れ替わる = #1175 と同じ「流れない場所から採る」）
- **最初の項目が落ちたら「なぜ」までログに出す**（#946）。項目 1b（TERM / COLORTERM 注入）は
  **最初なので落ちると 1c 以降が 1 つも走らない**。失敗時は `TAKO_SELF_TEST_946` の 1 行に
  `cause=`（`injected` / `inherited` / `unexpected` / `no-echo`）と親プロセスの TERM /
  COLORTERM を出し、「注入が効いていない（親から継承した）」と「エコーが返っていない
  （待ち・入力経路）」を**ログだけで切り分けられる**ようにする。判定は
  `tako_core::terminal::diagnose_termchk`（純関数）で、GUI 無しで全分岐を単体テストできる。
  **SKIP にはしない**（上の #771 と同じ理由: SKIP は本物の回帰も隠す）
- **実 claude の応答を固定窓で待たない**（#771）。`TAKO_SELF_TEST_CLAUDE` 系
  （45c=#28 / 95c=#716 / 97c=#720 / 101c=#749）が待っている相手は**実 LLM** なので、
  応答までの時間は機の混み具合で桁が動く。項目 101c は 600 × 500ms = **固定 300 秒**の窓で
  待っていて、load1 が 11〜79 の機では 2/2 回 `saw_marker=false` になっていた（#771 の実測）。
  `wait_for_claude_state`（状態待ち + `state_wait_budget` の上限）へ寄せる。要点は 4 つ:
  - **上限に届いても SKIP にしない**。SKIP は回帰も一緒に隠すので FAILED のままにし、
    切り分けは診断行でやる（`TAKO_SELF_TEST_771` = `ok=` / `waited=` / `budget=` /
    `capped=` / `load=`、諦めたときは加えて `TAKO_SELF_TEST_WAIT_TIMEOUT` の
    `screen_tail=`）。`capped=true` = 4 倍まで積んでも足りなかった印
  - **画面末尾は「見ていたペイン」から採る**（`pane_screen_tail`）。実 claude の待ちは
    フォーカスとは別のペイン（引き継ぎの後任・チャット用の専用ペイン）を見ているので、
    フォーカスの画面を貼っても切り分けの材料にならない
  - **駆動（信頼ダイアログの承諾）は毎周期・観測だけを予算で待つ**。`step` の第 2 引数
    （`observe`）がそれで、注入のあいだも相手は前へ進む（承諾を止めると claude が
    起動せず、遅れの再現ではなく別の失敗になる）
  - **素の上限は旧の固定窓より広く採る**（101c は 300 秒 → 360 秒）。等しいと
    「空いている機では旧と同じ」= `TAKO_771_LEGACY=1` との A/B が取れない。
    不等式（旧の窓 < 注入の遅れ < 新の素の上限）は
    `注入の遅れは旧の窓を超えて新の上限に収まる` が**ソースから採った全呼び出し**に対して
    検査する

  番犬テスト `実claudeの応答を固定窓で待っていない` が違反行を名指しで落とす。
  **既存の番犬（#1153 / #1165）は「`for _ in 0..N {` の次の行が `wait(cx,`」しか見ない**ので、
  待ちがループの**末尾**にある形（`… if ok { break; } wait(cx, 500).await;`）を見逃す
  ——実 claude の待ち 14 か所のうち 4 か所がその形だった。#771 の番犬は本文を
  インデントで閉じ括弧まで採り、`break` を持つループ（= 待ちの結果を判定に使うループ）だけを
  名指しする（片付けの Ctrl-C 連打は何回叩いたかだけが意味を持つので対象外）。
  番犬が region を見つけられるのは**ブロックの入口の行に gate がある**ときだけなので、
  実 claude の e2e を足すときは `if claude_e2e_enabled("<tag>") {` のように
  ブロックを開く行で名乗る（#716 は `if let Some(chat_pane) = claude_pane` だったため
  どの番犬からも見えず、11 か所の固定窓が残っていた → `.filter(|_| claude_e2e)` を足した）
- **製品側のタイムアウトはテスト側の予算では解けない**（#771）。`saw_marker=false` には
  ①テスト側の窓を使い切った ②送達フロー（`PromptFlow`）が **120 秒**で諦めた
  ③実 claude がまだ考えている、の 3 通りがある。②はテストの待ちを伸ばしても変わらないので、
  診断行に `prompt_flow=`（対象ペインのフローの状態 / `none` = もう無い）を出して
  区別できるようにしておく
- **疑似 TUI の fixture は「ペインの起動コマンド」で描く。打ち込むなら準備を待つ**。
  既にあるペインへ打ち込む形は Windows で 3 通り壊れた（#903 の実測）:
  ①状態切替の Ctrl+C で**器（psmux）の client が終了**し外側 PTY ごと死ぬ
  （client 自身が PowerShell スクリプトなので pipeline ごと終わる）②**器越しの打鍵から
  非 ASCII が落ちる**（`─` / `❯` が消えて ASCII の本文だけ残る。器の中のシェルが自分で
  印字する経路は無傷だと対照実験で確認 → 製品側の疑いは #907）③起動途中の PTY は
  打鍵を落とす（#640）。状態を切り替えたいなら**ファイルの書き換えで描き替える**
  （`ShellDialect::repaint_file_loop`。変化が無ければ描き直さないのでちらつかない）。
  番犬テスト `打ち込む疑似画面のfixtureはシェルの準備を待っている` が
  `paint_and_hold` の使い方を「起動コマンドとして渡す」か
  「`wait_for_pane_ready` で待ってから打ち込む」の 2 通りに縛る
- **ペインで走らせるシェル片は PowerShell では `-EncodedCommand` で渡す**
  （`ShellDialect::shell_snippet_command`）。器（psmux）は内側コマンドを**自分で
  単語分割する**ので、引用符入りの `-Command '<片>'` は届く前に壊れて**セッションが即死**する
  （#875 が実行ペインで踏んだ 3 層問題と同じ。実機 A/B: `-Command` は
  `no server running on session …`、`-EncodedCommand` は生存して画面を描いた）。
  base64 は `A-Za-z0-9+/=` だけなのでどの層も通り、非 ASCII も UTF-16 のまま運べる。
  符号化は `platform::shell::encode_powershell_command` の**1 実装**を共有する
- **PTY 起動の失敗理由を捨てない**。セルフテストの `spawn_session` の `Err` を捨てると
  「起動できなかった」が「画面に出ない」として現れ、原因が fixture 側にあるように見える
  （#903 が長引いた理由の 1 つ）。`spawn_error` を診断行に出す
- **実シェルに読ませるファイル（統合スクリプト等）はテストごとの置き場へ書く**（#2659）。
  同じテストプロセスの並列のテストが 1 つのファイル（`%TEMP%\tako-si-test-<pid>\tako.ps1`）を書き直すと、
  Windows では読み手か書き手の片方が共有違反（OS エラー 32）で落ちる（CI で 306 回に 2 回。
  書き手の panic と、読み手が黙って統合なしになり 30 秒待ちが切れる回の両方が出た）。
  置き場は `ScratchDir::new` で作り、自分のファイルを書いてから自分のペインに読ませる。
  番犬 `issue2659_pwsh_script_share_watchdog`
- **シェル統合を要る項目は「配置されているか」でゲートしない**。#2432 より前の Windows の
  `shell_integration::status().installed()` は「`$PROFILE` のブロックが *いまの
  data dir の* `tako.ps1` を指しているか」で決まっていたので、**`TAKO_ISOLATED=1` が
  data dir を pid ごとに変える隔離セルフテストからは配置が見えない**。ここをゲートに
  すると同じ機・同じコードでも起動の仕方で「skip される回」と「走る回」が入れ替わり、
  レシピどおりに回すと**その機能が永久に未検証**になる（項目 41 / 41b の OSC 7 / 133 が
  これで、#1073 の症状の半分を作った）。問うのは「統合を読ませたシェルを**起こせるか**」で、
  `ShellDialect::integration_shell_command`（統合スクリプトを自分でドットソースした
  対話シェル。POSIX は spawn 時の env 注入で完結するので `None` が正しい）で
  **専用ペインを 1 枚立てて中で完結させる**（#889 の項目 93 / #1091 の項目 41）。
  判定は配置状態を引数に取らない純粋関数（`osc_selftest_runnable`）へ置くと、
  ゲートが配置へ戻ることが構造的に起こらなくなる
- **専用ペインへ移すときは「起こした場所」が答えになっていないか確かめる**。
  ペインの `cwd` は spawn 時の値がそのままセッションへ入る（OSC 7 を待たない）ので、
  期待値と同じ場所で起こすと `cd` が 1 文字も届かなくても cwd 検知が成立する。
  **期待値とは別のディレクトリで起こし、その前提自体を `check` で見る**（#1091）。
  同型の穴は「分割元の cwd が既に期待値」でも生える → 継承の判定には
  **フォーカスが別のペインへ移ったこと**を必ず含める（`split_inherited_cwd_ok`）
- **visual-test の節は「自分が撮る場面」を節の頭で自分で作る**。全節実行は 1 プロセスで
  節を順に回すので、前の節が残したペイン・その出力・ツリーのルート（削除済み fixture を
  指したまま）がそのまま次の節の画面へ載る。ちらつき節（#932）の `idle-4pane` は
  「素のシェル 1 枚から 3 分割した 4 ペインが静止している」を見るのに、全節実行では
  `terminals=7 distinct=67 changed=72` で**必ず**落ちていた（単独実行は
  `terminals=4 distinct=1 changed=0` = 緑。#1083）。**節の並びで直さない**
  （順序を変えても「前の節が汚す」構造は残り、節が増えるたび再発する）:
  **`ensure_fresh_scene(window, cx, "<節名>")` を節の頭で呼ぶ**（新しいタブへ移り →
  残りのタブを全部閉じ → ルートを本番と同じ経路（`sync_filetree_roots`）で作り直し →
  プロンプトが出るまで状態で待つ）。**用意した前提そのものも `check` で見る**
  （前提が崩れたときに「検査対象が壊れた」と読み違えないため。ヘルパーがやる）。
  最後のタブは閉じられない（`close_tab` が `LastTab` を返し UI 層がアプリを
  終了させる）ので、**新しいタブを作ってから**残りを閉じる
- **画面の外の持ち越しも節が自分で決める**（#2716。単独では通るのに全節実行で止まる形）:
  - **言語サーバの差し替え口（`TAKO_LSP_BIN_<ID>`）は `vt_lsp_override(window, cx, id, Some(パス) | None)`
    で書く・外す**。実行ファイルの解決は ID ごとに覚えられ（#1769）、env を書くだけでは先の
    `.rs` の節が覚えた解決（隔離 HOME で動かない PATH の rust-analyzer）が勝って差し替えが効かない
    （lsp-context-menu ① が 3/3 落ちた）。補助は書くたびに restart の口（`tako lsp restart
    --name <ID>` と同じ dispatch）で覚えを捨てる。外すときは env を消すだけ（restart は開いた文書が
    無くても器を起こし直すので、外すたびに撃つと実の PATH の解決が次の節へ着地する）。直に
    `set_var` すると番犬 `issue2716_full_run_carryover_watchdog` が file:line で名指す
  - **言語サーバの受け持つ拡張子の fixture を画素で比べる節は、言語サーバを決めてから状態の着地を
    待って基準を撮る**（bracket-match = 実行できないパスへ差し替え → `vt_lsp_settled` を待つ。未導入の帯が
    節の途中に出ると器が縮む）。言語サーバに用の無い節は fixture を受け持たない拡張子にする（#2714）。
    受け持つ拡張子のまま言語サーバを測らない確かめ（全節実行の cpp / python の構文の色）は、
    `vt2716_rgba_lsp` で診断の無い偽サーバへ決めて着地を待ち、比べる範囲（行の矩形）が空なら
    RGBA の前に名指して止める（未導入の帯が狭いペインの本文を押し出し、0 px を「色が付かない」と
    読み違えた）
  - **dispatch で直に開いたプレビューは `drain_pending_preview_loads` で流す**（#826 / #2716 の #745。
    流さないとファイル監視の読み直しが来たときだけ揃う）
  - **全節実行と言語サーバの節は `TAKO_LSP_AUTOSTART=1` で起こす**（#2048 の隔離起動は文書を開いても
    言語サーバを起こさない）。欠けていれば `vt_require_lsp_autostart`（全節実行の頭と `vt_lsp_override`）が
    FAILED ではなく `TAKO_VISUAL_TEST_UNMET` の行と終了コード 3 で止まる（落ちたのではなく起こし方の誤り。
    以前は lsp-context-menu ① の「言語サーバの節が無い」の FAILED に見えていた）
  - A/B は `TAKO_2716_LEGACY=md-edit-resume|lsp-override|bracket-match|chat-table|autostart|rgba-lsp`（`1` で全部）、
    持ち越しの注入は `TAKO_2716_INJECT=split|stale-resolve|no-reload|late-band,resolve-ms=400`（単独実行で
    前の節の残りを作る。旧の形は名指しで落ち、新しい形は通る）
- **節の合否を窓の寸法に預けない**（#2752）。検証スクリプトが渡す窓（`ISOLATED_GUI_BOUNDS`）は、
  そのスクリプトを通さずに起こした回（`TAKO_VISUAL_ONLY` を直に付けた単独実行・全節実行）には
  届かない（窓を渡さなければ既定の 960×600）。文字の幅を
  `position_for_index` の差で測る検査は、測る区間が 1 行に収まることを前提として `check` で見る
  （折り返すと 2 行目の x を測って比が崩れる。editor-font の md は既定の窓で 406.99 → 77.06 で
  落ちていた）。前提が崩れたら比の失敗ではなく「前提の欠け」として名指して止める
- **節を足したら `TAKO_VISUAL_ONLY` の腕と全節実行の並びの両方へ載せる**。腕にしか
  無い節は「最終確認」で**一度も走らない**（#948 で `preview_code_visual` /
  `remote_tree_visual` / `screen_lines_visual` の 3 本がこれだった。`remote_tree_visual`
  が全節実行から呼ばれないせいで #1072 は全節実行をすり抜けている）。**grep の件数では
  気づけない**（腕にも呼び出しがあるので 1 件は必ずヒットする）ので、入り口へ
  `inject_section_failure("<節名>")` を置き、`TAKO_948_INJECT=<節名>` を付けた全節実行が
  **その名前で FAILED になること**で「実行経路に載っている」を機械検証する。
  置き場は**自分で場面を作る節をまとめて `flicker` の直前**が安全（前は自分で作るので
  依らず、後ろは自分でも作り直す `flicker` だけなので「後続を汚す」経路が構造的に無い）
- **右クリックメニューを開いてから待つ（言語サーバの節が決まるまで等）節は `vt1899_menu` を通す**（#1899）。
  共有の tako-vd では待つあいだに別の検証窓が前面を取ってメニューが閉じることがあり、素の
  `vt1860_click` → `vt1684_settled` → `vt1684_menu` だと実装の不具合と同じ FAILED になる。`vt1899_menu` は
  待ちの後に閉じていた・押した後に窓のマウス位置がずれていたときだけ開き直して `interfered=` に数え
  （3 回まで。超えたら割り込みとして名指しの FAILED = 実装の FAILED と文が違う）、右クリックの直後に
  開かない・押した位置のままで立たないのは実装の不具合として返す。待ちの無い押下は割り込みの窓が無い
  ので要らない。検出力は `TAKO_VISUAL_1899_INTERFERE=<回数>` の注入で確かめる
- **「同じ絵のはず」を実ピクセルで言うときは、向きの判定を検査対象と別の材料で作らない**
  （#812）。Metal の読み戻しは上下の向きがプラットフォームで変わりうるので既存の器は
  「多い方を採る」で逃げているが、**地の色で決めようとすると dark テーマの
  `surface_2`(32,33,47) と `background`(30,30,46) が 3 しか離れておらずどちらの向きでも
  当たる**（実測で踏んだ）。`pane-border` 節は**枠線が実際に見つかる側**を採り、
  どちらでも見つからなければ「向きが分からない」ではなく**枠線が 1 本も描かれていない**と
  名指して落とす（= 枠線を消す注入がそのまま検出される）。数えるのは**上下の辺だけ**にする
  （左右は縦線なので反転しても大きく重なる。1 ペインで上向き 100% に対し下向きも 41% 当たった）
- **A/B の差分は「消したかった差」と「消えては困る差」を分けて数える**（#812）。
  枠線の二重塗りは**上 2 つの丸め角にしか出ない**（旧挙動でヘッダ外枠が塗り重ねるのが
  そこだけだから）ので、**下 2 つの角に差が出たら新しい側が 2 回塗っている**。
  「角なら差が出てよい」と一括りにすると、**二重塗りへ戻す注入が素通りする**
  （実測で踏んだ。角を上下に分けて初めて落ちるようになった）
- **ピクセルの期待値を device px のリテラルで書かない**。visual-test の閾値は
  **表示スケールから作る**（測った矩形 × `scale` から面積を出して割合で見る）。
  `ul_strip >= 40` は scale=2 の機でしか成立せず、**scale=1 の機では同じ絵なのに
  1/4 の値（32）になって必ず落ちた**（#943 の報告値。閾値だけがスケールに追随して
  いなかった）。併せて**閾値が空振りしない前提**（面積が 0 に潰れていない）も見る
- **到達手段が変わる検査は、前提を診断行に出して「期待値の出どころ」を切り替える**
  （#943 → #1177）。**器の有無で節を飛ばさない**。ホイールの半行スクロール（#159）は
  `session.scroll_pixels` を通る**直接ペイン**では端数が `screen.fract` に載るが、器
  （tmux）つきのペインは `mirror_scroll_pane` → `backend_scroll_px` のミラー経路
  （capture ベース・1 フレームでは立たない）へ入り、端数はミラーの `position`
  （`ceil(pos) - pos`）に載る。前提を見ずに測っていたため `TAKO_PERSIST=1` を付けた
  実行では `fract=0.000 shift=0 zero_cost=0.00`（フレーム完全同一）で必ず落ち、
  **以降の節が 1 つも走らなかった**（#943）。#943 はこれを「器つきなら理由つきで
  飛ばす」で止めたが、**飛ばす必要はなかった**（#1177）: `settle_scroll_mirror` で
  ミラーが立つまで状態で待ち、期待値の出どころだけを**描画側と同じ式**
  （`subline_fract` の「ミラーがあれば `ceil(pos) - pos`、無ければ `screen.fract`」）
  で切り替えると、器つきでも直接ペインと**1 桁も違わない**値になる（実測は下記）。
  実フレームから採る量（`shift` / `first` / `last` / `ink_rows`）は器で分岐しない。
  **診断行（`mirrored=` / `mirror_pos=`）は残す**（「直接ペインのはずが器つきだった」
  = 隔離の取りこぼしに気づける唯一の手がかり）。器つきの skip は既定のレシピ
  （`TAKO_ISOLATED=1` 単独 = persist OFF）では走るぶん気づきにくく、**実ユーザーに
  近い経路（persist ON = 器つき）だけが永久に未検証になる**（#1091 の教訓）。
  回帰は番犬 `器つきだからと視覚検査の節を飛ばしていない` が落とす
  （器の有無で分岐する `if` の直後に skip の目印を出す形を名指しする。
  「未描画だから測れない」型の skip は器に依らないので対象外）

  | | `term-grid scroll`（#1177 の実測） |
  |---|---|
  | 器つき | `mirrored=true mirror_pos=0.500 fract=0.500 shift=17 expected=17` |
  | 直接ペイン | `mirrored=false mirror_pos=- fract=0.500 shift=17 expected=17` |
- **前提は「見て飛ばす」より、作れるなら**製品の経路で**作る**（#1122）。器つきの
  カーソルラウンドは `fill=272 → 0 → 0 → 0` で落ちていたが、原因は tmux クライアントが
  カーソルを描くことではなく**測っているあいだペインがライブ画面を映していなかった**こと。
  前段の scroll ラウンドが残したミラーが立っていると `compose_mirror_lines` は表示行を
  tmux 履歴へ差し替えるので、ライブのカーソルは 1 px も出ない（`grid_geom` が読む
  `session.screen()` はライブなので**位置だけは返り続ける** = 「位置は在るのに塗られて
  いない」に見える）。実ユーザーの打鍵は必ず `cancel_scroll_before_input` を通って
  ライブへ戻るので、**検査も同じ前処理を通してから書く**。これで器つきでも 5 通りが
  直接ペインと同じ数値（`fill=544 / area=532`）で緑になり、skip が要らない
- **測った矩形が 0 でも「描かれていない」と決めない。インクがどこへ乗ったかを格子へ写す**
  （#1122）。`fill` だけを見ていると、たまたま重なった別物（`fill=272` = ミラーの 0.5 行
  ずれで半分だけ見えた行）と、無関係な場所の異物（`stray=816`）を「製品がカーソルを
  描かない」と読み違える。`ink_total`（ペイン全体のその色のピクセル）と
  `ink_best`（最大のセルとその数）を診断行へ出すと、**測ったセルと一致するか**で
  1 行で切り分けられる（直接 `ink_best=Some((32,0))(544)` = 一致 / 器つき
  `ink_best=Some((9,3))(544)` = 不一致 = 別物を見ている）
- **履歴（capture 由来）のスナップショットにカーソルを焼かない**（#1122 の製品側）。
  `scroll_mirror::parse_ansi_lines` は捨てる `Term` へ tmux の capture を流したあと
  `snapshot`（`show_cursor = true`）を撮っていたため、その `Term` のカーソル位置
  （= 最後にパースした行の末尾）へ `bg = theme.cursor` が乗り、**器つきペインで
  スクロールバックすると履歴にカーソルの四角がチャンクごとに残っていた**。
  カーソルはライブ画面の側にあるものなので `show_cursor = false` で撮る。
  回帰は `履歴行にカーソルを焼き込まない`（tako-core の単体テスト）が固定する
- **器つきで落ちる節は「器つき専用の欠陥」ではなく、たいてい往復の遅れ**（#1173）。
  `subline` 節（半行スクロール）は #943 と同じ形で `direct=0` になっていたが、
  **待てば直接ペインと 1 桁も違わない値になる**: ホイールの端数はミラーの
  `position` へ**非同期に**載り（`0.500`）、描画側も `pos.ceil() - pos` を
  そのまま使う（実測 `mirrored=true mirror_pos=0.500 direct=13961 shifted=0` =
  直接ペインの `mirrored=false direct=13961 shifted=0` と同一）。**skip を足す前に
  1 回待ってみる**（#1122 の「作れるなら製品の経路で作る」の続き）
- **固定 ms の窓は器（tmux）つきでは足りない**（#1173）。器つきの操作は
  「外側 PTY → tmux サーバー → 中のシェル → 出力 → PTY 経由で返る」の往復になるので、
  `timer(800ms)` のような固定窓は 1 回前の画面を測る（実測: 入力欄の高さが
  3 回とも `29.0`px = 全部 1 行 / `typed_changed=0`）。**待ち先は「そのあと測る量を
  決めている状態」**にする（入力欄なら `chat_input_mirror(...).total_rows` や
  `has_text`。画面の文字列ではない）
- **paint 中に置かれる値は、汚してから 1 枚描かないと古いまま**（#1173）。
  `chat_input_bounds` / ペイン本体のインク行数は**塗った結果**なので、状態が届いても
  誰も `cx.notify()` しなければ `PaneBody` のキャッシュ（#786）が再利用されて
  前の値が残る。しかも**セッションの `resize` は描画の途中で起きる**
  （`render` がテキスト領域を測ってから `session.resize`）ので、その回のフレームは
  resize **前**の画面を塗って終わる = 「27 行あるのに 20 行しか塗られていない」。
  行数を変える検査は `settle_inked_rows`（状態待ち → notify → 2 枚描く）を通す
- **注入した fixture は `pin_chat_fixture` で守る**（#853 の機構・#1173 で踏んだ・
  **#1397 以降は器の有無を問わず必須**）。会話の定期読み取り（`collect_chat_targets`）は
  「実 claude が動いていないペイン」を正しく «チャットではない» と判定して
  `chat_panes` から落とすので、GUI モードで 2 秒 tick を跨ぐ検査は注入した会話を
  失う。**#1397 までは persist OFF だけが偶然守られていた**（列挙が
  `backend_sessions` 起点で、器の無いペインは 1 件も対象にならなかった）。
  #1397 で列挙を `terminals` 起点へ広げた = **器なしでも読みに来る**ので、
  「persist OFF なら pin 無しで通る」は**もう成り立たない**。
  **器の有無で通ったり落ちたりする検査**はこれを疑う

- **器（tmux）と外のプロセスの往復を固定窓で待たない**（#1180）。相手が別プロセス
  （tmux サーバー / attach クライアント / CLI + IPC / webview の ipc）の往復である
  検査は、混み具合で素直に遅れるので固定 N×M 窓では足りない回が出る（#1175 の検証中に
  項目 68 の attach が 1 回・項目 73 のホイールが 2 回止まり、どれも再実行で通った）。
  `wait_for_backend_state`（状態待ち + `state_wait_budget` の上限・毎周期の駆動）へ寄せる。
  移送したのは 18 か所（#159 のバックエンド 10 / tmux open・ビューペイン 3 /
  worker_status 1 / Web ビュー 3 / 裏タブの幅 1）。
  - **「期限のある状態」と「溜まる状態」を混ぜて測らない**（#1180 の真因）。項目 73 は
    ①ミラーが立つ（capture の往復で**待てば立つ**）②スクロールバーが出ている
    （最後のスクロールから **1.4 秒で消える** = `SCROLLBAR_SHOW_MS + SCROLLBAR_FADE_MS`。
    FR-2.5.13 の意図した挙動）を **1 回のホイールのあと同時に**見ていた。混んだ機で
    ①が 1.4 秒に入らないと②が先に消えるので、**予算をいくら伸ばしても成立しない**
    （実測: `mirrored=true composed_differs=true bar=false`）。直し方は
    **駆動を毎周期に寄せる**（ホイールを打ち続ける = 実ユーザーもミラーが出るまで回す）。
    姉妹項目の 61c は既に `last_activity` を差し替えて期限を決定化していた
    （同じ危険に気づいた痕跡が隣にあった）
  - 診断は毎回 1 行（`TAKO_SELF_TEST_1180` = `item=` / `ok=` / `waited=` / `budget=` /
    `legacy=` / `capped=` / `inject=` + 判定した瞬間の `load=`）。項目ごとの材料
    （`TAKO_SELF_TEST_TMUX_ATTACH` / `_181_VIEW` / `_61F`）は呼び出し側に残す
  - **A/B と注入はタグで項目を絞れる**（`TAKO_1180_LEGACY=<1|all|タグ,…>` /
    `TAKO_1180_INJECT=<late|never>[:タグ,…]`）。`check` は 1 つ目の失敗でプロセスごと
    止まるので、絞れないと手前の項目で止まって観たい項目へ届かない（#1173 と同じ理由）
  - 番犬 `固定窓のあいだに器の往復を待っていない` はアンカーを 2 つ持つ:
    **region**（`has_tmux…` を名乗るブロックの中の固定回数ループ。判定式が何であれ
    名指しできるので「画面が映るのを待つ」形も落ちる）と **needle**（別プロセスが書いた
    ファイルを待つ `read_to_string`）。#1153 / #1165 / #1162 の needle
    （`focused_contains` / `.len() > ` / `read(app)`）は tmux 系の判定式を 1 つも
    含んでおらず、#771 の region は gate が `claude_e2e` 限定だったのですり抜けていた。
    `break` を持たないループ（作成のリトライ・片付けの叩き込み）は対象外。
    Web ビューの 3 か所は `dispatch(\n app,\n web_req("read", …)` の形で行を畳んでも
    `read(app)` にならないので、#1162 の番犬へ `tako_control::dispatch(` を足した

- **器のペインへマウス入力を打つ前のアンカーは器のペイン側の要求**（#1252 / #2196）。
  外側の `mouse_reporting()` は器の conf の `set -g mouse on` で attach の時点で真になり、
  内側アプリが起きた証跡にならない。要求より前に打つと、外側 PTY 経由のホイールは器が食って
  copy-mode へ入り（#1252）、`send-keys -H` の直接注入は内側の `stty raw -echo` より先に
  cooked の tty へ届いて **tty の echo（ECHOCTL の `^[`）と内側アプリの echo で 2 回見える**
  （#2196。CI の macOS で上方向の SGR が 3 → 6 個）。待つのは `#{mouse_sgr_flag}`
  （`wait_pane_mouse_ready` / `scroll_mirror::history_state`）。届いた列は**個数まで**比べる
  （`contains` は 2 回届いても通る）。番犬 `mouse_report_wait_watchdog` が両方の現場を名指しで落とす
  - **内側の出力もアンカーにならず、一度立った要求も消えうる**（#2406）。内側がネスト tmux だと、
    起動中に端末の応答（DA / XTVERSION）を受けるたびに `tty_invalidate` で要求を外し、次の周回で
    付け直す。外しと付け直しは別の書き込みになりうる（既存セッションへの attach で、外し + 描画の
    書き込みの 40 µs 後に付け直し）ので、応答が描画より後に着くと「`LINE-99` が見えるのに
    器のペインは `mouse_any_flag=0`」の窓が開く。器のペインはネスト tmux の alt screen なので、
    既定の `WheelUpPane`（`#{alternate_on}` が真）はホイールを copy-mode ではなく `send-keys -M`
    へ回し、要求の無いペインへのマウスイベントとして**捨てる**（#1252 の copy-mode 入りとは別の形）。
    ホイールは**毎周期 器のペインを `probe_pane_mouse` で見てから打ち、遡るまで打ち直す**
    （A/B `TAKO_2406_LEGACY=1`・注入 `TAKO_2406_INJECT=gap|never`・診断 `TAKO_2406_WAIT`）

- **「窓が尽きた」は症状で、原因ではない**（#1265）。固定窓のテストが落ちたとき、
  出力から読めるのは「時間内に来なかった」だけで、**窓が短いのか / 相手が動いて
  いないのか**は区別できない。ここを取り違えると窓を伸ばす直しに走って再発する。
  - **フレークを測り直す前に機の資源を採る**（`ls /dev/ttys* | wc -l` と
    `sysctl kern.tty.ptmx_max` / 機上の tmux 本数 / load）。#1265 の元データは
    PTY 404 / 上限 511・tmux 135 本で採られており、tmux **サーバー**が
    `spawn_pane → forkpty → openpty` で止まっていた（`sample` で採取）=
    **テストでも製品でもなく機の資源枯渇**だった。**人工負荷は CPU だけ**にし、
    tmux / PTY を増やす形の負荷は使わない（測っているものが変わる）
  - 測り直しは**修正前のバイナリのまま**回して数字を出す。#1265 は CPU 負荷
    （load 11〜46）で **0 / 150 FAILED**・OSC 7 の到達は 744〜1,171 ms
    （p50 858 ms・90 サンプル）で 10 秒窓に 8 倍以上の余裕があり、見立て
    （窓不足）はここで否定された
  - **それでも状態待ちへ寄せる**。予算を伸ばしても資源枯渇は救えないが、
    次に落ちたときに**原因が診断から分かる**ようになる。OSC 7 の 3 本
    （`wait_osc7_cwd` / `probe_osc7`）は器のペインの `#{pane_dead}` /
    `#{pane_current_command}` / `#{pane_current_path}` と `ZDOTDIR` /
    `.zshenv` のバイト数を出すので、**`pane_current_path` が目的地 =
    `cd` は実行済み = パススルー側の不着**、**`capture 失敗` / command が
    `zsh` でない = 器がまだ立っていない**、**`.zshenv` が読めない = 統合が
    置けていない**、と 1 行で割れる
  - **混み具合そのものは再現できないので「遅れ」を注入する**。#1265 の
    `TAKO_1265_INJECT=late` は `SHELL` を「12 秒寝てから zsh を exec する包み」に
    差し替える（資源枯渇で器の起動が伸びた状態と同じ形）。旧アーム
    （`TAKO_1265_LEGACY=1` = 固定 10 秒窓）は Issue と**同じ画面**
    （`"cd /private/tmp\n\n\n…"`）で確定 FAILED になる。検出力の確認は
    `nointegration`（統合の置き場を空へ = **両アームとも FAILED が正しい**）
  - **器の `default-shell` はサーバー起動時の環境から決まる**。テストが自分で
    先行サーバーを立てる形（#1105 の `器のサーバーが別インスタンス…`）は、
    その `Command` にも `SHELL` を渡さないと**そのテストにだけ注入も指定も効かない**
    （実測: 3 本のうち 1 本だけ `late` で落ちなかった）
  - **診断の見出しは Issue 番号で名乗る**（`TAKO_1265_WAIT`）。共通ドライバ
    `wait_for_state` の既定は #1252 のままで、呼び出し側が `tagged()` で
    名乗り直す（CI ログを Issue 番号で grep できる）
  - 番犬 `osc7e2eは状態待ちで待っている` が固定回数の窓（`for _ in 0..N`）と
    自前の `sleep` の復活を名指しで落とす。**回数を違反にできるのはこの 3 本に
    「数える主題」が無いから**で、#1252 の洪水テスト（`for _ in 0..700` で
    ホイールを連打するのが主題）と同じ条件にはできない

- **待ちが尽きたら「素通り」しない**（#1308）。固定窓で待って**尽きても結果を検査せず
  次の手順へ進む**形は、原因を**別の場所へ移して**しまう。
  `dispatch::tests::respondは保持しているペインへin_process経路で届く` は
  ①「素のシェルのプロンプト」を固定 10 秒で待ち ②尽きても検査せず打ち込み
  ③「ダイアログの描画」を固定 20 秒で待ち ④尽きても検査せず `dispatch` していた。
  混んだ機（全件走 18 スレッド + 外の `cargo build`・load 60〜76 = 1 CPU あたり 3.9）では
  素のシェルの起動が 10 秒を超え、起動前の PTY へ打ち込んだ行は**エコーされるだけで
  実行されない**。結果、最後の `dispatch` が**「器越しへ倒れている（#1200）」という
  無関係な原因**を名指しして落ちていた（実測 2026-09-11:
  `prompt_ok=false prompt_waited=10.03s dialog_seen=false dialog_waited=20.04s load=3.89`・
  画面は打った行のエコーだけ。全件走 19 回に 1 回 / Issue の棚卸しでは 3/30）。
  - 待ちは**上限に達したらそこで落とす**ドライバ（`i1308_wait_for_state`）へ寄せる。
    呼び出し側が結果を検査し忘れる余地を**構造的に無くす**のが肝で、「戻り値を見る」
    約束にすると次の 1 本でまた漏れる
  - **前提（相手が起きている）と本題（fixture が描かれた）は別々に待つ**。1 つの窓に
    まとめると「準備ができていない」と「本題が壊れた」が同じ失敗に見える
  - **届かないあいだは上限つきで送り直す**（#1165 と同じ形）。「プロンプトが出た」は
    zle が上がった証拠としては弱く、起動途中の PTY は打鍵を落とす（#640）。
    送り直しの間隔は**予算に比例**させる = 混み具合が変わっても送る回数は変わらない
  - 資源枯渇との切り分けは #1265 と同じく**先に機の資源を採る**（実測: `/dev/ttys*`
    106 本 / `kern.tty.ptmx_max` 511 = 枯渇していない。`TerminalSession::spawn` は
    成功していてエコーも返っていた = **シェルの起動が遅いだけ**）
  - 注入 `TAKO_1308_INJECT=late` はシェルの起動を 15 秒遅らせ、その間の打鍵を
    `cat </dev/tty` に食わせる。**`</dev/tty` を省くと再現しない**（非対話シェルの `&` は
    バックグラウンドジョブの stdin を `/dev/null` へ向けるので、打鍵が tty のキューに
    残り、遅れて起きたシェルが後から実行して旧アームまで通ってしまう = 実測）。
    素の上限（30 秒）は旧の固定窓（10 秒 / 20 秒）より広く採る（#771 と同じ理由）
  - 番犬 `issue1308_pty_wait_watchdog` が、実 PTY を張るテスト
    （`TerminalSession::spawn(` を持つ関数）の自前の固定窓を `file:line` で落とす
  - **fixture は開発者のログインシェルを経由させない**（10/25 の再発）。状態待ちに寄せた後も、
    手元の高負荷（load 11〜18 / 18 コア）で予算 約 47 秒を使い切って落ちた（全体 51.6 秒・
    通常は 4〜5 秒 = **1 秒の処理が 47 倍**。同じ機の自然な負荷 load 7〜42 の 8 回は
    プロンプト 0.6〜1.0 秒 = 予算に 50 倍の余裕。load だけでは説明がつかず、予算の伸ばし方を
    変えても届かない）。`$SHELL -l` は rc を全部読み外部コマンドを幾つも起こす（実測: 対話
    ログイン zsh 0.6 秒 / 素の `/bin/sh -c` 5 ms 未満）うえ、「プロンプト → 打鍵の受け付け →
    描画」の 3 段を経る。CI のシェルは素なので緑のまま手元でしか落ちない。主題に要るのは
    画面の絵だけなので、POSIX は描画のコマンドを `/bin/sh -c` で直接起こし
    （`i1308_direct_options`）、待つ状態を「描かれた」の 1 つにした（PowerShell は打ち込む
    経路のまま）。A/B は `TAKO_1308_TYPED=1`（10/25 までの打ち込む経路）。注入
    `TAKO_1308_INJECT=stuck`（ログインシェルが上がらない）/ `deaf`（プロンプトは出るが
    打鍵が実行されない）は打ち込む経路だけを落とし、`blank`（直接経路で描かない）は
    上限で**落ちる**ことを見る。番犬 `issue1308の現場はposixでログインシェルを経由しない`
  - **待たないテストでもログインシェルを fixture にしない**（#2415）。dispatch.rs の残り 3 本
    （`read_pane` の送達の顛末・`list` の `can_ssh`・`open_remote` の target=pane）は
    `SpawnOptions::default()` を起こしてすぐ判定するので、#1308 の注入 `stuck` / `deaf` では
    落ちない（実測）。ところが `open_remote` は判定の前に `ssh` の場所をログインシェルへ尋ねる
    （`remote_fs::ssh_bin` → `exe::find`。上限 5 秒）ので、その間に fixture の rc が進み、
    alt screen へ入る rc（自動 tmux など）だと `alt_screen` で断られて落ちる（偽の rc で 20/20）。
    `$SHELL` を起こせない環境では 3 本とも張れずに落ちる。判定に要るのは「セッションがある」
    だけなので、POSIX は `/bin/sh -c "exec sleep 600"` を直接起こす `i2415_session_options` を
    通す（Windows は既定のまま）。A/B は `TAKO_2415_LEGACY=1`。番犬
    `実ptyを張るテストはposixで素のログインシェルを起こさない` が、実 PTY を張るテストの素の
    `SpawnOptions::default()` を `file:line` で落とす（ログインシェルそのものが主題なら、同じ行か
    直前の行に `tako:login-shell-ok <理由>`）
  - **失敗文の値は見出しの 1 行に全部載せる**（10/25 の再発）。値を 2 行目に置いていたので、
    `grep` で `panicked at` の行だけを残した報告から waited / budget / load が消え、見立てが
    割れた。今は `TAKO_1308_WAIT:` の行に waited / budget / base / 混み具合（始まり→終わり）/
    load 3 値 / メモリ圧 / swap / 送った数 / 画面の変化の数 / 最後に画面が動いた時刻を載せ、
    続けて年表（画面の変化と送った時刻）と画面を出す。「遅かった（画面は進んでいた）」と
    「止まっていた（画面が動かなかった）」が失敗文だけで分かれる
  - **ログインシェルそのものが主題でも、待ちは尽きたら落とす**（#2479）。
    `test_write_isolation` の子の probe `shell_probe`（対話ログインシェルの履歴 = #1253 を見る）は
    ログインシェルが要るので素の既定を `tako:login-shell-ok` で残すが、待ちは固定 20 秒の窓で、
    尽きても検査せずに打ち、実行を見届けられなくても警告だけで返していた = 履歴の番犬が何も
    見ないまま緑。手元では**注入なしでも毎回**この形だった（子のシェルの cwd = 空の HOME が
    `/private/var/…` へ解決されて `~` に縮まず、長い一時 dir 名がプロンプトに載って打った行が
    80 桁で折り返し、「目印を含む行が 2 本」の判定が成り立たない。ユーザー名・ホスト名の長さ次第）。
    今は尽きたら panic するドライバ `wait_for_shell` を前提（プロンプト）と本題（打った行の実行）の
    2 回通し、実行は**出力にだけ現れる目印**（打つ行は目印を `""` で割る）で判定する。注入は外から
    `SHELL` を偽のシェル（上がらない / プロンプトだけ出して打った行を実行しない）へ差し替える。
    番犬 `issue2479_シェルprobeは尽きたら落ちる状態待ちを通す`（`issue1308_pty_wait_watchdog`。
    固定窓と素の既定の検査も test_write_isolation.rs へ広げた）
  - **製品が子をログインシェル越しに起こす経路も、e2e では rc を経由させない**（#2509）。
    取ってきた言語サーバは本番では `$SHELL -l -c 'exec …'` で起きる（`fetch::plan_for`）。
    `issue1944_lsp_fetch` の取ってきた 4 件は全体実行でだけ `starting`・`crashes: 0` のまま落ちた。
    開発者の rc の `pyenv rehash`（`pyenv init --path` が出す）はロックを最大 60 秒待ち、
    **サーバの stdout を受け継ぐ**ので、initialize の時間切れで殺してもシェルだけが消え、残った子が
    stdout を握って EOF が来ない = 落ちたと数えず起こし直しもしない（システムログでは偽サーバの
    exec が 60 秒のあいだ 1 度も無く、単独実行の 8 回は 1〜3 秒で exec）。e2e は同じシェル片を
    rc を読まない `/bin/sh -c` で起こす口 `FetchConfig::plain_shell`（既定 `None` = 本番のまま）を
    通し、initialize の上限は本番の既定（`DEFAULT_REQUEST_TIMEOUT`）に揃える。A/B は
    `TAKO_2509_LEGACY=1`、注入は外から `SHELL` を「rc が stdout を握った子で止まる」偽のシェルへ。
    番犬は `issue1944_lsp_fetch_watchdog`（e2e の `manager()` と本番の `from_env` / `plan_for`）。
    取得つきの manager を作る e2e は**ファイルごとに 1 つの helper で作り、そこで口と上限を渡す**
    （#1944 `manager()` / #1977 `managed_manager()` / #1956 `fetch_manager()`。#2514）。番犬は
    helper の外の `LspManager::with_fetch(` も名指すので、取得つきの e2e を足すときは helper を通すか
    `FETCH_MANAGER_HELPERS` へ足す
  - **本番の解決（`default_launch`）を子プロセスで走らせる e2e も同じ**（#2551）。差し替えの env
    （`TAKO_LSP_BIN_<ID>`）で偽サーバを指しても本番の解決は `$SHELL -l -c 'exec …'` を通るので、
    `issue2035_lsp_init_options` の子（`LspManager::from_env`）は開発者の rc を読み、全体実行でだけ
    「1 回目の initialize が 15s 以内に起きなかった」で落ちた（rehash のロック待ちの注入で再現。
    15 秒の上限は状態待ちの上限で、真因ではない）。子へ `SHELL=/bin/sh` と一時の HOME を渡す
    （`sh -l` は `~/.profile` を読む。主題がシェルなら偽のシェル）。番犬
    `issue2551_lsp_child_shell_watchdog` が、`--exact` で起こす子のテスト関数が本番の解決を呼ぶ
    （同じファイルの関数 1 段の間接も含む）のに `SHELL` / HOME を渡さない親を `file:line` で名指す
- **background の重い処理の戻りを回数の窓で待たない**（#1890）。visual-test 節
  `large-file-decor` / `large-file-edit`（#1660）は、読み取り表示の塗りと編集開始の全文の塗り
  （どちらも background の syntect）を `for _ in 0..3000 { 10ms 待って描く }` / `0..6000` で
  待っていた。窓の長さは release の塗り（10 MB で 7.8 秒）だけを見て決めていたが、
  **debug（visual-test 入り）では 1 回の塗りが 427.6 秒**かかる（未最適化の正規表現。#1901 で塗りの
  依存を debug でも最適化した後は 18.8〜44.8 秒 = 状態待ちは引き続き要る。旧の窓は
  同じ周期で約 118 秒）ので、`large-file-decor` は節が入った `deecfc9` の時点から debug の
  単独実行では一度も通っていなかった（#1873 の worker が load 約 5 のときに踏んで負荷を疑ったが、
  load は無関係で release は同じ時間帯に緑）
  - **相手が「まだ走っている」ことを製品の状態で言えるようにして、その間だけ待つ**
    （`TakoApp::view_highlights_running` / `EditState::highlight_pending`）。上限は止まったときの
    保険で `state_wait_budget`（素の上限は debug 1200 秒 / release 300 秒）。**素の上限は旧の窓
    より十分広く採る**（#771 / #1308 と同じ理由）。遅れの注入で A/B を取るときは
    「旧の窓 < 注入の遅れ < 新の上限」に収める（初版は release の上限 90 秒 × 1.4 = 126 秒が
    注入 150 秒より短く、「まだ走っている」まま上限で諦めた = 実測で踏んだ）
  - **戻ったのに揃っていないならその場で偽**（`HighlightWait::Settled`）= 待ちを長くしても
    検出力は落ちない（注入 `TAKO_1890_INJECT=drop` で上限まで待たずに落ちることを実測）
  - **節を足したら debug でも 1 回通す**。スクリプトが release で回す節でも、単独実行
    （`TAKO_VISUAL_ONLY=<節>`。`isolated-gui.sh` の既定は debug）で回す worker が居る
  - 1 実装は `wait_for_background_highlight`（A/B は `TAKO_1890_LEGACY=view|seed|1`・遅れの
    注入は製品側の `TAKO_1890_INJECT=slow:<ミリ秒>`）。番犬 `issue1890_highlight_wait_watchdog` が
    節の手書きの窓を `file:line` で落とす。実経路の A/B は `bash scripts/test-highlight-wait-1890.sh`
- **偽の言語サーバの e2e は「相手が何を知っているか」を状態で揃えてから送る**（#1922）。
  `tako-lsp-fake` を起こす e2e（`crates/tako-control/tests/issue*_lsp*.rs`）が Windows の CI で
  だけ間欠的に落ちていた。真因は 3 つとも「テストが前提にした順序を実時間の速さに任せた」:
  - **読み込み中と知る前に送った**（#1869 / #1893 の「読み込みの後半」）。偽サーバは `initialized`
    を受けて `quiescent: false` を送るが、manager は起動待ちを 20ms おき（`READY_POLL`）に見るので、
    知らせの処理が 1 周期遅れると知る前に要求を送り、待たされても `waited_for_loading` が `None` に
    なる。知らせを遅らせる注入で 10ms までは 10 回中 0 回・15ms は 4 回・20ms 以上は 10 回とも
    CI と同じ行で落ちた
  - **読み込みが要求より先に終わった**（読み込みの長さを `--loading-ms 1500` の実時間で決めていた。
    1ms に縮める注入で前半の検査まで落ちる = CI で落ちた後半だけとは形が違う）
  - **上限つきの要求をサーバの起動ごと測った**（#1680 の上限 1 秒の未応答が `starting: true`。
    起動を 1.2 秒遅らせる注入で再現、2.2 秒で上限 2 秒の同型 3 本も落ちる）

  直し方は 1 実装（`tests/common/lsp_fake_e2e.rs`）へ寄せた。読み込みの終わりは**テストが決める**
  （`LoadingGate` = 偽サーバの `--loading-until`。要求が偽サーバのログへ届いたのを
  `wait_received` で確かめてから `finish`）。読み込み中のサーバへ送る要求は、manager が**読み込み中と
  知った**のを待ってから送る（`wait_loading_known`。偽サーバは知らせ → didOpen の診断の順に送り、
  reader は届いた順に 1 本のスレッドで処理するので「診断が数に載った」が処理済みの印）。上限つきの
  要求で起動の後の経路（`starting: false` / `Loading`）を見るなら**起動済みを待ってから**測る
  （`wait_running`）。偽サーバは知らせを `READY_POLL` より長く遅らせて送る
  （`status_delay_args`）ので、待ちを抜けば**どの機でも必ず**落ちる（Windows でだけ赤、にならない）。
  順序の注入は偽サーバの `TAKO_LSP_FAKE_START_DELAY_MS` / `TAKO_LSP_FAKE_STATUS_DELAY_MS`。
  番犬 `issue1922_lsp_loading_wait_watchdog` が `--loading-ms` の直書き・合図を通らない `loading`・
  前提の待ちを通らない要求を `file:line` で落とす

  **答えの順序（#1930）**も同じ型だった。①答えの遅れ（偽サーバの `delay_ms`）の実時間の間に次の操作
  （取り消し・打ち足し・重なった問い合わせ）が間に合う前提 → 偽サーバは `delay_ms` を読まない。規則の
  `hold_until`（`AnswerGate`。配列なら k 本目の要求が k 番目を待つ）で、次の操作が済んでから返させる
  ②「送った」直後に偽サーバのログを数えた（`issue1684_lsp_menu.rs:262`。ログ書き込みを 20ms 遅らせる
  注入で 10 回中 9 回）→ ログの数は `stop_and_settle`（shutdown が届くまで待つ = それより前の送信は
  すべてログにある）の後に数え、その e2e は `log_delay_args` を常に渡す ③読み込み中に返った空を
  manager が見る前に読み込みが済む（`issue1869_lsp_followup.rs:197`）は**製品側の判定**が真因で、
  `EmptyAnswer` が 1 回だけ問い直す（偽サーバの `--settle-on-empty before` が順序を決定的に起こす）。
  visual-test・スクリプトも `TAKO_LSP_FAKE_LOADING_MS=0` + `TAKO_LSP_FAKE_LOADING_UNTIL` で読み込みを
  終わらせ、終わらない読み込みは合図を作らない（`600000` の実時間で演じない）。前提の「読み込み中」は
  `state=running && loading`（`server_loading` は起動中も真）。順序の注入は偽サーバの
  `TAKO_LSP_FAKE_EMPTY_DELAY_MS` / `TAKO_LSP_FAKE_SETTLE_ON_EMPTY` / `TAKO_LSP_FAKE_LOG_DELAY_MS`。
  番犬は同じ `issue1922_lsp_loading_wait_watchdog`

  **相手の返事の取り込み（#2312）**も同じ型。偽サーバのログに didOpen が載った = tako が**送った**で
  あって、didOpen への診断が tako に**届いた**ではない。tako の受信数（`received_messages`）を基準に
  取るなら、診断が数に載った（`diagnostics_count`）のを待ってから取る（`issue1678_lsp_e2e.rs` の
  アイドルの検査が CI で 1 → 2。偽サーバの `--publish-delay-ms 50` で 10 回とも同じ行で落ちる。
  その e2e は常に渡す）
- **隔離 GUI の性能は App Nap を分けて読む**（#1916）。隔離 GUI は前面に出ないので、起動から
  約 30 秒で App Nap に間引かれ（`ps -o pri=` が 46 → 4）、CPU を使う処理は E コアへ寄せられて
  2.2〜2.8 倍遅くなる。「回を追うごとに遅くなる」はまずこれを疑う
  - 比べるときは**同じ入力**で、所要に `proc_pid_rusage` の **P コアの時間の比率と命令数**を添える
    （命令数が同じなら中身ではなく走る場所の差）。#1916 は入力の違い（3.6 倍）と App Nap
    （2.2〜2.8 倍）が重なって「4〜8 倍」に見えていた
  - 利用者が待っている重い background 処理は `platform::user_work::UserWork` を握って回す
    （構文の塗りは `begin`、プレビューの読み込み = PDF のラスタライズ・Markdown は `begin_load`。
    実経路の A/B は `bash scripts/test-highlight-app-nap-1916.sh` / `test-preview-load-app-nap-1926.sh`）。
    **アプリの寿命の間は握らない**（#1926。誰も待っていない裏の処理まで P コアへ載り電力が 2〜5 倍。
    `forget` / static / フィールドに持つ形は番犬 `issue1926_app_nap_watchdog` が落とす）
  - **スリープ防止（#173）のアサーションを握っている間は間引かれない**（#1926 で実測。隔離 GUI でも
    `tako sleep-guard set --mode on` で優先度 28 のまま）。性能を比べる腕ではスリープ防止の状態を揃える

### 非同期の GUI 操作の結果は状態で待ってから確かめる（Issue #2684）

本体が `dispatch_off_ui` を通る GUI のメソッド（kill の確認・履歴の開閉・タスクの完了 等）は、結果が
background を一往復した後の着地で決まる。**呼んだのと同じ `window.update` の中では結果を確かめない**。
#2657 が `pane_kill_confirmed` をこの形へ寄せた後も、項目 56 は同じ update の中で「一時ペインが消えた」を
見ていたので必ず落ち、セルフテストが成功の出口へ届かなくなっていた（#2684。製品の結果は変わっていない =
着地は 12〜24ms 後）。

- update では同期で決まる部分（確認の畳み = `take` 等）だけを判定し、結果は `wait_for_app_state`
  （上限は `state_wait_budget`）で待ってから `check` する。検出力は「待つ相手が来ない」注入で示す
  （項目 56 は `TAKO_2684_INJECT=noclose` = 確認を畳むだけで close を撃たない → 上限まで待って FAILED）
- 番犬 `selftest_offui_wait_watchdog` が、本体に `self.dispatch_off_ui(` を持つ fn の名前を tako-app の src
  から自動で集め、セルフテストでそれを呼んだ行から次の `check(` までに状態待ち（名前が `wait_` で始まる
  呼び出しか `settle` / `settle_…`。固定待ちの `wait(` は数えない）が無ければ file:line で名指す。同期で
  決まるものしか見ない呼び出しだけ、その行か直前のコメント行に `// tako:offui-sync-ok <理由>` を書く
- **製品の側を非同期へ寄せる PR は、セルフテストの呼び手も直す**（セルフテストは CI で走らない。番犬は
  `dispatch_off_ui` へ寄せた時点で呼び手を名指すが、`prepare_offload` の側で同期の腕が非同期へ変わる形は
  呼び手の字面が変わらないので拾えない）

### 節が作る一時ファイルは `remove_on_fail` で登録する（Issue #2051）

`fail()` は即 `exit(1)` するので、節の末尾の `remove_dir_all` は**落ちた経路では走らない**
（#2046 では偽の鍵を受けたファイルが `$TMPDIR` に残りえた）。

- 一時ファイル / dir のパスを決めたら、作る前でよいので `remove_on_fail(&path)` を 1 行置く。
  `fail()` が exit の前に登録簿を消す（FR-4.8.23）。正常経路の後片付けは今までどおり節の末尾に書く
- 登録できるのは `std::env::temp_dir()` / `TAKO_DATA_DIR` より**下**だけ（置き場そのもの・`..`・
  外は `fail()` で止まる）。登録は外さない仕組みなので、guard を `let _ =` で落とす事故は起きない
- 消えたかは `TAKO_APP_SELF_TEST_CLEANUP: registered=N removed=M left=K` の行で読む。
  A/B は `TAKO_2051_LEGACY=1`、実経路は `bash scripts/test-visual-fail-cleanup-2051.sh`
- **名前に pid を入れる**（#2704）: `std::env::temp_dir().join(format!("tako-…-{}", std::process::id()))`。
  固定名（修正前の `tako-osc-e2e`・`tako-st915-a`）は同じ `$TMPDIR` で並列に走る別のセルフテストと取り合い、
  終了の後片付けが持ち主を確かめて消せない。番犬 `issue2704_selftest_fixed_tmp_watchdog` がセルフテストの
  コードの固定名の `temp_dir().join(` を file:line で名指す（意図した固定名 = A/B の枝は、その行か直前 2 行に
  `// tako:fixed-tmp-ok <理由>`）
- `remove_on_fail` の登録は終了の後片付け `cleanup_process_scoped` にも載る（`tako_core::scoped_dirs::claim`。
  名前に自分の pid が入る物だけ。#2704・FR-4.8.29）= FAILED だけでなく成功・SIGTERM・visual-test の出口でも、
  節の末尾まで届かなかった物（後の項目へ持ち越す dir・SIGTERM で途中で終わった節の物）が残らない。
  A/B は `TAKO_2704_LEGACY=1`、実経路は `bash scripts/test-selftest-fixed-tmp-2704.sh`

### プロセスの後片付けは成功の出口と失敗の出口で 1 実装（Issue #2388）

節の一時ファイル（上）とは別に、**プロセスが終わるときに片付ける物**（自分の pid から作った
使い捨ての器のサーバー `tako-iso-<pid>` / `tako-st-<pid>` とソケットファイル・検証用の設定置き場
`tako-agent-config-<pid>`）は `cleanup_process_scoped` の 1 実装が持ち、成功の出口（`on_app_quit`）と
失敗の出口（`self_test::fail`）の両方が呼ぶ（FR-4.8.26）。

- 終了時に片付ける物を足すときは `cleanup_process_scoped` へ足す（`on_app_quit` へ直に書くと
  FAILED の経路で残る = #2388 の形）。セルフテストの失敗は `fail()` を通し、`TAKO_APP_SELF_TEST_FAILED`
  を `fail` の外で出して exit しない。後片付けの要らない出口（窓を開く前に終わる等）だけ、その行か
  直前 6 行に `// tako:exit-cleanup-ok <理由>` を書く（番犬 `selftest_exit_cleanup_watchdog`）
- `fail()` は FAILED の行の**後**に上限 5 秒で片付けるので、片付けが固まっても落ちた理由と終了コード 1 は
  変わらない。片付けた物は `TAKO_APP_SELF_TEST_EXIT_CLEANUP: backend=… agent_home=… ipc_socket=… scoped=… items=… left=…` の行で読む。
  A/B は `TAKO_2388_LEGACY=1`、実経路は `bash scripts/test-selftest-failed-cleanup-2388.sh`
- visual-test の出口（成功の `TAKO_VISUAL_TEST_OK` と知らない節の名前の `exit(1)`）も `exit` で終わるので、
  `self_test::visual_exit` を通す（#2491・FR-4.8.27）。節の腕で成功の行を出して直に exit しない
  （`run_visual` の中の直の exit と `visual_exit` の外の成功の行は番犬が名指しする）。成功の行は片付けの
  **後**に出る。A/B は `TAKO_2491_LEGACY=1`、実経路は `bash scripts/test-visual-exit-cleanup-2491.sh`
- 検証起動の GUI が env へ自分で決めた置き場（`tako-iso-…-<pid>` / `tako-st-…-<pid>`）は `set_var` で直に当てず
  `tako_core::scoped_dirs::adopt` で当てる（無いときだけ当てて覚える = 片付けが覚えた物だけを付属ファイルごと消す。#2686・
  FR-4.8.28）。**明示 = 残す・暗黙 = 片付ける**: 利用者が渡した置き場は当ても覚えもしない・`cleanup_process_scoped` の中で
  data dir やペインログの置き場を直に消さない。消した後の書き込みで置き場を生き返らせないよう、親 dir を作る書き手は
  `scoped_dirs::is_retired` を見て捨てる（いまは診断ログの `append_log` とセッションカタログの `flush_last_seen`）。
  本番の GUI では覚えも消しもしない（門は `paths::is_verification_process()`）。A/B は `TAKO_2686_LEGACY=1`、番犬は
  `issue2686_scoped_dirs_watchdog`、実経路は `bash scripts/test-isolated-scoped-dirs-2686.sh`

## TUI の画面マーカーは「幅で切られる」前提で選ぶ（Issue #1015）

エージェント CLI は**フッター行を自分でペイン幅に合わせて `…` で切る**。だから
「行のどこかに `esc to interrupt` がある」を根拠にしたマーカーは、**狭いペインでだけ**
外れる。実採取（codex-cli 0.153.0・同じ状態を 2 つの幅で採取）:

```text
100 桁: • Waiting for background terminal (1m 08s • esc to interrupt) · 1 background terminal…
 44 桁: • Waiting for background terminal (1m 04s •…
```

44 桁側は `esc to interrupt` も `… (`（スピナー判定の目印）も残らないので busy を引けず、
末尾の入力欄 `›` を拾って **idle** になる。#1015 はこれで `WORKER_IDLE` +
`prompt_undelivered`（自動再送 = 二重指示事故）を誤発火していた。#1132 のとおり
worker ペインは 21〜25 桁まで狭まりうるので、幅の仮定は必ず外れる。

- **見るのは行頭側に来る不変部分**にする。上の例なら「`•` で始まり、`(` の直後が
  経過時間」= 語句が伸びても切られても残る位置
- **語（wording）で判定しない**。同じ語の**過去形**が履歴として残り続けることがある:
  `• Waited for background terminal · <cmd>` は完了済みツールの記録で、実測では
  同一スクロールバックに **5 回**残り、ターン完了後の画面にも
  `─ Worked for 5m 08s ─` として出る。ここを busy にすると worker が
  **永遠に完了しなくなる**（#571 / #120 の「永久 busy」= 不検知より実害が大きい）
- **採らなかった案は機械で否定しておく**。単体テスト
  `i1015_注入_文言で判定する実装は履歴行に誤爆する` は「語で判定する実装」を
  テスト内に置いて、それが履歴画面に当たることを assert する（Issue 本文の提案どおりに
  直すと壊れることの証拠）。番犬 `codex_wait_detection_watchdog` が
  `"Waited for"` / `"Worked for"` / `"Waiting for"` の照合文字列の再登場を落とす
- **画面で裏取りできないものは画面以外で守る**。さらに狭いペインでは経過時間まで
  切られる（`• Waiting for background terminal…`）ので画面判定には穴が残る。
  未達の断定は「一次シグナル（codex なら rollout の `task_started`）を**実際に読めた**
  ときだけ」にして、読めていないときは `prompt_delivery_unverified` へ降格する

### tako 自身が出すマーカーも幅で割れる（Issue #651）

上は「相手の TUI が自分で切る」話だが、**tako が出したマーカーも端末が割る**。
実行ペインの終了コード `__TAKO_EXIT=<code>` は最短 13 文字あるので、幅がそれより狭いペインでは
物理行が割れ、行 1 本の中を探す判定は必ず外れる（実測: 幅 10 桁で `__TAKO_EXI` / `T=0`
に割れ、`tako run-interactive --wait` が 40 秒返らない = ポーリングに上限が無い）。

- **折り返しの連結は「右端まで埋まった行だけ次と繋ぐ」**（#1283 / #1182 と同じ物差し）。
  埋まっているかは**列**で測る（`TerminalSession::visible_lines_filled` = alacritty の
  `line_length()`。`WRAPLINE` が立っていれば全幅・立っていなければ占有列数なので、
  折り返しが器の中で起きる tmux / psmux のペインでも同じ判定で見られる）。
  **文字数で測ってはいけない**（全角が 1 つあるだけで「埋まっていない」と読む）
- **またげるのは「埋まった行の行末 → 次の非空行の行頭」だけ**。空行を飛ばさない
  （折り返しの続きが空行になることは定義上ない = 飛ばすと無関係な行を繋ぐ）
- **数字のあとは行の残りが空白であることを要求する**。ちょうど埋まったマーカー行の次に
  別の出力が来る形（`__TAKO_EXIT=0` / `5 files changed`）は、繋いだ側が数として
  成立しないので**繋がない解釈**へ落ちる
- 読む側は `dispatch::find_exit_marker` の 1 実装だけにする（#875 で組み立て側と
  読む側を 1 個の定数へ寄せたのと同じ理由）。番犬
  `crates/tako-control/tests/issue651_exit_marker_wrap_watchdog.rs` が
  製品コードへ生えた終了マーカーの literal と、文字数で測る物差しを file:line で落とす

## 宛先が解けないものは既定へ落とさない（Issue #1466）

「呼び出し元が誰か」から宛先を決める機構（ユーザータスクの返答配送・引き継ぎの後任・
通知の戻り先）で、解けなかったときに**既定のプロファイルへ落とす**と、
**たまたまその既定で動いている無関係な相手**へ黙って届く。届いた側には文脈が無く、
待っている側には何も来ず、どちらにも「別の宛先へ行った」と分かる手がかりが無い
（実発 = #1466: tako の worker が起票したユーザータスクの返答が、別プロジェクトの
master の入力欄へ入った。この機械には profile=default の master ペインが 7 枚あった）。

- **解決順は「確かな順」に並べ、当たらなければ `None` を返す**。#1466 の順は
  ①呼び出し元が名乗った master ②起票したペインの role ラベル ③**spawn 元**
  （`spawned_by` の枝）④その project を管轄するプロファイル。
  ③ が本命で、**spawn の瞬間に tako 自身が張った枝**なので「誰の下で動いているか」の一次情報
- **曖昧な候補からは選ばない**。④ は管轄が 1 本のときだけ引く（複数なら `None`）。
  「候補のどれか 1 つ」を選ぶのは既定へ落とすのと同じ事故になる
- **解けなかったことは失敗として残す**（`failed` + 宛先不明の理由 + persist.log）。
  「届かなかった」は読めば分かるが、「別人へ届いた」は誰にも分からない
- 判断は**純粋関数 1 本**（`user_tasks::resolve_origin_profile`）に閉じ、
  呼び出し側は材料（role・spawn 元・管轄）を集めるだけにする。
  条件分岐を dispatch の中で書き直すと、順序と「解けない」の扱いが 2 か所へ割れる
- **戻り先と名乗りを同じ値から作らない**。#1466 で worker の戻り先が master の
  プロファイルへ解けるようになったので、`created_by` をそこから作ると
  worker の起票が `master:<profile>` を騙る。名乗りは**呼び出し元自身の役割**から作る
- **`spawned_by` は `layout.json` に載らない**（GUI 再起動で失われる）。
  枝に頼る解決には「枝が無いときの保険」を必ず 1 本用意する

## 「私は誰か」と「そのペインは何か」を同じ欄へ混ぜない（Issue #1516）

呼び出し元を自動解決する要求（`orchestrator self` / `handoff` / `adopt` / `guide`）は、
**呼び出し元の手掛かり**（env の `TAKO_PANE_ID` / `TAKO_ORCHESTRATOR_ROLE` / 自プロセスの pid）
を載せて受け手に解かせる。受け手の解決順は「確かな順」= **pid 祖先辿りが最優先**で、
`pane` 欄は「stale になりうる env 由来の手掛かり」として扱う（#288 / #210）。

そこへ利用者の**明示指定**（`--pane N` / MCP `pane`）を同じ `pane` 欄へ混ぜると、
明示指定は**毎回黙って負ける**。#1516 の実測は `self --pane 1964` が `pane_id: 1954`
（呼び出し元）で、応答は**正しい形をしている**（別 master の状態を見たつもりで自分の
状態を読む）。`env -u` で名乗りを消しても `profile_source` が変わるだけで pane は動かない。

- **明示指定は「私は誰か」を聞いていない**。名指しのときは呼び出し元の手掛かりを
  **1 つも載せない**（`caller_role` / `caller_pid` を落とす）。組み立てを
  `Request::orchestrator_self` の **1 本**に閉じるので、CLI と MCP で順序が割れない
- 受け手は「**手掛かりが 1 つも無いのに `pane` が載っている = 名指し**」として扱い、
  解けなければ**既定へ落とさず失敗**する（`named_pane` → `PaneNotFound`）。
  role 検索へ落ちると「たまたま既定 role で動いている無関係な master」を答える（#1466）
- **自分を名指しした場合は「私についての問い」**に倒す。`tako solo` の profile は
  env の `solo:<名前>` にしか無く、ペインのラベル（`orchestrator-solo:<名前>`）からは
  解けないので、手掛かりを落とすと自分に聞いた solo の profile が既定へ落ちる
- **応答は名指し先のものにする**。`profile` はペインの role ラベルから
  （`profile_source=pane_role`）、`role` はそのペインのラベルを返す。
  master / solo でないペインを名指しされたら `pane_id` はそのまま返しつつ、
  既定へ落ちた理由を `warnings` に出す（黙って default の引き継ぎ先を答えない）
- 番犬 `issue1516_named_pane_watchdog` が ①入口（CLI / MCP）が正本を通ること
  ②正本が名指しで手掛かりを落とすこと ③受け手が role 検索より前に名指しを見ること
  を `file:line` で落とす。A/B は `TAKO_1516_LEGACY=1`（混ぜる旧挙動）
- **まだ寄せていない同型**: `adopt` / `guide` / `handoff` の `--pane` は今も混ざったまま
  （`resolve_caller_pane` は名指しを扱えるが、入口が混ぜて渡している）。寄せるときは
  入口を `Request::orchestrator_self` と同じ形へ替えるだけで、受け手側の変更は要らない

## CLI と MCP は「同じ 1 本」を通す（Issue #1453 / #1544）

AGENTS.md の不変条件「tako-core 操作 API + `dispatch` + CLI + MCP の 1:1」は、
**読み取りにも効く**。CLI 側に「設定ファイルを直接読むだけ」の写しを置くと、
dispatch へ機能が足された日に**片側だけ取り残される**。

#1453 の実測がその形で、`projects add` の専用プロファイル自動生成が
**MCP からだけ効いて CLI からは効かなかった**。#1544 はその修正で残っていた
`projects list` の直読み（出力は一致していたので症状が出ていなかった）を寄せた。

- **「今は出力が同じ」は写しを残す理由にならない**。同じ関数に「直したもの」と
  「残したもの」が並ぶ状態そのものが再発の温床（次に触る人が片側だけ直す）
- 読み取りの CLI は dispatch の戻り値（`Value`）から表示を組む。表示の体裁
  （`{:<16}` の桁・区切り・空のときの案内）は CLI 側に残してよい —— 寄せるのは
  **どこから読むか**だけ
- 番犬 `issue1544_projects_dispatch_watchdog` が `orchestrator_projects_cli` の本文に
  `ProjectsConfig` が現れたら `file:line` で落とす。3 分岐すべてが
  `dispatch_orchestrator_projects` を通ること・CLI が渡す action の綴りが正本に
  在ることも同時に見る（綴りがずれると実行時にだけ「action が不正」で落ちる）

### MCP の引数は「`null` = 渡していない」（Issue #3072）

省略可の欄を `null` で埋めて送る MCP クライアント（スキーマの全欄を出して未使用を `null` にする形）がある。
CLI は `null` を作れないので、MCP 側が `null` を「渡した」扱いにすると **MCP の経路だけ**が関係のない断りで落ちる
（#3072 の実例: `tako_send_input` の `click: null` が「click と text は一緒に使えない」、`tako_settings` の
`pane: null` が「pane は paste_guard のときだけ」）。

- 引数の欄は `mcp/request.rs` の `arg`（`null` は `None`）の 1 か所を通して読む。欄の有無は `given`、
  まとまりを型へ写す腕（`tako_setup` の答え・`tako_mod` の action=ui）は `given_fields`（`null` の欄を落とす）、
  型つきの `u64_arg` / `str_arg` / `bool_arg` ほかもすべて `arg` を通る。`args.get(..).is_some()` /
  `contains_key` / `args.clone()` を直に書かない
- 番犬 `tests/issue3072_mcp_null_arg_watchdog.rs` が `src/mcp/` の `args` の直の読みを `file:line` で名指す
  （許すのは `arg` / `given_fields` / 鍵の名前だけを見る `validate_known_params` の本体）。振る舞いは
  `src/mcp/tests.rs` の `issue3072_全ツールでnull埋めは省略と同じ`（カタログの全ツールで、全欄を `null` で
  埋めた呼び出しが省いた呼び出しと同じ Request / 同じ断りになる）が見張る
- 入れ子の `null` に意味を持たせるのは構わない（`tako_lsp_server` の `set` の `null` = 既定へ・env の値の
  `null` = 消す）。**トップレベルの欄の `null` に「省略」以外の意味を持たせない**

## 送達は「届いた / 未達 / 送ったかもしれない」の 3 値で記録する（Issue #1294 / #790）

送達フローが「再送してはいけない」と宣言した顛末（peer の書き込みが始まった後に確認が
取れない = `peer_send_stalled` / `peer_unconfirmed`）を worker レジストリが **bool の未達**へ
潰していたので、`prompt_undelivered` → supervisor の自動再送で同じ依頼が二度渡っていた。
3 値目の宣言は `tako_core::prompt_delivery::outcome_confidence`（顛末コードごとの表）に
1 本化し、記録側（`record_prompt_delivery`）と判定側（`prompt_delivery_assessment_with`）が
同じ表を引く。**既定は未達側**で、再送禁止側へ入れてよいのは「1 バイト以上書いた後」の顛末だけ。

## 一次シグナルを画面で覆すときは「なぜそう見えるか」まで揃える（Issue #1273 / #289）

worker の状態は**一次シグナル**（claude = `agents --json` / codex = rollout /
agy = 実況 JSONL）が正で、画面推定はその下に置く —— これは #571 / #984 / #1033 で
繰り返し確かめた順序で、崩すと「永久 busy」か「偽 idle」のどちらかを必ず作る。
ところが一次シグナルが**構造的に間違う**ことがある。実例が #1273 で、claude 2.1.258 の
`agents --json` は `isLoading || delegatedActive` で状態を決めるため、
**Bash の背景シェルや Monitor が生きているあいだ busy を返し続ける**
（ターンはとっくに終わっていて入力欄も空なのに、watch は永久に `WORKER_IDLE` を出せない）。

こういうときだけ画面で覆してよい。条件は 4 つで、**1 つでも欠けたら覆さない**:

- **「なぜ一次シグナルがそう見えるか」を画面が説明できる**こと。#1273 なら
  状態行の `· <内訳> still running`（= 残っているのは背景作業だけ）。
  説明のつかない busy まで覆すと、単に一次シグナルを捨てたのと同じになる
- **反証がゼロ**であること。生成中の目印（`screen_looks_busy`）が 1 つでもあれば覆さない。
  claude は**生成中も入力欄を描く**ので、空の `❯` の実在は入力待ちの証拠にならない
  （既存テストが `screen_looks_idle(CLAUDE_BUSY_SCREEN_V2)` = true を固定している）
- **画面そのものが信用できる**こと。折りたたみ（`collapsed`）は本文が欠けるので使わない
- **上流が状態を描き分けている**なら、その描き分けに乗る。claude は
  「終わった」ときだけ `· <内訳> still running` を継ぎ足し、
  「背景作業の完了を待って止まっている」あいだは付けない。だから**片方の語を照合する
  必要は無い**（#1015 の「語で判定しない」を守れる）。こちらで推測を足さないこと

**4 つ目は系統ごとに確かめる**（#1277）。同じ「背景作業の申告」に見えても、
描き分けているのは claude だけだった:

| 系統 | 申告 | 生成中にも出るか |
|---|---|---|
| claude 2.1.258 | `· 1 shell, 1 monitor still running` | **出ない**（ターン終了時だけ） |
| codex-cli 0.154.0 | `1 background terminal running · /ps to view · /stop to close` | 出る |
| Antigravity CLI 1.2.0 | フッターの `· 1 task(s) · /tasks` | 出る |

**「生成中にも同じ形で出るか」が試験紙**で、出るなら申告は「背景作業が在る」しか
言っていない = 覆す根拠にならない（覆すと幅で切られた画面で偽 idle。#1015 と同じ事故）。
codex / agy はそもそも一次シグナルがターン終了で idle へ落ちるので覆す必要も無い。
申告は**報告フィールド**（`worker_status` の `background_work`）としてだけ読み、
覆せるかどうかは `wait::declaration_implies_turn_end` の 1 箇所で宣言する。

判定は 1 関数に閉じ、**パイプラインの他の段と同じ判定器を使う**こと
（#1273 は `screen_looks_busy` の自動判別版。dispatch が idle と言った画面を
watch の再検査が busy と読むと `idle_streak` が永久に積まれない = 別の形の不検知）。
系統差は `agent_support` の 1 マスで宣言する（#982）。

**取れないときは黙って旧挙動へ倒れること**も設計に含める。#1015 のとおり TUI の
フッターは幅で `…` に切られるので、狭いペインでは状態行ごと落ちて根拠が消える。
そこで「読めない = 覆さない」= 従来どおり一次シグナルを信じる、にしておけば
劣化はしても誤報は増えない。

### 「入力欄が空か」は文字列では決まらない（Issue #1297）

覆す条件の 1 つ「入力欄に人の下書きが無い」を**文字列だけ**で見ていたせいで、
#1273 の腕は本番でほとんど発火していなかった（pane 1636 / 1761 / 1775 / 1784）。
claude は空欄へ **AI のゴースト提案**を dim で描き、文面は
`merge the PR once CI is green` のような任意の自然文なので、
`INPUT_PLACEHOLDERS` のような**文言リストでは原理的に網羅できない**。

- **属性で決める**。判定は `read_pane` の `input_status.style` と同じ 1 実装
  （`tako_core::screen::analyze_input_line`）を通し、`Ghost` / `None` は下書きなし・
  `User` / `Mixed` は下書きあり。述語の正本は `InputStyle::is_user_draft` の 1 箇所で、
  `matches!(style, User | Mixed)` を判定ごとに書き直さない
  （#1297 はまさに、属性を見る判定と見ない判定が並存していたことで起きた）
- **属性の取り口は「画面テキストを採る場所」と同じ場所で採る**。
  `worker_status` は `collect_worker_status_ctx`（GUI のセッション）で両方を採る。
  片方だけ後から採り直すと、別フレームの画面と属性を突き合わせることになる
- **取れない経路では旧挙動へ落とし、落ちたことを応答に残す**。素の tmux capture には
  属性が無いので従来の文字列判定に戻るが、そのとき
  `worker_status` の `idle_override_blocked` に `input_draft_unreadable` を出す
  （「覆せなかった」と「覆す理由が無かった」を master が区別できる）。
  番犬は `issue1297_ghost_input_watchdog`（判定が文字列だけへ戻る / ghost を
  下書きに数える / user・mixed を空に数える / dispatch の配線が消える の 4 本）

### 狭いペインでは申告が折り返す・目印も切れる（Issue #1721）

「取れないときは旧挙動へ倒れる」は安全だが、**取れるのに取っていない**なら直す。
claude 2.1.301 はターンの終わりの行を**本文の桁（2 桁の字下げ）へ語の切れ目で折り返す**ので、
36 桁で `✻ … · done 6:12 PM · 1` / `  shell still running` と内訳が割れ、1 行ずつ読むと
申告が消えていた（mod なしの worker が `busy / agents-auto / idle_override_blocked: null`。
同じ手順の 124 桁は idle）。

- **折り返しはつないで読む**（`wait::claude_wrapped_lines`）。頭 = 字下げの無い行、
  続き = 2 桁ちょうどの字下げ。1 行に収まった申告は #1273 の読み方のまま（つなぐのは読めなかったときだけ）
- **つないだ申告は「入力欄の直前のメッセージ」に限る**（`nothing_after_turn_end`）。
  狭いペインは生成中の目印も切れる（スピナーが `✳ Gitifying…` だけになり、状態行の
  `esc to interrupt` も `…` で消える = `screen_looks_busy` が何も引けない）。前のターンの申告を
  読むと次のターンの生成中を idle と誤報する（ガード無しの実測で mod あり / なしとも起きた）。
  申告と入力欄のあいだに置いてよいのは空行・枠・英数字で始まる行（tako mod の帯）だけ
- **それでも読めず状態行が幅で切れていれば理由を名指す**: `idle_override_blocked` に
  `status_line_truncated`。切れの印は入力欄より下の行の行末 `…` か、最後の ` · ` の項目が
  数だけ（24 桁の実採取 `⏵⏵ auto mode on · 1` = 名詞ごと落ちる）。覆す根拠には使わない
- A/B は `TAKO_1721_LEGACY=1`（読み方と理由の両方が修正前へ戻る）。番犬は
  `issue1721_narrow_pane_idle_watchdog`（つなぎ直し / 前のターンのガード / 理由 / A/B の口 の 4 本）

## ソース走査の番犬は本番コードを「切らない」（Issue #1420 / #1403）

テストコードを検査対象から外すために `src.find("\n#[cfg(test)]")` で切ると、
残るのは**ファイル中で最初に現れる `#[cfg(test)]` まで**になる。テスト用ヘルパの
`#[cfg(test)]` が 1 つ途中にあるだけで、それ以降の本番コードが番犬の視界から丸ごと消え、
**番犬は緑のまま**になる（検出力を失ったことに気づけないのが最悪の壊れ方）。

- 範囲取りは `crates/tako-control/tests/common/production_range.rs` の **1 実装**を通す。
  切らずに**テスト領域だけを空白へ潰す**ので、途中のヘルパで走査範囲が消えない。
  バイト長と行番号が保たれるので `file:line` の名指しがそのまま使える
- 使い分け: 下限つきで確認するなら `production(src, rel)`（既定 30%）、
  テストの厚いファイルは `production_with_floor(src, rel, 下限)`、
  小さいファイルまで丸ごと舐める走査は `scan(src).text`（下限を使わない）。
  テスト側を見張るなら裏返しの `tests_only(src)`
- 潰す位置は `code_view`（コメント・文字列を空白へ）で決めるが**中身は原文のまま**返す。
  「この文言を組んでいるか」を見る番犬（#1401 の `tako remote start`）が壊れないため
- 実測（#1403 の作業中）: `remote.rs` の検査対象より後ろへ 4 行のヘルパを置くと、
  走査範囲は 5,903 行 → 3,124 行（70.7% → 37.1%）へ縮んだのに **7 本とも緑**だった。
  4 クレートの `src` を丸ごと走査する `platform_parity` はさらに広く盲目で、
  `orchestrator/mod.rs` を **1.5%**・`mcp/mod.rs` を **10.5%** しか見ていなかった
- 番犬 `issue1420_production_range_watchdog` が、雑な切り方の再登場を `file:line` で落とす。
  A/B の旧アームだけは同じ行に `#1420-legacy-arm` を書いて対象から外す。
  寄せられない切り出し（製品コードの中に住む番犬）は `KNOWN_COARSE` へ**件数まで**載せる

### テスト領域の見つけ方は cfg 述語で決める（Issue #1445）

初版はリテラルの `#[cfg(test)]` しか探していなかったので、`#[cfg(all(test, unix))]` の
ように**属性が合成された**テストモジュール（`discovery.rs` / `ipc.rs` / `tmux_backend.rs` /
`shell_integration.rs` / `ports.rs` / `md_view.rs` / `preview.rs` / `main.rs` の 8 ファイル 11 か所）が
潰れず、**本番コードとして走査に混ざって**いた。番犬はテスト内の直書きを本番の違反として
誤検出するか、逆にテスト内の文字列を「扱った証拠」として拾って緑になる（#1417 が踏んだ型）。

- いま潰すのは `test` を**正の位置**に含む cfg 述語（`test` / `all(…, test, …)` /
  `any(test, …)` / 入れ子・順序違い・複数行も同じ）。判定は `mentions_test` の 1 実装
- **`#[cfg(not(test))]` は潰さない**。「テストでないとき」に載る**本番コード**で、
  潰すと本番が番犬の視界から消える（`orchestrator/mod.rs` などに実在する）
- **`#[cfg_attr(test, …)]` は対象外**。item 自体は本番ビルドにも載り、付ける属性だけを
  切り替えるものなので、潰すと本番コードが消える（入口の綴り `#[cfg(` から外れている）
- 述語の中の文字列は `code_view` が空白へ潰しているので、`feature = "test-util"` は
  原子として見えない（見えると本番コードを丸ごと落とす）
- **番犬ごとに正規化の写しを持たない**（#1441 が一時的に持っていた形）。
  番犬 `issue1445_cfg_predicate_watchdog` の `自前のcfg正規化が戻っていない` が
  `file:line` で落とす。A/B は `TAKO_1445_LEGACY=1`（共有部品の `cfg_mode`）
- 走査範囲は 263 本中 8 本で変わった（合計 74.34% → 74.04%）。
  **下限 30% を跨いだファイルは 0 件**で、番犬 `広げても下限を跨いだファイルは無い` が
  同じファイルの新旧を比べて常設で見張る（テストの厚いファイルでは落ちない）

### 肯定の存在確認はコメントを落とした眺めで見る（Issue #1609 / #1578 / #1536）

「この呼び出しが在る」= **肯定の存在確認**を `fs::read_to_string` の**全文**へ
`contains` すると、実体が消えても**同じ綴りを書いた doc コメントが残っていれば緑のまま**
になる。壊れ方が「落ちない」なので検出力を失ったことに気づけない。

- 実例 1: #1536 の番犬 `判定の写しを持たない` は、**自分の doc コメント**に書いた
  `tako_core::emoji::is_emoji` で `contains` が真になっていた（#1578 が発見）
- 実例 2: #1308 の番犬は「A/B の旧経路（`TAKO_1308_LEGACY`）が在る」をドライバ本体への
  全文一致で見ていたが、本体にあるのは A/B アームの**目印コメント**
  （`// TAKO_1308_LEGACY_ARM 開始`）だけで、実体の `env::var` は兄弟の関数にあった
  （#1609 で実測。入口の呼び出しとソースの env 読みへ分けた）

寄せ先は `crates/tako-control/tests/common/code_view.rs` の
**`without_comments_checked(src, rel)`**（下限つきの読み口）。

- **コメントだけ**を空白へ潰し、コードと文字列リテラルは**囲みごと**残す。
  識別子を見る番犬（`fn wait_osc7_cwd(`）も文言を見る番犬（`env::var("TAKO_…_LEGACY")`）も
  同じ 1 実装で書ける（`code_view` は文字列も潰すので後者に使えない）
- **バイト長と行番号が保たれる**ので、`file:line` の名指しと、コメントの目印で測った
  区間の切り出し（#757 の段の目印）がそのまま効く
- 走査が空振り（読み先の取り違え・空ファイル・眺めの破損）した形は
  `without_comments_checked` がその場で `rel` を名指して落とす。判定は
  **Rust の item の頭が 1 つも残らないこと**で、コメントの多さでは落とさない
  （実在の最小は `tako-app/src/platform/mod.rs` の 3.4%。278 ファイルを実測）
- **不在**を確かめる番犬（個人情報が無い / 絵文字が無い / 旧 API を呼んでいない）は
  これを通さない。**コメントの中の違反も違反**なので全文を見るのが正しい
- 既に読んだ本文の一部（関数本体の切り出し）に掛けるときは下限検査の無い
  `without_comments` を使い、空振り検査はファイルを読む側に置く
- 棚卸しと逆戻りの防止は `issue1609_comment_view_watchdog`。寄せた番犬の一覧
  （`MOVED`）が共有部品を通していることを、**その検査自身もコメントを落とした眺めで**見る

## `Instant` は巻き戻さない（Issue #1627）

**`Instant::now() - Duration` を書かない。** `Instant` の起点はブートなので
（Windows は QueryPerformanceCounter・macOS は `CLOCK_UPTIME_RAW`）、**稼働時間より
長く引くと panic する**（`overflow when subtracting duration from instant`）。
OS 依存ではない。

- **「まだ一度も起きていない」は `Option<Instant>` の `None`** で表す。判定は
  `opt.is_none_or(|t| t.elapsed() > TTL)`。時刻を捏造しないので閾値に依らない
- **「N 前に起きたことにする」は `tako_core::monotonic::rewound(d)`**（飽和する 1 実装。
  巻き戻せなければ「今」を返す）。自己検査でデバウンス窓を空ける用途はこちら。
  **初期値を期限切れにする用途には使わない**（飽和すると意味が反転する）
- #1627 の実物: `PaneMapping::new()` が「最初は必ず期限切れ」を
  `Instant::now() - Duration::from_secs(999)` で表していたので、**ブートから
  16 分 39 秒以内に `tako remote serve` が立つと panic**した（本番の呼び手は
  serve の起動と `backend_session_of_pane`）。再起動直後の自動復帰（#1485）は
  普通に起きる並び
- **「速い CI ほど落ちる」フレークとして現れる**: 同じ head の CI を 2 回回すと、
  テストに到達した時刻が boot から 746 秒 = panic / 1012 秒 = ok で反転した。
  負荷や環境の揺れとして片付けると原因に届かない（#1278 で Windows の
  `cargo test` を blocking にしたので、これは全 PR を無作為に赤くする）
- **走査は改行をまたぐ**。Issue の初版は行単位の grep で数えたので
  `Instant::now()` と `- Duration` が別の行に割れた 3 箇所を見落としていた
  （実際は 9 箇所）。番犬
  `crates/tako-control/tests/issue1627_instant_underflow_watchdog.rs` は
  本番コード（4 クレートの `src`・コメントと文字列は `code_view` で潰す）を
  改行ごと走査して `file:line` で名指す

## 人の時間の窓はスリープをまたいで測る（Issue #3106）

**人が離れていた時間で決める窓は `Instant` だけで測らない。** `Instant` は macOS（`CLOCK_UPTIME_RAW`）と
Linux（`CLOCK_MONOTONIC`）でスリープ中に進まないので、「前夜に操作 → 蓋を閉じる → 朝に操作」が
起きていた時間（数分）しか空いていないことになる。

- 時刻は `tako_core::monotonic::Stamp`（単調時計 + 壁時計の組）で持ち、経過は `Stamp::gap_since` で測る
  （`max(単調時計の差, 壁時計の差)`。壁時計の後退では単調時計の差を下回らない = 短く切れない）
- 判定する関数は時刻を注入できる口（`record_input_at(id, now: Stamp)` の形）を持ち、本番の口は
  `Stamp::now()` を渡すだけにする（スリープ・時計の後退をテストで与えられる。本物のスリープはしない）
- 対象の実物: remote の操作セッションの区切り（FR-6.7 の 15 分）・WS の接続の通知の猶予（10 秒）・
  貼り付けの確認の免除（`paste_guard::ACK_TTL` = 10 分）。番犬 `issue3106_session_clock_watchdog` が
  この 3 つの時刻の型と判定の本文を見る
- 機械の都合で決まる窓（キャッシュの寿命・ポーリングの間隔・応答の期限・再接続の間隔）は `Instant` のままでよい
  （寝ていた間に期限が来ても実害が無く、起きてから数え直せば足りる）

## 効果を測る単体テストは実時間で比べない（Issue #1167 / #1220）

「速くなっている」を `Instant::elapsed` の**比較**で固定したテストは、片方の計測窓にだけ
スケジューリングの待ちが入った回に落ちる（`tako-control` の
`claude_remote_link::tests::追記ぶんだけ読むと定常コストが増えない` が高負荷で
**4 回に 1 回** = #1165 の検証中の実測）。セルフテストの固定窓と同じ話だが、こちらは
待ち方ではなく**測る軸そのもの**を替えるほうが筋が良い。

- **守りたい性質を量で書く**。「追記ぶんだけ読む」なら**読み出しバイト数**、
  「走査を打ち切る」なら読んだ行数、「memo が効く」なら呼び出し回数。
  実測: 4 MB の会話に 1 行追記 → 全走査 4,194,592 B / 追記ぶんだけ 355 B。
  混み具合に依らず、同じ性質を**桁で**固定できる
- **量を観るために製品側へ最小の口を開けてよい**。`scan_from` は
  `scan_source<R: Read + Seek>` へ本体を出してあり（挙動は同じ）、テストは
  読み出しバイト数を数える読み口を渡す。**seek も通る**ので「seek してから読む」全体を測れる
- **上限は絶対値で書き、失敗の側との差を桁で開ける**。比（`incremental * 5 < full`）は
  両方が同じ理由で伸びると成立してしまう。上の例は上限 64 KiB に対して実測 355 B・
  回帰時 4 MB
- **回帰を隠していないことは「全文を読む実装」の注入で毎回確かめる**。とくに
  「全文を読むが `consumed` の報告は正しい」形（意味の検査は素通りする）で落ちること。
  番犬テスト `追記ぶんだけ読む検査を実時間で測っていない` が `Instant` の再登場を名指しで落とす
  （時間を待つこと自体が主題のテスト = `mcp::tests` の遅い応答などは対象外なので、
  規則は 1 ファイルに閉じてある）

### 番犬は 2 本立て（Issue #1220 で広げた）

同じ形が別のファイルにも残っていて、高負荷で 1 回落ちた
（`remote_link_live` の `一覧付与のコストが桁で問題ないこと` = 初回 23.8ms /
2 回目 1.7ms なので、2 回目に 22ms 止まれば反転する）。**規約を書いただけでは
同型が残る**ので、番犬をワークスペース全体へ広げてある。

- `remote_link_watchdog.rs` の `追記ぶんだけ読む検査を実時間で測っていない` —
  `claude_remote_link.rs` のテストは `Instant` そのものを禁止（1 ファイルの強い規則）
- `test_timing_watchdog.rs` の `効果を実時間で比べているテストが無い` —
  **`crates/*/tests/` と `crates/*/src/` の両方**を見て（#962 で src へ広げた）、
  **`assert` の条件部に実時間の値が 2 つ以上**現れる形を落とす
  （`assert!(warm <= cold, …)`）。誤検知しないよう、タイムアウト
  （`while t0.elapsed() < limit`）・報告のみ（`println!`）は対象外。
  コメントと文字列リテラルは潰してから見るので、期待値の文字列に当たらない
- **実時間の名前（`let x = ….elapsed();`）は束縛した関数の中の assert でだけ数える**（#2424）。
  囲みの関数は `tests/common/call_graph.rs` の本体の範囲（波括弧の対応）で決めるので、テストの途中の
  入れ子の関数・クロージャで外側のテストの束縛と assert が分かれない。以前はファイル全体で 1 つに
  畳んでいたので、`dispatch.rs` の 1 か所の `let at = resumed.elapsed();` で別のテストの補助関数
  `at(…)` を使う assert 3 か所まで名指しした（PR #2421 は改名で通した）。**名指しが別の関数の値なら
  改名で逃げず番犬の誤りとして Issue にする**
- 規則（実時間の値 2 つ）にかからなくても、**測った時刻と判断の時刻がずれる形**は同じ間欠を持つ
  （#2424: `tick_at = resumed.elapsed()` の後に `tick()` の中で時刻を取り、間隔を `+ 5` ms の余裕で
  窓と比べていた = `tick_at` の後に 200 ms 止まると 5 回中 5 回落ちた）。窓や間隔を確かめるテストは、
  判断する側の時計を止めて進める（`launch_gate::advance_clock_for_test`）
- `test_timing_watchdog.rs` の `実時間の絶対予算は宣言したものだけ` —
  実時間の値 **1 つ**と `Duration::from_*` の比較（絶対予算）は、
  `ABSOLUTE_BUDGET_ALLOWLIST` に**根拠つきで宣言したものだけ**許す（#962）。
  **`elapsed` を含まない名前へ束縛した値も数える**（#3167。`let waited = started.elapsed();` の
  `waited < Duration::from_secs(5)` が 9 か所、宣言なしで素通りしていた）。変換して数と比べる形
  （`let ms = ….as_millis(); assert!(ms < 5_000)`）も同じ。追う束縛の形と、追わない形の理由は
  同ファイルの `absolute_budgets` の説明が正。当たる assert が無くなった宣言も落ちる（一覧から外す）

### 番犬の関数名追跡は共有ヘルパを使う（Issue #1496）

違反行を**囲んでいる関数名**で名指しする番犬は、関数の頭の判定を
`tako_core::source_scan::fn_head_name`（トップレベル限定は `is_top_level_fn_head`）へ
通す。`line.trim_start().strip_prefix("fn ")` で書くと **`pub(crate) fn` / `async fn` が
関数の頭に見えない**ので、中の違反が**手前の関数名**で報告される。

- 壊れ方が「落ちない」ではなく**「落ちるが嘘をつく」**なので、テストは緑のまま残る。
  実例は `pub(crate) fn kill_shelved_tab_clicked` の中の違反が
  `fn shelved_tab_groups` の中として報告されたもの（#1491 の worker が観測）
- 置き場が tako-core なのは、同じ追跡をする番犬が **tako-app の
  `#[cfg(test)] mod`（`src/main.rs`）と tako-control の `tests/`** の両方にあるため。
  クレートを跨いだ `#[path]` は tako-app のビルドを別クレートのテスト配置に縛る
- 番犬 `issue1496_fn_head_watchdog` が ①直書きの再発（許可は理由つき 1 件）
  ②寄せ先が実際にヘルパを呼んでいること を止める。棚卸しの全文は同ファイルの冒頭
- `fn ` を**語として**探す位置ベースの走査（`ui_text/lang_watchdog` の `fn_defs`）と、
  `call_graph` の本体の範囲を引く走査（`test_timing_watchdog` の `enclosing_fn` = #2424 から）は
  修飾子に依らないので対象外

### 禁止する口は「窓の直書き」ではなく呼び出しを辿って探す（Issue #2042）

「この関数の中で X を呼ばない」を**関数の窓の中の綴り**で見る番犬は、X を別名の関数で包むと
見逃す（#2017: `orchestrator self` が `resolve_session_id_for_pane_via_host` 越しに
`claude agents --json` を UI スレッドで走らせていたが、#1984 の番犬は緑のままだった）。
禁止の一覧へ包んだ名前を足して塞ぐやり方は、**次に包んだ人の分だけ遅れる**。

- 入口から到達できる関数を集める共有部品 `crates/tako-control/tests/common/call_graph.rs` を使う。
  葉（禁止の口）は**到達した関数の本体**で探すので、何段包んでも辿った先で見つかる。
  名指しの行は「入口の本体で次の段を呼んだ行」= 包んだ口を書き足した行
- 字面だけで読む（型は読まない）。辿るのは**確かに当たる形だけ**: `f(`（入れ子 → 同じファイル →
  `use` で取り込んだ関数。`let f` で束ねた名前はクロージャなので辿らない）/ `a::b::f(`（`crate::` /
  `self::` / `super::` / クレート名 / `use` したモジュール名から起点を決める）/ `Type::f(` /
  `Self::f(` / `self.f(`。**受け手の型が決まらない `x.f(` は辿らない**（名前だけで繋ぐと std と
  同名のメソッドを 1 つ定義しただけで無関係な呼び出しが全部繋がり、変更から遠い場所で誤検知が出る）
- 辿らない領域は部品が持つ: 先取りの外側の腕（`Probed::Outside =>`）・A/B の旧経路の腕
  （名前が `legacy()` で終わる関数**だけ**を条件に置いた `if` / `if !…{…} else {…}` の else 側 /
  match のガード）・別スレッドへ渡すクロージャ。**他の条件と組んだ `if a && legacy()` は読まない**
  （見逃す側へ倒さない）。番犬側で足す例外（集約点の `dispatch`・同期の腕・既知の残り）は
  **理由つきの定数**で宣言する
- **本物の違反を見つけたら直さずに「既知の残り」の辺として宣言し、Issue にする**。宣言した辺が
  消えたら（直ったら）番犬が落ちて一覧から外させる。外したら名指しされることも同じテストで確かめる
  （宣言が古くなって何も隠していない形を残さない）
- 検出力は 3 本で固定する: 実コードで各解決の形と辿らない領域が効いている（空振りしていない）・
  合成した小さなクレートで 1 形ずつ・包んだ口の注入を**窓の番犬は見逃し、グラフは名指す**
  （同じテストの中の A/B）。実例は `issue1984_ui_thread_offload_watchdog.rs` の 15 節

### 絶対予算は「桁が開いている」ことを宣言して置く（Issue #962）

単一の絶対予算（`assert!(elapsed < Duration::from_secs(N), …)`）そのものは悪ではないが、
**落ちる側と桁が開いていないと負荷で反転する**。#962 の
`remote::tests::daemon_stop_implはゾンビpidを終了済みとして扱う` は予算 **2 秒**に対し、
落ちる側（`daemon_stop_impl` のタイムアウト経路）が **5 秒** = 2.5 倍しか開いていなかった。
しかも正常でも観測 1 回ぶんの `/bin/ps`（fork+exec）が詰まれば所要は実測
2.27 / 5.10 / **10.07 秒**まで伸びる。

- **「速いこと」で構造的な性質を代弁させない**。「タイムアウト経路へ落ちていない」を
  実時間で見ると、混んだ機で正しく動いた回が落ちる。見るのは**機構の観測値**:
  `remote::TerminationWait`（どの経路で抜けたか = `via` / 何回待ったか = `polls`）を
  `last_termination_wait()` で読み、`via == Some(Zombie)` を固定する。
  こちらは負荷でも注入された遅延でも変わらない
- **観測は「量を観る口」と同じ作り**（スレッドローカル + `pub fn` の読み口）。
  待ちの本体は観測を差し替えられる形（`wait_for_termination_with`）にしておくと、
  待ち回数と経路の意味づけを**実時間に一切依存せず**単体テストで固定できる
- **上限つきの待ちのテストは、所要の上ではなく返り方で見る**（#3158 / #3167）。「上限で打ち切った」は
  打ち切りの型（`HistoryTimedOut` / `TransportError::Timeout` / `timed_out: true`）で判る。
  `waited < 5 秒` を足しても守るものは増えず、混んだ機で正しく動いた回が落ちるだけになる。
  代わりに**黙って持つ側（偽の受け口・止めた git）に上限を置く**: 上限が効かない形では相手が先に
  手放し、打ち切りではなく切断や失敗で返るので、テストは止まらずに落ちる。返らない git は
  `tako_core::hung_git::HungGitRepo`（`.git/HEAD` の FIFO。20 秒で放す）を使う
- **「間に相手が追いつく」形は、相手のスレッドを眠らせずに待つ口の中で進める**（#3167）。別のスレッドが
  80 ms 後に受け始める形は、テストの側が 80 ms 止まると最初から空いていて、所要の下限も反転する
- **桁が開いていると言うなら宣言する**。ソースからは正常時の値が判らないので、
  番犬の `ABSOLUTE_BUDGET_ALLOWLIST` に「予算 / 正常時 / 回帰時」を書いて足す。
  開かないなら測る軸を替える
- A/B は `TAKO_962_LEGACY=1`（旧アサートを再現するアーム。囲みは
  `// TAKO_962_LEGACY_ARM 開始` 〜 `終了` で、番犬が対象外にする）。
  注入は `TAKO_962_INJECT_DELAY_MS=<ms>`（観測 1 回を遅らせる = `ps` の詰まり）と
  `TAKO_962_INJECT=blind_zombie`（#619 前の誤判定 = タイムアウト経路へ落とす）。
  どちらも **`cfg(test)` 限定**なので製品バイナリには入らない

### 量を観る口の作り方（#1011 / #1220）

- 形は `orchestrator::agents_scan_counters`（回数を数える `pub fn`）と同じ。
  `claude_remote_link::scan_counters` は走査回数 / 読み出しバイト数 / 所在探索回数を返す
- **スレッドローカルで持つ**（`cargo test` は並列なので、グローバルだと同じ binary の
  他のテストの走査が混ざる）。`since(before)` で窓の増分だけを見る
- 数えるのは **`BufReader` の下**（実際に file から読んだバイト数）。「全文を読むが
  `consumed` の報告は正しい」形をここで落とす
- **生きているファイルを相手にするときは、窓の中で実際に追記されたぶんを予算へ足す**
  （transcript は claude が書き続けるので、読むのが正しい量。上限だけを固定すると
  追記が来た回に落ちる）。実測: 20 行 / 10 会話の付与は初回 10 走査 5.0 MB /
  2 回目 0 走査 0 B（上限は 64 KiB + 追記ぶん）

### この形を疑ったときの負荷の掛け方（Issue #1208）

**`yes` のような CPU スピナーでは再現しない**。実時間比較が反転するのは「片方の窓にだけ
待ちが入る」ときで、2 回目の窓は 0.2 ms しかないので、純粋な CPU 競合はその窓をまず踏まない
（実測: `yes` 36〜72 本 + `nice -n 20` で旧実装 **0/170 FAILED**）。

再現する負荷は**テストバイナリ自身の多重同時起動**（= `cargo test --workspace` の実態）。
同じ材料を読むプロセスが競合すると page cache と**グローバル memo**が先に温まって
**`cold` 側が 0.2 ms へ潰れ**、2 つの窓が同桁になる（実測: 同時 16 本 × 10 ラウンドで旧実装
**3/160 FAILED**。うち 1 件は Issue と同じ `初回 24.5ms / 2 回目 38.8ms` の形）。

- 疑わしいテストが**同じ binary の兄弟テストと材料を共有**しているなら、まずこれを疑う。
  `--exact` の単独実行は兄弟が memo を温めないので、**いちばん再現しない走らせ方**
- **反転の再現は「直った」の証拠には足りない**。実回帰を注入して検出力を比べること。
  実測: リンク memo を殺すと旧実装は **2/10 しか落ちず 8 回見逃す**（cold も warm も
  同じ理由で ~35 ms になるので `warm <= cold` がコイン投げになる）・所在 memo を殺すと
  **0/10**。量で測る新実装はどちらも **10/10 で確定 FAILED**

## 実画面の行は空白詰め（Issue #1182）

`Screen`（`tako_core::screen`）の 1 行は **`compose_line` が未使用セルまで押し込む**ので、
`ScreenLine.text` は**行末まで空白で埋まっている**（`cell_cols` も全列ぶん在る）。
**単体テストのヘルパ（`links.rs` の `make_screen`）は空白詰めをしない**ので、
この形は素の単体テストでは再現しない。

- **「右端まで埋まっているか」を `cell_cols.last()` で判定してはいけない**。
  空白詰めのせいで常に最終列を指すので、**どの行も soft wrap 扱い**になる。
  `links::combined_screen_text` がこれを踏んでいて、画面全体が改行なしの 1 本へ連結され、
  パストークンが次の行の先頭と融合して実在しなくなっていた（実測: 隣り合う 2 行に
  何か書かれているだけで**ターミナル内のパスリンクが 1 つも検出されない**。プロンプト行が
  続く実画面では常に踏む）。正しい物差しは **`trim_end` した長さの最後の文字が居る列**
- **画面のテキストを解釈するテストは「空白詰めの行」でも書く**。
  `links.rs` の `make_padded_screen` が実画面と同じ形（詰めた `text` + 全列の `cell_cols`）を
  作るので、走査系のテストはこちらでも 1 本用意する
- **`text` を読む側は `trim_end()` を通す**（`visible_lines` 等の既存コードは全部そうしている）

## 画面テキストは 0 幅の結合文字ごと組む（Issue #1387）

alacritty は 0 幅の結合文字（NFD の濁点 `U+3099`・アクセント `U+0301`・異体字セレクタ）を
`Cell::c` ではなく **`Cell::extra.zerowidth`** に持つ。`c` だけを読むと結合文字は画面テキストを
組む経路で**黙って落ちる**。

- **`zerowidth` を読むのは `screen::cell_text` の 1 実装だけ**。テキストを組む側は
  `screen::push_cell_text`（`Cell` から直接組む経路）か `resolve_cell`（色解決と同時に組む
  `Screen` の経路）を通す。#1387 の修正前は落ちる実装が 3 つ在り（`resolve_cell` =
  描画 / GUI モード / links の材料・`compose_grid_row` = `tail_lines` / `visible_lines_filled`・
  `history_plain_lines` = ペインログ）、**選択コピーだけ**が alacritty 自身の
  `selection_to_string` を通っていたので、同じセルの内容が「見た目 / `read_pane` /
  ペインログ」と「Cmd+C」で食い違っていた
- **実害は「コピーしたパスは開けるが画面のリンクは開けない」**（実測: macOS の NFD
  ファイル名 `画像か` + `U+3099` + `ある.txt` が `画像かある.txt` として読み出され、`links` の
  実在チェックが false = cmd+クリックが無反応。#153 / #1283 で通した経路がここで死ぬ）
- **`text` へ結合文字を足したら `cell_cols` へ同じ列を積む**。`cell_cols` は「`text` の各 char が
  占めるグリッド列」なので、積まないと描画のセル写像と links のスパンが 1 文字ずつずれる
- **末尾の空白詰めを切る境界も同じ 1 実装で見る**（`screen::cell_is_trailing_blank`）。
  行頭に単独の結合文字が来ると本体が `' '` のセルへ載る（alacritty の `width == 0` 経路は
  1 つ左のセルへ寄せ、列 0 ではその場に載る）ので、素の空白扱いで切ると落ちる。
  #801 の空白セルの近道（`is_plain_blank`）も同じ理由で結合文字の有無を見る
- **hot path を太らせない**: 結合文字を持つセルは稀なので、`snapshot` のフラット配列は
  そのままにして**在るセルだけ**を `(添字, 借りたスライス)` で横に持つ（結合文字ゼロの画面では
  確保も探索もしない。実測 120x24 を 3000 回 snapshot = 修正前 68.6〜69.3ms /
  修正後 65.3〜67.9ms）
- 番犬は `crates/tako-control/tests/issue1387_combining_watchdog.rs`（1 実装の位置 /
  3 経路の配線 / `cell_cols` の同列積み / 近道の除外）。挙動は
  `terminal::tests::結合文字は画面テキストの全経路に残る` が `visible_lines` /
  `tail_lines` / `history_plain_lines` / `selection_text` の**4 経路の一致**で見るので、
  片方だけ直すと落ちる（= 3 実装の同時修正を構造的に要求する）
- `links::screen_from_lines`（`tako links --text` の経路）の列は #2578 から実グリッドと同じ
  東アジア幅で数え、結合文字は直前の文字と同じ列に積む（以前の「ASCII = 1 / それ以外 = 2」の
  近似は claude の行頭の印 `⏺` `❯` を 2 桁と数え、アプリの折り返しの判定を 1 桁ずらした）

## 行の情報は「読み手が在るもの」だけ持つ（Issue #1388）

`ScreenLine` は**行に全角が在るかの旗を持たない**。`text` / `runs` / `cell_cols` の
3 つだけで、全角は「`cell_cols` が 2 列飛ぶ」ことで表す。

- 旗（`has_wide`）は #787 の専用 Element がグリッドを**常に**セル幅固定で組むようになった時点で
  読み手が消え、フィールドと doc と毎行の `windows(2)` 走査だけが残っていた。doc は
  「描画時にセル幅固定レイアウトへ切り替える判定に使う」と書かれたままで、**信じて直しても
  描画は何も変わらない**状態だった（実害はこの嘘の doc）
- 書き手は 4 か所（`screen.rs` / `links.rs` ×2 / `terminal_grid.rs` のテストヘルパ）に分かれ、
  `windows(2).any(|w| w[1] - w[0] > 1)` 版は**右端の全角を構造的に見落とす**（次の可視文字が
  無いので列差が観測されない）一方、テストヘルパの `chars().any(is_wide)` だけ答えが違った。
  **テストヘルパが production より正しい状態**は、使い直すときに嘘の緑を出す
- 行の性質が本当に要るようになったら、**読み手を書いてから**フィールドを足す
  （物差しは 1 実装・`cell_cols` と行幅 `cols` から求めて右端の全角も拾う）
- 番犬は `crates/tako-control/tests/issue1388_has_wide_watchdog.rs`
  （識別子の再登場 / `cell_cols` から旗を組む形の復活 / `ScreenLine` のフィールド指紋）。
  挙動は `screen::tests::全角の右隣スペーサーは近道で飛ばさない` /
  `scroll_mirror::tests::全角文字のセル列が正しい` が「2 列飛ぶ」ことで見る

## 画面テキストの切り出しは「区切りを増やす」より「削って実在で決める」（Issue #1283）

ターミナル画面からパスを拾う `links::extract_path_tokens` の区切りは、
**ASCII の空白と `()[]{}<>,;` だけ**。日本語の地の文にパスが埋まると
**文ごと 1 トークン**になり、実在チェックで落ちて 1 つもリンクにならない
（#1283 の実測トークン: `` 動画は`~/…/x.mp4`、確認して。`` がそのまま 1 個 /
`~/…/x.mp4このリンクが` がそのまま 1 個。**素の形だけが飛べていた**）。

- **区切り集合を増やして機械的に切ってはいけない**。全角の括弧・読点は
  `資料（最新）.pdf` のような**実在するファイル名**にも現れるので、区切りにすると
  今まで引けていた形を落とす。引用符・バッククォートも同じ（`John's.txt`）
- 正しい形は「**トークン全体を先に試し、駄目なときだけ**文字種の切り替わり位置で
  前後を削った候補を長い順に試す」（`links::path_candidates`）。**実在するかどうかで
  決める**ので、引けていた形は定義上そのまま引ける
- 削る候補には 3 つの縛りを置く: ①**全 ASCII のトークンでは候補を増やさない**
  （検出は cmd+ホバー毎に走る = 実在チェックの syscall を増やさない）
  ②**`/` で終わる断片は採らない**（`~/dir/存在しない` を `~/dir` へ誤って飛ばさない）
  ③候補数に上限を置く（`MAX_TRIMMED_CANDIDATES` / `MAX_CUTS`）
- **スパンは採用した候補の範囲だけ**を指す（cmd+ホバーの下線が地の文まで伸びない）
- **囲みの引用符は「トークンの先頭に在るとき」しか開き記号にならない**ので、
  前に地の文がくっつく形（`見て`/path with space.txt`、開いて。`）は**空白で
  トークンが割れて**囲みの意味が失われる。**途中のバッククォートでも切る**ことで直した。
  切るのはバッククォートだけ: `'` / `"` は `John's.txt` のように実在するファイル名に
  現れる（バッククォートはシェルで扱えないので実質現れない）。
  残る既知の穴は「バッククォートを含むファイル名」
- **画面テキストを組むときは幅を超えた行を切り捨てず折り返す**（`screen_from_lines`）。
  黙って切ると**囲みの閉じ記号やパスの末尾が消えて答えが変わる**
  （実測: 120 桁の既定で 108 桁のパスを囲んだ行の閉じバッククォートが落ち、リンクにならなかった）
- **既知の限界**: 折り返しの境目に**パスの中の空白**が来ると繋げられない（行末の空白は
  空白詰めと区別できない = 実画面でも同じ情報しか無い）。境目の**全角文字**は #2578 で
  繋げるようになった: `combined_screen_text` の「右端まで埋まったか」（`last_visible_col + 1 >= cols`）は
  右端 1 列前から始まる全角文字を「埋まっていない」と読むので、2 回目の結合（`CombineMode::Extended`）が
  最後の可視文字の**右端**の列（`visible_end_col`）で見直す（下の #2578 節）。#1283 の 3 形はどれもここに当たらない
- **同じ穴は `TerminalSession::visible_lines_filled`（#651 の物差し）にも在る**（#1389。links 側は #2578 で
  右端の全角を自分で検査するようになったので、穴が残るのはこちら）。
  あちらは alacritty の `line_length()` で列を測るが、`line_length()` は末尾から
  `cell.c != ' '` を探すので**全角の後続セル（`WIDE_CHAR_SPACER`）を空きと数える** =
  行末が全角の行は 1 列足りず `filled=false`（実測・10 桁: `abcdefghあ` で
  `line_length=9`。端末自身が折り返した行だけ `WRAPLINE` で全幅になるので、
  **器が `CUP` で描き直した行は救えない**）。**2 つの物差しは同じ穴を持っていた**（links は
  #2578 で `visible_end_col` = 最後の可視文字の右端の列を見るようにした）ので、
  折り返しの結合を新しく書くときはどちらを使っても右端の全角を自分で検査する。
  現行の消費者（`dispatch::find_exit_marker`）は全 ASCII のマーカーの断片しか見ないので
  実害は無い。限界は `terminal::tests::visible_lines_filled_は行末の全角を取りこぼす` と
  番犬 `crates/tako-control/tests/issue1389_filled_wide_limit_watchdog.rs` が固定する
- 検証は `tako links --text <画面の写し>`（GUI と同じ判定を人手のクリック無しで引ける）

## 折り返しをまたぐリンクは「修正前の結合で決めてから、新しい境目だけ確かめて重ねる」（Issue #2578）

ペインの幅で改行された URL / パスを cmd+クリックすると行の切れ目で切れていた（ユーザー報告）。
実測（claude 2.1.301・124 桁・直結と器の両方）の真因は**アプリ自身の折り返し**で、claude は長い
URL / パスを `/` `-` の位置に関係なく**行の上限の桁で語の途中でも**改行し、続きを本文の列まで
**字下げ**して書く（上限は返答 `⏺` が右端・入力の写し `❯` が右端の 1 桁手前。1 行に収まる URL は
切らずに次の行へ送る）。
「右端まで埋まった行だけを次の行の先頭へ直結」する結合では、字下げの空白でトークンが終わる。
器（tmux）で `WRAPLINE` が失われる件は、links が `WRAPLINE` を見ないので効いていなかった。

- **2 回走査する**（`links::detect_all`）。1 回目は修正前と同じ結合（`CombineMode::Base`）で、
  **折り返しをまたがないリンクの答えはここで決まる**。2 回目は全角の折り返しとアプリの折り返しも
  つなぐ結合（`CombineMode::Extended`）で、**新しい境目（`Seam::is_new`）をまたぐリンクだけ**を
  確かめてから、1 回目で途中まで見つかっていたリンクと置き換える（`merge_wrapped`）。
  新しい境目が無い画面では 2 回目を走らせない（cmd+ホバー毎に走るので実在チェックを増やさない）
- **アプリの折り返しの続きとみなす形**（`app_continuation`。テキストの形だけを見る）:
  続きの行の字下げが前の行の本文の列（`content_col` = 行頭の空白と `⏺ ` `❯ ` `- ` `1. ` などの印の後ろ）と
  一致する / 前の行末も続きの頭も空白・枠の文字（`│` 等）ではない / 続きが新しい塊の印や新しい
  `https://` で始まらない。そのうえで**前の行が行の上限まで詰まっている**ときだけつなぐ（`app_wraps`）。
  上限は 1 行では分からない（右端の 1 桁手前で終わった行は、入力の写しなら上限・返答なら送られた語の
  手前）ので、形でつながる行の塊ごとに**いちばん長い行の右端**を上限とみなす（長い語を切った行は必ず
  上限まで詰まる。上限が桁数 - 1 より手前の塊 = 切った行の無い地の文はつながない）。上限より手前で
  終わった行の次の行は、空白を挟んだ次の語が入らずに送られた形 = 別の語（長い URL の最後のかけらの
  後ろの `done.` を取り込まない）。全角は上限の 1 桁手前に入らなければ送られるので、続きが全角なら 1 桁手前も上限
- **つないだ結果は種別ごとに確かめる**: パスは実在するときだけ（実在しなければ 1 回目の答えのまま）。
  URL は**行の幅より長いときだけ**（`app_wrapped_url_plausible`。アプリは収まる語を途中で切らないので、
  たまたま行末で終わった URL の次の行に地の文が続く形をつながない）
- **行末ちょうどで終わる別々の 2 本を融合させない**: URL は境目の直後の `https://` で切る。パスは
  つないで実在しないとき、境目で分けた**両側がどちらも実在するとき**だけ 2 本にする（`split_at_seams`。
  片側だけ実在する形を採ると、折り返した実在しないパスの途中までを開く = #2578 の症状そのもの）。
  例外は 1 つ: 長いパスの最後のかけらがたまたま上限ちょうどで終わり後ろの語が送られた形のために、
  **最後の境目の手前が実在するファイル**で、境目の後ろが `/`（Windows は `\` も）で始まらないときだけ手前を採る
  （`file_before_last_seam`。ディレクトリは採らない = `…/src` + `-old/x.txt` で別のディレクトリを開かない）
- **端末の折り返しの全角の 2 形**（`Seam::WideSoft`）: 行末の全角が右端まで埋める形と、右端 1 桁に
  全角が入らず次の行へ送られた形（行末 1 桁が空く）。どちらも修正前の物差しは「埋まっていない」と読んでいた
- **4 つの使い手は 1 実装**: GUI の cmd+クリック・ホバーの下線・cmd+右クリックのメニューは
  `refresh_pane_links` が書く `pane_links` を読み、CLI / MCP は dispatch の `Links` から呼ぶ。
  番犬 `crates/tako-control/tests/issue2578_wrapped_link_watchdog.rs` が 2 か所目の検出を file:line で落とす
- `tako links` の各リンクは `wrap`（`soft` / `app` / null）と、行ごとの位置 `spans`（app の字下げを含まない）を持つ。
  A/B は `TAKO_2578_LEGACY=1`。実経路は `scripts/test-wrapped-links-2578.sh`（直結 / 器 × 端末 / アプリ / 実物の claude）
- **既知の限界**: 行より長い URL の最後のかけらが**たまたま行の上限ちょうど**で終わり、次の行に語が続くと
  その語までつなぐ（テキストだけでは語の途中で切った形と区別できない。パスは実在で確かめるので起きない）。
  引用の縦線（`▎ `）や表のセルの中で折り返した URL / パスはつながない（続きの行頭が枠の文字）。
  幅ちょうどで終わった行の**すぐ次の行**（字下げ無し）に別の出力が来ると、端末の折り返しと見分けられずに
  直結する（修正前から。`Screen` は alacritty の `WRAPLINE` を持たないので、直結のペインでも区別できない）

## ダイアログの検知は「起点と連続する塊」だけを採る（Issue #1293）

選択肢ダイアログの**起点**（選択カーソル行）は元から末尾 `SCAN_ROWS` 行に絞ってあるのに、
**選択肢の収集だけが画面全体**だった（`dialog::numbered_rows`）。claude は番号つきリストを
日常的に書くので、会話ログの `1. …` がそのまま一覧へ混ざり、3 択が **6 択・番号重複・
`title` が会話本文**になっていた（master はこの一覧で番号を決める = 誤選択と嘘の監査行）。

- **起点を絞ったら収集も同じだけ絞る**。`dialog::numbered_block` は起点から上下へ
  「あいだがダイアログの一部だけ（`gap_line_kind` = 空行 / 説明列の折り返し /
  確定キーの案内 / 罫線）」かつ「**番号が 1 ずつ増える**」あいだしか伸ばさない。
  番号の並びは「箇条書きがダイアログの直上に空行なしで続く」形（あいだが空）を切る唯一の材料
- **本文（`ChoiceDialog.title`）も同じ塊に限る**。境界は罫線に加えて
  「**並びが字下げされているなら 0 桁から始まる非空行**」（claude の会話ログは必ず 0 桁・
  ダイアログの箱は 1 桁以上。箱ごと 0 桁で描く agy では自動的に無効）と
  「**選択肢に採らなかった番号つき行**」の 2 つ。罫線を 1 本も引かないダイアログ
  （auto mode の環境学習の確認）はこれが無いと会話本文がそのまま title になる
- 既知の限界: 箱と同じ桁の残骸は 0 桁の marker が画面から流れ切ると本文に残る。
  **選択肢は汚れない**ところまでが保証範囲（`issue1293_箱と同じ桁の会話ログは本文に残る_限界の固定`）
- A/B は `TAKO_1293_LEGACY=1`。実経路の番犬は模擬 TUI の e2e
  （`crates/tako-control/tests/issue1293_dialog_numbered_block_e2e.rs`）

### 境界が 1 つも無い画面には「起点」を置く（Issue #633）

上の 3 つはどれも**当たったら捨てる**形なので、**罫線を引かず・箱ごと 0 桁で描く**
許可ダイアログでは捨てる材料が 1 つも無く、上に在る会話がすべて本文（`command` / `title`）へ入る。
実採取の 3 形のうち agy（`Requesting permission for:`）と claude の箱なし
（`Claude wants to run:` / `? Claude requested permissions to …`）がこれに当たる。

- **本体の開始マーカー（`dialog::BODY_START_MARKERS`）に一致する行が在れば、そこから集める**
  （`body_start_row`）。一致が無ければ従来どおり画面の上端から = **フォールバックが既定**
- 起点は**選択肢に最も近い一致**（会話文が同じ語に触れていても本物の見出しが勝つ）。
  **起点を下げるだけなので結果は必ず従来の本文の接尾辞**で、拾えていた本文が減ることはない
- マーカーは**実採取の画面に在る文言だけ**を載せる。採っていない見出し（`Edit file` 等）を
  当て推量で足さない — 一致しなければ従来の抽出へ落ちるだけで、増やす利得より
  「会話文が偶然一致して起点が上へずれる」害のほうが大きい。
  死に文字列を防ぐ番犬が `issue633_起点マーカーは実採取に実在する`
- **空行を境界にする案は採れない**（claude の実ダイアログは本体に空行を 3 つ挟む = 実採取）
- A/B は `TAKO_633_LEGACY=1`。番犬は
  `crates/tako-control/tests/issue633_permission_command_anchor.rs`（legacy 腕で 2 本 FAILED）

## セルフテストでターミナル本体を操作するなら表示モードを terminal へ倒す（Issue #1182）

`render_pane` は `pane_display_for` が `Starter` / `Chat` を返すと
**ターミナル本体を描かずに差し替える**。つまり GUI 表示モード（#694）のあいだは
ターミナルの `div`（選択・cmd+クリック・cmd+右クリックのリスナーを載せた要素）が
**そもそも存在しない**ので、合成マウスは 1 度も届かない。

- 症状は分かりにくい: `pane_text_areas` と `cell_at` は**アプリ状態から答える**ので
  座標は正しく引ける。「セルは当たるのにハンドラが呼ばれない」という食い違いになる
- 先行項目が残した表示モードに引きずられるので、**その項目のあいだだけ自分で
  `Request::UiMode` で terminal へ倒し、終わったら元へ戻す**（#1175 と同じ形）。
  前提そのものも `check` で見る（`pane_display_for(pane) == Terminal`）
- 新しいタブのペインは既定で starter になり得る = **項目 147 の前提づくりはここが本体**

## シェルスクリプトで日本語を出すときの変数展開（Issue #837）

**変数の直後に全角文字が続くときは必ず `${}` で括る。** UTF-8 ロケールの bash は全角
`（` などのバイトを**変数名の一部として取り込む**ため、`$var（` は `var\xef…` という
名前の参照になり、`set -u` の下で `unbound variable` で即死する（bash 3.2 / 5.3 の
両方で再現。`--verify` の通し実行で実際に踏んだ）。

```bash
echo "        $registered（$note）"      # ✗ set -u で落ちる
echo "        ${registered}（${note}）"  # ○
```

`bash -n` では検出できず、その行が実行されるまで潜伏する（`build-app.sh` の
「不明な引数」案内は #837 まで気付かれずに壊れていた）。**日本語を出す行は必ず一度
実行して確かめる**か、`scripts/test-launch-services.sh` のようなモックテストで
その分岐を通す。

**番犬（#965 で常設）**: `crates/tako-control/tests/shell_scripts.rs` が
**リポジトリ全体の `.sh`** を走査して、この形を file:line で名指しして落とす
（CI の macOS ジョブで走る）。行コメントは展開されないので対象外、`$1（` のような
位置パラメータも対象外（bash は数字を 1 桁しか読まないので全角を取り込まない）。
走査は #1518 まで `scripts/` 限定で、広げた初回に `distribution/build-pkg.sh:30` の
`$arg（--sign のみ対応）` が出た（「不明な引数」案内が出ず `arg…: unbound variable` に
なっていた = #837 とまったく同じ形）。手元での洗い出しは:

```sh
grep -nR --include='*.sh' -E '\$[A-Za-z_][A-Za-z0-9_]*[^\x00-\x7f]' scripts distribution
```

## シェルスクリプトは macOS 同梱の bash 3.2 で通す（Issue #1499 / #1518）

**CI の macOS ランナーが `scripts/*.sh` を走らせるのは `/bin/bash`（3.2.57）**で、
Homebrew の bash 5 が入っている開発機とは**空配列の扱いが違う**。3.2 は `set -u` の下で
**空配列の `"${arr[@]}"` を「未定義」として落とす**（5.x は空展開して通る）。

```bash
set -u
args=()
cmd "${args[@]}"                 # ✗ bash 3.2: args[@]: unbound variable
cmd ${args[@]+"${args[@]}"}      # ○ 空なら何も渡さない（3.2 / 5.x 共通）
```

手元で緑・CI で赤になる典型で、`bash -n` では見つからない（その行が
**空のまま**実行されるまで潜伏する）。#1499 の実測は PR の CI で `PASS=43 FAIL=9`、
`/bin/bash` で同じ結果を再現 → 慣用句へ直して `PASS=52 FAIL=0`。

**新しいスクリプトは push 前に `/bin/bash <script>` で 1 回通す**
（`bash <script>` は開発機では 5.x に解決されるので検査にならない）。

### 落ちるのは「演算子の無い展開」だけ（#1518 で実測）

`/bin/bash` 3.2.57・空配列・`set -u` で確かめた表。**過大にも過小にも申告しない**ため、
検査もこの 1 点に絞る。

| 書き方 | 空配列のとき |
|---|---|
| `"${a[@]}"` / `"${a[*]}"`（クォートの有無を問わず） | **`a[@]: unbound variable` で即死** |
| `${a[@]+"${a[@]}"}` | 何も渡さない（= 望みの挙動） |
| `${#a[@]}`（長さ）/ `${!a[@]}`（添字） | 通る |
| 演算子つき（`:-` `:+` `:1` `#pat` `/pat/rep`） | 通る |

`${a[@]:-}` は落ちないが**空要素が 1 個生える**（`for` が 1 周回る）。新しく書くなら
`+` の慣用句にする。`scripts/nightly-release.sh` の `release_locks` は `:-` + `[[ -n ]]` で
同じ結果にしてある既存の書き方。

### 番犬と例外宣言

`crates/tako-control/tests/shell_scripts.rs` の
`空配列の展開はbash32の慣用句で守られている` が**リポジトリ全体の `.sh`** を走査して
file:line で名指しして落とす（#837 の全角展開の検査と同じファイル）。押さえどころ:

- **`set -u` を宣言しないライブラリも対象**（`scripts/lib/*.sh` / `scripts/promo/lib.sh` は
  宣言した側から source されるので同じ条件で動く。#1518 の 41 箇所のうち 4 箇所はここに居た）
- **クォート付きヒアドキュメント（`<<'X'` / `<<"X"` / `<<\X`）の本文は対象外**。囲む側が
  1 文字も展開しないので落ちない（`promo/lib.sh` が書き出すデモ用スクリプトの本文が該当）。
  素の `<<X` は展開されるので本文も見る
- 配列が絶対に空にならないと**監査して確かめた**箇所だけ、その行か直前の行に
  `# tako:bash32-ok <理由>` で外せる。**理由の無い宣言は無効**

#### #1518 の実測

棚卸しは 41 箇所 / 12 ファイル。うち**実際に空が渡る経路が 4 系統**あった:
`check-windows.sh:92`（呼び出し側が `--all-targets` を渡すと `ALL_TARGETS=()`・即死）/
`promo/lib.sh` の `PROMO_ENV_CLEAN`（`TAKO_*` も `CLAUDE*` も無い環境で空・即死）/
`release.sh --promote` の `ASSETS` / `wait-pr-checks.sh:378`（未登録 0 本のまま衝突を
観測すると `MISSING=()`。`$( )` の中で死ぬので**外側は生き延びるが案内の中身が消える**）。
残りは「いまは空にならない」だけなので、次に空が渡る変更で同じ形で落ちる。

### `set -e` と EXIT trap を併用するなら番人を通す（Issue #1864）

3.2 は **`set -e` が効いているときに展開エラーで死ぬと、EXIT trap の中の `$?` が 0 になる**。
trap が `exit` を呼ばなくても、スクリプトの終了コードが 0 に化ける。`/bin/sh` も中身は 3.2 で、
同じく化ける。launchd は夜間リリースを `/bin/bash` で起動するので、途中で死んだ夜間リリースが
黙って成功扱いになる型（#1853 の昇格で最初に踏んだ）。`/bin/bash` 3.2.57 で確かめた表:

| 条件 | 未定義の変数で死んだときの終了コード |
|---|---|
| `set -eu` + EXIT trap | **0**（trap が `exit "$rc"` しても、何もしなくても） |
| `set -u` だけ + EXIT trap | 1（化けない） |
| `set -eu` で trap 無し / `trap - EXIT` で外した後 | 1 |
| bash 5.x（どの組み合わせでも） | 1 |

未定義の変数のほかに、`${x:?}`・不正な置換（`${x!}`）・readonly への代入でも、`set -e` だけで
同じく 0 になる。`set -u` は踏む確率を跳ね上げるだけで、条件の本体は `set -e` の側にある。
`exit 3` のような明示の非 0 と、`set -e` が拾うコマンドの失敗は正しく伝わる。

trap の中からは死に方を見分けられない（`$?` も `$BASH_COMMAND` も正常終了と同じ形になる）ので、
**成功の印を立てて抜けた 0 だけを本物の 0 とする**。1 実装は `scripts/lib/exit-guard.sh`:

```bash
. "$REPO_ROOT/scripts/lib/exit-guard.sh"
tako_exit_trap cleanup "夜間リリース"   # `trap cleanup EXIT` の代わり（第 2 引数はエラー文の主語）
...
acquire_lock || tako_exit 0             # 成功で抜ける所はすべて tako_exit 0
[ "$FAIL" -eq 0 ] || exit 1             # 非 0 はそのまま exit してよい
tako_exit 0                             # 末尾へ落ちるだけでは 0 にならない
```

- 印の無い 0（素の `exit 0`・末尾への到達・展開エラーでの死）は 1 にして stderr へ 1 行出す。
  補正したかどうかは後始末の中で `TAKO_EXIT_GUARD_TRIPPED`（1 = 化けかけた）から読める
  （`nightly-release.sh` はこれでログと通知にも残す）
- シグナルの trap（`INT` / `TERM`）は素の `trap` のまま張る（番人は EXIT だけを持つ）
- シーンごとに張って `trap - EXIT` で外す形（`scripts/promo/record-*.sh`）は、外した後の
  正常終了に印は要らない
- POSIX sh からも source できる書き方にしてある（`verify-setup-multiagent.sh` は `#!/bin/sh`）

番犬は `shell_scripts.rs` の `set_eとexit_trapの併用は番人の共通実装を通す`。リポジトリ全体の
`.sh` をクォート・複数行の文字列・ヒアドキュメントの本文・サブシェルを読み分けて走査し、
file:line で名指しする:

1. `set -e` を宣言する（または `scripts/lib/` / `lib.sh` のように source されて呼び手の
   `set -e` を継ぐ）ファイルの、素の EXIT trap（`set -u` だけのファイルは化けないので対象外）
2. `tako_exit_trap` を呼ぶのに `exit-guard.sh` を source していない
3. `tako_exit_trap` の後の素の `exit 0` / 引数なしの `exit`（印が立たずに 1 になる誤報）

監査して確かめた箇所だけ、その行か直前の行に `# tako:exit-guard-ok <理由>` で外せる
（理由の無い宣言は無効）。#1864 の棚卸しは 11 本。`release.sh --promote` は #1853 で自前の印を
立てて塞いであったものを番人へ寄せ、残りの 10 本（`nightly-release.sh` /
`promo/record-explainer.sh`・`record-scenes.sh` / テスト 6 本 / `verify-setup-multiagent.sh`）は
trap を張った後のどこで死んでも 0 に化ける形だった。テストの 6 本は、途中で死ぬと
FAIL=0 のまま「緑」で終わる形だった。

### `"$( … )"` の中のダブルクォートに `{…,…}` を置かない（Issue #1924）

3.2 の波括弧展開（`braces.c` の `brace_gobbler`）は `"…"` の中を「次の `"` まで」としか見ず、
**`"` の中の `$( … )` の入れ子を知らない**。だから `"$(g "{a,b}")"` は内側の `"` で外側の
クォートが閉じたと読み、`{a,b}` をクォートの外と取り違えて**語を 2 つに割る**（4.0 以降は
`"` の中の `$(` を読み飛ばすので起きない）。JSON を `"{\"op\":\"x\",\"y\":1}"` の形で組むと
`,` を含むので踏む。`test-tree-keyboard-copy-1895.sh` は `mcp_call` に `"op":"copy_cancel"`
だけが渡って jq が落ち、bash 5 では 39 PASS なのに `/bin/bash` では 7 件 NG だった。

```bash
f "$(g "{\"op\":\"x\",\"y\":1}")"                      # ✗ 3.2: g は "op":"x" だけを受け取る
f "$(g "$(jq -n -c --arg y 1 '{op:"x",y:$y}')")"     # ○ JSON は jq で組む（既定）
f "$(g '{"op":"x","y":1}')"                          # ○ 単一引用符も通るが…
f "$(g '{"q":"{a,b}"}')"                             # ✗ …値の中の {…,…} は割れる（3.2 は `"` を数える）
```

`/bin/bash` 3.2.57 で確かめた表（○ = 割れない / ✗ = 割れる。bash 5 はすべて割れない）:

| 書き方 | 3.2 |
|---|---|
| `x="$(g "{a,b}")"` / `x+=…` / `V="$(…)" cmd`（素の代入・前置の代入） | ○ |
| `x=$(f "$(g "{a,b}")")`（外側は代入でも、内側の `f` の引数の語は割れる） | ✗ |
| `echo "$(g "{a,b}")"` / `[ "$(…)" = x ]` / `> "$(…)"`（引数・リダイレクト先） | ✗ |
| `local x="$(…)"` / `export x="$(…)"`（宣言の組み込みの引数は代入ではない） | ✗ |
| `arr=("$(…)")` / `for i in "$(…)"` / `"${U:-$(g "{a,b}")}"` | ✗ |
| `"$(f $(g "{a,b}"))"`（3.2 は `"` を数えるだけなので、間に素の `$(` を挟んでも割れる） | ✗ |
| `{1..3}` / `{a..c}`（連番。刻みつきの `{1..5..2}` は 3.2 が知らないので割れない） | ✗ |
| `[[ "$(…)" == x ]]` / `case "$(…)" in` / `<<< "$(…)"` / ヒアドキュメントの本文 | ○ |
| `,` も `..` も無い `{…}`・`,` が波括弧の外（`[{\"a\":1},{\"b\":2}]`）・`\{` / `\,` | ○ |
| `"$(g "{\"a\":1}" "x,y}")"`（3.2 は区切りの `,` / `..` を見るまで `}` を閉じにしないので、`{…}` の `}` を読み飛ばして後ろの `,` と `}` まで 1 つの対にする = #2301） | ✗ |
| `"$(g "S{1..5..2}" "{a,b}")"`（展開できない対に当たると 3.2 は語の残りを展開しない = #2301） | ○ |
| `$'{a,b}'` / `"$(g $'{a,b}')"`（語の地・`$( … )` の中の `$'…'` は 3.2 が解いて `'…'` に包む = #2304） | ○ |
| `"${U:-$(g $'{a,b}')}"`（`"…"` の中の `${ … }` では包まずに置き換わり、実行時に `g {a,b}` と読み直される = #2304） | ✗ |
| `"${U:-$'\"{a,b}\"'}"`（置き換えた `"` で外側の `"` が閉じる。bash 5 も割る = #2304） | ✗ |
| `"$(g "x\⏎{ a,b }")"` / `"$(g "{1..\⏎3}")"` / `"$\⏎(g "{a,b}")"`（`\⏎` = 行末の `\`。3.2 は行継続を語を読む前に取り除くので `x{ a,b }`・`{1..3}`・`"$(g "{a,b}")"` と読む = #2352） | ✗ |
| `"$(g "it's")"'x\⏎{ a,b }'`（`'…'` / `$'…'` の中の行継続は 3.2 も取り除かない。`{` の前は改行 = 空白 = #2352） | ○ |
| `f "${U:-'}" {a,b} "'}"` / `f "${U:-$'}" {a,b} "'}"`（`"…"` の中の `${ … }` の `'…'` / `$'…'` は構文解析では引用符なので、中の `}" ` で語が割れず 1 語のまま。3.2 の `brace_gobbler` は `"` しか見ないので `{a,b}` をクォートの外と読む。bash 5 も割る = #2378） | ✗ |

`bash -n` でも bash 5 の開発機でも見つからない（3.2 で**その行を走らせたとき**だけ割れる）。

**番犬**: `shell_scripts.rs` の `コマンド置換の中のダブルクォートの波括弧はbash32で割れない` が
**リポジトリ全体の `.sh`** を語へ分け（コマンド置換の中のコマンドも入れ子の深さを問わず）、
波括弧展開を受ける語ごとに 3.2 の `brace_gobbler` の写しで読み、**3.2 だけが展開する `{`**
（正しく読めば `{` か対の `}` がクォートかコマンド置換の中に在るもの）を file:line で名指しして落とす。
クォートの外の `mkdir -p "$D"/{a,b}` は意図した展開なので名指さない。写しは乱数で組んだ語
48,000 通り（上の表の文脈を含む）で実の `/bin/bash` と bash 5 の出力の差と突き合わせた。
食い違いは 3 件で、どれもこの検査の外の事情だった（`cat` のファイル名の引数のように
誤展開が stderr にしか出ない 2 件・3.2 がクォートしないヒアストリングを語分割する 1 件）。
例外宣言は空配列の検査と同じ `# tako:bash32-ok <理由>`（その行か直前の行・理由の無い宣言は無効）。
#1924 の棚卸しは 118 本で 2 箇所（どちらも `test-tree-keyboard-copy-1895.sh`）。

**写しの常設の突き合わせ（#1931）**: `shell_scripts.rs` の `波括弧の写しは実のbash32と食い違わない` が、
固定の種で組んだ語（上の表の文脈 × 波括弧の種類の総当たり + 形をつないだ語）を実の `/bin/bash` 3.2 に
`set +B` / `set -B` で通し、波括弧ごとに「3.2 が展開したか」「番犬が名指すべきか」を写しの読みと比べる。
最初の突き合わせで、写しが 3.2 の `braces.c` と 2 規則で食い違っていたのが見つかった（#2301。上の表の
最後の 2 行。修正前後ともリポジトリの `.sh` で名指す行は 0）。写しは `braces.c`（Apple 配布の
bash-3.2）の `brace_expand` / `brace_gobbler` / `legal_number` に合わせてある。3.2 の構文解析は
波括弧展開の前に `$'…'` のエスケープを解いて置き換えるので（#2304。`$'\\{a,b}'` は `'\{a,b}'`）、
写しも置き換えた後の語を読み（`ParsedWord32`）、名指す位置は原文へ戻す。置き換えの文脈は実物の
`declare -f` で確かめた: 語の地・`${ … }` / `$( … )` の中は解いて `'…'` に包む、`"…"` の中の
`${ … }` は包まない、`"…"` の地・バッククォートの中は置き換えない。コマンド置換の中の語は実行時に
**置き換えた後の**文字列から読み直されて、また置き換わるので、写しもそこから読み直す（上の表の
`"${U:-$(g $'{a,b}')}"`）。#2304 で表の `$'…'` に `\` の飾りを戻し、`"…"` の中の `${ … }` の形を
足した（修正前後ともリポジトリの `.sh` で名指す行は 0）。
3.2 の構文解析は文字を読む段で行継続（`\` + 改行）を取り除くので（#2352。`$\⏎(` は `$(`・`{1..\⏎3}` は
`{1..3}`・`x\⏎{ a,b }` の `{` の前は空白ではない）、写しも取り除いた原文を読み（`join_continuations32`）、
名指す位置は原文へ戻す。取り除く文脈は実物の `declare -f` で確かめた（表は `行継続はbash32が語を読む前に取り除く`
が実の 3.2 と照合する）: `'…'` と `$'…'` の中・`$( … )` / `<( … )` の外のコメント（行末で終わる）・クォートされた
ヒアドキュメントの本文では残し、それ以外（バッククォートの中の `'…'`・`$( … )` の中のコメントも）では取り除く。
pipefail（#1633）/ rm（#2306）の番犬も同じ原文を読む（`X | head\⏎  -1` の段は head・`rm\⏎  -rf …` は rm）。
#2352 で表に行継続の飾りと形を足した（修正前の写しは 661 行・波括弧 1133 個の表で 63 箇所食い違い、
修正後 0。リポジトリの `.sh` で 3 つの番犬が名指す行は修正前後とも 0）。
`"…"` の中の `${ … }` の `'…'` / `$'…'` は、3.2 の構文解析でも引用符として読まれる（#2378。演算子
`:-` / `:+` / `#` / `%` / `/` を問わず、中の `}` / `"` / 空白で `${ … }` も語も閉じない。`'…'` の中の `\` は
エスケープしない。`f "${U:-a'}" x "'b}"` は 1 語。5.3 も同じ）。実行時の展開では `'` はただの文字で、
出力に残り、中の `$( … )` は走る。写しの字句（`WordLexer::param`）も同じに読む（`'…'` の中の `$( … )` の
語は読む。クォートされていないヒアドキュメントの本文は区切りの行で先に切られるので、対にならない `'` で
区切りを越えないよう読み方を変えない）。表は `二重引用符の中の展開の単一引用符はbash32の構文解析を写す` が
実の 3.2 と照合する。#2378 で表に `"${U:-'@'}"` の飾りと形を足した（修正前の写しは 704 行・波括弧 1184 個の
表で 28 箇所食い違い、修正後 0。リポジトリの `.sh` 251 本の字句の読みは修正前後で同じで、3 つの番犬が
名指す行は前後とも 0）。
写し（`gobble32` / `raw_words` / `ParsedWord32` ほか）を直したらこれが緑のままかを見る。macOS で 3.2 が使えなければ
飛ばさずに落とし、3.2 の無い Linux / Windows は理由を出して飛ばす（別の 3.2 は `TAKO_TEST_BASH32=<path>`）。

### pipefail の下で早く抜ける読み手（`grep -q` / `head`）へパイプしない（Issue #1633 / #2272）

`grep -q` は**最初の一致で**、`head` は **N 行（N バイト）で**読むのをやめて抜ける。左辺が
書き終わる前にパイプが閉じると残りの書き込みが EPIPE（または SIGPIPE 死 = 141）になり、
`set -o pipefail` がその非 0 をパイプライン全体の結果にする。`grep -q` なら**含まれているのに
「無い」**（`!` の側・assert_not_contains では偽の合格）、`head` なら出力（先頭の N 行）は正しいのに
**終了コードだけが 141** になり、`set -e` の下の `x=$(X | head -1)` でスクリプトが止まる・
`if` の条件が偽になる。左辺の出力がパイプの容量（64 KB）を超えたとき・負荷で書き込みが割れたとき
だけ出るので、手元では緑・CI や大きい出力では赤になる（#1633 は CI の `test-release-retry.sh` の
Test 7 が `echo: write error: Broken pipe` で落ちた）。版の差ではなく bash 3.2 / 5 の両方で起きる。
左辺は `echo` / `printf` に限らない（`tako read` / `tmux capture-pane` / `ioreg` / `git tag` …）。

```bash
set -o pipefail
if echo "$out" | grep -qF -- "$needle"; then           # ✗ 一致が先頭に近いほど落ちる
if [[ "$out" == *"$needle"* ]]; then                   # ○ 固定文字列の含む / 含まない
if grep -qx -- "$name" <<<"$out"; then                 # ○ grep の意味（正規表現・-x・-E）が要るとき
if "$TAKO" read --pane "$p" | grep -q 'tako '; then    # ✗ 画面が大きいと「出ていない」
if s="$("$TAKO" read --pane "$p")" && grep -q 'tako ' <<<"$s"; then  # ○ 受け取ってから探す
tag=$(git tag --sort=-v:refname | head -1)             # ✗ set -e の下でタグが増えると止まる
tag=$(git tag --sort=-v:refname | sed -n 1p)           # ○ 最後まで読む（N 行なら sed -n 1,Np）
```

ヒアストリングはパイプラインではない（シェルが本文を書き終えてから grep を起こす）ので落ちない。
`out=$(X) && grep -q … <<<"$out"` は左辺の失敗で偽になる点もパイプ（pipefail）の形と同じで、
違いは SIGPIPE だけ。関数の中では `local s; s="$(X)" && …` と宣言を分ける（`local s="$(X)"` は
`local` の終了コードで左辺の失敗を隠す）。`printf '%s' "$x" | grep …` から寄せると末尾に改行が
1 つ付くが、行単位で読む grep の判定は変わらない（空行に一致するパターンだけは変わる）。
**決定的に再現する**: 一致を先頭に置き 250 KB を続ける左辺で、旧い形は 3.2 / 5 とも 20 回中 0 回が真、
直した形は 20 回中 20 回（#2272 の実測。#1633 では 4 MB の本文の 2 行目で 100 回中 100 回が偽）。

**「出力が小さいから大丈夫」は使わない**: 小さくても**左辺が 2 回以上 write する**と、1 回目で
読み手が抜けた後の 2 回目が EPIPE になる（`( contains a; contains b ) | grep -q true` は 1 つ目が
真のとき 2 つ目の `echo` が落ちうる）。何回 write するかは左辺の実装次第で外から保証できないので、
例外宣言より直す方を選ぶ（#2272 は 82 箇所すべてを直した）。

**番犬**: `shell_scripts.rs` の `pipefailの下で早く抜ける読み手へパイプしない` が、
`pipefail` を宣言する（または `scripts/lib/` / `lib.sh` のように呼び手の pipefail を継ぐ）
**リポジトリ全体の `.sh`** を #1924 と同じ字句解析で読み、パイプラインを file:line で名指しする:

- 2 段目以降に `grep -q` / `--quiet` / `--silent`: **左辺を問わずいつも**（終了コードそのものが目的）
- 2 段目以降に `head`: **終了コードを誰かが見る位置だけ**。条件（`if` / `while` / `until` / `!`）・
  `&&` / `||` の左辺（右辺が `true` / `:` だけなら捨てる）・`set -e` の下の素の文と関数の本体・
  `x=$( … )` / `x="$( … )"` の素の代入（`set -e` の下か、その代入が条件・`&&` / `||` の左辺のとき）。
  引数の中の置換（`echo "失敗: $(X | head -c 300)"`・`[ "$(X | head -1)" = y ]`・`local x=$( … )`）・
  `<( … )`・`&` は**名指さない**（出力は正しく、終了コードは誰も見ない）

`"$( … )"` の中・行末の `\` / `|` で続く複数行・1 行の関数定義の本体も読む。テストが書き出す
偽の CLI のようなヒアドキュメントの本文は別スクリプトなので読まない。**字句解析が読まない文字列**
（`eval "$cond"` へ渡す `'X | grep -q y'`）は名指せないので、`wait_cond` のような eval の
ヘルパへは述語の関数（`changes_has "$log" "x"`）を渡す。`sh -c "… | grep -q …"` は新しい
シェル（pipefail を継がない）なので対象外。監査して確かめた箇所だけ、その行か直前の行に
`# tako:pipefail-ok <理由>` で外せる（理由の無い宣言は無効。左辺が終わらない `yes` のように
直せない形のため）。
#1633 の棚卸しは 31 本で 76 箇所（`echo` / `printf` の左辺）。テスト以外は `release.sh --notes-only` の 1 箇所
（配布物が多いと macOS zip を表へ 2 行足す）・夜間の mod の検査 `check-claude-mod.sh` の 2 箇所・
収録の個人情報の検査 `promo/lib.sh` の 2 箇所（大きい画面の先頭のメールアドレスを見逃す向きに
倒れていた）。#2272 の棚卸しは 46 本で `grep -q` 62 箇所 + `head` 20 箇所 + eval の文字列 2 箇所
（例外宣言 0）。テスト以外は `build-app.sh` のバンドル版セルフテストの合否（OK を出したのに
失敗と読みうる）・`nightly-release.sh` の最新タグ（タグが増えると `set -e` で止まりうる）・
`virtual-display.sh` / `measure-*.sh` / `promo/*.sh` の待ち合わせとロック・蓋の判定。

### `set -e` の下に待たずに走らせる子を置かない（書き込みが SIGCHLD で割り込まれる。Issue #2690 / #2736）

3.2 は SIGCHLD のハンドラを **SA_RESTART なしで**張る（4.2 から SIGCHLD にだけ付く）。待たずに
走らせた子（`<( … )` / `>( … )`・背景の `&`）が終わった瞬間に、シェルが stdout / stderr への write の
中で待っていると（パイプの読み手が同じパイプを読んでいる最中・満杯）、write は EINTR で返り、
`echo` / `printf` は `write error: Interrupted system call` で失敗する。`set -e` の下ではそこで
**1 で抜けて、その先が走らない**（5 = 届かない・赤の 1 の区別が化ける）。割り込まれた行の文字は
libc が持っていて終わるときに出るので、出力に残るのはその行まで・消えるのは後ろの行（結論の行）。

**割り込まれるのは、子が生きている間に本体で書いていた行**（#2736 で目印を置いて実測。#2690 の CI の
`line 506` は一覧の最後の行の `echo` そのもので、510 行目の結論の行はそもそも走っていなかった）。
子は自分の出力を書き終えるとすぐ終わるので、ループの本体が行を書いている最中に SIGCHLD が届く。
逆に次の 2 つは実害にならない:

- **本体で書かないループ**（配列へ集めるだけ）: SIGCHLD はシェルが EOF を待つ read の中で届き、read は
  やり直されるので無害（`release.sh` の 7 つはこの形）
- **本体に前景の子があるループ**（`grep -q` / `$( … )` / 外部コマンド）: 前景の子の刈り取りで、待たずに
  走らせた子も一緒に刈り取られる（`test-release-retry.sh` の 5 つ・`lib/launch-services.sh` の掃除）

番犬はそこまで見分けず、待たずに走らせる子そのものを名指す（本体で書くか・前景の子が居るかは
字句解析では決めきれず、関数の中身や後の編集で変わる）。CI では読み手の `tee` と同じパイプを
取り合った一瞬だけなので間欠だった（`test-wait-pr-checks.sh` の t38red の結論の行の欠け・t39merge の
5 が 1 = 子の `wait-pr-checks.sh` の結論が 1 に化けて「CI が揃っていない」）。

```bash
set -euo pipefail
while IFS=$'\t' read -r a b; do echo "[$a] $b"; done < <(sort -k2 <<<"$RAW")    # ✗ 子の終わりが本体の write に重なる
echo "失敗しているチェックが 1 本ある"                                            #   ← 3.2 でここまで走らず 1 で抜ける
while IFS=$'\t' read -r a b; do echo "[$a] $b"; done <<<"$(sort -k2 <<<"$RAW")"  # ○ 置換の子はシェルが待って刈り取る
```

`$( … )` とパイプラインの子はシェルが待って刈り取る（刈り取りの間は SIGCHLD を塞ぐ）ので、
書き込みの最中に届かない。寄せるときの注意:

- 出力が空のとき空の 1 行が読まれるので、ループの頭で空の行を飛ばす（`[[ -n "$x" ]] || continue`）
- **置換の中では `set -e` が効かない**（3.2 / 5.3 とも実測。プロセス置換の中では効く）。途中で失敗しうる
  関数を読むなら `<<<"$(set -e; f)"` にする。1 つのコマンド・`|| true`・明示の `return` で終わる関数なら同じ
- 置換は NUL を運べないので `find -print0` を読む形はこの書き換えでは直せない

実測（`/bin/bash` 3.2.57 / Homebrew の 5.3.15。腕の stdout / stderr を「いつも満杯」の FIFO にして
write を毎回待たせる = 負荷は生成しない。道具は `scripts/lib/slowpipe.pl`）:

| 腕 | 3.2 | 5.3 |
|---|---|---|
| `done < <(sort …)` で本体が行を書く（20 回） | **19〜20 回崩れる**（最後の行の `echo` が `Interrupted system call`・結論の行が走らず 1） | 0 |
| 同じ形・SIGCHLD を塞いで起動（20 回） | 0（= 割り込むのは SIGCHLD） | — |
| `done <<<"$(sort …)"` へ寄せた形（20 回・詰め物の窓を 3 ms 広げても） | 0 | 0 |
| 本体で書かない形（子 = `sort` / gh を呼ぶ関数、各 30 回） | 0 | — |
| 背景の `( sleep 0.2 ) &` の終わりが書き込みに重なる | **落ちる** | 通る |
| trap した SIGUSR1 が書き込みに重なる | 落ちる | 落ちる（= 5.x が通るのは SIGCHLD の SA_RESTART だけ） |
| 修正前の `wait-pr-checks.sh` / `merge-pr.sh` を Test 41 で（赤・緑・merge） | **3 回ずつ 9 回とも崩れる**（PASS=279 FAIL=24・どれも CI と同じ `line 506: echo: write error: Interrupted system call`） | — |
| 修正後（赤・緑・merge を 20 回ずつ・詰め物の窓 0 / 3 ms） | 0（PASS=473 FAIL=0） | 0（PASS=473 FAIL=0） |
| 修正前の `release.sh`（公開 両 OS / 片肺・`--check-assets`・`--update-notes`・`--notes-only`、計 25 回） | **0**（本体で書かない） | 0 |
| 修正前の `test-release-retry.sh` 全体（3 回） | **0**（本体に前景の子） | — |
| 修正前の `lib/launch-services.sh` の掃除（実体なし 5 / 40 件を 10 回ずつ・1500 件を 3 回） | **0**（本体の `lsregister -u` の待ちが刈り取る） | — |
| `test-serve-watch.sh` の Test 4 の末尾（偽のピアを `kill` して刈り取らずに見出しを `echo`）を切り出した腕（20 回。#2740） | **9 回落ちる**（`echo "=== Test 5 …"` が `Interrupted system call`・後ろが走らず 1） | 0 |
| 同じ腕で `kill` の直後に `wait "$PEER_PID"`（20 回） | 0 | 0 |
| 修正前の `test-serve-watch.sh` 全体（11 回） | **1 回落ちる**（同じ見出しの `echo` が `Interrupted system call`。ほかに Test 1 で偽 tailscale の `--version` が検出の時間切れ 10 秒に当たった無関係の 1 回） | — |
| 修正後の `test-serve-watch.sh` 全体（3.2 は 8 回・5.3 は 2 回） | 0（PASS 37 / FAIL 0） | 0 |
| `virtual-display.sh` の起こす道（本物のライブラリ・偽の caffeinate・実経路と同じ `ensure` の別プロセス。起こす秒 2 / 0〜0.6・uuid を読めない注記の道、計 60 回。#2740） | 0（`set -e` が無く、起こした後の本体は前景の子の待ちだけ） | 0（20 回） |
| 対照: 仮の呼び手（`set -e` で source して `ensure` の後に前景の子なしで 3000 行書く。今の呼び手には無い形。10 回） | **10 回落ちる** | 0 |

**再現の道具の罠**（どれも `slowpipe.pl` を作る途中で踏んだ）:

- **ただ遅く読むだけの読み手は、腕が書かない間に空きが溜まる**。続けて書く行の write が待たず、
  修正前でも落ちなかった。腕が書いたら・空けても書かなければ詰め物で満杯へ戻す
- **`O_NONBLOCK` は開いた口（open file description）ごとの属性で、`dup` した口は共有する**。詰め物を
  書く間だけ腕と同じ口に `O_NONBLOCK` を立てると、その間の腕の write が **EAGAIN**
  （`write error: Resource temporarily unavailable`）で落ちる（窓を 3 ms 広げると 3.2 で 30 回中 4 回・
  5.3 で 30 回中 2 回。機が重いと窓が広がり、合流検証の bash 5 で merge の腕が落ちた）。名前の無い
  パイプは開き直せないので、FIFO を読み手・詰め物（ずっと非塞）・腕（塞がる）の 3 つの口で別々に開く
- 「どの write が割り込まれたか」は出力の欠け方からは読み違える（割り込まれた行の文字は残る）。
  本体の前後に**ファイルへの目印**（`echo "M row-$x-start" >&3` / `-done`。ファイルへの write は割り込まれない）を
  置いて、どこで止まったかを見る

**番犬**: `shell_scripts.rs` の `set_eの下で書き込みの最中に届く子のsigchldを増やさない` が、
`set -e` を宣言する（または `scripts/lib/` / `lib.sh` のように呼び手の set -e を継ぐ）
**リポジトリ全体の `.sh`** の `<( … )` / `>( … )`・背景の `&` を #1924 と同じ字句解析で読み、
file:line で名指す（`&&` / `>&2` / `2>&1` / `&>` / `|&`・文字列とコメント・クォート付きヒアドキュメントの
本文は名指さない。`$( … )` の中は読む）。PR の CI 待ちと merge（`wait-pr-checks.sh` / `merge-pr.sh` /
`lib/gh-retry.sh` / `lib/pr-conflict.sh` / `lib/pr-workflow-gap.sh`）は 0 で、凍結表にも例外宣言にも逃がさない。既存分は
`ASYNC_CHILD_ERREXIT_FROZEN` でスクリプトごとの数を凍結した（増やさない・減らしたら表も同じ数へ）。
終わるまでの間に何も書かない（`wait` で刈り取ってから書く）と監査して確かめた箇所だけ、その行か
直前の行に `# tako:sigchld-ok <理由>` で外せる（理由の無い宣言は無効）。

#### 凍結した残り（13 箇所 / 10 本。#2736 で実害の条件ごとに棚卸し・#2740 で上の 2 つを実測）

#2690 の時点は 27 箇所 / 14 本。#2736 で `release.sh` 7・`test-release-retry.sh` 5・`lib/launch-services.sh` 1 を
`<<<"$( … )"` へ寄せた（どれも実測では修正前も落ちない形だった）。#2740 で「当たりうる」とした 2 つを実測し、
落ちた `test-serve-watch.sh` の偽のピアは `kill` の直後に `wait` で刈り取る形にして `# tako:sigchld-ok` で外した
（上の表。修正前は 3.2 で 20 回中 9 回）。落ちなかった `virtual-display.sh` の caffeinate は残した。
残りは「子が生きている間に本体で書くか」と「本体に前景の子が居るか」で並べた（上ほど実害に近い）:

| 箇所 | 子 | 子が生きている間に書くか | 前景の子 | 見立て |
|---|---|---|---|---|
| `scripts/lib/isolated-gui.sh:705` | 背景（検証用 GUI） | 書く（GUI が生きている間ずっと） | — | 低（`stop_isolated_gui` は終わりを待つ。途中で GUI が死ぬのは検証が落ちるとき） |
| `scripts/promo/lib.sh:1100` | 背景（収録のループ） | 書きうる | — | 低（止めるときは `wait` する。自分で終わるときだけ） |
| `scripts/check-claude-mod.sh:150` | 背景（検査の 1 段） | 書かない（待ちのループは `kill -0` と `sleep 0.2`） | `sleep` | 低（`wait` で刈り取る） |
| `scripts/test-nightly-reserve.sh:611` | 背景（夜間リリース） | 書かない（待ちのループは `sleep 0.1`） | `sleep` | 低 |
| `scripts/test-serve-watch.sh:282` | 背景（消し続けるループ・40 秒） | 書かない（待ちのループは `sleep 1` と置換） | 有る | 低（止めるときは `kill` + `wait`） |
| `scripts/lib/virtual-display.sh:503` | 背景（`caffeinate -t 2`） | 実経路では書かない（起こした後の本体は待ちのループと置換だけ。異常の注記は `return 0` の前） | 有る（`sleep 0.5` と置換） | なし（#2740 で実測。呼び手はどれも `bash virtual-display.sh ensure` の別プロセス = `set -e` が無く、caffeinate は呼び手の子ではない。source するのは guard テストだけで `vd_wake_displays` を差し替えている。`set -e` で source して `ensure` の後に書き続ける呼び手を足すと当たる） |
| `scripts/promo/build-explainer.sh:179` | プロセス置換 | 書く（区間ごとの `echo`） | 有る（`python3`） | 低（前景の子が刈り取る） |
| `scripts/promo/check-readings.sh:51` | プロセス置換 | 書く（`printf`） | 有る（`python3` を 2 回） | 低 |
| `scripts/promo/build-explainer.sh:98` | プロセス置換 | 書かない（`/dev/null` へ） | 有る | なし |
| `scripts/promo/narrate.sh:112` | プロセス置換 | 書かない（ファイルへ追記だけ） | 有る（`ffprobe`） | なし |
| `scripts/promo/lib.sh:55` | プロセス置換 | 書かない（配列へ集めるだけ） | 無い | なし |
| `scripts/lib/bundle-privacy.sh:78` | プロセス置換（`find -print0`） | 書かない | 有る（`grep \| wc`） | なし（NUL 区切りなので `<<<"$( … )"` へは寄せられない） |
| `scripts/promo/lib.sh:959` | 背景（`( … ) &` の中の GUI） | — | — | なし（包むサブシェルがすぐ終わり、GUI は本体の子ではない = SIGCHLD が本体へ届かない） |

### `$( … )` / `<( … )` の中の case は腕を `(` で開く（Issue #2996）

3.2 は置換の中身を閉じの `)` の数だけで切り出すので、`"$(case "$x" in a*) …;; esac)"` は `a*)` で置換が閉じ、check へ ` echo 1 ;; *) …` の文字が渡る（`bash -n` も bash 5 も通す）。腕は `(a*)` / `(*)` と開くか、置換の外で判定する。
番犬は `shell_scripts.rs` の `置換の中のcaseの腕はパターンを括弧で開く`（どの形が落ちるかの表 `CASE_SUBST_FORMS` は `置換の中のcaseの読みは実のbash32と食い違わない` が実の 3.2 と突き合わせる・例外は `# tako:bash32-ok <理由>`）。

## 変数を使う rm は空で止める（Issue #2306）

`set -u` が止めるのは**未定義**だけで、**空の値は素通りする**。rm の引数の変数が空のまま走ると
別の（広い）場所を消す: `rm -rf "$dir/tmp"` は `$dir` が空なら `/tmp`、`rm -rf "$HOME/.cache/$name"` は
`$name` が空ならキャッシュ全体、`rm -f "$p"*` は `$p` が空ならカレントの全部。空で止まる
`${var:?}` で書く（値があるときの振る舞いは同じ。bash 3.2 / 5 共通）:

```bash
rm -rf "$dir/tmp"                # ✗ $dir が空なら /tmp
rm -rf "${dir:?}/tmp"            # ○ 空なら「dir: parameter null or not set」で止まる
rm -f "$f"                       # ○ 展開だけの引数は空なら rm ""（何も消さない）
rm -f "${TMP:?}/out-$i.txt"      # ○ 字の混じった段（out-$i.txt）は空でも行き先が広がらない
rm -rf "$(git rev-parse --show-toplevel)/target"   # ✗ コマンド置換は変数へ受けてから ${top:?}
```

止まり方（`/bin/bash` 3.2.57 と 5.3 で同じ）: スクリプトは**その場で exit 1**（`set -e` の有無を問わず、
`rm … || true` の `||` でも拾えない。`bash -c` の中は 127）。EXIT trap の後始末の中なら**残りの後始末も
飛ぶ**ので、trap を張った後で代入する変数（代入の前に死ぬと空のまま後始末が走る）は
`[[ -n "${x:-}" ]] &&` を前に置く（`release.sh` の `promote_cleanup` の形）。

**番犬**: `shell_scripts.rs` の `rmの引数で空になると広い場所を指す変数はvar_qで止める` が
**リポジトリ全体の `.sh`** を #1924 と同じ字句解析で読み、rm（`command rm` / `/bin/rm` / 前置の代入を含む）の
引数を file:line で名指す。名指すのは**空になると行き先が広がる展開**だけ（過大にも過小にも申告しない）:

- 展開だけでできたパスの 1 段（`"$d/x"` → `/x`・`"/tmp/$n"` → `/tmp/`・`"$d/"` → `/`）
- 展開の直後の glob（`"$p"*` → `*`・`"$d"/hang-*` → `/hang-*`）
- 空にならない展開は数えない: `${v:?}`・字面で空でない既定値の `${v:-/tmp}`・`$$` / `$#` / `$?` /
  `${#v}` / `$(( … ))`。コロン無しの `${v-x}` / `${v?}`・`${v:+…}`・既定値が展開の `${v:-$w}`・
  `$( … )` / `` ` … ` `` は空になりうるので数える

名指さないもの: 展開だけの引数（`"$f"` / `"${files[@]}"`）・字の混じった段・リダイレクトの行き先
（`2>"$d/err"`）・`echo` の文字列・コメント。`trap '…' EXIT` / `tako_exit_trap '…'` に渡した後始末の
文字列は読み直して中の rm も見る。テストが書き出す偽の CLI のようなヒアドキュメントの本文は別スクリプト
なので読まない。`find … -delete` / `xargs rm` も対象外。監査して確かめた箇所だけ、その行か直前の行に
`# tako:rm-var-ok <理由>` で外せる（理由の無い宣言は無効）。

#2306 の棚卸しは 67 本・103 行で 117 か所（例外宣言 0。ヒアドキュメントの本文の 4 行も同じ形へ直した）。
テスト以外は夜間の mod の検査 `check-claude-mod.sh`・`measure-footprint-2011.sh`・収録の
`promo/lib.sh` / `record-explainer.sh`（`promo_make_demo_home` は `$PROMO_DEMO` が空なら `/home` と
`/bin` を消す形だった）。`release.sh` の 4 か所は展開だけの引数（空でも何も消さない）で番犬は求めないが、
Issue の名指しどおり `${var:?}` にした。PowerShell の `Remove-Item` は 5 か所とも `-LiteralPath $x`
だけで、空なら引数の束縛で止まる（同型 0）。

## 検証スクリプトの器はソケットファイルまで消す（Issue #2399）

tmux（3.6b で実測）は `kill-server` で落としても、最後のセッションが閉じて**自分で抜けても**
`$TMUX_TMPDIR/tmux-<uid>/<名前>` のソケットファイルを残す。`kill-server` だけの後片付けは走るたびに
1 個ずつためる（Rust のテストの側は #2393 の節 = `tmux_backend::kill_server`）。検証スクリプトは
1 実装 `scripts/lib/tmux-socket.sh` の `tmux_socket_kill <名前>...` で器とファイルを一緒に片付ける:

```bash
REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
. "$REPO_ROOT/scripts/lib/tmux-socket.sh"     # trap より前に読む（途中で落ちても関数がある）
cleanup() { stop_isolated_gui "$PID"; tmux_socket_kill "$SOCKET"; rm -rf "${TMP:?}"; }
trap cleanup EXIT
```

- 空の名前は何もしない（器を起こす前に後片付けが走った = 正常）。`tako`（本番の器）・`default`・
  `/` を含む名前は触らずに stderr へ 1 行
- ファイルを消すのは「落とせた（0）」か「もう居ない（`no server running`）」のときだけ。繋げない
  （`Permission denied`・版の食い違い）なら器が生きているかもしれないので**残す**（消すと名前で
  辿れない器になり、`tako tmux cleanup --servers` からも見えなくなる）
- tmux は `REAL_TMUX`（PATH を偽の tmux へ差し替えたスクリプトが本物を握る変数）→ `tmux` の順。常に 0 を返す

**番犬**: `shell_scripts.rs` の `器を起こすスクリプトはソケットファイルまで消す`。**器を起こす印**
（`TAKO_PERSIST=<真>` を GUI へ渡す / `tmux -L … new-session`）のある `.sh` だけを見て、
`tmux -L <器> … kill-server`（`"$REAL_TMUX"` / 条件 / ループ / `trap` の文字列 / `$( … )` の中も）を
file:line で名指す。後ろ 3 コマンド以内でソケットの置き場（`tmux-$(id -u)`）か器の名前の変数を使う rm が
あれば通す（#2350 / #2367 の自前の形）。起こすのにどこでも落とさないファイルも名指す。監査して
確かめた箇所だけ、その行か直前の行に `# tako:tmux-socket-ok <理由>` で外せる。
印の無いスクリプトは見ない: 隔離 GUI は `TAKO_PERSIST` を渡さなければ器を作らない
（`TAKO_ISOLATED` の既定 = `TAKO_PERSIST=0`・#1979）ので、その `kill-server` は空振りの念押し。
1 実装の振る舞い（消す / 残すの分かれ目・本物の tmux での trap の経路）は
`crates/tako-control/tests/issue2399_tmux_socket_kill.rs`（本物の tmux の 2 本は #2106 の門を通す）。

#2399 の棚卸し（`kill-server` を含む `.sh` は 136 本）: 器を起こすのは 40 本。そのうち 32 本・47 か所が
ファイルを残す形だった（27 本は後片付けの trap ごと残す・5 本は途中の腕の切り替えだけで、最後は自前の rm が
消していた）。残骸として見えていたのは `tako tmux cleanup --servers` が拾わない名前の `t2009-*`
（`test-preview-memory-2009.sh`）・`t2020-*`（`test-sessions-write-2020.sh`）だけで、`tako-*` の名前
（`tako-fp-*` = `measure-footprint-2011.sh` ほか）は製品の掃除が後から消していたので隠れていた。
`nightly-footprint-watch.sh` は器を起こさない（子の `measure-footprint-2011.sh` が起こす）ので番犬の
対象外だが、子を KILL したときの保険の `kill-server` も同じ 1 実装へ寄せた。残りの 96 本は印が無い。

## `.app` の差し替えは置き場のパスを空けない（Issue #1042）

**`/Applications/tako.app` を差し替えるときに、そのパスが空になる瞬間を作ってはいけない。**

Dock のピン留めは `.app` への **file URL ブックマーク**（`com.apple.dock` の
`persistent-apps[].tile-data.book`）で持たれ、CNID（inode）を優先して解決する。
「退避 → 新規コピー → 退避先を削除」にすると、置き場が空いた瞬間に追跡側は
「アプリが退避先へ移動した」としか読めず参照をそちらへ書き直し、最後の削除で
その実体が消えてピンが外れる（#1042 で実測確定）。

- 差し替えは **`tako_core::platform::bundle_install::replace_bundle_in_place` を通す**。
  自前で `rename` / `rm -rf` → `cp -R` を書かない
- 手段は 3 段: `Contents/` だけを `RENAME_SWAP`（`.app` の inode ごと不変 = 最良）→
  バンドルごと `RENAME_SWAP` → 退避 → 設置（swap が使えない環境のみ。警告を出す）
- シェル側は写し（`scripts/lib/bundle-install.sh` の `install_bundle_in_place`）。
  検証は `bash scripts/test-bundle-install.sh`
- 番犬は `crates/tako-control/tests/bundle_install_watchdog.rs`（Rust 側・シェル側の
  両方が旧手順へ戻っていないことを file 単位で検査する）
- A/B は `TAKO_1042_LEGACY=1`（修正前の手順をそのまま再現する。計測専用）

## テストの書き先は本番の外（Issue #944 / #1030 / #1022 / #1123）

**`cargo test` は、ユーザーの data dir にもホーム配下の設定にも 1 バイトも書かない。**
`TAKO_DATA_DIR` を渡し忘れた `cargo test --workspace` が本番へ書いていた実測（修正前）:
`<data_dir>` に 20 ファイル（`perf.log` / `persist.log` / `sessions.yaml` /
`task_checkpoints.yaml` / `shell-integration/` / `*-backend.conf`）、data dir の**外**に
`~/.claude.json`・`~/.claude/backups/`・`~/.codex/config.toml`・
`~/.gemini/antigravity-cli/settings.json`・`~/.cache/powershell/`。
診断ログには偽の「メインスレッド専有」が 643 行、`~/.claude.json` にはテスト用 cwd の
事前信頼が数千件積もっていた。

塞ぐのは**書く側ではなく「置き場を決める側」**。3 つの型を使い分ける。

- **data dir 配下 → `tako_core::paths::data_dir()` が実行時に倒す**（1 か所で全部）。
  `cfg(test)` は**クレートを跨がない**（`tako-control` のテストから呼ばれた
  `tako-core::shell_integration::install` は素通りする / 統合テストから見た lib も
  非テストビルド）ので、テストプロセスかどうかを**実行時に**判定する
  （`paths::is_test_process`。`current_exe()` が `deps/<名前>-<hash>` にある**か**、
  **製品の入口を通っていない**か。後者は下の「判定から外れたら安全側へ倒す」）。
  **明示の `TAKO_DATA_DIR` は常に優先**する
- **ホーム配下の外部エージェント設定 → `orchestrator::agent_config_home()`**（`cfg(test)` で
  隔離）。`home_dir()` 自体は倒さない（表示・比較のテストが壊れる）。
  `CLAUDE_CONFIG_DIR` もテストでは**読まない**（テストプロセスの env は本番を指している）
- **外部 CLI の起動 → テストビルドでは起こさない**。`claude agents --json` は claude 本体が
  `~/.claude.json` を書き戻して `~/.claude/backups/` を積むので、単体テストからは起こさない
  （実 CLI を通す検証は統合テスト側 = 非テストビルドの lib を束ねる方が担う）。
  テストが `pwsh` 等を起こすときは `XDG_CACHE_HOME` / `LOCALAPPDATA` を一時 dir へ向ける
- **エージェント CLI への問い合わせは `tako_control::agent_probe` の門番を通す**（#1261）。
  tako が 1 バイトも書かなくても、実 CLI は**起動しただけで自分のホームを作る**（空 HOME の実測:
  agy = `~/.gemini` 32 ファイル / codex = `~/.codex/tmp/arg0/…/.lock` / claude = `~/.claude.json`）。
  判定は実行時（`paths::is_test_process`）で、#586 のコンソール窓抑止も門番が当てる。
  **待ちは上限つきの `agent_probe::output_with_timeout` / `output_within`**（#1503 / #2942 / #2951。打ち切ったら
  孫まで止めて知らせる）。上限なしの `agent_probe::run` は A/B の旧経路の腕（`if …legacy() {`）だけが使い、
  腕の外の呼び手は番犬 `issue2951_agent_probe_unbounded_watchdog` が file:line で名指す

- 番犬は `tako_control::test_write_isolation`（lib の**単体**テスト。`cfg(test)` の隔離を
  見るので統合テストには置けない）。**空の `HOME` で子プロセスを起こし、そこに
  ファイルが 1 つも出来ないこと**を実測する（「隔離したフラグが立った」では見ない）
- A/B は `TAKO_944_LEGACY=1`。同じ子が本番相当の場所へ書くことを番犬自身が確かめるので、
  **検査に検出力があること**もテストで固定されている
- 新しい永続ファイルを足したら、番犬の子（`子プロセス_本番相当の書き込みを一通り行う`）へ
  その書き込みを 1 行足す
- **実 claude を使う e2e（`#[ignore]` の手動実行専用）は例外**: worker を既定 config dir で
  走らせる必要があるので事前信頼は**実ファイル**（`~/.claude/.claude.json`）へ書く
  （倒すと実 claude が信頼を読めず e2e が成立しない）。代わりに `Drop` で
  `remove_e2e_trust_entry(&<信頼した cwd>)` を呼んで**自分の分を消す**（#612 / #577 / #1022）。
  `#[ignore]` なので CI は本体を走らせない = 番犬
  `crates/tako-control/tests/e2e_trust_cleanup_watchdog.rs`（`impl Drop for E2e…Guard` を
  走査して後始末の欠落を名指しする）だけが再発を止める
- **過去の残骸は自動で消さない**。`bash scripts/clean-trust-residue.sh`（既定 dry-run。
  実削除は `--apply` で、元ファイルは `.residue-backup.<epoch>` へ退避）が一覧を出すので、
  消すかどうかはユーザーが決める。判定は「一時ディレクトリの下 **かつ** tako のテスト名」の
  両方を満たすものだけで、名前が一致しないものは「要確認」として消さずに並べる
  （モックテスト `scripts/test-clean-trust-residue.sh` が偽の HOME で実プロジェクトの
  巻き添えを落とす。CI の macOS ジョブで走る。docs だけの PR では skip = #2084）
- **PWA の e2e（Playwright）も同じ**（#1749）。スクショは `web/tako-remote/e2e/support.js` の
  `evidencePath('<名前>.png')` を通し、既定は Playwright の outputDir（`test-results/`）。
  spec の側で `process.env.HOME` / `homedir()` / `Desktop` を組み立てない（修正前は
  `npm run e2e` だけでホームへ PNG 80 枚）。リポの外へ残すのは実行する人が
  `TAKO_EVIDENCE_DIR` を渡したときだけ。番犬は
  `crates/tako-control/tests/issue1749_pwa_e2e_output_watchdog.rs`

### 判定から外れたら安全側へ倒す（Issue #1811）

**本番の置き場へ届くのは、製品の入口を通ったプロセスだけ。**
テスト判定が「実行ファイルが `deps/` にあるか」の 1 つだけだった頃は、置き場を変えるだけで
偽になった。計測のためにテストバイナリを `/tmp` へコピーして走らせた worker が、本番の
`recent.json` を上書きし（復元元なし）・`shell-integration/cli-dir` を空にし・
実 agy / codex / claude を実 HOME で起動した（修正前の実測: 一時 HOME を本番に見立てると
17 ファイル）。

- **製品の `main`（`tako-app` / `tako`）は 1 文目で `tako_core::paths::mark_product_process()`
  を呼ぶ**。`is_test_process()` は「`deps/` にある」**または**「この宣言が無い」で真になるので、
  libtest のハーネス（製品の `main` を通らない）は、コピー・改名・別ランナーの置き場の
  どれでもテスト扱いのまま残る。安全側へ倒した回は stderr へ 1 回だけ
  `…（Issue #1811）` と知らせる（実行ファイルは名前だけ出す）
- `deps/` の中では宣言してもテストのまま（テストが製品の入口を呼んで「製品に化ける」経路を作らない）。
  規則は `paths::judge_test_process` の 1 実装で、`data_dir()` / `agent_config_home()` /
  `agent_probe::blocked()` / シェル履歴の隔離はすべてここを通る = 1 か所で全部に効く
- **1 文目でなければならない**: `is_verification_process()` は判定を `OnceLock` に覚えるので、
  宣言より前に判定を配ると製品がテスト扱いのまま固まる（debug ビルドは宣言側の
  `debug_assert!` で落ちる）
- **実行ファイルの入口を足したら分類する**: 配布物に入る製品なら 1 文目で宣言、検証・テスト用
  （`examples/mcp_host.rs` / `src/bin/tako-lsp-fake.rs`）なら宣言せず、番犬の `NOT_PRODUCT` へ
  理由つきで載せる。宣言しない入口は `TAKO_DATA_DIR` を渡さない限り一時 dir を使う
- 番犬は 3 段: `crates/tako-control/tests/issue1811_product_entry_watchdog.rs`（1 文目にあること /
  製品の入口以外が宣言していないこと / 入口が全部分類されていること）、
  `tako_control::test_write_isolation` の `depsの外へ置いたテストバイナリも…`（このテストバイナリを
  一時 dir へ**同じ名前 / 改名**で置き直し、空の HOME へ 1 つも書かないことを実測）、
  `crates/tako-cli/tests/issue1811_product_not_test.rs`（ビルドした製品の `tako` が一時 HOME で
  本番相当の置き場を解決する = 逆向きの誤判定が無い）。A/B は `TAKO_1811_LEGACY=1`
  （置き場だけで決める修正前の判定。同じ子が `recent.json` / `cli-dir` / `~/.claude` 系を書く）
- それでも**テストバイナリを `deps/` の外へ持ち出して走らせない**のが既定の作法
  （計測は `cargo test` か `target/<profile>/deps/` の正規の置き場から、`TAKO_DATA_DIR` と
  一時 HOME を付けて走らせる）。この節の規則は、作法を外した回に本番を守る最後の柵

### 使い捨ての置き場は作った経路が消す（Issue #1296）

**`<TMPDIR>/<名前>-<pid>` を作る経路は、消す経路も同じ場所で持つ。**
#944 / #1253 の隔離は「本番の外へ倒す」までで止まっていて、macOS の `TMPDIR`
（`/var/folders/…/T/`）は**再起動でも消えない**ため `cargo test` 1 回につき 1 dir が
積もっていた（実測 2026-09-11: `tako-test-data-*` 2,188 件 + `tako-agent-config-*` 784 件）。

- 後始末は 2 段構え: `tako_core::test_residue::arm_self_cleanup`（unix の `libc::atexit` =
  正常終了と `std::process::exit` の両方で走る）+ `sweep_stale_on_start`
  （SIGKILL / abort で 1 が走らなかった回を、次のテストプロセスが回収する）
- **Windows の `std::process::exit` は `ExitProcess` を直接呼び、CRT の `atexit` を飛ばす**（#1581）。
  libtest は 1 本でも落ちると `process::exit(101)` で終わるので、`atexit` だけでは失敗した回の置き場が
  全部残る（Windows CI の実測: 一巡の子が 1 本落ちた回に 3 種とも残り、子の `atexit` は 1 度も呼ばれていない）。
  `arm_self_cleanup` は Windows で TLS コールバック（`.CRT$XLM` の `DLL_PROCESS_DETACH`）からも同じ後始末を
  呼ぶ。**終了時の後始末を足すなら `atexit` だけに頼らない**（Windows では `main` から戻る経路でしか走らない）。
  番犬は一巡の番犬 `test_residue::tests::テストを一巡してもtmpdirに残骸が残らない`（注入で失敗の経路を
  毎回通す）。A/B は `TAKO_1581_LEGACY=1`（Windows では 3 種とも残る / macOS は変わらない）
- **消してよいのは自分の pid のものと、pid が生きていないものだけ**。名前の一致で
  消すと**並行して走る別 worker の `cargo test`** を巻き込む（#625 の事故クラス）。
  pid は再利用されるので、生きていても「dir の作成時刻より後に始まったプロセス」は
  `reused_pid` として**見送る**（判定は `test_residue::judge` の 1 実装）
- **生死を引く材料そのものが採れなかった回は 1 件も消さない**（#1597。上の
  「材料が採れなかった回は『不在』ではない」）
- 過去の残骸は自動では消さない口も用意する: `tako test-residue`（既定 dry-run・
  `--apply` で実削除。MCP は `tako_test_residue`）。`clean-trust-residue.sh` と同じ作法
- 番犬は `crates/tako-control/tests/test_residue_watchdog.rs`（`paths.rs` の
  「作る経路」が `arm_self_cleanup` を持つか・接頭辞が `KINDS` に載っているか・
  判定を通さない `remove_dir_all` が増えていないか）と、
  `crates/tako-core/tests/test_data_residue.rs`（子プロセスを起こして**実際に
  dir が消えること / 生きている子の dir が残ること**を見る）の 2 段。A/B は `TAKO_1296_LEGACY=1`

### テスト本体の使い捨てはスコープで消える器で作る（Issue #1312）

#1296 が掃けるようにしたのは**置き場を決める側**（`paths.rs` / `orchestrator` の隔離先）だけで、
テストが個別に `temp_dir().join(…)` で作る使い捨ては射程の外だった
（実測 2026-09-11: `cargo test -p tako-core --lib` 1 回で 14 件残る）。

- **`tako_core::test_residue::ScratchDir::new("<タグ>")`** を使う。スコープを抜けた時点で
  消える（panic の巻き戻しでも `Drop` は走る）。同じタグで何度作っても別の dir になるので、
  並行するテストが同じ名前を取り合わない（#1313 / #1300 と同じ作法）
- **スコープが無いもの**（`OnceLock` に持つ器・子プロセスが使うキャッシュ）は
  `test_residue::process_scratch("<タグ>")`。同じタグなら同じ dir を返し、
  プロセス終了時に親ごと消える
- 置き場の親は `<TMPDIR>/tako-test-scratch-<pid>` の 1 つだけで、**#1296 の 2 段構えが
  そのまま効く**（`atexit` + 次回起動時の pid 回収 + `tako test-residue` から見える）。
  `KINDS` へ種別を足したら CLI / MCP の案内も足す（番犬 `種別はcliとmcpの案内に載っている`）
- 消す経路は `remove_scratch` の 1 本で、**一時ディレクトリ配下であることを確かめてから**消す
- **言語サーバを起こした e2e は、置き場を手放す前に止め終わりまで待つ**（#2555）。
  `LspManager::stop`（`tako lsp stop` と同じ口）は shutdown → exit を別スレッドへ渡して**待たずに返る**ので、
  テストの最後を `stop` で終えると、置き場の削除と偽サーバの `exit` の書き込みが競って置き場が消え残る
  （修正前は TMPDIR 直下の `tako-2035-*` が 263 個・`tako-2048-*` が 85 個。テストは緑のまま）。
  止めるだけなら `shutdown_all`（同期）、stop の経路を見るなら `stopped` を待つ。番犬は
  `crates/tako-control/tests/issue2555_lsp_stop_then_scope_end_watchdog.rs`（file:line で名指す）
- **置き場を作る補助は素の `PathBuf` を返さず、器（`ScratchDir`）を返す**（#2561）。素の `PathBuf` は
  後始末を呼び手に預けるので、呼び手が消さなければ `$TMPDIR` 直下に独自名で積もり、#1296 の回収にも
  `tako test-residue` にも載らない（修正前は MCP 設定のテストの `tako-mcp-test-*` が 957 個）。
  **子プロセスへ `HOME` を渡すテストは、呼び手が消していても器に置く**: 子が起こした実 agent CLI の孫
  （agy の更新器）が子の終了後に書き戻すと、消した後に作り直される（修正前は `tako-944-*` が 12 個）。
  `test_write_isolation` は子を自分のプロセスグループの頭で起こし、子を刈り取る前（`WNOWAIT`）に
  グループへ残った孫を止める（`output_reaping_group`）。**ソケットも同じ**（#2566）: 偽の受け口は
  器の下へ `bind` し、接続先と器を一緒に持つ型で返す（修正前は `tk2123-*.sock` が 333 個）。
  器の下は `$TMPDIR` 直下より深いので、`tako_core::ipc_socket::max_path_bytes` に収まるかを先に確かめる。
  **orchestrator の設定の置き場の `OnceLock` をテストの補助で初期化しない**（#2566）: `config_dir` は
  テストで必ず後始末つきの `tako-test-orchestrator-<pid>` へ倒すので、補助が先に自前の dir で
  初期化すると実行順しだいで後始末の無い dir が勝つ（修正前は `tako-dispatch-test-config-*` が 14 個）。
  番犬は `crates/tako-control/tests/issue2561_temp_dir_helper_watchdog.rs`（作って素の `PathBuf` / `String` を
  返す補助を、消さない呼び手か `HOME` を渡すファイルのとき、`get_or_init` の初期化子が後始末なしで
  `$TMPDIR` の下へ作るときに file:line で名指す）
- **`temp_dir()` の下が浅いことを assert の前提にしない**（#2847）。一巡の番犬（下）の子は
  `<TMPDIR>/tako-test-scratch-<pid>/…/t<n>` の深い TMPDIR で同じテストを回す。パス長で枝が変わる
  決め方（`ipc_socket::plan_with` の上限など）を器の下の実パスで確かめるなら、上限を引数で
  実パスの長さの前後に置いて両方の枝を固定する（修正前は `ipc_socket` の 1 本が子で毎回落ち、
  置き場 `tako1441-ptr-<pid>` を残していた。番犬は個々の成否で落とさないので CI は緑のまま見えない）
- 番犬は 2 段: `tako_core::test_residue` の
  `テストを一巡してもtmpdirに残骸が残らない`（**このテストバイナリをもう一度回して実際に数える**。
  個々のテストの成否では落とさず、残骸の件数だけを見る）と、
  `crates/tako-control/tests/test_residue_watchdog.rs` の静的検査。A/B は `TAKO_1312_LEGACY=1`
  （器を修正前 = 作りっぱなしへ戻す。実測 19 件が残る）
- **固定名の `temp_dir().join("x")` をテストに書かない**（#1666）。TMPDIR はマシンで 1 つなので、
  別の worktree の `cargo test` が同じテストを同じ名前で走らせると、一方の `remove_dir_all` が
  他方の fixture を消す（修正前は 2 プロセス同時で 5 回とも片方が落ちた）。名前を引数で受けて
  `temp_dir().join(引数)` する補助も同じ（呼び手は固定名を渡しがち）。作らない・消さないパスだけは
  同じ行か 1 行上の `// 固定名安全: <理由>` で通す。番犬は
  `crates/tako-control/tests/issue1666_fixed_temp_dir_watchdog.rs`（file:line で名指す）

### 長生きする子を残すテストは、パイプを読むテストと spawn を重ねない（Issue #1748）

**macOS では、同じテストバイナリの別スレッドが spawn した子へパイプが漏れる。**
std は `Stdio::piped()` のパイプを `pipe()` → `FD_CLOEXEC` の 2 手で作る（原子的に作る
`pipe2` が macOS に無い）ので、その隙間に来た `posix_spawn` の子はそのパイプを
CLOEXEC 無しで受け継ぎ、exec 後も握る。漏れた先が長生きすると、読む側は EOF を見ない。

- 実測（Rust 1.95.0 / macOS）: 並行 spawn 3 スレッドの下で子を 3000 回起こすと 8 回、
  余計なパイプ fd を受け継いだ（並行 spawn なしでは 0 回）。ETXTBSY は起きない
  （書き込み用に開いたままのスクリプトを exec しても通る）
- #1748 の実物: autorename の上限テストが stdout を握ったまま **30 秒眠る孫**をわざと残し、
  兄弟テストの stdout の書き込み側がそこへ漏れると、兄弟は `READ_GRACE`（10 秒）で
  `Failed` へ落ちた（`run_claude_with(..).is_some()` が偽）。再現の手順と回数は #1748 を閉じた PR の本文
- **直し方は「起こす瞬間を重ねない」**: 漏れる相手と漏らす側を同じ `Mutex` で直列にする
  （`autorename::tests::fake_claude_lock`）。待ち時間を延ばす・再試行する、は窓を狭めるだけ
- **眠る孫を残すなら pid を残させて止める**（`StopGrandchild`）。止めないと孫は
  テストプロセスより長生きし、生まれた瞬間に受け継いだ fd（別モジュールのテストのパイプ）を握り続ける
- **結果を決めるのに要らない EOF を待たない**（#1705）: 直列化で塞げるのは同じモジュールの漏れ元だけで、
  別モジュールのテストの spawn からの漏れは残る。autorename の `spawn_claude` は非ゼロ終了でも stdout の
  EOF を `READ_GRACE` まで待ち、届かなければ `Failed` に化けて再試行が走らなかった（引数ログが 1 行 =
  #1705 の負荷の下の失敗と同じ形）。非ゼロ終了は終了コードだけで決める。再現は負荷ではなく、stdout を
  握る孫を偽 CLI 自身に残させて決定的に作る（`出力を握る孫が居ても非ゼロ終了なら再試行する側へ入る`）
- 番犬 `crates/tako-control/tests/issue1748_fake_claude_serial_watchdog.rs` が、
  偽 claude を起こす `#[test]` のロック欠落・後取り・孫の放置を `file:line` で落とす
- 同じ隙間は製品にもあるが、製品の条件では当たらなかった（隔離 GUI で 3000 回中 0 回）。
  製品で実際に漏れていたのは別の型（GUI が CLOEXEC 無しで開いた fd）で、次の節で塞いだ

### テストが打ち切る子は `exec` で置き換え、孫を作らない（Issue #2448）

**「返らない子」を `sh -c "…; sleep 600"` の形で作り、直接の子だけを kill する口
（`probe::output_with_timeout` / `command_output_with_timeout` / `Child::kill`）で打ち切らないこと。**
macOS の `/bin/sh`（bash 3.2）は並びの最後のコマンドを exec せず子として起こすので、kill は sh に当たり、
`sleep` は親を失って（ppid 1・テストのプロセスグループのまま）眠り続ける。テストは緑のまま。

- 実物: `probe::tests::出力を少し出してから固まる子も…` が `printf %s partial; sleep 600` で 1 回に 1 本残し、
  一巡の番犬（下）の子でももう 1 回走るので `cargo test` 1 回で 2 本（10/28 の観測と同じ = 同じ pgid・
  数秒差）。Issue の見立てだった tmux の窓の `sleep 600`（`tmux_backend` の issue1857 / issue2367）は残らない:
  ペインは setsid で自分のグループを持ち、`TmuxTestGuard` の kill-server で終わる（実測）。PTY の子も
  端末が閉じた SIGHUP で終わる
- **書き方**: 眠る本体は `exec` で子そのものと置き換える（`printf %s x; exec sleep 600`）。1 文だけの
  `sh -c "sleep 600"` も bash の最適化に頼らず `exec` を書く。孫が要る形（rc が孫を起こす）を見るなら
  `probe::group_output_with_timeout` で起こしてグループごと畳むか、#1748 の `StopGrandchild` で止める
- **番犬**: `test_residue` の `テストを一巡してもtmpdirに残骸が残らない`（macOS）が、一巡の子を自分の
  プロセスグループで起こし、終わった後にグループへ残ったプロセスを数える。残っていればテスト一覧の
  二分探索で名指し、残ったものは自分の uid のものだけ pid 指定で止める。検出力は修正前の形で孫を残す注入
  （`注入_打ち切った子の孫を親を失った形で残す`、目印 `TAKO_2448_INJECT_ORPHAN`）を毎回名指せることで見る。
  見えるのは tako-core の lib のテストだけで、setsid する子（tmux / PTY）と別のグループの子は見えない
- Windows の `cmd /C "…& ping -n 600 …"` は `exec` が無く、`TerminateProcess` も孫に届かない。
  `probe` の打ち切りは #2462 から子を Job Object（境界 B30 の `KillScope`）へ入れて孫ごと畳むので、
  probe の口（`output_with_timeout` / `command_output_with_timeout` / `wait_with_timeout`）で打ち切る形は
  残らない（実測は `tako-core/tests/issue2462_probe_job_windows.rs`）。`Child::kill` を直に書くなら
  Windows で孫を作る子は `platform::job::KillScope::contain` で入れておき、`stop` してから kill する

## 長生きする子へ GUI の fd を渡さない（Issue #1768）

**fork + exec で起きる子は、fork の瞬間に GUI が CLOEXEC 無しで開いていた fd をすべて受け継ぐ。**
ペインの PTY の子（alacritty の PTY は `pre_exec` を持つ `Command` = fork + exec）と
`remote serve` の daemon がこれに当たる。修正前は、Metal のシェーダキャッシュ
（`com.apple.metal/…/functions*.data` / `.list`。Apple のフレームワークが開く）が
**全ペインの子の fd 4 / 5 に 100%** 入っていた（隔離 GUI 3000 / 3000・本番の tmux クライアント 23 本）。

- **掃除は `platform::fd_inherit::seal_inherited_fds()` の 1 実装を、fork 後・exec 前の子の中で
  走らせる**。自分の fd 3 以上のうち CLOEXEC が無いものへ `FD_CLOEXEC` を立てる（macOS は
  `proc_pidinfo(PROC_PIDLISTFDS)` で開いている fd だけを列挙する。fd 上限は起こし方で
  256〜13 万と桁で変わるので総当たりにしない）。本体は async-signal-safe（確保しない・
  ロックを取らない）に保つ
- **自前の `pre_exec` を書くなら、その中で呼ぶ**（境界 B5 の `tako_control::platform::process::configure_daemon_child`。#2860 で `remote.rs` から移した）
- **`pre_exec` を足せない起動（alacritty の PTY）は `fd_inherit::spawn_sealed(|| …)` で包む**。
  包んでいるあいだだけ `pthread_atfork` の子ハンドラが構え、そのスレッドが起こした fork の子で
  掃除を走らせる（ほかのスレッドの fork には効かない。親の fd は書き換えない）
- **親で掃いてから起こす形にしない**: 「掃いてから fork までに別スレッドが CLOEXEC 無しで
  開いた fd」が残る。macOS の std は `Stdio::piped()` のパイプを `pipe()` → `set_cloexec` の
  2 手で作るので、実測（隔離 GUI・GitLog の並行負荷・3000 回）で親で掃く版は Metal の漏れを
  塞いだが、**GUI が相方を握るパイプが 1 回入った**
- **close ではなく CLOEXEC**: fork 後の子で閉じると、std が exec の失敗を親へ返す error pipe まで
  閉じ、失敗が成功に化ける
- tako は子へ fd を意図して渡していない（`Stdio::from(fd)` は std が子の中で 0 / 1 / 2 へ
  dup2 するので掃除と衝突しない）。fd 3 以上を子へ渡す機能を足すなら、この規約と衝突するので
  先に設計を相談する
- **Windows は掃かない**（`fd_inherit::seals` が偽）。ConPTY は `CreateProcessW` に
  `bInheritHandles = FALSE` を渡し、Windows のハンドルは既定で継承されない
- 挙動は `tako-core/tests/pty_fd_inherit.rs`（実 PTY）と `remote.rs` の単体テスト（daemon）、
  構造は番犬 `crates/tako-control/tests/issue1768_fd_inherit_watchdog.rs` が見る
  （PTY の起動口と `pre_exec` の掃除の欠落・本体の確保を `file:line` で落とす）。
  製品での実測は `scripts/test-pty-fd-leak-1768.sh`（隔離 GUI。CI には載せない）
- **子の中で fd が開いているかをシェルで調べるなら `fd_inherit::inherited_probe_script` を通す**
  （#1807）。`{ : >&N; } 2>/dev/null` のように**組み込みで**リダイレクトを試すと、bash
  （macOS の `/bin/sh`）は `>&N` の前に元の fd 2 / 1 を **10 以上の空き番号**へ退避するので、
  N が閉じていても 10 / 11 を「開いている」と読む。テストが開いた fd がたまたま 10 / 11 に
  当たった回だけ落ち、無関係な PR の CI を赤にしていた（実測: 開く番号を固定すると 10 / 11 で
  100%・3〜9 と 12〜20 で 0%）。片は外部コマンドの fork 子で `>&N` を試す
  （fork 子のリダイレクトは戻さないので退避が起きない）。片そのものは
  `fd_inherit` の単体テストが、閉じた 10 / 11 を挟む形で見る

## Unix ソケットの half-close の EOF を待ち続けない（Issue #2209）

**macOS では、相手の `shutdown(SHUT_WR)` の起こしを読み手が取りこぼし、相手が完全に閉じるまで
read が戻らないことがある。** XNU の `soreceive` は、データの無い read が眠る直前に `uipc_rcvd`
（Unix ストリームは `PR_WANTRCVD`）でソケットのロックを一度手放す（相手とアドレスの順に取り直す）。
その窓に `unp_shutdown` が来ると `SS_CANTRCVMORE` は立つが起こしは空振りし、読み手はそれを見直さずに
`sbwait` へ入る。完全に閉じる側（`unp_disconnect`）は `UNP_DONTDISCONNECT` で窓の終わりを待つので取りこぼさない。

- 実測（macOS 26）: 素の socketpair で 60 秒・約 252 万往復のうち 6 回、実物の `IpcServer` で
  46.7 万往復目に 1 回。止まっていたのは `tako-ipc-conn` の `read_line` → `__recvfrom`。
  クライアントが完全に閉じると 0 ms で起きる
- 「half-close して相手の EOF を待つ」テストは、取りこぼした回にサーバーと待ち合い、予算を使い切って
  落ちる（#2209 の CI で 120 秒。#2129 のローカルの 30 秒超えも同じ形）。**予算を延ばしても直らない**
- **直し方は「EOF の待ちを短く区切り、来なければ完全に閉じて起こす」**。閉じた後の後始末は別の手段で
  見届ける（`ipc::tests::closed_roundtrip` の `EOF_KICK_AFTER` → fd の数）
- **half-close の後の順序を作る待ち（FIN の先着を覗く = #2161）も同じく区切る**（#2213）。完全に閉じた
  接続では順序を作れないので、区切りまでに来なければ完全に閉じて起こし、**新しい接続で往復をやり直す**
  （区切りは倍々 = 負荷で遅いだけなら次で間に合う。`ipc::tests::fin_first_roundtrip`）
- 製品の CLI は応答を読んだら完全に閉じるので当たらない。**製品に half-close して相手の EOF を待つ形を作らない**
- 番犬 `ipc::tests::issue2209_サーバーがhalf_closeの起こしを取りこぼしても往復の後始末が戻る`。
  A/B は `TAKO_2209_LEGACY=1`（注入 `TAKO_2209_INJECT_LOST_WAKEUP=<k>` と併せて 120 秒で落ちる）
- 番犬 `ipc::tests::issue2213_finの先着を待つ往復で起こしを取りこぼしてもやり直して順序を作る`。
  A/B は `TAKO_2213_LEGACY=1`（FIN を予算いっぱい待ち、120 秒で落ちる）

## ゲートを足す変更は、そのゲートを通る隔離テストも同じコミットで直す（Issue #1452 / #1493）

**認可・所有者・呼び出し元を見るゲートを足したら、そのゲートを通る実経路テストを
全部洗い出して同じコミットで直す。** #1452 は `POST /api/admin/pair/approve` に
「呼び出し元が tako-app か」のゲートを足し、隔離テストのための逃し口
`TAKO_REMOTE_TRUSTED_ADMIN_NAMES` を同時に用意して既存 2 本へ宣言を入れたが、
**同じ日に着地したばかりの `scripts/test-remote-fs-1451.sh` だけが漏れた**。
承認が 403 `upgrade_requires_gui` で通らなくなり、端末が登録されないまま
**OK=18 NG=55** で 1 週間走り続けた（#1493）。
落ちているのがテストの前提なのか製品の回帰なのかは、後から見ると誰にも分からない。

### 書くときの決まり

- 洗い出しは経路の具体形で引く（`grep -l '/api/admin/pair/approve' scripts/*.sh`）。
  **同じ PR でゲートと一緒に直す**（後追いの Issue にしない）
- ゲートが 1 つとは限らない。#1452 は承認の呼び出し元ゲートと同時に
  `request_pairing` の**降格の扱い**も変えていた（現より弱い role の要求は保留を作らない）。
  役割を下げるのは `POST /api/admin/devices/role` が現行の契約で、
  「`POST /api/pair` + 承認」は上げる向きにしか効かない
- 逃し口（`TAKO_REMOTE_TRUSTED_ADMIN_NAMES` / #841 の `TAKO_REMOTE_TRUSTED_PEER_NAMES`）は
  **隔離テストの中だけ**。本番の経路（リリース・セットアップ・製品コード）へ置くと、
  名前を知っている誰にでもゲートが開く
- 隔離テスト側は「撃ったこと」ではなく**「据わったこと」を確かめてから先へ進む**。
  role が外れたまま進むと以降の全項目が 403 で落ち、真因が数十件の NG に埋もれる

### 機械強制

`crates/tako-control/tests/issue1493_admin_gate_script_watchdog.rs`。経路表
（`remote_role::ROLE_ROUTES` の `grants_upgrade`）を叩く `scripts/*.sh` が逃し口を
宣言しているか・逃し口がテストの外へ出ていないかを **file:line で名指し**する。
経路表が正本なので、昇格できる経路が増えたら検査対象も自動で増える。

## 実 tmux の e2e は器をプロセスごとに分ける（Issue #1300）

**`-L` に渡す器の名前に固定名を使わない**（`tmux_e2e::socket_for("<Issue 番号>")` が
pid を足す）。同じ機で `cargo test --workspace` が 2 本走ると、固定名は同じサーバーの
同じセッション名を取り合って `duplicate session` で即死し、後始末の
`kill-session -t <固定名>` は**相手のセッションを横から消す**（worktree を分けた worker が
並ぶこの機では日常的に起こる）。

**器を叩いた失敗を素の `assert!(status.success(), "…が失敗した")` で落とさない**。
`crates/tako-control/tests/common/tmux_e2e.rs` の `new_session` / `send_keys` を通せば、
stderr・そのソケットのセッション一覧・PTY / ソケット / サーバー数・load が付いた 1 枚の
診断になる（#1300 の観測は理由が 1 ビットも残らず、枯渇か否かの切り分けに測り直しが
1 往復要った。実測の答えは PTY 103/511 = **枯渇ではなく名前の取り合い**）。
番犬は `crates/tako-control/tests/tmux_e2e_watchdog.rs`、A/B は `TAKO_1300_LEGACY=1`。

**器を畳むのは「このプロセスの誰も借りていない」が確定したときだけ（Issue #1866）**。
器はプロセスごとで、同じバイナリのテストが参照カウントで共有する。借りる側は
`tmux new-session` を叩く**前に**数に入り、返す側は「減らす → 0 か見る → `kill-server` →
ソケットの除去」を**同じロックの中で**行う（`tmux_e2e::new_session` / `release_session`）。
旧実装は「返ってから数に入る」「減らしてから別に 0 か見る」だったので、3 本目の
`new-session` の最中に先の 2 本が返ると、最後に返った側が**起動中の隣の器ごと**畳み、
3 本目が `error connecting to …/tako-e2e-1259-<pid> (No such file or directory)` で落ちた
（全体テストで毎回別の 1 本。`new-session` の返りを遅らせる注入で main は 1/1・同じ数え方の旧アームは 3/3 で再現。
消したのは他の worker ではなく**同じプロセスの後始末**だった）。
**テストが自前で `kill-server` / ソケットの除去をしない**（隣のテストの器を消す）。
番犬は同じ `tmux_e2e_watchdog.rs`（1 実装の外で器を畳む行と、数に入る前に器を叩く行を
`file:line` で落とす）、振る舞いの固定と A/B（`TAKO_1866_LEGACY=1`）は
`crates/tako-control/tests/issue1866_tmux_e2e_refcount.rs`。

**テストの器の名前は残骸掃除が拾う形にし、`-f` で利用者の設定を外して起こす（Issue #1874 / #1918）**。
テストプロセスが途中で殺されると Drop が走らず器が残り、回収するのは名前で判定する掃除だけ:
tako-core の lib テストは `TmuxTestGuard`（`tmux_backend.rs` の `TEST_SOCKET_PREFIXES` =
`tako-coretest-` / `tk-coretest-`）、それ以外は `tako tmux cleanup --servers`（`tako-`）。
どちらも所有者を名前の pid（`-` 区切りで数字だけの区画）で見分けるので、名前は
`<接頭辞><用途>-<pid>` にする。`tako` で始まらない名前が要る検査（#1105）は `tk-coretest-` を使う。
**製品の掃除も `tk-coretest-` だけは名前の pid の生死で kill する**（#1918。
`tmux_cleanup::CORE_TEST_SHORT_PREFIX`）: `tk*` 全体を kill しないのは、単発検証で人や worker が
手で付ける名前（`tkrev0909` 等。#1192 の棚卸し）の数字が日付や Issue 番号でありうる = 名前の
数字の死を所有者の死と読めないため（#625 の事故クラス）。`tk-coretest-` はコードが
`std::process::id()` を 1 区画で埋める名前なので `tako-` と同じ約束が成り立つ。入れる前は、
途中で殺された器が次の tako-core の lib テストまで `owner_unknown` のまま残った。
接頭辞を `TEST_SOCKET_PREFIXES` に足すときは製品の掃除も kill できる名前にする（単体テストが見る）。
修正前の `tako-coretest1857-<pid>` / `ct1105-<pid>` は途中で殺すと `TmuxTestGuard` が拾わず、
`ct1105-` は製品の掃除でも `foreign` だった。固定名（`tako-e2e-571`）は製品の掃除が `571` を
所有 pid と読み違える。**テスト・セルフテストが自分で `new-session` を叩くときは
`-f tako_core::tmux::NO_USER_CONF`**（unix は `/dev/null`、Windows は `NUL`）を渡す
（無いと利用者の `~/.tmux.conf` を読む。読まれたら器の名前を記録する `.tmux.conf` を置いた
偽の HOME で修正前の main を走らせると、tmux_e2e 経由・dispatch・scrollback_capture などの器が
読んでいた）。tako-app のセルフテスト（`main.rs` の `mod self_test`。`cfg(test)` ではない）も
同じ規則で、#1918 の時点で `-f` なしが 6 か所あった（字面の `"new-session"` が 48 / 68 / 73 / 103、
ペインのシェルへ `tmux -L <器> new-session …` を**打ち込む**形が 1d / 61f。1d は固定名 `takoST` で、
並走する別のセルフテストの器を先頭の `kill-server` で落としうる形でもあったので pid 入りの名前へ
直した）。シェルへ打ち込む形も番犬が見る（文字列の中で `-L` と `new-session` の間に `-f` があるか）。
セルフテストが**そのインスタンスの backend のソケット**へ器を立てる 103（#772）と 61f は
`/dev/null` ではなく製品と同じ conf（`tmux_backend::ensure_conf()`）を渡す（そこで初めて起きた
サーバーを後続のペインも使う。`-f` はサーバーの起動時にしか読まれない）。
**psmux（Windows）も `-f` で利用者の設定を外せる**（#1918。CI の Windows ランナーで v3.3.7 /
v3.3.8 を実測）: `-f` があるとそのファイルだけを読み、既定の探索（`~/.psmux.conf` →
`~/.psmuxrc` → `~/.tmux.conf` → `~/.config/psmux/psmux.conf` の最初の 1 つ）も、既定の設定を
読み込んだ先読みサーバー（warm）の横取りもしない。値は `/dev/null` ではなく `NUL`:
読めないパスを渡すと v3.3.8 は `psmux: 1 config warning(s):` をクライアントの出力へ出して
`~/.psmux/config-warnings.log` へ残す（v3.3.7 は無言）。psmux の e2e は `Fixture::new_session` の
1 か所で渡す。番犬は `crates/tako-control/tests/issue1866_tmux_socket_name_watchdog.rs`
（外れた名前の定義行と `-f` の無い `new-session` の行を `file:line` で落とす。セルフテストの範囲を
拾えなくなったときも落ちる）。

**テストが器を落としたらソケットファイルまで消す（Issue #2393）**。tmux は `kill-server` の後も
`$TMUX_TMPDIR/tmux-<uid>/<名前>` のファイルを残すので、`kill-server` だけの後片付けは走るたびに
1 個ずつためる（#2393 の時点で `issue2350_terminal_queries`・`scrollback_capture`・
`remote_scrollback_e2e`・セルフテストの 1d / 48 / 68 / 73 が 1 回 1〜3 個ずつ残していた）。
落としたのと**同じブロックの後ろ**で `tako_core::tmux_backend::remove_socket_file(<器>)` を呼ぶか、
両方を行う 1 実装 `tako_core::tmux_backend::kill_server(<器>)` で落とす。後片付けは Drop に置き
（失敗の経路の巻き戻しでも走る）、ガードは器を起こす**前に**作る（起こす途中の失敗でも片付く）。
Drop の中では panic しない（二重 panic の abort で本来の失敗の理由が消える）。
用途の区画は数字だけにしない（`tako-2350-<pid>` は `2350` も所有 pid の候補に読まれ、その pid が
生きていると製品の掃除が保護側に倒れる。`tako-2350test-<pid>` の形にする）。
番犬は同じ `issue1866_tmux_socket_name_watchdog.rs` の `テストが落とした器はソケットファイルまで消す`
（器へ渡す `kill-server` ごとに見る。落とした直後に同じ器を起こし直す掃除と、psmux だけの器 =
`#![cfg(windows)]` のファイルと理由つきの表は数えない）。

## 実 tmux のテストは門を通して飛ばす（Issue #2106）

**「tmux が無いので飛ばす」を `eprintln!("skip: …"); return;` で直書きしない**。
cargo test は通ったテストの stderr を捨てるので、skip したかどうかはログに残らない。
CI の macOS ランナー（image `macos-26-arm64`）には tmux が無く、実 tmux の番犬
（#2095 の pane-died・#1857 の attach 専用・#2100 の conf 差し替え ほか）は **CI で 1 度も
走っていなかった**（#2106 の実測: 修正前の main の macOS ジョブで実 tmux の e2e 10 バイナリが
すべて finished in 0.00〜0.03s。手元の実 tmux では `trust_auto_accept_e2e` 8.47s・
`issue1259_*` 1.89s・`issue1447_*` 2.01s）。

- 入口は `tako_core::tmux_test_gate` の 1 実装: 器を通すテストは `container()`、本物の tmux
  （psmux の名前貸しではない）が要るテストは `real_tmux()`、ファイル固有の前提は
  `require(bool, 欠けた前提)` / `require_some(Option, …)`、前提が崩れたときの途中の skip
  （zsh が無い・先行サーバーを立てられない 等）は `skip(理由)`。形は
  `if !tako_core::tmux_test_gate::container() { return; }`
- **`TAKO_TEST_REQUIRE_TMUX=1` の下では skip が panic になる**。立てるのは CI の macOS ジョブ
  （`brew install tmux` の段の後ろの `cargo test --workspace`）だけ。tmux の無い手元の
  `cargo test` は env が無いので従来どおり skip で通る。Windows ジョブは立てない
  （本物の tmux が無い）。値は未設定・空・`0` だけが「許す」で、`true` 等の綴り違いは禁じる側
- **`TAKO_TEST_TMUX_LEDGER=<file>` の下では、門を通ったテストの名前（スレッド名 = テスト名）と
  門を呼んだ `file:line` を 1 行ずつ追記する**。CI は `scripts/ci-real-tmux-report.sh` で
  件数・ファイルごとの本数・テスト名をログへ出し、0 件（配線切れ）なら落とす。
  **数えるシェルは `LC_ALL=C` で `sort` / `uniq` する**: ランナーの既定（en_US.UTF-8）の照合順序では
  日本語のテスト名どうしが「等しい」扱いになり、初回の CI は `sort -u` が別のテストを潰して
  52 回 → 51 本と数えた（`issue1293_会話ログの上の…` と `issue1293_番号指定は…` が 1 本に）
- 手元で「tmux が無い」を作るときは PATH から外すだけでは足りない（`tmux_bin()` は既知の場所と
  ログインシェルまで探す）。`TAKO_TMUX_BIN=<実在しないパス>` で解決順の全段を塞ぐ
- 番犬は `crates/tako-control/tests/issue2106_real_tmux_gate_watchdog.rs`: ①門を通らない
  tmux の skip の直書き（`eprintln!` の文言が tmux と skip / スキップを言う）を `file:line` で
  落とす（Windows 専用・`#[ignore]`・セルフテストの 3 ファイルは件数つきの `KNOWN`）
  ②env の効き目（自分を子の役で起こし直し、必須の env + tmux 無しで落ちる / env 無しなら
  skip で通る / 台帳に名前が載る）③ci.yml の段の順と env・報告スクリプトの 0 件で落ちる形

## 偽 Messages API のカードの判定は claude の遅延読み込みの既定のまま測る（Issue #2986）

実物の claude を偽の Messages API（`scripts/lib/fake-messages-api.mjs`）へ向けて「tako の MCP が使えるか」を
測る実経路スクリプトは、「Show this card: {JSON}」→ 偽 API が `…tako_show_command` を呼ぶ → `CARD-DONE` で
判定する。claude 2.1 系（2.1.323 で実測）は**既定で MCP のツールを遅延読み込み（tool search）にし、要求の
`tools` に載せない**。#2986 の前の偽 API は `tools` だけを見ていたので、tako の MCP が繋がっていても
「呼べない」と判定し、修正後の腕は偽の赤・修正前の腕（呼べないはず）は偽の緑になっていた。

- **偽 API の側で吸収する**（本番の既定の経路のまま測る）。実測した形（`claude -p`・tako を名乗る偽 MCP 1 本）:
  1 回目の `tools` は `ToolSearch` と `DeferredToolPlaceholder`（`defer_loading: true`）だけで、MCP のツール名は
  role `system` の発話の「The following deferred tools are now available via ToolSearch.」に続く 1 行 1 名の
  一覧にだけ出る → 偽 API は一覧にだけ在れば `ToolSearch` を `select:<名前>` で呼ぶ → claude は
  `tool_result` に `tool_reference` を返し、次の要求の `tools` にそのツール（`defer_loading: true`）が載る →
  偽 API が呼ぶ → `CARD-DONE`。`ENABLE_TOOL_SEARCH=false` の claude は 1 回目から `tools` に載る（同じ判定で通る）
- **スクリプトで `ENABLE_TOOL_SEARCH` を切らない**（#2912 の個別の回避は寄せた）。切ると「一覧に載るか・
  ToolSearch で読み込めるか・読み込んだツールに権限の許可が効くか」という本番の経路を測れない
- **形を読めなかったら「呼べない」と分ける**: 偽 API は claude の形が変わった要求（遅延読み込みが効いているのに
  一覧の見出しか `ToolSearch` が無い・読み込ませても `tools` に載らない）の FAKE_LOG の `card_route` を
  `shape_unknown` にして `CARD-SHAPE-UNKNOWN` と答える。画面の上では「呼べない」と見分けがつかないので、
  カードを判定に使うスクリプトは `scripts/lib/fake-messages-api.sh` を source し、判定の節で
  `if msg="$(fake_api_card_shape_ok "$FAKE_LOG")"; then pass "$msg"; else fail "$msg"; fi` を通す
  （経路の内訳 `direct / search / tool_search / unavailable / shape_unknown` も 1 行で出る）
- **claude を上げたらまず `bash scripts/test-fake-api-tool-search-2986.sh` を回す**（GUI も tako も要らない・数秒。
  既定 / `ENABLE_TOOL_SEARCH=false` × tako の MCP あり / なしの 4 腕で経路と `CARD-DONE` を見る）
- codex の偽 Responses API（`fake-responses-api.mjs`）は別物（codex 0.154.0 は MCP のツールを `tools` の
  namespace で直に渡す = 遅延読み込みが無い）
- 番犬は `crates/tako-control/tests/issue2986_fake_api_tool_search_watchdog.rs`: ①実測の形の要求を偽 API へ直に
  送って経路を固定（既定 / 切った形 / MCP なし / 形の変化 4 通り）②共通の口の振る舞い ③カードを判定に使うのに
  `fake_api_card_shape_ok` を通らない `.sh` と、`ENABLE_TOOL_SEARCH` を書いた `.sh` を `file:line` で名指す

## 新しい worktree は PWA のビルドから始まる（Issue #1309 / #574）

`git worktree add` 直後のツリーには `web/tako-remote/dist/` が無い（`.gitignore` 対象）。
rust_embed（`remote.rs` の `PwaAssets`）がそれを**コンパイル時**に要求するので、
放っておくと `cargo build` が `#[derive(RustEmbed)] folder ... does not exist` →
`PwaAssets::get` 未定義で落ちる。

**手作業は要らない**: `crates/tako-control/build.rs` が `dist/index.html` の有無を見て、
無ければ `npm ci && npm run build` を走らせる。**既にある dist は触らない**ので、
ビルド済みのツリーでは所要も生成物も変わらない（CI は #574 で npm build 済みの状態で
ここへ来るため二重ビルドにならない）。共有ツリーから `dist/` をコピーする回避はもう不要。

npm が無い / npm が失敗した環境では**1 行目に手順が出て**止まるので、案内どおり
`scripts/build-pwa.sh` を実行する（PWA ビルドの正本。`build-app.sh` もこれを呼ぶ）。
手順を変えるときは `build.rs` の `pwa` モジュールと `build-pwa.sh` を**対で**直す
（build.rs 側が npm を直接起こすのは、Windows の開発機に bash があるとは限らないため）。

**`web/tako-remote/package-lock.json` は npm 10（CI の Node 22）と npm 11（Node 24 LTS）の
両方の `npm ci` で通る形に保つ**（#2930）。npm 11 の `npm ci` は、peer で入る包みの任意依存が
lock に無いと不一致（`EUSAGE` / `Missing: … from lock file`）として断り、npm 10 は見逃す
（実測: 11.6.0 はまだ通し、11.9.0 / 11.21.x は断る）。
以前は使っていない `geist`（Next.js 用のフォントローダー）が peer の `next` を連れてきて、
Node 24 の機械でだけ build.rs の自動ビルドごと `cargo build` が止まっていた（node_modules も
Next.js の分だけ膨らみ 247 MB あった。外して 60 MB）。フォントは実体を `public/fonts/` に
同梱しているので npm の依存には入れない（版と更新の手順は `THIRD-PARTY-NOTICES.md` の Geist の節）。
**peer に枠組み（Next.js 等）を要求する包みを PWA の依存に足さない**。CI の macOS ジョブが
「PWA をビルド」の直後に npm 11 の `npm ci --dry-run` で lock を検査する（node_modules に
触れない・数秒）。手元で確かめるなら `cd web/tako-remote && npx -y npm@11.21.1 ci --dry-run`
（版は CI と同じにする。`npm@11` だと手元の古い npm 11 で範囲を満たして素通りすることがある）。

## CI 完了の判定は待ちスクリプトを通す（Issue #1333 / #1313）

**PR の CI が終わったかどうかを自分で判定しない。`scripts/wait-pr-checks.sh <PR>` を使う。**
「`gh pr checks` に出ているチェックが全部 pending でなければ完了」という判定は、
**push 直後に Cloudflare Pages しか登録されていない瞬間**（macOS / Windows の job は
run 開始前なので checks にまだ現れない）に通ってしまう。実際に #1313 = PR #1328 が
CI 完了前に merge され（merge 04:24:10 / Windows 完了 04:48:24）、過去にも #1253 / #1282 で
同じ手順違反が起きている。**存在するチェックだけを見る判定は構造的に早すぎる**。

- 判定は「**期待する名前が全部そろって**、報告されているチェックが全部 completed」。
  さらに**同じ結論を 2 回連続で観測**するまで確定しない（GitHub API は replica 差で
  in_progress / completed が両方向に揺れて返る）。揺れたら 1 行出して観測をやり直す
- 期待する名前は **PR の head の** `.github/workflows/*.yml` のうち **pull_request で起動するものの job 名**
  から導く（ハードコードしない。`name:` が無い job は job id。#2883）。外部連携の
  `Cloudflare Pages` だけは導出できないので `wait-pr-checks.sh` の `EXTERNAL_CHECKS` が正。
  job を増やす・改名する・matrix を入れるときはここが追従するかを見る
- **待つ名前を実行した木から導かない**（#2883）。PR #2862 が windows-clippy を足した後、それより前の
  main から分かれた PR #2878 を共有ツリーから merge-pr.sh すると、その PR では走らない job を上限まで
  待ち続けた。head を読めない（gh で引けない・origin から取れない・head に workflow が無い）ときだけ
  実行した木に落ち、そのことを 1 行出す。**base にあって head に無い job がこの PR の CI で走っていなければ
  既定では緑にしない（6）**。古い head が新しい品質のゲートを通らないまま main に入るからで、案内は
  「取り込んで回し直す」と「`TAKO_WAIT_PR_CHECKS_SET=head` を付けて head の集合で判定する」の 2 つ。
  CI に job を足した直後は、それより前に分かれた PR がこの 6 で止まるのが正しい動き
- **`if:` で skip されたチェック（bucket = `skipping`）は完了・緑として数える**（#2084）。
  docs だけの PR では macOS / Windows の Rust ジョブが skip されるが、チェック名は登録されるので
  期待名の判定はそのまま揃う。結果には skip の本数を 1 行添える（仕組みは
  「docs だけの変更で Rust の重いジョブを skip する」節）
- merge は `scripts/merge-pr.sh <PR>`（待ち → 揃わなければ merge しない → squash +
  `--delete-branch`）。CONFLICTING / BEHIND / BLOCKED は待たずに理由を出して止まる。
  **worker も master もこの 1 実装を呼ぶ**（手順の記憶ではなく構造で守る）
- 終了コードは共通で **0 = 全部緑 / 1 = 失敗・拒否 / 2 = タイムアウト / 3 = 引数・gh のエラー /
  4 = base と衝突している / 5 = GitHub API に届かない / 6 = base にある job がこの PR の CI で走っていない**。`merge-pr.sh` の 0 は「**merge が成立している**」で、
  **すでに MERGED だった PR への再実行も 0**（#1430。望んだ終わり方に到達しているので
  後始末だけ確かめて終わる。merge されずに CLOSED なのは 1）
- **届かない = 赤ではない**（#1704）。9/24 に CI 全緑の PR #1669 / #1630 で `gh pr checks` が
  `error connecting to api.github.com` で 1 回落ち、待ちが 3 で終わって呼び手が「赤」と混同した。
  gh の呼び出しは `scripts/lib/gh-retry.sh` の 1 実装を通し、**stdout が空で stderr が接続エラーと
  読めるときだけ**（DNS・接続の拒否 / 切断・タイムアウト・502 / 503 / 504・GraphQL のタイムアウト）
  1, 2, 4, 8 秒あけて 5 回まで試す（計 15 秒。gh 自身の接続待ちは別）。それでも届かなければ
  `到達不能: GitHub API に届かない（…）` の 1 行で 5。認証切れ・存在しない PR（`Could not resolve to a
  PullRequest` は名前解決の失敗と取り違えない）・rate limit・空や壊れた応答はやり直さず従来どおり 3。
  やり直しは 1 回の観測の内側なので 2 回連続の確定はそのまま効く。`merge-pr.sh` は待ち側の 5 を
  「CI が揃っていない」と言わず、`gh pr merge` が接続エラーで落ちても **merge を呼び直さない**
  （成否の分からない書き込みを重ねない。打ち直せば MERGED の再実行は 0）。
  注入は `TAKO_GH_RETRY_ATTEMPTS` / `TAKO_GH_RETRY_BASE`、A/B は `TAKO_1704_LEGACY=1`
  （やり直さず 3 の腕。Test 36 がこの腕で 3 になることを固定している）
- **上限に達した = 失敗ではない**（#2047）。上限は「これ以上は待たない」であって CI の結論ではない
  （#2040 で macOS の CI が上限 2400 秒を 19 秒超え、緑なのに「merge してはいけない」と返った）。
  上限に達したら**最後にもう一度**状態を見て、全部そろって完了していれば緑 0 / 赤 1 を結論にする
  （確定は 2 回連続の観測のままなので、足す観測は最大 2 回・完了でないと分かった時点で 2）。
  既定の上限は 6600 秒 = **macOS の job 自身の `timeout-minutes: 90`** + 判定と runner 待ちの余裕
  （macOS の CI は 2026-10-16 に 36〜54 分。10/27 に PR の CI が重なって 60 分で 2 本打ち切られたので job の上限を 90 分へ・既定を 4800 → 6600 秒）。`--timeout` か `TAKO_WAIT_PR_CHECKS_TIMEOUT` で変える
  （`merge-pr.sh` にもそのまま届く）。**macOS の job の上限を伸ばすときは既定も伸ばす**
  （`test-wait-pr-checks.sh` の Test 35 が実物の `ci.yml` と比べて落とす）。A/B は `TAKO_2047_LEGACY=1`
  （上限で即 2・既定 2400 秒。Test 33 が「上限の直後の緑を 2 と誤判定する」を固定している）。
  既定の秒数・分数を文章に書いた所（`.agent/commands.md` の待ちの行・この節・`DEFAULT_TIMEOUT` の上のコメント・両スクリプトの `--help`）は、番犬 `issue2501_wait_timeout_docs_watchdog` が実値と突き合わせて行を名指しで落とす（#2501。docs だけの PR でも ubuntu で走る）
- **衝突しているあいだ CI の run は作られないので、待たずに 4 で終わる**（#1365）。base が進んで
  衝突すると GitHub は merge コミットを作れず **`pull_request` の run を作らない**ので、
  `gh pr checks` には外部連携の `Cloudflare Pages` だけが並び、macOS / Windows は永久に未登録のまま
  （#775 の PR #1359 で 3 回。症状から原因 = `mergeable=CONFLICTING` へ辿るのに時間を食った）。
  待ち側は**未登録が 1 本でも残っているあいだだけ** `gh pr view --json mergeable` を引き、
  衝突を **2 回連続**で観測したら名指しで案内して終わる（`UNKNOWN` = 計算中と空文字は待ちを続ける。
  `gh pr view` が取れなければ判定を省いて待ちは従来どおり）。判定・案内文・終了コードは
  `scripts/lib/pr-conflict.sh` の 1 実装で、**待ち側と `merge-pr.sh` の門が同じ言い方をする**。
  A/B は `TAKO_1365_LEGACY=1`（衝突を見ずにタイムアウトまで待つ腕）
- 検証は `bash scripts/test-wait-pr-checks.sh`（偽 gh + 偽リポジトリ。**CI の macOS ジョブで
  走る**。docs だけの PR では skip = #2084）。A/B は `TAKO_1333_LEGACY=1` = 修正前の判定をそのまま再現する腕で、
  Test 13 / 14 が「1 本だけで完了と返る」「揺れの 1 回目で確定する」を固定している。
  衝突（#1365）は Test 20〜23 が「待たずに 4」「legacy はタイムアウトまで待つ」
  「`UNKNOWN` は待ち続けて緑まで進む」「判定材料が無いときは従来どおり」を固定する。
  **assert が落ちたら直前の腕の手掛かりを CI のログへ出す**（#2690。実行ごとの出力・終了コード・
  開始と終了の時刻、偽 gh の 1 回ごとの呼ばれ方 = 時刻・終了コード・引数、応答ファイルの一覧。
  t39merge の間欠の 1 回は腕の出力が残らず原因を名指せなかった）。待ちは仮想の時計で進む（#3133）ので、
  手掛かりの時刻は「経過」より短い。確認用の注入は
  `TAKO_2690_INJECT=merge-rc|classify`（どちらも t39merge の 2 件が FAIL・終了コード 1）。
  **注入は「最初の 1 回」ではなく読ませる中身で当てる所を選び、当たったかも検査する**（#3181。`classify` は
  #2883 が足した「PR を引く口」の判定で先に使い切られ、11/11 から FAIL 0 のまま緑で終わっていた。今は
  使われないか 2 件が落ちなければ FAIL・知らない値は 1 で終わる）。**CI の macOS の runner の `bash` は同梱の 3.2**
  （Homebrew の bash が無い）なので、手元で CI と同じ形に回すときは PATH の先頭の `bash` を `/bin/bash` にする
- **緑を見た後に main が進んだら、取り込んで回し直す**。PR の CI が検査しているのは
  ブランチ head ではなく **merge 結果**（`actions/checkout` の既定が `refs/pull/<PR>/merge`。
  実測: PR #1337 の run が読んだ `progress.md` は 12442 bytes = ブランチ head の 11196 でも
  main 単独でもない union マージ後の値）だが、**その merge base は run が始まった時点で凍る**。
  別々に緑だった 2 本が組み合わさって壊れる事故はここを通り抜ける（#1343 = #1295 のテストに
  #1297 が足した `input_style` が無く、main が `cargo check --all-targets` で落ちた）。
  手順は `git fetch origin && git merge origin/main && git push` → CI を待ち直し。
  `merge-pr.sh` は「緑を出した run の後に main の先頭が進んだ」ことを検出して**警告する**
  （材料が取れなければ黙って通す = **助言であって門ではない**。門にすると並走する PR が
  互いに待ち直しを繰り返して収束しない。構造的に締めるならリポ設定側
  「require branches to be up to date」の話になる）
- **警告が出たら、merge 前に main を取り込んで CI を回し直すのが原則**。ただし変更が
  独立していると判断できるなら警告のまま merge してよい（#1343 のような意味的
  コンフリクトのリスクは残る、と分かったうえで通す）
- **merge 後のリモートブランチ削除は `gh` に任せない**（#1347）。`gh pr merge --delete-branch` は
  「ローカルへ切り替え → ローカル削除 → リモート削除」の順なので、**専用 worktree から実行すると**
  最初の切り替えが `fatal: '<既定ブランチ>' is already used by worktree` で落ち、**リモートまで
  到達しない**（PR #1337 で実発生。棚卸しでは merge 済み PR の head が origin に 5 本残っていた）。
  `merge-pr.sh` は MERGED を確認してから**自分で消す**（冪等・**その PR の head 1 本だけ**・
  head == base と fork の PR は触らない）。A/B は `TAKO_1347_LEGACY=1`（gh 任せの腕）
- **ローカルブランチも `gh` に任せない。そして `gh` の終了コードを merge の成否として読まない**（#1430）。
  後始末（ローカル削除・リモート削除）は**すべて merge の後**に走るので、gh が 1 で終わっても
  PR は MERGED になっている。実測（使い捨てリポ + 実 gh 2.88.1）: 専用 worktree からの
  `gh pr merge --squash --delete-branch` は **rc=1 / PR は MERGED / リモートもローカルも残る**。
  それでも `merge-pr.sh` 自身の終了コードは #1347 の時点から 0 だったが、**出力が**
  `failed to run git: fatal: …` と `警告: merge は済んだが gh が 1 で終わった` の 2 行で
  失敗に見えたので、worker 3 本（PR #1421 / #1423 / #1424）が merge 失敗と誤読して
  人手確認に回った。直したのは 3 点:
  - ローカル head も `merge-pr.sh` が消す。誰も握っていなければ `git branch -D`、
    **作業ツリーが握っているときだけ**「どこが握っているか」と
    `git worktree remove <path> && git branch -D <head>` を名指しして残す（正当な例外）
  - gh の非ゼロは「merge の失敗ではない」と言い切る**注記**（stdout）にし、成否は
    `gh pr view` の状態の実測だけで決める。最後の 1 行は必ず
    `merge 成立: PR #N は MERGED（url）/ 終了コード 0`
  - **すでに MERGED なら後始末だけ確かめて 0**（再実行・重複実行を失敗に化けさせない）
  A/B は `TAKO_1430_LEGACY=1`（ローカルを後始末せず、MERGED の再実行を 1 で拒む腕）。
  モックは Test 24〜29 が固定し、**ローカルブランチと作業ツリーだけは実 git** を触る

## CI の Windows ジョブの契約（Issue #1278 / #583 / #1264）

**Windows の `cargo test --workspace --no-fail-fast`（`windows-tests` ジョブ）は blocking**。
壊れたら CI は赤になる。ここを `continue-on-error` へ倒し戻してはいけない
（番犬 `crates/tako-control/tests/ci_windows_test_compile.rs`）。

- #583 は「POSIX 前提の既存失敗が残っているあいだ非ブロッキング」で据え置いていたが、
  **そのあいだに未検出が溜まった**。実機のベースラインは 19 → **24 件**まで増え、
  それが見えたのは #1264 でコンパイルが直った 5 日後（#1278）。
  非ブロッキングは「今の赤を許す」だけでなく「**新しい赤が見えなくなる**」
- **`--no-fail-fast` は必須**。既定の cargo は最初に失敗したテストバイナリで打ち切るので、
  その先のクレートが 1 件も走らない（実測 2026-09-22 の main: tako-app の 1 件で止まり
  tako-control / tako-core は 0 件実行）。全数が採れないと 1 回の CI で 1 件しか直せない
- 名指しの実行検査と全数は**並走する別のジョブ**に置く（#3134）。`windows` は「ビルド → setup とインストーラーの
  一巡 → 名指しの実行検査（Win32 FFI = #1282 / psmux = #1314 ほか）→ 外部から取る実走 → `cargo build` の警告ゲート →
  winget の実走」、`windows-tests` は「コンパイル検査（`--no-run`）→ **全数** → `cargo test --no-run` の警告ゲート」。
  名指しの段を全数と別に持つのは、全数が赤くても「FFI は通ったのか」を段の名前で読むため。名指しのステップに
  `--workspace` を付けてはいけない（全数を 1 本に保ち、ログで責任を分ける）。**Windows でだけ動く検査の段は
  `windows` に足す**（`windows-tests` は最長の列なので、準備・コンパイル・全数・ゲート以外を足さない）
- **コンパイラの警告も 0 件に保つ**（#1537 / #1827）。Windows の cfg の内側だけで出る警告は
  macOS の clippy（`-D warnings`）からは見えず、ゲートが無いあいだに 36 件まで積み上がった。
  段「Windows のコンパイラの警告 0 件のゲート」が `scripts/warning-gate.sh` に
  `cargo build --workspace`（`windows`）と `cargo test --workspace --no-run`（`windows-tests`）を通す（済んだ単位の
  警告を再生させて数えるので数秒。数える単位を組んだジョブに 1 本ずつ置く。build も数えるのは、統合テストの無い
  tako-app の非テストの bin が `--no-run` では作られないため）。組む段（`id: build` / `id: test-build`）が通っていれば、
  途中の検査や全数が赤でも走る。
  **`RUSTFLAGS=-D warnings` で代えない**（`.cargo/config.toml` の `+crt-static` = #587 を上書きする）。
  手元は `scripts/check-windows.sh` が同じ 1 実装を通す。直し方の順（消す / 使う側の cfg へ寄せる /
  理由つきの `#[cfg_attr(windows, allow(dead_code))]`）は `.agent/commands.md` の同名の行。
  番犬 `ci_windows_test_compile.rs` の `windowsジョブがコンパイラの警告を0件に保つ`
- **clippy の指摘も 0 件に保つ**（#2850）。Windows でだけコンパイルされる行は macOS の clippy から見えず、
  Windows の clippy は一度も回っていなかった（着手時 13 件。うち 1 件は visual-test の宇宙にしか出ない）。
  **windows ジョブと並走する別ジョブ `windows-clippy`**（「Windows（clippy の指摘 0 件のゲート。#2850）」）が
  macOS の lint のジョブ（`macos-checks`。#3126）の clippy と**同じ 3 つの feature 宇宙**を同じ `scripts/warning-gate.sh` に通す
  （`-- -D warnings` は付けない = 最初に指摘の出たクレートで止まり依存先が検査されない）。
  **windows / windows-tests ジョブの段にしない**: clippy は check の単位でビルドの成果物を使い回せず約 13 分かかるので、段にすると
  windows ジョブがそのぶん伸びる（段だった PR #2862 の run で 81.5 分 = 上限 90 分の手前）。別ジョブは約 15 分で
  windows ジョブより先に終わる。**キャッシュは持たない**（licenses ジョブと同じ。速くしても CI の待ちは縮まず、
  clippy の単位の rust-cache 約 1.4 GiB が Actions のキャッシュの上限 10 GiB をあふれさせる）。
  走らせる判定は `macos-checks` と同じ（docs だけなら skip = #2084・定期実行では走らない）。
  実測と直し方の順は `.agent/commands.md` の Windows のクロス検査の行。手元は `scripts/check-windows.sh` が
  xwin の clippy で同じ 3 つを回す。番犬 `ci_windows_test_compile.rs` の
  `windowsのclippyの指摘を並走するジョブで0件に保つ`（windows ジョブへ戻す・宇宙の足し引き・判定や
  ツールチェーンの版のずれ・キャッシュを足すのを名指しで落とす）

### CI ランナーと実機は別物として扱う

Windows ランナーには **psmux / tmux / claude / codex CLI が無く、セッション 1 でもない**。
同じ `cargo test` でも実機とは違う集合が走る（実機のベースライン = `.agent/plans/2026-08-windows-main-merge-wip.md`）。
**CI が緑 ≠ 実機が緑**。実機の照合は従来どおり失敗名で突き合わせる。

### Windows で成立しないテストの扱い（3 択。黙って塗り潰さない）

1. **テストの前提を直す**（第一選択）。ほとんどは「期待値を `/` 直書きで持っている」
   「`/tmp` を直書きしている」「PATH を `:` で組んでいる」「macOS のレシピ文字列を
   リテラルで持っている」。**期待値は製品の正から作る**（`Path::join` の結果・
   `agent_install::current_recipe`・`std::env::join_paths`・`std::env::temp_dir`）。
   `display()` の文字列で比べるのをやめて **`Path` 同士で比べる**だけで直るものも多い
   （`Path` の比較は components 単位なので区切りの綴りに依らない）
2. **実行時に理由を出して skip**（材料が作れない環境）。`eprintln!("skip: …")` +
   `return` で、**なぜ作れないか**を書く（例: 「Windows は symlink 作成に昇格が要る」
   「非 unix の `process_alive` は常に true = 死んだ pid を報告しない」）
3. **`#[cfg(...)]` / `#[cfg_attr(windows, ignore = "理由")]`**（その OS に仕組みが無い /
   製品側の穴が別 Issue で追われている）。**理由の無い skip は禁止**で、
   番犬 `issue1278_ignore_reason_watchdog` が `#[ignore]` /
   `#[cfg_attr(…, ignore)]` を `file:line` で落とす。さらに
   **Windows だけを外す skip は理由に追跡番号（`#1557` 等）を持つ**こと
   （= allowlist が黙って増えない）。`#[cfg(...)]` で外すときは
   **すぐ上に doc コメントで理由**を書く（属性からは理由が読めないため）

**製品側の穴をテストの skip で隠すときは必ず Issue を立て、`ignore` の理由文に番号を書く**
（例: #1557 = `remote::is_process_alive` が Windows で常に false）。
「直したら ignore を外す」が Issue 側からも辿れる状態にする。

## CI のビルドキャッシュのキー（Issue #1915）

rust-cache（`Swatinem/rust-cache@v2`）を使う箇所（`ci.yml` の macOS / Windows）は、
**直前のステップで `scripts/lib/cargo-root-manifest-key.sh` の
指紋を作り、rust-cache の `key` へ渡す**。rust-cache を新しく足すときもこの 2 ステップの組にする
（テスト `scripts/test-cargo-root-manifest-key-1915.sh` が CI の `macos-checks` ジョブで数と並びを見る）。
**保存は main の push だけ**（`save-if: ${{ github.ref == 'refs/heads/main' }}`。#3126。理由は下の
「CI の macOS は 2 本を並走させる」節）。例外は、ほかのジョブが main で保存するキャッシュを**読むだけ**の箇所
（`save-if: false`。#3134 の `windows-tests` が `windows` のものを読む）で、両方に同じ `shared-key` を書く。
同じテストが、どの箇所もこの 2 つのどちらかで、読むだけの鍵を保存する箇所がちょうど 1 つあることを見る。

**タグで起動する workflow（`release-windows.yml`）には rust-cache を置かない（#1921）**。
GitHub のキャッシュは ref ごとに分かれ、タグの run が復元できるのは「そのタグ」と
「既定ブランチ（main）」のものだけで、別のタグのものは読めない（公式文書の
「Workflow runs also cannot restore caches created for different tag names.」）。
夜間リリースはタグが毎晩変わるので、v0.8.16〜v0.8.28 の 13 回すべてが「No cache found.」のまま
毎回約 1.6 GB を保存し、上限 10 GB の中で main / PR のキャッシュを押し出していた。
`save-if: false` で main から復元だけする案も、main にあるのは debug のキャッシュだけで
release の target は流用できず（効くのは依存の取得の約 60 秒、その復元に Windows で約 55 秒）、
採らなかった。同じテストが「タグで起動しうる workflow（push の tags / 絞り込み無しの push /
release / create）の rust-cache は 0 本」を見る。

- rust-cache がキーの末尾へ混ぜるのは、メンバーの Cargo.toml・Cargo.lock（レジストリ由来の行）・
  `.cargo/config.toml`・rust-toolchain だけで、**ルートの仮想マニフェストは入らない**
  （v2.9.2 のソースと CI ログの「Lockfiles considered」で確認。README の「どこにあっても」は
  実装と食い違う）。指紋が無いと `[profile.*]` や `[workspace.dependencies]` の features を
  変えても変更前のキャッシュが完全一致で当たり続け、下流を毎回作り直したうえ保存もされない（#1912 で実測）
- 指紋は `[workspace.package]` の version・行全体のコメント・空行・改行コードを無視する。
  version は夜間リリースがほぼ毎日上げる（直近 90 日で 65 回）ので、混ぜると毎日キャッシュが外れる
- `key` 入力は**復元の前方一致キーの側にも入る**（rust-cache の `restoreKey` = 接頭辞 + 環境のハッシュ）。
  だから指紋が変わった最初の 1 回は復元無し（コールド）で組む。Cargo.lock の変更のような
  部分復元にはならない。版以外の変更は直近 90 日で 9 コミットなので、その回だけの費用として受け入れている。
  **「最初の 1 回だけ」は main の run がコールドのまま上限の内に緑で終わることが前提**（rust-cache は失敗・
  打ち切りの run では保存しない）。#3126 では指紋の変更（12/08 01:27 頃）の後の main の macOS が 2 本続けて
  90 分で打ち切られ、新しいキーのキャッシュが main に載らないまま PR の run が全部コールドになった。
  ジョブはコールドでも上限に余裕を残す形に保つ（次の節）
- 設定の置き場で効き方が違う: `.cargo/config.toml` はキーの末尾に入る（変えると部分復元 + 保存）、
  ルートの Cargo.toml は指紋経由で接頭辞に入る（変えるとコールド 1 回 + 保存）。
  どちらも「変えたのにキャッシュが古いまま」にはならない

## CI の macOS は 2 本を並走させる（Issue #3126）

`ci.yml` の macOS は **`macos`「macOS（build + test）」= ビルド + 全テスト + 実 tmux の台帳**と、
**`macos-checks`「macOS（lint + スクリプトの検査 + PWA e2e）」= fmt + clippy の 3 宇宙 + ビルド + docs の同期 +
シェルのモックテスト + PWA e2e** の 2 本を並走させる。以前は 1 本（「macOS（build + lint + test）」）で全部を
直列に回し、2026-12-07〜08 の完了した 18 run で 79〜87 分・3 本が上限 90 分で打ち切られた（緑の PR が
cancelled で赤になり、回し直しにまた 90 分。PR #3102 の run 47978455146 はシェルのモックテストの途中で切れた）。

分ける前の内訳（分。`gh api …/actions/runs/<id>/jobs` の step の started_at → completed_at。準備・後片付けは省く）:

| run | 結果 | 全体 | lint（fmt + clippy 3 宇宙） | ビルド | テスト（コンパイル + 実行） | スクリプト・docs の同期 | PWA e2e | rust-cache |
|---|---|---|---|---|---|---|---|---|
| 47948413627（main） | success | 79.3 | 12.7 | 4.3 | 41.1 | 17.6 | 1.7 | 当たり |
| 47974364607 | success | 85.3 | 14.4 | 4.5 | 43.6 | 18.5 | 1.8 | 当たり |
| 47978533436 | success | 87.5 | 19.5 | 7.8 | 37.9 | 18.4 | 1.8 | 外れ |
| 47962702259 | success | 87.4 | 18.9 | 8.5 | 37.7 | 18.6 | 1.7 | 外れ |
| 47974993039（main） | cancelled | 90.3 | 20.8 | 8.7 | 41.1 | 18.9 で打ち切り | — | 外れ |
| 47978318665（main） | cancelled | 90.5 | 21.7 | 8.4 | 44.0 | 15.0 で打ち切り | — | 外れ |

テストの 38〜44 分はコンパイル約 9 分 + テストバイナリ 634 本の直列の実行 29〜35 分。実行の 71% は 5 秒以上かかる
82 本が占め（0.5 秒未満が 313 本）、起動の固定費ではない。遅いテストは別 Issue で 1 本ずつ追う
（#3129・#3130 = Rust の番犬・#3131〜#3133 = シェルのテスト）。

- **テストの列（`macos`）に lint・シェルのモックテスト・docs の同期を戻さない**。clippy は check の単位で組むので
  ビルドの成果物を使い回せず、どれも最長の列へそのまま足される。番犬 `ci_windows_test_compile.rs` が
  `macos` に clippy の段があれば落とし、Windows の clippy の宇宙と `if:` は `macos-checks` と突き合わせる。
  `issue2106_real_tmux_gate_watchdog.rs` は `macos` の「tmux を入れる → テスト → 台帳」の並びを見る
- **`macos` の `cargo test` は `--no-fail-fast`**（Windows の #1278 と同じ理由。分ける前の macOS には無かった）。
  無いと最初に落ちたバイナリで打ち切り、後ろの番犬が走らない。PR #3128 の 1 回目は tako-control の lib の
  間欠 1 件（#3125）で残りの約 590 本が走らなかった。テストだけのジョブなので、走らせ切っても上限に余裕がある
- **並走は macOS の同時枠（5 本）が空いているときだけ**。PR #3128 の 1 回目は枠が埋まっていて、`macos-checks` が
  `macos` の終わりまで queued だった。上限はジョブの開始から数えるので打ち切りには効かないが、PR の待ちは延びる
- **新しいシェルのモックテスト・docs の同期の検査は `macos-checks` に足す**。`target/debug/tako` と PATH の tmux を
  前提にするスクリプトのため、`macos-checks` も分ける前と同じ順でビルドと tmux を置いている
- **`macos-checks` のスクリプトの中から、全数に含まれる `cargo test` を回さない**（#3131）。`-p <クレート>` は
  `--workspace` と feature の宇宙が違う（#1383）ので、`macos` の結果と重複するテストを組み直すだけになる
  （`test-setup-shell-integration-1504.sh` は 3 本で 199〜307 秒、残りの検査は約 6 秒だった）。単独で走らせる人向けには
  コマンドを案内の行で出す
- **待ちを持つスクリプトのモックテストで、本当に眠らない**（#3133）。`test-wait-pr-checks.sh` は 218〜250 秒のうち
  140 秒が `sleep` だった。本番のスクリプトに検証用の間隔を足すのではなく、テストの PATH に偽の `sleep`（頼まれた
  秒数だけ腕の時計を進めてすぐ返る）と偽の `date +%s`（本物の時刻 + 進めた秒数）を挿す。経過の見え方が本当に
  眠ったときと同じなので、間隔・上限・観測の回数と順序を変えずに済む。**本物の時刻も足す**（進めた秒数だけの時計に
  すると、眠らずに回り続ける形へ壊れたときに上限へ届かず、テストが終わらない）。残りのプロセス起動ぶんは、節を続き番号の
  3 組に分けて並べ、出力は節の順に出す（組どうしは腕の置き場・応答・時計を共有しない。共有する物は並べる前に作り終える）
- **PTY で走らせる節は終了コードも確かめる**（#3132）。`scripts/lib/pty-answer.py` の `--timeout` は止まったときの保険で、
  届くと子を殺して 124 を返す。出力の文字列だけを見る節は、欲しい行さえ先に出ていれば時間切れでも通る。
  `test-setup-deps-prompt-1499.sh` の `--review` の 2 節は、足した日（#1499）から毎回 60 秒の時間切れに当たっていたのに
  PASS のままだった（CI の段の約 128 秒のうち 120 秒）。`--stop-after` の目印は画面に出ていたが、ドライバが探す前に
  手元の文字列を目印の 2 倍の長さへ切り詰めていて、目印と後続が 1 回の read にまとめて入ると目印ごと捨てていた
  （探してから切り詰める形に直した）。上限を縮めて速く見せない（遅いランナーで揺れる）
- **2 本にした理由**（比べた案）: 3 本以上（lint / テスト / スクリプト）に割ると各ジョブにビルドと準備が重なり、
  macOS のランナーの同時枠（5 本）を 1 run で 3 本使う（PR が重なった回は分ける前から 11〜35 分 queued）。
  2 本ならビルド 1 回ぶん（キャッシュが当たれば約 4.5 分）と準備の重なりだけで、テストの列から lint と
  スクリプトの約 30 分を外せる。上限を上げるだけの案は回し直しの待ちが延びるうえ、テストは 1 日に数本ずつ
  増えるのでまた上限に届く。テストの列を 2 本へ割る案（`--test` の glob で分ける）は、割った両方で
  ライブラリのコンパイルが重なり枠も食うので、テストの列が再び上限の 75% に近づくまで採らない
- **rust-cache は main の push でだけ保存する**（`save-if`。macOS 2 本と Windows）。PR のキャッシュは GitHub の仕様で
  その PR の ref からしか読めず、他の PR に効かないまま 1 本 1.7〜1.9 GB で上限 10 GB を埋め（12/08 実測 11.6 GB）、
  main のキャッシュを押し出していた。PR の run は main のキャッシュを復元するだけになり、保存の段（macOS 約 1 分・
  Windows 2〜4 分）も消える。指紋（#1915）を変える PR は、その PR の run が毎回コールドになる（以前は 2 回目から
  自分の保存が当たった）。直近 90 日で 9 コミットなので受け入れる
- **切り替えの日の注意**: 2 本に分ける前の main から分かれた PR は、`wait-pr-checks.sh` / `merge-pr.sh` が
  終了コード 6（base にだけある job = `macos-checks`。#2883）を返す。古い head の 1 本のジョブ
  「macOS（build + lint + test）」は lint とスクリプトも回しているので、`TAKO_WAIT_PR_CHECKS_SET=head` で
  判定してよい（main を取り込んで回し直してもよい）
- Windows も同じ理由でテストの列を分けた（次の節）

## CI の Windows は全数のテストを別ジョブで並走させる（Issue #3134）

`ci.yml` の Windows は、**`windows`「Windows（build + setup + 名指しの実行検査）」**と
**`windows-tests`「Windows（全数のテスト。#3134）」**（と #2850 の `windows-clippy`）が並走する。段の分担は
上の「CI の Windows ジョブの契約」節。以前は前の 2 つが 1 本で直列に回り、Windows のランナーの速さが 3 段に
分かれるので、遅い段では rust-cache が当たっても上限 90 分の 82〜92% に来ていた。

分ける前の内訳（分。2026-12-08〜23 の run のうち全数のテストまで走った 45 本。キャッシュは全部当たり）:

| 速さの段 | 本数 | 全体 | ビルド | setup・インストーラー | テストのコンパイル | 名指しの実行検査 | 外部から取る実走 | 全数のテスト | Spectre libs |
|---|---|---|---|---|---|---|---|---|---|
| 速い | 9 | 48.4〜62.2 | 3.6〜4.7 | 1.5〜2.0 | 11.2〜13.8 | 7.5〜9.1 | 0〜3.8 | 19.9〜23.2 | 2.6〜9.0 |
| 中 | 15 | 63.3〜77.7 | 4.7〜5.8 | 1.8〜2.4 | 13.3〜16.8 | 9.0〜10.9 | 0〜6.8 | 26.1〜31.0 | 3.8〜6.4 |
| 遅い | 21 | 74.3〜83.2 | 5.4〜6.3 | 2.1〜2.4 | 16.0〜17.6 | 10.8〜11.7 | 0〜4.7 | 32.4〜35.6 | 3.5〜5.5 |

- **互いを待たせない**（`needs` は `changes` だけ・`if:` は同じ行）。片方が赤でももう片方の結果が残る。1 本だった頃は
  手前の段が 1 つ赤いと全数が 1 件も走らず、12/14〜12/23 に 9 本あった（どれも #1886 の実走の段）
- **`windows-tests` で `cargo build --workspace` を回さない**。テストが使う exe（`CARGO_BIN_EXE_*`）は
  `cargo test --workspace` が自分で組み、`target/debug` の tako-app.exe を見るテストは無い。逆に `windows` で
  `cargo test --workspace --no-run` を回さない（遅い段で 16〜18 分。名指しの段は `-p` で組むので features が変わり、
  もともと `--workspace` で組んだ物をほとんど使えていなかった）
- **キャッシュは `windows` が保存し、`windows-tests` は同じ `shared-key` で読むだけ**。1 本約 1.9 GB あり、合計は
  12/23 に 10.09 GB = 上限の 10 GB に届いている。中身は足りる: キャッシュ無しの run 47978533436 で
  `cargo build --workspace` の後の `--no-run` が組んだ外部クレートは 0 個。`-p` の段だけが組む外部クレートが
  115 個あるので、保存するのは逆ではなく `windows` の側にする
- **比べた案**: 名指しの段を 1 本の `cargo test` にまとめる案は、段を全部消せても最長の run の 83.2 分が 72.1 分にしか
  ならない。上限を上げる案は待ちが延びるだけ。全数の側を `--test` の glob で 2 本へ割る案は、両方でライブラリの
  コンパイルと準備が重なるので、`windows-tests` が再び上限の 75%（67.5 分）に近づくまで採らない
- 番犬は `ci_windows_test_compile.rs`（段の分担・並び・`needs`・`if`・ゲート・版。崩した写しを名指しで落とす自己検査つき）、
  キャッシュの組は `scripts/test-cargo-root-manifest-key-1915.sh`、判定とチェック名は
  `scripts/test-ci-change-scope-2084.sh`、待ちの上限は `issue2501_wait_timeout_docs_watchdog.rs`
- **切り替えの日の注意**: 分ける前の main から分かれた PR は、`wait-pr-checks.sh` / `merge-pr.sh` が終了コード 6
  （base にだけある job。#2883）を返す。古い head の 1 本のジョブ「Windows（build + test スモーク）」は全数も
  回しているので、`TAKO_WAIT_PR_CHECKS_SET=head` で判定してよい（main を取り込んで回し直してもよい）

## docs だけの変更で Rust の重いジョブを skip する（Issue #2084）

2026-10-15 未明、docs だけの PR が 9 本並び、どれも `ci.yml` の macOS（約 35〜40 分）と
Windows（約 30 分）を回した。macOS のランナーは同時に数本しか取れないので約 10 本が
順番待ちになり、コードの PR もその後ろに並んだ（1 本で最大 100 分）。そこで先頭の
判定ジョブ `changes` が差分を見て、**docs だけなら macOS / Windows のジョブを `if:` で skip する**。

- **docs だけ = 変更パスが全部 `docs/` 配下か `.agent/` 配下の `.md` で、対応状況ページのデータ
  （`docs/src/data/windows-support.json` / `agent-support.json`）とその書式を持つ
  `docs/scripts/support-pages.mjs` を含まない**（#2104。ページ本体はコミットしない）。
  型は `scripts/ci-change-scope.sh` の `DOCS_ONLY` / `RUST_REQUIRED` が正。ルートの md
  （`AGENTS.md` / `CHANGELOG.md` / `README.md`）・`scripts/`・`.github/`・`Cargo.*`・`web/` は
  1 つでも触れば全部走る。**迷うものは走らせる側**（差分が空・取れない・HEAD が merge
  コミットでない・push の before が取れない・想定外のイベント）
- 対応状況ページのデータを例外にするのは、macOS ジョブが tako バイナリの出力と突き合わせる
  （`gen-*-docs.mjs --check`）ため。手で直したデータを docs だけとして通すと、
  main で初めて食い違いが見つかる
- 差分は **CI が組み合わせた merge コミットの第 1 親から**取る（`pull_request` の checkout は
  `refs/pull/<PR>/merge`。base 側で進んだ変更を混ぜない）。push は `github.event.before` から
  （浅い clone に無ければ取りに行く）。**`--no-renames`** で名前の変更を「旧パスの削除 +
  新パスの追加」として数える（既定の `--name-only` は新しいパスしか出さないので、
  `crates/x.rs → docs/x.rs` の移動が docs だけに見える）
- **`paths-ignore` にしない**。ジョブそのものが「無い」扱いになり、`scripts/wait-pr-checks.sh` の
  「期待するチェック名が全部そろう」判定と噛み合わない。`if:` で飛ばしたジョブはチェック名が
  `skipping` で登録されるので、待ち側は完了・緑として数える
- **Rust を丸ごと止めない**。`no_personal_data`（#927。リポジトリの全ファイルを走査）・
  `context_budget`・`docs_tool_inventory`・`fr_number_watchdog` などは docs / .agent の md を
  **読んで検査する**ので、`docs-watchdogs` ジョブ（ubuntu・判定に関係なく毎回）が
  `scripts/ci-docs-watchdogs.sh` でそれらだけを `cargo test --workspace --test …` する
  （`--workspace` は full の macOS ジョブと同じ feature の宇宙で組むため = #1383 の型）。
  一覧は手で持たず、毎回 `crates/*/tests/*.rs` を走査して拾う: コメント行を除いた本文に
  ①docs / .agent を指す文字列リテラル ②`target` か `node_modules` を除外して歩く `read_dir`
  ③`"ls-files"` のどれかがあるもの（2026-10-15 時点で 27 本 / 185 テスト。手元で
  ビルド済みなら 46 秒）。**docs や .agent を読む番犬を新しく書くときは、パスを文字列
  リテラルで書く**（関数で組み立てると拾えない）。錨（`no_personal_data` / `context_budget` /
  `docs_tool_inventory`）が拾えなければスクリプトが止まる = 走査の型が変わったら黙って外れない
- `docs-watchdogs` を **ubuntu で毎回**回す理由: macOS に置くと docs の PR もコードの PR / main の
  macOS ジョブの列に並ぶ（#2089 の検証で実測: macOS は実行中 5 本・待ち 15 本で、docs だけの
  PR の番犬が 42 分 queued のまま 1 秒も走らなかった）。docs だけのときにしか走らせないと、
  コードの PR が Linux 向けのビルドを壊しても気づけず、次の docs の PR が身に覚えの無い理由で
  赤くなるので毎回走らせる。**結果として tako-control / tako-core（とその依存）は Linux でも
  コンパイルできることが CI の条件になる**（Linux 対応そのものは引き続き「将来検討」。
  macOS 専用の API は `cfg(target_os = "macos")` の内側に置き、`cfg(unix)` で包まない）。
  rust-cache は main でだけ保存する（PR のスコープは他から読めず容量だけ食う = #1921 と同じ型）
- **docs の検査（astro build・OG・内部リンク・SEO・転送と配信ヘッダ・追跡先の Issue・
  リリースノートのページ）は毎回走る `docs` ジョブ（ubuntu）にだけ置く**。macOS ジョブへ
  戻すと docs だけの PR で一緒に skip される
- ライセンス一覧の検査（`licenses` ジョブ・ubuntu。#1851）は macOS / Windows と同じく判定で skip する。
  依存（`Cargo.*`）も `THIRD-PARTY-LICENSES.md` も docs/ と .agent/ の外なので、触れば必ず走る。
  仕組みは `.agent/release.md`「配布物に同梱するライセンス」
- Windows の全数のテスト（`windows-tests` ジョブ。#3134）は `windows` と同じ行の `if:` で skip する（定期実行では
  両方走る）。Windows の clippy のゲート（`windows-clippy` ジョブ。#2850）も同じ判定で skip し、macOS ジョブの lint と同じく
  定期実行でも走らない（`if:` は macOS ジョブと同じ行。番犬 `ci_windows_test_compile.rs` が突き合わせる）。
  待ちの期待するチェック名は `wait-pr-checks.sh` が ci.yml の job 名から導くので、job を足し引きしても手で
  揃える箇所は無い（本数と名前を本物の ci.yml で突き合わせるのは `scripts/test-ci-change-scope-2084.sh` の E 節）
- push（main）も同じ判定で skip する。docs だけのコミットは直前の main と Rust の入力が同じ
  なので、full を回しても新しく見るものが無い（docs の検査と番犬は main でも走る）
- **外部から本物を取る段は、関わるパスを変えたときだけ走らせる**（#2791）。Windows ジョブの
  「codex / agy の導入代行の実走検査」は chatgpt.com / antigravity.google から本物の `install.ps1` と
  本体を取るので、毎回走らせると外部の障害・遅延で関係の無い PR まで赤になる。`changes` が
  2 つ目の出力 `agent_install` を出し（型は `scripts/ci-change-scope.sh` の `AGENT_INSTALL`。導入代行の
  経路・実走の検査・この判定・`ci.yml` を 1 つでも触れば true）、段は
  `if: needs.changes.outputs.agent_install == 'true'` で skip する。上流の `install.ps1` の形の変化は
  定期実行（`schedule`・週 1 回 月曜 03:17 JST。macOS ジョブは回さない）と手動実行（`workflow_dispatch`）で
  拾う（どちらも常に true）。差分が取れない・想定外のイベントは rust と同じく走らせる側。偽物で見る
  #2790 の段は外部に依らないので毎回走る。条件なしへ戻すと番犬 `issue2791_windows_agent_install_watchdog`
  と `scripts/test-ci-change-scope-2084.sh` の F 節が落ちる。任意依存の winget の実走（#2433。
  `scripts/windows/test-deps-install-2433.ps1 -Mode real`。psmux を入れ、Git を外して入れ直す）も同じ
  `agent_install` に乗る（`setup_deps.rs` とその検査を `AGENT_INSTALL` に足した）。Git を外すので、`windows`
  ジョブの**最後**に置く（全数のテストは別のランナーの `windows-tests` で回る）。偽の winget で断りを見る `-Mode fake` は毎回走る（番犬 `issue2433_dep_privilege_watchdog`）
- 検証は `bash scripts/test-ci-change-scope-2084.sh`（`changes` ジョブの最初のステップ。
  パスの境界・本物の git で作った merge コミット / 浅い clone / push の before・番犬の拾い方・
  ci.yml の配線・待ち側が本物の ci.yml から導く期待名・導入代行の実走の判定と配線（F 節）。
  `--no-renames` を外した写し・配線を壊した写しで同じ検査が落ちることも見る）。判定だけ試すなら
  `git diff --name-only --no-renames origin/main... | bash scripts/ci-change-scope.sh classify`
  （最後の 2 行が `agent_install=…` と `rust=…`）

## 設定・データファイルのスキーマ変更（Issue #916）

**永続ファイルの形式や置き場を変えるときは自動移行を同梱する。手動移行を要求しない。**
「自動が難しいので移行手順を提示する」も不可（ユーザー確定方針）。

### どこに何を足すか

1. `tako-control::migrations::SPECS` の該当 `SchemaSpec` の `target_version` を +1
2. 同じ spec の `steps` に `Step { from, to, describe, apply, once }` を 1 本足す
3. `detect` が**内容から**新旧を見分けられるようにする（版数フィールドがあるなら
   `detect_version_field`、無いなら構造の特徴で）
4. `TAKO_UPDATE_SCHEMA_FINGERPRINT=1 cargo test -p tako-control --test migration_registry`
   で指紋を更新する

新しい永続ファイルを足すときは `SchemaId` に番地を切り、`SPECS` と
`migrations::targets` と `config_share::catalog` の 3 つへ載せる
（載せ忘れは `migration_registry` / `config_share_catalog` テストが名指しで落とす）。

### 発火は既に配線されている

- `tako setup` 実行時 = `migrations::setup_lines()`
- 実行時の差分検出 = `migrations::ensure_migrated()`（GUI 起動 / `tako master` /
  dispatch のプロファイル解決。1 プロセス 1 回）
- 明示 = `tako migrate run` / MCP `tako_migrate`

**発火点を新しく足さないこと**。増やすと「どこで直るか」が分からなくなる。

### 自動では当てない「案」（#1981）

形式の変更ではなく**利用者の判断が要る書き換え**（例: 追記の区切りをどの見出しまで上げるか）は
世代（`Step`）にしない。世代にすると自動の発火点（setup / 起動時）が勝手に当ててしまう。
代わりに `FileOutcome::Proposed` で `status` にだけ出し、**明示の発火点**（`tako migrate run` /
MCP `tako_migrate` の run = `migrations::run_explicit`）でだけ当てる。`migrations::run(Mode::Apply)`
（自動の発火点が呼ぶ）は案を出さず当てもしない。当てるときの退避は移行と同じ
`migration::write_with_backup`（`.pre-v<現行世代>.bak`・先にあれば上書きしない）を通す。

### テキスト置換で表せない移行（分割・置き場の変更）

引き継ぎのプロジェクト単位化（#915）や setup の生成物の置き場の是正（#1019）のように
**分割・置き場の変更**を伴う移行は `Step`（テキスト → テキスト）では表せない。
手順そのものは専用実装が持ち、`migrations::run` から呼んで結果を
[`MigrationReport`] の語彙へ翻訳する（`handoff_reports` / `setup_reports` が実例）。
**番地（`SchemaId`）には必ず載せる**: 載せないと `tako migrate` から見えず、発火点が分かれる。

翻訳の関数は**実環境の env を読む入口から切り離す**。置き場の移設は「移設が要る OS」でしか
Migrated まで到達しないので（#1019 の移設は macOS では新旧が同じ場所 = 決して起きない）、
入口と一体だと翻訳の形（種別・報告するパス・退避先・キー名）が片方の OS で一度も検査されない。

このとき「何が起きたか」は**専用実装のフラグではなく中身の前後比較で決める**。
`MigrationOutcome::migrated` のようなフラグは意味が実装寄り（#915 のそれは
「プロジェクトへ移した行があるか」）なので、形式マーカーの付与だけで済んだファイルが
false になり、`status` の予告と `run` の報告が食い違った。

### 守られる安全要件（機構側の 1 実装が担保する）

| 要件 | 実装 |
|---|---|
| 冪等 | 版数は外部の記録ではなく**内容から判定**（`detect`）。`apply` は「もう当たっている」なら `Ok(None)` を返す |
| 旧ファイルを消さない | 書く前に `<name>.pre-v<from>.bak` へ退避。退避が取れなければ**書かない** |
| 解釈できない内容を捨てない | `validate` が Err なら `<name>.unreadable.bak` へ丸ごと退避して申告（既定値へ黙って落とさない）。**2 回目以降に別の中身で壊れても積んで残す**（下の「2 回目以降に壊れた中身も残す」） |
| 秘匿情報の写しを残さない | `preserve_unreadable: false` の種別（`instances/control-*.json` = トークンつき / `remote/devices.json` = Secret）は**退避せず**「読めない」ことだけ申告する。退避は「利用者が手で書いた情報を守る」ためのものなので、寿命の短いトークンつきファイルには当てはまらない |
| 失敗時に元を守る | `apply` が Err なら元のファイルを 1 バイトも触らない |
| 未来の形式を壊さない | ファイルが `target_version` より新しければ触らず `Refused` |
| 実施の可視化 | persist.log へ「移行: <種別> v1 -> v2: <パス>（退避 …・発生源 …）」 |

### 2 回目以降に壊れた中身も残す（Issue #1819）

退避の口は `tako_core::migration::quarantine_unreadable` の 1 実装で、移行（`migrate_file`）と
「読めなければ既定値へ落とす」読み手（`settings::load_from` / `RecentList::load_from` /
`ShortcutsFile::load_from` / `lid.rs` の `read_from`）と、復元に使えない layout.json の後始末
（`layout::stash_unrestorable`。#1824）が全員ここを通る。文字として読めない中身は
`migration::quarantine_raw` がバイトのまま同じ番号へ移す（下の「文字として読めない中身も
バイトのまま残す」。#2231。settings.json / run-configs.json / ui.json も同じ口 = #2238）。

以前は退避先（`<name>.unreadable.bak`）が既にあると**何も写さずそのパスを返していた**ので、
実行中にもう一度別の中身で壊れると 2 回目の中身はどこにも残らず、呼び出し側の保存
（load → 既定値 → save）が消していた。settings.json の申告も 1 プロセス 1 回だったので記録も
残らなかった（実行中の隔離 GUI で実測。layout.json も 3 回目の起動で `.corrupt` の rename が
2 回目の中身を上書きしていた）。いまの規則:

| 場面 | どうなるか |
|---|---|
| 1 回目 | 従来どおり `<name>.unreadable.bak` |
| 別の中身で 2 回目以降 | 空いている一番若い番号へ（`<name>.unreadable.2.bak` 〜 `.unreadable.10.bak`） |
| 同じ中身をもう一度 | 何も書かない（`load` は多くの経路から呼ばれるので、読むたびに写すと上限を食い潰す） |
| 人が退避を消した | 空いた番号へまた写す（1 本目を消したら次は `.unreadable.bak`） |
| 上限（`QUARANTINE_LIMIT` = 10 本）に達した | **1 本目（最初に壊れた中身）は動かさず**、2 本目（その次に古い中身）を押し出して詰め、最新を 10 本目へ置く。押し出したことは persist.log に残す |

- **容量の上限は「元ファイル × 10 本」**で、別にバイト上限は設けない。退避は元ファイルの
  写しなので、切り詰めて残すと保全にならず、写さない選択は「消す」と同じになるため
- 上限を超える押し出しは「消さない」の例外として**必ず記録する**（settings の申告と移行の
  記録が `migration::eviction_note` の 1 本を使う。`tako migrate` の応答には
  `quarantine_evicted: true`）
- 書けない io（`tako migrate status` の見るだけ）では何も書き換えず、「写すならここ」を
  `quarantine_planned` で申告する（満杯でも押し出さない）
- settings.json の申告は**壊れた中身ごとに 1 回**（`UnreadableSeen`）。同じ中身の読み直しでは
  申告せず、読めた回に忘れる（直ったあと同じ中身でまた壊れたら、それも申告する）
- 実経路の検査は `scripts/test-unreadable-quarantine-1819.sh`（隔離 GUI に対して 3 回壊す /
  同じ中身 / 人が消した後 / 壊れたまま再起動 / 上限 / recent・shortcuts / layout /
  projects・profiles の fail-loud）

### 口を通らなかった 2 経路を寄せた（Issue #1824）

#1819 の後も、退避の口を通らない・記録が残らない経路が 2 つ残っていた。

- **recent.json / remote/shortcuts.json の破損が persist.log に残らなかった**。読み手は
  tako-core にあり、診断ログの書き手（tako-control の `diag`）を呼べない。いまは core の読み手
  （`RecentList::load_from_checked` / `ShortcutsFile::load_from_checked`）が落とした理由
  （`tako_core::load_issue::LoadIssue`）を返し、既定の置き場から読む口
  `tako_control::data_files::{load_recent, load_remote_shortcuts}` が**移行の記録と同じ形**の 1 行
  （`移行できず: recent <パス>（理由・退避 <先>・発生源 load）`。読めないときは `移行を中止: …`）を残す。
  dispatch・PWA・GUI はこの口だけを通る（core の読み手を直に呼ぶ本番コードは番犬が名指す）。
  記録は**壊れた中身ごとに 1 回**: 退避が今回写した回だけ書き（起動時の移行が先に写して記録した
  中身は二重に書かない。CLI は呼ぶたびに別プロセスなので copied で判断する）、写せない・読めない
  ときはプロセス内で 1 回
- **layout.json の `.corrupt` rename が前回分を上書きしていた**。中身が残っていたのは GUI の main が
  先に `ensure_migrated` で番号付きの退避へ写していたからで、呼び出し順に頼った保全だった。
  いまは復元失敗の後始末 `layout::stash_after_failed_restore`（→ `stash_unrestorable`）が自分で
  `quarantine_unreadable` を通し、残せたら layout.json を表から外す。文字として読めない中身
  （UTF-8 でない・権限で読めない）は写せないので**バイトのまま**空いている番号へ rename する
  （捨てると次の保存の tmp → rename が消す）。どこにも残せなければ layout.json に触らない
- **診断ログの理由に読んだ値を載せない**: serde_json の文言は型が違うと
  `invalid type: string "<値>"` のように値を含む（実測）。読み手と layout の復元失敗（persist.log と
  テレメトリへ出る）の理由は `tako_core::load_issue::json_reason`（種類と行・列だけ）で組む
- A/B は `TAKO_1824_LEGACY=1`（記録しない・`.corrupt` へ rename）。検査は
  `crates/tako-control/tests/issue1824_corrupt_quarantine_ab.rs`（移行を先に通さない呼び順）・
  番犬 `issue1824_corrupt_quarantine_watchdog.rs`・実経路 `scripts/test-corrupt-quarantine-1824.sh`

### 文字として読めない中身もバイトのまま残す（Issue #2231）

#1824 の後も、recent.json / remote/shortcuts.json の**UTF-8 でない中身**（と権限で読めない
ファイル）は文字列の退避口を通れず、「移行を中止」の記録だけ残して既定値へ落ちていた。
そのあと項目を足して保存すると（`tako remote shortcuts add` / フォルダを開く）元の中身が
上書きされて**どこにも残らなかった**（実測）。layout.json だけは #1824 で自前の rename 枝を
持っていた。

- バイトのまま退避へ移すのは `tako_core::migration::quarantine_raw` の 1 実装。ファイルそのものを
  rename するので中身も権限も変わらない。置き場と本数の規則は `quarantine_unreadable` と同じ
  （空いている一番若い番号・同じバイト列は積まずに元を外すだけ・満杯なら 1 本目を残して 2 本目を
  押し出す）。どこにも移せなければ元のファイルに触らない
- recent / shortcuts の読み手は理由を `LoadIssue::read_failed`（読めない → `quarantine_raw`）と
  `LoadIssue::unparsable`（解釈できない → `quarantine_unreadable`、写せなければ `quarantine_raw`）で
  組み、**退避まで済ませる**。理由を直に組む本番コードは番犬が名指す
- layout の `stash_unrestorable` の rename 枝も同じ口へ寄せた。満杯のときは以前は layout.json を
  置いたままにしていた（次の保存の rename が消す）が、いまは 2 本目を押し出して移す
- 記録は `移行できず: recent <パス>（読み取りに失敗: …・退避 <先>・発生源 load）`。移した回ごとに
  1 行（元は表から外れるので同じ中身を読み直さない）、同じバイト列の退避が既にあった回は書かない。
  移せなかったときは従来どおり `移行を中止: …`（プロセス内で理由ごとに 1 回）
- BOM 付きの JSON は UTF-8 として読めるので従来の文字列の退避（BOM ごとバイト一致で残る）
- settings.json / run-configs.json / ui.json に残っていた同じ穴は #2238 で寄せた（次の節）
- A/B は `TAKO_2231_LEGACY=1`（文字として読めない中身を移さない）。検査は
  `crates/tako-control/tests/issue2231_raw_quarantine_ab.rs`（recent は GUI の OpenDir と同じ
  load → push → save、shortcuts は dispatch の本体）・番犬 `issue2231_raw_quarantine_watchdog.rs`・
  実経路 `scripts/test-nonutf8-quarantine-2231.sh`

### settings.json / run-configs.json / ui.json も同じ口へ（Issue #2238）

#2231 の後も 3 つの読み手が文字として読めない中身（UTF-8 でない・権限で読めない）を取りこぼしていた
（修正前の CLI で実測）。settings.json は `tako telemetry off` の 1 回で、run-configs.json は
`tako run-config` の保存で元の中身がどこにも残らなかった。ui.json は 1 本目が空いているときだけ
写していたので、別の中身の 2 回目は `tako mod ui set` が消し、persist.log には 1 本目を退避先と
偽った行が残った。

- 3 つとも理由を `LoadIssue::read_failed` で組み、退避まで済ませる（バイトのまま番号付きの退避へ
  移す = `quarantine_raw`）。run-configs は解釈の誤りも `LoadIssue::unparsable` を通る。読み手が
  `String::from_utf8(` で UTF-8 を自前で判定する形も番犬が名指す
- 記録の形は読み手ごとに従来のまま: settings は `settings.json を読めないので既定値で動く: <パス>
  （読み取りに失敗: …・退避 <先>）`、ui.json は `claude-mod/ui.json の読めない部分を既定で動かす: …
  （UTF-8 として読めない・退避 <先>）`、run-configs は recent と同じ `移行できず: run_configs …
  （…・発生源 load）`（run_configs.rs は値を診断ログへ出さない番犬 #1732 の範囲なので、書くのは
  `data_files::report`）。規則は #2231 と同じ（移した回ごとに 1 行・同じバイト列は書かない）。
  ui.json の重複除けの鍵は、元が表から外れた回は退避の中身で数える（元を読むと空になり、別の中身の
  2 回目を同じ破損と見て落としていた）
- ui.json は「読むだけでは書き換えない」の例外になる（文字として読めない中身は読んだ時点で退避へ
  移る。解釈できない部分があるだけなら従来どおり元のまま）。記録を通らない core の読み
  （`tako_core::claude_mod_ui::load_from`）を tako-control から直に呼ばない（移した記録が残らない。
  帯の取り込みの先読みも `claude_mod_ui::load` へ寄せた）。`tako mod ui set` の応答は移した様子
  （`state: repaired`・`quarantine`）を返す
- 起動時の移行（`ensure_migrated` / `tako migrate run`）は文字として読めない中身を退避しない
  （`移行を中止: … 読み取りに失敗` の 1 行）ので、移行の後に読み手が移しても**退避は 1 本**。
  記録は移行の中止と読み手の退避の 2 行になる（recent / shortcuts と同じ形）
- settings.json は**読んだ時点で移る**ので、移行の様子を見せる口（`tako migrate` / `tako setup`）は
  表示言語を `settings::peek_lang_setting`（ファイルに触らない読み）で引く。`settings::load` で
  引くと、見るだけの `tako migrate status` が settings.json を退避へ移し、報告では「不在」になる
- 番犬 `issue2231_raw_quarantine_watchdog.rs` の `SLOT_KNOWN` は空。A/B の旧挙動は `fn legacy_…` に
  閉じ込め、その本体だけ走査から外す（`legacy_` の外へ漏れた形は名指す）
- A/B は `TAKO_2238_LEGACY=1`。検査は `crates/tako-control/tests/issue2238_nonutf8_quarantine_ab.rs`
  （settings は `tako telemetry off` と同じ load → save、run-configs は `tako run-config` / MCP の本体
  `run_configs::handle`、ui.json は `claude_mod_ui::run`。移行を先に通す呼び順も見る）・
  実経路 `scripts/test-nonutf8-quarantine-2238.sh`

### 読めない理由にファイルの中身を載せない（Issue #2230）

#1824 の後も、移行の記録（`validate` = `json_ok` / `yaml_ok` → `移行できず:` の行）・settings.json の
申告・`[projects add]` / `[adopt]` / `[master]` の行（#1825 / #2227。理由は継承元の default.yaml の
読み手）・引き継ぎの移行の警告（projects.yaml の読み手）が serde の**素の文言**を persist.log へ
書いていた。素の文言は型が違うと値を、YAML はそこまでのキーの道筋（`projects.<キー>.cwd`）も
引用する（`bypass_sandbox: <値>` → `invalid type: string "<値>", expected a boolean`）。

- **ファイルの中身を解釈した誤りの理由は、作る所で中身を落とす**: JSON は
  `tako_core::load_issue::json_error_reason(&e)`、YAML は `yaml_error_reason(&e, text)`
  （`text` = 解釈しようとした中身。種類の判定に型を問わず読み直す）。形は「種類 + 行・列」:
  `JSON の形が期待と違う（1 行 23 列）` / `JSON の構文が壊れている` / `JSON が途中で切れている` /
  `YAML の形が期待と違う（4 行 17 列）` / `YAML の構文が壊れている` / `YAML が空`。
  位置が無い誤り（YAML の複数の文書など）は種類だけ。読めない（UTF-8 でない・権限）は従来どおり
  `読み取りに失敗: <io の文言>`（io の文言は中身を含まない）
- 流れ先（persist.log・応答の `warnings`・CLI の `警告:` 行・`tako migrate` の応答・master の
  system prompt）で分けずに**画面にも同じ中身なしの理由**を出す。理由の文字列は `FileOutcome` /
  `ProfileGen` / 引き継ぎの警告を経て画面と記録の両方へ同じ値のまま流れるので、二つ持つと
  取り違えた方が persist.log へ届く。MCP の応答と system prompt は AI 側の会話記録にも残る。
  利用者が直す手がかりはパスと行・列で足りる（その位置を開けば値が見える）
- 素の文言を使ってよいのは**ファイルでない入力**（IPC・HTTP・子プロセスの出力・CLI / MCP の引数・
  保存前の編集バッファ）だけ。誤りは渡した本人へ返るだけで診断ログへ書かない
- 番犬 `crates/tako-control/tests/issue2230_serde_reason_watchdog.rs` が本番コードの
  `serde_json::from_*` / `serde_yaml::from_*` の誤りを `{e}` / `{e:?}` / `e.to_string()` /
  位置引数で文字列にした所を `file:line` で名指す。ファイルでない入力は同じファイルの許可表
  `ALLOWED` に理由つきで載せる（使われなくなった許可も落とす）。persist.log へ流れる主な口
  （`json_ok` / `yaml_ok` / settings の `load_and_report` / `read_profile_base_at`）が中身を落とす
  関数を呼んでいることも別に見る
- A/B は `TAKO_2230_LEGACY=1`（素の文言へ戻す）。実経路は
  `crates/tako-cli/tests/issue2230_persist_log_serde_reason.rs`（settings.json / profiles /
  projects.yaml に目印の値を入れて persist.log・CLI の行・system prompt で数える）

### 置き場を変える移行は隔離中に走らせない（Issue #1019）

**移設の要否は `TAKO_DATA_DIR` が立っていないときだけ真にする**。隔離した検証
（`TAKO_DATA_DIR` / `TAKO_ISOLATED=1`）の最中に旧い場所を見つけて移すと、
**本番のデータを使い捨ての隔離先へ吸い上げてしまう**。隔離中は見つけても触らず、
本番の実行で改めて移す（移設は冪等なので取りこぼさない）。

判定は**新旧のパスが違うか**で決め、`cfg(target_os)` で分岐しない。#1019 の旧パスは
`<home>/Library/Application Support/tako/setup` で、macOS の既定ではこれが
`<data_dir>/setup` と**同じ場所**になる = 既存ユーザーは自動的に無移行になる。
OS で分岐すると「macOS だけ通る道」が増えて、この等価性が壊れても気付けない。

ディレクトリの移設では「旧ファイルを消さない」を**写してから旧ディレクトリごと
`<name>.pre-v1.bak` へ rename する**形で満たす。rename が済んだ時点で旧い場所が
無くなるので、次回は検出されない = 冪等性の実体が「記録」ではなくファイルの有無になる。
移設先に同名がある場合は**触らない**（新しい場所の内容の方が新しい）。

### 一度だけの移行（`once: true`）

「**利用者が旧い値へ意図して戻す自由がある**」移行だけに使う（例: #27 の `[1m]` 既定モデル
除去。移行後にユーザーが自分で `[1m]` を選び直したら尊重する）。印は**退避ファイルの存在**で
持つので状態ファイルを増やさない。機構より前の手書き移行を取り込むときは
`once_markers` に旧い印の接尾辞を並べる（`.backup-1m`）。

### 冪等性を「記録」で作らないこと

「移行済み」を別ファイルへ記録する方式は #513 の設定共有で必ず壊れる
（マシン A が移行して push → マシン B は新形式のファイルと古い記録を持つ）。
判定は必ず内容から行う。

### やってはいけない `unwrap_or_default()`

永続ファイルを読んで `unwrap_or_default()` / `.ok()` で既定値へ落とすのは、
**その直後の保存が利用者の内容を上書きして消す**ことを意味する。落とす前に
`tako_core::migration::quarantine_unreadable` を通すか、`Err` を返して手を出さない
（実測の被害例: `settings.json` の `theme_colors` / `theme_presets`、
`~/.claude.json` の MCP 登録と信頼済みフォルダ）。

### 排他ロックは「書くと決まってから」取る

`config_io` のロックファイルは**消すと排他が破れる**（新旧 2 つの inode を別々にロック
できてしまう）ので削除できない設計。したがって**書く必要があると分かってから**しか
取ってはいけない。読み取りだけで判定 → 変更が要るときだけロック → ロックの下で
読み直して実行、の順にする。無条件に取ると、全ファイルが最新のときでも起動のたびに
空の `.lock` が増える（#916 の作業中に本番のデータディレクトリへ 167 個作ってしまった。
うち 160 個は `instances/control-*.json` の分）。

### 利用者のエージェントの設定ファイルは共通の書き手で書く（#3045）

claude の `.claude.json`・codex の `config.toml`・agy の `settings.json` は本体も読み書きする
**利用者のファイル**なので、tako が書くとき（事前信頼・Bypass Permissions の事前承認）は
`config_io::update_agent_config`（テストが腕と注入を渡す口は `update_agent_config_with`）を通す。
`std::fs::write(<固定の tmp>)` → `rename` を書き手に直書きしない（並べた spawn が同じ元の中身から組んで同じ tmp を
奪い合い、片方の信頼が消えるか `.claude.json` が「どちらでもない中身」になる。unix は後の 1 本の rename が
ENOENT で断られ、Windows は std の rename が開いたハンドルで置き換えるので 2 本とも成功して見える。
fsync も mode の引き継ぎも無い）。

- 組み立て（`edit`）は今の中身を受けて「書く中身」か「書かなくてよい」（`None`）を返す。読み直しで
  組み直すときにもう一度呼ばれるので、副作用は置き場の dir を作るような冪等なものだけにする
- `<path>.lock` の flock は使わない（本体の錠と衝突しうる名前を利用者の dir に置かない）。tako の中は
  パスごとの錠、本体との競合は置き換える直前の読み直しで守る
- MCP の登録で同じファイルを書くとき（codex の `env_vars`・claude CLI が無いときの直書き・旧 `settings.json` の掃除）も
  同じ 1 実装を通す。入口は `config_io::update_mcp_config_with(path, w, legacy, edit)`（`legacy` は #3061 の A/B の
  旧アーム = 修正前の `std::fs::write` の直書き。呼び手は `AgentConfigWrite::from_env()` と `mcp_write_legacy()` を渡す）。
  `std::fs::write` でその場を切り詰めて直に書かない（#3061。錠も読み直しも無く、読んだ後に足された事前信頼の行や
  本体の書き込みを消し、途中で失敗すると空か途中までの設定が残る）
- 書き先が symlink なら共通の書き手が辿った先を置き換える（#3061。利用者の dotfiles の symlink を実体で置き換えない）。
  呼び手が自分で `canonicalize` しない
- 2 本の書き手を窓で出会わせるテストは `config_io::agent_config_testing` の `race_in_window` / `Rendezvous` を通し、
  相手を固定時間で待たない（#3213。300 ms だけ待つ形は、CI で相手がそれより遅れると窓が成り立たず、修正前の腕の
  テストが落ちた）。修正前の腕は「相手が書き終えた / 窓に着いた」、修正後の腕は「相手が錠で待たされた」まで待ち、
  上限に達したら落ちる。錠を持たずに窓へ入った修正後の腕もそこで落ちる
- 失敗は捨てずに呼び手へ返す（`let _ =` で落とさない）。断りの型へは `from_config_write`（`TrustWriteError` /
  `SetupRefusal` / `AgentMcpError`）で写す
- 番犬 `crates/tako-control/tests/issue3045_agent_config_write_watchdog.rs` が、6 つの書き手の素の書き込みと、
  `config_io.rs` の外で設定の印（`.claude.json` / `hasTrustDialogAccepted` / `trust_level` / `trustedWorkspaces` /
  `mcpServers` / `mcp_servers` ほかの文字列・`mcp_target_path(` / `config_path(agent` ほかの書き先を引く呼び出し）を
  持つ関数の素の書き込み（`rename(` / `fs::write(` / `File::create(` / `OpenOptions`。#3061 で `rename(` から広げた）・
  固定の tmp 名 `tako-tmp` を file:line で名指す。外すなら番犬の `ALLOWED` へ理由つきで書く

### tako 自身のデータファイルは共通の書き手で書き、読んで変えて書くなら錠の内側で（#3046）

settings.json / layout.json / recent.json / remote/shortcuts.json は GUI のスレッド・CLI・remote daemon・
`tako migrate` が別々に書く。書き手に `std::fs::write(<固定の tmp>)` → `rename` や本体への直書きを置かず、
`config_io::write_data_file` を通す（固有の tmp 名・`sync_all`。A/B の旧アームの形もここだけが持つ）。

- **settings.json を読んで欄を変えて書くなら `settings::mutate(|s| …)`**（断る・書かずに済ませるなら
  `settings::try_mutate` で `Err` を返す）。`let mut s = settings::load(); s.x = y; settings::save(&s)` と書かない
  （間に入った別の保存を黙って消す）。`settings::save` は読まずに丸ごと置き換える口（設定画面の直接編集）だけに使う
- recent.json / remote/shortcuts.json の書く口は `data_files::mutate_recent` / `try_mutate_remote_shortcuts`
  （core の型に書き手を置かない。検証の置き場へ丸ごと書くのは `save_recent_to` / `save_remote_shortcuts_to`）
- 閉包の中で同じファイルの `mutate` を呼ばない（錠を取り直して上限まで待つ）。閉包は欄の代入と検証だけにし、
  外部プロセス・対話の入力待ちを入れない（`tako setup` の対話は入力を受けてから `mutate` で欄だけ当てる）
- 閉包の中で `?` を使うときは戻り型を書く（`|s| -> Result<_, DispatchError> { … }`。`try_mutate` の `E` が決まらない）
- 番犬 `crates/tako-control/tests/issue3046_data_file_writer_watchdog.rs` が、書き手の素の書き込み・固定の tmp 名・
  錠を取る前の読み・全 crate の本番コードの「`settings::load()` の後に同じ関数の中で `settings::save(`」
  （recent / shortcuts の同じ形も）を file:line で名指す。A/B `TAKO_3046_LEGACY=1`

### テストが本番の設定を触らないこと

ユニットテストから設定ファイルの書き込み経路を呼ぶときは、隔離が
**テストの実行順に依存しない**ことを確かめる（`OnceLock` の初期化をヘルパー任せに
すると、そのヘルパーを通らないテストが本番へ書く）。`orchestrator::config_dir()` は
`cfg(test)` で必ず隔離先へ倒れる。`migrations::run` は `TAKO_DATA_DIR` が明示されていない
テストビルドでは何もしない。

### 検証プロセスの隔離は `cfg(test)` で書かない（Issue #1253）

**GUI セルフテストは `cargo test` ではなく製品バイナリ**（`tako-app` が
`TAKO_SELF_TEST=1` で立つ）なので、`cfg(test)` も
`paths::is_test_process()` も 1 ビットも効かない。#944 でここを `cfg(test)` にしていた
ぶんが素通りし、隔離セルフテストがユーザーの `~/.claude.json` へ事前信頼を
積み続けていた（残骸 3,050 件のうち約 70%）。

書き先を決める判定は **`tako_core::paths::is_verification_process()`**（実行時）を引く。
真になるのは「テストバイナリ」または「検証のための起動」で、後者の規則は
**窓をユーザーの画面に出すかの判定と同じ 1 実装**（`platform::display::is_verification_gui`）
を引く。片方だけ広げると「窓は仮想ディスプレイ・設定は本番」という半端な状態になる。

| 対象 | 隔離先 | 決めている場所 |
|---|---|---|
| 外部エージェントの設定（`.claude.json` / `config.toml` / `settings.json`） | `<temp>/tako-agent-config-<pid>/` | `orchestrator::agent_config_home()` / `claude_tui::env_config_dir()` |
| シェル履歴 | 同上の `shell_history` | `terminal.rs` の PTY env + `backend::session_pinned_pairs` の `-e` |
| IPC の受け口（Windows の名前付きパイプ。#2940） | `\\.\pipe\tako-<ユーザー>.<data dir の 16 桁>`（本番の固定名 `\\.\pipe\tako-<ユーザー>` を取らない） | `ipc_socket::pipe_name_plan_from_env` → `plan_pipe_name` |

- **`config dir` を明示する引数（#558）は隔離しない**。テストが一時ディレクトリを
  指して書き先を確かめる経路と、アカウント指定の spawn がここに乗っている
- **置き場は読む口で作らない（#2685）**: `paths::verification_agent_home()` /
  `orchestrator::agent_config_home()` はパスを決めるだけで、無ければ「まだ何も書いていない = 空」
  として読む。作っていた頃は読むだけの CLI（`tako usage` の設定 dir の列挙）が動くたびに、その pid の
  空の dir を残した（CLI 自身しか使わない pid つきの置き場なので GUI では片付けられない）。
  書く前に置き場が要る書き手（シェル履歴 = シェルは親 dir を作らない）だけ作る口
  `paths::ensure_verification_agent_home()` を通す。事前信頼・mod の install は書く瞬間に親 dir ごと作る。
  番犬 `issue2685_agent_home_read_only_watchdog`（読む口から呼び出しを辿って `create_dir` / 作る口へ
  届いたら file:line で名指す・作る口の呼び手は理由つきの許可表だけ）
- **`HISTFILE` を渡すだけでは対話 zsh に効かない**: macOS の `/etc/zshrc` が
  `HISTFILE=${ZDOTDIR:-$HOME}/.zsh_history` を**無条件で代入**する。rc の後に必ず走る
  precmd で当て直す（`shell-integration/zshenv.zsh` の `TAKO_VERIFY_HISTFILE`）
- **テストプロセスから外部コマンドを起こさない**（#944 の `claude agents --json` と同型）。
  `update_checker::detect_install_method_full()`（本体は #3018 から `detect_install_method_probed`）の `brew` は空 HOME の実測で
  `~/Library/Caches/Homebrew` に 698 ファイル作っていた
- **検証プロセスのアプリ内更新の適用・修復は、門を通らなければ機械に触らない**（#3036。門は
  `update_checker::machine_gate` の 1 実装・本番の GUI では常に開いている）。通す理由は操作ごと:
  - zip の差し替え（`apply` の zip 経路・`apply-zip`）: 差し替え先が一時ディレクトリの**中**。隔離 GUI を
    `TAKO_3023_APP_INSTALL_PATH` で一時 dir の偽の `tako.app` へ向けて起こす（#3023。検証プロセスだけが読む口 =
    `update_checker::app_install_path()`）。付け忘れ・空・本物（`/Applications/tako.app`）・一時 dir そのものを指すと
    取得の前に日英で断る（修正前は本物を差し替えた）
  - `brew upgrade --cask`（`apply` の Homebrew 経路）・`brew install --cask --force`（`repair`）: GUI が PATH で引く
    brew の実体（シンボリックリンクは辿る）が一時ディレクトリの中。偽の brew を GUI の PATH の先頭に置いて起こす。
    本物の Homebrew・PATH に無いときは断る（修正前は repair が本物の brew を打った）
  - Windows のインストーラー（`apply` の Windows 経路）: 偽物の口が無いので検証プロセスでは取得も起動もしない
  - 「一時ディレクトリの中」は `claude_mod_install::write_guard` の判定（実体のパスが `temp_dir()` / `/tmp` の配下・
    `..` を含まない）。A/B は `TAKO_3036_LEGACY=1`（本物に触るので実経路では叩かない）・番犬
    `issue3036_verification_update_gate_watchdog`
  - 走っている GUI が口を読んでいるかは、偽の brew の台帳に無い状態の `tako update status` の
    `broken_brew.app_path` で確かめられる（`scripts/test-update-apply-offload-3023.sh` はそれを確かめてからだけ中身のある zip を配る）
- **器を直に起こす e2e は検証用の env を自分で持ち込む**（`tmux -L … new-session` を
  `Command::new` で叩く形）。tako の spawn 経路を通らないので自動では届かない
- A/B は `TAKO_1253_LEGACY=1`（旧挙動を同一バイナリで再現）。番犬は
  `crates/tako-control/tests/verification_isolation_watchdog.rs`（判定の形を走査）と
  `test_write_isolation` / `update_checker`（空 HOME・偽 brew で挙動を実測）の 2 段

## 「変わっていないから書かない」の材料は保存内容から機械的に導く（Issue #1425）

`save_layout` は 2 秒 tick と dispatch ごとに呼ばれる。ここで「変わったか」を
**実物を組んでから比べる**（`capture` + `serde_json::to_string` の文字列比較）と、
変化が無い tick でも全ペインの `PaneMeta` 構築と全体の直列化を払う
（#1001 C6 の実測: `メインスレッド専有: save_layout が 32ms` / 22 ペインで
**確保 319 回・29893 バイト**）。判定は**組む前**に置く。

- **判定材料は借用のまま流す**。`PaneMeta` はペインあたり `String` を 7 本作るので、
  変化検出のためだけに組んではいけない。`layout::PaneMetaRef`（借用版）を
  ダイジェストへ流し、`to_meta()` で保存形へ落とすのは**変化があったときだけ**
  （実測: 借用のままなら確保 **0 回**）
- **保存漏れは速さより重い**（「消えた」系 #30 / #177 / #770 の根はすべてここ）。
  キーに載せ忘れたフィールドは**保存されなくなる**ので、載せ忘れを 3 段で止める:
  1. **コンパイルで止める**: `PaneMetaRef::to_meta` / `feed` は全フィールドを
     網羅的に分解する（`let PaneMetaRef { .. } = self`）。`PaneMeta` / `PaneMetaRef` /
     `WindowFrame` / `LayoutExtras` にフィールドを足すとコンパイルが通らない
  2. **テストで止める**: `layout::CHANGE_KEY_FIELDS`（`(構造体, フィールド)` の宣言）を
     番犬 `issue1425_save_layout_change_key_watchdog` が #916 の指紋
     （`testdata/persisted_schema_fingerprint.txt`）と**集合として**突き合わせ、
     さらに宣言 1 件ごとに「動かすとキーも JSON も動く」検査を要求する
  3. **実行時の保険**: 連続スキップが `layout::RECONCILE_AFTER_SKIPS`（30 回 = 約 60 秒）に
     達したら、キーが一致していても必ず実物と突き合わせる。載せ忘れがあっても
     「永久に保存されない」にはしない
- **「変化したら書く」の判定と「保存内容を埋める」は同じ値を使う**。`capture` では
  埋まらない UI 側の付帯情報（ウィンドウのフレーム・折りたたみ・Web ビュー dock）は
  `layout::LayoutExtras` に**1 度だけ**組み、キーの算出と capture 後の穴埋めの両方が
  それを読む。2 か所で別々に組むと片方だけ更新されて保存漏れになる
- **並びが揺れる入れ物は判定の前に整える**。折りたたみ中のタブは `HashSet` 由来なので、
  そのまま JSON へ流すと**中身が同じでも並びが変わって毎回書く**。`collapsed` は
  昇順に整えてから渡す
- 内訳は `tako persist`（MCP `tako_persist`）の `save_layout`
  （`calls` / `skipped` / `captured` / `written` / `reconciled`）で読める。
  A/B は `TAKO_1425_LEGACY=1`（旧の「組んでから比べる」を同一バイナリで再現）

## layout.json の書き出しはメインスレッドで待たない（Issue #2610）

`save_layout` は GUI のメインスレッドで走る。以前はここで書き出し（直前の版の読み直し・
世代バックアップ・整形・write・rename）を同期し、冒頭でペインログの Mutex も待っていた。
背景のペインログの取り込みは**追記の I/O の間ずっとその Mutex を握る**ので、ディスクが
詰まるとどちらの経路でも GUI が丸ごと固まった（本番の perf.log で最大 98,982ms。
隔離 GUI で I/O に 5 秒の遅れを注入すると、どちらの経路も `save_layout が 5000ms 前後` +
「UI ストール = tako の専有」を再現した）。

- **書き出しと削除は `tako_control::layout_writer::LayoutWriter` を通す**（tako-app の
  `layout_writer`）。メインスレッドは状態の採取・変化検出・比較用の直列化だけを行い、
  `post(layout)` で版を渡して戻る。layout.json を消すのも `remove_layout_file()`（書き手の
  `post_remove`）。**tako-app から `layout::save` / `layout::remove` を直に呼ばない**
  （書き手に渡した古い版が後から上書きして順序が崩れる）
- 書き手のスレッドは 1 本・待ち枠は**最新の 1 件だけ**。書き出し中に来た版は最新以外を
  書かずに捨てる（合流）。1 本が渡された順に書くので古い版が新しい版を上書きしない。
  ファイルの置き換えは従来の `layout::save`（tmp + rename）なので、途中で落ちても
  layout.json は前の版か新しい版のどちらか
- **書けなかった版は保存済みに数えない**。書き手の `latest_failed()` が真なら `save_layout` の
  冒頭で `last_saved_layout` を外し、その呼び出しで書き直す（理由は従来と同じ persist.log の
  「保存失敗: …」）
- **ペインログの取り込み位置は `try_lock` で読む**。握られていれば前回読めた値
  （`pane_log_history`）で比べ・書き、次の呼び出しで追いつく（変化検出キーに載るので
  取りこぼさない）。待ってでも最新を読むのは `refresh_pane_log_history()` だけ
- **プロセスが抜ける・新しいプロセスが読む直前は書き終わりを待つ**:
  `refresh_pane_log_history()` → `save_layout()` → `flush_layout_writer(why)` の順。
  終了（`on_app_quit`。GPUI の終了の猶予 200ms では足りないので同期で待つ。`quitting` でも
  待つ = 最後のタブの明示クローズの削除はその経路で来る。`cleanup_process_scoped` より前）と
  更新の起動し直し（`finish_update` / `hand_over_to_installer`。macOS は `open -n` の新しい
  プロセスがすぐ layout.json を読む）。待つ長さは従来の同期の書き出しと同じ（短くはならない）
  で、1 秒を超えたら persist.log へ 1 行残す
- 書き出し 1 件が 1 秒を超えたら perf.log へ「layout.json の書き出し（背景）が Nms」を残す
  （メインスレッドの専有ではないが、ディスクの詰まりを後から読めるようにする）
- 内訳は `tako persist` の `save_layout` に `coalesced` / `failed` / `max_write_ms` / `pending` /
  `pane_log_busy` が加わる。A/B は `TAKO_2610_LEGACY=1`（メインスレッドで同期に書く・消す・
  Mutex を待つ）。番犬は `crates/tako-control/tests/issue2610_save_layout_offload_watchdog.rs`
  （上の約束の逆戻りを file:line で名指す）、書き手の順序・合流・失敗・panic は
  `layout_writer` の単体テスト
- ペインログの Mutex を握ったまま I/O する形は #2618 で無くした（下の節）。`try_lock` は
  その後も残す（Mutex の内側はメモリの操作だけになったので、握られている時間は短い）

## ペインログのファイルへの操作は Mutex の内側・メインスレッドで行わない（Issue #2618）

ペインログのマネージャー（`tako_core::pane_log::PaneLogManager`）は GUI の 1 つの Mutex 越しに、
メインスレッド（直接ペインの取り込み = `collect_pane_log_work`・閉じたときのフラッシュ =
`write_pane_log_close`・`tako logs status` ほか）と背景（器のペインの取り込み・器を kill する
直前のフラッシュ・全体上限の強制）の両方から使われる。以前は追記・ローテーション・全体上限の削除を
**Mutex を握ったまま呼び手のスレッドで**行っていたので、ディスクが詰まると:
メインスレッドの取り込み・閉じたときのフラッシュがその長さだけ GUI を止め（隔離 GUI で追記に
5 秒の遅れを注入すると `periodic_prep:pane_log が 5002ms`・閉じる IPC が 15,031ms）、背景が
握っている間は Mutex を取る口が待った（同じ注入で `dispatch:Logs が 9939ms`）。

- **マネージャーの Mutex の内側はメモリの操作だけ**。ファイルへの操作（追記・ローテーションの退避・
  全体上限の削除）は `WriteOp` にして `PaneLogWriter::submit` で書き手の列へ積む
  （`tako_core::pane_log_writer`）。`impl PaneLogManager` と `append_lines_to` の中で
  `std::fs` / `rotate` / `enforce_total_cap_at` を呼ばない
- **書き手のスレッドは 1 本で、積まれた順に実行する**。積むのは常にマネージャーの Mutex の内側
  なので、列の順 = 状態を進めた順 = ファイルの中身の並びは同期で書いていたときと同じ
  （ヘッダの要否はファイルの有無で書く時点に決める・ローテーションの退避も同じ列）。
  #2610 の layout.json の書き手（最新 1 件の合流）とは違い、追記なので**合流しない**
- **全体上限の強制は `queue_total_cap()` で積み、受け口はマネージャーの Mutex を放してから
  `.recv()` で待つ**（同期の `enforce_total_cap()` は無くした）。列に並ぶので、先に積んだ
  閉じたペインの最後の行とマーカーを書き終えてから消す（消した後で作り直さない）
- **終了（`on_app_quit`）は `flush_pane_log_writer(why)` で書き終わりを待つ**。直接ペインの
  クローズフラッシュを積んだ後・`flush_layout_writer` と同じ深さ（`quitting` でも待つ）・
  `cleanup_process_scoped` より前。待つ長さは修正前の同期の追記と同じで、1 秒を超えたら
  persist.log へ「ペインログの書き出しを Nms 待った」。`SIGTERM` の猶予（FR-5.17・5 秒）を
  超える詰まりでは修正前と同じく書き切れない
- 列に残る追記が `BACKLOG_DEFER_OVER`（16 MiB）を超えている間は取り込み（`apply`）を見送り、
  基準を進めない（次の取り込みが読み直す。読める量の上限を超えたぶんは省略マーカー =
  修正前に I/O で取り込みが止まっていた間と同じ）。閉じたときのフラッシュは見送らない
- 1 件が 1 秒を超えたら perf.log へ「ペインログの追記（背景）が Nms（メインスレッドは待っていない）」
  （パス・中身は出さない）。1 件の中の panic で書き手を止めない
- A/B は `TAKO_2618_LEGACY=1`（積んだ場で同期で書く = Mutex の内側・呼び手のスレッドで I/O。
  ゲートは `pane_log::issue2618_legacy()` の 1 か所）。単体テストの既定（`PaneLogManager::new`）も
  同期の書き手。番犬は `crates/tako-control/tests/issue2618_pane_log_io_offload_watchdog.rs`
  （上の約束の逆戻りを file:line で名指す）、順序・待たないこと・flush・見送り・panic・全体上限の
  順序は `pane_log_writer` の単体テスト

## 器のペインの PTY は attach クライアントを先に帰してから閉じる（Issue #2625）

器（tmux）のペインの PTY 直下の子は attach クライアントで、その tty は tmux サーバーも開いている
（クライアントが fd を渡す）。従来の閉じ方（`Msg::Shutdown` → `Pty` の drop = 読むのをやめる →
SIGHUP → 子を wait → 親側を閉じる）では、クライアントが抜けるときにサーバーがその tty へ書く
後始末の出力を誰も読まず、tty の**最後の close がサーバーの中**（`server_client_lost`）で約 600ms
戻らなかった（macOS の隔離 GUI で閉じるたびに外から打った `tmux ls` が 593〜606ms・tmux の sample で
1 秒のうち 482 サンプルが `server_client_lost → close`）。tmux サーバーは 1 本のスレッドなので、
その間は器のサーバー全体（他の器のペインの画面・tako が器へ打つ命令・`tako list` の器の一覧）が止まる。
tako のメインスレッドは止まっていない（同じ区間の `tako scrollback` は 9〜16ms）。

- **閉じ方は端末を起こした直後に決める**: `spawn_session` が器のペイン（`backend_session.is_some()`）の
  端末に `TerminalSession::hang_up_client_on_close()` を立てる。判断は
  `tako_core::tmux_backend::hang_up_client_on_close()` の 1 か所（unix・`backend::Choice::Tmux`・A/B でない）。
  閉じる経路（× / ⌘W / CLI / MCP / タブ・窓ごと）はすべて端末の drop を通るので、経路ごとに書かない
- **端末の drop は `Msg::HangUpAndDrain { child, limit }` を送るだけ**。子へのシグナルは drop から
  送らない（PTY のスレッドが子を回収した後なら pid が別のプロセスへ再利用されうる）
- **PTY のスレッドは閉じる知らせで抜けたときだけ、`Pty` を落とす前に `hang_up_and_drain` を通る**:
  子へ SIGHUP → 子の側が全部閉じる（macOS は EOF・Linux は EIO）まで親側を読み捨てる → 閉じる。
  読んだバイトは捨て、UI へイベントを送らない（漏れても #1857 の serial の照合と「端末の無いペイン」で捨てられる）。
  上限（`pty_loop::HANG_UP_DRAIN_MAX` = 2 秒）を過ぎたら回線を切ってから閉じる（下の #2803）。実測では SIGHUP から
  子の側が閉じるまで 10〜25ms、閉じた器が `tmux ls` から消えるまで 25〜60ms（修正前は 630〜700ms）
- 器なしのペインは下の #2634（`tako tmux open` のビュー）と #2803（素のペイン）。Windows（psmux = ConPTY には
  tty の close が無い）は従来どおり `Msg::Shutdown`
- A/B は `TAKO_2625_LEGACY=1`（ゲートは `tmux_backend::issue2625_legacy()` の 1 か所）。番犬は
  `crates/tako-control/tests/issue2625_backend_client_hangup_watchdog.rs`、閉じた後の出力を読み切ることは
  `tako_core::terminal` の単体テスト、実経路（止まり・fd・子プロセス・ゾンビ・終了と復元・直接ペイン・A/B）は
  `bash scripts/test-backend-close-2625.sh`
- **器なしの `tako tmux open` のペインも同じ順で閉じる**（#2634）: persist OFF のビューペインは PTY 直下の子が
  **利用者の** tmux サーバーの attach クライアント（ログインシェルの `-c` が exec する）なので、印が無いと閉じるたびに
  利用者の tmux サーバー全体が約 600ms 止まった（実測 592〜606ms・5/5 回）。`spawn_session` の同じ `if` に
  「`backend_session.is_none()` かつ `tmux_view_panes` に載っている」枝を足し、判断は
  `tmux_backend::hang_up_view_client_on_close()`（unix・`TAKO_2634_LEGACY=1` でない。器の種類は見ない =
  ビューは常に `tmux` を起こす）の 1 か所。**dispatch の `TmuxOpen` はビューの登録（`track_tmux_view`）を端末を
  起こす依頼（`attach_session`）より先に置く**（`spawn_session` はその登録を見て印を立てる）。器に包まれた
  ビュー（persist ON）は外側が器のクライアントなので上の器の枝が立てる（修正前から 6〜7ms）。
  GUI の終了（SIGTERM / ⌘Q）は端末を drop せず OS が PTY の親側を閉じる = tty が切れてから
  サーバーが閉じるので止まらない（器 3 枚で外からの `tmux ls` 7〜9ms）。終了の経路は変えない。
  番犬は `crates/tako-control/tests/issue2634_tmux_open_hangup_watchdog.rs`、実経路（tmux open の close の器なし /
  器あり・終了と起動し直し・A/B）は `bash scripts/test-tmux-open-quit-2634.sh`
- **器なしの素のペインも同じ順で閉じる**（#2803）: PTY 直下の子はログインシェルで、従来の閉じ方では
  シェルが SIGHUP で終わる間際に端末へ書いた出力を誰も読まない。zsh は前景のジョブ（`bash -c '…'`・bash の入口を
  持つ CLI）が残っていれば `zsh: warning: 1 jobs SIGHUPed` を書き、**セッションリーダーの exit は端末の出力が
  読まれるまで待つ**（macOS）ので、シェルは exit の途中（`ps` の STAT `?Es`）で、PTY のスレッドは `Pty` の drop の
  `wait4` で互いに待ち、プロセス 2 本・`/dev/ptmx` の fd・スレッドが GUI の終了まで残った（隔離 GUI の sample で
  PTY のスレッドが 17/17 `wait4`。前景が zsh から直接の `sleep`・`zsh -c` だと zsh は何も書かずに終わるので起きない）。
  `spawn_session` の同じ `if` に「`backend_session.is_none()` かつ `tmux_view_panes` に載っていない」枝を足し、判断は
  `pty_loop::hang_up_direct_on_close()`（unix・`TAKO_2803_LEGACY=1` でない）の 1 か所。
  **読み捨てが上限を過ぎたら、監視から外した後に回線を切る**（`PtyLoop::hang_up_line` = 親側の番号の中身を
  `dup2` で `/dev/null` に差し替える。番号は空けない）。`trap '' HUP` のシェルは SIGHUP では終わらず、回線を切らないと
  `Pty` の drop の wait が返らない（修正前から残っていた形）。回線断で子の側の read は EOF・write は EIO になる。
  HUP を無視して走り続ける子（`nohup` の形）は他の端末と同じく走り続ける。UI スレッドは閉じる知らせを送るだけ。
  GUI の終了の経路は変えない。番犬は `crates/tako-control/tests/issue2803_direct_pane_hangup_watchdog.rs`、
  実経路（Issue の対照表・HUP を無視するシェル / ジョブ・出力し続けるジョブ・A/B）は `bash scripts/test-direct-close-2803.sh`

## 機械全体の設定を倒す記録には「所有者」を書く（Issue #1373 / #449）

**`data_dir` の記録は複数の tako-app プロセスで共有される**（隔離されるのは
`TAKO_ISOLATED` / `TAKO_DATA_DIR` を立てたときだけ）。「書き換えるのはこのプロセスだけ」を
前提にした記録は、2 個目のインスタンスが起きた瞬間に前提が崩れる。

蓋閉じ継続（`lid-guard.json`。Windows の `GUID_LIDCLOSE_ACTION` を 0 へ倒し、元値を
そこへ記録する）で実際にこうなった:

- busy な A が倒す → idle な B の tick が `set_stay_awake(false, …)` で**A の記録**を読み、
  元値へ戻して記録を消す。A は自分の写しを信じて倒し直さないので、
  **A の画面は「有効」のまま実機は蓋を閉じると眠る**（macOS 側で #449 として直した事故と同型）
- 記録が素の `fs::write`（truncate → write）で、窓に当たった読み手が serde 失敗を
  「記録なし」へ丸め、倒した 0 を元値として記録し直す = **ユーザーの設定が永久に失われる**
  （#169 の三段連鎖がそのまま再現する）

### 書くときの決まり

- **記録に所有者（pid + 起動時刻）を持たせる**。`RecordOwner::current()` で書き、
  戻すのは「自分の記録」「所有者が死んでいる記録」「所有者を持たない旧形式」だけ。
  **生きた他プロセスの記録には倒す側も解除側も触らない**（相手が解除した次の tick で取り直す）
- pid だけでは**pid の再利用**を見分けられない。起動時刻
  （`procinfo::start_time_unix`）と対にして、食い違ったら「所有者は死んだ」と読む。
  所有者の側の起動時刻は**走っているものだけ**を採る（`process::live_start_time_unix`。
  Windows は終わった所有者の起動時刻も読めるので、直に読むと死んだ所有者を生きていると読む = #2284）。
  生死を判定できないときは**触らない側**へ倒す（語彙は `test_residue::Owner` の 1 実装）
- 所有権の判定は**probe を引数で受ける純粋関数**にする（`lid::claim_for`）。
  OS 依存を追い出しておかないと、Windows 実機の無い CI で分岐を 1 つも固定できない
- 「誰の記録か」と「何をするか」を分ける（`claim_for` → `decide` → 実行器）。
  入口（毎 tick 呼ばれる `set_stay_awake`）が直接 `restore` を呼ぶ形に戻さない
- 所有者の居ない記録を引き取るときは**必ず「戻してから倒し直す」**。
  倒れたままの現在値を元値として記録し直すと、ユーザーの設定が消える
- 書き込みは `config_io::atomic_write`、read-modify-write は `config_io::lock_exclusive` の下で
  **ディスクを読み直してから**（ロックは「書くと決まってから」取る = 上節）
- 読めない記録は「記録なし」へ丸めず `<name>.unreadable.bak` へ写して Err
  （#916 の作法。**元のファイルは触らない**）。丸めた先に待っているのが上の消失
- 記録の型は `migration_registry` の指紋へ載せる。フィールドを足すときは
  `serde(default)` で旧ファイルがそのまま読めるかを明示する

番犬は `crates/tako-control/tests/lid_guard_ownership.rs`（原子書き込み / 丸めない /
ロックの下で読み直す / 所有権を確かめてから戻す / 所有者を記録する / probe を注入する、の 6 本を
ソースで見て file:line で名指しする）と `platform::lid` の単体テスト（疑似プロセスの
probe で 4 通りの立場と判定表を固定する。**macOS でも走る**）。

## 起動時ロードの予算（Issue #1139）

AI が**起動した瞬間に強制ロードされるもの**には上限がある。書いただけの規約は守られない
（`~/.claude/CLAUDE.md` の「30 件超で archive を提案する」は 3 か月・332 エントリ積もるまで
一度も実行されなかった）ので、**数値を正本の表に置き、規約文をそこから生成し、CI で落とす**。

以下は生成物（正本 = `tako_core::context_budget`）。更新は
`TAKO_UPDATE_CONTEXT_RULE=1 cargo test -p tako-control --test context_budget`。

<!-- tako:context-budget-rule -->
### 絶対に読む範囲（`@import` してよいもの）

- **現在状態**（`activeContext.md` 型）: 80 行以内。「現在の対象 / 直近の観点 / 次の一手」だけを置く
- **作業ログ**（`progress.md` 型）: **直近 5 作業日 かつ 20 エントリ かつ 12 KB 以内**。
  1 エントリは「何を / どこを / 結果」の **3 行以内**にとどめ、詳細は git log・Issue・PR に委ねる
- タスクリスト 1 本（プロジェクトにあれば）

### アーカイブとする範囲

- 予算から外れたエントリは `progress-archive.md` へ **1 行**（`- YYYY-MM-DD #番号 一言`）で移す
- アーカイブは `@import` しない・普段は Read しない
- **90 日より古いアーカイブ行は消す**（git log・Issue・PR が正本なので情報は失われない）

### それ以外の上限

- エージェント規約（`AGENTS.md`）は **30 KB 以内**。長い注記・実測・罠は `.agent/` 配下の
  別ファイルへ出し、規約からは**バックティック参照**で案内する（`@import` にはしない）
- `@import` の合計は **40 KB 以内**
- 引き継ぎの運用メモは 80 行以内 / グローバル指示ファイルは 24 KB 以内
- master / solo の **system prompt は 24 KB 以内**。手順の詳細は
  `tako orchestrator guide <topic>` で必要なときだけ引く形にし、prompt には「いつ引くか」を残す
- そのうち **tako が作る部分は 18.5 KB 以内**で、残り **5.5 KB** は
  プロファイルの `prompt_blocks.append`（個人環境のルール）の取り分。追記がこれを超えると
  `tako migrate` が見出し境界へ `<!-- tako:on-demand -->` を入れ、その行より後ろは
  `tako orchestrator guide local-rules` で引く形になる（**内容は 1 文字も消さない**）
- **MCP で公開するツールカタログは 200 KB 以内**（`tools/list` の応答）。
  MCP を繋いだエージェント全員が起動時に名前 + 説明 + inputSchema の全文を受け取る
  tako 自身の生成物なので、超えたらツールを隠すのではなく 1 本ずつの説明文を短くする

### 機械強制

- `tako context-budget` で状態を確認し、`tako context-budget fix` で作業ログの移送を自動で行う
  （**冪等・本文は改変しない・全文は git 履歴に残る**）
- 自動で直せないもの（規約の肥大・`@import` の増殖）は `proposals` として直し方が返る
- CI の番犬がこの予算を検査するので、超えたまま merge できない
<!-- /tako:context-budget-rule -->

### 書くときの決まり

- **作業ログへ追記するときは 1〜3 行**。詳細は git log・Issue・PR・`.agent/plans/` に委ねる
  （1 エントリの行数超過は**自動では直せない** = 要約の捏造になるので、書く側が守る）
- 新しいファイルを `@import` へ足す前に、**毎ターン全文を読む価値があるか**を考える。
  無ければバックティック参照にする（`@.agent/architecture.md` と書くと毎ターン全文載る）
- 予算を超えたまま放置しない。`tako context-budget fix` は冪等なのでいつ流してもよい

## 作業ログの衝突は両方残す（Issue #1246）

`progress.md` は「全 PR が末尾へ 1〜3 行追記する」規約なので、worker が 6〜8 本並走すると
**rebase のたびに必ず衝突する**。#1232 / #1241 では解消し損ねたコンフリクトマーカーが
2 回 commit され、`AGENTS.md` から `@import` される先なので**毎ターンの起動時ロードに
そのまま載った**（トークンを浪費し、`context_budget` の件数・バイト判定もズラす）。

### 解き方

- **末尾追記どうしの衝突は、どちらも正しい。両方残す**。自版だけ残して他版を捨てると
  他の worker の 1 エントリが消える（#1244 は消えたぶんを内容突き合わせで復元した）
- 順序は日付順に整える。union が自動解決したときは**エントリ間の空行が詰まることがある**
  ので、`## 見出し` の前に 1 行入れる
- マーカー行（`<<<<<<<` / `|||||||` / `=======` / `>>>>>>>`）を 1 本でも残して commit しない。
  2 回とも「解消したつもりの取りこぼし」だったので、目視ではなく `git grep` で確認する

### 機械強制（2 段）

1. `.gitattributes` の `.agent/progress*.md merge=union` が**追記どうしの衝突を自動で
   両採用**にする（merge / rebase の両方で効く）。ここで衝突自体がほぼ起きなくなる
2. 残った取りこぼしは CI の番犬 `crates/tako-control/tests/context_budget.rs`
   `毎ターン読まれる_md_にコンフリクトマーカーが残っていない` が落とす。
   走査対象は `.agent/` 配下の md 全部 + `AGENTS.md` / `CLAUDE.md`

### union の限界（実測）

union が両採用にするのは**双方が同じ領域を書き換えた**ときだけ。一時リポでの実測:

| 形 | 結果 |
|---|---|
| 末尾追記 vs 末尾追記 | 衝突ゼロ・両方残る（merge / diff3 / rebase とも） |
| 移送（先頭を削る）vs 末尾追記 | 衝突ゼロ・**移送が守られ**追記も残る |
| 移送 2 本が同時 + それぞれ追記 | 同上（消えたエントリは戻らない） |
| **同じ領域を双方が書き換え** | **衝突を報告せず両方残す**（片方の削除が黙って取り消される） |

つまり日常の「末尾追記」「`tako context-budget fix` の移送」は安全で、危ないのは
**既存エントリの本文を書き換えながら片方がそれを消す**形だけ。union は衝突を報告しないので、
そういう編集をしたときは merge のあとに `tako context-budget` を 1 回叩いて確認する
（戻ったエントリは下の番犬が名指しで落とす）。

なお **union はその PR 自身の rebase では効かない**。属性は rebase 中に checkout されている
ベース側のツリーから読まれるので、この行が main に入った後の PR から効き始める。

### 戻ったエントリは番犬が見る。目視は補助（Issue #1645）

着地キューを 1 本ずつ rebase すると、`context-budget fix` の移送（古いエントリを**消す**）と
main 側の別 PR の移送が噛み合っても **git は衝突を報告せず auto-merge する**ので、
main で既にアーカイブ済みのエントリが `progress.md` へ黙って戻る（9/23 だけで 4 回。
**予算を超えなければ件数・バイトの番犬では落ちない**）。

- 判定の正本は `tako_core::context_budget::revivals`。鍵は `LogEntry::archive_line()` =
  `fix` がアーカイブへ書くのと同じ 1 行（(日付, Issue 番号) の組では同じ日・同じ Issue の
  別エントリを誤検出する。アーカイブに実在する）
- CI の番犬 `crates/tako-control/tests/issue1645_progress_revival_watchdog.rs` が
  `file:line` で落とし、`tako context-budget` / MCP `tako_context_budget` の
  violations にも同じ違反が出る。**rebase 後の目視は補助**
- **アーカイブ済みのエントリが戻った形は `tako context-budget fix` が直す**（#1675）:
  作業ログ側を落とすだけ（アーカイブの 1 行はそのまま・残すエントリの本文は 1 文字も変えない・
  予算より先に落とすので戻ったエントリが予算の枠を食わない）。落とすのは `revivals` の
  `fixable` な `Archived` だけ = 判定は check と同じ 1 実装。書く前に「残 + 移送 + 除去 = 前」と
  「除去したものの 1 行がアーカイブ（か `aged_out`）に在る」をデータで確かめ、合わなければ書かない。
  落とした件数と両側の行番号は persist.log へ（エントリの中身は載せない）。
  2 回目の `fix` は何も変えない
- `fix` が**触らない**もの（`fixable: false`・手で直す）: アーカイブに無い重複（本文が違いうる）と、
  同じ見出しで本文の違うエントリが作業ログに複数あってどれが戻ったものか決まらない形。
  直し方は 2 ファイルの復元:
  `git checkout origin/main -- .agent/progress.md .agent/progress-archive.md` で main の状態へ戻し、
  自分の 1 件を書き直してから push する
- `tako master` / `tako setup` の起動前 1 行も予算超過とは分けて名指しする（#1715）。
  `fix` で直る復活は「作業ログに rebase で戻ったエントリ: N 件」として `fix` の案内へ合流し、
  直らないものだけを「作業ログに rebase で戻った・重複したエントリ: N 件（fix では直らない）」と出す（#1675）。
  check の応答は直るものを `fixable` / `revived_fixable` に数えて `proposals` には載せず、
  項目の violations の `next_step` に `tako context-budget fix` を返す
- 既知の限界: 予算の移送が同じ見出しの 2 件（同じ日・同じ一言で本文が違う）を残す側と移す側へ
  分けると、次の `fix` は残った側を「戻ったもの」と読んで落とす（アーカイブの 1 行は移した側のもの
  と同じ文なので、表に残る形は後で移送したときと変わらない。#1645 の check も同じ形を名指ししていた）

### マーカーの例をドキュメントへ書くとき

番犬は**行頭の 7 文字ちょうど**のマーカーを見るので、例示はインラインコード
（`` `<<<<<<<` `` のように行頭に来ない形）で書く。`conflict_resolver_prompt.md` が同じ流儀。
行頭に置いた例は本物と見分けがつかないので、番犬は意図どおり落とす。
なお `=======` だけは Markdown の setext 見出しと同形なので、
**`<<<<<<<` が開いた領域の中にあるときだけ**マーカーとみなす（git は必ずこの順で書くので
検出力は落ちない）。

## 2 秒 tick の判定はペインの画面を UI スレッドで読まない（Issue #2647）

2 秒ごとの定期更新（`periodic_prep`）の 5 つの段 — エージェントのメトリクス（`refresh_agent_metrics`。#357）・
キュー滞留の救出（`drive_queued_message_recovery`。#572）・master の引き継ぎの知らせ（`drive_handoff_nudge`。#749）・
利用制限からの自動復帰（`drive_limit_autoresume`。#813）・ネット復帰の再開（`drive_net_autoresume`。#2112）— は、
以前はペインごとに UI スレッドで端末のロックを取って画面を組み、行を解析していた（エージェントのペイン 1 本あたり
1 tick に約 6 回のロック）。ペインの数に比例して重く（隔離 GUI・debug ビルド・偽のエージェント 24 本で 5 段の合計
p50 15.6ms / p95 23.0ms、うち利用制限の段が p50 11.9ms）、PTY のスレッドが出力の解析でロックを握っていれば
その間も待つ（本番の perf.log 10/28〜11/02 で `periodic_prep` の専有 247 件・平均 76ms・最大 492ms）。

- **UI スレッドはペインへの手を集めるだけ**（`tick_screens::plan`）: 対象のペインごとに `TerminalSession::access()`
  （`PaneAccess` = スレッドを越えられる手。#1200 / #2646 と同じ）と、何を読むか（キュー滞留・利用制限・ネット復帰の
  対象か）を写す。対象の数え方は段と同じ 1 実装（`limit_resume_targets` / `net_resume_targets`）を引く
- **背景で 1 ペインにつき 1 回のロック**（`tick_screens::read`）: `PaneAccess::alt_and_lines` で alternate screen の印と
  可視行のすべて（平文。`visible_lines` と 1 バイトも変わらない）を採り、各段の解析（メトリクス・キューのヒント・
  `limit_stop::classify_limit_stop`・ネットの判定）を済ませる。装飾つきの画面（入力欄の下書きの判定）と画面の外の
  履歴は、止まっている画面のときだけ採る。引き継ぎの閾値の設定（profiles/*.yaml）の読み直しもここ
  （控えの TTL 30 秒が 5 秒以内に切れる master で、mod / 画面 / transcript のどれかの ctx% が下限以上のとき）
- **解析の規則は 1 実装**: 各段は画面を `TickSource` 越しに読む。修正前の形（`TerminalSession` をその場で読む）と
  背景で採った 1 枚（`PaneTick`）の両方がこれを満たし、解析は trait の既定の実装を両方が通る（背景はそれを先に
  走らせて答えを持ち帰るだけ）。**判定（追跡・猶予・送るかどうか）は UI スレッドの各段が同じ関数で行う**ので、
  判定の結果と発火の時機は変わらない（利用制限は判定を `classify_limit_stop`（背景）と `observe_classified`
  （UI = ペインの記憶・構造化ソースの時刻を当てる部分）に分けた）
- **段の本体で端末を直に引かない**（`self.terminals.get(` を書かない）。画面は `screens.source(&self.terminals, pane)`
  から読む。採った後に開いたペインはその場で読み（判定の時機を変えないため。1 tick に数ミリ秒の窓で起きる）、
  採った後に閉じたペインは読まない。定期更新の外から段を呼ぶ経路（セルフテスト・ステータスバーのクリック）は
  `TickScreens::Live` を渡す = その場で読む
- A/B は `TAKO_2647_LEGACY=1`（計画を作らず各段がその場で読む = 修正前。ゲートは `tick_screens::legacy()` の 1 か所）。
  検証用の注入は `TAKO_2647_INJECT_READ_MS`（画面を読むロック 1 回ごとに待つ = PTY のスレッドがロックを握る状態の
  再現）。番犬は `crates/tako-control/tests/issue2647_periodic_prep_offload_watchdog.rs`（段が端末を直に引く・
  背景の読みを UI スレッドで呼ぶ・段へその場の読みを渡す・計画が画面や設定を読む・段が設定を直に読む・ゲートの
  2 か所目を file:line で名指す）、同じ答えを返すことは `tick_screens` の単体テスト、実経路は
  `scripts/test-periodic-prep-offload-2647.sh`

## 案内文の打鍵は正本から引く（Issue #1203）

画面 / CLI / MCP に出す文章へ `⌘K` / `Cmd+Enter` のようなキー表記を**直書きしない**。
GPUI の `cmd` は platform 修飾で、Windows では **Win キー**へ解決される（#585）。
`Win+K` は OS のキャストが開くので、案内どおりに押すと**別のことが起きる**。
このリポジトリ自身が `keybindings.rs:181-184` に同じ規約を書いていたのに、
2026-09-09 の Windows 実機レビューで 6 か所の直書きが見つかった（= 仕組みはあり、
通し忘れだけが問題）。

- **バインド表にあるキー**（パレット・保存など）は `keybindings::shortcut_hint_for(action, platform)`
  から導出する。案内文へ埋めるだけなら `tako_core::platform::keys`（`command_palette` /
  `save_preview` / `quit`）を引く。両者の一致は番犬
  `案内文の打鍵表記はバインド表と一致する` が **macOS / Windows の両方**について検査する
- **バインド表に無い「修飾 + クリック」「修飾 + Enter」**（確認スキップ・コミット確定・
  タスクの返答・設定の確定）は `keys::platform_modifier` / `keys::modifier_enter` /
  `keys::modifier_click_prefix` を引く。**両 OS とも表記を返す**（macOS = `⌘` / `Cmd`・
  Windows = `Ctrl`。`Option` ではない）。判定も同じ表の `keys::platform_modifier_active` を
  通すので、案内どおりに押せば効く。下の「「修飾 + クリック / Enter」の修飾キー」節を見ること
  （#1203 の時点では判定が Win キーを見ていたので Windows は `None` = 案内ごと落としていた。
  #1601 で判定を Ctrl へ移して揃えた）
- **リンクを開く「修飾 + クリック」**も同じ表（`keys::link_click` / `keys::link_modifier` は
  `platform_modifier` へ委ねる名前）。下の「リンクを開く修飾キー」節を見ること
- 判定はすべて **`Platform` を引数に取る純粋関数**。`cfg!` で分けると
  「Windows でどう見えるか」を macOS の CI で押さえられない（#515 と同じ方針）。
  そのため `key_bindings()` の表も `cfg` をやめ、`bindings_for(platform)` が
  両プラットフォームの表から選ぶ形にしてある（**張るキーの集合は不変**）
- 番犬は 2 本立て。`crates/tako-control/tests/ui_key_notation.rs` が**直書きの混入**を
  ソース走査で止め（規則 A = 案内文を組む場所 / 規則 B = render への直書き / 規則 C = clap のヘルプの
  doc comment と属性。#2854。記号の `\u{…}` エスケープ形は 3 規則とも同じ `mark_hits` で**値で読む**ので、
  `\u{21E7}` / `\u{21e7}` / `\u{021e7}` のどの綴りでも当たる = #2867）、
  `keybindings::tests::windowsの案内文にmacosのキー表記が出ない` が
  **組み上がった文言**を Windows 構成で検査する。前者だけだと「文言は正しいが
  Windows で嘘になる」を拾えず、後者だけだと新しい直書きを未然に止められない
- セルフテストの項目名（`check(cond, "visual-test md: ⌘C 相当の…")`）と
  実装の意図を書くコメントは対象外（画面に出ない診断文）。
  claude の TUI から採った fixture も同じ（tako の文言ではない）

## リンクを開く修飾キーは 1 箇所で決める（Issue #763）

ターミナルの URL / パス・PDF 注釈・Markdown・リリースノートの**リンク経路は
`keybindings::link_modifier_active` を通す**。GPUI の `Modifiers::platform` を
直読みすると、Windows では Win キーになって Win+クリックを要求する形になり、
OS のシェルに食われてユーザーはリンクへ到達できない（#763 の症状）。

- 判定の正本は `tako_core::platform::keys::link_modifier_active(platform, platform_key, control)`。
  **macOS = command のみ / Windows = control のみ**で、`platform || control` を素で書くのは駄目
  （macOS の Ctrl+クリックは右クリック相当なので、コンテキストメニューとリンク開きが同時に走る）
- 表記は同じ表を見る `keys::link_modifier` / `keys::link_click`（`⌘+クリック` /
  `Ctrl+クリック`）。MCP カタログ・CLI ヘルプへ `cmd+クリック` と直書きしない
- 合成マウスイベント（セルフテスト）の修飾も `keybindings::link_modifiers` から組む。
  `platform: true` を直書きすると**実装だけ Ctrl へ移って Windows のセルフテストが落ちる**
- 番犬は `crates/tako-control/tests/issue763_link_modifier_watchdog.rs`（4 規則:
  ホバー呼び出しの実引数 / クリック判定の `if` 条件 / マウスハンドラ本体 / 合成イベント）

## 「修飾 + クリック / Enter」の修飾キー（Issue #1601）

キーバインド表に無い「修飾 + クリック / Enter」の操作（ペイン / タブの × の確認スキップ・
git のコミット確定・ユーザー向けタスクの返答・設定の複数行欄の確定）は
**`keybindings::platform_modifier_active` を通す**。`Modifiers::platform` を直読みすると
Windows では Win キーになり、Win+クリック / Win+Enter は OS が持っていて押せない。

- 判定の正本は `tako_core::platform::keys::platform_modifier_active(platform, platform_key, control)`。
  **macOS = command のみ / Windows = control のみ**で、リンク（#763）と**同じ表**
  （`link_modifier_active` はここへ委ねる）。`platform || control` を素で書くのは駄目
  （macOS の Ctrl+クリックは右クリック相当）
- 表記は同じ表の `keys::platform_modifier`（記号 / 語）・`keys::modifier_enter`
  （`Cmd+Enter` / `Ctrl+Enter`）・`keys::modifier_click_prefix`（`⌘` / `Ctrl+`。後ろへ
  「クリック」を続ける 1 語の頭。macOS は #1203 からの `⌘クリック` のまま）。
  案内を組む `ui_text` の関数は修飾を `Option` で受けない（Windows で案内を落とす経路を作らない）
- MCP `tako_confirm_close` の説明はリンクと同じ `link_click()`（実行 OS の打鍵。
  スナップショットは `<link-click>` に伏せて比べる）
- 番犬は `crates/tako-control/tests/issue1601_platform_modifier_watchdog.rs`（4 規則:
  確認スキップのクリックの実引数 / `"enter"` の腕 / control を素で混ぜない / 案内は同じ表から
  実行 OS で引く）。判定の両 OS の答えは `keys` の単体、組み上がった文言の両 OS ぶんは
  `keybindings::tests`（`windowsの修飾操作の案内はctrlで出る` / `macosの案内文は従来の記号表記のまま`）、
  実画面は visual-test `TAKO_VISUAL_ONLY=modifier-hints-1601`（案内の 3 画面を `1601-*.png` へ書き出し、
  × の主修飾 / それ以外の修飾と、設定の複数行欄の素の Enter / 主修飾ではない修飾 + Enter / 主修飾 + Enter を
  窓の実の打鍵経路で押す。実行 OS の表で組むので macOS で回せば macOS の見た目と判定）

#2844 で残りの直読みも同じ表へ寄せた:

- **修飾キーを押しながらのファイルのドロップ**（ターミナルへ cd・プレビューの下のターミナルへパス入力。
  #415）も `keybindings::platform_modifier_active`（Windows は Ctrl+ドロップ）。ただし Explorer からの
  **外部ドロップ**は、GPUI が OLE の修飾（`grfKeyState`）を捨てて `window.modifiers()` を更新しないので、
  Windows ではドロップの間の Ctrl が届かない見込み（GPUI 側の制約・実機で未確認）
- **入力欄の `"v"` の腕**（タスクの返答欄・git のブランチ名欄・設定窓の編集欄）は
  `keybindings::paste_key_active`（正本 `keys::paste_key_active`）。macOS は修正前の答えのまま
  （⌘ が立っていれば貼る）、Windows は Ctrl+V / Ctrl+Shift+V だけで、**Alt（= AltGr）と Win が
  混ざったら当たらない**（AltGr+V の文字入力を奪わない）。素の `platform_modifier_active` へ寄せない。
  貼り付けの主経路はバインド表の `PasteClipboard` で、GPUI はアクションを `on_key_down` より先に配り
  伝播を止めるので、腕は表に無い組み合わせの受け皿（二重に貼らないことは `keybindings::tests` の
  `貼り付けはバインド表の経路と二重に発火しない` が `gpui::Keymap` の照合で両 OS の表を見る）
- **CLI のヘルプに打鍵を書くなら `keys` の表から実行 OS で引く**（`#[command(about = format!(…))]`）。
  clap の doc comment はそのままヘルプ本文になるのに、`ui_key_notation` はコメントを落として見るので
  `cmd+W` の直書きが素通りしていた。ペインを閉じる打鍵は `keys::close_pane`（`⌘W` / `Ctrl+Shift+W`）
- **#2854 で `tako edit` ほかのヘルプも同じ形にした**。組み立ては tako-cli の `help_keys`（`Platform` を
  引数で受けるので macOS の単体から Windows の文言も確かめられる）。編集の移動・削除の打鍵は
  **編集の打鍵表 `editor_keys::TABLE`（GUI の入口が引く正本）の先頭の打鍵**を `keys::editor_key` で引く
  （macOS = `⌥← / Home / Page Down`・`⌥⌫ / ⌘⌫` / Windows = `Ctrl+← / Home / Page Down`・
  `Ctrl+Backspace`。Windows に行頭までの削除の打鍵は無いので出さない）。検索欄の開閉は
  `keys::find_preview`（`⌘F` / `Ctrl+Shift+F`）、shift は `keys::shift`（`⇧` / `Shift`）。
  doc comment は打鍵を書かない説明にして、ヘルプ本文は `#[command(about = …, long_about = …)]` /
  `#[arg(help = …)]` で渡す（clap は明示の about / help を doc comment より優先する。本文が複数段落の
  ときは `long_about` も明示しないと doc comment の本文が `--help` に残る）
- 番犬は `ui_key_notation` の**規則 C**: clap の derive（`Parser` / `Subcommand` / `Args` / `ValueEnum`）を
  付けた型の範囲を切り出し、その中の doc comment と属性の文字列に macOS の打鍵表記（`⌘ ⌥ ⌃ ⇧ ⌫ ⌦ ⎋ ⏎`・
  エスケープ形・`cmd+` などの語形）があれば `file:line` で名指す。組み上がったヘルプは tako-cli の
  `issue2854_editのヘルプは実行osの表の打鍵を出す` が実行 OS で見る（Windows の CI ではヘルプ全体を辿り、
  macOS の記号が 1 つも無いことを確かめる）。打鍵と実際のバインドの一致は tako-app の
  `cliのヘルプが案内する編集の打鍵は実際に届く` / `案内文の打鍵表記はバインド表と一致する`（`FindPreview`）
- 番犬に規則 5（本番コードの `Modifiers::platform` の直読みは関数単位の凍結表 `KNOWN_PLATFORM_READS`
  の外で増やさない。表に載るのは主修飾を選ばない読みだけで、理由を添える）と規則 6（`PasteClipboard` の
  ハンドラは `propagate()` を呼ばない）を足した

## MCP カタログの説明文は AI が使える情報だけ載せる（Issue #1540）

`tools/list` の応答は **MCP を繋いだエージェント全員が起動した瞬間に全文を受け取る**
固定費で、予算表の中で最大（`AGENTS.md`「起動時ロードの予算」節）。
ここへ書く文は「AI がその場で行動を決められるか」だけで採否を決める。

### 書かないもの

- **Issue 番号（`#1234` / `Issue #1234`）**: AI は番号から Issue を引けないので、
  トークンだけ食って情報を運ばない。実測で 152 本中 83 本・195 箇所あった。
  **根拠は `catalog.rs` のソースコメント `// 出自: #…` へ残す**（情報は失わず、
  ロードされる文だけ軽くする）。番犬は
  `crates/tako-control/tests/mcp_catalog_snapshot.rs` の
  `mcp説明文にissue番号を書かない`（description / inputSchema の全文字列を見る）
- **歴史的経緯**（「かつては〜だった」「〜する手段がなかったが」）: 今の挙動だけ書く
- **他のツールにある背景説明の再掲**: 正本を 1 本決めて「読み方は tako_xxx の説明」と
  参照する（送達フロー `delivery` の項目説明は `tako_read_pane` が正本、
  選択肢ダイアログの番号縛りは `tako_orchestrator_respond` が正本）
- **引数ごとに繰り返す共通の但し書き**（`（set 時）` を 20 引数に付ける等）:
  ツールの description へ 1 回だけ書いて引数からは落とす

### 必ず残すもの（圧縮は削除ではない）

1. **いつ使う**（どんな状況で呼ぶツールか）
2. **何が返る**（応答のキー名と enum の受理値。AI が分岐に使うので略さない）
3. **前提ツール**（引数の出どころ。`tab` は `tako_list_panes`、`worker` は
   `tako_orchestrator_spawn` の返り値、といった導線）
4. **失敗時**（何がエラーになるか、`next_step` / `recommended_action` をどう読むか）

説明文から外した根拠・仕組み・経緯・例は捨てずに `.agent/mcp-catalog-notes.md` へ
ツールごとに原文で残す（#1711 で 156 本中 47 本、#1896 で 160 本中 38 本、#1905 で 162 本中 72 本を
短くしたときの置き場）。

### 書き方の番犬（Issue #1905）

- **行末 `\` の継ぎ目の前に半角空白を置く**: Rust の文字列の継続は次の行の先頭の空白を捨てるので、
  `…を返す\` + 改行 + `pane_id …` は「…を返すpane_id」になる（英字どうしなら語そのものが繋がる）。
  番犬は `crates/tako-control/tests/mcp_catalog_snapshot.rs` の
  `catalogの折り返しで和文と英字が空白なしに繋がらない`（catalog.rs の継ぎ目を `file:line` で名指す）と
  `mcp説明文で和文と英字が空白なしに隣り合わない`（他のファイルの正本から生成した案内文も含めた全文）
- **値ごとの意味を並べたら、enum の値を全部出す**: `status = … / init = … / link = …` のように
  `値 = 意味` / `値: 意味` を 2 つ以上並べた説明から 1 つ漏れると、AI はその値の使いどころを知れない
  （`tako_config_share` の `unlink` がそうだった）。並べていない自明な語（方向の right / down 等）は
  inputSchema の enum だけでよい。番犬は `crates/tako-control/tests/mcp_param_reachability.rs` の
  `意味を並べたenumの値はすべて説明に出る`（`extend_*` のような接頭辞 + `*` は挙げたものと数える）

### `next_step` を返すなら説明に読み方を書く

dispatch が `next_step` / `degraded` を返す経路は、**そのまま実行できる手順**を
文字列で持っている（`#1049` で「劣化を埋もれさせない」と決めた形）。
主たる利用者は AI なので、返す側のツールの説明に
「自分で手順を組み立てず next_step に従う」を明記する。現在の該当は
`tako_remote_status`（`degraded.reason` / `degraded.next_step`）/
`tako_context_budget`（`violations[].next_step`）/ `tako_setup_bootstrap`（`next_step`）/
`tako_orchestrator_profiles` / `tako_git_resolve_agent`（`remote_control_blocked.next_step`）/
`tako_orchestrator_spawn`（`launch_warnings[].next_step`）/
`tako_sessions`（`remote_link.next_step`）/ `tako_remote_folder`（`failed[].next_step`）/
`tako_ui_mode`（`pane_display_reason[].next_step`）。

## MCP カタログの enum は正本から生成する（Issue #1467）

`crates/tako-control/src/mcp/catalog.rs` の `"enum": [..]` は **MCP クライアントへの申告**で、
実際に受け取れる値（dispatch の `parse`）とは別の実装になっている。ここへ値を直書きすると、
**正本へ値を足した側は写しの存在を知らない**まま古くなる。壊れるのは動作ではなく申告なので、
CLI でも dispatch でも単体テストでも緑のままになる。

#1450 B2 が `PanelViewWire` へ `tasks` を足したときが実例。CLI の possible values は
`VALUES` から組み立てるので `tako panel --view tasks` は通り、`parse` も通るので寛容な
クライアントからは動いた。一方で `tako_panel` の `inputSchema` は
`["fleet","orch","git","tmux"]` のままで、**enum を尊重するクライアントは `tasks` を送れず、
enum を読んで選ぶエージェントはビューの存在自体を知れない**（設計原則 5 に反する）。

- 値の一覧を持つ型（`VALUES` / `ALL` / `all()`）が在るなら、カタログは
  **`enum_schema(正本, 説明)` で生成する**。`tako_panel` の `view` は
  `panel_view_schema()`（受理値 = `VALUES` + `LEGACY_VALUES`、案内文 = `values_hint()`）
- **説明文も正本に持たせる**。`PanelViewWire::summary()` は `match` なので、
  変種を足すとコンパイルが通らない = 値だけ増えて説明が古い状態にならない
- **旧称（後方互換だけで受理する値）は enum から落とさない**。落とすと、いま動いている
  クライアントが送れなくなる。案内文では「旧称」と明記して勧めない（#553 と同じ扱い）
- 正本が非公開・列挙 API が無いなどで生成へ寄せられない語彙は、番犬
  `crates/tako-control/tests/issue1467_mcp_enum_watchdog.rs` の `registry()` へ
  **`Bound`** として登録し、値が正本と一致することだけでも縛る。登録簿にある語彙と同じ
  値集合を登録簿の外が手書きで持ったら落ちるので、**写しは増やせない**
- カタログを変えたら `TAKO_UPDATE_MCP_SNAPSHOT=1 cargo test -p tako-control
  --test mcp_catalog_snapshot` でスナップショットを更新し、**差分が意図どおりか**を diff で
  確認する（公開契約の変更なので、通りすがりの更新をしない）

## docs の数値と Issue 参照は「正本から」「追跡先は open」（Issue #1547 / #1316）

docs は**数字と Issue 番号だけが静かに古くなる**。文章は読めば違和感が出るが、
「47 件」「128 個」「追跡: #984」は読んでも古いと分からないので、**機械で縛る**。

### 数値は正本から検査する

docs が名乗る件数は、数え直せるものなら必ず番犬に載せる。正本は
MCP ツール = `tako_control::mcp::tools()`、CLI コマンド = `tako-cli` の `enum Command`、
エージェント能力 = `tako_core::agent_support::MATRIX`。番犬は
`crates/tako-control/tests/docs_tool_inventory.rs` の 1 本にまとめてある。

- **同じページの中を全部見る**。#1547 のヒーロー統計は、本文が「152 個」と書いている
  そばで `<span class="tako-stat-num">128</span>` を配信していた（番犬は本文だけを見ていた）。
  数字を足す場所を増やしたら `Claim` / `CountClaim` も足す
- **「見つからない」も FAILED**にする。文面が変わって拾えなくなった番犬は、
  緑のまま何も守らない
- 手書きページに数字を書くくらいなら**生成ページへ寄せる**ことを先に検討する
  （`agent-support.md` / `windows-support.md` は生成物なので、この種のズレが構造的に起きない）

### Issue 番号は「追跡先」と「根拠」を分ける

| 種別 | 意味 | 状態 |
|---|---|---|
| 追跡先 | まだ残っている仕事の在り処 | **open でなければならない** |
| 根拠 | 済んだ調査・実装・実測の引用 | closed でよい（確定した事実として強い） |

書き分けは `pending(note, N)` の `N`（追跡先）と、`Note` 本文・`evidence` の中の
`#N`（根拠）。docs 側は生成器が追跡先だけを「追跡: [#N]」と書く。

閉じた Issue を追跡先に置いたままにすると、docs には「追跡: #N」と出るのに N を開くと
完了していて、**読む側（利用者・AI エージェント）が残りの仕事を辿れなくなる**。
#1547 の棚卸しでは #757 / #983 / #984 / #1033 / #1067 が閉じたあとも 13 マスが指し続け、
docs の Issue 参照 17 件のうち 10 件が closed だった。

- 元の Issue が閉じてもマスが `Pending` のまま残るなら、**残りを持つ open な Issue
  （無ければ親エピック）へ付け替える**。済んだ調査は `Note` 本文へ「#N で確認」の形で残す
- 検査は `scripts/check-docs-issue-refs.sh`（CI の `docs` ジョブ = docs だけの PR でも毎回走る。#2084）。`gh` が無い / 未認証の
  環境では検査せず抜ける（open かは GitHub に問う以外に知る方法が無く、ローカル作業を
  止める理由にならない）

### docs のビルドと検査は CI で通す

`astro build` は Cloudflare Pages が代行しているが、**代行はリポジトリの CI ではない**
（壊れたまま merge できてしまう）。CI の `docs` ジョブ（ubuntu・判定に関係なく毎回走る）で
`npm run build` + `npm run og:verify` + `node docs/scripts/verify-links.mjs` を通す。
以前は macOS ジョブの Rust より**前**に置いて、docs の壊れがビルド 40 分の後ろに隠れない
ようにしていたが、docs だけの PR で macOS ジョブを skip する（#2084）ので別ジョブへ出した
（並走するので隠れない性質も保たれる）。**docs の検査を macOS ジョブへ戻さない**
（docs だけの PR で一緒に skip される。`scripts/test-ci-change-scope-2084.sh` が落とす）。

内部リンクは**断片（`#見出し`）まで見る**。生成ページの見出しは件数で変わる
（`agent-support.md` の系統別の節は「対応が 1 件でもあるか」で文言が分かれる）ので、
手書きページからのアンカーが静かに切れる。**同じページ内の `href="#…"` も同じページの id と
突き合わせる**（#2898。見出しを改名すると本文と目次から「3. 節」へのリンクが静かに切れる。
以前は `/` 始まりだけを見ていて、#2889 で CI が緑のまま当たった）。空の `#` と `#_top`
（Starlight の目次の「概要」）は数えない。id は Starlight の見出しの id も、改名した見出しの旧 id を
残すために手で置いた `<div id="…" class="tako-anchor">` も同じに数える。dist の写しを検査するときは
`node docs/scripts/verify-links.mjs <ディレクトリ>`、判定の境界は
`node docs/scripts/test-verify-links.mjs`（CI の `docs` ジョブで `test-middleware.mjs` と並んで走る）が固定している。

配信の設定も同じジョブで見る（#1708）。`node docs/scripts/test-middleware.mjs` は
旧ドメイン転送（`docs/functions/_middleware.js`）が細工したホスト・ポート・パスでも
常に `https://tako.takushio2525.com` へ 301 することを、`node docs/scripts/verify-headers.mjs`
は `dist/_headers`（正本は `docs/public/_headers`）に HSTS・埋め込み禁止・CSP の基本指令が
載っていることを確かめる。後者は URL を渡すと本番のレスポンスヘッダも検査できる。
CSP でスクリプトの出どころを縛るなら、検索（Pagefind）の WebAssembly のために
`'wasm-unsafe-eval'` が要る（無いと検査が落ちる）。

検索向けの head と sitemap も同じジョブで見る（#1843）。`node docs/scripts/verify-seo.mjs` は
title / description の重複・canonical・noindex・構造化データ（トップの WebSite・各ページの
BreadcrumbList・「## よくある質問」節の `### 質問` から組む FAQPage）・sitemap が全ページを載せて
robots.txt から辿れることを確かめる。URL を渡すと配信中のサイトも検査できる。検索結果に出す
`<title>` を見出しと変えたいときは frontmatter の `seoTitle` に書く（見出し・サイドバー・OG 画像は
`title` のまま。末尾の「| tako」は `docs/src/starlightRouteData.ts` が付ける）。構造化データは
実態どおりのものだけを `docs/src/structuredData.ts` の 1 か所で組む（評価の無い
SoftwareApplication は書かない）。

## 対応状況ページはマトリクスの写しから組む（Issue #2104）

Windows 対応状況（`windows-support`）とエージェント別の対応状況（`agent-support`）の 2 ページは、
**ページ（md）をコミットせず、マトリクスの写し（`docs/src/data/windows-support.json` /
`agent-support.json`）をコミットする**。ページは docs のビルドが写しから組む
（`docs/scripts/support-pages.mjs`。`astro.config.mjs` の integration が build / dev の頭で呼ぶので、
Cloudflare Pages がどのコマンドで組んでも同じ。Pages のビルド環境には Rust も tako も無い）。

以前はページそのものをコミットしていて、2026-10-15 の 1 晩で 3 回、対応表の別々の行を直す並列の
PR が衝突した（#2095 で 2 回・#2099 で衝突 + CI の赤）。ページには**どの行を直しても書き換わる行**
（「全体」の件数・節ごとの件数・系統ごとの件数）と、対応表では離れているのに**ページでは隣り合う行**
があるため。しかも両側の件数の行が同じ値に変わると git は衝突させずに通し、merge 後の件数が
誤ったまま main の `--check` が赤くなる（`scripts/test-support-snapshot-merge-2104.sh` を
`TAKO_2104_GEN_REF=<修正前の ref>` で回すと再現する）。

- **写しに件数を持たせない**（ページが数える。`gen-*-docs.mjs` は数えた値が tako 本体の集計と
  一致することを確かめてから書く）。**1 行 = 1 フィールドに整形し、並びは対応表と同じ**
  （key の辞書順）。1 行 = 1 機能に詰めると、対応表で隣り合う 2 行を別々の PR が直したとき
  写しの隣り合う 2 行が変わり、git はそれを衝突として扱う
- **写しの並びは tako の出力の中のキーの並びに頼らない**（`support-pages.mjs` が決めた順で書く）。
  以前は serde_json の `preserve_order` が効くかどうかがビルドする crate の組み合わせ（feature の統合）で
  変わり、手元の `cargo build -p tako-cli` は agent のマスを辞書順、CI の workspace 全体のビルドは
  定義順で出していた。出力の並びを写したら CI の `--check` だけが落ちた（PR #2108 の初回）。
  #1829 でどのビルド形も定義順に揃ったが、出力の並びはコードの定義の順で対応表の並びとは別物なので、
  写しはこれからも出力の並びに頼らない。番犬は
  キーの並びを全部逆にした出力でも写しが同じことを見る
- 衝突が残るのは**同じ機能を両方が直す**とき・**対応表の同じ場所へ行を足す**ときだけで、
  これは対応表（`support.rs` / `agent_support.rs`）そのものも衝突する形。対応表の衝突を解いて
  `node scripts/gen-*-support-docs.mjs` で作り直せば解ける（写しを手で直さない）。
  行を足すときの分類（`support-pages.mjs` の CATEGORIES）は、同じ節の同じ位置へ並列で足すと衝突する
- 番犬は `scripts/test-support-snapshot-merge-2104.sh`（CI の `docs` ジョブ）。tako のスタブで
  別々の行を直す PR を 2 本模して merge し、後の PR が衝突しないこと・merge 後も `--check` が
  緑のことを見る
- ページを読む側（`docs/src/components/motion/windowsSupport.ts` の `?raw`・OG 画像の生成・
  promo の撮影）はビルドが組んだページを読む。ビルドを通らずにページを読むスクリプトを足すなら、
  先に `node docs/scripts/support-pages.mjs` を呼ぶ（`generate-og.mjs` / `scripts/promo/lib.sh` と同じ）
- 置き場の変更は docs のリポジトリ内のファイルの話で、利用者の設定・データ（#916 の自動
  マイグレーションの対象）には当たらない

## 個人情報を現行コードへ書かない（Issue #927）

tako は public リポなので、**実ユーザー名・実ホームパス・実ホスト名・実メールアドレス・
実アカウント ID をソース・ドキュメント・スクリプト・設定サンプルへ置かない**
（グローバル規約の最重要ルール。git 履歴は書き換えない = 過去の確定判断）。

混入経路はほぼ 1 本しかない: **実機で採取した出力をそのまま貼る**。
ペインの capture・PowerShell のプロンプト行・`HOME` / `USERPROFILE` の値・
`claude` の TUI バナー（2 行目が cwd）が典型で、#927 の 4 ファイルは全部これだった。

### 書くときの決まり

- ホームパスの名前は**既にあるプレースホルダを使い回す**:
  `testuser` / `winuser` / `山田` / `me` / `u` / `x` / `alice` / `First Last` 等
  （一覧の正は `crates/tako-control/tests/no_personal_data.rs` の `PLACEHOLDER_NAMES`）
- 新しい名前を増やすのは**架空だと一目で分かる語**のときだけ。増やしたら
  `PLACEHOLDER_NAMES` へ追記する（追記しないと番犬が落ちる）
- 実機の採取物を貼るときは、貼る前にユーザー名・ホスト名・パスを置換する。
  置換しても技術的な意味が変わらない（区切り文字・空白の有無・非 ASCII か、が要点）

### 番犬（`crates/tako-control/tests/no_personal_data.rs`）

2 本立てで、片方だけでは穴が残る。

| 検査 | 何を見る | どこで効く |
|---|---|---|
| ホームパス形の名前はプレースホルダだけ | `/Users/<名前>` / `/home/<名前>` / `C:\Users\<名前>` の `<名前>` | **CI**（誰のマシン由来でも落ちる） |
| このマシンの識別子がリポに出ていない | `HOME` / `USERPROFILE` の basename・`USER` / `USERNAME`・ホスト名を**環境から作って**全文検索 | **手元**（値を貼った人のマシンで落ちる） |

パス形になっていない素の語（#927 の `contains("<実ユーザー名>")`）は 1 では
構造的に見えないので 2 が要る。逆に他人のマシン由来の採取物は 2 では見えないので 1 が要る。
1 は**展開の続き**の `/home/`（`"$dir/home/.cache"` / `"${dir:?}/home/.cache"`。直前が識別子の文字か
`}`）を砂場のパスとして見ない（`${dir:?}` の形は #2306 で rm に揃えた）。

**検出語のハッシュをリポに置かないこと。** ユーザー名のような短く形の決まった語の
SHA-256 は総当たりで戻せるので、除去したはずの値を別の形で public リポへ置くことになる。
CI で特定の語も見張りたいときは `TAKO_PII_TERMS`（`,` 区切り・GitHub secret 経由）で
外から渡す。

### 走査するのは「public リポに出るファイル」だけ（Issue #1035）

`git check-ignore` が「**未追跡かつ ignore 済み**」と判定したファイルは走査しない。
`.claude/settings.local.json` のようにツールが手元で自動生成する設定で番犬が恒久的に
赤くなると、「落ちていても気にしない」を誘発して**本物の混入を見逃す**方向に働くため。

- **`.gitignore` へ書いて隠す抜け道は塞がっている。** `check-ignore` は既定で索引を見るので、
  一度追跡下に入ったファイルは ignore パターンに一致しても走査から外れない
  （**`--no-index` を付けてはいけない**）。**ignore で隠したものは tracked 検査（検査 1）が
  最後の砦**で、これは CI で効く
- `git` が無い / リポジトリの外では絞り込まず**全部走査する**（安全側）。
  絞り込みの有無は `[#1035]` の行で毎回 stderr に出る
- 未追跡でまだ ignore もされていないファイル（作りかけの作業物など）は走査に残る。
  それで落ちたときは失敗メッセージが「CI は緑のままなので手元のファイル側を直す」と案内する

### 配布物も同じ基準で見る（Issue #1848）

リポジトリの外へ出る**ビルド成果物**にも混入経路がある。v0.8.24 の macOS 版は、バイナリに
ビルド機のホームパスが約 1,400 箇所（依存 crate・std のソースパス = panic の位置情報と、
gpui のシェーダー = metallib）入り、署名の名義（Apple Development 証明書 = 個人名）も
`codesign -dvvv` で誰でも読めた。

- パスは `scripts/build-app.sh` がビルドの間だけホームを `~` へ付け替える
  （`--remap-path-prefix` と `scripts/lib/xcrun-remap/xcrun`）。**パスはリポジトリに書かず
  環境から組み立てる**（`.cargo/config.toml` へ書くとそのパスが public リポに入る）。
  `env!("CARGO_MANIFEST_DIR")` は付け替えが効かないので、release に入るコードでは使わない
  （テスト・`visual-test` feature の中は可）
- 署名は既定で ad-hoc（DR は #54 で identifier 固定なので TCC は保持される）
- 検査は `scripts/lib/bundle-privacy.sh` の `check_bundle_privacy` 1 本で、`build-app.sh` の
  署名の後と `release.sh` の zip の直前が呼ぶ。語は検査 2 と同じく**環境から作り**
  （`HOME` / `USER` / `id -F` / `TAKO_PII_TERMS`）、**見つけた値はログへ書き戻さない**
  （種類・件数・場所と伏せ字の Authority だけ）。テストは `bash scripts/test-bundle-privacy-1848.sh`。
  仕組みの詳細は `.agent/release.md`「配布物に個人情報を入れない」

## 窓を出す検証はユーザーの画面に出さない（Issue #1141）

隔離 GUI（`TAKO_ISOLATED=1` の tako-app・セルフテスト・visual-test・収録）は検証のたびに
何度も立つ。既定のままだと**ユーザーのメイン画面の前面に窓が出て作業を妨げる**ので、
常設の仮想ディスプレイ（既定名 `tako-vd`）へ逃がす。

**検証スクリプトから隔離 GUI を立てるなら、起動はヘルパの 1 行を呼ぶ**（#1490）:

```sh
. "$REPO_ROOT/scripts/lib/isolated-gui.sh"
isolated_gui_bins visual-test || exit 1   # TAKO_BIN / APP_BIN を決め、今の木から求める feature で建てる（#1643）
launch_isolated_gui "$TMP/app.log" || exit $?   # 印と面の指定の判定 → ensure → uuid の突き合わせ → 起動（pid は $ISOLATED_GUI_PID）
wait_isolated_gui "$TMP/app.log"      # 起こした GUI へ `tako list` が通るまで待つ（任意。本番へは届かない = #2598）
stop_isolated_gui                     # 自分で起こした pid だけを落とす
```

`launch_isolated_gui` は**起動の直前に毎回 `ensure` を通す**。これが要点で、
**蓋閉じ運用の `tako-vd` はアイドルで眠り、眠った面は tako から見えなくなる**ので
（下の #1160 の項）、冒頭で 1 回だけ起こす形では長い検証の途中や 2 回目の起動で
「GUI が立たない」で止まる（#1487 の worker が同じ検証に 3 回失敗した）。
`ensure` は冪等（常設の面を作り直さない・消す機能は無い）なので毎回通して困らない。
起動ごとに env を足すときは `launch_isolated_gui "$TMP/app-legacy.log" TAKO_1487_LEGACY=1`、
窓の矩形が要るときは `ISOLATED_GUI_BOUNDS=100,50,1400,900`（既定は指定なし =
置き先の中央 960x600 のまま。窓の実寸を測る検証の実測値を動かさないため）。
落とすのは `stop_isolated_gui` = **自分で起こした pid だけ**で、
`pkill -f tako` のような名前一致は本番 GUI と他 worker に当たるので使わない。
**`stop_isolated_gui` は GUI のペインのプロセスが終わるまで待ってから返す**（#2588）。GUI が
終わると PTY が切れてペインのシェルへ SIGHUP が届くが、シェルは終わる前に書く（zsh は HUP で
履歴を保存する = 一時の HOME の `.zsh_history`）。GUI の pid だけを待って返していた頃は、直後の
`rm -rf "$TMP"` とその書き込みが競って「Directory not empty」で落ち、exit-guard の trap の中の
`set -e` で PASS / FAIL 0 のまま rc=1 になった（`test-remote-launch-1449.sh`）。待つのは GUI を
落とす前に控えた「GUI とは別の端末を持つ子孫」（= ペインのシェルとその子）だけで、端末を持たない
子（GUI が起こす remote daemon・言語サーバ）は巻き込まない。上限（`ISOLATED_GUI_PANE_EXIT_TRIES`・
既定 5 秒）を過ぎて居座るものは、控えた pid のうち起動時刻が一致するものだけへ TERM → KILL を
送る。だから**呼び手は返った直後に一時 dir を消してよく、待ちや rm の打ち直しを自前で足さない**。
番犬は `crates/tako-control/tests/issue2588_stop_waits_pane_exit.rs`（zsh の `zpty` で PTY を握る
偽の GUI に本物の `stop_isolated_gui` を当て、ペインを待たずに返る逆戻りを file:line で落とす）。

**バイナリは `isolated_gui_bins [feature …]` が毎回今の木から建てる**（#1643）。鮮度と feature の
判定は cargo の fingerprint に任せる（最新なら cargo は何もしない）。以前は 2 本のどちらかが
**無いときだけ**素のビルドを走らせていたので、① 先に `--features visual-test` で建てた tako-app を
素のビルドで上書きし ② 2 本が在れば rebase 後も前の版で走った。だから**呼び手は tako-app を
自前で `cargo build` しない**（求める feature は入口へ渡す。visual-test の節を回すなら
`isolated_gui_bins visual-test`）。別のバイナリで回すときは `TAKO_BIN` / `APP_BIN` を渡す
（差し替えたものは建てない）。ビルドは利用者のホームで回すので、HOME を差し替えた後に
呼んでもツールチェーンを取り直さない。番犬 `issue1490_isolated_gui_launch_watchdog` の
21〜27 が偽の cargo の砂場と呼び手の走査で落とす。

**面を用意できなければ起動しない**（#1744）。`ensure` が失敗した・成功と言ったのに面が
OS の一覧に無い（`bounds` で読み戻す）ときは、`launch_isolated_gui` は窓を開かずに
**終了コード 4**（tako 本体の「窓を開かずに終わる」と同じ番号）で返し、stderr へ
「未実測: …（理由）」を 1 行出す。以前は「起動は続ける」で素通しする作りで、面の指定を
持たない起動が tako の暗黙の既定に乗って**ユーザーの画面へ窓が出うる**潜在経路があった
（この道で窓が出た実例は確認されていない）。
蓋閉じ + ディスプレイスリープでは `ensure` が面を起こせないのが日常なので、
**呼び出し側は必ず `|| exit $?` で止め、報告に「未実測」と書く**（関数の中でも `exit` で
止める。`|| return 1` は呼び手が戻り値を捨てると 4 が消える）。一部の段だけ未実測にして
続けたいときは `launch_isolated_gui … || GUI_RC=$?` で受けて自分で明記する
（`test-setup-check-single-source-1505.sh` の C/D 段）。未配線の機（器が無い・CI）でも
同じで、**既定の面で続行する道は作らない**。`TAKO_DISPLAY` を手で渡しても面を用意できなければ
起動しない（狙いが `tako-vd` なら見失っているし、別の面ならユーザーの画面へ出す）。

**`tako-vd` 以外の面の明示は通さない**（#1760）。`launch_isolated_gui` は
GUI へ渡す `TAKO_DISPLAY`（呼び出し側の `VAR=VAL` → export → 既定の `tako-vd` の順で 1 つに
決めた値）を**面を起こす前に**判定し（#1783）、通さない値なら窓を開かずに**終了コード 2**で返して
stderr へ「ERROR: TAKO_DISPLAY=… は通さない…」を 1 行出す（4 = 未実測とは分ける。書き方の誤りを
未実測と読ませない。面を用意できない機でも 2 になる）。**uuid の記録との突き合わせだけは面を起こした後**
（記録は `ensure` の締めが書くので、起こす前に読むと初回や面の作り直しでいまの `tako-vd` の uuid を断る。
起こす前は uuid の形だけを見る）。通すのは表の上 4 行だけで、opt-in で別の面を通す口は作らない:

| 値 | 通すか | 理由 |
|---|---|---|
| `tako-vd`（大文字小文字・前後の空白は無視） | 通す | tako は名前で `tako-vd` に当てる |
| `ensure` が記録した `tako-vd` の uuid | 通す | 記録が無い・違う uuid は通さない（突き合わせは面を起こした後） |
| 空（`TAKO_DISPLAY=`） | 通す | tako の定義で未指定 = 検証用の既定で `tako-vd` を探す |
| `index:N` / `N`（N ≥ 100） | 通す | 実在し得ない面。tako は見失って窓を開かずに 4 で終わる |
| `0` / `index:1` など N < 100 の index | 通さない | 並びは起動までに変わりうる。`tako-vd` を指していても通さない |
| 別の面の名前・当たらないはずの名前 | 通さない | 名前が読めない瞬間もあり、その名前の面が無いことを確かめられない |

「わざと当たらない面」を指したい検査は `TAKO_DISPLAY=index:999` を使う
（`test-display-uuid-1697.sh` の ④）。面の名前は面を用意する係と同じ `TAKO_VD_NAME` だけを見て、
ヘルパ側で別に差し替える口（旧 `ISOLATED_GUI_DISPLAY` の上書き）は無い。

**`TAKO_VD_NAME` に物理画面の名前を渡しても `tako-vd` と見なさない**（#1783）。面の名前の正本が
`TAKO_VD_NAME` なので、以前はそこへ内蔵ディスプレイ等の名前を入れると `ensure` がその面を成功で返し、
ヘルパもその名前を通していた（名前 1 つの取り違えで物理画面を指せる口）。`ensure` の締めは最初に
「器が作った仮想ディスプレイか」を確かめ、**内蔵（`CGDisplayIsBuiltin`）**か**器の仮想スクリーン一覧に
その名前が無い**なら**終了コード 3** と理由 1 行で断る（uuid の記録・Main 保護へ進まない）。器に聞けず
確かめられないときも通さない（1）。ヘルパは 3 を「使い方の誤り」として**終了コード 2**で返し、stderr へ
「ERROR: TAKO_VD_NAME=… は仮想ディスプレイではない…」を 1 行出す。`TAKO_VD_NAME` を上書きしてよいのは
器が作る（作った）仮想ディスプレイの名前だけ。

**器に作らせる・繋がせるのは常設の `tako-vd` だけ。`bounds` / `status` も物理画面を断る**（#1817）。
以前の `ensure` は、OS の一覧に居ない名前なら**どんな名前でも**器に仮想スクリーンを作らせて繋いでいた
（存在しない名前・打ち間違い・大文字違い・蓋閉じで一覧に居ない内蔵の名前でも。作った面は器の一覧に
載るので #1783 の判定も通って成功した）。作る・繋ぐ道は**器に触る前に**名前が `VD_DEFAULT_NAME`
（= `tako-vd`。Rust の `DEFAULT_VIRTUAL_DISPLAY_NAME` と同じ綴り）と**完全一致**かを確かめ
（純関数 `vd_create_verdict`）、違えば BetterDisplay を起動もせずに**終了コード 3** と理由 1 行で断る
（ヘルパ経由なら #1783 と同じく 2）。器がすでに作って繋いである別名の面を使うのは止めない
（締めの判定が見る）が、**繋がっていない別名の面を繋ぐこともしない**（繋ぐと画面構成が変わる）。
接頭辞（`tako-vd-…`）を許さないのは、一時の名前の面は孤児になって器から消せない（下の #1150 の項）うえ、
番犬が「本物の係へ落ちても実機に触れない」ために使う実在しない名前（`tako-vd-watchdog-*-absent`）まで
作らせてしまうため。呼び手の名前（2026-10-18 の grep）:

| 呼び手 | `TAKO_VD_NAME` | 扱い |
|---|---|---|
| `isolated-gui.sh` / 手で 1 回起こす / セルフテスト / `promo/lib.sh`（`TAKO_PROMO_VD_NAME` の既定） | `tako-vd`（既定） | 作る・繋ぐ（従来どおり） |
| `issue1490_isolated_gui_launch_watchdog` / `verification_isolation_watchdog` | `tako-vd-watchdog-1744-absent` / `-1970-absent` | 作らない（偽の係を注入する番犬。本物へ落ちても器に触らず 3） |
| 手で器に作った別名の面（収録の別舞台など） | 任意 | 繋がっていれば使う。作る・繋ぐのは手で（`DISPLAY CHANGE` を宣言して） |

`bounds` / `status` / `move-window` も締めと同じ判定（`vd_virtual_verdict`）を通す。座標は検証
スクリプトが窓の置き場に使うので、物理画面の名前には**座標を返さず終了コード 3**（`bounds` /
`move-window`）、`status` は「`<名前>`: 仮想ディスプレイではない（理由）」と出して 3（Main 保護も
「判定しない」）。確かめられないとき（器が走っていない・応答しない）は「確かめられない」で 1。
この 3 つは読むだけ（と当座の AX）なので**器を起動しない**（`--no-launch`。走っていれば 1 回だけ聞く）。
番犬は `crates/tako-control/tests/virtual_display_watchdog.rs` の 11・12（本物の `virtual-display.sh` を
`/bin/bash` で走らせ、画面・器・AX をスタブにして見る）+ `scripts/test-virtual-display-guard.sh` の
Test 23〜25。

**検証用 GUI の印（`TAKO_ISOLATED`）は偽にできない**（#1784）。`launch_isolated_gui` は GUI へ常に
`TAKO_ISOLATED=1` を渡し、`TAKO_DISPLAY` と同じく呼び出し側の `VAR=VAL` より後ろに置く（以前は
既定を前に置いていたので、呼び出し側の `TAKO_ISOLATED=0` がそのまま届いて検証用 GUI として扱われず、
面の指定を見失うと窓を開かずに終わる #1697 の道ではなく既定の面 = ユーザーの画面へ落ちた）。
呼び出し側が偽を渡したら（値は `VAR=VAL` → export の順で 1 つに決める）、**面を起こす前に**窓を開かずに
**終了コード 2**で返し、stderr へ「ERROR: TAKO_ISOLATED='…'（出どころ）は tako では偽と読む…」を
1 行出す。面の指定の誤りと同じ「使い方の誤り」で、面を起こす前に見るのは面を用意できない機（CI）でも
4 = 未実測に紛れさせないため。真へ書き換えて続行しないのは、偽を求めた検査を隔離の挙動で測って
PASS と読ませないため。真偽の読み方は tako の `is_verification_gui` と同じ集合で、番犬が突き合わせる:

| 値（引数でも export でも同じ） | 扱い |
|---|---|
| 渡さない | 通す（GUI へは `1`） |
| `1` / `true` / `on` | 通す（GUI へは `1` に揃えて渡す） |
| 空（`TAKO_ISOLATED=`）・`0` / `false` / `yes` / `TRUE` / ` 1` など上記以外 | 通さない（tako が偽と読む。大文字小文字・前後の空白も区別する） |

番犬は `crates/tako-control/tests/issue1490_isolated_gui_launch_watchdog.rs`。
`scripts/test-*.sh` に `target/…/tako-app` / `cargo run -p tako-app` /
`TAKO_DISPLAY=tako-vd` の直書き・手書きの背景起動・手書きの `ensure` が生えたら
file:line を名指して落ちる（除外はヘルパ自身と `test-virtual-display-guard.sh` だけ）。
起動の失敗を拾っていない呼び出し（#1744）と、ヘルパが面を用意できないのに起動する形、
`tako-vd` 以外の面の明示を通す形（#1760）、偽の `TAKO_ISOLATED` を通す形・GUI へ届く印が `1` で
ない形（#1784）、面の指定の判定が面を起こした後へ戻る形・係の「物理画面」（3）を未実測（4）と読む形
（#1783）も落とす（後の 4 つはヘルパを `/bin/bash` で実際に走らせ、`ISOLATED_GUI_VD` で
偽の係を注入して偽の GUI が起きないこと・受け取った env・係の `ensure` が呼ばれたかを見る）。
`ensure` 自体が物理画面の名前で断ることは `crates/tako-control/tests/virtual_display_watchdog.rs` が
本物の `virtual-display.sh` を画面と器のスタブの下で走らせて見る。

**隔離 GUI は本物の claude・本番の tako へ届かない既定で起こす**（#1970）。検証は本番 tako のペイン
（= worker の claude の中）から起こされるので、何もしなければ GUI は本番の env を丸ごと受け継ぎ、
その子（ペイン・自動リネームの `claude -p`・mod）へ配る。#1966 の worker は、自動リネームが本物の claude
（既定の設定 dir = 本物の認証と会話記録）を起こし、本番の mod の env が一時の claude に載る形を踏んだ。
`launch_isolated_gui` は起動ごとに次を既定にする（**呼び出し側が並べた `VAR=VAL` が常に勝つ**）:

| 既定 | 中身 | 外す・変える書き方 |
|---|---|---|
| 本番の env を渡さない | `ISOLATED_GUI_DROP_ENV` を `env -u` する。制御プレーン（`TAKO_SOCKET` / `TAKO_TOKEN` / `TAKO_MCP_URL` / `TAKO_PANE_ID` / `TAKO_TAB_ID`）・器（`TAKO_OSC_SINK` / `TAKO_BACKEND_SOCKET`）・mod（`CLAUDE_CODE_PLUGIN_DIRS` / `TAKO_CLI`）・`TAKO_ORCHESTRATOR_ROLE`・`TAKO_ORIG_ZDOTDIR`・呼び出し元の claude のセッションの印（`CLAUDECODE` / `CLAUDE_CODE_SESSION_ID` など） | 同じ名前を並べればその値が届く |
| 自動リネームを止める | `TAKO_AUTO_RENAME=0`（export された値は尊重する） | `TAKO_AUTO_RENAME=1 TAKO_CLAUDE_BIN=<偽の claude>` を並べる（`test-solo-tab-title-2127.sh`） |
| 本物の `pmset` を打たせない（#3142） | `TAKO_2904_FAKE_PMSET` を、ログの置き場の隣の空の dir `isolated-pmset` へ向ける（`SleepDisabled` = 0・sudoers 未登録と読む）。蓋を閉じて外部ディスプレイで使っている利用者の画面を、#3142 より前のバイナリの `pmset displaysleepnow` が起動のたびに消してロックするのを防ぐ | 偽の `sudo` などを置いた自分の dir を並べるか export する（`test-sync-arm-offload-2961.sh`。空の export は未指定と同じ） |
| 本物の claude の設定 dir を使わせない | export された `CLAUDE_CONFIG_DIR` は使わない。GUI の HOME が一時の dir なら外すだけ（claude はその HOME の `.claude`）、利用者のホームのままならログの置き場の隣の一時 dir（`$ISOLATED_GUI_CLAUDE_CONFIG_DIR`） | 本物の認証で実物の claude を動かす検証だけが `CLAUDE_CONFIG_DIR="$CCD"` を並べる（`test-claude-mod-1879.sh` ほか mod の 4 本） |
| 既定の `.zshrc` | GUI の ZDOTDIR（無ければ HOME）が利用者のホームの外で、zsh の rc が 1 つも無ければ固定プロンプト（`tako %1~ %% `）の `.zshrc` を置く。zsh の初回設定メニューが `tako send` の入力を食う（#1945）・画面に実ユーザー名を出さない（#927） | 自分の rc を先に置けば書かない |
| 発見の置き場を決める（#2598） | GUI へ届く `TAKO_DISCOVERY_DIR` が空ならログの置き場の隣の `isolated-discovery`（`$ISOLATED_GUI_DISCOVERY_DIR`）。待ち（`wait_isolated_gui` → `iso_cli`）は同じ置き場を読み、この GUI へだけ繋ぐ | `TAKO_DISCOVERY_DIR=<dir>` を並べるか export する（空の指定は未指定と同じに読む） |
| ペインの zsh に利用者の rc を読ませない（#2627） | rc を読む dir（並べた / export された `ZDOTDIR`、無ければ `HOME`）が利用者のホームの中（か確かめられない）なら、ログの置き場の隣の `isolated-zdotdir`（`$ISOLATED_GUI_ZDOTDIR`。既定の `.zshrc` だけ）を `ZDOTDIR` として**並べた値より後ろに**置く。呼び手の一時の HOME / ZDOTDIR の rc はそのまま読む | 利用者の rc が要る検証だけ `TAKO_ISO_USER_RC=1` を並べる（export でもよい）。その行か直前の行に `# tako:user-rc-ok <理由>`（下の箇条） |

- **#2570 以後は GUI 自身も起動の最初にペインの中でだけ意味を持つ env を外す**（正本
  `tako_core::host_env::STRIP`・FR-2.1.5）。`ISOLATED_GUI_DROP_ENV` は #2570 より前のバイナリのために残し、
  **載せる名前は `STRIP` にも載せる**（番犬 `issue2570_inherited_pane_env_watchdog`）。GUI が外さない
  隔離の指定（`TAKO_DATA_DIR` / `TAKO_TMUX_SOCKET` / `TAKO_SESSIONS_FILE` ほか = `host_env::KEPT`）は
  ペインへそのまま届くので、**ペインの中から隔離 GUI を起こすときは置き場とソケットを明示する**
  （明示しないと起こした側の GUI の置き場を共有する）
- **remote daemon（`tako remote serve`）も起動の最初に同じ正本で外す**（#2582・FR-2.1.6）。外すのは CLI の
  `main` の門（`remote::is_serve_invocation`）を通った起動だけなので、**daemon を起こす引数は
  `remote::SERVE_ARGS` を使い、直書きしない**（番犬 `issue2582_daemon_inherited_pane_env_watchdog`）
- **HOME を本物のままにした起動でも、ペインの zsh に利用者の rc を読ませない**（#2627）。ペインは
  ログイン zsh なので、以前は利用者の rc（pyenv / fnm / conda の初期化）がペインごとに走った。GUI が
  終わると PTY が切れてペインへ SIGHUP が重ねて届き（zsh がジョブへ配る分と、zsh の終了でカーネルが
  前面のグループへ送る分）、rc の `pyenv rehash` の EXIT の trap が 2 度目の HUP で `rm` の途中に断たれる。
  shim のロック（`<pyenv root>/shims/.pyenv-shim`）が利用者の環境に残り、以後のログイン zsh（本番のペインも）
  が 60 秒待った（#1556 の worker が踏んだ。`stop_isolated_gui` の TERM / KILL は 1 度も出ていない = 後片付けの
  待ちを延ばしても直らない。GUI のどの終了でも起きる）。いまは `launch_isolated_gui` がペインの zsh を砂場の
  ZDOTDIR へ向ける（上の表）。PATH などの env は GUI の env をそのまま継ぐ（`exe::find` の `command -v` は
  継いだ PATH で引ける。`login_shell_path` は PATH を launchd の既定へ戻して聞くので、利用者の rc の PATH を
  測る検証は一時の HOME に自分の rc を置く = 既存の検証はそうしている）。rc の `CLAUDE_CONFIG_DIR` も
  ペインへ届かない。**利用者の rc が要る検証だけ** `TAKO_ISO_USER_RC=1` を並べ、その行か直前の行
  （継続した 1 つのコマンドは先頭の行の直前でもよい）に `# tako:user-rc-ok <理由>` を書く（理由の無い宣言は
  無効）。zsh 以外（`SHELL=/bin/bash` 等）は ZDOTDIR を読まないので、HOME が利用者のホームのままなら
  ヘルパが stderr へ「未対策」と 1 行出す（一時の HOME を並べる）。A/B は `TAKO_2627_LEGACY=1`（export でも
  並べてもよい。使えるのは実経路テスト `scripts/test-isolated-gui-user-rc-2627.sh` だけ）
- **セルフテスト（`TAKO_SELF_TEST=1`）が起動コマンドを積む項目は、見たら取り下げる**（#2446）。セルフテストは
  HOME を本物のまま起こすので、項目が積んだ `claude`（worker の spawn）や `tako setup`（パレットの run-setup）が
  走ると、ペインのシェルが利用者の rc の `CLAUDE_CONFIG_DIR` を拾い、本物のアカウントで claude が起きる。
  注入した mod はその使用量を GUI へ報告するので、ステータスバーの 5h を見る項目 111 が本物の値（実測
  `statusbar=3`。setup の引き継ぎの claude がプロンプトを処理していた）で落ちていた。起動の経路だけを見る項目は
  dispatch と**同じ update の中で** `self_test::withdraw_launch` を呼ぶ（取り下げた行が返るので「正しい行が
  積まれた」はそれで見る）。番犬は tako-app の `selftest_launch_withdraw_watchdog`（起動を積む入口の後ろ 40 行に
  取り下げが無ければ行番号で名指す。走らせる理由がある入口だけ `// tako:launch-ok <理由>`）
- **クリップボードはヘルパでは守れない**。GUI のコピー（OSC 52・mod の `$.ui.copy`・コピーボタン）は
  OS の汎用ペーストボードへ直に書くので、Copy を押す確認は隔離 tmux（`set-clipboard off`）で行う（#1963）
- **偽のエージェント（`sleep` の代わり）はシンボリックリンクで作る**。`/bin/sleep` などシステムの実行ファイルの
  写しは macOS の署名検査で起動直後に kill される
- 検証スクリプトが**自分のプロセスで** claude / tako を起こすときは、先に本番の env を落とす（ヘルパが
  落とすのは GUI の env だけ）。claude なら Issue の 8 個（`TAKO_SOCKET` / `TAKO_PANE_ID` / `TAKO_TAB_ID` /
  `TAKO_TOKEN` / `TAKO_CLI` / `TAKO_MCP_URL` / `CLAUDE_CODE_PLUGIN_DIRS` / `TAKO_ORCHESTRATOR_ROLE`）、
  tako CLI なら `TAKO_SOCKET` / `TAKO_PANE_ID`。先頭の `unset` か、その行の `env -u …` で落とす
  （`claude --version` の版の問い合わせは対象外）。「example ホストの中で再実行された側か」のような判定を
  `TAKO_SOCKET` の有無でしない（本番のペインにもある。`verify-claude-mcp.sh` は専用の印に直した）
- **tako CLI は env を落としただけでは本番 GUI へ届く**（#2527）。`TAKO_SOCKET` が無い（か繋がらない）と、
  CLI と remote daemon は発見ファイル（`<TAKO_DISCOVERY_DIR か data dir>/control.json` と `instances/`）を
  読み、data dir の既定（`$HOME/Library/Application Support/tako`）に居る本番 GUI へ繋ぐ（FR-2.2.9）。
  `TAKO_ISOLATED=1` が置き場を差し替えるのは GUI の起動時だけで、**CLI の置き場は変えない**
  （#2531 からは、印のある CLI / daemon が置き場を明示していなければ既定の置き場を読まずに日英の断りで
  止まる = 本番へは届かないが、隔離 GUI へも繋がらない。順番待ちだけは印があっても本番の調停役へ並ぶ）。
  **#2694 からは手元の処理も同じ**: 印があって `TAKO_DATA_DIR` が無ければ `tako usage` / `migrate` / `setup` ほかの
  手元のサブコマンドは日英で断る（既定の置き場が砂場の HOME でも断る = 置き場は常に明示する。
  `verify-setup-multiagent.sh` は砂場の HOME の既定の置き場と同じパスを `TAKO_DATA_DIR` で渡す）。
  `test-serve-watch.sh` は `unset` と `TAKO_ISOLATED=1` だけで `tako remote start` を回し、QR の画像を
  本番のアクティブなタブへ開いた。検証スクリプトは tako CLI を起こす前に `TAKO_DATA_DIR` /
  `TAKO_DISCOVERY_DIR` / `HOME` のどれかを一時の側へ向ける（先頭の `export TAKO_DATA_DIR="$TMP/data"` か、
  その行の前置き）。順番待ち（`run_heavy` / `tako queue`）は本番の GUI へ並ぶのが仕様なので、向けるのは
  その後にする。本番へ届くのが仕様の行（本番の順番待ちへ並ぶ `"$QUEUE" queue …`）だけ、その行か直前の行に
  `# tako:prod-ok <理由>` を置いて外す（外れるのは発見の置き場の規則だけ）
- **ヘルパ（`scripts/lib/*.sh`）の中の tako CLI は、その行で隔離する**（#2598）。ヘルパの関数は呼び手の env で
  走るので、`wait_isolated_gui` の素の `"$TAKO_BIN" list` は、呼び手が本番 tako のペインなら本番の
  `TAKO_SOCKET` へ、env を落としていても既定の置き場の本番 GUI へ届いた（PR #2596 の検証で 1 回。本番役の
  隔離 GUI で数えると修正前は 1 回の待ちで 1 件・待ちは隔離 GUI が立つ前に 0.0 秒で返る）。
  `isolated-gui.sh` の中の CLI はすべて `iso_cli` を通す（本番の env = `ISOLATED_GUI_DROP_ENV` を `env -u` で
  落とし、`TAKO_ISOLATED=1` と、直前の `launch_isolated_gui` が GUI へ渡したのと同じ
  `TAKO_DISCOVERY_DIR` = `$ISOLATED_GUI_DISCOVERY_DIR` を付ける）。`launch_isolated_gui` は GUI へ届く
  `TAKO_DISCOVERY_DIR` が空なら、ログの置き場の隣の `isolated-discovery` を決めて GUI にも渡す
  （GUI 自身の既定は pid 入りの一時 dir で、ヘルパからは見えない）。検証スクリプトが自分で叩く CLI も、
  その置き場（`$ISOLATED_GUI_DISCOVERY_DIR`）を指せば同じ GUI へ繋がる。ファイル先頭の `unset` / `export` は
  ヘルパでは数えない（source した呼び手の env を書き換えない）。A/B は `TAKO_2598_LEGACY=1`
  （呼び手の env のまま叩き、GUI へ置き場を足さない）。ヘルパで本番へ届くのが仕様の行（A/B の旧挙動の腕）は
  `# tako:prod-ok <理由>` で外す（ヘルパでは env を落とす規則も外れる。順番待ちの `run_heavy` は
  `${_TAKO_QUEUE_BIN:-tako}` で起こすので走査に掛からない）

番犬は `crates/tako-control/tests/verification_isolation_watchdog.rs`。落とす一覧に、本番がペインへ配る名前
（tako-app の `spawn_session` が積む `TAKO_*`・`backend::PANE_SCOPED_ENV`・`claude_mod::INJECTED_KEYS`・
シェル統合の `TAKO_*`）が欠けたら落ちる。ヘルパを `/bin/bash` で偽の GUI へ起こし、受け取った env・
設定 dir・`.zshrc` も見る。`scripts/test-*.sh` / `measure-*.sh` / `verify-*.sh` のうち、落とさずに
claude / tako を起こす行は file:line で名指す（引用符の中 = ペインへ送る文字列と、ヒアドキュメントの
本文は数えない。`"$BIN/claude"` のようにパスで起こす claude も数え、そのスクリプトが `>` で書き出した
偽の claude だけを外す）。tako CLI は `$TAKO_BIN` / `$TAKO` / `…/tako` に加え、そのスクリプトが `…/tako` の
パスを代入した変数（`OLD=/Applications/…/MacOS/tako` など）で起こす行も数え、発見の置き場を一時の側へ
向けていなければ別の 1 行で名指す（#2527。`--version` / `--help` は数えない。`tako queue --help` のように
サブコマンドの後ろの `--help` も数えない）。`scripts/lib/*.sh` は別の規則で読み、tako を起こす行が
その行で `TAKO_SOCKET` / `TAKO_PANE_ID` を落とし発見の置き場を向けていなければ 1 行ずつ file:line で名指す
（#2598。現行のヘルパの待ちを素の CLI へ戻した注入を名指すことも固定する）。偽の GUI と偽の CLI でヘルパを
走らせ、待ちの CLI が本番の env を受け取らず GUI と同じ置き場を読むことも見る。実経路は
`scripts/test-isolated-gui-defaults-1970.sh`（`TAKO_1970_LEGACY_HELPER=<旧ヘルパ>` で A/B）。
#2627 は同じ番犬が、`launch_isolated_gui` が判定（`iso_user_rc_sandbox_needed`）を呼び、起動の行で砂場の
ZDOTDIR（`rc_args`）を `"$@"` より後ろに置くことを file:line で拘束し（外す・前へ動かす・判定を呼ばない
注入をそれぞれの行で名指すことも固定する）、偽の GUI でヘルパを走らせて向け方の規則（利用者のホーム /
その中の ZDOTDIR / export された ZDOTDIR は砂場・呼び手の一時の dir はそのまま・opt-in と旧挙動は手を
付けない・0 は opt-in ではない・zsh 以外は「未対策」）を見る。検証スクリプトと `scripts/lib/*.sh` の
`TAKO_ISO_USER_RC=<0 / 空 以外>` に理由の宣言が無い行と、`TAKO_2627_LEGACY` を実経路テストの外で立てる行は
file:line で名指す。実経路は `scripts/test-isolated-gui-user-rc-2627.sh`（砂場の dir を
`ISOLATED_GUI_REAL_HOME` で利用者のホームに見立て、偽の pyenv のロックで旧 / 新 / opt-in / 呼び手の HOME を回す）。

**眠った状態を手で再現する**（受け入れ検査用）: `pmset displaysleepnow` を撃つと面が眠り、
`virtual-display.sh status` が「眠っている」に変わる（蓋閉じで内蔵が居ない機なら
落ちるのは `tako-vd` だけ）。`virtual-display.sh` に眠らせる口は**作っていない**:
内蔵や外部モニタが居る機で撃つとユーザーの画面を消すので、ヘルパに置くと事故の口になる。

シェルスクリプト以外（手で 1 回起こす・セルフテスト・収録）は従来どおり:

```sh
scripts/lib/virtual-display.sh ensure   # 無ければ作る（冪等・消す機能は無い）
# 以降、検証用の起動は何もしなくても tako-vd へ出る
env -u TAKO_SOCKET -u TAKO_TOKEN -u TAKO_PANE_ID \
  TAKO_SELF_TEST=1 TAKO_ISOLATED=1 cargo run -p tako-app
```

- **`-u TERM -u COLORTERM` は要らない**（#946）。ペインの端末申告は
  `TerminalSession::spawn` が**最後に無条件で上書き**するので、tako のペインの中から
  起こしても（親 `TERM=tmux-256color`）GUI から起こしても（親に TERM 無し）
  ペインの中は同じ `xterm-256color` / `truecolor` になる。実測は
  `cargo test -p tako-core --test pane_term_env`（親 TERM 6 系統 + 注入口のアーム）。
  **旧レシピが揃えていたのは #1165 の取り違え**で、項目 1b が落ちていた真因は
  固定 6.4 秒窓の使い切りだった（`-u TERM` の有無と相関して見えたのは偶然）

- **隔離するのは data dir だけではない**（#1253）。`TAKO_ISOLATED` / `TAKO_SELF_TEST` /
  `TAKO_VISUAL_TEST` のどれかが立っていれば、外部エージェントの設定
  （`~/.claude.json` 等）とシェル履歴（`~/.zsh_history`）の書き先も
  `<temp>/tako-agent-config-<pid>/` へ倒れ、終了時に片付く。規則は
  「検証プロセスの隔離は `cfg(test)` で書かない」節

- **隔離起動が立てた tmux サーバーは終わったら消える**（#1192）。`TAKO_ISOLATED=1` /
  `TAKO_SELF_TEST=1` で**ソケット名を指定しなかった**起動は `tako-iso-<pid>` /
  `tako-st-<pid>` を使い、終了時（`on_app_quit`）に自分でサーバーごと落とす。
  **`TAKO_TMUX_SOCKET` を明示した起動は落とさない**（再起動をまたいでセッションを残す
  検証が実在する = #770）ので、明示した検証は**自分で `tmux -L <名前> kill-server`**
  まで書く。SIGKILL や落ちた検証の残骸は `tako tmux cleanup --servers`
  （既定 dry-run。実削除は `--apply`）で回収する。判定は所有 pid の生死なので、
  **他 worker の生きているサーバーは対象にならない**
- **`TAKO_DATA_DIR` が深くても CLI / MCP は届く**（#1441）。IPC の Unix ソケットの
  実体は data dir 直下ではなく **`$TMPDIR/tako-<data dir の 16 桁ハッシュ>.sock`**
  （上限に収まるときだけ従来どおり `<data_dir>/tako.sock`）で、data dir 側には
  参照ファイル `tako.sock.path` だけが残る。worker の scratchpad のような深いパスを
  そのまま `TAKO_DATA_DIR` に渡してよい。**旧挙動は `warning: IPC サーバーを起動できない`
  の 1 行だけ出して GUI は普通に立つ**ので、隔離起動の「見た目は動くのに CLI が無反応」を
  見たらまずここを疑う。受け口が立ったかは `tako check-health`（`ipc` 節の `bound` /
  `kind` / `path_bytes` / `limit`）で読める。**アプリへ届かないときもローカル診断が出る**
  ので、`tako list` が「接続情報が無い」と言ったら `tako check-health` を打つ。
  置き場の決め方は `tako_core::ipc_socket` の 1 実装（A/B は `TAKO_1441_LEGACY=1`）
- **隔離 GUI のソケットを消す・差し替える検証は、GUI が 10 秒以内に張り直す前提で書く**（#2002）。
  GUI は accept スレッドの時間切れごとにパスの実体を確かめ、消えていた・誰も受けない別の
  実体に替わっていたら同じパスへ張り直す（persist.log に `IPC の受け口を張り直した（#2002）`）。
  「消したら繋がらない」を保ちたい検証は `TAKO_2002_LEGACY=1`、張り直しを速く見たい検証は
  `TAKO_IPC_WATCH_MS=<ミリ秒>`（下限 50）を `launch_isolated_gui` に並べる。生きた別の受け口が
  パスを握っている間は奪わない（`ipc.watch.state = foreign_live`）。**本番の `tako.sock` で
  試さない**。注入の形と A/B は `scripts/test-ipc-listener-recover-2002.sh`
- **同じ data dir で 2 つ目の GUI を立てる検証は、2 つ目がセカンダリ・一時パスになる前提で書く**（#2360）。
  2 つ目は固定パスへ 1 本繋ぎ、繋がらなければ接続情報（control.json と instances/）にそのパスの
  持ち主として載った生きた tako-app を探し、居なければ 50 / 100 / 200 ms の間を置いて繋ぎ直す。
  生きた受け口（満杯で一時的に繋がらないだけのものも）が握っていれば奪わずに一時パスで立ち、
  多重起動の第三のガードとしてセカンダリになる（persist.log に `奪わずに一時パスで立てる（#2360）`）。
  **残骸（持ち主の pid が死んでいる）のときは起動が最大 350 ms 遅れる**。修正前の connect 1 回の判定を
  見たい検証は 2 つ目にだけ `TAKO_2360_LEGACY=1` を並べる。生きた受け口を満杯にする注入は
  「A を SIGSTOP → perl で backlog（macOS は 128 本）を埋めて握る」（負荷は作らない）。
  形は `scripts/test-ipc-liveness-2360.sh`
- **fd の上限を測る検証は GUI にだけ `ulimit` を掛けて起こす**（#2359）。worker のシェルは
  claude が上げた soft（1048576）を持っているので、そのまま隔離 GUI を起こすと引き上げも枯渇も
  起きない（`startup.outcome = already_enough`）。Finder 起動を模すなら soft 256、枯渇は soft 160 +
  IPC へ 200 本繋いで握る（#2002 の a2）。**握った接続 1 本は GUI の fd 2 本**（読み書きの
  `try_clone`）で、check-health は自分の探針に数十本使うので、警告を見る注入は上限の 80% 台に
  止めて余白を残す（hard 500 + 200 本 = 413 本）。スクリプトのシェルの hard は下げると戻せないので、
  `APP_BIN` を「`ulimit` を掛けて本物を exec する包み」に替えて GUI にだけ掛ける。
  A/B は `TAKO_2359_LEGACY=1`、失敗の注入は `TAKO_2359_INJECT=setrlimit-fail`。
  形は `scripts/test-nofile-limit-2359.sh`
- **器の tmux サーバーの fd の上限を測る検証は、soft を絞った GUI（`NOFILE_SOFT=64`）+ 器（`TAKO_PERSIST=1`）で
  起こし、器のサーバーへ detached の window（`tmux -L <隔離ソケット> new-window -d 'sleep 600'`）を足して
  埋める**（#2367。window 1 本でサーバーの fd 1 本・負荷は作らない）。サーバーの soft は tmux の中から
  `tmux -L <隔離ソケット> run-shell 'ulimit -Sn'`（サーバーの子が受け継ぐ値）で読む。器のペインの子は
  GUI 自身の実行ファイル（`__tako-container-exec`）を通って起きるので、器のペインのシェルの `ulimit -n`・
  `$0`・`SHLVL`・`SHELL` を A/B（`TAKO_2367_LEGACY=1`）と並べて比べる。**既に起きているサーバーの上限は
  変わらない**ので、A/B は起動ごとにソケットを分ける（`prepare_dirs`）。上限に届いたサーバーは生きたまま
  すべての問い合わせを `server exited unexpectedly` で返す（後片付けの `kill-server` も届かない = 自分の
  attach クライアントを先に落としてから）。形は `scripts/test-tmux-server-nofile-2367.sh`、cargo の実経路は
  `crates/tako-cli/tests/issue2367_tmux_server_nofile.rs`（CLI の実行ファイルを段に置く）
- **面を指定するのは `TAKO_DISPLAY=<名前 | UUID | index>`**。`TAKO_ISOLATED` /
  `TAKO_SELF_TEST` / `TAKO_VISUAL_TEST` のどれかが立っていれば**未指定でも** `tako-vd` を狙う
- **名前が読めない瞬間がある**（#1697）。名前の出どころ（`system_profiler`）が読めない起動では
  全部の面が `name=?` になり、生きている `tako-vd` を名前だけで探して見失う。`ensure` の締めが
  面の uuid を `~/Library/Caches/tako/virtual-display/tako-vd.uuid` へ残し、tako は
  **名前が読めない面に限って**その uuid で当てる（persist.log の解決行が `recorded_uuid で解決`）。
  `virtual-display.sh status` の末尾に「記録 uuid: 先頭 8 桁…（いまの面と一致 / 不一致）」が出る
- **窓の位置・寸法は tako 側の口で決める。AX（System Events）は使わない**（#1442）。
  AX は複数の tako-app を **unix id にかかわらず同一プロセスとして返す**ので、
  `first application process whose unix id is <隔離 pid>` を掴んで `set position` すると
  **本番 `/Applications/tako.app` の窓が動く**（ユーザーの窓を動かす事故が実際に起きた）。
  使う口は 3 つで、座標はどれも**そのディスプレイ内**（左上が原点）:

  ```sh
  # 起動時に置く（x,y,w,h。`w,h` だけなら置き先の中央へ）
  env "$(scripts/lib/virtual-display.sh window-env 1400 900)" \
    TAKO_ISOLATED=1 TAKO_DISPLAY=tako-vd cargo run -p tako-app
  # 起動後に動かす（MCP `tako_window` の move / resize と 1:1）
  tako window move 300 200 && tako window resize 1600 1000
  # 結果を読む（bounds = 窓の矩形 / display = 置き先の面）
  tako window list
  ```

  最小寸法（200x150）未満と置き先からのはみ出しは撥ねる。起動時は既定へ落ちて
  理由が persist.log に残り、CLI / MCP からはエラーとして返る（窓は動かない）。
  `scripts/lib/virtual-display.sh move-window` は**当座しのぎの AX 経路**で、
  tako の pid を渡すと拒否して上の口を案内する
- **通常起動は 1 ビットも変わらない**（未指定 かつ 非検証なら置き先は未解決のまま）
- **通常起動**で指定が外れても**起動は止まらない**。既定の面へ落ちて persist.log に
  理由 + 候補が 1 行残る。どこへ置いたかは `tako_check_health` の `display_placement` で読める
- **面が 1 枚も見えないとき、検証用の起動は既定の面へ落ちない**（#1160）。列挙をやり直し
  （100ms × 20）、それでも空なら**窓を 1 枚も開かずに終了する**（終了コード 4）。
  ユーザーの画面に検証用の窓を出すのは「開かない」より悪い
- **面が見えているのに当たらないときは、`TAKO_DISPLAY` 未指定（暗黙の既定）なら落ちる**（#1160）。
  その機に置き先が無いということで、ここで開かない構えにすると `tako-vd` を配線していない
  環境（CI・他人の機・**Windows**）で検証そのものが回らなくなる。ただし**黙らせない**
  （起動時に stderr へ警告）。理由が persist.log しか無くて気づけなかったのが #1160 の症状の一部だった
- **`TAKO_DISPLAY` を明示したのに見失ったら、検証用の起動は落ちずに窓を開かずに終わる**（#1697。
  終了コード 4・stderr に理由と候補の全行）。狙った面を見失っただけで、置き先が無いのではない。
  `isolated-gui.sh` は面を用意できたら**常に**明示する（用意できなければそもそも起動しない =
  上の #1744 の項）ので、ヘルパ経由の起動が暗黙の既定に乗るのは、呼び出し側が
  `TAKO_DISPLAY=`（空）を並べたとき（`test-display-uuid-1697.sh` の ③）だけ。
  `tako-vd` 以外の面の明示はヘルパが通さない（上の #1760 の項）
- **`tako-vd` は常設。消さない**（ヘルパにも消す機能を作っていない）。ユーザーの
  ディスプレイ構成・解像度・配置・ミラーリングにも触らない。落として良いのは
  **器の管理外へ外れた残骸（孤児）だけ**で、それも `cleanup-orphans` の実行条件を
  満たしたときに限る（後述）

### 別 Space へ逃がすのでは代わりにならない

GPUI は**窓が完全に隠れる**（他窓に覆われる / 表示中でない Space にある）と描画を止める
（#470 の実測。同じ絵が撮れ続け、描画依存のセルフテスト項目が進まない）。退避先は
OS から**実ディスプレイとして見える面**である必要がある。

### 器（BetterDisplay）の応答は当てにしない

`scripts/lib/virtual-display.sh` はこの実測に従って書いてある。器を差し替えるときも同じ:

- `set -connected=on` は**「Failed.」と言いながら実際は繋がる**。`get -connected` と
  identifiers の `displayID` も接続中に off / 0 を返す（実測）。**繋がっている = 窓を置ける**
  なので、判定は NSScreen（`vd_screens`）を正にする
- 接続は **tagID 指定で 1 回だけ**（`-name=` 指定は複数に当たり同じ画面が何枚も繋がりうる）。
  tagID は操作のたびに並べ替わるので**打つ直前に引き直す**（古い tagID を使うと黙って空振る）
- 接続直後は **macOS の配置が落ち着くまで座標が動く**（3 枚目を繋いだ直後は既存の面と
  同じ x を返し、数秒後に本来の x へ移った）。座標が要るときは `bounds` を読み直す
- アプリが起動していないと CLI は**応答せず固まる**（`open -g -a` してから待つ・タイムアウト必須）

### ディスプレイが眠ると「面は在るのに tako から見えない」

GPUI の `cx.displays()` は **`CGGetActiveDisplayList`**（gpui の `MacDisplay::all`）で、
gpui 自身が「眠っている機では active な一覧が返るとは限らない」と書いている。
実測（2026-09-07 / #1160）: ディスプレイスリープ中は **`NSScreen` に 2 枚残ったまま
`CGDisplayIsActive` が両方 0** = 列挙が 0 件になる。`virtual-display.sh status --snapshot`
に `tako-vd` が見えているのに persist.log が `候補=[]` と書くのはこれ。

- **物差しを間違えない**: 「窓を置ける」は NSScreen ではなく CoreGraphics の active。
  シェル側も `vd_drawable`（`CGDisplayIsActive` / `CGDisplayIsAsleep`）で同じ物差しを使う
- **`ensure` の完了条件は「起きている」まで**（#1160）。眠っていれば `caffeinate -u`
  （ユーザー活動の宣言）で起こして待ち、起こせなければ非ゼロで返る。
  器・解像度・配置・ミラーリング・Main には触らない
- **証明できるときだけ断る**: `vd_drawable` の材料が 1 行も読めない環境（CI・`osascript`
  が使えない機）では「眠っている」と決めつけない（使える面を止めてしまうため）
- 検証用の起動は**列挙が空のとき**窓を開かずに終わる（#1160）。既定の面へ落ちて
  ユーザーの画面に出るより、開かない方がよい。**面が見えているのに当たらないとき**は
  暗黙の既定なら落ち（そこで止めると置き先を配線していない環境で検証が回らない）、
  `TAKO_DISPLAY` を明示していれば開かずに終わる（#1697）
- 長い検証（セルフテスト・収録）は走っているあいだだけ `caffeinate -d -w <pid>` を当てる
  （ユーザーの省電力設定は変えない）

### 窓を増やすときは置き先を通す

tako が開く窓は**全部** `centered_on_target()` を通す（メイン + 追加ビューポート +
設定 / About / アップデート）。1 枚でも素の `Bounds::centered(None, ..)` が残ると、
セルフテストが開く設定画面などがユーザーの画面へ飛び出す。

### 作業の前後でディスプレイ構成を変えない（Issue #1150）

**受け入れ条件**: 作業の前後で **Main Display と内蔵ディスプレイの有無が変わらない**。
前後で 1 枚ずつ撮って diff すれば示せる:

```sh
scripts/lib/virtual-display.sh status --snapshot > /tmp/vd-before.txt
# …作業…
scripts/lib/virtual-display.sh status --snapshot > /tmp/vd-after.txt
diff /tmp/vd-before.txt /tmp/vd-after.txt   # 差分が無い = 構成を触っていない
```

スナップショットは `clamshell=` / `backend_instances=` と 1 行 1 面（`name` / `frame` /
`id` / `builtin` / `main`）で、並びは名前順に固定してある（列挙順のゆらぎで
偽の差分が出ない）。

- **検証のために一時的な仮想ディスプレイを作らない**。常設の 1 枚（`tako-vd`）を
  使い回す。名前を変えた面を作って検証すると**孤児が残る**（#1150 の実測: 検出力の
  A/B で作った `tako-vd-ab1141` が NSScreen に 2 枚残り、器からは消せなくなった）。
  どうしても要るときは **`DISPLAY CHANGE <操作>` と宣言**し、他の worker が
  描画していないことを確かめてから行う
- **`ensure` は同名が 2 枚以上あると理由つきで止まる**。macOS は同名の面に枝番を
  付けて見せる（`tako-vd（1）`）ので、完全一致で数えると「無い」に見えて
  もう 1 枚繋ぎ、増殖に気づけない
- **`ensure` の締めが Main を守る**: Main が `tako-vd` で内蔵が居るなら内蔵へ戻す。
  **内蔵が居ないとき（蓋閉じ）は何もしない**（戻す先が無い）。外部モニタが Main の
  ときも触らない（ユーザーの構成）
- **孤児の後片付けは下見が既定**: `cleanup-orphans` は列挙して実行条件を判定するだけ。
  掃除は `--apply` で、**内蔵が NSScreen に居る かつ 蓋が開いている**ときだけ走る。
  器の再起動は一瞬すべての仮想ディスプレイを落とすので、条件を満たさないまま撃つと
  **画面が 0 枚になって機械が眠り、走っている worker が全部巻き添えになる**
- **器へ渡す引数は `BetterDisplay help` に在るものだけ**。解釈できない引数を渡すと
  CLI として動かず「proceeding with app launch」= **アプリの追加実体**として起き
  （#1150 の実測: 誤った `create` で起きた実体が 5 時間走り続けていた）、実体が増えると
  同じ仮想スクリーンが何枚も繋がりうる。実体数は `status` / `--snapshot` に出る
