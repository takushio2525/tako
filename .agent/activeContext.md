# Active Context

> このファイルは AI が毎ターン上書きする現在状態のスナップショット。
> 過去ログは `progress.md`、フェーズ計画は `roadmap.md` を見ること。
> 予算は **80 行以内**（`tako context-budget`）。過去ターンの実装詳細はここに書かない。

## 現在の対象（2026-12-07 午後）

- main = `5cdcba1`（PR #3066 まで）。前回のまとめ（PR #2991）の後に 39 本（PR #2984〜#3066）着地（1 件ずつ progress.md・移送分は progress-archive.md）。夜間リリースは v0.8.43（12/04）・v0.8.44（12/06）・v0.8.45（12/07）がテスト版で出た。/Applications は 12/07 に main `57047d6`（PR #3054 = #3048 まで）を入れた。**未反映: #3056（`68b25a6`）・#3050（`5cdcba1`）**。#2518 以後、install 後は GUI を再起動するだけで remote daemon も新版へ入れ替わる（手で stop / start しない）
- **12/03 から master / worker とも個人アカウント（personal）だけで動く**（大学アカウント univ は一切起動しない）
- **今のレーン（12/05 からの利用者の依頼「tako のバグ取りをどんどん進める」）**: scout が起票 → worker が直す流れ。12/06〜12/07 は書き手と錠（#3045 / #3046 / #3061）・remote daemon（#3047 / #3055 / #3056）・会話ログの読み（#3042 / #3050）・ゾンビ（#3048）を片付けた。11/08 のレーン（Windows 版の準備 = #1538・エピック #467 ほか）の実機の残りは win の復帰待ち
- **いま動いている worker**: #3060（remote daemon が accept の誤り 1 回で全ワーカーごと降りる）・#3058（#3047 の ws のテストの間欠・PR #3064）・scout 6（書き手とスレッドの残りの棚卸し）
- **利用者の判断待ち（自動で進めない）**: #2995（`tako master -<名前>` のインライン起動がプロファイルの cwd を効かせない）の直し方の選択・tmux 本体の pane-died の取りこぼし（#2985）の上流へのバグ報告の投稿・安定版への昇格（まだ v0.8.40）
- **本番確認待ちで開けてある**: perf.log の `専有: <タグ>` を install の前後で数える 5 本 = #1555（RemoteStart）・#2639（OrchestratorRespond）・#2657（dispatch:Close）・#2663（dispatch:Mod）・#2666（画面再構成の計装。「画面構成の変更」の行が溜まってから段 2）。ほかに #2928（利用上限の自動復帰。本番で上限からの復帰を 1 回見たら閉じる）・#3010（macOS 27 の serve 経由の接続。報告者の確認待ち）・#2533（次に起きたら audit.log の `daemon_stop_requested` / `requester` で要求元を名指す）
- **開いている PR**: #3064（#3058）・draft #2987（#2969 の実経路スクリプトの直し・蓋を開けて通す）・#2960（#2954・本物の psmux で未通過 = merge せず保留）。win 待ち: #2959 / #2939 / #2948（Refs で merge 済み・実機の確認だけ残る）。未着手: #2949（Windows のセルフテストが項目 71 の手前で止まる・要実機）・#2941・#2875・#2745。WIP で止めたもの（worktree は残してある）: #2716（次は tree-multiselect ⑦・`test/2716-full-run-tree`）・#2365 の次のスライス（`ServeRefusal`・`fix/2365-remote-serve-preflight-lang`）。#1902 は 3 回目まで着地で開けてある
- **Windows（エピック #467）**: 実機（ssh の `win`）は 11/17 から offline（12/04 の確認で last seen 17 日前・人待ちは `tako todo`）。前からの実機待ち: #2433（UAC の同意）・#1886（win の claude が古い）・#937・#842。CI は両 OS で緑が既定
- **人待ちの正本は `tako todo`**。ここにも引き継ぎにも**列挙しない**（#1450 B4）
- **検証用 GUI は常設の仮想ディスプレイ `tako-vd` へ出す**（#1141 / #1150 / #1160）。検証スクリプトは `. scripts/lib/isolated-gui.sh` の 1 実装で立てる（#1490）。窓の位置・寸法は `TAKO_WINDOW_BOUNDS` / `tako window move|resize`（**AX 禁止** = #1442）。`stop_isolated_gui` はペインのプロセスの終了まで待って返す（#2588）。ペインの zsh は既定で砂場の ZDOTDIR（#2627・opt-in は `TAKO_ISO_USER_RC=1` + `# tako:user-rc-ok <理由>`）
- **検証スクリプトの修正前の対照は /Applications の本体を使わない**（この木のビルド + `TAKO_<N>_LEGACY=1`・使うなら版の門 `scripts/lib/before-arm.sh`・#2997 / #2999）。偽 Messages API のカード判定は共通の口 `fake_api_card_shape_ok`（#2986）。`projects mcp` を呼ぶ腕は砂場の HOME・CLAUDE_CONFIG_DIR・CODEX_HOME で起こす（#3000 / #3005）
- **ビルドした CLI は `env -u TAKO_SOCKET -u TAKO_PANE_ID TAKO_ISOLATED=1 TAKO_DATA_DIR=<短い一時 dir>` で叩く**（作業シェルは本番 GUI の socket を継承している）。status 読みは `/Applications/tako.app/Contents/MacOS/tako`（PATH 先頭の `target` が stale なことがある）
- **重い処理（cargo build / test / clippy・build-app.sh）は `tako queue <コマンド>` を通す**（#1994。同時数・空きメモリ・メモリ圧で割り当てる）。負荷を生成して再現しない（注入で再現する）
- **書いたシェルは macOS 同梱の bash 3.2 で通す**（空配列は `${arr[@]+"${arr[@]}"}`・`$( … )` の中の case の腕は `(` で開く = #2996。番犬がリポジトリ全体の `.sh` を走査する = #1499 / #1518）
- 作業は**専用 worktree**・main 直 push はしない（docs も PR 経由）。**PR では `progress.md` / `activeContext.md` を触らない**（並列の PR が毎回そこで衝突するため。PR 本文の末尾に「progress 用」1〜3 行を書き、master がまとめて 1 本の PR にする）。merge は `scripts/wait-pr-checks.sh` → `scripts/merge-pr.sh`（docs / .agent だけの PR は Rust の CI が skip = #2084）

