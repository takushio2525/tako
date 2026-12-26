//! settings — ユーザー設定の永続化（`<data_dir>/settings.json`）
//!
//! 項目追加時は `#[serde(default)]` で後方互換を保つ（未知キーは serde が無視する）。
//! 接続情報（トークン入り）は `discovery` 側で、こちらは秘密を含めない。

use std::io;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    /// タブ・ペイン名の AI 自動リネーム（FR-2.12.4。既定 ON）
    #[serde(default = "default_true")]
    pub auto_rename: bool,
    /// listen ポート検知 + 提案チップ（FR-2.4.4。既定 ON）
    #[serde(default = "default_true")]
    pub port_detect: bool,
    /// ペインの `ssh` を検知してリモートフォルダをツリーへ自動追加する
    /// （FR-3.24.3 / Issue #976。既定 ON）。
    /// OFF にしても明示的な「リモートからフォルダを開く」経路はそのまま使える
    #[serde(default = "default_true")]
    pub ssh_auto_folders: bool,
    /// tako 内 zsh の入力予測（FR-2.4.5 / Issue #600。既定 ON）。
    /// zsh 以外のシェル・ユーザーが自前で導入済みの環境では設定に関わらず無害に素通しする
    #[serde(default = "default_true")]
    pub autosuggest: bool,
    /// 入力予測の確定キーのヒント表示（Issue #614。既定 ON）。
    /// 残り回数そのものは `<data_dir>/shell-integration/autosuggest-hint` にあり、
    /// ここが持つのは「恒久 OFF にしたか」だけ（ON へ戻すと残り回数が既定に戻る）
    #[serde(default = "default_true")]
    pub autosuggest_hint: bool,
    /// ゴースト表示中の Tab を確定にするか（Issue #614。既定 ON）。
    /// OFF なら Tab は常に従来の補完へ委譲される
    #[serde(default = "default_true")]
    pub autosuggest_tab: bool,
    /// 表示中プレビューファイルのライブリロード（Issue #233。既定 ON）
    #[serde(default = "default_true")]
    pub preview_live_reload: bool,
    /// 保存時整形（FR-3.33 / Issue #1683。**既定 OFF** = ユーザー確定）。
    ///
    /// ON でも整形するのは**明示的な保存**（⌘S / `tako edit save` / MCP の save）だけで、
    /// 自動保存（500ms のデバウンス）では整形しない（打鍵の 500ms 後に勝手に整形されない）。
    /// **旧ファイルはキーが無くても false で読める**（`#[serde(default)]`）ので移行 Step は
    /// 要らない（`Settings` の指紋は動くが、読み書きは後方互換）
    #[serde(default)]
    pub lsp_format_on_save: bool,
    /// 言語サーバの初期化オプションの上書き（FR-3.28 / Issue #2035。サーバ ID → ドット区切りの
    /// キー → JSON の値）。既定は検出表の `init_options` 列（rust-analyzer の `cargo.targetDir = true`）で、
    /// ここは利用者が変えたキーだけを持つ（`tako lsp options --name <ID> --set KEY=VALUE` /
    /// MCP `tako_lsp_server` の action=options が書く。値 `null` で消す = 表の既定へ戻す）。
    /// 効くのは次にサーバを起こしたときから。**旧ファイルはキーが無くても空で読める**
    /// （`#[serde(default)]`）ので移行 Step は要らない（`Settings` の指紋は動くが、読み書きは後方互換）
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub lsp_init_options:
        std::collections::BTreeMap<String, tako_core::lsp::init_options::Overrides>,
    /// 括弧の自動閉じ（FR-3.5 / Issue #1759。**既定 ON**。形式ごとの既定は `file_type` の
    /// `auto_close` 列で、Markdown・プレーンテキストは ON でも閉じない）。
    /// **旧ファイルはキーが無くても true で読める**（`default_true`）ので移行 Step は要らない
    /// （`Settings` の指紋は動くが、読み書きは後方互換）
    #[serde(default = "default_true")]
    pub editor_auto_close: bool,
    /// tako mod（FR-2.42 / Issue #1879。既定 ON）: 新しく作るペインへ Claude Code の mod を
    /// 読ませる（env `CLAUDE_CODE_PLUGIN_DIRS`）。OFF にしても動いている claude には効かない。
    /// **旧ファイルはキーが無くても true で読める**（`default_true`）ので移行 Step は要らない
    /// （`Settings` の指紋は動くが、読み書きは後方互換）
    #[serde(default = "default_true")]
    pub claude_mod: bool,
    /// リミット後の自動復帰の全体の既定（FR-2.27.16 / Issue #1945。**既定 OFF** = #813 の
    /// ペイン単位オプトインを崩さない）。ステータスバーのボタン / `tako limit-resume on --all` /
    /// MCP `tako_limit_resume`（`all` + `enabled`）が書き、以後にエージェントになったペインが
    /// 最初に採る値になる。**旧ファイルはキーが無くても false で読める**（`#[serde(default)]`）
    /// ので移行 Step は要らない（`Settings` の指紋は動くが、読み書きは後方互換）
    #[serde(default)]
    pub limit_resume_all: bool,
    /// ネットワークが戻ったら、接続エラーで止まったエージェントのセッションをすぐ再開する
    /// （FR-2.27.17 / Issue #2112。**既定 ON** = ユーザー判断）。`tako limit-resume --network on|off` /
    /// MCP `tako_limit_resume`（`network`）/ 設定画面「一般」が書く。**旧ファイルはキーが無くても
    /// ON で読める**（`default_network_resume`）ので移行 Step は要らない（`Settings` の指紋は動くが、
    /// 読み書きは後方互換）
    #[serde(default = "default_network_resume")]
    pub network_resume: bool,
    /// 重い処理の順番待ちの上限（FR-2.43.6 / Issue #1994。`tako queue limits` が書く）。
    /// 各キーは `None` = 機に合わせた既定。**旧ファイルはキーが無くても既定で読める**
    /// （節ごと `#[serde(default)]`）ので移行 Step は要らない（`Settings` の指紋は動くが、
    /// 読み書きは後方互換）
    #[serde(default, skip_serializing_if = "is_default_resources")]
    pub resources: tako_core::queue::LimitSettings,
    /// PDF・画像・動画サムネのデコード済み画像キャッシュ上限（Issue #258。MiB）
    #[serde(default = "default_preview_cache_max_mb")]
    pub preview_cache_max_mb: u64,
    /// tmux バックエンドによるセッション永続化（Phase 5.5 / FR-5。既定 ON。
    /// tmux 不在環境では設定に関わらず直接 spawn へ無害劣化する）
    #[serde(default = "default_true")]
    pub tmux_persist: bool,
    /// スリープ防止モード（Issue #173。既定 while-agents-running）
    #[serde(default)]
    pub sleep_guard_mode: crate::sleep_guard::SleepGuardMode,
    /// スリープ防止の電源条件（Issue #173。既定 ac-only）
    #[serde(default)]
    pub sleep_guard_power: crate::sleep_guard::PowerCondition,
    /// 蓋閉じ防止モード（Issue #218。既定 off）
    #[serde(default)]
    pub lid_sleep_mode: crate::sleep_guard::LidSleepMode,
    /// 蓋閉じ継続の電源条件（Issue #1473。既定 ac-only = 従来どおり AC 接続時のみ）。
    ///
    /// アイドルスリープ側の `sleep_guard_power` とは**別の軸**（蓋を閉じて持ち歩く
    /// リスクはアイドルスリープの防止とは釣り合わないので、まとめて切り替えない）。
    /// **旧ファイルはキーが無くても `PowerCondition::default()` = ac-only で読める**
    /// ので移行 Step は要らない（`Settings` の指紋は動くが、読み書きは後方互換）
    #[serde(default)]
    pub lid_sleep_power: crate::sleep_guard::PowerCondition,
    /// 蓋閉じ継続をバッテリーで続けるときの残量下限（%。Issue #1473。既定 20）。
    /// 旧ファイルにキーが無ければ既定 20 が立つ（同上）
    #[serde(default = "default_lid_battery_floor")]
    pub lid_battery_floor: u8,
    /// ペインの平文ログ保存（Issue #112 B。既定 ON）
    #[serde(default = "default_true")]
    pub pane_logs: bool,
    /// ペインあたりのログ上限（MB。超過でローテーション）
    #[serde(default = "default_pane_log_max_mb")]
    pub pane_log_max_mb: u64,
    /// ログディレクトリ全体の上限（MB。超過で古いファイルから削除）
    #[serde(default = "default_pane_log_total_max_mb")]
    pub pane_log_total_max_mb: u64,
    /// 直接ペインのスクロールバック保持上限（行。Issue #818。既定 10,000）。
    /// 飽和すると `行 × 桁 × 24 B` を保持するので、軽量運用では下げられる。
    /// tmux バックエンドペイン（persist ON）は alt screen のため元々ほぼ 0
    #[serde(default = "default_scrollback_lines")]
    pub scrollback_lines: usize,
    /// フォーカスの無いペインの出力による再描画の上限（fps。Issue #1979。既定 30）。
    /// フォーカス中のペインは常に 60 fps。**項目が無い旧ファイルは既定で読める**
    /// （serde の default。移行は要らない）
    #[serde(default = "default_unfocused_redraw_fps")]
    pub unfocused_redraw_fps: u32,
    /// マウス報告を要求する TUI（全画面の claude 等）へ左クリック / ドラッグを渡す
    /// （Issue #1961。既定 ON = 判断済み）。OFF で #1961 前（常に tako の選択）へ戻る。
    /// **項目が無い旧ファイルは既定 ON で読める**（serde の default。移行は要らない）
    #[serde(default = "default_mouse_click_forward")]
    pub mouse_click_forward: bool,
    /// 貼り付けの本文に API キー・パスワードらしきものがあれば、PTY へ流す前に確かめる
    /// （Issue #2046。**既定 ON** = ユーザー確定）。**項目が無い旧ファイルも ON で読む**
    /// （serde の default。古い版が書いた設定ファイルで off にならない = 移行は要らない）
    #[serde(default = "default_paste_guard")]
    pub paste_guard: bool,
    /// 貼り付けの確認の段（確認 / 警告だけ）・許可リスト（指紋と伏せ字だけ）・無効にした規則
    /// （Issue #2050）。**旧ファイルは節が無くても既定（確認・許可なし・全規則）で読める**
    /// （節ごと `#[serde(default)]`・各キーも default）ので移行 Step は要らない
    #[serde(
        default,
        skip_serializing_if = "tako_core::paste_guard::Policy::is_default"
    )]
    pub paste_guard_policy: tako_core::paste_guard::Policy,
    /// UI テーマ（Issue #217。"dark" / "light"。既定 dark）
    #[serde(default = "default_theme")]
    pub theme: String,
    /// UI 表示モード（Issue #691 / #694。"terminal"（既定）/ "gui"）。
    /// 既定が terminal なので、この項目を知らない既存ユーザーの体験は変わらない
    #[serde(default = "default_ui_mode")]
    pub ui_mode: String,
    /// 左サイドバー（ファイルツリー）の幅（px 整数。Issue #307。既定 244）
    #[serde(default = "default_sidebar_width")]
    pub sidebar_width: u32,
    /// ファイルツリーでドット始まりの項目を表示する（Issue #550。既定 false = 非表示）
    #[serde(default)]
    pub show_hidden_files: bool,
    /// エラーレポートの自動送信（Issue #333。既定 OFF = opt-in）
    #[serde(default)]
    pub telemetry: bool,
    /// 初回起動のウェルカムバナーを閉じた（Issue #549。既定 false）。
    /// 「初回かどうか」の主判定は settings.json の実在（`welcome::should_show`）で、
    /// これはユーザーが明示的に閉じた記録。CLI / MCP `tako welcome` から操作できる
    #[serde(default)]
    pub welcome_dismissed: bool,
    /// 初回起動から始まった導線（#1510）が続いているか（既定 false）。
    /// 初回起動で立ち、master を起動したら倒れる。立っているあいだはバナーが毎回出る
    /// （残り作業 = エージェント CLI の導入・ログイン を出し続ける）。**既存ユーザーの
    /// ファイルには無い = serde の default で false** なので、#1510 より前から使っている人には出ない
    #[serde(default)]
    pub welcome_onboarding: bool,
    /// 初回起動から始まった導線（#2879: ボタン → setup → 対話）が続いているか（既定 false）。
    /// 初回起動の「セットアップを実行」を押したときに立ち（**起動しただけでは書かない**。それまでは
    /// settings.json が無いこと自体が初回の印）、master を起動したら倒れる。立っているあいだは
    /// バナーが毎回出る。**既存の利用者のファイルには無い = serde の default で false** なので、
    /// 初回起動を済ませた人（#1510 の `welcome_onboarding` が立ったままの人を含む）には出ない
    #[serde(default)]
    pub welcome_guided: bool,
    /// 更新通知カードを閉じたときの対象バージョン（Issue #616。None = 閉じていない）。
    /// 値は「どのバージョンを案内していたか」を表すキー（例 `"stable:0.6.1 test:0.7.0-test.1"`）。
    /// 新しいバージョンを検知するとキーが変わり、カードは再び出る（= バージョン単位の抑止）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update_card_dismissed: Option<String>,
    /// ステータスバーの利用制限表示で選択中のサービス（Issue #321。既定 "claude"）
    #[serde(default = "default_limit_service")]
    pub limit_service: String,
    /// UI 表示言語（Issue #435。"system" / "ja" / "en"。既定 system = OS ロケール追従）
    #[serde(default = "default_language")]
    pub language: String,
    /// 拡張子ごとの実行コマンド既定（FR-3.18, #453。キーは小文字拡張子・ドットなし。
    /// 値は変数展開が効くコマンドテンプレート。組み込み既定を上書き・追加する）
    #[serde(default)]
    pub runner_defaults: std::collections::BTreeMap<String, String>,
    /// ビルトイン dark/light への部分色上書き（Issue #459。キーは色名、値は "#RRGGBB"）
    #[serde(default)]
    pub theme_colors:
        std::collections::BTreeMap<String, std::collections::BTreeMap<String, String>>,
    /// 名前付きカスタムテーマプリセット（Issue #459）
    #[serde(default)]
    pub theme_presets: std::collections::BTreeMap<String, ThemePreset>,
    /// フォントファミリー（省略時はビルトイン既定 Menlo。Issue #459）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_family: Option<String>,
    /// フォントサイズ（省略時はビルトイン既定 13.0。Issue #459）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f32>,
}

