//! 実経路: 古い本文からの保存が、送れていなかった中身と SSH 先の新しい中身を黙って消さない（Issue #3198）。
//!
//! 修正前は、競合を見る基準（`<写し>.tako-base`）が（ホスト, パス）ごとに 1 つで、送り直しの成功でも進んだ。
//! 保存は「いまの基準」と SSH 先を比べるので、送り直しで SSH 先が v1 になった後に v0 の本文から保存しても一致と
//! 読んだ（A）。保存の成功は、写した順がそれより前の退避を中身を見ずに全部消した（B）。
//!
//! 駆動役の `save` はアプリの保存と同じ 2 段（本物の `TextBuffer` で手元の写しへ書く → SSH 先へ押し出す）で、
//! `Sandbox::run` 1 回が 1 プロセス = tako の 1 回の起動。画面での一連の操作は
//! `scripts/test-stale-body-save-3198.sh`（GUI が要る）が通す。
//!
//! `TAKO_3198_LEGACY=1`（修正前の形）の腕も同じ手順で走らせ、中身が失われることを確かめる
//! （手順が修正の有無を見分けていることの証拠）。所要の秒数では判定しない
#![cfg(unix)]

use std::collections::HashMap;
use std::path::PathBuf;

use tako_control::RemotePreviewPush;
use tako_core::remote_fs::{self, PendingWrite, RemoteRef};
use tako_core::{PaneId, TextBuffer};

const LEGACY_ENV: &str = remote_fs::ISSUE3198_LEGACY_ENV;

#[path = "common/remote_sandbox.rs"]
mod remote_sandbox;
use remote_sandbox::{reconnect, remote_folder, Sandbox, HOST_ENV, REMOTE_PATH, STEPS_ENV};

/// 記録へ出す中身（末尾の改行は省き、BOM と CRLF は見える形にする）
fn text_of(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .replace('\u{feff}', "<BOM>")
        .replace("\r\n", "<CRLF>")
        .trim_end()
        .to_string()
}

/// 手順の引数 → ファイルの中身（引数なしは空のファイル・`bom-crlf:` は BOM と CRLF のファイル）
fn body_of(arg: &str) -> String {
    match arg.strip_prefix("bom-crlf:") {
        Some(text) => format!("\u{feff}{text}\r\n"),
        None if arg.is_empty() => String::new(),
        None => format!("{arg}\n"),
    }
}

fn said<T>(result: Result<T, remote_fs::RemoteError>) -> String {
    match result {
        Ok(_) => "書けた".into(),
        Err(e) => format!("失敗 {}", e.kind.as_str()),
    }
}

/// プレビューのペイン 1 枚（編集中の本文）
struct Body {
    buffer: TextBuffer,
}

impl Body {
    /// 手元の写しから本文を開く
    fn open(host: &str, copy: &std::path::Path) -> Self {
        let mut buffer = TextBuffer::open(copy).unwrap();
        buffer.follow_remote(&RemoteRef::new(host, REMOTE_PATH));
        Self { buffer }
    }

    fn reload(&mut self) {
        self.buffer.reload_from_disk().unwrap();
    }

    /// 押し出し（GUI の ⌘S・CLI / MCP・スマホの保存が通る 1 本）
    fn push(&self, host: &str, bytes: Vec<u8>, force: bool) -> RemotePreviewPush {
        let ticket = remote_fs::push_ticket(self.buffer.remote_basis().unwrap(), &bytes);
        RemotePreviewPush {
            pane: PaneId::from_raw(1),
            remote: RemoteRef::new(host, REMOTE_PATH),
            bytes: std::sync::Arc::new(bytes),
            force,
            ticket,
        }
    }

    /// 手元の写しへ書いてから押し出しを写す（アプリの `save_preview_local` → `preview_remote_push_place`）
    fn place(
        &mut self,
        host: &str,
        text: Option<&str>,
        force: bool,
    ) -> Result<RemotePreviewPush, String> {
        if let Some(text) = text {
            self.buffer
                .set_text(text.trim_start_matches('\u{feff}').to_string());
        }
        let saved = if force {
            self.buffer.save_overwrite()
        } else {
            self.buffer.save()
        };
        saved.map_err(|e| format!("手元で断り（{e:?}）"))?;
        Ok(self.push(
            host,
            self.buffer.file_text().into_owned().into_bytes(),
            force,
        ))
    }
}