## 直近の観点

- **ファイルの書き手は共通の口を通す**（#3045 / #3046 / #3061）: claude / codex / agy の設定ファイル（事前信頼・Bypass の事前承認）は `config_io::update_agent_config`、MCP の登録は入口 `update_mcp_config_with`、tako のデータファイル（settings / layout / recent / remote/shortcuts）は `config_io::write_data_file`（固有の tmp 名 + sync_all）+ 読み変え書きの錠 `lock_data_file`、settings の変更は `settings::mutate` / `try_mutate`。直書き（`fs::write` / `File::create` / `OpenOptions`）は番犬 `issue3045_agent_config_write_watchdog` / `issue3046_data_file_writer_watchdog` が名指す
- **本人だけが読むべきファイル（トークン・QR・control.json ほか）は境界 B32 `platform::private_file`**（#1632 / #2581）。台帳 / projects.yaml / accounts.yaml の変更は `try_mutate_typed`（Err なら書かない・#2569）
- **会話ログ（claude / codex / agy の transcript）の読みは `transcript_lines` を通す**（UTF-8 でない行で打ち切らない・#3050）。末尾だけ要る読みは `transcript_tail::read_tail`（全行の読みとバイト一致・#3042）。番犬 `issue3050_transcript_line_read_watchdog` / `issue3042_transcript_tail_read_watchdog`
- **remote daemon の応答は送信の期限で見切る**: `/ws` は購読キューの上限 16 通 + 書き込みの期限 30 秒（FR-6.29・#3047）、それ以外の HTTP 応答は送り口 `remote_http_send`（FR-6.31・#3056）。スマホの添付は CLI / MCP と同じ `tako_core::uploads::stage_bytes`（FR-6.30・#3055）。断っても痕跡を残さない（`OwnedDaemonFiles`・#2781）・起動門は待ち受けの前（`remote_backend_gate::check`・#2771）・接続元が表で引けなければ `/usr/bin/nettop` へ落とす（#3010）
- **ネットからの取得（インストーラー・言語サーバ・update の zip）は `tako_control::download_limits` の「接続 + 無通信 60 秒」を通す**（応答の頭からの通しの上限で切らない・#3033 / #3023）
- **長生きするプロセス（GUI・remote daemon・待ちの長い queue の包み）は外部コマンドを素の名前で起こし続けない**（`exe::find_in_process_path` / `resolve_for_spawn` / `pin_before_wait`・#2513 / #2519 / #2538）。**待たずに起こす子は `os_integration::spawn_reaped`**（刈り取り係 `probe::reap_in_background` でゾンビを残さない・#3048・番犬 `issue3048_spawn_reap_watchdog`）
- **dispatch の同期の腕は外部プロセス・ディスクの走査・YAML の読み書きを UI スレッドで待たない**（#2646 / #2956 / #2961。新しい腕は `prepare_offload` → `OffloadJob` の background で答える。12/05〜12/06 に update（#3018 / #3023）・orchestrator self / config（#3017 / #3028）・scroll（#3027）・remote_messages（#3032）・残骸の掃除 / 移行 / logs（#3029）・SSH 先のプレビュー保存（#3026）も寄せた。番犬 `issue2956_setup_dispatch_offload_watchdog` / `issue2646_orchestrator_offload_watchdog`）。外部 CLI の問い合わせは上限つきの門番 `agent_probe::output_with_timeout`（孫まで止める・#2942 / #2951）
- respond は固定の待ちを `OffloadJob::OrchestratorRespond`（#2639）・close は記録の段 `CloseRecord`（#2657）・tako mod は 準備（UI）→ 続き（background）→ 着地（UI）（#2663）。remote の開始・停止・状態は `OffloadJob::RemoteStart` / `RemoteStop` / `RemoteStatus`（#1555 / #2630）。起動・入れ替えの途中は印 `<state_dir>/tako-remote.starting`（#2608 / #2613）
- **2 秒 tick の判定（metrics / queued / handoff / limit / net）が読むペインの画面は背景で採る**（#2647・番犬 `issue2647_periodic_prep_offload_watchdog`）
- **perf.log の UI ストールの分類は遅延の間（期限 → 記録）だけを見る**（#2665・型 `StallCause`）。画面再構成の begin / end は境界 B33 `platform::display_reconfig` で記録する（#2666 段 1）。**製品に残す注入の口は `tako_core::paths::is_verification_process()` の門の内側で env を読む**（本番の GUI では効かない）
- **隔離中（`TAKO_ISOLATED`）・検証プロセスは機械全体へ触らない**: remote の serve・後始末・brew 導入・QR のビューアは門 `remote_isolated_serve::check` / `allows_op`（#2619 / #2624）、Windows のレジストリの Path は `user_path::skip_for_verification`（#2959）、`tako update apply` / `apply-zip` / `repair` は `update_checker::machine_gate`（差し替え先・brew が一時 dir の外なら断る・#3036）
- **初回起動はボタン → `tako setup` → 対話 → master**（#2879）。アンインストールの前の片付けは `tako setup undo`（データは残す・#2788）。Windows の導入代行は claude / codex / agy とも公式の install.ps1（#2790 / #2791 / #2822）、任意依存は winget（#2809）。`CODEX_HOME` の解決は `codex_session::codex_home` の 1 本（#2798）
- **win の確かめで本物の claude が起きた経路が 3 つある**（setup のレジストリの PATH・autorename の `-PrePath` の `%USERNAME%`・器（psmux）のペインの PATH #2954）。win を使う worker の指示には「偽の claude を絶対パスで PATH の先頭・GUI / 各ペインで `where.exe claude` を確かめる・autorename off・`~\.claude` の時刻を前後で比べる」を書く
- **Windows の CI は警告 0 件のゲート（`scripts/warning-gate.sh`・#2846）・別ジョブ `windows-clippy`（#2862）・setup とインストーラーの一巡（#2770）を持つ**（手元は `scripts/check-windows.sh`）。修飾キーは `keys::platform_modifier_active`（#1601 / #2844）を通し、OS 差は platform 境界へ寄せる（番犬 `platform_parity`）
- **器のサーバーは `exit-empty off`**（#2741）。器のペインのシェルは GUI 自身の段 `__tako-container-exec` を通る（#2367）。閉じるときは attach クライアントを先に帰してから PTY を閉じる（器 #2625・器なしの `tako tmux open` #2634）。pane-died のフックは文脈のペインが死んでいるときだけ書き出し・kill-pane（門 `#{pane_dead}`・#3002）、tmux が捨てた pane-died は tako が 10 秒の猶予の後に同じ手順で回収する（`reap_missed_pane_died_at`・#2985）
- **tako-app のペイン spawn は backend の入口 `wrap_spawn_for_pane` / `reserve_for_pane` を通る**（#885）。同じ器の名前が layout.json で重なったら 2 本目以降は新しい器で起こす（#2486）
- **worker の起動は spawn / 復元 / sessions resume / 突然死の復旧のすべてが `build_worker_cmd_in` の 1 実装**（#2473 / #2470）。突然死の復旧案内は `tako orchestrator resume <worker_id>`
- **worker の MCP は既定で tako だけ（#2412・codex は #2418）**。要る MCP は `tako orchestrator projects mcp <key> add <名前>` でプロジェクト単位に足す。tako が起こす claude（master / solo / worker）には起動の行で tako の MCP の `--mcp-config` を渡す（アカウントの設定 dir に登録が無くても 0 本にならない・#2912）
- **メモリ逼迫（warn / critical）の間は spawn / run / 復元が起動待ち（#2413）**。今すぐ起こすのは `tako queue start <ペイン>`。swap は使用の量ではなく直近 120 秒の増加で止める（理由 `swap_growth`・#3015）。待っているペインには理由・順番の帯が出て、起動コマンドを打ち終えるまで人の入力を流さない（#2425）
- **`TAKO_ISOLATED=1` で置き場（`TAKO_DATA_DIR` / `TAKO_DISCOVERY_DIR`）の指定が無い CLI / MCP ブリッジ / daemon は本番へ繋がず日英で断る**（#2531・`tako queue` だけ例外。手元の処理も本番の data dir を使わず断る = #2694）。`scripts/lib/*.sh` のヘルパの中で tako CLI を起こすときは `iso_cli` を通す（#2598・例外は `# tako:prod-ok <理由>`）。検証用の設定置き場を作るのは `ensure_verification_agent_home()` だけ（#2685）
- **GUI（#2570）と remote daemon（#2582）は起動の最初にペインの env（`tako_core::host_env::STRIP`）を外す**。daemon を起こす引数は `remote::SERVE_ARGS` を使い直書きしない
- **テストが env を書き換えるなら `run_alone!` の子の中で**（#2520 / #2525）。テストの使い捨ての置き場は `ScratchDir`（#2555 / #2561）。cargo が作った実行ファイルをテストの時計の内側で初めて起こさない（`fake_exec::warm_binary`・#2228）。実シェルに読ませるファイルはテストごとの置き場へ書く（#2659）
- **英語表示の断りは日英へ寄せている途中（#2365）**。理由は型で持ち、利用者へ返す口は表示言語（`text_in`・CLI は `cli_lang()`）、persist.log / audit.log / stderr の診断は日本語のまま。済みと残りの正本は PR #2748 本文の表と #2365 の最新のコメント
- **`SHELL` が空・未設定のときのログインシェルの既定は `exe::fallback_login_shell()`**（#2583）。setup の PATH はそのシェルのログインが実際に読む 1 つへ書く（#2592 / #2603 / #2602）。ログインシェルの問い合わせの打ち切りはグループへ SIGTERM → 猶予 1 秒 → SIGKILL（#2633 (c)）。背景の段から起こす待つ子は既定のシグナルマスクで（#2979）
- **CLI のテストのビルドは `--pane` 省略で手元の `TAKO_PANE_ID` を読まない**（#1716）。**CHANGELOG の `## [Unreleased]` は最上段の 1 つだけ**（#1593）。**変数を使う rm は `${var:?}` の形**（#2306・例外は `# tako:rm-var-ok <理由>`）。**THIRD-PARTY-LICENSES.md は CI の `licenses` ジョブが依存とのずれを落とす**（#1851・`bash scripts/third-party-licenses.sh` で作り直す）
- **MCP カタログは約 199.5 / 204.8 KB（残り約 5.3 KB・12/07 の `tako context-budget` の実測 = 163 本）**。新しいツールは足さず既存ツールの引数・応答で表す。増えたバイト数を PR に書く（`mcp_catalog_snapshot` が落とす）
- **セルフテストは FAILED の出口も成功と同じ後片付けを通る**（#2388 / #2491 / #2686 / #2704）。**非同期で着地する操作は `wait_for_app_state` ほかで状態を待ってから確かめ、Enter の直前に固定時間で待たない**（#2684 / #2689 / #1902）。出力の再描画を測る項目は `open_redraw_windows` で上限の時計を空けてから流す（#2490 / #2496）
- **セルフテスト / visual-test は本物の claude / codex / agy を起こさない**（#2726。PATH の先頭の偽物で確かめてから押す・番犬 `fake_agents_2726`）。注入した会話は差し込みの update で pin する（#2727 / #2747・`pin_chat_fixture`）
- **gh が GitHub API に届かないとき `wait-pr-checks.sh` / `merge-pr.sh` は 5 回まで試し、届かないままなら終了コード 5**（赤の 3 とは別 = #1704 / #2498）。base にだけある job がその PR で走っていなければ終了コード 6（#2883）
- **bash 3.2 は SIGCHLD を SA_RESTART なしで受ける**（#2690 / #2736 / #2740。set -e の下で子が生きている間にループの本体で書く行は EINTR で消える → `done <<<"$( … )"` へ寄せ、kill した子はすぐ wait で刈る。例外は `# tako:sigchld-ok`）
- **隔離 GUI は言語サーバを自動で起こさない**（#2048）。LSP の検証は `TAKO_LSP_AUTOSTART=1`（取得まで見るなら `TAKO_LSP_AUTO_FETCH=1` も）。visual-test の全節実行と言語サーバの節もこれが前提（#2716 / #2750・欠けたら終了コード 3）。`-32801 ContentModified` は済むのを待って問い直す（#2673）
- **PC リソース（#1992）・軽量化（#2011）**: `tako queue` は本番で稼働（#2243 / #2254）・夜間リリースの後の footprint 見張り（#2023 / #2652）。新しく作るペインの cargo は共有 jobserver の札 18 枚を全体で分け合う（#1998・`CARGO_BUILD_JOBS` は見ない・設定 `resources.jobserver`）

