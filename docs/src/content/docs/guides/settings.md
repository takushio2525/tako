---
title: 設定とカスタマイズ
description: テーマ・表示言語・入力予測・スリープ防止など、tako の挙動を自分好みに調整する
---

tako の設定は、**設定画面・CLI・MCP の 3 経路すべてから同じことができます**。マウスで変えても、コマンドで変えても、AI に頼んでも結果は同じです。

## 設定画面を開く

<kbd>Cmd</kbd>+<kbd>,</kbd>、<kbd>Cmd</kbd>+<kbd>K</kbd> のコマンドパレット、または次のコマンドで開きます。独立したウィンドウで、一般 / 外観 / Code Runner / プロファイル / セットアップ / スリープ防止 / リモート / 高度 の 8 タブに分かれています。

```bash
tako settings
tako settings --tab appearance
```

`--tab` が受け付けるのは英語スラッグの `general` / `appearance` / `runner` / `profiles` / `setup` / `sleep` / `remote` / `advanced` の 8 つです。日本語のタブ名は受け付けず、一般タブが開きます。

<figure class="tako-shot">
<img src="/img/settings-general.webp" alt="tako の設定画面。一般タブに表示言語・AI 自動リネーム・ポート検知などのトグルが並んでいる" />
<figcaption>設定画面（<kbd>Cmd</kbd>+<kbd>,</kbd>）。左のタブで分類を切り替える</figcaption>
</figure>

## 見た目

### テーマ

ダーク / ライトを切り替えます。タブバー右のボタンからも変えられます。設定は保存され、次回起動時も維持されます。

```bash
tako theme          # 現在のテーマ
tako theme dark
tako theme light
tako theme toggle
```

配色そのものも変更できます。色キーの一覧は `tako theme colors` で確認でき、気に入った配色はプリセットとして保存できます。

```bash
tako theme colors
tako theme preset save mytheme
```

### 表示言語

UI の表示言語を日本語 / 英語で切り替えます。既定は OS のロケールに追従します。

```bash
tako lang           # 現在の言語
tako lang ja
tako lang en
tako lang system    # OS のロケールに追従
```

### サイドバーとパネル

```bash
tako panel --filetree on      # 左のファイルツリー（Cmd+B と同じ）
tako panel --show --view git  # 右パネルを git ビューで開く
tako panel --width 360
tako panel --show-hidden on   # ツリーに .git などのドット項目も並べる（既定 off）
```

<figure class="tako-shot">
<img src="/img/settings-profiles.webp" alt="設定画面のプロファイルタブ。master / solo の切り替えとエージェント・モデル・思考の深さの設定が並んでいる" />
<figcaption>プロファイルタブでは `tako master` / `tako solo` の起動設定をフォームで編集できる</figcaption>
</figure>

## 入力まわり

### 入力予測（ゴーストテキスト）

コマンドを打ち始めると、履歴から続きが薄い文字で予測表示されます。**既定は ON**、確定は <kbd>→</kbd> または <kbd>Tab</kbd> です。最初の 10 回だけ確定キーの案内が出て、慣れた頃に自動で消えます。

```bash
tako autosuggest             # 現在状態
tako autosuggest off         # 予測そのものを止める
tako autosuggest tab off     # Tab 確定だけ無効化（→ は残る）
tako autosuggest hint off    # 案内を今すぐ止める
```

:::note[tako の外は何も変わりません]
この機能が効くのは **tako が開いたシェルの中だけ**です。`~/.zshrc` は書き換えないので、Terminal.app や iTerm2 の挙動は一切変わりません。すでに自分で zsh-autosuggestions を導入している場合、tako は二重に読み込まず何もしません。
:::

### 貼り付けの確認

貼った文字に API キー・パスワード・秘密鍵らしきものがあると、ペインへ送る前に「送る / やめる」を
確かめます（**既定は ON**。アップデート前から使っている人も ON になります）。普通の文章やコード、
git の SHA・URL・ファイルパスでは出ません。Enter と Esc は「やめる」側で、送るときはボタンを押します。