/// テーマプリセット（Issue #459）
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThemePreset {
    pub base: String,
    #[serde(default)]
    pub colors: std::collections::BTreeMap<String, String>,
}

fn default_theme() -> String {
    "dark".into()
}

fn default_ui_mode() -> String {
    tako_core::ui_mode::UiMode::default().as_str().into()
}

fn default_sidebar_width() -> u32 {
    244
}

fn default_true() -> bool {
    true
}

fn is_default_resources(r: &tako_core::queue::LimitSettings) -> bool {
    *r == tako_core::queue::LimitSettings::default()
}

fn default_pane_log_max_mb() -> u64 {
    5
}

fn default_pane_log_total_max_mb() -> u64 {
    200
}

fn default_scrollback_lines() -> usize {
    tako_core::scrollback::DEFAULT_LINES
}

fn default_unfocused_redraw_fps() -> u32 {
    tako_core::redraw_limit::DEFAULT_UNFOCUSED_FPS
}

fn default_mouse_click_forward() -> bool {
    tako_core::mouse_forward::DEFAULT_ENABLED
}

fn default_paste_guard() -> bool {
    tako_core::paste_guard::DEFAULT_ENABLED
}

fn default_network_resume() -> bool {
    tako_core::net_resume::DEFAULT_ENABLED
}

fn default_lid_battery_floor() -> u8 {
    crate::sleep_guard::DEFAULT_LID_BATTERY_FLOOR
}

fn default_preview_cache_max_mb() -> u64 {
    tako_core::PREVIEW_CACHE_DEFAULT_MB
}

fn default_limit_service() -> String {
    "claude".into()
}

fn default_language() -> String {
    "system".into()
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            auto_rename: true,
            port_detect: true,
            ssh_auto_folders: true,
            autosuggest: true,
            autosuggest_hint: true,
            autosuggest_tab: true,
            preview_live_reload: true,
            lsp_format_on_save: false,
            lsp_init_options: std::collections::BTreeMap::new(),
            editor_auto_close: true,
            claude_mod: true,
            limit_resume_all: false,
            network_resume: default_network_resume(),
            resources: tako_core::queue::LimitSettings::default(),
            preview_cache_max_mb: default_preview_cache_max_mb(),
            tmux_persist: true,
            sleep_guard_mode: crate::sleep_guard::SleepGuardMode::default(),
            sleep_guard_power: crate::sleep_guard::PowerCondition::default(),
            lid_sleep_mode: crate::sleep_guard::LidSleepMode::default(),
            lid_sleep_power: crate::sleep_guard::PowerCondition::default(),
            lid_battery_floor: default_lid_battery_floor(),
            pane_logs: true,
            pane_log_max_mb: default_pane_log_max_mb(),
            pane_log_total_max_mb: default_pane_log_total_max_mb(),
            scrollback_lines: default_scrollback_lines(),
            unfocused_redraw_fps: default_unfocused_redraw_fps(),
            mouse_click_forward: default_mouse_click_forward(),
            paste_guard: default_paste_guard(),
            paste_guard_policy: tako_core::paste_guard::Policy::default(),
            theme: default_theme(),
            ui_mode: default_ui_mode(),
            sidebar_width: default_sidebar_width(),
            show_hidden_files: false,
            telemetry: false,
            welcome_dismissed: false,
            welcome_onboarding: false,
            welcome_guided: false,
            update_card_dismissed: None,
            limit_service: default_limit_service(),
            language: default_language(),
            runner_defaults: std::collections::BTreeMap::new(),
            theme_colors: std::collections::BTreeMap::new(),
            theme_presets: std::collections::BTreeMap::new(),
            font_family: None,
            font_size: None,
        }
    }
}

impl Settings {
    /// スリープ防止の設定一式（#1473）。
    ///
    /// `update` / `status` の呼び出し側（GUI の 2 秒 tick / dispatch / CLI）が
    /// **ここ 1 か所から作る**ので、設定を足しても渡し忘れる経路が生まれない
    pub fn sleep_guard_config(&self) -> crate::sleep_guard::SleepGuardConfig {
        crate::sleep_guard::SleepGuardConfig {
            mode: self.sleep_guard_mode,
            power_condition: self.sleep_guard_power,
            lid_sleep_mode: self.lid_sleep_mode,
            lid_power_condition: self.lid_sleep_power,
            lid_battery_floor: self.lid_battery_floor,
        }
    }

    /// theme 値からテーマ実体を解決する（Issue #459）。
    /// 優先順: プリセット名 → ビルトイン名 + theme_colors 上書き → ダークフォールバック
    pub fn resolve_theme(&self) -> (tako_core::theme::Theme, Vec<String>) {
        self.resolve_theme_named(&self.theme)
    }

    /// テーマの名前（"dark" / "light" / プリセット名）からテーマ実体を解決する。
    /// 規則は [`Self::resolve_theme`] と同じで、いまの theme ではなく `name` を引く
    /// （`tako theme colors --target` が、いまのテーマに依らず指定のテーマの色を返す。#2321）
    pub fn resolve_theme_named(&self, name: &str) -> (tako_core::theme::Theme, Vec<String>) {
        use tako_core::theme::{Theme, ThemeMode};
        let mode = match self.theme_presets.get(name) {
            Some(preset) => ThemeMode::parse(&preset.base).unwrap_or_default(),
            None => ThemeMode::parse(name).unwrap_or_default(),
        };
        let mut theme = Theme::for_mode(mode);
        let warnings = self
            .theme_overrides_named(name)
            .map(|overrides| theme.apply_overrides(overrides))
            .unwrap_or_default();
        if let Some(ref family) = self.font_family {
            theme.font_family = family.clone();
        }
        if let Some(size) = self.font_size {
            let size = size.clamp(8.0, 32.0);
            theme.font_size = size;
            theme.line_height = size * (17.0 / 13.0);
        }
        (theme, warnings)
    }

    /// 今の theme に重ねる色の上書き（プリセットならその colors、ビルトインなら
    /// `theme_colors` のそのモードの表）。
    ///
    /// [`Self::resolve_theme`] と `tako theme colors` の `source` が同じ表を引く（#1830）。
    /// 以前の `colors` は表を別の規則（theme の名前 → GUI のモードへのフォールバック）で選び、
    /// settings.json がライトで GUI がダークのとき、ライトの既定の色に dark の上書きの
    /// 出どころを付けて返していた
    pub fn active_theme_overrides(&self) -> Option<&std::collections::BTreeMap<String, String>> {
        self.theme_overrides_named(&self.theme)
    }

    /// 名前のテーマに重ねる色の上書き（[`Self::active_theme_overrides`] と同じ表の選び方で、
    /// いまの theme ではなく `name` を引く。#2321）
    pub fn theme_overrides_named(
        &self,
        name: &str,
    ) -> Option<&std::collections::BTreeMap<String, String>> {
        use tako_core::theme::ThemeMode;
        match self.theme_presets.get(name) {
            Some(preset) => Some(&preset.colors),
            None => self
                .theme_colors
                .get(ThemeMode::parse(name).unwrap_or_default().as_str()),
        }
    }

