//! Windows のテストが**コンパイルできること**を CI が守っている番犬（#1264）
//!
//! `crates/tako-core/tests/shell_integration_powershell.rs` のように
//! `#![cfg(windows)]` で始まるテストファイルは、macOS では**空クレート**として
//! コンパイルされる。そのうえ CI の Windows ジョブは
//!
//! - `cargo build --workspace` が blocking — だが `tests/` のターゲットは作らない
//! - `cargo test --workspace` は `continue-on-error: true`（#583。POSIX 前提の
//!   既存テストが落ちているあいだテスト結果を非ブロッキングにしていた。
//!   **#1278 で解除した**ので現在は blocking）
//!
//! という組み合わせだったので、**Windows のテストが 1 件も走らない壊れ方が
//! 両ジョブをすり抜けた**（#1264。#1199 の検証ブロックが変数の無い関数へ入り
//! `E0425` × 3 で 102 秒後にコンパイルエラー終了。実機のベースライン照合・
//! フレーク調査が全部止まった）。
//!
//! 手当ては「テストの**コンパイル**だけを blocking にする」1 ステップ
//! （`cargo test --workspace --no-run`）。テスト結果の扱い（#583）は変えない。
//! そのステップが消える / 非ブロッキングへ倒されると同じ穴が開くので、ここで拘束する。
//!
//! ## 現行契約（#1278 で更新・#3134 で 2 本のジョブに分けた）
//!
//! Windows の CI は `windows`（ビルド + setup + 名指しの実行検査）と `windows-tests`（全数のテスト）が並走する。
//! 1 本に直列だった頃は、ランナーが遅い段の run でキャッシュが当たっても 74〜83 分（上限 90 分の 82〜92%）かかり、
//! 手前の段が 1 つ赤いと全数が 1 件も走らなかった（#3134）。
//!
//! 1. `windows-tests` の `cargo test --workspace --no-run` = **コンパイルだけ**を見る blocking ステップ（#1264）
//! 2. `windows-tests` の `cargo test --workspace --no-fail-fast` = **結果まで** blocking（#1278）。
//!    `--no-fail-fast` が要るのは、既定の cargo が最初に落ちたテストバイナリで打ち切り、
//!    その先のクレートを 1 件も走らせないため（実測 2026-09-22 の main: tako-app の
//!    1 件で止まり tako-control / tako-core は 0 件）。全数が採れないと
//!    「直したら次が出る」を 1 PR 1 往復でしか進められない
//! 3. 名指しの小さな実行ステップ（Win32 FFI = #1282 / psmux = #1314 ほか）は `windows` に blocking で置き、
//!    **`--workspace` を付けてはいけない**。全数ステップを 1 本に保ち、
//!    「どのステップが何を見たか」をログから読めるようにするため
//! 4. コンパイラの警告 0 件のゲート（#1537 / #1827）= `scripts/warning-gate.sh` に
//!    `cargo build --workspace`（`windows`）と `cargo test --workspace --no-run`（`windows-tests`）を通す
//!    blocking ステップ。数える単位を組んだジョブに 1 本ずつ置く。
//!    Windows の cfg の内側だけで出る警告は macOS の clippy（`-D warnings`）からは見えず、
//!    ゲートが無いあいだに 36 件まで積み上がった。1 の「コンパイル検査」の数には入れない
//! 5. 2 本のジョブは互いを待たず（`needs: changes` だけ）、同じ判定（`if:`）で走る。片方が赤でももう片方の
//!    結果が残り、docs だけの PR では両方 skip される
//! 6. clippy の指摘 0 件のゲート（#2850）= 同じ `scripts/warning-gate.sh` に、macOS の lint のジョブ
//!    （`macos-checks`。#3126 でテストの列の `macos` ジョブから分けた）の clippy と
//!    **同じ feature 宇宙**の `cargo clippy` を全部通す blocking ステップ。Windows の cfg の内側は
//!    macOS の clippy から見えず、Windows の clippy は着手時まで一度も回っていなかった（13 件）。
//!    **windows / windows-tests の段ではなく、並走する別ジョブ `windows-clippy`** に置く（clippy は build の成果物を
//!    使い回せず、段にするとそのジョブが約 13 分伸びる）
//!
//! Windows に存在しない仕組みを見るテストは、**理由つきで名指し skip**
//! （`#[cfg(...)]` / `#[cfg_attr(windows, ignore = "理由")]`）へ寄せた。
//! 理由の無い skip が増えないことは `issue1278_ignore_reason_watchdog` が見る。

use std::path::{Path, PathBuf};

#[path = "common/ci_windows.rs"]
mod ci_windows;
use ci_windows::{is_full_run, job_body, job_steps, parallel_full_run, CHECKS_JOB, TESTS_JOB};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("リポジトリルート")
}

fn ci_yaml() -> String {
    let path = repo_root().join(".github/workflows/ci.yml");
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{} を読めない: {e}", path.display()))
}

