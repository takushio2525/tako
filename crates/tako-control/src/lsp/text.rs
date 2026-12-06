//! `tako lsp` の応答に載る日英の文（#1678）
//!
//! 文言の正本はここ 1 か所（#435 の日英カタログの作法）。テストはこの定数を読んで
//! 比べ、理由文を直書きしない。`{…}` は呼び手が差し込む値で、表の値（サーバ名・
//! 導入コマンド）はここに書かない（言語の追加が表への行追加だけで済むように）。

use tako_core::platform::support::Note;

/// 未導入の理由。`{program}` = 探した実行ファイル名
pub const NOT_INSTALLED_REASON: Note = Note::new(
    "{program} が見つからない（ログインシェルの PATH にも無い）",
    "{program} was not found (not on the login shell PATH)",
);

/// 差し替えの環境変数が実行できないものを指している。`{env}` / `{path}`
pub const OVERRIDE_INVALID_REASON: Note = Note::new(
    "{env} が指す {path} は実行できるファイルではない",
    "{path} set in {env} is not an executable file",
);

/// 解決のログインシェルを打ち切った（#1769。見つからないのではなく、確かめられなかった）
pub const RESOLVE_TIMEOUT_REASON: Note = Note::new(
    "{program} を探すログインシェルが {secs} 秒で返らなかったので打ち切った",
    "The login shell looking up {program} did not return within {secs}s, so it was stopped",
);

/// 打ち切ったときの次の一手
pub const RESOLVE_TIMEOUT_NEXT_STEP: Note = Note::new(
    "ログインシェルの設定（~/.zprofile 等）が入力を待っていないか確かめ、tako lsp restart で探し直す",
    "Check that your login shell profile (e.g. ~/.zprofile) is not waiting for input, then run tako lsp restart",
);

/// 未導入のときの次の一手。`{command}` = 導入コマンド。tako のターミナルで入れれば
/// シェル統合の合図で引き直して自動で起きる（#1944 / #1823 の 2）。外で入れたときだけ restart が要る
pub const NOT_INSTALLED_NEXT_STEP: Note = Note::new(
    "導入する: {command}（tako のターミナルで入れれば自動で起きる。外で入れたら tako lsp restart）",
    "Install it: {command} (it starts automatically when installed from a tako terminal; otherwise run tako lsp restart)",
);

// --- アプリの同梱・伴走・起こす前提（#1951）------------------------------------------

/// 同梱も探す行の未導入の理由。`{program}` / `{bundle}` = 同梱するアプリの名前
pub const BUNDLED_NOT_INSTALLED_REASON: Note = Note::new(
    "{program} が見つからない（ログインシェルの PATH にも {bundle} の同梱にも無い）",
    "{program} was not found (neither on the login shell PATH nor bundled with {bundle})",
);

/// サーバは見つかったが、起動に要る伴走の実行ファイルが無い。`{path}` = 見つけたサーバ・`{program}` = 伴走
pub const COMPANION_NOT_FOUND_REASON: Note = Note::new(
    "{path} は見つかったが、起動に要る {program} が見つからない（同じ場所・ログインシェルの PATH・アプリの同梱を探した）",
    "{path} was found, but {program} that it needs was not (searched the same folder, the login shell PATH and the app bundle)",
);

/// tako が用意する空の設定ファイルを作れない。`{path}` / `{error}`
pub const EMPTY_FILE_FAILED_DETAIL: Note = Note::new(
    "起動に渡す設定ファイル {path} を作れない: {error}",
    "could not create the config file {path} passed at startup: {error}",
);

/// 起こす前提が整っていない（Arduino のスケッチの基板が未選択）。`{detail}` = 前提の側の文
/// （Code Runner の案内と同じ 1 実装 = `tako_core::runner_project::board_not_selected_note`）
pub const UNCONFIGURED_REASON: Note = Note::new(
    "言語サーバを起こしていない: {detail}",
    "The language server is not started: {detail}",
);

/// 前提を満たす次の一手。`{command}`。tako のターミナルで打てばシェル統合の合図で確かめ直して起きる
pub const UNCONFIGURED_NEXT_STEP: Note = Note::new(
    "{command}（tako のターミナルで実行すれば自動で起きる。外で実行したら tako lsp restart）",
    "{command} (it starts automatically when run from a tako terminal; otherwise run tako lsp restart)",
);

// --- 取得（#1944）--------------------------------------------------------------
// 未導入のサーバを tako の data dir へ取る。失敗したら理由を出して上の「導入する」の案内へ落ちる

/// 取れるサーバの未導入（自動の取得を止めている = `TAKO_LSP_AUTO_FETCH=0`）の次の一手。
/// `{command}` = 導入コマンド・`{name}` = サーバの ID
pub const FETCHABLE_NEXT_STEP: Note = Note::new(
    "tako が取って入れる: tako lsp install --name {name}（グローバルへは入れない）。自分で入れるなら: {command}",
    "Let tako fetch it: tako lsp install --name {name} (nothing is installed globally). Or install it yourself: {command}",
);

/// 取得を止めている（`TAKO_1944_LEGACY=1` / data dir が決まらない）
pub const FETCH_DISABLED_REASON: Note = Note::new(
    "言語サーバの取得を止めている（TAKO_1944_LEGACY=1 か、置き場の data dir が決まらない）",
    "Fetching language servers is disabled (TAKO_1944_LEGACY=1, or the data dir is unknown)",
);

