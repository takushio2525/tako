//! swap の判定を使用の量へ戻さない番犬（#3015）
//!
//! # なぜ要るか
//!
//! 順番待ち（#1994）と agent の起動待ち（#2413）は、swap の使用が警戒線（既定 2 GB）以上なら待たせていた。
//! macOS の swap はページを読み戻すまで減らないので、一度 2 GB を超えた機（12/05 の本番は swap 10 GB・
//! 空き 67%）では理由 `swap` が立ちっぱなしになり、最低限の前進が無い agent の起動は `tako queue start` の
//! 上書きまで永久に待った（7 日で swap の待ち 33 件・明けた 31 件中 29 件が上書き・最長 10975 秒）。
//! 設計書 §1.4 の「swap の増加で止める」に揃え、警戒線より上は**直近の窓の増加**で止める。
//!
//! # 何を縛るか
//!
//! 1. 純関数 `admit` / `admit_launches`: 高止まりで平らな機は待たない・短時間に増える機は `swap_growth` で待つ・
//!    A/B（`Limits::swap_growth_mb = None`）だけが量の判定（`swap`）
//! 2. 増加の数え方（`SwapTrend`）: 窓の中の最小から最後の観測までの差
//! 3. 上限の実効値を組む口: tako-control の順番待ちと起動待ちが `q::effective_limits` を直に呼ばず、
//!    A/B を当てる `crate::queue::effective_limits` の 1 か所を通る（直に呼ぶと A/B が片方だけ効く）
//! 4. 採取: 機全体を採る `refresh_machine` が推移を数えて `MachineStats::swap_growth` に載せる
//!    （載せないと本番は常に「推移なし = swap では止めない」になり、事故の形でも止まらない）
//!
//! 失敗の文言が逆戻りの名前（どの約束が崩れたか）を言う。

use std::path::PathBuf;

use tako_core::queue::{
    admit, admit_launches, effective_limits, AdmitInput, LimitSettings, Limits, MachineView,
    Priority, RunningJob, WaitReason, WaitingJob, AGENT_ESTIMATE_MB, DEFAULT_SWAP_GROWTH_MB,
};
use tako_core::resources::{Pressure, SwapTrend, SWAP_GROWTH_WINDOW_SECS};

const GIB: u64 = 1024;
const WINDOW_MS: u64 = SWAP_GROWTH_WINDOW_SECS * 1000;

fn limits() -> Limits {
    effective_limits(&LimitSettings::default(), Some(36 * GIB))
}

/// 2 秒ごとの観測の列から推移を組む
fn trend(samples: &[(u64, u64)]) -> SwapTrend {
    let mut t = SwapTrend::default();
    for &(at_ms, mb) in samples {
        t.observe(at_ms, mb, WINDOW_MS);
    }
    t
}

fn view(swap_mb: u64, t: &SwapTrend) -> MachineView {
    MachineView {
        total_mb: 36 * GIB,
        available_mb: Some(24_000),
        pressure: Some(Pressure::Normal),
        swap_used_mb: Some(swap_mb),
        swap_growth: t.growth(),
    }
}

fn agent(id: u64) -> WaitingJob {
    WaitingJob {
        id,
        estimate_mb: AGENT_ESTIMATE_MB,
        target_dir: None,
        priority: Priority::Normal,
        enqueued_at_ms: id,
        overtaken: 0,
    }
}

fn heavy_input<'a>(
    m: MachineView,
    l: Limits,
    run: &'a [RunningJob],
    wait: &'a [WaitingJob],
) -> AdmitInput<'a> {
    AdmitInput {
        machine: Some(m),
        limits: l,
        running: run,
        waiting: wait,
        unmanaged: 0,
        regathering: false,
        overtake: true,
        release_after_peak: true,
        min_progress: true,
    }
}

/// 高止まり（10 GB）を窓いっぱい平らに見た推移
fn plateau() -> SwapTrend {
    let samples: Vec<(u64, u64)> = (0..=60).map(|i| (i * 2000, 10 * GIB)).collect();
    trend(&samples)
}

#[test]
fn 高止まりで平らな機ではagentも重い処理も待たない() {
    let m = view(10 * GIB, &plateau());
    let a = admit_launches(Some(m), limits(), &[], &[agent(1), agent(2)]);
    assert_eq!(
        a.grants,
        vec![1, 2],
        "swap の使用の量（10 GB）で agent の起動を止めている = #3015 の逆戻り（macOS の swap は読み戻すまで \
         減らないので、上書きまで永久に待つ）: {a:?}"
    );
    let run = [RunningJob {
        id: 9,
        estimate_mb: 3 * GIB,
        used_mb: Some(3 * GIB),
        ..RunningJob::default()
    }];
    let wait = [WaitingJob {
        estimate_mb: 3 * GIB,
        ..agent(10)
    }];
    let a = admit(&heavy_input(m, limits(), &run, &wait));
    assert_eq!(
        a.grants,
        vec![10],
        "swap の使用の量で重い処理を 1 件ずつに絞っている = #3015 の逆戻り: {a:?}"
    );
}

