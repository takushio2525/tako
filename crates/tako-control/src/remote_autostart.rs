//! remote_autostart — 「起動していた」を覚えて GUI 起動時に立て直す（#1485）
//!
//! remote daemon は GUI とは別プロセス（`tako remote serve`）なので、Mac を再起動
//! すると消える。タブ・ペイン・プレビュー・SSH の追跡（#1446）は persist が戻すのに、
//! remote だけは**誰も立て直さない**まま `running: false` で止まっていた。スマホからは
//! 「PWA が繋がらない」としか見えず、PC 側にも何も出ない。
//!
//! ここが引き受けるのは 3 つ:
//!
//! 1. **意図の永続** — `tako remote start` が成功したら「起動していた」を残し、
//!    `tako remote stop` で消す（**ユーザーの明示操作だけが書く**）
//! 2. **判断** — GUI 起動時に立て直すか、立て直さないならなぜかを 1 つの純粋関数
//!    ([`autostart_decision`]) が返す。読む側（CLI・チップ・persist.log）は
//!    **再計算せず状態を読むだけ**（#372 / #1473 と同じ理屈）
//! 3. **記録** — 立て直した / 立て直せなかった（理由）を残し、`tako remote status` /
//!    MCP `tako_remote_status` から読めるようにする（#1399 / #1446 ④ の「無言にしない」）
//!
//! 実際に daemon を起こすのは GUI（`tako-app`）で、`spawn_daemon` を background で
//! 呼ぶ。ここは**判断と記録の 1 実装**だけを持つので、実 tailscale なしで
//! 「desired あり → 起こす / stop 済み → 何もしない / 失敗 → 理由を残して再試行」の
//! 全経路を機械検証できる。

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// A/B: #1485 前へ戻す（「起動していた」を覚えず、GUI 起動時に何もしない）。
/// 立てると再起動後に `running: false` のままになる = Issue の症状そのもの
pub const LEGACY_ENV: &str = "TAKO_1485_LEGACY";
/// A/B: #2929 前の判断の順（意図より先に OS を見る）へ戻す。
/// 立てると記録が無くても未対応 OS（Windows）で `unsupported` になり、GUI を起動するたびに
/// 通知欄へ赤字が出る = Issue の症状そのもの
pub const LEGACY_2929_ENV: &str = "TAKO_2929_LEGACY";
/// 検証用: 各試行の待ちを固定の秒数へ上書きする（下限 1 秒）。
/// tailscaled を落として上げ直す実測を現実的な時間で回すため
pub const BACKOFF_SECS_ENV: &str = "TAKO_1485_BACKOFF_SECS";
/// 検証用: 試行回数の上書き（1..=20 へ丸める）
pub const ATTEMPTS_ENV: &str = "TAKO_1485_ATTEMPTS";

/// 試行ごとの待ち（秒）。**1 回目の前にも待つ**。
///
/// Mac の再起動直後は tailscaled（standalone / GUI 版のどちらも）が上がりきって
/// おらず、1 発目は高確率で「Tailscale が見つからない」で落ちる。最後の試行まで
/// 合計 77 秒あるので、ログイン直後の立ち上がりを跨げる。
/// 表を伸ばすより**回数で止める**のは、諦めた理由を表に出したいため（#1049 の
/// re-assert 上限と同じ考え方）
pub const BACKOFF_SECS: &[u64] = &[2, 5, 10, 20, 40];

/// 試行回数の既定（= [`BACKOFF_SECS`] の長さ）
pub const ATTEMPTS_MAX: u32 = 5;

/// #1485 前の挙動を再現するか
pub fn legacy_mode() -> bool {
    std::env::var(LEGACY_ENV).is_ok_and(|v| v == "1" || v == "true" || v == "on")
}

/// #2929 前の判断の順を再現するか（[`LEGACY_2929_ENV`]。値の読み方は [`legacy_mode`] と揃える）
pub fn legacy_2929_mode() -> bool {
    std::env::var(LEGACY_2929_ENV).is_ok_and(|v| v == "1" || v == "true" || v == "on")
}

/// この環境で試す回数（env で上書き可能。検証用）
pub fn attempts_max() -> u32 {
    std::env::var(ATTEMPTS_ENV)
        .ok()
        .and_then(|v| v.parse::<u32>().ok())
        .map(|v| v.clamp(1, 20))
        .unwrap_or(ATTEMPTS_MAX)
}

/// `attempt` 回目（**1 始まり**）の前に待つ秒数（純関数）。
/// 表を超えた回はいちばん長い待ちを繰り返す（env で回数だけ増やしたときの形）
pub fn backoff_secs(attempt: u32) -> u64 {
    if let Some(fixed) = std::env::var(BACKOFF_SECS_ENV)
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
    {
        return fixed.max(1);
    }
    backoff_secs_from(BACKOFF_SECS, attempt)
}

/// [`backoff_secs`] の判定本体（env を見ない純関数。テストはこちらを固定する）
pub fn backoff_secs_from(table: &[u64], attempt: u32) -> u64 {
    if table.is_empty() {
        return 0;
    }
    let idx = attempt.max(1) as usize - 1;
    table[idx.min(table.len() - 1)]
}

/// 「ユーザーが起動していた」の記録（`<data_dir>/remote/tako-remote.desired`）。
///
/// **ファイルが在ること自体が意図**で、中身は「いつから」だけを持つ。
/// 読めない内容でも意図は在ったとみなす（[`crate::remote::read_desired`]）ので、
/// 真偽を中身のフィールドで二重に持たない
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesiredState {
    /// `tako remote start` が成功した時刻（unix epoch 秒）
    #[serde(default)]
    pub since: u64,
}

