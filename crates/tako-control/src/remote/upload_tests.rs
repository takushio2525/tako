//! #3055 のスマホの添付（`POST /api/upload`）のテスト（`remote.rs` の子 = `handle_upload` /
//! `store_upload` を直に呼ぶ）。
//!
//! 腕は `tako_core::uploads::issue3055_legacy()`（A/B の門）で決まる。`TAKO_3055_LEGACY=1` を付けて
//! 走らせると修正前の形（置き場を素で作る・同じ名前を切り詰めて上書きする・`.gitignore` を置かない・
//! ファイルの添付は置き場を初めて作ったときだけ置く）になり、名前が `issue3055_` で始まるテストは落ちる
//! （= 修正前に落ちることの確かめ）。それ以外（リンクを断る・置き場の外へ書かない・利用者の `.gitignore` に
//! 触らない）は修正の前後で変わらない守りで、両方の腕で通る。
//! 写しの mode（本人だけ）は書き手の 1 実装の単体 `tako_core::uploads::tests` が見る

use super::*;
use std::path::{Path, PathBuf};
use tako_core::test_residue::ScratchDir;
use tako_core::uploads::{DIR_NAME, GITIGNORE_BODY, GITIGNORE_NAME, MAX_BYTES};

/// 使い捨ての置き場と、その中のペインの作業ディレクトリ
fn work(tag: &str) -> (ScratchDir, PathBuf) {
    let tmp = ScratchDir::new(tag);
    let cwd = tmp.path().join("work");
    std::fs::create_dir_all(&cwd).expect("作業ディレクトリ");
    (tmp, cwd)
}

/// 置き場の `.gitignore` の中身（無ければ `None`）
fn gitignore_of(cwd: &Path) -> Option<String> {
    std::fs::read_to_string(cwd.join(DIR_NAME).join(GITIGNORE_NAME)).ok()
}

