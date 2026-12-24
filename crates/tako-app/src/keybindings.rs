use gpui::{actions, KeyBinding, Keystroke, Modifiers};
use tako_core::platform::support::Platform;

actions!(
    tako,
    [
        SplitRight,
        SplitDown,
        ClosePane,
        NewTab,
        NextTab,
        PrevTab,
        FocusLeft,
        FocusRight,
        FocusUp,
        FocusDown,
        WidenPane,
        NarrowPane,
        TallenPane,
        ShortenPane,
        CopySelection,
        PasteClipboard,
        SavePreview,
        ToggleSidebar,
        Quit,
        ActivateTab1,
        ActivateTab2,
        ActivateTab3,
        ActivateTab4,
        ActivateTab5,
        ActivateTab6,
        ActivateTab7,
        ActivateTab8,
        ActivateTab9,
        ZoomIn,
        ZoomOut,
        ResetZoom,
        SelectAll,
        OpenDirectory,
        OpenRepository,
        OpenRemote,
        /// #919: リモートからフォルダを開く（ワークスペースとして）
        OpenRemoteFolder,
        OpenRecent,
        NewWindow,
        OpenSettings,
        UndoPreview,
        RedoPreview,
        FindPreview,
        OpenCommandPalette,
        // macOS アプリケーションメニュー（#485）。すべて実在の動作に配線する
        AboutTako,
        CheckForUpdates,
        HideApp,
        HideOthers,
        ShowAllApps,
        MinimizeWindow,
        ZoomWindow,
        ToggleFullScreen,
        ToggleDrawer,
        ToggleTheme,
        // #1058: 表示モード切替。キーバインドは張らず（既存の打鍵を奪わない）
        // メニュー / パレット / タブバーのボタンから発火する
        ToggleUiMode,
        SwitchLanguage,
        ShowFleetPanel,
        ShowOrchPanel,
        ShowGitPanel,
        // #2341: 表示メニューの「パネル」の tasks / usage（パレットにだけあった）
        ShowTasksPanel,
        ShowUsagePanel,
        // #1995: 表示メニューの「パネル」の resources（ステータスバーのメモリの区画と同じ画面）
        ShowResourcesPanel,
        OpenDocumentation,
        ReportIssue,
        // #1677: ジャンプ履歴の戻る / 進む（割当と理由は `jump_bindings`）
        JumpBack,
        JumpForward,
        // #1683: 編集中のコードを整形する（割当と理由は `format_bindings`）。
        // 範囲の整形はメニューとパレットから（キーは張らない = 既存の打鍵を奪わない）
        FormatDocument,
        FormatSelection,
        // #1681: カーソル位置のホバー情報（型・doc のカード）。#1893 でキーを張った
        // （割当と理由は `hover_bindings`）。編集メニュー・パレット・右クリックメニューからも
        ShowHover,
        // #1694: ワークスペース横断検索の検索欄を開く（割当と理由は `find_in_files_bindings`）。
        // 編集メニュー・パレットからも
        FindInFiles
    ]
);

/// iTerm2 の操作感を踏襲したキーバインド（実行中のプラットフォームに実際に張るもの）。
/// A/B の旧腕（`TAKO_1893_LEGACY=1`）はホバーのキーを張らない（#1893 の前）
pub(crate) fn key_bindings() -> Vec<KeyBinding> {
    let mut bindings = bindings_for(Platform::current());
    if tako_control::lsp::hover::legacy_1893() {
        bindings.retain(|b| b.action().name() != "tako::ShowHover");
    }
    bindings
}

/// **プラットフォームを引数で受ける**バインド表（#1203）。
///
/// 案内文の打鍵表記（[`shortcut_hint_for`]）はここから導出するので、
/// **macOS 上からも Windows 側の表記を検証できる**。両プラットフォームの表を
/// コンパイル時に持つのはそのためで、`cfg` で片方を消すと「Windows でどう見えるか」
/// を macOS の CI で押さえられなくなる（対応マトリクス = #515 と同じ方針）。
///
/// 実際に GPUI へ登録するのは `Platform::current()` の分だけ。
/// #585 / #517 当時の集合へ足したのは #1677 の [`jump_bindings`]・#1683 の [`format_bindings`]・
/// #1893 の [`hover_bindings`]・#1694 の [`find_in_files_bindings`] だけ
fn bindings_for(platform: Platform) -> Vec<KeyBinding> {
    let mut bindings = base_bindings();
    match platform {
        Platform::MacOs => bindings.extend(macos_only_bindings()),
        Platform::Windows => bindings.extend(non_macos_bindings()),
    }
    bindings.extend(jump_bindings(platform));
    bindings.extend(format_bindings(platform));
    bindings.extend(hover_bindings(platform));
    bindings.extend(find_in_files_bindings(platform));
    bindings
}

/// ワークスペース横断検索の検索欄を開く（FR-3.43 / #1694）。案内の表記は
/// `tako_core::platform::keys::find_in_files`（番犬が突き合わせる）
///
/// ## macOS = ⇧⌘F（VS Code / Zed / JetBrains と同じ）
///
/// ⌘F（FindPreview）の shift 段。cmd の付く打鍵は PTY へ何も送らないので端末の入力手段は減らない。
/// macOS の全画面は ⌃⌘F（ToggleFullScreen）で重ならない
///
/// ## Windows = Ctrl+Shift+G
///
/// VS Code の Ctrl+Shift+F は、tako では ⌘F に当たるファイル内の検索（FindPreview）が先に取っている
/// （Ctrl+F は readline の 1 字進む = #585 で shift 段へ逃がした）。空いている shift 段のうち G（grep）を
/// 採る。`keystroke_to_bytes` は Ctrl+Shift+G を Ctrl+G と同じ C0 バイト（0x07 = BEL）へ潰すので、
/// 奪っても端末の Ctrl+G は無傷（`ctrl_shift_gを奪ってもctrl_gのbelは残る` テストが実変換で固定）
fn find_in_files_bindings(platform: Platform) -> Vec<KeyBinding> {
    match platform {
        Platform::MacOs => vec![KeyBinding::new("cmd-shift-f", FindInFiles, None)],
        Platform::Windows => vec![KeyBinding::new("ctrl-shift-g", FindInFiles, None)],
    }
}

/// カーソル位置のホバー情報（型・doc のカード。FR-3.37 / #1893）。案内の表記は
/// `tako_core::platform::keys::show_hover`（番犬が突き合わせる）
///
/// ## macOS = ⇧⌘H
///
/// VS Code / Zed の ⌘K ⌘I は張れない: ⌘K はコマンドパレットで、2 打鍵目を待つ間 ⌘K の発火が遅れる。
/// JetBrains の F1（Quick Documentation）は Mac の F キーが既定で輝度・音量なので届かない。
/// 整形の ⇧⌘I（#1683）と同じ「⇧⌘ + 英字」の段に置き、英字は Hover の H。⇧⌘H は macOS 全体の
/// 予約（⌘H = 隠す・⌥⌘H = 他を隠す）とも重ならず、cmd の付く打鍵は PTY へ何も送らないので
/// 端末の入力手段は減らない
///
/// ## Windows = Ctrl+Shift+H
///
/// #585 の原則どおり ctrl + 英字は shift 段へ逃がした形（整形の Ctrl+Shift+I と同じ段）。
/// `keystroke_to_bytes` は Ctrl+Shift+H を Ctrl+H と同じ C0 バイト（0x08 = Backspace）へ潰すので、
/// 奪っても端末の Ctrl+H は無傷（`ctrl_shift_hを奪ってもctrl_hのbackspaceは残る` テストが実変換で固定）。
/// JetBrains の Ctrl+Q は XON（フロー制御）で、Ctrl+Shift+Q は終了に使っている
fn hover_bindings(platform: Platform) -> Vec<KeyBinding> {
    match platform {
        Platform::MacOs => vec![KeyBinding::new("cmd-shift-h", ShowHover, None)],
        Platform::Windows => vec![KeyBinding::new("ctrl-shift-h", ShowHover, None)],
    }
}

/// 編集中のコードの整形（FR-3.33 / #1683）。案内の表記は
/// `tako_core::platform::keys::format_document`（番犬が突き合わせる）
///
/// ## macOS = ⇧⌘I（Zed と同じ）
///
/// cmd の付く打鍵は PTY へ何も送らない（handle_key の platform 修飾ガード）ので、端末の
/// 入力手段は減らない。VS Code の ⇧⌥F は alt + 英字 = #575 の meta 入力（ESC 前置）を
/// 奪うので採らない。
///
/// ## Windows = Ctrl+Shift+I（Zed / VS Code（Linux）と同じ）
///
/// #585 の原則どおり ctrl + 英字は shift 段へ逃がした形。`keystroke_to_bytes` は
/// Ctrl+Shift+I を Ctrl+I と同じ C0 バイト（0x09 = Tab）へ潰すので、奪っても端末の
/// Ctrl+I は無傷（`ctrl_shift_iを奪ってもctrl_iのtabは残る` テストが実変換で固定）
fn format_bindings(platform: Platform) -> Vec<KeyBinding> {
    match platform {
        Platform::MacOs => vec![KeyBinding::new("cmd-shift-i", FormatDocument, None)],
        Platform::Windows => vec![KeyBinding::new("ctrl-shift-i", FormatDocument, None)],
    }
}

/// ジャンプ履歴の戻る / 進む（FR-3.29 / #1677）。案内の表記は
/// `tako_core::platform::keys::jump_back` / `jump_forward`（番犬が突き合わせる）
///
/// ## macOS = ⌃- / ⌃⇧-（VS Code と同じ）
///
/// macOS 側で **cmd を伴わない唯一の割当**。ctrl 付きの記号キーは GPUI macOS が
/// `key_char` を None にして届けるので、[`keystroke_to_bytes`] は PTY へ **1 バイトも
/// 送っていない**（readline の undo = `^_` も元から届いていない）。奪っても端末の
/// 入力手段は減らない（`macosのジャンプキーは端末へ何も送っていない` テストが実変換で固定）。
///
/// ⌃⇧- は shift が落ちて**シフト後の字面**で届く（GPUI macOS の `parse_keystroke`:
/// 英小文字以外に shift が付くと shift を下ろしてシフト後の文字を key にする）。
/// その字面は配列で変わる（US = `_` / JIS = `=`）ので 2 本張る。`ctrl-shift--` と
/// 書いても**どの配列でも一致しない**。副作用として US 配列の ⌃= も進むになるが、
/// これも PTY へは何も送っていない
///
/// ## Windows = Ctrl+Alt+← / →（JetBrains 系と同じ）
///
/// Windows の `ctrl--` は縮小（ZoomOut）、JIS の Ctrl+Shift+- は `ctrl-=` として拡大に
/// 当たるので ⌃- 系は使えない。VS Code の Alt+← / → はペインのフォーカス移動に
/// 使っている。Ctrl+Alt+← / → は #585 の割当原則（alt は矢印だけ・shift と記号を
/// 組み合わせない）にも沿う。奪う入力は `\x1b[1;7D` / `\x1b[1;7C` で、Ctrl+← / →
/// （`;5` = readline の単語移動）と違って一般的なシェルの既定の割当は無い
fn jump_bindings(platform: Platform) -> Vec<KeyBinding> {
    match platform {
        Platform::MacOs => vec![
            KeyBinding::new("ctrl--", JumpBack, None),
            KeyBinding::new("ctrl-_", JumpForward, None),
            KeyBinding::new("ctrl-=", JumpForward, None),
        ],
        Platform::Windows => vec![
            KeyBinding::new("ctrl-alt-left", JumpBack, None),
            KeyBinding::new("ctrl-alt-right", JumpForward, None),
        ],
    }
}

/// 両プラットフォーム共通のバインド（`cmd-` は macOS = Command / Windows = Win キー）
fn base_bindings() -> Vec<KeyBinding> {
    vec![
        KeyBinding::new("cmd-d", SplitRight, None),
        KeyBinding::new("cmd-shift-d", SplitDown, None),
        KeyBinding::new("cmd-w", ClosePane, None),
        KeyBinding::new("cmd-t", NewTab, None),
        KeyBinding::new("cmd-shift-]", NextTab, None),
        KeyBinding::new("cmd-shift-[", PrevTab, None),
        KeyBinding::new("cmd-alt-left", FocusLeft, None),
        KeyBinding::new("cmd-alt-right", FocusRight, None),
        KeyBinding::new("cmd-alt-up", FocusUp, None),
        KeyBinding::new("cmd-alt-down", FocusDown, None),
        KeyBinding::new("ctrl-cmd-right", WidenPane, None),
        KeyBinding::new("ctrl-cmd-left", NarrowPane, None),
        KeyBinding::new("ctrl-cmd-down", TallenPane, None),
        KeyBinding::new("ctrl-cmd-up", ShortenPane, None),
        KeyBinding::new("cmd-c", CopySelection, None),
        KeyBinding::new("cmd-v", PasteClipboard, None),
        KeyBinding::new("cmd-s", SavePreview, None),
        KeyBinding::new("cmd-b", ToggleSidebar, None),
        KeyBinding::new("cmd-k", OpenCommandPalette, None),
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-1", ActivateTab1, None),
        KeyBinding::new("cmd-2", ActivateTab2, None),
        KeyBinding::new("cmd-3", ActivateTab3, None),
        KeyBinding::new("cmd-4", ActivateTab4, None),
        KeyBinding::new("cmd-5", ActivateTab5, None),
        KeyBinding::new("cmd-6", ActivateTab6, None),
        KeyBinding::new("cmd-7", ActivateTab7, None),
        KeyBinding::new("cmd-8", ActivateTab8, None),
        KeyBinding::new("cmd-9", ActivateTab9, None),
        KeyBinding::new("cmd-=", ZoomIn, None),
        KeyBinding::new("cmd-+", ZoomIn, None),
        KeyBinding::new("cmd--", ZoomOut, None),
        KeyBinding::new("cmd-0", ResetZoom, None),
        KeyBinding::new("cmd-a", SelectAll, None),
        KeyBinding::new("cmd-o", OpenDirectory, None),
        KeyBinding::new("cmd-shift-o", OpenRepository, None),
        KeyBinding::new("cmd-shift-n", NewWindow, None),
        KeyBinding::new("cmd-,", OpenSettings, None),
        KeyBinding::new("cmd-z", UndoPreview, None),
        KeyBinding::new("cmd-shift-z", RedoPreview, None),
        KeyBinding::new("cmd-f", FindPreview, None),
        KeyBinding::new("ctrl-cmd-f", ToggleFullScreen, None),
    ]
}

/// macOS 固有の概念に張るバインド（#485）。**macOS でのみ張る**（#517 / #585）
///
/// `cmd-` は GPUI では platform 修飾で、Windows では Win キーへ解決される。
/// Win+H（音声入力）・Win+M（最小化）は OS が奪うが、**Win+Alt+H は Windows の
/// 予約ショートカット一覧に無い**（Win+Alt+ は Game Bar の B / G / R / PrtScn 等が
/// 中心）。アプリまで届いた場合、`HideOthers` → `gpui_windows` の `hide_other_apps`
/// が `unimplemented!()` のため **panic ＝ アプリごと abort し、器の無いペインは
/// 全滅する**。実キーで届くかは未実測だが、届いたときの被害が全損なので経路ごと塞ぐ
/// （`unhide_other_apps` も同じ地雷。ただし `ShowAllApps` はバインドが無く、
/// Windows にはメニューバーも無いので到達経路が無い）。
///
/// 「アプリを隠す」「他を隠す」「最小化」はいずれも macOS の概念で、Windows 版に
/// 対応するアクションが無い。ハンドラ側で防ぐのではなく**バインドを張らない**ことで
/// 経路ごと塞ぐ。なお cmd 付きの未バインドキーはシェルへ流れない
/// （＝ ターミナル入力を奪わない。handle_key の platform 修飾ガードを参照）。
///
/// #1203: `cfg` で消すのをやめ、[`bindings_for`] が `Platform` で選ぶ形にした。
/// **Windows へ張らないことは変わらない**（`bindings_for(Platform::Windows)` は
/// こちらを足さない）。表をコンパイル時に残すのは、macOS の CI から
/// 「Windows ではどのキーが案内されるか」を検証できるようにするため
fn macos_only_bindings() -> Vec<KeyBinding> {
    vec![
        KeyBinding::new("cmd-h", HideApp, None),
        KeyBinding::new("cmd-alt-h", HideOthers, None),
        KeyBinding::new("cmd-m", MinimizeWindow, None),
    ]
}

/// コマンドパレットの項目 ID から、そこに併記するショートカットの表示文字列を引く（#648）
///
/// Windows には GPUI のメニューバーが無く、ドキュメントを読まないと
/// `Ctrl+Shift+D`（分割）のような **`cmd-` から機械的に読み替えられないキー**を
/// 知る手段が無かった。パレットに併記して発見できるようにする。
///
/// 表示は必ず [`key_bindings`] から導出する。手書きの一覧を別に持つと、
/// プラットフォーム差や将来のキー変更で確実に食い違うため
/// （`パレットのショートカット表示はバインド表と一致する` テストが番犬）
pub(crate) fn palette_shortcut(command_id: &str) -> Option<String> {
    shortcut_hint_for(action_for_palette_command(command_id)?, Platform::current())
}