## 次の一手

- 開いている PR・動いている worker・未着手は上の「現在の対象」のとおり。未反映の #3056 / #3050 は次の install で入る。win が戻ったら #2959 / #2939 / #2948 の実機の確認・#2954（PR #2960 を本物の psmux で通す）・#2949。蓋が開いて tako-vd が描けるとき: PR #2987（#2969 の実経路）・#2990 の実経路（ペインに agy の `/usage` の画面を出してステータスバーの agy 欄を読む）・#2716 の再開・#1902。**本番確認待ち**は上の「現在の対象」の数え方で閉じる
- **安定版は v0.8.40 のまま**（11/08 に昇格 = PR #2777。v0.8.41〜v0.8.45 はテスト版。昇格は利用者の返答待ち・`scripts/release.sh --promote <tag>`。2 台構成 = リリースは旧 Mac・手元の Mac は `--role check` = #2252）。人待ちは `tako todo`
- 相談リスト（[提案]・自動実装しない）: #2019 / #2022 / #2307 / #2640 / #2664 / #2893 ほか。判断の正本は Issue と `tako todo`

## 現フェーズで Read すべき設計書

- 書き手と錠・待たずに起こす子・会話ログの読みを触る（#3045 / #3046 / #3061 / #3048 / #3050）: `.agent/architecture.md`「設定ファイル I/O の安全化（`tako-control::config_io`）」節・「待たずに起こす子は刈り取り係へ（境界 B8）」節・「メインスレッド非ブロック化とストール診断」節（`transcript_lines`）。remote daemon の送信の期限は `.agent/requirements.md` の FR-6.29〜FR-6.31
- Windows の platform 境界を触る（#1538 の残り）: `.agent/architecture.md`「プラットフォーム抽象（platform/）」節の境界の表 + #1538 の判定表のコメント
- usage 分析を触る（#2201〜#2206）: `.agent/plans/2026-10-usage-analytics.md`（§9 スライス・§6 プライバシー）+ FR-2.44
- Code Runner を触る（#1733 / #1734 / #1735）: `.agent/plans/2026-09-runner-settings.md`（§7 UI・§9 検出表・§10 スライス）+ `.agent/requirements.md` の FR-3.18
- IDE の対応形式・構文の塗りを触る（#1952 / #1935）: `.agent/plans/2026-10-language-coverage.md`
- PC リソース・`tako queue`・jobserver を触る（#1992 / #1998）: `.agent/plans/2026-10-resource-manager.md`（§9.7）+ FR-2.43
- LSP を触る: `.agent/plans/2026-09-lsp-s1.md`
- orchestrator の spawn / レイアウト / worker の起動の組み立てを触る（#2133 / #2473）: `.agent/orchestrator.md`
- md の置き場・予算を触る: `AGENTS.md`「起動時ロードの予算」節 + `.agent/conventions.md`「起動時ロードの予算（Issue #1139）」（数値の正本は `tako_core::context_budget`。手で書かない）
- リリースを打つ / 夜間リリースの機構を触る: `.agent/release.md`
- セルフテストの待ち条件・番犬を触る: `.agent/conventions.md`「セルフテストの待ち条件の書き方」節