#[test]
fn 短時間に増える機は増えた量と秒数を理由にして待つ() {
    // 40 秒ごとに 0 → 0 → 2.5 GB → 5.5 GB（起動の連打）
    let t = trend(&[(0, 0), (40_000, 0), (80_000, 2560), (120_000, 5632)]);
    let a = admit_launches(Some(view(5632, &t)), limits(), &[], &[agent(1)]);
    match &a.blocked {
        Some(WaitReason::SwapGrowth {
            used_mb: 5632,
            grew_mb: 5632,
            span_s: 80,
        }) => {}
        other => panic!(
            "短時間に swap が数 GB 増えた機で、増加を理由に待っていない = 事故の形を止める力が落ちた: {other:?}"
        ),
    }
    assert_eq!(
        a.blocked.as_ref().map(WaitReason::code),
        Some("swap_growth")
    );
}

#[test]
fn 量の判定はab_だけ() {
    let legacy = Limits {
        swap_growth_mb: None,
        ..limits()
    };
    let a = admit_launches(Some(view(10 * GIB, &plateau())), legacy, &[], &[agent(1)]);
    assert_eq!(
        a.blocked,
        Some(WaitReason::Swap { used_mb: 10 * GIB }),
        "A/B（TAKO_3015_LEGACY=1 = swap_growth_mb None）が修正前の量の判定に戻らない"
    );
    assert_eq!(
        limits().swap_growth_mb,
        Some(DEFAULT_SWAP_GROWTH_MB),
        "既定の上限が増加を問わない形になっている = #3015 の逆戻り"
    );
}

#[test]
fn 増加は窓の中の最小から数える() {
    // 減ってから増えた分（窓の端の値より低い所から 800 MB）
    let t = trend(&[(0, 9000), (2_000, 8000), (4_000, 8800)]);
    let g = t.growth().expect("観測がある");
    assert_eq!(
        (g.grew_mb, g.span_s),
        (800, 2),
        "増加を窓の端の値との差で数えている（減ってから増えた分を見落とす）: {g:?}"
    );
}

fn src(rel: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// コメントを除いた行（`//` より前）と行番号
fn code_lines(text: &str) -> Vec<(usize, &str)> {
    text.lines()
        .enumerate()
        .map(|(i, l)| (i + 1, l.split("//").next().unwrap_or("")))
        .collect()
}

#[test]
fn 上限の実効値はab_を当てる1か所を通る() {
    let mut bad = Vec::new();
    for rel in ["src/launch_gate.rs", "src/queue.rs"] {
        let text = src(rel);
        for (n, line) in code_lines(&text) {
            if line.contains("q::effective_limits(") {
                bad.push(format!("crates/tako-control/{rel}:{n}"));
            }
        }
    }
    // 1 か所（queue.rs の `pub fn effective_limits` の中）だけは呼ぶ
    let queue = src("src/queue.rs");
    let helper = queue.find("pub fn effective_limits(").expect(
        "crates/tako-control/src/queue.rs に `pub fn effective_limits` が無い（A/B を当てる口）",
    );
    let body = &queue[helper..];
    let end = body.find("\n}\n").expect("関数の終わり");
    let body = &body[..end];
    assert!(
        body.contains("q::effective_limits(") && body.contains("legacy_3015()"),
        "crates/tako-control/src/queue.rs の `effective_limits` が純関数を呼んで A/B（legacy_3015）を当てていない"
    );
    let helper_line = queue[..helper].lines().count() + 1;
    let helper_end = helper_line + body.lines().count();
    bad.retain(|at| {
        let Some(n) = at
            .strip_prefix("crates/tako-control/src/queue.rs:")
            .and_then(|n| n.parse::<usize>().ok())
        else {
            return true;
        };
        !(helper_line..=helper_end).contains(&n)
    });
    assert!(
        bad.is_empty(),
        "順番待ち / 起動待ちが上限の実効値を `q::effective_limits` から直に組んでいる（A/B の \
         TAKO_3015_LEGACY が片方だけ効く）。`crate::queue::effective_limits` を通すこと:\n{}",
        bad.join("\n")
    );
}

#[test]
fn 機全体の採取は推移を数えて載せる() {
    let text = src("src/resources.rs");
    let start = text
        .find("fn refresh_machine(")
        .expect("crates/tako-control/src/resources.rs に `fn refresh_machine` が無い");
    let body = &text[start..];
    let body = &body[..body.find("\n}\n").expect("関数の終わり")];
    assert!(
        body.contains(".observe(") && body.contains("swap_growth"),
        "crates/tako-control/src/resources.rs の `refresh_machine` が swap の推移を数えて `swap_growth` へ載せていない \
         = 本番は常に「推移なし」で、増えていても swap では止まらない（#3015）"
    );
}