/// 自動復帰をしなかった理由（#1485）。
///
/// [`autostart_decision`] の戻り値であり、**「なぜ起こさないか」を出すすべての面
/// （`tako remote status` / MCP / persist.log / ステータスバーのチップ）がこの 1 つを引く**。
/// 真偽値だけを返すと、画面ごとに理由を書き直すことになり片方だけ嘘になる（#1473 と同じ）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutostartSkip {
    /// 一度も `tako remote start` していない / `tako remote stop` 済み。
    /// **これが既定**（何も設定していない環境では何も起きない）
    NotDesired,
    /// daemon は既に動いている（多重起動しない）
    AlreadyRunning,
    /// 起動していた記録が在るのに、この OS では daemon を起動できない
    /// （Windows は unix ソケット前提。#971）。**記録が無ければこれにはならない**
    /// （[`NotDesired`](Self::NotDesired) が先に返る。#2929）
    Unsupported,
    /// A/B で自動復帰を切っている（`TAKO_1485_LEGACY=1`）
    Disabled,
}

impl AutostartSkip {
    /// 診断・JSON 用の識別子（ASCII 固定）
    pub fn tag(self) -> &'static str {
        match self {
            Self::NotDesired => "not-desired",
            Self::AlreadyRunning => "already-running",
            Self::Unsupported => "unsupported",
            Self::Disabled => "disabled",
        }
    }

    /// 人が読む理由（CLI / チップ / persist.log が使う）
    pub fn describe(self) -> String {
        match self {
            Self::NotDesired => {
                "リモートを起動した記録が無いため何もしません（`tako remote start` で起動すると次回から自動で戻ります）"
                    .to_string()
            }
            Self::AlreadyRunning => "リモートは既に起動しています".to_string(),
            Self::Unsupported => {
                "この OS ではリモート daemon を起動できません（#971）".to_string()
            }
            Self::Disabled => {
                format!("{LEGACY_ENV}=1 で自動復帰を切っています")
            }
        }
    }

    /// 画面（ステータスバーのチップ）へ出すべき理由か。
    ///
    /// **出すのは「戻すつもりだったのに戻せなかった」ときだけ**。
    /// `NotDesired` は設定どおりの正常な動きなので、GUI を起動するたびに
    /// 「リモートは起動しません」と出すことになり邪魔にしかならない。
    /// `Unsupported` を常に出してよいのは、[`autostart_decision`] が記録の無い環境で
    /// それを返さないから（#2929）
    pub fn is_noteworthy(self) -> bool {
        matches!(self, Self::Unsupported)
    }
}

/// 自動復帰の判断材料（純粋な入力。ファイル I/O は呼ぶ側が済ませる）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AutostartInput {
    /// 「起動していた」の記録が在るか
    pub desired: bool,
    /// daemon が既に生きているか
    pub daemon_running: bool,
    /// 生きている daemon が、同じパスのまま差し替わった旧版の実行ファイルで動いているか
    /// （#2518。止めて起こし直せば新版になる = `remote_generation::Generation::renewable`）
    pub daemon_stale: bool,
    /// この OS で daemon を起動できるか（`platform::support` のゲート）
    pub supported: bool,
    /// A/B（`TAKO_1485_LEGACY=1`）
    pub legacy: bool,
    /// A/B（`TAKO_2929_LEGACY=1`）: 意図より先に OS を見る #2929 前の順
    pub legacy_2929: bool,
}

/// daemon を立て直すか、立て直さないならなぜかを返す（#1485）。
///
/// 順序は「人が読んで納得する順」= A/B → 意図 → OS → 現況。
/// **`legacy` を最初に見る**のは、A/B を立てた検証で「立てたのに理由が
/// `not-desired` に化ける」のを避けるため（アームの効きが読めなくなる）。
///
/// **意図を OS より先に見る**（#2929）。`Unsupported` は通知欄へ出す理由
/// （[`AutostartSkip::is_noteworthy`]）なので、OS を先に見ると記録の無い利用者
/// （= リモートを一度も使っていない人）にも未対応 OS（Windows）では GUI を起動するたびに
/// 赤字が出ていた。記録があるのに起動できないときは、今どおり `Unsupported` で知らせる
pub fn autostart_decision(input: &AutostartInput) -> Result<(), AutostartSkip> {
    if input.legacy {
        return Err(AutostartSkip::Disabled);
    }
    // A/B（`TAKO_2929_LEGACY=1`）: #2929 前の順 = 意図より先に OS を見る
    if input.legacy_2929 && !input.supported {
        return Err(AutostartSkip::Unsupported);
    }
    if !input.desired {
        return Err(AutostartSkip::NotDesired);
    }
    if !input.supported {
        return Err(AutostartSkip::Unsupported);
    }
    // 旧版のまま動いている daemon は「既に起動している」に数えない（#2518）。
    // install も GUI の再起動も daemon を入れ替えないので、ここで見送ると旧版が残り続ける。
    // 起こす `spawn_daemon` が旧版を止めてから起こし直す
    if input.daemon_running && !input.daemon_stale {
        return Err(AutostartSkip::AlreadyRunning);
    }
    Ok(())
}

/// 自動復帰が使える OS か（`platform::support` の 1 表を引く）。
///
/// **`cfg!(windows)` で判定しない**。自動復帰は `tako remote start` を自動で
/// 呼ぶだけなので、使えるかどうかは `tako_remote_start` の宣言そのもの
/// （Windows は daemon が unix ソケット前提で `Pending` = #971）。
/// 判定を別に持つと、Windows の serve が動くようになった日に片方だけ残る。
/// マトリクスへ `tako_remote_autostart` という**キーは足さない**:
/// マトリクスのキーは MCP ツール名が正で、公開していないキーを足すと
/// `platform_parity` の T2（逆被覆）が落ちる
pub fn platform_supported() -> bool {
    use tako_core::platform::support;
    support::support_for(support::Platform::current(), SUPPORT_KEY).is_some_and(|s| s.is_usable())
}

/// 自動復帰の可否を引くマトリクスのキー（= 自動で呼ぶ操作そのもの）
pub const SUPPORT_KEY: &str = "tako_remote_start";

