//! MCP 引数を制御プレーンの [`Request`] へ写す変換と入力検証。

use serde_json::Value;

use super::tools;
use crate::dispatch::Reason;
use crate::protocol::{Axis, Direction, Request};

/// `tako_setup` の答えの鍵（`setup::SetupAnswers` の最上位の欄。`undo` と一緒に来たら名指して断る。#2788）
const SETUP_ANSWER_KEYS: [&str; 11] = [
    "selected_agent",
    "provider_plans",
    "instruction_content",
    "profile",
    "projects",
    "orchestrator",
    "sleep_guard",
    "launch_agent",
    "config_share",
    "mod_ui",
    "install",
];

/// 前段の断りの文（#2365）。表示言語に従う（日英の正本は [`Reason::text_in`]）。
/// GUI の HTTP 経路は GUI の表示言語、stdio ブリッジは起動時に設定から決めた表示言語
fn missing(key: &str) -> String {
    Reason::Missing(key.to_string()).to_string()
}

fn required(key: &str) -> String {
    Reason::Required(key.to_string()).to_string()
}

/// ツール呼び出しを操作プロトコル（[`Request`]）へ写す。エラーは引数バリデーション失敗
pub(super) fn build_request(
    name: &str,
    args: &Value,
    caller: Option<u64>,
    caller_role: Option<&str>,
) -> Result<Request, String> {
    Ok(match name {
        "tako_list_panes" => Request::List,
        // #2731: 変化の出来事の購読（長ポーリング）。種類の検証は dispatch（`events::query_of`）の 1 か所
        "tako_events" => Request::Events {
            since: u64_arg(args, "since")?,
            kinds: str_vec_arg(args, "kinds")?.unwrap_or_default(),
            panes: u64_list_arg(args, "panes")?,
            wait_ms: u64_arg(args, "wait_ms")?,
        },
        "tako_split_pane" => {
            let tab = u64_arg(args, "tab")?;
            Request::Split {
                // tab 指定時は pane を使わない（タブのフォーカスペインを dispatch が解決）
                pane: if tab.is_some() {
                    None
                } else {
                    Some(target_pane(args, caller)?)
                },
                tab,
                direction: direction_arg(args)?,
                ratio: f32_arg(args, "ratio")?,
                command: str_vec_arg(args, "command")?.filter(|c| !c.is_empty()),
                cwd: pane_path_arg(args, "cwd")?,
                focus: bool_arg(args, "focus")?,
                // #3084: 相対の cwd の基準は呼び出し元（`pane` は分割元 = CLI は呼び手の cwd で絶対にする）
                base_pane: caller,
            }
        }
        // #2743: `keys` を渡すと文字の代わりに生のキーを名前で送る（ツールは増やさない。
        // 語彙は `tako_core::backend::key_name_bytes` の 1 か所 = 名前の検証は dispatch）
        "tako_send_input" if given(args, "keys") => {
            for other in ["text", "click", "attachments"] {
                if given(args, other) {
                    return Err(Reason::NotTogether("keys", other).to_string());
                }
            }
            if bool_arg(args, "await_prompt")? == Some(true) {
                return Err(Reason::NotTogether("keys", "await_prompt").to_string());
            }
            Request::SendKeys {
                pane: Some(required_u64(args, "pane")?),
                keys: str_vec_arg(args, "keys")?.ok_or_else(|| missing("keys"))?,
                tmux_session: str_arg(args, "tmux_session")?,
            }
        }
        // #1961: `click` を渡すと文字の代わりに左クリック（ツールは増やさない）
        "tako_send_input" if given(args, "click") => {
            if given(args, "text") {
                return Err(Reason::NotTogether("click", "text").to_string());
            }
            if given(args, "attachments") {
                return Err(Reason::NotTogether("click", "attachments").to_string());
            }
            let click = arg(args, "click")
                .and_then(Value::as_object)
                .ok_or_else(|| Reason::ClickShape.to_string())?;
            let cell = |key: &str| -> Result<usize, String> {
                click
                    .get(key)
                    .and_then(Value::as_u64)
                    .map(|n| n as usize)
                    .ok_or_else(|| Reason::ClickCell(key.to_string()).to_string())
            };
            Request::PaneClick {
                pane: Some(required_u64(args, "pane")?),
                row: cell("row")?,
                col: cell("col")?,
            }
        }
        "tako_send_input" => {
            // #2743: 添付だけなら text は省ける（本文は写した先のパスだけになる）
            let attachments = pane_paths_arg(args, "attachments")?.unwrap_or_default();
            let text = match str_arg(args, "text")? {
                Some(text) => text,
                None if !attachments.is_empty() => String::new(),
                None => return Err(missing("text")),
            };
            Request::Send {
                pane: Some(required_u64(args, "pane")?),
                text,
                newline: bool_arg(args, "newline")?.unwrap_or(true),
                tmux_session: str_arg(args, "tmux_session")?,
                await_prompt: bool_arg(args, "await_prompt")?.unwrap_or(false),
                // #2050: MCP は AI の送信 = 止めずに送って応答で警告するだけ（人の中継の印は付けない）
                paste_guard: None,
                attachments,
                // #3084: 相対の添付の基準は呼び出し元（`pane` は送り先 = CLI は呼び手の cwd で絶対にする）
                base_pane: caller,
            }
        }
        "tako_read_pane" => Request::Read {
            pane: Some(required_u64(args, "pane")?),
            lines: u64_arg(args, "lines")?.map(|n| n as usize),
            tmux_session: str_arg(args, "tmux_session")?,
        },
        "tako_links" => Request::Links {
            pane: u64_arg(args, "pane")?,
            text: str_arg(args, "text")?,
            cols: u64_arg(args, "cols")?.map(|n| n as usize),
            cwd: pane_path_arg(args, "cwd")?,
            // #3084: 相対の cwd の基準は呼び出し元（`pane` は読むペイン）
            base_pane: caller,
        },
        "tako_tmux_list" => Request::TmuxList {
            socket: str_arg(args, "socket")?,
        },
        "tako_tmux_cleanup" => Request::TmuxCleanup {
            socket: str_arg(args, "socket")?,
            servers: bool_arg(args, "servers")?.unwrap_or(false),
            apply: bool_arg(args, "apply")?.unwrap_or(false),
        },
        "tako_tmux_kill" => Request::TmuxKill {
            socket: str_arg(args, "socket")?,
            session: str_arg(args, "session")?.ok_or_else(|| missing("session"))?,
            window: u64_arg(args, "window")?.map(|n| n as u32),
        },
        "tako_tmux_resize" => Request::TmuxResize {
            socket: str_arg(args, "socket")?,
            session: str_arg(args, "session")?.ok_or_else(|| missing("session"))?,
            window: u64_arg(args, "window")?.map(|n| n as u32).unwrap_or(0),
            cols: u64_arg(args, "cols")?.map(|n| n as u32),
            rows: u64_arg(args, "rows")?.map(|n| n as u32),
            reset: bool_arg(args, "reset")?.unwrap_or(false),
        },
        "tako_tmux_select_window" => Request::TmuxSelectWindow {
            pane: Some(target_pane(args, caller)?),
            window: u64_arg(args, "window")?.ok_or_else(|| missing("window"))? as u32,
        },
        "tako_tmux_open" => Request::TmuxOpen {
            socket: str_arg(args, "socket")?,
            session: str_arg(args, "session")?.ok_or_else(|| missing("session"))?,
            window: u64_arg(args, "window")?.map(|n| n as u32),
            pane: Some(target_pane(args, caller)?),
            direction: direction_arg(args)?,
        },
        "tako_scroll_pane" => Request::Scroll {
            pane: Some(target_pane(args, caller)?),
            to: u64_arg(args, "to")?,
            delta: i64_arg(args, "delta")?.map(|n| n as i32),
        },
        "tako_focus_pane" => {
            let pane = u64_arg(args, "pane")?;
            let direction = direction_arg(args)?;
            if pane.is_none() && direction.is_none() {
                return Err(Reason::ExactlyOneOf("pane", "direction").to_string());
            }
            Request::Focus { pane, direction }
        }
        "tako_close_pane" => Request::Close {
            pane: Some(target_pane(args, caller)?),
            force: bool_arg(args, "force")?.unwrap_or(false),
            // #566: 「どのエージェントが閉じたか」をペインログへ残すための監査情報。
            // ツール引数ではなく接続時の role を使う（呼び出し側が名乗り直せない）
            caller_role: caller_role.map(str::to_string),
            // #2330: master が自分を閉じるのか別の master を閉じるのかを見分ける（接続時のペイン）
            caller_pane: caller,
        },
        "tako_resize_pane" => Request::Resize {
            pane: Some(target_pane(args, caller)?),
            axis: match str_arg(args, "axis")?.as_deref() {
                Some("x") => Axis::X,
                Some("y") => Axis::Y,
                _ => return Err(Reason::AxisXOrY.to_string()),
            },
            delta: f32_arg(args, "delta")?,
            share: f32_arg(args, "share")?,
        },
        "tako_equalize_layout" => {
            let tab = u64_arg(args, "tab")?;
            Request::Equalize {
                // tab 省略時は呼び出し元ペインからタブを解決する
                pane: if tab.is_none() {
                    Some(target_pane(args, caller)?)
                } else {
                    None
                },
                tab,
            }
        }
        "tako_set_title" => Request::Title {
            pane: Some(target_pane(args, caller)?),
            title: str_arg(args, "title")?,
            role: str_arg(args, "role")?,
        },
        "tako_rename_tab" => {
            let tab = u64_arg(args, "tab")?;
            Request::TabRename {
                pane: if tab.is_none() {
                    Some(target_pane(args, caller)?)
                } else {
                    None
                },
                tab,
                title: str_arg(args, "title")?.ok_or_else(|| missing("title"))?,
                source: str_arg(args, "source")?,
            }
        }
        "tako_pin_tab_title" => {
            let tab = u64_arg(args, "tab")?;
            Request::TabPinTitle {
                pane: if tab.is_none() {
                    Some(target_pane(args, caller)?)
                } else {
                    None
                },
                tab,
                pinned: bool_arg(args, "pinned")?,
            }
        }
        "tako_create_tab" => Request::TabNew {
            title: str_arg(args, "title")?,
            focus: bool_arg(args, "focus")?,
            // #3076: 相対は呼び出し元の cwd 基準（dispatch が解く）
            cwd: pane_path_arg(args, "cwd")?,
            pane: path_base(args, caller)?,
        },
        "tako_select_tab" => Request::TabSelect {
            tab: required_u64(args, "tab")?,
        },
        "tako_reorder_tab" => Request::TabReorder {
            tab: required_u64(args, "tab")?,
            index: required_u64(args, "index")? as usize,
        },
        "tako_window" => {
            let action = str_arg(args, "action")?.unwrap_or_else(|| "list".into());
            match action.as_str() {
                "list" => Request::WindowList,
                "new" => Request::WindowNew {
                    tab: u64_arg(args, "tab")?,
                },
                "close" => Request::WindowClose {
                    window: required_u64(args, "window")?,
                },
                "move-tab" => Request::WindowMoveTab {
                    tab: required_u64(args, "tab")?,
                    window: required_u64(args, "window")?,
                },
                "focus" => Request::WindowFocus {
                    window: required_u64(args, "window")?,
                },
                "minimize" => Request::WindowMinimize {
                    window: u64_arg(args, "window")?,
                },
                "maximize" => Request::WindowMaximize {
                    window: u64_arg(args, "window")?,
                },
                "restore" => Request::WindowRestore {
                    window: u64_arg(args, "window")?,
                },
                // #1442: CLI の `tako window move` / `resize` と 1:1
                "move" => Request::WindowMove {
                    window: u64_arg(args, "window")?,
                    x: required_f32(args, "x")?,
                    y: required_f32(args, "y")?,
                },
                "resize" => Request::WindowResize {
                    window: u64_arg(args, "window")?,
                    width: required_f32(args, "width")?,
                    height: required_f32(args, "height")?,
                },
                other => {
                    return Err(Reason::InvalidValue {
                        key: "action",
                        got: other.to_string(),
                        allowed: "list | new | close | move-tab | focus | \
                                  minimize | maximize | restore | move | resize"
                            .to_string(),
                    }
                    .to_string())
                }
            }
        }
        "tako_menu" => {
            let action = str_arg(args, "action")?.unwrap_or_else(|| "list".into());
            let needs = |key: &'static str| {
                Reason::ActionNeeds {
                    action: action.clone(),
                    key,
                }
                .to_string()
            };
            match action.as_str() {
                "list" => Request::MenuList,
                "open" => Request::MenuOpen {
                    menu: str_arg(args, "menu")?.ok_or_else(|| needs("menu"))?,
                },
                "close" => Request::MenuClose,
                "invoke" => Request::MenuInvoke {
                    path: str_arg(args, "path")?.ok_or_else(|| needs("path"))?,
                },
                other => {
                    return Err(Reason::InvalidValue {
                        key: "action",
                        got: other.to_string(),
                        allowed: "list | open | close | invoke".to_string(),
                    }
                    .to_string())
                }
            }
        }
        "tako_move_pane_to_tab" => {
            let new_tab = bool_arg(args, "new_tab")?.unwrap_or(false);
            Request::MovePane {
                pane: Some(target_pane(args, caller)?),
                tab: if new_tab { None } else { u64_arg(args, "tab")? },
                target: if new_tab {
                    None
                } else {
                    u64_arg(args, "target")?
                },
                direction: if new_tab { None } else { direction_arg(args)? },
                focus: bool_arg(args, "focus")?,
            }
        }
        "tako_auto_rename" => Request::AutoRename {
            enabled: bool_arg(args, "enabled")?,
        },
        "tako_port_detect" => Request::PortDetect {
            enabled: bool_arg(args, "enabled")?,
        },
        "tako_autosuggest" => Request::Autosuggest {
            enabled: bool_arg(args, "enabled")?,
            hint: bool_arg(args, "hint")?,
            tab: bool_arg(args, "tab")?,
        },
        // #1857: `reattach` は切替ではなくペイン 1 枚の操作なので別の要求へ振り分ける
        "tako_persist" => match u64_arg(args, "reattach")? {
            Some(pane) => {
                if bool_arg(args, "enabled")?.is_some() {
                    return Err(Reason::ReattachWithEnabled.to_string());
                }
                Request::BackendReattach { pane }
            }
            None => Request::Persist {
                enabled: bool_arg(args, "enabled")?,
            },
        },
        "tako_confirm_close" => Request::ConfirmClose {
            enabled: bool_arg(args, "enabled")?,
        },
        // #813: 一覧（all）のときは対象ペインを解決しない（呼び出し元が無くても引ける）。
        // #2112: network（全体の設定）も同じ
        "tako_limit_resume" => {
            let all = bool_arg(args, "all")?;
            let network = bool_arg(args, "network")?;
            Request::LimitResume {
                pane: if all == Some(true) || network.is_some() {
                    None
                } else {
                    Some(target_pane(args, caller)?)
                },
                enabled: bool_arg(args, "enabled")?,
                all,
                network,
            }
        }
        "tako_open_file" => Request::OpenFile {
            pane: Some(target_pane(args, caller)?),
            path: pane_path_arg(args, "path")?.ok_or_else(|| missing("path"))?,
            mode: match str_arg(args, "mode")?.as_deref() {
                None => None,
                Some("code") => Some(crate::protocol::PreviewModeWire::Code),
                Some("markdown") => Some(crate::protocol::PreviewModeWire::Markdown),
                Some(other) => {
                    return Err(Reason::InvalidValue {
                        key: "mode",
                        got: other.to_string(),
                        allowed: "code | markdown".to_string(),
                    }
                    .to_string())
                }
            },
            direction: direction_arg(args)?,
            focus: bool_arg(args, "focus")?,
            new_tab: bool_arg(args, "new_tab")?.unwrap_or(false),
            // #1676: 1 始まり。負値は `u64_arg` が「非負整数で指定する」で弾き、
            // 0 と丸めは dispatch（open_plan）が 1 実装で見る
            line: u64_arg(args, "line")?.map(|v| v as usize),
            column: u64_arg(args, "column")?.map(|v| v as usize),
        },
        // #1677: 基準ペインは閉じたペインの項目を開き直すときだけ使うので、
        // 呼び出し元が分からなくても失敗させない（dispatch がアクティブタブへ倒す）
        "tako_jump" => Request::Jump {
            action: str_arg(args, "action")?.unwrap_or_else(|| "list".to_string()),
            pane: u64_arg(args, "pane")?.or(caller),
            focus: bool_arg(args, "focus")?,
        },
        "tako_preview_view" => Request::PreviewView {
            pane: Some(target_pane(args, caller)?),
            zoom: f32_arg(args, "zoom")?,
            zoom_in: bool_arg(args, "zoom_in")?.unwrap_or(false),
            zoom_out: bool_arg(args, "zoom_out")?.unwrap_or(false),
            reset: bool_arg(args, "reset")?.unwrap_or(false),
            page: u64_arg(args, "page")?.map(|page| page as usize),
            pan_x: f32_arg(args, "pan_x")?,
            pan_y: f32_arg(args, "pan_y")?,
        },
        "tako_preview_outline" => Request::PreviewOutline {
            pane: Some(target_pane(args, caller)?),
            item: u64_arg(args, "item")?.map(|item| item as usize),
        },
        "tako_preview_link_list" => Request::PreviewLinkList {
            pane: Some(target_pane(args, caller)?),
        },
        "tako_preview_follow_link" => Request::PreviewFollowLink {
            pane: Some(target_pane(args, caller)?),
            index: u64_arg(args, "index")?.ok_or_else(|| missing("index"))? as usize,
        },
        "tako_preview_copy_code" => Request::PreviewCopyCode {
            pane: Some(target_pane(args, caller)?),
            index: u64_arg(args, "index")?.map(|index| index as usize),
        },
        "tako_chat_copy" => Request::ChatCopy {
            pane: Some(target_pane(args, caller)?),
            list: bool_arg(args, "list")?.unwrap_or(false),
            message: u64_arg(args, "message")?.map(|index| index as usize),
            code: u64_arg(args, "code")?.map(|index| index as usize),
            markdown: bool_arg(args, "markdown")?.unwrap_or(false),
        },
        "tako_preview_reload" => Request::PreviewReload {
            enabled: bool_arg(args, "enabled")?,
        },
        "tako_preview_cache" => Request::PreviewCache {
            max_mb: u64_arg(args, "max_mb")?,
        },
        "tako_scrollback" => Request::Scrollback {
            lines: u64_arg(args, "lines")?.map(|n| n as usize),
            // #1979: フォーカスの無いペインの再描画の上限（ツールは増やさない）
            unfocused_fps: u64_arg(args, "unfocused_fps")?
                .map(|n| u32::try_from(n).unwrap_or(u32::MAX)),
            // #1961: TUI への左クリックの転送（ツールは増やさない）
            mouse_forward: bool_arg(args, "mouse_forward")?,
        },
        // #1654: `command` を渡すと Tab / Shift+Tab / Enter と同じ編集（ツールは増やさない）。
        // #1759: `command: "type"` + `text` は文字の打鍵、`auto_close` は括弧の自動閉じの設定
        "tako_preview_edit" => match (str_arg(args, "command")?, bool_arg(args, "auto_close")?) {
            (Some(_), Some(_)) => {
                return Err(Reason::NotTogether("command", "auto_close").to_string())
            }
            (Some(command), None) => {
                if bool_arg(args, "enabled")?.is_some() {
                    return Err(Reason::NotTogether("command", "enabled").to_string());
                }
                Request::PreviewEditCommand {
                    pane: Some(target_pane(args, caller)?),
                    command,
                    text: str_arg(args, "text")?,
                    expected_version: u64_arg(args, "expected_version")?,
                }
            }
            (None, Some(enabled)) => {
                if bool_arg(args, "enabled")?.is_some() {
                    return Err(Reason::NotTogether("auto_close", "enabled").to_string());
                }
                Request::PreviewAutoClose {
                    enabled: Some(enabled),
                }
            }
            (None, None) => {
                if str_arg(args, "text")?.is_some() {
                    return Err(Reason::TextNeedsType.to_string());
                }
                Request::PreviewEdit {
                    pane: Some(target_pane(args, caller)?),
                    enabled: bool_arg(args, "enabled")?,
                }
            }
        },
        "tako_preview_apply" => Request::PreviewApply {
            pane: Some(target_pane(args, caller)?),
            text: str_arg(args, "text")?.ok_or_else(|| missing("text"))?,
        },
        "tako_preview_edit_range" => Request::PreviewEditRange {
            pane: Some(target_pane(args, caller)?),
            start_line: required_u64(args, "start_line")? as usize,
            start_col: u64_arg(args, "start_col")?.unwrap_or(0) as usize,
            end_line: required_u64(args, "end_line")? as usize,
            end_col: u64_arg(args, "end_col")?.unwrap_or(0) as usize,
            text: str_arg(args, "text")?.ok_or_else(|| missing("text"))?,
            expected_version: u64_arg(args, "expected_version")?,
        },
        "tako_preview_cursor" => Request::PreviewCursor {
            pane: Some(target_pane(args, caller)?),
            line: required_u64(args, "line")? as usize,
            col: u64_arg(args, "col")?.unwrap_or(0) as usize,
            select_to_line: u64_arg(args, "select_to_line")?.map(|n| n as usize),
            select_to_col: u64_arg(args, "select_to_col")?.map(|n| n as usize),
            expected_version: u64_arg(args, "expected_version")?,
        },
        "tako_preview_move" => Request::PreviewMove {
            pane: Some(target_pane(args, caller)?),
            movement: str_arg(args, "movement")?.ok_or_else(|| missing("movement"))?,
            select: bool_arg(args, "select")?.unwrap_or(false),
            expected_version: u64_arg(args, "expected_version")?,
        },
        "tako_preview_delete" => Request::PreviewDelete {
            pane: Some(target_pane(args, caller)?),
            motion: str_arg(args, "motion")?.ok_or_else(|| missing("motion"))?,
            expected_version: u64_arg(args, "expected_version")?,
        },
        // #1659: ツールを増やさず action で外部変更の後の逃げ道を表す
        // （overwrite = CLI の save --force / reload = edit reload / diff = edit diff）
        "tako_preview_save" => {
            let pane = Some(target_pane(args, caller)?);
            match str_arg(args, "action")?.as_deref() {
                None | Some("save") => Request::PreviewSave { pane, force: false },
                Some("overwrite") => Request::PreviewSave { pane, force: true },
                Some("reload") => Request::PreviewRevert { pane },
                Some("diff") => Request::PreviewDiff { pane },
                Some(other) => {
                    return Err(Reason::NotOneOf {
                        key: "action",
                        got: other.to_string(),
                        allowed: crate::dispatch::PREVIEW_SAVE_ACTIONS.join(" / "),
                    }
                    .to_string())
                }
            }
        }
        "tako_preview_undo" => Request::PreviewUndo {
            pane: Some(target_pane(args, caller)?),
        },
        "tako_preview_redo" => Request::PreviewRedo {
            pane: Some(target_pane(args, caller)?),
        },
        "tako_preview_search" => Request::PreviewSearch {
            pane: Some(target_pane(args, caller)?),
            query: str_arg(args, "query")?,
            direction: str_arg(args, "direction")?,
            case_sensitive: bool_arg(args, "case_sensitive")?,
            whole_word: bool_arg(args, "whole_word")?,
            visible: bool_arg(args, "visible")?,
        },
        // #1694: ワークスペース横断検索。pane は探す範囲（そのタブのツリーのルート）と open の起点で、
        // 省略は呼び出し元（呼び出し元も無ければ dispatch がフォーカスへ倒す）
        "tako_search" => Request::WorkspaceSearch {
            action: str_arg(args, "action")?.unwrap_or_else(|| "search".into()),
            query: str_arg(args, "query")?,
            path: pane_path_arg(args, "path")?,
            pane: path_base(args, caller)?,
            regex: bool_arg(args, "regex")?,
            case_sensitive: bool_arg(args, "case_sensitive")?,
            show: bool_arg(args, "show")?,
            limit: u64_arg(args, "limit")?.map(|n| n as usize),
            item: u64_arg(args, "item")?.map(|n| n as usize),
            focus: bool_arg(args, "focus")?,
            // #2045: 置換（action=replace / undo）。confirm が無ければプレビューだけ
            replacement: str_arg(args, "replacement")?,
            file: str_arg(args, "file")?,
            confirm: bool_arg(args, "confirm")?,
        },
        "tako_preview_replace" => Request::PreviewReplace {
            pane: Some(target_pane(args, caller)?),
            query: str_arg(args, "query")?.ok_or_else(|| missing("query"))?,
            replacement: str_arg(args, "replacement")?.ok_or_else(|| missing("replacement"))?,
            all: bool_arg(args, "all")?,
            case_sensitive: bool_arg(args, "case_sensitive")?,
            whole_word: bool_arg(args, "whole_word")?,
        },
        "tako_preview_autosave" => Request::PreviewAutosave {
            pane: Some(target_pane(args, caller)?),
            enabled: bool_arg(args, "enabled")?,
        },
        "tako_preview_changelog" => Request::PreviewChangelog {
            pane: Some(target_pane(args, caller)?),
            enabled: bool_arg(args, "enabled")?,
            max_count: u64_arg(args, "max_count")?.map(|v| v as usize),
            expand: str_arg(args, "expand")?,
        },
        "tako_file_op" => {
            let op_str = str_arg(args, "op")?.ok_or_else(|| missing("op"))?;
            let op = match op_str.as_str() {
                "copy_absolute_path" => crate::protocol::FileOpKind::CopyAbsolutePath,
                "copy_relative_path" => crate::protocol::FileOpKind::CopyRelativePath,
                "reveal" => crate::protocol::FileOpKind::Reveal,
                "open_terminal" => crate::protocol::FileOpKind::OpenTerminal,
                "rename" => crate::protocol::FileOpKind::Rename,
                "create_file" => crate::protocol::FileOpKind::CreateFile,
                "create_dir" => crate::protocol::FileOpKind::CreateDir,
                "trash" => crate::protocol::FileOpKind::Trash,
                "open_default" => crate::protocol::FileOpKind::OpenDefault,
                "open_with" => crate::protocol::FileOpKind::OpenWith,
                "open_in_tako" => crate::protocol::FileOpKind::OpenInTako,
                "move" => crate::protocol::FileOpKind::Move,
                "copy" => crate::protocol::FileOpKind::Copy,
                "clipboard_copy" => crate::protocol::FileOpKind::ClipboardCopy,
                "clipboard_cut" => crate::protocol::FileOpKind::ClipboardCut,
                "clipboard" => crate::protocol::FileOpKind::Clipboard,
                "paste" => crate::protocol::FileOpKind::Paste,
                "paste_move" => crate::protocol::FileOpKind::PasteMove,
                "copy_progress" => crate::protocol::FileOpKind::CopyProgress,
                "copy_cancel" => crate::protocol::FileOpKind::CopyCancel,
                other => {
                    return Err(Reason::InvalidValueBare {
                        key: "op",
                        got: other.to_string(),
                    }
                    .to_string())
                }
            };
            // #3076: path / paths / dest の相対は `pane`（省略は呼び出し元）の cwd 基準（dispatch が解く）
            // #1867: paths = まとめて（ツリーの複数選択と同じ 1 要求。扱える op の判定は dispatch）
            if let Some(paths) = pane_paths_arg(args, "paths")? {
                return Ok(Request::FileOpMany {
                    op,
                    paths,
                    dest: pane_path_arg(args, "dest")?,
                    pane: path_base(args, caller)?,
                });
            }
            let path = match op {
                // #1867: 進み具合・取り消しはパスを取らない
                crate::protocol::FileOpKind::CopyProgress
                | crate::protocol::FileOpKind::CopyCancel => {
                    pane_path_arg(args, "path")?.unwrap_or_default()
                }
                _ => pane_path_arg(args, "path")?.ok_or_else(|| Reason::PathOrPaths.to_string())?,
            };
            Request::FileOp {
                op,
                path,
                name: str_arg(args, "name")?,
                pane: match op {
                    crate::protocol::FileOpKind::OpenTerminal
                    | crate::protocol::FileOpKind::CopyRelativePath
                    // #1182: 分割元 = 開き先の決定に使う
                    | crate::protocol::FileOpKind::OpenInTako => Some(target_pane(args, caller)?),
                    // #3076: 残りの op では相対パスの基準だけ（無くても断らない = 絶対パスなら要らない）
                    _ => path_base(args, caller)?,
                },
                // #1834 / #1860: 移動先・貼り付け先のフォルダ（必須かどうかの判定は dispatch の 1 か所）
                dest: pane_path_arg(args, "dest")?,
            }
        }
        "tako_git_log" => Request::GitLog {
            pane: Some(target_pane(args, caller)?),
            max_count: u64_arg(args, "max_count")?.map(|n| n as usize),
        },
        "tako_git_diff" => Request::GitDiff {
            pane: Some(target_pane(args, caller)?),
            target: str_arg(args, "target")?,
        },
        "tako_git_show" => Request::GitShow {
            pane: Some(target_pane(args, caller)?),
            hash: str_arg(args, "hash")?.ok_or_else(|| missing("hash"))?,
            file: str_arg(args, "file")?,
        },
        "tako_git_commit" => Request::GitCommit {
            pane: Some(target_pane(args, caller)?),
            message: str_arg(args, "message")?.ok_or_else(|| missing("message"))?,
            all: bool_arg(args, "all")?.unwrap_or(false),
        },
        "tako_git_pull" => Request::GitPull {
            pane: Some(target_pane(args, caller)?),
        },
        "tako_git_push" => Request::GitPush {
            pane: Some(target_pane(args, caller)?),
        },
        "tako_git_stage" => Request::GitStage {
            pane: Some(target_pane(args, caller)?),
            paths: str_array_arg(args, "paths"),
        },
        "tako_git_unstage" => Request::GitUnstage {
            pane: Some(target_pane(args, caller)?),
            paths: str_array_arg(args, "paths"),
        },
        "tako_git_checkout" => Request::GitCheckout {
            pane: Some(target_pane(args, caller)?),
            branch: str_arg(args, "branch")?.ok_or_else(|| missing("branch"))?,
            confirm: bool_arg(args, "confirm")?.unwrap_or(false),
        },
        "tako_git_branch_create" => Request::GitBranchCreate {
            pane: Some(target_pane(args, caller)?),
            name: str_arg(args, "name")?.ok_or_else(|| missing("name"))?,
            start_point: str_arg(args, "start_point")?,
            checkout: bool_arg(args, "checkout")?,
        },
        "tako_git_merge" => Request::GitMerge {
            pane: Some(target_pane(args, caller)?),
            branch: str_arg(args, "branch")?.ok_or_else(|| missing("branch"))?,
            confirm: bool_arg(args, "confirm")?.unwrap_or(false),
            no_ff: bool_arg(args, "no_ff")?.unwrap_or(false),
        },
        "tako_git_merge_abort" => Request::GitMergeAbort {
            pane: Some(target_pane(args, caller)?),
        },
        "tako_git_conflicts" => Request::GitConflicts {
            pane: Some(target_pane(args, caller)?),
        },
        "tako_git_resolve_agent" => Request::GitResolveAgent {
            pane: Some(target_pane(args, caller)?),
            agent: str_arg(args, "agent")?,
            tab: u64_arg(args, "tab")?,
        },
        "tako_background_pane" => {
            let tab = u64_arg(args, "tab")?;
            Request::Background {
                pane: if tab.is_some() {
                    None
                } else {
                    Some(target_pane(args, caller)?)
                },
                tab,
            }
        }
        "tako_foreground_pane" => {
            // #1487: tab 指定はタブ単位の復帰（pane と排他）
            let tab = u64_arg(args, "tab")?;
            Request::Foreground {
                pane: if tab.is_some() {
                    u64_arg(args, "pane")?
                } else {
                    Some(required_u64(args, "pane")?)
                },
                tab,
                target: u64_arg(args, "target")?,
                direction: direction_arg(args)?,
            }
        }
        "tako_background_list" => Request::BackgroundList,
        "tako_background_kill" => Request::BackgroundKill {
            pane: required_u64(args, "pane")?,
        },
        "tako_panel" => Request::Panel {
            visible: bool_arg(args, "visible")?,
            width: f32_arg(args, "width")?,
            view: match str_arg(args, "view")?.as_deref() {
                None => None,
                // 正式値は GUI のタブ表示名と 1:1、旧称 tmux も後方互換で受理する（#553）
                Some(v) => match crate::protocol::PanelViewWire::parse(v) {
                    Some(view) => Some(view),
                    None => return Err(Reason::InvalidPanelView(v.to_string()).to_string()),
                },
            },
            filetree: bool_arg(args, "filetree")?,
            sidebar_width: f32_arg(args, "sidebar_width")?,
            show_hidden: bool_arg(args, "show_hidden")?,
        },
        "tako_collapse_tab" => Request::CollapseTab {
            pane: u64_arg(args, "pane")?.or(caller),
            tab: u64_arg(args, "tab")?,
            collapsed: bool_arg(args, "collapsed")?,
        },
        "tako_pin_preview" => {
            let group_tab = u64_arg(args, "group_tab")?;
            Request::Pin {
                // group_tab 指定時は pane を補完しない（排他）
                pane: if group_tab.is_some() {
                    None
                } else {
                    u64_arg(args, "pane")?.or(caller)
                },
                group_tab,
                pinned: bool_arg(args, "pinned")?,
            }
        }
        "tako_check_health" => Request::CheckHealth,
        "tako_queue" => Request::Queue {
            action: str_arg(args, "action")?,
            job: None,
            id: u64_arg(args, "id")?,
            // #1996: 呼び出し元のペインで補わない（受付番号と排他。明示したときだけ）
            pane: u64_arg(args, "pane")?,
            priority: str_arg(args, "priority")?,
            limits: match arg(args, "limits") {
                None => None,
                Some(v) => Some(
                    serde_json::from_value(v.clone())
                        .map_err(|e| Reason::CannotParse("limits", e.to_string()).to_string())?,
                ),
            },
        },
        "tako_setup_mcp" => Request::SetupMcp {
            scope: str_arg(args, "scope")?,
            pane: u64_arg(args, "pane")?.or(caller),
            agent: str_arg(args, "agent")?,
        },
        "tako_video_playback" => Request::VideoPlayback {
            pane: Some(target_pane(args, caller)?),
            action: str_arg(args, "action")?.ok_or_else(|| missing("action"))?,
        },
        "tako_video_seek" => Request::VideoSeek {
            pane: Some(target_pane(args, caller)?),
            seconds: f64_arg(args, "seconds")?.ok_or_else(|| missing("seconds"))?,
        },
        "tako_video_volume" => Request::VideoVolume {
            pane: Some(target_pane(args, caller)?),
            volume: f64_arg(args, "volume")?.ok_or_else(|| missing("volume"))?,
        },
        "tako_orchestrator_projects" => Request::OrchestratorProjects {
            action: str_arg(args, "action")?.unwrap_or_else(|| "list".into()),
            key: str_arg(args, "key")?,
            cwd: pane_path_arg(args, "cwd")?,
            description: str_arg(args, "description")?,
            // #2412: 1 つの名前は文字列でも受ける（配列の外し忘れで断らない）
            servers: command_array_arg(args, "servers")?,
            // #3084: add の相対の cwd の基準は呼び出し元（絶対にしてから projects.yaml へ保存する）
            base_pane: caller,
        },
        // #1453: 走っている master を専用プロファイルへその場で寄せる
        "tako_orchestrator_adopt" => Request::OrchestratorAdopt {
            name: str_arg(args, "name")?.ok_or_else(|| Reason::AdoptNameMissing.to_string())?,
            pane: u64_arg(args, "pane")?.or(caller),
            caller_role: caller_role.map(str::to_string),
            caller_pid: None,
        },
        "tako_orchestrator_profiles" => Request::OrchestratorProfiles {
            action: str_arg(args, "action")?.unwrap_or_else(|| "list".into()),
            name: str_arg(args, "name")?,
            kind: str_arg(args, "kind")?,
            from: str_arg(args, "from")?,
            projects: str_vec_arg(args, "projects")?,
            clear_projects: bool_arg(args, "clear_projects")?.unwrap_or(false),
            cwd: str_arg(args, "cwd")?,
            clear_cwd: bool_arg(args, "clear_cwd")?.unwrap_or(false),
            model: str_arg(args, "model")?,
            master_agent: str_arg(args, "master_agent")?,
            clear_master_agent: bool_arg(args, "clear_master_agent")?.unwrap_or(false),
            worker_model: str_arg(args, "worker_model")?,
            effort: str_arg(args, "effort")?,
            worker_effort: str_arg(args, "worker_effort")?,
            clear_model: bool_arg(args, "clear_model")?.unwrap_or(false),
            clear_worker_model: bool_arg(args, "clear_worker_model")?.unwrap_or(false),
            worker_agent: str_arg(args, "worker_agent")?,
            clear_worker_agent: bool_arg(args, "clear_worker_agent")?.unwrap_or(false),
            agent: str_arg(args, "agent")?,
            agent_model: str_arg(args, "agent_model")?,
            clear_agent_model: bool_arg(args, "clear_agent_model")?.unwrap_or(false),
            agent_effort: str_arg(args, "agent_effort")?,
            clear_agent_effort: bool_arg(args, "clear_agent_effort")?.unwrap_or(false),
            agent_skip_permissions: bool_arg(args, "agent_skip_permissions")?,
            agent_args: str_vec_arg(args, "agent_args")?,
            worker_model_policy: str_arg(args, "worker_model_policy")?,
            tab_naming_convention: str_arg(args, "tab_naming_convention")?,
            env_set: str_vec_arg(args, "env_set")?,
            env_unset: str_vec_arg(args, "env_unset")?,
            master_account: str_arg(args, "master_account")?,
            clear_master_account: bool_arg(args, "clear_master_account")?.unwrap_or(false),
            worker_account: str_arg(args, "worker_account")?,
            clear_worker_account: bool_arg(args, "clear_worker_account")?.unwrap_or(false),
            ctx_threshold: u64_arg(args, "ctx_threshold")?.map(|v| v as u32),
            clear_ctx_threshold: bool_arg(args, "clear_ctx_threshold")?.unwrap_or(false),
            auto_handoff: bool_arg(args, "auto_handoff")?,
            clear_auto_handoff: bool_arg(args, "clear_auto_handoff")?.unwrap_or(false),
            limit_resume: bool_arg(args, "limit_resume")?,
            clear_limit_resume: bool_arg(args, "clear_limit_resume")?.unwrap_or(false),
            bypass_sandbox: bool_arg(args, "bypass_sandbox")?,
            remote_control: bool_arg(args, "remote_control")?,
        },
        "tako_orchestrator_accounts" => Request::OrchestratorAccounts {
            action: str_arg(args, "action")?.ok_or_else(|| missing("action"))?,
            name: str_arg(args, "name")?,
            config_dir: str_arg(args, "config_dir")?,
            inherit: bool_arg(args, "inherit")?,
            description: str_arg(args, "description")?,
            default_model: str_arg(args, "default_model")?,
            default_effort: str_arg(args, "default_effort")?,
        },
        "tako_orchestrator_layout" => Request::OrchestratorLayout {
            policy: str_arg(args, "policy")?,
            master_ratio: f64_arg(args, "master_ratio")?.map(|v| v as f32),
            algorithm: str_arg(args, "algorithm")?,
            min_worker_cols: u64_arg(args, "min_worker_cols")?
                .map(|v| v.min(u64::from(u16::MAX)) as u16),
            auto_shrink_font: bool_arg(args, "auto_shrink_font")?,
            min_worker_font_scale: f64_arg(args, "min_worker_font_scale")?.map(|v| v as f32),
        },
        // #1516: `pane` の明示指定は「そのペインは何か」という名指し。呼び出し元の
        // 手掛かり（session の caller_pane / caller_role）を混ぜない（正本 1 本）
        "tako_orchestrator_self" => Request::orchestrator_self(
            u64_arg(args, "pane")?,
            caller,
            caller_role.map(str::to_string),
            u64_arg(args, "caller_pid")?.map(|v| v as u32),
        ),
        "tako_orchestrator_handoff" => Request::OrchestratorHandoff {
            pane: u64_arg(args, "pane")?.or(caller),
            caller_role: caller_role.map(str::to_string),
            tab: u64_arg(args, "tab")?,
            caller_pid: u64_arg(args, "caller_pid")?.map(|v| v as u32),
            // #915: 明示指定は推定より優先される（省略時はプロファイル担当 + 稼働 worker）
            projects: match str_array_arg(args, "projects") {
                v if v.is_empty() => None,
                v => Some(v),
            },
        },
        "tako_orchestrator_handoffs" => Request::OrchestratorHandoffFiles {
            action: str_arg(args, "action")?.ok_or_else(|| missing("action"))?,
            project: str_arg(args, "project")?,
            profile: str_arg(args, "profile")?,
            content: str_arg(args, "content")?,
        },
        "tako_orchestrator_spawn" => {
            let pane = u64_arg(args, "pane")?;
            let tab = u64_arg(args, "tab")?;
            let resolved_pane = if pane.is_some() {
                pane
            } else if tab.is_some() {
                None
            } else {
                caller
            };
            let resolved_tab = if pane.is_some() { None } else { tab };
            if resolved_pane.is_none() && resolved_tab.is_none() {
                return Err(Reason::EitherOf("pane", "tab").to_string());
            }
            Request::OrchestratorSpawn {
                project: str_arg(args, "project")?.ok_or_else(|| missing("project"))?,
                prompt: str_arg(args, "prompt")?.ok_or_else(|| missing("prompt"))?,
                label: str_arg(args, "label")?,
                model: str_arg(args, "model")?,
                effort: str_arg(args, "effort")?,
                pane: resolved_pane,
                tab: resolved_tab,
                caller_role: caller_role.map(str::to_string),
                agent: str_arg(args, "agent")?,
                caller_pid: u64_arg(args, "caller_pid")?.map(|v| v as u32),
                task_type: str_arg(args, "task_type")?,
                account: str_arg(args, "account")?,
                limit_resume: bool_arg(args, "limit_resume")?,
            }
        }
        "tako_orchestrator_report" => Request::OrchestratorReport {
            pane_id: u64_arg(args, "pane_id")?,
            lines: u64_arg(args, "lines")?.map(|v| v as usize),
            messages: u64_arg(args, "messages")?.map(|v| v as usize),
            worker: str_arg(args, "worker")?,
        },
        "tako_orchestrator_worker_status" => Request::OrchestratorWorkerStatus {
            pane_id: u64_arg(args, "pane_id")?,
            session_id: str_arg(args, "session_id")?,
            tmux_session: str_arg(args, "tmux_session")?,
            worker: str_arg(args, "worker")?,
        },
        "tako_orchestrator_workers" => Request::OrchestratorWorkers {
            all: bool_arg(args, "all")?,
        },
        "tako_orchestrator_run_status" => Request::OrchestratorRunStatus {
            run_id: str_arg(args, "run_id")?,
        },
        "tako_orchestrator_run_result" => Request::OrchestratorRunResult {
            run_id: str_arg(args, "run_id")?.ok_or_else(|| missing("run_id"))?,
        },
        "tako_orchestrator_respond" => Request::OrchestratorRespond {
            pane_id: required_u64(args, "pane_id")?,
            // #748: choice 省略 = 送信せず構造だけ返す（下見）
            choice: str_arg(args, "choice")?,
            caller_role: caller_role.map(str::to_string),
        },
        "tako_orchestrator_supervisor" => Request::OrchestratorSupervisor {
            action: str_arg(args, "action")?.ok_or_else(|| missing("action"))?,
            mode: str_arg(args, "mode")?,
            auto_resume_dead: bool_arg(args, "auto_resume_dead")?,
            max_retries: u64_arg(args, "max_retries")?.map(|v| v as u32),
            lines: u64_arg(args, "lines")?.map(|v| v as usize),
        },
        "tako_orchestrator_ledger" => Request::OrchestratorLedger {
            action: str_arg(args, "action")?.ok_or_else(|| missing("action"))?,
            id: str_arg(args, "id")?,
            outcome: str_arg(args, "outcome")?,
            rounds: u64_arg(args, "rounds")?.map(|v| v as u32),
            note: str_arg(args, "note")?,
            project: str_arg(args, "project")?,
            task_type: str_arg(args, "task_type")?,
            limit: u64_arg(args, "limit")?.map(|v| v as usize),
        },
        "tako_remote_start" => Request::RemoteStart {},
        "tako_remote_stop" => Request::RemoteStop {
            force: bool_arg(args, "force")?.unwrap_or(false),
        },
        "tako_remote_status" => Request::RemoteStatus,
        "tako_remote_agents" => Request::RemoteAgents,
        "tako_remote_messages" => Request::RemoteMessages {
            session_id: str_arg(args, "session_id")?.ok_or_else(|| missing("session_id"))?,
            tail: u64_arg(args, "tail")?.map(|n| n as usize),
        },
        "tako_remote_devices" => Request::RemoteDevices {
            action: str_arg(args, "action")?.ok_or_else(|| {
                Reason::MissingHint {
                    key: "action",
                    hint: "list / revoke / role",
                }
                .to_string()
            })?,
            device_id: str_arg(args, "device_id")?,
            role: str_arg(args, "role")?,
        },
        "tako_remote_shortcuts" => Request::RemoteShortcuts {
            action: str_arg(args, "action")?.unwrap_or_else(|| "list".to_string()),
            path: str_arg(args, "path")?,
            name: str_arg(args, "name")?,
        },
        "tako_lsp_server" => Request::LspServer {
            action: str_arg(args, "action")?.unwrap_or_else(|| "status".to_string()),
            name: str_arg(args, "name")?,
            // #2035: action=options の上書き（オブジェクト以外は断る）
            set: match arg(args, "set") {
                None => None,
                Some(Value::Object(map)) => Some(map.clone()),
                Some(_) => return Err(Reason::SetNotObject.to_string()),
            },
        },
        // #1679 / #1680 / #1683 / #1682 / #1681 / #1686: 言語機能の 1 ツール。action ごとに型のある要求へ振り分ける
        // （省略は LSP_FEATURE_ACTIONS の先頭 = diagnostics）
        "tako_lsp" => match str_arg(args, "action")?
            .as_deref()
            .unwrap_or(crate::dispatch::LSP_FEATURE_ACTIONS[0])
        {
            "diagnostics" => Request::LspDiagnostics {
                pane: u64_arg(args, "pane")?,
                severity: str_arg(args, "severity")?,
            },
            // #1683: 範囲は 4 つそろえて指定する（一部だけは黙って全体へ倒さずに拒否する）
            crate::dispatch::LSP_FORMAT_ACTION => Request::LspFormat {
                pane: Some(target_pane(args, caller)?),
                range: lsp_format_range(args)?,
            },
            crate::dispatch::LSP_FORMAT_ON_SAVE_ACTION => Request::LspFormatOnSave {
                enabled: bool_arg(args, "enabled")?,
            },
            // #1682: 補完（位置は定義ジャンプと同じ。choice は候補の番号 = 確定する）
            crate::dispatch::LSP_COMPLETION_ACTION => Request::LspCompletion {
                pane: Some(target_pane(args, caller)?),
                line: required_u64(args, "line")? as usize,
                column: required_u64(args, "column")? as usize,
                limit: u64_arg(args, "limit")?.map(|n| n as usize),
                choice: u64_arg(args, "choice")?.map(|n| n as usize),
                resolve: bool_arg(args, "resolve")?,
            },
            // #1684: 右クリックメニューの LSP 項目（位置は定義ジャンプと同じ）
            crate::dispatch::LSP_MENU_ACTION => Request::LspMenu {
                pane: Some(target_pane(args, caller)?),
                line: required_u64(args, "line")? as usize,
                column: required_u64(args, "column")? as usize,
            },
            // #1681: ホバー（位置は定義ジャンプと同じ。show で GUI にカードも出す）。
            // #1893: limit は本文の字数の上限（0 = 全文。CLI の --full / --limit）
            crate::dispatch::LSP_HOVER_ACTION => Request::LspHover {
                pane: Some(target_pane(args, caller)?),
                line: required_u64(args, "line")? as usize,
                column: required_u64(args, "column")? as usize,
                show: bool_arg(args, "show")?,
                limit: u64_arg(args, "limit")?.map(|n| n as usize),
            },
            // #1686: 名前の変更（位置は定義ジャンプと同じ。既定は dry-run・confirm で当てる = #496 の作法）
            crate::dispatch::LSP_RENAME_ACTION => Request::LspRename {
                pane: Some(target_pane(args, caller)?),
                line: required_u64(args, "line")? as usize,
                column: required_u64(args, "column")? as usize,
                new_name: str_arg(args, "new_name")?.ok_or_else(|| {
                    Reason::ActionMustGive {
                        action: crate::dispatch::LSP_RENAME_ACTION,
                        key: "new_name",
                    }
                    .to_string()
                })?,
                confirm: bool_arg(args, "confirm")?.unwrap_or(false),
            },
            // #1685: 参照・階層（位置は定義ジャンプと同じ。show で右パネルにも出す）
            action if tako_core::lsp::xref::XrefKind::parse(action).is_some() => Request::LspXref {
                action: action.to_string(),
                pane: Some(target_pane(args, caller)?),
                line: required_u64(args, "line")? as usize,
                column: required_u64(args, "column")? as usize,
                show: bool_arg(args, "show")?,
                limit: u64_arg(args, "limit")?.map(|n| n as usize),
            },
            // #1685: 保持している結果の読み書き。pane は結果を問い合わせたペインで、省略は
            // 右パネルの結果（最後に出した結果）= 呼び出し元では埋めない（AI 自身のペインは結果を持たない）
            action if crate::dispatch::LSP_RESULT_ACTIONS.contains(&action) => {
                Request::LspResults {
                    action: action.to_string(),
                    pane: u64_arg(args, "pane")?,
                    item: u64_arg(args, "item")?.map(|n| n as usize),
                    open: str_arg(args, "open")?,
                    focus: bool_arg(args, "focus")?,
                    limit: u64_arg(args, "limit")?.map(|n| n as usize),
                }
            }
            action if tako_core::lsp::goto::GotoKind::parse(action).is_some() => Request::LspGoto {
                action: action.to_string(),
                pane: Some(target_pane(args, caller)?),
                line: required_u64(args, "line")? as usize,
                column: required_u64(args, "column")? as usize,
                open: str_arg(args, "open")?,
                choice: u64_arg(args, "choice")?.map(|n| n as usize),
                focus: bool_arg(args, "focus")?,
            },
            other => {
                return Err(Reason::InvalidValue {
                    key: "action",
                    got: other.to_string(),
                    allowed: crate::dispatch::LSP_FEATURE_ACTIONS.join(" / "),
                }
                .to_string())
            }
        },
        "tako_remote_setup" => Request::RemoteSetup {
            action: str_arg(args, "action")?.ok_or_else(|| {
                Reason::MissingHint {
                    key: "action",
                    hint: "check / run",
                }
                .to_string()
            })?,
            answers: arg(args, "answers").cloned(),
        },
        "tako_remote_scrollback" => Request::RemoteScrollback {
            pane_id: str_arg(args, "pane_id")?
                .ok_or_else(|| missing("pane_id"))?
                .to_string(),
            lines: u64_arg(args, "lines")?.map(|n| n as u32),
        },
        "tako_web" => {
            let action = str_arg(args, "action")?
                .ok_or_else(|| required("action"))?
                .to_string();
            // 分割系（open / show）だけ、基準ペイン省略時に呼び出し元を分割元とする。
            // 対象指定系で caller を埋めると「AI 自身のペイン」を対象と誤解するため埋めない
            let pane = match action.as_str() {
                "open" | "show" => u64_arg(args, "pane")?.or(caller),
                _ => u64_arg(args, "pane")?,
            };
            Request::Web {
                action,
                url: str_arg(args, "url")?.map(|s| s.to_string()),
                id: u64_arg(args, "id")?,
                pane,
                direction: direction_arg(args)?,
                to: str_arg(args, "to")?.map(|s| s.to_string()),
                js: str_arg(args, "js")?.map(|s| s.to_string()),
                token: u64_arg(args, "token")?,
                focus: bool_arg(args, "focus")?,
            }
        }
        "tako_update" => Request::Update {
            action: str_arg(args, "action")?.map(|s| s.to_string()),
            channel: str_arg(args, "channel")?.map(|s| s.to_string()),
        },
        "tako_fda" => Request::Fda {
            action: str_arg(args, "action")?.map(|s| s.to_string()),
        },
        "tako_sleep_guard" => Request::SleepGuard {
            action: str_arg(args, "action")?.map(|s| s.to_string()),
            mode: str_arg(args, "mode")?.map(|s| s.to_string()),
            power_condition: str_arg(args, "power_condition")?.map(|s| s.to_string()),
            lid_sleep_mode: str_arg(args, "lid_sleep_mode")?.map(|s| s.to_string()),
            lid_power_condition: str_arg(args, "lid_power_condition")?.map(|s| s.to_string()),
            lid_battery_floor: i64_arg(args, "lid_battery_floor")?,
        },
        "tako_theme" => Request::Theme {
            action: str_arg(args, "action")?.map(|s| s.to_string()),
            mode: str_arg(args, "mode")?.map(|s| s.to_string()),
            target: str_arg(args, "target")?.map(|s| s.to_string()),
            key: str_arg(args, "key")?.map(|s| s.to_string()),
            value: str_arg(args, "value")?.map(|s| s.to_string()),
            name: str_arg(args, "name")?.map(|s| s.to_string()),
            font_family: str_arg(args, "font_family")?.map(|s| s.to_string()),
            font_size: str_arg(args, "font_size")?.and_then(|s| s.parse::<f32>().ok()),
        },
        // #1067: mode 省略 = 下見（何も起こさない）
        "tako_session_restart" => Request::SessionRestart {
            pane: Some(target_pane(args, caller)?),
            mode: str_arg(args, "mode")?,
        },
        "tako_stale_binary" => Request::StaleBinary {
            action: str_arg(args, "action")?.map(|s| s.to_string()),
            pane: u64_arg(args, "pane")?,
        },
        "tako_migrate" => Request::Migrate {
            action: str_arg(args, "action")?.map(|s| s.to_string()),
            schema: str_arg(args, "schema")?.map(|s| s.to_string()),
        },
        "tako_welcome" => Request::Welcome {
            action: str_arg(args, "action")?.map(|s| s.to_string()),
        },
        "tako_show_command" => {
            let action = str_arg(args, "action")?.map(|s| s.to_string());
            let card = u64_arg(args, "card")?;
            // #1958: pane 省略時は呼び出し元（= 自分の会話ペイン。カタログの説明どおり）。
            // card 指定の list / copy / run / dismiss は dispatch がカードの所在ペインを引くので
            // 埋めない（呼び出し元を混ぜると別ペインのカードを呼び出し元のものと取り違える）
            let pane = match action.as_deref().unwrap_or("show") {
                "show" => Some(target_pane(args, caller)?),
                _ if card.is_none() => u64_arg(args, "pane")?.or(caller),
                _ => u64_arg(args, "pane")?,
            };
            Request::ShowCommand {
                action,
                commands: command_array_arg(args, "commands")?,
                label: str_arg(args, "label")?.map(|s| s.to_string()),
                pane,
                card,
                index: u64_arg(args, "index")?.map(|i| i as usize),
                focus: bool_arg(args, "focus")?,
            }
        }
        "tako_config_share" => Request::ConfigShare {
            action: str_arg(args, "action")?.map(|s| s.to_string()),
            target: pane_path_arg(args, "target")?,
            path: pane_path_arg(args, "path")?,
            remote: str_arg(args, "remote")?.map(|s| s.to_string()),
            message: str_arg(args, "message")?.map(|s| s.to_string()),
            no_push: bool_arg(args, "no_push")?.unwrap_or(false),
            // #3084: 相対の path / target（ローカルのとき）の基準は呼び出し元
            base_pane: caller,
        },
        "tako_mod" => {
            let action = str_arg(args, "action")?;
            if let Some(a) = &action {
                if !crate::claude_mod::MCP_ACTIONS.contains(&a.as_str()) {
                    return Err(Reason::ModMcpAction.to_string());
                }
            }
            // #1960: action=ui の引数（op / key / value / kind / id / label / hotkey / to）は
            // CLI `tako mod ui` と同じ形（`UiRequest`）へそのまま写す。検証は dispatch の 1 実装
            let ui = if action.as_deref() == Some("ui") {
                // null の欄は渡していない（#3072。UiRequest は知らない鍵を断るので、null の dry_run も落とす）
                let mut fields = given_fields(args);
                fields.remove("action");
                Some(
                    serde_json::from_value::<tako_core::claude_mod_ui::UiRequest>(Value::Object(
                        fields,
                    ))
                    .map_err(|e| Reason::ModUiArgs(e.to_string()).to_string())?,
                )
            } else {
                None
            };
            Request::Mod {
                action,
                report: None,
                pane: None,
                ancestry: None,
                ui,
                dry_run: bool_arg(args, "dry_run")?.unwrap_or(false),
            }
        }
        "tako_shell_integration" => Request::ShellIntegration {
            action: str_arg(args, "action")?.map(|s| s.to_string()),
        },
        "tako_agent_support" => Request::AgentSupport {
            agent: str_arg(args, "agent")?.map(|s| s.to_string()),
            status: str_arg(args, "status")?.map(|s| s.to_string()),
        },
        "tako_platform" => Request::Platform {
            platform: str_arg(args, "platform")?.map(|s| s.to_string()),
            status: str_arg(args, "status")?.map(|s| s.to_string()),
            known_limitations: bool_arg(args, "known_limitations")?.unwrap_or(false),
        },
        "tako_orchestrator_guide" => Request::OrchestratorGuide {
            topic: str_arg(args, "topic")?.map(|s| s.to_string()),
            profile: str_arg(args, "profile")?.map(|s| s.to_string()),
            caller_role: caller_role.map(str::to_string),
            // #1453: 採用後のプロファイルでプレースホルダを解くためペインを渡す
            pane: u64_arg(args, "pane")?.or(caller),
            caller_pid: None,
        },
        "tako_test_residue" => Request::TestResidue {
            apply: bool_arg(args, "apply")?.unwrap_or(false),
        },
        "tako_context_budget" => Request::ContextBudget {
            action: str_arg(args, "action")?.map(|s| s.to_string()),
            // #3084: 相対は `pane`（省略時に測るペイン = 呼び出し元）の cwd 基準
            cwd: pane_path_arg(args, "cwd")?,
            profile: str_arg(args, "profile")?.map(|s| s.to_string()),
            dry_run: bool_arg(args, "dry_run")?.unwrap_or(false),
            pane: path_base(args, caller)?,
        },
        "tako_lang" => Request::Lang {
            action: str_arg(args, "action")?.map(|s| s.to_string()),
            value: str_arg(args, "value")?.map(|s| s.to_string()),
        },
        "tako_ui_mode" => Request::UiMode {
            action: str_arg(args, "action")?.map(|s| s.to_string()),
            mode: str_arg(args, "mode")?.map(|s| s.to_string()),
            // release / restore 以外は pane を使わないので、ここでは既定補完だけして
            // 必須判定は dispatch 側（action ごとの意味を知っている側）に任せる
            pane: u64_arg(args, "pane")?.or(caller),
        },
        "tako_limit_service" => Request::LimitService {
            action: str_arg(args, "action")?.map(|s| s.to_string()),
            service: str_arg(args, "service")?.map(|s| s.to_string()),
        },
        "tako_telemetry" => Request::Telemetry {
            action: str_arg(args, "action")?.map(|s| s.to_string()),
        },
        // #2046: 貼り付けの確認はツールを増やさず action で載せる（カタログの予算 = #1139）
        "tako_settings" if str_arg(args, "action")?.as_deref() == Some("paste_guard") => {
            // #2050: 規則名 → 有効か（例 {"high_entropy": false}）
            let rules = match arg(args, "rules") {
                None => None,
                Some(Value::Object(map)) => Some(
                    map.iter()
                        .map(|(name, on)| {
                            on.as_bool()
                                .map(|on| (name.clone(), on))
                                .ok_or_else(|| Reason::RuleNotBool(name.clone()).to_string())
                        })
                        .collect::<Result<std::collections::BTreeMap<_, _>, _>>()?,
                ),
                Some(_) => return Err(Reason::RulesShape.to_string()),
            };
            Request::PasteGuard {
                enabled: bool_arg(args, "enabled")?,
                check: str_arg(args, "text")?,
                respond: str_arg(args, "respond")?,
                mode: str_arg(args, "mode")?,
                allow: str_arg(args, "allow")?,
                unallow: str_arg(args, "unallow")?,
                rules,
                pane: u64_arg(args, "pane")?,
            }
        }
        "tako_settings" => {
            // 貼り付けの確認の引数を他の action へ渡したら黙って捨てない
            if let Some(key) = [
                "enabled", "text", "respond", "mode", "allow", "unallow", "rules", "pane",
            ]
            .into_iter()
            .find(|k| given(args, k))
            {
                return Err(Reason::PasteGuardOnly(key.to_string()).to_string());
            }
            Request::Settings {
                action: str_arg(args, "action")?.map(|s| s.to_string()),
                tab: str_arg(args, "tab")?.map(|s| s.to_string()),
            }
        }
        "tako_setup_changes" => Request::SetupChanges,
        "tako_setup_bootstrap" => Request::SetupBootstrap {
            action: str_arg(args, "action")?.map(|s| s.to_string()),
            agent: str_arg(args, "agent")?.map(|s| s.to_string()),
            dry_run: bool_arg(args, "dry_run")?,
            reason: str_arg(args, "reason")?.map(|s| s.to_string()),
        },
        "tako_setup_deps" => Request::SetupDeps {
            action: str_arg(args, "action")?.map(|s| s.to_string()),
            dep: str_arg(args, "dep")?.map(|s| s.to_string()),
            dry_run: bool_arg(args, "dry_run")?,
            consent: bool_arg(args, "consent")?,
        },
        "tako_setup_models" => Request::SetupModels {
            agent: str_arg(args, "agent")?,
        },
        // #2788: `undo: true` は setup の逆 = tako が外へ書いた連携を外す（ツールは増やさない）。
        // 答え（answers）と一緒には受けない（片付けと setup を 1 回で両方やる意味は無い）
        "tako_setup" if bool_arg(args, "undo")? == Some(true) => {
            let other = given_fields(args)
                .into_iter()
                .map(|(k, _)| k)
                .find(|k| !matches!(k.as_str(), "undo" | "dry_run"));
            if let Some(key) = other {
                let name = SETUP_ANSWER_KEYS
                    .iter()
                    .find(|k| **k == key.as_str())
                    .copied()
                    .unwrap_or("answers");
                return Err(Reason::NotTogether("undo", name).to_string());
            }
            Request::SetupUndo {
                dry_run: bool_arg(args, "dry_run")?,
            }
        }
        "tako_setup" => {
            if bool_arg(args, "dry_run")?.is_some() {
                return Err(Reason::ActionNeeds {
                    action: "dry_run".into(),
                    key: "undo",
                }
                .to_string());
            }
            // `undo: false` は素の setup（答えには載せない = SetupAnswers は知らない鍵を断る）。
            // null の欄も載せない（#3072。null の dry_run を知らない鍵・null の provider_plans を map でないで断らない）
            let mut answers = given_fields(args);
            answers.remove("undo");
            Request::SetupRun {
                answers: Some(Value::Object(answers)),
            }
        }
        "tako_agents_sync_rules" => Request::AgentsSyncRules {
            action: str_arg(args, "action")?.map(|s| s.to_string()),
            source: str_arg(args, "source")?.map(|s| s.to_string()),
            targets: {
                let arr = arg(args, "targets").and_then(Value::as_array);
                arr.map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(String::from)
                        .collect()
                })
            },
        },
        // #1908: `selection` はツリーの選択（CLI `tako tree selection` と同じ要求）
        "tako_tree_folder" if str_arg(args, "action")?.as_deref() == Some("selection") => {
            Request::TreeSelection {
                path: str_arg(args, "path")?,
                key: str_arg(args, "key")?,
                tab: u64_arg(args, "tab")?,
            }
        }
        "tako_tree_folder" => Request::TreeFolder {
            action: str_arg(args, "action")?
                .ok_or_else(|| missing("action"))?
                .to_string(),
            path: str_arg(args, "path")?.map(|s| s.to_string()),
            tab: u64_arg(args, "tab")?,
            pane: caller,
            limit: u64_arg(args, "limit")?.map(|v| v as usize),
        },
        "tako_sessions" => {
            let action = str_arg(args, "action")?.ok_or_else(|| missing("action"))?;
            Request::Sessions {
                // resume はペイン省略時に呼び出し元（master 自身の隣）へ分割する。
                // #1958: link も id・pane 省略時は呼び出し元の会話（埋めないと dispatch が
                // アクティブタブのフォーカスペインへ倒れ、裏のペインの AI が他人の会話を受け取る）
                pane: if (action == "resume" && u64_arg(args, "tab")?.is_none())
                    || (action == "link" && str_arg(args, "id")?.is_none())
                {
                    u64_arg(args, "pane")?.or(caller)
                } else {
                    u64_arg(args, "pane")?
                },
                action,
                id: str_arg(args, "id")?,
                role: str_arg(args, "role")?,
                project: str_arg(args, "project")?,
                limit: u64_arg(args, "limit")?.map(|v| v as usize),
                tab: u64_arg(args, "tab")?,
                direction: direction_arg(args)?,
                by: str_arg(args, "by")?,
                window: str_arg(args, "window")?,
                account: str_arg(args, "account")?,
                issue: str_arg(args, "issue")?,
                show: bool_arg(args, "show")?,
            }
        }
        "tako_logs" => Request::Logs {
            action: str_arg(args, "action")?
                .ok_or_else(|| missing("action"))?
                .to_string(),
            // read はペイン・セッション未指定なら呼び出し元ペインのログを引く
            pane: match (u64_arg(args, "pane")?, str_arg(args, "session_id")?) {
                (Some(p), _) => Some(p),
                (None, None) => caller,
                (None, Some(_)) => None,
            },
            session_id: str_arg(args, "session_id")?,
            lines: u64_arg(args, "lines")?.map(|v| v as usize),
            enabled: bool_arg(args, "enabled")?,
            max_mb: u64_arg(args, "max_mb")?,
            total_max_mb: u64_arg(args, "total_max_mb")?,
        },
        "tako_open_dir" => Request::OpenDir {
            // #3076: 相対は呼び出し元の cwd 基準（dispatch が解く）
            path: pane_path_arg(args, "path")?.ok_or_else(|| missing("path"))?,
            focus: bool_arg(args, "focus")?,
            pane: path_base(args, caller)?,
        },
        "tako_open_remote" => Request::OpenRemote {
            host: str_arg(args, "host")?
                .ok_or_else(|| missing("host"))?
                .to_string(),
            focus: bool_arg(args, "focus")?,
            remote_dir: str_arg(args, "remote_dir")?.map(|s| s.to_string()),
            // #1006: 語彙の正本は `tako_core::remote_open`（CLI / GUI と同じ表）
            target: match str_arg(args, "target")? {
                Some(t) => Some(
                    tako_core::remote_open::RemoteOpenTarget::parse(&t).ok_or_else(|| {
                        Reason::OneOfListed {
                            key: "target",
                            allowed: tako_core::remote_open::RemoteOpenTarget::values_hint(),
                        }
                        .to_string()
                    })?,
                ),
                None => None,
            },
            pane: u64_arg(args, "pane")?,
            tab: u64_arg(args, "tab")?,
            direction: direction_arg(args)?,
        },
        "tako_ssh_hosts" => Request::SshHosts,
        "tako_remote_folder" => Request::RemoteFolder {
            action: str_arg(args, "action")?
                .ok_or_else(|| missing("action"))?
                .to_string(),
            host: str_arg(args, "host")?.map(|s| s.to_string()),
            path: str_arg(args, "path")?.map(|s| s.to_string()),
            tab: u64_arg(args, "tab")?,
            focus: bool_arg(args, "focus")?,
            all: bool_arg(args, "all")?.unwrap_or(false),
            force: bool_arg(args, "force")?.unwrap_or(false),
            enabled: bool_arg(args, "enabled")?,
            terminal: bool_arg(args, "terminal")?,
        },
        "tako_recent" => Request::RecentItems {
            action: str_arg(args, "action")?
                .ok_or_else(|| missing("action"))?
                .to_string(),
        },
        "tako_todo" => Request::UserTask {
            action: str_arg(args, "action")?.unwrap_or_else(|| "list".to_string()),
            id: str_arg(args, "id")?,
            title: str_arg(args, "title")?,
            body: str_arg(args, "body")?,
            kind: str_arg(args, "kind")?,
            status: str_arg(args, "status")?,
            all: bool_arg(args, "all")?,
            project: str_arg(args, "project")?,
            // #3076: 相対は起票元（`pane` = 呼び出し元）の cwd 基準で、dispatch が絶対にしてから保存する
            attachments: pane_paths_arg(args, "attachments")?,
            copy_texts: str_vec_arg(args, "copy_texts")?,
            links: str_vec_arg(args, "links")?,
            due: str_arg(args, "due")?,
            decision: str_arg(args, "decision")?,
            comment: str_arg(args, "comment")?,
            via: todo_via(args)?,
            pane: caller,
            caller_role: caller_role.map(String::from),
        },
        "tako_task_checkpoint" => Request::TaskCheckpoint {
            action: "checkpoint".into(),
            task_id: str_arg(args, "task_id")?,
            pane: u64_arg(args, "pane")?.or(caller),
            issue: u64_arg(args, "issue")?.map(|v| v as u32),
            branch: str_arg(args, "branch")?,
            phase: str_arg(args, "phase")?,
            last_commit: str_arg(args, "last_commit")?,
            agent: str_arg(args, "agent")?,
            model: str_arg(args, "model")?,
            prompt_head: str_arg(args, "prompt_head")?,
            suspended_reason: str_arg(args, "suspended_reason")?,
            project: str_arg(args, "project")?,
            cwd: str_arg(args, "cwd")?,
            resume_pane: None,
            tab: None,
            resume_model: None,
            caller_role: caller_role.map(String::from),
        },
        "tako_task_list" => Request::TaskCheckpoint {
            action: "list".into(),
            task_id: None,
            pane: None,
            issue: None,
            branch: None,
            phase: str_arg(args, "phase")?,
            last_commit: None,
            agent: None,
            model: None,
            prompt_head: None,
            suspended_reason: None,
            project: None,
            cwd: None,
            resume_pane: None,
            tab: None,
            resume_model: None,
            caller_role: None,
        },
        "tako_task_resume" => Request::TaskCheckpoint {
            action: "resume".into(),
            task_id: str_arg(args, "task_id")?,
            pane: None,
            issue: None,
            branch: None,
            phase: None,
            last_commit: None,
            agent: None,
            model: None,
            prompt_head: None,
            suspended_reason: None,
            project: None,
            cwd: None,
            resume_pane: if u64_arg(args, "tab")?.is_some() {
                None
            } else {
                u64_arg(args, "pane")?.or(caller)
            },
            tab: u64_arg(args, "tab")?,
            resume_model: str_arg(args, "model")?,
            caller_role: caller_role.map(String::from),
        },
        "tako_task_gate" => {
            let criteria_val = arg(args, "criteria").ok_or_else(|| missing("criteria"))?;
            let criteria_json = serde_json::to_string(criteria_val).map_err(|e| {
                Reason::JsonEncodeFailed {
                    key: Some("criteria"),
                    error: e.to_string(),
                }
                .to_string()
            })?;
            Request::TaskGate {
                action: "set".into(),
                task_id: str_arg(args, "task_id")?,
                criteria_json: Some(criteria_json),
                results_json: None,
                cwd: pane_path_arg(args, "cwd")?,
                sync_checkpoint: None,
                // #3084: 相対の cwd の基準は呼び出し元（絶対にしてから保存する）
                base_pane: caller,
            }
        }
        // tako_task_gate_check は call_tool で特殊処理（dispatch を経由しない）
        "tako_task_gate_show" => Request::TaskGate {
            action: "show".into(),
            task_id: str_arg(args, "task_id")?,
            criteria_json: None,
            results_json: None,
            cwd: None,
            sync_checkpoint: None,
            base_pane: None,
        },
        "tako_run_interactive" => {
            let tab = u64_arg(args, "tab")?;
            Request::RunInteractive {
                pane: if tab.is_some() {
                    None
                } else {
                    Some(target_pane(args, caller)?)
                },
                tab,
                command: str_arg(args, "command")?.ok_or_else(|| missing("command"))?,
                input_hint: str_arg(args, "input_hint")?,
                direction: direction_arg(args)?,
                ratio: f32_arg(args, "ratio")?,
                auto_close: str_arg(args, "auto_close")?,
            }
        }
        "tako_run_interactive_status" => Request::RunInteractiveStatus {
            pane: required_u64(args, "pane")?,
            no_wait: false,
        },
        "tako_run" => {
            let tab = u64_arg(args, "tab")?;
            Request::Run {
                path: pane_path_arg(args, "path")?.ok_or_else(|| missing("path"))?,
                pane: if tab.is_some() {
                    None
                } else {
                    Some(target_pane(args, caller)?)
                },
                tab,
                profile: str_arg(args, "profile")?,
                command: str_arg(args, "command")?,
                direction: direction_arg(args)?,
                ratio: f32_arg(args, "ratio")?,
                auto_close: str_arg(args, "auto_close")?,
                focus: bool_arg(args, "focus")?,
                new_pane: bool_arg(args, "new_pane")?,
            }
        }
        "tako_run_resolve" => Request::RunResolve {
            path: pane_path_arg(args, "path")?.ok_or_else(|| missing("path"))?,
            pane: path_base(args, caller)?,
            refresh: bool_arg(args, "refresh")?.unwrap_or(false),
            // #1952: `.ino` の基板を探す語（空 = 全部）
            boards: str_arg(args, "boards")?,
        },
        "tako_run_defaults" => Request::RunnerDefaults {
            ext: str_arg(args, "ext")?,
            command: str_arg(args, "command")?,
            remove: bool_arg(args, "remove")?.unwrap_or(false),
            // #1731: そのファイル / プロジェクトの実行設定（相対パスは呼び出し元の cwd 基準）
            path: pane_path_arg(args, "path")?,
            pane: caller,
            scope: str_arg(args, "scope")?,
            profile: str_arg(args, "profile")?,
            runtime: str_arg(args, "runtime")?,
            reset: str_vec_arg(args, "reset")?,
            // #1732: 引数・環境変数（値 null = 消す）・作業ディレクトリ・実行前コマンド
            args: str_arg(args, "args")?,
            env: env_map_arg(args, "env")?,
            cwd: str_arg(args, "cwd")?,
            before: str_arg(args, "before")?,
            // #1952: `.ino` の基板とポート（sketch.yaml へ arduino-cli board attach で書く）
            board: str_arg(args, "board")?,
            port: str_arg(args, "port")?,
            // #1734: 実行先（reuse / new）
            target: str_arg(args, "target")?,
        },
        _ => return Err(Reason::UnknownTool(name.to_string()).to_string()),
    })
}

