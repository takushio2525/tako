//! 番犬: 設定・データファイルの保存の失敗を捨てて成功を返さない（Issue #3108）
//!
//! 修正前（コードの読みと、このテストの A/B）: dispatch の 3 つの腕が保存の結果を `let _ =` で捨て、
//! MCP / CLI に成功を返していた。
//!
//! - `tako_confirm_close`（`tako confirm-close`）: GUI のメモリだけ変えて `{"enabled": <新しい値>}`。
//!   config.yaml へ書けていないと、GUI を再起動したら確認の設定が元に戻る
//! - `tako_panel` の `sidebar_width` / `show_hidden`（`tako panel --sidebar-width` / `--show-hidden`）:
//!   画面には当たるが settings.json に残らない
//! - `tako_recent` の `clear`（`tako recent clear`）: recent.json へ書けていなくても `{"cleared": true}`。
//!   開いた履歴（パス・SSH のホスト名）が残ったまま「消した」と答える
//!
//! いまの扱い: 3 本とも隣の腕（theme・language・ui_mode ほか）と同じ「設定の保存に失敗」で断る
//! （表示言語に従う・CLI は非 0 で終わる）。断ったときは何も変えない（ConfirmClose は書けてから
//! メモリを変える・Panel は書けなければ幅を前の実効幅へ戻し、隠しファイルは当てない）。
//!
//! 3 本立て:
//!
//! 1. [`保存の失敗を断り画面もメモリも変えない`] — 実際の経路（MCP の `tools/call` → dispatch）で、
//!    壊れた config.yaml・書けない置き場（data dir をファイルの下へ向ける）を与え、修正後の断りと
//!    A/B の旧アーム（`TAKO_3108_LEGACY=1`）の嘘の成功を突き合わせる。境界（初回 = config.yaml が無い・
//!    同じ値・空の recent.json）も見る
//! 2. [`recent_clear_は消せなければ履歴が残ると断る`]（unix）— 書けない data dir（読めるが書けない）で
//!    recent.json の中身が残ることと、旧アームがそれでも `cleared: true` と答えることを見る
//! 3. [`dispatch_の本体で保存の結果を捨てない`] — ソースの形。dispatch の本体で
//!    `settings::mutate` / `setup::mutate_config` / `data_files::mutate_recent` ほかの結果を
//!    `let _ =` / `.ok()` / `drop(..)` で捨てる文を file:line で名指す（例外は直前のコメントの
//!    `tako:save-discard-ok <理由>`）
//!
//! env（data dir・表示言語）はプロセス全体の状態なので、1 と 2 は `run_alone!` の子の中で回す（#2400）。

use std::path::Path;

use serde_json::{json, Value};
use tako_control::protocol::{PanelViewWire, Request};
use tako_control::{
    PreviewHost, RemoteHost, SessionHost, SystemHost, TmuxHost, UiStateHost, WebViewHost,
    WorkspaceHost,
};
use tako_core::i18n::{set_lang, Lang};
use tako_core::test_residue::ScratchDir;
use tako_core::{Pane, PaneId, PaneOrigin, SpawnOptions, TerminalSession, Workspace};

const LEGACY_ENV: &str = "TAKO_3108_LEGACY";

/// 画面の代わり（GUI の `confirm_close` / 左サイドバー / 右パネル / ファイルツリーの代役）
struct Host {
    workspace: Workspace,
    confirm_close: bool,
    /// 状態として持つ幅（GUI と同じく、当てるときにクランプした値）
    sidebar_width: f32,
    /// 最後に描いたビューポートの幅（クランプの上限 = この 50%）
    viewport: f32,
    show_hidden: bool,
    panel: (bool, f32, PanelViewWire),
    filetree: bool,
}

impl Host {
    fn new() -> Self {
        Self {
            workspace: Workspace::new("1", Pane::new(PaneOrigin::User)),
            confirm_close: true,
            sidebar_width: 244.0,
            viewport: 1000.0,
            show_hidden: false,
            panel: (false, 320.0, PanelViewWire::Fleet),
            filetree: false,
        }
    }

