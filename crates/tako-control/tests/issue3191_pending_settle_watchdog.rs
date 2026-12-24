//! **#3191 の番犬**: SSH 先へ送れなかった保存（退避）の後始末と送り直しの判定が、`remote_fs` の 1 か所にあり、
//! 保存の口が全部そこを通る。
//!
//! ## なぜ縛るのか
//!
//! 修正前は、退避を書くのが GUI の着地（札を落とした後）、消すのが送り直しの成功だけで、普通の保存の成功は退避に
//! 触れなかった。古い退避が残り、次に接続が戻ったとき自動の送り直しが新しい中身を黙って上書きした。口ごとに
//! 後始末を書くと、足した口（スマホ・CLI・保存時整形…）で同じ穴が開く。
//!
//! ## 何を確かめるか（逆戻りは file:line を名指して落とす）
//!
//! 1. 製品のコード（tako-control / tako-app / tako-cli）は `save_file(`（順番も退避も無い素の書き戻し）と
//!    `record_pending(`（退避だけを作る口）を呼ばない。番を待たない `save_without_turn(` は同期の保存の腕
//!    （`push_preview_remote_sync`）だけ
//! 2. `remote_fs` の書き戻しの本体（`save_file_against`）が、書けた後に退避の後始末（`settle_pending_after_save(`）を
//!    する。呼ぶのはここ 1 か所
//! 3. 札の保存（`save_within`）は番を待ってから書き、書けなければ札を持ったまま退避する（`save_or_stash(`）
//! 4. 退避の送り直し（`PushTicket::push_pending`）は番を待ってから退避を読む。口（`push_pending` / `resend_pending`）は
//!    札を取る
//! 5. GUI の復帰（`probe_and_push`）は自動の口（`resend_pending(`）を通り、人の口（`push_pending(` = 元の分からない
//!    退避も送る）を呼ばない
//!
//! 動きそのものは `crates/tako-control/tests/issue3191_stale_pending.rs`（偽の ssh / sftp）が見る

use std::path::{Path, PathBuf};

const REMOTE_FS: &str = "crates/tako-core/src/remote_fs.rs";
const SSH_FOLDERS: &str = "crates/tako-app/src/ssh_folders.rs";
const PRODUCT_DIRS: &[&str] = &[
    "crates/tako-control/src",
    "crates/tako-app/src",
    "crates/tako-cli/src",
];

// 本番コードの範囲取りは 1 実装（#1420）。切らずにテスト領域だけを潰すので行番号はずれない
#[path = "common/production_range.rs"]
mod production_range;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("リポジトリルート")
}

struct Source {
    rel: String,
    code: String,
}

fn source(rel: &str) -> Source {
    let src = std::fs::read_to_string(repo_root().join(rel))
        .unwrap_or_else(|e| panic!("{rel} を読めない: {e}"));
    Source {
        rel: rel.to_string(),
        code: production_range::code_view::without_comments(&production_range::production(
            &src, rel,
        )),
    }
}

fn product_sources() -> Vec<Source> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }
    let root = repo_root();
    let mut files = Vec::new();
    for dir in PRODUCT_DIRS {
        walk(&root.join(dir), &mut files);
    }
    files
        .iter()
        // 触る名前がどれも無いファイルは、コメントを潰す前に外す（全ソースの走査を軽くする）
        .filter(|p| {
            let src = std::fs::read_to_string(p).unwrap();
            ["save_file(", "record_pending(", "save_without_turn("]
                .iter()
                .any(|n| src.contains(n))
        })
        .map(|p| {
            let rel = p.strip_prefix(&root).unwrap();
            source(&rel.to_string_lossy().replace('\\', "/"))
        })
        .collect()
}

fn line_at(src: &str, at: usize) -> usize {
    src[..at].matches('\n').count() + 1
}

/// `sig` で始まる関数の本体の範囲
fn body_of(src: &Source, sig: &str) -> Result<(usize, usize), String> {
    let missing = || {
        format!(
            "{}:1 `{sig}` が無い（走査の空振り。改名したら番犬も直す）",
            src.rel
        )
    };
    let at = src.code.find(sig).ok_or_else(missing)?;
    let view = production_range::code_view_of(&src.code);
    let open = view[at..].find('{').map(|i| at + i).ok_or_else(missing)?;
    let mut depth = 0usize;
    for (i, b) in view.bytes().enumerate().skip(open) {
        match b {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Ok((open, i));
                }
            }
            _ => {}
        }
    }
    Err(missing())
}

/// 位置 `at` を囲む関数の名前
fn enclosing_fn(src: &str, at: usize) -> String {
    src[..at]
        .lines()
        .filter_map(tako_core::source_scan::fn_head_name)
        .next_back()
        .unwrap_or("(ファイル先頭)")
        .to_string()
}

