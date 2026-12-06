//! **#3027 の番犬**: 器のペインへの CLI / MCP のスクロール（`tako scroll` / MCP `tako_scroll_pane`）が、器への
//! 問い合わせ（スクロール実体の解決と `history_state`）を GUI のメインスレッドで待たない・解決の `list-panes` に上限を持つ。
//!
//! ## なぜ縛るのか
//!
//! `Request::Scroll` の同期の腕は `host.backend_scroll_view(` を呼び、GUI の host（tako-app）がその中で
//! `tako_core::scroll::resolve_target`（`tmux_backend::pane_facts` の `list-panes` = **上限なしの `.output()`**、
//! `tmux::list_sessions` × 2）と `scroll_mirror::history_state`（上限 5 秒）を UI スレッドで待っていた。
//! 器が詰まると画面とすべての IPC が止まった（隔離 GUI と注入で `dispatch:Scroll` 5063ms、`list-panes` を止めると
//! 包みを落とすまで返らない）。経路の先は ControlHost の実装（tako-app）にあるので、#2956 の番犬
//! （tako-control / tako-core の呼び出しを辿る）にも #1984 の `UI_PATHS`（dispatch.rs の窓）にも掛からなかった
//! （#3018 と同じ死角）。GUI のホイール / スクロールバーは同じ問い合わせをもともと `background_executor()` で回している。
//!
//! ## 何を確かめるか（逆戻りは file:line を名指して落とす）
//!
//! 1. `prepare_offload` に `Request::Scroll` の腕があり、A/B の門（`issue3027_legacy()`）を持ち、準備の段
//!    （`mirror_scroll_prepare(`）へ渡す。準備の段は host の `backend_scroll_prepare(` を `OffloadJob::MirrorScroll(` へ
//!    包み、同期の口（`backend_scroll_view(`）を呼ばない
//! 2. `run_staged` が `OffloadJob::MirrorScroll` を background で走らせて UI スレッドの着地
//!    （`OffloadContinuation::MirrorScroll`）へ戻し、着地（`mirror_scroll_land`）は host の `backend_scroll_land(` で当てる
//! 3. GUI の host（`impl TmuxHost for TakoApp`）が `backend_scroll_prepare` / `backend_scroll_land` を渡す（既定の
//!    `None` = 同期の腕へ倒れる形に戻さない）
//! 4. tako-app の UI スレッドの段（[`APP_UI_FNS`]）が器の口（[`LEAVES`]）を直に呼ばない。器へ聞く本体
//!    （`mirror_scroll_query`）は準備の段の中では background へ渡す仕事（`Box::new(move ||`）の中にだけ置く
//! 5. `tmux_backend::pane_facts` の `list-panes` は上限つきの `run_tmux(` を通る。上限なしの `.output()` は
//!    A/B の腕（`pane_facts_legacy`）だけ
//!
//! 実経路（器ありの隔離 GUI で `TAKO_TMUX_BIN` の包みが `history_state` / `list-panes` を止め、perf.log の
//! `メインスレッド専有: dispatch:Scroll` と並行した `tako list` の待ちを、修正前の木・A/B と並べて見る）は PR の本文と
//! `scripts/test-scroll-offload-3027.sh`。応答の同値と A/B は dispatch.rs の単体テスト `issue3027_*`、受付順の当て方は
//! `crates/tako-app/src/scroll_ipc.rs` の単体テスト `issue3027_*`

use std::path::{Path, PathBuf};

const DISPATCH: &str = "crates/tako-control/src/dispatch.rs";
const MAIN: &str = "crates/tako-app/src/main.rs";
const SCROLL_IPC: &str = "crates/tako-app/src/scroll_ipc.rs";
const TMUX_BACKEND: &str = "crates/tako-core/src/tmux_backend.rs";

/// 器へ問い合わせる口（右は名指しの理由）
const LEAVES: &[(&str, &str)] = &[
    (
        "resolve_target(",
        "スクロール実体の解決（`list-panes` + `list-sessions` × 2）",
    ),
    ("history_state(", "`display-message`（上限 5 秒）"),
    ("pane_facts(", "`list-panes`"),
    ("pane_tty(", "`list-panes`"),
    ("list_sessions(", "`list-sessions`"),
    ("run_tmux(", "器の子プロセス"),
    ("Command::new(", "子プロセスを起こす"),
    (".output()", "子プロセスを上限なしで待つ"),
];

