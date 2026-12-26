//! 移行登録簿の被覆と、スキーマ変更の検出（Issue #916 要件 1・4）
//!
//! **狙い**: 設定・データファイルのスキーマを変えた人がマイグレーションを
//! 書き忘れたら、レビューの目ではなく**テストが落ちて**気付くこと。
//! `config_share::catalog` の被覆テスト（#513）と `platform::support::MATRIX` の
//! T1（#515）と同じ考え方を「永続ファイルのスキーマ世代」に適用する。
//!
//! ## 2 本立てにしている理由
//!
//! - **被覆**: 共有分類カタログが「設定ファイル」と宣言しているものは、
//!   移行の番地（`SchemaId`）にも載っていなければならない。片方だけに足すと
//!   「共有はされるが移行はされない」ファイルができる
//! - **指紋**: 永続構造体のフィールド集合を固定する。フィールドを増減・改名した
//!   PR はここが落ちるので、`target_version` を上げて `Step` を足したか、
//!   （serde の default / alias で旧ファイルがそのまま読めるので）移行が要らないか、
//!   のどちらかを**明示的に**選ぶことになる

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use tako_control::migrations;
use tako_core::migration::SchemaId;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("リポジトリルートを解決できない")
        .to_path_buf()
}

/// 登録簿は全種別を 1 回ずつ持ち、識別子は往復する
#[test]
fn 登録簿は全種別を網羅する() {
    let ids: BTreeSet<&str> = migrations::SPECS.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(
        ids.len(),
        migrations::SPECS.len(),
        "識別子が重複している: {ids:?}"
    );
    for id in SchemaId::all() {
        assert!(
            migrations::spec(*id).is_some(),
            "{} が登録簿に無い（tako-control::migrations::SPECS へ 1 行足す）",
            id.as_str()
        );
    }
}

