//! ファイルの**書き込み** API を実 HTTP で通す e2e（#1084 / #1085）
//!
//! `handle_files_request` を実 `tiny_http::Server` に載せ、実ファイル木へ
//! 本物の `PUT` / `POST` を流す。tako app（IPC）は下の `FakeApp` に置き換える。
//!
//! # `FakeApp` は何を模しているか（そして何を模していないか）
//!
//! 模しているのは **daemon が依存している契約**だけ:
//!
//! - `PreviewEdit { enabled: Some(true) }` は編集セッションが無いときだけ作り、
//!   そのとき**ディスクの内容を基準（baseline）として覚える**
//! - `PreviewSave` は書く前にディスクと baseline を突き合わせ、違っていれば
//!   **書かずにエラー**（`TextBuffer::save` の `ExternalChanged`）
//! - `PreviewEdit { enabled: Some(false) }` は dirty でなければセッションを捨てる
//! - SSH 先は `open-file` の取得で**基準が進み**、押し出せなければ退避される（#966）
//!
//! 編集セッションの中身（全文の差し替え・BOM・基準との突き合わせ・書き込み）は app と同じ
//! `TextBuffer` をそのまま使う（#3192。文字列で模すと、BOM の付け直しのように app が本文へ
//! 手を入れるところで daemon の見込みとずれても気づけない）。
//!
//! 模していないのは GUI の見た目と実 SFTP。「Mac 側のプレビューに実際に反映されるか」は
//! 隔離 GUI + 実 dispatch で別に確かめる（この e2e の役目は
//! **daemon 側の認可と競合判定の回帰を CI で止めること**）。

use serde_json::{json, Value};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use tako_control::protocol::Request;
use tako_control::remote_files;
use tako_core::text_edit::TextBuffer;

// ---------------------------------------------------------------------------
// tako app のスタブ
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct FakePane {
    id: u64,
    /// プレビューしているローカルのパス（SSH 先は写しのパス）
    path: PathBuf,
    mode: String,
    editing: bool,
    /// 編集セッション（app と同じ編集バッファ）
    edit: Option<TextBuffer>,
    /// SSH 由来なら (host, リモートの絶対パス)
    remote: Option<(String, String)>,
    read_only: bool,
}

impl FakePane {
    fn dirty(&self) -> bool {
        self.edit.as_ref().is_some_and(TextBuffer::dirty)
    }
}

#[derive(Default)]
struct FakeAppState {
    panes: Vec<FakePane>,
    next_pane: u64,
    /// 押し出せていない保存（host, remote path, kind, error, **退避した内容**）。
    /// 実装は `remote_fs` の pending ストアへ内容ごと退避するので、
    /// 送り直しはペインのバッファではなく**これ**を送る（編集セッションは
    /// 保存が終わった時点で捨てられているため）
    pending: Vec<(String, String, String, String, Vec<u8>)>,
    /// SSH 先が落ちている（押し出しが失敗して退避される）
    disconnected: bool,
    /// 取得だけが失敗する（取り直しの直後に回線が戻った状況を作る）
    fetch_down: bool,
    /// リモート側の内容を横から書き換えた分（競合の実測用）
    remote_files: std::collections::HashMap<String, Vec<u8>>,
    /// `open-file` で取り込んだ時点の内容（#966 の baseline）
    remote_baseline: std::collections::HashMap<String, Vec<u8>>,
    /// 保存時整形が ON（連続する空白 2 つを 1 つへ縮める整形として模す）
    format_on_save: bool,
    /// 記録用: 呼ばれた Request の action 名
    calls: Vec<String>,
}

struct FakeApp {
    state: Mutex<FakeAppState>,
    /// ローカルのツリールート
    root: PathBuf,
    /// SFTP の写しの置き場
    cache: PathBuf,
    /// ツリーに出ている SSH 先（host, remote path）
    ssh_roots: Vec<(String, String)>,
}

impl FakeApp {
    fn roots_payload(&self) -> Value {
        json!({
            "tabs": [{
                "tab": 1,
                "title": "作業",
                "roots": [self.root.display().to_string()],
            }]
        })
    }

    fn remote_list_payload(&self) -> Value {
        let folders: Vec<Value> = self
            .ssh_roots
            .iter()
            .map(|(host, path)| {
                json!({
                    "host": host,
                    "path": path,
                    "label": format!("{host}:{path}"),
                    "state": "loaded",
                    "connected": !self.state.lock().unwrap().disconnected,
                    "origin": "explicit",
                    "placement": "leading",
                })
            })
            .collect();
        if folders.is_empty() {
            return json!({ "tabs": [], "loading_files": [] });
        }
        json!({
            "tabs": [{ "tab": 1, "title": "作業", "remote_folders": folders }],
            "loading_files": [],
        })
    }

    fn list_payload(&self) -> Value {
        let st = self.state.lock().unwrap();
        let panes: Vec<Value> = st
            .panes
            .iter()
            .map(|p| {
                json!({
                    "id": p.id,
                    "preview": {
                        "path": p.path.display().to_string(),
                        "mode": p.mode,
                        "editing": p.editing,
                        "dirty": p.dirty(),
                        // #966 のリモート由来の紐付け（実 dispatch と同じ形）
                        "remote": p.remote.as_ref().map(|(h, rp)| json!({
                            "host": h,
                            "path": rp,
                            "label": format!("{h}:{rp}"),
                            "state": "idle",
                            "read_only": p.read_only,
                            "pending_write": false,
                        })),
                    },
                })
            })
            .collect();
        json!({ "tabs": [{ "id": 1, "title": "作業", "panes": panes }] })
    }

    fn mode_for(path: &Path) -> String {
        match path.extension().and_then(|e| e.to_str()) {
            Some("md") => "markdown".to_string(),
            Some("png") | Some("jpg") => "image".to_string(),
            Some("pdf") => "pdf".to_string(),
            _ => "code".to_string(),
        }
    }

    /// `OpenFile` 相当（既にそのパスを出しているペインがあれば再利用）
    fn open_file(&self, path: &Path, remote: Option<(String, String)>, read_only: bool) -> Value {
        let mut st = self.state.lock().unwrap();
        if let Some(p) = st.panes.iter().find(|p| p.path == path) {
            let (id, mode) = (p.id, p.mode.clone());
            return json!({ "tab": 1, "pane": id, "path": path.display().to_string(), "mode": mode, "created": false });
        }
        st.next_pane += 1;
        let id = st.next_pane;
        let mode = Self::mode_for(path);
        st.panes.push(FakePane {
            id,
            path: path.to_path_buf(),
            mode: mode.clone(),
            editing: false,
            edit: None,
            remote,
            read_only,
        });
        json!({ "tab": 1, "pane": id, "path": path.display().to_string(), "mode": mode, "created": true })
    }

