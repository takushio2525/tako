//! transcript — Claude Code の会話ログ（transcript JSONL）の読み取りと正規化
//!
//! `<claude config dir>/projects/<プロジェクトスラグ>/<session-id>.jsonl` を探し、
//! スマホリモート UI が描画しやすい正規化 JSON へ変換する（Issue #23）。
//! config ディレクトリはアカウント（`CLAUDE_CONFIG_DIR`）ごとに分かれるため、
//! 既定の `~/.claude` だけでなく登録済みアカウントの分も走査する（Issue #652）。
//!
//! 正規化の方針:
//! - `type: "user"` と `type: "assistant"` だけを拾う。
//!   tool_result だけの user 行・system / attachment / ai-title 等の補助行・
//!   サブエージェントの会話（isSidechain）はスキップする
//! - assistant の 1 応答は複数 JSONL 行に分かれる（thinking 行 / tool_use 行 /
//!   text 行）ため、同一 `requestId` の行を 1 エントリへ統合する
//! - thinking は折りたたみ表示用に `thinking` フィールドへ分離、ツール使用は
//!   `tools: [{name, summary}]` のサマリにする
//! - **user 行の中身は「本物の発話」と「システムが差し込んだ内容」に分類する**
//!   （Issue #715。[`classify_user_content`]）。claude は画像添付のメタテキスト・
//!   `<task-notification>` 等の XML を user 発話と同じ形で transcript に書くため、
//!   素通しするとチャット UI に生 XML が並ぶ

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

/// ツールサマリ・テキスト切り詰めの最大文字数
const SUMMARY_MAX_CHARS: usize = 120;

/// システム通知の要約に使う最大文字数（薄い 1 行に収まる範囲）
const NOTICE_SUMMARY_MAX_CHARS: usize = 100;

/// session_id の形式検証（UUID 想定: 英数とハイフンのみ）。
/// パストラバーサル防止のため、これ以外の文字を含む ID は拒否する
pub fn is_valid_session_id(session_id: &str) -> bool {
    !session_id.is_empty()
        && session_id.len() <= 64
        && session_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// transcript の所在（Issue #652）。どの claude config ディレクトリに属するかまで返す。
/// resume はその config ディレクトリで実行しないと会話を見つけられない
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscriptLocation {
    /// `<config dir>/projects/<プロジェクトスラグ>/<session-id>.jsonl`
    pub path: PathBuf,
    /// この transcript が属する claude config ディレクトリ
    pub config_dir: PathBuf,
    /// `config_dir` が claude の既定（`~/.claude`）か
    pub is_default: bool,
}

/// パス比較用の正規化（`a/./b` や末尾スラッシュの表記ゆれを吸収する。
/// 存在しないパスも比較できるよう canonicalize には頼らない）
fn normalize(path: &Path) -> PathBuf {
    path.components().collect()
}

fn push_dir(dirs: &mut Vec<PathBuf>, path: PathBuf) {
    let normalized = normalize(&path);
    if !dirs.contains(&normalized) {
        dirs.push(normalized);
    }
}

/// transcript を探す claude config ディレクトリの一覧（先頭が既定 `~/.claude`）。
///
/// claude は会話を `<config dir>/projects/` 配下へ保存するため、`CLAUDE_CONFIG_DIR` を
/// 使うアカウント（#504 / #512）の会話は既定ディレクトリには存在しない。既定だけを見ると
/// 別アカウントのペインは「会話が無い」と判定され resume されない（Issue #652 の根因）。
///
/// 走査順: 既定 → tako 自身のプロセス env の `CLAUDE_CONFIG_DIR`（アカウント env つきの
/// ペインから GUI を起動すると紛れ込む。#571）→ accounts.yaml の `config_dir`。
/// 同じ場所を指すものは重複排除する
pub fn claude_config_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(default) = crate::orchestrator::claude_default_config_dir() {
        push_dir(&mut dirs, default);
    }
    if let Some(env) = std::env::var_os(crate::orchestrator::CLAUDE_CONFIG_DIR_ENV) {
        let value = env.to_string_lossy().to_string();
        if !value.trim().is_empty() {
            push_dir(
                &mut dirs,
                PathBuf::from(crate::orchestrator::expand_tilde(&value)),
            );
        }
    }
    if let Ok(accounts) = crate::orchestrator::AccountsConfig::load() {
        for (_, resolved) in accounts.list_resolved() {
            let Ok(account) = resolved else { continue };
            let Some(path) = account.config_dir.path() else {
                continue; // inherit = 既定。先頭で走査済み
            };
            push_dir(&mut dirs, PathBuf::from(path));
        }
    }
    dirs
}

/// 与えられた config ディレクトリ群から transcript の所在を特定する（走査対象を
/// 引数で受け取る純粋版。テストから HOME を触らずに検証できる）
pub fn locate_transcript_in(
    dirs: &[PathBuf],
    default_dir: Option<&Path>,
    session_id: &str,
) -> Option<TranscriptLocation> {
    if !is_valid_session_id(session_id) {
        return None;
    }
    let default_dir = default_dir.map(normalize);
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir.join("projects")) else {
            continue;
        };
        for entry in entries.flatten() {
            let candidate = entry.path().join(format!("{session_id}.jsonl"));
            if candidate.is_file() {
                return Some(TranscriptLocation {
                    path: candidate,
                    is_default: default_dir.as_deref() == Some(dir.as_path()),
                    config_dir: dir.clone(),
                });
            }
        }
    }
    None
}

/// 全 config ディレクトリ（`claude_config_dirs`）から session_id の transcript を探す
pub fn locate_transcript(session_id: &str) -> Option<TranscriptLocation> {
    let default_dir = crate::orchestrator::claude_default_config_dir();
    locate_transcript_in(&claude_config_dirs(), default_dir.as_deref(), session_id)
}

/// session_id の transcript ファイルを探す（所在の config ディレクトリは問わない）
pub fn find_transcript(session_id: &str) -> Option<PathBuf> {
    locate_transcript(session_id).map(|l| l.path)
}

/// session_id の transcript を探す。`hint`（tako mod の報告の `CLAUDE_CONFIG_DIR`）があればその dir を
/// 先に見る（#1964 のフォールバック側 = #1883 の置き換え）。accounts.yaml に無い設定 dir の claude でも
/// GUI モードのチャットが会話を読める（mod の報告が会話 ID と設定 dir の両方を運ぶ = 走査も要らない）
pub fn find_transcript_hinted(session_id: &str, hint: Option<&Path>) -> Option<PathBuf> {
    if let Some(dir) = hint {
        if let Some(found) = locate_transcript_in(&[dir.to_path_buf()], None, session_id) {
            return Some(found.path);
        }
    }
    find_transcript(session_id)
}

/// resume 実行時にコマンドへ前置するシェル env プレフィクス（Issue #652）。
///
/// claude は `CLAUDE_CONFIG_DIR` で会話の保存先が変わるため、resume は**その会話が
/// 保存されている config ディレクトリ**で実行しないと
/// `No conversation found with session ID` で失敗する。tako 自身のプロセス env や
/// ログインシェルの rc / direnv が別の値を持っていても勝てるよう、
/// `export` / `unset` を明示する（#500 / #512 と同型）
pub fn resume_env_prefix_for(location: &TranscriptLocation) -> String {
    resume_env_prefix_for_in(location, crate::launch_cmd::launch_dialect())
}

/// 方言を明示して組み立てる（#867。macOS 上から PowerShell 側の出力を検証するため）
pub fn resume_env_prefix_for_in(
    location: &TranscriptLocation,
    dialect: crate::launch_cmd::ShellDialect,
) -> String {
    let key = crate::orchestrator::CLAUDE_CONFIG_DIR_ENV;
    if location.is_default {
        crate::launch_cmd::unset_prefix(dialect, key)
    } else {
        crate::launch_cmd::export_prefix(dialect, key, &location.config_dir.display().to_string())
    }
}

/// session_id の transcript を探し、resume に必要な env プレフィクスを返す。
/// 見つからない = その会話は resume できないので None
pub fn resume_env_prefix(session_id: &str) -> Option<String> {
    locate_transcript(session_id)
        .as_ref()
        .map(resume_env_prefix_for)
}

/// transcript の末尾 `tail` 件を正規化 JSON で返す。
/// 返り値: `{ "session_id": ..., "messages": [...] }`。
///
/// 断りの文は日本語のまま（daemon が PWA へ返す本文。#2365）。CLI / MCP（dispatch）は表示言語で返す
/// [`read_messages_typed`] を通る
pub fn read_messages(session_id: &str, tail: usize) -> Result<Value, String> {
    read_messages_typed(session_id, tail).map_err(crate::RemoteRefusal::into_ja)
}

/// [`read_messages`] の型の口（断りは [`crate::RemoteRefusal`]。表示言語で文にする）
pub fn read_messages_typed(session_id: &str, tail: usize) -> Result<Value, crate::RemoteRefusal> {
    use crate::RemoteRefusal;
    if !is_valid_session_id(session_id) {
        return Err(RemoteRefusal::SessionIdInvalid);
    }
    let path = find_transcript(session_id)
        .ok_or_else(|| RemoteRefusal::TranscriptNotFound(session_id.to_string()))?;
    // #3042: 末尾だけ読む 1 実装（応答は全行の読みとバイト一致。判断できなければ全行の読みへ落ちる）
    let messages = crate::transcript_tail::read_tail(&path, tail)
        .map_err(|e| RemoteRefusal::TranscriptOpen(e.to_string()))?;
    Ok(json!({
        "session_id": session_id,
        "messages": messages,
    }))
}

/// **所在が分かっている** transcript の末尾 `tail` 件を正規化して返す（#702）。
///
/// [`read_messages`] は毎回 config ディレクトリを走査して所在を探すが、GUI モードの
/// チャットビューは 2 秒ごとに同じファイルを見るので、解決済みのパスを使い回して
/// `read_dir` を省く（同時に「更新の有無」を mtime で判断する呼び出し側の前提とも合う）。
/// 読みは [`read_messages_typed`] と同じ末尾読みの 1 実装（#3042）
pub fn read_messages_at(path: &Path, tail: usize) -> Result<Vec<Value>, String> {
    crate::transcript_tail::read_tail(path, tail).map_err(|e| format!("transcript を開けない: {e}"))
}

// ─────────────── コンテキスト使用量（Issue #1021） ───────────────

/// 末尾から探すときに読むバイト数。assistant の usage 行は毎ターン出るので
/// 通常はこの窓に必ず入る（入らなければ全走査へ落ちる）
const USAGE_TAIL_BYTES: u64 = 1 << 20;

/// 最後の API 応答の入力トークン量（Issue #1021）。
///
/// `claude agents --json` が `contextPercentUsed` を返さなくなった（2.1.258 実測）ので、
/// ctx% は**上流と同じ式**で自分で出す。分子がこれ、分母が文脈窓
/// （[`tako_core::ctx_usage::used_percent`]）。
///
/// その応答より後に圧縮されていれば、分子は圧縮**前**の値なので `compacted` に印を付けて返す（#3168）
///
/// **ペインの内容も発話も返さない**（トークン数とモデル id だけ = 診断の絶対ルール）
pub fn last_context_usage(session_id: &str) -> Option<tako_core::ctx_usage::TranscriptCtx> {
    last_context_usage_at(&find_transcript(session_id)?)
}

/// [`last_context_usage`] のパス指定版（所在が既に分かっているとき）
pub fn last_context_usage_at(path: &Path) -> Option<tako_core::ctx_usage::TranscriptCtx> {
    // 末尾だけ読んで探す（transcript は数 MB になるので 2 秒 tick で全走査しない）
    if let Some(found) = scan_tail_for_usage(path) {
        return Some(found);
    }
    // 末尾の窓に usage 行が無い（巨大なツール出力が続いた等）ときだけ全走査へ落ちる。
    // 行の読みは 1 実装（UTF-8 でない行も打ち切らない = その後ろの usage 行も見る。#3050）
    let file = std::fs::File::open(path).ok()?;
    let mut last: Option<tako_core::ctx_usage::TranscriptCtx> = None;
    for line in crate::transcript_lines::lines(std::io::BufReader::new(file)) {
        if let Some(u) = usage_from_line(&line) {
            last = Some(u);
        } else if let Some(c) = compaction_from_line(&line) {
            last.get_or_insert_default().compacted = Some(c);
        }
    }
    last
}

