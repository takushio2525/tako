//! agent_mcp — claude 以外のエージェント CLI（codex / agy）へ tako MCP サーバーを登録する（Issue #979）
//!
//! claude 向けの登録は `dispatch::setup_mcp`（`$CLAUDE_CONFIG_DIR/.claude.json`・未設定なら
//! `~/.claude.json` = [`claude_user_config_json`] / `.mcp.json`）にある。
//! ここは **codex / agy** の分で、書き込みは各 CLI の公式サブコマンド
//! （`codex mcp add` / `agy mcp add`）に任せる。
//!
//! ## なぜ設定ファイルを直接書かないか（実測 2026-08-27。codex 0.144.4 / agy 1.1.22）
//!
//! - **codex は書き戻しで自分の正規化をかける**: `codex mcp add` は
//!   `~/.codex/config.toml` を書き直す過程で env テーブルのキーを並べ替え、
//!   `startup_timeout_sec = 120` を `120.0` にし、`args = []` の行を落とす
//!   （トップレベルのコメントは保たれた）。tako が別の TOML ライブラリで書けば
//!   **正規化が二重にずれる**ので、利用者が自分で `codex mcp add` を打ったのと
//!   同じ結果になる公式経路へ寄せる
//! - **agy は「add or update」なので上書きが正規の手段**。再実行でファイルは
//!   バイト一致した（冪等性の実測は Issue #979）
//! - CLI が無いときに設定ファイルだけ書いても意味がない（そのエージェントを
//!   起動できない）。claude と違いフォールバックの直書きは用意せず、
//!   **未導入は分類済みエラー**にして次の一手を出す（#979 スコープ 3）
//!
//! ## env の引き継ぎ（ここが成否を分ける。実測 2026-08-27）
//!
//! `tako mcp serve` は **`TAKO_SOCKET` + `TAKO_TOKEN` が env に無いと 0 ツールを返す**
//! （FR-2.3.2「tako 外で 0 ツール」。discovery ファイルは意図的に見ない）。
//! つまり「登録できたか」ではなく「MCP 子プロセスへ env が届くか」で決まる。
//! env を吐くだけの偽 MCP サーバーを両 CLI に登録して実測した結果:
//!
//! - **agy は親プロセスの env をそのまま渡す**（`TAKO_SOCKET` / `TAKO_TOKEN` /
//!   `TAKO_PANE_ID` / `TAKO_TAB_ID` / `TAKO_ORCHESTRATOR_ROLE` が届いた）。
//!   登録に env を書く必要はない
//! - **codex は既定で 1 つも渡さない**（偽サーバーが見た TAKO_* はゼロ件）。
//!   `env_vars` 許可リストに名前を並べると、並べたものだけが届く（実測）
//!
//! `env_vars` は**値ではなく名前**の列なので、ペインごとに違う値のまま正しく届き、
//! **トークンを設定ファイルへ書き残さない**（`--env KEY=VALUE` の静的 map だと
//! `~/.gemini/config/mcp_config.json` のような 644 のファイルへ token が載る）。
//! `codex mcp add` には `env_vars` を書くフラグが無く、しかも**再 add で
//! 既存の `env_vars` を消す**（実測）ので、順序は「`codex mcp add` → `env_vars` を
//! 1 行足す → `codex mcp list --json` で届いたか確認」。行の挿入だけなので
//! ファイルの他の部分はバイト単位でそのまま残る。

use std::path::PathBuf;

use crate::orchestrator::agent::WorkerAgent;

/// 登録に使う MCP サーバー名（3 エージェントで共通）
pub const SERVER_NAME: &str = "tako";

/// 分類済みの失敗理由。`Display` が「何が起きたか + 次の一手」を出す（#979 スコープ 3）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentMcpError {
    /// 対象 CLI が見つからない
    CliNotFound { agent: WorkerAgent },
    /// このエージェントは claude 専用のスコープを持たない
    ScopeUnsupported {
        agent: WorkerAgent,
        scope: &'static str,
    },
    /// CLI の起動そのものに失敗した（実行権限・壊れたバイナリ等）
    Spawn { agent: WorkerAgent, detail: String },
    /// CLI が非ゼロ終了した
    CommandFailed {
        agent: WorkerAgent,
        code: Option<i32>,
        stderr: String,
    },
    /// 登録したのに CLI 側の一覧へ現れない（書式非対応・バージョン差の疑い）
    NotReflected { agent: WorkerAgent },
    /// claude はこのモジュールの担当外（呼び出し側の配線ミス）
    NotSupportedHere { agent: WorkerAgent },
    /// CLI（`mcp add` / `mcp list`）が上限の時間内に返らなかったので打ち切った（#2967）。
    /// 登録できたかは**確かめられていない**（未登録・失敗とは言わない）
    TimedOut {
        agent: WorkerAgent,
        /// 待ったサブコマンド（`mcp add` / `mcp list`。tako の実体のパスは載せない = #927）
        step: String,
        waited_secs: u64,
    },
    /// `mcp add` の後の設定ファイル（codex の `config.toml`）を読めない・書けない・置き換えられない（#3061）。
    /// `path` は書いた先（一時ファイルのこともある）、`error` は OS のエラー文
    ConfigWrite {
        agent: WorkerAgent,
        path: String,
        error: String,
    },
    /// 置き換える直前に読み直すたびに本体（codex）が書き換えていたので、本体の書き込みを消さないよう
    /// 書かずに諦めた（#3061。共通の書き手の `Contended`）
    ConfigContended {
        agent: WorkerAgent,
        path: String,
        attempts: u32,
    },
}

impl AgentMcpError {
    /// 分類名（応答 JSON の `error_kind`。UI / AI が分岐に使える安定した文字列）
    pub fn kind(&self) -> &'static str {
        match self {
            Self::CliNotFound { .. } => "cli_not_found",
            Self::ScopeUnsupported { .. } => "scope_unsupported",
            Self::Spawn { .. } => "spawn_failed",
            Self::CommandFailed { .. } => "command_failed",
            Self::NotReflected { .. } => "not_reflected",
            Self::NotSupportedHere { .. } => "not_supported_here",
            Self::TimedOut { .. } => "timed_out",
            Self::ConfigWrite { .. } => "config_write_failed",
            Self::ConfigContended { .. } => "config_contended",
        }
    }

    /// 共通の書き手（`config_io::update_mcp_config_with`）の断りをこの型へ写す（#3061）。
    /// 組み立ての断り（`Edit`）はそのまま返す
    fn from_config_write(
        agent: WorkerAgent,
        path: &std::path::Path,
        e: crate::config_io::AgentConfigError<AgentMcpError>,
    ) -> Self {
        use crate::config_io::AgentConfigError as E;
        let shown = || path.display().to_string();
        match e {
            E::Edit(e) => e,
            E::Read(error) | E::Rename(error) => Self::ConfigWrite {
                agent,
                path: shown(),
                error,
            },
            E::TmpWrite { tmp, error } => Self::ConfigWrite {
                agent,
                path: tmp,
                error,
            },
            E::Contended { attempts } => Self::ConfigContended {
                agent,
                path: shown(),
                attempts,
            },
        }
    }
}

impl AgentMcpError {
    /// 表示言語を明示しての文言（#2365）。(バリアント, 言語) の網羅 match なので、バリアントを足すと
    /// 日英の両方を書くまでコンパイルが通らない。日本語は #2365 より前の `Display` とバイト一致
    /// （`tests/issue1762_dispatch_error_lang.rs` が突き合わせる）。CLI の `tako setup`（枠が日本語）は
    /// `text_in(Lang::Ja)` で引き、断りを表示言語で返す dispatch は `Display`（表示言語）で引く
    pub fn text_in(&self, lang: tako_core::i18n::Lang) -> String {
        use tako_core::i18n::Lang::{En, Ja};
        match (self, lang) {
            (Self::CliNotFound { agent }, Ja) => format!(
                "{} CLI が見つからないので MCP 登録できません。\
                 次の一手: {} を導入して PATH を通してから tako setup-mcp --agent {} をやり直してください（導入の案内: {}）",
                agent.as_str(),
                agent.as_str(),
                agent.as_str(),
                install_hint(*agent),
            ),
            (Self::CliNotFound { agent }, En) => format!(
                "{} CLI not found, so tako cannot register the MCP server. \
                 Next step: install {}, put it on PATH, then run tako setup-mcp --agent {} again (install guide: {})",
                agent.as_str(),
                agent.as_str(),
                agent.as_str(),
                install_hint(*agent),
            ),
            (Self::ScopeUnsupported { agent, scope }, Ja) => format!(
                "{} は scope={scope} の MCP 登録に対応していません（ユーザーグローバルのみ）。\
                 次の一手: --{scope} を外して tako setup-mcp --agent {} を実行してください",
                agent.as_str(),
                agent.as_str(),
            ),
            (Self::ScopeUnsupported { agent, scope }, En) => format!(
                "{} does not support MCP registration with scope={scope} (user-global only). \
                 Next step: drop --{scope} and run tako setup-mcp --agent {}",
                agent.as_str(),
                agent.as_str(),
            ),
            (Self::Spawn { agent, detail }, Ja) => format!(
                "{} mcp add を起動できませんでした（{detail}）。\
                 次の一手: which {} でパスを確認し、実行権限があるか見てください",
                agent.as_str(),
                agent.as_str(),
            ),
            (Self::Spawn { agent, detail }, En) => format!(
                "could not start {} mcp add ({detail}). \
                 Next step: check its path with which {} and make sure it is executable",
                agent.as_str(),
                agent.as_str(),
            ),
            (
                Self::CommandFailed {
                    agent,
                    code,
                    stderr,
                },
                Ja,
            ) => format!(
                "{} mcp add が失敗しました (exit {}): {}。\
                 次の一手: 同じコマンドを手で実行して出力を確認してください（{} mcp add --help）",
                agent.as_str(),
                exit_code_text(*code),
                stderr.trim(),
                agent.as_str(),
            ),
            (
                Self::CommandFailed {
                    agent,
                    code,
                    stderr,
                },
                En,
            ) => format!(
                "{} mcp add failed (exit {}): {}. \
                 Next step: run the same command by hand and check its output ({} mcp add --help)",
                agent.as_str(),
                exit_code_text(*code),
                stderr.trim(),
                agent.as_str(),
            ),
            (Self::NotReflected { agent }, Ja) => format!(
                "{} mcp add は成功したのに {} mcp list に tako が現れません（書式非対応・バージョン差の疑い）。\
                 次の一手: {} --version と {} mcp list の出力を添えて tako の Issue へ報告してください",
                agent.as_str(),
                agent.as_str(),
                agent.as_str(),
                agent.as_str(),
            ),
            (Self::NotReflected { agent }, En) => format!(
                "{} mcp add succeeded, but tako does not appear in {} mcp list (an unsupported format or a version difference is suspected). \
                 Next step: report it in a tako Issue with the output of {} --version and {} mcp list",
                agent.as_str(),
                agent.as_str(),
                agent.as_str(),
                agent.as_str(),
            ),
            (Self::NotSupportedHere { agent }, Ja) => format!(
                "{} の MCP 登録はこの経路では扱いません（claude は dispatch::setup_mcp が担当）",
                agent.as_str(),
            ),
            (Self::NotSupportedHere { agent }, En) => format!(
                "this path does not handle MCP registration for {} (dispatch::setup_mcp handles claude)",
                agent.as_str(),
            ),
            (
                Self::TimedOut {
                    agent,
                    step,
                    waited_secs,
                },
                Ja,
            ) => format!(
                "{a} {step} が {waited_secs} 秒で応答しなかったので打ち切りました（MCP の登録は確かめられませんでした）。\
                 次の一手: 同じコマンド（{a} {step}）を端末で手で実行して止まる理由（ログイン・ネットワーク・設定ファイルの錠）を\
                 確かめてから、tako setup-mcp --agent {a} をやり直してください",
                a = agent.as_str(),
            ),
            (
                Self::TimedOut {
                    agent,
                    step,
                    waited_secs,
                },
                En,
            ) => format!(
                "{a} {step} did not respond within {waited_secs} seconds, so tako stopped waiting \
                 (the MCP registration could not be confirmed). \
                 Next step: run the same command ({a} {step}) by hand in a terminal to see what it waits on \
                 (login, network, a lock on its config file), then run tako setup-mcp --agent {a} again",
                a = agent.as_str(),
            ),
            (Self::ConfigWrite { agent, path, error }, Ja) => format!(
                "{a} の設定ファイル {path} を更新できませんでした（{error}）。元の設定はそのまま残っています。\
                 次の一手: 置き場の権限とディスクの空きを確かめてから tako setup-mcp --agent {a} をやり直してください",
                a = agent.as_str(),
            ),
            (Self::ConfigWrite { agent, path, error }, En) => format!(
                "could not update {a}'s settings file {path} ({error}). The original settings are left as they were. \
                 Next step: check the folder's permissions and the free disk space, then run tako setup-mcp --agent {a} again",
                a = agent.as_str(),
            ),
            (
                Self::ConfigContended {
                    agent,
                    path,
                    attempts,
                },
                Ja,
            ) => format!(
                "{a} の設定ファイル {path} を書き換えようとするたびに {a} 自身が書き換えていたので、\
                 {attempts} 回で諦めました（{a} の書き込みを消さないため、何も書いていません）。\
                 次の一手: 動いている {a} が落ち着いてから tako setup-mcp --agent {a} をやり直してください",
                a = agent.as_str(),
            ),
            (
                Self::ConfigContended {
                    agent,
                    path,
                    attempts,
                },
                En,
            ) => format!(
                "{a} kept rewriting its settings file {path} each time tako tried to update it, so tako gave up after \
                 {attempts} attempts (nothing was written, so {a}'s own changes are kept). \
                 Next step: wait until the running {a} settles, then run tako setup-mcp --agent {a} again",
                a = agent.as_str(),
            ),
        }
    }
}

