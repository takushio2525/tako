//! **#3106 の番犬**: 人が離れていた時間で決める窓を `Instant` だけで測る形へ戻さない。
//!
//! ## 何が起きていたのか
//!
//! スマホ（remote）からの入力は、15 分以上空いた後の最初の 1 回で「<端末名> が操作を開始しました」の通知と
//! audit.log の `session_start` を出す（FR-6.7）。この「15 分空いたか」を `std::time::Instant` で測っていた。
//! `Instant` は macOS（`CLOCK_UPTIME_RAW`）と Linux（`CLOCK_MONOTONIC`）でスリープ中に進まないので、
//! 前夜に操作 → 蓋を閉じる → 朝に操作、の並びは起きていた時間が 15 分未満なら「続きの操作」と判定され、
//! 通知も `session_start` も出なかった（PC の持ち主が遠隔操作に気づく口が黙る）。
//!
//! 同じ型が 2 つあった: WS の接続の通知の猶予（切断から 10 秒以内のつなぎ直しは通知しない）と、
//! 貼り付けの確認の免除（`paste_guard::ACK_TTL` = 10 分）。
//!
//! 今は 3 つとも時刻を `tako_core::monotonic::Stamp`（単調時計 + 壁時計の組）で持ち、経過を
//! `max(単調時計の差, 壁時計の差)` で測る（壁時計の後退では単調時計の差を下回らない）。
//! A/B は `TAKO_3106_LEGACY=1`（検証プロセスの門の内側だけ）。
//!
//! ## ここで止めるもの
//!
//! 1. [`人の時間の窓はstampで測る`] — 本番コード（テスト領域・コメント・文字列を潰した眺め）で、
//!    3 つの窓の時刻の型と、判定する関数の本文が `Stamp` の口を通ることを見る。`.elapsed()` /
//!    `saturating_duration_since` / `Instant` が本文へ戻ったら `file:line` で名指す
//! 2. [`修正前の形を名指しできる`] — 修正前の形（`Instant` の型・`last.elapsed()` の判定）を原文へ注入し、
//!    1 の検査が行番号つきで名指すこと（検査が空振りしていない）
//! 3. [`スリープをまたいだ入力はsessionを区切る`] — 公開 API（`DeviceRegistry::record_input_at` /
//!    `sweep_idle_sessions_at`・`monotonic::gap`）へ「単調時計は 1 分・壁時計は 8 時間」を与え、
//!    修正後は区切り、修正前の腕は区切らない
//!
//! ## 相方
//!
//! 本番と同じ組み立ての受け口（`handle_api_v2_routes`）へスマホと同じ入力を送り、通知（境界 B8 の偽物で記録）と
//! `session_start` を数える 2 腕のテストは `remote::session_clock_tests`。単体は `remote_auth::tests` /
//! `tako_core::monotonic::tests` / `tako_core::paste_guard::tests` の `issue3106_*`。

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use tako_control::remote_auth::DeviceRegistry;
use tako_core::monotonic::{self, Stamp};
use tako_core::test_residue::ScratchDir;

#[path = "common/production_range.rs"]
mod production_range;

/// 1 つの窓の決まり
struct Window {
    /// リポジトリルートからの相対パス
    rel: &'static str,
    /// 何の窓か（名指しの文に出す）
    what: &'static str,
    /// 時刻を持つ欄の宣言（コードの眺めにこの字面が在ること = 時刻の型が `Stamp`）
    field: &'static str,
    /// 判定する関数と、その本文に要る字面（`Stamp` の口）
    judges: &'static [(&'static str, &'static str)],
    /// 本番の口が時刻を注入できる口へ `Stamp::now()` を渡していること（関数名・本文に要る字面）
    delegates: &'static [(&'static str, &'static str)],
}

const WINDOWS: &[Window] = &[
    Window {
        rel: "crates/tako-control/src/remote_auth.rs",
        what: "remote の操作セッションの区切り（FR-6.7）",
        field: "interact_sessions: HashMap<String, Stamp>,",
        judges: &[
            ("record_input_at", "self.idle_gap(last, &now)"),
            ("sweep_idle_sessions_at", "self.idle_gap(last, &now)"),
            ("idle_gap", "monotonic::gap(last, now, self.clock_legacy)"),
        ],
        delegates: &[
            (
                "record_input",
                "self.record_input_at(device_id, Stamp::now())",
            ),
            (
                "sweep_idle_sessions",
                "self.sweep_idle_sessions_at(Stamp::now())",
            ),
        ],
    },
    Window {
        rel: "crates/tako-control/src/remote.rs",
        what: "remote の WS の接続の通知の猶予",
        field: "last_disconnect: Option<tako_core::monotonic::Stamp>,",
        judges: &[("ws_connect_at", "now.gap_since(&t)")],
        delegates: &[
            (
                "ws_connect",
                "self.ws_connect_at(device_id, tako_core::monotonic::Stamp::now())",
            ),
            (
                "ws_disconnect",
                "self.ws_disconnect_at(device_id, tako_core::monotonic::Stamp::now())",
            ),
        ],
    },
    Window {
        rel: "crates/tako-core/src/paste_guard.rs",
        what: "貼り付けの確認の免除（ACK_TTL）",
        field: "entries: Vec<(u64, String, Stamp)>,",
        judges: &[
            ("note", "now.gap_since(at)"),
            ("covers", "now.gap_since(at)"),
            ("len", "now.gap_since(at)"),
        ],
        delegates: &[],
    },
];

