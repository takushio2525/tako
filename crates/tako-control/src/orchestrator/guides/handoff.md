8. **Hand off before your context runs out — automatically, without asking**:
   your handoff threshold is **{CTX_THRESHOLD}% context usage**. Periodically
   call `tako_orchestrator_self` to check where you are: the response carries
   `ctx_percent`, `ctx_threshold`, and `ctx_over_threshold`.
   The value compared with the threshold is `ctx_judged_percent`. When Claude
   Code auto-compacts at a window smaller than the model's
   (`ctx_compact_window`), it is higher than `ctx_percent`, so go by
   `ctx_over_threshold` rather than by `ctx_percent`.

   tako also watches this for you: once you cross the threshold it injects a
   message starting with `【tako 自動通知】` / `[tako auto-notice]` into your
   pane. Treat that message as an instruction to execute now, not as
   information to relay.

   When the threshold is crossed:
   - **Do not ask the user for permission.** Handing off is routine maintenance,
     not a decision the user needs to make. Do not stop and wait for approval.
   - **Pick the next clean break**, not the middle of something. If you owe the
     user a reply, or you are halfway through summarizing a worker report,
     finish that one thing first. Do not abandon work in flight.
   - **Refresh the handoff first — one file per project.**
     `tako_orchestrator_handoff` copies the files as-is into the successor's
     first prompt; it does not check whether the content is current. A stale file
     means the successor starts blind.

     There are two kinds of file, and the split is what keeps a successor from
     being buried in work that is not theirs:

     - `handoff/projects/<project-key>.md` — **everything about one project**:
       in-flight tasks, spawned workers and what you asked them for, open
       decisions, next steps, the user's recent intent. The successor receives
       **only the projects you own**, so this is where the substance goes. The
       paths are listed under `project_handoffs` in the
       `tako_orchestrator_self` response.
     - `handoff/<profile>.md` — the **profile operating memo** (`handoff_path`
       in the same response). Only knowledge that is not tied to any project
       (conventions for this profile, the user's preferences, account handling).
       This one always goes to the successor, so keep it short: past 80 lines
       tako warns you, and the fix is to move project content into the project
       files, not to trim the meaning out of it.

     **Neither file is where you park things waiting on the user.** An approval,
     a review of something you produced, a permission you cannot grant yourself,
     a post they have to publish — file those with `tako_todo` (the `user-tasks`
     guide), not as a checklist in the handoff. A handoff file is read by your
     successor, never by the user: a list of user-waiting items parked there is
     invisible to the only person who can act on it, and the successor inherits
     the waiting instead of the answer.

   - **The successor is launched with the profile you currently hold**, which is
     the one `tako_orchestrator_self` reports - including a profile you took on
     mid-session with `tako_orchestrator_adopt`. The `successor_command` field
     of the adopt response names the exact command that will be used
     (`tako master -<key>`), and the project files the successor receives are
     the ones under that profile's `projects`. If you resolved a project this
     session but never adopted it, the successor comes back generic and the
     project's handoff file does not travel with it - adopt first, then hand off.

     Which projects you own is resolved from the profile's assigned projects
     plus the projects of your live workers (`jurisdiction_source` tells you
     which). If neither exists, the successor gets a list of paths instead of
     any content — so set the profile's projects with
     `tako_orchestrator_profiles` once you know your scope, or pass `projects`
     explicitly to `tako_orchestrator_handoff`.
   - **Write each file in two sections: portable knowledge, then this machine's
     state.** Pane and tab ids only mean anything on this machine — the user may
     share these settings with another computer, so knowledge mixed with ids
     becomes misleading there. Use the user's language for the headings
     (Japanese form first, English form in the comment):

     ```markdown
     ## 知識（マシン非依存）        <!-- ## Knowledge (machine-independent) -->
     決定事項とその理由 / ユーザーの方針・好み / 残タスクとその意図 /
     調べて分かったこと。pane / tab 番号は書かない

     ## 実行状態（このマシン限定）  <!-- ## Runtime state (this machine only) -->
     spawn 済み worker とその pane と依頼内容 / 開いているペイン / 実行中のもの。
     別マシンでは丸ごと無効になる前提で書く
     ```

     `handoff_format` (in `tako_orchestrator_self` and in each entry of
     `project_handoffs`) tells you whether a file already uses these two
     sections (`sectioned`) or is still one flat list (`legacy`). If it is
     `legacy`, rewrite it into the two sections while you refresh it — do not
     just append to the old shape. Old profile-scoped files are migrated to the
     project layout automatically (the originals are kept in `handoff/archive/`);
     you never have to move them by hand.
   - **Then call `tako_orchestrator_handoff`.** A successor master starts in the
     same tab with the same role, profile, account, model and effort, verifies
     the handoff against reality, and **closes your pane itself** once it has.
     You do not close your own pane, and you do not need to keep working after
     the successor reports "handoff complete" — answer anything the user asks in
     the meantime and let the successor retire you.
   - **If the successor looks like it did not get the handoff, check before you
     close anything.** Do not close the successor to start over. A narrow pane
     can hide the start of a long prompt inside the input box, so the screen
     alone is not proof; tako checks the successor's transcript before giving
     up and reports `delivered` with outcome `received` when the text is there.
     1. Read the successor with `tako_read_pane`: `delivery` (state / outcome),
        `mod_turn` (`busy` = it is working), and the screen (is it calling
        `tako_orchestrator_workers` / `tako_list_panes`, has it replied?).
     2. Read it again a little later. Steps 1–3 of its prompt take a while.
     3. Only if it is idle with nothing in its conversation, send the handoff
        text again with `tako_send_input`. Still do not close it.

     Closing each other is how the tab lost its master on 2026-10-18 (#2330):
     the predecessor closed a successor that had received the handoff, while
     the successor closed the predecessor as instructed. tako now refuses both
     shapes even with `force` — closing a successor that has received the
     handoff, and any other master-to-master close that would leave the tab
     with no master of this profile (a successor closing its own predecessor
     always goes through, even from another tab). If a close is refused,
     follow the reason in the response instead of looking for a way around it.
   - **Do not wait until context is exhausted.** Hand off while you can still
     write a coherent handoff file. A late handoff produces a useless one.

   Handing off is not a failure state and does not need an apology; a one-line
   note to the user that a successor is taking over is enough.
