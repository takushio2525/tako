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

## 2026-11-16（#2942: `tako setup bootstrap status` / `status-all`・MCP `tako_setup_bootstrap`・`tako setup` の検出と導入の段の認証確認を環境診断と同じ上限つき（`auth_state_bounded`）にし、打ち切りを `auth_unconfirmed` と「認証: 不明（N 秒で応答なし）」で知らせる。門番 `agent_probe::output_within` は `probe::output_with_timeout_grouped` で孫まで止める）
- A/B `TAKO_2942_LEGACY=1`・番犬 `issue2942_bootstrap_auth_probe_watchdog`。実経路 `scripts/test-bootstrap-auth-timeout-2942.sh` で修正前 30 秒無言 → 修正後 上限の秒数で理由つき・孫 0 件（PASS 75）・カタログ +0 B。起票 #2951 / #2956。PR #2955

## 2026-11-16（#2943: docs の「ビルド方法」の前提条件に Node.js（npm）（LTS・22 / 24 系で確認済み）と、clone 直後の最初の cargo build が build.rs で PWA を自動ビルドする注記を足し、`.agent/windows-setup.md` の「3. Git と Node.js」を同じ言い方へ。英語版のページは無い（docs は ja のみ））
- docs のビルド + CI と同じ検査一式が緑・描画を読み戻して確認。PR #2958

## 2026-11-16（#2929 / #2931 / #2935 / #2940: Windows 実機のバッチ C（ssh の `win`・origin/main `a1b91bb` をインストーラーで入れた本体・隔離インスタンス）で元の症状が出なくなったのを確かめて閉じた。#2936 / #2937 は閉じてある Issue へ実機の確認のコメントだけ）
- 修正後と `TAKO_<N>_LEGACY=1` の A/B（#2929 サイドバーの赤字・#2931 MCP の登録先・#2935 再 attach したペインの `listen_ports`・#2940 control.json の socket）。副作用: 砂場の setup が本物のレジストリの Path へ書いた → 写しから戻して #2959 を起票・検証プロセスでない GUI が `$PROFILE` の移行を当てた → 写しから戻した。PR なし

## 2026-11-17（#2959: Windows の検証プロセス（`TAKO_ISOLATED` ほか）の `tako setup` / `bootstrap path` / `undo-path` / `setup undo` が本物のユーザー環境変数 Path を読み書きしないように。門は境界 B23 の `user_path::skip_for_verification`（`is_verification_process` の 1 実装）・飛ばしたら理由と置き場を日英で言い setup は PATH を残り作業に残す・`write_typed` も門で断る）
- A/B `TAKO_2959_LEGACY=1`・番犬 `issue2959_user_path_verification_watchdog`。Windows CI の setup の一巡に段 7（検証プロセスで Path の生の値が不変・旧アームは砂場の `.local\bin` を足す）・本番の腕は #2959 前の JSON とバイト一致・カタログ +0 B・実機の確認待ちで Refs。PR #2962

## 2026-11-17（#2956: MCP `tako_setup_bootstrap` / `tako_setup_models` を `prepare_offload` → `OffloadJob::SetupBootstrap` / `SetupModels` の background で答え、UI スレッドで外部 CLI を待たない（同期の腕と 1 実装・書き込みは錠で 1 本ずつ）。番犬 `issue2956_setup_dispatch_offload_watchdog` が dispatch の同期の腕から #1984 の葉へ届く形を名指す）
- A/B `TAKO_2956_LEGACY=1`。実経路で修正前は `tako list` が 3.1 秒 / 6 秒以上待たされ perf.log に `dispatch:SetupBootstrap 3054ms` → 修正後 0.1 秒・専有なし（PASS 21）・カタログ +0 B。残り 7 本は #2961。PR #2963

## 2026-11-17（#2939: Windows のスマホのショートカットの既定のデスクトップ・ダウンロードを境界 B39 `platform::known_folder`（SHGetKnownFolderPath）で引く・#2432 の写しも寄せた・検証プロセスはホームが OS のプロファイルと同じときだけ）
- A/B `TAKO_2939_LEGACY=1`・番犬 `issue2939_known_folder_watchdog`。Windows CI で 4 つの既知フォルダが .NET / シェルの答えと一致・macOS は前後で同じ・カタログ +0 B・実機の確認待ちで Refs。PR #2964