/// 判定の本文に戻ってはいけない字面（スリープ中に進まない時計の差）
const FORBIDDEN: &[&str] = &[".elapsed()", "saturating_duration_since", "Instant"];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("リポジトリルート")
}

fn read_rel(rel: &str) -> String {
    std::fs::read_to_string(repo_root().join(rel)).unwrap_or_else(|e| panic!("{rel} を読める: {e}"))
}

/// バイト位置の行番号（1 始まり）
fn line_at(text: &str, offset: usize) -> usize {
    text[..offset.min(text.len())].matches('\n').count() + 1
}

/// `impl` の中の関数（インデント 4）の本文の範囲（`fn <name>(` から閉じ括弧の行まで）。
/// 探すのは `from`（時刻の欄の宣言 = その型の `impl` より前）から後ろだけ（`len` のような短い名前が
/// 別の型の `impl` に当たらない）。`rustfmt` が保証する形なので、閉じは `\n    }\n` で見つかる
fn fn_body(view: &str, name: &str, from: usize) -> Option<(usize, usize)> {
    let mut from = from;
    while let Some(rel) = view[from..].find(&format!("fn {name}(")) {
        let at = from + rel;
        from = at + 1;
        // 行頭がインデント 4（`    fn` / `    pub fn` / `    pub(crate) fn`）の宣言だけを取る
        let line_start = view[..at].rfind('\n').map_or(0, |i| i + 1);
        let head = &view[line_start..at];
        let indent = head.len() - head.trim_start_matches(' ').len();
        if indent != 4 {
            continue;
        }
        let end = view[at..].find("\n    }\n")? + at;
        return Some((at, end));
    }
    None
}

/// 1 つの窓を、本番コードのコードの眺めで検査して名指しの文を返す（空なら合格）
fn check(window: &Window, src: &str) -> Vec<String> {
    let production = production_range::production_with_floor(src, window.rel, 0.0);
    let view = production_range::code_view_of(&production);
    let mut found = Vec::new();
    let Some(field_at) = view.find(window.field) else {
        found.push(format!(
            "{}: {} の時刻の欄が `{}` ではない（`Instant` へ戻すとスリープ中の時間が抜ける）",
            window.rel, window.what, window.field
        ));
        return found;
    };
    for (name, needle) in window.judges.iter().chain(window.delegates) {
        let Some((start, end)) = fn_body(&view, name, field_at) else {
            found.push(format!(
                "{}: {} の判定 `fn {name}` が見つからない（改名したら番犬の表も直す）",
                window.rel, window.what
            ));
            continue;
        };
        let body = &view[start..end];
        if !body.contains(needle) {
            found.push(format!(
                "{}:{}: `fn {name}` が `{needle}` を通っていない（{}）",
                window.rel,
                line_at(&view, start),
                window.what
            ));
        }
        for bad in FORBIDDEN {
            if let Some(rel) = body.find(bad) {
                found.push(format!(
                    "{}:{}: `fn {name}` が `{bad}` で測っている（{} はスリープをまたいで測る = \
                     `tako_core::monotonic::Stamp::gap_since`。#3106）",
                    window.rel,
                    line_at(&view, start + rel),
                    window.what
                ));
            }
        }
    }
    found
}

#[test]
fn 人の時間の窓はstampで測る() {
    let mut found = Vec::new();
    for window in WINDOWS {
        found.extend(check(window, &read_rel(window.rel)));
    }
    assert!(
        found.is_empty(),
        "人が離れていた時間で決める窓が `Instant` だけで測る形に戻っている（#3106）:\n{}",
        found.join("\n")
    );
}

/// 原文の 1 か所を置き換える（字面が無ければ番犬の注入が古いので落とす）
fn inject(src: &str, from: &str, to: &str) -> String {
    assert_eq!(
        src.matches(from).count(),
        1,
        "注入の字面が原文にちょうど 1 つ無い: {from}"
    );
    src.replacen(from, to, 1)
}

