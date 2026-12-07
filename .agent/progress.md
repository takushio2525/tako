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

## 2026-12-06（#3023・PR #3035: `tako update apply` / `apply-zip` / `repair` を `OffloadJob::UpdateApply` の background で答え（Windows の apply だけ UI の着地）、zip の取得に接続 30 秒 / 無通信 60 秒（`IdleCap`）の上限）
- A/B `TAKO_3023_LEGACY=1`・番犬 #3018 の #3023 の節。修正前 `tako list` 3.0 秒・専有 3003〜8047ms → 修正後 0.1 秒（PASS 65）。起票 #3033

## 2026-12-06（#3025・PR #3037: 引数なしの `tako update` を `status` と同じ要求・出力に（MCP の action の省略と同じ）。案内と docs の CLI リファレンスを素の `tako update` へ）
- 単体 + 結合（偽の GUI で要求・出力・終了コードの一致）を修正前に落ち・修正後に通る A/B で確かめた

## 2026-12-06（#3017・PR #3030: `orchestrator self` を写す段 `self_seed`（UI・メモリだけ）と組む段 `SelfSeed::finish`（background = workers.yaml・transcript・引き継ぎ）に分けた）
- A/B `TAKO_3017_LEGACY=1`・番犬 #2646 の 5 節。隔離 GUI で修正前は self 1 回 約 180〜210ms 専有 → 修正後 専有 0 行

## 2026-12-06（#3036・PR #3040: 検証プロセスの `tako update apply` / `apply-zip` / `repair` を門 `update_checker::machine_gate` へ通し、差し替え先・brew の実体が一時 dir の外なら取得の前に日英で断る）
- A/B `TAKO_3036_LEGACY=1`・番犬 `issue3036_verification_update_gate_watchdog`・実経路 PASS 33（本物の .app / Caskroom 不変）

## 2026-12-06（#3015・PR #3021: 起動待ち / 順番待ちの swap の判定を、使用の量ではなく「警戒線以上かつ直近 120 秒に 256 MB 以上増えた」で止める形へ（理由 `swap_growth`））
- A/B `TAKO_3015_LEGACY=1`・番犬 `issue3015_swap_growth_watchdog`・実経路 PASS 20。本番の `swap_guard_gb=24` の回避策は受け入れ後に戻す

## 2026-12-06（#3026・PR #3038: SSH 先のプレビューの保存（MCP / CLI・`tako run` の保存前・再生ボタン）を準備 → 転送（background）→ 着地に分け、同じファイルの書き戻しは順番札で 1 本ずつ）
- A/B `TAKO_3026_LEGACY=1`・番犬 `issue3026_remote_preview_save_offload_watchdog`。返らない sftp の最中の `tako list` が 25 秒 → 0.1 秒（PASS 99）

## 2026-12-06（#3027・PR #3039: 器のペインへの `tako scroll` / MCP `tako_scroll_pane` を準備 → 問い合わせ（background）→ 着地（受付順）に分け、`pane_facts` の `list-panes` も上限つきに）
- A/B `TAKO_3027_LEGACY=1`・番犬 `issue3027_scroll_offload_watchdog`。修正前 `tako list` 5.1 秒・`dispatch:Scroll` 約 5 秒 → 修正後 0.1 秒（PASS 57）

## 2026-12-06（#3028・PR #3041: MCP の orchestrator projects / profiles / accounts を `OffloadJob::OrchestratorConfig` の background へ・設定画面のプロファイルのタブの読み直しも background + 着地（世代で古い答えを捨てる））
- A/B `TAKO_3028_LEGACY=1`・番犬 #2646 の 6 節。修正前 575〜694ms 待ち → 修正後 18〜38ms・応答と書き込みはバイト一致（PASS 47）

## 2026-12-07（#3033・PR #3043: インストーラーと言語サーバの取得を共有モジュール `tako_control::download_limits` の「接続 + 無通信 60 秒」へ寄せ、届き続ける取得を応答の頭から 30 秒で切らない）
- A/B `TAKO_3033_LEGACY=1`・番犬 `issue3033_download_body_timeout_watchdog`。35 秒かけて届く pyright が修正後は入り、修正前は 30.1 秒で切れた（PASS 17）

## 2026-12-07（#3032・PR #3044: MCP `tako_remote_messages` を `OffloadJob::RemoteMessages` の background で答える（`run_reply` と同期の腕が同じ `remote_messages_reply` を通す））
- A/B `TAKO_3032_LEGACY=1`・番犬 `issue3032_remote_messages_offload_watchdog`。100 MB の架空の会話で専有 2.4〜2.8 秒 → 0（応答 34 件がバイト一致）

