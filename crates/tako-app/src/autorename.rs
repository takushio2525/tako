//! autorename — タブ・ペイン名の AI 自動リネーム（FR-2.12）
//!
//! 方式（2026-06-12 ユーザー承認の「tako 常駐」方式）: UI 層のポーリングループが
//! タブごとの素材指紋（cwd / OSC タイトル / 実行状態）の変化を検知し、静穏（デバウンス）後に
//! `claude -p --model <haiku>` を子プロセスで 1 回叩いて短い名前を生成、結果を
//! tako-core の `set_title_auto`（手動リネーム優先。FR-2.12.3）へ反映する。
//! **判断ロジックは持たず、プロンプト 1 本に閉じる**（FR-2.12.2）。
//! claude CLI が見つからない環境では OSC タイトル・cwd からのヒューリスティック命名へ
//! フォールバックする（FR-2.12.5）。ON/OFF は dispatch の `AutoRename`（FR-2.12.4）。
//!
//! このモジュールは GPUI 非依存（ループの駆動と素材収集だけ main.rs 側）。
//!
//! 品質改善（#552。新規ユーザー視点レビューで「10 分でタブ名が 5 回変化」「打ち間違い
//! 1 回で `claude失敗`」「簡体字 `开発` の混入」が観測された）:
//! ① 命名済みタブの再命名は 5 分に 1 回まで（`RENAME_MIN_INTERVAL`）
//! ② 一時的な失敗（command not found・非ゼロ終了）は素材にしない
//!    （`is_transient_failure` / `material_state`）
//! ③ 生成言語を UI 言語に固定し、出力を字種で検査する（`sanitize_title`）
//! ④ 自動命名直後だけ出る「この名前を固定」の印（`PIN_HINT_TTL`。UI は tab_bar.rs）

mod jis_kanji;

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::ffi::OsString;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use tako_core::i18n::Lang;
use tako_core::CommandState;

/// 検知ループのポーリング間隔
pub const POLL_INTERVAL: Duration = Duration::from_secs(2);
/// 素材が変化しなくなってからリネームを発火するまでの静穏時間（デバウンス）
const DEBOUNCE: Duration = Duration::from_secs(4);
/// **命名済み**タブを再命名するまでの最小間隔（#552 案 1）。
/// 数十秒おきに名前が書き換わるとタブバーが目印として機能しなくなるため、
/// 2 回目以降は 5 分に 1 回へ落とす
const RENAME_MIN_INTERVAL: Duration = Duration::from_secs(300);
/// まだ名前が付いていないタブの再試行間隔。初回の命名を 5 分待たせないための例外で、
/// 従来のクールダウン（claude 呼び出しの浪費防止）をそのまま使う
const FIRST_NAME_COOLDOWN: Duration = Duration::from_secs(30);
/// **素材が凍ったままのタブ**をやり直す間隔（#760 問題 2）。前回の発火からこれだけ
/// 経っていれば、指紋が変わっていなくてももう一度だけ名付け直す。
///
/// なぜ要るか: 指紋は cwd / OSC タイトル / 実行状態でできているが、シェル統合
/// （OSC 7 / 133）が無いプラットフォーム（Windows。#525）ではその 3 つが起動時の値のまま
/// **一度も変わらない**（cwd は `cd` しても追従せず、状態は常に `unknown`、OSC タイトルは
/// シェルの実行ファイルパスのまま）。指紋の変化だけを発火条件にすると、命名は
/// **ペインを開いた直後の 1 回**（＝画面がまだ空で素材がほぼ無い時点）で終わり、
/// そのあとどれだけ作業しても付け直されない。
///
/// N 回目のやり直しは N 番目の値を使い、**表を使い切ったら止まる**。素材が動かない限り
/// 必ず静まるので、#552 案 1（タブ名が目印として機能しなくなる）の趣旨を壊さない
const STALE_RETRY_DELAYS: [Duration; 3] = [
    Duration::from_secs(300),
    Duration::from_secs(1200),
    Duration::from_secs(3600),
];
/// 「この名前を固定」の印を出しておく時間（#552 案 4）。自動命名の**直後だけ**出す
pub const PIN_HINT_TTL: Duration = Duration::from_secs(120);
/// claude 子プロセスの待ち時間上限（超過は kill してヒューリスティックへ）。
///
/// #722 の実測（Windows 11・claude 実呼び出し・この関数と同じ起動形）で 30 秒では
/// 足りないと判明したので広げた。**アイドル状態でも 19.8 / 25.2 / 31.0 秒**
/// （起動そのものは 0.5 秒なので待ち時間の大半は応答待ち）で 3 回に 1 回は 30 秒を超え、
/// 隔離 GUI では 80.2 秒かかった。上限に張り付くと「AI 命名が黙ってヒューリスティックへ
/// 落ちる」= #722 と見分けの付かない症状になる。
///
/// 呼び出しはバックグラウンドスレッドで、同じタブへは [`RENAME_MIN_INTERVAL`] /
/// [`FIRST_NAME_COOLDOWN`] 以内に再発火しない。伸ばして困るのは「claude が本当に
/// ハングしたとき、そのスレッドが待ち続ける時間」だけなので、取りこぼしを無くす側へ倒す。
///
/// #758 で [`STRICT_MCP_FLAG`] を入れたあとに**縮められるか再検討したが、縮めない**。
/// macOS の実測（同一プロンプト・順序を交互にした 10 ラウンド）はフラグ付きでも
/// **中央値 16.9 秒 / 最大 43.6 秒**、隔離 GUI の実命名でも 38.7 秒かかった回がある。
/// 遅い側の裾はフラグでは短くならない（MCP の起動ぶんが消えるだけで、応答待ちは残る）ので、
/// 上限を裾の近くまで下げると「AI 命名が黙ってヒューリスティックへ落ちる」= #722 と
/// 見分けの付かない症状を macOS でも起こす。Windows は macOS より遅い側で、
/// この上限を決めた #722 の実測から取り直せていない（実機 offline）
const CLAUDE_TIMEOUT: Duration = Duration::from_secs(120);
/// claude が終わったあと、その stdout が閉じるのを待つ上限（#758）。
///
/// 通常は即座に閉じる。閉じないのは claude の**孫プロセス**（MCP サーバー）が
/// パイプを握ったまま残っているときで、[`STRICT_MCP_FLAG`] が効いていれば起こらない。
/// ここに上限が無いと命名スレッドがそのまま止まり続けるので、諦めて
/// ヒューリスティック命名へ落とす
const READ_GRACE: Duration = Duration::from_secs(10);
/// 安価・高速なモデルを固定で使う（FR-2.12.2）
const MODEL: &str = "claude-haiku-4-5-20251001";
/// プロンプトに含めるペイン末尾の行数と 1 行の最大文字数
const TAIL_LINES: usize = 6;
const TAIL_CHARS: usize = 120;
/// 生成タイトルの上限文字数（モデルの暴走出力対策）
const MAX_TAB_TITLE: usize = 16;
const MAX_PANE_TITLE: usize = 24;

/// 1 ペイン分の命名素材（FR-2.12.1 で list にも公開している情報の写し + 画面末尾）
#[derive(Debug, Clone)]
pub struct PaneMaterials {
    pub pane: u64,
    pub role: Option<String>,
    pub osc_title: Option<String>,
    pub cwd: Option<String>,
    pub state: &'static str,
    /// 画面末尾の数行（指紋には含めない。プロンプトの文脈用）
    pub tail: Vec<String>,
}

/// 1 タブ分の命名素材。手動リネーム済みのタブ / ペインは収集側で除外する（FR-2.12.3）
#[derive(Debug, Clone)]
pub struct TabMaterials {
    pub tab: u64,
    /// タブ名の生成も求めるか（タブが手動リネーム済みなら false）
    pub rename_tab: bool,
    pub panes: Vec<PaneMaterials>,
}

/// 生成された名前。ペインは (id, 新タイトル)
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RenamePlan {
    pub tab: Option<String>,
    pub panes: Vec<(u64, String)>,
}

/// 1 タブ分の検知入力（`AutoRenamer::tick` のスナップショット要素）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TabSignal {
    pub tab: u64,
    /// 素材指紋（cwd / OSC タイトル / 実行状態 / 手動フラグ）
    pub fingerprint: u64,
    /// すでに自動命名済みか。命名済みだけが最小間隔（#552 案 1）の対象で、
    /// まだ名無しのタブは待たせずに名付ける
    pub named: bool,
}

/// タブごとの監視状態（指紋 + デバウンス + 最小間隔）
struct TabWatch {
    fingerprint: u64,
    /// この指紋を最初に観測した時刻（静穏判定の起点）
    since: Instant,
    /// 発火済みの指紋（同じ状態への再発火を防ぐ）
    done_fingerprint: u64,
    last_run: Option<Instant>,
    /// **同じ指紋のまま**やり直した回数（#760。[`STALE_RETRY_DELAYS`] の添字。
    /// 素材が動いたら 0 へ戻す）
    stale_runs: usize,
}

/// 検知ループの状態。`enabled` は dispatch の `AutoRename`（FR-2.12.4）から切り替わる
pub struct AutoRenamer {
    pub enabled: bool,
    watches: HashMap<u64, TabWatch>,
}

impl AutoRenamer {
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            watches: HashMap::new(),
        }
    }

    /// 1 tick 分の判定。`tabs` は各タブのスナップショット。
    /// 戻り値は「静穏が確認でき、リネームを発火すべきタブ ID」。
    ///
    /// 発火条件は 3 つ揃ったとき: 素材が静穏（デバウンス）/ その指紋がまだ未処理 /
    /// 前回の発火から最小間隔が空いている（命名済み = 5 分、名無し = 30 秒）。
    /// **ユーザーの手動リネームはこの経路を通らない**（dispatch 直行）ので、
    /// 最小間隔に関係なくいつでも即座に反映される
    pub fn tick(&mut self, tabs: &[TabSignal], now: Instant) -> Vec<u64> {
        // 閉じられたタブの監視を捨てる
        self.watches
            .retain(|id, _| tabs.iter().any(|t| t.tab == *id));
        if !self.enabled {
            return Vec::new();
        }
        let mut fire = Vec::new();
        for signal in tabs {
            let watch = self.watches.entry(signal.tab).or_insert(TabWatch {
                fingerprint: signal.fingerprint,
                since: now,
                done_fingerprint: 0,
                last_run: None,
                stale_runs: 0,
            });
            if watch.fingerprint != signal.fingerprint {
                watch.fingerprint = signal.fingerprint;
                watch.since = now;
                // 素材が動いたのでやり直しの回数は仕切り直し（#760）
                watch.stale_runs = 0;
                continue;
            }
            let calm = now.duration_since(watch.since) >= DEBOUNCE;
            let fresh = watch.done_fingerprint != signal.fingerprint;
            let interval = if signal.named {
                RENAME_MIN_INTERVAL
            } else {
                FIRST_NAME_COOLDOWN
            };
            let cooled = watch
                .last_run
                .is_none_or(|t| now.duration_since(t) >= interval);
            // 素材が凍ったままのタブのやり直し（#760 問題 2）。指紋が動かない
            // プラットフォームでも作業が進めば名前が付け直されるようにする。
            // 表を使い切ったら止まる = 毎 tick 揺れない
            let stale_due = !fresh
                && STALE_RETRY_DELAYS
                    .get(watch.stale_runs)
                    .zip(watch.last_run)
                    .is_some_and(|(delay, last)| now.duration_since(last) >= *delay);
            if calm && cooled && (fresh || stale_due) {
                if !fresh {
                    watch.stale_runs += 1;
                }
                // 失敗時の連打を防ぐため、結果を待たず発火済みとして記録する
                watch.done_fingerprint = signal.fingerprint;
                watch.last_run = Some(now);
                fire.push(signal.tab);
            }
        }
        fire
    }
}

/// 素材指紋（変化検知用）。出力末尾は含めない（実行中は毎 tick 変わり静穏にならないため、
/// cwd / OSC タイトル / 実行状態の「節目」だけで判定する）。
///
/// **その 3 つが全部不変になるプラットフォームがある**（シェル統合の無い Windows。
/// #525 / #760）ので、指紋の変化だけを発火条件にはしない。凍ったままのタブは
/// [`STALE_RETRY_DELAYS`] でやり直す
pub fn fingerprint<T: Hash>(value: &T) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

/// 診断出力（`TAKO_AUTORENAME_DIAG=1` のときだけ `<data_dir>/persist.log` へ）。
///
/// この機能の失敗は全部「黙ってヒューリスティックへ落ちる」形で出る。#722 は claude が
/// 解決できていないせいだったが、解決不能・非ゼロ終了・タイムアウト・パース失敗が
/// 外から一切見分けられないため、突き止めるのに毎回ビルドし直す羽目になった。
///
/// **中身は絶対に出さない**（プロンプト・claude の出力・画面末尾はペイン内容そのもの。
/// 診断ログへ出さないのは AGENTS.md の絶対ルール）。出すのは解決したパス・終了コード・
/// 所要時間・出力バイト数といったメタ情報だけ。
///
/// #1432: 出し先は stderr ではなく診断ログ。`.app` 起動（Dock / Finder）の stderr は
/// 捨てられるので、**この env を立てられる場面でこそ読めない**という逆立ちをしていた
/// （`diag::flow_log` が #640 で採ったのと同じ形）。env が無ければ 1 行も書かない
fn diag(args: std::fmt::Arguments<'_>) {
    static ON: OnceLock<bool> = OnceLock::new();
    if *ON.get_or_init(|| std::env::var_os("TAKO_AUTORENAME_DIAG").is_some()) {
        tako_control::diag::persist_log(&format!("[autorename] {args}"));
    }
}