/// ファイル末尾 [`USAGE_TAIL_BYTES`] を読み、**後ろから**最初に見つかった usage 行を返す。
/// そこまでに圧縮の行を通っていれば、最後の圧縮を添える（#3168）
fn scan_tail_for_usage(path: &Path) -> Option<tako_core::ctx_usage::TranscriptCtx> {
    use std::io::{Read, Seek, SeekFrom};

    let mut file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let start = len.saturating_sub(USAGE_TAIL_BYTES);
    file.seek(SeekFrom::Start(start)).ok()?;
    // UTF-8 境界の途中で切れても落ちないようバイトで読んで lossy 変換する
    let mut bytes = Vec::new();
    file.take(USAGE_TAIL_BYTES).read_to_end(&mut bytes).ok()?;
    let buf = String::from_utf8_lossy(&bytes);

    let mut lines: Vec<&str> = buf.lines().collect();
    // 途中から読んでいるので先頭行は不完全な可能性がある（先頭から読んだなら完全）
    if start > 0 && !lines.is_empty() {
        lines.remove(0);
    }
    let mut compacted = None;
    for line in lines.iter().rev() {
        if let Some(u) = usage_from_line(line) {
            return Some(tako_core::ctx_usage::TranscriptCtx { compacted, ..u });
        }
        compacted = compacted.or_else(|| compaction_from_line(line));
    }
    None
}

/// transcript の 1 行から assistant の usage を読む（該当しなければ `None`）
fn usage_from_line(line: &str) -> Option<tako_core::ctx_usage::TranscriptCtx> {
    // JSON パースの前に安い篩をかける（全走査でも 1 行ごとの serde を避ける）
    if !line.contains("\"usage\"") {
        return None;
    }
    let obj: Value = serde_json::from_str(line).ok()?;
    if obj["type"].as_str() != Some("assistant") {
        return None;
    }
    // サブエージェントの消費は本体の文脈使用率ではない
    if obj["isSidechain"].as_bool() == Some(true) {
        return None;
    }
    let usage = &obj["message"]["usage"];
    let field = |k: &str| usage[k].as_u64().unwrap_or(0);
    let total = field("input_tokens")
        + field("cache_creation_input_tokens")
        + field("cache_read_input_tokens");
    if total == 0 {
        return None;
    }
    Some(tako_core::ctx_usage::TranscriptCtx {
        total_input_tokens: total,
        model: obj["message"]["model"].as_str().map(str::to_string),
        compacted: None,
    })
}

/// transcript の 1 行が本体の圧縮の行なら、圧縮後のトークン数を読む（#3168。該当しなければ `None`）。
///
/// 数が読めない（欄が無い・正の整数でない・行が途中で切れている）ときも「圧縮された」ことは返す:
/// 読み飛ばすと、圧縮前の usage が今の値に見える
fn compaction_from_line(line: &str) -> Option<tako_core::ctx_usage::PostCompact> {
    // JSON パースの前に安い篩をかける。文字列の中に引用された圧縮の行は `\"` になるので当たらない
    if !line.contains("\"compact_boundary\"") {
        return None;
    }
    let Ok(obj) = serde_json::from_str::<Value>(line) else {
        // 途中で切れた行（claude が書いている途中・書きかけで落ちた）。`isSidechain` は `subtype` より前に並ぶ
        let (head, _) = line.rsplit_once("\"subtype\":\"compact_boundary\"")?;
        let (_, sidechain) = head.rsplit_once("\"isSidechain\":").unwrap_or_default();
        return (!sidechain.starts_with("true")).then(Default::default);
    };
    if obj["type"].as_str() != Some("system")
        || obj["subtype"].as_str() != Some("compact_boundary")
        // サブエージェントの圧縮は本体の文脈使用率を変えない
        || obj["isSidechain"].as_bool() == Some(true)
    {
        return None;
    }
    let tokens = obj["compactMetadata"]["postTokens"].as_u64();
    Some(tako_core::ctx_usage::PostCompact {
        tokens: tokens.filter(|t| *t > 0),
    })
}

// ─────────────── 実際に使われたモデル（Issue #1638） ───────────────

/// 最初の応答を探すときに先頭から読む上限。最初の assistant 行は依頼文の直後に来るので
/// 通常は数 KB で見つかる。画像つきの依頼文でも収まる大きさにして、それを超えたら諦める
/// （次の照会でまた探す = 書き足されるのを待つ）
const FIRST_MODEL_SCAN_BYTES: u64 = 8 << 20;

/// 会話の**最初の** assistant 行の `message.model`（API が返した実際のモデル。#1638）。
///
/// `--model` の宣言が無言で別のモデルへ解決されても、ここには解決後の名前が載る
/// （2026-09-23 の実測: 宣言 `claude-opus-5-5` の worker の transcript は全行 `claude-opus-5`）。
/// サブエージェント（isSidechain）・手元で作った応答（`<synthetic>`）は数えない。
/// まだ応答が無ければ `None`（呼び出し側は「未確定」として扱う）。
///
/// **モデル id だけを返す**（発話・ツールの中身は読み捨てる = 診断の絶対ルール）
pub fn first_assistant_model_at(path: &Path) -> Option<String> {
    use std::io::Read;
    let file = std::fs::File::open(path).ok()?;
    let reader = std::io::BufReader::new(file.take(FIRST_MODEL_SCAN_BYTES));
    // 行の読みは 1 実装（UTF-8 でない行も打ち切らない。#3050）
    crate::transcript_lines::lines(reader).find_map(|line| assistant_model_from_line(&line))
}

/// transcript の 1 行から本筋の assistant 行のモデルを読む（該当しなければ `None`）
fn assistant_model_from_line(line: &str) -> Option<String> {
    // JSON パースの前に安い篩をかける（依頼文・ツール結果の大きな行を解釈しない）
    if !line.contains("\"assistant\"") || !line.contains("\"model\"") {
        return None;
    }
    let obj: Value = serde_json::from_str(line).ok()?;
    if obj["type"].as_str() != Some("assistant") || obj["isSidechain"].as_bool() == Some(true) {
        return None;
    }
    obj["message"]["model"]
        .as_str()
        .filter(|m| tako_core::model_check::is_real_model(m))
        .map(str::to_string)
}

/// システム通知エントリ（`role: "system"`。#715）を落とした複製を返す。
///
/// リモート PWA のチャットは role が `user` 以外を全てエージェント発話として描くので、
/// 通知を渡すと「AI が言った」ように見える。PWA 側の描画には手を入れない方針
/// （#716 のスコープ外）なので、配る手前で落とす。生 XML が消える #715 の効果は
/// 正規化層の分類だけで得られており、通知の可視化は GUI モード側の役割
pub fn without_system_notices(mut value: Value) -> Value {
    if let Some(messages) = value["messages"].as_array_mut() {
        messages.retain(|m| m["role"] != "system");
    }
    value
}

/// 会話の最初のユーザー発話を返す（`max_chars` で切り詰め）。
/// セッションカタログ（Issue #112）の `show` 用。ファイルは先頭から
/// ストリーム読みして最初の該当行で打ち切るため、巨大 transcript でも軽い
pub fn first_user_text(session_id: &str, max_chars: usize) -> Option<String> {
    first_user_text_at(&find_transcript(session_id)?, max_chars)
}

/// [`first_user_text`] のパス指定版（所在が既に分かっているとき）。行の読みは 1 実装
/// （UTF-8 でない行も打ち切らない = その後ろの発話も見る。#3050）
pub fn first_user_text_at(path: &Path, max_chars: usize) -> Option<String> {
    let file = std::fs::File::open(path).ok()?;
    for line in crate::transcript_lines::lines(std::io::BufReader::new(file)) {
        let Ok(obj) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if obj["isSidechain"].as_bool() == Some(true) {
            continue;
        }
        if obj["type"].as_str() != Some("user") {
            continue;
        }
        // #715: 画像メタ・システム XML を会話の見出しにしない（分類は正規化と共通）
        let UserContent::Speech { text, .. } = classify_user_content(&obj["message"]["content"])
        else {
            continue;
        };
        let trimmed = text.trim();
        if trimmed.is_empty() {
            continue;
        }
        return Some(summary_line(trimmed, max_chars));
    }
    None
}

// ─────────────── user 行の内容分類（Issue #715） ───────────────

/// claude が user 行として書くが**会話ではない**内容を囲む XML タグ。
///
/// 実 transcript 3409 本の user 本文を全数走査して確定した一覧
/// （`<task-notification>` = Monitor 等の自動通知 2068 件、`<local-command-caveat>` =
/// スラッシュコマンドの前置定型文 84 件、`<local-command-*>` / `<bash-std*>` =
/// コマンドの実行結果、`<system-reminder>` = ツール結果に添えられる注意書き）
const SYSTEM_BLOCK_TAGS: &[&str] = &[
    "task-notification",
    "system-reminder",
    "local-command-caveat",
    "local-command-stdout",
    "local-command-stderr",
    "bash-stdout",
    "bash-stderr",
];

/// スラッシュコマンド実行時に前置される定型文（タグに包まれていない古い形式のため、
/// 本文一致でも落とす）
const LOCAL_COMMAND_CAVEAT_HEAD: &str =
    "Caveat: The messages below were generated by the user while running local commands.";

/// user 行の中身の分類結果（[`classify_user_content`]）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UserContent {
    /// 本物のユーザー発話。`images` は添付画像の枚数（本文が空でも枚数があれば表示する）
    Speech { text: String, images: usize },
    /// システムが差し込んだ通知。`summary` は**生 XML を含まない** 1 行の要約で、
    /// 必ず非空（伝える中身が無い通知は [`UserContent::Skip`] になる）。
    /// 「システム通知」等のラベルは表示側が i18n で付ける
    Notice { summary: String },
    /// 表示するものが無い（tool_result だけの行・空行）
    Skip,
}

/// user 行の `message.content` を分類する（Issue #715 の中核。純関数）。
///
/// content は claude の版によって**文字列と配列の両方**があり、配列には
/// `text` / `image` / `tool_result` ブロックが混ざる。旧実装は文字列だけを拾っていたため
/// ①配列形式の発話（画像を添えた質問など）が丸ごと消える ②文字列形式の
/// 画像メタ・システム XML が生のまま user 発話として表示される、の 2 つが同時に起きていた。
pub fn classify_user_content(content: &Value) -> UserContent {
    match content {
        Value::String(text) => classify_user_text(text, 0),
        Value::Array(blocks) => {
            // tool_result はツールの出力（会話ではない）。従来どおり行ごと落とす
            if blocks
                .iter()
                .any(|b| b["type"].as_str() == Some("tool_result"))
            {
                return UserContent::Skip;
            }
            let mut text = String::new();
            let mut images = 0usize;
            for block in blocks {
                match block["type"].as_str() {
                    Some("text") => {
                        if let Some(t) = block["text"].as_str() {
                            if !text.is_empty() {
                                text.push('\n');
                            }
                            text.push_str(t);
                        }
                    }
                    Some("image") => images += 1,
                    _ => {}
                }
            }
            classify_user_text(&text, images)
        }
        _ => UserContent::Skip,
    }
}

/// テキスト本文の分類。`block_images` は content 配列から数えた実画像ブロック数
fn classify_user_text(text: &str, block_images: usize) -> UserContent {
    // ① システム XML ブロックを**どこにあっても**取り除く。
    //    `<system-reminder>` は本物の発話の後ろに付くことがあるので、
    //    「先頭がタグなら通知」ではなく「取り除いた残りが空なら通知」で判定する
    let mut notices: Vec<(&str, String)> = Vec::new();
    let mut rest = text.to_string();
    for tag in SYSTEM_BLOCK_TAGS {
        rest = strip_tagged_blocks(&rest, tag, &mut notices);
    }
    // ② スラッシュコマンドの前置定型文
    let had_caveat = rest.contains(LOCAL_COMMAND_CAVEAT_HEAD);
    if had_caveat {
        rest = strip_caveat(&rest);
    }
    // ③ 画像添付のメタテキスト（`[Image: original WxH, ...]` / `[Image #1]`）
    let (rest, meta_images) = strip_image_markers(&rest);
    let images = block_images.max(meta_images);
    // ④ スラッシュコマンド / bash モードの行は「ユーザーが打ったコマンド」として見せる
    if let Some(command) = user_command_label(&rest) {
        return UserContent::Speech {
            text: command,
            images,
        };
    }
    let rest = rest.trim();
    if !rest.is_empty() {
        return UserContent::Speech {
            text: rest.to_string(),
            images,
        };
    }
    if images > 0 {
        // 画像だけの発話（貼り付けただけ）。プレースホルダを出すため Speech で返す
        return UserContent::Speech {
            text: String::new(),
            images,
        };
    }
    // 伝える中身のある通知だけを残す（定型文だけの行は薄い 1 行すら出さない）
    for (_, inner) in notices {
        let summary = notice_summary(&inner);
        if !summary.is_empty() {
            return UserContent::Notice { summary };
        }
    }
    UserContent::Skip
}