/// 取得に失敗したときの次の一手。`{command}` = 導入コマンド・`{name}` = サーバの ID
pub const FETCH_FAILED_NEXT_STEP: Note = Note::new(
    "ネットワークを確かめて tako lsp install --name {name} でもう一度取る。自分で入れるなら: {command}",
    "Check the network and run tako lsp install --name {name} to try again. Or install it yourself: {command}",
);

/// 取得に失敗した理由の前置き。`{reason}` = 取得の失敗の理由
pub const FETCH_FAILED_REASON: Note = Note::new(
    "見つからないので取りに行ったが失敗した: {reason}",
    "Not found, and fetching it failed: {reason}",
);

/// この OS / CPU 向けの取得物が無い
pub const FETCH_UNSUPPORTED_REASON: Note = Note::new(
    "この OS / CPU 向けに tako が取れる版が無い",
    "tako has no download of it for this OS / CPU",
);

/// 届かない。`{item}` / `{detail}`
pub const FETCH_NETWORK_REASON: Note = Note::new(
    "{item} を取得できなかった（{detail}）",
    "Could not download {item} ({detail})",
);

/// 配布元へ上限の秒数のうちに接続できなかった。`{item}` / `{secs}`（#3033）
pub const FETCH_CONNECT_TIMED_OUT_REASON: Note = Note::new(
    "{item} の配布元へ {secs} 秒以内に接続できなかったので打ち切った",
    "Could not connect to the server for {item} within {secs} s, so the download was stopped",
);

/// 受け取りが無通信の上限を超えて途絶えた。`{item}` / `{secs}`（#3033。届き続けている間は時間で切らない）
pub const FETCH_STALLED_REASON: Note = Note::new(
    "{item} の受け取りが {secs} 秒のあいだ途絶えたので打ち切った（途中の物は使わない）",
    "No data arrived for {item} for {secs} s, so the download was stopped (the partial download is not used)",
);

/// 配布元が 200 以外。`{item}` / `{status}`
pub const FETCH_HTTP_REASON: Note = Note::new(
    "{item} の取得で配布元が HTTP {status} を返した",
    "The server returned HTTP {status} for {item}",
);

/// ハッシュが合わない。`{item}`
pub const FETCH_DIGEST_REASON: Note = Note::new(
    "{item} のハッシュが固定した値と合わないので捨てた（壊れた・差し替わった取得物は使わない）",
    "{item} did not match its pinned hash, so it was discarded (corrupted or replaced downloads are never used)",
);

/// 想定の大きさを超えた。`{item}` / `{limit}`
pub const FETCH_TOO_LARGE_REASON: Note = Note::new(
    "{item} が想定の大きさ（{limit}）を超えたので打ち切った",
    "{item} exceeded the expected size ({limit}), so the download was stopped",
);

/// 書き込めない（ディスクの空き・権限）。`{item}` / `{detail}`
pub const FETCH_IO_REASON: Note = Note::new(
    "{item} を書き込めなかった（{detail}）",
    "Could not write {item} ({detail})",
);

/// 展開できない。`{item}` / `{detail}`
pub const FETCH_ARCHIVE_REASON: Note = Note::new(
    "{item} を展開できなかった（{detail}）",
    "Could not unpack {item} ({detail})",
);

/// 置き場には済んだが起こし方が組めない（Node.js が消えた等）の詳細
pub const FETCH_LAUNCH_DETAIL: Note = Note::new(
    "起こすための実行ファイル（Node.js を含む）が見つからない",
    "the executable to start it (including Node.js) was not found",
);

/// PATH で見つかったものが動かない。`{path}` / `{detail}`（#1944: rustup の代理だけが居る等）
pub const BROKEN_GLOBAL_NOTE: Note = Note::new(
    "PATH の {path} は動かない（{detail}）ので使わない",
    "{path} on PATH does not run ({detail}), so it is not used",
);

/// 諦めた理由。`{count}` = 落ちた回数
pub const GAVE_UP_REASON: Note = Note::new(
    "{count} 回続けて落ちたので起こすのをやめた",
    "Stopped restarting after {count} crashes in a row",
);

/// 諦めたときの次の一手
pub const GAVE_UP_NEXT_STEP: Note = Note::new(
    "原因を tako lsp logs で見てから tako lsp restart で起こし直す",
    "Check tako lsp logs, then run tako lsp restart",
);

/// 利用者が止めた
pub const STOPPED_REASON: Note = Note::new("tako lsp stop で止めた", "Stopped by tako lsp stop");

/// 止めたときの次の一手
pub const STOPPED_NEXT_STEP: Note = Note::new(
    "再開するには tako lsp restart",
    "Run tako lsp restart to resume",
);

/// 隔離起動なので自動では起こさなかった（#2048）
pub const HELD_REASON: Note = Note::new(
    "隔離起動（TAKO_ISOLATED）なので自動では起こさない",
    "Not started automatically in an isolated launch (TAKO_ISOLATED)",
);

/// 隔離起動で起こさなかったときの次の一手（#2048）
pub const HELD_NEXT_STEP: Note = Note::new(
    "起こすには tako lsp restart（起動時から起こすなら TAKO_LSP_AUTOSTART=1）",
    "Run tako lsp restart to start it (or launch with TAKO_LSP_AUTOSTART=1)",
);