/// 名前の生成。claude CLI があればプロンプト 1 本で生成し、
/// 無い・失敗した場合はヒューリスティック命名へフォールバックする（FR-2.12.5）。
/// 生成言語は UI 言語に固定する（#552 案 3）
pub fn generate(materials: &TabMaterials) -> RenamePlan {
    let lang = tako_core::i18n::lang();
    if let Some(bin) = claude_bin() {
        if let Some(plan) = run_claude(bin, materials, lang) {
            diag(format_args!("tab {}: AI 命名を採用", materials.tab));
            return plan;
        }
        diag(format_args!(
            "tab {}: AI 命名に失敗 → ヒューリスティックへ",
            materials.tab
        ));
    }
    heuristic_plan(materials)
}

/// claude CLI の場所（プロセス内で 1 回だけ解決してキャッシュする）。
/// 探索の作法は OS で違うので抽象境界 B16（`platform::exe`）に任せる
pub fn claude_bin() -> Option<&'static Path> {
    static BIN: OnceLock<Option<PathBuf>> = OnceLock::new();
    BIN.get_or_init(|| {
        let found = detect_claude();
        match &found {
            Some(p) => diag(format_args!("claude を解決: {}", p.display())),
            None => diag(format_args!(
                "claude を解決できない → 以後ヒューリスティック命名のみ（#722）"
            )),
        }
        found
    })
    .as_deref()
}

fn detect_claude() -> Option<PathBuf> {
    resolve_claude(
        std::env::var_os("TAKO_SELF_TEST").is_some(),
        std::env::var_os("TAKO_CLAUDE_BIN"),
        &|| tako_core::platform::exe::find("claude"),
        &|p| p.is_file(),
    )
}

/// claude の解決手順（純粋関数。探索と実ファイル判定を注入して**両プラットフォームから
/// テストできる**ようにしてある）。
///
/// 探索そのものは抽象境界 B16（`platform::exe`）に委ねる。**ここでログインシェル経由の
/// `command -v claude` を直に叩いてはいけない**（#722）: Windows には `SHELL` も
/// `/bin/sh` も無いので起動が失敗し、`.ok()?` で静かに `None` へ化ける。
/// `claude_bin()` は `OnceLock` なので、以後プロセスが生きている限り AI 命名は永久に無効
/// （ログにも UI にも何も出ない）。B16 なら macOS はログインシェル経由
/// （`.app` の痩せた PATH 対策）、Windows は PATH + `PATHEXT` + ユーザー導入先の走査、
/// と作法が分かれ、npm 由来の `claude.cmd` シムでも解決できる
fn resolve_claude(
    self_test: bool,
    explicit: Option<OsString>,
    lookup: &dyn Fn() -> Option<String>,
    is_file: &dyn Fn(&Path) -> bool,
) -> Option<PathBuf> {
    // セルフテスト中は実 LLM を呼ばない（ヒューリスティック経路のみ機械検証する）
    if self_test {
        return None;
    }
    // 明示指定（検証・差し替え用）。指定があるのに実在しないなら探索へ落とさず None
    // ＝ 差し替えたつもりで本物が動く事故を防ぐ
    if let Some(path) = explicit {
        let path = PathBuf::from(path);
        return is_file(&path).then_some(path);
    }
    let path = PathBuf::from(lookup()?);
    is_file(&path).then_some(path)
}

/// `claude -p` へ渡す「MCP サーバーを一切使わない」フラグ（#758）。
///
/// `--mcp-config` を伴わずに渡すと、ユーザーの MCP 設定（tako 自身の MCP サーバーを含む）を
/// **1 つも起動しない**。タブ名を 1 個作るだけの使い捨て呼び出しには、全サーバーの起動と
/// 接続は過剰で、遅いうえに命名ヘルパーへペイン操作ツール一式を持たせてしまう。
///
/// macOS の実測（claude 2.1.258・MCP サーバー 9 本・順序を交互にした 10 ラウンド）:
///
/// | 測り方 | 既定 | このフラグ付き |
/// |---|---|---|
/// | 命名プロンプト（本番と同じ文面）の所要 p50 | 18.4s | **16.9s**（対応差の中央値 **-3.8s**・10 回中 9 回速い） |
/// | 最小プロンプト（応答 1 文字）の所要 p50 = ほぼ固定費 | 5.8s | **3.7s**（同 **-2.1s**・分布がほぼ重ならない） |
/// | 起動する子孫プロセスのピーク | **17**（node / uv / python / tako 等） | **2** |
///
/// 所要のばらつきは応答待ちが支配するので、**速さより「17 → 2」のほうが本題**（#758）:
/// 命名は純粋なテキスト変換なのに、既定では tako の MCP サーバーごと起きていて、
/// 命名ヘルパーにペイン操作ツール一式が生えていた
const STRICT_MCP_FLAG: &str = "--strict-mcp-config";

/// [`STRICT_MCP_FLAG`] を付けてよいかの学習状態（#758）。
///
/// 未知のフラグを足すと**古い claude CLI では使い方エラーで即座に非ゼロ終了**し、
/// 自動命名が黙ってヒューリスティックへ落ちる（#722 と見分けの付かない症状になる）。
/// バージョン番号で分岐するより、1 回だけ実際に渡して確かめるほうが確実
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum StrictMcp {
    /// まだ 1 回も渡していない
    Unknown = 0,
    /// フラグ付きで通った（以後フラグ付きで固定。再試行しない）
    Supported = 1,
    /// フラグ付きが非ゼロ終了し、フラグ無しなら通った（古い CLI。以後フラグを付けない）
    Unsupported = 2,
}

impl StrictMcp {
    fn load(cell: &AtomicU8) -> Self {
        match cell.load(Ordering::Relaxed) {
            1 => Self::Supported,
            2 => Self::Unsupported,
            _ => Self::Unknown,
        }
    }

    fn store(self, cell: &AtomicU8) {
        cell.store(self as u8, Ordering::Relaxed);
    }
}

/// 学習状態の置き場（プロセス内で 1 つ。`claude_bin()` と同じ方針）
fn strict_state() -> &'static AtomicU8 {
    static STATE: AtomicU8 = AtomicU8::new(StrictMcp::Unknown as u8);
    &STATE
}

/// A/B の逃げ道（#758）: `TAKO_758_LEGACY=1` で [`STRICT_MCP_FLAG`] を一切付けない旧経路へ戻す
fn issue758_legacy() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("TAKO_758_LEGACY").is_some())
}

/// claude を 1 回起こした結果。**非ゼロ終了だけ**を他の失敗と区別するのは、
/// 未知のフラグを拒否した古い CLI がそこへ来るから（#758）
#[derive(Debug, PartialEq, Eq)]
enum ClaudeRun {
    /// 正常終了（中身は stdout）
    Ok(String),
    /// 非ゼロ終了
    NonZero,
    /// 起動できない / 上限まで応答が来ない。**引数の綴りとは無関係**なので再試行しない
    Failed,
}

/// claude -p を叩いて応答をパースする。失敗（起動不可・タイムアウト・パース不能）は
/// None（呼び出し側がヒューリスティックへ落とす）
fn run_claude(bin: &Path, materials: &TabMaterials, lang: Lang) -> Option<RenamePlan> {
    run_claude_with(strict_state(), issue758_legacy(), bin, materials, lang)
}

/// [`run_claude`] の本体（学習状態と A/B を注入して**偽 CLI でテストできる**ようにしてある）
fn run_claude_with(
    state: &AtomicU8,
    legacy: bool,
    bin: &Path,
    materials: &TabMaterials,
    lang: Lang,
) -> Option<RenamePlan> {
    let prompt = build_prompt(materials, lang);
    let output = run_learning_strict(state, legacy, &mut |strict| {
        spawn_claude(bin, &prompt, strict, CLAUDE_TIMEOUT)
    })?;
    let plan = parse_plan(&output, materials, lang);
    diag(format_args!(
        "claude 応答のパース{}",
        if plan.is_some() { "成功" } else { "失敗" }
    ));
    plan
}

/// [`STRICT_MCP_FLAG`] を学習しながら起こす（#758）。`run(strict)` が 1 回の起動。
///
/// - 未学習: フラグ付きで起こす。**非ゼロ終了のときだけ**フラグ無しで 1 回再試行し、
///   その再試行が通ったときにだけ「このフラグは使えない」と決める。
///   リミット・認証切れのような一時的な非ゼロ終了で速い経路を捨てないための条件で、
///   古い CLI なら使い方エラーが即座に返るので再試行の代償もほぼ無い
/// - 学習済み: 覚えた側だけを 1 回起こす（= 余計な再試行は初回だけ）
/// - タイムアウト・起動失敗では再試行しない。プロセスが立った時点でフラグは通っており、
///   もう一度待つと上限のぶんだけ二重に待たせるだけ
fn run_learning_strict(
    state: &AtomicU8,
    legacy: bool,
    run: &mut dyn FnMut(bool) -> ClaudeRun,
) -> Option<String> {
    if legacy {
        return match run(false) {
            ClaudeRun::Ok(output) => Some(output),
            _ => None,
        };
    }
    let learned = StrictMcp::load(state);
    let strict = learned != StrictMcp::Unsupported;
    match run(strict) {
        ClaudeRun::Ok(output) => {
            if strict && learned == StrictMcp::Unknown {
                StrictMcp::Supported.store(state);
                diag(format_args!("{STRICT_MCP_FLAG} は使える（以後付けたまま）"));
            }
            Some(output)
        }
        ClaudeRun::NonZero if strict && learned == StrictMcp::Unknown => {
            match run(false) {
                ClaudeRun::Ok(output) => {
                    StrictMcp::Unsupported.store(state);
                    diag(format_args!(
                        "{STRICT_MCP_FLAG} を拒否された → 以後付けない（古い claude CLI）"
                    ));
                    Some(output)
                }
                // フラグ無しでも駄目 = フラグのせいだと決められない。学習せず次回また試す
                _ => None,
            }
        }
        _ => None,
    }
}

/// 命名の `claude -p` の起動形（引数と env）。
///
/// #2559: 子は**どのペインの claude でもない**。GUI をペインの中から起こし直すと（master の install +
/// 再起動）GUI 自身の env にそのペインの識別と mod の注入が残り、子が受け継いで mod（設定 dir の
/// `skills/tako` からも読まれる）を起こし、そのペインの報告として haiku の 1 ターンを送っていた
/// （master の `mod_turn` / `session_id` / `rate_limits` の上書き・終わりの `ended` で報告ごと消える）。
/// 差分は `tako_core::claude_mod::helper_env` の 1 実装。A/B は `TAKO_2559_LEGACY=1`
fn claude_command(bin: &Path, strict: bool) -> std::process::Command {
    let mut command = std::process::Command::new(bin);
    // #586: GUI プロセスからの起動なので Windows でコンソールウィンドウを出させない
    tako_core::platform::process::no_console_window(&mut command);
    command.args(["-p", "--model", MODEL]);
    if strict {
        command.arg(STRICT_MCP_FLAG);
    }
    if !tako_core::claude_mod::helper_legacy() {
        let inherited = std::env::var(tako_core::claude_mod::PLUGIN_DIRS_ENV).ok();
        let sep = tako_core::claude_mod::LIST_SEP;
        for (key, value) in tako_core::claude_mod::helper_env(inherited.as_deref(), sep) {
            match value {
                Some(value) => command.env(key, value),
                None => command.env_remove(key),
            };
        }
    }
    command
}