    /// #966 の `save_file` 相当（内容そのものでの競合検知 + 退避）
    fn push_remote(&self, host: &str, path: &str, bytes: &[u8]) -> Result<(), String> {
        let key = format!("{host}:{path}");
        let mut st = self.state.lock().unwrap();
        if st.disconnected {
            let err = "ssh: connect to host port 22: Operation timed out".to_string();
            st.pending.push((
                host.to_string(),
                path.to_string(),
                "unreachable".to_string(),
                err.clone(),
                bytes.to_vec(),
            ));
            return Err(err);
        }
        let current = st.remote_files.get(&key).cloned().unwrap_or_default();
        let baseline = st.remote_baseline.get(&key).cloned();
        match baseline {
            Some(base) if base != current => {
                let err = "リモート側の内容が開いた時点と違う".to_string();
                st.pending.push((
                    host.to_string(),
                    path.to_string(),
                    "conflict".to_string(),
                    err.clone(),
                    bytes.to_vec(),
                ));
                Err(err)
            }
            _ => {
                st.remote_files.insert(key.clone(), bytes.to_vec());
                st.remote_baseline.insert(key, bytes.to_vec());
                Ok(())
            }
        }
    }

    fn handle(&self, req: Request) -> Result<Value, String> {
        match req {
            Request::TreeFolder { ref action, .. } if action == "roots" => {
                self.state.lock().unwrap().calls.push("roots".into());
                Ok(self.roots_payload())
            }
            Request::List => {
                self.state.lock().unwrap().calls.push("list".into());
                Ok(self.list_payload())
            }
            Request::OpenFile { ref path, .. } => {
                self.state.lock().unwrap().calls.push("open_file".into());
                Ok(self.open_file(Path::new(path), None, false))
            }
            Request::PreviewEdit { pane, enabled } => {
                self.state.lock().unwrap().calls.push("preview_edit".into());
                let pane = pane.ok_or("pane が要る")?;
                let mut st = self.state.lock().unwrap();
                let p = st
                    .panes
                    .iter_mut()
                    .find(|p| p.id == pane)
                    .ok_or("プレビューペインではない")?;
                match enabled {
                    Some(true) => {
                        if p.read_only {
                            return Err("リモート側が読み取り専用".into());
                        }
                        if p.edit.is_none() {
                            p.edit = Some(TextBuffer::open(&p.path).map_err(|e| e.to_string())?);
                        }
                        p.editing = true;
                    }
                    Some(false) => {
                        p.editing = false;
                        if !p.dirty() {
                            p.edit = None;
                        }
                    }
                    None => {}
                }
                Ok(json!({ "pane": p.id, "editing": p.editing, "dirty": p.dirty() }))
            }
            Request::PreviewApply { pane, text } => {
                self.state
                    .lock()
                    .unwrap()
                    .calls
                    .push("preview_apply".into());
                let pane = pane.ok_or("pane が要る")?;
                let mut st = self.state.lock().unwrap();
                let p = st
                    .panes
                    .iter_mut()
                    .find(|p| p.id == pane)
                    .ok_or("プレビューペインではない")?;
                p.edit
                    .as_mut()
                    .ok_or("編集モードを開始していない")?
                    .set_text(text);
                Ok(json!({ "pane": p.id, "editing": p.editing, "dirty": p.dirty() }))
            }
            Request::PreviewSave { pane, force } => {
                // スマホの保存は外部変更を踏み越えない（検証子で守る経路。#1659 の force は使わない）
                assert!(!force, "スマホからの保存が force を立てた");
                self.state.lock().unwrap().calls.push("preview_save".into());
                let pane = pane.ok_or("pane が要る")?;
                // ローカルのファイル（SSH 先は写し）へ書くところ
                let (body, remote, formatted) = {
                    let mut st = self.state.lock().unwrap();
                    let format_on_save = st.format_on_save;
                    let p = st
                        .panes
                        .iter_mut()
                        .find(|p| p.id == pane)
                        .ok_or("プレビューペインではない")?;
                    let remote = p.remote.clone();
                    let edit = p.edit.as_mut().ok_or("編集モードを開始していない")?;
                    // 保存時整形（#1683）。app は SSH 先のファイルでは挟まない
                    let formatted = (format_on_save && remote.is_none()).then(|| {
                        let tidy = edit.text().replace("  ", " ");
                        let changed = tidy != edit.text();
                        edit.set_text(tidy);
                        changed
                    });
                    edit.save().map_err(|e| e.to_string())?;
                    (edit.file_text().into_owned(), remote, formatted)
                };
                // #966: リモート由来なら**リモートへ書けるまでが保存**
                let mut out =
                    json!({ "pane": pane, "editing": true, "dirty": false, "saved": true });
                if let Some(changed) = formatted {
                    let status = if changed { "formatted" } else { "unchanged" };
                    out["format"] = json!({ "status": status });
                }
                if let Some((host, rpath)) = remote {
                    self.push_remote(&host, &rpath, body.as_bytes())?;
                    out["remote"] = json!({
                        "host": host,
                        "path": rpath,
                        "label": format!("{host}:{rpath}"),
                        "state": "saved",
                        "read_only": false,
                        "pending_write": false,
                        "bytes": body.len(),
                        "conflict_checked": true,
                    });
                }
                Ok(out)
            }
            Request::RemoteFolder {
                ref action,
                ref host,
                ref path,
                ..
            } => {
                self.state
                    .lock()
                    .unwrap()
                    .calls
                    .push(format!("remote_folder:{action}"));
                match action.as_str() {
                    "list" => Ok(self.remote_list_payload()),
                    "ls" => {
                        let host = host.clone().ok_or("host が要る")?;
                        let dir = path.clone().ok_or("path が要る")?;
                        let st = self.state.lock().unwrap();
                        let prefix = format!("{host}:{}/", dir.trim_end_matches('/'));
                        let mut entries: Vec<Value> = Vec::new();
                        for key in st.remote_files.keys() {
                            if let Some(rest) = key.strip_prefix(&prefix) {
                                if rest.contains('/') {
                                    continue;
                                }
                                entries.push(json!({
                                    "name": rest,
                                    "path": format!("{}/{rest}", dir.trim_end_matches('/')),
                                    "kind": "file",
                                    "size": st.remote_files[key].len(),
                                }));
                            }
                        }
                        entries.sort_by_key(|e| e["name"].as_str().unwrap_or_default().to_string());
                        Ok(json!({ "host": host, "path": dir, "entries": entries }))
                    }
                    "open-file" => {
                        let host = host.clone().ok_or("host が要る")?;
                        let rpath = path.clone().ok_or("path が要る")?;
                        // 相手へ届かなければ**取得も失敗する**（実 SFTP と同じ。
                        // ここを成功させると「切断中の保存」の経路がテストされない）
                        let st = self.state.lock().unwrap();
                        let down = st.disconnected || st.fetch_down;
                        drop(st);
                        if down {
                            return Err(
                                "ssh: connect to host port 22: Operation timed out".to_string()
                            );
                        }
                        let key = format!("{host}:{rpath}");
                        let bytes = {
                            let st = self.state.lock().unwrap();
                            st.remote_files
                                .get(&key)
                                .cloned()
                                .ok_or_else(|| "そのファイルは無い".to_string())?
                        };
                        // 取得のたびに基準が進む（実装と同じ = 読み直せば競合が解ける）
                        let local = self.cache.join(remote_files::root_id_of(&key));
                        std::fs::create_dir_all(&self.cache).map_err(|e| format!("{e}"))?;
                        std::fs::write(&local, &bytes).map_err(|e| format!("{e}"))?;
                        self.state
                            .lock()
                            .unwrap()
                            .remote_baseline
                            .insert(key.clone(), bytes.clone());
                        let read_only = rpath.ends_with(".ro");
                        let mut out =
                            self.open_file(&local, Some((host.clone(), rpath.clone())), read_only);
                        // ペインのプレビュー種別はリモートの名前で決まる
                        // （写しの名前は `<hash>-<元の名前>` なので拡張子が残る）
                        if let Some(pane) = out["pane"].as_u64() {
                            let mut st = self.state.lock().unwrap();
                            if let Some(p) = st.panes.iter_mut().find(|p| p.id == pane) {
                                p.mode = FakeApp::mode_for(Path::new(&rpath));
                                p.read_only = read_only;
                            }
                        }
                        // **実装と同じ罠を再現する**: `remote_open_file_fetched` は
                        // 応答の `mode` を `ls -la` の権限欄で**上書きする**ので、
                        // これをプレビュー種別として読むと必ず「テキストではない」に
                        // なる（#1085 の実 SSH 検証で踏んだ。スタブが素直な値を
                        // 返していたぶんテストが素通りしていた）
                        out["mode"] = json!(if read_only {
                            "-r--r--r--"
                        } else {
                            "-rw-r--r--"
                        });
                        out["host"] = json!(host);
                        out["remote_path"] = json!(rpath);
                        out["cached_path"] = json!(local.display().to_string());
                        out["read_only"] = json!(read_only);
                        out["size"] = json!(bytes.len());
                        out["pending_write"] = json!(self
                            .state
                            .lock()
                            .unwrap()
                            .pending
                            .iter()
                            .any(|(h, p, _, _, _)| h == &host && p == &rpath));
                        Ok(out)
                    }
                    "pending" => {
                        let st = self.state.lock().unwrap();
                        let entries: Vec<Value> = st
                            .pending
                            .iter()
                            .filter(|(h, _, _, _, _)| {
                                host.as_deref().map(|x| x == h).unwrap_or(true)
                            })
                            .filter(|(_, p, _, _, _)| {
                                path.as_deref().map(|x| x == p).unwrap_or(true)
                            })
                            .map(|(h, p, kind, err, body)| {
                                json!({
                                    "host": h,
                                    "path": p,
                                    "label": format!("{h}:{p}"),
                                    "kind": kind,
                                    "error": err,
                                    "at": 0,
                                    "attempts": 1,
                                    "size": body.len(),
                                })
                            })
                            .collect();
                        Ok(json!({ "pending": entries }))
                    }
                    "push" => {
                        // 送り直す対象と**退避してあった内容**（実装と同じ経路）
                        let targets: Vec<(String, String, Vec<u8>)> = {
                            let st = self.state.lock().unwrap();
                            st.pending
                                .iter()
                                .filter(|(h, _, _, _, _)| {
                                    host.as_deref().map(|x| x == h).unwrap_or(true)
                                })
                                .filter(|(_, p, _, _, _)| {
                                    path.as_deref().map(|x| x == p).unwrap_or(true)
                                })
                                .map(|(h, p, _, _, body)| (h.clone(), p.clone(), body.clone()))
                                .collect()
                        };
                        if targets.is_empty() {
                            return Err("押し出せていない保存はありません".into());
                        }
                        let mut pushed = 0;
                        for (h, p, body) in &targets {
                            // 退避を消してから送る（実装と同じ順。失敗すれば
                            // `push_remote` が退避を作り直す）
                            self.state
                                .lock()
                                .unwrap()
                                .pending
                                .retain(|(ph, pp, _, _, _)| !(ph == h && pp == p));
                            self.push_remote(h, p, body)?;
                            pushed += 1;
                        }
                        Ok(json!({ "pushed": pushed }))
                    }
                    other => Err(format!("不明な action: {other}")),
                }
            }
            other => Err(format!("スタブが受けていない Request: {other:?}")),
        }
    }
}