## 2026-11-17（#2951: モデル一覧（`codex debug models` / `agy models`）と stale binary の版（`claude --version`）を上限つきの門番 `agent_probe::output_with_timeout`（`probe_timeout` = 既定 15 秒・孫まで止める）へ寄せ、打ち切りは `failure.kind = timed_out` / 版が取れない扱い。全系統は並べて聞く）
- A/B `TAKO_2951_LEGACY=1`・番犬 `issue2951_agent_probe_unbounded_watchdog`。実経路で修正前 30 秒無言 → 修正後 上限の秒数で理由つき・孫 0 件（PASS 42）・カタログ +12 B。PR #2965

## 2026-11-17（#2961 の 1: MCP `tako_setup_mcp` / `tako_setup` / `tako_config_share` を `prepare_offload` → `OffloadJob::SetupMcp` / `SetupRun` / `ConfigShare` の background で答え、UI スレッドで外部プロセスを待たない（同期の腕と 1 実装・setup の書き込みは錠 `SETUP_WRITE_SERIAL` を bootstrap と共有）。番犬の `KNOWN` から 3 つを外し寄せ先の表 `TARGETS` へ）
- A/B `TAKO_2961_LEGACY=1`。実経路で修正前は `dispatch:SetupMcp 6084ms` / `SetupRun 4007ms` / `ConfigShare 6053ms` → 修正後 `tako list` 0.1 秒・専有なし（PASS 36）・カタログ +0 B。PR #2968

## 2026-11-17（#2961 の 2: MCP `tako_remote_setup` / `tako_remote_scrollback` を `OffloadJob::RemoteSetup` / `RemoteScrollback` の background で答え（採取は器のセッション名だけ UI で解く）、`tako_open_remote` は ssh の実体を #1984 の先取り（`ProbeNeeds::ssh_bin`）で background に済ませる。番犬にメソッド呼び出しの葉 `.capture_scrollback(` を足し、辿れなかった採取を見えるようにした）
- 実経路で修正前は `dispatch:RemoteSetup 10009ms` / `RemoteScrollback 5010ms` / `OpenRemote 5022ms` → 修正後 `tako list` 0.1 秒・専有なし（PASS 33）・カタログ +0 B。PR #2970（閉じて #2974 に含めて merge）

## 2026-11-17（#2948: Windows の Web ビューのページが宛先のあいだも tako のショートカットが届くように（WebView2 の AcceleratorKeyPressed を controller から直に付け、tako の割り当てに当たる打鍵だけ Handled → 前景タスクが宛先を戻して dispatch_keystroke）。判定は macOS の #326 と同じ 1 実装 `keys::webview_key_route`（表は 1 つ・macOS の答えは旧表と全キーコードで一致））
- A/B `TAKO_2948_LEGACY=1`・番犬 `issue2948_webview_shortcut_watchdog`（注入 8 通りで名指し）・新しい crate なし・カタログ +0 B・実機の確認待ちで Refs。PR #2971

## 2026-11-17（#2961 の 3: MCP `tako_remote_folder` を action ごとに段へ分けた（open / ls / open-file / push / list = background の `remote_folder_run`・着地でツリー / プレビュー・close は着地で外して ControlMaster の後始末を background = `Settled`・ssh-pane は先取り）。番犬の `KNOWN` から外し `STAGED_TARGETS` と #1984 の `UI_PATHS` で縛る）
- 実経路で修正前は `dispatch:RemoteFolder` 約 6060ms（ls / open-file / list / close）→ 修正後 `tako list` 0.1 秒・専有なし（PASS 35）・カタログ +0 B。PR #2972（閉じて #2974 に含めて merge）