/// `TAKO_1007_LEGACY=1` で丸ごと止めている
pub const DISABLED_REASON: Note = Note::new(
    "TAKO_1007_LEGACY=1 で LSP を止めている（編集は LSP 無しで動く）",
    "LSP is disabled by TAKO_1007_LEGACY=1 (editing works without it)",
);

/// まだ 1 つも起きていないときの案内
pub const IDLE_NOTE: Note = Note::new(
    "対応する言語のファイルを編集モードで開くと、その言語のサーバが起きる（一覧は tako lsp servers）",
    "A language server starts when you edit a supported file (see tako lsp servers)",
);

/// 初期化オプション（`tako lsp options`。#2035）の注記
pub const OPTIONS_NOTE: Note = Note::new(
    "変えた値は次にサーバを起こしたときから効く（今すぐは tako lsp restart）。値に null を渡すと tako の既定へ戻る",
    "Changes take effect the next time the server starts (run tako lsp restart to apply now). Pass null as the value to go back to the tako default",
);

/// `--set` に `--name` が無い（#2035）
pub const OPTIONS_NAME_REQUIRED: Note = Note::new(
    "--set にはサーバの ID（--name）が要る（例: tako lsp options --name rust-analyzer --set cargo.targetDir=false）",
    "--set needs the server ID (--name), e.g. tako lsp options --name rust-analyzer --set cargo.targetDir=false",
);

/// 上書きを settings.json へ書けない（#2035）。`{error}`
pub const OPTIONS_SAVE_FAILED: Note = Note::new(
    "初期化オプションを settings.json へ保存できない: {error}",
    "could not save the initialization options to settings.json: {error}",
);

/// stderr の直近の行を返すときの注記
pub const STDERR_NOTE: Note = Note::new(
    "サーバが stderr へ出した直近の行（診断用。ソースコードの断片を含みうる。メモリに保つだけでファイルへは書かない）",
    "Recent stderr lines from the server (diagnostic output; may contain source snippets; kept in memory only)",
);

/// この環境（テストの host 等）に LSP が無い
pub const UNAVAILABLE: Note = Note::new(
    "この環境では LSP を使えない",
    "LSP is not available in this environment",
);

/// 診断を問われたペインが編集モードでない（#1679）
pub const NOT_EDITING_REASON: Note = Note::new(
    "編集モードではない（言語サーバは編集モードに入ったときに起きる）",
    "Not in edit mode (a language server starts when you enter edit mode)",
);

/// 編集モードでないときの次の一手。`{pane}` = ペイン ID
pub const NOT_EDITING_NEXT_STEP: Note = Note::new(
    "tako edit start --pane {pane} で編集モードにする",
    "Run tako edit start --pane {pane} to enter edit mode",
);

/// 編集中だが言語サーバとつながっていない（#1679）
pub const NOT_LINKED_REASON: Note = Note::new(
    "受け持つ言語サーバが無い・未導入",
    "No language server handles this file, or it is not installed",
);

/// つながっていないときの次の一手
pub const NOT_LINKED_NEXT_STEP: Note = Note::new(
    "理由は tako lsp status と tako lsp servers で見る",
    "See tako lsp status and tako lsp servers for the reason",
);

/// つながっている文書が 1 つも無い（#1679）
pub const NO_DOCUMENTS_NOTE: Note = Note::new(
    "言語サーバにつながった文書が無い（対応する言語のファイルを編集モードで開くと診断が出る）",
    "No document is connected to a language server (edit a supported file to see diagnostics)",
);

/// 右クリックメニュー（#1684）を問われた位置が識別子ではない
pub const MENU_NOT_SYMBOL_REASON: Note = Note::new(
    "この位置は識別子ではないので、言語サーバの項目は出ない（ペインの項目だけ）",
    "This position is not an identifier, so no language server items are shown (pane items only)",
);

/// 識別子でないときの次の一手
pub const MENU_NOT_SYMBOL_NEXT_STEP: Note = Note::new(
    "識別子の上の位置（line / column）を指定する",
    "Point line / column at an identifier",
);

// --- 古い版の片付け・引き直し（#1977）----------------------------------------------

/// 古い版の段を消した。`{items}` = `<id>/<版>` の並び・`{size}` = 空いた大きさ
pub const CLEANUP_REMOVED_NOTE: Note = Note::new(
    "古い版を片付けた: {items}（{size} 空いた）",
    "Removed old versions: {items} ({size} freed)",
);

/// 古い版の段を残した。`{items}` = `<id>/<版> <理由>` の並び。理由は in_use（別の tako が使っている）/
/// unmarked（tako の印が無い）/ symlink / failed（消せなかった）
pub const CLEANUP_KEPT_NOTE: Note = Note::new(
    "残した古い版: {items}（in_use = 動いている別の tako が使っている・failed = 消せなかった。次に起こすときにもう一度見る）",
    "Kept old versions: {items} (in_use = another running tako uses it, failed = could not remove; checked again on the next start)",
);

/// 未導入のサーバの引き直し（シェル統合の合図）。`{targets}` / `{interval}` = 秒 / `{cost}` = 直前の 1 巡の ms
pub const RECHECK_NOTE: Note = Note::new(
    "未導入の引き直し: {targets}（コマンドの終わりと cwd の変化で {interval} 秒おき以上・直前の 1 巡 {cost} ms）",
    "Re-checking missing servers: {targets} (on command end / cwd change, at most every {interval}s; last pass {cost} ms)",
);

