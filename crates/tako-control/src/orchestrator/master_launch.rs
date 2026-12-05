//! master 起動の「組み立てだけ」を切り出した層（Issue #1078 / エピック #1059 柱 1-D）
//!
//! ## なぜ切り出すのか
//!
//! `tako master` は **CLI 専用**（`tako-cli` の `CLI_ONLY`）で、呼び出し元ペインの
//! シェルへコマンドを流す形をとる。スマホ（リモート daemon）からは呼び出し元ペインが
//! 無いので同じ入口を使えない。一方で**組み立て**（プロファイルの検証 → system prompt →
//! 起動コマンド → role の語彙）はまったく同じでなければならない
//! （食い違うと「スマホから立てた master だけモデルが違う / prompt が付かない」になる。
//! #761 で実際に起きた事故がこれ）。
//!
//! そこで **組み立て = ここ / 流し込み = 呼び出し側**に分けた:
//!
//! | 呼び出し側 | ペインの用意 | 流し込み |
//! |---|---|---|
//! | `tako master`（CLI） | 呼び出し元ペイン or 新タブ | `Request::Send` |
//! | リモート daemon（#1078） | `Request::TabNew` で作ったタブの初期ペイン | `Request::Send` |
//! | 引き継ぎ（#193 / #917） | 退役 master のペインを分割 | `queue_command_flow` |
//!
//! ## タブ名はプロジェクト名（#2120）
//!
//! 起動でタブに付けるのは**管轄プロジェクトの名前を自動名として**（[`tab_naming`]）。
//! 以前は `master` / `master-<名前>` を手動名で付けていたため、master 自身の
//! `tako_rename_tab(source: "auto")` が全部弾かれてタブ名が役割名で固定された。
//! 汎用の master（管轄なし）はタブ名に触らず、採用（#1453）の時点でプロジェクト名になる。
//! 引き継ぎの後任は同じタブに立つのでタブ名に触らない（前任が付けた主題が残る）。
//! `tako solo` も同じ形で、作業フォルダのリポジトリ名を自動名で付ける（[`solo_tab_naming`]。#2127）
//!
//! ## role の語彙は 2 つある（#761）
//!
//! ペインに貼る表示用（`orchestrator-master[:<名前>]`）と、起動コマンドが注入する
//! `TAKO_ORCHESTRATOR_ROLE`（`master[:<名前>]`）。正本は `tako_core::handoff` の
//! `master_pane_role` / `master_role_env` で、ここもそれを通す
//! （CLI の `-<名前>` 起動と同じ形になる = `master_pane_role` の doc と #761 の記録が根拠）。
//!
//! ## 読めない default.yaml でも立てるが、黙らない（#2227）
//!
//! プロファイルの読み込みは [`load_profile_typed`] の 1 実装（CLI / スマホ / 返答の配送が通る）。
//! `default` が読めないときは**組み込み既定で立てる**（#916 の「退避して既定値で動き、
//! 知らせる」と同じ方針。止めると YAML を直せない利用者が master を立てられず、
//! スマホ・返答の配送からの起動も失敗する）。その代わり、個人ルール・モデルが効いていない
//! ことを CLI の `警告:` 行（スマホの起動は応答の `warnings` = PWA の起動結果の画面）・
//! persist.log・master 本人の system prompt（[`with_startup_warning`]）へ出す。CLI の行は
//! claude の全画面 TUI に隠れうるので、どの経路でも利用者へ確実に届くのは master の最初の返答。
//! `-<key>` の専用プロファイルが #1825 で作られていないときは、理由と直し方を足して止める。
//!
//! 引き継ぎの後任（[`load_successor_profile`]）と `tako solo`（[`load_solo`]）も同じ形で読む
//! （#2233）。表示・判定だけの経路は立てないので `orchestrator::load_for_display`（読むだけ・
//! 応答の `warnings` へ理由）を通す。
//!
//! worker の spawn とコンフリクト解消エージェントは呼び出し元 master のプロファイルで立てるので
//! [`load_caller_profile`]（同じ退避つきの読み方・止めずに警告）を、adopt の起動時プロファイル・
//! `orchestrator guide`・自動復帰の既定は `orchestrator::read_for_judgment`（読むだけ）を通す（#2256）

use std::path::{Path, PathBuf};

use tako_core::i18n::Lang;

use crate::orchestrator::{self, CallerLaunch, ConfigError, Profile, ProfileFallback};

