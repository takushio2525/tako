//! tako のユーザーデータ配置先（シェル統合スクリプト・接続情報ファイル等）

use std::path::{Path, PathBuf};

/// ユーザーのホームディレクトリ。macOS / Linux は `$HOME`、Windows は `%USERPROFILE%`。
///
/// **ホーム解決はここが唯一の入口**（#870）。以前は `terminal.rs`（正しい形）と
/// `links.rs`（`HOME` 決め打ち）の 2 か所にあり、後者が Windows で必ず `None` になって
/// ターミナルリンクの `~/` が無反応だった。同じ意味論を 2 回書くと**片方だけ直る**ので、
/// 参照する側は必ずこれを通す（番犬テスト `ホーム解決の入口がpathsだけである` が固定）。
///
/// `cfg` を持たないのは、`HOME` → `USERPROFILE` の順で見れば**どちらの OS でも正しい**ため
/// （unix に `USERPROFILE` は無く、Windows に `HOME` は通常無い。Git Bash 等が `HOME` を
/// 立てている Windows では利用者の意図どおりそちらが優先される）。取得できなければ None
pub fn home_dir() -> Option<PathBuf> {
    home_from(std::env::var_os("HOME"), std::env::var_os("USERPROFILE"))
}

/// [`home_dir`] の純粋ロジック（テスト用に env 参照と分離）。
/// `$HOME` を優先し、無ければ `%USERPROFILE%`。どちらも空なら None
pub(crate) fn home_from(
    home: Option<std::ffi::OsString>,
    userprofile: Option<std::ffi::OsString>,
) -> Option<PathBuf> {
    home.filter(|dir| !dir.is_empty())
        .or(userprofile)
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
}

/// ホーム配下のパスを表示用に `~` 表記へ縮める。
///
/// **表示短縮の正本はここ 1 本**（#893）。以前は同じ規則が 10 か所
/// （`header_layout.rs` / `status_bar.rs` / `sidebar.rs` / `starter.rs`（2 箇所）/
/// `main.rs`（2 箇所）/ tako-cli の `setup.rs` / `context_budget.rs` /
/// `setup_bootstrap.rs`）に書かれていて、3 つの欠けを別々に持っていた:
///
/// 1. ホーム解決が `HOME` 決め打ちなので **Windows では 1 つも縮まらない**（#870 と同型）
/// 2. ホーム自身の扱いが揃っていない（`~` を出す実装と `~/` を出す実装が混在）
/// 3. 文字列の前方一致なので、ホームが `/Users/alice` のとき
///    `/Users/alice2/dev` が `~2/dev` へ化ける
pub fn shorten_home(path: &str) -> String {
    shorten_home_with(path, home_dir().as_deref())
}

/// [`shorten_home`] の純粋ロジック（env 参照と分離）。
///
/// ホームを引数で受けるので **macOS から Windows のパスを検査できる**
/// （#515 / #905 と同じ作法）。区切りは元の文字をそのまま残すので
/// `C:\Users\winuser\dev` は `~\dev` になる（表示用なので OS の見た目に合わせる）。
/// ホームが解決できない・空・ルート（`/`）のときは縮めない
pub fn shorten_home_with(path: &str, home: Option<&Path>) -> String {
    let Some(home) = home else {
        return path.to_string();
    };
    let home = home.to_string_lossy();
    // 末尾の区切りは無視（`C:\Users\winuser\` と `C:\Users\winuser` を同じに扱う）。
    // ルート（`/` だけ）は縮めても読みやすくならないので、trim の結果が空なら諦める
    let home = home.trim_end_matches(is_path_separator);
    if home.is_empty() {
        return path.to_string();
    }
    let Some(rest) = path.strip_prefix(home) else {
        return path.to_string();
    };
    match rest.chars().next() {
        // ホームそのもの
        None => "~".to_string(),
        // 区切りで続く = ホーム配下。区切りは元の文字を残す（`~/dev` / `~\dev`）
        Some(c) if is_path_separator(c) => format!("~{rest}"),
        // 途中一致（`/Users/alice2`）は別のディレクトリなので縮めない
        Some(_) => path.to_string(),
    }
}

/// パスの区切り。`std::path::is_separator` は cfg で変わり、macOS から
/// Windows のパスを検査できないので自前で持つ（`\` と `/` の両方を区切りとみなす）。
///
/// 同じ理由で成分を割る側（[`crate::platform::path::relative_under`]）も
/// これを使う（区切りの定義を 2 か所に持たない）
pub(crate) fn is_path_separator(c: char) -> bool {
    c == '/' || c == '\\'
}

/// 文に埋まったパスを、画面の通知に収まる長さへ縮める（#2760）。
///
/// ファイルツリーの断りの通知は dispatch のエラー文（CLI / MCP の応答と同じ文面 = 絶対パス入り）を
/// 包んで出すので、一時 dir のような長いパスが 1 つの通知に 3 回入り、幅 240px のサイドバーで
/// 約 10 行に折り返してツリーの行を窓の外へ押し出していた。**文面の正本（CLI / MCP の応答）は
/// 変えず**、画面へ出す直前にここを通す:
///
/// - ツリーのルートの配下 → ルートからの相対パス（`folder/inner`）。ルートが 2 つ以上なら頭に
///   ルートの名前（見出しの行と同じ名前）を付ける（`ws/folder/inner`）。ルートそのものは名前だけ
/// - ルートの外でホームの配下 → `~` 表記（[`shorten_home_with`] と同じ規則）
/// - どちらでもない → そのまま
/// - 縮めた後、括弧の中で同じものを矢印でつないだ `（A → A）` は `（A）` にまとめる
///   （自分自身へ移す断りは移す元と移動先が同じパス = 同じ字面が 2 回並ぶだけで、読む情報が増えない）
///
/// パスとみなすのは「ルート / ホームの文字列が、パスの始まりに置ける位置（文頭・括弧や空白の後）から
/// 現れ、その直後が区切りか文の区切り（閉じ括弧・読点・コロン・矢印の前の空白・文末）」のところだけ。
/// 途中一致（ルート `/a/b` に対する `/a/bc`）は別のパスなので縮めない。照合は字面どおり
/// （ツリーと dispatch は同じ綴りのパスを使う）。ルートは長い順に当てる（入れ子のルートは深い方）。
/// 名前の無いルート（`/` やドライブの根）と、同じ名前のルートが 2 つ以上あるときのそれらは名前で
/// 見分けられないので相対にせず、ホームの規則へ回す
pub fn shorten_paths_in_text(text: &str, roots: &[PathBuf], home: Option<&Path>) -> String {
    /// 縮める先の 1 つ。`label` が None ならホーム（`~`）
    struct Prefix {
        text: String,
        label: Option<String>,
    }
    /// 末尾の区切りを落としたパスの字面と、最後の成分（名前）
    fn split(path: &Path) -> Option<(String, Option<String>)> {
        let text = path.to_string_lossy();
        let text = text.trim_end_matches(is_path_separator);
        if text.is_empty() {
            return None;
        }
        let name = text
            .rsplit(is_path_separator)
            .next()
            .filter(|name| name.len() < text.len() && !name.is_empty() && !name.ends_with(':'))
            .map(str::to_string);
        Some((text.to_string(), name))
    }
    let multi = roots.len() > 1;
    let split_roots: Vec<(String, Option<String>)> =
        roots.iter().filter_map(|r| split(r)).collect();
    let mut prefixes: Vec<Prefix> = split_roots
        .iter()
        .filter_map(|(text, name)| {
            let name = name.as_ref()?;
            let same = split_roots
                .iter()
                .filter(|(_, other)| other.as_ref() == Some(name))
                .count();
            (same == 1).then(|| Prefix {
                text: text.clone(),
                label: Some(name.clone()),
            })
        })
        .collect();
    prefixes.sort_by_key(|p| std::cmp::Reverse(p.text.len()));
    if let Some((text, _)) = home.and_then(split) {
        prefixes.push(Prefix { text, label: None });
    }
    if prefixes.is_empty() {
        return collapse_same_arrow(text);
    }

    /// パスの始まりに置ける位置か（直前がパスの続きの字ではない）
    fn starts_path(prev: Option<char>) -> bool {
        match prev {
            None => true,
            Some(c) => {
                !(c.is_ascii_alphanumeric()
                    || is_path_separator(c)
                    || matches!(c, '.' | '_' | '-' | '~' | ':'))
            }
        }
    }
    /// パスがそこで終わるか（文末・閉じ括弧・読点・コロン・矢印の前の空白）
    fn ends_path(rest: &str) -> bool {
        // 空白の後は矢印（`→` / `->`）が続くときだけ = 名前の中の空白（`/a/b c`）と取り違えない
        if let Some(after) = rest.strip_prefix(' ') {
            return after.trim_start().starts_with(['→', '-']);
        }
        matches!(
            rest.chars().next(),
            None | Some(
                '）' | ')' | '」' | '』' | '、' | '，' | ',' | '：' | ':' | '\n' | '"' | '\''
            )
        )
    }

    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    'scan: while i < text.len() {
        if starts_path(text[..i].chars().next_back()) {
            for prefix in &prefixes {
                let Some(rest) = text[i..].strip_prefix(prefix.text.as_str()) else {
                    continue;
                };
                let mut chars = rest.chars();
                let sep = chars.next().filter(|c| is_path_separator(*c));
                let itself = match sep {
                    // 区切りの後がすぐ終わる（`/r/）`）のもルートそのもの
                    Some(sep) => ends_path(&rest[sep.len_utf8()..]),
                    None if ends_path(rest) => true,
                    // 途中一致（`/a/b` に対する `/a/bc`）は別のパス
                    None => continue,
                };
                match (&prefix.label, itself) {
                    (Some(name), true) => {
                        out.push_str(name);
                        i += prefix.text.len() + sep.map_or(0, char::len_utf8);
                    }
                    (None, true) => {
                        out.push('~');
                        i += prefix.text.len() + sep.map_or(0, char::len_utf8);
                    }
                    // ルートが 2 つ以上: 名前 + 元の区切り（区切りは次の周で写す）
                    (Some(name), false) if multi => {
                        out.push_str(name);
                        i += prefix.text.len();
                    }
                    // ルートが 1 つ: 区切りごと落とす = ルートからの相対
                    (Some(_), false) => {
                        i += prefix.text.len() + sep.map_or(0, char::len_utf8);
                    }
                    // ホーム配下: `~` + 元の区切り
                    (None, false) => {
                        out.push('~');
                        i += prefix.text.len();
                    }
                }
                continue 'scan;
            }
        }
        let c = text[i..].chars().next().unwrap_or_default();
        out.push(c);
        i += c.len_utf8().max(1);
    }
    collapse_same_arrow(&out)
}