// ---------------------------------------------------------------------------
// 実 HTTP のハーネス
// ---------------------------------------------------------------------------

struct Harness {
    dir: PathBuf,
    port: u16,
    app: Arc<FakeApp>,
    root_id: String,
    audit: Arc<Mutex<Vec<(String, Value)>>>,
    stop: Arc<std::sync::atomic::AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl Harness {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "tako-1084-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let root = dir.join("workspace");
        std::fs::create_dir_all(root.join("docs")).expect("docs");
        std::fs::write(root.join("note.txt"), "1 行目\n").expect("note");
        std::fs::write(root.join("readme.md"), "# 見出し\n").expect("readme");
        std::fs::write(root.join("shot.png"), [0x89, 0x50, 0x4e, 0x47]).expect("png");
        std::fs::write(root.join("blob.bin"), [0u8, 1, 2, 3]).expect("bin");

        let app = Arc::new(FakeApp {
            state: Mutex::new(FakeAppState {
                remote_files: [
                    (
                        "linuxbox:/srv/app/config.toml".to_string(),
                        b"port = 8080\n".to_vec(),
                    ),
                    (
                        "linuxbox:/srv/app/notes.md".to_string(),
                        "# リモート\n".as_bytes().to_vec(),
                    ),
                    ("linuxbox:/srv/app/locked.ro".to_string(), b"ro\n".to_vec()),
                    ("winbox:/C:/work/app.txt".to_string(), b"windows\n".to_vec()),
                ]
                .into_iter()
                .collect(),
                ..Default::default()
            }),
            root: root.clone(),
            cache: dir.join("remote-cache"),
            ssh_roots: vec![
                ("linuxbox".to_string(), "/srv/app".to_string()),
                ("winbox".to_string(), "/C:/work".to_string()),
            ],
        });
        let root_id = remote_files::roots_from_payload(&app.roots_payload())[0]
            .id
            .clone();

        let server = tiny_http::Server::http("127.0.0.1:0").expect("HTTP サーバー");
        let port = server.server_addr().to_ip().expect("ip").port();
        let audit: Arc<Mutex<Vec<(String, Value)>>> = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));

        let app_thread = Arc::clone(&app);
        let audit_thread = Arc::clone(&audit);
        let stop_thread = Arc::clone(&stop);
        let handle = std::thread::spawn(move || {
            while !stop_thread.load(std::sync::atomic::Ordering::Relaxed) {
                let Ok(Some(request)) = server.recv_timeout(std::time::Duration::from_millis(50))
                else {
                    continue;
                };
                let url = request.url().to_string();
                let path = url.split('?').next().unwrap_or("").to_string();
                let app_ref = Arc::clone(&app_thread);
                let audit_ref = Arc::clone(&audit_thread);
                let deps = remote_files::FilesDeps {
                    send: &move |req| app_ref.handle(req),
                    audit: &|event, extra| {
                        audit_ref.lock().unwrap().push((event.to_string(), extra));
                    },
                    cors: Vec::new(),
                    // #1451: この器は #1079 の見え方（ツリー配下だけ）を固定するので
                    // **Interact** で回す。全体閲覧は Manage 以上でしか出ない
                    role: tako_control::remote_auth::DeviceRole::Interact,
                };
                remote_files::handle_files_request(request, &path, &url, &deps);
            }
        });

        Self {
            dir,
            port,
            app,
            root_id,
            audit,
            stop,
            handle: Some(handle),
        }
    }

    fn request(&self, method: &str, target: &str, body: Option<&str>) -> (u16, Vec<u8>) {
        use std::io::Write as _;
        let mut sock = std::net::TcpStream::connect(("127.0.0.1", self.port)).expect("connect");
        sock.set_read_timeout(Some(std::time::Duration::from_secs(10)))
            .ok();
        let body = body.unwrap_or("");
        write!(
            sock,
            "{method} {target} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .expect("送信");
        let mut raw = Vec::new();
        sock.read_to_end(&mut raw).expect("受信");
        let split = raw
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .expect("ヘッダ終端");
        let head = String::from_utf8_lossy(&raw[..split]).to_string();
        let status: u16 = head
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|s| s.parse().ok())
            .expect("ステータス行");
        (status, raw[split + 4..].to_vec())
    }

    fn json(&self, method: &str, target: &str, body: Option<&str>) -> (u16, Value) {
        let (status, raw) = self.request(method, target, body);
        (status, serde_json::from_slice(&raw).unwrap_or(Value::Null))
    }

    fn get(&self, target: &str) -> (u16, Value) {
        self.json("GET", target, None)
    }

    /// ローカルのファイルを読んで (etag, 本文) を返す
    fn read(&self, rel: &str) -> (String, String) {
        let (status, body) = self.get(&format!(
            "/api/files/content?root={}&path={}",
            self.root_id,
            urlencode(rel)
        ));
        assert_eq!(status, 200, "読み出し: {body}");
        (
            body["etag"].as_str().unwrap_or_default().to_string(),
            body["text"].as_str().unwrap_or_default().to_string(),
        )
    }

    fn put(&self, rel: &str, text: &str, etag: &str) -> (u16, Value) {
        self.json(
            "PUT",
            &format!(
                "/api/files/content?root={}&path={}",
                self.root_id,
                urlencode(rel)
            ),
            Some(&json!({ "text": text, "etag": etag }).to_string()),
        )
    }

    fn ssh_root_id(&self, host: &str) -> String {
        remote_files::ssh_roots_from_payload(&self.app.remote_list_payload())
            .into_iter()
            .find(|r| r.host == host)
            .map(|r| r.id)
            .expect("SSH 先ルート")
    }

    fn disk(&self, rel: &str) -> String {
        std::fs::read_to_string(self.dir.join("workspace").join(rel)).expect("実ファイル")
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
        assert!(
            self.dir.starts_with(std::env::temp_dir()),
            "一時ディレクトリ配下以外は消さない"
        );
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn urlencode(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'/') {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------
// #1084 受け入れ条件 1: 編集 → 保存 → 反映
// ---------------------------------------------------------------------------

#[test]
fn 実httpで編集して保存するとファイルとプレビューへ反映される() {
    let h = Harness::new("save");
    let (etag, text) = h.read("note.txt");
    assert_eq!(text, "1 行目\n");

    let (status, body) = h.put("note.txt", "1 行目\n2 行目を足した\n", &etag);
    assert_eq!(status, 200, "保存できる: {body}");
    assert_eq!(body["saved"].as_bool(), Some(true));
    assert_eq!(
        body["dirty"].as_bool(),
        Some(false),
        "保存後は未保存が残らない"
    );
    // 実ファイルが書き換わっている（「書けるまで成功と言わない」）
    assert_eq!(h.disk("note.txt"), "1 行目\n2 行目を足した\n");

    // PC 側の編集経路を通っている（PreviewEdit → Apply → Save の順）
    let calls = h.app.state.lock().unwrap().calls.clone();
    let seq: Vec<&str> = calls
        .iter()
        .map(String::as_str)
        .filter(|c| c.starts_with("preview_"))
        .collect();
    assert_eq!(
        seq,
        vec![
            "preview_edit",
            "preview_edit",
            "preview_apply",
            "preview_save",
            "preview_edit"
        ],
        "状態照会 → 編集 ON → 適用 → 保存 → 編集 OFF: {calls:?}"
    );
    // Mac 側のプレビューがそのファイルを出している
    // （**ロックはここで手放す**: 掴んだまま HTTP を投げるとサーバースレッドが
    //   同じ Mutex を待って自分で詰まる）
    let pane = body["pane"].as_u64().expect("ペイン");
    {
        let st = h.app.state.lock().unwrap();
        let p = st.panes.iter().find(|p| p.id == pane).expect("ペイン実在");
        assert!(p.path.ends_with("note.txt"));
        assert!(!p.editing, "スマホからの保存で編集モードのまま残さない");
    }

    // 応答の検証子で続けて保存できる（読み直さずに 2 回目が通る）
    let etag2 = body["etag"].as_str().expect("新しい検証子").to_string();
    let (status, body) = h.put("note.txt", "3 行目\n", &etag2);
    assert_eq!(status, 200, "続けて保存できる: {body}");
    assert_eq!(h.disk("note.txt"), "3 行目\n");
}

#[test]
fn 保存はmacのプレビューペインを新しく奪わない() {
    let h = Harness::new("reuse");
    let (etag, _) = h.read("note.txt");
    let (status, first) = h.put("note.txt", "a\n", &etag);
    assert_eq!(status, 200);
    let pane = first["pane"].as_u64().expect("ペイン");

    // 2 回目は同じペインを使う（`OpenFile` を呼び直してレイアウトを触らない）
    let (etag2, _) = h.read("note.txt");
    let (status, second) = h.put("note.txt", "b\n", &etag2);
    assert_eq!(status, 200);
    assert_eq!(second["pane"].as_u64(), Some(pane), "同じペインを使い回す");
    assert_eq!(
        h.app.state.lock().unwrap().panes.len(),
        1,
        "ペインが増えない"
    );
    let opens = h
        .app
        .state
        .lock()
        .unwrap()
        .calls
        .iter()
        .filter(|c| *c == "open_file")
        .count();
    assert_eq!(opens, 1, "OpenFile は最初の 1 回だけ");
}

// ---------------------------------------------------------------------------
// #1084 受け入れ条件 2: 競合時に上書きしない
// ---------------------------------------------------------------------------

#[test]
fn 実httpで競合したら上書きせず409を返す() {
    let h = Harness::new("conflict");
    let (etag, _) = h.read("note.txt");

    // スマホが読んだあとに Mac 側（他の誰か）が書き換えた
    std::fs::write(h.dir.join("workspace").join("note.txt"), "他で変更\n").expect("横から変更");

    let (status, body) = h.put("note.txt", "スマホの編集\n", &etag);
    assert_eq!(status, 409, "競合は 409: {body}");
    assert_eq!(body["kind"].as_str(), Some("conflict"));
    // **1 バイトも上書きしていない**
    assert_eq!(
        h.disk("note.txt"),
        "他で変更\n",
        "他の変更を踏み潰していない"
    );
    // 編集セッションも作られていない（Mac 側の状態を変えない）
    assert!(
        h.app.state.lock().unwrap().panes.iter().all(|p| !p.editing),
        "競合のときは編集モードにしない"
    );

    // 読み直せば保存できる（次の一手が実際に通る）
    let (etag2, text) = h.read("note.txt");
    assert_eq!(text, "他で変更\n");
    let (status, _) = h.put("note.txt", "読み直して編集\n", &etag2);
    assert_eq!(status, 200);
    assert_eq!(h.disk("note.txt"), "読み直して編集\n");
}

#[test]
fn 検証子が無ければ書かない() {
    let h = Harness::new("noetag");
    let target = format!("/api/files/content?root={}&path=note.txt", h.root_id);
    for body in [
        json!({ "text": "x\n" }).to_string(),
        json!({ "text": "x\n", "etag": "" }).to_string(),
    ] {
        let (status, out) = h.json("PUT", &target, Some(&body));
        assert_eq!(status, 400, "{out}");
        assert_eq!(out["kind"].as_str(), Some("missing_etag"));
    }
    // 形が違う検証子も競合として扱う（当てずっぽうで上書きさせない）
    let (status, out) = h.json(
        "PUT",
        &target,
        Some(&json!({ "text": "x\n", "etag": "0-0000000000000000" }).to_string()),
    );
    assert_eq!(status, 409, "{out}");
    assert_eq!(out["kind"].as_str(), Some("conflict"));
    assert_eq!(h.disk("note.txt"), "1 行目\n", "書かれていない");
}

#[test]
fn mac側に未保存の編集があれば踏み潰さない() {
    let h = Harness::new("busy");
    let (etag, _) = h.read("note.txt");
    // Mac 側で編集中（未保存）にする
    let opened = h
        .app
        .open_file(&h.dir.join("workspace").join("note.txt"), None, false);
    let pane = opened["pane"].as_u64().expect("ペイン");
    h.app
        .handle(Request::PreviewEdit {
            pane: Some(pane),
            enabled: Some(true),
        })
        .expect("編集 ON");
    h.app
        .handle(Request::PreviewApply {
            pane: Some(pane),
            text: "Mac で書きかけ\n".into(),
        })
        .expect("適用");

    let (status, body) = h.put("note.txt", "スマホの編集\n", &etag);
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["kind"].as_str(), Some("busy_editing"));
    assert_eq!(h.disk("note.txt"), "1 行目\n", "ディスクも変えない");
    // Mac 側の書きかけが残っている
    let st = h.app.state.lock().unwrap();
    let p = st.panes.iter().find(|p| p.id == pane).expect("ペイン");
    let edit = p.edit.as_ref().expect("編集セッション");
    assert_eq!(edit.text(), "Mac で書きかけ\n");
    drop(st);
}

// ---------------------------------------------------------------------------
// #1084: 書けないものは書かない
// ---------------------------------------------------------------------------

#[test]
fn テキストでないものは編集を断る() {
    let h = Harness::new("nottext");
    // バイナリは読み出しの時点で検証子が付かない → 書き込みも通らない
    let (status, body) = h.get(&format!(
        "/api/files/content?root={}&path=blob.bin",
        h.root_id
    ));
    assert_eq!(status, 200);
    assert_eq!(body["binary"].as_bool(), Some(true));
    assert!(body["etag"].is_null());

    let (status, body) = h.put("blob.bin", "text\n", "0-0000000000000000");
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["kind"].as_str(), Some("not_text"));

    // 画像はテキストとして読めるとしても種別で断る（プレビューが壊れない）
    let (status, body) = h.put("shot.png", "text\n", "0-0000000000000000");
    assert!(matches!(status, 400 | 409), "{status}: {body}");
}

