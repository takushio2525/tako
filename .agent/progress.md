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

## 2026-12-23（#3167・PR #3170: 時間の番犬の絶対予算の検査が、別の名前へ束縛した実時間（`let waited = started.elapsed()`）も数えるようにする）
- 当たった 9 か所のうち 8 か所を返り方・順序で判定する形へ、1 か所は宣言。返らない git は `tako_core::hung_git`

## 2026-12-23（#3168・PR #3173: 圧縮の後に応答が無いセッションで、圧縮前の使用量と比べて「ずれています」と言わない）
- A/B `TAKO_3168_LEGACY=1`・実経路 `ONLY=boundary scripts/test-mod-primary-1880.sh`。install 後の本番で警告は 66 本中 15 本 → 67 本中 1 本

## 2026-12-24（#3171・PR #3174: tiny_http が接続の fd を閉じるのも fd の走査が終わるのを待たせ、macOS で大きな応答が途中で切れる穴を塞ぐ）
- A/B `TAKO_3171_LEGACY=1`・番犬 `issue3147_listener_fd_watchdog`。1 つの接続を指す fd が 2 本以上になる所の表は `.agent/architecture.md`

## 2026-12-24（#3172・PR #3175: ソケットファイルを消された後の drop のテストを、所要 2 秒ではなく待つ口へ入った回数で判定する）
- #2002 から `wake_accept` を通っていなかった穴も、実体を控えられなかった受け口を足して塞いだ

## 2026-12-24（#3129・PR #3176: 番犬の呼び出しグラフ（`tests/common/call_graph.rs`）が同じ値を何度も組み直さないようにする）
- #2956 の番犬の user 時間 47.2 → 3.8 秒。戻り値は `crates/` の全ソースで前後一致

## 2026-12-24（#3130・PR #3177: パレットと Web の入力欄の IME の番犬が、窓を引くたびに `main.rs` を割り直さないようにする）
- CI の macOS で 56.6 → 6.6 秒。同じ形の番犬が他に 47 本（起票は未判断）

## 2026-12-24（#3131・PR #3178: setup のシェル統合のテストから、全数と重複する `cargo test` 3 本を外す）
- CI の段 203〜231 → 4 秒。51 項目は前後で同じ。`macos-checks` のスクリプトから全数に含まれる `cargo test` を回さない決まりを `.agent/conventions.md` へ

## 2026-12-24（#3133・PR #3180: CI 完了待ちのモックテストを、仮想の時計と 3 組の並走で走らせる）
- CI の段 222 → 34 秒。検査の行は前後で一致。確認用の注入 `classify` が効いていないのを見つけて #3181 を起票

## 2026-12-24（#2666 段 2・PR #3179: 画面構成の変更の近くで固まったとき、止まっている関数の並びと描き終わりまでの長さを perf.log に残す）
- 境界 B40 `platform::main_stack`・A/B `TAKO_2666_LEGACY=1`・実経路 `scripts/test-stall-stack-2666.sh`。直し方は本番の 1 件を見て決める

## 2026-12-24（#3132・PR #3182: PTY の応答役が打ち切りの目印を見落とし、setup の依存導入のテストが毎回 120 秒待つのを直す）
- CI の段 128 → 9 秒。時間切れ（124）を PASS にしない。CI の間欠 #3183 を起票

## 2026-12-24（#3183・PR #3186: #3162 の旧アームのテストが、切れた接続の読みの期限を入れ直して EINVAL で間欠に落ちないようにする）
- 期限を戻すのは書く前の `cut_within`。RST を待つ注入で直す前は 5/5 で落ち、直した後は通る。同じ形 49 箇所にほかの直しは無し

## 2026-12-24（#3181・PR #3185: CI 待ちのモックテストの注入 `classify` を狙った判定に当て、当たらなかった注入を PASS のまま終わらせない）
- 原因は #2883 の「PR を引く口」の判定で注入が先に使い切られること。使われない・2 件が落ちないなら FAIL

## 2026-12-24（#3187・PR #3194: 自動保存の後の読み直しが、次の保存より前の中身で本文を巻き戻さないようにする）
- 控えた基準の印 `tako_core::DiskRead`・A/B `TAKO_3187_LEGACY=1`・番犬 `issue3187_stale_reload_watchdog`・実経路 `scripts/test-typing-reload-3187.sh`（4 分で 8 回 → 0 回）

## 2026-12-24（#3191・PR #3196: SSH 先への保存に失敗した後の古い退避が、復帰の送り直しで新しい中身を上書きしないようにする）
- 退避に `base` と `order`・後始末は `PushTicket::save` の 1 か所。A/B `TAKO_3191_LEGACY=1`・番犬 `issue3191_pending_settle_watchdog`

## 2026-12-24（#3190・PR #3197: BOM 付きのファイルを編集しても、BOM が文の途中へずれたり消えたりしないようにする）
- 先頭の BOM は `TextBuffer` の印で持つ（`text_edit::bom`）。A/B `TAKO_3190_LEGACY=1`・番犬 `issue3190_buffer_bom_watchdog`・実経路 `scripts/test-bom-edit-3190.sh`

## 2026-12-24（#3123・PR #3199: audit.log の端末の変更の行に、頼んだ端末・経路・プロセスを残す）
- `requester` の形は #2533 と同じ `remote::requester_json`・必須の引数 `remote_auth::ChangeRequester`・番犬 `issue2533_remote_request_origin_watchdog`

## 2026-12-25（#3189・PR #3203: プレビューの「保存」ボタンでも SSH 先まで書き、⌘S と同じ保存にする）
- 1 実装 `save_preview_from_gui`・A/B `TAKO_3189_LEGACY=1`・番犬 `issue3189_gui_save_watchdog`・実経路 `scripts/test-remote-save-button-3189.sh`。直す前は送らずに「保存しました」

## 2026-12-25（#3192・PR #3202: スマホからの保存で、触っていない行の改行と先頭の BOM を変えない）
- `text_edit::restore_file`・`etag` は書いた中身から。A/B `TAKO_3192_LEGACY=1`・PWA `files-eol-3192.spec.js`・実経路 `scripts/test-mobile-save-eol-3192.sh`

## 2026-12-25（#3200 / #3191・PR #3207: SSH 先へ送れていない保存をプレビューの見出しに出し、そこから送り直せるようにする）
- `remote_save_ui`・番犬 `issue3200_remote_save_header_watchdog`・実経路 `scripts/test-remote-stale-pending-3191.sh`（見出しの文字は `SHOT_DIR` を渡した回だけが見る）

## 2026-12-25（#3205・PR #3206: SSH 先のファイルを出したプレビューを差し替えた後の保存が、前の SSH 先のファイルを上書きしないようにする）
- 印は映しているパスから `settle_remote_origin` で決め直す。A/B `TAKO_3205_LEGACY=1`・番犬 `issue3205_remote_origin_carryover_watchdog`・実経路 `scripts/test-remote-origin-carryover-3205.sh`
