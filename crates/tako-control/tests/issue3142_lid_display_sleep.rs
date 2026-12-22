//! #3142: 蓋を閉じて外部ディスプレイで使っている Mac の画面を、tako が `pmset displaysleepnow` で
//! 消して（ロックして）しまわないことを、GUI の 2 秒の周期と同じ口（`sleep_guard::update`）で確かめる。
//!
//! 蓋・外部ディスプレイ・`SleepDisabled` は偽の置き場（`TAKO_2904_FAKE_PMSET`）の値で動かし、消灯は偽の
//! `pmset` が受けた引数の記録で数える。**本物の `pmset displaysleepnow` は起きない**: テストは検証プロセス
//! なので、偽の `pmset` が無ければ何も起こさない（その門は `power::iokit` の単体テストが、実行せずに見る）。
//! A/B の旧い判定（`TAKO_3142_LEGACY=1`）が同じ注入で症状を再現することも並べる。
//!
//! 末尾の番犬は、消灯を打つ口が 1 か所のまま増えていないことを見る

#[path = "common/production_range.rs"]
mod production_range;

use std::path::{Path, PathBuf};

use production_range::code_view::without_comments;

#[cfg(target_os = "macos")]
mod real_path {
    use super::*;
    use tako_control::platform::lid::{display_sleep, pmset, DisplaySleepSkip};
    use tako_control::sleep_guard::{
        self, LidSleepMode, SleepGuardConfig, SleepGuardMode, SleepGuardState,
    };
    use tako_core::test_residue::ScratchDir;