/// claude -p を 1 回だけ起こして stdout を読む。
///
/// `timeout` は本番では [`CLAUDE_TIMEOUT`] 固定で、テストだけが短い値を渡す
/// （上限に当たったときの結果が [`ClaudeRun::Failed`] = 再試行しない側であることを
/// 実際に起こして確かめるため。ここを `NonZero` と取り違えると、上限まで待ったあとに
/// もう一度上限まで待つ = 命名 1 回が最悪 2 倍になる）
fn spawn_claude(bin: &Path, prompt: &str, strict: bool, timeout: Duration) -> ClaudeRun {
    use std::io::{Read, Write};
    use std::process::Stdio;

    let started = Instant::now();
    let mut command = claude_command(bin, strict);
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    // #2462: 打ち切りの kill を孫まで届かせる入れ物（Windows だけ。境界 B30）。npm の `claude.cmd` は
    // cmd.exe → node.exe の 2 段で、`--strict-mcp-config` を外した再試行は MCP サーバも子に持つので、
    // 直下の子の kill だけでは cmd.exe しか止まらない。#2697: 一時停止で起こし、入れてから動かす
    // （起こしてから入れると、入れ終える前に cmd.exe が起こした node.exe が外に残る）。コンソールは
    // `claude_command` と同じく出さない。普通に終わったら drop が何も止めずに手放す
    let spawned = tako_core::platform::job::KillScope::spawn(
        &mut command,
        tako_core::platform::job::Console::NoWindow,
        |_| true,
    );
    let (mut child, mut descendants) = match spawned {
        Ok(spawned) => spawned,
        Err(e) => {
            diag(format_args!("claude の起動に失敗: {e}"));
            return ClaudeRun::Failed;
        }
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(prompt.as_bytes());
        // drop で stdin が閉じ、-p は EOF までをプロンプトとして読む
    }
    // stdout はパイプ詰まり防止のため別スレッドで吸い出しつつ、タイムアウト付きで待つ
    let Some(mut stdout) = child.stdout.take() else {
        descendants.stop();
        let _ = child.kill();
        let _ = child.wait();
        return ClaudeRun::Failed;
    };
    // **`join` で待たない**（#758 の上限テストで見つけた）。`read_to_string` が返るのは
    // パイプが閉じたときで、閉じるのは**握っている全員**が消えたとき。claude は MCP
    // サーバーを子プロセスとして抱えるので、親を kill しても孫が stdout を握ったままなら
    // 待ちは孫が死ぬまで返らない（実測: 孫が 30 秒眠る偽 CLI で、上限 0.6 秒の打ち切りが
    // 30.3 秒待たされた = 上限が上限として効いていない）。期限付きで受け取り、
    // 間に合わなければ読み出しは諦める（スレッドはパイプが閉じた時点で自然に終わる）
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = String::new();
        let _ = stdout.read_to_string(&mut buf);
        let _ = tx.send(buf);
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(200));
            }
            _ => {
                diag(format_args!(
                    "claude を打ち切り: {:.1}s（上限 {}s）",
                    started.elapsed().as_secs_f32(),
                    timeout.as_secs()
                ));
                // #2462: 子孫は入れ物ごと（コンソールは止め GUI のアプリは残す）。直下の子は次の kill
                descendants.stop();
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let flag = if strict { STRICT_MCP_FLAG } else { "既定" };
    // 打ち切ったときは出力を捨てるので 1 秒も待たない
    let Some(status) = status else {
        return ClaudeRun::Failed;
    };
    // 非ゼロ終了は終了コードだけで決まり、出力は使わない = stdout が閉じるのを待たない（#1705）。
    // 待つと、パイプを受け継いだ別のプロセス（macOS の並行 spawn の漏れ = #1748）が握っている
    // あいだ READ_GRACE まで止まったうえ `Failed` に化け、#758 の再試行が走らない
    if !status.success() {
        diag(format_args!(
            "claude が非ゼロ終了: code={:?}（{:.1}s / {flag}）",
            status.code(),
            started.elapsed().as_secs_f32()
        ));
        return ClaudeRun::NonZero;
    }
    let Ok(output) = rx.recv_timeout(READ_GRACE) else {
        // claude は終わったのに stdout が閉じない = 孫が握ったまま。従来はここで
        // 命名スレッドが**永久に**止まっていた。ヒューリスティックへ落として先へ進む
        diag(format_args!(
            "claude の出力が {}s 以内に閉じない（孫プロセスが握っている）",
            READ_GRACE.as_secs()
        ));
        return ClaudeRun::Failed;
    };
    diag(format_args!(
        "claude 応答: {:.1}s / {} バイト / {flag}",
        started.elapsed().as_secs_f32(),
        output.len()
    ));
    ClaudeRun::Ok(output)
}

/// プロンプト 1 本（FR-2.12.2。判断・調整はすべてこの文面に閉じる）。
/// 出力言語は UI 言語に固定する（#552 案 3。日本語 UI に簡体字が出る事故を防ぐ）
fn build_prompt(materials: &TabMaterials, lang: Lang) -> String {
    let panes: Vec<serde_json::Value> = materials
        .panes
        .iter()
        .map(|p| {
            serde_json::json!({
                "pane": p.pane,
                "role": p.role,
                "osc_title": p.osc_title,
                "cwd": p.cwd,
                "state": p.state,
                "tail": p.tail,
            })
        })
        .collect();
    let data = serde_json::json!({ "tab": materials.tab, "panes": panes });
    match lang {
        Lang::Ja => {
            let target = if materials.rename_tab {
                "タブ全体（tab）と各ペイン"
            } else {
                "各ペイン（タブ名は不要）"
            };
            format!(
                "あなたはターミナルのタブ・ペインに短い名前を付ける係。\
                 以下の JSON は 1 つのタブ内の各ペインの状況（作業ディレクトリ cwd、実行状態 state、\
                 OSC タイトル osc_title、画面末尾の出力 tail）。\n\
                 {target}に、いま何をしているかがひと目で分かる短い名前を付けること\
                 （タブは {MAX_TAB_TITLE} 文字以内、ペインは {MAX_PANE_TITLE} 文字以内。\
                 コマンド名・プロジェクト名・ツール名は原文のまま使ってよい）。\n\
                 制約:\n\
                 - 言語は日本語。ひらがな・カタカナ・日本語の漢字（常用漢字）と半角英数字だけを使う。\
                 簡体字・繁体字など中国語専用の字体（开 发 图 环 单 时 验 など）は絶対に使わない。\n\
                 - コマンドの打ち間違い・command not found・一度きりの非ゼロ終了は\
                 「作業内容」ではないので名前にしない。失敗そのものを名前にせず、\
                 そのペインで進めている作業を表す名前を付ける。\n\
                 - 名前を変える必要がないペインは省略してよい。\n\
                 出力は次の形式の JSON だけ。説明文・コードフェンスは書かない:\n\
                 {{\"tab\":\"...\",\"panes\":{{\"<pane id>\":\"...\"}}}}\n\n{data}"
            )
        }
        Lang::En => {
            let target = if materials.rename_tab {
                "the tab (tab) and each pane"
            } else {
                "each pane (no tab name needed)"
            };
            format!(
                "You name terminal tabs and panes. The JSON below describes the panes of one tab \
                 (working directory cwd, run state state, OSC title osc_title, \
                 the last lines of the screen tail).\n\
                 Give {target} a short name that makes the current work obvious at a glance \
                 (tab: at most {MAX_TAB_TITLE} characters, pane: at most {MAX_PANE_TITLE} \
                 characters. Command, project and tool names may be used verbatim).\n\
                 Rules:\n\
                 - Write in English only. Use ASCII letters, digits and simple punctuation; \
                 never use CJK characters.\n\
                 - Typos, `command not found` and one-off non-zero exits are not \"work\": \
                 never name a pane after a failure. Name the work being done instead.\n\
                 - Panes that do not need a new name may be omitted.\n\
                 Reply with this JSON and nothing else. No prose, no code fences:\n\
                 {{\"tab\":\"...\",\"panes\":{{\"<pane id>\":\"...\"}}}}\n\n{data}"
            )
        }
    }
}

/// claude の応答から JSON を取り出して RenamePlan へ写す。
/// 素材に無いペイン ID は無視し、UI 言語に合わない字種のタイトルは捨て、
/// 残ったタイトルを上限へ丸める（#552 案 3）
fn parse_plan(output: &str, materials: &TabMaterials, lang: Lang) -> Option<RenamePlan> {
    let start = output.find('{')?;
    let end = output.rfind('}')?;
    let value: serde_json::Value = serde_json::from_str(output.get(start..=end)?).ok()?;
    let tab = value["tab"]
        .as_str()
        .filter(|_| materials.rename_tab)
        .and_then(|t| sanitize_title(t, lang))
        .map(|t| clamp_chars(&t, MAX_TAB_TITLE));
    let mut panes = Vec::new();
    if let Some(map) = value["panes"].as_object() {
        for (key, title) in map {
            let Ok(id) = key.parse::<u64>() else { continue };
            if !materials.panes.iter().any(|p| p.pane == id) {
                continue;
            }
            if let Some(title) = title.as_str().and_then(|t| sanitize_title(t, lang)) {
                panes.push((id, clamp_chars(&title, MAX_PANE_TITLE)));
            }
        }
    }
    if tab.is_none() && panes.is_empty() {
        return None;
    }
    Some(RenamePlan { tab, panes })
}

/// 生成タイトルの字種検査（#552 案 3）。UI 言語に合わない文字が混ざった名前は
/// 採用しない（呼び出し側は残りが空ならヒューリスティック命名へ落ちる）。
///
/// 日本語 UI では、実際に観測された簡体字（`开発` の `开`）のように**日本語字体が
/// 存在する簡体字は置き換えてから**検査する。置換表に無い中国語専用字が残っていれば
/// その名前ごと捨てる（誤った字で固定するより名無しのほうがまし）。
///
/// 限界: 判定は「日本語の漢字集合（CP932）に無い字が混ざっていないか」なので、
/// 日本語にも存在する字だけで書かれた中国語（`那个` 等）は通る。狙いは
/// **日本語の名前に簡体字が滑り込むこと**の遮断であり、中国語の検出ではない
fn sanitize_title(title: &str, lang: Lang) -> Option<String> {
    let title: String = title
        .trim()
        .chars()
        .map(|ch| match lang {
            Lang::Ja => localize_han(ch),
            Lang::En => ch,
        })
        .collect();
    let title = title.trim();
    if title.is_empty() || !title.chars().all(|ch| is_allowed_char(ch, lang)) {
        return None;
    }
    Some(title.to_string())
}

/// UI 言語で許してよい文字か。記号・約物は言語共通、文字体系だけを言語で切り分ける
fn is_allowed_char(ch: char, lang: Lang) -> bool {
    if ch.is_ascii() {
        return !ch.is_control();
    }
    // 言語に依存しない記号（ラテン補助・一般約物・矢印・罫線）
    if matches!(ch,
        '\u{00A0}'..='\u{00FF}' | '\u{2010}'..='\u{206F}' | '\u{2190}'..='\u{21FF}'
        | '\u{2500}'..='\u{25FF}')
    {
        return true;
    }
    match lang {
        // 全角記号（々〜「」）/ ひらがな / カタカナ / 全角英数 / 日本語の漢字
        Lang::Ja => {
            matches!(ch,
                '\u{3000}'..='\u{303F}' | '\u{3040}'..='\u{30FF}'
                | '\u{FF01}'..='\u{FF60}' | '\u{FFE0}'..='\u{FFE6}')
                || jis_kanji::CP932_KANJI.contains(ch)
        }
        Lang::En => false,
    }
}

/// 簡体字 → 日本語字体（#552 案 3）。狙いは「ほぼ日本語なのに 1〜2 字だけ簡体字が
/// 混ざる」滑り（実観測: `开発`）の救済なので、ターミナルの命名に出る技術語
/// （開発・環境・検証・実行・設定・接続…）を構成する字に絞る。
///
/// 中国語の機能語・量詞（`个` `为` `这` など）は**意図的に入れない**。入れると
/// 全体が中国語の名前まで日本語の字体へ化けて「那個」のような無意味な名前が
/// 通ってしまう。表に無い字が残れば `sanitize_title` がその名前ごと捨てる。
/// 日本語の漢字集合にも在る字（`并` `冲` `决` `网` 等）も入れない
/// （置換しなくても検査を通るので、書き換えるだけ余計）
fn localize_han(ch: char) -> char {
    SIMPLIFIED
        .chars()
        .position(|c| c == ch)
        .and_then(|i| JAPANESE.chars().nth(i))
        .unwrap_or(ch)
}

/// 置換表の左辺（簡体字）。`JAPANESE` と**同じ位置**の文字が対応する
/// （2 本の文字列にしているのは、100 件超の対を 1 対 1 行で並べずに読めるようにするため。
/// 長さと対応の正しさは `簡体字の置換表は左右が同じ長さで対応が正しい` が機械検査する）
const SIMPLIFIED: &str =
    "开关门问间闻阅闭发东车见页风马长说请读语论记认识议讨计设访证评词试话该详课调谈谢\
     讲译变对观欢汉权劝难树术图团园环现实军农边过达运连进远违迟选应样还错误败检报处执\
     库类结构编载传输备择击动态优测复归项务络单时验题线显标录视义习专业仓产";
/// 置換表の右辺（日本語字体）
const JAPANESE: &str =
    "開関門問間聞閲閉発東車見頁風馬長説請読語論記認識議討計設訪証評詞試話該詳課調談謝\
     講訳変対観歓漢権勧難樹術図団園環現実軍農辺過達運連進遠違遅選応様還錯誤敗検報処執\
     庫類結構編載伝輸備択撃動態優測復帰項務絡単時験題線顕標録視義習専業倉産";

/// シェル・端末多重化ツール・コンソールホストの実行ファイル名（拡張子を除いた小文字）。
///
/// これがタブ名になると「いま何をしているか」を 1 文字も表さないうえ、Windows では
/// **全タブがまったく同じ名前**になる（#760 の実測: コンソールタイトルがシェル自身の
/// フルパス `C:\Program Files\PowerShell\7\pwsh.exe` / psmux の `...\tmux.exe` で、
/// [`MAX_TAB_TITLE`] で切ると全部 `C:\Program Files` / `C:\Users\<user>\A` になる）。
///
/// 表に足すのは「**それ自身がシェル / 器**であって作業内容ではない」ものだけ。
/// ユーザーが打ったコマンド（`cargo` / `vim` / `git`）は作業内容そのものなので入れない
const SHELL_EXE_STEMS: &[&str] = &[
    // Windows のシェル・コンソールホスト
    "pwsh",
    "powershell",
    "cmd",
    "conhost",
    "openconsole",
    "wt",
    "windowsterminal",
    // POSIX 系のシェル
    "sh",
    "bash",
    "zsh",
    "fish",
    "dash",
    "ksh",
    "csh",
    "tcsh",
    "nu",
    "xonsh",
    "elvish",
    // 端末多重化ツール（tako が器として起こす psmux / tmux を含む）
    "tmux",
    "psmux",
    "screen",
    "zellij",
];

