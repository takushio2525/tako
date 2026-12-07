//! スラッシュコマンドが開いた Claude Code のローカルの窓（Issue #3086）を、AI の問い
//! （`kind: "select"`・`recommended_action: "respond"`）として返さない
//!
//! - 窓の検知は 1 実装 [`claude_tui::command_window`]（画面だけの純関数。#3087 も同じ関数を呼ぶ）
//! - 選択肢として読める窓は `choice_dialog.kind = "command_window"`・`slash_command = "/login"`・
//!   `recommended_action = "needs_human"`・`note` つき。`options` は読める範囲で返し続け、respond で
//!   番号 / ラベルを明示すれば選べる（master が意図して `/model` を送って選ぶ道は残す = #748 / #1143）
//! - 承認・AI の問い・plan 確認・上限・信頼・auto mode の確認の kind は窓の形でも変えない
//! - GUI のチャットの承認カード（#716）とスマホの承認カード（#425）は `detect_permission_dialog`
//!   （kind permission だけ）を読むので、窓は出ない（ここで固定する）
//!
//! fixture は Claude Code 2.1.323 の本物の画面の写し（`tests/fixtures/issue3086-*`・tako-core の
//! `issue3088-*`。120 桁前後 × 20 行・一時の設定で窓を開いただけ）と、それを元に組んだ形。
//! A/B は `TAKO_3086_LEGACY=1`（legacy の腕は `run_alone!` の子で観る）

use std::sync::Mutex;

use serde_json::{json, Value};
use tako_control::claude_tui::{self, DialogKind, ISSUE3086_LEGACY_ENV};
use tako_control::orchestrator::wait;
use tako_control::reach::DialogAccess;

const LOGIN: &str = include_str!("fixtures/issue3086-login-120.txt");
const LOGIN_DOWN: &str = include_str!("fixtures/issue3086-login-down-120.txt");
const EXPORT: &str = include_str!("fixtures/issue3086-export-120.txt");
const MEMORY: &str = include_str!("fixtures/issue3086-memory-120.txt");
const MODEL: &str = include_str!("../../tako-core/tests/fixtures/issue3088-model-120.txt");
const MODEL_SCROLLED: &str =
    include_str!("../../tako-core/tests/fixtures/issue3088-model-scrolled.txt");
const CONFIG: &str = include_str!("../../tako-core/tests/fixtures/issue3088-config-120.txt");
// 選択肢として読めない窓（choice_dialog は null のまま = 窓の間の送信は #3087）
const HOOKS: &str = include_str!("fixtures/issue3086-hooks-120.txt");
const PERMISSIONS: &str = include_str!("fixtures/issue3086-permissions-120.txt");
const RESUME: &str = include_str!("fixtures/issue3086-resume-120.txt");
const EFFORT: &str = include_str!("fixtures/issue3086-effort-120.txt");
const ADD_DIR: &str = include_str!("fixtures/issue3086-add-dir-120.txt");
const IDE: &str = include_str!("fixtures/issue3086-ide-120.txt");
const USAGE: &str = include_str!("fixtures/issue3086-usage-120.txt");
// 窓でない（または画面だけでは窓と分からない）写し
const THEME: &str = include_str!("fixtures/issue3086-theme-120.txt");
const CLOSED_INPUT: &str = include_str!("fixtures/issue3086-closed-input-120.txt");

/// 入力欄に `/login` と打っただけ（送っていない）。罫線に挟まれた入力欄なので窓ではない
const DRAFT_IN_INPUT: &str = "⏺ 直しました

────────────────────────────────────────────────────────────────────────
❯ /login
────────────────────────────────────────────────────────────────────────
  ⏵⏵ auto mode on (shift+tab to cycle)";

/// `/lo` まで打ったときの補完の一覧（入力欄の下に並ぶ。窓ではない）
const SLASH_COMPLETION: &str =
    "────────────────────────────────────────────────────────────────────────
❯ /lo
────────────────────────────────────────────────────────────────────────
  /login                     Switch Anthropic accounts
  /logout                    Sign out from your Anthropic account";

