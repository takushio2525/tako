//! 選択肢として読めない Claude Code の窓（`/theme`・`/hooks`・`/permissions`・`/resume` ほか）の間に
//! 字と Enter を入れない（Issue #3087）
//!
//! - 入力欄の行を選ぶのは 1 実装 `tako_core::screen::find_prompt_row`（read の `input_status` =
//!   `screen::analyze_input_line`・送達フロー = `claude_tui::input_line`・器越しの dim の判定が同じ行を
//!   指す）。字下げした記号（窓のカーソル行）と、窓の上に残った打った行のエコーは入力欄ではない
//! - 送達フロー（tako-app の `WaitPromptReady`・器越しの `deliver_via_tmux`）が待つ画面は
//!   `claude_tui::send_block` の 1 実装（窓の検知は #3086 の `command_window`、エコーが画面の上へ
//!   流れた背の高い窓は字下げしたカーソル行 = `HiddenInput`）
//! - 記号も字も見えない窓（`/status`）は画面だけでは見分けられないので、Claude Code のペインと
//!   分かっているときは汎用の送信が時間で貼らない（`claude_tui::blind_paste_allowed`）
//! - 入口の断り（dispatch の `dialog_blocks_input`・`await_prompt` の入口）は `dispatch.rs` の
//!   `issue3087_*` のテストが実際の PTY で確かめる
//!
//! fixture は Claude Code 2.1.323 の本物の画面の写し（`tests/fixtures/issue3086-*`・`issue3087-*`。
//! 120 桁前後 × 20 行・一時の設定で窓を開いただけ）と、それを元に組んだ形。
//! A/B は `TAKO_3087_LEGACY=1`（legacy の腕は `run_alone!` の子で観る）

use tako_control::claude_tui::{self, InputBoxShape, SendBlock};
use tako_core::screen::{self, PromptRow, Screen, ScreenLine, ISSUE3087_LEGACY_ENV};

// 選択肢として読めない窓（エコーが見える = #3086 の `command_window` に載る）
const HOOKS: &str = include_str!("fixtures/issue3086-hooks-120.txt");
const PERMISSIONS: &str = include_str!("fixtures/issue3086-permissions-120.txt");
const RESUME: &str = include_str!("fixtures/issue3086-resume-120.txt");
const EFFORT: &str = include_str!("fixtures/issue3086-effort-120.txt");
const ADD_DIR: &str = include_str!("fixtures/issue3086-add-dir-120.txt");
const IDE: &str = include_str!("fixtures/issue3086-ide-120.txt");
const USAGE: &str = include_str!("fixtures/issue3086-usage-120.txt");
// 選択肢として読める窓（#3086 の kind command_window）
const LOGIN: &str = include_str!("fixtures/issue3086-login-120.txt");
// エコーが画面の上へ流れた背の高い窓（`command_window` にならない = #3086 の残り）
const THEME: &str = include_str!("fixtures/issue3086-theme-120.txt");
const PLUGIN: &str = include_str!("fixtures/issue3087-plugin-120.txt");
const STATUS: &str = include_str!("fixtures/issue3087-status-120.txt");
// 窓を閉じて入力欄が戻った画面（罫線に挟まれた `❯`）
const CLOSED_INPUT: &str = include_str!("fixtures/issue3086-closed-input-120.txt");

/// 入力欄に `/login` と打っただけ（送っていない）。罫線に挟まれた入力欄 = 入力欄のまま
const DRAFT_IN_INPUT: &str = "⏺ 直しました

────────────────────────────────────────────────────────────────────────
❯ /login
────────────────────────────────────────────────────────────────────────
  ⏵⏵ auto mode on (shift+tab to cycle)";

/// 人の長い下書き（12 行）。修正前の read の読み手は末尾 10 行しか見ず、`❯` を見失っていた
fn long_draft() -> String {
    let mut s = String::from("⏺ 直しました\n\n");
    s.push_str("────────────────────────────────────────────────────────────────────────\n");
    s.push_str("❯ 1 行目の下書き\n");
    for i in 2..=12 {
        s.push_str(&format!("  {i} 行目の下書き\n"));
    }
    s.push_str("────────────────────────────────────────────────────────────────────────\n");
    s.push_str("  ⏵⏵ auto mode on (shift+tab to cycle)");
    s
}