/// 終了コードの表示（シグナルで止まったときは `signal`）
fn exit_code_text(code: Option<i32>) -> String {
    code.map(|c| c.to_string())
        .unwrap_or_else(|| "signal".to_string())
}

impl std::fmt::Display for AgentMcpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // 表示言語は dispatch の断りと同じグローバル（#2365）
        f.write_str(&self.text_in(tako_core::i18n::lang()))
    }
}

/// 登録の結果
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentMcpResult {
    pub agent: WorkerAgent,
    /// 実際に書き込んだ（既に正しく登録済みなら false）
    pub configured: bool,
    /// 登録が既にあった（死んだパスの付け替えを含む）
    pub already_existed: bool,
    /// 登録済みだったが command のパスが実在せず付け替えた
    pub repaired: bool,
    /// 付け替え前の command（repaired = true のときだけ）
    pub old_command: Option<String>,
    /// 書き込み先（表示用。実際に書くのは各 CLI）
    pub target_path: Option<PathBuf>,
    /// 登録した command
    pub command: String,
}

/// codex の MCP 子プロセスへ転送する env の名前（`env_vars` 許可リスト）。
///
/// **`tako mcp serve` が実際に読むものだけ**を並べる（`main.rs` の `mcp_serve` /
/// `caller_pane`）。値ではなく名前なので、ペインごとに違う値がそのまま届き、
/// 設定ファイルへトークンを書き残さない
pub const CODEX_FORWARD_ENV: &[&str] = &[
    "TAKO_SOCKET",
    "TAKO_TOKEN",
    "TAKO_PANE_ID",
    "TAKO_ORCHESTRATOR_ROLE",
];

/// このエージェントで `env_vars` 相当の明示指定が必要か。
/// agy は親 env をそのまま渡すので不要（実測）
pub fn needs_env_allowlist(agent: WorkerAgent) -> bool {
    matches!(agent, WorkerAgent::Codex)
}

/// 導入の案内先（`SetupAgent::install_hint` と同じ内容を CLI 非依存の場所に置く）
pub fn install_hint(agent: WorkerAgent) -> &'static str {
    match agent {
        WorkerAgent::Claude => "https://docs.anthropic.com/en/docs/claude-code",
        WorkerAgent::Codex => "https://developers.openai.com/codex/cli",
        WorkerAgent::Agy => "agy install",
    }
}

/// この経路（各 CLI の `mcp add`）で登録できるエージェントか。
/// claude は `dispatch::setup_mcp` が担当するのでここでは false
pub fn handled_here(agent: WorkerAgent) -> bool {
    matches!(agent, WorkerAgent::Codex | WorkerAgent::Agy)
}

/// `mcp add` の argv（プログラム名を除く）。**登録書式の正本**。
///
/// 実測（2026-08-27）で確定した形:
/// - codex: `codex mcp add <name> -- <command> <args...>`（`--` は必須。help の usage が
///   `codex mcp add [OPTIONS] <NAME> (--url <URL> | -- <COMMAND>...)`）
/// - agy: `agy mcp add <name> <commandOrUrl> [args...]`。`-` 始まりを渡すときは
///   `--` を前置できる（help の Notes）ので一律で付けて取り違えを防ぐ
pub fn add_args(agent: WorkerAgent, tako_binary: &str) -> Vec<String> {
    let mut v = vec!["mcp".to_string(), "add".to_string()];
    match agent {
        WorkerAgent::Codex | WorkerAgent::Agy => {
            v.push(SERVER_NAME.to_string());
            v.push("--".to_string());
            v.push(tako_binary.to_string());
            v.push("mcp".to_string());
            v.push("serve".to_string());
        }
        // claude はこの経路を通らない（`handled_here` が false）。
        // 万一呼ばれても `claude mcp add` の実際の書式（--scope / --transport）とは
        // 違うので、ここでは claude 用の argv を組まない
        WorkerAgent::Claude => {}
    }
    v
}

/// 一覧を引くための argv（`mcp list --json` 等）。codex だけが JSON を出せる
pub fn list_args(agent: WorkerAgent) -> Vec<String> {
    match agent {
        WorkerAgent::Codex => vec!["mcp".into(), "list".into(), "--json".into()],
        WorkerAgent::Agy => vec!["mcp".into(), "list".into()],
        WorkerAgent::Claude => vec!["mcp".into(), "list".into()],
    }
}

/// 設定ファイルの置き場（表示・読み取り用）。
///
/// - codex: `$CODEX_HOME/config.toml`（未設定・空・空白だけなら `~/.codex/config.toml`）
/// - agy: `~/.gemini/config/mcp_config.json`（実測: `agy mcp add` が実際に書いた先。
///   `HOME` を差し替えるとそちらへ付いてくる = テストで隔離できる）
/// - claude: [`claude_user_config_json`]（`$CLAUDE_CONFIG_DIR/.claude.json`・未設定なら `~/.claude.json`）
pub fn config_path(agent: WorkerAgent) -> Option<PathBuf> {
    let home = tako_core::paths::home_dir;
    match agent {
        // 空・空白だけの `CODEX_HOME` は未設定と同じ（#2788）。空のまま join すると相対パスの
        // `config.toml`（= 作業 dir）を見て、登録が在っても「無い」と読んでいた。解決の正本は
        // codex_session の 1 本（#2798）
        WorkerAgent::Codex => crate::codex_session::codex_home().map(|dir| dir.join("config.toml")),
        WorkerAgent::Agy => {
            home().map(|h| h.join(".gemini").join("config").join("mcp_config.json"))
        }
        // MCP の登録の書き先と同じ 1 実装（`$CLAUDE_CONFIG_DIR/.claude.json`・未設定なら
        // `~/.claude.json`。#2906）
        WorkerAgent::Claude => claude_user_config_json(),
    }
}

/// `codex mcp list --json` の出力から tako の command を読む（純粋関数）。
/// 形は実測（2026-08-27）: `[{ "name": "tako", "transport": { "command": "...", ... } }]`
pub fn codex_registered_command(listing_json: &str) -> Option<String> {
    let items: serde_json::Value = serde_json::from_str(listing_json).ok()?;
    items.as_array()?.iter().find_map(|item| {
        if item.get("name")?.as_str()? != SERVER_NAME {
            return None;
        }
        item.get("transport")?
            .get("command")?
            .as_str()
            .map(String::from)
    })
}

