//! 器越しの送達（`claude_tui::deliver_via_tmux`）が、スラッシュコマンドの開いた窓へ Enter を
//! 打ち込まないことの実キー E2E（Issue #3085）
//!
//! 実 claude の代わりに**模擬 TUI**（claude 2.x の入力欄の枠と `/resume` の窓の形だけを描く bash
//! スクリプト）を実 tmux で走らせ、`deliver_via_tmux` で `/resume` を送る。模擬 TUI は
//! 受け取った送信（`SUBMIT=…`）と、**窓の中で受けたキー**（`WINDOW_KEY=…`）をファイルへ記録するので、
//! 「窓へ Enter が何回入ったか」を機械検証できる（GUI も Anthropic API も要らない）。
//!
//! A/B は同一バイナリで取る:
//! - 新: `/resume` が 1 回届き、窓の中のキーは 0 回（`enter_retries == 0`・`verified`）
//! - 旧（`TAKO_3085_LEGACY=1`）: 窓の上のエコー `❯ /resume` を残りと読み、窓へ Enter が 4 回入る
//! - 対照: 本当に Enter を取りこぼした `/compact`（模擬 TUI が最初の Enter を捨てる）は送り直して届く
//!
//! 本物の tmux が無い環境（psmux しか無い Windows 等）ではスキップする。
//! env を触る旧アームは `run_alone!` の子で走らせる（#2400）。

use std::path::PathBuf;
use std::time::{Duration, Instant};

use tako_control::claude_tui;

#[path = "common/tmux_e2e.rs"]
mod tmux_e2e;

/// 本番のバックエンドや他プロセスのテストと混ざらない専用の器（#1300）
fn socket() -> &'static str {
    tmux_e2e::socket_for("3085")
}

/// tmux セッションと一時ディレクトリを片付けるガード
struct EmuGuard {
    session: String,
    dir: PathBuf,
}

impl Drop for EmuGuard {
    fn drop(&mut self) {
        tmux_e2e::release_session(socket(), &self.session);
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// claude 2.x の入力欄（罫線に挟まれた `❯` 行）とスラッシュコマンドの窓の形だけを描く模擬 TUI。
///
/// - `window`: 送られた本文で窓を開く（打った行のエコー `❯ /resume` → 空行 → 罫線 → 窓。
///   窓の中にプロンプト記号の行は無い = Claude Code 2.1.323 の `/resume` の写しと同じ形）。
///   窓の中で受けたキーは `WINDOW_KEY=Enter` / `WINDOW_KEY=other` として記録し、何もしない
///   （会話 0 件の `/resume` の窓は Enter で閉じない）
/// - `drop`: 最初の Enter を捨てる（`DROPPED_ENTER`。入力欄に本文が残る = 本当の取りこぼし）。
///   次の Enter で送り、会話へ積んで空の入力欄へ戻る
const EMULATOR: &str = r#"#!/bin/bash
# tako の送達確認（#3085）の A/B 用。claude の入力欄の枠と窓の形だけを真似る
MODE="$1"
LOG="$2"
: > "$LOG"
buf=""
state=input
dropped=""
in_paste=""
RULE="────────────────────────────────────────────────────────────"
conv=(" ▐▛███▛█   fake claude (#3085)" "")
draw() {
  printf '\033[2J\033[H'
  for l in ${conv[@]+"${conv[@]}"}; do printf '%s\n' "$l"; done
  if [ "$state" = window ]; then
    printf '%s\n  Resume session\n\n   No conversations found in this project.\n\n    Type to search · Esc to cancel\n' "$RULE"
  else
    printf '%s\n❯ %s\n%s\n  ⏵⏵ auto mode on (shift+tab to cycle)\n' "$RULE" "$buf" "$RULE"
  fi
}
# icrnl を切る: 付いたままだと Enter（CR）が LF へ変わり、bash 3.2 の `read -n1` が区切りとして捨てる（#1236 の実測）
stty -echo -icanon -icrnl min 1 time 0 2>/dev/null
# ブラケットペーストを求める（tmux の paste-buffer -p が ESC[200~ … ESC[201~ で包む）
printf '\033[?2004h'
draw
while :; do
  IFS= read -rsn1 c || break
  if [ "$state" = window ]; then
    if [ "$c" = $'\r' ] || [ -z "$c" ]; then
      echo "WINDOW_KEY=Enter" >> "$LOG"
    else
      echo "WINDOW_KEY=other" >> "$LOG"
    fi
    continue
  fi
  case "$c" in
    $'\033')
      IFS= read -rsn1 c2
      if [ "$c2" = "[" ]; then
        seq=""
        while IFS= read -rsn1 c3; do
          seq="$seq$c3"
          case "$c3" in [@-~]) break ;; esac
        done
        case "$seq" in
          200~) in_paste=1 ;;
          201~) in_paste=""; draw ;;
        esac
      fi
      ;;
    $'\r' | '')
      if [ -z "$buf" ]; then draw; continue; fi
      if [ "$MODE" = drop ] && [ -z "$dropped" ]; then
        dropped=1
        echo "DROPPED_ENTER" >> "$LOG"
        continue
      fi
      echo "SUBMIT=$buf" >> "$LOG"
      conv+=("❯ $buf" "")
      if [ "$MODE" = window ]; then state=window; else conv+=("⏺ ok" ""); fi
      buf=""
      draw
      ;;
    *)
      buf="$buf$c"
      [ -z "$in_paste" ] && draw
      ;;
  esac