/// 共有分類カタログが「設定ファイル」と宣言しているものは移行の番地にも載っている。
///
/// 対応表をここに置くのは、カタログのパス（`orchestrator/projects.yaml`）と
/// 番地（`SchemaId::Projects`）が 1:1 で対応することを人が読める形で固定するため
#[test]
fn 共有対象の設定ファイルは移行の番地にも載っている() {
    // (カタログ上のパス, 対応する番地)。カタログ側だけに足したらここで落ちる
    const MAPPING: &[(&str, SchemaId)] = &[
        ("settings.json", SchemaId::Settings),
        ("layout.json", SchemaId::Layout),
        ("sessions.yaml", SchemaId::Sessions),
        ("workers.yaml", SchemaId::Workers),
        ("recent.json", SchemaId::Recent),
        ("acceptance_gates.yaml", SchemaId::AcceptanceGates),
        ("task_checkpoints.yaml", SchemaId::TaskCheckpoints),
        ("config-share.json", SchemaId::ConfigShare),
        ("lid-guard.json", SchemaId::LidGuard),
        ("orchestrator/config.yaml", SchemaId::OrchestratorConfig),
        ("orchestrator/projects.yaml", SchemaId::Projects),
        ("orchestrator/accounts.yaml", SchemaId::Accounts),
        ("orchestrator/profiles/", SchemaId::Profiles),
        ("orchestrator/solo-profiles/", SchemaId::SoloProfiles),
        ("orchestrator/ledger.yaml", SchemaId::Ledger),
        ("orchestrator/user-tasks.yaml", SchemaId::UserTasks),
        // #1477: 追記そのものは自由文の md だが、**予算超過のときに区切りを入れる**
        // 移行を持つので番地が要る（形式の検査 = validate は無いまま）。
        // カタログの既定の置き場 1 本を代表に載せる（実際の対象は
        // プロファイルの `prompt_blocks.append` が指すファイル）
        ("orchestrator/local-rules.md", SchemaId::PromptAppend),
        ("orchestrator/handoff/", SchemaId::Handoff),
        ("setup/", SchemaId::Setup),
        ("instances/", SchemaId::DiscoveryInstance),
        ("remote/", SchemaId::RemoteDevices),
        // #1451: ショートカットも `remote/` 配下の 1 ファイル。カタログは
        // ディレクトリ単位（`remote/` = Secret）なので、番地が 2 つでも
        // 共有分類の宣言は 1 つのまま = ここだけが 1:多 になる
        ("remote/", SchemaId::RemoteShortcuts),
        // #1485: 「起動していた」の記録も `remote/` 配下の 1 ファイル
        ("remote/", SchemaId::RemoteDesired),
        // #1960: tako mod の定型の UI 設定（`claude-mod/` の中でこれだけが利用者の宣言 = Shared）
        ("claude-mod/ui.json", SchemaId::ClaudeModUi),
        // #1731: Code Runner の実行設定（マシン固有のパス = Local）
        ("run-configs.json", SchemaId::RunConfigs),
        // #1996: 順番待ちの過去の記録（`resources/history.jsonl`。カタログは dir 単位 = Local）
        ("resources/", SchemaId::QueueHistory),
    ];
    // tako の data dir の外（Claude Code の設定 dir = カタログの `Root::Claude`）に置く番地
    const CLAUDE_MAPPING: &[(&str, SchemaId)] = &[
        // #1959: tako mod の写しと管理印。設定 dir ごとに tako が置く（共有しない = Local）
        ("skills/tako/", SchemaId::ClaudeModMark),
    ];
    // 共有分類カタログに**載らない**番地（tako が置いたものではなく、利用者のファイルの中の
    // tako の管理ブロックを取り除くためだけの番地）。デバイス間で共有するものではないので
    // カタログの根（`Root`）を増やさない。足すなら理由を添えてここへ
    const OUTSIDE_CATALOG: &[(&str, SchemaId)] = &[
        // #2432: 以前の版が `$PROFILE` に置いたシェル統合のブロック（移行で取り除くだけ）
        ("<PowerShell の $PROFILE>", SchemaId::PowerShellProfile),
        // #2431: Windows の Web ビュー（WebView2）のユーザーデータ。新しい置き場は data dir（`%APPDATA%`）の
        // 外の `%LOCALAPPDATA%\tako\WebView2`（ローミングさせないキャッシュ）で、中身は WebView2 の
        // プロファイル（tako の形式ではない）。共有もしない（マシンに閉じる）のでカタログの根を増やさない
        ("<%LOCALAPPDATA%\\tako\\WebView2>", SchemaId::WebView2Data),
    ];
    for (path, id) in OUTSIDE_CATALOG {
        assert!(
            migrations::spec(*id).is_some(),
            "{} が移行の番地に無い（{path}）",
            id.as_str()
        );
    }
    use tako_control::config_share::catalog;
    for (root, mapping) in [
        (catalog::Root::TakoData, MAPPING),
        (catalog::Root::Claude, CLAUDE_MAPPING),
    ] {
        for (path, id) in mapping {
            assert!(
                catalog::CATALOG
                    .iter()
                    .any(|e| e.root == root && e.path == *path),
                "共有分類カタログに {path} が無い（対応表の側が古い）"
            );
            assert!(
                migrations::spec(*id).is_some(),
                "{} が移行の番地に無い",
                id.as_str()
            );
        }
    }
    assert_eq!(
        MAPPING.len() + CLAUDE_MAPPING.len() + OUTSIDE_CATALOG.len(),
        SchemaId::all().len(),
        "番地を足したら対応表にも足す（どのファイルの版数かが分からなくなる）"
    );

    // **fail-closed 側**: 共有される宣言的設定（`Class::Shared`）は、
    // 「版数の番地を持つ」か「自由文（スキーマが無い）」かのどちらかを必ず宣言する。
    // ここを緩めると、共有はされるのに移行されないファイルが黙って増える。
    // Local / Secret を対象にしないのは、ソケット・キャッシュ・ログのように
    // そもそもスキーマを持たないものが正当に含まれるため
    const SHARED_WITHOUT_SCHEMA: &[&str] = &[
        // どれも AI へ渡す自由文の Markdown（形式の決まりが無い）。
        // `local-rules.md` は #1477 で**版数の番地を持った**ので対応表の側へ移った
        // （中身は自由文のままで、移行が見るのは区切りの有無と大きさだけ）
        "orchestrator/master-system.md",
        "orchestrator/conflict-resolver.md",
        "orchestrator/judgment-local.md",
    ];
    for entry in catalog::CATALOG {
        if entry.root != catalog::Root::TakoData || entry.class != catalog::Class::Shared {
            continue;
        }
        let mapped = MAPPING.iter().any(|(path, _)| *path == entry.path);
        let free_text = SHARED_WITHOUT_SCHEMA.contains(&entry.path);
        assert!(
            mapped || free_text,
            "共有される設定 {} に版数の番地が無い。\n\
             tako-control::migrations へ SchemaId を足して対応表に載せるか、\n\
             自由文（スキーマ無し）なら SHARED_WITHOUT_SCHEMA へ理由つきで足すこと（#916）",
            entry.path
        );
        assert!(
            !(mapped && free_text),
            "{} が両方に載っている（どちらかにする）",
            entry.path
        );
    }
}

