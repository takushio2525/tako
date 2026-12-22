# tako オーケストレーター機能

tako に内蔵されたマスターオーケストレーター機能。複数プロジェクトの作業を
子 worker に委任し、監視・管理する。外部スクリプト依存ゼロ。
worker のエージェント CLI は **claude（既定）/ codex / agy** から選べる（Issue #120）。
master / solo のエージェント CLI も **claude（既定）/ codex** から選べる（Issue #127。
agy は master 非対応 = worker のみ）。

## オーケストレーション不要なら `tako solo`

worker への分担が要らず、AI と 1 対 1 で直接作業したいだけなら `tako solo` を使う。
master と違い**オーケストレーション（worker spawn / sub-agent / Workflow）を禁止**し、
solo セッション自身がファイル編集・テスト・コミットを直接行う。エコ運用（既定
`effort=high`。master の `max` より低い）で Pro プランでも使いやすい。

```bash
tako solo            # default プロファイル、role=solo
tako solo -fast      # "fast" プロファイル（solo-profiles/fast.yaml）、role=solo:fast
tako solo docs       # 旧形式サフィックス、role=solo:docs
```

- プロファイル引数パターンは master と同一（`-<名前>` = プロファイル、引数なし = default、
  裸の語 = 後方互換サフィックス）。設定は `~/Library/Application Support/tako/orchestrator/solo-profiles/`
- `projects.yaml` は master と共有。solo は `tako_orchestrator_projects` でプロジェクトの
  作業ディレクトリを引き、`cd` して直接作業する（「demo の README 直して」で通る）
- 「最近やってること」は起動時にロードせず、必要なとき各プロジェクトで `git log` を見る
- タブ名は**役割名（`solo` / `solo-<名前>`）にしない**（#2127 / FR-2.12.15）。起動で
  **作業フォルダのリポジトリ名**（リポジトリの外ならフォルダ名。HOME で立てたら触らない）を
  自動名で付け、以後は solo が作業内容で `tako_rename_tab(source: "auto")` を呼んで付け直す。
  `--tab` の新しいタブはプロファイルの `cwd`、無ければそのフォルダで開く（master と同じ 1 実装
  `master_launch::new_tab_cwd`。#2989）。ユーザーが手で付けた名前は上書きしない

## 前提条件

- tako がインストール済み（`tako` CLI が PATH に通っている）
- `claude` CLI がインストール済み（`claude --version` で確認）
- tako MCP が登録済み（`tako setup-mcp` で自動登録）。tako が起こす claude の master / solo / worker は
  登録が無くても起動の行で tako の MCP を受け取る（#2912。下の「アカウント」）。登録が効くのは人が手で開いた claude
- codex master / worker・agy worker を使う場合はそれぞれの CLI（`codex` / `agy`）がインストール済みであること（任意）

## セットアップ

```bash
# 1. MCP 登録（初回のみ）
tako setup-mcp

# 2. master 起動（初回は自動で設定ディレクトリとテンプレートを生成）
tako master
```

初回起動時に `~/Library/Application Support/tako/orchestrator/` が作成され、
空の `projects.yaml` が配置される。

## projects.yaml

プロジェクトの定義ファイル。配置場所:
`~/Library/Application Support/tako/orchestrator/projects.yaml`

```yaml
version: 2
projects:
  webapp:
    cwd: ~/Documents/webapp
    description: Web アプリケーション
    mcp_servers:
    - playwright
  api-server:
    cwd: ~/Documents/api-server
    description: REST API サーバー
  docs:
    cwd: ~/Documents/docs-site
    description: ドキュメントサイト
```

- `cwd`: 作業ディレクトリ（`~` は `$HOME` に展開される）
- `description`: 説明（任意）
- `mcp_servers`: このプロジェクトの claude worker へ持ち込む **user scope の MCP サーバー名**
  （#2412。下の「worker の MCP」）。省略 = tako の MCP だけ。`*` = user scope を全部持ち込む
- `version`: 形式の世代（#916 の移行が使う。手で書かない）

### CLI でプロジェクトを管理する

```bash
# 一覧
tako orchestrator projects list

# 追加
tako orchestrator projects add --key webapp --cwd ~/Documents/webapp --description "Web アプリ"

# 削除
tako orchestrator projects remove --key webapp

# worker へ持ち込む MCP を見る / 足す / 外す（#2412）
tako orchestrator projects mcp webapp
tako orchestrator projects mcp webapp add playwright
tako orchestrator projects mcp webapp remove playwright
```

### worker の MCP（user scope を持ち込まない。Issue #2412）

tako が起こす **claude の worker**（spawn / run / git resolve / 会話を保った再起動 / 再起動をまたぐ復元）は、
既定で **tako の MCP だけ**を持って起動する。claude は起動のたびに user scope
（`<config dir>/.claude.json` の `mcpServers`）の MCP サーバーをすべて起こし、`npx` / `uvx` 経由で
1 本あたり 12〜15 プロセス・約 400 MB を食う（2026-10-25 にこれでメモリが尽きて PC が落ちた）。

- **仕組み**: 起動コマンドに `--settings <data_dir>/worker-mcp/deny-<hash>.json` を付け、
  その `deniedMcpServers` に止める user scope の名前を並べる（判断は `worker_mcp::prepare` の 1 実装）。
  止める名前は**知っている config dir 全部**（起動するアカウント・tako の既定・accounts.yaml の全アカウント）
  の user scope の和から、tako のブリッジ・`mcp_servers`・プロジェクト側と同名のものを除いたもの
- **今までどおり立つもの**: そのリポジトリの `.mcp.json`（cwd と祖先）・local scope
  （`claude mcp add --scope local`。git の根を鍵に引かれる）・plugin・claude.ai のコネクタ。
  **user scope と同名の `.mcp.json` / local scope は止めない**（deny は名前で効くのでプロジェクト側まで止まる。
  同名なら claude はプロジェクト側を採るので user 側は元々立たない）
- **足す**: `tako orchestrator projects mcp <key> add <名前>`（MCP は `tako_orchestrator_projects` の
  `action: mcp_add` + `servers`）。user scope にもプロジェクトの `.mcp.json` にも無い名前は足すが警告が出る
- **spawn の応答の `mcp`**: `mode`（`tako_only` / `keep_all` / `overridden` / `unrestricted` / `legacy` /
  `not_supported`）・`denied` / `kept` / `missing` / `shadowed`・`settings_file`。絞り込みが効かないとき
  （プロファイルの `worker_agents.claude.args` に `--settings` がある = claude は後ろの `--settings` だけを読む /
  設定ファイルを書けない）は `warnings` の `kind: worker_mcp` と persist.log に理由が出る（起動は止めない）
- **移行（#916）**: projects.yaml v1 → v2 で、直近 30 日の会話（`<config dir>/projects/<cwd のスラグ>/*.jsonl`）
  で呼ばれた `mcp__<server>__*` のうち user scope のものを、そのプロジェクトの `mcp_servers` へ写す。
  写すのは名前だけで本文は残さない。元のファイルは `projects.yaml.pre-v1.bak`
- **対象外**: master / solo のセッション・人が手で開く claude。agy の worker は
  能力マトリクス `worker_mcp_scope`（agy = unsupported。起動ごとの手段が CLI に無い = 1.5.3 の
  `--settings` は settings.json のキーだけを受け、MCP は別ファイルの `mcp_config.json`。#2831）
- A/B は `TAKO_2412_LEGACY=1`（user scope を全部持ち込む #2412 前の起動。codex も戻る）

#### tako の MCP は起動の行で渡す（Issue #2912）

claude の master / solo / worker は、tako の MCP を**その claude の設定 dir の登録に頼らず**、起動の行で受け取る:
`--mcp-config=<data_dir>/worker-mcp/tako-<hash>.json`（中身は tako のブリッジ 1 つ。`tako setup-mcp` の登録と
同じ形で、`env` は書かず claude の env = ペインごとの `TAKO_*` を継ぐ）。#2912 の前は登録だけに頼っていたので、
アカウント（下の「アカウント」）の設定 dir に登録が無いと、そのアカウントで起こした claude から tako のツールが 0 本だった。

- **対象**: worker の spawn / run / git resolve / 会話を保った再起動 / 再起動をまたぐ復元（断片は `agent::worker_mcp_args` の
  1 実装）と、`tako master` / `tako solo` / 引き継ぎの後任 / スマホからの master 起動 / 会話の再開
  （`build_master_cmd_with_plan_in_typed`）。codex は #986 の `-c` の一時注入のまま、agy は手段が無いので登録のまま
- **実測**（claude 2.1.323・一時の `CLAUDE_CONFIG_DIR` + 偽 Messages API + 起動を記録する偽 MCP）:
  同じ名前の `tako` が user scope / local scope / `.mcp.json` にあっても `--mcp-config` 側だけが起きる（二重にならない）。
  `--settings` の `deniedMcpServers`（#2412）はそのまま効く。`--strict-mcp-config` は `.mcp.json` と local scope まで
  止めるので**使わない**。`--mcp-config` は値を何個でも取るので**`=` で 1 語**にする（離すと後ろの語まで設定として読む）
- **書けたときだけ付ける**: ファイルが無い `--mcp-config` は claude ごと起動しない。worker は書けなければ外して
  `warnings`（`McpLaunchUnwritable`）、master / solo は persist.log へ理由を残し、どちらも登録に頼る形で起動する。
  会話の再開は下見では書かず `materialize` で書く。spawn の応答の `mcp.tako_config_file` に渡したファイルが載る
- A/B は `TAKO_2912_LEGACY=1`（起動の行で渡さない = #2912 前）。番犬は `issue2912_claude_launch_mcp_watchdog`、
  実経路は `scripts/test-account-mcp-2912.sh`

#### 再開（resume）の worker（Issue #2447）

再起動をまたいだ復元（GUI を起こし直す・PC の再起動 = `codex resume <id>` / `claude --resume <id>`）と
カタログの再開（`tako sessions resume` / 会話を保った再起動のカタログ経路）も、**spawn と同じ判断・同じ組み立て**で
MCP の断片を載せる。#2447 の前は復元だけがカタログのメタで組まれ、GUI を起こし直すたびに絞り込みと
codex の tako の MCP の一時注入（#986）が外れていた（実測: 隔離 GUI で spawn の断片 9〜13 個 → 復元 0 個）。

- **1 実装**: 判断は `worker_mcp::prepare_for_resume`（spawn と同じ `prepare`。持ち込むのはプロジェクトの
  `mcp_servers`、cwd は会話の作業 dir → 無ければプロジェクトの cwd）、断片は `agent::worker_mcp_args`
  （spawn の `build_worker_cmd_in` も同じ関数）。#2473 からは MCP の断片も含めて起動コマンド全体を
  下の「起動の引数」の 1 実装が組む。`sessions::resume_worker_mcp` + `resume_mcp_args` は、そこを通らない
  再開（agy・組めなかったとき・`TAKO_2473_LEGACY=1`）の断片だけを受け持つ
- **読む設定の置き場は会話の記録がある場所**: claude = 会話の config dir、codex = rollout を探した
  `CODEX_HOME`（resume が実際に開くのもそこ）。#2473 からは spawn と同じくプロファイルの env 計画を組み、
  その置き場だけを会話の所在へ寄せる（`pin_config_dir` / `pin_codex_home`。食い違ったら warnings）
- **位置**: codex は `codex resume -c … <id>`（`resume` の後。0.154.0 の `--help` で `-c` を受ける）、
  claude は `--resume` の前。worker 以外（master / solo / 役割の無いペイン）には足さない
- **設定ファイル**: GUI の復元はその場で打つので spawn と同じく書いてから使い（書けなければカタログのメタの形で
  起動して persist.log へ `[restore] pane=N worker …`）、カタログの再開は下見では書かない（実行時の materialize）
- **突然死の復旧案内（#2470）**: worker_status の `resume_command` は `tako orchestrator resume <worker_id>` の
  1 行だけを返し、同じ判断・同じ断片は**打った時点で**載せる（状態照会のたびに user scope の `.claude.json`
  （数百 KB）を読まない）。下の「`tako orchestrator resume`」
- A/B は `TAKO_2447_LEGACY=1`（復元とカタログの再開に断片を載せない = #2447 前）。実経路の測り方は
  `scripts/test-resume-worker-mcp-2447.sh`（隔離 GUI + 実物の codex + 偽 claude）

#### 再開（resume）の worker の起動の引数（Issue #2473）

worker の再開は、**再起動をまたぐ GUI の復元**（器が死んで `claude … --resume <id>` / `codex resume … <id>` で
起こし直す）・`tako sessions resume`・会話を保った再起動のどれでも、spawn と**同じ関数**で起動の引数を組む:
`resume_launch::worker_resume_launch` → `build_worker_cmd_in`（spawn と同じ関数に `WorkerLaunch::resume` = 会話 ID を
渡し、書式は中で `agent_resume::resume_spec` から引く）。#2473 の前は GUI の復元だけがカタログのメタで組まれ、
再起動のたびに `--permission-mode auto`（プロファイルの `worker_agents.<agent>.args`）・`--remote-control`・
プロファイルの env・codex の `--model` / `-c model_reasoning_effort=` / args が落ち、claude の `--model` は
`claude agents` が報告した実モデルへ化けていた（隔離 GUI + 偽 claude / 偽 codex の実測）。