/// 警告ゲート（#1537）の 1 実装。CI の Windows の 2 本のジョブと `scripts/check-windows.sh` が通す
const WARNING_GATE: &str = "scripts/warning-gate.sh";

/// 任意依存の winget の実走（#2433）。Git を一度外すので `windows` ジョブの最後に置く
const DEPS_REAL: &str = "test-deps-install-2433.ps1 -Mode real";

/// Windows の clippy のゲートを持つ job（#2850。ほかの 2 本と並走する）
const CLIPPY_JOB: &str = "windows-clippy";

/// macOS の fmt + clippy の 3 宇宙を持つ job（#3126。テストの列の `macos` ジョブから分けて並走させる）
const MAC_LINT_JOB: &str = "macos-checks";

/// macOS のビルド + 全テストの job（#3126 で lint とスクリプトの検査を外した。最長の列）
const MAC_TEST_JOB: &str = "macos";

/// コメント行（`#` 始まり）を落とす。説明文の中の文字列に当たって誤検知しないため
fn without_comments(source: &str) -> String {
    source
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n")
}

/// ジョブの見出し（字下げ 4 の `key:`）の行
fn header(body: &str, key: &str) -> Option<String> {
    body.lines()
        .find(|line| line.starts_with(&format!("    {key}:")))
        .map(|line| line.trim_end().to_string())
}

/// ツールチェーンの段と、その版
fn toolchain(steps: &[String]) -> Option<(&String, String)> {
    let step = steps
        .iter()
        .find(|s| s.contains("dtolnay/rust-toolchain"))?;
    let version = step
        .lines()
        .find_map(|line| line.trim().strip_prefix("toolchain: "))?;
    Some((step, version.to_string()))
}

/// 問題を集める側の型。読めないこと（ジョブが無い）も 1 件の問題として返す
type Problems = Vec<String>;

fn collect(check: impl FnOnce(&mut Problems) -> Result<(), String>) -> Problems {
    let mut out = Problems::new();
    if let Err(e) = check(&mut out) {
        out.push(e);
    }
    out
}

/// #1264: `windows-tests` がテストのコンパイルだけを blocking で検査する
fn compile_problems(ci: &str) -> Problems {
    collect(|out| {
        let steps = job_steps(ci, TESTS_JOB)?;
        // 警告ゲート（#1537）も `cargo test --workspace --no-run` を通すが、テストのコンパイルの
        // 担当ではない（済んだ単位の警告を再生させて数えるだけ）ので数に入れない
        let compile: Vec<&String> = steps
            .iter()
            .filter(|s| {
                s.contains("cargo test") && s.contains("--no-run") && !s.contains(WARNING_GATE)
            })
            .collect();
        let [compile] = compile[..] else {
            return Err(format!(
                "{TESTS_JOB} ジョブの「テストのコンパイルだけを検査する」段（cargo test --workspace --no-run）が \
                 1 本でない: {} 本（#1264。`cargo build --workspace` は tests/ を作らないので、これが無いと \
                 Windows のテストが 1 件も走らない壊れ方の原因がコンパイルなのか結果なのか読めない）",
                compile.len()
            ));
        };
        if !compile.contains("--workspace") {
            out.push(format!(
                "コンパイル検査がワークスペース全体を見ていない（#1264）\n{compile}"
            ));
        }
        if compile.contains("continue-on-error") {
            out.push(format!(
                "コンパイル検査が非ブロッキングになっている（#1264）\n{compile}"
            ));
        }
        if !compile.contains("id: test-build") {
            out.push(format!(
                "テストのコンパイルの段に id: test-build が無い（#1537 のゲートの if が参照する）\n{compile}"
            ));
        }
        Ok(())
    })
}

/// #1278: ワークスペース全体のテスト結果が **blocking** で、しかも
/// **全数が採れる形**（`--no-fail-fast`）で回っていること。
///
/// #583 はここを `continue-on-error: true` で据え置いていたが、そのあいだに
/// Windows の未検出が溜まり、実機のベースラインが 19 → 24 件まで増えた（#1278）。
/// 倒し戻されると同じことが起きるので、両方をここで拘束する
fn full_run_problems(ci: &str) -> Problems {
    collect(|out| {
        let full = parallel_full_run(ci)?;
        if full.contains("continue-on-error") {
            out.push(format!(
                "Windows のテスト結果が非ブロッキングへ戻されている（#1278 で blocking 化した。\
                 非ブロッキングだと壊れても緑のまま通り、実機のベースラインが黙って増える）\n{full}"
            ));
        }
        // 段の名前にも `--no-fail-fast` と書いてあるので、コマンドの形で見る
        if !full.contains("cargo test --workspace --no-fail-fast") {
            out.push(format!(
                "全数が採れない（#1278）。既定の cargo は最初に落ちたテストバイナリで打ち切るので、\
                 その先のクレートが 1 件も走らない = 1 回の CI で 1 件しか直せない\n{full}"
            ));
        }
        // #1282 / #1314: 名指しの小さな検査は blocking で置いてよいが、**ワークスペース全体を
        // 巻き込んではいけない**。`--no-run` だけの段も `windows` に置かない（遅い段で 16〜18 分の重なり = #3134）
        for step in job_steps(ci, CHECKS_JOB)? {
            if step.contains("cargo test --workspace") {
                out.push(format!(
                    "{CHECKS_JOB} ジョブの段が `cargo test --workspace` を持っている（#3134。テストのコンパイルと\
                     全数は {TESTS_JOB} ジョブの担当）\n{step}"
                ));
            }
        }
        // 最長の列なので、名指しの検査を足さない（足す先は windows ジョブ）
        for step in job_steps(ci, TESTS_JOB)? {
            if step.contains("cargo test") && !step.contains("--workspace") {
                out.push(format!(
                    "{TESTS_JOB} ジョブに名指しのテストの段がある（#3134。Windows の最長の列が伸びる。\
                     {CHECKS_JOB} ジョブに置く）\n{step}"
                ));
            }
        }
        Ok(())
    })
}