/// tako の外で変わったファイルの監視（#2034）。`{roots}` = 見ている根 / `{batches}` = 振り分けた回数
pub const WATCH_NOTE: Note = Note::new(
    "ファイルの監視: {roots}（tako の外の変化を言語サーバへ知らせる・振り分け {batches} 回）",
    "Watching files: {roots} (external changes are sent to language servers; {batches} batches)",
);

/// 監視しない根（#2034）。`{items}` = `<パス> <理由>` の並び
pub const WATCH_SKIPPED_NOTE: Note = Note::new(
    "監視しない根: {items}（broad = HOME とその祖先は広すぎる・missing = 無い・その他 = OS が断った）",
    "Not watched: {items} (broad = HOME or its ancestors are too wide, missing = does not exist, other = refused by the OS)",
);

/// `{…}` を差し込む
pub fn fill(note: Note, values: &[(&str, &str)]) -> String {
    let mut text = note.text().to_string();
    for (key, value) in values {
        text = text.replace(&format!("{{{key}}}"), value);
    }
    text
}

// --- 定義ジャンプ（#1680）-------------------------------------------------------
// 「見つからない」「未応答」「未導入」を**区別して**出す（#983。無言で死なない）。
// 未導入は上の NOT_INSTALLED_* をそのまま使う（言語サーバの状態として同じもの）

/// ジャンプの種類の呼び名（`tako_core::lsp::goto::GotoKind::ALL` と同じ順）
pub const GOTO_KIND_LABELS: [Note; 4] = [
    Note::new("定義", "definition"),
    Note::new("宣言", "declaration"),
    Note::new("型の定義", "type definition"),
    Note::new("実装", "implementation"),
];

/// 見つからない（サーバは答えたが場所が 0 件）。`{kind}` = 種類の呼び名
pub const GOTO_NOT_FOUND_REASON: Note = Note::new(
    "{kind}が見つからなかった（言語サーバはこの位置に{kind}を返さなかった）",
    "No {kind} found (the language server returned none for this position)",
);

/// 見つからないときの次の一手
pub const GOTO_NOT_FOUND_NEXT_STEP: Note = Note::new(
    "識別子の上で試す（コメント・文字列の中の語や、読み込み中のプロジェクトでは見つからないことがある）",
    "Try on an identifier (words in comments or strings, or a project still loading, may have none)",
);

/// 未応答（問い合わせの上限を超えた）。`{server}` / `{secs}`
pub const GOTO_TIMEOUT_REASON: Note = Note::new(
    "{server} が {secs} 秒以内に応答しなかった",
    "{server} did not answer within {secs} seconds",
);

/// 未応答（起動と握手が上限までに済まなかった）。`{server}` / `{secs}`
pub const GOTO_START_TIMEOUT_REASON: Note = Note::new(
    "{server} の起動が {secs} 秒以内に終わらなかった（プロジェクトの読み込み中の可能性）",
    "{server} did not finish starting within {secs} seconds (the project may still be loading)",
);

/// 未応答のときの次の一手
pub const GOTO_TIMEOUT_NEXT_STEP: Note = Note::new(
    "少し待ってからもう一度試す。続くなら tako lsp logs で様子を見る",
    "Wait a moment and try again; if it keeps happening, check tako lsp logs",
);

/// この種類のファイルを受け持つサーバが検出表に無い
pub const GOTO_NO_SERVER_REASON: Note = Note::new(
    "この種類のファイルを受け持つ言語サーバが無い",
    "No language server handles this kind of file",
);

/// 受け持つサーバが無いときの次の一手
pub const GOTO_NO_SERVER_NEXT_STEP: Note = Note::new(
    "対応している拡張子は tako lsp servers で見る",
    "See tako lsp servers for the supported extensions",
);

/// サーバがその種類のジャンプに対応していない。`{server}` / `{kind}`
pub const GOTO_UNSUPPORTED_REASON: Note = Note::new(
    "{server} は{kind}へのジャンプに対応していない",
    "{server} does not support going to the {kind}",
);

/// 対応していないときの次の一手
pub const GOTO_UNSUPPORTED_NEXT_STEP: Note = Note::new(
    "サーバの能力（capabilities）は tako lsp status で見る",
    "See the server capabilities in tako lsp status",
);

/// 問い合わせの途中でサーバが落ちた。`{server}`
pub const GOTO_CRASHED_REASON: Note = Note::new(
    "問い合わせの途中で {server} が落ちた（自動で起こし直す）",
    "{server} exited while answering (it will be restarted automatically)",
);

/// 落ちたときの次の一手
pub const GOTO_CRASHED_NEXT_STEP: Note = Note::new(
    "原因は tako lsp logs で見る。起き直したらもう一度試す",
    "See tako lsp logs for the cause, then try again once it is back",
);

/// 問い合わせの途中で文書が閉じられた（編集していたペインを閉じた等）
pub const GOTO_CLOSED_REASON: Note = Note::new(
    "問い合わせの途中で文書が閉じられた",
    "The document was closed while waiting for the answer",
);

/// 文書が閉じられたときの次の一手
pub const GOTO_RETRY_NEXT_STEP: Note = Note::new("もう一度試す", "Try again");

/// サーバがエラーで答えた。`{server}` / `{code}` / `{detail}`
pub const GOTO_SERVER_ERROR_REASON: Note = Note::new(
    "{server} がエラーを返した（{code}）: {detail}",
    "{server} returned an error ({code}): {detail}",
);

