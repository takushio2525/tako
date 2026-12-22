//! ctx_usage — claude のコンテキスト使用率（ctx%）とモデル名を**複数ソースから**解決する
//! （Issue #1021。#749 の自動ハンドオフ / #702 の残量バーの拠り所）
//!
//! ## 何を解決するか
//!
//! `claude agents --json` は **2.1.258 では `contextPercentUsed` / `model` を返さない**。
//! この経路だけに頼っていたので ctx% 依存機能（`orchestrator self` の `ctx_percent` /
//! `worker_status` / #749 の閾値判定 / チャットヘッダの残量バー）が静かに全滅していた。
//!
//! ## 実物調査（claude 2.1.258 / macOS / 2026-09-04 実測）
//!
//! 1. **`agents --json` からは消えた**。出力キーは `cwd` / `kind` / `name` / `pid` /
//!    `sessionId` / `startedAt` / `status` の 7 つだけ。`contextPercentUsed` は
//!    **バイナリの文字列表からも消えている**ので改名でもない（= 復活を待てない）
//! 2. **セッション台帳（#1011 の `<config dir>/sessions/<pid>.json`）にも無い**。
//!    全キー和集合を採取して確認した
//! 3. **claude 自身の式は transcript から再現できる**。statusLine フックの stdin JSON
//!    （`.context_window.used_percentage`）の算出は
//!
//!    ```text
//!    used% = clamp(round(total_input_tokens / context_window_size * 100), 0, 100)
//!    total_input_tokens = input_tokens + cache_creation_input_tokens + cache_read_input_tokens
//!    ```
//!
//!    分子は**最後の API 応答の usage** = transcript の最後の assistant 行の
//!    `message.usage` そのもの。`message.model` も同じ行にある
//! 4. **`context_window_size` はどこにもファイルとして残っていない**。transcript の
//!    全行種別にも `~/.claude.json`（`autoCompactWindowsCache` = null）にも無く、
//!    上流は「`[1m]` 接尾辞」「組織モデルカタログの `native_1m` フラグ」
//!    「`CLAUDE_CODE_MAX_CONTEXT_TOKENS`」「auto-compact の窓」から実行時に解決している。
//!    **つまり静的な表は原理的に権威になれない**
//! 5. **画面（screen）は「claude 自身の答え」だが、既定構成では出ない**。組み込み表示
//!    （`NN% context used` / `NN% until auto-compact` / `Context low (NN% remaining)`）は
//!    `warn` 閾値 = `窓 - 33000` トークンを超えるまで**何も描かない**（1M 窓なら ~96.7%）。
//!    `ctx NN%` が普段見えているのはユーザーが設定した statusLine スクリプトの出力
//!
//! ## だから優先順は「画面 → transcript」
//!
//! - **画面**が数値を出しているならそれが正（claude 自身が計算した答え。窓の推定が要らない）
//! - 画面が黙っていれば **transcript**（式は厳密。ただし窓の解決が要る）
//! - どちらも駄目なら **none + 理由**（`null` を無説明で返さない）
//!
//! 両方あるときは**突き合わせて差を申告する**（`screen_delta`）。上流が窓の決め方を
//! 変えたら差として現れるので、静かに嘘をつくのではなく気づける（#1011 の
//! 「自己検証つきの内部レイアウト利用」と同じ型）。
//!
//! ## 窓の宣言表の根拠
//!
//! `declared_context_window` は**実測できたものと、その族**だけを返し、それ以外は
//! `None`（= 推測しない）。実測は本番の稼働セッションで
//! **8 ペイン / 3 モデル（`claude-opus-5` / `claude-fable-5` / `claude-fable-5-1`）**が
//! 窓 1,000,000 で画面の `ctx NN%` と**すべて一致**した（200,000 を要求する値は 1 つも無い）。
//!
//! ## mod の報告が先頭（#1880。エピック #1877 の S2）
//!
//! tako mod（FR-2.42）の報告が新鮮なら、それが**画面より先**に来る（[`resolve_full`]）。
//! mod の `percent` は claude 自身が `$.session.usage()` で答えた値で、**窓（`window`）も
//! claude 自身が答える**ので `declared_context_window` の推測が要らない。statusLine を
//! 設定していない利用者（画面に ctx が出ない構成）でも取れる。報告が無い・古い・止まったら
//! 今の「画面 → transcript」へ落ち、落ちた理由を [`CtxResolution::mod_reason`] に残す
//! （黙らない）。画面も数値を出していれば突き合わせて差を `screen_delta` に出す
//! （#1021 の自己検証を続ける）。
//!
//! ## 閾値と比べる値は `percent` ではなく `judged`（#3144）
//!
//! claude には窓が 2 つある（2.1.353 の mod の型定義と、偽 Messages API につないだ実物で実測）:
//!
//! - **モデルの窓**（`context_window_size`）: `$.session.usage()` の `window` / `percent`、classic の
//!   フックの `context_window` はこちら。`percent`（= 応答の `ctx_percent`）もこちらに対する割合
//! - **自動圧縮の窓**: statusLine の `used_percentage` と `/context` はこちら。大きさはセッションごとに
//!   違う（`/autocompact`・設定・アカウント・実験・モデルの既定。同じ版で 40 万・72.6 万・100 万を実測）
//!   ので、**表でも定数でも決めない**。`$.session.usage({ breakdown: 'summary' })` の `rawMaxTokens` を
//!   mod が報告のたびに読み直して運ぶ
//!
//! 自動圧縮はモデルの窓ではなく圧縮の窓（− 33,000 トークン）で起きるので、引き継ぎの閾値・
//! `context_high`・帯の警告は [`CtxResolution::judged`]（2 つの割合の大きいほう）と比べる。
//! 圧縮の窓が分からないときは推測せず、画面が大きい値を出していればそれを、無ければ今までどおり
//! `percent` を使う（[`judge`]）。

/// ctx% の取得元（応答の `ctx_source`）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CtxSource {
    /// tako mod の報告（`$.session.usage()`。#1880）= claude 自身の答え。窓も claude が答える
    Mod,
    /// ペインの画面（TUI フッター / statusLine の出力）= claude 自身の答え
    Screen,
    /// transcript の最後の assistant 行の usage から上流と同じ式で算出
    Transcript,
    /// 採れなかった（`CtxResolution::reason` に理由が入る）
    None,
}