/// 括弧（`（…）` / `(…)`）の中が `A → A`（矢印の両側が同じ字面）なら `A` にまとめる（#2760）。
/// 両側が違う・矢印が 2 つ以上・片側が空なら触らない
fn collapse_same_arrow(text: &str) -> String {
    const ARROW: &str = " → ";
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find(['（', '(']) {
        let open_ch = rest[open..].chars().next().unwrap_or('(');
        let close_ch = if open_ch == '（' { '）' } else { ')' };
        let inner_start = open + open_ch.len_utf8();
        let Some(len) = rest[inner_start..].find(close_ch) else {
            break;
        };
        let inner = &rest[inner_start..inner_start + len];
        out.push_str(&rest[..inner_start]);
        match inner.split_once(ARROW) {
            Some((a, b)) if a == b && !a.is_empty() => out.push_str(a),
            _ => out.push_str(inner),
        }
        out.push(close_ch);
        rest = &rest[inner_start + len + close_ch.len_utf8()..];
    }
    out.push_str(rest);
    out
}

/// tako のデータディレクトリ。
/// macOS: `~/Library/Application Support/tako`、その他 unix: `$XDG_DATA_HOME/tako`
/// （無ければ `~/.local/share/tako`）、Windows: `%APPDATA%\tako`
/// （無ければ `%USERPROFILE%\AppData\Roaming\tako`）。
/// `TAKO_DATA_DIR` で上書き可能（隔離検証用。#177 / #112: 本番の layout.json /
/// settings.json / token / persist.log に一切触れない起動を 1 変数で作れる）。
///
/// **テストプロセスでは常に隔離先へ倒す**（#944）。`TAKO_DATA_DIR` を渡し忘れた
/// `cargo test --workspace` が本番の `perf.log` / `persist.log` / `sessions.yaml` /
/// `shell-integration/` を書き換えていた（実測: 診断ログに偽の
/// 「メインスレッド専有」が 643 行）。判定は [`is_test_process`] を参照。
/// 明示の `TAKO_DATA_DIR` は**テストでも優先**する（隔離セルフテスト・
/// 既存テストの置き場指定を壊さないため）
///
/// **`TAKO_ISOLATED=1` で `TAKO_DATA_DIR` が無ければ既定（本番）の置き場を返さない**（#2694。
/// 判定は [`data_dir_refusal`] の 1 実装）。#2531 が断るのは GUI への接続（発見ファイルの読み）だけで、
/// CLI の中で完結する処理（`tako usage` ほか）は隔離の印のまま本番の data dir を読み書きしていた
pub fn data_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("TAKO_DATA_DIR") {
        if !dir.is_empty() {
            return Some(PathBuf::from(dir));
        }
    }
    if is_test_process() && !issue944_legacy() {
        return Some(test_data_dir());
    }
    if data_dir_refusal().is_some() {
        return None;
    }
    default_data_dir()
}

/// `TAKO_ISOLATED=1` なのに `TAKO_DATA_DIR` を指定していないので、既定（本番）の data dir を
/// 使わなかった（#2694）。
///
/// #2531 の `tako_control::discovery::IsolatedWithoutDir`（GUI への接続の断り）と対の、
/// 手元の処理の断り。文の形もそろえてある
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IsolatedWithoutDataDir;

impl IsolatedWithoutDataDir {
    /// 表示言語を明示しての文言
    pub fn text_in(self, lang: crate::i18n::Lang) -> &'static str {
        use crate::i18n::Lang::{En, Ja};
        match (self, lang) {
            (Self, Ja) => {
                "TAKO_ISOLATED=1 なので既定（本番）のデータディレクトリは使わない（本番の設定・記録を\
                 読み書きしない）。隔離したまま手元で処理するには TAKO_DATA_DIR を指定してください"
            }
            (Self, En) => {
                "TAKO_ISOLATED=1 is set, so the default (production) data directory is not used \
                 (production settings and records are never read or written). To run this locally \
                 while isolated, set TAKO_DATA_DIR"
            }
        }
    }
}

impl std::fmt::Display for IsolatedWithoutDataDir {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.text_in(crate::i18n::lang()))
    }
}

impl std::error::Error for IsolatedWithoutDataDir {}

/// 既定（本番）の data dir を使わない組み合わせか（#2694。純関数 = テストが env を書き換えない）。
/// 隔離の印の読み方は tako-app の一括隔離（#177）・#2531 と同じ `1` / `true` / `on`、
/// `TAKO_DATA_DIR` の空の値は未設定と同じ（[`data_dir`] と同じ読み方）。
/// `TAKO_DISCOVERY_DIR` は数えない（発見の置き場は data dir の在りかを言わない）
pub fn refuses_default_data_dir(
    isolated: Option<&str>,
    data_dir: Option<&std::ffi::OsStr>,
) -> bool {
    crate::tmux_cleanup::is_isolated_value(isolated)
        && data_dir.is_none_or(std::ffi::OsStr::is_empty)
}

/// このプロセスで既定（本番）の data dir を使わないなら、その理由（#2694）。
///
/// [`data_dir`] / [`local_data_dir`] が None を返す条件の正本。CLI の手元の処理の入口と
/// [`NoDataDir`] の文がこれを引く。テストプロセスは先に隔離先へ倒れる（#944）ので対象外。
/// 例外は順番待ちの CLI（[`allow_machine_wide_data_dir`]）。A/B は `TAKO_2694_LEGACY=1`
pub fn data_dir_refusal() -> Option<IsolatedWithoutDataDir> {
    if issue2694_legacy() || MACHINE_WIDE.load(std::sync::atomic::Ordering::Relaxed) {
        return None;
    }
    if is_test_process() && !issue944_legacy() {
        return None;
    }
    refuses_default_data_dir(
        std::env::var("TAKO_ISOLATED").ok().as_deref(),
        std::env::var_os("TAKO_DATA_DIR").as_deref(),
    )
    .then_some(IsolatedWithoutDataDir)
}