/// master を立てるための組み立て結果。**ペインを作る前に全部揃う**
/// （組み立てで失敗したときに空のタブ / ペインを残さないため）
#[derive(Debug, Clone)]
pub struct MasterLaunchPlan {
    /// プロファイル名（`default` を含む）
    pub profile_name: String,
    /// 起動でタブへ付ける名前（#2120。`None` = 汎用 master なのでタブ名に触らない）
    pub tab_naming: Option<TabNaming>,
    /// ペインに貼る表示用 role（`orchestrator-master[:<名前>]`）
    pub pane_role: String,
    /// 起動コマンドへ注入される role（`master[:<名前>]`）
    pub role_env: String,
    /// ペインのシェルへ流すコマンド 1 行
    pub command: String,
    /// プロファイルが指定する起動フォルダ（未指定なら `None`）
    pub cwd: Option<PathBuf>,
    /// エージェント系統（claude / codex）
    pub agent: orchestrator::WorkerAgent,
    /// 表示用のモデル名（CLI 既定に任せる場合もラベルになる）
    pub model_label: String,
    /// effort
    pub effort: String,
    /// 利用上限後の自動復帰（#813）をこの master のペインへ配るか（#1140。既定 false）。
    /// **適用するのは role を貼る dispatch 側**（`Request::Title`）なので、ここは
    /// 「起動した時点でどうなったか」を応答へ載せるための値
    pub limit_resume: bool,
    /// プロファイルが Remote Control を opt-in しているか（#1068。既定 false）
    pub remote_control_opt_in: bool,
    /// Remote Control（#1068）の決定。**opt-in していても環境が不適格ならフラグは付かない**
    pub remote_control: crate::claude_remote::RemoteControlDecision,
    /// 立てるが利用者に必ず見せる理由（読めない default.yaml を組み込み既定で代えた等。#2227）
    pub warning: Option<String>,
}

impl MasterLaunchPlan {
    /// 応答 JSON（`POST /api/tabs/:id/master` と将来の 1:1 経路が共有する形）。
    /// **コマンド本文は入れない**（起動コマンドには env の並びが載るので、
    /// 応答をそのまま画面へ出す経路で見せる情報ではない）
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "profile": self.profile_name,
            // 起動で付ける名前（#2120）。実際のタブ名は呼び出し側が上書きして返す
            "tab_title": self.tab_naming.as_ref().map(|n| n.title.as_str()),
            "role": self.pane_role,
            "agent": self.agent.as_str(),
            "model": self.model_label,
            "effort": self.effort,
            "cwd": self.cwd.as_ref().map(|p| p.display().to_string()),
            "limit_resume": self.limit_resume,
            "remote_control": self.remote_control_json(),
            // 立てたが黙らせない理由（#2227。`projects add` の `warnings` と同じ形）
            "warnings": self.warning.iter().collect::<Vec<_>>(),
        })
    }

    /// Remote Control の見通し（#1078 の受け入れ条件 ②「opt-in していないプロファイルでは
    /// 公式リンクが出ず理由が出る」を**起動した時点で**返せるようにする）。
    ///
    /// 文言は #1077 の 1 実装（`ProfileHint` / `notes_for_kind`）を通すので、
    /// 一覧のカードに出る理由と同じ文になる
    pub fn remote_control_json(&self) -> serde_json::Value {
        let hint = crate::claude_remote_link::ProfileHint::Master(Some(&self.profile_name));
        let (state, guidance) = match (&self.remote_control.flag, &self.remote_control.blocked) {
            // フラグが付いた = 起動後に繋がる見込み。実際に繋がったかは
            // `remote_link.state` を見る（ここで connected と言わない）
            (Some(_), _) => ("enabled", None),
            (None, Some(blocked)) => (
                "ineligible",
                crate::claude_remote_link::RemoteLink::ineligible(blocked.kind(), None)
                    .guidance(hint),
            ),
            (None, None) => (
                "off",
                crate::claude_remote_link::RemoteLink::not_connected(None).guidance(hint),
            ),
        };
        serde_json::json!({
            "state": state,
            "opt_in": self.remote_control_opt_in,
            "reason": guidance.as_ref().map(|g| g.reason.clone()),
            "next_step": guidance.as_ref().map(|g| g.next_step.clone()),
            "enable_command": guidance.as_ref().and_then(|g| g.enable_command.clone()),
        })
    }
}