    fn root(&self) -> u64 {
        self.workspace.active_tab().tree().focused().as_u64()
    }

    /// 画面に出ている状態（断ったときに変わっていないことを見る）
    fn screen(&self) -> Value {
        json!({
            "confirm_close": self.confirm_close,
            "sidebar_width": self.sidebar_width(),
            "show_hidden": self.show_hidden,
            "panel_visible": self.panel.0,
            "filetree": self.filetree,
        })
    }
}

impl WorkspaceHost for Host {
    fn workspace(&self) -> &Workspace {
        &self.workspace
    }
    fn workspace_mut(&mut self) -> &mut Workspace {
        &mut self.workspace
    }
}

impl SessionHost for Host {
    fn session(&self, _pane: PaneId) -> Option<&TerminalSession> {
        None
    }
    fn attach_session(&mut self, _pane: PaneId, _options: SpawnOptions) {}
    fn detach_session(
        &mut self,
        _pane: PaneId,
        _origin: tako_core::pane_log::CloseOrigin,
        _caller: Option<&str>,
    ) {
    }
}

impl UiStateHost for Host {
    fn confirm_close_enabled(&self) -> bool {
        self.confirm_close
    }
    fn set_confirm_close(&mut self, enabled: bool) {
        self.confirm_close = enabled;
    }
    fn panel_state(&self) -> (bool, f32, PanelViewWire) {
        self.panel
    }
    fn set_panel(
        &mut self,
        visible: Option<bool>,
        width: Option<f32>,
        view: Option<PanelViewWire>,
    ) {
        if let Some(v) = visible {
            self.panel.0 = v;
        }
        if let Some(w) = width {
            self.panel.1 = w;
        }
        if let Some(v) = view {
            self.panel.2 = v;
        }
    }
    fn filetree_visible(&self) -> bool {
        self.filetree
    }
    fn set_filetree(&mut self, visible: bool) {
        self.filetree = visible;
    }
    fn filetree_show_hidden(&self) -> bool {
        self.show_hidden
    }
    fn set_filetree_show_hidden(&mut self, show: bool) {
        self.show_hidden = show;
    }
    /// GUI と同じ: 画面に出ている実効幅（状態の幅をいまのビューポートでクランプした値）
    fn sidebar_width(&self) -> f32 {
        tako_core::sidebar::clamp_width(self.sidebar_width, self.viewport)
    }
    /// GUI と同じ: 当てるときにクランプする（`tako_core::sidebar` の 1 実装）
    fn set_sidebar_width(&mut self, width: f32) {
        self.sidebar_width = tako_core::sidebar::clamp_width(width, self.viewport);
    }
    fn sidebar_width_max(&self) -> Option<f32> {
        Some(tako_core::sidebar::max_width(self.viewport))
    }
}

impl TmuxHost for Host {}
impl PreviewHost for Host {}
impl WebViewHost for Host {}
impl RemoteHost for Host {}
impl SystemHost for Host {}

/// MCP の `tools/call` を 1 件通す（`mcp::handle_message` → `build_request` → dispatch）。
/// 応答の本文（`content[0].text` の JSON）を返す。ツールの断りは Err（`isError` の本文）
fn mcp_call(host: &mut Host, tool: &str, arguments: Value) -> Result<Value, String> {
    let caller_pane = Some(host.root());
    let mut exec = |req: Request| {
        tako_control::dispatch::dispatch(host, req, PaneOrigin::User).map_err(|e| e.to_string())
    };
    let mut session = tako_control::mcp::McpSession {
        caller_pane,
        caller_role: None,
        connected: true,
        exec: &mut exec,
    };
    let msg = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": { "name": tool, "arguments": arguments },
    });
    let reply = tako_control::mcp::handle_message(&msg, &mut session).expect("応答がある");
    if let Some(err) = reply.get("error") {
        return Err(err.to_string());
    }
    let result = &reply["result"];
    let text = result["content"][0]["text"].as_str().unwrap_or_default();
    if result["isError"] == true {
        return Err(text.to_string());
    }
    serde_json::from_str(text).map_err(|e| format!("応答が JSON でない（{e}）: {text}"))
}