- **材料は spawn と同じ**: 起動した master のプロファイル（ペインの `spawned_by` を辿った master の role。
  GUI の復元は layout が保つ role / spawned_by から `resume_launch::restore_hints` で引く）・env 計画
  （プロファイルの env + worker のアカウント）・model / effort は **worker レジストリの spawn の記録**
  （`recorded_worker_launch`。記録があれば `None` も spawn の決めた値 = `--model` を付けずに CLI の既定へ委ねた。
  カタログの model は実モデルで上書きされるので、記録が無いときだけカタログへ落ちる）
- **許可の扱いは spawn と同じ判断**: `--permission-mode auto` はプロファイルの args から付き、許可スキップ
  （`--dangerously-skip-permissions` / `--dangerously-bypass-approvals-and-sandbox`）はプロファイルが opt-in した
  ときだけ spawn と同じく付く（本番の worker のプロファイルは opt-in していない）
- **対象の系統**: 能力マトリクス `resume_launch_args`（claude = supported、codex = worker だけ。agy はカタログのメタ）。
  codex の master / solo の再開は今もカタログのメタだけ
- **組めないとき**: GUI の復元はカタログのメタの形で会話を戻し、理由を persist.log の `[restore] pane=N worker …` へ
- A/B は `TAKO_2473_LEGACY=1`（GUI の復元と codex の worker の再開をカタログのメタで組む = #2473 前。claude の
  `tako sessions resume` / 会話を保った再起動は #1967 のまま）。番犬は `issue2473_resume_launch_args_watchdog`、
  実経路は `scripts/test-resume-launch-args-2473.sh`（隔離 GUI + 偽 claude / 偽 codex。腕 new / plain / legacy）

#### codex の worker（Issue #2418）

**codex の worker**（spawn / run / git resolve / 再起動をまたぐ復元）も同じ判断（`worker_mcp::plan` = 同じ `mcp_servers`）で
tako の MCP だけを持って起動する。違うのは読む場所と渡し方だけ（実測は codex-cli 0.154.0・一時の
`CODEX_HOME` + 偽 Responses API `scripts/lib/fake-responses-api.mjs` + 起動を記録する偽 MCP）。

- **user 設定**: `$CODEX_HOME/config.toml` の `[mcp_servers.*]`（インライン表・根の点つきキーも読む）。
  `CODEX_HOME` はプロファイル / アカウントの `env:` の export → 明示の unset なら `~/.codex` → tako の
  環境変数 → `~/.codex`（`worker_mcp::codex_home_for`）
- **仕組み**: 起動コマンドの tako の MCP の一時注入（#986）の後・プロファイルの args の前に、止める名前ごとに
  `-c 'mcp_servers.<名>.enabled=false'` と**目印** `-c 'mcp_servers.<名>.command=tako-disabled'`
  （http の server は `url=http://127.0.0.1:9/tako-disabled`）を付ける（組み立ては `worker_mcp::codex_off_args`）。
  止めた server の子プロセスは立たない（`ps` の子孫で実測）
- **目印を付ける理由**: config.toml に無い名前を `enabled=false` だけで渡すと、codex は `invalid transport` で
  **起動しない**（実測）。tako が読んだ config.toml と worker のシェルが読むもの（rc や direnv が `CODEX_HOME` を
  差し替える）がずれても worker を落とさないよう、それだけで成り立つ項目にする。止めた項目なので目印は走らない。
  **種類は読んだ transport に合わせる**（url の server に `command` を足すと起動しない = 実測）。
  値に引用符を使わない（TOML として読めない値は codex がそのまま文字列にする。PowerShell 7.3 前の
  native 引数で `"` が落ちても同じ値）
- **プロジェクト側と同名は止めない**: codex が読むプロジェクトの設定は、cwd から git の根まで
  （git が無ければ cwd だけ）の**信頼済み**フォルダの `.codex/config.toml`（実測）。同名ならプロジェクト側の
  定義が勝つが、`enabled=false` はプロジェクト側まで止める（実測）。tako は信頼を見ずに広めに数える
  （損をするのは同名の user 側を止め損ねるだけ）。祖先を無制限には辿らない（ホームの `~/.codex/config.toml` =
  user 設定そのものを拾って何も止めなくなる）。応答では `shadowed`
- **止められない名前**: `-c` のキーは `.` で区切られ引用符も効かない（実測）ので、名前に `.` や空白などを
  含む server は止めずに持ち込み、`warnings` で知らせる（通すのは `codex mcp add` が許す英数字・`-`・`_`・`:`・`@`・`/`。
  `.` は許されるがキーの区切りになる。手書きの config.toml の Unicode の英数字も通る = いずれも実測）
- **config.toml が壊れている**: codex 自身が起動しない。tako は何も足さず `mode: unrestricted` と警告
- **spawn の応答の `mcp`**: claude と同じ形に `config_file`（読んだ config.toml）が付く。
  `tako orchestrator projects mcp <key>` の応答は codex の設定がある機でだけ `codex_plan` を持ち、CLI は
  「codex の worker で止める」の行を出す
- **再起動をまたぐ復元**: `codex resume <id>` にも同じ断片が載る（#2447。上の「再開（resume）の worker」）。
  #2473 からは model / effort / 承認の引数 / プロファイルの args と env も spawn と同じ関数で `codex resume` の後ろへ
  並ぶ（上の「再開（resume）の worker の起動の引数」。能力マトリクス `resume_launch_args` の codex = worker だけ）
- **対象外**: 移行（#916）の実績は claude の会話だけを数える（codex の rollout は読まない）
- A/B は `TAKO_2418_LEGACY=1`（codex だけ #2418 前 = user 設定を全部持ち込む）

## プロファイルと設定の優先順位（Issue #27 で明文化）

master / worker の起動設定（モデル・effort・worker ポリシー）の**唯一の正は
`profiles/*.yaml`**（`~/Library/Application Support/tako/orchestrator/profiles/`）。

```yaml
# profiles/default.yaml の例
# model 未指定 = claude CLI の既定モデルで起動する（プラン非依存・推奨）
#   model: claude-opus-4-6        … モデルを固定する場合
#   model: claude-opus-4-6[1m]    … 1M コンテキスト版（Max / API プラン限定）
effort: max
worker_model_policy: inherit
```

- **model 未指定（キー自体を書かない）**: `--model` を付けずに claude を起動し、
  claude CLI の既定モデルに委ねる。**これが既定**（どのプランでも確実に起動する）
- **`[1m]` 付きモデル**: 1M コンテキスト版は Max / API プラン限定。**明示 opt-in のみ**。
  Pro プランでは master が起動できないため、起動時に警告が出る。worker の警告（`tako master` の起動と
  `profiles list` / `show` / `set` の `warnings`）は spawn が実際に付ける model（アカウントの
  `default_model` → `worker_agents.claude.model` → ポリシーの段 = `resolved_worker_model` と同じ値）で
  判定し、既定の worker が claude のときだけ出す（worker を spawn しない solo のプロファイルには出さない。#2915）。
  プロファイル本人の `model` の警告は `orchestrator::profile_one_m_model_note` の 1 実装で、見出しの語は
  プロファイルの種別（`ProfileKind::as_str` = master / solo）から取る。`profiles show --solo` の `warnings` と
  `tako solo` の起動の警告はどちらも「solo のモデル」（#2925。前は show だけ「master のモデル」と言っていた）
- **`[1m]` 警告の解除の案内はモデルを決めた段から組む**（#2918。型 `orchestrator::OneMClear`・コマンドは
  `OneMClear::command` の 1 か所）。プロファイル名入りのそのまま打てる形で、段ごとに効く解除が違う:
  master / solo の `model` → `profiles set <名前> --clear-model`（solo は `--solo` 付き。無いと同名の
  master のプロファイルを触る）・ポリシーの段（fixed の `worker_model`）→ `--clear-worker-model`・
  `worker_agents.claude.model` → `--agent claude --clear-agent-model`・アカウントの `default_model` →
  `accounts add <アカウント>` で `default_model` だけを落として登録し直す（`accounts add` は丸ごと置き換えるので
  config_dir / inherit / description / default_effort は書いてあるまま付け直す。アカウントは全プロファイルで共有と添える）。
  #2918 より前は出どころに関係なく `--clear-model` だったので、worker の `[1m]` は打っても消えなかった
- **旧バージョンからのマイグレーション**: 0.2.3 以前が default.yaml に書き込んだ
  `model: claude-opus-4-6[1m]`（旧既定値と完全一致の場合のみ）は、`tako master` /
  `tako setup` / spawn 時に自動で除去される（`default.yaml.backup-1m` にバックアップ）。
  ユーザーが別の値を明示した場合は尊重され、警告のみ
- **config.yaml はモデル設定を持たない**: `config.yaml` は setup 状態（completed）と
  挙動フラグ（auto_close / auto_push）のみ。旧バージョンの `master_model` /
  `worker_model` / `effort` キーは廃止済みで、残っていても**無視される**

モデル解決の優先順位:

| 対象 | 優先順位 |
|---|---|
| master | プロファイルの `model`（`master_agent` のネイティブ表記）→ 未指定ならその CLI の既定 |
| worker（claude） | spawn の `model` 引数 → アカウントの `default_model` → `worker_agents.claude.model` → プロファイルの worker ポリシー（inherit / fixed / delegate）→ 未指定なら claude CLI 既定 |
| worker（codex / agy） | spawn の `model` 引数 → `worker_agents.<agent>.model` → 未指定ならその CLI の既定 |

**claude 語彙の既定は claude 以外へ渡らない（#1013）**。アカウントの `default_model` と
プロファイルの `worker_model` は `claude-opus-5` のような claude のモデル名なので、
codex / agy の `--model` へ流すと存在しないモデル名で起動してしまう（実発生:
`codex --model claude-opus-5 …` がモデル警告の画面で止まり、プロンプトもそこで消えた）。
判断は能力マトリクスの 1 マス（`tako agent-support --agent codex` の
`worker_model_default_inherit` = 対象外）が持つ。codex / agy のモデルは
`worker_agents.<agent>.model` か spawn の明示指定で決め、無ければ CLI 既定に委ねる。

spawn の応答は `model`（`--model` に**宣言した**値。`null` = CLI 既定に委ねた）と `model_source`
（`explicit` / `account` / `agent_config` / `profile_policy` / `cli_default`）を返すので、
`--model` が付かない理由が読み取れる（`effort` / `effort_source` も同じ形）。
宣言どおりのモデルで動いているとは限らない（アカウントの entitlement・モデルの廃止で claude が
無言で別のモデルへ解決する = #1638）。実際のモデルは spawn の時点では分からないので、
`workers` / `worker_status` の `model_actual` を見る（下の `workers` 節）。

**`profiles show` / `set` の「resolved」は spawn と同じ 1 実装（#2891）**。アカウント（spawn 指定 >
`worker_account` > `master_account`）→ 系統（spawn 指定 > `worker_agent` > claude）→ 上の表の順、を
`Profile::plan_worker_launch_typed` が 1 か所で決め、spawn（`spawn_place`）と `profile_to_json` の両方が呼ぶ。
応答の `resolved_worker_model` / `resolved_worker_effort` / `resolved_worker_agent` は spawn が agent / model /
effort / account を省いて立てたときの値、`resolved_workers.<系統>` は `spawn --agent <系統>` の値と出どころ
（spawn の応答と同じ `model_source` / `effort_source` の語）。spawn が断る状態（未登録のアカウント・不正な
系統名）では null と `resolved_worker_error`（spawn と同じ断りの文）。修正前の欄はポリシーの段だけ
（`Profile::resolve_worker_effort()`）を載せていたので、`worker_agents.<agent>.effort` やアカウントの既定が
効いていても古い値を「resolved」と名乗っていた（欄の名前と型はそのまま・値の意味を spawn の実値へ直した。
名指しで読むのは master / setup の対話の LLM だけで、どちらも実値として読んでいた）。

**使われない `worker_model` / `worker_effort` は master のプロファイルの応答の `warnings` に注記**
（`ReplyNote::WorkerSettingUnused`・日英は表示言語）。理由は 3 つ: ポリシーが inherit / delegate（使うのは
fixed だけ）・既定の worker が codex / agy（claude の語彙を渡さない = #1013 のマトリクス）・上の段（アカウントの
既定 / `worker_agents.<系統>`）が先に決める。`tako setup` が作るプロファイル（inherit +
`worker_agents.claude.effort`）では `--worker-effort` はポリシーでも上の段でも使われないので、注記は
`--agent <系統> --agent-<欄> <値>` を案内する（アカウントの既定が決めているときは案内しない）。solo は worker を
spawn しないので出さない。番犬は `tests/issue2891_resolved_worker_launch.rs`（MCP の tools/call → dispatch で
show の resolved と spawn の応答・起動コマンドの `--model` / `--effort` を突き合わせる + ソースの形）。

