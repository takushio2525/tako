//! **#3018 の番犬**: `tako update`（status / check）を GUI のメインスレッドで待たない・更新確認の外部の待ちに上限を持つ・
//! `brew` / `gh` を素の名前で起こさない。
//!
//! ## なぜ縛るのか
//!
//! `Request::Update` の status は配布系統の判別（Caskroom の外の install なら `brew --version` と
//! `brew list --cask …`）を **2 回**（判別 + broken-brew の診断）走らせ、check は `gh auth token` と上限を設定していない
//! GitHub API の GET を待っていた。どちらも UI スレッドの同期の dispatch で答えていたので、その間 GUI の画面と
//! すべての IPC が止まった（本番の perf.log の `dispatch:Update` 581〜903ms。子にも HTTP にも上限が無いので、brew や
//! 回線が詰まればその分だけ固まる）。Update は ControlHost の実装（tako-app）で子を起こすので、#2956 の番犬
//! （tako-control / tako-core の呼び出しを辿る）には掛からない。
//!
//! ## 何を確かめるか（逆戻りは file:line を名指して落とす）
//!
//! 1. `prepare_offload` に `Request::Update` の腕があり、host の仕事（`update_status_job()` / `update_check_job(`）を
//!    `OffloadJob::UpdateStatus {` / `OffloadJob::UpdateCheck(` へ包む。A/B（`issue3018_legacy()`）の門を持つ
//! 2. その仕事は background から応答する: `run_reply` が両方を答え、`run_staged` は UI スレッドへの続きを作らない
//! 3. GUI の host（`impl SystemHost for TakoApp`）が `update_status_job` / `update_check_job` で仕事を渡す
//! 4. `update_checker.rs` の本番コードで `brew` / `gh` を素の名前で起こすのは A/B の腕（名前が `_legacy` で終わる関数）
//!    だけ。status / check の経路の関数（[`QUERY_PATH`]）は子を直に起こさず（`Command::new(` / `.output()` /
//!    `.status()` が無い）、brew / gh は PATH で引いた絶対パス（`update_cli(`）を上限つきの門番（`output_within(`）で待つ
//! 5. GitHub API の GET は上限（`timeout_global(`）を持つ
//! 6. status は判別を 1 回だけ行う: `update_status_json` の中の判別の呼び出しは 1 つで、判別をやり直す
//!    `diagnose_broken_brew()` は A/B の腕（`issue3018_legacy()` の直後）にだけ置く
//!
//! 実経路（眠ってから答える偽の brew / gh と答えない偽の GitHub API の隔離 GUI で、perf.log の
//! `メインスレッド専有: dispatch:Update` と並行した `tako list` の待ちを A/B で見る）は PR の本文と
//! `scripts/test-update-offload-3018.sh`。応答の同値（background と同期の腕）と A/B は dispatch.rs の単体テスト
//! `issue3018_*`、上限の打ち切りは update_checker.rs の単体テスト `issue3018_*`
//!
//! ## #3023: 適用系（apply / apply-zip / repair）
//!
//! 適用系は確認（`gh auth token` + GitHub API）・判別（brew の子 2 本）・適用の本体（配布物のダウンロードと展開・
//! `brew upgrade --cask` / `brew install --cask --force`）を UI スレッドで待っていた。ダウンロードと brew の間は画面と
//! すべての IPC が止まり、ダウンロードには上限が無かった。この節（[`scan_3023`]）が縛るもの:
//!
//! 7. `prepare_offload` に適用系の `Request::Update` の腕があり、host の仕事（`update_apply_job(`）を
//!    `OffloadJob::UpdateApply(` へ包む。A/B（`issue3023_legacy()`）の門を持つ
//! 8. `run_staged` が仕事を答え、UI スレッドの着地（Windows のインストーラーへの引き渡し）だけを
//!    `OffloadContinuation::UpdateHandOver(` で戻す。`finish_offload` はそれを host の `update_hand_over(` へ渡す
//! 9. GUI の host が `update_apply_job` で同期の腕と同じ本体（`update_checker::apply_job(`）を渡し、着地
//!    （`update_hand_over`）は `hand_over_to_installer(` を通る。同期の腕（`update_apply` / `update_apply_zip` /
//!    `update_repair`）も同じ本体を通る（適用の関数を直に呼ばない = 1 実装）
//! 10. zip の差し替え先は `app_install_path()` の 1 か所で決め、検証専用の上書き（`APP_INSTALL_PATH_OVERRIDE_ENV`）は
//!     門（`verification_env(` = `is_verification_process()`）の内側でだけ読む。定数 `APP_INSTALL_PATH` と
//!     `/Applications/tako.app` の字面を直に使うのは `app_install_path` だけ（本番の GUI では上書きが効かない）
//! 11. 配布物のダウンロードは接続の上限（`timeout_connect(`）と無通信の上限（`IdleCap`）を持ち、全体の時間
//!     （`timeout_global(` / `timeout_recv_body(`）では切らない（大きな配布物・遅い回線を切らない）
//! 12. repair は判別の打ち切りを確かめる（`detect_install_method_probed()`）。打ち切りを「修復は不要」に倒さず
//!     `RepairUnconfirmed` で断る
//!
//! 実経路は `scripts/test-update-apply-offload-3023.sh`、単体テストは dispatch.rs / update_checker.rs の `issue3023_*`

use std::path::{Path, PathBuf};

const DISPATCH: &str = "crates/tako-control/src/dispatch.rs";
const MAIN: &str = "crates/tako-app/src/main.rs";
const CHECKER: &str = "crates/tako-app/src/update_checker.rs";

/// status / check の経路の関数（子を直に起こさない・上限なしで待たない）
const QUERY_PATH: &[&str] = &[
    "update_status_json",
    "update_check_json",
    "detect_install_method_probed",
    "brew_answer",
    "gh_auth_token",
    "check_all_channels_probed",
    "fetch_channels",
];

/// 上限つきの門番で brew / gh を問い合わせる関数（`(関数, 問い合わせる名前)`）
const PROBES: &[(&str, &str)] = &[("brew_answer", "\"brew\""), ("gh_auth_token", "\"gh\"")];