/// 実環境の材料を集めて [`autostart_decision`] を引く（#1485）。
///
/// **判断の本体は純関数のまま**にして、ここは材料集め（ファイル・プロセス・
/// マトリクス・env）だけを持つ。GUI はこれを background で呼び、**試行のたびに
/// 引き直す**（待っている間に人が `tako remote start` / `stop` を打っているかもしれない）
pub fn probe() -> Result<(), AutostartSkip> {
    let status = crate::remote::daemon_status();
    autostart_decision(&AutostartInput {
        desired: crate::remote::read_desired().is_some(),
        daemon_running: status["running"].as_bool() == Some(true),
        // 判定は status の `serve_generation` を読むだけ（#2518。再計算しない）
        daemon_stale: crate::remote_generation::renewable_in_status(&status),
        supported: platform_supported(),
        legacy: legacy_mode(),
        legacy_2929: legacy_2929_mode(),
    })
}

/// 自動復帰の結果（`<data_dir>/remote/tako-remote.autostart`）。
///
/// GUI が書き `tako remote status`（別プロセス）が読む —— [`crate::remote_serve::ServeHealth`]
/// と同じ理由で、GUI のメモリを覗く代わりのいちばん軽い手段。**短命な稼働状態**なので
/// #916 の移行台帳には載せない（次の GUI 起動で必ず書き直され、読めなければ
/// 「記録が無い」として扱えばよいだけ）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LastAutostart {
    /// 記録した時刻（unix epoch 秒）
    pub at: u64,
    /// [`RESULT_STARTED`] / [`RESULT_SKIPPED`] / [`RESULT_FAILED`]
    pub result: String,
    /// `spawn_daemon` を呼んだ回数（skipped なら 0）
    #[serde(default)]
    pub attempts: u32,
    /// 分類（[`AutostartSkip::tag`] か `spawn-failed`）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// 人が読む理由（daemon が返した不足項目など）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// 立て直した
pub const RESULT_STARTED: &str = "started";
/// 立て直す必要が無かった / 対象外だった（理由は `reason`）
pub const RESULT_SKIPPED: &str = "skipped";
/// 立て直そうとして失敗した（理由は `detail`）
pub const RESULT_FAILED: &str = "failed";

/// 失敗の分類（`spawn_daemon` が Err を返した）
pub const REASON_SPAWN_FAILED: &str = "spawn-failed";

/// 立て直しの分類: 旧版のまま動いていた daemon を新版へ入れ替えた（#2518。`result` は started）
pub const REASON_REPLACED_GENERATION: &str = "replaced-generation";

/// 記録へ載せる理由文の上限（文字数）。
/// daemon の stderr はセットアップの不足項目を列挙してくるので長くなりうる
pub const DETAIL_MAX_CHARS: usize = 300;

/// 理由文を記録・診断へ載せる形へ整える（純関数）。
/// 改行を 1 行へ畳み、長すぎるものは切る（`status` の JSON と persist.log の 1 行が壊れない）。
///
/// 切るのは `tako_core::text::truncate_chars` の 1 実装（#1790）。`…` を上限の外に付ける
/// 契約なので上限を `DETAIL_MAX_CHARS + 1` で渡す = `…` 込みで最大 `DETAIL_MAX_CHARS + 1` 文字
pub fn trim_detail(detail: &str) -> String {
    let joined = detail.split_whitespace().collect::<Vec<_>>().join(" ");
    tako_core::text::truncate_chars(&joined, DETAIL_MAX_CHARS + 1)
}

impl LastAutostart {
    /// 立て直せた
    pub fn started(at: u64, attempts: u32) -> Self {
        Self {
            at,
            result: RESULT_STARTED.to_string(),
            attempts,
            reason: None,
            detail: None,
        }
    }

    /// `spawn_daemon` の成功応答から記録を作る（#2518）。
    /// 旧版を止めて起こし直した（応答の `renewed`）ときは、そのことを `reason` / `detail` に残す
    /// = 「GUI を起動したらスマホが一瞬切れた」の理由を status と persist.log から読める
    pub fn started_from(at: u64, attempts: u32, info: &Value) -> Self {
        let mut out = Self::started(at, attempts);
        if let Some(pid) = info["renewed"]["previous_pid"].as_u64() {
            out.reason = Some(REASON_REPLACED_GENERATION.to_string());
            out.detail = Some(format!(
                "旧版のまま動いていた daemon（PID {pid}）を止めて新版で起こし直しました"
            ));
        }
        out
    }

    /// daemon が自分で降りたので起こし直せた（#3060）。旧版の入れ替え（#2518）が重なればそちらを残す
    pub fn recovered_from(at: u64, attempts: u32, info: &Value, exit: &DaemonExit) -> Self {
        let mut out = Self::started_from(at, attempts, info);
        if out.reason.is_none() {
            out.reason = Some(REASON_RECOVERED_EXIT.to_string());
            out.detail = Some(trim_detail(&exit.describe()));
        }
        out
    }

    /// 立て直さなかった（理由つき）
    pub fn skipped(at: u64, skip: AutostartSkip) -> Self {
        Self {
            at,
            result: RESULT_SKIPPED.to_string(),
            attempts: 0,
            reason: Some(skip.tag().to_string()),
            detail: Some(skip.describe()),
        }
    }

    /// 立て直せなかった（daemon が返した理由つき）
    pub fn failed(at: u64, attempts: u32, detail: &str) -> Self {
        Self {
            at,
            result: RESULT_FAILED.to_string(),
            attempts,
            reason: Some(REASON_SPAWN_FAILED.to_string()),
            detail: Some(trim_detail(detail)),
        }
    }

    /// 画面へ出すべき結果か（**失敗だけ**。成功と skip は通知欄に出さない）。
    /// 立て直せたことはチップが running になることで分かるので、
    /// バナーにすると GUI を起動するたびに出て邪魔になる
    pub fn is_failure(&self) -> bool {
        self.result == RESULT_FAILED
    }

    /// persist.log へ残す 1 行（**書式は 1 か所**。診断の grep が 1 通りで済む）
    pub fn log_line(&self) -> String {
        let mut line = format!(
            "リモート自動復帰: 結果={} 試行={}",
            self.result, self.attempts
        );
        if let Some(reason) = &self.reason {
            line.push_str(&format!(" 分類={reason}"));
        }
        if let Some(detail) = &self.detail {
            line.push_str(&format!(" 理由={}", trim_detail(detail)));
        }
        line
    }
}

