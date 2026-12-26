//! SSH 先のファイルを映すプレビューの見出しに、SSH 先への保存の状態を出す（#966 / #3200）
//!
//! 送れていない / 送っている途中 / 送れた / 読み取り専用 / SSH 先が分からない。手元の写しへ書けただけでは「保存できた」ではないので、
//! 結果はここだけが言う（`save_preview_local` の「保存しました」は SSH 先のファイルでは出さない）。
//!
//! #966 はこの表示をターミナルのペインの見出し（`render_pane_header`）へ足したが、プレビューのペインは
//! `render_preview_pane` へ先に分かれてそこを通らないので、一度も描かれていなかった（#3200）。
//! プレビューの見出しから外れたら番犬 `issue3200_remote_save_header_watchdog` が落ちる。

use gpui::prelude::*;
use gpui::{div, px, svg, AnyElement, Context, SharedString};
use tako_core::remote_fs::{self, RemoteError, RemoteErrorKind, RemoteRef, SaveReport};
use tako_core::theme::Theme;
use tako_core::PaneId;

use crate::ui_text::remote_folder as text;
use crate::{hsla, hsla_alpha, rgba, RemotePush, TakoApp};

/// これより狭いペインの見出しでは短い文にする（ボタンの列が 200px 前後を占めるので、残りに収まる長さ）
const FULL_TEXT_MIN_W: f32 = 480.0;

/// 表示の色合い
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tone {
    /// 送れていない（注意。消さずに残す）
    Unsent,
    /// 送れた
    Saved,
    /// 送っている途中・読み取り専用（控えめ）
    Quiet,
    /// SSH 先が分からない（注意。送り直せるものが無いので `Unsent` と分ける）
    Unknown,
}

/// 見出しに出す状態 1 つ
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RemoteSaveBadge {
    pub(crate) tone: Tone,
    /// 状態の文と、狭いペインで使う短い文
    pub(crate) full: &'static str,
    pub(crate) short: &'static str,
    /// 状態の後ろに淡く続ける補足（幅が足りなければ真っ先に縮む）
    pub(crate) detail: Option<String>,
    /// マウスを乗せると出る全文
    pub(crate) tooltip: String,
}

/// 保存の状態 → 見出しの表示（**状態と文の対応はこの 1 か所**）。`label` は「ホスト:パス」。
///
/// 送れていないことを最優先で言う（読み取り専用に変わったファイルにも、前の起動の退避が残りうる）。
/// 送れた印は、その後に打って未保存になったら出さない（いまの本文は送ったものではない）
pub(crate) fn remote_save_badge(
    push: Option<&RemotePush>,
    read_only: bool,
    dirty: bool,
    label: &str,
) -> Option<RemoteSaveBadge> {
    let unsent = |reason: Option<&str>, detail: Option<String>| RemoteSaveBadge {
        tone: Tone::Unsent,
        full: text::preview_unsent(),
        short: text::preview_unsent_short(),
        detail,
        tooltip: std::iter::once(text::preview_unsent())
            .chain(reason)
            .chain([text::preview_unsent_hint()])
            .collect::<Vec<_>>()
            .join("\n"),
    };
    match push {
        // 競合は帯が理由と抜け方を出すので、見出しでは繰り返さない（#1833）
        Some(RemotePush::Failed { kind, message }) => Some(unsent(
            Some(message),
            (kind != RemoteErrorKind::Conflict.as_str()).then(|| message.replace('\n', " ")),
        )),
        // この保存は送れたが、本文が引き継いでいない前の保存が送れずに残っている（#3198）
        Some(RemotePush::Done {
            unsent_left: true, ..
        }) => Some(RemoteSaveBadge {
            full: text::preview_earlier_unsent(),
            tooltip: [text::preview_earlier_unsent(), text::preview_unsent_hint()].join("\n"),
            ..unsent(None, Some(text::preview_unsent_hint().into()))
        }),
        Some(RemotePush::Stale { error }) => Some(unsent(
            error.as_deref(),
            Some(
                error
                    .as_deref()
                    .unwrap_or(text::preview_unsent_hint())
                    .replace('\n', " "),
            ),
        )),
        Some(RemotePush::Uploading) => Some(RemoteSaveBadge {
            tone: Tone::Quiet,
            full: text::preview_pushing(),
            short: text::preview_pushing_short(),
            detail: None,
            tooltip: label.to_string(),
        }),
        _ if read_only => Some(RemoteSaveBadge {
            tone: Tone::Quiet,
            full: text::preview_read_only_short(),
            short: text::preview_read_only_short(),
            detail: None,
            tooltip: text::preview_read_only().into(),
        }),
        Some(RemotePush::Done { .. }) if !dirty => Some(RemoteSaveBadge {
            tone: Tone::Saved,
            full: text::preview_pushed(),
            short: text::preview_pushed_short(),
            detail: Some(label.to_string()),
            tooltip: label.to_string(),
        }),
        Some(RemotePush::Done { .. }) | None => None,
    }
}

