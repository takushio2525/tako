//! `choice_dialog.hidden_options`（Issue #3088）: スクロールする並びの外に隠れた選択肢を、
//! worker_status / read_pane / watch / respond の下見が同じ 1 欄で返す
//!
//! 形は `claude_tui::ChoiceDialog::to_json` の 1 実装（worker_status・read_pane・respond の
//! 下見・watch の `wait::choice_dialog_json` がすべてここを通る。CLI の
//! `tako orchestrator status` / `respond` はその JSON をそのまま出す）。
//! 隠れた選択肢は `options` に入らないので respond では選べない（今の振る舞いのまま）。
//!
//! fixture は tako-core の `tests/fixtures/issue3088-*`（Claude Code 2.1.323 の写しと、
//! それから組み立てた上下に印の付いた窓）

use std::sync::Mutex;

use serde_json::json;
use tako_control::claude_tui;
use tako_control::orchestrator::wait;
use tako_control::reach::DialogAccess;

const MODEL_120: &str = include_str!("../../tako-core/tests/fixtures/issue3088-model-120.txt");
const MODEL_SCROLLED: &str =
    include_str!("../../tako-core/tests/fixtures/issue3088-model-scrolled.txt");
const CONFIG_120: &str = include_str!("../../tako-core/tests/fixtures/issue3088-config-120.txt");

/// 印の無い従来の番号つきダイアログ（隠れた選択肢は無い）
const PERMISSION: &str = "────────────────────────────────────────
 Bash command

   ls

 Do you want to proceed?
 ❯ 1. Yes
   2. No

 Esc to cancel";

/// 窓の下端に矢印だけがあり「残り N 件」の行が無い形（下の数は読めない）
const MARK_ONLY: &str = "  Select model

  ↑ 4. Sonnet
  ❯ 5. Haiku
  ↓ 6. Opus 4.6

  Enter to set as default · Esc to cancel";

fn lines(screen: &str) -> Vec<String> {
    screen.lines().map(str::to_string).collect()
}

#[track_caller]
fn dialog_json(name: &str, screen: &str) -> serde_json::Value {
    claude_tui::detect_choice_dialog(&lines(screen))
        .unwrap_or_else(|| panic!("{name}: 選択肢ダイアログを検知できない"))
        .to_json()
}

#[test]
fn issue3088_choice_dialogが隠れた選択肢を1欄で返す() {
    for (name, screen, options, hidden) in [
        ("model-120", MODEL_120, 3, json!({ "above": 0, "below": 2 })),
        (
            "model-scrolled",
            MODEL_SCROLLED,
            3,
            json!({ "above": 3, "below": 1 }),
        ),
        (
            "config-120",
            CONFIG_120,
            6,
            json!({ "above": 0, "below": 33 }),
        ),
        // 数の読めない側は null（0 = 隠れていない と分ける）
        (
            "mark-only",
            MARK_ONLY,
            3,
            json!({ "above": 3, "below": null }),
        ),
        // 隠れていなければ欄ごと null（従来のダイアログの JSON は値が変わらない）
        ("permission", PERMISSION, 2, serde_json::Value::Null),
    ] {
        let v = dialog_json(name, screen);
        assert_eq!(v["hidden_options"], hidden, "{name}: {v}");
        assert_eq!(
            v["options"].as_array().map(Vec::len),
            Some(options),
            "{name}: {v}"
        );
        // watch（WORKER_DIALOG）も同じ形
        assert_eq!(
            wait::choice_dialog_json(screen).as_ref(),
            Some(&v),
            "{name}: watch の JSON が worker_status / read_pane と食い違う"
        );
    }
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
        "test-fake-3088"
    }
}

/// respond の下見（MCP `tako_orchestrator_respond` / CLI `tako orchestrator respond` の
/// choice 省略）も同じ欄を返す。見えていない番号は今までどおり断り、キーを送らない
#[test]
fn issue3088_respondの下見も隠れた選択肢を返し見えていない番号は断る() {
    let fake = Fake {
        screen: lines(MODEL_120),
        sent: Mutex::new(Vec::new()),
    };
    let preview =
        tako_control::dispatch::respond_via(&fake, 7, None, Some("test")).expect("下見できる");
    assert_eq!(preview["responded"], false);
    assert_eq!(preview["hidden_options"], json!({ "above": 0, "below": 2 }));
    assert_eq!(
        preview["options"][2]["number"], 3,
        "3 行目（`↓ 3. Fable`）が下見の並びに入る: {preview}"
    );
    // 下見は worker_status / read_pane と同じ形（respond だけの欄 = pane_id / responded / hint を除く）
    let mut same = preview.clone();
    for key in ["pane_id", "responded", "hint"] {
        same.as_object_mut().unwrap().remove(key);
    }
    assert_eq!(same, dialog_json("model-120", MODEL_120));

    // 3 番目は選べる番号になった（修正前は範囲外）。隠れた 4 番目は今までどおり断る
    assert!(
        tako_control::dispatch::respond_via(&fake, 7, Some("4"), Some("test")).is_err(),
        "画面に無い番号を受けてしまう"
    );
    assert!(
        fake.sent.lock().unwrap().is_empty(),
        "断った応答でキーを送っている"
    );
}