/// スキルのコマンドの直後に AI が AskUserQuestion で問うた形（カーソルを 2 桁字下げした組み立て）。
/// エコーの直下が罫線でも、問いの形（`☐`・`Type something.`・`Chat about this`）なら窓にしない
const ASK_AFTER_SKILL: &str = "❯ /commit

────────────────────────────────────────────────────────────────────────
 ☐ 進め方

この作業をどう進めますか?

  ❯ 1. そのまま変更する（推奨）
       println!(\"hi\") を println!(\"hello\") に 1 行編集する
    2. 今回は見送る
       変更せず現状のままにする
    3. Type something.
────────────────────────────────────────────────────────────────────────
    4. Chat about this

Enter to select · ↑/↓ to navigate · Esc to cancel";

/// スキルのコマンドの直後のツールの承認（kind permission は窓の形でも変えない）
const PERMISSION_AFTER_SKILL: &str = "❯ /deploy

────────────────────────────────────────────────────────────────────────
 Bash command

   ./scripts/deploy.sh
   本番へ出す

 Do you want to proceed?
 ❯ 1. Yes
   2. No

 Esc to cancel · Tab to amend · ctrl+e to explain";

/// `/compact` の直後に利用上限の対処のダイアログ（kind usage_limit は窓の形でも変えない）
const LIMIT_AFTER_COMPACT: &str = "❯ /compact

────────────────────────────────────────────────────────────────────────
   What do you want to do?

   ❯ 1. Stop and wait for limit to reset
     2. Upgrade to Max 20x for higher session limits every month

   Enter to confirm · Esc to cancel";

/// 窓の前のエコーに空行が無い（版が変わって詰めて描かれた形）。確かでないので窓と読まない
const ECHO_WITHOUT_BLANK: &str = "❯ /login
───────────────────────────────────────────────────────────────
  Login

  ❯ 1. Claude account with subscription
    2. Anthropic Console account

  Esc to cancel";

/// 40 桁の狭いペインの `/login`（窓の本文は claude が折り返す。エコー・空行・全幅の罫線は同じ）
const LOGIN_NARROW: &str = "❯ /config
  ⎿  Config dialog dismissed

❯ /login

────────────────────────────────────────
  Login

  Claude Code can be used with your
  Claude subscription or billed based on
  API usage through your Console account.

  Select login method:

  ❯ 1. Claude account with subscription
    2. Anthropic Console account
    3. 3rd-party platform

  Esc to cancel";

/// エコーの引数が長くて折り返した `/add-dir`（字下げした続きの行 → 空行 → 罫線）
const ECHO_WRAPPED: &str =
    "❯ /add-dir /tmp/example/a/very/long/path/that/does/not/fit/in/one/row/of/the
  pane/at/all

────────────────────────────────────────────────────────────────────────
  Add directory to workspace

  Enter the path to the directory:

  Tab to complete · Enter to add · Esc to cancel";

/// 窓を閉じた直後に AI のターンが始まった画面（`/model` の結果の後に応答が流れ、入力欄が戻っている）
const AI_TURN_AFTER_WINDOW: &str = "❯ /model
  ⎿  Set model to Opus (claude-opus-5-5)

❯ 続けて

⏺ 続けます。まずテストを流します。

────────────────────────────────────────────────────────────────────────
❯
────────────────────────────────────────────────────────────────────────
  ⏵⏵ auto mode on (shift+tab to cycle)";

/// 背の高い `/config` でエコーが画面の上へ流れた形（20-config の写しの先頭 2 行を落とした）。
/// 画面だけでは窓と分からない = 今までどおり `select`（Issue のコメントに書いた限界）
fn config_echo_scrolled_off() -> String {
    CONFIG.lines().skip(2).collect::<Vec<_>>().join("\n")
}

fn lines(screen: &str) -> Vec<String> {
    screen.lines().map(str::to_string).collect()
}

#[track_caller]
fn dialog(name: &str, screen: &str) -> claude_tui::ChoiceDialog {
    claude_tui::detect_choice_dialog(&lines(screen))
        .unwrap_or_else(|| panic!("{name}: 選択肢ダイアログを検知できない"))
}

/// 受け入れ条件 1: 写しの窓が窓として返り、recommended_action が respond でない。
/// options は読める範囲で返し続ける（意図して選ぶ道を残す）
#[test]
fn issue3086_写しの窓はcommand_windowで返りrespondを勧めない() {
    for (name, screen, command, options) in [
        ("login", LOGIN, "/login", 3),
        ("login-down", LOGIN_DOWN, "/login", 3),
        ("model", MODEL, "/model", 3),
        ("model-scrolled", MODEL_SCROLLED, "/model", 3),
        ("config", CONFIG, "/config", 6),
        ("export", EXPORT, "/export", 2),
        ("login-narrow", LOGIN_NARROW, "/login", 3),
    ] {
        let d = dialog(name, screen);
        assert_eq!(d.kind, DialogKind::CommandWindow, "{name}: {d:?}");
        assert_eq!(d.slash_command.as_deref(), Some(command), "{name}");
        assert_eq!(d.options.len(), options, "{name}: {:?}", d.labels());
        let v = d.to_json();
        assert_eq!(v["kind"], "command_window", "{name}: {v}");
        assert_eq!(v["slash_command"], command, "{name}: {v}");
        assert_eq!(v["recommended_action"], "needs_human", "{name}: {v}");
        assert_ne!(v["recommended_action"], "respond", "{name}");
        assert_eq!(v["auto_accepted"], false, "{name}");
        assert!(
            v["note"].as_str().is_some_and(|n| !n.is_empty()),
            "{name}: 窓だと分かる案内が無い: {v}"
        );
        // watch（WORKER_DIALOG）も同じ形
        assert_eq!(
            wait::choice_dialog_json(screen).as_ref(),
            Some(&v),
            "{name}: watch の JSON が read / worker_status と食い違う"
        );
        // 窓の検知の 1 実装が同じ答えを返す（#3087 が呼ぶ口）
        let w = claude_tui::command_window(&lines(screen)).expect(name);
        assert_eq!(w.command, command, "{name}");
        eprintln!(
            "[3086] {name}: kind=command_window slash_command={command} options={} action=needs_human",
            d.options.len()
        );
    }
    // `/memory` は 2 つの並び（Auto-memory の切り替えと指示の一覧）を持つ窓。どちらを並びと読んでも
    // 窓の印は付く（並びの読みは tako-core の担当）
    match claude_tui::detect_choice_dialog(&lines(MEMORY)) {
        Some(d) => {
            assert_eq!(d.kind, DialogKind::CommandWindow, "memory: {d:?}");
            assert_eq!(d.slash_command.as_deref(), Some("/memory"));
        }
        None => panic!("memory: 0.8.44 では select で返っていた窓が消えた"),
    }
}

/// 選択肢として読めない窓も、窓の検知の 1 実装には載る（choice_dialog は今までどおり null。
/// 窓の間の送信を止めるのは #3087 の範囲）
#[test]
fn issue3086_選択肢として読めない窓も窓の検知に載る() {
    for (name, screen, command) in [
        ("hooks", HOOKS, "/hooks"),
        ("permissions", PERMISSIONS, "/permissions"),
        ("resume", RESUME, "/resume"),
        ("effort", EFFORT, "/effort"),
        ("add-dir", ADD_DIR, "/add-dir"),
        ("ide", IDE, "/ide"),
        ("usage", USAGE, "/usage"),
        ("add-dir-wrapped", ECHO_WRAPPED, "/add-dir"),
    ] {
        let w = claude_tui::command_window(&lines(screen))
            .unwrap_or_else(|| panic!("{name}: 窓を検知できない"));
        assert_eq!(w.command, command, "{name}");
        assert!(
            lines(screen)[w.top_row].starts_with('─'),
            "{name}: 窓の上端が罫線でない"
        );
        assert!(
            claude_tui::detect_choice_dialog(&lines(screen)).is_none(),
            "{name}: choice_dialog が変わった（この Issue では触らない）"
        );
    }
}

/// 窓でない画面（窓を閉じて入力欄が戻った・入力欄に打っただけ・補完の一覧・AI の問い・承認・
/// エコーの直後に空行が無い・窓の直後に AI のターン）と、エコーが画面に無い窓は窓と読まない
#[test]
fn issue3086_窓でない画面は窓と読まない() {
    let scrolled = config_echo_scrolled_off();
    for (name, screen) in [
        ("closed-input", CLOSED_INPUT),
        ("draft-in-input", DRAFT_IN_INPUT),
        ("slash-completion", SLASH_COMPLETION),
        ("ask-after-skill", ASK_AFTER_SKILL),
        ("permission-after-skill", PERMISSION_AFTER_SKILL),
        ("limit-after-compact", LIMIT_AFTER_COMPACT),
        ("echo-without-blank", ECHO_WITHOUT_BLANK),
        ("ai-turn-after-window", AI_TURN_AFTER_WINDOW),
        ("theme（エコーが画面の上）", THEME),
        ("config（エコーが画面の上）", scrolled.as_str()),
    ] {
        assert!(
            claude_tui::command_window(&lines(screen)).is_none(),
            "{name}: 窓でない画面を窓と読んだ"
        );
        if let Some(d) = claude_tui::detect_choice_dialog(&lines(screen)) {
            assert_ne!(d.kind, DialogKind::CommandWindow, "{name}: {d:?}");
            assert!(d.slash_command.is_none(), "{name}");
            assert!(d.to_json()["slash_command"].is_null(), "{name}");
        }
    }
    // AI の問い・承認は今の kind のまま
    assert_eq!(
        dialog("ask-after-skill", ASK_AFTER_SKILL).kind,
        DialogKind::Select
    );
    assert_eq!(
        dialog("permission-after-skill", PERMISSION_AFTER_SKILL).kind,
        DialogKind::Permission
    );
    assert_eq!(
        dialog("limit-after-compact", LIMIT_AFTER_COMPACT).kind,
        DialogKind::UsageLimit
    );
    // エコーが画面の上へ流れた /config は今までどおり select（限界）
    assert_eq!(
        dialog("config-scrolled", &scrolled).kind,
        DialogKind::Select
    );
}

/// 受け入れ条件 4: GUI のチャットの承認カード（`chat_view.rs` の `permission:`）とスマホの承認カード
/// （`remote.rs` の `permission_dialog`）は [`claude_tui::detect_permission_dialog`] を読む。窓は
/// AI の問いとして出ない（kind permission だけが承認カードになる）
#[test]
fn issue3086_窓は承認カードに出ない() {
    for (name, screen) in [
        ("login", LOGIN),
        ("model", MODEL),
        ("config", CONFIG),
        ("export", EXPORT),
        ("memory", MEMORY),
        ("hooks", HOOKS),
    ] {
        assert!(
            claude_tui::detect_permission_dialog(&lines(screen)).is_none(),
            "{name}: 窓が承認カードに出る"
        );
    }
    // 対照: 承認はスキルのコマンドの直後でも承認カードに出る
    assert!(claude_tui::detect_permission_dialog(&lines(PERMISSION_AFTER_SKILL)).is_some());
}

/// respond の偽の届き方（画面は変えず、送られたキーを覚える）
struct Fake {
    screen: Vec<String>,
    sent: Mutex<Vec<String>>,
}

impl DialogAccess for Fake {
    fn capture(&self) -> Result<Vec<String>, String> {
        Ok(self.screen.clone())
    }
    fn send_key(&self, key: &str) -> Result<(), String> {
        self.sent.lock().unwrap().push(key.to_string());
        Ok(())
    }
    fn route(&self) -> &'static str {
        "test-fake-3086"
    }
}

