//! 作業 dir が 8.3 の短い形（`C:\Users\<利用者名の頭>~1\…`）のときの事前信頼の鍵（#2843）。
//!
//! 2 本ある:
//!
//! - `issue2843_短い形の作業dirの鍵は長い形の鍵と渡された形の鍵`（常設・Windows の全数で走る）: 実在する短い形・
//!   `/` 区切り・verbatim の短い形から作った鍵の組が「長い形の鍵（#1886 の答え）・渡された形の鍵」になること、
//!   製品の事前信頼（`claude_tui::ensure_trusted_in`）が短い形の cwd を受けて両方を書くこと。
//!   `issue2843_戻せないパスは従来の答えのまま` は、戻せないパス（存在しない・`~` が長い名前の一部・空白と日本語を
//!   含む長い形・8.3 の名前が作られない別のボリューム）が #1886 の答えの 1 本のままであること。
//!   `issue3148_*` は、下の 1 の判定と待ち方を偽の鍵の並びで確かめる（claude を起こさない）。
//! - `issue2843_windows_claude_trusts_short_cwd`（`#[ignore]`・**本物の claude を起こす**）:
//!   `scripts/windows/test-claude-mod-1886.ps1` が砂場へ claude を入れ偽の Messages API を立ててから名指しで回す
//!   （`agent_install` の門の中。#1886 / #2842 と同じ導入）。短い形の cwd の ConPTY のペインから claude を
//!   直起動 / ペインの PowerShell 5.1 から打つ形（worker の起動と同じくシェルへ起動コマンドを打つ）の両方で起こして、
//!   次の 3 つを見る:
//!   1. 信頼の確認を通したときに claude が自分で書く鍵の形。claude は正規化せず自分のプロセスの作業 dir の形で書く
//!      （直起動は渡した短い形・PowerShell は位置を長い形にするので長い形）。何本書いてもよいが、製品の事前信頼が
//!      書く鍵の組と重なるものが 1 本以上あること（#3148）
//!   2. 製品の事前信頼（短い形の cwd を渡す）を書いた設定 dir では、どちらの起こし方でも確認が出ないこと
//!   3. 片方の鍵だけ（修正前 = 短い形だけ・長い形だけ）では、もう片方の起こし方で確認が出ること（2 の検出力）
//!
//! ## ドライブ文字が小文字の鍵（#3148）
//!
//! 2.1.346 / 2.1.353 / 2.1.355 の実走では、claude は 1 の鍵に加えて、同じ鍵のドライブ文字だけを小文字にした形
//! （`c:/Users/…`）でも信頼を書く。製品の事前信頼はこの形を**書かない**: 2 の段（製品の鍵 = 大文字のドライブの 2 本だけ）で、
//! この 3 つの版のどれも、どちらの起こし方でも確認を出さずに入力欄まで来た = claude は今までの形を読んでいる。
//! 逆に小文字の形だけを書いた設定 dir では、2.1.355 はどちらの起こし方でも確認を出した = 書くだけで読んでいない
//! （3 の記録だけの腕 `*_lower_drive_only_*`）。小文字の形だけを読む版が出たら 2 の段が確認の画面で落ちるので、
//! そのとき製品の鍵の組へ足す。
//!
//! 結果は `TAKO2843_*` の行で CI のログへ残す（パスは `<scratch>` / `<scratch~>` に置き換える）。

#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tako_control::claude_tui::{
    claude_project_key, claude_project_key_in, claude_project_keys, claude_project_keys_in,
    ensure_trusted_in,
};
use tako_core::terminal::{SessionNotice, SpawnCommand, SpawnOptions, TerminalSession};
use tako_core::test_residue::ScratchDir;

/// 砂場に入れた本物の claude.exe（スクリプトが渡す）
const CLAUDE_EXE_ENV: &str = "TAKO_2843_CLAUDE_EXE";
/// claude を入れた砂場の USERPROFILE（claude の書き込みをここへ閉じ込める）
const HOME_ENV: &str = "TAKO_2843_HOME";
/// 偽の Messages API の URL
const API_URL_ENV: &str = "TAKO_2843_API_URL";
/// 別のボリュームの置き場（任意。8.3 の名前が作られないボリュームなら戻さない枝を実機で見る）
const OTHER_VOLUME_ENV: &str = "TAKO_2843_OTHER_VOLUME_DIR";

/// 偽の API へ渡すダミーの鍵（本物の認証は使わない。末尾 20 文字を事前承認に書く）
const DUMMY_KEY: &str = "sk-ant-tako2843-dummy-key-0000000000";
/// 状態を待つ上限（混んだランナーで claude の起動が遅い回を許す。尽きたら画面を添えて落ちる）
const STATE_WAIT: Duration = Duration::from_secs(90);

// --- 短い形 -------------------------------------------------------------------

unsafe extern "system" {
    fn GetShortPathNameW(lpszLongPath: *const u16, lpszShortPath: *mut u16, cchBuffer: u32) -> u32;
}