/// #1282: macOS で 1 行も実行できない Windows 固有コードが、名指しの段で**実際に走る**こと。
///
/// 全数の中でも走るが、全数が赤いときに Win32 FFI（`NtQueryInformationProcess` でのコマンドライン /
/// `GetProcessTimes` での起動時刻）が通ったのかは段の名前からは読めない。構造体レイアウトの転記ミス・
/// 情報クラス番号・`FILETIME` の起点はそこでしか捕まらない
fn ffi_problems(ci: &str) -> Problems {
    collect(|out| {
        let ffi: Vec<String> = job_steps(ci, CHECKS_JOB)?
            .into_iter()
            .filter(|s| s.contains("cargo test") && s.contains("platform::procinfo"))
            .collect();
        let [ffi] = &ffi[..] else {
            return Err(format!(
                "Windows の FFI を実際に叩く検査の段が 1 本でない: {} 本（#1282。\
                 `cargo test -p tako-core --lib platform::procinfo` を {CHECKS_JOB} ジョブへ置くこと）",
                ffi.len()
            ));
        };
        if ffi.contains("continue-on-error") {
            out.push(format!(
                "FFI の実行検査が非ブロッキングになっている（#1282。壊れても緑のまま通る）\n{ffi}"
            ));
        }
        Ok(())
    })
}

/// #1537 / #1827: Windows の cfg の内側だけで出るコンパイラの警告を **0 件に保つ** ゲートが、
/// ビルドとテストのコンパイルの両方を見る形で blocking に置かれていること。
///
/// macOS は clippy の `-D warnings` で 0 件を保っているが、Windows の cfg の内側（unix 向けの補助が
/// Windows で未使用 など）は見えない。ゲートが無いあいだに 9 月の 31 件から 11 月の 36 件まで
/// 積み上がり、新しい警告が埋もれていた。
///
/// - `cargo build` も数える: 統合テストの無い tako-app の**非テストの bin** は `--no-run` では
///   作られないので、製品コードの dead_code（11 月の 36 件のうち 11 件）が見えなくなる
/// - 数えるのは、その単位を組んだジョブ（#3134）。別のジョブで数えると丸ごと組み直しになる
/// - 組む段が通っていれば、途中の検査やテストの全数が赤でも走る（`!cancelled()` + 組む段の結論）
/// - Windows ジョブで `RUSTFLAGS` を env に置かない: `.cargo/config.toml` の
///   `[target.x86_64-pc-windows-msvc] rustflags`（`+crt-static` = #587）を丸ごと上書きし、
///   配布物が VC++ の DLL を要求する形に変わる（`-D warnings` を RUSTFLAGS で渡す形へ「簡単に」しない）
fn gate_problems(ci: &str) -> Problems {
    collect(|out| {
        for (id, command, build_id) in [
            (CHECKS_JOB, "cargo build --workspace", "build"),
            (TESTS_JOB, "cargo test --workspace --no-run", "test-build"),
        ] {
            let steps = job_steps(ci, id)?;
            let gates: Vec<usize> = (0..steps.len())
                .filter(|&i| steps[i].contains(&format!("{WARNING_GATE} {command}")))
                .collect();
            let [gate_at] = gates[..] else {
                out.push(format!(
                    "{id} ジョブに警告 0 件のゲート（{WARNING_GATE} {command}）の段が 1 本でない: {} 本（#1537。\
                     build は tako-app の非テストの bin、test --no-run はテストの cfg の内側と統合テストの担当）",
                    gates.len()
                ));
                continue;
            };
            let gate = &steps[gate_at];
            if gate.contains("continue-on-error") {
                out.push(format!(
                    "{id} ジョブの警告ゲートが非ブロッキングになっている（#1537。警告が積み上がった元の形）\n{gate}"
                ));
            }
            if !(gate.contains("!cancelled()")
                && gate.contains(&format!("steps.{build_id}.outcome == 'success'")))
            {
                out.push(format!(
                    "{id} ジョブの警告ゲートが `{command}` の成否だけで走る形になっていない（#1537。\
                     途中の検査やテストが赤でも警告の結果を同じ CI で読むため）\n{gate}"
                ));
            }
            // 組む段（id 付き）→ それを使う段 → ゲート
            let run = format!("run: {command}\n");
            match steps.iter().position(|s| s.contains(&run)) {
                Some(at) if steps[at].contains(&format!("id: {build_id}\n")) => {
                    let last_run = steps
                        .iter()
                        .rposition(|s| s.contains("cargo test") && !s.contains(WARNING_GATE))
                        .unwrap_or(at);
                    if gate_at < at || gate_at < last_run {
                        out.push(format!(
                            "{id} ジョブの警告ゲートが `{command}` とテストの段より手前にある（#1537。\
                             再生させる単位が揃ってから数える。手前だと組む時間がゲートに乗り、赤いと後ろが走らない）"
                        ));
                    }
                }
                Some(at) => out.push(format!(
                    "{id} ジョブの `{command}` の段に id: {build_id} が無い（#1537 のゲートの if が参照する）\n{}",
                    steps[at]
                )),
                None => out.push(format!("{id} ジョブに `{command}` の段が無い（#1264 / #1537）")),
            }
            if job_body(ci, id)?.contains("RUSTFLAGS") {
                out.push(format!(
                    "{id} ジョブが RUSTFLAGS を置いている（#1537。.cargo/config.toml の +crt-static = #587 を\
                     上書きする。警告は {WARNING_GATE} で数える）"
                ));
            }
        }
        // Git を外して入れ直す実走（#2433）は、git を使う段とゲートを後ろに残さない = ジョブの最後
        let checks = job_steps(ci, CHECKS_JOB)?;
        if !checks.last().is_some_and(|s| s.contains(DEPS_REAL)) {
            out.push(format!(
                "任意依存の winget の実走（{DEPS_REAL}）が {CHECKS_JOB} ジョブの最後の段でない（#2433。Git を一度外すので、\
                 PATH の git を使う段を後ろに置かない）"
            ));
        }
        Ok(())
    })
}