## 2026-12-07（#3029・PR #3049: MCP `tako_test_residue` / `tako_migrate` と `tako logs list` / `show` を `OffloadJob::TestResidue` / `Migrate` / `LogsScan` の background で答え、UI スレッドでディスクを走査・削除しない）
- A/B `TAKO_3029_LEGACY=1`・番犬は #2956 の番犬の `DISK_TARGETS`。残骸 15,000 ファイルの apply 中の `tako list` 628ms → 16ms（PASS 85）

## 2026-12-07（#3047・PR #3052: remote の /ws の購読キューに上限（16 通・溢れたら次は init）・書き込みの期限 30 秒・受信の Close / Ping（unix）・同じ端末 + タブのつなぎ直しで前の購読を外す）
- A/B `TAKO_3047_LEGACY=1`・番犬 `issue3047_ws_feed_bound_watchdog`・旧アームで 9 本落ち新しい腕で通る。macOS は待ち受けの SO_SNDTIMEO を受け継がない（実測）

## 2026-12-07（#3045・PR #3053: 事前信頼と Bypass の事前承認の書き込みを `config_io::update_agent_config`（固有の tmp 名・sync_all・mode の引き継ぎ・パスごとの錠・置き換える直前の読み直し）へ寄せ、並べた spawn で claude / codex / agy の設定ファイルを壊さない）
- A/B `TAKO_3045_LEGACY=1`・番犬 `issue3045_agent_config_write_watchdog`。単体と隔離 GUI の 2 本並べた spawn で修正前は壊れ、修正後は壊れない

## 2026-12-07（#3055・PR #3057: スマホの添付 `POST /api/upload` を CLI / MCP と同じ `tako_core::uploads::stage_bytes` へ寄せ、同じ名前は `名前-2.拡張子` へずらし、置き場に `.gitignore` を置く）
- A/B `TAKO_3055_LEGACY=1`・番犬 `issue3055_upload_single_writer_watchdog`・実経路 `scripts/test-remote-upload-3055.sh`

## 2026-12-07（#3042・PR #3051: 会話ログの末尾の読み（MCP / スマホ / CLI / チャット）を 1 実装 `transcript_tail::read_tail` へ寄せ、全行の読みとバイト一致する応答を末尾の窓だけの解析で返す）
- 100 MB・末尾 30 件で release 410ms → 51ms・MCP 2483ms → 78ms。A/B `TAKO_3042_LEGACY=1`・番犬 `issue3042_transcript_tail_read_watchdog`

## 2026-12-07（#3046・PR #3062: settings.json / layout.json / recent.json / remote/shortcuts.json の書き手を `config_io::write_data_file`（固有の tmp 名 + sync_all）と `lock_data_file`（上限 2 秒の flock）へ、settings の呼び手 60 か所を `settings::mutate` / `try_mutate` へ）
- A/B `TAKO_3046_LEGACY=1`・番犬 `issue3046_data_file_writer_watchdog`。CLI 2 本の同時変更で修正前は片方が消え修正後は両方残る・保存 1 回 0.3ms → 4.2ms（fsync）

## 2026-12-07（#3061・PR #3063: MCP の登録が claude / codex の設定ファイルを書く 3 か所（codex の env_vars・claude の直書き・旧 settings.json の掃除）を共通の書き手（入口 `update_mcp_config_with`）へ寄せ、symlink は辿った先を書く）
- 掃除の失敗は `legacy_clean_error` で返す・番犬を `fs::write` / `File::create` / `OpenOptions` へ広げた・A/B `TAKO_3061_LEGACY=1`

## 2026-12-07（#3048・PR #3054: 境界 B8 が待たずに起こす子（`open` / `osascript` / `explorer.exe` / `xdg-open`）を `os_integration::spawn_reaped` → 刈り取り係 `probe::reap_in_background` へ寄せ、ゾンビを残さない）
- A/B `TAKO_3048_LEGACY=1`・番犬 `issue3048_spawn_reap_watchdog`・実経路 `scripts/test-open-reap-3048.sh` で修正後 0 → 0 → 0・A/B 0 → 1 → 2

## 2026-12-07（#3056・PR #3059: remote daemon の `/ws` 以外の HTTP 応答にも送信の期限 30 秒を当て、見切った接続を畳む（`remote_http_send`・応答の書き手 7 か所を送り口へ・`StallGuard`））
- A/B `TAKO_3056_LEGACY=1`・番犬 `issue3056_http_send_stall_watchdog`・FR-6.31。修正後は 12〜14 秒で health が答え、修正前は 40 秒答えない

## 2026-12-07（#3050・PR #3066: 会話ログの読みを 1 実装 `transcript_lines` へ寄せ、UTF-8 でない行で打ち切らない（読み手 12 か所）。#3042 の窓より前の UTF-8 の検査を外した）
- A/B `TAKO_3050_LEGACY=1`・番犬 `issue3050_transcript_line_read_watchdog`。修正後だけが壊れた行の後ろを出す（CLI / MCP）・release 345 MB で 159ms → 13ms