**`tako master` の起動の行と master の system prompt の worker の値も同じ 1 実装（#2907）**。既定の worker の
値は `Profile::default_worker_launch`（`plan_worker_launch_typed(None, None, None, None)` を見せる形にしたもの）
が 1 か所で出し、prompt の「Worker Model Policy」節の値の行・その下の「Available Worker Agents」の行
（系統ごとに `spawn --agent <系統>` と同じ解決）・Session Identity の「Worker model policy」行・起動の行
（`ReplyNote::worker_policy`。Session Identity は同じ本文の日本語）がすべてそれを読む。ポリシーの文
（「master と同じ」「fixed」）が spawn の値を言えるとき（上の段が無い・既定の worker が claude・inherit なら
master も claude）は #2907 より前の文とバイト一致のまま。言えないときは頭の 1 行を「model / effort を省いた
spawn が使う値」へ替え、上の段が決めた欄は同じ行の括弧で出どころ（`worker_agents.<系統>` / アカウント）を
添える（行は増やさない）。起動の行は `inherit（worker の既定: <model> / <effort>。effort は worker_agents.claude）`
の形（`ReplyNote::WorkerPolicyResolved`）。spawn が断る状態（未登録のアカウント）は prompt の組み立てと
起動を止めず、値の代わりに spawn と同じ断りの理由を出す（`ReplyNote::WorkerPolicyUnresolved`）。修正前は 3 か所とも
ポリシーの段の値で、inherit + `worker_agents.claude.effort: medium` で「Effort: high」と書き、同じ prompt の
「Available Worker Agents」の「effort medium」と食い違っていた。番犬は
`tests/issue2907_prompt_worker_policy_values.rs`（prompt / 起動の行と spawn の起動コマンドの突き合わせ + ソースの形）。

### master のエージェント種別（claude / codex。Issue #127）

master / solo は claude 以外に codex でも起動できる。プロファイルに `master_agent` を書く:

```yaml
# profiles/<name>.yaml — codex master の例（tako master -<name> で起動）
master_agent: codex     # 省略時 claude（完全後方互換）。agy は master 非対応
model: gpt-5.6-sol      # master_agent のネイティブ表記で書く
effort: xhigh           # codex: none/minimal/low/medium/high/xhigh/max/ultra
```

- **system prompt**: codex には `-c developer_instructions="$(cat <プロンプトファイル>)"` で
  注入する（developer ロールメッセージとしてモデル可視プロンプトに入る）。
  プロンプト合成（prompt_blocks / Session Identity）は claude master と共通
- **MCP 接続**: 起動コマンドに `-c mcp_servers.tako.*` を一時注入する（`~/.codex/config.toml`
  は汚さない。tako 外で起動した codex にはツールが出ない）。`env_vars`（親環境からの
  引き継ぎホワイトリスト）で `TAKO_SOCKET` / `TAKO_TOKEN` / `TAKO_PANE_ID` / `TAKO_TAB_ID` /
  `TAKO_ORCHESTRATOR_ROLE` が stdio ブリッジ（`tako mcp serve`）へ渡る
- **worker への波及ガード**: `master_agent` が claude 以外のとき、プロファイルの `model` /
  `effort` は claude worker へ**継承されない**（inherit / delegate / fixed フォールバックの
  全経路で claude CLI 既定 / max に落ちる）。codex master + claude worker を混在させる場合、
  worker のモデルは `worker_agents.claude` か `worker_model`（fixed）で明示する
- **agy が master 非対応の理由**: agy には **system prompt 注入オプションが無い**
  （`agy --help` 実測 1.1.27）。`master_agent: agy` は設定時・起動時ともに明示エラーになる。
  **かつて併記していた「ペイン毎の接続情報（TAKO_* 環境変数）を子プロセスへ引き継ぐ手段が無い」は
  実測で否定された**（#979 / #986: agy は親環境をそのまま MCP 子へ渡す = 実測 1.1.27 で `TAKO_*` が
  15 個届く）。#986 で `caller_pane` の pid 祖先辿りも入ったので、残る障害は system prompt だけ（#987）
- **初回のフォルダ信頼**: codex は初回起動時に作業フォルダの信頼確認を出すことがある。
  master は対話セッションなのでその場で承認すればよい（worker と違い事前信頼は書き込まない）

### worker のエージェント種別（claude / codex / agy。Issue #120）

worker は claude 以外のコーディングエージェント CLI でも起動できる。
プロファイルに既定種別とエージェント別設定を書く:

```yaml
# profiles/<name>.yaml
effort: max
worker_agent: codex          # 省略時 claude。spawn の agent 引数で個別上書き可
worker_agents:               # エージェント別の worker 設定（任意）
  codex:
    model: gpt-5.6-terra     # CLI ネイティブ表記
    effort: medium           # codex は -c model_reasoning_effort= へ写像
  agy:
    model: "Gemini 3.5 Flash (High)"   # agy はモデル表示名（表示名の "(High)" と --effort は別物）
    effort: high             # agy は --effort（low/medium/high）へ写像
    skip_permissions: false  # 明示 false で承認ダイアログを有効化（agy / codex は既定 true）
    args: []                 # 追加 CLI 引数（上級者向け）
```

- **effort の写像**: claude `--effort` / codex `-c model_reasoning_effort=`（low/medium/high/xhigh/max/ultra）/
  agy `--effort`（low/medium/high。#1002 で実測。旧挙動 = 渡さない は `TAKO_1002_LEGACY=1`）
- **skip_permissions**: codex / agy は**既定で承認スキップ**（worker が承認ダイアログで停止するのを防ぐ）。
  claude は既定で承認あり（Claude Code 側の設定に委ねる）。プロファイルで `skip_permissions: false`
  を明示するとどのエージェントでも承認ありに戻る。claude・agy は `--dangerously-skip-permissions`、
  codex は `--dangerously-bypass-approvals-and-sandbox` を付けて起動する
- **status 検知**: codex / agy は `claude agents --json` に現れないが、**どちらも自分の
  実況ログを一次シグナルにできる**ので画面推定へは落ちない（idle 連続 3 回で完了判定 =
  claude と同じ確定速度）。
  - codex = rollout JSONL の `task_started` / `task_complete`（status_source=codex-session。#984）
  - agy = 会話ごとの実況 JSONL（status_source=agy-session。#1033）。置き場は
    `~/.gemini/antigravity-cli/brain/<会話 ID>/.system_generated/logs/transcript.jsonl` で、
    ペイン → 会話 ID は**生きた agy が開いたままの `brain/<会話 ID>`** を lsof で引く。
    完了は「`MODEL` の `PLANNER_RESPONSE` で `content` があり **`tool_calls` が無い**行」。
    `content` の有無だけで決めると、**喋りながらツールを呼ぶ行**（実物のコーパス 28 会話に
    58 件）を完了と誤読して偽 idle になる
  - どちらも**実況が読めるまでは画面推定のまま**（会話ディレクトリは最初のプロンプトが
    入るまで作られない）。「まだ何も言えない」を idle と誤認しないための正しい側
  - `TAKO_984_LEGACY=1`（codex）/ `TAKO_1033_LEGACY=1`（agy）で同一バイナリのまま
    画面推定だけの旧挙動へ戻せる
  - **器（tmux / psmux）の無いペインでも同じ**（#2805）。ペイン → 会話 ID は器のペインの pid からでは
    なく PTY 直下の子 pid から辿る（#728 の claude と同じ二段構え。分岐は `dispatch.rs` の
    `codex_thread_for_pane` / `agy_conversation_for_pane`）。report の第 2 層（transcript）もこれを通るので、
    器なしでも `report` は `source: transcript`（`transcript_agent: codex` / `agy`）を返す。
    `TAKO_2805_LEGACY=1` で器なしでは引かない旧挙動へ戻せる
- **codex の背景ターミナル待ち（#1015）**: `• Waiting for background terminal (1m 04s …)` は
  **走っている**行、`• Waited for background terminal · <cmd>` は**完了済みの履歴**行で、
  どちらも `• ` で始まる。狭いペインでは codex が行末を `…` で切って `esc to interrupt` が
  消えるため、tako は「`•` で始まり括弧の直後が経過時間」の行だけを busy と読む
  （語で判定すると履歴行に当たって**永久 busy** になる = #571 / #120）。
  実採取と判定表は `crates/tako-control/src/orchestrator/wait.rs` の `codex_running_footer_in`
- **実行拒否の分類（#1034）**: 「起動も送達も成立したのに、agent 側の理由で実行が
  始まらなかった」停止は `error.kind = execution_refused`（`recommended_action =
  retry_spawn`）として返す。**旧来はここが `idle` + `delivered` = 完了に見えていた**
  （北極星実測で agy がアカウントの適格性の検証待ちに当たり、1 文字も作業して
  いないのに `WORKER_IDLE` が出た）。
  - **#983 のゲートは緩めていない**。あちらは「まだ送達の証拠が無い worker」に限る
    ままで、こちらは**別のゲート**「一次シグナルで agent の作業ステップを 1 件も
    観測していない」で分類する。画面推定の busy は TUI の起動描画を拾うので
    根拠にならない（実測では `first_busy` が 0.67s に出ていたが 1 文字も進んでいない）
  - 判定の文言は**系統ごとに宣言**する（`agent_cli::execution_refused_patterns`）。
    実採取できているのは agy だけで、**claude 2.1.258 / codex 0.153.0 のバイナリには
    一時的な検証待ちの文言が無い**（2026-09-09 に走査）。両系統で観測されている
    拒否の形は未認証（#983）と時間で解けない利用阻害（#1106）で、どちらも既に error
  - **supervisor は自動復旧しない**（`launch_failed` と同じ扱い）。ただし
    `detail` の次の一手が「少し待って spawn し直す」を伝える。`entitlement_blocked`
    とは逆に**時間で解ける**ので、待つ / ナッジするのではなく**やり直す**のが正解
  - **「作業ゼロ」の確かめ方は系統ごと（#1295）**: 一次シグナルの観測が
    `Some(false)`（作業ゼロを観測）なら分類し、`Some(true)` なら分類しない。
    `None`（= 観測ゼロ）を作業ゼロと数えてよいのは**マトリクスが宣言した系統だけ**
    （`worker_refusal_work_proof` が対象外 = agy。拒否が会話の作成前に起こるので
    直接の証拠を採る対象が無い）。claude の腕は `agent_work_started` を一度も
    代入しないので、`None` を無条件に通すとゲートが claude で常に開く
  - A/B は `TAKO_1034_LEGACY=1`（同一バイナリのまま分類をやめる）/
    `TAKO_1295_LEGACY=1`（ゲートを修正前の `None` 無条件通過へ戻す）
- **未達の断定（#1015 / #1033）**: `prompt_undelivered`（= supervisor の自動再送のトリガ）は
  **一次シグナルを実際に読めて、それでもターンが 1 件も無いとき**だけ出す。裏取りは
  codex = rollout の `task_started` / agy = 実況 JSONL の `USER_INPUT` でしかできないので、
  器が無い / 会話が解決できない状況では `prompt_delivery_unverified`（`verify_then_resend`）へ
  降格する。「読めなかった」を未達と断定すると、働いている worker へ同じ依頼が二度渡る。
  **#1294**: peer 送達（#790）が「書き込みが始まった後に確認が取れない」で決着した顛末
  （`peer_send_stalled` / `peer_unconfirmed`）も同じ扱いで、レジストリは `unverified` を返す
  （届いた可能性があるので自動再送しない。救済は master が画面と `delivery` を見て手で送り直す）
- **MCP 接続（#986）**: worker からも tako の MCP ツール（`tako_*`）が呼べる。経路は系統で違う:
  - **codex** = spawn の起動コマンドへ `-c mcp_servers.tako.command/args/env_vars` を
    **一時注入**する（master と同じ `orchestrator::agent::codex_mcp_args` の 1 実装）。
    codex は MCP 子プロセスへ親環境を渡さないので `env_vars` の許可リストが要る
    （実測 0.153.0: 一時注入した 5 個 = `TAKO_SOCKET` / `TAKO_TOKEN` / `TAKO_PANE_ID` /
    `TAKO_TAB_ID` / `TAKO_ORCHESTRATOR_ROLE` だけが届く）。**恒久登録を待たない**ので
    `tako setup-mcp` を打っていない機でも繋がり、登録が古いバイナリを指していても `-c` が後勝ちする
  - **claude / agy** = 恒久登録（`tako setup` / `tako setup-mcp` = #979）+ 親環境の継承。
    agy には per-launch の注入手段が CLI に無い（`agy --help` 実測 1.1.27 に `-c` /
    `--mcp-config` が無い）ので、**`tako setup-mcp` を打っていない機では agy worker に
    tako のツールが出ない**（codex にはこの依存が無い）
  - **`pane` を省略した呼び出しは自分のペインに当たる**。`TAKO_PANE_ID` が届かない
    クライアントでも解けるよう、`tako mcp serve` は **pid 祖先辿り**へ落ちる（#986）。
    解決したときは persist.log に `mcp serve: caller_pane を pid 祖先辿りで解決（pane=N …）` が 1 行残る
  - tako の**外**で起動した codex / agy には従来どおりツールが出ない（`tako mcp serve` は
    `TAKO_SOCKET` + `TAKO_TOKEN` が無いと 0 ツール = FR-2.3.2）
- **持ち込む MCP（#2412）**: claude の worker は tako の MCP だけで起動し、user scope の MCP は
  `--settings` の `deniedMcpServers` で止める（`.mcp.json` / local scope はそのまま）。足すのは
  プロジェクトの `mcp_servers`。詳細は上の「worker の MCP」