/// #3134: `windows` と `windows-tests` が、互いを待たず・同じ判定で・同じ土台の上で並走すること
fn parallel_problems(ci: &str) -> Problems {
    collect(|out| {
        let checks = job_body(ci, CHECKS_JOB)?;
        let tests = job_body(ci, TESTS_JOB)?;
        for (id, body) in [(CHECKS_JOB, &checks), (TESTS_JOB, &tests)] {
            if header(body, "runs-on").as_deref() != Some("    runs-on: windows-latest") {
                out.push(format!("{id} ジョブが Windows のランナーで回っていない"));
            }
            if header(body, "needs").as_deref() != Some("    needs: changes") {
                out.push(format!(
                    "{id} ジョブの needs が変更範囲の判定（changes = #2084）だけになっていない（#3134。判定を待たないと \
                     docs だけの PR でも走り、もう 1 本を待つと並走にならず、待つ相手が赤いときに結果が残らない）: {:?}",
                    header(body, "needs")
                ));
            }
            if header(body, "continue-on-error").is_some() {
                out.push(format!(
                    "{id} ジョブが非ブロッキングになっている（#1278 / #3134）"
                ));
            }
        }
        if header(&checks, "if").is_none() || header(&checks, "if") != header(&tests, "if") {
            out.push(format!(
                "{CHECKS_JOB} と {TESTS_JOB} の走らせる判定（if:）が違う（#3134。分ける前と同じく、docs だけなら両方 skip・\
                 定期実行では両方走る）: {:?} / {:?}",
                header(&checks, "if"),
                header(&tests, "if")
            ));
        }
        let (checks, tests) = (job_steps(ci, CHECKS_JOB)?, job_steps(ci, TESTS_JOB)?);
        let version = |steps: &[String]| toolchain(steps).map(|(_, v)| v);
        if version(&checks).is_none() || version(&checks) != version(&tests) {
            out.push(format!(
                "{CHECKS_JOB} と {TESTS_JOB} のツールチェーンの版が違う（#3134。違う rustc でビルドとテストを見ることになり、\
                 {TESTS_JOB} が読むキャッシュの鍵も外れる）: {:?} / {:?}",
                version(&checks),
                version(&tests)
            ));
        }
        // 2 か所に同じ段を持つので、片方だけ直したらここで落とす
        let spectre = |steps: &[String]| {
            steps
                .iter()
                .find(|s| s.contains("VC.Runtimes.x86.x64.Spectre"))
                .cloned()
        };
        if spectre(&checks).is_none() || spectre(&checks) != spectre(&tests) {
            out.push(format!(
                "Spectre-mitigated libs を入れる段が {CHECKS_JOB} と {TESTS_JOB} で同じでない（#3134。gpui のリンクに要る。\
                 直すときは両方を直す）"
            ));
        }
        Ok(())
    })
}