    /// `name` をテーマとして解決したときの正規の名前（プリセット名はそのまま、ビルトインは
    /// "dark" / "light"）。どちらでもない名前は `None`（黙ってダークへ落とさない。#2321）
    pub fn known_theme_name(&self, name: &str) -> Option<String> {
        if self.theme_presets.contains_key(name) {
            return Some(name.to_string());
        }
        tako_core::theme::ThemeMode::parse(name).map(|m| m.as_str().to_string())
    }

    /// ペインログ設定を tako-core の設定型へ解決する（Issue #112）
    pub fn pane_log_config(&self) -> tako_core::pane_log::PaneLogConfig {
        tako_core::pane_log::PaneLogConfig {
            enabled: self.pane_logs,
            max_bytes_per_pane: self.pane_log_max_mb.max(1) * 1024 * 1024,
            max_total_bytes: self.pane_log_total_max_mb.max(1) * 1024 * 1024,
        }
    }

    /// スクロールバック保持上限を解決する（Issue #818）。
    /// **手書きの範囲外値は丸める**（`pane_log_config` と同じ方針。
    /// 0 を書かれて履歴ゼロのペインが立つより、下限で起動するほうが直せる）
    pub fn resolved_scrollback_lines(&self) -> usize {
        tako_core::scrollback::clamp_lines(self.scrollback_lines)
    }

    /// フォーカスの無いペインの再描画の上限を解決する（Issue #1979）。
    /// 手書きの 0 は既定へ、上限超えは上限へ丸める（起動は必ず成立させる）
    pub fn resolved_unfocused_redraw_fps(&self) -> u32 {
        tako_core::redraw_limit::clamp_fps(self.unfocused_redraw_fps)
    }

    /// テーマモードを tako-core の型へ解決する（不明値は既定ダーク。Issue #217）
    pub fn theme_mode(&self) -> tako_core::theme::ThemeMode {
        tako_core::theme::ThemeMode::parse(&self.theme).unwrap_or_default()
    }

    /// UI 表示モードを tako-core の型へ解決する（不明値は既定 terminal。Issue #694）
    pub fn ui_mode(&self) -> tako_core::ui_mode::UiMode {
        tako_core::ui_mode::UiMode::parse(&self.ui_mode).unwrap_or_default()
    }

    /// 利用制限表示の選択サービスを解決する（不明値は既定 Claude。Issue #321）
    pub fn limit_service(&self) -> tako_core::LimitService {
        tako_core::LimitService::parse(&self.limit_service).unwrap_or_default()
    }

    /// UI 表示言語の設定値を tako-core の型へ解決する（不明値は既定 system。Issue #435）
    pub fn lang_setting(&self) -> tako_core::i18n::LangSetting {
        tako_core::i18n::LangSetting::parse(&self.language).unwrap_or_default()
    }
}

/// 設定ファイルのパス（`<data_dir>/settings.json`）
pub fn settings_path() -> Option<PathBuf> {
    tako_core::paths::data_dir().map(|d| d.join("settings.json"))
}

/// 設定を読む。ファイルが無い・壊れている場合は既定値（呼び出し側でエラー扱いしない）
pub fn load() -> Settings {
    settings_path()
        .and_then(|p| load_from(&p))
        .unwrap_or_default()
}

/// 表示言語の設定だけを引く。**settings.json に触らない**（退避も記録もしない）。
///
/// [`load`] は文字として読めない settings.json を退避へ移す（#2238）。移行の様子を見せる口
/// （`tako migrate` / `tako setup`）が言語を決めるためだけに [`load`] を呼ぶと、移行が見る前に
/// ファイルが表から外れ、報告から settings.json が消える。読めなければ既定（system）
pub fn peek_lang_setting() -> tako_core::i18n::LangSetting {
    settings_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|text| serde_json::from_str::<Settings>(&text).ok())
        .map(|s| s.lang_setting())
        .unwrap_or_default()
}

/// GUI の外（`tako` CLI・MCP の stdio ブリッジ）が GUI へ繋ぐ口の断りを組む表示言語（#2365）。
///
/// CLI は GUI へ送るだけの枝で表示言語のグローバルを決めない（毎回 settings.json を読まない）ので、
/// 接続の失敗・時間切れの断りを組むときに初めて設定から解決する（解決は CLI の前段の `front_err` と
/// 同じ [`peek_lang_setting`]）。system のときの OS の検出はプロセスを起こすことがあるので、
/// **1 プロセスで 1 回**だけ解決して覚える（発見ファイルの候補を順に試して断りを何度組んでも 1 回）。
/// GUI は使わない（GUI の表示言語は実行中に切り替わるので `tako_core::i18n::lang()` を引く）
pub fn client_lang() -> tako_core::i18n::Lang {
    static LANG: std::sync::OnceLock<tako_core::i18n::Lang> = std::sync::OnceLock::new();
    *LANG.get_or_init(|| peek_lang_setting().resolve())
}

/// 指定パスから設定を読む（不在・破損は None）。
///
/// **破損していたら既定値へ落とす前に退避する**（#916）。settings.json は
/// theme_colors / theme_presets / runner_defaults のようにユーザーが手で書く
/// 情報を持つのに、旧実装は破損を黙って既定値扱いし、直後の [`save`] が
/// 元の内容を上書きして復元不能にしていた。
///
/// 文字として読めない中身（UTF-8 でない・権限で読めない）は文字列の退避口を通れないので、
/// **バイトのまま番号付きの退避へ移して**から既定値へ落とす（`LoadIssue::read_failed` =
/// `migration::quarantine_raw`。recent / shortcuts と同じ口。#2238）。以前は退避せずに落ち、
/// 次の保存（`tako telemetry off` など）が元の中身を消していた
pub fn load_from(path: &std::path::Path) -> Option<Settings> {
    load_and_report(path).0
}

/// [`load_from`] の本体。破損を persist.log へ申告したら、その 1 行も返す
/// （「実行中に何度壊れても毎回記録される」をテストが配線ごと確かめる口。#1819）
fn load_and_report(path: &std::path::Path) -> (Option<Settings>, Option<String>) {
    let json = match std::fs::read_to_string(path) {
        Ok(json) => json,
        Err(e) => return (None, report_read_failed(path, &e)),
    };
    match serde_json::from_str(&json) {
        Ok(settings) => {
            UNREADABLE_SEEN.forget(path);
            (Some(settings), None)
        }
        Err(e) => {
            let quarantine =
                tako_core::migration::quarantine_unreadable(path, &tako_core::migration::FsIo);
            if !UNREADABLE_SEEN.first_sighting(path, &json) {
                return (None, None);
            }
            // 理由は種類と行・列だけ（#2230。serde の素の文言は型が違うと設定の値を引用する）
            let reason = tako_core::load_issue::json_error_reason(&e);
            let line = unreadable_line(UNPARSABLE_HEAD, path, &reason, quarantine.as_ref());
            crate::diag::persist_log(&line);
            (None, Some(line))
        }
    }
}

/// 文字として読めなかった settings.json をバイトのまま退避へ移し、persist.log へ 1 行（#2238）。
/// 不在は何もしない（既定値が正しい答え）。記録の規則は recent / shortcuts（`data_files`）と同じ:
/// 移した回ごとに 1 行（元は表から外れるので同じ中身を読み直さない）・同じバイト列の退避が
/// 既にあった回は書かない・移せなかったときはプロセス内で理由ごとに 1 回
fn report_read_failed(path: &std::path::Path, e: &io::Error) -> Option<String> {
    if tako_core::load_issue::legacy_2238() {
        return None;
    }
    let issue = tako_core::load_issue::LoadIssue::read_failed(path, e)?;
    match issue.quarantine() {
        Some(q) if !q.copied => return None,
        Some(_) => {}
        None if !UNREADABLE_SEEN.first_sighting(path, issue.reason()) => return None,
        None => {}
    }
    let line = unreadable_line(READ_FAILED_HEAD, path, issue.reason(), issue.quarantine());
    crate::diag::persist_log(&line);
    Some(line)
}

/// 破損の申告の重複除け（#1819）。**壊れた中身ごとに 1 回**申告する。
///
/// `load` は多くの経路から呼ばれるので、読むたびに申告するとログが溢れる。以前は
/// 「1 プロセス 1 回」で抑えていたので、実行中にもう一度（別の中身で）壊れても
/// 記録が残らなかった（実測）。いまは「そのファイルで直前に申告した中身と違う」ときに
/// 申告し、読めた回に忘れる（壊れる → 直る → 同じ中身でまた壊れる、も 2 回と数える）
pub(crate) struct UnreadableSeen(std::sync::Mutex<Vec<(PathBuf, String)>>);

static UNREADABLE_SEEN: UnreadableSeen = UnreadableSeen::new();

impl UnreadableSeen {
    pub(crate) const fn new() -> Self {
        Self(std::sync::Mutex::new(Vec::new()))
    }

    /// そのファイルがこの中身で壊れているのを見たのが初めてなら true
    /// （以後は同じ中身のあいだ false）
    pub(crate) fn first_sighting(&self, path: &std::path::Path, body: &str) -> bool {
        let mut seen = self.0.lock().unwrap_or_else(|e| e.into_inner());
        match seen.iter_mut().find(|(p, _)| p == path) {
            Some((_, last)) if last == body => false,
            Some((_, last)) => {
                *last = body.to_string();
                true
            }
            None => {
                seen.push((path.to_path_buf(), body.to_string()));
                true
            }
        }
    }

    /// 読めた = 直った。次に壊れたら中身が前と同じでも申告する
    pub(crate) fn forget(&self, path: &std::path::Path) {
        let mut seen = self.0.lock().unwrap_or_else(|e| e.into_inner());
        seen.retain(|(p, _)| p != path);
    }
}

/// 解釈できなかった settings.json の申告の頭
const UNPARSABLE_HEAD: &str = "settings.json を解釈できないので既定値で動く";
/// 文字として読めなかった（UTF-8 でない・権限で読めない）settings.json の申告の頭（#2238）
const READ_FAILED_HEAD: &str = "settings.json を読めないので既定値で動く";

/// 破損の申告の 1 行（退避先と、押し出しが起きたならその旨も載せる）
fn unreadable_line(
    head: &str,
    path: &std::path::Path,
    reason: &str,
    quarantine: Option<&tako_core::migration::Quarantine>,
) -> String {
    let where_to = match quarantine {
        Some(q) if q.evicted => format!(
            "{}・{}",
            q.path.display(),
            tako_core::migration::eviction_note()
        ),
        Some(q) => q.path.display().to_string(),
        None => "（退避できず）".to_string(),
    };
    format!("{head}: {}（{reason}・退避 {where_to}）", path.display())
}

