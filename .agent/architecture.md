# architecture.md — 技術設計

> 「どう実現するか」を定義する。要件は `requirements.md`、実装順序は `roadmap.md`。

## 技術スタック

| 領域 | 採用 | 根拠 |
|---|---|---|
| 言語 | Rust | ネイティブ性能、メモリ安全、Warp / Zed / Alacritty の実績 |
| UI フレームワーク | **GPUI**（Zed 製、**zed リポ git rev 固定**） | GPU 描画で Zed 級の速度を出せる唯一級の Rust UI。Zed 本体が実証。バージョン戦略は下記 |
| ターミナルエミュレーション | **alacritty_terminal 0.26+**（crates.io） | 枯れた VT 実装（Apache-2.0、2026-04 更新で活発）。Zed のターミナルも同クレート採用 |
| PTY | **alacritty_terminal::tty**（Phase 0 で確定） | 同クレートが macOS openpty / Windows ConPTY を吸収済み。portable-pty は不要と判断 |
| 非同期 | **GPUI executor + futures channel**（Phase 0 で確定） | PTY IO は alacritty の EventLoop スレッド、UI への通知は channel + `cx.spawn` で足りる。tokio 不要 |

### ⚠️ 採用リスク（明記事項）

1. **GPUI は pre-1.0 であり、破壊的変更が頻発する。**
   Zed 本体の都合で API が変わる前提で付き合う。対策:
   - GPUI への依存を `ui/` レイヤに閉じ込め、コアロジック（ペインツリー・制御プレーン）は GPUI 非依存に保つ
   - **git rev 固定**（`rev = "..."`）で依存し、追従は意識的なタスクとして行う（自動更新しない）
2. **GPUI の Windows 対応**: Phase 0 の調査で「ビルド・起動の成立」リスクはほぼ解消と判断
   （下記「Phase 0 検証結果」参照）。残るのは品質面（スクリーンリーダー欠落等）と実機未検証であること。
3. **GPUI の汎用フレームワークとしての開発減速（2025 年末に Zed が表明）**。
   crates.io リリースは停滞しており、安定供給は期待できない。コミュニティフォーク
   gpui-ce（crates.io に 0.3.x あり、元 Zed 社員主導）が乗り換え先の保険。
   「ui/ に閉じ込める」方針がこのリスクの防波堤を兼ねる。
4. **ライセンス互換性**: GPUI は Apache-2.0、alacritty_terminal は Apache-2.0。
   ただし GPUI の推移的依存に zlog/ztracing（GPL-3.0-or-later）が含まれるため、
   tako 全体は GPL-3.0-or-later を採用。cmux のコードは引き続き絶対に読まない（`concept.md` 参照）。

### Phase 0 検証結果（2026-06-11、詳細は `poc/README.md`）

**結論: Rust + GPUI + alacritty_terminal スタックは成立。** macOS で最小ターミナル
（シェル起動・出力描画・キー入力）が動作した。PoC は `poc/` 配下（本実装とは分離）。

#### GPUI バージョン戦略: zed リポ git rev 固定を採用

- **crates.io 版（0.2.2）は 2025-10-22 以降更新停止**。開発減速宣言もあり再開は期待薄
- Windows まわりの修正・改善が入るのは git 版のみ → **git + `rev` 固定 + 意識的な追従**が唯一の現実解
  （gpui-component / Longbridge Pro など単体利用の先行事例も同方式）
- 検証時 rev: `cafbf4b5df7fedb67fc0f248850a5654efcec5d9`（2026-06-10 の main）

#### git 版 gpui のハマりどころ（実装時に必ず踏む）

- **`gpui_platform` の `font-kit` feature を有効にしないと文字が一切描画されない**（無警告でスタブ化）
- `Application::new()` 廃止 → `gpui_platform::application()`（プラットフォーム実装が別クレートに分離）
- 最新 stable Rust が必要（1.89 不可、1.95.0 で確認）。`rust-toolchain.toml` でピン留めする
- ウィンドウがオクルージョン状態だと display link が止まり再描画されない（仕様）
- `WindowHandle<V>::update` 内での `dispatch_keystroke` はビュー二重借用でパニック → `AnyWindowHandle::update` を使う
- IME（Phase 3.5 で実装。FR-1.9）: `Window::handle_input` は **paint フェーズ限定 API**
  → 何も描かない `canvas` の paint フックから `ElementInputHandler` を登録する。
  `on_key_down` で PTY へ書いたら **`cx.stop_propagation()` 必須**（未処理扱いだと macOS が
  キーを inputContext へ回送し insertText → `replace_text_in_range` で二重入力になる）。
  `StyledText::with_default_highlights` のハイライト範囲は**非重複・昇順**必須
  （重ねると `invalid text run` でパニック）。NSTextInputClient の範囲はすべて UTF-16 オフセット

#### GPUI の Windows 対応の現状（2026-06 時点、Web 調査ベース・実機未検証）

- **Zed 本体の Windows 版は 2025-10-15 に正式リリース済み**（DirectX 11 + DirectWrite のネイティブ実装、
  毎週リリースに組込み）。「Windows 対応は実験的」という認識はもう古い
- gpui 単体も Windows は feature flag 不要の公式サポート。gpui-component（★11k、Windows 対応明記）と
  その商用利用（Longbridge Pro）という git 依存単体利用の実績あり
- ビルド前提: MSVC C++ build tools + **Spectre-mitigated libs** + Windows 10 SDK 10.0.20348.0+ + CMake
- 既知の未成熟箇所（zed リポ issue、`platform:windows` 約 120 件）:
  - **スクリーンリーダー（UIA)対応が完全欠落**（#41138、未解決）— アクセシビリティ要件には致命的
  - フォント描画: Mica 有効時のぼやけ（#56382）、**ターミナル TUI のフォント描画崩れ（#58830）**、リガチャ（#51754）
  - テキスト入力時の GPU 負荷が高い（#37727）、画像アトラス解放漏れ（#56667）
  - IME（日本語含む CJK）は 2025 年末に集中修正されおおむね機能する模様
- **未検証**: この PC は macOS のため Windows 実ビルドは未実施。Phase 1 の CI 整備時に
  GitHub Actions の windows ランナーで PoC をビルド・スモークし、実機級の検証は Phase 6 で行う（`roadmap.md`）

## 全体レイヤ構成

```
┌─────────────────────────────────────────────┐
│ ui/        GPUI 依存はここだけ                  │
│  ターミナルビュー / タブバー / ペインレイアウト   │
│  サイドバー（ファイルツリー / git graph）        │
│  提案チップ                                    │
├─────────────────────────────────────────────┤
│ control/   制御プレーン（GPUI 非依存）           │
│  ipc サーバー（Layer1 CLI の受け口）            │
│  mcp サーバー（Layer2）                        │
│  detect（Layer3: OSC / listen ポート検知）      │
├─────────────────────────────────────────────┤
│ core/      ドメインモデル（GPUI 非依存）         │
│  Workspace / Tab / PaneTree / Pane            │
│  TerminalSession（alacritty_terminal + PTY）  │
├─────────────────────────────────────────────┤
│ platform/  OS 差分の吸収                       │
│  PTY 生成 / IPC トランスポート / プロセス監視    │
└─────────────────────────────────────────────┘
```

依存方向: `ui → control → core → platform`。逆依存・循環依存禁止。
**core と control を GPUI 非依存に保つ**ことが、GPUI 破壊的変更リスクの防波堤。

クレート分割（Cargo ワークスペース、Phase 1 で確定）:
`tako-core` / `tako-control` / `tako-app`（GPUI バイナリ）/ `tako-cli`（Layer1 CLI バイナリ）。

### ペイン矩形は「実描画のコンテナ矩形」が正（#684。2026-07-30）

ルートは flex 列で、上から タブバー / ウェルカムバナー（#549）/ アップデート通知カード（#616）/
**ペインエリア** / たまり場ドロワー / Web ビュー dock / ステータスバー が縦に積まれる。
ペイン自身はペインエリアの中で `absolute` + 単位矩形の百分率で置かれるので、実際の描画位置は
常にコンテナのレイアウト結果と一致する。一方 `render()` はレイアウト前に走るため、
そこでビューポート寸法から引き算して作る矩形は**推定**にしかならない。

この推定値は `pane_text_areas` を通じて PTY の行数・マウス座標→セル変換・カードの位置決めに
使われるので、引き算に入っていない要素が積まれた瞬間に「見えない行」が生まれていた（#684。
バナー表示中にヘッダは 119x27 と出しつつ実描画は 21 行）。

そのため**ペインエリアの実矩形を採取して次フレームの正とする**:

- ペインとまったく同じ指定（`absolute` + 原点 + `size_full`）の `canvas` をペインエリアの
  最初の子に置き、prepaint で採取した矩形を `PaneContentProbe`（ウィンドウ単位の `Cell`）へ書く。
  次の `render()` がそれを取り込んでペイン矩形の基準にし、診断用に
  `TakoApp::pane_content`（used / measured / corrections）へ写す
- **採取側でエンティティを触ってはいけない**: 描画は root view が貸し出されている最中に走ることが
  あり（`WindowHandle::update` の中から `Window::draw` を呼ぶ経路。セルフテストで実際に踏んだ）、
  そこで `Entity::update` を呼ぶと `cannot update ... while it is already being updated` で
  **プロセスごと abort する = 全ペイン消失**。`Cell` への書き込みだけなら借用に触れない
- 実測はコンテナのレイアウト結果だけに依存し、記録した値には依存しない（ペインは absolute なので
  コンテナの内在サイズに寄与しない）。よってずれは 1 フレームで収束する
- 描画中の `cx.notify()` は GPUI が捨てる（`WindowInvalidator::invalidate_view` は
  draw 中に dirty を立てない）ため、訂正フレームは `App::defer` 経由で起こす（貸し出しが
  解けた後に走るので安全）。同じ実測値では二度要求しない安全弁つき
  （収束しない経路が生まれても vsync ごとの再描画へ落ちない）
- 初回フレームだけ従来の引き算（推定）へフォールバックする

**新しく縦に積む要素を足すときに引き算の式を増やしてはいけない**（増やすと #684 が再発する）。
番犬テスト（`pane_content_geometry_tests`）が式の数・プローブの位置・
「プローブが描画中に entity を触らない」ことを固定している。

### ペイン**内部**の積み上げも同じ場所で会計する（#781。2026-08-06）

#684 が正にしたのは「ペインを**並べるコンテナ**」の矩形で、**ペイン内部**の積み上げは
別の話として残っていた。ペインもまた flex 列で、上から
タイトルバー（`PANE_TITLE_BAR`）/ **stale claude バナー（#498。`STALE_BANNER_HEIGHT`）** /
ターミナル領域（`flex_1`）/ AI コマンド提案カードの帯（#703）が積まれる。
スクロールバー・提案チップ・workers メニューは `absolute` なので高さを食わない。

テキスト領域の矩形（`pane_text_areas`）は

- PTY の cols / rows
- マウス座標 → セル変換（`cell_at` / `cell_at_clamped` = ドラッグ選択）
- IME のアンカー（未確定文字列の下線と変換候補ウィンドウ）

の**共通の正**なので、流れの中の要素を会計し忘れると 3 つが同時にずれる。
実際に stale claude バナーの 28px が漏れており、claude が自己更新した瞬間から
全 master / worker ペインで選択が 1〜2 行下に付き、IME がカーソルより上に出ていた（#781）。

そのため:

- 矩形は `pane_text_area_rect(content, unit_rect, stacked_top, band, scale_factor)` の
  **1 か所**で作る。`stacked_top` に「ペイン上端からテキストまでの積み上げ」を全部足す
- 高さの定数は描画側と会計側で**同じ定数**を共有する（`STALE_BANNER_HEIGHT`）。
  片方だけ変えるとずれるので、番犬テストが生の px 値での指定を禁じている
- ターミナル領域の実矩形も採取する（`PaneTextAreaProbe`。ペイン単位の `Cell`）。
  こちらは**正として使わない**（PTY の resize と結ぶと 1 フレーム遅れが行数の振動を生む）。
  「算術が実描画と一致しているか」の観測に限り、`render()` の冒頭で前フレームの算術と
  突き合わせて 1px 以上ずれていたら perf.log へ 1 回だけ自己申告する
  （コンテナ側が収束していないフレームは #684 の既知の過渡状態なので対象外）
- 機械検証はセルフテスト項目 106（バナー ON / OFF で算術 == 実描画、実描画左上が
  セル (0,0) へ解決する）と単体テスト `pane_text_area_tests`

### 裏タブのペインは「表に出たときの寸法」へ合わせる（#932。2026-08-24）

`render_pane` は**表示中タブのペインしか通らない**（`pane_text_areas` も表示分だけを作り、
それ以外は毎フレーム捨てる）。#647 が非表示ペインへの寸法反映（`sync_offscreen_pane_sizes`）を
入れたが、そこで使う領域は **`pane_last_text_areas`（最後に描かれたときの領域）** だった。
セル寸法の変更（フォントサイズ）はそれで届くが、**幾何の変更**（ウィンドウ寸法・
サイドバー幅・バナーの出入り）は届かない。結果、裏タブのペインは古い cols / rows のまま残り、
そのタブを表に出した瞬間に初めて `resize` が走って**切り替えのタイミングで SIGWINCH が飛ぶ**。
TUI（claude 等）はそこで画面を作り直すので、「タブを切り替えたら描画が乱れる」の原因になる
（#932 のユーザー報告）。

実測（`TAKO_VISUAL_ONLY=flicker` の `hidden-resize` ラウンド。裏に回してからウィンドウを
1500x950 → 1280x810 へ縮めて、そのタブを表に出す）:

| | 裏に居るペイン | 同時刻の表のペイン | 表に出した直後 |
|---|---|---|---|
| #647 のまま（`TAKO_932_NO_OFFSCREEN_GEOMETRY=1`） | 116x37 | 88x33 | **88x33**（= 切り替えの瞬間にリサイズ） |
| 既定（#932 後） | 88x33 | 88x33 | 88x33（**変化なし**） |

- 割り出しは `refresh_offscreen_pane_areas`。**表示中とまったく同じ 1 本**
  （`pane_text_area_of` → `grid_cells`）を通すので、「裏で合わせた寸法」と
  「表に出たときの寸法」が食い違って結局リサイズが走る、が構造的に起きない。
  積み上げ（タイトルバー / stale バナー #781 / カード帯 #703）も同じ会計になる
- 作り直しは材料（コンテンツ矩形・タブ数・端末数・バナー数・カードの有無・拡大率）が
  変わったときと **2 秒に 1 回**だけ（分割比の変更のように材料へ現れない変化の保険）。
  寸法が既に合っていれば `TerminalSession::resize` は何もしないので定常コストはゼロ
- どのタブにも居ないペイン（たまり場）だけ `pane_last_text_areas` へ落とす
- 器（tmux）が全ウィンドウを客の寸法へ追従させるのと同じ考え方。裏に居るあいだに
  描き直させておけば、切り替えは「見せるだけ」で済む

**この調査で潰した仮説**（どれも実測で否定。再調査の周回を避けるため残す）:

- 静止画面・出力中の画面が動く → 動かない（#942 の 5 ラウンド。実ピクセル）
- 器（tmux）の再描画が途中のフレームを見せる → **tmux はリサイズで画面を消さない**
  （`ED 2` = 0 回）。再描画は 3〜5 チャンク（macOS の tty 出力キューが 1024 バイト）に
  割れるが**全体で 0.1〜0.4ms** で終わる（フレーム間隔 16.7ms のはるか下）
- 実 TUI（claude）が SIGWINCH で画面を消して描き直す → tmux 越しの実測では
  4.7ms 刻みで一度も半分未満にならない
- タブ切り替え・分割比変更・ウィンドウ寸法変更でグリッドが空になる →
  1〜5ms 刻みのトレースで**一度も**基準を割らない（`grid_blackouts=0`）

### 描画が来ない窓では IPC が自分で 1 フレーム描く（#1370。2026-09-12）

上の 2 節（#647 / #932）が塞いだのは「描かれるフレームはあるが、そのフレームが
裏タブのペインを見ていない」ケース。**フレームが 1 枚も来ない**ケースはそれでは塞がらない。

macOS の gpui では `cx.notify()` は dirty を立てるだけで、フレームを作るのは
`on_request_frame` のコールバック 1 か所だけ（`gpui/src/window.rs`）。それを呼ぶのは
CVDisplayLink の `step` / AppKit の `displayLayer:` / `windowDidBecomeKey` の 3 つで、
しかも display link を起動する側は窓が `NSWindowOcclusionStateVisible` でなければ即 return する。
= **他窓に完全に覆われた窓・最小化した窓・仮想ディスプレイ上の窓ではフレームが来ない**。

cols / rows を PTY へ渡す唯一の書き手は描画の中（`render_pane` /
`sync_offscreen_pane_sizes`）なので、この状態で MCP / CLI から `resize` / `split` /
`equalize` を撃つと、**取り分（share）だけが変わってペインの中のシェル・TUI は
古い winsize のまま残る**（#1370 の実測: 30 秒 × 5 回で cols 不変・ペインの `stty size` が
`21 21`）。「UI でできることはすべて AI からもできる」（設計原則 5）が、AI からだけ壊れる形。

対策は IPC 受信ループ（`crates/tako-app/src/main.rs`。**全 dispatch が必ず通る 1 箇所**）で、
**レイアウトを変える Request のときだけ**応答を返す前に 1 フレーム描く:

- 判定は `tako_control::protocol::changes_layout(&Request)` の**純粋関数 1 実装**。
  UI 層に `if` を散らさない。**ワイルドカードを置かない**ので、Request を増やすと
  ビルドが落ちて分類を強制される
- **読み取り・問い合わせ系は必ず偽**（`List` / `Read` / `OrchestratorWorkerStatus` /
  `Send` / `Scroll`）。master のポーリングが秒単位で撃つので、ここを真にすると
  #786 の描画固定費（実測 5.1M instr/frame）が毎回乗る
- 描く相手は**その entity を root view にした全ビューポート**（#339）。
  `TakoApp` の `update` の中で `draw` すると root view の二重借用でパニックするので、
  ハンドルだけ持ち出して外で描く（`self_test::notify_and_draw` と同じ形）
- **応答を返す前に描く**ので、`tako resize` が返った時点で PTY のサイズも新しい
  （呼び出し側が別途待たなくてよい）
- `Window::draw` は末尾で `needs_present` を立てるため、見えている窓では次の
  display link フレームがそのまま present する = 絵が古いまま残ることはない
- 費用は `perf_span("ipc_frame")` に出る（`TAKO_PERF_VERBOSE=1` の 10 秒ごとの分布）

実測（隔離 GUI・仮想ディスプレイ `tako-vd`・入力イベント無し。A/B は `TAKO_1370_LEGACY=1`）:

| | resize（cols/rows） | equalize | split の新ペイン | theme toggle の `ipc_frame` | `list` × 30 の `ipc_frame` |
|---|---|---|---|---|---|
| 旧（legacy） | **0/5 更新**（20 秒待っても不変） | 不変 | **80x24 のまま 2 枚** | +0 | +0 |
| 新 | **5/5 更新**（応答直後に反映） | 更新 | 0 枚 | +1 | **+0** |

旧の側で `rect`（取り分）だけは 5/5 で即座に変わるので、「効いていないように見えて
実は木は変わっている」= cols / rows だけが取り残される、という #1370 の症状が再現する。

**案 B（サイズ反映を描画から切り離す）は採っていない**。フレーム費用はゼロになるが
直るのは寸法だけで、theme / スクロール幾何 / `AnyView::cached` のキャッシュビューは
残る。逆に案 A は「描画依存の状態すべて」が同時に直る。詳細は #1370 のコメント。

## ドメインモデル

```
Workspace
└── Tab (= エージェントグループ。1 グループ = 1 タブ)
    └── PaneTree (二分木: Split { axis, ratio, children } | Leaf(Pane))
        └── Pane
            ├── TerminalPane (TerminalSession を保持)
            ├── PreviewPane (Code | Markdown | Pdf | Editor)
            └── WebViewPane (URL を表示。実現方式・リスクは「Web ビューペイン」節、後段フェーズ)
```

- `PaneId` / `TabId` はプロセス生存期間中ユニークな整数 ID（環境変数・CLI で使う）
- 自動生成ペインは必ず「呼び出し元 Pane が属する Tab」に挿入する（FR-2.1.2）
- Pane は `role`（任意ラベル）と `origin`（user / cli / mcp / suggestion）を持ち、
  UI 表示とポリシー制御（FR-2.3.5）に使う

### spawn レイアウトエンジン（FR-2.20、#165。2026-07-13 実装）

worker spawn の配置を「呼び出し元の右に等分割」から差し替えるレイヤ。

- **型とアルゴリズム**: `tako-core::spawn_layout`。`SpawnLayoutPolicy`
  （master-reserved 既定 / legacy）・`WorkerLayoutAlgorithm`（grid 既定 / spiral）・
  `SpawnLayoutConfig { policy, master_ratio, algorithm }` と、worker 領域サブツリーを
  組み立てる純関数（grid = 行優先の格子: rows = ceil(sqrt(n))・列等幅・列内等高、
  spiral = 先頭が半分を取り残りを直交軸で再帰分割。初回軸は Vertical = 上下）
- **PaneTree への適用**: `PaneTree::spawn_worker(anchor, pane, config)` と
  `PaneTree::reflow_workers(anchor, algorithm)`（`pane_tree.rs`）。
  **worker 領域 = anchor Leaf から根へのパス上で anchor と反対側にあり、全リーフの
  `spawned_by` チェーンが anchor へ到達するサブツリー**（最も近い祖先を優先）。
  #2133: 到達先は anchor の持ち主（`spawn_owners` = anchor が master の role なら、
  引き継いだ前任 master と閉じた spawn 元も含む）で、master の role のペインは worker に
  数えない。閉じた spawn 元を渡されたリフロー / 領域の読み取りは後任へ読み替える
  （`live_spawn_anchor`）。前任 master を閉じた経路は `Workspace::hand_over_spawned` で
  worker の `spawned_by` を後任へ付け替える（引き継ぎを重ねても系譜が切れない）。
  領域が無ければ anchor を右分割して新設（anchor 側に master_ratio を残す）、
  あれば領域内の Pane を集めて理想形に再構築する（= anchor・領域外ペインの
  ratio / rect には一切触れない）。ユーザーペインが混在したサブツリーは領域と
  見なされないため、手動ペインの矩形が spawn / close で変わることはない
- **接続点**: spawn = `dispatch_orchestrator_spawn`（dispatch.rs）。close リフロー =
  dispatch `Request::Close` と tako-app `remove_pane_with`（UI × / exit 由来）の両方で、
  close 前に対象の role（orchestrator-worker）と spawned_by を記録 → close 成功後に
  `reflow_workers`。設定は `tako-control::setup::spawn_layout_config()`
  （config.yaml `spawn_layout` セクション。不正値・読み取り失敗は既定へフォールバック）
- **設定変更経路**: `dispatch_orchestrator_layout`（host 非依存）を dispatch
  `Request::OrchestratorLayout` と CLI `tako orchestrator layout` が共用（#83 の教訓）。
  MCP は `tako_orchestrator_layout`（計 59 ツール）
- **注意**: `spawned_by` は永続化されない（セッション内使い捨て）。tako 再起動後の
  spawn は既存 worker を領域と認識できず新設パスに落ちる（許容。worker はタスク単位で
  使い捨てる運用のため）。grid の列数は n ≤ 100 で ratio ≥ 0.1 に収まり MIN_SHARE
  クランプと整合する

### ⚠️ PTY セッション破棄のハマりどころ（2026-06-11 常用クラッシュの教訓）

- **alacritty に既定シェル解決を任せない**（`tty::Options.shell = None` 禁止）。macOS では
  setuid root の `login` ラッパ経由になり、ペイン close 時の `Pty::drop` が
  `kill(login, SIGHUP)` を権限エラーで失敗（返り値無視）→ `child.wait()` 永久ブロック →
  **close のたびに master fd・signal fd・IO スレッド・login プロセスがリーク**する。
  本家 alacritty はウィンドウ close = プロセス終了のため顕在化しないが、tako はペイン単位で
  セッションを破棄するので直撃する（fd 枯渇 → PTY 生成失敗）。
  tako は `$SHELL` をユーザー権限で直接 spawn する（`TerminalSession::default_shell`、`-l` 付き）
- **PTY 生成失敗で panic しない**。GPUI のイベント処理は FFI コールバック内のため、
  panic は unwind できず SIGABRT でアプリごと落ちる。`spawn_session` は Result を返し、
  失敗時はペインを巻き戻して CLI / MCP へエラー応答する。
  回帰はセルフテスト 40 / 40b（split→close ストレス + fd リーク検査）で機械検証する

### PTY IO ループは tako 側に持つ（`tako-core::pty_loop`。#817）

alacritty_terminal の `EventLoop` は使わず、**同等のループを tako が持つ**。理由は 1 点だけ:

upstream は reader スレッドの**スタック**に `[0u8; READ_BUFFER_SIZE]`（1 MiB）を置く。
ゼロ初期化なのでスレッド開始時点で全ページが dirty になり、**ペイン 1 枚 = 約 1.03 MB が常駐**
していた（16 ペインで stack 17 MB。#814 の実測）。`READ_BUFFER_SIZE` は `pub(crate)` で
外から下げられず、`Builder::stack_size` を絞っても memset された分は reserve ではなく
resident なので減らない（減るのは仮想サイズだけ）。**バッファをヒープへ動かすには
ループ自体を持つしかない**。

移植にあたっての約束:

- **挙動は upstream と同一に保つ**。ロック粒度（`MAX_LOCKED_READ` = 64 KiB）、
  バッファ上限に達したときのブロッキングロック（= PTY のバックプレッシャ特性）、
  シャットダウン順序（`Msg::Shutdown` → ループ脱出 → `deregister`）を変えない
- 読み取りバッファは 64 KiB 始まり。ロックが取れている通常経路は `MAX_LOCKED_READ` で
  打ち切られるので **read / parse の回数は upstream と同じ**。足りないとき（ロック競合中に
  64 KiB を超えて届いたとき）だけ上限 1 MiB まで倍々で伸ばし、`pty_read` の最後に戻す
- poller のトークンは Windows では upstream が `pub` で出しているものを使い、Unix だけ
  `pub(crate)` の値を写す。**写し違いはハングとして現れるので単体テストで潰す**
  （実 PTY を張って読み取り / 子プロセス終了イベントのキーを確認する。値を壊すと
  ハングではなく FAILED になるところまで作ってある）
- **子の終了を知らせる時点で、その子の出力は全部画面に入っている**（#1707 / #1628）。
  子の終了を観測した腕は `break 'event_loop` でループを畳み、**その先で PTY を読む者は
  いない**ので、そこで読み残した末尾は永久に失われる。だから `ChildExit` を送る**前に**
  PTY を読み切る（`drain_after_child_exit`）。1 回の `pty_read` は `MAX_LOCKED_READ`
  （64 KiB）で切り上げるため、**繰り返さないと 64 KiB より後ろが落ちる**。
  この契約はペインの表示だけでなく、終了後に端末内容を読む経路すべて
  （ペインログ FR-5.13・`tako logs`・`tako run` の結果）が依存している
- **子が終わったら必ず `ChildExit` で知らせる**（#2114。upstream から意図して変えた点）。
  unix の master は、スレーブが全部閉じて出力を読み切った後の write が **EIO** になる
  （macOS で実測。子が tty を閉じて生きている間も同じ）。子の終了の合図（SIGCHLD）は
  別の経路で後から届くので、負荷の下では「子が終わる → 溜まっていた端末の応答や打鍵の
  書き込みが EIO → 合図が未処理」の順になる。upstream はここで `break 'event_loop` するため、
  `Pty` の drop が子を SIGHUP + wait で回収し、**子の終了が誰にも届かない**（ペインは子の死を
  知らず、#1857 の再 attach も発火しない）。tako は書けない入力を捨て、PTY の fd を監視から
  外して（R / W とも EOF が立ち続けるので、外さないと空回りする）合図を待ち、その腕が
  読み切りと `ChildExit` を通常どおり行う。A/B は `TAKO_2114_LEGACY=1`、再現の注入は
  `TAKO_2114_INJECT_CHILD_EVENT_DELAY_MS=<ms>`（合図の処理を遅らせる。これだけで無改変の
  `issue1857_*` が旧経路では「クライアント: pid は居ない」で落ちる = 待っている間に流した
  端末の応答がクライアントの終わった後の PTY へ届く）。番犬は
  `pty_loop::tests::issue2114_*`（実 PTY を包み、合図を握って順序を必ず作る）
- **登録より前に終わった子の `ChildExit` も落とさない**（#2729。Windows だけ）。Windows の
  子の終了の合図（alacritty の `ChildExitWatcher`）は、子が終わった時点で poller への登録が
  無ければ合図を内側のチャネルへ積むだけで **poller を起こさない**（読み取り側の
  `UnblockedReader::register` は初回の登録で必ず 1 回起こすが、子の側にはその段が無い）。
  ループは PTY を張った後に別スレッドで登録するので、すぐ終わる子（`cmd.exe /c exit 0`）が
  登録より先に終わると `ChildExit` が永久に届かない（Windows CI の `tick_screens` のテストが
  30 秒待って落ちた間欠）。tako は登録の直後に子のトークンの完了パケットを 1 つ置き
  （`arm_child_event`）、子の腕が積まれた合図を拾う。unix は合図が SIGCHLD のパイプに残り
  level の poll が登録の後に拾うので何もしない。A/B は `TAKO_2729_LEGACY=1`。番犬は
  `pty_loop::tests::issue2729_*`（合図が積まれたのを見届けてからループへ渡し、順序を必ず作る）
- 由来と改変内容の告知は `THIRD-PARTY-NOTICES.md`（Apache-2.0 → GPL-3.0-or-later は一方向互換）

**「tako は使っていない」に見える段を落とさない**（#1707 の教訓）。#817 の移植は upstream の
`drain_on_exit` を「tako が使っていない」として落としたが、実際には `..tty::Options::default()`
の既定 `false` を受け取っていただけで、tako が選んだ挙動ではなかった。結果として上の契約が
**3 か月のあいだ破れていた**（Windows で短命な子の出力の末尾が消える。ConPTY は別スレッドが
メモリ上のパイプへ中継するため子が tako より先に走り切れる。unix の pty に中継は無く子は
tako が読むまで書き進めないので、この欠落は Windows でしか表に出ない）。

alacritty_terminal を上げるときは `event_loop.rs` の差分を見て、上の 3 点（ロック粒度・
上限到達時の挙動・トークン）に変更が無いかを確認すること。

## 制御プレーン（コンセプト①の 3 層）

### 環境変数注入（共通基盤）

TerminalSession がシェルを spawn する際に注入する:

| 変数 | 内容 |
|---|---|
| `TAKO_PANE_ID` | 呼び出し元ペインの ID |
| `TAKO_TAB_ID` | 所属タブの ID |
| `TAKO_SOCKET` | IPC エンドポイント（macOS: Unix domain socket パス、Windows: named pipe 名） |
| `TAKO_MCP_URL` | 内蔵 MCP サーバーの接続先（Layer2 自動発見用。**Phase 3 で注入開始**） |
| `TAKO_TOKEN` | 接続認証トークン（セッション毎に生成。外部プロセスの接続拒否に使う） |
| `CLAUDE_CODE_PLUGIN_DIRS` / `TAKO_CLI` | tako mod（#1879。下の「Layer 3b」）の展開先と実行中の tako CLI。条件を満たすペインだけ |

Phase 2 時点では `TAKO_MCP_URL` 以外の 4 つを `TerminalSession::spawn`（`SpawnOptions.env`）
経由で注入済み（tako-app の `spawn_session`）。

### Layer 1: CLI（`tako-cli`）→ ✅ 実装済み（Phase 2、2026-06-11）

- 単一バイナリ `tako`。`TAKO_SOCKET` + `TAKO_TOKEN` を読んで IPC サーバーに JSON-RPC で接続
- pane 指定省略時は `TAKO_PANE_ID` を呼び出し元として使う（FR-2.2.7）
- `TAKO_SOCKET` が無ければ「tako の外で実行されている」エラー（FR-2.2.8）
- サブコマンド: `split` / `send` / `focus` / `list` / `read` / `close` / `title` /
  `resize` / `equalize` / `tab new` / `tab select` / `tab move-pane`（カタログは FR-2.5）
- IPC プロトコルは MCP ツールと同じ操作セットに 1:1 対応させ、実装を共有する

### IPC トランスポート（Phase 2 実装メモ）

- ワイヤ形式: **1 行 1 JSON の JSON-RPC 2.0 サブセット + `token` フィールド拡張**
  （`crates/tako-control/src/protocol.rs` が正）。操作セットは FR-2.5 と 1:1
- **操作のディスパッチは `tako-control::dispatch`（`ControlHost` trait）に一元化**。
  tako-app の IPC 受信ループと Phase 3 の MCP サーバーが**同じ dispatch を呼ぶ**ことで、
  設計原則 5（UI でできることはすべて AI からもできる）のセマンティクスを一箇所に保つ。
  ControlHost は 8 つの責務別サブトレイト（`WorkspaceHost` / `SessionHost` / `TmuxHost` /
  `UiStateHost` / `PreviewHost` / `WebViewHost` / `RemoteHost` / `SystemHost`）のスーパー
  トレイト（blanket impl で合成。`host.rs`）。dispatch のシグネチャ `&mut dyn ControlHost`
  は不変（Issue #86）
- unix: `$TMPDIR/tako-<pid>-<seq>.sock`（パーミッション 0600）+ 32 バイト CSPRNG トークン
  （getrandom）。accept スレッド + 接続毎スレッドのブロッキング IO で受け、リクエストは
  futures channel で UI スレッドへ渡して dispatch する（tokio を持ち込まない方針を維持）
- **`IpcServer` の drop は受け口を閉じる**（#2136）: 旗を立てて自分の受け口へ 1 本繋いで
  accept を起こし、accept スレッドが listener（windows は待ち受け中のパイプ）を手放すのを
  上限 2 秒で待ってから戻る。張っていた接続は切らない。起こせない（ソケットファイルを外から
  消された）ときは待たずに戻る。A/B は `TAKO_2136_LEGACY=1`
- **クライアントの 1 往復には応答を待つ上限がある**（FR-2.2.12 / #2123）: 上限は要求の種類から
  決まる 1 実装（`protocol::reply_timeout`。順番待ち 30 秒・その心拍と done 5 秒・外の仕事の終わりを
  待つ要求は上限なし・それ以外は安全網 300 秒）。unix は締め切りつきのソケット（読み書きの度に
  残り時間を入れ直す。macOS は相手が閉じた後の入れ直しを EINVAL で拒むので、その読みは待たない
  読みを 1 回だけして届いている応答を読む = #2169）、windows の named pipe は往復を別スレッドで
  回して待つ。時間切れは他の候補へ回らない（固まった GUI で待ちが候補の数だけ伸びるため）
- **remote daemon → GUI の読み取りは両 OS とも同じ上限で打ち切る**（FR-6.28 / #2774）: 上限は
  `remote::APP_IPC_READ_TIMEOUT`（10 秒・読み取り 1 回あたり）の 1 つで、unix はソケットの
  `set_read_timeout`、windows は境界 B3 の `named_pipe::connect_client_stream` が返す
  `PipeStream`（overlapped で開き、上限を過ぎたら `CancelIoEx` → **取り消しの完了まで待って**から
  `TimedOut` を返す = スレッドもハンドルも残さない）。CLI の `connect_client`（同期の `File`）は
  変えていない（CLI は上の別スレッドの待ちで上限を持つ）
- CLI / MCP からの `close` は「最後のタブの最後のペイン」を拒否する
  （アプリ終了に等しい操作は UI の cmd+W のみ。FR-2.5.9 の安全性方針）
- **接続情報の永続化と発見（FR-2.2.9、2026-06-12）**: アプリ起動時に
  `<data_dir>/control.json`（0600 / 親ディレクトリ 0700。tmp + rename で原子的に更新）へ
  socket / token / mcp_url を書き出す（`tako-control::discovery`）。CLI は
  環境変数 → 発見ファイルの順で解決し、env があっても**接続不可・認証失敗のときだけ**
  フォールバックする（操作エラーはそのまま返す）。複数インスタンスは
  最新起動がファイルを上書き = 最新優先。終了時の削除はしない（GPUI の終了経路で
  Drop が保証されない。残骸は接続失敗として顕在化し、誤接続はトークンで防がれる）
- **IPC ソケットの置き場（`tako-core::ipc_socket`。#1441）**: 決め方はこの 1 実装が正で、
  bind 側（`ipc.rs`）も繋ぐ側の診断（`tako check-health` のオフライン経路）も通る。
  1. `<data_dir>/tako.sock` が `sun_path` の上限（macOS 103 / Linux 107 バイト）に
     収まるならそこ（2026-06-23 に PID 入りから固定パスへ変えた性質 = **再起動をまたいで
     既存クライアントがそのまま繋ぎ直せる**を保つ）
  2. 収まらないなら `<$TMPDIR>/tako-<data dir の 16 桁 FNV-1a>.sock` へ逃がし、
     data dir 側には参照ファイル `tako.sock.path` だけを残す。**pid ではなくハッシュ**
     なのは 1 の性質を短縮パスでも保つため。`$TMPDIR` 自体が深い機のために `/tmp` も候補。
     1〜2 の順と長さの測り方は ssh の ControlPath（下の項目）と共有し、正本は境界 B35
     `platform::unix_socket::place_with`
  3. **symlink では解決しない**（`sun_path` の上限は繋ぐ側が `connect()` へ渡すパスに
     掛かるので、長いパスの symlink を置いてもクライアントが同じ上限で弾かれる）
  4. 生きた先客が居るパスは奪わない（先客が居れば pid 入り一時パスへ逃げる）。短縮パスは
     data dir ごとに安定 = 取り合いが起きうるので、固定パスと同じ判定を掛ける。
     **「繋がらない」を残骸と読む前に確かめる**（#2360 / FR-2.2.15）: 判定は
     `ipc_socket::judge_occupant` の 1 実装で、1 本繋いで受ければ生きている（`live`）。
     繋がらなければ接続情報（control.json と instances/）にそのパスの持ち主として載った
     自分以外の生きた tako-app（`discovery::live_owner_of`。pid の再利用はプロセス名で外す）を
     探し、居れば満杯か詰まっているだけ（`busy`）。居なければ 50 / 100 / 200 ms の間を置いて
     繋ぎ直し、最後まで繋がらなければ残骸（`dead`）として消して張る（落ちた後の初回起動だけ
     最大 350 ms 遅れる）。修正前は connect 1 回だけで、生きた GUI の受け口が満杯
     （backlog あふれ = macOS は ECONNREFUSED）の瞬間に control.json の無い 2 つ目の
     tako-app が起動すると、生きた受け口を unlink して奪った（#2002 の「同じパスを別の受け口が
     作り直した」の候補）。同じ判定を明示パスの受け口（#1994）と 6 の見張りの「別の実体の
     生死」も通る（番犬 `issue2360_socket_liveness_watchdog` が判定の外の connect を名指す）。
     奪わずに一時パスへ逃げたら、tako-app はそれを**多重起動の第三のガード**として読み、
     セカンダリで起動する（#113 の control.json の pid・#177 の tmux クライアントが盲目でも、
     固定パスを握る生きた受け口は同じ data dir の別の tako）。判定は persist.log に
     `[pid N]` つきで 1 行、`check_health` の `ipc.fixed_path`（`state` = live / busy / dead・
     `pid`・`reason_text`）へ。A/B は `TAKO_2360_LEGACY=1`（connect 1 回・第三のガード無し）。
     **残る穴**: 接続情報に載っていない受け口（記録ごと消えた・別の置き場）が 350 ms を超えて
     accept しない（止まっている）ときは残骸と読む
  5. bind の成否は `ipc_socket::record` で 1 回記録し、`check_health` の `ipc` 節と
     GUI の通知欄（`notify_ipc_unavailable`）が読む。**立たなかったら黙らない**
     （旧実装は `eprintln!` 1 行だけで GUI を普通に立て、CLI / MCP から一切操作できない
     状態が無言で始まっていた = #1441 の症状）
  6. **立った後にパスから切り離されたら張り直す**（#2002 / FR-2.2.13）。accept スレッドは
     `poll` + 時間切れ（既定 10 秒・`TAKO_IPC_WATCH_MS`）で待ち、時間切れのたびにパスの
     `lstat` の (dev, ino) を bind した時の値と比べる（判定は `ipc_socket::classify` の
     1 実装）。消えていた・誰も受けない別の実体に替わっていた → 同じパスへ張り直して
     persist.log に 1 行。生きた別の受け口が握っている・ソケットではないファイルがある →
     奪わない / 触らない（状態の変わり目に 1 行）。置き場の dir が消えていたら作り直さない。
     張り直した listener は accept スレッド自身が差し替える（別スレッドから fd を触らない）。
     drop は**自分の実体のときだけ**ファイルを消し、起こす 1 本もパスが自分のときだけ繋ぐ
     （相手のファイルを消すと今度は相手が切り離される）。終了の最中は張り直さない。
     記録は `ipc_socket::record_watch` → `check_health` の `ipc.watch`（間隔・確認回数・
     張り直し回数・最後の理由）と、切り離されたままなら `issues` の warning。
     A/B は `TAKO_2002_LEGACY=1`（見張らない = 接続が来るまで眠る修正前の待ち）。
     段 1 の切り分け（2026-10-24）: 一斉接続（300 本）は一時的な refused だけ、
     fd の上限（launchd の既定 256 を模して 160）は「繋がるが送信で ENOTCONN」で、
     どちらも負荷が引けば戻る。**戻らない refused を作ったのは「同じパスを別の受け口が
     作り直して閉じた」形だけ**（GUI の accept スレッドは `__accept` で待機・CPU 0%）。
     Windows の named pipe はパスに実体が無いので対象外（Windows の「戻らない」は 9）
  7. **fd の上限を起動時に引き上げる**（#2359 / FR-2.2.14）。上の a2 の形（上限に届くと
     接続を受けても `spawn_conn` の `try_clone` が EMFILE で落ちてすぐ閉じ、CLI は送信の
     ENOTCONN / EPIPE / EINVAL か「応答が返らなかった」）を、Finder 起動の soft 256 では
     約 60 ペインで踏む（GUI は 1 ペインで fd 4 本 = PTY の master・kqueue・UnixStream の対。
     IPC の接続は 1 本で 2 本 = 読み書き）。
     tako-app の main が最初の PTY より前に `platform::fd_limit::raise_at_startup` を呼び、
     soft を `min(hard, OPEN_MAX = 10240, kern.maxfilesperproc)` へ上げる（hard は触らない・
     失敗しても続行・persist.log に 1 行）。**ペインの PTY の子には起動時の soft を戻す**
     （`fd_inherit` の fork の子ハンドラが掃除の後に `restore_for_child` = async-signal-safe。
     tmux 3.6b は上限を変えないので、attach が起こす器の tmux サーバーと器のペインのシェルも
     起動時の値になる = ユーザーのシェルの `ulimit -n` は修正前と同じ）。std の `Command`
     （posix_spawn）で起こす裏方は引き上げた値を受け継ぐ。使用数は
     `proc_pidinfo(PROC_PIDLISTFDS)`（fd を開かずに数える = 枯渇の直前でも読める）で、
     `check_health` の `fd_limit` 節と 80% 以上の warning が読む。
     Windows は対象外（ハンドルは 1 プロセス 2^24 本まで）
  8. **器の tmux サーバーにも引き上げた値を渡す**（#2367 / FR-2.2.16）。7 のままだと器のサーバーも
     起動時の soft で動き、1 ペインで fd 3 本（+ 基礎 6 本）なので soft 256 では約 80 ペインで詰まる
     （上限に届くと新しいペインは `fork failed: Too many open files`、器への問い合わせはすべて
     `server exited unexpectedly`）。**戻す場所を 1 段ずらす**: 器の attach クライアントだけ fork の
     子ハンドラで戻さず（`fd_limit::with_children_raised`。`TerminalSession::spawn` が引数の並びに
     段があるときだけ構える = 段を通らないシェルへ引き上げた値が届く形を作らない）、器の中のペインの
     子は tmux の残余引数（2 語以上 = `execvp`）に置いた GUI 自身の実行ファイル
     （`__tako-container-exec <起動時の soft>`）を通す。段は soft を下げて fd 3 以上へ CLOEXEC を
     立て、tmux の `spawn.c` が自分で起こすはずだった形（`$SHELL` を `-<名前>` でログイン起動 /
     `$SHELL -c <コマンド>`。`SHELL` は tmux が子の env に置いた default-shell）を exec する。
     採らなかった案: `zsh -f -c 'ulimit -Sn …; exec -a …'`（`SHLVL` が 1 段ずれ・`/etc/zshenv` を
     読む）・シェル統合で戻す（統合の無いシェル・明示コマンドに効かない）・tako が先に
     `new-session -d` でサーバーを起こす（初期寸法と `-A` の作り方が変わる）。段に CLI ではなく
     GUI の実行ファイルを使うのは版ずれが起きないため（exec の上乗せは debug ビルドで約 11 ms・同じフレームワークをリンクした空の実行ファイルで約 3 ms）。走っている間に
     実行ファイルが置き換わったら（置いたときの dev / inode と違う）段を使わない: 印を知らない古い版の
     GUI は印を無視して窓を開いてしまうので、その間の器のペインは修正前の形で起こす。
     既に走っているサーバーの上限は変わらない（`fd_limit.container.limit = predates`）
  9. **Windows の名前付きパイプの待ち受けを作れなくても止まらない**（#2361 / FR-2.2.17）。
     accept スレッドは 1 本受けるたびに次のインスタンスを作って待つ。修正前はその作成が
     1 回失敗すると `break` してスレッドごと終わり、待ち受けが 1 つも残らなかった
     （GUI は生きているのに CLI / MCP の stdio が届かない。コードと注入で再現・実機は未確認）。
     いまは `ipc_socket::create_with_retry` が作れるまで 100 ms から倍々で最長 5 秒の間を置いて
     作り直す（失敗 1 回に眠り 1 回 = 作成は最長 5 秒に 1 回まで。眠りは accept スレッドの中）。
     眠った後に drop が止めにかかっていれば作らずに抜け、作った直後にも止めを見てから待つ
     （待ち受けが無い間は drop の起こす 1 本が繋がらないので、待つと誰も起こさない）。
     続いた失敗は 1 回の途切れとして `PipeInstances` に数え、persist.log へ始まりと戻りの 2 行
     （60 秒以内に続く途切れは畳んで数だけ残す・パイプ名は載せない）、`check_health` の
     `ipc.pipe` と作れないままの warning。A/B は `TAKO_2361_LEGACY=1`、注入は
     `TAKO_2361_INJECT=<回数>`（`named_pipe::create_server_instance` の入口で効く。
     テストは名前ごとの `named_pipe::inject_create_failures`）。
     **残る穴**: 1 本受けてから次のインスタンスを作るまでの一瞬は待ち受けが無く、その間に繋いだ
     クライアントは `ERROR_FILE_NOT_FOUND` で即座に失敗する（修正前からある窓。作り直しの間は
     この窓が最長 5 秒に伸びる）
- **ssh の ControlPath の置き場（`tako-core::remote_fs::control_path`。#2855）**: IPC と同じ
  境界 B35 の `place_with` を通る。違いは 2 つ。**上限から OpenSSH の一時の接尾辞 17 バイトを引く**
  （master は `<ControlPath>.<16 文字>` へ bind してから link する = openssh-portable `mux.c` の
  `muxserver_listen`。一時パスが `sun_path` を超えると `ENAMETOOLONG` → `cleanup_exit(255)` で、
  **ログインの後に ssh ごと落ちる**。上限は macOS 86 / Linux 90 バイト。#2855 の前は安全域 92 で、
  87〜92 バイトがすり抜けていた）。**短い置き場（`$TMPDIR` / `/tmp`）は書けるかも見る**（ソケットを
  作るのは ssh なので、書けない置き場を渡すと同じく exit 255 = #1040 と同じ形）。どの候補も使えなければ
  `None` = ControlPath を渡さずに多重化なしで繋ぎ、`remote_fs::multiplexing_for(host)` が偽になる
  （`liveness` は `Unknown`・`ensure_master` は器を作らない・ペインの成功の出口は `ssh_progress` の
  規則 ⑥・ペインを開く dispatch が persist.log へ長さの理由だけを 1 行）。多重化の無い Windows（B26）は
  ControlPath を渡さないので上限を掛けない（第一候補のまま = 修正前と同じ答え）

- **Windows の本体の受け口（名前付きパイプ）の名前（#2940）**: 決め方は
  `tako_core::ipc_socket::plan_pipe_name`（純関数。env を読む入口は `pipe_name_plan_from_env` だけで、
  `ipc.rs` の `windows_imp::preferred_pipe_name` が呼ぶ）。パイプ名の名前空間はマシン全体で 1 つなので、
  unix（data dir ごとのソケット）と違い、名前に data dir が入らないと別の data dir の tako どうしが取り合う。
  | 起動 | 名前 |
  |---|---|
  | 本番 | 固定名 `\\.\pipe\tako-<ユーザー>`（再起動をまたいで同じ。変えない） |
  | 検証プロセス（`paths::is_verification_process` = `TAKO_ISOLATED` / visual-test / テスト） | data dir ごとの名前 `\\.\pipe\tako-<ユーザー>.<data dir の 16 桁>`（data dir が決まらなければ一時名） |
  | セカンダリ・単体テスト・セルフテスト | pid 入りの一時名 `\\.\pipe\tako-<ユーザー>-<pid>-<連番>` |

  `<ユーザー>` は `USERNAME` から英数字と `-` / `_` だけを残したもの（`pipe_user_tag`）なので、区切りの `.` を
  含む検証の名前は**どの利用者の固定名・一時名とも一致しない**。data dir ごとに安定なので、同じ data dir で
  起こし直した検証の GUI は同じ名前に戻る（psmux は update-environment が効かず、器のペインのシェルの
  `TAKO_SOCKET` は起こした時の値のまま = #1886）。同じ data dir の 2 本目は先客が名前を持っているので一時名へ
  逃げる（`FILE_FLAG_FIRST_PIPE_INSTANCE` の失敗 = 固定名と同じ扱い）。長さは 95 文字まで（利用者名を 64 文字で
  切る。上限 256）。CLI は discovery（control.json）に書いた実際の名前で繋ぐので名前の決め方を知らない。
  修正前は検証起動の GUI も固定名を取り、隔離の GUI が先に立つと本番の GUI が一時名へ逃げ、本番の器のペインの
  シェル（固定名の `TAKO_SOCKET`）から叩いた CLI が隔離の GUI へ繋がった。A/B は `TAKO_2940_LEGACY=1`、
  番犬は `issue2940_verification_pipe_name_watchdog`、実経路は `crates/tako-cli/tests/issue2940_isolated_pipe_name.rs`。
  アクセス制御は既定 DACL（同一ユーザー）+ トークン認証の二段（`platform::named_pipe`）

### Layer 2: 内蔵 MCP サーバー → ✅ 実装済み（Phase 3、2026-06-11）

#### 構成: トランスポート非依存エンジン + 2 トランスポート

- **MCP エンジン**（`tako-control::mcp`）: initialize / tools/list / tools/call の JSON-RPC
  処理とツールカタログ。**実行は IPC と同じ `dispatch` を呼ぶだけ**（操作セマンティクスの
  一元化 = 設計原則 5。MCP 固有の操作実装はゼロ）
  - `mcp/mod.rs`: 公開ファサード、JSON-RPC、UI スレッドで実行できない special handler
  - `mcp/catalog.rs`: 133 ツールの名前・説明・入力スキーマ（公開契約の正）
  - `mcp/request.rs`: MCP 引数から `protocol::Request` への変換と入力検証
  - `mcp/http.rs`: localhost HTTP の認証・受信・応答
  - `mcp/tests.rs`: エンジン / Request 変換 / HTTP の単体・往復テスト
  公開 API（`tools` / `handle_message` / `McpSession` / `McpServer`）はファサードから維持する。
  全カタログ JSON は `testdata/mcp_tools_full_snapshot.json` で順序を含め固定し、さらに全ツール名が
  `Request` 変換か明示 special handler のどちらかへ到達することを網羅テストで保証する。
  新ツール追加時の編集先は catalog / request（長時間処理だけ mod.rs の special handler）へ限定し、
  HTTP・stdio・dispatch・CLI の接続コードへ同じ定義を重複させない。
- **トランスポート 1: Streamable HTTP**（`McpServer`、tako-app に内蔵）:
  127.0.0.1 の空きポートに tiny_http（同期・スレッドベース。tokio を持ち込まない方針を維持。
  公式 SDK rmcp は tokio 必須のため不採用）で立て、URL を `TAKO_MCP_URL` として全ペインへ注入。
  認証は `Authorization: Bearer <TAKO_TOKEN>`（IPC とトークン共有）+ Origin ヘッダ検証
  （非 localhost は 403。DNS リバインディング対策）。POST のみ実装（GET の SSE ストリームは
  サーバー発信を持たないため 405）。**Windows でも動く**（named pipe 未実装の Phase 6 まで、
  Windows のエージェント連携は HTTP 側が受け皿になる）
- **トランスポート 2: stdio ブリッジ**（`tako mcp serve`、tako-cli）:
  stdin/stdout で MCP を話し、実行だけ IPC へ `origin="mcp"` で中継する。
  接続情報は**起動される度に** `TAKO_SOCKET` / `TAKO_TOKEN` / `TAKO_PANE_ID` を環境変数から
  読む（エージェントの子プロセスとして起動されるため、ペインのシェル → エージェント →
  ブリッジと環境が継承される = 呼び出し元ペインの特定が自動で成立する）。
  tako の外で起動された場合は **0 ツール**を返して無害化する
  - **常駐の軽さ（#2021）**: claude 1 本に 1 本、claude が終わるまで常駐するので、常駐する側を
    小さく保つ（実測と比べた案は `.agent/plans/2026-10-lightweight.md` §5 の L6 と §11）。
    本体は `crates/tako-cli/src/mcp_bridge.rs`（IPC クライアント `ipc.rs` と一緒に `tako` / `tako-mcp`
    の 2 つの実行ファイルが共有する lib）。① `tako` は引数がちょうど `mcp serve` なら clap を通らない。
    ② tools/list の応答（約 200 KB）と未知パラメータの検出の表（`mcp::ParamsTable`）は、同じ実行ファイルを
    使い捨ての子プロセス（カタログ係 = env `TAKO_MCP_CATALOG_HELPER`）として起こして組ませ、出力を
    そのまま流す（同じ `handle_message` で作るので**応答のバイト列は変わらない**。子を起こせなければ
    同じプロセスで組む）。③ macOS の .app では `tako` が隣の `tako-mcp`（`build.rs` の
    `-dead_strip_dylibs` で libSystem だけをリンク）へ **exec で引き渡す**（pid は同じ。malloc を
    `MallocSpaceEfficient=1` で起こし、`tako-mcp` は起動直後にそれを env から消して子へ渡さない）。
    **登録のコマンドは `tako mcp serve` のまま**なので、既存の登録（user スコープ・`.mcp.json`・
    codex / agy）は移行なしで軽くなる。引き渡しは .app の中だけ（dev の `target/` は古い `tako-mcp` が
    残り得る）で、Windows は exec が無いので ①② だけが効く。`TAKO_2021_LEGACY=1` で 3 つとも止まる。
    前後の計測は `scripts/measure-mcp-bridge-2021.sh`
- **受け口へ渡すのは `ipc::submit` の 1 実装**（#1745）: IPC の接続スレッド・HTTP MCP の
  ハンドラスレッド・非同期 run の完了待ちスレッドがここを通る。**非同期 run の開始
  （`Request::OrchestratorRunStart`）だけは dispatch ではなくここで受ける**唯一の例外で、
  spawn と完了待ちのポーリングが UI スレッドの dispatch を往復するため UI スレッドでは待てない。
  待つ係と run のレジストリは受け口を持つ GUI プロセスに置くので、HTTP・stdio ブリッジの
  どちらから頼んでも同じレジストリに載り、`run_status` / `run_result`（dispatch）と CLI から
  同じ run が見える。#1745 まではこの処理が HTTP のハンドラにだけあり、stdio ブリッジからの
  非同期 run は `sync=true` を付けないと JSON-RPC エラーで返っていた。
  実経路の検証は `scripts/test-orchestrator-run-stdio-1745.sh`（3 経路 × 境界値）
- **変化の出来事の購読（`Request::Events`。FR-2.45 / #2731）も受け口で答える**: 外の購読者が
  長ポーリング（最大 30 秒）で待つので、`ipc::submit` が UI の受け口へ渡す前に
  `tako_control::events::answer` で答え、待ちは接続のスレッド（IPC は接続ごと・HTTP MCP は要求ごと・
  named pipe も同じ `submit`）の `Condvar` で行う（`Request::Queue` = #1994 と同じ形）。UI スレッドの
  dispatch へ来た要求は決して待たない。バッファは tako-core の `events::log()`（プロセスに 1 つ・
  1000 件のリング・同時の待ちは 8 本まで）で、書き手はドメインの書き換えの 1 か所（`Pane` の生成と
  `Drop`・`Pane::set_role`・`Tab` のタイトル・`ModHub::accept`）が前後の値を比べて積むだけ
  （UI スレッドに読み取りを足さない）。IPC / HTTP MCP にサーバー発信は足さない（#1884 の S6 も
  この `EventLog` と `Request::Events` に載せられる）

#### Claude Code「設定ゼロ接続」の検証結果（2.1.172、2026-06-11）

- Claude Code には**環境変数だけから MCP サーバーを自動発見する機構が無い**。
  登録経路は `.mcp.json`（プロジェクト）/ user・local スコープ設定 / `--mcp-config` フラグのみ
- プロジェクト `.mcp.json` の自動生成案は不採用: ユーザーのリポジトリを汚す・承認プロンプトが
  出る・URL とトークンがセッション毎に変わり静的ファイルと相性が悪い
  （`.mcp.json` は `${VAR}` 展開を持つため `${TAKO_MCP_URL}` 参照は可能だが、
  tako 外で開いたときに壊れた設定として残る）
- **採用: user スコープへの stdio ブリッジ登録（初回 1 回だけ）**

  ```sh
  claude mcp add --scope user tako -- /path/to/tako mcp serve
  ```

  以後はどのプロジェクト・どのペインでも設定なしでペイン操作ツールが使える。
  ブリッジが毎回環境変数を読むため URL / トークンの変動に強く、tako 外では 0 ツールで邪魔しない
- **tako が起こす claude（master / solo / worker）は登録に頼らず起動の行で受け取る**（#2912）:
  `--mcp-config=<data_dir>/worker-mcp/tako-<hash>.json` を 1 語で渡す（`--strict-mcp-config` は付けない）。
  登録は打ったシェルの `CLAUDE_CONFIG_DIR` の 1 か所にしか入らず、アカウント（#504）の設定 dir では
  tako のツールが 0 本になっていた。詳細は `.agent/orchestrator.md`「tako の MCP は起動の行で渡す」
- 実機検証は `scripts/verify-claude-mcp.sh`（GUI なしで IPC + MCP + dispatch を立てる
  `tako-control` の example `mcp_host` 内で実物の `claude -p` を実行。stdio / HTTP の両経路。
  ユーザーのグローバル claude 設定は変更しない `--mcp-config --strict-mcp-config` 方式）

#### 基盤となる公開ツール（Phase 3 で実装した 12 個。現在の全 133 ツールは完全スナップショットで固定）

`tako_list_panes` / `tako_split_pane` / `tako_send_input` / `tako_read_pane` /
`tako_focus_pane` / `tako_close_pane` / `tako_resize_pane` / `tako_equalize_layout` /
`tako_set_title` / `tako_create_tab` / `tako_select_tab` / `tako_move_pane_to_tab`

- 誤用しにくさを優先した設計: `tako_send_input` / `tako_read_pane` は **pane 必須**
  （省略で自ペインへ誤送信する事故を防ぐ）。`tako_close_pane` は pane 省略 = 自己片付け
  （FR-2.5.4）。スキーマは `additionalProperties: false` + enum で締める
- initialize の `instructions` とツール説明文に FR-2.7.5 の行動規範を埋め込み済み
  （レビューを求めるときは見せろ / 読んでほしければ開け / 方針相談は例を作って並べろ /
  終わったら片付けろ / 操作前に list で現状把握）
- 後段フェーズの追加ツール（案）: `tako_open_file`（プレビュー表示、FR-2.5.11）/
  `tako_open_url`（Web ビュー、FR-2.5.12）/ `tako_annotate`（注釈オーバーレイ、FR-2.6）/
  `tako_show_file` / `tako_show_diff` / `tako_show_url`（AI 成果物プレゼンテーション、FR-2.7）
- 呼び出し元ペイン特定（FR-2.3.3）: stdio = `TAKO_PANE_ID`、HTTP = `X-Tako-Pane` ヘッダ。
  pane 省略時のデフォルト対象が呼び出し元（= 同タブ）になる。ハードなスコープ強制は
  FR-2.3.5 のポリシー制御と併せて後段

### Layer 3: パッシブ検知 → OSC 7/133 は実装済み（2026-06-11）

- **OSC 7**（cwd 通知）→ ファイルツリーの cwd 連動（コンセプト②でも使う）
- **OSC 133**（プロンプトマーク）→ コマンド単位の区切り・実行中/完了の把握
- シェル統合スクリプトは zsh / bash / fish / PowerShell を同梱し、可能な範囲で自動注入
- **実装メモ（2026-06-11）**: vte は OSC 7/133 を unhandled で捨てるため、
  `EventedPty` の委譲ラッパ `TapPty`（`tako-core::osc_tap`、分割読み耐性スキャナ）で
  PTY 読み取りバイト列を EventLoop 手前で観測する（バイト列は不変更）。
  検知は `SessionEvent::Osc` → `TerminalSession` の cwd / `CommandState` へ反映し、
  dispatch の list（CLI / MCP）に `cwd` / `state` / `exit_code` として公開。
  シェル統合の注入は `tako-core::shell_integration`（zsh = ZDOTDIR / bash = PROMPT_COMMAND /
  fish = XDG_DATA_DIRS の 3 点セットを判定なしで常時注入。
  `TAKO_NO_SHELL_INTEGRATION=1` で無効化）
- **PowerShell（Windows）は起動引数で読ませる**（#2432。#525〜#2432 は `$PROFILE` へ管理ブロックを
  書いていた）。素のペインのシェルを決める 3 か所（器なし = `TerminalSession::spawn`、器 =
  `tmux_backend::wrap_options` / `PsmuxBackend::wrap_spawn`）が `shell_integration::pane_shell()` を引き、
  Windows だけ `-NoExit -EncodedCommand <統合スクリプトをテキストで読み [scriptblock]::Create で実行>`
  を足す（unix は `None` = 従来どおり。tmux へコマンドを渡すと zsh ラッパーが ZDOTDIR を食うため）。
  スクリプトファイルを実行しないので実行ポリシー（Restricted を含む）の対象外で、`-NoProfile` を
  付けないのでユーザーの profile も今までどおり読まれる。`-ExecutionPolicy Bypass` は採らない
  （ペインと子の PowerShell の Process スコープまで緩むため。グループポリシーで強制された AllSigned /
  Restricted にも負ける）。エージェント CLI の導入代行が取得した `install.ps1` を起こす形も同じ手
  （`platform::shell::powershell_script_text_args`。#2790・FR-2.33.1。#2791 から scriptblock はドットソースで
  走らせる = `irm | iex` / `-File` と同じスコープ。agy の `install.ps1` の取得物の片付けが `$script:` に依る。#2822 から本文は関数 `install.ps1` として定義してその名前をドットソースし、捕捉中だけ pwsh 7 の色を止める = 失敗の文にインストーラ本文と色の符号を載せない。#2828 から捕捉した出力の改行は `powershell_captured_text` で LF へ揃える = 失敗の文に CR を載せない。FR-2.33.1）。既知の制限: ペインの中で手で起こした
  入れ子の PowerShell には統合が入らない。残った `$PROFILE` のブロックは移行
  （`SchemaId::PowerShellProfile`）が取り除く。
  **読み込みは共有違反のときだけ読み直す**（#2659）: `ReadAllText` は他の書き手を許さない開き方なので、
  別のプロセスが `tako.ps1` を書いている数ミリ秒に当たると失敗する。本文（`powershell_bootstrap`）は
  共有違反（32 / 33）のときだけ 50ms おきに 10 回まで読み直し、それでも読めなければ統合が入らなかったことを
  表示言語の 1 行の警告で出す（置き場が無い・スクリプトが壊れているときは今までどおり黙る）。
  書き出し（`write_powershell_script`）は中身が同じなら書き直さない。A/B は `TAKO_2659_LEGACY=1`
- **listen ポート検知** → 検知層は実装済み（2026-06-12、FR-2.4.2。`tako-core::ports`）
  - macOS: libproc（`proc_listpids` → `proc_bsdinfo.e_tdev` とペインの PTY スレーブ rdev の
    突き合わせで「ペイン配下」を判定 → `PROC_PIDLISTFDS` + `PROC_PIDFDSOCKETINFO` で
    LISTEN 中 TCP を列挙）。libc に無い `socket_fdinfo` 系は SDK ヘッダから転記し、
    **自プロセスで実際に listen するユニットテストで ABI を e2e 検証**している。
    Windows: `GetExtendedTcpTable` + Toolhelp32 の親子で「根のプロセスの子孫」を集める（#524）。
    根は器なしなら PTY 直下の子、器（psmux）のペインなら器の中のシェル（#2935。再 attach したペインでは
    器のサーバーが死んだ旧クライアントの子のまま残り、新しいクライアントの子孫に入らないため）。
    器の中のシェルの pid は下の「tty 突き合わせの維持」と同じ 1 回の `list-panes` から採る
  - ポーリング方式（3 秒）。スキャンは background executor、結果は TerminalSession に保持し
    list / MCP の `listen_ports`（port / pid / process）として公開
- 検知結果は**提案チップ**（「localhost:5173 をプレビューで開く？」）として UI に出すだけ。
  承諾時のみペイン生成（強制分割はしない）。設定で全体を無効化可能（FR-2.4.4）

### Layer 3b: tako mod（エージェントの中からの構造化報告。FR-2.42 / #1879。2026-10-08）

画面の読み取り（Layer 3）は文言の変化に弱く、ctx% は statusLine を出していない claude からは
取れない。Claude Code の mod（プラグインの関数フック。2.1.287〜）は claude の**プロセスの中で**
動いて `$.session.usage()` や `turn.*` を構造で持つので、tako が mod を同梱して状態を送らせる。
設計の正本は `.agent/plans/2026-10-tako-mod.md`、要件は FR-2.42。

```text
crates/tako-core/claude-mod/ ──include_str!──▶ claude_mod::install()
                                               └▶ <data_dir>/claude-mod/tako/   （GUI 起動時 / tako setup。.app の外）
spawn_session ── claude_mod::decide + pane_env ──▶ ペインの env: CLAUDE_CODE_PLUGIN_DIRS / TAKO_CLI
                                                   （tmux は session_pinned_pairs で -e 固定 + update-environment）
claude（ペインの中）── mod: 1 秒 flush / 15 秒 heartbeat ──▶ $TAKO_CLI mod report（stdin の JSON）
   └▶ IPC → dispatch Request::Mod{report} → GUI のメモリの ModHub（45 秒で失効・session.end / close で破棄）
tako mod / MCP tako_mod ──▶ ModHub を読んで行に組む（報告が無い理由も出す）
（S2 #1880）claude_mod::lookup ──▶ ctx% / 使用制限 / ターン状態の一次ソース
   orchestrator self / worker_status / #749 の tick / チャットヘッダ ──▶ ctx_usage::resolve_full（mod → 画面 → transcript）
   limit_autoresume ──▶ LimitHint::from_mod（解除時刻だけ。停止の判定は画面）
```

- **通信路は CLI**（`$.process.run`）: dispatch に 1:1 で載り、tako の再起動をまたいだ tmux の
  claude も CLI の control.json フォールバック（FR-2.2.9）で新しいインスタンスへ届く（実測 6 秒）。
  HTTP MCP 直叩きは速いが再起動でポートとトークンが変わって壊れる（設計書 §2）
- **Claude Code の設定ファイルを書かない**: env で読ませるので設定 dir がいくつあっても関係なく、
  tako の外の claude は mod を読まない。止めるのは tako の設定（`tako mod off`）
- **classic 系が届かない環境がある**（組織アカウント。2.1.294 で実測）: 権限待ちは
  `classic.PermissionRequest` を正とし、届かなければ `tool.check` の ask ルール由来と
  AskUserQuestion / ExitPlanMode だけ拾う。報告の `classic_events` で区別できる（FR-2.42.7）
- 保持は**メモリだけ**（永続ファイルを増やさない = #916 のマイグレーション対象外）。
  設定 `claude_mod` だけが settings.json に載る（serde default で旧ファイルが読める）
- **一次ソース化（S2 #1880。FR-2.42.9〜12）**: 新鮮な報告は ctx%（`ctx_source: "mod"`）・
  使用制限（`rate_limits`。アカウント単位で束ねる）・ターン状態（`status_source: "mod"`）の**先頭**。
  引き当ては `tako_core::claude_mod::lookup` の 1 本で、使えないときは理由（`mod_absent` /
  `mod_stale` / `disabled` / `claude_too_old` / `legacy_env` …）を `ctx_mod_reason` / `mod_reason` に
  出して今の経路へ落ちる。**上限での停止と、答え方（respond）は画面のまま**（#813 の安全条件・
  respond は画面のダイアログを読む）。A/B は `TAKO_1877_S2_LEGACY=1`

## Phase 5.5: tmux バックエンド永続化（FR-5。2026-06-12 実装）

全ペインの PTY を tako 専用 tmux サーバー（`tmux -L tako`。ユーザーの既定サーバーとは
分離・専用 conf でユーザーの `~/.tmux.conf` は読まない）のセッションとして保持し、
再起動時に attach し直して実行中プロセス・画面内容ごと完全復元する。

- **spawn 経路**（`tako-core::tmux_backend::wrap_options`）: シェル直接 spawn の代わりに
  `tmux -L tako -f <conf> new-session -A -D -s tako-<rand>` を PTY 子プロセスにする。
  `-A` で「新規作成」と「再 attach」が同一コマンド（消えていたセッションは `-c` の
  保存 cwd で開き直しになる）。`-D` で多重起動時は最新インスタンスへ収束。
  **tako-app はこれを直接呼ばない**（#885）: `spawn_session` は `backend::wrap_spawn_for_pane`
  （`reserve` = 器の名前の検査 #428 → 器の `wrap_spawn`）を通り、`TmuxBackend` はここへ委譲、
  `PsmuxBackend` は器のオーナー記録（#177）を取ってから同じ組み立て（`wrap_options_for`）を呼ぶ。
  記録はペインを閉じた・端末が終わったときに `SessionBackend::release` で外す。
  器の内側の文字コード固定（#659）は `PaneSpawn::pin` として `TerminalSession::spawn_in` の門へ渡す。
  直呼びへ戻すと番犬 `crates/tako-core/tests/issue885_spawn_via_backend_watchdog.rs` が file:line で落とす
- **レイアウト**（`tako-control::layout` → `<data_dir>/layout.json`）: タブ / 分割ツリー /
  タイトル / role / cwd / セッション名を**ペイン・タブ ID ごと**保存し、復元時は同じ ID を
  再現（`Pane::restore` 等が採番カウンタを fetch_max で先へ進める）。これで tmux 内で
  生き続けるプロセスの `TAKO_PANE_ID` / `TAKO_TAB_ID` が再起動後も有効。旧 socket/token は
  CLI / MCP ブリッジの control.json フォールバック（FR-2.2.9）が吸収する。
  保存は 2 秒ポーリング + dispatch 後 + cmd+Q 時 + **`SIGTERM` 時**（差分時のみ書き込み）。
  `SIGTERM` は quit 要求へ読み替えて Cmd+Q と同じ `cx.quit()` を通す（#777。`tako_core::platform::quit_signal`）。
  握るからには「猶予（5 秒）を過ぎたら必ず `std::process::exit`」するウォッチドッグと**対**で入れる —
  でないとハング中に `kill` が効かないアプリになる。Windows は `SIGTERM` が無いので対象外
- **PC 再起動時の Claude 会話復旧**（Issue #139）: `tako-control::agents` が
  `claude agents --json` を 1 回取得し、tmux `pane_pid` への祖先照合で確定した
  backend session → Claude session ID 対応を 5 秒ごとにバックグラウンド更新する。
  `layout.json` の各ペインへ session ID を保存し、復元時は backend tmux session が
  **存在しない場合だけ** transcript の存在・ID 形式を確認して、新規ログインシェルの PTY へ
  `claude --resume <session-id>` を投入する。backend が生存する通常の tako 再起動では
  再 attach のみで二重起動しない。検出成功時に一覧から消えたペインの関連は削除し、
  ユーザーが明示終了した古い会話を次回 PC 起動で勝手に戻さない。制御は既存 persist 設定を共有
- **tmux 不在時の劣化と診断**（Issue #30。2026-07-02）: レイアウトの保存・復元は
  **tmux が無くても機能する**（PTY のみ直接 spawn に劣化。保存時は `session: None` +
  cwd、復元時は保存 cwd で新シェルを開く「構造のみ復元」）。かつては保存・復元とも
  `tmux_backend::available()` にゲートされており、tmux 未導入の配布先（Homebrew cask は
  tmux を依存に含まない）で **persist 全体が無音で不活性化**していた。結果は
  `<data_dir>/persist.log`（`tako-control::diag`。復元成否・理由・明示削除を記録、
  256KB で `.old` ローテート）と `tako persist` / MCP `tako_persist` の
  `layout_path` / `layout_exists` / `last_restore` / `log_path` で診断できる。
  破損 layout.json は上書きせず番号付きの退避（`layout.json.unreadable[.<n>].bak`）へ移す
  （`layout::stash_unrestorable`。#1824 で前回分を上書きする `.corrupt` の rename から寄せた）
- **close 整合**: 明示 close（×・cmd+W・CLI / MCP close）= バックエンドセッションも kill。
  アプリ終了・クラッシュ = detach のみ（= 永続化）。PTY 死亡由来の close
  （SessionNotice::Exited。`CloseReason` で明示 close と区別）はセッションを kill せず、
  全滅時も layout.json を保持する（Issue #30。2026-07-03 実機: サーバー死で全タブ道連れ）。外部 tmux に attach しただけの
  ペインは何も kill しない（kill 対象は `backend_sessions` 登録分のみ）。詳細は
  `requirements.md` FR-5 の close 整合節
- **明示 close の kill の失敗を捨てない**（#3109。2026-12-08）: `tmux_backend::kill_session` は
  「既に無い」（`TmuxRunError::means_gone` = 実測とソースで確かめた 4 文言だけ）を成功の
  `KillOutcome::AlreadyGone` として潰し、打ち切り・起こせない・読めない断りは `Err` で返す
  （`Backend::kill` も同じ。psmux は今の `psmux: can't find session` も成功に寄せる）。GUI の kill の
  スレッドは `tako_control::close_kill::CloseKill` の 1 実装を通る: kill の**前**に印
  `<data_dir>/backend-kill-pending/<セッション>.json` を書き（GUI が途中で終わっても残る）→ kill →
  persist.log へ「結果」の行（「要求」の行とは別）→ 失敗なら 2 秒置いて 1 回だけ再試行 → kill できた /
  既に無かったら印を外し、再試行も失敗なら理由を書き足して残す。次の起動は orphan 自動復帰が印の器を
  「復帰」タブへ戻さず、回収（`OrphanCleanupPlan::run` → `cleanup_orphans_with` の `closed`）が印の器に
  だけ猶予を当てずに kill し、`close_kill::reconcile` が印を片付ける（使用中へ戻った器 = protected・
  attach 中・取り込み表示のグループの仲間がいる、は kill せず印を外す）。起動時の回収が別の tako-app で
  見送られても、同じソケットを共有する相手が居なければ印の器だけは回収する（`closed_only`）。`tako tmux list` の
  `left_after_close` が印の器を示す。A/B は `TAKO_3109_LEGACY=1`（検証プロセスの中だけ）。要件は FR-2.16.18
- **attach クライアントの死とセッションの死を分ける**（#1857。2026-09-30）: PTY の子は
  tmux の **attach クライアント**なので、`SessionNotice::Exited` はセッションの死とは限らない
  （BSD pkill の引数順の罠で attach クライアント 24 本だけが SIGTERM され、生きていたセッションの
  ペイン 24 枚とタブが消えた実例）。Exited を受けたら `tako_core::backend_reattach::probe_session`
  （`list-clients -t =名`・上限 3 秒・background）で器に聞き、`ReattachState::decide` が決める:
  セッション / サーバーが無い → 従来どおり閉じる / 別のクライアントが attach 中 → 閉じる
  （`-D` の収束。奪い合わない）/ 直近 60 秒の再 attach が 5 回 → 閉じずに止まる / それ以外
  （生きている・確かめられなかった）→ 待ち（250ms → 4 秒）の後に **attach 専用**のクライアント
  （`tmux_backend::reattach_options` = `attach-session`。`new-session -A` だと終わっていた
  セッションに新しいシェルが生える）で同じペインの端末を張り替える。張り替え後に古い PTY から
  遅れて届く Exit を新しい端末へ誤配しないよう、配送は `TerminalSession::serial` を照合する
  （`TermSource` / `on_term_event_from`）。待ちの間・問い合わせ中に閉じたペインは、端末の番号が
  合わないので撃たずに終わる（蘇らない）。判断は persist.log に 1 行、状態は `list` / `read` の
  `backend_reattach`、手動は `tako persist reattach` / MCP `tako_persist` の `reattach`（同じ
  dispatch → host の 1 実装。PTY の張り替えは `after_dispatch` が消化して応答を実際へ差し替える）。
  psmux（Windows）は attach クライアントの終わり方を実測していないので従来どおり。
  A/B は `TAKO_1857_LEGACY=1`、番犬は `crates/tako-control/tests/issue1857_backend_reattach_watchdog.rs`
- **復元で 1 つの器を 2 本の端末へ繋がない**（#2486。2026-10-29）: `-D` の収束は「同じペインの多重起動」には
  正しいが、`layout.json` で表のペインどうしが同じ器の名前を持つと、2 本目が 1 本目を切り離し、上の判定
  （別のクライアントが attach 中）で 1 本目が**ペインごと閉じる**。復元ループは名前を `layout.json` から直接使わず、
  `tako_control::restore_vessels::TabVessels::claim` の結果（`vessel()`）から取る: 復元の順で最初のペインが器を持ち、
  2 本目以降は `None`（= `wrap_spawn_for_pane` が新しい器を払い出す）。会話の resume は器が生きている・先のペインと
  同じ会話なら止め、persist.log に `器の名前の重複: …` を 1 行（FR-5.22）。退避の重複は `shelved_restore::plan`（#1576）。
  A/B は `TAKO_2486_LEGACY=1`、番犬は `crates/tako-control/tests/issue2486_duplicate_vessel_watchdog.rs`
- **復元の直後の全滅で終了しない**（#641。2026-10-28）: 最後のタブが PTY 死亡で閉じると
  `remove_tab_with` の LastTab 分岐が終了する（#30）。起動時に器へ繋いだペインが繋いだ直後に
  全滅すると、次の起動も同じ復元で即終了するループになる（Windows の psmux で GUI が立ち上がらなかった）。
  そこで LastTab 分岐は終了の前に `TakoApp::rescue_after_restore` を通し、判断は
  `tako_control::restore_guard::Window::decide` の純関数 1 本に置く: 窓（`WINDOW` = 30 秒）は
  復元・orphan 自動復帰の後に `arm_restore_guard` が器のペインの枚数で開き、入力
  （`handle_key` / `paste_to_terminal` / 明示 close の `drop_backend_session_with` /
  IPC の `counts_as_input`）で閉じる。救済は器を使わないシェルのタブ（`direct_spawn` を
  `spawn_session` が 1 回だけ消費する）+ 死んだタブを Exited の close で外す（器は kill しない）+
  `layout.json.rescued` への退避 + `restore-guard.json` の連続回数。連続が `SKIP_AFTER`（2）に
  達した次の起動は `skip_restore_if_due` が layout の復元を見送る（復元の分岐の手前。
  orphan 自動復帰はそのまま走るので、生きている器は「復帰」タブへ戻る）。
  **器の不調そのもの（psmux の残骸）はここでは直さない**: 救済は「起動できない」を断つだけで、
  捨てた器は次の起動の orphan 自動復帰がまた試す。A/B は `TAKO_641_LEGACY=1`
- **共存のための conf**（`<data_dir>/tmux-backend.conf`、毎起動再生成）:
  `status off` / `prefix None`（tmux の UI・キー介入ゼロ）、`mouse on`（マウス要求
  アプリへの SGR 生転送に必要。**非マウスペインのスクロールは SGR ではなく
  tako 自身が copy-mode を駆動する** → 下記「スクロール制御」）、`allow-passthrough on`、
  `extended-keys always` + `terminal-features extkeys`（kitty / CSI u 維持）、
  `history-limit 10000`、`update-environment TAKO_*`（+ tako mod の `CLAUDE_CODE_PLUGIN_DIRS`。#1879）、
  `copy-mode-position-format ''`（copy-mode 右上の位置インジケータを消す。tmux 3.6 の
  既定書式は先頭行タイムスタンプ = **時刻表示**を含み、スクロール中に謎の時計として
  見える実機バグ (2) の正体だった。位置は tako 側スクロールバーが示す）。
  **conf はサーバー起動時にしか読まれない**ため、稼働中サーバーへは起動時に
  `backend().sync_config()`（tmux は `tmux_backend::sync_conf` = `source-file`・psmux は器ごと。#2484）で再適用する（下記の罠）。
  **中身は器の能力で出し分ける**（#974）: 行ごとに `Directive::needs` で
  「書くために器へ求める能力」を宣言し、`tmux_backend::backend_conf(caps)` が
  `BackendCapabilities` を見て組む（器の実装名で分岐しない）。psmux 3.3.7 は
  `extended-keys` / `extended-keys-format` / `terminal-features` /
  `copy-mode-position-format` を知らず、書くと 1 行につき 1 件の
  `psmux: N config warning(s):` が**ペインの出力へ**混ざって画面解析と `tako read` を
  汚す（実機実測）。警告が出る = その行は元から効いていないので、落としても器の挙動は
  変わらない。対応する能力は `extended_keys`（CSI u / kitty の要求を器へ渡せるか。
  #28 の前提。false の器のペインは修飾付き Enter を `ESC CR` で送る = #729・下記「修飾付きキー」）と
  `suppresses_copy_mode_indicator` で、どちらも `tako persist` /
  MCP の `backend` 応答に出る。拒否される設定の正本は
  `backend::psmux::UNKNOWN_OPTIONS`（実測で拒否されたものだけ。`default-terminal` /
  `escape-time` は psmux も受理して解釈するので含めない: psmux 3.3.7 のソースでは
  `default-terminal` がペインの子の `TERM` を決め、`escape-time` は prefix キーの後の待ちにだけ使う
  = `prefix None` の tako では効かない。どちらも #2484 で現状のまま残すと決めた）
- **器の conf の正本は 1 つ**（#2484）: psmux 版の conf（`backend::psmux::BACKEND_CONF` と
  `psmux-backend.conf` の書き手）は消し、`set -g warm off` を本番の conf の行の表へ能力
  `disables_shell_prewarm` つきで載せた（tmux は false = 書かない）。psmux は既定でサーバーごとに
  次のペイン用の pwsh（warm pane）と待機サーバー（`<ソケット>____warm__`）を先に起こすが、`-f` で起こす
  tako の器は待機サーバーを拾わない（psmux の仕様）ので丸ごと無駄だった（Windows 実機: 器 2 本で
  pwsh 10 本 → 4 本・private 291 MB → 115 MB）。書き手（`tmux_backend::write_conf_in`）は
  **内容が同じなら書かない**（#1314 の判断を寄せた。Windows では `-f` で読んでいる器のサーバーが
  置換先を開いていると rename が失敗し、器が conf 無し = `warm on` で起きる）。
  **走っている器への再適用は器ごと**: psmux はセッション 1 本ごとに別のサーバーで、`-t` の無い
  `source-file` は「いちばん最近のセッション」の 1 本にしか届かない。GUI は
  `backend().sync_config()` を呼び、psmux の腕（`PsmuxBackend::sync_config`）は器ごとに `-t` を付けて
  読ませてから、修正前に立った待機サーバーを `-L <ソケット>__ kill-server`（ポートファイルの名前が
  `<ソケット>____` で始まるサーバー = 待機サーバーだけ）で落とす。`warm off` を読んだサーバーは
  自分の warm pane を畳む。tmux の腕は従来どおり `tmux_backend::sync_conf`
- **器のクライアントは器の他の操作と同じ実行ファイル**（#2484）: `PsmuxBackend` の client は
  `backend::binary()` の `bin`（PATH で見つけた素の名前は境界 B16 の `exe::pin_process_path` で
  絶対パスへ寄せる = `TAKO_PSMUX_BIN` の指定も spawn に効く）。#885〜#2484 は `tmux::tmux_bin()`
  （psmux が配る `tmux.exe` を素の名前で）だった。tmux の器は従来どおり `tmux::tmux_bin()`
- **素のペインのシェルは psmux の包みの pwsh を挟まない**（#2484 の段 2。能力 `direct_inner_argv`）:
  psmux は `new-session` のコマンドを必ず `pwsh -NoLogo -Command "<cmd>"` で包む（`default-shell` も
  見ない）ので、統合つきの `pwsh -NoExit -EncodedCommand …`（#2432）は包みの pwsh の子として起き、
  器 1 本に pwsh が 2 本だった。psmux 3.2 以降は `new-session … -- <プログラム> <引数>…` を包まずに
  `CreateProcess` へ渡すので、素のペインのシェルはこの形で渡す（`tmux_backend::inner_args`）。
  **明示のコマンドは従来どおり包ませる**（包みの pwsh が `.cmd` / `.ps1` のシムの解決と `$PROFILE` の
  環境を担っている）。A/B は `TAKO_2484_LEGACY=1`（warm off・クライアント・段 2・器ごとの再適用・
  絶対パスへの寄せ・書き手の「同じなら書かない」をまとめて修正前へ戻す）。番犬は
  `crates/tako-control/tests/issue2484_psmux_warm_off_watchdog.rs`、実機の結合テストは
  `crates/tako-core/tests/psmux_backend.rs` の `本番が書くconfは警告なしで受理されwarm_offが効く` /
  `走っている器へ後からwarm_offを届けて待機サーバーを落とす` / `素のペインのシェルは包みのpwshを挟まずに起きる`
- **最後のセッションが消えても器のサーバーを残す**（#2741。`exit-empty off` = `tmux_backend::exit_empty_conf`）:
  tmux の既定（`exit-empty on`）では、最後のセッションが消えたサーバーは「終わる」と決めてからプロセスが
  消えるまで待ち受けのソケットを開いたままにし、その間に繋いだ器のペインのクライアントが
  `server exited unexpectedly` で即死していた（拒否ではないので新しいサーバーも起こさない。混んだ機で
  隙間が延びる = 隔離セルフテストの項目 739 / 749 の間欠）。器の conf と `sync_conf` の再適用でだけ効かせる
  （利用者の tmux へは読ませない）。能力は `keeps_empty_server`（psmux は未実測で false = 書かない）。
  **空のサーバーが残る**: 本番は器のソケットごとに 1 本（GUI の再起動をまたいで器を残す設計の続き。次の
  器のペインがそのまま使う）、使い捨てのソケットは後片付け（`cleanup_process_scoped` / `TmuxTestGuard`）が
  kill-server で落とす。空のサーバーへの `list-clients -t =<名>` は `no current target` を返すので、
  繋ぎ直しの生死（`backend_reattach::classify_probe`）はそれを「セッションが無い」と読む（読まないと
  無いセッションへ繋ぎ直しに行く）。e2e は注入（`history-file` を FIFO に向けてサーバーを終わり際で止める）つきの
  `crates/tako-core/tests/issue2741_container_exit_empty.rs`、番犬は
  `crates/tako-control/tests/issue2741_exit_empty_watchdog.rs`。A/B は `TAKO_2741_LEGACY=1`
- **シェル統合の共存**: tmux は OSC 7 / 133 を外へ転送しないため、統合スクリプトが
  バックエンド配下では OSC を `\ePtmux;…\e\\` パススルーで包む。同時に
  **TMUX / TMUX_PANE を unset** し、ユーザー自身の `tmux` 利用（ネスト）を
  素通しにする（バックエンドは見えない裏方）。
  **「バックエンド配下か」は tako が明示したソケット名で判定する**
  （`backend::BACKEND_SOCKET_ENV` = `TAKO_BACKEND_SOCKET` を `-e` で固定し、
  スクリプトは `$TMUX` のソケット basename と突き合わせる）。#1105 まで判定材料が
  **名前の接頭辞 `tako*` だった**ので、`TAKO_TMUX_SOCKET` に `tako` で始まらない
  名前を与えると統合が黙って無効化され、cwd 追従とコマンド状態が両方死んでいた。
  接頭辞は「この env を渡さない古い tako が立てたセッション」用のフォールバックとして残す
- **器のセッションへ固定する env（#1105）**: 器のサーバーのグローバル環境は
  **最初のクライアントから継承**され、後続セッションもその stale な値を使う
  （実測: `ZDOTDIR=A` で起動したサーバー上に `ZDOTDIR=B` のプロセスから
  セッションを作ると中のシェルは A を見る）。だから「呼び出し元プロセスごとに違う値」は
  `new-session -e` で作成時に固定する。正本は `backend::session_pinned_pairs` で、
  ペインごとに違うぶん（pane / tab の ID・#766 の側路の書き先・器のソケット名）と
  **インスタンスごとに違うぶん**（シェル統合の置き場 = `shell_integration::INJECTED_KEYS`）を
  合わせて返す。統合の置き場は `options.env` には載らない（`TerminalSession::spawn` が
  **外側 PTY** の env へ足す）ので、正本から直接引くのが要点
- **tty 突き合わせの維持**: ペイン配下プロセスの制御端末はバックエンドサーバー側の
  ペイン tty になるため、spawn 後に `list-panes -t =<session> -F '#{pane_tty}\t#{pane_pid}'`
  （`tmux_backend::pane_facts`）で解決して `TerminalSession::set_tty_name` で差し替える
  （listen ポート検知 FR-2.4.2 と tmuxview FR-2.13.2 が引き続き機能する）。同じ 1 回の答えの
  `#{pane_pid}` は側路の書き手（#1199）と、Windows のポート検知の根
  （`TerminalSession::set_container_shell_pid`。#2935）に使う

### スクロール制御（`tako-core::scroll`。2026-06-12 夜に方式転換）

> 2026-07-13 #159 で**スクロールバック表示はローカルミラー方式**
> （`tako-core::scroll_mirror`。capture ベース、copy-mode 非使用）へ再転換した。
> 表示系の現行仕様は `requirements.md` FR-2.5.13 と `scroll_mirror.rs` の
> モジュールコメントが正。本節の copy-mode 駆動の記述は Nested 解決・
> ターゲット表記・罠の記録として残す

バックエンドペインのスクロールバックは tmux 側にあり、ユーザーが自前 tmux を
ペイン内で attach していれば**ネスト先サーバー**にある。当初は SGR ホイールを
流し込んで tmux 既定バインドの copy-mode に任せていたが、実機で
① 1 イベント = 5 行で「ばっ」と飛ぶ ② copy-mode に入りっぱなしでキー入力が
飲まれる ③ copy-mode カーソルが画面に居座る、の 3 症状が出た。現方式:

- **解決**: `scroll::resolve_target` がペインの tty とネスト候補サーバーの
  `list-clients` を突き合わせ、実体（Backend / Nested）を特定する
- **駆動**: `scroll_by` / `scroll_to` が `copy-mode -e` + `send-keys -N n -X
  scroll-up/down` を正確な行数で発行（履歴ゼロでは copy-mode に入らない）。
  ターゲット指定は `=セッション名:`（**末尾コロン必須**。`=name` 単体は
  "can't find pane" になる）
- **出し分け**: 対象ペインの `mouse_any_flag` が立っていれば（vim / claude 等）
  レポートを tmux サーバーへ直接注入（`send-keys -H`。#167、下記節）。
  それ以外は tako 駆動（#159 以降はローカルミラー）

### マウスレポート転送（#167。2026-07-13 実装）

マウス要求 TUI（claude 等）へのホイールレポート転送で、SGR 断片
（`4;45;18M` / `<64;12;17M`）がテキストとして内側の入力欄へ混入する事故の根治。
実測（隔離 tmux + 実 claude）で確定した機序:

- 外側クライアント PTY へ書いた SGR シーケンスが**途中で 10ms 以上途切れる**と、
  tmux（escape-time 10ms）が ESC を単独キー確定し、残りを平文として内側へ
  転送する（`\x1b[<6` + 600ms + `4;45;18M` で入力欄への `4;45;18M` 混入を再現）
- 途切れの実態は、洪水（慣性スクロール = 数百〜数千イベント/秒）で PTY
  書き込みバッファが詰まったときの部分 write と、書き込み再開の停滞
  （UI / イベントループのストール。perf.log に 0.8 秒級の実績 #113/#115）

対策は二層:

1. **バックエンドペインは外側 PTY にレポートを書かない**:
   `scroll_mirror::send_wheel`（`tmux send-keys -H`、16 進バイトの直接注入）で
   サーバーへ渡す。ソケット越しの構造化データのため、分割・escape-time・
   tty_keys パースと無縁（断片化が構造的に起きない）。形式は
   `#{mouse_sgr_flag}`（`history_state`）で SGR / X10 を出し分け、UI 層
   （`pump_wheel`）が in-flight 1 本に直列化する（順序保証 + サブプロセス
   起動レートの自動調整）
2. **転送レート制限**（`terminal.rs`、全ペイン共通）: トークンバケット
   150 イベント/秒・バースト 8。直接ペインの PTY 転送と send-keys の起動
   レートを抑え、停滞時に飛行中のバイト量が escape-time 事故を起こす規模に
   ならないよう保つ。超過イベントは捨てる（ホイールは相対量のため無害）。
   150/秒は実 claude（tmux 越し・busy 中）で断片ゼロの実測値、バースト 8
   （約 104B）は macOS PTY 書き込みバッファ（1024B）に対する安全マージン

e2e: `tmux_backend::マウスレポート洪水でも断片がテキスト化しない`
（断片判定 + レート制限の存在）/
`scroll_mirror::ホイールレポートのtmux直接注入が内側に生で届く`（注入経路）。
断片判定の capture は `-J`（折り返し結合）必須 — 80 桁折り返しで intact な
レポートが行を跨ぎ、断片と誤判定する（実装中に踏んだ罠）

### クリックの転送（#1961。FR-2.5.15）

#167 の経路はホイールだけだった。マウス報告を要求する TUI（全画面の claude 等）へ左クリック /
ドラッグも渡す。**判断と符号化は `tako_core::mouse_forward` の 1 実装**で、GUI（`tako-app` の
`click_forward.rs`）と AI のクリック（`Request::PaneClick` = `tako click` / MCP `tako_send_input` の
`click`）が同じ `route` → `decide` → `click_report_bytes` を通る。

- **tako が取る条件**（`route`。優先順 = A/B → 設定 → cmd → Option / Shift → 窓の活性化 →
  フォーカス移動 → 遡り中）。フォーカスを移すクリックを渡さないのは、作業ペインを選ぶつもりの
  クリックで TUI のボタンを誤って押さないため。cmd + クリックは #763 の 1 実装でリンクへ
- **直接ペイン**: `TerminalSession::click_report`（端末モード）でその場で分かるので PTY へ書く。
  ドラッグの移動は #167 と同じトークンバケット（`MotionBudget`）、押す・離すは捨てない
- **器のペイン**: 外側の端末モードは器の `set -g mouse on` で常に要求ありに見える（#1252）ので
  使えない。押した時点で器のペイン側のフラグ（`#{mouse_any_flag}` / `sgr` / `utf8` / `button` /
  `all` / `pane_in_mode`）を **background で**問い合わせ、答えが来るまでの押す・移動・離すは
  `ClickForward::Resolving` に溜める（素早いダブルクリックも同じ列へ積む）。答えが「要求あり」なら
  溜めた列を渡し、「無し」なら tako の選択として再生する（押す → 移動 → 離すと同じ結果）。
  渡すのは `send-keys -H`（#167 と同じ = 断片化が構造的に起きない）を**ペインごとに 1 本へ直列化**
  （`pump_click`。送信中の移動は最新 1 つへ畳む）。copy mode 中は渡さない（注入が copy-mode のキーに
  なる）。問い合わせの答えはホイールの判定（`ScrollCtl::wants_mouse`）にも入れる
- **離すを取りこぼさない**: `on_mouse_up` はほかの状態より先に `end_click_forward` を通し、
  窓の外で離して MouseUp が届かない（ボタンなしの移動で戻ってくる）ときも TUI へ離すを渡す
- **UI スレッドで器を起こさない**（#1979 の型）: 器への問い合わせ・解決・注入は GUI では
  `background_executor`、AI のクリックは `prepare_offload` の `OffloadJob::PaneClick`
- 番犬: `crates/tako-control/tests/issue1961_click_forward_watchdog.rs`（上の配線順と background の
  縛り）。e2e: `tmux_backend::クリックのtmux直接注入は断片を混ぜず押す離すを欠かさない`
  （押す・ドラッグ・離すの洪水 150 回で欠け 0・断片 0）/ `マウスを要求しない器のペインへはクリックを渡さない`。
  実クリックは visual-test `click-forward` / `click-forward-claude`（`scripts/test-click-forward-1961.sh`）
- **Claude Code 側の前提**（2.1.294 で実測）: マウスは 1003（ボタンなしの移動も）+ SGR を要求する。
  押せる部品は描かれて（mount されて）から 300 ms 以内のクリックを迷いクリックとして捨てる
  （`mount_settle`。帯のように描き直されうる場所では、出た瞬間に押す自動化が空振りする = 人の手では起きない）。
  ボタンなしの移動（hover）は渡していない（左クリック / ドラッグだけ = #1961 の範囲）
- **UI 側**（`ScrollCtl`）: ホイールは pending に積んで 1 つの tmux 操作へ
  コアレッシング（洪水対策）。キー入力・IME 確定の前に `cancel` を同期実行して
  iTerm2 流「打ったら最下部へ戻って入力」。copy-mode 中はカーソル強調を抑止
  （`screen_opts`）。スクロールバーは tmux の position / history を表示し、
  スクロール中だけ表示 → フェードアウト
- **CLI / MCP**: dispatch の `Scroll` が同じ `tako-core::scroll` を呼ぶ
  （開発不変条件）。応答を UI が `sync_scroll_from_dispatch` で取り込み、
  AI のスクロールでもバーが出る

**2026-07-13（#159）に copy-mode 駆動 → ローカルミラー方式へ再転換**: スクロール開始時に
`capture-pane -e` で履歴をチャンク取得（`tako-core::scroll_mirror`）し、以降の描画は完全
ローカル（copy-mode 不使用）。詳細は `requirements.md` FR-2.5.13。`resolve_target` /
`mouse_any_flag` の出し分け・`=セッション名:` の罠は現方式でも同じ。

**ミラー経路の対象判定は `mirror_scroll_pane`（backend_sessions ∪ tmux_view_panes）**
（2026-07-13、#181）: `tako tmux open` の TmuxOpen ビューペイン（再アタッチ・`tako-view-*`
ラッパー）は外側 alacritty が alt screen（履歴なし）のため、`backend_sessions` だけで分岐すると
直接ペイン扱いに落ちてスクロール不能になる（#177 復旧直後の実機で全ペイン非機能に見えた根因）。
TmuxOpen ペインの実体は wrapper（無ければ元セッション）@ socket を `ScrollTarget::Nested` として
resolve なしで確定する（`MirrorSource::Fixed`）。実体解決は**ビュー先優先**: persist ON では
ビューペインの外側 PTY 自体が backend ラップされ `backend_sessions` にも載る（実測: ラッパーの
client_tty = backend セッションの pane_tty）ため、backend を先に見ると外側（history 0）へ
誤解決する。また persist 復元で戻ったビューペインは `tmux_view_panes` に載らないため、
`resolve_target` のネスト候補を `[None]` → `[None, backend socket]` に広げ、`--socket tako`
（README の #177 復旧手順）のビュー先を tty 突き合わせで検出する。カスタム `-L` 外部サーバーの
ビューだけは復元後に検出不能（既知制約。開き直せば回復）

### ⚠️ スパイクで踏んだ罠（再発防止）

- **tmux に明示コマンドを渡すと `default-shell -c <cmd>` で実行される**: この非対話 zsh
  ラッパーが tako のシェル統合 .zshenv を読んで ZDOTDIR を消費し、内側の対話シェルに
  統合が届かなくなる。**既定シェル起動ではコマンドを渡さず** tmux の default-shell
  （ログインシェル直接 spawn）に任せる
- **`"${var//$'\e'/$'\e\e'}"` はダブルクォート内で置換側の `$'…'` がリテラル**になる
  （zsh / bash 共通）。ESC の二重化は `local esc=$'\e'` を経由する
- **`display-message -p` はクライアント無しだと空を返す**。detached セッションの
  pane_tty 取得は `list-panes -F` を使う
- **conf（`-f`）はサーバー起動時にしか読まれず、サーバーは tako の再起動を生き残る**:
  バージョン更新で conf を変えても既存サーバーには永久に届かない。起動時・persist
  有効化時に `sync_conf`（`tmux source-file`）で再適用する（e2e:
  `sync_confは稼働中サーバーへ設定を再適用する`）。サーバー不在時の `source-file` は
  エラー終了するだけでサーバーを自動起動しない（検証済み）
- 検証は `tako-core::tmux_backend` の e2e テスト（detach → 再 attach の内容復元 /
  OSC 7 パススルー）+ セルフテスト 58〜62（隔離ソケット `TAKO_TMUX_SOCKET`）で機械化済み

### ⚠️ 実機リグレッション（2026-06-12 常用報告）と恒久対策

- **Dock 起動の .app は PATH が最小構成**（/usr/bin:/bin:…）で Homebrew の tmux が
  見えない → tmuxview が空 + バックエンドが沈黙劣化 + 明示コマンド split が PTY 失敗。
  対策: ① `tmux::tmux_bin()`（`TAKO_TMUX_BIN` → PATH → 既知の場所 → ログインシェル
  `command -v` の順で解決・キャッシュ）を全 tmux 呼び出しで使う。
  解決（`git_bin()` と共通の `tako_core::bin_resolve`）は全体で 5 秒の締め切りを持ち、
  rc が固まるログインシェルを打ち切ったら素の名前へ落として理由を persist.log へ残す（#2151）。
  PATH の名前で当たったときも絶対パスで持つ（#2519。素の名前だと起こすたびに PATH を空振りし、
  install の差し替えで GUI の実行ファイルが消えた後は空振りごとに AppleSystemPolicy の拒否が出る）。
  ② 明示コマンドは `terminal::login_shell_command`（`$SHELL -l -c "…"`）で包んで spawn する
  （ユーザーの PATH・環境で実行。直接 exec しない）
- **Dock 起動の .app はロケール環境変数もゼロ → tmux クライアントが C ロケールになり、
  tmux 3.6 はコマンド出力中の制御文字を `_` にサニタイズする**: `-F "…\t…"` の
  タブ区切り出力が `master-2_1781179563_0` になり、tako 内の**全 tmux パースが沈黙全滅**
  （tmuxview 空表示 + tako 駆動スクロール無反応の共通根本原因。kill 系だけ動くのは
  フォーマット出力を使わないため。シェルから叩くと UTF-8 ロケールで再現しない罠）。
  対策: `tmux::tmux_command()`（`LC_CTYPE=UTF-8` 注入 + `LC_ALL` 除去）を全 tmux
  子プロセスの唯一の入口にする。ペイン側 CJK 対策（LC_CTYPE 既定注入・P0）と同型。
  e2e: `ロケール無し環境でもタブ区切り出力が壊れない`（C ロケールで `_` 化する
  カナリア + 注入後の TAB 保持）
- **マウスレポートの保証**（tako の存在意義。Zed の同症状が自作の動機）:
  「内側アプリがマウスを要求したら必ず生の SGR イベントが届く」（ホイールは #167、左クリック /
  ドラッグは #1961 から。Option / Shift + ドラッグは tako の選択）「alt-screen 非マウス
  ペインへのホイールが矢印キーに化けない」を core e2e で常時検証する。
  バックエンド `mouse on` で claude（マウス非要求・通常画面）へのホイールは tmux
  copy-mode = チャットが遡れる
- **修飾付きキー（Shift+Enter 等）の CSI u 送出は全ペイン常時有効**
  （`CsiUMode::ModifiedOnly` が既定。Issue #28 で backend 限定 → 全ペインに変更）:
  修飾付き Enter はレガシー形式だと素の `\r` に潰れて区別不能な一方、Claude Code は
  kitty protocol を要求・クエリせずとも CSI u 入力を解釈する（2026-07-02 v2.1.198
  素の PTY で実測）。内側の kitty 要求は tmux から外側端末へ伝わらない（内側が要求
  しても外側 Term の DISAMBIGUATE は立たない）ため「要求を見てから送る」は不可能で、
  常時送出が正。tmux バックエンドペインは extended-keys always + csi-u 形式が内側へ
  届け、直接 spawn ペイン（tmux 無し環境 = Homebrew 配布の既定）はそのまま届く。
  旧実装は backend 限定だったため tmux 無し環境で Shift+Enter 改行が死んでいた。
  CSI u 非対応アプリ（素の zsh 等）では修飾付き Enter が「3;2u」風の文字列になるが、
  backend ペインは 2026-06-12 から同挙動で実害報告なし（受容済みトレードオフ）。
  ただし **Esc 単押しは CSI 27u にせず素の `\e` を送る**: tmux 3.6 は受信した
  CSI 27u を内側ペインの kitty 要求の有無に関係なく素通しする（extended-keys
  on / always どちらでも。実測）ため、CSI u 非対応アプリ（素の zsh、kitty を
  pop 中の claude 等）の入力欄に「27u」が文字として挿入される（2026-06-12
  実機バグ）。素の `\e` は escape-time で正しく解釈され内側へ素のまま届く。
  Esc を CSI 27u で送るのはアプリ自身の kitty 要求を外側 Term が直接見た場合
  （`CsiUMode::Full`）のみ。往復 + 「27u」非漏出は e2e 済み、Shift+Enter の
  GUI 実キー経路はセルフテスト 45b で回帰防止
  - **例外: CSI u を運べない器のペインでは修飾付き Enter を `ESC CR` へ落とす**（#729）。
    「全ペイン常時」の前提は器が CSI u を運ぶこと（tmux は `extended-keys`）で、psmux は
    CSI u も modifyOtherKeys（`ESC[27;2;13~`）も内側へ通さない。psmux が通す形のうち
    Claude Code が「送信せず改行」と読むのは `ESC CR`（meta-Enter）だけ（Issue #729 の実測表）。
    判定は**ペイン単位**: `TmuxHost::pane_extended_keys(pane)` = そのペインが器に包まれて
    いれば器の能力 `BackendCapabilities::extended_keys`（tmux = true / psmux = false）、
    包まれていなければ true（Windows の ConPTY の直接ペインは CSI u をそのまま運ぶので
    `cfg!(windows)` では分岐しない）。符号化は `tako_core::backend::modified_enter_bytes`
    の 1 実装で、GUI の打鍵（`keystroke_to_bytes`）と AI の送信（`tako_send_input` の keys の
    `S-Enter` / `C-Enter` / `M-Enter` = `key_name_bytes_in`）が同じ関数を通る。Shift / Ctrl /
    Alt の区別は畳まれる（区別を保って何も届かないより改行が届く方を採る）。Enter 以外の
    修飾キー（Shift+Tab 等）は対象外で CSI u のまま。器を知らない呼び手（ダイアログの応答）の
    `key_name_bytes` は修飾付き Enter を推測で出さない（None）。A/B は `TAKO_729_LEGACY=1`
    （常に CSI u）、検証プロセスだけの注入 `TAKO_729_INJECT=no-extended-keys` は器のペインを
    CSI u を運べない器として扱う（psmux の無い macOS の tmux の器で `1b 0d` の実経路を見る）
- **IME 候補・未確定文字列の位置は shaping で出す**: `pane_cursor_origin` を
  col × セル幅の線形換算にすると全角行で打ち進めるほど右へずれる（描画は実フォント幅）。
  `cell_at` の逆写像（`ScreenLine::cell_cols` + `shape_line`）で求める
- **GPUI（taffy）の flex 子は overflow: visible だと自動最小サイズ = min-content**
  （2026-06-13 実機「下部ステータスバーが消える」の根因）: ルート flex 列の中段
  （flex_1）に min-height 制約が無く、サイドバー / パネルの内在コンテンツ高
  （ファイルツリー行数・tmux 一覧の量）がウィンドウ高を超えると中段が縮めず、
  ステータスバーが画面外へ押し出される（コンテンツ量依存なので再現が不定に見える）。
  対策: 中段に `min_h(0)` + タブバー / ステータスバー / パネルヘッダに `flex_none()`。
  **スクロールしない固定バーを flex 列に置くときは必ずこのペアを付ける**。
  Zed 本体が `min_h_0` を多用しているのも同じ理由

### ⚠️ UI スレッド同期処理のパフォーマンス教訓（2026-06-13 実機報告）

- **syntect ハイライトを UI スレッドで同期実行してはいけない**: release でも 200ms+
  （debug で 3s）。`preview::load_fast` で平文を即表示（0.8ms）し、ハイライトは
  `spawn_highlight` で background executor へ（色は後から付く 2 段階 UX）
- **render() 内で stat syscall を呼んではいけない**: `sync_filetree_roots` が各ペインの
  cwd に `is_dir()` を毎フレーム発行していた。OSC 7 由来の cwd は信頼して stat を
  省略し、削除された cwd は 2 秒ごとの `refresh` で回収する
- **定期ポーリング（2 秒タイマー）のファイル I/O は background へ**: `FileTree::refresh`
  の `read_dir_sorted` を main thread で回すと ~9ms/回。`refresh_targets` → background
  `scan_dirs` → main thread `apply_refresh` の 3 段階に分離
- **原則**: UI スレッド上で 1ms 以上かかるファイル I/O や CPU 計算を同期実行しない。
  やむを得ない場合は計測値をコメントに残し、非同期化の TODO を添える
- **dispatch でサブプロセスを同期起動してはいけない**（2026-07-13、#181 / #168）:
  `OrchestratorWorkerStatus` が `claude agents --json`（Node.js 起動 = 実測 500〜1100ms）を
  UI スレッドの dispatch 内で呼び、master のポーリング（1〜3 秒間隔）ごとに UI 全体が固まって
  「スクロールがカクつく」実機症状になった（perf.log に 2 時間で 2000 件超の dispatch 遅延）。
  対処 = IPC ループで UI 依存部分の収集だけを UI スレッドで行い、外部プロセスを叩く
  実行部を background executor へ（`dispatch::prepare_offload` / `OffloadJob`。GitLog /
  GitDiff も同機構）。同型の外部プロセス依存 dispatch を追加するときは OffloadJob へ
  ケースを足す（詳細は「メインスレッド非ブロック化とストール診断」節）

## コンセプト②の実現

技術選定（2026-06-12 ユーザー確認済み。候補比較は選定時のセッションログ）:

- **ファイルツリー**: OSC 7 で得た cwd をルートに表示。ツリー全体の更新は当面ポーリング。
  表示中プレビューの即時更新に限り `notify` の OS ネイティブイベントを使う（#233）
- **コードプレビュー**: シンタックスハイライトは **syntect**（bat / delta / gitui 採用の
  定番。言語セット同梱・導入容易、プレビュー中心 + 軽い編集の要件に十分）。
  ただし**ハイライタは小さな trait（`Highlighter`）で抽象化**し、編集機能が本格化したら
  tree-sitter（Zed と同じ構文木ベース・インクリメンタル）へ差し替え可能な構造にする。
  純 Rust 構成（`regex-fancy` 系 feature）にして oniguruma の C 依存は避ける（Windows CI）
- **Markdown**: **pulldown-cmark**（rustdoc / mdBook 採用のデファクト。イベントストリーム型で
  GPUI の独自描画に写しやすい）でパースし GPUI で描画
- **PDF**: 優先度 C。pdfium バインディング等、Phase 5 で要否ごと再判断
- **軽い編集**: `tako-core::TextBuffer` の UTF-8 `String` + 最小限の編集操作。プレビューの
  編集可能上限は 10 MB / 10 万行（#1660 で 1 MB / 5,000 行から引き上げ）。`String` のままでも
  行頭索引（差分で追従）で行・桁の換算を O(log n) にし、1 打鍵の O(n) は memmove と差分の
  突き合わせだけ（10 MB で約 2ms）なので、新規依存 ropey は追加しない（「大きいファイルの
  編集」節）。LSP は #1007 で方針転換（「LSP クライアントの基盤」節）
- **git graph**: **git CLI 子プロセス**（VS Code / lazygit と同方式。新規依存ゼロで
  tmux 取得層と同パターン、開発者環境に git は必ずある）で `git log --format` 等を
  パースして取得し GPUI で描画。gitoxide（API 発展途上）/ git2-rs（C 依存）は不採用。
  **2026-06-14 実装完了**: `tako-core::git` モジュール（`git_bin()` 解決 + log/branch/status/diff
  パーサ。ユニットテスト 5 本）。右パネルの git ビュー = ブランチ + 変更ファイル + コミット
  グラフ + diff 表示のアコーディオン。cwd 連動 2 秒ポーリング。dispatch `GitLog`/`GitDiff` +
  CLI `tako git log/diff` + MCP `tako_git_log`/`tako_git_diff`（計 25 ツール）

実装（2026-06-13。FR-3.1 改 / FR-3.2 / FR-3.3 完成）:

- **プレビューはペイン種別**: `tako-app::previews: HashMap<PaneId, PreviewState>`。
  載っているペインは render_pane が早期分岐してファイル内容を描く（PTY なし・
  attach_session を呼ばない）。読み込み・ハイライト・Markdown ブロック化は GPUI 非依存の
  `tako-app/src/preview.rs`（`Highlighter` trait + SyntectHighlighter。差し替え点）
- **操作は dispatch `OpenFile`** に一元化: UI クリック / `tako open` / MCP `tako_open_file`
  が同一経路。表示先解決（自身がプレビュー > 同タブ既存を再利用 > 分割新設）も dispatch 側。
  ControlHost に `preview_state` / `set_preview` / `preview_pane_of_tab` フックを追加
- **ファイルツリーは「タブ = ワークスペース」**: `sync_filetree_roots()` がアクティブタブ内
  全ペインの cwd を集めて `FileTree::set_roots()`（マルチルート。重複除去・既存ルートの
  展開状態維持）へ渡す。プレビューペイン（cwd なし）は自然にスキップされる
- **永続化**: layout.json の `PaneLayout.preview {path, mode}`（serde default で後方互換）。
  復元時は spawn せず `preview::load` で開き直す

実装（2026-07-12。FR-3.5 完成、#126）:

- **ドメインモデル**: `tako-core::text_edit::TextBuffer` に編集操作と保存競合検知を集約。
  UTF-8 バイト境界を不変条件とし、日本語の BS / Delete も 1 Unicode scalar 単位で扱う
- **UI**: `TakoApp::preview_edits` がペイン別バッファを保持し、`preview_render.rs` は描画した
  `StyledText` 自身の `TextLayout` をカーソル・選択へ再利用する（#145 で固定セル幅換算から変更）。
  逆写像は GPUI の raw glyph index と次の UTF-8 境界の実キャレット座標を比較して最近傍を選ぶ。
  ファイル / mode 差し替え時は旧座標キャッシュを即時無効化するため、Markdown の文字サイズ・
  日本語・タブ・スクロール・差し替え後も描画と逆写像が一致する。
  編集時は入力ごとの syntect 全再解析を避けて平文を即描画し、タイトルバーに編集切替・
  dirty・保存結果を表示。IME は既存
  `EntityInputHandler` を編集バッファへ振り分け、PDF / Markdown 読み取り選択は従来経路のまま
- **制御プレーン**: `ControlHost` の編集フックへ dispatch 3 操作を 1:1 で写し、CLI / MCP
  が同じ core バッファを操作する。未保存変更があるプレビューペインのファイル差し替えは拒否
- **PDF 選択（#145）**: PDFKit を明示リンクしてページ文字列・行矩形・文字矩形を抽出し、
  CoreGraphics のページ座標から表示画像座標へ変換する。PDFKit 未ロード時にテキストレイヤが
  無言で空になる回帰を、実文字矩形まで必須アサーションする macOS テストで防ぐ
- **PDF 選択の描画（#152）**: 画像と重ねる絶対配置 canvas は `.top_0().left_0()` を必須とする。
  省略すると GPUI の static position が直前の画像下端になり、誤った矩形同士の往復テストだけが
  通って実マウス座標と描画は外れる。文字矩形収集と選択描画を分離し、選択はペイン最終子の専用
  `paint_layer` で PDF の polychrome sprite より前面へ合成する。`visual-test` feature の Metal
  RGBA 読み戻しで PDF 選択と C++ / Python の読み取り・編集を対象矩形の実ピクセル差分まで検証する
- **PDF 選択の行間（#231）**: PDF の文字ヒットテストは行矩形内だけを有効とし、行間・
  ページ余白を文書末尾へクランプしない。選択開始時は操作を開始せず、ドラッグ中は直前の
  head を維持することで、行間から全テキスト選択へ化けることを防ぐ
- **PDF ラスタライズ品質（#231 / #234）**: 固定 2x ではなく、表示幅（64 logical px 単位）×
  `Window::scale_factor()`（1% 単位）× zoom（1% 単位）を `PdfRasterKey` とする。キー変更時は
  120ms debounce 後に background で全ページを再ラスタライズし、完了までは旧画像を表示する。
  `PreviewImageCache` も path だけでなく同じキーを比較し、古い PNG の `Arc<Image>` を誤再利用
  しない。実ピクセル幅はメモリ上限として 4096px にクランプする
- **PDF・画像ズーム（#234）**: 倍率・パン・PDF ページは GPUI 非依存の
  `tako-core::PreviewViewState` が検証・更新し、UI / dispatch / CLI / MCP は同じ操作へ載せる。
  UI はペインの `ScrollHandle` を再利用して 2 軸スクロールし、ピンチ中心または表示中心が
  拡大前後で動かないようパン量を補正する。PDF テキストレイヤは独自の倍率計算を持たず、
  スクロール適用後のページ画像 `Bounds` へ PDFKit の文字矩形を写像するため、ズーム・パン後も
  ヒットテストとハイライトが画像へ一致する。描画フレームでは既存 `Arc<Image>` の拡縮と
  座標変換だけを行い、再ラスタライズは上記 background 経路に限定する
- **プレビューライブリロード（#233）**: `notify` の OS ネイティブバックエンドで
  表示中ファイルの親ディレクトリだけを非再帰監視する。callback は channel 送信のみ、
  UI 側は 300ms デバウンスと対象スナップショット作成のみ、読み込み・syntect・
  pulldown-cmark・画像バイト・PDF ラスタライズは background executor で完了させる。
  世代照合に成功した結果だけを差し替え、`PreviewImageCache` をその時点で無効化する。
  **世代は変更通知が UI スレッドへ届いて初めて進む**ので、自分の保存の通知が届く前に着地した古い読みは
  世代では落とせない。編集中のペインは読み始める前に基準の印を `tako_core::DiskRead` へ控え、着地で
  `is_stale` なら捨てて読み直す（#3187。保存・着地・印の更新はすべて UI スレッドなので前後が決まる。
  基準を書き換える口は `TextBuffer::set_baseline` の 1 つ）。編集中に要るのは突き合わせる中身だけなので
  syntect は回さない。
  重量読み込みは `(pane, path)` 単位の single-flight とし、実行中の変更は最新世代 1 件だけを
  完了後に再実行する。入力イベント数に比例して全ページラスタライズを並行させない（#258）。
  `preview_views` / `preview_scroll_handles` / mode は触らず #234 の状態を保持する。監視同期は
  open / close / 設定切替のみから呼び、render 毎フレームの処理は増やさない。
- **プレビュー目次（#232）**: GPUI / PDFKit 非依存の `tako-core::PreviewOutline` に表示ラベル・
  階層・Markdown ブロック番号または PDF ページ番号を保持する。Markdown は block パース直後、
  PDF は PDFKit `PDFDocument.outlineRoot` の background 走査で初回ロード結果へ同梱し、#233 の
  ライブリロードも同じ完成状態を世代単位で差し替える。render は `Arc<PreviewOutline>` の参照と
  パネル開閉中の行生成だけで、再パースや PDFKit 呼び出しをしない。ヘッダの目次と `n / total`
  ページ一覧は既存 `ScrollHandle::scroll_to_top_of_item` を使い、dispatch `PreviewOutline` + CLI
  `tako preview-outline` + MCP `tako_preview_outline`（一覧 / 項目ジャンプ）、既存 `PreviewView` +
  `tako preview --page` + `tako_preview_view`（ページ指定）を 1:1 で共有する。
- **syntect の行入力（#152）**: `SyntaxSet::load_defaults_newlines()` へ `str::lines()` の
  改行除去済み文字列を渡さない。`LinesWithEndings` で状態遷移に必要な改行を維持し、UI の行要素へ
  変換するときだけ末尾改行を除く。パス解決は読み取り / 編集で単一の `syntax_for_path` を使う

## Web ビューペイン（FR-3.8）→ ✅ wry ネイティブ統合で実装（2026-07-13、#155）

**GPUI には webview 要素が無い**ため、第一候補だった「ネイティブ webview の重ね合わせ」を
**wry 0.57**（Tauri の webview ライブラリ。Apache-2.0 OR MIT。macOS = WKWebView /
Windows = WebView2）で実装した。CDP ミラー方式 PoC（ヘッドレス Chrome +
スクショポーリング）は座標ずれ・入力中継の品質限界・Chrome 依存のため置き換え。

- **接続**: `gpui::Window` は `raw_window_handle::HasWindowHandle`（macOS では
  AppKitWindowHandle = GPUI の NSView）を実装しており、
  `wry::WebViewBuilder::build_as_child()` にそのまま渡せる。初回 render で
  `WindowHandleBox` に採取し、dispatch（IPC / MCP）からの生成でも使う
  （gpui-component の GPUI × wry 統合と同構成）
- **親は採った窓が閉じたら採り直す（#1837）**: 親（GPUI の描画ビュー）は窓ごとに別物なので、
  最初の窓を閉じる（#339）・macOS で最後の窓を閉じて Dock から開き直す（#381）と、初回に
  採った親は閉じた窓のものになる。macOS の wry は親や WKWebView の NSWindow を
  `window().unwrap()` で引く（wry-0.57.1 の生成 = wkwebview/mod.rs:434・位置合わせ = :1104・focus = :1130）ので、
  閉じた窓が解放されていれば **panic でプロセスごと落ちる**（セルフテスト項目 79 → 155 の実測）。
  解放されていなければ閉じた窓の中に見えない Web ビューを作る（`tako window close` の直後の実測）。
  そこで ① render の冒頭（`refresh_webview_parent`）で「採った窓がビューポート対応表に残り、
  描画ビューが窓に載っている」かを見て、偽ならいま描いている窓から採り直し、閉じた窓の
  描画ビューの子のままの Web ビューを新しい描画ビューへ `addSubview:` で付け替える
  （wry の `reparent` は `contentView` へ足すので使わない = キー入力の宛先の戻し先は
  WKWebView の superview = 描画ビューでなければならない。#326 / #1481）②採り直せない
  あいだ（窓が 1 枚も無い等）の生成は wry へ渡す前に理由つきで断る（CLI / MCP の応答と
  persist.log に同じ 1 文。#334 と同じく wry の unwrap に届かせない）③位置合わせと focus は
  WKWebView が窓に載っていなければ呼ばない。描画ビューは `WindowHandleBox` が retain するので
  解放済みのポインタにはならない。`tako web list` の `attached` = いま開いている窓の子か。
  A/B は `TAKO_1837_LEGACY=web`（採り直さない = ②だけが効く）、実経路は
  `bash scripts/test-webview-parent-1837.sh [legacy]`。Windows は親の HWND が壊れると子の
  WebView2 の窓も壊れるので付け替えない（生成前の検査は `IsWindow`）
- **bounds 追従**: render_webview_pane が pane_text_areas と同じ絶対論理座標を
  `set_bounds`（Logical）へ渡す。差分呼び出しで AppKit 往復を抑制
- **入力**: OS がネイティブ webview へ直接配送（クリック・スクロール・キー・IME）。
  tako 側の中継は不要
- **タブ維持（dock）**: ページ = `WebViewEntry` を PaneId から独立管理。ペインを
  閉じても wry インスタンスが生き、SPA 状態・ログイン・スクロール位置が維持される。
  ステータスバー 🌐 ボタン → dock パネル（flex 列内 = webview と重ならない）から
  ワンクリック復帰。永続化は layout.json（PaneLayout.webview + LayoutFile.webview_dock）
- **フレーム同期**: ルートの render 末尾（`sync_webview_frames`）が、**そのフレームの
  レイアウト**（全ウィンドウ共有の `pane_text_areas` = 今どこかの表示タブに載っている
  ペインだけが残る。#339）から「どの webview をどこに置くか」を直接決める。
  隠す際は `focus_parent()` でキー入力を GPUI へ返す。判断材料は dock 退避
  （pane = None）・非表示タブ・エラーオーバーレイ・アドレスバー編集・`hide_all`
  （D&D / パレット / close 確認）。**どのウィンドウの render から呼ばれても同じ答え**に
  なる材料だけを使うので、複数ウィンドウでも可視性の奪い合いが起きない
- **AI 操作**: dispatch `Request::Web`（action 式 9 操作）+ CLI `tako web` + MCP
  `tako_web`。JS 評価は 2 段階 API（eval → token → eval_result）— dispatch は
  UI スレッドで走り、wry のコールバックも UI スレッド配送のため同期待ちは
  デッドロックする（`webview.rs` の設計コメント参照）

### キー入力の宛先は「操作」で戻す（#1481 / #326）

Web ビューはネイティブ子ビューなので、**ページをクリックすると AppKit のキー入力の宛先
（NSWindow の first responder）が WKWebView へ移る**。tako 側のフォーカス操作は
`PaneTree` のフォーカスしか動かさないため、放っておくと**ターミナルへ戻っても打鍵が
ページに吸われ続ける**（#1481 のユーザー報告「ウェブビュー見た後，ターミナルに対する
プロンプトの入力ができなくなってる」）。

- **読む・戻すは `webview.rs` の 1 実装**（`webview_holding_focus` / `restore_from_window`。
  公開口は `webview_holds_key_focus` / `key_focus_owner` / `return_key_focus_to_app`）。
  #326 の NSEvent monitor も同じ関数を通る。`main.rs` から AppKit を直に触らない
- **戻す先は `contentView` ではなく「宛先を持っている WKWebView の `superview`」**
  = wry へ渡した親ビュー = gpui の描画ビュー。gpui は描画ビューを contentView の
  **サブビュー**として足してそこへ `makeFirstResponder:` する（`gpui_macos/src/window.rs`）
  ので、contentView（実測では `AccessKitSubclassOfNSView`）は `keyDown:` を持たない別物。
  `makeFirstResponder:contentView` は成功する（true）が打鍵は tako へ来ない。#326 で
  ⌘K が効いていたのは `performKeyEquivalent:`（first responder に関係なくビュー木を降りる）
  経路のため
- **呼ぶのは操作の経路**: `clear_text_input_focus`（= 入力対象が変わる全経路。#503 と
  同じ集合なのでクリック・⌘数字・`tako focus`・タブ切替・パネル操作が 1 か所で効く）と
  **Web ビューの破棄の直前**（宛先のまま WKWebView を壊すと宛先が宙に浮く）。
  隠すときは従来どおり `sync_frame(None)` の `focus_parent()`
- **2 枚開いているときは寄せ直す**: フォーカスペインが可視の webview なら打鍵は奪わないが、
  **別の** webview が宛先を持っていたらフォーカス側のページへ `focus()` で寄せる
  （宛先が GPUI のときはこの経路に来ないので、「ペインを選んだだけでページへ打鍵を渡す」
  ことにはならない）
- **毎フレームの level 判定にはできない**: 「宛先が webview で、フォーカスペインはそれ以外」
  という状態は「たったいまページをクリックした」と「ターミナルへ戻ったのに宛先が残って
  いる」の**両方で同一**。実体だけからは区別できないので、level で戻すと**ページに文字が
  打てなくなる**（FR-3.8 を壊す）。どちらが後に起きたかを知っているのは操作の経路だけ
- 回帰検査はセルフテスト項目 71 の #1481 群（宛先の素性 = `クラス名@アドレス` を読む。
  打鍵そのものでは見られない = 他項目の `dispatch_keystroke` は GPUI へ直に流れて AppKit の
  責任連鎖を通らない）と番犬 `issue1481_webview_key_focus_watchdog`。
  A/B は `TAKO_1481_LEGACY=1`。
  **ページ側の `document.hasFocus()` は判定に使えない**: ページの focus は
  「ウィンドウが key であること」も要求するので、検証用ウィンドウが前面でない環境（#332）では
  常に false になり、同じソースでも結果が変わる（#796）。宛先が**どのオブジェクトか**は
  first responder のアドレスで言い分ける

### 要素の全画面表示は切る（#2445）

wry 0.56 から macOS の WKWebView は要素の全画面表示（Fullscreen API。動画の全画面ボタン等）が
**常に入る**（wry#1779 / #1780。0.55 は `fullscreen` feature のときだけで、tako は入れていなかった）。
全画面のあいだ WebKit は WKWebView を gpui の描画ビューから外して全画面の窓へ移し、元の場所へ
代わりのビュー（スナップショット）を置く。戻すときは代わりのビューの位置へ戻し、tako の窓の宛先を
WKWebView にする（WebKit の `WKFullScreenWindowController.mm`）。上の 2 節の前提「WKWebView の
superview は gpui の描画ビュー」がそのあいだ崩れ、同じソースから次が読める:

- 位置合わせ（`set_bounds`）が全画面の窓の中の WKWebView を動かし、戻った後は代わりのビューの
  古い位置に残る（`bounds_now` と実体がずれる）
- 閉じると wry の Drop が全画面の窓から外し、WebKit の戻す処理が tako の知らない WKWebView を
  tako の窓へ戻しうる
- 全画面のあいだ tako の窓の宛先が NSWindow 自身になり、ターミナルへ打鍵が届かない
  （`webview_holding_focus` は NSView でない宛先を戻さない）

そこで**生成の直後に 0.55 と同じく切る**（`webview.rs` の `element_fullscreen_enabled` /
`apply_element_fullscreen`。`build_view` の 1 か所 = 同期の生成も生成タスクも通る）。設定は WKWebView の
`configuration.preferences`（複製の設定もページと同じ WebPreferences を指すので生成後に書いて効く）、
macOS 12.3 以降は公開 API の `elementFullscreenEnabled`、それより前は wry と同じ KVC 鍵 `fullScreenEnabled`。
全画面を使えるようにするには上の 3 点の手当てと実機での出入りの確かめが要る（別 Issue）。
A/B は `TAKO_2445_FULLSCREEN=1`（wry の既定 = 入れる）。検査はセルフテスト項目 71 の
`TAKO_SELF_TEST_2445`（ページの `document.fullscreenEnabled`）と番犬
`issue2445_作ったwebviewは要素の全画面表示を切る`、実経路は `bash scripts/test-webview-fullscreen-2445.sh [off|on]`。
同じ番で 0.57.1 の「不可視・focus なしの生成ではアプリを前面へ出さない」（wry#1866。0.55 は生成のたびに
`NSApplication::activate` を呼んだ）を `issue2445_背景で作ってもアプリを前面に出さない` が registry の実ソースで固定する

### フレーム同期を「印」でやってはいけない（#838）

2026-08-18 まで、可視性は**印（mark）方式**だった: ペイン本体の render が
「自分は今フレーム描かれた」と印を付け、ルートの掃き出しが印の無い webview を隠す。
これは #786（ペイン本体を `AnyView::cached` の子ビュー化）で壊れた。

- 子（`PaneBody`）の render は**キャッシュが当たったフレームでは走らない**ので印が付かない
  → 掃き出しが webview を隠す → 次に `TakoApp` が notify されると子が描き直されて再表示。
  この往復が「激しくちらつく」の正体（#816 で PTY 出力が**そのペインだけ**を notify する
  ようになったため、`TakoApp` を notify しないフレームが日常的に発生するようになった）
- さらに子の render はルートの掃き出しの**後**に走る（render → layout → 子の render の順）。
  つまり印方式では最後に書くのが常に子で、`hide_all`（D&D・パレット・close 確認との
  重なり回避）が子に上書きされて効いていなかった

実測（隔離セルフテスト項目 71 / `TAKO_838_NO_ROOT_WEBVIEW_SYNC=1`）: notify 無しのフレームを
12 枚重ねると `visible=true → false`（切替回数 3 → 4）。実 GUI では毎秒 10 回以上の
可視 ⇔ 不可視の往復として観測された。

**規約**: ネイティブ子ビューの位置・可視性は、**ルートが持っている状態から毎フレーム
決め切る**こと。キャッシュされうる子の render を「起きたことの記録」として使わない。
回帰検査はセルフテスト項目 71 の `visible_flips`（可視 ⇔ 不可視の累計切替回数。
`tako web list` にも出る）で、notify 無しフレームを重ねても増えないことを見る。

**既知の制約（z オーダー）**: ネイティブビューは GPUI の GPU 合成レイヤの**上**に乗る。
GPUI のオーバーレイ（ピン留め窓 FR-2.16.15・ホバープレビュー・コンテキストメニュー・
注釈オーバーレイ FR-2.6）は webview ペインの上では隠れる。ドロワー・ステータスバー・
サイドバー・dock パネルは flex レイアウト内のため重ならない。D&D 中は全 webview を
隠してドロップターゲットを見せる。将来 FR-2.6 を webview 上でも使う場合は
オフスクリーン合成（CEF/Servo 級の重量）か webview 内 JS オーバーレイが要る。
スクリーンショット系機能（terminal_screen_lines 等）には webview の中身は映らない

### Web ビューへ渡す URL の検査（#334 / #2937）

wry 0.57.1 の macOS 実装は `navigate_to_url`（生成時の `with_url` も読み込みの `load_url` も通る）で
`NSURL::URLWithString(…).unwrap()` を呼ぶので、NSURL が解釈できない文字列を渡すと **GUI ごと abort** する
（`wkwebview/mod.rs:917`）。#334 で空白・制御文字を入口で断ったが、`tako web open 'javascript:alert(2936)'` は
正規化が表に無い scheme に `https://` を前に付けて `https://javascript:alert(2936)`（ポートが数字でない形）に
してしまい、検査を抜けて落ちた（#2937）。

- **1 実装**: 正規化と検査は `tako_control::web_url`（`normalize` / `check`）。GUI の `webview::normalize_url` /
  `validate_url` はそこへ委ねるだけ。scheme の文法は `tako_core::url_guard::split_scheme`（#1376 と同じ読み方）
- **検査の 3 段**: ①形（空・空白・制御文字 = #334）②scheme の表（開くのは http / https / file / data / about =
  修正前の正規化が通していた 5 つ。`javascript:` / `vbscript:` は「ページの外から任意のスクリプトを走らせる形」
  として名指しで断り、次の一手は `tako web eval`。それ以外の scheme は「開けない」と断る）③解釈の確かめ（境界 B38。
  macOS は wry と同じ NSURL を先に呼ぶ）。断りは `HostRefusal::UrlScriptScheme` / `UrlSchemeUnsupported` /
  `UrlUnparsable`（日英。#2365）
- **正規化**: scheme の付いた入力はそのまま返す（開けない scheme は検査が断る）。`host:port`（`localhost:3000`・
  `example.com:8080/x`）と `user:pass@host` は scheme と読まず、修正前と同じく `http://`（localhost /
  127.0.0.1 / 0.0.0.0）か `https://` を前に付ける。scheme の大文字小文字は区別しない（`HTTPS://…` は修正前は
  `https://HTTPS://…` になっていた）
- **wry へ渡すのは 2 か所だけ**（`WebViewEntry::build_view` の `with_url` と `navigate` の `load_url`）で、
  どちらも渡す直前に `validate_url` を通る。入口はどれもこの 2 か所に集まる:

| 入口 | 経路 | 断りの出先 |
|---|---|---|
| CLI `tako web open` / MCP `tako_web` open | dispatch → `web_open` → `create_webview` → `queued` / `build_view` | CLI / MCP の応答（分割したペインは閉じ戻る） |
| CLI `tako web nav` / MCP navigate | dispatch → `web_navigate` → `navigate`（wry の無いエントリは `navigate_pending`） | CLI / MCP の応答 |
| ポート提案のチップ | `accept_port_suggestion` → CLI と同じ dispatch | （`http://localhost:<port>` なので断らない） |
| dock の URL 欄（Enter・「開く」） | `open_webview_from_dock` → `accept_typed_web_url` → `create_webview` | URL 欄の下（欄の文字列が断ったときのままの間） |
| アドレスバー（Enter） | `handle_webview_address_bar_key` → `accept_typed_web_url` → `navigate` | バーを開いたまま本文に（Esc で閉じると消える） |
| ページの target=_blank / window.open | `process_pending_new_windows` → `validate_url` → dock と同じ生成 | 出さない（ページ発の要求。修正前と同じく黙って捨てる） |
| エラー画面の「再読み込み」・⟳ | `retry` / `navigate("reload")` → `navigate` | 出さない（修正前と同じ） |
| 起動時の復元（自動・保留の「開く」） | `create_webview` / `held` → `navigate_pending` → 生成タスクの `build_view` | stderr / persist.log |

- A/B は `TAKO_2937_LEGACY=1`（修正前の正規化 + 形の検査だけ）。**検証プロセス（隔離 GUI・セルフテスト・テスト）
  でだけ効く**（本番の GUI を abort する形へは戻さない）。実経路は `bash scripts/test-webview-url-2937.sh`
  （CLI の新旧の腕 + visual-test `webview-url-2937`）、番犬は `issue2937_webview_url_guard_watchdog`
  （wry へ渡す直前の検査・GUI の口の委ね・検査の 3 段・入口表）
- Windows（WebView2）は解釈できない URL を Err で返す（落ちない）ので B38 は確かめないが、①②は同じく効く。
  WebView2 での見え方は実機の確認待ち（`.agent/manual-checks.md` の #2937）

### Windows の生成は App の借用の外で 1 本ずつ（#724）

Windows では Web ビューを開くと tako がプロセスごと落ちていた。原因は 2 つ。

- **W1（主因）**: wry の WebView2 は環境・コントローラ・初期化スクリプトの作成完了を
  `webview2_com::wait_with_pump`（`GetMessageA` + `DispatchMessageA` の入れ子のループ）で待つ
  （wry-0.57.1 `src/webview2/mod.rs:377 / :435 / :1414`。0.55 から変わらない）。tako は App を借用したまま
  （dispatch・クリックハンドラ・render の復元）同期で生成していたので、ポンプが gpui の
  前景タスク（gpui_windows `platform.rs:905` の `run_foreground_task`）を走らせると
  `AsyncApp::update_entity` の `borrow_mut()`（gpui `app/async_context.rs:65`）が二重借用で
  panic し、窓プロシージャを跨いで abort した（実機の panic.log で `CallWindowProcW` が 2 段）。
  macOS の WKWebView の生成はポンプを回さないので起きない
- **W2**: ipc ハンドラが付いていると、wry 0.55 は COM のコールバックの中で送り主の文書の URI を
  `Request::builder().uri(url).body(js).unwrap()`（wry-0.55.1 の同 :910）に通し、data: / about:blank や
  URI が未確定のときに `InvalidUri(Empty)` で abort した（0.56.1 で上流が `match` に変えた = wry#1772）

手当て（判断は `webview.rs` の `async_build_enabled` / `ipc_hook_enabled` の 1 か所）:

- **W1**: Windows では `create_webview` が**生成待ちのエントリを積むだけ**にし、起動時に 1 本だけ
  立てる生成タスク（`spawn_webview_builder`）が ①借用の内側で仕事を取り出す
  （`take_webview_build_job`）②**借用の外**で `BuildJob::build`（= wry）③借用の内側で取り付ける
  （`attach_built_webview`）を繰り返す。3 つの入口（dispatch の web open・dock / target=_blank・
  起動時の復元）はどれも `create_webview` を通るので同じ経路に乗る。生成タスクは 1 本で、
  自分の poll の最中に再入しないので**生成中は 1 本だけ**（②の最中に描画や IPC が新しい
  Web ビューを頼んでも積まれるだけ）。dispatch は Context を持たないので、起こすのはチャネル
  （`webview_build_wake`）。起こし損ねは 2 秒ごとのポーリングが拾う
- **エントリは wry の Web ビューより先に置く**: `WebViewEntry` の wry の実体は `Option` で、段階
  （`WebViewPhase` = ready / queued / creating / held / failed）を持つ。ペインの描画（「準備しています」）・
  `web list` / `read` / `open` の `state`・layout.json の保存（URL を失わない）・dock・閉じる経路は
  既存のまま扱える。実体の無いあいだの eval / focus は理由つきで断り、navigate は
  生成し直しの依頼（保留・失敗）か、生成する URL の差し替え（生成待ち）になる。
  生成中にペインやタブを閉じると、Web ビューは従来どおり dock へ外れ、作り終えたら dock に入る。
  `web close` / × で消したものは作り終えた時点で捨てる。親が閉じていたら（#1837）生成に入らず失敗にする
- **W2**: Windows では ipc ハンドラと送り手の初期化スクリプト（`STATE_HOOK_JS`）を付けない。
  wry 0.57 は付けなければ登録そのものをせず、付けても不正な URI のメッセージは捨てるだけになった
  （番犬が registry の実ソースで確かめる）。それでも付けないままなのは、付けた形を Windows の実機で
  まだ通していないため（#2445。戻すのは実機で確かめてから）。JS の側で http(s) のときだけ送る形は、
  `http::Uri` が受け付ける文字列を tako が当てる形になり根拠が弱いので採らない。タイトル・URL は 2 秒ごとの `poll_state`（eval。もともと正本）が拾う
- **W4**: 生成を始める前に `<data_dir>/webview-guard.json`（`tako_control::webview_guard`）へ
  （ペイン, URL）を書き、生成と最初の読み込みが済んだら（または 15 秒で）消す。abort は
  layout.json を消さないので、印が無いと落ちる直前の Web ビューが起動のたびに同じ賭けになる。
  次の起動は印に当たる Web ビューを**保留**（ペインか dock に URL を残し、「開く」で生成し直す。
  CLI / MCP は `web navigate`）にする。突き合わせはペインが先・次に URL。保留は開くか閉じるまで続く。
  macOS（同期の生成）は印を書かず読まない

A/B は `TAKO_724_LEGACY=1`（Windows を修正前の同期の生成・ipc ありへ戻す）と
`TAKO_724_ASYNC=1`（macOS で Windows と同じ生成タスクの経路を通す = 経路の検証用）。
生成に時間が掛かる形（Windows の最初の生成 = msedgewebview2 の起動待ちのあいだも前景タスクが走る）は
`TAKO_724_INJECT_BUILD_DELAY_MS=<ms>` で作る（仕事を取り出してから wry を呼ぶまで、ほかのタスクを止めずに待つ）。
実経路は `bash scripts/test-webview-build-724.sh [sync|async]`（macOS の隔離 GUI。async は生成中のもう 1 本・
生成中の eval・生成中に閉じる・kill -9 → 再起動での保留 → 開き直しまで見る）。セルフテスト項目 71 / 155 は
open の後に ready を待つ（同期の生成では最初の 1 回で当たる）。
番犬は `webview.rs` の `issue724_webviewの生成をappの借用の外で行う`（main.rs の同期の生成が
`async_build_enabled` の早期 return の後にしか無い・`job.build()` がどの `.update(` の内側にも無い。
違反は file:line で名指し）と `issue724_windowsではipcハンドラを付けない`。
wry の版を変えたら W1 / W2 の根拠を読み直す（番犬が Cargo.lock の版で止める。#2445 で 0.55 → 0.57）

### WebView2 のユーザーデータの置き場と生成の失敗の案内（#2431）

判断と文言の正本は `tako_core::platform::webview2`（GPUI 非依存。macOS でも検査できる純関数）。

- **置き場**: wry は `WebContext` を渡さないと WebView2 の既定 = 実行ファイルの隣
  （`%LOCALAPPDATA%\Programs\tako\tako-app.exe.WebView2`）を使っていた。アンインストールしても残り、
  アプリ内更新（#2434）が実行ファイルを入れ替える場所と同居する。Windows の `build_view` は
  `web_context()` → `data_dir_choice()` で置き場を決めて `WebViewBuilder::new_with_web_context` で作る
  （macOS は渡さない = 挙動を変えない）。新しい置き場は `paths::local_data_dir()` の下の `WebView2`
  = `%LOCALAPPDATA%\tako\WebView2`。data dir（`%APPDATA%` = Roaming）に置かないのは、数十〜数百 MB の
  キャッシュをローミングプロファイルで同期させないため（Microsoft の WebView2 の文書の例も
  LocalApplicationData）。`TAKO_DATA_DIR`（隔離）とテストプロセスは data dir の下へ倒す
- **移行（#916）**: 番地は `SchemaId::WebView2Data`（v1 = 実行ファイルの隣 / v2 = 新しい置き場）。
  テキスト置換の Step では表せないので Setup / PowerShellProfile と同じく専用実装
  （`migrations::webview2_reports` → `platform::webview2::relocate`）。旧い置き場は
  `<自分の実行ファイルの dir>` と `install_info::install_location()` の `tako-app.exe.WebView2`
  （Windows だけ・隔離 / 検証のプロセスは常に空）。移し方は**上書きしない rename で丸ごと**
  （`fs_move::rename_noreplace`。中身は 1 バイトも変えず途中で止まらない。数百 MB を起動時に
  複製しない）。新しい置き場が既にあれば 2 つのプロファイルは混ぜずに新しい方を正とし、旧い方を
  `.pre-v1.bak` へ退避する。別のボリューム（ポータブル zip を別ドライブに置いた等）は一時の名前へ
  写し終えてから据え、旧い方を `.pre-v1.bak` へ退避する（写しかけで失敗したら写しかけだけを消す）。
  旧い中身はどの経路でも消さない。2 回目は旧い置き場が無いので何もしない（冪等）
- **使用中で移せないとき**: Web ビューが開いている（msedgewebview2 がファイルを掴んでいる）と
  Windows は rename を断る。旧い置き場は無傷のまま `Failed` を persist.log へ残し、次の発火
  （GUI の起動・`tako master`・`tako setup`・`tako migrate run`）でまた試す。そのあいだの GUI は
  **旧い置き場を使い続ける**（`DataDirChoice::PendingLegacy`。新しい空の置き場で始めると Cookie・
  ログインが片方へ割れる）。置き場は Web ビューを作るたびに決め直すので、移し終えれば次の
  Web ビューから新しい置き場になる。GUI の起動時の発火は Web ビューを作る前なので、ふつうは
  起動時に移る（直前の tako の msedgewebview2 が残っている数秒だけ外れうる）
- **生成の失敗の分類**: WebView2 のローダーは「ランタイムが無い」も「互換の版が無い」も
  `HRESULT_FROM_WIN32(ERROR_FILE_NOT_FOUND)`（`0x80070002`）で返す。wry 0.57.1 は
  `CoreWebView2EnvironmentOptions::default()` を渡し、その `TargetCompatibleBrowserVersion` は
  webview2-com-sys 0.39.1 の `145.0.3800.47`（`REQUIRED_VERSION`）なので、それより古いランタイムしか
  無い PC でも同じ失敗になる。`classify` は入っている版（レジストリ）を先に見て「無い / 古い」を決め、
  版が足りているのに `0x80070002` なら登録はあるが使えない = 「無い」と同じ入れ直しの案内、それ以外は
  「その他」。HRESULT は wry の原文（webview2-com の Error の Debug = `HRESULT(0x80070002)`）から拾う。
  文言は日英の網羅 match（`CreateFailure::message_in`）で、原文を末尾に残す。種別は
  `web list` / `read` の `create_failure`（`runtime_missing` / `runtime_outdated` / `other`）
- **ランタイムの版**: `runtime()` は Microsoft が文書化している検出（Evergreen の client
  `{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}` の `pv`。機械単位は WOW6432Node・ユーザー単位は HKCU。
  空と `0.0.0.0` は入っていない）で読む。GUI を要らないので check-health の `webview2` 節（CLI / MCP）・
  診断項目 `webview2`（`tako setup --check` と、GUI に届かないときの check-health にも同じ行）・
  生成の失敗の分類が同じ答えになる。入っていない・古いときだけ check-health の issues に載る
- 番犬は `webview.rs` の `issue2431_webviewへユーザーデータの置き場を渡す`（`build_view` が置き場の判断と
  分類の 1 か所を通る）と `issue2431_求めるwebview2の版はwryの既定と同じ`（Cargo.lock の webview2-com の
  版で止め、registry に実ソースがあれば対象の版・既定・表示の形を確かめる）

### Windows の合成と子窓（#2429）

gpui_windows（rev `cafbf4b`）は既定で DirectComposition の合成を使う。トップレベルに
`WS_EX_NOREDIRECTIONBITMAP` を立て（`window.rs:472`）、合成のターゲットを `CreateTargetForHwnd(hwnd, true)`
（`directx_renderer.rs:901`）で作る。第 2 引数 `topmost = TRUE` は合成の木を**子窓より上**に重ねる意味なので、
WebView2 の子 HWND（`WRY_WEBVIEW` → `Chrome_WidgetWin_*`）は gpui の swap chain の下に入り、tako が不透明に
塗るペインの本文に覆われる。`web list` は `state: ready`・`visible: true`・`attached: true` で、クリックは
ページへ届く（HWND の当たり判定）のに中身が見えない（11/16 の実機。同じバイナリに env だけ渡す A/B で確定）。

- **手当て**: gpui を作る前に `GPUI_DISABLE_DIRECT_COMPOSITION=1` を立てる（Zed が RDP / 一部の GPU 向けに持つ
  正規の逃げ道）。swap chain が HWND 直結（`CreateSwapChainForHwnd`・flip sequential）になり、子窓は DWM が
  上に重ねる。gpui がこの env を読むのは platform を作る 1 回だけ（`platform.rs:167` → 窓ごとに同じ値を渡す）
  なので、`main` の最初（#2570 の env の整理の直後・最初のスレッドの前）で立て、`application()` の直後に外す
  （ペインの子 = シェル・別の gpui アプリへ tako の内部の選択を渡さない）。判断は境界 B11
  `platform::webview_host::prepare_compositor` の 1 か所で、persist.log へ 1 行残す
- **利用者の値を上書きしない**: 外から `GPUI_DISABLE_DIRECT_COMPOSITION` が渡されていれば（切らない `0` も）
  そのまま従う。空・空白だけは渡していないのと同じ
- **全画面の描画に効く**（Web ビューを使わない利用者にも）。tako は窓の透過・ぼかし
  （`WindowBackgroundAppearance`）を使っていないので、DirectComposition でしか出せない見た目は失わない。
  11/16 の実機（Windows 11・表示倍率 125%・同じバイナリで切る / 切らない）で差が出なかった:

  | 測ったもの | 切る（修正後） | 切らない（`TAKO_2429_LEGACY=1`） |
  |---|---|---|
  | アイドル 10 秒の CPU | 172 ms | 188 ms |
  | 出力を流し続ける 15.7 秒の CPU / GPU 3D / 描画回数 | 4266 ms（27.2%）/ 4.36% / 196 回 | 4422 ms（28.2%）/ 4.43% / 195 回 |
  | 窓の幅を 10 px ずつ 30 段広げた直後と 50 ms 後の、新しく見えた帯の黒・白の抜け | 0 / 30 段 | 0 / 30 段 |
  | 窓の中身（1500×950）と影を含む外周 30 px の画素 | 1 画素も違わない | （基準） |
  | DWM の枠（`DWMWA_EXTENDED_FRAME_BOUNDS`） | 窓の矩形の 8 px 内側 | 同じ |

  Web ビューの見え方は、本文の 95.8% がページの地の色（切らないと 0%）
- 採らなかった手: (b) Web ビューの矩形を gpui のすべての層で α = 0 に抜く（`topmost = TRUE` のままでは描く
  すべての要素が守る必要があり手が大きい）、(c) gpui の側で `topmost = FALSE` にする（合成の木が子窓の下へ
  入るので最も素直だが、fork か上流への変更が要る = 上流への提案として残す）、(d) WebView2 を所有付きの
  ポップアップ窓に載せる（窓の移動・Z 順・活性化を tako が追う必要がある）
- A/B は `TAKO_2429_LEGACY=1`（切らない = 修正前）。番犬は `issue2429_windows_webview_watchdog`
  （立てる位置・外す位置・env を扱うのは境界だけ・A/B の口が 1 か所）

### Windows のキー入力の宛先（#2430）

macOS の #1481 と同じ症状が Windows でも起きていた: ページをクリックすると Win32 の focus が WebView2 の
子窓（別プロセスの `Chrome_WidgetWin_1`）へ移り、ターミナルのペインをクリックしても打鍵がページへ流れ続ける。
gpui_windows のマウス押下は `SetCapture` だけで `SetFocus` を呼ばず（`events.rs:417`）、`WM_MOUSEACTIVATE` も
`SetActiveWindow` だけ（`events.rs:44`）なので、窓がすでに活性なら宛先は動かない。#1481 の戻し
（`return_webview_key_focus`）は、Windows の `key_monitor` が空で常に「Web ビューは持っていない」と答えて
いたので入口で抜けていた。

- **読む**: gpui の窓のスレッドの宛先（`GetGUIThreadInfo` の `hwndFocus`）が gpui の窓の子孫（`IsChild`）なら
  Web ビュー側。WebView2 の子窓は親子関係で入力の状態を共有するので UI スレッドから読める
- **戻す**: `SetFocus(gpui の窓)`。wry 0.57.1 の Windows の `focus_parent`（`webview2/mod.rs:1678`）と同じで、
  実機で「タブを切り替えて戻す」（= `sync_frame(None)` の `focus_parent`）が効くことを確かめた経路。
  gpui_windows は `WM_SETFOCUS` / `WM_KILLFOCUS` を扱わないので活性の状態は動かない
- 腕は境界 B11 `platform::webview_host`（`win32_child_holds_key_focus` / `win32_return_key_focus` /
  `win32_key_focus_owner`）。`webview.rs` の公開口（`webview_holds_key_focus` / `return_key_focus_to_app` /
  `key_focus_owner`）は親の窓のハンドルが Win32 かで振り分ける（OS を名指さない。`attached` と同じ形）。
  macOS の腕（AppKit の `key_monitor`）は動かしていない
- 呼ぶ場所は #1481 のまま（`clear_text_input_focus` と破棄の直前）。セルフテスト項目 71 の #1481 群を
  Windows でも走らせ、宛先の素性は `Zed::Window@HWND`（tako）/ `Chrome_…@HWND`（ページ）で読む。
  WebView2 の `MoveFocus`（ページのクリック相当）はブラウザのプロセスで着地するので、前提の「ページへ
  移った」と 2 枚目への寄せ直しは状態を待って確かめる。「戻った」は宛先そのものが在ることまで見る
  （宛先が無い `@0x0` を戻ったと読まない）
- A/B は `TAKO_2430_LEGACY=1`（宛先を読まず戻さない = 修正前）。番犬は `issue2429_windows_webview_watchdog`
  （宛先の 3 つの口が Win32 の親を境界の腕へ振り分ける・腕が実体を読む・項目 71 / 155 に Windows の
  無条件スキップが戻っていない）
- 11/16 の実機: 実マウス・実キーでページ → ターミナルの順にクリックした後の打鍵はターミナルへ入る
  （`TAKO_2430_LEGACY=1` ではページへ流れる）。セルフテスト項目 71 / 155 も Windows で通る。
  WebView2 の `MoveFocus` は実測では呼び出しの中で着地した（待ちは 0.0 秒）

### ページが宛先のあいだの tako のショートカット（#326 / #2948）

ページ（WKWebView / WebView2）がキー入力の宛先のあいだに押された tako のショートカットを先取りし、宛先を
gpui へ戻して同じ打鍵を tako のキーバインドへ配る。macOS は #326 の NSEvent の local monitor、Windows は
#2948 で WebView2 の `AcceleratorKeyPressed`（修正前は口が無く、Ctrl+Shift+T がページに飲まれた）。

- **判定は 1 実装**: `tako_core::platform::keys::webview_key_route`（表 `WEBVIEW_PAGE_KEYS` = #326 の
  A/C/F/L/P/R/S/V/X/Z をキー名へ移した 10 行 + Windows の Shift+Insert）。OS ごとに表を持たない。
  macOS の monitor は境界の `macos_key_routes_to_page`（virtual key code は ANSI の英字の位置 =
  `macos_ansi_letter` で名前へ）、WebView2 の側は `keybindings::webview_key_route`（いまの OS の
  キーバインド表に GPUI 自身の照合 `match_keystrokes` で当たるかを添える）を通る
- **macOS は #326 の答えのまま**: ⌘ + 表に無いキーは tako（割り当ての有無を問わない。⌘ の打鍵は PTY へ
  届かないので、割り当ての無い ⌘ を gpui へ回しても端末へ漏れない）。旧表との一致は virtual key code の
  全域 × 修飾の全組み合わせの単体テストで固定
- **Windows は tako の割り当てに当たる打鍵だけ**を先取りする。割り当ての無い Ctrl / Alt の打鍵（Ctrl+← /
  Ctrl+Backspace / Ctrl+Y …）はページの編集の打鍵で、gpui へ回すと端末へバイトで送られるため。割り当てに
  当たってもページの編集系（Ctrl+V・Ctrl+Shift+V / Z / A / C / F / S・Shift+Insert）はページへ。表の P / R は
  ⇧ なしだけをページの行にし、Ctrl+Shift+P（パレット）/ Ctrl+Shift+R は tako の段（#585 で tako の割り当てを
  Ctrl+Shift の段へ逃がしたため。macOS は ⇧ を問わない）
- **Windows の流れ**: wry 0.57.1 は `AcceleratorKeyPressed` を公開していないので、`WebViewExtWindows::controller()`
  から直に付ける（`webview2-com` は wry が引いている版そのものを名指すだけ = 依存の木は増えない）。
  コールバック（境界 B11 `watch_app_shortcuts`）は、打鍵を gpui_windows（rev `cafbf4b`）と同じ規則・同じ
  Win32 の呼び出しでキー名へ直し（`win32_named_key` / `win32_shifts_to_symbol`）、判定して tako のものだけ
  `Handled` にして前景タスクへ渡す。前景タスク（`main.rs` の `spawn_webview_shortcut_relay`）が #1481 の
  `return_webview_key_focus(true)` で宛先を戻し、`dispatch_keystroke` で同じ打鍵を配る。
  コールバックの中で `SetFocus` を呼ばないのは、答えを待って打鍵を止めている WebView2 の窓への同期送信に
  なるため。窓へ `WM_KEYDOWN` を投げ直さないのは、gpui が届いた時点の修飾キーの状態を読み直すので、
  その前に指を離すと修飾の無い文字としてターミナルへ流れるため
- A/B は `TAKO_2948_LEGACY=1`（先取りを付けない = 修正前）。番犬は `issue2948_webview_shortcut_watchdog`
  （Windows の腕が空に戻らない・作る口が付ける・判定が 1 実装を通り表が 1 つ・前景タスクが戻して配る・
  A/B の口が 1 か所）
- 対応表 `tako_web` の Windows は、タイトル・URL の 2 秒ごとの更新（#724 の W2）で `Degraded`

## AI 誘導・注釈レイヤ（FR-2.6、後段フェーズ）

ペイン上のハイライト・指し示しは **GPUI の描画だけで完結する見込み**（deferred / overlay 描画、
ネイティブビュー不要）。対象指定は「ペイン ID + グリッド座標（行・列範囲）or 相対矩形」を
MCP / CLI から受け、UI 層がレイアウト矩形に変換して描画する。
入力はオーバーレイを素通しし、ユーザー操作・明示消去・タイムアウトで消す（FR-2.6.3）。
注意: Web ビューペイン上だけはネイティブビューが最前面になるため別方式が要る（上記リスク参照）。

## プラットフォーム抽象（platform/）

| 関心事 | macOS | Windows |
|---|---|---|
| PTY | openpty | ConPTY |
| IPC | Unix domain socket | Named pipe |
| プロセスツリー / listen ポート | libproc | Toolhelp32 / GetExtendedTcpTable |
| プロセスの停止（B5 の制御側 `platform::process::terminate`） | SIGTERM / SIGKILL | `TerminateProcess`（穏当な終了要求は無い = `force` に関わらず強制。#1599） |
| プロセスグループ・打ち切り・終了シグナル・daemon 化（B5。`tako_core::platform::process` の `lead_own_group` / `spawn_with_default_sigmask` / `signal_own_group` / `await_group_or_kill` / `kill_group` / `exit_signal` / `force_kill_pid` = probe のログインシェルの打ち切り・待つ子のシグナルマスク（#2979）・attach クライアントの終わり方・器の回収、`tako_control::platform::process` の `watch_shutdown_signals` / `configure_daemon_child` / `signal_relay` / `terminate_child_tree` = remote daemon・`tako queue` の包み。呼び手は境界の口を 1 本呼ぶだけで、`cfg` はこの 2 ファイルの中だけ。#2860） | `process_group(0)` で頭として起こし、打ち切りはグループへ SIGTERM 1 回 → 猶予の後に SIGKILL（#2633）・待つ子は `spawn` の間だけ起こすスレッドのマスクを空にして既定のマスクで起こす（posix_spawn のまま。#2979）・終了シグナルは `ExitStatusExt::signal`・器の回収は `kill(pid, SIGKILL)`・daemon は `pre_exec` で `setsid` + シグナルマスクを空に・SIGTERM / SIGINT を受けて止まる・queue の包みは INT / TERM / HUP / QUIT を子へ転送し、取り消しは子と子孫へ送る | グループは分けない（打ち切りは直接の子だけ。孫は B30 の入れ物）・シグナルマスクは無い（そのまま起こす）・終了シグナルは `None`・器の回収は `taskkill /PID <pid> /T /F`・daemon の切り離しとシグナルの受け口は何もしない（停止は admin API）・queue の包みの転送は何もしない（Ctrl+C はコンソールの全員に届く）で、取り消しは入れ物（B30）ごと止める。どれも #2860 の前の挙動のまま（Job Object へ寄せるかは別 Issue） |
| 待たずに起こす子の刈り取り（B8 `tako_control::platform::os_integration::spawn_reaped` → `tako_core::probe::reap_in_background`。`open` / 通知の `osascript` / `explorer.exe` / `xdg-open`。#3048 = 「待たずに起こす子は刈り取り係へ」の節） | 刈り取り係のスレッドが wait する（捨てると終わった子がゾンビで親の終了まで残る） | 同じ口（drop でハンドルを閉じるだけでも枠は残らないが、起こし方は OS で分けない） |
| 子孫の回収（B30 `platform::job`。ペインを閉じる・言語サーバを止める・打ち切り / 取り消し / 再起動） | 何もしない（PTY の HUP / stdin の EOF と kill / プロセスグループ・木への SIGTERM） | Job Object（`KILL_ON_JOB_CLOSE`。#2454 / #2462） |
| cargo の共有 jobserver（B31 `platform::jobserver`。fifo の作成・`FIONREAD` で札を数える・札の出し入れ。#1998） | fifo（`mkfifo` + `O_RDWR \| O_NONBLOCK \| O_CLOEXEC`） | 対象外（`Unsupported`。名前付きセマフォは #2000） |
| 8.3 の短い形を長い形へ戻す（B34 `platform::long_path`。claude の事前信頼の鍵を作る前。#2843） | 何もしない（8.3 の名前が無い） | `GetLongPathNameW`（`~` を含むときだけ問い合わせる。存在しない・8.3 の名前が無いボリュームは入力のまま。symlink は辿らない。A/B `TAKO_2843_LEGACY=1`） |
| unix ドメインソケットのパスの上限と短い置き場（B35 `platform::unix_socket`。IPC の受け口と ssh の ControlPath が同じ `place_with` を通る。#1441 / #2855） | `sun_path` 104 − 終端 1 = 103 バイト（Linux は 107）。第一候補（data dir の下）→ `$TMPDIR` → `/tmp` の順に収まる最初の 1 つ。ssh は書けるか（`access(2)` の `W_OK \| X_OK`）も見る | 使う経路が無い（IPC は名前付きパイプ・ssh は多重化を渡さない = B26）。ControlPath は上限を掛けず第一候補のまま |
| ファイルのメタデータ（B37 `tako_core::platform::fs_meta`。同一性 `identity`・状態変更時刻 `change_time_secs`・実行ビット `is_executable` / `make_executable` / `EXECUTABLE_BY_MODE`・symlink `make_symlink`・置き換え保存 `save_replacing`。呼び手 = usage の索引・利用者タスクの置き場の版・remote daemon の世代・言語サーバの取得・`tako setup bootstrap`・`tako setup` の CLI の置き場・エディタの保存・テストの偽の実行ファイル。`std::os::unix::fs` の `MetadataExt` / `PermissionsExt` / `symlink` の直呼びが境界の外の本番コードに増えないことを番犬 `platform_parity.rs` が件数で見る。#2861。同一性と状態変更時刻はパスも受ける `identity(path, m)` / `change_time_secs(path, m)` = Windows がハンドルを開くため。#2921） | `Some((st_dev, st_ino))` / `Some(st_ctime)` / mode の実行ビット・`0o755` / `symlink(2)` / 同じフォルダの一時ファイル + 権限の引き継ぎ + rename | 同一性 = 属性だけのハンドル（`FILE_READ_ATTRIBUTES`・共有はすべて許す = 他のプロセスと共有違反を起こさない）で `FileIdInfo`（無ければ `GetFileInformationByHandle`）のボリュームのシリアル + ファイル ID・ctime = 同じハンドルの `FileBasicInfo` の ChangeTime（開けない = `None` = 呼び手は 0 で埋める）・置き換え保存 = 一時ファイル + `ReplaceFileW`（ACL・作成時刻・別のストリームを引き継ぐ。元が無ければ rename。共有違反は 10 / 20 / 40 / 80 ms で試し直し、置き換えられない・一時ファイルを作れないときは #2921 前のその場の上書きへ倒す。一時ファイルへの書き込みの失敗は倒さずに返す = 元が残る）（#2921。A/B `TAKO_2921_LEGACY=1`・CI の Windows ジョブの名指しの段 `platform::fs_meta`）。**縮退のまま**: `is_executable` は通常ファイルかだけ・`make_executable` は何もしない（`EXECUTABLE_BY_MODE` = false）・`make_symlink` は `None`（張らない） |
| 窓の枠（B36 `tako-app::platform::window_chrome`。位置・寸法の適用 = `tako window move` / `resize`・最大化のトグル・元に戻す・アプリメニュー・枠の寸法と表記。呼び手は境界を名指す 1 経路で、`cfg` はこのファイルの中だけ。#2858） | NSWindow `setFrame:display:`（CoreGraphics のグローバル矩形を挟む）・`zoom_window()` のトグル・アプリ名メニューあり・メニューバー行 0・traffic lights の余白 68 | user32 `SetWindowPos`（論理 → 物理ピクセル）・最大化中なら `ShowWindowAsync(SW_RESTORE)`・アプリ名メニューなし（`menu_bar.rs` が窓の中に 1 行で描く）・メニューバー行 30・自前のウィンドウコントロール 102。macOS のアプリ名メニューだけの文言 5 つは `ui_text::menu` に残り、Windows で未使用の分の `allow(dead_code)` も向こうに残る（lint の属性で分岐ではない） |
| プライバシー許可の案内（B15 `tako_control::platform::fda`。フルディスクアクセス = 診断の `fda` 項目・`tako setup` の FDA の段・`tako fda status` / `open` と MCP `tako_fda`。呼び手は対象か `supported` の答えを見る 1 本の経路で、対象外なら項目を出さない。`cfg` はこのファイルの中だけ。#2859） | TCC。付与は保護下のパス（`~/Library/Mail` ほか）への `read_dir` で判定し、設定画面はシステム設定の URL スキームで開く | 対象外（`supported` が false。判定は常に付与済み・設定画面は `OsRefusal::FdaMacOnly`。TCC 相当が無い） |
| インストーラーの記録（B20 `tako_core::platform::install_info`。入れた版数 `installed_version`・入れた先 `install_location`・「入れた本体か」の判定の正本 `runs_from_install_dir`。呼び手 = アプリ内更新の配布系統の判定（#2434）と tako の CLI の解決 `dispatch::resolve_tako_binary` の ②「入れた本体の隣を PATH より先に」（#2931）。比べ方を 1 実装にして、更新と MCP の登録先で「入れた本体か」の答えをずらさない） | 記録なし（`None`。入れた本体は `.app` で決まり、CLI の解決は ① の `/Applications/tako.app` で見る = ② に当たらない） | Inno Setup のアンインストールキー（HKCU の `DisplayVersion` / `InstallLocation`）。比べ方は Windows のパスの流儀（大文字小文字・`/` と `\`・末尾の区切り・`\\?\` を同一視）。ポータブル zip・開発ビルドは入れた先の外 |
| Web ビュー（wry）が URL を解釈できるか（B38 `tako_control::platform::webview_url::webview_parses`。呼び手は `tako_control::web_url::check` の 1 か所 = 生成・読み込みの前の検査。#2937） | wry と同じ `+[NSURL URLWithString:]` を同じプロセスで先に呼び、nil なら解釈できない（wry の `unwrap` が GUI ごと abort する形。同じプロセス・同じ SDK の印なので wry が受ける結果と一致する。規則を手で写さない） | 確かめない（常に通す）。WebView2 の `Navigate` は解釈できない URL を `E_INVALIDARG` の Err で返し、wry も Err で返す（落ちない）ので、tako は「URL 読み込み失敗」・生成失敗の理由として返す |
| 既知フォルダ（B39 `tako_core::platform::known_folder`。`os_path(KnownFolder)` = プロファイル・デスクトップ・ダウンロード・ドキュメントの OS が答える置き場・`KnownFolder::home_relative` = 答えが無いときのホームの下の慣例の名前。呼び手 = スマホのファイル閲覧の既定のショートカット `remote_shortcuts::defaults_for`（#2939）と、以前の版が書いた `$PROFILE` の置き場 `shell_integration` の Windows の腕（#2432。#2939 でここへ寄せた）。答えは本物の利用者の置き場で `HOME` / `USERPROFILE` の差し替えに追従しないので、検証プロセスの扱いは呼び手が決める: #2432 は本物の「ドキュメント」を見ない、#2939 は渡されたホームが OS のプロファイル（`FOLDERID_Profile`）と同じとき = 砂場へ差し替えていないときだけ使う。A/B `TAKO_2939_LEGACY=1`（ショートカットだけ修正前の `~\Desktop` 決め打ち）・番犬 `issue2939_known_folder_watchdog`・CI の Windows ジョブの名指しの段 `platform::known_folder`） | 答えない（`None`。既知フォルダの登録が無い = 呼び手が `~/Desktop` / `~/Downloads` で組む。macOS のデスクトップは iCloud へ寄せても `~/Desktop` のまま） | `SHGetKnownFolderPath`（フラグなし = 置き場が無ければ失敗 → `None`。GUID の表は OS に依らないデータで、正規の文字列の形との一致を macOS のテストも見る）。OneDrive へ移した（Known Folder Move）デスクトップは `~\OneDrive\デスクトップ` を返す |
| 主スレッドのスタックの写し（B40 `tako-control::platform::main_stack`。**診断専用**。`register_current_thread` / `capture` / `frames`。いつ採るかと perf.log の行は `tako_control::stall_stack`。#2666 段 2） | arm64 だけ。`thread_suspend` → レジスタ → フレームポインタの鎖を主スレッドのスタックの範囲の中だけで辿る → `thread_resume` → 動かしてから `dladdr` で名前を引く。止めている間は割り当て・錠・出力をしない（器と関数の番地は止める前に用意する） | 何もしない（`SUPPORTED` が偽。画面構成の変更の通知 B33 も macOS だけ）。macOS の x86_64 も対象外 |
| シェル統合 | zsh / bash / fish | PowerShell |

trait で抽象化し、core/ と control/ は platform/ の trait のみに依存する。

### 子孫の回収（境界 B30。#2454）

Windows の `TerminateProcess` は子孫を道連れにしない。ConPTY を閉じれば疑似コンソールに繋がった子は
止まるが、`CREATE_NO_WINDOW` で起きた子（stdio をパイプにした MCP サーバなど）はコンソールに
繋がっていないので残り、npm の `.cmd` の言語サーバは `Child::kill` で cmd.exe だけが止まって node.exe が
残った（FR-2.33.9 の「1 日 46 本」）。いまは子 1 つ（ペインの PTY 直下の子 / 言語サーバ 1 つ）ごとに
Job を 1 つ作って入れる（以後その子が起こすものは Job を受け継ぐ）。std の `Command` で起こす子は一時停止で
起こして動く前に入れる（#2697。下の「起動直後の窓」）。

- **寿命の決まり**（正本は `platform::job` の冒頭の表）:

  | いつ | コンソールのプロセス | GUI のアプリとその子孫 |
  |---|---|---|
  | ペインを閉じる（`TerminalSession` の drop → `Job::close_for_pane`） | 止める | **残す** |
  | tako を普通に終了する（`on_app_quit` → `terminal::release_descendants_on_quit`。閉じるのと同じ） | 止める | **残す** |
  | 言語サーバを止める（`ServerProcess::kill` = `tako lsp stop` / GUI の終了 / drop） | 止める | 止める |
  | 打ち切り・取り消し（probe の上限・`tako queue` の取り消し・AI 命名の上限 = `KillScope::stop`。#2462） | 止める | **残す** |
  | 上の子が普通に終わる（`KillScope` の drop。#2462） | **残す** | **残す** |
  | エージェントの再起動（session-restart の harness = `Job::stop_descendants_of`。#2462） | そのエージェントの子孫だけ止める | **残す** |
  | tako が落ちる（OS がハンドルを閉じる = `KILL_ON_JOB_CLOSE`。隔離インスタンスの終了も同じ） | 止める | 止める |

  ペインから起こした GUI アプリ（`code .` の初回・`notepad` など）をペインと一緒に消さない（Windows Terminal も
  macOS の `open` も残す）。ペインを閉じるときは Job の中の pid を列挙し（`JobObjectBasicProcessIdList`）、
  実行ファイルの PE ヘッダのサブシステムが GUI のもの（`pe_subsystem`）と、親を **Job の中で**たどって
  GUI に当たるもの（VS Code の統合ターミナルのシェル・言語サーバはコンソールだが VS Code の子孫）を残し
  （コンソールのホスト `conhost.exe` / `OpenConsole.exe` は GUI と数えない = `is_console_host`）、
  残りを 1 本ずつ止める（撃つ前に開いたハンドルで `IsProcessInJob` を確かめる = 列挙の後の pid の再利用を
  撃たない）。親の起動時刻が子より後ならその親は pid の再利用とみなしてたどらない。振り分けは純関数
  `split_for_release` の 1 実装。GUI が居なければ Job ごと止める。最後に `KILL_ON_JOB_CLOSE` を外してから
  ハンドルを閉じる（外さないと閉じた瞬間に残したものも止まる）。列挙できないときは全部止める
- **tako の普通の終了**は端末を drop しない（`on_app_quit` の後は OS がハンドルを閉じる）ので、
  `on_app_quit` が全ペインの Job を `release_descendants_on_quit` で手放す（ペインログの書き出し・構成の保存の後。
  `if !this.quitting` の外 = 最後のタブを閉じた後の終了も同じ）。呼ばないと `KILL_ON_JOB_CLOSE` で GUI の
  アプリまで止まる（= 落ちたときの扱い）。呼び出しの位置は tako-app の番犬
  `issue2454_アプリ終了処理はペインの子孫を閉じたのと同じ扱いで手放す` が固定する
- **`JOB_OBJECT_LIMIT_BREAKAWAY_OK` を付ける**: `CREATE_BREAKAWAY_FROM_JOB` で明示的に外へ出る子（親の
  寿命から切り離すと宣言した常駐 = unix の `setsid` に当たる）は出られる。付けないとその子の
  `CreateProcess` が ERROR_ACCESS_DENIED で失敗する。`SILENT_BREAKAWAY_OK` は付けない（回収にならない）
- **起動直後の窓（#2697）**: 動いている子を入れても、入れ終える前にその子が起こした孫は Job の外に生まれる。
  cmd.exe は起きてから 10〜15ms ほどで子を起こす（Windows CI の実測で入れ終えた +11 / +14ms 後）ので、
  起こした直後に呼び手のスレッドがそのくらい止まるだけで取り消しの後に孫が残った（`tako queue` の取り消しの
  CI の間欠）。`PROC_THREAD_ATTRIBUTE_JOB_LIST` は渡せない（std の `CommandExt::raw_attribute` は 1.95 で
  unstable）ので、**std の `Command` で起こす子は `Job::spawn_contained` / `KillScope::spawn` の 1 実装**で
  `CREATE_SUSPENDED` で起こし、Job へ入れてから主スレッドを動かす（std の `Child` は主スレッドのハンドルを
  持たないので、プロセスのハンドルへ `NtResumeProcess`。Windows CI の実測で p50 14µs、Toolhelp32 のスレッドの
  一覧から `ResumeThread` する形は系全体のスレッドを写すので p50 6.3ms。動かせない子は止めて刈り取りエラーを返す）。
  `creation_flags` は上書きなので、呼び手はコンソールの扱い（`Console::Inherit` / `NoWindow`）を明示する。
  寄せた呼び手は `tako queue` の子・probe の待つ子（`probe::spawn_for_wait`）・AI 命名・言語サーバ・`tako setup`。
  ペインの ConPTY は alacritty_terminal が `CreateProcessW` を呼び作成フラグが固定なので、起こした直後に
  `AssignProcessToJobObject` する（窓は残る。シェルは起動に数百 ms かかり、子を起こすのは rc か入力の後）。
  起こし済みの子を入れる口（`Job::contain` / `KillScope::contain`）を足すと番犬
  `crates/tako-control/tests/issue2697_spawn_window_watchdog.rs` が `file:line` で落とす
- **器（psmux）のクライアントは入れない**: 器のサーバーはクライアントの子として起きる（`new-session -A`）
  ので、入れると GUI の終了で器ごと消える。判定は `tmux_backend::is_container_client`（PTY 直下に起こすのが
  器の実行ファイルか。名前は `backend::is_plumbing_process` の正本）。`wrap_options` / `reattach_options` /
  `PsmuxBackend::wrap_spawn` の出力が器と判定されることを単体テストで固定している
- **入れられないとき**（作成・割り当ての失敗）は `None` で従来の止め方（直下の子だけ）へ落ちる。panic しない
- **打ち切り・取り消しの子（#2462）**: probe の待ちの 1 実装（`probe::wait_with_timeout` = `output_with_timeout` /
  `command_output_with_timeout` / `claude agents --json` の走査 / `tako setup` の子が通る）・`tako queue` の子
  （`queue_wrapper`）・AI 命名の `claude -p`（`autorename::spawn_claude`）は、一時停止で起こして `KillScope` へ
  入れてから動かし（`KillScope::spawn`。#2697）、止めると決めたときだけ `stop`（ペインを閉じるのと同じ振り分け）。**drop では止めない**（`KILL_ON_JOB_CLOSE` を
  外してから閉じる = 普通に終わった子が残した常駐は #2462 の前と unix と同じく残る）。probe は器の CLI
  （実行ファイル名が `backend::is_plumbing_process`。1 回の問い合わせが器のサーバーを起こすことがある）を
  入れない（一時停止の間に `probe::admits` で見る。呼び手が自分で起こした子を待つ `wait_with_timeout(Child)` は
  起こした後に `probe::kill_scope` で入れ、入れる前に終わった子も入れない）
- **エージェントの再起動（#2462）**: ペインの Job はシェルごと入っているので Job ごとは止められない。
  `tako_control::platform::process::terminate_with_descendants` が終了要求の後、ペインの Job の中の pid を
  列挙して親を Job の中でたどり（純関数 `descendants_in`。止めた後のエージェントも親の pid でたどれる・
  起動時刻が子より後の親は pid の再利用とみなす）、そのエージェントの子孫だけを `split_for_release` の振り分けで
  止める（シェルとシェルの別の子は撃たない）。器のペインは Job が無いので従来どおり（エージェントだけ）
- `agents.rs` 自身の kill は libproc の無い unix の `ps` の落ち先とテストだけ（Windows は Toolhelp32 で引くので
  子を起こさない）。`claude agents --json` の走査は probe の待ちを通るので上の打ち切りで回収される

A/B は `TAKO_2454_LEGACY=1`（Job を作らない）と `TAKO_2454_KILL_GUI=1`（ペインを閉じるときも GUI ごと全部止める）、
注入は `TAKO_2454_INJECT=assign_fail`（テストプロセスだけ）。#2697 の A/B は `TAKO_2697_LEGACY=1`（std の `Command` の
子も動かしてから入れる = 窓あり）、注入は `TAKO_2697_INJECT_CONTAIN_DELAY_MS=<ms>`（検証プロセスだけ。起こした子を
入れる前に待つ = 起動直後の窓を広げる。一時停止の経路では孫は外に生まれない）、診断は `TAKO_2697_DIAG=1`
（`KillScope::stop` が止める直前の中身を stderr へ 1 行）。実プロセスのテストは
`crates/tako-core/tests/issue2454_pane_job_windows.rs`（ペインのコンソールの孫）・
`crates/tako-control/tests/issue2454_pane_gui_windows.rs`（同じペインの GUI の孫は残りコンソールの孫は止まる。
GUI 役はテスト専用の `tako-gui-sleeper`。普通の終了の経路 = 関数を呼んでから drop せずに終わる子と、
呼ばずに終わる子 = 落ちたときも同じファイル）・`crates/tako-control/tests/issue2454_lsp_job_windows.rs`
（`.cmd` → cmd.exe → 偽サーバ）。#2462 は `crates/tako-core/tests/issue2462_probe_job_windows.rs`（probe の打ち切りの
孫・普通に終わった子の常駐は残る・割り当ての失敗）・`crates/tako-control/tests/issue2462_kill_paths_windows.rs`
（`tako queue` の取り消しの孫・再起動でエージェントの孫は止まりシェルは残る・先に死んだエージェント）・
tako-app の `autorename::tests::issue2462`（`.cmd` の偽 claude の孫）。どれも `TAKO_2454_LEGACY=1` の旧アームで孫が残る。
#2697 は同じ 2 ファイルの `issue2697_*`（入れる前に待たせる注入を当てても queue の取り消し・probe の打ち切りで
孫まで止まる。`TAKO_2697_LEGACY=1` の旧アームでは 1 回目の心拍で掴んだ孫が残る。一時停止の口で 20 回起こして
毎回 Job に入り動き終わる = 動かせずに止まったまま残る子が無い。起動 1 回の上乗せを `TAKO2697_SPAWN_COST` に出す）。

**縮退の宣言は system prompt へも流れる**（#516。正本は `tako-core::platform::support`）。
ただし prompt へ載せるのは「この環境は何か」と「縮退が N 件あること・その引き方」だけで、
理由の全文は `tako orchestrator guide platform` が返す（#1571。全文を載せると縮退 1 件ごとに
prompt が伸び、Windows では `platform` 片が 4110 B = 利用者の追記の取り分を 1.7〜2.7 KB
侵食していた）。文面の 1 実装は `tako-control::platform::facts::PlatformFacts`
（`notes_section_in` = prompt 用の短縮形 / `full_section_in` = 手順書の本文）。

## 設定ファイル I/O の安全化（`tako-control::config_io`。#169）

2026-07-13、orchestrator の projects.yaml が並行 `projects add` で 58 件 → 1 件に
全消失した事故（Issue #169）の再発防止機構。根本原因は三段連鎖:

1. 旧 save が `std::fs::write`（truncate → write の 2 段階）で、並行プロセスに
   空 / 部分ファイルが見える窓があった
2. serde_yaml は空文字列・`projects:` だけの部分内容を「0 件」として**成功**パースする
   （`#[serde(default)]` + 空ドキュメント = null。エラーにならない）
3. read-modify-write に直列化がなく（GUI の MCP dispatch と CLI は別プロセス）、
   0 件を読んだ側の add が「その 1 件だけ」を書き戻して全件を消した

対策（`config_io.rs` に共通部品化。projects.yaml / profiles/*.yaml / config.yaml /
lid-guard.json が使う）:

- **アトミック書き込み**: tmp ファイル（pid 付き）+ fsync + rename。並行 reader には
  旧内容か新内容しか見えない（空・書きかけの瞬間が存在しない）
- **プロセス間ロック**: `<path>.lock` の排他 flock（std `File::lock`、Rust 1.89+）で
  read-modify-write（`ProjectsConfig::mutate` / `Profile::mutate_named` /
  `setup::mutate_config`）を直列化。ロックファイルは削除しない（削除すると新旧
  2 つの inode を別プロセスが別々にロックでき排他が破れる）
- **fail-loud**: パースに失敗した既存ファイルへの mutate は f を呼ばず一切書き込まず
  Err。「default / 0 件に丸めて上書き」を全経路から排除
  （dispatch の profiles set にあった `unwrap_or_default()` 握りつぶしも修正）
- **断った操作は書き戻さない**（#2569）: `mutate` は閉包の値によらず書き戻すので、断る閉包
  （無いエントリへの台帳の record / amend・無いキーの projects remove / mcp・無い名前の accounts remove）は
  `try_mutate_typed`（閉包が `Err` なら書き戻さない）を通す。書き戻すと無いファイルを 0 件で作り、
  手で書いた形（コメント）を tako の形へ書き直し、世代バックアップを 1 つ回す。台帳 / projects.yaml /
  accounts.yaml の 3 つにあり、`mutate` は `try_mutate` の上に載る（読み書きの本体は 1 つ）。
  断る閉包を `mutate` 系へ渡すと番犬 `issue2569_refusal_writeback` が file:line で落とす
- **世代バックアップ**: 内容が変わる書き込みの直前に `.bak.1`〜`.bak.3` を
  ローテーション（本体 → .bak.1 は copy。rename だと本体不在の瞬間が生まれるため）。
  内容不変の save は書き込みもバックアップ回転もしない
- 読み取り側はロック不要（rename により常に完全なスナップショットが見える）
- **利用者のエージェントの設定ファイル**（#3045）: 事前信頼と Bypass Permissions の事前承認が書く claude の
  `.claude.json`・codex の `config.toml`・agy の `settings.json` は `update_agent_config` を通す。
  本体（claude / codex / agy）も読み書きするファイルなので `<path>.lock` の flock は置かない（本体の錠と
  衝突しうる名前を作らない）。代わりに書き込みごとに固有の tmp 名（`<名前>.tako.tmp.<pid>.<連番>`）+
  `sync_all` + 元の permissions の引き継ぎ（無ければ `private_file::create_new` = 本人だけ）+ パスごとの
  プロセス内の錠（spawn の記録の段は GPUI の背景スレッドプールで並ぶ）+ 置き換える直前の読み直し
  （変わっていたら読み直した中身から組み直す。5 回続けば書かずに断る = 本体の書き込みを消さない）。
  修正前は固定の `<名前>.tako-tmp`・錠なし・fsync なし・umask の 0644 で、並べた spawn が `.claude.json` を
  壊しえた。A/B `TAKO_3045_LEGACY=1`・番犬 `issue3045_agent_config_write_watchdog`
- **同じファイルを MCP の登録で書く 3 か所**（#3061）も同じ 1 実装を通す（入口は `update_mcp_config_with` =
  中身は `update_agent_config_with`。A/B の旧アームだけを持つ）。書き手の表（どれも本体が読み書きする利用者のファイル）:

  | 書き手 | 書く先 | 呼ばれるとき |
  |---|---|---|
  | `claude_tui::write_claude_json` | claude の `.claude.json` | 事前信頼・Bypass Permissions の事前承認（#3045） |
  | `orchestrator::agent::ensure_codex_trusted_at` | codex の `config.toml` | 事前信頼（#3045） |
  | `orchestrator::agent::ensure_agy_trusted_at` | agy の `settings.json` | 事前信頼（#3045） |
  | `agent_mcp::apply_env_allowlist_at` | codex の `config.toml`（`[mcp_servers.tako]` の `env_vars`） | `codex mcp add` の後（#3061） |
  | `dispatch::setup_mcp_direct_with` | claude の `.claude.json` / `<cwd>/.mcp.json` | claude CLI が引けないときの登録（#3061） |
  | `dispatch::clean_legacy_settings_json_at` | claude の旧 `~/.claude/settings.json` | `setup_mcp` のたび（旧版の `mcpServers.tako` があるときだけ書く。#3061） |
  | `setup_undo::rewrite` | claude の `.claude.json`・旧 `settings.json`・codex の `config.toml`・agy の `mcp_config.json`・指示ファイル（`CLAUDE.md` / `AGENTS.md` / `GEMINI.md`） | `tako setup undo`（MCP `tako_setup` の undo・Windows のアンインストーラー）が tako の登録・同期ブロックを外すとき（#3065） |

  修正前の 3 か所は `std::fs::write` でその場を切り詰めて直に書き（錠・tmp・fsync・読み直しなし）、setup-mcp と
  並べた spawn が重なると事前信頼の行や claude 本体の書き込みを消し、途中で失敗すると空か途中までの設定を残しえた。
  **symlink は辿った先を置き換える**（#3061。dotfiles で張った `settings.json` ほかを実体で置き換えない。
  修正前の直書きも symlink を辿っていた）。旧 settings.json の掃除の失敗は `SetupMcpResult::legacy_clean_error` で
  返す（修正前は捨てて「除去しました」と言っていた）。A/B `TAKO_3061_LEGACY=1`（修正前の直書き。検証プロセスでだけ読む）。
  **外す側**（#3065。`setup_undo::rewrite`）も同じ入口を通り、外す手順（`unregister_json` / `unregister_toml` /
  `remove_synced_block`）は読み直した今の中身へ当て直す（最初の読みは「外すものがあるか」と dry-run の判断だけ）。
  修正前は `std::fs::write` でその場を切り詰めて直に書き、claude が動いている間の undo で lost update・切り詰め途中の
  読み・途中の失敗で切り詰めたファイルを残しえた。A/B `TAKO_3065_LEGACY=1`。番犬の縛り 2b は、設定の印を持つ
  関数から**引数にパスを取る関数へ**呼び出しを辿り（`tests/common/call_graph.rs`）、辿った先の素の書き込みを
  名指す（`rewrite` のように書き先をパスで受け取る汎用の書き手は、本文に印を持たないので縛り 2 を抜けていた）。
  シェルの rc / `$PROFILE` を書く `shell_profile::write_bytes` / `shell_integration::strip_legacy_block_typed` は
  並んで読み書きする常駐の書き手が居ないので理由つきで対象外（番犬の `ALLOWED`）。
  下の #3046 の `write_data_file` / `lock_data_file` は使わない: `<path>.lock` を利用者の設定 dir に作ると本体の錠と
  衝突しうる（#3045 の方針）ので、利用者のファイルはプロセス内の錠 + 置き換える直前の読み直しで守る
- **tako 自身のデータファイル**（#3046）: settings.json / layout.json / recent.json / remote/shortcuts.json は
  `config_io::write_data_file`（`atomic_write` と同じ本体 = 書き込みごとに固有の tmp 名 + `sync_all` + rename）で書き、
  読んで変えて書く口は `config_io::lock_data_file`（`<path>.lock` の flock・上限 `DATA_FILE_LOCK_WAIT` = 2 秒）を
  取ってから読む。settings.json は `settings::mutate` / `try_mutate`（閉包が `Err` なら書かない）、丸ごとの
  置き換え（設定画面の直接編集）は錠の内側の `settings::save`。recent / shortcuts の書く口は core ではなく
  tako-control の `data_files`（`mutate_recent` / `try_mutate_remote_shortcuts`。core は `config_io` を呼べない）。
  layout.json は GUI の書き手が `layout_writer` の 1 本なので錠は取らず、固有の tmp 名と `sync_all` で
  `tako recover --apply` との重なりと電源断に耐える。錠は UI スレッドからも取るので上限つきで、超えたら
  persist.log へ 1 行残して錠なしで書く（修正前と同じ書き方 = それより悪くしない）。修正前は固定の
  `<名前>.json.tmp` か本体への直書き・fsync なし・錠なしで、GUI・CLI・remote daemon の約 60 か所の
  `load()` → 1 欄を変える → `save()` が重なると片方の変更が黙って消えた。A/B `TAKO_3046_LEGACY=1`・
  窓の注入 `TAKO_3046_WINDOW_MS`（どちらも検証プロセスでだけ読む）・番犬 `issue3046_data_file_writer_watchdog`

**プロセス間で共有する記録には所有者（pid + 起動時刻）も要る**（#1373）。
原子書き込みは「壊れた内容を読ませない」までしか守らないので、
「他インスタンスが書いた完全な記録を自分のものと取り違える」（#449 と同型）は別に塞ぐ。
書き方は `conventions.md`「機械全体の設定を倒す記録には「所有者」を書く」。

## 多重インスタンスの資源保護（#177。復元強奪ガード + 縮退保存ガード）

2026-07-13、稼働中の本番 GUI から全ターミナルペインが消失した事故（Issue #177）の
再発防止機構。原因は多重起動ガード（#113）の構造的な穴:

1. ガードの判定材料は **discovery（control.json）だけ**だが、守るべき資源は
   **layout.json（HOME 固定）と tmux バックエンドセッション（TAKO_TMUX_SOCKET）**で、
   それぞれ独立した環境変数で差し替わる
2. `TAKO_DISCOVERY_DIR` だけ隔離した dev 検証インスタンスが「空の discovery」を見て
   プライマリ判定 → 本番 layout.json を復元 → `new-session -A -D` が本番 GUI の
   attach クライアント 13 本を無条件 detach（強奪）→ 本番側 PTY 一斉死亡（Exited）
3. タブごと消えた本番側の定期保存が縮退 layout（プレビューのみ）を上書きし、
   正常時の構成が失われた（実体セッションは tmux サーバー内で無傷）

対策（三層防御）:

- **復元強奪ガード**（`main.rs::foreign_client_guard`）: 復元より前に、layout.json
  記載の全セッションについて `tmux list-clients`（`client_pid`）を走査し、
  **生きた別 tako-app 配下のクライアント**が attach 中ならセカンダリモードへ降格する
  （復元しない・保存しない・固定ソケットを乗っ取らない）。判定材料を「守るべき
  資源そのもの」に置くため、隔離変数の組合せ・control.json の消失に依存しない。
  クライアント pid → 所有プロセスは `ps -axo pid=,ppid=` の祖先辿り
  （`agents::process_parent_map` 再利用）。手動 `tmux attach`（tako-app 祖先なし）は
  対象外、正当な再起動では旧クライアントが死んでいる（PTY 閉鎖 → SIGHUP）ため不発。
  `TAKO_SELF_TEST` / `TAKO_FORCE_PRIMARY` は従来どおり全ガードをバイパスする
- **縮退保存ガード**（`layout::save` → `backup_if_degraded`）: ペイン数が
  「直前 4 以上 → 半分未満」へ減る保存は、上書き前に直前の layout.json を
  `.bak.1`〜`.bak.3` へ退避（config_io の rotate を再利用）。Exited が 1 ペインずつ
  届く連鎖縮退（16→15→…→3）で健全世代が押し出されないよう、bak.1 が
  10 分以内の間は回転させない。復旧は `tako recover`（一覧 / `--apply <世代>`。
  稼働中 tako を検出したら拒否、`--force` で明示上書き）
- **一括隔離モード**（`TAKO_ISOLATED=1`）: discovery / persist / tmux socket を
  1 変数で全部隔離する。実験・検証起動の「片脚だけ隔離」ミス（今回の直接原因）を
  構造的に根絶する入口。個別変数が明示されていればそちらを尊重
- 補助: persist.log の全行に `[pid N]` を付与（複数インスタンスのログ混在を
  事後調査で切り分けられるように。今回の調査で pid 不明が解析を遅らせた）

## メインスレッド非ブロック化とストール診断（#168 / #115）

2026-07-13、「アプリ全体がちょくちょく止まる」「PDF・プロンプト入力がモサモサ」の
体感悪化を perf.log 実測で原因特定し、構造対策した。実測値と A/B 手順は Issue #168 参照。

原因（実測で確定した 3 犯）:

1. **dispatch の UI スレッド同期実行**: `OrchestratorWorkerStatus` が
   `claude agents --json`（ログインシェル + Node 起動 = 1 回 500ms〜1s）+ tmux + ps を
   UI スレッドで実行（3.3h で 4124 回・平均 687ms・UI 専有累計 47 分）。
   UI ストール（0.5s+）1021 件はすべてこれと共起
2. **PDF プレビューの毎フレーム再構築**: `gpui::Image::from_bytes` は id 生成で
   全バイトをハッシュするため、render 毎に呼ぶと全ページ PNG clone + フルハッシュで
   1 フレーム p50 96ms（71 ページ・通常 2ms）
3. **PDF / 動画ロードの UI スレッド同期実行**: 全ページラスタライズ + テキスト抽出で
   開く瞬間 1354ms ブロック

対策（三本柱。いずれも操作セマンティクスの一元化は維持）:

- **dispatch offload**（`dispatch::prepare_offload` / `OffloadJob`）: サブプロセス実行を
  伴う read-only リクエスト（OrchestratorWorkerStatus / GitLog / GitDiff）は、
  UI スレッドで文脈収集（workspace / ライブ画面の読み取り = µs オーダー）だけ行い、
  実行と応答送信を background executor へ逃がす。main.rs の IPC ループ 1 箇所の分岐で
  CLI / MCP 両経路に効く。dispatch 直呼び（UI 内部・テスト）は従来どおり同期。
  `TAKO_OFFLOAD=0` で旧経路（A/B 計測・切り分け用）。
  併せて `run_claude_agents_json` に TTL 2 秒キャッシュ + ロック直列化
  （多重 watch でも Node 起動が並走しない）
- **プレビュー描画キャッシュ**（`preview_render::PreviewImageCache`、#258）: PDF は
  表示ページの前後だけを `gpui::Image` へ遅延変換し、画像・動画サムネと合わせて
  `tako-core::ByteLru` へ推定デコード済み BGRA bytes を計上する。プロセス全体の既定予算は
  512MiB（設定 256〜8192MiB）。LRU / set_preview / close で外れた `Arc<Image>` は次の
  render 冒頭で `Image::remove_asset` と `App::drop_image` を呼び、GPUI の CPU asset cache と
  GPU sprite atlas の両方から除去する。動画の置換済み `RenderImage` も次フレーム冒頭で
  `drop_image` し、再生時間に比例して atlas texture を残さない。render 毎の処理は
  現在近傍 3 キーの HashMap 参照と
  LRU touch のみで、PNG clone / hash / eviction 走査は新規ページまたは世代変更時に限定する。
  **#2009**: 2 秒の定期更新（`periodic_prep:preview_memory`）が `sweep_preview_memory` を回し、
  `pane_visibility` が Hidden のプレビューを 30 秒（`tako_core::preview_cache::HIDDEN_RELEASE_AFTER_SECS`）
  で手放す（描いた時刻では決めない = ペイン本体はキャッシュビューで、見えていても描き直さない間がある）。
  手放すのはデコード済み画像（上の解放経路）・PDF の表示中のページと前後以外のページ PNG
  （`PdfData::released` で印を付け、`page_in_layout` で並びに残す）・動画のフレームと止まったプレイヤー
  （`VideoResume` に控える）。表に戻した描画の冒頭（`restore_released_preview`）で作り直しを数え、
  PDF は `has_released_pages` を見て同じ `raster_key` で再ラスタ、動画は `ensure_video_player`
  （CLI / MCP と同じ 1 本）で控えた位置から開き直す。LRU の予算は設定値（天井 =
  `preview_cache_ceiling`）ではなく `effective_budget_bytes(天井, 見えている量)` を入れ、
  新しく入る直前と掃除のたびに合わせ直す。
  実測（隔離 GUI・release・14 タブ / 器つき端末 28 / プレビュー 8。`scripts/test-preview-memory-2009.sh`）:
  修正前は全タブを見た 40 秒後に 943 MB で、IOAccelerator 255 MB はほぼ全部がプレビュー画像の
  GPU テクスチャ（閉じた差分: 60 ページの画像入り PDF 66 MB・資料 PDF 66 MB・書類 PDF 66 MB・
  写真 47 MB・シート 15 MB・動画 12 MB）。修正後は同じ時点で IOAccelerator 4.1 MB・LRU 0・
  PDF の元データ 70 → 8 MB。footprint の総量は 943 → 459〜664 MB と回ごとに揺れる:
  **macOS の malloc（xzone）は解放した大きな塊を空の領域のまま汚れた状態で抱え**
  （`vmmap -v` の `MALLOC_LARGE (empty)`。手放した後の生きた確保 33 MB に対し空の領域 264 MB）、
  返す時刻が一定しないため。`malloc_zone_pressure_relief` は 0 を返して効かず、
  `MallocLargeCache=0` で起こすと即座に返る（手放した後 325 → 65 MB）が、アロケータ全体の方針の
  変更なので #2009 では入れていない。窓の面（IOSurface）は 3024×1890×4 = 22.9 MB × 3 枚で
  ペイン数に依らない。所有の物理 unmapped (graphics) 約 147 MB は 1 ペインの起動直後から出て、
  描画が続く間だけ載り、40 秒の無操作で 3.5 MB へ戻る（プレビュー・ペイン数に依らない）。
  端末ペイン 1 本の tako 側の持ち分は器つき 0.23〜0.26 MB（tako 側の履歴 0 行 = tmux と二重に
  持たない。tmux の attach が alt screen で動く。本番 27 本すべて `scroll.history` = 0）、
  直接ペインは 3,041 行の履歴で 21.6 MB（alacritty が 1,000 行単位で先取りする）
- **重量プレビューの background ロード**（`pending_preview_loads` →
  `spawn_preview_load`）: PDF / 動画は Loading プレースホルダを即表示して
  `preview::load_fast` を background で実行、完了時に path 一致 + Loading 継続を
  確認して差し替え（後勝ち）。コード / MD / 画像は従来どおり同期（軽量）
- **ライブリロード経路のスパン（#233）**: `preview_watch_sync` / `preview_watch_event` /
  `preview_reload_apply` は、それぞれ監視集合の同期、イベント受理 + デバウンス予約、
  完成状態の差し替えだけを測る。監視集合の同期は張れない dir だけを外す（#3016。まだ無い親は
  OS の監視 API を叩かずに外す = FSEvents はパスを足すたびにストリームを作り直すため）。ファイル I/O / パース / PDF 処理はこれらの UI
  スパン外の background にあり、アイドル時は event / apply 自体が 0 回となる

ストール診断（恒久・`tako-control::diag`）:

- `perf_span(tag)`: 重い区間の RAII 計測。32ms 超（`TAKO_PERF_VERBOSE=1` 時 16ms 超）を
  perf.log へ記録（1 秒 20 行のレート制限付き）。dispatch（種別名タグ）/ render /
  key_input / save_layout / link_scan / preview_load / ipc_turn / periodic_prep に設置。
  periodic_prep はステップ別サブスパン（`periodic_prep:tmux_ctx` / `:filetree_roots` /
  `:agent_metrics` / `:webview` / `:sleep_guard` / `:pane_log` / `:filetree_targets`）で
  攻撃者をステップ単位まで特定できる（#212）
- `spawn_stall_watchdog()`: 監視スレッド。区間が 2 秒を超えて継続中（ハング級）なら
  drop を待たず 1 回記録 =「止まった瞬間に何をしていたか」が残る
- `TAKO_PERF_VERBOSE=1` で 10 秒ごとにタグ別分布（count/p50/p95/p99/max）を出力、
  `TAKO_PERF_LOG=<path>` でログ先を差し替え（隔離実測が本番 perf.log と混ざらない）
- **UI スレッドでサブプロセスを実行しない**（#212 の教訓）: 2 秒毎の sleep guard AC 判定が
  `pmset -g batt` の同期実行で、アイドルでも 1 回 20〜30ms、cargo build 並走の CPU 飽和下では
  fork+exec が秒級に伸び「画面が重い・点滅・スクロールもっさり」の主犯になった。
  IOKit FFI（`IOPSGetTimeRemainingEstimate`）へ置換済み。定期パスに外部コマンドが必要なら
  background executor へ逃がすこと
- **offload の「準備」も UI スレッド**（#1968）: `prepare_offload` の文脈収集
  （`collect_*_ctx`）は UI スレッドで走るので、ここで子プロセスを起こすと offload した意味が
  消える。#1968 の本番実測では、master の watch（1 ペイン 5 秒ごと）が引く
  `OrchestratorWorkerStatus` の準備部が `agents::has_running_children`（`tmux list-panes -a` +
  `ps`）を呼び、さらに `OrchestratorReport` は丸ごと同期だった。本番の `sample` で
  メインスレッドの 30%（10 秒）/ 47%（20 秒）が `poll`（子プロセスの出力待ち。stripped なので、
  同じ構成の隔離 GUI のシンボル付きで `Command::output` → `read_output` → `poll` と確定）、
  perf.log は Report の UI 専有が 38 分に 458 回・計 101 秒、UI ストールが 331 回・計 750 秒。
  直し方 = 準備部はペインの器の名前と画面の写しだけを採り、子プロセスの有無は後段の
  `probe_running_children`（background）が、報告は `OffloadJob::Report` が background で読む。
  `resolve_worker_query` が毎回解釈していた worker レジストリ（本番 200 KB）は、
  `WorkerRegistry::load_from` が**中身が前回とバイト単位で同じなら**解釈結果を使い回す
  （更新時刻 / inode で比べないのは Windows の時刻の粒度が粗いため）。
  準備部は `offload_prepare:<種別>` の計測区間で包む（再発したら perf.log に出る）。
  番犬 `crates/tako-control/tests/issue1968_ui_thread_subprocess_watchdog.rs`、
  A/B は同一バイナリの `TAKO_1968_LEGACY=1`（実測値は下の「#1968 の実測」）
- **子プロセスの待ちには必ず上限を付ける**（#1979）: 2026-10-10 01:20 に本番の GUI が
  10 分固まった（CPU 0%・IPC の受け口は backlog で接続拒否・KILL で再起動）。stripped の
  `sample` をシンボル付きの同じコミット（`d851f0d`）の release と命令列で突き合わせると、
  メインスレッドは IPC 受信ループ → `prepare_offload` → `collect_worker_status_ctx` →
  `has_running_children` → `process_parent_map` → `capture_process_table` →
  `Command::output()`（`ps -axo pid=,ppid=,command=`）→ `read_output` → `poll(-1)` で止まっていた
  （= #1968 が外した経路。本番の版は #1976 の着地の 16 分前）。`output()` は子が終わらないと
  返らないうえ、macOS の std はパイプを `pipe()` → `set_cloexec` の 2 手で作るので、別スレッドが
  同時に起こした長生きの子（器のサーバー・ペインのシェル）へ書き手が漏れると**子が終わっても**
  EOF が来ない（#1768 で同じ穴を実測。CPU 0% のまま止まる形と合う）。直し方 =
  ①親子表は macOS で libproc（`ports::process_table` = `proc_listpids` + `PROC_PIDT_SHORTBSDINFO` +
  `KERN_PROCARGS2`。子プロセスもパイプも無い。`PROC_PIDTBSDINFO` は root のプロセスで失敗するので
  使わない。argv は生のまま返すので、`ps` が表記し直す印字できない文字（改行 → `\012` 等）を含む
  argv だけは表記が違う = #2193）、libproc の無い unix の `ps` は上限つき ②器への問い合わせ（`tmux::run_tmux` /
  `run_tmux_at` / `session_alive` / `paste_text` / backend の `pane_pids*` / `capture_history_joined` /
  `scroll_probe` / `agents::tmux_pane_pids`）は `probe::command_output_with_timeout`
  （`TMUX_QUERY_TIMEOUT` = 5 秒。実測 0.01 秒未満）を通す。`claude agents --json` の走査
  （`run_claude_agents_json_live`。スマホの一覧 `RemoteAgents`・セッション再起動の計画から同期の
  dispatch でも届く）も同じ口で probe の既定（15 秒）③上限つきの待ちは、子が終わったあと
  パイプの読み切りを 2 秒で頭打ちにし（漏れた書き手で止まらない）、打ち切った子を同期に `wait`
  しない（`reap_in_background`。カーネルの中で止まった子は SIGKILL でも出てくるまで終わらない）
  ④`tako list` の器の採り直し（`list-windows -a`）は `prepare_offload` が `OffloadJob::List` で
  background へ出し、UI スレッドは判断（`backend_windows_fetch_plan`）と反映
  （`apply_backend_windows_fetch`）と応答の組み立てだけを行う（読み取りなので強制描画もしない =
  `OffloadContinuation::changes_layout`）。番犬
  `crates/tako-control/tests/issue1979_ui_thread_unbounded_wait_watchdog.rs`（注入 7 通りを
  file:line で名指し）、A/B は同一バイナリの `TAKO_1979_LEGACY=1`（親子表・器の問い合わせ・
  `tako list` の同期の採り直し・再描画の上限。`claude agents` の上限は戻さない）。型の再現は
  GUI 無しの `crates/tako-control/tests/issue1979_unbounded_wait_injection.rs`（孫がパイプを握る
  偽の `ps` / tmux を本番ハングと同じ関数へ当て、修正前の腕は返らない・後は返る）、UI スレッドの
  経路そのものは隔離 GUI の `scripts/test-ui-thread-wait-1979.sh`。
  このとき同期のまま残った子プロセスの待ち（`RemoteAgents` / `resolve_caller_pane` / spawn /
  セッション再起動の計画 / `TmuxList`）は #1984 で background へ出した（次の項）
- **UI スレッドの同期の dispatch の子プロセス待ちの残りは「先取り」で background へ**（#1984）:
  #1979 で上限つきにはなったが、同期の dispatch のまま上限（器 5 秒・CLI 15 秒）まで止まりえた経路と、
  上限の無い待ち（spawn / handoff の CLI の所在確認 = `agent_cli::preflight` → `exe::find` の
  ログインシェル `command -v`。tako の実行ファイルの解決 `resolve_tako_binary` も安定版が無ければ同じ）を
  外した。①スマホの一覧（`RemoteAgents`）は workspace に触らないので `OffloadJob::RemoteAgents` で
  background から応答 ②tmux 一覧（`TmuxList`）は対応表（`collect_tmux_context` = メモリ）だけ UI
  スレッドで写して `OffloadJob::TmuxList`（組み立ては `fetch_tmux_sessions(ctx, socket)` の 1 実装を
  2 秒 tick と共有）。右パネルの切替時の取り直し（`refresh_tmux_data`）は dispatch の内側なので
  依頼の印（`tmux_refresh_pending`）だけ立て、`after_dispatch` が `spawn_tmux_refresh` で background へ
  出す（世代番号で古い結果の上書きを防ぐ）③呼び出し元の pid 祖先辿り（self / adopt / guide / handoff /
  spawn）・CLI の所在確認・tako の実行ファイル・セッション再起動の計画の走査（`SessionRestart` /
  `StaleBinary restart`）は**先取り**: `prepare_offload` が `probe_needs`（UI スレッド・メモリだけ）で
  要る答え（`ProbeNeeds`）を決め、`OffloadJob::Probe` の background が `ProbeNeeds::fill` で埋め、
  着地（`OffloadContinuation::Probed`）は `with_ui_probes` の内側で**同じ dispatch** を走らせる。
  dispatch の中の子プロセスの口は読む側の関数（`caller_pane_by_pid` / `agent_preflight` / `tako_binary` /
  `restart_scan`）だけが呼び、内側では先取りの答えだけを読む（答えが無ければ待たない側へ倒れる =
  pid では解けない扱い・CLI の所在確認は断る・PATH の問い合わせを飛ばす・走査は空）。外側（テスト・直呼び）は
  従来どおりその場で問い合わせる。handoff は「呼び出し元が決まる → 後任の agent が決まる」の 2 段なので、
  着地（`land_offload`）が答えの不足を見たらもう一巡 background へ出す（`OffloadLanding::Again`。
  最大 3 巡。受け口と GUI のボタンは `drive_offload` の 1 実装でこれを回す）。GUI の再起動のボタン 2 つ
  （会話を引き継いだ再起動・stale の張り直し）も `dispatch_off_ui` で同じ経路を通る。
  `sleep_guard::check_qos`（本体は #2857 から境界の `platform::power::check_qos`）の `ps` は `probe::output_with_timeout`（5 秒）へ（呼び出し元は自分のテストだけで
  UI スレッドからは届かないが、上限なしの型を残さない）。番犬
  `crates/tako-control/tests/issue1984_ui_thread_offload_watchdog.rs`（注入 10 通りを file:line で名指し）、
  A/B は同一バイナリの `TAKO_1984_LEGACY=1`（全部を UI スレッドの同期の dispatch へ戻す）。
  実経路は隔離 GUI の `scripts/test-ui-thread-offload-1984.sh`（武装中は戻らない偽の `SHELL` / tmux の
  最中に別の要求 `tako theme` を測る。2026-10-11 の実測: 修正後は①〜⑥すべて 0.03〜0.05 秒・
  メインスレッドに子プロセス待ちなし / 修正前は 4.03 秒〜8 秒で打ち切り・メインスレッドに
  `resolve_caller_pane` → `caller_pane_by_pid`、`dispatch_orchestrator_spawn` → `preflight` → `locate` 等）。
  同じ型の残り（`GitResolveAgent` / `StaleBinary status` / tmux の書き込み系）と所在確認の上限は #1989（次の項）
- **同じ型の残りと agent CLI の所在確認の上限**（#1989）: ①コンフリクト解消エージェント（`GitResolveAgent`）は
  `git rev-parse` / `git status` / `git name-rev`（`tako_core::git` の上限なしの `Command::output()`）と CLI の
  所在確認を先取りへ（読む側 `git_conflict_for`）②`StaleBinary status` はペインの role と器の名前だけ UI スレッドで
  写し（`collect_stale_status_ctx`）、器の走査・`claude` の所在と版の確認は `OffloadJob::StaleStatus` の background
  ③tmux の書き込み系: `TmuxKill` / `TmuxResize` は host に触らないので `OffloadJob::TmuxWrite` でそのまま background
  から応答、`TmuxSelectWindow` は対象の解決（メモリ）だけ UI スレッド、`TmuxOpen` は socket の解決・存在確認・
  元セッションのグループを分割の前にまとめて先取り（読む側 `tmux_open_lookup`）、`TmuxCleanup` は host の
  `TmuxHost::tmux_cleanup_job` が守るセッション（workspace の器・退避ペイン・取り込みビュー）だけを UI スレッドで集め、
  器の一覧と kill は `OrphanCleanupPlan::run` / `cleanup_tmux_servers_default` を background で（テスト用ホストは
  切り出さない = 上書きした `cleanup_*` を同期の腕で通る）④`agent_cli::locate` は上限つきの
  `exe::find_with_timeout`（probe の既定 15 秒・`TAKO_SETUP_PROBE_TIMEOUT_SECS`）で、打ち切ったら置き場所だけを見て
  （`setup_bootstrap::installed_launcher_for` = 子プロセスなし。`resolve_binary_for` は先頭で上限なしの
  `exe::find` をもう一度起こすので使わない）無ければ `AgentCliProblem::LookupTimedOut`（「無い」ではなく
  「確かめられなかった」+ 起動ファイルの確認・上限の延ばし方）⑤GUI のボタン（右パネルの window 行・復元・
  git パネルの解消エージェント・tmux セッションの D&D・kill の確認）も `dispatch_off_ui`。番犬は #1984 と同じ
  `issue1984_ui_thread_offload_watchdog.rs`（注入 17 通り）、A/B は `TAKO_1989_LEGACY=1`、実経路は
  `scripts/test-ui-thread-offload-1989.sh`（2026-10-11: 修正後は ⑦〜⑬ の別の要求 0.03〜0.05 秒・⑭ の spawn は
  上限 2 秒で 2.07 秒に理由つきで返る / 修正前は 4.0 秒〜打ち切り・⑭ は返らない）。
  このとき残った git の書き込み系と起動時の orphan の一括回収は #1991（次の項）
- **git の書き込み系と起動時の orphan の後片付け**（#1991）: ①`GitCommit` / `GitPull` / `GitPush` / `GitStage` /
  `GitUnstage` / `GitCheckout` / `GitBranchCreate` / `GitMerge` / `GitMergeAbort` / `GitConflicts` は
  `prepare_offload` が `OffloadJob::GitWrite` にする（GitLog / GitDiff と同じ形: UI スレッドで写すのはペインの cwd
  = `git_pane_cwd` のキャッシュ済みの値だけ。`git rev-parse` と本体は background で、workspace に触らないので
  そのまま応答する）。本体は同期の腕（テスト・直呼び・A/B）と同じ `git_write_reply` の 1 実装。`tako_core::git` の
  待ちは上限なしのまま（pre-push フックや大きな push を途中で殺さない）で、UI スレッドから外すことで止まらなくした。
  **同じリポジトリへの書き込みは background でも 1 本ずつ**（`git_write_turn`。修正前は UI スレッドの直列が担って
  いた順序で、AI が並べて投げた `stage` 2 本が `index.lock` を取り合わない）。札はリポジトリごとなので応答しない
  push が別のリポジトリの書き込みを止めることはない（conflicts は読むだけなので札を取らない）
  ②起動時の orphan の一括回収（FR-2.16.11）は計画（守るセッションの収集 = `orphan_cleanup_plan`。メモリと
  sysctl だけ）まで UI スレッドで、器の一覧と kill（孤児 1 つにつき上限 5 秒）は background。計画の後に立った
  セッションは起動時の猶予（直近 1 時間のアクティビティ）で必ず外れるので巻き込まない。結果の 1 行は
  background から persist.log へ（`log_startup_cleanup`）③起動時の自動復帰（#191）は workspace を変える（タブと
  ペインを作って器へ繋ぐ）ので UI スレッドのまま残し、その中の tmux の 3 口（`session_cwd` / `session_env` /
  `set_session_env`。修正前は素の `output()` / `status()` = 上限なし）を上限つきの `tmux::run_tmux` へ寄せた。
  番犬は #1984 と同じ `issue1984_ui_thread_offload_watchdog.rs`（#1991 の注入 8 通り・計 25）、A/B は
  `TAKO_1991_LEGACY=1`（git の書き込み系と起動時の回収を UI スレッドで待つ）、実経路は
  `scripts/test-ui-thread-offload-1991.sh`（武装中は戻らない偽の git = `TAKO_GIT_BIN` / `show-environment` だけ
  戻らない偽の tmux。2026-10-12 の実測: 修正後は G1〜G10 の最中の別の要求 0.03〜0.06 秒・メインスレッドに
  子プロセス待ちなし・応答の形と実体（ステージ・コミット・ブランチ）は従来どおり、R は返らない
  `show-environment` 2 本があっても 11.4 秒で起動 / 修正前は G1〜G10 すべて 8 秒で打ち切り・メインスレッドに
  `git_write_reply` → `tako_core::git::repo_root`、R は武装を解くまで 600 秒起動しない）。
  **起動時の回収は他の tako-app が 1 つでも生きていれば見送る**（#1187 の Startup の規則）ので、本番 GUI が動いている
  機の隔離 GUI では器まで届かず、この経路の注入 A/B は実経路では打てない（番犬の注入でだけ縛る）
- **プレビューの変更履歴を開く切替**（#2014）: CLI `tako preview-changelog on` / MCP `tako_preview_changelog` /
  GUI の「履歴」ボタンは `git rev-parse --show-toplevel` と `git log --follow` を UI スレッドで上限なしに待っていた。
  `prepare_offload` が開く切替（`enabled: Some(true)` かつ `expand` なし）を `OffloadJob::PreviewChangelog` にし、
  UI スレッドの準備（`preview_changelog_prepare`）はプレビューのパス（キャッシュ済みの値）だけを写す。background の
  本体（`PreviewChangelogJob::run`）は `tako_core::git::file_history` の 1 実装で、2 段を合わせて上限つき（既定 30 秒・
  `TAKO_CHANGELOG_GIT_TIMEOUT_SECS`。0 / 不正は既定 = 外せない。根拠は Homebrew 本体 53,069 コミットで最も遅い
  ファイルが 0.66 秒の約 45 倍）。置くのは UI スレッドの着地（`preview_changelog_land`）で、取っている間に
  ペインが閉じた・別のファイルへ切り替わったら置かずに理由を返す。上限に達したら状態を変えずに失敗として返す
  （git 管理外・git を起こせないは従来どおり空の履歴 =「git 管理外」）。host（`set_preview_changelog`）は渡された
  履歴を置くだけで git を起こさない。GUI のボタンは `dispatch_off_ui` を通り、取っている間の重ね押しは無視
  （`preview_changelog_pending`）、失敗は通知欄（`NoticeArm::Issue2014`）。閉じる・状態取得は同期の腕のまま
  （git を起こさない）。番犬は `issue1984_ui_thread_offload_watchdog.rs` の 13 節
  （注入 9 通り）、A/B は `TAKO_2014_LEGACY=1`（UI スレッドで上限なし）、実経路は
  `scripts/test-changelog-offload-2014.sh`（PATH の先頭の偽の git）と visual-test `changelog-offload`
- **プレビューの変更履歴の行の diff の展開**（#2150）: CLI `tako preview-changelog --expand <hash>` / MCP
  `tako_preview_changelog` の `expand` / GUI のコミット行のクリックは `git diff <hash>^..<hash>`（初期コミットは
  `git diff-tree --root -p`）を UI スレッドで上限なしに待っていた。`prepare_offload` が展開（`expand: Some`。
  畳んでいる行）を `OffloadJob::PreviewChangelogDiff` にし、UI スレッドの準備（`preview_changelog_diff_prepare`）は
  変更履歴を開いたときに取った値（リポジトリ・相対パス・完全なハッシュ = host の `changelog_diff_target`）だけを
  写す。background の本体（`PreviewChangelogDiffJob::run`）は `tako_core::git::commit_file_diff`（上限なしの
  `diff_file_commit` と同じ 2 段・同じ解析で、2 段を合わせて上限つき）を**変更履歴と同じ上限**（`changelog_timeout()`
  = 既定 30 秒・`TAKO_CHANGELOG_GIT_TIMEOUT_SECS`。実測: 5 万行の `dispatch.rs` の 1 コミットの diff が 0.05〜0.07 秒）
  で通す。置くのは UI スレッドの着地（`preview_changelog_diff_land`）で、取っている間にペインが閉じた・別のファイルへ
  切り替わった・変更履歴が閉じた・別のリポジトリ / パスの変更履歴へ入れ替わったら置かずに理由を返す（#2014 の
  「閉じた後に開いた結果が着地すると残る」型は、展開では閉じた変更履歴へ置かないので起きない。同じファイルの
  変更履歴を開き直しただけなら置く = 同じコミットの同じ diff。同じ行の展開が重なって着地しても同じ diff を置き直す
  だけ）。上限に達したら行を畳んだまま失敗として返す（2 段とも失敗・git を起こせないは従来どおり空の diff）。
  畳むのは状態を外すだけなので同期の腕。host（`set_changelog_diff`）は渡された diff を置く / 外すだけで git を
  起こさない。GUI のクリック（`toggle_changelog_diff`）は `dispatch_off_ui` を通り、取っている間の同じ行の
  重ね押しは無視（`preview_changelog_diff_pending`）、失敗は通知欄（`NoticeArm::Issue2150`）。上限なしの
  `diff_file_commit` は `tako git show --file`（既に background のジョブ）だけが使う。番犬は
  `issue1984_ui_thread_offload_watchdog.rs` の 14 節（注入 12 通り）、A/B は `TAKO_2150_LEGACY=1`（UI スレッドで
  上限なし）、実経路は `scripts/test-changelog-expand-2150.sh`（PATH の先頭の偽の git）と visual-test `changelog-expand`
- **包んだ口の見逃しを塞ぐ**（#2042）: 1〜14 節は UI スレッドの関数の窓の中の**直書き**だけを見ていたので、
  口を別名の関数で包むと見逃した（#2017 の `orchestrator self`）。番犬の 15 節は UI スレッドの入口
  （`UI_PATHS` の関数 + `prepare_offload` / `finish_offload`。同期の腕 `dispatch_stale_binary_status` は
  除く）から呼び出しを辿り（`tests/common/call_graph.rs`。tako-control と tako-core の `src` 全部 =
  約 300 ファイル・8,000 関数）、届いた関数の本体に子プロセスの口があれば、入口で次の段を呼んだ行を
  file:line で名指す。集約点の `dispatch` / `dispatch_inner` は辿らない（要求ごとに UI か background かが
  分かれる）。製品コードは変えていない（印を付けて回る方式は、包む関数すべてに印が要り付け忘れが穴になる）。
  見つけた既知の残り（返答の配送の master 起動の組み立て）は #2182 で直し、`GRAPH_KNOWN` は空
- **返答の配送で master を起こす組み立ても UI スレッドで待たない**（#2182）: タスクへの返答の ③ 運ぶ
  （`user_task_respond_deliver`。UI）は宛先を決めるだけで、起票 master が居なければ組み立て
  （`master_launch::plan` = CLI の所在確認のログインシェル `command -v`・上限 15 秒 + tako の実行ファイルの解決）を
  待たずに `UserTaskRespondStep::Launch` を返す。IPC の着地（`land_offload`）はもう一巡 background
  （`OffloadJob::UserTaskLaunch` → `plan_master_for_response`）へ出し、次の着地（`user_task_launch_land`。UI）で
  タブを作って起動コマンドと返答を流し、④ 記録する（background）へ進む。返答の札（`RespondTurn`）は
  組み立ての間もジョブが持ち回る（後ろの返答は background で番を待つ = UI は待たない）。着地では宛先を
  **決め直し**、組み立ての間に起票 master が現れていれば起こさずにそちらへ送る。右パネルの「返す」も同じ段を
  `background_executor()` で回す。もう一巡を出せない直の呼び手（`finish_offload`）は組み立てを待たずに配送の
  失敗として記録する（`Probed::Missing` と同じく待たない側へ倒す。製品の経路は通らない）。同期の腕（経路を
  省いた返答・直呼び）は組み立ても同じスレッドで順に通す。番犬は `issue1984_ui_thread_offload_watchdog.rs` の
  15 節（グラフ）+ 16 節（`job.run()` の形と tako-app）、A/B は `TAKO_2182_LEGACY=1`（UI スレッドで組む）、
  実経路は `scripts/test-respond-master-launch-2182.sh`（`$SHELL` を差し替えた戻らないログインシェル）と
  visual-test `tasks-launch-2182`（右パネルの「返す」の入口 `user_task_respond`）
- **remote の daemon の起動も UI スレッドで待たない**（#1555）: `spawn_daemon` は子の起動情報を最長 30 秒待ち、
  子は起動の途中で GUI の IPC へ probe（`AppConnection::new` → `List`）を送るので、UI スレッドの同期の dispatch
  （MCP `tako_remote_start` の IPC・設定画面の「開始」）で待つと子の読み取りの上限 10 秒まで待ち合っていた
  （本番の `dispatch:RemoteStart` 10.5 秒の正体）。`prepare_offload` の腕が host の仕事（`RemoteHost::remote_start_job`）を
  `OffloadJob::RemoteStart` へ包み、`run_reply` が background から応答する。設定画面は `remote_start_off_ui` で同じ
  準備 → background → `drive_offload` を通す。自動復帰とリモートパネルのボタンは元から `background_executor()`。
  番犬 `issue1555_remote_start_offload_watchdog.rs`、A/B は `TAKO_1555_LEGACY=1`、実経路は
  `scripts/test-remote-start-offload-1555.sh`（FR-6.22.5）
- **remote の daemon の停止と状態も UI スレッドで待たない**（#2630）: `daemon_stop` は daemon が畳み終わる（serve の解除を
  含む）のを最長数秒待って状態を読み直し、`daemon_status` は稼働中に 2 系統の同居の調査で tailscale の CLI を最大 3 本起こす
  （本番の `dispatch:RemoteStop` 247〜349ms）。`prepare_offload` の腕が host の仕事（`RemoteHost::remote_stop_job` /
  `remote_status_job`）を `OffloadJob::RemoteStop` / `OffloadJob::RemoteStatus` へ包み、`run_reply` が background から
  応答する（`force` の停止は同期の腕と同じく host を通らない `daemon_force_stop`）。設定画面は「停止」を `remote_stop_off_ui`、
  リモートタブの読み直しを `refresh_remote_status`（最後に頼んだ答えだけを映す）で同じ準備 → background → `drive_offload` へ通す。
  番犬 `issue2630_remote_stop_status_offload_watchdog.rs`、A/B は `TAKO_2630_LEGACY=1`、実経路は
  `scripts/test-remote-stop-status-offload-2630.sh`（FR-6.22.7）
- **選択肢ダイアログへの応答も UI スレッドで待たない**（#2639）: `respond_via` は番号キーの後に 400ms・Enter の後に 400ms の
  固定の待ちを挟んで画面を読み直す（本番の `dispatch:OrchestratorRespond` 401〜414ms はこの 1 回ぶん）。届き方の解決
  （`respond_access` = host のペインの `PaneAccess` か器越し。同期の腕と 1 実装）だけを UI スレッドで行い、`prepare_offload` が
  `OffloadJob::OrchestratorRespond` へ包んで `run_reply` が background から応答する（画面のグリッドは PTY の I/O スレッドが更新し、
  `PaneAccess` は `Send` = #813 の自動復帰と同じ形）。UI スレッドで 1 本ずつだった順序は錠 `RESPOND_SERIAL` で保つ。チャット表示の
  承認カード（`chat_respond`）も同じ準備 → background → `drive_offload` を通す。番犬 `issue2639_respond_offload_watchdog.rs`、
  A/B は `TAKO_2639_LEGACY=1`、実経路は `scripts/test-respond-offload-2639.sh`（FR-2.25.16）
- **spawn の記録・台帳・状態照会の読み書きも UI スレッドで待たない**（#2646）: 段 1 の内訳は spawn 52ms のうち 50ms が
  配置の後の記録と I/O（台帳 27ms・レジストリ 10ms・カタログ 5ms・MCP の構成 6ms・事前信頼 3ms）、台帳の list / stats / record が
  14 / 14 / 27ms（YAML の解釈と書き戻し）。台帳は `prepare_offload` → `OffloadJob::OrchestratorLedger`（同期の腕と同じ
  `dispatch_orchestrator_ledger`）。状態照会は UI でメモリだけの材料を写し（`worker_status_seed`。画面は `Send` な `PaneAccess`
  を写すだけ）、追跡キーの解決（`resolve_worker_query` = workers.yaml の読み）と画面の採取（`PaneAccess::lines_and_input`）を
  `WorkerStatusJob` が background で行う（worker 指定は解決の後に `OffloadContinuation::WorkerStatusSeed` → `OffloadLanding::Again`
  で写す一巡を挟む）。spawn は `spawn_place`（UI）→ `SpawnPlaced::record`（background）→ `spawn_launch`（UI）の 3 段で、
  先取りの着地 `land_probed` が `OffloadLanding::Settled` で記録の段を出す（受け口が PTY を立てて描いてから）。**起動を積むのは
  記録の後**（送達フローが到達を書くレジストリのエントリが先に在る = #790・事前信頼も起動より前）。同期の腕も同じ 3 段を同じ順に
  通す。番犬 `issue2646_orchestrator_offload_watchdog.rs`、A/B は `TAKO_2646_LEGACY=1`、注入は `TAKO_2646_INJECT_IO_MS`、実経路は
  `scripts/test-orchestrator-offload-2646.sh`（FR-2.26.8）
- **`orchestrator self` のファイルの読みも UI スレッドで待たない**（#3017）: 本番の perf.log（12/05 の約 9.3 時間）で
  `dispatch:OrchestratorSelf` が 866 回・中央値 67ms・90% 点 281ms・最大 646ms 専有し、その記録が perf.log の 95% を占めて
  約 7 時間で回転させていた（#2646 の対象外だった）。隔離 GUI の内訳（大きめの合成データ）では transcript の読み
  （`claude_ctx::resolve` = 所在の探索 + 末尾 1 MiB・usage 行が無ければ全走査）が 177〜220ms でほぼ全部、レジストリは中身が
  変わったときの解釈 10ms（同じ中身なら使い回しで 0ms）、引き継ぎファイルは数 ms、プロファイル・移行・画面は 0ms。
  self は写す段 `self_seed`（UI・メモリだけ = 呼び出し元のペイン・role・mod の報告の写し `ModSnapshot`・先取りした走査の答え・
  画面を読む手 `PaneAccess`・タブのペインの一覧 `tab_pane_ids`）と組む段 `SelfSeed::finish`（background = workers.yaml・transcript・
  プロファイル・引き継ぎファイル・画面の採取と応答の組み立て）に分け、先取りの要る self は着地 `land_probed` で写して
  `OffloadLanding::Again` → `OffloadJob::OrchestratorSelf`、要らない self（`caller_pid` を載せない MCP・`--pane` の名指し・
  器の無いペイン = 修正前は同期の腕）は先取りの腕が `self_prepare_unprobed` で写して出す。同期の腕も同じ 2 段を順に通す
  （応答は修正前と同じ）。background で並ぶ self が旧形式の運用メモを同時に移さないよう、`handoff_store::ensure_migrated` は
  読みから書き終わりまで錠の内側。番犬は `issue2646_orchestrator_offload_watchdog.rs` の 5 節、A/B は `TAKO_3017_LEGACY=1`、
  内訳は `TAKO_PERF_VERBOSE=1` の span 統計の `self:*`（background では `bg:self:*`）、実経路は
  `scripts/test-self-offload-3017.sh`（FR-2.26.10）
- **orchestrator の設定（projects / profiles / accounts）の読み書きも UI スレッドで待たない**（#3028）: 本番の perf.log
  （12/05 06:46Z〜21:20Z）で `dispatch:OrchestratorProjects` が 161 回（平均 41ms・最大 98ms。projects.yaml は 47 KB・93 件）
  専有していた（#2646 の対象外だった）。MCP の `tako_orchestrator_projects` / `profiles` / `accounts` は host に触らないので、
  `prepare_offload` が門つきの 1 つの腕で要求を写して `OffloadJob::OrchestratorConfig` にし、`run_reply` と同期の腕
  （`dispatch_inner`）は同じ `orchestrator_config_reply` で答える（読み取り・書き込み・断りの全 action）。書き込みはファイル
  ごとの錠（`config_io::lock_exclusive_typed` = flock / LockFileEx。スレッドをまたいでも 1 本ずつ）の下の read-modify-write
  なので、background で並んで走っても片方が消えない（CLI は手元で同じ関数を呼ぶので GUI と CLI の並びも同じ錠）。
  設定画面のプロファイルのタブは list / show / accounts / projects の 4 本を `load_profiles` の background
  （`load_profiles_snapshot` + `orchestrator_config_reply`）で読み、着地で種別・一覧・選択・詳細・選択肢を**まとめて**映す
  （待つ間は前の状態のまま = チップだけ新しくフォームは前のプロファイル、にならない。世代 `load_seq` が進んでいれば古い答えは
  捨てる。書き込みの後の読み直しは、着地を待っているチップ・種別の行き先 `pending` を引き継いで取り消さない）。
  書き込み（set / create / copy / delete）は UI スレッドの同期のまま（プロファイル 1 件の read-modify-write。続けて押した
  項目が押した順に当たる）で、set の応答（`show` と同じ形）を詳細へその場で映す（着地の前の次の操作が古い値から組まれない）。
  番犬は `issue2646_orchestrator_offload_watchdog.rs` の 6 節、A/B は `TAKO_3028_LEGACY=1`（設定画面も同じ門）、
  実経路は `scripts/test-orchestrator-config-offload-3028.sh`（visual-test の節 `profiles-3028` を含む。FR-2.26.11）
- **ペインの close の worker レジストリへの記録も UI スレッドで書かない**（#2657）: 明示 close の記録
  （`mark_closed_by_origin`）は workers.yaml を読んで YAML を解釈し、上限の無い flock を取り、書き出して世代バックアップを回し
  `sync_all`（macOS は F_FULLFSYNC）まで行う。#2618 の段 1 の実測では器の worker の close の専有の 9 割以上がこれで、裾は
  解釈 87.6ms・読み 30.5ms・fsync 21.3ms・別プロセスのロック 400ms で `dispatch:Close` 350ms。close（`Close` / たまり場の
  `BackgroundKill`）は UI の段（`close_place` = 守り・ツリーの close・リフロー・`detach_session`・引き継ぎの帳面。書く記録
  `CloseMark` を返すだけ）と記録の段（`CloseRecord::finish` = `CloseMark::write`）に分け、IPC の受け口は `prepare_offload` →
  `OffloadJob::ClosePlace`（何も待たずに着地へ）→ `land_offload` の UI の段 → `OffloadLanding::Settled` → background の
  `OffloadJob::CloseRecord` で**書き終わってから応答する**（close の応答の後に `workers` を読めば closed の順序は修正前と同じ）。
  UI スレッドに残る段も `dispatch:Close` のタグで測る。同期の呼び手（`TAKO_OFFLOAD=0`・直の呼び手）は同じ 2 段を同じ順に通す。
  GUI の × / ⌘W / タブ close / たまり場カード（`mark_worker_closed`）は `CloseMark::spawn`（背景のスレッド）で書き、
  `on_app_quit` の `flush_close_records`（上限 5 秒）が書き終わりを待つ。persist.log の「セッション kill」の行は kill の
  スレッドの先頭で書く（kill より前の順は保つ）。#641 の「入力」の記録（`counts_as_input`）は IPC の受信ループの準備より前の
  1 か所へ移した（準備 → 着地へ移った close が数え漏れない。同じく準備を通る `OrchestratorRespond` / `TmuxKill` / 器のペインの
  `PaneClick` も数えるようになった）。着地がアクティブウィンドウをまたいだら同期の腕と同じく OS ウィンドウを前面化する。
  番犬 `issue2657_close_offload_watchdog.rs`、A/B は `TAKO_2657_LEGACY=1`（門は `close_record::legacy()` の 1 か所）、注入は
  `TAKO_2657_INJECT_RECORD_MS`、実経路は `scripts/test-close-record-offload-2657.sh`（FR-2.26.9）
- **tako mod の報告・status・on / off・帯の切り替えも UI スレッドで画面を採らない・ui.json を読み書きしない**（#2663）:
  報告は claude のターンごとに全ペインから来る。以前は受け口が UI スレッドで帯の材料を組み、worker ごとの画面と自分の
  画面の末尾を端末のロックを取って採り、ui.json を 2〜3 回読んでいた（段 1 の注入で 31〜77ms がロック待ちに乗った）。
  報告は `accept_report`（UI = 受け付けと材料・`PaneAccess` の写し）→ `ReportJob::run`（background = 帯のトグルの
  取り込みと ui.json の読み・画面の採取・帯の組み立て）→ `claude_mod::land`（UI = `cards_place` / `chat_place` の写し）の
  3 段。並行する続きの着地の順で古い読みが残らないよう、ui.json の取り込みと読みは錠 `UI_READS` の内側で順に行って
  通し番号を振り、着地は番号の新しい読みだけを写す（`ModHub::copy_places`）。status は `status_seed`（UI = 行の材料と
  画面の手）→ `StatusCtx::with_screens`（背景 = 全ペインの採取。check-health も同じ）、on / off・帯は `action_prepare`（UI）→
  `ActionJob::run`（続き）。同期の腕も同じ段を同じ順に通す。番犬 `issue2663_mod_dispatch_offload_watchdog.rs`、A/B は
  `TAKO_2663_LEGACY=1`、注入は `TAKO_2663_INJECT_HOLD_MS`（PTY の読み手がロックを持ったまま止まる。検証プロセスだけ）、
  実経路は `scripts/test-mod-dispatch-offload-2663.sh`（FR-2.42.56）。`tako list` 自身も UI スレッドで各ペインの
  端末のロックを取る（スクロールの位置・alt screen の印）のは残っている
- **エージェント CLI の導入（`tako_setup_bootstrap`）とモデル一覧（`tako_setup_models`）も UI スレッドで待たない**（#2956）:
  状態の確かめは認証の問い合わせ（`claude auth status` ほか。上限 `auth_probe_timeout` = 既定 10 秒）とログインシェルの PATH の
  読み取り、`install` は公式インストーラ、モデル一覧は `codex debug models` / `agy models` を待つ。以前は `prepare_offload` の
  腕が無く、IPC の受け口が UI スレッドの同期の dispatch で待っていた（隔離 GUI の perf.log で `dispatch:SetupBootstrap` 3089ms =
  #2942 の上限 3 秒の注入・修正前の上限なしでは返らない CLI で無期限）。`SetupDeps`（#2433）と同じく、アプリの状態に依存しない
  ので要求だけを写して `OffloadJob::SetupBootstrap` / `OffloadJob::SetupModels` へ包み、`run_reply` が同期の腕と同じ
  `setup_bootstrap_reply` / `setup_models_reply` で background から応答する。UI スレッドで 1 本ずつだった書き込み（`dry_run` でない
  `install`・`path`・`undo-path`）の順序は錠 `SETUP_WRITE_SERIAL` で保つ（#2961 で setup-mcp・`tako setup` の実行と共有）。#1984 の番犬は集約点の `dispatch` を辿らない
  ので、番犬 `issue2956_setup_dispatch_offload_watchdog.rs` が `dispatch_inner` の腕のうち `prepare_offload` が出さない要求の腕を
  入口に呼び出しを辿り、#1984 の葉（`RAW` + `GRAPH_LEAVES` を本文から読む）へ届く行を file:line で名指す（今ある残りは理由つきで
  `KNOWN`）。A/B は `TAKO_2956_LEGACY=1`（UI スレッドで同期に答える）
- **setup-mcp・`tako setup` の実行・設定共有も UI スレッドで待たない**（#2961）: #2956 の番犬が洗い出した同期の腕の残りのうち
  `SetupMcp`（`claude mcp add` ほか）・`SetupRun`（子の `tako setup`）・`ConfigShare`（git）を `prepare_offload` → `OffloadJob::SetupMcp` /
  `SetupRun` / `ConfigShare` へ出し、`run_reply` と同期の腕が同じ `setup_mcp_reply` / `setup_run_reply` / `config_share_reply` で答える。
  UI スレッドで写すのは setup-mcp の project スコープのペインの cwd だけ（`setup_mcp_prepare`）。書き込みは錠で 1 本ずつ（setup 系は
  `SETUP_WRITE_SERIAL` を bootstrap の書き込みと共有・config share は `CONFIG_SHARE_WRITE_SERIAL`）。設定画面の「MCP 登録」も同じ 3 段。
  A/B は `TAKO_2961_LEGACY=1`（門は `sync_arm_offload_legacy()` の 1 か所）、実経路は `scripts/test-sync-arm-offload-2961.sh`（FR-2.14.26）
- **リモートのセットアップ・スクロールバック・SSH ペインの ssh の解決も UI スレッドで待たない**（#2961 の 2 本目）: `RemoteSetup`（tailscale の CLI）は
  `OffloadJob::RemoteSetup`、`RemoteScrollback` は器のセッション名だけ UI で解いて `OffloadJob::RemoteScrollback`（器の `capture-pane`）。
  `OpenRemote` はペインを作るので同期の腕のまま、ssh の実体（ログインシェルの `command -v ssh`）だけを #1984 の先取り
  （`ProbeNeeds::ssh_bin`）で background に済ませ、`remote_ssh_argv_probed` が答えで argv を組む（`remote_ssh_argv_with` = 実体を引数で受ける
  本体・tako-core の `ssh_pane_argv_using`）。メソッド呼び出し越しの採取は番犬の葉 `METHOD_LEAVES`（`.capture_scrollback(`）で見る（FR-2.14.27）
- **リモートフォルダの操作も UI スレッドで ssh / sftp を待たない**（#2961 の 3 本目）: `prepare_offload` の腕が `remote_folder_prepare` で
  action ごとに段を分ける（`open` / `ls` / `open-file` / `push` / `list` = background の `remote_folder_run`、`open` / `open-file` は
  着地でツリー・プレビューへ、`close` は着地でフォルダを外してから ControlMaster の後始末を background = `Settled`、`ssh-pane` は ssh の
  実体の先取り、`auto` / `pending` は同期の腕）。背景の本体はメソッドではなく関数にしてある（番犬の呼び出しのグラフが同期の腕から
  辿れるように）。UI スレッドで回る段は #1984 の番犬の `UI_PATHS` が見る（FR-2.14.28）
- **スリープ防止の蓋閉じの準備・片付けと stale の着地も UI スレッドで待たない**（#2961 の 4 本目・#2966）: `SleepGuard` の外部プロセスを
  待つ 3 つの action は `OffloadJob::SleepGuardOs`（background = sudoers の osascript / `open`、着地 = 設定の書き込みと応答）。
  tako-app の `apply_stale_binary_scan` が読んでいた起動時のバイナリの版は背景の走査が読んで運ぶ（`StaleScanResult::running_version`）。
  #2961 の番犬の `KNOWN` は空になった。グラフの外の tako-app の着地は番犬の `TAKO_APP_UI_LANDINGS` が本文で見る。
  状態の照会は今の claude の版を覚えから使う（#2966。`stale_status_versions`）（FR-2.14.29）
- **会話ログの末尾（`tako_remote_messages`）も UI スレッドで会話ファイルを読まない**（#3032）: `RemoteMessages` は会話の所在の走査
  （設定 dir ごとの `projects/` の `read_dir`）と、会話ファイルの全行の読み + 全行の JSON の解析（`normalize_lines`）を行う。準備の段
  （UI）は要求の値（`session_id` / `tail`）だけを写して `OffloadJob::RemoteMessages` を作り、`run_reply` と同期の腕が同じ
  `remote_messages_reply` で答える（応答の JSON と日英の断りは修正前とバイト一致。断りの言語は全体の設定なのでどのスレッドで組んでも同じ）。
  スマホ（remote daemon）の `/api/sessions/<id>/messages` は daemon のプロセスで同じ `read_messages_typed` を呼ぶので元から GUI を止めない。
  読みそのものを末尾だけにしたのは #3042（次の項）。A/B は `TAKO_3032_LEGACY=1`（門は `remote_messages_offload_legacy()` の 1 か所）・番犬
  `issue3032_remote_messages_offload_watchdog`（#2956 の葉は外部プロセスだけなので、この要求に絞ってファイルの読みを葉にする）・
  実経路 `scripts/test-remote-messages-offload-3032.sh`（FR-2.14.34）
- **会話ログの末尾は、応答が全行の読みとバイト一致する形で末尾の窓だけを解析する**（#3042）: MCP `tako_remote_messages`・スマホ・
  CLI `tako remote messages`・GUI モードのチャットは `transcript::read_messages_typed` / `read_messages_at` から 1 実装
  `transcript_tail::read_tail` を通る。正規化は `LineEvent`（1 行 → 1 手。純関数 `line_event`）と `Fold`（状態 = 末尾 `tail` 件と
  直前の requestId）に分けてあり、全行の読み（`normalize_lines`）も末尾の窓も同じ `Fold::apply` を通る。窓を使ってよい条件
  （`transcript_tail` のモジュールの説明に根拠）: 窓の先頭で全行の畳み込みの状態を「何でもありうる」として、必ず積む手だけを数える
  抽象の畳み込み（`find_cut`）が enqueue の後に `tail` 回数えた点 → そこから最初に必ず積む手 `c` → `e[c..]` を空の状態から畳んで
  `tail` 回以上積めた、のとき全行の畳み込みと結果が同じ（窓より前のエントリが `out` に残らず、送信待ちの印も無く、`c` の後は
  `last_request_id` と末尾のエントリが揃う）。窓より前は読まない（#3050 から全行の読みも UTF-8 でない行で打ち切らない。次の項）。
  窓は 256 KiB から倍々・上限 32 MiB。決まらなければ窓より前だけを流し読みして解析済みの手へつなぐ（解析は全体で 1 回ぶん）。
  実測（100 MB・末尾 30 件）は debug の CLI 2526ms → 68ms・release 410ms → 51ms・MCP（隔離 GUI・debug）2483ms → 78ms。
  #3042 の時点で大きな会話に残っていた費用（窓より前の UTF-8 の検査。release・345 MB で約 145ms）は #3050 で無くなった（159ms → 13ms）。
  A/B は `TAKO_3042_LEGACY=1`（検証プロセスの内側でだけ読む）・番犬 `issue3042_transcript_tail_read_watchdog`・
  実経路と計測 `scripts/test-transcript-tail-3042.sh`（FR-2.14.36）
- **会話ログの行の読み方は 1 実装で、UTF-8 でない行で読みを打ち切らない**（#3050）: 会話ログ（claude の transcript・codex の rollout・
  agy の会話ログ）を読む所はすべて `transcript_lines` を通る（`lines(reader)` = 行の並び・`read_to_string` / `read_bytes` = ファイル全体・
  `decode_line` = 読み位置を自分で数える走査用）。行は改行のバイトで区切り、改行で終わる行は改行と直前の `\r` を 1 つ落とし
  （`BufRead::lines` と同じ切り方）、UTF-8 でないバイトは U+FFFD へ直す。読みの失敗でだけ止まる（`Lines::stopped`）。JSON として
  読めない行はその行だけ飛ばす（呼び手の解析のまま）。位置で切る読み（peer 送達の確認）はバイトで切ってから直す。修正前の
  `lines().map_while(Result::ok)` / `read_line` / `std::fs::read_to_string` は壊れた行より後ろを見ず（公式リンクの走査は読み位置が
  壊れた行の頭に止まり続けた）、末尾読みは打ち切りを再現するため窓より前を UTF-8 として検査していた。A/B は `TAKO_3050_LEGACY=1`
  （門は `transcript_lines::issue3050_legacy()` の 1 か所。末尾読みは全行の読みで答える）・番犬 `issue3050_transcript_line_read_watchdog`
  （読み手 12 か所の本体が 1 実装を通る・打ち切る形を持たない）・実経路と計測 `scripts/test-transcript-nonutf8-3050.sh`（FR-2.14.38）
- **MCP の登録とリモートフォルダの外部コマンドは上限つきで待つ**（#2967 / #2973）: #2961 で UI スレッドからは出したが、background の待ち自体に上限が無かった（返らない CLI で応答と setup の書き込みの錠が止まる）。エージェント CLI の書き込み（`claude mcp remove` / `add`・`codex mcp list` / `add`・`agy mcp add`）は門番 `agent_probe::command_with_timeout`（組み立て済みの `Command` = cwd を持てる・名札を呼び手が決める = 実体のパスを載せない。上限 `probe_timeout`・孫まで止める）、ssh / sftp は `remote_fs::spawn_capture` が `probe::wait_with_timeout` で待つ（上限は `remote_timeout` 30 秒・`ssh -O` 5 秒・転送は大きさから）。打ち切りは `SetupRefusal::ClaudeMcpTimedOut` / `AgentMcpError::TimedOut` / `RemoteErrorKind::NoResponse` で理由と次の一手を返す。番犬 `issue2967_unbounded_cli_wait_watchdog.rs` が入口から辿って上限なしの `.output()` / `.wait_with_output()` を名指す（FR-2.14.30）
- **リモートフォルダの自動復帰の見張りも UI スレッドで ssh を待たない**（#2976）: 定期の tick の `drive_remote_recovery` は積み込みだけ（判定の最中の印の無いホストを選び、ホストごとの背景の仕事を切り離して投げる）。生死の判定 `remote_fs::liveness`（ログインシェルで ssh を引き `ssh -O check`）は背景の `judge_remote_host`、着地 `land_remote_liveness` が修正前と同じ判断の 1 実装 `advance_recovery` で進める。同じホストの判定は重ねない。tako-app の着地なので番犬 #2956 の `TAKO_APP_UI_LANDINGS` が本文で見る（FR-2.14.31）
- **SSH 先へ送れなかった保存（退避）の後始末は、札を持っている間に `remote_fs` の 1 か所で済ませる**（#3191）: 保存は全部
  `PushTicket::save`（番を待つ → `save_file_against` → 書けたら `settle_pending_after_save`・書けなければ `stash_pending`。どれも本文の元で決める = 次の項）を通る
  （GUI の ⌘S = `push_preview_remote_async`・CLI / MCP / スマホ = `RemotePreviewPush::run`。UI スレッドの同期の腕だけは番を待たない
  `save_without_turn`）。UI の着地は退避に触らない: 札を落とした後に退避すると、先に失敗した古い保存の着地が、後から成功した
  新しい保存の後に古い退避を作る。新旧は `order`（本文を写した順 = UNIX ナノ秒・プロセス内で単調）で比べる（札の `seq` は行列が
  空になると 0 へ戻るので使えない。無い退避は `.body` の更新時刻）。送り直しも同じ札を取り、**番が来てから**退避を読み、SSH 先を
  退避の `base` と比べる（人の `push_pending` / 復帰の `resend_pending`）。書こうとしている中身がもう載っていれば競合にしない
  （置き換えた直後に切れた保存）。いちど競合になった退避は、復帰では送らず人の `push` を待つ（中身の比べだけだと、相手が元へ
  戻したときに「変わっていない」に見える）。番犬 `issue3191_pending_settle_watchdog`・実経路 `tests/issue3191_stale_pending.rs`（偽の
  ssh / sftp・プロセスをまたぐ）（FR-3.24.2 / FR-3.24.4）
- **保存の判定は「編集中の本文が SSH 先のどの版の続きか」で決める**（`remote_fs::BodyBasis`。#3198）: 基準（`.tako-base`）は写しと
  並ぶ 1 つなので、それと比べると、送り直しや別のペインの保存で基準が進んだ後の古い本文が「一致」に見え、SSH 先の新しい中身を
  黙って消す。元は `TextBuffer` が持ち（`follow_remote` で SSH 先を追い始め、写しの中身を取り込む `take_in` のたびに写しの元を
  写し取る）、札 `push_ticket(&BodyBasis, bytes)` は元を渡さないと取れない。中身は `base`（元にした版）と `since`（その後この本文が
  保存した中身）で、SSH 先がどれかと同じなら書いてよい。`since` も見るのは、切れている間の保存が自動で送り直された後の続きの保存を
  競合にしないため。書けたら `since` のそこまでを捨てる。元の分からない本文（基準が無い・外のアプリが写しを書き換えた）は競合の側へ
  倒す。**片付けてよい退避は中身が `since` にあるものだけ**で、別の本文から出た退避は隣に並べる（1 件目 `<id>`・2 件目以降
  `<id>-<順番>`。1 件ずつのファイルの形は変えていないので移行は無い）。`.tako-base` は「写しにいま載っている中身の元」
  （起動し直した後に本文の元を組み直す材料）で、書けた中身が写しに載っている続きのときだけ進める。取得（`fetch_file`）は一時
  ファイルへ落としてから、写しにだけ残る編集を退避（`PENDING_UNSENT`）→ 写し → 基準の順に置き換える（退避できなければ置き換えない）。
  手の `push` の結果は着地 `remote_folder_pushed_land` が `ControlHost::note_pending_pushed` で開いているペインの表示へ反映する。
  番犬 `issue3198_body_basis_watchdog`・実経路 `tests/issue3198_stale_body.rs`（偽の ssh / sftp・プロセスをまたぐ）と
  `scripts/test-stale-body-save-3198.sh`（隔離 GUI 2 つ・再起動を挟む）・A/B `TAKO_3198_LEGACY=1`（検証プロセスだけ）
  （FR-3.24.2 / FR-3.24.4）
- **GUI の明示の保存は `save_preview_from_gui(<ペイン>, <上書きか>, cx)` の 1 実装**（#3189）: ⌘S（`save_focused_preview` =
  フォーカスのあるペインを渡すだけ）・見出しの「保存」ボタン（**押したペイン**を渡す）・競合の帯の「上書き保存」
  （`force`）が全部ここを通り、保存時整形（上書きでは挟まない）→ 手元の写しへの保存（`save_preview_local`）→ SSH 先への
  書き戻し（`push_preview_remote_async`）の順に進む。`save_preview_local` は「保存しました」を出して未保存の印も消すので、
  ハンドラから直接呼ぶと SSH 先へ何も送らずに保存できたように見える（修正前のボタン。退避にも載らない）。呼んでよいのは
  この 1 実装・自動保存（`run_autosave`）・CLI / MCP の保存の 2 つの腕だけで、どれも同じ関数の中で書き戻しへ渡す。
  番犬 `issue3189_gui_save_watchdog`・実経路 `scripts/test-remote-save-button-3189.sh`（隔離 GUI・偽の ssh / sftp・
  実マウス）・A/B `TAKO_3189_LEGACY=1`（検証プロセスだけ）（FR-3.24.2 / FR-3.33）
- **「SSH 先のどのファイルか」の印は、ペインが映しているパスから決め直す**（#3205）: プレビューが映すのは手元の写しなので、
  写しのパス → SSH 先の表 `remote_fs::RemoteCopies` を持ち（覚えるのは印を付ける口 `set_preview_remote_origin` だけ）、中身を
  差し替える `set_preview` が最後に `settle_remote_origin` を呼ぶ。写しでなければ印・読み取り専用・書き戻しの状態を外し、
  写しなら付ける（ジャンプ履歴の戻る / 進むは写しのパスを `OpenFile` で開くだけなので、消すだけの作りだと保存が手元の写しで
  終わる）。同じ SSH 先のままなら書き戻しの状態に触らない。`previews` へ中身を入れるほかの口は同じパスの描き直し・読み直しと
  起動時の復元だけ。書き戻しの途中の 2 回目の保存（`remote_push_again`）は、ペインの番号ではなく写し終えた押し出し
  （`RemotePreviewPush` = 中身・宛先・札）を持つので、差し替わっても保存した中身が元の SSH 先へ届く。**ペインを閉じても
  捨てない**（`drop_preview_pane_state` は触らない。1 回目の着地が拾って送り、送れなければ退避と通知欄に残る。捨てると
  「保存しました」と言った中身がどこにも残らない）。前の起動の退避を送り直している
  間に入った保存（#3200 の `land_stale_resend`）も同じで、送り直しが失敗したらそのまま送り、届いていたら（元が古いので送ると
  いま送った版を消す）競合として退避に残す（`PushTicket::stash`。接続が戻っても自動では送らない）。触ってよいのは入れる・
  着地で拾う・流す関数だけ。背景の書き戻し
  （`start_remote_push`）の着地は CLI / MCP と同じ `land_preview_push` で、ペインが同じ SSH 先を映していなければ反映しない
  （失敗は通知欄へ）。表はプロセスの中だけなので、起動し直した後は写しの隣の記録から引く（次の項）。番犬 `issue3205_remote_origin_carryover_watchdog`・
  実経路 `scripts/test-remote-origin-carryover-3205.sh`（隔離 GUI 2 つ・偽の ssh / sftp）・A/B `TAKO_3205_LEGACY=1`
  （検証プロセスだけ）（FR-3.24.2）
- **再起動をまたぐ「SSH 先のどのファイルか」は、写しの隣の記録 `<写し>.tako-origin` が持つ**（#3208）: 写しの名前はパスの
  ハッシュなので、写しのパスだけからは SSH 先へ戻せない。`remote_fs::fetch_file` が基準（`.tako-base`）と並べて
  ホスト・パス・読み取り専用かを書き、`settle_remote_origin` は表（`RemoteCopies`）に無いパスで `origin_of_copy` を引く。
  レイアウトではなく写しの側に置くので、起動時の復元（たまり場・退避のタブを含む。`TakoApp::new` の復元のループの 1 か所）と、
  ジャンプ履歴・最近開いたファイル・`tako open <写し>`（どれも `set_preview`）が同じ判定で直る。記録は**そのまま信じない**:
  記録の（ホスト, パス）から組んだ写しのパスが映しているパスと一致したときだけ使い、壊れている・読めない・合わないなら
  `CopyOrigin::Unknown`。記録の無い写し（#3208 より前の版が開いた）は、開いている SSH 先のフォルダの直下にあると写しの
  パスで確かめられたときだけ決め、書けるかは保存のときの素性で見る（`save_file_against` は `force` でなければ、どこにも `w` の
  無いファイルを `PermissionDenied` で断る。`rename` はディレクトリに書ければ通ってしまう）。`Unknown` のペインは
  `preview_remote_unknown` に入り、編集の開始（`set_preview_editing_local`）と保存（`save_preview_local`）を断って、見出しと
  `preview.remote.state = "unknown"` で「開き直す」と言う。復元で読むのは小さなファイル 1 つで、SSH 先へは繋ぎに行かない。
  番犬 `issue3205_remote_origin_carryover_watchdog`（復元で印を付け忘れる・断りを外すと落ちる）・実経路
  `scripts/test-restored-remote-origin-3208.sh`（隔離 GUI 3 つ・再起動をまたぐ・前の版の写し）・A/B `TAKO_3208_LEGACY=1`
  （検証プロセスだけ）（FR-3.24.2）
- **残骸の掃除・設定の移行・ペインログの一覧と読みも UI スレッドでディスクを走査・削除しない**（#3029）: MCP `tako_test_residue` / `tako_migrate` と `tako logs list` / `show`（MCP `tako_logs` の list / read）は `prepare_offload` の腕（A/B の門 `disk_scan_offload_legacy`）が `OffloadJob::TestResidue` / `Migrate` / `LogsScan` にし、background が同期の腕と同じ `test_residue_reply` / `migrate_reply` / `logs_scan_reply` で答える。UI スレッドで写すのはログの読みのライブのペインの現行ファイルの名前だけ（`logs_scan_prepare`）。並ぶ掃除・移行は錠 `TEST_RESIDUE_SERIAL` / `MIGRATE_SERIAL` で 1 本ずつ（UI スレッドの直列と同じ結果）。番犬 #2956 の 5 節（`DISK_TARGETS`）が UI スレッドで回る段からディスクの走査・削除へ届く行を名指す（FR-2.14.35）
- **照会 1 回の中では `ps` / `tmux list-panes -a` を 1 回だけ起こす**（#1968）: 状態照会は
  `has_running_children` と claude / codex / agy の会話 ID 解決が**それぞれ** `ps` と
  `tmux list-panes -a` を起こしていた（報告 1 回で `ps` 3 本）。`agents::with_shared_scan` の
  内側では最初の採取を同じスレッドの後続へ渡す（スレッドローカル・照会をまたいで持ち越さない =
  時間で古くなる結果を返さない）。`run_reply` の WorkerStatus / Report と同期経路が包む
- **PATH の痩せた `.app` でログインシェルを毎回起こさない**（#1968）: stale binary 検知の
  `launcher_path` は 2 秒ごとに呼ばれ、PATH 走査が空振りすると保険の `exe::find("claude")`
  = ログインシェルの `command -v claude` へ落ちる。Dock / Finder 起動の `.app` は launchd の
  PATH なので**毎回**落ちていた（本番で 20 秒に約 6 本。隔離 GUI の A/B で worker の役割つきペインが
  あると 60 秒に 23 本 → 0 本）。`stale_binary::which_claude` は結果を覚える（見つかったパスは
  実行できる限り・10 分ごとに引き直す / 見つからない結果は 60 秒）
- **UI ストールの分類は「直前に終わった区間」で行う**（#1968）: 1 秒タイマーの監視ループ自身が
  UI スレッドで走るので、記録する時点で塞いでいた区間は**必ず終わっている**
  （`current_span_snapshot` は常に空）。旧実装はそのため tako 自身の専有まで
  「再開経路（タイマー / キュー）側の遅延」と分類していた。`perf_span` がトップレベル
  （ネストの外側）の区間を短い履歴へ残し、遅延の間に重なった分の合計が遅れの半分以上なら
  「tako の専有（最長の区間名）」と書く
- **UI ストールの窓は「タイマーの期限 → 記録」= 遅延の間だけ**（#2665）: 1 周の判定の正本は
  `diag::stall_line`（GUI の監視ループは呼ぶだけ）。`spans_overlapping_since(期限)` が期限より後ろへ
  はみ出した分だけを数える（期限より前に終わった区間はタイマーの再開を遅らせていない）。
  旧実装は窓を「1 秒 + 遅れ」= タイマーを掛けた時点まで遡り区間の全長を数えたので、期限より前に
  終わった 300ms の区間を「tako の専有」と名指していた（隔離 GUI の注入で 4/4）。半分に届かないときは
  `StallCause::Partial` = 内訳（区間・遅延の何 %）と残り（計測区間の外）を書く（騙らない・捨てない）。
  分類は型 `StallCause`（文は網羅 match の `text_in`。perf.log は日本語）。A/B は `TAKO_2665_LEGACY=1`、
  実経路の注入は `TAKO_2665_INJECT_FILE`（検証プロセスでだけ効く・`scripts/test-stall-window-2665.sh`）、番犬は
  `issue2665_stall_window_watchdog`
- **画面構成の変更（蓋の開閉・画面スリープでの macOS の画面再構成）を名指す**（#2666・境界 B33
  `tako-app::platform::display_reconfig`。診断専用）: GUI が起動時に 1 回 `CGDisplayRegisterReconfigurationCallback`
  を登録し、コールバックは begin / end の時刻を `diag::record_display_reconfig` へ畳むだけ（I/O しない）。
  `diag::stall_line` は遅延の間（期限 → 記録）に窓「begin → end + `RECONFIG_AFTER_GRACE`（2 秒）」が重なれば
  `StallCause::DisplayReconfig` =「画面構成の変更の処理中（OS / GPUI 側）」と名指す。猶予は本番の統合ログの実測
  （tako-app のメインスレッドが end のコールバックの時点の約 130ms 後から 1.4 秒塞がっていた）による。
  **名指す順**: 過負荷 > 継続中の区間 > 専有（区間が遅延の半分以上）> 画面構成の変更 > 内訳 / 計測区間の外。
  上の 3 つでも再構成が重なれば「画面構成の変更とも重なる」と併記し、区間が半分に届かなければ内訳を書いて
  残りを画面構成の変更と名指す。終わった再構成は監視スレッドが perf.log へ 1 回 1 行
  （begin → end・通知の数・変更の内容・コールバックがメインスレッドか）。end が来ないまま 10 秒で閉じる。
  macOS 以外は何もしない。A/B は `TAKO_2666_LEGACY=1`（登録しない・記録しない = #2665 の分類）、実経路は通知の合成
  `TAKO_2666_INJECT_FILE`（検証プロセスでだけ効く・本物のコールバックの関数を通る・
  `scripts/test-display-reconfig-2666.sh`）、番犬は `issue2666_display_reconfig_stall_watchdog`
- **画面構成の変更の近くで塞がったら、止まっている関数を名指す**（#2666 段 2・`stall_stack`・境界 B40
  `platform::main_stack`。診断専用）: 監視ループは `diag::arm_stall_timer` でタイマーの期限を監視スレッドへ見せる。
  監視スレッドは 50 ms ごとに「期限を 0.5 秒（`STALL_REPORT_OVER`）過ぎた」→「期限から今までに画面構成の変更が
  重なる」（分類と同じ `reconfig_overlapping_since`）の順に見て、そろったら主スレッドのスタックを 1 周に 1 枚、
  塞がりが終わるか 10 秒（`CAPTURE_MAX`）まで写し、**終わったら 1 行だけ**書く（場所ごとの枚数・期限からの遅れ・
  手前からの関数名）。塞がり 1 回につき 1 行・採取の間隔 2 秒・直近 24 時間で 10 回まで。採らなかった・採れなかった
  ときは理由の 1 行。遅れは `Instant`（スリープ中に進まない = 監視ループのタイマーと同じ時計）、間隔と 1 日の窓は
  `Stamp` で測る。
  **行に入るのは関数名・モジュールのファイル名・モジュールの頭からの距離・ビルドの印だけ**（パス・引数・番地・
  メモリの中身は書かず、原本も残さない）。配布物は strip 済みなので tako の関数は `tako-app+0x…` になる。行の末尾の
  「tako-app のビルド」が `dwarfdump --uuid <tako-app>` の先頭 8 桁と同じバイナリの距離で、名前は同じコミットを
  `CARGO_PROFILE_RELEASE_STRIP=none` でビルドして引く（距離は数百バイトずれるので、その番地の関数の命令の並びを
  `llvm-objdump -d` で突き合わせる）。
  `/usr/bin/sample` を使わないのは、起こしてから 1 枚目までが実測 0.16〜0.86 秒で、本番の塞がりの多くに間に合わない
  ため。実経路は `scripts/test-stall-stack-2666.sh`
- **`render` の頭から `present` の終わりまでを 1 区間として測る**（#2666 段 2・`diag::FrameClock`）: `render` の計測区間は
  要素の木を作るところまでで、レイアウト・塗り・`present`（GPUI が `next_drawable()` で描画の面を待つ所）は
  入っていない。`render` の頭で時刻を取り、`cx.defer`（GPUI は 1 回の更新の中で `draw` → `present` と進み、defer は
  その最後に走る）で終わりを取る。250 ms（`FRAME_REPORT_OVER`）以上のときだけ「描き終わりまで長い」の 1 行を書く。
  **計測区間（`perf_span`）には入れない** = UI ストールの分類が「tako の専有」と数える相手は変わらない（#2665）。
  `render` を通らないフレーム（`present` だけ）は映らない。CLI / MCP の応答の前に描く分（`window.draw` だけ。
  受信ループの分は同じ時刻に `ipc_frame` の専有の行が並ぶ）は `present` を含まず、その後の `present` だけの
  フレームで待った分もこの行には出ない（塞がりの最中のスタックで見る）。A/B は段 1 と同じ `TAKO_2666_LEGACY=1`
- **プロセス走査の共有と変化検出**（#772 / #779）: `agents::ProcessSnapshot` が tmux pane PID と
  `ps` の親子関係を 1 回ずつ採取し、stale binary と sleep guard が同一 tick で共有する。
  sleep guard の 2 秒 tick は assertion の評価頻度であって、tmux / ps の採取頻度ではない。
  走査対象（ペイン集合・器のセッション名 / PTY 直下の子 pid・role・OSC 133 状態）が変わったときと
  初回、取りこぼし回収の 60 秒ごとだけ再採取し、それ以外は前回の走査結果を
  sleep guard / GUI モード / close 確認で共有する。
  `while-agents-running` へ切り替えた tick は、古いキャッシュで assertion を決めず即再採取する
- **busy の数え上げは器あり / 器なしの二段構え**（#372。#728 / #976 と同じ形）:
  走査対象は**全ペイン**（`terminals`）で、器（tmux / psmux）があるペインは器のセッション名から
  `pane_pids_of` で起点を引き、器が無いペインは **PTY 直下の子 pid**（`TerminalSession::child_pid`）を
  起点にする。判定規則は 1 実装（`ProcessSnapshot::has_running_descendants` = 起点自身を除いた
  子孫が 1 つでも居るか）で、素のシェルだけのペインは busy に数えない。明示コマンドのペインも
  `/bin/sh -c` のラッパ（FR-2.5.14）が必ず 1 段入るので同じ規則で拾える（実測 2026-09-11）。
  `busy_agents` は `RunningChildrenScanState::busy_count()`（器あり + 器なしの合算）が正本で、
  **`busy_sessions.len()` を直に使うと器なしペインが落ちる**（= tmux 未導入 / persist OFF の
  構成で `while-agents-running` が無効になる #372 の再発）。旧挙動の A/B は `TAKO_372_LEGACY=1`、
  番犬は `crates/tako-control/tests/issue372_sleep_guard_direct_panes_watchdog.rs`
- **引く側も 1 実装を通す**（#1367。#372 の続き）: 1 ペインの busy を問う口は
  `RunningChildrenScanState::is_pane_busy(pane)` だけで、close 確認（#566）・GUI モードの
  判定材料（#694 の `busy_children`）・チャットの `agent_running` はすべてここを通る
  （tako-app 側の入口は `TakoApp::pane_has_busy_children`）。**走査が器なしペインを
  数えられても、引く側が `busy_sessions`（器のセッション名）を見ていれば器なし構成では
  必ず false** で、実際 #372 の着地後も close 確認と `agent_running` がこの形で残っていた
  （実測 2026-09-12: 隔離 GUI・persist OFF で `busy_agents=1` / `busy_children=false` /
  cmd+W が確認なしで即 close / 動いているペインへスターターが被る）。旧挙動の A/B は
  `TAKO_1367_LEGACY=1`、番犬は
  `crates/tako-control/tests/issue1367_direct_pane_busy_watchdog.rs`（消費側が
  `busy_sessions` / `busy_backend_sessions` を引く形を大域走査で禁じる）
- **実行時の状態はアプリのプロセスが持つ**（#372）: アサーションの保持フラグと `busy_agents` は
  どちらもプロセスローカルな static なので、`tako sleep-guard status` を CLI 自身で計算すると
  **アプリが保持していても常に「未保持 / busy 0」**になる。CLI は IPC（= MCP `tako_sleep_guard` と
  同じ dispatch）で採り、アプリ未起動のときだけ自前計算へ落ちる（GUI 無しでも引けることは維持）。
  表示は 1 つのレンダラを通すので、`to_json` へフィールドを足したら `from_json` も足す
  （往復テストが拘束する）

### #1968 の実測（2026-10-09・隔離 GUI・同一バイナリの A/B）

構成は本番に合わせた: 12 タブ・38 ペイン（器つき 33）・PDF / 動画 / 画像 2 / コードのプレビュー・
退避 18・棚上げタブ 2・worker レジストリ 200 KB（架空の 419 件）・PATH は launchd 相当。
master 相当の監視 = status 2 回/秒 + report 0.2 回/秒、エージェント相当の出力 = worker 20 本で
claude の TUI 相当の再描画（3 行 × 8 Hz）。仮想ディスプレイに 2 つの GUI を左右に並べて同時に測る
（左 = `TAKO_1968_LEGACY=1`）。CPU は `proc_pid_rusage`（本体 / 回収済みの子プロセス）。

| 指標（1 時間・画面が眠った放置） | 修正前の形 | 修正後 |
|---|---|---|
| tako-app 本体の CPU | 6.69% | **3.88%** |
| tako が起こした子プロセスの CPU（`ps` / `tmux` / ログインシェル） | 39.2% | **18.9%** |
| UI スレッドの専有（perf.log・16ms 超） | status の準備部 3,950 回・計 330 秒 + Report 395 回・計 108 秒（最大 1,405ms） | 準備部 6 回・計 0.25 秒（最大 83ms） |
| UI ストール（1 秒タイマーの再開遅延 ≥ 0.5 秒） | 5 回・最大 0.62 秒（5 回とも「再開経路」と誤分類） | **0 回** |
| `tako list` の往復（毎秒・p95 / 最大） | 106 / 1,345ms | 55 / 554ms |
| footprint（立ち上がり後の最小〜最大） | 109〜125 MB（増えない） | 108〜121 MB（増えない） |
| ログインシェル `command -v claude`（worker の役割つき・60 秒） | 23 本 | **0 本** |

- **描画ありの 6 分**（蓋が開いていた時間帯）: 本体の CPU は両方とも 14% 前後で差が無い。
  中身は見えているペイン 5 本 × 8 Hz の出力の描画（gpui の `BoundsTree::insert`・`Scene` の並べ替え・
  グリフ描画・GPU への投入。約 37 fps）で、本番の「何もしていないのに 12%」はこれ（エージェントが
  出力し続けている）。UI スレッドは修正前の形だけ status の準備部 222 回・計 46.5 秒 + Report
  23 回・計 15.2 秒（最大 1,753ms）塞がれ、UI ストールが 3 回（最大 1.01 秒）
- **メモリの「40 分で 353 → 554 MB」**: 本番の footprint を 2 分ごとに 90 分読むと 370 ↔ 550 MB を
  往復し、差はほぼ全部 `Owned physical footprint (unmapped) (graphics)` の 7 MB ↔ 151 MB だった。
  これは窓の大きさに比例する gpui の描画面（3024×1744 で描画面 3 枚 63 MB + パス描画用の 4 倍
  MSAA テクスチャ 84 MB + 中間 21 MB）で、GPU の常駐状態で計上が出入りする（増え続けない）。
  時間で増えたのは malloc の 35 MB/時ほど（本番・実エージェント 26 本）で、隔離 GUI（実エージェント
  無し）では 1 時間で増えなかった
- 本番の tako-app は本体の CPU 956 秒に対し回収済みの子プロセスが 4,636 秒（約 2 時間）。最大は
  `claude agents --json` の走査（ログインシェル + Node を**アカウント数ぶん**・5 秒の寿命 = #1011）で、
  本 PR の対象外（#2017 で mod の報告へ置き換えた = 下の「`claude agents --json` の起動コスト」節）。タブ / ペインの自動命名（FR-2.12）の `claude -p`（haiku）も子プロセスに数えられ、
  **隔離 GUI でも既定で ON**（検証用 GUI がユーザーの認証で haiku を呼ぶ）

## ビュー単位の描画キャッシュ（#782 / #786。2026-08-07）

tako は `TakoApp` 1 個をすべてのウィンドウのルートビューにしている（#339）。何もしないと
`cx.notify()` 1 回でアプリ全体（タブバー・サイドバー・右パネル・ステータスバー・表示中タブの
全ペイン）の element ツリーを作り直し、GPUI がそれを丸ごと taffy でレイアウトしてペイントする。
Zed では各エディタ・ターミナルが独立 entity なので、この浪費が構造的に存在しない。

段階的に埋めた（#782 が「見えていないものを描かない」、#786 が「見えているが変わっていない
ものを描き直さない」）:

- **可視性ゲート（#782）**: 画面のどこにも映っていないペイン（裏タブ・たまり場）の出力では
  再描画を要求しない。`pane_visibility` が「自分のペイン本体だけに映る（`OwnPane`）」
  「ドロワーのサムネイル・ホバー / ピン留めプレビューにも映る（`Elsewhere`）」
  「どこにも映らない（`Hidden`）」の 3 値を返す。判定不能な過渡状態は保守的に `Elsewhere`
- **ビュー単位キャッシュ（#786。`view_cache`）**: ペイン本体（`PaneBody`）とクローム 4 枚
  （`Chrome`: TabBar / Sidebar / Panel / StatusBar）を独立した子ビューにして
  `AnyView::cached(style)` で包む。汚れていないビューは GPUI が prepaint と paint を
  丸ごと再利用する。見た目のコードは `TakoApp` 側の既存 render メソッドのまま
  （子ビューは描画を委譲するだけ）
- **ヘッダの持ち上げ（#803）**: ペインのタイトルバー（`PaneHeader`）を本体の内側から
  **ルート側の兄弟**へ出し、独立したキャッシュ単位にした。`cached` は入れ子にできない
  （後述）ので、本体の中に置いたままでは「PTY 出力では変わらないのに毎フレーム作り直す」が
  構造的に避けられなかった。詳細は「ペインヘッダの持ち上げ」節

汚れ方の規約は 2 つだけ。**この順序が不変条件**（新しい状態変化を汚し忘れる事故が起きない）:

1. **PTY 出力**は `request_term_redraw` → `flush_term_redraw` 経由で、`OwnPane` のときだけ
   そのペインの `PaneBody` を notify する
2. **それ以外のすべての状態変化**は従来どおり `TakoApp` を notify する。子ビューは
   `cx.observe(TakoApp)` で自分も汚す

### ⚠️ 踏み抜きどころ

- **キャッシュしたビューは毎フレーム「アクセス」しないと二度と描き直されない**:
  `cx.notify()` がウィンドウの再描画に化けるのは、その entity が
  `App::tracked_entities`（= 直前の draw で accessed になった集合）に載っている
  あいだだけ。載っていないと observer を呼ぶだけで dirty を立てない。キャッシュが当たった
  フレームは GPUI が `element_state.accessed_entities` を積み直してくれるが、**その集合は
  初回 prepaint の差分**で作られるため、ビューを親の render の中で `cx.new` すると
  その id が差分から漏れて次フレームで tracked から外れる。`view_cache::cached_view` が
  毎フレーム `view.read(cx)` を通してこれを構造的に防いでいる
  （実測: プレビューペインが開いた直後の 1 フレームで固まり、目次ジャンプが効かなくなった）
- **ペインの配置はキャッシュビューのスタイルが持つ**: `AnyView::cached` の
  `request_layout` は**スタイルだけ**を見て大きさを決める（中身を見に行かない）ので、
  呼び出し側が絶対配置と大きさを確定させる。各 `render_*_pane` は矩形いっぱい
  （`relative` + `size_full`）に描く
- **状態を変えたら必ず notify する**: キャッシュが入る前は「毎フレーム全再構築」だったので、
  notify を忘れても次の draw で反映されていた。#786 の検証で visual-test に 1 箇所
  （編集モードの解除）その手抜きが残っていたのが発覚した
- **ホバー・アニメーションは自動で追従する**: hover / active / tooltip の状態変化は
  GPUI が `Window::refresh()` を呼び、`refresh` 中はキャッシュが無効になる。
  `with_animation` は `request_animation_frame` で**そのビュー自身**を notify するので、
  再描画のループが自走する
- **`AnyView::cached` は入れ子にできない**（#801 の実測 → #803 で回避）: GPUI は
  キャッシュビューを実際に描き直すあいだ `window.refreshing = true` を立て、再利用の条件に
  `!window.refreshing` が入っている。したがって**キャッシュビューの中のキャッシュビューは
  一度も当たらない**。ペインヘッダを `PaneBody` の内側でさらにキャッシュしても効かないので、
  #803 は**ヘッダをルート側の兄弟へ出した**（下の「ペインヘッダの持ち上げ」節）
- **`cached` は「汚れていても」得がある**（#801 の実測）: 中身は `layout_as_root` で
  確定サイズの別パスとして解かれるので、ルートの flexbox がその部分木を測り直さない。
  「どうせ描き直すのだからキャッシュを申し出ない」は逆効果で、汚れたペイン本体を
  素の箱で出しただけで **+0.86M instr/frame** 掛かった（119x21・空画面）
- 効果の回帰検出はセルフテスト項目 108（`pane_body_renders` / `chrome_renders` の増減）。
  `TAKO_786_NO_VIEW_CACHE=1` で同じバイナリの A/B が取れる

### 実測（隔離・色付き 110 桁 200 行/秒・A/B は同一バイナリ）

| 構成（表示中 2 ペイン・22x21） | before（キャッシュ無効） | after |
|---|---|---|
| 4 タブ + サイドバー + 右パネル | 25.30% CPU / 6.772M instr/frame | **18.04% / 5.016M** |
| 17 タブ + サイドバー（実フォルダ）+ 右パネル | 36.65% / 9.693M | **8.94% / 5.574M** |

クロームを 4 タブ → 17 タブへ増やしたときの 1 フレームあたり増分は
**2.92M → 0.56M（−81%）**。残る 5M 台はペイングリッドそのものの描画で、
専用 Element 化（#787。次節）の担当。

## 端末グリッドの専用 Element（#787。2026-08-11）

ペイン本体の端末グリッドは `tako-app/src/terminal_grid.rs` の `TerminalGrid`（GPUI の
`Element` を自前実装）が**1 要素で**描く。旧実装は 1 行 = 「行 div + スタイル区間ごとの
子 div」を毎フレーム taffy へ流していて、#782 の実測で **0.39M instructions / 行**
（137 桁で 2,800 命令/セル）掛かっていた。

描画は 2 段。**どちらもセルの原点を `col * cell_width` で直接決める**ので、
div の幅をデバイスピクセルへ丸めるぶんの累積が生まれない:

1. `plan_row`（純関数。GPUI の描画呼び出しを持たない = 単体テストできる）が `ScreenLine` を
   `RowPlan`（背景の帯 / シェイプ区間 / 下線 / 取り消し線）へ変換する。
   選択・ブロックカーソル・SGR 48 の背景色は `tako-core::screen` が既にランへ焼いてあり、
   ⌘ホバーのリンク装飾（#153）だけをここで上書きする
2. `Element::paint` が背景を `paint_quad`、グリフを `shape_line(..., force_width)` +
   `ShapedLine::paint`、下線・取り消し線を `paint_underline` / `paint_strikethrough` で置く

### この構造で直った既存バグ

- **#797（SGR 4 と ⌘ホバーのリンクの下線が 1 px も描かれない）**: GPUI の `paint_line` は
  下線を「ベースライン + descent×0.618」= 行ボックスの下端ちょうどへ置く。旧実装の行 div は
  高さ = セル高（17px）で `overflow_hidden`（#64 の折り返し対策で外せない）だったので、
  下線が丸ごと切り落とされていた。**element は下線を自分で引く**
  （`terminal_grid::underline_y` が「行の内側に収まる位置」を 1 か所で決める）
- **#798（全角が長く連なる行で描画位置が最大 1 セル左へ詰まる）**: 幅 `cell_width * cols` の
  div を 55 個積むと丸め不足が累積していた。element は列番号から座標を作るので 0 セル

### セル幅とグリフ幅の整合（#64 / #39 の対策を置き換えた仕組み）

`shape_line` の `force_width = cell_width` がグリフ位置をセル境界へスナップする
（Zed の端末 element と同じ）。これで **advance がセル幅と合わないグリフ（`⏺`・絵文字）の
後続文字が自動でグリッドへ戻る**ので、旧実装が #64 対策でやっていた
「不一致グリフを個別 div へ隔離して `overflow_hidden` で切る」が不要になった
（結果として絵文字は切られず実 advance のまま描かれる）。

`force_width` は「グリフ 1 個 = 1 セル」を仮定するので、**全角（2 セル）文字が占有する
2 セル目にはスペースを 1 個差し込む**（`shape_segments`）。これでグリフ数と列数が 1:1 に
戻り、全角が続く行でもスナップが効く。

### ⚠️ 踏み抜きどころ

- **行高はセル高を渡す**（`ShapedLine::paint(origin, cell.height, ...)`）。旧実装は
  `StyledText` 経由だったためベースラインが**環境の既定行高**（`13px × 1.618 ≒ 21px`）
  基準で決まり、セル高 17px の行 div の中で字が 2px 下へずれ、ディセンダ（g / j / p / q / y）が
  `overflow_hidden` で切れていた（実測: ディセンダのインクが行の最終デバイス行 33/34 まで
  詰まっていた → element では 31/34 で余白が残る）。**この 2px はユーザーに見える変化**
- **クリップは行単位ではなく element 単位**になる。行 div の `overflow_hidden` が無いので、
  背が高いフォールバックグリフが隣の行へわずかに滲む余地がある（Zed も同じ性質）
- **行の空白は落とす**（性能）。行頭 / 行末の空白は捨て、行中は 8 セル以上続いたところで
  シェイプ区間を切る。ただし**背景・下線・カーソルが乗るセルは別の層が描く**ので、
  「空白だから何も描かない」という判断をグリフ以外へ広げてはいけない
- 行レイアウトは GPUI 側で（テキスト・フォント・force_width をキーに）フレームをまたいで
  キャッシュされる。スクロールで同じ行が別の行位置へ移っただけならシェイプは走らない
- 行 div のスタック（`terminal_screen_lines`）は**残してある**。チャット入力欄のミラー
  （#719）・たまり場のサムネイル・タブツリーのホバープレビューは「行を他の要素の中へ
  埋め込む」用途なので、行が div のままの方が扱いやすい
- `TAKO_787_NO_GRID_ELEMENT=1` で旧経路へ戻せる（同一バイナリの A/B。効果測定と切り分け用）

### 回帰検出網

visual-test の `terminal-grid` 節（`TAKO_VISUAL_ONLY=terminal-grid` で単独実行）が
実ピクセルで固定している。#799 で先行整備した 6 検査に #787 で 4 つ足した:
下線が実ピクセルで出る / リンク下線が accent 色で出る / ディセンダまで 1 セルに収まる /
全角の長い連なりでも drift 0。**旧経路（`TAKO_787_NO_GRID_ELEMENT=1`）ではこの 4 つが
落ちる**ことを実測して検出力を裏取りしてある。

## 空白セルの近道（#801。2026-08-13）

グリッドの中身に関係なく、**画面を 1 枚描くたびに `cols * rows` セルぶんの変換**が
2 段走っていた。空画面（= 表示するものが何も無い状態）でも払うので、#782 → #786 →
#787 で削った後に残った固定費の最大項になっていた（119x21 で 1.76M instr/frame）。

近道は 2 か所。**どちらも「結果が既定値と同じになるセル / 行を、作らずに飛ばす」**だけで、
出力は 1 ビットも変わらない:

- `tako_core::screen::snapshot_opts`: 「素の空白セル」（半角スペース + 属性フラグ無し +
  前景・背景とも既定色）は `resolve_cell` の結果が `grid` の初期値と一致するので、
  解決も書き込みもしない。**既定色が OSC 4 / 11 で差し替えられている場合は近道を使わない**
  （判定はループの外で 1 回。`plain_blank_matches_default`）。
  1 セルも書かれなかった行は `compose_line` を 1 本だけ組んで複製する
- `tako_app::terminal_grid::plan_row`: 全部が空白で背景・下線・取り消し線がどのランにも
  無い行（`row_draws_nothing`）は `RowPlan::default()` を即返す。残る行も
  `Rgb -> Hsla` の変換を**ラン単位**に切り替えた（セルごとに引き直すと空画面でも
  毎フレーム 2,499 回走る）

### ⚠️ 踏み抜きどころ

- **「空白だから飛ばす」を属性へ広げない**: 下線・取り消し線・反転・DIM・明示背景色は
  空白セルでも見える。全角の右隣のスペーサー（`WIDE_CHAR_SPACER`）を素の空白として
  書き戻すと、`compose_line` が飛ばさなくなって列数が 1 ずれ `cell_cols` が壊れる。
  判定（`is_plain_blank`）は「フラグが 1 つも立っていない」ことを必要条件にしてある
- ⌘ホバーのリンク装飾は**空白セルにも**背景と下線を乗せるので、リンクのある行は
  `plan_row` の早期打ち切りの対象外
- `TAKO_801_NO_FAST_CELLS=1` で両方まとめて切れる（同一バイナリの A/B）

### 実測（隔離・grid-bench・300 フレーム・同一バイナリ A/B）

| 密度（119x27・ウェルカムバナー無し） | before | after |
|---|---|---|
| 空画面（= 固定費） | 3.584M instr/frame | **2.447M（−32%）** |
| 実務密度（918 セル） | 5.678M | **5.180M（−9%）** |
| 満杯（2,946 セル） | 8.605M | **8.411M（−2%）** |

残る固定費の内訳（空画面・段階的無効化ゲートの差分。**目標の 1M には未達**）:
ウェルカムバナー #549 1.17M（**初回起動時のみ表示**）/ ペインヘッダ 0.62〜0.68M（当時は
上記の「`cached` は入れ子にできない」で塞がっていた → #803 で持ち上げ）/
スナップショット残り 0.65M / クローム 4 枚の cached 再利用 0.46M / ルートの箱 0.41M /
gpui のフレーム下限 0.16M。
**ルートが空 div を返すだけのフレームが 0.159M** なので、gpui 側の下限は十分小さく、
残りはすべて tako の要素ツリーの大きさに比例する。

## worker への指示送達の 2 層化（#790。2026-08-14）

master → worker の指示は長らくキー操作（貼り付け + 分離 Enter + 空検証）1 本だった。
claude v2.1.224+ の Cross-Session Messaging を第 1 層に足し、**使えなければ従来経路へ
落ちる**構成にした。実装は `tako-control::peer_messaging`（発見・可用性判定・送信・受信確認）
と `tako-control::delivery`（経路選択とログ）。要件は FR-2.2.2 追補 2。

### 伝送と発見（2026-08-14 に v2.1.232 で実測）

```
<config dir>/sessions/<pid>.json        レジストリ（messagingSocketPath / peerProtocol /
                                        kind / status / version / tmux / cwd …）
<config dir>/sessions/<pid>.<hash>.key  {"peerToken": …, "procStart": …}（0600）
/tmp/cc-socks/<pid>.sock                受信箱（0600）
```

socket へ接続して改行区切り JSON を 2 行書く（`{"type":"auth","token":…}` →
`{"type":"user","message":{"role":"user","content":…}}`）。受信側は `LOCAL_PEERCRED` で
送信元 pid を検証し、transcript に `origin: {kind:"peer", verifiedPeerPid}` を残す。

### なぜ「worker 宛だけ」なのか

本文には tako から抑制できない定型の前置きが付く（「別の claude セッションから届いた」
「peer は権限昇格を与えない」「**保留中プロンプトの承認として扱うな**」）。master → worker は
その関係そのものなので正確だが、人が `tako send` で「はい、進めて」と送る用法では意味が
変わる。だから宛先の role で分ける（`agent_managed_role`）。チャット入力欄は PTY の
ミラー（#718 / #719）でこの経路を通らないので、GUI で人が打つ操作は影響を受けない。

### 実測（Issue #790 のコメントに全量）

| 状況 | 結果 |
|---|---|
| idle | ターンとして処理（transcript `origin.kind=peer`） |
| busy（生成中） | キュー投函 → ターン終了後に処理。取りこぼしゼロ |
| permission ダイアログ中 | **ダイアログ無傷**でキューへ入り、進行中ターンの `attachment/queued_command` として取り込まれる |
| 長文 | 28,101 文字 / 43,449 バイトを 1 回でバイト等価に送達（先頭〜末尾まで欠落なし） |
| 受信箱の bind | claude 起動から 1.1 秒（入力欄表示とほぼ同時） |

### ⚠️ 踏み抜きどころ

- **送り切った後にフォールバックしない**。socket へ書き切った時点で受信側のキューに
  入るので、そこから従来経路へ落ちると同じ指示が 2 回届く。落ちてよいのは可用性判定と
  接続失敗（1 バイトも読まれていないと言える段階）だけ
- **可用性はサーバー側 gate（GrowthBook）依存で env では強制できない**。off のセッションは
  受信箱を開かない = レジストリに `messagingSocketPath` が出ない。`claude --help` に
  該当フラグは無く、`CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS`（upstream #35240）は
  v2.1.232 のバイナリに文字列として存在しない
- **時刻文字列で受信を判定しない**。`sessions::now_iso()` は秒精度（`…:21Z`）で transcript は
  ミリ秒（`…:21.218Z`）なので、辞書順では同じ秒の痕跡が送信時刻より前に並ぶ。
  送信直前のファイル長を控えて追記分だけ読む（`TranscriptCursor`）
- **受信の姿は 2 形態**。`user/isMeta` だけを見るとダイアログ中・生成中の送達
  （`attachment/queued_command`）を「未達」と誤判定する
- **UI スレッドで待たない**。socket 接続 + 受信確認は待ちを含むので background スレッドへ
  出し、`PromptFlow` は結果のスロットを覗くだけにする（#212 / #772 と同じ規約）
- 「どれが claude の pid か」をコマンドパスで判定しない。**レジストリにエントリがあるか**で
  決める（ペイン自身が claude の場合と、シェルの子である場合の両方を 1 つの規則で扱える）
## ペインヘッダの持ち上げ（#803。2026-08-15）

ペインのタイトルバーに出るもの（タイトル・role・状態ドット・番号・cwd・workers）は
**PTY の出力では変わらない**のに、#801 までは出力のたびに作り直していた。ペイン本体
（`PaneBody`）の内側にあるため、そこでキャッシュしても入れ子になって一度も当たらない
（上記の制約）。#803 はヘッダをペイン本体の**兄弟**（どちらもルートの子）へ出し、
`view_cache::PaneHeader` として独立したキャッシュ単位にした。

- ルートは各ペインについて「本体（矩形いっぱい）」と「ヘッダ（矩形の上端）」を並べる。
  ヘッダの外側の div は**ペイン枠と同じ箱**（同じ矩形・同じ枠幅・同じ角丸・`overflow_hidden`）を
  taffy に組ませるためのもので、背景も影も持たない。位置を px で手計算しない
  （「枠の内側の上端」という関係をレイアウトエンジンに解かせる）
- **枠線は「ヘッダより後」に塗る必要がある**。GPUI の `Style::paint` は
  「影 → 背景 → 子 → 枠線」の順なので、持ち上げる前はペイン枠の丸め角が
  **ヘッダの上**に来ていた。兄弟にすると本体の枠線より後に塗られ、上 2 つの丸め角が
  ヘッダの四角い背景で潰れる（実測: フォーカス枠の accent が角で 104px 消えた）。
  #803 はこれを「外側の div にも同じ枠線を描かせる」で戻したが、**同じ枠線を
  2 か所が塗る**状態になった（下記 #812 で 1 枚へ集約済み）。
  丸め角の値は `PANE_CORNER_RADIUS` の 1 か所から取る
- ペイン本体は同じ高さ（`PANE_TITLE_BAR`）の空きスペーサーでヘッダの場所を空ける。
  `pane_text_areas` の会計（`stacked_top`）は持ち上げの前後で変わらない
- **ヘッダを出すかどうかは「本体が実際に場所を空けたか」で決める**（`lifted_header_panes`）。
  live な判定（`pane_display_for`）で決めると、本体がキャッシュ再利用のまま表示種別だけが
  変わったフレームでヘッダが二重に出る / 消える。Web ビュー・プレビュー・スターター・
  チャット・準備中の各表示は**自前のヘッダ**を持つので対象外
- **ヘッダの時計（`running · 4m12s`）だけは時間で変わる**ので、`tick_pane_header_clocks` が
  1 秒に 1 回だけ Running のペインのヘッダを汚す（出力が止まっている running ペインの
  時計は、持ち上げ前より新鮮になる）
- 回帰検出はセルフテスト項目 110（`pane_header_renders` の増減 + 実描画矩形とテキスト領域の
  正の関係）と番犬テスト（`self.render_pane_header(` が main.rs から消えていること）。
  `TAKO_803_NO_HEADER_CACHE=1` でヘッダのキャッシュだけを切れる

### 実測（隔離・grid-bench・300 フレーム・`main`(cb06672) と改修版の**交互 3 反復の中央値**）

| 密度（119x27・ウェルカムバナー無し） | main | #803 | 差 |
|---|---|---|---|
| 空画面（= 固定費） | 2.192M instr/frame | **1.737M** | **−0.455M（−21%）** |
| 実務密度（915 セル） | 5.158M | **4.698M** | −0.460M（−9%） |
| 満杯（2,943 セル） | 8.435M | **7.977M** | −0.458M（−5%） |

上限（= ヘッダを丸ごと描かないゲートを当てた `main`）は空画面 **1.517M** なので、
**ヘッダの総コストは 0.678M**、そのうち **0.455M（67%）を回収**した。残る 0.22M は
`AnyView::cached` の再利用そのもの（`reuse_prepaint` / `reuse_paint` / `Scene::replay`。
#801 でクローム 1 枚あたり約 0.115M と実測済み）と外側の div で、tako 側から削る余地は薄い。
**#801 が見積もった 0.81M は 119x21 + バナーありの構成での値**で、本節の構成
（119x27・バナー無し）でのヘッダ実測は 0.678M。

grid-bench は `renders=(body +300 header +0 chrome +0)` を出す（300 フレームの出力で
ヘッダの再描画が 0 回 = キャッシュが 100% 当たっている）。「キャッシュが当たっていない」と
「当たっているが再利用が重い」を取り違えないための計測点。

### 見た目の確認（実フレームの全ピクセル比較）

visual-test の `TAKO_VISUAL_DUMP_DIR` で `main` と改修版の実フレーム（2200x1416）を
撮って全画素を突き合わせた。**残る差は 32/3,115,200 画素（0.001%）**で、
上 2 つの丸め角の**枠線のアンチエイリアス縁だけ**（最大 45/255）。
持ち上げ前は枠線が 1 回、持ち上げ後は本体と外側 div の 2 回塗られるため、
半透明の縁が二重合成されてわずかに濃くなる。**色・太さ・位置は同じ**で、
枠線を塗り直さなかったときの 104 画素（accent が角で消える = 目に見える欠け）とは別物。
visual-test の 98 個のピクセル計測値は `main` と一致する（差は md の読み込み ms のみ）。

## ペイン枠線をルート側の 1 枚へ集約（#812。2026-09-12）

#803 の当座の直し（本体とヘッダ外枠の**2 か所**が同じ枠線を塗る）は、不透明な直線部分では
同じ色になるが、**丸め角の AA 画素だけが二重に合成されて濃くなる**（上節の 32 画素）。
枠線のインクを**ルート側のオーバーレイ 1 枚**（`render` の `pane_borders`）へ集約して消した。

- 本体（`render_pane`）とヘッダ外枠は**枠幅と角丸のクリップだけ**を持ち、色を持たない。
  GPUI の `Style::is_border_visible()` は `border_color` が無ければ false なので
  枠線の quad が 1 枚も出ない。**枠幅は残す**ので箱の大きさと内容の inset
  （= `pane_text_areas` の会計）は 1 ビットも変わらない
- オーバーレイはルートの子として **`pane_headers` の直後**（境界ハンドルの手前）に出す。
  位置・大きさの指定は本体（`panes`）とまったく同じ相対矩形なので 1 ドットもずれない。
  リスナ・hover・カーソルのどれも付けないので GPUI は hitbox を挿さず
  （`Interactivity::should_insert_hitbox`）、クリック・ホイール・ドラッグは本体へ素通りする
- **副作用として #803 の症状が残っていた退化ケースも直った**: ヘッダ（32px）より低い
  ペインでは、旧挙動はヘッダの四角い背景が下端の枠線を飲み込んでいた（実測: 下端の
  中央 60% が新は 576 / 576 画素なのに旧は **0 画素**。ペイン幅に比例するので
  サイドバーを開いた全節実行では 430 / 430 対 0）。新挙動はヘッダの後に塗るので
  飲み込まれない
- A/B は `TAKO_812_LEGACY=1`（**同一バイナリ**。visual-test は実行中に腕を倒して
  同じ場面で撮り比べる。プロセスを分けると PTY 出力・時計・レイアウトの揺れが混ざる）

### 実測（visual-test の `pane-border` 節。同じ場面の新旧を撮り比べ）

| 場面 | 丸め角の差分 | 角の外の差分 |
|---|---|---|
| 1 ペイン | **32 画素**（= #803 が報告した値と一致） | 0 |
| 2 分割（フォーカス + 非フォーカス） | 60 画素 | 0 |
| ペインのフォントズーム | 60 画素 | 0 |
| light テーマ | 60 画素 | 0 |
| 4 分割 + 1 枚をヘッダより低く | 106 画素 | 0（上記の飲み込みの回復 1831 画素を除く） |

回帰検出は 2 本立て。実ピクセルは `TAKO_VISUAL_ONLY=pane-border`（角に枠線色が在る /
角の最外は丸まっている / フォーカス・非フォーカスの色規則 / 新旧の差は上 2 つの角だけ）、
構造は `crates/tako-control/tests/issue812_pane_border_watchdog.rs`（CI で毎回走る）。
**下 2 つの角は旧挙動でも 1 回塗り**なので、そこに差が出たら「新しい側が 2 回塗っている」
= 直っていない、という形で二重塗りの再発を捕まえる。

### アニメーションは「フレーム要求の恒久化」を作りうる（#945。2026-08-26）

ここまでの削減は「notify されたときに何を作り直すか」の話だった。**そもそも notify が
無いフレームでも描き続ける経路**が 1 つある —— GPUI の `AnimationElement` は、
アニメーションが終わっていないフレームで毎回 `window.request_animation_frame()` を
呼ぶ。動いているアニメーションが 1 個でもあれば、アプリはアイドルフレームに到達しない。

タブの実行中ドット（#217）は `CommandState::Running` のあいだ 2 秒周期で `repeat()`
していた。短いコマンドなら数秒で解けるが、**エージェント（claude / codex）はペインの
フォアグラウンドで走り続ける**のでセッションが終わるまで `Running` が解けず、脈動 =
フレーム要求が恒久化していた。ドットの周りにはアクティブタブの発光（`BoxShadow`）も
あるので、ピル全体が毎フレーム塗り直る。

実測（隔離 GUI・1 タブ 1 ペイン・`sleep 600` = **出力ゼロ**・同一バイナリの A/B。
`TAKO_945_LEGACY=1` が旧挙動）:

| 脈動 | tako-app 自身の CPU（30 秒窓） |
|---|---|
| `repeat()`（旧） | **19.09%**（cpu 5.74s / wall 30.1s） |
| 有限回（新） | **2.93%**（cpu 0.88s / wall 30.1s） |

直し方は「合図としての意味は残して恒久化だけ止める」= **oneshot で有限回**
（2 秒 × 3 = 6 秒）。GPUI は完了フレームで `done` を立てて要求を止め、以後 `delta` は
1.0 に貼り付いたままになるので、波形の両端を 1.0 にしておけば終わった瞬間に色が飛ばない。
走り終わって `Running` が解ければ要素ごと消え、GPUI が element state を捨てるので、
次に何かが走り始めたときは脈動がやり直される（時計を自前で持たなくてよい）。

**測り方の注意**: 「実際に描かれたフレーム数」で判定してはいけない。この機のように
蓋閉じ（`Display is turned off` → `Clamshell Sleep`）だとディスプレイリンクが止まり、
**両アームとも 0 フレーム**になって検出力が消える（上の CPU 実測も蓋が開いていた
時間帯でしか取れていない）。セルフテスト項目 128 は代わりに**アニメーターが計算した
不透明度**を見る。時間を空けて描き直しても値が動かない = `done` = 要求も止まっている、
と GPUI の実装から言い切れる。

## 構文セットの寿命（#815。2026-08-15）

コードプレビューを 1 枚開くと tako 自身のヒープが 100 MB 級で増え、**閉じても戻らない**
（#814 の実測監査）。原因は `preview::highlighter()` が `OnceLock` のプロセス常駐だったこと
**だけではない**。

### 実費は「セット」ではなく「使った言語」にある（計測で確定）

カウンタ付きグローバルアロケータで live バイトを直接数えた結果（同一構成の使い捨てハーネス）:

| 段階 | live | 所要 |
|---|---|---|
| `two_face::syntax::extra_newlines()`（213 構文） | **1.04 MB** | 1.2 ms |
| `ThemeSet::load_defaults()`（7 テーマ。1 枚だけ残す） | 0.11 MB | 0.3 ms |
| ↑ のセットで **Rust** をハイライト | **+5.1 MB** | 11 ms |
| 同 **bash** | +10.9 MB | 14 ms |
| 同 **Markdown** | +10.9 MB | 27 ms |
| 同 **TypeScript** | **+32.0 MB** | 68 ms |
| 18 言語を順に通した累計 | **149 MB** | — |

syntect 5 の `SyntaxSet` は**コンテキストと正規表現を初回使用時に遅延展開**し、それを
セットの内側へ溜める（`SyntaxSet` 自体は 1 MB の器にすぎない）。**言語単位で捨てる API は
無い**ので、捨てられる単位はセット全体だけ。2 枚目の別言語で増える（#814 の +17.6 MB）のも、
ファイルの大小より言語の重さで決まるのもこれが理由。

### 採らなかった案（Issue の推奨案は計測で棄却）

- **段階ロード**（既定は syntect 同梱の軽いセット、無い拡張子だけ two-face へ昇格）:
  器の差は **1.04 MB → 0.40 MB の 0.64 MB だけ**で、実費（言語ごとの展開）は変わらない。
  一方で既定セットに無い拡張子が **363 件**（`.ts` `.toml` `.swift` `.zig` `.vue` `.proto` …）
  あり、#320 の対応言語を縮退させる回帰リスクだけが残る
- **`ThemeSet::load_defaults()` の廃止**: 0.11 MB。既に 1 枚を残して捨てているので効果なし

### 採った案: 借用チケット（`SyntaxLease`）+ 無使用の解放

- `highlighter()` は `&'static dyn Highlighter` ではなく **`SyntaxLease`（`Arc` の借用）**を返す。
  **チケットが生きている間は解放されない**ので、background のハイライト中に足元が消えることが
  型として起こり得ない（実解放は最後のチケットが落ちた時に `Arc` の規則で起こる）
- `SyntaxCache` が「猶予中の保持」を 1 本だけ持ち、2 秒 tick
  （`periodic_prep:syntax_release`）が `release_idle_syntax` で手放す。
  テキストのプレビューが 1 枚も無ければ猶予を待たない。開いている間は
  `SYNTAX_IDLE_GRACE`（30 秒）まで保持する（編集の連続打鍵・ライブリロードの連投で
  ロードし直さないため）
- **開いたままでも猶予経過で手放してよい**のがこの設計の要。表示中の色は
  `PreviewContent::Code` が所有済みで、構文セットは*再*ハイライトのときしか要らない。
  再取得は実測 0.6〜1.2 ms + その言語の初回展開（3629 行の Rust を再ハイライトする全体で
  167 ms → 211 ms）で、初回ロードもライブリロードも background 経路
- 寿命ロジックは `SyntaxCache` に閉じており、グローバルはその薄い包み。
  単体テストはローカルの `SyntaxCache` に対して行うので並列テストで揺れない
- **払うことになるコスト（承知の上）**: チャットビューの md（`chat_md_blocks`）は
  **コードブロックを含む発話が来たときだけ** ハイライタを借りる（`highlighter()` は
  `Event::End(TagEnd::CodeBlock)` の中でしか呼ばれない）。静かな時間が猶予を超えた直後に
  そういう発話が届くと、その 1 フレームだけ冷えた展開（md +27 ms・TS なら +68 ms）を
  UI スレッドで払う。生成中は発話が更新されるたびに温まり直すので、払うのは
  「静かな時間のあとの 1 回」だけ。100 MB 級の常駐と引き換えに受け入れている
- 回帰検出はセルフテスト項目 112（実 dispatch でプレビューを開く → 載る → 猶予内は
  手放さない → 閉じたら手放す → 開き直すと色が戻る）と、拡張子の全数解決テスト
  （構文 200 未満 / 拡張子 550 未満で落ちる = セットを軽い方へ差し替えたら気づく）。
  `TAKO_815_NO_SYNTAX_RELEASE=1` で旧挙動（常駐）へ戻して同一バイナリ A/B ができる
- **構文セットの取得元（#1917 / #1935）**: `SyntectHighlighter::new` は two-face を直に読まず
  `syntax_prefilter::plain_set()`（元の正規表現。小さい入力と構文の解決）から取り、1,000 行を超える
  入力を初めて塗るときに `syntax_prefilter::syntax_set()`（正規表現へ前置きを足したもの）を
  `OnceLock` で載せる。2 つのバイト列はプロセスで 1 回だけ作り（ビルド時に書き換えた文脈を
  差し込むだけ = release 15〜17 ms・起動時に専用スレッドで先に作る）、以後の取得は元と同じ
  `from_uncompressed_data` 1 回（0.7〜0.9 ms）。そのバイト列（前置き付き 1,028,802 B + 元 972,823 B）は
  解放の対象外（「構文の塗りの正規表現の前置き」節）
- **書き換えの土台は two-face + two-face に無い構文（#1954）**: `syntax_extra::base_set()` が
  two-face の 213 構文の末尾へ PowerShell を継ぎ足した 214 構文を返し、前置きの差し込みはそれを土台にする。
  YAML（`crates/tako-app/syntaxes/`）はビルド時に `build.rs` が構文定義へ読み、起動時は継ぎ足すだけ
  （同じ専用スレッドで 1 回・release 9〜11 ms）。既存の 213 構文の文脈は 1 バイトも変えない。
  器は 1,076,419 → 1,091,649 B（+15.2 KB）・常駐するバイト列の元の直列化は 959,011 → 972,820 B。
  ビルド時に全体を作り直す案・起動時に YAML を読む案を採らなかった理由は
  `.agent/plans/2026-10-language-coverage.md` §6.2

## 編集中の差分ハイライト（#1648。2026-09-23）

プレビューの編集は ASCII 入力・IME 確定・貼り付け・BS / Del / Enter の**全経路**が
`refresh_preview_from_editor` → `preview::apply_editor_text` を通り、そこが**全文を
syntect へ通していた**。release 実測（同じ構文セット・テーマ）で 1,087 行 75.5ms・
3,460 行 218.2ms・4,666 行 344.6ms。すべて UI スレッド同期なので、NFR-8（32ms 超の専有を
作らない）を打鍵のたびに破っていた。

- syntect は行の切れ目で `ParseState` / `HighlightState` を持ち回れる。`HighlightCache` が
  **8 行ごと**に再開地点を保存し、変わった行の手前から**状態が前回と同じところへ収束する
  まで**だけ走らせる。収束したら残りは前回塗った行をそのまま使う（`Vec<Line>` を作り直さない
  ので、使い回す行は 1 バイトも触らない）
- 保存するのは `ParseState` + スコープスタックだけ。`HighlightState` は
  `HighlightState::new(highlighter, stack)` が同じ計算で再構築するので持たない
  （1 地点 1,669 → 925 バイト）
- 間隔 8 行は時間とメモリの釣り合いで選んだ。4,666 行の Rust で 1 打鍵あたり
  32 行 = 4.74ms・16 行 = 2.10ms・**8 行 = 0.56ms**・4 行 = 0.40ms。再開地点の実費は
  8 行間隔で 0.54 MB・4 行間隔で 1.08 MB
- **全文経路（`run`）と差分経路（`refresh_full` / `refresh_incremental`）は同じ `step` を
  通る**ので、「全文で塗った色」と「差分で塗った色」が食い違うことが構造的に起こらない
- キャッシュを捨てる条件は 3 つ: 構文セットの世代が変わった（#815 の 30 秒解放を跨ぐと
  行状態が指すコンテキスト ID の意味が変わりうる）/ 構文が変わった（1 行目の shebang）/
  **表示行が自分の書いたものでなくなった**。3 つ目は `PreviewState::highlight_stamp` と
  `HighlightCache` の印の照合で、Markdown ⇄ Code の切替（`PreviewState` だけ入れ替わり
  `EditState` は残る）で行数が偶然揃ったときに、前回の編集を取りこぼした表示行へ差分を
  重ねるのを防ぐ
- 収束しない編集（ブロックコメントを開く等）は末尾まで走る = 全文と同じコスト。
  これは原理的な最悪で、**結果は正しい**（5,000 行を超える文書では 250 行で打ち切って
  残りを background で塗る = #1660「大きいファイルの編集」）
- 回帰検出は番犬 `issue1648_incremental_highlight_watchdog`（5 規則）と `preview` の単体 3 本
  （全文とのバイト一致 / 再ハイライト行数 / 表示行の差し替え）。
  `TAKO_1648_FULL_HIGHLIGHT=1` で旧挙動（毎回全文）へ戻して同一バイナリ A/B ができる

## 構文の塗りの正規表現の前置き（#1917 / #1935）

TypeScript の構文の塗りは release でも 1 MB で 5.9 秒（同じ大きさの Rust の 4.6 倍）かかっていた（#1917。
2026-10-09）。同じ手法を 21 構文へ広げ、書き換えをビルド時へ移し、小さい入力は元の正規表現で塗る形に
した（#1935。2026-10-31。下の「#1935」節）。

### 真因（正規表現ごとの実測で確定）

syntect の `Regex::search` に計測を仕込んだ写しで 1 MB の TS（DOMPurify の実装を繰り返したもの）を
塗ると、塗り 6.3 秒のうち **5.9 秒が正規表現の探索**で、365 本にほぼ均等に散っていた（1 位の
`template-call` でも 8.6%）。どの正規表現も「1 行に 1 回呼ばれ、ほぼ当たらない」形
（27,747 行で約 310 万回）。two-face の TS の構文定義は VS Code の TextMate 文法が元で、先読み・
後読みだらけ。fancy-regex はそういう正規表現（hard。0.16 では単語境界 `\b` も hard）を
**先頭に `.*?` の輪を付けた VM** へコンパイルするので、当たらない行では**行の全バイト位置で VM が
走る**。個々の正規表現を差し替える話ではなく、エンジンの走らせ方の問題だった。

### 書き換え（`tako-app/src/syntax_rewrite.rs`。#1935 からビルド時に走る）

正規表現 `R` を `\G(?=(?s:.)*?(?:G))(?s:.)*?\K(?:R)` へ置き換える。`G` は「`R` が位置 p で
一致するなら必ず p で一致する」易しい正規表現（必要条件）:

- `\G` は探索の開始位置でだけ成り立つ。`(?=(?s:.)*?(?:G))` は易しいので regex-automata の DFA が
  1 回の走査で調べ、行のどこにも `G` が無ければ VM を回さずに終わる
- 候補があれば `(?s:.)*?` が開始位置から 1 文字ずつ `R` を試す。fancy-regex が元から付けている
  `.*?` の輪と同じ順序なので、**最左の一致・各グループの位置が元と同じ**。`\K` が group 0 の始点を
  `R` の始点へ置き直す。前置きは捕獲グループを持たない（グループ番号がずれない）
- `G` の候補は「`R` から先読み・後読み・単語境界を外したもの」「肯定先読みの中身」「途中の肯定
  先読みまでの前半 + 中身」「選択の枝ごとの最良」で、最短一致長が最も長いものを選ぶ。どれも
  `R` の上位集合。文字クラスは「ASCII の部分 + 非 ASCII の全体」へ広げる（`\p{L}` のような大きな
  Unicode クラスのオートマトンを小さくする。冷えた 1 回目の 40 行で +38 → +18 ms）
- 書き換えないもの: 後方参照・`\G`・`\K`・条件分岐・サブルーチンを含む正規表現、fancy-regex が
  元から regex-automata へ任せる易しい正規表現（0.16 の `optimize` の「易しい本体 + 末尾の肯定
  先読み」も同じ変形をしてから判定）、必要条件が空文字列にしかならない幅 0 の正規表現（文脈を
  抜ける側の `(?=;|}|$)` など）。TS / TSX の正規表現 1,052 本のうち VM 行き 573 本、書き換え 425 本
- 書き換えた文字列は fancy-regex で読み直し、「`\G` + 先読み + `(?s:.)*?` + `\K` + 元の `R` の
  構文木そのもの」になっていることを確かめてから使う（`(?x)` がコメントで終わる正規表現は閉じ括弧の
  前に改行を挟む）

### 対象と組み込み方（#1917 の時点。#1935 で 21 構文・ビルド時の書き換えへ移した）

- **書き換えるのは TypeScript / TypeScriptReact の 2 構文だけ**（ほかの構文は 1 バイトも変えない =
  単体テストで確かめる）。手法は一般的で Rust も 1 MB で 1.49 → 0.89 秒になる（試作の実測）が、
  実行時に全 213 構文を書き換えると構築が重い（`into_builder` 74 ms + `build` 234 ms だけで
  プロセスの 1 回目に乗る）ので、対象を Issue の TS に絞った
- 構文セットの直列化（syntect 5 の bincode。構文ごとの文脈は zlib で圧縮した bincode）を
  syntect と同じ並びの鏡の構造体で読み、2 構文の文脈だけ解いて書き換え、速い圧縮で詰め直す。
  **往復で元のバイト列に戻らなければ**（syntect の形が変わった）書き換えずに元の構文セットを使う
- 構築はプロセスで 1 回（release 34〜36 ms: 書き換え・速い圧縮での詰め直し・直列化。詰め直しを
  syntect の `dump_binary`（最高圧縮）のままにすると +17 ms）。`main()` の冒頭で専用スレッド
  （`tako-syntax-prefilter`。GPUI の executor は使わない）が先に作るので、最初の塗りが UI スレッドでも
  払わない。作ったバイト列（1,037,365 B。元の two-face のデータは 959,011 B）は常駐する
- 採らなかった案: syntect / fancy-regex を写して `[patch]` する（保守の負担。fancy-regex 0.19 に
  入った seek 最適化は既定 off で先読みの中身を捨てるので TS には効かず、syntect 5.3 は 0.16 固定）/
  ビルド時に書き換えた構文セットを作る build.rs（build-dependencies の二重コンパイルと、未最適化の
  ビルドスクリプトで 213 構文を組み直す時間）/ 見える範囲だけ塗る（色が後から付く範囲が広がる
  わりに全体の CPU は減らない）/ onig（C 依存。「コンセプト②の実現」の純 Rust 方針に反する）
- 依存の追加は fancy-regex 0.16（正規表現を読む）・bincode 1.3・flate2 1・regex-syntax 0.8 の 4 つで、
  **どれも syntect が既に使っている版そのもの**（Cargo.lock に新しいクレートは増えない）。
  fancy-regex は syntect と同じ版に揃える（読むパーサと照合するエンジンが 1 つであることが等価性の
  前提。2 版並ぶと番犬が落ちる）

### release 実測（`perf_1917_塗りの所要`・前後を交互に 3 回・負荷平均 3.7〜4.3）

1 回目は文脈の展開と正規表現のコンパイルを含む（構文セットの構築は済ませた後）。大きい 4 本は
1 プロセスで順に、小・中の 3 本はそれぞれ別プロセスで塗った。

| 入力 | 書き換え前 1 回目 / 2 回目 | 書き換え後 1 回目 / 2 回目 |
|---|---|---|
| 1 MB の TS（DOMPurify の実装の繰り返し・27,747 行） | 5.90〜5.91 / 5.56〜5.58 秒 | **1.73〜1.83 / 1.48〜1.50 秒** |
| 1 MB の TSX（同じ本文） | 6.05〜6.20 / 5.76〜5.77 秒 | 1.71〜1.76 / 1.46〜1.51 秒 |
| 1 MB の TS 宣言（playwright の型） | 0.97〜0.99 / 0.95〜0.97 秒 | 0.33〜0.34 / 0.31〜0.32 秒 |
| 1 MB の Rust（tako の main.rs の先頭・対象外） | 1.27 / 1.24〜1.25 秒 | 1.26〜1.27 / 1.23〜1.26 秒（変わらない） |
| TS / Rust の比（1 回目） | 4.6 倍 | 1.4 倍 |
| 3,000 行（107 KB） | 927〜934 / 584〜587 ms | 421〜429 / 157〜171 ms |
| 300 行（9 KB） | 343〜356 / 52〜55 ms | 249〜252 / 15 ms |
| **40 行（770 B）** | 81〜84 / 1 ms | **100〜101** / 0 ms |

**冷えた 1 回目の小さいファイルだけ遅くなる**（40 行で +17〜19 ms。#1935 で 50 行以下は元の正規表現で塗る形にして解消）。書き換えた正規表現 1 本ごとに
前置きの下請けエンジン（regex-automata）が 1 つ増え、そのコンパイルの固定費（約 0.15 ms × 1 行目で
使う 106 本）が乗る。構文セットの解放（#815。30 秒の猶予）の後に取り直したときも同じ。100 行
前後から先は 1 回目でも速く、2 回目以降（編集中の差分の塗り = #1648 / #1660 の 1 行あたりの
費用）はどの大きさでも速い。手元の実在の型定義（vite / babel / next / playwright / preact /
DOMPurify）でも 2 回目が 2.6〜7.3 倍速く、塗りの全記録は 1 行残らず一致した。

### #1935: 21 構文へ広げた（2026-10-31。ビルド時の書き換え + 行数での使い分け）

#1917 の手法は一般的で、ほかの言語も「当たらない行で VM が回る」形が支配的だった。段 1 で言語ごとに
1 MB の塗りの所要・冷えた 40 行・書き換えの費用・損益分岐を測り、**1 MB で 15% 以上かつ 50 ms 以上
短くなる 19 言語**を TS / TSX に足した（`syntax_mirror::TARGETS`）。JSON / TOML は VM で走る正規表現が
ほぼ無く（5 / 30・3 / 73）1 MB でも変わらないので外した。計測していない構文（PHP・Objective-C・
Scala ほか）は広げていない。

| 言語 | 1 MB の冷えた 1 回目（前 → 後） | 冷えた 40 行（元 → 前置き付き） | VM 行き / 書き換え | 書き換えの費用 | 損益分岐 | 元で塗る上限 |
|---|---|---|---|---|---|---|
| TS / TSX（#1917） | 5.90 → 1.80 秒（#1917・この PR では変えない） | 75.6 → 91.7 ms | 573 / 425 | 34.3 ms | 約 50 行 | 50 行 |
| JavaScript | 3.77 → 1.88 秒（-50%） | 50.7 → 61.8 ms | 224 / 221 | 4.7 ms | 約 350 行 | 400 行 |
| C# | 3.16 → 1.03 秒（-68%） | 57.9 → 76.2 ms | 172 / 170 | 11.8 ms | 約 250 行 | 400 行 |
| C++ | 3.01 → 1.65 秒（-45%） | 40.5 → 46.9 ms | 217 / 217 | 4.7 ms | 約 500 行 | 800 行 |
| Ruby | 2.42 → 1.68 秒（-31%） | 17.0 → 23.0 ms | 93 / 89 | 3.2 ms | 約 300 行 | 400 行 |
| Perl | 2.32 → 1.82 秒（-22%） | 13.5 → 20.1 ms | 149 / 128 | 3.9 ms | 約 1,000 行 | 1,600 行 |
| Go | 1.89 → 1.24 秒（-34%） | 13.4 → 17.1 ms | 100 / 100 | 2.1 ms | 約 250 行 | 400 行 |
| Python | 1.86 → 1.20 秒（-36%） | 18.3 → 25.7 ms | 116 / 115 | 4.4 ms | 約 500 行 | 800 行 |
| Swift | 1.67 → 0.92 秒（-45%） | 8.0 → 12.6 ms | 50 / 49 | 1.0 ms | 約 200 行 | 400 行 |
| C | 1.64 → 0.93 秒（-43%） | 7.4 → 13.2 ms | 142 / 140 | 3.5 ms | 約 600 行 | 800 行 |
| CSS | 1.31 → 0.86 秒（-35%） | 13.1 → 19.0 ms | 112 / 110 | 5.8 ms | 約 1,300 行 | 1,600 行 |
| Rust | 1.27 → 0.69 秒（-45%） | 14.4 → 17.9 ms | 97 / 97 | 2.4 ms | 約 300 行 | 400 行 |
| Java | 1.03 → 0.75 秒（-27%） | 11.1 → 16.8 ms | 92 / 92 | 2.3 ms | 約 600 行 | 800 行 |
| Lua | 1.00 → 0.47 秒（-53%） | 0.5 → 1.4 ms | 80 / 78 | 1.5 ms | 約 400 行 | 800 行 |
| SQL | 0.92 → 0.46 秒（-50%） | 19.6 → 29.5 ms | 22 / 22 | 1.0 ms | 約 400 行 | 800 行 |
| bash | 0.85 → 0.65 秒（-23%） | 19.6 → 21.8 ms | 49 / 38 | 2.0 ms | 約 400 行 | 800 行 |
| YAML | 0.76 → 0.55 秒（-28%） | 4.8 → 4.9 ms | 6 / 5 | 0.7 ms | 約 100 行 | 200 行 |
| Markdown | 0.71 → 0.53 秒（-25%） | 52.6 → 56.7 ms | 128 / 73 | 4.3 ms | 約 700 行 | 800 行 |
| HTML | 0.41 → 0.30 秒（-27%） | 9.2 → 10.6 ms | 22 / 22 | 1.5 ms | 約 800 行（JS / CSS の埋め込み込みで 8,000〜12,000 行） | 10,000 行 |
| JSON | 0.24 → 0.24 秒（+0%） | 1.5 → 1.9 ms | 5 / 5 | 0.2 ms | なし | **外す** |
| Kotlin | 0.17 → 0.10 秒（-38%） | 1.7 → 3.6 ms | 29 / 23 | 0.9 ms | 約 400 行 | 800 行 |
| TOML | 0.14 → 0.14 秒（+1%） | 2.8 → 3.1 ms | 3 / 3 | 0.5 ms | なし | **外す** |


- 1 MB の冷えた 1 回目: アプリの経路（`preview::highlight_text`）・release・`TAKO_1935_LEGACY=1`（前 = #1917 の状態）と
  プロセスごとに交互に 3 回の中央値（3 回の幅は前後で重ならない）。入力は手元のコードを 1 MB まで繰り返した一時ファイル。
  C++ は C の文脈を取り込むので、C も書き換えた分だけ 1 構文ずつの下調べ（-25%）より縮む
- 冷えた 40 行: 構文セットを毎回作り直して先頭 40 行を塗る（5 回の中央値。TS は 7 回）。#1935 の形では
  「元で塗る上限」以下は元の正規表現で塗るので、この増分は乗らない（下の「小さい入力は…」）
- 書き換えの費用: 実行時に書き換えたときの release の所要（#1935 からはビルド時に払う）。
  損益分岐: 冷えた構文セットで先頭 n 行を塗る所要が逆転する行数（10〜3,200 行を 5 回ずつ。TS は 20〜300 行を 7 回ずつ）

**採った組み込み方 = ビルド時の書き換え**（`build.rs` の `generate_prefiltered_syntaxes`。書き換えの本体
`src/syntax_rewrite.rs` と直列化の鏡 `src/syntax_mirror.rs` を `#[path]` でアプリと共有する）:

- 実行時に書き換えると、全 214 構文で release 約 340 ms（正規表現 21,996 本のうち VM 行き 8,489 本）・
  debug はその約 10 倍かかり、起動のたびに払う。構築中の `OnceLock` を UI が待つ時間にもなる。
  構文ごとに初めて使うときに書き換える遅延方式は、1 回目の塗りから効かせるには構文セットの
  差し替え（他の言語のコンパイル済みの正規表現とエディタの行状態を捨てる）と、background の経路だけ
  書き換えを待つ仕組みが要る
- #1917 が採らなかった理由（ビルド依存の二重コンパイル）は当たらなかった。ビルド依存の syntect
  （`yaml-load`）が fancy-regex / bincode / flate2 / regex-syntax をホスト向けに既に引いていて、
  増えるコンパイルは two-face だけ。ビルドスクリプトの実行は debug で 0.15 → 0.77 秒
- 起動時は書き換え済みの文脈（`OUT_DIR/prefiltered-syntaxes.bin` = 257,095 B。配布バイナリに入る）を
  土台の同じ構文へ差し込むだけ（release 15〜17 ms・専用スレッド。#1917 は 34〜36 ms）。差し込む前に
  土台の文脈の指紋（長さ + FNV-1a）が生成したときと同じかを確かめ、違えば（two-face の版のずれ）
  その構文は元のまま使う
- 生成は入力（two-face と書き換えのコード）だけで決まる。2 回のビルドで生成物の sha256 が一致し、
  単体テストが「今のコードで作り直したものと 1 バイトも違わない」を見る
- アプリ本体は書き換えない（`mod syntax_rewrite` はテストのときだけ入る）。fancy-regex /
  regex-syntax / flate2 はアプリの直接の依存から外し、ビルド依存とテスト依存へ移した
  （syntect 経由で同じ版が入るので Cargo.lock と THIRD-PARTY-LICENSES.md は変わらない）

**小さい入力は元の正規表現で塗る**（`syntax_prefilter::plain_max_lines`。表の「元で塗る上限」）:

- 前置き 1 本ごとに下請けのエンジン（regex-automata）のコンパイルの固定費（約 0.07 ms + 前置きの
  長さに比例する分。Rust の 97 本で +6.7 ms・C# の 170 本で +27.6 ms）が冷えた 1 回目に乗り、
  小さい入力では探索で取り返せない（上の表の「冷えた 40 行」）。チャットのコードブロック
  （`chat_md_blocks`）・LSP のホバー・エディタの全文の塗り直し（5,000 行以下 = #1660）は
  UI スレッドで塗るので、上限以下の入力は元の正規表現の構文セットで塗る
- 上限は構文ごと（損益分岐は TS 約 50 行〜CSS 約 1,300 行と幅が広く、1 つにそろえると TS の
  300 行が冷えた 1 回目で 248 → 344 ms と #1917 より遅くなった）。TS / TSX は #1917 から全入力を
  前置き付きで塗っていたので損益分岐ちょうどの 50 行。ほかは #1935 より前は全入力を元の正規表現で
  塗っていたので、損益分岐の計測で前置き付きがはっきり速くなった最初の行数にした
  （それ以下は #1935 より前と同じ = どの大きさでも遅くならない）
- 埋め込みの前置きのコンパイル費も冷えた 1 回目に乗る。HTML は HTML だけを書き換えた下調べでは約 800 行で
  得になるが、中の JS / CSS も書き換えた形を 1 ファイル 1 プロセスで測ると 1,001 行 96 → 120 ms・
  4,000 行 134 → 147 ms・8,000 行 174 → 176 ms・12,000 行 214 → 206 ms で、上限を 10,000 行にした
  （5,000 行までのエディタの全文の塗り直し = UI スレッドは元の正規表現のまま）
- 対象外の構文は 10,000 行（自身の正規表現は 2 つの構文セットで同じで、効くのは HTML 系・PHP・
  テンプレートの中の JS / CSS / HTML などの埋め込み = HTML と同じ形）
- TS を埋め込む Svelte / Vue Component は、#1917 から中の TS を全入力で前置き付きで塗っていた。全部を
  前置き付きにすると中の CSS / JS のコンパイル費で冷えた 1 回目が #1917 より 10〜20 ms 遅くなる
  （DOMPurify の TS を `<script lang="ts">` に入れた合成の SFC の実測）ので、TS と同じ 50 行を超えたら
  **TS / TSX だけ前置き付きの構文セット**（`Variant::TsOnly` = #1917 と同じもの）で塗る。TS を埋め込む
  対象外の構文は単体テストが two-face から洗い出して表と突き合わせる（ほかは文書の中のコード片を持つ
  Typst だけで、対象外の既定のまま）。合成の SFC（89〜3,049 行）を 1 ファイル 1 プロセスで #1917 の状態と
  交互に 7 回測ると冷えた 1 回目の差は −3〜+4 ms（ばらつきの範囲）。確実に増えるのは 2 つ目の器を載せる
  約 0.7 ms と、TS だけ前置き付きのバイト列を作る 1.6 ms（プロセスで 1 回）
- 境目 +1 行（前置き付きで塗り始める最小の入力）の冷えた 1 回目は、1 ファイル 1 プロセスで
  `TAKO_1935_LEGACY=1` と交互に 5 回測った中央値で、HTML 以外の広げた 18 言語が #1917 の状態（元の正規表現）と
  同じか 1〜15 ms 速く、HTML（10,001 行）は 194 → 195 ms。2 回目は 1.3〜3.3 倍速い。TS / TSX の 51 行は
  前後とも前置き付きで変わらない（124 → 126 ms・126 → 126 ms）。40 行の TS / TSX は元の正規表現へ戻るので
  100 → 83 ms・103 → 85 ms（#1917 の「小さいファイルの冷えた 1 回目だけ遅くなる」が消える）
- `SyntectHighlighter` は元の構文セット（構文の解決にも使う）を持ち、前置き付き（全部 / TS だけ）は
  大きい入力を初めて塗るときに `OnceLock` で載せる（`syntax_prefilter::Variant`）。どの構文セットも
  正規表現の文字列だけが違い、構文・文脈の並びと番号は同じ。エディタの行状態（#1648）はどの種類で
  塗ったかを持ち、境目を跨いだら全文へ戻る
- 常駐は起動時に作る 2 つの構文セットのバイト列（全部前置き付き 1,028,802 B + 元 972,823 B。#1917 は
  TS だけ前置き付きの 1,037,365 B だけ）で +0.96 MB。TS だけ前置き付きのバイト列（997,813 B）は
  Svelte / Vue の大きい入力を初めて塗るときに元のバイト列へ差し込んで作る（release 1.6 ms・塗りの初回は
  background）。器（`SyntaxSet`）は使う種類の分だけ載り、#815 の解放で一緒に手放す

A/B は `TAKO_1935_LEGACY=1`（#1917 の状態 = TS / TSX だけ前置き付きを全入力で使う）。
`TAKO_1917_LEGACY=1` は書き換え前（土台そのもの）。

### 回帰検出

- 単体（`syntax_prefilter::tests` / `syntax_rewrite::tests`）: 書き換えた正規表現がすべてコンパイル
  でき、対象の構文ごとの見本（`tako-app/testdata/syntax-samples/`）の全行・4 つの開始位置で元と同じ
  位置・同じグループで一致する / 対象の全構文の見本の塗りの全記録（スコープ操作と色）が前後で一致
  する / 対象外の構文は 1 バイトも変えない / **重い正規表現 8 本（文脈名で名指し）が当たらない行で
  本体を試さない**（fancy-regex の `backtrack_limit` を二分探索したバックトラック回数 = 決定的な量が
  「行の長さ + 2」以下）/ VM 行きの 7 割以上を書き換える（#1935 時点で 2,214 / 2,473）/ 条件の
  文字クラスは元の上位集合 / ビルド時の生成物が今のコードで作り直したものと 1 バイトも違わない /
  土台の文脈の指紋が違う構文は差し込まず元のまま塗る / 後方参照などで書き換えられない正規表現は
  元の文字列のまま混ざる / 2 つのスレッドから同時に初めて取っても差し込みは 1 回 / 小さい入力は元・
  大きい入力は前置き付き・Svelte / Vue は TS だけ（`preview` 側は境目の両側で色が同じ・エディタは境目を
  跨いだら全文へ戻る）/ 元で塗る行数は構文ごと / TS を埋め込む対象外の構文は表にある（two-face から洗い出す）
- 番犬 `issue1917_ts_highlight_prefilter_watchdog`（6 規則。`file:line` で名指し）: 構文セットを
  two-face から直に読む形へ戻る / 対象から計測で選んだ構文が抜ける / fancy-regex が 2 版になる /
  往復検査・指紋の照合・構造の検証が消える / 書き換えがビルド時でなくなる（アプリ本体が書き換える）/
  全文・エディタの塗りが行数で構文セットを選ばなくなる
- `TAKO_1917_LEGACY=1`（書き換え前）・`TAKO_1935_LEGACY=1`（#1917 の状態）で同一バイナリの A/B を
  取れる（単体が名指しで落ちる）。計測は
  `TAKO_1917_PERF_FILES=a.ts:b.rs [TAKO_1917_PERF_COMPARE=1] cargo test -p tako-app --release -- --ignored perf_1917`
  （`COMPARE` は塗った構文の全記録を書き換え前と 1 行ずつ比べる）、言語ごとの効き目の下調べは
  `perf_1935_言語ごとの効果`（`TAKO_1935_SURVEY_ALL=1` = 全構文の正規表現の数と書き換えの費用 /
  `TAKO_1935_SURVEY_FILES=<構文名 TAB 入力の表>` = 1 MB の前後と冷えた 40 行 / `TAKO_1935_CROSS=10,40,…` =
  損益分岐 / `TAKO_1935_COMPILE=Rust,…` = 前置きのコンパイルの費用）

## undo 履歴は差分で持つ（#1651。2026-09-23）

編集のたびに `self.text.clone()` を積んでいたので、**1 打鍵 = 本文 1 本ぶん**の常駐が
増えた。release 実測で 1 MB のバッファへ 1000 打鍵すると RSS 6.1 → 1028.1MB
（増分 1022.0MB）。上限が「操作数 1000」だけで、バイト数の予算が無かったのが効いた。

- 履歴 1 件は `EditDelta`（`start` / `before` / `after` + 編集前後のカーソル・選択・改行コード）。
  undo は `before` を、redo は `after` を同じ位置へ当て直すだけなので、1 打鍵の記録は
  数十バイトで済む。**undo すると差分は redo 側へ移るだけ**なので往復で履歴は増えない
- **本文を書き換える口は `apply_edit` 1 本**。ここを通らない書き換えは履歴に載らない
  （= undo で戻らない）ので、番犬が `self.text` への直接の書き換えを file:line で名指す。
  差し替え・削除・全置換・全文差し替えもすべて「範囲 + 置換文字列」へ畳んである
  （全置換は**最初のヒットから最後のヒットまで**だけを触るので、全文 2 本にはならない）
- **連続タイプは 1 塊**。まとまる条件は「塊が開いている・同じ種類・位置が連なる・
  前回から 500ms 以内・改行をまたがない」で、カーソル移動 / 保存 / undo / redo が塊を閉じる。
  500ms は自動保存のデバウンス（FR-3.5）と揃えてあるので、「保存が走るほど手が止まった」
  ところが切れ目になる
- **時間の判定は注入できる時計**（`manual_millis`）を通す。実時間で比べるテストは負荷で
  反転する（`conventions.md`「効果を測る単体テストは実時間で比べない」）ので、
  「時間が空くと切れる」は仮想時刻 + 塊の数（状態値）で固定してある。実時間側は
  プロセス開始からの経過 = `Instant` の起点を 1 つ持って引く（`Instant::now() - Duration`
  は書かない = #1627）
- **上限は操作数（1000）とバイト数（8MiB）の先に効いたほう**。1 操作で本文 2 本ぶんを
  積む編集があるので操作数だけでは上限にならない。単独で予算を超える編集でも
  **直前の 1 件は残す**（上限を厳密に守ることより、直前の操作を取り消せることを採った）
- **改行コードも差分が戻す**。`set_text` はファイルの流儀を取り直すので、これを戻さないと
  undo した後の Enter が別の改行を挿す（#1650 の契約）
- 回帰検出は番犬 `issue1651_undo_delta_watchdog`（5 規則）と `text_edit` の単体
  （まとまる / 切れるの 7 本・予算 3 本・ランダム編集列 200 手 × 4 シードを undo で
  全部戻すと**元の本文とバイト一致**）

## 行・桁で指す編集 API と文書の版（#1658。2026-09-24）

外（CLI / MCP）から編集する口は `PreviewApply { text }`（全文置換）の 1 つだけだった。
5,000 行のファイルの 1 行を直すのに本文を丸ごと IPC で送り、`set_text` なので
カーソルは末尾へ飛び、undo も全文 1 個になっていた。**GUI でできて AI にできない
操作がある**状態で、設計原則 5 の穴だった。

- **座標の正本は `tako_core::text_edit::TextPosition`**（行 1 始まり / 桁 0 始まりの
  行内 UTF-8 バイト）。向きが違うのは意図で、行は**人と AI が読む行番号**
  （エディタ・`grep -n`・コンパイラ診断がすべて 1 始まり）、桁は**本文を切るバイト位置**
  （`&text[..column]` がそのまま通る）。dispatch / CLI / MCP はこの 1 つの型を通る
- **`行:桁` の綴りを解くのは CLI の入口だけ**。protocol と MCP は数値をそのまま運ぶので、
  「`3:0` をどう読むか」が経路ごとに割れない
- **解けない指定は丸めずに拒否する**。`resolve_position` は `min` / `snap_cursor` を
  通さず、0 行目 / 範囲外の行 / 行の長さを超えた桁 / 文字の途中 / 逆順の 5 つを
  `RangeEditError` で返す（本文は 1 バイトも触らない）。丸めると送り手の思っていない
  場所が変わるので、版で競合を弾いても意味が無くなる。桁の上限は**その行の改行を
  除いた長さ**なので、CRLF の「CR と LF のあいだ」はそもそも指せない（#1650 の契約）
- **版（`TextBuffer::version`）は本文が変わるたびに 1 つ増える**。GUI の打鍵も dispatch の
  編集も同じ書き換え口を通るので、**どちらで変わっても進む**。undo / redo でも
  **戻らずに進む**（戻すと「別の中身なのに同じ版」ができて楽観ロックが効かない）。
  カーソル移動は本文を変えないので進まない。進める場所は `bump_version` の 1 つだけで、
  散らばりは番犬が file:line で名指す
- **`expected_version` は任意の楽観ロック**。読んだ版を渡せば、間に GUI の打鍵や別の
  エージェントが編集していたときに何もせず失敗する。これは LSP（#1007 S1）の
  `didChange` が要求する文書の版の前払いでもある。**UTF-16 の桁へは変換しない** ——
  LSP の `positionEncoding` 既定は UTF-16 だが、変換の責務は LSP クライアント側に置く
  （編集 API は本文のバイト列を扱う層で、ここで UTF-16 を持つと本文を触るたびに
  再計算が要る）
- **応答は `dispatch::preview_edit_reply` の 1 実装**が組む。`document` として
  `version` / `line_count` / `bytes` / `line_ending` / `cursor` / `selection` /
  `undo_depth` / `undo_history_bytes` を載せ、**編集系の応答すべて**
  （`PreviewEdit` の状態取得を含む）に付く。アームごとに `json!` を書くと
  「新しい編集口だけ版を載せ忘れる」形になるので、番犬がアーム本体の直書きを落とす
- 回帰検出は番犬 `issue1658_edit_range_watchdog`（7 規則。1:1 配線 / 応答の 1 実装 /
  版の進め方 / 丸めない解決 / 「本文を変える公開 API はすべて版を進める」の挙動検査 /
  `&mut self` の公開 API の棚卸し / 1 行の差し替えが全文置換の 1/100 未満というバイト数）と
  `tako_core::text_edit` の単体（境界 5 種・版の単調増加・楽観ロック）。実経路は
  `scripts/test-edit-range-1658.sh`（隔離 GUI で 5,000 行の 1 行を差し替えて他の行の
  バイト一致まで見る。CI には載せない）

## LSP クライアントの基盤（#1678。2026-09-26）

言語サーバと会話できる状態までを持つ層で、**言語機能は 1 つも出さない**（#1679 以降の
スライスがこの上に乗る）。実装設計の正本は `.agent/plans/2026-09-lsp-s1.md`（§18 に着地時の差分）。

- **置き場**: 純粋部分は `tako_core::lsp`（`position` = UTF-8 ⇄ UTF-16 の変換と行の区切りの 1 実装 /
  `servers` = 検出表 / `root` = ルート検出 / `state` = 状態機械 / `sync` = `didChange` の中身）、
  プロセスと I/O は `tako_control::lsp`（`rpc` / `server` / `manager` / `diagnostics` / `text`）。
  **GPUI 依存は tako-app だけ**のまま。manager の実体は GUI が 1 つ持ち、CLI / MCP は
  dispatch → `SystemHost::lsp` で同じ 1 つを触る
- **並行モデル**: 1 サーバ 3 スレッド（writer / reader / stderr）と std の `sync_channel`。
  tokio も GPUI の executor も使わない（「IPC トランスポート」節と同じ形。`Cargo.lock` の
  tokio 0 件は番犬が固定）。送信キューは 256 件で頭打ちにし、UI スレッドは `try_send` で
  待たない。S1 は UI へ上げる受信が無いので、診断は reader が manager の表へ直接書く
  （**UI へのキューは描画する #1679 が足す**）
- **UI スレッドで待たない**: 打鍵のたびに通る `LspManager::sync` はロックを短く取って
  キューへ積むだけ。実行ファイルの解決（unix はログインシェル）・spawn・initialize・
  shutdown は専用スレッド、dispatch の `LspServer` は `prepare_offload` で background へ出す
- **同期**: 編集セッション（`preview::EditState`）が `DocLink` を持ち、
  `refresh_preview_from_editor` の 1 か所で同期する（打鍵・undo・CLI / MCP の編集が
  すべて通る）。`didChange` は**送った本文の写しとの差分**で、同期の合間に編集が
  溜まっても 1 件で正しく当たる（`EditDelta` は非公開で、写しは再起動後の `didOpen` にも要る）。
  セッションが落ちると `DocLease` の Drop で `didClose`
- **寿命**: 状態機械は純粋関数（`Lifecycle::step`）で、manager は返ってきた `Action`
  （Spawn / Respawn / Shutdown / ScheduleRestart）を実行するだけ。世代（spawn のたびに進む）で
  古いスレッドからの知らせを捨てる。子は Drop / 終了経路で kill し、kill -9 で親が落ちた
  ときは stdin の EOF でサーバが自分で終わる（`issue1678_lsp_e2e` の `親が落ちたら偽サーバも終わる`）
- **ログ**: perf.log は要求の method 名・所要・結果の種別、persist.log は起動 / 終了 /
  停止の回数だけ。stderr の直近 50 行はメモリに持ち、`tako lsp logs` で求められたときだけ返す

### 診断の描画（#1679。2026-09-27）

- **正本は manager の URI ごとの表 1 つ**（`tako_control::lsp::diagnostics`）。publish を受けた
  reader スレッドがその場で **サーバへ送った本文の写し**を使って tako の座標へ写す
  （`LineIndex` で行頭を 1 回だけ数える）。波線・右パネル・`tako lsp diagnostics` /
  MCP `tako_lsp` は全部これを読む（GUI の絵と CLI の答えが食い違う経路が無い）
- **UI へのキュー**: 設計書 §2 / §18 の bounded 128。運ぶのは URI だけで、中身は受けた側が
  表から読む（同じ URI が何度来ても最新を 1 回読めば済む）。満杯なら捨てて印を立て、
  UI は印を見て全部を読み直す。受信ループは届いた分を上限まで 1 回の `update` に畳む
  （= 1 フレームで処理する件数の上限）。`EditState::diagnostics` は表の `Arc` を共有する写しで、
  **描画のたびにロックを取らない**
- **波線**: `preview_code_line_sel` が `HighlightStyle.underline { wavy: true }` を積む
  （範囲は描く文字列そのものから `diagnostic::line_spans` で切る）。gpui は波を下線の原点
  （ベースライン + descent × 0.618）から太さの 3 倍の高さに描く。コードプレビューの行は
  21px（端末の 17px より行間がある）なので波は行ボックスの中に収まり、#797 の
  「行ボックス端の content mask に切られる」は起きない。行ごとの `overflow_hidden` も無い
  （`gpui::list` の mask はリスト全体の矩形）。visual-test `preview-code` の 2 枚目が
  振れ幅（3.0px）と最後の 1 文字の下のインクで固定する
- **pull 型は使わない**: 申告しなければサーバは push を続ける。flycheck は push だけで、
  pull はタイマーが要る（#772 と衝突）。判断の経緯は FR-3.30

### 定義ジャンプ（#1680。2026-09-27）

- **3 段で 1 本**: 準備（UI スレッド。引数の検査）=
  `dispatch::lsp_goto_prepare` → 問い合わせ（background。位置を**サーバへ送った写し**で UTF-16 の
  桁へ直し（#1769）、サーバの起動と応答を上限つきで待つ）=
  `LspGotoJob::run` → `LspManager::goto` → 着地（UI スレッド）= `dispatch::lsp_goto_land`。
  GUI の ⌘クリック（`lsp_goto_ui.rs`）も IPC / MCP も同じ 3 段を通り、UI 層は着地を持たない
  （番犬 `issue1680_lsp_goto_watchdog`）
- **offload の続き**: 着地はペインを開く = workspace を変えるので background では行えない。
  `OffloadJob::run_staged` が `OffloadOutcome::OnUi(OffloadContinuation)` を返せるようにし、
  受け口（IPC ループ）は背景の結果を**前景の別タスク**で `finish_offload` へ渡す
  （受信ループそのものは待たない = 未応答の上限まで他の IPC を詰まらせない）。
  dispatch 後の後処理（ハイライト・読み込み・自動保存・保存・強制描画）はループから
  `TakoApp::after_dispatch` へ切り出し、続きの着地も同じ後処理を通す（#1370 / #973 の番犬が追従）
- **一時的な didOpen**: 編集モードでないプレビューは `DocLink` を持たないので、問い合わせの
  あいだだけ manager の `open` で文書を開き（本文は編集セッションの全文かディスク）、lease の
  Drop で `didClose` する。起動中なら `READY_POLL`（20ms）で状態を読み直して握手と `didOpen` の
  完了を待つ（待つのは問い合わせ中だけ = アイドル時の無送信 #772 は保つ）
- **着地の規則**は `tako_core::lsp::goto::plan_landing`（純粋関数。同じファイル → 使い回し →
  新しいペイン）。開くのは FR-3.27 と同じ `open_file` で、起点は `JumpFrom::Pane`（問い合わせた
  ペイン）。行を指定して**いま表示している同じファイル**を開くときは `set_preview` を呼ばない
  （`same_document`。読み直すと編集セッションを捨て、未保存なら断られる）。編集中の着地は
  `reveal_preview_line` がキャレットも置く（置かないと次の打鍵で追従 #1649 が引き戻す）
- **読み込み中の空の答え**: rust-analyzer は読み込みの前の問い合わせに空で答えるので、
  初期化で `experimental.serverStatusNotification` を申告し、`experimental/serverStatus` の
  `quiescent` を slot に持つ。空の答えのとき、読み込み中なら済むまで待って問い直す
  （`wait_loaded` → `Loading::Retry`）。状態を 1 度も送らないサーバは握手の直後
  `STATUS_GRACE`（2 秒）だけ待つ。`$/progress` は検査（`cargo check`）の進捗まで含むので待たない
- **応答の座標**: サーバの UTF-16 桁は、飛び先が開いている文書ならサーバへ送った写し、
  そうでなければディスクの中身で UTF-8 バイト（`tako edit replace-range` の桁）と文字数
  （`OpenFile` の桁）へ直す（`lsp::goto::locate`）

### 整形（#1683。2026-10-02）

- **3 段で 1 本**（定義ジャンプと同じ形）: 準備（UI スレッド）= `dispatch::lsp_format_prepare`
  （**編集モードへ入って**全文・版・範囲を採る。受け持つサーバが無い種類は入る前に `no-server`）→
  問い合わせ（background）= `LspFormatJob::run` → `LspManager::format` → 当てる（UI スレッド）=
  `dispatch::lsp_format_land` → `PreviewHost::apply_preview_changes`。GUI の ⇧⌘I / メニュー /
  パレット / ⌘S（`lsp_format_ui.rs`）も IPC / MCP も同じ 3 段で、UI 層は答えを当てない。
  準備が編集モードへ入る（= host を書き換える）ので `prepare_offload` は `&mut dyn ControlHost` を取る
- **サーバの写しを頼む本文へ揃える**（`Shared::align_shadow`）: 打鍵の直後で UI の同期がまだ・
  同じファイルの別のペインが後から編集した、のどちらでも答えの座標が頼んだ本文とずれる。
  揃えたら頼み、答えのあとで写しが変わっていれば `Stale`（manager）。当てる側は**頼んだときの版**と
  今の版を比べてもう一度 `stale` を判定する（打鍵が問い合わせ中に入ったとき）
- **当て方の正本は `tako_core::text_edit`**: `order_changes`（安定ソート → 重なり拒否 → 最小化）と
  `TextBuffer::apply_changes`（書き換えの箇所だけを `apply_edit` 1 回 = undo 1 回・版 1 つ。改行は
  バッファの流儀・カーソルと選択端は追従）。#1683 の当初は「最初の始まり〜最後の終わり」の 1 範囲へ
  まとめていた（あいだの本文も履歴に載る）が、10 MB の文書では 1 回で予算 8 MiB を超えたので、
  #1869 で差分 1 件に離れた箇所を並べる形（`EditDelta::spans`）へ寄せた（下の #1869 の節）
- **範囲の整形**は `lsp::format::restrict_to_range` が範囲の外を 1 バイトも変えない形へ収める
  （外が空白だけなら捨てる・空白以外なら全体をやめる）。能力（`documentRangeFormattingProvider`）が
  無ければ頼まない
- **保存時整形**は dispatch の `PreviewSave` の準備で挟む（`lsp_format_on_save_prepare`。条件が欠けたら
  `None` = 従来の同期の保存）。当てたあと `preview_save`（`PreviewSave` の同期経路と同じ 1 実装）で
  保存する。GUI の明示の保存（⌘S・見出しの「保存」ボタン = `save_preview_from_gui`。#3189）は `save_with_format` から
  同じ準備を通し、挟まないときだけ従来の保存へ落ちる。
  **自動保存（`run_autosave`）はこの経路を通らない**（番犬 `issue1683_lsp_format_watchdog`）

### S1 の続き（#1769。2026-09-27）

- **行の区切りは 2 種類**（正本 = `tako_core::lsp::position` の冒頭）: LSP の行は仕様どおり
  `\n` / `\r\n` / 単独の `\r`、tako の行は `\n`（単独の `\r` は行内の文字 = #1650）。
  実サーバは仕様どおりに数えない（実測: rust-analyzer と clangd の**問い合わせ**は `\n` だけで数え、
  clangd の**診断**・pyright・TypeScript は仕様どおり = 1 つのサーバの中でも食い違う）ので、
  **送る本文の単独の `\r` を `\n` に替える**（`wire_text` / `wire_range`。1 バイト → 1 バイトで
  UTF-16 の幅も同じ = 位置は 1 対 1）。写しと `TextBuffer` は替えない（保存はバイト一致）。
  先頭の BOM は送らない（#3190）: `TextBuffer::text` は BOM を含まず、開いていない文書をディスクから
  読むのも `lsp::manager::read_document`（同じ本文 = `text_edit::file_body`）の 1 つ。
  `didChange` は `\r` の直後から始めない（次の 1 バイトで `\r` が単独か `\r\n` の片割れかが
  変わる）。定義ジャンプの位置は写しの全文で数える（画面の 1 行だけでは単独 CR の後ろの行が分からない）。
  `lsp_position_of` / `wire_range` は打鍵のたびに文書の先頭から通るので、`\n` は一括の数え上げ・
  単独の `\r` は `\r` の在る所だけを見る（1 バイトずつ判定すると #1660 の 10 MB で差分同期の
  1 打鍵が末尾 5.3 → 8.0 ms・全文同期が 7.0 → 9.0 ms に重くなった = 合流で実測。答えは 1 バイトずつの
  定義と総当たりで一致）
- **1 URI = 1 文書を持ち手で共有**（`DocLease` = 編集セッション 1 つ）。`didOpen` は最初・`didClose` は
  最後の持ち手のときだけ。持ち手ごとに「最後に取り込んだ自分のバッファの版」を持ち、変わった持ち手
  だけが送る。版は文書ごとに単調（`max(バッファの版, 前 + 1)`）。GUI は加わった直後のペインへ表の
  診断をその場で読み込む（`sync_preview_lsp`。publish を待たない）
- **解決のキャッシュ**（`Inner::resolved`。ID ごと）: `servers` と起動が同じものを引く。鮮度は
  `tako_core::shell_activity::epoch`（`TerminalSession::process_osc_event` が cwd の変化・コマンドの
  終わりで進めるプロセス全体の番号）+ 見つかったパスの stat 1 回。`restart` が捨てる。無いものは
  `std::thread::scope` で並行して引く。ログインシェルは `platform::exe::find_with_timeout`
  （Code Runner の #1730 と同じ 1 実装。`probe` の上限つき。打ち切りは `Launch::TimedOut` =
  見つからないと区別して理由を返す）

### 補完（#1682。2026-10-02）

- **置き場**: 純粋部分は `tako_core::lsp::completion`（応答の読み取りと tako の座標への写し・
  スニペットの平文化・絞り込み `rank`・件数 `truncate`・キーの表 `route_key`・版の照合 `Session`・
  きっかけ `trigger_for`）、問い合わせと取り消しは `tako_control::lsp::manager` の
  `completion` / `resolve_completion` / `cancel_completion`、CLI / MCP の 3 段は
  `dispatch::lsp_completion_prepare` → `LspCompletionJob::run` → `lsp_completion_land`、確定は
  `dispatch::lsp_completion_apply`（GUI の Enter と CLI の `--choice` の 1 本）、画面は
  tako-app の `lsp_completion_ui.rs`
- **取り消しの列**（`Lane`。補完と説明の 2 列）: 列ごとに「生きている要求は 1 つだけ」を番号で持ち、
  新しい要求が来たら前の 1 つを `ServerProcess::cancel_request`（待ちの表から外して待ち手へ
  `Cancelled` を渡し、`$/cancelRequest` を送る）で捨てる。送る前に置き換わっていたら自分で取り消す。
  RPC 層には「送るだけで待たない要求」（`send_request` → `PendingCall` → `wait`）を足した
  （`request` はその 2 つの合成）
- **版の照合は 2 か所**: GUI の `Session::accept`（打鍵の番号と本文の版）と、manager の
  「送ったときの文書の版 = 答えが届いたときの版」（違えば `Edited`）。座標の変換（行頭の索引 =
  本文の長さに比例）は写しをロックの中で写し取ってから外で行う（打鍵の同期 `sync` を待たせない）
- **一時 didOpen は持ち手として加わる**（`Shared::join`）: 開いている文書へ問い合わせるときも持ち手を
  1 つ足して答えまで持つ。加わらずに相乗りすると、同じ文書への問い合わせが 2 本重なったとき先に
  終わった側の一時の持ち手が `didClose` を送り、後の側が答えの直前で文書を失う（定義ジャンプにも
  あった穴。`issue1682_lsp_completion` の `一時的に開いた文書は重なった問い合わせが終わるまで閉じない`）
- **一覧は `gpui::list`**（overdraw は 1 行）で、行の高さは一定（22px）なので選択に合わせた送りは
  先頭の行の番号だけで決める（`ListState::scroll_to_reveal_item` は測った高さで数えるので、
  まだ描いていない遠くの行 = 末尾から先頭へ回ったとき等でずれる）。組んだ行の数は `rows_built` に
  数え、visual-test `completion` が 1000 件で可視ぶんだけかを測る
- **複数範囲の 1 操作**: `TextBuffer::replace_position_ranges` は並べ方・重なり・最小化を整形（#1683）と
  同じ `order_changes` の 1 実装で決め（同じ位置への挿入は渡した順に並ぶ）、当て方も整形と同じ
  `splices_of` → `apply_edit` 1 回（#1869）。先頭の自動 import と下の方の語のような**離れた範囲**を
  差分 1 件に並べるので、あいだの本文は undo へ載らない。#1682 の当初は範囲ごとの差分を `chained` で
  つないでいたが、件数の上限（1000）でつながりの途中が捨てられうる・整形の 10 万箇所では 1 か所ずつ
  詰め直すと本文の長さ × 件数になるので、#1869 で 1 件に並べる形へ一本化した

### 右クリックメニューの言語サーバの項目（#1684。2026-10-02）

- **置き場**: 出し分けの純粋部分は `tako_core::lsp::menu`（`MenuItem` の 6 つ・`items`・`selection_covers`）、
  項目 → dispatch の対応（`action_of` / `item_request` / `item_args` / `NOT_IN_MENU`）は
  `tako_control::lsp::menu`、能力の読み口は `LspManager::menu_capabilities_now`（待たない）/
  `menu_capabilities`（握手を待つ）、準備と答えは `dispatch::lsp_menu_prepare` → `LspMenuJob::peek` / `run` →
  `LspMenuAnswer`、画面は tako-app の `lsp_menu_ui.rs`（本文の右クリック・握手待ちの 1 行・答えの差し替え・項目の押下）
- **能力はサーバの単位で読む**: 開いている文書なら文書の `ServerKey`、開いていなければ `open` と同じ規則
  （検出表 + `root::find_root`）でキーを作ってスロットを引く。握手済みのサーバは別のファイルの右クリックでも
  その場で答える（閲覧中の 2 回目以降は待たない）。まだなら定義ジャンプと同じ一時の didOpen で起こす
- **GUI と CLI / MCP の違いは待ち方だけ**: どちらも `lsp_menu_prepare` で材料を採り、同じ `items` で出し分ける。
  GUI は `peek` が決まればその場で、決まらなければ押せない 1 行で開いて `run` を背景で走らせ、番号（`lsp_menu_seq`）で
  まだ同じメニューが開いているかを見てから差し替える。CLI / MCP は offload で `run` を待つ
- **押したときは操作を持たない**: `item_request` が組む要求は CLI / MCP が組む要求と同じ（番犬が `item_args` を
  MCP の入口へ通して突き合わせる）で、定義ジャンプは `start_lsp_goto_request`（⌘クリックと同じ入口）、整形は
  `format_preview_request`（編集メニュー・⇧⌘I と同じ入口）へ渡す。押したときの位置と選択はメニューを開いた瞬間の値
- **行の高さを 1 つの定数に**: `PANE_MENU_ITEM_HEIGHT`（24px）で行を組み、見切れ判定の `pane_menu_size` も同じ
  定数で数える（以前は見積もり 20px・実高さ 23.5px で、項目の多いメニューを下端で開くと下へ見切れていた。
  visual-test `lsp-context-menu` の ⑥ が実矩形で四隅を見る）

### ホバー（#1681。2026-10-02）

- **置き場**: 純粋部分は `tako_core::lsp::hover`（`Hover.contents` の 3 形の読み取り・本文の上限
  `MAX_CHARS`・範囲の写し・能力）、問い合わせと取り消しは `tako_control::lsp::manager` の
  `hover` / `cancel_hover` / `has_document`、CLI / MCP と編集メニューの 3 段は
  `dispatch::lsp_hover_prepare` → `LspHoverJob::run` → `lsp_hover_land`（`show` なら
  `ControlHost::show_lsp_hover`）、画面は tako-app の `lsp_hover_ui.rs`。カードを出す口は
  `TakoApp::open_lsp_hover_card` の 1 本（マウス・メニュー・CLI / MCP の `show`）
- **乗せただけでサーバを起こさない**: マウスの要求は `HoverRequest::open = false` で、manager は
  開いている文書へ持ち手として加わる（`Shared::join`）だけ。GUI の入口も `has_document` で
  つながっていない文書では背景の問い合わせを立てない（なぞるたびにスレッドを起こさない）。
  明示の問い合わせ（CLI / MCP / メニュー）は定義ジャンプ・整形・補完と同じ `open_for_request`
- **取り消しの列は補完と同じ仕組み**（`Lane::Hover`。#1682 の `supersede` / `request_in_lane`）:
  次の語へ移った・カードを閉じたら前の要求を `$/cancelRequest` で捨てる。GUI 側は乗せ直すたびに
  進む番号と編集バッファの版で答えを照合する（打ち足した後の答えは語の位置がずれている）
- **描画は `md_view::render_block` の 1 実装**: Markdown は `preview::markdown_blocks` で
  ブロックにし、`md_view::render_blocks`（アップデート詳細の `render_document` と共有した並べ方）で
  1 ブロックずつ `render_block` へ通す。受け皿は読むだけの `ReadOnlyMdSink`（リンクの当たり判定の
  `TextLayout` を控える）。平文は段落 1 つに素の文字列 1 本（`StyledText` が改行で折る）
- **置き場は 1 フレーム目に測る**: Markdown の高さは組むまで分からないので、1 フレーム目は
  `invisible`（paint だけ止まり prepaint は走る）のまま `canvas` の prepaint で実寸を `Cell` へ書き、
  変わったら `cx.defer` で次のフレームを起こす（#684 の採取と同じ作法）。2 フレーム目から
  `hover_card_placement` が測った高さで上下を決める（真上へ返すときカードの下端 = 語の行の上端）。
  横は `compute_menu_position` のように返さず**ずらす**（返すと語の真下にカードが無くなり、語から
  カードへマウスを下ろす経路が切れる）
- **閉じる条件は描く直前の照合**（`hover_still_valid`）: ペイン・ファイル・版・語の行が描かれているか、
  マウスで出したカードは窓のマウス位置が語かカードの上か（スクロールで語が動いても同じ照合で閉じる）。
  メニュー / CLI で出したカードはマウスの位置でもフォーカスでも閉じない（CLI の `--show` は
  フォーカスが端末のまま出す）。どちらもカードの外の押下（`on_mouse_down_out`。押下は止めない）・
  そのペインでの打鍵・Esc で閉じる。重ね順は補完の一覧が手前。右クリックメニュー（#1684）を開いているあいだは
  出さない（カードはメニューより手前に積まれる = 出すと隠す）。メニューの項目のホバーは #1893 で足した（下）

### 取り消しの番号の取り口の一本化（#1909。2026-10-09）

- **競合**: 取り消し合う要求（打鍵の補完・説明の補い・マウスのホバー）は GUI が背景へ渡し、背景が走り出す
  までに隙間がある。番号を背景で取ると、その隙間に UI が出した取り消し（一覧を閉じた・語の外へ出た・語から
  外れた）を追い越して自分が最新になり、読み込みが済むまで待ち続ける（サーバが答えずに待たせていれば
  `pending_requests` にも残り、済んだ後に閉じた一覧の答えを受け取る）。#1893 でホバーだけ直していた
- **直し方**: 番号は UI スレッドで先に取る（`LspManager::reserve_completion` / `reserve_resolve` /
  `reserve_hover` → `CompletionRequest::ticket` / `resolve_completion` の `ticket` / `HoverRequest::ticket`）。
  背景は 3 つとも manager の `Shared::enter_lane` の 1 つの口から列へ入り、UI の番号があればそれを使う
  （無いときだけその場で取る = CLI / MCP は `superseding: false` なので列へ入らない）。`supersede(` を呼んで
  よいのは UI スレッドの口（`reserve_*` / `cancel_*`）と `enter_lane` だけ（番犬が他の関数の呼び出しを名指す）
- **観測**: 列へ入ってまだ答えを返していない数を `Inflight::running` に数え（置き換えでは消さない）、
  `tako lsp status` / MCP `tako_lsp_server` の `inflight`（`completion` / `resolve` / `hover`）に出す。
  取り消した古い要求が読み込み待ちに残っていれば 0 に戻らない
- **注入と A/B**: `TAKO_1909_INJECT_HOLD=<ファイル>` で背景の走り出しを合図まで止め（`enter_lane` の中で
  番号を決める前）、その間に UI の取り消しが入る順序をどの機でも作る（visual-test `completion-cancel`）。
  `TAKO_1909_LEGACY=1` は GUI が補完と説明の補いの番号を背景で取る #1909 の前の形

### ホバーの続き（#1893。2026-10-09）

- **入口は 1 本**: 編集メニュー・パレット・キー（⇧⌘H / Ctrl+Shift+H = `keybindings::hover_bindings`）・
  右クリックメニューの「ホバー情報を表示」（`MenuItem::Hover` → `item_request` = `LspHover { show: true }`）は
  どれも `TakoApp::request_lsp_hover`（CLI / MCP と同じ dispatch の 3 段）を通る。待つあいだはヘッダに
  「問い合わせています」（`lsp_hover_header_status`。定義ジャンプ・整形の `pending` と同じ欄）。
  本文の右クリックは待っているマウスのホバーを捨ててからメニューを開く（メニューはマウス移動を覆うので、
  捨てないとメニューを閉じた後に古い語のホバーが発火して明示のカードを置き換える）
- **本文の上限は出口ごと**: manager の答えは全文（`parse_response` は切らない）。カードは
  `open_lsp_hover_card` が `Hover::limited(Some(MAX_CHARS))`、CLI / MCP は `found_json` が `limit`
  （`hover::char_limit` = 省略 16,000 / 0 = 全文 / N）。manager で切ると `--full` が全文を返せない（番犬）
- **読み込み中のマウス**: マウスの要求も `wait_loaded` で待つ（#1869 の補完と同じ `abandoned` の組み立て）。
  GUI は `fire_lsp_hover` で `server_loading` を見て `LspHoverUi::loading`（番号と版）を立て、語の真下に 1 行
  （`render_lsp_hover_loading`。カードが無いときだけ描く・押下は通す）。答え・語の移動・閉じる・版の変化で下ろす。
  取り消しの番号は `reserve_hover` で UI スレッドが先に取り、`HoverRequest::ticket` で背景へ渡す（背景で取ると
  UI の取り消しを追い越して読み込みが済むまで待ち続ける）

### LSP の続き: 当て方の一本化と補完の読み込み中（#1869。2026-10-08）

- **差分 1 件 = 離れた箇所の並び**（`text_edit::EditDelta`）: `spans`（箇所ごとの開始位置・置換前後の
  長さ）+ 置換前 / 置換後の中身をつないだ 2 本の文字列。1 打鍵は 1 箇所で、まとめ（#1651）は 1 箇所どうし
  だけ。整形（`apply_changes`）と補完の確定（`replace_position_ranges`）は同じ `splices_of` で箇所の並びを
  作り、`apply_edit` を 1 回通る = undo 1 回・版 1 つ・あいだの本文は積まない。予算の勘定は中身 +
  箇所の表（1 箇所 24 バイト）。10 万箇所の整形で約 2.6 MB（#1869 前の 1 範囲は約 17 MB で予算 8 MiB 超え）
- **書き換えの原始操作は `splice_text` 1 本**: 1 箇所はその場で（`replace_range` + 行頭索引の
  `splice_line_starts`）、離れた複数の箇所は新しい本文を 1 回で組み直して行頭索引も作り直す
  （1 か所ずつだと箇所の数 × 本文の長さ）。呼ぶのは `apply_edit`（積む）/ `undo` / `redo`（`EditDelta::splices`
  で今の本文の座標へ直して戻す）だけ（番犬 `issue1651_undo_delta_watchdog` / `issue1869_lsp_followup_watchdog`）
- **補完の読み込み中の真因**（実測。rust-analyzer 1.95.0・std だけの新しいプロジェクト・250ms おきの
  問い合わせ）: 読み込みの前半（`quiescent:false` から約 0.8 秒）は補完に**即座に `null`**、後半（約 2.3 秒まで）は
  **答えずに待たせ** `quiescent:true` の直後にまとめて答える。`didChange` を挟んでも -32801 は出ない
  （ただし読み込み直し = `switch_workspaces` の最中に受けた要求は `-32801` で返る。扱いは #2673 =
  `.agent/plans/2026-09-lsp-s1.md` の 20-2 節）。tako は
  前半の `null` を 0 件として受け、**打鍵の要求（`superseding`）は読み込みを待たずに 0 件で返していた**
  （CLI / MCP だけが #1680 と同じく待って問い直していた）= tako 側が捨てていた
- **直し方**: 打鍵の要求も空の答えの後に `wait_loaded` で済むのを待って問い直す。待ちは
  `abandoned`（取り消しの列で置き換わった・一覧を閉じた・始めに居たほかの持ち手 = 編集セッションが全員
  抜けた）で抜ける（`Loading::Abandoned`）。上限に当たったら（空で答え続けた / 答えずに待たせた）
  `CompletionError::Loading`（`status: loading`）。読み込みを待ったら答えに `waited_for_loading`
  （JSON は `waited_for_loading_ms`）。判定は `slot_loading` の 1 実装（`quiescent:false`、または状態を
  まだ送らず握手から `STATUS_GRACE` 内）で、`tako lsp status` の `loading` も同じものを引く
- **GUI は表示だけ**: 打鍵の問い合わせを出す時点で `LspManager::server_loading`（起動中 or 読み込み中。
  待たない）が真なら、一覧の代わりに 1 行の「読み込み中」（`LoadingNote`）を語の頭の真下へ出す。
  その問い合わせの答えが届く・一覧を閉じる・語の外へ出る・ペインを閉じるで下ろす。一覧が出ている扱いに
  しない（5 キーを奪わない）。A/B は `TAKO_1869_LEGACY=1`（打鍵は待たない・出さない・整形も 1 範囲）

### 全文を 1 つの書き換えで返す整形を行ごとへ割る（#1899。2026-10-25）

- `apply_changes` は `order_changes`（並べる・重なりを拒む・同じ頭と尻を削る）の後、改行をまたぐ書き換えを
  `text_edit::line_split` で行ごとの置き換えへ割ってから `splices_of` → `apply_edit` 1 回へ渡す（undo 1 回・版 1 つは
  そのまま）。割るのは当てる段だけ（範囲の整形の `restrict_to_range` は割る前の答えで判定する = 結果は不変）
- 突き合わせは `text_diff::changed_regions`（共通の先頭・末尾を削る → 両側に 1 回ずつの行を目印に区間を割る =
  patience → 目印の無い区間だけ Myers。上限に当たった区間は丸ごと 1 区間）を、**行の前後の空白を除いた中身**を
  鍵に回す。中身の同じ行は頭の空白と尻の空白（改行を含む）を別々の置き換えに、中身の違う区間は頭から 1 行ずつ
  対にして余りを 1 か所で消す / 足す。当てた本文は割らないときとバイト一致
- 割ると 1 か所ごとに表（`DeltaSpan` 24 バイト）が増えるので、**割って undo の履歴が軽くなるときだけ割る**
  （rust-analyzer のようにもともと細かい差分を返すサーバの、改行をまたぐ数文字の書き換えは割らない）。
  GUI の再ハイライトの範囲（`preview.rs` の `changed_lines`）は本文の前後の比較で決まるので割り方には依らない。
  A/B は `TAKO_1899_LEGACY=1`

## 大きいファイルの編集（#1660。2026-09-27）

プレビューの読み込み上限（= 編集の上限）が 1 MB / 5,000 行で、tako 自身の `main.rs`（8 万行超）・
`dispatch.rs`（3 万行）が tako で編集できなかった。上限を **10 MB / 10 万行**（正本は
`tako_core::preview_limit`）へ上げ、上げたことで表に出た O(n) を潰した。全文読み込みは維持し、
表示は #821 の仮想リストのまま。

- **上限に当たったら理由と値を言う**: `Truncation`（`Bytes { size }` / `Lines { lines }`）1 つから
  フッタ（`ui_text::preview::tail_omitted`）・`tako edit start` のエラー（`edit_refusal`）・
  `tako edit` 応答の `limit`（`to_json`。`ControlHost::preview_limit` → `preview_edit_reply`）を
  組むので、画面と CLI と MCP が同じ文面になる。バイトの超過を先に見る（バイトで切った本文の
  行数は実数ではないので理由にしない）
- **編集開始の全文ハイライトを background へ**（5,000 行超 = 旧上限を超えた文書だけ。
  それ以下は #1660 前と同じ UI スレッドの同期）: `apply_editor_text` は全文が要るとき平文で組んで
  `SeedState::Wanted` を立て、`refresh_preview_from_editor` が材料を積み、render の入口
  （`drain_pending_editor_seeds`）が background で `seed_editor_highlight` を回す。戻ってきたら
  `adopt_editor_seed` が「塗った本文 → 今の本文」の差分だけを塗り足して取り込む（番号の違う
  古い結果は捨てる）。待つ間の打鍵は変わった行だけ平文で差し替える（syntect を通さない）。
  30 秒の構文セット解放（#815）で世代が変わったときも同じ経路へ倒す（同期で全文へ落ちない）
- **1 回の差分の塗りを 250 行で打ち切る**（大きい文書だけ）: #1648 の差分は「状態が収束するまで」
  走るので、先頭で `/*` を開く打鍵は末尾まで行く（10 万行で約 2 秒）。打ち切った後ろは
  文字だけ正しい行（前回の色 / 平文）にして background の塗りを待つ。打ち切った地点より
  上限以上先の編集は塗り直さない（毎打鍵 250 行ぶん払い続けない）。250 行は 1 フレームに
  収まる幅（1 行の塗りは 20〜60µs。1,000 行では重い区間で 62ms かかった）
- **`TextBuffer` の行頭索引**: 本文を書き換える 3 つの口（`apply_edit` / `undo` / `redo`）が
  `splice_line_starts` で追従させ、`line_byte_col` は二分探索・`offset_for_line_byte_col` /
  `line_count` は O(1)。表示中の行ごとのカーソル行判定・選択の往復・追従スクロールが
  文書の先頭から数え直していた（末尾で 1 回 1.5ms × 表示行数）
- **描画の下ごしらえ**: 行テキスト（選択・コピー・当たり判定の正）と行頭を毎フレーム全行から
  作っていた（10 万行で 7.2ms）。表示行の版（`PreviewState::content_rev`）が同じフレームは
  使い回し、打鍵 1 回ぶんは `EditState::line_splice`（差し替えた範囲）を写すだけ
  （`preview::code_line_texts`。結果は全行から作ったものと常に一致 = property テスト）。
  **行頭は出どころも鍵に含める**（`preview_line_cache_rev` = (表示行の版, バッファの版)）:
  行頭は検索ヒット（バッファのバイト位置）を行へ割り当てる座標で、編集セッションがあれば
  バッファの行頭索引、無ければ表示行から数える。閲覧中の ⌘F はセッションを生やすだけで
  表示行の版を進めないので、版だけを鍵にすると表示行から数えた行頭（CR を落とした行 + 1）が
  残り、CRLF の文書で強調が 1 行につき 1 バイトずつ手前へずれて末尾近くでは描かれなかった
  （#1800 / #1802 との合流で実 GUI で再現・番犬の規則 6）
- **IME の UTF-16 換算**: 打鍵のたびに文書の先頭から 1 文字ずつ復号していた（10 MB の末尾で
  3.9ms）。127 バイトずつ u8 で「文字の頭 + 4 バイト文字の頭」を数える形にした（0.38ms）
- **#1648 の穴を 1 つ塞いだ**: 変わった範囲の尻の一致行数（`changed_lines` の `tail`）が、
  共通の尻尾が**ちょうど行頭から**始まる旧本文の行まで数えていた。行の途中の改行を消す編集
  （Backspace で行をつなぐ・Enter の undo）で、再開地点の行（8 行ごと）かつ構文の状態が
  行頭と同じ（平文など）だと、つないだ行の表示が後半だけになっていた（本文と保存は正しい。
  main で再現を確認）。一致とみなすのを「手前の改行まで尻尾に入っている行」に限った

release 実測（合成 10 万行 / 10,000,000 バイト = 1 行 100 バイト・`perf_大きいファイルの編集計測`）:

| 項目 | 修正前 | 修正後 |
|---|---|---|
| 編集開始の UI 停止 | 2.24 s（全文を同期で塗る） | 7.5 ms（`TextBuffer::open` 5.8 ms + 初回 1.8 ms） |
| 全文の塗り | UI スレッド | background 2.26 s + 取り込み 5.9 ms |
| 1 打鍵（insert + 差分の塗り） | 中央値 1.9〜2.3 ms | 中央値 1.7〜2.4 ms・最悪 3.1 ms |
| 1 打鍵ぶんの描画の下ごしらえ | 毎フレーム 7.8 ms | 打鍵のフレームだけ 12 µs |
| 表示中 40 行のカーソル行判定（末尾） | 約 60 ms（1 回 1.5 ms × 40） | 0.9 µs |
| IME の UTF-16 換算（末尾） | 4.0 ms / 回 | 往復 0.9 ms |
| 最悪の打鍵（先頭で `/*`） | 末尾まで塗る（約 2 秒） | 4.2 ms（250 行で打ち切り） |
| undo 1 回 | 中央値 1.6 ms | 中央値 1.6 ms・最悪 15 ms（打ち切り） |
| 保存 | 13 ms | 14〜22 ms（10 MB の書き出し） |

実 GUI（release・tako-vd・`bash scripts/test-large-file-edit-1660.sh`。1 打鍵 = `dispatch_keystroke`
で打って 1 フレーム描き終えるまで）:

| 項目 | main.rs の写し（85,953 行 / 4.4 MB）LSP なし | 同・偽 LSP あり | 合成 10 万行 / 10 MB |
|---|---|---|---|
| 開く（dispatch + 1 フレーム） | 21 ms | 33 ms | 25 ms |
| 編集開始（dispatch + 1 フレーム） | 19 ms（旧経路 `TAKO_1660_SYNC_SEED=1` は 3,986 ms） | 20 ms | 20 ms |
| 全文の塗り（background） | 3.6 s | 4.0 s | 7.8 s |
| 1 打鍵 中央値 / 最悪（先頭・中央・末尾） | 3.2〜3.7 ms / 4.8 ms | 5.1〜5.5 ms / 6.6 ms | 3.3〜3.4 ms / 4.7 ms |
| Enter / Backspace 中央値 | 4.3〜5.7 ms | 6.1〜7.0 ms | 3.9〜4.7 ms |
| ⌘Z 1 回 中央値 / 最悪（33 回で元とバイト一致） | 4.7 / 5.5 ms | 6.7 / 7.6 ms | 4.4 / 4.7 ms |
| 保存 | 21 ms | 18 ms | 19 ms |
| RSS 表示 / 編集開始 / 打鍵後の増分 | +107 / +74 / +14 MB | +108 / +87 / +13 MB | +149 / +104 / +2 MB |

RSS の大半は表示行（`Vec<Line>` = span ごとに `String` を持つ）で、1 行 100 バイトの文書では
1 行あたり約 1 KB になる。

LSP を繋いだとき（偽サーバ・10 MB）の `LspManager::sync` は 1 打鍵あたり差分同期で中央値
3.8〜4.8 ms、全文同期で中央値 6.7 ms・最悪 11.4 ms（`issue1660_large_file_lsp_perf`）。
差分の突き合わせ（前回送った写しとの比較）と写しの更新が O(n) で UI スレッドに乗っている。
1 フレームには収まるので #1660 では直さない（直すなら差分を `TextBuffer` の編集から直接作るか、
突き合わせを writer スレッドへ出す）。

回帰検出は `preview::large_file_tests`（background の塗り・打ち切り・古い番号の破棄・
行をつなぐ編集・ランダム編集で表示の文字が常に本文と一致）・`text_edit` の行頭索引の
property テスト（置換の 4 条件 = 大文字小文字 × 単語単位と、本文を書き換える公開の口を
すべて混ぜる）・`preview_limit` の単体・番犬 `issue1660_large_file_edit_watchdog`・
実経路 `bash scripts/test-large-file-edit-1660.sh`（visual-test 節 `large-file-edit` と、
10 万行 / 10 MB の LF / CRLF の末尾近くで検索の強調・⌘ホバーの下線・診断の波線を実ピクセルで
数える `large-file-decor`）。

2 節が「読み取り表示の塗り」「編集開始の全文の塗り」の戻りを待つのは
`wait_for_background_highlight` の 1 実装で、**まだ走っているか**（`TakoApp::view_highlights_running`
= 起こした読み取り表示の塗りのうち戻っていない数 / `EditState::highlight_pending`）の間だけ待つ（#1890）。
debug（visual-test 入り）では 10 MB の 1 回の塗りが 427.6 秒かかる（release は 7.8 秒。#1901 で塗りの依存を
debug でも最適化した後は 18.8〜44.8 秒）ので、
旧の回数の窓（3000 回 / 6000 回 × 10ms）では debug の単独実行が節の入った時点から必ず落ちていた。
A/B は `bash scripts/test-highlight-wait-1890.sh`（遅れの注入 `TAKO_1890_INJECT=slow:<ミリ秒>`・
旧の窓へ戻す `TAKO_1890_LEGACY`）。

### 塗りの間は App Nap に間引かせない（#1916。2026-10-09）

「GUI 内の塗りはテストスレッドの 4〜8 倍遅く、回を追うごとに伸びる」の真因は 2 つの重なりで、
**実行器の優先度ではなかった**（GCD の既定キュー（QoS 0x19）と専用スレッド（QoS 0x15）で
同じ所要・同じ挙動）。実測は release・Apple M5 Max・10 MB（1 行 100 バイト × 10 万行）で、
`proc_pid_rusage` の P コアの時間と命令数を添えて切り分けた。

- **比べた入力が違っていた**: テストスレッド側の `perf_大きいファイルの編集計測` は main.rs 由来の
  行（3.3 秒・64 G 命令）、GUI 側の visual-test 節 `large-file-decor` は `let value_N = N; // ~~~`
  の行（11.9 秒・243.6 G 命令）。**同じ入力ならテストスレッド 11.9〜12.0 秒・間引かれる前の
  GUI 12.0 秒（P コア 99.7%）で差は無い**
- **App Nap**: 隔離 GUI は前面に出ないので、起動から約 30 秒でプロセスの優先度が 46 → 4 に落ち、
  以後の塗りは E コアへ寄せられる（26.9〜33.4 秒・P コア 0〜9%・塗り 1 本の命令数は同じ約 244 G）。
  「回を追うごとに伸びる」は時間が経って間引かれたから。利用者でも、別のアプリを前面にしている
  間に AI が `tako open` で大きいファイルを開くと同じことが起きる。起動時の
  `sleep_guard::disable_app_nap`（#173）は `defaults write /proc/<pid>/Info …` で、macOS には
  `/proc` が無いので一度も効いていなかった（`Could not write domain`。#1926 で消した = 次節）

塗りの background の closure（`spawn_highlight` / `spawn_editor_seed`）は塗る前に
`platform::user_work::UserWork` を握る。握っている間は `NSProcessInfo
beginActivityWithOptions:reason:`（`NSActivityUserInitiatedAllowingIdleSystemSleep` = 利用者が
待っている処理・アイドルスリープは妨げない）を保ち、重なった処理は数で束ねて OS への依頼を 1 本に
する（最初の 1 つで始め、最後の 1 つを落としたら終える = 塗りが終われば元どおり間引かれる）。
間引かれた後に握っても戻る（優先度 4 のプロセスで 12.1〜12.2 秒・P コア 99%）。macOS 以外は
何もしない（Windows の電力スロットリングは未実測）。塗りを途中で取り消す仕組みは無く、閉じた
ペインの塗りも最後まで走ってから依頼を手放す。

色が揃ったかは GUI の外から状態で読める: `tako edit` の応答（`preview_edit_reply`）は読み取り表示の
塗りが走っている間だけ `highlighting: true` を載せる（`ControlHost::preview_highlighting`。
編集開始の全文の塗りは `document.highlight_pending`）。回帰検出は番犬
`issue1916_highlight_app_nap_watchdog`（closure が握るか・activity の始め方と終え方・A/B の腕）と
`platform::user_work` の単体、実経路の A/B は `bash scripts/test-highlight-app-nap-1916.sh`
（間引かれたのを状態で待ってから塗り、P コアで走った比率で判定。旧挙動は `TAKO_1916_LEGACY=1`）。

**どの構文で塗ったかも GUI の外から読める**（#1948）: `tako open` の結果と `tako edit` の応答は
`file_type`（言語の同定の正本 `tako_core::file_type` の ID）と `syntax`（塗った構文名。
`ControlHost::preview_syntax`）を載せる。構文名は塗った時点で `PreviewState::syntax` へ記録し
（読み取り表示の塗り・ライブリロード・編集の塗りの 3 か所）、問い合わせは記録を先に見る =
**塗った後の問い合わせは構文セットを借りない**（借りると #815 の解放が問い合わせのたびに 30 秒延びる）。
記録が無い間（開いた直後の平文・大きい文書の全文の塗り待ち）だけ、塗りと同じ解決（同じ関数・同じ
1 行目）をその場で引く。この間は背景の塗りもすぐ構文セットを借りるので、常駐は変わらない。

### App Nap はアプリ全体では止めない（#1926。2026-10-09）

#173 の `disable_app_nap` は一度も効いていなかったので、「直してアプリの寿命の間止める」か
「消して利用者が待つ処理だけ止める」かを測ってから選び、**後者**にした。実測は release・
隔離 GUI（tako-vd・前面に出ない）・Apple M5 Max。修正前 / 修正後 / 寿命の間止める試作を交互に
2 周ずつ測った（スワップ 6.1 GB 使用中・空きメモリ 63〜67%・ロードアベレージ 2.3〜8.4 = 他の
worker が並走。電力は `powermetrics` が sudo のパスワードを要するので、カーネルのプロセス別
エネルギー `proc_pid_rusage` v6 の `ri_energy_nj` と `top` の POWER で読んだ）。

| | 修正前（間引かれる） | 修正後 | 寿命の間止める（不採用） |
|---|---|---|---|
| アイドル 120 秒の電力 | 365.0 / 340.8 µW | 363.5 / 359.8 µW | 855.6 / 1,153.5 µW |
| ペインへ 30 万行の出力（誰も待っていない裏の処理）の電力 | 238 / 319 mJ | 110 / 163 mJ | 575 / 550 mJ |
| 同・画面へ反映されるまで | 1,530 / 437 ms | 445 / 655 ms | 440 / 438 ms |
| IPC 往復の中央値（`tako sleep-guard status` × 40） | 7.6 / 14.3 ms | 7.0 / 7.3 ms | 6.9 / 7.1 ms |
| PDF 117 ページを開く（ラスタライズ） | 7,217〜7,952 ms（E コア 100%） | 3,029〜3,084 ms（P コア 98〜99%） | 3,037〜3,167 ms |
| 同・ズーム 200% の描き直し（120 ページ・実経路テスト） | 49,891 ms | 20,829 ms | — |
| Markdown を開く（2 MB 前後で打ち切り） | 111〜125 ms | 111〜117 ms | 112〜116 ms |

- **止めて得をするのは利用者が待つ重い処理だけ**で、そこは `UserWork` で足りる。寿命の間止めると
  アイドルで 2.4〜3.2 倍、誰も待っていない裏の処理で 2〜5 倍の電力になる（P コアへ載るため。
  同じ PDF でも E コア 4.2〜4.8 J ↔ P コア 8.9 J）。IPC の往復は間引かれても遅くならない
- **ペインの子プロセス（エージェント本体）は tako が間引かれても優先度 31 のまま**で影響を受けない
- **エージェント稼働中は #173 のスリープ防止が App Nap を外している**: アサーション
  （PreventUserIdleSystemSleep）は tako 自身のプロセスで握る（`platform::power::set_hold`）ので、
  握っている間は OS が App Nap の対象から外す（隔離 GUI で `tako sleep-guard set --mode on` すると
  優先度 4 → 28 に戻り 45 秒たっても落ちない・外すとまた 4）。本番で効かない `disable_app_nap` が
  表に出なかったのはこのため。間引かれるのはエージェントが止まっている間と、スリープ防止の
  電源条件（既定 `ac-only`）を満たさないバッテリー駆動中

形: `sleep_guard::disable_app_nap` と起動時の呼び出しを消した。プレビューの読み込みの background
（`spawn_preview_load` = PDF / Markdown / その他を開く・表示の切替・退避からの復帰、`spawn_md_resume`
= 編集を抜けた描き直し、`ensure_pdf_raster_quality` = ズーム・幅の変化での描き直し）は処理の前に
`UserWork::begin_load()` を握る（塗りの `begin` と同じ 1 実装 `hold` を通り、A/B の腕だけが別 =
`TAKO_1926_LEGACY=1`）。回帰検出は番犬 `issue1926_app_nap_watchdog`（効かない止め方 =
`disable_app_nap` / `NSAppSleepDisabled` が戻る・読み込みが握らない・`forget` / static / フィールドで
寿命の間握る・A/B の腕と実経路の判定のずれ）、実経路の A/B は
`bash scripts/test-preview-load-app-nap-1926.sh`（① 開く × 2 と ② ズームを P コアの比率で判定・
③ 戻ったらまた間引かれる・④ Markdown・⑤ スリープ防止のアサーションの前提）。

## 編集カーソルの追従スクロール（#1649。2026-09-23）

編集モードのプレビューには `ListState` へ「カーソルを見せる」スクロールの呼び出しが
**1 件も無かった**（`preview_render.rs` にあったのは再構築時の位置保持だけ）。打鍵・
矢印の連打・⌘F のヒットへ飛ぶ・undo / redo・貼り付けのどれでもカーソルが画面外へ
出たまま戻らず、連鎖して IME の未確定下線も消えていた。

- **判断は `tako_core::editor_scroll` の純関数**が持つ（`LineViewport` +
  `follow_cursor` + `cursor_row_in_viewport`）。UI 層は器の寸法を測って渡すだけ。
  UI 層に算術を置かない理由は 2 つ: 器が 2 種類あるから（#821 の仮想リストと
  `TAKO_821_NO_VIRTUAL_LIST=1` の div スクロール。片方だけ直すと A/B で消える）と、
  実ピクセルを持たないテストで「可視範囲に入ったか」を固定できるから
- 余白は上下 **3 行**（`FOLLOW_MARGIN`）。0 だとカーソルが器の端に貼り付き、
  次に打つ 1 文字の行き先が見えない。視野が狭いときは `effective_margin` が
  `2m + 1 <= 視野` まで詰める（詰めないと上へ寄せる条件と下へ寄せる条件が同時に
  成り立ち、毎フレーム動き続ける）
- 器へ渡すのは**論理位置**（item 番号）。`scroll_to_item` 系は描画済みの子矩形しか
  知らないので 5,000 行先へは飛べない（#232 の目次ジャンプと同じ理由）
- 呼ぶのは `refresh_preview_from_editor`（編集で状態が動く**全経路**の要）と、
  そこを通らない 2 つ = `preview_search_local`（ヒットへ飛ぶだけで本文を組み直さない）と
  `replace_and_mark_text_in_range`（IME の変換開始はバッファを触らない）
- **IME の 1 フレーム問題**: 行の `TextLayout` が控えられるのは paint（#821 の仮想リストは
  高さの見積もりだけで item を解くことがあり、prepaint を通っていない `TextLayout` は
  `bounds()` で panic するため）。だから追従を要求した直後の 1 フレームはカーソル行の
  レイアウトが無い。旧実装はそこで `?` で抜けてターミナル枝へ落ちていたが、プレビュー
  ペインに端末は無いので `pane_cursor_origin_for_ime` も None = 下線と候補ウィンドウの
  除外領域が消えた。いまは `preview_pending_cursor_origin` が「可視化後にカーソル行が
  来る位置」を器の実測値から出し、**プレビュー本文の中に必ずアンカーを残す**
- **編集開始のキャレットは「見ている行」へ置く**（`set_preview_editing_local`）。
  `EditState::open` はオフセット 0 から始めるので、そのまま追従させると 3,000 行目を
  見ている状態で編集を始めた途端に器が先頭へ戻る。器がまだ描かれていない
  （CLI / MCP から開いた直後）ときは 0 のまま = 従来と同じ
- 追従の効きは応答の `viewport`（`first_visible_line` / `last_visible_line` /
  `visible_lines` / `visible`）で GUI の外から読める。**カーソルの位置自体は載せない**（#1658 の
  `document.cursor` が正本）。置き場は `dispatch::preview_edit_reply` の 1 実装なので、
  編集系の応答すべて（#1658 の `PreviewEditRange` / `PreviewCursor` を含む）に付く
- **可視行数は描いた行の実寸から数える 1 実装**（#1741）: `preview_row_geometry` が
  先頭可視行の上端（器の上端 + 上余白 `PREVIEW_BODY_PADDING` − 論理スクロールの offset）から
  `preview_text_layouts` に控えた行の高さ（折り返した行はその高さ）を積み、下端が器に収まる
  行だけを `editor_scroll::visible_rows` で数える。追従（`preview_cursor_viewport`）・
  ページ移動の歩幅（`run_editor_command_local`）・IME の 1 フレーム目の見積もり
  （`preview_pending_cursor_origin`）がすべてこれを使う。旧実装は追従が器の高さ − 上下の
  余白を `theme.line_height`（ターミナルのセル高 13pt × 1.3 = 17px）で、ページ移動が
  器の高さ − 上余白を描いた行の高さで、別々に数えていた。コード行は本文の器が指定する文字サイズ ×
  `PREVIEW_BODY_LINE_HEIGHT`（φ 倍を丸めた値 = 13pt で 21px。#1772）で組まれ、GPUI の `list` は下の余白の中まで
  描く（クリップは器の矩形）。661px の器で実矩形 30 行を追従は 37 行と数え、↓ で進むと
  カーソルが画面の外へ出ていた。文書が器より短いときは残りを 1 行の高さで埋めて器の容量を
  返し、まだ 1 行も描いていなければ同じ gpui の計算で行の高さを見積もる。既知の限界:
  追従の算術は行の単位なので、折り返しで行の高さが不揃いな区間では下の余白が 2〜4 行で
  揺れる（カーソルは器の外へ出ない。tako-vd 実測。器より背の高い行の次の行だけは出ていた = #2757 で直した）。番犬は
  `issue1741_viewport_lines_watchdog`（4 規則）、実測は `scripts/test-viewport-lines-1741.sh`
  （visual-test 節 `viewport-lines`。正解は描いた行の実矩形。文字サイズ 8 / 13 / 32pt で
  実矩形 49 / 30 / 12 行と一致・器が動き始める行と下の余白 3 行が設計どおり）
- **visual-test の追従の判定の設計値は詰めた余白から引く**（#2714）: 器が動き始めるカーソル行は
  「可視 − m」、以降の下の余白は m 行で、m は製品と同じ `effective_margin`（既定 3 行。狭い器では
  2m + 1 行が収まるまで詰める）。viewport-lines（#1741）と editor-font（#1772）の判定はどちらも
  `self_test::follow_design` の 1 実装から引く。旧の判定は固定の `FOLLOW_MARGIN` で引いていたので、
  窓を固定しない全節実行（既定の窓 960×600 = 器 450×381px）の文字の最大（1 行が折り返して可視 3 行）で
  製品の設計どおりの動きを NG と数え、可視 3 行未満では引き算が溢れて debug で panic し、全節実行が
  後ろの節へ届かなかった。viewport-lines の fixture は言語サーバの受け持たない `.txt`
  （`VLINES_FIXTURE_EXT`。モードは Code のまま）: 全節実行は偽の言語サーバの節のために
  `TAKO_LSP_AUTOSTART=1` を付けるので、`.rs` だと前の節で始まった rust-analyzer の解決（隔離 HOME では
  動かない）が節の途中に着地し、未導入の帯が器の高さを 129px 取って、可視行数から出した設計値が
  途中で崩れた。追従を見る相は器の高さが基準の段から動いていないこと（前提）を先に確かめ、動いていれば
  「前提が崩れた」と名指して設計の判定を省く。A/B は `TAKO_2714_LEGACY=1`（旧の設計値と `.rs`）、
  注入は `TAKO_2714_INJECT=rs|shrink`、番犬は `issue2714_follow_design_watchdog`（4 規則）、
  設計そのものは `editor_scroll` の単体テスト `先頭から下へ進むと詰めた余白の行で動き始める`、実測は
  `scripts/test-viewport-lines-1741.sh` の 6 腕（広い窓・狭い器・帯・旧 2 腕・途中で縮める）。
  帯が後から出て器が縮んだ瞬間、下端近くのカーソルは次の打鍵まで器の外に残る（追従は編集・移動の
  ときだけ動く = 「理由なく動かさない」設計どおり）
- **カーソル行そのものが器に入ることを余白より優先する**（#2757。PR #2750 = #2737 の確かめ直しの退行の修正）:
  `LineViewport::fit_top`（カーソル行が器に丸ごと入る、いちばん上の先頭行）より上へ `follow_cursor` は
  先頭を置かない。行の数だけで決めると、器より背の高い折り返し行（狭いペインの長い行）の次の行へ ↓ した
  とき「背の高い行が先頭 = 可視 1 行・余白 0 → 先頭を下へ」と「下げた先で数え直すと可視 4 行 = 余白 1 行 →
  先頭を上へ」を確かめ直しの上限まで往復し、キャレットが器の外に残った。規則は `follow_cursor` の 1 か所で、
  追従も確かめ直しも `preview_cursor_viewport` の同じ `fit_top` で判断する（確かめ直し側に規則を足さない）。
  `fit_top` は `editor_scroll::fit_top` の純関数が行の実寸から出す: 今のフレームで描いた行 → 一度描いた
  背の高い行の覚え（`RowHeightMemo`。描いた行の控えは描くたびに作り直されるので、器の外へ出た上の行の実寸は
  覚えないと消える。1 行ぶんより背の高い行だけを、行が実寸を書く paint で `note_row_height` が書き、行の版・
  文字サイズ・器の幅が変われば `renew_row_height_memo` が捨てる）→ 見積もり。行の高さが揃っていれば余白は
  `(可視 − 1) / 2` 行までなので、この制約は行数だけの答えと必ず一致する（#1741 / #2714 の判定は変わらない =
  単体テスト `行の高さが揃っていればfit_topは行数だけの答えを変えない`）。カーソル行だけで器より高ければ
  その行を先頭に置く（行頭のキャレットが見える）。A/B は `TAKO_2757_LEGACY=1`、番犬は
  `issue2757_follow_fit_watchdog`（4 規則 + 注入）、単体テストは `背の高い行の次の短い行へ下りても先頭が往復せず1回で収束する`
  （修正前は 3 ⇄ 2 を往復）、実測は `scripts/test-editor-font-2757.sh`（560×600 の窓で修正前は行 3 が
  描かれない）
- **本文の文字サイズはペイン単位**（#1772）: ⌘+ / ⌘- / ⌘0 はコード / md では `pane_font_sizes`
  （ターミナルと同じ値）を動かす。gpui の `StyledText` は字の大きさと行高を**祖先の text style** から採り、
  `with_default_highlights` へ渡す `TextStyle` のそれは使わない（#947 と同じ機序）ので、効かせる場所は
  本文の器（`render_preview_pane` の `preview-scroll`）しか無い。そこで `.text_size(px(body_font_size))` と
  `.line_height(PREVIEW_BODY_LINE_HEIGHT)`（φ = gpui の既定と同じ比）を**継承側で**指定する。
  値の口は `preview_body_font_size` の 1 実装で、器・md の基準（`md_view::render_block(theme, base, …)`）・
  コピーボタン・行の高さの見積もり・仮想リストの測り直し（文字サイズだけが変われば
  `ListState::remeasure`。gpui の `list` は見えている item しか測り直さない）がすべてそこから採る。
  可視行数・追従・ページ移動・クリックは描いた行の実寸を読むので手を入れずに追従した。
  見積もり（1 行も描いていないフレーム）は論理 px で丸めるが、gpui は行高をデバイスピクセルへ丸める
  （2x で 15pt → 24.5px）ので差は最大で半デバイスピクセル。番犬は `issue1772_preview_font_size_watchdog`
  （6 規則・注入 8 通り）、実測は `scripts/test-editor-font-1772.sh`（visual-test 節 `editor-font` の
  新旧 2 腕 + 実 CLI / MCP の新旧 2 腕）。既知の境界（文字サイズに依らない・#1741 側）: 文書末では
  `list` が最終行を器の下端へ揃えて最上段の行が上へはみ出す（上余白 14px を超える offset）ので、
  `preview_row_geometry` はその行も数えて実矩形より 1 行多い（13pt で 30 行に対し 31 行。tako-vd 実測）
- 回帰検出は番犬 `issue1649_cursor_follow_watchdog`（6 規則・注入 9 通り）+
  `editor_scroll` の単体 11 本 + `preview_render` の単体 2 本 + visual-test 節
  `cursor-follow`（7 相。実ピクセルではなく器の実測値で見るので画面収録の権限が要らない）。
  `TAKO_1649_LEGACY=1` で旧挙動（追わない・キャレットは offset 0・IME は画面外で諦める）へ
  丸ごと戻して同一バイナリ A/B ができ、`scripts/test-cursor-follow-1649.sh` が両腕を回す。
  **tako-vd 実測**（1512x1440 の面・視野 37 行・4,002 行）: 新 = 7 相すべて `ok=true` /
  `anchored=true`、旧 = 7 相すべて `ok=false` / `anchored=false`
- 節の fixture は **`preview::MAX_LINES`（#1660 で 10 万行）の内側**に置く。超えるとプレビューが
  `truncated` になり `EditState::open` が編集を断るので、追従の対象にならない

## コードプレビューの仮想化（#821。2026-08-15）

コードプレビューは**ファイル全行ぶんの element を毎フレーム**作っていた。3,884 行なら
1 行あたり div ×3 + `StyledText` ×2（行番号 + 本文）+ canvas ×1 で、1 フレーム約 2 万個。
これが「閉じても戻らないヒープ」の正体だった。

### 残留の機序（allocation プロファイルで確定）

シンボル付き release + `MallocStackLogging=1` の `heap <pid>` で、閉じたあとの live を
確保元ごとに見ると先頭がこうなる（3,884 行 .rs を 1 回開閉した直後）:

| 確保元 | live | ブロック |
|---|---|---|
| `RawVecInner::finish_grow`（巨大 Vec 3 本） | 42.9 MB | 3 |
| `WindowTextSystem::shape_text` の `Vec<DecorationRun>`（3072 B 固定） | 24.2 MB | **7,888** |
| `gpui::arena::Chunk::new`（element アリーナ） | 21.3 MB | 20 |
| `MacTextSystem::layout_line` | 4.0 MB | 14,592 |
| `TaffyLayoutEngine::request_measured_layout`（測定クロージャの Box） | 2.5 MB | **7,883** |

**7,883 ≒ 2 × 行数 = 1 フレームぶんの測定レイアウトノード**。
gpui の `TextLayout::layout` は `request_measured_layout` へ渡すクロージャに
`TextLayout`（整形済みの `WrappedLine` ごと）をキャプチャさせ、それが taffy の
`node_context_data` に入る。そして **taffy 0.10.1 の `TaffyTree::clear()` は
`nodes` / `children` / `parents` しか消さず `node_context_data` を消さない**
（`SecondaryMap` の残骸は同じ slot index が再利用されるまで生き続ける）。
gpui は毎フレーム `clear()` を呼ぶので、**「今までで一番大きかったフレーム」の
測定ノードとそこから辿れる整形済みテキストが永久に居座る**。
残る 65 MB 級はアリーナのチャンクとフレーム用 Vec の**高水位**で、これも
「1 フレームで 2 万個」が作った山がそのまま残ったもの。

close 時の解放をいくら足しても直らない（実測: 閉じたあと 300 フレーム描いても
残留は 1 バイトも減らない）。**ピークを作らないことだけが効く**。

### 採った形

- 本文は `gpui::list`（可変高さ + 遅延計測）で**可視行だけ** element を作る。
  折り返しがあるので行高は一定でなく、高さの実測は list に任せる（`uniform_list` は使えない）
- 1 行の作り方は `render_preview_code_line` の 1 実装。旧挙動（全行）も同じ関数を
  通すので、`TAKO_821_NO_VIRTUAL_LIST=1` の同一バイナリ A/B で**絵が変わらない**
- 索引は常に文書の行番号で、`preview_text_layouts` は可視行だけ `Some`。
  読む側（`preview_text_layout_hit_test` / `md_link_at_position`）は元から `None` を
  読み飛ばす形だったのでそのまま動く。`preview_line_texts` は**全行ぶん**を持つ
  （⌘A・コピー・ヒットテストの正）

### ⚠️ 踏み抜きどころ

- **list の item は伸ばしてくれる親を持たない**（`layout_as_root` で単独に解かれる）。
  幅を指定しないと行が content 幅で解かれ、**長い行の折り返しが消える**
  （実測: 410px の行が 3272px の 1 行になった）。行に `w_full` が要る
- **未 prepaint の `TextLayout` を外へ出すとプロセスごと落ちる**。gpui の
  `bounds()` / `index_for_position()` / `position_for_index()` は `bounds` を
  unwrap する。list は高さの見積もりで item を `layout_as_root` するだけのことが
  あるので、レイアウトの控えは**キャレット canvas の paint 時**に入れる（要素は増えない）
- **余白はリスト側に置く**。div スクロールは overflow を padding box でクリップするので
  内容が余白の上まで描かれるが、list は content box の内側にしか描けない。
  コンテナに padding を残すと上下の端で数 px ぶん絵が変わる（実測で検出した）
- ドラッグ選択のオートスクロール（#309）はビューポート矩形とスクロールの当て先が
  器ごとに違う。`preview_viewport_bounds` で吸収してある

### 実測（隔離・同一バイナリ A/B。`TAKO_821_NO_VIRTUAL_LIST=1` が旧挙動）

3,884 行の `.rs` を開閉 3 往復（live ヒープ = 全 malloc ゾーンの `size_in_use`）:

| 段階 | before | after |
|---|---|---|
| 起動直後 | 11.57 MB | 11.58 MB |
| 開いた（1 回目） | 124.03（+112.5） | **14.85（+3.3）** |
| **閉じた（1 回目）** | 121.71（**残留 110.1**） | **13.80（残留 2.2）** |
| 閉じた（2 回目） | 158.71（残留 147.1） | 14.02（残留 2.5） |
| 閉じた（3 回目） | 158.89（残留 147.3） | 14.18（残留 2.6） |
| 整形した行数 | 3,884 | **11**（可視ぶん） |
| 定常フレーム | 0.94〜1.00 ms | **0.12〜0.13 ms** |

1 万行（表示上限で 5,000 行）では footprint が **210 MB → 46 MB**。

### 見た目が変わっていないことの確認

`TAKO_VISUAL_ONLY=preview-code` の節を旧挙動と並べると、**本文領域の実ピクセル差は 0**
（行の実描画矩形・折り返し行の高さ 189px・スクロール量 600px・ドラッグ選択の
掴んだ行数 49・コピー 1,449 文字まで一致）。visual-test 全 98 チェックポイントも
`cpp` / `python` / `subline` / `content-geom` / `indent-guide` / `md` が完全一致する。

### CLI / MCP の close も同じ後始末を通る（#821 で見つけた別バグ）

GUI の close（`remove_pane_with`）と CLI / MCP の close（`detach_session`）が
**それぞれ独自にフィールドを列挙**していたため、後から足したものが片方だけに入り、
CLI / MCP で閉じたコードプレビューは行テキストと行レイアウトを落とさなかった
（3,884 行で 1 回の開閉あたり約 0.8 MB がプロセス終了まで残る）。
一式は `TakoApp::drop_preview_pane_state` に集約し、番犬テスト
`preview_cleanup_watchdog` が「独自列挙が復活していないこと」を CI で拘束する。
**#826 で 3 つ目の経路（`remove_tab_with` = タブごと閉じる）も同じ関数へ寄せた**:
ループ変数が `&id` だったため番犬の走査（`&pane` 決め打ち）をすり抜けており、
`preview_changelogs` を落とし忘れていた。走査は束縛名に依存しない形へ直してある。

## Markdown プレビューの仮想化（#826。2026-08-15）

#821 と**同じ機序**が Markdown プレビューにも残っていた（全ブロックの element を
毎フレーム作る → 1 フレームぶんの測定レイアウトノードが taffy の `node_context_data`
に居座る → 閉じても戻らない）。コードが「1 item = 1 行」なのに対し、md は
**1 item = 1 ブロック**にする。#232 の目次ジャンプがブロック番号で子要素を指す対応を
そのまま保てるので、索引の意味を変えずに済む。

### 器は 1 本（`preview_body_lists`）

コードと md でリストの持ち方を分けると、モード切替（`.md` の目アイコン）で
「行のつもりでブロック番号を指す」事故が起きる。器は
`HashMap<PaneId, (ListState, PreviewBodyKind, usize)>` の 1 本にして、
**種別か item 数が変わったら作り直す**（種別が変わったときだけスクロール位置を
持ち越さない = 同じ番号が別の場所を指すため）。ビューポート矩形・ドラッグ選択の
オートスクロール・掃引はこの 1 本を見るので、コードと md で経路が分岐しない。

### 座標系の正は render の 1 パス

仮想化しても**行テキスト・行頭バイトオフセット・ブロック索引は文書全体ぶん**作る
（`preview_line_texts` / `preview_line_starts` / `preview_md_block_index`）。
文字列の連結だけで element を作らないので taffy ノードは増えず、⌘A・コピー・
ヒットテスト・リンク索引（#680）は「描かれているか」に依存しない。
可視ブロックの組み立て（`render_preview_md_block`）はこの索引から
「最初の行番号 / 行数 / 何番目のコードブロックか」を引く。

### ⚠️ 踏み抜きどころ（#821 に加えて md 固有のもの）

- **item を包む器は flex 列にする**。`render_block` が返すブロックは幅を持たず
  親の stretch に頼っているので、既定（flex 行）の div で包むと content 幅に縮む。
  `div().w_full().flex().flex_col()` で旧経路のコンテナと同じ条件を作る
- **レイアウトの控えはブロック単位の canvas で paint 時に**。#821 は行のキャレット
  canvas に相乗りできたが md には無いので、item の末尾に絶対配置の canvas を 1 枚
  足してそこで控える（可視ブロックあたり 1 要素）
- **目次ジャンプは `ListState::scroll_to`**。スクロールハンドルは描画済みの子矩形しか
  知らないので、`scroll_to_top_of_item` では**一度も描かれていないブロック**へ飛べない
  （仮想化後はこれが常態）。list の論理位置なら常に飛べる
- **末尾付近のブロックへ飛ぶと先頭 item は一致しない**。GPUI は「残りが 1 画面に
  満たなければ手前へ寄せる」ので、`logical_scroll_top().item_ix == block` を
  期待する検査は文書の途中を狙うこと（セルフテスト項目 114 はそうしてある）
- **`scroll_by` はピクセルで測るので未測定ブロックを 0 として数える**。`scroll_to` の
  直後に px 調整を重ねると先頭へ戻る（visual-test の narrow で実測）。**一度描いてから**
  調整する

### 実測（隔離・同一バイナリ A/B。`TAKO_826_NO_MD_VIRTUAL_LIST=1` が旧挙動）

`TAKO_VISUAL_ONLY=preview-leak` に md 対応を足して測った（`.md` を渡すと Markdown で
開く。live ヒープ = 全 malloc ゾーンの `size_in_use`）。1,819 ブロック（5,000 行上限で
切られた 8,801 行の md）を開閉 3 往復:

| 段階 | before | after |
|---|---|---|
| 起動直後 | 11.68 MB | 11.68 MB |
| 開いた（1 回目） | 90.23（+78.55） | **24.29（+12.61）** |
| **閉じた（1 回目）** | 78.77（**残留 67.10**） | **13.54（残留 1.86）** |
| 閉じた（3 回目） | 93.05（残留 81.38） | 13.74（残留 2.05） |
| 整形した行数 | 3,408 | **7**（可視ぶん） |
| 定常フレーム | 0.63〜0.64 ms | **0.11〜0.13 ms** |
| peak RSS | 192 MB | **115 MB** |

実文書（`.agent/progress.md` = 1,014 ブロック）でも残留 31.1 → **1.60 MB**、
定常フレーム 0.37 → 0.12 ms。

### 見た目が変わっていないことの確認

- **同じスクロール位置のフレームは実ピクセル差 0**（`markdown-{dark,light,narrow}-sweep0`
  = 文書先頭。1920x1200 の全画素比較）
- visual-test 全 98 チェックポイントのうち `main` と違うのは **md 節の 11 行だけ**で、
  中身は ①`lines=N`（= 記録された行レイアウトの数。仮想化で可視ぶんだけになる）
  ②`sweep max_y=… → moved=…`（掃引の指標を px からブロック番号へ変えた）
  ③`stress load=333ms → 27ms`（下記のハーネス修正）。**塗りの検査**
  （表ヘッダ帯 `gap_to_header_fill=0.0` / `header_vs_body=22.0`、コードパネル
  `gap_to_mantle=0.0` / `panel_vs_page=9.0`）と `chat-table` / `update-notes` /
  `terminal-grid` / `preview-code` / 構文色 / インデントガイドはすべて一致
- 文書末尾まで掃いたフレームだけ 258 px（0.011%）差がある。位置は
  x[1030..1145] y[372..378] の 1 行分で、**上端でクリップされている行が違う**
  （旧経路は px の最大スクロール量で止まり、仮想リストは最後のブロックを基準に
  止まるため）。中身の描画差ではない

### 仮想化したのはプレビューだけ（判断の根拠）

`md_view::render_block` はチャット（#725）とアップデート詳細（#690）でも使うが、
仮想化はプレビュー経路に限定した。プレビューは 1 文書 1,000〜1,800 ブロック（実測）で
残留が 67 MB まで伸びるのに対し、アップデート詳細は 1 リリースノート = 数百行
（v0.7.0 で 373 行）で開くのも一瞬。チャットは器（下端追従・発話またぎ選択・
発話ごとの折りたたみ）が別物なので表示仕様の変更になる。チャットは同じ機序を
持ちうるので別 Issue へ切ってある。

### visual-test の md / PDF は「たまたま」通っていた（main 由来のフレーク）

md / PDF / 動画のプレビューは background ロードのキューへ積まれ、実際に回すのは
**UI 経路と IPC 受信ループ**だけ。visual-test は `tako_control::dispatch` を直呼びする
ので誰も回さず、`Loading` のまま待ち続ける経路が残っていた（他の何かがたまたま
回したときだけ通る）。実際、`main` のバイナリに診断を足して走らせると
`preview-maps timeout … kind=loading` で同じ場所が落ちる。md / md ストレス / PDF の
3 か所に `drain_pending_preview_loads` を足して固定した（#796 の「偽の待ち条件」と同型）。

## チャットビューの仮想化（#830。2026-08-15）

#826 が「チャットは器が別物なので別 Issue」として残した宿題。機序は #821 / #826 と
まったく同じ（1 フレームで作った element の数だけ taffy の `node_context_data` に
測定レイアウトノードが残り、`TaffyTree::clear()` では消えない）で、`gpui::list` に
移して**可視の発話だけ**を組む形にした。

### なぜ効くのか — 効くのは「1 タブに何枚あるか」

チャット 1 枚の会話は `CHAT_TAIL`（50 件）で頭打ちなので、単独では実測 3〜11 MB と
プレビュー（67 MB）ほど伸びない。効くのは**枚数**で、tako の実運用は master + worker が
1 タブに同居する。表示中のペインは全部 render を通る（#782 の可視性ゲートは
「見えていないペインの Wakeup を配送しない」であって、element の生成は止めない）ので、
残留は**タブ内のチャット枚数に比例して積み上がる**。

### 器（旧経路との対応）

| 役目 | 旧経路 | #830 |
|---|---|---|
| 縦スクロール | `overflow_y_scroll` + `ScrollHandle` | `gpui::list` + `ListState` |
| 発話の間隔 | コンテナの `gap(10px)` | item の `mt(10px)`（先頭以外） |
| 上下余白 | コンテナの `py(12px)` | list の `py(12px)` |
| 左右余白 | コンテナの `px(10/16px)` | **器の外側**の div（左右はスクロールしない） |
| マウス（選択 / ホイール） | 同じコンテナ | 器の外側の div（矩形は同じ） |

`ListState` は `chat_body_lists: HashMap<PaneId, (ListState, usize)>` に持ち、
**item 数が変わったら作り直す**（論理スクロール位置は持ち越す）。
器の違いを呼び出し側へ漏らさないよう、`chat_body_bounds` / `chat_scroll_to_top` /
`chat_scroll_to_bottom` / `chat_item_count` / `chat_scroll_mark` / `chat_scroll_at_bottom`
を 1 本ずつ用意し、旧経路（`TAKO_830_NO_CHAT_VIRTUAL_LIST=1`）でも同じ意味になるようにした。

### item は「発話 + 末尾の付随要素」

`ChatItemKind` が `Message(ix)` / `Cards` / `Activity` / `Approval` の 4 種で、
旧経路がコンテナへ縦に並べていた順と 1:1。中身は**呼ばれた時点の状態**から引き直す
（`list` は `TakoApp` の描画を伴わないスクロールでも item を組み直すので、
render 時にキャプチャした値を使うと 1 フレーム古い状態が焼き付く。#821 と同じ罠）。

### 座標系の正は render の 1 パス（#826 と同じ構え）

`push_chat_message_lines` が**発話 1 件が占める選択行のテキスト**を返し、これを
文書全体ぶん並べたものが `ChatTextIndex.texts`（⌘A / コピー / ヒットテストの正）。
element は作らないので taffy ノードは増えない。可視の発話は
**局所の受け皿**（`ChatTextIndex { base_line, .. }`）へ積み、paint 時に
`layouts[first_line + offset]` へ書き戻す。

`push_chat_message_lines` と `render_chat_message` は**行の順序と本数が 1:1 で
一致していなければならない**（ずれるとコピーが別の行を返す）。md ブロックは
`md_block_line_texts`（#656 の正）を共有、折りたたみは「開いているときだけ 1 行」、
長文ユーザー発話は「畳んでいれば先頭 `LONG_MESSAGE_CHARS` 字」で揃えてある。
食い違いは `chat_index_mismatch` に記録され、セルフテスト項目 115 が 0 を見張る。

### ⚠️ 踏み抜きどころ

- **`ListAlignment::Bottom` を使わない**。名前は会話向きだが、内容がビューポートより
  短いときに会話を**ペインの下端へ貼り付ける**ので旧経路と絵が変わる（実測で
  `chat-737` の `activity_changed` が 10,584 → 134,259 に跳ねた）。`Top` にして、
  下端追従は `scroll_to_end` を明示的に呼ぶ側で担う
- **レイアウトの控えは paint 時**。#821 / #826 と同じ理由（高さ見積もりの
  `layout_as_root` を通った `TextLayout` は prepaint 前で、`bounds()` が panic する）
- **描かれていない行には座標が無い**。索引は文書全体ぶんあるがレイアウトは可視ぶん
  だけなので、`chat_hit_test` は見えている行しか返さない。**overdraw（600px）は
  measure するだけで paint しない**ので、そこも None のまま。座標を期待する検査は
  先に `chat_scroll_to_top` で見えるところへ持ってくること（セルフテスト項目 98 を
  そう直した）
- **左右の余白は器の外**。`gpui::list` は `padding.top` / `padding.bottom` しか
  item の位置に反映しない（横方向は無視される）ので、`px` を list に付けても効かない

### 唯一の挙動差 — 開いた瞬間に「いちばん新しい発話」が見える

旧経路は `ScrollHandle::scroll_to_bottom()` が**前フレームの実測子矩形**に依存する
ため、チャットを開いた最初のフレームでは何も測っていない = 動かず、会話は
**先頭（= tail 50 件のいちばん古い発話）**から表示されていた。以降 `content_changed`
（末尾の発話キー・件数・承認・busy の変化）が立つまで下端へは行かない。
仮想リストの `scroll_to_end` は論理位置なので初回から効き、**開いた瞬間に末尾**が出る。

これは「既定は追従」「会話は下から読む」という設計意図（#716 / #737）どおりで、
承認カードが会話の末尾にある設計とも噛み合う（旧経路では承認が出ても画面外のままだった。
`chat-g3` の実フレームで確認）。**上へスクロールして追従を外していれば新着で位置は
動かない**ことはセルフテスト項目 115 が見る。

### 実測（隔離・同一バイナリ A/B。`TAKO_830_NO_CHAT_VIRTUAL_LIST=1` が旧挙動）

`TAKO_VISUAL_ONLY=chat-leak` を新設して測った（`TAKO_830_TRANSCRIPT` に実 transcript、
`TAKO_830_PANES` で 1 タブに並べる枚数。live ヒープ = 全 malloc ゾーンの `size_in_use`）。
実 transcript（`read_messages_at` で tail 50 = 534 md ブロック）を開閉 3 往復:

| 枚数 | 段階 | before | after |
|---|---|---|---|
| 1 | 開いた | +11.88 MB | **+2.94 MB** |
| 1 | **閉じた（残留）** | 11.32 | **2.53** |
| 4 | 開いた | +45.10 | **+4.99** |
| 4 | **閉じた（残留）** | 43.78 | **4.10** |
| 8 | 開いた | +88.37 | **+9.74** |
| 8 | **閉じた（残留）** | 86.24 | **8.18** |

整形した行数は 580 / 2,320 / 4,640 → **26 / 104 / 208**（索引の行数は
580 / 2,320 / 4,640 のまま = 座標系は不変）。定常フレームは 8 枚で 0.68 → 0.41 ms。
合成会話（50 発話 × 12 ブロック = 475 行）でも残留 14.88 → **0.92 MB**。

実 transcript 12 本の tail 50 は md ブロック 30〜534 で、単独の残留は 3.0〜9.4 MB だった
（= 枚数が効く、の裏付け）。

### 見た目が変わっていないことの確認

- visual-test 全 98 チェックポイントを 3 連続で緑。`main`（= 旧経路）との差は
  **チャット 3 節の値だけ**で、いずれも上の「開いた瞬間に末尾が見える」に由来する
  （`chat` の `chat_band` 12,236 → 13,036 / `chat-g3` の `cards_changed` 79,234 →
  544,494 = 承認カードが画面内に入った / `chat-737` の `frame_ink` 8,718 → 7,859）。
  `chat-table`（#745）は **3 状態とも 1 文字も変わらない**
- `chat-table` は同じ md をチャットとプレビューへ同じ幅で並べる節なので、
  ここが完全一致することが「幾何が変わっていない」の一番強い証拠になる

## 取り込み経路の CPU（#816。2026-08-15）

「取り込み経路」= PTY read → OSC tap → VTE パース → Term グリッド更新 → Wakeup 配送 →
2 秒 tick のペインログ取り込み。描画（#782 / #786 / #787 / #801 / #803）の外側。

### 前提の訂正（計測条件の話。結論の前に読むこと）

#814 は「ストリーミング中の 9.28〜13.1% CPU のうち、裏タブでも残る 9.28% が取り込み経路」と
読んだが、**この絶対値は再現しなかった**。同じワークロード（119x21・200 行/秒 × 70 桁）を
隔離インスタンスへ流したときの取り込み経路は **0.2〜0.3% CPU**（アイドルを引いて約 1.9 ms/秒）。

差は計測条件にある。**GPUI は macOS でウィンドウが遮蔽されると 1 フレームも描かない**
（セルフテストが「ウィンドウが完全に隠れて描画が止まった」と自己申告する。#821 の worker も
同じ結論に到達している）。#814 の 9.28% は「ペインは裏タブだがアプリは描画していた」状態の値で、
**取り込みだけの値ではない**。逆にここでの 0.2〜0.3% は描画が完全に止まった状態の値なので、
**取り込み経路の純度としてはこちらが正しい**。競合端末との per-cell 比較（Terminal.app の
2.8 倍 / Ghostty の 4.4 倍）も、描画の有無が揃っていない可能性が高いので鵜呑みにしない。

### 計測の作法

- **CPU 時間ではなく instructions を正にする**（`proc_pid_rusage` の `ri_instructions`）。
  マシン負荷 5〜7 の下でも同一設定 3 回で ±1% に収まる。CPU 時間は同条件でも ±15% 振れる
- スレッド別の内訳は `proc_pidinfo(PROC_PIDLISTTHREADS)` + `PROC_PIDTHREADINFO`
  （`pth_name` が付くので `PTY reader` / `main` を名前で分離できる）。`ps -M` は名前が出ず
  10ms 粒度なので使わない。`PROC_PIDTHREADID64INFO` は他プロセスに対して ESRCH になる
- **「行あたり」で語らない**。同じ 6000 行でも 100 行/秒なら 24.5、1000 行/秒なら 5.3
  cpu_ms/1000 行になる（時間比例の層が混ざるため）。レートを固定して比べること
- 層別は `#[cfg]` ではなく env ゲートの**計装ビルド**（`strip=false` + `debug=1`）で、
  上の層から 1 枚ずつ外した差分を取る。`sample` はこの CPU 帯（0.3%）では密度が足りない

### 層別内訳（改修前・6000 行・200 行/秒・119x21・直接ペイン・描画なし）

アイドル（同じ長さだけ何も流さない）の 125.6M instr を引いた増分 209.0M の配分:

| 層 | instr | 割合 | µs/行（3.5GHz 換算） |
|---|---|---|---|
| **Wakeup 送出 + 4ms 合流 + メインスレッド往復** | 74.8M | **35.8%** | 3.56 |
| VTE パース + Term グリッド更新（alacritty） | 65.7M | 31.4% | 3.13 |
| **ペインログの履歴取り込み（2 秒 tick。#112）** | 45.1M | 21.6% | 2.15 |
| PTY read（syscall + バッファ） | 19.3M | 9.2% | 0.92 |
| **OSC tap（全バイト走査）** | 7.6M | 3.6% | 0.36 |
| `on_term_event` 本体（可視判定 + 再描画要求） | −3.5M | 計測誤差 | — |

支配項は**パースではなくイベント配送**だった。しかも配送コストは「行数」ではなく
**PTY read の回数（= Wakeup の回数）**に比例する:

| 同じ 6000 行の流し方 | instr | 備考 |
|---|---|---|
| 20 行ごとに 100ms 休む（#814 と同じ） | 353M | 20 行が 1〜2 read にまとまる |
| **1 行ごとに 5ms 休む（1 行 = 1 read）** | **1565M** | **4.4 倍**。エージェントの出力はこちら側 |

#814 が「書き込み回数依存ではない」と結論したのは、20 行まとめ書きにしても**届く側の
read 回数が変わらない**ため。read 回数を実際に変えると 4.4 倍の差が出る。

### 直したこと

1. **見えないペインの Wakeup はメインスレッドへ渡さない**（`PaneDelivery`）。
   #782 の可視性ゲートは `on_term_event`（= 渡った後）で効くので、チャネル送出 →
   executor 起床 → `Entity::update`（effect flush）までは毎回払っていた。
   最後の可視判定を `PaneDelivery::hidden` へ申し送り、配送タスクが往復ごと省く。
   申し送りが古くなる上限は `HIDDEN_WAKEUP_RECHECK`（200ms）= その間隔で必ず 1 回渡って
   判定を取り直す。タブ切替では `select_tab_for_window` が申し送りを落とすので、
   表へ出たペインは次の出力で即座に戻る
2. **見えているペインでも、再描画の間隔（16ms）より細かく往復しない**。
   `on_term_event` は元々 16ms でしか再描画しない（デバウンス）のに、Wakeup 1 件ごとに
   メインスレッドへ渡っていた。直前の往復から 16ms 経つまで待ってから渡す。
   **描かれる時刻は変わらない**（従来も同じ境界まで遅延していた）。合流窓の中で
   持ち越した Wakeup は捨てずに次の窓へ繰り越すので、出力が止まっても最後の 1 枚は必ず描く。
   静かなペインへの打鍵（直前の往復が 16ms 以上前）は即時のまま
3. **未処理の `Wakeup` が残っている間は PTY 側が次を送らない**
   （`TerminalSession::wakeup_gate`）。`Wakeup` は「描き直して」以上の意味を持たない
   **冪等**な合図なので、受け手が処理する前に 2 件目を送っても仕事は増えず、
   受け手のタスクを起こすコストだけが増える。立っている間は送らず、受け手が
   **グリッドを読む直前**に倒す（= 受け手主導のバックプレッシャ）。1・2 の待ちの
   あいだ PTY 側が黙るので、待っている時間ぶんまるごと起床が消える。
   **倒す位置が要点**: 倒した後に届いた出力は次の `Wakeup` を立て直すので取りこぼさない。
   逆に「読んでから倒す」にすると、その隙間の出力が合図を失って画面が止まる
4. **ペインログの履歴取り込み**（`history_plain_lines`）: 行の大半は末尾の未使用セル
   （空白）で `trim_end` に落ちる。先に後ろから境界を探し、そこまでしか組み立てない
   （`String` の確保も 1 本 = 旧実装は `push` 用と `trim_end().to_string()` 用で 2 本）
5. **OSC tap**: `Ground`（シーケンスの外）の非 ESC バイトは状態も出力も変えないので、
   1 バイトずつ関数を呼ばず次の ESC まで飛ばす。`memchr` クレートは足していない
   （この読み取り粒度では SIMD 差が誤差）

描き直しの合図ではないイベント（OSC 7/133・タイトル・PTY 書き込み・終了）は 1〜3 とも
対象外で、従来どおり即座に渡る。だから cwd・実行状態・タブ名・ペイン消滅の反応は変わらない。
子プロセス終了時の `Wakeup` もゲートを通さない（必ず届く必要があるため）。
**1・2 に載る「描き直しの合図」は `Wakeup` だけではない**（#2344。下の節）: tako が何もしない
`CursorBlinkingChange` / `MouseCursorDirty` も同じに扱う。分類の正本は
`tako_core::terminal::redraw_hint`（網羅の match + 表）。

### 効果（隔離・同一ワークロード・**before/after を交互に 3 反復した中央値**）

6000 行・119x21・直接ペイン。単位は instructions（中央値。3 回とも ±0.5% に収まる）。

| 流し方 | ペイン | before | after | 差 | CPU%（前 → 後） |
|---|---|---|---|---|---|
| 20 行ごとに 100ms 休む（#814 と同じ） | 表 | 334.7M | 316.2M | **−5.5%** | 0.35 → 0.36 |
| 20 行ごとに 100ms 休む | 裏タブ | 357.5M | 316.7M | **−11.4%** | 0.37 → 0.33 |
| 1 行ごとに 5ms 休む | 表 | 1907.3M | 1590.5M | **−16.6%** | 1.80 → 1.52 |
| **1 行ごとに 5ms 休む** | **裏タブ** | **1569.4M** | **686.7M** | **−56.2%** | 1.65 → 0.72 |

**エージェントの worker（= 裏タブで 1 行ずつ吐く）が最大の受益者**で、本番の
「ストリーミング中の worker が支配」という観測と一致する。

残っているもの（= ここが下限である理由）: 1 行ずつのワークロードを計装ビルドで割ると
**1912M のうち 1499M（78%）が Wakeup 配送**で、内訳は **PTY read 1 回あたり約 25 万命令**。
`TAKO_816_G_WAKEUP=0`（送出そのものを止める）で 413M まで落ちるので、
read + パース + ペインログ + アイドルの合計は 413M しかない。表ペインで残るのは
「秒 62 回メインスレッドを起こして GPUI の effect サイクルを回す」ぶんで、
それは再描画そのもの（#782 / #786 / #787 / #801 / #803 の領域）であり #816 のスコープ外。
**取り込み経路側で削れるものは出し切っている**。

### tmux の器越しのペインでゲートが素通りされていた（#2344。2026-10-23）

上の効果は**直接ペイン**で測ったもので、本番の既定（永続化 ON = tmux の器越し）では
ほとんど効いていなかった。tmux は画面が埋まってからの描き直しの 7〜8 割（行を流し続ける
python では全部）に `\e[?25l … \e[?12l\e[?25h` を付け、ペインの中のカーソルの形の変化
（DECSCUSR）も外側へ伝える。alacritty は `\e[?12l` / DECSCUSR のたびに
`CursorBlinkingChange` を送るが、配送のゲートは `Wakeup` しか見ていなかったので、
**tako では何もしないこのイベントが不可視のペインでも 1 行ごとにメインスレッドを起こしていた**。

直し方: `CursorBlinkingChange` / `MouseCursorDirty` を `Wakeup` と同じ「描き直しの合図」として
扱う（分類の正本 `tako_core::terminal::redraw_hint`。不可視なら省き、見えていれば Wakeup と
同じ間引き）。どちらも alacritty は read の解析の途中で送り、PTY 側は同じ read の終わりに
必ず `Wakeup` を立てるので、畳んでも描き直しは失わない（実 PTY のテストで固定）。
`Bell` と問い合わせ（`ColorRequest` / `TextAreaSizeRequest` / `ClipboardLoad`）も tako では
何もしていないが、出来事・問い合わせなので合図にはしない（応答を足すときに省かれないように）。
A/B は `TAKO_2344_LEGACY=1`。

効き目（`scripts/measure-hidden-delivery-2344.sh`。tako-vd・debug・器 ON・1 行 30ms を 20 秒・
修正前 = 分類を変える前の木に計数の口（`delivery`）だけを足したバイナリ。2 往復の値を並べた）:

| ペイン | 修正前 | LEGACY | 新 |
|---|---|---|---|
| 裏タブ（不可視）の往復 | 33.35 / 33.45 回/秒（すべて必ず渡す） | 33.35 / 33.45 | **4.80 / 4.80**（必ず渡す 0） |
| 表のフォーカスの無いペインの往復 | 34.45 / 34.20 | 34.35 / 33.95 | 29.35 / 29.30 |
| 出力起因の再描画の要求（全体） | 29.85 / 29.95 | 29.85 / 29.80 | 29.35 / 29.30 |

不可視のペインは「1 行 = 1 往復」から再確認の間隔（200ms に 1 回）まで落ちる（約 86% 減）。
見えているペインの再描画は 30 fps の上限に張り付いたまま。本文を出さずカーソルの形・点滅・
マウス要求だけを 200ms ごとに切り替える流し方（`toggles`）では、見えているペインの再描画の
要求は 修正前 / 新 で 器 OFF 10.05 / 10.05・器 ON 6.65 / 6.65 回/秒と一致した
（= 切替の描き直しは遅れも欠けもしない）。

### 回帰検出網

- セルフテスト項目 113: 裏タブのペインを**コマンド付きで起動**して実際に出力させ
  （1 行ごとにカーソルの形を切り替える = 毎行 `CursorBlinkingChange` が届く）、
  `PaneDelivery` の「渡した / 必ず渡した / 省いた」を 3 本の判定で見る（#2344。① 合図の往復が
  再確認の間隔で頭打ち ② 検出力 ③ 必ず渡す往復が出力に比例しない）。ゲートを外す
  `TAKO_2344_INJECT=nogate` は ① で、分類を戻す `TAKO_2344_LEGACY=1` は ③ で必ず落ちる。
  表へ戻したら申し送りが落ちて往復が再開することも見る
- `描き直しの合図の分類は表のとおり` / `カーソルとマウスの切替は必ずwakeupと対で届く`（実 PTY）:
  分類の表と、畳んだ合図の代わりに同じ read の `Wakeup` が必ず届くこと（= 畳んでも描き直しを
  失わない根拠）を固定する（#2344）
- `wakeupゲートは倒すまで次を送らない`（実 PTY）: 倒さずに 400ms 待って `Wakeup` が
  1 件も増えないこと、倒したら再開することを固定する。**片方だけ壊すと
  「起床しっぱなし（性能が戻る）」か「画面が止まる」のどちらかで落ちる**
- `履歴の平文行は末尾空白を落とし全角も欠けない`（実 PTY）: ペインログへ渡る文字列が
  末尾空白なし・全角のスペーサで欠けない・行内の空白は残る
- `groundの読み飛ばしが1バイト送りと同じ結果になる`: OSC tap の読み飛ばしが
  「1 バイトずつ送る」と完全一致（ESC 連打・中断・上限超過・全角混在を含む列で照合）

### ⚠️ 踏み抜きどころ

- **`tako` CLI を socket / token 明示なしで叩くと本番 GUI に当たる**。`pgrep` が空振りして
  `TAKO_SOCKET=""` になったワンライナーが `control.json` 経由で本番へ繋がり、
  本番にタブを 1 枚作ってしまった（即 close で復旧）。検証スクリプトは
  「discovery が見つからなければ即 exit」を必ず入れること
- **`tako tab new` は新しいタブへ切り替えない**。裏タブ計測のつもりで `tab new` だけ
  呼ぶと表タブを測ることになる。`tab select` まで打ち、`tako list` の `active` と
  `surface` で裏になったことを確認してから測る
- **永続バックエンド構成では `history_size()` が常に 0**（tmux が alt screen を使うため
  alacritty 側に履歴が積まれない）。「出力が流れたか」の判定材料には使えない
- 隔離インスタンスは**明示 pid でのみ**落とす（`pkill` の名前一致は本番にも当たる）

## `claude agents --json` の起動コスト（#1011。2026-08-28）

`claude agents --json` は **1 回 CPU 0.22〜0.23 秒 / 2.0 G 命令 / ピーク RSS 339 MB**
（Node の起動そのものが支配項）。tako はアカウント切替（#504 / #512）のため
**走査先の config ディレクトリごとに 1 本ずつ並列起動**する（#571 の対策として正しい設計）
ので、実測 4 走査先で 1 スキャン **CPU 0.89 秒**。master が worker を監視している間は
TTL 5 秒が実効間隔になるので **1 コアの約 18%** に達する。

削り方は 2 つで、**どちらも「答え」の解釈を 1 行も変えない**。

### 1. 前段ガード — 台帳（`claude_session`）で「起こさなくてよい Node」を見分ける

`<config dir>/sessions/<pid>.json` が **`claude agents --json` の出力と集合まで一致する**
（実測は `crates/tako-control/src/claude_session.rs` の冒頭）。これを `read_dir` + 小さな
JSON 数件で読み、`pid` の生存で絞って「その走査先に live な claude が居るか」を出す。

判断は **`agents_scan_plan`（純関数）** に閉じ込め、省くのは次が揃ったときだけ:

| 台帳の読み取り | 省けるか |
|---|---|
| `Live(空)` = ディレクトリを読めて 0 件 | **省く** |
| `Missing` = ディレクトリが無い | **他の走査先で台帳の仕組みが確認できていれば省く** |
| `Unreadable` = 在るのに解釈できない | 省かない |
| 既定 config dir（`AgentScanTarget::always_scan`） | 省かない |

`Missing` を「仕組みの確認」に紐づけているのが肝。**台帳を書かない claude** でも
ディレクトリは無いので、単体で空と読むと全走査先を取りこぼす（= #571 の再来）。
「どれか 1 つでも `Live` が読めた」= この claude は台帳を書く、を条件にしている。

### 2. 鮮度の用途分離 — キャッシュは 1 本のまま、許す古さだけ呼び出し側が決める

`AgentScanFreshness::Monitoring`（5 秒 = master の worker 監視）と `Ui`（30 秒 =
画面表示・一覧・定期スキャン）。**用途ごとにキャッシュを分けてはいけない**:
同じ瞬間に 2 本ぶん走査する形になり Node 起動が倍になる。1 本 + 鮮度要求なら
UI は監視側の再走査に**相乗り**でき、自分では起こさない。

**UI 側が 5 秒だと master 稼働時と同じコストになっていた**（#1011 で初めて定量化した）:
`chat_view::load_chat_refresh` は 2 秒 tick の中に居るので、5 秒窓では 5 秒ごとに必ず
再走査が起きる = 0.89 / 5 = **1 コアの約 18%**。これは master とは独立に、GUI モードで
claude の会話ビューを出しているだけで発生していた。30 秒にすると約 3%。
代償は「新しく起動した claude の認識が最悪 30 秒遅れる」だけで、既に解決済みのペインは
#466 の sticky が保つ。

### 壊してはいけないものをどう守っているか

- **#571（既定 config dir を必ず観測する）**: `always_scan` で構造的に保証。
  ガードの対象は明示アカウントだけ
- **上流のレイアウト変更**: 起こした走査先について「CLI が台帳の知らない pid を
  返していないか」を毎回突き合わせ（`agents_source_looks_complete`）、
  取りこぼしを見つけたら**プロセス寿命でガードを止める**。既定は常に起こすので
  レイアウトが変わればその場で検出される
- **#466（sticky live 解決）**: 省いた走査先は「観測できて 0 件」= 成功の空配列を返す。
  `None`（取得失敗）にすると merge の `any_ok` を汚す
- **#877（Windows は `platform::child_cmd`）**: 起動経路には触っていない。
  生存判定も境界（`platform::process::pid_alive` / `procinfo::snapshot`）を通す

### 実測（同一バイナリ A/B。`TAKO_1011_LEGACY=1` が旧挙動。交互 3 反復）

| arm | 起こした Node | CPU（user+sys） | 走査結果 |
|---|---|---|---|
| legacy | 4 / 4 | 0.89 / 0.87 / 0.89 s | 17 / 13 / 13 件 |
| new | **2** / 4 | **0.50 / 0.46 / 0.45 s** | 17 / 13 / 13 件 |

鮮度分離だけを見る列（監視 → 6 秒待つ → UI → 監視 の 3 呼び出し）:
legacy = 8 本 / CPU 1.80 s、new = 4 本 / CPU 0.95 s。
**結果は両アームで完全一致**（`session_id` 順の安定ダンプを `diff` して 0 行差）。

### 「答え」に昇格させなかった理由（次のスライスの判断材料）

台帳は `claude agents --json` を**完全に置き換えられる**（フィールドまで一致し、
`status` は逐次更新され、終了時にファイルが消える。詳細は `claude_session` の冒頭）。
そうすれば Node 起動は **0 本**になる。やらなかったのは、これが公開仕様ではない
内部レイアウトで、変わった瞬間に「エージェント 0 件」= worker 監視の無言の破綻に
なるため。**ガードなら誤っても「Node を起こす」側に倒れる**。
昇格するなら「低頻度で CLI と突き合わせて食い違ったら恒久フォールバック」等の
検証機構を先に設計すること。

### ⚠️ 踏み抜きどころ

- **`read_dir` の `NotFound` と他のエラーを混ぜない**。前者は「そのアカウントで
  claude が一度も起動していない」、後者は「判断材料が無い」で意味が違う
- **`*.json` が在るのに 1 件も解釈できないなら `Unreadable`**（上流がこの場所を
  別の用途に使い始めた疑い）。空扱いにすると全部取りこぼす
- **pid の生存判定を pid ごとに `pid_alive` で引かない**。Windows は 1 回ごとに
  Toolhelp スナップショットを採るので、走査先 × セッション数ぶん積む。
  `read_ledgers` がオラクルを 1 回だけ組む
- **検出力は故障注入で見る**（`TAKO_1011_INJECT_LEDGER_GAP=1`）。上流のレイアウト変更を
  こちらで再現できないので、「台帳が CLI の知る pid を 1 つ知らない」状況を作って
  ガードが止まることを実測する（#858 と同じ作法）

### #2017: 監視の走査を tako mod の報告で置き換える（2026-10-13。エピック #2011 の S2）

本番 v0.8.31 の実測で tako-app の**回収済みの子プロセスの CPU が 1 コアの 24.4%**（本体 18.7% より大きい）。
中身は master の監視（`worker_status` / `orchestrator self`）が起こす `zsh -l -c '…; claude agents --json'`
だけ（4 アカウント × 鮮度 5 秒）。#1880 で状態の一次ソースは mod の報告になっていたのに、会話 ID が
取れると**報告の有無にかかわらず**走査し、その状態を後段で mod の値に上書きして捨てていた。

- **判断は `claude_mod::monitor_plan` の 1 本**: 報告が `MONITOR_SKIP_FOR`（20 秒 = heartbeat 15 秒 + 余裕）
  以内で会話 ID を持ち、名指しの会話 ID（レジストリ）と食い違わなければ、会話 ID も状態も報告から採る
  （応答の `agents_scan.skipped`）。**`FRESH_FOR`（45 秒）より短くする理由**: claude が `ended` を送れずに
  落ちたとき、報告は 45 秒新鮮なまま残る。20 秒で走査へ落とせば gone を heartbeat 1 回ぶんの遅れで拾える
- **走査を起こすときは範囲で絞る**（`ScanScope::{Session, Under}`）: 台帳の行を「その会話 ID」「その
  ペインの子孫の pid」へ絞ってから #1011 の `agents_scan_plan` へ渡す = **範囲に claude の居ない明示
  アカウントは起こさない**。既定は #1011 どおり必ず起こす（自己検証の機会を残す）。台帳の会話 ID は
  `/clear` で古くなりうるので、会話 ID で絞って見つからなければ全部で引き直す（修正前と同じ答え）
- **キャッシュは走査先ごと**（上の「1 本のまま」を改めた）: 範囲を絞った走査が他の走査先の答えを
  古いまま残せないため。**用途ごとに分けない原則はそのまま**（鮮度は呼び出し側が決める）
- **ログインシェルを外す**: `stale_binary::launcher_path`（#1968 と同じ解決口）で得た実体を直接起こし、
  PATH の先頭に実体の置き場を足す（npm の `#!/usr/bin/env node` 対策）。起こせなければ（起動失敗・
  126 / 127）以後はログインシェル = 修正前の形へ自動で戻る
- **UI スレッド**: `orchestrator self` は会話 ID の解決と状態の照会を UI スレッドの dispatch で
  直に呼んでいた（`resolve_session_id_for_backend` を包んだ口なので #1984 の番犬の綴りに掛からなかった）。
  先取り（`ProbeNeeds::self_scan`）へ載せ、器のあるペインは mod が答えていても先取りの内側で dispatch する
- **GUI のセッションカタログ（30 秒）**: 監視の 5 秒走査に相乗りしていたので、監視を止めると単独で
  30 秒ごとに全アカウントを起こす形が残る。報告が会話 ID を運んでいるペインは報告から埋め
  （`sessions::detected_from_mod` / `merge_detected`）、残りのペインに子プロセスがあるときだけ絞って走査する
- **15 回/分 の出どころ（S0 の実測と想定 12 回/分の差）**: 1 本のキャッシュの寿命は**走査の完了から**
  数えるので、上限は 60 / (5 + 所要) 回/分（12 回/分を超えられない）。同じ日の本番の読み取りでは
  まとまりの間隔 5.6〜5.8 秒 = 10 回/分・40 本/分。1 本の走査は `zsh -l -c …` → exec した
  `claude agents --json` の **2 つのコマンド行で同じ pid に見える**ので、`pgrep -lf` の行で数えると 2 倍
  （同じ 60 秒窓で pid 40 本 / 行 80 本）。S0 の 60 本/分はこの数え方の差（10 Hz の標本が片方の行しか
  拾わない pid が混ざる）と読むのが整合する（1 本のキャッシュから 15 回/分は出ない）

**実測（同一バイナリ A/B。`bash scripts/test-agent-scan-mod-2017.sh`）**: 隔離 GUI（tako-vd・器あり・一時の HOME）に
走査先 4（既定 + 一時アカウント 3 = 本番と同じ本数）と mod 入りの実 claude 4 本（偽 Messages API）を置き、
master の watch 相当に 4 ペインの `orchestrator status` と `self` を 5 秒ごとに叩いて 60 秒ずつ測った。
走査は GUI の PATH の先頭に置いた `claude` の包みで数えた（直接起動の走査は 0.15 秒で終わり、10 Hz の `pgrep` は取りこぼす）。

| arm | 起こした走査 / 60 秒 | うちログインシェル経由 | 回収済みの子の CPU / 60 秒 | 本体の CPU / 60 秒 |
|---|---|---|---|---|
| 旧（`TAKO_2017_LEGACY=1`） | 44 本（4 アカウント × 11 回） | 44 本 | 6.68 秒 | 1.78 秒 |
| 新 | **0 本** | 0 本 | **0.29 秒**（1/23） | 1.71 秒 |

同じ条件の別の 2 回も 40 → 0 本・6.03 → 0.28 秒 / 44 → 0 本・6.33 → 0.30 秒。4 ペインの status と会話 ID の有無は
新旧で同じ。新に残る子の CPU（0.29 秒）の内訳は未分解（`claude agents --json` は 0 本なので器への tmux の問い合わせ等）。報告を止めた（mod が叩く CLI の
`mod report` だけを失敗させた）claude は 20 秒で `agents_scan.reason = mod_aging` になり、走査は**そのアカウントと
既定の 2 本だけ**（12 秒で acct-b 1 本・既定 1 本）。報告が戻ると `mod_fresh` へ戻り走査 0 本。`tako mod off` の
ペインの mod の無い claude は `reason = disabled` で走査へ落ち、会話 ID は走査で解ける。
**本番の修正後の値は着地後に計測**（修正前の本番は 40〜60 本/分・子の CPU 24.4%）

### #2041: 残りの走査を mod の報告で埋める（2026-10-15。エピック #2011）

#2017 の後に走査を起こす口が 2 つ残っていた。

- **GUI モードのチャット表示**（`chat_view::load_chat_refresh`）: 2 秒 tick のたびに全アカウントの
  `live_claude_sessions` を問い、鮮度 30 秒（#1011 の `Ui`）ごとにアカウント数ぶん起こしていた。
  `collect_chat_targets`（UI スレッド・メモリだけ）で監視と同じ `monitor_plan` を引き、新しい報告のあるペインは
  `LiveClaudeSession::from_mod`（会話 ID・モデル・`status_word` の状態。ctx% は持たない = 既存の
  mod → 画面 → transcript の段が採る）で埋める。走査は `chat_scan_ask`（子プロセスが動いていて報告の無いペイン）が
  残るときだけ `live_claude_sessions_asking` で `ScanScope::Under` に絞る。報告を送るのはペインの env で mod を
  読んだ claude なので対話型として扱う（#2017 のカタログの `detected_from_mod` と同じ前提。人がペインで打った
  `claude -p` も報告しうるのは同じ）
- **`/clear`・`/resume` の後のレジストリの会話 ID**: レジストリは spawn 直後の会話 ID のままなので、
  `worker_status` の名指しが報告と食い違い（`session_mismatch`）5 秒ごとに走査し続けていた。走査は古い会話 ID に
  ついて答え（実測で status は idle のまま）、`resolved_session_id` も `/clear` 前の会話を指したまま。
  器のあるペインはセッションカタログの 30 秒走査（#2017 の `from_mod`）が書き戻すまでで、**器の無いペインは
  カタログの走査が止まる構成（`tmux_persist` が偽）なのでずっと**。`claude_mod::follow_session` が「名指しが
  レジストリの記録そのもの・報告が監視の答えになる・会話 ID が違う」ときだけ報告の会話 ID を返し、
  `finish_worker_status`（background）がそれを名指しにしてレジストリへ書き戻す（`agents_scan.registry_followed`）。
  呼び出し側が記録と違う会話 ID を明示したら #2017 どおり走査（その会話について答える）。ペインの取り違えは
  `verify_ctx_pane_identity` が先に報告ごと捨てる

**実測（同一バイナリ A/B。`bash scripts/test-session-scan-mod-2041.sh`）**: 隔離 GUI（tako-vd・一時の HOME）に走査先 4
（既定 + 一時アカウント 3）と mod 入りの実 claude 2.1.294（偽 Messages API）を置き、走査は GUI の PATH の先頭の
`claude` の包みで数えた。

| 段 | 旧（`TAKO_2041_LEGACY=1`） | 新 |
|---|---|---|
| chat: GUI モード・claude 4 本（4 アカウント）がチャット表示の 60 秒 | 8 本（各アカウント 2 本。2 回とも同じ） | **0 本**（2 回とも） |
| chat: mod の無い claude（acct-c）を足した 35 秒 | — | 2 本（acct-c 1・既定 1 = 絞った走査）。そのペインもチャット表示になる |
| clear（器あり）: `/clear` 後の監視（5 秒ごと）25 秒 | 2 本（1・2 回目が `session_mismatch`、3 回目以降はカタログの 30 秒走査が書き戻して `mod_fresh`） | **0 本**（1 回目で `registry_followed`・以後 `mod_fresh`） |
| clear（器なし = `TAKO_PERSIST=0`）: 同じ 25 秒 | 12 本（6 回とも `session_mismatch`・レジストリは古いまま。2 回とも同じ） | **0 本**（同上） |

表示（4 ペインの `pane_display` = chat・`chat_header` 4 件）と 1 回目の状態（idle）は新旧で同じ。本物の `~/.claude*` に
検証の会話（会話 ID の transcript・作業フォルダの projects の dir）は 1 件も書かれていない

## 上限の見出しはペイン幅で折り返される（#1123。2026-09-04）

停止判定（`is_limit_exhausted_line` / `entitlement_block_line`）と解除時刻
（`parse_reset_at`）はどれも **1 論理行**を入力に取るのに、材料は
`visible_lines()` = **折り返し後の物理行**だった。狭いペインでは見出しが割れて
どの物理行も規則に当たらず、自動復帰・`WORKER_ERROR`・メーターが**同時に**外れる
（実発生 = 幅 21〜25 桁の worker 4 体が解除後 7.5 時間停止）。

### 折り返しの正体（実測 = claude 2.1.258 を 25 桁の tmux ペインで動かした）

**claude 自身のハードラップ**であって端末のソフトラップではない。証拠は 3 つ:

- 語の境界で折れ、続きが**字下げされている**（ソフトラップは列で切れて字下げしない）
- `tmux capture-pane -J`（= ソフトラップを 1 本へ戻すオプション）で採っても
  **割れたまま**。alacritty の `WRAPLINE` も立たない
- 幅 25 に対して、次の語を足すと必ず 25 を超える位置で折れている

したがって Issue が挙げていた「`-J` / `WRAPLINE` で戻す」案は**成立しない**。
テキストの字下げから論理行を組み直すしかない。

### 続きの字下げ幅は内容の列とは限らない

同じ画面の同じ `⎿` の塊で 2 通りを実測した:

```text
  ⎿  Tip: Run tasks in        ← 続きは内容の列（5 桁）
     the cloud while you
     · clau.de/web            ← 中黒で始まる続きもある（目印にしてはいけない）

  ⎿  Stop hook                ← 続きは塊の列（2 桁）
  error: Failed
```

だから「先頭行の内容列と一致する字下げ」では判定できない。採ったのは
**「字下げがあり、目印で始まらない非空行は続き」**という緩い規則
（目印 = `⎿ ⏺ ❯` と罫線。字下げが 0 の行は必ず新しい塊）。

### 安全性は「候補を増やすだけ」で担保する

`unwrap_wrapped_lines` は判定を**置き換えない**。4 つの呼び出し側
（ステータスバーのメーター / `detect_worker_error` の上限と阻害 / 解除時刻 /
ダイアログ種別）はいずれも**物理行を先に走査し、外れたときだけ**論理行へ落ちる。

- 折り返しの無い画面では論理行 = 物理行なので**判定が 1 ビットも変わらない**
  （#1093 / #1096 / #1106 の既存テストが不変で緑）
- 結合が「当たっていた判定を消す」ことが構造的に起きない
  （物理行の結果が先に返る）
- `is_limit_exhausted_line` と `entitlement_block_line` の**排他は結合後も保たれる**
  （同じ 1 本の文字列に両方を当てるので、判定順に依らず一意）

過剰な結合には歯止めを置く: 空行は塊の切れ目・継続 12 行まで・1000 文字まで。

### ⚠️ 踏み抜きどころ

- **`·`（中黒）を目印に入れない**。実採取の `⎿` の塊に `     · clau.de/web` が
  **続き**として現れる
- **`tail_lines` の後で結合しない**。あれは空行を落として反転するので、
  空行で切れているはずの塊がつながる。結合は**元の順の全行**に対して行い、
  そのあとで末尾から取る（`unwrapped_tail` / `unwrapped_tail_of`）
- **狭幅の「ダイアログ構造」はここではなく `tako_core::dialog` 側で直した**
  （#1131 = 折り返しの結合 / #1143 = カーソル画面外の anchor と切り詰め申告）。
  この節（`limit_resume::unwrap_wrapped_lines`）が受け持つのは**上限停止の見出し行**の
  結合だけで、選択肢の構造は `dialog::unwrap_dialog_lines` / `detect_choice_list` が持つ。
  2 つの結合器を混ぜないこと（見出しは語境界で折り返すが、`/model` の説明列は
  **セル単位**で割れるので同じ規則では継げない = #1143 の実採取）
## ctx% とモデル名の取得元（#1021。2026-09-04 実測）

`claude agents --json` は **2.1.258 で `contextPercentUsed` / `model` を返さない**。
この経路だけに頼っていたので ctx% 依存機能（`orchestrator self` の `ctx_percent` /
`worker_status` / #749 の閾値判定 / チャットヘッダの残量バー #702）が静かに全滅していた。

### 上流の実物（どれが使えてどれが使えないか）

| ソース | ctx% | model | 備考 |
|---|---|---|---|
| `claude agents --json` | ✗ | ✗ | 出力キーは `cwd` / `kind` / `name` / `pid` / `sessionId` / `startedAt` / `status` の 7 つ。`contextPercentUsed` は**バイナリの文字列表からも消えている**ので改名でもない |
| セッション台帳（#1011） | ✗ | ✗ | 全キー和集合を採取して確認（ctx / model は無い） |
| **transcript の最後の assistant 行** | ✓ | ✓（モデル **id**） | `message.usage` と `message.model`。式は下記 |
| **ペインの画面** | △ | △ | 出ているならそれが正（claude 自身の答え）。ただし**既定構成では出ない**（下記） |

### claude 自身の式（transcript から再現できる）

statusLine フックの stdin JSON（`.context_window.used_percentage`）の算出は

```text
used% = clamp(round(total_input_tokens / context_window_size * 100), 0, 100)
total_input_tokens = input_tokens + cache_creation_input_tokens + cache_read_input_tokens
```

分子は**最後の API 応答の usage** = transcript の最後の assistant 行の `message.usage`。
正本は `tako_core::ctx_usage::used_percent`。

**`context_window_size` はどこにもファイルとして残っていない**（transcript の全行種別にも
`~/.claude.json` の `autoCompactWindowsCache` = null にも無い）。上流は「`[1m]` 接尾辞」
「組織モデルカタログの `native_1m` フラグ」「`CLAUDE_CODE_MAX_CONTEXT_TOKENS`」
「auto-compact の窓」から実行時に解決するので、**静的な表は原理的に権威になれない**。
だから `declared_context_window` は**実測できた族だけ**を返し、それ以外は `None`
（推測して 5 倍ずれた ctx% を出すと早すぎる自動ハンドオフを起こす）。

### 画面は「claude 自身の答え」だが既定構成では出ない

claude の**組み込み**表示（`NN% context used` / `NN% until auto-compact` /
`Context low (NN% remaining)`）は

```text
warn 閾値 = 窓 − 33000 トークン（level === "ok" のときは何も描かない）
```

なので **1M 窓では ~96.7% を超えるまで一切出ない** = #749 の 50〜60% 閾値には届かない。
`ctx NN%` が普段見えているのは**ユーザーが設定した statusLine スクリプト**の出力。
statusLine を外した実 claude で「フッターに ctx 表記が 1 つも出ない」ことを実測した。

なお組み込みの 3 形式は **% が語の前**に来るので、`ctx` / `context` の後ろから
% を探す旧実装では取りこぼす（`Context low (12% remaining)` は残量なのに 12% 使用と
**誤読**していた）。`terminal::builtin_ctx_percent` がこの 3 形式を先に見る。

### だから優先順は「mod → 画面 → transcript → none」

- **mod**（#1880）: tako mod の報告が新鮮（45 秒以内）ならそれが正。`$.session.usage()` は
  claude 自身の答えで、**窓も claude が答える**ので statusLine の有無にも宣言表にも依らない。
  初回応答の前（`percent` が欠ける）は落ちるが、窓は mod の値を transcript の計算に使う
- **画面**が数値を出しているならそれが正（claude 自身の計算結果。窓の推定が要らない）
- 画面が黙っていれば **transcript**（式は厳密だが窓の解決が推定を含む）
- どちらも駄目なら **none + 理由**（`ctx_reason`。無説明の `null` を返さない）

両方あるときは**突き合わせて差を申告する**（`ctx_screen_delta` / `warnings`。mod を採ったときは
画面 − mod の差。窓が 2 つあるセッションでは近いほうとの差 = 下の #3164 の節）。
mod を使わなかった理由は `ctx_mod_reason`（`ctx_reason` は「null の理由」のまま）。
上流が窓の決め方を変えたら差として現れるので、静かに嘘をつくのではなく気づける
（#1011 の「自己検証つきの内部レイアウト利用」と同じ型）。窓は**画面からの逆算**を
先に試すので、宣言表が古くても画面が出ている環境では実態へ追従する。

### 窓は 2 つある: 閾値と比べるのは `judged`（#3144。2026-12-22 実測）

Claude Code の「窓」は 2 つあり、同じセッションで値が違いうる（2.1.353 を偽 Messages API + 一時の設定 dir で実測。
347,304 トークン・`/autocompact 400k`）:

| 読む口 | 分母 | 値 |
|---|---|---|
| `$.session.usage()` の `context.window` / `percent`、フックの stdin の `context_window.context_window_size` | **モデルの窓** | 1,000,000 / 35% |
| `$.session.usage({ breakdown: 'summary' })` の `breakdown.rawMaxTokens`、statusLine の `used_percentage`、`/context` | **自動圧縮の窓** | 400,000 / 87% |
| `breakdown.autoCompactThreshold` | 自動圧縮が走るトークン数 | 367,000（窓 − 33,000） |

- 窓は**モデルごと**で、`/autocompact`・`/model` ですぐ変わる（haiku へ替えて 1,000,000 → 726,098 に変わるのも見た）。
  だから固定値にも控えにもせず、mod が報告のたびに読む（`summary` は手元の見積もりで API を呼ばない。約 3 ms）
- `/compact` の直後は次の応答まで `tokens` / `percent` が欠け、窓だけが残る。transcript には圧縮前の usage が残るので
  **圧縮の窓の分子は mod のトークン数だけ**（transcript で割ると 90% 台になり、圧縮した直後に引き継ぎの知らせが出る）
- 自動圧縮を切ると `isAutoCompactEnabled: false`（`auto_compact_off`）= モデルの窓で比べる

`ctx_percent` は今までの意味（モデルの窓）のまま残し、閾値と比べる値を `CtxResolution::judged`
（`ctx_usage::judge` = `ctx_percent` と圧縮の窓に対する割合の大きいほう。窓が分からないときだけ画面も候補）に分けた。
**閾値と比べる所を足すときは `percent` でなく `judged` を使う**（番犬 `issue1880_mod_primary_watchdog.rs`）。

### 画面の値はどちらの窓の割合か（#3164。2026-12-23 本番で実測）

圧縮の窓が 40 万で mod が使用量を答えているセッション 23 本のうち、22 本の画面は圧縮の窓に対する割合を、1 本は
モデルの窓に対する割合を出していた。**片方に決めつけず、毎回近いほうと比べる**（`ctx_usage::compare_screen` の
1 本。mod との比較も会話記録との比較もここを通る）。その 23 本を 7 分間くり返し読んだ 1,173 回のうち、±1 を
超えたのはモデルの窓とだけ比べると 1,122 回、近いほうと比べると 8 回（どれもターンの途中）。

- 比べた相手は `ScreenAgainst`（モデルの窓 / 圧縮の窓 / 圧縮の窓が分からない）に残し、警告の文はそれで分ける。
  応答の欄は増やさない（窓が同じセッションの応答を変えないため）
- mod が使用量を答える前（`mod_no_usage`）に画面が圧縮の窓の割合のほうに近ければ、`ctx_percent` は会話記録から
  出したモデルの窓の割合にする。画面の値をそのまま入れると、mod が答え始めた途端に 34% → 19% と下がって見える
- そのとき `judged` は画面の値のまま（`ctx_judged_by: "screen"`）。圧縮の直後に会話記録へ残る圧縮前の値は、
  小さくなった画面の値がモデルの窓の割合の側に近いので採らない
- **±1 は広げていない**: 走っている間は画面が mod の報告より先へ進み（報告は変化があるときと 15 秒ごと）、
  窓が 40 万だと 4,000 トークンで 1 ポイント動くので、ターンの途中に数ポイントの警告が出ることはある
  （上の 8 回。最大 4 ポイント。待機中の 906 回は差が 0）

### 圧縮の後・次の応答の前（#3168。2026-12-23 実測）

Claude Code は待機中のセッションも自動で圧縮する。その後に応答が無い間、会話記録の最後の usage は圧縮**前**の値で、
画面（0%）と mod（`mod_no_usage`）はもう圧縮後を答えている。両方を比べると、次の応答まで「ずれています」が載り続ける
（本番の 66 本のうち 15 本）。会話記録の読み手（`transcript::last_context_usage_at`）は、最後の usage より後に
圧縮の行（`type: system` / `subtype: compact_boundary`）があれば `TranscriptCtx::compacted` に印と
`compactMetadata.postTokens` を入れて返し、判断は `ctx_usage::resolve_with_window` が持つ。

- **画面との差を出さない**。`postTokens` とも比べない: 画面は 0% なので、±1 を超える差が 15 本中 11 本に残る
- **画面に値が無ければ分子は `postTokens`**。無い・正の整数でない・行が途中で切れているときは、圧縮前の値へ戻さず
  null と `ctx_reason: "post_compact_unknown"`。圧縮が続けば最後の 1 回だけを見る（後の 1 回が読めなくても、前の
  圧縮の値へは戻らない）
- **画面に値があるときの `ctx_percent` / `ctx_judged_percent` は動かさない**。画面がまだ圧縮前の値を出している一瞬は、
  #3164 の読み替え（圧縮の窓の割合 → モデルの窓の割合）が今までどおり効く
- サブエージェントの圧縮（`isSidechain`）・道具の結果に引用された行・`microcompact_boundary` は数えない
- 読む範囲は変わらない（末尾 1 MiB を後ろから、usage の行に当たるまで。無ければ全走査）
- `postTokens` は**次の応答の usage より小さい**（手元の 690 回で中央値 9 万トークンの差。システムプロンプト・ツールの
  定義・添付が入らない）。圧縮の直後は 100 万の窓で 2%、次の応答で 11% のように出る

#749 の tick は会話記録の値を控えて使い、対象が無い間（mod か画面が答えている間）は読み直さない。圧縮の後に mod の
使用量が欠けた最初の tick では、何時間も前の控えが出てくる。**読み直す時期（30 秒）を過ぎた控えでは知らせを送らず**、
同じ tick で読み直した値を次の tick で使う（`TranscriptCtxScan::stale`）。A/B は `TAKO_3168_LEGACY=1`
（検証プロセスだけ）、実経路は `ONLY=boundary scripts/test-mod-primary-1880.sh`。

### 4 経路が同じ 1 実装を通る

`tako-control::claude_ctx::resolve` が材料の集め方を持ち、判断は
`tako_core::ctx_usage::resolve_full`（純関数。mod → 画面 → transcript）。通るのは
`orchestrator self` / `worker_status` / #749 の tick（`drive_handoff_nudge` + `tako-app::handoff_ctx`）/
チャットヘッダ（`chat_view::load_chat_refresh`）。各経路の取得元は外から読める
（`orchestrator self` の `ctx_source` と `auto_handoff_tick` / `worker_status` の `ctx_source` /
`tako ui-mode` の `chat_header`）。この配線は番犬 `issue1880_mod_primary_watchdog.rs` が縛る。

**#749 の tick は 2 秒間隔なので transcript を UI スレッドで読まない**
（`handoff_ctx` が 30 秒間隔の background でセッションカタログと transcript を読み、
結果だけを控える。プロセスは 1 つも起こさない）。画面から読めているペインは
そもそも対象にならないので、通常運転では走査対象が空になる。

### 実測（本番の稼働ペイン。窓 1,000,000 で 8/8 一致）

`claude-opus-5` / `claude-fable-5` / `claude-fable-5-1` の 8 ペインで、
transcript から算出した値が画面の `ctx NN%` と**すべて一致**した
（200,000 を要求する組は 1 つも無い）。この 8 組は
`ctx_usage::tests::本番で実測した8組がすべて窓1mで画面と一致する` が固定している。

A/B は `TAKO_1021_LEGACY=1`（画面も transcript も見ない = #1021 前）と
`TAKO_1877_S2_LEGACY=1`（mod を見ない = #1880 前）。

### ⚠️ 踏み抜きどころ

- **`agents --json` の値を先頭に残す**（上流が将来また返すならそれが最も権威）。
  消すと「返るようになったのに使わない」状態が固定される
- **サブエージェントの usage を数えない**（`isSidechain` を除外）。master の
  文脈使用率ではない
- **transcript を全走査しない**。末尾 1 MiB を後ろから読み、見つからないときだけ
  全走査へ落ちる（数 MB のファイルを 2 秒 tick にぶら下げない）
- **会話記録の usage を読むときは圧縮の行も見る**（#3168。番犬 `issue1880_mod_primary_watchdog.rs`）
- **`window` が分からないモデルで推測しない**。画面が出ているときはそちらが使われるので、
  黙って 5 倍ずれた値を出すより「採れなかった」と言う方が安全

## 2 秒 tick が撮る画面（#1301。2026-09-11）

2 秒ごとの定期更新（`periodic_prep`）は、**全タブ・全ペインの画面を丸ごと**
スナップショットする経路を 2 本持っていた（#1001 の計測で H2 / H3）。

| | 撮っていたもの | 実際に要る材料 |
|---|---|---|
| `refresh_agent_metrics` | `agent_metrics()` → `visible_lines()` → `screen()` → `snapshot_opts()`。**ゲート無し**で全ペイン | フッター 8 行 + 上限見出し 24 行（`parse_agent_metrics`） |
| `drive_queued_message_recovery` | **判定の前に** `visible_lines()`。H2 の 6 行あとなので同じペインを 1 tick に 2 回 | 最下部のプロンプト行（`bottom_prompt_content`） |

### 効くのは「読む行数」ではなく「`Screen` を組まないこと」

`snapshot_opts` は 1 回ごとに `vec![(char, CellStyle); cols * rows]` を確保し、
行ごとに `ScreenLine`（`String` + `Vec<StyleRun>` + `Vec<usize>` = **3 確保**）を組む。
`visible_lines()` はそこから `text` だけを取り出して**残りを全部捨てる**。#1001 の
`sample` でアイドル時のメインスレッド非アイドルサンプル 4/4 がこの経路
（`ScreenLine::clone` / `_xzm_free`）だったのは、この捨てている確保のぶん。

`TerminalSession::tail_lines(n)` は `Screen` を通さず、グリッドから末尾 n 行を直接
組む（#816 の `history_plain_lines` と同じ「後ろから境界を探して 1 本だけ組む」作法）。
**ペインの rows が n 以下なら読む行数は 1 行も減らない**ので、節約の主体は確保のほう。
実測条件でも 1 ペインは 119x21 で、22 ペインならもっと低い = 行数はどのみち窓より少ない。

### alt screen ゲートが効くのは「器なしのペイン」だけ

`refresh_agent_metrics` に足した `is_alt_screen()` ゲートは**取りこぼしを増やさない**が、
**tmux バックエンドのある構成（= 既定）では 1 枚も落とさない**。器つきのペインは
tmux クライアント自身が alt screen へ入るので、**中身が素のシェルでも true** になる
（`remote_open_watchdog` が固定している性質。実測: 隔離 GUI の素のシェルペインの
`tako list` が `"alt_screen": true`）。効くのは `persist off` の直接ペインだけ。

### 走査窓の正本は 1 箇所（`tako_core::terminal::AGENT_TUI_TAIL_LINES` = 48）

採る側（`agent_metrics` / `drive_queued_message_recovery`）と読む側
（`parse_agent_metrics` / `claude_tui::queued_messages_pending`）が同じ定数を引く。
片方だけ広げると「画面には出ているのに読めない」になるので、**コンパイル時 assert**
（`const _: () = assert!(AGENT_TUI_TAIL_LINES >= …)` 2 本）でビルドごと止める。

48 の根拠は「読む側の窓の広いほう + 余裕」:

- フッター窓 8 物理行 / 上限見出しの窓 24 物理行（外したら **24 論理行**で再走査 = #1123）
- 実採取（25 桁の狭いペイン・#1123 の fixture）で見出しは画面末尾から **16 物理行**目
- 物理 24 行の窓に 2 倍、実採取の 16 行に 3 倍の余裕

### 実測（隔離 GUI・`tako-vd` 上・状態 1 = アイドル）

条件は #1001 §2 と同じ（`TAKO_ISOLATED=1` + `TAKO_PERSIST=1` = tmux バックエンドあり /
全ペインが素のシェルでプロンプト待ち / **同一プロセスでペインを増やす** / 各段階 20 秒 × 3 窓）。
命令数を主指標にするのは、別 worker の cargo build で load average が 75〜100 あり
壁時計が汚染されるため（#816 の計測の作法と同じ）。

| 段階 | ペイン / タブ | before 命令数/秒（3 窓・M） | after 命令数/秒（3 窓・M） |
|---|---|---|---|
| A | 1 / 1 | 4.79 / 4.41 / 4.62 | 4.83 / 5.33 / 6.25 |
| B | 4 / 1 | 4.45 / 5.50 / 7.52 | 6.11 / 3.93 / 7.11 |
| C | 12 / 3 | 8.83 / 6.72 / 7.58 | 5.80 / 5.70 / 6.59 |
| D | 22 / 5 | 9.28 / 9.81 / 12.34 | 7.47 / 7.17 / 6.19 |

**ペイン 1 枚あたりの傾き（全 12 窓の最小二乗）= 0.271 → 0.068 M 命令/秒/ペイン**
（2 秒 tick 1 回あたり 0.543 → 0.135 M 命令/ペイン）。22 ペインの `phys_footprint` も
46.4 → 39.9 MB（毎 tick 捨てていた確保がそのまま消える）。

**1 ペインの点（段階 A）は固定費が支配的で負荷のばらつきに弱い**ので、
2 点差だけで判断せず全窓の最小二乗も併記する（2 点差では 0.247 → 0.087）。

### 踏み抜きどころ

- **`state.observe` にはフル画面が要る**。`screen_settled` は画面全体の前 tick との
  一致を見るので窓では代用できない。だから C3 は「先に末尾窓でヒントの有無を見て、
  出ているペインに限ってフルを採る」形になる（ヒントが出るのは滅多に無い）
- **`tail_lines` の起点は `display_offset` を引く**。ビューポートは grid の
  `Line(-d ..= rows-d-1)` なので、引き忘れるとスクロール中に履歴の行を返す
  （故障注入で単体テストが落ちることを実測済み）
- **番犬は経路の形を見る**（`tick_snapshot_watchdog`）。`session.visible_lines()` は
  最短で目的を果たす自然な書き方なので、次に触る人が気づかず戻す。見た目には壊れず
  ペイン数に比例して重くなるだけなので、機械検査で止める

## セキュリティ方針

- IPC / MCP は localhost のみ + セッション毎のランダムトークン必須（FR-2.3.4）
- `tako send` / `tako_send_input` は任意コマンド実行と等価な力を持つため、
  「トークンを持つ = アプリ内で起動されたプロセスのみ」が防御線
- リモート接続は Tailscale Serve 経由のみ（tailnet 内限定・WireGuard E2E 暗号化。
  daemon は 127.0.0.1 bind。認証は二層: ① Tailscale identity + ② 機器ペアリング。
  公開インターネットへの露出なし。脅威モデルは `.agent/threat-model-remote.md`）

### OS の URL ハンドラへ渡す前の検査（境界 B8。#1376）

tako が「開く」URL の出どころは**第三者が書ける場所**しかない（ターミナル画面 /
Markdown / PDF のリンク注釈 / ポート検知の提案チップ）。OS の既定ハンドラ
（macOS の `open` / Windows の `ShellExecuteW`）は **URL でない文字列も開く**ので、
`file:` URL・UNC パス（`\\host\share\payload.exe`）・ローカルの実行ファイルパスを
そのまま渡すと、受け取った PDF のリンクを 1 回クリックするだけで任意のプログラムが起動する。

判定の正本は `tako_core::url_guard` の 1 実装で、**2 段構え**で使う:

| 段 | 関数 | 通すもの | 掛かる場所 |
|---|---|---|---|
| 経路側 | `check_browser_url` | http / https のみ | 画面リンク（検出時点で `links.rs`）/ md / **PDF のリンク注釈** / **提案チップ** |
| 境界側 | `check_os_handler_url` | 上 + `OS_HANDLER_SCHEMES` | `os_integration::open_url` / `open_url_wait`（B8） |

境界側の許可集合（`OS_HANDLER_SCHEMES` = http / https / `x-apple.systempreferences`）は
**tako 自身が組み立てる URL** の棚卸しで決めてある（FDA のパネル = `fda::open_settings`、
バッテリ設定 = `sleep_guard::open_battery_settings`）。第三者由来の文字列が届く経路は
経路側で http / https に絞ってあるので、ここへ足したスキームはその経路からは届かない。

- **経路側を 1 行外しても B8 で止まり、B8 の許可集合が広がっても経路側で止まる**。
  片方だけで守らない（#1371 が消したのは cmd.exe = 「URL が途中で切れない」話で、
  スキームの検査ではない）
- **1 文字のスキームは URL と見ない**（`C:\payload.exe` のドライブレター）。
  RFC 3986 上は合法だが実在しないので、ここを通すとローカルの実行ファイルが
  「URL」として OS へ渡る
- 弾いたときは**黙って捨てず**通知へ出す（共有の通知欄 = `remote_notice`）。
  診断に残すのは理由の分類（`UrlBlocked`）だけで、**リンク文字列そのものは出さない**
  （PDF の中身はペイン内容に相当する）

### 待たずに起こす子は刈り取り係へ（境界 B8。#3048）

境界 B8 が結果を待たずに起こす子（macOS の `open` / 通知の `osascript`・Windows の `explorer.exe /select,`・
その他 unix の `xdg-open`）は、すべて `os_integration::spawn_reaped` の 1 実装で起こし、起こした子は
刈り取り係 `tako_core::probe::reap_in_background`（#1979 で打ち切った子を看取るのと同じ口）へ渡す。
呼び手（リンクの ⌘クリック・既定のアプリで開く・Finder で表示の A/B・設定画面・remote daemon の
デスクトップ通知）には今すぐ返り、戻り値の意味（`Ok` = 頼んだ / 通知は `true` = 出せた）は変わらない。

- **なぜ要るか**: std の `Child` は drop で wait しない。tako には子をまとめて刈る仕組み
  （`waitpid(-1)`・SIGCHLD の無視）が無く、alacritty_terminal が SIGCHLD で刈るのも自分のシェルの子だけ。
  修正前は `.spawn().map(|_| ())` / `.spawn().is_ok()` で捨てていたので、unix では終わった子がゾンビ
  （`<defunct>`）として GUI / remote daemon の終了まで残り、1 回ごとに利用者ごとのプロセス数の上限
  （`kern.maxprocperuid`）の枠を 1 つ占めた。Windows は drop でハンドルを閉じれば枠は残らないが、
  起こし方は OS で分けない（刈り取り係は wait してからハンドルを閉じる）
- **刈り取りのスレッドは短命**: `open` はハンドラへ渡した時点で終わる。`xdg-open` はブラウザが終わるまで
  居座ることがあるが、待つのは刈り取り係のスレッドだけ
- **検証で本物を起こさない口**: `TAKO_3048_INJECT_LAUNCHER=<実行ファイル>` で、`spawn_reaped` は本物の代わりに
  その実行ファイルを同じ引数で起こす（利用者の画面にブラウザ・アプリ・通知を出さない）。A/B は
  `TAKO_3048_LEGACY=1`（刈り取らずに捨てる修正前の形）。どちらも検証プロセスの門
  （`tako_core::paths::is_verification_process()`）の内側でだけ読む = 本番の GUI では効かない
- 番犬 `crates/tako-control/tests/issue3048_spawn_reap_watchdog.rs` が、4 クレートの本番コードで `.spawn()` の
  結果を捨てる形（`.map(|_| ())` / `.is_ok()` / `.is_err()`・`let _ =`・束縛しない `….spawn()?;`・
  `Ok(_)` で受ける `if let` / `match`）を file:line で名指し、`os_integration.rs` の `.spawn()` が
  `spawn_reaped` の本文の中だけにあることを縛る（例外は `// tako:spawn-drop-ok <理由>`）。子の行方
  （修正前は `ps -o stat=` が Z のまま・後は居なくなる）は `os_integration` の単体テストが偽物で実測する

### remote デーモンのローカルエンドポイント（#1038 / #971）

`tailscale serve` が中継する先（= daemon の待ち受け）は **127.0.0.1 のエフェメラル
ポートが既定**。`TAKO_REMOTE_ENDPOINT=unix` を明示したときだけ Unix domain socket
（0600）になる。境界は `tako-control::platform::local_endpoint`（`EndpointSpec` /
`Endpoint`）で、`cfg` はその内側に閉じる。

**なぜ UDS を既定にできないか（実測）**:

- macOS の GUI 版 Tailscale（`Tailscale.app` のシステム拡張）は**サンドボックスのため
  どの Unix domain socket も dial できない**。`/tmp` の 0777 socket でも 502 になる
  ので、パス・権限の問題ではなく「unix dial が全面不可」が signature（#1038）
- Windows の tailscale は `unix:` の serve target をそもそも持たない
  （`unix socket serve target is not supported on Windows`。#971）
- ループバック TCP はどちらの変種でも通ることを実測で確認した
  （サンドボックス版でも 200 + `X-Forwarded-For` の付与あり）

**起動時の自己疎通チェック**: serve を張った直後に ts.net URL へ 1 回だけ GET し、
**502 だけを「backend へ届いていない」と断定**して理由 + 次の一手を出して起動を止める
（401 / 403 / 404 は「届いている」証拠なので正常扱い、ネットワーク不達は断定しない）。
「running を名乗るのに見れない」を起動時に潰すのが目的。チェック中のリクエストは
本ループと同じ経路で処理する（daemon は既に応答可能な状態）。
A/B は `TAKO_1038_LEGACY=1`（UDS 固定 + 自己疎通チェック無し = #1038 前）、
502 の経路は `TAKO_1038_INJECT_UNREACHABLE=1` で決定的に踏める。

**`/ws` の upgrade 後のソケットと送信の期限（#3047）**: tiny_http の `Request::upgrade` はソケットを
中身の見えない箱（`Box<dyn ReadWrite>`）で返すので、そのままでは書き込みの期限も受信の待ちも当てられない。
同じ境界に 2 つの口を足した（OS の差はこの境界の内側に閉じる）:

| 口 | unix | Windows |
|---|---|---|
| `adopt_upgraded_socket(local, peer)` | 開いている fd（`/dev/fd`）を `getsockname` / `getpeername` で 4 つ組と突き合わせ、`F_DUPFD_CLOEXEC` で複製を返す（期限・受信の待ちはソケットに付くので箱の側にも効く）。複製した後に 4 つ組を確かめ直す（突き合わせから複製までに別のスレッドが fd 番号を閉じて開き直しうる。#3056）。返すのは包み `AdoptedSocket`（`TcpStream` として使い、手放すと走査が終わるのを待ってから閉じる。#3162） | **None**。ハンドルを列挙する口が無く、総当たりで Winsock を呼ぶとソケットでない同期ハンドル（読み待ちのパイプ）で I/O の錠を待って固まりうる |
| `bind` の待ち受けの送信の期限 | **当てない**。macOS は受け入れた接続が受け継がない（実測・単体テスト `issue3047_macosは待ち受けの送信の期限を受け継がない`） | 待ち受けに `SO_SNDTIMEO` を当て、受け入れた接続が受け継ぐ（単体テスト `issue3047_windowsは…受け継ぐ`） |

引き当てられない接続（Windows・UDS）は、送り出しが書き手を別スレッドへ出して書けたバイト数の進みを
見張る（`remote_ws_feed::forward_detached`）。購読キューの上限・つなぎ直しの扱いを含む全体は FR-6.29。

**`/ws` 以外の HTTP 応答の送信の期限（#3056）**: unix は待ち受けの期限が受け入れた接続へ届かないので、
`/ws` 以外の要求は**要求の頭で**同じ口 `adopt_upgraded_socket` を引き、受け入れた接続へ送信の期限
（`remote_http_send::HTTP_SEND_STALL` = `WS_WRITE_STALL` の 30 秒）を当ててからハンドラへ渡す
（`remote_http_send::serve`。`remote.rs` の `dispatch_one` の `/ws` 以外の枝）。tiny_http は書き込みが失敗しても
接続を閉じないので、応答の送り口 `remote_http_send::respond`（daemon の応答の書き手はすべてここを通る）が
期限切れを拾い、`serve` が引き当てたソケットを `shutdown` で畳む。期限を当てた接続は送り口が tiny_http の
書き手を `StallGuard` で包み（`raw_print` で書く）、最初の期限切れで以後の書き込みを断る（tiny_http の chunked の
書き手は失敗の後の drop で塊を書き直すので、止めが無いと期限をもう 2 回待ち、壊れた本文が届きうる）。Windows は待ち受けから受け継いだ期限で
もとから戻る（引き当てない = 畳む口は無い）。UDS は 4 つ組が無く引き当てられない（既知の制約）。全体は FR-6.31。

**待ち受けの持ち手と張り直し（#3060）**: tiny_http の受け入れのスレッドは accept(2) の誤りを 1 回受けると
止まり、待ち受けを閉じる（panic で居なくなったときも巻き戻しで閉じる）。受け入れた接続を tiny_http へ渡す口は無い
（`ClientConnection` は非公開）ので、daemon は待ち受けのソケットの**複製（持ち手）**を持ち、受け入れのスレッドが
居なくなったら持ち手から同じソケットの新しい Server を立てる（監督は `remote_accept::AcceptSupervisor`）。
同じ境界に足した口:

| 口 | unix | Windows |
|---|---|---|
| `adopt_listener(server, endpoint)` | 開いている fd から、自分側の名前が待ち受けの名前（ポート・パス）で**相手を持たない**（`getpeername` が ENOTCONN）ソケットを引き当てて `F_DUPFD_CLOEXEC` で複製する。macOS は `getsockopt(SO_ACCEPTCONN)` を読めない（ENOPROTOOPT = 実測）ので相手の有無で見分ける | **None**（ハンドルを列挙する口が無い = `adopt_upgraded_socket` と同じ理由） |
| `ListenerKeeper::spawn_server` / `prepare_server` → `PreparedServer::start` | 持ち手をもう 1 本複製して `tiny_http::Server::from_listener` へ渡す（ポートもパスも変わらない = port ファイル・tailscale serve の向き先はそのまま）。監督は 2 段（複製 → 受け入れのスレッドを立てる）に分けて使い、間で張り直しの 1 行を書く（立てた直後の accept が、待ち行列の接続のために予備を手放して空いた fd を先に取るので。#3067） | — |
| `listener_alive(watch)` | 受け入れのスレッドがまだ居るか。**待ち受けの fd に触れず**、スレッドの側が抜けるときに立てる印（写しの tiny_http に足した `Server::accept_thread` → `AcceptThread::has_ended`）を読む（#3147）。修正前の形（fd へ `getsockname` / `getpeername` を当て、閉じれば EBADF）は `listener_fd_alive` に残し、A/B の旧アームだけが呼ぶ | **None**（見られない） |
| `rebind_same(endpoint, send_stall)` | 持ち手が無いときの張り直し（ループバックだけ・同じポート。UDS は `Unsupported` = 張り直さずに降りる）。送信の期限は最初の bind と同じ値を呼び手が渡す（監督の `with_rebind_send_stall`。remote daemon は #3047 の期限・MCP の HTTP は当てない） | 同じ（Windows はこれが張り直しの経路） |
| `release_retired(server, endpoint)` | 張り直す前の Server を手放す。ループバックは呼び手のスレッドで drop、**UDS は drop しない**（tiny_http の Server は drop でソケットのパスを消す）。監督が呼ぶのは #3098 の A/B の旧アームだけ | 同じ |
| `release_retired_detached(servers, endpoint)` | 同じことを呼び手のスレッドで待たずに行う（監督の手放しの 3 か所 = #3079 の立て直し・#3098 の TTL の手放しと監督の drop）。tiny_http の Server は drop で自分の待ち受けへ connect するので、共有のソケットの待ち行列が埋まっていて受け入れのスレッドが居ないと connect の期限まで返らない（macOS のループバックの実測で 1 本あたり約 8 秒 × 手放す本数。上限 32 本で約 4 分。隔離 GUI で張り直しが 23 秒 = 3 本ぶん止まった・TTL の手放しは状態の錠を持ったまま止まる）。ループバックは背景のスレッドで drop（立てられなければその場で）・0 個ならスレッドを立てない | 同じ |
| `os_error_name(e)` | errno の短い名前（`EMFILE` 等） | Winsock の名前（`WSAEMFILE` 等） |

XNU の accept は EMFILE のとき、待ち行列から取り出した接続を戻さずに捨てる（相手は切られる）ので、救えるのは
張り直した後に来る接続。Windows は誤りを積まずに居なくなる形（panic）を見張れない（既知の制約・#3073）。全体は FR-6.32。

**待ち受けの fd へ、閉じる瞬間と重なりうる syscall を当てない（#3147）**: XNU の close は、閉じる fd の上で別の
スレッドが syscall の途中だと（`fileproc_drain` → `soo_drain`）、ソケット本体を排出中（`SS_DRAINING`）にして二度と
戻さない。以後そのソケットで眠った accept は、最初の相手を待ち行列に残したまま ECONNABORTED を返して抜ける
（C の実験は #3140）。ソケット本体は持ち手・張り直した Server と共有しているので、受け入れのスレッドが抜けて fd を
閉じる瞬間に重なると、持ち手からの張り直しが効かなくなる（remote daemon は `too_many_rearms` で降りて GUI が新しい
ソケットで起こし直すが、MCP の HTTP は同じ持ち手から立て直すので GUI を再起動するまで直らない）。当てていたのは
見張り（250 ms ごと）と、開いている fd の走査（要求ごとの `adopt_upgraded_socket`・受信の見張りの
`accepted_conns` / `shutdown_accepted`・起動時の `adopt_listener`）。見張りは上の印へ替え、走査は境界の中の型
`FdScan` のメソッドにだけ syscall を置いて、札（`tiny_http::hold_listeners_open`）を持つ間だけ当てる。受け入れの
スレッドは、印を立ててから、札が空くのを待って閉じる（写しの `AcceptListener` の drop。誤り・panic・Server の drop の
どれでも通る）。走査は fd ごとに syscall 2 回の短い処理なので、閉じるのが遅れても次の張り直しは持ち手から進む。
待ち受けの番号を飛ばす形にしないのは、飛ばすかを決めてから当てるまでに閉じられうるのと、閉じた直後に同じ番号が
受け入れた接続へ使い回されると引き当て損ねるため。ECONNABORTED が続いたら持ち手を捨てて bind し直す回復も
入れていない（重なりが起きないので要らず、閉じてから bind するまでに同じポートを他へ取られると
`TAKO_MCP_URL` と port ファイルの向き先が変わる。待ち行列の接続も切れる）。別のプロセスが `lsof` 等で fd を覗く瞬間は、
このプロセスの中の札では防げない。A/B `TAKO_3147_LEGACY=1`（`AcceptConfig::watch_fd` と `FdScan::begin`）は検証プロセスの
門の内側でだけ読む。番犬は `tests/issue3147_listener_fd_watchdog.rs`。

**引き当てた複製も同じ札の内側で閉じる（#3162）**: 受け入れた接続の側にも同じ穴があった。引き当て
（`adopt_upgraded_socket`）が作った複製の番号は開いている fd の一覧に載るので、要求の終わりに閉じる瞬間に、ほかの
ワーカーの引き当てか受信の見張りの列挙が当たると、tiny_http が持つ元の fd と共有しているソケット本体が排出中になる。
以後その接続の**待つ**読み書きは EBADF で返る（届いている分の読みと、待たない書きは通る）ので、keep-alive の次の要求を
待てずに接続が切れた。引き当ての公開の口は包み `AdoptedSocket` を返し、その drop が札を取ってから閉じる
（`imp::close_adopted`）。閉じる所を呼び手ごとに直さないのは、`remote_http_send` の複製が `Rc` で 2 か所から持たれ、
panic の巻き戻しでも閉じるため（書き忘れた 1 か所が穴になる）。複製の番号を走査が飛ばす形は、上の待ち受けと同じ理由で
採らない。引き当てる所と、重なる相手:

| 引き当てる所 | 重なる相手 | 重なったときの害 |
|---|---|---|
| `remote_http_send::arm`（`/ws` 以外の要求ごと。要求の終わりに閉じる） | ほかのワーカーの引き当て・受信の見張りの列挙・`/ws` の開始 | keep-alive の接続が切れる |
| `remote.rs` の `handle_ws_v2`（`/ws` の送り出しの終わりに閉じる） | 同じ | 無い（WebSocket を閉じた後 = 次の要求は来ない） |
| `shutdown_accepted`（取っておきの fd が取れなかったときだけ） | 同じ | 無い（両方向を畳んだ後に閉じる） |
| `mcp/http.rs` の `refuse_transfer_encoding`（断りの後に閉じる） | 別の要求の同じ引き当て（受けのスレッドは 1 本だが、要求は 1 件ずつ別のスレッドで捌く） | 無い（両方向を畳んだ後に閉じる） |

害の無い 3 つも同じ包みを通す（口を 2 つに分けない）。行き詰まりは型で防ぐ: 札を取るのは境界の中の関数だけで、
どれも素の `TcpStream` を扱い、包みは札を放した後に公開の口が作る。A/B `TAKO_3162_LEGACY=1` は検証プロセスの門の内側で
だけ読む。Windows は引き当てないので変わらない。番犬は上と同じファイル。

**tiny_http が持つ接続の fd も、走査が終わってから閉じる（#3171）**: 引き当てた複製を直した後も、tiny_http 自身が
閉じる fd に同じ穴が残っていた。tiny_http は受け入れた接続 1 本に fd を 2 本持つ（accept の fd = 書き側 W・その
`try_clone` = 読み側 R。`RefinedTcpStream::new`）。片方を閉じる瞬間に走査が当たると、残った方の**待つ**読み書きが
EBADF で返る。下の表は 1 つの接続のソケットを指す fd が 2 本以上になる所の全部で、判定は macOS 26 で閉じる fd を
`select` で掴み、閉じる瞬間へ重ねた実測（害が無い行のうち「注入なし」と書いたものはコードの順番からの判定）:

| 増える所 / 先に閉じる fd | 閉じるとき、もう片方は | 重なったときの害 |
|---|---|---|
| tiny_http の W と R / **R**（次の要求が来ないと分かったとき = `Connection: close`・HTTP/1.0・相手の片側閉じ・応答が受信の期限 30 秒を超えた使い回しの接続） | ワーカーが W へ応答を書いている | **あり**。4 MB の応答が 0.5〜1.3 MB で切れた（Content-Length / chunked とも。書き手には EBADF） |
| 同じ / **W**（本文を読まずに断ったとき。MCP の HTTP の 401 / 403 / 405。daemon の送り口は `into_writer` で読み捨てを先に済ませるので、この順にならない） | 接続のスレッドが R で残りの本文を読み捨てている | **あり**。断りは届くが、本文を送っている途中の相手に RST が返る |
| 同じ / 要求が終わった後の最後の片付け（同じスレッドで W → R） | 誰も使っていない | 無い（送信のバッファに残った応答も最後まで届く） |
| `/ws` への切り替え（`upgrade` の箱が W と R を持ち続ける。引き当てた複製が 1 本加わる） | 送り出しの間はどちらも閉じない。手放すときは誰も待っていない | 無い（複製は #3162） |
| 送信の期限の見切り・`Transfer-Encoding` 付きの断り（引き当てた複製で両方向を `shutdown`） | W の書きは EPIPE、R の読みは EOF で戻る = 待たない | 無い（注入なし） |
| 受信の見張りの `CloseSlot`（`dup2` で 1 本増やし `/dev/null` へ戻す） | R が要求の頭を待っている | 無い（注入なし。増やすのも戻すのも札の内側 = 重ならない） |
| 受け入れの張り直し・Server の drop | 接続の fd は閉じない。列に残った要求の片付けは上の W / R と同じ drop を通る | 無い（注入なし。待ち受けの fd は #3147） |
| `try_clone` の失敗（fd の枯渇で panic） | R がまだ無い（1 本だけ） | 無い（注入なし） |
| daemon から GUI への IPC（`connect_stream` の複製） | 1 本のスレッドが両方を持ち、応答を読み終えてから続けて閉じる | 無い |

直したのは写しの `RefinedTcpStream` の drop 1 か所: `shutdown` の後、もう 1 枚の札（`tiny_http::hold_connections_open`）が
空くのを待ってから fd を閉じる。R も W も必ずここで閉じるので、表の行ごとに直さなくてよい。走査（`FdScan::begin`）は
2 枚とも持つ間だけ当てる。待ち合って止まらない理由は 3 つ: 2 枚取るのは `FdScan::begin`（走査と、引き当てた複製を
閉じる所）だけで、順はいつも「待ち受け → 接続」。tiny_http の閉じる側が取るのは 1 枚だけで、待ちうる処理（溜めた応答の書き出し・`shutdown`）は札の前に済ませ、札の内側は close だけ。
札を持つ境界の中の関数は tiny_http の要求を手放さない。札を 1 枚にまとめないのは、待ち受けを閉じる側と接続を閉じる側が
互いを待つ理由が無く、A/B も別々に切り替えられるため。採らなかった形: W と R を 1 本の fd で共有する（fd の本数が変わり、
枯渇のときの振る舞い = #3060 / #3067 の前提が崩れる）・走査をやめて写しから接続を渡す（写しの差分が大きくなる）。
別のプロセスが fd を覗く瞬間は、待ち受けと同じく防げない。A/B `TAKO_3171_LEGACY=1`（走査が接続の札を取らない）は
検証プロセスの門の内側でだけ読む。番犬は上と同じファイル、テストは `remote::conn_close_tests` と
`mcp::http::conn_close_tests`（注入は `test_conn_close`）。

監督は待ち受けの種類を問わない 1 実装で、GUI 内蔵の MCP の HTTP（`TAKO_MCP_URL`・`mcp/http.rs` の
`serve_mcp_requests`）も同じ監督から受ける（#3067・FR-2.3.6）。呼び手ごとに違うのは記録の書き先（remote daemon =
audit.log / MCP の HTTP = persist.log）・A/B（`AcceptConfig::current_for` = `TAKO_3060_LEGACY` / `TAKO_3067_LEGACY`）・
同じ場所へ張り直すときの送信の期限・諦めた後。remote daemon は降り、GUI が新しいプロセス（空いた fd 表）で
起こし直す。MCP の HTTP は GUI の中にあって起こし直す者が居ないので、受けのループが抜けずに待ち受けの持ち手を
持ったまま（= ポートを閉じずに）待ち、fd 表に空きが戻ったら同じソケットで立て直す（`AcceptSupervisor::revive`。
諦めの印と誤りの連続を消し、張り直す前の Server を手放して `too_many_rearms` を数え直し、持ち手からの張り直しを
予定する。呼ぶのは MCP の HTTP だけ。#3079）。fd 表を埋めるテストの注入は `test_fd_fill`（unix のテスト専用）を
両方が使う。

張り直す前の Server の手放しは監督の 3 か所（`revive`・TTL の `prune_locked`・監督の drop）とも背景で行う
（`AcceptSupervisor::release_servers` → `release_retired_detached`。#3079 / #3098）。`prune_locked` の呼び手
（`rearm` / `watch`）は状態の錠を持ったままなので、呼び手のスレッドで drop すると待ち行列が埋まっている間は錠を
持ったまま止まり、ワーカー全員が錠で待って待ち行列を捌く張り直しも立たない。渡す前に古い並びを手放す（渡した
複製が最後の持ち主になる順）。監督のフィールドは持ち手（`keeper`）を `state` より前に宣言してあり、監督の drop では
持ち手が先に閉じてソケットごと閉じるので、その後の今の Server の self-connect は待たずに断られる。
remote daemon（unix のループバック）は #3068 の受信の見張りのスレッドが監督の参照を持ち続けるので、諦めて
`run_daemon` が返っても監督は drop されずにプロセスが終わる（監督の drop を通るのは #3068 の旧アーム・
UDS・Windows・MCP の HTTP の立て直さない出口）。実測（2026-12-08・`scripts/test-remote-accept-error-3060.sh` の D・
諦めるまで 12 秒）: 既定の daemon は修正前の手放しでも `daemon_serve_exit` の後 0.0 秒で消える。監督の drop を通る形
（`TAKO_3068_LEGACY=1`）では修正前は張り直した 11 本ぶん 86.0 秒（1 本あたり約 8 秒）LISTEN のまま残り、修正後は
0.0 秒。A/B `TAKO_3098_LEGACY=1`（`AcceptConfig::release_inline`）は検証プロセスの門の内側でだけ読む。

**受け入れた接続の受信の期限（#3068）**: tiny_http は要求のヘッダを期限なしで読み、受け入れた接続を外から見せない。
macOS は待ち受けの受信の期限も受け入れた接続が受け継がないので、unix は「要求の頭が期限のうちに届かない接続」を
外から列挙して畳む（見張りは `remote_http_recv::ConnWatch` + `spawn_watch`。HTTP ワーカーは要求の頭で `begin`、
`/ws` は upgrade の前に `hold_ws` で印を付ける = 捌いている間と購読の間は見張りの外）。要求の頭の後は
`remote_http_send::serve` の引き当て（上の #3056）に受信の期限を載せる。同じ境界に足した口:

| 口 | unix | Windows |
|---|---|---|
| `bind` / `bind_with_stalls` の待ち受けの受信の期限 | **当てない**（macOS は受け継がない = 単体テスト `issue3068_macosは待ち受けの受信の期限を受け継がない`） | 待ち受けに `SO_RCVTIMEO` を当て、受け入れた接続が受け継ぐ（`issue3068_windowsは…受け継ぐ`）。tiny_http はヘッダの読みの期限切れに 408 を返して閉じる。`rebind_same` は最初の bind がそのポートへ当てた値を引き継ぐ（張り直しの呼び手 `remote_accept` は送信の期限だけを持つので境界の中で覚える） |
| `accepted_conns(local)` / `can_list_accepted()` | 開いている fd から、自分側の名前が待ち受けの名前で相手を持つソケットを列挙する（tiny_http は 1 接続に 2 本 = 同じ 4 つ組が 2 つ並ぶ）。`/dev/fd` を開けない（fd 表が満杯）ときは soft の上限（65536 まで）を総当たりする（修正前の `open_fds` の総当たりは 0..1024 だけ） | 空・false（ハンドルを列挙する口が無い） |
| `CloseSlot` / `shutdown_accepted(conn, local, slot)` | 取っておきの fd（`/dev/null` を 2 本）へ `dup2` で接続を掴み（空いた fd を要らない = fd 表が満杯でも掴める。`dup2` は FD_CLOEXEC を落とすので戻す）、4 つ組を確かめてから `shutdown(SHUT_RDWR)`、取っておきの fd を `/dev/null` へ戻す（列挙の後に番号が使い回されても別の接続は畳まない） | `Unsupported`（列挙しない） |

畳む規則・添付の受け口の (a)〜(d)・A/B と注入の全体は FR-6.35。

**tiny_http は写しを使う（#3101）**: tiny_http 0.12.0（crates.io の最新・上流は 2023-05 から止まっている）は、
本文を読み切っていない要求を捨てるとき、残りの本文を読み捨てる前に「残りの長さ」ぶんを 1 回で確保する
（`EqualReader::drop` の `vec![0; remaining_to_read]`）。長さは相手が宣言した Content-Length なので、仮想アドレス空間を
超える値の要求 1 本でプロセスごと abort した（remote daemon は認証の前の断りでも、GUI 内蔵の MCP HTTP はトークン無しの
401 でも）。tako 側だけでは避けられない（残りを 0 にするには本文を読み切るしかなく、EOF で止めても `FusedReader` が
内側を drop して同じ確保を踏む。要求を `mem::forget` すると接続のスレッドと fd が漏れる）ので、crates.io の配布物
そのものへ `EqualReader::drop` の差分（上流 PR tiny-http/tiny-http#294 と同じ = 固定の 8 KiB で読み捨てる）だけを当てた
写し `vendor/tiny_http/` をワークスペースの `[patch.crates-io]` で使う（member にはしない = `exclude`）。写しのコードは
tako の規約へ書き換えない。差分・理由・外す条件・配布物の各ファイルの sha256 は `vendor/tiny_http/PATCHES.md`、
番犬は `tests/issue3101_tiny_http_drain_watchdog.rs`（写しの sha256・差分の形・配線・素の tiny_http と MCP HTTP の
振る舞い）と `remote::huge_body_tests`（daemon の本物の `handle_request_v2`）。daemon の送り口は `into_writer` で
要求を捨ててから書くので、本文を送らない相手への断りは捨て読みが終わってから返る（相手が送信側を閉じる = すぐ /
送らずに待つ = 受信の期限）。振る舞いの全体は FR-6.36。

**同じ写しへ #3125 で `TaskPool::spawn` の差分（上流 PR tiny-http/tiny-http#291 と同じ）も当てた**: 接続ごとの
スレッドの溜まりは、待っているスレッドが 1 本でも居れば仕事を列へ積んでスレッドを 1 本起こすだけだったが、
待っている数は起こされたスレッドが列の錠を取り直すまで減らない。待ち行列に溜まった接続を一度に受け入れる場面
（張り直し・立て直しの直後 = #3060 / #3067 / #3079）では同じ待ち手を 2 回あてにし、取り手の居ない仕事が列に残る。
先に取られた仕事が繋いだままの相手（keep-alive・何も送らない）だと、後ろの要求は別の接続が終わるまで誰も読まない
（GUI 内蔵の MCP HTTP で、諦めている間に来た要求に立て直した後も答えなかった = CI の macOS の間欠）。列に積むのは
待っている数が列に残っている仕事の数より多いときだけにした（残りはスレッドを足す）。tako 側の受け入れの監督
（`remote_accept`）では直せない（待ち行列の接続を一度に受け入れるのは tiny_http の受け入れのスレッドで、受け入れた
接続を外から渡す口も無い）。番犬は `tests/issue3125_tiny_http_task_pool_watchdog.rs`（差分の形・素の tiny_http の振る舞い）。

**同じ写しへ #3147 で受け入れのスレッドの印と、閉じるのを待たせる札も足した**（上の「待ち受けの fd へ、閉じる瞬間と
重なりうる syscall を当てない」。上流の PR は無い tako だけの差分なので、写しを外す条件に入れてある）。#3171 の接続の fd を
閉じるのを待たせる札も同じ（`src/util/refined_tcp_stream.rs`）。

**`Transfer-Encoding` 付きの要求は入口で断る（#3110）**: tiny_http 0.12.0 は `Transfer-Encoding` 付きの要求の本文を
値を見ずに chunked で読み、途中までしか読まずに応答すると**読み残しを読み捨てずに同じ接続の次の要求として読む**
（`util/sequential.rs` の `Drop`。Content-Length の本文は `EqualReader` の drop が読み捨てる。上流 tiny-http#147 と同じ性質）。
tako のハンドラは本文を上限つきで途中まで読むことがあるので、前段から見れば本文の続きのバイト列が tiny_http には
次の要求になった（要求の区切りが前段と後段で分かれる）。写しの内部
（`SequentialReader` / `ClientConnection`）に読み捨てを足すのは上流にもフォークにも手本が無いので、tako の入口で断る:
remote daemon は `handle_request_v2` の先頭（Origin の検証より前。`dispatch_one` は TE 付きを `/ws` の腕へ回さない）、
GUI 内蔵の MCP HTTP は `handle_http` の先頭（Origin・トークンの検証より前）で、TE ヘッダが 1 本でもある要求を
**411 + `Connection: close`** で断る（判定は tiny_http が chunked で読むと決めるのと同じ式 = `has_transfer_encoding`。
本文は 1 バイトも読まない）。断った接続は 1 実装 `http_transfer_encoding::respond_closing` が畳む: tiny_http が
`Response` に足した `Connection` を捨てるので頭を自分で組んで書き、**書き終えてから受信側を畳み**、**書き手を手放す前に
送信側を畳む**（手放すと tiny_http が読み残しを読めずに書く 400 が後ろへ続く）。受信側を書く前に畳まないのは、macOS が
受信側を畳んだ後に届いたデータへ RST を返し、その後の書き込みが相手に届かないから（先に書いた分は RST の後も相手が
読める = 実測。畳んでから書く形は、本文を送り続けている相手には断りが何も届かなかった）。2 回目は `Shutdown::Write`
（macOS の XNU は受信側を畳み済みのソケットへの `SHUT_RDWR` を ENOTCONN で返し、**送信側を畳まない** = 実測）。
tiny_http は本文の読み手を手放した時点で次の要求の頭を読み始めるので、受信側を畳むまでに読めた分に chunk の形を
していない要求がまるごとあれば読まれる（送り手が本文の外に書いた自分の次の要求。前段越しには起きない = FR-6.38 の
既知の制約）。畳むソケットは daemon が `remote_http_send` の引き当て（`ARMED`。上の #3056）、MCP HTTP が断るときだけ
`adopt_upgraded_socket` で引く
（Windows・UDS は引き当てない = `Connection: close` だけ）。番犬は `tests/issue3110_transfer_encoding_watchdog.rs`、
振る舞いの全体は FR-6.38 / FR-2.3.8。

### remote の秘密のファイルの置き場（境界 B32。#1632 / #2581）

管理トークン・QR（トークン入り URL）・pid / url / port・devices.json などは `<data_dir>/remote/`
（`state_dir`）に置き、**本人だけが読める形**にする。書き手は `remote.rs` の 3 つ
（`ensure_state_dir` / `write_secret_file` / `restrict_permissions`）で、OS の差は境界
`tako_core::platform::private_file` の中に閉じる（`remote.rs` に `cfg` を書かない）。

#2581 で、remote の外の秘密の書き手も同じ境界を通る:

| 書き手 | 書くもの | 境界の口 |
|---|---|---|
| `discovery::write_to` | IPC の接続情報 `control.json` と `instances/control-<pid>.json`（トークン入り）。置き場は data dir そのもの | `restrict_dir` → `create` → `restrict` |
| `load_or_create_token_at`（tako-control の lib） | IPC / MCP の常設トークン `<data_dir>/token` | `create` → `restrict` |
| `usage::load_or_create_salt` | usage の鍵の塩 `<data_dir>/machine_id` | `create_new` |
| `ShortcutsFile::save_to` | `remote/remote_shortcuts.json`（管理トークンと同じ置き場） | `restrict_dir` → `restrict` |
| `remote::save_received_file` | スマホから受け取ったファイルの**修正前の書き方**（#287 P2-1。#3055 から A/B `TAKO_3055_LEGACY=1` の腕 `store_upload_legacy` だけが使う。置き場 `.tako-remote-uploads/` はペインの作業ディレクトリなので絞らない） | `create` → `restrict` |
| `tmux_backend::ensure_pane_died_dir` | ペインの最後の出力の置き場（#2085） | `restrict_dir` |
| `uploads::stage_all`（`tako_send_input` の `attachments`。#2743）/ `uploads::stage_bytes`（スマホの添付 `POST /api/upload` = `remote::store_upload`。#3055） | 添付の写し（書き手は 1 実装 `uploads::write_new` = 同じ名前を上書きせず `名前-2.拡張子` へずらす。置き場 `.tako-remote-uploads/` は同じく絞らず、`.gitignore` を無ければ置く） | `create_new` |

| | unix | Windows |
|---|---|---|
| 置き場 | 0700 | 継承を切った DACL（本人 + SYSTEM。OI / CI で中へ受け継がせる） |
| ファイル | 0600 で作る / 0600 に絞る | 中身を書く前に、継承を切った DACL（本人 + SYSTEM） |

- Windows は SDDL `D:P(A;;FA;;;<本人の SID>)(A;;FA;;;SY)` を `SetNamedSecurityInfoW`
  （`PROTECTED_DACL_SECURITY_INFORMATION`）で当てる。DACL ごと置き換えるので、前の版が書いた
  緩い ACE は残らない。置き場に付けると、境界を通らずに中へ作られるもの（監査ログ・shortcuts.json）も
  同じ 2 者だけを受け継ぐ。SYSTEM を残すのは OS の保守（バックアップ・索引）を止めないため
- **#1632 まで Windows は no-op**で、置き場も中身も `%APPDATA%\tako` の継承まかせだった
  （data dir は Roaming = 移動プロファイル・フォルダのリダイレクトでサーバーの共有に置かれうる）
- Windows で当てられないとき（ACL を持たない FAT / exFAT・一部の共有・DACL を書き換える権利が無い）は、
  在るものには `Ok` を返して修正前の継承のまま続ける（無いものは unix の chmod と同じく Err）。
  トークンが Err だと GUI は IPC / MCP ごと立たず、control.json が書けないと CLI が GUI を見つけられない
  ので、ACL が無いだけの置き場でそれを起こさない（#2581）。unix の腕の失敗はこれまでどおり返る。
  効いているかは `private_file::inspect` で読み戻せる
- **長いパス（#2824）**: tako の実行ファイルは longPathAware の manifest を持たないので、OS の
  `LongPathsEnabled` が立っていても、前置きの無い MAX_PATH 超のパスは `SetNamedSecurityInfoW` /
  `GetNamedSecurityInfoW` が断る（Windows CI の実測: ERROR_INVALID_NAME = 123）。std の fs は自分で `\\?\` を
  付けるので作れはするのに、上の「当てられないとき」へ黙って落ちて継承のままだった（深い作業ディレクトリへの
  添付で再現）。Win32 へ渡すパスは 248 単位以上なら `std::path::absolute` で正規化してから verbatim の前置き
  （`\\?\` / UNC は `\\?\UNC\`）を付ける（`private_file::long_path_form`。A/B `TAKO_2824_LEGACY=1`）
- control.json の置き場は data dir そのもの（unix は起動のたびに 0700）。Windows の継承を切った
  OI / CI の DACL は、`SetNamedSecurityInfoW` が data dir の中身全体へ受け継ぎを配り直す = unix の
  0700 と同じく data dir の中は本人だけになる。配り直しを毎回しないよう、既に同じ DACL なら当て直さない
- A/B は `TAKO_1632_LEGACY=1`（Windows は DACL に触らない）。CI の Windows ジョブが実ファイルの
  ACL を Win32 と icacls で読み戻す（`remote::tests::issue1632_*` / `issue2581_*`）。no-op へ戻す形・
  書き手が境界を通らない形・境界の外で本人だけの mode（`0o600` / `0o700`）を当てる新しい書き手は番犬
  `crates/tako-control/tests/issue1632_private_file_watchdog.rs` が `file:line` で落とす
- 境界を通さないもの（秘密を含まない unix だけの実体。番犬の `OWNER_ONLY_MODE_ALLOWED`）: IPC の受け口の
  ソケット（`ipc.rs`。Windows は名前付きパイプ = カーネルオブジェクトで、トークン認証が二段目）・
  ソケットの参照ファイル（`ipc_socket::write_pointer`）・remote API のソケット・jobserver の fifo

### Tailscale 系統の同居（#1038）

macOS では GUI 版（システム拡張）と standalone `tailscaled` が**同時に動きうる**。
両者は**別デーモン・別ノード**で、tailnet には別ノードとして二重登録される
（実測: ノード名に `-1` サフィックスが付く）。どちらへ話しかけるかは
`tailscale --socket <path>` で選べる（`--socket` 無し = CLI の既定探索）。

tako は**決め打ちしない**: 検出できた系統が 1 つならそれ、2 つあれば
`tako remote setup` で選ばせる。非対話（`--yes` / MCP）では
①使える系統が 1 つならそれ ②複数なら**既定探索が応答している系統**
（= OS が実体として扱っている方）を選び、**根拠と変更手段を応答に載せる**。
選択は `<state_dir>/tailscale-variant` に 1 語（`auto` / `standalone`。`gui` は `auto` の別名）で保存する
（構造体を持たないので #916 のスキーマ移行の対象にならない）。