#[test]
fn ツリー外への書き込みは全部403() {
    let h = Harness::new("denywrite");
    let attacks = [
        "../escaped.txt",
        "docs/../../escaped.txt",
        "/etc/passwd",
        "C:/Windows/x.txt",
        "docs/C:/x.txt",
        "\\\\server\\share",
    ];
    for rel in attacks {
        let (status, body) = h.put(rel, "侵入\n", "0-0000000000000000");
        assert_eq!(status, 403, "{rel} は 403: {body}");
    }
    // 未知のルートも 403
    let (status, body) = h.json(
        "PUT",
        "/api/files/content?root=deadbeef0000&path=note.txt",
        Some(&json!({ "text": "x", "etag": "1-1" }).to_string()),
    );
    assert_eq!(status, 403, "{body}");
    // 1 つも書かれていない
    assert_eq!(h.disk("note.txt"), "1 行目\n");
    assert!(!h.dir.join("escaped.txt").exists());
}

#[test]
fn 受け持つパスの違うメソッドは405() {
    let h = Harness::new("method");
    let (status, body) = h.json("PUT", "/api/files", Some("{}"));
    assert_eq!(status, 405, "{body}");
    assert_eq!(body["kind"].as_str(), Some("method_not_allowed"));
}

#[test]
fn 監査にはパスが載らない() {
    let h = Harness::new("audit");
    let (etag, _) = h.read("note.txt");
    h.put("note.txt", "x\n", &etag);
    h.put("note.txt", "y\n", "0-0000000000000000");
    let rows = h.audit.lock().unwrap().clone();
    assert!(rows.len() >= 3, "監査行が出ている: {rows:?}");
    let kinds: Vec<String> = rows
        .iter()
        .map(|(_, v)| v["kind"].as_str().unwrap_or_default().to_string())
        .collect();
    assert!(kinds.contains(&"write".to_string()), "{kinds:?}");
    assert!(kinds.contains(&"write_denied".to_string()), "{kinds:?}");
    let dumped =
        serde_json::to_string(&rows.iter().map(|(_, v)| v).collect::<Vec<_>>()).expect("JSON");
    for leak in ["note.txt", "workspace", "1 行目"] {
        assert!(
            !dumped.contains(leak),
            "監査に {leak} が漏れている: {dumped}"
        );
    }
}