/// 整形の範囲（#1683）。`line` / `column` / `end_line` / `end_column` の 4 つそろえて範囲、
/// 1 つも無ければ文書全体。**一部だけ**は黙って全体へ倒さず拒否する（範囲のつもりで全体が変わる）
fn lsp_format_range(args: &Value) -> Result<Option<crate::protocol::LineColRange>, String> {
    let values = crate::dispatch::LSP_FORMAT_RANGE_KEYS
        .iter()
        .map(|key| u64_arg(args, key))
        .collect::<Result<Vec<_>, _>>()?;
    match values.as_slice() {
        [Some(sl), Some(sc), Some(el), Some(ec)] => Ok(Some(crate::protocol::LineColRange {
            start_line: *sl as usize,
            start_col: *sc as usize,
            end_line: *el as usize,
            end_col: *ec as usize,
        })),
        [None, None, None, None] => Ok(None),
        _ => Err(Reason::FormatRangeIncomplete.to_string()),
    }
}

/// `tako_todo` の返答の経路（#2086）。省いたら `mcp` と明示して送る（値は修正前の既定 =
/// 呼び出し元が MCP なら `mcp` と同じなので、記録は変わらない）。受け口の準備の段は呼び出し元を
/// 知らないので、省いたままの返答は UI スレッドの同期の腕に残る（置き場の読み書きを待つ）
fn todo_via(args: &Value) -> Result<Option<String>, String> {
    let via = str_arg(args, "via")?;
    let respond = str_arg(args, "action")?.as_deref() == Some("respond");
    Ok(via.or_else(|| respond.then(|| "mcp".to_string())))
}