/// 永続構造体のフィールド集合の指紋。
/// ソースを読んで `#[derive(... Deserialize ...)] pub struct X { pub a: T, ... }` を集める
fn fingerprint() -> BTreeMap<String, Vec<String>> {
    // (ファイル, 構造体名) の並び。**永続ファイルへ直に serde される型だけ**を挙げる
    const TARGETS: &[(&str, &[&str])] = &[
        (
            "crates/tako-control/src/settings.rs",
            &["Settings", "ThemePreset"],
        ),
        (
            // #1994: `LimitSettings` は `Settings.resources` として settings.json へ直に serde される
            // 永続構造体（順番待ちの上限）。#1041 の `RemoteFolderLayout` と同じく入れ子も挙げる
            "crates/tako-core/src/queue.rs",
            &["LimitSettings"],
        ),
        (
            // #3191: `PendingWrite` は SSH 先へ送れなかった保存の記録
            // （`remote-cache/pending/<id>.json`）へ直に serde される永続構造体なのに、この表から漏れて
            // いた。`base`（`ContentMark`）と `order` を足した。**移行は要らない**: 2 欄は `Option` +
            // serde の default なので旧い記録がそのまま読める（remote_fs の単体テスト
            // `issue3191_前の版の退避の記録が読める`）。無い値は後から復元できないので埋めず、
            // 「元が分からない = 自動では送らない」として扱う
            "crates/tako-core/src/remote_fs.rs",
            //
            // #3208: `CopyOriginRecord` は写しの隣に置く SSH 先の記録（`<写し>.tako-origin`）。**新しいファイル**
            // なので移行は要らない: 前の版の写しには無く、その場合は `origin_of_copy` が開いているフォルダから
            // 推すか「分からない」と答える（remote_fs の単体テスト `issue3208_記録の無い写しは…`）
            &["PendingWrite", "ContentMark", "CopyOriginRecord"],
        ),
        (
            // #2050: `Policy` は `Settings.paste_guard_policy` として settings.json へ直に serde される
            // 永続構造体（貼り付けの確認の段・許可リスト・無効にした規則）。`AllowEntry` はその許可リストの行
            "crates/tako-core/src/paste_guard.rs",
            &["Policy", "AllowEntry"],
        ),
        (
            "crates/tako-control/src/layout.rs",
            &[
                "LayoutFile",
                "WindowLayout",
                "WindowFrame",
                "TabLayout",
                "NodeLayout",
                "PaneLayout",
                // #1238: `AgentResumeLayout` は `PaneLayout.agent_resume` として
                // layout.json へ直に serde される永続構造体
                "AgentResumeLayout",
                "PreviewLayout",
                // #1041: `RemoteFolderLayout` は `TabLayout.remote_folders` として
                // layout.json へ直に serde される永続構造体なのに、この表から漏れて
                // いた（`origin` を足しても指紋が動かず素通りする）。#728 で
                // `PendingSpawn` を足したのと同じ穴なので閉じる
                "RemoteFolderLayout",
                // #1487: `ShelvedTabLayout` は `LayoutFile.shelved_tabs` として
                // layout.json へ直に serde される永続構造体
                "ShelvedTabLayout",
                // #1446: `SshPaneLayout` は `PaneLayout.ssh` として layout.json へ
                // 直に serde される永続構造体
                "SshPaneLayout",
                // #1710: `LimitSeenLayout` は `PaneLayout.limit_seen` として layout.json へ
                // 直に serde される永続構造体
                "LimitSeenLayout",
            ],
        ),
        (
            "crates/tako-control/src/sessions.rs",
            // #728: `PendingSpawn` は `SessionCatalog.pending` として sessions.yaml へ
            // 直に serde される永続構造体なのに、この表から漏れていた。
            // `tmux_session` の型を変えたときに指紋が動かず素通りしたので追加する
            &["SessionCatalog", "SessionEntry", "PendingSpawn"],
        ),
        (
            "crates/tako-control/src/orchestrator/registry.rs",
            &["WorkerRegistry", "WorkerEntry"],
        ),
        (
            "crates/tako-control/src/orchestrator/ledger.rs",
            &["Ledger", "LedgerEntry"],
        ),
        (
            // #1450: ユーザー向けタスク。ストアも中身も tako-core 側に在る
            // （`task_checkpoint` と違い、純粋な操作 API まで core に置いたため）
            "crates/tako-core/src/user_task.rs",
            &[
                "TaskStore",
                "UserTask",
                "TaskOrigin",
                "TaskResponse",
                "Delivery",
                "CopyText",
                "TaskKind",
                "TaskStatus",
                "Decision",
                "Via",
                "DeliveryState",
            ],
        ),
        (
            "crates/tako-control/src/task_checkpoints.rs",
            &["TaskCheckpointStore"],
        ),
        (
            "crates/tako-core/src/task_checkpoint.rs",
            &["TaskCheckpoint"],
        ),
        (
            "crates/tako-control/src/acceptance_gates.rs",
            &["AcceptanceGateStore"],
        ),
        (
            "crates/tako-core/src/acceptance_gate.rs",
            &["AcceptanceGate", "AcceptanceCriterion"],
        ),
        (
            "crates/tako-control/src/setup.rs",
            // #1132: `SpawnLayoutSection` は `SetupConfig.spawn_layout` として config.yaml へ
            // 直に serde される永続構造体なのに、この表から漏れていた（`min_worker_cols` を
            // 足しても指紋が動かず素通りする）。#728 の `PendingSpawn` / #1041 の
            // `RemoteFolderLayout` と同じ穴なので閉じる
            &[
                "SetupConfig",
                "SetupState",
                "OrchestratorConfig",
                "SpawnLayoutSection",
            ],
        ),
        (
            "crates/tako-control/src/orchestrator/mod.rs",
            &[
                "ProjectsConfig",
                "ProjectEntry",
                "AccountsConfig",
                "AccountEntry",
                "Profile",
            ],
        ),
        (
            "crates/tako-core/src/recent.rs",
            &["RecentList", "RecentEntry"],
        ),
        ("crates/tako-control/src/discovery.rs", &["ControlInfo"]),
        (
            "crates/tako-control/src/remote_auth.rs",
            &["DevicesFile", "Device"],
        ),
        (
            "crates/tako-control/src/config_share/mod.rs",
            &["ShareState"],
        ),
        (
            "crates/tako-control/src/platform/lid.rs",
            // #2904: `LidMethod` は `SavedLidState.method`（どちらの手段で倒したか）の語彙。
            // 値を消すと旧い記録が読めなくなるので載せる（足すだけなら旧い tako は欄を無視する）
            &["SavedLidState", "RecordOwner", "LidMethod"],
        ),
        (
            "crates/tako-core/src/remote_shortcuts.rs",
            &["ShortcutsFile", "Shortcut"],
        ),
        (
            // #1731: run-configs.json の外枠
            "crates/tako-control/src/run_configs.rs",
            &["RunConfigsFile"],
        ),
        (
            // #1731: run-configs.json の 1 項目（ファイル / プロジェクトの実行設定）と実行環境の参照。
            // #1734: 実行先の語（enum）も載せる = 値を消すと旧いファイルが読めなくなる（ui.json と同じ扱い）
            "crates/tako-core/src/runner_config.rs",
            &["RunConfig", "RuntimeRef", "RunTarget"],
        ),
        (
            // #1485: 「起動していた」の記録。`LastAutostart` は入れない
            // （`ServeHealth` / `PeerGuardState` と同じ短命な稼働状態で番地を持たない）
            "crates/tako-control/src/remote_autostart.rs",
            &["DesiredState"],
        ),
        (
            // #1960: ui.json。語彙（enum）も載せる = 値を消したら旧いファイルが読めなくなるので
            // schema_version を上げて移行を足すことになる（足すだけなら旧い tako は既定へ落として退避）
            "crates/tako-core/src/claude_mod_ui.rs",
            &[
                "UiConfig",
                "BandUi",
                "UsageBarUi",
                "Button",
                "ButtonAction",
                "CardsUi",
                "ChatUi",
                "ColorsUi",
                "BandSegment",
                "UsageBarPlace",
                "UsageItem",
                "Place",
                "ChatShow",
                "ThemeColor",
                "SlashCommand",
                "TakoOp",
            ],
        ),
        (
            // #1959: Claude Code の設定 dir の skills/tako/.tako-managed（tako mod の管理印）
            "crates/tako-core/src/claude_mod_install.rs",
            &["ManagedMark"],
        ),
        (
            // #2200: usage 分析の `<data_dir>/usage/limits.jsonl`（観測 1 点 = 1 行）と `sessions.jsonl`
            // （会話 → ログイン）の行。追記だけのファイルで版数の番地は持たない（共有しない Local。
            // 旧い行は serde の default で読む・読めない行は飛ばす）が、欄を増減・改名したら
            // 旧い行が読めるかをここで選ばせる。鍵の出どころの語（enum）も載せる
            "crates/tako-core/src/usage.rs",
            &["LimitObservation", "SessionLogin", "KeyFrom"],
        ),
        (
            // #2201: 使用量の索引（`cursor.jsonl` / `buckets/<YYYY-MM>.jsonl` / `keys.jsonl`）の行。
            // 追記だけのファイルで版数の番地は持たない（Local）。欄を足すなら serde の default で旧い行を
            // 読めるようにし、意味を変えるなら索引を作り直す移行を選ばせる
            "crates/tako-core/src/usage/index.rs",
            &[
                "BucketRow",
                "CursorRow",
                "LastMessage",
                "SessionKeys",
                "Tokens",
                "ProjectFrom",
            ],
        ),
        (
            // #2201: 月のファイルの書き直しの覚え（`buckets/compacted.json`）
            "crates/tako-control/src/usage/index.rs",
            &["CompactedState", "CompactedMonth"],
        ),
        (
            // #2254: 順番待ちの過去の記録 `<data_dir>/resources/history.jsonl` の行（終わった処理 1 件 = 1 行）。
            // 追記だけのファイルで版数の番地は持たない（共有しない Local。旧い行は serde の default で読む・
            // 読めない行は飛ばす）が、欄を増減・改名したら旧い行が読めるかをここで選ばせる。
            // 行に入る区分の語（enum）も載せる
            "crates/tako-core/src/queue.rs",
            &["HistoryRow", "JobKind", "Priority"],
        ),
        (
            // #724 の W4: Web ビューの生成中に落ちた印 `<data_dir>/webview-guard.json`。版数の番地は持たない
            // （共有しない Local のランタイム状態。読めなければ捨てる = 保留しない側へ倒す）が、
            // 欄を増減・改名したら旧い印が読めるかをここで選ばせる
            "crates/tako-control/src/webview_guard.rs",
            &["GuardFile", "GuardMark"],
        ),
        (
            // #641: 復元の直後の全滅で救済した連続回数 `<data_dir>/restore-guard.json`。版数の番地は
            // 持たない（共有しない Local のランタイム状態。読めなければ無いものとして扱う = 見送らない側へ
            // 倒す）が、欄を増減・改名したら旧い記録が読めるかをここで選ばせる
            "crates/tako-control/src/restore_guard.rs",
            &["GuardRecord"],
        ),
        (
            // #2204: codex の rollout の読みの状態（`cursor.jsonl` の行の `codex`。claude の行には無い =
            // serde の default で旧い行がそのまま読める）
            "crates/tako-core/src/usage/codex.rs",
            &["CodexCursor", "CodexUsage"],
        ),
    ];
    let mut out = BTreeMap::new();
    for (file, names) in TARGETS {
        let text = std::fs::read_to_string(repo_root().join(file))
            .unwrap_or_else(|e| panic!("{file} を読めない: {e}"));
        for name in *names {
            let fields = struct_fields(&text, name)
                .unwrap_or_else(|| panic!("{file} に struct {name} が見つからない"));
            out.insert((*name).to_string(), fields);
        }
    }
    out
}

