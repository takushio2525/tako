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
//! 「自己検証つきの内部レイアウト利用」と同じ型）。窓は 2 つあるので、比べる相手は
//! 2 つの割合の**近いほう**（#3164。下の節）。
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
//!
//! ## 画面の値はどちらの窓の割合か（#3164）
//!
//! statusLine の `used_percentage` は圧縮の窓に対する割合なので、圧縮の窓がモデルの窓より狭い
//! セッションでは `percent` と必ず離れる。どちらも正しい値で、ずれではない。突き合わせは
//! [`compare_screen`] の 1 本で、モデルの窓に対する割合と圧縮の窓に対する割合の近いほうとの差を取り、
//! 相手を [`ScreenAgainst`] に残す。
//!
//! - 圧縮の窓が分からない（mod が居ない・窓を答えない版）ときは比べられない。差は窓の違いかもしれないので、
//!   警告はどちらかを疑えと言い切らない（[`ScreenAgainst::CompactUnknown`]）
//! - mod がまだ使用量を答えていない間は「画面 → transcript」へ落ちる。画面の値が圧縮の窓に対する割合の
//!   ほうに近ければ、`percent` には transcript の側（モデルの窓に対する割合）を入れる。画面の値を
//!   そのまま入れると、mod が答え始めた途端に 34% → 19% と下がって見える。閾値と比べる `judged` は
//!   画面の値のまま動かさない。±1 で合うことまでは求めない: 走っている間は画面が数ポイント先へ進む
//!   （2026-12-23 の本番の実測で最大 4 ポイント。窓が狭いほど同じトークン数が大きな差に見える）
//! - 画面がモデルの窓に対する割合を出している構成もある（同じ日に、圧縮の窓が 40 万のセッションで実測）
//!   ので、「画面 = 圧縮の窓の割合」と決めつけず毎回近いほうを選ぶ
//!
//! ## 圧縮の後・次の応答の前（#3168）
//!
//! 圧縮（`compact_boundary`）の後にまだ応答が無い間、transcript の最後の usage は圧縮**前**の値で、画面と
//! mod はもう圧縮後を答えている。この usage は今の値ではない（[`TranscriptCtx::compacted`]）:
//!
//! - 画面との差は出さない（窓の決め方が変わった合図ではない）。`compactMetadata.postTokens` とも比べない:
//!   画面は 0% を出すので、±1 を超える差が残る
//! - 画面に値が無ければ、分子は `postTokens`。読めなければ圧縮前の値へ戻さず
//!   [`CtxUnavailable::PostCompactUnknown`] と答える（圧縮した直後に引き継ぎの知らせを出さない）
//! - 画面に値があるときの `percent` / `judged` は動かさない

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
    /// 圧縮の後にまだ応答が無く、圧縮後のトークン数も読めない（#3168。圧縮前の値は返さない）
    PostCompactUnknown,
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
            Self::PostCompactUnknown => "post_compact_unknown",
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
    /// `input + cache_creation + cache_read`（上流の `total_input_tokens` と同じ）。
    /// `compacted` があれば圧縮**前**の値（圧縮の前に応答が無ければ 0）
    pub total_input_tokens: u64,
    /// `message.model`（モデル **id**。例: `claude-opus-5`）
    pub model: Option<String>,
    /// 最後の応答より後に圧縮された（#3168。次の応答が来たら `None` に戻る）
    pub compacted: Option<PostCompact>,
}

/// 圧縮の行（`type: system` / `subtype: compact_boundary`）から読めた材料（#3168）
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PostCompact {
    /// `compactMetadata.postTokens`（圧縮後のトークン数）。無い・読めないときは `None`
    pub tokens: Option<u64>,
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

/// 自動圧縮の窓についての答え（mod の答えか、mod を使えない理由のコード。#3144）
type CompactAnswer = Result<CompactReport, &'static str>;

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
    /// 画面の値（圧縮の窓に対する割合を計算できず、画面のほうが大きい値を出しているとき）
    Screen,
}

/// 画面の値を何と比べたか（#3164。`CtxResolution::screen_delta` の相手）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScreenAgainst {
    /// モデルの窓に対する割合（こちらのほうが近い、または比べる窓がこれしか無い）
    ModelWindow,
    /// 自動圧縮の窓（`window` トークン）に対する割合 `percent`
    CompactWindow { window: u64, percent: u32 },
    /// モデルの窓に対する割合。圧縮の窓が分からないので、差は窓の違いかもしれない
    CompactUnknown,
}

/// 修正前の挙動へ戻す A/B の腕（検証プロセスだけ。既定はすべて false = 今の挙動）
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CtxLegacy {
    /// [`issue3144_legacy`]
    pub issue3144: bool,
    /// [`issue3164_legacy`]
    pub issue3164: bool,
    /// [`issue3168_legacy`]
    pub issue3168: bool,
}

impl CtxLegacy {
    fn from_env() -> Self {
        Self {
            issue3144: issue3144_legacy(),
            issue3164: issue3164_legacy(),
            issue3168: issue3168_legacy(),
        }
    }