```bash
tako paste-guard        # 現在状態
tako paste-guard off    # 確かめずに貼る
tako paste-guard warn   # 止めずに送って警告だけ出す
pbpaste | tako paste-guard check   # 判定だけ試す
pbpaste | tako paste-guard allow   # その値を許可リストへ（公開鍵・テスト用の鍵など）
```

Claude Code の入力欄で打った文字（tako mod が送信の直前に確かめます）と、スマホからの入力にも同じ確認が
効きます。設定画面の「一般」タブの「貼り付けの確認」も同じスイッチです。

### 閉じる確認

× ボタンや <kbd>Cmd</kbd>+<kbd>W</kbd> でペインを閉じるときの確認ダイアログです。確認が入るのは**エージェントや実行中プロセスがあるペインだけ**なので、普通のシェルは今までどおり即座に閉じます。

```bash
tako confirm-close          # 現在状態
tako confirm-close on
tako confirm-close off
```

## 自動で動くもの

### タブ・ペインの自動リネーム

作業内容に応じて、AI がタブ名を自動で付けます。手動で付けた名前が上書きされることはありません。自動で付いた名前が気に入ったら、ピン印のワンクリックでそのまま固定できます。

```bash
tako autorename on
tako autorename off
```

### ポート検知

ペイン内のプロセスが TCP ポートを listen し始めると、「プレビューを開く？」の提案チップが出ます。**勝手にペインを分割することはありません**（提案のみ）。

```bash
tako portdetect on
tako portdetect off
```

### セッション永続化

tmux バックエンドによる復元です。有効だと、tako を閉じて再起動しても実行中プロセスと画面内容が戻ります。詳しくは [tmux バックエンド](/features/tmux-backend/)へ。

```bash
tako persist        # 現在状態と診断情報
tako persist on
tako persist off
```

### スクロールバック行数

ペインが遡れる行数です。**既定は 10,000 行**（範囲 100〜100,000）。飽和したペインは
`行数 × 桁数 × 24 バイト` を保持するので、下げるとメモリを節約できます。変更は
**開いているペインにもすぐ効きます**（履歴が切り詰められて解放されます）。

```bash
tako scrollback         # 現在値と見積り
tako scrollback 2000
```

セッション永続化が有効なペインは tmux 側が履歴を持つため、この設定で減るのは
persist OFF のペイン・tmux が無い環境です。

### フォーカスの無いペインの再描画

フォーカスの無いペイン（隣に並べた worker のペイン・裏のタブのタイトルの変化）の出力で
画面を描き直す回数の上限です。**既定は 30 fps**（範囲 1〜60）。フォーカス中のペインは
常に 60 fps です。エージェントの出力を流しっぱなしにすると tako の CPU の大半は描き直しなので、
CPU を抑えたいときは下げます。

```bash
tako redraw-limit       # 現在値と、起動からの再描画回数
tako redraw-limit 20
```

### マウスを使うアプリへのクリック

全画面の Claude Code・vim・htop のようにマウスを使うアプリの上では、左クリックとドラッグが
アプリへ届きます（**既定 ON**）。tako で文字を選んでコピーするときは **Option（⌥）か Shift を
押しながらドラッグ**します。マウスを使わないシェルの上では今までどおり tako の選択です。

```bash
tako mouse       # 現在状態と、最後のクリックの行き先
tako mouse off   # 常に tako の選択へ戻す
```

設定画面の「一般」タブの「TUI へクリックを渡す」も同じスイッチです。

### スリープ防止

エージェントに長時間タスクを任せているあいだ、Mac がスリープして作業が止まるのを防ぎます。

```bash
tako sleep-guard status
tako sleep-guard set --mode while-agents-running --power-condition ac-only
```

| `--mode` | 挙動 |
|---|---|
| `off` | 何もしない |
| `on` | 常にスリープを防ぐ |
| `while-agents-running` | エージェントが動いている間だけ防ぐ |

`--power-condition` は `ac-only`（電源接続時のみ）と `always` から選べます。

`while-agents-running` の「動いている」は、ペインの中で実際にプロセスが走っているかで
判断します。セッション永続化（tmux）を使っているかどうかには関係しません。何も走っていない
素のシェルのペインだけなら防止は働きません。