/// [`allow_machine_wide_data_dir`] が立てる印（プロセスに 1 つ）
static MACHINE_WIDE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// 順番待ち（#1994）の CLI だけが呼ぶ例外の口（#2694）: 隔離の印があっても既定の data dir を使う。
///
/// 調停役はマシン全体で 1 つ（本番の GUI の中）で、隔離した検証のビルドもそこへ並ぶのが仕様
/// （#2531 の `discovery::read_candidates_machine_wide` と同じ扱い）。GUI が居ないときの枠の上限の
/// 書き込み（`tako queue limits`）と表示言語は、その調停役と同じ本番の設定を見る。
/// 呼び手は CLI の順番待ちの入口だけ（番犬 `issue2694_isolated_data_dir_watchdog` が固定する）
pub fn allow_machine_wide_data_dir() {
    MACHINE_WIDE.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// A/B 用の逃げ道（`TAKO_2694_LEGACY=1`）。修正前 = 隔離の印でも既定（本番）の data dir を使う
pub fn issue2694_legacy() -> bool {
    std::env::var_os("TAKO_2694_LEGACY").is_some_and(|v| v == "1")
}

/// [`data_dir`] が決まらない（HOME が無い）ときの断り（#2365）。置き場を data dir の下に持つ
/// 機能（mod の展開・mod の UI 設定・usage）が同じ文を引く。日本語は #2365 より前の固定文とバイト一致
/// （`tests/issue1762_dispatch_error_lang.rs` が突き合わせる）。
///
/// **隔離の印で既定の置き場を使わなかったときは、その断り（[`IsolatedWithoutDataDir`]）の文になる**
/// （#2694）。理由は [`data_dir`] が None を返したのと同じ判定（[`data_dir_refusal`]）で読み直す
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoDataDir;

impl NoDataDir {
    /// 表示言語を明示しての文言（#2365）
    pub fn text_in(self, lang: crate::i18n::Lang) -> &'static str {
        use crate::i18n::Lang::{En, Ja};
        if let Some(refusal) = data_dir_refusal() {
            return refusal.text_in(lang);
        }
        match (self, lang) {
            (Self, Ja) => "データディレクトリが決まらない（HOME が無い）",
            (Self, En) => "cannot determine the data directory (HOME is not set)",
        }
    }
}

impl std::fmt::Display for NoDataDir {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.text_in(crate::i18n::lang()))
    }
}

/// A/B 用の逃げ道（`TAKO_944_LEGACY=1`）。#944 の隔離を切って**旧挙動を再現**する。
///
/// 番犬（`tako_control::test_write_isolation`）が「これを立てると本番相当の場所へ
/// 書いてしまう」ことを実測して、検査に検出力があること自体を固定する。
/// 製品の経路には効かない（隔離はテストプロセスでしか働かないため）
pub fn issue944_legacy() -> bool {
    static LEGACY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *LEGACY.get_or_init(|| {
        matches!(
            std::env::var("TAKO_944_LEGACY").ok().as_deref(),
            Some("1" | "true" | "on")
        )
    })
}

/// A/B 用の逃げ道（`TAKO_1253_LEGACY=1`）。#1253 の隔離を切って**旧挙動を再現**する。
///
/// 隔離セルフテスト（`TAKO_ISOLATED=1 TAKO_SELF_TEST=1`）の spawn が、ユーザーの
/// 生きた `~/.claude.json` へ事前信頼のエントリを書いていた（実測: 残骸 3,050 件の
/// うち約 70% がこの経路。うち `tako-selftest-822-<pid>` だけで 731 件）。
/// これを立てると同じ手順で本番へ書く = 検査に検出力があること自体を実測で固定できる
pub fn issue1253_legacy() -> bool {
    static LEGACY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *LEGACY.get_or_init(|| {
        matches!(
            std::env::var("TAKO_1253_LEGACY").ok().as_deref(),
            Some("1" | "true" | "on")
        )
    })
}

/// このプロセスが**使い捨ての検証**か（#944 / #1253）。
///
/// 真なら、ユーザーの**生きた個人ファイル**（外部エージェントの設定 `~/.claude.json` /
/// シェル履歴 `~/.zsh_history`）へ書いてはいけない。判定材料は 2 つ:
///
/// - テストバイナリか（[`is_test_process`]。#944 で塞いだぶん）
/// - **検証のための起動**か（`TAKO_ISOLATED` / `TAKO_SELF_TEST` / `TAKO_VISUAL_TEST`。#1253）
///
/// 後者を足すのが #1253 の要点。`cfg(test)` も [`is_test_process`] も
/// **製品バイナリで走る GUI セルフテスト**には効かない（`cargo test` ではなく
/// `tako-app` 自身が `TAKO_SELF_TEST=1` で立つ）ので、隔離したはずの検証が
/// ユーザーの `~/.claude.json` を書き換え続けていた。
///
/// 起動の判定規則は「窓をユーザーの画面に出すか」（#1141）と**同じ 1 実装**
/// （[`crate::platform::display::is_verification_gui`]）を引く。片方だけ広げると
/// 「窓は仮想ディスプレイへ・設定は本番へ」という半端な状態になる
pub fn is_verification_process() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| {
        if issue944_legacy() || issue1253_legacy() {
            return false;
        }
        is_test_process()
            || crate::platform::display::is_verification_gui(
                std::env::var("TAKO_ISOLATED").ok().as_deref(),
                std::env::var_os("TAKO_SELF_TEST").is_some(),
                std::env::var_os("TAKO_VISUAL_TEST").is_some(),
            )
    })
}

/// #3084 の A/B の env（`1` = 修正前の形 = CLI も MCP も素通ししていた欄の相対パスを解かない）
pub const ISSUE3084_LEGACY_ENV: &str = "TAKO_3084_LEGACY";

/// #3084 の A/B が立っているか（**門はここ 1 か所**。GUI の dispatch・CLI・共通の関数（設定共有・remote の
/// ショートカット）が同じ門を読む。検証プロセスの外では常に false = 本番では効かない）
pub fn issue3084_legacy() -> bool {
    is_verification_process()
        && matches!(
            std::env::var(ISSUE3084_LEGACY_ENV).ok().as_deref(),
            Some("1" | "true" | "on")
        )
}

/// 検証プロセスが外部エージェント（claude / codex / agy）の設定を書く「ホーム」。
/// プロセスごとに 1 つで、[`test_data_dir`] と作法を揃えてある。
///
/// **データディレクトリの下には置かない**: `TAKO_SELF_TEST=1` だけの起動
/// （AGENTS.md の実 claude e2e）は data dir が本番のままなので、そこへ置くと
/// 「本番の置き場へ書かない」という前提が崩れる
///
/// **読む口 = パスを決めるだけで作らない**（#2685）。読むだけの呼び手（`tako usage` の
/// 設定 dir の列挙・資格情報の参照など）が引くたびに作っていたので、CLI が 1 回動くごとに
/// その pid の空の dir が残った（CLI 自身しか使わない pid つきの置き場なので、GUI の側では
/// 片付けられない）。無ければ「まだ何も書いていない = 空」として扱えばよい。
/// 置き場を先に作っておく必要がある書き手は [`ensure_verification_agent_home`] を通す
/// （書く瞬間に親 dir を自分で作る書き手 = 事前信頼・mod の install は、どちらでもよい）
pub fn verification_agent_home() -> PathBuf {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("tako-agent-config-{}", std::process::id()));
        // **テストプロセスのときだけ**終了時に自分の dir を消す（#1312）。
        // #1296 がここを自動掃除の対象から外したのは、これを作るのが
        // テストバイナリだけでなく製品バイナリの検証起動（`TAKO_ISOLATED` /
        // `TAKO_SELF_TEST`）でもあるため。`is_test_process` で絞れば
        // 製品の挙動は 1 ビットも変わらず、`cargo test` の残骸だけが消える。
        // 作る前に武装しておく（#2685）: 書き手が親 dir ごと作る経路
        // （`create_dir_all(<ホーム>/.codex)` 等）でも後始末が付く。無い dir の削除は黙って済む
        if is_test_process() {
            crate::test_residue::arm_self_cleanup(&dir);
        }
        dir
    })
    .clone()
}