/// ファイルを読めず、言語サーバへ渡せない。`{error}`
pub const GOTO_UNREADABLE_REASON: Note = Note::new(
    "ファイルを読めない（{error}）",
    "Cannot read the file ({error})",
);

/// 候補が複数ある（CLI / MCP の次の一手。GUI は一覧を出す）。`{count}`
pub const GOTO_CHOOSE_NEXT_STEP: Note = Note::new(
    "候補が {count} か所ある。同じ引数に --choice N（1 始まり）を足すとその場所へ飛ぶ",
    "There are {count} candidates; add --choice N (1-based) to the same arguments to go there",
);

/// 問い合わせたペインが待っているあいだに閉じられた / 別のファイルへ差し替わった
pub const GOTO_SOURCE_GONE_REASON: Note = Note::new(
    "問い合わせたペインが閉じられたか、別のファイルへ差し替わった",
    "The pane that asked was closed or now shows another file",
);

// --- 整形（#1683）---------------------------------------------------------------
// 起動・未導入・未応答・落ちた等は定義ジャンプと同じ文（言語サーバの状態として同じもの）

/// 整形した。`{count}` = 書き換えた箇所の数
pub const FORMAT_DONE_NOTE: Note = Note::new(
    "整形した（{count} か所。undo 1 回で戻せる）",
    "Formatted ({count} changes; one undo reverts it)",
);

/// 変える所が無かった。**「整形済み」と言い切らない**: rust-analyzer は rustfmt が読めない
/// （構文エラー）ときも空で答えるので、整形済みと区別できない（実測 #1683。診断の publish は
/// 整形の答えより遅れうるので、エラーの数が 0 でも構文エラーがありうる）
pub const FORMAT_UNCHANGED_NOTE: Note = Note::new(
    "変える所が無かった（構文エラーがあるとサーバは整形しないことがある）",
    "Nothing changed (servers often skip formatting when the code has syntax errors)",
);

/// 変える所が無かったが、エラーの診断がある。`{count}` = エラーの数
pub const FORMAT_UNCHANGED_ERRORS_NOTE: Note = Note::new(
    "変える所が無かった。エラーの診断が {count} 件あり、構文エラーがあるとサーバは整形しないことがある（tako lsp diagnostics）",
    "Nothing changed. There are {count} error diagnostics; servers often skip formatting when the code has syntax errors (tako lsp diagnostics)",
);

/// 範囲の外の空白だけの書き換えを捨てた。`{count}`
pub const FORMAT_DROPPED_NOTE: Note = Note::new(
    "範囲の外にかかる空白だけの書き換え {count} か所は当てなかった（範囲の外は変えない）",
    "Skipped {count} whitespace-only changes outside the range (nothing outside the range changes)",
);

/// サーバが整形に対応していない。`{server}`
pub const FORMAT_UNSUPPORTED_REASON: Note = Note::new(
    "{server} は整形に対応していない",
    "{server} does not support formatting",
);

/// サーバが範囲の整形に対応していない。`{server}`
pub const FORMAT_RANGE_UNSUPPORTED_REASON: Note = Note::new(
    "{server} は範囲の整形に対応していない",
    "{server} does not support formatting a range",
);

/// 範囲の整形に対応していないときの次の一手
pub const FORMAT_RANGE_UNSUPPORTED_NEXT_STEP: Note = Note::new(
    "範囲を付けずに文書全体を整形する: tako lsp format",
    "Format the whole document instead: tako lsp format",
);

/// 待つあいだに本文が変わった
pub const FORMAT_STALE_REASON: Note = Note::new(
    "整形の答えを待つあいだに本文が変わったので当てなかった（古い本文への答えは位置がずれる）",
    "The document changed while waiting for the formatter, so nothing was applied",
);

/// サーバの答えを当てられない（重なり・範囲外・形が違う）。`{server}` / `{detail}`
pub const FORMAT_INVALID_REASON: Note = Note::new(
    "{server} の整形の答えを当てられない（{detail}）ので何も変えなかった",
    "Could not apply the formatting from {server} ({detail}), so nothing changed",
);

/// 範囲の外へ空白以外の書き換えが来た。`{server}` / `{count}`
pub const FORMAT_OUTSIDE_RANGE_REASON: Note = Note::new(
    "{server} が範囲の外（{count} か所）まで書き換えようとしたので何も変えなかった（範囲の外は変えない）",
    "{server} tried to change {count} places outside the range, so nothing changed (nothing outside the range is changed)",
);

/// 範囲の外へ来たときの次の一手
pub const FORMAT_OUTSIDE_RANGE_NEXT_STEP: Note = Note::new(
    "範囲を行の頭から行の終わりまでに広げるか、範囲を付けずに全体を整形する",
    "Widen the range to whole lines, or format the whole document",
);

/// 答えを当てられないときの次の一手
pub const FORMAT_INVALID_NEXT_STEP: Note = Note::new(
    "サーバの不具合の可能性がある。tako lsp logs で様子を見る",
    "This may be a server bug; check tako lsp logs",
);

/// 保存時整形を飛ばして保存した。`{reason}` = 整形できなかった理由
pub const FORMAT_ON_SAVE_SKIPPED_NOTE: Note = Note::new(
    "整形せずに保存した（{reason}）",
    "Saved without formatting ({reason})",
);