/// パレット項目 ID → アクション名。ショートカットを持たない項目は `None`
/// （テーマ切替・パネル系はキーバインドが無く、パレットと CLI / MCP が入口）
fn action_for_palette_command(command_id: &str) -> Option<&'static str> {
    match command_id {
        "new-tab" => Some("tako::NewTab"),
        "split-right" => Some("tako::SplitRight"),
        "split-down" => Some("tako::SplitDown"),
        "toggle-files" => Some("tako::ToggleSidebar"),
        "open-settings" => Some("tako::OpenSettings"),
        // #1683: 整形（範囲の整形はキーを張らない = 併記しない）
        "format-document" => Some("tako::FormatDocument"),
        // #1893: ホバー情報
        "show-hover" => Some("tako::ShowHover"),
        // #1694: ワークスペース横断検索
        "find-in-files" => Some("tako::FindInFiles"),
        _ => None,
    }
}

/// アクション名から、**そのプラットフォームで実際に届く**バインドの表示文字列を作る
///
/// 非 macOS で `cmd-` のバインドを案内してはいけない。GPUI の `cmd` は platform
/// 修飾で Windows では Win キーへ解決され、シェルが先に奪うので届かない（#585）。
/// ＝ 案内に出すと「書いてあるのに効かない」という最悪の体験になる。
///
/// #1203 で `Platform` を引数に取る純粋関数にした。macOS 上から Windows 側の
/// 表記を検証できるので、案内文の打鍵（`tako_core::platform::keys`）との一致を
/// 両プラットフォーム分まとめて番犬に見せられる
pub(crate) fn shortcut_hint_for(action: &str, platform: Platform) -> Option<String> {
    let binding = bindings_for(platform).into_iter().find(|b| {
        b.action().name() == action
            && !(platform != Platform::MacOs
                && b.keystrokes().iter().any(|k| k.inner().modifiers.platform))
    })?;
    let hint = binding
        .keystrokes()
        .iter()
        .map(|k| format_keystroke_for(k.inner(), platform))
        .collect::<Vec<_>>()
        .join(" ");
    (!hint.is_empty()).then_some(hint)
}

/// 1 打鍵をその OS の慣習で表記する（macOS は記号、Windows / Linux は語）。
/// **`Platform` を引数で受ける純粋関数**（#1203）
fn format_keystroke_for(k: &Keystroke, platform: Platform) -> String {
    let m = k.modifiers;
    let key = format_key(&k.key);
    if platform == Platform::MacOs {
        // macOS のメニュー表記順（⌃⌥⇧⌘）
        let mut s = String::new();
        if m.control {
            s.push('\u{2303}');
        }
        if m.alt {
            s.push('\u{2325}');
        }
        if m.shift {
            s.push('\u{21e7}');
        }
        if m.platform {
            s.push('\u{2318}');
        }
        s.push_str(&key);
        s
    } else {
        let mut parts: Vec<&str> = Vec::new();
        if m.control {
            parts.push("Ctrl");
        }
        if m.alt {
            parts.push("Alt");
        }
        if m.shift {
            parts.push("Shift");
        }
        let mut s = parts.join("+");
        if !s.is_empty() {
            s.push('+');
        }
        s.push_str(&key);
        s
    }
}

/// キー名の表示形。英字 1 文字は大文字、矢印は記号、それ以外は先頭大文字
fn format_key(key: &str) -> String {
    match key {
        "left" => "\u{2190}".into(),
        "right" => "\u{2192}".into(),
        "up" => "\u{2191}".into(),
        "down" => "\u{2193}".into(),
        "tab" => "Tab".into(),
        "enter" => "Enter".into(),
        "escape" => "Esc".into(),
        "insert" => "Insert".into(),
        _ if key.len() == 1 => key.to_uppercase(),
        // f11 → F11
        _ => {
            let mut c = key.chars();
            match c.next() {
                Some(first) => first.to_uppercase().collect::<String>() + c.as_str(),
                None => String::new(),
            }
        }
    }
}

/// macOS 以外（Windows / Linux）向けの追加バインド（#517 / #585）
///
/// 上の一覧の `cmd-` は GPUI では **platform 修飾**に解決され、Windows では
/// Win キーになる（`gpui_windows::current_modifiers` が VK_LWIN / VK_RWIN を
/// platform へ写す）。Win+T / Win+D / Win+V / Win+K などはシェルが先に奪うため、
/// 45 本すべてがアプリまで届かない ＝ **Windows ではショートカットが全滅する**
/// （#585 の症状「新しいタブが開けない」）。そこで OS 慣習のキーを追加で張る。
///
/// ## 割当の原則（#585 の 3 分類）
///
/// - **`ctrl-<英字>` 単独は奪わない**。C0 制御コード（Ctrl+C = SIGINT、Ctrl+A = 行頭、
///   Ctrl+D = EOF、Ctrl+Z = SIGTSTP、Ctrl+S = XOFF…）としてシェル / TUI が使う。
///   例外は `ctrl-v` だけ（意図的なトレードオフ。下記）
/// - ターミナル入力と衝突するものは **`ctrl-shift-` へ逃がす**。[`keystroke_to_bytes`]
///   は `ctrl+shift+<英字>` を `ctrl+<英字>` と同じ C0 バイトへ潰している（shift を
///   見ない）ため、奪っても**固有の入力手段は失われない**
/// - **`alt-` は矢印キーだけ**に使う。#575 で素の Alt+印字文字を meta（ESC 前置）で
///   PTY へ送るようにしたため、`alt-<文字>` を奪うとエージェント CLI の Alt+V
///   （クリップボード画像の貼り付け）などが死ぬ。Windows Terminal 由来の
///   Alt+Shift+D（ペイン複製）を分割に採らなかったのもこの理由
/// - **shift と記号 / 数字を組み合わせない**。GPUI Windows は shift 付きの記号を
///   「シフト後の文字 + shift 無し」へ正規化して届ける（`get_keystroke_key`）が、
///   `KeyBinding::new` は `DummyKeyboardMapper` なので書いたままを保持する。
///   よって `ctrl-shift-]` のようなバインドは**一致しない**（配列依存でもある）。
///   拡大は正規化後の字面 `ctrl-+` で書く
///
/// ## ペイン分割に **Ctrl+D 単独を使わない**理由（ユーザーからの名指し要望）
///
/// macOS の Cmd+D をそのまま読み替えると Ctrl+D になるが、Ctrl+D は
/// **C0 制御コード 0x04 = EOF** で、[`keystroke_to_bytes`] は今も PTY へ 0x04 を
/// 送っている（`ctrl_dはeofなので分割に使えない` テストが実際の変換で固定）。
/// tako の主用途である**エージェント CLI ほど EOF を使う**（Claude Code / codex の
/// 終了、Python・Node の REPL 終了、`cat > file` の入力終端、WSL の bash ログアウト）。
/// GPUI はキーバインドのアクションを `on_key_down` より先に発火して伝播を止めるため、
/// 奪うと**代替手段の無いまま EOF が送れなくなる**。
///
/// Windows Terminal も分割に Ctrl+D は使わない（Alt+Shift+D）。よって分割は
/// 上の原則どおり `ctrl-shift-d`（= Cmd+D と同じ D。右分割）/ `ctrl-shift-e`
/// （下分割）に置く。Ctrl+Shift+D は 0x04 へ潰れる ＝ Ctrl+D 側の EOF は無傷。
///
/// 慣習の出典は Windows Terminal / VS Code / kitty / ブラウザ。キー 1 本ごとの
/// 根拠は #585 の対応表。
///
/// #1203: `cfg` をやめて [`bindings_for`] が `Platform` で選ぶ形にした
/// （[`macos_only_bindings`] と同じ理由。macOS へ張らないことは変わらない）
fn non_macos_bindings() -> Vec<KeyBinding> {
    vec![
        // --- タブ（Windows Terminal / kitty / ブラウザ）---
        KeyBinding::new("ctrl-shift-t", NewTab, None),
        KeyBinding::new("ctrl-shift-w", ClosePane, None),
        KeyBinding::new("ctrl-tab", NextTab, None),
        KeyBinding::new("ctrl-shift-tab", PrevTab, None),
        // Ctrl+数字（ブラウザ / VS Code のタブ切替）。Ctrl+<数字> は現状 PTY へ
        // 1 バイトも送っていない（ToUnicode が文字を返さず key_char が None）ので
        // 奪っても失うものが無い
        KeyBinding::new("ctrl-1", ActivateTab1, None),
        KeyBinding::new("ctrl-2", ActivateTab2, None),
        KeyBinding::new("ctrl-3", ActivateTab3, None),
        KeyBinding::new("ctrl-4", ActivateTab4, None),
        KeyBinding::new("ctrl-5", ActivateTab5, None),
        KeyBinding::new("ctrl-6", ActivateTab6, None),
        KeyBinding::new("ctrl-7", ActivateTab7, None),
        KeyBinding::new("ctrl-8", ActivateTab8, None),
        KeyBinding::new("ctrl-9", ActivateTab9, None),
        KeyBinding::new("ctrl-shift-n", NewWindow, None),
        // アプリの終了。**Windows には正規の終了手段が無い**: `handle_window_close` は
        // 最後の 1 枚でもプロセスを終了させず（macOS の Dock 復帰前提）、`gpui_windows` も
        // `close_one_window` の「最後の 1 枚だったか」を捨てて `PostQuitMessage` を
        // 出さない。しかも `on_reopen` は Windows では**一度も発火しない**（コールバックを
        // 保存する側だけがあり呼び出し側が無い）。結果 Alt+F4 / ✕ はウィンドウ 0 枚の
        // まま復帰も終了もできないプロセスを残す。Ctrl+Q は XON（フロー制御）なので
        // shift 段へ逃がす
        KeyBinding::new("ctrl-shift-q", Quit, None),
        // --- ペイン ---
        // 分割は D = 右（macOS の cmd-d と字面一致。Windows Terminal の
        // Ctrl+Shift+D = ペイン複製とも一致）、E = 下（shift 段が埋まるため
        // 隣接キーへ逃がす。Terminator / Tilix も分割に Ctrl+Shift+E を使う）
        KeyBinding::new("ctrl-shift-d", SplitRight, None),
        KeyBinding::new("ctrl-shift-e", SplitDown, None),
        // フォーカス移動 = Alt+矢印、リサイズ = Alt+Shift+矢印（Windows Terminal）。
        // Ctrl+矢印（readline の単語移動 \x1b[1;5C）は奪わない
        KeyBinding::new("alt-left", FocusLeft, None),
        KeyBinding::new("alt-right", FocusRight, None),
        KeyBinding::new("alt-up", FocusUp, None),
        KeyBinding::new("alt-down", FocusDown, None),
        KeyBinding::new("alt-shift-right", WidenPane, None),
        KeyBinding::new("alt-shift-left", NarrowPane, None),
        KeyBinding::new("alt-shift-down", TallenPane, None),
        KeyBinding::new("alt-shift-up", ShortenPane, None),
        // --- クリップボード（Ctrl+V のみ単独 ctrl の例外）---
        // トレードオフ: Ctrl+V の C0 制御コード 0x16（readline / vim の逐語入力）は
        // PTY へ届かなくなる。GPUI はキーバインドのアクションを `on_key_down` より
        // 先に発火し、バブルフェーズでアクションが既定で伝播を止めるため
        // （gpui `window.rs` の dispatch_key_event / dispatch_action_on_node）。
        // Windows Terminal も既定で Ctrl+V をペーストに割り当てており、逐語入力より
        // 「ペーストできない」ほうが実害が大きいのでこの配分を採る
        KeyBinding::new("ctrl-v", PasteClipboard, None),
        // Linux ターミナル慣習。Ctrl+V を逐語入力へ戻したくなっても残る退路
        KeyBinding::new("ctrl-shift-v", PasteClipboard, None),
        // 旧来の Windows 慣習。現状 keystroke_to_bytes は insert を送らないので
        // ターミナル入力を奪わない
        KeyBinding::new("shift-insert", PasteClipboard, None),
        KeyBinding::new("ctrl-shift-c", CopySelection, None),
        // --- 表示（ブラウザ / Windows Terminal）---
        // Ctrl+= / Ctrl++ / Ctrl+- / Ctrl+0 も ToUnicode が文字を返さないため
        // PTY へは何も送っていない。`ctrl-+` は JP 配列の Ctrl+Shift+- にも一致する
        // （GPUI がシフト後の字面 "+" / "=" へ正規化して届けるため）
        KeyBinding::new("ctrl-=", ZoomIn, None),
        KeyBinding::new("ctrl-+", ZoomIn, None),
        KeyBinding::new("ctrl--", ZoomOut, None),
        KeyBinding::new("ctrl-0", ResetZoom, None),
        // 全画面は Windows 共通の F11。F キーは keystroke_to_bytes が PTY へ
        // 送らない（tako は F1〜F12 を未実装）ので奪っても失うものが無い
        KeyBinding::new("f11", ToggleFullScreen, None),
        KeyBinding::new("ctrl-shift-b", ToggleSidebar, None),
        // --- 編集・プレビュー ---
        KeyBinding::new("ctrl-shift-s", SavePreview, None),
        KeyBinding::new("ctrl-shift-a", SelectAll, None),
        // Windows の取り消し = Ctrl+Z / やり直し = Ctrl+Y を 1 段持ち上げた形。
        // Ctrl+Shift+Z が「やり直し」でない点だけ Windows 慣習と食い違うが、
        // Ctrl+Z（SIGTSTP）を奪えない以上、取り消し側が shift 段を使う
        KeyBinding::new("ctrl-shift-z", UndoPreview, None),
        KeyBinding::new("ctrl-shift-y", RedoPreview, None),
        KeyBinding::new("ctrl-shift-f", FindPreview, None),
        // --- 開く・設定 ---
        KeyBinding::new("ctrl-shift-o", OpenDirectory, None),
        // O は上で使うため R = Repository。Windows には GPUI のメニューバーが
        // 無く、この 2 つはキーとパレット以外の入口が無い
        KeyBinding::new("ctrl-shift-r", OpenRepository, None),
        KeyBinding::new("ctrl-,", OpenSettings, None),
        // --- コマンドパレット（VS Code / Windows Terminal は Ctrl+Shift+P。
        // K は macOS の cmd-k と字面を合わせた退路）---
        KeyBinding::new("ctrl-shift-p", OpenCommandPalette, None),
        KeyBinding::new("ctrl-shift-k", OpenCommandPalette, None),
    ]
}

/// CSI u（kitty keyboard protocol）の送出範囲
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum CsiUMode {
    /// 修飾付き Enter / Tab / Backspace / Esc のみ CSI u。**全ペインの既定**
    /// （Issue #28: tmux バックエンド限定にしていたため、tmux 無し環境の直接 spawn
    /// ペインで Shift+Enter が素の \r に潰れ Claude Code の改行が死んでいた）。
    /// 修飾付きキーはレガシー形式だと区別不能（Shift+Enter = \r）な一方、
    /// Claude Code は kitty 要求・クエリなしでも CSI u 入力を解釈する
    /// （2026-07-02 v2.1.198 素の PTY で実測）ため、常時 CSI u で送る。
    /// Esc 単押しは素の \e のまま — tmux 3.6 は受信した CSI 27u を内側ペインの
    /// kitty 要求の有無に関係なく素通しするため、CSI u 非対応アプリの入力欄に
    /// 「27u」が文字として挿入される（2026-06-12 実機バグ）
    ModifiedOnly,
    /// Esc 単押しも CSI 27u（アプリ自身が kitty disambiguate を要求済み = 確実に解釈できる）
    Full,
}

/// 修飾キーのエンコード（xterm / kitty 共通: 1 + shift | alt<<1 | ctrl<<2 | super<<3）
pub(crate) fn encode_modifiers(m: &Modifiers) -> u8 {
    1 + (m.shift as u8)
        + ((m.alt as u8) << 1)
        + ((m.control as u8) << 2)
        + ((m.platform as u8) << 3)
}

/// 貼り付けのキーストロークか（#546）。
/// `key_bindings()` の `PasteClipboard` バインドと同じ組み合わせだけを真にする。
/// アプリ内テキスト入力がキーを消費している間はアクションが発火しないので、
/// `handle_key` はこの判定で `paste()` へ回す。
///
/// **非 macOS では `cmd-v` が届かない**（GPUI の `cmd` は platform 修飾 = Win キーで、
/// Win+V は OS のクリップボード履歴に奪われる。#585）ため、
/// [`platform_bindings`] が張る `ctrl-v` / `ctrl-shift-v` / `shift-insert` を見る。
/// 判定とバインド表がずれると入力欄でだけ貼り付けが死ぬので、
/// `貼り付け判定はペーストのバインドと一致する` テストが両者を突き合わせている
pub(crate) fn is_paste_keystroke(ks: &Keystroke) -> bool {
    let m = &ks.modifiers;
    if cfg!(target_os = "macos") {
        return ks.key == "v" && m.platform && !m.control && !m.alt;
    }
    // platform（Win）修飾つきは OS に奪われて届かないので真にしない
    if m.platform || m.alt {
        return false;
    }
    (ks.key == "v" && m.control) || (ks.key == "insert" && m.shift && !m.control)
}