- **事前信頼**: spawn 時に各 CLI の信頼設定（claude: `<config dir>/.claude.json` / codex:
  `$CODEX_HOME/config.toml` / agy: `~/.gemini/antigravity-cli/settings.json`）へ書き込み、
  信頼ダイアログ自体を出さない。書けなかった場合もダイアログ検出 → Enter 承諾でフォールバック。
  書き先は worker に渡る env 計画から決める（`orchestrator::agent::ensure_trusted_in`）: claude の config dir は
  アカウント指定の `CLAUDE_CONFIG_DIR`（#558）、codex の `CODEX_HOME` は worker の MCP と同じ
  `worker_mcp::codex_home_for`（プロファイルの env → tako の `CODEX_HOME` → `~/.codex`。相対は worker の cwd から。#2816）。
  書き込みは共通の書き手 `config_io::update_agent_config`（書き込みごとに固有の tmp 名・`sync_all`・元の mode の
  引き継ぎ・パスごとの錠・置き換える直前の読み直し。#3045）なので、worker を並べて spawn しても同じ
  `.claude.json` を壊さず、本体が直前に書いた設定も消さない（FR-2.30.14）
- **タスク振り分け**: `worker_model_policy: delegate` + `delegate_guidance` に
  「軽い調査は codex (gpt-5.6-luna)、重実装は claude」等と書くと、master がタスクごとに
  agent / model を選んで spawn する（system prompt に Available Worker Agents 一覧が注入される）

### CLI でプロファイルを管理する

```bash
# 一覧（model: null は claude 既定で起動することを表す）
tako orchestrator profiles list

# 表示（名前省略時は default）
tako orchestrator profiles show [名前]

# モデルを設定（[1m] 付きは Max / API プラン限定の警告が出る）
tako orchestrator profiles set default --model claude-opus-4-6 --effort max

# モデル指定を解除して claude 既定に戻す
tako orchestrator profiles set default --clear-model

# worker の既定エージェント種別と、エージェント別の worker 設定（#120）
tako orchestrator profiles set default --worker-agent codex
tako orchestrator profiles set default --agent codex --agent-model gpt-5.6-terra --agent-effort medium
tako orchestrator profiles set default --agent agy --agent-model "Gemini 3.5 Flash (High)" --agent-skip-permissions true
tako orchestrator profiles set default --clear-worker-agent   # claude 既定へ戻す

# master のエージェント種別（#127。model / effort はそのエージェントのネイティブ表記で）
tako orchestrator profiles set sol --master-agent codex --model gpt-5.6-sol --effort xhigh
tako orchestrator profiles set sol --clear-master-agent       # claude 既定へ戻す

# 自動ハンドオフ（#749。閾値は 50〜60。範囲外はエラー）
tako orchestrator profiles set default --ctx-threshold 55
tako orchestrator profiles set default --auto-handoff false   # 自動通知だけ止める
tako orchestrator profiles set default --clear-ctx-threshold   # config.yaml → 既定 60 へ
```

MCP からは `tako_orchestrator_profiles`（action: list / show / set。master_agent /
worker_agent / agent_* パラメータ対応）で同じ操作ができる。

### アカウント（accounts.yaml。Issue #504 / #512）

worker を別の claude アカウントで動かすための名前つきレジストリ。
`<data_dir>/orchestrator/accounts.yaml` に置き、CLI `tako orchestrator accounts`
（list / show / add / remove）または MCP `tako_orchestrator_accounts`（同じ action）で編集する
（両者は同じ dispatch 関数を呼ぶので出力・警告・検証は完全に一致する）。
使うのは spawn の `--account`、プロファイルの `master_account` / `worker_account`。

```bash
tako orchestrator accounts list
tako orchestrator accounts add personal --inherit --default-model claude-opus-5
tako orchestrator accounts add univ --config-dir ~/.claude-univ --default-model 'claude-opus-4-6[1m]'
tako orchestrator accounts remove univ
```

```yaml
accounts:
  univ:
    config_dir: ~/.claude-univ      # CLAUDE_CONFIG_DIR にこのパスを設定する
    default_model: claude-opus-4-6[1m]
  personal:
    inherit: true                   # CLAUDE_CONFIG_DIR を設定しない（既定の資格情報）
    default_model: claude-opus-5
```

アカウントは claude の資格情報（`CLAUDE_CONFIG_DIR`）の定義なので、`default_model` /
`default_effort` は **claude の語彙**。codex / agy の worker には渡らない（#1013）。
その系統のモデルは `worker_agents.<agent>.model` で書く。

`master_account` は `tako master` / `tako solo` / handoff の新 master に、
`worker_account` は spawn する worker に効く（spawn の `--account` が最優先。#547）。
起動時に「アカウント: <名前>（config dir: …）」を表示するので、どちらで立ったかは
コマンド出力で確認できる。登録していないアカウント名は起動前にエラーになる。

**既定アカウントは `config_dir: ~/.claude` ではなく `inherit: true` で書く**（#512）。
claude は `CLAUDE_CONFIG_DIR` が**設定されている**だけで Keychain のエントリ名に
ハッシュを付けるため、値が既定パスと同一でも別エントリ（= 未ログイン扱い）になる。
`inherit: true` の worker は起動コマンドの先頭で `unset CLAUDE_CONFIG_DIR;` を実行し、
direnv 等が設定してくる値も確実に消す。既定パスを明示指定して登録しようとすると
add が警告を返す。

**アカウントの設定 dir に tako の MCP の登録は要らない**（#2912）。tako が起こす claude は起動の行で
tako の MCP を受け取る（上の「tako の MCP は起動の行で渡す」）。`tako setup-mcp` が登録するのは打ったシェルの
`CLAUDE_CONFIG_DIR` の 1 か所だけで、その登録が効くのは人が手で開いた claude。診断（`tako check-health` /
`tako setup --check`）はアカウントごとに `mcp.claude.account.<名前>` の項目を出す（その設定 dir の登録の有無・
パスが消えていれば警告と `CLAUDE_CONFIG_DIR=<dir> tako setup-mcp` の手順）。

## 基本的な使い方

### 1. master を起動する

```bash
tako master
```

新しいタブに claude がマスター system prompt 付きで起動する。
suffix を付けると複数 master を区別できる:

```bash
tako master dev     # プロファイル dev の master
tako master blog    # プロファイル blog の master
```

タブ名は**役割名（`master` / `master-<名前>`）にしない**（#2120 / FR-2.12.14）。
専用プロファイル（`projects: [<key>]`）なら起動時に管轄プロジェクトの名前
（`takodev` の管轄が `[tako]` なら `tako`）を**自動名**で付け、汎用の master は
`tako orchestrator adopt <プロジェクト>` の時点でそのプロジェクト名になる。以後は
master が作業の主題（1 つのリポジトリで複数の科目を扱うなら科目名）で
`tako_rename_tab(source: "auto")` を呼んで付け直す。自動名なのでユーザーが手で
付けた名前は上書きしない。master のいるタブの名前はアプリの自動命名（haiku）が作らない

### 2. master に作業を依頼する

master タブで自然言語で依頼する:

> 「webapp の認証周りにテストを追加して」

master は:
1. projects.yaml から `webapp` の cwd を解決
2. 子 worker を spawn（右に分割された新ペイン）
3. worker に適切なプロンプトを渡す
4. Monitor で完了を監視
5. 完了したら結果を報告し、worker を kill

### 3. 完了通知を受け取る

master が Monitor で監視しているため、worker が完了すると自動で通知される。
master は結果を確認してユーザーに報告する。

## CLI リファレンス

### `tako master [-プロファイル]`

現在のペインでマスターオーケストレーターを起動する（インライン起動。#264）。

| オプション | 説明 |
|---|---|
| `-<プロファイル名>` | プロファイル指定（省略時は default。タブ名は管轄プロジェクトの名前 = #2120。旧形式のサフィックス指定も後方互換で動く） |
| `--tab` | 常に新規タブで起動する（タブはプロファイルの `cwd` で開く。#2989） |

起動先ペインは **pid 祖先辿り → `TAKO_PANE_ID` → stale pane map（#210）** の順で解決し、
どれでも特定できなければ「呼び出し元不明」として新規タブを作りそこで起動する（#567）。
アプリ再起動やシェルの再利用で `TAKO_PANE_ID` が古くなっていても起動は止まらない
（読み替え・フォールバックが起きたときは案内と `unset TAKO_PANE_ID` を表示する）。
`tako solo` も同じ解決順。

**新しいタブはプロファイルの `cwd` で開く**（#2989）。起動の行に `cd` は入らないので、master の作業
フォルダは流し込み先のペインのシェルの cwd で決まる。`--tab`・呼び出し元不明の新しいタブは
`master_launch::new_tab_cwd` の 1 実装で開く先を決める（solo・返答の配送で立てる master も同じ表）:
`cwd` があれば master も solo もそこ、無ければ master はアプリの既定・solo は立てたフォルダ。
スマホの「+ master」はプロファイル一覧の `cwd` でタブを作る（同じ値）。#2989 前は `tako master --tab`
だけ `cwd` があってもアプリの既定で開いていた（A/B `TAKO_2989_LEGACY=1`）。インライン起動
（`--tab` なし）は呼び出し元ペインのシェルのフォルダのまま。番犬は
`crates/tako-cli/tests/issue2989_master_tab_cwd.rs`

**新しいタブの起動行はシェルの準備を待って届く**（#2826）。`--tab`・呼び出し元不明のときは TabNew の
直後に起動行を `Request::Send` で送る。作りたてのシェル（まだ最初のプロンプトを出していない）への
改行つきの 1 行は dispatch が worker の spawn と同じ送達フロー（シェル準備待ち → エコー確認 → 分離 Enter）
へ寄せる（判断は `tako_core::shell_send::shell_wait`。Windows の器 = psmux では即時に書くと全損した）。
CLI 側は何も変えていない = 出力は従来と同じ。インライン起動（自分のペイン = プロンプトを出した
シェル）は従来どおり即時に書く。詳細は `.agent/requirements.md` の FR-2.2.2 追補 5

**default.yaml を読めなくても立てるが、黙らない**（#2227）。プロファイルの読み込みは
`master_launch::load_profile` の 1 実装で、CLI・スマホの「+ master」・返答の配送（#1450）が
同じ判定を通る。壊れた YAML・型違い・UTF-8 でない default.yaml では**組み込み既定で立てる**
（止めると YAML を直せない利用者が master を立てられず、スマホ・返答の配送からの起動も
失敗する。#916 の「退避して既定値で動き、知らせる」と同じ方針）。その代わり、個人ルール
（`prompt_blocks`）・モデルが効いていないことと直し方を CLI の `警告:` 行（スマホの起動は応答の
`warnings` = PWA の起動結果の先頭に出る。#2233）・persist.log の `[master] default: …` の 1 行・**master 本人の system prompt の末尾**
（`## Startup warning from tako`）へ出す。CLI の行は claude の全画面 TUI に隠れうるので、
利用者へ確実に届くのは master の最初の返答になる。壊れた中身は `default.yaml.unreadable.bak`
へ退避し、default.yaml そのものには触らない。無い（初回）・空（設定なし）は従来どおり黙って立つ。
`tako master -<key>` で、#1825 のため専用プロファイルが作られていない（登録済み・未生成・
継承元を読めない）ときは、「見つからない」に `projects add` と同じ理由と直し方
（default.yaml を直すと `tako migrate run` で作られる）を足して止まる。直した後は
`tako master -<key>` 自身の起動時の差分検出が継承して作って立てる。
A/B は `TAKO_2227_LEGACY=1`（修正前 = 黙って組み込み既定 / 直し方の無い「見つからない」）。

**引き継ぎの後任・`tako solo`・表示だけの経路も黙らない**（#2233）。同じ根の残りを揃えた:

| 経路 | 種別 | 扱い |
|---|---|---|
| 引き継ぎの後任（`tako orchestrator handoff`） | 起動 | `master_launch::load_successor_profile`（= `load_profile`）。読めない default は組み込み既定で立てて、前任への応答の `warnings`・persist.log・**後任の system prompt** へ出す。専用プロファイル（`master:<key>`）が無い・読めないときも**引き継ぎは止めずに**組み込み既定で立てて同じ 3 か所へ出す（前任は ctx の上限に近いので、止めると人の居ない時間帯に master を失いうる。`tako master -<key>` は人が打つので止めて直させる、と役割が違う。修正前はどちらも黙って立てていた） |
| `tako solo` | 起動 | `master_launch::load_solo`。`solo-profiles/default.yaml` が読めなければ solo の組み込み既定で立てて `警告:` 行・persist.log の `[solo] default: …`・solo 本人の system prompt へ出し、中身は退避する |
| `orchestrator self` / `supervisor status` | 表示 | `orchestrator::load_for_display`（**読むだけ** = 退避しない）。既定値で答えるが、理由を応答の `warnings` へ出す |
| `tako setup` の「次の一歩」 | 表示 | 同上。組み込み既定を「現在の default」と呼ばず、`警告:` 行と「組み込み既定:」で出す |
| `handoff_policy_for`（GUI の自動ハンドオフの周期判定） | 判定 | **出さない**: 出し先が無く（返すのは閾値と bool だけ）、周期ごとに出すと persist.log を埋める。同じ値は `self` の `warnings` と起動時の警告が知らせる |