/// 実機の 8.3 の短い形（取れなければ `None`）
fn short_of(path: &Path) -> Option<String> {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let len = unsafe { GetShortPathNameW(wide.as_ptr(), std::ptr::null_mut(), 0) };
    if len == 0 {
        return None;
    }
    let mut buf = vec![0u16; len as usize];
    let written = unsafe { GetShortPathNameW(wide.as_ptr(), buf.as_mut_ptr(), len) };
    if written == 0 || written >= len {
        return None;
    }
    buf.truncate(written as usize);
    std::ffi::OsString::from_wide(&buf).into_string().ok()
}

/// 長い形と短い形の作業 dir（空白と日本語を含む = 8.3 の名前が作られるボリュームなら短い名前を持つ）
struct Dirs {
    _scratch: ScratchDir,
    long_root: String,
    short_root: String,
    long_work: String,
    short_work: String,
}

impl Dirs {
    fn new() -> Self {
        let scratch = ScratchDir::new("issue2843");
        let long_root = tako_core::platform::path::canonicalize(scratch.path())
            .expect("砂場の長い形")
            .display()
            .to_string();
        let work = Path::new(&long_root)
            .join("tako 2843 データ")
            .join("work dir");
        std::fs::create_dir_all(&work).unwrap();
        let long_work = work.display().to_string();
        let short_root =
            short_of(Path::new(&long_root)).expect("砂場の短い形を問い合わせられること");
        let short_work = short_of(&work).expect("作業 dir の短い形を問い合わせられること");
        Self {
            _scratch: scratch,
            long_root,
            short_root,
            long_work,
            short_work,
        }
    }

    /// 短い形が作れたか（TEMP が短い形の利用者名を持つ・8.3 の名前が作られるボリューム）
    fn has_short(&self) -> bool {
        self.short_work != self.long_work
    }

    /// CI のログへ出す前に砂場の根を伏せる（`\` と `/` の両方の綴り）
    fn mask(&self, text: &str) -> String {
        let mut out = text.to_string();
        let mut pairs = Vec::new();
        for (root, name, lower_name) in [
            (&self.long_root, "<scratch>", "<scratch:lower-drive>"),
            (&self.short_root, "<scratch~>", "<scratch~:lower-drive>"),
        ] {
            for spelled in [root.clone(), root.replace('\\', "/")] {
                // ドライブ文字が小文字の綴り（#3148）も伏せる。違いが読めるよう名前を分ける
                pairs.push((lower_drive(&spelled), lower_name));
                pairs.push((spelled, name));
            }
        }
        // 長いほうから置き換える（短い形が長い形の頭と同じになることがある）
        pairs.sort_by_key(|(from, _)| std::cmp::Reverse(from.len()));
        for (from, to) in pairs {
            if !from.is_empty() {
                out = out.replace(&from, to);
            }
        }
        out
    }

    fn long_key(&self) -> String {
        claude_project_key_in(&self.long_work, true, false)
    }

    /// 修正前（#2843 より前）の答え = 短い形をそのまま `/` 区切りにした鍵
    fn short_key(&self) -> String {
        claude_project_key_in(&self.short_work, true, false)
    }

    fn form_of(&self, key: &str) -> &'static str {
        key_form(key, &self.long_key(), &self.short_key())
    }

    fn forms_of(&self, keys: &[String]) -> Vec<&'static str> {
        keys.iter().map(|k| self.form_of(k)).collect()
    }
}

// --- claude が書いた鍵の判定（純関数。#3148） -----------------------------------------

/// ドライブ文字だけを小文字にした形（`C:/…` → `c:/…`）。ドライブ文字で始まらなければそのまま
fn lower_drive(path: &str) -> String {
    match path.as_bytes() {
        [drive, b':', ..] if drive.is_ascii_alphabetic() => {
            format!("{}{}", drive.to_ascii_lowercase() as char, &path[1..])
        }
        _ => path.to_string(),
    }
}

/// CI のログへ出す鍵の形の名前（`long_key` / `short_key` は製品の事前信頼が書く 2 本）
fn key_form(key: &str, long_key: &str, short_key: &str) -> &'static str {
    if key == long_key {
        "long"
    } else if key == short_key {
        "short"
    } else if key == lower_drive(long_key) {
        "long-lower-drive"
    } else if key == lower_drive(short_key) {
        "short-lower-drive"
    } else {
        "other"
    }
}

/// claude が書いた鍵に、製品の事前信頼が書く鍵の組と重なるものがあるか
fn shares_product_key(written: &[String], product: &[String]) -> bool {
    written.iter().any(|k| product.contains(k))
}

/// claude が書いた鍵の判定。本数は問わず、製品の鍵の組と重なるものが 1 本も無ければ落とす
/// （重ならない鍵だけなら、何本書いていても製品の事前信頼が claude の形から外れている）
fn judge_own_keys(written: &[String], product: &[String]) -> Result<(), String> {
    if written.is_empty() {
        return Err("確認を通しても claude が信頼の鍵を書かない".into());
    }
    if !shares_product_key(written, product) {
        return Err(format!(
            "claude が書いた信頼の鍵 {} 本のどれも、製品の事前信頼が書く鍵の組に無い",
            written.len()
        ));
    }
    Ok(())
}