/// `<tag>…</tag>` を全て取り除き、中身を `found` へ push する。
///
/// 閉じタグが無い（切り詰められた行など）ときは**開きタグ以降を全部捨てる**。
/// 「残せるところまで残す」より、生 XML の断片を絶対に表示させないことを優先する
fn strip_tagged_blocks<'a>(text: &str, tag: &'a str, found: &mut Vec<(&'a str, String)>) -> String {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(&open) {
        out.push_str(&rest[..start]);
        let after_open = &rest[start + open.len()..];
        match after_open.find(&close) {
            Some(end) => {
                found.push((tag, after_open[..end].to_string()));
                rest = &after_open[end + close.len()..];
            }
            None => {
                found.push((tag, after_open.to_string()));
                return out;
            }
        }
    }
    out.push_str(rest);
    out
}

/// スラッシュコマンドの前置定型文（`Caveat: …`）をその段落ごと取り除く
fn strip_caveat(text: &str) -> String {
    text.lines()
        .filter(|line| !line.trim_start().starts_with("Caveat:"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// 画像添付のメタテキストを取り除き、(残り, 見つけた枚数) を返す。
///
/// claude は画像を貼ると `[Image: original 3024x1964, displayed at ...]` という
/// **座標変換の説明文**を user 発話として書く（実 transcript で 111 件観測）。
/// 本文中の参照 `[Image #1]` も表示上は不要なので落とす
fn strip_image_markers(text: &str) -> (String, usize) {
    let mut images = 0usize;
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        let mut remaining = line;
        let mut kept = String::new();
        // 1 行に複数のマーカーが並ぶことがある（`[Image #1] [Image #2] 比べて`）
        while let Some(start) = remaining.find("[Image") {
            let after = &remaining[start..];
            match after.find(']') {
                Some(end) => {
                    kept.push_str(&remaining[..start]);
                    images += 1;
                    remaining = &after[end + 1..];
                }
                // 閉じ括弧が無い = マーカーではない普通の本文
                None => break,
            }
        }
        kept.push_str(remaining);
        let trimmed = kept.trim();
        // マーカーだけの行は行ごと落とす（空行が残ると吹き出しが間延びする）
        if !trimmed.is_empty() {
            out.push(kept);
        }
    }
    (out.join("\n"), images)
}

/// ユーザーが打ったコマンドの行を 1 行の発話へ直す。該当しなければ None。
///
/// - `<command-name>/model</command-name>` + `<command-args>…</command-args>`
///   = スラッシュコマンド → `/model …`
/// - `<bash-input>cmd</bash-input>` = claude の bash モード（`!` 始まり）→ `! cmd`
///
/// どちらも**ユーザーの操作そのもの**なので、通知として隠すのではなく発話として見せる
fn user_command_label(text: &str) -> Option<String> {
    if let Some(name) = inner_text(text, "command-name") {
        let name = name.trim();
        if !name.is_empty() {
            let args = inner_text(text, "command-args")
                .map(|a| a.trim().to_string())
                .unwrap_or_default();
            return Some(if args.is_empty() {
                name.to_string()
            } else {
                format!("{name} {args}")
            });
        }
    }
    let bash = inner_text(text, "bash-input")?;
    let bash = bash.trim();
    (!bash.is_empty()).then(|| format!("! {bash}"))
}

/// `<tag>…</tag>` の中身（最初の 1 個。閉じタグが無ければ None）
fn inner_text(text: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = text.find(&open)? + open.len();
    let end = text[start..].find(&close)? + start;
    Some(text[start..end].to_string())
}

/// `<tag>` 以降の中身（閉じタグが無ければ末尾まで）。
/// 切り詰められた通知からも要約を拾うための緩い版。**要約用にだけ使う**
/// （スラッシュコマンド名のような「意味が変わる」抽出には使わない）
fn inner_text_lossy(text: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = text.find(&open)? + open.len();
    let end = text[start..]
        .find(&close)
        .map(|e| e + start)
        .unwrap_or(text.len());
    Some(text[start..end].to_string())
}

/// システム通知の 1 行要約。`<summary>` があればそれを使い、無ければ
/// 中身の最初の意味のある行を取る。**残った山括弧は落とす**（生 XML を出さない）
fn notice_summary(inner: &str) -> String {
    // 定型文（`Caveat: …`）は「中身」に数えない。これだけの通知は何も伝えないので
    // 呼び出し側で Skip になる
    let inner = strip_caveat(inner);
    let candidate = inner_text_lossy(&inner, "summary")
        .map(|s| strip_all_tags(&s).trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            strip_all_tags(&inner)
                .lines()
                .map(str::trim)
                .find(|line| !line.is_empty())
                .map(str::to_string)
        })
        .unwrap_or_default();
    summary_line(&candidate, NOTICE_SUMMARY_MAX_CHARS)
}

/// 残存する `<…>` を落とす（要約に生 XML を混ぜないための最後の関所）
fn strip_all_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut depth = 0usize;
    for c in text.chars() {
        match c {
            '<' => depth += 1,
            '>' => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out
}

/// JSONL の行イテレータを正規化メッセージ列（末尾 tail 件）へ変換する。
/// メモリは tail 件分のみ保持する（大きな transcript でも安全）。
///
/// 1 行ずつ [`line_event`] で「畳み込みの 1 手」へ直し、[`Fold`] へ積む。末尾だけを読む道
/// （[`crate::transcript_tail`]。#3042）も同じ 2 つを通るので、行の解釈と状態の変化はここにしか無い
pub fn normalize_lines(lines: impl Iterator<Item = String>, tail: usize) -> Vec<Value> {
    let mut fold = Fold::new(tail);
    for line in lines {
        fold.apply(line_event(&line));
    }
    fold.finish()
}

/// transcript の 1 行を、畳み込み（[`Fold`]）の 1 手へ直したもの（#3042）。
///
/// 行の解釈（JSON の解析・発話の分類・ツールの要約）はここまでで終わり、前の行の状態に依る判断
/// （同じ requestId の統合・通知の集約・送信待ちの印の突き合わせ）は [`Fold::apply`] だけが行う。
/// 末尾の窓の読み（[`crate::transcript_tail`]）は、この手の並びを見て「窓より前の状態が効かない切れ目」を探す
#[derive(Debug, Clone)]
pub(crate) enum LineEvent {
    /// 状態を変えない行（JSON でない・サイドチェーン・tool_result だけの user 行・system / summary 等の
    /// 補助行・中身の無い assistant 行・発話でないキューの印・知らない種類の queue-operation）
    Ignore,
    /// キューへ入った発話（`queue-operation` の enqueue。#737）。「送信待ち」の印を積む
    Enqueue {
        text: String,
        images: usize,
        timestamp: Option<String>,
    },
    /// キューから出た（dequeue / remove / popAll）。最も古い「送信待ち」の印を外す
    Dequeue,
    /// 本物の user 発話（#715 の分類で `Speech`）
    Speech {
        text: String,
        images: usize,
        timestamp: Option<String>,
    },
    /// システム通知（#715 の分類で `Notice`）
    Notice {
        summary: String,
        timestamp: Option<String>,
    },
    /// 中身のある assistant 行（同じ requestId の続きは直前のエントリへ統合する）
    Assistant {
        request_id: Option<String>,
        text: String,
        thinking: String,
        tools: Vec<Value>,
        timestamp: Option<String>,
    },
}

/// 1 行を畳み込みの 1 手へ直す（純関数。前の行の状態を見ない）
pub(crate) fn line_event(line: &str) -> LineEvent {
    let Ok(obj) = serde_json::from_str::<Value>(line) else {
        return LineEvent::Ignore;
    };
    // サブエージェント（サイドチェーン）の会話は本会話に混ぜない
    if obj["isSidechain"].as_bool() == Some(true) {
        return LineEvent::Ignore;
    }
    let timestamp = || obj["timestamp"].as_str().map(str::to_string);
    match obj["type"].as_str() {
        // #737: 生成中に打たれた指示は claude のキューへ入り、その時点で
        // `queue-operation` 行として記録される。**本物の user 行になるのは
        // 配送された後**（長いターンでは数分後）で、ターン内へ差し込まれた場合は
        // 一生 user 行にならない。ここを読まないと「busy 中に送った発話が
        // 吹き出しとして出ない」（実測で確定した #737 追加要件 5 の根因）
        Some("queue-operation") => match obj["operation"].as_str() {
            // content を持つのは enqueue だけ（実 transcript 3416 本で
            // enqueue 6555 件が全件 content つき）
            Some("enqueue") => {
                // 中身は user 行と同じ分類にかける。`<task-notification>` 等の
                // システム注入がキューに入ることもあるため（実測 1760 件）、
                // 通し方を user 行と揃えないと生 XML が吹き出しになる。
                // 通知は本物の user 行として後から必ず来るのでここでは出さない
                match classify_user_content(&obj["content"]) {
                    UserContent::Speech { text, images } => LineEvent::Enqueue {
                        text,
                        images,
                        timestamp: timestamp(),
                    },
                    _ => LineEvent::Ignore,
                }
            }
            Some("dequeue") | Some("remove") | Some("popAll") => LineEvent::Dequeue,
            _ => LineEvent::Ignore,
        },
        // #715: 本物の発話 / システム注入 / 表示なし を分類する
        Some("user") => match classify_user_content(&obj["message"]["content"]) {
            UserContent::Skip => LineEvent::Ignore,
            UserContent::Speech { text, images } => LineEvent::Speech {
                text,
                images,
                timestamp: timestamp(),
            },
            UserContent::Notice { summary } => LineEvent::Notice {
                summary,
                timestamp: timestamp(),
            },
        },
        Some("assistant") => {
            let request_id = obj["requestId"].as_str().map(|s| s.to_string());
            let Some(blocks) = obj["message"]["content"].as_array() else {
                return LineEvent::Ignore;
            };
            let mut text = String::new();
            let mut thinking = String::new();
            let mut tools: Vec<Value> = Vec::new();
            for block in blocks {
                match block["type"].as_str() {
                    Some("text") => {
                        if let Some(t) = block["text"].as_str() {
                            if !text.is_empty() {
                                text.push('\n');
                            }
                            text.push_str(t);
                        }
                    }
                    Some("thinking") => {
                        if let Some(t) = block["thinking"].as_str() {
                            if !thinking.is_empty() {
                                thinking.push('\n');
                            }
                            thinking.push_str(t);
                        }
                    }
                    Some("tool_use") => {
                        let name = block["name"].as_str().unwrap_or("unknown");
                        tools.push(json!({
                            "name": name,
                            "summary": tool_summary(&block["input"]),
                        }));
                    }
                    _ => {}
                }
            }
            if text.is_empty() && thinking.is_empty() && tools.is_empty() {
                return LineEvent::Ignore;
            }
            LineEvent::Assistant {
                request_id,
                text,
                thinking,
                tools,
                timestamp: timestamp(),
            }
        }
        _ => LineEvent::Ignore,
    }
}

/// 正規化の畳み込みの状態（末尾 `tail` 件と、直前の assistant エントリの requestId）。
///
/// 前の行の状態を持ち越すのは 4 つだけ: ①同じ requestId の連続 assistant 行の統合（`last_request_id` と
/// 末尾のエントリ）②連続する通知の集約（末尾のエントリ）③送信待ちの印の FIFO（`out` の `queued`）
/// ④キューの発話と本物の user 行の突き合わせ（`out` の `from_queue`）。末尾の窓の読み（#3042）は
/// この 4 つが窓の境界をまたがないことを確かめてから窓の結果を使う
pub(crate) struct Fold {
    tail: usize,
    out: VecDeque<Value>,
    // 直前の assistant エントリの requestId（複数行にまたがる応答の統合用）
    last_request_id: Option<String>,
    /// 新しいエントリを積んだ回数（押し出した分も数える。#3042 の窓の判定が使う）
    pushes: usize,
}

impl Fold {
    pub(crate) fn new(tail: usize) -> Self {
        let tail = tail.max(1);
        Self {
            tail,
            out: VecDeque::with_capacity(tail + 1),
            last_request_id: None,
            pushes: 0,
        }
    }

    /// 新しいエントリを積んだ回数
    pub(crate) fn pushes(&self) -> usize {
        self.pushes
    }

    /// 末尾へ積み、`tail` 件を超えた分を先頭から押し出す
    fn push(&mut self, entry: Value) {
        self.out.push_back(entry);
        self.pushes += 1;
        if self.out.len() > self.tail {
            self.out.pop_front();
        }
    }

    /// 1 手ぶん進める
    pub(crate) fn apply(&mut self, event: LineEvent) {
        match event {
            LineEvent::Ignore => {}
            LineEvent::Enqueue {
                text,
                images,
                timestamp,
            } => {
                // `queued` = 表示用の「送信待ち」印（キューから出たら消える）。
                // `from_queue` = 本物の user 行と突き合わせるための印
                // （配送のされ方が 2 通りあるので、表示状態とは別に持つ）
                let mut entry = json!({
                    "role": "user", "text": text,
                    "queued": true, "from_queue": true,
                });
                if images > 0 {
                    entry["attachments"] = json!(vec![json!({ "kind": "image" }); images]);
                }
                if let Some(ts) = timestamp {
                    entry["timestamp"] = json!(ts);
                }
                self.last_request_id = None;
                self.push(entry);
            }
            // キューから出た = 送信された。どのメッセージかは content が
            // 無い（dequeue）ので特定できないため、FIFO で最も古い
            // 「送信待ち」の印を落とす
            LineEvent::Dequeue => {
                if let Some(entry) = self.out.iter_mut().find(|e| e["queued"] == json!(true)) {
                    entry["queued"] = json!(false);
                }
            }
            LineEvent::Speech {
                text,
                images,
                timestamp,
            } => {
                // #737: キュー経由で既に出してある発話が配送されてきた。
                // 同じ本文を 2 回並べない（1 対 1 で消費するので、同じ文面を
                // 2 回送った場合はきちんと 2 個出る）。**まだ手元に残っている
                // ものだけ**を対象にするので、tail から押し出された後に
                // 本物が来ても取り違えて消すことはない
                if let Some(queued) = self
                    .out
                    .iter_mut()
                    .find(|e| e["from_queue"] == json!(true) && e["text"] == json!(&text))
                {
                    queued["from_queue"] = json!(false);
                    queued["queued"] = json!(false);
                    if let Some(ts) = timestamp {
                        queued["timestamp"] = json!(ts);
                    }
                    self.last_request_id = None;
                    return;
                }
                let mut entry = json!({ "role": "user", "text": text });
                if images > 0 {
                    entry["attachments"] = json!(vec![json!({ "kind": "image" }); images]);
                }
                if let Some(ts) = timestamp {
                    entry["timestamp"] = json!(ts);
                }
                self.last_request_id = None;
                self.push(entry);
            }
            LineEvent::Notice { summary, timestamp } => {
                // 連続するシステム通知は 1 エントリへまとめる（Monitor の通知が
                // 何十件も続くと、tail の枠を食い潰して会話が見えなくなる）
                if let Some(prev) = self.out.back_mut() {
                    if prev["kind"] == "notice" {
                        let count = prev["count"].as_u64().unwrap_or(1) + 1;
                        prev["count"] = json!(count);
                        if !summary.is_empty() {
                            prev["text"] = json!(summary);
                        }
                        self.last_request_id = None;
                        return;
                    }
                }
                let mut entry =
                    json!({ "role": "system", "kind": "notice", "text": summary, "count": 1 });
                if let Some(ts) = timestamp {
                    entry["timestamp"] = json!(ts);
                }
                self.last_request_id = None;
                self.push(entry);
            }
            LineEvent::Assistant {
                request_id,
                text,
                thinking,
                tools,
                timestamp,
            } => {
                // 同一 requestId の連続 assistant 行は 1 エントリへ統合
                let merged = request_id.is_some()
                    && request_id == self.last_request_id
                    && matches!(self.out.back(), Some(prev) if prev["role"] == "assistant");
                if merged {
                    let prev = self.out.back_mut().expect("直前エントリの存在は検査済み");
                    merge_assistant(prev, &text, &thinking, tools);
                    return;
                }
                let mut entry = json!({ "role": "assistant" });
                if !text.is_empty() {
                    entry["text"] = json!(text);
                }
                if !thinking.is_empty() {
                    entry["thinking"] = json!(thinking);
                }
                if !tools.is_empty() {
                    entry["tools"] = json!(tools);
                }
                if let Some(ts) = timestamp {
                    entry["timestamp"] = json!(ts);
                }
                self.last_request_id = request_id;
                self.push(entry);
            }
        }
    }

    /// 畳み終えた末尾 `tail` 件（最後の assistant の選択肢を足す）
    pub(crate) fn finish(mut self) -> Vec<Value> {
        // 承認待ち（approval）は transcript からは判定しない（#425 再設計）。
        // transcript は「ツール実行中（auto mode で承認不要）」と「承認待ちで停止」を
        // 区別できない — どちらも「末尾 tool_use + tool_result 未着」で同一に見えるため、
        // 実行に時間がかかるツールの間じゅう誤った承認カードが出ていた。
        // 承認待ちの正は画面の permission ダイアログ実在（remote::attach_permission_dialogs）

        // テキスト内の選択肢パターンを検出（「1. xxx 2. yyy」形式）
        if let Some(last) = self.out.back_mut() {
            if last["role"] == "assistant" {
                if let Some(text) = last["text"].as_str() {
                    let choices = extract_choices(text);
                    if !choices.is_empty() {
                        last["choices"] = json!(choices);
                    }
                }
            }
        }
        self.out.into_iter().collect()
    }
}

/// テキストから選択肢パターンを抽出する。
/// 「1. xxx\n2. yyy」形式を検出する（番号が 1 始まりで連続すること）
fn extract_choices(text: &str) -> Vec<String> {
    let mut choices = Vec::new();
    let mut expected = 1u32;
    for line in text.lines() {
        let trimmed = line.trim();
        // "N. text" または "N) text" を試す
        let rest = try_parse_numbered_line(trimmed, expected);
        if let Some(label) = rest {
            choices.push(label.to_string());
            expected += 1;
        }
    }
    if choices.len() < 2 {
        return Vec::new();
    }
    choices
}

fn try_parse_numbered_line(line: &str, expected: u32) -> Option<&str> {
    let prefix = expected.to_string();
    let rest = line.strip_prefix(&prefix)?;
    let rest = rest
        .strip_prefix(". ")
        .or_else(|| rest.strip_prefix(") "))?;
    let trimmed = rest.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(trimmed)
}

/// 既存 assistant エントリへ後続行の内容を統合する
fn merge_assistant(prev: &mut Value, text: &str, thinking: &str, tools: Vec<Value>) {
    if !text.is_empty() {
        let joined = match prev["text"].as_str() {
            Some(t) if !t.is_empty() => format!("{t}\n{text}"),
            _ => text.to_string(),
        };
        prev["text"] = json!(joined);
    }
    if !thinking.is_empty() {
        let joined = match prev["thinking"].as_str() {
            Some(t) if !t.is_empty() => format!("{t}\n{thinking}"),
            _ => thinking.to_string(),
        };
        prev["thinking"] = json!(joined);
    }
    if !tools.is_empty() {
        let mut merged = prev["tools"].as_array().cloned().unwrap_or_default();
        merged.extend(tools);
        prev["tools"] = json!(merged);
    }
}

/// tool_use の input から 1 行サマリを作る。
/// 代表的なフィールド（command / file_path / description / prompt）を優先し、
/// 無ければ input 全体の JSON を切り詰める
fn tool_summary(input: &Value) -> String {
    for key in ["command", "file_path", "description", "prompt"] {
        if let Some(v) = input[key].as_str() {
            return summary_line(v, SUMMARY_MAX_CHARS);
        }
    }
    summary_line(&input.to_string(), SUMMARY_MAX_CHARS)
}

/// transcript から直近 `count` 件の assistant テキスト（text ブロックのみ）を抽出する。
/// tool_use / thinking は含めない。report コマンド用の軽量版
pub fn last_assistant_texts(session_id: &str, count: usize) -> Result<Vec<String>, String> {
    if !is_valid_session_id(session_id) {
        return Err("session_id の形式が不正（英数とハイフンのみ）".into());
    }
    let path = find_transcript(session_id)
        .ok_or_else(|| format!("session {session_id} の transcript が見つからない"))?;
    last_assistant_texts_at(&path, count)
}

/// [`last_assistant_texts`] のパス指定版。行の読みは 1 実装（UTF-8 でない行も打ち切らない。#3050）
pub fn last_assistant_texts_at(path: &Path, count: usize) -> Result<Vec<String>, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("transcript を開けない: {e}"))?;
    Ok(extract_assistant_texts(
        crate::transcript_lines::lines(std::io::BufReader::new(file)),
        count.max(1),
    ))
}