/// codex の入力欄（0.144.1 の実採取。罫線に挟まれていない `›`）
const CODEX_READY: &str = "╭─────────────────────────────────────────────────╮
│ >_ OpenAI Codex (v0.144.1)                      │
│                                                 │
│ model:     gpt-5.6-sol high   /model to change  │
╰─────────────────────────────────────────────────╯

  Tip: When the composer is empty, press Esc to step back and edit your last message


› Summarize recent commits

  gpt-5.6-sol high · /private/tmp/example/workdir";

/// codex の入力欄（上だけ罫線。下は罫線なし）
const CODEX_INPUT_PENDING: &str = "• DONE_PROBE
────────────────────────────────────────────────────
› Reply with exactly: PROBE_OK (nothing else)
  gpt-5.6-sol high · /private/tmp/example/workdir";

/// agy の入力欄（1.1.0 の実採取。罫線に挟まれた `>`）
const AGY_READY: &str = "  Antigravity CLI 1.1.0
  Claude Opus 4.6 (Thinking)
  /private/tmp/example/workdir
────────────────────────────────────────────────────
>
────────────────────────────────────────────────────
? for shortcuts                                     Claude Opus 4.6 (Thinking)";

/// 罫線を描かない素の `❯`（tako-core の既存の単体テストの形・starship のプロンプト）
const BARE_PROMPT: &str = "output\n❯ user typed text";

/// エコーを描かない古い claude の窓の形（会話の発話の下に応答 → 空行 → 罫線 → 窓。
/// 窓のカーソル行は字下げ）。エコーが無いので窓の検知には載らないが、入力欄でもない
const NO_ECHO_WINDOW: &str = "❯ テストを流して

⏺ 流しました。全部通りました。

────────────────────────────────────────────────────────────────────────
  Select IDE
  Connect to an IDE for integrated development features.

  Enter to confirm · Esc to cancel";

/// 低いペインで入力欄の上端の罫線が画面の外へ切れた形（`❯` の直下が下端の罫線）。
/// 窓ではないので入力欄のまま（規則 3 は「空行の直後の罫線」だけを窓の上端と読む）
const INPUT_TOP_CUT: &str = "❯ 下書き
────────────────────────────────────────────────────────────────────────
  ⏵⏵ auto mode on (shift+tab to cycle)";

fn lines(screen: &str) -> Vec<String> {
    screen.lines().map(str::to_string).collect()
}

/// 行テキストだけから Screen を組む（read の読み手の行選びを見る。属性は持たないので style は none / user）
fn screen_of(text: &str) -> Screen {
    let texts: Vec<&str> = text.lines().collect();
    Screen {
        cols: 120,
        rows: texts.len(),
        lines: texts
            .iter()
            .map(|t| ScreenLine {
                text: (*t).to_string(),
                runs: Vec::new(),
                cell_cols: Vec::new(),
            })
            .collect(),
        cursor: None,
        ime_cursor: None,
        display_offset: 0,
        fract: 0.0,
        extra_bottom: None,
    }
}

/// 窓の写し（名前・画面・#3086 の窓の検知に載るか）
fn windows() -> Vec<(&'static str, &'static str, Option<&'static str>)> {
    vec![
        ("hooks", HOOKS, Some("/hooks")),
        ("permissions", PERMISSIONS, Some("/permissions")),
        ("resume", RESUME, Some("/resume")),
        ("effort", EFFORT, Some("/effort")),
        ("add-dir", ADD_DIR, Some("/add-dir")),
        ("ide", IDE, Some("/ide")),
        ("usage", USAGE, Some("/usage")),
        ("login", LOGIN, Some("/login")),
        ("theme（エコーが画面の上）", THEME, None),
        ("plugin（エコーが画面の上）", PLUGIN, None),
        ("status（エコーが画面の上・記号なし）", STATUS, None),
    ]
}

/// 受け入れ条件 1: 窓の写しでは 2 つの読み手（送達フローの `input_line` と read の `analyze_input_line`）と
/// 器越しの dim の判定・入力欄の形がどれも None（修正前は `/hooks`・`/theme`・`/ide` などで Some）
#[test]
fn issue3087_窓の画面では入力欄の読み手がどれもnone() {
    for (name, text, _) in windows() {
        let l = lines(text);
        assert_eq!(
            claude_tui::input_line(&l),
            None,
            "{name}: 送達フローの読み手が窓の行を入力欄と読んだ"
        );
        assert!(
            screen::analyze_input_line(&screen_of(text)).is_none(),
            "{name}: read の input_status が窓の行を返した: {:?}",
            screen::analyze_input_line(&screen_of(text)).map(|s| s.line)
        );
        assert_eq!(claude_tui::input_text_is_all_dim(&l), None, "{name}");
        assert!(!claude_tui::input_has_user_text(&l), "{name}");
        assert_eq!(claude_tui::input_box_shape(&l), None, "{name}");
        // 窓の行を「貼った本文が入力欄に入った」と読まない
        assert!(!claude_tui::text_in_input(&l, "All events"), "{name}");
        eprintln!("[3087] {name}: input_line=None input_status=None");
    }
}