/// `codex mcp list --json` の出力から tako の `env_vars` を読む（純粋関数）
pub fn codex_registered_env_vars(listing_json: &str) -> Vec<String> {
    let Ok(items) = serde_json::from_str::<serde_json::Value>(listing_json) else {
        return Vec::new();
    };
    let Some(arr) = items.as_array() else {
        return Vec::new();
    };
    arr.iter()
        .find(|item| item.get("name").and_then(|n| n.as_str()) == Some(SERVER_NAME))
        .and_then(|item| item.get("transport")?.get("env_vars")?.as_array().cloned())
        .map(|v| {
            v.iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

/// 必要な env の名前がすべて許可リストに入っているか（純粋関数）
pub fn env_allowlist_covers(registered: &[String], needed: &[&str]) -> bool {
    needed
        .iter()
        .all(|n| registered.iter().any(|r| r.as_str() == *n))
}

/// TOML の `[mcp_servers.<name>]` セクションへ `env_vars = [...]` を足す / 差し替える（純粋関数）。
///
/// **セクション見出しの直後に 1 行入れる / 既存の 1 行を置き換える**だけなので、
/// ファイルの他の部分（コメント・並び順・他サーバー）はバイト単位でそのまま残る。
/// TOML ライブラリで読み書きすると CLI 側の正規化と二重にずれるのでそれはしない。
/// セクションが見つからなければ `None`（呼び出し側が「反映されていない」として扱う）
pub fn upsert_env_vars_toml(text: &str, server: &str, vars: &[&str]) -> Option<String> {
    let header = format!("[mcp_servers.{server}]");
    let rendered = format!(
        "env_vars = [{}]",
        vars.iter()
            .map(|v| format!("\"{v}\""))
            .collect::<Vec<_>>()
            .join(", ")
    );

    let mut out: Vec<String> = Vec::new();
    let mut in_section = false;
    let mut inserted = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if is_table_header(trimmed) {
            // 別のセクションへ移る = 対象セクションは終わり
            in_section = trimmed == header;
            out.push(line.to_string());
            if in_section {
                out.push(rendered.clone());
                inserted = true;
            }
            continue;
        }
        // 対象セクション内の既存 env_vars 行は落とす（上で入れ直したものが正）
        if in_section && trimmed.starts_with("env_vars") {
            continue;
        }
        out.push(line.to_string());
    }
    if !inserted {
        return None;
    }
    // CRLF のファイルを LF へ書き換えない（全行が差分になるのを避ける）
    let sep = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut joined = out.join(sep);
    if text.ends_with('\n') {
        joined.push_str(sep);
    }
    Some(joined)
}

/// TOML のテーブル見出し行か（純粋関数）。
///
/// **複数行配列の途中の行を見出しと誤認しない**のが要点: `matrix = [` の続きに
/// `[1, 2]` のような行が来ることがあり、素朴に `[`〜`]` で判定するとセクションの
/// 境界を取り違える（対象セクションの既存 `env_vars` を消し損ねて重複キーになり、
/// codex が設定を読めなくなる）。見出しにカンマは現れない
fn is_table_header(trimmed: &str) -> bool {
    let Some(inner) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) else {
        return false;
    };
    let inner = inner.trim_start_matches('[').trim_end_matches(']');
    !inner.is_empty() && !inner.contains(',')
}

/// agy の `mcp_config.json` から tako の command を読む（純粋関数）。
/// 形は実測（2026-08-27）: `{ "mcpServers": { "tako": { "command": "...", "args": [...] } } }`
pub fn agy_registered_command(config_json: &str) -> Option<String> {
    let data: serde_json::Value = serde_json::from_str(config_json).ok()?;
    data.get("mcpServers")?
        .get(SERVER_NAME)?
        .get("command")?
        .as_str()
        .map(String::from)
}

/// 既存登録が「そのまま使える」か。
/// command が空でなく実ファイルとして存在するときだけ true（claude 側の判定と同じ規則）
pub fn registration_is_alive(command: Option<&str>) -> bool {
    command
        .map(|c| !c.is_empty() && std::path::Path::new(c).is_file())
        .unwrap_or(false)
}

// --- 登録を外す（アンインストールの片付け。#2788）---
//
// 外すのは「名前が tako で、command が tako の実行ファイル」の登録だけ。名前が tako でも別の
// コマンドを指す登録（利用者が自分で同じ名前を付けた等）と、tako 以外の登録には触れない。
// 書き込みは呼び手（`setup_undo`）の仕事で、ここは「外した後の本文」を返す純粋関数だけを持つ。
//
// codex / agy は登録を公式の `mcp add` に任せている（モジュール冒頭）が、外すのは本文の
// 直接の編集にする: アンインストールの時点で CLI が残っているとは限らず（先に消した・PATH が
// 切れた）、テストでは本物の CLI を起こせない。TOML は行単位で表だけを外し、**読み直した表が
// 「元の表 − tako の登録」と一致するときだけ**書かせる（一致しなければ形が読めないとして残す）

/// 登録の command が tako の実行ファイルを指すか（純粋関数）。
/// ファイル名（拡張子 `.exe` を除き大文字小文字を問わない）が `tako` か `tako-mcp`。
/// setup は `resolve_tako_binary` の絶対パス（解決できなければ素の `tako`）を登録する
pub fn is_tako_command(command: &str) -> bool {
    let name = command
        .trim()
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let stem = name.strip_suffix(".exe").unwrap_or(&name);
    matches!(stem, "tako" | "tako-mcp")
}

/// 設定ファイルから tako の登録を外す判断（[`unregister_json`] / [`unregister_toml`]）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unregister {
    /// tako の登録が無い（空のファイル・`mcpServers` が無い・名前が無い）
    Absent,
    /// tako の登録を外した後の本文
    Removed(String),
    /// 名前は tako だが tako の実行ファイルを指していない（外さない）
    NotTako { command: String },
    /// JSON / TOML として読めない（触らない）。位置（1 始まりの行・列）だけを持ち、中身は引用しない
    /// （素の serde / toml の文言はファイルの値や行をそのまま出す = #2230）
    Broken { line: usize, column: usize },
    /// TOML の tako の登録が見出しの表の形でない（インライン表・ドット付きの鍵）。触らない
    UnsupportedShape,
}

/// JSON の設定（claude の `.claude.json`・旧 `settings.json`・agy の `mcp_config.json`）から
/// `mcpServers.tako` を外す（純粋関数）。
///
/// 鍵の並び・字下げ（最初の字下げの幅を使う）・行末（CRLF）・末尾の改行の有無は元に合わせる。
/// 空になった `mcpServers` は残す（tako が作ったのか利用者が置いたのか区別できない。空でも害は無い）
pub fn unregister_json(text: &str) -> Unregister {
    use serde::Serialize;
    if text.trim().is_empty() {
        return Unregister::Absent;
    }
    let mut root: serde_json::Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(e) => {
            return Unregister::Broken {
                line: e.line(),
                column: e.column(),
            }
        }
    };
    let Some(servers) = root
        .get_mut("mcpServers")
        .and_then(serde_json::Value::as_object_mut)
    else {
        return Unregister::Absent;
    };
    let Some(entry) = servers.get(SERVER_NAME) else {
        return Unregister::Absent;
    };
    let command = entry
        .get("command")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    if !is_tako_command(command) {
        return Unregister::NotTako {
            command: command.to_string(),
        };
    }
    servers.shift_remove(SERVER_NAME);
    let indent = json_indent(text);
    let mut out = Vec::new();
    let formatter = serde_json::ser::PrettyFormatter::with_indent(indent.as_bytes());
    let mut ser = serde_json::Serializer::with_formatter(&mut out, formatter);
    if root.serialize(&mut ser).is_err() {
        return Unregister::UnsupportedShape;
    }
    let mut body = String::from_utf8(out).unwrap_or_default();
    if text.trim_end_matches([' ', '\t']).ends_with('\n') {
        body.push('\n');
    }
    if text.contains("\r\n") {
        body = body.replace('\n', "\r\n");
    }
    Unregister::Removed(body)
}

/// JSON の字下げ（最初に字下げされた行の先頭の空白。無ければ 2 つの空白 = claude の書き方）
fn json_indent(text: &str) -> String {
    text.lines()
        .skip(1)
        .map(|line| {
            line.chars()
                .take_while(|c| *c == ' ' || *c == '\t')
                .collect::<String>()
        })
        .find(|lead| !lead.is_empty())
        .unwrap_or_else(|| "  ".to_string())
}

/// codex の `config.toml` から `[mcp_servers.tako]`（と `[mcp_servers.tako.env]` などの子の表）を外す
/// （純粋関数）。
///
/// 外すのは表の見出しから最後の鍵の行まで。続くコメント・空行は次の表のもの（利用者の注記）として
/// 残し、空行が二重にならないようにだけ詰める。ファイルの末尾の表を外したときは、残った末尾の空行を
/// 落とす（codex は表の前に空行 1 つを入れて足す）
pub fn unregister_toml(text: &str) -> Unregister {
    let original: toml::Table = match toml::from_str(text) {
        Ok(t) => t,
        Err(e) => {
            let at = e.span().map_or(0, |span| span.start).min(text.len());
            let before = text.get(..at).unwrap_or_default();
            return Unregister::Broken {
                line: before.matches('\n').count() + 1,
                column: before
                    .rsplit('\n')
                    .next()
                    .unwrap_or_default()
                    .chars()
                    .count()
                    + 1,
            };
        }
    };
    let Some(entry) = original
        .get("mcp_servers")
        .and_then(toml::Value::as_table)
        .and_then(|servers| servers.get(SERVER_NAME))
    else {
        return Unregister::Absent;
    };
    let command = entry
        .get("command")
        .and_then(toml::Value::as_str)
        .unwrap_or_default();
    if !is_tako_command(command) {
        return Unregister::NotTako {
            command: command.to_string(),
        };
    }
    let removed = remove_toml_tables(text, &["mcp_servers", SERVER_NAME]);
    let mut expected = original.clone();
    if let Some(servers) = expected
        .get_mut("mcp_servers")
        .and_then(toml::Value::as_table_mut)
    {
        servers.remove(SERVER_NAME);
    }
    let same = toml::from_str::<toml::Table>(&removed)
        .is_ok_and(|reparsed| without_empty_servers(reparsed) == without_empty_servers(expected));
    if same {
        Unregister::Removed(removed)
    } else {
        Unregister::UnsupportedShape
    }
}

/// 中身の無い `mcp_servers` を落とした表（比べるため。`[mcp_servers.tako]` だけの文書は
/// 外すと `mcp_servers` ごと無くなり、明示の `[mcp_servers]` があれば空の表が残る。どちらも同じ意味）
fn without_empty_servers(mut table: toml::Table) -> toml::Table {
    if table
        .get("mcp_servers")
        .and_then(toml::Value::as_table)
        .is_some_and(toml::Table::is_empty)
    {
        table.remove("mcp_servers");
    }
    table
}

/// 行単位で `prefix` から始まる表（`[a.b]` / `[a.b.c]` / `[[a.b.c]]`）を外す
fn remove_toml_tables(text: &str, prefix: &[&str]) -> String {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let is_blank = |line: &str| line.trim().is_empty();
    let is_comment = |line: &str| line.trim_start().starts_with('#');
    // 表ごとに区切る（先頭は見出しの無い根の部分）
    let mut sections: Vec<(bool, Vec<&str>)> = vec![(false, Vec::new())];
    for line in &lines {
        if let Some(keys) = toml_header_keys(line) {
            let target = keys.len() >= prefix.len()
                && keys.iter().zip(prefix).all(|(k, p)| k.as_str() == *p);
            sections.push((target, Vec::new()));
        }
        if let Some((_, body)) = sections.last_mut() {
            body.push(line);
        }
    }
    let mut out: Vec<&str> = Vec::new();
    let mut dropped_last = false;
    for (target, body) in sections {
        if !target {
            out.extend(body);
            dropped_last = false;
            continue;
        }
        // 最後の鍵の行（空行・コメントでない行）までを外し、続く注記は次の表へ残す
        let last_content = body
            .iter()
            .rposition(|l| !is_blank(l) && !is_comment(l))
            .unwrap_or(0);
        let mut tail: &[&str] = &body[last_content + 1..];
        if out.last().is_none_or(|l| is_blank(l)) {
            while tail.first().is_some_and(|l| is_blank(l)) {
                tail = &tail[1..];
            }
        }
        out.extend(tail);
        dropped_last = tail.is_empty();
    }
    if dropped_last {
        while out.last().is_some_and(|l| is_blank(l)) {
            out.pop();
        }
    }
    out.concat()
}

/// TOML の表の見出し行の鍵の並び（`[a."b".c]` → a / b / c）。見出しでなければ `None`。
///
/// 複数行配列の途中の `[1, 2],` のような行を見出しと誤認しないよう、鍵は裸の鍵
/// （英数字・`_`・`-`）か引用符で囲んだものだけを受け付け、閉じ括弧の後ろは空白かコメントだけを許す
fn toml_header_keys(line: &str) -> Option<Vec<String>> {
    let rest = line.trim_start().strip_prefix('[')?;
    let (mut rest, array) = match rest.strip_prefix('[') {
        Some(r) => (r, true),
        None => (rest, false),
    };
    let mut keys = Vec::new();
    loop {
        rest = rest.trim_start_matches([' ', '\t']);
        let (key, after) = if let Some(r) = rest.strip_prefix('"') {
            // 基本文字列の鍵（`\` のエスケープだけ解く。比べる相手は ASCII の名前）
            let mut key = String::new();
            let mut chars = r.char_indices();
            let mut end = None;
            while let Some((i, c)) = chars.next() {
                match c {
                    '\\' => key.extend(chars.next().map(|(_, n)| n)),
                    '"' => {
                        end = Some(i + 1);
                        break;
                    }
                    c => key.push(c),
                }
            }
            (key, &r[end?..])
        } else if let Some(r) = rest.strip_prefix('\'') {
            let end = r.find('\'')?;
            (r[..end].to_string(), &r[end + 1..])
        } else {
            let end = rest
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
                .unwrap_or(rest.len());
            if end == 0 {
                return None;
            }
            (rest[..end].to_string(), &rest[end..])
        };
        keys.push(key);
        rest = after.trim_start_matches([' ', '\t']);
        if let Some(r) = rest.strip_prefix('.') {
            rest = r;
            continue;
        }
        rest = rest.strip_prefix(']')?;
        if array {
            rest = rest.strip_prefix(']')?;
        }
        let tail = rest.trim();
        return (tail.is_empty() || tail.starts_with('#')).then_some(keys);
    }
}