/// プロファイル名から master 起動の組み立てを行う。
///
/// **CLI の `tako master -<名前>` と同じ検証を同じ順で通す**:
/// プロファイル読み込み → env 検証（#500） → cwd 解決（#500 Part 5） →
/// projects 検証（#500 Part 7） → 系統解決 → **CLI の実在検査**（#983。
/// ペインを作る前に落とす） → system prompt の書き出し → 起動コマンド。
///
/// 断り・`warnings`・本人の system prompt の Detail は**呼び出した時点の表示言語**で組む（#2365。
/// CLI の `tako master` と同じ型の口 + `text_in(lang)`。persist.log は日本語）。表示言語は呼び出し側が
/// 初期化しておくこと（daemon は起動時に設定から決める = #1077。理由文が英語で凍る = #983 で踏んだ）
pub fn plan(profile_name: &str) -> Result<MasterLaunchPlan, String> {
    let lang = tako_core::i18n::lang();
    // 読み込みは CLI と同じ 1 実装（#2227。読めない default は立てるが warning を持つ）
    let LaunchProfile { profile, warning } = load_profile_in(profile_name, lang)?;
    // 応答の `warnings` と本人の system prompt の両方へ同じ言語で（persist.log は日本語で書き済み）
    let warning = warning.map(|w| w.text_in(lang));

    profile.validate_env_typed().map_err(|e| e.text_in(lang))?;
    let cwd = profile.resolve_cwd_typed().map_err(|e| e.text_in(lang))?;
    profile
        .validate_projects_typed()
        .map_err(|e| e.text_in(lang))?;

    let agent = profile
        .resolve_master_agent_typed()
        .map_err(|e| e.text_in(lang))?;
    // #983: 実行ファイルが無ければここで落とす（タブを作ってから
    // `command not found` を出すと、tako 側は成功と報告してしまう）
    orchestrator::agent_cli::preflight(agent).map_err(|e| e.message_in(lang))?;

    let prompt_content = with_startup_warning(
        profile.build_system_prompt(profile_name),
        warning.as_deref(),
    );
    let dir =
        orchestrator::config_dir().ok_or_else(|| crate::Reason::HomeDirUnknown.text_in(lang))?;
    let prompt_path = dir.join(format!("_system_prompt_{profile_name}.md"));
    if let Some(parent) = prompt_path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| crate::Reason::SystemPromptDirFailed(e.to_string()).text_in(lang))?;
    }
    std::fs::write(&prompt_path, &prompt_content)
        .map_err(|e| crate::Reason::SystemPromptWriteFailed(e.to_string()).text_in(lang))?;

    let role_env = tako_core::handoff::master_role_env(profile_name);
    let pane_role = tako_core::handoff::master_pane_role(profile_name);
    let tako_bin = crate::dispatch::resolve_tako_binary();
    // tako の MCP を起動の行で渡す（#2912。書けなければ付けず、設定 dir の登録に頼る）
    let mcp_config = crate::worker_mcp::ready_tako_launch_config(&tako_bin, "master");
    let command = orchestrator::build_master_cmd_typed(
        &role_env,
        &profile,
        &prompt_path,
        &tako_bin,
        mcp_config.as_deref(),
    )
    .map_err(|e| e.text_in(lang))?;
    let remote_control = orchestrator::master_remote_control_decision_typed(&profile)
        .map_err(|e| e.text_in(lang))?;

    Ok(MasterLaunchPlan {
        profile_name: profile_name.to_string(),
        tab_naming: tab_naming(profile_name, &profile),
        pane_role,
        role_env,
        command,
        cwd,
        agent,
        model_label: profile.master_model_label(),
        effort: profile.effort.clone(),
        limit_resume: orchestrator::resolve_master_limit_resume(&profile),
        remote_control_opt_in: profile.remote_control_enabled(),
        remote_control,
        warning,
    })
}

/// master の起動で使うプロファイル（[`load_profile_typed`] の結果。#2227）
#[derive(Debug, Clone)]
pub struct LaunchProfile {
    pub profile: Profile,
    /// 立てるが利用者に必ず見せる理由（`None` = 黙ってよい）。型で持ち、利用者へ見せる口
    /// （CLI の警告の行・応答の `warnings`・本人の system prompt）は表示言語、persist.log は
    /// 日本語で組む（#2365）
    pub warning: Option<ProfileFallback>,
}

/// #2227 の A/B。`TAKO_2227_LEGACY=1` で修正前（読めない default.yaml は黙って組み込み既定・
/// `-<key>` は直し方の無い「見つからない」）へ戻す
pub fn legacy_profile_load() -> bool {
    std::env::var_os("TAKO_2227_LEGACY").is_some_and(|v| !v.is_empty() && v != "0")
}

/// [`load_profile_typed`] の断りを `lang` で組む口（CLI の `tako master`・[`plan`]。#2365）
pub fn load_profile_in(name: &str, lang: Lang) -> Result<LaunchProfile, String> {
    load_profile_typed(name).map_err(|e| e.text_in(lang))
}

/// master の起動で使うプロファイルを読む（#2227）。**CLI の `tako master` と [`plan`]
/// （スマホの「+ master」・返答の配送）と引き継ぎの後任が同じ 1 実装を通る**。
///
/// - `default` が読めないときは**組み込み既定で立てる**が、理由を `warning` に載せて
///   persist.log へも 1 行残す（中身は `.unreadable.bak` へ退避・default.yaml には触らない）。
///   無いだけなら従来どおり黙って組み込み既定（ゼロコンフィグの初回）
/// - `-<key>` が無く、そのキーが登録済みで継承元の default.yaml を読めない
///   （#1825 で作っていない）ときは、「見つからない」に理由と直し方を足して止める
///
/// 断りは型で返す（#2365。CLI / [`plan`] は [`load_profile_in`] で表示言語に組み、引き継ぎの後任は
/// 止めずに既定で立てる理由 [`ProfileFallback::Successor`] へ包む）。「見つからない」に #1825 の理由
/// （[`orchestrator::missing_project_profile_reason`]）を足す形も型（[`ConfigError::ProjectProfileMissing`]）
/// で組むので、断りは呼び手の言語・persist.log は日本語
pub fn load_profile_typed(name: &str) -> Result<LaunchProfile, ConfigError> {
    if legacy_profile_load() {
        let profile = match Profile::load_typed(name) {
            Ok(p) => p,
            Err(_) if name == tako_core::handoff::DEFAULT_PROFILE => Profile::default(),
            Err(e) => return Err(e),
        };
        return Ok(LaunchProfile {
            profile,
            warning: None,
        });
    }
    if name == tako_core::handoff::DEFAULT_PROFILE {
        let loaded = load_default_at(
            orchestrator::ProfileKind::Master,
            &orchestrator::ProfileKind::Master.path_typed(name)?,
        );
        if let Some(w) = &loaded.warning {
            crate::diag::persist_log(&format!("[master] {name}: {}", w.text_in(Lang::Ja)));
        }
        return Ok(loaded);
    }
    match Profile::load_typed(name) {
        Ok(profile) => Ok(LaunchProfile {
            profile,
            warning: None,
        }),
        Err(e) => match orchestrator::missing_project_profile_reason(name) {
            Some(why) => {
                let refusal = ConfigError::ProjectProfileMissing {
                    not_found: Box::new(e),
                    why: Box::new(why),
                };
                crate::diag::persist_log(&format!(
                    "[master] {name}: {}",
                    refusal.text_in(Lang::Ja)
                ));
                Err(refusal)
            }
            None => Err(e),
        },
    }
}