/// 読めない色の上書きを無視した行の頭（起動時・読み直しで共通。#1756 / #1763）
pub const THEME_WARNING_IGNORED: &str = "テーマの色上書きを無視: ";

/// 前回無視した上書きが、読み直した設定では警告にならなくなった行の頭（#1763）。
/// 手で直したときのほか、テーマを切り替えてその上書きを読まなくなったときも出る
pub const THEME_WARNING_RESOLVED: &str =
    "テーマの色上書きの警告が解消（読み直した設定では出ない）: ";

/// テーマを settings.json から解決し、読めない色の警告を persist.log へ出す行を決める帳簿（#1763）。
///
/// **起動時と実行中の読み直し（`ControlHost::reload_theme` / タブバーのトグル）が
/// [`ThemeWarningLog::reload`] の 1 本を通る**。以前は起動時だけが警告を残し、読み直しは
/// 捨てていたので、実行中に settings.json を手で直した値がなぜ効かないのかを追えなかった。
///
/// 読み直しは色を 1 つ変えるたび・テーマを切り替えるたびに走るので、警告をそのまま出すと
/// 同じ行が積もる。そこで**前回と同じ警告は出さず**、変わったぶんだけを出す:
/// 消えた警告は [`THEME_WARNING_RESOLVED`]、増えた警告は起動時と同じ
/// [`THEME_WARNING_IGNORED`] の形式で出す（同じ色の値が別の読めない値へ変わったときは両方が出る）
#[derive(Debug, Default)]
pub struct ThemeWarningLog {
    /// 前回までに persist.log へ反映した警告（起動前は空）
    last: Vec<String>,
}

impl ThemeWarningLog {
    /// settings.json を読んでテーマを解決し、persist.log へ出す行と一緒に返す
    pub fn reload(&mut self) -> (tako_core::theme::Theme, Vec<String>) {
        let (theme, warnings) = load().resolve_theme();
        let lines = self.record(warnings);
        (theme, lines)
    }

    /// 今回の警告から persist.log へ出す行を決め、帳簿を今回の状態へ進める
    pub fn record(&mut self, warnings: Vec<String>) -> Vec<String> {
        let resolved = self
            .last
            .iter()
            .filter(|w| !warnings.contains(w))
            .map(|w| format!("{THEME_WARNING_RESOLVED}{w}"));
        let ignored = warnings
            .iter()
            .filter(|w| !self.last.contains(w))
            .map(|w| format!("{THEME_WARNING_IGNORED}{w}"));
        let lines = resolved.chain(ignored).collect();
        self.last = warnings;
        lines
    }

    /// いま適用しているテーマで無視している色の上書き（`<キー>: <理由>`。#1820）。
    ///
    /// 最後の [`Self::reload`] の警告そのもので、persist.log へ
    /// [`THEME_WARNING_IGNORED`] を付けて出した行の本体と同じ文字列。
    /// `tako theme` / MCP `tako_theme` の応答の `warnings` はここから組む
    pub fn current(&self) -> &[String] {
        &self.last
    }
}

/// 設定を**丸ごと置き換える**（設定画面の settings.json の直接編集のように、読まずに全体を書く口）。
/// 錠（[`crate::config_io::lock_data_file`]）の内側で書くので、並ぶ [`mutate`] の読み書きの途中には割り込まない。
///
/// **読んで欄を変えて書くなら [`mutate`] / [`try_mutate`] を通す**（#3046）。`load()` → 欄を変える →
/// `save()` の形は、間に GUI・CLI・remote daemon の別の保存が入るとその変更を黙って消す
/// （番犬 `crates/tako-control/tests/issue3046_data_file_writer_watchdog.rs` が名指す）
pub fn save(settings: &Settings) -> io::Result<PathBuf> {
    let path = settings_path().ok_or_else(|| crate::config_io::DataDirUnresolved.io_error())?;
    let w = crate::config_io::DataFileWrite::from_env();
    let _lock = crate::config_io::lock_data_file(&path, &w);
    write_carried(&path, settings, &w)?;
    Ok(path)
}

/// settings.json を錠の内側で読み・変え・書く（#3046）。閉包の値によらず書き戻す
/// （書かずに済ませたい・断りたいなら [`try_mutate`]）。
///
/// 読みは [`load`] と同じ（壊れていれば退避してから既定値）。錠は GUI のスレッド・CLI・remote daemon・
/// `tako migrate` の読み書きを直列にし、待つのは上限 [`crate::config_io::DATA_FILE_LOCK_WAIT`] まで
pub fn mutate<R>(f: impl FnOnce(&mut Settings) -> R) -> io::Result<R> {
    try_mutate(|s| Ok::<R, std::convert::Infallible>(f(s)))
        .map(|r| r.unwrap_or_else(|never| match never {}))
}

/// 断れる [`mutate`]。閉包が `Err` を返したら**書き戻さない**（ファイルに触らない）。
/// 外側の `Err` は書き出しの断り、内側は閉包の値（`projects.yaml` の `try_mutate_typed` と同じ形。#2569）。
///
/// データディレクトリが決まらないときは、修正前（`load()` = 既定値 → 変える → `save()`）と同じ順で、
/// 閉包を既定値へ当てて断りがあればそれを、無ければ置き場の断りを返す
pub fn try_mutate<R, E>(f: impl FnOnce(&mut Settings) -> Result<R, E>) -> io::Result<Result<R, E>> {
    let Some(path) = settings_path() else {
        return match f(&mut Settings::default()) {
            Err(e) => Ok(Err(e)),
            Ok(_) => Err(crate::config_io::DataDirUnresolved.io_error()),
        };
    };
    try_mutate_at_with(&path, &crate::config_io::DataFileWrite::from_env(), f)
}

/// [`try_mutate`] のパスと書き方を受ける本体（テストが A/B の腕と窓の注入を渡す口）
pub fn try_mutate_at_with<R, E>(
    path: &std::path::Path,
    w: &crate::config_io::DataFileWrite<'_>,
    f: impl FnOnce(&mut Settings) -> Result<R, E>,
) -> io::Result<Result<R, E>> {
    // 注入（#3213・使い捨て）: 錠を取る前に読む
    let early = std::env::var_os("TMP3213_READ_FIRST").map(|_| load_from(path));
    let _lock = crate::config_io::lock_data_file(path, w);
    let mut settings = early.unwrap_or_else(|| load_from(path)).unwrap_or_default();
    let result = f(&mut settings);
    if result.is_ok() {
        write_carried(path, &settings, w)?;
    }
    Ok(result)
}

/// 導線の印（[`CARRY_WELCOME_GUIDED`]）を載せて書く。呼び手の値は変えない（載せるのは書く写しだけ）
fn write_carried(
    path: &std::path::Path,
    settings: &Settings,
    w: &crate::config_io::DataFileWrite<'_>,
) -> io::Result<()> {
    if CARRY_WELCOME_GUIDED.load(std::sync::atomic::Ordering::SeqCst) && !settings.welcome_guided {
        let mut carried = settings.clone();
        carried.welcome_guided = true;
        save_to_with(path, &carried, w)
    } else {
        save_to_with(path, settings, w)
    }
}

/// 初回起動のこのプロセスで、ほかの設定の保存にも導線の印（`welcome_guided`）を載せるか（#2879）。
///
/// 導線の印は「セットアップを実行」を押したときに書く（起動しただけではファイルを増やさない）。
/// その前に利用者が別の設定を変えて settings.json ができると、次の起動は「初回ではない・印も無い」と
/// 読んでバナーが消える。それを防ぐため、初回起動の GUI がこれを立てているあいだは、どの保存にも印を載せる。
/// 立てるのは GUI だけ（`welcome::carry_guided_on_first_launch`）。導線を終える・閉じると倒す
static CARRY_WELCOME_GUIDED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// [`CARRY_WELCOME_GUIDED`] を立てる / 倒す
pub fn set_carry_welcome_guided(on: bool) {
    CARRY_WELCOME_GUIDED.store(on, std::sync::atomic::Ordering::SeqCst);
}

/// 指定パスへ設定を丸ごと書き出す（隔離した検証の置き場へ書く口。錠は取らない = 読んで変えて書くなら
/// [`try_mutate_at_with`]）。書き方は共通の書き手 [`crate::config_io::write_data_file`]（#3046）
pub fn save_to(path: &std::path::Path, settings: &Settings) -> io::Result<()> {
    save_to_with(path, settings, &crate::config_io::DataFileWrite::from_env())
}