/// respond: 下見は窓の印・needs_human・案内を返し（キーは送らない）、番号を明示すれば今までどおり
/// 選べる（master が意図して `/model` を送って選ぶ使い方 = #748 の意図を残す）
#[test]
fn issue3086_respondの下見は窓と分かり番号を明示すれば選べる() {
    let fake = Fake {
        screen: lines(LOGIN),
        sent: Mutex::new(Vec::new()),
    };
    let preview =
        tako_control::dispatch::respond_via(&fake, 7, None, Some("test")).expect("下見できる");
    assert_eq!(preview["responded"], false);
    assert_eq!(preview["kind"], "command_window");
    assert_eq!(preview["slash_command"], "/login");
    assert_eq!(preview["recommended_action"], "needs_human");
    assert!(fake.sent.lock().unwrap().is_empty(), "下見でキーを送った");
    let mut same = preview.clone();
    for key in ["pane_id", "responded", "hint"] {
        same.as_object_mut().unwrap().remove(key);
    }
    assert_eq!(same, dialog("login", LOGIN).to_json());

    let answered =
        tako_control::dispatch::respond_via(&fake, 7, Some("2"), Some("test")).expect("選べる");
    assert_eq!(answered["responded"], true);
    assert_eq!(answered["kind"], "command_window");
    assert_eq!(answered["choice_number"], 2);
    assert_eq!(
        fake.sent.lock().unwrap().first().map(String::as_str),
        Some("2"),
        "番号キーを送る"
    );
}