/// 受け入れ条件 1 の対照: 既存の入力欄（claude 2.x の罫線に挟まれた `❯`・codex の `›`・agy の `>`・
/// 素の `❯`・#1297 の下書き）は今どおり Some。2 つの読み手は同じ行を指す
#[test]
fn issue3087_既存の入力欄は今どおり読める() {
    let long = long_draft();
    for (name, text, want) in [
        ("closed-input（窓を閉じた後）", CLOSED_INPUT, ""),
        ("draft-in-input", DRAFT_IN_INPUT, "/login"),
        ("long-draft（12 行）", long.as_str(), "1 行目の下書き"),
        ("bare-prompt", BARE_PROMPT, "user typed text"),
        ("input-top-cut（低いペイン）", INPUT_TOP_CUT, "下書き"),
    ] {
        let l = lines(text);
        assert_eq!(claude_tui::input_line(&l), Some(want), "{name}");
        let status = screen::analyze_input_line(&screen_of(text))
            .unwrap_or_else(|| panic!("{name}: read の読み手が入力欄を見失った"));
        assert_eq!(status.text, want, "{name}");
        assert!(claude_tui::send_block(&l).is_none(), "{name}");
    }
    // codex / agy（read の読み手は claude の `❯` だけを見る = 今までどおり None）
    for (name, text, want) in [
        ("codex-ready", CODEX_READY, "Summarize recent commits"),
        (
            "codex-pending",
            CODEX_INPUT_PENDING,
            "Reply with exactly: PROBE_OK (nothing else)",
        ),
        ("agy-ready", AGY_READY, ""),
    ] {
        let l = lines(text);
        assert_eq!(claude_tui::input_line(&l), Some(want), "{name}");
        assert!(claude_tui::send_block(&l).is_none(), "{name}");
    }
    // #3085 の入力欄の形
    assert_eq!(
        claude_tui::input_box_shape(&lines(CLOSED_INPUT)),
        Some(InputBoxShape::Framed)
    );
    assert_eq!(
        claude_tui::input_box_shape(&lines(AGY_READY)),
        Some(InputBoxShape::Framed)
    );
    assert_eq!(
        claude_tui::input_box_shape(&lines(CODEX_READY)),
        Some(InputBoxShape::Bare)
    );
}

/// 行選びの 1 実装の 3 つの答え（Input / Hidden / Absent）
#[test]
fn issue3087_行選びは窓のカーソル行とエコーを隠れた入力欄と読む() {
    let claude = |t: &str| t.starts_with('❯');
    // 窓: 字下げしたカーソル行・エコー（どちらも入力欄ではない）
    for (name, text) in [
        ("hooks", HOOKS),
        ("theme", THEME),
        ("plugin", PLUGIN),
        ("ide", IDE),
        ("no-echo-window", NO_ECHO_WINDOW),
    ] {
        assert_eq!(
            screen::find_prompt_row(&lines(text), claude),
            PromptRow::Hidden,
            "{name}"
        );
    }
    // 記号の無い窓は Absent（画面だけでは窓と分からない）
    assert_eq!(
        screen::find_prompt_row(&lines(STATUS), claude),
        PromptRow::Absent
    );
    // 入力欄の行の添字は 2 つの読み手で同じ（closed-input の `❯` は 16 行目 = 添字 15）
    assert_eq!(
        screen::find_prompt_row(&lines(CLOSED_INPUT), claude),
        PromptRow::Input(15)
    );
    // 窓の上端の罫線の定義は窓の検知と共有（字下げした罫線・短い罫線は窓の上端ではない）
    assert!(screen::is_window_top_rule(&"─".repeat(40)));
    assert!(!screen::is_window_top_rule(&format!(
        "  {}",
        "─".repeat(40)
    )));
    assert!(!screen::is_window_top_rule("────"));
}