A/B は `TAKO_2233_LEGACY=1`（上の表の経路を修正前の黙った既定落としへ戻す）。

**worker の spawn・コンフリクト解消エージェント・adopt・guide・自動復帰の既定も黙らない**（#2256）。
物差しは #2233 と同じ（人の居ない時間帯に止めると作業ごと止まる経路は止めずに警告・出し先が無く
周期で出すと persist.log を埋める経路は出さない・立てない経路は読むだけで退避しない）:

| 経路 | 種別 | 扱い |
|---|---|---|
| worker の spawn（`spawn_caller_profile`） | 起動 | **立てて警告**: 呼び出し元 master のプロファイルを `master_launch::load_caller_profile`（default の起動と同じ退避つきの読み方）で読む。読めなければ組み込み既定で立て、応答の `warnings`（kind `profile_unreadable`。projects の制限・アカウント・worker のモデルが効かないと言う）と persist.log の `[spawn]` へ出し、中身は退避する（同じ中身なら写しは増えない）。止めない理由: master は人の居ない時間帯にも spawn する。master 自身も同じ組み込み既定で立って起動時に警告している（#2227） |
| コンフリクト解消エージェント（`tako git resolve` / 右パネルのボタン） | 起動 | **立てて警告**: spawn と同じ読み込み。応答の `warnings`（読めたときは載らない）・persist.log の `[git-resolve]`・退避。GUI のボタンは警告をカードに添えて自動で消さない（4 秒で消える成功の表示では押した人が読めない） |
| adopt の起動時プロファイル | 判定 | **読むだけで理由を出す**: `orchestrator::read_for_judgment`。採用は止めずに組み込み既定と比べて判断し、そのことを応答の `warnings` へ（断るときは理由に添える。比べた相手が既定なので断る理由そのものが実際と違いうる） |
| `tako orchestrator guide`（とくに `local-rules`） | 表示 | **読むだけで理由を出す**: 同上。手順書は既定値で組み立てて `warnings`・CLI の `警告:` 行へ。**`local-rules` は「on-demand のルールは無い」ではなく「読めない（推測で埋めず利用者へ伝えよ）」を返す**（無いと返すと master は個人ルールが存在しないと受け取って動く） |
| master / solo 本人の自動復帰の既定（`master_pane_limit_resume_decision`） | 判定 | **persist.log へ 1 行**: role を貼る瞬間（起動・引き継ぎの後任・会話の再起動・採用）に 1 回だけ通る = 周期ではない。`Request::Title` の応答（Null）には出し先が無いので `[limit-autoresume] … 全体の既定で決めた` を残す。読むだけ |

A/B は `TAKO_2256_LEGACY=1`（上の表の経路を修正前の黙った既定落としへ戻す。判定・表示の経路は
返す値が修正前と同じなので理由だけを落とす）。

### `tako orchestrator projects list`

登録済みプロジェクトの一覧を表示する。

### `tako orchestrator projects add`

プロジェクトを追加する。

| オプション | 必須 | 説明 |
|---|---|---|
| `--key` | ○ | プロジェクトキー |
| `--cwd` | ○ | 作業ディレクトリ |
| `--description` | | 説明 |

**登録と同時に専用プロファイル（`profiles/<key>.yaml`）も作る**（#1453）。中身は
`profiles/default.yaml` を引き継ぎ、**管轄（`projects: [<key>]`）と起動フォルダ（`cwd`）だけ**
がそのプロジェクトのものになる。既存のプロファイルには触らない（冪等）。
応答の `profile_generation` が `created` / `exists` / `skipped`（作れなかった理由は
`profile_note`。プロジェクトキーがプロファイル名に使えない場合など）。
**登録済みのプロジェクトは `tako setup` / GUI 起動 / `tako migrate run` の差分検出で揃う**
ので、手で作り直す必要はない。

**default.yaml を読めないときは作らない**（#1825）。壊れた YAML・型違い（`append` が列など）・
UTF-8 でない中身のまま組み込み既定で作ると、個人ルール（`prompt_blocks`）とモデルの抜けた
プロファイルが残り、生成は既存に触らないので **default.yaml を直しても二度と追いつかない**（実測）。
そこで登録だけを済ませ（`profile_generation: skipped`）、理由を応答の `warnings`（と
`profile_note`）・persist.log の `[projects add] <key>: …` の 1 行・CLI の `警告:` 行に出す。
壊れた中身は `default.yaml.unreadable.bak`（2 本目以降は `.unreadable.<n>.bak`）へ退避し、
default.yaml そのものには触らない。直したら `tako migrate run`（GUI の次の起動でも同じ）が
正しく継承して作る。`tako migrate` の予告も「作る」ではなく `failed` を出す。
空の default.yaml は「設定なし」として読める（移行の `validate_profile` と同じ判定）ので
そのまま作る。`adopt` で未生成のキーを渡したときも同じ理由で止まる。A/B は `TAKO_1825_LEGACY=1`
（修正前 = 黙って組み込み既定で作り「default から継承」と表示する）。

### `tako orchestrator projects remove`

プロジェクトを削除する。

| オプション | 必須 | 説明 |
|---|---|---|
| `--key` | ○ | プロジェクトキー |

### `tako orchestrator projects mcp`

`tako orchestrator projects mcp <key> [add|remove <名前>...]`。そのプロジェクトの claude worker へ
持ち込む user scope の MCP を見る・足す・外す（#2412。上の「worker の MCP」）。引数なしは
今の設定と「今 spawn したら持ち込む / 止める」を出す。MCP は `tako_orchestrator_projects` の
`action: mcp / mcp_add / mcp_remove` + `servers` で 1:1。

### `tako orchestrator adopt`

**素の `tako master` で始めた会話を、その場でプロジェクト専用 master にする**（#1453）。

```bash
tako orchestrator adopt <名前> [--pane N]
```

`<名前>` はプロファイル名か projects.yaml のキー（後者はその場で生成して採用する）。
`adopt default` で汎用へ戻る。同じ名前の 2 回目は `changed: false`（冪等）。

**セッションは立て直さない。** pid も会話もコンテキストもそのまま残る
（ユーザー要望の「シームレス・トークン節約」がこの機能の主目的）。書き換えるのは
**ペインの role ラベル 1 つ**で、そこから下流が全部追従する:

| 追従するもの | 経路 |
|---|---|
| `self` の `profile` / `handoff_path` / `project_handoffs` / `ctx_threshold` | `resolve_master_profile` が**非既定の pane_role を優先**する（#854） |
| worker spawn の既定（model / effort / agent / account / limit_resume / projects 制限） | `resolve_caller_profile_with_role` → `find_master_suffix_from` が role ラベルを辿る |
| `handoff` の後任と引き継ぎファイルの宛先 | 同じ `resolve_master_profile` → `build_master_cmd`（`tako master -<key>` と同一経路） |
| 自動ハンドオフ（#749）の nudge 対象プロファイル | `drive_handoff_nudge` が `pane.role()` を読む |
| GUI 再起動をまたいだ保持 | role は `layout.json` に保存される（`PaneLayout.role`） |

新しい永続状態は 1 つも足していない。応答の `successor_command` が引き継ぎで実際に使われる
コマンドで、`launched_as` が起動時のプロファイル（現在値と違えば「この会話ですでに採用済み」）。

**呼べるのは汎用プロファイル（`projects` 未指定 = `default` / `codex`）で起動した master だけ。**
判定は名前ではなく中身（`is_generic_profile`）で行う。次の 2 つは拒否して直す 1 コマンドを返す:

- **専用プロファイルで起動した master**（`tako master -takodev`）が別へ移ろうとした
  → その master の system prompt は既にそのプロファイルのもので、会話の途中では差し替えられない。
  移るなら `tako orchestrator handoff` で立て直す
- **master の系統（`master_agent`）が食い違う**（codex master が claude 継承のプロファイルを採用）
  → 採用だけ通すと後任が別系統で立ち上がる。`tako orchestrator profiles set <key> --master-agent codex`
  で揃えてから採用する

採用で専用になった master は**起動が汎用のまま**なので、対象を取り違えても採用し直せる。

A/B は `TAKO_1453_LEGACY=1`（同一バイナリで「生成も採用もしない」旧挙動へ戻る）。

### `tako orchestrator spawn`

子 worker を spawn する。

| オプション | 必須 | 説明 |
|---|---|---|
| `--project` | ○ | プロジェクトキー |
| `--prompt` | ○ | worker に渡すプロンプト |
| `--label` | | ペインタイトルのラベル |
| `--agent` | | worker のエージェント CLI（claude / codex / agy。省略時はプロファイルの worker_agent → claude） |
| `--model` | | worker のモデル（agent のネイティブ表記。省略時はプロファイル設定） |
| `--effort` | | thinking / reasoning effort（claude・codex のみ。省略時はプロファイル設定） |
| `--account` | | アカウント名（accounts.yaml のキー。この worker だけ別アカウントで起動する。#504 / #511） |

#### worker は必ず同じタブに置かれる（#1439）

1 グループ = 1 タブで集約監視するのが tako のコンセプトなので、**spawn した worker は
必ず呼び出し元（master）と同じタブ**に入る（応答の `placement` は常に `same_tab`）。
worker が増えて 1 枚あたりの桁数が下限（`min_worker_cols`。既定 60 桁）を割るときは、
**その worker 領域のペインのフォントを自動で縮めて**桁数を確保する。

- 縮めたときは spawn 応答に `font_scale`（倍率）・`font_size`（pt）・`pane_cols`（実桁数）・
  `placement_reason`（人が読む 1 行）が載る。`font_refit` には**同時に縮んだ既存 worker**
  が並ぶ（grid は 1 体足すと既存の列も細くなるため）
- 床（`min_worker_font_scale`。既定 0.6 = 既定サイズの 60%）まで縮めても届かないときは
  床のサイズで置き、`cols_short: true` と実桁数を返す。**spawn は止めない**。
  そうなったら「ウィンドウを広げる / worker を減らす / `--min-worker-cols` を下げる」の
  どれかを選ぶ（理由文にも同じ順で載る）
- worker を閉じて幅が戻ると、残った worker のフォントは**自動で元に戻る**。
  ユーザーが cmd +/- で手で決めたペインは自動縮小の対象外（手の指定が勝つ）
- 別タブへ逃がす旧挙動（#1132）は既定では使わない（A/B の対照 `TAKO_1439_LEGACY=1` のみ）

### `tako orchestrator layout`

worker spawn のレイアウト設定（config.yaml の `spawn_layout`）。全オプション省略で現在値。

| オプション | 説明 |
|---|---|
| `--policy` | `master-reserved`（既定。master の取り分を維持し worker は右側の領域へ）/ `legacy`（従来の右等分割） |
| `--master-ratio` | master 側へ残す取り分（0.1〜0.9。既定 0.5） |
| `--algorithm` | worker 領域内の配置（`grid` = 十字四分割系（既定）/ `spiral` = 縦横交互の半分割） |
| `--min-worker-cols` | worker ペイン 1 枚に保証する桁数（既定 60。`0` = 保証しない / 20〜400） |
| `--auto-shrink-font` | 下限を割るときフォントを自動で縮めるか（既定 `true`。`false` でも別タブへは出さず狭いまま置く。#1439） |
| `--min-worker-font-scale` | 自動縮小の床（既定サイズに対する比率。0.4〜1.0。既定 0.6。#1439） |

応答の `effective_policy` に有効な方針が 1 行で出る（`placement` は常に `same_tab`）。
MCP は `tako_orchestrator_layout` が同名パラメータで 1:1。

プロンプト送達は 2 層構成（Issue #790）。claude worker には**まず受信箱へ直送**する
（claude の Cross-Session Messaging。socket 直送なので画面解析もキー操作も伴わず、
生成中でもキューに入って取りこぼさない。長文もそのまま届く）。使えない環境
（claude が古い / 受信箱を開いていない / codex・agy・Windows）では従来のキー操作経路へ
自動で落ちる。どちらを通ったかは `<data_dir>/persist.log` に `送達: peer …` /
`送達: keys 経路 …` として残る。**受信側には「別の claude セッションから届いた」旨の
定型文が付く**ので、この経路を使うのは worker 宛だけ（master への指示や承認の代行は
従来経路のまま = 人が打った指示として扱われる）。

従来のキー操作経路（フォールバック先）は送達確認ループで行う（Issue #32）:

1. **事前信頼**: spawn 時に `~/.claude.json` の `projects.<cwd>.hasTrustDialogAccepted` を
   立て、初回フォルダの信頼ダイアログ自体を出さない（ダイアログが送信プロンプトを
   消費する問題の根治）。書けなかった場合もダイアログ検出 → Enter 承諾でフォールバック。
   Windows の claude は鍵を作業 dir の `\` を `/` にした形で持つので、鍵はその形で書く
   （`claude_tui::claude_project_key`。#1886。`\` 区切りの鍵は信頼済みと読まれず、確認が通るまで tako mod も読まれない）。
   claude は鍵を自分のプロセスの作業 dir の形で引き、8.3 の短い形を正規化しない（ペインの PowerShell は位置を
   長い形にするのでシェル経由の起動は長い形、直起動・cmd.exe は渡した形）。作業 dir が短い形なら長い形
   （境界 B34 `platform::long_path`）の鍵と渡された形の鍵の両方を書く（`claude_project_keys`。#2843。A/B `TAKO_2843_LEGACY=1`）。
   claude 2.1.346 以降は同じ鍵のドライブ文字を小文字にした形（`c:/…`）でも信頼を書くが、読むのは今までの形だけなので
   （2.1.355 の実測）、tako はその形を書かない（#3148。読む形が変われば `issue2843_windows_claude_trusts_short_cwd` が落ちる）
2. **貼り付けと送信の分離**: プロンプト本体は bracketed paste で入力欄へ貼り、送信の
   Enter は分離した単独キーとして遅延送信する（マルチラインもそのまま渡る。
   改行の 2 スペース平坦化は廃止）
3. **送達検証**: 送信後に入力欄が空へ戻ったことを画面で検証し、残っていれば Enter を
   単独再送する（最大 4 回）

`tako send --await-prompt` / MCP `tako_send_input`（newline つき）も同じループで配送される。

### `tako orchestrator status`

worker の状態を確認する。status は busy / idle / error / gone / unknown。
error（異常停止。#157）のときは応答に `error.kind` / `error.detail` /
`error.recommended_action` が入る（種別は watch の表を参照）。

| オプション | 必須 | 説明 |
|---|---|---|
| `--pane` | ○ | ペイン ID |
| `--session-id` | | claude の session ID |

### `tako orchestrator workers`（レジストリ。Issue #390 / #658）

spawn 済み worker を**ペインの生死と無関係に**列挙する（`<data_dir>/workers.yaml`）。
tako を再起動してペインが消えても、`tmux_session` / `session_id` 経由で
watch / status / report を続けられる。既定は active のみ、`--all` で closed も出す。

エントリの寿命:

| 遷移 | きっかけ |
|---|---|
| active → closed（`close:…`） | ペイン / タブを明示的に閉じた。**`close_reason` に発生源が載る**（#775。下表） |
| active → closed（`superseded`） | 同じペイン番号へ新しい worker を spawn した |
| active → closed（`gone`） | ペインも器（tmux / psmux）も **5 分以上続けて**観測できない（GC。#658） |

明示 close の `close_reason` は**どの経路で閉じたか**を残す（#775）。綴りはペインログの
クローズマーカー（`--- [クローズ: … ] ---`）と**同じ語彙**なので、`workers.yaml` と
persist.log / ペインログを文字列一致で突き合わせられる（正本は
`tako_control::orchestrator::registry::close_reason_for`）。

| `close_reason` | 閉じた操作 |
|---|---|
| `close:kbd` | cmd+W |
| `close:gui` | ペインタイトルバーの × / たまり場カードの kill |
| `close:gui-tab` | タブの × |
| `close:dispatch(cli)` / `close:dispatch(mcp)` | `tako close` / `tako_close_pane`（`, caller=<role>` が付くこともある） |

`v0.8.10` より前に閉じたエントリは旧値 `explicit_close`（発生源なし）のまま残る。
値で分岐する消費側は無いので移行は行わない。**PTY 死亡（`exit`）ではここを倒さない**
——「ペインが消えても worker は生きている」追跡を維持するため（#390）。

**起動の成否（`launch`。#1940）**: spawn は起動コマンドを積んで即返るので、起動の失敗は
`workers` で初めて見える。`launch` = `failed`（`launch_failure` に理由）/ `started`
（会話を検出した・依頼文の到達を確認した）/ `pending`。`launch_failure` は
`agent_exited`（起動コマンドは実行されたがエージェントがすぐ終わってシェルへ戻った。
`launch_exit_code` にシェルが報告した終了コード）/ `command_flow_timeout`（起動コマンドを
送り届けられなかった）。判定はシェル統合の印（OSC 133;C / D）なので、統合が効かない
シェルでは `failed` にならず `pending` に留まる。起動に失敗した worker には `resend_command`
を出さない（依頼文を送る相手が居ない。次の一手は spawn のやり直し）。`worker_status` も同じ
`launch_failure` / `launch_exit_code` を返し、再送の引き金（`prompt_undelivered`）は出さない
（出すと supervisor の自動再送が依頼文を**シェルへ**打ち込む）。

**`prompt_delivery=delivered` の根拠（#1940）**: 送達フローが**到達を確かめたときだけ**
（貼り付けが入力欄へ反映され送信後に空へ戻った / peer 送達の受信を transcript で確認した）。
会話の検出（`session_id`。`claude agents --json` は依頼文が届く前の起動直後に返す）は
「起動した」証拠に留め、猶予内は `pending`・猶予後も到達の記録が無ければ `unverified`。
旧実装は会話の検出で `delivered` を返し、送達フローが諦めた後に `undelivered` へ反転していた。

**宣言したモデルと実際のモデル（#1638）**: `model_declared`（= 従来の `model`。spawn の宣言）と
`model_actual`（実際に使われたモデル）を分けて返す。`model_actual` は claude の transcript の
**最初の assistant 行の `message.model`**（API が返した解決後の名前）で、GUI の定期スキャン
（spawn 直後は即時）・`workers`・`worker_status` のどれかが見つけた時点で確定し、以後は書き換えない。
`model_check` = `match` / `mismatch`（`warnings` に「宣言 X → 実際 Y（アカウント A の
entitlement…）」の 1 行。persist.log にも `[orchestrator] worker=… pane=…` で 1 行）/ `pending`
（まだ最初の応答が無い = spawn 直後。`model_actual` は null）/ `undeclared`（宣言なし = CLI 既定）/
`unverifiable`（`opusplan` 等で比べられない）/ `not_observed`（codex / agy。マトリクスの
`worker_model_actual` が degraded = 宣言だけ）。tako mod の `$.session.model()` は「宣言を返すのか
解決後を返すのか」が確かめられていないので使わない（mod の報告からは transcript の置き場 =
設定 dir だけを借りる）。委任台帳（ledger）にも同じ値を `model_actual` として書き、`stats` は実際の
モデルで数える（確かめられなかったものは宣言で別の行 = `model_source: declared`、宣言と違った件数は
`mismatched`）。A/B は `TAKO_1638_LEGACY=1`（実際のモデルを採らず、宣言で集計する修正前）。

GC は `workers` の列挙のついでに走る（別コマンドは要らない）。**1 回の観測では倒さない**
——器の列挙が一時的に失敗した・アプリ再起動直後でペインがまだ揃っていない、といった
過渡状態で生きている worker を落とさないため、`dead_since` を刻んでから確認期間を待つ。
closed にしても `resume_command` / `report --worker` / `workers --all` は引けるので、
突然死からの復旧材料（#390）は失われない。

### `tako orchestrator resume <worker_id>`（突然死からの復旧。#390 / #2470）

worker_status / watch（`WORKER_DEAD`）/ workers の `resume_command` がこの 1 行。**死んだ worker のペインの
シェルで打つ**（master は `tako_send_input` で送る）。表示用の案内は #322 どおり素の `tako …` だが、
**無人の経路（supervisor の自動復旧 `recover_dead`）は PATH に頼らない**: 打ち込む先のシェルの PATH の先頭に
`orchestrator resume` を知らない古い `tako`（開発用の `target/release/tako` 等）が居ると必ず落ちるので、
動いている tako と同じ場所の CLI（実行中バイナリの隣 = `tako_cli_path::current_cli`）を絶対パスで、
方言どおりにクォートして打つ（PowerShell は `& '<path>' orchestrator resume N`。隣に CLI が無い `cargo run` 等だけ
素の `tako`。`registry::unattended_resume_line`）。なお `supervisor_loop` は #401 から製品コードの呼び手が無い
（`auto_resume_dead` は設定と状態表示だけ）ので、いまの本番で無人の打ち込みは起きない。CLI がレジストリの spawn の記録（project / label / cwd / model / effort /
spawn した master のプロファイル）から、GUI の復元・`tako sessions resume` と同じ
`resume_launch::worker_resume_launch`（spawn の `build_worker_cmd_in` に会話 ID を渡す）で起動コマンドを組み、
MCP の設定ファイル（#2412 の `--settings`）を書いて、**このシェルのプロセスを置き換えて**起動する。
新しいペインは作らないので、ペイン番号での追跡（watch / report / worker_status）はそのまま続く。GUI は要らない。

- アカウントは会話の記録がある設定 dir へ寄せる（記録が既定の `~/.claude` なら `unset CLAUDE_CONFIG_DIR`。
  親のシェルが別アカウントの値を持っていても会話の在る側で開く = #652）
- 作業 dir（worktree）が消えていれば起動せずに止まる。会話 ID 未検出・claude 以外・知らない worker ID も理由で止まる
- #2470 より前に spawn した worker（`WorkerEntry.profile` が無い）は既定プロファイルで組み、`警告:` を出す
- 新しいペインで開き直したいとき（ペインごと消えた closed の worker 等）は、そのペインのシェルで同じ 1 行を打つか、
  `tako sessions resume <会話 ID>`（新しいペインを分割する。こちらは GUI が要る）
- A/B は `TAKO_2470_LEGACY=1`（修正前の案内 `cd <cwd> && claude --model … --effort … --resume <id>` を出し、
  この CLI もそれをそのまま走らせる）

### `tako orchestrator watch`

worker が停止するまでブロックし、結果を出力する。Monitor から呼ばれる想定。

| オプション | 必須 | 説明 |
|---|---|---|
| `--pane` | ○ | ペイン ID |
| `--session-id` | | claude の session ID |

出力形式:
- `WORKER_IDLE: tako:<pane> (ctx NN%)` — 完了 / 入力待ち
- `WORKER_ERROR: tako:<pane> (<種別>)` — 既知の異常（API エラー・usage limit 等）で停止（#157）。
  続く行に `detail:`（検知した画面上の行）と `action:`（推奨リカバリ）が付く
- `WORKER_STALLED: tako:<pane>` — 停滞: 実行中子プロセスなし + 画面の busy パターンなし（#224）。
  続く行に `detail:` と `action: check_and_resume` が付く
- `WORKER_GONE: tako:<pane>` — ペイン消滅

WORKER_ERROR の種別と推奨リカバリ（`worker_status` の `error.kind` /
`error.recommended_action` と同一）:

| 種別 | 意味 | action | リカバリ |
|---|---|---|---|
| `api_error` | 一時的な API エラー（接続断等）で停止 | `resume` | 続行指示を send_input で再送 |
| `usage_limit` | usage limit 到達で停止 | `wait_reset` | 解除時刻まで待ってから続行指示 |
| `limit_dialog` | rate limit 起因の選択ダイアログ（codex のモデル切替等）で停止 | `respond_dialog` | ダイアログの選択肢に応答 |

`worker_status` は `has_running_children`（ペインのシェルの配下で実行中の子プロセスがあるか。器ありは器のセッションの
ペイン、器なしは PTY 直下の子（ペインのシェル）を根に、**シェル自身を除いた子孫**を数える = #2804。agent の TUI も
シェルの子なので、生きている間は true・agent が終わってシェルだけ残ったら false）と
`collapsed`（TUI 折りたたみ状態か）も返す。`collapsed` が true のとき read の画面テキストは
不完全な可能性があるため、`has_running_children` と `status` フィールドを優先的に使うこと

## MCP ツール

master（または任意の claude エージェント）から使える MCP ツール:

| ツール | 説明 |
|---|---|
| `tako_orchestrator_projects` | プロジェクト管理（list / add / remove。**add は専用プロファイルも作る** = #1453） |
| `tako_orchestrator_adopt` | 走っている master を専用プロファイルへその場で寄せる（立て直さない。#1453） |
| `tako_orchestrator_profiles` | プロファイル管理（list / show / set。モデル・effort・worker_agent / agent_* の設定と解除、ctx_threshold / auto_handoff（#749）） |
| `tako_orchestrator_self` | 自分の pane / tab / ctx% / 引き継ぎ閾値の取得（`ctx_over_threshold` が true なら引き継ぎ時。比べる値は `ctx_judged_percent` = `ctx_percent` と自動圧縮の窓に対する `ctx_compact_percent` の大きいほう。#3144） |
| `tako_orchestrator_handoff` | 後任 master への引き継ぎ（管轄プロジェクトの引き継ぎを読んで spawn。前任ペインは後任が閉じる） |
| `tako_orchestrator_handoffs` | 引き継ぎファイルの管理（list / show / write / migrate。#915） |
| `tako_orchestrator_spawn` | worker の spawn（agent パラメータで claude / codex / agy を選択） |
| `tako_orchestrator_worker_status` | worker の状態確認（codex / agy は画面推定。異常停止は status=error + error.kind / recommended_action（#157）。停滞は status=stalled + stalled.detail / recommended_action（#224）。has_running_children / collapsed フラグ付き） |

既存の tako MCP ツール（`tako_read_pane` / `tako_send_input` / `tako_close_pane` 等）
と組み合わせて worker のライフサイクルを管理する。

## master の自動ハンドオフ（Issue #749）

master のコンテキストが埋まると判断が劣化する。tako は `/compact` を自動実行せず
（会話の文脈が飛んで「話が通じなくなる」）、**新しい master へ乗り換える**。

流れは 4 手で、**ユーザーは何もしなくてよい**:

1. tako が master ペインの ctx% を見張り、閾値（既定 60%・50〜60% で設定可）を
   超えたら `【tako 自動通知】…` をそのペインへ送る
2. master が引き継ぎを今の状況で書き直し（**プロジェクトごとに 1 ファイル** =
   `<data_dir>/orchestrator/handoff/projects/<project-key>.md`。プロジェクトに紐付かない
   運用知識だけを `handoff/<プロファイル>.md` へ）、`tako_orchestrator_handoff` を呼ぶ
3. 後任 master が同じタブ・同じ role・同じプロファイルで立ち上がり、引き継ぎファイルと
   実態（`tako_orchestrator_workers` / `tako_list_panes`）を突き合わせて「引き継ぎ完了」を報告する。
   **起動は `tako master -<プロファイル>` と同一経路**なので、モデル・effort・アカウント・
   master system prompt はプロファイルの master 設定がそのまま効く（worker 用の
   `worker_agents` は使わない）。`TAKO_ORCHESTRATOR_ROLE` も CLI と同じ `master:<プロファイル>`
   形式で入るので、後任の `tako orchestrator self` は自分のプロファイルを正しく返す（#761）
4. 後任が前任ペインの入力欄を確認（ユーザーの未送達の指示が残っていないか）してから
   前任ペインを閉じる

**閉じるのは後任だけ**なので、後任の起動に失敗しても前任の master は失われない。

**前任と後任が互いを閉じ合わない**（#2330 / FR-2.24.19）。10/18 に、送達の偽陰性
（狭いペインで長い本文の先頭が入力欄から流れ、届いたのに `gave_up`）を見た前任が後任を
閉じ直し、同時に後任が手順どおり前任を閉じて、タブから master が消えた。いまは:

- 送達フローは画面で確かめられずに諦める前に、**後任の会話記録**に引き継ぎ文が入ったかを
  見る（入っていれば `delivered` / 顛末 `received`。FR-2.24.18）
- 後任が受け取った後は、前任（ほかの master）からその後任を閉じる close を **force でも**断る
- 閉じるとタブにそのプロファイルの master が残らない master 同士の close も **force でも**断る
  （相互 close の 2 本目は必ずこれに当たる = 2 本のうち通るのは 1 本だけ）
- ただし**後任が自分の前任を閉じる close はタブの人数に関係なく通す**（`--tab` で別タブに立てた
  後任・後から別タブへ動かした後任でも前任を幽霊にしない）
- 人が画面から閉じる経路・自分のペインを閉じる close・role を名乗らない CLI は従来どおり

後任が受け取っていないように見えるときの確かめ方（`tako_read_pane` の `delivery` /
`mod_turn` / 画面 → もう一度読む → 送り直すのは `tako_send_input`。閉じ直さない）は
guide `handoff` にある。

### 引き継ぎの置き場はプロジェクト単位（Issue #915）

引き継ぎは**プロジェクトごとに 1 ファイル**。汎用プロファイル（`default` 等）は複数の
master が別々のミッションで使うため、プロファイル単位の 1 ファイルだと全プロジェクトの
知識が積み上がり（実測 528 行 / 62KB）、後任は自分と無関係な長文を最初に読まされていた。

| 置き場 | 中身 | 後任へ渡るか |
|---|---|---|
| `handoff/projects/<project-key>.md` | そのプロジェクトの引き継ぎ（進行中タスク・worker と pane・未完の判断・次の一手） | **管轄している master の後任にだけ** |
| `handoff/<profile>.md` | プロファイル運用メモ（共通置き場）。プロジェクトに紐付かない作法・ユーザーの好み・アカウント運用 | 常に |
| `handoff/archive/<profile>-pre915-N.md` | 移行前の原本（退避。消さない） | 渡らない |

**管轄の判定**は次の順（応答の `jurisdiction_source` にどれで決まったかが出る）:

1. `tako_orchestrator_handoff` の `projects` 引数（`tako orchestrator handoff --projects a,b`）
2. プロファイルの担当プロジェクト（`tako orchestrator profiles set <名前> --projects a,b`）
   \+ 同じタブで稼働中の worker のプロジェクト
3. 稼働中 worker のプロジェクトだけ
4. どれも無い（`unresolved`）→ **本文は貼らず**、置いてあるファイルの一覧とパスだけを
   後任へ渡す（無関係な全文で後任の文脈を食わない）

運用メモが 80 行を超えると `self` / `handoff` の `warnings` に「プロジェクト固有の内容を
projects/ へ移せ」が出る（肥大の再発防止）。

```bash
tako orchestrator handoffs list                       # 置いてあるファイルの一覧（行数・書式・警告）
tako orchestrator handoffs show --project tako        # 1 件を読む
tako orchestrator handoffs write --project tako --content "..."  # 1 件を書く（標準入力も可）
tako orchestrator handoff --projects tako,hero-cpp    # 管轄を明示して引き継ぐ
```

#### 旧形式からの自動移行（手動移行はしない。#916）

プロファイル単位の混在ファイルは**自動で**プロジェクト単位へ移る。発火点は 2 つ:

1. `tako setup` の実行時（誰の環境でも setup 一発で最新形式になる）
2. master が引き継ぎを読む / 書く経路（`tako_orchestrator_self` /
   `tako_orchestrator_handoff`）で旧形式を検知したとき

割り方はトップレベルの `##` 見出し単位で、持ち主は マーカー（`<!-- tako:project: <key> -->`）
→ 見出しに出てくるプロジェクトキー → 見出しの語とキーの先頭要素の一致（`## 【bunpoushi 移行】`
→ `bunpoushi-migration`）の順に決める。**本文からキーを探すことはしない**（`tako` のような
キーはどの断片にも出てくるため、実測で 6 プロジェクトが誤ヒットした）。
担当プロジェクトがちょうど 1 つのプロファイルは、見出しの無い先頭断片もそのプロジェクトへ移る。