/// `pub struct <name> { ... }` のフィールド名 / `pub enum <name> { ... }` の
/// バリアント名を宣言順に集める。`#[serde(rename = "x")]` が付いていれば
/// ワイヤ上の名前を採る（実際に永続される名前で固定する）
fn struct_fields(text: &str, name: &str) -> Option<Vec<String>> {
    // 可視性は問わない（`pub(crate) struct DevicesFile` のような非公開型も
    // 永続ファイルの形式を決めているので固定の対象）
    let start = ["struct", "enum"]
        .iter()
        .flat_map(|kind| [format!("{kind} {name} "), format!("{kind} {name}{{")])
        .find_map(|head| text.find(head.as_str()))?;
    let body_start = start + text[start..].find('{')?;
    let mut depth = 0usize;
    let mut end = body_start;
    for (i, c) in text[body_start..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    end = body_start + i;
                    break;
                }
            }
            _ => {}
        }
    }
    let body = &text[body_start..end];
    let mut fields = Vec::new();
    let mut pending_rename: Option<String> = None;
    for line in body.lines() {
        let line = line.trim();
        if let Some(rename) = line
            .strip_prefix("#[serde(rename = \"")
            .and_then(|rest| rest.split('"').next())
        {
            pending_rename = Some(rename.to_string());
            continue;
        }
        // フィールド（`pub a: T` / `pub(crate) a: T` / `a: T`）
        let rest = line
            .strip_prefix("pub(crate) ")
            .or_else(|| line.strip_prefix("pub "))
            .unwrap_or(line);
        // 型が次の行へ折り返している続き行（`std::collections::BTreeMap<...>`）は
        // フィールド宣言ではない。`::` を含む先頭語を弾く
        if rest.contains(':') && !rest.starts_with("//") && !rest.starts_with("std::") {
            if let Some(field) = rest.split(':').next() {
                let field = field.trim();
                if !field.is_empty() && field.chars().all(|c| c.is_alphanumeric() || c == '_') {
                    fields.push(pending_rename.take().unwrap_or_else(|| field.to_string()));
                    continue;
                }
            }
        }
        // enum のバリアント（`Pane(PaneLayout),` / `Split { ... }`）
        if let Some(head) = line.split(['(', '{', ',', ' ']).next() {
            if head.chars().next().is_some_and(|c| c.is_ascii_uppercase())
                && head.chars().all(|c| c.is_alphanumeric() || c == '_')
            {
                fields.push(pending_rename.take().unwrap_or_else(|| head.to_string()));
                continue;
            }
        }
        if !line.starts_with("#[") && !line.starts_with("//") && !line.starts_with("///") {
            pending_rename = None;
        }
    }
    Some(fields)
}