/// JSONL 行ストリームから assistant の text ブロックだけ抽出し、末尾 count 件を返す
fn extract_assistant_texts(lines: impl Iterator<Item = String>, count: usize) -> Vec<String> {
    let mut out: VecDeque<String> = VecDeque::with_capacity(count + 1);
    let mut last_request_id: Option<String> = None;

    for line in lines {
        let Ok(obj) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if obj["isSidechain"].as_bool() == Some(true) {
            continue;
        }
        match obj["type"].as_str() {
            Some("user") => {
                last_request_id = None;
            }
            Some("assistant") => {
                let request_id = obj["requestId"].as_str().map(|s| s.to_string());
                let Some(blocks) = obj["message"]["content"].as_array() else {
                    continue;
                };
                let mut text = String::new();
                for block in blocks {
                    if block["type"].as_str() == Some("text") {
                        if let Some(t) = block["text"].as_str() {
                            if !text.is_empty() {
                                text.push('\n');
                            }
                            text.push_str(t);
                        }
                    }
                }
                if text.is_empty() {
                    continue;
                }
                let merged =
                    request_id.is_some() && request_id == last_request_id && !out.is_empty();
                if merged {
                    let prev = out.back_mut().unwrap();
                    prev.push('\n');
                    prev.push_str(&text);
                } else {
                    out.push_back(text);
                    last_request_id = request_id;
                    if out.len() > count {
                        out.pop_front();
                    }
                }
            }
            _ => {}
        }
    }
    out.into_iter().collect()
}

/// 1 行の要約（前後の空白を落とし、改行を空白へ畳んで、内容を最大 `max` 文字 + `…`）。
///
/// 数えるのは `tako_core::text::truncate_chars` の 1 実装（#1757）。`…` を上限の外に
/// 付ける契約なので上限を `max + 1` で渡す = 出力は `…` 込みで最大 `max + 1` 文字
fn summary_line(s: &str, max: usize) -> String {
    let s = s.trim().replace('\n', " ");
    tako_core::text::truncate_chars(&s, max.saturating_add(1))
}

#[cfg(test)]
mod tests {
    /// POSIX 形式を固定するスナップショット群なので構文を明示する（#867。
    /// 既定版は動いているシェルを見るので、Windows では PowerShell を返す）
    #[allow(dead_code)]
    const POSIX: crate::launch_cmd::ShellDialect = crate::launch_cmd::ShellDialect::Posix;

    use super::*;

    fn lines(raw: &[&str]) -> std::vec::IntoIter<String> {
        raw.iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>()
            .into_iter()
    }

    /// `<config dir>/projects/<スラグ>/<id>.jsonl` を作る（Issue #652 のテスト用）
    fn seed_transcript(config_dir: &Path, slug: &str, session_id: &str) -> PathBuf {
        let dir = config_dir.join("projects").join(slug);
        std::fs::create_dir_all(&dir).expect("create_dir_all");
        let path = dir.join(format!("{session_id}.jsonl"));
        std::fs::write(&path, "{}\n").expect("write");
        path
    }