/// 実行ファイルに使われる拡張子（Windows）。小文字で比較する
const EXE_SUFFIXES: &[&str] = &[".exe", ".com", ".bat", ".cmd"];

/// この OSC タイトルは「シェル自身 / 器の実行ファイル」か（#760 問題 1）。
///
/// 該当すれば [`SHELL_EXE_STEMS`] の**どの語に当たったか**を返す。返すのは tako 側の
/// 定数であって画面の中身ではないので、診断ログへ出してよい
/// （ペイン内容を診断へ出さないのは AGENTS.md の絶対ルール）
fn shell_exe_material(title: &str) -> Option<&'static str> {
    let name = last_segment(title)?.to_ascii_lowercase();
    let stem = EXE_SUFFIXES
        .iter()
        .find_map(|suffix| name.strip_suffix(suffix))
        .unwrap_or(name.as_str());
    SHELL_EXE_STEMS.iter().copied().find(|known| *known == stem)
}

/// Windows 形のパスに見えるか（`C:\...` / `C:/...` / UNC `\\server\share`）
fn looks_like_windows_path(path: &str) -> bool {
    let b = path.as_bytes();
    (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/'))
        || path.starts_with("\\\\")
}

/// パス文字列の末尾要素（ディレクトリ名 / 実行ファイル名）。ルートだけ・空なら `None`。
///
/// **区切りは動いている OS ではなく文字列の形で決める**（#760）。`Path::file_name` は
/// Unix で `\` を区切りとみなさないので、macOS 上で Windows 形の素材
/// （`C:\Users\<user>\proj`）を渡すと丸ごと 1 要素として返ってくる。素材は実機の
/// プラットフォームだけでなく SSH 先（#919）や検査からも来るので、両方の形を受ける。
/// Unix のパスに対しては `/` しか見ない = ディレクトリ名に `\` を含む実在のパスを壊さない
fn last_segment(path: &str) -> Option<&str> {
    let windows = looks_like_windows_path(path);
    let seps: &[char] = if windows { &['/', '\\'] } else { &['/'] };
    let trimmed = path.trim_end_matches(seps);
    let name = trimmed.rsplit(seps).next().unwrap_or(trimmed);
    // 空（`/` だけ）とドライブ名だけ（`C:\`）は名前にならない
    if name.is_empty() || (windows && name.ends_with(':')) {
        return None;
    }
    Some(name)
}

/// ヒューリスティック命名（FR-2.12.5）: OSC タイトル > cwd の末尾ディレクトリ名。
/// どちらも無いペインは触らない。タブ名は最初に命名できたペインの名前を使う。
///
/// OSC タイトルが**シェル自身 / 器の実行ファイル**に見えるときは素材として捨てて
/// cwd へ落とす（FR-2.12.12・#760 問題 1）
pub fn heuristic_plan(materials: &TabMaterials) -> RenamePlan {
    let mut panes = Vec::new();
    for pane in &materials.panes {
        let title = pane
            .osc_title
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .filter(|t| match shell_exe_material(t) {
                Some(program) => {
                    // 中身は出さない。出すのは tako 側の定数（当たった語）だけ
                    diag(format_args!(
                        "pane {}: OSC タイトルは {program} 自身の実行ファイルなので\
                         素材から捨てた → cwd へ落とす",
                        pane.pane
                    ));
                    false
                }
                None => true,
            })
            .map(|t| clamp_chars(t, MAX_PANE_TITLE))
            .or_else(|| {
                pane.cwd
                    .as_deref()
                    .and_then(last_segment)
                    .map(|n| clamp_chars(n, MAX_PANE_TITLE))
            });
        if let Some(title) = title {
            panes.push((pane.pane, title));
        }
    }
    let tab = materials
        .rename_tab
        .then(|| panes.first().map(|(_, t)| clamp_chars(t, MAX_TAB_TITLE)))
        .flatten();
    RenamePlan { tab, panes }
}

/// 文字数上限への切り詰め（char 境界安全）
fn clamp_chars(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

/// 素材用に画面末尾の行を整える（空行と一時的な失敗行を落とし、長い行を切り詰める）
pub fn trim_tail(lines: Vec<String>) -> Vec<String> {
    let mut tail: Vec<String> = lines
        .into_iter()
        .filter(|l| !l.trim().is_empty() && !is_transient_failure(l))
        .map(|l| clamp_chars(&l, TAIL_CHARS))
        .collect();
    if tail.len() > TAIL_LINES {
        tail.drain(..tail.len() - TAIL_LINES);
    }
    tail
}

/// 一時的な失敗の行か（#552 案 2）。打ち間違い・存在しないコマンド・シェルの使用法
/// エラーは「いま何をしているか」ではないので命名の材料から落とす。
/// テストの red やビルドエラーのような**作業の結果**は落とさない
/// （`error` `failed` 単体では判定しない）
pub fn is_transient_failure(line: &str) -> bool {
    let lower = line.to_lowercase();
    const NEEDLES: &[&str] = &[
        // シェル・OS（英語ロケール）
        "command not found",
        "no such file or directory",
        "permission denied",
        "operation not permitted",
        "not a git repository",
        "no matches found",
        "bad substitution",
        "event not found",
        "syntax error near unexpected token",
        // よくある CLI の使用法エラー
        "unknown command",
        "unknown option",
        "unrecognized option",
        "invalid option",
        "illegal option",
        "did you mean",
        // 日本語ロケールのシェル・coreutils
        "コマンドが見つかりません",
        "そのようなファイルやディレクトリはありません",
        "許可がありません",
        "権限がありません",
    ];
    if NEEDLES.iter().any(|n| lower.contains(n)) {
        return true;
    }
    // `usage: cmd ...` / `Usage:` は誤用時のヘルプ表示
    let trimmed = lower.trim_start();
    trimmed.starts_with("usage:") || trimmed.starts_with("使い方:")
}

/// 素材に載せる実行状態（#552 案 2）。直前のコマンドが失敗しただけの `failed` は
/// 「いま何をしているか」ではないので `idle` と同一視する。
/// これにより**打ち間違い 1 回では素材指紋が変わらず、リネームも発火しない**
/// （失敗そのものはタブバーの赤ドット + `N fail` が既に伝えている）
pub fn material_state(state: CommandState) -> &'static str {
    match state {
        CommandState::Unknown => "unknown",
        CommandState::Running => "running",
        CommandState::Idle | CommandState::Failed(_) => "idle",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #722: Windows で AI 命名が一度も走らなかったのは、この解決がログインシェル経由の
    /// `command -v claude` 直呼びで、`SHELL` も `/bin/sh` も無い Windows では起動に失敗し、
    /// 静かに `None` へ化けていたため。探索を B16 へ委ねたので、**この関数自身に
    /// OS 分岐が無い**ことを型で示す（探索結果を注入して両プラットフォームぶん検査する）
    #[test]
    fn claudeの解決は探索結果をそのまま使い実在するものだけ返す() {
        let found = |p: &'static str| move || Some(p.to_string());
        let exists = |want: &'static str| move |p: &Path| p == Path::new(want);

        // Windows のシム（.cmd）でも .exe でも、B16 が返した値をそのまま採る
        let win = resolve_claude(
            false,
            None,
            &found("C:\\Users\\u\\.local\\bin\\claude.exe"),
            &exists("C:\\Users\\u\\.local\\bin\\claude.exe"),
        );
        assert_eq!(
            win.as_deref(),
            Some(Path::new("C:\\Users\\u\\.local\\bin\\claude.exe"))
        );
        let mac = resolve_claude(
            false,
            None,
            &found("/opt/homebrew/bin/claude"),
            &exists("/opt/homebrew/bin/claude"),
        );
        assert_eq!(mac.as_deref(), Some(Path::new("/opt/homebrew/bin/claude")));

        // 探索が空振り（claude 未導入）→ None。呼び出し側はヒューリスティックへ落ちる
        assert_eq!(resolve_claude(false, None, &|| None, &|_| true), None);
        // 見つかったのに実ファイルでない（シェル関数・壊れたシム）も採らない
        assert_eq!(
            resolve_claude(false, None, &found("/opt/homebrew/bin/claude"), &|_| false),
            None
        );
    }

    #[test]
    fn セルフテストと明示指定は探索より先に効く() {
        // セルフテスト中は実 LLM を呼ばない。探索すら走らせない
        let looked_up = std::cell::Cell::new(false);
        let plan = resolve_claude(
            true,
            Some(OsString::from("C:\\bin\\claude.exe")),
            &|| {
                looked_up.set(true);
                None
            },
            &|_| true,
        );
        assert_eq!(plan, None);
        assert!(!looked_up.get(), "セルフテスト中に探索を走らせない");

        // 明示指定があれば探索しない
        let explicit = resolve_claude(
            false,
            Some(OsString::from("/tmp/fake-claude")),
            &|| panic!("明示指定があるのに探索した"),
            &|_| true,
        );
        assert_eq!(explicit.as_deref(), Some(Path::new("/tmp/fake-claude")));

        // 明示指定が実在しないときは探索へ落とさない
        // （差し替えたつもりで本物の claude が動く事故を防ぐ）
        let missing = resolve_claude(
            false,
            Some(OsString::from("/tmp/does-not-exist")),
            &|| panic!("明示指定があるのに探索した"),
            &|_| false,
        );
        assert_eq!(missing, None);
    }

    /// 偽 claude を書く（#758）。実 CLI は起こさない（`.agent/conventions.md`
    /// 「テストの書き先は本番の外」）。`mode`:
    ///
    /// - `"reject-strict"`: **古い CLI 相当**。`--strict-mcp-config` を渡されたら
    ///   使い方エラー（非ゼロ終了）。渡されなければ命名 JSON を返す
    /// - `"accept"`: どちらでも命名 JSON を返す
    /// - `"always-fail"`: 何を渡しても非ゼロ終了（リミット・認証切れ相当）
    ///
    /// 返すのは (偽 claude のパス, 渡された引数のログ)。呼ばれるたびに 1 行増える。
    /// Windows は**バッチ経由の起動を実機で確かめられない**ので、この形のテストは
    /// unix だけに置く（学習の規則そのものは下の `run_learning_strict` の
    /// テストが両プラットフォームで拘束する）
    #[cfg(unix)]
    fn write_fake_claude(dir: &Path, mode: &str) -> (PathBuf, PathBuf) {
        let bin = dir.join("claude");
        let log = dir.join("args.log");
        let script = r#"#!/bin/sh
echo "$@" >> 'ARGS_LOG'
cat >/dev/null
for a in "$@"; do
  if [ "$a" = "--strict-mcp-config" ]; then
    STRICT_BRANCH
  fi
done
TAIL
"#
        .replace("ARGS_LOG", &log.display().to_string())
        .replace(
            "STRICT_BRANCH",
            if mode == "reject-strict" {
                "exit 2"
            } else {
                ":"
            },
        )
        .replace(
            "TAIL",
            if mode == "always-fail" {
                "exit 3"
            } else {
                r#"printf '%s\n' '{"tab":"偽命名","panes":{"3":"偽ペイン"}}'"#
            },
        );
        std::fs::write(&bin, script).expect("偽 claude を書ける");
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755))
            .expect("偽 claude に実行権を付けられる");
        (bin, log)
    }

    /// テスト用の一時ディレクトリ（本番の data dir・ホームには触らない）。
    /// スコープを抜けると panic でも消える（#1312 の器。手書きの後始末は assert が
    /// 落ちた回に届かず `tako-758-…` が残っていた = #1666）
    #[cfg(unix)]
    fn temp_dir_for(name: &str) -> tako_core::test_residue::ScratchDir {
        tako_core::test_residue::ScratchDir::new(&format!("autorename-758-{name}"))
    }

    #[cfg(unix)]
    fn arg_lines(log: &Path) -> Vec<String> {
        std::fs::read_to_string(log)
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    /// 偽 claude を起こすテストを 1 本ずつにする（#1748）。**起こすテストは必ずこれを取る**
    /// （番犬 `crates/tako-control/tests/issue1748_fake_claude_serial_watchdog.rs`）。
    ///
    /// macOS の std は `Stdio::piped()` のパイプを `pipe()` → `FD_CLOEXEC` の 2 手で作る
    /// （原子的に作る `pipe2` が無い）。その隙間に**別スレッドの spawn** が来ると、子は
    /// そのパイプを CLOEXEC 無しで受け継ぎ、exec 後も握り続ける。上限のテストの孫
    /// （30 秒眠る）が兄弟テストの stdout の書き込み側を受け継ぐと、兄弟の読み出しは
    /// 孫が死ぬまで EOF を見ず、[`READ_GRACE`] で [`ClaudeRun::Failed`] に落ちる
    /// = `run_claude_with(..).is_some()` が偽。起こす瞬間が重ならなければ受け継ぎは起きない
    #[cfg(unix)]
    fn fake_claude_lock() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        // 兄弟が panic しても直列のまま続ける（poison で連鎖して落とさない）
        LOCK.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// 上限のテストの孫を止める（#1748）。孫は 30 秒眠るので、止めないとテストプロセスより
    /// 長生きし、生まれた瞬間に受け継いだ fd（並行する別モジュールのテストのパイプ）を
    /// 30 秒握り続ける。止める相手は偽 claude が書き残した pid だけ（名前一致で撃たない）。
    /// pid は 1 行に 1 つ（偽 claude を 2 回起こすテストは孫も 2 つ残す = #1705）
    #[cfg(unix)]
    struct StopGrandchild(PathBuf);

    #[cfg(unix)]
    impl Drop for StopGrandchild {
        fn drop(&mut self) {
            // 孫を起こす前に打ち切られた回は pid が無い = 止める相手も居ない
            let pids = std::fs::read_to_string(&self.0).unwrap_or_default();
            for pid in pids.lines().filter_map(|s| s.trim().parse::<u32>().ok()) {
                let _ = tako_control::platform::process::terminate(pid, true);
            }
        }
    }

    /// 受け入れ 2（#758）: **フラグを拒否する古い CLI でも自動命名が黙って無効化されない**。
    /// フラグ無しで 1 回だけ再試行して成功し、2 回目以降は再試行が走らない
    #[test]
    #[cfg(unix)]
    fn 古いclaudeがフラグを拒否してもフォールバックで命名できる() {
        let _serial = fake_claude_lock();
        let dir = temp_dir_for("reject");
        let (bin, log) = write_fake_claude(&dir, "reject-strict");
        let state = AtomicU8::new(StrictMcp::Unknown as u8);

        let plan = run_claude_with(&state, false, &bin, &materials(), Lang::Ja)
            .expect("フォールバックで命名できる（黙って無効化されない）");
        assert_eq!(plan.tab.as_deref(), Some("偽命名"));
        assert_eq!(plan.panes, vec![(3, "偽ペイン".to_string())]);
        let calls = arg_lines(&log);
        assert_eq!(
            calls.len(),
            2,
            "フラグ付き → フラグ無しの 2 回のはず: {calls:?}"
        );
        assert!(
            calls[0].contains(STRICT_MCP_FLAG),
            "1 回目は付ける: {calls:?}"
        );
        assert!(
            !calls[1].contains(STRICT_MCP_FLAG),
            "再試行は外す: {calls:?}"
        );
        assert_eq!(StrictMcp::load(&state), StrictMcp::Unsupported);

        // 2 回目以降はフラグ無しの 1 回だけ（余計な再試行は初回だけ）
        let plan = run_claude_with(&state, false, &bin, &materials(), Lang::Ja);
        assert!(plan.is_some());
        let calls = arg_lines(&log);
        assert_eq!(calls.len(), 3, "2 回目に再試行が走っている: {calls:?}");
        assert!(
            !calls[2].contains(STRICT_MCP_FLAG),
            "学習後に付け直さない: {calls:?}"
        );
    }

    /// 受け入れ 2（#758）: フラグを受け付ける CLI では 2 回目以降もフラグ付きのままで、
    /// 再試行は 1 度も走らない
    #[test]
    #[cfg(unix)]
    fn フラグが通るclaudeでは再試行せず付けたままになる() {
        let _serial = fake_claude_lock();
        let dir = temp_dir_for("accept");
        let (bin, log) = write_fake_claude(&dir, "accept");
        let state = AtomicU8::new(StrictMcp::Unknown as u8);

        for _ in 0..3 {
            assert!(run_claude_with(&state, false, &bin, &materials(), Lang::Ja).is_some());
        }
        let calls = arg_lines(&log);
        assert_eq!(calls.len(), 3, "1 回の命名につき 1 回の起動: {calls:?}");
        assert!(
            calls.iter().all(|c| c.contains(STRICT_MCP_FLAG)),
            "全てフラグ付きのはず: {calls:?}"
        );
        assert_eq!(StrictMcp::load(&state), StrictMcp::Supported);

        // A/B（`TAKO_758_LEGACY=1` 相当）: 旧経路はフラグを一切付けない
        let (legacy_bin, legacy_log) = write_fake_claude(&dir, "accept");
        assert!(run_claude_with(&state, true, &legacy_bin, &materials(), Lang::Ja).is_some());
        let legacy_calls = arg_lines(&legacy_log);
        assert_eq!(
            legacy_calls.len(),
            4,
            "同じログへ 4 行目が付く: {legacy_calls:?}"
        );
        assert!(
            !legacy_calls[3].contains(STRICT_MCP_FLAG),
            "legacy でフラグを付けている: {legacy_calls:?}"
        );
    }

    /// エッジ（#758）: claude が何をしても失敗する（リミット・認証切れ相当）なら
    /// 従来どおり `None` = ヒューリスティックへ落ちる。学習もしないので次回また速い側から試す
    #[test]
    #[cfg(unix)]
    fn どちらでも失敗するなら従来どおりヒューリスティックへ落ちる() {
        let _serial = fake_claude_lock();
        let dir = temp_dir_for("fail");
        let (bin, log) = write_fake_claude(&dir, "always-fail");
        let state = AtomicU8::new(StrictMcp::Unknown as u8);

        assert_eq!(
            run_claude_with(&state, false, &bin, &materials(), Lang::Ja),
            None
        );
        assert_eq!(
            StrictMcp::load(&state),
            StrictMcp::Unknown,
            "失敗で学習しない"
        );
        let calls = arg_lines(&log);
        assert_eq!(
            calls,
            vec![
                format!("-p --model {MODEL} {STRICT_MCP_FLAG}"),
                format!("-p --model {MODEL}"),
            ]
        );

        // claude が PATH に無い（実在しないパス）= 起動失敗も従来どおり None。
        // 引数の綴りとは無関係なので再試行もしない
        let missing = dir.join("does-not-exist");
        assert_eq!(
            run_claude_with(&state, false, &missing, &materials(), Lang::Ja),
            None
        );
        assert_eq!(arg_lines(&log).len(), 2, "起動失敗で再試行している");
    }

    /// #1705: **非ゼロ終了は終了コードだけで決まる**。stdout の書き込み側を別のプロセスが
    /// 握ったまま（= 並行する spawn の子へパイプが漏れた状態。#1748）でも、出力が閉じるのを
    /// 待たずに `NonZero` = 再試行する側へ入る。修正前はここで `READ_GRACE`（10 秒）待って
    /// `Failed` へ落ち、再試行が走らず引数ログが 1 行になっていた（#1705 の負荷の下の失敗と同じ形）。
    /// 漏れを負荷で待たず、握る孫を偽 claude 自身に残させて決定的に作る
    #[test]
    #[cfg(unix)]
    fn 出力を握る孫が居ても非ゼロ終了なら再試行する側へ入る() {
        let _serial = fake_claude_lock();
        let dir = temp_dir_for("held");
        let bin = dir.join("claude");
        let log = dir.join("args.log");
        let pid_log = dir.join("grandchild.pid");
        // 孫（`sleep 30`）が stdout を握ったまま、偽 claude 自身はすぐ非ゼロで終わる。
        // 2 回起こされるので孫の pid は追記で残させる
        std::fs::write(
            &bin,
            format!(
                "#!/bin/sh\necho \"$@\" >> '{}'\ncat >/dev/null\nsleep 30 &\necho $! >> '{}'\nexit 3\n",
                log.display(),
                pid_log.display()
            ),
        )
        .expect("孫を残す偽 claude を書ける");
        let grandchildren = StopGrandchild(pid_log);
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755))
                .expect("実行権を付けられる");
        }
        let state = AtomicU8::new(StrictMcp::Unknown as u8);

        assert_eq!(
            run_claude_with(&state, false, &bin, &materials(), Lang::Ja),
            None
        );
        assert_eq!(
            StrictMcp::load(&state),
            StrictMcp::Unknown,
            "失敗で学習しない"
        );
        // 起動の記録は偽 claude が終わる前に書かれ、終わったことは `try_wait` で見ている
        // = 返った時点で 2 行そろっている（時間で待たない）
        assert_eq!(
            arg_lines(&log),
            vec![
                format!("-p --model {MODEL} {STRICT_MCP_FLAG}"),
                format!("-p --model {MODEL}"),
            ],
            "非ゼロ終了が出力待ちの打ち切り（Failed）に化けて再試行していない"
        );

        // pid の置き場ごと消す前に孫を止める（`上限に当たった起動は…` と同じ順番）
        drop(grandchildren);
    }

    /// エッジ（#758）: **上限に当たった起動は [`ClaudeRun::Failed`]**（再試行しない側）。
    /// ここを `NonZero` と取り違えると、上限まで待ったあとにもう一度上限まで待つ。
    /// 実際に子を起こして上限を当て、打ち切りと後始末まで見る
    #[test]
    #[cfg(unix)]
    fn 上限に当たった起動は再試行しない側になる() {
        let _serial = fake_claude_lock();
        let dir = temp_dir_for("timeout");
        let bin = dir.join("claude");
        let log = dir.join("args.log");
        let grandchild_pid = dir.join("grandchild.pid");
        // 孫（30 秒眠って、印を置いてから終わる）が stdout を握ったまま残る形。背景で起こして pid を
        // 残すのは後始末のため（#1748）で、`wait` で待つので偽 claude 自身は上限まで返らない
        let let_go = dir.join("grandchild.done");
        std::fs::write(
            &bin,
            format!(
                "#!/bin/sh\necho \"$@\" >> '{log}'\ncat >/dev/null\n\
                 {{ sleep 30 & echo $! >> '{pid}'; wait; : > '{done}'; }} &\n\
                 echo $! >> '{pid}'\nwait\n",
                log = log.display(),
                pid = grandchild_pid.display(),
                done = let_go.display()
            ),
        )
        .expect("眠る偽 claude を書ける");
        let grandchild = StopGrandchild(grandchild_pid);
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755))
                .expect("実行権を付けられる");
        }

        let limit = Duration::from_secs(2);
        let started = Instant::now();
        let run = spawn_claude(&bin, "prompt", true, limit);
        let waited = started.elapsed();
        assert_eq!(run, ClaudeRun::Failed, "打ち切りが非ゼロ終了に化けている");
        assert!(
            waited >= limit,
            "上限まで待たずに失敗している（{waited:?}）"
        );
        // 孫が stdout を手放す前に返っている。`join` で待つ実装は孫が終わるまで返らないので、
        // 必ず印の後に返る（順序で見る。所要の上は測らない = #3167）
        assert!(
            !let_go.exists(),
            "上限で打ち切っていない（{waited:?} 待った = 孫が stdout を手放すまで返らなかった）"
        );
        // 起動回数は「2 回目が無い」だけを見る。**1 回目が何行書けたかは測らない**
        // （負荷が高いと偽 CLI が `echo` へ到達する前に kill されるので、
        // ちょうど 1 行を期待すると時間の当てずっぽうになる = #1167 / #1220 の規約）
        let calls = arg_lines(&log);
        assert!(calls.len() <= 1, "打ち切りなのに再試行している: {calls:?}");

        // pid の置き場ごと消す前に孫を止める（置き場の `dir` はスコープの終わりで消える。
        // panic の巻き戻しでも後に宣言した `grandchild` が先に落ちるので順番は同じ）
        drop(grandchild);
    }

    /// `run_learning_strict` を偽の起動結果で回し、(結果, 渡した strict の並び) を返す
    fn drive(
        state: &AtomicU8,
        legacy: bool,
        replies: Vec<ClaudeRun>,
    ) -> (Option<String>, Vec<bool>) {
        let replies = std::cell::RefCell::new(std::collections::VecDeque::from(replies));
        let calls = std::cell::RefCell::new(Vec::new());
        let out = run_learning_strict(state, legacy, &mut |strict| {
            calls.borrow_mut().push(strict);
            replies
                .borrow_mut()
                .pop_front()
                .expect("起動回数が想定より多い")
        });
        (out, calls.into_inner())
    }

    /// 学習の規則（#758）を両プラットフォームで拘束する。
    /// **非ゼロ終了だけ**が再試行の引き金で、再試行が通ったときにだけ学習する
    #[test]
    fn フラグの学習は非ゼロ終了のときだけ再試行する() {
        let unknown = || AtomicU8::new(StrictMcp::Unknown as u8);

        // 古い CLI: フラグ付き → 非ゼロ、フラグ無し → 通る。以後フラグを付けない
        let state = unknown();
        let (out, calls) = drive(
            &state,
            false,
            vec![ClaudeRun::NonZero, ClaudeRun::Ok("plain".into())],
        );
        assert_eq!(out.as_deref(), Some("plain"));
        assert_eq!(calls, vec![true, false]);
        assert_eq!(StrictMcp::load(&state), StrictMcp::Unsupported);
        let (_, calls) = drive(&state, false, vec![ClaudeRun::Ok("plain".into())]);
        assert_eq!(calls, vec![false], "学習後に再試行が走っている");

        // 通る CLI: 1 回で決まり、以後も付けたまま。学習後の非ゼロ終了では再試行しない
        let state = unknown();
        let (out, calls) = drive(&state, false, vec![ClaudeRun::Ok("strict".into())]);
        assert_eq!(out.as_deref(), Some("strict"));
        assert_eq!(calls, vec![true]);
        assert_eq!(StrictMcp::load(&state), StrictMcp::Supported);
        let (out, calls) = drive(&state, false, vec![ClaudeRun::NonZero]);
        assert_eq!(out, None);
        assert_eq!(calls, vec![true], "学習済みなのに再試行した");
        assert_eq!(StrictMcp::load(&state), StrictMcp::Supported);

        // 打ち切り・起動失敗はフラグと無関係なので再試行しない（上限のぶん二重に待たせない）
        let state = unknown();
        let (out, calls) = drive(&state, false, vec![ClaudeRun::Failed]);
        assert_eq!(out, None);
        assert_eq!(calls, vec![true]);
        assert_eq!(
            StrictMcp::load(&state),
            StrictMcp::Unknown,
            "打ち切りで速い経路を諦めている"
        );

        // フラグ無しでも失敗 = フラグのせいだと決められない。学習せず次回もフラグから試す
        let state = unknown();
        let (out, calls) = drive(&state, false, vec![ClaudeRun::NonZero, ClaudeRun::NonZero]);
        assert_eq!(out, None);
        assert_eq!(calls, vec![true, false]);
        assert_eq!(StrictMcp::load(&state), StrictMcp::Unknown);
        let (_, calls) = drive(
            &state,
            false,
            vec![ClaudeRun::NonZero, ClaudeRun::Ok("plain".into())],
        );
        assert_eq!(
            calls,
            vec![true, false],
            "一時的な失敗で速い経路を捨てている"
        );

        // A/B: legacy はフラグを一切付けず、学習もしない
        let state = unknown();
        let (out, calls) = drive(&state, true, vec![ClaudeRun::Ok("legacy".into())]);
        assert_eq!(out.as_deref(), Some("legacy"));
        assert_eq!(calls, vec![false]);
        assert_eq!(StrictMcp::load(&state), StrictMcp::Unknown);
    }

    /// #722 の受け入れ 2: **実 claude を呼ぶ** e2e。AI 経路が実際に走り、
    /// ヒューリスティックとは違う名前が返ることを確かめる。
    /// 認証と課金が要るので既定では走らせない:
    ///
    /// ```text
    /// cargo test -p tako-app --bin tako-app -- --ignored --nocapture ai命名
    /// ```
    #[test]
    #[ignore = "実 claude CLI を呼ぶ（認証必須・課金あり）"]
    fn ai命名が実claudeで走りヒューリスティックと異なる名前になる() {
        let bin = claude_bin().expect("claude を解決できない（#722 の回帰）");
        println!("解決した claude: {}", bin.display());
        let m = materials();
        let ai = generate(&m);
        let heuristic = heuristic_plan(&m);
        println!("AI 経路        = {ai:?}");
        println!("ヒューリスティック = {heuristic:?}");
        assert!(
            ai.tab.is_some() || !ai.panes.is_empty(),
            "名前が 1 つも返っていない"
        );
        assert_ne!(
            ai, heuristic,
            "AI 経路が走らずヒューリスティックへ落ちている（#722 の回帰）"
        );
    }

    fn materials() -> TabMaterials {
        TabMaterials {
            tab: 1,
            rename_tab: true,
            panes: vec![
                PaneMaterials {
                    pane: 3,
                    role: None,
                    osc_title: Some("tako — cargo test".into()),
                    cwd: Some("/Users/x/Documents/tako".into()),
                    state: "running",
                    tail: vec!["running 36 tests".into()],
                },
                PaneMaterials {
                    pane: 5,
                    role: Some("dev-server".into()),
                    osc_title: None,
                    cwd: Some("/Users/x/web/app".into()),
                    state: "idle",
                    tail: Vec::new(),
                },
            ],
        }
    }

    #[test]
    fn 応答のパースは素材外のidを捨て上限へ丸める() {
        let m = materials();
        let plan = parse_plan(
            "前置きの説明\n{\"tab\":\"tako テスト\",\"panes\":{\"3\":\"cargo test\",\"99\":\"無関係\",\"5\":\"\"}}\n後置き",
            &m,
            Lang::Ja,
        )
        .unwrap();
        assert_eq!(plan.tab.as_deref(), Some("tako テスト"));
        assert_eq!(plan.panes, vec![(3, "cargo test".into())]);
        // 上限超えは切り詰め
        let long = format!("{{\"tab\":\"{}\"}}", "あ".repeat(40));
        let plan = parse_plan(&long, &m, Lang::Ja).unwrap();
        assert_eq!(plan.tab.as_deref().map(|t| t.chars().count()), Some(16));
        // JSON が無い・空の応答は None
        assert_eq!(parse_plan("名前は付けられません", &m, Lang::Ja), None);
        assert_eq!(parse_plan("{\"panes\":{}}", &m, Lang::Ja), None);
    }

    #[test]
    fn タブが手動リネーム済みならタブ名は採用しない() {
        let mut m = materials();
        m.rename_tab = false;
        let plan = parse_plan(
            "{\"tab\":\"勝手な名前\",\"panes\":{\"3\":\"x\"}}",
            &m,
            Lang::Ja,
        )
        .unwrap();
        assert_eq!(plan.tab, None);
        let plan = heuristic_plan(&m);
        assert_eq!(plan.tab, None);
    }

    #[test]
    fn ヒューリスティックはoscタイトル優先でcwdへ落ちる() {
        let plan = heuristic_plan(&materials());
        assert_eq!(
            plan.panes,
            vec![
                (3, "tako — cargo test".into()),
                (5, "app".into()), // cwd の末尾ディレクトリ名
            ]
        );
        assert_eq!(plan.tab.as_deref(), Some("tako — cargo tes")); // タブ上限 16 文字
    }

    /// Windows 形の素材（**#760 問題 1**）。コンソールタイトルはシェル / psmux **自身**の
    /// フルパスなので、素通しすると `MAX_TAB_TITLE` で切った `C:\Program Files` /
    /// `C:\Users\<winuser>\A` が**全タブ同じ名前**になる（9/9 の実機レビューでは
    /// これが初回起動の第一印象そのものになっていた）。cwd 由来の名前へ落とす
    #[test]
    fn ヒューリスティックはシェルの実行ファイルパスを素材にしない() {
        let psmux = [
            r"C:\Users\winuser\AppData\Local\Microsoft\WinGet\Packages",
            r"marlocarlo.psmux_Microsoft.Winget.Source_8wekyb3d8bbwe",
            "tmux.exe",
        ]
        .join("\\");
        let m = TabMaterials {
            tab: 7,
            rename_tab: true,
            panes: vec![
                PaneMaterials {
                    pane: 1,
                    role: None,
                    osc_title: Some(r"C:\Program Files\PowerShell\7\pwsh.exe".into()),
                    cwd: Some(r"C:\Users\winuser\proj".into()),
                    state: "unknown",
                    tail: Vec::new(),
                },
                PaneMaterials {
                    pane: 2,
                    role: None,
                    osc_title: Some(psmux),
                    cwd: Some(r"C:\Users\winuser\dev\tako".into()),
                    state: "unknown",
                    tail: Vec::new(),
                },
            ],
        };
        let plan = heuristic_plan(&m);
        assert_eq!(
            plan.panes,
            vec![(1, "proj".into()), (2, "tako".into())],
            "OSC タイトル（シェル / psmux の実行ファイルパス）がそのまま名前になっている"
        );
        assert_eq!(plan.tab.as_deref(), Some("proj"));
        assert_ne!(
            plan.panes[0].1, plan.panes[1].1,
            "2 枚のタブが同じ名前 = タブ名が識別に使えない（#760 の症状）"
        );
        for (_, name) in &plan.panes {
            assert!(
                !name.contains('\\') && !name.contains('/') && !name.ends_with(".exe"),
                "実行ファイルパスの断片が名前に残っている: {name}"
            );
        }
    }

    /// 関門は**シェル自身**だけを捨て、作業内容を表すタイトルは巻き添えにしない（#760）。
    /// macOS 形（OSC 7 / 133 が入る）の素材が従来どおりなのは
    /// `ヒューリスティックはoscタイトル優先でcwdへ落ちる` が固定している
    #[test]
    fn 関門はシェル以外のoscタイトルを巻き添えにしない() {
        for keep in [
            "tako — cargo test",
            "cargo test",
            "vim src/main.rs",
            "~/dev/tako",
            r"C:\work\build.bat",
            "npm run dev",
        ] {
            assert_eq!(shell_exe_material(keep), None, "`{keep}` を捨てている");
        }
        for (title, want) in [
            (r"C:\Program Files\PowerShell\7\pwsh.exe", "pwsh"),
            (r"C:\WINDOWS\system32\cmd.exe", "cmd"),
            ("PWSH.EXE", "pwsh"),
            ("/bin/zsh", "zsh"),
            ("/opt/homebrew/bin/tmux", "tmux"),
            ("bash", "bash"),
        ] {
            assert_eq!(
                shell_exe_material(title),
                Some(want),
                "`{title}` を素通ししている"
            );
        }
    }

    /// エッジ（#760）: ① タイトルが空 ② タイトルを捨てたが cwd も無い
    /// ③ cwd がルートだけ ④ 手動リネーム済みのタブ名は作らない
    #[test]
    fn 関門はエッジで名前を捏造しない() {
        let tab = |title: Option<&str>, cwd: Option<&str>, rename_tab: bool| TabMaterials {
            tab: 1,
            rename_tab,
            panes: vec![PaneMaterials {
                pane: 1,
                role: None,
                osc_title: title.map(str::to_string),
                cwd: cwd.map(str::to_string),
                state: "unknown",
                tail: Vec::new(),
            }],
        };
        let pwsh = r"C:\Program Files\PowerShell\7\pwsh.exe";
        // ① 空白だけのタイトルは従来どおり cwd へ落ちる
        let plan = heuristic_plan(&tab(Some("   "), Some(r"C:\Users\winuser\proj"), true));
        assert_eq!(plan.tab.as_deref(), Some("proj"));
        // ② 捨てたあと cwd も無ければ、そのペインには触らない
        let plan = heuristic_plan(&tab(Some(pwsh), None, true));
        assert!(plan.panes.is_empty() && plan.tab.is_none());
        // ③ ルートはディレクトリ名にならない
        for root in [r"C:\", "/", r"C:/", r"\\"] {
            assert!(
                heuristic_plan(&tab(None, Some(root), true))
                    .panes
                    .is_empty(),
                "ルート `{root}` から名前を作った"
            );
        }
        // ④ 手動リネーム済みのタブ名は作らない（ペイン名は作る）
        let plan = heuristic_plan(&tab(Some(pwsh), Some(r"C:\Users\winuser\proj"), false));
        assert_eq!(plan.tab, None);
        assert_eq!(plan.panes, vec![(1, "proj".into())]);
    }

    #[test]
    fn プロンプトは素材と形式指定を含む() {
        let prompt = build_prompt(&materials(), Lang::Ja);
        assert!(prompt.contains("cargo test"));
        assert!(prompt.contains("\"pane\":3") || prompt.contains("\"pane\": 3"));
        assert!(prompt.contains("JSON"));
        // タブ名不要の指定が伝わる
        let mut m = materials();
        m.rename_tab = false;
        assert!(build_prompt(&m, Lang::Ja).contains("タブ名は不要"));
    }

    /// #552 案 3: 生成言語は UI 言語に固定する（プロンプト側の指定）
    #[test]
    fn プロンプトは出力言語と失敗の扱いをui言語で指定する() {
        let ja = build_prompt(&materials(), Lang::Ja);
        assert!(ja.contains("日本語"), "{ja}");
        assert!(ja.contains("簡体字"), "簡体字の禁止を明示する: {ja}");
        assert!(ja.contains("command not found"), "一時的失敗の除外: {ja}");

        let en = build_prompt(&materials(), Lang::En);
        assert!(en.contains("English only"), "{en}");
        assert!(en.contains("never use CJK"), "{en}");
        assert!(en.contains("command not found"), "{en}");
        // 英語 UI のプロンプトに日本語が混ざっていない（素材の JSON 部分を除く）
        let instructions = en.split("{\"panes\"").next().unwrap_or(&en);
        assert!(
            !instructions.chars().any(|c| matches!(c,
                '\u{3040}'..='\u{30FF}' | '\u{4E00}'..='\u{9FFF}')),
            "英語 UI の指示文に日本語が残っている: {instructions}"
        );
    }

    /// #552 案 3: 日本語 UI に簡体字が混ざったら、置換できるものは置換し、
    /// できないものは名前ごと捨てる（実観測は `开発`）
    #[test]
    fn 日本語uiでは簡体字を日本語字体へ寄せ残れば名前を捨てる() {
        // 置換で救えるケース（Issue で実観測された `开発`）
        assert_eq!(sanitize_title("开発", Lang::Ja).as_deref(), Some("開発"));
        assert_eq!(
            sanitize_title("环境検証", Lang::Ja).as_deref(),
            Some("環境検証")
        );
        // 置換表に無い中国語専用字が残る名前は採用しない
        assert_eq!(sanitize_title("这个任务", Lang::Ja), None);
        assert_eq!(sanitize_title("한글 작업", Lang::Ja), None);
        // 通常の日本語・英数・記号は素通し
        assert_eq!(
            sanitize_title(" cargo test 実行 ", Lang::Ja).as_deref(),
            Some("cargo test 実行")
        );
        assert_eq!(
            sanitize_title("tako — ビルド", Lang::Ja).as_deref(),
            Some("tako — ビルド")
        );
        // 英語 UI では CJK を含む名前を採用しない
        assert_eq!(sanitize_title("ビルド", Lang::En), None);
        assert_eq!(sanitize_title("开発", Lang::En), None);
        assert_eq!(
            sanitize_title("cargo build", Lang::En).as_deref(),
            Some("cargo build")
        );
        // 空・空白のみは None
        assert_eq!(sanitize_title("   ", Lang::Ja), None);
    }

    /// #552 案 3: 応答パースの段階で字種検査が効き、全滅なら None
    /// （呼び出し側がヒューリスティック命名へ落ちる）
    #[test]
    fn 字種検査に落ちたタイトルは採用されない() {
        let m = materials();
        let plan = parse_plan(
            "{\"tab\":\"开発环境\",\"panes\":{\"3\":\"这个\",\"5\":\"サーバ起動\"}}",
            &m,
            Lang::Ja,
        )
        .unwrap();
        assert_eq!(plan.tab.as_deref(), Some("開発環境"), "置換で救える");
        assert_eq!(
            plan.panes,
            vec![(5, "サーバ起動".into())],
            "救えない `这个` は落ちる"
        );
        // 全部落ちれば None（= ヒューリスティックへフォールバック）
        assert_eq!(
            parse_plan(
                "{\"tab\":\"这个\",\"panes\":{\"3\":\"删除缓存\"}}",
                &m,
                Lang::Ja
            ),
            None
        );
    }

    /// 置換表は 2 本の文字列の**位置対応**で成り立っているので、長さのズレ・
    /// 重複・自己対応（置換になっていない）を機械検査する
    #[test]
    fn 簡体字の置換表は左右が同じ長さで対応が正しい() {
        let simp: Vec<char> = SIMPLIFIED.chars().collect();
        let jp: Vec<char> = JAPANESE.chars().collect();
        assert_eq!(simp.len(), jp.len(), "左右の長さが違うと対応がずれる");
        let mut seen = std::collections::HashSet::new();
        for (i, (s, j)) in simp.iter().zip(jp.iter()).enumerate() {
            assert!(seen.insert(*s), "{s} が重複している（{i} 文字目）");
            assert_ne!(s, j, "{s} は置換になっていない");
            assert!(
                !jis_kanji::CP932_KANJI.contains(*s),
                "{s} は日本語の漢字集合にあるので置換対象にしない"
            );
            assert!(
                jis_kanji::CP932_KANJI.contains(*j),
                "{j} は日本語の漢字集合に無い（置換先として不適切）"
            );
        }
        // 実際に引ける
        assert_eq!(localize_han('开'), '開');
        assert_eq!(localize_han('あ'), 'あ', "対象外はそのまま");
    }

    /// 検査の**既知の限界**を仕様として固定する（#552）。日本語の漢字集合にも
    /// 存在する字だけで書かれた中国語（`那个` = すべて JIS X 0208 内）は
    /// 素通しする。狙いは「日本語の名前に簡体字が混ざる滑り」の遮断であって、
    /// 中国語判定ではない
    #[test]
    fn 字種検査は日本語漢字だけで書かれた中国語までは弾かない() {
        assert_eq!(sanitize_title("那个", Lang::Ja).as_deref(), Some("那个"));
        // 一方、簡体字専用の字が 1 つでもあれば落ちる
        assert_eq!(sanitize_title("这个", Lang::Ja), None);
    }

    fn signal(tab: u64, fingerprint: u64, named: bool) -> TabSignal {
        TabSignal {
            tab,
            fingerprint,
            named,
        }
    }

    #[test]
    fn tickは静穏と未処理と冷却を満たしたタブだけ発火する() {
        let mut renamer = AutoRenamer::new(true);
        let t0 = Instant::now();
        // 初回観測 → まだ発火しない
        assert!(renamer.tick(&[signal(1, 100, false)], t0).is_empty());
        // 静穏時間経過 → 発火
        assert_eq!(
            renamer.tick(&[signal(1, 100, false)], t0 + DEBOUNCE),
            vec![1]
        );
        // 同じ指紋には再発火しない
        assert!(renamer
            .tick(&[signal(1, 100, false)], t0 + DEBOUNCE * 2)
            .is_empty());
        // 指紋が変わると起点リセット → 静穏 + 冷却後に再発火（まだ名無し = 30 秒）
        let t1 = t0 + DEBOUNCE * 2;
        assert!(renamer.tick(&[signal(1, 200, false)], t1).is_empty());
        assert!(
            renamer
                .tick(&[signal(1, 200, false)], t1 + DEBOUNCE)
                .is_empty(),
            "クールダウン中は発火しない"
        );
        assert_eq!(
            renamer.tick(
                &[signal(1, 200, false)],
                t0 + FIRST_NAME_COOLDOWN + DEBOUNCE
            ),
            vec![1]
        );
        // 無効化中は何もしない
        renamer.enabled = false;
        assert!(renamer
            .tick(
                &[signal(1, 300, false)],
                t0 + FIRST_NAME_COOLDOWN * 2 + DEBOUNCE * 2
            )
            .is_empty());
    }

    /// **#552 案 1**: 命名済みタブの再命名は 5 分に 1 回まで。
    /// 名無しのタブは初回を待たされない（体験を壊さないための例外）
    #[test]
    fn 命名済みタブの再命名は5分に1回へ制限される() {
        let mut renamer = AutoRenamer::new(true);
        let t0 = Instant::now();
        // 初回: 名無しなので静穏だけで発火する（5 分待たない）
        assert!(renamer.tick(&[signal(1, 100, false)], t0).is_empty());
        assert_eq!(
            renamer.tick(&[signal(1, 100, false)], t0 + DEBOUNCE),
            vec![1],
            "名無しのタブは最初の命名を待たされない"
        );

        // 以後は命名済み。素材が変わっても 5 分たつまで発火しない
        let mut t = t0 + DEBOUNCE;
        for (i, step) in [30, 60, 120, 240].iter().enumerate() {
            let now = t0 + Duration::from_secs(*step);
            let fp = 200 + i as u64;
            assert!(renamer.tick(&[signal(1, fp, true)], now).is_empty());
            t = now + DEBOUNCE;
            assert!(
                renamer.tick(&[signal(1, fp, true)], t).is_empty(),
                "{step} 秒後（最小間隔 5 分の内側）に再命名が走った"
            );
        }
        // 直近の発火から 5 分経過 → 再命名が通る
        let after = t0 + DEBOUNCE + RENAME_MIN_INTERVAL;
        assert!(after > t);
        assert!(renamer.tick(&[signal(1, 900, true)], after).is_empty());
        assert_eq!(
            renamer.tick(&[signal(1, 900, true)], after + DEBOUNCE),
            vec![1],
            "5 分経てば再命名できる"
        );
    }

    /// **#760 問題 2**: シェル統合（OSC 7 / 133）が無いプラットフォームでは
    /// cwd / OSC タイトル / 実行状態が起動時の値のまま**一度も変わらない**ので、
    /// 指紋の変化だけを発火条件にすると命名はペインを開いた直後の 1 回
    /// （＝画面がまだ空で素材がほぼ無い時点）で終わる。凍ったままでも時間が経てば
    /// やり直し、ただし**毎 tick 揺れず**、表を使い切ったら静まる
    #[test]
    fn 素材が凍ったままでも時間が経てば命名をやり直す() {
        let mut renamer = AutoRenamer::new(true);
        let t0 = Instant::now();
        assert!(renamer.tick(&[signal(1, 100, false)], t0).is_empty());
        assert_eq!(
            renamer.tick(&[signal(1, 100, false)], t0 + DEBOUNCE),
            vec![1],
            "初回（名無し）の命名"
        );
        let first = t0 + DEBOUNCE;

        // 指紋が 1 ビットも変わらないまま 2 秒ごとに tick しても揺れない
        for i in 1..(STALE_RETRY_DELAYS[0].as_secs() / POLL_INTERVAL.as_secs()) {
            let at = first + POLL_INTERVAL * i as u32;
            assert!(
                renamer.tick(&[signal(1, 100, true)], at).is_empty(),
                "やり直しの時刻より前に発火した（{i} 回目の tick）"
            );
        }
        let r1 = first + STALE_RETRY_DELAYS[0];
        assert_eq!(
            renamer.tick(&[signal(1, 100, true)], r1),
            vec![1],
            "素材が凍ったままなので永久にやり直されない（#760 問題 2 の症状）"
        );
        let r2 = r1 + STALE_RETRY_DELAYS[1];
        assert!(renamer
            .tick(&[signal(1, 100, true)], r2 - Duration::from_secs(1))
            .is_empty());
        assert_eq!(renamer.tick(&[signal(1, 100, true)], r2), vec![1], "2 回目");
        let r3 = r2 + STALE_RETRY_DELAYS[2];
        assert!(renamer
            .tick(&[signal(1, 100, true)], r3 - Duration::from_secs(1))
            .is_empty());
        assert_eq!(renamer.tick(&[signal(1, 100, true)], r3), vec![1], "3 回目");

        // 表を使い切ったら、素材が動くまで静まる
        let long_after = r3 + Duration::from_secs(24 * 3600);
        assert!(
            renamer.tick(&[signal(1, 100, true)], long_after).is_empty(),
            "やり直しが止まらない（素材が動かないのに名前が変わり続ける）"
        );
        // 素材が動けば仕切り直し（やり直しの回数も戻る）
        assert!(renamer.tick(&[signal(1, 200, true)], long_after).is_empty());
        let moved = long_after + DEBOUNCE;
        assert_eq!(renamer.tick(&[signal(1, 200, true)], moved), vec![1]);
        assert_eq!(
            renamer.tick(&[signal(1, 200, true)], moved + STALE_RETRY_DELAYS[0]),
            vec![1],
            "素材が動いたのにやり直しの回数が仕切り直されていない"
        );
    }

    #[test]
    fn 閉じたタブの監視は捨てられる() {
        let mut renamer = AutoRenamer::new(true);
        let t0 = Instant::now();
        renamer.tick(&[signal(1, 100, false), signal(2, 200, false)], t0);
        renamer.tick(&[signal(2, 200, false)], t0 + Duration::from_secs(1));
        assert!(!renamer.watches.contains_key(&1));
        assert!(renamer.watches.contains_key(&2));
    }

    #[test]
    fn 末尾整形は空行を落とし行数と長さを絞る() {
        let lines: Vec<String> = (0..10)
            .map(|i| {
                if i % 2 == 0 {
                    format!("line-{i}-{}", "x".repeat(200))
                } else {
                    "   ".into()
                }
            })
            .collect();
        let tail = trim_tail(lines);
        assert_eq!(tail.len(), 5); // 空行 5 本を除いた残り
        assert!(tail.iter().all(|l| l.chars().count() <= TAIL_CHARS));
    }

    /// **#552 案 2**: 一時的な失敗は命名の材料にしない。
    /// 作業の結果としての失敗（テストの red 等）は材料に残す
    #[test]
    fn 一時的な失敗の行は素材から落ちる() {
        let dropped = [
            "zsh: command not found: claudee",
            "bash: cargoo: command not found",
            "cat: foo.txt: No such file or directory",
            "-bash: ./run.sh: Permission denied",
            "fatal: not a git repository (or any of the parent directories): .git",
            "error: unrecognized option '--fooo'",
            "usage: git [-v | --version] [-h | --help]",
            "zsh: no matches found: *.rss",
            "zsh: command not found: gti",
            "ls: そのようなファイルやディレクトリはありません",
        ];
        for line in dropped {
            assert!(is_transient_failure(line), "落とすべき行: {line}");
        }
        let kept = [
            "test result: FAILED. 3 passed; 2 failed",
            "error[E0308]: mismatched types",
            "warning: unused variable `x`",
            "Compiling tako-app v0.5.11",
            "1 test failed in src/lib.rs",
        ];
        for line in kept {
            assert!(!is_transient_failure(line), "残すべき行: {line}");
        }
        // trim_tail が実際に落とす
        let tail = trim_tail(vec![
            "cargo test".into(),
            "zsh: command not found: cargoo".into(),
            "test result: ok. 42 passed".into(),
        ]);
        assert_eq!(tail, vec!["cargo test", "test result: ok. 42 passed"]);
    }

    /// **#552 案 2**: 打ち間違い 1 回（Idle → Failed）では素材指紋が変わらないので
    /// リネームが発火しない。実行中（Running）は従来どおり区別する
    #[test]
    fn 失敗状態は素材上idleと同一視される() {
        assert_eq!(material_state(CommandState::Failed(127)), "idle");
        assert_eq!(material_state(CommandState::Idle), "idle");
        assert_eq!(material_state(CommandState::Running), "running");
        assert_eq!(material_state(CommandState::Unknown), "unknown");
        // 指紋（= 発火トリガー）が失敗の前後で同じであること
        let before = fingerprint(&material_state(CommandState::Idle));
        let after = fingerprint(&material_state(CommandState::Failed(1)));
        assert_eq!(
            before, after,
            "打ち間違いだけでリネームが発火してはならない"
        );
    }

    /// #2559: 命名の子へペインの識別・mod の起床条件・claude のセッションの印を渡さない。
    /// GUI をペインの中から起こし直すと GUI の env に残るので、起動形で必ず外す（GUI の env を
    /// 書き換えずに `get_envs` の「外す」印で見る）
    #[test]
    fn issue2559_命名の子へペインの識別とmodの起床条件を渡さない() {
        for strict in [true, false] {
            let command = claude_command(Path::new("claude"), strict);
            let removed: Vec<String> = command
                .get_envs()
                .filter(|(_, value)| value.is_none())
                .map(|(key, _)| key.to_string_lossy().into_owned())
                .collect();
            for key in [
                "TAKO_PANE_ID",
                "TAKO_TAB_ID",
                tako_core::claude_mod::CLI_ENV,
                "CLAUDECODE",
                "CLAUDE_CODE_SESSION_ID",
                "CLAUDE_CODE_CHILD_SESSION",
            ] {
                assert!(
                    removed.iter().any(|k| k == key),
                    "autorename.rs:{} の claude_command が {key} を外していない（strict={strict}）: {removed:?}",
                    line_of(&autorename_source(), "fn claude_command(")
                );
            }
        }
    }

    /// このファイルの本文（番犬はソースを走査する。#760）
    fn autorename_source() -> String {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/autorename.rs");
        std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("{} が読める: {e}", path.display()))
    }

    /// `needle` を含む最初の行（1 始まり）。無ければ走査が壊れているので落とす
    fn line_of(src: &str, needle: &str) -> usize {
        src.lines()
            .position(|l| l.contains(needle))
            .map(|i| i + 1)
            .unwrap_or_else(|| panic!("`{needle}` が無い（番犬の走査が空振りしている）"))
    }

    /// 関数の定義行（1 始まり）とその本体（列 0 の `}` まで）
    fn fn_body(src: &str, name: &str) -> (usize, String) {
        let head = format!("fn {name}(");
        let pub_head = format!("pub {head}");
        let idx = src
            .lines()
            .position(|l| {
                let t = l.trim_start();
                t.starts_with(&head) || t.starts_with(&pub_head)
            })
            .unwrap_or_else(|| panic!("{name}() の定義が無い（番犬の走査が空振りしている）"));
        let body = src
            .lines()
            .skip(idx)
            .take_while(|l| !l.starts_with('}'))
            .collect::<Vec<_>>()
            .join("\n");
        (idx + 1, body)
    }

    /// **番犬**（#760）: ヒューリスティック命名が OSC タイトルを「シェル自身 / 器の
    /// 実行ファイルか」の関門へ通していること。関門を外す・表から語を落とす・
    /// 判定を壊す、のどれをやっても **file:line 名指し**で落ちる。
    ///
    /// 走査が空振りしたまま緑になる形（本体が取れていない・表が空）も同じ検査で塞ぐ
    /// （数え違いが「見逃す」側へ倒れる検査は番犬にならない = `.agent/conventions.md`）
    #[test]
    fn ヒューリスティックはoscタイトルをシェル実行ファイルの関門へ通している() {
        const REL: &str = "crates/tako-app/src/autorename.rs";
        let src = autorename_source();
        let (line, body) = fn_body(&src, "heuristic_plan");

        // 走査の健全性（空振りで緑にならないこと）
        assert!(
            body.contains("osc_title") && body.lines().count() > 5,
            "{REL}:{line} heuristic_plan() の本体が取れていない（番犬の走査が壊れている）"
        );
        assert!(
            body.contains("shell_exe_material("),
            "{REL}:{line} heuristic_plan() が OSC タイトルを shell_exe_material() の関門へ\
             通していない（#760。Windows のコンソールタイトルはシェル / psmux 自身の\
             実行ファイルのフルパスなので、素通しすると全タブが同じ名前になる）"
        );

        let table = line_of(&src, "const SHELL_EXE_STEMS");
        assert!(
            SHELL_EXE_STEMS.len() >= 10,
            "{REL}:{table} SHELL_EXE_STEMS が空同然（番犬が何も守っていない）"
        );
        for required in ["pwsh", "powershell", "cmd", "tmux", "psmux", "bash", "zsh"] {
            assert!(
                SHELL_EXE_STEMS.contains(&required),
                "{REL}:{table} SHELL_EXE_STEMS から `{required}` が落ちている（#760。\
                 その実行ファイルパスがそのままタブ名になる）"
            );
        }

        // 表に載っている語は 1 つ残らず実際に捨てられる（表と判定がずれたら落とす）
        for stem in SHELL_EXE_STEMS {
            let m = TabMaterials {
                tab: 1,
                rename_tab: true,
                panes: vec![PaneMaterials {
                    pane: 1,
                    role: None,
                    osc_title: Some(format!(r"C:\Program Files\{stem}\{stem}.exe")),
                    cwd: Some(r"C:\Users\winuser\proj".into()),
                    state: "unknown",
                    tail: Vec::new(),
                }],
            };
            assert_eq!(
                heuristic_plan(&m).tab.as_deref(),
                Some("proj"),
                "{REL}:{line} `{stem}` の実行ファイルパスがそのままタブ名になっている（#760）"
            );
        }
    }

    /// **番犬**（#760 問題 2）: 素材が凍ったままのタブをやり直す仕掛けが
    /// `tick()` に残っていること。外すと file:line 名指しで落ちる
    #[test]
    fn tickは素材が凍ったタブのやり直しを持っている() {
        const REL: &str = "crates/tako-app/src/autorename.rs";
        let src = autorename_source();
        let line = line_of(&src, "pub fn tick(");
        // 文字列の有無ではなく**挙動**で見る（`let _ = stale_due;` のような
        // 参照だけ残す骨抜きをすり抜けさせない）
        let mut renamer = AutoRenamer::new(true);
        let t0 = Instant::now();
        renamer.tick(&[signal(1, 100, false)], t0);
        assert_eq!(
            renamer.tick(&[signal(1, 100, false)], t0 + DEBOUNCE),
            vec![1]
        );
        assert_eq!(
            renamer.tick(
                &[signal(1, 100, true)],
                t0 + DEBOUNCE + STALE_RETRY_DELAYS[0]
            ),
            vec![1],
            "{REL}:{line} tick() が素材の凍結（シェル統合の無いプラットフォーム）を\
             見ていない（#760。指紋の変化だけを発火条件にすると、命名はペインを開いた\
             直後の 1 回 = 画面がまだ空の時点で終わる）"
        );
        assert!(
            !STALE_RETRY_DELAYS.is_empty()
                && STALE_RETRY_DELAYS.windows(2).all(|w| w[0] <= w[1])
                && STALE_RETRY_DELAYS[0] >= RENAME_MIN_INTERVAL,
            "{}:{} STALE_RETRY_DELAYS が短い / 逆順（#552 の最小間隔 5 分を破る）",
            REL,
            line_of(&src, "const STALE_RETRY_DELAYS")
        );
    }

    /// #2462: AI 命名の上限の打ち切りで、npm の `claude.cmd` と同じ形（`.cmd` → cmd.exe → 孫）の孫まで
    /// 止まることの実測（Windows の実プロセス）。修正前は cmd.exe だけが止まり、孫が残った。
    ///
    /// 偽 claude（`.cmd`）は `ping -n 600` を孫として起こして居座る。見張り役のスレッドが一覧から
    /// 「このテストプロセスの子の cmd.exe の子の ping」を見つけ、**ハンドルを持ったまま**見張る
    /// （pid の再利用で偽の緑・赤を出さない = #2284）。上限は見張り役が孫を見つけるまでの幅で、比較には使わない
    #[cfg(windows)]
    mod issue2462 {
        use super::*;
        use std::ffi::c_void;
        use std::sync::mpsc;

        /// 打ち切りの上限（cmd.exe が ping を起こすまでの幅。状態待ちの上限）
        const LIMIT: Duration = Duration::from_secs(15);
        /// 止まるのを待つ上限（状態待ちの上限）
        const GONE_LIMIT: Duration = Duration::from_secs(60);

        type Handle = *mut c_void;
        const SYNCHRONIZE: u32 = 0x0010_0000;
        const PROCESS_TERMINATE: u32 = 0x0001;
        const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
        const WAIT_OBJECT_0: u32 = 0;

        #[link(name = "kernel32")]
        extern "system" {
            fn OpenProcess(access: u32, inherit_handle: i32, process_id: u32) -> Handle;
            fn WaitForSingleObject(handle: Handle, milliseconds: u32) -> u32;
            fn TerminateProcess(process: Handle, exit_code: u32) -> i32;
            fn CloseHandle(object: Handle) -> i32;
        }

        /// 見張る孫（ハンドルを持つ間は pid が再利用されない）。drop で生きていれば止める
        struct Held {
            pid: u32,
            handle: Handle,
        }

        // SAFETY: カーネルオブジェクトのハンドルはどのスレッドからでも使える（見張り役から渡す）
        unsafe impl Send for Held {}

        impl Held {
            fn open(pid: u32) -> Option<Held> {
                // SAFETY: 戻りは null を検査し、drop で 1 回だけ閉じる
                let handle = unsafe {
                    OpenProcess(
                        SYNCHRONIZE | PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION,
                        0,
                        pid,
                    )
                };
                (!handle.is_null()).then_some(Held { pid, handle })
            }

            fn wait_gone(&self, limit: Duration) -> bool {
                let ms = u32::try_from(limit.as_millis()).unwrap_or(u32::MAX);
                // SAFETY: drop まで有効なハンドル
                unsafe { WaitForSingleObject(self.handle, ms) == WAIT_OBJECT_0 }
            }
        }

        impl Drop for Held {
            fn drop(&mut self) {
                // SAFETY: open が返した有効なハンドル。撃つのはこのテストの偽 claude の孫だけ
                unsafe {
                    if WaitForSingleObject(self.handle, 0) != WAIT_OBJECT_0 {
                        TerminateProcess(self.handle, 1);
                    }
                    CloseHandle(self.handle);
                }
            }
        }

        /// 見張り役: このプロセスの子の cmd.exe の子の ping を `LIMIT` まで探して開く
        fn watch_grandchild() -> mpsc::Receiver<Option<Held>> {
            let me = std::process::id();
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || {
                let deadline = Instant::now() + LIMIT;
                let found = loop {
                    let procs = tako_core::platform::procinfo::snapshot();
                    let ping = procs
                        .iter()
                        .filter(|c| c.ppid == me && c.name.eq_ignore_ascii_case("cmd.exe"))
                        .find_map(|c| {
                            procs.iter().find(|p| {
                                p.ppid == c.pid && p.name.eq_ignore_ascii_case("ping.exe")
                            })
                        })
                        .and_then(|p| Held::open(p.pid));
                    if ping.is_some() || Instant::now() >= deadline {
                        break ping;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                };
                let _ = tx.send(found);
            });
            rx
        }

        /// 偽 claude（`.cmd`）を上限で打ち切り、孫を返す
        fn time_out_fake_claude(label: &str) -> Held {
            let dir = tako_core::test_residue::ScratchDir::new(&format!("autorename-2462-{label}"));
            let bin = dir.join("claude.cmd");
            std::fs::write(&bin, "@echo off\r\nping -n 600 127.0.0.1 > NUL\r\n")
                .expect("偽 claude を書ける");
            let watcher = watch_grandchild();
            let run = spawn_claude(&bin, "prompt", true, LIMIT);
            assert_eq!(run, ClaudeRun::Failed, "打ち切りが非ゼロ終了に化けている");
            watcher.recv().expect("見張り役が返す").unwrap_or_else(|| {
                panic!("偽 claude の孫の ping を打ち切り（{LIMIT:?}）までに見つけられない（測りたい形でない）")
            })
        }

        /// **受け入れ条件 2**: AI 命名の上限の打ち切りで、`.cmd` 経由の孫まで止まる
        #[test]
        fn issue2462_命名の打ち切りでcmd経由の孫まで止まる() {
            let ping = time_out_fake_claude("stop");
            assert!(
                ping.wait_gone(GONE_LIMIT),
                "打ち切りの後も claude.cmd の孫 {} が {GONE_LIMIT:?} 残った（#2462）",
                ping.pid
            );
            println!("TAKO2462_AUTORENAME grandchild={} gone=true", ping.pid);
        }

        /// **A/B の旧アーム（= 修正前の実装）**: 打ち切りの後も孫は生きている = 測り方に検出力がある
        #[test]
        fn issue2462_旧アームでは命名の打ち切りで孫が残る() {
            if tako_core::run_alone!(issue2462_旧アームでは命名の打ち切りで孫が残る)
            {
                return;
            }
            std::env::set_var(tako_core::platform::job::ENV_LEGACY, "1"); // 子の中だけ
            let ping = time_out_fake_claude("legacy");
            assert!(
                !ping.wait_gone(Duration::ZERO),
                "旧アームで孫 {} が止まった（この測り方では #2462 の差が出ない）",
                ping.pid
            );
            println!(
                "TAKO2462_AUTORENAME_LEGACY grandchild={} survived=true",
                ping.pid
            );
            // 孫は `Held` の drop が止める（このテストの偽 claude が起こしたもの）
        }
    }
}