/// 退避の一覧（中身:理由。自動で送らないものは印を付ける。並びは中身の順）
fn pendings() -> Vec<String> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(remote_fs::pending_dir().unwrap())
        .into_iter()
        .flatten()
        .flatten()
    {
        let path = entry.path();
        if path.extension().is_none_or(|e| e != "body") {
            continue;
        }
        let body = text_of(&std::fs::read(&path).unwrap());
        let record = std::fs::read(path.with_extension("json")).unwrap();
        out.push(match serde_json::from_slice::<PendingWrite>(&record) {
            Ok(p) if p.resends_on_reconnect() => format!("{body}:{}", p.kind),
            Ok(p) => format!("{body}:{}（手で送る）", p.kind),
            Err(_) => format!("{body}:記録が読めない"),
        });
    }
    out.sort();
    out
}

/// 手順の 1 行ずつを走らせて、そのたびに SSH 先・手元の写し・退避の状態を言う（[`Sandbox::run`] の子だけが動く）
#[test]
fn driver() {
    let Ok(steps) = std::env::var(STEPS_ENV) else {
        return;
    };
    let host = std::env::var(HOST_ENV).unwrap();
    let host = host.as_str();
    let fake = PathBuf::from(std::env::var_os("FAKE_DIR").unwrap());
    let remote = fake.join(format!("remote{REMOTE_PATH}"));
    let copy = remote_fs::local_cache_path(&remote_fs::cache_dir().unwrap(), host, REMOTE_PATH);
    let mut panes: HashMap<String, Body> = HashMap::new();
    println!();
    for step in steps.lines() {
        let mut words = step.splitn(3, ' ');
        let cmd = words.next().unwrap();
        let first = words.next().unwrap_or("");
        let text = body_of(words.next().unwrap_or(""));
        let done = |r: std::io::Result<()>| {
            r.unwrap();
            "済み".to_string()
        };
        macro_rules! pane {
            () => {
                panes.get_mut(first).expect("開いていないペイン")
            };
        }
        let said = match cmd {
            "open" => {
                match remote_fs::fetch_file(host, REMOTE_PATH, remote_fs::MAX_PREVIEW_BYTES) {
                    Ok((shown, _)) => {
                        let body = Body::open(host, &shown);
                        let said = format!("{:?}", text_of(body.buffer.file_text().as_bytes()));
                        panes.insert(first.to_string(), body);
                        said
                    }
                    Err(e) => format!("失敗 {}", e.kind.as_str()),
                }
            }
            // tako を起動し直した後の復元（取り直さずに手元の写しを出す）
            "restore" => {
                let body = Body::open(host, &copy);
                let said = format!("{:?}", text_of(body.buffer.file_text().as_bytes()));
                panes.insert(first.to_string(), body);
                said
            }
            "reload" => {
                pane!().reload();
                "済み".into()
            }
            "save" | "force" => match pane!().place(host, Some(&text), cmd == "force") {
                Ok(push) => said(push.run().result),
                Err(why) => why,
            },
            // 編集せずに保存する
            "resave" => match pane!().place(host, None, false) {
                Ok(push) => said(push.run().result),
                Err(why) => why,
            },
            // 手元の写しの突き合わせを通らずに押し出す（写しの検査だけに頼っていないこと）
            "blind" => said(pane!().push(host, text.into_bytes(), false).run().result),
            // 続けて 2 回保存し、1 回目が書き終わる前に 2 回目を写しておく
            "save-twice" => {
                let one = pane!().place(host, Some("v1\n"), false).unwrap();
                let two = pane!().place(host, Some("v2\n"), false).unwrap();
                format!("{} {}", said(one.run().result), said(two.run().result))
            }
            // 自動の送り直しが `put` の手前にいる間に保存する
            "save-during-resend" => {
                std::fs::write(fake.join("hold-put"), "").unwrap();
                let push = std::thread::scope(|s| {
                    let resend = s.spawn(|| reconnect(host));
                    while !fake.join("put-reached").exists() {
                        assert!(!resend.is_finished(), "送り直しが put まで来ずに終わった");
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                    let push = pane!().place(host, Some(&text), false);
                    std::fs::remove_file(fake.join("hold-put")).unwrap();
                    println!("（送り直し: {}）", resend.join().unwrap());
                    push
                });
                push.map_or_else(|why| why, |p| said(p.run().result))
            }
            "down" => done(std::fs::write(fake.join("net-down"), "")),
            "up" => done(std::fs::remove_file(fake.join("net-down"))),
            "fault" => done(std::fs::write(fake.join("fault"), first)),
            "mode" => done(std::fs::write(fake.join("mode"), first)),
            "remote" => done(std::fs::write(&remote, body_of(first))),
            "reconnect" => reconnect(host),
            "push" | "push-force" => match remote_folder(host, "push", cmd == "push-force") {
                Ok(v) => format!(
                    "送った {} 断った {}",
                    v["pushed"].as_array().map_or(0, Vec::len),
                    v["failed"].as_array().map_or(0, Vec::len)
                ),
                Err(_) => "断り".into(),
            },
            // 前の版の跡: 手元の写しだけへ保存された（#3208 の前）・書き戻しの途中で終わった
            "copy-only" => done(std::fs::write(&copy, body_of(first))),
            "drop-base" => done(std::fs::remove_file(
                remote_fs::baseline_path(host, REMOTE_PATH).unwrap(),
            )),
            "break-record" => {
                for entry in std::fs::read_dir(remote_fs::pending_dir().unwrap()).unwrap() {
                    let path = entry.unwrap().path();
                    if path.extension().is_some_and(|e| e == "json") {
                        std::fs::write(path, "{ 途中で切れた").unwrap();
                    }
                }
                "済み".into()
            }
            other => panic!("知らない手順: {other}"),
        };
        let now = std::fs::read(&remote).map_or("（無い）".to_string(), |b| text_of(&b));
        let kept = pendings();
        assert_eq!(
            remote_fs::has_pending(host, REMOTE_PATH),
            !kept.is_empty(),
            "`pending_write` の元と退避が食い違う"
        );
        assert_eq!(
            remote_folder(host, "pending", false).unwrap()["pending"]
                .as_array()
                .unwrap()
                .len(),
            kept.iter().filter(|k| !k.ends_with("読めない")).count(),
            "`tako remote-folder pending` の件数が食い違う"
        );
        println!(
            "@@ {step} → {said} | SSH 先={now} 退避=[{}]",
            kept.join(",")
        );
    }
}

/// 最後の手順の記録が `want` で終わる
fn assert_ends(lines: &[String], want: &str) {
    let last = lines.last().unwrap();
    assert!(last.ends_with(want), "期待 …{want}\n実際 {last}");
}

/// 1 回目の起動: SSH 先のファイル（v0）を開き、切断中に v1 を保存した
const UNSENT: &[&str] = &["open p", "down", "save p v1"];

/// `first` を走らせ、起動し直して `then` を走らせる
fn relaunch(tag: &str, first: &[&str], then: &[&str], legacy: bool) -> Vec<String> {
    let sb = Sandbox::new(tag);
    sb.run_as(first, legacy);
    sb.run_as(then, legacy)
}

/// A: 起動し直して開いた本文は v0。送り直しで SSH 先が v1 になった後に、その本文から保存する
const A: &[&str] = &["up", "open p", "reconnect", "save p v0+edit"];
/// A の手での送り直し
const A_HAND: &[&str] = &["up", "open p", "push", "save p v0+edit"];
/// B: 送り直しの前に保存する
const B: &[&str] = &["up", "open p", "save p v0+edit"];

#[test]
fn a_送り直しの後に古い本文から保存すると競合で断る() {
    for (tag, steps) in [("a", A), ("a-hand", A_HAND)] {
        assert_ends(
            &relaunch(tag, UNSENT, steps, false),
            "→ 失敗 conflict | SSH 先=v1 退避=[v0+edit:conflict（手で送る）]",
        );
    }
    // もう 1 回起動し直して（復元した写しから）保存しても同じ
    let sb = Sandbox::new("a-restore");
    sb.run(UNSENT);
    sb.run(&["up", "open p", "reconnect"]);
    assert_ends(
        &sb.run(&["restore p", "save p v0+edit"]),
        "→ 失敗 conflict | SSH 先=v1 退避=[v0+edit:conflict（手で送る）]",
    );
}

#[test]
fn b_送り直しの前の保存は書けて前の退避が残る() {
    let sb = Sandbox::new("b");
    sb.run(UNSENT);
    assert_ends(
        &sb.run(B),
        "→ 書けた | SSH 先=v0+edit 退避=[v1:unreachable]",
    );
    // 残した v1 を後で送ると競合になり、新しい中身を上書きしない（自動でも手でも）
    assert_ends(
        &sb.run(&["reconnect"]),
        "送った 0 残した [\"conflict（新）\"] | SSH 先=v0+edit 退避=[v1:conflict（手で送る）]",
    );
    assert_ends(
        &sb.run(&["push"]),
        "→ 断り | SSH 先=v0+edit 退避=[v1:conflict（手で送る）]",
    );
    // 同じ本文から保存を続けても、v1 は消えない
    assert_ends(
        &sb.run(&["restore p", "save p v0+edit2"]),
        "→ 書けた | SSH 先=v0+edit2 退避=[v1:conflict（手で送る）]",
    );
}

/// 同じ手順が、修正前の形では v1 を失う
#[test]
fn 修正前の形では送れていなかった中身が消える() {
    for (tag, steps) in [("a-old", A), ("a-hand-old", A_HAND), ("b-old", B)] {
        assert_ends(
            &relaunch(tag, UNSENT, steps, true),
            "→ 書けた | SSH 先=v0+edit 退避=[]",
        );
    }
    assert_ends(
        &relaunch("resave-old", UNSENT, &["up", "open p", "resave p"], true),
        "→ 書けた | SSH 先=v0 退避=[]",
    );
    assert_ends(
        &relaunch(
            "offline-old",
            UNSENT,
            &["up", "open p", "down", "save p v0+edit"],
            true,
        ),
        "| SSH 先=v0 退避=[v0+edit:unreachable]",
    );
}

#[test]
fn 編集せずに保存しても送れなかった中身が残る() {
    assert_ends(
        &relaunch("resave", UNSENT, &["up", "open p", "resave p"], false),
        "| SSH 先=v0 退避=[v1:unreachable]",
    );
}

/// 開き直した本文からの保存もまた送れなかったら、両方が残る
#[test]
fn 別の本文から出た退避は互いを消さない() {
    let sb = Sandbox::new("both");
    sb.run(UNSENT);
    assert_ends(
        &sb.run(&["up", "open p", "down", "save p v0+edit"]),
        "| SSH 先=v0 退避=[v0+edit:unreachable,v1:unreachable]",
    );
    // 同じ本文からの次の失敗は、自分の退避だけを置き換える
    assert_ends(
        &sb.run(&["restore p", "save p v0+edit2"]),
        "| SSH 先=v0 退避=[v0+edit2:unreachable,v1:unreachable]",
    );
    // 戻ったら 1 件だけが送られ、もう 1 件は競合として残る
    let lines = sb.run(&["up", "reconnect"]);
    assert_ends(
        &lines,
        "送った 1 残した [\"conflict（新）\"] | SSH 先=v0+edit2 退避=[v1:conflict（手で送る）]",
    );
    // `--force` で送れる
    assert_ends(
        &sb.run(&["push-force"]),
        "送った 1 断った 0 | SSH 先=v1 退避=[]",
    );
}

/// `push --force` は同じファイルの退避どうしでは上書きしない（後から送ったほうが前を消さない）
#[test]
fn 強制の送り直しは同じファイルの退避を1件だけ被せる() {
    let sb = Sandbox::new("force-one");
    sb.run(UNSENT);
    sb.run(&["up", "open p", "down", "save p v0+edit"]);
    assert_ends(
        &sb.run(&["up", "remote other", "push-force"]),
        "送った 1 断った 1 | SSH 先=v0+edit 退避=[v1:conflict（手で送る）]",
    );
}

/// 1 つの本文で続けて編集している間は、競合にならない
#[test]
fn 切断中の保存の続きは競合なしで書ける() {
    let sb = Sandbox::new("same-body");
    assert_ends(
        &sb.run(&[
            "open p",
            "down",
            "save p v1",
            "up",
            "reconnect",
            "save p v2",
        ]),
        "→ 書けた | SSH 先=v2 退避=[]",
    );
    let sb = Sandbox::new("same-body-hand");
    assert_ends(
        &sb.run(&["open p", "down", "save p v1", "up", "push", "save p v2"]),
        "→ 書けた | SSH 先=v2 退避=[]",
    );
    let sb = Sandbox::new("same-body-twice");
    let steps = [
        "open p",
        "down",
        "save p v1",
        "save p v2",
        "up",
        "reconnect",
    ];
    assert_ends(&sb.run(&steps), "送った 1 残した [] | SSH 先=v2 退避=[]");
    // 起動し直しても、復元した本文（写しには v1 が載っている）は送った中身の続き
    for (tag, middle) in [("sent-after", Some("reconnect")), ("unsent", None)] {
        let mut then = vec!["up", "restore p"];
        then.extend(middle);
        then.push("save p v2");
        assert_ends(
            &relaunch(tag, UNSENT, &then, false),
            "→ 書けた | SSH 先=v2 退避=[]",
        );
    }
    // 1 回目が書き終わる前に写した 2 回目
    let sb = Sandbox::new("queued");
    assert_ends(
        &sb.run(&["open p", "save-twice p"]),
        "→ 書けた 書けた | SSH 先=v2 退避=[]",
    );
    // 置き換えた直後に切れて失敗と答えた保存（SSH 先にはもう載っている）の続き
    let sb = Sandbox::new("cut-after");
    assert_ends(
        &sb.run(&["open p", "fault after-rename", "save p v1", "save p v2"]),
        "→ 書けた | SSH 先=v2 退避=[]",
    );
}

#[test]
fn 送り直しと保存が重なっても続きなら書ける() {
    let sb = Sandbox::new("overlap");
    assert_ends(
        &sb.run(&[
            "open p",
            "down",
            "save p v1",
            "up",
            "save-during-resend p v2",
        ]),
        "→ 書けた | SSH 先=v2 退避=[]",
    );
    // 開き直した本文（v0）からの保存は、送り直した v1 の続きではない
    assert_ends(
        &relaunch(
            "overlap-stale",
            UNSENT,
            &["up", "open p", "save-during-resend p v0+edit"],
            false,
        ),
        "→ 失敗 conflict | SSH 先=v1 退避=[v0+edit:conflict（手で送る）]",
    );
}

#[test]
fn 二つのペインの先の保存が黙って消えない() {
    let sb = Sandbox::new("two");
    let lines = sb.run(&["open a", "open b", "save a v1", "save b v0+b"]);
    assert!(lines[3].contains("手元で断り"), "{}", lines[3]);
    assert_ends(&lines, "| SSH 先=v1 退避=[]");
    // 手元の写しの突き合わせが無くても、本文の元で断る
    let sb = Sandbox::new("two-blind");
    assert_ends(
        &sb.run(&["open a", "open b", "save a v1", "blind b v0+b"]),
        "→ 失敗 conflict | SSH 先=v1 退避=[v0+b:conflict（手で送る）]",
    );
    // 読み直したペインからは書ける（先の保存が送れていない間も、送れた後も）
    let sb = Sandbox::new("two-reload");
    assert_ends(
        &sb.run(&["open a", "open b", "save a v1", "reload b", "save b v1+b"]),
        "→ 書けた | SSH 先=v1+b 退避=[]",
    );
    let sb = Sandbox::new("two-reload-offline");
    let first = ["open a", "open b", "down", "save a v1", "reload b", "up"];
    let mut steps = first.to_vec();
    steps.push("save b v1+b");
    assert_ends(&sb.run(&steps), "→ 書けた | SSH 先=v1+b 退避=[]");
    let sb = Sandbox::new("two-reload-resent");
    let mut steps = first.to_vec();
    steps.extend(["reconnect", "save b v1+b"]);
    assert_ends(&sb.run(&steps), "→ 書けた | SSH 先=v1+b 退避=[]");
}

/// 退避の無い、送れていない編集が手元の写しにある（前の版の保存・書き戻しの途中の終了）
#[test]
fn 開き直しは写しにだけある編集を退避してから置き換える() {
    for (tag, now, sent) in [
        ("left", "v0", "→ 送った 1 断った 0 | SSH 先=vX 退避=[]"),
        (
            "left-changed",
            "other",
            "→ 断り | SSH 先=other 退避=[vX:conflict（手で送る）]",
        ),
    ] {
        let sb = Sandbox::new(tag);
        sb.run(&["open p", "copy-only vX"]);
        let set = format!("remote {now}");
        let kept = format!("→ {now:?} | SSH 先={now} 退避=[vX:unsent（手で送る）]");
        // 何度開いても 1 件
        assert_ends(&sb.run(&[&set, "open p", "open p"]), &kept);
        assert_ends(&sb.run(&["open p"]), &kept);
        // 自動では送らない
        let lines = sb.run(&["reconnect"]);
        assert!(
            lines[0].contains("送った 0 残した [\"人待ち\"]"),
            "{}",
            lines[0]
        );
        assert_ends(&sb.run(&["push"]), sent);
    }
    // 前からある退避は消さずに並べる
    let sb = Sandbox::new("left-both");
    sb.run(UNSENT);
    assert_ends(
        &sb.run(&["up", "copy-only v2", "open p"]),
        "→ \"v0\" | SSH 先=v0 退避=[v1:unreachable,v2:unsent（手で送る）]",
    );
}

#[test]
fn 開き直しは要らない退避を作らない() {
    for (tag, first, then) in [
        // 基準の無い古い写し（編集できなかった版が置いた）
        (
            "old-copy",
            &["open p", "drop-base"][..],
            &["remote other", "open p"][..],
        ),
        // SSH 先が変わっただけ
        ("changed", &["open p"], &["remote other", "open p"]),
        // 写しの中身がもう SSH 先に載っている
        (
            "landed",
            &["open p", "copy-only v1"],
            &["remote v1", "open p"],
        ),
        // 送り直しで送れた後に、ほかの人が変えた
        (
            "resent",
            &["open p", "down", "save p v1", "up", "reconnect"],
            &["remote other", "open p"],
        ),
        (
            "saved",
            &["open p", "save p v1"],
            &["remote other", "open p"],
        ),
    ] {
        assert_ends(&relaunch(tag, first, then, false), "退避=[]");
    }
    // 送れなかった保存がもう退避にある
    assert_ends(
        &relaunch("kept", UNSENT, &["up", "open p"], false),
        "退避=[v1:unreachable]",
    );
}

#[test]
fn 端の場合() {
    // 空のファイル（元が空・書く中身が空）
    let sb = Sandbox::new("empty");
    sb.run(&["remote", "open p", "down", "save p v1"]);
    assert_ends(
        &sb.run(&["up", "open p", "reconnect", "save p edit"]),
        "→ 失敗 conflict | SSH 先=v1 退避=[edit:conflict（手で送る）]",
    );
    let sb = Sandbox::new("empty-body");
    sb.run(&["open p", "down", "save p"]);
    assert_ends(
        &sb.run(&["up", "open p", "save p v0+edit"]),
        "→ 書けた | SSH 先=v0+edit 退避=[:unreachable]",
    );
    // BOM と CRLF のファイル
    let sb = Sandbox::new("bom");
    sb.run(&["remote bom-crlf:v0", "open p", "down", "save p bom-crlf:v1"]);
    assert_ends(
        &sb.run(&["up", "open p", "reconnect", "save p bom-crlf:edit"]),
        "→ 失敗 conflict | SSH 先=<BOM>v1<CRLF> 退避=[<BOM>edit<CRLF>:conflict（手で送る）]",
    );
    let sb = Sandbox::new("bom-same");
    let steps = [
        "remote bom-crlf:v0",
        "open p",
        "down",
        "save p bom-crlf:v1",
        "up",
        "reconnect",
        "save p bom-crlf:v2",
    ];
    assert_ends(&sb.run(&steps), "→ 書けた | SSH 先=<BOM>v2<CRLF> 退避=[]");
    // 退避の記録が壊れている: 本文は残す
    let sb = Sandbox::new("broken");
    sb.run(UNSENT);
    assert_ends(
        &sb.run(&["up", "open p", "break-record", "save p v0+edit"]),
        "→ 書けた | SSH 先=v0+edit 退避=[v1:記録が読めない]",
    );
    // 基準が無い: 競合の側へ倒す
    let sb = Sandbox::new("no-base");
    sb.run(&["open p", "drop-base"]);
    assert_ends(
        &sb.run(&["restore p", "save p v1"]),
        "→ 失敗 conflict | SSH 先=v0 退避=[v1:conflict（手で送る）]",
    );
    // 読み取り専用になっていた: 書かずに残し、前の退避にも触らない
    let sb = Sandbox::new("read-only");
    sb.run(UNSENT);
    assert_ends(
        &sb.run(&["up", "open p", "mode -r--r--r--", "save p v0+edit"]),
        "→ 失敗 permission_denied | SSH 先=v0 退避=[v0+edit:permission_denied,v1:unreachable]",
    );
}