/// [`save_to`] の書き方を受ける版（テストが A/B の腕と窓の注入を渡す口）。
///
/// 書き方は [`crate::config_io::write_data_file`] の 1 実装: 書き込みごとに固有の tmp 名へ書いて `sync_all` し、
/// rename で置き換える。#3046 より前は固定の `settings.json.tmp` へ書いて fsync せずに rename していたので、
/// 2 本が重なると同じ tmp を奪い合い（片方の rename が ENOENT・片方の中身が消える）、電源断の直後は
/// 0 バイトの settings.json が残りえた（読み込みが退避して既定値へ落ちる = 利用者の設定がまとめて初期値へ戻る）
pub fn save_to_with(
    path: &std::path::Path,
    settings: &Settings,
    w: &crate::config_io::DataFileWrite<'_>,
) -> io::Result<()> {
    if path.parent().is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "親ディレクトリが無い",
        ));
    }
    let json = serde_json::to_string_pretty(settings)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    crate::config_io::write_data_file(path, &json, crate::config_io::LegacyShape::FixedTmp, w)
        .map_err(crate::config_io::WriteError::into_os_io_error)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #916: 壊れた settings.json は既定値へ落ちる前に退避され、
    /// 直後の保存で消えない
    #[test]
    fn 壊れた設定は退避されてから既定値になる() {
        let path = temp_path("broken");
        let dir = path.parent().expect("親がある").to_path_buf();
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("作れる");
        std::fs::write(&path, "{ \"theme\": ").expect("書ける");
        assert!(load_from(&path).is_none(), "壊れているので None");
        let quarantine = tako_core::migration::quarantine_path(&path);
        assert_eq!(
            std::fs::read_to_string(&quarantine).expect("退避が読める"),
            "{ \"theme\": ",
            "元の内容が残る"
        );
        // 既定値で保存し直しても退避は残る（= 復元できる）
        save_to(&path, &Settings::default()).expect("保存できる");
        assert!(quarantine.is_file());
        assert!(load_from(&path).is_some(), "保存後は読める");
        // #1819: 実行中にもう一度、別の中身で壊れても、その中身も保存の前に残る
        // （以前は 1 本目が在ると何も写さず、直後の保存が 2 回目の中身を消していた）
        std::fs::write(&path, "{ \"theme\": \"light\", ").expect("書ける");
        assert!(load_from(&path).is_none(), "壊れているので None");
        save_to(&path, &Settings::default()).expect("保存できる");
        assert_eq!(
            std::fs::read_to_string(tako_core::migration::quarantine_slot_path(&path, 2))
                .expect("2 本目の退避が読める"),
            "{ \"theme\": \"light\", ",
            "2 回目に壊れた中身も残る"
        );
        assert_eq!(
            std::fs::read_to_string(&quarantine).expect("退避が読める"),
            "{ \"theme\": ",
            "1 本目は塗り潰さない"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #1819: 実行中に何度壊れても、**壊れた回ごとに**退避と申告が両方残る
    /// （`load_from` の配線ごと固定する。以前は 1 プロセス 1 回しか申告せず、
    /// 2 回目の中身は退避されずに直後の保存で消えていた）
    #[test]
    fn 実行中に何度壊れても退避と申告が毎回残る() {
        let path = temp_path("second-break");
        let dir = path.parent().expect("親がある").to_path_buf();
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("作れる");
        let bodies = [
            "{ \"theme\": \"1\"",
            "{ \"theme\": \"2\"",
            "{ \"theme\": \"3\"",
        ];
        for (i, body) in bodies.iter().enumerate() {
            std::fs::write(&path, body).expect("書ける");
            let (loaded, line) = load_and_report(&path);
            assert!(loaded.is_none(), "{} 回目: 壊れているので None", i + 1);
            let dest = tako_core::migration::quarantine_slot_path(&path, i + 1);
            let line = line.unwrap_or_else(|| panic!("{} 回目も申告する", i + 1));
            assert!(
                line.contains(&dest.display().to_string()),
                "{} 回目の申告は今回の退避先を名指す: {line}",
                i + 1
            );
            // 同じ中身を読み直しただけでは申告しない（ログを溢れさせない）
            assert_eq!(load_and_report(&path).1, None, "{} 回目の読み直し", i + 1);
            // 呼び出し側の保存（load → 既定値 → save）が上書きしても消えない
            save_to(&path, &Settings::default()).expect("保存できる");
            assert_eq!(
                std::fs::read_to_string(&dest).expect("退避が読める"),
                *body,
                "{} 回目に壊れた中身が残る",
                i + 1
            );
        }
        // 読めたら忘れる = 直ったあと同じ中身でまた壊れたら、それも申告する
        assert!(load_from(&path).is_some());
        std::fs::write(&path, bodies[2]).expect("書ける");
        assert!(
            load_and_report(&path).1.is_some(),
            "直ってから壊れた回も申告する"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #2238: 文字として読めない（UTF-8 でない）settings.json はバイトのまま番号付きの退避へ移し、
    /// 呼び出し側の保存（load → 既定値 → save）が上書きしても中身が残る。別の中身の 2 回目も残り、
    /// 同じ中身は積まない（申告もしない）
    #[test]
    fn utf8でない設定はバイトのまま退避へ移してから既定値になる() {
        if tako_core::load_issue::legacy_2238() || tako_core::load_issue::legacy_2231() {
            return;
        }
        let path = temp_path("nonutf8");
        let dir = path.parent().expect("親がある").to_path_buf();
        assert!(dir.starts_with(std::env::temp_dir()), "一時 dir の中だけ");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("作れる");
        let slot = |n| tako_core::migration::quarantine_slot_path(&path, n);
        let bodies: [&[u8]; 2] = [b"\xff\xfe{\"theme\": \"light\"}\xff", b"\xfe\xff MARK \x80"];
        for (i, body) in bodies.iter().enumerate() {
            std::fs::write(&path, body).expect("書ける");
            let (loaded, line) = load_and_report(&path);
            assert!(loaded.is_none(), "{} 回目: 読めないので None", i + 1);
            let line = line.unwrap_or_else(|| panic!("{} 回目も申告する", i + 1));
            assert!(line.starts_with(READ_FAILED_HEAD), "{line}");
            assert!(line.contains(&slot(i + 1).display().to_string()), "{line}");
            assert!(!line.contains("MARK"), "中身を載せない: {line}");
            assert!(!path.exists(), "表から外す");
            save_to(&path, &Settings::default()).expect("保存できる");
            assert_eq!(std::fs::read(slot(i + 1)).expect("退避が読める"), *body);
        }
        assert_eq!(
            std::fs::read(slot(1)).expect("読める"),
            bodies[0],
            "1 本目を上書きしない"
        );
        // 同じ中身の 3 回目は積まない・申告しない
        std::fs::write(&path, bodies[1]).expect("書ける");
        let (loaded, line) = load_and_report(&path);
        assert!(loaded.is_none() && line.is_none(), "{line:?}");
        assert!(!slot(3).exists() && !path.exists());
        // 不在は申告しない
        assert_eq!(load_and_report(&path).1, None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #1819: 破損の申告は「壊れた中身ごとに 1 回」。以前は 1 プロセス 1 回だったので、
    /// 実行中に 2 回目に壊れた事実が persist.log に残らなかった
    #[test]
    fn 破損の申告は壊れた中身ごとに1回() {
        let seen = UnreadableSeen::new();
        let path = std::path::Path::new("/tmp/tako-1819/settings.json");
        assert!(seen.first_sighting(path, "A"), "1 回目は申告する");
        assert!(
            !seen.first_sighting(path, "A"),
            "同じ中身を読み直しただけなら申告しない（load は多くの経路から呼ばれる）"
        );
        assert!(
            seen.first_sighting(path, "B"),
            "別の中身で壊れたら 2 回目も申告する"
        );
        seen.forget(path);
        assert!(
            seen.first_sighting(path, "B"),
            "直ってから同じ中身でまた壊れたら、それも申告する"
        );
        seen.forget(std::path::Path::new("/tmp/tako-1819/other.json"));
        assert!(
            !seen.first_sighting(path, "B"),
            "別のファイルが読めても忘れない"
        );
    }

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "tako-settings-test-{}-{name}/settings.json",
            std::process::id()
        ))
    }

    /// #1994: `resources` 節の無い旧ファイルは既定（機に合わせた上限）で読め、既定のままなら書き出さない
    #[test]
    fn 順番待ちの上限の節は無くても読める() {
        let old: Settings = serde_json::from_str(r#"{"auto_rename": false}"#).unwrap();
        assert_eq!(old.resources, tako_core::queue::LimitSettings::default());
        let json = serde_json::to_value(&old).unwrap();
        assert!(
            json.get("resources").is_none(),
            "既定のままなら節を書かない: {json}"
        );
        let set: Settings =
            serde_json::from_str(r#"{"resources": {"max_jobs": 2, "max_wait_min": 10}}"#).unwrap();
        assert_eq!(set.resources.max_jobs, Some(2));
        assert_eq!(set.resources.max_wait_min, Some(10));
        assert_eq!(set.resources.reserve_gb, None);
    }

    #[test]
    fn 書き出しと読み戻しが往復する() {
        let path = temp_path("roundtrip");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
        let settings = Settings {
            auto_rename: false,
            port_detect: false,
            ssh_auto_folders: false,
            autosuggest: false,
            autosuggest_hint: false,
            autosuggest_tab: false,
            preview_live_reload: false,
            lsp_format_on_save: true,
            lsp_init_options: std::collections::BTreeMap::new(),
            editor_auto_close: false,
            claude_mod: false,
            limit_resume_all: true,
            network_resume: false,
            resources: tako_core::queue::LimitSettings {
                max_jobs: Some(2),
                reserve_gb: Some(4.5),
                ..Default::default()
            },
            preview_cache_max_mb: 768,
            tmux_persist: false,
            sleep_guard_mode: crate::sleep_guard::SleepGuardMode::On,
            sleep_guard_power: crate::sleep_guard::PowerCondition::Always,
            lid_sleep_mode: crate::sleep_guard::LidSleepMode::WhileAgentsRunning,
            lid_sleep_power: crate::sleep_guard::PowerCondition::Always,
            lid_battery_floor: 35,
            pane_logs: false,
            pane_log_max_mb: 10,
            pane_log_total_max_mb: 300,
            scrollback_lines: 2_000,
            unfocused_redraw_fps: 12,
            mouse_click_forward: false,
            paste_guard: false,
            paste_guard_policy: tako_core::paste_guard::Policy {
                mode: tako_core::paste_guard::Mode::Warn,
                allow: vec![tako_core::paste_guard::AllowEntry {
                    fingerprint: "0".repeat(64),
                    rule: "google_api_key".into(),
                    masked: "AIza…x0".into(),
                }],
                disabled_rules: vec!["high_entropy".into()],
            },
            theme: "light".into(),
            ui_mode: "gui".into(),
            sidebar_width: 300,
            show_hidden_files: true,
            telemetry: true,
            welcome_dismissed: true,
            welcome_onboarding: true,
            welcome_guided: true,
            update_card_dismissed: Some("stable:9.9.9".into()),
            limit_service: "codex".into(),
            language: "en".into(),
            runner_defaults: std::collections::BTreeMap::new(),
            theme_colors: std::collections::BTreeMap::new(),
            theme_presets: std::collections::BTreeMap::new(),
            font_family: None,
            font_size: None,
        };
        save_to(&path, &settings).unwrap();
        assert_eq!(load_from(&path), Some(settings));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn 不在や破損は既定値になる() {
        assert_eq!(load_from(&temp_path("missing")), None);
        assert!(Settings::default().auto_rename);
        // 空オブジェクトでも既定が立つ（後方互換）
        let parsed: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(parsed.language, "system");
        // #818: 旧ファイル（キー無し）はそのまま読めて既定 10,000 が使われる
        assert_eq!(
            parsed.scrollback_lines,
            tako_core::scrollback::DEFAULT_LINES
        );
        assert_eq!(
            parsed.resolved_scrollback_lines(),
            tako_core::scrollback::DEFAULT_LINES
        );
        // #1979: 旧ファイル（キー無し）はそのまま読めて既定 30 fps（移行 Step 不要の根拠）
        assert_eq!(
            parsed.resolved_unfocused_redraw_fps(),
            tako_core::redraw_limit::DEFAULT_UNFOCUSED_FPS
        );
        // #1961: クリックの転送は既定 ON（旧ファイル = キー無しでも true = 移行 Step 不要。
        // 指紋テストの更新理由がこれ）
        assert!(parsed.mouse_click_forward);
        assert!(Settings::default().mouse_click_forward);
        // #2046: 貼り付けの確認は既定 ON。項目の無い旧ファイル（= 既存の利用者全員）も ON で読む
        // （serde の default。指紋テストの更新理由がこれ・移行 Step は要らない）
        assert!(parsed.paste_guard);
        assert!(Settings::default().paste_guard);
        // 古い版が書いた実ファイルの形（項目が並んでいて paste_guard だけが無い）でも ON
        let old: Settings = serde_json::from_str(
            r#"{"auto_rename":false,"mouse_click_forward":false,"theme":"light"}"#,
        )
        .unwrap();
        assert!(old.paste_guard);
        // 明示した off は off のまま
        let off: Settings = serde_json::from_str(r#"{"paste_guard":false}"#).unwrap();
        assert!(!off.paste_guard);
        // #2050: 段・許可リスト・無効にした規則の節は、無い旧ファイルでも既定（確認・許可なし・
        // 全規則）で読め、既定のままなら書き出さない（指紋テストの更新理由がこれ・移行 Step は要らない）
        assert!(parsed.paste_guard_policy.is_default());
        assert!(old.paste_guard_policy.is_default());
        assert!(!serde_json::to_string(&Settings::default())
            .unwrap()
            .contains("paste_guard_policy"));
        let warn: Settings =
            serde_json::from_str(r#"{"paste_guard_policy":{"mode":"warn"}}"#).unwrap();
        assert_eq!(
            warn.paste_guard_policy.mode,
            tako_core::paste_guard::Mode::Warn
        );
        // 手書きの 0 / 桁違いでも起動は成立する（0 = 書いていない扱い・上限超えは上限）
        let zero: Settings = serde_json::from_str(r#"{"unfocused_redraw_fps":0}"#).unwrap();
        assert_eq!(
            zero.resolved_unfocused_redraw_fps(),
            tako_core::redraw_limit::DEFAULT_UNFOCUSED_FPS
        );
        let huge: Settings = serde_json::from_str(r#"{"unfocused_redraw_fps":100000}"#).unwrap();
        assert_eq!(
            huge.resolved_unfocused_redraw_fps(),
            tako_core::redraw_limit::MAX_UNFOCUSED_FPS
        );
        assert_eq!(parsed.lang_setting(), tako_core::i18n::LangSetting::System);
        assert!(parsed.auto_rename);
        assert!(parsed.port_detect);
        // #976: SSH の自動フォルダ追加は既定 ON（旧ファイルにキーが無くても立つ =
        // 移行 Step 不要。指紋テストへ書く「serde default で読める」の根拠がここ）
        assert!(parsed.ssh_auto_folders);
        // #600: 入力予測は既定 ON（旧ファイル後方互換）
        assert!(parsed.autosuggest);
        // #614: 確定キーのヒントと Tab 確定も既定 ON（#600 時代のファイルでも立つ）
        assert!(parsed.autosuggest_hint);
        assert!(parsed.autosuggest_tab);
        // #550: 隠しファイルは既定で非表示（未知キーの後方互換も兼ねる）
        assert!(!parsed.show_hidden_files);
        assert!(parsed.preview_live_reload);
        // #1683: 保存時整形は既定 OFF（ユーザー確定。旧ファイル = キー無しでも false =
        // 移行 Step 不要。指紋テストの更新理由がこれ）
        assert!(!parsed.lsp_format_on_save);
        assert!(!Settings::default().lsp_format_on_save);
        // #1759: 括弧の自動閉じは既定 ON（旧ファイル = キー無しでも true = 移行 Step 不要。
        // 指紋テストの更新理由がこれ）
        assert!(parsed.editor_auto_close);
        assert!(Settings::default().editor_auto_close);
        // #1945: 自動復帰の全体の既定は OFF（旧ファイル = キー無しでも false =
        // 移行 Step 不要。指紋テストの更新理由がこれ）
        assert!(!parsed.limit_resume_all);
        assert!(!Settings::default().limit_resume_all);
        // #2112: ネット復帰の即時再開は既定 ON（旧ファイル = キー無しでも true = 移行 Step 不要。
        // 指紋テストの更新理由がこれ）。明示の false は false のまま読む
        assert!(parsed.network_resume);
        assert!(Settings::default().network_resume);
        let off: Settings = serde_json::from_str(r#"{"network_resume":false}"#).unwrap();
        assert!(!off.network_resume);
        // #1879: tako mod は既定 ON（旧ファイル = キー無しでも true = 移行 Step 不要。
        // 指紋テストの更新理由がこれ）
        assert!(parsed.claude_mod);
        assert!(Settings::default().claude_mod);
        assert_eq!(parsed.preview_cache_max_mb, 512);
        assert!(parsed.tmux_persist);
        assert_eq!(
            parsed.sleep_guard_mode,
            crate::sleep_guard::SleepGuardMode::WhileAgentsRunning
        );
        assert_eq!(
            parsed.sleep_guard_power,
            crate::sleep_guard::PowerCondition::AcOnly
        );
        // #1473: 蓋閉じ継続の電源条件と残量下限は、旧ファイル（キー無し）でも
        // 既定（ac-only / 20%）が立つ = 移行 Step 不要。指紋テストの更新理由がこれ
        assert_eq!(
            parsed.lid_sleep_power,
            crate::sleep_guard::PowerCondition::AcOnly
        );
        assert_eq!(
            parsed.lid_battery_floor,
            crate::sleep_guard::DEFAULT_LID_BATTERY_FLOOR
        );
        // ペインログ設定の既定（Issue #112。旧ファイル後方互換）
        assert!(parsed.pane_logs);
        assert_eq!(parsed.pane_log_max_mb, 5);
        assert_eq!(parsed.pane_log_total_max_mb, 200);
        let config = parsed.pane_log_config();
        assert!(config.enabled);
        assert_eq!(config.max_bytes_per_pane, 5 * 1024 * 1024);
        assert_eq!(config.max_total_bytes, 200 * 1024 * 1024);
        // テーマの既定はダーク（Issue #217。旧ファイル後方互換）
        assert_eq!(parsed.theme, "dark");
        assert_eq!(parsed.theme_mode(), tako_core::theme::ThemeMode::Dark);
        // サイドバー幅の既定（Issue #307。旧ファイル後方互換）
        assert_eq!(parsed.sidebar_width, 244);
        // テレメトリの既定は OFF（Issue #333。opt-in）
        assert!(!parsed.telemetry);
        // ウェルカムバナーの dismiss 記録の既定（Issue #549。旧ファイル後方互換）
        assert!(!parsed.welcome_dismissed);
        // 利用制限サービスの既定は claude（Issue #321。旧ファイル後方互換）
        assert_eq!(parsed.limit_service, "claude");
        assert_eq!(parsed.limit_service(), tako_core::LimitService::Claude);
        // UI 表示モードの既定は terminal（Issue #694。旧ファイル後方互換 =
        // この項目を持たない既存ユーザーの表示は従来どおり）
        assert_eq!(parsed.ui_mode, "terminal");
        assert_eq!(parsed.ui_mode(), tako_core::ui_mode::UiMode::Terminal);
    }

    #[test]
    fn ui_modeが不明値でterminalへフォールバックする() {
        let gui = Settings {
            ui_mode: "gui".into(),
            ..Settings::default()
        };
        assert_eq!(gui.ui_mode(), tako_core::ui_mode::UiMode::Gui);
        let unknown = Settings {
            ui_mode: "simple".into(),
            ..Settings::default()
        };
        assert_eq!(unknown.ui_mode(), tako_core::ui_mode::UiMode::Terminal);
    }

    #[test]
    fn theme_modeが不明値でダークへフォールバックする() {
        let light = Settings {
            theme: "light".into(),
            ..Settings::default()
        };
        assert_eq!(light.theme_mode(), tako_core::theme::ThemeMode::Light);
        let unknown = Settings {
            theme: "solarized".into(),
            ..Settings::default()
        };
        assert_eq!(unknown.theme_mode(), tako_core::theme::ThemeMode::Dark);
    }

    #[test]
    fn 新フィールドの後方互換() {
        let parsed: Settings = serde_json::from_str("{}").unwrap();
        assert!(parsed.theme_colors.is_empty());
        assert!(parsed.theme_presets.is_empty());
        assert!(parsed.font_family.is_none());
        assert!(parsed.font_size.is_none());
    }

    #[test]
    fn resolve_themeはビルトインを返す() {
        let s = Settings::default();
        let (theme, warnings) = s.resolve_theme();
        assert!(warnings.is_empty());
        assert_eq!(theme.mode, tako_core::theme::ThemeMode::Dark);
        assert_eq!(theme.accent, tako_core::theme::Rgb::from_hex(0x89b4fa));
    }

    #[test]
    fn resolve_themeは色上書きを適用する() {
        let mut s = Settings::default();
        let mut dark = std::collections::BTreeMap::new();
        dark.insert("accent".into(), "#ff0000".into());
        s.theme_colors.insert("dark".into(), dark);
        let (theme, warnings) = s.resolve_theme();
        assert!(warnings.is_empty());
        assert_eq!(theme.accent, tako_core::theme::Rgb::new(255, 0, 0));
    }

    #[test]
    fn resolve_themeはプリセットを解決する() {
        let mut s = Settings::default();
        let mut colors = std::collections::BTreeMap::new();
        colors.insert("accent".into(), "#00ced1".into());
        s.theme_presets.insert(
            "ocean".into(),
            ThemePreset {
                base: "dark".into(),
                colors,
            },
        );
        s.theme = "ocean".into();
        let (theme, warnings) = s.resolve_theme();
        assert!(warnings.is_empty());
        assert_eq!(theme.accent, tako_core::theme::Rgb::new(0x00, 0xce, 0xd1));
        assert_eq!(theme.mode, tako_core::theme::ThemeMode::Dark);
    }

    /// #1756: 読めない色が保存済みの settings.json も、そのまま読めて起動できる
    /// （その色だけ既定に残して警告で返す。以前は非 ASCII の値で起動のたびに落ちた）。
    /// 読み方は変えていないので、移行は要らない（#916）
    #[test]
    fn issue1756_読めない色が保存済みでもテーマを解決できる() {
        let json = r##"{
            "theme": "dark",
            "theme_colors": { "dark": { "accent": "#赤色", "green": "#00ff00" } },
            "theme_presets": { "ocean": { "base": "dark", "colors": { "accent": "#１２３４５６" } } }
        }"##;
        let mut s: Settings = serde_json::from_str(json).expect("旧ファイルがそのまま読める");
        let base = tako_core::theme::Theme::default_dark();
        let (theme, warnings) = s.resolve_theme();
        assert_eq!(theme.accent, base.accent, "読めない値は既定のまま");
        assert_eq!(theme.green, tako_core::theme::Rgb::new(0, 255, 0));
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].starts_with("accent: "), "{warnings:?}");
        // プリセット側に残った値も同じ
        s.theme = "ocean".into();
        let (theme, warnings) = s.resolve_theme();
        assert_eq!(theme.accent, base.accent);
        assert_eq!(warnings.len(), 1, "{warnings:?}");
    }

    /// dark の色上書きだけを持つ設定（#1763 のテスト用）
    fn dark_overrides(pairs: &[(&str, &str)]) -> Settings {
        let mut s = Settings::default();
        s.theme_colors.insert(
            "dark".into(),
            pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        );
        s
    }

    /// 帳簿へ 1 回の読み直しぶんの警告を渡し、出す行を返す
    fn reload_lines(log: &mut ThemeWarningLog, s: &Settings) -> Vec<String> {
        log.record(s.resolve_theme().1)
    }

    /// #1763: 行の頭は #1756 の起動時の記録と同じ文面のまま（persist.log を
    /// 「テーマの色上書き」で引く人・スクリプトの当てを変えない）
    #[test]
    fn issue1763_無視の行は起動時の記録と同じ文面() {
        assert_eq!(THEME_WARNING_IGNORED, "テーマの色上書きを無視: ");
        assert!(THEME_WARNING_RESOLVED.starts_with("テーマの色上書き"));
        let s = dark_overrides(&[("accent", "#赤色"), ("green", "#00ff00")]);
        let (_, warnings) = s.resolve_theme();
        let mut log = ThemeWarningLog::default();
        assert_eq!(
            reload_lines(&mut log, &s),
            vec![format!("テーマの色上書きを無視: {}", warnings[0])],
            "起動時（帳簿が空）の行は #1756 と同じ `無視: <キー>: <理由>`"
        );
    }

    /// #1820: `current`（`tako theme` の応答の `warnings`）は、persist.log へ「無視」として
    /// 出して「解消」でまだ打ち消していない行の本体と常に同じ
    #[test]
    fn issue1820_currentはpersist_logの未解消の行と同じ() {
        let replay = |lines: Vec<String>, live: &mut Vec<String>| {
            for line in lines {
                if let Some(w) = line.strip_prefix(THEME_WARNING_IGNORED) {
                    live.push(w.to_string());
                } else if let Some(w) = line.strip_prefix(THEME_WARNING_RESOLVED) {
                    live.retain(|x| x != w);
                }
            }
        };
        let mut log = ThemeWarningLog::default();
        let mut live: Vec<String> = Vec::new();
        assert!(log.current().is_empty(), "読み直す前は空");
        for colors in [
            &[("accent", "#赤色"), ("red", "#12345")][..],
            &[("accent", "#赤色"), ("red", "#12345"), ("blue", "#ｇ00000")],
            &[("accent", "#ff8800"), ("blue", "#ｇ00000")],
            &[("accent", "#ff8800")],
        ] {
            let s = dark_overrides(colors);
            replay(reload_lines(&mut log, &s), &mut live);
            let mut current = log.current().to_vec();
            current.sort();
            live.sort();
            assert_eq!(current, live, "{colors:?}");
            assert_eq!(log.current(), s.resolve_theme().1.as_slice(), "{colors:?}");
        }
        assert!(log.current().is_empty(), "直し終えたら空");
    }

    /// #1763: 同じ内容のまま何度読み直しても行を積まない
    #[test]
    fn issue1763_同じ警告が続く読み直しでは何も出さない() {
        let s = dark_overrides(&[("accent", "#赤色"), ("red", "#12345")]);
        let mut log = ThemeWarningLog::default();
        assert_eq!(reload_lines(&mut log, &s).len(), 2, "起動時は 2 件とも出す");
        for i in 0..100 {
            assert!(
                reload_lines(&mut log, &s).is_empty(),
                "{i} 回目の読み直しで同じ警告を積んだ"
            );
        }
        // 警告の無い設定も、何度読み直しても何も出さない
        let clean = dark_overrides(&[("accent", "#ff0000")]);
        let mut log = ThemeWarningLog::default();
        for _ in 0..3 {
            assert!(reload_lines(&mut log, &clean).is_empty());
        }
    }

    /// #1763: 実行中に足した読めない色は、起動時と同じ形式で増えたぶんだけ出す
    #[test]
    fn issue1763_増えた警告だけを起動時と同じ形式で出す() {
        let mut log = ThemeWarningLog::default();
        reload_lines(&mut log, &dark_overrides(&[("accent", "#赤色")]));
        let s = dark_overrides(&[("accent", "#赤色"), ("red", "#12345")]);
        let lines = reload_lines(&mut log, &s);
        assert_eq!(lines.len(), 1, "{lines:?}");
        let red = s
            .resolve_theme()
            .1
            .into_iter()
            .find(|w| w.starts_with("red: "))
            .expect("red の警告");
        assert_eq!(lines[0], format!("{THEME_WARNING_IGNORED}{red}"));
    }

    /// #1763: 直した・テーマを切り替えた・別の読めない値へ変えた、のどれでも
    /// 前回の警告が消えたことを名指す（最後に出た行が今の状態を表す）
    #[test]
    fn issue1763_消えた警告は解消として名指す() {
        let bad = dark_overrides(&[("accent", "#赤色"), ("red", "#12345")]);
        let bad_warnings = bad.resolve_theme().1;
        // 直した
        let mut log = ThemeWarningLog::default();
        reload_lines(&mut log, &bad);
        let fixed = dark_overrides(&[("accent", "#ff8800"), ("red", "#ff0000")]);
        let lines = reload_lines(&mut log, &fixed);
        let want: Vec<String> = bad_warnings
            .iter()
            .map(|w| format!("{THEME_WARNING_RESOLVED}{w}"))
            .collect();
        assert_eq!(lines, want);
        assert!(reload_lines(&mut log, &fixed).is_empty(), "解消も積まない");

        // ライトへ切り替えた = dark の上書きを読まなくなった
        let mut log = ThemeWarningLog::default();
        reload_lines(&mut log, &bad);
        let mut light = bad.clone();
        light.theme = "light".into();
        assert_eq!(reload_lines(&mut log, &light), want);
        // ダークへ戻すと、また起動時と同じ形式で出る
        let back = reload_lines(&mut log, &bad);
        assert_eq!(back.len(), 2, "{back:?}");
        assert!(back.iter().all(|l| l.starts_with(THEME_WARNING_IGNORED)));

        // 同じ色を別の読めない値へ変えた: 解消が先・無視が後（最後の行が今の値）
        let mut log = ThemeWarningLog::default();
        reload_lines(&mut log, &dark_overrides(&[("accent", "#赤色")]));
        let lines = reload_lines(&mut log, &dark_overrides(&[("accent", "#abc")]));
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[0].starts_with(THEME_WARNING_RESOLVED) && lines[0].contains("#赤色"));
        assert!(lines[1].starts_with(THEME_WARNING_IGNORED) && lines[1].contains("#abc"));
    }

    #[test]
    fn resolve_themeはフォント設定を適用する() {
        let s = Settings {
            font_family: Some("Monaco".into()),
            font_size: Some(16.0),
            ..Settings::default()
        };
        let (theme, _) = s.resolve_theme();
        assert_eq!(theme.font_family, "Monaco");
        assert!((theme.font_size - 16.0).abs() < f32::EPSILON);
        assert!((theme.line_height - 16.0 * 17.0 / 13.0).abs() < 0.01);
    }

    // ------------------------------------------- #3046 共通の書き手と錠

    use crate::config_io::agent_config_testing::{assert_sandboxed, Rendezvous, WriterLock};
    use crate::config_io::DataFileWrite;
    use std::path::Path;
    use std::time::Duration;
    use tako_core::test_residue::ScratchDir;

    /// 書き手 A の中身（大きい = 書き終わる時刻と中身の長さを B とずらす）
    fn big_settings() -> Settings {
        let mut s = Settings::default();
        for i in 0..2000 {
            s.runner_defaults.insert(format!("ext{i}"), "x".repeat(32));
        }
        s
    }

    /// 書き手 B の中身（小さい）
    fn small_settings() -> Settings {
        Settings {
            theme: "light".into(),
            ..Settings::default()
        }
    }

    /// 書き手の一時ファイル（修正後の `.tmp.<pid>.<連番>` / 修正前の `settings.json.tmp`）が残っていないこと
    fn assert_no_data_tmp(dir: &Path) {
        let left: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains(".tmp"))
            .collect();
        assert!(left.is_empty(), "一時ファイルが残った: {left:?}");
    }

    /// 2 本の丸ごとの保存を重ねる: A が一時ファイルを書き終えた後・置き換える前（窓）に、B が保存を
    /// 終える。重なり方を決めて作るので、修正前の腕の壊れ方は OS に依らない（B の rename が固定の tmp を
    /// 持ち去り、A の rename が「ファイルが無い」で断られる）
    fn overlapping_saves(path: &Path, legacy: bool) -> (io::Result<()>, io::Result<()>) {
        let b_result = std::sync::Mutex::new(None);
        let (a, b) = (big_settings(), small_settings());
        let other = || {
            let w = DataFileWrite {
                legacy,
                ..DataFileWrite::default()
            };
            *b_result.lock().unwrap() = Some(save_to_with(path, &b, &w));
        };
        let w = DataFileWrite {
            legacy,
            delay: None,
            hook: Some(&other),
        };
        let a_result = save_to_with(path, &a, &w);
        let b_result = b_result.into_inner().unwrap().expect("窓で B が走った");
        (a_result, b_result)
    }

    /// 受け入れ条件 1（2 本の書き手が違う中身で同時に保存する）: 両方が成功し、どちらかの完全な中身が残る。
    /// 腕は env（`TAKO_3046_LEGACY=1` で修正前 = 片方の rename が「ファイルが無い」で断られてここが落ちる）
    #[test]
    fn issue3046_重なった2本の保存はどちらかの完全な中身が残る() {
        let dir = ScratchDir::new("issue3046-overlap");
        let path = dir.join("settings.json");
        assert_sandboxed(&path);
        save_to(&path, &Settings::default()).unwrap();
        let (a, b) = overlapping_saves(&path, DataFileWrite::from_env().legacy);
        assert!(
            a.is_ok() && b.is_ok(),
            "重なった保存の片方が断られた（固定の tmp を奪い合って rename が ENOENT）: A={a:?} B={b:?}"
        );
        let now = std::fs::read_to_string(&path).unwrap();
        let whole = |s: &Settings| serde_json::to_string_pretty(s).unwrap();
        assert!(
            now == whole(&big_settings()) || now == whole(&small_settings()),
            "どちらの完全な中身でもない settings.json が残った（{} バイト）",
            now.len()
        );
        assert!(load_from(&path).is_some(), "残った中身が読めない");
        assert_no_data_tmp(&dir);
    }

    /// 番犬自身の検査: 修正前の腕は同じ重なり方で必ず片方を断る（= 上の検査の窓が本物）。
    /// 断られるのは先に tmp を書いた A（B の rename が固定の tmp を持ち去った後に rename する）
    #[test]
    fn issue3046_修正前の腕は重なった保存の片方を断る() {
        let dir = ScratchDir::new("issue3046-overlap-legacy");
        let path = dir.join("settings.json");
        assert_sandboxed(&path);
        save_to(&path, &Settings::default()).unwrap();
        let (a, b) = overlapping_saves(&path, true);
        assert!(b.is_ok(), "B は通る: {b:?}");
        let err = a.expect_err("修正前の腕なのに A の rename が通った（注入の窓が効いていない）");
        // ENOENT（unix）/ ERROR_FILE_NOT_FOUND（Windows）はどちらも 2
        assert!(err.to_string().contains("os error 2"), "{err}");
        // 残るのは B の中身 = A の保存は黙って消えた
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            serde_json::to_string_pretty(&small_settings()).unwrap()
        );
    }

    /// 2 本の read-modify-write を窓（読んで一時ファイルを書いた後・置き換える前）で出会わせる。
    /// A は表示言語を、B はサイドバーの幅を変える。修正後は錠で直列になるので、先の 1 本は相手が錠で
    /// 待たされたのを見てから置き換え、後の 1 本はその中身を読み直してから自分の欄を変える
    fn concurrent_mutates(path: &Path, legacy: bool) -> Vec<io::Result<Result<(), ()>>> {
        let meet = Rendezvous::new(path, WriterLock::DataFile, legacy);
        let hook = || meet.meet();
        type Edit = fn(&mut Settings);
        let edits: [Edit; 2] = [
            |s| s.language = "en".into(),
            |s| s.sidebar_width = LOST_UPDATE_WIDTH,
        ];
        std::thread::scope(|scope| {
            let handles: Vec<_> = edits
                .iter()
                .map(|edit| {
                    let hook = &hook;
                    scope.spawn(move || {
                        let w = DataFileWrite {
                            legacy,
                            delay: None,
                            hook: Some(hook),
                        };
                        try_mutate_at_with(path, &w, |s| {
                            edit(s);
                            Ok::<(), ()>(())
                        })
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        })
    }

    /// lost update の検査で B が書く幅（既定と違う値）
    const LOST_UPDATE_WIDTH: u32 = 333;

    /// A の欄と B の欄が両方残っているか
    fn both_fields_kept(path: &Path) -> bool {
        load_from(path).is_some_and(|s| s.language == "en" && s.sidebar_width == LOST_UPDATE_WIDTH)
    }

    /// 受け入れ条件 1（lost update）: A が欄 a を、B が欄 b を、それぞれ読む → 変える → 書くで重ねても、
    /// 両方が残る。腕は env（`TAKO_3046_LEGACY=1` で修正前 = 片方の欄が消えてここが落ちる）
    #[test]
    fn issue3046_重ねて読み変え書いても両方の変更が残る() {
        let dir = ScratchDir::new("issue3046-lost-update");
        let path = dir.join("settings.json");
        assert_sandboxed(&path);
        save_to(&path, &Settings::default()).unwrap();
        assert_ne!(Settings::default().sidebar_width, LOST_UPDATE_WIDTH);
        assert_ne!(Settings::default().language, "en");
        let results = concurrent_mutates(&path, DataFileWrite::from_env().legacy);
        assert!(
            results.iter().all(|r| matches!(r, Ok(Ok(())))),
            "重ねた読み変え書きの片方が断られた: {results:?}"
        );
        assert!(
            both_fields_kept(&path),
            "重ねた読み変え書きで片方の欄が消えた（lost update）: {:?}",
            load_from(&path).map(|s| (s.language, s.sidebar_width))
        );
        assert_no_data_tmp(&dir);
    }

    /// 番犬自身の検査: 修正前の腕は同じ重ね方で片方の欄を消す
    #[test]
    fn issue3046_修正前の腕は重ねた読み変え書きで片方を消す() {
        let dir = ScratchDir::new("issue3046-lost-update-legacy");
        let path = dir.join("settings.json");
        assert_sandboxed(&path);
        save_to(&path, &Settings::default()).unwrap();
        let results = concurrent_mutates(&path, true);
        assert!(
            !both_fields_kept(&path),
            "修正前の腕なのに両方の欄が残った（注入の窓が効いていない）: {results:?}"
        );
    }

    /// 読み変え書きの口は、閉包が断ったら書かない（ファイルに触らない）
    #[test]
    fn issue3046_断った読み変え書きはファイルに触らない() {
        let dir = ScratchDir::new("issue3046-refused");
        let path = dir.join("settings.json");
        assert_sandboxed(&path);
        std::fs::write(&path, "{\"theme\": \"light\"}").unwrap();
        let w = DataFileWrite::default();
        let got = try_mutate_at_with(&path, &w, |s| {
            s.theme = "dark".into();
            Err::<(), _>("断る")
        })
        .unwrap();
        assert_eq!(got, Err("断る"));
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "{\"theme\": \"light\"}",
            "断ったのに書いた（手で書いた形も変えない）"
        );
    }

    /// 壊れた settings.json を読み変え書きの口で読んでも、修正前の `load()` と同じく退避してから既定値で始める
    /// （書き戻しが壊れた中身を消さない = #916 / #1819 の保全が錠の内側でも効く）
    #[test]
    fn issue3046_壊れた設定は読み変え書きでも退避されてから既定値になる() {
        let dir = ScratchDir::new("issue3046-broken");
        let path = dir.join("settings.json");
        assert_sandboxed(&path);
        std::fs::write(&path, "{ \"theme\": ").unwrap();
        let w = DataFileWrite::default();
        try_mutate_at_with(&path, &w, |s| {
            s.telemetry = false;
            Ok::<(), ()>(())
        })
        .unwrap()
        .unwrap();
        let quarantine = tako_core::migration::quarantine_path(&path);
        assert_eq!(
            std::fs::read_to_string(&quarantine).expect("退避が読める"),
            "{ \"theme\": ",
            "元の内容が残る"
        );
        let now = load_from(&path).expect("書き戻した後は読める");
        assert!(!now.telemetry);
        assert_eq!(now.theme, Settings::default().theme, "ほかの欄は既定値");
    }

    // ---- プロセスをまたぐ確かめ（受け入れ条件 2）: このテストバイナリを子として 2 本起こす

    /// 子の目印（値は書き換える settings.json のパス。無ければ子の本文は走らない）
    const CHILD_PATH_ENV: &str = "TAKO_3046_CHILD_PATH";
    /// 子が書き換える欄（`language` / `sidebar`）
    const CHILD_FIELD_ENV: &str = "TAKO_3046_CHILD_FIELD";
    /// 子が窓に入ったら作る印のファイル（A だけ）
    const CHILD_MARK_ENV: &str = "TAKO_3046_CHILD_MARK";
    /// 子のテスト名（`--exact` で名指しするので、改名したらここも直す）
    const CHILD_TEST: &str = "settings::tests::issue3046_子プロセス_設定を1欄書き換える";
    /// A が窓（錠を持ったまま）で止まる時間。B の錠の待ち（`DATA_FILE_LOCK_WAIT`）より短くする
    const CHILD_WINDOW: Duration = Duration::from_millis(1000);

    /// 子の本文: 設定を 1 欄書き換える。A は窓で印を作ってから止まる（その間に親が B を起こす）。
    /// 結果は標準出力の 1 行で親へ渡す（断られても子は通す = 判定は親）
    #[test]
    fn issue3046_子プロセス_設定を1欄書き換える() {
        let Some(path) = std::env::var_os(CHILD_PATH_ENV) else {
            return;
        };
        let path = std::path::PathBuf::from(path);
        let field = std::env::var(CHILD_FIELD_ENV).unwrap_or_default();
        let mark = std::env::var_os(CHILD_MARK_ENV).map(std::path::PathBuf::from);
        let window = || {
            if let Some(mark) = &mark {
                std::fs::write(mark, "in-window").unwrap();
                std::thread::sleep(CHILD_WINDOW);
            }
        };
        let w = DataFileWrite {
            hook: Some(&window),
            ..DataFileWrite::from_env()
        };
        let result = try_mutate_at_with(&path, &w, |s| {
            match field.as_str() {
                "language" => s.language = "en".into(),
                _ => s.sidebar_width = LOST_UPDATE_WIDTH,
            }
            Ok::<(), ()>(())
        });
        println!("TAKO3046_CHILD_RESULT={}", matches!(result, Ok(Ok(()))));
    }

    /// 子を起こす（親の `TAKO_3046_LEGACY` をそのまま渡す = A/B の腕は親の env で決まる）
    fn spawn_child(path: &Path, field: &str, mark: Option<&Path>) -> std::process::Child {
        let exe = std::env::current_exe().expect("テストバイナリのパス");
        let mut cmd = std::process::Command::new(exe);
        tako_core::platform::process::no_console_window(&mut cmd);
        cmd.args([CHILD_TEST, "--exact", "--nocapture", "--test-threads=1"])
            .env(CHILD_PATH_ENV, path)
            .env(CHILD_FIELD_ENV, field)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        if let Some(mark) = mark {
            cmd.env(CHILD_MARK_ENV, mark);
        }
        cmd.spawn().expect("子のテストを起こせる")
    }

    /// 子の結果（子のテストが通り、書き換えが通ったか）
    fn child_result(child: std::process::Child) -> (bool, String) {
        let out = child.wait_with_output().expect("子を待てる");
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        let ran = out.status.success() && stdout.contains("test result: ok. 1 passed");
        assert!(ran, "子のテストが走っていない:\n{stdout}");
        (stdout.contains("TAKO3046_CHILD_RESULT=true"), stdout)
    }

    /// 受け入れ条件 2: 別のプロセスの 2 本（A は窓で錠を持ったまま止まる・B はその間に起こす）が同じ
    /// settings.json を書き換えても、両方の変更が残る。腕は env（`TAKO_3046_LEGACY=1` で修正前 = B が A の
    /// 読みと書きの間に割り込み、A の rename が断られて表示言語の変更が消える）
    #[test]
    fn issue3046_2つのプロセスが同時に書き換えても両方の変更が残る() {
        if std::env::var_os(CHILD_PATH_ENV).is_some() {
            return;
        }
        let dir = ScratchDir::new("issue3046-two-procs");
        let path = dir.join("settings.json");
        let mark = dir.join("a-in-window");
        assert_sandboxed(&path);
        save_to(&path, &Settings::default()).unwrap();
        let a = spawn_child(&path, "language", Some(&mark));
        // A が窓に入るまで待つ（印のファイルで知る）。来なければ A の出力を添えて落とす
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while !mark.exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(mark.exists(), "A が窓に入らない");
        let b = spawn_child(&path, "sidebar", None);
        let (a_ok, a_out) = child_result(a);
        let (b_ok, b_out) = child_result(b);
        assert!(
            a_ok && b_ok,
            "片方のプロセスの書き換えが断られた: A={a_ok} B={b_ok}\n{a_out}\n{b_out}"
        );
        assert!(
            both_fields_kept(&path),
            "2 つのプロセスの書き換えで片方の欄が消えた（lost update）: {:?}",
            load_from(&path).map(|s| (s.language, s.sidebar_width))
        );
    }
}