/// tako-app の UI スレッドで走る段（`(ファイル, 窓の頭)`）
const APP_UI_FNS: &[(&str, &str)] = &[
    (MAIN, "fn backend_scroll_view("),
    (MAIN, "fn backend_scroll_prepare("),
    (MAIN, "fn backend_scroll_land("),
    (SCROLL_IPC, "fn mirror_scroll_prepare_ipc("),
    (SCROLL_IPC, "fn mirror_scroll_land_ipc("),
    (SCROLL_IPC, "fn land_ipc_scroll("),
    (SCROLL_IPC, "fn apply_ipc_probe("),
    (SCROLL_IPC, "fn apply_ipc_scroll("),
];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("リポジトリルート")
}

// 本番コードの範囲取りは 1 実装（#1420）。**切らずにテスト領域だけを潰す**ので行番号はずれない
#[path = "common/production_range.rs"]
mod production_range;

/// 本番コードだけの眺め（テスト領域とコメントを同じバイト数の空白へ潰す。文字列は残す）。
/// tmux_backend.rs はテストが本番より厚いので下限を下げて読む（#2484 / #2741 の番犬と同じ扱い）
fn code_of(src: &str, rel: &str) -> String {
    let floor = if rel == TMUX_BACKEND {
        0.20
    } else {
        production_range::MIN_COVERAGE
    };
    production_range::code_view::without_comments(&production_range::production_with_floor(
        src, rel, floor,
    ))
}

#[derive(Clone)]
struct Sources {
    dispatch: String,
    main: String,
    scroll_ipc: String,
    tmux_backend: String,
}

impl Sources {
    fn of(&self, rel: &str) -> &str {
        match rel {
            DISPATCH => &self.dispatch,
            MAIN => &self.main,
            SCROLL_IPC => &self.scroll_ipc,
            TMUX_BACKEND => &self.tmux_backend,
            other => panic!("知らないファイル: {other}"),
        }
    }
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
        scroll_ipc: read(SCROLL_IPC),
        tmux_backend: read(TMUX_BACKEND),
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

fn all_at(hay: &str, needle: &str) -> Vec<usize> {
    hay.match_indices(needle).map(|(i, _)| i).collect()
}

/// 位置 `at` の行
fn line_of_at(src: &str, at: usize) -> &str {
    let start = src[..at].rfind('\n').map_or(0, |i| i + 1);
    let end = src[at..].find('\n').map_or(src.len(), |i| at + i);
    &src[start..end]
}

/// `body` の中の `needle` で始まる腕（次の `Request::` / `OffloadJob::` / `OffloadContinuation::` まで）
fn arm_of<'a>(body: &'a str, needle: &str, next: &str) -> Option<(usize, &'a str)> {
    let at = body.find(needle)?;
    let rest = &body[at + 1..];
    let stop = rest.find(next).map_or(rest.len(), |i| i + 1);
    Some((at, &body[at..at + stop]))
}

