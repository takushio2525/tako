# Progress Log

> AI が作業完了時に**末尾へ追記**する時系列ログ。新しいものほど下。
> **1 エントリは 1〜3 行**（何を / どこを / 結果）。詳細は git log・Issue・PR・`.agent/plans/` に委ねる。

このファイルは `AGENTS.md` から `@import` されるので**毎ターン全文が読み込まれる**。
予算（直近 5 作業日 / 20 エントリ / 12 KB）を超えたぶんは `progress-archive.md` へ
1 行で移る。移送は `tako context-budget fix` が行う（冪等・本文は改変しない・
全文は git 履歴に残る）。規約の全文は `AGENTS.md`「起動時ロードの予算」節。

## 追記フォーマット

```markdown

## YYYY-MM-DD（#Issue 一言）
- {何を / どこを / 結果}
- 関連コミット: `{shortsha}` `[種別] 概要`
- 次: {次にやることがあれば 1 行}
```

---

## 2026-12-08（#3106・PR #3117: スマホの操作セッションの区切りと接続の通知の猶予・貼り付けの確認の免除をスリープをまたいで測り、朝の入力で通知と session_start を出す）
- A/B `TAKO_3106_LEGACY=1`・番犬 `issue3106_session_clock_watchdog`・受け口のテスト `remote::session_clock_tests`（修正後 session_start 2 行・通知あり / A/B 1 行・通知なし）

## 2026-12-08（#3084・PR #3097: CLI も MCP も相対パスを素通ししていた欄を呼び出し元の cwd で解き、remote shortcuts の remove は相対を断る）
- A/B `TAKO_3084_LEGACY=1`・番犬は #3076 の表・実経路 `scripts/test-relative-path-3084.sh`（58 PASS）・カタログ +278 B

## 2026-12-08（#3071・PR #3102: テストのプロセス共有の accounts.yaml へ書く 9 本を run_alone! の子へ移し、親からの書き込みを書く前に名指す）
- 注入の A/B で #2663 × #2413 と master_account × #761 が修正前 3/3 → 修正後 0/3。別件 #3099（profiles/）・#3100（CLAUDE_CONFIG_DIR）を起票

## 2026-12-08（#3112・PR #3118: tako remote stop が「起動していた」の記録を消せなければ成功と言わず断る）
- A/B `TAKO_3112_LEGACY=1`・番犬と挙動 `issue3112_remote_stop_intent`・実経路 `issue3112_remote_stop_intent_cli` / `scripts/test-remote-stop-intent-3112.sh`（PASS 33）。修正前は終了コード 0 + `stopped: true` で記録が残った

## 2026-12-08（#3119・PR #3124: git の出力のパスを core.quotepath の 8 進の引用のまま使わず、日本語名のファイルをステージ・色付け・差分で正しく扱う）
- A/B `TAKO_3119_LEGACY=1`・番犬 `issue3119_git_quoted_path_watchdog`

## 2026-12-08（#3109・PR #3114: ペインを閉じたときの器の kill の失敗を「既に無い」と区別し、結果の記録・1 回の再試行・閉じたのに残っている器の印を残して次の起動で回収する）
- A/B `TAKO_3109_LEGACY=1`・`tako tmux list` の `left_after_close`・実経路 `scripts/test-close-kill-3109.sh`

## 2026-12-08（#3099・PR #3137: テストのプロセス共有の profiles/ へ書く 34 本を run_alone! の子へ移し、親からの書き込みを型の書き口の番と番犬で名指す）
- 注入の A/B で diagnostics × #1453 / #1140 / 種まきが修正前 3/3 → 修正後 0/3。#3028 の間欠も #3102 前の木で同じ型と確認（3/3 → 0/3）

## 2026-12-22（#3125・PR #3136: 立て直した直後に溜まった接続を一度に受け入れても要求を積み残さないよう、tiny_http の写しの TaskPool::spawn へ上流 PR #291 の差分を当てる）
- テストの記録の口（ファイルと配列を同じ錠で）と #3098 の下ごしらえ（止めた後の待ち行列の残りを閉じる）も直した。番犬 `issue3125_tiny_http_task_pool_watchdog`

## 2026-12-22（#3142・PR #3143: 蓋を閉じて外部ディスプレイで使っている間は画面を消さず、検証プロセスは本物の pmset displaysleepnow を打たない）
- A/B `TAKO_3142_LEGACY=1`・番犬 `issue3142_lid_display_sleep`・FR-4.10.9。`sleep-guard status` に `display_sleep_skip`