/// 写しなのに、どの SSH 先のファイルかが分からない（#3208）。編集も保存も断るので、抜け方を出し続ける
fn origin_unknown_badge() -> RemoteSaveBadge {
    RemoteSaveBadge {
        tone: Tone::Unknown,
        full: text::preview_origin_unknown_badge(),
        short: text::preview_origin_unknown_short(),
        detail: None,
        tooltip: text::preview_origin_unknown().into(),
    }
}

impl TakoApp {
    /// このペインの見出しに出す状態（ローカルのファイルと、言うことの無いときは `None`）
    pub(crate) fn preview_remote_save_badge(
        &self,
        pane_id: PaneId,
        dirty: bool,
    ) -> Option<RemoteSaveBadge> {
        if self.preview_remote_unknown.contains(&pane_id) {
            return Some(origin_unknown_badge());
        }
        let remote = self.preview_remote_origins.get(&pane_id)?;
        remote_save_badge(
            self.preview_remote_push.get(&pane_id),
            self.preview_remote_read_only.contains(&pane_id),
            dirty,
            &remote.label(),
        )
    }

    /// 前の起動で送れなかった保存（退避）を送り直す（#3200）。始めたら `true`。
    ///
    /// 本文に編集があれば何もしない（新しい編集を保存するほうが勝つ = #3191。呼び手が普通に保存する）
    pub(crate) fn resend_stale_push(&mut self, pane_id: PaneId, cx: &mut Context<Self>) -> bool {
        let stale =
            (self.preview_remote_push.get(&pane_id)).is_some_and(RemotePush::leaves_earlier_save);
        let Some(remote) = self.preview_remote_ref(pane_id) else {
            return false;
        };
        if !stale || self.preview_edited(pane_id) || Self::remote_edit_legacy() {
            return false;
        }
        self.preview_remote_push
            .insert(pane_id, RemotePush::Uploading);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let target = remote.clone();
            let result = cx
                .background_spawn(async move {
                    remote_fs::push_pending(&target.host, &target.path, false)
                })
                .await;
            this.update(cx, |this, cx| {
                this.land_stale_resend(pane_id, &remote, result, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
        true
    }

    fn preview_edited(&self, pane_id: PaneId) -> bool {
        self.preview_edits.get(&pane_id).is_some_and(|e| e.dirty())
    }

    /// 送り直しの着地
    fn land_stale_resend(
        &mut self,
        pane_id: PaneId,
        remote: &RemoteRef,
        result: Result<(SaveReport, Vec<u8>), RemoteError>,
        cx: &mut Context<Self>,
    ) {
        // 送っている間に保存した中身（終わるまで待たせてある）。ペインを閉じた・別のファイルへ移った後でも捨てない（#3205）
        let saved_meanwhile = self.remote_push_again.remove(&(pane_id, remote.clone()));
        let here = self.pane_shows_remote(pane_id, remote);
        let landed = match result {
            // 退避は残っている。本文は送ろうとした中身ではないので `Failed`（= 本文を保存し直す）にはしない
            Err(e) => {
                if here {
                    let error = Some(tako_control::RemotePreviewPushed::failure_message(&e));
                    self.preview_remote_push
                        .insert(pane_id, RemotePush::Stale { error });
                } else {
                    self.note_unsent_after_leaving(remote, &e);
                }
                if let Some(push) = saved_meanwhile {
                    self.start_remote_push(push, cx);
                }
                return;
            }
            // いま送った版を知らずに書いた編集を、その上へ黙って重ねない
            Ok(_) if saved_meanwhile.is_some() || (here && self.preview_edited(pane_id)) => {
                let conflict = RemoteError::new(
                    RemoteErrorKind::Conflict,
                    remote.label(),
                    text::preview_edited_while_resending(),
                );
                if let Some(push) = saved_meanwhile {
                    let error = conflict.clone();
                    cx.background_spawn(async move {
                        if let Err(e) = push.ticket.stash(&push.bytes, &error) {
                            tako_control::diag::persist_log(&format!(
                                "送り直しの間に保存した中身を退避できない: {e}"
                            ));
                        }
                    })
                    .detach();
                }
                Err(conflict)
            }
            Ok((report, sent)) => {
                // 写しが変わるとファイルの監視がこのペインを読み直す（送った中身が画面に出る）。離れていても揃える
                // （古い写しへジャンプ履歴で戻ると、送ったはずの編集が画面に無く、保存も競合になる）
                if let Err(e) = remote_fs::refresh_copy_after_push(remote, &sent) {
                    tako_control::diag::persist_log(&format!(
                        "送り直した中身を手元の写しへ書けない: {e}"
                    ));
                }
                Ok(report)
            }
        };
        if here {
            let _ = self.apply_remote_push_result(pane_id, remote, landed);
        } else if let Err(e) = &landed {
            self.note_unsent_after_leaving(remote, e);
        } else {
            self.drop_stale_remote_push(remote);
        }
    }
}

/// 見出しへ並べる要素（縮まない札 + 先に縮む補足）。`pane_w` はペインの幅
pub(crate) fn render_remote_save_badge(
    badge: RemoteSaveBadge,
    pane_id: PaneId,
    pane_w: f32,
    theme: &Theme,
) -> Vec<AnyElement> {
    let color = hsla(match badge.tone {
        Tone::Unsent | Tone::Unknown => theme.red,
        Tone::Saved => theme.green,
        Tone::Quiet => theme.text_muted,
    });
    let wide = pane_w >= FULL_TEXT_MIN_W;
    let (tip, tip_theme) = (badge.tooltip, theme.clone());
    let chip = div()
        .id(("preview-remote-save", pane_id.as_u64()))
        .flex()
        .flex_none()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .px(px(6.0))
        .py(px(2.0))
        .rounded(px(5.0))
        .bg(rgba(theme.chip_surface))
        .border_1()
        .border_color(if matches!(badge.tone, Tone::Unsent | Tone::Unknown) {
            color
        } else {
            hsla(theme.border_subtle)
        })
        .text_size(px(10.0))
        .text_color(color)
        .whitespace_nowrap()
        .tooltip(move |_, cx| {
            cx.new(|_| crate::tab_bar::HintTooltip::new(tip.clone(), tip_theme.clone()))
                .into()
        })
        .child(
            svg()
                .path(crate::file_icons::ui_icon::REMOTE)
                .w(px(10.0))
                .h(px(10.0))
                .flex_none()
                .text_color(color),
        )
        .child(SharedString::from(if wide {
            badge.full
        } else {
            badge.short
        }));
    let detail = badge.detail.filter(|_| wide).map(|detail| {
        div()
            .min_w(px(0.0))
            .flex_shrink(50.0)
            .overflow_hidden()
            .text_ellipsis()
            .whitespace_nowrap()
            .text_size(px(10.0))
            .text_color(hsla_alpha(theme.tab_inactive_foreground, 0.8))
            .child(SharedString::from(detail))
            .into_any_element()
    });
    std::iter::once(chip.into_any_element())
        .chain(detail)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LABEL: &str = "host:/srv/app/README.md";

    fn failed(kind: &str) -> RemotePush {
        RemotePush::Failed {
            kind: kind.into(),
            message: "host: 届かない / 確認する / ssh: 詳細".into(),
        }
    }

    fn done() -> RemotePush {
        RemotePush::Done {
            bytes: 3,
            verified: true,
            unsent_left: false,
        }
    }

    /// この保存は送れても、前の保存が送れずに残っていれば「保存しました」で隠さない（#3198）
    #[test]
    fn 前の保存が残っていれば送れた後も注意の色で出す() {
        let _guard = crate::ui_text::tests_support::lang_guard();
        let left = RemotePush::Done {
            bytes: 3,
            verified: true,
            unsent_left: true,
        };
        for dirty in [false, true] {
            let badge = remote_save_badge(Some(&left), false, dirty, LABEL).unwrap();
            assert_eq!(badge.tone, Tone::Unsent);
            assert_eq!(badge.full, text::preview_earlier_unsent());
            assert_ne!(badge.full, text::preview_unsent(), "いまの保存は送れている");
            assert_eq!(badge.short, text::preview_unsent_short());
            assert!(badge.tooltip.contains(text::preview_unsent_hint()));
        }
        assert!(left.leaves_earlier_save() && !done().leaves_earlier_save());
    }

    /// 送れていない 3 つの形（切断中の保存・競合・前の起動の残り）は、どれも注意の色で同じ文を出し、
    /// 理由が分かっていればツールチップの全文に入れる
    #[test]
    fn 送れていない形はどれも注意の色で同じ文を出す() {
        let _guard = crate::ui_text::tests_support::lang_guard();
        let refused = RemotePush::Stale {
            error: Some("host: 断られた / 確認する".into()),
        };
        for push in [
            failed("unreachable"),
            failed("conflict"),
            RemotePush::Stale { error: None },
            refused,
        ] {
            // 読み取り専用・未保存でも隠れない
            for (read_only, dirty) in [(false, false), (true, false), (false, true)] {
                let badge = remote_save_badge(Some(&push), read_only, dirty, LABEL)
                    .unwrap_or_else(|| panic!("{push:?} が出ない"));
                assert_eq!(badge.tone, Tone::Unsent, "{push:?}");
                assert_eq!(badge.full, text::preview_unsent(), "{push:?}");
                assert_eq!(badge.short, text::preview_unsent_short(), "{push:?}");
                assert!(badge.tooltip.starts_with(text::preview_unsent()));
                assert!(badge.tooltip.ends_with(text::preview_unsent_hint()));
                if let RemotePush::Failed { message, .. }
                | RemotePush::Stale {
                    error: Some(message),
                } = &push
                {
                    assert!(badge.tooltip.contains(message.as_str()), "{push:?}");
                }
            }
        }
    }

    /// 競合の理由は帯が出すので、見出しの補足では繰り返さない
    #[test]
    fn 競合の理由は見出しで繰り返さない() {
        let _guard = crate::ui_text::tests_support::lang_guard();
        let detail = |push| {
            remote_save_badge(Some(&push), false, false, LABEL)
                .unwrap()
                .detail
        };
        assert_eq!(detail(failed("conflict")), None);
        assert!(detail(failed("unreachable")).is_some_and(|d| d.contains("届かない")));
    }

    #[test]
    fn 途中と読み取り専用は控えめに出す() {
        let _guard = crate::ui_text::tests_support::lang_guard();
        let uploading =
            remote_save_badge(Some(&RemotePush::Uploading), false, true, LABEL).unwrap();
        assert_eq!(
            (uploading.tone, uploading.full),
            (Tone::Quiet, text::preview_pushing())
        );
        let read_only = remote_save_badge(None, true, false, LABEL).unwrap();
        assert_eq!(
            (read_only.tone, read_only.full),
            (Tone::Quiet, text::preview_read_only_short())
        );
        assert_eq!(read_only.tooltip, text::preview_read_only());
    }

    /// SSH 先が分からないことは注意の色で出し、抜け方（開き直す）まで縮まない札に書く。「送り直す」は出さない（#3208）
    #[test]
    fn ssh先が分からない写しは開き直すよう出す() {
        let _guard = crate::ui_text::tests_support::lang_guard();
        tako_core::i18n::set_lang(tako_core::i18n::Lang::Ja);
        let badge = origin_unknown_badge();
        assert_ne!(badge.tone, Tone::Unsent, "送り直しのボタンが出る");
        assert_eq!(badge.tooltip, text::preview_origin_unknown());
        // 幅で縮む補足へは分けない（抜け方から先に切れる）。狭いペインの文にも抜け方が残る
        assert_eq!(badge.detail, None);
        for shown in [badge.full, badge.short] {
            assert!(shown.contains("開き直してください"), "{shown}");
        }
    }

    /// 送れた後に打って未保存になったら「保存しました」を残さない
    #[test]
    fn 送れた印は未保存の間は出さない() {
        let _guard = crate::ui_text::tests_support::lang_guard();
        let saved = remote_save_badge(Some(&done()), false, false, LABEL).unwrap();
        assert_eq!(
            (saved.tone, saved.full),
            (Tone::Saved, text::preview_pushed())
        );
        assert_eq!(saved.detail.as_deref(), Some(LABEL));
        assert_eq!(remote_save_badge(Some(&done()), false, true, LABEL), None);
        assert_eq!(remote_save_badge(None, false, false, LABEL), None);
    }
}