fn scan(s: &Sources) -> Vec<String> {
    let mut out = Vec::new();

    // 1. prepare_offload の腕と準備の段
    match span(&s.dispatch, "pub fn prepare_offload(") {
        None => out.push(format!(
            "{DISPATCH}:1 `prepare_offload` が無い（走査の空振り）"
        )),
        Some((start, end)) => {
            let body = &s.dispatch[start..end];
            match arm_of(body, "Request::Scroll {", "Request::") {
                None => out.push(format!(
                    "{DISPATCH}:{} `prepare_offload` に `Request::Scroll` の腕が無い。器のペインのスクロールが \
                     解決と `history_state` を UI スレッドで待つ（#3027）。`mirror_scroll_prepare(` へ渡す",
                    line_at(&s.dispatch, start)
                )),
                Some((at, arm)) => {
                    let line = line_at(&s.dispatch, start + at);
                    if !arm.contains("issue3027_legacy()") {
                        out.push(format!(
                            "{DISPATCH}:{line} `Request::Scroll` の腕に A/B の門（`issue3027_legacy()`）が無い（#3027）"
                        ));
                    }
                    if !arm.contains("mirror_scroll_prepare(") {
                        out.push(format!(
                            "{DISPATCH}:{line} `Request::Scroll` の腕が準備の段（`mirror_scroll_prepare(`）へ渡していない（#3027）"
                        ));
                    }
                }
            }
        }
    }
    match span(&s.dispatch, "fn mirror_scroll_prepare(") {
        None => out.push(format!(
            "{DISPATCH}:1 準備の段 `fn mirror_scroll_prepare(` が無い（#3027）"
        )),
        Some((start, end)) => {
            let body = &s.dispatch[start..end];
            let line = line_at(&s.dispatch, start);
            if !body.contains("backend_scroll_prepare(")
                || !body.contains("OffloadJob::MirrorScroll(")
            {
                out.push(format!(
                    "{DISPATCH}:{line} `mirror_scroll_prepare` が host の `backend_scroll_prepare(` を \
                     `OffloadJob::MirrorScroll(` へ包んでいない（#3027）"
                ));
            }
            for at in all_at(body, "backend_scroll_view(") {
                out.push(format!(
                    "{DISPATCH}:{} 準備の段（UI スレッド）が同期の口 `backend_scroll_view(` を呼んでいる = 器を UI スレッドで\
                     待つ（#3027）",
                    line_at(&s.dispatch, start + at)
                ));
            }
        }
    }

    // 2. background で走らせて UI スレッドの着地へ戻す
    match span(&s.dispatch, "pub fn run_staged(self)") {
        None => out.push(format!("{DISPATCH}:1 `run_staged` が無い（走査の空振り）")),
        Some((start, end)) => {
            let body = &s.dispatch[start..end];
            match arm_of(body, "OffloadJob::MirrorScroll(", "OffloadJob::") {
                None => out.push(format!(
                    "{DISPATCH}:{} `run_staged` に `OffloadJob::MirrorScroll` の腕が無い（`run_reply` へ落ちると位置を\
                     当てずに断る。#3027）",
                    line_at(&s.dispatch, start)
                )),
                Some((at, arm)) => {
                    if !arm.contains("OffloadContinuation::MirrorScroll(") || !arm.contains(".run()") {
                        out.push(format!(
                            "{DISPATCH}:{} `run_staged` の `OffloadJob::MirrorScroll` が問い合わせ（`.run()`）の後に\
                             UI スレッドの着地（`OffloadContinuation::MirrorScroll(`）へ戻していない（#3027）",
                            line_at(&s.dispatch, start + at)
                        ));
                    }
                }
            }
        }
    }
    match span(&s.dispatch, "fn mirror_scroll_land(") {
        None => out.push(format!(
            "{DISPATCH}:1 着地 `fn mirror_scroll_land(` が無い（#3027）"
        )),
        Some((start, end)) => {
            let body = &s.dispatch[start..end];
            if !body.contains("backend_scroll_land(") {
                out.push(format!(
                    "{DISPATCH}:{} 着地が host の `backend_scroll_land(` で当てていない（#3027）",
                    line_at(&s.dispatch, start)
                ));
            }
        }
    }
    match span(&s.dispatch, "pub fn finish_offload(") {
        None => out.push(format!(
            "{DISPATCH}:1 `finish_offload` が無い（走査の空振り）"
        )),
        Some((start, end)) => {
            let body = &s.dispatch[start..end];
            if !body.contains("OffloadContinuation::MirrorScroll(")
                || !body.contains("mirror_scroll_land(")
            {
                out.push(format!(
                    "{DISPATCH}:{} `finish_offload` が `OffloadContinuation::MirrorScroll` を `mirror_scroll_land(` で\
                     着地させていない（#3027）",
                    line_at(&s.dispatch, start)
                ));
            }
        }
    }

    // 3. GUI の host が段を渡す
    match span(&s.main, "impl TmuxHost for TakoApp {") {
        None => out.push(format!(
            "{MAIN}:1 `impl TmuxHost for TakoApp` が無い（走査の空振り）"
        )),
        Some((start, end)) => {
            let body = &s.main[start..end];
            for (sig, shared) in [
                ("fn backend_scroll_prepare(", "mirror_scroll_prepare_ipc("),
                ("fn backend_scroll_land(", "mirror_scroll_land_ipc("),
                ("fn backend_scroll_view(", "mirror_scroll_now("),
            ] {
                match span(body, sig) {
                    None => out.push(format!(
                        "{MAIN}:{} GUI の host が `{sig}` を渡していない（既定の `None` = 準備が同期の腕へ倒れ、\
                         UI スレッドで器を待つ。#3027）",
                        line_at(&s.main, start)
                    )),
                    Some((f_start, f_end)) => {
                        let f = &body[f_start..f_end];
                        if !f.contains(shared) || f.contains("None") {
                            out.push(format!(
                                "{MAIN}:{} GUI の `{sig}` が `scroll_ipc` の段（`{shared}`）を通していない（#3027）",
                                line_at(&s.main, start + f_start)
                            ));
                        }
                    }
                }
            }
        }
    }

    // 4. tako-app の UI スレッドの段は器の口を直に呼ばない
    for (file, head) in APP_UI_FNS {
        let src = s.of(file);
        let Some((start, end)) = span(src, head) else {
            out.push(format!(
                "{file}:1 UI スレッドの段 `{head}` が無い（走査の空振り。改名したら APP_UI_FNS も直す）"
            ));
            continue;
        };
        let body = &src[start..end];
        for (leaf, why) in LEAVES {
            for at in all_at(body, leaf) {
                out.push(format!(
                    "{file}:{} UI スレッドの段 `{head}` が器の口 `{leaf}`（{why}）を直に呼んでいる。器が詰まると画面と\
                     すべての IPC が止まる（#3027）。器へ聞くのは background の `mirror_scroll_query` だけ",
                    line_at(src, start + at)
                ));
            }
        }
        // 器へ聞く本体は準備の段では background へ渡す仕事の中だけ（同期の口 `mirror_scroll_now` は A/B と直呼び）
        for at in all_at(body, "mirror_scroll_query(") {
            if !line_of_at(body, at).contains("Box::new(move ||") {
                out.push(format!(
                    "{file}:{} UI スレッドの段 `{head}` が器へ聞く本体 `mirror_scroll_query(` をその場で呼んでいる\
                     （background へ渡す仕事 `Box::new(move || …)` の中に置く。#3027）",
                    line_at(src, start + at)
                ));
            }
        }
    }
    match span(&s.scroll_ipc, "fn mirror_scroll_query(") {
        None => out.push(format!(
            "{SCROLL_IPC}:1 器へ聞く本体 `fn mirror_scroll_query(` が無い（#3027）"
        )),
        Some((start, end)) => {
            let body = &s.scroll_ipc[start..end];
            for need in ["resolve_target(", "history_state("] {
                if !body.contains(need) {
                    out.push(format!(
                        "{SCROLL_IPC}:{} `mirror_scroll_query` が `{need}` を聞いていない（走査の空振り。#3027）",
                        line_at(&s.scroll_ipc, start)
                    ));
                }
            }
        }
    }

    // 5. pane_facts の list-panes は上限つき
    match span(&s.tmux_backend, "pub fn pane_facts(") {
        None => out.push(format!(
            "{TMUX_BACKEND}:1 `pub fn pane_facts(` が無い（走査の空振り）"
        )),
        Some((start, end)) => {
            let body = &s.tmux_backend[start..end];
            for raw in [".output()", ".status()", "Command::new(", "tmux_command("] {
                for at in all_at(body, raw) {
                    out.push(format!(
                        "{TMUX_BACKEND}:{} `pane_facts` が `{raw}` で器を待っている（上限なし。スクロールの対象の解決が\
                         返らなくなる = #3027）。上限つきの `run_tmux(` を通す（上限なしは A/B の腕 `pane_facts_legacy` だけ）",
                        line_at(&s.tmux_backend, start + at)
                    ));
                }
            }
            if !body.contains("run_tmux(") {
                out.push(format!(
                    "{TMUX_BACKEND}:{} `pane_facts` が上限つきの `run_tmux(` を通っていない（#3027）",
                    line_at(&s.tmux_backend, start)
                ));
            }
            if body.contains("pane_facts_legacy(") && !body.contains("issue3027_legacy()") {
                out.push(format!(
                    "{TMUX_BACKEND}:{} `pane_facts` が A/B の門（`issue3027_legacy()`）の外で上限なしの腕を呼んでいる（#3027）",
                    line_at(&s.tmux_backend, start)
                ));
            }
        }
    }
    out
}