/// 旧アーム（`TAKO_3108_LEGACY=1`）で 1 件通す
fn mcp_call_legacy(host: &mut Host, tool: &str, arguments: Value) -> Result<Value, String> {
    // env を書き換えるので `run_alone!` の子の中でだけ呼ぶ（#2400）
    tako_core::test_child::assert_alone("mcp_call_legacy");
    std::env::set_var(LEGACY_ENV, "1");
    let r = mcp_call(host, tool, arguments);
    std::env::remove_var(LEGACY_ENV);
    r
}

fn read(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

/// 断りの文が表示言語の「設定の保存に失敗」で、英語表示に日本語が混ざらない
fn assert_save_refusal(err: &str, lang: Lang, what: &str) {
    match lang {
        Lang::Ja => assert!(
            err.contains("設定の保存に失敗"),
            "{what}: 日本語表示の断りが「設定の保存に失敗」でない: {err}"
        ),
        Lang::En => {
            assert!(
                err.contains("failed to save the settings"),
                "{what}: 英語表示の断りが \"failed to save the settings\" でない: {err}"
            );
            assert!(
                !err.chars()
                    .any(|c| matches!(c, '\u{3040}'..='\u{30ff}' | '\u{4e00}'..='\u{9fff}')),
                "{what}: 英語表示の断りに日本語が混ざる: {err}"
            );
        }
    }
}

#[test]
fn 保存の失敗を断り画面もメモリも変えない() {
    // env と表示言語を書き換えるので、この 1 本だけの子で走らせる（#2400）
    if tako_core::run_alone!(保存の失敗を断り画面もメモリも変えない) {
        return;
    }
    let scratch = ScratchDir::new("tako-3108");
    assert!(
        scratch.path().starts_with(std::env::temp_dir()),
        "一時 dir の外に書こうとしている: {}",
        scratch.path().display()
    );
    for key in [
        "TAKO_SOCKET",
        "TAKO_PANE_ID",
        "TAKO_TOKEN",
        "TAKO_ORCHESTRATOR_DIR",
        LEGACY_ENV,
        "TAKO_3046_LEGACY",
    ] {
        std::env::remove_var(key);
    }
    let data = scratch.path().join("data");
    let orch = data.join("orchestrator");
    std::fs::create_dir_all(&orch).expect("orchestrator/");
    std::env::set_var("TAKO_DATA_DIR", &data);
    let config = orch.join("config.yaml");

    // ---- 1. tako_confirm_close: 壊れた config.yaml（mutate_config は上書きせずに断る設計）
    let broken = "confirm_close: [unclosed\n";
    std::fs::write(&config, broken).expect("壊れた config.yaml を置ける");
    for lang in [Lang::Ja, Lang::En] {
        set_lang(lang);
        let mut host = Host::new();
        let before = host.screen();
        let err = mcp_call(&mut host, "tako_confirm_close", json!({ "enabled": false }))
            .expect_err("修正後: 書けないので断る");
        assert_save_refusal(&err, lang, "tako_confirm_close");
        assert_eq!(host.screen(), before, "断ったときは GUI のメモリを変えない");
        assert_eq!(
            read(&config).as_deref(),
            Some(broken),
            "壊れた config.yaml は上書きしない"
        );
    }
    set_lang(Lang::Ja);
    // A/B の旧アーム: メモリだけ変えて成功を返す（再起動で元に戻る設定）
    let mut host = Host::new();
    let r = mcp_call_legacy(&mut host, "tako_confirm_close", json!({ "enabled": false }))
        .expect("旧アーム: 保存の失敗を捨てて成功を返す");
    assert_eq!(r["enabled"], false, "旧アームは新しい値を答える");
    assert!(!host.confirm_close, "旧アームはメモリだけ変える");
    assert_eq!(
        read(&config).as_deref(),
        Some(broken),
        "旧アームでも config.yaml は不変"
    );

    // 境界: 初回（config.yaml が無い）は作って成功
    std::fs::remove_file(&config).expect("config.yaml を外せる");
    let mut host = Host::new();
    let r = mcp_call(&mut host, "tako_confirm_close", json!({ "enabled": false }))
        .expect("初回は config.yaml を作って成功");
    assert_eq!(r["enabled"], false);
    assert!(!host.confirm_close);
    let written = read(&config).expect("config.yaml ができる");
    assert!(
        written.contains("confirm_close: false"),
        "書いた値: {written}"
    );
    // 境界: 同じ値をもう一度（書けるので成功・値はそのまま）
    let r = mcp_call(&mut host, "tako_confirm_close", json!({ "enabled": false }))
        .expect("同じ値でも成功");
    assert_eq!(r["enabled"], false);
    assert!(read(&config)
        .expect("config.yaml")
        .contains("confirm_close: false"));
    // 境界: 問い合わせだけ（enabled なし）は書かずにメモリの値を返す
    let r = mcp_call(&mut host, "tako_confirm_close", json!({})).expect("問い合わせ");
    assert_eq!(r["enabled"], false);

    // ---- 2. 書けない置き場: data dir を普通のファイルの下へ向ける（settings.json / recent.json の
    // 書き出しが作れずに失敗する。読みは「無い」と同じ既定値）
    let blocker = scratch.path().join("blocker");
    std::fs::write(&blocker, "not a directory").expect("ふさぐファイルを置ける");
    let blocked = blocker.join("data");
    std::env::set_var("TAKO_DATA_DIR", &blocked);
    let settings = blocked.join("settings.json");

    // tako_panel の sidebar_width / show_hidden（右パネルの表示も同じ要求に載せる = 断れば何も当てない）
    let args = json!({ "sidebar_width": 300.0, "show_hidden": true, "visible": true });
    for lang in [Lang::Ja, Lang::En] {
        set_lang(lang);
        let mut host = Host::new();
        let before = host.screen();
        let err = mcp_call(&mut host, "tako_panel", args.clone())
            .expect_err("修正後: settings.json へ書けないので断る");
        assert_save_refusal(&err, lang, "tako_panel");
        assert_eq!(
            host.screen(),
            before,
            "断ったときは幅・隠しファイル・右パネルを変えない"
        );
        // 片方だけの要求も同じ
        for one in [
            json!({ "sidebar_width": 400.0 }),
            json!({ "show_hidden": true }),
        ] {
            let err = mcp_call(&mut host, "tako_panel", one.clone()).expect_err("片方だけでも断る");
            assert_save_refusal(&err, lang, &format!("tako_panel {one}"));
            assert_eq!(host.screen(), before, "{one}: 画面を変えない");
        }
    }
    set_lang(Lang::Ja);
    let mut host = Host::new();
    let r = mcp_call_legacy(&mut host, "tako_panel", args.clone())
        .expect("旧アーム: 保存の失敗を捨てて成功を返す");
    assert_eq!(r["sidebar_width"], 300.0, "旧アームは画面にだけ当てる");
    assert_eq!(r["show_hidden"], true);
    assert!(read(&settings).is_none(), "settings.json は書けていない");
    // 保存を伴わない要求（右パネルの表示だけ）は書けない置き場でも通る
    let mut host = Host::new();
    let r = mcp_call(&mut host, "tako_panel", json!({ "visible": true }))
        .expect("settings.json に残さない値だけなら書かない = 断らない");
    assert_eq!(r["visible"], true);

    // tako_recent clear
    for lang in [Lang::Ja, Lang::En] {
        set_lang(lang);
        let mut host = Host::new();
        let err = mcp_call(&mut host, "tako_recent", json!({ "action": "clear" }))
            .expect_err("修正後: recent.json へ書けないので断る");
        assert_save_refusal(&err, lang, "tako_recent clear");
    }
    set_lang(Lang::Ja);
    let mut host = Host::new();
    let r = mcp_call_legacy(&mut host, "tako_recent", json!({ "action": "clear" }))
        .expect("旧アーム: 保存の失敗を捨てて成功を返す");
    assert_eq!(
        r["cleared"], true,
        "旧アームは消せていなくても cleared: true"
    );

    // ---- 3. 書ける置き場へ戻すと 3 本とも成功し、ファイルに残る
    std::env::set_var("TAKO_DATA_DIR", &data);
    let settings = data.join("settings.json");
    let recent = data.join("recent.json");
    let mut host = Host::new();
    let r = mcp_call(&mut host, "tako_panel", args).expect("書ければ成功");
    assert_eq!(r["sidebar_width"], 300.0);
    assert_eq!(r["show_hidden"], true);
    assert_eq!(r["visible"], true);
    let saved: Value =
        serde_json::from_str(&read(&settings).expect("settings.json ができる")).expect("JSON");
    assert_eq!(saved["sidebar_width"], 300, "実効幅を書く（#789）");
    assert_eq!(saved["show_hidden_files"], true);
    // クランプ: 上限（ビューポート 1000 の 50% = 500）を超えた要求は当てた実効幅を書く
    let r = mcp_call(&mut host, "tako_panel", json!({ "sidebar_width": 900.0 })).expect("成功");
    assert_eq!(r["sidebar_width"], 500.0);
    let saved: Value =
        serde_json::from_str(&read(&settings).expect("settings.json")).expect("JSON");
    assert_eq!(saved["sidebar_width"], 500);
    // 境界: recent.json が無い（空）ままの clear も成功し、空の一覧を書く
    assert!(read(&recent).is_none(), "まだ recent.json は無い");
    let r = mcp_call(&mut host, "tako_recent", json!({ "action": "clear" })).expect("成功");
    assert_eq!(r["cleared"], true);
    let r = mcp_call(&mut host, "tako_recent", json!({ "action": "list" })).expect("一覧");
    assert_eq!(r["entries"], json!([]));
}

/// 書けない data dir（読めるが書けない）で recent.json の中身が残ることと、旧アームがそれでも
/// `cleared: true` と答えることを見る。unix の権限で作る（root は権限を越えて書けるので確かめずに抜ける）
#[cfg(unix)]
#[test]
fn recent_clear_は消せなければ履歴が残ると断る() {
    use std::os::unix::fs::PermissionsExt as _;

    if tako_core::run_alone!(recent_clear_は消せなければ履歴が残ると断る) {
        return;
    }
    let scratch = ScratchDir::new("tako-3108-ro");
    assert!(scratch.path().starts_with(std::env::temp_dir()));
    for key in [
        "TAKO_SOCKET",
        "TAKO_PANE_ID",
        "TAKO_TOKEN",
        LEGACY_ENV,
        "TAKO_3046_LEGACY",
    ] {
        std::env::remove_var(key);
    }
    set_lang(Lang::Ja);
    let data = scratch.path().join("data");
    std::fs::create_dir_all(&data).expect("data/");
    std::env::set_var("TAKO_DATA_DIR", &data);
    let recent = data.join("recent.json");
    // 開いた履歴を 1 件残す（書ける間に、製品と同じ口で）
    let mut host = Host::new();
    let dir = scratch.path().join("opened-3108");
    std::fs::create_dir_all(&dir).expect("開くフォルダ");
    tako_control::data_files::mutate_recent(|r| {
        r.push(tako_core::recent::RecentEntry::Directory {
            path: dir.to_string_lossy().into_owned(),
        })
    })
    .expect("履歴を書ける");
    let held = read(&recent).expect("recent.json ができる");
    assert!(held.contains("opened-3108"), "履歴: {held}");

    // 読めるが書けない置き場にする
    std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o555)).expect("chmod");
    let restore = |p: &Path| {
        let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755));
    };
    if std::fs::write(data.join("probe"), "x").is_ok() {
        restore(&data);
        eprintln!("権限を越えて書ける（root）ので確かめずに抜ける");
        return;
    }

    let err = mcp_call(&mut host, "tako_recent", json!({ "action": "clear" }))
        .expect_err("修正後: 消せないので断る");
    assert_save_refusal(&err, Lang::Ja, "tako_recent clear");
    assert_eq!(
        read(&recent).as_deref(),
        Some(held.as_str()),
        "履歴は残っている"
    );
    let r = mcp_call(&mut host, "tako_recent", json!({ "action": "list" })).expect("一覧");
    assert_eq!(
        r["entries"].as_array().map(Vec::len),
        Some(1),
        "一覧にも残っている"
    );

    // A/B の旧アーム: 履歴が残ったまま cleared: true
    let r = mcp_call_legacy(&mut host, "tako_recent", json!({ "action": "clear" }))
        .expect("旧アームは成功を返す");
    assert_eq!(r["cleared"], true);
    assert_eq!(
        read(&recent).as_deref(),
        Some(held.as_str()),
        "旧アームでも履歴は残っている = 嘘の成功"
    );

    restore(&data);
    // 書けるようになれば消える
    let r = mcp_call(&mut host, "tako_recent", json!({ "action": "clear" })).expect("成功");
    assert_eq!(r["cleared"], true);
    assert!(!read(&recent).expect("recent.json").contains("opened-3108"));
}