/// 作る口: [`verification_agent_home`] を**在る状態にして**返す（#2685）。
///
/// 置き場が先に在ることに頼る書き手だけが通す。いまはシェルの履歴の書き先
/// （[`verification_histfile_env`]）だけで、シェルは `HISTFILE` の親 dir を作らない。
/// 作るのは 1 プロセス 1 回（修正前の `OnceLock` と同じ）: 終了の後始末
/// （`tako-app` の `cleanup_process_scoped`）が消した後に作り直さない
pub fn ensure_verification_agent_home() -> PathBuf {
    static CREATED: std::sync::Once = std::sync::Once::new();
    let dir = verification_agent_home();
    CREATED.call_once(|| {
        let _ = std::fs::create_dir_all(&dir);
    });
    dir
}

/// 検証プロセスの `HISTFILE` を tako 側から指す環境変数（#1253）。
///
/// `HISTFILE` を直接渡すだけでは **macOS の zsh には効かない**: `/etc/zshrc` が
/// `HISTFILE=${ZDOTDIR:-$HOME}/.zsh_history` を**無条件で代入**するので、
/// 対話シェルでは rc の時点で本番へ戻される（実測で確認した）。そこで
/// 「tako が意図した書き先」をこの変数で別に運び、シェル統合（`zshenv.zsh`）が
/// **rc の後に走る precmd** で当て直す。値は [`verification_histfile_env`] が作る
pub const VERIFY_HISTFILE_ENV: &str = "TAKO_VERIFY_HISTFILE";

/// 検証プロセスがシェルへ注入する履歴の書き先（#1253）。通常起動では空。
///
/// tako が起こすペインのシェルは**対話ログインシェル**なので、テストや
/// セルフテストが打ち込んだコマンドがそのままユーザーの `~/.zsh_history` に積もる
/// （実測: `cargo test --workspace` 1 回で `dispatch` の #1200 のテストが
/// claude の上限ダイアログ fixture を 1 行残した）。
/// 履歴そのものを止めるのではなく**書き先を使い捨てへ向ける**のが要点で、
/// こうすると「履歴が要る前提のシェル挙動」は本番と同じまま残る。
///
/// 2 つ返すのは方言差のため。`HISTFILE` は bash と**非対話**の zsh に効き、
/// [`VERIFY_HISTFILE_ENV`] は `/etc/zshrc` に潰される**対話 zsh**を拾う
/// （fish は履歴の置き場が別系統なので対象外）
pub fn verification_histfile_env() -> Vec<(String, String)> {
    if !is_verification_process() {
        return Vec::new();
    }
    // シェルは履歴の親 dir を作らないので、ここは作る口（#2685）
    let path = ensure_verification_agent_home()
        .join("shell_history")
        .display()
        .to_string();
    vec![
        ("HISTFILE".to_string(), path.clone()),
        (VERIFY_HISTFILE_ENV.to_string(), path),
    ]
}

/// このプロセスが `cargo test` の起こしたテストバイナリか。
/// **判定から外れたときは真（= 安全側）へ倒す**（#1811）。
///
/// **`cfg!(test)` では足りない**（#944）: `cfg(test)` はそのクレートを
/// テストビルドしたときだけ真なので、`tako-control` のテストから呼ばれた
/// `tako-core` の関数（`shell_integration::install` 等）は素通りする。
/// 統合テスト（`crates/*/tests/*.rs`）から見た lib も同じく非テストビルドになる。
/// 書き先を 1 か所（[`data_dir`]）で塞ぐには**実行時に**判定するしかない。
///
/// 判定材料は 2 つで、**どちらかが立てば真**（規則は [`judge_test_process`] の 1 実装）:
///
/// 1. 実行ファイルの置き場（#944）: libtest のバイナリは必ず
///    `<target>/<profile>/deps/<名前>-<cargo のメタデータハッシュ>` に置かれる
/// 2. **製品の入口を通っていない**（#1811）: 製品のバイナリ（`tako-app` / `tako`）は
///    `main` の 1 文目で [`mark_product_process`] を呼ぶ。libtest のハーネスは製品の
///    `main` を通らないので、テストバイナリを `deps/` の外へコピー・改名して走らせても
///    真のまま残る
///
/// 1 だけだった頃は「置き場を変える」だけで偽になった。計測のために `/tmp` へコピーした
/// テストバイナリが、本番の `recent.json` を上書きし（復元元なし）・
/// `shell-integration/cli-dir` を空にし・実 agent CLI を実 HOME で起動した（#1811）。
/// 既定を「製品と名乗らない限りテスト」へ倒したので、置き場や名前をどう変えても
/// 本番の置き場へは届かない。
///
/// 製品側の条件は 1 と独立に効く（`deps/` の中で [`mark_product_process`] を呼んでも
/// テストのまま）。テストが製品の入口を呼んで「製品に化ける」経路を作らないため
pub fn is_test_process() -> bool {
    static IN_DEPS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let in_deps = *IN_DEPS.get_or_init(|| {
        std::env::current_exe()
            .ok()
            .is_some_and(|exe| is_test_exe_path(&exe))
    });
    let verdict = judge_test_process(
        in_deps,
        PRODUCT_ENTRY.load(std::sync::atomic::Ordering::Acquire),
        issue1811_legacy(),
    );
    if verdict == TestVerdict::NoProductEntry {
        warn_no_product_entry();
    }
    verdict != TestVerdict::NotTest
}

/// 製品の入口（`tako-app` / `tako` の `main`）を通ったか（#1811）
static PRODUCT_ENTRY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// [`warn_no_product_entry`] を 1 プロセス 1 回に絞る
static NO_PRODUCT_ENTRY_WARNED: std::sync::Once = std::sync::Once::new();

/// 製品の入口を通ったと宣言する（#1811）。**`tako-app` / `tako` の `main` の 1 文目でだけ呼ぶ**。
///
/// これを呼ばないプロセスは、`deps/` の外で走っていても [`is_test_process`] が真になり、
/// 本番の data dir・ホーム配下の外部エージェント設定・実 agent CLI の問い合わせに届かない。
/// 呼び場所は番犬 `crates/tako-control/tests/issue1811_product_entry_watchdog.rs` が固定する
/// （製品の `main` の 1 文目にあること・それ以外から呼ばれていないこと）。
///
/// 1 文目でなければならないのは、[`is_verification_process`] が判定を `OnceLock` に
/// 覚えるため。宣言の前に判定を配っていたら debug ビルドではここで落とす
pub fn mark_product_process() {
    debug_assert!(
        !NO_PRODUCT_ENTRY_WARNED.is_completed(),
        "mark_product_process は main の 1 文目で呼ぶ（宣言の前にテスト判定を配った。#1811）"
    );
    PRODUCT_ENTRY.store(true, std::sync::atomic::Ordering::Release);
}

/// A/B 用の逃げ道（`TAKO_1811_LEGACY=1`）。#1811 の判定（製品の入口を通っていなければ
/// テスト）を切り、置き場だけで決める**修正前の判定を再現**する。
///
/// 番犬（`tako_control::test_write_isolation`）が「これを立てて `deps/` の外で走らせると
/// 本番相当の場所へ書いてしまう」ことを実測して、検査に検出力があること自体を固定する
pub fn issue1811_legacy() -> bool {
    static LEGACY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *LEGACY.get_or_init(|| {
        matches!(
            std::env::var("TAKO_1811_LEGACY").ok().as_deref(),
            Some("1" | "true" | "on")
        )
    })
}

/// [`is_test_process`] の判定結果。真になった理由を区別して持つ
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TestVerdict {
    /// `deps/` 配下のテストバイナリ（#944）
    DepsBinary,
    /// `deps/` の外だが、製品の入口を通っていない（#1811。安全側へ倒した）
    NoProductEntry,
    /// テストではない（製品の入口を通った / A/B で修正前の判定へ戻した）
    NotTest,
}