#[test]
fn issue3027_器のペインのスクロールはメインスレッドで器を待たない() {
    let found = scan(&sources());
    assert!(
        found.is_empty(),
        "#3027 の配線が欠けている（{} 件）:\n{}",
        found.len(),
        found.join("\n")
    );
}

#[test]
fn issue3027_走査が空振りしていない() {
    let s = sources();
    // UI スレッドの段が実在し、空でない
    for (file, head) in APP_UI_FNS {
        let (start, end) =
            span(s.of(file), head).unwrap_or_else(|| panic!("{file} の `{head}` が見えない"));
        assert!(end > start + 20, "{file} の `{head}` の本体が空");
    }
    // 器へ聞く本体が実際に葉を呼んでいる（0 件なら 4 の走査が無意味に緑になる）
    let (start, end) = span(&s.scroll_ipc, "fn mirror_scroll_query(").expect("器へ聞く本体");
    let body = &s.scroll_ipc[start..end];
    assert!(body.contains("resolve_target(") && body.contains("history_state("));
    // A/B の腕に上限なしの待ちが実際に見えている（5 の走査の当て先が生きている）
    let (start, end) =
        span(&s.tmux_backend, "fn pane_facts_legacy(").expect("pane_facts の A/B の腕");
    assert!(s.tmux_backend[start..end].contains(".output()"));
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
fn issue3027_注入_準備の腕を外すと名指す() {
    let s = sources();
    let base = &s.dispatch;
    let (start, _) = span(base, "pub fn prepare_offload(").unwrap();
    let dispatch = inject(
        base,
        "Request::Scroll { pane, to, delta } if !tako_core::scroll::issue3027_legacy() =>",
        "Request::ScrollGone { pane, to, delta } if !tako_core::scroll::issue3027_legacy() =>",
        "準備の腕を外す",
    );
    let found = scan(&Sources {
        dispatch,
        ..s.clone()
    });
    assert_named(
        &found,
        &format!("{DISPATCH}:{}", line_at(base, start)),
        "準備の腕を外す",
    );
}

#[test]
fn issue3027_注入_ab門を外すと名指す() {
    let s = sources();
    let dispatch = inject(
        &s.dispatch,
        "Request::Scroll { pane, to, delta } if !tako_core::scroll::issue3027_legacy() =>",
        "Request::Scroll { pane, to, delta } if true =>",
        "A/B の門を外す",
    );
    let line = line_of(&dispatch, "Request::Scroll { pane, to, delta } if true =>");
    let found = scan(&Sources {
        dispatch,
        ..s.clone()
    });
    assert_named(&found, &format!("{DISPATCH}:{line}"), "A/B の門を外す");
}

#[test]
fn issue3027_注入_準備で同期の口を呼ぶと名指す() {
    let s = sources();
    let dispatch = inject(
        &s.dispatch,
        "    let prepared = host.backend_scroll_prepare(target, to, delta)?;",
        "    let _ = host.backend_scroll_view(target, to, delta);\n    let prepared = host.backend_scroll_prepare(target, to, delta)?;",
        "準備で同期の口を呼ぶ",
    );
    let line = line_of(
        &dispatch,
        "    let _ = host.backend_scroll_view(target, to, delta);",
    );
    let found = scan(&Sources {
        dispatch,
        ..s.clone()
    });
    assert_named(
        &found,
        &format!("{DISPATCH}:{line}"),
        "準備で同期の口を呼ぶ",
    );
}

#[test]
fn issue3027_注入_着地へ戻さないと名指す() {
    let s = sources();
    let dispatch = inject(
        &s.dispatch,
        "                OffloadOutcome::OnUi(OffloadContinuation::MirrorScroll(Box::new(job.run())))",
        "                OffloadOutcome::Reply(Ok(serde_json::Value::Null))",
        "着地へ戻さない",
    );
    let line = line_of(&dispatch, "            OffloadJob::MirrorScroll(job) => {");
    let found = scan(&Sources {
        dispatch,
        ..s.clone()
    });
    assert_named(&found, &format!("{DISPATCH}:{line}"), "着地へ戻さない");
}

#[test]
fn issue3027_注入_guiのhostが段を渡さないと名指す() {
    let s = sources();
    let main = inject(
        &s.main,
        "        self.mirror_scroll_prepare_ipc(pane, to, delta)\n",
        "        None\n",
        "準備の段を渡さない",
    );
    let (start, _) = span(&main, "impl TmuxHost for TakoApp {").unwrap();
    let (f_start, _) = span(&main[start..], "fn backend_scroll_prepare(").unwrap();
    let line = line_at(&main, start + f_start);
    let found = scan(&Sources { main, ..s.clone() });
    assert_named(&found, &format!("{MAIN}:{line}"), "準備の段を渡さない");
}

/// 修正前の形（GUI の host の `backend_scroll_view` が UI スレッドで解決と `history_state` を待つ）へ戻すと名指す
#[test]
fn issue3027_注入_同期の口で器を直に待つと名指す() {
    let s = sources();
    let main = inject(
        &s.main,
        "        self.mirror_scroll_now(pane, to, delta)\n",
        "        let _ = tako_core::scroll::resolve_target(\"tako\", \"x\", &[None]);\n        self.mirror_scroll_now(pane, to, delta)\n",
        "同期の口で器を直に待つ",
    );
    let line = line_of(&main, "        let _ = tako_core::scroll::resolve_target(");
    let found = scan(&Sources { main, ..s.clone() });
    assert_named(&found, &format!("{MAIN}:{line}"), "同期の口で器を直に待つ");
}

#[test]
fn issue3027_注入_着地で器を待つと名指す() {
    let s = sources();
    let scroll_ipc = inject(
        &s.scroll_ipc,
        "        self.apply_ipc_probe(ticket, probe);\n",
        "        let _ = tako_core::scroll_mirror::history_state(&probe.target);\n        self.apply_ipc_probe(ticket, probe);\n",
        "着地で器を待つ",
    );
    let line = line_of(
        &scroll_ipc,
        "        let _ = tako_core::scroll_mirror::history_state(&probe.target);",
    );
    let found = scan(&Sources {
        scroll_ipc,
        ..s.clone()
    });
    assert_named(&found, &format!("{SCROLL_IPC}:{line}"), "着地で器を待つ");
}

#[test]
fn issue3027_注入_準備で問い合わせをその場で呼ぶと名指す() {
    let s = sources();
    let scroll_ipc = inject(
        &s.scroll_ipc,
        "        let socket = tako_core::tmux_backend::socket_name();\n",
        "        let socket = tako_core::tmux_backend::socket_name();\n        let _ = mirror_scroll_query(target.clone(), source.clone(), &socket);\n",
        "準備で問い合わせをその場で呼ぶ",
    );
    let line = line_of(
        &scroll_ipc,
        "        let _ = mirror_scroll_query(target.clone()",
    );
    let found = scan(&Sources {
        scroll_ipc,
        ..s.clone()
    });
    assert_named(
        &found,
        &format!("{SCROLL_IPC}:{line}"),
        "準備で問い合わせをその場で呼ぶ",
    );
}

#[test]
fn issue3027_注入_pane_factsを上限なしへ戻すと名指す() {
    let s = sources();
    let tmux_backend = inject(
        &s.tmux_backend,
        "    match crate::tmux::run_tmux(Some(socket), &args) {",
        "    let _ = crate::tmux::tmux_command(Some(socket)).args(args).output();\n    match crate::tmux::run_tmux(Some(socket), &args) {",
        "pane_facts を上限なしへ戻す",
    );
    let line = line_of(
        &tmux_backend,
        "    let _ = crate::tmux::tmux_command(Some(socket)).args(args).output();",
    );
    let found = scan(&Sources {
        tmux_backend,
        ..s.clone()
    });
    assert_named(
        &found,
        &format!("{TMUX_BACKEND}:{line}"),
        "pane_facts を上限なしへ戻す",
    );
}