/// 保存時整形の設定の説明（`tako lsp format-on-save` の応答）。`{save_key}` = 保存の打鍵
/// （`tako_core::platform::keys::save_preview`。OS ごとに違うので直書きしない = #1203）
pub const FORMAT_ON_SAVE_SCOPE_NOTE: Note = Note::new(
    "明示的な保存（{save_key}・tako edit save）の前にだけ整形する。自動保存では整形しない",
    "Formats only before an explicit save ({save_key} / tako edit save), never on autosave",
);
// --- 補完（#1682）-------------------------------------------------------------
// 失敗の多く（未導入・未応答・落ちた…）は定義ジャンプと同じ言語サーバの状態なので、上の
// GOTO_* の文をそのまま使う。補完に固有なのは「能力に無い」「置き換わった」「本文が変わった」
// 「候補が 0 件」「件数を切った」の 5 つだけ

/// 能力に補完が無い。`{server}`
pub const COMPLETION_UNSUPPORTED_REASON: Note = Note::new(
    "{server} は補完に対応していない",
    "{server} does not support completion",
);

/// 打鍵の要求が次の打鍵の要求に置き換わった（GUI の内側でだけ起きる）
pub const COMPLETION_SUPERSEDED_REASON: Note = Note::new(
    "次の打鍵の補完に置き換わったので取り消した",
    "Cancelled because a newer completion request replaced it",
);

/// 問い合わせのあいだに本文が変わった（候補の位置が今の本文と合わない）
pub const COMPLETION_EDITED_REASON: Note = Note::new(
    "問い合わせのあいだに本文が変わったので、この答えは使わない",
    "The text changed while waiting, so this answer was discarded",
);

/// 本文が変わったときの次の一手
pub const COMPLETION_EDITED_NEXT_STEP: Note = Note::new(
    "同じ位置でもう一度問い合わせる",
    "Ask again at the same position",
);

/// 候補が 0 件（サーバは答えた）
pub const COMPLETION_NONE_REASON: Note = Note::new(
    "この位置に補完の候補が無い（言語サーバが 0 件と答えたか、打ちかけの語に合う候補が無い）",
    "No completion candidates here (the server returned none, or none match the word being typed)",
);

/// 候補が 0 件のときの次の一手
pub const COMPLETION_NONE_NEXT_STEP: Note = Note::new(
    "語の途中や . の直後で試す（コメント・文字列の中では候補が無いことがある）",
    "Try inside a word or right after a dot (comments and strings may have none)",
);

/// 件数の上限で切った。`{total}` = 絞り込み後の全件数
pub const COMPLETION_TRUNCATED_NEXT_STEP: Note = Note::new(
    "候補は全 {total} 件。続きを見るには --limit を大きくする（--choice N はどの件数でも全体の N 番目を入れる）",
    "There are {total} candidates; raise --limit to see more (--choice N always inserts the N-th of all)",
);

/// 機能の呼び名（「能力に無い」の文へ差し込む）
pub const COMPLETION_LABEL: Note = Note::new("補完", "completion");

/// 上限までサーバが読み込み中だった（#1869）。`{server}` / `{secs}`
pub const COMPLETION_LOADING_REASON: Note = Note::new(
    "{server} がまだプロジェクトを読み込み中（{secs} 秒待っても終わらなかった）",
    "{server} is still loading the project (not finished after {secs} seconds)",
);

/// 読み込み中のときの次の一手
pub const COMPLETION_LOADING_NEXT_STEP: Note = Note::new(
    "読み込みが済んでから同じ位置でもう一度問い合わせる（済んだかは tako lsp status の loading）",
    "Ask again at the same position once loading finishes (see loading in tako lsp status)",
);

/// GUI: 打鍵の補完を頼んだときにサーバが起動中 / 読み込み中（一覧の代わりに出す 1 行。#1869）
pub const COMPLETION_LOADING_NOTE: Note = Note::new(
    "言語サーバが読み込み中です。済んだら候補を出します",
    "Language server is loading; candidates appear when ready",
);

/// GUI: 「読み込み中」のまま待ちの上限に当たった（黙って消さずに出す 1 行。#1899）。`{secs}`
pub const COMPLETION_LOADING_LIMIT_NOTE: Note = Note::new(
    "{secs} 秒待っても読み込み中です。済んだら打ち直してください",
    "Still loading after {secs}s; type again when ready",
);

/// GUI: 「読み込み中」を出していた要求が上限まで答えられなかった（起動が済まない・答えが来ない。#1899）。
/// `{secs}`
pub const COMPLETION_TIMEOUT_LIMIT_NOTE: Note = Note::new(
    "{secs} 秒待っても言語サーバが答えません（tako lsp status）",
    "No answer from the server after {secs}s (tako lsp status)",
);

// --- ホバー（#1681）-------------------------------------------------------------
// 失敗の多く（未導入・未応答・落ちた…）は定義ジャンプと同じ言語サーバの状態なので、上の
// GOTO_* の文をそのまま使う（読み込み中は補完の COMPLETION_LOADING_* = #1893）。ホバーに固有なのは
// 「能力に無い」「置き換わった」「文書が開いていない」「何も無い」「本文を切った」「読み込み中の 1 行」だけ

/// 能力にホバーが無い。`{server}`
pub const HOVER_UNSUPPORTED_REASON: Note = Note::new(
    "{server} はホバーに対応していない",
    "{server} does not support hover",
);

/// マウスの要求が次の要求に置き換わった（GUI の内側でだけ起きる）
pub const HOVER_SUPERSEDED_REASON: Note = Note::new(
    "次のホバーに置き換わったので取り消した",
    "Cancelled because a newer hover request replaced it",
);

