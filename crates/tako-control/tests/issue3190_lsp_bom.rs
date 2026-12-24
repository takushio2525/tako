//! #3190 の e2e: 偽の言語サーバ（`tako-lsp-fake`）を実プロセスで起こし、BOM 付きのファイルの
//! 1 行目で、サーバへ送る本文と位置・返ってきた位置の両方が編集バッファの桁と揃うことを測る。
//!
//! 揃える先は「先頭の BOM を外した本文」（VS Code が送る本文と同じ）。偽サーバは受けた本文を
//! 自前の模型で持ち、位置も自前で数える（tako の変換を使わない）ので、送る本文だけ・返す位置だけを
//! 直した形はどちらも落ちる

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use tako_control::lsp::manager::DEFAULT_IDLE_GRACE;
use tako_control::lsp::{DocLink, GotoRequest, GotoTarget, Launch, LspConfig, LspManager};
use tako_core::lsp::goto::GotoKind;
use tako_core::lsp::servers::{self, ServerSpec};
use tako_core::lsp::state::RestartPolicy;
use tako_core::platform::child_cmd::ChildCmd;
use tako_core::test_residue::ScratchDir;
use tako_core::TextBuffer;

const FAKE: &str = env!("CARGO_BIN_EXE_tako-lsp-fake");

struct Project {
    dir: ScratchDir,
    main: PathBuf,
    other: PathBuf,
}

impl Project {
    /// どちらのファイルも BOM 付き。定義は別のファイルの**1 行目**にある
    fn new() -> Self {
        let dir = ScratchDir::new("lsp-bom-3190");
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("Cargo.toml"), "[package]\nname = \"x\"\n").unwrap();
        let main = dir.join("src/main.rs");
        let other = dir.join("src/other.rs");
        std::fs::write(&main, "\u{feff}日本 helper\nhelper\n").unwrap();
        std::fs::write(&other, "\u{feff}pub fn helper() {}\n").unwrap();
        Self { dir, main, other }
    }

    fn doc_log(&self) -> PathBuf {
        self.dir.join("docs.jsonl")
    }

    fn manager(&self) -> LspManager {
        // 初回 exec の検査を時計の外で済ませる（#2228）
        tako_core::fake_exec::warm_binary(FAKE);
        // 1 行目は問われた語の範囲・2 行目は別ファイルの 1 行目の `helper`（BOM を数えない 7 文字目）
        let rules = self.dir.join("goto.json");
        let definition = json!({
            "uri": tako_core::file_uri::from_path(&self.other),
            "range": {
                "start": { "line": 0, "character": 7 },
                "end": { "line": 0, "character": 13 },
            },
        });
        std::fs::write(
            &rules,
            json!([{ "line": 0, "echo": true }, { "line": 1, "result": definition }]).to_string(),
        )
        .unwrap();
        let args: Vec<String> = [
            "--scenario",
            "normal",
            "--doc-log",
            &self.doc_log().display().to_string(),
            "--goto",
            &rules.display().to_string(),
        ]
        .map(str::to_string)
        .to_vec();
        LspManager::new(LspConfig {
            table: servers::SERVERS,
            launcher: Arc::new(move |_spec: &ServerSpec| Launch::Found {
                plan: ChildCmd {
                    program: FAKE.to_string(),
                    args: args.clone(),
                },
                program_path: FAKE.to_string(),
            }),
            request_timeout: Duration::from_secs(10),
            shutdown_timeout: Duration::from_secs(5),
            idle_grace: DEFAULT_IDLE_GRACE,
            restart: RestartPolicy {
                max_restarts: 3,
                base_delay_ms: 50,
            },
            raw_log_dir: None,
        })
    }

    fn log(&self) -> Vec<Value> {
        std::fs::read_to_string(self.doc_log())
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect()
    }
}

fn definition(manager: &LspManager, path: &Path, line: usize, column: usize) -> GotoTarget {
    let mut answer = manager
        .goto(&GotoRequest {
            kind: GotoKind::Definition,
            path: path.to_path_buf(),
            line,
            column,
            timeout: Duration::from_secs(10),
            document: None,
        })
        .expect("答えが来る");
    assert_eq!(answer.targets.len(), 1);
    answer.targets.remove(0)
}

/// 開いていない（ディスクの中身を一時的に送る）ときと、編集中（バッファの本文を送る）の両方で、
/// 1 行目の語を問うと、サーバが同じ語を引き、その頭へ戻ってくる
#[test]
fn bom付きのファイルの1行目で位置が往復する() {
    let project = Project::new();
    let manager = project.manager();
    let buffer = TextBuffer::open(&project.main).unwrap();
    let column = buffer.text().find("helper").unwrap();
    assert_eq!(column, "日本 ".len(), "編集の桁は BOM を数えない");
    let mut link = DocLink::default();
    for editing in [false, true] {
        if editing {
            manager.sync(
                &mut link,
                true,
                &project.main,
                buffer.text(),
                buffer.version(),
            );
        }
        let target = definition(&manager, &project.main, 0, column + 2);
        assert_eq!(
            (target.line, target.column),
            (0, column),
            "編集中={editing}"
        );
        assert_eq!(target.excerpt, "日本 helper", "編集中={editing}");
        let log = project.log();
        let sent = log
            .iter()
            .rev()
            .find_map(|e| e["fake_doc"]["text"].as_str());
        assert_eq!(sent, Some(buffer.text()), "編集中={editing}: 送った本文");
        let asked = log.iter().rev().find_map(|e| e.get("fake_goto")).unwrap();
        assert_eq!(asked["word"], json!("helper"), "編集中={editing}");
        assert_eq!(asked["character"], json!(3 + 2), "編集中={editing}");
    }
    manager.shutdown_all(Duration::from_secs(5));
}

/// 開いていない BOM 付きのファイルの 1 行目を指す答えは、開いたときの編集の桁で返る
#[test]
fn 別のファイルの1行目の定義へずれずに着く() {
    let project = Project::new();
    let manager = project.manager();
    let target = definition(&manager, &project.main, 1, 0);
    assert_eq!(target.path, project.other);
    assert_eq!(target.excerpt, "pub fn helper() {}");
    let opened = TextBuffer::open(&target.path).unwrap();
    assert_eq!(
        (target.line, target.column),
        (0, opened.text().find("helper").unwrap())
    );
    manager.shutdown_all(Duration::from_secs(5));
}
