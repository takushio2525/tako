//! **#3036 の番犬**: 検証プロセス（隔離 GUI・セルフテスト・テスト）のアプリ内更新の適用・修復は、門
//! （`update_checker::machine_gate`）を通ってからでなければ機械全体の配布物に触らない。
//!
//! ## なぜ縛るのか
//!
//! `tako update apply` / `apply-zip` / `repair`（CLI / MCP / GUI の更新画面）は、zip で `/Applications/tako.app` を
//! 差し替え、本物の Homebrew へ `brew upgrade --cask` / `brew install --cask --force` を打ち、Windows では
//! インストーラーで入っている tako を入れ替える。#3023 で検証プロセスだけが読む差し替え先の上書きの口
//! （`TAKO_3023_APP_INSTALL_PATH`）を足したが、**付け忘れると本物を差し替える** opt-out だった。repair は
//! 検証プロセスでも本物の brew を打っていた。隔離した検証は利用者の本番の環境に触らない、が既定の方針
//! （#2619 / #2624 / #2959 / #2531）なので、門を 1 つ置き、通す理由が揃わなければ日英で断る。
//!
//! ## 何を確かめるか（逆戻りは file:line を名指して落とす）
//!
//! 1. 門は 1 実装: `machine_gate` が 3 つの操作（`MachineOp::ReplaceBundle` / `MachineOp::Brew` /
//!    `MachineOp::RunInstaller`）を見て、開いていれば（`if !closed`）通す。門の開閉 `machine_gate_closed` は
//!    `is_verification_process()` と A/B（`issue3036_legacy()`）を見る。「一時ディレクトリの中」は検証プロセスの
//!    書き先の判定の 1 実装（`write_guard(`）を引く
//! 2. **差し替え先へ書く形**: `replace_bundle_in_place(` を呼ぶ関数は、それより前に門を通った差し替え先
//!    （`gated_bundle_dest()`）を引き、取得（`download_zip(`）もその後ろ。`gated_bundle_dest` は
//!    `app_install_path()` を `MachineOp::ReplaceBundle` で門に通す。`app_install_path()` を引いてよいのは
//!    読むだけの関数（[`INSTALL_PATH_READERS`]）と `gated_bundle_dest` だけ（外で引けば門を素通りして書ける）
//! 3. **brew の適用を起こす形**: 適用・修復の brew（`brew_for_apply()`）を引くのは `gated_brew_command` だけで、
//!    その中で `machine_gate(` を通してから `Command::new(` する。適用・修復の argv の字面（`"upgrade"` /
//!    `"install"`）は `BrewApply::args`（`fn args(`）の中だけ。`update_via_homebrew` / `repair_brew_unlocked` は
//!    `gated_brew_command(BrewApply::…)` を通す
//! 4. **インストーラー**: `update_via_installer` は取得の置き場を作る（`fresh_attempt_dir(`）・取得する
//!    （`installer_update::download(`）より前に `MachineOp::RunInstaller` で門を通す。取得はこの関数の中だけ
//!
//! 実経路（隔離 GUI に上書きの口なしで apply / apply-zip / repair を投げて断りが返り、本物の
//! `/Applications/tako.app` の mtime / inode / ハッシュと brew の状態が変わらない）は PR の本文。
//! 判定の両アーム・本番の GUI の答えが修正前と同じこと・A/B は update_checker.rs の単体テスト `issue3036_*`

use std::path::{Path, PathBuf};

const CHECKER: &str = "crates/tako-app/src/update_checker.rs";

/// `app_install_path()` を引いてよい、読むだけの関数（判別と診断）
const INSTALL_PATH_READERS: &[&str] = &["applications_tako_app_exists", "broken_brew_diagnosis"];

/// 門を通った差し替え先を返す関数（`app_install_path()` を引く唯一の書き手）
const BUNDLE_GATE_FN: &str = "gated_bundle_dest";

/// 門を通った brew のコマンドを返す関数（`brew_for_apply()` を引く唯一の口）
const BREW_GATE_FN: &str = "gated_brew_command";

/// 適用・修復の brew の argv の字面（`BrewApply::args` の外に出れば門を素通りして打てる）
const BREW_APPLY_LITERALS: &[&str] = &["\"upgrade\"", "\"install\""];