    /// 偽の `pmset`。受けた引数を 1 行ずつ残すだけ
    const FAKE_PMSET: &str = "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"${0%/*}/pmset.log\"\n";

    /// 子の中の砂場（data dir と偽の置き場）。蓋閉じ・倒れている状態から始める
    struct Sandbox {
        _scratch: ScratchDir,
        data: PathBuf,
        fake: PathBuf,
    }

    impl Sandbox {
        fn new(with_pmset: bool, extra: &[(&str, &str)]) -> Self {
            tako_core::test_child::assert_alone("issue3142 の砂場");
            let scratch = ScratchDir::new("tako-3142");
            let data = scratch.path().join("data");
            let fake = scratch.path().join("fake");
            std::fs::create_dir_all(&data).expect("data dir を作れる");
            std::fs::create_dir_all(&fake).expect("偽の置き場を作れる");
            if with_pmset {
                tako_core::fake_exec::write_script(&fake.join("pmset"), FAKE_PMSET);
            }
            // SAFETY: run_alone! の子の中だけ（他のテストは居ない）
            unsafe {
                std::env::set_var("TAKO_DATA_DIR", &data);
                std::env::set_var(pmset::FAKE_ENV, &fake);
                for (key, value) in extra {
                    std::env::set_var(key, value);
                }
            }
            let sb = Self {
                _scratch: scratch,
                data,
                fake,
            };
            sb.set("SleepDisabled", "1");
            sb.set("AppleClamshellState", "1");
            sb
        }

        fn set(&self, name: &str, value: &str) {
            std::fs::write(self.fake.join(name), value).expect("偽の値を書ける");
        }

        /// 外部ディスプレイを `externals` にして `n` 周期まわし、最後の状態を返す
        fn ticks(&self, externals: &str, n: usize) -> SleepGuardState {
            self.set("external-displays", externals);
            let config = SleepGuardConfig {
                mode: SleepGuardMode::Off,
                lid_sleep_mode: LidSleepMode::Off,
                ..SleepGuardConfig::default()
            };
            let mut state = sleep_guard::update(config, 0);
            for _ in 1..n {
                state = sleep_guard::update(config, 0);
            }
            state
        }

        /// 偽の `pmset` が受けた引数の並び
        fn calls(&self) -> Vec<String> {
            lines(&self.fake.join("pmset.log"))
        }

        /// persist.log の消灯の行
        fn display_log(&self) -> Vec<String> {
            lines(&self.data.join("persist.log"))
                .into_iter()
                .filter(|l| l.contains("ディスプレイを消灯"))
                .collect()
        }

        fn report(&self, case: &str, state: &SleepGuardState) {
            println!(
                "TAKO_3142: {case}: 偽の pmset が受けた引数={:?} display_sleep_forced={} display_sleep_skip={}",
                self.calls(),
                state.to_json()["display_sleep_forced"],
                state.to_json()["display_sleep_skip"],
            );
        }
    }

    fn lines(path: &Path) -> Vec<String> {
        std::fs::read_to_string(path)
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    const OFF: &str = "displaysleepnow";

    /// 受け入れ条件 1: 蓋閉じ + 倒れている + 物理の外部あり → 打たない（理由は status で読める）
    #[test]
    fn 外部ディスプレイを使っている間は画面を消さない() {
        if tako_core::run_alone!(外部ディスプレイを使っている間は画面を消さない)
        {
            return;
        }
        let sb = Sandbox::new(true, &[]);
        let state = sb.ticks("present", 10);
        sb.report("蓋閉じ + 外部あり × 10 周期（新）", &state);
        assert_eq!(sb.calls(), Vec::<String>::new(), "使用中の画面を消した");
        assert!(state.lid_closed && state.lid_sleep_disabled, "前提");
        assert!(!state.display_sleep_forced);
        assert_eq!(
            state.display_sleep_skip,
            Some(DisplaySleepSkip::ExternalDisplay)
        );
        assert_eq!(state.to_json()["display_sleep_skip"], "external-display");
        // `status`（MCP / CLI が IPC で読む口）も同じ理由を返し、JSON の往復で落ちない
        let status = sleep_guard::status(SleepGuardConfig::default());
        assert_eq!(status.display_sleep_skip, state.display_sleep_skip);
        assert_eq!(
            SleepGuardState::from_json(&status.to_json())
                .expect("読み戻せる")
                .display_sleep_skip,
            state.display_sleep_skip
        );
        assert_eq!(sb.display_log(), Vec::<String>::new());
    }

    /// A/B: #3142 より前の判定は、同じ状況の最初の周期で消灯を打つ（症状の再現。受けるのは偽の `pmset`）
    #[test]
    fn 旧い判定は使用中の画面を消してしまう() {
        if tako_core::run_alone!(旧い判定は使用中の画面を消してしまう) {
            return;
        }
        let sb = Sandbox::new(true, &[(display_sleep::LEGACY_ENV, "1")]);
        let state = sb.ticks("present", 1);
        sb.report(
            "蓋閉じ + 外部あり × 1 周期（旧 = TAKO_3142_LEGACY=1）",
            &state,
        );
        assert_eq!(sb.calls(), vec![OFF]);
    }

    /// 受け入れ条件 2: 外部なしは 1 回だけ・外れたらそこで・蓋の開 → 閉でもう一度
    #[test]
    fn 外部が無ければ1回だけ消し外れるたびと閉じ直すたびに消す() {
        if tako_core::run_alone!(外部が無ければ1回だけ消し外れるたびと閉じ直すたびに消す)
        {
            return;
        }
        let sb = Sandbox::new(true, &[]);
        let state = sb.ticks("absent", 6);
        sb.report("蓋閉じ + 外部なし × 6 周期（新）", &state);
        assert_eq!(
            sb.calls(),
            vec![OFF],
            "#311: 外部なしの蓋閉じは 1 回だけ消す"
        );
        assert!(state.display_sleep_forced);
        assert_eq!(state.display_sleep_skip, None);
        assert_eq!(sb.display_log().len(), 1, "{:?}", sb.display_log());

        let state = sb.ticks("present", 3);
        assert!(!state.display_sleep_forced, "つないだら消灯済みではない");
        assert_eq!(sb.calls().len(), 1);
        let state = sb.ticks("absent", 4);
        sb.report("続けて外部をつないで外した（新）", &state);
        assert_eq!(sb.calls().len(), 2, "蓋閉じのまま外れたら、そこで消す");

        sb.set("AppleClamshellState", "0");
        let state = sb.ticks("absent", 2);
        assert!(!state.display_sleep_forced && state.display_sleep_skip.is_none());
        assert_eq!(sb.calls().len(), 2, "蓋が開いている間は消さない");
        sb.set("AppleClamshellState", "1");
        let state = sb.ticks("absent", 4);
        sb.report("続けて蓋を開けて閉じた（新）", &state);
        assert_eq!(sb.calls().len(), 3, "閉じ直したらもう一度消す");
    }

    /// 外部ディスプレイを調べられないときは打たない（使用中の画面を消す側へ倒さない）
    #[test]
    fn 調べられないときは消さない() {
        if tako_core::run_alone!(調べられないときは消さない) {
            return;
        }
        let sb = Sandbox::new(true, &[]);
        let state = sb.ticks("error", 6);
        sb.report("蓋閉じ + 調べられない × 6 周期（新）", &state);
        assert_eq!(sb.calls(), Vec::<String>::new());
        assert_eq!(
            state.display_sleep_skip,
            Some(DisplaySleepSkip::DisplaysUnknown)
        );
    }

    /// 受け入れ条件 3: 検証プロセスは、偽の `pmset` が無ければ何も起こさない（消灯済みとも言わない）
    #[test]
    fn 検証プロセスは偽物が無ければ何も起こさない() {
        if tako_core::run_alone!(検証プロセスは偽物が無ければ何も起こさない) {
            return;
        }
        let sb = Sandbox::new(false, &[]);
        let state = sb.ticks("absent", 6);
        sb.report("蓋閉じ + 外部なし・偽の pmset なし（新）", &state);
        assert!(!state.display_sleep_forced);
        assert_eq!(
            state.display_sleep_skip,
            Some(DisplaySleepSkip::Verification)
        );
        assert_eq!(sb.display_log(), Vec::<String>::new());
    }
}

// ---------------------------------------------------------------------------
// 番犬: 消灯を打つ口は 1 か所で、判定と検証プロセスの門を必ず通る
// ---------------------------------------------------------------------------

const IOKIT: &str = "crates/tako-control/src/platform/power/iokit.rs";
const LID: &str = "crates/tako-control/src/platform/lid.rs";

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crates/tako-control の 2 つ上がワークスペースルート")
        .to_path_buf()
}

/// `dir` の下の `ext` のファイル（ワークスペースからの相対）
fn files(dir: &str, ext: &str) -> Vec<String> {
    let root = workspace_root();
    let mut stack = vec![root.join(dir)];
    let mut out = Vec::new();
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).expect("読める") {
            let path = entry.expect("読める").path();
            if path.is_dir() {
                if !path
                    .file_name()
                    .is_some_and(|n| n == "target" || n == "node_modules")
                {
                    stack.push(path);
                }
            } else if path.extension().is_some_and(|e| e == ext) {
                out.push(
                    path.strip_prefix(&root)
                        .expect("ワークスペースの中")
                        .to_string_lossy()
                        .replace('\\', "/"),
                );
            }
        }
    }
    out.sort();
    out
}

fn read(rel: &str) -> String {
    std::fs::read_to_string(workspace_root().join(rel))
        .unwrap_or_else(|e| panic!("{rel} が読める: {e}"))
}

/// 本番コード（テスト領域とコメントを潰した本文）の中の `needle` の行（`file:line`）
fn sites(rel: &str, src: &str, needle: &str) -> Vec<String> {
    without_comments(&production_range::scan(src).text)
        .lines()
        .enumerate()
        .filter(|(_, l)| l.contains(needle))
        .map(|(i, _)| format!("{rel}:{}", i + 1))
        .collect()
}

/// シェルの、コメントでない行の `displaysleepnow`（`file:line`）
fn shell_sites(rel: &str, src: &str) -> Vec<String> {
    src.lines()
        .enumerate()
        .filter(|(_, l)| !l.trim_start().starts_with('#') && l.contains("displaysleepnow"))
        .map(|(i, _)| format!("{rel}:{}", i + 1))
        .collect()
}

#[test]
fn 消灯を打つ口は1か所のまま() {
    let mut literals = Vec::new();
    let mut callers = Vec::new();
    for dir in [
        "crates/tako-core/src",
        "crates/tako-control/src",
        "crates/tako-app/src",
        "crates/tako-cli/src",
    ] {
        for rel in files(dir, "rs") {
            let src = read(&rel);
            literals.extend(sites(&rel, &src, "\"displaysleepnow\""));
            callers.extend(sites(&rel, &src, "iokit::force_display_sleep"));
        }
    }
    assert!(
        literals.len() == 1 && literals[0].starts_with(IOKIT),
        "`pmset displaysleepnow` を打つ所が `{IOKIT}` の `force_display_sleep` の外にある: {literals:?}。\
         検証プロセスの門を通らないと、検証のたびに利用者の画面が消えてロックされる（#3142）"
    );
    assert!(
        callers.len() == 1 && callers[0].starts_with(LID),
        "`force_display_sleep` を `{LID}` の `sync_display_sleep` の外から呼んでいる: {callers:?}。\
         判定（`lid::display_sleep`）を通らないと、外部ディスプレイで使用中の画面を消す（#3142）"
    );

    let scripts: Vec<String> = files("scripts", "sh")
        .iter()
        .flat_map(|rel| shell_sites(rel, &read(rel)))
        .collect();
    assert!(
        scripts.is_empty(),
        "検証スクリプトが本物の画面を消す: {scripts:?}（偽の置き場の `pmset` の記録で見ること。#3142）"
    );
}

#[test]
fn 番犬は増えた口を名指す() {
    let injected = "fn f() {\n    Command::new(\"pmset\").arg(\"displaysleepnow\");\n}\n";
    assert_eq!(
        sites("x.rs", injected, "\"displaysleepnow\""),
        vec!["x.rs:2"]
    );
    // 説明とテスト領域は数えない
    let quiet =
        "// \"displaysleepnow\"\n#[cfg(test)]\nmod tests {\n    const S: &str = \"displaysleepnow\";\n}\n";
    assert_eq!(
        sites("x.rs", quiet, "\"displaysleepnow\""),
        Vec::<String>::new()
    );
    assert_eq!(
        shell_sites("x.sh", "# pmset displaysleepnow\npmset displaysleepnow\n"),
        vec!["x.sh:2"]
    );
}