安全側の性質は 4 つ: **冪等**（何度実行しても同じ）/ **原本を消さない**（`handoff/archive/` へ
退避してから書き換える。退避できなければ移行しない）/ **実施が見える**（応答の
`handoff_migration` と setup の `[migrated]` 行）/ **持ち主不明の断片を捨てない**
（共通置き場 = 運用メモへ残す）。

### 引き継ぎファイルの書式（Issue #792）

引き継ぎファイルは **2 節**に分ける。pane / tab 番号はこのマシンでしか意味を持たないので、
知識に混ぜたまま別マシンへ持ち込むと後任が**存在しないペイン**へ指示を出す（#513 の設定共有で
現実に起きる事故）。

```markdown
# master 引き継ぎ（profile: takodev）

## 知識（マシン非依存）
決定事項とその理由 / ユーザーの方針・好み / 残タスクとその意図 / 調べて分かったこと。
pane / tab 番号は書かない

## 実行状態（このマシン限定）
spawn 済み worker とその pane と依頼内容 / 開いているペイン / 実行中のもの。
別マシンでは丸ごと無効になる前提で書く
```

見出しは表示言語に合わせて英語（`## Knowledge (machine-independent)` /
`## Runtime state (this machine only)`）でもよい。判定は寛容で、番号付き（`## 1. 知識…`）・
半角括弧・強調（`**…**`）・語尾の省略（`## 知識`）も同じ節として認識する。

- **旧書式（節なし）もそのまま読める**。`tako_orchestrator_handoff` は書式に関係なく
  **渡すファイルの全文を後任へ渡す**。旧書式のときは「番号への参照はすべて実態で確認しろ +
  次の更新で 2 節へ書き直せ」が後任プロンプトに付くので、自然な更新で新書式へ移る
  （節の書式は一括変換しない。置き場だけが #915 で自動移行される）
- 新書式のときは節ごとの扱い（知識 = そのまま前提にしてよい / 実行状態 = 必ず実態で確認）が
  後任プロンプトに付く
- いま自分のファイルがどちらかは `tako orchestrator self` の `handoff_format`
  （`sectioned` / `legacy` / 未作成なら null）と `handoff_sections`、
  プロジェクト側は `project_handoffs` の各エントリの `format` で分かる。
  `tako orchestrator handoff` の応答は渡した全ファイルをまとめた `handoff_format`
  （新旧が混ざっていたら `mixed`）と `handoff_sections` を返す
- 書式の正本は `tako_core::handoff`（`section_of_line` / `split_handoff` /
  `project_handoff_template` / `profile_memo_template`。見出し定数は master system prompt と
  同期していることを単体テストが拘束）

```bash
# 今の閾値と超過状態を見る（master 自身が使う）
tako orchestrator self

# 閾値を 55% に下げる（プロファイル単位）
tako orchestrator profiles set default --ctx-threshold 55

# 自動通知を止める（手動の tako orchestrator handoff は使える）
tako orchestrator profiles set default --auto-handoff false
```

自動通知を送った記録は `<data_dir>/supervisor.log` に残る（`action=ctx_handoff_nudge`）。
GUI からは設定画面（⌘,）→ プロファイル → 「自動ハンドオフ」でも同じ設定を変えられる。

## リミット後の自動復帰（Issue #813）

5 時間制限・週次制限に当たったエージェントは、リセットまで止まったまま人間の再開操作を
待つ。**ペイン単位でオプトイン**しておくと、リセット時刻を過ぎたところで tako が
そのペインの作業を再開させる。オーケストレーション配下の worker を面倒見る
supervisor（#401）とは別物で、**どのペインでも使える**（master 自身でも、ユーザーが
自分で立てたエージェントでも）。

```bash
# 今のペインの状態を見る（既定 OFF）
tako limit-resume

# 有効にする / 戻す
tako limit-resume on
tako limit-resume off

# 別のペインを指定する / 全ペインを一覧する
tako limit-resume on --pane 12
tako limit-resume --all
```

GUI では**ペインの右クリック**に「リミット後の自動復帰を有効にする」が出る。
有効なペインはヘッダに小さなループアイコンが付き、上限で止まって待機しているあいだは
色が濃くなる。設定は layout.json に載るので再起動しても残る。

発動するのは**上限由来の停止だけ**で、次の条件をすべて満たしたときに限る:

- 上限の対処ダイアログが出ている、または上限メッセージのまま止まっている
- 画面が一定時間まったく変化していない（生成中に割り込まない）
- リセット時刻 + 数分の安全マージンを過ぎた（時刻が読めなければ初観測から 15 分待つ）
- 入力欄に人間の打ちかけた指示が無い
- このエピソードの試行が 3 回未満（無限リトライしない）

動作は 2 通り。**ダイアログが出ていれば**「解除まで待つ」相当の選択肢を**ラベル一致で**
確定する（`Upgrade to Max 20x` や `Continue with usage credits` のような課金・モデル変更を
伴う選択肢は拒否リストで構造的に弾くので、並び順が変わっても掴まない。安全な選択肢が
無ければ何も送らずに諦める）。**ダイアログが無ければ**継続を促すナッジを送達確認つきで送る。

permission ダイアログ・plan 確認・API エラー・普通の idle では**発動しない**。

実行と結果は `<data_dir>/supervisor.log` に `action=limit_autoresume` で残る
（自動ハンドオフの `ctx_handoff_nudge` と同じファイル）。いま何を待っているかは
`tako limit-resume` の `state`（停止の型・復帰予定時刻・試行回数・直近の結果）で分かる。

MCP は `tako_limit_resume` が 1:1 対応。`tako list` / `tako read` /
`tako orchestrator worker-status` にも状態が載る。

### プロファイル既定で効かせる（Issue #822 / #1140）

長時間の自律運転では「立てるたびに手で ON」が最後の人間依存点になる。
プロファイルに `limit_resume` を持たせると、そのプロファイルで立つペインが
**最初から有効**になる。効く先は 2 つ:

- **master / solo 本人のペイン**（`tako master -<名前>` / `tako solo -<名前>`）と
  **引き継ぎ（`tako orchestrator handoff`）で立つ後任 master**、
  **会話を引き継いだセッション再起動**（#1140）
- **そのプロファイルから spawn した worker**（#822）

```bash
# プロファイル既定を ON にする（以後この名前で立つ master / solo / worker が対象）
tako orchestrator profiles set myprofile --limit-resume true

# 既定へ戻す（= 無効。ペイン単位のオプトインだけになる）
tako orchestrator profiles set myprofile --clear-limit-resume

# この worker だけ個別に指定する（プロファイル既定より優先）
tako orchestrator spawn --project tako --prompt "..." --limit-resume true
tako orchestrator spawn --project tako --prompt "..." --limit-resume false
```

解決順は worker が **spawn 引数 → プロファイル → 無効**、master / solo 本人が
**プロファイル → 無効**（本人には spawn 引数に相当する入口が無い）。
`--limit-resume false` は「未指定」ではなく**明示 OFF** なので、プロファイルが
ON でもその worker だけ切れる。

**ON を勝手に OFF へは戻さない**: 人が `tako limit-resume on --pane N` で有効に
したペインは、あとから master の role を貼り直しても有効のまま
（#813 のペイン単位オプトインを壊さないため、配るのは「ON にする」方向だけ）。

適用されたかは 4 か所で読める:

- `tako limit-resume --pane <master のペイン>` の `enabled`（本人ぶん）
- `tako orchestrator handoff` の応答の `limit_resume`（後任ぶん）
- `tako orchestrator spawn` の応答の `limit_resume` / `tako orchestrator workers`
  の各行の `limit_resume`（ペインが居ないときは `null`）
