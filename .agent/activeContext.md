# Active Context

> このファイルは AI が毎ターン上書きする現在状態のスナップショット。
> 過去ログは `progress.md`、フェーズ計画は `roadmap.md` を見ること。
> 予算は **80 行以内**（`tako context-budget`）。過去ターンの実装詳細はここに書かない。

## 現在の対象（2026-12-25 朝）

- main = `7bf3e0b`（PR #3206 まで）。前回のまとめ（PR #3184）の後に 10 本（PR #3185〜#3207）着地（1 件ずつ progress.md・移送分は progress-archive.md）。夜間リリースは v0.8.50（12/25）までテスト版で両 OS そろって出た。本番の Mac は `8e29c71`（#3199 まで）が動いていて、`7bf3e0b` は 12/25 に install する。#2518 以後、install 後は GUI を再起動するだけで remote daemon も新版へ入れ替わる（手で stop / start しない）
- **12/03 から master / worker とも個人アカウント（personal）だけで動く**（大学アカウント univ は一切起動しない）。12/22 の再開から worker のモデルは Opus 5.6 / xhigh・本数は 2 本くらいまで（週の利用枠と PC のメモリ）
- **今のレーン（12/05 からの利用者の依頼「tako のバグ取りをどんどん進める」）**: scout が起票 → worker が直す流れ。いまは「書いた内容が消える・壊れる」不具合の並び（12/24 の scout の 6 件 + 直している途中の起票）で、済みは #3187 / #3190 / #3191 / #3189 / #3192 / #3200 / #3205、残りは #3208 → #3198 → #3204 → #3188。ほかに #3193・#3195・#3201・#3155（GUI が要る）・#3073（Windows の張り直し）。11/08 のレーン（Windows 版の準備 = #1538・エピック #467 ほか）の実機の残りは win の復帰待ち
- **いま動いている worker**: なし。#3195（Windows の CI で #2361 の「修正前の腕」のテストが間欠に落ちる）が直るまで、無関係な PR も赤になりうる = 落ちたジョブだけ回し直す
- **利用者の判断待ち（自動で進めない）**: 安定版への昇格（まだ v0.8.40・候補は v0.8.50）・#3145（離席中の検証で利用者の画面が点滅する。推しは画面が点くまで GUI の検証を待つ）・#2995（インライン起動の cwd）・#2985 の上流（tmux）への報告。人待ちの正本は `tako todo` で、ここにも引き継ぎにも列挙しない（#1450 B4）
- **本番確認待ちで開けてある**: #2663（`offload_prepare:Mod` が残る。12/22 19 時台の PC 全体の詰まりに集中・内訳の計測が無い）・#2666（段 2 の記録 = perf.log の「塞がりの最中のスタック」「描き終わりまで長い」を入れた。本番で次に止まったときの行を見て直し方を決める）・#2928（利用上限の自動復帰。本番で上限からの復帰を 1 回見たら閉じる）・#2533（次に起きたら audit.log の `daemon_stop_requested` / `requester` で要求元を名指す）・#2247 / #2578（利用者の実画面での確認）
- **開いている PR**: draft #2987（#2969 の実経路スクリプトの直し・蓋を開けて通す）・#2960（#2954・本物の psmux で未通過 = merge せず保留）。win 待ち: #2959 / #2939 / #2948（Refs で merge 済み・実機の確認だけ残る）・#2949（Windows のセルフテストが項目 71 の手前で止まる）・#2941。WIP で止めたもの（worktree は残してある）: #2716（次は tree-multiselect ⑦・`test/2716-full-run-tree`）。#1902 は 3 回目まで着地で開けてある
- **Windows（エピック #467）**: 実機（ssh の `win`）は 11/17 から offline（人待ちは `tako todo`）。前からの実機待ち: #2433（UAC の同意）・#1886（win の claude が古い）・#937・#842。CI は両 OS で緑が既定。win を使う worker の指示には「偽の claude を絶対パスで PATH の先頭・各ペインで `where.exe claude` を確かめる・autorename off」を書く（本物の claude が起きた経路が 3 つある・#2954）
- **検証用 GUI は常設の仮想ディスプレイ `tako-vd` へ出す**（#1141 / #1150 / #1160）。検証スクリプトは `. scripts/lib/isolated-gui.sh` の 1 実装で立てる（#1490）。窓の位置・寸法は `TAKO_WINDOW_BOUNDS` / `tako window move|resize`（**AX 禁止** = #1442）。`stop_isolated_gui` はペインのプロセスの終了まで待って返す（#2588）。ペインの zsh は既定で砂場の ZDOTDIR（#2627・opt-in は `TAKO_ISO_USER_RC=1` + `# tako:user-rc-ok <理由>`）
- **検証スクリプトの修正前の対照は /Applications の本体を使わない**（この木のビルド + `TAKO_<N>_LEGACY=1`・使うなら版の門 `scripts/lib/before-arm.sh`・#2997 / #2999）。偽 Messages API のカード判定は共通の口 `fake_api_card_shape_ok`（#2986）。`projects mcp` を呼ぶ腕は砂場の HOME・CLAUDE_CONFIG_DIR・CODEX_HOME で起こす（#3000 / #3005）
- **ビルドした CLI は `env -u TAKO_SOCKET -u TAKO_PANE_ID TAKO_ISOLATED=1 TAKO_DATA_DIR=<短い一時 dir>` で叩く**（作業シェルは本番 GUI の socket を継承している）。status 読みは `/Applications/tako.app/Contents/MacOS/tako`（PATH 先頭の `target` が stale なことがある）
- **重い処理（cargo build / test / clippy・build-app.sh）は `tako queue <コマンド>` を通す**（#1994。同時数・空きメモリ・メモリ圧で割り当てる）。負荷を生成して再現しない（注入で再現する）
- **書いたシェルは macOS 同梱の bash 3.2 で通す**（空配列は `${arr[@]+"${arr[@]}"}`・`$( … )` の中の case の腕は `(` で開く = #2996。番犬がリポジトリ全体の `.sh` を走査する = #1499 / #1518）。SIGCHLD は SA_RESTART なしで届くので、子が生きている間にループの本体で書く行は EINTR で消える → `done <<<"$( … )"` へ寄せ、kill した子はすぐ wait で刈る（#2690 / #2736 / #2740・例外は `# tako:sigchld-ok`）
- 作業は**専用 worktree**・main 直 push はしない（docs も PR 経由）。**PR では `progress.md` / `activeContext.md` を触らない**（並列の PR が毎回そこで衝突するため。PR 本文の末尾に「progress 用」1〜3 行を書き、master がまとめて 1 本の PR にする）。merge は `scripts/wait-pr-checks.sh` → `scripts/merge-pr.sh`（docs / .agent だけの PR は Rust の CI が skip = #2084）

