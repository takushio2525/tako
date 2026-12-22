//! claude_ctx — ctx% / モデル名の解決を **1 実装**に集める（Issue #1021 / #1880）
//!
//! `claude agents --json` から `contextPercentUsed` / `model` が消えた（2.1.258 実測）ため、
//! ctx% は「mod → 画面 → transcript → none」の優先順で解決する（mod の段は #1880）。
//! 判断そのものは [`tako_core::ctx_usage`]（純関数）が持ち、このモジュールは
//! **材料の集め方**だけを担う:
//!
//! - mod: tako mod の新鮮な報告（`tako_core::claude_mod::lookup` で引き当てた結果）
//! - 画面: 生きたペインの表示行（GUI 層が持っている）→ `agent_metrics_from_*`
//! - transcript: session_id → 所在解決 → 最後の assistant の usage
//!
//! これを `orchestrator self` / `worker_status` / #749 の tick / チャットヘッダの
//! **4 経路が同じ関数**で通るようにするのが目的（1 箇所で直せば全部直る）。
//!
//! なぜ画面が先かは `tako_core::ctx_usage` のモジュールコメント参照
//! （画面の数値は claude 自身の計算結果で文脈窓の推定が要らない）。

use serde_json::{json, Value};
use tako_core::ctx_usage::{
    self, CtxResolution, CtxSource, CtxUnavailable, ModCtxInput, ScreenCtx,
};

/// 画面から材料を採る（行の列。生きたペインが無ければ `None` を渡す）
pub fn screen_ctx_from_lines(lines: &[String]) -> Option<ScreenCtx> {
    let m = tako_core::terminal::agent_metrics_from_lines(lines)?;
    let ctx = ScreenCtx {
        percent: m.ctx_percent,
        model: m.model,
    };
    (!ctx.is_empty()).then_some(ctx)
}

/// 画面から材料を採る（1 本のテキスト版。dispatch はこの形で持っている）
pub fn screen_ctx_from_text(text: &str) -> Option<ScreenCtx> {
    let m = tako_core::terminal::agent_metrics_from_text(text)?;
    let ctx = ScreenCtx {
        percent: m.ctx_percent,
        model: m.model,
    };
    (!ctx.is_empty()).then_some(ctx)
}

/// ctx% とモデル名を解決する（**この 1 本を 4 経路が通る**）。
///
/// - `session_id`: transcript を引く鍵。`None` なら mod と画面だけで解く
/// - `screen`: 生きたペインの画面から採った材料（無ければ `None`）
/// - `mod_ctx`: tako mod の報告（#1880。`tako_core::claude_mod::ctx_input` で作る。
///   S2 の A/B `TAKO_1877_S2_LEGACY=1` では引き当て側が `Unavailable("legacy_env")` を返す）
///
/// `TAKO_1021_LEGACY=1` が置かれていれば #1021 前の挙動（= `agents --json` の値だけ
/// なので claude では常に `null`）へ戻る。A/B を同一バイナリで取るための口
pub fn resolve(
    session_id: Option<&str>,
    screen: Option<&ScreenCtx>,
    mod_ctx: &ModCtxInput,
) -> CtxResolution {
    resolve_with(session_id, screen, mod_ctx, ctx_usage::legacy_env())
}

/// [`resolve`] の legacy 判定を引数で受ける版（テストが env グローバルを触らないため。
/// 規約「グローバルを読む処理には引数で受ける版を必ず添える」= `.agent/conventions.md`）
pub fn resolve_with(
    session_id: Option<&str>,
    screen: Option<&ScreenCtx>,
    mod_ctx: &ModCtxInput,
    legacy: bool,
) -> CtxResolution {
    if legacy {
        return ctx_usage::legacy_resolution();
    }
    // mod が答えたなら transcript は読まない（数 MB のファイル I/O を省く）
    let mod_answered = matches!(mod_ctx, ModCtxInput::Fresh(c) if c.percent.is_some());
    let Some(sid) = session_id.filter(|_| !mod_answered) else {
        let mut r = ctx_usage::resolve_full(mod_ctx, screen, None);
        if r.source == CtxSource::None {
            r.reason = Some(CtxUnavailable::NoSession);
        }
        return r;
    };
    let transcript = crate::transcript::last_context_usage(sid);
    ctx_usage::resolve_full(mod_ctx, screen, transcript.as_ref())
}