/// 途中の試行が落ちたときの 1 行（純関数。書式は [`LastAutostart::log_line`] と揃える）。
///
/// **最後の結果だけを残すと、再試行している間は何も残らない**（既定のバックオフは
/// 合計 77 秒で、その間ユーザーにも診断にも何も見えない = #1485 が消したい「黙る」）。
/// 画面へはまだ出さない（20 秒後に消えるバナーは邪魔になるだけ）ので、
/// **診断にだけ**残す。`残り` を出すのは「まだ諦めていない」と分かるようにするため
pub fn attempt_log_line(attempt: u32, max: u32, detail: &str) -> String {
    format!(
        "リモート自動復帰: 試行={attempt}/{max} 失敗（再試行します） 理由={}",
        trim_detail(detail)
    )
}

/// 途中の試行の失敗を診断へ残す（意図が在る環境だけ）
pub fn log_attempt_failure(attempt: u32, max: u32, detail: &str) {
    if crate::remote::read_desired().is_none() {
        return;
    }
    crate::diag::persist_log(&attempt_log_line(attempt, max, detail));
}

/// いまの時刻（unix epoch 秒）。記録の時刻はこの 1 実装を通す
pub fn now_epoch_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// 結果を残す（#1485）。ファイル（`tako remote status` が読む）と persist.log の
/// **両方へ 1 回で**書く = 片方だけ残る状態を作らない。
///
/// **意図が無い環境では何も残さない**。remote を一度も使っていない人の
/// `<data_dir>/remote/` に自動復帰の記録だけが生えるのはノイズで、
/// 「何も起きていない」ことは記録の不在そのものが表している
pub fn record_outcome(last: &LastAutostart) {
    if crate::remote::read_desired().is_none() {
        return;
    }
    crate::remote::write_last_autostart(last);
    crate::diag::persist_log(&last.log_line());
}

// --- daemon が自分で降りたときの起こし直し（#3060）------------------------------
// GUI が daemon を立て直すのは GUI の起動時の 1 回だけ（[`autostart_decision`]）だったので、daemon が
// 動いている途中で自分で降りる（待ち受けを諦めた = `remote_accept::GaveUp`）と、GUI を再起動するまで戻らなかった。
// daemon は降りるときに理由（[`DaemonExit`]）を state dir へ残し、GUI の 2 秒の確認がそれを見て、
// 起動時と同じ試行とバックオフ（[`BACKOFF_SECS`]）で起こし直す。判断は [`recover_decision`] の 1 実装

/// 降りた理由の分類: 待ち受けを諦めた（`remote_accept::GaveUp`）
pub const EXIT_REASON_ACCEPT_FAILED: &str = "accept_failed";

/// 立て直しの分類: daemon が自分で降りたので起こし直した（#3060。`result` は started / failed）
pub const REASON_RECOVERED_EXIT: &str = "recovered-exit";

/// daemon が自分で降りた理由の記録（`<data_dir>/remote/tako-remote.exit`。#3060）。
///
/// daemon が書き、GUI（起こし直すか）と `tako remote status` の `last_exit` が読む。
/// [`LastAutostart`] と同じく**短命な稼働状態**なので #916 の移行台帳には載せない
/// （読めなければ「記録が無い」= 起こし直さないだけ）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DaemonExit {
    /// 降りた時刻（unix epoch ミリ秒。GUI が同じ記録で 2 度起こさないための見分けにも使う）
    pub at_ms: u64,
    /// 降りた daemon の PID
    #[serde(default)]
    pub pid: u32,
    /// 分類（[`EXIT_REASON_ACCEPT_FAILED`]）
    pub reason: String,
    /// 止まった原因（`accept_error` / `accept_thread_gone`）
    #[serde(default)]
    pub cause: String,
    /// errno の名前（`EMFILE` / `ECONNABORTED` 等）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub errno: Option<String>,
    /// 諦めた理由（`budget` / `cannot_rearm` / `too_many_rearms`）
    #[serde(default)]
    pub why: String,
    /// 連続した誤りの回数
    #[serde(default)]
    pub streak: u32,
    /// 起こし直してよい降り方か（ユーザーが止めたのではない）
    #[serde(default)]
    pub restartable: bool,
}

impl DaemonExit {
    /// 待ち受けを諦めて降りた記録
    pub fn accept_failed(pid: u32, gave_up: &crate::remote_accept::GaveUp) -> Self {
        Self {
            at_ms: now_epoch_millis(),
            pid,
            reason: EXIT_REASON_ACCEPT_FAILED.to_string(),
            cause: gave_up.cause.code().to_string(),
            errno: gave_up.cause.errno().map(str::to_string),
            why: gave_up.why.code().to_string(),
            streak: gave_up.streak,
            restartable: true,
        }
    }

    /// 人が読む 1 行の理由（persist.log・記録の detail 用。パス・トークンは含まない）
    pub fn describe(&self) -> String {
        let errno = self.errno.as_deref().unwrap_or("errno なし");
        format!(
            "daemon が待ち受けを諦めて降りた（原因={} {errno}・諦めた理由={}・連続={}）",
            self.cause, self.why, self.streak
        )
    }
}

/// いまの時刻（unix epoch ミリ秒）
pub fn now_epoch_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// GUI の 2 秒の確認が daemon を起こし直すかの判断材料（純粋な入力。ファイル I/O は呼ぶ側が済ませる）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecoverInput {
    /// A/B（`TAKO_3060_LEGACY=1`）: 修正前の形 = 起動時の 1 回だけ立て直す
    pub legacy: bool,
    /// 「起動していた」の記録が在るか（`tako remote stop` で止めたなら無い）
    pub desired: bool,
    /// daemon が生きているか
    pub daemon_running: bool,
    /// 起動・自動復帰をもう走らせているか（起動ボタン・起動時の自動復帰と重ねない）
    pub in_flight: bool,
    /// 降りた記録の時刻（無ければ None）
    pub exit_at_ms: Option<u64>,
    /// 降りた記録が起こし直してよい降り方か
    pub exit_restartable: bool,
    /// この GUI が見張りを始めた時刻（これより前に降りた分は起動時の自動復帰が受け持つ）
    pub watching_since_ms: u64,
    /// この GUI が既に起こし直しに使った記録の時刻（同じ記録で 2 度起こさない）
    pub handled_at_ms: Option<u64>,
}