impl CtxSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Mod => "mod",
            Self::Screen => "screen",
            Self::Transcript => "transcript",
            Self::None => "none",
        }
    }
}

/// ctx% が採れなかった理由（応答の `ctx_reason`。**無説明の null を返さない**ため）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CtxUnavailable {
    /// セッションを特定できなかった（transcript を引く鍵が無い）
    NoSession,
    /// セッションに対応する transcript が見つからない
    NoTranscript,
    /// transcript にまだ assistant の usage が無い（1 ターンも走っていない）
    NoUsage,
    /// モデルに対する文脈窓が分からない（**推測しない**）
    UnknownContextWindow,
    /// `TAKO_1021_LEGACY=1`（#1021 前の挙動 = `agents --json` の値だけ）
    Legacy,
}

impl CtxUnavailable {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NoSession => "no_session",
            Self::NoTranscript => "no_transcript",
            Self::NoUsage => "no_usage",
            Self::UnknownContextWindow => "unknown_context_window",
            Self::Legacy => "legacy_env",
        }
    }
}

/// 画面から読めた材料（`AgentMetrics` の ctx / model 部分）
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScreenCtx {
    /// 画面が出していた使用率（0–100）
    pub percent: Option<u32>,
    /// 画面が出していたモデル表示名（例: `Opus 5`）
    pub model: Option<String>,
}

impl ScreenCtx {
    pub fn is_empty(&self) -> bool {
        self.percent.is_none() && self.model.is_none()
    }
}

/// transcript から読めた材料（最後の assistant 行の usage）
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TranscriptCtx {
    /// `input + cache_creation + cache_read`（上流の `total_input_tokens` と同じ）
    pub total_input_tokens: u64,
    /// `message.model`（モデル **id**。例: `claude-opus-5`）
    pub model: Option<String>,
}

/// tako mod の報告から採った材料（#1880。`$.session.usage()` と `$.session.model()`）
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModCtx {
    /// claude が答えた使用率。**最初の API 応答までは欠ける**（0 埋めしない = 未観測）
    pub percent: Option<u32>,
    /// 分子（`input + cache_read + cache_creation`）。`percent` と同じく欠けうる
    pub tokens: Option<u64>,
    /// claude 自身が答えた文脈窓（起動直後から入る）
    pub window: Option<u64>,
    /// モデル id（例: `claude-haiku-5-5`）
    pub model: Option<String>,
    /// 自動圧縮の窓（#3144。claude の答え。分からなければ `NotReported`）
    pub compact: CompactReport,
}

/// 自動圧縮の窓（#3144。`$.session.usage({ breakdown: 'summary' })` の `rawMaxTokens` ほか）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompactWindow {
    /// 窓の大きさ（トークン）。statusLine の `used_percentage` と `/context` の分母
    pub window: u64,
    /// 自動圧縮が走るトークン数（`autoCompactThreshold`。実測は 窓 − 33,000）
    pub at: Option<u64>,
}

/// mod が自動圧縮の窓について答えたこと（#3144）
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CompactReport {
    /// 答えが無い（圧縮の窓を運ばない版の mod か、`breakdown` を答えない版の Claude Code）
    #[default]
    NotReported,
    /// 自動圧縮が切られている（`isAutoCompactEnabled = false`）
    Off,
    On(CompactWindow),
}

/// 報告は新鮮だが自動圧縮の窓が載っていないときの `compact_reason`（#3144）
pub const MOD_NO_COMPACT_WINDOW: &str = "mod_no_compact_window";
/// 自動圧縮が切られているときの `compact_reason`（#3144。圧縮されないので割合を出さない）
pub const AUTO_COMPACT_OFF: &str = "auto_compact_off";
/// mod の段を通らない呼び出しの `compact_reason`（#3144）
pub const COMPACT_NOT_ASKED: &str = "mod_not_asked";

/// 閾値と比べる値（#3144）をどの割合から採ったか（応答の `ctx_judged_by`）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CtxJudgedBy {
    /// `percent`（応答の `ctx_percent`）
    CtxPercent,
    /// 自動圧縮の窓に対する割合（応答の `ctx_compact_percent`）
    CompactWindow,
    /// 画面の値（圧縮の窓が分からず、画面のほうが大きい値を出しているとき）
    Screen,
}

impl CtxJudgedBy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CtxPercent => "ctx_percent",
            Self::CompactWindow => "compact_window",
            Self::Screen => "screen",
        }
    }
}

/// 閾値と比べる値（#3144）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CtxJudged {
    pub percent: u32,
    pub by: CtxJudgedBy,
}

/// mod の段への入力（#1880）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModCtxInput {
    /// 新鮮な報告がある（鮮度の判定は `claude_mod::ModHub::lookup`）
    Fresh(ModCtx),
    /// 使えない。中身は落ちた理由のコード（`claude_mod::ModUnavailable::code` の語彙）
    Unavailable(&'static str),
}

/// 報告は新鮮だが ctx% がまだ無い（最初の API 応答の前）ときの `mod_reason`
pub const MOD_NO_USAGE: &str = "mod_no_usage";

/// 解決結果
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CtxResolution {
    pub percent: Option<u32>,
    pub source: CtxSource,
    /// モデル名（mod / transcript 由来ならモデル id、画面由来なら表示名）
    pub model: Option<String>,
    /// mod が答えた文脈窓、または transcript から算出したときに使った文脈窓
    pub window: Option<u64>,
    /// `source == None` のときの理由
    pub reason: Option<CtxUnavailable>,
    /// 画面と比べ先（mod か transcript）の両方が数値を出したときの差（画面 − 比べ先）。
    /// 丸め誤差の範囲（±1）を超えたら、どちらかが実態とずれている合図
    pub screen_delta: Option<i32>,
    /// mod を使わなかった理由（#1880。`None` = mod を使った、または mod の段を通らない呼び出し）
    pub mod_reason: Option<&'static str>,
    /// 自動圧縮の窓（#3144。`None` なら理由が `compact_reason` に入る）
    pub compact: Option<CompactWindow>,
    /// 自動圧縮の窓に対する使用率（#3144。statusLine の `used_percentage` と同じ値）
    pub compact_percent: Option<u32>,
    /// `compact_percent == None` のときの理由（#3144）
    pub compact_reason: Option<&'static str>,
    /// **閾値と比べる値**（#3144。`percent` を直に比べない）
    pub judged: Option<CtxJudged>,
}