/// `name(` の呼び出し（`fn name(` の宣言と、`_name(` のような別の名前の尻尾は除く）
fn calls(src: &str, name: &str) -> Vec<usize> {
    src.match_indices(&format!("{name}("))
        .map(|(i, _)| i)
        .filter(|i| {
            let before = &src[..*i];
            !before.ends_with("fn ")
                && !before
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_alphanumeric() || c == '_')
        })
        .collect()
}

/// 関数の中で `needles` がこの順に出る
fn require_order(out: &mut Vec<String>, src: &Source, sig: &str, needles: &[&str], why: &str) {
    let (start, end) = match body_of(src, sig) {
        Ok(span) => span,
        Err(e) => return out.push(e),
    };
    let mut from = start;
    for needle in needles {
        match src.code[from..end].find(needle) {
            Some(i) => from += i + needle.len(),
            None => {
                return out.push(format!(
                    "{}:{} `{sig}…` に `{needle}` が（この順で）無い。{why}（#3191）",
                    src.rel,
                    line_at(&src.code, start)
                ))
            }
        }
    }
}

fn scan(products: &[Source], remote_fs: &Source, ssh_folders: &Source) -> Vec<String> {
    let mut out = Vec::new();

    // 1. 製品の保存は札の口を通る
    for src in products {
        for (name, allowed, why) in [
            (
                "save_file",
                &[][..],
                "順番も退避も無い素の書き戻し。`push_ticket(..).save(..)` を通す",
            ),
            (
                "record_pending",
                &[][..],
                "退避は札を持ったまま `PushTicket::save` が書く（札を落とした後に書くと、新しい保存の成功の後に古い退避ができる）",
            ),
            (
                "save_without_turn",
                &["push_preview_remote_sync"][..],
                "番を待たない口は UI スレッドの同期の腕だけ。背景の保存は `push_ticket(..).save(..)` を通す",
            ),
        ] {
            for at in calls(&src.code, name) {
                let func = enclosing_fn(&src.code, at);
                if !allowed.contains(&func.as_str()) {
                    out.push(format!(
                        "{}:{} `{func}` が `{name}(` を呼んでいる。{why}（#3191）",
                        src.rel,
                        line_at(&src.code, at)
                    ));
                }
            }
        }
    }

    // 2. 後始末は書き戻しの本体の 1 か所
    require_order(
        &mut out,
        remote_fs,
        "fn save_file_against(",
        &["write_baseline(", "settle_pending_after_save("],
        "保存が書けても、前に送れなかった退避が残り、次の復帰で古い中身が送られる",
    );
    for at in calls(&remote_fs.code, "settle_pending_after_save") {
        let func = enclosing_fn(&remote_fs.code, at);
        if func != "save_file_against" {
            out.push(format!(
                "{REMOTE_FS}:{} `{func}` が退避の後始末を別に持っている（書き戻しの本体の 1 か所に寄せる。#3191）",
                line_at(&remote_fs.code, at)
            ));
        }
    }

    // 3・4. 番を待ってから書く / 読む
    require_order(
        &mut out,
        remote_fs,
        "pub fn save_within(",
        &["wait_turn_within(", "save_or_stash("],
        "番を待たずに書くと、重なった保存の古い本文が後から被さる",
    );
    require_order(
        &mut out,
        remote_fs,
        "fn save_or_stash(",
        &["read_baseline(", "save_file_against(", "stash_pending("],
        "書けなかった中身を、書く前に読んだ基準と一緒に退避していない",
    );
    require_order(
        &mut out,
        remote_fs,
        "fn push_pending(self,",
        &["wait_turn()", "load_pending(", "save_file_against("],
        "番を待つ前に読んだ退避は、待っている間の保存で古くなる",
    );
    for sig in ["pub fn push_pending(", "pub fn resend_pending("] {
        require_order(
            &mut out,
            remote_fs,
            sig,
            &["push_ticket("],
            "送り直しが札を取らず、同時に走る保存の後から古い中身を被せる",
        );
    }

    // 5. 復帰は自動の口
    require_order(
        &mut out,
        ssh_folders,
        "fn probe_and_push(",
        &["resend_pending("],
        "復帰の送り直しが、元にした中身と比べる自動の口を通っていない",
    );
    for at in calls(&ssh_folders.code, "push_pending") {
        out.push(format!(
            "{SSH_FOLDERS}:{} 復帰の側が人の口（`push_pending(`）を呼んでいる。元の分からない退避まで自動で送る（#3191）",
            line_at(&ssh_folders.code, at)
        ));
    }
    out
}