## 2026-12-22（#3126・PR #3128: CI の macOS ジョブを build + test と lint + スクリプトの検査の 2 本に分けて並走させ、rust-cache は main の push でだけ保存する）
- 分ける前 79〜87 分（3 本が上限 90 分で打ち切り）→ 分けた後 `macos` 31.4 分・`macos-checks` 51.8 分（コールド）。テスト名は前の集合をすべて含む。起票 #3129〜#3134・#3140

## 2026-12-22（#3139・PR #3141: 利用者の git 設定で差分・ログ・ブランチを読み違えないよう、出力の形を固定して起こす）
- A/B `TAKO_3139_LEGACY=1`・番犬 `issue3139_git_output_config_watchdog`・実経路 `scripts/test-git-output-config-3139.sh` 20 PASS。LANG は再現せず（shortstat は英語のまま）

## 2026-12-22（#3110・PR #3127: remote daemon と GUI 内蔵の MCP HTTP の入口で Transfer-Encoding 付きの要求を断る）
- A/B `TAKO_3110_LEGACY=1`・番犬 `issue3110_transfer_encoding_watchdog`。実経路で修正前は読み残しの要求にも答え、修正後は 411 の 1 本だけ。別 Issue #3123（audit の要求元）

## 2026-12-23（#3140・PR #3146: #3098 のテストの下ごしらえが、止まりかけの受け入れのスレッドが閉じる fd へ見張りを当ててソケットを排出中にしないようにする）
- 旧い止め方は注入ありで 755 行・843 行の型が決まって落ち、直した後は通る。`drain_queue`（#3136）は外し、待ち行列が空なことの検査に替えた

## 2026-12-23（#3120 / #3121 / #3122・PR #3135: スマホ（PWA）の送信の失敗で入力を戻し、ペインの閉鎖・端末の削除でつなぎ直しを止め、遡り中の init で最下段へ飛ばない）
- e2e `send-failure-3120` / `pane-gone-3121` / `init-scroll-3122` が修正前に落ち修正後に通る。`/api/me` に `lang`・`/api/v2/panes` に `app_connected`。FR-6.39〜6.41

## 2026-12-23（#3148・PR #3152: claude が信頼の鍵を 2 本書く版でも、短い形の作業 dir の実走検査が製品の鍵との重なりで判定するようにする）

## 2026-12-23（#3151・PR #3153: Claude Code 2.1.323 以降の帯で tako の行を他の mod の行の下へ戻し、mod のテストと validate --strict を通す）
- 帯の並びは 2.1.294〜2.1.353 の実画面で確認。元の 2 本は注入で落ちる

## 2026-12-23（#3144・PR #3150: 引き継ぎの閾値を自動圧縮の窓に対する割合を含む値で比べ、窓が約 40 万のセッションでも圧縮の前に知らせる）
- A/B `TAKO_3144_LEGACY=1`・番犬 `issue1880_mod_primary_watchdog`・実経路 `ONLY=compact scripts/test-mod-primary-1880.sh`。窓 40 万の 347,304 トークンで修正前 35%（知らせなし）→ 修正後 87%（知らせあり）

## 2026-12-23（#3100・PR #3138: テストのビルドの tako mod の置く先へ走らせた人の CLAUDE_CONFIG_DIR を足さず、ほかの検証プロセスは一時 dir の中だけにする）
- A/B `TAKO_3100_LEGACY=1`・番犬 `issue3100_mod_runner_config_dir_watchdog`。走らせた人の一時 dir の外の設定 dir は、修正前は status が中まで読み、修正後は対象に出ない

## 2026-12-23（#3149・PR #3157: 取得の上限（#3033）のテストを、遅いランナーでも受け手と配る側の遅れで落ちないようにする）
- 原因は ureq が期限後に始めた読みを 1 秒待ち直すこと。0.3 秒の遅れ 1 回の注入で直す前は `4000` で落ち、直した後は通る

## 2026-12-23（#3154・PR #3156: 夜間の tako mod の検査の不合格を tako todo の 1 件へ載せ、続く晩は同じ 1 件を書き換える）
- 閉じた後は 7 晩目か新しい項目で載せ直す。落ちた項目の名前と通知の成否もログへ。載せる処理は `scripts/lib/nightly_todo.py`（footprint の見張りと共通）