/// マウスのホバーは開いていない文書でサーバを起こさない（FR-3.28 の「編集モードで起こす」）
pub const HOVER_NOT_OPEN_REASON: Note = Note::new(
    "この文書は言語サーバにつながっていない（マウスのホバーではサーバを起こさない）",
    "This document is not connected to a language server (mouse hover does not start one)",
);

/// 文書が開いていないときの次の一手
pub const HOVER_NOT_OPEN_NEXT_STEP: Note = Note::new(
    "編集モードに入るか、tako lsp hover で位置を指定して問い合わせる",
    "Enter edit mode, or ask with tako lsp hover at a position",
);

/// 表示するものが無い（サーバは答えた）
pub const HOVER_NONE_REASON: Note = Note::new(
    "この位置に表示できる情報が無い（言語サーバが空で答えた）",
    "Nothing to show at this position (the server returned an empty hover)",
);

/// 何も無いときの次の一手
pub const HOVER_NONE_NEXT_STEP: Note = Note::new(
    "識別子の上で試す（空白・コメント・文字列の中では情報が無いことがある）",
    "Try on an identifier (whitespace, comments and strings may have none)",
);

/// 本文を上限で切った。`{total}` = 切る前の文字数・`{limit}` = 上限。全文の取り方も言う（#1893）
pub const HOVER_TRUNCATED_NOTE: Note = Note::new(
    "全 {total} 字のうち先頭 {limit} 字まで（全文は --full / MCP は limit=0）",
    "First {limit} of {total} characters (full text: --full / MCP limit=0)",
);

/// GUI: マウスを乗せた / ホバーを頼んだときにサーバが起動中 / 読み込み中（カードの代わりに出す
/// 1 行。#1893。補完の「読み込み中」= #1869 と同じ扱い）
pub const HOVER_LOADING_NOTE: Note = Note::new(
    "言語サーバが読み込み中です。済んだら表示します",
    "Language server is loading; the info appears when ready",
);

/// 機能の呼び名（「能力に無い」の文へ差し込む）
pub const HOVER_LABEL: Note = Note::new("ホバー", "hover");

// --- 参照検索・呼び出し階層・型階層（#1685）--------------------------------------
// 起動・未導入・未応答・落ちた等は定義ジャンプと同じ文（言語サーバの状態として同じもの）

/// 種類の呼び名（`tako_core::lsp::xref::XrefKind::ALL` と同じ順）
pub const XREF_KIND_LABELS: [Note; 5] = [
    Note::new("参照", "references"),
    Note::new("呼び出し元", "incoming calls"),
    Note::new("呼び出し先", "outgoing calls"),
    Note::new("スーパータイプ", "supertypes"),
    Note::new("サブタイプ", "subtypes"),
];

/// サーバがその種類に対応していない。`{server}` / `{kind}`
pub const XREF_UNSUPPORTED_REASON: Note = Note::new(
    "{server} は{kind}の検索に対応していない",
    "{server} does not support finding {kind}",
);

/// 0 件（サーバは答えた）。`{kind}` = 種類の呼び名
pub const XREF_NONE_REASON: Note = Note::new(
    "{kind}は見つからなかった（言語サーバはこの位置に 0 件で答えた）",
    "No {kind} found (the language server answered with none for this position)",
);

/// 0 件のときの次の一手
pub const XREF_NONE_NEXT_STEP: Note = Note::new(
    "関数・型の名前の上で試す（コメント・文字列の中の語や、読み込み中のプロジェクトでは 0 件のことがある）",
    "Try on a function or type name (words in comments or strings, or a project still loading, may have none)",
);

/// 保持している結果が無い（`results` / `expand` / `open-result` の対象が無い）
pub const XREF_NO_RESULT_REASON: Note = Note::new(
    "参照・階層の結果を持っていない（そのペインで検索していないか、ペインを閉じた）",
    "No reference or hierarchy result is held (nothing was searched in that pane, or it was closed)",
);

/// 結果が無いときの次の一手
pub const XREF_NO_RESULT_NEXT_STEP: Note = Note::new(
    "先に検索する: tako lsp references --pane N --line L --column C",
    "Search first: tako lsp references --pane N --line L --column C",
);

/// 展開・折りたたみはツリーだけ（参照の一覧に対して頼んだ）
pub const XREF_NOT_TREE_REASON: Note = Note::new(
    "この結果は参照の一覧（展開・折りたたみは呼び出し階層・型階層のツリーだけ）",
    "This result is a reference list (expand / collapse apply to call and type hierarchy trees only)",
);

/// 行 / ノードの番号が結果に無い。`{item}` / `{count}`
pub const XREF_NO_ITEM_REASON: Note = Note::new(
    "item {item} はこの結果に無い（1〜{count}）",
    "item {item} is not in this result (1-{count})",
);

/// 展開の深さの上限。`{max}`
pub const XREF_TOO_DEEP_REASON: Note = Note::new(
    "これ以上は展開できない（深さの上限 {max}）",
    "Cannot expand further (depth limit {max})",
);

/// 展開の答えが届く前に結果が置き換わった / 閉じられた
pub const XREF_STALE_REASON: Note = Note::new(
    "答えを待っているあいだに結果が置き換わったか、問い合わせたペインが閉じられた",
    "The result was replaced, or the pane that asked was closed, while waiting for the answer",
);