    /// テスト用一時ディレクトリの後始末。**一時ディレクトリ配下であることを検証してから**
    /// 消す（変数名の取り違えで実アカウントの config dir を消す事故を構造的に防ぐ）
    fn remove_temp_dir(dir: &Path) {
        assert!(
            dir.starts_with(std::env::temp_dir()),
            "一時ディレクトリ以外を削除しようとしている: {}",
            dir.display()
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Issue #652: アカウント（`CLAUDE_CONFIG_DIR`）の会話は既定 `~/.claude` に無い。
    /// 走査は全 config ディレクトリを見て、所在（既定か否か）まで返す
    #[test]
    fn transcriptを全configディレクトリから探し所在を返す() {
        let root = std::env::temp_dir().join(format!("tako-652-locate-{}", std::process::id()));
        remove_temp_dir(&root);
        let default_dir = root.join(".claude");
        let univ_dir = root.join(".claude-univ");
        let default_id = "11111111-2222-3333-4444-555555555555";
        let univ_id = "e16cde37-c0e0-4126-9ef4-9c6b0bfeccc4";
        let default_path = seed_transcript(&default_dir, "-tmp-proj", default_id);
        let univ_path = seed_transcript(&univ_dir, "-tmp-proj", univ_id);
        let dirs = vec![default_dir.clone(), univ_dir.clone()];

        let found = locate_transcript_in(&dirs, Some(&default_dir), default_id).expect("既定側");
        assert_eq!(found.path, default_path);
        assert_eq!(found.config_dir, default_dir);
        assert!(found.is_default);

        // 既定だけを見ていた旧実装が resume を諦めていたケース
        let found = locate_transcript_in(&dirs, Some(&default_dir), univ_id).expect("univ 側");
        assert_eq!(found.path, univ_path);
        assert_eq!(found.config_dir, univ_dir);
        assert!(!found.is_default);
        // 既定だけを走査対象にすると見つからない（= 修正前の挙動）
        assert!(locate_transcript_in(
            std::slice::from_ref(&default_dir),
            Some(&default_dir),
            univ_id
        )
        .is_none());

        // 実在しない ID / 不正な ID は None（パストラバーサル防止）
        assert!(locate_transcript_in(
            &dirs,
            Some(&default_dir),
            "99999999-0000-0000-0000-000000000000"
        )
        .is_none());
        assert!(locate_transcript_in(&dirs, Some(&default_dir), "../../etc/passwd").is_none());

        remove_temp_dir(&root);
    }

    /// resume 時の env プレフィクス。既定は明示 unset（tako 側 env / direnv の
    /// 漏れに勝つ）、アカウントは export（#500 / #512 と同型）
    #[test]
    fn resume_env_prefixは所在に応じてexportとunsetを出し分ける() {
        let default_loc = TranscriptLocation {
            path: PathBuf::from("/home/me/.claude/projects/p/a.jsonl"),
            config_dir: PathBuf::from("/home/me/.claude"),
            is_default: true,
        };
        assert_eq!(
            resume_env_prefix_for_in(&default_loc, POSIX),
            "unset CLAUDE_CONFIG_DIR; "
        );

        let univ_loc = TranscriptLocation {
            path: PathBuf::from("/home/me/.claude-univ/projects/p/a.jsonl"),
            config_dir: PathBuf::from("/home/me/.claude-univ"),
            is_default: false,
        };
        assert_eq!(
            resume_env_prefix_for_in(&univ_loc, POSIX),
            "export CLAUDE_CONFIG_DIR=/home/me/.claude-univ; "
        );

        // 空白入りパスはクォートされる（シェルへ渡すため）
        let spaced = TranscriptLocation {
            path: PathBuf::from("/home/me/My Configs/.claude/projects/p/a.jsonl"),
            config_dir: PathBuf::from("/home/me/My Configs/.claude"),
            is_default: false,
        };
        assert_eq!(
            resume_env_prefix_for_in(&spaced, POSIX),
            "export CLAUDE_CONFIG_DIR='/home/me/My Configs/.claude'; "
        );
    }

    #[test]
    fn session_idの形式検証() {
        assert!(is_valid_session_id("a45899a8-96a6-4fa6-9bf6-71df53307878"));
        assert!(is_valid_session_id("abc123"));
        assert!(!is_valid_session_id(""));
        assert!(!is_valid_session_id("../../etc/passwd"));
        assert!(!is_valid_session_id("id/with/slash"));
        assert!(!is_valid_session_id(&"x".repeat(65)));
    }

    #[test]
    fn userとassistantを正規化する() {
        let raw = [
            r#"{"type":"user","message":{"content":"こんにちは"},"timestamp":"2026-01-01T00:00:00Z"}"#,
            r#"{"type":"assistant","requestId":"r1","message":{"content":[{"type":"text","text":"やあ"}]},"timestamp":"2026-01-01T00:00:01Z"}"#,
        ];
        let msgs = normalize_lines(lines(&raw), 10);
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0]["role"], "user");
        assert_eq!(msgs[0]["text"], "こんにちは");
        assert_eq!(msgs[0]["timestamp"], "2026-01-01T00:00:00Z");
        assert_eq!(msgs[1]["role"], "assistant");
        assert_eq!(msgs[1]["text"], "やあ");
    }

    // --- #715: user 行の内容分類（実 master セッションから採取したパターン） ---

    /// 画像添付のメタテキストは発話ではない（実測 111 件）。
    /// 「画像」プレースホルダの材料（枚数）だけ残し、座標変換の説明文は捨てる
    #[test]
    fn 画像メタテキストは発話にせず枚数だけ残す() {
        let meta = json!(
            "[Image: original 3024x1964, displayed at 2000x1299. Multiply coordinates by 1.51 to map to original image.]"
        );
        assert_eq!(
            classify_user_content(&meta),
            UserContent::Speech {
                text: String::new(),
                images: 1
            }
        );
        // 本文つき（`[Image #1] この子はなに？`）はマーカーだけ落として本文を残す
        let with_text = json!([
            { "type": "text", "text": "[Image #1] この子はなに？" },
            { "type": "image", "source": { "type": "base64", "data": "iVBO" } },
        ]);
        assert_eq!(
            classify_user_content(&with_text),
            UserContent::Speech {
                text: "この子はなに？".into(),
                images: 1
            }
        );
        // 画像だけ貼った発話（text ブロックなし）は枚数を数える
        let only_images = json!([
            { "type": "image", "source": {} },
            { "type": "image", "source": {} },
        ]);
        assert_eq!(
            classify_user_content(&only_images),
            UserContent::Speech {
                text: String::new(),
                images: 2
            }
        );
    }

    /// `<task-notification>` は生 XML を一切出さず、`<summary>` を 1 行要約にする
    #[test]
    fn task_notificationはシステム通知へ分類する() {
        let raw = json!(concat!(
            "<task-notification>\n<task-id>btexwkxuv</task-id>\n",
            "<summary>Monitor event: \"worker の完了監視\"</summary>\n",
            "<event>[Monitor timed out — re-arm if needed.]</event>\n</task-notification>"
        ));
        let UserContent::Notice { summary } = classify_user_content(&raw) else {
            panic!(
                "システム通知として分類されるべき: {:?}",
                classify_user_content(&raw)
            );
        };
        assert_eq!(summary, "Monitor event: \"worker の完了監視\"");
        assert!(!summary.contains('<'), "生 XML を要約に混ぜない: {summary}");
    }

    /// `<system-reminder>` は**本物の発話の後ろに付く**ことがある。
    /// そのときは通知にせず、注意書きだけ削って発話を残す
    #[test]
    fn system_reminderは削って発話を残す() {
        let raw = json!("これを直して\n<system-reminder>Prefer batch tools.</system-reminder>");
        assert_eq!(
            classify_user_content(&raw),
            UserContent::Speech {
                text: "これを直して".into(),
                images: 0
            }
        );
        // 単独で来たら通知
        let alone = json!("<system-reminder>Prefer batch tools.</system-reminder>");
        assert_eq!(
            classify_user_content(&alone),
            UserContent::Notice {
                summary: "Prefer batch tools.".into()
            }
        );
    }

    /// 閉じタグが無い（切り詰め等）ときも生 XML の断片を漏らさない
    #[test]
    fn 閉じタグが無いシステムブロックも漏らさない() {
        let raw = json!("<task-notification>\n<task-id>abc</task-id>\n<summary>途中で切れた");
        let result = classify_user_content(&raw);
        let UserContent::Notice { summary } = &result else {
            panic!("通知として分類されるべき: {result:?}");
        };
        assert!(!summary.contains('<'), "断片が残っている: {summary}");
        assert_eq!(summary, "途中で切れた");
    }

    /// スラッシュコマンド実行行は「ユーザーが打ったコマンド」として見せる
    #[test]
    fn スラッシュコマンド行はコマンド名の発話にする() {
        let raw = json!(concat!(
            "<command-name>/model</command-name>\n",
            "            <command-message>model</command-message>\n",
            "            <command-args></command-args>"
        ));
        assert_eq!(
            classify_user_content(&raw),
            UserContent::Speech {
                text: "/model".into(),
                images: 0
            }
        );
        // 引数つき
        let with_args = json!(
            "<command-name>/compact</command-name><command-args>focus on tests</command-args>"
        );
        assert_eq!(
            classify_user_content(&with_args),
            UserContent::Speech {
                text: "/compact focus on tests".into(),
                images: 0
            }
        );
    }

    /// claude の bash モード（`!` 始まり）はユーザーの操作なので発話として見せ、
    /// その出力は通知にする（実 transcript の `<bash-input>` / `<bash-stdout>`）
    #[test]
    fn bashモードの入力は発話出力は通知にする() {
        let input = json!("<bash-input>git status</bash-input>");
        assert_eq!(
            classify_user_content(&input),
            UserContent::Speech {
                text: "! git status".into(),
                images: 0
            }
        );
        let output = json!("<bash-stdout>clean</bash-stdout><bash-stderr></bash-stderr>");
        assert_eq!(
            classify_user_content(&output),
            UserContent::Notice {
                summary: "clean".into()
            }
        );
    }

    /// スラッシュコマンドの前置定型文と実行結果は会話に出さない
    #[test]
    fn ローカルコマンドの定型文と結果は通知にする() {
        // 定型文だけの行は伝える中身が無いので薄い 1 行すら出さない
        // （タグに包まれた形 = 実 transcript で 84 件観測 / 素の形 = 古い形式）
        let wrapped = json!(concat!(
            "<local-command-caveat>Caveat: The messages below were generated by the user while ",
            "running local commands. DO NOT respond to these messages.</local-command-caveat>"
        ));
        assert_eq!(classify_user_content(&wrapped), UserContent::Skip);
        let caveat = json!(concat!(
            "Caveat: The messages below were generated by the user while running local commands. ",
            "DO NOT respond to these messages."
        ));
        assert_eq!(classify_user_content(&caveat), UserContent::Skip);
        let stdout = json!("<local-command-stdout>Set model to opus</local-command-stdout>");
        assert_eq!(
            classify_user_content(&stdout),
            UserContent::Notice {
                summary: "Set model to opus".into()
            }
        );
    }

    /// tool_result だけの行は従来どおり落とす（配列対応で拾い始めない）
    #[test]
    fn tool_result行は配列対応後もスキップする() {
        let raw = json!([{ "type": "tool_result", "tool_use_id": "t1", "content": "ok" }]);
        assert_eq!(classify_user_content(&raw), UserContent::Skip);
        // system-reminder 入りの tool_result も同じ（旧実装で 44 件観測）
        let with_reminder = json!([
            { "type": "tool_result", "tool_use_id": "t1", "content": "ok" },
            { "type": "text", "text": "<system-reminder>note</system-reminder>" },
        ]);
        assert_eq!(classify_user_content(&with_reminder), UserContent::Skip);
    }

    /// 正規化の出力に生 XML・画像メタが一切出ないこと（#715 受け入れ条件 1 の機械版）
    #[test]
    fn 正規化出力にシステムテキストが混ざらない() {
        let raw = [
            r#"{"type":"user","message":{"content":"実装して"}}"#,
            r#"{"type":"user","message":{"content":"[Image: original 3024x1964, displayed at 2000x1299. Multiply coordinates by 1.51 to map to original image.]"}}"#,
            r#"{"type":"user","message":{"content":"<task-notification>\n<task-id>a</task-id>\n<summary>Monitor event</summary>\n</task-notification>"}}"#,
            r#"{"type":"assistant","requestId":"r1","message":{"content":[{"type":"text","text":"やります"}]}}"#,
        ];
        let msgs = normalize_lines(lines(&raw), 10);
        let dump = serde_json::to_string(&msgs).expect("シリアライズ");
        assert!(
            !dump.contains("task-notification"),
            "生 XML が残っている: {dump}"
        );
        assert!(
            !dump.contains("Multiply coordinates"),
            "画像メタが残っている: {dump}"
        );
        assert_eq!(msgs.len(), 4);
        assert_eq!(msgs[0]["text"], "実装して");
        // 画像だけの発話は本文が空 + attachments で表現する
        assert_eq!(msgs[1]["text"], "");
        assert_eq!(msgs[1]["attachments"][0]["kind"], "image");
        assert_eq!(msgs[2]["role"], "system");
        assert_eq!(msgs[2]["kind"], "notice");
        assert_eq!(msgs[2]["text"], "Monitor event");
        assert_eq!(msgs[3]["text"], "やります");
    }

    /// 連続するシステム通知は 1 エントリへまとめる（tail を食い潰さない）
    #[test]
    fn 連続するシステム通知をまとめる() {
        let notice = |n: u32| {
            format!(
                r#"{{"type":"user","message":{{"content":"<task-notification><summary>通知{n}</summary></task-notification>"}}}}"#
            )
        };
        let raw: Vec<String> = vec![
            r#"{"type":"user","message":{"content":"やって"}}"#.to_string(),
            notice(1),
            notice(2),
            notice(3),
            r#"{"type":"assistant","requestId":"r1","message":{"content":[{"type":"text","text":"了解"}]}}"#.to_string(),
        ];
        let msgs = normalize_lines(raw.into_iter(), 10);
        assert_eq!(msgs.len(), 3, "通知 3 件が 1 エントリへ: {msgs:?}");
        assert_eq!(msgs[1]["count"], 3);
        // まとめても最新の要約を出す
        assert_eq!(msgs[1]["text"], "通知3");
    }

    // ─────────── #737: busy 中に打たれた指示（queue-operation） ───────────

    /// 実 transcript の形（実測 3416 本より）で 1 行を組む
    fn queue_line(operation: &str, content: Option<&str>) -> String {
        let mut v = json!({
            "type": "queue-operation",
            "operation": operation,
            "timestamp": "2026-08-02T10:40:21.015Z",
            "sessionId": "s",
        });
        if let Some(c) = content {
            v["content"] = json!(c);
        }
        v.to_string()
    }

    fn user_line(text: &str) -> String {
        json!({
            "type": "user",
            "timestamp": "2026-08-02T10:45:00.000Z",
            "message": { "role": "user", "content": text },
        })
        .to_string()
    }