/// `pane` 引数（省略時は呼び出し元へフォールバック。FR-2.3.3 のデフォルトスコープ）。
///
/// 断りの文は表示言語に従う（#2358）。GUI の HTTP 経路は GUI の表示言語、stdio ブリッジは
/// 呼び出し元ペインが決まらないときに設定から決めた表示言語（`tako-cli::mcp_bridge`）
fn target_pane(args: &Value, caller: Option<u64>) -> Result<u64, String> {
    u64_arg(args, "pane")?
        .or(caller)
        .ok_or_else(|| crate::dispatch::NoTargetPaneAt::Mcp.to_string())
}

/// 相対パスの基準のペイン（#3076）。`pane` の引数（あるツールだけ）、無ければ呼び出し元。
///
/// CLI は呼び手の cwd で絶対にしてから送る。MCP でそれに当たるのは呼び出し元のペインの cwd なので、
/// 写しは相対のまま送り、dispatch がこのペインの cwd で解く（無い・cwd が分からなければ日英で断る。
/// GUI のプロセスの cwd では解かない = .app の GUI は `/`）。無くても断らない（絶対パスなら要らない）
fn path_base(args: &Value, caller: Option<u64>) -> Result<Option<u64>, String> {
    Ok(u64_arg(args, "pane")?.or(caller))
}