/// 鍵を読む輪を抜けてよいか。claude は鍵を 2 本書くので「1 本でもあれば抜ける」と、間に読んだ回だけ判定や記録が
/// 変わりうる。製品と重なる鍵が見え、確認を通した claude が入力欄まで来た（= 信頼の確認の処理を終えた）ところで抜ける
fn own_keys_settled(written: &[String], product: &[String], at_input: bool) -> bool {
    at_input && shares_product_key(written, product)
}

// --- 常設（claude を起こさない） -------------------------------------------------

#[test]
fn issue2843_短い形の作業dirの鍵は長い形の鍵と渡された形の鍵() {
    let dirs = Dirs::new();
    println!(
        "TAKO2843_PATHS short_differs={} short_root_differs={} long=[{}] short=[{}]",
        dirs.has_short(),
        dirs.short_root != dirs.long_root,
        dirs.mask(&dirs.long_work),
        dirs.mask(&dirs.short_work)
    );
    let long_key = dirs.long_key();
    // 長い形は #1886 の答えの 1 本のまま
    assert_eq!(claude_project_key(&dirs.long_work), long_key);
    assert_eq!(claude_project_keys(&dirs.long_work), vec![long_key.clone()]);
    if !dirs.has_short() {
        // 8.3 の名前が作られない環境では短い形の入力を作れない（戻す対象が無い = 何も変わらない）
        println!("TAKO2843_SKIP 短い形を作れない（このボリュームで 8.3 の名前が作られない）");
        return;
    }
    let want = vec![long_key.clone(), dirs.short_key()];
    let masked = |keys: &[String]| keys.iter().map(|k| dirs.mask(k)).collect::<Vec<_>>();
    // 短い形・`/` 区切りの短い形・verbatim の短い形のどれも「長い形の鍵・渡された形の鍵」
    for (label, cwd) in [
        ("short", dirs.short_work.clone()),
        ("short-slash", dirs.short_work.replace('\\', "/")),
        ("short-verbatim", format!(r"\\?\{}", dirs.short_work)),
    ] {
        let got = claude_project_keys(&cwd);
        // 欠けた鍵ごとに、どの起こし方で確認が出るかを名指す
        let mut why = Vec::new();
        if !got.contains(&want[0]) {
            why.push("長い形の鍵が無い = 短い形を長い形へ戻す段（境界 B34）が効いていない = シェル経由の起動で確認が出る");
        }
        if !got.contains(&want[1]) {
            why.push("渡された形の鍵が無い = 直起動・位置を正規化しないシェルで確認が出る");
        }
        assert_eq!(
            got,
            want,
            "[#2843 {label}] 短い形の作業 dir {} の鍵の組が {:?} でなく {:?}（{}）",
            dirs.mask(&cwd),
            masked(&want),
            masked(&got),
            why.join("・")
        );
        assert_eq!(claude_project_key(&cwd), long_key, "[#2843 {label}]");
    }
    // 製品の事前信頼（短い形の cwd を渡す）が両方の鍵を書く
    let cfg = Path::new(&dirs.long_root).join("cfg");
    std::fs::create_dir_all(&cfg).unwrap();
    ensure_trusted_in(Some(&cfg.display().to_string()), &dirs.short_work)
        .expect("事前信頼を書けること");
    let mut keys = trusted_keys(&cfg);
    keys.sort();
    let mut sorted_want = want.clone();
    sorted_want.sort();
    assert_eq!(
        keys,
        sorted_want,
        "[#2843 ensure_trusted_in] 短い形の cwd を渡した事前信頼の鍵が長い形と渡された形の 2 本でない: {:?}",
        masked(&keys)
    );
}

#[test]
fn issue2843_戻せないパスは従来の答えのまま() {
    let dirs = Dirs::new();
    // 存在しない（GetLongPathNameW が答えない）
    let missing = format!(r"{}\NOEXIS~1\work", dirs.long_root);
    assert_eq!(
        claude_project_keys(&missing),
        vec![claude_project_key_in(&missing, true, false)],
        "[#2843 missing] 存在しないパスは #1886 の答えの 1 本"
    );
    // `~` が長い名前の一部（8.3 の名前が無いボリュームと同じく OS が同じ形を返す）
    let literal = Path::new(&dirs.long_root).join("a~1 データ");
    std::fs::create_dir_all(&literal).unwrap();
    let literal = literal.display().to_string();
    assert_eq!(
        claude_project_keys(&literal),
        vec![claude_project_key_in(&literal, true, false)],
        "[#2843 literal] `~` が長い名前の一部なら #1886 の答えの 1 本"
    );
    // 空白と日本語を含む長い形
    assert_eq!(claude_project_keys(&dirs.long_work), vec![dirs.long_key()]);
    // 別のボリューム（スクリプトが渡したときだけ。8.3 の名前が作られないなら短い形 = 長い形）
    if let Some(other) = std::env::var_os(OTHER_VOLUME_ENV) {
        let other = PathBuf::from(other);
        let dir = other.join("tako 2843 データ").join("work dir");
        std::fs::create_dir_all(&dir).unwrap();
        let long = tako_core::platform::path::canonicalize(&dir)
            .unwrap()
            .display()
            .to_string();
        let short = short_of(Path::new(&long)).unwrap_or_else(|| long.clone());
        println!(
            "TAKO2843_OTHER_VOLUME drive={} short_differs={}",
            long.chars().take(2).collect::<String>(),
            short != long
        );
        let long_key = claude_project_key_in(&long, true, false);
        let mut want = vec![long_key.clone()];
        if short != long {
            want.push(claude_project_key_in(&short, true, false));
        }
        assert_eq!(claude_project_keys(&short), want);
        assert_eq!(claude_project_keys(&long), vec![long_key]);
    }
}