impl CtxResolution {
    fn unavailable(reason: CtxUnavailable, model: Option<String>) -> Self {
        Self {
            percent: None,
            source: CtxSource::None,
            model,
            window: None,
            reason: Some(reason),
            screen_delta: None,
            mod_reason: None,
            compact: None,
            compact_percent: None,
            compact_reason: Some(COMPACT_NOT_ASKED),
            judged: None,
        }
    }

    /// 閾値（%）以上か（#3144。応答の `ctx_over_threshold`）。値が無ければ `None`
    pub fn over_threshold(&self, threshold: u32) -> Option<bool> {
        self.judged.map(|j| j.percent >= threshold)
    }

    /// 圧縮の窓と閾値と比べる値を埋める（#3144）。`tokens` は**mod が答えた分子だけ**を受ける:
    /// 圧縮の直後は次の応答まで mod の分子が欠け、transcript の最後の usage は圧縮前のものなので、
    /// それを圧縮の窓で割ると「圧縮したばかりなのに 90%」になる
    fn with_compact(
        mut self,
        compact: Result<CompactReport, &'static str>,
        tokens: Option<u64>,
        screen_percent: Option<u32>,
        legacy: bool,
    ) -> Self {
        (self.compact, self.compact_percent, self.compact_reason) = match compact {
            Ok(CompactReport::On(w)) => match tokens.and_then(|t| used_percent(t, w.window)) {
                Some(p) => (Some(w), Some(p), None),
                None => (Some(w), None, Some(MOD_NO_USAGE)),
            },
            Ok(CompactReport::Off) => (None, None, Some(AUTO_COMPACT_OFF)),
            Ok(CompactReport::NotReported) => (None, None, Some(MOD_NO_COMPACT_WINDOW)),
            Err(why) => (None, None, Some(why)),
        };
        // 画面で補うのは圧縮の窓が分からないときだけ（分かっていれば claude の答えで足りる =
        // 画面の読み違いで早まった引き継ぎを起こさない）
        let unknown = !matches!(compact, Ok(CompactReport::On(_) | CompactReport::Off));
        self.judged = judge(
            self.percent,
            self.compact_percent,
            screen_percent.filter(|_| unknown),
            legacy,
        );
        self
    }

    /// 画面と transcript の差が丸め誤差（±1）を超えているか。
    /// 超えていれば窓の宣言が実態と食い違っている（申告して気づけるようにする）
    pub fn window_looks_wrong(&self) -> bool {
        self.screen_delta.is_some_and(|d| d.abs() > 1)
    }
}

/// 上流と同じ式で使用率を出す（`czt` の実装。実測で画面の値と一致することを確認済み）
pub fn used_percent(total_input_tokens: u64, window: u64) -> Option<u32> {
    if window == 0 {
        return None;
    }
    // round(t / w * 100) を整数演算で（f64 の丸めに依存しない）。
    // 2 倍した商を切り上げ半分にするので 0.5 は上へ丸まる（上流の `Math.round` と同じ）
    let scaled = total_input_tokens.checked_mul(200)? / window;
    Some(scaled.div_ceil(2).min(100) as u32)
}

/// 閾値と比べる値を選ぶ（#3144。純関数）。候補のうち**いちばん大きいもの**で、並べば `percent` を採る
/// （= モデルの窓と圧縮の窓が同じセッションでは今までどおり）。
///
/// `legacy` は #3144 前の挙動（`percent` だけを見る。[`issue3144_legacy`]）
pub fn judge(
    percent: Option<u32>,
    compact_percent: Option<u32>,
    screen_percent: Option<u32>,
    legacy: bool,
) -> Option<CtxJudged> {
    let base = percent.map(|percent| CtxJudged {
        percent,
        by: CtxJudgedBy::CtxPercent,
    });
    if legacy {
        return base;
    }
    [
        (compact_percent, CtxJudgedBy::CompactWindow),
        (screen_percent, CtxJudgedBy::Screen),
    ]
    .into_iter()
    .filter_map(|(percent, by)| percent.map(|percent| CtxJudged { percent, by }))
    .fold(base, |best, c| match best {
        Some(b) if b.percent >= c.percent => Some(b),
        _ => Some(c),
    })
}

/// #3144 の A/B の env（`1` = 修正前の判定 = モデルの窓に対する割合だけを閾値と比べる）
pub const ISSUE3144_LEGACY_ENV: &str = "TAKO_3144_LEGACY";

/// #3144 の A/B が立っているか（検証プロセスの外では常に false = 本番では効かない）
pub fn issue3144_legacy() -> bool {
    static LEGACY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *LEGACY.get_or_init(|| {
        crate::paths::is_verification_process()
            && std::env::var(ISSUE3144_LEGACY_ENV).ok().as_deref() == Some("1")
    })
}

/// 画面の使用率と実トークン数から文脈窓を逆算する（自己検証用）。
/// 画面の % は整数へ丸められているので、**候補のどれかへ収まるか**だけを見る
pub fn implied_window(total_input_tokens: u64, percent: u32) -> Option<u64> {
    if percent == 0 || percent >= 100 {
        return None;
    }
    WINDOW_CANDIDATES
        .iter()
        .copied()
        .find(|w| used_percent(total_input_tokens, *w) == Some(percent))
}

/// 実運用で観測される文脈窓の候補（逆算のスナップ先）
pub const WINDOW_CANDIDATES: [u64; 3] = [1_000_000, 500_000, 200_000];