// ---------------------------------------------------------------------------
// #1085 受け入れ条件 1: SSH 先のプレビュー・編集・アップロード
// ---------------------------------------------------------------------------

#[test]
fn ssh先のルートが一覧に並ぶ() {
    let h = Harness::new("sshroots");
    let (status, body) = h.get("/api/files");
    assert_eq!(status, 200, "{body}");
    let roots = body["roots"].as_array().expect("ルート一覧");
    // SSH 先（placement=leading）→ ローカル の順（#1041 の並びを app の答えのまま使う）
    assert_eq!(roots.len(), 3, "{roots:?}");
    assert_eq!(roots[0]["ssh"].as_bool(), Some(true));
    assert_eq!(roots[0]["host"].as_str(), Some("linuxbox"));
    assert_eq!(roots[0]["name"].as_str(), Some("app"));
    assert_eq!(roots[1]["host"].as_str(), Some("winbox"));
    assert_eq!(roots[2]["ssh"].as_bool(), Some(false), "ローカルは後ろ");
    assert_eq!(roots[2]["name"].as_str(), Some("workspace"));
}

#[test]
fn ssh先のディレクトリとファイルが読める() {
    let h = Harness::new("sshread");
    let id = h.ssh_root_id("linuxbox");

    let (status, body) = h.get(&format!("/api/files?root={id}&path="));
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["ssh"].as_bool(), Some(true));
    assert_eq!(body["host"].as_str(), Some("linuxbox"));
    let names: Vec<&str> = body["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .filter_map(|e| e["name"].as_str())
        .collect();
    assert!(names.contains(&"config.toml"), "{names:?}");

    let (status, body) = h.get(&format!("/api/files/content?root={id}&path=config.toml"));
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["text"].as_str(), Some("port = 8080\n"));
    assert_eq!(body["ssh"].as_bool(), Some(true));
    assert!(body["etag"].as_str().is_some(), "検証子が載る");
    assert_eq!(body["read_only"].as_bool(), Some(false));

    // Windows の相手（`/C:/...`）も同じ形で読める
    let win = h.ssh_root_id("winbox");
    let (status, body) = h.get(&format!("/api/files/content?root={win}&path=app.txt"));
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["text"].as_str(), Some("windows\n"));
}