- `tako orchestrator worker-status` / `tako read` / `tako list` の `limit_resume`
  （ヘッダのループアイコンも同じペイン属性を読む）

GUI は設定画面（⌘,）→ プロファイル → 「リミット後の自動復帰」。
`tako orchestrator profiles show` は実効値を 2 本返す:
`resolved_master_limit_resume`（master / solo 本人）と `resolved_limit_resume`（worker）。
どちらも未設定なら false。

**solo プロファイルでは worker へは配られない**（solo は worker を spawn しないため）。
効くのは `tako solo` で立てた本人のペインだけで、`profiles list` / `show` / `set` が
その旨を注意として返す。

A/B は `TAKO_1140_LEGACY=1`（#1140 前 = worker にだけ配る挙動へ戻る）。

### claude 自身の自動続行との関係（#1140 の実物調査）

claude 2.1.258 は**上限の API エラーを受けた時点で自分でも「解除を待って続行する」
段取りに入る**（ダイアログを出さずに arm する。設定キーは `autoContinueAtUsageLimit`
= 未設定なら ON）。ただし続くのは**同じ claude プロセスが生きているあいだだけ**で、
プロセス終了・`esc` / `Ctrl-C`・人が入力を送信・`/clear`・会話の resume・アカウント
切替で解除される。連続の張り直しは 2 回まで、解除が 24 時間より先だと自動では張らない。

つまり上流の自動続行は**あるが当てにはできない**ので、tako 側の自動復帰（#813）は
そのまま必要。逆に、両方が動いても衝突はしない（tako は解除時刻を過ぎてから撃つので、
上流が先に再開していればもう上限で止まっていない）。

なお、上限ダイアログの `Stop and wait for limit to reset`（値 `cancel`）は
**自動続行を arm しない**（継続が既にキューへ入っているか episode が stale のときは
解除し、それ以外はメニューを閉じるだけ）。arm する選択肢は別項目の
`Wait here, then continue automatically …`。codex 0.153.0 と agy 1.1.27 には
相当する仕組みが無い（`tako agent-support --agent codex` の
`limit_autocontinue_upstream` が根拠つきで宣言している）。

## 品質パイプライン（全プロファイル共通）

6 PR 横断レビュー（2026-07-03）で得た運用知見を、Issue #100（2026-07-07）で
default system prompt の「品質パイプライン」として手順・型に再構成した。
プロファイル固有のモデル振り分け（`delegate_guidance`）とは独立で、
全 master に常に適用される。ブロックと役割:

| ブロック | 内容 |
|---|---|
| `task-intake` | 依頼の列挙 → 1 worker = 1 成果物の割り当て（統合の例外 = 同一ファイル / パイプライン依存 / リポ変更なし、の閉じたリスト）→ 並列/直列判定 → 分担計画の提示と同ターン spawn |
| `worker-prompt-template` | worker プロンプトの必須の型（Task / Background / Scope / Constraints / 受け入れ条件 / 検証手順 / Git / 証拠つき報告様式）。根因先行（バグは再現・根因を Background に書いてから委任）・要件密着タスクの転記ルール込み |
| `acceptance` | 完了報告の受け入れ検査: 受け入れ条件×証拠の突き合わせ → diff スポットチェック →「A を B に」系は実コード確認 → 機械検証不能領域は操作ログ/スクショ必須（無ければ「未検証」報告）→ 差し戻しは欠陥リストで・2 回失敗で方針再考 → Closes 判断は master |
| `quality-ops` | 横断規律: 同一ファイル直列化 / 複数 PR 後の統合レビュー worker / done = push → PR → merge まで |
| `monitoring` | WORKER_IDLE 空振り対策（通知を鵜呑みにせず read_pane で確認・thinking 中の respawn 禁止・立て直し条件は閉じたリスト） |

カスタム `master-system.md` / profiles の `system_prompt` を使っている場合は
これらの更新が反映されない（setup changelog rev 5 の guided 手順が
prompt_blocks への移行を案内する）。worker 側の品質ゲートは setup が配る
CLAUDE.md セクションテンプレート `06-completion-verification` が対になる。

## 個人環境のルール（prompt_blocks.append）と自動分割（#1477）

プロファイルの `prompt_blocks.append` は「この環境固有のルール」を system prompt の末尾へ足す口で、
値が `~/` で始まればファイルとして読まれる（既定の置き場は
`<data_dir>/orchestrator/local-rules.md`）。

system prompt の予算 24 KB のうち **tako が作る部分は 18.5 KB 以内**に抑えてあり、
残り **5.5 KB** がこの追記の取り分。これを超える追記は `tako migrate run`
（= `tako setup` と GUI / master / CLI の起動時に自動で当たる）が**見出し境界へ
`<!-- tako:on-demand -->` を 1 行入れて**常時部と on-demand 部に分ける。

- **常時部**（区切りの手前）= 毎ターン prompt に載る
- **on-demand 部**（区切りの後ろ）= `tako orchestrator guide local-rules` /
  MCP `tako_orchestrator_guide({ topic: "local-rules" })` で引く。prompt には
  見出しを並べた**索引 1 行だけ**が自動生成で載る（索引はファイルへ書かない）
- **内容は 1 文字も消えない**（増えるのはマーカー行 1 本だけ・旧ファイルは `.pre-v1.bak`）。
  自分で区切りを置けばそこが優先され、自動の移行は二度と触らない
- **区切りのあとで常時部が伸びて取り分を超えたら（#1981）**、`tako migrate`（status）が
  `files[].state = proposed` で「N バイト超過・区切りを M 行目の『## X』の前へ上げる案」を出す。
  どこまでを常時に残すかは利用者の判断なので、**自動の発火点（setup / 起動時）は動かさない**。
  利用者が承認したら `tako migrate run`（MCP `tako_migrate` の run）で見出し境界へ上がる
  （区切りの行を除く本文はバイト単位で同じ・旧内容は `.pre-v2.bak`）。master は案を見たら
  自分で run せず、`tako todo` で利用者へ判断を回す
- 上げても収まらない（常時部に題名以外の見出しが無い / 先頭の節だけで超過）ときは、案内
  （`approvable: false`）だけが出て区切りは動かない。`tako context-budget check` も
  「区切りを何行上へ動かすか」を具体値で返す

委任の判断材料（プロファイルの `delegate_guidance` と ledger 由来の既定）も同じ理由で
prompt から外れ、`tako orchestrator guide delegation` で引く形になっている。

## system prompt のカスタマイズ

デフォルトの system prompt はバイナリに埋め込まれている。カスタマイズしたい場合は:

```
~/Library/Application Support/tako/orchestrator/master-system.md
```

にファイルを配置する。このファイルが存在すれば、デフォルトより優先して使われる。

## ユーザー向けタスク（`tako todo`。Issue #1450）

**人がやること**の一覧。AI の承認待ち・生成物のレビュー・権限の確認・宣伝投稿のように
**ユーザーの手が要る**ものを master / worker が起票し、ユーザーが PC でもスマホでも片付ける。
AI 自身のタスク（`tako task checkpoint` / `gate` = #242 / #244）とは名前空間が別
（id も `task-N` / `u-N` で目で区別できる）。

```bash
tako todo list                  # 未完了の一覧 + 件数
tako todo show u-1              # 本文・添付・返答・配送状態
tako todo respond u-1 --decision needs_change --comment "サムネの文字を大きく"
tako todo done u-1              # 片付いた / dismiss なら「やらない」
```

- **起票するのは master / worker**（MCP `tako_todo` の `action=add`）。
  起票元（プロファイル・会話・ペイン）は自動で入るので、返答の戻り先は指定しない
- **worker の起票は spawn 元の master へ戻る**（#1466）。戻り先は
  「呼び出し元が名乗った master → ペインの role ラベル → **spawn 元**（`spawned_by` の枝）
  → その project を管轄するプロファイル（**一意のときだけ**）」の順に解く
- **解けなければ `default` へ落とさない**（#1466）。配送は `failed` +
  `宛先不明: …` の理由で残る（無関係なプロファイルの master へ黙って届くより良い）。
  role も spawn 元も無いところ（素のシェル・solo）から起票したいときは
  `TAKO_ORCHESTRATOR_ROLE=master:<profile>` を名乗って呼ぶ
- **返答は起票した master の入力欄へ届く**（`【ユーザー返答】todo u-N …`）。
  その master が閉じていれば、同じプロファイルの master を**新しいタブで起動**して
  初回メッセージにタスク本文 + 返答を載せる。顛末は `tako todo show` の `配送:` 行
  （`sent` / `launched` / `delivered` / `failed` + 理由）
- **判断は 4 つ**。`approve` / `reject` は閉じ、`needs_change` / `answered` は
  **open のまま**残る（AI 側の作業がこれから続くので、閉じると直した物を見てもらう先が消える）
- 新しく起票されると共有の通知欄に 1 行出る（`TAKO_1450_LEGACY=1` で旧挙動 = 無言）。
  戻り先の解き方の A/B は `TAKO_1466_LEGACY=1`（worker の起票が `default` へ落ちる旧挙動）
- 置き場は `<data_dir>/orchestrator/user-tasks.yaml`（`tako migrate` の番地に載っている）
- master 側の作法は `tako orchestrator guide user-tasks`。
  **引き継ぎファイルの「ユーザー確認待ち」はこの機能へ移す**（会話や md に溜めない）

同じものを **PC の右パネル**（`tako panel --show --view tasks` = #1450 B2）と
**スマホ**（PWA の `#/tasks` = #1450 B3）からも読める。どちらもこの CLI / MCP と
同じ 1 実装（`Request::UserTask`）を叩くので、どこから片付けても結果は同じ。

## 手順書（`tako orchestrator guide <topic>`。Issue #1154）

system prompt は**長寿命セッションが起動した瞬間に払う固定費**なので、
既定 blocks には「常に握っておく規則」と「手順を引く条件」だけを置き、
**手順の全文は topic ごとに外へ出して必要なときだけ引く**。

- 正本は `crates/tako-control/src/orchestrator/guides/*.md`（本文）と
  `orchestrator/guide.rs` の `GUIDES`（topic 名・見出し・由来ブロック）。
  移送ぶんの本文は**移送前のブロックと byte 一致**（要約も言い換えもしない）
- 引くのは CLI `tako orchestrator guide <topic>` / MCP `tako_orchestrator_guide`。
  どちらも `guide::json` の 1 本を通る。`topic` 省略で一覧 + サイズ
- プレースホルダ（`{CTX_THRESHOLD}` / `{TAB_NAMING_CONVENTION}` / `{{platform_notes}}`）は
  prompt と同じ `Profile::render_prompt_placeholders` で解決してから返る。
  プロファイルは 明示指定 → 呼び出し元の `TAKO_ORCHESTRATOR_ROLE` → `default` の順
- `handoff` は `behavior` の項目 8 を切り出した**派生 topic**（`restores` が空）。
  閾値超過は master が最も頻繁に踏む経路なので、10 KB の `behavior` 全文を
  引かずに済むよう単独で取れるようにしてある
- **移送ではない新しい topic を足す道**（`restores` が空 + 新規本文）も開いている。
  #1004 の `remote`（リモートフォルダ / SSH の手順）がその 1 本目で、prompt 側は
  master の topic 表 1 行 + solo の `### Remote / SSH` 節だけ
  （`tako context-budget` 実測で master +83 B / solo +242 B）。
  本文は `tests/fixtures/guides_added_after_1154.md` へ **1 文字も変えずに宣言**する
  （宣言していない行は今までどおり「創作」として落ちる）。番犬は
  `crates/tako-control/tests/remote_guide.rs`（topic の消失 / トリガーの消失 /
  トリガーが手順を抱えていないか・prompt が予算内か）

- **環境から組み立てる動的 topic**（`GuideBody::Dynamic`）は本文が tako のリポジトリに
  無いので移送の番犬の対象外。`delegation` / `local-rules`（#1477）に加え、#1571 で
  `platform`（この環境で使えない・機能が落ちる操作の理由の全文。対応マトリクスの生成物）が
  入った。prompt 側に残るのは**件数と引き方だけ**で、Windows の `platform` 片は
  4110 B → 412 B になった（縮退を 1 件足すたびに prompt が伸びる構造をやめた）

### 触るときの不変条件

- **ブロック名は消さない・改名しない**（`prompt_blocks.disable` / `override_blocks` が
  ユーザーのプロファイルで名指ししている）。本文を移すときも名前と案内文は残す
- **本文を削るなら fixture も同じ PR で更新する**。
  `crates/tako-control/tests/prompt_guides.rs` が移送前テンプレート全文
  （`tests/fixtures/system_prompt_before_1154.md`）と突き合わせて欠落ゼロを拘束する
- **prompt を短くするときは折り返しでキーフレーズを割らない**。既存テストが
  `five steps` / `one worker per deliverable` / `next clean break` を**行内**で探す
- 手順が書かれていることを確かめる番犬は `guide::master_corpus()`
  （prompt + 全 topic）を見る。prompt だけを見ると記述の存在を見落とし、
  「prompt に無いから足す」で量が戻る
- 予算は `tako_core::context_budget::SYSTEM_PROMPT_MAX_BYTES`（24 KB）。
  超過は `tako context-budget` の `proposals` が **block 別のバイト数**で出す
  （`prompt_blocks.append` は解決したファイル名で名指しする）