#[test]
fn issue3191_退避の後始末と送り直しは1か所にある() {
    let found = scan(&product_sources(), &source(REMOTE_FS), &source(SSH_FOLDERS));
    assert!(
        found.is_empty(),
        "#3191 の配線が欠けている（{} 件）:\n{}",
        found.len(),
        found.join("\n")
    );
}

#[test]
fn issue3191_走査が空振りしていない() {
    let products = product_sources();
    let sync = products
        .iter()
        .flat_map(|s| calls(&s.code, "save_without_turn"))
        .count();
    assert_eq!(sync, 1, "同期の腕の呼び出しが見えていない");
    // 宣言と、名前の尻尾が同じ別の関数は数えない
    assert_eq!(
        calls("fn push_pending(x) {}", "push_pending"),
        Vec::<usize>::new()
    );
    assert_eq!(
        calls("start_push_pending(x)", "push_pending"),
        Vec::<usize>::new()
    );
    assert_eq!(calls("fs::push_pending(x)", "push_pending"), vec![4]);
}

/// 注入を当てた源で走査し、`want` で始まる指摘が出ることを確かめる
fn assert_named(rel: &str, from: &str, to: &str, want_in: &str) {
    let mut src = source(rel);
    assert!(src.code.contains(from), "注入の当て先が無い: {from}");
    src.code = src.code.replacen(from, to, 1);
    let line = line_at(&src.code, src.code.find(want_in).expect("名指す行がある"));
    let want = format!("{rel}:{line} ");
    let found = match rel {
        REMOTE_FS => scan(&[], &src, &source(SSH_FOLDERS)),
        SSH_FOLDERS => scan(&[], &source(REMOTE_FS), &src),
        _ => scan(&[src], &source(REMOTE_FS), &source(SSH_FOLDERS)),
    };
    assert!(
        found.iter().any(|f| f.starts_with(&want)),
        "注入を名指しできていない（期待 {want}）: {found:#?}"
    );
}

#[test]
fn issue3191_注入_保存が札の口を通らないと名指す() {
    let naked = "tako_core::remote_fs::save_file(&remote.host, &remote.path, &bytes, force)";
    assert_named(
        "crates/tako-control/src/host.rs",
        "ticket.save(&bytes, force)",
        naked,
        naked,
    );
    let sync = "tako_core::remote_fs::save_without_turn(&target.host, &target.path, &bytes, force)";
    // GUI の背景の書き戻しは、札を持つ押し出し（`RemotePreviewPush`）を `push.run()` で走らせる（#3205）
    assert_named("crates/tako-app/src/main.rs", "push.run()", sync, sync);
}

#[test]
fn issue3191_注入_着地で退避すると名指す() {
    let stash = "tako_core::remote_fs::record_pending(&remote.host, &remote.path, &[], &e);";
    let head = "let message = tako_control::RemotePreviewPushed::failure_message(&e);";
    assert_named(
        "crates/tako-app/src/main.rs",
        head,
        &format!("let _ = {stash} {head}"),
        stash,
    );
}

#[test]
fn issue3191_注入_後始末と順番を外すと名指す() {
    for (from, to, sig) in [
        (
            "    settle_pending_after_save(host, path, order);\n",
            "",
            "fn save_file_against(",
        ),
        (
            "let turn = self.wait_turn_within(stall);",
            "let turn = Ok(());",
            "pub fn save_within(",
        ),
        (
            "let turn = self.wait_turn();",
            "let turn = Ok(());",
            "fn push_pending(self,",
        ),
        (
            "push_ticket(&entry.host, &entry.path).push_pending(PushBy::Reconnect)",
            "push_pending(&entry.host, &entry.path, false).map(Pushed::Sent)",
            "pub fn resend_pending(",
        ),
    ] {
        // 指摘は本体の始まりの行（`{` のある行）を名指す
        let src = source(REMOTE_FS);
        assert!(src.code.contains(from), "注入の当て先が無い: {from}");
        let injected = Source {
            rel: src.rel.clone(),
            code: src.code.replacen(from, to, 1),
        };
        let (start, _) = body_of(&injected, sig).unwrap();
        let want = format!("{REMOTE_FS}:{} ", line_at(&injected.code, start));
        let found = scan(&[], &injected, &source(SSH_FOLDERS));
        assert!(
            found.iter().any(|f| f.starts_with(&want)),
            "注入を名指しできていない（期待 {want}）: {found:#?}"
        );
    }
}

#[test]
fn issue3191_注入_復帰が人の口で送ると名指す() {
    let hand = "tako_core::remote_fs::push_pending(host, host, false)";
    assert_named(
        SSH_FOLDERS,
        "tako_core::remote_fs::resend_pending(host)",
        hand,
        hand,
    );
}