#[test]
fn ssh先のファイルを編集して押し出せる() {
    let h = Harness::new("sshwrite");
    let id = h.ssh_root_id("linuxbox");
    let (status, read) = h.get(&format!("/api/files/content?root={id}&path=config.toml"));
    assert_eq!(status, 200, "{read}");
    let etag = read["etag"].as_str().expect("検証子").to_string();

    let (status, body) = h.json(
        "PUT",
        &format!("/api/files/content?root={id}&path=config.toml"),
        Some(&json!({ "text": "port = 9090\n", "etag": etag }).to_string()),
    );
    assert_eq!(status, 200, "押し出せる: {body}");
    assert_eq!(body["saved"].as_bool(), Some(true));
    // #966 の書き戻し状態が応答に載る（ローカルの写しへ書けただけでは成功と言わない）
    assert_eq!(body["remote"]["state"].as_str(), Some("saved"));
    assert_eq!(body["remote"]["conflict_checked"].as_bool(), Some(true));
    // リモート側の実体が書き換わっている
    assert_eq!(
        h.app
            .state
            .lock()
            .unwrap()
            .remote_files
            .get("linuxbox:/srv/app/config.toml")
            .map(|b| String::from_utf8_lossy(b).to_string()),
        Some("port = 9090\n".to_string())
    );
}

#[test]
fn ssh先の競合は上書きせず読み直しへ倒す() {
    let h = Harness::new("sshconflict");
    let id = h.ssh_root_id("linuxbox");
    let (_, read) = h.get(&format!("/api/files/content?root={id}&path=config.toml"));
    let etag = read["etag"].as_str().expect("検証子").to_string();

    // スマホが読んだあとにリモート側が変わった
    h.app.state.lock().unwrap().remote_files.insert(
        "linuxbox:/srv/app/config.toml".into(),
        b"port = 1234\n".to_vec(),
    );

    let (status, body) = h.json(
        "PUT",
        &format!("/api/files/content?root={id}&path=config.toml"),
        Some(&json!({ "text": "port = 9090\n", "etag": etag }).to_string()),
    );
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["kind"].as_str(), Some("conflict"));
    assert_eq!(
        h.app
            .state
            .lock()
            .unwrap()
            .remote_files
            .get("linuxbox:/srv/app/config.toml")
            .map(|b| String::from_utf8_lossy(b).to_string()),
        Some("port = 1234\n".to_string()),
        "踏み潰していない"
    );
}

#[test]
fn ssh先の読み取り専用は編集を断る() {
    let h = Harness::new("sshro");
    let id = h.ssh_root_id("linuxbox");
    let (status, read) = h.get(&format!("/api/files/content?root={id}&path=locked.ro"));
    assert_eq!(status, 200, "{read}");
    assert_eq!(
        read["read_only"].as_bool(),
        Some(true),
        "読み取り専用が見える"
    );

    let (status, body) = h.json(
        "PUT",
        &format!("/api/files/content?root={id}&path=locked.ro"),
        Some(&json!({ "text": "書き換え\n", "etag": read["etag"] }).to_string()),
    );
    assert_eq!(status, 403, "{body}");
    assert_eq!(body["kind"].as_str(), Some("read_only"));
}

#[test]
fn ssh先のツリー外は403で閉じている() {
    let h = Harness::new("sshdeny");
    let id = h.ssh_root_id("linuxbox");
    for rel in ["..", "../../etc/passwd", "/etc/passwd", "sub/../../x"] {
        let (status, body) = h.get(&format!(
            "/api/files/content?root={id}&path={}",
            urlencode(rel)
        ));
        assert_eq!(status, 403, "{rel}: {body}");
        let (status, body) = h.json(
            "PUT",
            &format!("/api/files/content?root={id}&path={}", urlencode(rel)),
            Some(&json!({ "text": "x", "etag": "1-1" }).to_string()),
        );
        assert_eq!(status, 403, "{rel}: {body}");
    }
}

// ---------------------------------------------------------------------------
// #1085 受け入れ条件 2: 切断中の保存が pending → 復帰後に push
// ---------------------------------------------------------------------------

#[test]
fn 切断中の保存は退避され復帰後に送り直せる() {
    let h = Harness::new("sshpending");
    let id = h.ssh_root_id("linuxbox");
    let (_, read) = h.get(&format!("/api/files/content?root={id}&path=notes.md"));
    let etag = read["etag"].as_str().expect("検証子").to_string();

    // 回線が落ちた
    h.app.state.lock().unwrap().disconnected = true;
    let (status, body) = h.json(
        "PUT",
        &format!("/api/files/content?root={id}&path=notes.md"),
        Some(&json!({ "text": "# 切断中に書いた\n", "etag": etag }).to_string()),
    );
    assert_eq!(status, 502, "書けていないことを成功と言わない: {body}");
    assert_eq!(body["kind"].as_str(), Some("remote_pending"));
    assert_eq!(body["pending"].as_bool(), Some(true), "退避された");

    // 退避が一覧で見える
    let (status, pending) = h.get("/api/files/pending");
    assert_eq!(status, 200, "{pending}");
    let entries = pending["pending"].as_array().expect("pending");
    assert_eq!(entries.len(), 1, "{entries:?}");
    assert_eq!(entries[0]["host"].as_str(), Some("linuxbox"));
    assert_eq!(entries[0]["kind"].as_str(), Some("unreachable"));

    // 回線が戻ったら送り直せる（`force` は送っていない）
    h.app.state.lock().unwrap().disconnected = false;
    let (status, pushed) = h.json(
        "POST",
        &format!("/api/files/push?root={id}&path=notes.md"),
        Some("{}"),
    );
    assert_eq!(status, 200, "{pushed}");
    assert_eq!(
        h.app
            .state
            .lock()
            .unwrap()
            .remote_files
            .get("linuxbox:/srv/app/notes.md")
            .map(|b| String::from_utf8_lossy(b).to_string()),
        Some("# 切断中に書いた\n".to_string()),
        "内容が失われず届いた"
    );
    let (_, pending) = h.get("/api/files/pending");
    assert!(
        pending["pending"]
            .as_array()
            .map(Vec::is_empty)
            .unwrap_or(false),
        "送れたら退避は消える: {pending}"
    );
}

#[test]
fn 送り直す先が無ければ理由を返す() {
    let h = Harness::new("nopending");
    let (status, body) = h.json("POST", "/api/files/push", Some("{}"));
    assert_eq!(status, 502, "{body}");
    assert!(
        body["error"]
            .as_str()
            .unwrap_or_default()
            .contains("押し出せていない"),
        "理由がそのまま出る: {body}"
    );
}

#[test]
fn 押し出しにforceは渡らない() {
    // #1085: スマホから競合を踏み潰す操作は出さない。
    // ボディに force を入れても無視される（受け取るキーは root / path だけ）
    let h = Harness::new("noforce");
    let id = h.ssh_root_id("linuxbox");
    let (_, read) = h.get(&format!("/api/files/content?root={id}&path=notes.md"));
    let etag = read["etag"].as_str().expect("検証子").to_string();
    h.app.state.lock().unwrap().disconnected = true;
    h.json(
        "PUT",
        &format!("/api/files/content?root={id}&path=notes.md"),
        Some(&json!({ "text": "退避される\n", "etag": etag }).to_string()),
    );
    // 競合を作ってから force つきで送り直す
    h.app.state.lock().unwrap().disconnected = false;
    h.app.state.lock().unwrap().remote_files.insert(
        "linuxbox:/srv/app/notes.md".into(),
        b"remote changed\n".to_vec(),
    );
    let (status, body) = h.json(
        "POST",
        &format!("/api/files/push?root={id}&path=notes.md"),
        Some(&json!({ "force": true }).to_string()),
    );
    assert_ne!(status, 200, "force を効かせない: {body}");
    assert_eq!(
        h.app
            .state
            .lock()
            .unwrap()
            .remote_files
            .get("linuxbox:/srv/app/notes.md")
            .map(|b| String::from_utf8_lossy(b).to_string()),
        Some("remote changed\n".to_string()),
        "リモートの変更が残っている"
    );
}