// --- 実 CLI を起こす層 ---

/// 待つサブコマンドの名前（`mcp add` / `mcp list`）。引数の先頭 2 つだけを取る（`add` の後ろの
/// `tako -- <tako の実体> mcp serve` を知らせ・応答へ載せない = #927）
fn step_of(args: &[String]) -> String {
    args.iter()
        .take(2)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(" ")
}

/// codex / agy の CLI を起こして待つ（**上限つき**。#2967）。
///
/// 上限は門番 [`crate::agent_probe::command_with_timeout`]（`probe::probe_timeout()` = 既定 15 秒）。
/// 打ち切ったら子と孫を止め（#2942）、[`AgentMcpError::TimedOut`]（確かめられなかった）を返す。
/// #2967 より前は `Command::output()` で待ち、返らない CLI で `tako setup-mcp`・MCP `tako_setup_mcp`
/// （setup の書き込みの錠 `SETUP_WRITE_SERIAL` を持ったまま）・`tako setup`・環境診断が返らなかった。
/// A/B（`TAKO_2967_LEGACY=1`）は修正前の上限なしの待ち
fn run(
    agent: WorkerAgent,
    bin: &str,
    args: &[String],
) -> Result<std::process::Output, AgentMcpError> {
    let mut cmd = std::process::Command::new(bin);
    // #586: dispatch（GUI 内）からも到達するのでコンソールウィンドウを出させない
    tako_core::platform::process::no_console_window(&mut cmd);
    cmd.args(args);
    if crate::agent_probe::issue2967_legacy() {
        return cmd.output().map_err(|e| AgentMcpError::Spawn {
            agent,
            detail: e.to_string(),
        });
    }
    let step = step_of(args);
    let label = format!("{} {step}", agent.as_str());
    match crate::agent_probe::command_with_timeout(&mut cmd, &label) {
        tako_core::probe::Outcome::Done {
            status,
            stdout,
            stderr,
        } => Ok(std::process::Output {
            status,
            stdout,
            stderr,
        }),
        tako_core::probe::Outcome::TimedOut { waited, .. } => Err(AgentMcpError::TimedOut {
            agent,
            step,
            waited_secs: waited.as_secs(),
        }),
        tako_core::probe::Outcome::Failed { reason, .. } => Err(AgentMcpError::Spawn {
            agent,
            detail: reason,
        }),
    }
}

/// いまの登録内容（command と転送 env）。読めなければ command は None
#[derive(Debug, Default, Clone)]
struct Registration {
    command: Option<String>,
    env_vars: Vec<String>,
}

impl Registration {
    /// このまま使えるか = command が実在し、必要な env の転送も揃っている
    fn is_usable(&self, agent: WorkerAgent, tako_binary: &str) -> bool {
        if self.command.as_deref() != Some(tako_binary) {
            return false;
        }
        if !registration_is_alive(self.command.as_deref()) {
            return false;
        }
        !needs_env_allowlist(agent) || env_allowlist_covers(&self.env_vars, CODEX_FORWARD_ENV)
    }
}

/// 現在の登録を CLI / 設定ファイルから読む。
///
/// 読めない（CLI が失敗した・設定が無い）は空の登録。**一覧の CLI が上限で返らなかったときだけ**
/// [`AgentMcpError::TimedOut`] を返す（#2967。「未登録」と混ぜると、返らない CLI へ `mcp add` を
/// もう一度撃って同じだけ待つ）
fn read_registration(agent: WorkerAgent, bin: &str) -> Result<Registration, AgentMcpError> {
    Ok(match agent {
        WorkerAgent::Codex => {
            let out = match run(agent, bin, &list_args(agent)) {
                Ok(out) => out,
                Err(e @ AgentMcpError::TimedOut { .. }) => return Err(e),
                Err(_) => return Ok(Registration::default()),
            };
            if !out.status.success() {
                return Ok(Registration::default());
            }
            let listing = String::from_utf8_lossy(out.stdout.as_slice()).to_string();
            Registration {
                command: codex_registered_command(&listing),
                env_vars: codex_registered_env_vars(&listing),
            }
        }
        // agy の `mcp list` は表形式（列幅がバージョンで動く）なので設定 JSON を読む。
        // agy は親 env をそのまま渡すので env_vars は空のままでよい（実測）
        WorkerAgent::Agy => {
            let Some(path) = config_path(agent) else {
                return Ok(Registration::default());
            };
            let Ok(content) = std::fs::read_to_string(path) else {
                return Ok(Registration::default());
            };
            Registration {
                command: agy_registered_command(&content),
                env_vars: Vec::new(),
            }
        }
        WorkerAgent::Claude => Registration::default(),
    })
}

/// codex の `[mcp_servers.tako]` へ `env_vars` を足す。
/// `codex mcp add` にはこれを書くフラグが無く、**再 add で消える**ので add の後に呼ぶ
fn apply_env_allowlist(agent: WorkerAgent) -> Result<(), AgentMcpError> {
    if !needs_env_allowlist(agent) {
        return Ok(());
    }
    let path = config_path(agent).ok_or(AgentMcpError::NotReflected { agent })?;
    apply_env_allowlist_at(
        agent,
        &path,
        &crate::config_io::AgentConfigWrite::from_env(),
        crate::config_io::mcp_write_legacy(),
    )
}

/// [`apply_env_allowlist`] の書き先と書き方を引数で受ける版（テストが A/B の腕と注入を渡す口）。
///
/// `config.toml` は codex 本体と事前信頼（`ensure_codex_trusted_at`）も書くので、共通の書き手
/// （書き込みごとに固有の tmp 名・`sync_all`・mode の引き継ぎ・パスごとの錠・置き換える直前の読み直し）を通す
/// （#3061。修正前は `std::fs::write` の直書きで、読んでから書くまでに足された信頼の行を消しえた）。
/// 無い（`mcp add` が書いたはずのファイルが無い）・tako の節が無いときは `NotReflected`
fn apply_env_allowlist_at(
    agent: WorkerAgent,
    path: &std::path::Path,
    w: &crate::config_io::AgentConfigWrite<'_>,
    legacy: bool,
) -> Result<(), AgentMcpError> {
    crate::config_io::update_mcp_config_with(path, w, legacy, |text| {
        let text = text.ok_or(AgentMcpError::NotReflected { agent })?;
        let updated = upsert_env_vars_toml(text, SERVER_NAME, CODEX_FORWARD_ENV)
            .ok_or(AgentMcpError::NotReflected { agent })?;
        Ok((updated != text).then_some(updated))
    })
    .map(|_| ())
    .map_err(|e| AgentMcpError::from_config_write(agent, path, e))
}

/// codex / agy へ tako MCP サーバーを登録する。
///
/// 既に生きた登録があれば何もしない（`configured = false`）。
/// 死んだパスが残っていれば付け替える（`repaired = true`）。
pub fn register(agent: WorkerAgent, tako_binary: &str) -> Result<AgentMcpResult, AgentMcpError> {
    if !handled_here(agent) {
        return Err(AgentMcpError::NotSupportedHere { agent });
    }
    let bin = tako_core::platform::exe::find(agent.as_str())
        .ok_or(AgentMcpError::CliNotFound { agent })?;

    // 一覧が返らなければ `mcp add` を撃たずに返す（同じ CLI をもう一度上限まで待たない。#2967）
    let existing = read_registration(agent, &bin)?;
    if existing.is_usable(agent, tako_binary) {
        return Ok(AgentMcpResult {
            agent,
            configured: false,
            already_existed: true,
            repaired: false,
            old_command: None,
            target_path: config_path(agent),
            command: tako_binary.to_string(),
        });
    }

    let old_command = existing.command.clone().filter(|c| !c.is_empty());
    // 「登録はあるが command が死んでいた」ときだけ修復扱い。env の転送が
    // 足りないだけ（旧 tako が入れた登録）は付け替えではないので repaired にしない
    let repaired = old_command
        .as_deref()
        .is_some_and(|c| !registration_is_alive(Some(c)));

    let args = add_args(agent, tako_binary);
    let out = run(agent, &bin, &args)?;
    if !out.status.success() {
        return Err(AgentMcpError::CommandFailed {
            agent,
            code: out.status.code(),
            stderr: {
                let e = String::from_utf8_lossy(out.stderr.as_slice()).to_string();
                if e.trim().is_empty() {
                    String::from_utf8_lossy(out.stdout.as_slice()).to_string()
                } else {
                    e
                }
            },
        });
    }
    // add の後（add は env_vars を消す）
    apply_env_allowlist(agent)?;

    // 書けたと言われても本当に効いているかを確認する（無言死させない。#979 スコープ 3）。
    // command が読めない = 判定材料が無いだけなので成功として扱うが、
    // 読めたのに食い違う・env の転送が欠けるなら NotReflected。
    // 確かめの一覧が上限で返らないとき（#2967）も読めないのと同じ扱い: `mcp add` は成功で終わっている
    // （打ち切りの知らせは門番が stderr へ出す）
    let after = read_registration(agent, &bin).unwrap_or_default();
    if after.command.is_some() && !after.is_usable(agent, tako_binary) {
        return Err(AgentMcpError::NotReflected { agent });
    }

    Ok(AgentMcpResult {
        agent,
        configured: true,
        already_existed: repaired,
        repaired,
        old_command,
        target_path: config_path(agent),
        command: tako_binary.to_string(),
    })
}

/// いまの登録状態（`tako setup` のプラン表示・`--check` の診断用）。
///
/// **`EnvMissing` を分けているのが要点**: 登録行があっても env の転送が欠けていれば
/// `tako mcp serve` は 0 ツールを返すので、「未登録」とも「使える」とも言えない
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpState {
    /// この経路の対象でない（claude）/ CLI 未導入 / 読み取れない
    Unknown,
    /// tako の登録が無い
    NotRegistered,
    /// 登録はあるが command のパスが実在しない
    Dead { command: String },
    /// 登録はあるが env の転送指定が足りない（= ツールが 0 個になる）
    EnvMissing { command: String },
    /// そのまま使える
    Ready { command: String },
}

impl McpState {
    /// 登録行に書かれている command（あれば）
    pub fn command(&self) -> Option<&str> {
        match self {
            Self::Dead { command } | Self::EnvMissing { command } | Self::Ready { command } => {
                Some(command)
            }
            Self::Unknown | Self::NotRegistered => None,
        }
    }

    /// このままツールが見える状態か
    pub fn is_ready(&self) -> bool {
        matches!(self, Self::Ready { .. })
    }

    /// 「なぜ使えないか」の短い説明（`tako setup` のプラン表示用。None = 説明不要）
    pub fn describe_gap(&self) -> Option<&'static str> {
        match self {
            Self::NotRegistered => Some("未登録"),
            Self::Dead { .. } => Some("登録パス消失"),
            Self::EnvMissing { .. } => Some("env 転送なし"),
            Self::Unknown | Self::Ready { .. } => None,
        }
    }
}

/// claude の tako MCP 登録の健全性（**claude だけ読み方が違う**）。
///
/// 書き手が `dispatch::setup_mcp`（`claude mcp add` ではなく `~/.claude.json` へ
/// 直接書く形）なので [`handled_here`] は false で、[`state`] は `Unknown` を返す。
/// `tako setup --check` / `check_health` はどちらもここを読む（#1505）。
///
/// 返り値: (登録あり, 登録パスが生きている)
pub fn claude_health() -> (bool, bool) {
    let (registered, alive, _) = claude_health_now();
    (registered, alive)
}