/// 偽の鍵の並び（長い形・短い形・製品の事前信頼が書く組）。製品の組は製品の純関数で作る
fn fake_keys() -> (String, String, Vec<String>) {
    let (long, short) = (r"C:\work\long folder\proj", r"C:\work\LONGFO~1\proj");
    (
        claude_project_key_in(long, true, false),
        claude_project_key_in(short, true, false),
        claude_project_keys_in(short, long, true),
    )
}

/// #3148 より前の判定（鍵がちょうど 1 本で、製品の組に入っていること）。対照
fn single_key_judgement(written: &[String], product: &[String]) -> bool {
    written.len() == 1 && product.contains(&written[0])
}

#[test]
fn issue3148_claudeが書いた鍵は製品の鍵の組との重なりで判定する() {
    let (long, short, product) = fake_keys();
    let (lower_long, lower_short) = (lower_drive(&long), lower_drive(&short));
    assert_eq!(lower_short, "c:/work/LONGFO~1/proj");
    // (場面, claude が書いた鍵, 今の判定, #3148 より前の判定)
    let cases = [
        ("直起動・1 本", vec![&short], true, true),
        ("シェル経由・1 本", vec![&long], true, true),
        ("直起動・2 本", vec![&short, &lower_short], true, false),
        ("シェル経由・2 本", vec![&long, &lower_long], true, false),
        ("並びが逆", vec![&lower_long, &long], true, false),
        // 製品と重ならない鍵だけなら、1 本でも 2 本でも落ちる
        ("小文字だけ 1 本", vec![&lower_short], false, false),
        (
            "小文字だけ 2 本",
            vec![&lower_short, &lower_long],
            false,
            false,
        ),
        ("1 本も無い", vec![], false, false),
    ];
    for (label, written, want, want_before) in cases {
        let written: Vec<String> = written.into_iter().cloned().collect();
        let got = judge_own_keys(&written, &product);
        assert_eq!(got.is_ok(), want, "[#3148 {label}] {written:?} → {got:?}");
        assert_eq!(
            single_key_judgement(&written, &product),
            want_before,
            "[#3148 {label}] 修正前の判定（対照）"
        );
    }
    // 製品の組から 1 本減らすと、減らした形で書いた claude の回が落ちる
    let written = vec![short.clone(), lower_short.clone()];
    assert!(judge_own_keys(&written, std::slice::from_ref(&short)).is_ok());
    assert!(judge_own_keys(&written, std::slice::from_ref(&long)).is_err());
    // `\` 区切り（#1886 より前の製品の鍵）も重なりとは読まない
    assert!(judge_own_keys(&written, &[short.replace('/', r"\")]).is_err());
    let forms: Vec<_> = [&long, &short, &lower_long, &lower_short]
        .into_iter()
        .map(|k| key_form(k, &long, &short))
        .collect();
    assert_eq!(
        forms,
        ["long", "short", "long-lower-drive", "short-lower-drive"]
    );
    assert_eq!(key_form("C:/work/else", &long, &short), "other");
}

#[test]
fn issue3148_鍵を読む輪は製品の鍵が見えて入力欄へ来るまで抜けない() {
    let (_, short, product) = fake_keys();
    let lower = lower_drive(&short);
    for (label, written, at_input, want) in [
        ("まだ書いていない", vec![], false, false),
        ("書かずに入力欄へ来た", vec![], true, false),
        // 小文字の鍵が先に見えた回。ここで抜けると、後から来る製品の形の鍵を見ずに落とす
        ("小文字が先", vec![&lower], false, false),
        ("小文字だけで入力欄", vec![&lower], true, false),
        // 製品の形の鍵が先に見えた回。ここで抜けると、後から来る小文字の鍵が記録に残らない
        ("製品の形が先", vec![&short], false, false),
        ("2 本とも・入力欄の前", vec![&short, &lower], false, false),
        ("2 本とも・入力欄", vec![&short, &lower], true, true),
        ("1 本だけの版・入力欄", vec![&short], true, true),
    ] {
        let written: Vec<String> = written.into_iter().cloned().collect();
        assert_eq!(
            own_keys_settled(&written, &product, at_input),
            want,
            "[#3148 {label}]"
        );
    }
}

#[test]
fn issue3148_小文字のドライブの鍵も砂場の根を伏せて形を名指す() {
    let dirs = Dirs::new();
    for (key, form) in [
        (dirs.long_key(), "long-lower-drive"),
        (dirs.short_key(), "short-lower-drive"),
    ] {
        let lower = lower_drive(&key);
        if lower == key {
            println!("TAKO2843_SKIP 砂場のドライブ文字が元から小文字");
            continue;
        }
        let masked = dirs.mask(&lower);
        // 根が丸ごと置き換わる（頭が伏せた名前になる）。落ちてもパスは出さない
        assert!(
            masked.starts_with("<scratch") && masked.contains(":lower-drive>/"),
            "[#3148] 小文字のドライブの鍵（{form}）の根を伏せていない"
        );
        if dirs.has_short() {
            assert_eq!(dirs.form_of(&lower), form);
        }
    }
}

/// `.claude.json` の `projects` のうち信頼済みの鍵
fn trusted_keys(cfg: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(cfg.join(".claude.json")).unwrap_or_default();
    let root: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    root["projects"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, v)| v["hasTrustDialogAccepted"] == json!(true))
        .map(|(k, _)| k.clone())
        .collect()
}

// --- 本物の claude ------------------------------------------------------------

fn required(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| {
        panic!(
            "{name} が無い。このテストは scripts/windows/test-claude-mod-1886.ps1 が砂場を用意してから --ignored で回す"
        )
    })
}

struct Given {
    claude: PathBuf,
    home: PathBuf,
    api_url: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Launch {
    /// ペインの command = claude.exe
    Direct,
    /// ペインの PowerShell 5.1 から打つ（worker の spawn と同じく、シェルへ起動のコマンドを送る形）
    ViaShell,
}

/// オンボーディング済み・ダミーの鍵を承認済みにした `.claude.json`（信頼は書かない）
fn onboarded_config() -> Value {
    let tail: String = DUMMY_KEY
        .chars()
        .rev()
        .take(20)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    json!({
        "hasCompletedOnboarding": true,
        "theme": "dark",
        "customApiKeyResponses": { "approved": [tail], "rejected": [] },
    })
}

fn fresh_config(dirs: &Dirs, name: &str) -> PathBuf {
    let cfg = Path::new(&dirs.long_root).join(format!("cfg {name}"));
    std::fs::create_dir_all(&cfg).unwrap();
    std::fs::write(
        cfg.join(".claude.json"),
        serde_json::to_string_pretty(&onboarded_config()).unwrap(),
    )
    .unwrap();
    cfg
}

fn windows_powershell_module_path() -> String {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    let program_files =
        std::env::var("ProgramFiles").unwrap_or_else(|_| "C:\\Program Files".into());
    format!(
        "{program_files}\\WindowsPowerShell\\Modules;{root}\\system32\\WindowsPowerShell\\v1.0\\Modules"
    )
}

/// claude を砂場へ閉じ込める env（書き込み先・偽の API）
fn sandbox_env(given: &Given, cfg: &Path, pwd_out: &Path) -> Vec<(String, String)> {
    let home = given.home.display().to_string();
    vec![
        ("CLAUDE_CONFIG_DIR".into(), cfg.display().to_string()),
        ("USERPROFILE".into(), home.clone()),
        ("HOME".into(), home),
        (
            "APPDATA".into(),
            given
                .home
                .join("AppData")
                .join("Roaming")
                .display()
                .to_string(),
        ),
        (
            "LOCALAPPDATA".into(),
            given
                .home
                .join("AppData")
                .join("Local")
                .display()
                .to_string(),
        ),
        ("ANTHROPIC_API_KEY".into(), DUMMY_KEY.into()),
        ("ANTHROPIC_BASE_URL".into(), given.api_url.clone()),
        ("DISABLE_AUTOUPDATER".into(), "1".into()),
        (
            "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC".into(),
            "1".into(),
        ),
        (
            "TAKO_2843_CLAUDE".into(),
            given.claude.display().to_string(),
        ),
        ("TAKO_2843_PWD_OUT".into(), pwd_out.display().to_string()),
        // テストは pwsh 7 から起きるので、ペインの PowerShell 5.1 の標準モジュールの置き場へ戻す（#1886 と同じ）
        ("PSModulePath".into(), windows_powershell_module_path()),
    ]
}

/// 対話のペイン（ConPTY）
struct Pane {
    session: TerminalSession,
    rx: futures::channel::mpsc::UnboundedReceiver<tako_core::terminal::SessionEvent>,
    exited: bool,
    screens: Vec<String>,
}

impl Pane {
    fn spawn(given: &Given, cwd: &str, launch: Launch, env: Vec<(String, String)>) -> Self {
        let command = match launch {
            Launch::Direct => SpawnCommand {
                program: given.claude.display().to_string(),
                args: vec!["--permission-mode".into(), "default".into()],
            },
            Launch::ViaShell => SpawnCommand {
                program: PathBuf::from(
                    std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into()),
                )
                .join("System32\\WindowsPowerShell\\v1.0\\powershell.exe")
                .display()
                .to_string(),
                args: vec!["-NoLogo".into(), "-NoProfile".into()],
            },
        };
        let (session, rx) = TerminalSession::spawn(
            120,
            40,
            SpawnOptions {
                command: Some(command),
                cwd: Some(PathBuf::from(cwd)),
                env,
                scrollback_lines: None,
            },
        )
        .expect("ConPTY のペインを起動できること");
        Self {
            session,
            rx,
            exited: false,
            screens: Vec::new(),
        }
    }

    fn pump(&mut self) -> String {
        while let Ok(ev) = self.rx.try_recv() {
            if let Some(SessionNotice::Exited) = self.session.process_event(ev) {
                self.exited = true;
            }
        }
        let screen = self.session.visible_lines().join("\n");
        if !screen.trim().is_empty() && self.screens.last() != Some(&screen) {
            self.screens.push(screen.clone());
            if self.screens.len() > 6 {
                self.screens.remove(0);
            }
        }
        screen
    }

    fn dump(&self, label: &str, dirs: &Dirs) {
        println!(
            "TAKO2843_PANE {label} exited={} screens={}",
            self.exited,
            self.screens.len()
        );
        for (i, screen) in self.screens.iter().enumerate() {
            let body: Vec<&str> = screen.lines().filter(|l| !l.trim().is_empty()).collect();
            println!(
                "TAKO2843_SCREEN {label} #{i}:\n{}",
                dirs.mask(&body.join("\n"))
            );
        }
    }

    fn wait(&mut self, span: Duration) {
        let until = Instant::now() + span;
        while Instant::now() < until {
            self.pump();
            std::thread::sleep(Duration::from_millis(30));
        }
    }

    /// 文字を打ってから Enter を分けて送る（claude_tui の作法）
    fn type_line(&mut self, text: &str) {
        self.session.write(text.as_bytes().to_vec());
        self.wait(Duration::from_millis(400));
        self.session.write(b"\r".to_vec());
    }
}

/// 起動の後に見えたもの
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Seen {
    /// 信頼の確認が出た
    TrustDialog,
    /// 確認なしで入力欄まで来た
    Input,
    /// どちらも見えないまま尽きた・終わった
    Nothing,
}

fn is_trust_dialog(screen: &str) -> bool {
    let lower = screen.to_lowercase();
    lower.contains("trust") && (lower.contains("folder") || lower.contains("files"))
}

fn is_input(screen: &str) -> bool {
    screen.contains('\u{276F}') && screen.to_lowercase().contains("claude code v")
}

/// 短い形の cwd のペインで claude を起こし、信頼の確認が出るか入力欄まで来るかを見る。
/// シェル経由の回はペインの PowerShell の位置（`$PWD` と プロセスの current directory）も控える
fn launch_and_observe(
    given: &Given,
    dirs: &Dirs,
    label: &str,
    cfg: &Path,
    launch: Launch,
) -> (Pane, Seen, Option<String>) {
    let pwd_out = Path::new(&dirs.long_root).join(format!("pwd {label}.txt"));
    let env = sandbox_env(given, cfg, &pwd_out);
    let mut pane = Pane::spawn(given, &dirs.short_work, launch, env);
    let mut pwd = None;
    if launch == Launch::ViaShell {
        let deadline = Instant::now() + STATE_WAIT;
        while !pane.pump().contains("PS ") {
            if Instant::now() >= deadline || pane.exited {
                pane.dump(label, dirs);
                panic!("[#2843 {label}] ペインの PowerShell のプロンプトが出ない");
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        // 打つのは ASCII だけ（値は env から読む）
        pane.type_line(
            "[IO.File]::WriteAllText($env:TAKO_2843_PWD_OUT, ($PWD.ProviderPath + [char]10 + [Environment]::CurrentDirectory), (New-Object Text.UTF8Encoding $false))",
        );
        let deadline = Instant::now() + Duration::from_secs(20);
        while !pwd_out.is_file() && Instant::now() < deadline {
            pane.wait(Duration::from_millis(100));
        }
        pwd = std::fs::read_to_string(&pwd_out).ok();
        pane.type_line("& $env:TAKO_2843_CLAUDE --permission-mode default");
    }
    let deadline = Instant::now() + STATE_WAIT;
    let seen = loop {
        let screen = pane.pump();
        if is_trust_dialog(&screen) {
            break Seen::TrustDialog;
        }
        if is_input(&screen) {
            break Seen::Input;
        }
        if Instant::now() >= deadline || pane.exited {
            pane.dump(label, dirs);
            break Seen::Nothing;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    (pane, seen, pwd)
}

/// 信頼の確認で「信頼する」を選んで確定する（選択の印 `❯` が Yes の行に来るまで ↓ を送る）
fn accept_trust(pane: &mut Pane, dirs: &Dirs, label: &str) -> bool {
    pane.wait(Duration::from_millis(500));
    for _ in 0..4 {
        let screen = pane.pump();
        let cursor = screen
            .lines()
            .find(|l| l.contains('\u{276F}'))
            .unwrap_or_default()
            .to_lowercase();
        if cursor.contains("yes") {
            pane.session.write(b"\r".to_vec());
            return true;
        }
        pane.session.write(b"\x1b[B".to_vec());
        pane.wait(Duration::from_millis(400));
    }
    pane.dump(&format!("{label} accept"), dirs);
    false
}

/// 1. claude が書く鍵の実測: 信頼を書いていない設定 dir で起こし、確認を通したときに claude が書く鍵の全部とシェルの位置
fn claude_own_keys(
    given: &Given,
    dirs: &Dirs,
    product: &[String],
    launch: Launch,
) -> Result<(Vec<String>, Option<String>), String> {
    let label = format!("own-{launch:?}").to_lowercase();
    let cfg = fresh_config(dirs, &label);
    let (mut pane, seen, pwd) = launch_and_observe(given, dirs, &label, &cfg, launch);
    if seen != Seen::TrustDialog {
        return Err(format!(
            "信頼を書いていない設定 dir で確認が出ない（seen={seen:?}）"
        ));
    }
    let shown: Vec<String> = pane
        .pump()
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| dirs.mask(l))
        .collect();
    println!("TAKO2843_DIALOG {label}:\n{}", shown.join("\n"));
    if !accept_trust(&mut pane, dirs, &label) {
        return Err("信頼の確認で Yes の行を選べない".into());
    }
    let accepted = Instant::now();
    let mut keys = Vec::new();
    let settled = loop {
        // 入力欄を見てから鍵を読む（逆だと、読んだ後に書かれた鍵を落としたまま抜けうる）
        let at_input = is_input(&pane.pump());
        let now = trusted_keys(&cfg);
        // 書いている途中のファイルは読めず空になるので、読めた並びだけを控える
        if !now.is_empty() && now != keys {
            println!(
                "TAKO2843_KEY_SEEN launch={launch:?} ms={} at_input={at_input} forms={:?}",
                accepted.elapsed().as_millis(),
                dirs.forms_of(&now)
            );
            keys = now;
        }
        if own_keys_settled(&keys, product, at_input) {
            break true;
        }
        if accepted.elapsed() >= STATE_WAIT || pane.exited {
            pane.dump(&label, dirs);
            break false;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    println!(
        "TAKO2843_KEY_DONE launch={launch:?} ms={} settled={settled} keys={}",
        accepted.elapsed().as_millis(),
        keys.len()
    );
    drop(pane);
    for k in &keys {
        println!(
            "TAKO2843_CLAUDE_KEY launch={launch:?} form={} key=[{}]",
            dirs.form_of(k),
            dirs.mask(k)
        );
    }
    Ok((keys, pwd))
}

/// 2 / 3. 事前信頼を書いた設定 dir で起こし、確認が出るかを見る
fn dialog_with(given: &Given, dirs: &Dirs, label: &str, cfg: &Path, launch: Launch) -> Seen {
    let (pane, seen, _) = launch_and_observe(given, dirs, label, cfg, launch);
    drop(pane);
    println!("TAKO2843_TRUST arm={label} launch={launch:?} seen={seen:?}");
    seen
}

#[test]
#[ignore = "本物の claude を起こす。scripts/windows/test-claude-mod-1886.ps1 が砂場を用意してから名指しで回す"]
fn issue2843_windows_claude_trusts_short_cwd() {
    let given = Given {
        claude: PathBuf::from(required(CLAUDE_EXE_ENV)),
        home: PathBuf::from(required(HOME_ENV)),
        api_url: required(API_URL_ENV),
    };
    assert!(given.claude.is_file(), "claude.exe が無い");
    let dirs = Dirs::new();
    println!(
        "TAKO2843_PATHS short_differs={} long=[{}] short=[{}] long_key=[{}] short_key=[{}]",
        dirs.has_short(),
        dirs.mask(&dirs.long_work),
        dirs.mask(&dirs.short_work),
        dirs.mask(&dirs.long_key()),
        dirs.mask(&dirs.short_key())
    );
    assert!(
        dirs.has_short(),
        "[#2843] 短い形の作業 dir を作れない（TEMP が短い形でなく、このボリュームで 8.3 の名前も作られない）= 測れない"
    );
    let mut failures = Vec::new();
    let mut verdict = Vec::new();
    let product_keys = claude_project_keys(&dirs.short_work);

    // 1. claude が書く鍵（直起動とシェル経由）。製品の事前信頼が書く鍵の組と重なるものが 1 本以上あること
    for launch in [Launch::Direct, Launch::ViaShell] {
        match claude_own_keys(&given, &dirs, &product_keys, launch) {
            Ok((keys, pwd)) => {
                if let Some(pwd) = pwd {
                    let mut lines = pwd.lines();
                    let ps = lines.next().unwrap_or_default();
                    let cd = lines.next().unwrap_or_default();
                    println!(
                        "TAKO2843_SHELL_PWD provider=[{}] provider_form={} current_directory=[{}] current_directory_form={}",
                        dirs.mask(ps),
                        dirs.form_of(&claude_project_key_in(ps, true, false)),
                        dirs.mask(cd),
                        dirs.form_of(&claude_project_key_in(cd, true, false))
                    );
                }
                let forms = dirs.forms_of(&keys);
                verdict.push(format!("claude_key_{launch:?}={}", forms.join("+")).to_lowercase());
                if let Err(why) = judge_own_keys(&keys, &product_keys) {
                    failures.push(format!(
                        "[#2843 own-{launch:?}] 短い形の cwd から起こした claude: {why}（書いた鍵の形 {forms:?}・製品の鍵の形 {:?}）",
                        dirs.forms_of(&product_keys)
                    ));
                }
            }
            Err(why) => failures.push(format!("[#2843 own-{launch:?}] {why}")),
        }
    }

    // 2. 製品の事前信頼（短い形の cwd を渡す = spawn の cwd が短い形のとき）。どちらの起こし方でも確認が出ない
    for launch in [Launch::Direct, Launch::ViaShell] {
        let label = format!("product-{launch:?}").to_lowercase();
        let cfg = fresh_config(&dirs, &label);
        ensure_trusted_in(Some(&cfg.display().to_string()), &dirs.short_work)
            .expect("製品の事前信頼を書けること");
        let written = trusted_keys(&cfg);
        println!(
            "TAKO2843_WRITTEN arm={label} keys={:?}",
            written.iter().map(|k| dirs.form_of(k)).collect::<Vec<_>>()
        );
        let seen = dialog_with(&given, &dirs, &label, &cfg, launch);
        verdict.push(
            format!("product_dialog_{launch:?}={}", seen == Seen::TrustDialog).to_lowercase(),
        );
        if seen != Seen::Input {
            failures.push(format!(
                "[#2843 {label}] 短い形の cwd を渡して事前信頼を書いたのに入力欄まで来ない（seen={seen:?}。TrustDialog なら書いた鍵 {:?} に claude の引く形が無い）",
                written.iter().map(|k| dirs.form_of(k)).collect::<Vec<_>>()
            ));
        }
    }

    // 3. 片方の鍵だけでは、もう片方の起こし方で確認が出る = 2 に検出力がある（両方の鍵が要る）。
    //    short-only = 修正前（#2843 より前）の答え、long-only = 長い形へ戻すだけで渡された形を書かない答え。
    //    残りの 2 つの組（short-only の直起動・long-only のシェル経由）は確認が出ない側として記録だけする。
    //    *-lower-drive-only は claude が自分で書く小文字のドライブの鍵だけにした回（#3148）で、claude がその形も
    //    読むかの記録（製品はこの形を書かないので、どちらの答えでも落とさない）
    let arms = [
        ("short-only", dirs.short_key(), Launch::ViaShell, true),
        ("long-only", dirs.long_key(), Launch::Direct, true),
        ("short-only", dirs.short_key(), Launch::Direct, false),
        ("long-only", dirs.long_key(), Launch::ViaShell, false),
        (
            "short-lower-drive-only",
            lower_drive(&dirs.short_key()),
            Launch::Direct,
            false,
        ),
        (
            "long-lower-drive-only",
            lower_drive(&dirs.long_key()),
            Launch::ViaShell,
            false,
        ),
    ];
    for (name, key, launch, must_show) in arms {
        let label = format!("{name}-{launch:?}").to_lowercase();
        let cfg = fresh_config(&dirs, &label);
        let mut config = onboarded_config();
        config["projects"] = json!({ key: { "hasTrustDialogAccepted": true } });
        std::fs::write(
            cfg.join(".claude.json"),
            serde_json::to_string_pretty(&config).unwrap(),
        )
        .unwrap();
        let seen = dialog_with(&given, &dirs, &label, &cfg, launch);
        verdict.push(
            format!("{name}_dialog_{launch:?}={}", seen == Seen::TrustDialog)
                .replace('-', "_")
                .to_lowercase(),
        );
        if must_show && seen != Seen::TrustDialog {
            failures.push(format!(
                "[#2843 {label}] {name} の鍵だけでも確認が出ない（seen={seen:?}）= 2 の検出力が無い"
            ));
        }
    }

    // 長い形の鍵は #1886 の答えの 1 本のまま
    if claude_project_keys(&dirs.long_work) != vec![dirs.long_key()] {
        failures.push("[#2843 long] 長い形の作業 dir の鍵が #1886 の答えの 1 本でない".into());
    }

    println!("TAKO2843_VERDICT {}", verdict.join(" "));
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