    /// busy 中に打たれた指示は enqueue の時点で吹き出しになる（配送を待たない）。
    /// これが無いと長いターンの最中は自分の発話がどこにも出ない（#737 追加要件 5）
    #[test]
    fn キューに入った指示はその時点で発話として出る() {
        let msgs = normalize_lines(
            vec![
                user_line("最初のお願い"),
                queue_line("enqueue", Some("busy中の追加指示です")),
            ]
            .into_iter(),
            50,
        );
        assert_eq!(msgs.len(), 2, "{msgs:#?}");
        assert_eq!(msgs[1]["role"], "user");
        assert_eq!(msgs[1]["text"], "busy中の追加指示です");
        assert_eq!(msgs[1]["queued"], json!(true), "送信待ちの印が付く");
    }

    /// 配送されたら「送信待ち」は消え、**本物の user 行が来ても二重に並べない**。
    /// 実測した 2 通りの配送（dequeue → user 行 / ターン内差し込みで remove のみ）を両方見る
    #[test]
    fn キュー発話は配送後に二重化しない() {
        // 経路 A: enqueue → dequeue → 本物の user 行（実測 = 次のターンとして配送）
        let a = normalize_lines(
            vec![
                queue_line("enqueue", Some("あとで届く指示")),
                queue_line("dequeue", None),
                user_line("あとで届く指示"),
            ]
            .into_iter(),
            50,
        );
        assert_eq!(a.len(), 1, "同じ発話を 2 個並べない: {a:#?}");
        assert_eq!(a[0]["text"], "あとで届く指示");
        assert_eq!(
            a[0]["queued"],
            json!(false),
            "配送済みなので送信待ちは消える"
        );

        // 経路 B: enqueue → remove のみ（ターン内へ差し込まれ user 行にならない）
        let b = normalize_lines(
            vec![
                queue_line("enqueue", Some("ターン内へ差し込まれる指示")),
                queue_line("remove", Some("ターン内へ差し込まれる指示")),
            ]
            .into_iter(),
            50,
        );
        assert_eq!(b.len(), 1, "{b:#?}");
        assert_eq!(b[0]["text"], "ターン内へ差し込まれる指示");
        assert_eq!(b[0]["queued"], json!(false));
    }

    /// 同じ文面を 2 回送ったら 2 個出る（重複排除は 1 対 1 で消費する）
    #[test]
    fn 同じ文面を2回送れば2個出る() {
        let msgs = normalize_lines(
            vec![
                queue_line("enqueue", Some("もう一度")),
                queue_line("dequeue", None),
                user_line("もう一度"),
                user_line("もう一度"),
            ]
            .into_iter(),
            50,
        );
        assert_eq!(msgs.len(), 2, "2 回の発話は 2 個出る: {msgs:#?}");
    }

    /// キューへ入るのはユーザー発話だけではない（実測 = `<task-notification>` 1760 件）。
    /// システム注入がキュー経由で生 XML の吹き出しになってはいけない（#715 の保証）
    #[test]
    fn キュー経由のシステム注入は吹き出しにしない() {
        let msgs = normalize_lines(
            vec![queue_line(
                "enqueue",
                Some("<task-notification>\n<summary>Monitor event</summary>\n</task-notification>"),
            )]
            .into_iter(),
            50,
        );
        assert!(
            msgs.is_empty(),
            "システム注入はキュー経由でも発話にしない: {msgs:#?}"
        );
    }

    /// tail から押し出された後に本物の user 行が来ても、取り違えて消さない
    #[test]
    fn tail外へ出たキュー発話は本物を消さない() {
        let mut lines = vec![queue_line("enqueue", Some("古い指示"))];
        // tail=2 なので後続の 2 発話で押し出される
        lines.push(user_line("別の話1"));
        lines.push(user_line("別の話2"));
        lines.push(user_line("古い指示"));
        let msgs = normalize_lines(lines.into_iter(), 2);
        assert_eq!(msgs.len(), 2, "{msgs:#?}");
        assert_eq!(
            msgs[1]["text"], "古い指示",
            "本物の配送が消えてはいけない: {msgs:#?}"
        );
    }