/// brew の適用・修復を起こす関数と、通すはずの門の口
const BREW_APPLIERS: &[(&str, &str)] = &[
    (
        "update_via_homebrew",
        "gated_brew_command(BrewApply::Upgrade)",
    ),
    (
        "repair_brew_unlocked",
        "gated_brew_command(BrewApply::Repair)",
    ),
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

fn checker() -> String {
    let src = std::fs::read_to_string(repo_root().join(CHECKER))
        .unwrap_or_else(|e| panic!("{CHECKER} を読めない: {e}"));
    code_of(&src, CHECKER)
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

/// 名前が `name` の関数（`fn name(`）の範囲
fn fn_span(src: &str, name: &str) -> Option<(usize, usize)> {
    let at = src.find(&format!("fn {name}("))?;
    Some((at, block_end(src, at)?))
}

fn all_at(hay: &str, needle: &str) -> Vec<usize> {
    hay.match_indices(needle).map(|(i, _)| i).collect()
}

/// 呼び出しの位置（`fn 名前()` の定義の行は数えない）
fn calls(hay: &str, needle: &str) -> Vec<usize> {
    all_at(hay, needle)
        .into_iter()
        .filter(|&at| !hay[..at].ends_with("fn "))
        .collect()
}

/// 位置 `at` を囲む関数の名前と、その関数の頭の位置（`fn 名前(` を手前へ辿る）
fn enclosing_fn(src: &str, at: usize) -> (String, usize) {
    let mut name = String::from("(ファイル先頭)");
    let mut head = 0;
    let mut offset = 0;
    for line in src[..at].split_inclusive('\n') {
        if let Some(n) = tako_core::source_scan::fn_head_name(line) {
            name = n.to_string();
            head = offset;
        }
        offset += line.len();
    }
    (name, head)
}

/// 関数 `name` の本体の中で `needle` が最初に出る位置（ファイルの中の位置）
fn first_in_fn(src: &str, name: &str, needle: &str) -> Option<usize> {
    let (start, end) = fn_span(src, name)?;
    src[start..end].find(needle).map(|i| start + i)
}

fn scan(src: &str) -> Vec<String> {
    let mut out = Vec::new();

    // 1. 門は 1 実装・開閉は検証プロセスと A/B を見る・一時ディレクトリの判定は write_guard
    match fn_span(src, "machine_gate") {
        None => out.push(format!(
            "{CHECKER}:1 `fn machine_gate(` が無い（#3036 の門）"
        )),
        Some((start, end)) => {
            let body = &src[start..end];
            for needle in [
                "if !closed",
                "MachineOp::ReplaceBundle",
                "MachineOp::Brew",
                "MachineOp::RunInstaller",
                "UpdateRefusal::VerificationGate(",
            ] {
                if !body.contains(needle) {
                    out.push(format!(
                        "{CHECKER}:{} `machine_gate` に `{needle}` が無い（門は開いていれば通し、操作ごとに断る。#3036）",
                        line_at(src, start)
                    ));
                }
            }
        }
    }
    match fn_span(src, "machine_gate_closed") {
        None => out.push(format!(
            "{CHECKER}:1 `fn machine_gate_closed(` が無い（#3036 の門の開閉）"
        )),
        Some((start, end)) => {
            let body = &src[start..end];
            for needle in ["is_verification_process()", "issue3036_legacy()"] {
                if !body.contains(needle) {
                    out.push(format!(
                        "{CHECKER}:{} `machine_gate_closed` が `{needle}` を見ていない（門は検証プロセスで閉じ、\
                         A/B だけが開ける。#3036）",
                        line_at(src, start)
                    ));
                }
            }
        }
    }
    match fn_span(src, "in_temp_dir") {
        Some((start, end)) if !src[start..end].contains("write_guard(") => out.push(format!(
            "{CHECKER}:{} `in_temp_dir` が検証プロセスの書き先の判定（`write_guard(`）を引いていない（#3036）",
            line_at(src, start)
        )),
        None => out.push(format!("{CHECKER}:1 `fn in_temp_dir(` が無い（#3036）")),
        _ => {}
    }

    // 2. 差し替え先へ書く形
    match fn_span(src, BUNDLE_GATE_FN) {
        None => out.push(format!(
            "{CHECKER}:1 `fn {BUNDLE_GATE_FN}(` が無い（門を通った差し替え先。#3036）"
        )),
        Some((start, end)) => {
            let body = &src[start..end];
            let gate = body.find("machine_gate(");
            let pull = body.find("app_install_path()");
            if !body.contains("MachineOp::ReplaceBundle")
                || gate.is_none()
                || pull.is_none()
                || gate < pull
            {
                out.push(format!(
                    "{CHECKER}:{} `{BUNDLE_GATE_FN}` が `app_install_path()` を引いてから \
                     `machine_gate(` の `MachineOp::ReplaceBundle` に通していない（#3036）",
                    line_at(src, start)
                ));
            }
        }
    }
    for at in all_at(src, "replace_bundle_in_place(") {
        let (func, head) = enclosing_fn(src, at);
        let gate = src[head..at].find("gated_bundle_dest()").map(|i| head + i);
        if gate.is_none() {
            out.push(format!(
                "{CHECKER}:{} `{func}` が門を通っていない差し替え先へ書く（`replace_bundle_in_place` の前に \
                 `gated_bundle_dest()` を引く。検証プロセスが本物の /Applications/tako.app を差し替える。#3036）",
                line_at(src, at)
            ));
            continue;
        }
        if let Some(download) = src[head..at].find("download_zip(").map(|i| head + i) {
            if gate > Some(download) {
                out.push(format!(
                    "{CHECKER}:{} `{func}` が門（`gated_bundle_dest()`）より前に取得している（断るなら何も落とさない。#3036）",
                    line_at(src, download)
                ));
            }
        }
    }
    for at in calls(src, "app_install_path()") {
        let (func, _) = enclosing_fn(src, at);
        if func == "app_install_path"
            || func == BUNDLE_GATE_FN
            || INSTALL_PATH_READERS.contains(&func.as_str())
        {
            continue;
        }
        out.push(format!(
            "{CHECKER}:{} `{func}` が差し替え先（`app_install_path()`）を門の外で引いている。書くなら \
             `gated_bundle_dest()` を通す（読むだけなら番犬の INSTALL_PATH_READERS へ理由つきで足す。#3036）",
            line_at(src, at)
        ));
    }

    // 3. brew の適用を起こす形
    match fn_span(src, BREW_GATE_FN) {
        None => out.push(format!(
            "{CHECKER}:1 `fn {BREW_GATE_FN}(` が無い（門を通った brew。#3036）"
        )),
        Some((start, end)) => {
            let body = &src[start..end];
            let gate = body.find("machine_gate(");
            let spawn = body.find("Command::new(");
            if gate.is_none()
                || spawn.is_none()
                || gate > spawn
                || !body.contains("MachineOp::Brew")
            {
                out.push(format!(
                    "{CHECKER}:{} `{BREW_GATE_FN}` が `machine_gate(` の `MachineOp::Brew` を通してから \
                     `Command::new(` していない（#3036）",
                    line_at(src, start)
                ));
            }
            if !body.contains(".args(op.args())") {
                out.push(format!(
                    "{CHECKER}:{} `{BREW_GATE_FN}` が argv の正本（`op.args()`）を渡していない（#3036）",
                    line_at(src, start)
                ));
            }
        }
    }
    for at in calls(src, "brew_for_apply()") {
        let (func, _) = enclosing_fn(src, at);
        if func != BREW_GATE_FN {
            out.push(format!(
                "{CHECKER}:{} `{func}` が適用・修復の brew（`brew_for_apply()`）を門の外で引いている。\
                 `{BREW_GATE_FN}(BrewApply::…)` を通す（検証プロセスが本物の Homebrew を打つ。#3036）",
                line_at(src, at)
            ));
        }
    }
    for needle in BREW_APPLY_LITERALS {
        for at in all_at(src, needle) {
            let (func, _) = enclosing_fn(src, at);
            if func != "args" {
                out.push(format!(
                    "{CHECKER}:{} `{func}` が brew の適用・修復の argv（{needle}）を直に書いている。\
                     `{BREW_GATE_FN}(BrewApply::…)` を通す（門を素通りして本物の Homebrew を打つ。#3036）",
                    line_at(src, at)
                ));
            }
        }
    }
    for (func, want) in BREW_APPLIERS {
        match fn_span(src, func) {
            None => out.push(format!("{CHECKER}:1 `fn {func}(` が無い（走査の空振り）")),
            Some((start, end)) => {
                if !src[start..end].contains(want) {
                    out.push(format!(
                        "{CHECKER}:{} `{func}` が `{want}` を通していない（#3036）",
                        line_at(src, start)
                    ));
                }
            }
        }
    }

    // 4. インストーラー
    let gate = first_in_fn(src, "update_via_installer", "MachineOp::RunInstaller");
    for needle in ["fresh_attempt_dir(", "installer_update::download("] {
        match first_in_fn(src, "update_via_installer", needle) {
            None => out.push(format!(
                "{CHECKER}:1 `update_via_installer` に `{needle}` が見えない（走査の空振り）"
            )),
            Some(at) if gate.is_none_or(|g| g > at) => out.push(format!(
                "{CHECKER}:{} `update_via_installer` が門（`MachineOp::RunInstaller`）より前に `{needle}` している\
                 （検証プロセスが入っている tako を入れ替える。#3036）",
                line_at(src, at)
            )),
            Some(_) => {}
        }
    }
    for at in all_at(src, "installer_update::download(") {
        let (func, _) = enclosing_fn(src, at);
        if func != "update_via_installer" {
            out.push(format!(
                "{CHECKER}:{} `{func}` がインストーラーを門の外で取得している（`update_via_installer` を通す。#3036）",
                line_at(src, at)
            ));
        }
    }
    out
}

#[test]
fn issue3036_検証プロセスの適用は門を通ってから機械に触る() {
    let found = scan(&checker());
    assert!(
        found.is_empty(),
        "#3036 の門の配線が欠けている（{} 件）:\n{}",
        found.len(),
        found.join("\n")
    );
}

#[test]
fn issue3036_走査が空振りしていない() {
    let src = checker();
    // 差し替え・brew の argv・インストーラーの取得が実際に見えている（0 件なら走査が無意味に緑になる）
    assert_eq!(
        all_at(&src, "replace_bundle_in_place(").len(),
        1,
        "差し替えの呼び出しが見えない"
    );
    for needle in BREW_APPLY_LITERALS {
        assert_eq!(all_at(&src, needle).len(), 1, "{needle} が見えない");
    }
    assert_eq!(
        calls(&src, "brew_for_apply()").len(),
        1,
        "brew_for_apply() の呼び出しが見えない"
    );
    assert_eq!(
        all_at(&src, "installer_update::download(").len(),
        1,
        "インストーラーの取得が見えない"
    );
    assert!(
        calls(&src, "app_install_path()").len() >= 3,
        "app_install_path() の呼び出しが見えない"
    );
    // 囲む関数の名前が読めている
    let at = src.find("replace_bundle_in_place(").unwrap();
    assert_eq!(enclosing_fn(&src, at).0, "update_via_zip");
    let at = src.find("\"upgrade\"").unwrap();
    assert_eq!(enclosing_fn(&src, at).0, "args");
}

// ---------------------------------------------------------------------------
// 注入（逆戻りを file:line で名指すこと）
// ---------------------------------------------------------------------------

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
fn issue3036_注入_zipの差し替えが門を外すと名指す() {
    let base = checker();
    let src = inject(
        &base,
        "let dest = gated_bundle_dest()?;",
        "let dest = app_install_path();",
        "zip の差し替えが門を外す",
    );
    let found = scan(&src);
    let write = line_of(&src, "replace_bundle_in_place(");
    assert_named(
        &found,
        &format!("{CHECKER}:{write}"),
        "zip の差し替えが門を外す",
    );
    // 同じ字面は `gated_bundle_dest` にもあるので、`update_via_zip` の中の注入した行を引く
    let pull = line_at(
        &src,
        first_in_fn(&src, "update_via_zip", "let dest = app_install_path();").unwrap(),
    );
    assert_named(
        &found,
        &format!("{CHECKER}:{pull}"),
        "差し替え先を門の外で引く",
    );
}

#[test]
fn issue3036_注入_門の外で差し替え先へ書く関数を名指す() {
    let base = checker();
    let added = "fn sneaky_replace(src: &Path) {\n    let _ = tako_core::platform::bundle_install::replace_bundle_in_place(&app_install_path(), src);\n}\n";
    let src = inject(
        &base,
        "fn update_via_zip(",
        &format!("{added}\nfn update_via_zip("),
        "門の外で差し替え先へ書く関数",
    );
    let found = scan(&src);
    let line = line_of(
        &src,
        "let _ = tako_core::platform::bundle_install::replace_bundle_in_place(",
    );
    assert_named(
        &found,
        &format!("{CHECKER}:{line}"),
        "門の外で差し替え先へ書く",
    );
}

#[test]
fn issue3036_注入_門より前に取得すると名指す() {
    let base = checker();
    let src = inject(
        &base,
        "    let dest = gated_bundle_dest()?;\n",
        "",
        "門の行を外す",
    );
    let src = inject(
        &src,
        "    download_zip(url, &zip_path)?;\n",
        "    download_zip(url, &zip_path)?;\n    let dest = gated_bundle_dest()?;\n",
        "門を取得の後ろへ動かす",
    );
    let found = scan(&src);
    let line = line_of(&src, "download_zip(url, &zip_path)?;");
    assert_named(&found, &format!("{CHECKER}:{line}"), "門より前に取得する");
}

#[test]
fn issue3036_注入_brewを門の外で打つと名指す() {
    let base = checker();
    let src = inject(
        &base,
        "let output = gated_brew_command(BrewApply::Repair)?",
        "let output = std::process::Command::new(brew_for_apply())\n        .args([\"install\", \"--cask\", \"takushio2525/tako/tako\", \"--force\"])",
        "repair が門の外で brew を打つ",
    );
    let found = scan(&src);
    let spawn = line_of(&src, "std::process::Command::new(brew_for_apply())");
    assert_named(
        &found,
        &format!("{CHECKER}:{spawn}"),
        "門の外で brew を引く",
    );
    let argv = line_of(&src, ".args([\"install\", \"--cask\"");
    assert_named(
        &found,
        &format!("{CHECKER}:{argv}"),
        "brew の argv を直に書く",
    );
    let (start, _) = fn_span(&src, "repair_brew_unlocked").unwrap();
    assert_named(
        &found,
        &format!("{CHECKER}:{}", line_at(&src, start)),
        "repair が門の口を通さない",
    );
}

#[test]
fn issue3036_注入_brewの門を外すと名指す() {
    let base = checker();
    let (start, end) = fn_span(&base, BREW_GATE_FN).unwrap();
    let body = &base[start..end];
    let gate_at = body.find("machine_gate(").unwrap();
    let stmt_end = gate_at + body[gate_at..].find(")?;").unwrap() + 3;
    let gate_stmt = &body[gate_at..stmt_end];
    let src = inject(&base, gate_stmt, "", "brew の門を外す");
    let found = scan(&src);
    assert_named(
        &found,
        &format!("{CHECKER}:{}", line_at(&src, start)),
        "brew の門を外す",
    );
}

#[test]
fn issue3036_注入_インストーラーの門を外すと名指す() {
    let base = checker();
    let src = inject(
        &base,
        "    machine_gate(machine_gate_closed(), MachineOp::RunInstaller)?;\n",
        "",
        "インストーラーの門を外す",
    );
    let found = scan(&src);
    let line = line_of(&src, "installer_update::fresh_attempt_dir(");
    assert_named(
        &found,
        &format!("{CHECKER}:{line}"),
        "インストーラーの門を外す",
    );
}

#[test]
fn issue3036_注入_門の開閉が検証プロセスを見ないと名指す() {
    let base = checker();
    let src = inject(
        &base,
        "tako_core::paths::is_verification_process() && !issue3036_legacy()",
        "false && !issue3036_legacy()",
        "門の開閉が検証プロセスを見ない",
    );
    let (start, _) = fn_span(&src, "machine_gate_closed").unwrap();
    let found = scan(&src);
    assert_named(
        &found,
        &format!("{CHECKER}:{}", line_at(&src, start)),
        "門の開閉が検証プロセスを見ない",
    );
}