    /// 会話記録の材料（#3168）。腕が立っていれば圧縮の印を落とす = 圧縮前の usage を今の値として返していた
    /// 修正前の読み手の答え
    fn transcript(self, t: Option<&TranscriptCtx>) -> Option<TranscriptCtx> {
        let t = t?.clone();
        if !self.issue3168 || t.compacted.is_none() {
            return Some(t);
        }
        (t.total_input_tokens > 0).then_some(TranscriptCtx {
            compacted: None,
            ..t
        })
    }

    /// 画面の値の突き合わせに使う圧縮の窓（#3164）。腕が立っていれば「比べる窓はモデルの窓だけ」として
    /// 扱う = 修正前と同じ差・同じ文（#3144 の前は圧縮の窓を知らなかったので、そちらの腕も同じ）
    fn compact_to_compare(self, compact: CompactAnswer) -> CompactAnswer {
        if self.issue3144 || self.issue3164 {
            return Ok(CompactReport::Off);
        }
        compact
    }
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
    /// 画面と比べ先（mod か transcript）の両方が数値を出したときの差（画面 − 比べ先）。比べ先は
    /// モデルの窓に対する割合と圧縮の窓に対する割合の**近いほう**（#3164）。
    /// 丸め誤差の範囲（±1）を超えたら、どちらかが実態とずれている合図
    pub screen_delta: Option<i32>,
    /// `screen_delta` の比べ先（#3164。差が無ければ `None`）
    pub screen_against: Option<ScreenAgainst>,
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
            screen_against: None,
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
        compact: CompactAnswer,
        tokens: Option<u64>,
        screen_percent: Option<u32>,
        legacy: CtxLegacy,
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
        // 画面で補うのは圧縮の窓が分からないときと、画面の値を `percent` から外したとき（#3164。画面が
        // 値を出しているのに transcript を採った = 圧縮の窓に対する割合と見た値。外す前と同じ値で比べる）
        // だけ。ほかは claude の答えで足りる = 画面の読み違いで早まった引き継ぎを起こさない
        let unknown = !matches!(compact, Ok(CompactReport::On(_) | CompactReport::Off));
        let set_aside = self.source == CtxSource::Transcript;
        self.judged = judge(
            self.percent,
            self.compact_percent,
            screen_percent.filter(|_| unknown || set_aside),
            legacy.issue3144,
        );
        self
    }

    /// 画面と比べ先の差が丸め誤差（±1）を超えているか。
    /// 超えていれば窓の宣言が実態と食い違っている（申告して気づけるようにする）
    pub fn window_looks_wrong(&self) -> bool {
        self.screen_delta.is_some_and(|d| d.abs() > 1)
    }
}