/// キー入力 → PTY バイト列。`csi_u` は kitty keyboard protocol（disambiguate
/// フラグ。TUI が `CSI > 1 u` で有効化。Claude Code 等が Shift+Enter を
/// 区別するために使う）の送出範囲。UI 層は常に ModifiedOnly 以上を渡す。
/// それ以外のフラグ（REPORT_ALL_KEYS 等）は未対応（必要になったら拡張する）。
/// `extended_keys` は送り先のペインへ CSI u が届くか（#729。`TmuxHost::pane_extended_keys`）
pub(crate) fn keystroke_to_bytes(
    ks: &Keystroke,
    csi_u: CsiUMode,
    extended_keys: bool,
) -> Option<Vec<u8>> {
    let mods = encode_modifiers(&ks.modifiers);
    // #729: 修飾付き Enter は AI の送信（`tako_send_input` の keys）と同じ 1 実装で組む。
    // CSI u を運べない器（psmux）のペインでだけ ESC CR へ落ちる
    if ks.key == "enter" && mods > 1 {
        return Some(tako_core::backend::modified_enter_bytes(
            mods,
            extended_keys,
        ));
    }
    let csi_u_code: Option<u32> = match ks.key.as_str() {
        "escape" if csi_u == CsiUMode::Full || mods > 1 => Some(27),
        "tab" if mods > 1 => Some(9),
        "backspace" if mods > 1 => Some(127),
        _ => None,
    };
    if let Some(code) = csi_u_code {
        return Some(if mods > 1 {
            format!("\x1b[{code};{mods}u").into_bytes()
        } else {
            format!("\x1b[{code}u").into_bytes()
        });
    }
    // Ctrl+英字 → C0 制御コード
    if ks.modifiers.control {
        let mut chars = ks.key.chars();
        if let (Some(c), None) = (chars.next(), chars.next()) {
            if c.is_ascii_alphabetic() {
                return Some(vec![(c.to_ascii_lowercase() as u8) & 0x1f]);
            }
        }
    }
    // 機能キー。修飾付きは xterm 標準の CSI 1;mod X / CSI n;mod ~ 形式
    let csi_letter = |letter: char| -> Vec<u8> {
        if mods > 1 {
            format!("\x1b[1;{mods}{letter}").into_bytes()
        } else {
            format!("\x1b[{letter}").into_bytes()
        }
    };
    let csi_tilde = |n: u8| -> Vec<u8> {
        if mods > 1 {
            format!("\x1b[{n};{mods}~").into_bytes()
        } else {
            format!("\x1b[{n}~").into_bytes()
        }
    };
    let bytes: Vec<u8> = match ks.key.as_str() {
        "enter" => b"\r".to_vec(),
        "backspace" => b"\x7f".to_vec(),
        "tab" => b"\t".to_vec(),
        "escape" => b"\x1b".to_vec(),
        "up" => csi_letter('A'),
        "down" => csi_letter('B'),
        "right" => csi_letter('C'),
        "left" => csi_letter('D'),
        "home" => csi_letter('H'),
        "end" => csi_letter('F'),
        "pageup" => csi_tilde(5),
        "pagedown" => csi_tilde(6),
        "delete" => csi_tilde(3),
        _ => return printable_to_bytes(ks, ALT_IS_META),
    };
    Some(bytes)
}

/// Alt（Option）を meta 修飾として扱い、印字文字に ESC を前置するか（#575）
///
/// macOS の Option は**文字入力の一部**（Option+V = 「√」、Option+8 = 「•」）なので
/// false。ESC を前置すると特殊文字入力が丸ごと壊れる。
/// Windows / Linux の Alt は文字を生まないため、ターミナルの慣習どおり
/// meta = ESC 前置で送る（xterm の metaSendsEscape。Windows Terminal も同じ）。
/// Claude Code の Alt+V（クリップボード画像の貼り付け）はこの経路を要求する。
const ALT_IS_META: bool = !cfg!(target_os = "macos");

/// 印字文字キー → PTY バイト列。`alt_is_meta` は [`ALT_IS_META`]
/// （テストが macOS 相当 / 非 macOS 相当の両方を同じマシンで検証できるよう引数にしてある）
fn printable_to_bytes(ks: &Keystroke, alt_is_meta: bool) -> Option<Vec<u8>> {
    let m = &ks.modifiers;
    // **素の Alt のみ** meta 扱いにする。Windows では AltGr が Ctrl+Alt として届き、
    // 欧州配列の @ / { 等はこの経路で key_char に入るため、ESC を前置すると
    // 入力そのものが壊れる（platform 修飾は handle_key が手前で弾いている）
    let meta = alt_is_meta && m.alt && !m.control;
    let ch = match ks.key_char.as_deref().filter(|s| !s.is_empty()) {
        Some(ch) => ch.to_string(),
        // Alt 単独押下では key_char が None になる（Windows の標準配列は Alt のみの
        // 修飾組み合わせを未定義にしており、GPUI が呼ぶ ToUnicode が 0 を返す）。
        // meta として送るときだけ key から組み立てる
        None if meta => printable_char_from_key(ks)?,
        None => return None,
    };
    Some(if meta {
        let mut bytes = Vec::with_capacity(1 + ch.len());
        bytes.push(0x1b);
        bytes.extend_from_slice(ch.as_bytes());
        bytes
    } else {
        ch.into_bytes()
    })
}

/// `key`（"v" / "@" 等の 1 文字キー名）から送出文字を作る。
/// 機能キー（"f5"）・名前つきキー（"space"）・制御文字は None
fn printable_char_from_key(ks: &Keystroke) -> Option<String> {
    let mut chars = ks.key.chars();
    let c = chars.next()?;
    if chars.next().is_some() || c.is_control() {
        return None;
    }
    // Shift+英字は key が小文字のまま届く（GPUI Windows は英字を shift 変換しない。
    // 数字・記号は変換済みで shift が下ろされるので、ここでは何も変わらない）
    Some(if ks.modifiers.shift {
        c.to_ascii_uppercase().to_string()
    } else {
        c.to_string()
    })
}

/// リンクを開く修飾キーが押されているか（Issue #763）。
///
/// **リンク経路（ターミナルの URL / パス・PDF 注釈・Markdown・リリースノート）は
/// 全部ここを通す**。`Modifiers::platform` を直接見ると、GPUI の platform 修飾は
/// Windows で Win キーになるので、Windows では Win+クリックを要求することになる
/// （OS のシェルに食われて実質押せない = #763 の症状）。
///
/// 判定の表そのものは `tako_core::platform::keys::link_modifier_active`（純粋関数）で、
/// ここは GPUI の `Modifiers` をその引数へ落とすだけの薄い層。**分岐をここへ書かない**
/// （書くと macOS の CI から Windows 側を検証できなくなる = #515 と同じ方針）
pub fn link_modifier_active(modifiers: &Modifiers) -> bool {
    tako_core::platform::keys::link_modifier_active(
        Platform::current(),
        modifiers.platform,
        modifiers.control,
    )
}

/// 「修飾 + クリック / Enter」の主修飾キーが押されているか（Issue #1601）。
///
/// **キーバインド表に無い「修飾 + クリック / Enter」の判定は全部ここを通す**
/// （ペイン / タブの × の確認スキップ・git のコミット確定・タスクの返答・設定の確定・
/// #2844 の修飾キーを押しながらのファイルのドロップ）。
/// `Modifiers::platform` を直接見ると Windows では Win キーになり、Win+クリック /
/// Win+Enter は OS が持っていて実質押せない（#1601 の症状）。
///
/// 判定の表そのものは `tako_core::platform::keys::platform_modifier_active`（純粋関数・
/// リンクの [`link_modifier_active`] と同じ表）で、ここは GPUI の `Modifiers` をその引数へ
/// 落とすだけの薄い層。**分岐をここへ書かない**。番犬は
/// `crates/tako-control/tests/issue1601_platform_modifier_watchdog.rs`
pub fn platform_modifier_active(modifiers: &Modifiers) -> bool {
    tako_core::platform::keys::platform_modifier_active(
        Platform::current(),
        modifiers.platform,
        modifiers.control,
    )
}

/// Web ビューのページがキー入力の宛先のあいだ、この打鍵をページへ渡すか tako が先取りするか
/// （Issue #326 / #2948）。
///
/// 判定の表と規則は `tako_core::platform::keys::webview_key_route`（純粋関数・macOS の NSEvent の
/// local monitor と Windows の WebView2 の AcceleratorKeyPressed が通る 1 実装）で、ここは
/// 「いまの OS の tako のキーバインド表（[`key_bindings`] = GPUI へ実際に登録している表）に
/// そのまま当たるか」を GPUI 自身の照合（`KeyBinding::match_keystrokes`）で求めて渡すだけの
/// 薄い層。**分岐をここへ書かない**
pub(crate) fn webview_key_route(ks: &Keystroke) -> tako_core::platform::keys::WebviewKeyRoute {
    webview_key_route_in(Platform::current(), &key_bindings(), ks)
}

/// [`webview_key_route`] の本体（表を引数で受ける = macOS 上から Windows の表で検証できる。#1203）
fn webview_key_route_in(
    platform: Platform,
    bindings: &[KeyBinding],
    ks: &Keystroke,
) -> tako_core::platform::keys::WebviewKeyRoute {
    // 1 打鍵のバインドに丸ごと当たる（Some(false)）ものだけを tako の割り当てとして数える
    let app_bound = bindings
        .iter()
        .any(|b| b.match_keystrokes(std::slice::from_ref(ks)) == Some(false));
    tako_core::platform::keys::webview_key_route(
        platform,
        &ks.key,
        tako_core::platform::keys::WebviewKeyMods {
            platform_key: ks.modifiers.platform,
            control: ks.modifiers.control,
            alt: ks.modifiers.alt,
            shift: ks.modifiers.shift,
        },
        app_bound,
    )
}

/// アプリ内の入力欄のキー処理が「貼り付け」として受ける打鍵か（Issue #2844）。
///
/// **入力欄の `"v"` の腕は全部ここを通す**（タスクの返答欄・git のブランチ名欄・設定窓の
/// 編集欄）。`"v" if modifiers.platform` と直読みすると Windows では Win+V を見る。
/// 判定の表は `tako_core::platform::keys::paste_key_active`（純粋関数）で、ここは
/// GPUI の `Keystroke` をその引数へ落とすだけの薄い層。**分岐をここへ書かない**。
///
/// 主経路はバインド表の `PasteClipboard`（[`is_paste_keystroke`] がその写し）で、ここは
/// 表に無い組み合わせの受け皿。二重に貼らないことは `貼り付けはバインド表の経路と二重に発火しない`
pub fn paste_key_active(ks: &Keystroke) -> bool {
    tako_core::platform::keys::paste_key_active(
        Platform::current(),
        &ks.key,
        ks.modifiers.platform,
        ks.modifiers.control,
        ks.modifiers.alt,
    )
}

/// リンクを開く修飾キーだけを立てた `Modifiers`（セルフテスト・検証の入力生成用）。
///
/// 合成イベントで `platform: true` を直書きすると、**Windows のセルフテストだけが
/// 落ちる**（実装は Ctrl を見るのに入力は Win キーを立てている）。入力側も
/// [`link_modifier_active`] と同じ表から組む
pub fn link_modifiers(active: bool) -> Modifiers {
    if !active {
        return Modifiers::default();
    }
    let windows = matches!(Platform::current(), Platform::Windows);
    Modifiers {
        platform: !windows,
        control: windows,
        ..Modifiers::default()
    }
}