/// この番犬が見る契約の全部（注入の自己検査が使う）
fn all_problems(ci: &str) -> Problems {
    [
        compile_problems,
        full_run_problems,
        ffi_problems,
        gate_problems,
        parallel_problems,
    ]
    .iter()
    .flat_map(|check| check(ci))
    .collect()
}

fn assert_none(problems: Problems) {
    assert!(problems.is_empty(), "{}", problems.join("\n---\n"));
}

#[test]
fn windowsジョブがテストのコンパイルをblockingで検査する() {
    assert_none(compile_problems(&ci_yaml()));
}

#[test]
fn windowsジョブのテスト結果がblockingで全数を採る() {
    assert_none(full_run_problems(&ci_yaml()));
}

#[test]
fn windows固有ffiの実行検査がblockingで置かれている() {
    assert_none(ffi_problems(&ci_yaml()));
}

/// [`gate_problems`] に加えて、手元の `scripts/check-windows.sh` も同じ 1 実装を通す（手元と CI で数え方をずらさない）
#[test]
fn windowsジョブがコンパイラの警告を0件に保つ() {
    assert_none(gate_problems(&ci_yaml()));
    let check = std::fs::read_to_string(repo_root().join("scripts/check-windows.sh"))
        .expect("scripts/check-windows.sh を読める");
    assert!(
        without_comments(&check).contains(WARNING_GATE),
        "scripts/check-windows.sh が警告ゲートを通していない（#1537。手元の xwin check と CI で\
         数え方がずれる）"
    );
}

#[test]
fn issue3134_windowsの全数のテストは名指しの検査と並走する() {
    assert_none(parallel_problems(&ci_yaml()));
}

/// ジョブ 1 本の本文だけを書き換えた写し（ほかのジョブの同じ行に当てない）。何も変わらなければ止める
fn edit_job(ci: &str, id: &str, edit: impl Fn(&str) -> String) -> String {
    let head = format!("\n  {id}:\n");
    let start = ci.find(&head).expect("ジョブの見出し") + head.len();
    let len = ci[start..]
        .split_inclusive('\n')
        .take_while(|l| l.trim().is_empty() || l.starts_with("    "))
        .map(str::len)
        .sum::<usize>();
    let body = &ci[start..start + len];
    let edited = edit(body);
    assert_ne!(body, edited, "{id} への注入が何も変えていない");
    format!("{}{edited}{}", &ci[..start], &ci[start + len..])
}

/// 段（`      - ` から次の段の手前まで）を 1 つ抜いて、（残り, 抜いた段）を返す
fn take_step(body: &str, needle: &str) -> (String, String) {
    let mut steps: Vec<String> = Vec::new();
    for line in body.split_inclusive('\n') {
        if line.starts_with("      - ") || steps.is_empty() {
            steps.push(String::new());
        }
        steps.last_mut().expect("直前に 1 本ある").push_str(line);
    }
    let at = steps
        .iter()
        .position(|s| s.starts_with("      - ") && without_comments(s).contains(needle))
        .unwrap_or_else(|| panic!("注入する段が無い: {needle}"));
    let step = steps.remove(at);
    (steps.concat(), step)
}