#[test]
fn 取得に失敗しても押し出しが通れば成功と言う() {
    // #1085: 取り直しには失敗したが、その隙に回線が戻って押し出しは通った場合。
    // #966 の `save_file` が baseline とリモートを突き合わせた上で書いているので
    // **本物の成功**。失敗と言うと利用者に再送させてしまう
    let h = Harness::new("recovered");
    let id = h.ssh_root_id("linuxbox");
    let (_, read) = h.get(&format!("/api/files/content?root={id}&path=notes.md"));
    let etag = read["etag"].as_str().expect("検証子").to_string();

    // 取得だけが落ちる（押し出しは通る）
    h.app.state.lock().unwrap().fetch_down = true;
    let (status, body) = h.json(
        "PUT",
        &format!("/api/files/content?root={id}&path=notes.md"),
        Some(&json!({ "text": "# 取り直しは落ちたが届いた\n", "etag": etag }).to_string()),
    );
    assert_eq!(status, 200, "押し出せたなら成功: {body}");
    assert_eq!(body["remote"]["state"].as_str(), Some("saved"));
    assert_eq!(
        h.app
            .state
            .lock()
            .unwrap()
            .remote_files
            .get("linuxbox:/srv/app/notes.md")
            .map(|b| String::from_utf8_lossy(b).to_string()),
        Some("# 取り直しは落ちたが届いた\n".to_string()),
        "リモートへ届いている"
    );
    // 退避は作られない
    let (_, pending) = h.get("/api/files/pending");
    assert!(
        pending["pending"]
            .as_array()
            .map(Vec::is_empty)
            .unwrap_or(false),
        "成功したので退避しない: {pending}"
    );
}

// ---------------------------------------------------------------------------
// #3192: 触っていない行の改行と先頭の BOM を変えない・応答の検証子で続けて保存できる
// ---------------------------------------------------------------------------