    /// PWA へ配る手前でシステム通知を落とす（role 判定できないフロント向け）
    #[test]
    fn without_system_noticesは通知だけ落とす() {
        let value = json!({
            "session_id": "s",
            "messages": [
                { "role": "user", "text": "やって" },
                { "role": "system", "kind": "notice", "text": "通知" },
                { "role": "assistant", "text": "はい" },
            ],
        });
        let filtered = without_system_notices(value);
        let messages = filtered["messages"].as_array().expect("配列");
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0]["role"], "user");
        assert_eq!(messages[1]["role"], "assistant");
    }

    /// 会話の見出し（セッションカタログ）にもシステムテキストを出さない
    #[test]
    fn first_user_textはシステムテキストを飛ばす() {
        // classify を通しているので、画像メタ → 通知 → 本物の発話の順でも本物を拾う
        let raw = json!("[Image: original 100x100, displayed at 50x50.]");
        assert!(matches!(
            classify_user_content(&raw),
            UserContent::Speech { text, .. } if text.is_empty()
        ));
    }

    #[test]
    fn 補助行とtool_resultをスキップする() {
        let raw = [
            r#"{"type":"ai-title","title":"x"}"#,
            r#"{"type":"system","message":{"content":"sys"}}"#,
            // tool_result（content が配列）の user 行はスキップ
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"ok"}]}}"#,
            r#"{"type":"user","message":{"content":"実発話"}}"#,
            "not-json",
        ];
        let msgs = normalize_lines(lines(&raw), 10);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0]["text"], "実発話");
    }

    #[test]
    fn sidechainをスキップする() {
        let raw = [
            r#"{"type":"user","isSidechain":true,"message":{"content":"サブエージェントへの指示"}}"#,
            r#"{"type":"user","isSidechain":false,"message":{"content":"本会話"}}"#,
        ];
        let msgs = normalize_lines(lines(&raw), 10);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0]["text"], "本会話");
    }

    #[test]
    fn 同一request_idのassistant行を統合する() {
        let raw = [
            r#"{"type":"assistant","requestId":"r1","message":{"content":[{"type":"thinking","thinking":"考える"}]}}"#,
            r#"{"type":"assistant","requestId":"r1","message":{"content":[{"type":"tool_use","name":"Bash","input":{"command":"ls -la"}}]}}"#,
            r#"{"type":"assistant","requestId":"r1","message":{"content":[{"type":"text","text":"できた"}]}}"#,
            r#"{"type":"assistant","requestId":"r2","message":{"content":[{"type":"text","text":"別応答"}]}}"#,
        ];
        let msgs = normalize_lines(lines(&raw), 10);
        assert_eq!(msgs.len(), 2, "r1 の 3 行は 1 エントリへ統合: {msgs:?}");
        assert_eq!(msgs[0]["thinking"], "考える");
        assert_eq!(msgs[0]["text"], "できた");
        assert_eq!(msgs[0]["tools"][0]["name"], "Bash");
        assert_eq!(msgs[0]["tools"][0]["summary"], "ls -la");
        assert_eq!(msgs[1]["text"], "別応答");
    }

    #[test]
    fn userを挟むと統合しない() {
        let raw = [
            r#"{"type":"assistant","requestId":"r1","message":{"content":[{"type":"text","text":"一"}]}}"#,
            r#"{"type":"user","message":{"content":"割込"}}"#,
            r#"{"type":"assistant","requestId":"r1","message":{"content":[{"type":"text","text":"二"}]}}"#,
        ];
        let msgs = normalize_lines(lines(&raw), 10);
        assert_eq!(msgs.len(), 3);
    }

    #[test]
    fn tailで末尾だけ残す() {
        let raw: Vec<String> = (0..10)
            .map(|i| format!(r#"{{"type":"user","message":{{"content":"msg{i}"}}}}"#))
            .collect();
        let msgs = normalize_lines(raw.into_iter(), 3);
        assert_eq!(msgs.len(), 3);
        assert_eq!(msgs[0]["text"], "msg7");
        assert_eq!(msgs[2]["text"], "msg9");
    }

    #[test]
    fn tool_summaryは代表フィールドを優先する() {
        assert_eq!(
            tool_summary(&serde_json::json!({"command": "cargo build"})),
            "cargo build"
        );
        assert_eq!(
            tool_summary(&serde_json::json!({"file_path": "/tmp/a.rs", "other": 1})),
            "/tmp/a.rs"
        );
        // 代表フィールドが無ければ JSON ダンプの切り詰め
        let s = tool_summary(&serde_json::json!({"x": "y"}));
        assert!(s.contains("\"x\""));
    }

    #[test]
    fn summary_lineはマルチバイト安全() {
        assert_eq!(summary_line("短い", 10), "短い");
        let long = "あ".repeat(130);
        let out = summary_line(&long, 120);
        assert_eq!(out.chars().count(), 121); // 120 + …
        assert!(out.ends_with('…'));
        // 改行は空白へ
        assert_eq!(summary_line("a\nb", 10), "a b");
    }

    /// #1757 で数える部分を `tako_core::text::truncate_chars` へ寄せた後の固定値。
    /// 内容は最大 `max` 文字で `…` は上限の外（= `…` 込みで最大 `max + 1` 文字）
    #[test]
    fn summary_lineの幅は寄せる前と同じ() {
        // ちょうど max 文字は切らない
        assert_eq!(summary_line(&"あ".repeat(120), 120), "あ".repeat(120));
        // max + 2 文字以上は内容 max 文字 + `…`（寄せる前と同じ文字列）
        assert_eq!(
            summary_line(&"あ".repeat(122), 120),
            format!("{}…", "あ".repeat(120))
        );
        assert_eq!(
            summary_line(&"🎉".repeat(200), 100),
            format!("{}…", "🎉".repeat(100))
        );
        // max + 1 文字ちょうどは原文のまま（寄せる前は「max 文字 + `…`」= 同じ幅で
        // 末尾 1 文字を `…` に置き換えていた。幅は同じで欠けが無くなる、唯一の差）
        assert_eq!(summary_line(&"あ".repeat(121), 120), "あ".repeat(121));
        // 前後の空白は落とし、改行は畳んでから数える
        assert_eq!(summary_line("  a\nb  ", 3), "a b");
        assert_eq!(summary_line("", 120), "");
        assert_eq!(summary_line(" \n ", 120), "");
    }

    #[test]
    fn read_messagesは実ファイルを読める() {
        // env を書き換えるので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(read_messagesは実ファイルを読める) {
            return;
        }
        // HOME を一時ディレクトリに差し替えて ~/.claude/projects/ 構造を作る
        let tmp = std::env::temp_dir().join(format!("tako-transcript-test-{}", std::process::id()));
        let proj = tmp.join(".claude").join("projects").join("-tmp-proj");
        std::fs::create_dir_all(&proj).unwrap();
        let sid = "11111111-2222-3333-4444-555555555555";
        std::fs::write(
            proj.join(format!("{sid}.jsonl")),
            concat!(
                r#"{"type":"user","message":{"content":"やあ"}}"#,
                "\n",
                r#"{"type":"assistant","requestId":"r1","message":{"content":[{"type":"text","text":"はい"}]}}"#,
                "\n",
            ),
        )
        .unwrap();

        let result;
        let missing;
        {
            // Drop で必ず戻る（#893。旧実装は assert が落ちた回に漏れていた）
            let _home = crate::test_home::HomeGuard::set(&tmp);
            result = read_messages(sid, 10);
            missing = read_messages("99999999-9999-9999-9999-999999999999", 10);
        }
        let _ = std::fs::remove_dir_all(&tmp);

        let value = result.expect("読み取り成功");
        assert_eq!(value["session_id"], sid);
        assert_eq!(value["messages"].as_array().unwrap().len(), 2);
        assert!(missing.is_err());
    }

    #[test]
    fn extract_choicesは番号付きリストを抽出する() {
        let text = "設定を変更しますか？\n1. 変更する\n2. 詳細を見る\n3. キャンセル";
        let choices = extract_choices(text);
        assert_eq!(choices, vec!["変更する", "詳細を見る", "キャンセル"]);
    }

    #[test]
    fn extract_choicesは括弧形式も扱う() {
        let text = "選んでください:\n1) はい\n2) いいえ";
        let choices = extract_choices(text);
        assert_eq!(choices, vec!["はい", "いいえ"]);
    }

    #[test]
    fn extract_choicesは1項目だけなら空を返す() {
        let text = "1. これだけ";
        let choices = extract_choices(text);
        assert!(choices.is_empty());
    }

    #[test]
    fn extract_choicesは番号が飛んでいたら途中で止まる() {
        let text = "1. A\n3. C";
        let choices = extract_choices(text);
        assert!(choices.is_empty());
    }

    #[test]
    fn try_parse_numbered_lineのテスト() {
        assert_eq!(try_parse_numbered_line("1. hello", 1), Some("hello"));
        assert_eq!(try_parse_numbered_line("2) world", 2), Some("world"));
        assert_eq!(try_parse_numbered_line("1. hello", 2), None);
        assert_eq!(try_parse_numbered_line("not a number", 1), None);
    }

    #[test]
    fn extract_assistant_textsはテキストだけ抽出する() {
        let raw = [
            r#"{"type":"user","message":{"content":"やって"}}"#,
            r#"{"type":"assistant","requestId":"r1","message":{"content":[{"type":"thinking","thinking":"考え中"},{"type":"tool_use","name":"Bash","input":{"command":"ls"}}]}}"#,
            r#"{"type":"assistant","requestId":"r1","message":{"content":[{"type":"text","text":"完了報告"}]}}"#,
            r#"{"type":"assistant","requestId":"r2","message":{"content":[{"type":"text","text":"補足"}]}}"#,
        ];
        let texts = extract_assistant_texts(lines(&raw), 10);
        assert_eq!(texts.len(), 2);
        assert_eq!(texts[0], "完了報告");
        assert_eq!(texts[1], "補足");
    }

    #[test]
    fn extract_assistant_textsはtail制限が効く() {
        let raw: Vec<String> = (0..5)
            .map(|i| {
                format!(
                    r#"{{"type":"assistant","requestId":"r{i}","message":{{"content":[{{"type":"text","text":"msg{i}"}}]}}}}"#
                )
            })
            .collect();
        let texts = extract_assistant_texts(raw.into_iter(), 2);
        assert_eq!(texts.len(), 2);
        assert_eq!(texts[0], "msg3");
        assert_eq!(texts[1], "msg4");
    }

    #[test]
    fn extract_assistant_textsは同一request_idを統合する() {
        let raw = [
            r#"{"type":"assistant","requestId":"r1","message":{"content":[{"type":"text","text":"前半"}]}}"#,
            r#"{"type":"assistant","requestId":"r1","message":{"content":[{"type":"text","text":"後半"}]}}"#,
        ];
        let texts = extract_assistant_texts(lines(&raw), 10);
        assert_eq!(texts.len(), 1);
        assert_eq!(texts[0], "前半\n後半");
    }

    #[test]
    fn extract_assistant_textsはsidechainを除外する() {
        let raw = [
            r#"{"type":"assistant","isSidechain":true,"requestId":"r1","message":{"content":[{"type":"text","text":"サブ"}]}}"#,
            r#"{"type":"assistant","requestId":"r2","message":{"content":[{"type":"text","text":"本"}]}}"#,
        ];
        let texts = extract_assistant_texts(lines(&raw), 10);
        assert_eq!(texts.len(), 1);
        assert_eq!(texts[0], "本");
    }

    // --- #425 再設計: transcript からは approval を一切付与しない ---
    // 「末尾 tool_use + tool_result 未着」は auto mode のツール実行中と承認待ち停止の
    // 両方で発生し区別不能。承認待ちは画面ダイアログ検知（remote 側）が正

    #[test]
    fn tool_use直後でもapprovalは付かない() {
        // 旧実装は tool_result 未着で approval を付けていた（実行中に誤爆する根因）
        let raw = [
            r#"{"type":"user","message":{"content":"ファイル作って"}}"#,
            r#"{"type":"assistant","requestId":"r1","message":{"content":[{"type":"tool_use","name":"Bash","input":{"command":"touch foo"}}]}}"#,
        ];
        let msgs = normalize_lines(lines(&raw), 10);
        assert_eq!(msgs.len(), 2);
        assert!(
            msgs[1]["approval"].is_null(),
            "実行中と区別できないため transcript では付与しない: {msgs:?}"
        );
        // tool 自体の表示情報は維持される
        assert_eq!(msgs[1]["tools"][0]["name"], "Bash");
    }

    #[test]
    fn tool_result完了後もapprovalは付かない() {
        // auto mode: tool_use → tool_result → 応答テキスト
        let raw = [
            r#"{"type":"user","message":{"content":"ファイル作って"}}"#,
            r#"{"type":"assistant","requestId":"r1","message":{"content":[{"type":"tool_use","name":"Bash","input":{"command":"touch foo"}}]}}"#,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"ok"}]}}"#,
            r#"{"type":"assistant","requestId":"r1","message":{"content":[{"type":"text","text":"作りました"}]}}"#,
        ];
        let msgs = normalize_lines(lines(&raw), 10);
        // tool_use と text は同一 requestId なので 1 エントリに統合
        assert_eq!(msgs.len(), 2);
        assert!(msgs[1]["approval"].is_null());
    }

    #[test]
    fn 連続ツール呼び出しでもapprovalは付かない() {
        let raw = [
            r#"{"type":"assistant","requestId":"r1","message":{"content":[{"type":"tool_use","name":"Read","input":{"file_path":"a.rs"}}]}}"#,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"..."}]}}"#,
            r#"{"type":"assistant","requestId":"r1","message":{"content":[{"type":"text","text":"読んだ"}]}}"#,
            r#"{"type":"assistant","requestId":"r2","message":{"content":[{"type":"tool_use","name":"Edit","input":{"file_path":"a.rs"}}]}}"#,
        ];
        let msgs = normalize_lines(lines(&raw), 10);
        assert_eq!(msgs.len(), 2);
        assert!(msgs[0]["approval"].is_null());
        assert!(msgs[1]["approval"].is_null());
        // tool 表示情報は維持
        assert_eq!(msgs[1]["tools"][0]["name"], "Edit");
    }

    /// #1638: 実際のモデルは最初の本筋の assistant 行から採る（サブエージェント・手元の応答は数えない）
    #[test]
    fn 最初のassistant行のモデルを実際のモデルとして読む_1638() {
        let scratch = tako_core::test_residue::ScratchDir::new("transcript-1638");
        let path = scratch.path().join("s.jsonl");
        let raw = [
            r#"{"type":"user","message":{"content":"依頼文 \"assistant\" \"model\""}}"#,
            r#"{"type":"assistant","isSidechain":true,"message":{"model":"claude-haiku-5-5","content":[]}}"#,
            r#"{"type":"assistant","message":{"model":"<synthetic>","content":[]}}"#,
            r#"{"type":"assistant","message":{"model":"claude-opus-5","content":[{"type":"text","text":"x"}]}}"#,
            r#"{"type":"assistant","message":{"model":"claude-sonnet-5","content":[]}}"#,
        ];
        std::fs::write(&path, raw.join("\n")).unwrap();
        assert_eq!(
            first_assistant_model_at(&path).as_deref(),
            Some("claude-opus-5")
        );
        // まだ応答が無い（依頼文だけ）= 未確定
        std::fs::write(&path, raw[0]).unwrap();
        assert_eq!(first_assistant_model_at(&path), None);
        // ファイルが無い / 空 = 未確定
        std::fs::write(&path, "").unwrap();
        assert_eq!(first_assistant_model_at(&path), None);
        assert_eq!(
            first_assistant_model_at(&scratch.path().join("無い.jsonl")),
            None
        );
        // 壊れた行は読み飛ばして次を見る
        std::fs::write(
            &path,
            format!("{{\"type\":\"assistant\",\"model\"\n{}", raw[3]),
        )
        .unwrap();
        assert_eq!(
            first_assistant_model_at(&path).as_deref(),
            Some("claude-opus-5")
        );
    }

    /// #2768: Windows の claude が書く会話の写し（`C:\…` 入り・CRLF・Windows 形のスラグのフォルダ）を、
    /// 所在の解決から正規化まで通す。`tako_remote_messages` はこの 2 つ（`find_transcript` →
    /// `normalize_lines`）を呼ぶだけで daemon を通らない。パスは架空のプレースホルダ（#927）
    #[test]
    fn issue2768_windowsの会話の写しを読める() {
        let cwd = r"C:\Users\winuser\dev\my proj";
        let file = r"C:\Users\winuser\dev\my proj\src\main.rs";
        let command = r"Get-ChildItem -LiteralPath 'C:\Users\winuser\dev\my proj\src'";
        let sid = "27680000-aaaa-4bbb-8ccc-dddddddddddd";
        let rows = [
            json!({"type": "user", "cwd": cwd, "sessionId": sid,
                "message": {"role": "user", "content": format!("{file} を読んで")}}),
            json!({"type": "assistant", "cwd": cwd, "requestId": "r1",
                "message": {"content": [{"type": "tool_use", "id": "t1", "name": "Read",
                    "input": {"file_path": file}}]}}),
            // tool_result だけの user 行は会話に出ない（r1 と r2 は別の応答のまま）
            json!({"type": "user", "cwd": cwd,
                "message": {"role": "user", "content": [{"type": "tool_result",
                    "tool_use_id": "t1", "content": "fn main() {}"}]}}),
            json!({"type": "assistant", "cwd": cwd, "requestId": "r2",
            "message": {"content": [
                {"type": "tool_use", "id": "t2", "name": "PowerShell",
                    "input": {"command": command}},
                {"type": "text", "text": format!("{file} を読みました")},
            ]}}),
        ];
        let body: String = rows.iter().map(|row| format!("{row}\r\n")).collect();

        let config = tako_core::test_residue::ScratchDir::new("i2768-transcript");
        let slug = crate::worker_mcp::project_slug(cwd);
        assert_eq!(
            slug, "C--Users-winuser-dev-my-proj",
            "claude が Windows の cwd から作るフォルダ名の形"
        );
        let dir = config.path().join("projects").join(&slug);
        std::fs::create_dir_all(&dir).expect("create_dir_all");
        std::fs::write(dir.join(format!("{sid}.jsonl")), body).expect("write");

        let found = locate_transcript_in(&[config.path().to_path_buf()], Some(config.path()), sid)
            .expect("Windows 形のスラグのフォルダから所在を解決できる");
        assert!(
            found
                .path
                .ends_with(Path::new(&slug).join(format!("{sid}.jsonl"))),
            "{found:?}"
        );
        assert!(found.is_default);

        let msgs = read_messages_at(&found.path, 30).expect("読める");
        assert_eq!(msgs.len(), 3, "{msgs:?}");
        assert_eq!(msgs[0]["role"], "user");
        assert_eq!(msgs[0]["text"], format!("{file} を読んで"));
        // `\` は 1 文字のまま（二重化も `/` への置き換えもしない）
        assert_eq!(msgs[1]["tools"][0]["name"], "Read");
        assert_eq!(msgs[1]["tools"][0]["summary"], file);
        assert_eq!(msgs[2]["tools"][0]["summary"], command);
        assert_eq!(msgs[2]["text"], format!("{file} を読みました"));
    }

    // ─────────────── UTF-8 でない行（#3050） ───────────────

    /// 壊れた行: JSON としては読める（文字列の中の多バイト文字が途中で切れた）
    const BROKEN_IN_STRING: &[u8] = b"{\"type\":\"user\",\"message\":{\"content\":\"\xe3\x81\"}}\n";
    /// 壊れた行: JSON としても読めない（書きかけで落ちた行に、次の起動の行がつながった）
    const BROKEN_JOINED: &[u8] =
        b"{\"type\":\"assistant\",\"message\":{\"model\":\"x\",\"usage\":{\"input_tokens\":7\xe3\x81{\"type\":\"user\"}\n";

    fn usage_line(tokens: u64, model: &str) -> String {
        json!({"type": "assistant", "requestId": format!("u{tokens}"),
            "message": {"model": model, "usage": {"input_tokens": tokens,
                "cache_creation_input_tokens": 0, "cache_read_input_tokens": 0},
                "content": [{"type": "text", "text": format!("架空の本文 {tokens}")}]}})
        .to_string()
    }

    /// 架空の会話（壊れた行より前と後ろにそれぞれ見出し・usage・モデル・本文がある形）を書く。
    /// 末尾は usage を含まない 1 MiB 超の行で埋める（ctx の分子の末尾読みに入らない = 全走査へ落ちる）
    fn write_conversation_3050(path: &Path) {
        fn push(bytes: &mut Vec<u8>, line: &str) {
            bytes.extend_from_slice(line.as_bytes());
            bytes.push(b'\n');
        }
        let mut bytes = Vec::new();
        // 壊れた行より前: 見出しにならない発話（画像メタだけ）と、モデル・usage の行
        let image_meta = json!({"type": "user",
            "message": {"content": "[Image: original 10x10, displayed at 5x5.]"}});
        push(&mut bytes, &image_meta.to_string());
        push(&mut bytes, &usage_line(100, "claude-sonnet-5"));
        bytes.extend_from_slice(BROKEN_JOINED);
        bytes.extend_from_slice(BROKEN_IN_STRING);
        // 壊れた行より後ろ: 最初の本物の発話・usage の行
        let speech = json!({"type": "user", "message": {"content": "壊れた行の後の架空の依頼"}});
        push(&mut bytes, &speech.to_string());
        push(&mut bytes, &usage_line(200, "claude-opus-5"));
        let filler = "架空の長い出力".repeat(60);
        for i in 0..1200 {
            let tool_result = json!({"type": "user", "message": {"content": [
                {"type": "tool_result", "content": format!("{i} {filler}")}]}});
            push(&mut bytes, &tool_result.to_string());
        }
        assert!(bytes.len() as u64 > USAGE_TAIL_BYTES + (64 << 10));
        std::fs::write(path, bytes).unwrap();
    }

    /// 全走査の読み 5 つの答え（見出し・ctx の分子・実際のモデル・report の本文・末尾の会話）
    type Observed3050 = (
        Option<String>,
        Option<u64>,
        Option<String>,
        Vec<String>,
        Vec<Value>,
    );

    fn observe_3050(path: &Path) -> Observed3050 {
        (
            first_user_text_at(path, 80),
            last_context_usage_at(path).map(|c| c.total_input_tokens),
            first_assistant_model_at(path),
            last_assistant_texts_at(path, 5).unwrap(),
            read_messages_at(path, 3).unwrap(),
        )
    }

    #[test]
    fn utf8でない行の後ろも全走査の読みが読む_3050() {
        let scratch = tako_core::test_residue::ScratchDir::new("transcript-3050");
        let path = scratch.path().join("s.jsonl");
        write_conversation_3050(&path);
        let (heading, tokens, model, texts, tail) = observe_3050(&path);
        // 見出し: 壊れた行より前に本物の発話が無い → JSON として読める壊れた行（U+FFFD）が最初の発話
        assert_eq!(heading.as_deref(), Some("\u{FFFD}"));
        // ctx の分子: 末尾 1 MiB に usage が無いので全走査。壊れた行より後ろの usage（200）を採る
        assert_eq!(tokens, Some(200));
        // 実際のモデル: 壊れた行より前の最初の応答（JSON として読めない行は飛ばす）
        assert_eq!(model.as_deref(), Some("claude-sonnet-5"));
        // report の本文: 壊れた行より後ろの応答まで
        assert_eq!(texts, vec!["架空の本文 100", "架空の本文 200"]);
        // 末尾の会話: 壊れた行より後ろまで出る（末尾は tool_result だけの行 = 会話に出ない）
        let texts: Vec<&str> = tail.iter().filter_map(|m| m["text"].as_str()).collect();
        assert_eq!(
            texts,
            vec!["\u{FFFD}", "壊れた行の後の架空の依頼", "架空の本文 200"]
        );
    }

    // --- #3168: 圧縮の行 ---

    /// 圧縮の行（値は作り物。キーの並びは claude 2.1.353 が書く順 = `isSidechain` と `subtype` が先）
    fn compact_line_3168(sidechain: bool, metadata: &str) -> String {
        format!(
            r#"{{"parentUuid":null,"logicalParentUuid":"u-1","isSidechain":{sidechain},"type":"system","subtype":"compact_boundary","content":"Conversation compacted","level":"info","compactMetadata":{metadata},"uuid":"u-2","sessionId":"s-3168"}}"#
        )
    }

    fn post_tokens_3168(value: &str) -> String {
        let metadata = format!(
            r#"{{"trigger":"auto","preTokens":801000,"postTokens":{value},"durationMs":9}}"#
        );
        compact_line_3168(false, &metadata)
    }

    /// 読みの答え（最後の usage のトークン数, 圧縮の印）。同じ会話を 3 つの形で読ませて答えが同じことも見る:
    /// そのまま（末尾の読みで足りる）・usage と圧縮の行の間に 1 MiB 超（全走査へ落ちる）・末尾に 1 MiB 超
    fn read_3168(before: &[&str], after: &[&str]) -> (u64, Option<Option<u64>>) {
        let scratch = tako_core::test_residue::ScratchDir::new("transcript-3168");
        let path = scratch.path().join("s.jsonl");
        let filler =
            json!({"type": "user", "message": {"content": "架空の長い出力".repeat(60_000)}});
        let filler = filler.to_string();
        assert!(filler.len() as u64 > USAGE_TAIL_BYTES);
        let read = |parts: [&[&str]; 4]| {
            std::fs::write(&path, parts.concat().join("\n")).unwrap();
            let c = last_context_usage_at(&path).expect("読める");
            (c.total_input_tokens, c.compacted.map(|c| c.tokens))
        };
        let answer = read([before, &[], after, &[]]);
        // 末尾の読みだけで答えが出ている = 圧縮の行が増えても全走査へ落ちない
        assert_eq!(scan_tail_for_usage(&path).is_some(), answer.0 > 0);
        assert_eq!(read([before, &[&filler], after, &[]]), answer, "間に長い行");
        // 書きかけの行は最後にしか来ないので、改行で終わる形にして足す
        assert_eq!(
            read([before, &[], after, &[&filler]]),
            answer,
            "末尾に長い行"
        );
        answer
    }

    #[test]
    fn issue3168_最後の応答より後の圧縮だけに印が付く() {
        let old = usage_line(800_000, "claude-opus-5");
        let compact = post_tokens_3168("20661");
        let summary =
            r#"{"type":"user","isCompactSummary":true,"message":{"content":"架空の要約"}}"#;
        assert_eq!(read_3168(&[&old], &[]), (800_000, None));
        assert_eq!(
            read_3168(&[&old], &[&compact, summary]),
            (800_000, Some(Some(20_661)))
        );
        // 応答でない assistant の行（API エラーの控え = usage が 0）では消えない
        let synthetic = usage_line(0, "<synthetic>");
        assert_eq!(
            read_3168(&[&old], &[&compact, summary, &synthetic]),
            (800_000, Some(Some(20_661)))
        );
        // 次の応答が来たら消える
        let next = usage_line(110_000, "claude-opus-5");
        assert_eq!(
            read_3168(&[&old], &[&compact, summary, &next]),
            (110_000, None)
        );
        // 続けて 2 回: 後の圧縮の値。後のほうが読めなければ前の圧縮の値へも戻さない
        let (second, unread) = (post_tokens_3168("9000"), post_tokens_3168("null"));
        assert_eq!(
            read_3168(&[&old], &[&compact, summary, &second]),
            (800_000, Some(Some(9_000)))
        );
        assert_eq!(
            read_3168(&[&old], &[&compact, summary, &unread]),
            (800_000, Some(None))
        );
        // 圧縮の前に応答が無い会話
        assert_eq!(read_3168(&[], &[&compact]), (0, Some(Some(20_661))));
        // モデルは圧縮前の応答のもの（窓の宣言表を引くのに要る）
        let scratch = tako_core::test_residue::ScratchDir::new("transcript-3168");
        let path = scratch.path().join("s.jsonl");
        std::fs::write(&path, [old, compact].join("\n")).unwrap();
        let model = last_context_usage_at(&path).unwrap().model;
        assert_eq!(model.as_deref(), Some("claude-opus-5"));
    }

    #[test]
    fn issue3168_圧縮後のトークン数が読めなくても圧縮されたことは返す() {
        let old = usage_line(800_000, "claude-opus-5");
        // 数でない・負・小数・0
        for value in ["null", "\"20661\"", "-1", "20661.5", "0", "[]", "true"] {
            let line = post_tokens_3168(value);
            assert_eq!(
                read_3168(&[&old], &[&line]),
                (800_000, Some(None)),
                "{value}"
            );
        }
        // 欄が無い・まとまりごと無い
        for metadata in [r#"{"trigger":"manual","preTokens":801000}"#, "{}", "null"] {
            let line = compact_line_3168(false, metadata);
            assert_eq!(
                read_3168(&[&old], &[&line]),
                (800_000, Some(None)),
                "{metadata}"
            );
        }
        // 行が途中で切れている: 種別まで書けていれば「圧縮された・数は分からない」。数の途中で切れた形
        // （20661 → 206）を値として読まない。種別より前で切れた行は、何の行か分からないので読み飛ばす
        let line = post_tokens_3168("20661");
        let kind_end = line.find("compact_boundary\"").unwrap() + "compact_boundary\"".len();
        let next = r#"{"type":"user","message":{"content":"続きの行"}}"#;
        for cut in (1..line.len()).step_by(31).chain([kind_end - 1, kind_end]) {
            let expected = (cut >= kind_end).then_some(None);
            // 改行の前で切れた形と、次の行がそのまま続いた形（#3050）
            for tail in ["", next] {
                let broken = format!("{}{tail}", &line[..cut]);
                let got = read_3168(&[&old], &[&broken]);
                assert_eq!(got, (800_000, expected), "{cut} バイト目 / 続き {tail:?}");
            }
        }
    }

    #[test]
    fn issue3168_本体の圧縮でない行には印を付けない() {
        let old = usage_line(800_000, "claude-opus-5");
        let compact = post_tokens_3168("20661");
        // サブエージェントの圧縮（途中で切れていても）・道具の結果に引用された行・別の種別
        let side = compact_line_3168(true, r#"{"postTokens":20661}"#);
        let side_broken = &side[..side.len() - 40];
        let quoted = json!({"type": "user", "message": {"content": [
            {"type": "tool_result", "content": compact}]}});
        let quoted = quoted.to_string();
        let quoted_broken = &quoted[..quoted.len() - 5];
        let micro = compact.replace("compact_boundary", "microcompact_boundary");
        let nested = json!({"type": "user", "toolUseResult": {
            "type": "system", "subtype": "compact_boundary"}});
        let nested = nested.to_string();
        let others = [&side, side_broken, &quoted, quoted_broken, &micro, &nested];
        for line in others {
            assert_eq!(read_3168(&[&old], &[line]), (800_000, None), "{line}");
        }
        // 本体の圧縮の後ろに並んでも、本体の値のまま
        for line in others {
            assert_eq!(
                read_3168(&[&old], &[&compact, line]),
                (800_000, Some(Some(20_661))),
                "{line}"
            );
        }
    }

    #[test]
    fn 実際のモデルと見出しは壊れた行より前に無ければ後ろから読む_3050() {
        let scratch = tako_core::test_residue::ScratchDir::new("transcript-3050");
        let path = scratch.path().join("m.jsonl");
        let mut bytes = b"\xff\xfe\n".to_vec();
        bytes.extend_from_slice(BROKEN_JOINED);
        bytes.extend_from_slice(
            format!(
                "{}\n{}\n",
                json!({"type": "user", "message": {"content": "架空の最初の発話"}}),
                usage_line(300, "claude-opus-5")
            )
            .as_bytes(),
        );
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(
            first_user_text_at(&path, 80).as_deref(),
            Some("架空の最初の発話")
        );
        assert_eq!(
            first_assistant_model_at(&path).as_deref(),
            Some("claude-opus-5")
        );
        // 端: 壊れた行だけ（改行なし）/ 空
        std::fs::write(&path, b"\xe3\x81").unwrap();
        assert_eq!(first_user_text_at(&path, 80), None);
        assert_eq!(last_context_usage_at(&path), None);
        assert!(last_assistant_texts_at(&path, 3).unwrap().is_empty());
        std::fs::write(&path, b"").unwrap();
        assert_eq!(first_assistant_model_at(&path), None);
    }

    /// A/B（`TAKO_3050_LEGACY=1`）: 5 つの読みが修正前と同じく壊れた行で打ち切る
    #[test]
    fn legacy_3050は全走査の読みも壊れた行で打ち切る() {
        if tako_core::run_alone!(legacy_3050は全走査の読みも壊れた行で打ち切る) {
            return;
        }
        let scratch = tako_core::test_residue::ScratchDir::new("transcript-3050");
        let path = scratch.path().join("s.jsonl");
        write_conversation_3050(&path);
        let fixed = observe_3050(&path);
        std::env::set_var(crate::transcript_lines::LEGACY_ENV, "1");
        let legacy = observe_3050(&path);
        std::env::remove_var(crate::transcript_lines::LEGACY_ENV);
        let (heading, tokens, model, texts, tail) = legacy.clone();
        assert_eq!(heading, None, "見出しの発話は壊れた行より後ろにしか無い");
        assert_eq!(
            tokens,
            Some(100),
            "全走査が壊れた行で止まり、前の usage を返す"
        );
        assert_eq!(model.as_deref(), Some("claude-sonnet-5"));
        assert_eq!(texts, vec!["架空の本文 100"]);
        // 末尾の会話も壊れた行の手前（最後は壊れた行より前の応答）で終わる
        assert_eq!(
            tail.last().map(|m| &m["text"]),
            Some(&json!("架空の本文 100"))
        );
        assert!(!serde_json::to_string(&tail)
            .unwrap()
            .contains("壊れた行の後"));
        // 修正後（env を外した同じプロセス）とは 4 つが違う（モデルは壊れた行より前で決まるので同じ）
        assert_ne!(fixed.0, legacy.0);
        assert_ne!(fixed.1, legacy.1);
        assert_eq!(fixed.2, legacy.2);
        assert_ne!(fixed.3, legacy.3);
        assert_ne!(fixed.4, legacy.4);
    }
}