/// モデル id → 文脈窓。**分からないものは `None`**（推測して 5 倍ずれた ctx% を
/// 出すより、採れなかったと言う方が安全 = 早すぎる自動ハンドオフを起こさない）。
///
/// 根拠:
/// - `[1m]` 接尾辞は上流が無条件に 1M と解釈する（`/\[1m\]/i` の判定を実測）
/// - Claude 5 族（opus-5 / sonnet-5 / fable-5*）は本番の稼働セッションで
///   **8 ペイン / 3 モデルが窓 1M で画面の値と一致**（`claude-sonnet-5` は同族からの
///   宣言で、単体では未実測）
/// - それ以前の族は**未実測**なので返さない（画面が出しているときはそちらが使われる）
pub fn declared_context_window(model_id: &str) -> Option<u64> {
    let m = model_id.to_ascii_lowercase();
    if m.contains("[1m]") || m.contains("-1m") {
        return Some(1_000_000);
    }
    // `claude-opus-5` / `claude-fable-5-1` / `claude-sonnet-5-20260101` 等
    for family in ["opus-5", "sonnet-5", "fable-5"] {
        if let Some(rest) = m.split_once(family).map(|(_, rest)| rest) {
            // 族名の直後は終端か区切り（`-` / `.`）。`opus-50` のような別物を拾わない
            if rest.is_empty() || rest.starts_with('-') || rest.starts_with('.') {
                return Some(1_000_000);
            }
        }
    }
    None
}

/// 画面 → transcript → none の優先順で解決する。
///
/// **画面を先に見る**のは、画面の数値が claude 自身の計算結果であり文脈窓の推定を
/// 一切要らないため。transcript は式は厳密だが窓の解決が推定を含む
pub fn resolve(screen: Option<&ScreenCtx>, transcript: Option<&TranscriptCtx>) -> CtxResolution {
    resolve_with_window(screen, transcript, None).with_compact(
        Err(COMPACT_NOT_ASKED),
        None,
        screen.and_then(|s| s.percent),
        issue3144_legacy(),
    )
}

/// mod → 画面 → transcript → none の優先順で解決する（#1880。**4 経路はこれを通る**）。
///
/// - mod の報告が新鮮で `percent` があればそれを採る（`source = Mod`。窓も mod の値）。
///   画面も数値を出していれば差を `screen_delta` に出す（自己検証）
/// - 新鮮だが `percent` が欠ける（最初の API 応答の前）なら落ちるが、**窓は mod の値**を
///   transcript の計算に使う（`declared_context_window` の推測より確か）
/// - どちらでもなければ [`resolve`] と同じ。落ちた理由は `mod_reason` に残す
/// - どの段で答えても、圧縮の窓と閾値と比べる値（`judged`）は mod の報告から埋める（#3144）
pub fn resolve_full(
    mod_ctx: &ModCtxInput,
    screen: Option<&ScreenCtx>,
    transcript: Option<&TranscriptCtx>,
) -> CtxResolution {
    resolve_full_with(mod_ctx, screen, transcript, issue3144_legacy())
}

/// [`resolve_full`] の #3144 の A/B を引数で受ける版（テストが env を触らないため）
pub fn resolve_full_with(
    mod_ctx: &ModCtxInput,
    screen: Option<&ScreenCtx>,
    transcript: Option<&TranscriptCtx>,
    legacy_3144: bool,
) -> CtxResolution {
    let (compact, tokens) = match mod_ctx {
        ModCtxInput::Fresh(c) => (Ok(c.compact), c.tokens),
        ModCtxInput::Unavailable(why) => (Err(*why), None),
    };
    resolve_source(mod_ctx, screen, transcript).with_compact(
        compact,
        tokens,
        screen.and_then(|s| s.percent),
        legacy_3144,
    )
}

/// [`resolve_full`] の `percent` の段（mod → 画面 → transcript → none）
fn resolve_source(
    mod_ctx: &ModCtxInput,
    screen: Option<&ScreenCtx>,
    transcript: Option<&TranscriptCtx>,
) -> CtxResolution {
    let fresh = match mod_ctx {
        ModCtxInput::Fresh(c) => Some(c),
        ModCtxInput::Unavailable(_) => None,
    };
    if let Some((c, p)) = fresh.and_then(|c| c.percent.map(|p| (c, p))) {
        let screen_delta = screen
            .and_then(|s| s.percent)
            .map(|s| i64::from(s) as i32 - i64::from(p) as i32);
        return CtxResolution {
            percent: Some(p),
            source: CtxSource::Mod,
            // mod のモデル id を優先（画面の表示名は補助）
            model: c
                .model
                .clone()
                .or_else(|| screen.and_then(|s| s.model.clone())),
            window: c.window,
            reason: None,
            screen_delta,
            mod_reason: None,
            compact: None,
            compact_percent: None,
            compact_reason: None,
            judged: None,
        };
    }
    let mut r = resolve_with_window(screen, transcript, fresh.and_then(|c| c.window));
    r.mod_reason = Some(match mod_ctx {
        ModCtxInput::Fresh(_) => MOD_NO_USAGE,
        ModCtxInput::Unavailable(code) => code,
    });
    if r.model.is_none() {
        r.model = fresh.and_then(|c| c.model.clone());
    }
    r
}