/// 引き継ぎで立てる後任 master のプロファイルを読む（#2233）。
///
/// 読み込みは CLI / スマホ / 返答の配送と同じ [`load_profile_typed`]（読めない default は組み込み既定で
/// 立てて警告）。`load_profile_typed` が止める形（専用プロファイルが無い・読めない）でも、**引き継ぎは
/// 止めずに組み込み既定で後任を立てて警告する**: 引き継ぎは前任が ctx の上限に近いときの継続の
/// 仕組みで、止めると人の居ない時間帯に master そのものを失いうる（`tako master -<key>` は
/// 人が打つので止めて直させる、と役割が違う）。
///
/// 以前は `Profile::load(..).unwrap_or_default()` で、後任だけ個人ルールの抜けた master が
/// 黙って立っていた（実測）。`TAKO_2233_LEGACY=1` で修正前へ戻す。
///
/// 理由は型で持つ（#2365）: 前任への応答の `warnings` と後任の system prompt は表示言語、persist.log は日本語
pub fn load_successor_profile(name: &str) -> LaunchProfile {
    if orchestrator::legacy_silent_default_rest() {
        return LaunchProfile {
            profile: Profile::load(name).unwrap_or_default(),
            warning: None,
        };
    }
    match load_profile_typed(name) {
        Ok(loaded) => loaded,
        Err(e) => {
            // 前任と後任が読む文なので、どのプロファイルか・何が抜けるかまで言う
            // （パース失敗の文にはプロファイルの名前が無い）
            let w = ProfileFallback::Successor {
                name: name.to_string(),
                why: Box::new(e),
            };
            crate::diag::persist_log(&format!("[master] {name}: {}", w.text_in(Lang::Ja)));
            LaunchProfile {
                profile: Profile::default(),
                warning: Some(w),
            }
        }
    }
}

/// 呼び出し元 master のプロファイルで **master / solo 本人ではないエージェント**を立てる経路
/// （worker の spawn・コンフリクト解消エージェント）の読み込み（#2256）。`launching` は立てるもの
/// （理由文に入る。表示言語で組めるよう型で受ける = #2365）。
///
/// 読み方は default の起動・継承元と同じ 1 実装（[`orchestrator::profile_base_at`] = 無い =
/// 組み込み既定・空 = 設定なし・読めない = 中身を退避して理由）。読めなくても**止めずに**組み込み
/// 既定で立てる: master は人の居ない時間帯にも spawn するので、止めると作業ごと止まる（master 自身も
/// 同じ組み込み既定で立ち、起動時に警告している = #2227）。代わりに何が効かないかを warning に持つ。
///
/// **ここでは記録しない**: background の先取り（`dispatch::probe_needs`）が同じ解決を通るので、
/// persist.log と応答の `warnings` へ出すのは立てた dispatch だけにする。
/// 以前は `Profile::load(..).unwrap_or_default()` で黙っていた。`TAKO_2256_LEGACY=1` で修正前へ戻す
pub fn load_caller_profile(name: &str, launching: CallerLaunch) -> LaunchProfile {
    if orchestrator::legacy_silent_default_2256() {
        return LaunchProfile {
            profile: Profile::load(name).unwrap_or_default(),
            warning: None,
        };
    }
    let kind = orchestrator::ProfileKind::Master;
    // 名前が不正（修正前も `Profile::load` が断って既定だった）= 読むべきファイルが無い
    let Ok(path) = kind.path(name) else {
        return LaunchProfile {
            profile: kind.default_profile(),
            warning: None,
        };
    };
    match orchestrator::profile_base_at(kind, &path) {
        Ok(profile) => LaunchProfile {
            profile,
            warning: None,
        },
        Err(why) => LaunchProfile {
            profile: kind.default_profile(),
            warning: Some(ProfileFallback::CallerLaunch {
                why,
                name: name.to_string(),
                launching,
            }),
        },
    }
}

/// `tako solo` の起動で使うプロファイルを読む（#2233）。master の [`load_profile_typed`] と同じ形:
/// `default` が読めないときは solo の組み込み既定で立てるが warning を持ち（中身は退避・
/// default.yaml には触らない）、persist.log へ 1 行残す。無いだけなら黙る。
/// `-<名前>` が読めなければ従来どおり止める。`TAKO_2233_LEGACY=1` で修正前（黙って既定）へ戻す
pub fn load_solo(name: &str) -> Result<LaunchProfile, String> {
    load_solo_in(name, Lang::Ja)
}

