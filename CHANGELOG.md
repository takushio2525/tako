# Changelog

All notable changes to this project will be documented in this file.
The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

Platform-specific entries are tagged with `[Windows]` / `[macOS]` right after the
change-type tag. Entries without a platform tag apply to every platform.
プラットフォーム固有の項目は種別タグの直後に `[Windows]` / `[macOS]` を付ける
（無印 = 全プラットフォーム共通）。規約の詳細は `.agent/conventions.md`。

## [Unreleased]

### Fixed
- SSH 先のファイルをプレビューに出したまま tako を起動し直すと、その後の保存が手元の写しにしか書かれないのに「保存済み」と
  返り、開き直すと編集が失われていた。起動し直した後の保存も SSH 先へ届くようにした。再起動の間に SSH 先が変わっていれば
  上書きせず競合になり、切断中の保存は「送れていません」と出て残る。前の版で開いたままのファイルは、この版へ上げた直後に
  場所を決められないことがある。そのときは保存を断り、ファイルツリーから開き直すよう見出しに出す (#3208)
  After restarting tako with a file from an SSH host open in a preview, saving wrote only to the local copy yet
  reported "saved", and reopening the file lost the edit. Saves after a restart now reach the SSH host. If the remote
  file changed in the meantime you get a conflict instead of an overwrite, and a save made while disconnected is shown
  as not sent and kept. For files left open by an earlier version, tako may not be able to tell where they came from
  right after the update; it then refuses to save and the header asks you to reopen the file from the file tree. (#3208)
- SSH 先へ送れなかった保存が残っているファイルを開き直して編集すると、送れなかった中身が知らせなしに失われることがあった。
  保存は、編集中の本文が元にした版と SSH 先を比べて決めるようにした。SSH 先がその後に変わっていれば（送れなかった保存が
  後から届いた・別のペインで先に保存した）上書きせず競合になる。本文が引き継いでいない前の保存は、新しい保存が書けても残り、
  見出しに「前の保存を送れていません」と出る。手元の写しにだけ残っていた編集も、開き直すときに消さずに残す (#3198)
  Reopening and editing a file on an SSH host that still had an unsent save could silently lose that unsent content.
  Saving now compares the SSH host with the version your text was based on. If the host has changed since then (the
  unsent save arrived later, or another pane saved first), you get a conflict instead of an overwrite. An earlier save
  that your text does not include is kept even when the new save succeeds, and the header says "An earlier save was not
  sent". Edits that were left only in the local copy are also kept when the file is reopened. (#3198)
- `tako remote-folder push` で送れた後も、開いているプレビューに「送れていません」と出たままになるのを直した (#3198)
  An open preview no longer keeps saying "not sent" after `tako remote-folder push` has sent the save. (#3198)
- SSH 先のファイルが読み取り専用（書き込み権がどこにも無い）になっていたら、保存で置き換えずに断るようにした (#3208)
  Saving now refuses to replace a file on an SSH host that has become read-only (no write permission for anyone). (#3208)

## [0.8.51] - 2026-12-26

Nightly patch release (automated). Changes since v0.8.50:
夜間パッチリリース（自動）。v0.8.50 以降の変更:

- [ドキュメント] 作業ログのまとめ（PR #3185〜#3207 の 10 本）と現在状態の更新 (#3209)
- [修正] SSH 先のファイルを出したプレビューを差し替えた後の保存が、前の SSH 先のファイルを上書きしないようにする (#3205) (#3206)
- [修正] SSH 先へ送れていない保存をプレビューの見出しに出し、そこから送り直せるようにする (#3200) (#3191) (#3207)

### Fixed
- SSH 先のファイルを保存しても送れていないとき、プレビューの見出しにそう出るようにした。これまでは、切断中の
  保存の失敗が成功と同じ緑の文で途中まで出るだけで、前に送れなかった保存が残っているファイルを開いても何も
  出なかった。「リモートへ送れていません」と赤で出し、理由はその後ろとツールチップに出す。送っている途中・
  読み取り専用・送れたことも同じ所に出る。送れていない間は、見出しの「送り直す」か ⌘S でもう一度送れる。
  SSH 先の競合が解けていないのに「保存しました」と出ることも無くなった (#3200)
  When a save to a file on an SSH host has not been sent, the preview header now says so. Previously a save that
  failed while disconnected only showed a cut-off message in the same green as a successful save, and opening a
  file with an older unsent save showed nothing at all. The header now shows "Not sent to the remote host" in red,
  with the reason after it and in the tooltip. Sending, read-only, and saved states appear in the same place. While a
  save is unsent, "Resend" in the header (or ⌘S) sends it again, and "Saved" no longer appears while a conflict with
  the remote file is unresolved (#3200)
- SSH 先のファイルを開いたプレビューで続けて手元のファイルを開いて保存すると、その中身が前に開いていた SSH 先の
  ファイルにも書かれ、元の中身が失われていた問題を修正（ボタン・⌘S・自動保存・`tako edit save`・スマホのどれでも
  起きていた）。保存は、いま開いているファイルにだけ書く。前のファイルの「読み取り専用」や「送れていません」も
  次のファイルに残らない。SSH 先へ送っている途中で別のファイルを開いてもペインを閉じても、保存した内容は元の
  ファイルに届き、届かなければ通知を出して手元に残す（送っている途中にもう一度保存してから閉じると、2 回目の内容が
  失われていた） (#3205)
  Fixed a data loss issue: after viewing a file on an SSH host in a preview pane, opening a local file in the same
  pane and saving it also wrote its contents over the SSH file (with the Save button, ⌘S, autosave, `tako edit save`,
  and saving from the phone). Saving now writes only to the file that is open. The previous file's "read-only" and
  "not sent" states no longer carry over either. If you open another file or close the pane while a save is
  still being sent, the saved content still reaches the original file; if it cannot, tako notifies you and keeps it
  locally (previously, saving again during the transfer and then closing the pane lost the second save) (#3205)

## [0.8.50] - 2026-12-25

Nightly patch release (automated). Changes since v0.8.49:
夜間パッチリリース（自動）。v0.8.49 以降の変更:

- [修正] スマホからの保存で、触っていない行の改行と先頭の BOM を変えない (#3192) (#3202)
- [修正] プレビューの「保存」ボタンでも SSH 先まで書き、⌘S と同じ保存にする (#3189) (#3203)
- [改善] audit.log の端末の変更の行に、頼んだ端末・経路・プロセスを残す (#3123) (#3199)
- [修正] BOM 付きのファイルを編集しても、BOM が文の途中へずれたり消えたりしないようにする (#3190) (#3197)
- [修正] SSH 先への保存に失敗した後、後から保存した内容が復帰時の送り直しで古い内容に戻らないようにする (#3191) (#3196)
- [修正] 自動保存の後の読み直しが、次の保存より前の中身で本文を巻き戻さないようにする (#3187) (#3194)
- [修正] CI 待ちのモックテストの注入 classify を狙った判定に当て、当たらなかった注入を PASS のまま終わらせない (#3181) (#3185)
- [修正] #3162 の旧アームのテストが、切れた接続の読みの期限を入れ直して EINVAL で間欠に落ちないようにする (#3183) (#3186)
- [ドキュメント] 作業ログのまとめ（PR #3160〜#3182 の 15 本）と現在状態の更新、CHANGELOG の #3151 を出た版の節へ移す (#3184)
- [修正] PTY の応答役が打ち切りの目印を見落として setup の依存導入のテストが毎回 120 秒待つのを直し、時間切れを PASS にしない (#3132) (#3182)
- [改善] 画面構成の変更の近くで固まったとき、止まっている関数の並びと描き終わりまでの長さを perf.log に残す (#2666) (#3179)
- [改善] CI 完了待ちのモックテストを、本当に眠らず 3 組に並べて走らせる (#3133) (#3180)
- [改善] setup のシェル統合のテストが全数と重複する cargo test を組み直さないようにし、CI の所要を約 200〜300 秒減らす (#3131) (#3178)
- [改善] パレットと Web の入力欄の IME の番犬が同じ眺めを何度も組み直さないようにし、所要を約 10 分の 1 にする (#3130) (#3177)

### Changed

- [macOS] 蓋の開閉・画面のスリープ・外部ディスプレイの抜き差しの近くで画面が 0.5 秒以上固まったとき、固まっている間に
  動いていた関数の名前を perf.log へ 1 行残すようにした（1 日 10 回まで）。描き終わりまでに 0.25 秒以上かかった
  フレームも、描画のどこで時間がかかったかの内訳を残す。どちらも原因を調べるための記録で、書くのは関数名と
  時間だけ（ファイルの場所・ペインの中身は書かない） (#2666)
  When the window freezes for half a second or more around opening/closing the lid, display sleep, or plugging
  and unplugging an external display, tako now writes one line to perf.log naming the functions that were running
  during the freeze (at most 10 times a day). Frames that take 0.25 seconds or more to finish drawing also get a
  line showing which part of drawing was slow. Both are diagnostics only and contain just function names and
  timings, never file paths or pane contents (#2666)
- リモートの監査ログ（`audit.log`）の端末の変更（承認・拒否・権限の変更・取り消し）の行に、誰がどこから頼んだかを
  残すようにした。新しい項目 `requester` に、画面・CLI・MCP・スマホのどれから頼んだかと、スマホなら頼んだ端末の
  ID・それ以外なら頼んだプロセスが入る。これまでの項目は変わらない (#3123)
  Device changes in the remote audit log (`audit.log`: approvals, denials, role changes, revocations) now record who
  asked for them. A new `requester` field says whether the request came from the app, the CLI, MCP, or a phone, plus
  the ID of the requesting phone or, otherwise, the requesting process. Existing fields are unchanged (#3123)

### Fixed

- プレビューの編集モードで打ち続けていると、直前に打った文字（最大で 0.5 秒ほどの分）が消えたり、ほかに誰も
  触っていないファイルなのに「外で変更された」の帯が出て自動保存が止まったりすることがある問題を修正。
  自動保存の後に走る読み直しが、次の自動保存より前の中身で本文を上書きしていた。行数の多いファイルほど
  起きやすかった。編集中の自動保存のたびに全文の色分けを作り直していた無駄も無くした (#3187)
  Fixed characters you had just typed in the preview editor (up to about half a second's worth) sometimes
  disappearing, and the "changed outside" bar appearing and pausing autosave even though nothing else had touched
  the file. The reload that follows each autosave could overwrite your text with the contents from before the next
  autosave; larger files were affected more often. tako also no longer re-highlights the whole file after every
  autosave while you are editing (#3187)
- BOM 付きの UTF-8 ファイルをプレビューで編集するとき、1 行目の先頭で文字を打つと見えない BOM が文の途中へ
  ずれて保存され、Python や JSON が読めなくなる問題を修正。先頭の Delete で BOM だけが消えることも無くなった。
  どう編集しても BOM は先頭に 1 つだけ残り、BOM の無いファイルには付かない。1 行目の桁（検索・
  `tako edit cursor`・言語サーバ）も、見えている文字どおりに数える (#3190)
  Fixed editing UTF-8 files that start with a BOM in the preview: typing at the very start of line 1 pushed the
  invisible BOM into the middle of the text, and the saved Python or JSON file could no longer be read. Pressing
  Delete there also silently removed only the BOM. The BOM now always stays as the first bytes of the file, exactly
  once, and is never added to files that did not have one. Columns on line 1 (search, `tako edit cursor`, language
  servers) now match the characters you see (#3190)
- SSH 先のファイルの保存に一度失敗すると、後から保存した新しい内容が、次に接続が戻ったときに手元に残っていた
  古い内容で上書きされることがある問題を修正。保存できたら、それより前に送れなかった分は消す。接続が戻ったときの
  自動の送り直しは、編集を始めたときの内容から SSH 先が変わっていないファイルだけに行い、変わっていれば送らずに
  残して知らせる（`tako remote-folder pending` で理由を確認し、`push --force` で上書き）。前の版が残した保存は、
  元の内容が分からないので自動では送らず、`tako remote-folder push` で送る (#3191)
  Fixed an issue where, after one failed save to a file on an SSH host, content you saved later could be
  overwritten by the older kept copy the next time the connection came back. A successful save now discards
  earlier unsent copies of that file. Automatic resending on reconnect only happens when the remote file is
  unchanged since you started editing; otherwise tako keeps your copy and tells you (see why with
  `tako remote-folder pending`, overwrite with `push --force`). Copies left by earlier versions do not record
  what they were based on, so tako no longer resends them automatically; send them with
  `tako remote-folder push` (#3191)
- SSH 先のファイルをプレビューで編集し、ペインの上の「保存」ボタンを押すと「保存しました」と出るのに、SSH 先の
  ファイルには書かれていなかった問題を修正（⌘S では書かれていた）。ボタンは ⌘S と同じ保存になり、送れなかったときは
  理由を出して内容を手元に残す。「保存時に整形」が ON なら、ボタンでも整形してから保存する (#3189)
  Fixed the "Save" button at the top of a preview pane showing "Saved" for a file on an SSH host without writing
  it to the host (⌘S did write it). The button now saves exactly like ⌘S: if the file cannot be sent, tako shows
  why and keeps your content locally. With "Format on save" turned on, the button also formats before saving
  (#3189)
- 改行が CRLF のファイル（Windows で作ったソースや `.bat`・`.csv` など）をスマホで少し直して保存すると、触っていない
  行も含めてファイル全体の改行が LF に変わる問題を修正。触っていない行の改行はそのまま残り、直した行と足した行は
  そのファイルで一番多い改行になる。SSH 先のファイルでも同じ。1 文字打って消しただけで「保存」が押せることも
  無くなった。BOM 付きのファイルは、スマホで先頭に文字を打っても BOM が文の途中へずれず、続けて 2 回目の保存を
  断られることもない。保存時整形で中身が変わったときは、スマホの画面も整形後の内容になる (#3192)
  Fixed saving from the phone turning every line ending in a CRLF file (sources made on Windows, `.bat`, `.csv`, and
  so on) into LF, including lines you had not touched. Untouched lines now keep their line endings, and lines you
  changed or added use the most common line ending in that file. This also applies to files on SSH hosts. Typing a
  character and deleting it no longer enables Save. In files that start with a BOM, typing at the very start on the
  phone no longer pushes the BOM into the middle of the text, and saving a second time in a row is no longer
  refused. When format on save changes the file, the phone now shows the formatted text (#3192)

## [0.8.49] - 2026-12-24

Nightly patch release (automated). Changes since v0.8.48:
夜間パッチリリース（自動）。v0.8.48 以降の変更:

- [改善] 番犬の呼び出しグラフが同じ値を何度も組み直さないようにし、#2956 の番犬の所要を約 12 分の 1 にする (#3129) (#3176)
- [修正] ソケットファイルを消された後の drop のテストを、所要 2 秒ではなく待つ口へ入った回数で判定する (#3172) (#3175)
- [修正] tiny_http が接続の fd を閉じるのも fd の走査が終わるのを待たせ、macOS で大きな応答が途中で切れる穴を塞ぐ (#3171) (#3174)
- [修正] 圧縮の後に応答が無いセッションで、圧縮前の使用量と比べて「ずれています」と言わない (#3168) (#3173)
- [修正] 時間の番犬の絶対予算の検査が、別の名前へ束縛した実時間（let waited = started.elapsed()）も数えるようにする (#3167) (#3170)
- [修正] 引き当てた接続の複製を fd の走査が終わってから閉じ、macOS で使い回しの接続が切れる穴を塞ぐ (#3162) (#3169)
- [修正] ctx% の画面の値をモデルの窓と圧縮の窓の近いほうと比べ、窓の違いを「ずれています」と言わない (#3164)（途中） (#3166)
- [修正] 更新の取得の上限（#3023）のテスト 2 本を、配る側と受け手の遅れで落ちないようにする (#3158) (#3165)
- [修正] 受け入れのスレッドが抜ける瞬間に見張りや fd の走査が待ち受けの fd へ重ならないようにし、macOS で張り直しが効かなくなる穴を塞ぐ (#3147) (#3163)
- [改善] CI の Windows の全数のテストを別ジョブへ分けて並走させ、遅いランナーでも上限の 75% に収める (#3134) (#3160)
- [ドキュメント] 作業ログのまとめ（PR #3064〜#3157 の 41 本）と現在状態の更新 (#3159)
- [改善] 夜間の tako mod の検査の不合格を tako todo の 1 件へ載せ、落ちた項目と通知の成否をログに残す (#3154) (#3156)
- [修正] 取得の上限（#3033）のテストを、遅いランナーでも受け手と配る側の遅れで落ちないようにする (#3149) (#3157)
- [修正] テストのビルドの tako mod の置く先へ走らせた人の CLAUDE_CONFIG_DIR を足さず、ほかの検証プロセスは一時 dir の中だけにする (#3100) (#3138)
- [修正] 引き継ぎの閾値を自動圧縮の窓に対する割合を含む値で比べ、窓が約 40 万のセッションでも圧縮の前に知らせる (#3144) (#3150)
- [修正] Claude Code 2.1.323 以降の帯で tako の行を他の mod の行の下へ戻し、mod のテストと validate --strict を通す (#3151) (#3153)
- [修正] claude が信頼の鍵を 2 本書く版でも、短い形の作業 dir の実走検査が製品の鍵との重なりで判定するようにする (#3148) (#3152)

### Fixed

- [macOS] スマホ接続の daemon と GUI 内蔵の MCP の HTTP（`TAKO_MCP_URL`）が、fd の枯渇などで接続の受け入れを
  張り直した後に、新しい接続のたびに受け入れをやり直し続けることがある問題を修正。受け入れが止まる一瞬に
  見張りの処理が重なったときだけの形で、実際に起きた記録は無い (#3147)
  Fixed a rare case where the phone-access daemon and the GUI's built-in MCP HTTP endpoint (`TAKO_MCP_URL`)
  kept restarting their listener on each new connection after recovering from an accept error such as running
  out of file descriptors. It needed a monitoring check to land in the very instant the listener stopped, and
  there is no record of it happening in practice (#3147)
- 自動圧縮の窓がモデルの窓より小さい Claude Code のセッションで、`tako orchestrator self` / `status` に
  「ctx% の画面と mod の報告がずれています」という誤った警告が毎回載る問題を修正。画面の割合は、モデルの窓と
  自動圧縮の窓の近いほうと比べる。自動圧縮の窓が分からないときは、窓の違いかもしれないことを警告に書く (#3164)
  Fixed a false "the ctx% on screen and the one reported by mod differ" warning that `tako orchestrator self` /
  `status` showed every time for Claude Code sessions whose auto-compact window is smaller than the model's
  window. The on-screen percentage is now compared with whichever window it is closer to, and when the
  auto-compact window is unknown the warning says the gap may only be a difference in windows (#3164)
- Claude Code が会話を圧縮した後、次の応答が来るまでの間、`tako orchestrator self` / `status` に
  「ctx% の画面と transcript がずれています」という誤った警告が載り続ける問題を修正。会話記録に残った圧縮前の
  使用量とは比べない。画面に ctx% が出ていないセッションでは圧縮後のトークン数から ctx% を出すので、圧縮した
  直後に圧縮前の値で引き継ぎの知らせが届くこともない (#3168)
  Fixed a false "the ctx% on screen and the transcript differ" warning that `tako orchestrator self` / `status`
  kept showing after Claude Code compacted a conversation, until the next response arrived. The usage left in the
  transcript from before the compaction is no longer compared. For sessions that do not show ctx% on screen,
  ctx% is now derived from the token count after the compaction, so a handoff notice is no longer sent right
  after a compaction because of the old value (#3168)
- [macOS] スマホ接続の daemon で、要求に答え終えた瞬間に別の要求や見張りの処理が重なると、使い回している接続が
  1 本切れることがある問題を修正。切れても繋ぎ直せば続けられる形で、実際に起きた記録は無い (#3162)
  Fixed a rare case where the phone-access daemon dropped a reused (keep-alive) connection when another request
  or a monitoring check landed in the very instant a request finished. Clients could simply reconnect, and there
  is no record of it happening in practice (#3162)
- [macOS] スマホ接続の daemon と GUI 内蔵の MCP の HTTP（`TAKO_MCP_URL`）で、大きな応答や 30 秒を超えるダウンロードの
  途中に別の要求や見張りの処理が重なると、応答が最後まで届かずに切れることがある問題を修正。ごく短い間に重なったときだけの
  形で、実際に起きた記録は無い (#3171)
  Fixed a rare case where the phone-access daemon and the GUI's built-in MCP HTTP endpoint (`TAKO_MCP_URL`) cut a
  large response, or a download longer than 30 seconds, short when another request or a monitoring check landed in
  a very brief window. There is no record of it happening in practice (#3171)
- Claude Code 2.1.323 以降で、入力欄の上の帯を描く他の mod と一緒に使うと、tako の行が他の mod の行より上に
  出ていた問題を修正。これまでどおり他の mod の行の下に出る (#3151)
  Fixed tako's row appearing above other mods' rows in the band over the prompt on Claude Code 2.1.323 and later.
  It is drawn below them again (#3151)

## [0.8.48] - 2026-12-23

Nightly patch release (automated). Changes since v0.8.47:
夜間パッチリリース（自動）。v0.8.47 以降の変更:

- [修正] スマホ（PWA）の送信の失敗で入力を戻し、ペインの閉鎖・端末の削除でつなぎ直しを止め、遡り中の init で最下段へ飛ばない (#3120 / #3121 / #3122) (#3135)
- [修正] #3098 のテストの下ごしらえが、止まりかけの受け入れのスレッドが閉じる fd へ見張りを当ててソケットを排出中にしないようにする (#3140) (#3146)
- [修正] remote daemon と GUI 内蔵の MCP HTTP の入口で Transfer-Encoding 付きの要求を断る (#3110) (#3127)
- [修正] 利用者の git 設定で差分・ログ・ブランチを読み違えないよう、出力の形を固定して起こす (#3139) (#3141)
- [改善] CI の macOS ジョブを build + test と lint + スクリプトの検査の 2 本に分けて並走させ、rust-cache は main の push でだけ保存する (#3126) (#3128)
- [修正] 蓋を閉じて外部ディスプレイで使っている間は画面を消さず、検証プロセスは本物の pmset displaysleepnow を打たない (#3142) (#3143)
- [修正] 立て直した直後に溜まった接続を一度に受け入れても要求を積み残さないよう、tiny_http の写しの TaskPool::spawn へ上流 PR #291 の差分を当てる (#3125) (#3136)

### Fixed

- [macOS] 蓋を閉じて外部ディスプレイで使っていると、画面が消えてロックされる問題を修正。物理の外部ディスプレイが
  つながっている間は画面を消さない。`tako sleep-guard status` に消していない理由が出る (#3142)
  Fixed the screen turning off and locking while a Mac is used with its lid closed on an external display.
  tako no longer turns displays off while a physical external display is connected, and
  `tako sleep-guard status` shows why (#3142)

## [0.8.47] - 2026-12-09

Nightly patch release (automated). Changes since v0.8.46:
夜間パッチリリース（自動）。v0.8.46 以降の変更:

- [修正] テストのプロセス共有の profiles/ へ書く 34 本を run_alone! の子へ移し、親からの書き込みを型の書き口の番と番犬で名指す (#3099) (#3137)
- [修正] ペインを閉じたときの器の kill の失敗を「既に無い」と区別し、結果の記録・1 回の再試行・閉じたのに残っている器の印を残して次の起動で回収する (#3109) (#3114)
- [修正] git の出力のパスを core.quotepath の 8 進の引用のまま使わず、日本語名のファイルをステージ・色付け・差分で正しく扱う (#3119) (#3124)
- [修正] tako remote stop が「起動していた」の記録を消せなければ成功と言わず断る (#3112) (#3118)
- [修正] テストのプロセス共有の accounts.yaml へ書く 9 本を run_alone! の子へ移し、親からの書き込みを書く前に名指す (#3071) (#3102)
- [修正] CLI も MCP も相対パスを素通ししていた欄を呼び出し元の cwd で解き、remote shortcuts の remove は相対を断る (#3084) (#3097)
- [修正] スマホの操作セッションの区切りと接続の通知の猶予・貼り付けの確認の免除をスリープをまたいで測り、朝の入力で通知と session_start を出す (#3106) (#3117)
- [修正] 監督の TTL の手放しと監督の drop が張り直す前の Server を呼び手のスレッドで drop せず背景で手放し、待ち行列が埋まっていても張り直し・終了を止めない (#3098) (#3105)
- [修正] アプリ内の自動更新確認の期限を壁時計で持ち、スリープ中に進まない timer 1 本で 24 時間を待たない (#3107) (#3116)
- [修正] MCP の HTTP の受け入れのテストを GUI と同じ fd の上限で走らせ、CI の macOS の soft 256 で立て直した待ち受けが繋いだままの相手で再び溢れないようにする (#3104) (#3111)
- [修正] tako_confirm_close・tako_panel の幅 / 隠しファイル・tako_recent clear が保存の失敗を「設定の保存に失敗」で断り、断ったときは画面とメモリを変えない (#3108) (#3115)
- [修正] 本文を読まずに捨てる要求の巨大な Content-Length で remote daemon と GUI の MCP HTTP が abort しないよう、tiny_http の写しの捨て読みを固定 8 KiB にする (#3101) (#3113)
- [修正] 選択肢として読めないスラッシュコマンドの窓の間の送信を断り、入力欄の読み手と送達フローが窓へ字と Enter を入れない (#3087) (#3103)
- [修正] remote daemon の受け入れた接続に受信の期限を当て、要求を送らない相手で fd とスレッドを持ち続けない・添付の本文の読みの誤りを本文の終わりにしない (#3068) (#3094)
- [修正] 人が打ったスラッシュコマンドの窓を choice_dialog の kind command_window で返し、respond を勧めず窓の間の Escape だけを通す (#3086) (#3096)

## [0.8.46] - 2026-12-08

Nightly patch release (automated). Changes since v0.8.45:
夜間パッチリリース（自動）。v0.8.45 以降の変更:

- [修正] 内蔵 MCP の HTTP が待ち受けを諦めても受けのループを抜けず、ポートを持ったまま fd 表の空きを待って同じソケットで立て直す (#3079) (#3095)
- [修正] 選択肢の行頭のスクロールの印（↓ 3. / ↑ 4.）を並びに入れ、「残り N 件」の行を選択肢にせず hidden_options で返す (#3088) (#3090)
- [修正] 送達確認の Enter の再送を Enter の前に控えた入力欄の形でだけ判定し、スラッシュコマンドの窓の上のエコーを残りと読まない (#3085) (#3093)
- [修正] #3060 の実経路の D が起こし直した理由を書かれるまで待って読み、記録の遅れを注入して読みの時刻で落ちないことを確かめる (#3083) (#3092)
- [修正] remote の /ws で動いているペインへ後から来た購読へ最後の init を渡さず、次の採取の init から始める (#3074) (#3091)
- [修正] GUI 内蔵の MCP の HTTP が accept の誤り 1 回で受けをやめず、同じソケットで張り直して理由を persist.log へ残す (#3067) (#3081)
- [修正] MCP の相対パスを呼び出し元ペインの cwd で解く小道具の 1 実装へ寄せ、基準が無ければ日英の理由で断る（GUI のプロセスの cwd で解かない） (#3076) (#3089)
- [修正] PWA のターミナル表示を端末のモデルから描き、チャット ↔ ターミナルの 2 回目の切り替えで空にしない・chat の間の履歴を上限で切る (#3075) (#3082)
- [修正] 子の tako remote serve の起動前の断りを型で親へ渡し表示言語に従わせる (#2365) (#3080)
- [修正] MCP の引数の null を「渡していない」に読む 1 か所へ寄せ、click / paste_guard の欄ほかの null で関係のない断りを返さない (#3072) (#3078)
- [修正] tako setup undo が MCP 登録・指示ファイルの同期ブロックを外す書き込みを共通の書き手へ寄せ、番犬をパスを受け取る書き手まで広げる (#3065) (#3077)
- [修正] remote daemon が accept の誤り 1 回で降りず、待ち受けを同じソケットで張り直し、降りるときは理由を残して GUI が起こし直す (#3060) (#3070)
- [修正] #3047 の大きなフレームのテストで、クライアントが書き終える前にサーバーが切った送りの失敗を許す (#3058) (#3064)
- [ドキュメント] 作業ログのまとめ（PR #2984〜#3066 の 39 本）と現在状態の更新 (#3069)
- [修正] 会話ログの読みを UTF-8 でない行で打ち切らない 1 実装へ寄せ、末尾読みの窓より前の UTF-8 の検査を外す (#3050) (#3066)
- [修正] remote daemon の /ws 以外の HTTP 応答にも送信の期限を当て、読まない相手で HTTP ワーカーが止まり続けないようにする (#3056) (#3059)
- [修正] GUI / remote daemon が open・osascript を起こした子を刈り取り、ゾンビで残さない (#3048) (#3054)
- [修正] MCP の登録が claude / codex の設定ファイルを書く 3 か所を共通の書き手へ寄せ、事前信頼の行や本体の書き込みを消さない (#3061) (#3063)
- [修正] settings / layout / recent / shortcuts の保存を共通の書き手と錠の内側の読み変え書きへ寄せる (#3046) (#3062)
- [改善] 会話ログの末尾の読みを、応答が全行の読みとバイト一致する形で末尾の窓だけ解析する (#3042) (#3051)
- [修正] スマホの添付（POST /api/upload）を CLI / MCP の添付と同じ uploads の 1 実装へ寄せ、同じ名前を上書きせず置き場に .gitignore を置く (#3055) (#3057)
- [修正] 事前信頼の書き込みを共通の書き手へ寄せ、並べた spawn で claude / codex / agy の設定ファイルを壊さない (#3045) (#3053)
- [修正] remote の /ws の購読キューに上限を付け、書き込みに期限を当て、受信の Close / Ping を処理し、つなぎ直しで前の購読を外す (#3047) (#3052)

## [0.8.45] - 2026-12-07

Nightly patch release (automated). Changes since v0.8.44:
夜間パッチリリース（自動）。v0.8.44 以降の変更:

- [修正] MCP の残骸の掃除・移行と tako logs list / show のディスクの走査・削除を UI スレッドから外す (#3029) (#3049)
- [修正] MCP tako_remote_messages の会話ファイルの読みと全行の解析を UI スレッドから外す (#3032) (#3044)
- [修正] インストーラーと言語サーバの取得を接続 + 無通信の上限で縛り、届き続ける取得を応答の頭から切らない (#3033) (#3043)
- [修正] MCP と設定画面の orchestrator projects / profiles / accounts の YAML の読み書きを UI スレッドから外す (#3028) (#3041)
- [修正] 器のペインへの tako scroll / MCP tako_scroll_pane を準備→問い合わせ→着地の段に分け、UI スレッドで tmux を待たない (#3027) (#3039)
- [修正] SSH 先のプレビューの保存（MCP / CLI・実行の前の保存）で ssh / sftp を UI スレッドで待たない (#3026) (#3038)
- [修正] agent の起動待ちと順番待ちの swap の判定を、使用の量ではなく直近の増加で止める (#3015) (#3021)
- [修正] 検証プロセスの tako update apply / apply-zip / repair は門を通らなければ本物に触らない (#3036) (#3040)
- [修正] orchestrator self の workers.yaml・transcript・引き継ぎの読みを UI スレッドから外す (#3017) (#3030)
- [修正] tako update（引数なし）を tako update status と同じ要求・出力にする (#3025) (#3037)
- [修正] tako update apply / apply-zip / repair を background で答え、ダウンロードに接続と無通信の上限を持つ (#3023) (#3035)
- [修正] verbatim の前置きの判定が多バイト文字の途中で split_at して panic する件を直す (#3031) (#3034)
- [修正] tako update（status / check）を background で答え、brew / gh / GitHub API の待ちに上限を持つ (#3018) (#3024)
- [修正] プレビューの監視の同期を、張れない dir だけ外して残りを監視する形にする (#3016) (#3022)

## [0.8.44] - 2026-12-06

Nightly patch release (automated). Changes since v0.8.43:
夜間パッチリリース（自動）。v0.8.43 以降の変更:

- [修正] macOS 27 で serve 経由の接続が全部 peer_unresolved になる件を、nettop で接続元を引く落とし先で直す (#3010) (#3019)
- [修正] tmux が pane-died を捨てて死んだまま残った器を、tako が猶予の後に書き出してから閉じる (#2985) (#3013)
- [修正] 「Finder で表示」の AppKit の呼び出しを gpui の App の借用の外（main queue）で行う (#3014) (#3020)
- [修正] 器の pane-died フックの書き出しと kill-pane を、文脈のペインが死んでいるときだけ走る形にする (#3002) (#3009)
- [修正] test-lsp-arduino-1951.sh の ④ を専用の写しで開き、① / ② / ⑤ の素材を自動保存で書き換えないようにする (#3006) (#3012)
- [修正] test-account-mcp-2912.sh の cli() と GUI を砂場の CODEX_HOME で起こし、projects mcp の一覧の名前が砂場の定義だけかを確かめる (#3005) (#3011)
- [修正] 修正前の対照に /Applications の本体を既定で使う検証 5 本を、入れた本体の版に左右されない形にする (#2999) (#3008)
- [修正] test-worker-mcp-scope-2412.sh の projects mcp を砂場の HOME・CLAUDE_CONFIG_DIR・CODEX_HOME で呼び、一覧の名前が砂場の定義だけかを確かめる (#3000) (#3007)
- [改善] 実 tmux の器のテストで器が消えないとき、後始末のどの段で止まったかを名指す (#2985) (#3004)
- [修正] bash 3.2 が $( … ) の中の case の腕の ) で置換を閉じる形を検証スクリプト 3 本 14 か所で ( で開く形へ直し、番犬と実の 3.2 との突き合わせを足す (#2996) (#3003)
- [修正] test-worker-mcp-scope-2412.sh の before の腕をこの木のビルド + TAKO_2412_LEGACY=1 で起こす (#2997) (#3001)
- [修正] 利用上限の自動復帰がリセット後に黙って止まらないようにし、見送りの理由と見回りの生死を残す (#2928) (#2994)
- [修正] 偽 Messages API の「Show this card」が claude の MCP ツールの遅延読み込み（tool search）を ToolSearch の往復で吸収し、形を読めなければ shape_unknown で名指す (#2986) (#2998)
- [修正] `tako master --tab` の新しいタブをプロファイルの cwd で開く (#2989) (#2993)
- [修正] solo のプロファイルの [1m] 警告の見出しを profiles show でも solo にし、起動の警告と同じ 1 実装から語を取る (#2925) (#2992)
- [改善] tako が起こす claude に tako の MCP を起動の行で渡し、診断はアカウントごとの設定 dir の状態を出す (#2912) (#2984)

## [0.8.43] - 2026-12-04

Nightly patch release (automated). Changes since v0.8.42:
夜間パッチリリース（自動）。v0.8.42 以降の変更:

- [ドキュメント] 作業ログのまとめ（PR #2977〜#2983・#2990）と現在状態の更新 (#2991)
- [機能追加] ステータスバーで agy の 5h / 7d を出す（外部 PR #2988 の取り込み + panic の直し） (#2990)
- [修正] agy の /usage の読みが画面の文字で panic しないようにする (#2988)
- [機能追加] ステータスバーの利用制限表示で agy の 5h / 7d を出す（unsupported を置き換え）

## [0.8.42] - 2026-11-19

Nightly patch release (automated). Changes since v0.8.41:
夜間パッチリリース（自動）。v0.8.41 以降の変更:

- [修正] ssh / sftp の実体を覚え、リモートフォルダの見張りの tick ごとにログインシェルを起こさない (#2980) (#2983)
- [修正] GUI の背景の段から起こした待つ子にも打ち切りの SIGTERM が届くよう、子を既定のシグナルマスクで起こす (#2979) (#2982)
- [修正] リモートフォルダの自動復帰の見張りの生死の判定（ssh -O check）を背景の段へ出し、UI は結果だけを受けて復帰待ちを進める (#2976) (#2981)

## [0.8.41] - 2026-11-18

Nightly patch release (automated). Changes since v0.8.40:
夜間パッチリリース（自動）。v0.8.40 以降の変更:

- [修正] ssh の検知の着地（引き取り）が UI スレッドでログインシェルを待たないよう、ssh の実体を走査の段で引く (#2969) (#2978)
- [修正] setup-mcp の claude / codex / agy の CLI と remote_fs の ssh / sftp を上限つきで待ち、打ち切りを理由と次の一手で返す (#2967) (#2973) (#2977)
- [ドキュメント] 作業ログのまとめ（PR #2955〜#2974） (#2975)
- [修正] tako_sleep_guard の蓋閉じの準備・片付けと stale の着地の版の読みを UI スレッドから出し、状態の照会は今の claude の版を 1 回だけ読む (#2961) (#2966) (#2974)
- [修正][Windows] Web ビューのページが宛先のあいだも tako のショートカットを先取りして届ける (#2948) (#2971)
- [修正] MCP の tako_setup_mcp / tako_setup / tako_config_share を background で答え、UI スレッドで外部プロセスを待たない (#2961) (#2968)
- [修正] モデル一覧と stale binary の版の問い合わせを上限つきの門番へ寄せ、返らない CLI で固まらない (#2951) (#2965)
- [修正][Windows] スマホのショートカットの既定のデスクトップ・ダウンロードを Known Folder で引き、OneDrive へ移したデスクトップも出す (#2939) (#2964)
- [修正][Windows] 検証プロセスの tako setup が本物のユーザー環境変数 Path を読み書きしないようにする (#2959) (#2962)
- [修正] MCP の tako_setup_bootstrap / tako_setup_models を background で答え、UI スレッドで外部 CLI を待たない (#2956) (#2963)
- [修正] tako setup bootstrap status などの認証確認を環境診断と同じ上限つきにし、打ち切りを「認証: 不明」と知らせて孫まで止める (#2942) (#2955)
- [ドキュメント] ビルド方法の前提条件に Node.js（npm）を足す (#2943) (#2958)
- [ドキュメント] 作業ログのまとめ（PR #2908〜#2953） (#2957)
- [修正] Web ビューへ渡す URL の検査を 1 実装に寄せ、javascript: と NSURL が解釈できない形を断って GUI を落とさない (#2937) (#2953)
- [修正][Windows] 検証起動の GUI は本番の固定パイプ名を取らず data dir ごとの名前で立てる (#2940) (#2952)
- [改善][Windows] psmux の器の conf に能力で warm off を載せて正本を 1 つにし、器のクライアントを backend の解決へ揃え、素のペインのシェルは包みの pwsh を挟まずに起こす (#2484) (#2950)
- [修正][Windows] Web ビューの中身を見せ、ページの後の打鍵をターミナルへ戻す (#2429 / #2430) (#2938)
- [修正][Windows] 器（psmux）へ再 attach したペインでも dev サーバーのポートを検知するよう、器のペインのキーの根を器の中のシェルにする (#2935) (#2947)
- [修正][Windows] GUI の標準出力・標準エラーへの書き込みは書けなくても落とさない（出力マクロの差し替えと GUI の規則） (#2936) (#2945)
- [改善][Windows] 対応表の未実測 5 件を実機の実測で判定し直す (#937) (#2946)
- [修正] PWA から使っていない geist を外し、Node 24（npm 11）でも npm ci と build.rs の自動ビルドが通るようにする (#2930) (#2944)
- [修正][Windows] tako の実行ファイルの解決で、入れた本体から走っていれば PATH の別の tako.exe より隣を先に使う (#2931) (#2934)
- [修正][Windows] リモートの自動復帰の判断を「記録 → OS」の順にし、記録が無ければ未対応 OS でも通知欄へ赤字を出さない (#2929) (#2933)
- [修正] 言語サーバの未導入の帯に高さの上限を置き、狭いペインでもコードの行を押し出さないようにする (#2751) (#2932)
- [改善][Windows] 境界 B37 fs_meta の Windows の腕に同一性・状態変更時刻・置き換え保存を実装する (#2921) (#2927)
- [修正] [1m] 警告の解除の案内をモデルを決めた段から組み、案内どおりに打てば消える形にする (#2918) (#2926)
- [修正] setup の --answers の launch_agent の説明を今の挙動（--yes と同じ非対話で、値によらず対話のアシスタントを開かない・none は互換で受理）へ直す (#2902) (#2924)
- [リファクタ][Windows] ファイルの同一性・実行ビット・symlink・置き換え保存の OS 差を境界 B37 の platform::fs_meta へ寄せ、Windows の縮退を型で見えるようにする (#2861) (#2923)
- [修正] issue2826 のバイト一致テストのシェルで印（OSC 133;A）を stty raw の後に出し、ICRNL の窓で間欠的に落ちるのを止める (#2920) (#2922)
- [修正] worker の [1m] 警告（tako master の起動・profiles の warnings）を spawn が実際に付ける model で判定する (#2915) (#2919)
- [リファクタ][Windows] 子プロセスのグループ化・打ち切り・終了シグナルの読み取り・daemon 化を platform::process へ寄せる (#2860) (#2917)
- [修正] master の system prompt の Worker Model Policy 節と tako master の起動の行の worker の値を spawn と同じ 1 実装から出す (#2907) (#2916)
- [リファクタ][Windows] フルディスクアクセスの案内（B15）の OS の腕を tako_control::platform::fda へ移し、診断と setup を境界の答えを見る単一の経路にする (#2859) (#2913)
- [修正] CLAUDE_CONFIG_DIR を向けた環境で claude の MCP の書き先・登録済みの判定・健全性・直書きを claude CLI と同じ $CLAUDE_CONFIG_DIR/.claude.json へ揃える (#2906) (#2914)
- [修正] macOS の蓋閉じ継続も倒した主を記録し、自分が倒した上書きだけを終了時・設定 off で戻す (#2904) (#2911)
- [修正] profiles show / set の resolved_worker_* を spawn と同じ 1 実装の値にし、効かない worker_effort / worker_model を注記する (#2891) (#2909)
- [ドキュメント] 作業ログのまとめ（PR #2755〜#2901） (#2910)
- [改善] tako setup の MCP の行と setup-mcp の要約の書き先を、ほかの行と同じくホームを ~ に縮めて出す (#2892) (#2908)
- [改善] docs の内部リンク検査で同じページ内の #リンクもそのページの id と突き合わせる (#2898) (#2901)
- [リファクタ][Windows] sleep_guard.rs の macOS の腕（IOKit・pmset・QoS）を境界 B9 platform::power / lid へ移し、呼び出し側を単一経路にする (#2857) (#2905)
- [リファクタ][Windows] 窓の枠の OS 差（位置・最大化・元に戻す・アプリメニュー・枠の寸法）を tako-app/src/platform/window_chrome.rs（境界 B36）へ移す (#2858) (#2900)
- [修正] tako setup --help の説明を「質問ゼロ」から今の契約（端末なら足りないものを聞き、ログイン済みなら最後に対話のアシスタント。--yes / --answers は聞かずに入れて対話も開かない）へ直す (#2897) (#2903)
- [リファクタ][Windows] ports.rs の macOS 実装（libproc）を境界 B5 platform::procinfo へ移し、境界が ports を呼ぶ逆向きの依存をなくす (#2856) (#2896)
- [機能追加] 入れ方・使い方動画を初回起動の新しい流れで作り直す (#2886) (#2895)
- [修正] verify_pid_identity の実プロセスのテストの子を shim を通らない /bin/sleep へ替え、落ちたら材料を添える (#2874) (#2894)
- [ドキュメント] tako setup の説明を、最後に開く対話のアシスタントと依存の [y/N] に合わせる (#2889) (#1572) (#1587) (#2899)
- [修正] CI 待ちの期待名を実行した木ではなく PR の head の workflow から導き、base にだけある job が走っていなければ既定で緑にしない (#2883) (#2887)
- [ドキュメント] 初回起動の説明・図・動く図を、ボタン → setup → 対話 → master の流れに合わせる (#2869) (#2876) (#2890)
- [スタイル] docs の灰色の段を Starlight の向きへ直し、図の説明文・フッター・検索の抜粋を読めるようにする (#2877) (#2888)
- [修正] ファイルツリーの断りの通知をルートからの相対パスへ縮め、通知欄の高さを本文 4 行で止める (#2760) (#2885)
- [修正] check-windows.sh の -p / --package で --workspace を足さず、そのクレートと依存だけを検査する (#2851) (#2884)
- [修正] 初回起動の自動セットアップをやめ、ボタン → setup → 対話 → master の流れにする (#2879) (#2882)
- [修正] auto mode の確認「Auto mode can't check actions」を検出し status / watch / respond で答えられるようにする (#2841) (#2880)
- [修正] remote daemon の {keys} をキー名の文字ではなく生のキー（SendKeys）で送り、キーの断りで IPC の接続を捨てない (#2765) (#2881)
- [ドキュメント] 入れ方のページの更新通知の場所と Gatekeeper の手順を今の画面に合わせる (#2869) (#2878)
- [改善][Windows] Windows の clippy の指摘 13 件を 0 件にし、CI の Windows ジョブに macOS と同じ 3 つの宇宙の clippy のゲートを入れる (#2850) (#2862)
- [修正] ssh の ControlPath を OpenSSH の一時の接尾辞を足しても sun_path に収まる置き場へ倒し、どこにも置けなければ多重化なしで繋ぐ (#2855) (#2873)
- [改善] 番犬 ui_key_notation の規則 A / B が \u{…} エスケープを値で読み、大文字の \u{21E7} も名指す (#2867) (#2872)
- [機能追加] tako の入れ方・使い方動画を作る (#2866) (#2871)
- [機能追加] tako のプロモーション動画をリメイク（台本・収録・合成・音のソース） (#2864) (#2865)
- [修正][Windows] tako edit ほかのヘルプの打鍵（⌥← / ⌘⌫ / ⌘F / ⇧ ほか）を keys の表から実行 OS で引き、clap のヘルプへの直書きを番犬で止める (#2854) (#2863)
- [修正][Windows] 作業 dir が 8.3 の短い形でも事前信頼で確認が出ないよう、長い形の鍵と渡された形の鍵の両方を書く (#2843) (#2849)
- [修正] ipc_socket の参照ファイルのテストを深い TMPDIR でも成り立つ形にし、置き場を器へ寄せる (#2847) (#2853)
- [修正][Windows] 残りの Modifiers::platform の直読み（修飾ドロップ・入力欄の貼り付け・confirm-close のヘルプ）を keys の表へ寄せ、番犬で直読みの増加を止める (#2844) (#2852)
- [修正][Windows] 失敗で終わったテストプロセスの使い捨て dir も終了時に消す（ExitProcess は atexit を飛ばす） (#1581) (#2848)
- [改善][Windows] Windows ターゲットのコンパイラの警告 36 件を 0 件にし、CI の Windows ジョブに警告 0 件のゲートを入れる (#1537 #1827) (#2846)
- [修正][Windows] 起動時の claude の版の控え quick_claude_version が exe の版リソースも読み、Windows の .local\bin\claude.exe で版を返す (#2842) (#2845)
- [改善][Windows] tako mod が Windows の Claude Code で読まれ報告が届くことを CI で実測して対応表を確定し、事前信頼の鍵を claude の形へ寄せる (#1886) (#2834)
- [修正][Windows] 「修飾 + クリック / Enter」の操作（確認スキップ・コミット確定・設定の確定・タスクの返答）を Windows は Ctrl で効かせ、案内も落とさず出す (#1601) (#2840)
- [修正][Windows] PTY ループが登録より前に終わった子の ChildExit を落とさない（tick_screens のテストの間欠の真因） (#2729) (#2838)
- [機能追加] 外の購読者へ変化を流す口 tako_events（長ポーリング）の最初のスライス (#2731) (#2837)
- [改善] 能力表の agy の起動ごとの MCP とリモート操作の 2 マスを agy 1.5.3 の実態に合わせる (#2831) (#2836)
- [修正][Windows] 作りたてのペインへの改行つき送信（send_input / master --tab / solo --tab）をシェルの準備を待つ送達フローへ寄せる (#2826) (#2833)
- [修正][Windows] 実行ペインで利用者のコマンドが最上位の終端エラーでも終了コード・案内・Enter 待ちを出し、導入代行の断りの文に CR を残さない (#2827 #2828) (#2832)
- [改善] 能力表の agy の 2 マス（アカウント切替・worker の事前信頼）を実態に合わせる (#2829) (#2830)
- [改善][Windows] send_input の keys / attachments の実 PTY テストを ConPTY でも回し、対応表に引数の行を足す (#2824) (#2825)
- [修正] codex のアカウント切替の理由文と setup-mcp の書き先の記述を CODEX_HOME の実装に合わせる (#2820) (#2821)
- [改善][Windows] 導入代行の失敗の文に pwsh 7 の色の符号と 5.1 のインストーラ本文を載せず、実行ペインに 5.1 の包みの行を出さない (#2822) (#2823)
- [修正] 器なしの worker も status の has_running_children を PTY 直下の子から数える (#2804) (#2819)
- [改善][Windows] 受け入れゲートの evidence に pwsh 7 の色の符号と 5.1 の包みのスクリプト行を載せない (#2812) (#2817)
- [修正] codex の worker の事前信頼を worker に渡る CODEX_HOME の config.toml へ書く (#2816) (#2818)
- [修正] 器なしの codex / agy の worker も report と status が会話の記録を読む (#2805) (#2813)
- [修正] 共通ルールの同期の書き先と導入計画の本体の置き場を CODEX_HOME の解決の正本へ通す (#2810) (#2815)
- [修正] 器なしのペインを閉じても、シェルが終わる間際に書いた出力で exit と PTY の wait が互いに待って残らないようにする (#2803) (#2814)
- [改善][Windows] claude が Git Bash を要るかを CI で実測し、要らないことを導入計画で知らせる (#2433) (#2811)
- [機能追加][Windows] 任意依存（psmux / Git）の導入を winget で代行し、UAC が出るものは同意があるときだけ起こす (#2433) (#2809)
- [修正][Windows] 受け入れゲートの PowerShell 5.1 の stderr を CLIXML のまま載せず平文へ戻す (#2800) (#2807)
- [修正] CODEX_HOME の解決を 1 実装へ寄せ、空・空白だけの値を未設定と同じに読む (#2798) (#2808)
- [ドキュメント] 器（tmux / psmux）を「worker 管理に必須」と書くのをやめ、無いと何が欠けるかで書く (#2792) (#2806)
- [改善][Windows] codex / agy の導入を Windows でも公式の install.ps1 で代行する (#2791) (#2801)
- [修正] remote の起動時の自己疎通が接続元検証の 403 を到達と数えず、理由と次の一手を言う (#2786) (#2802)
- [修正] setup の --answers が BOM 付きの UTF-8 と UTF-16（PowerShell 5.1 の Out-File の既定）の答えを読めるようにする (#2789) (#2799)
- [修正] remote daemon が serve を張った後で断っても、張った serve の設定を残さない (#2793) (#2797)
- [修正][Windows] claude の導入代行が install.ps1 を実行ポリシーの対象外の形（本文をテキストで読む -EncodedCommand）で起こす (#2790) (#2796)
- [機能追加] アンインストールで連携を外しデータは残す片付け tako setup undo（Windows のアンインストーラーから呼び、cask の zap を直す） (#2788) (#2795)
- [修正] remote daemon が待ち受けの後で断っても自分が書いた port ファイルほかを残さない (#2781) (#2794)
- [修正] CSI u を運べない器（psmux）のペインでだけ修飾付き Enter を ESC CR で送る (#729) (#2787)
- [修正] Windows の remote daemon → GUI の名前付きパイプの読み取りに unix と同じ上限を付ける (#2774) (#2784)
- [改善] setup deps の Tailscale の行を remote の対応表の判定で gate する (#2776) (#2785)
- [修正] Windows の remote の接続元検証で OpenProcess で開けない接続元の名前を在籍表へ落とす (#2773) (#2783)
- [修正][Windows] setup が Path に足す置き場と案内の undo-path 1 本が外す置き場をそろえる (#2775) (#2782)
- [修正] issue2746 の (d) が解決スレッドの順番に依存して間欠的に落ちる件を、名指すサーバの答えを restart の前に覚えへ入れる形で直す (#2766) (#2780)
- [修正] remote が Windows で tailscale の既定の置き場を見ず、serve の実行ファイル名を tako で決め打ちしていたのを直す (#2772) (#2779)
- [修正] remote daemon の起動門を画面の読み取りに合わせ、待ち受けの前で判定し、setup は器を確かめてから start を案内する (#2771) (#2778)
- [ドキュメント] リリースノートのページの「最新の安定版」を v0.8.40 にした (#2777)
- [テスト] Windows の CI で tako setup とインストーラーの一巡を通しで検査する (#2767) (#2770)
- [修正] Windows の対応表の根拠文と docs の食い違いを直し、setup の末尾の remote の行を対応表で gate する (#2768) (#2769)

## [0.8.40] - 2026-11-07

Nightly patch release (automated). Changes since v0.8.39:
夜間パッチリリース（自動）。v0.8.39 以降の変更:

- [機能追加] tako_send_input に生のキー keys と添付 attachments を足す (#2743) (#2764)
- [修正] persist OFF でもセッションカタログへ載せ、新しい会話は mod の報告で次の確認までに載せる (#2753) (#2763)
- [修正] 言語サーバの解決が restart をまたいで古い答えを覚えへ書き戻さないよう、覚えに ID ごとの世代を持たせる (#2746) (#2761)
- [修正] 追従がカーソル行そのものを器に入れることを余白より優先し、狭いペインの背の高い行の次で往復しない (#2757) (#2762)
- [修正] remote daemon の起動と停止の断りを型へ寄せ表示言語に従わせる (#2365) (#2759)
- [修正] 全節実行の cpp / python の構文の色が言語サーバを自分で決め、比べる行の空を名指して止める (#2716) (#2758)
- [修正] 器（tmux）の最後のセッションが消えてもサーバーを終わらせず、直後に作った器のペインの即死を無くす (#2741) (#2756)
- [修正] visual-test editor-font の md の字送りを 1 行に収まる区間で測り、窓の寸法に合否を預けない (#2752) (#2755)
- [ドキュメント] 作業ログのまとめ（PR #2717〜#2750） (#2754)
- [修正] 全節実行は言語サーバの自動起動の前提を名指しで止め、狭いペインで ⌘F → Enter のヒットが隠れる追従を描いた後に確かめ直す (#2716 / #2737) (#2750)
- [修正] visual-test #745 の注入した会話を pin で守り、番犬の既知の残りの表を空にして消す (#2747) (#2749)
- [修正] tako remote start / stop / status の人向けの表示を表示言語に従わせる (#2365) (#2748)
- [修正] セルフテスト項目 115 の注入した会話を定期更新から守り、#739 の項目に選ぶ直前のペインの診断を足す (#2727) (#2744)
- [修正] test-serve-watch.sh の偽のピアを kill の直後に wait で刈り取り、bash 3.2 で次の見出しの echo が SIGCHLD の EINTR で落ちる形を直す (#2740) (#2742)
- [修正] セルフテスト / visual-test が本物の claude / codex / agy を起こさない形へ（項目 109 は偽のエージェントで確かめる・入口の番犬） (#2726) (#2738)
- [改善] #2690 の凍結分のうち release.sh 7・test-release-retry.sh 5・lib/launch-services.sh 1 のプロセス置換を寄せ、割り込み方の説明を実測で訂正して残り 14 箇所を実害の条件で棚卸しする (#2736) (#2739)
- [修正] visual-test の全節実行で前の節の持ち越しに左右されて止まる 4 節を、節が場面・言語サーバ・読み込みを自分で決める形へ (#2716) (#2730)
- [修正] CI 待ちと merge の結論の行が bash 3.2 の EINTR（プロセス置換の子の SIGCHLD）で消えて終了コードが化ける形を直し、set -e の下で待たずに走らせる子を番犬で名指す (#2690) (#2728)
- [修正] セルフテスト項目 128 の脈動の前提を、シェルの最初のプロンプトを状態で待ってから Running を注入する形へ (#2478) (#2725)
- [修正] visual-test の tasks-input の送信の間を、押下が返った時点の状態と配送そのものの差で判定し、区間全体は静かな回だけ見る (#2721) (#2724)
- [修正] tako context-budget（check / fix）と tako test-residue の人向けの表示を表示言語に従わせる (#2365) (#2723)
- [改善] 初回 exec の空打ちの残り: 手動検証スクリプト 6 本と GUI セルフテスト 2 か所を空打ちへ通し、番犬を広げる (#2228) (#2722)
- [修正] tako search（横断検索・置換・置換の取り消し）と tako jump の人向けの表示の枠を表示言語に従わせる (#2365) (#2719)
- [修正] visual-test の追従の判定を詰めた余白の設計値へ寄せ、viewport-lines の fixture を言語サーバの受け持たない拡張子へ (#2714) (#2720)
- [修正] visual-test の項目 152 のバッジと tasks-input の送信の間を、一覧の着地と App Nap の段差に左右されない形へ (#2711) (#2718)
- [修正] tako queue <コマンド> の進みの行と右パネルの usage / resources ビューを表示言語に従わせる (#2365) (#2717)
- [ドキュメント] 作業ログのまとめ（PR #2698〜#2713） (#2715)
- [修正] セルフテストの節の一時 dir を pid 入りの名前で作り、remove_on_fail の登録簿を終了の後片付けへ載せる (#2704) (#2707)
- [改善] LSP の続き 3 の残り: 補完の読み込みの上限で理由の 1 行・キー / メニューのホバーの読み込み中を語の真下に・カードの脚注に全文の取り方・右クリックメニューの割り込みを数える (#1899) (#2713)
- [機能追加] スマホ（PWA）から PC の負荷と順番待ちを見る・優先度を変える・取り消す (#1999) (#2712)
- [改善] セルフテスト / visual-test の回数の窓のうち PTY の 25 件を状態待ち wait_for_pty_state へ寄せる (#1902) (#2710)
- [修正] tako queue の状況表示と tako usage の人向けの表示を表示言語に従わせる (#2365) (#2708)
- [機能追加] spawn / run の応答に機の余裕と助言・worker の常駐メモリ・能力マトリクス worker_heavy_queue_wait (#1997) (#2709)
- [機能追加] 右パネルの resources ビューとステータスバーの区画（機・実行中・待ち・常駐。段のチップと取り消しは CLI / MCP と同じ dispatch）(#1995) (#2706)
- [修正] 検証起動の GUI が env へ自分で当てた置き場と pid 入りの IPC ソケットを、成功・FAILED・SIGTERM のどの出口でも片付ける (#2686) (#2705)
- [修正] sleep-guard・recover 一式・orchestrator watch の人向けの表示を表示言語に従わせる (#2365) (#2702)
- [修正] 取り消し・打ち切りの子を一時停止で起こし、Job へ入れてから動かす（Windows で孫が Job の外に残る窓を閉じる） (#2697) (#2701)
- [改善] セルフテスト / visual-test の回数の窓のうち background 8 件と画面の静止 4 件を状態待ちへ寄せる (#1902) (#2703)
- [機能追加] 順番待ちに優先度 4 段（既定・変更・エイジング）と終わりの見込み（cargo の N/M・過去の所要時間）を足す (#1996) (#2698)
- [修正] 隔離の印で TAKO_DATA_DIR を付けない CLI の手元の処理が本番の data dir を使わないようにする (#2694) (#2699)
- [ドキュメント] 11/03 昼までの作業ログをまとめる（PR #2678〜#2696 の 13 本） (#2700)
- [修正] セルフテスト項目 41c-2 の Tab 確定を固定 800ms ではなく echo の出力の行を状態で待って確かめ、Enter の直前の固定待ちを番犬で縛る (#2689) (#2695)
- [修正] todo list / expand / collapse と sessions list / link の人向けの表示を表示言語に従わせる (#2365) (#2696)
- [修正] visual-test の成功・知らない節の出口も後片付け cleanup_process_scoped を通す (#2491) (#2687)
- [改善] test-wait-pr-checks.sh の assert が落ちたら腕の出力・終了コード・偽 gh の呼ばれ方を CI のログへ出す (#2690) (#2693)
- [修正] 検証用の設定置き場を読むだけの口で作らず、tako usage が空の tako-agent-config-<pid> を残さないようにする (#2685) (#2692)
- [修正] orchestrator projects / guide の一覧 / sessions resume / todo show の人向けの表示を表示言語に従わせる (#2365) (#2691)
- [機能追加] 横断検索に置換: プレビュー → 1 行 / ファイル / 全部 → 取り消し (#2045) (#2683)
- [修正] セルフテスト項目 56 が kill 確認の close の着地を状態で待ってから確かめ、同じ update で確かめる形を番犬で縛る (#2684) (#2688)
- [修正] 返答の配送の理由と移行の記録の理由（tako migrate の reason）を表示言語に従わせる (#2365) (#2682)
- [改善] 起動待ちのペインに理由・順番・今すぐ起こすの帯を出し、待っている間の入力をペインへ流さない (#2425) (#2681)
- [修正] 言語サーバの -32801 ContentModified を最終の失敗にせず、読み込み中なら済むのを待って問い直す (#2673) (#2680)
- [修正] 引き継ぎの移行のサマリ・運用メモの肥大の警告・workers の再送コマンドのプレースホルダを表示言語に従わせる (#2365) (#2679)
- [修正] preview_changelog の開く切替のテストを過去の固定時刻のコミットで比べ、分の境目で落ちないようにする (#2676) (#2678)
- [ドキュメント] 11/02 夜までの作業ログをまとめる（PR #2660〜#2675 の 10 本） (#2677)
- [修正] visual-test lsp-context-menu が偽サーバに全項目の能力を申告させ、ずれを CI の番犬で縛る (#2537) (#2675)
- [修正] orchestrator の応答の warnings の残り 3 つ（引き継ぎの移行・モデルの食い違い・事前信頼の失敗の detail）を表示言語に従わせる (#2365) (#2674)
- [修正] 画面構成の変更（macOS の画面再構成）を記録し、UI ストールの分類が「画面構成の変更の処理中」と名指す (#2666) (#2672)
- [修正] PowerShell の統合スクリプトをテストごとの置き場へ書き、製品の読み込みは共有違反だけ読み直して読めなければ警告する (#2659) (#2671)
- [修正] UI ストールの分類の窓を遅延の間だけにし、期限より前に終わった区間を専有と名指さない・半分未満は内訳を書く (#2665) (#2669)
- [修正] orchestrator の設定の理由（作らなかった理由・adopt の判断）と他モジュールが組む注記を表示言語に従わせる (#2365) (#2670)
- [修正] tako mod の報告・status・on/off・帯の切り替えの画面の採取と ui.json の読み書きを GUI のメインスレッドから外す (#2663) (#2668)
- [修正] 会話の再起動の断り・建て直しの失敗・リモートフォルダの自動接続の注記を表示言語に従わせる (#2365) (#2667)
- [修正] 既存ペインの SSH 化の断り（PaneSshBlock）を表示言語に従わせ、remote daemon の 409 の読みを型の 1 実装へ寄せる (#2365) (#2661)
- [修正] ペインの close の worker レジストリへの記録を GUI のメインスレッドで書かない (#2657) (#2660)
- [ドキュメント] 11/02 昼までの作業ログをまとめる（PR #2649〜#2658 の 7 本） (#2662)
- [修正] 夜間の footprint の見張りで、起動の区間に重い処理が重なった夜は測り直し、なお重なれば起動時間を比べない (#2652) (#2656)
- [修正] remote daemon の他の受け口（ファイル・人がやること・コマンドカード・SSH）の本文の断りと注記を表示言語に従わせる (#2365) (#2658)
- [修正] remote daemon の HTTP API の断り（PWA と管理 API の本文の error）を表示言語に従わせる (#2365) (#2655)
- [修正] 2 秒 tick の判定が読むペインの画面を背景で採り、UI スレッドで端末のロックと解析をしない (#2647) (#2654)
- [修正] 引き継ぎの後任の起動とスマホの「+ master」（master_launch::plan）を表示言語に従わせる (#2365) (#2653)
- [修正] orchestrator 系の dispatch（spawn の記録・台帳・worker の状態の準備）を GUI のメインスレッドで待たない (#2646) (#2649)
- [修正] cargo が作る偽の言語サーバ・tako の初回 exec の検査を e2e の時計の外で済ませる (#2228) (#2650)
- [ドキュメント] 11/02 未明までの作業ログをまとめる（PR #2636〜#2645 の 7 本） (#2651)
- [修正] 読めないプロファイルの理由（#2256 の系統）を表示言語で返し、persist.log は日本語のまま残す (#2365) (#2645)
- [修正] issue2576 の番犬の偽シェルの初回 exec を確かめの上限の外で済ませ、全体並列の負荷で不明に倒れる間欠を止める (#2644) (#2648)
- [修正] 選択肢ダイアログへの応答の固定の待ちを GUI のメインスレッドで払わない (#2639) (#2643)
- [修正] context-budget fix がアーカイブ済みのまま作業ログへ戻ったエントリを落として 1 回で収束する (#1675) (#2641)
- [修正] ログインシェルの問い合わせの打ち切りをグループへの TERM → 猶予 1 秒 → KILL にし、rc の後片付け（pyenv rehash のロック）を断たない (#2633) (#2642)
- [修正] リモートの daemon の停止と状態（MCP tako_remote_stop / tako_remote_status・設定画面の停止とリモートタブの読み直し）を GUI のメインスレッドで待たない (#2630) (#2637)
- [ドキュメント] 11/01 夜の作業ログをまとめる (#2638)
- [修正] 器なしの tako tmux open のペインを閉じるときも attach クライアントを先に帰してから PTY を閉じる (#2634) (#2636)
- [修正] 狭いペインで折り返した背景作業の申告をつないで読み、背景作業つき入力待ちを idle に倒す (#1721) (#2635)
- [修正] 隔離中の stop の後始末・対話の setup の導入と QR の表示が機械全体へ触らないようにする (#2624) (#2632)
- [修正] 器のペインを閉じるとき attach クライアントを先に帰してから PTY を閉じる (#2625) (#2629)
- [改善] 隔離 GUI のペインの zsh に利用者の rc を読ませず、pyenv の shim のロックなどの残骸を利用者の環境に残さない (#2627) (#2631)
- [修正] リモートの daemon の起動（MCP tako_remote_start・設定画面の開始）を GUI のメインスレッドで待たない (#1555) (#2628)
- [改善] セルフテストの項目 14 は cargo をリポジトリの根で回し、見つからなければ日英の案内で止まる (#1556) (#2626)
- [修正] ペインログのファイルへの操作を Mutex の内側・メインスレッドから外す (#2618) (#2623)
- [修正] 隔離中の tako remote start が本物の tailscale の serve を張らないようにする (#2619) (#2622)
- [改善] setup --check / check-health のプロファイルの行を件数・先頭 3 個・他 N 個に畳み、全件は --json の names へ (#1623) (#2621)
- [ドキュメント] 11/01 昼の作業ログをまとめる (#2620)
- [改善] tako master / solo の起動の流れと host.rs の既定の断りを表示言語に従わせる (#2365) (#2617)
- [修正] daemon を起こしている途中に打った tako remote start / stop を断り、2 本目の daemon を起こさない (#2613) (#2616)
- [修正] layout.json の書き出しとペインログの Mutex 待ちを GUI のメインスレッドから外す (#2610) (#2614)
- [ドキュメント] 11/01 朝の作業ログをまとめる (#2615)
- [改善] check-health 一式と tako setup --check の文を表示言語に従わせる (#2365) (#2612)
- [修正] daemon を入れ替える途中の remote status が PID ファイルの無い待ち受けと読んで stop を案内しないようにする (#2608) (#2611)
- [改善] SHELL の名前が dash / ksh のときも PATH を sh と同じ ~/.profile へ書き、種別の分からないシェルの断りで手作業へ回さない (#2603) (#2609)
- [修正] tcsh / csh の利用者の明示コマンドのペインへ -l を渡さず、器の内側の 1 行も csh の引用で組む (#2597) (#2607)
- [改善] dispatch の注記と CLI の手元の断り・同じ出力の行を表示言語に従わせる (#2365) (#2606)
- [修正] setup の PATH 通しが bash -l の .profile / .bash_login を覆い隠す .bash_profile を作らず、undo で 0 バイトのファイルを残さないようにする (#2602) (#2605)
- [ドキュメント] 11/01 未明の作業ログをまとめる (#2604)
- [修正] isolated-gui.sh の待ちの tako CLI を起こした隔離 GUI へだけ繋ぎ、ヘルパの中の素の CLI を番犬で落とす (#2598) (#2601)
- [修正] SHELL の名前が sh のとき PATH を sh -l の読む ~/.profile へ書き、書いた後も setup の段が path に残らないようにする (#2592) (#2600)
- [修正] SSH ペインが ssh の失敗・切断後に戻るローカルのシェルにもシェル統合（OSC 7 / 133・履歴の向け直し）を載せる (#2594) (#2599)
- [改善] GUI の git パネル・動画・ファイルのクリップボード・Web ビューの親・更新の差し替えの断りを表示言語に従わせる (#2365) (#2596)
- [修正] tcsh / csh のログインシェルへ -l -c を渡さず、argv[0] の形で起こしてログインシェル経由のコマンド解決を通す (#2577) (#2593)
- [ドキュメント] 10/31 夜の作業ログをまとめる (#2595)
- [修正] stop_isolated_gui が GUI のペインのプロセスの終了まで待ってから返し、直後の rm -rf と競らないようにする (#2588) (#2591)
- [修正] SHELL 未設定のログインシェルを setup の既定へ揃え、handoff と check-health の tako_cli_link が未知のシェルで同じ断りへ誘導するのを止める (#2583) (#2590)
- [改善] tako config（設定共有）と CLI の手元の 3 か所の断りを表示言語に従わせる (#2365) (#2589)
- [修正] ペインの中から CLI で起こした remote daemon がそのペインの env を持ったまま常駐しないようにする (#2582) (#2585)
- [修正] 改行 + 字下げで折り返した URL / パスも cmd+クリック・ホバー・cmd+右クリック・tako links で 1 本のリンクにする (#2578) (#2586)
- [ドキュメント] 10/31 後半の作業ログをまとめる (#2587)
- [修正] control.json・IPC のトークン・usage の塩・shortcuts・受け取ったファイルを本人だけの ACL の境界へ寄せる (#2581) (#2584)
- [修正] 未知のシェルで welcome の次の一手と check-health の cli_in_path が同じ断りで止まる tako setup bootstrap path へ誘導するのを止める (#2576) (#2580)
- [改善] tmux のセッション操作・git show・edit type・初期化オプション・worker の解決・layout の config.yaml・remote agents の断りを表示言語に従わせる (#2365) (#2579)
- [修正] ペインの中から起こし直した GUI がそのペインの env を自分と子へ持ち込まないようにする (#2570) (#2574)
- [修正] remote のトークン・QR の置き場を Windows でも本人だけの ACL にする (#1632) (#2575)
- [修正] 未知のシェルで tako setup が同じ断りで止まる tako setup bootstrap path へ誘導する堂々巡りを止める (#2564) (#2571)
- [改善] 使用量・対応表・設定の移行と remote 系（会話の末尾・端末・スクロールバック・セットアップ）の断りを表示言語に従わせる (#2365) (#2573)
- [修正] 断った台帳の record / amend と projects / accounts の remove が置き場を書き戻すのを止める (#2569) (#2572)
- [修正] 自動命名の claude -p の mod の報告を受け継いだペインの報告として記録しない (#2559) (#2567)
- [修正] IPC のテストのソケットと設定の置き場の初期化子が TMPDIR 直下に消え残るのを止める (#2566) (#2568)
- [改善] orchestrator の委任台帳・非同期 run・手順書・引き継ぎの書き込み・supervisor と設定値の範囲・paste-guard の断りを表示言語に従わせる (#2365) (#2565)
- [修正] MCP 設定のテストと #944 の番犬の置き場が TMPDIR 直下に消え残るのを止める (#2561) (#2562)
- [修正] setup bootstrap の未知のシェルへの断りが案内する PATH の行を、足すディレクトリ（$HOME/…・重複なし）の一覧に改める (#2557) (#2563)
- [修正] LSP の e2e が偽サーバを止め終わる前に置き場を消し、TMPDIR に tako-2035-* / tako-2048-* が消え残るのを止める (#2555) (#2558)
- [改善] dispatch の op_err が載せる git の書き込み系と Web ビューの断りを中身ごと表示言語に従わせる (#2365) (#2556)
- [ドキュメント] 10/31 未明〜朝に着地した 9 本の作業ログと現在状態を反映 (#2560)
- [修正] setup bootstrap の PATH 通しで種別の分からない $SHELL を zsh と見なさない (#2550) (#2554)
- [修正] issue2035 の子プロセスが開発者のログインシェルの rc を経由して 1 回目の initialize の待ちを使い切るのを止める (#2551) (#2553)
- [改善] 構文の塗りの正規表現の前置きを 21 構文へ広げ、ビルド時に書き換え、構文ごとの損益分岐以下は元の正規表現で塗る (#1935) (#2552)
- [改善] bootstrap の install / path / undo-path の断りを中身ごと表示言語に従わせる (#2365) (#2549)
- [機能追加] tako のペインへ共有 jobserver を注入し、包まない cargo も全体の札の数で絞る (#1998) (#2548)
- [改善] dispatch の setup 系の断りを中身ごと表示言語に従わせる (#2365) (#2547)
- [修正] 読み直しを undo で戻した直後の自動保存が外部変更を上書きするのを止め、リモートの競合を帯と conflict に載せる (#1833) (#2546)
- [改善] remote daemon の稼働中、GUI の 2 秒ごとの状態の更新で tailscale を起こさない (#2539) (#2543)
- [改善] OS のシェル連携（ファイル操作 4 種）と蓋閉じ継続の解除・Battery の断りを中身ごと表示言語に従わせる (#2365) (#2545)
- [ドキュメント] 10/30 夜に着地した 6 本の作業ログと現在状態を反映 (#2544)
- [修正] tako queue の包みが install をまたいだ待ちの後に子を素の名前で起こし、PATH の空振りぶん exec 拒否を積むのを止める (#2538) (#2542)
- [改善] 更新の口と tako-core の文を GUI がそのまま返す断り・変更履歴の打ち切りを表示言語に従わせる (#2365) (#2541)
- [改善] remote daemon の停止・起動を誰が頼んだかを audit.log に残す (#2533) (#2540)
- [修正] Dock 起動の GUI が remote の状態の更新で PATH に無い素の tailscale を 2 秒ごとに起こし、差し替え後の拒否を積むのを止める (#2519) (#2536)
- [改善] 会話のカタログ・再開・端末ログと OS の設定・統合の操作の断りを表示言語に従わせる (#2365) (#2534)
- [修正] TAKO_ISOLATED=1 の CLI / daemon は置き場の指定が無ければ既定（本番）の置き場の発見ファイルを読まず日英で断る (#2531) (#2535)
- [ドキュメント] 10/30 夕方に着地した 5 本の作業ログと現在状態を反映 (#2532)
- [改善] GUI 側の口（ControlHost の実装）が組む断りを表示言語に従わせる (#2365) (#2530)
- [修正] テストが目印つきで env を書き換えて手で戻す残り 5 ファイルを run_alone! の子へ寄せる (#2525) (#2529)
- [修正] 検証スクリプトの tako CLI が発見ファイル経由で本番 GUI へ届く穴を塞ぎ、番犬で落とす (#2527) (#2528)
- [修正] issue1977 の旧腕の env を run_alone! の子に閉じ、#2400 の番犬が目印つきで手で戻す対を名指す (#2520) (#2526)
- [修正] install をまたいで旧版のまま動く remote daemon を実行ファイルの識別で見分け、GUI 起動時と tako remote start で入れ替える (#2518) (#2523)
- [修正] GUI が周期的に起こす git / tmux・lsof・sudo / pmset を PATH で引いた絶対パスで起こし、install の差し替え後に PATH の空振りごとの AppleSystemPolicy の拒否を積まないようにする (#2519) (#2522)
- [ドキュメント] 10/30 午後までに着地した 9 本の作業ログと現在状態を反映 (#2524)
- [改善] orchestrator の設定ファイル（projects / accounts / profiles）とエージェント名の検証の断りを表示言語に従わせる (#2365) (#2521)
- [修正] issue1977 / issue1956 の e2e も取得つきの manager を rc を読まない /bin/sh で起こし、番犬を 3 本の helper へ広げる (#2514) (#2517)
- [修正] PATH で見つけた tailscale の CLI を絶対パスで持ち、install をまたいだ remote daemon の serve 監視が PATH の空振りで AppleSystemPolicy の拒否を出し続けないようにする (#2513) (#2516)
- [改善] dispatch の本体に残っていた断り（LSP・検索・変更履歴・リモートフォルダ・カード・Code Runner・ファイルツリー・supervisor・ledger・セッション再起動ほか）を表示言語に従わせる (#2365) (#2515)
- [改善] context-budget の起動前 1 行を予算超過と作業ログの復活・重複で言い分け、CLI / MCP の応答にも同じ 1 行を載せる (#1715) (#2512)
- [修正] issue1944_lsp_fetch の取ってきたサーバを開発者のログインシェルを通さずに起こし、initialize の上限を本番の既定に揃える (#2509) (#2511)
- [改善] tako-cli のテストのビルドは呼び出し元ペインの env を読まず、--pane 省略が手元でだけ通る偽の緑を塞ぐ (#1716) (#2510)
- [改善] dispatch の個別の断り（選択肢ダイアログへの応答・orchestrator・設定の保存・Web・メニュー・値の検証）を表示言語に従わせる (#2365) (#2508)
- [修正] CHANGELOG の ## [Unreleased] が夜間リリースのたびに押し出されて増える件を直し、最上段の 1 つへ整理して番犬で固定する (#1593) (#2506)
- [ドキュメント] 10/30 に着地した 9 本の作業ログと現在状態を反映 (#2507)
- [改善] check-health / setup --check の外部の問い合わせを導入状況と重ね、約 10 秒 → 約 6 秒にする (#1622) (#2505)
- [修正] シェル方言テストの負の対照が bash の構文エラーをターミナルへ出していたのを取り込み、構文エラーで落ちたことまで確かめる (#1614) (#2503)
- [改善] 置き場が共有する書き出し（config_io）・remote daemon → app の接続・置き場の口の「データディレクトリを解決できない」を表示言語に従わせる (#2365) (#2504)
- [改善] CI 待ちの既定の秒数・分数を書いた md・コメント・--help を DEFAULT_TIMEOUT と ci.yml の job の上限に突き合わせる番犬を足す (#2501) (#2502)
- [修正] セルフテスト項目 108 / 110 の測り方も #1979 の上限の時計を空けてから流す (#2496) (#2500)
- [改善] GUI へ繋ぐ口と置き場（ゲート・チェックポイント・人がやること）の断りを表示言語に従わせる (#2365) (#2497)
- [修正] CI 待ちの既定の上限の記述を今の実値（6600 秒・macOS の job 90 分）へ直し、昇格の docs の PR で merge-pr.sh が 5（GitHub API に届かない）のときは CI の赤と分けて案内する (#2498) (#2499)
- [修正] wait-pr-checks.sh が gh の一時的な接続エラーで CI 全緑でも 3 になる件を、接続エラーだけやり直し、届かないままなら到達性の 5 で抜ける形で直す (#1704) (#2495)
- [修正] 隔離セルフテストの項目 107 が #1979 の上限の時計を巻き戻さず間欠的に落ちる件を直す (#2490) (#2493)
- [ドキュメント] 10/29〜10/30 に着地した 8 本の作業ログと現在状態を反映 (#2494)
- [改善] MCP と CLI の前段の断りを表示言語に従わせる (#2365) (#2492)
- [修正] layout.json で表のペインどうしが同じ器の名前を持つと復元で片方のペインが閉じる件を、先のペインが器を持ち 2 本目以降は新しい器で起こす形で直す (#2486) (#2489)
- [修正] セルフテストが FAILED で抜けても成功の出口と同じ後片付けを通し、器のサーバー・ソケット・設定置き場を残さない (#2388) (#2488)
- [改善] action で操作を選ぶツールの断り（不明な action・値・操作に要る引数）と設定の保存・置き場・テーマの断りを表示言語に従わせる (#2365) (#2487)
- [リファクタ] tako-app のペイン spawn を backend の入口経由へ寄せ、PsmuxBackend::wrap_spawn に本番の呼び出し元を作る (#885) (#2485)
- [修正] 突然死の復旧案内を tako orchestrator resume <worker_id> にし、spawn と同じ起動（--settings・許可モード・env・role）で戻す (#2470) (#2482)
- [修正] 子の走査が 1 瞬間だけ居た子を拾うと最大 60 秒 busy が残り、隔離セルフテストの項目 694(e) が間欠的に落ちる件を、busy の集合が変わった回の確かめ直しで直す (#2477) (#2483)
- [修正] test_write_isolation の shell_probe を尽きたら落ちる状態待ちへ寄せ、実行は出力にだけ出るマーカーで判定する (#2479) (#2481)
- [ドキュメント] 10/28〜10/29 に着地した 15 本の作業ログと現在状態を反映 (#2480)
- [修正] dispatch.rs の実 PTY テスト 3 本の fixture を開発者のログインシェルから直接起動へ寄せ、番犬で素の既定を落とす (#2415) (#2474)
- [修正] 隔離セルフテストが本物の tako setup と worker の claude を走らせ、本物のアカウントの使用量を拾って項目 111 が落ちる件を直す (#2446) (#2475)
- [修正] 再起動をまたいで復元した worker（GUI の claude --resume / codex resume）を spawn と同じ関数で組み、--permission-mode auto・--remote-control・プロファイルの args と env・model / effort が落ちないようにする (#2473) (#2476)
- [修正] Windows で probe の打ち切り・tako queue の取り消し・AI 命名の上限・セッション再起動の kill が孫まで止まるよう、#2454 の Job の境界で回収する (#2462) (#2472)
- [修正] 再起動をまたいで復元した worker（codex resume / GUI の claude --resume）にも spawn と同じ MCP の絞り込みと tako の MCP の一時注入を載せる (#2447) (#2471)
- [修正] 時間の番犬の実時間の名前を関数の中に閉じ、#2413 の復元の時差のテストを止めた時計で測る (#2424) (#2469)
- [修正] 起動から PID ファイルを書くまでが 5 秒を超えた remote daemon を tako remote stop が本物と認めず、state を消して取り残す件を直す (#2466) (#2468)
- [修正] Windows でペイン・言語サーバを止めたとき孫まで止まるよう、子孫を Job Object で回収する (#2454) (#2461)
- [修正] ipc の残骸のテストを listen しないソケットで作り、並走するテストの子が fd を握っても Live と読まないようにする (#2458) (#2467)
- [修正] Windows の WebView2 のユーザーデータを %LOCALAPPDATA%\tako\WebView2 へ移し、ランタイムが無い・古い PC で生成の失敗を案内する (#2431) (#2464)
- [修正] テストが打ち切った子の孫（sleep 600）を親を失った形で残さず、一巡の番犬で数える (#2448) (#2465)
- [修正] PID ファイルが消えた remote daemon を tako remote stop で止められるようにする (#2455) (#2463)
- [機能追加] 初回起動で副作用の小さい setup の段を自動で走らせ、残り作業のあいだ「次にやること」をバナーに出し続ける（導入とログインはボタン 1 つの同意） (#1510) (#2460)
- [修正] 復元の直後に全ペインが PTY 死亡しても終了せず、器を使わないシェルのタブで起動を続ける（連続したら次の起動は復元を見送る） (#641) (#2453)
- [改善] wry を 0.57.1 へ上げる (#2445) (#2451)
- [ドキュメント] 10/27〜10/28 の着地 13 本を作業ログへまとめ、現在の状態を更新する (#2459)
- [修正] Windows の出力の `\` の形のパス（C:\… / UNC / src\main.rs:10:5）をリンクの候補にする (#2435) (#2456)
- [改善] Windows のシェル統合を $PROFILE に書かず、tako のペインの PowerShell の起動引数で読ませる (#2432) (#2457)
- [修正] Windows のアプリ内更新をインストーラーの検査と無言の実行・起動し直しで行う (#2434) (#2443)
- [改善] CI の macOS ジョブの上限を 60 分から 90 分へ上げる (#2450)
- [修正] Windows のプロセス停止を実装し、remote の停止が止められないときに stopped: true を返さないようにする (#1599) (#2449)
- [修正] 起動待ちから起こした run の run_status が launch_waiting のまま残る件と、復元の e2e が master の役割を付けられていなかった件を直す (#2426) (#2438)
- [修正] 「Finder で表示」を tako 自身から NSWorkspace で Finder を前面へ出す 1 実装にし、全入口を dispatch へ寄せる (#2247) (#2441)
- [修正] Windows で Web ビューを開いても tako が落ちないようにする（生成を App の借用の外で 1 本ずつ・ipc を付けない・生成中に落ちた Web ビューを保留） (#724) (#2444)
- [機能追加] codex の worker も tako の MCP とプロジェクトで足した MCP だけで起動する (#2418) (#2437)
- [修正] Windows の新しいペインでレジストリの PATH を読み直し、setup の「次の 1 手」が新しいタブで通るようにする (#2428) (#2440)
- [修正] ネスト tmux 越しのホイールの e2e を器のペイン側の要求で待ち、遡るまで打ち直す (#2406) (#2439)
- [修正] issue2367 の旧挙動の腕の理由を stderr から採り、attach クライアントの終了と fd の空きを状態待ちにする (#2411) (#2442)
- [修正] mod の報告のテストが同じ TAKO_DATA_DIR の前の回の ui.json を読んで落ちる件を、ホストごとの使い捨て dir へ移して直す (#2416) (#2436)
- [ドキュメント] 10/25〜10/26 の着地 12 本と 10/25 夜の停止の調査を作業ログへまとめる (#2427)
- [改善] tako mod の状態・on/off・帯の応答と CLI の表示・置き場が決まらない断りを表示言語に従わせる (#2365) (#2423)
- [機能追加] メモリが逼迫しているあいだ agent の起動（spawn / run / 復元）を待たせ、復元を master から 1 本ずつ時差にする (#2413) (#2421)
- [機能追加] worker を tako の MCP だけで起動し、要る MCP をプロジェクト単位で足せるようにする (#2412) (#2422)
- [改善] tako mod ui の成功の応答の枠・CLI の表示・引数と置き場と排他の断りを表示言語に従わせる (#2365) (#2417)
- [修正] 器を起こす検証スクリプトが tmux のソケットファイルを残す件を 1 実装 tmux_socket_kill へ寄せて直す (#2399) (#2408)
- [改善] docs: 共用の consent.js を async で読み、最初の描画を止めない (#2419) (#2420)
- [修正] respond の実 PTY テストの fixture をログインシェル経由から直接起こす形へ・失敗文の値を見出しの 1 行へ (#1308) (#2410)
- [修正] テストがプロセスの env を書き換えて並走する他のテストへ漏らす件を、その 1 本だけの子で書く形へ直し番犬を足す (#2400) (#2409)
- [修正] usage::index の claude 系テストの応答の時刻を実時間の 2 日前の正午から作り、2027-11-01 以降に月の掃除で集約が消えて落ちる時限を外す (#2402) (#2405)
- [改善] ファイルの移動・コピーの断りを理由ごと表示言語に従わせる (#2365) (#2404)
- [改善] 全文を 1 つの書き換えで返す整形を行ごとの置き換えへ割り、undo の履歴を行ごとの差だけにする (#1899) (#2401)
- [修正] usage の索引のテストが A/B の env をプロセス全体に立て、並走する codex の区間按分のテストの走査まで旧挙動にしていた (#2395) (#2398)
- [ドキュメント] 10/24〜10/25 の着地 11 本を作業ログへまとめる (#2403)
- [改善] tako mod ui の断り（UiError 一式）を表示言語に従わせる (#2365) (#2394)
- [修正] 走らせた人の env（TAKO_ISOLATED / TAKO_DATA_DIR 等）で結果が変わるテスト 6 本を、env を組んだ子プロセスで見る形へ (#2391) (#2397)
- [修正] 実 tmux のテストが器を落とした後にソケットファイルを残す件を、失敗の経路も含めて消す形へ直す (#2393) (#2396)
- [改善] 保存の断りに添える案内と dispatch のプレビュー・編集・ファイル操作・ペイン / タブ操作の断りを表示言語に従わせる (#2365) (#2390)
- [改善] 端末の問い合わせ（OSC 10/11/12/4・CSI ? 996 n・CSI 14 t）に答え、器越しもテーマの切り替えに追従させる (#2350) (#2382)
- [修正] LSP の古い版の片付けのテストが、刈り取った偽サーバを drop してから pid を印に使い、再利用された pid を生きた tako と読む (#2387) (#2389)
- [修正] 蓋閉じ継続の生死の実プロセスのテストが、看取った子のハンドルを閉じた後に再利用された pid を読んで落ちる (#2284) (#2385)
- [修正] 番犬の bash 3.2 の写しの字句が "${ … }" の中の '…' / $'…' を 3.2 と同じに引用符として読むようにする (#2378) (#2386)
- [修正] セルフテスト項目 154 / 155 の漏れの判定が器越しのペインで画面の外へ流れた漏れを見落としていたので、器の履歴まで読む (#2371) (#2377)
- [改善] tako-core のエラー型（編集・ターミナル・Code Runner・コマンドカード・器・LSP の答えの読み）を表示言語に従わせる (#2365) (#2383)
- [修正] LSP の取得のテスト 2 本の「オフラインの配布元」を、listener を drop した番号ではなく繋いだソケットの手元側の番号にする (#2373) (#2381)
- [ドキュメント] 作業ログに 10/24 の 5 件（#2369 / #2367 / #2352 / #2365 の 1 本目 / #2361）を足し、現在状態を更新 (#2384)
- [修正] Windows の IPC の accept ループがパイプのインスタンスを作れないと止まる件を、間を置いて作り直す形へ直す (#2361) (#2380)
- [改善] dispatch と前段（CLI / MCP）が組む理由の文と orchestrator layout の値の断りを表示言語に従わせる (#2365) (#2379)
- [修正] 番犬の bash 3.2 の写しが語の中の行継続（\ + 改行）を 3.2 と同じ文脈で取り除いてから読むようにする (#2352) (#2375)
- [修正] 器の tmux サーバーへ引き上げた fd 上限を渡し、器のペインのシェルには起動時の値を戻す (#2367) (#2376)
- [修正] net_stop の到達確認のテストの閉じたポートを、listener を drop した番号ではなく繋いだソケットの手元側の番号にする (#2369) (#2374)
- [ドキュメント] 作業ログに 10/23 夜〜10/24 朝の 11 件（#2344 / #2304 / #1837 / #1762 / #2002 / #2358 / #1902 / #2359 / #2357 / #2360 / #2355）を足し、現在状態を更新 (#2372)
- [修正] セルフテスト項目 154 の E4 がループの ^C の取りこぼしを入力欄の不具合と読み違えていたので、ループをサブシェルで包み止まったことを状態で待つ (#2355) (#2370)
- [修正] 起動時の IPC ソケットの生存確認が一時的な refused で生きた受け口を残骸と読んで奪わないようにし、奪わなかった 2 つ目はセカンダリで起動する (#2360) (#2368)
- [修正] 器の死の書き出しのテストを、器が消えたと確かめてから 1 回だけ読む形にする (#2357) (#2366)
- [修正] GUI の fd 上限を起動時に引き上げ、ペインのシェルには起動時の値を戻し、check-health に使用数と上限・枯渇が近いときの warning を出す (#2359) (#2364)
- [改善] background の完了を回数の窓で待つ visual-test / セルフテストの待ちを状態待ちへ寄せ、回数の窓を名指しする番犬を置く (#1902) (#2363)
- [改善] tako-core の PaneTreeError / WorkspaceError とペイン未指定の断りを表示言語に従わせる (#2358) (#2362)
- [修正] IPC の受け口がソケットのパスから切り離されたら GUI が自分で張り直し、届かない check-health が「GUI は動いているのに受け口が応答しない」を分けて次の一手を出す (#2002) (#2356)
- [改善] dispatch の断りの前置きを表示言語に従わせ、英語表示で日英が混ざらないようにする (#1762) (#2354)
- [修正] Web ビューの親を採った窓が閉じたら採り直して wry の unwrap で落ちないようにし、巨大ファイル後の復帰を伸びる上限で待つ (#1837) (#2353)
- [修正] #1924 の番犬の bash 3.2 波括弧の写しに $'…' の構文解析時の置き換えと実行時の読み直しを入れる (#2304) (#2351)
- [修正] 不可視ペインの CursorBlinkingChange も描き直しの合図として省き、セルフテスト項目 113 の判定を 3 本に割る (#2344) (#2349)
- [ドキュメント] 作業ログに 10/23 夜の 6 件（#2322 / #2324 / #2013 / #2340 / #2343 / #2341）を足し、現在状態を更新 (#2348)
- [改善] 表示メニューの「パネル」に tasks / usage のビューを足し、ビューの値とメニュー・パレットの対応を番犬に載せる (#2341) (#2347)
- [修正] 狭いペインで折れた確定キーの案内を文の形で繋いで読み、24 桁の背の高い AskUserQuestion を検知する (#2343) (#2346)
- [改善] コマンドパレットに検索だけに効く別名を持たせ、表記を揃える前の旧表記でも引けるようにする (#2340) (#2345)
- [修正] セルフテスト項目 93 (c)（#694 の判定表）を固定 4 秒窓から状態待ちへ寄せ、番犬を足す (#2013) (#2342)
- [修正] 狭いペインの全角ラベルの折り返しを画面の証拠で繋ぎ、決まらなければ申告する（行幅ちょうどの語の続き・全角の結合の空白） (#2324) (#2339)
- [改善] コマンドパレットの表示モード・新規タブの項目をメニューの表記に揃え、全固定コマンドを番犬の表に載せる (#2322) (#2337)
- [ドキュメント] 作業ログに 10/23 の 4 件（#2331 / #2203 / #2329 / #2330）を足し、現在状態を更新 (#2338)
- [修正] 引き継ぎで master が互いを閉じ合いタブから master が消えるのを防ぐ (#2330) (#2334)
- [改善] リポジトリの .ps1 を 5.1 で「BOM で読める」か「#Requires で理由を出して止まる」かへ揃え、番犬と CI の 5.1 の段で見張る (#2329) (#2335)
- [機能追加] usage 分析 S4: 右パネルの usage ビュー（プロジェクト → Issue → 会話）とステータスバーの 5h / 7d からの導線 (#2203) (#2336)
- [修正] tako theme の色の書き込み（set-color / reset-color / reset-colors）が知らない --target をいまのテーマの表へ落としていたのを、colors と同じ解決で断る (#2331) (#2333)

## [0.8.39] - 2026-10-21

Nightly patch release (automated). Changes since v0.8.38:
夜間パッチリリース（自動）。v0.8.38 以降の変更:

- [ドキュメント] 作業ログに 10/18〜10/20 の 4 件（#2305 / #2321 / #2320 / #1816）を足し、現在状態を更新 (#2332)
- [改善] tailscale の検出の続き: 在るが動かない CLI を全経路で言い分け、setup は検出を使い回し、ログインシェルの PATH も見る (#1816) (#2323)
- [修正] 狭いペインの AskUserQuestion で段落の切れ目が並びに無いとき説明がラベルへ混ざるのを、自由入力の選択肢を手がかりに申告へ倒す (#2320) (#2327)
- [修正] tako theme colors --target が無視され常にいまのテーマを返していたのを、指定のテーマの色・出どころ・warnings を返すようにする (#2321) (#2328)

## [0.8.38] - 2026-10-19

Nightly patch release (automated). Changes since v0.8.37:
夜間パッチリリース（自動）。v0.8.37 以降の変更:

- [リファクタ] verify-assets.ps1 の同梱ライセンス表の写しをなくし license-bundle.txt を読む (#2305) (#2325)
- [ドキュメント] 作業ログに 10/18 昼の 7 件（#1842 / #1931+#2301 / #2313 / #2312 / #2302 / #1830 / #2306）を足し、現在状態を更新 (#2326)
- [改善] 変数を使う rm を ${var:?} の形にし、空だと広い場所を指す rm を名指す番犬を足す (#2306) (#2318)
- [改善] tako theme colors が読めない色を ignored で返し、パレットのテーマ・表示言語をメニューの表記に揃える (#1830) (#2319)
- [修正] 狭いペインの選択肢ダイアログでラベルと説明の境目を表示幅で読み、読めない選択肢は label_truncated にする (#2302) (#2317)
- [修正] LSP e2e のアイドルの検査は didOpen への診断が届いてから基準を取る (#2312) (#2316)
- [修正] measure-unfocused-redraw-1979.sh が面の眠りを status の終了コードではなく 1 行目の文言で読む (#2313) (#2315)
- [修正] 番犬の bash 3.2 波括弧展開の写しを braces.c に合わせ、実の /bin/bash と突き合わせる常設テストを足す (#1931 / #2301) (#2309)
- [修正] ファイルの移動を OS の上書きしない rename で行い、移したフォルダの最近使った項目を移動先へ付け替える (#1842) (#2311)
- [ドキュメント] 作業ログに 10/18 朝の 7 件（#1805 / #2286 / #1847 / #1851 / #1850 / #1817 / #2299）を足し、現在状態を更新 (#2314)
- [修正] Code Runner の宣言 tako:cwd を二重引用符で囲むと両 OS で相対パスになっていたのを直す (#2299) (#2310)
- [修正] virtual-display.sh の ensure が器に作らせる・繋がせる名前を tako-vd に限り、bounds / status / move-window も物理画面を断る (#1817) (#2308)
- [改善] release.sh --check-assets で公開済み Release の zip にライセンス 3 本が入りタグのファイルと一致するかを確かめる (#1850) (#2303)
- [改善] THIRD-PARTY-LICENSES.md の再生成漏れを CI で検出する (#1851) (#2300)
- [修正] 狭いペインで ENOTFOUND の停止を api_error と読み、背の高い AskUserQuestion を status / read_pane / respond が見つける (#1847) (#2298)
- [修正] Code Runner の変数展開以外の引用 3 経路（tako:shell の外側・プロジェクト既定・宣言の tako:cwd）を実行ペインの方言の 1 実装へ寄せる (#2286) (#2297)
- [修正] CLI の経路で走るライブラリ側の出力もパイプの切断で panic させず、mcp serve はクライアントの切断で静かに 0 で終える (#1805) (#2296)
- [ドキュメント] 作業ログに 10/18 明け方の 3 件（#1668 / #1638 / #2292）を足し、現在状態を更新 (#2295)

## [0.8.37] - 2026-10-18

Nightly patch release (automated). Changes since v0.8.36:
夜間パッチリリース（自動）。v0.8.36 以降の変更:

- [修正] 新品の HOME の 1 回目の tako setup で tako mod が入らず、2 回目に入っても「変更なし」と出ていたのを直す (#2292) (#2294)
- [修正] worker の宣言したモデルと実際に使われたモデルを分けて持ち、食い違いを知らせ、ledger を実際のモデルで集計する (#1638) (#2291)
- [修正] Code Runner の変数展開を実行ペインのシェルの方言で引用し、Windows（PowerShell）で空白・引用符入りのファイル名が壊れないようにする (#1668) (#2289)
- [ドキュメント] 作業ログに 10/18 未明の 6 件（#2279 / #1643 / #1621 / #1705 / #2284 / #2285）を足し、現在状態を更新 (#2293)
- [修正] setup の検証スクリプトのスタブが claude --version を対話起動と数えて落ちていたのを直し、CI に載せる (#2285) (#2290)
- [修正] 蓋閉じ継続の所有者の確認が終わったプロセスの起動時刻を生存の証拠にし、看取った pid を Alive と読む (#2284) (#2288)
- [修正] 自動命名の claude 呼び出しで非ゼロ終了を終了コードだけで判定し、stdout の閉じを待って再試行を取りこぼさないようにする (#1705) (#2287)
- [修正] tako setup の --answers でスリープ防止の段が 2 度出ていたのを、依存チェック段の 1 度にする (#1621) (#2281)
- [修正] 隔離 GUI の入口が毎回今の木から呼び手の求める feature で建て、visual-test 付きを上書きせず古いバイナリで走らない (#1643) (#2283)
- [修正] test-queue-1992 の ⑪ が過去の記録の見込みで待たずに通る・⑫ が受付の競走で BA になるのを直す (#2279) (#2282)
- [ドキュメント] 作業ログに 10/17 夜〜10/18 の 4 件（#1633 / #1701・#1674 / #2272 / #2275）を足し、現在状態を更新 (#2280)
- [修正] Windows の生存確認が終わったのにハンドルが残るプロセスを「居る」と読み、tako queue の枠が返らない (#2275) (#2277)
- [修正] pipefail の下の判定に効く X | grep -q と X | head をパイプ無しへ寄せ、番犬を広げる (#2272) (#2278)
- [修正] CLI / MCP の検索で飛んだあと選択の写しをヒットへ揃え、全置換のあとのカーソルを最後の置換の末尾へ置く (#1701 #1674) (#2276)
- [修正] pipefail の下の echo / printf | grep -q をパイプ無しの形へ寄せ、番犬で落とす (#1633) (#2273)
- [ドキュメント] 作業ログに 10/17 夜の 4 件（#1532・#1533 / #2264 / #1710 / #1666）を足し、現在状態を更新 (#2274)
- [修正] テストの一時ディレクトリを固定名から一意な置き場へ寄せ、並行する cargo test 同士の消し合いを止める (#1666) (#2271)
- [修正] 利用上限の自動復帰が前日の告知をいまから解き直さず、告知を最初に見た時刻から解除時刻を解く (#1710) (#2270)
- [改善] リリースする役の夜間は共有ツリーの main を毎晩 origin/main へ fast-forward で追従させ、誰も pull しない常駐機にも夜間・検査の手順の修正が届くようにする (#2264) (#2268)
- [修正] ログインシェルへの問い合わせを上限つきの 1 実装へ寄せ、打ち切りを「確認できない」として呼び手まで運ぶ (#1532 #1533) (#2266)
- [ドキュメント] 作業ログに 10/17 夕方の 6 件（#2255 / #2254 / #2256 / #2252 / #2248 / #2262）を足し、現在状態を更新 (#2267)
- [修正] 夜間が戻した共有ツリーの main を origin/main へ fast-forward で追従させ、旧版と新版の夜間が 1 日おきに入れ替わらないようにする (#2262) (#2265)
- [修正] RUST_TEST_THREADS=1 で落ちる子プロセスの目印の読み方と、共有 workers.yaml を丸ごと比べる registry のテストを直す (#2248) (#2263)
- [改善] 夜間リリースに「検査だけ」の役を足し、2 台構成でリリースしない PC は mod の検査と footprint の見張りだけを回す (#2252) (#2261)
- [修正] 壊れた default.yaml で worker の spawn・解消エージェント・adopt・guide・自動復帰の既定が黙って既定へ落ちないようにする (#2256) (#2260)
- [修正] tako queue: ピークを過ぎた実行中の予約を返し、見込みを過去の記録から引く・諦めた件に押さえていた処理と量を出す (#2254) (#2258)
- [修正] check-health の認証確認を上限つき（既定 10 秒・3 系統を並べて）にし、打ち切った系統は「認証: 不明（N 秒で応答なし）」と出す (#2255) (#2259)
- [ドキュメント] 作業ログに 10/17 午後の 7 件（#1905 / #1970 / #2239 / #2243 / #2238 / #2233 / #1891）を足し、現在状態を更新 (#2257)
- [改善] check-health に tako mod の項目を出し、報告の無い claude の理由を 1 つに決める (#1891) (#2250)
- [修正] 壊れた default.yaml で引き継ぎの後任・tako solo・表示の経路が黙って既定へ落ちないようにし、スマホの起動結果に警告を出す (#2233) (#2249)
- [修正] UTF-8 でない settings.json / run-configs.json / ui.json もバイトのまま番号付きの退避へ移してから既定値で書き直す (#2238) (#2253)
- [改善] tako queue の先頭が target dir 待ちの間、別の target dir の後ろの処理を空き枠へ先に入れる (#2243) (#2251)
- [改善] 共有のテスト用レジストリへ積むペイン番号と layout の決め打ちタブ ID を採番器から取り、番犬に tabs / active_tab を足す (#2239) (#2245)
- [改善] 隔離 GUI の既定で本番の env を落とし・自動リネームを止め・claude の設定 dir を本物へ向けない (#1970) (#2242)
- [ドキュメント] 作業ログに 10/17 昼の 6 件（#2227 / #2204 / #2231 / #1868 / #1933・#1969 / #2230）を足し、現在状態を更新 (#2244)
- [改善] MCP カタログ: 折り返しの和英の詰まりと enum の説明漏れを番犬に・説明文 72 本を圧縮して約 10 KB の空き (#1905) (#2241)
- [修正] 設定・データファイルを読めない理由を serde の素の文言から「種類 + 行・列」へ揃え、persist.log に値を載せない (#2230) (#2237)
- [修正] 夜間の mod の検査の取り出しをファイル経由にして間欠的な「取り出せない」を止め、記録が使えないときも結果の行と通知の本文を出す (#1933, #1969) (#2240)
- [改善] テストの「存在しない ID」の決め打ちを採番器から取る形へ寄せ、番犬で縛る (#1868) (#2236)
- [修正] UTF-8 でない recent.json / shortcuts.json をバイトのまま番号付きの退避へ移してから既定値で書き直す (#2231) (#2235)
- [機能追加] usage 分析 S5: codex の rollout の使用量と利用制限の観測を取り込み、過去の窓まで % を按分する (#2204) (#2234)
- [修正] 壊れた default.yaml で tako master を黙って組み込み既定で立てず、-<key> は #1825 の理由と直し方で止める (#2227) (#2229)
- [ドキュメント] 作業ログに 10/17 朝の 5 件（#2202 / #1829 / #1825 / #2222 / #1824）を足し、現在状態を更新 (#2232)
- [修正] recent / shortcuts の破損を persist.log へ残し、layout の .corrupt rename を番号付きの退避へ寄せる (#1824) (#2226)
- [修正] 作りたての偽の実行ファイルを短い上限で待つテストを洗い出し、空打ちの共通の補助へ通す (#2222) (#2225)
- [修正] 壊れた default.yaml を継承元にせず、専用プロファイルを作らずに warnings / persist.log で知らせる (#1825) (#2224)
- [修正] CLI の JSON のキーの並びを単独ビルドと配布形で揃える（serde_json の preserve_order をワークスペースの依存で全メンバーへ） (#1829) (#2220)
- [機能追加] usage 分析 S3: 利用制限の % を観測の増分の区間按分で段へ配り、5h / 7d の % 列・tako の外・推定を出す (#2202) (#2221)
- [ドキュメント] 作業ログに 10/16 夜〜10/17 朝の 7 件（#1790 ×2 / #2209 / #2201 / #2213 / #1838 / #2217）を足し、現在状態を更新 (#2223)
- [リファクタ] git のフィードバックの文字数の切り詰めを truncate_chars へ寄せる (#2217) (#2219)
- [修正] setup の打ち切りテストの偽の子を作った時点で空打ちし、初回 exec の検査の列が 30 秒の上限を食って probe_timeouts が空になる間欠を止める (#1838) (#2218)

## [0.8.36] - 2026-10-17

Nightly patch release (automated). Changes since v0.8.35:
夜間パッチリリース（自動）。v0.8.35 以降の変更:

- [リファクタ] パスの末尾省略・理由文・プロンプト冒頭の切り詰めを truncate_chars へ寄せる (#1790) (#2215)
- [修正] #2161 の番犬が macOS の half-close の起こしの取りこぼしで 120 秒落ちるのを、FIN 待ちを区切って往復をやり直す形で救う (#2213) (#2216)
- [機能追加] usage 分析 S2: 会話記録の使用量の索引と tako usage --by / --window（トークン 5 成分・API 換算・会話数）(#2201) (#2214)
- [修正] ipc の fd 数えテストが macOS の half-close の起こしの取りこぼしでサーバーと待ち合い 120 秒で落ちるのを、完全に閉じて起こす形で救う (#2209) (#2212)
- [改善] 製品ファイルの理由の無い範囲添字を仕分け、番犬を製品ファイル全体へ広げる (#1790) (#2210)
- [ドキュメント] 作業ログに 10/16 夜の 10 件（#2181 / #2003 / #2182 / #2185 / #1938 / #2192 S0 / #2196 / #2193 / #2199 / #2200）を足し、現在状態を更新 (#2211)
- [機能追加] usage 分析 S1: 利用制限の観測（5h / 7d）とログインの鍵を残し、tako usage / tako_sessions action=usage で要約する (#2200) (#2208)
- [修正] 委任台帳の issue とカタログ・レジストリの issues の先頭を、ラベルに書いた主の Issue にする (#2199) (#2207)
- [修正] libproc と ps の照合テストを、ps の表記し直しと採取の時刻差に左右されない比べ方へ直す (#2193) (#2198)
- [修正] scroll_mirror のホイール直接注入 e2e を器のペイン側のアンカーで待ち、届いた列を個数まで比べる (#2196) (#2197)
- [修正] ツリーの入力欄を Esc / 確定で閉じたら右クリックで立った行の選択も畳み、閉じた直後の Enter をターミナルへ届ける（セルフテスト項目 154 が完走しない真因） (#1938) (#2194)
- [ドキュメント] usage 分析の設計書（S0: データ源の実測・推定方法・帰属の鍵・口・持ち方・スライス） (#2192) (#2195)
- [修正] issue2151_git_bin_oncelock の結合テストが初回 exec の検査の列で pid を書く前に打ち切られても落ちないようにする (#2185) (#2191)
- [修正] WIP: 返答の配送で master を起こす組み立てを UI スレッドの外へ出す (#2182) (#2190)
- [修正] ネット復帰の自動再開が、低いペインで締めの行より上へ押し出された接続エラーの停止を拾う (#2181) (#2187)
- [ドキュメント] concept.md の Non-goals から LSP 統合を外し、コードエディタの今の位置づけと方針変更の時期・理由を書く (#2003) (#2189)
- [ドキュメント] 作業ログに 10/16 夕方の 7 件（#2174 / #1858 / #2042 / #2035 / #2180 / #2036 / #2043）を足し、現在状態を更新 (#2188)
- [修正] 番犬の固定バイト幅の切り出しを文字境界に安全な共通の補助へ寄せ、直書きを番犬で縛る (#2043) (#2186)
- [修正] tako panel --help の --view が候補値の一覧と食い違わないよう生成し、md の候補一覧も番犬で縛る (#2036) (#2184)
- [修正] bin_resolve の「戻らないログインシェル…」の間欠的な落ちを止める（pid の確認を締め切りの判定から分け、偽の実行ファイルを空打ちして初回 exec の検査を締め切りの外へ） (#2180) (#2183)
- [改善] rust-analyzer へ cargo.targetDir を既定で渡し、利用者の cargo build と target のロックを取り合わない (#2035) (#2177)
- [改善] 番犬 issue1984 が UI スレッドの入口から呼び出しを辿り、別名の関数で包んだ子プロセスの口も名指しする (#2042) (#2179)
- [修正] recover --apply がバックアップより後のタブを合流させ、復元時に器の無い master / worker のペインを刈り込む (#1858) (#2178)
- [修正] test-lsp-1678.sh の ③ で servers の cached の値を比べず、呼んだ順で落ちないようにする (#2174) (#2176)
- [ドキュメント] 10/16 日中に着地した 13 件の作業ログと現在状態を更新する (#2175)
- [修正] 隔離 GUI では言語サーバを自動で起こさず・取らない (#2048) (#2173)
- [修正] CLI の IPC で上限の入れ直しが EINVAL のとき、届いている応答を待たない読みで読む (#2169) (#2172)
- [修正] git_bin() / tmux_bin() の初回の解決に締め切りを置き、戻らないログインシェルで最初の git 操作と待つ他のスレッドが止まらないようにする (#2151) (#2171)
- [機能追加] tako mod が会話の行に描いたコマンドカードをクリック 1 回で実行できるようにする (#2159) (#2166)
- [修正] file_history の A/B テストのコミットを過去の固定時刻にし、秒の境目で落ちないようにする (#2164) (#2170)
- [修正] md の表の `|` の崩れを番犬で縛り、visual-test の fail() の経路でも節の一時ファイルを消す (#2051) (#2154)
- [修正] ipc の fd 数えテストで読み取りの上限を書き側を閉じる前に入れ、サーバーが先に閉じた回の EINVAL で落ちないようにする (#2161) (#2168)
- [修正] issue1909 の e2e で $/cancelRequest がサーバへ届くのを待ってから数える (#2163) (#2167)
- [機能追加] Code Runner の実行先（同じペイン / 新しいペイン）を実行設定として覚える (#1734) (#2162)
- [修正] ネット復帰の再開が、締めの後に通知行が挟まった停止と、送った停止と同じ形の次の停止を取りこぼさない (#2157) (#2165)
- [修正] 最下部ではドラッグ選択のオートスクロールで選択の端を行末へ寄せない (#2153) (#2158)
- [修正] プレビューの変更履歴の行の diff の展開を UI スレッドから外し、変更履歴と同じ上限で待つ (#2150) (#2160)
- [改善] ファイルツリーで .env.local / .env.production 等を .env と同じ設定アイコンにする (#2152) (#2156)
- [ドキュメント] 10/16 朝に着地した 5 件の作業ログと現在状態を更新する (#2155)
- [修正] 送れる履歴が無いときはドラッグ選択のオートスクロールで選択の端を動かさない (#2025) (#2147)
- [機能追加] .ino の基板とポートをドロップダウン・tako run-config・MCP から選べるようにする (#1952) (#2144)
- [修正] プレビューの変更履歴を開く切替の git を UI スレッドから外し、上限つきで待つ (#2014) (#2148)
- [修正] ファイルツリーで拡張子の無い dotfile（.npmrc 等）を設定アイコンにする (#2015) (#2149)
- [修正] CI 待ちの上限を 4800 秒へ伸ばし、上限に達したら最後にもう一度見て結論を出す (#2047) (#2145)
- [ドキュメント] 10/16 朝に着地した PR の作業ログをまとめて追記し、activeContext を更新する（#2133・#2136・#1733・#1735・#1955・#1981） (#2146)
- [機能追加] local-rules の常時部が取り分を超えたら区切りを上げる案を tako migrate に出し、明示の run でだけ動かす (#1981) (#2143)
- [機能追加] 実行環境の表に Node（nvm / fnm / node_modules/.bin）と Rust（rust-toolchain）の行を足す (#1735) (#2139)
- [ドキュメント] Finder の候補を動的 UTI の形式へ広げない決定と Windows の「プログラムから開く」未登録を申告する (#1955) (#2142)
- [機能追加] 実行ボタン横のドロップダウンで実行環境・引数・環境変数等を見て変えられるようにする (#1733) (#2141)
- [修正] IpcServer の drop で受け口を閉じ、fd 漏れテストを理由にしたコメントを実態へ直す (#2136) (#2140)

## [0.8.35] - 2026-10-16

Nightly patch release (automated). Changes since v0.8.34:
夜間パッチリリース（自動）。v0.8.34 以降の変更:

- [修正] master の引き継ぎの後に spawn した worker が master の領域を割らないようにする (#2133) (#2137)
- [ドキュメント] 10/16 未明に着地した PR の作業ログをまとめて追記し、activeContext を現在の状態へ書き直す（#1731・#2113・#2127・#2129・#1732・#1954） (#2138)
- [機能追加] two-face に無い PowerShell の構文を足す（.ps1 / .psm1 / .psd1）(#1954) (#2135)
- [機能追加] 実行設定に引数・環境変数・作業ディレクトリ・実行前コマンドを足す (#1732) (#2132)
- [修正] ipc の fd 漏れテストを子プロセスで数え、並列テストの fd の開閉に引きずられないようにする (#2129) (#2131)
- [修正] solo のタブ名を「solo」の手動名で固定せず、作業フォルダのリポジトリ名の自動名で付ける (#2127) (#2130)
- [機能追加] Arduino のスケッチ内の .h / .cpp を arduino-language-server へ回し、本体の .ino を隠れて先に開く (#2113) (#2126)
- [機能追加] Code Runner の実行設定を覚える（run-configs.json・実行環境とプロファイルの選択・tako run-config）(#1731) (#2122)
- [ドキュメント] 10/15 夜〜10/16 に着地した PR の作業ログをまとめて追記する（#2023・#2112・#2114・#2119・#2123・#2120） (#2128)
- [修正] master のタブ名を役割名の手動名で固定せず、管轄プロジェクトの自動名で付ける (#2120) (#2124)
- [修正] CLI の IPC の 1 往復に応答を待つ上限を入れ、返事をしない GUI で tako queue（夜間リリース）が固まらないようにする (#2123) (#2125)
- [修正] 夜間リリースの PATH の先頭の古い tako に負けず、run_heavy が順番待ちを知る tako を探して並ぶ (#2119) (#2121)
- [修正] PTY への書き込みが EIO（子の側が全部閉じた）でもループを畳まず、子の終了を ChildExit で知らせる (#2114) (#2117)
- [機能追加] ネット復帰で、接続エラーで止まった全セッションを即時に再開する（既定 ON・CLI / MCP / 設定画面）(#2112) (#2118)
- [テスト] 常駐メモリ・アイドル CPU・描画回数の回帰を夜間に見張り、悪化を tako todo へ載せる (#2023) (#2116)
- [ドキュメント] 10/15 午後に着地した PR の作業ログをまとめて追記する（#2104・#1964・#1951・#2106） (#2115)
- [改善] CI の macOS ジョブで実 tmux のテストを実際に走らせ、tmux が無ければ skip せず落とす (#2106) (#2110)
- [機能追加] .ino の言語サーバ: arduino-language-server の行・伴走の実行ファイルと空の設定ファイル・基板が未選択なら起こさず理由を出す (#1951) (#2109)
- [機能追加] tako mod でチャット風の描画（吹き出し・コードのコピー・ツールの要約）を描き、GUI モードでチャットを mod に任せられるようにする (#1964) (#2111)
- [改善] 対応状況ページの md をコミットせず、マトリクスの写しから docs のビルドが組む (#2104) (#2108)
- [ドキュメント] 10/15 午前に着地した PR の作業ログをまとめて追記する（#2085・#1956・#2050・#2098・#1686・#2092） (#2107)
- [改善] Windows のペインは文字コード固定の決着まで入力を預かり、結果を診断と persist.log へ出す (#2092) (#2103)
- [機能追加] LSP の名前の変更（既定 dry-run・段階 1 は頼んだペインのバッファだけ・右クリックの欄）(#1686) (#2099)
- [修正] tmux_backend の conf 差し替えテストを実時間の窓ではなく読み取り・書き換えの回数で区切る (#2098) (#2100)
- [機能追加] 鍵らしき文字の確認を mod の送信時・スマホの入力・tako send へ広げ、許可リスト・規則ごとの無効化・警告だけの段を足す (#2050) (#2105)
- [修正] 器が自ら消えても最後の行までペインログに入るよう、pane-died フックで消える前に全履歴と画面を書き出す (#2085) (#2095)
- [機能追加] 言語サーバの検出表の第 2 波: .tex（texlab）/ .toml（tombi）/ .swift / .dart / CSS・HTML の 6 行 (#1956) (#2102)
- [ドキュメント] 10/15 に着地した PR の作業ログを追記する（#1759・#2082/#2088・#2077・#2086・#2021・#2041・#1950） (#2101)
- [機能追加] .ino を再生ボタン / tako run で走らせる arduino 種別・arduino-cli の IDE 同梱の探索・3 つの失敗の案内 (#1950) (#2093)
- [改善] 残りの claude agents 走査を mod の報告で埋める: GUI モードのチャット表示と /clear 後のレジストリの会話 ID (#2041) (#2091)
- [改善] MCP の stdio ブリッジを 1 本 約 7 MB → 1.1 MB へ軽くする（登録は tako mcp serve のまま）(#2021) (#2097)
- [修正] UserTask の起票・詳細・更新・返答・展開を IPC から打っても UI スレッドで置き場を読み書きしないようにする (#2086) (#2094)
- [ドキュメント] ドキュメントサイト刷新の仕上げ: 共有部品の改善とページをまたぐ直し (#2077) (#2096)
- [修正] docs の .mdx で表が描かれない・コマンドの -- や "" が化けるのを、mdx の設定で直す (#2082 #2088) (#2083)

## [0.8.34] - 2026-10-15

Nightly patch release (automated). Changes since v0.8.33:
夜間パッチリリース（自動）。v0.8.33 以降の変更:

- [ドキュメント] 10/15 に着地した PR の作業ログをまとめて追記する（#2053 S2・#1994・#2018・#1953・#1696・#2057・#2052・#2063・#2084） (#2087)
- [機能追加] エディタの Enter の続き（抜ける文の後ろ・Markdown のリスト）と括弧の自動閉じ（飛び越しと対・設定で切れる） (#1759) (#2070)
- [改善] docs だけの変更で CI の macOS / Windows の Rust ジョブを skip し、docs の検査と docs を読む番犬だけ走らせる (#2084) (#2089)
- [ドキュメント] 閉じても消えない（tmux バックエンド・復元）のページをスクロール連動のモーションで作り直す (#2063) (#2078)
- [修正] tako todo list / 完了・却下の置き場の読み書きを UI スレッドから外し、パレット・tako panel で開いた瞬間に一覧を引き直す (#2052) (#2065)
- [ドキュメント] コマンドカードのページを新設（スクロール連動のモーション） (#2057) (#2075)
- [修正] encoding_conpty の描画テストがコードページの固定を状態で待ってから type を送るようにする (#1696) (#2079)
- [修正] tako の外で変わったファイルを言語サーバへ知らせる（workspace/didChangeWatchedFiles）(#2034) (#2073)
- [ドキュメント] その他の機能を小さな場面で見せるページ「ほかにもできること」を新設 (#2064) (#2081)
- [ドキュメント] オーケストレーションのページをスクロール連動のモーションで作り直す (#2059) (#2067)
- [改善] 既存の構文への別名で色の穴を埋める: .h を C++・.m を本文で MATLAB / Objective-C・.pde を Java・.jsonc を JSON・.json5 を JavaScript (#1953) (#2072)
- [改善] 器のペインログの取り込みを出力の合図で間引き、probe と capture を 1 回の tmux にまとめる (#2018) (#2080)
- [ドキュメント] リモートのページをスクロール連動のモーションで作り直す (#2061) (#2069)
- [ドキュメント] 人がやること（ユーザータスク）のページをスクロール連動のモーションで作り直す (#2058) (#2074)
- [ドキュメント] ファイルツリー・プレビュー・エディタのページをスクロール連動のモーションで作り直す (#2062) (#2076)
- [ドキュメント] かんたん表示（GUI モード）のページをスクロール連動のモーションで作り直す (#2060) (#2066)
- [機能追加] 重い処理の順番待ち tako queue <コマンド>（調停役・割り当ての条件・再起動またぎ・この repo の入口で採用）(#1994) (#2071)
- [ドキュメント] クイックスタートをスクロール連動のモーションで作り直す (#2056) (#2068)
- [修正] issue1944_lsp_fetch の取得中の検査が状態と進捗を別の時点で読んで間欠的に落ちるのを、揃った 1 回の読みを状態待ちで捕まえる形にした (#2032) (#2055)
- [ドキュメント] docs サイト刷新 S1: スクロール連動のモーション解説の土台・トップとインストールの作り直し (#2053) (#2054)
- [機能追加] エディタでカーソルの隣の括弧と対になる括弧を強調し、位置を tako edit / MCP の応答 document.bracket_match で読めるようにした (#1691) (#2040)
- [ドキュメント] 描画と RAM の軽量化の S0: 計測と削減計画の設計書・同条件の計測スクリプト (#2011) (#2027)
- [機能追加] PC リソース管理 S1: 機全体とプロセスごとのメモリ・CPU を背景で採り、tako queue / MCP tako_queue で返す (#1993) (#2010)

## [0.8.33] - 2026-10-14

Nightly patch release (automated). Changes since v0.8.32:
夜間パッチリリース（自動）。v0.8.32 以降の変更:

- [修正] 右パネル tasks の 2 秒ごとの一覧更新を UI スレッドから外し、置き場の版が同じなら読まない (#2031) (#2039)
- [機能追加] 貼り付けに API キー・パスワードらしきものがあれば PTY へ流す前に確かめる（既定 ON）(#2046) (#2049)
- [改善] sessions.yaml の last_seen_at だけの更新を溜め、検出集合の変化・他の項目の変化・600 秒・GUI の終了で書く (#2020) (#2037)
- [改善] 監視の走査（claude agents --json）を mod の報告で置き換え、走査は mod の無い claude のアカウントだけ・ログインシェルなしにする (#2017) (#2038)
- [機能追加] ワークスペース横断検索: ⇧⌘F の右パネル search ビュー・結果の行で該当行を開く・tako search / MCP tako_search (#1694) (#2044)
- [機能追加] LSP の参照検索・呼び出し階層・型階層: 右クリック → 右パネルの一覧 / ツリー・行の ⌘クリックで定義ジャンプと同じ着地・CLI / MCP (#1685) (#2028)
- [機能追加] エディタに行の操作（複製・移動・行ごとのインデント・行コメントの付け外し）を入れ、打鍵・CLI tako edit line・MCP を 1:1 にした (#1692) (#2024)
- [改善] 見えていないプレビューを 30 秒で手放し、キャッシュの実効上限を見えている量に合わせる (#2009) (#2029)
- [機能追加] マウス報告を要求する TUI へ左クリック / ドラッグを渡し、⌥ / Shift + ドラッグで tako の選択にする（tako mouse / tako click / 設定画面）(#1961) (#2007)
- [改善] 右パネル tasks の返答欄: IME を欄の中に出し・欄の幅で折り返し・送信の往復を UI スレッドで待たず、返答の履歴を古い順・時刻つきで出す (#2016) (#2030)
- [改善] 状態を送らない言語サーバの握手直後の空の補完を最初の診断まで待って問い直し、表の版を上げた後の古い版の置き場を片付け、未導入の引き直しの間隔を直前の 1 巡で伸ばす (#1977) (#2006)
- [リファクタ] 言語の同定の正本 file_type へ色分け・プレビュー種別・インデント・言語トークンを寄せ、tako open / tako edit の応答に file_type / syntax を載せる (#1948) (#2005)
- [修正] git の書き込み系と起動時の orphan の一括回収を UI スレッドから外し、自動復帰の tmux の 3 口を上限つきにする (#1991) (#2008)
- [機能追加] tako mod S7-4: コマンドカードを mod で描き、描いたカードだけ GPUI のカード帯から外す (#1963) (#2004)

### Added

- **tako now asks before pasting text that looks like an API key or password** (#2046).
  When ⌘V (Ctrl+V / Shift+Insert on Windows) or Edit > Paste would send an API key
  (Anthropic, OpenAI, GitHub, AWS, Google, Slack and more), a private key, a JWT, a password
  in a URL, a `password=…` value or a random-looking string to a pane, a dialog shows the
  matched rule and a masked preview (for example `sk-ant-…ABCD`) and nothing reaches the pane
  until you choose **Send**. **Enter and Esc both cancel**, so an Enter pressed right after the
  paste does not send the key. Ordinary prose, code, git SHAs, UUIDs, URLs, file paths and
  base64 images do not trigger it, and the pasted text is never written to logs. It works
  the same for claude, codex, plain shells and SSH sessions. **On by default for everyone,
  including existing settings files.** Turn it off with `tako paste-guard off`, the MCP
  `tako_settings` `action: "paste_guard"` or the "Check pastes for secrets" switch in
  Settings > General; try the check with `pbpaste | tako paste-guard check`.
- **API キー・パスワードらしき文字を貼り付けようとしたら、送る前に確かめるようにした**（#2046）。
  ⌘V（Windows は Ctrl+V・Shift+Insert）やメニューの「貼り付け」で、API キー（Anthropic・OpenAI・
  GitHub・AWS・Google・Slack など）・秘密鍵・JWT・URL に埋め込んだパスワード・`password=…` の値・
  ランダムな文字列をペインへ送ろうとすると、当たった規則と伏せ字（`sk-ant-…ABCD` のような形）を
  並べた確認が出て、**「送る」を押すまでペインへ 1 文字も届かない**。**Enter と Esc はどちらも
  「やめる」**なので、貼り付けの直後に押した Enter で鍵は送られない。普通の文章・コード・git の
  SHA・UUID・URL・ファイルパス・base64 の画像では出ず、貼った本文はログに残さない。claude・codex・
  素のシェル・SSH 先のどれでも同じ。**既定は ON で、既存の設定ファイルの人も ON になる**。
  `tako paste-guard off`・MCP `tako_settings` の `action: "paste_guard"`・設定画面「一般」の
  「貼り付けの確認」で切れ、`pbpaste | tako paste-guard check` で判定だけ試せる。

### Changed

- **Left clicks and drags now reach mouse-aware TUIs** (#1961). Full-screen apps that ask
  for mouse reports — Claude Code in its default full-screen mode, vim, htop — receive the
  click instead of tako starting its own text selection, so the tako mod buttons, Markdown
  links and "Jump to bottom (click)" can be pressed with the mouse. **Hold Option (⌥) or
  Shift while dragging to select text in tako as before**; cmd-click (Ctrl-click on
  Windows) still opens links. A click that only moves focus to another pane is not passed
  on. Shells and other apps that do not ask for the mouse behave exactly as before. Turn
  it off with `tako mouse off`, the MCP `tako_scrollback` `mouse_forward` argument or the
  "Send clicks to TUIs" switch in Settings; the change applies from the next click.
  AI agents can click a cell with `tako click --pane N --row R --col C`.
- **マウスを使う TUI へ左クリック・ドラッグを渡すようにした**（#1961）。マウス報告を要求する
  全画面のアプリ（既定の全画面の Claude Code・vim・htop 等）では、クリックが tako の選択ではなく
  アプリへ届くので、tako mod のボタン・Markdown のリンク・「Jump to bottom (click)」をマウスで
  押せる。**tako で文字を選ぶときは Option（⌥）か Shift を押しながらドラッグする**。
  cmd + クリック（Windows は Ctrl + クリック）のリンクは今までどおり。ペインのフォーカスを移すだけの
  クリックはアプリへ渡さない。マウスを要求しないシェル等の挙動は変わらない。
  `tako mouse off`・MCP `tako_scrollback` の `mouse_forward`・設定画面の「TUI へクリックを渡す」で
  元に戻せ、次のクリックから効く。AI からは `tako click --pane N --row R --col C` で押せる。

## [0.8.32] - 2026-10-13

Nightly patch release (automated). Changes since v0.8.31:
夜間パッチリリース（自動）。v0.8.31 以降の変更:

- [ドキュメント] PC リソース管理の設計（S0）: 観測・順番待ち tako queue・優先度・ETA・見せ方・CLI / MCP・AI の運用・Windows を実測つきで決め、子 Issue 8 本に分けた (#1992) (#2001)

## [0.8.31] - 2026-10-12

Nightly patch release (automated). Changes since v0.8.30:
夜間パッチリリース（自動）。v0.8.30 以降の変更:

- [修正] GitResolveAgent・StaleBinary status・tmux の書き込み系を background へ出し、agent CLI の所在確認を上限つきにする (#1989) (#1990)
- [修正] UI スレッドの同期の dispatch の子プロセス待ちの残りを background へ出す（RemoteAgents・TmuxList・呼び出し元の pid 祖先辿り・spawn / handoff の CLI の所在確認・再起動の計画・check_qos の ps）(#1984) (#1988)
- [修正] pane を省いた tako_show_command / sessions link が呼び出し元ペインを使うようにした (#1958) (#1986)
- [改善] たまり場を画面全体の縮小・由来タブ → 親 master の見出しで描き、器の無い幽霊を見分けて安全に外せるようにした (#1946) (#1985)
- [修正] セルフテストの tmux の器にも -f を渡し、tk-coretest の残骸を製品の掃除で回収し、psmux の e2e も -f NUL で起こす (#1918) (#1939)
- [改善] release-windows から rust-cache を外し、タグごとに一度も当たらないキャッシュの毎晩約 1.6 GB の保存を止める (#1921) (#1937)
- [修正] 夜間の mod 検査のモックテストの間欠的な赤: 落ちた段の手掛かりを出し、assert の取りこぼしとスタブの初回起動の遅さを直す (#1933) (#1947)

## [0.8.30] - 2026-10-11

Nightly patch release (automated). Changes since v0.8.29:
夜間パッチリリース（自動）。v0.8.29 以降の変更:

- [機能追加] tako mod S7-3: 帯を next で包む 1 行・カスタムボタン・使用制限 / ctx のバーを mod で描き、ステータスバーの claude 区画を止める (#1962) (#1987)
- [ドキュメント] tako mod S7 の設計: 描画の主を mod へ・setup での導入・定型の UI 設定（実物 2.1.294 の試作つき） (#1877) (#1966)
- [ドキュメント] IDE の対応形式の棚卸し（45 形式 × 6 列の対応表）と .ino（Arduino）の設計を足した (#1943) (#1957)
- [修正] 再起動の後に会話が戻らないのを直した: 折り返した案内の途中までの ID を採らない・再開を元の起動と同じ引数で組む・送った後を見張り失敗を残す (#1967) (#1978)
- [機能追加] 未導入の言語サーバを開いた時点で data dir へ取って起こし、エディタに状態を出す (#1944) (#1975)
- [修正] UI スレッドから届く子プロセスの待ちに上限・tako list の採り直しを background へ・フォーカスの無いペインの再描画に上限 (#1979) (#1983)
- [機能追加] tako setup が Claude Code の設定 dir ごとに mod を skills/tako へ入れる（管理印・衝突検出・外し方・差分検出）(#1959) (#1980)
- [機能追加] tako mod の画面の UI 設定 ui.json（スキーマ・検証・#916 の移行・setup / CLI / MCP の同じ口。既定ボタン /compact）(#1960) (#1974)
- [機能追加] ステータスバーのワンボタンで全エージェントのリミット後の自動復帰を一括 ON / OFF・以後のペインも従い退避中も対象 (#1945) (#1973)
- [修正] 退避（たまり場・退避タブ）のペインを再起動で退避のまま同じ器へ繋ぎ直し、orphan 自動復帰で「復帰」タブへ別ペインとして出ないようにした (#1576) (#1972)
- [修正] LSP の e2e の答えの順序を合図で決め、読み込み中に返った古い空を 1 回だけ問い直すようにした (#1930) (#1982)
- [機能追加] .ino（Arduino のスケッチ）を C++ の構文で塗る（Markdown の ```ino / ```arduino・ツリーのアイコンも）(#1949) (#1971)

## [0.8.29] - 2026-10-10

Nightly patch release (automated). Changes since v0.8.28:
夜間パッチリリース（自動）。v0.8.28 以降の変更:

- [改善] master の監視が UI スレッドで子プロセスを待たないようにし、tako の子プロセスの CPU を半減・target を Spotlight の索引から外す (#1968) (#1976)
- [修正] #173 の disable_app_nap は /proc 前提で一度も効いていなかった = 消して、利用者が待つ読み込みだけ App Nap を止める (#1926) (#1942)
- [修正] spawn の起動コマンドが 2〜3 行のペインで化ける・依頼文が届く前に delivered と言う・起動失敗が黙るのを直した (#1940) (#1941)
- [リファクタ] 合成入力欄の組み立てを tako-core の synthetic_input へ寄せ、描く側 4 か所と #754 のテストが同じ形を使う (#1913) (#1936)
- [改善] TS の構文の塗りの正規表現へ「当たらない行で VM を起こさない」等価な前置きを足し、1 MB の TS を 5.9 → 1.8 秒にした (#1917) (#1934)
- [修正] 補完の打鍵と説明の補いの取り消しの番号も UI スレッドで先に取り、閉じた一覧の要求が読み込み待ちに残らないようにした (#1909) (#1932)
- [修正] "$( … "{…,…}" … )" を bash 3.2 が波括弧展開して語を割る形を jq へ直し、番犬で全 .sh を見張る (#1924) (#1929)
- [改善] tako mod S2 の続き: ステータスバーの 5h / 7d も mod から・observed_at を値の変化時だけ・MCP 説明文に mod の語彙・検査スクリプトを 1 実装へ (#1903) (#1927)
- [改善] 構文の塗りの間は App Nap に間引かせない（GUI 内の塗りが遅く回を追うごとに伸びた真因 = E コア落ち）(#1916) (#1923)
- [改善] ファイルツリーの ↑↓ / ←→ / Enter / ⇧⌘↑↓（Windows は Shift+Ctrl+Home / End）・選択の CLI / MCP・残り時間の数え下ろし (#1908) (#1920)
- [改善] CI の rust-cache のキーにルートの Cargo.toml の指紋を混ぜ、profile / workspace.dependencies の変更で古いキャッシュが使われ続けるのを防ぐ (#1915) (#1919)
- [修正] LSP の e2e が Windows で間欠的に落ちるのを、偽サーバの読み込みの終わりと manager が知った状態で揃えて直した (#1922) (#1928)
- [修正] テストの tmux の器の名前を残骸掃除が拾う接頭辞へ揃え、-f /dev/null で起こす (#1874) (#1914)
- [改善] debug ビルドでも構文の塗りの依存 8 つだけ opt-level 3 にし、debug の塗りを release 並みにした (#1901) (#1912)
- [機能追加] tako mod S3: Claude Code の画面のプロンプトの上に tako の帯 1 行と /tako のサイドバーを出す（tako mod band on|off / MCP tako_mod）(#1881) (#1911)
- [改善] tako mod の validate / test を夜間リリースの前段で毎晩回し、落ちたら通知する (#1892) (#1910)
- [機能追加] LSP ホバーの続き: 右クリックの項目・⇧⌘H・CLI / MCP で全文を返す口・読み込み中のマウス (#1893) (#1907)
- [改善] tako 自身が描く合成入力欄をダイアログと誤判定しないことを固定 (#748) (#754)
- [機能追加] ファイルツリーの ⇧↑ / ⇧↓・⌘⌫、1 ファイルの途中での取り消し、まとめたコピーを 1 ジョブへ、帯の残り時間 (#1895) (#1906)
- [改善] MCP ツールカタログの説明文を再び短くし、予算 200 KB に約 17 KB の余白を作った (#1896) (#1904)

## [0.8.28] - 2026-10-09

Nightly patch release (automated). Changes since v0.8.27:
夜間パッチリリース（自動）。v0.8.27 以降の変更:

- [機能追加] tako mod S2: ctx%・使用制限・ターン状態・権限待ちを mod の報告から一次ソースとして取る（無ければ画面へ落ちる）(#1880) (#1900)
- [修正] visual-test の大きいファイル節が background の塗りを回数の窓で待ち debug で必ず落ちていたのを、走っている間だけ待つ状態待ちにした (#1890) (#1898)
- [改善] LSP の続き: 整形を離れた箇所ごとの差分へ一本化・補完をサーバの読み込み中も出す (#1869) (#1897)
- [機能追加] ファイルツリーの複数選択・⌥⌘V（移動として貼る）・大きなコピーの進み具合と取り消し (#1867) (#1894)
- [機能追加] tako mod S1: mod の同梱・展開・ペインへの注入と状態報告（tako mod / tako mod report / MCP tako_mod）(#1879) (#1889)
- [修正] 閲覧中の ⌘F 検索を閉じたら Markdown の描画へ戻し目次を作り直すようにした (#1873) (#1888)
- [機能追加] LSP ホバー: 識別子にマウスを乗せると型・doc のカード・CLI / MCP (#1681) (#1887)
- [ドキュメント] tako mod の設計と試作（S0）: 実物の Claude Code 2.1.294 で mod を動かし、通信路・導入方式・スライスを決めた (#1877) (#1878)
- [修正] set -e と EXIT trap の併用で途中の死が exit 0 に化けるのを番人の 1 実装で塞いだ (#1864) (#1876)
- [修正] Markdown を編集して抜けたら描画へ戻し目次を作り直す・編集中も目次を使えるようにした (#1661) (#1870)
- [機能追加] コードの本文の右クリックメニューに言語サーバの項目を足した (#1684) (#1875)

## [0.8.27] - 2026-10-03

Nightly patch release (automated). Changes since v0.8.26:
夜間パッチリリース（自動）。v0.8.26 以降の変更:

- [修正] 実 tmux e2e の器の数え方が、隣のテストの起動中の器を畳んでいたのを直した (#1866) (#1871)
- [機能追加] LSP 補完（予測変換）: 打鍵中の一覧・仮想化・キーの優先順位・CLI / MCP (#1682) (#1865)
- [機能追加] ファイルツリーでファイル・フォルダのコピー / 切り取り / 貼り付けをできるようにした (#1860) (#1863)
- [機能追加] LSP の整形: 全体 / 範囲 + 保存時整形（既定 OFF）（S6）(#1683) (#1862)
- [修正] 安定版への昇格で Homebrew cask と docs の「最新の安定版」も更新するようにした (#1853) (#1861)

## [0.8.26] - 2026-10-01

Nightly patch release (automated). Changes since v0.8.25:
夜間パッチリリース（自動）。v0.8.25 以降の変更:

- [修正] tmux の attach クライアントが外から終わってもペインを閉じず再 attach するようにした (#1857) (#1859)
- [改善] docs サイトの GA4 を同意まで読み込まない新しい形へ移した (#1855) (#1856)
- [修正] macOS の配布物からビルド機のホームパスと署名者の個人名を消し、配布物を検査するようにした (#1848) (#1854)
- [ドキュメント] SECURITY.md を置いて脆弱性の非公開の報告先を案内した (#1849) (#1852)
- [ドキュメント] tako アプリのデータの扱い・AI に任せるときの注意・免責のページを足した (#1714)
- [修正] Windows の zip・インストーラーへ第三者のライセンス本文と著作権表示を同梱し、両 OS の組み立てを番犬で固定した (#1845) (#1846)

## [0.8.25] - 2026-09-30

Nightly patch release (automated). Changes since v0.8.24:
夜間パッチリリース（自動）。v0.8.24 以降の変更:

- [改善] docs サイトの検索流入を増やす（検索向け title・構造化データ・フォントの非同期化・解説 2 本） (#1843) (#1844)

## [0.8.24] - 2026-09-29

Nightly patch release (automated). Changes since v0.8.23:
夜間パッチリリース（自動）。v0.8.23 以降の変更:

- [機能追加] ファイルツリーのドラッグ＆ドロップでファイル・フォルダを移動できるようにした (#1834) (#1839)
- [修正] ⌘+ / ⌘- / ⌘0 をコードプレビュー（エディタ）と md の本文に効かせた (#1772) (#1840)
- [修正] 負荷と繰り返しで偽の FAILED になるテスト 3 本と Windows の未使用警告を直した (#1832) (#1836)
- [修正] split --command の保持を側路へ寄せ、プログラムが印字したマーカーで偽の確定をしないようにし、--wait の打ち切りを 124・auto_close のマーカーを close:auto にした (#1778) (#1835)

## [0.8.23] - 2026-09-28

Nightly patch release (automated). Changes since v0.8.22:
夜間パッチリリース（自動）。v0.8.22 以降の変更:

- [改善] LSP S1 の続き: 単独 CR の行の数え方・同じファイルの 2 ペイン目・サーバ解決のキャッシュ (#1769) (#1821)
- [修正] 外部変更を検知した後に上書き・読み直し・差分で抜けられるようにし、競合中は自動保存を止めて知らせを 1 回にした (#1659) (#1831)
- [修正] メニュー項目名から / を外して全項目を tako menu invoke で実行できるようにし、tako theme の応答に無視した色の warnings を載せた (#1820) (#1828)
- [機能追加] 設定なしでプロジェクトの .venv / uv / poetry 等で走らせる（#1726 S2）(#1730) (#1809)
- [修正] 実行中に 2 回目以降に壊れた設定の中身も退避へ積んで残し、毎回記録するようにした (#1819) (#1822)
- [改善] 10 万行 / 10 MB まで編集できるようにし、上限に当たったら理由と値を画面と tako edit の応答に出すようにした (#1660) (#1806)
- [修正] 実行中のテーマの読み直しでも、読めない色の警告を persist.log へ残すようにした (#1763) (#1818)
- [修正] TAKO_VD_NAME に物理画面の名前を渡しても tako-vd と見なさないようにし、面の指定の判定を面を起こす前へ移した (#1783) (#1815)
- [修正] setup の依存段が tailscale を remote と同じ検出で探し、PATH 外の App Store 版へ brew 版を重ねて入れないようにした (#1797) (#1813)
- [修正] テスト判定から外れたら安全側へ倒し、deps/ の外で走らせたテストバイナリが本番へ書かないようにした (#1811) (#1812)
- [修正] CLI の出力をパイプで途中で閉じても panic しないようにし、gate の証拠の字下げを揃えた (#1758) (#1804)
- [機能追加] LSP の定義ジャンプ: ⌘クリックで定義先を新しいペインに（#include のヘッダを含む。S3）(#1680) (#1802)
- [修正] fd 継承の番犬が無関係な PR の CI で間欠的に落ちる件を、検査の片の偽陽性として直した (#1807) (#1810)
- [修正] 検索・置換で大文字小文字を区別し（既定）、単語単位のトグルを足した (#1653) (#1800)
- [修正] 隔離 GUI のヘルパが呼び出し側の偽の TAKO_ISOLATED を通さないようにした (#1784) (#1799)
- [テスト] PWA e2e の証拠を spec ごとのサブ dir へ分け、CI だけ 2 workers にした (#1775) (#1796)
- [改善] setup の末尾にスマホからの接続の状態を 1 行出し、Tailscale 未導入は依存の導入口へ寄せた (#1507) (#1795)
- [修正] tako run の --wait に上限を持たせ、auto_close を GUI の終了検知で効かせ、CLI / MCP の run も走らせる前に保存するようにした (#1662) (#1792)
- [機能追加] LSP の診断: 波線 + 右パネル + tako lsp diagnostics（S2）(#1679) (#1791)
- [修正] バイト位置の切り詰めの残りを直し、文字数の切り詰めを 1 実装へ寄せた (#1757) (#1789)

## [0.8.22] - 2026-09-27

Nightly patch release (automated). Changes since v0.8.21:
夜間パッチリリース（自動）。v0.8.21 以降の変更:

- [修正] ペインの PTY の子と remote daemon が GUI の fd を受け継がないようにした (#1768) (#1786)
- [機能追加] ジャンプ履歴（戻る / 進む）を足し、行を指定して開いたあと元の場所へ戻れるようにした (#1677) (#1785)
- [修正] 隔離 GUI はヘルパ経由で tako-vd 以外の面の明示を通さないようにした (#1760) (#1782)
- [機能追加] 上下移動の桁を表示幅で覚え、選択中の ←→ で選択の端へ畳み、macOS の ⌃A・⌃E・⌃K を足した (#1742) (#1780)
- [修正] ⌘K パレット・Web のアドレスバー・dock の URL 欄で IME の変換がターミナルへ流れていたのを入力欄へ戻した (#1750) (#1779)
- [機能追加] Code Runner の実行ペインを使い回し、内部マーカーを画面から消して終了コードの案内と完了・失敗バッジを出すようにした (#1657) (#1776)
- [修正] setup --review のプランの問いの既定を前回値にし、Enter で倍率が退行しないようにした (#1506) (#1774)
- [修正] PWA の e2e がホームへ書かないようにし、モックの版をビルドの版から取るようにした (#1749) (#1771)
- [修正] 追従スクロールとページ移動の可視行数を描いた行の実寸から数える 1 実装へ寄せた (#1741) (#1767)
- [修正] stdio ブリッジからも非同期 run を使えるようにし、guide spawning を非同期の既定へ直した (#1745) (#1766)
- [機能追加] LSP 基盤（S1）: 検出表・起動 / 停止 / 再起動・JSON-RPC・文書同期・UTF-16 変換・能力ネゴ・診断受信 (#1678) (#1764)
- [修正] autorename の偽 claude テストを直列にし、上限テストの孫がパイプを握って兄弟を落とす間欠失敗を直した (#1748) (#1765)
- [修正] テーマの色の指定を文字単位で検査し、非 ASCII の値で GUI ごと落ちないようにした (#1756) (#1761)
- [修正] tako task gate の証拠をバイト位置で切らず文字境界で切り、日本語の出力で CLI が落ちないようにした (#1746) (#1754)
- [修正] 隔離 GUI は面を用意できなければ起動せず、未実測として 4 で返すようにした (#1744) (#1753)
- [機能追加] Tab / Shift+Tab でインデントし、Enter で前の行のインデントを引き継ぐようにした (#1654) (#1755)
- [機能追加] Code Runner の実行設定の型と Python の実行環境の検出を tako-core に置いた (#1729) (#1740)
- [修正] 実行コマンドと検索欄をバイト位置で切らず文字境界で切り、プレビュー描画の panic を直した (#1728) (#1743)
- [修正] ファイルツリーのインライン入力で IME の変換がターミナルへ束縛されていたのを入力欄へ戻し、打鍵・変換・閉じ方を 1 実装に揃えた (#1725) (#1739)
- [機能追加] Code Runner がプロジェクトを見て cargo run / npm run / python -m 等で走るようにした (#1656) (#1738)
- [機能追加] スマホ（PWA）からコマンド提案カードを実行できるようにし、PC とスマホで実行記録を揃えた (#1724) (#1736)
- [ドキュメント] Code Runner の実行設定と Python の実行環境の設計書を置いた (#1726) (#1727)
- [改善] MCP ツールカタログの説明文を短くし、予算に 16 KiB の余白を作った (#1711) (#1723)
- [機能追加] 修飾キー付きの打鍵を入口で捨てず、単語・行・ページ単位の移動と削除を効かせた (#1652) (#1737)
- [修正] 編集カーソルが画面外へ出たままにならないよう追従スクロールを入れた (#1649) (#1669)
- [修正] 子プロセス終了時に PTY を読み切り、完走待ちを観測できた事象で段に切った (#1628 #1707) (#1641)
- [修正] 面の名前が読めない瞬間も記録済み uuid で置き先を当て、明示の指定を見失った検証用 GUI は開かずに終わるようにした (#1697) (#1718)
- [スタイル] UI の印をグリフから描画プリミティブへ替え、番犬で固定した (#1579) (#1637)
- [修正] ドキュメントサイトの旧ドメイン転送を正規化し、配信ヘッダと検査を足した (#1708) (#1712)
- [修正] ライセンス本文と第三者の著作権表示を配布物へ同梱し、テレメトリ説明の食い違いを直した (#1709) (#1713)
- [修正] rebase で復活した作業ログのエントリを番犬で止めた (#1645) (#1646)

## [0.8.21] - 2026-09-26

Nightly patch release (automated). Changes since v0.8.20:
夜間パッチリリース（自動）。v0.8.20 以降の変更:

- [機能追加] OpenFile に行・桁を足し、開いた直後にその行へ着地できるようにした (#1676) (#1706)
- [機能追加] 行・桁で指す範囲編集 API と文書の版を足し、1 行の修正で全文を送らないようにした (#1658) (#1698)

## [0.8.20] - 2026-09-25

Nightly patch release (automated). Changes since v0.8.19:
夜間パッチリリース（自動）。v0.8.19 以降の変更:

- [修正] 在籍の列挙に失敗した回を「プロセス不在」と読まないようにした (#1597) (#1630)
- [ドキュメント] LSP 統合のスライスを起票し、S1 の実装設計書を置いた (#1007) (#1695)
- [修正] undo 履歴を全文スナップショットから差分へ替え、連続タイプを 1 塊にまとめた (#1651) (#1671)

## [0.8.19] - 2026-09-24

Nightly patch release (automated). Changes since v0.8.18:
夜間パッチリリース（自動）。v0.8.18 以降の変更:

- [修正] Code Runner の組み込み既定を OS 別の 1 枚の表にし、Windows で成立する形と 20 拡張子を足した (#1655) (#1665)
- [修正] Windows の pid 正体確認を境界へ足し、素通りを番犬で止めた (#1616) (#1626)
- [改善] tako setup --check と check-health の診断項目を 1 実装の正本から組むようにした (#1505) (#1619)
- [修正] エディタが CRLF ファイルを壊さないよう改行コードを検出して保持する (#1650) (#1663)
- [改善] 編集中の再ハイライトを差分化し、1 打鍵で全文を塗り直さないようにした (#1648) (#1664)
- [改善] 番犬が自分の doc コメントで緑になる型を棚卸しし、code_view を通す形へ寄せた (#1609) (#1615)
- [修正] Windows の master system prompt が予算に収まるよう縮退の一覧を guide platform へ回した (#1571) (#1612)
- [修正] config_share の probe_path が Windows で repo_rel を空にしないよう canonicalize を境界に通した (#1569) (#1610)
- [機能追加] docs サイトに Cookie 同意バナーとプライバシーポリシーの導線を入れた (#1639) (#1640)
- [修正] Instant の巻き戻しをやめ、起動直後の panic を止めた (#1627) (#1631)
- [修正] docs サイトの AdSense と GA4 の ID を本物のアカウントのものに差し替える (#1635) (#1636)
- [スタイル] tako-cli の出力から絵文字を消し、is_emoji の番犬を CLI 出力へ広げた (#1578) (#1608)
- [改善] MCP ツールカタログの説明文を圧縮し、Issue 番号を落として next_step の読み方を足した (#1540) (#1604)
- [修正] リンクを開く修飾キーをプラットフォームごとに 1 箇所で決め、Windows は Ctrl+クリックで開くようにした (#763) (#1600)
- [修正] Windows の pid 生存判定を platform::process::pid_alive の 1 実装へ寄せた (#1557 #1581) (#1596)
- [機能追加] Windows のシェル統合を tako setup の段として入れた (#1504) (#1589)

## [0.8.18] - 2026-09-23

Nightly patch release (automated). Changes since v0.8.17:
夜間パッチリリース（自動）。v0.8.17 以降の変更:

- [修正] orchestrator projects list を dispatch 経由へ寄せ、直読みの再発を番犬で止めた (#1544) (#1588)
- [ドキュメント] docs の数値と Issue 参照のズレを直し、docs ビルドと og / リンク検査を CI に載せた (#1547) (#1582)
- [修正] Windows のテスト側 POSIX 前提を直し、CI の cargo test を blocking にした (#1278 #583) (#1559)
- [修正] 復元の内訳が全ペインを説明するようにし、個別の復元失敗を persist.log に残した (#1554) (#1566)
- [スタイル] UI の絵文字を GPUI の描画プリミティブへ置き換えた (#1536) (#1573)
- [ドキュメント] releases.md に v0.8 系を書き、最新の安定版の位置を移した (#1546) (#1574)
- [ドキュメント] getting-started を 9/22 の setup 着地へ追従させ、次のステップにリモートとショートカットを足した (#1545) (#1570)
- [機能追加] docs サイトに GA4 の gtag と AdSense の所有権確認 meta を入れた (#1583) (#1584)
- [改善] MCP ツールカタログを起動時ロードの予算対象にした (#1539) (#1560)
- [修正] 自動命名のヒューリスティックがシェルの実行ファイルパスを掴まないようにし、シェル統合の無い環境でも命名がやり直されるようにした (#760) (#1561)
- [修正] docs 生成スクリプトが古い tako バイナリを黙って選ばないようにした (#1548) (#1558)
- [修正] agent CLI の probe に待ち時間の上限を付け、無応答の claude で setup が固まらないようにした (#1503) (#1530)
- [ドキュメント] progress.md に #1525 のエントリを追記した (#1525) (#1529)
- [ドキュメント] AGENTS.md のリリース運用詳細を .agent/release.md へ移し、予算の余地を作った (#1525) (#1528)
- [リファクタ] 標準 tako setup の依存 [y/N] を setup_deps::offer_and_install の 1 呼び出しへ寄せた (#1524) (#1527)
- [ドキュメント] setup が意図して人に残す段を requirements.md へ記録した (#1512) (#1526)
- [リファクタ] remote setup の Tailscale 導入を setup_deps の 1 実装へ寄せた (#1509) (#1523)
- [修正] 未認証・未導入でも tako setup が全段やって完走するようにした (#1501) (#1522)
- [修正] bash 3.2 で落ちる空配列展開を 41 箇所直し、番犬で縛った (#1518) (#1521)
- [修正] orchestrator self --pane N が名指しどおりそのペインを答えるようにした (#1516) (#1519)
- [機能追加] tako CLI を外部ターミナルからも打てるようにする (#1502) (#1517)
- [機能追加] tako setup の依存チェック段で未検出の CLI 依存を [y/N] から導入できるようにした (#1499) (#1513)

## [0.8.17] - 2026-09-22

Nightly patch release (automated). Changes since v0.8.16:
夜間パッチリリース（自動）。v0.8.16 以降の変更:

- [修正] 番犬の関数名追跡を1実装へ寄せ、pub(crate) fn の中の違反を正しく名指しする (#1496) (#1497)
- [改善] たまり場の退避タブをタブ形のカード 1 枚にして、押せば復帰するようにした (#1491) (#1495)
- [修正] main で赤かった test-remote-fs-1451.sh を現行契約へ合わせ、番犬で縛った (#1493) (#1494)
- [改善] 隔離 GUI の起動を scripts/lib の 1 実装へ寄せ、起動ごとに tako-vd を起こす (#1490) (#1492)
- [機能追加] タブを「ー」で送ったらタブ単位で退避・復帰できるようにした (#1487) (#1489)
- [機能追加] 「起動していた」を覚えて GUI 起動時に remote daemon を立て直す (#1485) (#1488)
- [ドキュメント] activeContext を 2026-09-21 の状態へ更新（#1481 着地・#1485 起票・Mac 再起動後の実態） (#1486)

## [0.8.16] - 2026-09-19

Nightly patch release (automated). Changes since v0.8.15:
夜間パッチリリース（自動）。v0.8.15 以降の変更:

- [修正] Web ビューを見たあとターミナルへ戻ってもキー入力が届かないのを直した (#1481) (#1484)
- [改善] ドキュメントサイトを tako.takushio2525.com へ移行 (#1482) (#1483)

## [0.8.15] - 2026-09-17

Nightly patch release (automated). Changes since v0.8.14:
夜間パッチリリース（自動）。v0.8.14 以降の変更:

- [改善] tasks ビューを押した行の直下で開き、タブのバッジを幅で欠けさせない (#1479) (#1480)

## [0.8.14] - 2026-09-15

Nightly patch release (automated). Changes since v0.8.13:
夜間パッチリリース（自動）。v0.8.13 以降の変更:

- [改善] master system prompt の取り分を tako と利用者で分け、追記を自動分割する (#1477) (#1478)
- [機能追加] 蓋閉じ継続をバッテリー駆動でも opt-in で続けられるようにした (#1473) (#1476)
- [機能追加] 人がやることの添付を、行を押すだけで既存プレビューで開けるようにした (#1472) (#1475)
- [機能追加] スマホのタスク画面で添付をその場で見る・鳴らす (#1472) (#1474)
- [ドキュメント] activeContext を 2026-09-14 の現在状態へ更新 (#1471)
- [修正] worker が起票したユーザータスクの返答を spawn 元の master へ返す (#1466) (#1470)
- [修正] MCP カタログの enum を正本から生成するようにした (#1467) (#1469)
- [ドキュメント] 人待ちの項目は引き継ぎではなく tako todo へ、を handoff の手順書に足した (#1450) (#1468)
- [リファクタ] 右パネルの手書きテキスト入力 2 本を TextField へ寄せた (#1459) (#1465)
- [機能追加] 人がやることをスマホから片付けられるようにした (#1450) (#1464)

## [0.8.13] - 2026-09-14

Nightly patch release (automated). Changes since v0.8.12:
夜間パッチリリース（自動）。v0.8.12 以降の変更:

- [機能追加] 人がやることを右パネルで見て、その場で返せるようにした (#1450) (#1463)
- [修正] 番犬の共有部品が合成 cfg のテストモジュールを本番として走査していた (#1445) (#1462)
- [修正] preview パネルつき AskUserQuestion（2 カラム配置）を検知できるようにした (#1447) (#1461)
- [機能追加] リモートの「権限が足りません」に導線を付け、端末ごとの権限編集を PC へ置いた (#1452) (#1460)
- [機能追加] master のプロファイル運用を自動化し、素の master をその場で専用へ寄せられるようにした (#1453) (#1458)
- [機能追加] スマホのファイル閲覧を Finder 風の全体閲覧へ広げ、ショートカットを足せるようにした (#1451) (#1457)
- [修正] SSH ペインの自動再接続が発火しないケースを塞いだ (#1446) (#1456)
- [機能追加] ユーザー向けタスクの正本と、返答を起票 master へ返す配送 (#1450) (#1455)
- [機能追加] リモート PWA の「+」を 3 択にして、ターミナル / SSH ターミナルも新規に起動できるようにした (#1449) (#1454)
- [修正] 窓の位置・寸法を tako 自身の口で決められるようにした (#1442) (#1448)
- [修正] 深い data dir で IPC が SUN_LEN 超過で立たず黙って縮退するのを直した (#1441) (#1444)
- [改善] worker spawn は別タブへ逃がさず、同じタブでフォントを縮めて桁数を確保する (#1439) (#1443)
- [スタイル] ペイン枠線をルート側オーバーレイ 1 枚へ集約した (#812) (#1440)

## [0.8.12] - 2026-09-13

Nightly patch release (automated). Changes since v0.8.11:
夜間パッチリリース（自動）。v0.8.11 以降の変更:

- [修正] ループバック TCP の偽 X-Forwarded-For を接続元プロセスの検証で塞いだ (#841) (#1437)
- [修正] UI モジュールに残る eprintln! 10 件を通知欄 / 診断へ振り分けた (#1432) (#1436)
- [改善] 裏タブの寸法合わせを毎フレームから key + 間引きへ寄せた (#1426) (#1435)
- [修正] ファイルツリーのスキャン対象が毎回 2 倍になり消えたルート配下を読み続けるのを直した (#1404) (#1434)
- [改善] merge-pr.sh の終了コードを実測で言い切り、ローカル head も自分で消した (#1430) (#1433)
- [修正] 右パネルの tmux 復元と UI の eprintln! 5 か所を通知欄 / 診断へ寄せた (#1422) (#1431)
- [ドキュメント] activeContext を 2026-09-12 の実態へ同期 (#1428)
- [改善] save_layout の変化検出を JSON 直列化の前へ出した (#1425) (#1429)
- [修正] ファイルツリーが 1 ディレクトリ 500 件を超えたぶんを黙って捨てるのを直した (#1402) (#1427)
- [改善] 番犬の走査範囲が途中の #[cfg(test)] で切れるのを直した (#1420) (#1424)
- [修正] 右パネルの tmux window 切替とプレビューの目次 / ビュー切替の失敗を通知欄へ出した (#1417) (#1421)
- [修正] 器なし（tmux 無し / persist OFF）でもチャットビューが立つようにした (#1397) (#1423)
- [改善] セルフテストに残る「固定予算 + CLI の状態読み」16 件を状態待ちへ移して KNOWN_FIXED_CLI_WAITS を空にした (#1375) (#1416)
- [修正] ファイルツリーでディレクトリへのシンボリックリンクがファイル扱いになるのを直した (#1398) (#1419)
- [修正] remote daemon の HTTP 受信を少数ワーカーへ並列化した (#1403) (#1418)
- [修正] tako 自身が開いた SSH ペインを自動検知が見送るのを直した (#1411) (#1415)
- [修正] ファイルツリーのローカル操作の失敗を共有の通知欄へ出した (#1399) (#1414)
- [修正] ~/.ssh/config の Match ブロックの設定が直前の Host へ混入するのを直した (#1400) (#1413)
- [修正] remote stop の stale 経路にも PID の正体確認を通した (#1401) (#1412)

## [0.8.11] - 2026-09-12

Nightly patch release (automated). Changes since v0.8.10:
夜間パッチリリース（自動）。v0.8.10 以降の変更:

- [ドキュメント] 脅威モデルの「別 OS ユーザーの到達は消滅した」を現行の既定へ揃えた (#1406) (#1410)
- [改善] リモート / SSH の手順を新 topic `remote` へ明文化した (#1004) (#1409)
- [修正] 器なしペインの busy を close 確認 / GUI 判定 / agent_running へ届けた (#1367) (#1396)
- [ドキュメント] visible_lines_filled の「行末が全角」の取りこぼしを限界として固定した (#1389) (#1395)
- [リファクタ] 読み手のいない「行に全角が在るか」の旗を落とした (#1388) (#1394)
- [改善] terminal-core のテストの穴 4 件を埋め、罫線つき入力欄の誤判定を直した (#1390) (#1393)
- [修正] IPC 由来のレイアウト変更のあと 1 フレーム強制描画するようにした (#1370) (#1392)
- [修正] NFD の結合文字が画面テキストから落ちるのを 3 経路まとめて直した (#1387) (#1391)
- [修正] PDF のリンク注釈と提案チップにスキーム検査を通した (#1376) (#1386)
- [修正] clippy が単体形と workspace 形で違う lint を見る取りこぼしを塞いだ (#1383) (#1384)
- [ドキュメント] 全選択 Cmd+A の効く先を実態へ直し番犬で拘束した (#1362) (#1382)
- [修正] セルフテスト 3 項目の固定予算を状態待ちへ寄せ、番犬を状態読みへ広げた (#1353 / #1364) (#1381)
- [修正] 実 PTY の fixture を待つテストを状態待ちへ寄せた (#1308) (#1380)
- [修正] 蓋閉じ継続の記録に所有者を持たせ原子書き込み + fail-loud にした (#1373) (#1379)
- [修正] Windows の URL 起動から cmd.exe を外し ShellExecuteW へ寄せた (#1371) (#1378)
- [修正] exe::find が npm シムの裸スクリプトを PATHEXT より先に返さないようにした (#1372) (#1377)
- [修正] 狭い実行ペインで折り返した exit マーカーを拾えるようにした (#651) (#1369)
- [改善] 承認カードの command を「承認を求めている操作」から始める (#633) (#1368)
- [改善] 衝突で CI の run が作られない状態を待たずに名指しで案内する (#1365) (#1366)
- [ドキュメント] PWA e2e の CI 追加時間を 2 run の実測幅へ直した (#1357) (#1363)
- [修正] 器を持たないペインも sleep guard の busy に数えるようにした (#372) (#1360)
- [修正] GUI 経路の close が workers.yaml へ発生源つきで closed を記録するようにした (#775) (#1359)
- [改善] ログイン失効を接続断・上限とは別種として検知する (#757) (#1354)
- [改善] PWA の Playwright e2e を CI へ載せ、実行手順を README とコマンド表に置いた (#1357) (#1361)
- [ドキュメント] コピー行の「選択なしなら Ctrl+C を送信」を実測した実態へ直し、番犬で拘束した (#1349) (#1358)
- [ドキュメント] 承認カード e2e 3 本が #1089 で修正済みであることを実測で確定した (#632) (#1355)
- [ドキュメント] 作業ログを起動時ロードの予算へ戻した (#1312) (#1356)
- [修正] テスト本体が作る使い捨て dir をスコープで消える器へ寄せた (#1312) (#1345)
- [ドキュメント] 作業ログに #1347 を追記し、予算超過を解消した (#1351)
- [改善] 2 秒 tick の全ペイン フルスナップショット 2 本を末尾窓へ寄せた (#1301) (#1346)
- [修正] merge 後のリモートブランチ削除を merge-pr.sh 自身で閉じた (#1347) (#1348)
- [ドキュメント] progress.md に #1316 を追記し、予算超過を解消した (#1316) (#1350)
- [ドキュメント] remote.rs の transport doc を #1038 後の実態へ直した (#1332) (#1341)
- [ドキュメント] docs の MCP ツール数 / CLI コマンド数を実装に合わせ、件数と網羅性を番犬で拘束した (#1316) (#1334)
- [改善] 要件番号の一意性とコードからの参照の実在を番犬で固定した (#1336) (#1338)
- [ドキュメント] docs サイトの取り残し 3 ページを実挙動へ合わせた (#1317 #1322 #1323) (#1335)
- [改善] PR の CI 完了待ちを共通スクリプトへ寄せ、checks 登録前の merge を止めた (#1333) (#1337)
- [修正] WorkerStatusCtx のテスト構築に input_style を足して main の all-targets ビルドを直した (#1343) (#1344)
- [ドキュメント] README のリモート transport と tako --help の説明を実態へ直した (#1318 #1321) (#1331)
- [修正] 実行拒否ゲートを Some(false) に締めて claude で常に開く穴を塞いだ (#1295) (#1329)
- [修正] 入力欄の AI ゴースト提案を「人の下書き」と読まないようにした (#1297) (#1330)
- [ドキュメント] AI 向け規約ファイルの取り残しを実態へ揃えた (#1320 #1324 #1319) (#1327)
- [修正] ゾンビ pid テストの「2 秒以内に返る」を機構の観測値へ替えた (#962) (#1310)
- [改善] AI 自動命名の claude 呼び出しから MCP サーバーを外した (#758) (#1311)
- [修正] [Windows] psmux の conf を tmp → rename で差し替えるようにした (#1314) (#1326)
- [修正] config_io の tmp 名を書き込みごとに分けて同一プロセス内の競合を止めた (#1313) (#1328)
- [修正] ペインへの TERM / COLORTERM 注入を最後の無条件上書きへ寄せた (#946) (#1325)
- [改善] 新規 worktree で PWA の dist が無くても cargo build が通るようにした (#1309) (#1315)
- [修正] send_input の queued 応答が前回の決着済み送達の顛末を名乗らないようにした (#1292) (#1306)
- [修正] シェル統合の状態ファイルの tmp 名を書き込みごとに分けて同一プロセス内の競合を止めた (#638) (#1304)
- [修正] cargo test の pid ごとの data dir を終了時と次回起動時に掃くようにした (#1296) (#1303)
- [ドキュメント] 実時間比較フレークの再現の作法を規約へ（#1208 は #1220 で修正済みと確認） (#1307)
- [修正] trust_auto_accept_e2e の tmux 起動失敗を診断で割れる形にして真因を直した (#1300) (#1305)
- [修正] peer 送達の「送ったかもしれない」を未達扱いにせず自動再送の二重投函を止めた (#1294) (#1302)
- [改善] [Windows] tako tmux cleanup --servers を psmux の器でも使えるようにした (#1282) (#1287)
- [修正] 会話ログの番号つき箇条書きがダイアログの選択肢に混ざらないようにした (#1293) (#1299)
- [修正] no_personal_data 番犬が gitignore 済みの未追跡ファイルで落ちないようにした (#1035) (#1298)
- [改善] codex / agy の背景作業つき入力待ちの判定可否を MATRIX へ確定した (#1277) (#1288)
- [修正] osc7 系テストを状態待ちにして不着の原因が診断で割れるようにした (#1265) (#1290)
- [修正] 単体テストが実 agy / codex を起動して本番ホームへ書かないようにした (#1261) (#1289)

## [0.8.10] - 2026-09-10

Nightly patch release (automated). Changes since v0.8.9:
夜間パッチリリース（自動）。v0.8.9 以降の変更:

- [修正] ~ 始まりのパスを cmd+クリックで開けるようにした (#1283) (#1286)
- [修正] 隔離セルフテストの事前信頼が本番 ~/.claude.json へ書かないようにした (#1253) (#1257)
- [機能追加] 解説動画をスライド主軸へ作り直し、X 向けショートを追加した (#1081 / #1284) (#1285)
- [改善] 本番でも SIGTERM で layout を保存して終了するようにした (#777) (#1256)
- [修正] [Windows] psmux の後始末に期限をつけて器のリークを止めた (#1271) (#1281)
- [修正] ui_text の言語依存テストを言語固定の下で比較させフレークを止めた (#1274) (#1280)
- [修正] 背景シェルが残る worker でも空の入力欄が出ていれば idle と判定するようにした (#1273) (#1279)
- [修正] [Windows] #1199 の検証ブロックを本来の関数へ移して cargo test のコンパイルを直した (#1264) (#1276)
- [改善] 直接ペインのスクロールバック上限を設定可能にした (#818) (#1275)
- [修正] 背景シェルが残る idle ペインへ send_input が無音で届かない問題を直した (#1259) (#1272)
- [修正] [Windows] psmux の永続化 e2e を状態待ちにして間欠失敗を止めた (#1114) (#1270)
- [修正] ssh 自動追加の見送りログを同一プロセスで 1 回だけにした (#1258) (#1269)
- [修正] tmux_backend のマウスレポートテストを状態待ちにしてフレークを止めた (#1252) (#1268)
- [修正] claude の Teach auto mode ダイアログを select として検知して respond できるようにした (#1263) (#1267)
- [ドキュメント] 解説動画の収録開始条件を 3 つに定義した (#1081) (#1266)
- [修正] CLI の --help が実装とずれていた 2 か所を正本から引く形に直した (#1248) (#1262)
- [修正] 信頼ダイアログの自動承諾がハイライトを見ずに Enter を送って claude を終了させる問題を直した (#1236) (#1260)
- [改善] 送達後に実行を断られた worker を完了と誤読しないようにした (#1034) (#1249)
- [修正] .agent の md にコンフリクトマーカーが commit されたら CI で落ちる番犬を足した (#1246) (#1255)
- [ドキュメント] agy のページで「--」が em ダッシュに変換されていたのを直した (#992) (#1254)
- [機能追加] 再起動後の復元で codex / agy も会話ごと戻るようにした (#1238) (#1245)
- [修正] 多重化が無いプラットフォームで無言の SSH 成功が畳まれないのを直した (#1137) (#1242)
- [ドキュメント] agent 別のセットアップガイドと縮退の明記を足した (#992) (#1251)
- [改善] #571 e2e が本番の事前信頼エントリを残さないようにした (#1022) (#1250)
- [修正] 番号なし・選択肢 2 つの信頼ダイアログを検知して respond できるようにした (#1223) (#1235)
- [修正] main の progress.md に混入したコンフリクトマーカーを除去した (#1247)
- [修正] remote_files のテストの約 1/350 フレークを直した (#1229) (#1244)
- [改善] テスト由来の事前信頼エントリの掃除口を用意した (#1030) (#1243)
- [改善] agy に実況 JSONL の一次シグナルを与え、完了検知を claude 同等にした (#1033) (#1241)
- [修正] cargo test が本番の data dir と HOME 配下の設定へ書かないようにした (#944) (#1232)
- [機能追加] tako setup のゼロスタート導入を codex / agy へ拡張した (#989) (#1239)
- [修正] Markdown プレビューが UTF-8 BOM を剥がさず先頭行の見出しを潰す問題を直した (#1202) (#1240)
- [機能追加] codex / agy worker から tako の MCP を呼べるようにした (#986) (#1237)
- [修正] 再起動後の claude resume が「起動途中の未検出」で自壊していたのを直した (#1076) (#1230)
- [修正] [Windows] マトリクスの tako_welcome / tako_ui_mode の過小申告を実挙動へ直した (#1204) (#1233)
- [修正] [Windows] UI のキー表記を正本経由にして Windows で実際のキーを出すようにした (#1203) (#1219)
- [修正] respond が生きているペインへ in-process 経路で届くようにした (#1200) (#1226)
- [ドキュメント] README に Windows のインストール手順を足した (#1206) (#1225)
- [修正] 一覧付与のコスト検査を実時間比較から量へ替え、番犬を tests 全体へ広げた (#1220) (#1227)
- [修正] リサイズでペインの cwd が起動時ディレクトリへ巻き戻るのを直した (#1199) (#1212)
- [修正] tako list の backend_windows を右パネルの表示状態から切り離した (#1191) (#1224)
- [機能追加] ターミナルのパスリンクに cmd+右クリックのコンテキストメニューを付けた (#1182) (#1215)
- [ドキュメント] 生成中ドットのプローブが指すセルフテスト項目番号を 134 へ直した (#1012) (#1221)
- [機能追加] 隔離・テストの tmux サーバーを所有者の生死で安全に回収できるようにした (#1192) (#1217)
- [修正] tmux resize --reset が実際に window サイズを戻すようにした (#1186) (#1218)
- [改善] 導入計画の権限説明を platform で出し分けた (#925) (#1216)

## [0.8.9] - 2026-09-09

Nightly patch release (automated). Changes since v0.8.8:
夜間パッチリリース（自動）。v0.8.8 以降の変更:

- [修正] tmux kill / resize の既定ソケットを list と揃え、生エラーを包んだ (#1190) (#1213)
- [改善] 区間を飛ばしたまま完成品を作らないようにした (#1081) (#1214)
- [改善] ホーム解決と `~` 短縮の入口をワークスペース全体で 1 本に寄せた (#893) (#1209)
- [修正] tmux open で取り込んだセッションが永久に掃除されない問題を根治した (#1188) (#1211)
- [改善] 解説動画の「かんたん表示」章を手順型デモへ差し替えた（11 区間 + 収録経路） (#1081) (#1184)
- [修正] codex の背景ターミナル待ちを idle + プロンプト未達と誤検知しないようにした (#1015) (#1198)
- [修正] 取り込みペインの tmux window を tako から選べるようにした (#1185) (#1201)
- [修正] Windows のメインスレッドのスタック予約量を宣言してセルフテスト項目 80 のクラッシュを根治した (#1133) (#1193)
- [修正] tmux cleanup が黙って何もしない形をやめ、--socket を実装した (#1187) (#1207)
- [修正] setup ディレクトリを data dir の境界へ寄せ、旧 Windows パスから自動移設した (#1019) (#1195)
- [修正] codex / agy の spawn に claude 語彙のモデル既定を渡さないようにした (#1013) (#1189)
- [修正] 解説動画のナレーションの読み間違いを全区間点検して直した（v4） (#1081) (#1183)
- [修正] セルフテストの tmux open 系の固定窓を状態待ち + 予算へ移送した (#1180) (#1181)
- [修正] 101c の引き継ぎ到達判定を後任の transcript から採るようにした (#1175) (#1179)
- [修正] 器つきペインの term-grid scroll を skip せず実測できるようにした (#1177) (#1178)
- [修正] 器つきペインの visual-test を完走させた（skip ではなく前提を作る側で直した） (#1173) (#1176)
- [修正] 実 claude e2e の待ちを固定窓から負荷追従の予算へ替えた (#771) (#1172)
- [修正] 器つきペインの visual-test カーソルラウンドを実測で切り分けて根治した (#1122) (#1174)

## [0.8.8] - 2026-09-08

Nightly patch release (automated). Changes since v0.8.7:
夜間パッチリリース（自動）。v0.8.7 以降の変更:

- [修正] セルフテスト項目 108 の高負荷フレークを窓ガードで根治した (#995) (#1170)
- [修正] 「追記ぶんだけ読む」の検査を実時間から読み出しバイト数へ替えた (#1167) (#1169)
- [ドキュメント] activeContext を起動時ロード予算（80 行）へ収め、2026-09-08 の実態へ更新した (#1139) (#1168)
- [修正] セルフテストの画面エコー待ちを固定窓から状態待ちへ寄せた (#1165) (#1166)
- [修正] セルフテストの高負荷フレーク 4 系統を状態待ちへ寄せた (#1153) (#1164)
- [修正] セルフテスト項目 102 の 25 桁ダイアログが検知できず 103 以降が走らない問題を根治した (#1162) (#1163)
- [修正] 仮想ディスプレイが列挙で空のとき、待たずにユーザーのメイン画面へ窓を開かないようにした (#1160) (#1161)
- [改善] master / solo の system prompt を起動時ロード予算の対象にして手順書へ分離した (#1154) (#1159)
- [修正] 夜間リリースを使い捨て worktree へ移し、共有ツリーを detached のまま放置しないようにした (#1136) (#1158)
- [ドキュメント] narrate.sh の音量段の説明を実装に合わせた（固定ゲインは #1156 で撤去済み） (#1081) (#1157)
- [改善] 解説動画のナレーションを VOICEVOX / ずんだもんへ差し替え、音量段を声に依存しない形へ直した (#1081) (#1156)
- [修正] 狭いペインの /model セレクタを選択肢ダイアログとして読めるようにした (#1143) (#1155)
- [改善] 解説動画の収録を常設の仮想ディスプレイ tako-vd へ移し、master 章を撮り直して v2 を合成 (#1081) (#1145)

### Changed

- **The master / solo system prompt is now under the startup load budget, and its
  procedures moved into on-demand guides** (#1154, follows #1139). After #1139 the
  largest remaining fixed cost at startup was the system prompt itself (the takodev
  profile generated 59,501 B ≈ 40.7k tokens), and a master is a long-lived session, so
  every master paid it before doing any work. The procedure detail — the per-event
  recovery table for monitoring, acceptance inspection, the worker prompt template, how
  to write a handoff — now lives in eleven guides fetched only when their trigger fires
  (`tako orchestrator guide <topic>`, MCP `tako_orchestrator_guide`); the prompt keeps
  the rules a master must always hold plus one line saying when to fetch which guide.
  **Not one character of the text was dropped** — each guide is byte-identical to the
  block it came from (only the prompt's own placeholders are resolved), and a watchdog
  compares the pre-move template in full against the new template plus every guide.
  The budget is 24 KB per prompt; when it is exceeded, `tako context-budget` reports
  **which block or appended file costs how many bytes**, so the fix is obvious (a user's
  own `prompt_blocks.append` is named by its file name). Measured: 59,501 B / 40.7k
  tokens → 32,626 B / 20.4k tokens for that profile, and the default blocks alone come
  to 21,072 B. A/B with `TAKO_1154_LEGACY=1`.
- **master / solo の system prompt を起動時ロードの予算の対象にし、手順を必要なときだけ
  引く形へ移した**（#1154。#1139 の続き）。#1139 のあと残っていた起動時の最大固定費は
  system prompt 自身（takodev プロファイルの生成物が 59,501 B ≒ 4.07 万トークン）で、
  master は長寿命セッションなので**何も作業しないうちに全 master がこれを払っていた**。
  手順の詳細（monitoring のイベント別対処表・acceptance の手順・worker prompt テンプレート・
  引き継ぎの書き方など）は 11 本の手順書へ移り、**引く条件が満たされたときだけ**取得する
  （`tako orchestrator guide <topic>` / MCP `tako_orchestrator_guide`）。prompt には
  「常に握っておく規則」と「いつどれを引くか」の 1 行だけが残る。
  **本文は 1 文字も捨てていない** — 各手順書は移送前のブロックと byte 一致で
  （prompt 自身のプレースホルダだけ解決する）、移送前テンプレート全文と
  「新テンプレート + 全手順書」の突き合わせを番犬が拘束する。
  予算は 1 本あたり 24 KB。超えたときは `tako context-budget` が
  **どの block / どの追記が何バイトか**を出すので直す先が分かる
  （ユーザー自身の `prompt_blocks.append` はファイル名で名指しする）。
  実測: そのプロファイルで 59,501 B / 4.07 万トークン → 32,626 B / 2.04 万トークン、
  既定 blocks 単体では 21,072 B。A/B は `TAKO_1154_LEGACY=1`。

## [0.8.7] - 2026-09-07

Nightly patch release (automated). Changes since v0.8.6:
夜間パッチリリース（自動）。v0.8.6 以降の変更:

- [修正] 仮想ディスプレイを Main にしたままにしない / 同名の増殖で止まる / 孤児の後片付けは実行条件を満たすまで拒否する (#1150) (#1152)
- [改善] プロファイルのリミット後自動復帰を master / solo 本人と後任 master にも配る (#1140) (#1151)
- [機能追加] 検証用 GUI をユーザーのメイン画面に出さない: 常設の仮想ディスプレイへ逃がす (#1141) (#1149)
- [改善] worker ペイン 1 枚に最小幅を保証し、割る spawn は別タブへ出す (#1132) (#1148)
- [修正] 狭いペインで折り返された選択肢ラベルを結合してから構造を組む (#1131) (#1144)
- [ドキュメント] AGENTS.md のコマンド表を .agent/commands.md へ分離する (#1139) (#1146)
- [機能追加] 起動時ロードの予算 tako context-budget: 計測・自動修正・規約の機械強制 (#1139) (#1142)
- [修正] tako が `claude auth login` を起こさない: 実機で 1 日 46 本まで積み上がった孤児を根治 (#1129) (#1135)
- [修正] 切断理由が折り返しで割れても認証系だと分かる: 鍵の失敗を打ち直さない / Windows 実機セルフテストが初完走 (#1127) (#1138)
- [ドキュメント] YouTube 解説動画の台本・収録・合成パイプライン (#1081) (#1126)

### Added

- **Startup load budget: `tako context-budget`** (#1139). Everything an agent
  force-loads at startup — the global guide, `AGENTS.md` and its `@import` chain,
  the master / solo system prompt, handoff files — is now measured against numeric
  limits. `tako context-budget` reports bytes / lines / estimated tokens / budget /
  reason per item; `tako context-budget fix` automatically folds old work-log entries
  into `progress-archive.md`, one line each. The fix is idempotent, never rewrites or
  summarises text, and refuses to write unless the total entry count is preserved
  (the full text stays in git history). Overruns that need a human decision come back
  as `proposals` with the concrete next step. Available as MCP `tako_context_budget`
  (action `check` / `fix`), and checked in CI by a watchdog that runs the same
  judgement function on this repository's own work log.
  Measured trigger: master was spending 31% of its context (~310k tokens) before doing
  any work, 180k of which was an `@import`ed work log grown to 332 entries / 407 KB
  over three months, because the existing rule only *suggested* archiving.
- **起動時ロードの予算 `tako context-budget`**（#1139）。エージェントが起動した瞬間に
  強制ロードするもの（グローバル指示・`AGENTS.md` と `@import` チェーン・master / solo の
  system prompt・引き継ぎ）を数値の上限と突き合わせる。`tako context-budget` が項目ごとに
  bytes / 行 / 概算トークン / 予算 / 超過理由を返し、`tako context-budget fix` が作業ログの
  古いエントリを `progress-archive.md` へ 1 行ずつ自動で移す。**冪等・本文の要約も改変も
  しない・移送で総エントリ数が合わなければ書き込まない**（全文は git 履歴に残る）。
  人間の判断が要る超過は直し方つきの `proposals` として返る。MCP `tako_context_budget`
  （action = check / fix）と 1:1 で、CI の番犬が**同じ判定関数**でこのリポジトリ自身の
  作業ログを検査する。
  きっかけの実測: master が何も作業しないうちにコンテキストの 31%（約 31 万トークン）を
  使っており、その 18 万トークンは 3 か月で 332 エントリ / 407 KB に育った `@import` 済みの
  作業ログだった（既存の規約はアーカイブを**提案**するだけだったため守られなかった）。

### Changed

- **Profile-level auto-resume after usage limits now covers the master / solo session
  itself** (#1140, extends #822). A profile's `limit_resume: true` used to reach only
  the workers spawned from it, so when the master itself hit a usage limit everything
  stayed stopped until a human noticed. It now also applies to the pane started by
  `tako master` / `tako solo`, to the successor master created by
  `tako orchestrator handoff`, and to a session restarted with the conversation carried
  over. All those paths go through one resolver, and the setting only ever turns the
  flag **on** — a pane you enabled by hand is never silently turned off when its role is
  re-applied. `tako orchestrator profiles show` now returns two effective values
  (`resolved_master_limit_resume` for the session itself, `resolved_limit_resume` for
  workers); the worker resolution order (spawn argument → profile → off) is unchanged.
  A/B with `TAKO_1140_LEGACY=1`.
- **プロファイル既定のリミット後自動復帰が master / solo 本人にも効くようになった**
  （#1140。#822 の拡張）。従来 `limit_resume: true` が届くのは**そのプロファイルから
  spawn した worker だけ**だったので、master 自身が上限で止まると人が気づくまで
  全部止まったままだった。`tako master` / `tako solo` で立つ本人のペイン・
  `tako orchestrator handoff` で立つ後任 master・会話を引き継いだセッション再起動にも
  同じ既定が配られる。3 経路とも 1 本の解決関数を通り、配るのは **ON にする方向だけ**
  （人が手で有効にしたペインを role の貼り直しで黙って OFF へ戻さない）。
  `tako orchestrator profiles show` は実効値を 2 本返す
  （本人 = `resolved_master_limit_resume` / worker = `resolved_limit_resume`）。
  worker 側の解決順（spawn 引数 → プロファイル → 無効）は不変。A/B は `TAKO_1140_LEGACY=1`。
  併せて、**claude 2.1.258 自身にも上限解除後の自動続行がある**ことを実物調査で確定し
  （ダイアログ無しで arm し、解除時刻 + 30〜90 秒で自分へ継続プロンプトを投げる。
  ただし同じプロセスが生きているあいだだけで、`esc` / `Ctrl-C` / 手入力の送信 / `/clear` /
  会話の resume / プロセス終了で解除される）、`tako agent-support` の
  `limit_autocontinue_upstream` として根拠つきで宣言した（codex / agy には無い）。

- The work-log budget (5 work days / 20 entries / 3 lines each / 12 KB, 90-day archive
  retention) is now generated from a single source of truth into the three places tako
  ships regulations, and a test pins them to the table so the numbers cannot drift.
  `.agent/roadmap.md` is no longer `@import`ed (it is a backtick reference now).
- 作業ログの予算（5 作業日 / 20 エントリ / 各 3 行 / 12 KB・アーカイブ保持 90 日）を
  正本の表から生成し、tako が配る規約 3 か所へ埋め込んで一致をテストで固定した。
  `.agent/roadmap.md` は `@import` をやめてバックティック参照にした。
- `AGENTS.md` is now a one-line-per-command index (104 KB → 25 KB); the long notes,
  measurements, pitfalls and A/B env vars moved verbatim into `.agent/commands.md`,
  which is read on demand instead of on every turn.
- `AGENTS.md` を 1 行 1 コマンドの索引に絞った（104 KB → 25 KB）。長い注記・実測・罠・
  A/B の env はそのまま `.agent/commands.md` へ移し、毎ターンではなく必要なときだけ読む。

- **Verification GUIs no longer open on the user's screen** (#1141). [macOS] Isolated
  launches (`TAKO_ISOLATED=1`), the GUI self-test and the visual test now open on a
  standing virtual display (default name `tako-vd`) without any extra flag; any display
  can be selected with `TAKO_DISPLAY=<name | uuid | index>`. Create the display with
  `scripts/lib/virtual-display.sh ensure` (idempotent, and deliberately has no delete
  command). A missing display never blocks startup: tako falls back to the default screen
  and records the reason plus the candidate list in persist.log, and where the window
  actually landed is readable from `display_placement` in `tako_check_health`. Normal
  launches are unaffected. Escaping to another Space is not an alternative: GPUI stops
  drawing a fully hidden window (#470), so the target has to be a real display to the OS.
- **検証用 GUI をユーザーのメイン画面に出さない**（#1141）。[macOS] 隔離起動
  （`TAKO_ISOLATED=1`）・セルフテスト・visual-test の窓は、指定が無くても常設の仮想
  ディスプレイ（既定名 `tako-vd`）へ開く。面は `TAKO_DISPLAY=<名前 | UUID | index>` でも
  選べる。用意するのは `scripts/lib/virtual-display.sh ensure`（冪等・**消す機能は
  持たない**）。指定が外れても起動は止まらず、理由と候補が persist.log に 1 行残り、
  どこへ置いたかは `tako_check_health` の `display_placement` で読める。**通常起動の
  挙動は変わらない**。別 Space へ逃がすのでは代わりにならない（GPUI は窓が完全に隠れると
  描画を止める = #470）ので、退避先は OS から実ディスプレイとして見える面が要る。

## [0.8.6] - 2026-09-05

Nightly patch release (automated). Changes since v0.8.5:
夜間パッチリリース（自動）。v0.8.5 以降の変更:

- [修正] 実行ペインをユーザーの対話シェル環境で起こし、失敗しても消さない (#1031) (#1134)
- [修正] ペイン幅で折り返された上限の見出しを結合してから判定する (#1123) (#1130)
- [修正] git が返すリポジトリルートの区切りを OS の表記へ寄せる: セルフテスト項目 135 が Windows で落ちる問題を根治 (#1102) (#1128)
- [修正] ctx% の取得元を「画面 → transcript → none」の 3 層にして ctx% 依存機能を復活させる (#1021) (#1125)
- [機能追加] 設定画面のプロファイルタブに起動フォルダ（cwd）の行を追加する (#1119) (#1121)
- [修正] visual-test の terminal-grid が器つき / スケール 1 で落ちる 2 つの前提穴を根治 (#943) (#1120)
- [改善] 器へ書くバックエンド設定を能力で出し分け、psmux の設定警告 4 行を消す (#974) (#1118)

## [0.8.5] - 2026-09-04

Nightly patch release (automated). Changes since v0.8.4:
夜間パッチリリース（自動）。v0.8.4 以降の変更:

- [修正] remote scrollback を器の境界へ寄せ、ペイン ID も解決する (#972) (#1116)
- [修正] handoff の後任 master を前任と同じフォルダで起動する + profiles set --cwd (#1055 / #1056) (#1117)
- [修正] visual-test の 3 節が全節実行から呼ばれていない問題を根治 (#948) (#1110)
- [修正] Windows で古い claude の警告バナーが出ない問題を根治: 実行中プロセスのパス解決を境界へ (#936) (#1115)
- [修正] 器の同一性をソケット名の推測に頼らず明示する: セルフテスト項目 60 が特定の socket 名で落ちる問題を根治 (#1105) (#1113)
- [機能追加] codex / agy の「時間では解けない利用阻害」も同じ 1 本で検知する (#1107) (#1112)
- [修正] コマンド型の受け入れゲートを sh -c 決め打ちからシェル境界へ寄せる (#935) (#1111)
- [機能追加] 時間で解けない利用阻害 6 分類 / 8 文言を UsageLimit とは別の WorkerErrorKind として検知する (#1106) (#1109)
- [修正] Windows の SSH ペインが無言で死ぬ: 接続多重化を能力でゲートし、255 以外の失敗も理由を出す (#1090) (#1098)
- [修正] Windows で `canonicalize` の verbatim prefix が OSC 7 経路の cwd を壊す問題を根治 (#970) (#1101)
- [修正] プレビュー編集の自動保存が CLI / MCP の編集で発火しない問題を根治 (#973) (#1104)
- [修正] visual-test の全節実行が flicker で必ず落ちる問題を根治: 節が自分で場面を作る (#1083) (#1103)
- [修正] PWA e2e の承認カード 3 件が main で失敗する問題を根治: モックと assert を #425 の現行契約へ (#1089) (#1100)
- [修正] `You're out of usage credits` 系の別テンプレートを検知し、日付つきの解除時刻を丸めない (#1096) (#1099)
- [修正] セルフテスト項目 41 / 41b を $PROFILE の配置から切り離す: 専用ペインで OSC 7 / 133 を完結させる (#1091) (#1095)
- [機能追加] リモート刷新 柱3-F/G: スマホからのファイル編集と SSH 先のファイル操作 (#1084) (#1085) (#1097)
- [修正] 組織クレジット上限の見出しを検知できず自動復帰が発火しない問題を根治 (#1093) (#1094)
- [修正] Windows 実機の GUI セルフテスト完走を復旧: 壁 2 つ（OSC 7 の状態待ちと画面のリテラル期待）を潰す (#1092)
- [機能追加] リモート刷新 柱2-H: スマホから SSH の切り替え / 新規接続 (#1080) (#1087)
- [機能追加] リモート刷新 柱1: PWA から Claude 公式へ送り出す + スマホから master 起動 (#1077) (#1078) (#1088)
- [機能追加] リモートからファイルを見る・保存する API と PWA のファイルビュー (#1079) (#1086)
- [修正] visual-test の remote-tree 節を #1041 の RemoteFolder へ追従 + feature 付き lint を CI へ (#1072) (#1082)

## [0.8.4] - 2026-09-03

Nightly patch release (automated). Changes since v0.8.3:
夜間パッチリリース（自動）。v0.8.3 以降の変更:

- [ドキュメント] activeContext を 9/3 の 7 PR 着地後の現在状態へ更新 (#1075)
- [機能追加] リモート刷新 柱1: Remote Control のプロファイル opt-in + session URL の 1:1 公開 (#1068) (#1069) (#1070)
- [機能追加] エージェントペインの右クリックに「会話を引き継いだ再起動」2 種を追加 (#1067) (#1074)
- [改善] Windows の PerMonitorV2 マニフェストを自己検査つきの不変条件にする（#1063 は計測の錯覚だった） (#1071)
- [改善] 明示的に開いたリモートフォルダをツリー先頭へ + そのホストへターミナルを自動接続 (#1041) (#1066)
- [修正] Windows で GUI モードのスターターへ到達できない問題（切替導線の 2 穴）を根治 (#1058) (#1065)
- [機能追加] setup の依存導入を案内止まりから実行代行へ: Windows の Claude Code 自動インストール + 失敗時のエージェント引き継ぎ + macOS の任意依存その場導入 (#1057) (#1064)

### Changed / 変更

- **[改善] [Windows] PerMonitorV2 マニフェストを自己検査つきの不変条件にする (#1063)**
  #1063「レイアウトがウインドウより 1.22 倍広く組まれ、タブバー右端・ウインドウ操作ボタン・
  ステータスバーが画面外に出る / クリック位置が同じ倍率でずれる」を実機（Windows 11・
  表示スケール 125%）で調べたところ、**製品側の欠陥は無かった**。症状は調査に使った
  ヘルパースクリプトが DPI 非認識だったことによる錯覚で、DPI 非認識のプロセスでは
  `GetWindowRect` / `SetCursorPos` が**物理 ÷ 表示倍率**を返すのに `CopyFromScreen` は
  **物理のまま**返るため、保存された「スクリーンショット」が縮小ではなく**クロップ**になり
  右 1/5 と下 1/5 が画像から消えていた（同じ瞬間の A/B で再現。crop 仮説 99.87% 画素一致 /
  縮小仮説 75.42%）。PerMonitorV2 で測り直すと client 1920x1020・グリッド 198 桁 x 9.5253px
  = 1886px で 34px 余っており、右端の 4 ボタンも下部ステータスバーも見えていて実クリックにも
  反応する。ただし前提となる PerMonitorV2 マニフェストは tako のコードではなく **gpui の
  既定フィーチャ**に乗っているだけで、落ちても「ぼやけるだけで一見動く」うえ macOS では
  再現しない。そこで不変条件として明示した: 実測する境界
  （`tako_core::platform::dpi`）+ 起動時の申告 + MCP `tako_check_health` の `dpi_awareness` +
  セルフテスト項目 139（実機）+ 番犬（macOS でも走る）。計測の道具も
  `scripts/windows/measure-window.ps1` として同梱し、**PerMonitorV2 を宣言できなければ
  実行を拒否する**ようにした。
  Investigated #1063 (Windows layout appearing ~1.22x wider than the window, clicks landing
  off by the same factor) on real hardware at 125% scale and found **no product defect**: the
  numbers came from DPI-unaware helper scripts, where `GetWindowRect` is virtualised but GDI
  screen capture is not, so the saved screenshot was a *crop* of the real window rather than a
  scaled copy. Re-measured per-monitor-aware, the terminal grid (198 cols x 9.5253 px = 1886 px)
  fits the 1920 px client area, and the right-edge buttons and status bar are both visible and
  clickable. The PerMonitorV2 manifest that makes this true comes from a gpui default feature
  rather than tako's own code, so tako now asserts it explicitly: a `platform::dpi` boundary,
  a startup diagnostic, `dpi_awareness` in the `tako_check_health` MCP tool, self-test item 139 on Windows,
  and a watchdog that runs on macOS. `scripts/windows/measure-window.ps1` ships the correct
  measurement tool and refuses to run if it cannot declare per-monitor awareness.

### Added / 追加

- **[機能追加] エージェントペインの右クリックに「会話を引き継いだ再起動」2 種を追加 (#1067)**
  claude CLI は symlink の張り替えで更新されるので、長生きのセッションは起動時の旧バイナリを
  握り続ける（#498 の stale 警告）。**会話を 1 文字も失わずにプロセスだけ建て直す**
  「会話を保って再起動（CLI 更新）」と、#749 の自動ハンドオフを人の操作で起こせる
  「引き継ぎを書かせて再起動」（master のみ）をペインの右クリックへ置いた。
  AI からは `tako session-restart [--mode harness|handoff]` / MCP `tako_session_restart`
  （**引数なしは下見**で、できること + できない理由を返すだけ）。旧プロセスは
  **落ちたのを確かめてから** resume の行を送るので、動いている TUI の入力欄へ流れ込まない。
  会話 ID を解決できないときは**プロセスに触らずに断る**。#498 の張り直しボタンも同一実装へ寄せた。
  Agent panes now offer two "restart while keeping the session" actions in the context menu:
  rebuilding just the CLI process and resuming the same conversation (the one-click fix for a
  stale `claude` binary), and asking a master to write a handoff before a fresh session takes
  over. Exposed as `tako session-restart` / `tako_session_restart`; with no arguments it only
  reports what is possible and why. The old process is confirmed dead before the resume line is
  typed, and the restart is refused outright when the conversation id cannot be resolved.

## [0.8.3] - 2026-09-02

Nightly patch release (automated). Changes since v0.8.2:
夜間パッチリリース（自動）。v0.8.2 以降の変更:

- [修正] 追跡ドキュメントの本番機ホスト名・tailnet ID・IP をプレースホルダへ (#1060) (#1061)
- [ドキュメント] リモート大刷新の先行調査: Claude 公式 Remote Control への委譲は成立する (#1059)

## [0.8.2] - 2026-08-30

Nightly patch release (automated). Changes since v0.8.1:
夜間パッチリリース（自動）。v0.8.1 以降の変更:

- [ドキュメント] 8/29 並行 8 本の progress 追記 + activeContext を規約サイズへ圧縮 (#1054)
- [改善] 自己検査を持たない daemon の serve_ok: null に理由を添える (#1049) (#1053)
- [修正] remote が「起動中」を名乗ったまま tailnet から見えない問題を根治 (#1049) (#1051)
- [修正] セルフテスト項目 111 の番兵と実 claude の使用率の衝突で確定失敗する問題を根治 (#1048) (#1052)
- [修正] ネット断で SSH のペイン・タブ・リモートフォルダを失わず回線復帰で自動再接続する (#1040) (#1050)
- [ドキュメント] #1038 の作業履歴を progress へ追記 (#1038) (#1047)
- [修正] アプリ内アップデートで Dock のピン留めが外れる問題を根治 (#1042) (#1046)
- [修正] remote の中継先をループバック TCP へ寄せて全リクエスト 502 を根治する (#1038) (#971) (#1044)
- [機能追加] Finder からターミナルペインへの D&D でパスを挿入する (#1043) (#1045)
- [修正] 検索のヒット位置が小文字化でバイト長が変わる文字でずれる問題を根治 (#1016) (#1039)
- [機能追加] ファイルツリーに git ステータスの色分けとバッジを出す (#1009) (#1037)
- [ドキュメント] 3 CLI の北極星測定レポートを追加 (#983) (#975) (#1036)
- [ドキュメント] docs 全体に実画面のスクリーンショットを入れる（22 図 / 12 ページ）(#1027) (#1032)

### Fixed / 修正

- **[修正] `tako remote` が「起動中」を名乗ったまま tailnet から見えなくなる問題を根治 (#1049)**
  根因は serve 設定の消失ではなく、**tako が話しかける tailscaled（= ノード）が起動後に
  入れ替わる**ことだった（実測: GUI 版 Tailscale の LocalAPI 発見ファイル
  `/Library/Tailscale/ipnport` が作り直された瞬間に、CLI の既定探索の相手が standalone から
  GUI 版へ切り替わり、serve を張ったノードとは**別のノード**を読んで `No serve config` に
  見えていた。公開 URL 側が入れ替わると本当に到達不能になる）。daemon は serve を張った
  相手を固定し、公開した URL のノード名と毎回照合して追従するようにした。後始末
  （daemon 終了 / `tako remote stop`）も同じ相手を通るので、**本物の serve 設定を
  消し残さない**。
  Fixed `tako remote` reporting `running` while being unreachable from the tailnet. The
  root cause was not a vanishing serve config but tako talking to a *different*
  tailscaled: on macOS the CLI's default discovery switches between the sandboxed GUI
  Tailscale and a standalone `tailscaled` whenever the GUI's LocalAPI discovery file is
  recreated, so tako read (and cleaned up) serve on the wrong node. The daemon now pins
  the tailscaled it published through and re-resolves it by node name.

- **[修正] `tako remote` が全リクエスト 502 になる問題を根治: serve の中継先を
  ループバック TCP へ (#1038) (#971)**
  daemon の待ち受けを `127.0.0.1:<エフェメラルポート>` にし、`tailscale serve` の
  中継先をそこへ向けた。macOS の GUI 版 Tailscale（システム拡張）はサンドボックスの
  ため **どの Unix domain socket も dial できず**、従来の `unix:` 中継では
  ts.net URL への全リクエストが 502 になっていた。Windows の tailscale は
  `unix:` の serve target を持たないため、同じ変更で `tako remote setup` の
  serve 設定（#971）も通るようになる。`TAKO_REMOTE_ENDPOINT=unix` で従来の
  Unix domain socket へ戻せる（standalone tailscaled のみの環境向け）。
  Fixed `tako remote` returning 502 for every request by proxying Tailscale Serve to a
  loopback TCP listener instead of a Unix domain socket. The macOS GUI Tailscale
  (system extension) is sandboxed and cannot dial any Unix socket, and Windows'
  tailscale has no `unix:` serve target at all (#971). Set
  `TAKO_REMOTE_ENDPOINT=unix` to keep the previous Unix-socket listener.

- [修正] [macOS] アプリ内アップデートのたびに Dock のピン留めが外れる問題を根治 (#1042)
  Dock のピン留めは `.app` への **file URL ブックマーク**（`com.apple.dock` の
  `persistent-apps[].tile-data.book`）で持たれ、CNID（inode）を優先して解決する。
  更新の適用は `/Applications/tako.app` を `tako.app.bak` へ**退避してから**新版を
  別 inode でコピーし、最後に退避先を削除していたので、**置き場が空いた瞬間**に
  追跡している側は「アプリが退避先へ移動した」としか読めず参照をそちらへ書き直し、
  最後の削除でその実体が消えてピンが外れていた。
  差し替えを「隣へステージ → `renamex_np(RENAME_SWAP)` でアトミックに入れ替え →
  旧版を捨てる」へ変更し、**置き場が一度も空かない**形にした。標準的なバンドルでは
  `Contents/` だけを入れ替えるので **`.app` 自体の inode が変わらず**、ブックマークは
  張り直しすら要らない（実測: 修正前は置き場が空になるサンプルを毎回 1300〜1600 件
  観測し `isStale` が立つ / 修正後は 0 件で `isStale` は false のまま）。
  副次的に、入れ替えの手前で失敗しても旧アプリが消えなくなった。
  `scripts/build-app.sh --install` の `rm -rf` → `cp -R` も同じ形へ揃えた。
  併せて `tako update apply` / `apply-zip` の応答に `message` を追加し、どの手段で
  差し替えたか（`contents-swap` / `swap` / `fresh` / `move-aside`）を CLI / MCP から
  読めるようにした（従来は dispatch がメッセージを捨てていた）。
  Fixed the Dock pin being lost on every in-app update. The bundle is now staged next
  to its destination and swapped in atomically (`RENAME_SWAP`), so
  `/Applications/tako.app` is never momentarily absent; for standard bundles only
  `Contents/` is swapped, leaving the `.app` inode — and therefore the Dock's
  bookmark — untouched.

- [修正] 検索のヒット位置が小文字化でバイト長が変わる文字でずれる問題を根治 (#1016)
  プレビューの検索・置換（⌘F / `tako preview-search` / `tako_preview_search`）が、
  **小文字化した写しのバイト位置を元テキストの位置として使っていた**。小文字化は
  バイト長を変えうる（`İ` U+0130 は 2 → 3 バイト、`ẞ` U+1E9E は 3 → 2 バイト）ので、
  該当文字がファイルに 1 つあるだけで以降のヒットがずれ、**置換すると本文が壊れる**。
  実測では壊れるだけでなく**アプリごと落ちる**経路もあった（全置換で文字境界を割る
  `not a char boundary` panic / 終端が本文の範囲を超える out of bounds panic）。
  探索そのものは写しに対する高速な部分文字列探索のまま残し、見つかった位置を
  元テキストへ戻す形にした（戻せない位置 = 展開された文字の途中で始まる一致は返さない）。
  本文全体のバイト長が一致していても安全ではない（`İ` と `ẞ` が両方あると伸縮が
  打ち消しあって総和だけ一致し、途中の位置は食い違う）ため、総和は判断材料にしていない。
  同根の位置ずれがあったターミナルのリンク検出（`http://` / `https://` の走査）も同時に修正。
  Preview search / replace used byte offsets taken from a lowercased copy as offsets into
  the original text. Lowercasing can change byte length (`İ` U+0130 grows 2 → 3 bytes,
  `ẞ` U+1E9E shrinks 3 → 2), so a single such character shifted every later hit and
  corrupted the file on replace — and in some paths panicked the whole app. Matching now
  maps hits back to original-text offsets, and the same drift in terminal link detection
  is fixed too.

### Added / 追加

- **[改善] 自己検査を持たない daemon の `serve_ok: null` に理由を添えた (#1049)**
  tako を更新しても remote デーモンは動き続けるので、新しい CLI から見ると
  `serve_ok` が無説明の `null` になっていた。`serve_state: "unchecked"` と
  `serve_note`（理由 + 世代の見分け方 + 次の一手）を返す。**検査が無いだけで
  「壊れている」とは言わない**ので `degraded` は付かない。
  `tako remote status` now explains a `null` `serve_ok` (`serve_state: "unchecked"` plus a
  note) instead of leaving it unexplained: the running daemon predates the self-check, or
  `TAKO_1049_LEGACY=1` disabled it. It is not reported as `degraded`, because "not checked"
  is not "broken".

- **[機能追加] serve 設定の定期自己検査と自動復旧 (#1049)**
  daemon が 30 秒ごとに「serve が自分の到達先を向いているか」を確かめ、消えていれば
  張り直す（上限 5 回。連続 10 回健全なら予算が戻る）。**生きている別プロセスが :443 を
  持っていれば奪い返さず譲り**、ユーザーが自分で張った設定は触らない。直せないときは
  `tako remote status` / MCP `tako_remote_status` が `serve_ok: false` と
  `degraded`（理由 + 次の一手）を返す（`running` だけを名乗らない）。serve の増減は
  `<state_dir>/audit.log` へ **pid と実行ファイルつき**で記録されるので、次に消えたときに
  何が消したかを追える。A/B は `TAKO_1049_LEGACY=1`。
  The remote daemon now re-checks its Tailscale Serve configuration every 30 seconds and
  re-asserts it (bounded) when it disappears, never fighting a live peer and never
  touching a user-owned serve config. `tako remote status` / `tako_remote_status` report
  `serve_ok`, `serve_state` and a `degraded` reason with a next step, and every serve
  change is recorded in `<state_dir>/audit.log` with the pid and executable that made it.

- **[機能追加] `tako remote start` に起動時の自己疎通チェックを追加 (#1038)**
  serve を張った直後に ts.net URL へ 1 回だけ GET し、502（= 中継先へ届いていない）を
  検出したら理由と次の一手を出して起動を止める。「起動中を名乗るのに開けない」状態を
  作らない。401 / 403 は「届いている」証拠なので正常扱いにし、ネットワーク不達では
  断定しない。
  `tako remote start` now probes its own ts.net URL right after configuring serve and
  refuses to report success when the proxy cannot reach the backend (HTTP 502),
  printing the reason and the next step.
- **[機能追加] Tailscale の系統（GUI 版 / standalone）を選べるようにした (#1038)**
  macOS では 2 つの Tailscale が同時に動き、**別ノードとして二重登録**される。
  tako はどちらを使うか決め打ちせず、`tako remote setup` で選ばせる
  （非対話では「現にノード実体として応答している方」を選び根拠を返す）。
  選択は保存され、以後の `start` で使われる。切り替えは
  `tako remote setup --tailscale <auto|standalone>` / MCP `tako_remote_setup` の
  `answers.tailscale`、いまの状態は `tako remote status` の `tailscale_variant` と
  `warnings` で分かる。
  tako no longer hard-codes which Tailscale daemon to use when both the GUI app and a
  standalone `tailscaled` are running; it asks (or explains its non-interactive pick),
  remembers the choice, and surfaces the duplicate-node situation in
  `tako remote status`.

- [機能追加] **Finder からターミナルペインへファイルをドラッグ&ドロップするとパスが入る**
  ようにした (#1043)。Terminal.app / iTerm2 と同じ体験で、複数選択は空白区切り、空白・
  日本語・引用符を含むパスはシェル用にクォートされる（整形と送達はファイルツリーからの
  D&D（FR-3.13）と**同じ 1 経路**なので、直接ペインでも器（tmux）つきペインでも効く）。
  ドラッグ中はドロップ先のハイライトと結果ラベル（「パスを入力」「ここに分割して開く」）が
  出て、ペイン中央 = パス挿入 / 外周 = その方向へ分割してプレビューで開く、と使い分けられる。
  受け口自体は以前から在ったが、それを載せるオーバーレイの生成が**内部ドラッグでしか
  立たない状態**に依存していたため、外部（Finder）からのドロップではリスナーがそもそも
  描画ツリーに存在せず無反応だった。旧挙動へ戻す逃げ道は `TAKO_1043_LEGACY=1`
- [Added] **Dropping files from Finder onto a terminal pane now inserts their paths**
  (#1043), matching Terminal.app / iTerm2. Multiple files are separated by spaces, and
  paths containing spaces, non-ASCII characters, or quotes are shell-quoted. Formatting
  and delivery reuse the **same single path** as the file-tree drag & drop (FR-3.13), so it
  works both for direct panes and for panes backed by a container (tmux). While dragging,
  the drop target is highlighted with a result label, so you can choose between inserting
  the path (pane center) and splitting the pane to open a preview (pane edges). The drop
  handler itself already existed, but the overlay carrying it was only created for drags
  that started **inside** tako, so a drop from Finder never reached any listener. Set
  `TAKO_1043_LEGACY=1` to restore the previous behavior.
- [修正] ネット断で SSH のペイン・タブ・リモートフォルダを失わないようにし、
  回線復帰で自動的に繋ぎ直すようにした (#1040)

  **切断でタブが閉じてリモートが消える**という報告の経路を確定して根治した。切断そのもの
  ではペインは消えておらず、消していたのは tako が出していた案内のほうだった:
  ssh が落ちたペインは「Enter でこのペインを閉じます」と出して入力待ちで止まっており、
  **その案内どおり Enter を打つとペイン → タブ → そのタブに載っていたリモートフォルダが
  一度に消えていた**（実測 `before tabs=2 panes=2` → `after tabs=1 panes=1`）。この文面は
  「接続前の失敗」には正しいが「繋がったあとの切断」にも同じ画面が出るのが問題だった。

  - **消さない**: ssh が終わったペインは理由を画面に残したまま**ローカルのシェルへ戻る**。
    ペインもタブもフォルダも構造的に消えない
  - **自動再接続**: 一度でも繋がったペインは、切断を検知すると `ssh …` を打ち直す
    （バックオフ 2 / 5 / 10 / 20 / 30 / 30 秒・上限 6 回）。3 経路（split / tab / pane）
    とも切断後は同じ形なので実装は 1 本。**そのペインで打ち始めたら黙って降りる**。
    上限に達したら理由 + 次の一手（`ssh <host>` を実行）を出して静かに止まる
  - **フォルダと保留中の保存も自動復帰**: 切断した SSH フォルダは回線が戻ると自動で live
    へ戻り、切断中の保存（#966 の `pending`）も自動で押し出す
  - **master にも keepalive を渡すようにした**: ツリーでフォルダを開いていると SSH ペイン
    は ControlMaster に相乗りするが、その master に `ServerAlive*` が無く、**ブラックホール
    型の切断を 66 秒観測しても検知できずペインが無言で凍っていた**（実測）
  - **まっさらな環境での初回接続が必ず失敗していたのも直した**: `<data_dir>/ssh/` を作るのが
    ツリー側の経路だけだったため、最初に「リモート接続…」を使うと
    `unix_listener: cannot bind to path …: No such file or directory` で必ず落ちていた
  - 再接続の状態は `tako list` / `tako read` の `ssh_connect`（`reconnecting` / `gave_up` +
    `attempt` / `retry_in_secs` / `reason` / `next_step`）から読める

  Fixed SSH panes, tabs and remote folders disappearing when the network drops, and made
  tako reconnect on its own once the link is back. The panes were never closed by the
  disconnect itself — tako told the user to "press Enter to close this pane", and following
  that instruction closed the pane, its tab and the remote folders on it. Panes now fall back
  to the local shell instead, keep the reason on screen, and a pane that was connected at
  least once is retried automatically with backoff (6 tries) until the link returns; typing in
  the pane silently cancels it. Disconnected remote folders come back to life on their own and
  pending remote writes are pushed. Also added keepalive to the ControlMaster (a black-hole
  outage went undetected for 66s before) and fixed the very first SSH connection failing on a
  fresh install because `<data_dir>/ssh/` was never created.

## [0.8.1] - 2026-08-29

Nightly patch release (automated). Changes since v0.8.0:
夜間パッチリリース（自動）。v0.8.0 以降の変更:

- [修正] 送達の観測手段をマトリクスから引き、起動失敗の系統を網羅する (#983) (#1029)
- [改善] チャットの生成中ドットを有限回化する (#1012) (#1020)
- [修正] docs トップのヒーロー背景装飾が画面途中で矩形に切れる問題を根治 (#1026) (#1028)
- [改善] SSH の進行状況を可視化: 読み込み中のスピナーと接続待ちの表示 (#1010) (#1025)
- [修正] ファイルメニュー経路の SSH ペインでターミナルが立たない問題を根治 (#1023) (#1024)

### Added / 追加

- [改善] SSH の進行状況を可視化した (#1010)
  ① **リモートファイルの読み込み中はツリーの行に回る弧が出る**。GUI の「開く」は
  SFTP の取得を**背景**へ出すようにしたので（従来は UI スレッドで同期実行 =
  実測 1〜2 秒画面が固まり、そもそもスピナーを出す余地が無かった）、押した瞬間から
  終わるまでインジケータが出て、終わると消える。取得の失敗はこれまでどおり
  理由 + 次の一手 + 生の詳細で出る。CLI / MCP は従来どおり同期（#966 の切り分けと同じ）。
  ② **SSH ペインは接続開始から「<ホスト> へ接続中…」がヘッダに出る**。#1006 の 3 経路
  （現在タブの新ペイン / 新タブ / このペインを SSH 化）すべてに出て、**接続に失敗したら
  消えずに理由へ置き換わる**（クリックで閉じる）。判定は `tako_core::ssh_progress` の
  純粋関数で、材料はペインの画面と ControlMaster のソケットの有無だけ
  （プロセスは起こさない）。パスワードを聞かれた時点でも表示は畳む
  （沈黙が破れて画面に指示が出ているため）。
  どちらの状態も CLI / MCP から読める: `tako list` / `tako read` の `ssh_connect`、
  `tako remote-folder list` の `loading_files`。**絵文字は使わず**、
  回転は有限回で終わる（#945 / #1012 の「無限アニメーションを作らない」に従う）。

  ① The file tree now shows a spinning arc next to a remote file while it is being fetched.
  The GUI fetch moved to the background (it used to run synchronously on the UI thread —
  measured 1–2 s of frozen UI, which left no room to show progress at all), so the
  indicator appears the moment you click and disappears when the fetch finishes. CLI/MCP
  stay synchronous. ② SSH panes now show "Connecting to &lt;host&gt;…" in the pane header from
  the moment the connection starts, for all three open targets, and on failure the chip is
  **replaced by the reason** instead of vanishing (click to dismiss). Both states are
  readable from the CLI/MCP (`ssh_connect` in `tako list` / `tako read`, `loading_files` in
  `tako remote-folder list`). No emoji, and the rotation is finite (per #945 / #1012).

### Fixed / 修正

- [修正] ファイルメニュー / パレットから開いた SSH ペインでターミナルが立たない (#1023)
  「ファイル→リモート接続」で出したペインは**ターミナルが出るまで待たされる**のに、
  ペイン右クリックの SSH 化は即出る、という非対称があった。原因は GUI 経路が
  `pending_attach`（dispatch が積む PTY 起動の依頼）を消化していなかったこと。
  IPC / MCP のループは毎回消化しているので、**次に来た CLI / MCP のリクエストで
  初めて PTY が立つ**（エージェントが動いていなければ立たないまま）。右クリック経路は
  既存シェルへ 1 行打つだけで PTY を作らないため、この待ちが無かった。
  隔離セルフテストで実測: 修正前は操作 3 秒後も `has_session=false`（起動依頼は積まれたまま）、
  修正後は操作直後に `has_session=true`（137ms）。同じ穴が開いていたツリー右クリックの
  「このフォルダで SSH ペインを開く」と、tmux パネルの「復帰」ボタンも直した。
  再発防止に番犬テスト（UI から dispatch を直接呼ぶ経路が PTY 起動を消化しているか）を追加。

  SSH panes opened from the File menu / palette showed no terminal for a long time, while
  the pane right-click ("Connect this pane via SSH…") was instant. The GUI path never
  drained `pending_attach` — the queue dispatch uses to ask for a PTY — so the terminal
  only started when the next unrelated CLI/MCP request happened to drain it (and never at
  all with no agent running). The right-click path types one line into the existing shell
  and creates no PTY, which is why it felt instant. Measured in the isolated self-test:
  before the fix `has_session=false` even 3 seconds after the action; after the fix the PTY
  is up immediately (137ms). The same missing drain in the file tree's "Open SSH pane here"
  and the tmux panel's "restore" button is fixed too, and a watchdog test now guards it.

## [0.8.0] - 2026-08-28

Nightly minor release (automated). Changes since v0.7.10:
夜間マイナーリリース（自動）。v0.7.10 以降の変更:

- [機能追加] setup でエージェントごとのモデル一覧を実取得して選べるようにする (#1002) (#1014)
- [改善] claude agents --json の起動コストを削る: 前段ガード + 鮮度の用途分離 (#1011) (#1018)
- [ドキュメント] progress.md に #1006（SSH 接続の開き方 2 点）の記録を追記
- [改善] SSH 接続の開き方 2 点: ペインメニューからの SSH 化 + 既定を現在タブの新ペインへ (#1006) (#1017)
- [機能追加] 夜間リリースの次回バージョン予約: patch 固定をやめ minor / major を夜間発火に乗せる (#1005) (#1008)
- [改善] codex の利用上限を構造化データで扱い自動復帰を成立させる / agy の可否を実測で確定 (#985) (#1003)

### Changed / 変更

- [改善] SSH 接続の開き方を 2 点変えた (#1006)
  ① **ペインの右クリックメニューに「このペインでリモート接続…」を追加**。ホストを選ぶと
  そのペイン自体が SSH セッションになる（ペインもタブも増えず、ペイン ID も変わらない）。
  素のシェルのペインにだけ出る（全画面 TUI・実行中・AI エージェント・プレビューには出さない）。
  ② **ファイルメニュー「リモート接続…」の開き先を新タブから「いま開いているタブの新ペイン」へ**。
  CLI / MCP も同じ既定で、`--target split | tab | pane`（MCP は `target`）で選べる。
  併せて GUI 経路が dispatch を通るようになったので、#919 の契約（接続前バナー・
  ConnectTimeout・失敗の理由を画面に残す）がファイルメニュー経路にも効く。

  ① The pane context menu gains "Connect this pane via SSH…": picking a host turns that
  very pane into an SSH session — no new pane, no new tab, same pane ID. It only appears
  for plain shell panes (not full-screen TUIs, running commands, agent panes or previews).
  ② "Open Remote…" now opens a new pane in the current tab instead of a new tab. The CLI
  and MCP share the default and can choose with `--target split | tab | pane`. The GUI path
  now goes through the same dispatch, so the #919 guarantees (connecting banner,
  ConnectTimeout, failures staying on screen) finally apply to it too.

### Added

- [機能追加] `tako setup` がエージェントごとの**モデル一覧を実取得**して選べるようにした
  (#1002)。取得は各 CLI の一覧コマンド（**codex = `codex debug models`** / **agy = `agy models`**）で、
  codex はモデル別の effort 語彙とコンテキスト長まで並ぶ。**claude は一覧コマンドを持たない**
  （`claude models` はプロンプトとして解釈される）ので同梱のエイリアス（`opus` / `sonnet` /
  `fable`）を並べ、「実取得ではない」ことを明示する。取得の失敗は 5 種に分類して
  「理由 + 次の一手」を返す（未導入 = 導入コマンド / 未ログイン / 一覧コマンドが無い /
  コマンド失敗 / 書式が変わった）。一覧は `tako setup models [--agent <系統>] [--json]` /
  MCP `tako_setup_models` から読める。**対話ピッカーは `tako setup --review` だけ**で、
  標準 `tako setup` は質問ゼロのまま「いま何が選ばれているか + 変えたいときのコマンド」を
  出す。**1 番は常に「CLI の既定に任せる」**（tako はモデルを固定しない）。未導入の系統も
  選択肢に並び、選ぶと導入手順が返る。選択は既定プロファイルの model / effort へ
  ロック付きで書くので既存の設定は壊れない（master が別系統のときは master 側へ書かない）
- [Added] `tako setup` can now **fetch the real model list from each agent CLI** and let you
  pick one (#1002). The list comes from each CLI's own command (**codex = `codex debug
  models`**, **agy = `agy models`**); for codex it includes the per-model effort vocabulary
  and context window. **claude has no such command** (`claude models` is interpreted as a
  prompt), so tako offers its built-in aliases (`opus` / `sonnet` / `fable`) and says
  explicitly that this is not a live fetch. Failures are classified into five kinds with a
  reason and a next step (not installed — with the install command / not signed in / no list
  command / command failed / format changed). Read the list with `tako setup models
  [--agent <agent>] [--json]` or MCP `tako_setup_models`. **The interactive picker only runs
  under `tako setup --review`**; plain `tako setup` stays question-free and just prints what
  is selected plus the command to change it. **Option 1 is always "leave it to the CLI
  default"** — tako never pins a model for you. Agents that are not installed are still
  listed, and picking one returns install guidance. The choice is written to the default
  profile's model / effort under a lock, so the rest of your profile is untouched (and the
  master side is left alone when master runs a different agent).
- [機能追加] 設定画面（Cmd+, → プロファイル）の model 行からも同じ候補を選べるようにした
  (#1002)。「候補を取得」を**押したときだけ** background で一覧を取るので、タブを開く動作は
  今までどおり軽い（`agy models` はネットワーク取得で数秒かかる）。自由入力は残してある。
  agy の effort チップも同じ変更で出るようになった
- [Added] The settings screen (Cmd+, → Profiles) can pick from the same list on its model row
  (#1002). The list is fetched in the background **only when you press "Fetch options"**, so
  opening the tab stays as fast as before (`agy models` does a network round-trip that takes
  seconds). Free-text entry is still available. agy's effort chips now appear too.
- [機能追加] agy の worker へも `--effort` を渡すようにした (#1002)。`agy models` が挙げる
  全モデルで `--effort low|medium|high` が受理されることを実測した（表示名の `(High)` 等は
  モデル側の設定で `--effort` とは別物）。旧挙動は `TAKO_1002_LEGACY=1`
- [Added] agy workers now receive `--effort` as well (#1002). Measured that
  `--effort low|medium|high` is accepted for every model `agy models` reports (the `(High)`
  suffix in a display name is a property of the model, not the `--effort` flag). Set
  `TAKO_1002_LEGACY=1` for the previous behaviour.

## [0.7.10] - 2026-08-27

Nightly patch release (automated). Changes since v0.7.9:
夜間パッチリリース（自動）。v0.7.9 以降の変更:

- [改善] codex worker の状態監視を claude 同等へ: 構造化ソース + 弱マーカーの agent 別分離 (#984) (#1000)
- [修正] 非 claude agent の spawn の無言死を塞ぐ: CLI の実在をペイン作成前に確かめる (#983) (#999)

### Fixed

- [修正] codex / agy / claude の CLI が入っていない環境で worker を spawn すると、tako が
  構造化された失敗を 1 つも出さずに「成功」と報告していた問題を修正 (#983)。ペインには
  `command not found` が出るだけ、送達検査は「実行された」までしか見ず、`prompt_delivery` も
  claude 以外は `n/a` だったため、**spawn は成功したと言われたのに worker が何もしない**
  状態（無言死）になっていた。**ペインを作る前に**実行ファイルの実在を確かめ、無ければ
  理由 + 次の一手（公式の導入コマンド・参考 URL・`tako setup` の案内）を返す。
  失敗しても空ペインもレジストリの active も残らない。解決した実行ファイルは spawn 応答の
  `agent_path` に載る。同じ検査は `tako master` / `tako solo` / 引き継ぎの後任 master /
  コンフリクト解消エージェントにも入っている
- [Fixed] Spawning a worker when the agent CLI (codex / agy / claude) is not installed no
  longer reports success while nothing happens (#983). Previously the assembled command was
  piped straight into the shell, so the pane just showed `command not found`: the delivery
  check only verifies that *something* ran, and `prompt_delivery` returns `n/a` for
  non-claude agents — a silent death. tako now checks that the executable exists **before
  creating the pane** and, when it is missing, returns the reason plus the next step (the
  official install command, a reference URL and a pointer to `tako setup`). No empty pane
  and no active registry entry is left behind, and the resolved executable is reported as
  `agent_path` in the spawn response. The same check guards `tako master`, `tako solo`, the
  successor master created by a handoff, and the conflict-resolver agent

## [0.7.9] - 2026-08-27

テスト版。**初めて macOS と Windows の配布物が同じリリースに揃う**節目のリリース。
これまで Windows 版の配布物は実機でしか作れず、実機が落ちていると macOS 版だけが出る
「片肺リリース」になっていた（v0.7.8 までが実際にそう）。配布物の生成を GitHub Actions の
windows ランナーへ寄せ、リリースは両 OS が揃って初めて成立する形にした。

Test release. The first release where **macOS and Windows binaries ship together**. Until
now the Windows artifacts could only be produced on physical hardware, so whenever that
machine was offline the release went out macOS-only (which is what actually happened through
v0.7.8). Artifact generation now runs on a GitHub Actions windows runner, and a release is
only considered complete when both platforms are attached.

### Added / 追加

- [機能追加] リリースの macOS / Windows 同時化 (#965)
  タグを push すると windows ランナーがインストーラー exe とポータブル zip を作り、
  同じ Release へ添付する。`scripts/release.sh` はその添付を待ってからリリースノートを
  実アセットで作り直すので、ダウンロード表・**動作要件**・Windows 手順・Known limitations が
  揃った状態で公開される。片方の OS しか無いリリースは終了コード 3 で検出し、
  `scripts/release.sh --check-assets [tag]` でいつでも検査できる。夜間パッチリリースも
  同じ経路を通る。
  Pushing a tag now builds the Windows installer and portable zip on a windows runner and
  attaches them to the same Release. `scripts/release.sh` waits for that attachment before
  regenerating the release notes from the real assets, so the download table, **system
  requirements**, Windows install steps, and known limitations are all present when the
  release goes public. A release with only one platform's assets is reported as exit code 3,
  and `scripts/release.sh --check-assets [tag]` can audit any published release. The nightly
  patch release takes the same path.
- [機能追加] リモートファイルの編集・保存を SFTP の書き戻しで開放 (#966)
  Opened up editing and saving remote files through SFTP write-back.
- [機能追加] `tako setup` / `setup-mcp` が codex・agy にも tako の MCP を登録する (#979)
  `tako setup` and `setup-mcp` now register tako's MCP server with codex and agy as well.
- [機能追加] ペインの ssh を検知してリモートフォルダを自動追加し、ツリーの見た目を統合 (#976)
  Panes running ssh are detected so the remote folder is added automatically, and the tree
  now looks the same as a local one.

### Fixed / 修正

- [修正] タブバーのスクロールが効かない問題を根治（occlude した要素からホイールを中継する） (#961)
  Fixed the tab bar refusing to scroll horizontally (wheel events are now relayed from
  elements that occlude the scroll area).
- [修正] [Windows] スターター / welcome のコマンド投入を方言と送達確認つき経路へ寄せる (#899)
  The starter and welcome buttons did nothing on Windows; the command is now written through
  the shell-dialect and delivery-confirmed path.
- [修正] [Windows] タブの AI 自動命名が走らない問題を根治（claude の解決を実行ファイル探索の境界へ） (#722)
  AI tab naming never ran on Windows because the claude lookup went through a login shell.
- [修正] [Windows] ファイル操作を是正: 完全削除をごみ箱移動へ + エクスプローラー表示・既定アプリ (#617)
  "Move to trash" permanently deleted files on Windows; it now goes to the Recycle Bin, and
  reveal-in-Explorer / open-with-default-app are wired up.
- [改善] 実行中タブのドット脈動を有限回にしてフレーム要求の恒久化を止める (#945)
  The running-tab dot animation kept requesting animation frames forever, holding CPU.
- [修正] シェルスクリプトで変数の直後に全角文字が続く箇所を機械検出する番犬を追加 (#965)
  `$var（` は bash が全角のバイトを変数名へ取り込んで `set -u` で即死するが `bash -n` では
  見つからない。`scripts/` 配下の .sh を走査するテストを常設し、潜在していた 1 件も直した。
  Added a watchdog test that scans every `.sh` under `scripts/` for `$var` immediately
  followed by a multi-byte character (bash absorbs those bytes into the variable name and
  dies under `set -u`, and `bash -n` cannot see it). One latent occurrence was fixed.

### Changed / 変更

- [修正] codex のサンドボックス解除を明示 opt-in へ（既定でバイパスしない） (#981)
  Sandbox bypass for codex is now explicit opt-in instead of always-on.

- [ドキュメント] [Windows] 対応マトリクスの未実測 47 件を実機で消し込み、未実測 0 件へ (#937)
  Cleared all 47 unverified entries in the platform support matrix on real Windows hardware.

## [0.7.8] - 2026-08-25

Nightly patch release (automated). Changes since v0.7.7:
夜間パッチリリース（自動）。v0.7.7 以降の変更:

- [修正] タブを切り替えた瞬間の端末リサイズを根治: 裏タブのペインを「表に出たときの寸法」へ合わせる (#932) (#958)
- [修正] 端末の行の字の大きさもペインのフォントサイズへ追従させる (#947) (#957)
- [修正] フォントサイズ変更が表示中タブ以外のペインへ届かない問題を根治 (#647) (#467) (#952)
- [機能追加] tako sessions を器なし構成でも動かす: 検出の二段構えと境界経由のペイン列挙 (#728) (#467) (#956)
- [修正] UI ストール診断の誤認を正し、端末取り込み経路を計測対象に入れる (#643) (#467) (#954)
- [修正] IME を壊す「入力ハンドラ未登録のフレーム」を作らない (#623) (#467) (#953)
- [修正] docs のコードブロックで帯と本体の接合部が分離して見える問題を根治 (#950) (#955)
- [修正] IME 未確定文字列の大きさを変換先ペインのフォントサイズへ追従させる (#940) (#949)
- [機能追加] 静止画面のちらつきを機械検証する visual-test 節を新設 (#932) (#942)
- [修正] tako-app を release で GUI サブシステムへリンクし、無音死を防ぐ (#586) (#467) (#941)
- [ドキュメント] README を再構成 + Homebrew 導入手順とドキュメントサイトへの導線を追加 (#939)
- [改善] 対応マトリクスを実測根拠つきで棚卸し + docs「Windows 対応状況」ページ (#591) (#938)

### Fixed

- [修正] タブを切り替えた瞬間に端末がリサイズされる問題を根治（裏タブのペインを
  「表に出たときの寸法」へ合わせる）(#932)。#647 は非表示ペインへ**セル寸法**の変更を
  届けるようになったが、使う領域が「最後に描かれたときの領域」だったため、
  ウィンドウ寸法・サイドバー幅・バナーの出入りといった**幾何の変更**は届かず、
  そのタブを表に出した瞬間に初めてリサイズ = SIGWINCH が飛んでいた（中の TUI が
  画面を作り直すので切り替えのたびに描画が乱れる）。実測: 裏 116x37 / 表 88x33 →
  表に出した瞬間 88x33 へ変化していたのが、追従後は最初から 88x33 で
  **切り替えの瞬間に 1 度も変わらない**
- [Fixed] Terminals no longer resize at the moment you switch tabs (#932). #647 started
  pushing *cell size* changes to off-screen panes, but it used each pane's last rendered
  rect, so *geometry* changes (window size, sidebar width, banners) never reached them:
  the pane was resized — sending SIGWINCH into the running program — exactly when its tab
  was brought to the front. Off-screen panes now derive the rect they will get when shown,
  through the same single code path used for the visible tab.

## [0.7.7] - 2026-08-24

Nightly patch release (automated). Changes since v0.7.6:
夜間パッチリリース（自動）。v0.7.6 以降の変更:

- [修正] スターター / welcome のコマンド投入を方言と送達確認つき経路へ寄せる: Windows で押しても何も起きない問題 (#899) (#467) (#931)
- [修正] コマンド解決を実行ファイル探索の境界へ寄せる: Windows で tako / claude / tmux が常に見つからない問題 (#898) (#467) (#929)
- [修正] public リポの現行コードから実ユーザー名・実ホームパスを除去 + 再発防止の番犬を新設 (#927) (#928)
- [修正] install_plan の期待値を計画そのものから作る: セルフテスト項目 119（#868）が Windows で止まる問題 (#920) (#467) (#926)
- [機能追加] リモートからフォルダを開く（SSH 先のワークスペース化）+ 接続失敗の無言化を根治 (#919) (#65) (#924)
- [機能追加] 設定ファイルのスキーマ変更を常に自動マイグレーションにする + 未対応箇所の棚卸しと是正 (#916) (#923)
- [機能追加] handoff をプロジェクト単位へ再設計し旧形式を自動移行する（後任へ渡すのは管轄分だけ） (#922)
- [修正] file URI のドライブレター規則を境界へ一本化: セルフテスト項目 116（#835）が Windows で止まる問題 (#913) (#467) (#921)
- [修正] PowerShell の PATH ブロックが非 ASCII のパスで $PROFILE を壊す問題（#868 / #525） (#890)

## [0.7.6] - 2026-08-23

Nightly patch release (automated). Changes since v0.7.5:
夜間パッチリリース（自動）。v0.7.5 以降の変更:

- [修正] 器が拒否する符号化ペイロードを作らない: セルフテスト項目 101（#749）が Windows で止まる問題 (#906) (#467) (#914)
- [機能追加] ドキュメントサイトに OGP / Twitter Card を追加: ページごとの OG 画像 (#911) (#912)
- [修正] 器つきペインへの送達で非 ASCII が落ちる問題を根治: 打鍵ではなく器の注入口へ入れる (#907) (#467) (#910)
- [修正] スリープ防止ポップオーバーの文言も呼び名で出し分ける: Windows に「Mac」が残る問題 (#905) (#467) (#909)
- [修正] セルフテスト項目 100（#737）を Windows で通す: 器へ打ち込まずファイル駆動 + シェル片は -EncodedCommand (#903) (#467) (#908)
- [修正] 設定画面のスリープ防止タブを能力ベースの表示へ: Windows で macOS 前提の案内が出る問題 (#727) (#467) (#904)
- [修正] tmux の完全一致ターゲットを 1 つの境界へ寄せる: psmux で tako tmux kill が効かない問題 (#866) (#467) (#902)
- [修正] セルフテストが PTY へ書く Enter を CR へ寄せる: 項目 94 が Windows で必ず止まる問題 (#897) (#467) (#901)

## [0.7.5] - 2026-08-22

Nightly patch release (automated). Changes since v0.7.4:
夜間パッチリリース（自動）。v0.7.4 以降の変更:

- [修正] セルフテストのペイン起動コマンドを方言境界へ寄せる: 項目 93 が Windows で必ず止まる問題 (#889) (#467) (#900)
- [修正] ウィンドウ 0 枚の無音終了を根治: 寿命の方針を tako が持つ (#872) (#895)
- [ドキュメント] 作業文脈を #766 完了後の状態へ更新 (#766) (#467) (#894)
- [修正] 器が OSC を素通ししない環境へシェル統合の側路を入れる (#766) (#467) (#891)
- [修正] ホーム解決を paths::home_dir へ一本化する: Windows で `~/` のリンクが効かない問題を根治 (#870) (#467) (#892)
- [修正] PTY へ渡す argv を「1 語 = 1 引数」で届ける: 空白入り cwd でペインが即死する問題を根治 (#884) (#467) (#887)
- [ドキュメント] login_shell_sees が意図的な unix 専用であることをコードに書く（#868 / #877） (#888)
- [修正] 器へ渡す内側コマンドの第 1 語を「引用符の要らない 1 語」にする (#881) (#467) (#886)
- [ドキュメント] 作業文脈を #877 完了後の状態へ更新 (#877) (#467) (#883)
- [修正] agents 走査を子プロセス境界へ寄せる: Windows で必ず失敗していた問題を根治 (#877) (#467) (#882)
- [修正] 実行ペインの起動コマンドをシェル方言境界へ寄せる: Windows で PTY が立たない問題を根治 (#875) (#467) (#879)
- [ドキュメント] #873 の完了記録と並行作業の作法を残す (#873) (#880)
- [リファクタ] シェル方言の判定を ShellDialect に一本化する (#873) (#878)
- [修正] セルフテストの打ち込むコマンドを方言対応にする: Windows のカバレッジ 0 → 項目 92 まで (#865) (#876)
- [修正] エージェント起動コマンドの env 前置きをシェル方言へ寄せる (#867) (#467) (#874)
- [機能追加] tako setup のゼロスタート対応: Claude CLI 未導入の環境から一発で始められるようにする (#868) (#871)
- [修正] Windows 移植スライス 7b: 起動コマンドの送達確認 (#640) (#467) (#869)
- [機能追加] Windows 移植スライス 7: PowerShell シェル統合を main へ移植 (#467) (#855)
- [ドキュメント] スライス 9 マージ後の現在状態へ activeContext を更新 (#467) (#864)
- [機能追加] Windows 移植スライス 9: スリープ防止 / 蓋閉じ継続 / ポート検知 (#467) (#863)
- [修正] セルフテスト項目 110（#803）が高負荷で落ちる原因を測定側で根治 (#858) (#862)
- [機能追加] Windows 移植スライス 5: ウィンドウコントロール + in-window メニューバー (#467) (#860)
- [ドキュメント] #853 の作業履歴を progress.md へ追記 (#859)
- [修正] セルフテストが注入した会話を定期更新が消して #725 項目が詰まる問題を根治 (#853) (#857)
- [機能追加] Windows 移植スライス 4: 入力系（キーボード / IME / フォント / コンソール窓抑止）を main へ移植 (#467) (#852)
- [機能追加] Windows 移植スライス 6: インストーラー / 配布系を main へ移植 (#467) (#851)
- [機能追加] Windows 移植スライス 3: IPC を named pipe 対応にする (#467) (#850)
- [機能追加] Windows 移植スライス 2b: ConPTY の文字コードと copy mode ゲート (#467) (#849)
- [機能追加] Windows 移植スライス 2a: 永続化の器（psmux）を main へ移植 (#467) (#848)
- [機能追加] Windows 移植スライス 1: platform 境界の基盤を main へ移植 (#467) (#845)
- [機能追加] リミット後の自動復帰をプロファイル既定で spawn worker へ適用 (#822) (#846)
- [改善] ビルド出力の .app が Launch Services に重複登録されるのを根治 (#837) (#844)
- [修正] セルフテストのクォート漏れで #600 系が本番 data dir だと確定失敗する問題を根治 (#833) (#843)

## [0.7.4] - 2026-08-19

Nightly patch release (automated). Changes since v0.7.3:
夜間パッチリリース（自動）。v0.7.3 以降の変更:

- [修正] Web ビューペインのちらつきを根治 (#838) (#839)

## [0.7.3] - 2026-08-18

Nightly patch release (automated). Changes since v0.7.2:
夜間パッチリリース（自動）。v0.7.2 以降の変更:

- [機能追加] Finder の「このアプリケーションで開く」で新しいタブが開く (#835) (#836)

## [0.7.2] - 2026-08-16

Nightly patch release (automated). Changes since v0.7.1:
夜間パッチリリース（自動）。v0.7.1 以降の変更:

- [改善] チャットビューの行数比例リークを仮想化で根治 (#830) (#834)
- [改善] ウィンドウ close の失敗を発生源つきで記録する (#828) (#832)
- [修正] ライブリロードの位置保持検査が空振りしていたのを直す (#826) (#831)
- [修正] Markdown プレビューの行数比例リークを仮想化で根治 (#826) (#829)
- [改善] 取り込み経路の支配項（イベント配送）を削減 (#816) (#827)
- [修正] コードプレビューの行数比例リークを仮想化で根治 (#821) (#825)
- [改善] PTY reader の 1 MiB スタックバッファを根治 (#817) (#823)
- [改善] 構文セットを使っている間だけ載せる (#815) (#824)
- [機能追加] 利用上限後のペイン単位の自動復帰 (#813) (#820)

## [0.7.1] - 2026-08-15

Nightly patch release (automated). Changes since v0.7.0:
夜間パッチリリース（自動）。v0.7.0 以降の変更:

- [ドキュメント] v0.7.0 リリースの作業記録を反映

## [0.7.0] - 2026-08-15

安定版。v0.6.0 以降にテスト版チャンネル（夜間パッチ v0.6.1〜v0.6.11）で検証してきた
変更をまとめて安定版として提供する。柱は 3 つ。**ターミナルを初めて触る人でも使える
GUI ライク表示モード**（スターターと claude の会話ビュー）、**描画コストの大幅削減**
（同じ画面を出すのに使う CPU をおよそ 1/4〜1/3 まで落とし、ついでに長年の描画バグを
根治した）、**AI 連携の底上げ**（コマンド提案カード・master の自動引き継ぎ・worker への
確実な指示送達・設定のデバイス間共有）。Windows は引き続き移植の基盤のみで、配布物は
macOS のみ。

Stable release. Consolidates everything validated on the test channel (nightly patches
v0.6.1 through v0.6.11) since v0.6.0. Three pillars: a **GUI-like display mode** that makes
tako usable without knowing a terminal (starter cards and a real conversation view for
Claude panes), a **large cut in rendering cost** (roughly a quarter to a third of the CPU
for the same screen, plus root fixes for long-standing drawing bugs), and **stronger AI
integration** (command suggestion cards, automatic master handoff, reliable instruction
delivery to workers, and configuration sharing across devices). Windows remains groundwork
only; binaries are still macOS-only.

### Highlights / ハイライト

- **GUI ライク表示モード — ターミナルを知らなくても使える** (#691, #694, #702, #715, #716, #717, #718, #719, #720, #725, #737, #739, #745, #746)
  `tako ui-mode gui`（タブバーのボタン / ⌘K パレット / MCP からも）で、何も動いていない
  ペインが「AI チームに任せる / AI と 1 対 1 で話す / コマンド入力へ」の 3 ボタンになり、
  claude と対話中のペインは**会話ビュー**になる。会話ビューはモデル名・状態・コンテキスト
  残量バー・Markdown 描画・ツール / 思考の折りたたみ・入力欄・スラッシュコマンドボタン・
  承認カードを備え、本文はドラッグで選択して ⌘C でコピーできる（発話をまたいで選択可能。
  発話ごと・コードブロックごとのコピーボタンもある）。入力欄は claude TUI の入力行の
  **ミラー**なので、Enter / Shift+Enter・IME・画像ペースト・ゴースト提案が TUI と完全に
  一致し、表示を切り替えても状態がズレない。ペインを作った直後は「準備中…」で覆い、
  direnv のログや起動途中の画面を見せない。**表示レイヤだけの切り替え**で、PTY・tmux
  セッション・実行中プロセスには一切影響しない。
  *A display mode that makes tako usable without terminal knowledge. Idle shell panes turn
  into three buttons ("let an AI team handle it" / "talk with one AI" / "go to the command
  line"), and panes running Claude become a **conversation view** with the model name,
  status, a remaining-context bar, Markdown rendering, collapsible tool/thinking blocks, an
  input box, slash-command buttons, and approval cards. The body is selectable and
  copyable with ⌘C across message boundaries, with per-message and per-code-block copy
  buttons. The input box is a **mirror of Claude's own TUI input line**, so Enter,
  Shift+Enter, IME composition, image pastes, and ghost suggestions behave identically and
  never drift when you switch modes. Freshly created panes are covered by a "preparing"
  screen instead of showing direnv logs and startup noise. This is a **presentation layer
  only** — PTYs, tmux sessions, and running processes are untouched.*
- **描画コストの大幅削減 + 長年の描画バグの根治** (#782, #786, #787, #801, #803)
  端末グリッドを行ごとの div スタックから専用の描画要素へ置き換え、ペイン本体・ペイン
  ヘッダ・各種クロームをそれぞれ独立したキャッシュ単位に切り出し、見えていないペインの
  出力では再描画しないようにした。実測で、裏タブが毎秒 200 行を出し続ける状況の CPU は
  22.3% → 2.6%、17 タブ表示中は 36.65% → 8.94%、1 フレームあたりの命令数は実務的な
  文字密度で 15.68M → 6.42M（−59%）。この置き換えの過程で、**下線（SGR 4）や ⌘ホバーの
  下線が 1 ピクセルも描かれない** (#797)、**全角文字が続く行で最大 1 セルぶん左へ詰まる**
  (#798) という 2 つの実バグも同時に消えた。行の高さをセル高に合わせたので、`g` や `y` の
  下が切れることもなくなっている。
  *Replaced the terminal grid (a stack of per-row divs) with a dedicated element, split the
  pane body, pane header, and chrome into independent cache units, and stopped repainting
  for output from panes you cannot see. Measured: CPU while a background tab prints 200
  lines/second went from 22.3% to 2.6%; with 17 tabs open, 36.65% to 8.94%; instructions per
  frame at realistic text density from 15.68M to 6.42M (−59%). The rewrite also eliminated
  two real bugs: **underlines (SGR 4) and ⌘-hover underlines never drawing at all** (#797)
  and **rows of full-width characters drifting up to one cell to the left** (#798). Row
  height now matches cell height, so descenders are no longer clipped.*
- **AI が提示するコマンドをワンクリックで実行できる** (#666, #681, #703)
  AI が会話の中に書いたコマンドは、TUI の物理的な折り返しのせいでコピーすると壊れる。
  `tako show-command`（MCP `tako_show_command`）で提示されたコマンドは、**ターミナル領域を
  縮めて作った専用の帯**にカードとして出る（会話・入力欄・フッターと重ならない）。
  カードにはコピーと「新しいペインで実行」が付き、GUI モードの会話ビューでは Markdown の
  コードブロック風にインライン表示される。
  *Commands an AI writes into the conversation break when copied, because the TUI wraps them
  physically. `tako show-command` (MCP `tako_show_command`) presents them as a card in a
  **dedicated strip carved out of the terminal area**, so it never overlaps the conversation,
  input box, or footer. Each card offers copy and "run in a new pane"; in the GUI-mode
  conversation view it renders inline like a Markdown code block.*
- **AI 系設定を git 1 本でデバイス間共有** (#513, #793)
  `tako config init` / `link` / `push` / `pull`（MCP `tako_config_share` と 1:1）で、claude の
  グローバル指示（`CLAUDE.md` / snippets / commands / templates）と tako の宣言的設定
  （profiles / projects / accounts / local-rules / settings）を 1 つの git リポジトリで
  mac ⇔ Windows 共有する。共有対象は**ホワイトリスト**で、載っていないものは共有しない。
  秘匿情報（token / credentials / `.claude.json`）とマシンローカル状態（layout / sessions /
  workers / ペインログ）は構造的に除外し、ファイル単位で切れないもの（アカウントの
  `config_dir`・profile の `env`）はフィールド単位で落とす。絶対パスはホーム部分が `~` に
  正規化されるので、ホームの位置が違うマシン同士でも同じリポジトリを使える。`tako setup` は
  配線済みかどうかを検出して案内するだけで、**質問は増えない**。
  *Share your AI configuration across devices through one git repository: `tako config init`
  / `link` / `push` / `pull` (1:1 with MCP `tako_config_share`). It covers Claude's global
  instructions (`CLAUDE.md`, snippets, commands, templates) and tako's declarative settings
  (profiles, projects, accounts, local rules, settings). What gets shared is an
  **allow-list** — anything not in the catalog is never shared. Secrets (tokens,
  credentials, `.claude.json`) and machine-local state (layout, sessions, workers, pane
  logs) are excluded structurally, and parts that cannot be split by file (an account's
  `config_dir`, a profile's `env`) are stripped field by field. Absolute paths store the
  home prefix as `~`, so machines with different home locations can share one repository.
  `tako setup` only detects and explains it — no new questions.*
- **master が自分で引き継ぐ** (#749, #792)
  master のコンテキスト使用率が閾値（既定 60%。プロファイルごとに 50〜60% で設定可）を
  超えると、tako が master へ引き継ぎ開始を指示する（ユーザーの操作は不要）。master は
  引き継ぎファイルを最新化して後任を同じタブ・同じ role・同じプロファイルで立ち上げ、
  後任が引き継ぎファイルと実態を突き合わせ、**前任の入力欄にユーザーの未送達の指示が
  残っていないかを確認してから**前任ペインを閉じる。呼び出し自体は前任を閉じないので、
  後任の起動に失敗しても master を失わない。引き継ぎファイルは「知識（マシン非依存）」と
  「実行状態（このマシン限定）」の 2 節に分かれ、後任は前者を前提にしてよく後者は必ず
  実態で確認する（旧書式もそのまま読める）。`/compact` の自動実行は「話が通じなくなる」
  ため意図的に採らない。設定は `tako orchestrator profiles set <名前> --ctx-threshold 55` /
  `--auto-handoff false`（設定画面 → プロファイルでも同じ）。
  *When the master's context usage crosses a threshold (default 60%, settable per profile
  between 50% and 60%), tako tells it to hand over — no user action needed. The master
  refreshes its handoff file and starts a successor in the same tab with the same role and
  profile; the successor cross-checks the handoff against reality, verifies that no
  undelivered user instruction is sitting in the predecessor's input box, and only then
  closes the old pane. The call itself never closes it, so a failed successor launch cannot
  leave you without a master. Handoff files are now split into "knowledge (machine
  independent)" and "runtime state (this machine only)" — the successor may trust the first
  and must re-verify the second (old single-section files still work). `/compact` is
  deliberately not automated: it makes the conversation lose its thread.*
- **worker への指示が生成中でも取りこぼされない** (#790)
  claude worker への送達を 2 層にした。第 1 層は claude の Cross-Session Messaging
  （受信箱へ直送）で、画面解析もキー操作も伴わないため生成中でもキューに入って取りこぼさず、
  長文もバイト等価に 1 回で届く（実測 43,449 バイト）。使えない場合だけ従来のキー操作経路
  （貼り付け + 分離 Enter + 空検証）へ落ちる。対象は**エージェント管理下の worker 宛だけ**で、
  master への指示や承認の代行は従来経路のまま。
  *Instruction delivery to Claude workers is now two-layered. The first layer is Claude's
  Cross-Session Messaging (straight into the recipient's inbox): no screen scraping, no
  synthetic keystrokes, so messages queue correctly even mid-generation and long payloads
  arrive byte-for-byte in one shot (43,449 bytes measured). It falls back to the previous
  keystroke path only when unavailable. This applies **only to agent-managed workers** —
  instructions and approvals aimed at a master still use the old path.*
- **アップデートの見せ方を作り直した** (#616, #690)
  下部ステータスバーの表示を廃止し、上部の通知カード（× で閉じるとそのバージョンは以後
  通知しない）と専用画面（現在 / 最新バージョン・チャンネル・配布系統・配布物・
  リリースノート・「今すぐ更新」）に分けた。リリースノートは Markdown で描画され
  （見出し / 表 / リスト / コード / 引用）、リンクは ⌘+クリックで既定ブラウザへ。
  *Reworked how updates surface: removed the status-bar entry in favour of a dismissible
  top notification card (dismissing hides that version for good) and a dedicated screen
  showing current and latest version, channel, install origin, assets, release notes, and
  an update button. Release notes render as Markdown (headings, tables, lists, code,
  quotes), with ⌘-click opening links in your default browser.*

### Added / 機能追加

- **GUI モードのスターターでプロファイルを選んで起動できる** (#739)
  プロファイルが 2 つ以上あるとき「AI チームに任せる」「AI と 1 対 1 で話す」のカード右端に
  **▾** が出て、一覧から選ぶと `tako master -<名前>` がシェルに入る。各項目には担当
  プロジェクト / 起動フォルダ / モデルの手がかりが付く。カード本体のクリックは従来どおり
  既定プロファイル（引数なし）の起動。あわせて会話ビューのヘッダに、コンテキスト使用率が
  80% を超えたときだけ**押せる**「/compact で会話を軽くする」ヒントが出る。
  *When you have more than one profile, the "let an AI team handle it" and "talk with one
  AI" cards get a **▾** on their right edge; picking from the dropdown writes
  `tako master -<name>` into the shell, with each entry hinting at its assigned projects,
  working folder, or model. Clicking the card itself still launches the default profile with
  no arguments. The conversation header also grows a clickable "shrink the conversation with
  /compact" hint once context usage passes 80%.*
- **Markdown プレビュー: リンクの ⌘+クリックとコードブロックのコピーボタン** (#680)
  `[text](url)` を ⌘+ホバーで下線表示し、⌘+クリックで既定ブラウザへ（**http / https のみ**
  開き、`javascript:` や相対パス・アンカーは拒否する）。コードブロックの右上には装飾なしの
  全文をクリップボードへ送るコピーボタンが常時出る。CLI `tako preview-link-list` /
  `preview-follow-link` / `preview-copy-code` と MCP も 1:1。
  *⌘-hover underlines `[text](url)` links and ⌘-click opens them in the default browser
  (**http/https only**; `javascript:`, relative paths, and anchors are refused). Code blocks
  get an always-visible copy button that copies the undecorated full text. Exposed 1:1 as
  `tako preview-link-list` / `preview-follow-link` / `preview-copy-code` and MCP tools.*
- **設定画面に「プロファイル」タブ** (#721)
  master / solo の起動プロファイルを GUI のフォームで編集できる（一覧・全項目編集・
  新規 / 複製 / 削除。`default` は削除不可）。書き込みは CLI・MCP と同じ経路を通るので、
  検証も排他制御もそのまま効く。
  *Edit master and solo launch profiles from a form in Settings (list, all fields, create /
  copy / delete; `default` cannot be deleted). Writes go through the same path as the CLI
  and MCP, so validation and locking apply unchanged.*
- **[macOS] 入力予測の確定キーを案内し、Tab でも確定できるようにした** (#614)
  予測（薄いゴースト）の直後に `[→ か Tab で確定]` を薄く出す（既定 10 回で自動的に消え、
  `tako autosuggest hint off` で恒久 OFF にもできる）。加えて**予測が出ていてカーソルが
  行末にあるときだけ** Tab が確定になり、それ以外の Tab は従来どおりの補完のまま
  （補完メニューの巡回も不変）。Tab 確定は `tako autosuggest tab off` で切れる。
  *Shows how to accept an input suggestion right where you are looking: a faded
  `[→ or Tab to accept]` hint after the ghost text (fades away after 10 command lines, and
  can be turned off permanently). Tab now also accepts — but only while a suggestion is
  shown and the cursor is at the end of the line, so ordinary Tab completion and
  completion-menu cycling are untouched.*
- **[macOS] Finder の「このアプリケーションで開く」に tako が出る** (#708)
  フォルダやファイルを tako で開けるようになった。
  *tako now appears in Finder's "Open With" menu for folders and files.*
- **worker の選択肢ダイアログを種別つきで扱えるようにした** (#748)
  ダイアログの検知を文言依存から**構造検知**（番号つき / 番号なしの 2 経路）へ一般化し、
  種別（permission / trust / bypass / usage limit / plan 確認 / 選択）を分類して
  `WORKER_DIALOG` イベントと `choice_dialog` フィールドで公開する。応答
  （`tako orchestrator respond`）は `--choice` を省略すると**送信せず選択肢の構造だけ返す**
  ので下見ができる。番号つきは番号キーだけで確定し、番号なしは矢印移動 + ラベル一致検証 +
  Enter。**ダイアログ表示中の `tako send` は選択肢つきのエラーで拒否される**（テキストが
  キー操作として食われ、数字が選択を確定させてしまうため）。
  *Dialog detection is now **structural** (numbered and unnumbered variants) instead of
  wording-based, and classified by kind (permission, trust, bypass, usage limit, plan
  confirmation, selection), surfaced through a `WORKER_DIALOG` event and a `choice_dialog`
  field. `tako orchestrator respond` without `--choice` returns the structure without
  answering, so an agent can look before it leaps. Numbered dialogs are confirmed with the
  number key alone; unnumbered ones move with arrows, verify the highlighted label, then
  press Enter. **`tako send` is refused while a dialog is up** (text would be eaten as key
  presses and digits would confirm a choice), with the available options in the error.*

### Changed / 改善

- **Markdown プレビューの全面的な品質改善** (#656)
  GFM のテーブルを罫線・ヘッダ帯・ゼブラ・列アライメント付きの表として描画し、見出し
  6 段・コード・インラインコード・引用のネスト・リストマーカー・チェックボックスの配色を
  作り直した。選択とコピーはセル単位で解決する。
  *GFM tables now render as real tables (rules, header band, zebra striping, column
  alignment), and the palette for all six heading levels, code, inline code, nested quotes,
  list markers, and checkboxes was rebuilt. Selection and copy resolve per cell.*
- **CPU を使わない待ち方へ** (#772, #779)
  stale binary 検知（メインスレッドを毎 tick 289〜323ms 専有していた）を 1 回の
  プロセススナップショットに束ねて背景へ出し、変化があったときだけ走査するようにした。
  sleep guard も同じスナップショットを共有し、`ps` の起動を 75 秒あたり 34 回から 3 回へ
  （約 91% 減）落とした。
  *Stale-binary detection (which occupied the main thread for 289–323ms every tick) now
  batches into a single process snapshot, runs in the background, and only rescans on
  change. Sleep guard shares that snapshot, cutting `ps` launches from 34 per 75 seconds to
  3 (about 91% fewer).*
- **リモート画面の情報設計と操作** (#615, #621)
  スマホ側のペイン選択画面を、**そのペインで今何が起きているか**が分かる設計に変えた
  （タブでのグループ化・状態ピル・チップ・実際の直近出力のプレビュー。従来は最も古い履歴の
  先頭を表示していた）。Mac 側のリモートカードはステータスバーのインジケータ直上に
  アンカーされ、起動 / 停止のトグルが付いた。
  *The phone-side pane picker now shows **what is actually happening in each pane** (tab
  grouping, status pills, chips, and a preview of the latest output — it used to show the
  top of the oldest history). On the Mac, the remote card is anchored directly above its
  status-bar indicator and carries a start/stop toggle.*
- **サイドバー幅のクランプ規則を全経路で統一** (#789)
  ドラッグは「ウィンドウ幅の 50%」、CLI / MCP は「固定 600px」と上限が食い違っていた。
  規則を 1 か所（下限 120px / 上限 = ビューポート幅の 50%）へ統一し、状態は要求値・描画は
  実効幅に分けたので、ウィンドウを狭めても要求値は書き換わらず、広げ直せば元の幅へ戻る。
  *The drag handle clamped to 50% of the window while the CLI and MCP clamped to a fixed
  600px. Both now share one rule (min 120px, max 50% of the viewport), and the requested
  width is kept separate from the effective width — shrinking the window no longer
  overwrites your preference, and widening it restores the original size.*
- **ドキュメントサイトを v0.6.0 に追従** (#620)
  CLI 68 コマンド / MCP 128 ツールを全数機械照合して記述の食い違いをゼロにし、
  リリースページを再構成、モバイル表示の実バグも直した。
  *Documentation site brought in line with v0.6.0: all 68 CLI commands and 128 MCP tools
  machine-checked against the implementation, the releases page restructured, and real
  mobile-layout bugs fixed.*

### Fixed / 修正

- **PC 再起動後に master ペインだけ claude の会話が復元されない** (#652)
  *After a machine restart, the master pane alone failed to resume its Claude conversation.*
- **コードプレビューの構文色がライトテーマで読めない** (#669)
  シンタックスハイライトのテーマがダーク固定で、ライトでも暗い配色のままだった（既定の
  文字色でコントラスト比 1.36:1）。色の変換を 1 か所に集め、Markdown 内のコードブロックと
  同じ輝度クランプを通すようにした。描画時に変換するのでテーマ切り替えに即応し、ダークは
  従来の色のまま。
  *Syntax highlighting was pinned to a dark theme and stayed dark in light mode (1.36:1
  contrast for default text). Colour conversion is now centralized and passes through the
  same luminance clamp as Markdown code blocks; it converts at draw time, so theme switches
  apply instantly and dark mode is unchanged.*
- **git パネルのボタンが押しても反応しない** (#496)
  ルート要素の「押したら入力フォーカスを落とす」処理がボタンの押下と同時に状態を消して
  いたため、コンフリクト解消エージェントの 3 択・ブランチ名の入力欄・作成・キャンセルが
  **マージ以来 1 度も発火していなかった**。
  *A global "clear text-input focus on mouse down" handler wiped the state at the moment of
  the press, so the conflict-resolver's three agent buttons, the branch-name field, create,
  and cancel had **never fired since they were merged**.*
- **設定画面のプロファイルタブの描画が崩れる** (#738)
  幅が auto の親の中で折り返すチップ群の幅が確定せず、チップが 1 個ずつ縦に折り返される
  一方で行の高さは 1 行ぶんで見積もられ、伸びたチップ群が次の行に重なっていた。
  *Wrapping chip groups inside an auto-width parent never resolved their width: chips
  wrapped one per line while the row height was still measured as a single line, so the
  overflowing chips overlapped the row below.*
- **チャットビューの入力欄の重なり、IME の位置ズレ、md テーブルの崩れ、画像つき発話の二重表示** (#737, #745, #746)
  claude が空欄のときも箱の中に自前の案内文を描くのに、tako がプレースホルダを重ねて
  読めなくしていた（#737）。IME の未確定文字列と候補ウィンドウは、チャット表示が
  ターミナルグリッドを描かないのにセル座標をアンカーにしていたため画面上のどこも指して
  いなかった（#737）。テーブルはセルが幅 0 まで潰れて 1 文字ずつ縦積みになっていた
  （#745）。画像を添付した発話は、楽観表示が生の TUI 入力行を持っていたため transcript と
  突き合わず二重に見えていた（#746）。
  *Claude draws its own hint text inside the input box even when empty, and tako layered a
  placeholder on top of it (#737). IME preedit text and the candidate window anchored to
  terminal cell coordinates, which point nowhere in a chat view that draws no grid (#737).
  Table cells collapsed to zero width and stacked one character per line (#745). Messages
  with image attachments appeared twice because the optimistic echo held the raw TUI input
  line and never matched the transcript (#746).*
- **IME の位置と選択座標がずれる** (#781)
  stale claude バナーの高さ 28px がテキスト領域の会計から漏れていた。この会計は PTY の
  行数・マウス座標の変換・IME のアンカーの共通の正なので、バナーが出た瞬間に全部ずれていた。
  *The 28px stale-Claude banner was missing from the text-area accounting — the single
  source of truth for PTY row count, mouse coordinate mapping, and the IME anchor — so
  everything shifted the moment the banner appeared.*
- **縦に積む UI の表示中にペインの PTY 行数が可視行数を超える** (#684)
  *Panes reported more PTY rows than were visible while a stacked UI element (a banner) was
  shown.*
- **消えたタブ・ペインを「いつ何で失ったか」で追えるようにした** (#770)
  「再起動で消えた」と報告された喪失が、実際にはタブの × による close だったと実測で確定
  した。セッション kill とタブ close は**発生源つき**で `persist.log` に残るようになり
  （`close:gui-tab` / `close:gui` / `close:kbd` / `close:dispatch` / `exit`）、バックアップ
  世代は「tmux セッションを持つペインが消える保存」でも作られるようになった。
  *A loss reported as "everything vanished on restart" turned out to be a tab closed with
  its × button. Session kills and tab closes are now recorded in `persist.log` **with their
  origin** (`close:gui-tab`, `close:gui`, `close:kbd`, `close:dispatch`, `exit`), and a
  backup generation is taken whenever a save would drop a pane that owns a tmux session.*
- **引き継ぎ後の master が worker の設定で起動し、default プロファイル扱いになる** (#761)
  後任の起動が worker 用のコマンド構築を通っていたため、モデルも role も間違ったうえに
  master の system prompt が一切付いていなかった。
  *The successor was built with the worker command path, so it launched with the wrong
  model and role — and with no master system prompt at all.*
- **後続の送信に失敗すると worker の初回プロンプトが「未達」に化ける** (#778)
  *A failed follow-up send flipped the worker's initial prompt back to "undelivered".*
- **Code Runner の `tako run` が指定していないのに新ペインへフォーカスを奪う** (#676)
  *`tako run` stole focus to the new pane even when focus was not requested.*
- **[macOS] リモートサーバーの停止で子プロセスが defunct として残り、停止が失敗と報告される** (#619)
  起動した daemon の終了ステータスを誰も回収していなかった。`kill(pid, 0)` はゾンビにも
  成功するため、実際には停止できているのに「SIGTERM 後 5 秒経っても終了しない」を返していた。
  *Nobody reaped the daemon's exit status, and since `kill(pid, 0)` succeeds for zombies the
  stop path reported "did not exit 5 seconds after SIGTERM" even though the server had
  actually stopped.*
- **worker レジストリに死んだエントリが残り続ける** (#658)
  ペインも器も見えなくなった worker に印を付け、5 分続いたものだけを closed として畳む
  ようにした（`resume` コマンドは畳んだ後も引ける）。
  *Workers whose pane and session are both gone are now marked and, only after five minutes,
  folded into `closed` — their resume command stays available afterwards.*

### Internal / 開発基盤

- **MCP 実装の整理** (#750, #752, #755)
  公開契約の完全スナップショットを先に入れてから、133 ツールの実装を catalog / request /
  HTTP / tests / facade へ責務別に分割した（スナップショットの差分ゼロで挙動不変を担保）。
  *Added a complete snapshot of the public contract first, then split the 133-tool
  implementation into catalog, request, HTTP, tests, and facade modules — with a zero-diff
  snapshot proving behaviour did not change.*
- **テストの信頼性** (#608, #625, #668, #796, #799)
  表示言語のグローバルを共有していたテストの競合、並列負荷下で落ちる tmux e2e の 3 根因、
  visual-test のインデントガイド節（ここで止まって以降の全節が実行されていなかった）、
  隔離セルフテストの「固定時間で待つ」26 組を潰した。端末グリッドの描画には、置き換えの
  前後を突き合わせるための visual-test 回帰検出網を先に用意した。
  *Fixed a shared display-language global that made tests race, three root causes of tmux
  e2e flaking under parallel load, the visual-test indent-guide section (which stopped the
  run so later sections never executed), and 26 fixed-duration waits in the isolated
  self-test. A visual-test regression net for the terminal grid was built before the grid
  rewrite so before/after could be compared.*
- GUI ライク表示モードの詳細仕様 (#691)、GUI モードのスターター導線と過渡期の扱い (#720)。
  *Detailed specification for the GUI-like display mode, plus starter guidance and
  transition handling.*

## [0.6.11] - 2026-08-12

Nightly patch release (automated). Changes since v0.6.10:
夜間パッチリリース（自動）。v0.6.10 以降の変更:

- [改善] 端末グリッドを専用 Element へ置き換え、下線と全角の描画ずれを根治 (#787) (#800)
- [改善] 端末グリッド描画の visual-test 回帰検出網を整備 (#787) (#799)

## [0.6.10] - 2026-08-11

Nightly patch release (automated). Changes since v0.6.9:
夜間パッチリリース（自動）。v0.6.9 以降の変更:

- [機能追加] setup に設定共有の検出・案内・代行導線を追加 (#793) (#794)
- [修正] git パネルのクリックが一括 dismiss に食われる問題を根治 (#496) (#795)

## [0.6.9] - 2026-08-09

Nightly patch release (automated). Changes since v0.6.8:
夜間パッチリリース（自動）。v0.6.8 以降の変更:

- [ドキュメント] Issue 786 の完了状況を記録 (#786)
- [改善] クローム・ペインをビュー単位のキャッシュへ (#786) (#788)
- [改善] 見えないペインの出力で全面再描画しない (#782) (#785)

## [0.6.8] - 2026-08-07

Nightly patch release (automated). Changes since v0.6.7:
夜間パッチリリース（自動）。v0.6.7 以降の変更:

- [ドキュメント] Issue 779 の完了状況を記録 (#779)
- [改善] sleep guard の ps 起動を変化時だけに削減 (#779) (#783)
- [修正] IME 位置・選択座標のズレを根治: stale claude バナーの高さをテキスト領域の会計に含める (#781) (#784)
- [ドキュメント] Issue 778 の完了状況を記録 (#778)
- [修正] 後続send失敗のprompt未達誤検知を防ぐ (#778) (#780)
- [ドキュメント] #770 のセルフテスト項目番号を 104 に訂正（#772 との rebase で繰り上がったため）
- [修正] 再起動ではなくタブ × close だった喪失を、記録と復旧の両面で根治 (#770) (#774)
- [修正] stale binary 検知がメインスレッドを毎 tick 400ms 専有する問題を根治 (#772) (#773)

## [0.6.7] - 2026-08-06

Nightly patch release (automated). Changes since v0.6.6:
夜間パッチリリース（自動）。v0.6.6 以降の変更:

- [修正] handoff の後任 master が worker 設定で起動し default プロファイル扱いになる問題を根治 (#761) (#767)

## [0.6.6] - 2026-08-05

Nightly patch release (automated). Changes since v0.6.5:
夜間パッチリリース（自動）。v0.6.5 以降の変更:

- [修正] 実 claude 引き継ぎ e2e（101c）を実際に測れるようにする (#749) (#756)
- [リファクタ] MCP 133ツール実装を責務別モジュールへ分割 (#755)
- [改善] worker の選択肢ダイアログ対応を総点検: 構造検知・種別つき通知・安全な応答 (#748) (#753)
- [リファクタ] MCP公開契約の完全スナップショットを追加 (#750) (#752)
- [機能追加] master の自動ハンドオフ: ctx 閾値超過で引き継ぎ → 後任が前任ペインを閉じる (#749) (#751)
- [修正] チャットビューの md テーブル崩れと画像つき発話の二重表示を根治 (#745) (#746) (#747)
- [ドキュメント] activeContext: #691 全フェーズ完了と 08-04 再起動を反映 (#744)

## [0.6.5] - 2026-08-04

Nightly patch release (automated). Changes since v0.6.4:
夜間パッチリリース（自動）。v0.6.4 以降の変更:

- [修正] チャット入力欄の重なり描画と IME 位置ズレを根治 + 作業中インジケータ / 枠 / busy 中の吹き出し (#737) (#742)
- [機能追加] GUI モード G4: スターターのプロファイル選択 ▾ + ctx 80% の /compact ヒント (#739) (#740)
- [修正] 設定画面プロファイルタブの描画崩壊を根治（チップ群の折り返し幅を確定させる）(#738) (#741)
- [機能追加] チャットビューのテキスト選択・コピー（ドラッグ選択 + ⌘C + 発話単位のコピーボタン）(#725) (#736)
- [改善] チャット入力欄を TUI ミラー + 打鍵パススルーにする（#718 箱サイズ + #719 完成度 6 点） (#735)

## [0.6.4] - 2026-08-02

Nightly patch release (automated). Changes since v0.6.3:
夜間パッチリリース（自動）。v0.6.3 以降の変更:

- [改善] GUI モード: 起動の過渡期に生ターミナルを見せない + スターターに setup 導線 (#720) (#734)
- [機能追加] 設定画面に「プロファイル」タブを新設し master / solo の起動設定を GUI 編集できるようにする (#721) (#731)
- [改善] GUI モードのチャットビューを「ちゃんと使えるチャット UI」にする（#715 表示品質 + #716 G3） (#717)
- [ドキュメント] activeContext: 08-01 完了分（#702/#703/#708）を反映 (#714)
- [機能追加] GUI モード G2: チャットビュー（読み取り）— claude ペインを会話表示にする (#702) (#713)
- [機能追加] Finder の「このアプリケーションで開く」に tako を出す (#708) (#711)
- [改善] コマンド提案カードをターミナル領域を縮めた専用帯へ移し会話との重なりをゼロにする (#703) (#710)

## [0.6.3] - 2026-08-01

Nightly patch release (automated). Changes since v0.6.2:
夜間パッチリリース（自動）。v0.6.2 以降の変更:

- [改善] アップデート詳細のリリースノートを Markdown レンダリング表示へ (#690) (#699)
- [機能追加] GUI ライク表示モード G1: モード基盤 + スターター 3 ボタン (#694) (#698)
- [ドキュメント] progress: #691 GUI モード仕様策定の完了を記録
- [ドキュメント] GUI ライク表示モード（初心者向け UI）の詳細仕様書 (#691) (#692)
- [ドキュメント] activeContext: 07-30 バッチのユーザー目視 OK を反映

## [0.6.2] - 2026-07-31

Nightly patch release (automated). Changes since v0.6.1:
夜間パッチリリース（自動）。v0.6.1 以降の変更:

- [修正] 縦に積む UI（バナー等）表示中にペインの PTY 行数が可視行数を超える問題を根治 (#684) (#689)
- [ドキュメント] #680 完了を progress / activeContext へ反映
- [機能追加] Markdown プレビュー: リンクの ⌘+クリックでブラウザ起動 + コードブロックのコピーボタン (#680) (#685)
- [改善] コマンド提案カードを会話内容にアンカーするインライン表示へ (#681) (#683)
- [ドキュメント] activeContext を 07-30 バッチ完了状態へ更新
- [修正] Code Runner の tako run が focus 未指定でも新ペインへフォーカスを奪う問題を根治 (#676) (#678)
- [修正] コードプレビュー（非 md）の構文色がライトテーマで読めない問題を根治 (#669) (#677)
- [機能追加] AI コマンド提案カード: AI が提示するコマンドをワンクリックコピー / 新規ペイン実行できる (#666) (#675)
- [修正] visual-test のインデントガイド節が main で失敗し以降の全節が止まる問題を根治 (#668) (#673)
- [改善] Markdown プレビューの高品質化: GFM テーブル対応 + 配色・タイポグラフィ全面改善 (#656) (#667)
- [修正] PC 再起動後に master ペインだけ claude 会話が resume されない問題を根治 (#652) (#661)

## [0.6.1] - 2026-07-28

Nightly patch release (automated). Changes since v0.6.0:
夜間パッチリリース（自動）。v0.6.0 以降の変更:

- [ドキュメント] progress に夜間バッチ 9 件の作業記録を追記
- [修正] tmux e2e が並列負荷下でランダムに落ちる 3 つの根因を潰す (#625) (#637)
- [機能追加] AI 系設定を git でデバイス間共有する tako config を追加 (#513) (#636)
- [修正] remote daemon 停止後の defunct 残留と停止の誤失敗を根治 (#619) (#631)
- [改善] リモートのペイン選択画面を「どれがどれだか分かる」情報設計へ (#621) (#629)
- [改善] アップデート UI を上部通知カード + 専用画面へ移設 (#616) (#630)
- [修正] platform::support のテストが表示言語グローバルの競合で確率的に落ちる (#608) (#624)
- [ドキュメント] docs サイトを v0.6.0 追従 + 親しみやすさを残したモダン化 (#620) (#626)
- [機能追加] 入力予測の確定キーを案内し Tab でも確定できるようにする (#614) (#622)
- [改善] リモートカードをインジケータ直上へアンカー + 起動/停止トグル化 (#615) (#618)
- [ドキュメント] v0.6.0 リリースの作業記録を反映

## [0.6.0] - 2026-07-27

安定版ローンチ。v0.5.x のテスト版チャンネル（夜間パッチリリース）で検証してきた
リモート接続の全面刷新を安定版として正式に提供し、オーケストレーションの検知系
（idle / busy / permission / プロンプト送達）を根治した上で、初回起動の導線・入力予測・
ファイルツリー・git タブの使い勝手を整えた。Windows は移植の基盤（抽象境界・対応
マトリクス・クロスコンパイル CI）までが入っており、配布物は引き続き macOS のみ。

Stable launch. Delivers the fully rebuilt remote access stack — validated on the v0.5.x
test channel — as a stable release, fixes the orchestration detection layer (idle / busy /
permission / prompt delivery) at its root, and polishes first-run guidance, input
prediction, the file tree, and the git tab. Windows support lands as groundwork only
(abstraction boundaries, support matrix, cross-compile CI); binaries remain macOS-only.

### Highlights / ハイライト

- **リモート接続を Tailscale Serve 一本へ刷新** (#282, #283, #286, #287)
  Quick Tunnel / Cloudflare relay Worker / 公開 Pages PWA / URL 埋め込みトークン /
  平文 LAN モードを全廃し、tailnet 内限定（WireGuard による E2E 暗号化）の恒久固定 URL に
  一本化した。認証は Tailscale identity 検証 + 機器ペアリング（Mac 上の承認ダイアログ・
  role 別権限・失効の即時反映）の二層で、PWA は daemon が同一 origin で配信し、
  daemon の listen は Unix domain socket。導入は v0.5.x 系で段階的に行ったため、
  **安定版チャンネルでの提供は v0.6.0 が初**になる。設定は `tako remote setup` で完結する。
  *Rebuilt remote access on Tailscale Serve alone: Quick Tunnel, the Cloudflare relay
  Worker, public Pages hosting, URL-embedded tokens, and the plaintext LAN mode are gone.
  Access is tailnet-only over a permanent fixed URL, authenticated in two layers
  (Tailscale identity + device pairing approved on the Mac, with per-role permissions and
  instant revocation). The PWA is served same-origin by the daemon, which listens on a
  Unix domain socket. Rolled out during the v0.5.x cycle; v0.6.0 is the first stable
  release to carry it. Set up with `tako remote setup`.*
- **オーケストレーションの検知系を根治** (#571, #572, #577, #530)
  worker が終わっても `WORKER_IDLE` が出ない / 生成中に人間が打った指示が消える /
  permission ダイアログ待ちが「質問」に化ける / spawn の初期プロンプトが届かない、の
  4 つを実測で原因まで降りて修正した。いずれも文言の当てずっぽうではなく、画面の
  dim 属性・ダイアログが入力欄を奪っているか・画面が変化しているかといった構造で
  判定するようにしてある。
  *Fixed the four long-standing orchestration detection defects at their root:
  `WORKER_IDLE` never firing, instructions typed during generation being swallowed,
  permission prompts being reported as questions, and spawn prompts not arriving.
  Detection is now structural (dim attributes, whether a dialog owns the input line,
  whether the screen is still changing) instead of matching UI wording.*
- [macOS] **入力予測（ゴーストテキスト）を既定 ON で提供** (#600)
  zsh-autosuggestions v0.7.1（MIT）をバージョン固定で同梱し、tako が開いた zsh にだけ
  シェル統合経路で読み込ませる。`~/.zshrc` は書き換えないので tako の外の zsh は不変。
  右矢印で確定、切替は設定画面 / `tako autosuggest` / MCP `tako_autosuggest` の 3 経路で、
  稼働中のペインにも次のプロンプトから効く。
  *Ships history-based input prediction (zsh-autosuggestions v0.7.1, MIT) enabled by
  default, injected only into shells tako itself starts — `~/.zshrc` is never modified.
  Accept with the right arrow; toggle from settings, `tako autosuggest`, or MCP.*
- **初回起動の導線を新設** (#549, #601)
  初回だけタブバー直下にウェルカムバナーを出し、`tako setup` → `tako master` をその場で
  実行できるようにした（⌘K パレットにも常設）。あわせて tako 内のシェルには同梱 CLI の
  ディレクトリを PATH 末尾へ自動で足すので、zip 配布でも `tako` コマンドがすぐ通る。
  *Adds a first-run welcome banner (and matching ⌘K palette entries) that runs
  `tako setup` / `tako master` in place, and auto-appends the bundled CLI directory to
  `PATH` inside tako's own shells so `tako` works even from the zip distribution.*
- **AI 自動リネームの品質改善** (#552)
  同一タブは 5 分以内に再命名しない、`command not found` のような一時的失敗を材料から
  除く、出力言語を UI の表示言語に固定する（簡体字の混入を字種検査で防ぐ）、自動命名
  直後にピン印ワンクリックで固定できる、の 4 点。
  *Auto-renaming now rate-limits per tab (5 min), ignores transient failures such as
  `command not found`, pins its output language to the UI language, and can be locked in
  with a single click right after it renames.*
- **リリース配布と更新チェックのプラットフォーム対応** (#594, #595)
  リリースノートを実アセットから自動生成する方式に変え（ダウンロード表・OS 別の
  インストール手順・Known limitations (Windows)）、更新チェックの候補を「最新リリース」
  から「自分の OS 向けアセットを含む最新リリース」へ変更した。これで macOS 先行 →
  Windows 版を同じタグに後付けする運用をしても、片方の OS に「更新はあるが
  ダウンロードできない」通知が出ない。
  *Release notes are now generated from the actual assets (download table, per-OS install
  steps, Known limitations for Windows), and the in-app update check looks for the newest
  release that has an asset for the running OS and architecture — so shipping macOS first
  and adding Windows assets to the same tag later never produces a dead-end notification.*

### Added / 機能追加

- **git タブ: ブランチ操作とコンフリクト解消エージェント** (#496)
  切替 / 作成 / マージを UI・CLI・MCP へ 1:1 で追加。破壊的操作は既定では実行せず
  「何が起きるか」を出す（`--yes` で実行）。マージは `git merge-tree --write-tree` で
  作業ツリーに触れずにコンフリクトを予測する。未解決ファイルとマージ元 / 先を含む
  プロンプトで claude / codex / agy を同じタブに立てる解消エージェントも新設した。
  *Branch checkout / create / merge exposed 1:1 across UI, CLI, and MCP. Destructive
  operations dry-run by default and predict conflicts without touching the work tree; a
  conflict-resolver agent can be launched in the same tab with a prefilled prompt.*
- **git タブ: コミット詳細とファイル単位ステージング** (#487, #495)
  「変更」「ステージ済み」の 2 セクション + 行ごとの ± ボタン + 一括ステージ + 更新ボタン。
  コミットをクリックすると選択カードの直下に変更ファイル一覧と diff が開く。
  *Two-section staging UI with per-row ± buttons, plus commit details (changed files and
  diffs) that open directly under the selected commit card.*
- **プロファイルの env 注入 / アカウントレジストリ / 専任マスター** (#500, #504, #511, #556)
  プロファイルに `env` / `cwd` / `projects` を追加し、accounts.yaml で複数アカウントを
  管理できるようにした（既定の資格情報を使うアカウントは `--inherit`）。spawn は
  `--account` でワーカーごとにアカウントを切り替えられ、master 起動時は `cwd` へ移動して
  担当プロジェクトをファイルツリーへ自動追加し、system prompt に担当範囲を注入する。
  CLI `tako orchestrator accounts` も MCP と 1:1 で提供する。
  *Profiles gain `env`, `cwd`, and `projects`; multiple agent accounts are managed in
  accounts.yaml (`--inherit` keeps the default credentials). `spawn --account` switches
  accounts per worker, and a master starts in its profile's `cwd` with its projects added
  to the file tree and injected into its system prompt.*
- **リモートインジケータを daemon 停止中も表示** (#590)
  ステータスバーのインジケータを常時表示にし、停止中はクリックで起動、未セットアップなら
  `tako remote setup` を案内する。
  *The remote indicator is always visible; clicking it starts the daemon, or points at
  `tako remote setup` when the machine is not configured yet.*
- **stale な claude バイナリの検知と張り直し** (#498)
  起動時に PATH 上の claude が実在・実行可能かを検証し、失われていれば再検出する。
  *Validates the resolved `claude` binary at startup and re-detects it when it is stale.*
- [macOS] **アプリケーションメニューの整備** (#485)
  About / バージョン表示 / 設定 / 標準の編集・ウインドウ項目を macOS のメニューへ揃えた。
  *Fills in the standard macOS application menu (About, version, Settings, Edit, Window).*
- **プラットフォーム対応マトリクスの公開** (#515)
  この環境でどの機能が使える / 縮退する / 未実装かを `tako platform`（MCP `tako_platform`）
  で参照できる。リリースノートの Known limitations もここから生成する。
  *`tako platform` (MCP `tako_platform`) reports which features are supported, degraded,
  or pending on the current platform; release notes derive their Known limitations from
  the same matrix.*

### Changed / 改善

- **ファイルツリー: ドット項目の既定非表示と新規作成の入力位置** (#550, #559)
  `.` 始まりの項目を既定で隠し（見出しの目アイコン / 右クリック / 設定画面で切替）、
  増えたルートは自動展開して先頭に置く。新規作成のインライン入力欄は「確定後にその項目が
  並ぶ位置」に出るようにし、インデントを通常行と揃えた。
  *Dot-prefixed entries are hidden by default (toggle from the tree header, context menu,
  or settings), newly added roots auto-expand at the top, and the inline create field now
  appears where the new item will actually land.*
- **git タブの使い勝手 4 件** (#560, #561, #562, #570)
  本文の並びを 変更 → コミット → ブランチ → リモート → diff に整理し、変更ファイル行の
  クリックでプレビューを開き、マージ導線を常時表示にした。コミットメッセージ欄の日本語
  入力（IME）が確定先を取り違えてターミナル側へ流れる問題も直した。
  *Reordered the panel (changes → commits → branches → remotes → diff), made changed-file
  rows open a preview, kept the merge affordance always visible, and fixed IME composition
  in the commit message field being delivered to the terminal pane instead.*
- **ペイン close の確認ガードと発生源の記録** (#566)
  ⌘W も × と同じ確認を通るようにし、確認対象は「失うものがあるペイン」（role 付き・
  実行中・子プロセスあり）に限定した。close の発生源（キーボード / UI / dispatch + 呼び出し
  role）をペインログに記録する。
  *⌘W now goes through the same confirmation as the × button, limited to panes that would
  actually lose something, and every close records where it came from in the pane log.*
- **パネルビューの語彙を GUI の表示名へ統一** (#553)
  CLI / MCP の `tmux` を画面と同じ `fleet` に改め、旧称は後方互換で受理し続ける。
  *The panel view formerly called `tmux` in CLI/MCP is now `fleet`, matching the GUI label;
  the old name is still accepted.*
- **設定画面の総点検と言語セレクタ** (#486, #488)
  押せないボタン・未配線のウィジェットを洗い出して修正し、表示言語の切替を設定画面へ
  追加した。
  *Audited the settings window for dead buttons and unwired widgets, and added the display
  language selector.*

### Fixed / 修正

- **orchestrator watch が `WORKER_IDLE` を発火しない** (#571)
  `claude agents --json` をプロセス環境の `CLAUDE_CONFIG_DIR` ごと実行していたため
  別アカウントの worker が「存在しない」ことになり、画面フォールバックは
  「子プロセスがある = busy」で必ず上書きされ、busy 判定はフッター 8 行に届いていなかった。
  3 層すべてを修正した。
  *Root-caused and fixed all three layers: agent enumeration inheriting the wrong
  `CLAUDE_CONFIG_DIR`, the screen fallback always overriding idle because the agent TUI is
  itself a child process, and the busy heuristic not reaching past the 8-line footer.*
- **生成中に人間が打った指示が消える** (#572)
  claude は生成中の打鍵を入力欄ではなく内部キューへ入れる。tako はこれを残留テキストと
  誤認して Enter を空撃ちしていた。入力欄が空かどうかを dim 属性で判定し、キュー滞留を
  `read` / `worker_status` / watch に公開し、生成が止まってもキューが残っていれば送り出す。
  *Typing while an agent is generating queues the text inside the agent, which tako misread
  as leftover input. Emptiness is now judged by dim attributes, queued messages are
  reported through `read` / `worker_status` / watch, and a stalled queue is flushed.*
- **permission ダイアログ待ちが「質問」として通知される** (#577)
  画面推定経路（agents に載らない worker・codex / agy）でダイアログの選択カーソルを入力欄と
  見なしていた。ダイアログが実在すれば `waiting` へ格上げし、`WORKER_PERMISSION` として
  通知する。本文中の「1. … 2. …」の誤検知は、ダイアログが入力欄を奪っているかで切り分ける。
  *When a worker cannot be resolved through `claude agents`, a permission dialog was read as
  the input line. A real dialog now escalates the status to `waiting` and raises
  `WORKER_PERMISSION`, while prose that merely looks like a numbered menu does not.*
- **spawn の初期プロンプトが届かない** (#530)
  `CLAUDE_CONFIG_DIR` を切り替えた初回に出る番号付き選択ダイアログ（テーマ選択など）の
  カーソルを入力欄と誤認し、プロンプトが確定操作に化けていた。文言に依存しない
  ダイアログ判定を入れ、未達時は `prompt_delivery` と再送コマンドを報告する。
  *The numbered dialogs claude shows on a fresh config dir were mistaken for the input
  line, turning the prompt into a menu confirmation. Dialog detection is now
  wording-independent, and undelivered prompts are reported with a resend command.*
- **事前信頼の書き先が claude の設定ディレクトリ外だった** (#558)
  `~/.claude.json` へ書いていたが claude が読むのは `<config dir>/.claude.json`。
  そのためフォルダの事前信頼と bypass の事前承認がどちらも効いていなかった。
  *tako wrote pre-trust entries to `~/.claude.json` while claude reads
  `<config dir>/.claude.json`, so neither folder pre-trust nor bypass pre-approval worked.*
- **stale な `TAKO_PANE_ID` から `tako master` / `solo` が起動できない** (#567)
  復元後などで環境変数が古いペインを指していても起動できるようフォールバックを追加した。
  *Added a fallback so master / solo still start from a shell whose `TAKO_PANE_ID` points at
  a pane that no longer exists.*
- **アカウント切替の欠落 3 件** (#511, #512, #547)
  CLI の `spawn / run --account` が未配線だった件、既定の資格情報を使うアカウントを
  `--inherit` で表現できなかった件、`master_account` が master / solo の起動に適用されて
  いなかった件を修正した。
  *Fixed `--account` missing from the CLI spawn/run paths, the inability to express
  "use the default credentials" (`--inherit`), and `master_account` not applying to
  master / solo launches.*
- **git パネルの描画崩壊・IME 未確定文字列の欠落・セルフテストの中断** (#494, #497, #501)
  コンテンツ総高さがパネル高さを超えると行が圧縮されて重なっていた問題を、固定ヘッダ +
  行が縮まないスクロール本文へ分離して根治。あわせて、メッセージが空・変更が無いときは
  ボタンと ⌘Enter の両方でコミットを拒否して理由を出す、実行中は操作ボタンを無効化する、
  貼り付けた制御文字を正規化する、といった堅牢化も入れた。カーソル非表示ペインで IME の
  下線が出ない問題と、テーマ項目でセルフテストが中断して以降が未実行になっていた問題も直した。
  *Split the git panel into a fixed header and a non-shrinking scroll body (rows used to be
  squeezed and overlap once content exceeded the panel height), blocked commits with a
  visible reason when there is nothing to commit, disabled controls while an operation runs,
  normalized pasted control characters, restored the IME underline on panes that hide the
  cursor, and stopped the self-test aborting at the theme item.*
- **アプリ内テキスト入力で ⌘V が効かない** (#546) /
  **テキスト入力フラグの残留でキー入力が奪われる** (#503)
  *Fixed ⌘V in in-app text fields, and a lingering text-input flag that swallowed keys.*
- **ファイルツリーのインデントガイド線が途切れる** (#589)
  行の border-left では自分の深さの線しか描けず、子孫行の区間で祖先の線が欠けていた。
  *Indent guides now draw the ancestors' verticals too, instead of only the row's own depth.*
- **git タブのブランチ種別を refname で判定** (#544) /
  **CLI `git show` が空応答** (#495) /
  **mp4 プレビューのシークバー** (#484) /
  **隔離モードで更新チェックが走る** (#470)
  *Branch kind is decided by refname, `tako git show` prints its result, the mp4 preview
  seek bar works again, and isolated instances no longer hit the update endpoint.*

### Security / セキュリティ

- 安定版ローンチにあたり、リモート接続の外部セキュリティレビュー (#287) を P0 / P1 ゼロで
  完了している。到達性は tailnet 内に限定され、未登録の端末は画面データを 1 バイトも
  受け取れない。監査ログは接続の事実だけを記録し、画面内容・送信テキスト・トークンは
  記録しない。
  *The external security review of remote access (#287) closed with no P0 or P1 findings
  before this stable launch. Reachability is limited to the tailnet, unpaired devices
  receive no screen data at all, and the audit log records connection events only — never
  screen contents, typed text, or tokens.*

### Internal / 開発基盤

- **Windows 移植の基盤** (#467, #515, #516, #518, #519, #520, #522)
  macOS 側から `cargo check --target x86_64-pc-windows-msvc` が通る状態を作り、機能の
  対応可否を機械可読なマトリクスで持つようにした。永続バックエンド（tmux）を
  `SessionBackend` / `DetachedAccess` の 2 段 trait へ抽象化し、到達手段を `PaneReach` 型で
  表現、`tmux_backend::available()` を廃止して能力ベースの問い合わせへ置き換えた。
  OS 連携（`open` / `osascript`）は境界へ集約し、system prompt と setup 配布物は単一ソース化。
  git のパス表記も `/` 区切り前提の境界を通すようにした。
  *Windows-port groundwork: cross-compilation checks pass from macOS, feature support is a
  machine-readable matrix, the persistence backend is abstracted behind two traits with
  reachability expressed as a `PaneReach` type, OS integration calls are funneled through
  one boundary, prompts/setup assets have a single source, and git paths go through a
  portability boundary.*
- [Windows] **CI の復旧** (#574)
  macOS / Windows 両ジョブに PWA のビルド工程を足して 45 日ぶりに緑に戻した。Windows の
  テストは POSIX 前提の 19 件が残っているため、当面はテストステップのみ非ブロッキング。
  *Restored CI by adding the PWA build step to both runners; the Windows test step stays
  non-blocking until the remaining POSIX-only tests are ported.*
- セルフテストの安定化 (#599)、紹介動画の制作パイプライン (#470)。
  *Self-test stabilization and the promo-video production pipeline.*

## [0.5.13] - 2026-07-27

Nightly patch release (automated). Changes since v0.5.12:
夜間パッチリリース（自動）。v0.5.12 以降の変更:

- [修正] パネルビューの語彙を GUI 表示名 fleet へ統一 (#553) (#564)
- [修正] アプリ内テキスト入力で ⌘V が効かない問題を根治 (#546) (#563)
- [修正] git タブのブランチ種別を refname で判定する (#544) (#554)
- [修正] spawn 初期プロンプトの消失を根治 (#530) (#557)
- [機能追加] CLI に orchestrator accounts を追加（MCP と 1:1） (#556)
- [修正] プロファイルの master_account を master / solo 起動へ適用する (#555)
- [修正] アカウント切替の残欠陥 2 件（CLI --account / inherit） (#543)

## [0.5.12] - 2026-07-26

Nightly patch release (automated). Changes since v0.5.11:
夜間パッチリリース（自動）。v0.5.11 以降の変更:

- [リファクタ] persist のゲートを capabilities へ言い換え — 段取り④ (Refs #519) (#540)
- [リファクタ] dispatch の到達フォールバックを PaneReach 経由へ — 段取り③ (Refs #519) (#539)
- [ドキュメント] activeContext を今夜の merge 状況へ更新 (#538)
- [リファクタ] OS 連携の直呼びを境界 B8 へ集約 (#522) (#537)
- [機能追加] git タブ: ブランチ操作 + コンフリクト解消エージェント (#496) (#534)
- [修正] git タブ: パス表記の可搬性と CRLF 耐性 (#520) (#536)
- [機能追加] 永続バックエンドの抽象境界 B2 を新設 (#519) (#535)
- [機能追加] Windows 移植 基盤: system prompt / setup 配布物の単一ソース化 (#516) (#533)
- [機能追加] Windows 移植 基盤: プラットフォーム対応マトリクスとパリティテスト (#515) (#532)
- [ドキュメント] Windows 永続バックエンドの設計 (#518) (#531)
- [機能追加] Windows 移植 P0: 抽象境界の新設でクロス check を成立させる (#467) (#529)
- [ドキュメント] progress に #495 UX 改善の作業記録を追記
- [改善] git タブ: コミット詳細を選択カード直下に表示 (#495) (#510)
- [ドキュメント] progress に本日の作業記録を追記 + activeContext 更新
- [修正] CLI git show の出力が print_result に未登録で空応答だった (#495)
- [機能追加] stale claude バイナリの検知と張り直し (#498) (#508)
- [機能追加] git タブ: コミット詳細表示 (#495) (#507)
- [修正] テキスト入力フラグの残留でキー入力が奪われる問題を根治 (#503) (#509)
- [機能追加] プロファイル cwd + ファイルツリー自動追加 + 専任マスター (#500 Part 5-7) (#506)
- [機能追加] プロファイル env 注入 + アカウントレジストリ (#500 Part1-4 + #504) (#505)
- [修正] git タブの描画崩壊を根治 + IME 未確定文字列の欠落を修正 (#494, #497, #501) (#502)

## [0.5.11] - 2026-07-25

Nightly patch release (automated). Changes since v0.5.10:
夜間パッチリリース（自動）。v0.5.10 以降の変更:

- [修正] mp4 プレビューのシークバー処理を修正 (#484) (#493)
- [ドキュメント] progress に #487 の作業記録を追記
- [修正/機能追加] git タブ総点検 + ファイル単位ステージング UI (#487) (#492)
- [修正] 設定画面（Cmd+,）の総点検: 押せないボタン・未配線ウィジェットの修正 + 言語セレクタ (#486, #488) (#491)
- [機能追加] macOS アプリケーションメニュー整備: About/バージョン/設定/標準項目 (#485) (#490)
- [改善] 紹介動画 v3: setup 節を対話セットアップの訴求に刷新 (#470) (#489)
- [改善] 紹介動画 v2: テロップ背景 + master オーケストレーション節 (#470) (#483)
- [修正] 隔離モードで更新チェックを止める + 収録スクリプトの取りこぼし修正 (#470) (#482)

## [0.5.10] - 2026-07-24

Nightly patch release (automated). Changes since v0.5.9:
夜間パッチリリース（自動）。v0.5.9 以降の変更:

- [ドキュメント] 紹介動画: 収録待機をキャプチャ可否ベースに変更 + ウィンドウサイズ安定待ち (#470) (#481)
- [ドキュメント] 紹介動画 Phase B: 制作パイプライン一式 + BGM (#470) (#480)

## [0.5.9] - 2026-07-23

- [機能追加] git タブに操作ボタン群: コミット / プル / プッシュ (#472)
  git タブのヘッダにステージ・コミット・プル・プッシュの操作ボタンを追加。
  コミットメッセージ入力欄 + ステージ済みファイル一覧表示。dispatch / CLI / MCP 1:1。
  Add git tab action buttons: stage, commit, pull, push (#472).
  Commit message input + staged file list. All operations exposed via dispatch/CLI/MCP.

- [修正] setup-mcp の登録先を Claude Code が読む場所に修正 (#476)
  `tako setup-mcp` が MCP 設定を書き込む先が Claude Code の実際の読み込みパスと
  異なっていた問題を修正。外部テスター環境でゼロコンフィグ接続が機能しなかった根因。
  Fix setup-mcp writing MCP config to the wrong location (#476).
  The registration path did not match where Claude Code actually reads MCP settings,
  causing zero-config connection to fail on external tester environments.

- [UI] リモート: ペイン一覧カードの情報量増 + role 別スタイル (#433)
  リモート PWA のペイン一覧カードに role バッジ・状態ドット・cwd・コマンド情報を追加。
  master / worker / solo を色分け表示。
  Remote PWA: richer pane cards with role badge, status dot, cwd, command info (#433).
  Color-coded styling for master / worker / solo roles.

- [修正] リモート: チャットビュー切替後の更新停止を修正 (#466)
  `claude agents --json` の一時失敗・列挙漏れで live 解決が消えると、セッション ID が
  カタログの stale 旧世代へ化け、チャットが凍結 transcript を読み続けていた。
  agents.rs に sticky live 解決（失敗時は直近成功値を保持）を追加、
  sessions.rs の resolve を last_seen_at 最新優先に変更。
  Fix remote: chat view freezing after switching panes (#466).
  Transient failures in `claude agents --json` caused the session ID to fall back to
  a stale catalog entry. Added sticky live resolution and last_seen_at-based ordering.

- [修正] リモート PWA の複数ファイル添付対応 (#463)
  チャット入力で複数ファイルを同時添付できるよう修正。
  Fix remote PWA: support multiple file attachments in chat input (#463).

- [機能追加] Code Runner: ファイル実行機能の実装 (#453)
  ファイル内 `tako:run:` 宣言または拡張子既定でワンクリック実行。
  `tako run <file>` / MCP `tako_run` + `tako_run_resolve` + `tako_run_defaults`。
  プレビューヘッダに再生ボタン + プロファイルドロップダウン（2+ 候補時）。
  復元・リロード経路での検出漏れ + Run ペイン即死の根治を含む。
  Add Code Runner: one-click file execution via `tako:run:` declarations or
  extension defaults (#453). Preview header play button with profile dropdown.
  Includes fixes for detection on restore/reload paths and Run pane instant death.

- [修正] リモート PWA の入力 textarea を改行に応じて自動リサイズ (#457)
  Fix remote PWA: auto-resize input textarea as newlines are entered (#457).

- [セキュリティ] remote daemon の TCP listen を UDS 化し identity 偽装を根治 (#287)
  remote daemon のローカル通信を TCP から Unix domain socket へ移行し、
  同一マシン上の他プロセスからの identity 偽装（XFF ヘッダ改竄）を構造的に排除。
  Migrate remote daemon local transport from TCP to Unix domain socket (#287).
  Structurally eliminates identity spoofing via XFF header forgery from co-located processes.

- [機能追加] 設定画面（Cmd+,）の全タブ実装完了（#459）
  M4: Code Runner タブ（拡張子既定テーブル + 編集 + 変数リファレンス）。
  M5: セットアップタブ（CLI 検出状態 / FDA / MCP 登録 / ルール同期 / tako setup 起動）。
  M6: スリープ防止タブ（モード / 電源条件 / 蓋閉じ）+ リモートタブ（状態 / 開始・停止）
  + 高度タブ（settings.json 表示 / 再読み込み / Finder で表示 / 関連ファイル）。
  全操作は既存 dispatch 経由で CLI / MCP との 1:1 を維持。
  Complete settings window (Cmd+,) implementation (#459).
  M4: Code Runner tab (extension defaults table + edit + variable reference).
  M5: Setup tab (CLI detection / FDA / MCP registration / rules sync / run setup).
  M6: Sleep Guard tab (mode / power / lid) + Remote tab (status / start-stop)
  + Advanced tab (settings.json viewer / reload / Finder reveal / related files).
  All operations use existing dispatches to maintain CLI/MCP 1:1 parity.

- [改善] リモート PWA チャットビューの Markdown レンダリング対応
  assistant / user メッセージを marked + DOMPurify でパース・サニタイズし、太字・
  インラインコード・コードブロック・見出し・リスト・引用・リンク・テーブル等を正しく
  表示するように改善。コードブロックは等幅フォント + 背景色付き。XSS 防止済み。
  Add Markdown rendering to the remote PWA chat view. Assistant and user messages
  are now parsed with marked and sanitized with DOMPurify, properly rendering bold,
  inline code, code blocks, headings, lists, blockquotes, links, tables, etc.
  Code blocks use monospace font with a distinct background. XSS-safe.

- [機能追加] UI の日英 i18n: 表示言語の切替（#435）
  UI 文字列をロケールキー化（`ui_text` カタログ + `tr!(日, 英)`）し、日英を切替可能に。
  既定は OS ロケール解決（環境変数 → macOS AppleLanguages）。手動切替は
  CLI `tako lang [ja|en|system]` / MCP `tako_lang` / コマンドパレット
  「表示言語を切替」の 3 経路（設定は settings.json の `language` に永続化、GUI 即時反映）。
  タブバー・パレット・ドロワー・サイドバー・右パネル・リモートパネル・更新バナー・
  close 確認・ポート検知チップ・プレビューペイン等の主要 UI を英語対応。
  Add Japanese/English i18n for the UI (#435). UI strings are externalized into a
  locale catalog (`ui_text` + `tr!(ja, en)`), with the display language resolved
  from the OS locale by default (env vars, then macOS AppleLanguages). Manual
  switching via CLI `tako lang [ja|en|system]`, MCP `tako_lang`, or the command
  palette ("Switch language"); the setting persists to settings.json and applies
  to the GUI immediately. Major surfaces (tab bar, palette, drawer, sidebar,
  panels, update banner, close dialogs, port chips, preview pane) are translated.

- [修正] 隔離/多重起動時の disablesleep 残留解除で本番の蓋閉じ防止を外さない (#449)
  `check_disablesleep_residual()` が pmset disablesleep のマシングローバル状態を
  無条件で 0 に戻していたため、本番インスタンスが busy エージェントのために正当に
  有効化した蓋閉じ防止を、隔離/検証インスタンスが起動時に一時解除する穴があった。
  TAKO_ISOLATED / 他 tako プロセス動作中 / セカンダリモードの 3 条件でスキップする
  ガードを追加。単独残留（クラッシュ後の真の残留）の解除は従来どおり動作する。
  Fix isolated/secondary instances clearing production lid-sleep prevention (#449).
  `check_disablesleep_residual()` unconditionally reset the machine-global
  `pmset disablesleep` to 0, which could momentarily disable lid-sleep prevention
  that a production instance had legitimately enabled for busy agents. Added guards
  to skip residual clearing under TAKO_ISOLATED, when another tako process is
  running, or in secondary mode. Genuine residuals after a crash are still cleared.

- [修正] 隔離起動時に remote state_dir を隔離し本番 state 破壊を防止 (#445)
  `TAKO_ISOLATED=1` での隔離起動時に `TAKO_REMOTE_STATE_DIR` が隔離されず、
  2 秒毎の `daemon_status` ポーリングが本番の remote state ファイルを削除し得た。
  一括隔離ブロックに `TAKO_REMOTE_STATE_DIR` を追加し、`daemon_status` の
  cleanup に隔離モードガードを二重防御として設置。
  Fix remote state_dir not being isolated under `TAKO_ISOLATED=1` (#445).
  The periodic `daemon_status` poll could delete production remote state files
  when running an isolated instance. Added `TAKO_REMOTE_STATE_DIR` to the
  bulk isolation block and guarded `daemon_status` cleanup in isolated mode.

- [セキュリティ] リモートの cross-origin 脆弱性を遮断 (#287)
  ペアリング済み端末上で開いた悪意あるサイトから ts.net URL へ fetch して
  ターミナル画面の読取・任意コマンド実行が可能だった穴を塞いだ。
  REST/WS の `Origin` ヘッダを daemon の `base_url` と完全一致で検証し、
  不一致・欠落を原則 403 で拒否する。CORS `Access-Control-Allow-Origin: *` を
  廃止し、許可 origin のみをエコーする方式に変更。WS upgrade では
  `Sec-WebSocket-Protocol` に `tako-remote` の提示を必須化。
  Block cross-origin terminal access on paired devices (#287).
  Any page opened on a paired phone could fetch the fixed ts.net URL to read
  terminal screens and send arbitrary input. Now the `Origin` header is
  validated against the daemon's `base_url` (exact match); mismatched or
  missing origins are rejected with 403. `Access-Control-Allow-Origin: *` is
  replaced with echoing the allowed origin only. WS upgrade now requires
  `Sec-WebSocket-Protocol: tako-remote` to be presented by the client.

- [スタイル] sleep-guard 状態チップを平易な日本語表示 + クリック詳細ポップオーバーへ刷新 (#440)
  「awake+lid」等の略語表示をやめ、「スリープ防止中」「スリープ防止中・蓋閉じOK」
  「スリープ防止中・高温注意」（高温時は赤字）の初見で意味が取れる表示に変更。
  チップクリックで現在モード・防止が効いている理由（エージェント N 体稼働中）・
  蓋を閉じたときの挙動・設定変更方法（コマンドはクリックでコピー）を平易な文章で
  解説するポップオーバーを新設（ルートオーバーレイ方式で #361 のクリップ問題を回避）。
  UI 文字列は新設の ui_text カタログモジュールに集約し、#435 の i18n（案 B）で
  ロケールキー化しやすい構造にした。
  Redesign the sleep-guard status chip with plain-language labels and a
  click-to-open explainer popover (#440). Replaces the cryptic "awake+lid"
  labels with self-explanatory Japanese text (red-tinted when the machine is
  hot), and adds a popover explaining the current mode, why sleep is being
  prevented (N busy agents), what happens when the lid closes, and how to
  change the setting (command is click-to-copy). All strings now live in a
  new ui_text catalog module structured for the upcoming i18n work (#435).

- [スタイル] リロードアイコンを円弧 + 三角矢じりのブラウザ同型デザインへ刷新 (#438)
  旧デザインは円弧 2 本 + 45° 回転の十字で、小サイズ（12px）では ✕ に誤認されていた。
  単一の 270° 円弧 + 塗り三角の矢じり（Chrome / Material のリロードと同型）へ差し替え。
  ストローク 1.6・矢じり幅はストロークの 3 倍で 12px でも潰れない比率に調整。
  ステータスバーの利用制限リロードボタンと Web ビューのリロードボタン（同一アセット）が対象。
  Redesign the reload icon as a standard arc + solid-triangle arrowhead (#438).
  The old glyph (two arcs + a 45°-rotated cross) read as an ✕ at small sizes.
  Replaced with a single 270° arc and a filled triangular arrowhead matching
  browser reload buttons, tuned to stay legible at 12px. Applies to the usage-limit
  refresh button in the status bar and the webview reload button (same asset).

- [修正] リモート: 数値 PaneId 宛の入力送信が無音失敗する問題を修正 (#428)
  input API が PaneId を "session:0.0" 形式へ変換して dispatch の tmux_session
  （セッション名を期待）へ渡し、deliver 系の `={session}:` 組み立てが
  `=session:0.0:` になり can't find pane で無音失敗していた（HTTP は 200 を返却）。
  PaneId は dispatch の pane に渡して GUI の送達検証フロー（#32/#95）を通し、
  tmux フォールバックにはセッション名のみ渡すよう修正。
  Fix remote: input to numeric PaneId silently failed to deliver (#428).
  The input API passed a "session:0.0" tmux target into dispatch's tmux_session
  (which expects a bare session name), producing an invalid `=session:0.0:`
  target. Now passes the PaneId itself so the GUI delivery-verification flow applies.

- [修正] リモート: ペインを開き直すと term ビューが無限ロードになる問題を修正 (#426, #428)
  WS の init メッセージが term ビュー DOM の未マウント中（初期 chat 表示中）に
  届くと捨てられ、update には loading 解除が無いため永久スピナーになっていた。
  2 回目以降は broadcaster の init キャッシュが接続直後（実測 0ms）に届くため
  必ず発症。init を保留して term ビューのマウント時に適用するよう修正。
  Fix remote: term view stuck loading when reopening a pane (#426, #428).
  WS init arriving before the term view DOM mounted was dropped; updates never
  clear the loading state. Reopened panes always hit this because the cached
  init arrives instantly. Init is now buffered and applied on term-view mount.

- [UI] リモート: モバイルの改行キーで送信されてしまう問題を修正 (#429)
  chat / term 入力欄の Enter を改行入力に変更（モバイルは Shift が無く改行を
  入力できなかった）。送信は送信ボタンまたは cmd/ctrl+Enter に分離。
  Fix remote: mobile Enter key sent the message instead of inserting a newline (#429).
  Enter now inserts a newline; sending is via the send button or cmd/ctrl+Enter.

- [修正] リモート: remote start が PATH 上の別世代バイナリで serve を立てる問題を修正 (#432)
  serve バイナリ解決を /Applications の安定バイナリ優先へ変更（GUI .app と serve の
  世代を揃える。検証モードでは従来どおり自バイナリ）。`tako remote status` と起動
  応答に serve_binary を表示し、稼働中 serve が解決先と食い違う場合は start が
  停止 → 再起動を案内するように変更。
  Fix remote: `remote start` could spawn a stale-generation serve from PATH (#432).
  Binary resolution now prefers the stable /Applications bundle, status/start
  expose the serve binary path, and a generation mismatch prompts a restart.

- [修正] リモート: master ペインが claude チャット画面として検出されない問題を修正 (#439)
  ペインの agent 種別判定が role 文字列だけに依存し、復元・handoff・手動起動などで
  role が空の master 相当ペインは claude と認識されずチャット UI にならなかった。
  `claude agents --json` の pid 祖先辿りでバックエンドセッションごとの稼働中 claude を
  一括解決し（実プロセスの存在証明 = ground truth）、role が無くても対話型 claude が
  動いていれば agent_type=claude + session_id を付与するよう変更。PWA は chat/term の
  自動追従を双方向化（session_id が一時的に欠けても復帰できる）。
  Fix remote: master pane not detected as a claude chat screen (#439).
  Agent-type detection depended only on the role string, so role-less master panes
  (after restore/handoff/manual launch) were never recognized as claude. Now resolves
  the live claude session per backend via pid-ancestry over `claude agents --json`
  and marks a pane as claude when an interactive claude is actually running.

- [修正] リモート: auto mode の自動実行コマンドに承認カードが出る問題を根本修正 (#425)
  承認待ちの判定を transcript の推定から**画面の permission ダイアログ実在**へ再設計した。
  旧実装（#430）は「末尾 tool_use + tool_result 未着」を承認待ちとみなしたが、これは
  auto mode のツール実行中（承認不要）と承認待ち停止の両方で成立し区別できないため、
  実行に時間のかかるツールの間じゅう誤った承認カードが出続けていた。transcript からの
  approval 付与を全廃し、v2 panes API がペイン画面を capture して permission ダイアログを
  検知したときだけ `permission_dialog` を付与する方式へ変更。PWA はこれを唯一の根拠に
  承認カードを表示し、選択肢ボタンは実ダイアログの選択肢そのもの。応答は新設の
  `POST /api/panes/:id/respond`（ダイアログ実在を再検証してから番号キー + Enter を送達）。
  Fix remote: approval cards shown for auto-mode tool calls, root-cause redesign (#425).
  Pending-approval is now determined by the actual on-screen permission dialog rather
  than transcript heuristics. The previous approach (#430) could not distinguish an
  in-progress auto-mode tool call from a genuine approval stop, so cards appeared for
  the entire duration of slow tools. Transcript-based approval is removed; the v2 panes
  API captures the pane screen and attaches `permission_dialog` only when a real dialog
  is present, answered via the new `POST /api/panes/:id/respond`.

- [修正] 赤ボタン close → Dock 復帰でウインドウサイズ・位置がデフォルトに戻る問題を修正 (#412)
  最後のウィンドウ close 時に `drop_viewport` が `window_frames` を削除し、Dock 復帰の
  `reopen_or_restore` → `open_viewport` が保存フレームを参照できずデフォルトサイズになっていた。
  Fix: window size and position not restored after red-button close → Dock reopen (#412).
  `drop_viewport` was clearing the in-memory frame cache on last-window close.

- [改善] 更新チェッカの GitHub API レート制限対策 (#416)
  gh CLI の認証トークンがあれば自動使用（60→5000req/h）、
  2 チャンネル判定を /releases 一覧の 1 リクエストに統合（旧 check_latest の Web リダイレクト
  方式を廃止）、レート制限時はキャッシュ済みの結果を補助表示付きで返すように変更。
  GitHub rate limit countermeasures for the update checker (#416).
  Automatically uses gh CLI auth token when available (60→5000req/h),
  unified two-channel check into a single /releases API request,
  and shows cached results with a note when rate-limited.

- [修正] タブ D&D 挿入位置インジケータが常に右端に固定表示される問題を修正 (#413)
  GPUI の on_drag_move が capture フェーズで全登録要素に hitbox チェックなしで発火する
  ため、+ ボタンのハンドラが常に最後に勝ってインジケータが末尾に固定されていた。
  各ハンドラに bounds.contains チェックを追加し、カーソル直下の要素だけが反応するよう修正。
  Fix tab D&D insertion indicator always appearing at the right end (#413).
  GPUI's on_drag_move fires on all registered elements in capture phase without
  hitbox checking. Added explicit bounds check to each handler.

- [修正] Web ビュー URL 入力欄フォーカス中の paste がペインに入る問題を修正 (#414)
  paste() が on_action 経由で直接呼ばれ handle_key のフォーカスチェーンを迂回していた。
  URL 入力欄・address bar・パレット・インライン編集すべてに paste 経路を追加。
  Fix paste during webview URL input focus leaking to terminal pane (#414).

- [改善] cmd+ドロップ時のハイライトを「パス入力」表示に変更 (#415)
  ファイルの cmd+ドロップ時のオーバーレイが分割ハイライトのままだったのを、
  全面パス入力表示（薄い背景 + カーソルバー + ラベル）に変更。cmd の押し離しに即時追従。
  Show "path insert" overlay instead of split highlight on cmd+drop (#415).

- [機能追加] worker 自動復旧 supervisor (#401)
  watch の検知イベント（usage_limit / api_error / limit_dialog / WORKER_DEAD /
  prompt_undelivered）に対して自動リカバリアクションを実行する常駐ロジックを追加。
  usage_limit: ダイアログ確定 → リセット時刻待ち → 続行ナッジ → busy 検証。
  api_error: バックオフ付き続行ナッジ。WORKER_DEAD: 自動 resume（既定 notify-only、opt-in）。
  prompt_undelivered: レジストリの prompt_head から自動再送。
  同一 worker で N 回（既定 3）失敗するとエスカレーション（自動停止 + 通知のみ）。
  監査ログ（supervisor.log）に全アクションを記録。
  `tako orchestrator supervisor status/set_mode/history` + MCP `tako_orchestrator_supervisor`。
  Add worker auto-recovery supervisor (#401). Automatic actions for usage_limit
  (dialog confirm → wait for reset → nudge → verify), api_error (backoff nudge),
  WORKER_DEAD (auto resume, opt-in), and prompt_undelivered (re-send). Escalation
  after N failures. Audit log + MCP/CLI 1:1.

- [機能追加] worker レジストリ: ペイン消失後も worker を追跡・watch できるように (#390)
  spawn した worker を永続レジストリ（workers.yaml）へ登録し、アプリ再起動・ペイン消失後も
  watch / status / report が tmux session / claude session ID 経由で追跡を継続する。
  pane_id 指定のままでも追跡キーが自動補完されるため既存の watch 運用は無変更で恩恵を受ける。
  `tako orchestrator workers [--all]` + MCP `tako_orchestrator_workers` で一覧、
  watch / status / report に `--worker <ID>` を追加（MCP 1:1）。
  prompt 未達検知も追加: spawn 後に transcript が生成されない claude worker を保守的な
  複合条件（猶予 4 分 + 非 busy）で検出し、worker_status の
  `prompt_delivery: undelivered` + events `prompt_undelivered` で通知する。
  spawn 側も強化: プロンプト貼り付けが claude TUI 初期化中に吸われ入力欄が空のまま
  「送信成功」と誤判定される競合を、入力欄空検出時の再貼り付けで塞いだ。
  エージェント突然死（SIGSEGV 等）も検知: session 検出済み worker の実行プロセスが
  消えると watch が `WORKER_DEAD` を発火し、レジストリの session ID から組み立てた
  `claude --resume` コマンドを提示する（自動 resume はクラッシュループ回避のためしない）。
  Add a persistent worker registry (#390). Spawned workers are recorded in
  workers.yaml so watch / status / report keep tracking via tmux session /
  claude session ID even after panes vanish or the app restarts. Adds
  `tako orchestrator workers`, `--worker <ID>` options (MCP 1:1), undelivered
  prompt detection, agent crash detection (`WORKER_DEAD` with a suggested
  `claude --resume` command), and paste-retry hardening in the spawn flow.

## [0.6.0-test.1] - 2026-07-21

> 注: このテスト版タグは実際には公開されていない（バージョン番号だけが一時的に使われた）。
> ここに並ぶ変更は v0.5.9 以降の安定版・夜間版として配布済みで、安定版としての正式提供は
> [0.6.0] にまとめてある。
> Note: this test tag was never published — only the version number was used briefly.
> Everything listed here shipped in v0.5.9 and later; [0.6.0] is the stable release that
> officially carries it.

テスト版リリース（#403）。remote 全面刷新（Tailscale Serve 一本化 + 機器ペアリング認証）と v0.5.x 期間中の全機能・修正を含む。
Test release (#403). Includes the remote transport overhaul (Tailscale Serve + device pairing auth) plus all features and fixes accumulated during the v0.5.x nightly cycle.

### Breaking / Security

- **remote transport を Tailscale Serve へ一本化** (#282): Quick Tunnel / Cloudflare relay
  Worker / 公開 Pages PWA / URL 埋め込みトークン / `--insecure` 平文 LAN モードを廃止。
  接続は tailnet 内限定・WireGuard E2E 暗号化・恒久固定 URL のみ。
  *Migrate the remote transport to Tailscale Serve; remove Quick Tunnel, the Cloudflare relay
  Worker, public Pages hosting, URL-embedded tokens, and the plaintext LAN mode.*
- **機器ペアリング二層認証を実装 + PWA を daemon 配信化** (#283):
  - 層① Tailscale identity 検証（`tailscale whois` で接続元ノードを照合）+
    層② 機器ペアリング（Mac 承認ダイアログ・role = observe/interact/manage/admin・
    devices.json 永続化）。未登録端末は画面データを 1 バイトも受け取れない。
  - 長寿命 bearer token / QR の token 埋め込み / `tako remote status --show-token` を全廃。
  - 端末失効の即時反映（接続中の WS を即切断）・interact idle timeout（15 分）・
    接続開始終了の macOS 通知・status bar インジケータ + kill switch・監査ログ
    （内容は記録しない）。
  - PWA を daemon の静的配信へ（同一 origin・バージョン一致）。ペアリング画面を新設。
  - CLI `tako remote devices list/revoke` + MCP `tako_remote_devices`（計 92 ツール）。
    **承認・権限昇格は Mac GUI 限定**（AI フルコントロール不変条件の明示的な例外）。
  *Implement two-layer device-pairing authentication and serve the PWA from the daemon
  (same-origin, version-matched); approval and role elevation are Mac-GUI-only.*


### Added / 機能追加

- **`tako remote setup` 対話ウィザード新設** (#286): Tailscale の導入検出 → brew/App Store
  案内 → ログイン確認 → MagicDNS/HTTPS 有効化ガイド → serve 設定 → 自己接続確認 →
  固定 URL の QR（PNG）表示 → スマホ側手順案内。`--yes` / `--answers` で非対話実行可。
  dispatch `RemoteSetup` + MCP `tako_remote_setup` と 1:1（101 ツール）。
  *New `tako remote setup` interactive wizard for Tailscale Serve configuration: detects
  installation, guides login/HTTPS setup, configures serve, generates QR PNG, and shows
  phone-side instructions. Non-interactive via `--yes` / `--answers`. MCP 1:1 (101 tools).*
- `tako setup` の依存チェックに tailscale を追加（任意扱い）。完了サマリ末尾に
  `tako remote setup` への案内を表示。setup changes.yaml rev 11 で既存ユーザーにも配信。
  *Added tailscale to `tako setup` dependency check (optional). Shows `tako remote setup`
  guidance at the end of setup summary. Distributed via changes.yaml rev 11.*


- **リリースチャンネル制（安定版 / テスト版）を実装** (#403): アプリ内更新チェックで安定版とテスト版を区別し、テスト版ユーザーにはテスト版の最新を案内、安定版ユーザーには安定版のみ案内する二系統配布。`release.sh --test`（prerelease リリース）/ `--promote <tag>`（テスト版を安定版に昇格）をサポート。夜間リリースはテスト版として配布。バージョン比較は `-test.N` サフィックスを正しく扱う
  *Implement release channels (stable / test) (#403): in-app update checker distinguishes stable from test builds — test users see the latest test release, stable users only see stable releases. `release.sh --test` creates a prerelease, `--promote <tag>` promotes a test release to stable. Nightly releases are distributed as test builds. Version comparison correctly handles `-test.N` suffixes.*

- 複数ウィンドウ対応: ビューポート方式で別ウィンドウに別タブを表示 (#339)
  単一アプリ状態（タブ・ペイン・tmux・discovery）を複数ウィンドウで共有し、各ウィンドウは
  表示タブだけを持つ。New Window（⌘⇧N）が状態共有の追加ウィンドウになり、タブの
  ウィンドウ間移動・persist でのウィンドウ配置復元・`tako window` CLI / MCP `tako_window`
  （101 ツール）・`tako list` へのウィンドウ情報追加（後方互換）を含む。赤ボタン close は
  複数枚ならタブを残存ウィンドウへ合流（プロセス維持）、最後の 1 枚は従来どおり
  Dock 復帰（#312）と整合

  Multi-window support: viewport model showing different tabs per window (#339).
  A single app state (tabs, panes, tmux, discovery) is shared across windows; each
  window only holds which tab it displays. New Window (⌘⇧N) now opens a
  state-sharing viewport. Includes moving tabs between windows, window layout
  persistence/restore, `tako window` CLI / MCP `tako_window` (101 tools), and
  backward-compatible window info in `tako list`. Closing a non-last window merges
  its tabs into a remaining window (processes preserved); closing the last window
  keeps the #312 Dock-revival behavior.


- orchestrator report: worker 報告の scrollback + transcript 直読 (#364)
  `tako orchestrator report` / MCP `tako_orchestrator_report` で worker の出力を
  ペイン幅に依存しない tmux スクロールバック + claude transcript 2 層で取得（100 ツール）。
  worker-status に history フィールド（履歴行数/バイト）を追加

  orchestrator report: scrollback + transcript-based worker report reading (#364).
  `tako orchestrator report` / MCP `tako_orchestrator_report` retrieves worker output
  via width-independent tmux scrollback + claude transcript two-layer approach (100 tools).
  Added history field (lines/bytes) to worker-status.


- codex の利用制限データ（primary / secondary）を実データで表示: codex TUI フッターの `primary NN%` / `secondary NN%` パターンをスクレイピングし、ステータスバーのサービス切替ドロップダウンに実データを反映。agy は CLI にレート制限表示機能が無いため「未対応」として明示 (#357)
  Codex usage limit data (primary / secondary) now displays real data: scrapes `primary NN%` / `secondary NN%` patterns from the Codex TUI footer and reflects actual data in the status bar service switcher dropdown. agy is marked as "unsupported" since the CLI lacks rate limit display (#357)

- ステータスバーの利用制限表示を改修: 「週」→「7d」表記に統一、サービス切替ドロップダウン（claude / codex / agy）を追加。サービス別の色ドット + ラベルで視覚的区別。選択は settings.json に永続化。データ経路の無いサービスは「--」で明示。CLI `tako limit-service` + MCP `tako_limit_service`（99 ツール）(#321)
  Status bar usage limit display revamp: changed "週" → "7d" notation, added service switcher dropdown (claude / codex / agy) with per-service color dot + label. Selection persists in settings.json. Services without data show "--". CLI `tako limit-service` + MCP `tako_limit_service` (99 tools) (#321)

- ターミナルペインで選択ドラッグ中にビューポート上下端へ到達すると自動スクロールして選択を継続できるようになった。端への近さでスクロール速度が変化する（最小 2 行/秒、最大 30 行/秒）。上方向はスクロールバックへの遡り、下方向は最新出力方向。alt_screen（全画面 TUI）では従来挙動を維持 (#310)
  Terminal pane now auto-scrolls during selection drag when the cursor reaches the top or bottom edge of the viewport, extending the selection into scrollback history. Scroll speed increases with proximity to the edge (2–30 lines/sec). Alt-screen (fullscreen TUI) behavior is unchanged (#310)

- タブバーのタブ D&D 並べ替え: タブを掴んで左右にドラッグすると順序が変わる。挿入位置にアクセントカラーのインジケータを表示。並び順は persist（layout.json）に自動反映。CLI `tako tab reorder` + MCP `tako_reorder_tab`（97 ツール）で操作可能 (#308)
  Tab bar drag-and-drop reorder: drag tabs left/right to change order. An accent-colored insertion indicator shows the drop position. Order persists in layout.json automatically. CLI `tako tab reorder` + MCP `tako_reorder_tab` (97 tools) (#308)

- エラーレポートの自動送信基盤（テレメトリ）: panic / 重大エラーを PII なしで Cloudflare Workers エンドポイントへ自動送信。既定 OFF（opt-in）。送信内容はすべてローカルの telemetry.log に記録される透明性設計。CLI `tako telemetry status/on/off` + MCP `tako_telemetry` で操作可能。スキーマ・保持期間 90 日・削除依頼先を docs に明記 (#333)
  Automatic error reporting (telemetry): sends panic / critical errors to a Cloudflare Workers endpoint with no PII. Disabled by default (opt-in). All sent reports are logged locally to telemetry.log for transparency. CLI `tako telemetry status/on/off` + MCP `tako_telemetry`. Schema, 90-day retention, and deletion contact documented (#333)

- シンタックスハイライト対応形式の大幅拡充: syntect デフォルト 75 構文 → bat 由来の拡張セット 210+ 構文（two-face crate）。TOML・Dockerfile・TypeScript（ネイティブ）・Swift・Kotlin・INI・DotENV・CMake 等が新たに対応。ファイル名ベースの判定も追加（Cargo.lock → TOML、CMakeLists.txt → CMake、.gitignore → Git Ignore 等）。バイナリサイズ増加は約 550KB (#320)
  Syntax highlighting coverage expansion: from 75 default syntect grammars to 210+ via two-face crate (bat-curated set). Newly supported: TOML, Dockerfile, TypeScript (native), Swift, Kotlin, INI, DotENV, CMake, and more. Filename-based detection added (Cargo.lock → TOML, CMakeLists.txt → CMake, .gitignore → Git Ignore, etc.). Binary size increase ~550KB (#320)

- `tako setup` の品質向上: 既存グローバル指示ファイルと同梱推奨ルール（7 項目）の項目レベル差分比較（不足の可能性を具体的に提示、差分ゼロは「差分なし」明示、表示のみでファイル不変）、完了サマリに「次の一歩」（`tako master` の最短導線 + プロファイルの現在値と説明）、tako 内での対話 setup 完了直後の master 開始提案。コマンド案内は最簡形に統一（default プロファイルは `tako master`、`-default` を見せない）。「最も簡単なコマンドを提案する」原則を AGENTS.md / .agent/conventions.md に明文化 (#322)
  `tako setup` quality: item-level diff of existing global instructions against bundled recommended rules (7 sections; concrete gaps reported, "no diff" stated explicitly, display-only), completion summary now includes "next steps" (shortest path via `tako master` + current profile values), and offers to start master right away when run interactively inside tako. Command guidance unified to simplest form (`tako master`, never `-default`); "suggest the simplest command" principle documented in AGENTS.md / .agent/conventions.md (#322)

- 左サイドバー（Files ツリー）の境界ドラッグリサイズ: 右端をドラッグして幅変更、最小 120px / 最大ウィンドウ幅 50% でクランプ、幅は settings.json に永続化、CLI `tako panel --sidebar-width` / MCP `sidebar_width` で操作可能 (#307)
  Sidebar drag resize: drag the right edge to adjust Files sidebar width, clamped to 120px min / 50% of window max, persisted in settings.json, controllable via CLI `tako panel --sidebar-width` / MCP `sidebar_width` (#307)

- 対話コマンドのペイン委譲 `tako run-interactive`: sudo パスワード・ブラウザ認証等のユーザー入力が必要なコマンドを可視ペインに委譲。split → タイトル設定 → コマンド投入をアトミックに実行し、exit code 回収と auto_close で後片付けまで自動化。MCP `tako_run_interactive` / `tako_run_interactive_status` + CLI 1:1（計 94 ツール）(#305)
  Interactive command delegation `tako run-interactive`: delegates commands requiring user input (sudo, browser auth) to a visible pane. Atomically splits, titles, and runs the command with exit code recovery marker. Auto-close on success (configurable). MCP `tako_run_interactive` / `tako_run_interactive_status` + CLI 1:1 (94 tools total) (#305)

- 委任台帳: spawn/run 時に task_type × model × 結果を自動蓄積 + 検収記録 CLI + ユーザーフィードバック反映 + 判断基準の二層化 (#292)
  Delegation ledger: auto-records task_type × model × outcome on spawn/run, CLI/MCP for acceptance recording (record/amend), judgment criteria two-layer injection (built-in defaults + local overrides), survey frequency control (#292)


- Displayed code, Markdown, image, and PDF previews now live-reload after external file changes (#233). Native OS file events watch only the non-recursive parent directories of displayed files; 300ms debouncing coalesces rapid AI writes, and all rereading, syntect / pulldown-cmark work, image loading, and PDF rasterization run in the background before an atomic UI swap. Scroll position, code/Markdown mode, image/PDF zoom and pan are preserved. Editing buffers are never overwritten; external changes surface through the existing conflict state. The setting defaults on, persists in `settings.json`, and is available 1:1 through dispatch `PreviewReload`, `tako preview-reload [on|off]`, and MCP `tako_preview_reload` (80 tools total). Video remains excluded so playback state is not reset
  表示中のコード・Markdown・画像・PDF が外部ファイル変更後にライブリロードされるようにした（#233）。OS ネイティブイベントで表示ファイルの親ディレクトリだけを非再帰監視し、300ms デバウンスで AI の連続 write をまとめる。再読み込み、syntect / pulldown-cmark、画像読み込み、PDF ラスタライズはすべて background で完成させてから UI を差し替える。スクロール位置、code/Markdown モード、画像/PDF の倍率とパンは保持する。編集バッファは上書きせず、既存の競合状態で通知。設定は既定 ON・`settings.json` 永続化で、dispatch `PreviewReload`、`tako preview-reload [on|off]`、MCP `tako_preview_reload`（全 80 ツール）に 1:1 公開。動画は再生状態をリセットしないため対象外


- PDF and image previews now support content zoom without resizing the pane (#234): pinch, Cmd+/Cmd-, modified scroll, header SVG controls, and a compact percentage indicator cover 25–400%; two-finger scrolling pans the enlarged content and Cmd+0 / clicking the percentage returns to fit width. PDF selection bounds follow the actual zoomed and panned page image. The same state is available 1:1 through dispatch `PreviewView`, `tako preview --zoom 150 --page 3`, and MCP `tako_preview_view` (75 tools total), including page selection, pan deltas, reset, and state reads
  PDF・画像プレビューを、ペイン寸法を変えずにコンテンツズーム可能にした（#234）: ピンチ、⌘+/⌘-、修飾キー付きスクロール、ヘッダの SVG 操作と小型倍率表示で 25〜400% に対応。拡大中は 2 本指スクロールでパンし、⌘0 / 倍率クリックで幅フィットへ戻る。PDF の選択矩形はズーム・パン済みの実ページ画像へ追従する。同じ状態を dispatch `PreviewView`、`tako preview --zoom 150 --page 3`、MCP `tako_preview_view`（全 75 ツール）へ 1:1 公開し、ページ指定・パン差分・リセット・状態取得に対応


- `tako setup` now supports claude / codex / agy end to end (#226): it detects every installed CLI, auto-selects a single candidate or presents an authenticated multi-choice list, reads available auth/plan signals without logging credentials, asks only for unavailable Claude / GPT / Google plan details, and generates a plan-sized `profiles/default.yaml` recommendation (CLI-default models, scaled effort, multi-agent delegate policy). Existing system-prompt and project customizations are preserved. A scratch-HOME/PATH verifier covers the single-Claude and multi-CLI flows
  `tako setup` を claude / codex / agy に全面対応（#226）: インストール済み CLI の全検出、単一時の自動選択、複数時の認証状態つき選択、認証情報を出力しないプラン自動検出、取得不能な Claude / GPT / Google プランだけの質問、プラン規模別 `profiles/default.yaml` 推奨（CLI 既定モデル・effort・複数エージェント delegate）を追加。既存 profile の system prompt / projects カスタマイズは保持する。スクラッチ HOME / PATH の検証スクリプトで Claude 単独・複数 CLI の両フローを実測


### Changed / 改善

- タブバーを全ウィンドウ共有にする (#380)
  どのウィンドウのタブバーにも全タブが表示され、New Window 直後から既存タブが全部
  見える。タブをクリックするとそのウィンドウへ表示が自動で移り（`tako window move-tab`
  と同一経路。「同一タブは同時に 1 ウィンドウのみ表示」の排他は維持）、他ウィンドウで
  表示中のタブには W<番号> バッジが付く。⌘数字・次/前タブ巡回も全タブ基準に統一。
  The tab bar is now shared across all windows (#380): every window shows every
  tab (immediately after New Window too). Clicking a tab moves its display to
  that window (same path as `tako window move-tab`; the one-window-per-tab
  exclusivity is kept), and tabs displayed in another window get a W<n> badge.
  Cmd+number and next/prev tab cycling now operate over all tabs.


- 復元・orphan 自動復帰の防御的堅牢化 (#381)
  空レイアウト（タブ / ペイン 0 個）の保存を拒否して既存 layout.json を保護、復元成功時に
  良品スナップショット `layout.json.good` を保全（`tako recover --apply good` で復旧可能、
  一覧にも表示）。orphan 自動復帰は unwrap / アクティブタブ前提 / split 失敗時の孤児登録を
  総点検で除去し、復帰処理全体を catch_unwind で包んでパニックでも起動を続行する
  （9 セッション一括復帰 ×5 回 + 復元併発 ×2 回の隔離反復で安定を実測）。
  Hardened restore and orphan auto-recovery: empty layouts are rejected on save,
  a known-good snapshot (`layout.json.good`) is preserved after each successful
  restore (restorable via `tako recover --apply good`), and the recovery path was
  audited (no unwrap / active-tab assumptions / orphaned registrations) and wrapped
  in catch_unwind so a panic can no longer take down the whole app at startup.


- タブ D&D 並べ替え時のドロップ先挿入位置インジケータを改善 (#371)
  ドラッグ中に挿入位置を示す縦線バー（3px + accent glow）を表示、ソースタブを
  半透明 + 点線ボーダーで「掴まれた」状態に変化。ライト/ダーク両テーマ対応。
  Tab D&D indicator now shows a vertical bar (3px + accent glow) at the drop
  position, and the dragged tab becomes translucent with a dashed border.


- claude session スキャンの Node 起動コスト削減 (#368)
  `claude agents --json` の 5 秒毎無条件実行（1 コア 4% 相当の常時消費）を 3 層で最適化:
  スキャン間隔 5s→30s + イベント駆動即時スキャン、前段ガード（実行中子プロセスの
  有無で Node 起動自体をスキップ）、TTL 2s→5s（watch 重複抑制）。
  アイドル時の Node 起動を完全排除（実測 12 回/分→0 回/分）

  Reduce CPU cost of the claude session scanner (#368). The unconditional
  5-second `claude agents --json` poll (≈4% of one core) is optimised in three
  layers: scan interval 5s→30s with event-driven immediate re-scan on spawn /
  prompt delivery, a pre-check guard that skips the Node launch entirely when no
  child processes are running in backend sessions, and TTL 2s→5s to deduplicate
  watch/worker_status calls. Idle Node launches drop from 12/min to 0/min.

- sleep guard の busy 判定を UI スレッドから background へ移動 (#340)
  persist 復元後の Unknown ペイン常在時、2 秒毎の子プロセス判定（tmux + ps 実行）が
  UI スレッドを p50 42ms 専有し続けていた（#324 で導入、#212 の pmset と同型）。
  判定を background executor へ移し、UI 側は Unknown ペインの収集のみに変更

  Move sleep guard busy detection off the UI thread to the background (#340).
  With Unknown panes persisting after restore, the 2-second child-process check
  (spawning tmux + ps) was occupying the UI thread for p50 42ms per tick
  (introduced in #324; same pattern as the #212 pmset issue). The check now runs
  on the background executor; the UI thread only collects Unknown pane names.


- `tako setup` now completes the standard authenticated single-CLI flow with zero questions (#262): values resolve in detected → previous → default order with source labels, repeated runs are idempotent, detection wins over stale previous plans with an explicit notice, and a final summary replaces repeated confirmations and the unconditional setup-agent dialog. `--yes` is stdin-independent; `--answers <json|@file|->` supplies agent, plans, instructions, profile, projects, orchestrator behavior, and sleep guard non-interactively. The same payload is available through dispatch `SetupRun` and MCP `tako_setup`, enabling an AI to translate Japanese preferences into a complete setup. `--review` retains the explicit conversational review path
  `tako setup` の認証済み単一 CLI 標準フローを質問ゼロへ刷新（#262）。値を detected → previous → default の順に source ラベルつきで解決し、再実行を冪等化。前回プランと再検出値が違えば通知して検出値を優先し、確認連打と setup agent の無条件起動を最終サマリへ置換した。`--yes` は標準入力非依存、`--answers <json|@file|->` は agent・plan・指示・profile・projects・orchestrator 挙動・sleep guard を非対話指定できる。同じペイロードを dispatch `SetupRun` / MCP `tako_setup` に公開し、AI が日本語の希望を完全な setup へ変換可能にした。明示的な対話見直しは `--review` で維持


### Fixed / 修正

- 赤ボタン close → Dock 復帰の TakoApp 二重生成による全タブ消失を根治 (#381)
  最後のウィンドウを赤ボタンで閉じて Dock から復帰すると TakoApp が再生成され、
  旧インスタンスがゾンビ化（CLI / MCP 接続先の分裂・layout 保存の競合）、復元 spawn の
  `-A -D` がゾンビ側の tmux クライアントを強奪して Exited 連鎖 → 縮退 layout 上書き・
  silent death を起こしていた。Dock 復帰・メニューの New Window は生存ワークスペースの
  ウィンドウを開き直す方式に変更（復元も spawn も経ない）。「最後の 1 枚」判定も
  論理ウィンドウ数から GPUI ウィンドウ数に修正。あわせてパニックのローカル記録
  （`<data_dir>/panic.log`、テレメトリ設定と無関係に常時）と終了処理の開始ログを追加し、
  痕跡なしのプロセス消滅を事後調査できるようにした。
  Fixed total tab loss caused by duplicated TakoApp instances on red-button close →
  Dock reopen: the stale instance kept running (split CLI/MCP endpoints, conflicting
  layout saves) and the new instance's restore spawn (`-A -D`) took over its tmux
  clients, cascading pane exits into a degraded layout overwrite or silent death.
  Dock reopen and menu New Window now reopen windows of the live workspace without
  re-restoring. Also added always-on local panic logging (`panic.log`) and an
  app-quit trace for post-mortem of silent process deaths.


- Web ビューにフォーカスがあるとき tako のグローバルショートカット（⌘K / ⌘T / ⌘W 等）が効かない問題を修正: macOS の NSEvent local monitor で ⌘ キーイベントを先取りし、first responder が WKWebView なら GPUI の content view へ戻す。⌘C/⌘V 等の編集系は webview へそのまま渡す。コマンドパレット等のオーバーレイ表示中は webview を非表示にして重なりも解消 (#326)
  Fixed global shortcuts (Cmd+K / Cmd+T / Cmd+W, etc.) not working when a Web view pane has focus: installed a macOS NSEvent local monitor that intercepts Cmd-modified key events and switches the first responder from WKWebView back to the GPUI content view for tako shortcuts while passing editing keys (Cmd+C/V, etc.) through to the webview. Also hides webviews when overlays (command palette, close confirm) are active to prevent z-order conflicts (#326)

- master ペインの workers ドロップダウンの一覧項目に背景色がなく背後のターミナル文字が透けて見える問題を修正: GPUI の描画順でメニューがターミナルテキストエリアの前に描画されていたのをペイン div の最後尾に移動 (#341)
  Fixed workers dropdown list items having no background with terminal text bleeding through: moved the absolute-positioned menu to be painted last within the pane div, after the terminal text area (#341)

- IME の変換候補ウィンドウが途中から表示されなくなる問題を修正: GPUI の focus 喪失（外部 a11y 経由の blur 等）で input handler が登録されなくなり、日本語 IM の printable キーが IME を素通りして ASCII のまま terminal へ入り続ける構造欠陥に、render での focus 自己修復を追加。変換中ペインの close で IME 状態を畳む・確定先の stale ペイン防御・zed 準拠の invalidateCharacterCoordinates 呼び出し（確定時 / フォーカスペイン切替時）も追加 (#332)
  Fixed IME conversion candidate window disappearing mid-session: when GPUI focus is lost (e.g. externally-triggered a11y blur) the input handler is never registered, so Japanese IME printable keys bypass the IME and land as raw ASCII. Added focus self-healing in render, folding of IME composition state when its target pane closes, stale commit-target fallback to the focused pane, and zed-style invalidateCharacterCoordinates on commit / pane-focus change (#332)

- PDF プレビューのリンク ⌘クリックが無反応だった問題を根治: ページ画像 bounds をテキストレイヤからの逆算ではなく描画時に直接記録する方式に変更。テキストのないページでもリンクが動作し、全描画ページのリンクをチェック、ホバー時のカーソル変化 + 下線ハイライトを追加 (#315)
  Fixed PDF preview link Cmd+click being unresponsive: page image bounds are now recorded directly during rendering instead of reverse-estimated from text layers. Links work on text-free pages, hit-testing checks all rendered pages, and hover visual feedback (cursor + underline) was added (#315)

- sleep-guard: 蓋閉じ運用時にディスプレイが点灯したままになる問題を修正。disablesleep=1 中に蓋閉じを検知したら pmset displaysleepnow で画面だけ消灯 (#311)
  sleep-guard: fixed display staying on when lid is closed with disablesleep=1. Now forces display sleep via pmset displaysleepnow when lid closure is detected while system sleep is disabled (#311)

- TAKO_ISOLATED の隔離セルフテストが本番 ledger.yaml に書き込む問題を修正: orchestrator の config_dir を data_dir() ベースに切り替え + ledger prune コマンドの追加（CLI / MCP 1:1）(#303)
  Fixed isolated selftest writing to production ledger.yaml: switched orchestrator config_dir to data_dir()-based resolution (respects TAKO_DATA_DIR / TAKO_ISOLATED) + added ledger prune action for cleanup (CLI / MCP 1:1) (#303)

- MCP 登録パスが消失しても検知・自己修復されない問題を修正: 安定パス優先解決 + ヘルスチェック + master 起動時警告 (#299)
  Fixed MCP registration pointing to a dead binary path going undetected: stable path resolution (/Applications priority), health check on existing registrations, and master startup warning (#299)

- master がタスク受付時に登録プロジェクトの照合を最優先で行うよう順序制約を追加（プロジェクト名の誤認防止）(#263)
  Added project resolution gate (Step 0) to master task intake: registered projects are matched before general exploration or browser access (#263)

- nightly-release が launchd 環境（npm 不在の PATH）で GitHub Release 未作成のまま停止する問題を修正 (#297)
  Fixed nightly-release stopping without creating GitHub Release when npm is not in PATH (launchd environment) (#297)


- Preview image memory is now bounded by a configurable byte-budgeted LRU (#258). PDF pages are decoded only around the visible page, and eviction explicitly removes both GPUI CPU assets and GPU atlas textures; replaced video frames are also dropped from the atlas. Live reload rasterization is single-flight with one latest retry, completed async run history is capped at 256, and `tako preview-cache [max_mb]` / MCP `tako_preview_cache` expose the 512MiB default budget and live usage
  プレビュー画像メモリを設定可能なバイト予算つき LRU で上限化（#258）。PDF は表示ページ近傍だけをデコードし、退避時は GPUI の CPU asset と GPU atlas texture の両方を明示解放し、置換済み動画フレームも atlas から除去する。ライブリロードのラスタライズは single-flight + 最新 1 件再実行、非同期 run 完了履歴は 256 件上限とし、`tako preview-cache [max_mb]` / MCP `tako_preview_cache` で既定 512MiB の予算と利用状況を公開


- PDF text selection no longer turns into a whole-document selection when dragging from line gaps or page margins (#231). PDF pages are also re-rasterized in the background at the quantized device scale × zoom × viewport width, making Retina and zoomed text sharp while preserving the path-and-raster-keyed `PreviewImageCache`
  PDF の行間・ページ余白からドラッグしたとき全文選択になる不具合を修正（#231）。PDF ページは device scale × zoom × 表示幅を量子化した解像度で background 再ラスタライズし、path + raster key の `PreviewImageCache` を維持したまま Retina・ズーム表示の文字を鮮明化


- UI thread no longer blocks on a `pmset` subprocess every 2 seconds (#212): the sleep-guard AC-power check (introduced in v0.5.0 via #173) ran `pmset -g batt` synchronously on the UI thread from the 2-second periodic tick — 20–30ms per call even when idle, stretching to multi-second stalls under CPU saturation (e.g. 4 parallel `cargo build` workers), which surfaced as a sluggish screen, flickering terminal text, and janky scrolling. Replaced with an IOKit FFI call (`IOPSGetTimeRemainingEstimate`, microseconds). Measured: isolated idle instance `periodic_prep` p50 17–59ms / max 116ms → p50 0ms / max 8ms. Also: per-step sub-spans (`periodic_prep:*`) added to perf diagnostics for future attribution, and perf.log lines no longer interleave when written from multiple threads
  UI スレッドが 2 秒毎に `pmset` サブプロセスでブロックされる問題を修正（#212）: sleep guard の AC 電源判定（v0.5.0 の #173 で導入）が 2 秒毎の定期 tick から `pmset -g batt` を UI スレッドで同期実行しており、アイドルでも 1 回 20〜30ms、CPU 飽和時（cargo build 4 並走等）は秒級まで伸びて「画面が重い・ターミナル表記の点滅・スクロールもっさり」として顕在化していた。IOKit FFI（`IOPSGetTimeRemainingEstimate`、マイクロ秒）へ置換。実測: 隔離アイドル環境の `periodic_prep` p50 17〜59ms / max 116ms → p50 0ms / max 8ms。あわせて perf 診断にステップ別サブスパン（`periodic_prep:*`）を追加し、perf.log の複数スレッド並行書き込みによる行混線も修正


### Documentation / ドキュメント

- threat model を `.agent/threat-model-remote.md` に新設（信頼境界・Tailscale 侵害時の
  挙動・CT log 露出・ペアリング承認の人間限定・残存リスク）。
  `.agent/architecture.md` の「リモート機能は持たない」矛盾を解消。
  *New threat model at `.agent/threat-model-remote.md`. Resolved "no remote" contradiction
  in architecture.md.*
## [0.5.8] - 2026-07-20

Nightly patch release (automated). Changes since v0.5.7:
夜間パッチリリース（自動）。v0.5.7 以降の変更:

- [ドキュメント] activeContext / progress を #381 完了で更新
- [修正] 赤ボタン close → Dock 復帰の TakoApp 二重生成による全タブ消失を根治 + 復元の防御的堅牢化 (#381) (#400)
- [機能追加] Finder D&D 改善: ツリー追加 + cmd ドロップ出し分け (#219, #21) (#399)
- [改善] Web ビュー改善: target=_blank 対応 / SVG ツールバー / アドレスバー (#335, #336, #337) (#398)
- [改善] セルフテスト基盤改善: スナップショット検証化 + flaky 安定化 (#358, #343) (#397)
- [修正] Web dock URL 入力のセルフテスト項目 78 を追加 (#375)
- [ドキュメント] activeContext / progress を #391 修正完了で更新
- [修正] setup: 対話エージェントの既定起動を復元 (#391) (#396)
- [機能追加] PDF プレビューのドラッグ選択で端到達時の自動スクロールとページまたぎ選択 (#309) (#395)
- [修正] リサイズ・レイアウト変化時のペイン暗転を根治 (#385) (#394)
- [ドキュメント] activeContext / progress を #357 完了で更新
- [スタイル] UI 掃除: workers 起動ボタン + 失敗トースト/再試行を撤去 (#392)
- [改善] 利用制限表示にリロードボタン追加 + agy を unsupported 明示表示に (#357) (#393)
- [ドキュメント] activeContext / progress を #372 修正完了で更新
- [修正] sleep-guard: 全バックエンドの子プロセス判定で busy 漏れを根治 (#372) (#389)
- [改善] エラーレポート自動送信の Phase 2: 送信キュー・PII マスキング強化・重大エラーフック (#333) (#388)
- [ドキュメント] activeContext / progress を #369 + #374 修正完了で更新
- [改善] orchestrator: probe 一括化 + report --messages (#369 #374) (#387)
- [ドキュメント] activeContext / progress を #315 R2 修正完了で更新
- [修正] PDF リンクの cmd ホバー/クリックが .app 環境で不発になる問題を根治 (#315) (#386)
- [修正] verify_pid_identity の fail-open を fail-safe に変更 (#329) (#384)
- [ドキュメント] activeContext / progress を #375 修正完了で更新
- [ドキュメント] activeContext / progress を #378 実装完了で更新
- [修正] Web dock URL 入力欄のフォーカス不在を修正 (#375) (#383)
- [機能追加] タブ名の自動命名: source パラメータ + 命名規則設定 + master プロンプト追記 (#378) (#382)
- [改善] claude session スキャンの Node 起動コスト削減 (#368) (#376)
- [ドキュメント] activeContext / progress を #371 実装完了で更新
- [スタイル] タブ D&D 並べ替えのドロップ先挿入位置インジケータを実装 (#371) (#373)

## [0.5.7] - 2026-07-19

Nightly patch release (automated). Changes since v0.5.6:
夜間パッチリリース（自動）。v0.5.6 以降の変更:

- [ドキュメント] activeContext / progress を #340 監査完了で更新
- [改善] sleep guard の busy 判定を UI スレッドから background へ移動 (#340) (#370)
- [ドキュメント] activeContext / progress を #339 実装完了で更新
- [機能追加] 複数ウィンドウ対応: ビューポート方式で別ウィンドウに別タブを表示 (#339) (#367)
- [ドキュメント] activeContext / progress を #364 実装完了で更新
- [機能追加] orchestrator report: scrollback + transcript 2 層で worker 報告を取得 (#364) (#366)
- [ドキュメント] activeContext / progress を #338 再修正完了で更新
- [修正] チェンジログビューの git 検出が .app 環境で全滅する問題を根治 (#338) (#365)
- [ドキュメント] activeContext / progress を #308 再修正完了で更新
- [ドキュメント] activeContext / progress を #312 再修正完了で更新
- [修正] タブ D&D がウインドウ移動に食われる競合を根治 (#308) (#363)
- [修正] 赤ボタン close → Dock 復帰でタブが空になるバグを根治 (#312) (#362)
- [ドキュメント] activeContext / progress を #321 再修正完了で更新
- [修正] ステータスバーのサービス切替ドロップダウンが開かない問題を根治 (#321) (#361)

## [0.5.6] - 2026-07-18

Nightly patch release (automated). Changes since v0.5.5:
夜間パッチリリース（自動）。v0.5.5 以降の変更:

- [ドキュメント] activeContext / progress を #287 修正完了で更新
- [改善] Web ビューの読み込み失敗にエラー表示 + リトライ導線を追加 (#327) (#360)
- [ドキュメント] activeContext / progress を #357 完了で更新
- [機能追加] codex の利用制限データ取得: ドロップダウンの「--」を実データに (#357) (#359)
- [修正] IME 変換候補ウィンドウが途中から表示されなくなる問題を修正 (#332) (#350)
- [改善] tako setup の品質向上: ルール項目比較・次の一歩案内・最簡形コマンド案内 (#322) (#330)
- [修正] Web ビューフォーカス時のグローバルショートカット不発を修正 (#326) (#354)
- [機能追加] ステータスバー利用制限表示の改修: サービス切替ドロップダウン + 7d 表記 (#321) (#355)
- [修正] MCP ツールカタログ期待値を 98 に修正（#308 と #338 の squash merge 競合） (#356)
- [機能追加] ターミナルの選択ドラッグ中に上下端到達で自動スクロール (#310) (#353)
- [機能追加] タブバーの D&D 並べ替え + CLI/MCP 操作 (#308) (#352)
- [機能追加] プレビューペインにチェンジログビュー切替 (#338) (#348)
- [ドキュメント] activeContext / progress を #320 完了で更新
- [修正] workers ドロップダウンの背景透過を修正 (#341) (#346)
- [改善] シンタックスハイライト対応形式を 75→210+ に拡充 (#320) (#351)
- [ドキュメント] activeContext / progress を #314 完了で更新
- [改善] ファイルツリー右クリメニュー改善: デフォルトアプリ/アプリ選択で開く + 見切れ修正 (#314) (#349)
- [ドキュメント] activeContext / progress を #333 完了で更新
- [機能追加] エラーレポートの自動送信基盤（テレメトリ）(#333) (#345)
- [修正] 不正 URL による Web ビュー panic クラッシュを根治 (#334) (#347)
- [機能追加] worker の permission ダイアログ検知 + 構造化応答 API (#319) (#344)
- [修正] run-interactive の余分な Enter 注入と exit マーカー行頭限定を根治 (#325) (#342)
- [ドキュメント] activeContext / progress を #313 完了で更新
- [修正] git タブがファイルツリーの表示リポジトリに追随しない問題を根治 (#313) (#331)
- [ドキュメント] activeContext / progress を #324 完了で更新
- [修正] sleep-guard の busy_agents が復元 worker を数えない問題を根治 (#324) (#328)
- [ドキュメント] activeContext / progress を #315 完了で更新
- [修正] PDF プレビューのリンク ⌘クリック無反応を根治 (#315) (#323)
- [ドキュメント] activeContext / progress を #312 完了で更新
- [修正] macOS ウインドウ操作: タブバードラッグ移動 + 赤ボタン後の Dock 復帰 (#312) (#318)
- [修正] sleep-guard: 蓋閉じ運用時にディスプレイが点灯したままになる問題を修正 (#311) (#317)
- [ドキュメント] activeContext / progress を #307 完了で更新
- [機能追加] 左サイドバーのドラッグリサイズ + 幅の永続化・CLI/MCP 操作 (#307) (#316)
- [機能追加] 対話コマンドのペイン委譲 run-interactive を MCP/CLI の標準動作として実装 (#305) (#306)
- [修正] TAKO_ISOLATED の隔離セルフテストが本番 ledger.yaml に書き込む問題を根治 (#303) (#304)
- [修正] MCP 登録パス消失の検知・自己修復を追加 (#299) (#302)
- [機能追加] 委任台帳: タスク×モデル×結果の自動蓄積 + 検収記録 CLI + 判断基準の二層化 (#292) (#301)
- [修正] master タスク受付にプロジェクト照合の順序制約を追加 (#263) (#300)
- [修正] nightly-release の npm 不在による GitHub Release 未作成を根治 (#297) (#298)
- [修正] agents idle をバックグラウンドシェルの子プロセスで覆さない (#289) (#293)

## [0.5.5] - 2026-07-17

Nightly patch release (automated). Changes since v0.5.4:
夜間パッチリリース（自動）。v0.5.4 以降の変更:

- [機能追加] setup 完了後にエージェント起動ランチャーを追加 (#295) (#296)
- [改善] remote の dispatch 統合 + WS broadcaster 化 + API v2 (#281) (#294)
- [修正] remote daemon の封じ込め修正 (#280) (#290)
- [修正] self/spawn の caller 解決に pid 祖先辿りを一次化 (#288) (#291)
- [ドキュメント] Tailscale Serve PoC 実測レポート (#279)
- [ドキュメント] tako remote 全面刷新計画（Tailscale一本化 + UI刷新）に改訂

## [0.5.3] - 2026-07-15

Nightly patch release (automated). Changes since v0.5.2:
夜間パッチリリース（自動）。v0.5.2 以降の変更:

- [ドキュメント] Issue 258の完了状態を記録 (#258) (#261)
- [修正] アプリ全体のメモリ肥大を抑制 (#258) (#260)
- [修正] PDF プレビューの周期的暗転を根治: イベントフィルタ強化 + ファイルスタンプ比較 + ダブルバッファ化 (#257) (#259)

## [0.5.2] - 2026-07-15

Nightly patch release (automated). Changes since v0.5.1:
夜間パッチリリース（自動）。v0.5.1 以降の変更:

- [修正] MCP 全ツールの未知パラメータを検出してエラーにする (#227) (#255)
- [改善] tmux タブのリファクタ: 表示情報の充実・復帰ボタン・orphan 判定改良 (#183) (#254)
- [機能追加] プレビューペインのバックグラウンド退避対応 (#230) (#253)
- [機能追加] 受け入れゲートの状態機械: タスクに機械検証可能な述語を持たせる (#244) (#252)
- [機能追加] プレビュー目次ナビゲーションを実装 (#232) (#251)
- [機能追加] worker 異常イベントの種別拡張: question / model_switched / context_high (#243) (#250)
- [機能追加] worker タスクのチェックポイント永続化と resume 操作 (#242) (#249)
- [ドキュメント] #233 の完了状態を記録 (#248)
- [機能追加] プレビューのライブリロードを実装 (#233) (#247)
- [機能追加] メニューバー拡充: Open Directory/Repository/Remote/Recent + CLI/MCP 1:1 (#20) (#246)
- [ドキュメント] LangGraph 概念の tako 翻訳: オーケストレーション設計メモ (#161) (#245)
- [ドキュメント] PDF品質改善とズームの完了状態を記録 (#231) (#234) (#241)
- PDFプレビュー品質改善とPDF・画像ズーム対応 (#231 / #234) (#240)
- [修正] nightly-release.sh: worktree からの launchd 登録で本体リポへ正規化 (#205) (#239)
- [修正] AI のコマンド操作でフォーカスを奪わないよう統一 (#211) (#238)
- [改善] 狭ペインのヘッダを「...」メニューに集約: 最小化/クローズを選択式に (#229) (#237)
- [機能追加] 外部ファイル D&D の挙動をドロップ先で出し分け (#21) (#236)
- [機能追加] setup をマルチエージェント対応 (#226) (#235)
- [修正] worker の idle/busy 検知精度を改善: 偽 IDLE 根治 + 停滞検知 + 折りたたみ対策 (#224) (#228)
- [改善] 小ペインでの UI 見切れ解消 + プレビューヘッダ刷新 + 右クリックメニュー (#185) (#225)
- [機能追加] ペインのタブ横断 D&D: タブバーへドロップで新タブ化・既存タブへドロップで合流 (#209) (#223)
- [改善] タブバーのオーバーフロー対応: タブ幅自動縮小 + 横スクロール + 自動スクロールイン (#208) (#222)
- [ドキュメント] progress.md に #210/#217 のエントリを追記 + .vite/ を gitignore へ
- [スタイル] UI 大刷新: Claude Design カンプの忠実再現 + 絵文字全廃 + 新規コントロール (#217) (#221)
- [機能追加] sleep-guard の蓋閉じ（lid-close）対応 (#218) (#220)
- [修正] UI スレッドの pmset 同期実行を IOKit FFI へ置換し画面の重さ・点滅を根治 (#212) (#216)
- [修正] 復元後の master role 消失と同一プロファイル複数 master の self/spawn 誤認を根治 (#210) (#215)
- [機能追加] ステータスバーの 🌐 ボタンから Web ビューペインを開く (#207) (#214)
- [改善] mp4 プレビューの操作性改善: ホバー時刻・音量・ループ (#22) (#213)

## [0.5.1] - 2026-07-14

Nightly patch release (automated). Changes since v0.5.0:
夜間パッチリリース（自動）。v0.5.0 以降の変更:

- [改善] プレビュー検索の polish: ヒットハイライト描画・フィールドクリックフォーカス・IME 未確定表示 (#200) (#206)
- [リファクタ] ControlHost trait を 8 つの責務別サブトレイトへ分割 (#86) (#204)
- [改善] MCP HTTP サーバーをリクエスト毎スレッド化し並行処理を可能にする (#84) (#203)
- [機能追加] タブ単位の退避を CLI / MCP から操作可能にする (#85) (#202)
- [機能追加] orchestrator_run の非同期化 (#121) (#201)
- [修正] 検索バーの GUI 直接テキスト入力を実装 (#195)
- [機能追加] master 自己特定 + ctx 監視 + handoff コマンド (#123, #193) (#198)
- [機能追加] プレビュー編集の強化: 自動保存・undo/redo・検索/置換 (#195) (#197)
- [機能追加] セッション会話ログの管理と復元: カタログ + ペイン平文ログ (#112) (#196)
- [ドキュメント] CHANGELOG: #165 レイアウトエンジンを [0.4.0] から [0.5.0] へ移動 (#165)

## [0.5.0] - 2026-07-14

### Added

- Background persistence now automatically recovers orphan tmux sessions on startup (#191): when tako restarts after a crash or `kill -9` where layout.json couldn't be saved in time, surviving `tako-*` sessions are auto-discovered and placed into a "Recovery" tab — no manual `tako recover` or `tako tmux open` needed. Recovered sessions join the protected set so orphan cleanup won't kill them. Secondary mode, persist OFF, and tmux-absent environments are unaffected
  バックグラウンド永続化が起動時に orphan tmux セッションを自動復帰するようになった（#191）: クラッシュや kill -9 で layout.json の保存が間に合わなかった場合、生存している `tako-*` セッションを自動発見し「復帰」タブにまとめて配置する。手動の `tako recover` / `tako tmux open` が不要に。復帰セッションは保護リストに入るため orphan cleanup で kill されない。セカンダリモード・persist OFF・tmux 不在では影響なし

- Sleep prevention via IOKit power assertions (#173): new `tako sleep-guard status/set` + MCP `tako_sleep_guard` (61 tools) prevent idle sleep while agents are running. Three modes: `off` / `on` (always awake) / `while-agents-running` (automatic), with power condition `ac-only` / `always`. Settings persist to config.yaml. Status bar shows a ☕ badge while the assertion is held. App Nap is also disabled. `tako setup` gains a sleep-prevention level chooser (setup changelog rev 7)
  IOKit 電源アサーションによるスリープ防止機能（#173）: `tako sleep-guard status/set` + MCP `tako_sleep_guard`（計 61 ツール）でエージェント実行中のアイドルスリープを防止する。3 モード: `off` / `on`（常時）/ `while-agents-running`（自動）、電源条件 `ac-only` / `always`。設定は config.yaml に永続化。アサーション保持中はステータスバーに ☕ バッジを表示。App Nap も無効化。`tako setup` にスリープ防止レベルの選択を追加（setup changelog rev 7）

- Close confirmation dialog for tabs and panes (#172): clicking the × button now shows a summary of what will be lost (pane count, running processes, active workers, tmux sessions) and asks for confirmation. cmd+click bypasses the dialog for power users. Enter confirms, Esc/background-click cancels. The setting persists in config.yaml (`confirm_close`, default true). `tako confirm-close` (CLI) + MCP `tako_confirm_close` (60 tools)
  タブ・ペインの × ボタンに確認ダイアログを追加（#172）: × クリックで失われるもの（ペイン数・実行中プロセス・稼働中 worker・tmux セッション）を要約表示し確認を求める。cmd+クリックでダイアログをスキップして即クローズ（パワーユーザー動線）。Enter=確定 / Esc・背景クリック=キャンセル。config.yaml に永続化（`confirm_close`、既定 true）。CLI `tako confirm-close` + MCP `tako_confirm_close`（計 60 ツール）

- Major terminal scrolling overhaul — pixel-based rendering, local history mirror, enhanced scrollbar (#159): scrolling is now sub-line smooth (Zed editor's line-fraction approach adapted for bottom-anchored terminals) instead of discrete line jumps. Trackpad inertia uses macOS momentum events natively. For tmux-backed panes, the old copy-mode approach (which ate keystrokes and stuttered on each round-trip) is replaced with a local history mirror (`scroll_mirror`): history is captured from tmux in 500-line ANSI chunks and rendered entirely locally — no more key swallowing or latency. The scrollbar gains hover persistence, thumb thickening, track visibility on hover, and continuous (sub-line) thumb positioning with drag follow. All scroll operations go through the same path for CLI/MCP (`backend_scroll_view`) as the UI (development invariant)
  ターミナルスクロールの大幅改善 — ピクセル単位描画・ローカル履歴ミラー・スクロールバー強化（#159）: 1 行単位の離散ジャンプからサブライン単位のスムーススクロールへ全面刷新（Zed エディタの行小数方式をターミナルの下端アンカーに翻案）。トラックパッドの慣性スクロールは macOS の momentum イベントでネイティブに動作。tmux バックエンドペインでは旧 copy-mode 方式（キー飲み込み・往復レイテンシによるカクつき）を廃止し、ローカル履歴ミラー（`scroll_mirror`）へ置換: 500 行チャンクの ANSI キャプチャを完全ローカルで描画し、キー消失と遅延を構造的に解消。スクロールバーはホバー維持・サム太化・トラック表示・サブライン連続位置と追従ドラッグを追加。CLI / MCP の Scroll 操作も UI と同一経路（`backend_scroll_view`、開発不変条件）

- Nightly patch releases now run locally via launchd (#166): `scripts/nightly-release.sh` replaces the failed cloud routine — runs daily at 5:00 via launchd, auto-bumps patch version + generates CHANGELOG section + builds + tags + publishes a GitHub Release with the macOS binary when main has changes since the last tag. Safety: no-op on clean main / dirty worktree / manual release in progress / concurrent run. `--dry-run` for testing, `--install-launchd` / `--uninstall-launchd` for job management
  夜間パッチリリースを launchd ローカルジョブ化（#166）: 失敗し続けていたクラウドルーチンを `scripts/nightly-release.sh` に置換。launchd で毎日 5:00 に実行し、前回タグ以降に main へ変更があれば patch bump → CHANGELOG 自動節 → ビルド → バイナリ付き GitHub Release を自動作成する。安全装置: 変更なし / dirty worktree / 手動リリース進行中 / 多重起動でスキップ。`--dry-run` でテスト、`--install-launchd` / `--uninstall-launchd` でジョブ管理

- Worker spawn layout engine (#165): spawning workers no longer squeezes every pane into ever-thinner columns. With the new default `master-reserved` policy, the spawning pane (master) keeps its share of the screen (default 50%, configurable 0.1–0.9) and workers tile inside a dedicated worker area on its right: `grid` (1 worker = full area → 2 = stacked → 3–4 = quadrant cross → more columns as needed, default) or `spiral` (alternating half-splits, golden-ratio style). The worker area is recognized via each pane's `spawned_by` chain, so panes the user opened manually are never rearranged — when a worker closes (MCP/CLI close, UI ×, or process exit), only the worker area reflows and master/user panes keep their exact rectangles. Configure via config.yaml `spawn_layout`, `tako orchestrator layout [--policy master-reserved|legacy] [--master-ratio 0.5] [--algorithm grid|spiral]`, or the new MCP tool `tako_orchestrator_layout` (59 tools total); `legacy` restores the old right-split behavior. Master/solo system prompts now instruct agents to prioritize the readability of the master pane and user-opened panes when rearranging layouts
  worker spawn のレイアウトエンジンを新設（#165）: spawn のたびに全ペインが横へ等分圧縮される問題を解消。新既定の `master-reserved` ポリシーでは spawn 元（master）が画面の取り分（既定 50%、0.1〜0.9 で設定可）を維持し、worker は右側の worker 領域内に配置される: `grid`（1 体=全面 → 2 体=上下 → 3〜4 体=十字四分割 → 以降は列を追加。既定）/ `spiral`（縦横交互の半分割、黄金比風）。worker 領域は各ペインの `spawned_by` チェーンで認識するため、ユーザーが手動で開いたペインが再配置されることはない — worker の close（MCP/CLI・UI の ×・プロセス exit）時も領域内だけがリフローされ、master とユーザー由来ペインの矩形は不変。設定は config.yaml の `spawn_layout`、`tako orchestrator layout [--policy master-reserved|legacy] [--master-ratio 0.5] [--algorithm grid|spiral]`、新 MCP ツール `tako_orchestrator_layout`（計 59 ツール）から。`legacy` で従来の右等分割へ戻せる。master / solo の system prompt に「レイアウト操作時は master とユーザー由来ペインの可読性を最優先する」行動規範を追記

- `tako orchestrator watch` now emits a `WORKER_ERROR: tako:<pane> (<kind>)` event when a worker stalls on a known error pattern instead of reporting a misleading `WORKER_IDLE` (#157). Detected kinds (all patterns taken from captured real screens): `api_error` (claude "API Error: Connection closed mid-response" etc. — a resume nudge usually recovers it), `usage_limit` (claude / codex usage-limit stop — wait for the reset time), and `limit_dialog` (codex's rate-limit model-switch dialog — answer the dialog). Extra `detail:` / `action:` lines follow the event line so the master can make a first-level decision without reading the pane. `tako_orchestrator_worker_status` (MCP) and `tako orchestrator status` (CLI) return the same classification 1:1 as `status: "error"` plus an `error` object (`kind` / `detail` / `recommended_action`: resume / wait_reset / respond_dialog), and `tako_orchestrator_run` returns `status: "worker_error"` with the same `error` object while skipping auto-close so the worker's context stays recoverable. Guards against false positives: no detection while busy (auto-retry "Retrying…" screens stay busy), "limit reached, now using …" auto-model-switch notices are ignored, api_error detection is limited to the bottom 15 lines so stale scrollback errors after a recovery don't re-fire, and normal WORKER_IDLE / WORKER_GONE behavior is unchanged
  `tako orchestrator watch` が、worker が既知のエラーパターンで停止したとき紛らわしい `WORKER_IDLE` ではなく `WORKER_ERROR: tako:<pane> (<種別>)` イベントを出力するようになった（#157）。検知種別（パターンはすべて実採取画面由来）: `api_error`（claude の「API Error: Connection closed mid-response」等 — 続行指示で復帰できることが多い）、`usage_limit`（claude / codex の usage limit 到達停止 — 解除時刻まで待つ）、`limit_dialog`（codex のレートリミット・モデル切替ダイアログ — ダイアログに応答）。イベント行に続けて `detail:` / `action:` 行が付き、master がペインを読まずに一次判断できる。MCP `tako_orchestrator_worker_status` / CLI `tako orchestrator status` は同じ判別を `status: "error"` + `error` オブジェクト（`kind` / `detail` / `recommended_action`: resume / wait_reset / respond_dialog）として 1:1 で返し、`tako_orchestrator_run` は `status: "worker_error"` + 同 `error` オブジェクトを返して auto_close をスキップする（worker の文脈を復帰可能なまま残す）。誤検知ガード: busy 中は判定しない（自動リトライ「Retrying…」画面は busy のまま）、「limit reached, now using …」の自動モデル切替告知は無視、api_error は末尾 15 行限定（復帰後にスクロールバックへ残った古いエラーで再発火しない）、既存の WORKER_IDLE / WORKER_GONE の挙動は不変

### Changed

- Test tmux sockets are now cleaned up reliably (#116): `TmuxTestGuard` replaces scattered per-file cleanup structs, `kill_server` deletes socket files, and `cleanup_stale_sockets` auto-collects leftovers from aborted test runs (previously accumulated 4,500+ zombie sockets)
  テスト用 tmux ソケットの掃除を信頼性改善（#116）: 散在していたファイル単位の `Cleanup` を共通の `TmuxTestGuard` に統一し、`kill_server` でソケットファイルを削除、`cleanup_stale_sockets` で中断テストの残骸を自動回収する（従来は 4,500 件以上のゾンビソケットが蓄積）

### Fixed

- Scrolling now works correctly on reattached and tmux-view panes, and worker-status polling no longer blocks the UI (#181): three root causes kept #159's pixel scrolling from working on real restored sessions: (1) the mirror-scroll path only checked `backend_sessions`, missing TmuxOpen view panes (which fell through to the direct-pane path where alt-screen history is 0); (2) with persist ON, the view pane's outer PTY is itself backend-wrapped, and backend-first resolution picked the outer wrapper (history 0) instead of the view target; (3) after persist restore, view panes weren't registered in `tmux_view_panes` and nest-detection only searched the default tmux server, missing `--socket tako` targets. Additionally, `OrchestratorWorkerStatus` dispatch ran `claude agents --json` (550–1100ms, Node startup) synchronously on the UI thread — 2000+ stalls in 2h20m of perf.log, matching user-reported jank timing. Fixes: unified `mirror_scroll_pane` (backend ∪ view), view-target-first resolution, backend socket added to nest candidates, and worker_status split into snapshot (UI thread) / compute (background)
  再アタッチ・ビューペインでスクロールが効かず UI がカクつく問題を修正（#181）: #159 のピクセルスクロールが実機の復元セッションで効かない根因 3 件を修正: (1) ミラースクロール判定が `backend_sessions` のみで TmuxOpen ビューペインが直接ペイン扱い（alt screen = 履歴 0 で不発）、(2) persist ON では外側 PTY 自体が backend ラップされ backend 優先解決で外側（history 0）へ誤解決、(3) 復元後は `tmux_view_panes` 未登録 + ネスト候補が既定サーバーのみで `--socket tako` のビュー先が辿れない。加えて `OrchestratorWorkerStatus` dispatch が `claude agents --json`（550〜1100ms、Node 起動）を UI スレッドで同期実行（perf.log 2 時間 20 分で 2000 件超、ユーザー報告時刻と一致）。修正: `mirror_scroll_pane`（backend ∪ view）統一、ビュー先優先の実体解決、backend socket をネスト候補に追加、worker_status を snapshot（UI）/ compute（background）に分離

- AI-pinned file tree folders no longer duplicate or show stale entries (#171): `canonicalize()` is now used consistently across add/remove/list and `sync_filetree_roots`, preventing duplicates caused by symlinks (e.g. `/tmp` vs `/private/tmp`) or cwd overlap. Dead-folder pruning (`prune_dead_folders`) runs on sync, list, and layout restore, automatically removing entries whose paths no longer exist on disk
  ファイルツリーの AI 追加フォルダの重複・残骸を修正（#171）: add / remove / list と `sync_filetree_roots` の全経路で `canonicalize()` による正規パス比較に統一し、symlink 経由（`/tmp` vs `/private/tmp` 等）や cwd との重複表示を解消。`prune_dead_folders` を sync・list・layout 復元の 3 経路で実行し、実体が消えたエントリを自動除去する

- Fixed app-wide intermittent freezes and sluggish PDF viewing / prompt typing (#168, #115). perf.log analysis of 3.3 hours of real usage identified three culprits, all confirmed by measurement: (1) the `OrchestratorWorkerStatus` dispatch ran `claude agents --json` (a login shell + Node startup, 500ms–1s per call) plus tmux/ps subprocesses **on the UI thread** — 4124 calls averaging 687ms (max 6.2s, 47 minutes of cumulative UI blocking; every recorded 0.5s+ UI stall co-occurred with it); (2) PDF previews rebuilt `gpui::Image` from all page PNGs **every frame** (full byte-hash per image), degrading frame construction to p50 96ms on a 71-page PDF (normally 2ms); (3) opening a PDF rasterized every page synchronously on the UI thread (1354ms block). Fixes: subprocess-bearing read-only dispatches (worker status / git log / git diff) now collect their context on the UI thread in microseconds and run in the background for both CLI and MCP (`TAKO_OFFLOAD=0` restores the old path; `claude agents --json` also gains a 2s TTL cache with lock serialization), preview images are cached as `Arc<gpui::Image>` per pane and reused while the path is unchanged (PDF viewing: p50 96ms → 1–3ms/frame), and PDF/video loading moved to the background behind a "loading…" placeholder (`tako open` PDF response: 1354ms → 48ms). Measured effect on UI responsiveness: a concurrent `tako list` during worker_status dropped from 159–204ms to 4–5ms. Adds a permanent main-thread stall watchdog (`diag::perf_span`): 32ms+ UI-thread occupations are logged with the culprit's tag, 2s+ hangs are reported mid-flight, `TAKO_PERF_VERBOSE=1` emits per-tag latency distributions every 10s, and `TAKO_PERF_LOG` redirects the log for isolated measurements
  アプリ全体の間欠フリーズと PDF 閲覧・プロンプト入力のモサモサを修正（#168、#115）。実運用 3.3 時間分の perf.log 分析で 3 犯を計測特定: (1) `OrchestratorWorkerStatus` dispatch が `claude agents --json`（ログインシェル + Node 起動 = 1 回 500ms〜1s）+ tmux / ps サブプロセスを **UI スレッドで同期実行** — 4124 回・平均 687ms（最大 6.2s、UI ブロック累計 47 分。記録された 0.5s+ の UI ストールは全件これと共起）、(2) PDF プレビューが**毎フレーム**全ページ PNG から `gpui::Image` を再構築（画像ごとに全バイトハッシュ）し、71 ページ PDF でフレーム構築が p50 96ms に劣化（通常 2ms）、(3) PDF を開く瞬間に全ページラスタライズを UI スレッドで同期実行（1354ms ブロック）。修正: サブプロセスを伴う read-only dispatch（worker status / git log / git diff)は UI スレッドでは µs オーダーの文脈収集だけ行い CLI / MCP 両経路で background 実行（`TAKO_OFFLOAD=0` で旧経路。`claude agents --json` には TTL 2 秒キャッシュ + ロック直列化も追加）、プレビュー画像はペインごとに `Arc<gpui::Image>` でキャッシュし path 不変の間は再利用（PDF 表示中: p50 96ms → 1〜3ms/フレーム）、PDF / 動画のロードは「読み込み中…」プレースホルダの背後で background 化（`tako open` の PDF 応答: 1354ms → 48ms）。UI 応答性の実測効果: worker_status 実行中の並行 `tako list` が 159〜204ms → 4〜5ms。恒久のメインスレッド・ストール診断（`diag::perf_span`）を同梱: 32ms 超の UI スレッド専有を犯人タグ付きで記録、2 秒超のハングは実行中に中間報告、`TAKO_PERF_VERBOSE=1` で 10 秒ごとにタグ別レイテンシ分布、`TAKO_PERF_LOG` で隔離実測用にログ先を変更できる

- Fixed mouse escape-sequence fragments (e.g. `4;45;18M` / `<64;12;17M`) leaking into TUI input fields as plain text (#167). When scrolling a mouse-reporting TUI (claude etc.), tako forwards SGR wheel reports; if the byte stream stalls mid-sequence for more than tmux's escape-time (10ms) — which inertial-scroll floods and UI-thread stalls can cause — tmux commits the lone ESC as a key and forwards the remainder as literal text into the inner app's input field (reproduced against real claude in an isolated tmux). Two-layer fix: backend-pane wheel reports no longer travel through the outer client PTY at all — they are injected directly into the tmux server via `send-keys -H` (structured socket data, immune to splitting/escape-time), with SGR/X10 chosen by the inner app's `#{mouse_sgr_flag}`; and all wheel forwarding is token-bucket rate-limited (150 events/s, burst 8) so in-flight bytes stay far below the PTY buffer during stalls. Excess wheel events are dropped, which is harmless for relative scrolling
  マウスエスケープシーケンスの断片（`4;45;18M` / `<64;12;17M` 等）が TUI の入力欄にテキストとして混入するバグを修正（#167）。マウスレポート要求 TUI（claude 等）のスクロールで tako は SGR ホイールレポートを転送するが、バイト列がシーケンス途中で tmux の escape-time（10ms）を超えて停滞する（慣性スクロールの洪水や UI スレッドのストールで起きる）と、tmux が ESC を単独キーとして確定し残りを平文として内側アプリの入力欄へ流していた（隔離 tmux + 実 claude で再現）。二層で修正: バックエンドペインのホイールレポートは外側クライアント PTY を一切通らず `send-keys -H` で tmux サーバーへ直接注入（ソケット越しの構造化データのため分割・escape-time と無縁。SGR / X10 は内側の `#{mouse_sgr_flag}` で出し分け）+ 全ホイール転送にトークンバケットのレート制限（150 イベント/秒・バースト 8）を導入し、停滞時の飛行中バイト量を PTY バッファより十分小さく保つ。超過ホイールイベントは破棄する（相対スクロールのため無害）

- Fixed a critical bug where all terminal panes could vanish from the UI while their processes kept running in backend tmux sessions (#177). A dev/test instance launched with only `TAKO_DISCOVERY_DIR` isolated would pass the multi-instance guard (which only checked discovery's control.json), restore the production layout.json as primary, and its `new-session -A -D` re-attach would steal every tmux client from the live GUI — killing its PTYs in one sweep, after which the periodic save overwrote the healthy layout with the degraded remnant. Three layers of defense were added: a **restore-takeover guard** that scans `tmux list-clients` before restoring and demotes the new instance to secondary mode when any target session still has a client owned by a live tako-app (works regardless of env-var isolation combinations); a **degraded-save guard** that rotates layout.json into generation backups (`.bak.1`–`.bak.3`) before any save that would drop the pane count below half (with a 10-minute rotation guard so cascading shrinks can't push the healthy generation out); and a **one-shot isolation mode** `TAKO_ISOLATED=1` that isolates discovery, persistence, and the tmux socket together so experimental launches can't half-isolate. persist.log lines now include the writing pid for post-incident analysis
  UI から全ターミナルペインが消失する（実体プロセスはバックエンド tmux セッションで生存）重大バグを修正（#177）。`TAKO_DISCOVERY_DIR` だけを隔離した dev / 検証インスタンスが多重起動ガード（discovery の control.json しか見ない）を素通りしてプライマリ判定になり、本番 layout.json を復元 → 再 attach の `new-session -A -D` が稼働中 GUI の tmux クライアントを全部強奪 → PTY 一斉死亡 → 定期保存が縮退レイアウトで健全な layout.json を上書きしていた。三層の防御を追加: **復元強奪ガード**（復元前に `tmux list-clients` を走査し、対象セッションに生きた tako-app 配下のクライアントが居ればセカンダリモードへ降格。環境変数の隔離組合せに依存しない）、**縮退保存ガード**（ペイン数が半分未満に減る保存の前に layout.json を世代バックアップ `.bak.1`〜`.bak.3` へ退避。連鎖縮退で健全世代が押し出されないよう 10 分の回転ガード付き）、**一括隔離モード** `TAKO_ISOLATED=1`（discovery / persist / tmux socket をまとめて隔離し、実験起動の片脚隔離を構造的に排除）。persist.log の各行に書き込み元 pid を付与し、事後調査を容易にした

- Added `tako recover` for restoring the layout from generation backups after a mass pane loss (#177): bare `tako recover` lists layout.json and its backups (tabs / panes / age), `tako recover --apply <generation>` restores one (stashing the current file as `layout.json.pre-recover`), refusing while a tako instance is running (`--force` to override for unrelated data dirs). Recovery steps are documented in the README troubleshooting section
  ペイン大量消失後にレイアウトを世代バックアップから戻す `tako recover` を新設（#177）: 引数なしで layout.json とバックアップの一覧（タブ / ペイン数 / 更新時刻）、`tako recover --apply <世代>` で復元（現行は `layout.json.pre-recover` へ退避）。tako 稼働中は拒否する（別データディレクトリの tako なら `--force` で上書き可）。復旧手順は README のトラブルシューティングに記載

- Fixed a data-loss bug where a concurrent `projects add` could wipe the entire orchestrator projects.yaml (58 entries → only the added one) (#169). Root cause was a three-part chain: the old save used `std::fs::write` (truncate → write, exposing an empty/partial file to concurrent readers), serde_yaml successfully parses empty/partial content as "0 projects" instead of erroring, and read-modify-write had no cross-process serialization. All config-file writes (projects.yaml, profiles/*.yaml, config.yaml) now go through a new `config_io` layer: atomic writes (tmp + fsync + rename), an exclusive `<path>.lock` file lock serializing read-modify-write across processes, fail-loud behavior that refuses to overwrite an unparseable file (including the profiles-set path that silently reset corrupt profiles to defaults), and automatic rotated backups (`.bak.1`–`.bak.3`) before every content change
  並行 `projects add` で orchestrator の projects.yaml が全消失する（58 件 → add した 1 件だけになる）データ消失バグを修正（#169）。根本原因は三段連鎖: 旧 save が `std::fs::write`（truncate → write の 2 段階で並行プロセスに空 / 部分ファイルが見える）、serde_yaml が空 / 部分内容をエラーにせず「0 件」として成功パース、read-modify-write のプロセス間直列化なし。設定ファイル（projects.yaml / profiles/*.yaml / config.yaml）の書き込みを新設の `config_io` 層へ集約: アトミック書き込み（tmp + fsync + rename）、`<path>.lock` の排他ロックによるプロセス間 read-modify-write 直列化、パース不能ファイルを絶対に上書きしない fail-loud 化（破損プロファイルを黙って default に戻していた profiles set 経路も修正）、変更のたびの自動世代バックアップ（`.bak.1`〜`.bak.3`）

## [0.4.0] - 2026-07-13

### Added

- Web view panes are now real native browsers (#155): the CDP-mirror proof of concept (headless Chrome + screenshot polling + click relay) has been replaced with wry's `build_as_child` integration — macOS WKWebView rendered as a true child view of the GPUI window. Clicking, scrolling, typing, and IME input are delivered natively by the OS with zero relay latency. Pages live independently of panes: the pane titlebar gains back / forward / reload buttons plus a minimize button that parks the page in a new web dock (status-bar 🌐 button) with its SPA state, login, and scroll position intact, and a close button that destroys it. Open pages persist in layout.json and reopen by URL after a restart. Everything is exposed 1:1 for AI/CLI via `Request::Web`, `tako web open|list|show|hide|close|nav|eval|eval-result|read`, and the MCP tool `tako_web` (9 actions; in-page interaction uses two-phase JS evaluation: `eval` → token → `eval_result`). Port-detection chips now open their preview in a web view pane next to the detected pane (falling back to the external browser). Replaces `tako_chrome_open` / `tako chrome`
  Web ビューペインが本物のネイティブブラウザになった（#155）: CDP ミラー方式の PoC（ヘッドレス Chrome + スクショポーリング + クリック中継）を wry の `build_as_child` 統合へ全面置換 — macOS の WKWebView を GPUI ウィンドウの真の子ビューとして表示する。クリック・スクロール・文字入力・IME は OS がネイティブ配送し、中継遅延ゼロ。ページはペインから独立して生存: タイトルバーに 戻る / 進む / 再読み込み ボタンと、ページを Web dock（ステータスバーの 🌐 ボタン）へ SPA 状態・ログイン・スクロール位置ごと退避する最小化ボタン、破棄する × を追加。開いたページは layout.json に永続化され、再起動後に URL で開き直される。全操作を `Request::Web` / `tako web open|list|show|hide|close|nav|eval|eval-result|read` / MCP ツール `tako_web`（9 action。ページ内操作は eval → token → eval_result の 2 段階 JS 評価）で AI / CLI に 1:1 公開。ポート検知チップの承諾は検知元ペインの隣に Web ビューペインを開くようになった（開けない場合は外部ブラウザへフォールバック）。`tako_chrome_open` / `tako chrome` は置き換えで廃止

- Editable code previews (#126): text/code files can now enter an in-place edit mode with UTF-8-safe typing, deletion, newlines, cursor movement, selection replacement, paste, dirty indication, and Cmd+S saving. Save refuses read-only files and detects external changes made after editing began instead of overwriting them. The same workflow is available through `tako edit start|status|apply|save|stop` and MCP (`tako_preview_edit`, `tako_preview_apply`, `tako_preview_save`); `tako list` exposes `preview.editing` / `preview.dirty`. Non-text and truncated previews remain read-only for safety
  コードプレビューのその場編集を追加（#126）: テキスト／コードファイルで編集モードへ切り替え、UTF-8 安全な文字入力・削除・改行・カーソル移動・選択置換・貼り付け・dirty 表示・⌘S 保存が可能になった。読み取り専用ファイルは拒否し、編集開始後に外部変更された場合も上書きせず競合を通知する。同じ一連の操作を `tako edit start|status|apply|save|stop` と MCP（`tako_preview_edit` / `tako_preview_apply` / `tako_preview_save`）へ公開し、`tako list` の `preview.editing` / `preview.dirty` で状態を取得できる。非テキストと末尾省略プレビューは安全のため読み取り専用のまま

- New `tako solo [-profile]` command for a 1:1 conversation mode without orchestration (#111): launches claude in a new tab with a solo-specific system prompt that **forbids orchestration** (`tako_orchestrator_spawn` / sub-agents / the Workflow tool) — the solo session does the work directly (read, edit, test, commit) instead of delegating to workers. Designed for economical use on plans like Claude Pro: default `effort=high` (below master's `max`), and recent activity is not preloaded at startup (checked via `git log` on demand). Shares the master `projects.yaml` and `build_master_claude_cmd`, so you can talk in terms of project names ("fix the README in demo") without `cd`. Uses the same profile-argument pattern as master (`-<name>` = profile, bare word = backward-compatible suffix); role and `TAKO_ORCHESTRATOR_ROLE` are `solo` / `solo:<suffix>`, distinct from master's `orchestrator-master`. Solo profiles live in `solo-profiles/`
  オーケストレーション無しの 1 対 1 対話モード `tako solo [-profile]` を新設（#111）: solo 専用の system prompt を付けて新タブで claude を起動する。プロンプトで**オーケストレーションを禁止**し（`tako_orchestrator_spawn` / sub-agent / Workflow ツール）、worker へ委任せず solo セッション自身がファイル編集・テスト・コミットを直接行う。Claude Pro 等のプランでの省トークン運用を想定し、既定 `effort=high`（master の `max` より低い）、「最近やってること」は起動時にロードせず必要時に `git log` で参照する。master と `projects.yaml` / `build_master_claude_cmd` を共有するため、`cd` せずプロジェクト名で（「demo の README 直して」）話せる。プロファイル引数は master と同一パターン（`-<名前>` = プロファイル、裸の語 = 後方互換サフィックス）。role と `TAKO_ORCHESTRATOR_ROLE` は `solo` / `solo:<suffix>`（master の `orchestrator-master` と区別）。solo プロファイルは `solo-profiles/` に置く

- Orchestrator workers can now run on codex and agy in addition to claude (#120): profiles gain `worker_agent` plus per-agent `worker_agents` settings (model, effort mapping, skip_permissions, extra args), and spawn / run / profiles expose the agent choice 1:1 via MCP (`agent` parameter) and CLI (`--agent`, `--worker-agent`, `--agent-*`). TUI handling (input-line, trust-dialog and busy detection) was extended to the union of all three agents based on captured real screens, busy/idle is screen-estimated for agents without OSC signals, and agy's always-on "(Thinking)" footer no longer reads as forever-busy
  オーケストレーションの worker が claude に加えて codex / agy で起動できるようになった（#120）: プロファイルに `worker_agent` とエージェント別 `worker_agents` 設定（model・effort 写像・skip_permissions・追加引数）を追加し、spawn / run / profiles の agent 指定を MCP（`agent` パラメータ）と CLI（`--agent` / `--worker-agent` / `--agent-*`）へ 1:1 公開。TUI 対応（入力欄・信頼ダイアログ・busy 検出）を実採取画面に基づく 3 種の和集合へ拡張し、OSC シグナルの無いエージェントは画面推定で busy/idle を判定する。agy の常時フッター「(Thinking)」が永遠 busy と誤判定される問題も修正済み

- The orchestrator master itself can now be codex (#127): profiles gain `master_agent` (claude / codex), honored by both `tako master` and `tako solo`. For codex, the system prompt is injected via developer instructions and the tako MCP server is wired in with temporary `-c mcp_servers.tako.*` config (TAKO_* env passthrough). A guard keeps a non-claude master's model / effort from propagating to claude workers, and agy as master is rejected with an explicit error. CLI `--master-agent` / MCP `master_agent` expose the setting 1:1
  オーケストレーションの master 自体を codex にできるようになった（#127）: プロファイルに `master_agent`（claude / codex）を追加し、`tako master` / `tako solo` の両方が対応。codex は developer instructions で system prompt を注入し、tako MCP サーバーは `-c mcp_servers.tako.*` の一時設定（TAKO_* 環境変数の引き継ぎ）で配線する。master≠claude のとき model / effort を claude worker へ継承しない波及ガード付き。agy の master 指定は明示エラー。CLI `--master-agent` / MCP `master_agent` で 1:1 公開

- PDF previews now support text selection and clipboard copy (#124): a PDFKit-extracted text layer feeds the same drag-selection / ⌘C / highlight path used by code and Markdown previews. PDFs without a text layer degrade gracefully to view-only
  PDF プレビューでテキスト選択とクリップボードコピーが可能になった（#124）: PDFKit で抽出したテキストレイヤを Code / Markdown プレビューと同じドラッグ選択・⌘C・ハイライト描画パスへ統合。テキストレイヤの無い PDF は従来どおり表示のみ

- Terminal text now supports cmd+click links (#146, #147, #153): URLs (including ones wrapped across lines) open in the default browser, file paths open a preview pane split to the right, and directories split-and-cd. Path resolution tries cwd-relative / ~-expanded / absolute candidates with an existence check and strips `:line:col` suffixes; while cmd is held, link text is underlined and highlighted. #153 fixed five root causes that made path links unreliable (link hover hitting the wrong pane, an empty pane on directory click, unknown cwd in TUI panes without OSC 7, detection skipped entirely when cwd was unknown, and an infinite loop in link scanning)
  ターミナル文字列の cmd+クリックリンクに対応（#146, #147, #153）: URL（行折り返しをまたぐものも連結検出）はデフォルトブラウザで開き、ファイルパスは右分割のプレビューで開き、ディレクトリは右分割 + cd する。パス解決は cwd 相対 / ~ 展開 / 絶対パスの 3 戦略 + 実在チェックで、`:行:列` サフィックスも除去。cmd 押下中はリンク文字列だけに下線 + ハイライトを表示する。#153 でパスリンクを不安定にしていた根本原因 5 件（ホバーの別ペイン誤ヒット・ディレクトリクリック時の空ペイン・OSC 7 なし TUI での cwd 不明・cwd 不明時の検出スキップ・リンク走査の無限ループ）を修正

- AI can pin project folders into the file tree (#134): `tako tree add/remove/list` + MCP `tako_tree_folder` (57 tools) manage per-tab pinned folders that persist in layout.json and merge with the cwd-derived workspace roots
  ファイルツリーへの AI からのフォルダ追加・削除（#134）: `tako tree add/remove/list` + MCP `tako_tree_folder`（計 57 ツール）で、タブ単位のピン留めフォルダを管理する。layout.json に永続化され、cwd 由来のワークスペースルートと合流表示される

- Common agent rules can be synced from one source of truth (#136): `tako agents sync-rules` / `tako agents status` + MCP `tako_agents_sync_rules` (58 tools) embed a source file into each agent's global instruction file (claude / codex / agy) between marker blocks — everything outside the block stays untouched, with automatic backups. Also available as a new `tako setup` item, with sync status shown in `tako setup --check`
  エージェント共通ルールの同期機能（#136）: `tako agents sync-rules` / `tako agents status` + MCP `tako_agents_sync_rules`（計 58 ツール）が、正本ファイルの内容を各エージェント（claude / codex / agy）のグローバル指示ファイルへマーカーブロックで埋め込む。ブロック外は不変・バックアップ付き。`tako setup` の新項目としても提供され、同期状態は `tako setup --check` に表示される

- Full Disk Access guidance (#118): new `tako fda status/open` + MCP `tako_fda` (53 tools) detect whether tako has Full Disk Access and open the exact System Settings pane to grant it; `tako setup --check` includes the same check. This targets macOS TCC folder-access dialogs reappearing on every access
  フルディスクアクセス（FDA）ガイド機能（#118）: `tako fda status/open` + MCP `tako_fda`（計 53 ツール）が FDA の付与状態を検出し、付与用のシステム設定画面を直接開く。`tako setup --check` にも同じチェックを追加。macOS TCC のフォルダアクセス許可ダイアログが毎回出る問題への対策

### Changed

- codex / agy workers now skip approval prompts by default (#132): spawned codex / agy workers run with permissions bypassed unless opted out, and a codex master launches with `--dangerously-bypass-approvals-and-sandbox` — verified against a real codex to be the only mode that also bypasses MCP tool approvals (`-a never` does not). `tako orchestrator profiles set` gains `--worker-model-policy`, and `scripts/clean-target.sh` was added to prune build artifacts
  codex / agy worker の承認を既定でスキップ（#132）: spawn される codex / agy worker は opt-out しない限り承認バイパスで起動し、codex master は `--dangerously-bypass-approvals-and-sandbox` を使う（実 codex での検証により、MCP ツール承認までバイパスするのはこのモードのみ。`-a never` では不十分）。`tako orchestrator profiles set` に `--worker-model-policy` を追加し、target 掃除の `scripts/clean-target.sh` を新設

- Master / solo system prompts now pin project folders proactively (#141): folders for projects mentioned in conversation are added to the file tree before the user has to ask
  master / solo のデフォルト system prompt がプロジェクトフォルダを積極的にピン留めするようになった（#141）: 会話に上がったプロジェクト・関連フォルダを、ユーザーに聞かれる前にファイルツリーへ追加する行動規範を強化

- `tako setup` now walks through Full Disk Access (#143): the setup flow names missing FDA as the cause of repeated TCC folder dialogs, offers to open System Settings on the spot, notes that an app restart is required after granting, and shows a checkmark when already granted. Delivered to existing users as setup changelog rev 6
  `tako setup` の FDA 案内を強化（#143）: TCC ダイアログ頻発の原因が FDA 未付与であることを明示し、その場でシステム設定を開く対話・付与後のアプリ再起動案内・付与済みなら「✓ 済み」表示を追加。setup changelog rev 6 として既存ユーザーにも配信

### Fixed

- Claude Code conversations now resume after a full PC restart (#139): tako periodically associates running Claude session IDs with their tmux-backed panes and stores them in `layout.json`. On restore, an existing backend session is still reattached unchanged; only when that backend disappeared (as happens on reboot) does tako validate the local transcript and run `claude --resume <session-id>` in the recreated pane. Explicitly exited or unidentifiable sessions are not guessed, and the behavior remains controlled by the existing `tako persist` / `tako_persist` setting
  PC 再起動後も Claude Code の会話を復旧（#139）: 実行中 Claude の session ID を tmux backend ペインへ定期的に対応付け、`layout.json` に保存する。復元時、backend session が生存していれば従来どおりそのまま再 attach し、PC 再起動のように backend 自体が消失した場合だけローカル transcript を検証して、再作成したペインで `claude --resume <session-id>` を実行する。明示終了済み・特定不能なセッションを推測で戻すことはなく、既存の `tako persist` / `tako_persist` 設定で制御される

- PDF drag selection is visible again (#152): the PDF text canvas is now pinned to the page image's top-left instead of inheriting a static position below the image, and selection rectangles are composited in a dedicated topmost GPUI layer. Syntax highlighting now preserves line endings required by syntect's parser and uses one path/filename/shebang resolver for both read and edit modes across the bundled standard language set (including C++ and Python), with JavaScript fallback for TypeScript files
  PDF のドラッグ選択ハイライトを再修正（#152）: PDF テキスト canvas を画像直後の static position ではなくページ画像左上へ固定し、選択矩形を GPUI の専用最前面 layer で合成する。シンタックスハイライトは syntect パーサが必要とする行末改行を保持し、読み取り／編集の両モードを同一のパス・特殊ファイル名・shebang 解決器へ統一した。C++／Python を含む同梱標準言語セット全体を対象とし、TypeScript は JavaScript 文法へ安全にフォールバックする

- Preview selection now follows the actual GPUI-shaped text coordinates instead of terminal-cell estimates (#145), including Markdown font sizes, mixed Japanese/ASCII text, tabs, and vertical scrolling. PDF selection uses PDFKit line/character rectangles transformed onto the rendered page, and editable previews keep syntax colors while composing selection/caret highlights. Preview swaps invalidate stale coordinate caches, and self-tests synchronize on real CLI/paint completion instead of fixed delays
  プレビュー選択の座標ずれを修正（#145）: ターミナル固定セル換算をやめ、GPUI が実際に shaping した座標から Markdown の文字サイズ・日本語／半角混在・タブ・縦スクロール後の byte 位置を逆算する。PDF は PDFKit の行／文字矩形を表示ページへ変換して選択し、編集モードでも構文色と選択／キャレットを合成する。ファイル差し替え時は旧座標キャッシュを破棄し、セルフテストは固定待ちではなく実 CLI／paint 完了へ同期する

- Starting a second tako instance no longer destroys panes (#113): the root cause was a three-step chain — the late instance's restore (`new-session -A -D`) hijacked the primary's tmux clients, the resulting cascade of Exited states overwrote layout.json mid-shutdown, and the next startup's orphan cleanup killed live worker sessions that had leaked out of the protected set. A multi-instance guard now starts late instances in a secondary mode (no restore, no layout.json writes, no tmux backend, no socket takeover; `TAKO_FORCE_PRIMARY=1` overrides), startup orphan cleanup skips sessions active within the last hour, and pane-exit / quit handling is idempotent against double-fired exit events. A UI-stall watchdog and dispatch timing now log to perf.log (256KB rotation, event names only), and tmux window capture for hover previews moved off the UI thread
  2 個目の tako 起動でペインが消える問題を根治（#113）: 根因は三段連鎖 — 後発インスタンスの復元（`new-session -A -D`）がプライマリの tmux クライアントを強奪 → Exited 連鎖の途中状態が layout.json を上書き → 次回起動の orphan cleanup が保護から漏れた実行中セッションを kill。多重インスタンスガード（後発はセカンダリモードで起動: 復元しない・layout.json に書かない・tmux バックエンドに乗らない・ソケットを乗っ取らない。`TAKO_FORCE_PRIMARY=1` で上書き可）+ 起動時 cleanup の 1 時間アクティビティ猶予 + 終了イベント二重発火の冪等化で対策。UI ストールウォッチドッグと dispatch 処理時間の perf.log 記録（256KB ローテート・種別名のみ）、ホバープレビュー用 tmux window キャプチャの background 化も同梱

- `tako remote start` no longer fails when a stale daemon holds the port (#129): the port is probed before spawning, a stale tako remote daemon is reclaimed automatically (SIGTERM → poll → SIGKILL), and an unrelated process occupying the port produces a clear error including its PID. `daemon_stop` now polls for actual process exit (up to 5s, then SIGKILL) instead of a fixed 500ms wait, and recovers stale daemons even when the PID file is gone
  stale デーモンのポート占有で `tako remote start` が失敗する問題を修正（#129）: 起動前にポート占有を検知し、stale な tako remote デーモンなら SIGTERM → ポーリング → SIGKILL で自動回収して再起動する。無関係プロセスが占有中なら PID 入りのエラーで案内。`daemon_stop` も固定 500ms 待ちをやめ実際のプロセス終了をポーリングし（最大 5 秒、超過時 SIGKILL）、PID ファイル消失時もポート占有者から stale デーモンを回収する

- Cmd-Q now always quits (#103): Quit was registered only on the root div's `on_action`, making it focus-path dependent — with no focused element (blur, e.g. caused by accessibility tools), both the keybinding and the menu item silently did nothing, and only quitting from the Dock worked. Quit is now a global `cx.on_action` registration, and shutdown work (layout save, discovery cleanup) moved to `cx.on_app_quit` so it also runs on Dock- or OS-initiated quits. The all-panes-exited path keeps its layout delete / keep semantics
  Cmd-Q で終了しないことがある問題を根治（#103）: Quit がルート div の `on_action` のみに登録されフォーカスパス依存だったため、フォーカス無し（blur。a11y ツール等で発生）ではキーバインド・メニューの両経路が無音で不発になり、Dock からの終了だけが効いていた。Quit を `cx.on_action` のグローバル登録へ一本化し、終了処理（layout 保存・discovery cleanup）を `cx.on_app_quit` へ移設（Dock・OS 起因の終了でも保存が走る）。全ペイン終了経路の layout 削除 / 保持の分岐は不変

## [0.3.2] - 2026-07-07

### Fixed

- Multi-master orchestrator spawn no longer sends workers to the wrong tab (#109): when multiple masters run in parallel (`tako master -fable`, `tako master -aram`, etc.) and the caller's `TAKO_PANE_ID` is stale, the spawn fallback now uses `TAKO_ORCHESTRATOR_ROLE` to identify the correct master instead of blindly picking the first one found. The role is propagated through the MCP session (`caller_role` field) from the stdio bridge / HTTP transport to the dispatch layer
  複数 master 並行時に `tako_orchestrator_spawn` の worker が意図しないタブに出る問題を修正（#109）: 呼び出し元の `TAKO_PANE_ID` が stale な場合のフォールバックで、`TAKO_ORCHESTRATOR_ROLE` 環境変数を使って正しい master を特定する。role は MCP セッション（`caller_role` フィールド）を通じて stdio ブリッジ / HTTP トランスポートから dispatch 層まで伝搬する

## [0.3.1] - 2026-07-07

### Security

- `tako remote` is now secure-by-default (#104): the remote server hosts only over an encrypted cloudflared tunnel and **refuses to start** if a tunnel cannot be established (the old silent plaintext-LAN fallback is gone). Plain HTTP LAN mode is available only via the explicit, opt-in `--no-tunnel` replacement `--insecure` (off by default). Token comparison is now constant-time (HTTP Bearer + WebSocket), token/QR state files are written `0o600`, and `remote status` masks the token by default — both the standalone `token` field and the `token=` query embedded in `connect_url` / `fallback_url` — revealing raw values only with `--show-token` (CLI) / `show_token=true` (MCP). The public relay worker gained per-source-IP rate limiting (register 60/min, resolve 240/min). README / docs document that remote access is a legitimate remote-control tool granting arbitrary command execution and is not end-to-end encrypted
  `tako remote` を secure-by-default 化（#104）: リモートサーバーは暗号化された cloudflared トンネル経由でのみホストし、トンネルを張れない場合は**起動を拒否**する（従来の無音の平文 LAN フォールバックを廃止）。平文 HTTP の LAN モードは明示 opt-in の `--insecure`（既定 off）でのみ有効。トークン比較を定数時間化（HTTP Bearer + WebSocket）、token / QR の state ファイルを `0o600` で書き出し、`remote status` は既定でトークンをマスクする — 単体の `token` フィールドに加え `connect_url` / `fallback_url` に埋め込まれた `token=` クエリも伏せ、生値は `--show-token`（CLI）/ `show_token=true`（MCP）でのみ表示。公共リレー worker に送信元 IP 単位のレートリミット（register 60/分・resolve 240/分）を追加。README / docs に、リモートアクセスが任意コマンド実行を許す正規の遠隔操作ツールであり E2E 暗号化ではない旨を明記

### Added

- New CLAUDE.md section template `06-completion-verification` distributed by `tako setup` (#100): defines a completion-verification quality gate — build / lint / tests green, exercise the change end-to-end ("a passing build is not evidence it works"), probe edge cases, re-read the full diff — and an evidence-based report format with an explicit "not verified" section. Registered as setup changelog rev 5 (guided), so existing users are offered the addition interactively on their next `tako setup` without overwriting customizations
  `tako setup` が配布する CLAUDE.md セクションテンプレートに `06-completion-verification`（完了検証）を新設（#100）: 完了報告前の品質ゲート（ビルド・リント・テスト緑 / 変更を実際に動かして観察 =「ビルドが通った ≠ 動く」/ エッジケース確認 / diff の読み直し）と、証拠つき + 「未検証」明示の報告様式を定義。setup changelog の rev 5（guided）として登録し、既存ユーザーは次回の `tako setup` で対話的に追記を提案される（カスタマイズは上書きしない）

### Changed

- Orchestration quality pipeline standardized in the default master system prompt (#100): new `task-intake` block (enumerate the requests in each user message, assign one worker per deliverable with a closed list of merge exceptions, decide parallel vs sequential, post the plan and spawn in the same turn), new `worker-prompt-template` block (a mandatory fill-in template — Task / Background / Scope / Constraints / acceptance criteria / verification steps / git flow / evidence-based report format — with root-cause-first and requirement-bound rules), and new `acceptance` block (inspect worker reports against evidence and diff spot-checks before reporting to the user; send back with a concrete defect list, rethink after 2 failed rounds). Existing block names are unchanged, so `prompt_blocks` customizations keep working. Monitoring / lifecycle blocks absorbed field lessons (idle notifications can misfire — confirm via `tako_read_pane`; never respawn a merely-thinking worker; commit per milestone on long tasks)
  master 用デフォルトシステムプロンプトにオーケストレーション品質パイプラインを標準化（#100）: `task-intake` ブロック新設（依頼を列挙し 1 worker = 1 成果物で割り当て・統合の例外は閉じたリスト・並列/直列判定・分担計画の提示と同ターン spawn）、`worker-prompt-template` ブロック新設（Task / Background / Scope / Constraints / 受け入れ条件 / 検証手順 / Git / 証拠つき報告様式を必須とする穴埋め式の型。根因先行・要件密着タスクの転記ルール込み）、`acceptance` ブロック新設（worker の完了報告を証拠と diff スポットチェックで検査してからユーザーに報告。差し戻しは具体的な欠陥リストで行い、2 回失敗したら方針を再考）。既存ブロック名は不変のため `prompt_blocks` によるカスタマイズはそのまま動く。monitoring / lifecycle ブロックにも運用知見を反映（idle 通知の空振りは `tako_read_pane` で確認・thinking 中の worker を respawn しない・長尺タスクはマイルストーンごとにコミット）

### Fixed

- Enter no longer goes missing in claude TUI worker panes (#95): three delivery paths are hardened. (1) A human Enter pressed on a claude TUI pane is now verified — tako snapshots the input line (`❯ …`) before writing `\r`, and if the same text is still sitting there afterwards (claude occasionally drops Enter while busy), the Enter is automatically re-sent (up to 4 times). (2) `tako_send_input` with empty `text` + `newline: true` becomes a proper "Enter only" delivery: it no longer waits out a pointless 10-second reflection timeout, and its verification actually checks that the input line emptied (previously the empty-prompt check always passed, so it never retried — one silently dropped CR meant permanent stuck text). (3) LF characters written directly to a pane (`text: "\n"`, etc.) are normalized to CR — claude TUI interprets LF as "insert newline", never "submit", so raw-LF sends could clear-looking-but-unsent input. The same Enter-only delivery (send → verify emptied → resend) also applies to the tmux fallback path
  claude TUI の worker ペインで Enter が空振りする問題を修正（#95）: 送達 3 経路を強化。(1) claude TUI ペインへの人間の Enter を検証つきに — `\r` 書き込み前に入力欄（`❯ …`）の内容を控え、書き込み後も同じテキストが残っていれば（busy 中の claude は Enter を取りこぼすことがある）Enter を自動再送する（最大 4 回）。(2) `tako_send_input` の空 `text` + `newline: true` を正式な「Enter 単独送達」に — 無意味な 10 秒の反映待ちタイムアウトを廃止し、検証も「入力欄が空へ戻ったか」を実際に確認する（従来は空プロンプトの検証が常に成功扱いで再送ゼロのため、CR 1 発の取りこぼし = 恒久残留だった）。(3) ペインへ直接書く経路の LF を CR へ正規化 — claude TUI は LF を「改行挿入」と解釈し決して送信しないため、生 LF 送信は「消えたように見えて未送信」になっていた。tmux フォールバック経路にも同じ Enter 単独送達（送信 → 空検証 → 再送）を適用

## [0.3.0] - 2026-07-06

### Added

- `tako setup` now starts with a dependency check stage (#88): claude (required) and tmux / cloudflared / git (optional) are detected with a one-line purpose note each, and missing tools can be installed on the spot via Homebrew (per-tool y/N prompt). cloudflared joined the list following #89 (tunnel-less silent LAN fallback). The same list is shown by `tako setup --check`, and the docs dependency table is kept in sync
  `tako setup` の冒頭に依存ツールチェック段階を追加（#88）: claude（必須）と tmux / cloudflared / git（任意）を用途の一言説明付きで検出し、不足分は Homebrew でその場インストールできる（ツールごとに y/N 確認）。cloudflared は #89（トンネル不成立時の無音 LAN フォールバック）を受けて対象化。同じ一覧は `tako setup --check` にも表示され、docs の依存表も同期
- `tako setup` now tracks setup-related changes across updates (#94): the binary embeds a machine-readable setup changelog (`resources/setup/changes.yaml`, revision-numbered), and the revision applied at the last setup is recorded in `config.yaml` (`setup.applied_revision`). Re-running `tako setup` after an update lists what changed since, writes a `pending-changes.md` brief into the setup directory, and the setup agent follows up in conversation — `auto` entries (new checks, template updates) are applied by the re-run itself and only announced, while `guided` entries (anything touching user-owned files such as a custom `master-system.md`) are confirmed interactively and never overwrite customizations silently. Inspect anytime with `tako setup --changes [--json]` (CLI) or `tako_setup_changes` (MCP, 52 tools total); `tako setup --check` also reports the follow-up status
  `tako setup` にアップデート追従機能を追加（#94）: バイナリに機械可読の setup changelog（`resources/setup/changes.yaml`、リビジョン番号付き）を同梱し、最後に setup したときの適用リビジョンを `config.yaml`（`setup.applied_revision`）に記録。アップデート後に `tako setup` を再実行すると前回以降の変更が一覧表示され、setup ディレクトリに書き出される `pending-changes.md` をもとに setup エージェントが対話で追従する。`auto` の変更（チェック項目追加・テンプレート更新等）は再実行自体が適用を兼ねて通知のみ、`guided` の変更（カスタム `master-system.md` などユーザー所有ファイルに関わるもの）は対話で確認し、カスタマイズを黙って上書きしない。`tako setup --changes [--json]`（CLI）/ `tako_setup_changes`（MCP、計 52 ツール）でいつでも確認でき、`tako setup --check` にも追従状況が表示される

### Security

- `FileOp::Trash` (macOS) now passes the path to `osascript` as an argument instead of concatenating it into the AppleScript source (#80): the Finder delete script uses `on run argv` and reads the path from `item 1 of argv`, so filenames containing `"`, `\`, or newlines can no longer break out of the string literal and inject AppleScript. This removes the reliance on escape correctness (and the prior control-character reject guard is no longer needed). A deterministic test proves an injection payload passed via argv is treated as data (no side effect), and an `#[ignore]` e2e trashes a file whose name contains quotes/backslash/newline
  `FileOp::Trash`（macOS）がパスを AppleScript ソースへ文字列連結せず `osascript` の引数として渡すよう変更（#80）: Finder の削除スクリプトを `on run argv` 化し `item 1 of argv` からパスを読むことで、`"` `\` 改行を含むファイル名が文字列リテラルを抜け出して AppleScript を注入する余地を構造的に排除。エスケープの正しさへの依存（および従来の制御文字拒否ガード）が不要になった。argv 経由のインジェクション payload がデータとして扱われる（副作用なし）ことを決定的テストで実証し、引用符・バックスラッシュ・改行を含むファイル名の削除を `#[ignore]` の e2e で用意
- Relay registration is now protected by a per-machine secret (#78): `tako remote start` auto-generates `<data_dir>/relay_secret` (hex 64, mode 0600) and sends it to `/api/register`; the relay worker stores only its SHA-256 hash and rejects overwrites with a mismatched secret (first-write-wins — legacy secret-less registration is still accepted for unclaimed machine IDs, so old clients keep working). The default relay is now documented as a best-effort public instance that stores only machineId → tunnel URL (no terminal content, no tokens) and can be replaced via `TAKO_RELAY_URL`; self-hosting steps live in `web/tako-remote-worker/README.md`, and the worker gained an offline test suite (`npm test`). Deployed to the production relay on 2026-07-06 (version `5acac8f5`); overwrite protection was verified live against the running instance (mismatched-secret and secret-less overwrites both return 403, resolve keeps the original tunnel URL)
  リレー登録を端末ごとのシークレットで保護（#78）: `tako remote start` が `<data_dir>/relay_secret`（hex 64・0600）を自動生成して `/api/register` に送り、リレー worker は SHA-256 ハッシュのみ保存して secret 不一致の上書きを 403 で拒否（first-write-wins。secret 無しの旧クライアントは未保護 ID に限り従来どおり登録可能で互換維持）。デフォルトリレーは「machineId → tunnel URL のみを保存するベストエフォート公共インスタンス（画面内容・トークンは通らない）」として文書化し、`TAKO_RELAY_URL` で自前リレーへ差し替え可能に。セルフホスト手順は `web/tako-remote-worker/README.md`、worker にオフラインテスト（`npm test`）を追加。2026-07-06 に本番リレーへデプロイ済み（version `5acac8f5`）。稼働中インスタンスに対して上書き保護を実地検証（別 secret・secret 無しの上書きはいずれも 403、resolve は元の tunnel URL を維持）

### Changed

- Remote connection entry point unified to the fixed Pages URL (#91): with the tunnel up and relay registration succeeded, the connect link / QR now always points to `https://tako-remote.pages.dev/#/connect?machine=<id>&...` — the PWA is served by Cloudflare Pages and resolves the machine's current tunnel URL via the KV relay, so bookmarks survive tunnel restarts and the random trycloudflare URL is never shown. The tunnel-direct URL is still printed as a spare link (relay-outage backup), and the daemon-embedded PWA remains the LAN-only fallback. `tako remote status` reconstructs the same link (tunnel state is persisted to `<state_dir>/tako-remote.tunnel`), `tako remote start` now warns visibly when the tunnel could not be established and the URL is LAN-only (#89 visibility), the PWA skips the pointless self-health probe when served from pages.dev and records the daemon version from `/api/health` for compatibility warnings, and `scripts/release.sh --publish` deploys the PWA to Pages via the new `scripts/deploy-pages.sh`
  リモート接続の入口を Pages 固定 URL に一本化（#91）: トンネル確立 + リレー登録成功時の接続リンク / QR は常に `https://tako-remote.pages.dev/#/connect?machine=<id>&...` を指すようになった。PWA は Cloudflare Pages が配信し、KV リレーで各マシンの現在のトンネル URL を解決するため、トンネルが再起動してもブックマークは不変で、trycloudflare のランダム URL はユーザーに見えない。トンネル直 URL は予備リンクとして併記（リレー障害時の受け皿）し、LAN-only 用にデーモン内蔵 PWA も維持。`tako remote status` も同じリンクを再構成（トンネル状態を `<state_dir>/tako-remote.tunnel` に永続化）、トンネルが張れず LAN 限定 URL になった場合は `tako remote start` が明示的に警告（#89 の可視化）、pages.dev 配信時の PWA は自分への無駄な health 試行をスキップし、`/api/health` のデーモンバージョンを互換警告用に記録。`scripts/release.sh --publish` は新設の `scripts/deploy-pages.sh` で PWA を Pages へデプロイする
- License declarations unified to GPL-3.0-or-later across all manifests (#75): added the `license` field to the three `poc/` crates and the three `docs/` / `web/` package.json files. The license itself is unchanged — the repository has declared GPL-3.0-or-later throughout (LICENSE / Cargo.toml / README); this completes manifest-level consistency for the public release
  ライセンス宣言を全マニフェストで GPL-3.0-or-later に統一（#75）: `poc/` クレート 3 つと `docs/` / `web/` の package.json 3 つに license フィールドを追加。ライセンス自体は変更なし（LICENSE / Cargo.toml / README は従来から GPL-3.0-or-later を宣言）。公開に向けたマニフェスト単位の一貫性を仕上げた
- Orchestrator completion-wait polling unified into tako-control (#83): the polling state machine duplicated across MCP `tako_orchestrator_run` and CLI `tako orchestrator run` / `watch` (~300 lines) is now a single engine (`orchestrator::wait`). The tmux-liveness guard against false "gone" during tako restarts — previously CLI-only — now also applies to the MCP path, so `tako_orchestrator_run` no longer misreports `error` while tako restarts
  オーケストレーターの完了待ちポーリングを tako-control へ一本化（#83）: MCP `tako_orchestrator_run` と CLI `tako orchestrator run` / `watch` に重複していたポーリング状態機械（約 300 行）を単一エンジン（`orchestrator::wait`）に統合。CLI のみにあった tmux 生存確認による gone 誤検知防止（tako 再起動中の対策）が MCP 経路にも効くようになり、再起動中の `tako_orchestrator_run` が `error` を誤報告しなくなった

### Fixed

- `tako_orchestrator_run` / `tako orchestrator run` no longer return an empty `output` (#82): the result-read step referenced a nonexistent `content` field of the Read response (actual field: `text`), so the worker's final output was always empty — with `auto_close` defaulting to true, the pane was closed before the master could re-read it. A regression test now asserts the output round-trip
  `tako_orchestrator_run` / `tako orchestrator run` の `output` が常に空になる問題を修正（#82): 出力取得ステップが Read 応答に存在しない `content` フィールド（実際は `text`）を参照していたため worker の成果が常に空だった。`auto_close` 既定 true のため master が読み直す前にペインも閉じられていた。出力の往復を検証する回帰テストを追加

## [0.2.8] - 2026-07-05

### Changed

- Remote UI redesign v3 — PC-safe read-only WebSocket + continuous-scroll reader view (#63): WebSocket auto-resize of cols/rows is completely removed — `/ws?pane=<id>` is now read-only and never affects the PC pane size. Protocol changed to push `init` (history + current screen with ANSI, cursor) on connect, then `update` diffs every 250ms. xterm.js is replaced with a self-contained reader view: one continuous scroll with bottom-following (scroll up to browse history, scroll to bottom to re-follow), line-wrapping for mobile readability, and a custom ANSI SGR parser (`web/tako-remote/src/ansi.js`) — zero added dependencies. Font size A−/A+, pane switching via swipe + header ‹ ›
  リモート UI を再設計 v3 — PC 非破壊の読み取り専用 WebSocket + 連続スクロールリーダービュー（#63）: WS の cols/rows 自動リサイズを全廃し、`/ws?pane=<id>` は読み取り専用で PC のペインサイズに一切影響しなくなった。プロトコルを接続時 `init`（履歴 + 現画面、ANSI 付き + カーソル）→ 250ms 差分 `update` のプッシュ方式に刷新。xterm.js を廃止し、折り返しリーダービュー（1 本の連続スクロール、下端追従・上スクロールで過去閲覧・下端復帰で追従再開）+ 自前 ANSI SGR パーサ（`web/tako-remote/src/ansi.js`）で再実装。依存追加ゼロ。フォント A−/A+、スワイプ + ヘッダー ‹ › でペイン切替

### Fixed

- Half-width characters no longer vanish sporadically in mixed Japanese/ASCII lines (#64): grouped half-width runs (#39) rendered text inside a grid-width div, and GPUI treated that width as a wrap width — a hairline (f32 ULP) overshoot of the shaped width made GPUI wrap the tail word/character onto an invisible second line inside the `overflow_hidden` row (e.g. "ターミナルUI" → "ターミナルU", "Fable 5 + max" → "Fable 5 + "). Rows now set `whitespace_nowrap` (structurally disables wrapping), and glyphs whose advance differs from the cell width (fallback-font symbols like ⏺ ⎿) are excluded from grouping into their own cell-width div so misalignment cannot accumulate. The #39 hang fix (element count reduction) is preserved: ASCII runs stay grouped
  日本語混在行で半角文字が確率的に消える問題を根治（#64）: 半角グループ化描画（#39）はグリッド幅の div 内にテキストを置くが、GPUI はその幅を折り返し幅として扱うため、シェイプ幅がヘアライン（f32 ULP）でも超えると末尾の単語/文字が折り返されて行 div の `overflow_hidden` 外へ消えていた（例:「ターミナルUI」→「ターミナルU」、「Fable 5 + max」→「Fable 5 + 」）。行 div に `whitespace_nowrap` を指定して折り返しを構造的に禁止し、advance がセル幅と一致しないグリフ（⏺ ⎿ 等のフォールバックフォント記号）はグループから除外してセル幅固定の個別 div に隔離、ずれの累積も遮断。#39 のハング解消効果（描画要素数削減）は維持（ASCII 連続はグループ化のまま）
- `migrate_legacy_default_profile` no longer strips user-configured model on every master launch (#67): when the backup file (`default.yaml.backup-1m`) already exists, the migration is considered done and skipped. Previously, each `tako master` / `tako setup` / spawn run re-triggered the migration, removing any model that had been set via `tako orchestrator profiles set --model`
  `migrate_legacy_default_profile` が master 起動のたびにユーザー設定の model を消す問題を修正（#67）: backup ファイル（`default.yaml.backup-1m`）が存在する場合はマイグレーション済みと判断してスキップするようにした。従来は `tako master` / `tako setup` / spawn の実行ごとにマイグレーションが再発火し、`tako orchestrator profiles set --model` で設定した model が消えていた
- Update checker no longer misreports GitHub API rate limits as "no update available" (#59): switched from GitHub API to web redirect-based version detection (not subject to API rate limits), introduced `CheckError` type to distinguish errors from genuine "no update" state, added silent retry on failure (waits until rate-limit reset for 403, 1 hour for others), and surfaced error details in CLI/MCP JSON and status bar
  更新チェッカーが GitHub API レート制限を「更新なし」と誤報告する問題を修正（#59）: GitHub API から Web リダイレクト方式（API レート制限の対象外）に移行し、`CheckError` 型でエラーと「更新なし」を区別、自動チェック失敗時の静かなリトライ（レート制限は reset 時刻まで、他は 1 時間後）を追加、CLI/MCP の JSON とステータスバーにエラー詳細を表示

## [0.2.7] - 2026-07-03

### Fixed

- Release build now includes PWA rebuild (#60): `build-app.sh` runs `npm ci && npm run build` for `web/tako-remote` before `cargo build`, ensuring `rust_embed` always bundles the latest PWA dist. `release.sh` verifies that the bundled JS contains source-derived markers (e.g. history UI strings) to prevent stale dist from shipping again. Without npm, a warning is shown if an existing dist is available; otherwise the build errors
  リリースビルドに PWA ビルド工程を組み込み（#60）: `build-app.sh` が `cargo build` の前に `web/tako-remote` の `npm ci && npm run build` を実行し、`rust_embed` に常に最新の PWA dist を埋め込む。`release.sh` は同梱 JS にソース由来マーカー（履歴 UI 文字列等）が含まれることを機械検証し、stale な dist の再発を防止。npm 不在時は既存 dist があれば警告スキップ、なければエラー終了

## [0.2.6] - 2026-07-03

### Added

- Remote PWA overhaul — two-layer architecture (#42, #26): history layer (`GET /api/panes/:id/scrollback` + client-side rendering with free scroll and text selection) + live screen layer (REST polling → WebSocket push with viewport-linked auto-resize on connect and reset on disconnect). `<input>` → `<textarea>` for Shift+Enter multiline input (#26). Quick keys via tmux send-keys raw sequences + ctrl toggle mode. CLI `tako remote scrollback` / MCP `tako_remote_scrollback` (51 MCP tools total)
  リモート PWA 二層構成刷新（#42, #26）: 履歴レイヤー（`GET /api/panes/:id/scrollback` + クライアント側描画、自由スクロール・テキスト選択対応）+ ライブ画面レイヤー（REST ポーリング → WebSocket プッシュ、接続時ビューポート連動自動リサイズ + 切断時リセット）。`<input>` → `<textarea>` で Shift+Enter 改行対応（#26）。Quick keys を tmux send-keys 生キーシーケンス経由に変更 + ctrl トグルモード。CLI `tako remote scrollback` / MCP `tako_remote_scrollback`（MCP 計 51 ツール）
- Homebrew update failure recovery (#50): detects "broken-brew" state (app exists but cask ledger is missing after a failed `brew upgrade`), offers zip-based fallback update via status bar button, and adds `tako update repair` (re-register cask ledger) / `tako update apply-zip` (force update via GitHub Releases zip). README troubleshooting section updated
  brew 更新失敗の復旧導線（#50）: `brew upgrade` 失敗後の「.app 実体あり・cask 台帳なし」詰み状態を自動検知し、ステータスバーに zip 更新ボタンを表示。`tako update repair`（cask 台帳の再締結）/ `tako update apply-zip`（zip 強制更新）を追加。README トラブルシューティングに復旧手順を追記

### Changed

- Orchestrator master system prompt now includes 6 quality-ops principles derived from cross-PR review (#53): root-cause-first instructions, same-file serialization, DoD for untested areas, integration review layer, master-owned Closes decisions, and completion definition
  オーケストレーター master 共通 system prompt に品質運用原則 6 点を組み込み（#53）: 根因先行の指示、同一ファイル直列化、機械検証なし領域の DoD、統合レビュー層、master が持つ Closes 判断、完遂の定義

### Fixed

- TCC permission prompts ("access data from other apps") no longer reset across rebuilds and in-app updates (#54): the code signature's designated requirement is now pinned to the bundle identifier instead of the signing certificate. Previously the requirement changed whenever the signing identity changed (multiple Apple Development certificates in the keychain, certificate expiry, or ad-hoc fallback), making macOS treat each build as a different app and invalidate previously granted permissions. Note: updating from ≤0.2.5 requires re-granting once due to the requirement migration; granting Full Disk Access to tako.app suppresses the per-target dialogs entirely (see README troubleshooting)
  TCC の許可（「ほかのアプリからのデータへのアクセス」等）が再ビルド・アプリ内更新でリセットされる問題を修正（#54）: コード署名の designated requirement を署名証明書依存から bundle identifier 固定に変更。従来は署名 identity が変わるたび（キーチェーンに複数の Apple Development 証明書・証明書失効・ad-hoc への劣化）に requirement が変わり、macOS が別アプリと判定して付与済み許可を無効化していた。注意: 0.2.5 以前からの更新時は requirement 移行のため 1 回だけ再許可が必要。tako.app にフルディスクアクセスを付与すると対象別ダイアログ自体が出なくなる（README トラブルシューティング参照）
- Remote PWA: soft keyboard Enter now works on mobile (#41): removed empty-input guard in `send()` that blocked bare Enter (needed for Claude Code permission prompts), added `<form>` submit event capture as reliable mobile Enter path, and `enterkeyhint="send"` for soft keyboard send button
  リモート PWA: スマホのソフトキーボードから Enter が送信可能に（#41）: 空入力をブロックしていた `send()` のガードを除去（Claude Code の許可プロンプトに空 Enter で応答するケースに対応）、`<form>` submit イベントで確実にモバイル Enter を捕捉、`enterkeyhint="send"` でソフトキーボードに送信ボタンを表示
- Remote PWA: empty Enter regression from #45 restored + WebSocket zombie reconnection prevented (#51, #52): re-enabled empty-input send button that was disabled during the textarea migration; WS event handlers are now nullified before `close()` to prevent stale pane connections from triggering reconnection timers
  リモート PWA: #45 で落ちた空 Enter 送信経路を復旧 + WS ゾンビ再接続を防止（#51, #52）: textarea 移行で無効化されていた空入力送信ボタンを復活、`close()` 前に WS イベントハンドラを null 化して旧ペインの非同期 onclose による再接続タイマー設定を根治
- Full-width character click now resolves to the correct cell (#37): click coordinate calculation used font shaping advance instead of grid-based `cell_width × column` — unified to the grid coordinate system
  全角文字行のクリックが正しいセルに解決するように修正（#37）: クリック座標計算がフォント shaping の advance 値を使用しておりグリッド座標系（`cell_width × 列番号`）と不一致だった問題を統一
- `orchestrator watch` no longer false-fires WORKER_IDLE when session_id is omitted (#44): pane → backend session → pid ancestor traversal now auto-resolves the session, using `claude agents --json` status as primary signal (screen pattern matching is fallback only)
  `orchestrator watch` が session_id 未指定時に WORKER_IDLE を空振りする問題を根治（#44）: pane → バックエンドセッション → pid 祖先辿りで session を自動解決し、`claude agents --json` の status を一次シグナル化（画面パターン推定はフォールバック）
- Self-test no longer hangs under CPU contention (#39): terminal rendering changed from one-div-per-character to grouped runs of same-style half-width characters, reducing GPUI element count by 60–90%
  CPU 競合下でセルフテストがハングする問題を解消（#39）: ターミナル描画を「1 文字 = 1 div」から同スタイル連続半角文字のグループ化に変更、GPUI 描画要素数を 60〜90% 削減
- IME candidate window no longer appears at bottom-left when cursor is hidden (#29): added `ime_cursor` field to `Screen` that tracks cursor position even when `CursorShape::Hidden` (used by TUI apps like Claude Code). `bounds_for_range` now always returns a valid position
  カーソル非表示時に IME 変換候補ウィンドウが画面左下に出る問題を修正（#29）: `Screen` に `ime_cursor` フィールドを追加し、`CursorShape::Hidden`（Claude Code 等の TUI アプリが使用）でもカーソル位置を追跡。`bounds_for_range` が常に有効な位置を返すよう修正

## [0.2.5] - 2026-07-03

### Fixed

- Shift+Enter now inserts a newline in Claude Code on machines without tmux (#28): modified-key CSI u encoding is now enabled for all panes, not just tmux-backend panes. Homebrew cask installs (which don't depend on tmux) were silently sending bare `\r` instead of CSI u sequences, breaking multiline input in Claude Code
  tmux 未導入環境でも Claude Code の Shift+Enter 改行が効くように修正（#28）: 修飾付きキーの CSI u 送出を tmux バックエンドペイン限定から全ペインに拡大。Homebrew cask 配布先（tmux 非依存）では素の `\r` が送出され、Claude Code のマルチライン入力が動作しなかった
- Tab/pane layout persistence no longer requires tmux (#30): saving and restoring the layout was silently disabled on machines without tmux (e.g. Homebrew installs), losing all tabs across restarts. Without tmux, the layout is still saved and restored with fresh shells at the saved cwd; with tmux, full restore (running processes) works as before
  タブ / ペイン構成の永続化が tmux 必須でなくなった（#30）: tmux 未導入マシン（Homebrew 配布先等）では保存・復元が無音で無効化され、再起動で全タブが消えていた。tmux 不在でも構成は保存され、保存 cwd の新シェルで復元される。tmux があれば従来通り実行中プロセスごと完全復元
- PTY deaths (shell exit, tmux client kicked, backend tmux server killed) no longer kill backend sessions nor delete layout.json (#30): only user/AI-initiated closes (× button, cmd+W, CLI/MCP close) do. When every pane dies at once (e.g. the backend tmux server is killed externally), tako now keeps layout.json and restores the full tab structure on next launch
  PTY 死亡（シェル exit・tmux クライアント kick・バックエンドサーバー kill）ではバックエンドセッションの kill と layout.json の削除を行わなくなった（#30）: 削除はユーザー / AI の明示 close（× / cmd+W / CLI・MCP close）に限定。バックエンド tmux サーバーが外部から kill され全ペインが一斉終了しても layout.json は保持され、次回起動でタブ構成が復元される

### Added

- In-app update with auto-detection of install method (#36): automatically detects whether tako was installed via Homebrew Cask or GitHub Releases and runs the appropriate update command. Shows a confirmation dialog warning that running processes will be lost, then saves layout → applies update → auto-restarts. Also detects duplicate `tako` CLI binaries on PATH. CLI `tako update status/check/apply` + MCP `tako_update` (50 MCP tools total)
  アプリ内更新 + 配布系統自動判別（#36）: Homebrew Cask / GitHub Releases のどちらでインストールされたかを自動判別し、適切な更新コマンドを実行。更新前にプロセス消失を警告する確認ダイアログを表示し、レイアウト保存 → 更新適用 → 自動再起動。PATH 上の `tako` CLI 重複も検知。CLI `tako update status/check/apply` + MCP `tako_update`（MCP 計 50 ツール）
- Persistence diagnostics (#30): restore outcome/reason and explicit layout deletions are logged to `<data_dir>/persist.log` (rotated at 256KB); corrupted layout files are stashed as `layout.json.corrupt`; `tako persist` / MCP `tako_persist` now report `layout_path` / `layout_exists` / `last_restore` / `log_path`
  永続化の診断機能（#30）: 復元の成否・理由・layout.json の明示削除を `<data_dir>/persist.log` に記録（256KB でローテート）。破損した layout.json は `layout.json.corrupt` へ退避。`tako persist` / MCP `tako_persist` が `layout_path` / `layout_exists` / `last_restore` / `log_path` を返すようになった

## [0.2.4] - 2026-07-02

### Fixed

- **Hotfix (#27)**: default orchestrator profile no longer hardcodes `claude-opus-4-6[1m]`, which made `tako master` unusable on Pro plans (1M-context models are Max/API-only). New default is **no model specification** — the master launches with the claude CLI's default model. `[1m]` models now require explicit opt-in in the profile and print a warning at launch
  **緊急修正（#27）**: 既定プロファイルの `claude-opus-4-6[1m]` ハードコードを廃止（1M コンテキスト版は Max/API プラン限定のため、Pro プランで `tako master` が起動不能だった）。新しい既定は**モデル無指定** = claude CLI の既定モデルで起動。`[1m]` モデルはプロファイルへの明示 opt-in のみとなり、起動時に警告を表示
- Automatic migration (#27): a `default.yaml` still containing the old hardcoded `model: claude-opus-4-6[1m]` is detected at startup (`tako master` / `tako setup` / spawn) and the model line is removed with a backup (`default.yaml.backup-1m`). User-specified models other than the old default are respected
  自動マイグレーション（#27）: 旧既定値 `model: claude-opus-4-6[1m]` が残る `default.yaml` を起動時（`tako master` / `tako setup` / spawn）に検出し、バックアップ（`default.yaml.backup-1m`）を取って model 行を除去。旧既定値以外のユーザー指定モデルは尊重する

### Changed

- Config precedence clarified (#27): `profiles/*.yaml` is the single source of truth for master/worker launch settings. The unused `master_model` / `worker_model` / `effort` keys in `config.yaml` are removed (legacy keys are ignored); `config.yaml` now only holds setup state and `auto_close` / `auto_push`. The setup assistant now writes model settings to profiles and no longer recommends 1M-context models to Pro-plan users
  設定の優先順位を明文化（#27）: master/worker の起動設定の正は `profiles/*.yaml` に一本化。誰にも読まれていなかった `config.yaml` の `master_model` / `worker_model` / `effort` キーを廃止（旧キーが残っていても無視される）。`config.yaml` は setup 状態と `auto_close` / `auto_push` のみに。セットアップアシスタントはモデル設定を profiles に書き込み、Pro プランユーザーに 1M コンテキスト版を提案しないよう修正

### Added

- Profile management CLI/MCP (#27): `tako orchestrator profiles list/show/set` (`--model` / `--clear-model` / `--effort` etc.) + MCP `tako_orchestrator_profiles` (49 MCP tools total) — fix a broken profile without editing YAML by hand
  プロファイル管理 CLI/MCP（#27）: `tako orchestrator profiles list/show/set`（`--model` / `--clear-model` / `--effort` 等）+ MCP `tako_orchestrator_profiles`（MCP 計 49 ツール）— YAML 手編集なしでプロファイルを修復可能に
- Orchestrator profile extensions (#25): per-profile worker model policy (`inherit` / `fixed` / `delegate`), system prompt block control (`disable` / `override` / `prepend` / `append`), and session identity injection
  オーケストレータープロファイル拡張（#25）: プロファイル単位の子 worker モデル制御（`inherit` / `fixed` / `delegate`）、system prompt のブロック単位制御（`disable` / `override` / `prepend` / `append`）、セッション identity 注入
- Remote access (#23 Phase A): WebSocket screen push channel `GET /ws?pane=<id>` — server-side 250ms diff detection, ANSI-colored screen + cursor/size (HTTP polling remains as fallback)
  リモートアクセス（#23 フェーズ A）: WebSocket 画面プッシュ `GET /ws?pane=<id>` — サーバー側 250ms 差分検知、ANSI 色付き画面 + カーソル/サイズ（HTTP ポーリングはフォールバックとして維持）
- Remote screen API: `?ansi=1` (colored output for xterm.js), `?lines=N` (scrollback history), cursor position and pane size in response
  リモート画面取得 API: `?ansi=1`（xterm.js 用色付き出力）、`?lines=N`（スクロールバック履歴）、カーソル位置・ペインサイズを応答に追加
- Viewport-linked resize: `POST /api/panes/:id/resize` + CLI `tako tmux resize` + MCP `tako_tmux_resize`
  ビューポート連動リサイズ: `POST /api/panes/:id/resize` + CLI `tako tmux resize` + MCP `tako_tmux_resize`
- Agent list API: `GET /api/agents` (claude agents --json proxy with tmux pane mapping) + CLI `tako remote agents` + MCP `tako_remote_agents`
  エージェント一覧 API: `GET /api/agents`（claude agents --json プロキシ + tmux ペイン対応付け）+ CLI `tako remote agents` + MCP `tako_remote_agents`
- Conversation log API: `GET /api/sessions/:id/messages?tail=N` (normalized Claude Code transcript) + CLI `tako remote messages` + MCP `tako_remote_messages`
  会話ログ API: `GET /api/sessions/:id/messages?tail=N`（Claude Code transcript の正規化）+ CLI `tako remote messages` + MCP `tako_remote_messages`
- Pane close endpoint: `POST /api/panes/:id/close`
  ペインを閉じるエンドポイント: `POST /api/panes/:id/close`

### Changed

- Connect URL token moved to URL fragment (`/#/connect?token=...`) — no longer appears in server/tunnel access logs or Referer
  接続 URL のトークンを URL fragment 化（`/#/connect?token=...`）— サーバー/トンネルのアクセスログや Referer に残らない

### Fixed

- Shift+Enter now inserts a newline in Claude Code on machines without tmux (#28) — modified-key CSI u encoding is now enabled for all panes, not just tmux-backend panes; the setup assistant no longer claims to configure Claude Code keybindings
  tmux 未導入環境でも Claude Code の Shift+Enter 改行が効くように修正 (#28) — 修飾付きキーの CSI u 送出を tmux バックエンドペイン限定から全ペインに拡大。setup アシスタントが Claude Code 側キーバインドの設定を掲げる案内も廃止
- KV relay URL mismatch between daemon and PWA (unified to the live worker)
  デーモンと PWA で KV リレー URL が不一致だった問題を修正（稼働中の Worker に統一）
- Prompt delivery to claude TUI is now verified (#32): text is pasted via bracketed paste, the submitting Enter is sent as a separate delayed key event, and the input box is checked to be empty afterwards (with standalone Enter retries) — fixes multiline prompts stuck in the input box and intermittent Enter misses in `tako orchestrator spawn` / `tako send` / MCP `tako_send_input`
  claude TUI へのプロンプト送達を検証付きに（#32）: 本文は bracketed paste で貼り付け、送信の Enter は分離した単独キーとして遅延送信し、送信後に入力欄が空へ戻ったことを検証（残留時は Enter 単独再送）— `tako orchestrator spawn` / `tako send` / MCP `tako_send_input` のマルチライン残留・Enter 空振りを修正
- Trust dialog no longer consumes the spawn prompt (#32): the worker cwd is pre-trusted in `~/.claude.json` before launch, with on-screen dialog detection → auto-accept as fallback
  信頼確認ダイアログが spawn プロンプトを消費する問題を修正（#32）: 起動前に worker の cwd を `~/.claude.json` で事前信頼し、フォールバックとしてダイアログ検出 → 自動承諾も実装
- tmux session-targeted send/read fallback was broken on tmux 3.6 (`can't find pane: =<session>`) — target-pane commands now use the explicit `=<session>:` form
  tmux session 指定の send/read フォールバックが tmux 3.6 で壊れていた問題を修正（`can't find pane: =<session>`）— target-pane 系コマンドは `=<session>:` 形式に統一

## [0.2.2] - 2026-07-02

### Added

- Orchestrator profiles: `tako master -<name>` to launch with different configurations (model, effort, system prompt, project subset)
  オーケストレータープロファイル機能: `tako master -<名前>` で設定別のマスターを起動可能（モデル・effort・システムプロンプト・プロジェクトサブセット）
- Profile management: profiles stored in `~/Library/Application Support/tako/orchestrator/profiles/`
  プロファイル管理: `~/Library/Application Support/tako/orchestrator/profiles/` に YAML で保存
- `tako setup --check` now shows available profiles
  `tako setup --check` でプロファイル一覧を表示
- Default profile auto-created on first `tako master` run
  初回 `tako master` 実行時にデフォルトプロファイルを自動生成
- Backward compatible: `tako master dev` (old suffix form) still works
  後方互換: `tako master dev`（旧サフィックス形式）も引き続き動作

## [0.2.1] - 2026-07-02

### Added

- In-app auto-update notification: a status bar notification appears when a new stable release is available, with one-click update
  アプリ内自動更新通知機能を追加。新しい安定版がリリースされるとステータスバーに通知が表示され、ワンクリックで更新できます

## [0.2.0] - 2026-07-02

### Added

#### Interactive Setup / 対話式セットアップ

- `tako setup`: interactive setup command for Claude Code configuration (model selection, effort, CLAUDE.md backup)
  `tako setup`: Claude Code 設定の対話式セットアップコマンド（モデル選択・effort 設定・CLAUDE.md 自動バックアップ）
- `tako setup --reset`: reset and restart setup in one step
  `tako setup --reset`: リセット後にそのままセットアップを再開

#### Menu Bar & Window Management / メニューバー・ウィンドウ管理

- Menu bar: Open Directory, Open Repository, New Window; CLI `tako --dir` for launching with a specific directory
  メニューバー拡充: ディレクトリを開く・リポジトリを開く・新規ウィンドウ + CLI `tako --dir`

#### Media & File Preview / メディア・ファイルプレビュー

- mp4 preview: seek with arrow keys/click, keyboard shortcuts for playback control
  mp4 プレビュー: 矢印キー/クリックでシーク、キーボードショートカットで再生制御
- WebView pane: embedded Chrome-based web view within pane (headless mode, isolated profile)
  WebView ペイン: ペイン内の埋め込み Chrome ベース Web ビュー（headless モード、一時プロファイル）

#### Drag & Drop / ドラッグ＆ドロップ

- OS-level drag & drop: drop files/folders onto tako with context-aware behavior per drop target
  OS レベル D&D: ファイル/フォルダを tako にドロップ、ドロップ先に応じた挙動の出し分け

### Improved

#### Documentation Site / ドキュメントサイト

- Documentation site (tako-docs.pages.dev): Claude Design theme, improved content, sidebar widgets, mascot fix
  ドキュメントサイト（tako-docs.pages.dev）: Claude Design テーマ刷新・コンテンツ充実・サイドバーウィジェット・マスコット修正
- Distribution research and implementation draft (.pkg, Homebrew Cask)
  配布方法の調査結果と実装ドラフト（.pkg、Homebrew Cask）

#### Distribution / 配布

- Homebrew Cask support: `brew install --cask takushio2525/tako/tako`
  Homebrew Cask 対応: `brew install --cask takushio2525/tako/tako`

#### Project Infrastructure / プロジェクト基盤

- Issue templates for bug reports and feature requests
  Issue テンプレートの追加（バグ報告・機能リクエスト）
- .gitattributes for consistent line endings and binary detection
  .gitattributes 追加（改行コード統一・バイナリ判定）

### Fixed

- `orchestrator_spawn` CLI/MCP: pane/tab priority order was inverted
  `orchestrator_spawn` CLI/MCP: pane/tab 優先順位の逆転を修正
- `orchestrator_spawn`: pane/tab parameter now required to prevent ambiguous placement
  `orchestrator_spawn`: pane/tab 指定を必須化し配置の曖昧さを解消
- WebView Chrome launch: use temporary profile to avoid conflicts with existing Chrome sessions
  WebView Chrome 起動: 一時プロファイルで既存 Chrome との競合を回避
- `tako setup`: model suggestion based on user context + latest info; effort fixed to high; interactive mode
  `tako setup`: モデル提案をユーザー状況ベースに改善、effort を high 固定、対話モード修正

## [0.1.0] - 2026-06-26

### Added

#### Terminal Core / ターミナル基盤

- macOS terminal with tabs, pane split/resize/focus, 256-color/truecolor, copy-on-select, bracket paste, IME inline composition, .app bundle with code signing
  macOS ターミナル: タブ・ペイン分割/リサイズ/フォーカス・256色/truecolor・copy-on-select・ブラケットペースト・IMEインライン変換・コード署名付き.appバンドル

#### CLI & MCP / CLI・MCPサーバー

- `tako` CLI with subcommands: split, send, focus, list, read, close, title, resize, equalize, tab operations
  `tako` CLI サブコマンド: split/send/focus/list/read/close/title/resize/equalize/tab操作
- Built-in MCP server (stdio bridge + Streamable HTTP) with zero-config Claude Code connection (`tako setup-mcp`)
  内蔵MCPサーバー（stdioブリッジ + Streamable HTTP）、Claude Codeゼロ設定接続（`tako setup-mcp`）

#### Passive Detection / パッシブ検知

- Shell integration via OSC 7/133 (zsh/bash/fish auto-injection, cwd/state/exit_code tracking)
  シェル統合（OSC 7/133、zsh/bash/fish自動注入、cwd/状態/終了コード追跡）
- Listen port detection (macOS libproc) with inline suggestion chips
  listenポート検知（macOS libproc）+ インライン提案チップ
- AI auto-rename for tabs and panes (Claude Haiku + heuristic fallback)
  タブ・ペインのAI自動リネーム（Claude Haiku + ヒューリスティックフォールバック）
- tmux session visibility panel with tab-grouped display
  tmuxセッション可視化パネル（タブ別グルーピング表示）

#### Workspace / ワークスペース

- File tree sidebar with multi-root workspace display (per-tab cwd aggregation)
  ファイルツリーサイドバー（タブごとのcwd集約マルチルート表示）
- Code preview with syntax highlighting (syntect) and line numbers
  シンタックスハイライト付きコードプレビュー（syntect）+ 行番号
- Markdown preview with rendered/code toggle
  Markdownプレビュー（レンダリング/コード切替）
- Context menu (path copy, Finder reveal, cd, rename, new file/folder, trash) with inline editing
  コンテキストメニュー（パスコピー/Finder表示/cd/リネーム/新規ファイル・フォルダ/ゴミ箱）+ インライン編集
- Drag & drop path insertion from file tree to terminal pane
  ファイルツリーからターミナルペインへのD&Dパス挿入

#### Session Persistence / セッション永続化

- tmux backend: full session restore on restart (running processes + screen content)
  tmuxバックエンド永続化: 再起動時のセッション完全復元（実行中プロセス + 画面内容）
- Graceful fallback to direct spawn when tmux is unavailable; `tako persist` toggle
  tmux未使用環境では直接spawnへ劣化、`tako persist` でトグル可能

#### Shelving / たまり場

- Pane and tab shelving: hide from view while keeping processes alive
  ペイン/タブ退避: プロセスを維持したまま表示から除外
- Drawer UI with live terminal preview cards, horizontal scroll, and drag-and-drop restore
  ライブプレビューカード付きドロワーUI（横スクロール + D&D復帰）

#### Panel & UI / パネル・UI

- Status bar (Zed/VSCode style) with file tree, tmux, and git sidebar toggles
  ステータスバー（Zed/VSCode風）+ ファイルツリー/tmux/gitサイドバートグル
- Integrated tmux view with status badges, orphan detection, and one-click cleanup
  統合tmuxビュー（状態バッジ、orphan検出、ワンクリッククリーンアップ）
- Tab tree: hover preview, pin-to-float, collapse/expand
  タブツリー: ホバープレビュー・ピン留めフロート・折りたたみ
- git graph + diff viewer (sidebar accordion: branch/changes/commits/diff)
  git graph + diffビューア（サイドバーアコーディオン: ブランチ/変更/コミット/diff）

#### Orchestrator / オーケストレーター

- Built-in orchestrator: `tako master` for multi-agent coordination with worker spawn/watch/status
  内蔵オーケストレーター: `tako master` でマルチエージェント連携（worker spawn/watch/status）
- Project management via `tako orchestrator projects`
  `tako orchestrator projects` によるプロジェクト管理

#### Remote Access / リモートアクセス

- HTTP API + PWA for remote terminal access with cloudflared tunnel integration
  HTTP API + PWAリモートターミナル（cloudflaredトンネル統合）
- Daemon mode with QR code display (`tako remote start/stop/status`)
  QRコード表示付きデーモンモード（`tako remote start/stop/status`）

#### Reliability & Performance / 信頼性・パフォーマンス

- MCP/IPC restart resilience (fixed socket path + persistent token)
  MCP/IPC再起動耐性（固定ソケットパス + 永続トークン）
- Full-width character rendering fix, half-width character disappearance fix
  全角文字幅の根本修正、半角文字消失バグ根治
- Spawn reliability: TAKO_PANE_ID stale issue root cause fix
  spawn信頼性: TAKO_PANE_ID stale問題の根治
- UI rendering optimization (16ms debounce, event-driven file tree sync, cached style runs and rows)
  UI描画最適化（16msデバウンス、イベント駆動ファイルツリー同期、スタイルラン/行キャッシュ）
- main.rs modular decomposition (13,736 → 8,359 lines, 39% reduction)
  main.rsモジュール分割（13,736 → 8,359行、39%削減）

#### Distribution / 配布

- GitHub Releases distribution with `scripts/release.sh` (auto version + CHANGELOG extraction)
  GitHub Releases配布（`scripts/release.sh`、バージョン自動読み取り + CHANGELOG連携）
- Version management via `[workspace.package]` in Cargo.toml
  Cargo.toml `[workspace.package]` によるバージョン一元管理