/// daemon が自分で降りたので起こし直すか（#3060）。起こし直すなら、使った記録の時刻を返す
/// （呼び手はそれを「使った」として覚える）。
///
/// 起こし直すのは「起動していた」の記録が在り、daemon が居ず、**この GUI が見張っている間に**
/// daemon が起こし直してよい理由で降りた記録が在るときだけ。ユーザーの `tako remote stop` は
/// 「起動していた」の記録を消すので起こし直さない
pub fn recover_decision(input: &RecoverInput) -> Option<u64> {
    if input.legacy || !input.desired || input.daemon_running || input.in_flight {
        return None;
    }
    let at = input.exit_at_ms?;
    if !input.exit_restartable || at < input.watching_since_ms || input.handled_at_ms == Some(at) {
        return None;
    }
    Some(at)
}

/// 起こし直しを始めた 1 行を persist.log へ残す（意図が在る環境だけ。書式は [`LastAutostart::log_line`] と揃える）
pub fn log_recover_start(exit: &DaemonExit) {
    if crate::remote::read_desired().is_none() {
        return;
    }
    crate::diag::persist_log(&format!(
        "リモート自動復帰: daemon が自分で降りたので起こし直します 理由={}",
        trim_detail(&exit.describe())
    ));
}

/// 検証の注入（#3083）: 起こし終えてから記録（`last_autostart`）を書くまでの間を延ばす（ミリ秒）。
///
/// `last_autostart` は試行が終わった**後に**書く記録なので、`spawn_daemon` が返って起動中の印
/// （#2608 の `starting`）が消えてから記録が書かれるまでの短い間、status は「running・新しい PID・
/// `last_autostart` は前の回のまま」を返す。読み手（実経路の D）がこの間を読んでも落ちないことを、
/// 間を延ばして確かめるための口。検証プロセスの門の内側でだけ読む（本番の GUI では効かない）
pub const RECORD_DELAY_ENV: &str = "TAKO_3083_RECORD_DELAY_MS";

/// [`RECORD_DELAY_ENV`] の上限（書き間違えた大きな値で自動復帰の記録を止め続けない）
const RECORD_DELAY_CAP_MS: u64 = 30_000;

/// 注入された記録の遅れ（検証プロセスで [`RECORD_DELAY_ENV`] に正の整数があるときだけ）
pub fn injected_record_delay() -> Option<std::time::Duration> {
    record_delay_from(
        tako_core::paths::is_verification_process(),
        std::env::var(RECORD_DELAY_ENV).ok().as_deref(),
    )
}

/// [`injected_record_delay`] の判断（純関数）。門の外・空・0・数でない値は注入しない
fn record_delay_from(verification: bool, raw: Option<&str>) -> Option<std::time::Duration> {
    if !verification {
        return None;
    }
    let ms: u64 = raw?.trim().parse().ok()?;
    (ms > 0).then(|| std::time::Duration::from_millis(ms.min(RECORD_DELAY_CAP_MS)))
}