/// ローカルのファイル・フォルダのパスの欄（#3076）。相対のまま写し、**dispatch が要求の基準のペイン
/// （[`path_base`] / [`target_pane`]）の cwd で解く**。`path` / `paths` / `dest` / `cwd` / `attachments` の欄は
/// この小道具（と [`pane_paths_arg`]）で読むか、番犬の表で扱い（リモートのパス・dispatch が断る ほか）を
/// 宣言する（`tests/issue3076_mcp_relative_path_watchdog.rs`）
fn pane_path_arg(args: &Value, key: &str) -> Result<Option<String>, String> {
    str_arg(args, key)
}

/// [`pane_path_arg`] の配列版（`paths` / `attachments`）
fn pane_paths_arg(args: &Value, key: &str) -> Result<Option<Vec<String>>, String> {
    str_vec_arg(args, key)
}

/// ツール名 → 許可パラメータ名（`inputSchema.properties` のキー）の表（#227）。
/// 全ツールの `additionalProperties: false` を実行時に強制する。
///
/// #2021 で型にした: MCP の stdio ブリッジは常駐プロセスでカタログ（[`tools`]）を組むと
/// malloc の山が約 1.5 MB 残る（解放しても OS へ返らない）ので、使い捨ての子プロセスに
/// この表を組ませて JSON で受け取る（[`set_params_table_source`]）。GUI の HTTP 経路は
/// 今までどおりプロセスの中で組む
#[derive(Debug, Default, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ParamsTable(Vec<(String, Vec<String>)>);