/// [`load_solo`] の断りを表示言語で組む口（CLI の `tako solo`。#2365）
pub fn load_solo_in(name: &str, lang: Lang) -> Result<LaunchProfile, String> {
    if orchestrator::legacy_silent_default_rest() {
        let profile = match orchestrator::load_solo_profile_typed(name) {
            Ok(p) => p,
            Err(_) if name == tako_core::handoff::DEFAULT_PROFILE => {
                orchestrator::solo_default_profile()
            }
            Err(e) => return Err(e.text_in(lang)),
        };
        return Ok(LaunchProfile {
            profile,
            warning: None,
        });
    }
    if name == tako_core::handoff::DEFAULT_PROFILE {
        let loaded = load_default_at(
            orchestrator::ProfileKind::Solo,
            &orchestrator::ProfileKind::Solo
                .path_typed(name)
                .map_err(|e| e.text_in(lang))?,
        );
        if let Some(w) = &loaded.warning {
            crate::diag::persist_log(&format!("[solo] {name}: {}", w.text_in(Lang::Ja)));
        }
        return Ok(loaded);
    }
    orchestrator::load_solo_profile_typed(name)
        .map(|profile| LaunchProfile {
            profile,
            warning: None,
        })
        .map_err(|e| e.text_in(lang))
}

/// [`load_profile_typed`] / [`load_solo`] の `default` の本体（パス指定。テストは一時 dir で回す）。
///
/// 読み方は専用プロファイルの継承元と同じ 1 実装（[`orchestrator::profile_base_at`]。
/// 無い = 種別の組み込み既定・空 = 設定なし・読めない = 退避して `Err`）。`Err` を握りつぶさず
/// warning にする（文は [`ProfileFallback::DefaultLaunch`] の 1 か所）
pub fn load_default_at(kind: orchestrator::ProfileKind, path: &Path) -> LaunchProfile {
    match orchestrator::profile_base_at(kind, path) {
        Ok(profile) => LaunchProfile {
            profile,
            warning: None,
        },
        Err(why) => LaunchProfile {
            profile: kind.default_profile(),
            warning: Some(ProfileFallback::DefaultLaunch { why, kind }),
        },
    }
}

/// 起動時の警告を master / solo 本人の system prompt の末尾へも添える（#2227 / #2233）。
///
/// CLI の `警告:` 行は claude の全画面 TUI に隠れうる。本人が最初の返答で利用者へ
/// 伝えれば、どの起動経路（CLI / スマホ / 返答の配送 / 引き継ぎの後任）でも確実に届く。
/// 警告が無ければ不変
pub fn with_startup_warning(prompt: String, warning: Option<&str>) -> String {
    match warning {
        None => prompt,
        Some(w) => format!(
            "{prompt}\n\n## Startup warning from tako (#2227)\n\n\
             This session started on tako's built-in defaults because its profile could not be \
             read, so the user's personal rules (`prompt_blocks`) and model settings from it are \
             NOT in effect. Tell the user this in your first reply, quoting the detail below, \
             and do not guess the missing rules.\n\nDetail: {w}\n"
        ),
    }
}

/// ペインの表示名（`master` / `master-<名前>`）。CLI の `tako master -<名前>` と同じ形。
///
/// **タブ名には使わない**（#2120）。役割名でタブを固定すると、master が作業の主題で
/// 付け直せなくなる。タブ名は [`tab_naming`] が決める
pub fn pane_title_for(profile_name: &str) -> String {
    if profile_name.is_empty() || profile_name == "default" {
        "master".to_string()
    } else {
        format!("master-{profile_name}")
    }
}

/// 起動・採用でタブへ付ける名前（#2120）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabNaming {
    /// タブ名
    pub title: String,
    /// `Request::TabRename` の `source`。`Some("auto")` = 自動名（ユーザーの手動名は
    /// 上書きしない・master が後から付け直せる）。`None` = 手動名（#2120 前の A/B だけ）
    pub source: Option<String>,
}

impl TabNaming {
    /// 手動名か（`Request::TabNew` の `title` へ渡してよいのはこちらだけ。
    /// 明示タイトル付きの作成は手動名扱いになる）
    pub fn is_manual(&self) -> bool {
        self.source.is_none()
    }
}

/// master のタブの名前を決める（#2120）。
///
/// 管轄プロジェクトの名前を**自動名で**付ける（`takodev` の管轄が `[tako]` なら `tako`）。
/// 管轄が無い汎用の master は `None` = タブ名に触らない。
/// `TAKO_2120_LEGACY=1` のときだけ旧挙動（`master` / `master-<名前>` の手動名）を返す
pub fn tab_naming(profile_name: &str, profile: &Profile) -> Option<TabNaming> {
    if tako_core::master_tab::legacy() {
        return Some(TabNaming {
            title: pane_title_for(profile_name),
            source: None,
        });
    }
    tako_core::master_tab::initial_title(profile.projects.as_deref().unwrap_or_default()).map(
        |title| TabNaming {
            title,
            source: Some("auto".into()),
        },
    )
}

/// solo のタブの名前を決める（#2127。master の [`tab_naming`] と同じ形）。
///
/// solo には管轄プロジェクトが無いので、**solo が作業するフォルダ（`dir`）のリポジトリ名**を
/// 自動名で付ける（`tako_core::master_tab::solo_initial_title`）。HOME・ルートで立てた
/// solo と、フォルダが分からないときは `None` = タブ名に触らない。
/// `TAKO_2120_LEGACY=1` のときだけ旧挙動（`solo` / `solo-<名前>` の手動名）を返す
pub fn solo_tab_naming(suffix: Option<&str>, dir: Option<&std::path::Path>) -> Option<TabNaming> {
    if tako_core::master_tab::legacy() {
        return Some(TabNaming {
            title: tako_core::master_tab::legacy_solo_title(suffix),
            source: None,
        });
    }
    dir.and_then(tako_core::master_tab::solo_initial_title)
        .map(|title| TabNaming {
            title,
            source: Some("auto".into()),
        })
}