/// 受け入れ条件 3: 送達フローが待つ画面。エコーが見える窓は #3086 の窓の検知（`CommandWindow`）、
/// エコーが画面の上へ流れた背の高い窓は字下げしたカーソル行（`HiddenInput`）。
/// 記号の無い `/status` は画面だけでは見分けられず、Claude Code のペインと分かっているときだけ
/// 時間で貼らない（`blind_paste_allowed`）
#[test]
fn issue3087_送達フローは背の高い窓でも字とenterを入れない() {
    for (name, text, command) in windows() {
        let block = claude_tui::send_block(&lines(text));
        match (command, name) {
            (Some(command), _) => assert_eq!(
                block,
                Some(SendBlock::CommandWindow {
                    command: command.to_string()
                }),
                "{name}"
            ),
            (None, n) if n.starts_with("status") => assert_eq!(block, None, "{name}"),
            (None, _) => assert_eq!(block, Some(SendBlock::HiddenInput), "{name}"),
        }
        eprintln!("[3087] {name}: send_block={block:?}");
    }
    // `/status` の形: 入力欄が読めない + 窓と分からない → Claude Code のペインと分かっていれば貼らない
    assert_eq!(claude_tui::input_line(&lines(STATUS)), None);
    assert!(!claude_tui::blind_paste_allowed(true, false));
    // 分からないペイン（器のシェル・vim）と、入力欄を描けない短いペインは今までどおり貼る
    assert!(claude_tui::blind_paste_allowed(false, false));
    assert!(claude_tui::blind_paste_allowed(true, true));
    // エッジ: 窓を閉じた直後（入力欄が戻った）は待たない
    assert_eq!(claude_tui::send_block(&lines(CLOSED_INPUT)), None);
    // エッジ: 窓の上端の罫線がまだ描かれていない（エコーだけ）= 窓が送信の途中で開いた瞬間。
    // 入力欄ではない（罫線に挟まれていない）が窓とも言えない → 読み手は Some のまま（#3085 の
    // `slow` の形。Enter の後の確認は #3085 が罫線つきの入力欄に限っている）
    let echo_only = "❯ /resume\n";
    assert_eq!(claude_tui::send_block(&lines(echo_only)), None);
}

/// 同一バイナリの A/B: `TAKO_3087_LEGACY=1` で修正前（窓のカーソル行・エコーを入力欄と読み、
/// 送達フローも窓を見ない）へ戻る
#[test]
fn issue3087_legacyでは窓の行を入力欄と読む() {
    if tako_core::run_alone!(issue3087_legacyでは窓の行を入力欄と読む) {
        return;
    }
    std::env::set_var(ISSUE3087_LEGACY_ENV, "1");
    assert!(tako_core::paths::is_verification_process());
    assert!(screen::issue3087_legacy());
    assert_eq!(claude_tui::input_line(&lines(HOOKS)), Some("All events"));
    assert_eq!(claude_tui::input_line(&lines(THEME)), Some("✔ Dark mode"));
    assert_eq!(claude_tui::input_line(&lines(IDE)), Some("/ide"));
    let status = screen::analyze_input_line(&screen_of(HOOKS)).expect("修正前は Some");
    assert_eq!(status.line, "  ❯ All events");
    assert_eq!(claude_tui::send_block(&lines(HOOKS)), None);
    assert!(claude_tui::blind_paste_allowed(true, false));
    eprintln!("[3087-ab] legacy: /hooks -> input_line=All events input_status=\"  ❯ All events\"");
}

/// 門の外（検証プロセスでない = 本番の GUI と同じ判定）では `TAKO_3087_LEGACY=1` を読まない。
/// `TAKO_1253_LEGACY=1` は `is_verification_process()` を false にする既存の口
#[test]
fn issue3087_legacyのenvは検証プロセスの外では効かない() {
    if tako_core::run_alone!(issue3087_legacyのenvは検証プロセスの外では効かない) {
        return;
    }
    std::env::set_var("TAKO_1253_LEGACY", "1");
    std::env::set_var(ISSUE3087_LEGACY_ENV, "1");
    assert!(
        !tako_core::paths::is_verification_process(),
        "門を閉じられていない（この検査に検出力が無い）"
    );
    assert!(!screen::issue3087_legacy());
    assert_eq!(claude_tui::input_line(&lines(HOOKS)), None);
}