/// リンクを開く修飾**ではない**ほうを立てた `Modifiers`（負の検証用。Issue #763）。
///
/// macOS なら control（Ctrl+クリック = 右クリック相当）、Windows なら platform
/// （Win+クリック = OS のシェルが持つ）を立てる。「この修飾では開かない」を
/// 実 GUI で確かめるための入力で、[`link_modifier_active`] は必ず false を返す
pub fn non_link_modifiers() -> Modifiers {
    let windows = matches!(Platform::current(), Platform::Windows);
    Modifiers {
        platform: windows,
        control: !windows,
        ..Modifiers::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ks(key: &str) -> Keystroke {
        Keystroke {
            modifiers: Modifiers::default(),
            key: key.into(),
            key_char: None,
        }
    }
    fn ks_char(key: &str, ch: &str) -> Keystroke {
        Keystroke {
            modifiers: Modifiers::default(),
            key: key.into(),
            key_char: Some(ch.into()),
        }
    }

    /// #546: `cmd-v` だけを貼り付けと見なす（他のキーを巻き込むと
    /// パレット等の入力欄で文字が打てなくなる）
    #[test]
    #[cfg(target_os = "macos")]
    fn 貼り付け判定はcmd_vのみ() {
        let cmd_v = Keystroke::parse("cmd-v").expect("cmd-v");
        assert!(is_paste_keystroke(&cmd_v));
        // 修飾なしの v は本文入力
        assert!(!is_paste_keystroke(&ks_char("v", "v")));
        // 別のコマンド combo
        assert!(!is_paste_keystroke(
            &Keystroke::parse("cmd-c").expect("cmd-c")
        ));
        assert!(!is_paste_keystroke(
            &Keystroke::parse("cmd-k").expect("cmd-k")
        ));
        // 追加修飾つきは別バインドの可能性があるので拾わない
        assert!(!is_paste_keystroke(
            &Keystroke::parse("cmd-alt-v").expect("cmd-alt-v")
        ));
        assert!(!is_paste_keystroke(
            &Keystroke::parse("ctrl-cmd-v").expect("ctrl-cmd-v")
        ));
        // ターミナルの literal-next（ctrl-v）は貼り付けではない
        assert!(!is_paste_keystroke(
            &Keystroke::parse("ctrl-v").expect("ctrl-v")
        ));
    }

    /// #585: 非 macOS では `cmd-v`（= Win+V）が OS に奪われて届かないので、
    /// [`platform_bindings`] が張るキーを [`is_paste_keystroke`] も見ていること。
    /// ここがずれると「入力欄にフォーカスがあるときだけ貼り付けが死ぬ」（#546 と同型）
    #[test]
    #[cfg(not(target_os = "macos"))]
    fn 貼り付け判定は非macosのペーストキーを拾う() {
        for spec in ["ctrl-v", "ctrl-shift-v", "shift-insert"] {
            assert!(
                is_paste_keystroke(&Keystroke::parse(spec).expect(spec)),
                "{spec} を貼り付けと判定していない"
            );
        }
        // 修飾なしの v は本文入力
        assert!(!is_paste_keystroke(&ks_char("v", "v")));
        // OS に奪われる platform 修飾つきは真にしない（届かないので拾っても無意味）
        assert!(!is_paste_keystroke(
            &Keystroke::parse("cmd-v").expect("cmd-v")
        ));
        // 別バインド / 別キー
        for spec in [
            "ctrl-c",
            "ctrl-shift-c",
            "ctrl-alt-v",
            "insert",
            "ctrl-insert",
        ] {
            assert!(
                !is_paste_keystroke(&Keystroke::parse(spec).expect(spec)),
                "{spec} を貼り付けと誤判定している"
            );
        }
    }

    /// #546 / #585: [`is_paste_keystroke`] とバインド表が食い違っていないこと。
    /// 判定を手書きで持っている以上、`PasteClipboard` の単発バインドは
    /// **全部**この判定に拾われなければならない（拾えないキーは入力欄で死ぬ）
    #[test]
    fn 貼り付け判定はペーストのバインドと一致する() {
        let mut checked = 0usize;
        for b in key_bindings() {
            if b.action().name() != "tako::PasteClipboard" {
                continue;
            }
            let ks: Vec<Keystroke> = b.keystrokes().iter().map(|k| k.inner().clone()).collect();
            // 単発キーストロークのバインドだけが handle_key の判定を通る
            if ks.len() != 1 {
                continue;
            }
            let k = &ks[0];
            // 非 macOS の platform 修飾つきは OS に奪われて届かない（判定対象外）
            if !cfg!(target_os = "macos") && k.modifiers.platform {
                continue;
            }
            assert!(
                is_paste_keystroke(k),
                "{:?} は PasteClipboard のバインドなのに is_paste_keystroke が拾わない",
                k
            );
            checked += 1;
        }
        assert!(checked > 0, "検査対象のペーストバインドが 1 本も無い");
    }
    /// #763: GPUI の `Modifiers` を通す薄い層が、正本の表と同じ答えを返す。
    ///
    /// 実 OS ぶんしか走らないので、**両 OS の分岐そのもの**は
    /// `tako_core::platform::keys` の単体（`リンクの修飾キーはosごとに1つだけ受理する`）
    /// が macOS 上から両方見る。ここが見るのは「配線が逆でないか」だけ
    #[test]
    fn リンク修飾の判定と入力生成が噛み合う() {
        assert!(link_modifier_active(&link_modifiers(true)));
        assert!(!link_modifier_active(&link_modifiers(false)));
        assert!(!link_modifier_active(&Modifiers::default()));
        assert!(
            !link_modifier_active(&non_link_modifiers()),
            "負の検証用の修飾でリンクが開いてしまう"
        );
        let only_platform = Modifiers {
            platform: true,
            ..Modifiers::default()
        };
        let only_control = Modifiers {
            control: true,
            ..Modifiers::default()
        };
        if cfg!(target_os = "windows") {
            assert!(link_modifier_active(&only_control));
            assert!(
                !link_modifier_active(&only_platform),
                "Win+クリックは受理しない"
            );
        } else {
            assert!(link_modifier_active(&only_platform));
            assert!(
                !link_modifier_active(&only_control),
                "macOS の Ctrl+クリックは右クリック相当なので受理しない"
            );
        }
    }

    fn ks_ctrl(key: &str) -> Keystroke {
        Keystroke {
            modifiers: Modifiers {
                control: true,
                ..Modifiers::default()
            },
            key: key.into(),
            key_char: None,
        }
    }
    fn ks_shift(key: &str) -> Keystroke {
        Keystroke {
            modifiers: Modifiers {
                shift: true,
                ..Modifiers::default()
            },
            key: key.into(),
            key_char: None,
        }
    }

    /// 既定モード（ModifiedOnly = 全ペイン共通）・CSI u が届くペインでのバイト変換
    fn keystroke_to_bytes_default(ks: &Keystroke) -> Option<Vec<u8>> {
        keystroke_to_bytes(ks, CsiUMode::ModifiedOnly, true)
    }

    #[test]
    fn 特殊キーは正しいバイト列を送る() {
        assert_eq!(
            keystroke_to_bytes_default(&ks("backspace")),
            Some(b"\x7f".to_vec())
        );
        assert_eq!(
            keystroke_to_bytes_default(&ks("enter")),
            Some(b"\r".to_vec())
        );
        assert_eq!(keystroke_to_bytes_default(&ks("tab")), Some(b"\t".to_vec()));
        assert_eq!(
            keystroke_to_bytes_default(&ks("escape")),
            Some(b"\x1b".to_vec())
        );
        assert_eq!(
            keystroke_to_bytes_default(&ks("up")),
            Some(b"\x1b[A".to_vec())
        );
        assert_eq!(
            keystroke_to_bytes_default(&ks("down")),
            Some(b"\x1b[B".to_vec())
        );
        assert_eq!(
            keystroke_to_bytes_default(&ks("right")),
            Some(b"\x1b[C".to_vec())
        );
        assert_eq!(
            keystroke_to_bytes_default(&ks("left")),
            Some(b"\x1b[D".to_vec())
        );
        assert_eq!(
            keystroke_to_bytes_default(&ks("home")),
            Some(b"\x1b[H".to_vec())
        );
        assert_eq!(
            keystroke_to_bytes_default(&ks("end")),
            Some(b"\x1b[F".to_vec())
        );
        assert_eq!(
            keystroke_to_bytes_default(&ks("pageup")),
            Some(b"\x1b[5~".to_vec())
        );
        assert_eq!(
            keystroke_to_bytes_default(&ks("pagedown")),
            Some(b"\x1b[6~".to_vec())
        );
        assert_eq!(
            keystroke_to_bytes_default(&ks("delete")),
            Some(b"\x1b[3~".to_vec())
        );
    }

    #[test]
    fn 修飾付き機能キーはxterm形式で送る() {
        assert_eq!(
            keystroke_to_bytes_default(&ks_shift("up")),
            Some(b"\x1b[1;2A".to_vec())
        );
        assert_eq!(
            keystroke_to_bytes_default(&ks_shift("delete")),
            Some(b"\x1b[3;2~".to_vec())
        );
        // Shift+Enter は xterm 形式に修飾表現が無いため CSI u で送る
        // （既定モードのアサートは「バックエンドペインは…」テスト側）
    }

    #[test]
    fn disambiguate有効時は修飾付きenterをcsi_uで送る() {
        assert_eq!(
            keystroke_to_bytes(&ks_shift("enter"), CsiUMode::Full, true),
            Some(b"\x1b[13;2u".to_vec())
        );
        assert_eq!(
            keystroke_to_bytes(&ks_ctrl("enter"), CsiUMode::Full, true),
            Some(b"\x1b[13;5u".to_vec())
        );
        assert_eq!(
            keystroke_to_bytes(&ks_shift("tab"), CsiUMode::Full, true),
            Some(b"\x1b[9;2u".to_vec())
        );
        assert_eq!(
            keystroke_to_bytes(&ks_shift("backspace"), CsiUMode::Full, true),
            Some(b"\x1b[127;2u".to_vec())
        );
        assert_eq!(
            keystroke_to_bytes(&ks("escape"), CsiUMode::Full, true),
            Some(b"\x1b[27u".to_vec())
        );
        assert_eq!(
            keystroke_to_bytes(&ks("enter"), CsiUMode::Full, true),
            Some(b"\r".to_vec())
        );
        assert_eq!(
            keystroke_to_bytes(&ks("tab"), CsiUMode::Full, true),
            Some(b"\t".to_vec())
        );
        assert_eq!(
            keystroke_to_bytes(&ks("backspace"), CsiUMode::Full, true),
            Some(b"\x7f".to_vec())
        );
    }

    #[test]
    fn 既定モードはesc単押しを素のescで送り修飾付きキーはcsi_uで送る() {
        assert_eq!(
            keystroke_to_bytes(&ks("escape"), CsiUMode::ModifiedOnly, true),
            Some(b"\x1b".to_vec())
        );
        assert_eq!(
            keystroke_to_bytes(&ks_shift("enter"), CsiUMode::ModifiedOnly, true),
            Some(b"\x1b[13;2u".to_vec())
        );
        assert_eq!(
            keystroke_to_bytes(&ks_shift("tab"), CsiUMode::ModifiedOnly, true),
            Some(b"\x1b[9;2u".to_vec())
        );
        assert_eq!(
            keystroke_to_bytes(&ks_shift("escape"), CsiUMode::ModifiedOnly, true),
            Some(b"\x1b[27;2u".to_vec())
        );
    }

    /// #729: CSI u を運べない器（psmux）のペインでは、修飾付き Enter だけを ESC CR（meta-Enter）へ
    /// 落とす。素の Enter と Enter 以外のキーはペインの器に依らない（Issue の対象は Enter だけ）
    #[test]
    fn issue729_csi_uを運べない器のペインでは修飾付きenterをesc_crで送る() {
        for mode in [CsiUMode::ModifiedOnly, CsiUMode::Full] {
            for key in [
                ks_shift("enter"),
                ks_ctrl("enter"),
                ks_mods("enter", None, alt()),
            ] {
                assert_eq!(
                    keystroke_to_bytes(&key, mode, false),
                    Some(b"\x1b\r".to_vec()),
                    "{key:?}"
                );
            }
            // 境界: 素の Enter は CR のまま（ESC CR にすると送信が改行に化ける）
            assert_eq!(
                keystroke_to_bytes(&ks("enter"), mode, false),
                Some(b"\r".to_vec())
            );
            // Enter 以外は器に依らない
            for key in [
                ks_shift("tab"),
                ks_shift("backspace"),
                ks("escape"),
                ks_shift("up"),
            ] {
                assert_eq!(
                    keystroke_to_bytes(&key, mode, false),
                    keystroke_to_bytes(&key, mode, true),
                    "{key:?}"
                );
            }
        }
        // 届くペイン（器なし・tmux の器）は CSI u のまま（#28）
        assert_eq!(
            keystroke_to_bytes(&ks_mods("enter", None, alt()), CsiUMode::ModifiedOnly, true),
            Some(b"\x1b[13;3u".to_vec())
        );
    }

    /// #729: GUI の打鍵と AI の送信（`tako_send_input` の keys）は修飾付き Enter を同じバイト列にする
    /// （1 実装 = `tako_core::backend::modified_enter_bytes`。手で押すと改行できるのに AI から送ると
    /// 無反応、という差を作らない）
    #[test]
    fn issue729_修飾付きenterは打鍵とkeysで同じバイト列になる() {
        let pairs = [
            (ks_shift("enter"), "S-Enter"),
            (ks_ctrl("enter"), "C-Enter"),
            (ks_mods("enter", None, alt()), "M-Enter"),
            (ks("enter"), "Enter"),
        ];
        for extended_keys in [true, false] {
            for (key, name) in &pairs {
                assert_eq!(
                    keystroke_to_bytes(key, CsiUMode::ModifiedOnly, extended_keys),
                    tako_core::backend::key_name_bytes_in(name, extended_keys),
                    "{name} extended_keys={extended_keys}"
                );
            }
        }
    }

    #[test]
    fn ctrl英字はc0制御コードを送る() {
        assert_eq!(keystroke_to_bytes_default(&ks_ctrl("a")), Some(vec![0x01]));
        assert_eq!(keystroke_to_bytes_default(&ks_ctrl("c")), Some(vec![0x03]));
        assert_eq!(keystroke_to_bytes_default(&ks_ctrl("u")), Some(vec![0x15]));
        assert_eq!(keystroke_to_bytes_default(&ks_ctrl("z")), Some(vec![0x1a]));
    }

    #[test]
    fn 印字可能文字はkey_charをそのまま送る() {
        assert_eq!(
            keystroke_to_bytes_default(&ks_char("a", "a")),
            Some(b"a".to_vec())
        );
        assert_eq!(
            keystroke_to_bytes_default(&ks_char("space", " ")),
            Some(b" ".to_vec())
        );
        assert_eq!(
            keystroke_to_bytes_default(&ks_char("a", "あ")),
            Some("あ".as_bytes().to_vec())
        );
        assert_eq!(keystroke_to_bytes_default(&ks("f5")), None);
    }

    #[test]
    fn imeのrange先頭は擬似ドキュメント内へ解釈する() {
        use crate::clamp_ime_range_start;
        assert_eq!(clamp_ime_range_start(0, 4, None), 0);
        assert_eq!(clamp_ime_range_start(4, 4, Some(&(2..4))), 4);
        assert_eq!(clamp_ime_range_start(100, 4, Some(&(2..4))), 2);
        assert_eq!(clamp_ime_range_start(100, 4, None), 4);
    }

    /// #103: cmd-q → Quit のバインドが存在し、コンテキスト述語なし
    /// （= フォーカス喪失で context stack が空でもマッチする）であることを固定する。
    /// 発火側（グローバル on_action）はセルフテスト最終項目が e2e で検証する
    #[test]
    fn cmd_qはコンテキスト述語なしでquitにバインドされている() {
        let bindings = key_bindings();
        // 非 macOS では `ctrl-shift-q` も張る（#585）。ここで見たいのは cmd-q の側なので
        // platform 修飾を持つバインドに絞る
        let quit: Vec<_> = bindings
            .iter()
            .filter(|b| b.action().name() == "tako::Quit")
            .filter(|b| b.keystrokes().iter().any(|k| k.inner().modifiers.platform))
            .collect();
        assert_eq!(quit.len(), 1, "cmd 修飾の Quit バインドはちょうど 1 個");
        let ks = quit[0].keystrokes();
        assert_eq!(ks.len(), 1, "単発キーストローク");
        assert_eq!(ks[0].inner().key, "q");
        assert!(ks[0].inner().modifiers.platform, "cmd 修飾");
        assert!(
            quit[0].predicate().is_none(),
            "コンテキスト述語なし（どのフォーカス状態でもマッチ）"
        );
    }

    /// 修飾を明示したキーストローク（`key_char` は実機で来る形をそのまま渡す）
    fn ks_mods(key: &str, key_char: Option<&str>, mods: Modifiers) -> Keystroke {
        Keystroke {
            modifiers: mods,
            key: key.into(),
            key_char: key_char.map(Into::into),
        }
    }
    fn alt() -> Modifiers {
        Modifiers {
            alt: true,
            ..Modifiers::default()
        }
    }
    fn alt_shift() -> Modifiers {
        Modifiers {
            alt: true,
            shift: true,
            ..Modifiers::default()
        }
    }
    /// AltGr（Windows では Ctrl+Alt として届く）
    fn altgr() -> Modifiers {
        Modifiers {
            alt: true,
            control: true,
            ..Modifiers::default()
        }
    }

    /// #575: 非 macOS では Alt = meta。印字文字に ESC を前置して PTY へ送る
    /// （Claude Code の Alt+V = クリップボード画像貼り付けがこの形を要求する）
    #[test]
    fn alt付き印字文字は非macosでescを前置する() {
        // Linux 等、key_char に文字が入って届く形
        assert_eq!(
            printable_to_bytes(&ks_mods("v", Some("v"), alt()), true),
            Some(b"\x1bv".to_vec())
        );
        // Windows 実機の形: Alt 単独では ToUnicode が文字を返さず key_char が None。
        // ここで key へフォールバックしないと従来どおり何も送れない（= 無反応の再現）
        assert_eq!(
            printable_to_bytes(&ks_mods("v", None, alt()), true),
            Some(b"\x1bv".to_vec())
        );
        // Shift+Alt+英字。GPUI Windows は英字を shift 変換しないので key は小文字で届く
        assert_eq!(
            printable_to_bytes(&ks_mods("v", None, alt_shift()), true),
            Some(b"\x1bV".to_vec())
        );
        // 記号は GPUI 側で shift 変換済み（shift が下ろされる）ため key をそのまま使う
        assert_eq!(
            printable_to_bytes(&ks_mods("@", None, alt()), true),
            Some(b"\x1b@".to_vec())
        );
        // 空の key_char は「文字が無い」と同じ扱い（key へフォールバックする）
        assert_eq!(
            printable_to_bytes(&ks_mods("v", Some(""), alt()), true),
            Some(b"\x1bv".to_vec())
        );
    }

    /// alt なしの印字文字は従来どおり（ESC を付けない）
    #[test]
    fn alt無しの印字文字はkey_charをそのまま送る() {
        assert_eq!(
            printable_to_bytes(&ks_mods("v", Some("v"), Modifiers::default()), true),
            Some(b"v".to_vec())
        );
        assert_eq!(
            printable_to_bytes(&ks_mods("a", Some("あ"), Modifiers::default()), true),
            Some("あ".as_bytes().to_vec())
        );
        // key へのフォールバックは meta のときだけ（key_char 無し = 送るものが無い）
        assert_eq!(
            printable_to_bytes(&ks_mods("v", None, Modifiers::default()), true),
            None
        );
        assert_eq!(
            printable_to_bytes(&ks_mods("v", Some(""), Modifiers::default()), true),
            None
        );
    }

    /// AltGr（Ctrl+Alt）は欧州配列の @ / { 等の**文字入力**。ESC を前置すると壊れる
    #[test]
    fn altgrの文字はescを前置しない() {
        assert_eq!(
            printable_to_bytes(&ks_mods("2", Some("@"), altgr()), true),
            Some(b"@".to_vec())
        );
        assert_eq!(
            printable_to_bytes(&ks_mods("7", Some("{"), altgr()), true),
            Some(b"{".to_vec())
        );
        // AltGr で文字が出ないキーは従来どおり何も送らない（key へ落ちない）
        assert_eq!(printable_to_bytes(&ks_mods("v", None, altgr()), true), None);
    }

    /// macOS の Option は文字入力の一部（Option+V = 「√」）。挙動を変えてはならない
    #[test]
    fn macos相当ではaltを素通しする() {
        assert_eq!(
            printable_to_bytes(&ks_mods("v", Some("√"), alt()), false),
            Some("√".as_bytes().to_vec())
        );
        // key へのフォールバックもしない（修正前と同じく None）
        assert_eq!(printable_to_bytes(&ks_mods("v", None, alt()), false), None);
        assert_eq!(
            printable_to_bytes(&ks_mods("v", None, alt_shift()), false),
            None
        );
    }

    /// 機能キー・名前つきキーは meta でも文字を作らない（"\x1bf5" のような化けを出さない）
    #[test]
    fn 機能キーはmetaでも文字にしない() {
        assert_eq!(
            keystroke_to_bytes_default(&ks_mods("f5", None, alt())),
            None
        );
        assert_eq!(
            keystroke_to_bytes_default(&ks_mods("space", None, alt())),
            None
        );
    }

    /// #575: 実プラットフォームの既定（`ALT_IS_META`）が `keystroke_to_bytes` に
    /// 配線されていることを固定する。非 macOS で Alt+V が meta にならなければ
    /// Claude Code の画像ペーストは届かない
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn 非macosではalt_vがmetaで送られる() {
        const { assert!(ALT_IS_META) };
        assert_eq!(
            keystroke_to_bytes_default(&ks_mods("v", None, alt())),
            Some(b"\x1bv".to_vec()),
            "Alt+V が ESC 前置で送られない（Claude Code の画像ペーストが無反応になる）"
        );
        assert_eq!(
            keystroke_to_bytes_default(&ks_mods("v", Some("v"), alt())),
            Some(b"\x1bv".to_vec())
        );
        // AltGr は素通し（回帰防止）
        assert_eq!(
            keystroke_to_bytes_default(&ks_mods("2", Some("@"), altgr())),
            Some(b"@".to_vec())
        );
    }

    /// macOS 側は Option の文字入力（√）がそのまま PTY へ届く
    #[cfg(target_os = "macos")]
    #[test]
    fn macosではaltにescを前置しない() {
        const { assert!(!ALT_IS_META) };
        assert_eq!(
            keystroke_to_bytes_default(&ks_mods("v", Some("√"), alt())),
            Some("√".as_bytes().to_vec())
        );
        assert_eq!(keystroke_to_bytes_default(&ks_mods("v", None, alt())), None);
    }

    /// 指定アクションのバインドのうち、platform（cmd / Win）修飾を使わないものを集める
    fn 非platform修飾のバインド(action: &str) -> Vec<Vec<Keystroke>> {
        key_bindings()
            .iter()
            .filter(|b| b.action().name() == action)
            .map(|b| {
                b.keystrokes()
                    .iter()
                    .map(|k| k.inner().clone())
                    .collect::<Vec<_>>()
            })
            .filter(|ks| !ks.iter().any(|k| k.modifiers.platform))
            .collect()
    }

    /// #467: Windows では GPUI の `cmd` = platform 修飾が Win キーに解決され、
    /// Win+V は OS のクリップボード履歴に奪われる。platform 修飾を使わない
    /// ペースト経路が最低 1 本残っていることを固定する
    /// （`platform_bindings` を消すとこのテストが落ちる）
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn 非macosではplatform修飾なしのペーストバインドが存在する() {
        let paste = 非platform修飾のバインド("tako::PasteClipboard");
        assert!(
            !paste.is_empty(),
            "PasteClipboard に platform 修飾なしのバインドが 1 本も無い（Windows から到達不能）"
        );
        // OS 慣習の 3 経路が揃っていること
        let 単発 =
            |ks: &Vec<Keystroke>| -> Option<Keystroke> { (ks.len() == 1).then(|| ks[0].clone()) };
        let has = |key: &str, ctrl: bool, shift: bool| {
            paste.iter().filter_map(単発).any(|k| {
                k.key == key
                    && k.modifiers.control == ctrl
                    && k.modifiers.shift == shift
                    && !k.modifiers.alt
            })
        };
        assert!(has("v", true, false), "ctrl-v が無い");
        assert!(has("v", true, true), "ctrl-shift-v が無い");
        assert!(has("insert", false, true), "shift-insert が無い");

        // コピーも同様に platform 修飾なしの経路が要る（ctrl-shift-c）。
        // Ctrl+C 単独は SIGINT のままでなければならないので shift 必須
        let copy = 非platform修飾のバインド("tako::CopySelection");
        let copy_keys: Vec<Keystroke> = copy.iter().filter_map(単発).collect();
        assert!(
            copy_keys
                .iter()
                .any(|k| k.key == "c" && k.modifiers.control && k.modifiers.shift),
            "ctrl-shift-c が無い"
        );
        assert!(
            !copy_keys
                .iter()
                .any(|k| k.key == "c" && k.modifiers.control && !k.modifiers.shift),
            "ctrl-c を奪うと SIGINT が送れなくなる"
        );
    }

    /// #585: 指定のキーストローク（"ctrl-shift-t" 等）に一致するバインドのアクション名。
    ///
    /// GPUI の一致判定は `Keystroke::should_match` の
    /// 「`target.inner.modifiers == self.modifiers && target.inner.key == self.key`」
    /// （IME 由来の key_char 経路を除く完全一致）なので、ここも inner の完全一致で
    /// 照合する。`KeyBinding::new` は `DummyKeyboardMapper` を使う ＝ inner は
    /// 書いた文字列の parse 結果そのままなので、この照合は実機の解決と同じ意味になる
    fn 一致するアクション(spec: &str) -> Vec<String> {
        let want: Vec<Keystroke> = spec
            .split_whitespace()
            .map(|s| Keystroke::parse(s).expect("キーストロークとして解釈できる"))
            .collect();
        key_bindings()
            .iter()
            .filter(|b| {
                b.keystrokes().len() == want.len()
                    && b.keystrokes().iter().zip(&want).all(|(got, want)| {
                        let got = got.inner();
                        got.key == want.key && got.modifiers == want.modifiers
                    })
            })
            .map(|b| b.action().name().to_string())
            .collect()
    }

    /// #585 の対応表（Windows / Linux 側の割当）。表に書いた割当はすべてここに載せる
    #[cfg(not(target_os = "macos"))]
    fn 非macos割当表() -> Vec<(&'static str, &'static str)> {
        vec![
            // タブ
            ("ctrl-shift-t", "tako::NewTab"),
            ("ctrl-shift-w", "tako::ClosePane"),
            ("ctrl-tab", "tako::NextTab"),
            ("ctrl-shift-tab", "tako::PrevTab"),
            ("ctrl-1", "tako::ActivateTab1"),
            ("ctrl-2", "tako::ActivateTab2"),
            ("ctrl-3", "tako::ActivateTab3"),
            ("ctrl-4", "tako::ActivateTab4"),
            ("ctrl-5", "tako::ActivateTab5"),
            ("ctrl-6", "tako::ActivateTab6"),
            ("ctrl-7", "tako::ActivateTab7"),
            ("ctrl-8", "tako::ActivateTab8"),
            ("ctrl-9", "tako::ActivateTab9"),
            ("ctrl-shift-n", "tako::NewWindow"),
            ("ctrl-shift-q", "tako::Quit"),
            // ペイン
            ("ctrl-shift-d", "tako::SplitRight"),
            ("ctrl-shift-e", "tako::SplitDown"),
            ("alt-left", "tako::FocusLeft"),
            ("alt-right", "tako::FocusRight"),
            ("alt-up", "tako::FocusUp"),
            ("alt-down", "tako::FocusDown"),
            ("alt-shift-right", "tako::WidenPane"),
            ("alt-shift-left", "tako::NarrowPane"),
            ("alt-shift-down", "tako::TallenPane"),
            ("alt-shift-up", "tako::ShortenPane"),
            // クリップボード（#467）
            ("ctrl-v", "tako::PasteClipboard"),
            ("ctrl-shift-v", "tako::PasteClipboard"),
            ("shift-insert", "tako::PasteClipboard"),
            ("ctrl-shift-c", "tako::CopySelection"),
            // 表示
            ("ctrl-=", "tako::ZoomIn"),
            ("ctrl-+", "tako::ZoomIn"),
            ("ctrl--", "tako::ZoomOut"),
            ("ctrl-0", "tako::ResetZoom"),
            ("f11", "tako::ToggleFullScreen"),
            ("ctrl-shift-b", "tako::ToggleSidebar"),
            // 編集・プレビュー
            ("ctrl-shift-s", "tako::SavePreview"),
            ("ctrl-shift-a", "tako::SelectAll"),
            ("ctrl-shift-z", "tako::UndoPreview"),
            ("ctrl-shift-y", "tako::RedoPreview"),
            ("ctrl-shift-f", "tako::FindPreview"),
            // 開く・設定
            ("ctrl-shift-o", "tako::OpenDirectory"),
            ("ctrl-shift-r", "tako::OpenRepository"),
            ("ctrl-,", "tako::OpenSettings"),
            // コマンドパレット
            ("ctrl-shift-p", "tako::OpenCommandPalette"),
            ("ctrl-shift-k", "tako::OpenCommandPalette"),
            // ジャンプ履歴（#1677。Ctrl+- は縮小なので JetBrains 系の Ctrl+Alt+← / →）
            ("ctrl-alt-left", "tako::JumpBack"),
            ("ctrl-alt-right", "tako::JumpForward"),
            // 整形（#1683。Zed / VS Code（Linux）と同じ）
            ("ctrl-shift-i", "tako::FormatDocument"),
            // ホバー情報（#1893。整形と同じ shift 段・H = Hover）
            ("ctrl-shift-h", "tako::ShowHover"),
            // 横断検索（#1694。Ctrl+Shift+F はファイル内の検索なので G = grep）
            ("ctrl-shift-g", "tako::FindInFiles"),
        ]
    }

    /// #585: Windows では cmd-（= Win キー）が OS に奪われて全滅するため、
    /// 対応表どおりの Windows 慣習バインドが解決できることを固定する
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn 非macosは対応表どおりのバインドで解決できる() {
        for (spec, action) in 非macos割当表() {
            let actions = 一致するアクション(spec);
            assert!(
                actions.iter().any(|a| a == action),
                "{spec} → {action} のバインドが無い（解決結果: {actions:?}）"
            );
        }
    }

    /// #585: シェル / TUI へ届くべきキーを奪っていない。
    /// Ctrl+英字は C0 制御コード（Ctrl+C = SIGINT 等）、Shift+Enter は Claude Code の
    /// 改行、Shift+Tab はモード切替、Alt+英字は #575 の meta 入力（Alt+V = 画像貼り付け）
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn 端末へ流すべきキーを奪っていない() {
        for spec in [
            "ctrl-a",
            "ctrl-b",
            "ctrl-c",
            "ctrl-d",
            "ctrl-e",
            "ctrl-f",
            "ctrl-g",
            "ctrl-h",
            "ctrl-i",
            "ctrl-j",
            "ctrl-k",
            "ctrl-l",
            "ctrl-m",
            "ctrl-n",
            "ctrl-o",
            "ctrl-p",
            "ctrl-q",
            "ctrl-r",
            "ctrl-s",
            "ctrl-t",
            "ctrl-u",
            "ctrl-w",
            "ctrl-x",
            "ctrl-y",
            "ctrl-z",
            // readline の単語移動（\x1b[1;5C）
            "ctrl-left",
            "ctrl-right",
            // 素のキーと TUI が使う修飾つきキー
            "tab",
            "shift-tab",
            "enter",
            "shift-enter",
            "ctrl-enter",
            "escape",
            "space",
            "backspace",
            // #575 の meta 経路
            "alt-v",
            "alt-b",
            "alt-f",
            "alt-d",
            "alt-enter",
        ] {
            assert!(
                一致するアクション(spec).is_empty(),
                "{spec} を奪っている（端末入力が壊れる）"
            );
        }
    }

    /// #585: 追加バインドが「割当の原則」を守っているかの番犬。
    /// 原則を破るバインドを足すとここで落ちる
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn 非macos追加バインドは割当の原則を守っている() {
        for b in key_bindings() {
            let keystrokes: Vec<Keystroke> =
                b.keystrokes().iter().map(|k| k.inner().clone()).collect();
            // platform 修飾つき = macOS 用の元バインド（Windows では Win キーで届かない）
            if keystrokes.iter().any(|k| k.modifiers.platform) {
                continue;
            }
            let action = b.action().name().to_string();
            for k in keystrokes {
                let m = k.modifiers;
                let 英字 = k.key.len() == 1 && k.key.chars().all(|c| c.is_ascii_alphabetic());
                if m.control && !m.shift && !m.alt && 英字 {
                    assert_eq!(
                        k.key, "v",
                        "{action}: ctrl-{} は C0 制御コードを奪う（例外はペーストの ctrl-v だけ）",
                        k.key
                    );
                }
                if m.alt {
                    assert!(
                        matches!(k.key.as_str(), "left" | "right" | "up" | "down"),
                        "{action}: alt-{} は #575 の meta 入力を奪う（alt は矢印だけ）",
                        k.key
                    );
                }
                if !m.control && !m.alt && !m.shift {
                    assert_eq!(
                        k.key, "f11",
                        "{action}: 修飾なしのバインドは f11 のみ（素のキーは端末入力）"
                    );
                }
                if m.shift {
                    assert!(
                        英字 || k.key.len() > 1,
                        "{action}: shift+{} は GPUI Windows の正規化（シフト後の文字 + shift 無し）で一致しない",
                        k.key
                    );
                }
            }
        }
    }

    /// #585: 奪ったキーが「元々 PTY へ何も送っていない」か「同じバイトを送る経路が
    /// 別に残る」かのどちらかであることを実際の変換で示す
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn 奪ったキーは端末の入力手段を減らさない() {
        // Windows 実機で届く形（ctrl 付きは ToUnicode が文字を返さず key_char = None）
        let ctrl = |key: &str| Keystroke {
            modifiers: Modifiers {
                control: true,
                ..Modifiers::default()
            },
            key: key.into(),
            key_char: None,
        };
        // ctrl+数字 / ctrl+記号 / F キーは PTY へ 1 バイトも送っていない
        for key in ["0", "1", "5", "9", "=", "+", "-", ","] {
            assert_eq!(
                keystroke_to_bytes_default(&ctrl(key)),
                None,
                "ctrl-{key} が PTY へ送られている（奪うと入力手段が減る）"
            );
        }
        assert_eq!(keystroke_to_bytes_default(&ks("f11")), None);
        // ctrl+shift+英字 は ctrl+英字 と同じ C0 バイトに潰れる ＝ 奪っても
        // ctrl+英字 の側に同じ入力手段が残る
        for key in [
            "a", "b", "c", "d", "e", "f", "k", "n", "o", "p", "q", "r", "s", "t", "v", "w", "y",
            "z",
        ] {
            let mut shifted = ctrl(key);
            shifted.modifiers.shift = true;
            assert_eq!(
                keystroke_to_bytes_default(&shifted),
                keystroke_to_bytes_default(&ctrl(key)),
                "ctrl-shift-{key} が ctrl-{key} と別のバイトを送っている"
            );
        }
    }

    /// #602: ユーザー要望の「Ctrl+D でペイン分割」を**採らない**根拠を、
    /// 実際のバイト変換で残す。Ctrl+D は EOF（0x04）を PTY へ送っており、
    /// tako の主用途であるエージェント CLI ほどこれを使う（Claude Code / codex の
    /// 終了、REPL の終了、`cat > file` の入力終端）。GPUI はアクションを
    /// `on_key_down` より先に発火して伝播を止めるので、奪うと代替手段が消える
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn ctrl_dはeofなので分割に使えない() {
        assert_eq!(
            keystroke_to_bytes_default(&ks_ctrl("d")),
            Some(vec![0x04]),
            "Ctrl+D が EOF(0x04) を送っていない（前提が変わったら判断をやり直すこと）"
        );
        assert!(
            一致するアクション("ctrl-d").is_empty(),
            "Ctrl+D を奪うと EOF の送出手段が無くなる"
        );
        // 代替として実在すべき分割キー（Cmd+D と同じ D を shift 段へ逃がした形）
        assert!(
            一致するアクション("ctrl-shift-d")
                .iter()
                .any(|a| a == "tako::SplitRight"),
            "ctrl-shift-d → SplitRight が無い"
        );
        assert!(
            一致するアクション("ctrl-shift-e")
                .iter()
                .any(|a| a == "tako::SplitDown"),
            "ctrl-shift-e → SplitDown が無い"
        );
        // Ctrl+Shift+D を奪っても Ctrl+D 側の EOF は無傷（同じ 0x04 へ潰れる）
        let mut shifted = ks_ctrl("d");
        shifted.modifiers.shift = true;
        assert_eq!(keystroke_to_bytes_default(&shifted), Some(vec![0x04]));
    }

    /// #602: Windows には正規の終了手段が無い（`handle_window_close` は最後の 1 枚でも
    /// プロセスを残し、`gpui_windows::close_one_window` は「最後の 1 枚だったか」を
    /// 捨てて `PostQuitMessage` を出さず、`on_reopen` は Windows で発火しない）。
    /// キーボードから届く Quit を 1 本確保する
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn 非macosにはplatform修飾なしのquitバインドがある() {
        assert!(
            !非platform修飾のバインド("tako::Quit").is_empty(),
            "Quit に platform 修飾なしのバインドが無い（Windows から到達不能）"
        );
        assert!(
            一致するアクション("ctrl-shift-q")
                .iter()
                .any(|a| a == "tako::Quit"),
            "ctrl-shift-q → Quit が無い"
        );
        assert!(
            一致するアクション("ctrl-q").is_empty(),
            "Ctrl+Q 単独は XON（フロー制御）なので奪わない"
        );
    }

    /// #602: macOS 固有アクションのバインドが非 macOS に漏れていない。
    /// `cmd-alt-h` は Windows で **Win+Alt+H** になる。これが届いた場合
    /// `HideOthers` → `gpui_windows::hide_other_apps` = `unimplemented!()` で
    /// **panic ＝ アプリごと abort**（器の無いペインは全滅）するため、経路ごと塞ぐ
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn 非macosにmacos固有アクションのバインドが無い() {
        for action in ["tako::HideApp", "tako::HideOthers", "tako::MinimizeWindow"] {
            assert!(
                key_bindings().iter().all(|b| b.action().name() != action),
                "{action} のバインドが非 macOS に残っている"
            );
        }
        // `macos_only_bindings()` は「macOS だけに張る表」**そのもの**なので常に非空。
        // #1278 まで `is_empty()` を見ていたが、このテストは非 macOS でしか
        // コンパイルされない（= macOS の CI では 1 度も走らない）ので、
        // 実機の Windows で初めて落ちた。見るべきは「表の中身が非 macOS の
        // `key_bindings()` へ漏れていない」ことなので、**表の側から**同じことを言う
        // （表が増えても上のリテラル 3 本と違ってこの検査は効く）
        let table = macos_only_bindings();
        let macos_only: Vec<&str> = table.iter().map(|b| b.action().name()).collect();
        assert_eq!(
            macos_only.len(),
            MACOS_ONLY.len(),
            "macOS 専用の表の本数が打鍵の一覧と合っていない: {macos_only:?}"
        );
        assert!(
            key_bindings()
                .iter()
                .all(|b| !macos_only.contains(&b.action().name())),
            "macOS 専用の表のアクションが非 macOS のバインドへ漏れている: {macos_only:?}"
        );
    }

    /// macOS だけに張るバインド（#602）。Windows では Win キーへ解決されて
    /// OS と衝突するうえ、`HideOthers` は `unimplemented!()` で app ごと落とす
    const MACOS_ONLY: [&str; 3] = ["cmd-h", "cmd-alt-h", "cmd-m"];

    /// #585: macOS のバインド 45 本（cmd- 40 + ctrl-cmd- 5）は Windows 対応で
    /// 1 本も変えない。両プラットフォームで実行して固定する
    /// （#602 で [`MACOS_ONLY`] の 3 本だけ非 macOS のビルドから外したので、
    /// 表そのものは 45 行のまま保ち、**どちらのプラットフォームでも表を検査する**。
    /// 非 macOS では 3 本が「存在しないこと」を逆向きに固定する）
    #[test]
    fn macos側のバインド45本は不変() {
        let macos割当表 = [
            ("cmd-d", "tako::SplitRight"),
            ("cmd-shift-d", "tako::SplitDown"),
            ("cmd-w", "tako::ClosePane"),
            ("cmd-t", "tako::NewTab"),
            ("cmd-shift-]", "tako::NextTab"),
            ("cmd-shift-[", "tako::PrevTab"),
            ("cmd-alt-left", "tako::FocusLeft"),
            ("cmd-alt-right", "tako::FocusRight"),
            ("cmd-alt-up", "tako::FocusUp"),
            ("cmd-alt-down", "tako::FocusDown"),
            ("ctrl-cmd-right", "tako::WidenPane"),
            ("ctrl-cmd-left", "tako::NarrowPane"),
            ("ctrl-cmd-down", "tako::TallenPane"),
            ("ctrl-cmd-up", "tako::ShortenPane"),
            ("cmd-c", "tako::CopySelection"),
            ("cmd-v", "tako::PasteClipboard"),
            ("cmd-s", "tako::SavePreview"),
            ("cmd-b", "tako::ToggleSidebar"),
            ("cmd-k", "tako::OpenCommandPalette"),
            ("cmd-q", "tako::Quit"),
            ("cmd-1", "tako::ActivateTab1"),
            ("cmd-2", "tako::ActivateTab2"),
            ("cmd-3", "tako::ActivateTab3"),
            ("cmd-4", "tako::ActivateTab4"),
            ("cmd-5", "tako::ActivateTab5"),
            ("cmd-6", "tako::ActivateTab6"),
            ("cmd-7", "tako::ActivateTab7"),
            ("cmd-8", "tako::ActivateTab8"),
            ("cmd-9", "tako::ActivateTab9"),
            ("cmd-=", "tako::ZoomIn"),
            ("cmd-+", "tako::ZoomIn"),
            ("cmd--", "tako::ZoomOut"),
            ("cmd-0", "tako::ResetZoom"),
            ("cmd-a", "tako::SelectAll"),
            ("cmd-o", "tako::OpenDirectory"),
            ("cmd-shift-o", "tako::OpenRepository"),
            ("cmd-shift-n", "tako::NewWindow"),
            ("cmd-,", "tako::OpenSettings"),
            ("cmd-z", "tako::UndoPreview"),
            ("cmd-shift-z", "tako::RedoPreview"),
            ("cmd-f", "tako::FindPreview"),
            ("cmd-h", "tako::HideApp"),
            ("cmd-alt-h", "tako::HideOthers"),
            ("cmd-m", "tako::MinimizeWindow"),
            ("ctrl-cmd-f", "tako::ToggleFullScreen"),
        ];
        assert_eq!(macos割当表.len(), 45, "macOS のバインドは 45 本");
        for (spec, action) in macos割当表 {
            let actions = 一致するアクション(spec);
            // macOS 固有の 3 本は非 macOS のビルドに存在しない（#602）
            if !cfg!(target_os = "macos") && MACOS_ONLY.contains(&spec) {
                assert!(
                    actions.is_empty(),
                    "{spec} が非 macOS に残っている（Win+Alt+H は unimplemented! で app ごと落ちる）"
                );
                continue;
            }
            assert!(
                actions.iter().any(|a| a == action),
                "{spec} → {action} が失われた（解決結果: {actions:?}）"
            );
        }
        let platform本数 = key_bindings()
            .iter()
            .filter(|b| b.keystrokes().iter().any(|k| k.inner().modifiers.platform))
            .count();
        // #1683: 整形の ⇧⌘I・#1893: ホバーの ⇧⌘H は macOS では platform 修飾で 1 本ずつ増える
        // （45 本は不変のまま。Windows の Ctrl+Shift+I / H は非 platform なので数に入らない）
        let 追加 = format_bindings(Platform::current())
            .into_iter()
            .chain(hover_bindings(Platform::current()))
            // #1694: 横断検索の ⇧⌘F も macOS では platform 修飾で 1 本
            .chain(find_in_files_bindings(Platform::current()))
            .filter(|b| b.keystrokes().iter().any(|k| k.inner().modifiers.platform))
            .count();
        let 期待 = if cfg!(target_os = "macos") {
            45 + 追加
        } else {
            45 - MACOS_ONLY.len() + 追加
        };
        assert_eq!(
            platform本数, 期待,
            "platform（cmd / Win）修飾のバインド本数が変わった"
        );
    }

    /// macOS 側は従来どおり cmd- のみ（#467 / #585 の追加バインドが漏れ出していない）。
    ///
    /// #1203 で表を `cfg` から `Platform` 引数へ移したので、**macOS 上でも Windows 上でも
    /// 同じことを検査できる**（以前は macOS の CI でしか走らなかった）
    ///
    /// **例外は #1677 のジャンプ履歴（⌃- / ⌃⇧-）だけ**。これは #585 の Windows 用
    /// バインドの漏れではなく macOS 向けに意図して張ったもので、PTY へ何も送らない
    /// ことを `macosのジャンプキーは端末へ何も送っていない` が実変換で固定している
    #[test]
    fn macosには非platform修飾のバインドが無い() {
        let jump: Vec<&str> = vec!["tako::JumpBack", "tako::JumpForward"];
        assert!(
            bindings_for(Platform::MacOs)
                .iter()
                .all(|b| jump.contains(&b.action().name())
                    || b.keystrokes().iter().all(|k| k.inner().modifiers.platform)),
            "macOS に非 platform 修飾のバインドが混入している"
        );
        // 例外は ctrl だけを使い、ジャンプ以外のアクションへ広がっていない
        assert_eq!(
            bindings_for(Platform::MacOs)
                .iter()
                .filter(|b| b.keystrokes().iter().any(|k| !k.inner().modifiers.platform))
                .count(),
            jump_bindings(Platform::MacOs).len(),
            "macOS の非 platform 修飾バインドがジャンプ履歴の割当より多い"
        );
        // 逆に Windows 側は #585 の追加バインドが確実に載っていること
        assert!(
            bindings_for(Platform::Windows)
                .iter()
                .any(|b| b.keystrokes().iter().any(|k| !k.inner().modifiers.platform)),
            "Windows に非 platform 修飾のバインドが 1 本も無い"
        );
    }

    /// #648: パレットに併記するショートカットが**バインド表と一致する**。
    /// 表示を手書きすると「書いてあるのに効かない」案内になるため、
    /// 導出元（[`key_bindings`]）と突き合わせて固定する
    #[test]
    fn パレットのショートカット表示はバインド表と一致する() {
        for (id, action) in [
            ("new-tab", "tako::NewTab"),
            ("split-right", "tako::SplitRight"),
            ("split-down", "tako::SplitDown"),
            ("toggle-files", "tako::ToggleSidebar"),
            ("format-document", "tako::FormatDocument"),
        ] {
            let hint = palette_shortcut(id)
                .unwrap_or_else(|| panic!("{id}: パレットにショートカットが出ていない"));
            // 表示の元になったバインドが、このプラットフォームで実際に届く形で実在する
            let matched = key_bindings().into_iter().any(|b| {
                b.action().name() == action
                    && b.keystrokes()
                        .iter()
                        .map(|k| format_keystroke_for(k.inner(), Platform::current()))
                        .collect::<Vec<_>>()
                        .join(" ")
                        == hint
            });
            assert!(matched, "{id}: 表示 \"{hint}\" に対応するバインドが無い");
        }
        // バインドを持たない項目に嘘のショートカットを出さない
        for id in [
            "toggle-theme",
            "panel-git",
            "toggle-drawer",
            "format-selection",
            "存在しないid",
        ] {
            assert_eq!(
                palette_shortcut(id),
                None,
                "{id}: バインドが無いのにショートカットを表示している"
            );
        }
    }

    /// #1677: macOS の ⌃- / ⌃⇧-（US = `ctrl-_` / JIS = `ctrl-=`）は PTY へ
    /// **1 バイトも送っていない**。GPUI macOS は ctrl 付きのキーの `key_char` を None で
    /// 届けるので、実機と同じ形の打鍵を実際の変換へ通して固定する。
    /// ここが落ちたら（= 何かを送るようになったら）ジャンプへ奪う判断をやり直すこと
    #[test]
    fn macosのジャンプキーは端末へ何も送っていない() {
        for binding in jump_bindings(Platform::MacOs) {
            for k in binding.keystrokes() {
                let k = k.inner();
                assert!(k.modifiers.control && !k.modifiers.platform && !k.modifiers.alt);
                assert_eq!(
                    keystroke_to_bytes_default(&ks_ctrl(&k.key)),
                    None,
                    "ctrl-{} が PTY へ送られている（奪うと端末の入力手段が減る）",
                    k.key
                );
            }
        }
    }

    /// #1683: 整形の打鍵が**両 OS で**既存の割当と衝突しない（同じキーに 2 つのアクションを張らない）
    #[test]
    fn 整形の打鍵は両osで既存の割当と衝突しない() {
        for platform in [Platform::MacOs, Platform::Windows] {
            let all = bindings_for(platform);
            let format = format_bindings(platform);
            assert_eq!(format.len(), 1, "{platform:?}: 整形の打鍵は 1 本");
            let mine = format[0].keystrokes()[0].inner().clone();
            let others: Vec<&str> = all
                .iter()
                .filter(|o| {
                    let k = o.keystrokes()[0].inner();
                    o.keystrokes().len() == 1
                        && k.key == mine.key
                        && k.modifiers == mine.modifiers
                        && o.action().name() != "tako::FormatDocument"
                })
                .map(|o| o.action().name())
                .collect();
            assert!(
                others.is_empty(),
                "{platform:?}: 整形の打鍵が {others:?} と衝突している"
            );
        }
    }

    /// #1893: ホバーの打鍵が**両 OS で**既存の割当（整形・ジャンプ・パレット・#585 の Windows の割当を
    /// 含む全部）と衝突しない（同じキーに 2 つのアクションを張らない）。⌘K（パレット）と 2 打鍵に
    /// しない（2 打鍵目を待つ間パレットの発火が遅れる）。バインド表の外でツリーが取る打鍵
    /// （⌘C / X / V・⌥⌘V・⇧↑ / ⇧↓・⌘⌫ / Delete）とも重ならない
    #[test]
    fn ホバーの打鍵は両osで既存の割当と衝突しない() {
        for platform in [Platform::MacOs, Platform::Windows] {
            let all = bindings_for(platform);
            let hover = hover_bindings(platform);
            assert_eq!(hover.len(), 1, "{platform:?}: ホバーの打鍵は 1 本");
            assert_eq!(
                hover[0].keystrokes().len(),
                1,
                "{platform:?}: 2 打鍵にしない（1 打鍵目の割当の発火が遅れる）"
            );
            let mine = hover[0].keystrokes()[0].inner().clone();
            let others: Vec<&str> = all
                .iter()
                .filter(|o| {
                    let k = o.keystrokes()[0].inner();
                    k.key == mine.key
                        && k.modifiers == mine.modifiers
                        && o.action().name() != "tako::ShowHover"
                })
                .map(|o| o.action().name())
                .collect();
            assert!(
                others.is_empty(),
                "{platform:?}: ホバーの打鍵が {others:?} と衝突している"
            );
            // 2 打鍵のバインドの 1 打鍵目にもなっていない（なっていればそちらの発火が遅れる）
            let prefixed: Vec<&str> = all
                .iter()
                .filter(|o| {
                    o.keystrokes().len() > 1 && {
                        let k = o.keystrokes()[0].inner();
                        k.key == mine.key && k.modifiers == mine.modifiers
                    }
                })
                .map(|o| o.action().name())
                .collect();
            assert!(prefixed.is_empty(), "{platform:?}: {prefixed:?}");
            // ツリーの行を選んでいるときの打鍵（#1860 / #1867 / #1895。バインド表ではなくサイドバーの
            // `on_key_down` が `tako_core::platform::keys` の判定で取る）にも当たらない
            let m = mine.modifiers;
            assert_eq!(
                tako_core::platform::keys::tree_select_key(
                    platform, &mine.key, m.platform, m.control, m.alt, m.shift
                ),
                None,
                "{platform:?}: ホバーの打鍵がツリーの範囲選択 / ごみ箱の打鍵と重なる"
            );
            assert_eq!(
                tako_core::platform::keys::tree_clip_key(
                    platform, &mine.key, m.platform, m.control, m.alt, m.shift, false
                ),
                None,
                "{platform:?}: ホバーの打鍵がツリーのコピー / 切り取り / 貼り付けの打鍵と重なる"
            );
        }
        // パレットに併記される（Windows はメニューバーが無く、パレットが打鍵を知る唯一の手段）
        for platform in [Platform::MacOs, Platform::Windows] {
            assert_eq!(
                shortcut_hint_for("tako::ShowHover", platform).as_deref(),
                Some(tako_core::platform::keys::show_hover(platform))
            );
        }
        assert_eq!(
            action_for_palette_command("show-hover"),
            Some("tako::ShowHover")
        );
    }

    /// #1694: 横断検索の打鍵が**両 OS で**既存の割当と衝突しない（ホバーと同じ検査。同じキーに
    /// 2 つのアクションを張らない・2 打鍵にしない・ツリーが取る打鍵とも重ならない）。
    /// macOS の ⇧⌘F はファイル内の検索 ⌘F・全画面 ⌃⌘F と別のキー
    #[test]
    fn 横断検索の打鍵は両osで既存の割当と衝突しない() {
        for platform in [Platform::MacOs, Platform::Windows] {
            let all = bindings_for(platform);
            let find = find_in_files_bindings(platform);
            assert_eq!(find.len(), 1, "{platform:?}: 横断検索の打鍵は 1 本");
            assert_eq!(
                find[0].keystrokes().len(),
                1,
                "{platform:?}: 2 打鍵にしない"
            );
            let mine = find[0].keystrokes()[0].inner().clone();
            let others: Vec<&str> = all
                .iter()
                .filter(|o| {
                    o.keystrokes().iter().any(|k| {
                        let k = k.inner();
                        k.key == mine.key && k.modifiers == mine.modifiers
                    }) && o.action().name() != "tako::FindInFiles"
                })
                .map(|o| o.action().name())
                .collect();
            assert!(
                others.is_empty(),
                "{platform:?}: 横断検索の打鍵が {others:?} と衝突している"
            );
            let m = mine.modifiers;
            assert_eq!(
                tako_core::platform::keys::tree_select_key(
                    platform, &mine.key, m.platform, m.control, m.alt, m.shift
                ),
                None,
                "{platform:?}: 横断検索の打鍵がツリーの範囲選択 / ごみ箱の打鍵と重なる"
            );
            assert_eq!(
                tako_core::platform::keys::tree_clip_key(
                    platform, &mine.key, m.platform, m.control, m.alt, m.shift, false
                ),
                None,
                "{platform:?}: 横断検索の打鍵がツリーのコピー / 切り取り / 貼り付けの打鍵と重なる"
            );
            // パレットに併記される（Windows はメニューバーが無く、パレットが打鍵を知る唯一の手段）
            assert_eq!(
                shortcut_hint_for("tako::FindInFiles", platform).as_deref(),
                Some(tako_core::platform::keys::find_in_files(platform))
            );
        }
        assert_eq!(
            action_for_palette_command("find-in-files"),
            Some("tako::FindInFiles")
        );
    }

    /// #1694: Windows の Ctrl+Shift+G は Ctrl+G と同じ 0x07（BEL）へ潰れる = 奪っても
    /// 端末の Ctrl+G は残る（#585 の「shift 段へ逃がす」原則の前提を実変換で固定する）
    #[test]
    fn ctrl_shift_gを奪ってもctrl_gのbelは残る() {
        let mut shifted = ks_ctrl("g");
        shifted.modifiers.shift = true;
        assert_eq!(
            keystroke_to_bytes_default(&ks_ctrl("g")),
            Some(vec![0x07]),
            "Ctrl+G が BEL（0x07）を送っていない（前提が変わったら判断をやり直すこと）"
        );
        assert_eq!(
            keystroke_to_bytes_default(&shifted),
            keystroke_to_bytes_default(&ks_ctrl("g")),
            "Ctrl+Shift+G が Ctrl+G と同じバイトへ潰れていない"
        );
    }

    /// #1893: Windows の Ctrl+Shift+H は Ctrl+H と同じ 0x08（Backspace）へ潰れる = 奪っても
    /// 端末の Ctrl+H は残る（#585 の「shift 段へ逃がす」原則の前提を実変換で固定する）
    #[test]
    fn ctrl_shift_hを奪ってもctrl_hのbackspaceは残る() {
        let mut shifted = ks_ctrl("h");
        shifted.modifiers.shift = true;
        assert_eq!(
            keystroke_to_bytes_default(&ks_ctrl("h")),
            Some(vec![0x08]),
            "Ctrl+H が 0x08 を送っていない（前提が変わったら判断をやり直すこと）"
        );
        assert_eq!(
            keystroke_to_bytes_default(&shifted),
            keystroke_to_bytes_default(&ks_ctrl("h")),
            "Ctrl+Shift+H が Ctrl+H と同じバイトへ潰れていない"
        );
    }

    /// #1683: Windows の Ctrl+Shift+I は Ctrl+I と同じ 0x09（Tab）へ潰れる = 奪っても
    /// 端末の Ctrl+I は残る（#585 の「shift 段へ逃がす」原則の前提を実変換で固定する）
    #[test]
    fn ctrl_shift_iを奪ってもctrl_iのtabは残る() {
        let mut shifted = ks_ctrl("i");
        shifted.modifiers.shift = true;
        assert_eq!(
            keystroke_to_bytes_default(&ks_ctrl("i")),
            Some(vec![0x09]),
            "Ctrl+I が Tab（0x09）を送っていない（前提が変わったら判断をやり直すこと）"
        );
        assert_eq!(
            keystroke_to_bytes_default(&shifted),
            keystroke_to_bytes_default(&ks_ctrl("i")),
            "Ctrl+Shift+I が Ctrl+I と同じバイトへ潰れていない"
        );
    }

    /// #1677: ジャンプの打鍵が**両 OS で**既存の割当と衝突しない。
    /// Windows の ⌃- は縮小（ZoomOut）なので別のキーへ逃がしてある = この検査が
    /// 「同じキーに 2 つのアクション」を名指しで落とす
    #[test]
    fn ジャンプの打鍵は両osで既存の割当と衝突しない() {
        for platform in [Platform::MacOs, Platform::Windows] {
            let all = bindings_for(platform);
            let jump = jump_bindings(platform);
            assert!(!jump.is_empty(), "{platform:?}: ジャンプの打鍵が無い");
            for b in &jump {
                let mine = b.keystrokes()[0].inner().clone();
                let others: Vec<&str> = all
                    .iter()
                    .filter(|o| {
                        let k = o.keystrokes()[0].inner();
                        o.keystrokes().len() == 1
                            && k.key == mine.key
                            && k.modifiers == mine.modifiers
                            && o.action().name() != b.action().name()
                    })
                    .map(|o| o.action().name())
                    .collect();
                assert!(
                    others.is_empty(),
                    "{platform:?}: {:?} が {} と {others:?} で衝突している",
                    mine,
                    b.action().name()
                );
            }
        }
        // 端末の単語移動（Ctrl+← / →）と Windows のフォーカス移動（Alt+← / →）は奪わない
        for spec in ["ctrl-left", "ctrl-right"] {
            let parsed = Keystroke::parse(spec).unwrap();
            for platform in [Platform::MacOs, Platform::Windows] {
                assert!(
                    jump_bindings(platform).iter().all(|b| {
                        let k = b.keystrokes()[0].inner();
                        !(k.key == parsed.key && k.modifiers == parsed.modifiers)
                    }),
                    "{platform:?}: {spec} をジャンプに奪っている"
                );
            }
        }
    }

    /// #1677: 案内の打鍵（`platform::keys::jump_back` / `jump_forward`）が実際の割当と一致する。
    /// macOS の進むだけは押す形（⌃⇧-）と届く字面（`ctrl-_` / `ctrl-=`）が違うので、
    /// 字面側の 2 本が揃っていることを別に見る
    #[test]
    fn ジャンプの案内はバインド表と一致する() {
        use tako_core::platform::keys;
        for platform in [Platform::MacOs, Platform::Windows] {
            assert_eq!(
                Some(keys::jump_back(platform).to_string()),
                shortcut_hint_for("tako::JumpBack", platform),
                "{platform:?}: 戻るの案内が割当と食い違う"
            );
        }
        assert_eq!(
            Some(keys::jump_forward(Platform::Windows).to_string()),
            shortcut_hint_for("tako::JumpForward", Platform::Windows)
        );
        let forward: Vec<String> = jump_bindings(Platform::MacOs)
            .iter()
            .filter(|b| b.action().name() == "tako::JumpForward")
            .map(|b| b.keystrokes()[0].inner().key.clone())
            .collect();
        assert_eq!(forward, vec!["_".to_string(), "=".to_string()]);
        assert_eq!(keys::jump_forward(Platform::MacOs), "\u{2303}\u{21e7}-");
    }

    /// #1203: 案内文（UI 文言 / CLI / MCP）へ載せる打鍵表記の正本
    /// `tako_core::platform::keys` が、**実際に張っているバインド**と一致していること。
    ///
    /// `shortcut_hint_for` が `Platform` を引数に取るので、macOS の CI からでも
    /// Windows 側の表記を突き合わせられる（片方の CI でしか見られないと、
    /// もう片方の列が黙って腐る）。ここが落ちたらキーを変えた側が正で、
    /// `platform/keys.rs` の文字列を直す
    #[test]
    fn 案内文の打鍵表記はバインド表と一致する() {
        for platform in [Platform::MacOs, Platform::Windows] {
            for (action, actual) in [
                (
                    "tako::OpenCommandPalette",
                    tako_core::platform::keys::command_palette(platform),
                ),
                (
                    "tako::SavePreview",
                    tako_core::platform::keys::save_preview(platform),
                ),
                (
                    "tako::FormatDocument",
                    tako_core::platform::keys::format_document(platform),
                ),
                (
                    "tako::ShowHover",
                    tako_core::platform::keys::show_hover(platform),
                ),
                (
                    "tako::FindInFiles",
                    tako_core::platform::keys::find_in_files(platform),
                ),
                // #2844: CLI `confirm-close` のヘルプが引く
                (
                    "tako::ClosePane",
                    tako_core::platform::keys::close_pane(platform),
                ),
                // #2854: CLI `tako edit search` のヘルプが引く
                (
                    "tako::FindPreview",
                    tako_core::platform::keys::find_preview(platform),
                ),
            ] {
                let from_bindings = shortcut_hint_for(action, platform).unwrap_or_else(|| {
                    panic!("{platform:?}: {action} に届くバインドが 1 本も無い")
                });
                assert_eq!(
                    actual, from_bindings,
                    "{platform:?}: 案内の {action} が \"{actual}\" なのに、実際のバインドは \"{from_bindings}\"\n\
                     → crates/tako-core/src/platform/keys.rs を実際のバインドへ合わせてください"
                );
            }
        }
    }

    /// #1601: バインド表に載っていない「修飾 + クリック」「修飾 + Enter」の修飾は
    /// **両 OS で押せる打鍵**（macOS = command / Windows = Ctrl）を案内し、判定も同じ表を見る。
    ///
    /// #1203 の時点では判定が GPUI の platform 修飾（Windows = Win キー）を直接見ていたので、
    /// Windows は案内ごと落としていた（`platform_modifier` が `None`）。#1601 で判定を
    /// `platform_modifier_active` へ寄せ、Windows を Ctrl へ移した（リンクの #763 と同じ表）
    #[test]
    fn platform修飾の案内は両osで押せる打鍵を出す() {
        use tako_core::platform::keys;
        assert_eq!(keys::platform_modifier(Platform::Windows).symbol, "Ctrl");
        assert_eq!(keys::modifier_enter(Platform::Windows), "Ctrl+Enter");
        assert_eq!(keys::modifier_click_prefix(Platform::Windows), "Ctrl+");
        // macOS 側は「バインド表の ⌘ と同じ記号」であること（記号がずれると
        // 同じ画面に ⌘ と Cmd が混在する）
        let cmd_k = Keystroke::parse("cmd-k").expect("cmd-k");
        let mac = format_keystroke_for(&cmd_k, Platform::MacOs);
        let symbol = keys::platform_modifier(Platform::MacOs).symbol;
        assert!(
            mac.starts_with(symbol),
            "バインド表は {mac:?} と書くのに案内の修飾記号は {symbol:?} で食い違っている"
        );
        // Windows 側も「バインド表が Ctrl と書く綴り」と同じ（`Ctrl+Shift+P` の `Ctrl`）
        let ctrl_k = Keystroke::parse("ctrl-shift-p").expect("ctrl-shift-p");
        let win = format_keystroke_for(&ctrl_k, Platform::Windows);
        let symbol = keys::platform_modifier(Platform::Windows).symbol;
        assert!(
            win.starts_with(&format!("{symbol}+")),
            "バインド表は {win:?} と書くのに案内の修飾記号は {symbol:?} で食い違っている"
        );
    }

    /// #1601: 「修飾 + Enter」の確定は入力欄のキー処理が見る（バインド表には無い）。
    /// バインド表が同じ打鍵（macOS = `cmd-enter` / Windows = `ctrl-enter`）を握っていると
    /// 入力欄へ届かず、案内どおりに押しても確定しない。**両 OS の表**を macOS 上から見る
    #[test]
    fn 修飾_enterはバインド表に奪われない() {
        for platform in [Platform::MacOs, Platform::Windows] {
            let spec = match platform {
                Platform::MacOs => "cmd-enter",
                Platform::Windows => "ctrl-enter",
            };
            let want = Keystroke::parse(spec).expect("enter の打鍵");
            let taken: Vec<String> = bindings_for(platform)
                .iter()
                .filter(|b| {
                    let ks = b.keystrokes();
                    ks.len() == 1
                        && ks[0].inner().key == want.key
                        && ks[0].inner().modifiers == want.modifiers
                })
                .map(|b| b.action().name().to_string())
                .collect();
            assert!(
                taken.is_empty(),
                "{platform:?}: {spec} をバインド表が握っている（入力欄の確定へ届かない）: {taken:?}"
            );
        }
    }

    /// #2844: 入力欄の貼り付けの 2 経路が同じ打鍵で二重に貼らないこと。**両 OS の表**を
    /// macOS 上から見る。
    ///
    /// 主経路はバインド表の `PasteClipboard`（`paste()` が入力欄へ振り分ける）、受け皿は
    /// 入力欄のキー処理の `"v"` の腕（[`paste_key_active`]）。GPUI は表が握った打鍵の
    /// アクションを `on_key_down` より先に配り、アクションはバブルで伝播を止める
    /// （gpui `window.rs` の `dispatch_key_event` → `dispatch_action_on_node`。ハンドラが
    /// `propagate()` を呼ばないことは番犬 `issue1601_platform_modifier_watchdog` の規則 6）。
    /// だから「表が握る打鍵」と「腕が受ける打鍵」の重なりは、表の側だけが貼る。照合は
    /// 実配送と同じ `Keymap::bindings_for_input` で、修飾 4 つの全組み合わせを見る:
    ///
    /// - 表が握る打鍵を腕が貼り付けと見るなら、表の側も `PasteClipboard` であること
    ///   （別のアクションだと、入力欄でその操作が走り案内どおりに貼れない）
    /// - 各 OS の主の貼り付け（macOS = ⌘V / Windows = Ctrl+V）は表が握り、腕も同じ打鍵を
    ///   貼り付けと見る（表が飛ばされる経路 = GPUI の `prefer_character_input` でも 0 回にならない）
    #[test]
    fn 貼り付けはバインド表の経路と二重に発火しない() {
        use tako_core::platform::keys;
        for platform in [Platform::MacOs, Platform::Windows] {
            let keymap = gpui::Keymap::new(bindings_for(platform));
            let mut by_table = 0usize;
            let mut by_arm_only = 0usize;
            for bits in 0u8..16 {
                let modifiers = Modifiers {
                    platform: bits & 1 != 0,
                    control: bits & 2 != 0,
                    alt: bits & 4 != 0,
                    shift: bits & 8 != 0,
                    ..Modifiers::default()
                };
                let ks = Keystroke {
                    modifiers,
                    key: "v".into(),
                    key_char: None,
                };
                let (bound, _) = keymap.bindings_for_input(std::slice::from_ref(&ks), &[]);
                let action = bound.first().map(|b| b.action().name().to_string());
                let arm = keys::paste_key_active(
                    platform,
                    &ks.key,
                    modifiers.platform,
                    modifiers.control,
                    modifiers.alt,
                );
                match action.as_deref() {
                    Some("tako::PasteClipboard") => by_table += 1,
                    // 表が握らない = 腕だけが受ける（貼るなら 1 回）
                    None => by_arm_only += usize::from(arm),
                    Some(other) => assert!(
                        !arm,
                        "{platform:?}: {modifiers:?}+V を表は {other} で握るのに、入力欄の腕は\
                         貼り付けと見ている（入力欄では表の {other} が走り、貼れない）"
                    ),
                }
            }
            let primary = match platform {
                Platform::MacOs => "cmd-v",
                Platform::Windows => "ctrl-v",
            };
            let want = Keystroke::parse(primary).expect("貼り付けの打鍵");
            let (bound, _) = keymap.bindings_for_input(std::slice::from_ref(&want), &[]);
            assert_eq!(
                bound.first().map(|b| b.action().name()),
                Some("tako::PasteClipboard"),
                "{platform:?}: {primary} を表が PasteClipboard で握っていない"
            );
            assert!(
                keys::paste_key_active(
                    platform,
                    &want.key,
                    want.modifiers.platform,
                    want.modifiers.control,
                    want.modifiers.alt
                ),
                "{platform:?}: {primary} を入力欄の腕が貼り付けと見ていない"
            );
            assert!(by_table >= 1, "{platform:?}: 表が握る V の貼り付けが無い");
            eprintln!(
                "{platform:?}: V の 16 組み合わせ = 表が貼る {by_table} / 腕だけが貼る {by_arm_only}"
            );
        }
    }

    /// #1203: 打鍵を含む案内文が Windows 構成で macOS の表記を出さないこと。
    ///
    /// **画面 / CLI に実際に出る文字列**を両プラットフォーム分組んで見る
    /// （`settings_sleep::SleepTabPlan::visible_texts` = #727 と同じ形）。
    /// 描画側に文言を足したらこちらにも足す
    fn key_hint_texts(platform: Platform) -> Vec<String> {
        use tako_core::platform::keys;
        use tako_core::ui_mode::TerminalReason;
        let mut out = vec![
            // タブバーの検索ボックスのバッジ
            keys::command_palette(platform).to_string(),
            // プレビューの保存ボタン
            crate::ui_text::preview::save_with_key(keys::save_preview(platform)),
            // SSH 先へ送れていない間の「送り直す」ボタン（#3200）
            crate::ui_text::remote_folder::preview_resend_with_key(keys::save_preview(platform)),
            // git パネルのコミット入力欄
            crate::ui_text::panel::git_commit_placeholder("main", &keys::modifier_enter(platform)),
            // 設定の「settings.json 直接編集」
            crate::ui_text::settings::advanced_edit_help(keys::platform_modifier(platform)),
            // 確認ダイアログのスキップ案内（#1601 で Windows も Ctrl+クリックで出る）
            crate::ui_text::dialog::close_skip_hint(&keys::modifier_click_prefix(platform)),
        ];
        // `tako ui-mode` の next_step（CLI / MCP の機械可読な案内）
        if let Some(step) = TerminalReason::ModeTerminal.next_step_for(platform) {
            out.push(step.ja().to_string());
            out.push(step.en().to_string());
        }
        out
    }

    #[test]
    fn windowsの案内文にmacosのキー表記が出ない() {
        crate::ui_text::tests_support::for_each_lang(|| {
            let texts = key_hint_texts(Platform::Windows);
            for t in &texts {
                assert!(
                    !t.contains('\u{2318}'),
                    "Windows の案内に ⌘ が出ている: {t:?}"
                );
                assert!(!t.contains("Cmd"), "Windows の案内に Cmd が出ている: {t:?}");
                assert!(
                    !t.contains("Win+"),
                    "Windows の案内に Win+ が出ている（押せない打鍵は案内しない）: {t:?}"
                );
            }
            // 「何も組んでいないから通った」を防ぐ
            assert!(texts.len() >= 6, "検査対象の文言が少なすぎる: {texts:?}");
            assert!(
                texts.iter().any(|t| t.contains("Ctrl+Shift+P")),
                "パレットの実キーが案内に出ていない: {texts:?}"
            );
            assert!(
                texts.iter().any(|t| t.contains("Ctrl+Shift+S")),
                "保存の実キーが案内に出ていない: {texts:?}"
            );
            // #1601: 「修飾 + Enter / クリック」の案内も落とさず Ctrl で出る
            assert!(
                texts.iter().any(|t| t.contains("Ctrl+Enter")),
                "確定の Ctrl+Enter が案内に出ていない: {texts:?}"
            );
            assert!(
                texts
                    .iter()
                    .any(|t| t.contains("Ctrl+クリック") || t.contains("Ctrl+click")),
                "確認スキップの Ctrl+クリックが案内に出ていない: {texts:?}"
            );
        });
    }

    /// #1601: Windows の「修飾 + クリック / Enter」の案内の実文字列（macOS 上から組む）。
    /// 修飾以外の文は macOS と同じ（下の `macosの案内文は従来の記号表記のまま` と対）
    #[test]
    fn windowsの修飾操作の案内はctrlで出る() {
        crate::ui_text::tests_support::with_lang(tako_core::i18n::Lang::Ja, || {
            let texts = key_hint_texts(Platform::Windows);
            for expect in [
                "メッセージ (Ctrl+Enter で \"main\" にコミット)",
                "本文をクリックすると編集できる（Ctrl+Enter または 保存 で確定 / Esc で取消）",
                "Ctrl+クリックで確認なしで閉じる",
            ] {
                assert!(
                    texts.iter().any(|t| t == expect),
                    "Windows の文言 {expect:?} が無い: {texts:?}"
                );
            }
        });
        crate::ui_text::tests_support::with_lang(tako_core::i18n::Lang::En, || {
            let texts = key_hint_texts(Platform::Windows);
            for expect in [
                "Message (Ctrl+Enter to commit on \"main\")",
                "Click the text to edit (Ctrl+Enter or Save to apply, Esc to cancel)",
                "Ctrl+click closes without confirmation",
            ] {
                assert!(
                    texts.iter().any(|t| t == expect),
                    "Windows の英語文言 {expect:?} が無い: {texts:?}"
                );
            }
        });
    }

    /// macOS 側は従来どおりの表記が残る（#1203 で Windows を直した巻き添えで
    /// macOS の見た目を変えていないこと）
    #[test]
    fn macosの案内文は従来の記号表記のまま() {
        crate::ui_text::tests_support::with_lang(tako_core::i18n::Lang::Ja, || {
            let texts = key_hint_texts(Platform::MacOs);
            for expect in [
                "\u{2318}K",
                "保存 \u{2318}S",
                "メッセージ (Cmd+Enter で \"main\" にコミット)",
                "本文をクリックすると編集できる（\u{2318}+Enter または 保存 で確定 / Esc で取消）",
                "\u{2318}クリックで確認なしで閉じる",
            ] {
                assert!(
                    texts.iter().any(|t| t == expect),
                    "macOS の文言 {expect:?} が消えている: {texts:?}"
                );
            }
        });
        crate::ui_text::tests_support::with_lang(tako_core::i18n::Lang::En, || {
            let texts = key_hint_texts(Platform::MacOs);
            for expect in [
                "Save \u{2318}S",
                "Message (Cmd+Enter to commit on \"main\")",
                "Click the text to edit (Cmd+Enter or Save to apply, Esc to cancel)",
                "\u{2318}click closes without confirmation",
            ] {
                assert!(
                    texts.iter().any(|t| t == expect),
                    "macOS の英語文言 {expect:?} が消えている: {texts:?}"
                );
            }
        });
    }

    /// #648: 非 macOS のパレット表示に `cmd-` 由来のキーが混ざらない。
    /// GPUI の `cmd` は platform 修飾で Windows では Win キーへ解決され、
    /// シェルが先に奪って**届かない**（#585）。案内に出したら嘘になる
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn 非macosのパレット表示はcmd由来のキーを出さない() {
        for id in ["new-tab", "split-right", "split-down", "toggle-files"] {
            let hint = palette_shortcut(id).expect("ショートカットが出ていない");
            assert!(
                !hint.contains('\u{2318}') && !hint.contains("Cmd") && !hint.contains("Win"),
                "{id}: 非 macOS で届かない修飾キーを案内している: {hint}"
            );
            assert!(
                hint.starts_with("Ctrl") || hint.starts_with("Alt") || hint.starts_with('F'),
                "{id}: Windows 慣習の表記になっていない: {hint}"
            );
        }
        // ユーザーが探していた分割キー（#648 の発端）が実際にこの字面で出る
        assert_eq!(
            palette_shortcut("split-right").as_deref(),
            Some("Ctrl+Shift+D")
        );
        assert_eq!(
            palette_shortcut("split-down").as_deref(),
            Some("Ctrl+Shift+E")
        );
    }

    /// #648: macOS のパレット表示は従来どおり ⌘ 記号。Windows 対応で
    /// macOS の見た目を変えていないことを固定する
    #[cfg(target_os = "macos")]
    #[test]
    fn macosのパレット表示はcmd記号を使う() {
        assert_eq!(
            palette_shortcut("split-right").as_deref(),
            Some("\u{2318}D")
        );
        assert_eq!(
            palette_shortcut("split-down").as_deref(),
            Some("\u{21e7}\u{2318}D")
        );
        assert_eq!(palette_shortcut("new-tab").as_deref(), Some("\u{2318}T"));
    }

    /// macOS 側は従来どおり cmd- のみ（#467 の追加バインドが漏れ出していない）
    #[cfg(target_os = "macos")]
    #[test]
    fn macosではクリップボード操作はcmd修飾のみ() {
        assert!(
            非platform修飾のバインド("tako::PasteClipboard").is_empty(),
            "macOS に非 platform 修飾のペーストバインドが混入している"
        );
        assert!(
            非platform修飾のバインド("tako::CopySelection").is_empty(),
            "macOS に非 platform 修飾のコピーバインドが混入している"
        );
    }

    /// #1652: コード編集の打鍵表（`tako_core::platform::editor_keys`）のどの打鍵にも
    /// キーバインドが張られていないこと（**両 OS について**）。
    ///
    /// GPUI はキーバインドのアクションを `on_key_down` より先に発火して伝播を止めるので、
    /// ここが重なると編集の入口へ打鍵が**届かない**（Windows の Alt+矢印 = ペインの
    /// フォーカス移動がまさにそれで、Windows の単語移動を Ctrl+矢印に置いた理由）。
    /// 表とバインドのどちらかへ足した打鍵が、もう片方の既存の打鍵を黙って食う形を止める。
    /// shift 付きの打鍵（選択の拡張・行の複製）も同じ理由で見る。ただし shift を受けない行
    /// （⌘] ⌘[ ⌘/ の行操作。#1692）は shift 付きを表が受理しないので見ない
    /// （⇧⌘] / ⇧⌘[ = タブ切替はそのままキーバインドが持つ）
    #[test]
    fn エディタの打鍵表はキーバインドと衝突しない() {
        use tako_core::platform::editor_keys;
        let mut checked = 0usize;
        let mut skipped_shift = 0usize;
        let mut collisions = Vec::new();
        for platform in [Platform::MacOs, Platform::Windows] {
            let bound: Vec<(String, Keystroke)> = bindings_for(platform)
                .iter()
                .filter(|b| b.keystrokes().len() == 1)
                .map(|b| {
                    (
                        b.action().name().to_string(),
                        b.keystrokes()[0].inner().clone(),
                    )
                })
                .collect();
            for (action, chord) in editor_keys::all_chords(platform) {
                for shift in [false, true] {
                    if shift && !action.accepts_shift() {
                        // 受理しないことは tako-core の単体（行操作の打鍵は両osの表に載っている）が固定する
                        assert_eq!(
                            editor_keys::resolve(
                                platform,
                                chord.key,
                                editor_keys::KeyMods {
                                    shift: true,
                                    alt: chord.alt,
                                    control: chord.control,
                                    platform: chord.platform,
                                },
                            ),
                            None,
                            "{platform:?}: shift を受けない行（{action:?}）が shift 付きを受理している"
                        );
                        skipped_shift += 1;
                        continue;
                    }
                    let spec = if shift {
                        format!("shift-{}", chord.gpui_spec())
                    } else {
                        chord.gpui_spec()
                    };
                    let want = Keystroke::parse(&spec).expect("表の綴りは GPUI が読める");
                    checked += 1;
                    for (name, got) in &bound {
                        if got.key == want.key && got.modifiers == want.modifiers {
                            collisions.push(format!(
                                "{platform:?}: {spec}（編集の {action:?}）に {name} が張られている"
                            ));
                        }
                    }
                }
            }
        }
        assert!(checked > 40, "打鍵表を読めていない（{checked} 件）");
        assert!(
            collisions.is_empty(),
            "エディタの打鍵がキーバインドに食われる:\n{}\n\
             → crates/tako-core/src/platform/editor_keys.rs の列か keybindings.rs のバインドを動かす",
            collisions.join("\n")
        );
        // 飛ばすのは shift を受けない 3 行 × 両 OS だけ（飛ばしすぎて衝突を見逃さない）
        assert_eq!(
            skipped_shift, 6,
            "shift 付きを見なかった打鍵の数が想定と違う"
        );
    }

    /// #2854: CLI `tako edit` のヘルプが案内する編集の打鍵（`keys::editor_key`）が、**両 OS で**
    /// 実際に編集の入口へ届いてその操作になること。
    ///
    /// 案内の表記から打鍵を GPUI の綴りへ戻し、(1) その OS のキーバインドが握っていない
    /// （GPUI はバインドを入口より先に発火して伝播を止める）、(2) 編集の打鍵表で案内どおりの
    /// 操作へ解ける、(3) `--select` が案内する shift 付きは選択を伸ばす、を見る。
    /// Windows の行頭までの削除は打鍵が無いので、ヘルプにも出ない（`None`）ことを固定する
    #[test]
    fn cliのヘルプが案内する編集の打鍵は実際に届く() {
        use tako_core::platform::editor_keys::{self, Action, EditorCommand, KeyMods};
        use tako_core::platform::keys;
        use tako_core::text_edit::{CursorMovement as M, DeleteMotion as D};
        // CLI のヘルプが並べる操作（tako-cli の `help_keys`）
        let helped = [
            Action::Move(M::WordLeft),
            Action::Move(M::SmartLineStart),
            Action::Move(M::PageDown),
            Action::Delete(D::WordBackward),
            Action::Delete(D::ToLineStart),
        ];
        let mut checked = 0usize;
        for platform in [Platform::MacOs, Platform::Windows] {
            let bound: Vec<(String, Keystroke)> = bindings_for(platform)
                .iter()
                .filter(|b| b.keystrokes().len() == 1)
                .map(|b| {
                    (
                        b.action().name().to_string(),
                        b.keystrokes()[0].inner().clone(),
                    )
                })
                .collect();
            for action in helped {
                let Some(hint) = keys::editor_key(platform, action) else {
                    assert!(
                        platform == Platform::Windows && action == Action::Delete(D::ToLineStart),
                        "{platform:?}: {action:?} の案内が無い"
                    );
                    continue;
                };
                // 案内の表記を出した打鍵（表の先頭）を GPUI の綴りへ戻す
                let chord = editor_keys::TABLE
                    .iter()
                    .find(|e| e.action == action)
                    .and_then(|e| e.chords(platform).first())
                    .expect("案内があるなら表に打鍵がある");
                for shift in [false, true] {
                    let spec = if shift {
                        format!("shift-{}", chord.gpui_spec())
                    } else {
                        chord.gpui_spec()
                    };
                    let ks = Keystroke::parse(&spec).expect("表の綴りは GPUI が読める");
                    for (name, got) in &bound {
                        assert!(
                            !(got.key == ks.key && got.modifiers == ks.modifiers),
                            "{platform:?}: ヘルプが案内する {hint}（{spec}）を {name} が握っている"
                        );
                    }
                    let resolved = editor_keys::resolve(
                        platform,
                        &ks.key,
                        KeyMods {
                            shift: ks.modifiers.shift,
                            alt: ks.modifiers.alt,
                            control: ks.modifiers.control,
                            platform: ks.modifiers.platform,
                        },
                    );
                    let want = match action {
                        Action::Move(movement) => Some(EditorCommand::Move {
                            movement,
                            extend: shift,
                        }),
                        Action::Delete(motion) => Some(EditorCommand::Delete(motion)),
                        _ => unreachable!("ヘルプは移動と削除だけを案内する"),
                    };
                    assert_eq!(
                        resolved, want,
                        "{platform:?}: ヘルプの {hint}（{spec}）が案内どおりの操作にならない"
                    );
                    checked += 1;
                }
            }
        }
        // 両 OS × 5 操作 × shift の有無 − Windows の行頭までの削除（打鍵なし）の 2
        assert_eq!(checked, 18, "見た打鍵の数が想定と違う");
    }

    /// #2854: `keys::shift`（CLI `tako edit move --select` のヘルプ）は、バインド表の表記
    /// （`format_keystroke_for`）が shift を書く綴りと同じ（macOS = `⇧` / Windows = `Shift`）
    #[test]
    fn shiftの案内はバインド表の表記と同じ綴り() {
        use tako_core::platform::keys;
        for (platform, spec) in [
            (Platform::MacOs, "cmd-shift-f"),
            (Platform::Windows, "ctrl-shift-f"),
        ] {
            let ks = Keystroke::parse(spec).expect(spec);
            let label = format_keystroke_for(&ks, platform);
            assert!(
                label.contains(keys::shift(platform)),
                "{platform:?}: バインド表は {label:?} と書くのに shift の案内は {:?}",
                keys::shift(platform)
            );
        }
    }

    // --- Web ビューのページが宛先のあいだの打鍵（#326 / #2948） ---

    fn web_route(platform: Platform, spec: &str) -> tako_core::platform::keys::WebviewKeyRoute {
        let ks = Keystroke::parse(spec).expect(spec);
        webview_key_route_in(platform, &bindings_for(platform), &ks)
    }

    /// 受け入れ条件 1（Windows）: 実際のバインド表で、tako の割り当ては先取り、
    /// ページの編集系と修飾なしの文字・割り当ての無い Ctrl の打鍵はページへ
    #[test]
    fn windowsのwebビューはtakoの割り当てだけを先取りする() {
        use tako_core::platform::keys::WebviewKeyRoute::{App, Page};
        let w = Platform::Windows;
        for spec in [
            "ctrl-shift-t",
            "ctrl-shift-w",
            "ctrl-shift-p",
            "ctrl-shift-k",
            "ctrl-shift-d",
            "ctrl-shift-e",
            "ctrl-tab",
            "ctrl-shift-tab",
            "ctrl-1",
            "ctrl-9",
            "alt-left",
            "alt-shift-right",
            "f11",
            "ctrl-=",
            "ctrl--",
            "ctrl-0",
            "ctrl-,",
            "ctrl-shift-n",
            "ctrl-shift-q",
            "ctrl-shift-b",
            "ctrl-shift-r",
            "ctrl-shift-g",
            "ctrl-alt-left",
        ] {
            assert_eq!(web_route(w, spec), App, "{spec} は tako が先取りする");
        }
        for spec in [
            // ページの編集系（tako も割り当てているが、ページを見ているときはページのもの）
            "ctrl-v",
            "ctrl-shift-v",
            "shift-insert",
            "ctrl-shift-z",
            "ctrl-shift-c",
            "ctrl-shift-a",
            // tako の割り当てに無い打鍵（奪うと端末へバイトで漏れる）
            "ctrl-c",
            "ctrl-a",
            "ctrl-z",
            "ctrl-y",
            "ctrl-x",
            "ctrl-p",
            "ctrl-r",
            "ctrl-left",
            "ctrl-backspace",
            "ctrl-enter",
            "alt-f4",
            // 修飾なし・shift だけの文字
            "t",
            "shift-t",
            "escape",
        ] {
            assert_eq!(web_route(w, spec), Page, "{spec} はページへ渡す");
        }
    }

    /// Windows の tako の割り当てのうち、ページに残す（先取りしない）のはこの 8 本だけ。
    /// バインドを足して表の行に当たったら、ここで気づく（黙ってページへ流さない）。
    /// 両 OS 共通の `cmd-` の行（Windows では Win キー = OS が先に奪い届かない。#585）は数えない
    /// （[`shortcut_hint_for`] が案内に出さないのと同じ線引き）
    #[test]
    fn windowsのtakoの割り当てでページに残すのはページの編集系だけ() {
        use tako_core::platform::keys::WebviewKeyRoute::Page;
        let w = Platform::Windows;
        let mut kept: Vec<String> = bindings_for(w)
            .iter()
            .filter(|b| b.keystrokes().len() == 1)
            .map(|b| b.keystrokes()[0].inner().clone())
            .filter(|ks| !ks.modifiers.platform)
            .filter(|ks| webview_key_route_in(w, &bindings_for(w), ks) == Page)
            .map(|ks| ks.unparse())
            .collect();
        kept.sort();
        kept.dedup();
        assert_eq!(
            kept,
            [
                "ctrl-shift-a",
                "ctrl-shift-c",
                "ctrl-shift-f",
                "ctrl-shift-s",
                "ctrl-shift-v",
                "ctrl-shift-z",
                "ctrl-v",
                "shift-insert",
            ]
        );
    }

    /// 受け入れ条件 2（macOS は #326 の答えのまま）: ⌘ + 表に無いキーは tako（割り当ての
    /// 有無を問わない）、表のキーは ⇧ が付いてもページ、⌘ なしはページ
    #[test]
    fn macosのwebビューは326の答えのまま() {
        use tako_core::platform::keys::WebviewKeyRoute::{App, Page};
        let m = Platform::MacOs;
        for spec in [
            "cmd-k",
            "cmd-t",
            "cmd-w",
            "cmd-d",
            "cmd-1",
            "cmd-=",
            "cmd-alt-left",
            "cmd-left",
            "cmd-y",
        ] {
            assert_eq!(web_route(m, spec), App, "{spec}");
        }
        for spec in [
            "cmd-c",
            "cmd-v",
            "cmd-a",
            "cmd-z",
            "cmd-shift-z",
            "cmd-shift-f",
            "cmd-f",
            "cmd-l",
            "cmd-p",
            "cmd-r",
            "cmd-s",
            "cmd-x",
            "k",
            "ctrl-c",
            "ctrl--",
        ] {
            assert_eq!(web_route(m, spec), Page, "{spec}");
        }
    }
}
