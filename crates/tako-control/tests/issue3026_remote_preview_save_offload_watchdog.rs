//! **#3026 の番犬**: SSH 先のファイルのプレビューの保存（MCP `tako_preview_save` / CLI `tako edit save` / `tako run` の
//! 実行の前の保存）で、ssh / sftp を GUI のメインスレッドで待たない。
//!
//! ## なぜ縛るのか
//!
//! `Request::PreviewSave` の同期の腕は `preview_save` → `host.save_preview` → tako-app の `push_preview_remote_sync` →
//! `remote_fs::save_file`（ensure_master の ssh・stat / get / put / rename の sftp）を UI スレッドで待っていた。保存時整形の
//! 準備（`lsp_format_on_save_prepare`）は SSH 先のプレビューで `None` を返すので background のジョブにならず、その間
//! GUI の画面もすべての IPC も止まった（返らない sftp で `dispatch:PreviewSave` 20081ms・`tako list` が 20 秒返らない）。
//! `Request::Run` の実行の前の保存（`save_previews_before_run`）も同じ `host.save_preview` を通っていた。
//! 待ちは ControlHost の実装（tako-app）の中にあるので、#2956 の番犬（tako-control / tako-core の呼び出しを辿る）にも
//! 掛からない（#3018 と同じ死角）。
//!
//! ## 何を確かめるか（逆戻りは file:line を名指して落とす）
//!
//! 1. `prepare_offload` の `PreviewSave` / `Run` の腕が SSH 先のプレビューの保存を段（`remote_save_prepare`）へ回す。
//!    段の準備は A/B の門（`remote_save_offload_legacy()`）を持つ
//! 2. 段の UI の部分（`remote_save_place` / `remote_save_land`）は同期の保存（`host.save_preview(`）・書き戻し
//!    （`save_file(`）・押し出しの本体（`.run()`）・直の呼び手の通し（`remote_save_drive(`）を持たない。UI の段は
//!    `host.save_preview_place(`、着地は `host.land_preview_push(` を通る
//! 3. 押し出しの本体（`push.run()`）は `run_staged`（background）にあり、`land_offload` は直の呼び手の通し
//!    （`remote_save_drive(` = 押し出しをその場で待つ）を使わない
//! 4. dispatch の `host.save_preview(` は同期の腕の 2 か所（`preview_save` / `save_previews_before_run`）だけ。
//!    保存時整形の準備は SSH 先のプレビューを外す（外すと整形の着地 → `preview_save` で同期に押し出す）
//! 5. 押し出しの本体（host.rs の `RemotePreviewPush::run`）は順番札の口（`ticket.save(` = 番を待ってから書き戻し、
//!    退避の後始末まで済ませる。中身の並びは `issue3191_pending_settle_watchdog.rs` が見る）を通す
//! 6. GUI の host（`impl PreviewHost for TakoApp`）の `save_preview_place` は同期の押し出し
//!    （`push_preview_remote_sync` / `save_file(`）を呼ばず、写し（`preview_remote_push_place(`）を返す。写しは札を取る。
//!    `land_preview_push` は同期の保存の後半と同じ `apply_remote_push_result(` で反映する
//! 7. GUI の背景の押し出し（`push_preview_remote_async`）も CLI / MCP と同じ写し（`preview_remote_push_place(` = 札を取る）を
//!    作り、背景（`start_remote_push`）は同じ本体（`push.run()` = 札の番を待つ）で書き戻す
//!    （重なった保存の順序）
//! 8. GUI の再生ボタン（`run_preview_file`）の `Run` は IPC の受け口と同じ `dispatch_off_ui(` を通る
//!    （同期の `tako_control::dispatch(` を直に呼ぶと、実行の前の保存が SSH 先のプレビューを UI スレッドで押し出す）
//!
//! 実経路（偽の ssh / sftp の隔離 GUI で、返らない sftp の保存の最中の `tako list` の待ちと perf.log の
//! `メインスレッド専有: dispatch:PreviewSave` / `dispatch:Run` を A/B で見る・重なった保存と転送中の close）は
//! `scripts/test-remote-preview-save-3026.sh`。段の応答の同値と A/B は dispatch.rs の単体テスト `issue3026_*`、札の順序は
//! remote_fs.rs の単体テスト `issue3026_*`

use std::path::{Path, PathBuf};

const DISPATCH: &str = "crates/tako-control/src/dispatch.rs";
const HOST: &str = "crates/tako-control/src/host.rs";
const MAIN: &str = "crates/tako-app/src/main.rs";
const RENDER: &str = "crates/tako-app/src/preview_render.rs";