/// 応答 JSON へ載せる形（`orchestrator self` / `worker_status` が同じキーを出す）。
///
/// `ctx_percent` が `null` のときに**理由が読める**ようにするのが要件（#1021）
pub fn response_fields(r: &CtxResolution) -> Value {
    json!({
        "ctx_percent": r.percent,
        "ctx_source": r.source.as_str(),
        "ctx_model": r.model,
        "ctx_window": r.window,
        "ctx_reason": r.reason.map(|x| x.as_str()),
        // 画面と比べ先（mod / transcript）の突き合わせ（丸め誤差の範囲を超えたらずれの合図）
        "ctx_screen_delta": r.screen_delta,
        // #1880: mod を使わなかった理由（null = mod の値を採った）
        "ctx_mod_reason": r.mod_reason,
    })
}

/// 自動圧縮の窓と、閾値と比べた値（#3144。`orchestrator self` / `worker_status` が同じキーを出す）。
///
/// - `ctx_compact_window` / `ctx_compact_at` / `ctx_compact_percent`: 圧縮の窓・発火するトークン数・
///   窓に対する使用率。分からなければ `null` で、理由は `ctx_compact_reason`
/// - `ctx_judged_percent` / `ctx_judged_by`: `ctx_over_threshold` / `context_high` が比べた値と、その出どころ
///
/// `r` が `None` なのは claude の経路で解決しなかったとき（codex は rollout の実数）。`percent` をそのまま
/// 比べた値とし、圧縮の窓を答える mod の報告が無い理由（`mod_reason`）を返す
pub fn compact_fields(
    r: Option<&CtxResolution>,
    percent: Option<u32>,
    mod_reason: &Value,
) -> Value {
    let judged = match r {
        Some(r) => r.judged,
        None => ctx_usage::judge(percent, None, None, false),
    };
    json!({
        "ctx_compact_window": r.and_then(|r| r.compact).map(|c| c.window),
        "ctx_compact_at": r.and_then(|r| r.compact).and_then(|c| c.at),
        "ctx_compact_percent": r.and_then(|r| r.compact_percent),
        "ctx_compact_reason": match r {
            Some(r) => json!(r.compact_reason),
            None => mod_reason.clone(),
        },
        "ctx_judged_percent": judged.map(|j| j.percent),
        "ctx_judged_by": judged.map(|j| j.by.as_str()),
    })
}

/// 応答 JSON へ ctx 系のキーを混ぜ込む（オブジェクトでなければ何もしない）
pub fn merge_response_fields(target: &mut Value, r: &CtxResolution) {
    merge_fields(target, response_fields(r));
}

/// 応答 JSON へキーを足す（どちらかがオブジェクトでなければ何もしない）
pub fn merge_fields(target: &mut Value, fields: Value) {
    let Value::Object(fields) = fields else {
        return;
    };
    if let Some(obj) = target.as_object_mut() {
        for (k, v) in fields {
            obj.insert(k, v);
        }
    }
}