// --- リネーム（#1686）-----------------------------------------------------------
// 起動・未導入・未応答・落ちた等は定義ジャンプと同じ文（言語サーバの状態として同じもの）。
// 既定は dry-run（#496 の git 操作と同じ作法 = 当てるのは --yes / MCP の confirm=true のときだけ）

/// サーバが名前の変更に対応していない。`{server}`
pub const RENAME_UNSUPPORTED_REASON: Note = Note::new(
    "{server} は名前の変更に対応していない",
    "{server} does not support renaming",
);

/// 新しい名前が空
pub const RENAME_EMPTY_NAME: Note = Note::new(
    "新しい名前（new_name）が空",
    "The new name (new_name) is empty",
);

/// 新しい名前に改行・タブなどの制御文字がある
pub const RENAME_CONTROL_NAME: Note = Note::new(
    "新しい名前（new_name）に改行・タブなどの制御文字がある",
    "The new name (new_name) contains a control character such as a newline or tab",
);

/// `prepareRename` が断った（`null`）。`{server}`
pub const RENAME_REJECTED_REASON: Note = Note::new(
    "{server} はこの位置の名前を変えられないと答えた",
    "{server} answered that the name at this position cannot be renamed",
);

/// `prepareRename` がエラーで断った。`{server}` / `{detail}` = サーバの文
pub const RENAME_REJECTED_DETAIL_REASON: Note = Note::new(
    "{server} はこの位置の名前を変えられないと答えた: {detail}",
    "{server} answered that the name at this position cannot be renamed: {detail}",
);

/// 断られたときの次の一手
pub const RENAME_REJECTED_NEXT_STEP: Note = Note::new(
    "変数・関数・型の名前の上で頼む（キーワード・コメント・文字列の中・標準ライブラリの名前は変えられない）",
    "Ask on a variable, function or type name (keywords, comments, strings and standard library names cannot be renamed)",
);

/// `rename` がエラーで断った（不正な名前など）。`{server}` / `{detail}`
pub const RENAME_REFUSED_REASON: Note = Note::new(
    "{server} が名前の変更を断った: {detail}",
    "{server} refused the rename: {detail}",
);

/// `rename` に断られたときの次の一手
pub const RENAME_REFUSED_NEXT_STEP: Note = Note::new(
    "新しい名前がその言語の識別子として正しいかを確かめて頼み直す",
    "Check that the new name is a valid identifier in that language, then try again",
);

/// 待つあいだに本文が変わった
pub const RENAME_STALE_REASON: Note = Note::new(
    "名前の変更の答えを待つあいだに本文が変わったので当てなかった（古い本文への答えは位置がずれる）",
    "The document changed while waiting for the rename, so nothing was applied",
);

/// 答えを読めない・当てられない。`{server}` / `{detail}`
pub const RENAME_INVALID_REASON: Note = Note::new(
    "{server} の名前の変更の答えを当てられない（{detail}）ので何も変えなかった",
    "Could not apply the rename from {server} ({detail}), so nothing changed",
);

/// dry-run の要約。`{files}` / `{edits}`
pub const RENAME_DRY_RUN_NOTE: Note = Note::new(
    "{files} ファイル・{edits} 箇所を書き換えます（まだ何も書き換えていない）",
    "This rewrites {edits} place(s) in {files} file(s) (nothing has been changed yet)",
);

/// dry-run で当てられるときの次の一手
pub const RENAME_DRY_RUN_NEXT_STEP: Note = Note::new(
    "当てるなら同じ指定に --yes（MCP は confirm=true）を付ける",
    "To apply it, repeat with --yes (MCP: confirm=true)",
);

/// 段階 1 の制限: 頼んだペインのファイル以外へ及ぶ。`{files}` / `{edits}`
pub const RENAME_OTHER_FILES_REASON: Note = Note::new(
    "書き換えが別のファイル {files} 個（{edits} 箇所）に及ぶので当てない（段階 1 で当てるのは頼んだペインのファイルだけ）",
    "The rename reaches {files} other file(s) ({edits} place(s)), so it is not applied (stage 1 applies only to the file in the requesting pane)",
);

/// 段階 1 の制限: ファイルの作成・名前の変更・削除を含む。`{count}`
pub const RENAME_RESOURCE_OPS_REASON: Note = Note::new(
    "ファイルの作成・名前の変更・削除（{count} 件）を含むので当てない（段階 1 は本文の書き換えだけ）",
    "The rename creates, renames or deletes {count} file(s), so it is not applied (stage 1 only rewrites text)",
);

/// 段階 1 の制限で当てなかったときの次の一手
pub const RENAME_LIMITED_NEXT_STEP: Note = Note::new(
    "書き換える場所は応答の files に並ぶ（--yes なしで読める）。開いていないファイルへの適用は今後の段階で入る",
    "The places are listed under files (readable without --yes). Applying to files that are not open comes in a later stage",
);

/// 当てた。`{edits}`
pub const RENAME_DONE_NOTE: Note = Note::new(
    "{edits} 箇所を書き換えた（undo 1 回で戻る・保存はまだ）",
    "Rewrote {edits} place(s) (one undo reverts it; not saved yet)",
);

/// 書き換える所が無かった（サーバが空の答えを返した・同じ名前）
pub const RENAME_UNCHANGED_NOTE: Note = Note::new(
    "書き換える所が無かった（同じ名前か、サーバが空の答えを返した）",
    "Nothing to rewrite (the same name, or the server returned no edits)",
);