/// 素の名前の起動（`Command::new("brew")` ほか）
const BARE_SPAWNS: &[&str] = &["Command::new(\"brew\")", "Command::new(\"gh\")"];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("リポジトリルート")
}

// 本番コードの範囲取りは 1 実装（#1420）。**切らずにテスト領域だけを潰す**ので行番号はずれない
#[path = "common/production_range.rs"]
mod production_range;

/// 本番コードだけの眺め（テスト領域とコメントを同じバイト数の空白へ潰す。文字列は残す）
fn code_of(src: &str, rel: &str) -> String {
    production_range::code_view::without_comments(&production_range::production(src, rel))
}

struct Sources {
    dispatch: String,
    main: String,
    checker: String,
}

fn sources() -> Sources {
    let read = |rel: &str| {
        let src = std::fs::read_to_string(repo_root().join(rel))
            .unwrap_or_else(|e| panic!("{rel} を読めない: {e}"));
        code_of(&src, rel)
    };
    Sources {
        dispatch: read(DISPATCH),
        main: read(MAIN),
        checker: read(CHECKER),
    }
}

/// バイト位置の行番号（1 始まり）
fn line_at(src: &str, at: usize) -> usize {
    src[..at.min(src.len())].matches('\n').count() + 1
}

/// `open` の位置から始まる `{` に対応する `}` の位置（文字列の中の括弧は数えない）
fn block_end(src: &str, open: usize) -> Option<usize> {
    let code = production_range::code_view_of(src);
    let bytes = code.as_bytes();
    let start = code[open..].find('{').map(|i| open + i)?;
    let mut depth = 0usize;
    for (i, b) in bytes.iter().enumerate().skip(start) {
        match b {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// `sig` で始まる関数（か impl）の範囲。見つからなければ `None`
fn span(src: &str, sig: &str) -> Option<(usize, usize)> {
    let at = src.find(sig)?;
    Some((at, block_end(src, at)?))
}

/// 名前が `name` の関数（`fn name(`）の範囲
fn fn_span(src: &str, name: &str) -> Option<(usize, usize)> {
    span(src, &format!("fn {name}("))
}

fn all_at(hay: &str, needle: &str) -> Vec<usize> {
    hay.match_indices(needle).map(|(i, _)| i).collect()
}

/// `body` の中の `needle`（`OffloadJob::…`）で始まる腕。腕は次の `OffloadJob::` まで
fn job_arm_of<'a>(body: &'a str, needle: &str) -> Option<(usize, &'a str)> {
    let at = body.find(needle)?;
    let rest = &body[at + 1..];
    let stop = rest.find("OffloadJob::").map_or(rest.len(), |i| i + 1);
    Some((at, &body[at..at + stop]))
}

/// 位置 `at` を囲む関数の名前（`fn 名前(` を手前へ辿る）
fn enclosing_fn(src: &str, at: usize) -> String {
    let mut name = String::from("(ファイル先頭)");
    for line in src[..at].lines() {
        if let Some(n) = tako_core::source_scan::fn_head_name(line) {
            name = n.to_string();
        }
    }
    name
}

/// 位置 `at` の呼び出しが行頭（字下げの後）から始まるか（`.status()` が鎖の 1 段として置かれている形）
fn line_starts_with_call(src: &str, at: usize) -> bool {
    let line_start = src[..at].rfind('\n').map_or(0, |i| i + 1);
    src[line_start..at].trim().is_empty()
}

/// 位置 `at` の行とその手前 `n` 行（A/B の門の `if …legacy() {` と、その間のコメント行を含む窓）
fn preceding_lines(src: &str, at: usize, n: usize) -> &str {
    let mut from = at;
    for _ in 0..=n {
        match src[..from].rfind('\n') {
            Some(i) => from = i,
            None => return &src[..at],
        }
    }
    &src[from..at]
}

fn scan(s: &Sources) -> Vec<String> {
    let mut out = Vec::new();

    // 1. prepare_offload の腕
    match span(&s.dispatch, "pub fn prepare_offload(") {
        None => out.push(format!(
            "{DISPATCH}:1 `prepare_offload` が無い（走査の空振り）"
        )),
        Some((start, end)) => {
            let body = &s.dispatch[start..end];
            // #3023 で適用系の `Request::Update` の腕も並ぶので、status / check の仕事を包む腕を探す
            // （どちらの仕事も無ければ、この腕は無い）
            let arm_at = all_at(body, "Request::Update {").into_iter().find(|at| {
                let rest = &body[at + 1..];
                let arm_end = rest.find("Request::").map_or(rest.len(), |i| i + 1);
                let arm = &body[*at..at + arm_end];
                arm.contains("update_status_job()") || arm.contains("update_check_job(")
            });
            match arm_at {
                None => out.push(format!(
                    "{DISPATCH}:{} `prepare_offload` に `Request::Update` の腕が無い。`tako update` の status / check を \
                     UI スレッドで待つ（#3018）。`host.update_status_job()` / `host.update_check_job(` を \
                     `OffloadJob::UpdateStatus` / `OffloadJob::UpdateCheck` へ",
                    line_at(&s.dispatch, start)
                )),
                Some(at) => {
                    let line = line_at(&s.dispatch, start + at);
                    let rest = &body[at + 1..];
                    let arm_end = rest.find("Request::").map_or(rest.len(), |i| i + 1);
                    let arm = &body[at..at + arm_end];
                    for (getter, job) in [
                        ("update_status_job()", "OffloadJob::UpdateStatus {"),
                        ("update_check_job(", "OffloadJob::UpdateCheck("),
                    ] {
                        if !arm.contains(getter) || !arm.contains(job) {
                            out.push(format!(
                                "{DISPATCH}:{line} `Request::Update` の腕が host の仕事（`{getter}`）を `{job}` へ包んでいない（#3018）"
                            ));
                        }
                    }
                    if !arm.contains("issue3018_legacy()") {
                        out.push(format!(
                            "{DISPATCH}:{line} `Request::Update` の腕に A/B の門（`issue3018_legacy()`）が無い（#3018）"
                        ));
                    }
                }
            }
        }
    }

    // 2. background から応答する（UI スレッドへ戻さない）
    match span(&s.dispatch, "fn run_reply(self)") {
        None => out.push(format!("{DISPATCH}:1 `run_reply` が無い（走査の空振り）")),
        Some((start, end)) => {
            let body = &s.dispatch[start..end];
            for needle in ["OffloadJob::UpdateStatus {", "OffloadJob::UpdateCheck("] {
                if !body.contains(needle) {
                    out.push(format!(
                        "{DISPATCH}:{} `run_reply` が `{needle}` を答えていない（background から応答する。#3018）",
                        line_at(&s.dispatch, start)
                    ));
                }
            }
            // status の応答は同期の腕と同じ関数で組む（`window_open` を足す 1 実装）
            if let Some((at, arm)) = job_arm_of(body, "OffloadJob::UpdateStatus {") {
                if !arm.contains("update_status_reply(") {
                    out.push(format!(
                        "{DISPATCH}:{} `run_reply` の `OffloadJob::UpdateStatus` が同期の腕と同じ `update_status_reply(` で\
                         組んでいない（応答の形が分かれる。#3018）",
                        line_at(&s.dispatch, start + at)
                    ));
                }
            }
        }
    }
    match span(&s.dispatch, "pub fn run_staged(self)") {
        None => out.push(format!("{DISPATCH}:1 `run_staged` が無い（走査の空振り）")),
        Some((start, end)) => {
            for needle in ["OffloadJob::UpdateStatus", "OffloadJob::UpdateCheck"] {
                for at in all_at(&s.dispatch[start..end], needle) {
                    out.push(format!(
                        "{DISPATCH}:{} `run_staged` が `{needle}` を UI スレッドへの続きへ回している\
                         （workspace に触らないので `run_reply` から応答する。#3018）",
                        line_at(&s.dispatch, start + at)
                    ));
                }
            }
        }
    }

    // 3. GUI の host が仕事を渡す
    match span(&s.main, "impl SystemHost for TakoApp {") {
        None => out.push(format!(
            "{MAIN}:1 `impl SystemHost for TakoApp` が無い（走査の空振り）"
        )),
        Some((start, end)) => {
            let body = &s.main[start..end];
            for (sig, shared) in [
                (
                    "fn update_status_job(",
                    "update_checker::update_status_json",
                ),
                ("fn update_check_job(", "update_checker::update_check_json"),
            ] {
                match span(body, sig) {
                    None => out.push(format!(
                        "{MAIN}:{} GUI の host が `{sig}` を渡していない（既定の `None` = 準備が同期の腕へ\
                         倒れ、UI スレッドで待つ。#3018）",
                        line_at(&s.main, start)
                    )),
                    Some((f_start, f_end)) => {
                        let f = &body[f_start..f_end];
                        if !f.contains("Some(") || f.contains("None") || !f.contains(shared) {
                            out.push(format!(
                                "{MAIN}:{} GUI の `{sig}` が同期の腕と同じ `{shared}` の仕事を渡していない\
                                 （`Some(Box::new(…))` で返す。#3018）",
                                line_at(&s.main, start + f_start)
                            ));
                        }
                    }
                }
            }
        }
    }

    // 4. brew / gh を素の名前で起こすのは A/B の腕だけ・status / check の経路は子を直に起こさない
    for needle in BARE_SPAWNS {
        for at in all_at(&s.checker, needle) {
            let func = enclosing_fn(&s.checker, at);
            if func.ends_with("_legacy") {
                continue;
            }
            out.push(format!(
                "{CHECKER}:{} `{needle}` を `{func}` で起こしている。GUI は長生きするので素の名前は PATH の空振りを\
                 繰り返す（#2513）。`update_cli(` で引いた絶対パスを上限つきの門番（`output_within(`）で待つ（#3018）。\
                 素の名前は A/B の腕（名前が `_legacy` で終わる関数）だけ",
                line_at(&s.checker, at)
            ));
        }
    }
    for name in QUERY_PATH {
        let Some((start, end)) = fn_span(&s.checker, name) else {
            out.push(format!(
                "{CHECKER}:1 status / check の経路の `fn {name}(` が無い（走査の空振り。改名したら QUERY_PATH も直す）"
            ));
            continue;
        };
        let body = &s.checker[start..end];
        for raw in ["Command::new(", ".output()", ".status()"] {
            for at in all_at(body, raw) {
                // `.status()` は子の待ちの鎖（行頭の `.status()`）だけを数える。`resp.status()`（HTTP の応答の
                // 状態コード）は子を待たない
                if raw == ".status()" && !line_starts_with_call(body, at) {
                    continue;
                }
                out.push(format!(
                    "{CHECKER}:{} status / check の経路の `{name}` が子を直に起こして待っている（`{raw}`）。\
                     上限が無いと brew / gh が詰まれば返らない（#3018）。門番 `output_within(` を通す",
                    line_at(&s.checker, start + at)
                ));
            }
        }
    }
    for (name, cli) in PROBES {
        let Some((start, end)) = fn_span(&s.checker, name) else {
            continue; // 無いことは上で名指し済み
        };
        let body = &s.checker[start..end];
        let line = line_at(&s.checker, start);
        if !body.contains(&format!("update_cli({cli})")) {
            out.push(format!(
                "{CHECKER}:{line} `{name}` が `update_cli({cli})`（PATH で引いた絶対パス = #2513）で起こしていない（#3018）"
            ));
        }
        if !body.contains("output_within(") {
            out.push(format!(
                "{CHECKER}:{line} `{name}` が上限つきの門番 `output_within(` で待っていない（#3018）"
            ));
        }
    }
    match fn_span(&s.checker, "update_cli") {
        None => out.push(format!("{CHECKER}:1 `fn update_cli(` が無い（#3018）")),
        Some((start, end)) => {
            if !s.checker[start..end].contains("find_in_process_path(") {
                out.push(format!(
                    "{CHECKER}:{} `update_cli` が `exe::find_in_process_path(` で引いていない（#2513 / #3018）",
                    line_at(&s.checker, start)
                ));
            }
        }
    }

    // 5. GitHub API の GET は上限を持つ
    if let Some((start, end)) = fn_span(&s.checker, "fetch_channels") {
        let body = &s.checker[start..end];
        if !body.contains("timeout_global(") {
            out.push(format!(
                "{CHECKER}:{} `fetch_channels` の GitHub API の GET に上限（`timeout_global(`）が無い。回線が詰まれば\
                 返らない（#3018）",
                line_at(&s.checker, start)
            ));
        }
    }

    // 6. status は判別を 1 回だけ行う
    if let Some((start, end)) = fn_span(&s.checker, "update_status_json") {
        let body = &s.checker[start..end];
        let detects = all_at(body, "detect_install_method");
        if detects.len() != 1 {
            out.push(format!(
                "{CHECKER}:{} `update_status_json` が配布系統の判別を {} 回呼んでいる（brew の子 2 本 × 回数。1 回の答えから\
                 broken-brew の診断を組む = `broken_brew_diagnosis(`。#3018）",
                line_at(&s.checker, start),
                detects.len()
            ));
        }
        for at in all_at(body, "diagnose_broken_brew()") {
            if !preceding_lines(body, at, 3).contains("issue3018_legacy()") {
                out.push(format!(
                    "{CHECKER}:{} `update_status_json` が判別をやり直す `diagnose_broken_brew()` を A/B の腕の外で\
                     呼んでいる（#3018。判別済みの答えから `broken_brew_diagnosis(` で組む）",
                    line_at(&s.checker, start + at)
                ));
            }
        }
    }
    out
}

/// 適用系の同期の腕（GUI の host）。本体は `update_checker::apply_job(` の 1 実装を通る
const APPLY_SYNC_ARMS: &[&str] = &[
    "fn update_apply(",
    "fn update_apply_zip(",
    "fn update_repair(",
];

/// 同期の腕が直に呼んではいけない適用の関数（呼べば background の仕事と実装が 2 本に分かれる）
const APPLY_DIRECT: &[&str] = &[
    "perform_update(",
    "perform_update_zip(",
    "repair_brew(",
    "update_target(",
];

/// zip の差し替え先の正本の字面（`app_install_path` の外で使えば検証の口を素通りして本物を書く）
const INSTALL_LITERALS: &[&str] = &["APP_INSTALL_PATH", "\"/Applications/tako.app"];

/// `body` の中の `sig` で始まる関数の範囲（`body` の中の位置）
fn fn_in(body: &str, sig: &str) -> Option<(usize, usize)> {
    span(body, sig)
}

/// #3023 の走査（適用系を UI スレッドで待たない・差し替え先の口の門・ダウンロードの上限・repair の打ち切り）
fn scan_3023(s: &Sources) -> Vec<String> {
    let mut out = Vec::new();

    // 7. prepare_offload の適用系の腕
    match span(&s.dispatch, "pub fn prepare_offload(") {
        None => out.push(format!(
            "{DISPATCH}:1 `prepare_offload` が無い（走査の空振り）"
        )),
        Some((start, end)) => {
            let body = &s.dispatch[start..end];
            let arm = all_at(body, "Request::Update {")
                .into_iter()
                .find_map(|at| {
                    let rest = &body[at + 1..];
                    let arm_end = rest.find("Request::").map_or(rest.len(), |i| i + 1);
                    let arm = &body[at..at + arm_end];
                    arm.contains("update_apply_job(").then_some((at, arm))
                });
            match arm {
                None => out.push(format!(
                    "{DISPATCH}:{} `prepare_offload` に適用系（apply / apply-zip / repair）の `Request::Update` の腕が\
                     無い。確認・判別・ダウンロード・brew を UI スレッドで待つ（#3023）。`host.update_apply_job(` を \
                     `OffloadJob::UpdateApply(` へ",
                    line_at(&s.dispatch, start)
                )),
                Some((at, arm)) => {
                    let line = line_at(&s.dispatch, start + at);
                    if !arm.contains("OffloadJob::UpdateApply(") {
                        out.push(format!(
                            "{DISPATCH}:{line} 適用系の `Request::Update` の腕が host の仕事を `OffloadJob::UpdateApply(` へ\
                             包んでいない（#3023）"
                        ));
                    }
                    if !arm.contains("issue3023_legacy()") {
                        out.push(format!(
                            "{DISPATCH}:{line} 適用系の `Request::Update` の腕に A/B の門（`issue3023_legacy()`）が無い（#3023）"
                        ));
                    }
                }
            }
        }
    }

    // 8. run_staged が答え、着地だけを UI スレッドへ戻す
    match span(&s.dispatch, "pub fn run_staged(self)") {
        None => out.push(format!("{DISPATCH}:1 `run_staged` が無い（走査の空振り）")),
        Some((start, end)) => {
            let body = &s.dispatch[start..end];
            match job_arm_of(body, "OffloadJob::UpdateApply(") {
                None => out.push(format!(
                    "{DISPATCH}:{} `run_staged` が `OffloadJob::UpdateApply(` を走らせていない（#3023）",
                    line_at(&s.dispatch, start)
                )),
                Some((at, arm)) => {
                    for needle in ["UpdateApplied::Done(", "OffloadContinuation::UpdateHandOver("] {
                        if !arm.contains(needle) {
                            out.push(format!(
                                "{DISPATCH}:{} `run_staged` の `OffloadJob::UpdateApply` に `{needle}` が無い\
                                 （済んだ適用は background から応答し、Windows のインストーラーへの引き渡しだけを \
                                 UI スレッドへ戻す。#3023）",
                                line_at(&s.dispatch, start + at)
                            ));
                        }
                    }
                }
            }
        }
    }
    match span(&s.dispatch, "pub fn finish_offload(") {
        None => out.push(format!(
            "{DISPATCH}:1 `finish_offload` が無い（走査の空振り）"
        )),
        Some((start, end)) => {
            let body = &s.dispatch[start..end];
            let at = body.find("OffloadContinuation::UpdateHandOver(");
            let lands = at.is_some_and(|at| {
                let rest = &body[at..];
                let stop = rest[1..]
                    .find("OffloadContinuation::")
                    .map_or(rest.len(), |i| i + 1);
                rest[..stop].contains("update_hand_over(")
            });
            if !lands {
                out.push(format!(
                    "{DISPATCH}:{} `finish_offload` が `OffloadContinuation::UpdateHandOver` を host の \
                     `update_hand_over(` へ渡していない（Windows のインストーラーへの引き渡しが UI で着地しない。#3023）",
                    line_at(&s.dispatch, start + at.unwrap_or(0))
                ));
            }
        }
    }

    // 9. GUI の host が仕事を渡し、同期の腕も同じ本体を通る
    match span(&s.main, "impl SystemHost for TakoApp {") {
        None => out.push(format!(
            "{MAIN}:1 `impl SystemHost for TakoApp` が無い（走査の空振り）"
        )),
        Some((start, end)) => {
            let body = &s.main[start..end];
            match fn_in(body, "fn update_apply_job(") {
                None => out.push(format!(
                    "{MAIN}:{} GUI の host が `fn update_apply_job(` を渡していない（既定の `None` = 準備が同期の腕へ\
                     倒れ、UI スレッドで適用を待つ。#3023）",
                    line_at(&s.main, start)
                )),
                Some((f_start, f_end)) => {
                    let f = &body[f_start..f_end];
                    if !f.contains("Some(")
                        || f.contains("None")
                        || !f.contains("update_checker::apply_job(")
                    {
                        out.push(format!(
                            "{MAIN}:{} GUI の `fn update_apply_job(` が同期の腕と同じ `update_checker::apply_job(` の\
                             仕事を渡していない（`Some(Box::new(…))` で返す。#3023）",
                            line_at(&s.main, start + f_start)
                        ));
                    }
                }
            }
            match fn_in(body, "fn update_hand_over(") {
                None => out.push(format!(
                    "{MAIN}:{} GUI の host が `fn update_hand_over(` を持たない（Windows のインストーラーへの引き渡しが\
                     着地しない。#3023）",
                    line_at(&s.main, start)
                )),
                Some((f_start, f_end)) => {
                    if !body[f_start..f_end].contains("hand_over_to_installer(") {
                        out.push(format!(
                            "{MAIN}:{} GUI の `fn update_hand_over(` が `hand_over_to_installer(` を通っていない\
                             （layout の保存と書き手の flush の後に起こす = #2610 の順。#3023）",
                            line_at(&s.main, start + f_start)
                        ));
                    }
                }
            }
            for sig in APPLY_SYNC_ARMS {
                let Some((f_start, f_end)) = fn_in(body, sig) else {
                    out.push(format!(
                        "{MAIN}:{} GUI の host に同期の腕 `{sig}` が無い（走査の空振り）",
                        line_at(&s.main, start)
                    ));
                    continue;
                };
                let f = &body[f_start..f_end];
                let line = line_at(&s.main, start + f_start);
                if !f.contains("update_checker::apply_job(") {
                    out.push(format!(
                        "{MAIN}:{line} 同期の腕 `{sig}` が background の仕事と同じ本体 `update_checker::apply_job(` を\
                         通っていない（応答と断りが 2 本に分かれる。#3023）"
                    ));
                }
                for direct in APPLY_DIRECT {
                    for at in all_at(f, direct) {
                        out.push(format!(
                            "{MAIN}:{} 同期の腕 `{sig}` が適用の関数 `{direct}` を直に呼んでいる（本体は \
                             `update_checker::apply_job(` の 1 実装。#3023）",
                            line_at(&s.main, start + f_start + at)
                        ));
                    }
                }
            }
        }
    }

    // 10. 差し替え先の口は門の内側でだけ読む・正本の字面は app_install_path だけ
    match fn_span(&s.checker, "verification_env") {
        None => out.push(format!(
            "{CHECKER}:1 `fn verification_env(` が無い（検証専用の上書きの門。#3018 / #3023）"
        )),
        Some((start, end)) => {
            if !s.checker[start..end].contains("is_verification_process()") {
                out.push(format!(
                    "{CHECKER}:{} `verification_env` が門（`is_verification_process()`）を見ていない。本番の GUI でも\
                     差し替え先・上限・宛先の上書きが効く（#3023）",
                    line_at(&s.checker, start)
                ));
            }
        }
    }
    let install_fn = fn_span(&s.checker, "app_install_path");
    match install_fn {
        None => out.push(format!(
            "{CHECKER}:1 `fn app_install_path(` が無い（zip の差し替え先の 1 か所。#3023）"
        )),
        Some((start, end)) => {
            if !s.checker[start..end].contains("verification_env(APP_INSTALL_PATH_OVERRIDE_ENV)") {
                out.push(format!(
                    "{CHECKER}:{} `app_install_path` が差し替え先の上書きを門 \
                     `verification_env(APP_INSTALL_PATH_OVERRIDE_ENV)` で読んでいない（#3023）",
                    line_at(&s.checker, start)
                ));
            }
        }
    }
    let inside_install_fn =
        |at: usize| install_fn.is_some_and(|(start, end)| (start..end).contains(&at));
    // 定義の行（`pub const APP_INSTALL_PATH: …` / `const APP_INSTALL_PATH_OVERRIDE_ENV: …`）は数えない
    let is_definition = |at: usize| {
        let line_start = s.checker[..at].rfind('\n').map_or(0, |i| i + 1);
        let line = s.checker[line_start..].trim_start();
        line.starts_with("pub const APP_INSTALL_PATH") || line.starts_with("const APP_INSTALL_PATH")
    };
    for needle in INSTALL_LITERALS {
        for at in all_at(&s.checker, needle) {
            if inside_install_fn(at) || is_definition(at) {
                continue;
            }
            let func = enclosing_fn(&s.checker, at);
            // `APP_INSTALL_PATH_OVERRIDE_ENV` は上書きの env の名前（別の識別子）
            if s.checker[at..].starts_with("APP_INSTALL_PATH_OVERRIDE_ENV") {
                // #3036: 断りの文（`text_in`）は次の一手として env の名前を言うだけ（読まない）
                if func == "text_in" {
                    continue;
                }
                out.push(format!(
                    "{CHECKER}:{} 差し替え先の上書き（`APP_INSTALL_PATH_OVERRIDE_ENV`）を `{func}` で読んでいる。\
                     上書きは `app_install_path` の門の内側でだけ読む（#3023）",
                    line_at(&s.checker, at)
                ));
                continue;
            }
            out.push(format!(
                "{CHECKER}:{} `{func}` が差し替え先の正本 `{needle}` を直に使っている。`app_install_path()` を通す\
                 （検証プロセスの差し替え先の口を素通りして本物の /Applications/tako.app を書く。#3023）",
                line_at(&s.checker, at)
            ));
        }
    }

    // 11. ダウンロードの上限（接続・無通信）を持ち、全体の時間で切らない
    match fn_span(&s.checker, "download_zip") {
        None => out.push(format!(
            "{CHECKER}:1 `fn download_zip(` が無い（配布物のダウンロードの上限の 1 か所。#3023）"
        )),
        Some((start, end)) => {
            let body = &s.checker[start..end];
            let line = line_at(&s.checker, start);
            for needle in ["timeout_connect(", "IdleCap"] {
                if !body.contains(needle) {
                    out.push(format!(
                        "{CHECKER}:{line} `download_zip` に `{needle}` が無い（接続と無通信の上限。止まった取得は\
                         返らない。#3023）"
                    ));
                }
            }
            for needle in ["timeout_global(", "timeout_recv_body("] {
                for at in all_at(body, needle) {
                    out.push(format!(
                        "{CHECKER}:{} `download_zip` が全体の時間（`{needle}`）で切っている。大きな配布物・遅い回線の\
                         取得を途中で切る（無通信の上限 `IdleCap` で止まった取得だけを切る。#3023）",
                        line_at(&s.checker, start + at)
                    ));
                }
            }
        }
    }
    match fn_span(&s.checker, "update_via_zip") {
        None => out.push(format!(
            "{CHECKER}:1 `fn update_via_zip(` が無い（走査の空振り）"
        )),
        Some((start, end)) => {
            if !s.checker[start..end].contains("download_zip(") {
                out.push(format!(
                    "{CHECKER}:{} `update_via_zip` が上限つきの `download_zip(` で取得していない（#3023）",
                    line_at(&s.checker, start)
                ));
            }
        }
    }

    // 12. repair は判別の打ち切りを「修復は不要」に倒さない
    match fn_span(&s.checker, "repair_brew_unlocked") {
        None => out.push(format!(
            "{CHECKER}:1 `fn repair_brew_unlocked(` が無い（repair の本体。#3023）"
        )),
        Some((start, end)) => {
            let body = &s.checker[start..end];
            if !body.contains("detect_install_method_probed()")
                || !body.contains("RepairUnconfirmed")
            {
                out.push(format!(
                    "{CHECKER}:{} repair が判別の打ち切りを確かめていない（`detect_install_method_probed()` と \
                     `RepairUnconfirmed`）。brew が答えないと「修復は不要」と断る（#3023）",
                    line_at(&s.checker, start)
                ));
            }
        }
    }
    out
}

#[test]
fn issue3023_適用系はメインスレッドで待たず差し替え先の口は門の内側() {
    let found = scan_3023(&sources());
    assert!(
        found.is_empty(),
        "#3023 の配線が欠けている（{} 件）:\n{}",
        found.len(),
        found.join("\n")
    );
}

#[test]
fn issue3023_走査が空振りしていない() {
    let s = sources();
    // 差し替え先の正本の字面が app_install_path の中に実際に見えている（0 件なら 10 の走査が無意味に緑になる）
    let (start, end) = fn_span(&s.checker, "app_install_path")
        .unwrap_or_else(|| panic!("{CHECKER} の `fn app_install_path(` が見えない"));
    let body = &s.checker[start..end];
    assert!(
        body.contains("APP_INSTALL_PATH"),
        "app_install_path が正本を返していない"
    );
    assert!(
        all_at(&s.checker, "APP_INSTALL_PATH").len() >= 3,
        "{CHECKER} の `APP_INSTALL_PATH` の出現が少なすぎる（定義 + app_install_path の中）"
    );
    // 同期の腕・仕事・着地が実在する
    let (m_start, m_end) = span(&s.main, "impl SystemHost for TakoApp {").expect("impl SystemHost");
    let host = &s.main[m_start..m_end];
    for sig in APPLY_SYNC_ARMS
        .iter()
        .copied()
        .chain(["fn update_apply_job(", "fn update_hand_over("])
    {
        let (f_start, f_end) = fn_in(host, sig)
            .unwrap_or_else(|| panic!("{MAIN} の GUI の host に `{sig}` が見えない"));
        assert!(f_end > f_start + 20, "{MAIN} の `{sig}` の本体が空");
    }
}

#[test]
fn issue3023_注入_適用系の準備の腕を外すと名指す() {
    let s = sources();
    let base = &s.dispatch;
    let (start, _) = span(base, "pub fn prepare_offload(").unwrap();
    let dispatch = inject(
        base,
        "host.update_apply_job(",
        "host.update_apply_gone(",
        "適用系の準備の腕を外す",
    );
    let found = scan_3023(&Sources {
        dispatch,
        ..sources()
    });
    assert_named(
        &found,
        &format!("{DISPATCH}:{}", line_at(base, start)),
        "適用系の準備の腕を外す",
    );
}

#[test]
fn issue3023_注入_適用系のab門を外すと名指す() {
    let s = sources();
    let dispatch = inject(
        &s.dispatch,
        "            if !issue3023_legacy()",
        "            if true",
        "適用系の A/B の門を外す",
    );
    let (start, end) = span(&dispatch, "pub fn prepare_offload(").unwrap();
    let body = &dispatch[start..end];
    let at = all_at(body, "Request::Update {")
        .into_iter()
        .find(|at| {
            body[*at..].starts_with("Request::Update { action, channel }\n            if true")
        })
        .expect("注入した腕");
    let line = line_at(&dispatch, start + at);
    let found = scan_3023(&Sources {
        dispatch,
        ..sources()
    });
    assert_named(
        &found,
        &format!("{DISPATCH}:{line}"),
        "適用系の A/B の門を外す",
    );
}

#[test]
fn issue3023_注入_着地をuiへ戻さないと名指す() {
    let s = sources();
    let dispatch = inject(
        &s.dispatch,
        "OffloadOutcome::OnUi(OffloadContinuation::UpdateHandOver(",
        "OffloadOutcome::OnUi(OffloadContinuation::UpdateGone(",
        "着地を UI へ戻さない",
    );
    let (start, end) = span(&dispatch, "pub fn run_staged(self)").unwrap();
    let at = dispatch[start..end]
        .find("OffloadJob::UpdateApply(")
        .unwrap();
    let line = line_at(&dispatch, start + at);
    let found = scan_3023(&Sources {
        dispatch,
        ..sources()
    });
    assert_named(
        &found,
        &format!("{DISPATCH}:{line}"),
        "着地を UI へ戻さない",
    );
}

#[test]
fn issue3023_注入_guiのhostが仕事を渡さないと名指す() {
    let s = sources();
    let (start, end) = span(&s.main, "impl SystemHost for TakoApp {").unwrap();
    let (f_start, f_end) = fn_in(&s.main[start..end], "fn update_apply_job(").unwrap();
    let f = &s.main[start + f_start..start + f_end];
    let line = line_at(&s.main, start + f_start);
    let main = s.main.replacen(
        f,
        "fn update_apply_job(&self) -> Option<()> {\n        None\n    }",
        1,
    );
    let found = scan_3023(&Sources { main, ..sources() });
    assert_named(&found, &format!("{MAIN}:{line}"), "適用の仕事を渡さない");
}

#[test]
fn issue3023_注入_同期の腕が適用を直に呼ぶと名指す() {
    let s = sources();
    let (start, end) = span(&s.main, "impl SystemHost for TakoApp {").unwrap();
    let (f_start, _) = fn_in(&s.main[start..end], "fn update_apply_zip(").unwrap();
    let head = start + f_start;
    let open = head + s.main[head..].find('{').unwrap() + 1;
    let mut main = s.main.clone();
    main.insert_str(
        open,
        "\n        let _ = update_checker::perform_update_zip(&info);",
    );
    let line = line_of(&main, "let _ = update_checker::perform_update_zip(&info);");
    let found = scan_3023(&Sources { main, ..sources() });
    assert_named(
        &found,
        &format!("{MAIN}:{line}"),
        "同期の腕が適用を直に呼ぶ",
    );
}

#[test]
fn issue3023_注入_差し替え先の上書きを門の外で読むと名指す() {
    let s = sources();
    let checker = inject(
        &s.checker,
        "verification_env(APP_INSTALL_PATH_OVERRIDE_ENV)",
        "std::env::var(APP_INSTALL_PATH_OVERRIDE_ENV).ok()",
        "差し替え先の上書きを門の外で読む",
    );
    let (start, _) = fn_span(&checker, "app_install_path").unwrap();
    let line = line_at(&checker, start);
    let found = scan_3023(&Sources {
        checker,
        ..sources()
    });
    assert_named(
        &found,
        &format!("{CHECKER}:{line}"),
        "差し替え先の上書きを門の外で読む",
    );
}

#[test]
fn issue3023_注入_差し替え先を定数で直に書くと名指す() {
    let s = sources();
    // #3036: 差し替え先は門（`gated_bundle_dest`）が `app_install_path()` から引いて返す
    let (start, end) = fn_span(&s.checker, "gated_bundle_dest").unwrap();
    let body = &s.checker[start..end];
    let from = "let dest = app_install_path();";
    assert!(
        body.contains(from),
        "注入の当て先が gated_bundle_dest の中に無い"
    );
    let checker = inject(
        &s.checker,
        from,
        "let dest = Path::new(APP_INSTALL_PATH).to_path_buf();",
        "差し替え先を定数で直に書く",
    );
    let line = line_of(
        &checker,
        "let dest = Path::new(APP_INSTALL_PATH).to_path_buf();",
    );
    let found = scan_3023(&Sources {
        checker,
        ..sources()
    });
    assert_named(
        &found,
        &format!("{CHECKER}:{line}"),
        "差し替え先を定数で直に書く",
    );
}

#[test]
fn issue3023_注入_ダウンロードを全体の時間で切ると名指す() {
    let s = sources();
    let checker = inject(
        &s.checker,
        ".timeout_connect(Some(limits.connect))",
        ".timeout_connect(Some(limits.connect))\n        .timeout_global(Some(limits.connect))",
        "ダウンロードを全体の時間で切る",
    );
    let line = line_of(&checker, ".timeout_global(Some(limits.connect))");
    let found = scan_3023(&Sources {
        checker,
        ..sources()
    });
    assert_named(
        &found,
        &format!("{CHECKER}:{line}"),
        "ダウンロードを全体の時間で切る",
    );
}

#[test]
fn issue3023_注入_repairが打ち切りを修復不要に倒すと名指す() {
    let s = sources();
    let (start, _) = fn_span(&s.checker, "repair_brew_unlocked").unwrap();
    let checker = inject(
        &s.checker,
        "let probed = detect_install_method_probed();",
        "let probed = InstallMethodProbe { method: detect_install_method_full(), timeout: None };",
        "repair が打ち切りを確かめない",
    );
    let line = line_at(&checker, start);
    let found = scan_3023(&Sources {
        checker,
        ..sources()
    });
    assert_named(
        &found,
        &format!("{CHECKER}:{line}"),
        "repair が打ち切りを確かめない",
    );
}

#[test]
fn issue3018_tako_updateはメインスレッドで待たず外部の待ちに上限を持つ() {
    let found = scan(&sources());
    assert!(
        found.is_empty(),
        "#3018 の配線が欠けている（{} 件）:\n{}",
        found.len(),
        found.join("\n")
    );
}

#[test]
fn issue3018_走査が空振りしていない() {
    let s = sources();
    // 素の名前の起動が A/B の腕に実際に見えている（0 件なら 4 の走査が無意味に緑になる）
    for needle in BARE_SPAWNS {
        let hits = all_at(&s.checker, needle);
        assert!(!hits.is_empty(), "{CHECKER} の `{needle}` が見えない");
        for at in hits {
            assert!(
                enclosing_fn(&s.checker, at).ends_with("_legacy"),
                "{CHECKER}:{} の `{needle}` を囲む関数が読めていない",
                line_at(&s.checker, at)
            );
        }
    }
    // 経路の関数が実在し、空でない
    for name in QUERY_PATH {
        let (start, end) = fn_span(&s.checker, name)
            .unwrap_or_else(|| panic!("{CHECKER} の `fn {name}(` が見えない"));
        assert!(end > start + 20, "{CHECKER} の `fn {name}(` の本体が空");
    }
}

/// 注入を当てる（`from` が無ければ注入そのものが空振り = 落とす）
fn inject(base: &str, from: &str, to: &str, what: &str) -> String {
    assert!(base.contains(from), "注入「{what}」の当て先が無い: {from}");
    base.replacen(from, to, 1)
}

/// 注入した源の行番号（`needle` の最初の出現）
fn line_of(src: &str, needle: &str) -> usize {
    line_at(src, src.find(needle).expect("注入した箇所がある"))
}

fn assert_named(found: &[String], want: &str, what: &str) {
    assert!(
        found.iter().any(|f| f.starts_with(want)),
        "注入「{what}」を名指しできていない（期待 {want}）: {found:#?}"
    );
}

#[test]
fn issue3018_注入_準備の腕を外すと名指す() {
    let s = sources();
    let base = &s.dispatch;
    let (start, _) = span(base, "pub fn prepare_offload(").unwrap();
    let dispatch = inject(
        base,
        "Request::Update { action, channel }\n            if !issue3018_legacy()",
        "Request::UpdateGone { action, channel }\n            if !issue3018_legacy()",
        "準備の腕を外す",
    );
    let found = scan(&Sources {
        dispatch,
        ..sources()
    });
    assert_named(
        &found,
        &format!("{DISPATCH}:{}", line_at(base, start)),
        "準備の腕を外す",
    );
}

#[test]
fn issue3018_注入_ab門を外すと名指す() {
    let s = sources();
    let dispatch = inject(
        &s.dispatch,
        "            if !issue3018_legacy()\n                && matches!",
        "            if true\n                && matches!",
        "A/B の門を外す",
    );
    let line = line_of(
        &dispatch,
        "Request::Update { action, channel }\n            if true",
    );
    let found = scan(&Sources {
        dispatch,
        ..sources()
    });
    assert_named(&found, &format!("{DISPATCH}:{line}"), "A/B の門を外す");
}

#[test]
fn issue3018_注入_guiのhostが仕事を渡さないと名指す() {
    let s = sources();
    let main = inject(
        &s.main,
        "Some(Box::new(update_checker::update_status_json))",
        "None",
        "status の仕事を渡さない",
    );
    let (start, _) = span(&main, "impl SystemHost for TakoApp {").unwrap();
    let (f_start, _) = span(&main[start..], "fn update_status_job(").unwrap();
    let line = line_at(&main, start + f_start);
    let found = scan(&Sources { main, ..sources() });
    assert_named(&found, &format!("{MAIN}:{line}"), "status の仕事を渡さない");
}

#[test]
fn issue3018_注入_brewを素の名前で上限なしに戻すと名指す() {
    let s = sources();
    let (start, end) = fn_span(&s.checker, "brew_answer").unwrap();
    let body = &s.checker[start..end];
    let from = "    let Some(program) = update_cli(\"brew\") else {\n        return BrewAnswer::No;\n    };";
    assert!(body.contains(from), "注入の当て先が brew_answer の中に無い");
    let checker = inject(
        &s.checker,
        from,
        "    let _ = std::process::Command::new(\"brew\").args(args).status();\n    let program = String::new();",
        "brew を素の名前・上限なしで起こす",
    );
    let line = line_of(
        &checker,
        "    let _ = std::process::Command::new(\"brew\").args(args).status();",
    );
    let found = scan(&Sources {
        checker,
        ..sources()
    });
    assert_named(
        &found,
        &format!("{CHECKER}:{line}"),
        "brew を素の名前・上限なしで起こす",
    );
}

#[test]
fn issue3018_注入_github_apiの上限を外すと名指す() {
    let s = sources();
    let checker = inject(
        &s.checker,
        "config = config.timeout_global(Some(budget));",
        "config = config.http_status_as_error(false);",
        "GitHub API の上限を外す",
    );
    let (start, _) = fn_span(&checker, "fetch_channels").unwrap();
    let line = line_at(&checker, start);
    let found = scan(&Sources {
        checker,
        ..sources()
    });
    assert_named(
        &found,
        &format!("{CHECKER}:{line}"),
        "GitHub API の上限を外す",
    );
}

#[test]
fn issue3018_注入_statusで判別をやり直すと名指す() {
    let s = sources();
    let checker = inject(
        &s.checker,
        "        broken_brew_diagnosis(method)\n",
        "        diagnose_broken_brew()\n",
        "status で判別をやり直す",
    );
    let (start, end) = fn_span(&checker, "update_status_json").unwrap();
    let body = &checker[start..end];
    // 2 つ目の `diagnose_broken_brew()`（A/B の腕の外 = 注入したほう）
    let at = all_at(body, "diagnose_broken_brew()")[1];
    let line = line_at(&checker, start + at);
    let found = scan(&Sources {
        checker,
        ..sources()
    });
    assert_named(
        &found,
        &format!("{CHECKER}:{line}"),
        "status で判別をやり直す",
    );
}