// ---- 3. ソースの形の番犬 ----

const DISPATCH_PATH: &str = "crates/tako-control/src/dispatch.rs";
const DISPATCH_SRC: &str = include_str!("../src/dispatch.rs");

/// 結果を捨ててはいけない保存の口（設定・データファイルの読み変え書き / 丸ごとの書き出し）
const SAVE_CALLS: &[&str] = &[
    "settings::mutate(",
    "settings::try_mutate(",
    "settings::save(",
    "setup::mutate_config(",
    "setup::mutate_config_typed(",
    "setup::save_config(",
    "data_files::mutate_recent(",
    "data_files::try_mutate_remote_shortcuts(",
];

/// 例外の印（直前のコメント行か同じ行に、理由と一緒に書く）
const MARK: &str = "tako:save-discard-ok";

/// dispatch の本体（単体テストのモジュールより前）
fn dispatch_body(src: &str) -> &str {
    src.find("\n#[cfg(test)]\nmod tests {")
        .map_or(src, |at| &src[..at])
}

/// その行の保存の口の位置（口の頭と `(` の位置）。コメント行は見ない。
/// 口の名前の前が識別子の続き（`remote_settings::save(` など）なら別の口なので数えない
fn save_call_at(line: &str) -> Option<(usize, usize)> {
    if line.trim_start().starts_with("//") {
        return None;
    }
    SAVE_CALLS
        .iter()
        .filter_map(|call| {
            let at = line.find(call)?;
            let joined = line[..at]
                .chars()
                .next_back()
                .is_some_and(|c| c == '_' || c.is_alphanumeric());
            (!joined).then_some((at, at + call.len() - 1))
        })
        .min()
}