/// 置き場の中のファイルの名前（`.gitignore` も含む・並べて返す）
fn names_in(cwd: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(cwd.join(DIR_NAME))
        .map(|rd| {
            rd.filter_map(Result::ok)
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

#[test]
fn issue3055_同じ名前を2回受けても上書きせずにずらす() {
    let (_tmp, cwd) = work("upload-3055-dup");
    let first = store_upload(&cwd, "photo.jpg", b"first").expect("1 件目");
    let second = store_upload(&cwd, "photo.jpg", b"second").expect("2 件目");
    let dir = cwd.join(DIR_NAME);
    assert_eq!(first, "photo.jpg");
    assert_eq!(
        second, "photo-2.jpg",
        "2 件目は名前をずらす（修正前は同じ名前を返して 1 件目を上書きした）"
    );
    assert_eq!(
        std::fs::read(dir.join("photo.jpg")).expect("1 件目"),
        b"first",
        "1 件目の中身が残る"
    );
    assert_eq!(
        std::fs::read(dir.join("photo-2.jpg")).expect("2 件目"),
        b"second"
    );
}

#[test]
fn issue3055_置き場を初めて作るとgitignoreを置く() {
    let (_tmp, cwd) = work("upload-3055-fresh");
    assert!(!cwd.join(DIR_NAME).exists());
    store_upload(&cwd, "a.png", b"x").expect("受け取る");
    assert_eq!(
        gitignore_of(&cwd).as_deref(),
        Some(GITIGNORE_BODY),
        "スマホが作った置き場にも git へ載せない印を置く（修正前は置かなかった）"
    );
}

#[test]
fn issue3055_gitignoreの無い既存の置き場も次の添付で直る() {
    let (tmp, cwd) = work("upload-3055-heal");
    // 修正前のスマホの経路が作った形 = 置き場と添付だけが在り `.gitignore` が無い
    let dir = cwd.join(DIR_NAME);
    std::fs::create_dir_all(&dir).expect("置き場");
    std::fs::write(dir.join("old.jpg"), b"old").expect("前の添付");

    // ① スマホの添付
    store_upload(&cwd, "new.jpg", b"new").expect("受け取る");
    assert_eq!(
        gitignore_of(&cwd).as_deref(),
        Some(GITIGNORE_BODY),
        "スマホの添付が既存の置き場を直す"
    );
    assert_eq!(
        std::fs::read(dir.join("old.jpg")).expect("前の添付"),
        b"old"
    );

    // ② ファイルの添付（CLI `tako send --attach` / MCP `attachments` の 1 実装）
    let cwd2 = tmp.path().join("work2");
    std::fs::create_dir_all(cwd2.join(DIR_NAME)).expect("置き場 2");
    let src = tmp.path().join("shot.png");
    std::fs::write(&src, b"png").expect("添付の元");
    tako_core::uploads::stage_all(&cwd2, &[src]).expect("写す");
    assert_eq!(
        gitignore_of(&cwd2).as_deref(),
        Some(GITIGNORE_BODY),
        "ファイルの添付も既存の置き場を直す（修正前は初めて作ったときだけ置いた）"
    );
}

#[test]
fn issue3055_ペインの作業ディレクトリが無ければ作らずに断る() {
    let (tmp, _cwd) = work("upload-3055-gone");
    let gone = tmp.path().join("gone");
    let err = store_upload(&gone, "a.png", b"x").expect_err("無い作業ディレクトリへは写さない");
    assert_eq!(err.0, 404);
    assert!(matches!(err.1, crate::RemoteRefusal::UploadPaneCwdUnknown));
    assert!(!gone.exists(), "消えた作業ディレクトリを作り直さない");
}

#[test]
fn issue3055_同じ名前が多すぎれば上書きせずに断る() {
    let (_tmp, cwd) = work("upload-3055-full");
    let dir = cwd.join(DIR_NAME);
    std::fs::create_dir_all(&dir).expect("置き場");
    std::fs::write(dir.join("a.txt"), b"keep").expect("1");
    for n in 2..=99 {
        std::fs::write(dir.join(format!("a-{n}.txt")), b"keep").expect("n");
    }
    let err = store_upload(&cwd, "a.txt", b"new").expect_err("空かない");
    assert_eq!(err.0, 409);
    assert!(matches!(err.1, crate::RemoteRefusal::UploadNamesExhausted));
    assert_eq!(std::fs::read(dir.join("a.txt")).expect("1"), b"keep");
}

#[test]
fn 利用者が書いたgitignoreは書き換えない() {
    let (_tmp, cwd) = work("upload-3055-user-gitignore");
    let dir = cwd.join(DIR_NAME);
    std::fs::create_dir_all(&dir).expect("置き場");
    std::fs::write(dir.join(GITIGNORE_NAME), "*.jpg\n").expect("利用者の印");
    store_upload(&cwd, "a.png", b"x").expect("受け取る");
    assert_eq!(gitignore_of(&cwd).as_deref(), Some("*.jpg\n"));
}

#[test]
fn 名前が置き場の外を指すなら外へ残さずに断る() {
    let (_tmp, cwd) = work("upload-3055-traversal");
    let err = store_upload(&cwd, "../evil.txt", b"x").expect_err("外を指す名前");
    assert_eq!(err.0, 400);
    assert!(!cwd.join("evil.txt").exists(), "置き場の外へ残さない");
}

/// 受け口（`handle_upload`）が先に断る名前を、書き手の 1 実装（`stage_bytes`）も自分で断る
/// （修正前の書き手は名前を検査せずに置き場へ繋いでいた）
#[test]
fn issue3055_書き手もファイル名でない名前を断る() {
    let (_tmp, cwd) = work("upload-3055-names");
    for name in ["a/b.txt", "a\\b.txt", "..", ""] {
        let err = store_upload(&cwd, name, b"x").expect_err(name);
        assert_eq!(err.0, 400, "{name:?}");
        assert!(
            matches!(err.1, crate::RemoteRefusal::UploadFileNameInvalid),
            "{name:?}: {}",
            err.1
        );
    }
    assert!(!cwd.join(DIR_NAME).join("a").exists());
}

#[test]
fn issue3055_上限ちょうどは受けて1バイト超えは書かずに断る() {
    let (_tmp, cwd) = work("upload-3055-limit");
    let mut data = vec![0u8; MAX_BYTES as usize];
    store_upload(&cwd, "ok.bin", &data).expect("上限ちょうどは受ける");
    data.push(0);
    let err = store_upload(&cwd, "big.bin", &data).expect_err("1 バイト超え");
    assert_eq!(err.0, 413);
    assert!(matches!(err.1, crate::RemoteRefusal::UploadTooLarge(20)));
    assert!(!cwd.join(DIR_NAME).join("big.bin").exists());
}

#[cfg(unix)]
#[test]
fn 置き場がリンクなら書かない() {
    let (tmp, cwd) = work("upload-3055-dirlink");
    let elsewhere = tmp.path().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).expect("リンク先");
    std::os::unix::fs::symlink(&elsewhere, cwd.join(DIR_NAME)).expect("リンク");
    let err = store_upload(&cwd, "a.png", b"x").expect_err("リンクの置き場");
    assert_eq!(err.0, 400);
    assert!(matches!(err.1, crate::RemoteRefusal::UploadDirSymlink));
    assert_eq!(std::fs::read_dir(&elsewhere).expect("リンク先").count(), 0);
}

#[cfg(unix)]
#[test]
fn 書き先の名前が既存のリンクなら断る() {
    let (tmp, cwd) = work("upload-3055-targetlink");
    let dir = cwd.join(DIR_NAME);
    std::fs::create_dir_all(&dir).expect("置き場");
    let outside = tmp.path().join("outside.jpg");
    std::os::unix::fs::symlink(&outside, dir.join("photo.jpg")).expect("リンク");
    let err = store_upload(&cwd, "photo.jpg", b"x").expect_err("リンクの書き先");
    assert_eq!(err.0, 400);
    assert!(matches!(err.1, crate::RemoteRefusal::UploadTargetSymlink));
    assert!(!outside.exists(), "リンクを辿って外へ書かない");
}

#[cfg(unix)]
#[test]
fn gitignoreの名前のリンクを辿って外へ書かない() {
    let (tmp, cwd) = work("upload-3055-gitignore-link");
    let dir = cwd.join(DIR_NAME);
    std::fs::create_dir_all(&dir).expect("置き場");
    let outside = tmp.path().join("outside.txt");
    std::os::unix::fs::symlink(&outside, dir.join(GITIGNORE_NAME)).expect("リンク");
    store_upload(&cwd, "a.png", b"x").expect("受け取る");
    assert!(!outside.exists(), "壊れたリンクの先を作らない");
    assert!(dir
        .join(GITIGNORE_NAME)
        .symlink_metadata()
        .expect("リンク")
        .file_type()
        .is_symlink());
}

/// 実の待ち受けへ `handle_upload` を据えた受け口（認可の層は通さず、受け取りの本体だけを見る）
struct UploadServer {
    endpoint: local_endpoint::Endpoint,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl UploadServer {
    /// `requests` 本だけ受けて抜ける。ペイン 7 の作業ディレクトリを `cwd` にする
    fn start(state: &Path, cwd: &Path, requests: usize) -> Self {
        std::fs::create_dir_all(state).expect("状態の置き場");
        let registry = DeviceRegistry::open(state).expect("レジストリ");
        let (server, endpoint) =
            local_endpoint::bind(&local_endpoint::EndpointSpec::Loopback).expect("bind");
        let ctx = Arc::new(DaemonCtx {
            registry: Mutex::new(registry),
            ts_cli: "tailscale".to_string(),
            admin_token: "test-admin-token".to_string(),
            tmux_socket: "tako-test-3055".to_string(),
            ws_connections: Mutex::new(HashMap::new()),
            base_url: "https://example.tail0000.ts.net".to_string(),
            expected_host: "example.tail0000.ts.net".to_string(),
            endpoint: endpoint.clone(),
            peer_rejects: Mutex::new(PeerRejectState::default()),
            shutdown: Arc::new(AtomicBool::new(false)),
        });
        let mut mapping = PaneMapping::new();
        mapping
            .pane_info
            .insert(7, json!({ "id": 7, "cwd": cwd.display().to_string() }));
        let pane_mapping = Arc::new(RwLock::new(mapping));
        let device = crate::remote_auth::Device {
            id: "nTEST3055".into(),
            name: "phone".into(),
            login: "user@example.com".into(),
            node_name: "phone.tail0000.ts.net".into(),
            role: DeviceRole::Interact,
            created_at: 0,
            last_seen: 0,
        };
        let handle = std::thread::spawn(move || {
            for _ in 0..requests {
                match server.recv_timeout(std::time::Duration::from_secs(10)) {
                    Ok(Some(req)) => handle_upload(
                        req,
                        &ctx,
                        &device,
                        &pane_mapping,
                        crate::remote_http_recv::issue3068_legacy(),
                    ),
                    _ => break,
                }
            }
        });
        Self {
            endpoint,
            handle: Some(handle),
        }
    }

    /// PWA の `client.upload`（`FormData` に `file` と `pane`）と同じ形で 1 件送り、
    /// `(状態コード, 本文の JSON)` を返す
    fn upload(&self, file_name: &str, content: &str) -> (u16, Value) {
        let boundary = "----tako3055boundary";
        let body = format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{file_name}\"\r\n\
             Content-Type: application/octet-stream\r\n\r\n{content}\r\n\
             --{boundary}\r\nContent-Disposition: form-data; name=\"pane\"\r\n\r\n7\r\n\
             --{boundary}--\r\n"
        );
        let raw = format!(
            "POST /api/upload HTTP/1.1\r\nHost: localhost\r\n\
             Content-Type: multipart/form-data; boundary={boundary}\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let resp = local_endpoint::request_raw(
            &self.endpoint,
            &raw,
            Some(std::time::Duration::from_secs(10)),
        )
        .expect("応答");
        let status = resp
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|s| s.parse().ok())
            .expect("ステータス行");
        let payload = resp.split("\r\n\r\n").nth(1).unwrap_or("");
        let value = serde_json::from_str(payload)
            .unwrap_or_else(|_| panic!("本文が JSON ではない: {resp}"));
        (status, value)
    }
}

impl Drop for UploadServer {
    fn drop(&mut self) {
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

/// PWA の `onFilesSelected`（1 回の選択で選んだファイルを 1 件ずつ `client.upload` で送り、返った `path` を
/// 改行で入力欄へ入れる）と同じ順で、同じ名前の 2 件を受け口へ送る。入力欄へ入るパスが互いに違い、
/// どちらも実際に在るファイルを指す（修正前は同じパスが 2 行入り、1 件目の中身は消えていた）
#[test]
fn issue3055_同じ名前を続けて送ると返るpathが互いに違う() {
    let (tmp, cwd) = work("upload-3055-http");
    let server = UploadServer::start(&tmp.path().join("state"), &cwd, 2);
    let (s1, v1) = server.upload("README.md", "from-a");
    let (s2, v2) = server.upload("README.md", "from-b");
    drop(server);
    assert_eq!((s1, s2), (200, 200), "{v1} / {v2}");
    let paths: Vec<String> = [&v1, &v2]
        .iter()
        .map(|v| v["path"].as_str().expect("path").to_string())
        .collect();
    assert_eq!(
        paths,
        vec![
            format!("{DIR_NAME}/README.md"),
            format!("{DIR_NAME}/README-2.md")
        ],
        "PWA が入力欄へ入れるパスが互いに違う"
    );
    assert_eq!(
        std::fs::read_to_string(cwd.join(&paths[0])).expect("1 件目"),
        "from-a"
    );
    assert_eq!(
        std::fs::read_to_string(cwd.join(&paths[1])).expect("2 件目"),
        "from-b"
    );
    assert_eq!(v2["size"], 6);
    assert_eq!(
        names_in(&cwd),
        vec![".gitignore", "README-2.md", "README.md"]
    );
}