/// [`resolve`] の本体。`known_window` は claude 自身が答えた窓（mod。#1880）で、
/// あれば画面からの逆算・宣言表より先に使う
fn resolve_with_window(
    screen: Option<&ScreenCtx>,
    transcript: Option<&TranscriptCtx>,
    known_window: Option<u64>,
) -> CtxResolution {
    let screen_percent = screen.and_then(|s| s.percent);
    let screen_model = screen.and_then(|s| s.model.clone());

    // transcript 側の算出（窓が分かるときだけ）
    let mut window = None;
    let mut transcript_percent = None;
    let mut transcript_reason = CtxUnavailable::NoTranscript;
    if let Some(t) = transcript {
        if t.total_input_tokens == 0 {
            transcript_reason = CtxUnavailable::NoUsage;
        } else {
            // 画面が数値を出しているなら、まず**実測から窓を逆算**して使う
            // （宣言表が古くても実態に追従する）。合わなければ宣言表へ落ちる
            let calibrated = screen_percent.and_then(|p| implied_window(t.total_input_tokens, p));
            let declared = t.model.as_deref().and_then(declared_context_window);
            match known_window.or(calibrated).or(declared) {
                Some(w) => {
                    window = Some(w);
                    transcript_percent = used_percent(t.total_input_tokens, w);
                }
                None => transcript_reason = CtxUnavailable::UnknownContextWindow,
            }
        }
    }

    // モデル名は画面の表示名を優先し、無ければ transcript のモデル id
    let model = screen_model.or_else(|| transcript.and_then(|t| t.model.clone()));

    let screen_delta = match (screen_percent, transcript_percent) {
        (Some(s), Some(t)) => Some(i64::from(s) as i32 - i64::from(t) as i32),
        _ => None,
    };

    if let Some(p) = screen_percent {
        return CtxResolution {
            percent: Some(p),
            source: CtxSource::Screen,
            model,
            window,
            reason: None,
            screen_delta,
            mod_reason: None,
            compact: None,
            compact_percent: None,
            compact_reason: None,
            judged: None,
        };
    }
    if let Some(p) = transcript_percent {
        return CtxResolution {
            percent: Some(p),
            source: CtxSource::Transcript,
            model,
            window,
            reason: None,
            screen_delta: None,
            mod_reason: None,
            compact: None,
            compact_percent: None,
            compact_reason: None,
            judged: None,
        };
    }
    let reason = if transcript.is_none() {
        CtxUnavailable::NoTranscript
    } else {
        transcript_reason
    };
    CtxResolution::unavailable(reason, model)
}

/// セッションを特定できなかったとき（transcript を引く鍵が無い）でも、
/// 画面が数値を出していればそれを使う
pub fn resolve_without_session(screen: Option<&ScreenCtx>) -> CtxResolution {
    let mut r = resolve(screen, None);
    if r.source == CtxSource::None {
        r.reason = Some(CtxUnavailable::NoSession);
    }
    r
}

/// `TAKO_1021_LEGACY=1` のときの結果（#1021 前 = `agents --json` の値だけ）
pub fn legacy_resolution() -> CtxResolution {
    CtxResolution {
        compact_reason: Some(CtxUnavailable::Legacy.as_str()),
        ..CtxResolution::unavailable(CtxUnavailable::Legacy, None)
    }
}