done
"#;

/// 模擬 TUI を tmux セッションで起動する（入力欄が描かれるまで待つ）
fn launch(mode: &str, tag: &str) -> (EmuGuard, PathBuf) {
    let dir = PathBuf::from(format!(
        "/private/tmp/tako-e2e-3085-{tag}-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("作業ディレクトリを作れる");
    let script = dir.join("slash-emu.sh");
    // 作った時点で空打ちし、初回 exec の検査を描画待ちの上限の外で済ませる（#2222）
    tako_core::fake_exec::write_script(&script, EMULATOR);
    let log = dir.join("keys.log");
    let session = format!("tako3085{tag}");
    let guard = EmuGuard {
        session: session.clone(),
        dir: dir.clone(),
    };
    if let Err(diag) = tmux_e2e::new_session(
        socket(),
        &[
            "-d",
            "-s",
            &session,
            "-x",
            "100",
            "-y",
            "24",
            "-c",
            dir.to_str().expect("テストパスは UTF-8"),
            &format!(
                "{} {mode} {}",
                script.to_str().expect("UTF-8"),
                log.to_str().expect("UTF-8")
            ),
        ],
    ) {
        panic!("{diag}");
    }
    let drawn = wait_until(Duration::from_secs(10), || {
        tako_core::tmux::capture_session(Some(socket()), &session)
            .map(|l| claude_tui::input_box_shape(&l) == Some(claude_tui::InputBoxShape::Framed))
            .unwrap_or(false)
    });
    assert!(drawn, "模擬 TUI の入力欄が描かれない:\n{}", dump(&session));
    (guard, log)
}

fn wait_until(timeout: Duration, mut cond: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if cond() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    false
}

fn dump(session: &str) -> String {
    tako_core::tmux::capture_session(Some(socket()), session)
        .map(|l| l.join("\n"))
        .unwrap_or_else(|e| format!("<capture 失敗: {e}>"))
}

/// 送達を 1 回走らせ、報告と模擬 TUI の記録（行の並び）を返す
fn deliver(mode: &str, tag: &str, text: &str) -> (claude_tui::DeliveryReport, Vec<String>) {
    let (guard, log) = launch(mode, tag);
    let report = claude_tui::deliver_via_tmux(Some(socket()), &guard.session, text, false)
        .unwrap_or_else(|e| panic!("送達が完了する: {e}\n{}", dump(&guard.session)));
    // 送り直しの最後のキーが模擬 TUI に届くのを待つ（届いたキーは記録に 1 行ずつ増える）
    std::thread::sleep(Duration::from_millis(500));
    let lines: Vec<String> = std::fs::read_to_string(&log)
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect();
    eprintln!(
        "[{tag}] report={report:?} log={lines:?}\n--- 画面 ---\n{}",
        dump(&guard.session)
    );
    (report, lines)
}

fn count(lines: &[String], what: &str) -> usize {
    lines.iter().filter(|l| l.as_str() == what).count()
}

#[test]
fn issue3085_器越しの送達は窓へenterを打たない() {
    if !tako_core::tmux_test_gate::real_tmux() {
        return;
    }
    let (report, log) = deliver("window", "new", "/resume");
    assert_eq!(
        count(&log, "SUBMIT=/resume"),
        1,
        "/resume は 1 回届く: {log:?}"
    );
    assert_eq!(
        count(&log, "WINDOW_KEY=Enter"),
        0,
        "窓の中へ Enter を打ち込まない（窓の上のエコーは入力欄の残りではない）: {log:?}"
    );
    assert_eq!(report.enter_retries, 0, "{report:?}");
    assert!(report.verified, "届いたで決着する: {report:?}");
}

#[test]
fn issue3085_旧アームは窓へenterを4回打つ() {
    if tako_core::run_alone!(issue3085_旧アームは窓へenterを4回打つ) {
        return;
    }
    if !tako_core::tmux_test_gate::real_tmux() {
        return;
    }
    std::env::set_var(claude_tui::ISSUE3085_LEGACY_ENV, "1");
    let (report, log) = deliver("window", "legacy", "/resume");
    std::env::remove_var(claude_tui::ISSUE3085_LEGACY_ENV);
    assert_eq!(count(&log, "SUBMIT=/resume"), 1, "{log:?}");
    assert_eq!(
        count(&log, "WINDOW_KEY=Enter"),
        4,
        "修正前はエコー `❯ /resume` を残りと読み、窓へ Enter を 4 回打つ（#3085 の症状）: {log:?}"
    );
    assert_eq!(report.enter_retries, 4, "{report:?}");
    assert!(!report.verified, "{report:?}");
}

#[test]
fn issue3085_本当に取りこぼしたenterは送り直す() {
    if !tako_core::tmux_test_gate::real_tmux() {
        return;
    }
    let (report, log) = deliver("drop", "drop", "/compact");
    assert_eq!(count(&log, "DROPPED_ENTER"), 1, "{log:?}");
    assert_eq!(
        count(&log, "SUBMIT=/compact"),
        1,
        "罫線に挟まれた入力欄に残った本文は送り直して届く: {log:?}"
    );
    assert_eq!(report.enter_retries, 1, "{report:?}");
    assert!(report.verified, "{report:?}");
}