/// master / solo を**新しいタブで**立てるとき、そのタブを開くフォルダ（#2989）。
///
/// 起動コマンドには `cd` が入らないので、master / solo の作業フォルダは流し込み先のペインの
/// シェルの cwd で決まる。新しいタブをどこで開くかをここ 1 か所で決め、CLI の `tako master --tab` /
/// `tako solo --tab`（と呼び出し元ペインが解けず新しいタブへ立てる #567 の経路）・返答の配送で
/// 立てる master（#2182）が同じ表を通る。
///
/// | 起動 | プロファイルの `cwd` あり | `cwd` なし |
/// |---|---|---|
/// | master | その `cwd` | `None` = アプリの既定 |
/// | solo | その `cwd` | `work_dir`（立てたフォルダ = タブ名を付けたフォルダ。#2127） |
///
/// `profile_cwd` は [`Profile::resolve_cwd_typed`] の結果（`~` 展開済み・在ることを確かめ済み。
/// 無いフォルダはそこで断るので、ここへは来ない）。`work_dir` は呼び手が立てたフォルダ
/// （CLI は cwd を移した後のプロセスの cwd、呼び出し元の無い経路は `None`）。
///
/// master は `cwd` が無ければアプリの既定のまま（#2989 の Issue の指定。master のタブ名は管轄
/// プロジェクトから付けるのでフォルダに縛られず、スマホの「+ master」と返答の配送には立てた
/// フォルダが無い）。solo はタブ名を立てたフォルダから付けるので、そのフォルダで開かないと
/// 名前と作業場所が食い違う。#2989 前の CLI の master は `cwd` があってもアプリの既定で開いていた
/// （A/B は [`legacy_master_new_tab_cwd`]）
pub fn new_tab_cwd(
    kind: orchestrator::ProfileKind,
    profile_cwd: Option<&Path>,
    work_dir: Option<&Path>,
) -> Option<PathBuf> {
    let fallback = match kind {
        orchestrator::ProfileKind::Master => None,
        orchestrator::ProfileKind::Solo => work_dir,
    };
    profile_cwd.or(fallback).map(Path::to_path_buf)
}

/// #2989 の A/B。`TAKO_2989_LEGACY=1` で、CLI の `tako master --tab`（と #567 の新しいタブ）が
/// プロファイルの `cwd` を使わずアプリの既定で開く修正前の挙動へ戻る。
/// 返答の配送で立てる master（#2182）は修正前からプロファイルの `cwd` で開いていたので効かない
pub fn legacy_master_new_tab_cwd() -> bool {
    std::env::var_os("TAKO_2989_LEGACY").is_some_and(|v| !v.is_empty() && v != "0")
}

#[cfg(test)]
mod tests {
    use super::*;

    const M: orchestrator::ProfileKind = orchestrator::ProfileKind::Master;
    const S: orchestrator::ProfileKind = orchestrator::ProfileKind::Solo;

    /// role とペイン名の語彙は CLI の `-<名前>` 起動と一致していなければならない。
    /// ずれると #761 の事故（後任 / 別経路の master が default 扱いになる）が再来する
    #[test]
    fn role_とペイン名は_cli_の形と一致する() {
        assert_eq!(pane_title_for("default"), "master");
        assert_eq!(pane_title_for(""), "master");
        assert_eq!(pane_title_for("dev"), "master-dev");
        // 表示用と env 用の 2 語彙（正本は tako_core::handoff）
        assert_eq!(
            tako_core::handoff::master_pane_role("default"),
            "orchestrator-master"
        );
        assert_eq!(
            tako_core::handoff::master_pane_role("dev"),
            "orchestrator-master:dev"
        );
        assert_eq!(tako_core::handoff::master_role_env("default"), "master");
        assert_eq!(tako_core::handoff::master_role_env("dev"), "master:dev");
        // #1077 の所在解決が表示用 role からプロファイル名を戻せる（往復が閉じている）
        for name in ["default", "dev"] {
            let role = tako_core::handoff::master_pane_role(name);
            assert_eq!(
                crate::claude_remote_link::ProfileHint::from_role(&role),
                crate::claude_remote_link::ProfileHint::Master(Some(name)),
                "{name}: 表示用 role からプロファイル名へ戻せない"
            );
        }
    }

    /// #2120: タブ名は管轄プロジェクトの名前を自動名で。役割名・プロファイル名にしない
    #[test]
    fn タブ名は管轄プロジェクトの自動名() {
        if tako_core::master_tab::legacy() {
            return; // A/B の旧挙動で回しているときは対象外
        }
        let dedicated = Profile {
            projects: Some(vec!["tako".into()]),
            ..Profile::default()
        };
        let naming = tab_naming("takodev", &dedicated).expect("専用なら名前が付く");
        assert_eq!(naming.title, "tako");
        assert_eq!(naming.source.as_deref(), Some("auto"));
        assert!(!naming.is_manual());
        // 汎用（管轄なし）はタブ名に触らない = 採用の時点で付く
        assert_eq!(tab_naming("default", &Profile::default()), None);
        let empty = Profile {
            projects: Some(Vec::new()),
            ..Profile::default()
        };
        assert_eq!(tab_naming("fable", &empty), None);
    }