impl ParamsTable {
    /// カタログから組む。`inputSchema` の無いツールは載せない（= 検証しない）。
    /// 同じ名前が 2 度あれば後ろが勝つ（#2021 までの `HashMap::insert` と同じ）
    pub fn from_catalog(tools: &[Value]) -> Self {
        let mut entries: Vec<(String, Vec<String>)> = Vec::new();
        for tool in tools {
            if let (Some(name), Some(schema)) = (
                tool.get("name").and_then(Value::as_str),
                tool.get("inputSchema"),
            ) {
                let keys: Vec<String> = schema
                    .get("properties")
                    .and_then(Value::as_object)
                    .map(|props| props.keys().cloned().collect())
                    .unwrap_or_default();
                match entries.iter_mut().find(|(n, _)| n == name) {
                    Some(entry) => entry.1 = keys,
                    None => entries.push((name.to_string(), keys)),
                }
            }
        }
        Self(entries)
    }

    /// そのツールが受け付ける引数名（表に無いツールは `None` = 検証しない）
    fn allowed(&self, tool_name: &str) -> Option<&[String]> {
        self.0
            .iter()
            .find(|(name, _)| name == tool_name)
            .map(|(_, keys)| keys.as_slice())
    }
}

/// 表の出どころ（[`set_params_table_source`]）
static PARAMS_TABLE_SOURCE: std::sync::OnceLock<fn() -> Option<&'static ParamsTable>> =
    std::sync::OnceLock::new();