/// [`is_test_process`] の規則そのもの（env・`current_exe`・静的状態に触らない純関数）
fn judge_test_process(in_deps: bool, product_entry: bool, legacy_1811: bool) -> TestVerdict {
    if in_deps {
        TestVerdict::DepsBinary
    } else if product_entry || legacy_1811 {
        TestVerdict::NotTest
    } else {
        TestVerdict::NoProductEntry
    }
}

/// 安全側へ倒したことを stderr へ 1 回だけ知らせる（#1811）。
///
/// 黙って倒すと「書いたはずのファイルが無い」ときに理由を辿れない。
/// 書き先は stderr だけにする（persist.log は倒した先の data dir にあり、本番ではない）。
/// 実行ファイルは**名前だけ**出す（パスにはホームのユーザー名が入る）
fn warn_no_product_entry() {
    NO_PRODUCT_ENTRY_WARNED.call_once(|| {
        let exe = std::env::current_exe()
            .ok()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or_default();
        eprintln!(
            "tako: {exe} は製品の入口（tako-app / tako の main）を通っていないので、\
             テストとして扱い、本番の data dir とホーム配下の設定へは書きません（Issue #1811）"
        );
    });
}

/// [`is_test_process`] の純粋ロジック（`current_exe` と分離してテストする）。
/// 親ディレクトリが `deps` かつファイル名の末尾が `-<小文字 hex>` であること。
///
/// 区切りは `/` と `\` の両方を見る（[`shorten_home_with`] と同じ作法）。
/// `std::path` の区切りは cfg で変わるので、そのままだと
/// **macOS から Windows のパスを検査できない** = 判定をテストで固定できない
fn is_test_exe_path(exe: &Path) -> bool {
    let text = exe.to_string_lossy();
    let mut parts = text.rsplit(is_path_separator);
    let Some(name) = parts.next() else {
        return false;
    };
    if parts.next() != Some("deps") {
        return false;
    }
    // Windows の `.exe` だけ落とす（クレート名にドットは入らない）
    let stem = match name.rsplit_once('.') {
        Some((head, ext)) if ext.eq_ignore_ascii_case("exe") => head,
        _ => name,
    };
    // cargo の `-C extra-filename=-<hash>`。桁数は将来変わりうるので下限だけ見る
    let Some((head, hash)) = stem.rsplit_once('-') else {
        return false;
    };
    !head.is_empty()
        && hash.len() >= 8
        && hash
            .chars()
            .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
}

/// テストプロセス専用のデータ置き場（プロセスごとに 1 つ）。
/// 作法は `tako_control::orchestrator::config_dir` の隔離先と揃えてある。
///
/// **作る経路がそのまま消す経路を持つ**（#1296）。#944 ではここが「作るだけ」で、
/// macOS の `TMPDIR`（`/var/folders/…/T/`）は再起動でも消えないため
/// `cargo test` 1 回につき 1 dir が積もっていた（実測 2026-09-11: 2,188 件・`du` で 115 MB）。
/// 後始末は 2 段構えで、どちらも [`crate::test_residue`] の 1 実装:
///
/// - [`crate::test_residue::arm_self_cleanup`] = 自分の dir を終了時に消す
/// - [`crate::test_residue::sweep_stale_on_start`] = 前回までの残骸のうち
///   **所有 pid が生きていないもの**を掃く（生きている別 worker の
///   `cargo test` の置き場は消さない）
fn test_data_dir() -> PathBuf {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("tako-test-data-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        crate::test_residue::arm_self_cleanup(&dir);
        crate::test_residue::sweep_stale_on_start();
        dir
    })
    .clone()
}

/// 製品（非テスト）での既定のデータディレクトリ。[`data_dir`] の本体。
///
/// テストプロセスでは [`data_dir`] が隔離先を返す（#944）ので、
/// 「既定の置き場が変わっていないこと」を検査するテストはこちらを見る
pub fn default_data_dir() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME")
            .filter(|h| !h.is_empty())
            .map(|h| default_data_dir_under_home(Path::new(&h)))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::env::var_os("XDG_DATA_HOME")
            .filter(|d| !d.is_empty())
            .map(|d| PathBuf::from(d).join("tako"))
            .or_else(|| {
                std::env::var_os("HOME")
                    .filter(|h| !h.is_empty())
                    .map(|h| default_data_dir_under_home(Path::new(&h)))
            })
    }
    // Windows のローミングプロファイル。%APPDATA% は通常セットされているが、
    // サービス起動など環境が痩せている場合に備えて %USERPROFILE% から組み立てる経路も持つ
    #[cfg(windows)]
    {
        std::env::var_os("APPDATA")
            .filter(|d| !d.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("USERPROFILE")
                    .filter(|h| !h.is_empty())
                    .map(|h| PathBuf::from(h).join("AppData").join("Roaming"))
            })
            .map(|d| d.join("tako"))
    }
}

/// macOS の既定の data dir（`$HOME` 相対）。Homebrew の cask の `zap` が消す置き場もこれと同じ
/// （番犬 `issue2788_uninstall_cleanup_watchdog` が `distribution/homebrew-cask-draft.rb` と突き合わせる。
/// cask は macOS 専用なので、どの OS の CI からも読めるよう定数で持つ）
pub const MACOS_DATA_DIR_REL: &str = "Library/Application Support/tako";

/// unix の [`default_data_dir`] のうち HOME から組み立てる規則（`XDG_DATA_HOME` は見ない）。
/// 子プロセスへ一時の HOME を渡すテストが、その子の既定の置き場を同じ 1 実装で求める口（#2531）
#[cfg(unix)]
pub fn default_data_dir_under_home(home: &Path) -> PathBuf {
    if cfg!(target_os = "macos") {
        home.join(MACOS_DATA_DIR_REL)
    } else {
        home.join(".local/share/tako")
    }
}

/// マシンに閉じたデータ（ローミングさせない大きなキャッシュ）の置き場（#2431）。
///
/// Windows の [`data_dir`] は `%APPDATA%`（Roaming）で、ローミングプロファイルではログオン・
/// ログオフのたびに同期される。Web ビューの WebView2 のユーザーデータ（キャッシュ・Cookie・
/// 数十〜数百 MB）はそこへ置かず `%LOCALAPPDATA%\tako`（無ければ
/// `%USERPROFILE%\AppData\Local\tako`）へ置く（Microsoft の WebView2 の文書の例も
/// LocalApplicationData の下）。
///
/// `TAKO_DATA_DIR`（隔離）とテストプロセス（#944）は [`data_dir`] と同じ置き場へ倒す
/// = 隔離した検証が本番の `%LOCALAPPDATA%` に書かない。Windows 以外も [`data_dir`] と同じ。
/// `TAKO_ISOLATED=1` で `TAKO_DATA_DIR` が無ければ [`data_dir`] と同じく既定の置き場を返さない（#2694）
pub fn local_data_dir() -> Option<PathBuf> {
    if std::env::var_os("TAKO_DATA_DIR").is_some_and(|d| !d.is_empty())
        || (is_test_process() && !issue944_legacy())
    {
        return data_dir();
    }
    if data_dir_refusal().is_some() {
        return None;
    }
    default_local_data_dir()
}

/// 製品（非テスト）での [`local_data_dir`] の本体
pub fn default_local_data_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        local_data_dir_from(
            std::env::var_os("LOCALAPPDATA"),
            std::env::var_os("USERPROFILE"),
        )
    }
    #[cfg(not(windows))]
    {
        default_data_dir()
    }
}