    /// #2127: solo のタブ名は作業フォルダのリポジトリ名を自動名で。役割名にしない
    #[test]
    fn soloのタブ名は作業フォルダのリポジトリの自動名() {
        if tako_core::master_tab::legacy() {
            return; // A/B の旧挙動で回しているときは対象外
        }
        let base =
            std::env::temp_dir().join(format!("tako-2127-solo-naming-{}", std::process::id()));
        let repo = base.join("my-app");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(repo.join("src")).unwrap();
        let naming = solo_tab_naming(Some("fast"), Some(&repo.join("src")))
            .expect("リポジトリなら名前が付く");
        let _ = std::fs::remove_dir_all(&base);
        assert_eq!(naming.title, "my-app");
        assert_eq!(naming.source.as_deref(), Some("auto"));
        assert!(!naming.is_manual());
        // フォルダが分からなければタブ名に触らない
        assert_eq!(solo_tab_naming(None, None), None);
    }

    /// 存在しないプロファイルは**ペインを作る前に**落とす
    #[test]
    fn 未登録プロファイルは組み立てで落ちる() {
        let err = plan("この名前のプロファイルは無い-1078").expect_err("落ちるべき");
        assert!(!err.is_empty());
    }

    /// opt-in していないプロファイルでは理由と opt-in コマンドが返る（受け入れ条件 ②）
    #[test]
    fn opt_in_していなければ理由と有効化コマンドを返す() {
        let plan = MasterLaunchPlan {
            profile_name: "dev".into(),
            tab_naming: None,
            pane_role: "orchestrator-master:dev".into(),
            role_env: "master:dev".into(),
            command: "claude".into(),
            cwd: None,
            agent: orchestrator::WorkerAgent::Claude,
            model_label: "CLI 既定".into(),
            effort: "high".into(),
            limit_resume: false,
            remote_control_opt_in: false,
            remote_control: crate::claude_remote::RemoteControlDecision::off(),
            warning: None,
        };
        let v = plan.remote_control_json();
        assert_eq!(v["state"], "off");
        assert_eq!(v["opt_in"], false);
        assert!(v["reason"].as_str().is_some_and(|s| !s.is_empty()));
        assert_eq!(
            v["enable_command"],
            "tako orchestrator profiles set dev --remote-control true"
        );
        // 応答にコマンド本文（env の並びが載る）を入れない
        let full = plan.to_json();
        assert!(full.get("command").is_none());
        assert_eq!(full["role"], "orchestrator-master:dev");
        assert_eq!(
            full["warnings"],
            serde_json::json!([]),
            "警告が無ければ空の列"
        );
        let warned = MasterLaunchPlan {
            warning: Some("w2227".into()),
            ..plan
        };
        assert_eq!(warned.to_json()["warnings"], serde_json::json!(["w2227"]));
    }

    /// #2227 の default.yaml（**共有の隔離先ではなく使い捨て dir** に置く。共有の
    /// profiles/default.yaml を壊すと、並行する他のテストが壊れた default を読む）
    fn t2227_default(body: Option<&[u8]>) -> (tako_core::test_residue::ScratchDir, PathBuf) {
        let dir = tako_core::test_residue::ScratchDir::new("issue2227-default");
        assert!(
            dir.path().starts_with(std::env::temp_dir()),
            "一時 dir の外に書こうとしている: {}",
            dir.path().display()
        );
        let path = dir.path().join("default.yaml");
        if let Some(body) = body {
            std::fs::write(&path, body).expect("default.yaml を置ける");
        }
        (dir, path)
    }

    /// 読めない default（壊れた YAML / 型違い / UTF-8 でない）は組み込み既定で立てるが、
    /// 理由・直し方を warning に持ち、中身を退避して default.yaml には触らない
    #[test]
    fn issue2227_読めないdefaultは組み込み既定で立てて警告する() {
        for body in [
            &b"model: m2227\nprompt_blocks:\n  append: \"PERSONAL\n  prepend: [\n"[..],
            &b"model: m2227\nprompt_blocks:\n  append: [PERSONAL]\n"[..],
            &b"model: m2227\n\xff\xfe\x00broken\n"[..],
        ] {
            let (_dir, path) = t2227_default(Some(body));
            let loaded = load_default_at(M, &path);
            let w = loaded
                .warning
                .as_ref()
                .expect("黙って組み込み既定へ落としている")
                .text_in(Lang::Ja);
            assert!(
                w.contains(&path.display().to_string())
                    && w.contains("組み込み既定")
                    && w.contains("default.yaml を直す"),
                "理由・直し方が無い: {w}"
            );
            assert_eq!(loaded.profile.model, None, "組み込み既定で立てていない");
            assert_eq!(
                std::fs::read(&path).expect("元が残る"),
                body,
                "default.yaml を書き換えている"
            );
        }
    }