/// `TAKO_1021_LEGACY=1` が置かれているか（A/B 用。同一バイナリで旧挙動へ戻せる）
pub fn legacy_env() -> bool {
    std::env::var_os("TAKO_1021_LEGACY").is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 上流と同じ式で使用率を出す() {
        // 実測（2026-09-04 / claude 2.1.258）: 画面が ctx 33% のとき
        // transcript の total_input_tokens は 334286、窓は 1,000,000
        assert_eq!(used_percent(334_286, 1_000_000), Some(33));
        // 丸めは round（0.5 は切り上げ）
        assert_eq!(used_percent(5_000, 1_000_000), Some(1)); // 0.5 → 1
        assert_eq!(used_percent(4_999, 1_000_000), Some(0)); // 0.4999 → 0
        assert_eq!(used_percent(335_000, 1_000_000), Some(34)); // 33.5 → 34
                                                                // clamp（窓を超えても 100 で止まる）
        assert_eq!(used_percent(2_000_000, 1_000_000), Some(100));
        assert_eq!(used_percent(0, 1_000_000), Some(0));
        // 窓 0 は答えを出さない（0 除算を作らない）
        assert_eq!(used_percent(1_000, 0), None);
    }

    #[test]
    fn 本番で実測した8組がすべて窓1mで画面と一致する() {
        // 2026-09-04 本番の稼働ペイン（画面の ctx% ↔ transcript の total_input_tokens）。
        // 窓 1,000,000 で 8/8 一致し、200,000 を要求する組は 1 つも無かった
        let measured: [(u64, u32, &str); 8] = [
            (373_836, 37, "claude-opus-5"),
            (375_966, 38, "claude-opus-5"),
            (417_323, 42, "claude-fable-5-1"),
            (471_550, 47, "claude-fable-5-1"),
            (288_617, 29, "claude-fable-5"),
            (269_902, 27, "claude-fable-5"),
            (215_905, 22, "claude-fable-5"),
            (122_429, 12, "claude-fable-5"),
        ];
        for (tokens, screen_pct, model) in measured {
            let window = declared_context_window(model)
                .unwrap_or_else(|| panic!("{model} の窓が宣言表に無い"));
            assert_eq!(window, 1_000_000, "{model}");
            assert_eq!(
                used_percent(tokens, window),
                Some(screen_pct),
                "{model} tokens={tokens}"
            );
            // 逆算でも同じ窓へ収まる（自己検証が空振りしない）
            assert_eq!(implied_window(tokens, screen_pct), Some(1_000_000));
        }
    }

    #[test]
    fn 宣言表は実測できた族と1m接尾辞だけを返す() {
        for id in [
            "claude-opus-5",
            "claude-sonnet-5",
            "claude-fable-5",
            "claude-fable-5-1",
            "claude-opus-5-20260101",
            "claude-sonnet-4-5[1m]",
        ] {
            assert_eq!(declared_context_window(id), Some(1_000_000), "{id}");
        }
        // **未実測の族は推測しない**（5 倍ずれた ctx% で早すぎる自動ハンドオフを起こさない）
        for id in [
            "claude-opus-4-6",
            "claude-sonnet-4-5",
            "claude-haiku-4-5-20251001",
            "claude-3-opus",
            "",
            "gpt-5.6-sol",
        ] {
            assert_eq!(declared_context_window(id), None, "{id}");
        }
        // 族名の途中一致で拾わない
        assert_eq!(declared_context_window("claude-opus-50"), None);
    }

    #[test]
    fn 画面が数値を出していれば画面が勝つ() {
        let screen = ScreenCtx {
            percent: Some(33),
            model: Some("Opus 5".into()),
        };
        let t = TranscriptCtx {
            total_input_tokens: 334_286,
            model: Some("claude-opus-5".into()),
        };
        let r = resolve(Some(&screen), Some(&t));
        assert_eq!(r.percent, Some(33));
        assert_eq!(r.source, CtxSource::Screen);
        assert_eq!(r.source.as_str(), "screen");
        // モデルは画面の表示名を優先
        assert_eq!(r.model.as_deref(), Some("Opus 5"));
        // 自己検証: 一致していれば差 0
        assert_eq!(r.screen_delta, Some(0));
        assert!(!r.window_looks_wrong());
    }

    #[test]
    fn 画面が黙っていればtranscriptから算出する() {
        let t = TranscriptCtx {
            total_input_tokens: 334_286,
            model: Some("claude-opus-5".into()),
        };
        let r = resolve(None, Some(&t));
        assert_eq!(r.percent, Some(33));
        assert_eq!(r.source, CtxSource::Transcript);
        assert_eq!(r.window, Some(1_000_000));
        // 画面にモデル名が無いときはモデル id が入る
        assert_eq!(r.model.as_deref(), Some("claude-opus-5"));
        assert_eq!(r.screen_delta, None);
        assert_eq!(r.reason, None);
    }

    #[test]
    fn 画面のモデル名だけでも拾う() {
        // statusline が伸びて ctx 行だけ窓から押し出された / 逆に model 行だけ残った、を両方
        let screen = ScreenCtx {
            percent: None,
            model: Some("Fable 5.1".into()),
        };
        let t = TranscriptCtx {
            total_input_tokens: 417_323,
            model: Some("claude-fable-5-1".into()),
        };
        let r = resolve(Some(&screen), Some(&t));
        assert_eq!(r.percent, Some(42));
        assert_eq!(r.source, CtxSource::Transcript);
        assert_eq!(r.model.as_deref(), Some("Fable 5.1"));
    }

    #[test]
    fn 窓が分からないモデルは画面が無ければ採らない() {
        let t = TranscriptCtx {
            total_input_tokens: 100_000,
            model: Some("claude-opus-4-6".into()),
        };
        let r = resolve(None, Some(&t));
        assert_eq!(r.percent, None);
        assert_eq!(r.source, CtxSource::None);
        assert_eq!(r.reason, Some(CtxUnavailable::UnknownContextWindow));
        assert_eq!(r.reason.unwrap().as_str(), "unknown_context_window");
        // モデル名は分かっているので返す（理由の切り分けに使える）
        assert_eq!(r.model.as_deref(), Some("claude-opus-4-6"));
    }

    #[test]
    fn 窓が分からないモデルでも画面があれば逆算して補える() {
        // 宣言表に無い族でも、画面が数値を出していれば窓を逆算できる（表が古くても追従）
        let screen = ScreenCtx {
            percent: Some(50),
            model: None,
        };
        let t = TranscriptCtx {
            total_input_tokens: 100_000,
            model: Some("claude-opus-4-6".into()),
        };
        let r = resolve(Some(&screen), Some(&t));
        assert_eq!(r.percent, Some(50));
        assert_eq!(r.source, CtxSource::Screen);
        assert_eq!(r.window, Some(200_000));
        assert_eq!(r.screen_delta, Some(0));
    }

    #[test]
    fn 窓の宣言が実態とずれていれば差として現れる() {
        // 画面 10% / トークン 100_000 → 実態の窓は 1M。宣言が 200K だと transcript は 50%
        // になるので差 -40 が出る（**画面が勝つので答えは間違わない**）
        let screen = ScreenCtx {
            percent: Some(10),
            model: None,
        };
        let t = TranscriptCtx {
            total_input_tokens: 100_000,
            model: Some("claude-opus-4-6".into()),
        };
        // 逆算が効くケースなので差は出ない
        let r = resolve(Some(&screen), Some(&t));
        assert_eq!(r.window, Some(1_000_000));
        assert_eq!(r.screen_delta, Some(0));

        // 逆算がどの候補にも収まらない（= 上流が未知の窓を使った）ときは宣言表へ落ち、差が出る
        let screen = ScreenCtx {
            percent: Some(7),
            model: None,
        };
        let t = TranscriptCtx {
            total_input_tokens: 334_286,
            model: Some("claude-opus-5".into()),
        };
        let r = resolve(Some(&screen), Some(&t));
        assert_eq!(r.percent, Some(7), "画面が勝つ");
        assert_eq!(r.window, Some(1_000_000), "宣言表へ落ちる");
        assert_eq!(r.screen_delta, Some(7 - 33));
        assert!(r.window_looks_wrong());
    }

    #[test]
    fn 材料が無ければ理由を返す() {
        let r = resolve(None, None);
        assert_eq!(r.source, CtxSource::None);
        assert_eq!(r.reason, Some(CtxUnavailable::NoTranscript));

        // 1 ターンも走っていない（usage がまだ無い）
        let t = TranscriptCtx {
            total_input_tokens: 0,
            model: None,
        };
        let r = resolve(None, Some(&t));
        assert_eq!(r.reason, Some(CtxUnavailable::NoUsage));

        // セッションが特定できない
        let r = resolve_without_session(None);
        assert_eq!(r.reason, Some(CtxUnavailable::NoSession));
        assert_eq!(r.reason.unwrap().as_str(), "no_session");

        // セッション不明でも画面が出していれば採れる
        let screen = ScreenCtx {
            percent: Some(20),
            model: None,
        };
        let r = resolve_without_session(Some(&screen));
        assert_eq!(r.percent, Some(20));
        assert_eq!(r.source, CtxSource::Screen);
        assert_eq!(r.reason, None);
    }

    #[test]
    fn legacyは理由つきでnullを返す() {
        let r = legacy_resolution();
        assert_eq!(r.percent, None);
        assert_eq!(r.source, CtxSource::None);
        assert_eq!(r.reason, Some(CtxUnavailable::Legacy));
        assert_eq!(r.reason.unwrap().as_str(), "legacy_env");
    }

    fn fresh(percent: Option<u32>, window: Option<u64>) -> ModCtxInput {
        ModCtxInput::Fresh(ModCtx {
            percent,
            tokens: percent.map(|p| u64::from(p) * 10_000),
            window,
            model: Some("claude-haiku-5-5".into()),
            ..ModCtx::default()
        })
    }

    #[test]
    fn issue1880_新鮮なmodの値が画面より先に来て差を申告する() {
        let screen = ScreenCtx {
            percent: Some(9),
            model: Some("Haiku 5.5".into()),
        };
        let r = resolve_full(&fresh(Some(6), Some(1_000_000)), Some(&screen), None);
        assert_eq!(r.percent, Some(6));
        assert_eq!(r.source, CtxSource::Mod);
        assert_eq!(r.source.as_str(), "mod");
        assert_eq!(r.window, Some(1_000_000), "窓は claude 自身の答え");
        assert_eq!(r.model.as_deref(), Some("claude-haiku-5-5"));
        assert_eq!(r.mod_reason, None);
        // 自己検証: 画面 − mod の差（丸め誤差を超えたら warnings の材料）
        assert_eq!(r.screen_delta, Some(3));
        assert!(r.window_looks_wrong());
    }

    #[test]
    fn issue1880_画面にctxが出ない構成でもmodから取れる() {
        // statusLine を外した claude = 画面は ctx を描かない（1M 窓では ~96.7% まで黙る）
        let r = resolve_full(&fresh(Some(42), Some(200_000)), None, None);
        assert_eq!((r.percent, r.source), (Some(42), CtxSource::Mod));
        assert_eq!(r.screen_delta, None);
    }

    #[test]
    fn issue1880_初回応答の前は落ちるが窓はmodの値を使う() {
        // 宣言表に無い族でも、mod が窓を答えていれば transcript から算出できる
        let t = TranscriptCtx {
            total_input_tokens: 100_000,
            model: Some("claude-haiku-4-5".into()),
        };
        assert_eq!(declared_context_window("claude-haiku-4-5"), None);
        let r = resolve_full(&fresh(None, Some(200_000)), None, Some(&t));
        assert_eq!(r.percent, Some(50));
        assert_eq!(r.source, CtxSource::Transcript);
        assert_eq!(r.window, Some(200_000));
        assert_eq!(r.mod_reason, Some(MOD_NO_USAGE));
        // 何も無ければ none + 理由 + mod の理由。モデルは mod から
        let r = resolve_full(&fresh(None, Some(1_000_000)), None, None);
        assert_eq!(r.source, CtxSource::None);
        assert_eq!(r.reason, Some(CtxUnavailable::NoTranscript));
        assert_eq!(r.mod_reason, Some(MOD_NO_USAGE));
        assert_eq!(r.model.as_deref(), Some("claude-haiku-5-5"));
    }

    // --- #3144: 閾値と比べる値 ---

    /// 報告された 2 つの窓（モデルの窓は 100 万のまま）
    fn fresh_3144(tokens: Option<u64>, compact: CompactReport) -> ModCtxInput {
        ModCtxInput::Fresh(ModCtx {
            percent: tokens.and_then(|t| used_percent(t, 1_000_000)),
            tokens,
            window: Some(1_000_000),
            model: Some("claude-opus-5-6".into()),
            compact,
        })
    }

    /// 2.1.353 の実測: 自動圧縮は 窓 − 33,000 トークンで走る（40 万 → 36.7 万・100 万 → 96.7 万）
    fn on(window: u64) -> CompactReport {
        CompactReport::On(CompactWindow {
            window,
            at: Some(window - 33_000),
        })
    }

    /// 新しい判定と、#3144 前の判定（A/B の腕）を同じ材料で出す
    fn both(m: &ModCtxInput, screen: Option<&ScreenCtx>) -> (CtxResolution, CtxResolution) {
        (
            resolve_full_with(m, screen, None, false),
            resolve_full_with(m, screen, None, true),
        )
    }

    const THRESHOLD: u32 = 60;

    /// Issue #3144 の表の A〜D（窓 40 万）と E（窓 100 万）
    #[test]
    fn issue3144_表のセッションの割合が画面と一致し閾値の判定が変わる() {
        // (トークン, ctx_percent, 画面の used_percentage, 圧縮の窓, 修正後の判定)
        let measured = [
            ("A", 347_304, 35, 87, 400_000, true),
            ("B", 353_703, 35, 88, 400_000, true),
            ("C", 285_950, 29, 71, 400_000, true),
            // D は窓の 46% = まだ閾値の手前（下のテストで発火の前に超えることを見る）
            ("D", 185_798, 19, 46, 400_000, false),
            ("E", 182_038, 18, 18, 1_000_000, false),
        ];
        for (name, tokens, percent, on_screen, window, over) in measured {
            let screen = ScreenCtx {
                percent: Some(on_screen),
                model: None,
            };
            let (new, old) = both(&fresh_3144(Some(tokens), on(window)), Some(&screen));
            println!(
                "{name}: {tokens} トークン / 窓 {window} → ctx_percent {percent}% / 圧縮の窓 {:?}% / 判定 修正前 {:?} → 修正後 {:?}",
                new.compact_percent.unwrap(),
                old.over_threshold(THRESHOLD).unwrap(),
                new.over_threshold(THRESHOLD).unwrap()
            );
            assert_eq!(
                new.percent,
                Some(percent),
                "{name}: ctx_percent の意味は変えない"
            );
            assert_eq!(
                new.compact_percent,
                Some(on_screen),
                "{name}: 画面と同じ割合"
            );
            assert_eq!(new.compact_reason, None, "{name}");
            assert_eq!(new.over_threshold(THRESHOLD), Some(over), "{name}");
            assert_eq!(old.over_threshold(THRESHOLD), Some(false), "{name}: 修正前");
        }
    }

    /// 受け入れの目安 1 / 2: 会話が伸びて自動圧縮が走るまでに、判定が true になる（修正前はならない）
    #[test]
    fn issue3144_窓が40万でも自動圧縮の前に閾値を超える() {
        let first_over = |window: u64, legacy: bool| {
            let CompactReport::On(w) = on(window) else {
                unreachable!()
            };
            (0..w.at.unwrap()).step_by(1_000).find(|t| {
                resolve_full_with(&fresh_3144(Some(*t), on(window)), None, None, legacy)
                    .over_threshold(THRESHOLD)
                    == Some(true)
            })
        };
        // 四捨五入なので 59.5% から 60%（修正前と同じ丸め）
        assert_eq!(first_over(400_000, false), Some(238_000));
        assert_eq!(
            first_over(400_000, true),
            None,
            "修正前は 1 度も超えずに圧縮される"
        );
        // 100 万の窓は修正前と同じところで超える
        assert_eq!(first_over(1_000_000, false), Some(595_000));
        assert_eq!(first_over(1_000_000, true), Some(595_000));
        // 決め打ちしない: 実測で出た半端な窓（72.6 万）でも割合で動く
        assert_eq!(first_over(726_098, false), Some(433_000));
    }

    /// 受け入れの目安 3: 窓は報告ごとの値だけを使う（前の報告の分母・分子を持ち越さない）
    #[test]
    fn issue3144_窓の変更と圧縮の直後に古い値で比べない() {
        let judged = |tokens, compact| {
            resolve_full_with(&fresh_3144(tokens, compact), None, None, false)
                .judged
                .map(|j| (j.percent, j.by))
        };
        // /autocompact で狭める・モデルを替えて広がる・圧縮して分子が減る
        assert_eq!(
            judged(Some(347_304), on(1_000_000)),
            Some((35, CtxJudgedBy::CtxPercent))
        );
        assert_eq!(
            judged(Some(347_304), on(400_000)),
            Some((87, CtxJudgedBy::CompactWindow))
        );
        assert_eq!(
            judged(Some(347_304), on(726_098)),
            Some((48, CtxJudgedBy::CompactWindow))
        );
        assert_eq!(
            judged(Some(30_000), on(400_000)),
            Some((8, CtxJudgedBy::CompactWindow))
        );
        // 圧縮の直後（次の応答まで分子が欠ける）: transcript に残る圧縮前の usage を圧縮の窓で割らない
        let before = TranscriptCtx {
            total_input_tokens: 367_623,
            model: Some("claude-opus-5-6".into()),
        };
        let r = resolve_full_with(&fresh_3144(None, on(400_000)), None, Some(&before), false);
        assert_eq!(r.compact.map(|c| c.window), Some(400_000));
        assert_eq!(
            (r.compact_percent, r.compact_reason),
            (None, Some(MOD_NO_USAGE))
        );
        assert_eq!(r.over_threshold(THRESHOLD), Some(false), "{r:?}");
        let r = resolve_full_with(&fresh_3144(None, on(400_000)), None, None, false);
        assert_eq!(
            r.over_threshold(THRESHOLD),
            None,
            "分子が無ければ判定しない"
        );
    }

    /// 受け入れの目安 4: 分からないときは null と理由。画面が大きい値を出していればそれ、無ければ今までの判定
    #[test]
    fn issue3144_窓が分からなければ理由を返して今までの判定へ落ちる() {
        let screen = |percent| ScreenCtx {
            percent: Some(percent),
            model: None,
        };
        let unknown = fresh_3144(Some(347_304), CompactReport::NotReported);
        let (new, old) = both(&unknown, None);
        assert_eq!((new.compact, new.compact_percent), (None, None));
        assert_eq!(new.compact_reason, Some(MOD_NO_COMPACT_WINDOW));
        assert_eq!(new.judged, old.judged, "画面が無ければ今までの判定");
        // 画面（statusLine）は圧縮の窓に対する割合を描くので、ずれていれば大きいほう
        let (new, old) = both(&unknown, Some(&screen(87)));
        assert_eq!(
            new.judged,
            Some(CtxJudged {
                percent: 87,
                by: CtxJudgedBy::Screen
            })
        );
        assert_eq!(new.percent, Some(35));
        assert_eq!(old.over_threshold(THRESHOLD), Some(false));
        // 小さい画面の値では下げない
        assert_eq!(both(&unknown, Some(&screen(3))).0.judged, old.judged);

        // mod が居ない: 理由は mod の語彙・判定は画面の値（今までどおり）
        let absent = ModCtxInput::Unavailable("mod_absent");
        let (new, old) = both(&absent, Some(&screen(41)));
        assert_eq!(new.compact_reason, Some("mod_absent"));
        assert_eq!(new.judged, old.judged);

        // 自動圧縮が切られている: 圧縮されないのでモデルの窓で比べる（画面の読み違いでも上げない）
        let off = fresh_3144(Some(347_304), CompactReport::Off);
        let (new, old) = both(&off, Some(&screen(87)));
        assert_eq!(new.compact_reason, Some(AUTO_COMPACT_OFF));
        assert_eq!(new.judged, old.judged);

        // 窓が分かっているときは画面で上書きしない（画面の読み違いで早まった引き継ぎを起こさない）
        let known = fresh_3144(Some(182_038), on(1_000_000));
        assert_eq!(
            both(&known, Some(&screen(95))).0.over_threshold(THRESHOLD),
            Some(false)
        );
        // 窓 0 は割らない
        assert_eq!(
            both(&fresh_3144(Some(1), on_zero()), None)
                .0
                .compact_percent,
            None
        );
    }

    fn on_zero() -> CompactReport {
        CompactReport::On(CompactWindow {
            window: 0,
            at: None,
        })
    }

    #[test]
    fn issue1880_modが使えなければ今の経路へ落ちて理由を残す() {
        let screen = ScreenCtx {
            percent: Some(33),
            model: None,
        };
        let r = resolve_full(&ModCtxInput::Unavailable("mod_stale"), Some(&screen), None);
        assert_eq!((r.percent, r.source), (Some(33), CtxSource::Screen));
        assert_eq!(r.mod_reason, Some("mod_stale"));
        // 落ちた先の結果は、落ちた理由の 2 欄のほかは旧経路（resolve）と 1 ビットも変わらない
        let mut old = resolve(Some(&screen), None);
        old.mod_reason = Some("mod_stale");
        old.compact_reason = Some("mod_stale");
        assert_eq!(r, old);
    }

    #[test]
    fn 逆算は候補の外なら答えを出さない() {
        assert_eq!(implied_window(334_286, 33), Some(1_000_000));
        // 0% / 100% は窓を決められない（トークン数が小さすぎる・飽和している）
        assert_eq!(implied_window(0, 0), None);
        assert_eq!(implied_window(2_000_000, 100), None);
        // どの候補でも説明できない組み合わせ
        assert_eq!(implied_window(334_286, 7), None);
    }
}