/// [`claude_health`] に**打ち切りの知らせ**（#1503）を添えた口。
///
/// 実行ファイルの解決はここ 1 か所（呼び手が `exe::find("claude")` を書き直さない）。
/// 解決（unix はログインシェルの `command -v`）を上限で打ち切ったら、その知らせを返す
/// （= 未登録ではなく**確かめられなかった**。#1533）
pub fn claude_health_now() -> (bool, bool, Option<tako_core::probe::TimeoutNotice>) {
    let found = tako_core::platform::exe::find_bounded("claude");
    let Some(binary) = found.path else {
        return (false, false, found.timeout);
    };
    claude_health_probe(&binary)
}

/// [`claude_health`] の本体（実行ファイルを名指しで渡す口）。
///
/// **上限つきの問い合わせを通す**（#1503）。`claude mcp list` は登録済みの
/// MCP サーバへ 1 台ずつ繋いで健全性を見るので、サーバが 1 つ無応答だと返らなくなる
/// （#1500 の R4 = setup が無言で 6 分固まった実測の出どころ）。
/// 上限で打ち切ったときは「未登録」と同じ扱いで先へ進む（登録し直せば済む）
pub fn claude_health_with(binary: &str) -> (bool, bool) {
    let (registered, alive, _) = claude_health_probe(binary);
    (registered, alive)
}

/// [`claude_health_with`] に**打ち切りの知らせ**（#1503）を添えた口。
///
/// 診断（`tako setup --check` / `check_health`）は「確認できなかった」ことを
/// JSON へも載せる（設計原則 5: 人が読める知らせは AI からも読める）
pub fn claude_health_probe(binary: &str) -> (bool, bool, Option<tako_core::probe::TimeoutNotice>) {
    let outcome = crate::agent_probe::output_with_timeout(binary, &["mcp", "list"]);
    let notice = outcome.timeout_notice();
    let Some(output) = outcome.into_output().filter(|o| o.status.success()) else {
        return (false, false, notice);
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    if !claude_listing_has_tako(&stdout) {
        return (false, false, notice);
    }
    // ~/.claude.json から登録パスを直接読む（claude mcp list の出力は
    // チェック印の有無やフォーマットがバージョンで変わり得るため）
    let path_alive = claude_registered_command()
        .map(|p| std::path::Path::new(&p).is_file())
        .unwrap_or(true); // 読めなければ楽観判定
    (true, path_alive, notice)
}

/// `claude mcp list` の出力に tako の行があるか（**純粋関数**）
pub fn claude_listing_has_tako(stdout: &str) -> bool {
    stdout.lines().any(|line| {
        let lower = line.to_lowercase();
        lower.contains("tako") && !lower.contains("no mcp")
    })
}

/// claude の MCP 登録（user スコープ）から tako の command パスを読み取る。
///
/// 読む場所は登録の書き先と同じ 1 実装（[`claude_user_config_json`] → `dispatch::mcp_target_path`）。
/// #2906 の前は `~/.claude.json` 決め打ちで、`CLAUDE_CONFIG_DIR` を向けた環境では
/// `$CLAUDE_CONFIG_DIR/.claude.json` の登録を読めず、健全性が「読めない = 楽観判定」になっていた
pub fn claude_registered_command() -> Option<String> {
    crate::dispatch::read_mcp_registration(&crate::dispatch::McpScope::User)
}

/// claude の MCP の user スコープの書き先（**このプロセスが起こす claude が実際に書く場所**。#2906）。
///
/// `claude mcp add --scope user` は子の env の `CLAUDE_CONFIG_DIR` に従って
/// `$CLAUDE_CONFIG_DIR/.claude.json`（未設定・空なら `~/.claude.json`）へ書く。子はこのプロセスの
/// env を継ぐので、見るのは**このプロセスの** env（CLI の `tako setup` / `tako setup-mcp` は
/// 打ったシェルの値、MCP の `tako_setup_mcp`・設定画面の登録は GUI の値）。
/// 規則そのものは `tako_core::claude_config`（`setup_undo::claude_json_paths` と同じ 1 実装）。
///
/// 登録の書き先・登録済みの判定・健全性の判定・直書き・表示はすべてここを通る
/// （`dispatch::mcp_target_path(McpScope::User)`。自分で `.claude.json` を join しない）
pub fn claude_user_config_json() -> Option<std::path::PathBuf> {
    claude_user_config_json_with(
        std::env::var(crate::orchestrator::CLAUDE_CONFIG_DIR_ENV)
            .ok()
            .as_deref(),
        tako_core::paths::home_dir()
            .filter(|p| p.is_absolute())
            .as_deref(),
        tako_core::paths::is_verification_process(),
    )
}

/// [`claude_user_config_json`] の判定（env とホームを引数で受ける = テストで env を書き換えない）。
///
/// **検証プロセスは一時 dir の外を指す `CLAUDE_CONFIG_DIR` を見ない**: 検証（`cargo test`・
/// 隔離 GUI・作業シェルから叩く CLI）の env は利用者の生きた設定 dir を継いでいることがあり、
/// 直書き（claude CLI が無いとき）がそこへ書いてしまう。その場合は修正前と同じホーム直下へ倒す
/// （判定は tako mod の書き込みの番人 `claude_mod_install::write_guard` と同じ 1 実装）
pub fn claude_user_config_json_with(
    config_dir_env: Option<&str>,
    home: Option<&std::path::Path>,
    verification: bool,
) -> Option<std::path::PathBuf> {
    let dir = tako_core::claude_config::explicit_config_dir(config_dir_env)
        .filter(|dir| tako_core::claude_mod_install::write_guard(dir, verification).is_ok());
    tako_core::claude_config::global_json(dir.as_deref(), home)
}

// --- アカウントごとの tako の MCP（Issue #2912） ---------------------------------

/// アカウントの設定 dir の user scope にある tako の登録（診断用。#2912）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountMcpState {
    /// 登録があり、登録パスの実行ファイルもある
    Registered,
    /// 登録はあるが登録パスの実行ファイルが無い
    PathGone,
    /// 登録が無い（`.claude.json` が無い・`mcpServers` に tako のブリッジが無い）
    Missing,
    /// `.claude.json` を読めない・JSON として解釈できない
    Unreadable,
}

/// accounts.yaml の 1 アカウントの tako の MCP（診断の材料。#2912）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountMcp {
    /// accounts.yaml のキー
    pub name: String,
    /// アカウントの設定 dir（`inherit: true` = `None` = `CLAUDE_CONFIG_DIR` を設定しない既定の資格情報）
    pub config_dir: Option<String>,
    pub state: AccountMcpState,
    /// 登録の command（登録があるときだけ）
    pub command: Option<String>,
}

/// `.claude.json` の中身から tako の登録を読む（**純関数**。`text` = `None` はファイルが無い）。
///
/// tako のブリッジの見分け方は #2412 の絞り込みと同じ `worker_mcp::is_tako_server`
/// （名前が `tako`、または中身が `<…>/tako mcp serve` = 別名で登録した場合）
pub fn account_registration_in(
    text: Option<&str>,
    path_alive: impl Fn(&str) -> bool,
) -> (AccountMcpState, Option<String>) {
    let Some(text) = text else {
        return (AccountMcpState::Missing, None);
    };
    let Ok(root) = serde_json::from_str::<serde_json::Value>(text) else {
        return (AccountMcpState::Unreadable, None);
    };
    let found = root
        .get("mcpServers")
        .and_then(serde_json::Value::as_object)
        .and_then(|servers| {
            servers
                .iter()
                .find(|(name, def)| crate::worker_mcp::is_tako_server(name, def))
        })
        .map(|(_, def)| {
            def.get("command")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_string()
        });
    match found {
        None => (AccountMcpState::Missing, None),
        Some(cmd) if path_alive(&cmd) => (AccountMcpState::Registered, Some(cmd)),
        Some(cmd) => (AccountMcpState::PathGone, Some(cmd)),
    }
}

/// accounts.yaml の全アカウントについて、その設定 dir の user scope の tako の登録を読む（**読むだけ**。#2912）。
///
/// 置き場の規則は `tako_core::claude_config::global_json`（`CLAUDE_CONFIG_DIR=X` なら `X/.claude.json`・
/// inherit はホーム直下 = #2906）。inherit のホームは検証プロセスでは検証用のホーム（本物を読まない）。
/// accounts.yaml が読めない・壊れたエントリは飛ばす（診断の付随情報なので、ここで失敗させない）
pub fn account_mcp_states() -> Vec<AccountMcp> {
    let Ok(accounts) = crate::orchestrator::AccountsConfig::load() else {
        return Vec::new();
    };
    let home = crate::orchestrator::agent_config_home();
    accounts
        .list_resolved_typed()
        .into_iter()
        .filter_map(|(name, resolved)| {
            let config_dir = resolved.ok()?.config_dir.path().map(str::to_string);
            let file = tako_core::claude_config::global_json(
                config_dir.as_deref().map(std::path::Path::new),
                home.as_deref(),
            );
            let alive = |cmd: &str| std::path::Path::new(cmd).is_file();
            let (state, command) = match file.map(std::fs::read_to_string) {
                Some(Ok(text)) => account_registration_in(Some(&text), alive),
                // 無いのは「登録が無い」、権限などで読めないのは「確かめられない」
                Some(Err(e)) if e.kind() != std::io::ErrorKind::NotFound => {
                    (AccountMcpState::Unreadable, None)
                }
                _ => account_registration_in(None, alive),
            };
            Some(AccountMcp {
                name,
                config_dir,
                state,
                command,
            })
        })
        .collect()
}