/// Windows の [`default_local_data_dir`] の規則（env に触らない純関数。macOS でも検査できる）
pub fn local_data_dir_from(
    local_app_data: Option<std::ffi::OsString>,
    user_profile: Option<std::ffi::OsString>,
) -> Option<PathBuf> {
    local_app_data
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            user_profile
                .filter(|h| !h.is_empty())
                .map(|h| PathBuf::from(h).join("AppData").join("Local"))
        })
        .map(|d| d.join("tako"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    #[test]
    #[allow(non_snake_case)]
    fn ホームは_HOME_を優先し空は無視する() {
        // HOME があればそれを使う
        assert_eq!(
            home_from(
                Some(OsString::from("/Users/foo")),
                Some(OsString::from("C:\\u"))
            ),
            Some(PathBuf::from("/Users/foo"))
        );
        // HOME 無し → USERPROFILE（Windows）
        assert_eq!(
            home_from(None, Some(OsString::from("C:\\Users\\foo"))),
            Some(PathBuf::from("C:\\Users\\foo"))
        );
        // 空文字は無視（親 cwd 継承へフォールバック）
        assert_eq!(home_from(Some(OsString::new()), None), None);
        assert_eq!(home_from(None, None), None);
        assert_eq!(home_from(None, Some(OsString::new())), None);
    }

    /// **空の `HOME` が `USERPROFILE` を隠さない**こと（#870）。
    ///
    /// 統合前の `terminal.rs` 版は `home.or(userprofile).filter(空でない)` の順だったので、
    /// `HOME=`（空）が立っている Windows では USERPROFILE を見ずに None へ落ちていた。
    /// 「ホームが取れない」は `~/` のリンクが無反応になる #870 と同じ症状なので、
    /// 空は**次の候補へ進む**形に揃えてある
    #[test]
    #[allow(non_snake_case)]
    fn 空の_HOME_は_USERPROFILE_を隠さない() {
        assert_eq!(
            home_from(
                Some(OsString::new()),
                Some(OsString::from("C:\\Users\\foo"))
            ),
            Some(PathBuf::from("C:\\Users\\foo"))
        );
    }

    /// `~` 短縮の正本（#893）。
    ///
    /// ホームを引数で受ける形にしてあるので、**macOS 上から Windows のパスも検査できる**。
    /// 移送前は 10 か所に散っていて、ホーム自身の扱い（`~` と `~/`）と
    /// 前方一致の食い込み（`/Users/alice2` → `~2`）が実装ごとに違っていた
    #[test]
    fn ホーム短縮は両osの区切りを扱う() {
        let mac = PathBuf::from("/Users/testuser");
        let win = PathBuf::from("C:\\Users\\winuser");

        // 配下は `~` + 残り（区切りは元の文字をそのまま残す）
        assert_eq!(
            shorten_home_with("/Users/testuser/dev/tako", Some(&mac)),
            "~/dev/tako"
        );
        assert_eq!(
            shorten_home_with("C:\\Users\\winuser\\dev\\tako", Some(&win)),
            "~\\dev\\tako"
        );
        // Windows は `/` 区切りも通る
        assert_eq!(
            shorten_home_with(
                "C:/Users/winuser/dev",
                Some(&PathBuf::from("C:/Users/winuser"))
            ),
            "~/dev"
        );

        // ホームそのものは `~`（旧 status_bar / sidebar は `~/` を出していた）
        assert_eq!(shorten_home_with("/Users/testuser", Some(&mac)), "~");
        assert_eq!(shorten_home_with("C:\\Users\\winuser", Some(&win)), "~");
        // 末尾に区切りが付いたホームでも同じ
        assert_eq!(
            shorten_home_with(
                "/Users/testuser/dev",
                Some(&PathBuf::from("/Users/testuser/"))
            ),
            "~/dev"
        );

        // 途中一致は別のディレクトリなので縮めない（旧実装は `~2/dev` に化けていた）
        assert_eq!(
            shorten_home_with("/Users/alice2/dev", Some(&PathBuf::from("/Users/alice"))),
            "/Users/alice2/dev"
        );
        // ホーム外・ホーム未解決・ホームがルートのときは素のまま
        assert_eq!(shorten_home_with("/opt/tako", Some(&mac)), "/opt/tako");
        assert_eq!(
            shorten_home_with("/Users/testuser/dev", None),
            "/Users/testuser/dev"
        );
        assert_eq!(shorten_home_with("/dev", Some(&PathBuf::from("/"))), "/dev");
        // ホームがルート直下（1 階層）でも同じ規則
        assert_eq!(
            shorten_home_with("/root/dev", Some(&PathBuf::from("/root"))),
            "~/dev"
        );
        assert_eq!(
            shorten_home_with("/root", Some(&PathBuf::from("/root"))),
            "~"
        );
        // 空パス・ホームだけが空
        assert_eq!(shorten_home_with("", Some(&mac)), "");
        assert_eq!(shorten_home_with("/opt", Some(&PathBuf::from(""))), "/opt");
    }

    /// #2760: ツリーの断りの通知の文（dispatch の文面 = 絶対パス 3 つ）を、ルートが 1 つなら
    /// ルートからの相対へ縮める。日英どちらの包みでもパスの境目を取り違えない
    #[test]
    fn 通知の文のパスはルートが1つなら相対へ縮める() {
        let root = PathBuf::from("/var/folders/xy/T/tako-vt2760-123/long-segment-aaaa/ws");
        let home = PathBuf::from("/Users/testuser");
        let ja = "項目をここに移動 に失敗しました（/var/folders/xy/T/tako-vt2760-123/long-segment-aaaa/ws/folder/inner/x.txt）: \
                  移動できない: フォルダを自分自身へは移せない（/var/folders/xy/T/tako-vt2760-123/long-segment-aaaa/ws/folder/inner → \
                  /var/folders/xy/T/tako-vt2760-123/long-segment-aaaa/ws/folder/inner）";
        assert_eq!(
            shorten_paths_in_text(ja, std::slice::from_ref(&root), Some(&home)),
            "項目をここに移動 に失敗しました（folder/inner/x.txt）: \
             移動できない: フォルダを自分自身へは移せない（folder/inner）"
        );
        let en = "Move Items Here failed (/var/folders/xy/T/tako-vt2760-123/long-segment-aaaa/ws/folder/inner/x.txt): \
                  cannot move: cannot move a folder into itself (/var/folders/xy/T/tako-vt2760-123/long-segment-aaaa/ws/folder/inner → \
                  /var/folders/xy/T/tako-vt2760-123/long-segment-aaaa/ws/folder/inner)";
        assert_eq!(
            shorten_paths_in_text(en, std::slice::from_ref(&root), Some(&home)),
            "Move Items Here failed (folder/inner/x.txt): \
             cannot move: cannot move a folder into itself (folder/inner)"
        );
        // ルートそのものは名前（見出しの行と同じ）
        assert_eq!(
            shorten_paths_in_text(
                "貼り付け に失敗しました（/var/folders/xy/T/tako-vt2760-123/long-segment-aaaa/ws）: 理由",
                std::slice::from_ref(&root),
                Some(&home)
            ),
            "貼り付け に失敗しました（ws）: 理由"
        );
        // 末尾に区切りが付いたルートの指定・文末のパスも同じ
        assert_eq!(
            shorten_paths_in_text("x /r/ws/a.txt", &[PathBuf::from("/r/ws/")], None),
            "x a.txt"
        );
    }

    /// #2760: ルートが 2 つ以上なら頭にルートの名前を付ける（入れ子のルートは深い方）。
    /// ルートの外はホームを `~` に畳み、ホームの外はそのまま
    #[test]
    fn 通知の文のパスは複数ルートなら名前を付けルートの外はホームを畳む() {
        let home = PathBuf::from("/Users/testuser");
        let roots = [
            PathBuf::from("/Users/testuser/dev/tako"),
            PathBuf::from("/Users/testuser/dev/tako/crates/tako-core"),
            PathBuf::from("/tmp/ws"),
        ];
        assert_eq!(
            shorten_paths_in_text(
                "（/Users/testuser/dev/tako/src/a.rs → /Users/testuser/dev/tako/crates/tako-core/src/b.rs）",
                &roots,
                Some(&home)
            ),
            "（tako/src/a.rs → tako-core/src/b.rs）"
        );
        // ルートの外でホームの配下 / ホームそのもの / ホームの外
        assert_eq!(
            shorten_paths_in_text(
                "（/Users/testuser/Downloads/日本語の名前.txt）: （/Users/testuser）: （/opt/x/y.txt）",
                &roots,
                Some(&home)
            ),
            "（~/Downloads/日本語の名前.txt）: （~）: （/opt/x/y.txt）"
        );
        // ホームが解決できなければルートの外は素のまま
        assert_eq!(
            shorten_paths_in_text("（/Users/testuser/Downloads/a）", &roots, None),
            "（/Users/testuser/Downloads/a）"
        );
    }

    /// #2760: 途中一致・パスの途中・名前で見分けられないルートは縮めない
    #[test]
    fn 通知の文のパスは途中一致と見分けられないルートを縮めない() {
        let home = PathBuf::from("/Users/testuser");
        let root = [PathBuf::from("/tmp/ws")];
        // `/tmp/ws` に対する `/tmp/ws2` は別のパス。名前に空白があっても境目を取り違えない
        assert_eq!(
            shorten_paths_in_text(
                "（/tmp/ws2/a）（/tmp/ws b/c）（/tmp/ws/b c/d）",
                &root,
                Some(&home)
            ),
            "（/tmp/ws2/a）（/tmp/ws b/c）（b c/d）"
        );
        // パスの途中（`/x/tmp/ws/a` の `/tmp/ws`）は始まりではない
        assert_eq!(
            shorten_paths_in_text("（/x/tmp/ws/a）", &root, Some(&home)),
            "（/x/tmp/ws/a）"
        );
        // ホームの途中一致（ホーム `/Users/alice` に対する `/Users/alice2`）も縮めない
        assert_eq!(
            shorten_paths_in_text(
                "（/Users/alice2/a）",
                &root,
                Some(&PathBuf::from("/Users/alice"))
            ),
            "（/Users/alice2/a）"
        );
        // 同じ名前のルートが 2 つ = 名前で見分けられないので、その 2 つはホームの規則へ
        let same = [
            PathBuf::from("/Users/testuser/a/src"),
            PathBuf::from("/Users/testuser/b/src"),
        ];
        assert_eq!(
            shorten_paths_in_text("（/Users/testuser/a/src/x.rs）", &same, Some(&home)),
            "（~/a/src/x.rs）"
        );
        // 名前の無いルート（`/`）は相対にしない
        assert_eq!(
            shorten_paths_in_text("（/opt/x）", &[PathBuf::from("/")], Some(&home)),
            "（/opt/x）"
        );
        // ルートもホームも無ければそのまま・空の文も壊れない
        assert_eq!(shorten_paths_in_text("（/opt/x）", &[], None), "（/opt/x）");
        assert_eq!(shorten_paths_in_text("", &root, Some(&home)), "");
    }

    /// #2760: Windows の区切り（`\`）とドライブの根も同じ規則（macOS から検査する）
    #[test]
    fn 通知の文のパスはwindowsの区切りも扱う() {
        let home = PathBuf::from("C:\\Users\\winuser");
        let root = [PathBuf::from("C:\\Users\\winuser\\dev\\ws")];
        assert_eq!(
            shorten_paths_in_text(
                "（C:\\Users\\winuser\\dev\\ws\\folder\\x.txt → C:\\Users\\winuser\\Desktop\\y）",
                &root,
                Some(&home)
            ),
            "（folder\\x.txt → ~\\Desktop\\y）"
        );
        // ドライブの根は名前が無いので相対にしない
        assert_eq!(
            shorten_paths_in_text("（D:\\data\\x）", &[PathBuf::from("D:\\")], Some(&home)),
            "（D:\\data\\x）"
        );
    }

    /// #2760: 縮めた後の `（A → A）` だけをまとめ、両側が違う・矢印が 2 つ・片側が空・
    /// 括弧の外の矢印は触らない（ルートもホームも無いときも同じ）
    #[test]
    fn 通知の文の同じパスの矢印はまとめる() {
        let root = [PathBuf::from("/tmp/ws")];
        assert_eq!(
            shorten_paths_in_text(
                "（/tmp/ws/a → /tmp/ws/b）（/tmp/ws/a → /tmp/ws/a）",
                &root,
                None
            ),
            "（a → b）（a）"
        );
        assert_eq!(
            shorten_paths_in_text("(x → x → x) ( → ) x → x (y → y", &[], None),
            "(x → x → x) ( → ) x → x (y → y"
        );
        assert_eq!(
            shorten_paths_in_text("（日本 語 → 日本 語）", &[], None),
            "（日本 語）"
        );
    }

    /// `HOME` と `USERPROFILE` の**両方が無い**環境ではホームを名乗らない。
    /// ここで空文字や `/` を返すと、その先で `~` 相対のパスを組み立ててしまう
    #[test]
    #[allow(non_snake_case)]
    fn HOMEもUSERPROFILEも無ければホームは無い() {
        assert_eq!(home_from(None, None), None);
        assert_eq!(
            shorten_home_with("/Users/testuser/dev", home_from(None, None).as_deref()),
            "/Users/testuser/dev"
        );
    }
    // --- #944: テストプロセスの判定と data_dir の隔離 ---

    #[test]
    fn テストバイナリの置き場だけをテストプロセスとみなす() {
        // libtest のバイナリ（unit / integration とも `deps/<名前>-<hash>`）
        assert!(is_test_exe_path(Path::new(
            "/w/target/debug/deps/tako_control-16d08f68b5f56d87"
        )));
        assert!(is_test_exe_path(Path::new(
            "/w/target/debug/deps/issue652_resume_e2e-f1035392670f1b59"
        )));
        assert!(is_test_exe_path(Path::new(
            r"C:\w\target\debug\deps\tako_core-0123456789abcdef.exe"
        )));
        assert!(!is_test_exe_path(Path::new(
            r"C:\w\target\debug\tako-app.exe"
        )));

        // 製品の起動経路（cargo run / .app / インストール先）は deps/ を通らない
        assert!(!is_test_exe_path(Path::new("/w/target/debug/tako-app")));
        assert!(!is_test_exe_path(Path::new("/w/target/release/tako")));
        assert!(!is_test_exe_path(Path::new(
            "/Applications/tako.app/Contents/MacOS/tako"
        )));
        assert!(!is_test_exe_path(Path::new("/opt/homebrew/bin/tako")));
        // deps/ でもハッシュが付いていなければテストではない（ビルド副産物）
        assert!(!is_test_exe_path(Path::new("/w/target/debug/deps/libfoo")));
        // 大文字 hex・短すぎるサフィックスは cargo の形ではない
        assert!(!is_test_exe_path(Path::new(
            "/w/target/debug/deps/foo-ABCDEF0123456789"
        )));
        assert!(!is_test_exe_path(Path::new("/w/target/debug/deps/foo-abc")));
        // 名前が空（先頭がハイフン）は弾く
        assert!(!is_test_exe_path(Path::new(
            "/w/target/debug/deps/-0123456789abcdef"
        )));
    }

    /// #1811: 判定から外れたら**安全側（テスト）へ倒す**規則の表。
    ///
    /// 修正前は置き場（`in_deps`）だけで決めていたので、テストバイナリを `deps/` の外へ
    /// コピーするだけで偽 = 本番の置き場へ書いた。偽にしてよいのは「製品の入口を通った」
    /// ときだけで、`deps/` の中ではそれでもテストのまま（テストが製品に化けない）
    #[test]
    fn 製品の入口を通っていなければdepsの外でもテストとみなす() {
        use TestVerdict::*;
        // (in_deps, product_entry, legacy_1811) → 判定
        let table = [
            ((true, false, false), DepsBinary),
            // deps/ の中で製品の入口を呼んでもテストのまま
            ((true, true, false), DepsBinary),
            ((true, false, true), DepsBinary),
            // #1811 の本体: deps/ の外へコピー・改名したテストバイナリ
            ((false, false, false), NoProductEntry),
            // 製品（tako-app / tako の main が宣言済み）
            ((false, true, false), NotTest),
            ((false, true, true), NotTest),
            // A/B: 修正前の判定（置き場だけで決める）
            ((false, false, true), NotTest),
        ];
        for ((in_deps, product_entry, legacy), want) in table {
            assert_eq!(
                judge_test_process(in_deps, product_entry, legacy),
                want,
                "in_deps={in_deps} product_entry={product_entry} legacy={legacy}"
            );
        }
    }

    /// #944 の不変条件: テストプロセスは**製品の置き場**へ書かない。
    ///
    /// #1278 まで「ホーム配下でない」で見ていたが、これは macOS 形の言い換えだった。
    /// Windows の `%TEMP%` は `C:\Users\<winuser>\AppData\Local\Temp` =
    /// **必ずホーム配下**なので、どう直しても成立しない不変条件を見ていたことになる。
    /// 守りたいことを直接書くほうが強い（製品の置き場と同じ / その配下は禁止・
    /// かつ一時ディレクトリの中にいる）。
    ///
    /// `data_dir()` の解決は**親が `TAKO_DATA_DIR` を組んだ子プロセス**で見る（#2391）。
    /// 走らせた人の env をそのまま読んでいたので、明示がある環境（worker の検証 env・
    /// 隔離セルフテスト）では検査ごと抜けて緑になっていた
    #[test]
    fn テストプロセスのdata_dirは製品の置き場を指さない() {
        // このテスト自身がテストバイナリなので、判定は必ず真になる
        assert!(is_test_process(), "テストバイナリで is_test_process が偽");
        // 子の役: 親が組んだ TAKO_DATA_DIR の下で data_dir() の解決を見る
        if let Ok(mode) = std::env::var(DATA_DIR_CHILD_ENV) {
            let dir = data_dir().expect("テストプロセスでは必ず解決する");
            match mode.as_str() {
                // 明示なし・空の明示 → 隔離先へ倒れる
                "fallback" => {
                    assert_eq!(dir, test_data_dir());
                    assert_outside_product(&dir);
                }
                // 明示の `TAKO_DATA_DIR` はテストでも優先する（隔離セルフテスト・置き場の指定）
                "explicit" => assert_eq!(
                    Some(dir),
                    std::env::var_os("TAKO_DATA_DIR").map(PathBuf::from)
                ),
                other => panic!("知らない子の役: {other}"),
            }
            println!("{DATA_DIR_CHILD_MARKER} {mode} ok");
            return;
        }
        // 隔離先そのものの性質は走らせた人の env に依らず見る
        assert_outside_product(&test_data_dir());
        let explicit =
            std::env::temp_dir().join(format!("tako-2391-explicit-{}", std::process::id()));
        let cases = [
            ("明示なし", None, "fallback"),
            ("空の明示", Some(std::ffi::OsStr::new("")), "fallback"),
            ("明示", Some(explicit.as_os_str()), "explicit"),
        ];
        let exe = std::env::current_exe().expect("テストバイナリのパス");
        let me = "paths::tests::テストプロセスのdata_dirは製品の置き場を指さない";
        for (name, value, mode) in cases {
            let mut cmd = std::process::Command::new(&exe);
            cmd.args(["--exact", me, "--test-threads=1", "--nocapture"])
                .env(DATA_DIR_CHILD_ENV, mode)
                // 走らせた人の明示と、隔離を切る A/B の逃げ道（#944）は子へ持ち込まない
                .env_remove("TAKO_DATA_DIR")
                .env_remove("TAKO_944_LEGACY")
                .stdin(std::process::Stdio::null());
            if let Some(value) = value {
                cmd.env("TAKO_DATA_DIR", value);
            }
            let out = cmd.output().expect("子のテストを起こせる");
            let text = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            assert!(
                out.status.success(),
                "[{name}] 子が失敗した（{}）:\n{text}",
                out.status
            );
            let done = format!("{mode} ok");
            assert!(
                text.lines().any(|line| line
                    .split_once(DATA_DIR_CHILD_MARKER)
                    .is_some_and(|(_, rest)| rest.trim() == done)),
                "[{name}] 子が検査まで届いていない:\n{text}"
            );
        }
    }

    /// #2391: [`テストプロセスのdata_dirは製品の置き場を指さない`] が起こし直した子だけが立てる目印。
    /// 値は子に見させる形（`fallback` = 隔離先へ倒れる / `explicit` = 明示が優先する）
    const DATA_DIR_CHILD_ENV: &str = "TAKO_2391_DATA_DIR_CHILD";
    /// 子が見終えたことを出す行の目印（行の途中から拾う = #2248）
    const DATA_DIR_CHILD_MARKER: &str = "tako-2391-data-dir:";

    /// テストの隔離先が製品の置き場の外・一時ディレクトリの中にあること
    fn assert_outside_product(dir: &Path) {
        if let Some(product) = default_data_dir() {
            assert_ne!(
                dir,
                product,
                "テストの data_dir が製品の置き場と同じ: {}",
                dir.display()
            );
            assert!(
                !dir.starts_with(&product),
                "テストの data_dir が製品の置き場の配下: {}",
                dir.display()
            );
        }
        assert!(
            dir.starts_with(std::env::temp_dir()),
            "テストの data_dir が一時ディレクトリの外: {}",
            dir.display()
        );
    }

    /// Windows のマシンに閉じた置き場は `%LOCALAPPDATA%\tako`（#2431）。空の env は
    /// 無いものとして `%USERPROFILE%\AppData\Local` へ落ちる（[`default_data_dir`] と同じ作法）
    #[test]
    fn issue2431_ローカルの置き場はlocalappdataの下() {
        let local = r"C:\Users\winuser\AppData\Local";
        assert_eq!(
            local_data_dir_from(Some(local.into()), Some(r"C:\Users\winuser".into())),
            Some(PathBuf::from(local).join("tako"))
        );
        assert_eq!(
            local_data_dir_from(Some(OsString::new()), Some(r"C:\Users\winuser".into())),
            Some(
                PathBuf::from(r"C:\Users\winuser")
                    .join("AppData")
                    .join("Local")
                    .join("tako")
            )
        );
        assert_eq!(local_data_dir_from(None, Some(OsString::new())), None);
        assert_eq!(local_data_dir_from(None, None), None);
    }

    /// テストプロセスと `TAKO_DATA_DIR` は data dir と同じ置き場へ倒す（#2431 / #944）。
    /// どちらの env で走らせても、本番の `%LOCALAPPDATA%` には書かない
    #[test]
    fn issue2431_テストプロセスのローカルの置き場はdata_dirと同じ() {
        let dir = local_data_dir().expect("テストプロセスでは必ず解決する");
        assert_eq!(Some(dir.clone()), data_dir());
        if let Some(product) = default_local_data_dir() {
            if std::env::var_os("TAKO_DATA_DIR").is_none() {
                assert!(
                    !dir.starts_with(&product),
                    "テストのローカルの置き場が製品の置き場の配下: {}",
                    dir.display()
                );
            }
        }
    }
}

#[cfg(test)]
mod issue2694_tests {
    use super::*;
    use crate::i18n::Lang;
    use std::ffi::OsStr;

    #[test]
    fn 隔離の印でtako_data_dirが無いときだけ既定のdata_dirを使わない() {
        let set = Some(OsStr::new("/tmp/tk2694"));
        let empty = Some(OsStr::new(""));
        // (TAKO_ISOLATED, TAKO_DATA_DIR, 既定の置き場を使わないか)
        let cases = [
            (Some("1"), None, true),
            (Some("true"), None, true),
            (Some("on"), None, true),
            (Some("1"), empty, true),
            (Some("1"), set, false),
            (Some("0"), None, false),
            (Some(""), None, false),
            (Some("yes"), None, false),
            (None, None, false),
            (None, set, false),
        ];
        for (isolated, data, want) in cases {
            assert_eq!(
                refuses_default_data_dir(isolated, data),
                want,
                "TAKO_ISOLATED={isolated:?} TAKO_DATA_DIR={data:?}"
            );
        }
    }

    #[test]
    fn 断りは日英で英語に日本語が混ざらない() {
        let ja = IsolatedWithoutDataDir.text_in(Lang::Ja);
        let en = IsolatedWithoutDataDir.text_in(Lang::En);
        for text in [ja, en] {
            for name in ["TAKO_ISOLATED=1", "TAKO_DATA_DIR"] {
                assert!(text.contains(name), "何を指定すれば動くかが無い: {text}");
            }
        }
        assert!(en.is_ascii(), "英語表示に日本語が混ざる: {en}");
    }

    #[test]
    fn テストプロセスでは門が効かず_データの置き場は隔離先のまま() {
        // テストプロセスは #944 で先に隔離先へ倒れる = 隔離の印の有無に関係なく本番へは届かない。
        // 門（data_dir_refusal）は製品のプロセスだけで効く
        assert!(data_dir_refusal().is_none());
        assert!(data_dir().is_some());
        assert_eq!(
            NoDataDir.text_in(Lang::Ja),
            "データディレクトリが決まらない（HOME が無い）"
        );
    }
}