/// スキーマ変更の検出。**フィールドを増減・改名したらここが落ちる**
#[test]
fn 永続構造体の指紋がスナップショットと一致する() {
    let path = repo_root().join("crates/tako-control/testdata/persisted_schema_fingerprint.txt");
    let mut rendered = String::new();
    for (name, fields) in fingerprint() {
        rendered.push_str(&format!("{name}: {}\n", fields.join(", ")));
    }
    // 版数も一緒に固定する（スキーマだけ変えて版数を上げ忘れた PR で差分が出るように）
    rendered.push('\n');
    for spec in migrations::SPECS {
        rendered.push_str(&format!(
            "version {}: v{} steps={}\n",
            spec.id.as_str(),
            spec.target_version,
            spec.steps.len()
        ));
    }
    if std::env::var_os("TAKO_UPDATE_SCHEMA_FINGERPRINT").is_some() {
        std::fs::write(&path, &rendered)
            .unwrap_or_else(|e| panic!("指紋を更新できない {}: {e}", path.display()));
        return;
    }
    let snapshot = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("指紋を読めない {}: {e}", path.display()));
    assert_eq!(
        rendered, snapshot,
        "永続ファイルのスキーマが変わった。\n\
         旧いファイルがそのまま読めるか（serde の default / alias で足りるか）を確かめ、\n\
         読めないなら tako-control::migrations で target_version を上げて Step を足すこと。\n\
         そのうえで `TAKO_UPDATE_SCHEMA_FINGERPRINT=1 cargo test -p tako-control \
         --test migration_registry` で指紋を更新する（#916）"
    );
}