## 直近の観点

- **SSH 先のファイルの保存**（#3189 / #3191 / #3200 / #3205）: GUI の保存（⌘S・見出しのボタン）は `save_preview_from_gui` の 1 本。どの SSH 先へ書くかは、いま映しているファイルのパスから `settle_remote_origin` で決め直す（ペインに付けた印を持ち越さない）。書き戻しの途中に入った 2 回目の保存は中身と宛先を持って待ち、閉じても捨てない（`remote_push_again` に触れる関数は番犬 `issue3205_remote_origin_carryover_watchdog` の表だけ）。退避の後始末は `PushTicket::save` の 1 か所。再起動で復元したプレビューの保存が SSH 先へ届かない #3208 は残っている
- **受け入れの監督と tiny_http の写し**（#3060 / #3067 / #3079 / #3098 / #3101 / #3125 / #3147 / #3162 / #3171）: remote daemon と GUI 内蔵の MCP HTTP は `remote_accept::AcceptSupervisor` に載り、accept の誤り・受け入れのスレッドの panic では同じソケットで張り直す（諦めた後も `revive`）。古い `Server` は呼び手のスレッドで drop しない（`release_retired_detached`）。`vendor/tiny_http/` は写しで、`[patch.crates-io]` で当てている（捨て読み 8 KiB・`TaskPool::spawn`）。daemon は受信の期限も持つ（#3068）。`Transfer-Encoding` 付きの要求は入口で断る（#3110）。**macOS では fd の走査と fd を閉じるのが重なるとソケットが壊れる**ので、待ち受け・接続の fd を閉じる口は走査（札 `hold_listeners_open`）が終わるのを待つ（番犬 `issue3147_listener_fd_watchdog`・fd が 2 本以上になる所の表は `.agent/architecture.md`）
- **MCP / CLI の引数**: null は「渡していない」（小道具 `arg` の 1 か所・#3072）。相対パスは呼び出し元ペインの cwd で解く（`path_in_request_pane` / `path_in_base_pane`・GUI のプロセスの cwd で解かない・#3076 / #3084）。保存の失敗は「設定の保存に失敗」で断り、断ったら画面もメモリも変えない（#3108 / #3112）
- **スラッシュコマンドの窓**（#3085〜#3088）: 人が開いた窓は `choice_dialog.kind = command_window`。窓の間は Escape だけ通し、送信は断る。入力欄の行選びは `tako_core::screen::find_prompt_row`、送達確認の Enter の再送は Enter の前に控えた入力欄の形だけで決める
- **git の出力は `git_command` の `-c` で形を固定して読む**（引用のパス #3119・利用者の設定 #3139）。**期限・間隔は壁時計か `tako_core::monotonic::Stamp` で測る**（スリープ中に進まない時計だけで 24 時間・セッションの区切りを待たない・#3106 / #3107）
- **tako mod**: 引き継ぎ・残量の警告は `ctx_usage::judge`（モデルの窓と自動圧縮の窓の割合の大きいほう・#3144）。画面の ctx% との突き合わせは近いほうの窓で比べ（`compare_screen`・#3164）、圧縮の後・次の応答の前は圧縮前の使用量を使わない（#3168）。帯の並びは Claude Code 2.1.323 から `AbovePromptList` のフックで最後へ回す（#3151）。夜間の mod の検査の不合格は `tako todo` の 1 件へ載る（#3154・`scripts/lib/nightly_todo.py`）
- **ファイルの書き手は共通の口を通す**（#3045 / #3046 / #3061）: claude / codex / agy の設定ファイル（事前信頼・Bypass の事前承認）は `config_io::update_agent_config`、MCP の登録は入口 `update_mcp_config_with`、tako のデータファイル（settings / layout / recent / remote/shortcuts）は `config_io::write_data_file`（固有の tmp 名 + sync_all）+ 読み変え書きの錠 `lock_data_file`、settings の変更は `settings::mutate` / `try_mutate`。直書き（`fs::write` / `File::create` / `OpenOptions`）は番犬 `issue3045_agent_config_write_watchdog` / `issue3046_data_file_writer_watchdog` が名指す
- **本人だけが読むべきファイル（トークン・QR・control.json ほか）は境界 B32 `platform::private_file`**（#1632 / #2581）。台帳 / projects.yaml / accounts.yaml の変更は `try_mutate_typed`（Err なら書かない・#2569）
- **会話ログ（claude / codex / agy の transcript）の読みは `transcript_lines` を通す**（UTF-8 でない行で打ち切らない・#3050）。末尾だけ要る読みは `transcript_tail::read_tail`（全行の読みとバイト一致・#3042）。番犬 `issue3050_transcript_line_read_watchdog` / `issue3042_transcript_tail_read_watchdog`
- **remote daemon の応答は送信の期限で見切る**: `/ws` は購読キューの上限 16 通 + 書き込みの期限 30 秒（FR-6.29・#3047）、それ以外の HTTP 応答は送り口 `remote_http_send`（FR-6.31・#3056）。スマホの添付は CLI / MCP と同じ `tako_core::uploads::stage_bytes`（FR-6.30・#3055）。断っても痕跡を残さない（`OwnedDaemonFiles`・#2781）・起動門は待ち受けの前（`remote_backend_gate::check`・#2771）・接続元が表で引けなければ `/usr/bin/nettop` へ落とす（#3010）
- **ネットからの取得（インストーラー・言語サーバ・update の zip）は `tako_control::download_limits` の「接続 + 無通信 60 秒」を通す**（応答の頭からの通しの上限で切らない・#3033 / #3023）
- **長生きするプロセス（GUI・remote daemon・待ちの長い queue の包み）は外部コマンドを素の名前で起こし続けない**（`exe::find_in_process_path` / `resolve_for_spawn` / `pin_before_wait`・#2513 / #2519 / #2538）。**待たずに起こす子は `os_integration::spawn_reaped`**（刈り取り係 `probe::reap_in_background` でゾンビを残さない・#3048・番犬 `issue3048_spawn_reap_watchdog`）
- **dispatch の同期の腕は外部プロセス・ディスクの走査・YAML の読み書きを UI スレッドで待たない**（#2646 / #2956 / #2961。新しい腕は `prepare_offload` → `OffloadJob` の background で答える。12/05〜12/06 に update（#3018 / #3023）・orchestrator self / config（#3017 / #3028）・scroll（#3027）・remote_messages（#3032）・残骸の掃除 / 移行 / logs（#3029）・SSH 先のプレビュー保存（#3026）も寄せた。番犬 `issue2956_setup_dispatch_offload_watchdog` / `issue2646_orchestrator_offload_watchdog`）。外部 CLI の問い合わせは上限つきの門番 `agent_probe::output_with_timeout`（孫まで止める・#2942 / #2951）
- respond は固定の待ちを `OffloadJob::OrchestratorRespond`（#2639）・close は記録の段 `CloseRecord`（#2657）・tako mod は 準備（UI）→ 続き（background）→ 着地（UI）（#2663）。remote の開始・停止・状態は `OffloadJob::RemoteStart` / `RemoteStop` / `RemoteStatus`（#1555 / #2630）。起動・入れ替えの途中は印 `<state_dir>/tako-remote.starting`（#2608 / #2613）
- **2 秒 tick の判定（metrics / queued / handoff / limit / net）が読むペインの画面は背景で採る**（#2647・番犬 `issue2647_periodic_prep_offload_watchdog`）
- **perf.log の UI ストールの分類は遅延の間（期限 → 記録）だけを見る**（#2665・型 `StallCause`）。画面再構成の begin / end は境界 B33 `platform::display_reconfig` で記録し（#2666 段 1）、その近くで 0.5 秒以上固まったら主スレッドのスタックを境界 B40 `platform::main_stack` で写して関数名を残す（段 2）。**製品に残す注入の口は `tako_core::paths::is_verification_process()` の門の内側で env を読む**（本番の GUI では効かない）
- **隔離中（`TAKO_ISOLATED`）・検証プロセスは機械全体へ触らない**: remote の serve・後始末・brew 導入・QR のビューアは門 `remote_isolated_serve::check` / `allows_op`（#2619 / #2624）、Windows のレジストリの Path は `user_path::skip_for_verification`（#2959）、`tako update apply` / `apply-zip` / `repair` は `update_checker::machine_gate`（差し替え先・brew が一時 dir の外なら断る・#3036）
- **初回起動はボタン → `tako setup` → 対話 → master**（#2879）。アンインストールの前の片付けは `tako setup undo`（データは残す・#2788）。Windows の導入代行は claude / codex / agy とも公式の install.ps1（#2790 / #2791 / #2822）、任意依存は winget（#2809）。`CODEX_HOME` の解決は `codex_session::codex_home` の 1 本（#2798）
- **Windows の CI は警告 0 件のゲート（`scripts/warning-gate.sh`・#2846）・別ジョブ `windows-clippy`（#2862）・setup とインストーラーの一巡（#2770）・全数のテストの別ジョブ `windows-tests`（#3134）を持つ**（手元は `scripts/check-windows.sh`）。修飾キーは `keys::platform_modifier_active`（#1601 / #2844）を通し、OS 差は platform 境界へ寄せる（番犬 `platform_parity`）
- **器のサーバーは `exit-empty off`**（#2741）。器のペインのシェルは GUI 自身の段 `__tako-container-exec` を通る（#2367）。閉じるときは attach クライアントを先に帰してから PTY を閉じる（器 #2625・器なしの `tako tmux open` #2634）。pane-died のフックは文脈のペインが死んでいるときだけ書き出し・kill-pane（門 `#{pane_dead}`・#3002）、tmux が捨てた pane-died は tako が 10 秒の猶予の後に同じ手順で回収する（`reap_missed_pane_died_at`・#2985）
- **tako-app のペイン spawn は backend の入口 `wrap_spawn_for_pane` / `reserve_for_pane` を通る**（#885）。同じ器の名前が layout.json で重なったら 2 本目以降は新しい器で起こす（#2486）
- **worker の起動は spawn / 復元 / sessions resume / 突然死の復旧のすべてが `build_worker_cmd_in` の 1 実装**（#2473 / #2470）。突然死の復旧案内は `tako orchestrator resume <worker_id>`
- **worker の MCP は既定で tako だけ（#2412・codex は #2418）**。要る MCP は `tako orchestrator projects mcp <key> add <名前>` でプロジェクト単位に足す。tako が起こす claude（master / solo / worker）には起動の行で tako の MCP の `--mcp-config` を渡す（アカウントの設定 dir に登録が無くても 0 本にならない・#2912）
- **メモリ逼迫（warn / critical）の間は spawn / run / 復元が起動待ち（#2413）**。今すぐ起こすのは `tako queue start <ペイン>`。swap は使用の量ではなく直近 120 秒の増加で止める（理由 `swap_growth`・#3015）。待っているペインには理由・順番の帯が出て、起動コマンドを打ち終えるまで人の入力を流さない（#2425）
- **`TAKO_ISOLATED=1` で置き場（`TAKO_DATA_DIR` / `TAKO_DISCOVERY_DIR`）の指定が無い CLI / MCP ブリッジ / daemon は本番へ繋がず日英で断る**（#2531・`tako queue` だけ例外。手元の処理も本番の data dir を使わず断る = #2694）。`scripts/lib/*.sh` のヘルパの中で tako CLI を起こすときは `iso_cli` を通す（#2598・例外は `# tako:prod-ok <理由>`）。検証用の設定置き場を作るのは `ensure_verification_agent_home()` だけ（#2685）
- **GUI（#2570）と remote daemon（#2582）は起動の最初にペインの env（`tako_core::host_env::STRIP`）を外す**。daemon を起こす引数は `remote::SERVE_ARGS` を使い直書きしない
- **テストが env を書き換えるなら `run_alone!` の子の中で**（#2520 / #2525）。テストの使い捨ての置き場は `ScratchDir`（#2555 / #2561）。cargo が作った実行ファイルをテストの時計の内側で初めて起こさない（`fake_exec::warm_binary`・#2228）。実シェルに読ませるファイルはテストごとの置き場へ書く（#2659）。**CI の `macos-checks` のスクリプトから、全数に含まれる `cargo test` を回さない**（#3131）。PTY で走らせる節は終了コードも確かめる（時間切れ 124 を PASS にしない・#3132）。番犬は `main.rs` や呼び出しグラフを 1 回だけ組む（#3129 / #3130）
- **英語表示の断りは日英へ寄せている途中（#2365）**。理由は型で持ち、利用者へ返す口は表示言語（`text_in`・CLI は `cli_lang()`）、persist.log / audit.log / stderr の診断は日本語のまま。済みと残りの正本は PR #2748 本文の表と #2365 の最新のコメント
- **`SHELL` が空・未設定のときのログインシェルの既定は `exe::fallback_login_shell()`**（#2583）。setup の PATH はそのシェルのログインが実際に読む 1 つへ書く（#2592 / #2603 / #2602）。ログインシェルの問い合わせの打ち切りはグループへ SIGTERM → 猶予 1 秒 → SIGKILL（#2633 (c)）。背景の段から起こす待つ子は既定のシグナルマスクで（#2979）
- **CLI のテストのビルドは `--pane` 省略で手元の `TAKO_PANE_ID` を読まない**（#1716）。**CHANGELOG の `## [Unreleased]` は最上段の 1 つだけ**（#1593）。**変数を使う rm は `${var:?}` の形**（#2306・例外は `# tako:rm-var-ok <理由>`）。**THIRD-PARTY-LICENSES.md は CI の `licenses` ジョブが依存とのずれを落とす**（#1851・`bash scripts/third-party-licenses.sh` で作り直す）
- **MCP カタログは約 200.2 / 204.8 KB（残り約 4.6 KB・12/23 の `tako context-budget` の実測 = 163 本）**。新しいツールは足さず既存ツールの引数・応答で表す。増えたバイト数を PR に書く（`mcp_catalog_snapshot` が落とす）
- **セルフテストは FAILED の出口も成功と同じ後片付けを通る**（#2388 / #2491 / #2686 / #2704）。**非同期で着地する操作は `wait_for_app_state` ほかで状態を待ってから確かめ、Enter の直前に固定時間で待たない**（#2684 / #2689 / #1902）。出力の再描画を測る項目は `open_redraw_windows` で上限の時計を空けてから流す（#2490 / #2496）
- **セルフテスト / visual-test は本物の claude / codex / agy を起こさない**（#2726。PATH の先頭の偽物で確かめてから押す・番犬 `fake_agents_2726`）。注入した会話は差し込みの update で pin する（#2727 / #2747・`pin_chat_fixture`）
- **gh が GitHub API に届かないとき `wait-pr-checks.sh` / `merge-pr.sh` は 5 回まで試し、届かないままなら終了コード 5**（赤の 3 とは別 = #1704 / #2498）。base にだけある job がその PR で走っていなければ終了コード 6（#2883）
- **隔離 GUI は言語サーバを自動で起こさない**（#2048）。LSP の検証は `TAKO_LSP_AUTOSTART=1`（取得まで見るなら `TAKO_LSP_AUTO_FETCH=1` も）。visual-test の全節実行と言語サーバの節もこれが前提（#2716 / #2750・欠けたら終了コード 3）。`-32801 ContentModified` は済むのを待って問い直す（#2673）
- **PC リソース（#1992）・軽量化（#2011）**: `tako queue` は本番で稼働（#2243 / #2254）・夜間リリースの後の footprint 見張り（#2023 / #2652）。新しく作るペインの cargo は共有 jobserver の札 18 枚を全体で分け合う（#1998・`CARGO_BUILD_JOBS` は見ない・設定 `resources.jobserver`）

## 次の一手

- #3208 → #3198 → #3204 → #3188 の順に 1 件ずつ worker へ（同じファイルに触るので直列）。その後の候補は #3195・#3193・#3073、夜間の footprint の見張りが `tako queue` の順番待ちの上限 40 分で測れない晩がある件（直すかは未判断）。蓋が開いて tako-vd が描けるとき: PR #2987・#3155・#2990 の実経路（agy の `/usage`）・#2716 の再開・#1902。win が戻ったら #2959 / #2939 / #2948 の実機の確認・#2954（PR #2960 を本物の psmux で通す）・#2949
- **安定版は v0.8.40 のまま**（11/08 に昇格 = PR #2777。昇格は利用者の返答待ち・`scripts/release.sh --promote <tag>`。昇格の前に docs を作り直しているサイト側の master へ知らせる）。2 台構成 = リリースは旧 Mac・手元の Mac は `--role check`（#2252）。**夜間のビルド中（5:00 ごろ）に main を進めるとその夜の版が出ない**。相談リスト（[提案]・自動実装しない）は #2019 / #2022 / #2307 / #2640 / #2664 / #2893 ほか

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