    /// 回帰なし: 読める / 空 / 無い default は従来どおり黙って立つ（無い = ゼロコンフィグの初回）
    #[test]
    fn issue2227_読める空無いdefaultは警告しない() {
        let (_d1, good) = t2227_default(Some(b"model: m2227\nprompt_blocks:\n  append: P\n"));
        let loaded = load_default_at(M, &good);
        assert_eq!(loaded.warning, None);
        assert_eq!(loaded.profile.model.as_deref(), Some("m2227"));
        let (_d2, empty) = t2227_default(Some(b""));
        assert_eq!(load_default_at(M, &empty).warning, None, "空は設定なし");
        let (_d3, absent) = t2227_default(None);
        let loaded = load_default_at(M, &absent);
        assert_eq!(loaded.warning, None, "無いのは初回の正常な状態");
        assert!(!absent.exists(), "読むだけで作らない");
    }

    /// #2233: `tako solo` の default も同じ形（solo の組み込み既定で立てて警告・退避・元は不変）。
    /// 無い / 空は黙って solo の既定（effort が master より低い）
    #[test]
    fn issue2233_soloの読めないdefaultはsoloの既定で立てて警告する() {
        let body = &b"model: m2233\nprompt_blocks:\n  append: \"PERSONAL\n  prepend: [\n"[..];
        let (_dir, path) = t2227_default(Some(body));
        let loaded = load_default_at(S, &path);
        let w = loaded
            .warning
            .as_ref()
            .expect("黙って solo の既定へ落としている")
            .text_in(Lang::Ja);
        assert!(
            w.contains(&path.display().to_string()) && w.contains("組み込み既定で solo を立てる"),
            "どのファイルか・何を立てるかが無い: {w}"
        );
        assert_eq!(loaded.profile.model, None);
        assert_eq!(
            loaded.profile.effort,
            orchestrator::solo_default_profile().effort,
            "solo ではなく master の既定で立てている"
        );
        assert!(
            path.with_file_name("default.yaml.unreadable.bak").is_file(),
            "中身を退避していない"
        );
        assert_eq!(std::fs::read(&path).expect("元が残る"), body);

        let (_d2, absent) = t2227_default(None);
        let loaded = load_default_at(S, &absent);
        assert_eq!(loaded.warning, None, "無いのは初回の正常な状態");
        assert_eq!(
            loaded.profile.effort,
            orchestrator::solo_default_profile().effort
        );
        let (_d3, good) = t2227_default(Some(b"effort: low\n"));
        let loaded = load_default_at(S, &good);
        assert_eq!(loaded.warning, None);
        assert_eq!(loaded.profile.effort, "low");
    }

    #[test]
    fn issue2227_警告はmaster本人のpromptにも載る() {
        assert_eq!(
            with_startup_warning("P".into(), None),
            "P",
            "警告が無ければ不変"
        );
        let p = with_startup_warning("P".into(), Some("d.yaml を読めない"));
        assert!(p.starts_with("P\n"), "元の prompt を残す: {p}");
        assert!(
            p.contains("Startup warning") && p.contains("d.yaml を読めない"),
            "{p}"
        );
    }

    /// #2989: 新しいタブを開くフォルダの表。プロファイルの cwd があれば master も solo もそこ。
    /// cwd が無いとき master はアプリの既定（`None`）、solo は立てたフォルダ（#2127 のタブ名の元）
    #[test]
    fn issue2989_新しいタブのcwdはmasterもsoloもプロファイルのcwd() {
        let profile = Path::new("/p/profile-cwd");
        let work = Path::new("/w/caller");
        for kind in [M, S] {
            assert_eq!(
                new_tab_cwd(kind, Some(profile), Some(work)).as_deref(),
                Some(profile),
                "{kind:?}: プロファイルの cwd より立てたフォルダを優先した"
            );
            assert_eq!(
                new_tab_cwd(kind, Some(profile), None).as_deref(),
                Some(profile),
                "{kind:?}: 呼び出し元の無い経路でプロファイルの cwd を落とした"
            );
            assert_eq!(new_tab_cwd(kind, None, None), None, "{kind:?}");
        }
        // cwd の無いプロファイル: master はアプリの既定のまま（#2989 の Issue の指定）、
        // solo は立てたフォルダ（タブ名を付けたフォルダで開く = #2127）
        assert_eq!(new_tab_cwd(M, None, Some(work)), None);
        assert_eq!(new_tab_cwd(S, None, Some(work)).as_deref(), Some(work));
    }

    /// #2989 の A/B の門は `TAKO_2989_LEGACY` の空・`0` を立てない（他の A/B と同じ読み）
    #[test]
    fn issue2989_legacyの門は空と0を立てない() {
        // env を書き換えるので、この 1 本だけの子で走らせる（#2400）
        if tako_core::run_alone!(issue2989_legacyの門は空と0を立てない) {
            return;
        }
        for (value, expected) in [(None, false), (Some(""), false), (Some("0"), false)] {
            match value {
                None => std::env::remove_var("TAKO_2989_LEGACY"),
                Some(v) => std::env::set_var("TAKO_2989_LEGACY", v),
            }
            assert_eq!(legacy_master_new_tab_cwd(), expected, "{value:?}");
        }
        std::env::set_var("TAKO_2989_LEGACY", "1");
        assert!(legacy_master_new_tab_cwd());
    }
}