/// dispatch で `host.save_preview(`（UI スレッドで同期に押し出す口）を呼んでよい関数 = 同期の腕だけ。
/// SSH 先のプレビューの保存は `prepare_offload` がその前に段へ回す（A/B の `TAKO_3026_LEGACY=1` を除く）
const SYNC_SAVE_FNS: &[&str] = &["preview_save", "save_previews_before_run"];

/// 段の UI の部分（UI スレッドで走る）が持ってはいけない呼び出し
const UI_FORBIDDEN: &[&str] = &[
    "host.save_preview(",
    "save_file(",
    ".run()",
    "remote_save_drive(",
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

/// 本番コードだけの眺め（テスト領域とコメントを同じバイト数の空白へ潰す。文字列は残す）
fn code_of(src: &str, rel: &str) -> String {
    production_range::code_view::without_comments(&production_range::production(src, rel))
}

struct Sources {
    dispatch: String,
    host: String,
    main: String,
    render: String,
}

fn sources() -> Sources {
    let read = |rel: &str| {
        let src = std::fs::read_to_string(repo_root().join(rel))
            .unwrap_or_else(|e| panic!("{rel} を読めない: {e}"));
        code_of(&src, rel)
    };
    Sources {
        dispatch: read(DISPATCH),
        host: read(HOST),
        main: read(MAIN),
        render: read(RENDER),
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

/// 名前が `name` の関数（`fn name(` / `fn name<`）の範囲
fn fn_span(src: &str, name: &str) -> Option<(usize, usize)> {
    span(src, &format!("fn {name}(")).or_else(|| span(src, &format!("fn {name}<")))
}

fn all_at(hay: &str, needle: &str) -> Vec<usize> {
    hay.match_indices(needle).map(|(i, _)| i).collect()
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

/// `body` の中の `needle` で始まる腕。腕は次の `stop` まで
fn arm_of<'a>(body: &'a str, needle: &str, stop: &str) -> Option<(usize, &'a str)> {
    let at = body.find(needle)?;
    let rest = &body[at + 1..];
    let end = rest.find(stop).map_or(rest.len(), |i| i + 1);
    Some((at, &body[at..at + end]))
}

/// 関数 `name` の本体に `needles` が 1 つでもあれば、その位置を名指す
fn forbid_in_fn(
    out: &mut Vec<String>,
    src: &str,
    rel: &str,
    name: &str,
    needles: &[&str],
    why: &str,
) {
    let Some((start, end)) = fn_span(src, name) else {
        out.push(format!(
            "{rel}:1 `fn {name}(` が無い（走査の空振り。改名したら番犬も直す）"
        ));
        return;
    };
    for needle in needles {
        for at in all_at(&src[start..end], needle) {
            out.push(format!(
                "{rel}:{} `{name}` が `{needle}` を持つ。{why}（#3026）",
                line_at(src, start + at)
            ));
        }
    }
}

/// 関数 `name` の本体に `needle` が無ければ名指す
fn require_in_fn(out: &mut Vec<String>, src: &str, rel: &str, name: &str, needle: &str, why: &str) {
    let Some((start, end)) = fn_span(src, name) else {
        out.push(format!(
            "{rel}:1 `fn {name}(` が無い（走査の空振り。改名したら番犬も直す）"
        ));
        return;
    };
    if !src[start..end].contains(needle) {
        out.push(format!(
            "{rel}:{} `{name}` が `{needle}` を通っていない。{why}（#3026）",
            line_at(src, start)
        ));
    }
}

/// 札の番を待たない書き戻しの口を呼んでいるか
fn skips_ticket(body: &str) -> bool {
    ["save_file(", "save_without_turn("]
        .iter()
        .any(|needle| body.contains(needle))
}

fn scan(s: &Sources) -> Vec<String> {
    let mut out = Vec::new();
    let d = &s.dispatch;

    // 1. prepare_offload の腕
    match span(d, "pub fn prepare_offload(") {
        None => out.push(format!(
            "{DISPATCH}:1 `prepare_offload` が無い（走査の空振り）"
        )),
        Some((start, end)) => {
            let body = &d[start..end];
            match arm_of(body, "Request::PreviewSave { force, pane } =>", "Request::") {
                None => out.push(format!(
                    "{DISPATCH}:{} `prepare_offload` に `Request::PreviewSave` の腕が無い（#3026）",
                    line_at(d, start)
                )),
                Some((at, arm)) => {
                    if !arm.contains("remote_save_prepare(host, request)") {
                        out.push(format!(
                            "{DISPATCH}:{} `prepare_offload` の `PreviewSave` の腕が SSH 先のプレビューの保存を段\
                             （`remote_save_prepare(host, request)`）へ回していない = 同期の腕が UI スレッドで ssh / sftp を\
                             待つ（#3026）",
                            line_at(d, start + at)
                        ));
                    }
                }
            }
            match arm_of(body, "Request::Run { .. }", "Request::") {
                None => out.push(format!(
                    "{DISPATCH}:{} `prepare_offload` に `Request::Run` の腕が無い。実行の前の保存（#1662）が SSH 先の\
                     プレビューを UI スレッドで押し出す（#3026）",
                    line_at(d, start)
                )),
                Some((at, arm)) => {
                    let line = line_at(d, start + at);
                    if !arm.contains("remote_save_prepare(host, request)") {
                        out.push(format!(
                            "{DISPATCH}:{line} `prepare_offload` の `Run` の腕が段（`remote_save_prepare(host, request)`）へ\
                             回していない（#3026）"
                        ));
                    }
                    if !arm.contains("remote_save_offload_legacy()") {
                        out.push(format!(
                            "{DISPATCH}:{line} `prepare_offload` の `Run` の腕に A/B の門（`remote_save_offload_legacy()`）が\
                             無い（#3026）"
                        ));
                    }
                }
            }
        }
    }
    require_in_fn(
        &mut out,
        d,
        DISPATCH,
        "remote_save_prepare",
        "remote_save_offload_legacy()",
        "A/B（`TAKO_3026_LEGACY=1` = 修正前の同期の形）の門が無い",
    );
    require_in_fn(
        &mut out,
        d,
        DISPATCH,
        "remote_save_prepare",
        "OffloadJob::RemoteSavePlace(",
        "準備が段のジョブを作っていない",
    );

    // 2. 段の UI の部分
    for name in ["remote_save_place", "remote_save_land"] {
        forbid_in_fn(
            &mut out,
            d,
            DISPATCH,
            name,
            UI_FORBIDDEN,
            "段の UI の部分（UI スレッド）は ssh / sftp を待たない。押し出しは background の `push.run()` だけ",
        );
    }
    require_in_fn(
        &mut out,
        d,
        DISPATCH,
        "remote_save_place",
        "host.save_preview_place(",
        "UI の段はローカルへの保存と押し出しの写しの口を通す",
    );
    require_in_fn(
        &mut out,
        d,
        DISPATCH,
        "remote_save_land",
        "host.land_preview_push(",
        "着地は結果をペインへ反映する口を通す",
    );

    // 3. 押し出しの本体は run_staged（background）・land_offload は直の呼び手の通しを使わない
    match span(d, "pub fn run_staged(self)") {
        None => out.push(format!("{DISPATCH}:1 `run_staged` が無い（走査の空振り）")),
        Some((start, end)) => {
            let body = &d[start..end];
            match arm_of(body, "OffloadJob::RemoteSavePush(", "OffloadJob::") {
                None => out.push(format!(
                    "{DISPATCH}:{} `run_staged` に `OffloadJob::RemoteSavePush` の腕が無い（押し出しを background で\
                     待たない。#3026）",
                    line_at(d, start)
                )),
                Some((at, arm)) => {
                    if !arm.contains("push.run()") || !arm.contains("OffloadContinuation::RemoteSavePushed(") {
                        out.push(format!(
                            "{DISPATCH}:{} `run_staged` の `RemoteSavePush` が押し出し（`push.run()`）を background で待って\
                             着地（`OffloadContinuation::RemoteSavePushed(`）へ戻していない（#3026）",
                            line_at(d, start + at)
                        ));
                    }
                }
            }
        }
    }
    match span(d, "pub fn land_offload(") {
        None => out.push(format!(
            "{DISPATCH}:1 `land_offload` が無い（走査の空振り）"
        )),
        Some((start, end)) => {
            let body = &d[start..end];
            for needle in [
                "OffloadContinuation::RemoteSavePlace(",
                "OffloadContinuation::RemoteSavePushed(",
            ] {
                if !body.contains(needle) {
                    out.push(format!(
                        "{DISPATCH}:{} `land_offload` に `{needle}` の腕が無い（`finish_offload` の直の呼び手の通し =\
                         押し出しを UI スレッドで待つ形へ落ちる。#3026）",
                        line_at(d, start)
                    ));
                }
            }
            for at in all_at(body, "remote_save_drive(") {
                out.push(format!(
                    "{DISPATCH}:{} `land_offload` が `remote_save_drive(` を呼んでいる。直の呼び手の通しは押し出しを\
                     その場で待つ（UI スレッドで ssh / sftp を待つ）。`remote_save_landing(` で background へ出す（#3026）",
                    line_at(d, start + at)
                ));
            }
        }
    }

    // 4. dispatch の同期の保存は同期の腕だけ・保存時整形の準備は SSH 先を外す
    for at in all_at(d, "host.save_preview(") {
        let func = enclosing_fn(d, at);
        if SYNC_SAVE_FNS.contains(&func.as_str()) {
            continue;
        }
        out.push(format!(
            "{DISPATCH}:{} `{func}` が `host.save_preview(` を呼んでいる。SSH 先のプレビューなら UI スレッドで ssh / sftp を\
             待つ（tako-app の `push_preview_remote_sync`）。段（`host.save_preview_place(` → background の押し出し）を通す（#3026）",
            line_at(d, at)
        ));
    }
    require_in_fn(
        &mut out,
        d,
        DISPATCH,
        "lsp_format_on_save_prepare",
        "host.preview_remote_state(target).is_some()",
        "保存時整形が SSH 先のプレビューを外していない = 整形の着地の `preview_save` が UI スレッドで押し出す",
    );

    // 5. 押し出しの本体は札の番を待つ口を通す
    match span(&s.host, "impl RemotePreviewPush {") {
        None => out.push(format!(
            "{HOST}:1 `impl RemotePreviewPush` が無い（走査の空振り）"
        )),
        Some((start, end)) => {
            let body = &s.host[start..end];
            if !body.contains("ticket.save(") || skips_ticket(body) {
                out.push(format!(
                    "{HOST}:{} `RemotePreviewPush::run` が順番札の口（`ticket.save(` = 番を待ってから書き戻す）を通して\
                     いない = 同じファイルへの保存が重なると古い本文が後から被さる（#3026）",
                    line_at(&s.host, start)
                ));
            }
        }
    }

    // 6. GUI の host
    match span(&s.main, "impl PreviewHost for TakoApp {") {
        None => out.push(format!(
            "{MAIN}:1 `impl PreviewHost for TakoApp` が無い（走査の空振り）"
        )),
        Some((start, end)) => {
            let body = &s.main[start..end];
            for (name, needle, forbidden, why) in [
                (
                    "save_preview_place",
                    "preview_remote_push_place(",
                    &["push_preview_remote_sync", "save_file("][..],
                    "UI の段で同期に押し出している（`host.save_preview` → `push_preview_remote_sync` → `save_file` の形）",
                ),
                (
                    "land_preview_push",
                    "apply_remote_push_result(",
                    &["push_preview_remote_sync", "save_file("][..],
                    "着地で書き戻している",
                ),
            ] {
                match fn_span(body, name) {
                    None => out.push(format!(
                        "{MAIN}:{} GUI の host が `fn {name}(` を実装していない（既定 = 同期の保存へ倒れ、UI スレッドで\
                         ssh / sftp を待つ。#3026）",
                        line_at(&s.main, start)
                    )),
                    Some((f_start, f_end)) => {
                        let f = &body[f_start..f_end];
                        if !f.contains(needle) {
                            out.push(format!(
                                "{MAIN}:{} GUI の `{name}` が `{needle}` を通っていない（#3026）",
                                line_at(&s.main, start + f_start)
                            ));
                        }
                        for bad in forbidden {
                            for at in all_at(f, bad) {
                                out.push(format!(
                                    "{MAIN}:{} GUI の `{name}` が `{bad}` を呼んでいる。{why}（#3026）",
                                    line_at(&s.main, start + f_start + at)
                                ));
                            }
                        }
                    }
                }
            }
        }
    }
    forbid_in_fn(
        &mut out,
        &s.main,
        MAIN,
        "preview_remote_push_place",
        &["save_file(", "push_preview_remote_sync"],
        "押し出しの写し（UI の段）が書き戻している",
    );
    require_in_fn(
        &mut out,
        &s.main,
        MAIN,
        "preview_remote_push_place",
        "push_ticket(",
        "押し出しの写しが順番札を取っていない（札の順 = 本文を写した順）",
    );

    // 7. GUI の背景の押し出しも札の順（写しは上の 1 実装・書き戻しは `RemotePreviewPush::run`）
    for (name, needle) in [
        ("push_preview_remote_async", "preview_remote_push_place("),
        ("start_remote_push", "push.run()"),
    ] {
        match fn_span(&s.main, name) {
            None => out.push(format!("{MAIN}:1 `fn {name}(` が無い（走査の空振り）")),
            Some((start, end)) => {
                let body = &s.main[start..end];
                if !body.contains(needle) || skips_ticket(body) {
                    out.push(format!(
                        "{MAIN}:{} `{name}` が札の口（`{needle}` = 本文を写した時点で札を取り、番を待ってから書き戻す）を\
                         通していない = CLI / MCP の保存と重なると古い本文が後から被さる（#3026）",
                        line_at(&s.main, start)
                    ));
                }
            }
        }
    }

    // 8. GUI の再生ボタンも段を通る
    match fn_span(&s.render, "run_preview_file") {
        None => out.push(format!(
            "{RENDER}:1 `fn run_preview_file(` が無い（走査の空振り）"
        )),
        Some((start, end)) => {
            let body = &s.render[start..end];
            if !body.contains("self.dispatch_off_ui(") {
                out.push(format!(
                    "{RENDER}:{} 再生ボタン（`run_preview_file`）の `Run` が `dispatch_off_ui(` を通っていない（#3026）",
                    line_at(&s.render, start)
                ));
            }
            for at in all_at(body, "tako_control::dispatch(") {
                out.push(format!(
                    "{RENDER}:{} 再生ボタンが同期の `tako_control::dispatch(` を直に呼んでいる。実行の前の保存が SSH 先の\
                     プレビューを UI スレッドで押し出す。`dispatch_off_ui(` を通す（#3026）",
                    line_at(&s.render, start + at)
                ));
            }
        }
    }
    out
}

#[test]
fn issue3026_ssh先のプレビューの保存はメインスレッドでsshとsftpを待たない() {
    let found = scan(&sources());
    assert!(
        found.is_empty(),
        "#3026 の配線が欠けている（{} 件）:\n{}",
        found.len(),
        found.join("\n")
    );
}

#[test]
fn issue3026_走査が空振りしていない() {
    let s = sources();
    // 同期の保存の口が同期の腕に実際に見えている（0 件なら 4 の走査が無意味に緑になる）
    let hits = all_at(&s.dispatch, "host.save_preview(");
    assert!(
        !hits.is_empty(),
        "{DISPATCH} の `host.save_preview(` が見えない"
    );
    for at in hits {
        assert!(
            SYNC_SAVE_FNS.contains(&enclosing_fn(&s.dispatch, at).as_str()),
            "{DISPATCH}:{} の `host.save_preview(` を囲む関数が読めていない",
            line_at(&s.dispatch, at)
        );
    }
    for name in [
        "remote_save_prepare",
        "remote_save_place",
        "remote_save_land",
    ] {
        let (start, end) = fn_span(&s.dispatch, name)
            .unwrap_or_else(|| panic!("{DISPATCH} の `fn {name}(` が見えない"));
        assert!(end > start + 20, "{DISPATCH} の `fn {name}(` の本体が空");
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
fn issue3026_注入_previewsaveの腕が段へ回さないと名指す() {
    let s = sources();
    let dispatch = inject(
        &s.dispatch,
        "\n            .or_else(|| remote_save_prepare(host, request)),",
        ",",
        "PreviewSave の腕が段へ回さない",
    );
    let line = line_of(&dispatch, "Request::PreviewSave { force, pane } =>");
    let found = scan(&Sources {
        dispatch,
        ..sources()
    });
    assert_named(
        &found,
        &format!("{DISPATCH}:{line}"),
        "PreviewSave の腕が段へ回さない",
    );
}

#[test]
fn issue3026_注入_runの腕のab門を外すと名指す() {
    let s = sources();
    let dispatch = inject(
        &s.dispatch,
        "Request::Run { .. } if !remote_save_offload_legacy() =>",
        "Request::Run { .. } if true =>",
        "Run の腕の A/B の門を外す",
    );
    let line = line_of(&dispatch, "Request::Run { .. } if true =>");
    let found = scan(&Sources {
        dispatch,
        ..sources()
    });
    assert_named(
        &found,
        &format!("{DISPATCH}:{line}"),
        "Run の腕の A/B の門を外す",
    );
}

#[test]
fn issue3026_注入_uiの段で同期に保存すると名指す() {
    let s = sources();
    let dispatch = inject(
        &s.dispatch,
        "match host.save_preview_place(target, force) {",
        "match host.save_preview(target, force).map(|()| None::<crate::RemotePreviewPush>) {",
        "UI の段で同期に保存する",
    );
    let line = line_of(&dispatch, "match host.save_preview(target, force).map(");
    let found = scan(&Sources {
        dispatch,
        ..sources()
    });
    assert_named(
        &found,
        &format!("{DISPATCH}:{line}"),
        "UI の段で同期に保存する",
    );
}

#[test]
fn issue3026_注入_着地で押し出しをその場で待つと名指す() {
    let s = sources();
    let dispatch = inject(
        &s.dispatch,
        "remote_save_landing(remote_save_place(host, *job, origin))",
        "OffloadLanding::Done(remote_save_drive(host, remote_save_place(host, *job, origin), origin))",
        "着地で押し出しをその場で待つ",
    );
    let line = line_of(&dispatch, "OffloadLanding::Done(remote_save_drive(");
    let found = scan(&Sources {
        dispatch,
        ..sources()
    });
    assert_named(
        &found,
        &format!("{DISPATCH}:{line}"),
        "着地で押し出しをその場で待つ",
    );
}

#[test]
fn issue3026_注入_保存時整形がssh先を外さないと名指す() {
    let s = sources();
    let dispatch = inject(
        &s.dispatch,
        "        || host.preview_remote_state(target).is_some()\n",
        "",
        "保存時整形が SSH 先を外さない",
    );
    let (start, _) = fn_span(&dispatch, "lsp_format_on_save_prepare").unwrap();
    let line = line_at(&dispatch, start);
    let found = scan(&Sources {
        dispatch,
        ..sources()
    });
    assert_named(
        &found,
        &format!("{DISPATCH}:{line}"),
        "保存時整形が SSH 先を外さない",
    );
}

#[test]
fn issue3026_注入_guiのuiの段が同期に押し出すと名指す() {
    let s = sources();
    let main = inject(
        &s.main,
        "        self.preview_remote_push_place(pane, force)\n",
        "        self.push_preview_remote_sync(pane, force).map(|()| None)\n",
        "GUI の UI の段が同期に押し出す",
    );
    let line = line_of(
        &main,
        "        self.push_preview_remote_sync(pane, force).map(|()| None)\n",
    );
    let found = scan(&Sources { main, ..sources() });
    assert_named(
        &found,
        &format!("{MAIN}:{line}"),
        "GUI の UI の段が同期に押し出す",
    );
}

#[test]
fn issue3026_注入_guiの背景の押し出しが札を待たないと名指す() {
    let s = sources();
    let main = inject(
        &s.main,
        "push.run()",
        "tako_core::remote_fs::save_without_turn(&push.remote.host, &push.remote.path, &push.bytes, push.force)",
        "GUI の背景の押し出しが札を待たない",
    );
    let (start, _) = fn_span(&main, "start_remote_push").unwrap();
    let line = line_at(&main, start);
    let found = scan(&Sources { main, ..sources() });
    assert_named(
        &found,
        &format!("{MAIN}:{line}"),
        "GUI の背景の押し出しが札を待たない",
    );
}

#[test]
fn issue3026_注入_押し出しの本体が札を待たないと名指す() {
    let s = sources();
    let host = inject(
        &s.host,
        "let result = ticket.save(&bytes, force);",
        "let result = tako_core::remote_fs::save_file(&remote.host, &remote.path, &bytes, force);",
        "押し出しの本体が札を待たない",
    );
    let (start, _) = span(&host, "impl RemotePreviewPush {").unwrap();
    let line = line_at(&host, start);
    let found = scan(&Sources { host, ..sources() });
    assert_named(
        &found,
        &format!("{HOST}:{line}"),
        "押し出しの本体が札を待たない",
    );
}

#[test]
fn issue3026_注入_再生ボタンが同期のdispatchを呼ぶと名指す() {
    let s = sources();
    let render = inject(
        &s.render,
        "        self.dispatch_off_ui(\n",
        "        let _ = tako_control::dispatch(\n",
        "再生ボタンが同期の dispatch を呼ぶ",
    );
    let line = line_of(&render, "        let _ = tako_control::dispatch(\n");
    let found = scan(&Sources {
        render,
        ..sources()
    });
    assert_named(
        &found,
        &format!("{RENDER}:{line}"),
        "再生ボタンが同期の dispatch を呼ぶ",
    );
}