/// `tako remote status` / MCP `tako_remote_status` に載せる形へ変換する（純関数）。
///
/// **`running` と同じ応答に必ず載せる**（daemon が止まっていても載る）のが要点:
/// 「止まっている」だけを返すと、戻すつもりが在ったのか無かったのかを
/// ユーザーも AI も区別できない = #1485 が消したい「黙る」がここに残る
pub fn status_fields(desired: Option<&DesiredState>, last: Option<&LastAutostart>) -> Value {
    let mut out = json!({ "desired": desired.is_some() });
    if let Some(d) = desired {
        if d.since > 0 {
            out["desired_since"] = json!(d.since);
        }
    }
    if let Some(l) = last {
        out["last_autostart"] = serde_json::to_value(l).unwrap_or(Value::Null);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(desired: bool, running: bool) -> AutostartInput {
        AutostartInput {
            desired,
            daemon_running: running,
            daemon_stale: false,
            supported: true,
            legacy: false,
            legacy_2929: false,
        }
    }

    #[test]
    fn 記録があってdaemonが居なければ立て直す() {
        assert_eq!(autostart_decision(&input(true, false)), Ok(()));
    }

    #[test]
    fn 記録が無ければ何もしない() {
        assert_eq!(
            autostart_decision(&input(false, false)),
            Err(AutostartSkip::NotDesired)
        );
    }

    #[test]
    fn 既に動いていれば起こさない() {
        assert_eq!(
            autostart_decision(&input(true, true)),
            Err(AutostartSkip::AlreadyRunning)
        );
    }

    /// #2518: install で同じパスのまま差し替わった旧版の daemon は「既に起動している」に
    /// 数えない。数えると install も GUI の再起動も daemon を入れ替えない（Issue の症状）
    #[test]
    fn 旧版のまま動いていれば立て直す() {
        let mut i = input(true, true);
        i.daemon_stale = true;
        assert_eq!(autostart_decision(&i), Ok(()));
        // 意図が無い・A/B・未対応 OS は旧版でも起こさない（順序は #1485 / #2929 のまま）
        i.desired = false;
        assert_eq!(autostart_decision(&i), Err(AutostartSkip::NotDesired));
        i.desired = true;
        i.legacy = true;
        assert_eq!(autostart_decision(&i), Err(AutostartSkip::Disabled));
        i.legacy = false;
        i.supported = false;
        assert_eq!(autostart_decision(&i), Err(AutostartSkip::Unsupported));
    }

    /// 入れ替えたことは started のまま理由に残る（result の値は増やさない = MCP の説明が嘘にならない）
    #[test]
    fn 入れ替えた起動は理由つきのstartedで残る() {
        let renewed = LastAutostart::started_from(
            10,
            1,
            &json!({ "running": true, "renewed": { "previous_pid": 4321, "reason": "replaced" } }),
        );
        assert_eq!(renewed.result, RESULT_STARTED);
        assert_eq!(renewed.reason.as_deref(), Some(REASON_REPLACED_GENERATION));
        assert!(renewed.detail.as_deref().unwrap().contains("PID 4321"));
        assert!(renewed.log_line().contains("分類=replaced-generation"));
        assert!(!renewed.is_failure());

        let fresh = LastAutostart::started_from(10, 2, &json!({ "running": true }));
        assert_eq!(fresh, LastAutostart::started(10, 2));
    }

    #[test]
    fn 未対応osでは記録があっても起こさない() {
        let mut i = input(true, false);
        i.supported = false;
        assert_eq!(autostart_decision(&i), Err(AutostartSkip::Unsupported));
        // 記録があるのに戻せない = 通知欄へ出す（#2929 の後も変えない）
        assert!(autostart_decision(&i).unwrap_err().is_noteworthy());
    }

    /// #2929: 記録が無いなら未対応 OS（Windows）でも `not-desired` で黙る。
    /// OS を先に見ていたので、リモートを一度も使っていない利用者にも GUI を起動するたびに
    /// 「この OS ではリモート daemon を起動できません」が赤字で出ていた
    #[test]
    fn 記録が無ければ未対応osでも黙る() {
        for (running, stale) in [(false, false), (true, false), (true, true)] {
            let mut i = input(false, running);
            i.daemon_stale = stale;
            i.supported = false;
            let got = autostart_decision(&i);
            assert_eq!(
                got,
                Err(AutostartSkip::NotDesired),
                "running={running} stale={stale}"
            );
            assert!(
                !got.unwrap_err().is_noteworthy(),
                "記録の無い環境の見送りを通知欄へ出している（running={running} stale={stale}）"
            );
        }
    }

    /// 記録の有無 × OS の 4 通りの表（#2929）。対応 OS の側は #1485 / #2518 のまま
    #[test]
    fn 記録とosの四通りの表() {
        for (desired, supported, want) in [
            (false, false, Err(AutostartSkip::NotDesired)),
            (true, false, Err(AutostartSkip::Unsupported)),
            (false, true, Err(AutostartSkip::NotDesired)),
            (true, true, Ok(())),
        ] {
            let mut i = input(desired, false);
            i.supported = supported;
            assert_eq!(
                autostart_decision(&i),
                want,
                "desired={desired} supported={supported}"
            );
        }
    }

    /// A/B（`TAKO_2929_LEGACY=1`）は「記録が無い・未対応 OS」の 1 マスだけを #2929 前の
    /// `unsupported` へ戻し、他のどの入力の答えも変えない（アームが効く範囲を固定する）
    #[test]
    fn abは記録が無い未対応osの一マスだけを戻す() {
        for bits in 0..16u8 {
            let base = AutostartInput {
                desired: bits & 1 != 0,
                daemon_running: bits & 2 != 0,
                daemon_stale: bits & 4 != 0,
                supported: bits & 8 != 0,
                legacy: false,
                legacy_2929: false,
            };
            let armed = AutostartInput {
                legacy_2929: true,
                ..base
            };
            let (now, before) = (autostart_decision(&base), autostart_decision(&armed));
            if !base.desired && !base.supported {
                assert_eq!(now, Err(AutostartSkip::NotDesired), "{base:?}");
                assert_eq!(before, Err(AutostartSkip::Unsupported), "{armed:?}");
            } else {
                assert_eq!(now, before, "A/B が対象外の入力の答えを変えた: {base:?}");
            }
        }
    }

    /// A/B は**いちばん先**に見る。`desired` が無い環境でアームを立てたときに
    /// 理由が `not-desired` へ化けると、アームが効いているのか判断できない
    #[test]
    fn legacyは他のどの理由より先に出る() {
        for (desired, running, supported) in [
            (true, false, true),
            (false, false, true),
            (true, true, true),
            (true, false, false),
            (false, false, false),
        ] {
            // #2929 の A/B を同時に立てても #1485 の A/B が先
            for legacy_2929 in [false, true] {
                let i = AutostartInput {
                    desired,
                    daemon_running: running,
                    daemon_stale: false,
                    supported,
                    legacy: true,
                    legacy_2929,
                };
                assert_eq!(
                    autostart_decision(&i),
                    Err(AutostartSkip::Disabled),
                    "desired={desired} running={running} supported={supported} legacy_2929={legacy_2929}"
                );
            }
        }
    }

    /// 理由の識別子は往復し、重複しない（診断の grep が一意に当たる）
    #[test]
    fn 理由の識別子は一意で説明を持つ() {
        let all = [
            AutostartSkip::NotDesired,
            AutostartSkip::AlreadyRunning,
            AutostartSkip::Unsupported,
            AutostartSkip::Disabled,
        ];
        let tags: std::collections::BTreeSet<&str> = all.iter().map(|s| s.tag()).collect();
        assert_eq!(tags.len(), all.len(), "識別子が重複している: {tags:?}");
        for s in all {
            assert!(!s.describe().is_empty(), "{} に説明が無い", s.tag());
            assert!(
                s.tag().chars().all(|c| c.is_ascii_lowercase() || c == '-'),
                "{} は ASCII 固定にする",
                s.tag()
            );
        }
    }

    /// 通知欄へ出すのは「戻すつもりだったのに戻せなかった」ときだけ
    #[test]
    fn 正常な見送りは画面へ出さない() {
        assert!(!AutostartSkip::NotDesired.is_noteworthy());
        assert!(!AutostartSkip::AlreadyRunning.is_noteworthy());
        assert!(!AutostartSkip::Disabled.is_noteworthy());
        assert!(AutostartSkip::Unsupported.is_noteworthy());
    }

    /// 待ちの表は定数で固定する（env なしの純関数側）
    #[test]
    fn バックオフは表のとおりで表を超えたら最長を繰り返す() {
        assert_eq!(BACKOFF_SECS, &[2, 5, 10, 20, 40]);
        assert_eq!(backoff_secs_from(BACKOFF_SECS, 1), 2);
        assert_eq!(backoff_secs_from(BACKOFF_SECS, 2), 5);
        assert_eq!(backoff_secs_from(BACKOFF_SECS, 5), 40);
        assert_eq!(backoff_secs_from(BACKOFF_SECS, 9), 40);
        // 0 は 1 回目として扱う（呼ぶ側の 1 始まりを壊さない）
        assert_eq!(backoff_secs_from(BACKOFF_SECS, 0), 2);
        assert_eq!(backoff_secs_from(&[], 3), 0);
    }

    /// 最後の試行までに tailscaled の立ち上がりを跨げる長さがある
    #[test]
    fn 試行の合計は一分以上ある() {
        let total: u64 = (1..=ATTEMPTS_MAX).map(backoff_secs_from_default).sum();
        assert!(total >= 60, "合計 {total} 秒では再起動直後を跨げない");
        assert_eq!(ATTEMPTS_MAX as usize, BACKOFF_SECS.len());
    }

    fn backoff_secs_from_default(attempt: u32) -> u64 {
        backoff_secs_from(BACKOFF_SECS, attempt)
    }

    /// 可否はマトリクスの 1 マス（`tako_remote_start`）に従う。
    /// **`tako_remote_autostart` というキーは足さない**（MCP に無いキーは T2 が落とす）
    #[test]
    fn 可否はマトリクスのremote_startに従う() {
        use tako_core::platform::support::{self, Platform};
        assert_eq!(SUPPORT_KEY, "tako_remote_start");
        for platform in [Platform::MacOs, Platform::Windows] {
            let declared = support::support_for(platform, SUPPORT_KEY)
                .unwrap_or_else(|| panic!("{platform:?} に {SUPPORT_KEY} の宣言が無い"));
            assert_eq!(
                declared.is_usable(),
                platform == Platform::MacOs,
                "{platform:?}: 宣言（{}）と自動復帰の可否がずれている",
                declared.status()
            );
        }
        assert!(
            support::support_for(Platform::MacOs, "tako_remote_autostart").is_none(),
            "マトリクスのキーは MCP ツール名が正（T2 が落ちる）"
        );
        assert_eq!(platform_supported(), cfg!(target_os = "macos"));
    }

    #[test]
    fn 理由文は一行へ畳んで切る() {
        assert_eq!(trim_detail("a\nb  c"), "a b c");
        let long = "あ".repeat(DETAIL_MAX_CHARS + 50);
        let cut = trim_detail(&long);
        assert_eq!(cut.chars().count(), DETAIL_MAX_CHARS + 1, "末尾の … を含む");
        assert!(cut.ends_with('…'));
    }

    /// 理由文の切り詰めの固定値（#1790）。内容は最大 `DETAIL_MAX_CHARS` 文字で `…` は
    /// 上限の外（`…` 込みで最大 `DETAIL_MAX_CHARS + 1` 文字）・空白は畳んでから数える
    #[test]
    fn 理由文の切り詰めの固定値() {
        let max = DETAIL_MAX_CHARS;
        // ちょうど上限は切らない
        assert_eq!(trim_detail(&"あ".repeat(max)), "あ".repeat(max));
        // 上限 + 1 文字ちょうどは原文のまま（寄せる前は「max 文字 + `…`」= 同じ幅で
        // 末尾 1 文字を `…` に置き換えていた。#1790 で寄せた後の唯一の差）
        assert_eq!(trim_detail(&"あ".repeat(max + 1)), "あ".repeat(max + 1));
        // 上限 + 2 文字以上は内容 max 文字 + `…`
        assert_eq!(
            trim_detail(&"あ".repeat(max + 2)),
            format!("{}…", "あ".repeat(max))
        );
        // 4 バイト文字も 1 文字・結合文字（NFD の「が」）は濁点を別の 1 文字に数える
        assert_eq!(
            trim_detail(&"🎉".repeat(max + 50)),
            format!("{}…", "🎉".repeat(max))
        );
        assert_eq!(
            trim_detail(&"か\u{3099}".repeat(max)),
            format!("{}…", "か\u{3099}".repeat(max / 2))
        );
        // 改行・タブ・全角空白は半角空白 1 個へ畳み、前後は落とす
        assert_eq!(
            trim_detail(" \tTailscale が\r\n\u{3000}見つかりません \n"),
            "Tailscale が 見つかりません"
        );
        // 畳んだ後の文字数で切る（「あ あ … あ」= 2 * max - 1 文字）
        assert_eq!(
            trim_detail(&"あ\n".repeat(max)),
            format!("{}…", "あ ".repeat(max / 2))
        );
        // 空・空白だけは空
        assert_eq!(trim_detail(""), "");
        assert_eq!(trim_detail(" \n\t"), "");
    }

    /// status は daemon が止まっていても意図を名乗る（黙らない）
    #[test]
    fn statusは意図と直近の結果を載せる() {
        let none = status_fields(None, None);
        assert_eq!(none["desired"], json!(false));
        assert!(none.get("last_autostart").is_none());

        let desired = DesiredState {
            since: 1_700_000_000,
        };
        let last = LastAutostart::failed(1_700_000_100, 5, "Tailscale が\n見つかりません");
        let v = status_fields(Some(&desired), Some(&last));
        assert_eq!(v["desired"], json!(true));
        assert_eq!(v["desired_since"], json!(1_700_000_000));
        assert_eq!(v["last_autostart"]["result"], json!(RESULT_FAILED));
        assert_eq!(v["last_autostart"]["attempts"], json!(5));
        assert_eq!(v["last_autostart"]["reason"], json!(REASON_SPAWN_FAILED));
        assert_eq!(
            v["last_autostart"]["detail"],
            json!("Tailscale が 見つかりません")
        );
    }

    /// 記録は JSON を往復する（別プロセスの `tako remote status` が読む）
    #[test]
    fn 記録はjsonを往復する() {
        for last in [
            LastAutostart::started(10, 2),
            LastAutostart::skipped(11, AutostartSkip::NotDesired),
            LastAutostart::failed(12, 5, "理由"),
        ] {
            let text = serde_json::to_string(&last).expect("直列化できる");
            let back: LastAutostart = serde_json::from_str(&text).expect("復元できる");
            assert_eq!(back, last);
        }
    }

    /// 旧世代の記録（フィールドが少ない）でも読める = 移行を持たなくてよい根拠
    #[test]
    fn 記録は最小のjsonからも読める() {
        let back: LastAutostart =
            serde_json::from_str(r#"{"at":1,"result":"started"}"#).expect("既定で埋まる");
        assert_eq!(back.attempts, 0);
        assert!(back.reason.is_none());
    }

    #[test]
    fn 意図の記録は空のjsonからも読める() {
        let back: DesiredState = serde_json::from_str("{}").expect("既定で埋まる");
        assert_eq!(back.since, 0);
    }

    /// persist.log の 1 行は分類と理由を必ず持つ（無言の行を作らない）
    #[test]
    fn 診断の一行は分類と理由を持つ() {
        let line = LastAutostart::failed(1, 3, "Tailscale 未セットアップ").log_line();
        assert!(line.contains("結果=failed"), "{line}");
        assert!(line.contains("試行=3"), "{line}");
        assert!(line.contains("分類=spawn-failed"), "{line}");
        assert!(line.contains("理由=Tailscale 未セットアップ"), "{line}");
        assert!(!line.contains('\n'), "1 行に収める: {line}");

        let ok = LastAutostart::started(1, 1).log_line();
        assert!(ok.contains("結果=started"), "{ok}");
    }

    // --- daemon が自分で降りたときの起こし直し（#3060）---

    fn recover(desired: bool, running: bool, exit_at: Option<u64>) -> RecoverInput {
        RecoverInput {
            legacy: false,
            desired,
            daemon_running: running,
            in_flight: false,
            exit_at_ms: exit_at,
            exit_restartable: true,
            watching_since_ms: 1_000,
            handled_at_ms: None,
        }
    }

    #[test]
    fn issue3060_見張っている間に理由つきで降りたら起こし直す() {
        assert_eq!(
            recover_decision(&recover(true, false, Some(5_000))),
            Some(5_000)
        );
    }

    /// ユーザーの `tako remote stop` は「起動していた」の記録を消すので起こし直さない
    #[test]
    fn issue3060_止めたdaemonは起こし直さない() {
        assert_eq!(recover_decision(&recover(false, false, Some(5_000))), None);
    }

    #[test]
    fn issue3060_起こし直さない形() {
        // daemon が居る・降りた記録が無い
        assert_eq!(recover_decision(&recover(true, true, Some(5_000))), None);
        assert_eq!(recover_decision(&recover(true, false, None)), None);
        // 見張りを始める前に降りた分は起動時の自動復帰が受け持つ
        assert_eq!(recover_decision(&recover(true, false, Some(999))), None);
        // 同じ記録で 2 度起こさない
        let mut handled = recover(true, false, Some(5_000));
        handled.handled_at_ms = Some(5_000);
        assert_eq!(recover_decision(&handled), None);
        // 次に降りた記録（時刻が違う）なら起こし直す
        handled.exit_at_ms = Some(9_000);
        assert_eq!(recover_decision(&handled), Some(9_000));
        // 起動ボタン・起動時の自動復帰と重ねない
        let mut busy = recover(true, false, Some(5_000));
        busy.in_flight = true;
        assert_eq!(recover_decision(&busy), None);
        // 起こし直してよい降り方でない
        let mut normal = recover(true, false, Some(5_000));
        normal.exit_restartable = false;
        assert_eq!(recover_decision(&normal), None);
        // A/B の旧アーム（修正前 = 起動時の 1 回だけ）
        let mut legacy = recover(true, false, Some(5_000));
        legacy.legacy = true;
        assert_eq!(recover_decision(&legacy), None);
    }

    #[test]
    fn issue3060_降りた記録は理由を持ちjsonを往復する() {
        let gave = crate::remote_accept::GaveUp {
            cause: crate::remote_accept::Cause::AcceptError {
                errno: "EMFILE".to_string(),
            },
            why: crate::remote_accept::GiveUpWhy::Budget,
            streak: 9,
            rearm_error: None,
        };
        let exit = DaemonExit::accept_failed(4242, &gave);
        assert_eq!(exit.reason, EXIT_REASON_ACCEPT_FAILED);
        assert_eq!(exit.errno.as_deref(), Some("EMFILE"));
        assert_eq!(exit.why, "budget");
        assert!(exit.restartable);
        assert!(exit.at_ms > 0);
        let json = serde_json::to_string(&exit).unwrap();
        let back: DaemonExit = serde_json::from_str(&json).unwrap();
        assert_eq!(back, exit);
        let line = exit.describe();
        assert!(line.contains("EMFILE") && line.contains("budget"), "{line}");
        // 起こし直せた記録はその理由を残す（旧版の入れ替えでなければ）
        let last = LastAutostart::recovered_from(1, 1, &serde_json::json!({}), &exit);
        assert_eq!(last.result, RESULT_STARTED);
        assert_eq!(last.reason.as_deref(), Some(REASON_RECOVERED_EXIT));
        assert!(last.detail.as_deref().is_some_and(|d| d.contains("EMFILE")));
        // 旧版の入れ替え（#2518）が重なればそちらを残す
        let renewed = serde_json::json!({ "renewed": { "previous_pid": 7 } });
        let last = LastAutostart::recovered_from(1, 1, &renewed, &exit);
        assert_eq!(last.reason.as_deref(), Some(REASON_REPLACED_GENERATION));
    }

    #[test]
    fn issue3083_記録の遅れの注入は検証プロセスの門の内側だけ() {
        use std::time::Duration;
        // 本番（門の外）は値があっても注入しない
        assert_eq!(record_delay_from(false, Some("3000")), None);
        // 門の内側: 正の整数だけ。空・0・数でない値は注入しない
        assert_eq!(
            record_delay_from(true, Some(" 3000 ")),
            Some(Duration::from_millis(3000))
        );
        for raw in [None, Some(""), Some("0"), Some("-5"), Some("3s")] {
            assert_eq!(record_delay_from(true, raw), None, "{raw:?}");
        }
        // 書き間違えた大きな値は上限で止める
        assert_eq!(
            record_delay_from(true, Some("999999999")),
            Some(Duration::from_millis(RECORD_DELAY_CAP_MS))
        );
    }
}