### 蓋を閉じても動かし続ける

蓋を閉じてもエージェントを走らせ続けたいときは、初回だけ登録します（macOS は管理者パスワード、
Windows は不要です）。

```bash
tako sleep-guard install-lid-sleep
```

macOS では、蓋を閉じると処理は続けたまま本体の画面だけを数秒後に消します。外部ディスプレイに
つないで蓋を閉じて使っている間は、画面を消しません。

**既定では AC 電源に接続しているときだけ**効きます。テザリング中に蓋を閉じても回線を保ちたい
ときのように、バッテリー駆動でも続けたい場合は電源条件を切り替えます。

```bash
tako sleep-guard set --lid-power-condition always
tako sleep-guard set --lid-battery-floor 30   # 残量の下限（既定 20%）
```

バッテリーで続けているあいだは、次のどれかに当たると**自動で解除**して通常のスリープへ戻ります
（回復すると再び効きます）。解除と再適用は画面の通知欄に出て、`persist.log` にも 1 行残ります。

| 安全弁 | 解除する条件 |
|---|---|
| エージェント | 稼働中のエージェントが 1 体も無くなった |
| バッテリー残量 | `--lid-battery-floor` の値まで下がった（既定 20%。5〜90% で設定可） |
| 本体の温度 | バッテリー駆動中は `fair` 以上、AC 接続中は `serious` 以上 |

いま効いているか・効いていないなら理由は `status` で読めます。

```bash
tako sleep-guard status
#   蓋閉じ継続の適用: 無効
#   蓋閉じ継続の電源条件: always
#   バッテリー残量: 15%（下限 20%）
#   蓋閉じ継続が効かない理由: バッテリー残量 15% が下限 20% 以下のため解除
```

設定画面（`tako settings --tab sleep`）と MCP の `tako_sleep_guard` からも同じ値を読み書きできます。

## プライバシー

### エラーレポートの自動送信（テレメトリ）

**既定は OFF** です。有効にすると、クラッシュ時のエラー情報だけが送られます。画面の内容・入力テキスト・作業ディレクトリ・ユーザー名などは送られず、パスはマスクされます。詳しくは[エラーテレメトリ](/features/telemetry/)へ。

```bash
tako telemetry status
tako telemetry on
tako telemetry off
```

### フルディスクアクセス（FDA）

macOS では、tako の中で動くエージェントが iCloud Drive などに触れるたびに許可ダイアログが出ることがあります。FDA を付与すると一括で出なくなります。

```bash
tako fda status
tako fda open      # システム設定の該当画面を開く
```

## この環境で何が使えるか

macOS / Windows で対応状況が違う機能があります。今いる環境で何が使えて、何が縮退していて、何が未実装かを一覧できます。

```bash
tako platform
tako platform --status pending    # 未実装のものだけ
tako platform --json
```

## 初回起動バナー

初回起動でタブバーの下に「次にやること」が出ます。起動しただけでは何も走りません。「セットアップを実行」で setup のタブが開き、最後に対話のアシスタントと master / worker の設定や GitHub との連携などを決めます（AI エージェントが無ければ入れる・ログインする段が間に入ります）。対話が済むと「master を起動」が出ます。やることが残っているあいだは起動のたびに出ます。消したあとでも呼び戻せます。

```bash
tako welcome           # 表示状態と次にやること
tako welcome next      # 次にやることを進める（バナーのボタンと同じ）
tako welcome hide      # その回だけ閉じる
tako welcome dismiss   # 以後出さない
tako welcome show      # もう一度出す
```

## AI に頼んで変える

ここまでのすべては、tako 内の AI エージェントに日本語で頼んでも変えられます。

> 「ダークテーマにして、入力予測は切って」

対応する MCP ツール（`tako_theme` / `tako_autosuggest` など）が呼ばれ、設定画面から操作したのと同じ結果になります。設定ファイルを手で編集する必要はありません。

## 関連ページ

- [CLI リファレンス](/guides/cli-reference/#表示設定のトグル) — 各コマンドの全オプション
- [MCP ツール一覧](/guides/mcp-tools/#表示設定) — AI から操作するときのツール名