/// 既存の利用者の形: 他の kind の `slash_command` は null（欄はいつも在る = master の分岐が壊れない）
#[test]
fn issue3086_他のkindのslash_commandはnull() {
    let v = dialog("permission-after-skill", PERMISSION_AFTER_SKILL).to_json();
    assert_eq!(v["kind"], "permission");
    assert_eq!(v.get("slash_command"), Some(&Value::Null), "{v}");
    assert_eq!(v["recommended_action"], "respond");
    // 種別の slug は watch が JSON から引き戻せる（CLI の note の行が DialogKind::note を引く）
    assert_eq!(
        DialogKind::from_slug("command_window"),
        Some(DialogKind::CommandWindow)
    );
    assert!(DialogKind::CommandWindow.note().is_some());
    assert!(!DialogKind::CommandWindow.auto_accepted());
    assert_eq!(json!(DialogKind::Select.as_str()), json!("select"));
}

/// 同一バイナリの A/B: `TAKO_3086_LEGACY=1` で修正前（窓を select・respond として返す）へ戻る
#[test]
fn issue3086_legacyでは窓をselectとrespondで返す() {
    if tako_core::run_alone!(issue3086_legacyでは窓をselectとrespondで返す) {
        return;
    }
    std::env::set_var(ISSUE3086_LEGACY_ENV, "1");
    assert!(tako_core::paths::is_verification_process());
    assert!(claude_tui::issue3086_legacy());
    for (name, screen) in [("login", LOGIN), ("model", MODEL), ("config", CONFIG)] {
        let v = dialog(name, screen).to_json();
        assert_eq!(
            v["kind"], "select",
            "{name}: legacy の腕が効いていない: {v}"
        );
        assert_eq!(v["recommended_action"], "respond", "{name}");
        assert!(v["slash_command"].is_null(), "{name}");
    }
    eprintln!("[3086-ab] legacy: /login・/model・/config -> kind=select action=respond");
}

/// 門の外（検証プロセスでない = 本番の GUI と同じ判定）では `TAKO_3086_LEGACY=1` を読まない。
/// `TAKO_1253_LEGACY=1` は `is_verification_process()` を false にする既存の口
#[test]
fn issue3086_legacyのenvは検証プロセスの外では効かない() {
    if tako_core::run_alone!(issue3086_legacyのenvは検証プロセスの外では効かない) {
        return;
    }
    std::env::set_var("TAKO_1253_LEGACY", "1");
    std::env::set_var(ISSUE3086_LEGACY_ENV, "1");
    assert!(
        !tako_core::paths::is_verification_process(),
        "門を閉じられていない（この検査に検出力が無い）"
    );
    assert!(!claude_tui::issue3086_legacy());
    assert_eq!(dialog("login", LOGIN).kind, DialogKind::CommandWindow);
}