/// 許可パラメータの表をプロセスの外から取るよう差し替える（MCP の stdio ブリッジ専用。#2021）。
/// `source` が `None` を返したら（子プロセスが使えない等）プロセスの中で組む側へ倒す
pub fn set_params_table_source(source: fn() -> Option<&'static ParamsTable>) {
    let _ = PARAMS_TABLE_SOURCE.set(source);
}

fn params_table() -> &'static ParamsTable {
    if let Some(table) = PARAMS_TABLE_SOURCE.get().and_then(|source| source()) {
        return table;
    }
    static IN_PROCESS: std::sync::OnceLock<ParamsTable> = std::sync::OnceLock::new();
    IN_PROCESS.get_or_init(|| ParamsTable::from_catalog(&tools()))
}

/// 引数の全キーがツールスキーマの `properties` に含まれるか検証する。
/// 未知キーがあれば JSON-RPC InvalidParams エラーを返す
pub(super) fn validate_known_params(tool_name: &str, args: &Value) -> Result<(), (i64, String)> {
    let Some(allowed) = params_table().allowed(tool_name) else {
        return Ok(());
    };
    if let Some(obj) = args.as_object() {
        let unknown: Vec<&String> = obj.keys().filter(|k| !allowed.contains(*k)).collect();
        if !unknown.is_empty() {
            let mut sorted: Vec<String> = allowed.to_vec();
            sorted.sort_unstable();
            return Err((
                -32602,
                Reason::UnknownParams {
                    tool: tool_name.to_string(),
                    unknown: unknown.into_iter().cloned().collect(),
                    allowed: sorted,
                }
                .to_string(),
            ));
        }
    }
    Ok(())
}