/// いまの登録状態を読む（CLI を 1 回だけ起こす）
pub fn state(agent: WorkerAgent) -> McpState {
    if !handled_here(agent) {
        return McpState::Unknown;
    }
    let Some(bin) = tako_core::platform::exe::find(agent.as_str()) else {
        return McpState::Unknown;
    };
    // 一覧が上限で返らない（#2967）= 読み取れない（未登録とは言わない）
    let Ok(reg) = read_registration(agent, &bin) else {
        return McpState::Unknown;
    };
    let Some(command) = reg.command.filter(|c| !c.is_empty()) else {
        return McpState::NotRegistered;
    };
    if !registration_is_alive(Some(&command)) {
        return McpState::Dead { command };
    }
    if needs_env_allowlist(agent) && !env_allowlist_covers(&reg.env_vars, CODEX_FORWARD_ENV) {
        return McpState::EnvMissing { command };
    }
    McpState::Ready { command }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #2912: アカウントの設定 dir の `.claude.json` から tako の登録を読む（名前 `tako` か `<…>/tako mcp serve`）
    #[test]
    fn issue2912_アカウントの設定dirの登録を読む() {
        let alive = |cmd: &str| cmd == "/opt/tako";
        let reg = |text: Option<&str>| account_registration_in(text, alive);
        assert_eq!(
            reg(None),
            (AccountMcpState::Missing, None),
            "ファイルが無い"
        );
        assert_eq!(reg(Some("{ broken")), (AccountMcpState::Unreadable, None));
        assert_eq!(
            reg(Some(
                r#"{"mcpServers":{"github":{"command":"npx","args":["-y","g"]}}}"#
            )),
            (AccountMcpState::Missing, None),
            "ほかの server だけ"
        );
        assert_eq!(reg(Some("{}")), (AccountMcpState::Missing, None));
        assert_eq!(
            reg(Some(
                r#"{"mcpServers":{"tako":{"command":"/opt/tako","args":["mcp","serve"]}}}"#
            )),
            (AccountMcpState::Registered, Some("/opt/tako".into()))
        );
        assert_eq!(
            reg(Some(
                r#"{"mcpServers":{"tako":{"command":"/gone/tako","args":["mcp","serve"]}}}"#
            )),
            (AccountMcpState::PathGone, Some("/gone/tako".into()))
        );
        // 別名で登録したブリッジも tako と見る（#2412 の見分け方と同じ）
        assert_eq!(
            reg(Some(
                r#"{"mcpServers":{"tako-dev":{"command":"/opt/tako","args":["mcp","serve"]}}}"#
            )),
            (AccountMcpState::Registered, Some("/opt/tako".into()))
        );
    }

    /// #2906: claude の MCP の書き先は `CLAUDE_CONFIG_DIR` に従う（空は未設定と同じ）
    #[test]
    fn claudeのmcpの書き先はclaude_config_dirに従う() {
        let home = std::path::Path::new("/home/testuser");
        let at = |env: Option<&str>| claude_user_config_json_with(env, Some(home), false);
        assert_eq!(at(None), Some(home.join(".claude.json")));
        assert_eq!(at(Some("")), Some(home.join(".claude.json")));
        assert_eq!(
            at(Some("/home/testuser/.claude-alt")),
            Some(std::path::PathBuf::from(
                "/home/testuser/.claude-alt/.claude.json"
            ))
        );
        // ホームが引けなくても、明示された設定 dir があればそこ
        assert_eq!(
            claude_user_config_json_with(Some("/x/.claude-b"), None, false),
            Some(std::path::PathBuf::from("/x/.claude-b/.claude.json"))
        );
        assert_eq!(claude_user_config_json_with(None, None, false), None);
    }

    /// #2906: 検証プロセスは一時 dir の外を指す `CLAUDE_CONFIG_DIR`（作業シェルが継いだ利用者の
    /// 生きた設定 dir）を見ず、修正前と同じホーム直下へ倒す。一時 dir の中なら見る
    #[test]
    fn 検証プロセスは一時dirの外のclaude_config_dirを見ない() {
        let home = std::path::Path::new("/home/testuser");
        // 製品の経路なら見る
        assert_eq!(
            claude_user_config_json_with(Some("/opt/testuser/.claude-alt"), Some(home), false),
            Some(std::path::PathBuf::from(
                "/opt/testuser/.claude-alt/.claude.json"
            ))
        );
        // 検証プロセスでは見ない（`..` で一時 dir から抜ける形も）
        assert_eq!(
            claude_user_config_json_with(Some("/opt/testuser/.claude-alt"), Some(home), true),
            Some(home.join(".claude.json"))
        );
        // 固定名安全: 作らない・消さないパス（`..` で一時 dir から抜ける形の判定だけを見る）
        let escape = std::env::temp_dir().join("..").join("..").join(".claude-x");
        assert_eq!(
            claude_user_config_json_with(escape.to_str(), Some(home), true),
            Some(home.join(".claude.json"))
        );
        // 一時 dir の中なら検証プロセスでも見る
        let scratch = tako_core::test_residue::ScratchDir::new("i2906-guard");
        let inside = scratch.join(".claude-alt");
        assert_eq!(
            claude_user_config_json_with(inside.to_str(), Some(home), true),
            Some(inside.join(".claude.json"))
        );
    }

    #[test]
    fn add_argsはcodexとagyで実測どおりの書式になる() {
        // 実測（2026-08-27）: どちらも `--` の後ろにコマンドと引数を並べる
        assert_eq!(
            add_args(WorkerAgent::Codex, "/opt/tako"),
            vec!["mcp", "add", "tako", "--", "/opt/tako", "mcp", "serve"]
        );
        assert_eq!(
            add_args(WorkerAgent::Agy, "/opt/tako"),
            vec!["mcp", "add", "tako", "--", "/opt/tako", "mcp", "serve"]
        );
    }

    #[test]
    fn add_argsはclaudeの書式を組まない() {
        // claude は --scope / --transport が要る別書式。取り違えて壊さないよう空にしてある
        assert_eq!(
            add_args(WorkerAgent::Claude, "/opt/tako"),
            vec!["mcp", "add"]
        );
        assert!(!handled_here(WorkerAgent::Claude));
        assert!(handled_here(WorkerAgent::Codex));
        assert!(handled_here(WorkerAgent::Agy));
    }

    #[test]
    fn codexの一覧jsonからtakoのcommandを読む() {
        // 実測の出力をそのまま fixture 化（余計なサーバーが混ざっていても拾える）
        let listing = r#"[
          {"name":"node_repl","transport":{"type":"stdio","command":"/x/node","args":[]}},
          {"name":"tako","enabled":true,"transport":{"type":"stdio","command":"/usr/local/bin/tako","args":["mcp","serve"],"env":null,"env_vars":[],"cwd":null}}
        ]"#;
        assert_eq!(
            codex_registered_command(listing).as_deref(),
            Some("/usr/local/bin/tako")
        );
        assert_eq!(codex_registered_command("[]"), None);
        assert_eq!(codex_registered_command("not json"), None);
    }

    #[test]
    fn agyの設定jsonからtakoのcommandを読む() {
        let cfg = r#"{"mcpServers":{"tako":{"args":["mcp","serve"],"command":"/usr/local/bin/tako","disabled":false}}}"#;
        assert_eq!(
            agy_registered_command(cfg).as_deref(),
            Some("/usr/local/bin/tako")
        );
        assert_eq!(agy_registered_command(r#"{"mcpServers":{}}"#), None);
        assert_eq!(agy_registered_command(""), None);
    }

    #[test]
    fn 生きている登録の判定は実ファイルの存在で決まる() {
        assert!(!registration_is_alive(None));
        assert!(!registration_is_alive(Some("")));
        assert!(!registration_is_alive(Some("/no/such/tako-979")));
        // 必ず存在する実ファイルで正例を作る（プラットフォーム非依存に
        // したいので現在の実行ファイルを使う）
        let me = std::env::current_exe().unwrap();
        assert!(registration_is_alive(Some(me.to_str().unwrap())));
    }

    #[test]
    fn 未導入と非対応スコープのエラーは理由と次の一手を両方言う() {
        // 文面は日英を明示して見る（Display は表示言語のグローバル = 並列のテストで変わりうる。#2365）
        use tako_core::i18n::Lang;
        let e = AgentMcpError::CliNotFound {
            agent: WorkerAgent::Codex,
        };
        assert_eq!(e.kind(), "cli_not_found");
        for (lang, next) in [(Lang::Ja, "次の一手"), (Lang::En, "Next step")] {
            let msg = e.text_in(lang);
            assert!(msg.contains("codex"), "{msg}");
            assert!(msg.contains(next), "{msg}");
            assert!(msg.contains("tako setup-mcp --agent codex"), "{msg}");
        }

        let e = AgentMcpError::ScopeUnsupported {
            agent: WorkerAgent::Agy,
            scope: "project",
        };
        assert_eq!(e.kind(), "scope_unsupported");
        for (lang, next) in [(Lang::Ja, "次の一手"), (Lang::En, "Next step")] {
            let msg = e.text_in(lang);
            assert!(msg.contains("project"), "{msg}");
            assert!(msg.contains(next), "{msg}");
        }
    }

    #[test]
    fn 全分類が理由と次の一手を持つ() {
        // 分類を増やしたときに文面を書き忘れないための番犬
        let all = [
            AgentMcpError::CliNotFound {
                agent: WorkerAgent::Codex,
            },
            AgentMcpError::ScopeUnsupported {
                agent: WorkerAgent::Codex,
                scope: "project",
            },
            AgentMcpError::Spawn {
                agent: WorkerAgent::Codex,
                detail: "permission denied".into(),
            },
            AgentMcpError::CommandFailed {
                agent: WorkerAgent::Codex,
                code: Some(2),
                stderr: "boom".into(),
            },
            AgentMcpError::NotReflected {
                agent: WorkerAgent::Codex,
            },
            AgentMcpError::NotSupportedHere {
                agent: WorkerAgent::Claude,
            },
            AgentMcpError::TimedOut {
                agent: WorkerAgent::Codex,
                step: "mcp add".into(),
                waited_secs: 15,
            },
        ];
        let mut kinds = std::collections::HashSet::new();
        for e in &all {
            for (lang, next) in [
                (tako_core::i18n::Lang::Ja, "次の一手"),
                (tako_core::i18n::Lang::En, "Next step"),
            ] {
                let msg = e.text_in(lang);
                assert!(!msg.is_empty(), "{:?}", e);
                // NotSupportedHere は配線ミスの内部エラーなので次の一手は要らない
                if !matches!(e, AgentMcpError::NotSupportedHere { .. }) {
                    assert!(msg.contains(next), "次の一手が無い: {msg}");
                }
            }
            assert!(kinds.insert(e.kind()), "kind が重複: {}", e.kind());
        }
        assert_eq!(kinds.len(), 7);
    }

    /// #2967: 打ち切りは「確かめられなかった」と言い、名札にも文にも tako の実体のパスを載せない（#927）
    #[test]
    fn issue2967_打ち切りは確かめられなかったと言いパスを載せない() {
        let args = add_args(WorkerAgent::Codex, "/x/dev/tako/target/debug/tako");
        assert_eq!(step_of(&args), "mcp add");
        assert_eq!(step_of(&list_args(WorkerAgent::Codex)), "mcp list");
        let e = AgentMcpError::TimedOut {
            agent: WorkerAgent::Agy,
            step: step_of(&add_args(WorkerAgent::Agy, "/x/tako")),
            waited_secs: 15,
        };
        assert_eq!(e.kind(), "timed_out");
        let ja = e.text_in(tako_core::i18n::Lang::Ja);
        let en = e.text_in(tako_core::i18n::Lang::En);
        assert!(
            ja.starts_with("agy mcp add が 15 秒で応答しなかった"),
            "{ja}"
        );
        assert!(ja.contains("確かめられませんでした"), "{ja}");
        assert!(ja.contains("tako setup-mcp --agent agy"), "{ja}");
        assert!(
            en.starts_with("agy mcp add did not respond within 15 seconds"),
            "{en}"
        );
        assert!(en.contains("could not be confirmed"), "{en}");
        // 「未登録」「失敗」とは言わない（打ち切りは結果を知らない）
        assert!(!ja.contains("失敗しました"), "{ja}");
        assert!(!en.contains(" failed"), "{en}");
    }

    #[test]
    fn 設定ファイルの置き場はエージェントごとに分かれる() {
        // CODEX_HOME / HOME はプロセス全体の状態なので、ここでは
        // 「同じ HOME でも 3 エージェントが別の場所を指す」ことだけを見る
        let paths: Vec<_> = WorkerAgent::ALL
            .into_iter()
            .filter_map(config_path)
            .collect();
        assert_eq!(paths.len(), 3, "3 エージェントとも置き場を持つ");
        let uniq: std::collections::HashSet<_> = paths.iter().collect();
        assert_eq!(uniq.len(), 3, "置き場が重なっている: {paths:?}");
        assert!(paths
            .iter()
            .any(|p| p.ends_with("mcp_config.json") && p.to_string_lossy().contains(".gemini")));
        assert!(paths.iter().any(|p| p.ends_with("config.toml")));
        assert!(paths.iter().any(|p| p.ends_with(".claude.json")));
    }

    #[test]
    fn 転送するenvはmcpブリッジが読むものだけ() {
        // `tako mcp serve` が読むのは SOCKET / TOKEN / PANE_ID / ORCHESTRATOR_ROLE。
        // 値ではなく名前を並べるので、設定ファイルへトークンが残らない
        assert_eq!(
            CODEX_FORWARD_ENV,
            &[
                "TAKO_SOCKET",
                "TAKO_TOKEN",
                "TAKO_PANE_ID",
                "TAKO_ORCHESTRATOR_ROLE"
            ]
        );
        assert!(CODEX_FORWARD_ENV.iter().all(|v| !v.contains('=')));
        // codex だけが許可リストを要る（agy は親 env をそのまま渡す = 実測）
        assert!(needs_env_allowlist(WorkerAgent::Codex));
        assert!(!needs_env_allowlist(WorkerAgent::Agy));
        assert!(!needs_env_allowlist(WorkerAgent::Claude));
    }

    #[test]
    fn codexの一覧jsonからenv_varsを読む() {
        let listing = r#"[{"name":"tako","transport":{"type":"stdio","command":"/x/tako","args":["mcp","serve"],"env":null,"env_vars":["TAKO_SOCKET","TAKO_TOKEN"],"cwd":null}}]"#;
        assert_eq!(
            codex_registered_env_vars(listing),
            vec!["TAKO_SOCKET".to_string(), "TAKO_TOKEN".to_string()]
        );
        // 実測どおり `env_vars: []` が既定
        let empty = r#"[{"name":"tako","transport":{"command":"/x/tako","env_vars":[]}}]"#;
        assert!(codex_registered_env_vars(empty).is_empty());
        assert!(codex_registered_env_vars("[]").is_empty());
        assert!(codex_registered_env_vars("not json").is_empty());
    }

    #[test]
    fn 許可リストの被覆判定は部分集合では通らない() {
        let full: Vec<String> = CODEX_FORWARD_ENV.iter().map(|s| s.to_string()).collect();
        assert!(env_allowlist_covers(&full, CODEX_FORWARD_ENV));
        // 余計なものが混ざっていても通る（ユーザーが足したものを消さない）
        let mut extra = full.clone();
        extra.push("MY_OWN".into());
        assert!(env_allowlist_covers(&extra, CODEX_FORWARD_ENV));
        // 1 つ欠けたら通さない = 0 ツールになる登録を「登録済み」と言わない
        let short: Vec<String> = full[..full.len() - 1].to_vec();
        assert!(!env_allowlist_covers(&short, CODEX_FORWARD_ENV));
        assert!(!env_allowlist_covers(&[], CODEX_FORWARD_ENV));
    }

    #[test]
    fn env_varsの挿入は他の行をバイト単位で保つ() {
        // 実測の形（codex mcp add 直後）+ ユーザーのコメントと別サーバー
        let text = "# 大事なコメント\nmodel = \"gpt-5.6\"\n\n[mcp_servers.other]\ncommand = \"/bin/true\"\n\n[mcp_servers.tako]\ncommand = \"/x/tako\"\nargs = [\"mcp\", \"serve\"]\n";
        let out = upsert_env_vars_toml(text, "tako", &["A", "B"]).expect("tako セクションがある");
        assert!(out.contains("env_vars = [\"A\", \"B\"]"), "{out}");
        // 対象セクション以外は 1 文字も変わらない
        assert!(out.starts_with("# 大事なコメント\nmodel = \"gpt-5.6\"\n\n[mcp_servers.other]\ncommand = \"/bin/true\"\n"), "{out}");
        assert!(out.contains("args = [\"mcp\", \"serve\"]"));
        assert!(out.ends_with('\n'), "末尾改行を保つ");
        // 2 回目は同じ結果（冪等）= 行が増えない
        let again = upsert_env_vars_toml(&out, "tako", &["A", "B"]).unwrap();
        assert_eq!(again, out);
        assert_eq!(again.matches("env_vars").count(), 1);
    }

    #[test]
    fn env_varsの挿入は既存の値を差し替える() {
        let text = "[mcp_servers.tako]\nenv_vars = [\"OLD\"]\ncommand = \"/x/tako\"\n";
        let out = upsert_env_vars_toml(text, "tako", &["NEW"]).unwrap();
        assert!(out.contains("env_vars = [\"NEW\"]"), "{out}");
        assert!(!out.contains("OLD"), "{out}");
        assert_eq!(out.matches("env_vars").count(), 1);
    }

    #[test]
    fn 複数行配列の途中の行を見出しと誤認しない() {
        assert!(is_table_header("[mcp_servers.tako]"));
        assert!(is_table_header("[features]"));
        assert!(is_table_header("[[bin]]"));
        // 配列の要素行（カンマを含む / 空）は見出しではない
        assert!(!is_table_header("[1, 2]"));
        assert!(!is_table_header("[]"));
        assert!(!is_table_header("]"));
        assert!(!is_table_header("command = \"/x\""));

        // 実害の再現: 見出しを誤認するとセクション境界がずれて env_vars が 2 本残る
        let text =
            "[mcp_servers.tako]\nenv_vars = [\"OLD\"]\nmatrix = [\n  [1, 2]\n]\ncommand = \"/x\"\n";
        let out = upsert_env_vars_toml(text, "tako", &["NEW"]).unwrap();
        assert_eq!(out.matches("env_vars").count(), 1, "{out}");
        assert!(out.contains("env_vars = [\"NEW\"]"), "{out}");
        assert!(out.contains("[1, 2]"), "配列の中身は残す: {out}");
    }

    #[test]
    fn crlfのファイルを行末ごと書き換えない() {
        let text = "[mcp_servers.tako]\r\ncommand = \"/x\"\r\n";
        let out = upsert_env_vars_toml(text, "tako", &["A"]).unwrap();
        assert!(out.contains("\r\n"), "{out:?}");
        assert!(!out.contains("\n\n"), "LF だけの行を混ぜない: {out:?}");
        assert_eq!(out.matches('\r').count(), out.lines().count(), "{out:?}");
        // LF のファイルは LF のまま
        let lf = "[mcp_servers.tako]\ncommand = \"/x\"\n";
        let out = upsert_env_vars_toml(lf, "tako", &["A"]).unwrap();
        assert!(!out.contains('\r'), "{out:?}");
    }

    #[test]
    fn 対象セクションが無ければnoneで反映失敗を伝える() {
        let text = "[mcp_servers.other]\ncommand = \"/bin/true\"\n";
        assert!(upsert_env_vars_toml(text, "tako", &["A"]).is_none());
        assert!(upsert_env_vars_toml("", "tako", &["A"]).is_none());
        // 隣のセクションの env_vars は消さない
        let text =
            "[mcp_servers.other]\nenv_vars = [\"KEEP\"]\n\n[mcp_servers.tako]\ncommand = \"/x\"\n";
        let out = upsert_env_vars_toml(text, "tako", &["A"]).unwrap();
        assert!(out.contains("env_vars = [\"KEEP\"]"), "{out}");
        assert!(out.contains("env_vars = [\"A\"]"), "{out}");
    }

    #[test]
    fn 使えるかの判定はcommandとenv転送の両方を見る() {
        let me = std::env::current_exe().unwrap().display().to_string();
        let full: Vec<String> = CODEX_FORWARD_ENV.iter().map(|s| s.to_string()).collect();

        // codex: env の転送が揃って初めて「使える」
        let ok = Registration {
            command: Some(me.clone()),
            env_vars: full.clone(),
        };
        assert!(ok.is_usable(WorkerAgent::Codex, &me));
        let no_env = Registration {
            command: Some(me.clone()),
            env_vars: Vec::new(),
        };
        assert!(!no_env.is_usable(WorkerAgent::Codex, &me));
        // agy は env を要らない
        assert!(no_env.is_usable(WorkerAgent::Agy, &me));
        // 死んだパス・別のパスは使えない
        let dead = Registration {
            command: Some("/gone/tako".into()),
            env_vars: full,
        };
        assert!(!dead.is_usable(WorkerAgent::Codex, &me));
        assert!(!Registration::default().is_usable(WorkerAgent::Agy, &me));
    }

    #[test]
    fn 登録状態はenv転送の欠落を未登録と混ぜない() {
        assert_eq!(McpState::Unknown.command(), None);
        assert_eq!(McpState::NotRegistered.describe_gap(), Some("未登録"));
        let dead = McpState::Dead {
            command: "/gone".into(),
        };
        assert_eq!(dead.command(), Some("/gone"));
        assert_eq!(dead.describe_gap(), Some("登録パス消失"));
        let env_missing = McpState::EnvMissing {
            command: "/x/tako".into(),
        };
        // 「登録はあるが 0 ツール」を「未登録」と言わない
        assert_eq!(env_missing.describe_gap(), Some("env 転送なし"));
        assert!(!env_missing.is_ready());
        let ready = McpState::Ready {
            command: "/x/tako".into(),
        };
        assert!(ready.is_ready());
        assert_eq!(ready.describe_gap(), None);
        // claude はこの経路の対象外
        assert_eq!(state(WorkerAgent::Claude), McpState::Unknown);
    }

    #[test]
    fn list_argsはcodexだけjsonを要求する() {
        assert!(list_args(WorkerAgent::Codex).contains(&"--json".to_string()));
        // agy の一覧は表形式（列幅がバージョンで動く）ので JSON を求めない =
        // 設定ファイルを読む側の実装と整合している
        assert!(!list_args(WorkerAgent::Agy).contains(&"--json".to_string()));
    }

    // --- #2788: 登録を外す ---

    #[test]
    fn issue2788_takoの実行ファイルだけを名指す() {
        for yes in [
            "/Applications/tako.app/Contents/MacOS/tako",
            "tako",
            r"C:\Users\testuser\AppData\Local\Programs\tako\tako.exe",
            r"C:\x\TAKO.EXE",
            "/x/tako-mcp",
        ] {
            assert!(is_tako_command(yes), "{yes}");
        }
        for no in ["", "npx", "/usr/bin/takoyaki", "/x/tako-app", "/x/tako.sh"] {
            assert!(!is_tako_command(no), "{no}");
        }
    }

    #[test]
    fn issue2788_jsonはtakoの登録だけを外し並びと字下げを保つ() {
        let text = "{\n  \"firstStartTime\": \"x\",\n  \"mcpServers\": {\n    \"mine\": {\n      \"command\": \"npx\"\n    },\n    \"tako\": {\n      \"type\": \"stdio\",\n      \"command\": \"/x/tako\",\n      \"args\": [\"mcp\", \"serve\"]\n    },\n    \"zzz\": {\n      \"command\": \"z\"\n    }\n  },\n  \"userID\": \"u\"\n}";
        let Unregister::Removed(out) = unregister_json(text) else {
            panic!("外れない: {:?}", unregister_json(text));
        };
        assert_eq!(
            out,
            "{\n  \"firstStartTime\": \"x\",\n  \"mcpServers\": {\n    \"mine\": {\n      \"command\": \"npx\"\n    },\n    \"zzz\": {\n      \"command\": \"z\"\n    }\n  },\n  \"userID\": \"u\"\n}"
        );
        // 2 回目は無い
        assert_eq!(unregister_json(&out), Unregister::Absent);
        // 末尾の改行・タブの字下げ・CRLF を保つ
        let tabbed = "{\r\n\t\"mcpServers\": {\r\n\t\t\"tako\": {\r\n\t\t\t\"command\": \"tako\"\r\n\t\t}\r\n\t}\r\n}\r\n";
        assert_eq!(
            unregister_json(tabbed),
            Unregister::Removed("{\r\n\t\"mcpServers\": {}\r\n}\r\n".into())
        );
    }

    #[test]
    fn issue2788_jsonの境界() {
        assert_eq!(unregister_json(""), Unregister::Absent);
        assert_eq!(unregister_json("{}"), Unregister::Absent);
        assert_eq!(unregister_json("{\"mcpServers\": {}}"), Unregister::Absent);
        assert_eq!(
            unregister_json("{ broken"),
            Unregister::Broken { line: 1, column: 3 }
        );
        assert_eq!(
            unregister_json(
                "{\"mcpServers\": {\"tako\": {\"command\": \"npx\", \"args\": [\"other-tako\"]}}}"
            ),
            Unregister::NotTako {
                command: "npx".into()
            }
        );
    }

    #[test]
    fn issue2788_tomlはtakoの表と子の表だけを外し他の行をバイトで保つ() {
        let before = "# codex の設定\nmodel = \"gpt\"\n\n[mcp_servers.mine]\ncommand = \"npx\"\n";
        let text = format!(
            "{before}\n[mcp_servers.tako]\nenv_vars = [\"TAKO_SOCKET\", \"TAKO_TOKEN\"]\ncommand = \"/x/tako\"\nargs = [\"mcp\", \"serve\"]\n\n[mcp_servers.tako.env]\nA = \"b\"\n"
        );
        assert_eq!(unregister_toml(&text), Unregister::Removed(before.into()));
        // 真ん中の表を外しても、次の表の注記は残り空行は二重にならない
        let mid = "model = \"gpt\"\n\n[mcp_servers.tako]\ncommand = \"/x/tako\"\nargs = [\n  \"mcp\",\n  \"serve\",\n]\n\n# 自分のサーバー\n[mcp_servers.mine]\ncommand = \"npx\"\n";
        assert_eq!(
            unregister_toml(mid),
            Unregister::Removed(
                "model = \"gpt\"\n\n# 自分のサーバー\n[mcp_servers.mine]\ncommand = \"npx\"\n"
                    .into()
            )
        );
        // 2 回目は無い
        assert_eq!(unregister_toml(before), Unregister::Absent);
    }

    #[test]
    fn issue2788_tomlの境界() {
        assert_eq!(unregister_toml(""), Unregister::Absent);
        // 壊れた行の中身（トークン等）を理由へ引用しない = 位置だけ
        assert_eq!(
            unregister_toml("a = 1\nsecret = \"sk-xxx\n"),
            Unregister::Broken {
                line: 2,
                column: 17
            }
        );
        assert_eq!(
            unregister_toml("[mcp_servers.tako]\ncommand = \"npx\"\n"),
            Unregister::NotTako {
                command: "npx".into()
            }
        );
        // インライン表は見出しの表でないので外さない（書き換えずに残す）
        assert_eq!(
            unregister_toml("[mcp_servers]\ntako = { command = \"/x/tako\" }\n"),
            Unregister::UnsupportedShape
        );
        // 引用符の見出しも同じ表として外す
        assert_eq!(
            unregister_toml("a = 1\n\n[\"mcp_servers\".'tako']\ncommand = \"tako\"\n"),
            Unregister::Removed("a = 1\n".into())
        );
    }

    #[test]
    fn issue2788_空のcodex_homeは未設定と同じ() {
        // 規則の正本は codex_session::codex_home（#2798）。ここは片付けの読み手が実際の env で
        // そこを通ることを見る（env を書き換えるのでこの 1 本だけの子で走らせる。#2400）
        if tako_core::run_alone!(issue2788_空のcodex_homeは未設定と同じ) {
            return;
        }
        let scratch = tako_core::test_residue::ScratchDir::new("agent-mcp-codex-home-2798");
        let home = scratch.path().join("home");
        let _home = crate::test_home::HomeGuard::set(&home);
        for (label, value, dir) in crate::test_home::codex_home_cases(&home, scratch.path()) {
            crate::test_home::set_codex_home(value.as_deref());
            assert_eq!(
                config_path(WorkerAgent::Codex),
                Some(dir.join("config.toml")),
                "{label}"
            );
        }
    }

    #[test]
    fn issue2788_配列の途中の行を見出しと読まない() {
        assert_eq!(toml_header_keys("[1, 2],"), None);
        assert_eq!(toml_header_keys("  [\"a\", \"b\"]"), None);
        assert_eq!(toml_header_keys("[a.b] = 1"), None);
        assert_eq!(
            toml_header_keys("[[ a . \"b.c\" ]] # x"),
            Some(vec!["a".to_string(), "b.c".to_string()])
        );
    }

    // ------------------------------------------- #3061: codex の env_vars の書き込み

    /// `codex mcp add` の直後の形（tako の節だけ・`env_vars` なし）
    const ISSUE3061_REGISTERED: &str =
        "[mcp_servers.tako]\ncommand = \"/usr/local/bin/tako\"\nargs = [\"mcp\", \"serve\"]\n";

    /// 事前信頼（`ensure_codex_trusted_at`）が足す行
    const ISSUE3061_TRUST: &str = "[projects.\"/w/issue3061\"]\ntrust_level = \"trusted\"\n";

    /// 事前信頼と同じく信頼の行を足す組み立て（既にあれば書かない）
    fn issue3061_add_trust(text: Option<&str>) -> Option<String> {
        let text = text.unwrap_or("");
        (!text.contains(ISSUE3061_TRUST)).then(|| format!("{text}\n{ISSUE3061_TRUST}"))
    }

    /// `apply_env_allowlist` が読んだ後・書く前に `other` が信頼の行を足したときの最後の中身
    fn issue3061_codex_race(
        name: &str,
        legacy: bool,
        other: crate::config_io::agent_config_testing::OtherWriter,
    ) -> (Result<(), AgentMcpError>, String) {
        use crate::config_io::agent_config_testing::{assert_no_tmp, race_in_window};
        let dir = tako_core::test_residue::ScratchDir::new(name);
        let path = dir.join("config.toml");
        std::fs::write(&path, ISSUE3061_REGISTERED).unwrap();
        let r = race_in_window(&path, other, legacy, issue3061_add_trust, |hook| {
            let w = crate::config_io::AgentConfigWrite {
                hook: Some(hook),
                ..Default::default()
            };
            apply_env_allowlist_at(WorkerAgent::Codex, &path, &w, legacy)
        });
        assert_no_tmp(&dir);
        (r, std::fs::read_to_string(&path).unwrap())
    }

    /// 受け入れ条件 2（codex）: `env_vars` を足す書き込みが、読んだ後に足された事前信頼の行を消さない。
    /// 別スレッドの事前信頼（同じプロセス = 錠）と別のプロセスの書き込み（読み直し）の両方で見る。
    /// 腕は env（`TAKO_3061_LEGACY=1` で修正前の直書き = ここが落ちる）
    #[test]
    fn issue3061_codexのenv_varsを足す間に足された信頼の行を消さない() {
        use crate::config_io::agent_config_testing::OtherWriter;
        let legacy = crate::config_io::mcp_write_legacy();
        for other in [OtherWriter::Thread, OtherWriter::Process] {
            let (r, now) = issue3061_codex_race("issue3061-codex-race", legacy, other);
            assert!(r.is_ok(), "{other:?}: 断られた: {r:?}");
            assert!(
                now.contains(ISSUE3061_TRUST),
                "{other:?}: 読んだ後に足された事前信頼の行が消えた（lost update）:\n{now}"
            );
            assert!(
                now.contains("env_vars = [\"TAKO_SOCKET\""),
                "{other:?}: env_vars が入っていない:\n{now}"
            );
        }
    }

    /// 番犬自身の検査: 修正前の直書き（`TAKO_3061_LEGACY` の旧アーム）は同じ注入で信頼の行を消す
    /// （= 上の検査の窓が本物）
    #[test]
    fn issue3061_codexの修正前の直書きは足された信頼の行を消す() {
        use crate::config_io::agent_config_testing::OtherWriter;
        for other in [OtherWriter::Thread, OtherWriter::Process] {
            let (r, now) = issue3061_codex_race("issue3061-codex-race-legacy", true, other);
            assert!(r.is_ok(), "{other:?}: {r:?}");
            assert!(
                !now.contains(ISSUE3061_TRUST) && now.contains("env_vars = ["),
                "{other:?}: 修正前の腕なのに信頼の行が残った（注入の窓が効いていない）:\n{now}"
            );
        }
    }

    /// 既に `env_vars` が揃っていれば触らない・無いファイルは作らず `NotReflected`・tako の節が無ければ
    /// `NotReflected`（どれも書かない）
    #[test]
    fn issue3061_codexの書かなくてよいときと反映されていないときは触らない() {
        let dir = tako_core::test_residue::ScratchDir::new("issue3061-codex-untouched");
        let w = crate::config_io::AgentConfigWrite::default();
        let missing = dir.join("missing.toml");
        assert!(matches!(
            apply_env_allowlist_at(WorkerAgent::Codex, &missing, &w, false),
            Err(AgentMcpError::NotReflected { .. })
        ));
        assert!(!missing.exists(), "無いファイルを作った");

        let other = dir.join("other.toml");
        std::fs::write(&other, "[mcp_servers.other]\ncommand = \"x\"\n").unwrap();
        assert!(matches!(
            apply_env_allowlist_at(WorkerAgent::Codex, &other, &w, false),
            Err(AgentMcpError::NotReflected { .. })
        ));
        assert_eq!(
            std::fs::read_to_string(&other).unwrap(),
            "[mcp_servers.other]\ncommand = \"x\"\n"
        );

        let done = dir.join("done.toml");
        std::fs::write(&done, ISSUE3061_REGISTERED).unwrap();
        apply_env_allowlist_at(WorkerAgent::Codex, &done, &w, false).unwrap();
        let first = std::fs::read_to_string(&done).unwrap();
        let past =
            std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
        std::fs::File::options()
            .write(true)
            .open(&done)
            .unwrap()
            .set_modified(past)
            .unwrap();
        apply_env_allowlist_at(WorkerAgent::Codex, &done, &w, false).unwrap();
        assert_eq!(std::fs::read_to_string(&done).unwrap(), first);
        assert_eq!(
            std::fs::metadata(&done).unwrap().modified().unwrap(),
            past,
            "揃っているのに置き換えた"
        );
        crate::config_io::agent_config_testing::assert_no_tmp(&dir);
    }

    /// 受け入れ条件 1（unix）: codex の `config.toml` の mode（0600）を変えない。書けない置き場では
    /// 理由（`ConfigWrite`）を返し、元の中身を 1 バイトも切り詰めない
    #[cfg(unix)]
    #[test]
    fn issue3061_codexのmodeを保ち書けない置き場では元の中身を残す() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tako_core::test_residue::ScratchDir::new("issue3061-codex-mode");
        let w = crate::config_io::AgentConfigWrite::default();
        let path = dir.join("config.toml");
        std::fs::write(&path, ISSUE3061_REGISTERED).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        apply_env_allowlist_at(WorkerAgent::Codex, &path, &w, false).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "0600 の config.toml が {mode:o} になった");

        // 置き場を読み取り専用にする（一時ファイルを作れない = 書き込みの途中の失敗）
        let locked = dir.join("locked");
        std::fs::create_dir(&locked).unwrap();
        let path = locked.join("config.toml");
        std::fs::write(&path, ISSUE3061_REGISTERED).unwrap();
        let _restore = crate::config_io::agent_config_testing::readonly_dir(&locked);
        if std::fs::File::create(locked.join("probe")).is_ok() {
            eprintln!("skip: 読み取り専用の置き場へ書けてしまう（root で走っている）");
            return;
        }
        let err = apply_env_allowlist_at(WorkerAgent::Codex, &path, &w, false).unwrap_err();
        assert_eq!(err.kind(), "config_write_failed", "{err:?}");
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            ISSUE3061_REGISTERED,
            "書けなかったのに元の中身が変わった"
        );
    }
}