/// 分けた形を崩した写しを、番犬が理由を名指しして落とす（#3134）
#[test]
fn issue3134_分けた形を崩した写しを名指しで落とす() {
    let ci = ci_yaml();
    assert_none(all_problems(&ci));
    const FULL: &str = "run: cargo test --workspace --no-fail-fast";
    const COMPILE: &str = "id: test-build";
    let gate_of = |command: &str| format!("{WARNING_GATE} {command}");
    let test_gate = gate_of("cargo test --workspace --no-run");
    let build_gate = gate_of("cargo build --workspace");
    let drop_step = |id: &str, needle: &str| edit_job(&ci, id, |b| take_step(b, needle).0);
    let swap = |id: &str, from: &str, to: &str| edit_job(&ci, id, |b| b.replacen(from, to, 1));
    // 段を抜いて、別の段の直前へ移す
    let move_before = |id: &str, needle: &str, before: &str| {
        edit_job(&ci, id, |b| {
            let (rest, step) = take_step(b, needle);
            let (_, target) = take_step(&rest, before);
            rest.replacen(&target, &format!("{step}{target}"), 1)
        })
    };
    let blocking_off = |id: &str, needle: &str| {
        edit_job(&ci, id, |b| {
            let (_, step) = take_step(b, needle);
            let first = step.split_inclusive('\n').next().expect("段の 1 行目");
            let soft = step.replacen(
                first,
                &format!("{first}        continue-on-error: true\n"),
                1,
            );
            b.replacen(&step, &soft, 1)
        })
    };
    let full_step = |b: &str| {
        format!(
            "{}      - name: 全数\n        {FULL}\n",
            b.trim_end_matches('\n').to_owned() + "\n"
        )
    };
    let if_line = header(&job_body(&ci, TESTS_JOB).expect("本文"), "if").expect("if の行");

    let cases: Vec<(&str, String, &str)> = vec![
        ("全数の段を消す", drop_step(TESTS_JOB, FULL), "1 本でない: 0 本（#1278"),
        ("全数を windows へ戻す", edit_job(&ci, CHECKS_JOB, full_step), "windows ジョブに全数のテストの段がある"),
        ("全数を 2 本にする", edit_job(&ci, TESTS_JOB, full_step), "1 本でない: 2 本（#1278"),
        ("全数を非ブロッキングにする", blocking_off(TESTS_JOB, FULL), "テスト結果が非ブロッキング"),
        ("--no-fail-fast を外す", swap(TESTS_JOB, " --no-fail-fast\n", "\n"), "全数が採れない"),
        ("テストのコンパイルの段を消す", drop_step(TESTS_JOB, COMPILE), "1 本でない: 0 本（#1264"),
        ("テストのコンパイルを非ブロッキングにする", blocking_off(TESTS_JOB, COMPILE), "コンパイル検査が非ブロッキング"),
        ("テストのコンパイルの id を消す", swap(TESTS_JOB, "        id: test-build\n", ""), "id: test-build が無い"),
        (
            "テストのコンパイルを windows でも回す",
            edit_job(&ci, CHECKS_JOB, |b| b.replacen("run: cargo build --workspace\n", "run: cargo test --workspace --no-run\n", 1)),
            "windows ジョブの段が `cargo test --workspace` を持っている",
        ),
        ("名指しの検査を windows-tests へ足す", swap(
                TESTS_JOB,
                FULL,
                &format!("{FULL}\n      - name: 名指し\n        run: cargo test -p tako-core --lib"),
            ), "名指しのテストの段がある"),
        ("FFI の段を消す", drop_step(CHECKS_JOB, "platform::procinfo"), "FFI を実際に叩く検査の段が 1 本でない: 0 本"),
        ("windows-tests の needs を外す", swap(TESTS_JOB, "    needs: changes\n", ""), "windows-tests ジョブの needs"),
        ("windows の needs を外す", swap(CHECKS_JOB, "    needs: changes\n", ""), "windows ジョブの needs"),
        (
            "windows-tests が windows を待つ",
            swap(TESTS_JOB, "    needs: changes\n", "    needs: [changes, windows]\n"),
            "windows-tests ジョブの needs",
        ),
        ("windows-tests の if を消す", swap(TESTS_JOB, &format!("{if_line}\n"), ""), "走らせる判定（if:）が違う"),
        (
            "windows-tests だけ定期実行で走らせない",
            swap(TESTS_JOB, &if_line, &format!("{if_line} && github.event_name != 'schedule'")),
            "走らせる判定（if:）が違う",
        ),
        (
            "windows-tests をジョブごと非ブロッキングにする",
            swap(TESTS_JOB, "    needs: changes\n", "    needs: changes\n    continue-on-error: true\n"),
            "windows-tests ジョブが非ブロッキング",
        ),
        ("テストの警告ゲートを消す", drop_step(TESTS_JOB, &test_gate), "windows-tests ジョブに警告 0 件のゲート"),
        ("ビルドの警告ゲートを消す", drop_step(CHECKS_JOB, &build_gate), "windows ジョブに警告 0 件のゲート"),
        (
            "テストの警告ゲートを --no-run の前へ動かす",
            move_before(TESTS_JOB, &test_gate, COMPILE),
            "windows-tests ジョブの警告ゲートが `cargo test --workspace --no-run` とテストの段より手前",
        ),
        (
            "テストの警告ゲートを全数の前へ動かす",
            move_before(TESTS_JOB, &test_gate, FULL),
            "windows-tests ジョブの警告ゲートが `cargo test --workspace --no-run` とテストの段より手前",
        ),
        (
            "ビルドの警告ゲートをビルドの前へ動かす",
            move_before(CHECKS_JOB, &build_gate, "id: build\n"),
            "windows ジョブの警告ゲートが `cargo build --workspace` とテストの段より手前",
        ),
        (
            "警告ゲートを全数の成否に依らせる",
            swap(TESTS_JOB, "if: ${{ !cancelled() && steps.test-build.outcome == 'success' }}", "if: ${{ success() }}"),
            "成否だけで走る形になっていない",
        ),
        ("警告ゲートを非ブロッキングにする", blocking_off(TESTS_JOB, &test_gate), "警告ゲートが非ブロッキング"),
        (
            "RUSTFLAGS を置く",
            swap(TESTS_JOB, "    steps:\n", "    env:\n      RUSTFLAGS: -D warnings\n    steps:\n"),
            "RUSTFLAGS を置いている",
        ),
        (
            "Git を外す実走を途中へ動かす",
            move_before(CHECKS_JOB, DEPS_REAL, &build_gate),
            "windows ジョブの最後の段でない",
        ),
        ("ツールチェーンの版をずらす", swap(TESTS_JOB, "toolchain: 1.", "toolchain: 2."), "ツールチェーンの版が違う"),
        ("Spectre の段を片方だけ直す", swap(TESTS_JOB, "\"--quiet\"", "\"--passive\""), "Spectre-mitigated libs を入れる段"),
        ("windows-tests ジョブを消す", ci.replacen("\n  windows-tests:\n", "\n  windows-other:\n", 1), "windows-tests ジョブが無い"),
    ];
    for (what, broken, want) in &cases {
        let got = all_problems(broken);
        assert!(
            got.iter().any(|p| p.contains(want)),
            "（注入）{what}: 「{want}」と名指ししない\n{}",
            got.join("\n---\n")
        );
    }
    // 切り出しの自己検査: 全数の段の見分けが、コンパイル検査と警告ゲートを全数と数えない
    assert!(is_full_run(FULL));
    assert!(!is_full_run("run: cargo test --workspace --no-run") && !is_full_run(&test_gate));
}