## 2026-11-17（#2961 の 4 + #2966: MCP `tako_sleep_guard` の蓋閉じの準備・片付け・電池の設定を `OffloadJob::SleepGuardOs`（設定の書き込みは着地）へ、tako-app の `apply_stale_binary_scan` の版の読みを背景の走査へ。状態の照会は今の claude の版を覚えから使う（#2966）。番犬の `KNOWN` は空・tako-app の着地は `TAKO_APP_UI_LANDINGS` が本文で見る）
- 実経路で修正前は `dispatch:SleepGuard` 約 6060ms・着地 `periodic_land:stale_binary` 3014ms・#2966 の照会 6.1 秒 → 修正後 専有なし・照会 3.1 秒（sleep PASS 20・stale PASS 11）・カタログ +0 B。#2970 / #2972 も含めて squash merge。PR #2974

## 2026-11-17（#2967 / #2973: setup-mcp の claude / codex / agy の CLI を門番 `agent_probe::command_with_timeout`、remote_fs の ssh / sftp を `probe::wait_with_timeout`（30 秒・`ssh -O` 5 秒・転送は大きさから）で待ち、打ち切りは `ClaudeMcpTimedOut` / `AgentMcpError::TimedOut` / `RemoteErrorKind::NoResponse` で理由と次の一手）
- A/B `TAKO_2967_LEGACY=1` / `TAKO_2973_LEGACY=1`・番犬 `issue2967_unbounded_cli_wait_watchdog`。修正前 8 秒返らない → 上限 3 秒の注入で 3.1 秒・孫 0（PASS 96）・カタログ +0 B。PR #2977

## 2026-11-17（#2969: ssh の検知の着地が引き取りの 1 行を組む ssh の実体を、走査（background）が引き取るペインを見つけた tick だけ引いて運ぶ（`ssh_folders::adopt_ssh_bin`・着地は `remote_ssh_argv_with`・区間 `periodic_land:ssh_scan`））
- A/B `TAKO_2969_LEGACY=1`・番犬は #2956 の `TAKO_APP_UI_LANDINGS`（注入 2 通りで file:line を名指し）・隔離 GUI の実経路は蓋閉じで未実測（スクリプトの直しは draft PR #2987）。PR #2978

## 2026-11-18（#2976: リモートフォルダの自動復帰の見張りの生死の判定（`ssh -O check`）を背景の段へ出し、UI は結果だけを受けて復帰待ちを進める（判断は 1 実装 `advance_recovery`・同じホストは重ねない））
- A/B `TAKO_2976_LEGACY=1`。修正前 `tako list` 3.0 秒・専有 3020ms → 修正後 0.04 秒・専有なし・復帰の秒数は同じ（PASS 24）。起票 #2979 / #2980。PR #2981

## 2026-11-18（#2979: GUI の背景の段から起こした待つ子が TERM / INT / HUP をブロックしたまま動き、#2633 の打ち切りの TERM が届かなかった → `probe::spawn_for_wait` が境界 B5 の `spawn_with_default_sigmask` で既定のマスクで起こす（posix_spawn のまま））
- A/B `TAKO_2979_LEGACY=1`・番犬 `issue2979_child_sigmask_watchdog`。PR #2982

## 2026-11-18（#2980: リモートフォルダを出している間、2 秒 tick ごと・ホストごとにログインシェルで ssh の実体を引き直していた → `remote_fs::ssh_bin` / `sftp_bin` が覚えを通す（600 秒で引き直し・見つからないは 60 秒・打ち切りは覚えない））
- 隔離 GUI の実経路の約 25 秒の窓で聞いた回数 18 → 1。A/B `TAKO_2980_LEGACY=1`・番犬 `issue2980_ssh_bin_memo_watchdog`。PR #2983（v0.8.41 / v0.8.42 は夜間リリースで出た）

## 2026-12-03（#2988: 外部 PR の「ステータスバーの agy の 5h / 7d を `/usage` の画面から読む」を取り込み、画面の文字で GUI が panic しうる 3 か所（多バイト文字の途中で切る・時間の掛け算の溢れ・`Instant` の溢れ）と番犬 #1790 の注記を続く PR で直した）
- 相手の head `7a4ba35` を SHA のまま merge commit で入れ #2988 は Merged・単体テスト 3 本（直す前は 3 本とも panic）・CI 8/8。隔離 GUI の実経路は蓋閉じで未実測。PR #2990