/// 口の前の字面から、頭のパス（`crate::` / `super::` / `tako_control::`）と空白を外す
fn strip_path(prefix: &str) -> &str {
    let mut p = prefix.trim();
    for path in ["crate::", "super::", "tako_control::"] {
        if let Some(rest) = p.strip_suffix(path) {
            p = rest.trim();
        }
    }
    p
}

/// 口の前（同じ行）が「捨てる」形か: `let _ =` / `let _名前 =` / `drop(`
fn discards_before(prefix: &str) -> bool {
    let p = strip_path(prefix);
    if p.ends_with("drop(") {
        return true;
    }
    let Some(head) = p.strip_suffix('=') else {
        return false;
    };
    let head = head.trim_end();
    let Some(at) = head.rfind("let ") else {
        return false;
    };
    let name = head[at + 4..].trim();
    name.starts_with('_') && name.chars().all(|c| c == '_' || c.is_alphanumeric())
}

/// 口の呼び出しの文の終わり（`;`）の前が `.ok()` か（閉じ括弧から文の終わりまで最大 80 行を見る）
fn ends_with_ok(lines: &[&str], i: usize, open: usize) -> bool {
    let mut depth = 0i32;
    // 口の括弧が閉じた後ろ（`.ok()` / `.map_err(..)?` など）
    let mut closed = false;
    let mut tail = String::new();
    for (j, line) in lines.iter().enumerate().skip(i).take(80) {
        let text = if j == i { &line[open..] } else { line };
        for c in text.chars() {
            if !closed {
                match c {
                    '(' | '{' | '[' => depth += 1,
                    ')' | '}' | ']' => {
                        depth -= 1;
                        closed = depth == 0;
                    }
                    _ => {}
                }
                continue;
            }
            match c {
                '(' | '{' | '[' => depth += 1,
                ')' | '}' | ']' => {
                    depth -= 1;
                    // 文の外へ出た（ブロックの最後の式 = 値として使われている）
                    if depth < 0 {
                        return false;
                    }
                }
                ';' if depth == 0 => return tail.trim_end().ends_with(".ok()"),
                _ => {}
            }
            tail.push(c);
        }
        if closed {
            tail.push('\n');
        }
    }
    false
}