/// #2850: Windows の cfg の内側を clippy の指摘 0 件に保つ。
///
/// - **windows / windows-tests ジョブの段ではなく、並走する別ジョブ [`CLIPPY_JOB`] に置く**: clippy は check の
///   単位で組むのでビルドの成果物を使い回せず、段にするとそのジョブが約 13 分伸びる（windows ジョブの段だった
///   PR #2862 の実測で 81.5 分 = 上限 90 分の手前）。どちらへ戻してもここで落ちる
/// - macOS の lint のジョブ（[`MAC_LINT_JOB`]）の clippy と**同じ feature 宇宙を全部**回す
///   （片側だけ宇宙を足し引きしたらここで落ちる。着手時の 13 件のうち 1 件は visual-test の宇宙にしか出なかった）
/// - `-- -D warnings` を付けない: 最初に指摘の出たクレートで止まり、依存するクレートが検査されない。
///   件数と位置はゲート（[`WARNING_GATE`]）が数えて名指す（CI の注釈にも出る）
/// - Windows のランナーで回し、走らせる判定（`if:`）は macOS の lint のジョブと同じ行にする
///   （docs だけなら skip = #2084・定期実行では走らない）
/// - ツールチェーンに clippy を入れ（dtolnay の既定は minimal で clippy が無い）、版は windows ジョブと揃える
/// - キャッシュを持たない（臨界経路に乗らないのに、約 1.4 GiB で Actions のキャッシュの上限をあふれさせる）
/// - 手元の `scripts/check-windows.sh` も `cargo xwin clippy` で同じ宇宙を回す
/// - macOS の clippy はテストの列（[`MAC_TEST_JOB`]）に戻さない（#3126。1 本に直列だった頃は 79〜87 分で
///   上限 90 分に 3 本が打ち切られた。clippy は build の成果物を使い回せないので、戻すとその分だけ最長の列が伸びる）
#[test]
fn windowsのclippyの指摘を並走するジョブで0件に保つ() {
    let ci = ci_yaml();
    let body = |id: &str| job_body(&ci, id).unwrap_or_else(|e| panic!("{e}"));
    let steps = |id: &str| job_steps(&ci, id).unwrap_or_else(|e| panic!("{e}"));
    for id in [CHECKS_JOB, TESTS_JOB] {
        let windows = body(id);
        assert!(
            !windows.contains("cargo clippy"),
            "{id} ジョブに clippy の段がある（#2850。clippy は build の成果物を使い回せず、段にすると\
             約 13 分伸びて上限 90 分に近づく。並走する {CLIPPY_JOB} ジョブに置く）\n{windows}"
        );
    }
    let job = body(CLIPPY_JOB);
    let mac = body(MAC_LINT_JOB);
    let mac_test = body(MAC_TEST_JOB);
    assert!(
        !mac_test.contains("cargo clippy"),
        "{MAC_TEST_JOB} ジョブ（ビルド + 全テストの列）に clippy の段がある（#3126。clippy は build の成果物を\
         使い回せず、戻すと最長の列が伸びて上限 90 分の手前まで来る。並走する {MAC_LINT_JOB} ジョブに置く）\n{mac_test}"
    );

    // ジョブの見出し: Windows のランナー・変更範囲の判定を待つ・走らせる判定は macOS の lint のジョブと同じ行
    assert_eq!(
        header(&job, "runs-on").as_deref(),
        Some("    runs-on: windows-latest"),
        "{CLIPPY_JOB} ジョブが Windows のランナーで回っていない（#2850。Windows の cfg の内側は macOS の clippy から見えない）\n{job}"
    );
    assert_eq!(
        header(&job, "needs").as_deref(),
        Some("    needs: changes"),
        "{CLIPPY_JOB} ジョブが変更範囲の判定（#2084）を待っていない\n{job}"
    );
    let mac_if = header(&mac, "if")
        .unwrap_or_else(|| panic!("{MAC_LINT_JOB} ジョブに走らせる判定（if:）がある（#2084）"));
    assert_eq!(
        header(&job, "if"),
        Some(mac_if.clone()),
        "{CLIPPY_JOB} ジョブの走らせる判定が {MAC_LINT_JOB} ジョブ（macOS の lint）と違う（#2850。docs だけなら skip = #2084・\
         定期実行では走らない、に揃える）\n{job}"
    );

    let clippy_steps = steps(CLIPPY_JOB);
    let gate: Vec<&String> = clippy_steps
        .iter()
        .filter(|s| s.contains(&format!("{WARNING_GATE} cargo clippy")))
        .collect();
    assert_eq!(
        gate.len(),
        1,
        "{CLIPPY_JOB} ジョブに clippy の指摘 0 件のゲート（{WARNING_GATE} cargo clippy）の段が 1 本ない（#2850）。\
         Windows の cfg の内側は macOS の clippy から見えない\n{job}"
    );
    let gate = gate[0];

    // macOS の lint のジョブの clippy の宇宙（`run: cargo clippy … -- -D warnings`）をすべて Windows でも回す
    let universes: Vec<String> = mac
        .lines()
        .filter_map(|line| line.trim().strip_prefix("run: "))
        .filter(|cmd| cmd.starts_with("cargo clippy"))
        .map(|cmd| cmd.trim_end_matches("-- -D warnings").trim().to_string())
        .collect();
    assert!(
        universes.len() >= 3,
        "{MAC_LINT_JOB} ジョブの clippy の宇宙を読み取れない（この番犬の読み取りが壊れている）: {universes:?}"
    );
    for universe in &universes {
        assert!(
            gate.contains(&format!("{WARNING_GATE} {universe}")),
            "Windows の clippy のゲートが macOS の宇宙 `{universe}` を回していない（#2850。\
             feature の統合で片方の宇宙にしか出ない指摘がある）\n{gate}"
        );
    }
    assert!(
        !gate.contains("-D warnings"),
        "Windows の clippy のゲートに -D warnings が付いている（#2850。最初に指摘の出たクレートで止まり、\
         依存するクレートが検査されない。数えるのは {WARNING_GATE}）\n{gate}"
    );
    assert!(
        !job.contains("continue-on-error"),
        "Windows の clippy のゲートが非ブロッキングになっている（#2850）\n{job}"
    );
    assert!(
        gate.contains("exit \"$rc\""),
        "Windows の clippy のゲートが途中の宇宙の結果を捨てている（#2850。全部回してから終了コードを返す）\n{gate}"
    );
    assert!(
        !job.contains("Swatinem/rust-cache"),
        "{CLIPPY_JOB} ジョブがキャッシュを持っている（#2850。windows ジョブより先に終わるので速くしても CI の待ちは\
         縮まず、clippy の単位のキャッシュ約 1.4 GiB が Actions のキャッシュの上限 10 GiB をあふれさせて\
         macOS / Windows のビルドキャッシュを追い出しうる。理由の全文は ci.yml のこのジョブの上のコメント）\n{job}"
    );

    // ツールチェーン: clippy を入れ、版は windows ジョブ（build / test）と揃える
    let (clippy_toolchain, clippy_version) =
        toolchain(&clippy_steps).expect("clippy のジョブのツールチェーンの段と版");
    assert!(
        clippy_toolchain.contains("components:") && clippy_toolchain.contains("clippy"),
        "{CLIPPY_JOB} ジョブのツールチェーンに clippy が入っていない（#2850。dtolnay の既定は minimal）\n{clippy_toolchain}"
    );
    let checks_steps = steps(CHECKS_JOB);
    let (_, windows_version) =
        toolchain(&checks_steps).expect("windows ジョブのツールチェーンの段と版");
    assert_eq!(
        clippy_version, windows_version,
        "{CLIPPY_JOB} ジョブと windows ジョブのツールチェーンの版がずれている（#2850。lint と build / test で\
         違う rustc を見ることになる）"
    );

    let check = without_comments(
        &std::fs::read_to_string(repo_root().join("scripts/check-windows.sh"))
            .expect("scripts/check-windows.sh を読める"),
    );
    assert!(
        check.contains("cargo xwin clippy"),
        "scripts/check-windows.sh が clippy で見ていない（#2850。手元と CI で見る lint がずれる）"
    );
    for universe in &universes {
        let args = universe.trim_start_matches("cargo clippy").trim();
        assert!(
            check.contains(args),
            "scripts/check-windows.sh が macOS / CI の宇宙 `{universe}` を回していない（#2850）"
        );
    }
}