#[test]
fn 修正前の形を名指しできる() {
    // remote_auth: 修正前の判定（`last.elapsed()`）と欄の型（`Instant`）
    let auth = &WINDOWS[0];
    let src = read_rel(auth.rel);
    let judged = inject(
        &src,
        "Some(last) => self.idle_gap(last, &now) >= self.idle_timeout,",
        "Some(last) => last.mono().elapsed() >= self.idle_timeout,",
    );
    let found = check(auth, &judged);
    assert!(
        found
            .iter()
            .any(|f| f.contains("`fn record_input_at` が `.elapsed()` で測っている")),
        "修正前の判定を名指さない: {found:?}"
    );
    assert!(
        found
            .iter()
            .all(|f| f.contains(auth.rel) && f.contains(':')),
        "{found:?}"
    );
    let swept = inject(
        &src,
        ".filter(|(_, last)| self.idle_gap(last, &now) >= timeout)",
        ".filter(|(_, last)| last.mono().elapsed() >= timeout)",
    );
    assert!(
        check(auth, &swept).iter().any(|f| f
            .contains("`fn sweep_idle_sessions_at` が `self.idle_gap(last, &now)` を通っていない")),
        "修正前の見回りを名指さない"
    );
    let typed = inject(
        &src,
        "interact_sessions: HashMap<String, Stamp>,",
        "interact_sessions: HashMap<String, Instant>,",
    );
    assert!(
        check(auth, &typed).iter().any(|f| f.contains("時刻の欄が")),
        "修正前の欄の型を名指さない"
    );

    // remote.rs: WS の猶予を `Instant` の elapsed で測る形
    let ws = &WINDOWS[1];
    let src = read_rel(ws.rel);
    let judged = inject(
        &src,
        ".is_some_and(|t| now.gap_since(&t) < WS_NOTIFY_GRACE);",
        ".is_some_and(|t| t.mono().elapsed() < WS_NOTIFY_GRACE);",
    );
    assert!(
        check(ws, &judged)
            .iter()
            .any(|f| f.contains("`fn ws_connect_at` が `.elapsed()` で測っている")),
        "修正前の WS の猶予を名指さない"
    );

    // paste_guard: 修正前の期限（`saturating_duration_since`）
    let acks = &WINDOWS[2];
    let src = read_rel(acks.rel);
    let judged = inject(
        &src,
        ".any(|(p, f, at)| *p == pane && f == fingerprint && now.gap_since(at) < ACK_TTL)",
        ".any(|(p, f, at)| *p == pane && f == fingerprint && now.mono().saturating_duration_since(at.mono()) < ACK_TTL)",
    );
    assert!(
        check(acks, &judged)
            .iter()
            .any(|f| f.contains("`fn covers` が `saturating_duration_since` で測っている")),
        "修正前の確認の免除を名指さない"
    );

    // 現行の原文は名指さない（上の注入が効いているのは字面の差だけ）
    for window in WINDOWS {
        assert!(check(window, &read_rel(window.rel)).is_empty());
    }
}

const MINUTE: Duration = Duration::from_secs(60);
const EIGHT_HOURS: Duration = Duration::from_secs(8 * 60 * 60);
const IDLE_TIMEOUT: Duration = Duration::from_secs(15 * 60);

#[test]
fn スリープをまたいだ入力はsessionを区切る() {
    let night = Stamp::now();
    let morning = Stamp::at(night.mono() + MINUTE, night.wall() + EIGHT_HOURS);
    // 経過の 1 実装: 修正後は壁時計の差・修正前の腕は起きていた時間だけ
    assert_eq!(monotonic::gap(&night, &morning, false), EIGHT_HOURS);
    assert_eq!(monotonic::gap(&night, &morning, true), MINUTE);
    // 壁時計の後退（差が負）では単調時計の差を下回らない
    let back = Stamp::at(
        night.mono() + MINUTE,
        SystemTime::now()
            .checked_sub(EIGHT_HOURS)
            .expect("壁時計は戻せる"),
    );
    assert_eq!(monotonic::gap(&night, &back, false), MINUTE);

    for (legacy, want) in [(false, true), (true, false)] {
        let dir = ScratchDir::new(&format!("issue3106-watchdog-{legacy}"));
        let mut reg = DeviceRegistry::open(&dir).expect("レジストリ");
        reg.set_idle_timeout(IDLE_TIMEOUT);
        reg.set_clock_legacy(legacy);
        assert!(reg.record_input_at("nWATCH", night), "前夜の初回は開始");
        assert_eq!(
            reg.record_input_at("nWATCH", morning),
            want,
            "legacy={legacy}: 朝の入力"
        );

        let mut reg = DeviceRegistry::open(&dir).expect("レジストリ");
        reg.set_idle_timeout(IDLE_TIMEOUT);
        reg.set_clock_legacy(legacy);
        assert!(reg.record_input_at("nWATCH", night));
        assert_eq!(
            reg.sweep_idle_sessions_at(morning).len(),
            usize::from(want),
            "legacy={legacy}: 朝の見回り"
        );
    }
}