/// 口が文の頭にあるか（同じ行で口の前に何も無い = 式文。前の行が文の終わり / ブロックの頭）
fn is_statement_head(lines: &[&str], i: usize, prefix: &str) -> bool {
    if !strip_path(prefix).is_empty() {
        return false;
    }
    prev_code_line(lines, i)
        .is_none_or(|(_, l)| l.ends_with(';') || l.ends_with('{') || l.ends_with('}'))
}

/// `i` 行より上で最も近いコードの行（空行・コメント行を飛ばす）。(添字, 前後の空白を外した字面)
fn prev_code_line<'a>(lines: &[&'a str], i: usize) -> Option<(usize, &'a str)> {
    lines[..i]
        .iter()
        .enumerate()
        .rev()
        .map(|(j, l)| (j, l.trim()))
        .find(|(_, l)| !l.is_empty() && !l.starts_with("//"))
}

/// 例外の印があるか（同じ行か、すぐ上に続くコメント行。印の後ろに理由が要る）
fn marked(lines: &[&str], i: usize) -> bool {
    let has = |l: &str| {
        l.find(MARK)
            .is_some_and(|at| !l[at + MARK.len()..].trim().is_empty())
    };
    if has(lines[i]) {
        return true;
    }
    lines[..i]
        .iter()
        .rev()
        .map(|l| l.trim_start())
        .take_while(|l| l.starts_with("//"))
        .any(has)
}