fn required_u64(args: &Value, key: &str) -> Result<u64, String> {
    u64_arg(args, key)?.ok_or_else(|| missing(key))
}

/// 必須の数値引数（#1442 の `window move` / `resize`）
fn required_f32(args: &Value, key: &str) -> Result<f32, String> {
    f32_arg(args, key)?.ok_or_else(|| missing(key))
}

/// 渡された欄の値（#3072）。MCP の引数は **`null` = 渡していない** が契約で、`null` の欄は `None`。
/// 引数の欄はすべてここ（と型つきの `*_arg` / [`given`] / [`given_fields`]）を通して読み、
/// `args.get(..)` を直に書かない（`is_some()` で欄の有無を見ると `null` を「渡した」扱いにする。
/// 番犬 `tests/issue3072_mcp_null_arg_watchdog.rs`）
pub(super) fn arg<'a>(args: &'a Value, key: &str) -> Option<&'a Value> {
    args.get(key).filter(|v| !v.is_null())
}

/// 欄が渡されたか（`null` は渡していない。#3072）
fn given(args: &Value, key: &str) -> bool {
    arg(args, key).is_some()
}

/// 渡された欄だけの object（`null` の欄を落とす。引数のまとまりを型へ写す腕が使う。#3072）
fn given_fields(args: &Value) -> serde_json::Map<String, Value> {
    args.as_object()
        .into_iter()
        .flatten()
        .filter(|(_, v)| !v.is_null())
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

pub(super) fn u64_arg(args: &Value, key: &str) -> Result<Option<u64>, String> {
    match arg(args, key) {
        None => Ok(None),
        Some(v) => v
            .as_u64()
            .map(Some)
            .ok_or_else(|| Reason::NotNonNegInt(key.to_string()).to_string()),
    }
}

/// 非負整数の配列（1 つだけなら配列でなくてもよい）。省略は空
fn u64_list_arg(args: &Value, key: &str) -> Result<Vec<u64>, String> {
    let not_int = || Reason::NotNonNegInt(key.to_string()).to_string();
    match arg(args, key) {
        None => Ok(Vec::new()),
        Some(Value::Array(items)) => items
            .iter()
            .map(|v| v.as_u64().ok_or_else(not_int))
            .collect(),
        Some(v) => v.as_u64().map(|n| vec![n]).ok_or_else(not_int),
    }
}

fn i64_arg(args: &Value, key: &str) -> Result<Option<i64>, String> {
    match arg(args, key) {
        None => Ok(None),
        Some(v) => v
            .as_i64()
            .map(Some)
            .ok_or_else(|| Reason::NotInteger(key.to_string()).to_string()),
    }
}

fn f32_arg(args: &Value, key: &str) -> Result<Option<f32>, String> {
    match arg(args, key) {
        None => Ok(None),
        Some(v) => v
            .as_f64()
            .map(|f| Some(f as f32))
            .ok_or_else(|| Reason::NotNumber(key.to_string()).to_string()),
    }
}

fn f64_arg(args: &Value, key: &str) -> Result<Option<f64>, String> {
    match arg(args, key) {
        None => Ok(None),
        Some(v) => v
            .as_f64()
            .map(Some)
            .ok_or_else(|| Reason::NotNumber(key.to_string()).to_string()),
    }
}

pub(super) fn str_arg(args: &Value, key: &str) -> Result<Option<String>, String> {
    match arg(args, key) {
        None => Ok(None),
        Some(v) => v
            .as_str()
            .map(|s| Some(s.to_string()))
            .ok_or_else(|| Reason::NotString(key.to_string()).to_string()),
    }
}

pub(super) fn bool_arg(args: &Value, key: &str) -> Result<Option<bool>, String> {
    match arg(args, key) {
        None => Ok(None),
        Some(v) => v
            .as_bool()
            .map(Some)
            .ok_or_else(|| Reason::NotBool(key.to_string()).to_string()),
    }
}

/// #666: コマンド提案カードのコマンド配列。要素が文字列でなければ**黙って捨てずに
/// エラーにする**（提示するコマンドを取りこぼすと、ユーザーへ渡る内容が変わってしまう）。
/// 単一文字列も 1 件として受理する（配列を忘れた呼び出しを弾かない）
fn command_array_arg(args: &Value, key: &str) -> Result<Vec<String>, String> {
    match arg(args, key) {
        None => Ok(Vec::new()),
        Some(Value::String(s)) => Ok(vec![s.clone()]),
        Some(Value::Array(arr)) => arr
            .iter()
            .map(|v| {
                v.as_str()
                    .map(|s| s.to_string())
                    .ok_or_else(|| Reason::ElementNotString(key.to_string()).to_string())
            })
            .collect(),
        Some(_) => Err(Reason::NotStringArray(key.to_string()).to_string()),
    }
}

fn str_array_arg(args: &Value, key: &str) -> Vec<String> {
    match arg(args, key) {
        Some(Value::Array(arr)) => arr
            .iter()
            .filter_map(|v| v.as_str().map(|s| s.to_string()))
            .collect(),
        _ => Vec::new(),
    }
}

fn direction_arg(args: &Value) -> Result<Option<Direction>, String> {
    match str_arg(args, "direction")?.as_deref() {
        None => Ok(None),
        Some("right") => Ok(Some(Direction::Right)),
        Some("down") => Ok(Some(Direction::Down)),
        Some("left") => Ok(Some(Direction::Left)),
        Some("up") => Ok(Some(Direction::Up)),
        Some(other) => Err(Reason::InvalidDirection(other.to_string()).to_string()),
    }
}

/// 環境変数の object（#1732）。値は文字列か `null`（= そのキーを消す）。
/// それ以外（数値・配列）は黙って文字列化せずに拒否する（保存される値が呼び手の意図とずれる）
fn env_map_arg(
    args: &Value,
    key: &str,
) -> Result<Option<std::collections::BTreeMap<String, Option<String>>>, String> {
    match arg(args, key) {
        None => Ok(None),
        Some(Value::Object(map)) => map
            .iter()
            .map(|(k, v)| match v {
                Value::String(s) => Ok((k.clone(), Some(s.clone()))),
                Value::Null => Ok((k.clone(), None)),
                _ => Err(Reason::EnvValueNotString {
                    key: key.to_string(),
                    name: k.clone(),
                }
                .to_string()),
            })
            .collect::<Result<_, _>>()
            .map(Some),
        Some(_) => Err(Reason::NotObject(key.to_string()).to_string()),
    }
}

fn str_vec_arg(args: &Value, key: &str) -> Result<Option<Vec<String>>, String> {
    match arg(args, key) {
        None => Ok(None),
        Some(Value::Array(items)) => items
            .iter()
            .map(|v| {
                v.as_str()
                    .map(String::from)
                    .ok_or_else(|| Reason::NotStringArray(key.to_string()).to_string())
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Some),
        Some(_) => Err(Reason::NotStringArray(key.to_string()).to_string()),
    }
}