/// 画面の値と突き合わせる（#3164。純関数）。返すのは（画面 − 比べ先, 比べ先）。
///
/// 比べ先は、モデルの窓に対する割合 `model_percent` と、自動圧縮の窓に対する割合（`tokens` ÷ 圧縮の窓）の
/// 近いほうで、並べば前者。圧縮の窓がモデルの窓より狭くなければ前者だけ: 同じ大きさなら答えは 1 つで
/// （mod の `percent` は claude の丸めなので、こちらで割った値が 1 違っても動かさない）、広ければ
/// 圧縮はモデルの窓の中で起きるので意味が無い
fn compare_screen(
    screen: u32,
    model_percent: u32,
    model_window: Option<u64>,
    compact: CompactAnswer,
    tokens: Option<u64>,
) -> (i32, ScreenAgainst) {
    let delta = |base: u32| i64::from(screen) as i32 - i64::from(base) as i32;
    let to_model = delta(model_percent);
    let w = match compact {
        Ok(CompactReport::Off) => return (to_model, ScreenAgainst::ModelWindow),
        Ok(CompactReport::On(w)) if model_window.is_some_and(|m| w.window >= m) => {
            return (to_model, ScreenAgainst::ModelWindow)
        }
        Ok(CompactReport::On(w)) => w,
        Ok(CompactReport::NotReported) | Err(_) => {
            return (to_model, ScreenAgainst::CompactUnknown)
        }
    };
    let Some(percent) = tokens.and_then(|t| used_percent(t, w.window)) else {
        return (to_model, ScreenAgainst::CompactUnknown);
    };
    let to_compact = delta(percent);
    if to_compact.abs() < to_model.abs() {
        let window = w.window;
        (to_compact, ScreenAgainst::CompactWindow { window, percent })
    } else {
        (to_model, ScreenAgainst::ModelWindow)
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

/// #3164 の A/B の env（`1` = 修正前の突き合わせ = 画面の値をモデルの窓に対する割合とだけ比べる）
pub const ISSUE3164_LEGACY_ENV: &str = "TAKO_3164_LEGACY";

/// #3164 の A/B が立っているか（検証プロセスの外では常に false = 本番では効かない）
pub fn issue3164_legacy() -> bool {
    static LEGACY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *LEGACY.get_or_init(|| {
        crate::paths::is_verification_process()
            && std::env::var(ISSUE3164_LEGACY_ENV).ok().as_deref() == Some("1")
    })
}

/// #3168 の A/B の env（`1` = 修正前の読み = 圧縮の後も、会話記録に残った圧縮前の usage を今の値として使う）
pub const ISSUE3168_LEGACY_ENV: &str = "TAKO_3168_LEGACY";

/// #3168 の A/B が立っているか（検証プロセスの外では常に false = 本番では効かない）
pub fn issue3168_legacy() -> bool {
    static LEGACY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *LEGACY.get_or_init(|| {
        crate::paths::is_verification_process()
            && std::env::var(ISSUE3168_LEGACY_ENV).ok().as_deref() == Some("1")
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
    let compact = Err(COMPACT_NOT_ASKED);
    let legacy = CtxLegacy::from_env();
    let to_compare = legacy.compact_to_compare(compact);
    let transcript = legacy.transcript(transcript);
    resolve_with_window(screen, transcript.as_ref(), None, to_compare).with_compact(
        compact,
        None,
        screen.and_then(|s| s.percent),
        legacy,
    )
}

/// mod → 画面 → transcript → none の優先順で解決する（#1880。**4 経路はこれを通る**）。
///
/// - mod の報告が新鮮で `percent` があればそれを採る（`source = Mod`。窓も mod の値）。
///   画面も数値を出していれば差を `screen_delta` に出す（自己検証。比べ先は [`compare_screen`]）
/// - 新鮮だが `percent` が欠ける（最初の API 応答の前）なら落ちるが、**窓は mod の値**を
///   transcript の計算に使う（`declared_context_window` の推測より確か）。画面の値が圧縮の窓に対する
///   割合のほうに近ければ transcript の側を採る（#3164。`percent` の意味を保つ）
/// - どちらでもなければ [`resolve`] と同じ。落ちた理由は `mod_reason` に残す
/// - どの段で答えても、圧縮の窓と閾値と比べる値（`judged`）は mod の報告から埋める（#3144）
pub fn resolve_full(
    mod_ctx: &ModCtxInput,
    screen: Option<&ScreenCtx>,
    transcript: Option<&TranscriptCtx>,
) -> CtxResolution {
    resolve_full_with(mod_ctx, screen, transcript, CtxLegacy::from_env())
}

/// [`resolve_full`] の A/B を引数で受ける版（テストが env を触らないため）
pub fn resolve_full_with(
    mod_ctx: &ModCtxInput,
    screen: Option<&ScreenCtx>,
    transcript: Option<&TranscriptCtx>,
    legacy: CtxLegacy,
) -> CtxResolution {
    let (compact, tokens) = match mod_ctx {
        ModCtxInput::Fresh(c) => (Ok(c.compact), c.tokens),
        ModCtxInput::Unavailable(why) => (Err(*why), None),
    };
    let to_compare = legacy.compact_to_compare(compact);
    let transcript = legacy.transcript(transcript);
    resolve_source(mod_ctx, screen, transcript.as_ref(), to_compare).with_compact(
        compact,
        tokens,
        screen.and_then(|s| s.percent),
        legacy,
    )
}

/// [`resolve_full`] の `percent` の段（mod → 画面 → transcript → none）。`compact` は画面の値の
/// 突き合わせにだけ使う（#3164）
fn resolve_source(
    mod_ctx: &ModCtxInput,
    screen: Option<&ScreenCtx>,
    transcript: Option<&TranscriptCtx>,
    compact: CompactAnswer,
) -> CtxResolution {
    let fresh = match mod_ctx {
        ModCtxInput::Fresh(c) => Some(c),
        ModCtxInput::Unavailable(_) => None,
    };
    if let Some((c, p)) = fresh.and_then(|c| c.percent.map(|p| (c, p))) {
        let check = screen
            .and_then(|s| s.percent)
            .map(|s| compare_screen(s, p, c.window, compact, c.tokens));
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
            screen_delta: check.map(|(delta, _)| delta),
            screen_against: check.map(|(_, against)| against),
            mod_reason: None,
            compact: None,
            compact_percent: None,
            compact_reason: None,
            judged: None,
        };
    }
    let known_window = fresh.and_then(|c| c.window);
    let mut r = resolve_with_window(screen, transcript, known_window, compact);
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
/// あれば画面からの逆算・宣言表より先に使う。`compact` は画面の値の突き合わせにだけ使う（#3164）
fn resolve_with_window(
    screen: Option<&ScreenCtx>,
    transcript: Option<&TranscriptCtx>,
    known_window: Option<u64>,
    compact: CompactAnswer,
) -> CtxResolution {
    let screen_percent = screen.and_then(|s| s.percent);
    let screen_model = screen.and_then(|s| s.model.clone());

    // 圧縮の後・次の応答の前（#3168）: 最後の usage は圧縮前の値。画面に値が無ければ圧縮後のトークン数で
    // 答え、読めなければ圧縮前の値へ戻さない
    let compacted = transcript.and_then(|t| t.compacted);
    let tokens = match compacted {
        Some(c) if screen_percent.is_none() => c.tokens,
        _ => transcript.map(|t| t.total_input_tokens),
    };

    // transcript 側の算出（窓が分かるときだけ）
    let mut window = None;
    let mut transcript_percent = None;
    let mut transcript_reason = match compacted {
        Some(_) => CtxUnavailable::PostCompactUnknown,
        None => CtxUnavailable::NoTranscript,
    };
    if let (Some(t), Some(tokens)) = (transcript, tokens) {
        if tokens == 0 {
            transcript_reason = CtxUnavailable::NoUsage;
        } else {
            // 画面が数値を出しているなら、まず**実測から窓を逆算**して使う
            // （宣言表が古くても実態に追従する）。合わなければ宣言表へ落ちる
            let calibrated = screen_percent.and_then(|p| implied_window(tokens, p));
            let declared = t.model.as_deref().and_then(declared_context_window);
            match known_window.or(calibrated).or(declared) {
                Some(w) => {
                    window = Some(w);
                    transcript_percent = used_percent(tokens, w);
                }
                None => transcript_reason = CtxUnavailable::UnknownContextWindow,
            }
        }
    }

    // モデル名は画面の表示名を優先し、無ければ transcript のモデル id
    let model = screen_model.or_else(|| transcript.and_then(|t| t.model.clone()));

    let check = match (screen_percent, transcript_percent) {
        (Some(s), Some(t)) => Some(compare_screen(s, t, window, compact, tokens)),
        _ => None,
    };
    // 画面の値は圧縮の窓に対する割合: `percent` はモデルの窓に対する割合なので transcript の側を採る
    // （#3164。画面の値は `judged` が拾う）。圧縮の直後に transcript に残る圧縮前の値はここへ来ない =
    // 小さくなった画面の値は、2 つの割合の小さいほう（モデルの窓の側）に近い。来るのは画面が
    // まだ圧縮前（か、それに近い）値を出している間で、分母を読み替えるだけなので今までどおり採る
    let screen_is_compact = matches!(check, Some((_, ScreenAgainst::CompactWindow { .. })));
    // 圧縮前の値との差は、窓の決め方が変わった合図ではないので載せない（#3168）
    let check = check.filter(|_| compacted.is_none());
    let screen_delta = check.map(|(delta, _)| delta);
    let screen_against = check.map(|(_, against)| against);

    if let Some(p) = screen_percent.filter(|_| !screen_is_compact) {
        return CtxResolution {
            percent: Some(p),
            source: CtxSource::Screen,
            model,
            window,
            reason: None,
            screen_delta,
            screen_against,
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
            screen_delta,
            screen_against,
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
            compacted: None,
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
            compacted: None,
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
            compacted: None,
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
            compacted: None,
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
            compacted: None,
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
            compacted: None,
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
            compacted: None,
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
            compacted: None,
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
            compacted: None,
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

    const BEFORE_3144: CtxLegacy = CtxLegacy {
        issue3144: true,
        issue3164: false,
        issue3168: false,
    };

    /// 新しい判定と、#3144 前の判定（A/B の腕）を同じ材料で出す
    fn both(m: &ModCtxInput, screen: Option<&ScreenCtx>) -> (CtxResolution, CtxResolution) {
        (
            resolve_full_with(m, screen, None, CtxLegacy::default()),
            resolve_full_with(m, screen, None, BEFORE_3144),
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

    // --- #3164: 画面の値はどちらの窓の割合か ---

    /// 修正前の突き合わせ（画面の値をモデルの窓に対する割合とだけ比べる）
    const BEFORE_3164: CtxLegacy = CtxLegacy {
        issue3144: false,
        issue3164: true,
        issue3168: false,
    };

    fn on_screen(percent: u32) -> ScreenCtx {
        ScreenCtx {
            percent: Some(percent),
            model: None,
        }
    }

    fn transcript(total_input_tokens: u64) -> TranscriptCtx {
        TranscriptCtx {
            total_input_tokens,
            model: Some("claude-opus-5-6".into()),
            compacted: None,
        }
    }

    /// 修正後と修正前（A/B の腕）を同じ材料で出す
    fn both_3164(
        m: &ModCtxInput,
        screen: Option<u32>,
        t: Option<u64>,
    ) -> (CtxResolution, CtxResolution) {
        let (screen, t) = (screen.map(on_screen), t.map(transcript));
        (
            resolve_full_with(m, screen.as_ref(), t.as_ref(), CtxLegacy::default()),
            resolve_full_with(m, screen.as_ref(), t.as_ref(), BEFORE_3164),
        )
    }

    /// 受け入れ 1 (a): Issue の表の A / B（2026-12-23 の本番の割合）と、#3144 の表の A
    #[test]
    fn issue3164_画面が圧縮の窓の割合ならmodとのずれと言わない() {
        for (tokens, percent, screen) in [(284_000, 28, 71), (132_000, 13, 33), (347_304, 35, 87)] {
            let m = fresh_3144(Some(tokens), on(400_000));
            let (new, old) = both_3164(&m, Some(screen), None);
            assert_eq!((new.percent, new.source), (Some(percent), CtxSource::Mod));
            assert_eq!(new.screen_delta, Some(0), "{tokens}");
            assert!(!new.window_looks_wrong(), "{tokens}");
            assert_eq!(old.screen_delta, Some(screen as i32 - percent as i32));
            assert!(old.window_looks_wrong(), "修正前は誤報になる: {tokens}");
            // 画面がモデルの窓の割合を出す構成（本番に実在）も、そちらと合えばずれではない
            let (new, _) = both_3164(&m, Some(percent), None);
            assert_eq!(new.screen_delta, Some(0));
            assert_eq!(new.screen_against, Some(ScreenAgainst::ModelWindow));
        }
    }

    /// 受け入れ 1 (b): mod がまだ使用量を答えていない間の、画面と会話記録の比較
    #[test]
    fn issue3164_初回応答の前も圧縮の窓と比べctx_percentはモデルの窓の割合にする() {
        let m = fresh_3144(None, on(400_000));
        // 136,000 トークン = モデルの窓の 14% / 圧縮の窓の 34%
        let (new, old) = both_3164(&m, Some(34), Some(136_000));
        assert_eq!(new.screen_delta, Some(0));
        assert!(!new.window_looks_wrong());
        assert_eq!(
            (old.percent, old.source, old.screen_delta),
            (Some(34), CtxSource::Screen, Some(20))
        );
        assert!(old.window_looks_wrong(), "修正前は誤報になる");
        assert_eq!((new.percent, new.source), (Some(14), CtxSource::Transcript));
        assert_eq!(new.window, Some(1_000_000), "ctx_percent の分母と同じ窓");
        assert_eq!(new.mod_reason, Some(MOD_NO_USAGE));
        assert_eq!(
            (new.compact_percent, new.compact_reason),
            (None, Some(MOD_NO_USAGE)),
            "transcript は圧縮の窓の割合の欄へは入れない（#3144）"
        );
        // 閾値と比べる値は動かさない
        let judged = |r: &CtxResolution| r.judged.map(|j| (j.percent, j.by));
        assert_eq!(judged(&new), Some((34, CtxJudgedBy::Screen)));
        assert_eq!(judged(&old), Some((34, CtxJudgedBy::CtxPercent)));

        // Issue のコメントの実例（画面 34・会話記録 12%）: 走っている間は画面が先へ進むので ±1 では合わない。
        // それでも ctx_percent はモデルの窓の割合で、差は近いほうと取る
        let (new, old) = both_3164(&m, Some(34), Some(120_000));
        assert_eq!((new.percent, new.screen_delta), (Some(12), Some(4)));
        assert_eq!((old.percent, old.screen_delta), (Some(34), Some(22)));
        assert_eq!(new.judged.map(|j| j.percent), Some(34));
        // 圧縮の直後: 会話記録に残る圧縮前の値を採らない（修正前と同じ）
        let (new, old) = both_3164(&m, Some(5), Some(367_623));
        assert_eq!(new, old);
        assert_eq!((new.percent, new.source), (Some(5), CtxSource::Screen));
    }

    /// 受け入れ 2 と境界: ±1 は丸め・±2 からずれ。どちらとも合わなければ近いほうとの差を出す
    #[test]
    fn issue3164_どちらの窓とも合わなければ近いほうとの差で警告する() {
        // 200,000 トークン = モデルの窓の 20% / 圧縮の窓の 50%
        let m = fresh_3144(Some(200_000), on(400_000));
        let compact = ScreenAgainst::CompactWindow {
            window: 400_000,
            percent: 50,
        };
        let model = ScreenAgainst::ModelWindow;
        for (screen, delta, against, wrong) in [
            (50, 0, compact, false),
            (51, 1, compact, false),
            (49, -1, compact, false),
            (52, 2, compact, true),
            (48, -2, compact, true),
            (21, 1, model, false),
            (22, 2, model, true),
            (18, -2, model, true),
            // 真ん中はモデルの窓の側（修正前と同じ差）
            (35, 15, model, true),
            (36, -14, compact, true),
            (90, 40, compact, true),
            (100, 50, compact, true),
            (0, -20, model, true),
        ] {
            let (new, _) = both_3164(&m, Some(screen), None);
            assert_eq!(
                (new.screen_delta, new.screen_against),
                (Some(delta), Some(against)),
                "画面 {screen}"
            );
            assert_eq!(new.window_looks_wrong(), wrong, "画面 {screen}");
            assert_eq!(
                new.percent,
                Some(20),
                "mod が答えたら ctx_percent は mod の値"
            );
        }
        // 画面の値が無ければ差も相手も無い
        let (new, old) = both_3164(&m, None, None);
        assert_eq!((new.screen_delta, new.screen_against), (None, None));
        assert_eq!(new, old);
        // 使用が圧縮の窓を超えても 100% で止まる（画面も 100 で止まる）
        let (new, _) = both_3164(&fresh_3144(Some(450_000), on(400_000)), Some(100), None);
        assert_eq!(new.screen_delta, Some(0));
    }

    /// 受け入れ 3: 圧縮の窓が分からなければ「窓の違いかもしれない」と型に残す
    #[test]
    fn issue3164_圧縮の窓が分からないときは比べられないことを残す() {
        let against = |m: &ModCtxInput, screen, t| both_3164(m, Some(screen), t).0.screen_against;
        let unknown = Some(ScreenAgainst::CompactUnknown);
        let t = Some(200_000);
        // 窓を答えない版の mod・mod が居ない・答えたが分子が無い・窓が 0
        let old_mod = fresh_3144(t, CompactReport::NotReported);
        assert_eq!(against(&old_mod, 50, None), unknown);
        assert_eq!(
            against(&ModCtxInput::Unavailable("mod_absent"), 50, t),
            unknown
        );
        let no_tokens = ModCtxInput::Fresh(ModCtx {
            percent: Some(20),
            window: Some(1_000_000),
            compact: on(400_000),
            ..ModCtx::default()
        });
        assert_eq!(against(&no_tokens, 50, None), unknown);
        assert_eq!(against(&fresh_3144(t, on_zero()), 50, None), unknown);
        assert_eq!(
            against(&fresh_3144(None, on_zero()), 50, t),
            unknown,
            "会話記録の側も同じ"
        );
        // 自動圧縮が切られていれば比べる窓はモデルの窓だけと分かっている
        let off = fresh_3144(t, CompactReport::Off);
        assert_eq!(against(&off, 50, None), Some(ScreenAgainst::ModelWindow));
    }

    /// 受け入れ 4 / 6: 修正前と総当たりで比べる。閾値と比べる値は修正前と同じ（遅くならない）で、
    /// 圧縮の窓がモデルの窓より狭くないセッションは解決の結果が丸ごと同じ
    #[test]
    fn issue3164_閾値と比べる値は動かず窓が同じなら結果も同じ() {
        let (mut cases, mut changed) = (0, 0);
        let screens = || std::iter::once(None).chain((0..=100).step_by(3).map(Some));
        let compacts = [150_000, 400_000, 726_098, 1_000_000, 1_200_000]
            .map(on)
            .into_iter()
            .chain([on_zero(), CompactReport::Off, CompactReport::NotReported]);
        for compact in compacts {
            for tokens in (0..=1_100_000).step_by(27_500) {
                for screen in screens() {
                    for (m, t) in [
                        (fresh_3144(Some(tokens), compact), None),
                        (fresh_3144(None, compact), Some(tokens)),
                        (fresh_3144(None, compact), None),
                        (ModCtxInput::Unavailable("mod_stale"), Some(tokens)),
                    ] {
                        let (new, old) = both_3164(&m, screen, t);
                        let at = format!("{compact:?} / {tokens} / 画面 {screen:?} / {m:?}");
                        cases += 1;
                        assert_eq!(
                            new.judged.map(|j| j.percent),
                            old.judged.map(|j| j.percent),
                            "{at}"
                        );
                        for threshold in [50, 55, 60] {
                            assert_eq!(
                                new.over_threshold(threshold),
                                old.over_threshold(threshold),
                                "{at}"
                            );
                        }
                        let narrower =
                            matches!(compact, CompactReport::On(w) if w.window < 1_000_000);
                        if compact == CompactReport::Off || !narrower {
                            // 相手の印のほかは同じ（圧縮の窓が分からないときだけ印が違う）
                            let mut new = new.clone();
                            if new.screen_against == Some(ScreenAgainst::CompactUnknown) {
                                new.screen_against = old.screen_against;
                            }
                            assert_eq!(new, old, "{at}");
                        } else if new != old {
                            changed += 1;
                        }
                    }
                }
            }
        }
        println!("{cases} 通り・結果が変わったのは {changed} 通り（閾値と比べる値は全て同じ）");
        assert!(cases > 40_000 && changed > 1_000, "{cases} / {changed}");
    }

    // --- #3168: 圧縮の後・次の応答の前 ---

    /// 修正前の読み（会話記録に残った圧縮前の usage を今の値として使う）
    const BEFORE_3168: CtxLegacy = CtxLegacy {
        issue3144: false,
        issue3164: false,
        issue3168: true,
    };

    /// 圧縮前の usage が `before` で、その後に圧縮の行がある会話記録（0 = 圧縮の前に応答が無い。
    /// 読み手は合計 0 の usage を読み飛ばすので、モデル名も無い）
    fn compacted(before: u64, tokens: Option<u64>) -> TranscriptCtx {
        let t = transcript(before);
        TranscriptCtx {
            compacted: Some(PostCompact { tokens }),
            model: t.model.filter(|_| before > 0),
            ..t
        }
    }

    /// 修正後（製品の口。`TAKO_3168_LEGACY=1` で走らせると修正前の答えになり、下のテストが落ちる）と
    /// 修正前（A/B の腕）を同じ材料で出す
    fn both_3168(
        m: &ModCtxInput,
        screen: Option<u32>,
        t: &TranscriptCtx,
    ) -> (CtxResolution, CtxResolution) {
        let screen = screen.map(on_screen);
        (
            resolve_full(m, screen.as_ref(), Some(t)),
            resolve_full_with(m, screen.as_ref(), Some(t), BEFORE_3168),
        )
    }

    /// 受け入れ 1 / 2 / 4: Issue #3168 の表（どれも画面 0%・待機中・`mod_no_usage`）
    #[test]
    fn issue3168_圧縮の後は画面と突き合わせず次の応答からまた比べる() {
        // (圧縮前の割合, 圧縮の窓, 圧縮後のトークン数)
        let measured = [
            (80, 1_000_000, 20_661),
            (63, 1_000_000, 22_224),
            (61, 1_000_000, 13_447),
            (58, 1_000_000, 17_983),
            (48, 1_000_000, 12_555),
            (32, 1_000_000, 13_229),
            (31, 400_000, 20_289),
            (29, 400_000, 24_334),
            (27, 400_000, 23_277),
            (27, 1_000_000, 20_513),
            (26, 400_000, 21_260),
            (24, 400_000, 24_336),
            (23, 1_000_000, 11_580),
            (23, 1_000_000, 33_419),
            (21, 1_000_000, 20_795),
        ];
        let absent = ModCtxInput::Unavailable("mod_absent");
        for (before, window, post) in measured {
            for m in [&fresh_3144(None, on(window)), &absent] {
                let t = compacted(before * 10_000, Some(post));
                let (new, old) = both_3168(m, Some(0), &t);
                assert_eq!(old.screen_delta, Some(-(before as i32)), "{before}%");
                assert!(old.window_looks_wrong(), "修正前は誤報になる: {before}%");
                assert_eq!((new.screen_delta, new.screen_against), (None, None));
                assert!(!new.window_looks_wrong());
                assert_eq!((new.percent, new.source), (Some(0), CtxSource::Screen));
                assert_eq!(new.judged.map(|j| j.percent), Some(0));

                // 次の応答が来たら `compacted` が消える = また比べる（合えば差 0・ずれれば警告）
                let (new, old) = both_3168(m, Some(11), &transcript(110_000));
                assert_eq!((new.screen_delta, &new), (Some(0), &old));
                let (new, old) = both_3168(m, Some(50), &transcript(110_000));
                assert!(new.window_looks_wrong(), "本物のずれ");
                assert_eq!(new, old);
            }
        }
    }

    /// 受け入れ 3 / 5: 圧縮していないセッションの結果は丸ごと同じ。圧縮の後でも、画面に値があれば
    /// 変わるのは突き合わせの 2 欄だけ
    #[test]
    fn issue3168_圧縮していないか画面に値があればほかの欄は動かない() {
        let (mut same, mut dropped) = (0, 0);
        let compacts = [150_000, 400_000, 726_098, 1_000_000, 1_200_000]
            .map(on)
            .into_iter()
            .chain([on_zero(), CompactReport::Off, CompactReport::NotReported]);
        for compact in compacts {
            for tokens in (0..=1_100_000).step_by(27_500) {
                for m in [
                    fresh_3144(Some(tokens), compact),
                    fresh_3144(None, compact),
                    ModCtxInput::Unavailable("mod_stale"),
                ] {
                    for screen in std::iter::once(None).chain((0..=100).step_by(3).map(Some)) {
                        let (new, old) = both_3168(&m, screen, &transcript(tokens));
                        assert_eq!(new, old, "{tokens} / 画面 {screen:?} / {m:?}");
                        same += 1;
                        if screen.is_none() {
                            continue;
                        }
                        for post in [None, Some(20_661), Some(500_000)] {
                            let (new, mut old) = both_3168(&m, screen, &compacted(tokens, post));
                            let mod_answered = old.source == CtxSource::Mod;
                            if !mod_answered && old.screen_delta.is_some() {
                                (old.screen_delta, old.screen_against) = (None, None);
                                dropped += 1;
                            }
                            assert_eq!(new, old, "{tokens} / {post:?} / 画面 {screen:?} / {m:?}");
                        }
                    }
                }
            }
        }
        println!("圧縮なし {same} 通りは同じ・圧縮の後 {dropped} 通りは突き合わせの欄だけ消えた");
        assert!(same > 30_000 && dropped > 50_000, "{same} / {dropped}");
    }

    /// 受け入れ 6: 画面に値が無ければ圧縮後のトークン数で答える。圧縮前が閾値を超えていても超えたと言わない
    #[test]
    fn issue3168_画面に値が無ければ圧縮後のトークン数で判定する() {
        for (before, post, percent) in [
            (970_000, 37_733, 4),
            (500_000, 19_058, 2),
            (650_000, 4_999, 0),
        ] {
            let t = compacted(before, Some(post));
            // self / worker_status（mod が使用量を答えていない・mod が居ない）
            for m in [
                fresh_3144(None, on(400_000)),
                fresh_3144(None, on(1_000_000)),
                ModCtxInput::Unavailable("mod_absent"),
            ] {
                let (new, old) = both_3168(&m, None, &t);
                assert_eq!(old.percent, used_percent(before, 1_000_000));
                assert_eq!(old.over_threshold(50), Some(true), "修正前: {old:?}");
                assert_eq!(new.percent, Some(percent), "{new:?}");
                assert_eq!(new.source, CtxSource::Transcript);
                assert_eq!(new.window, Some(1_000_000));
                let judged = new.judged.map(|j| (j.percent, j.by));
                assert_eq!(judged, Some((percent, CtxJudgedBy::CtxPercent)));
                assert_eq!(new.over_threshold(50), Some(false));
                assert_eq!(new.screen_delta, None);
            }
            // 自動ハンドオフの tick の控えはこの口で作る
            assert_eq!(resolve(None, Some(&t)).percent, Some(percent));
        }
        // 圧縮の前に応答が無い会話（モデルが分からない）でも、mod が窓を答えていれば出せる
        let t = TranscriptCtx {
            total_input_tokens: 0,
            model: None,
            compacted: Some(PostCompact {
                tokens: Some(20_661),
            }),
        };
        let (new, old) = both_3168(&fresh_3144(None, on(400_000)), None, &t);
        assert_eq!((new.percent, new.reason), (Some(2), None));
        let no_transcript = Some(CtxUnavailable::NoTranscript);
        assert_eq!((old.percent, old.reason), (None, no_transcript));
        let r = resolve(None, Some(&t));
        assert_eq!(r.reason, Some(CtxUnavailable::UnknownContextWindow));
    }

    /// 受け入れ 7: 圧縮後のトークン数が読めなければ、圧縮前の値へ戻さず理由を返す
    #[test]
    fn issue3168_圧縮後のトークン数が読めなければ分からないと答える() {
        // 桁あふれする数も「読めない」と同じ扱い
        for post in [None, Some(u64::MAX)] {
            let t = compacted(970_000, post);
            for m in [
                fresh_3144(None, on(400_000)),
                ModCtxInput::Unavailable("mod_absent"),
            ] {
                let (new, _) = both_3168(&m, None, &t);
                assert_eq!((new.percent, new.source), (None, CtxSource::None));
                assert_eq!(new.reason, Some(CtxUnavailable::PostCompactUnknown));
                assert_eq!(new.reason.unwrap().as_str(), "post_compact_unknown");
                assert_eq!((new.judged, new.over_threshold(50)), (None, None));
                assert_eq!(new.model.as_deref(), Some("claude-opus-5-6"));
                // 画面が答えていればそれで足りる
                let (new, _) = both_3168(&m, Some(0), &t);
                assert_eq!((new.percent, new.reason), (Some(0), None));
            }
            assert_eq!(
                resolve(None, Some(&t)).percent,
                None,
                "tick の控えに入れない"
            );
        }
    }

    /// 受け入れの目安 1 / 2: 会話が伸びて自動圧縮が走るまでに、判定が true になる（修正前はならない）
    #[test]
    fn issue3144_窓が40万でも自動圧縮の前に閾値を超える() {
        let first_over = |window: u64, legacy: CtxLegacy| {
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
        let now = CtxLegacy::default();
        assert_eq!(first_over(400_000, now), Some(238_000));
        assert_eq!(
            first_over(400_000, BEFORE_3144),
            None,
            "修正前は 1 度も超えずに圧縮される"
        );
        // 100 万の窓は修正前と同じところで超える
        assert_eq!(first_over(1_000_000, now), Some(595_000));
        assert_eq!(first_over(1_000_000, BEFORE_3144), Some(595_000));
        // 決め打ちしない: 実測で出た半端な窓（72.6 万）でも割合で動く
        assert_eq!(first_over(726_098, now), Some(433_000));
    }

    /// 受け入れの目安 3: 窓は報告ごとの値だけを使う（前の報告の分母・分子を持ち越さない）
    #[test]
    fn issue3144_窓の変更と圧縮の直後に古い値で比べない() {
        let now = CtxLegacy::default();
        let judged = |tokens, compact| {
            resolve_full_with(&fresh_3144(tokens, compact), None, None, now)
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
            compacted: None,
        };
        let r = resolve_full_with(&fresh_3144(None, on(400_000)), None, Some(&before), now);
        assert_eq!(r.compact.map(|c| c.window), Some(400_000));
        assert_eq!(
            (r.compact_percent, r.compact_reason),
            (None, Some(MOD_NO_USAGE))
        );
        assert_eq!(r.over_threshold(THRESHOLD), Some(false), "{r:?}");
        let r = resolve_full_with(&fresh_3144(None, on(400_000)), None, None, now);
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