/// 保存の結果を捨てている行（1 始まり）
fn discarded_saves(src: &str) -> Vec<usize> {
    let lines: Vec<&str> = src.lines().collect();
    let mut out = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let Some((at, open)) = save_call_at(line) else {
            continue;
        };
        let prefix = &line[..at];
        // `let _ =` が前の行の終わりで、口が次の行に続く形（印はその `let` の行の上に書く）
        let prev_let = if strip_path(prefix).is_empty() {
            prev_code_line(&lines, i).filter(|(_, l)| discards_before(l))
        } else {
            None
        };
        let discards = discards_before(prefix)
            || prev_let.is_some()
            || (is_statement_head(&lines, i, prefix) && ends_with_ok(&lines, i, open));
        let excused = marked(&lines, i) || prev_let.is_some_and(|(j, _)| marked(&lines, j));
        if discards && !excused {
            out.push(i + 1);
        }
    }
    out
}

#[test]
fn dispatch_の本体で保存の結果を捨てない() {
    let hits = discarded_saves(dispatch_body(DISPATCH_SRC));
    let failures: Vec<String> = hits
        .iter()
        .map(|line| {
            format!(
                "{DISPATCH_PATH}:{line}: 設定・データファイルの保存の結果を捨てている（書けなくても成功を返す = #3108）。\
                 `.map_err(|e| Reason::settings_save_failed(&e).operation())?`（config.yaml は \
                 `Reason::config_save_failed`）で断る。副次の仕事で捨てるのが正しいなら、直前のコメントに \
                 `{MARK} <理由>` を書く"
            )
        })
        .collect();
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

/// 番犬自身の検査: 捨てる形を名指し、断る形・使う形・印つき・コメントは名指さない
#[test]
fn 保存の結果を捨てる形の走査() {
    let cases: &[(&str, Vec<usize>)] = &[
        // 捨てる形
        ("fn a() {\n    let _ = crate::settings::mutate(|s| s.x = 1);\n}\n", vec![2]),
        ("fn a() {\n    let _ =\n        crate::setup::mutate_config(|c| c.a = 1);\n}\n", vec![3]),
        ("fn a() {\n    let _saved = crate::settings::save(&s);\n}\n", vec![2]),
        ("fn a() {\n    drop(crate::settings::mutate(|s| s.x = 1));\n}\n", vec![2]),
        (
            "fn a() {\n    crate::data_files::mutate_recent(|r| r.clear()).ok();\n}\n",
            vec![2],
        ),
        (
            "fn a() {\n    x();\n    crate::settings::mutate(|s| {\n        s.x = 1;\n    })\n    .ok();\n}\n",
            vec![3],
        ),
        (
            "fn a() {\n    let f = |h: &str| {\n        let _ = crate::data_files::mutate_recent(|r| r.push(h));\n    };\n}\n",
            vec![3],
        ),
        // 印に理由が無ければ例外にしない
        (
            "fn a() {\n    // tako:save-discard-ok\n    let _ = crate::settings::mutate(|s| s.x = 1);\n}\n",
            vec![3],
        ),
        // 断る形・使う形
        (
            "fn a() {\n    crate::settings::mutate(|s| s.x = 1)\n        .map_err(|e| Reason::settings_save_failed(&e).operation())?;\n}\n",
            vec![],
        ),
        (
            "fn a() {\n    let r = crate::settings::mutate(|s| s.x = 1);\n}\n",
            vec![],
        ),
        (
            "fn a() {\n    if let Err(e) = crate::settings::mutate(|s| s.x = 1) {\n        return Err(e);\n    }\n}\n",
            vec![],
        ),
        (
            "fn a() -> Option<()> {\n    crate::settings::mutate(|s| s.x = 1).ok()\n}\n",
            vec![],
        ),
        (
            "fn a() {\n    let v = crate::settings::mutate(|s| s.x).ok();\n}\n",
            vec![],
        ),
        // 印つき（直前のコメント・同じ行）
        (
            "fn a() {\n    // 説明\n    // tako:save-discard-ok 副次の記録\n    let _ = crate::data_files::mutate_recent(|r| r.clear());\n}\n",
            vec![],
        ),
        (
            "fn a() {\n    let _ = crate::settings::mutate(|s| s.x = 1); // tako:save-discard-ok 旧アーム\n}\n",
            vec![],
        ),
        // コメントの中の字面
        ("fn a() {\n    // let _ = crate::settings::mutate(|s| s.x = 1);\n}\n", vec![]),
    ];
    for (src, want) in cases {
        assert_eq!(&discarded_saves(src), want, "{src}");
    }
}

/// 番犬自身の検査: 本体の切り出しが単体テストのモジュールで止まる（テストの中の `let _ =` を見ない）
#[test]
fn dispatch_の本体は単体テストの前で切る() {
    let body = dispatch_body(DISPATCH_SRC);
    assert!(
        body.len() < DISPATCH_SRC.len(),
        "単体テストのモジュールの頭が見つからない"
    );
    assert!(body.contains("Request::RecentItems { action } =>"));
    // 修正した 3 本の腕が本体にあり、断る形になっている
    for needle in [
        "mutate_config_typed(|c| c.confirm_close = val)",
        "fn apply_panel_persisted(",
        "mutate_recent(|recent| recent.clear())\n                        .map_err(",
    ] {
        assert!(body.contains(needle), "本体に {needle} が無い");
    }
}