/// `<textarea>` の `value` が返す形（CRLF と単独の CR を LF へ直す。HTML の仕様）
fn textarea_value(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// 保存先（ローカル / SSH 先）。同じ手順を両方で回す
#[derive(Clone, Copy, Debug, PartialEq)]
enum Site {
    Local,
    Ssh,
}

impl Site {
    const ALL: [Site; 2] = [Site::Local, Site::Ssh];

    fn url(self, h: &Harness) -> String {
        match self {
            Site::Local => format!("/api/files/content?root={}&path=eol.txt", h.root_id),
            Site::Ssh => format!(
                "/api/files/content?root={}&path=eol.txt",
                h.ssh_root_id("linuxbox")
            ),
        }
    }

    /// ファイルの中身を据える（スマホの外で書かれた、と同じ）
    fn place(self, h: &Harness, bytes: &str) {
        match self {
            Site::Local => {
                std::fs::write(h.dir.join("workspace").join("eol.txt"), bytes).expect("据える")
            }
            Site::Ssh => {
                h.app.state.lock().unwrap().remote_files.insert(
                    "linuxbox:/srv/app/eol.txt".into(),
                    bytes.as_bytes().to_vec(),
                );
            }
        }
    }

    /// 保存先にいまある中身
    fn stored(self, h: &Harness) -> String {
        match self {
            Site::Local => h.disk("eol.txt"),
            Site::Ssh => String::from_utf8(
                h.app.state.lock().unwrap().remote_files["linuxbox:/srv/app/eol.txt"].clone(),
            )
            .expect("UTF-8"),
        }
    }

    /// 開く。(検証子, 編集欄に出る本文) を返す
    fn open(self, h: &Harness) -> (String, String) {
        let (status, body) = h.get(&self.url(h));
        assert_eq!(status, 200, "{self:?} の読み出し: {body}");
        (
            body["etag"].as_str().expect("検証子").to_string(),
            textarea_value(body["text"].as_str().expect("本文")),
        )
    }

    fn put(self, h: &Harness, text: &str, etag: &str) -> (u16, Value) {
        h.json(
            "PUT",
            &self.url(h),
            Some(&json!({ "text": text, "etag": etag }).to_string()),
        )
    }
}

/// 1 件の保存: 元の中身・編集欄での直し方（置き換え前, 後）・期待する中身
struct Edit {
    name: &'static str,
    file: &'static str,
    /// 編集欄の本文のうち書き換える所（空なら先頭へ挿す）
    from: &'static str,
    to: &'static str,
    want: &'static str,
}

const EDITS: &[Edit] = &[
    Edit {
        name: "CRLF の 1 行",
        file: "a\r\nb\r\nc\r\n",
        from: "",
        to: "X",
        want: "Xa\r\nb\r\nc\r\n",
    },
    Edit {
        name: "CRLF・末尾に改行が無い",
        file: "a\r\nb\r\nc",
        from: "b",
        to: "bX",
        want: "a\r\nbX\r\nc",
    },
    Edit {
        name: "CRLF へ行を足す",
        file: "a\r\nb\r\n",
        from: "a\n",
        to: "a\nnew\n",
        want: "a\r\nnew\r\nb\r\n",
    },
    Edit {
        name: "CRLF の行を消す",
        file: "a\r\nb\r\nc\r\n",
        from: "b\n",
        to: "",
        want: "a\r\nc\r\n",
    },
    Edit {
        name: "CRLF を全部書き換える",
        file: "a\r\nb\r\n",
        from: "a\nb\n",
        to: "x\ny\nz\n",
        want: "x\r\ny\r\nz\r\n",
    },
    Edit {
        name: "混在（多数派は CRLF）の 1 行",
        file: "a\r\nb\nc\rd\r\ne\r\n",
        from: "d",
        to: "dX",
        want: "a\r\nb\nc\rdX\r\ne\r\n",
    },
    Edit {
        name: "混在（多数派は LF）の CRLF の行",
        file: "a\nb\r\nc\rd\ne\n",
        from: "b",
        to: "bX",
        want: "a\nbX\nc\rd\ne\n",
    },
    Edit {
        name: "混在へ行を足す",
        file: "a\r\nb\nc\r\nd\r",
        from: "c\n",
        to: "c\nnew\n",
        want: "a\r\nb\nc\r\nnew\r\nd\r",
    },
    Edit {
        name: "単独の CR だけ",
        file: "a\rb\rc\r",
        from: "b",
        to: "bX",
        want: "a\rbX\rc\r",
    },
    Edit {
        name: "LF だけ",
        file: "a\nb\nc",
        from: "b",
        to: "bX",
        want: "a\nbX\nc",
    },
    Edit {
        name: "空のファイル",
        file: "",
        from: "",
        to: "x\ny",
        want: "x\ny",
    },
    Edit {
        name: "BOM 付き",
        file: "\u{feff}a\nb\n",
        from: "b",
        to: "bX",
        want: "\u{feff}a\nbX\n",
    },
    Edit {
        name: "BOM と CRLF",
        file: "\u{feff}a\r\nb\r\n",
        from: "b",
        to: "bX",
        want: "\u{feff}a\r\nbX\r\n",
    },
    Edit {
        name: "BOM を消す",
        file: "\u{feff}a\nb\n",
        from: "\u{feff}a",
        to: "aX",
        want: "\u{feff}aX\nb\n",
    },
    Edit {
        name: "BOM の前に打つ",
        file: "\u{feff}a\r\nb\r\n",
        from: "",
        to: "X",
        want: "\u{feff}Xa\r\nb\r\n",
    },
];

/// 編集欄で直す
fn edited(value: &str, edit: &Edit) -> String {
    if edit.from.is_empty() {
        format!("{}{value}", edit.to)
    } else {
        assert!(value.contains(edit.from), "{}: {value:?}", edit.name);
        value.replacen(edit.from, edit.to, 1)
    }
}

/// 受け入れ 1〜3・5: 触っていない行が変わらず、応答の検証子のまま 2 回目も保存できる
#[test]
fn 触っていない行の改行を変えず続けて保存できる() {
    let mut failed = Vec::new();
    for site in Site::ALL {
        let h = Harness::new(&format!("eol-{site:?}"));
        for edit in EDITS {
            site.place(&h, edit.file);
            let (etag, value) = site.open(&h);
            let draft = edited(&value, edit);
            let (status, body) = site.put(&h, &draft, &etag);
            assert_eq!(status, 200, "{site:?} {}: {body}", edit.name);
            let stored = site.stored(&h);
            // 並べて示す（直す前と後の比べ物。`--nocapture` で読む）
            println!("{site:?} {}: {:?} → {stored:?}", edit.name, edit.file);
            if stored != edit.want {
                failed.push(format!(
                    "{site:?} {}: 期待 {:?} / 実際 {stored:?}",
                    edit.name, edit.want
                ));
            }
            if body["etag"] != json!(remote_files::content_etag(stored.as_bytes()))
                || body["size"] != json!(stored.len())
            {
                failed.push(format!(
                    "{site:?} {}: 応答の検証子が書いた中身のものでない: {body}",
                    edit.name
                ));
            }

            // 読み直さずに 2 回目（画面は 1 回目に送った本文のまま、末尾へ足す）
            let second = format!("{draft}2");
            let (status, body) = site.put(&h, &second, body["etag"].as_str().expect("検証子"));
            let stored = site.stored(&h);
            if status != 200 || stored != format!("{}2", edit.want) {
                failed.push(format!(
                    "{site:?} {}: 2 回目の保存 {status} {}: {stored:?}",
                    edit.name, body["kind"]
                ));
            }
        }
    }
    assert!(failed.is_empty(), "\n{}", failed.join("\n"));
}

/// 受け入れ 6: 改行だけが外で変わったファイルも、他人の変更として断る
#[test]
fn 改行だけの外部変更も競合として断る() {
    for site in Site::ALL {
        let h = Harness::new(&format!("eol-conflict-{site:?}"));
        site.place(&h, "a\r\nb\r\n");
        let (etag, value) = site.open(&h);
        for theirs in ["a\nb\n", "a\r\nb\r\nc\r\n", "\u{feff}a\r\nb\r\n"] {
            site.place(&h, theirs);
            let (status, body) = site.put(&h, &format!("X{value}"), &etag);
            assert_eq!(status, 409, "{site:?} {theirs:?}: {body}");
            assert_eq!(body["kind"].as_str(), Some("conflict"));
            assert_eq!(site.stored(&h), theirs, "{site:?}: 踏み潰していない");
        }
        // 1 回保存した後に他人が変えたときも断る（応答の検証子が今の中身を指しているだけではない）
        site.place(&h, "a\r\nb\r\n");
        let (status, body) = site.put(&h, &format!("X{value}"), &etag);
        assert_eq!(status, 200, "{site:?}: {body}");
        site.place(&h, "Xa\nb\n");
        let (status, body) = site.put(
            &h,
            &format!("XY{value}"),
            body["etag"].as_str().expect("検証子"),
        );
        assert_eq!(status, 409, "{site:?}: {body}");
        assert_eq!(site.stored(&h), "Xa\nb\n");
    }
}

/// 切断中の保存（退避）も同じ口を通る。復帰の後に届く中身の改行が残る
#[test]
fn 切断中の保存の退避でも改行が残る() {
    let h = Harness::new("eol-offline");
    let site = Site::Ssh;
    site.place(&h, "\u{feff}a\r\nb\r\n");
    let (etag, value) = site.open(&h);
    h.app.state.lock().unwrap().disconnected = true;
    let (status, body) = site.put(&h, &value.replacen('b', "bX", 1), &etag);
    assert_eq!(status, 502, "{body}");
    assert_eq!(body["kind"].as_str(), Some("remote_pending"));
    h.app.state.lock().unwrap().disconnected = false;
    let id = h.ssh_root_id("linuxbox");
    let (status, body) = h.json(
        "POST",
        &format!("/api/files/push?root={id}&path=eol.txt"),
        Some("{}"),
    );
    assert_eq!(status, 200, "{body}");
    assert_eq!(site.stored(&h), "\u{feff}a\r\nbX\r\n");
}

/// 保存時整形が本文を変えたら、応答の検証子と本文は整形した後のもの（続けて保存できる）
#[test]
fn 保存時整形が変えた中身の検証子と本文を返す() {
    let h = Harness::new("eol-format");
    h.app.state.lock().unwrap().format_on_save = true;
    let site = Site::Local;
    site.place(&h, "a\r\nb\r\n");
    let (etag, value) = site.open(&h);

    let (status, body) = site.put(&h, &value.replacen('b', "b  b", 1), &etag);
    assert_eq!(status, 200, "{body}");
    assert_eq!(site.stored(&h), "a\r\nb b\r\n");
    assert_eq!(body["text"].as_str(), Some("a\r\nb b\r\n"), "{body}");

    // 整形が何も変えなければ本文は載せない（画面の本文がそのまま正しい）
    let shown = textarea_value(body["text"].as_str().unwrap());
    let (status, body) = site.put(
        &h,
        &format!("X{shown}"),
        body["etag"].as_str().expect("検証子"),
    );
    assert_eq!(status, 200, "続けて保存できる: {body}");
    assert_eq!(site.stored(&h), "Xa\r\nb b\r\n");
    assert!(body["text"].is_null(), "{body}");
}

/// 改行を戻すと上限を超える保存は、書かずに断る（書けてもスマホから二度と開けない大きさになる）
#[test]
fn 改行を戻して上限を超えるなら書かずに断る() {
    let max = remote_files::MAX_TEXT_BYTES as usize;
    let h = Harness::new("eol-limit");
    let site = Site::Local;
    site.place(&h, "a\r\nb\r\n");
    let (etag, _) = site.open(&h);
    // LF のままなら上限ちょうど・CRLF へ戻すと 2 倍
    let (status, body) = site.put(&h, &"\n".repeat(max), &etag);
    assert_eq!(status, 413, "{body}");
    assert_eq!(site.stored(&h), "a\r\nb\r\n", "書いていない");
}