/// 窓の宣言が実態とずれていたら警告文を返す（`warnings` へ載せる。#1021 の自己検証）。
///
/// 上流が文脈窓の決め方を変えたら差として現れるので、静かに嘘をつくのではなく気づける。
/// 警告は型（[`crate::ReplyNote`]）で返す = 呼び手が表示言語で組む（#2365）
pub fn window_warning(r: &CtxResolution) -> Option<crate::ReplyNote> {
    if !r.window_looks_wrong() {
        return None;
    }
    let delta = r.screen_delta?;
    if r.source == CtxSource::Mod {
        // #1880: mod と画面（statusLine の出力）は同じ claude の答えなので、ずれるのは
        // どちらかが古いとき（statusLine の更新待ち・mod の flush 待ち）か、画面の読み違い
        return Some(crate::ReplyNote::CtxModDrift {
            delta,
            percent: r.percent?,
        });
    }
    let window = r.window?;
    Some(crate::ReplyNote::CtxTranscriptDrift { delta, window })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tako_core::ctx_usage::ModCtx;

    fn absent() -> ModCtxInput {
        ModCtxInput::Unavailable("mod_absent")
    }

    #[test]
    fn 画面の行から材料を採る() {
        // この機の実物（ユーザー statusline の出力）
        let lines = vec![
            "  [Opus 5 · MAX]  worker".to_string(),
            "  ctx  33% ███░░░░░░░".to_string(),
            "  5h   75% ███████░░░".to_string(),
        ];
        let s = screen_ctx_from_lines(&lines).unwrap();
        assert_eq!(s.percent, Some(33));
        assert_eq!(s.model.as_deref(), Some("Opus 5"));
        // テキスト版でも同じ
        let s2 = screen_ctx_from_text(&lines.join("\n")).unwrap();
        assert_eq!(s2, s);
    }

    #[test]
    fn 材料が無い画面はnoneになる() {
        assert!(screen_ctx_from_lines(&[]).is_none());
        assert!(screen_ctx_from_lines(&["ただの出力".to_string()]).is_none());
        assert!(screen_ctx_from_text("").is_none());
    }

    #[test]
    fn 応答フィールドは理由まで載る() {
        let lines = vec!["  ctx  41% ████░░░░░░".to_string()];
        let screen = screen_ctx_from_lines(&lines).unwrap();
        // セッション不明でも画面があれば採れる
        let r = resolve(None, Some(&screen), &absent());
        let v = response_fields(&r);
        assert_eq!(v["ctx_percent"], json!(41));
        assert_eq!(v["ctx_source"], json!("screen"));
        assert_eq!(v["ctx_reason"], Value::Null);

        // 材料ゼロなら理由が入る（**無説明の null にしない**）
        let r = resolve(None, None, &absent());
        let v = response_fields(&r);
        assert_eq!(v["ctx_percent"], Value::Null);
        assert_eq!(v["ctx_source"], json!("none"));
        assert_eq!(v["ctx_reason"], json!("no_session"));
    }

    #[test]
    fn 応答へ混ぜ込む() {
        let lines = vec!["  ctx  12% █░░░░░░░░░".to_string()];
        let screen = screen_ctx_from_lines(&lines).unwrap();
        let r = resolve(None, Some(&screen), &absent());
        let mut target = json!({"pane_id": 7, "ctx_percent": Value::Null});
        merge_response_fields(&mut target, &r);
        assert_eq!(target["pane_id"], json!(7));
        assert_eq!(target["ctx_percent"], json!(12));
        assert_eq!(target["ctx_source"], json!("screen"));
        // オブジェクトでなければ何もしない（panic しない）
        let mut arr = json!([1, 2]);
        merge_response_fields(&mut arr, &r);
        assert_eq!(arr, json!([1, 2]));
    }

    #[test]
    fn legacyで旧挙動へ戻る() {
        let lines = vec!["  ctx  33% ███░░░░░░░".to_string()];
        let screen = screen_ctx_from_lines(&lines).unwrap();
        // 通常は画面から採れる
        let now = resolve_with(None, Some(&screen), &absent(), false);
        assert_eq!(now.percent, Some(33));
        assert_eq!(now.source, CtxSource::Screen);
        // #1021 前は画面も transcript も見ないので null（= 報告された症状そのもの）
        let legacy = resolve_with(None, Some(&screen), &absent(), true);
        assert_eq!(legacy.percent, None);
        assert_eq!(legacy.source, CtxSource::None);
        assert_eq!(legacy.reason.map(|x| x.as_str()), Some("legacy_env"));
    }

    #[test]
    fn issue1880_modが答えればtranscriptを読まずmodを採る() {
        let fresh = ModCtxInput::Fresh(ModCtx {
            percent: Some(6),
            tokens: Some(59_426),
            window: Some(1_000_000),
            model: Some("claude-haiku-5-5".into()),
            ..ModCtx::default()
        });
        // 存在しない session_id を渡しても transcript を引きに行かない（mod が答えた）
        let r = resolve_with(Some("no-such-session"), None, &fresh, false);
        let v = response_fields(&r);
        assert_eq!(v["ctx_percent"], json!(6));
        assert_eq!(v["ctx_source"], json!("mod"));
        assert_eq!(v["ctx_window"], json!(1_000_000));
        assert_eq!(v["ctx_mod_reason"], Value::Null);
        assert_eq!(v["ctx_reason"], Value::Null);
        // #1021 の A/B は mod より強い（同一バイナリで #1021 前を取れる口を壊さない）
        let legacy = resolve_with(None, None, &fresh, true);
        assert_eq!(legacy.source, CtxSource::None);
    }

    #[test]
    fn issue1880_落ちた理由はctx_mod_reasonに出る() {
        let lines = vec!["  ctx  41% ████░░░░░░".to_string()];
        let screen = screen_ctx_from_lines(&lines).unwrap();
        let r = resolve(None, Some(&screen), &ModCtxInput::Unavailable("mod_stale"));
        let v = response_fields(&r);
        assert_eq!(v["ctx_source"], json!("screen"));
        assert_eq!(v["ctx_mod_reason"], json!("mod_stale"));
        // 材料ゼロでも ctx_reason（null の理由）は今までどおり
        let r = resolve(None, None, &ModCtxInput::Unavailable("disabled"));
        let v = response_fields(&r);
        assert_eq!(v["ctx_reason"], json!("no_session"));
        assert_eq!(v["ctx_mod_reason"], json!("disabled"));
    }

    /// #3144: 応答の欄は self / worker_status で同じ 1 実装。claude の経路で解決しない（codex）ときは
    /// ctx_percent をそのまま比べ、窓は null と理由
    #[test]
    fn issue3144_圧縮の窓の欄は値か理由のどちらかを必ず返す() {
        use tako_core::ctx_usage::{CompactReport, CompactWindow};
        let fresh = |compact| {
            ModCtxInput::Fresh(ModCtx {
                percent: Some(35),
                tokens: Some(347_304),
                window: Some(1_000_000),
                model: None,
                compact,
            })
        };
        let known = resolve(
            None,
            None,
            &fresh(CompactReport::On(CompactWindow {
                window: 400_000,
                at: Some(367_000),
            })),
        );
        assert_eq!(
            compact_fields(Some(&known), known.percent, &Value::Null),
            json!({
                "ctx_compact_window": 400_000,
                "ctx_compact_at": 367_000,
                "ctx_compact_percent": 87,
                "ctx_compact_reason": null,
                "ctx_judged_percent": 87,
                "ctx_judged_by": "compact_window",
            })
        );
        let unknown = resolve(None, None, &fresh(CompactReport::NotReported));
        assert_eq!(
            compact_fields(Some(&unknown), unknown.percent, &Value::Null),
            json!({
                "ctx_compact_window": null,
                "ctx_compact_at": null,
                "ctx_compact_percent": null,
                "ctx_compact_reason": "mod_no_compact_window",
                "ctx_judged_percent": 35,
                "ctx_judged_by": "ctx_percent",
            })
        );
        // codex: 今までどおり rollout の値で比べる
        let codex = compact_fields(None, Some(61), &json!("mod_absent"));
        assert_eq!(codex["ctx_judged_percent"], json!(61));
        assert_eq!(codex["ctx_judged_by"], json!("ctx_percent"));
        assert_eq!(codex["ctx_compact_window"], Value::Null);
        assert_eq!(codex["ctx_compact_reason"], json!("mod_absent"));
        // 何も分からなければ比べる値も無い
        let none = compact_fields(None, None, &json!("mod_absent"));
        assert_eq!(none["ctx_judged_percent"], Value::Null);
        assert_eq!(none["ctx_judged_by"], Value::Null);
    }

    #[test]
    fn issue1880_画面とmodのずれは警告文になる() {
        let screen = ScreenCtx {
            percent: Some(12),
            model: None,
        };
        let fresh = ModCtxInput::Fresh(ModCtx {
            percent: Some(6),
            tokens: None,
            window: Some(1_000_000),
            model: None,
            ..ModCtx::default()
        });
        let r = resolve(None, Some(&screen), &fresh);
        let w = window_warning(&r)
            .expect("±1 を超えたら警告")
            .text_in(tako_core::i18n::Lang::Ja);
        assert!(w.contains("mod の値 6%"), "{w}");
        let screen_ok = ScreenCtx {
            percent: Some(7),
            model: None,
        };
        assert!(window_warning(&resolve(None, Some(&screen_ok), &fresh)).is_none());
    }

    #[test]
    fn 窓のずれは警告文になる() {
        // 画面 7% / トークン 334286（実態は 33% 相当）= 窓の宣言が実態とずれている形
        let screen = ScreenCtx {
            percent: Some(7),
            model: None,
        };
        let t = tako_core::ctx_usage::TranscriptCtx {
            total_input_tokens: 334_286,
            model: Some("claude-opus-5".into()),
        };
        let r = tako_core::ctx_usage::resolve(Some(&screen), Some(&t));
        let w = window_warning(&r)
            .expect("ずれていれば警告が出る")
            .text_in(tako_core::i18n::Lang::Ja);
        assert!(w.contains("1000000"), "{w}");
        assert!(w.contains("画面の値を採用"), "{w}");
        // 一致しているときは警告しない
        let screen_ok = ScreenCtx {
            percent: Some(33),
            model: None,
        };
        let r = tako_core::ctx_usage::resolve(Some(&screen_ok), Some(&t));
        assert!(window_warning(&r).is_none());
    }
}
