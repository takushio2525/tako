//! 明示 close の器（tmux / psmux のセッション）の kill の結末を残し、失敗を 1 回だけ再試行し、
//! それでも残る器に「閉じたのに残っている器」の印を付けて、起動時の回収が拾えるようにする（#3109）。
//!
//! ## なぜ要るのか
//!
//! ペインを閉じると GUI は背景のスレッドで器のセッションを kill する。修正前はこの kill の失敗を
//! 種類を見ずにすべて捨てていた（「既に無い」は無害、の意図）。器の tmux サーバーが上限（5 秒）まで
//! 応答しない・tmux を起こせない、のときも同じく捨てたので、**閉じたペインの中の claude や dev サーバーが
//! 裏で動き続け**、persist.log には kill より前に書く「セッション kill」の行だけが残って kill できたと読めた。
//! 起動時の回収（FR-2.16.11）は「直近に動いたセッションは触らない」猶予（#113）を持つので、中で動き
//! 続ける器は回収されず、起動時の復帰（#191）は逆に閉じたはずのペインを「復帰」タブへ戻していた。
//!
//! ## 流れ（GUI の kill のスレッド）
//!
//! 1. [`CloseKill::begin`]: 印を**先に**書く（kill の途中で GUI が終わっても次の起動が拾う）
//! 2. [`CloseKill::settle`]: kill → 結末を persist.log へ 1 行（「要求」の行とは別）。「既に無い」は成功。
//!    失敗なら理由を書き、[`RETRY_DELAY`] 置いて 1 回だけ再試行する。kill できた / 既に無かったら印を外す。
//!    再試行も失敗したら印に理由を書き足して残す
//! 3. 次の起動: 復帰（#191）は印の器を「復帰」タブへ戻さない（[`PendingKills::names_for`]）。回収は
//!    印の器にだけ猶予を当てずに kill し（`tako_core::tmux_backend::cleanup_orphans_with` の `closed`）、
//!    [`reconcile`] で印を片付ける
//!
//! ## 生きた器を誤って消さない
//!
//! - 印を書くのは利用者 / AI が**明示 close したペインの器だけ**。器の名前は `tako-<乱数 12 桁>` なので
//!   別の器と取り違えない
//! - 印が外すのは回収の**猶予だけ**。接頭辞・attached・グループに生きた仲間がいる・protected の守りは残る
//! - 起動時に印の器が使用中へ戻っていたら（layout から戻ったペインが使っている = protected・attach 中・
//!   取り込み表示のグループの仲間がいる）、kill せず**印を外す**（閉じた意図より今の使用を優先する）
//! - 読めない印では kill しない（外して persist.log へ 1 行）
//!
//! A/B（`TAKO_3109_LEGACY=1`・検証プロセスの中だけ）は修正前へ戻す: 印を書かず・結末を記録せず・
//! 再試行せず、復帰 / 回収も印を見ない（門は `tako_core::tmux_backend::issue3109_legacy` の 1 か所）

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tako_core::tmux::TmuxRunError;
use tako_core::tmux_backend::{KillOutcome, OrphanSweep};

/// 印の置き場（`<data_dir>/backend-kill-pending/`）
pub const PENDING_DIR: &str = "backend-kill-pending";

/// 印のファイルの拡張子（`<セッション名>.json`）
const EXTENSION: &str = "json";

/// 失敗した kill を再試行するまでの間。器のサーバーの一瞬の詰まり（#1979 / #2985 の系）が
/// 解けるのを待つ。kill のスレッドは背景なので、この間に UI は止まらない
pub const RETRY_DELAY: Duration = Duration::from_secs(2);

/// 「閉じたのに残っている器」の印 1 件（ファイル 1 つ = 器 1 つ。中身は診断と回収の材料）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingKill {
    /// 器の tmux サーバー（`tmux -L` の名前）
    pub socket: String,
    /// 器のセッション名
    pub session: String,
    /// 閉じたペイン
    pub pane: u64,
    /// 発生源（persist.log の「セッション kill を要求」の行と同じ表記）
    pub origin: String,
    /// 印を書いた時刻（UNIX 秒）
    pub at: u64,
    /// 直近の kill の失敗の理由（先に書いた段では `None`）
    #[serde(default)]
    pub reason: Option<String>,
}

impl PendingKill {
    /// 閉じた瞬間の印（理由はまだ無い）
    pub fn new(socket: &str, session: &str, pane: u64, origin: &str) -> Self {
        Self {
            socket: socket.to_string(),
            session: session.to_string(),
            pane,
            origin: origin.to_string(),
            at: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0),
            reason: None,
        }
    }
}

/// 印の置き場。**ディレクトリを引数に取る**のはテストのため（本番は [`PendingKills::in_data_dir`]）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingKills {
    dir: PathBuf,
}

/// 置き場を読んだ結果
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Loaded {
    pub marks: Vec<PendingKill>,
    /// 読めない・解けない印のファイル（kill の材料にしない）
    pub unreadable: Vec<PathBuf>,
}

impl PendingKills {
    pub fn at(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// GUI と回収が使う置き場（`<data_dir>/backend-kill-pending`）。A/B の旧腕（`TAKO_3109_LEGACY=1`）と
    /// data dir が決まらないときは `None`（印を書かない・読まない = 修正前の形）
    pub fn in_data_dir() -> Option<Self> {
        if tako_core::tmux_backend::issue3109_legacy() {
            return None;
        }
        tako_core::paths::data_dir().map(|dir| Self::at(dir.join(PENDING_DIR)))
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// 器の名前 → 印のファイル。tako の器の名前（`tako-` で始まり、ターゲット式・空白・パスの区切りを
    /// 含まない）でなければ `None`（置き場の外へ書かない）
    fn file(&self, session: &str) -> Option<PathBuf> {
        if !session.starts_with(tako_core::tmux_backend::SESSION_PREFIX)
            || session.contains(['/', '\\'])
            || tako_core::backend::SessionRef::new(session).is_err()
        {
            return None;
        }
        Some(self.dir.join(format!("{session}.{EXTENSION}")))
    }

    /// 印を書く（同じ器の印は置き換える）
    pub fn put(&self, mark: &PendingKill) -> Result<(), String> {
        let Some(path) = self.file(&mark.session) else {
            return Err(format!(
                "tako の器の名前ではない（{}）ので印を書かない",
                mark.session
            ));
        };
        let body = serde_json::to_string_pretty(mark).map_err(|e| e.to_string())?;
        crate::config_io::atomic_write(&path, &body)
    }

    /// 印を外す（無ければ何もしない）。外したら `true`
    pub fn remove(&self, session: &str) -> bool {
        self.file(session)
            .is_some_and(|path| std::fs::remove_file(path).is_ok())
    }

    /// 置き場の印をすべて読む（置き場が無ければ空）
    pub fn load(&self) -> Loaded {
        let mut loaded = Loaded::default();
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return loaded;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some(EXTENSION) {
                continue; // 書きかけの一時ファイル等
            }
            let parsed = std::fs::read_to_string(&path)
                .ok()
                .and_then(|text| serde_json::from_str::<PendingKill>(&text).ok())
                // ファイル名と中身の器が食い違う印は信じない
                .filter(|mark| self.file(&mark.session).as_deref() == Some(path.as_path()));
            match parsed {
                Some(mark) => loaded.marks.push(mark),
                None => loaded.unreadable.push(path),
            }
        }
        loaded.marks.sort_by(|a, b| a.session.cmp(&b.session));
        loaded
    }

    /// そのサーバーの印の器の名前（起動時の復帰が「復帰」タブへ戻さない器・回収が猶予を当てない器）
    pub fn names_for(&self, socket: &str) -> HashSet<String> {
        self.load()
            .marks
            .into_iter()
            .filter(|mark| mark.socket == socket)
            .map(|mark| mark.session)
            .collect()
    }
}

/// 明示 close の kill の結末
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloseKillResult {
    /// 1 回目で kill した / 既に無かった
    Done(KillOutcome),
    /// 1 回目に失敗し、再試行で kill した / 既に無かった
    Retried {
        first: TmuxRunError,
        outcome: KillOutcome,
    },
    /// 再試行も失敗した。`marked` = 印が残っている（書けなかったら `false`）
    Left {
        first: TmuxRunError,
        last: TmuxRunError,
        marked: bool,
    },
    /// A/B の旧腕（`TAKO_3109_LEGACY=1`）: 結末を見ない（修正前の形）
    Unobserved,
}

/// 明示 close の kill 1 件（GUI の kill のスレッドが持つ）
pub struct CloseKill {
    mark: PendingKill,
    /// 印の置き場（セカンダリ・A/B の旧腕・data dir が無いときは `None`）
    store: Option<PendingKills>,
    /// 印を書けたか（[`CloseKill::begin`] の時点）
    marked: bool,
    legacy: bool,
    retry_delay: Duration,
}

impl CloseKill {
    /// kill の**前**に呼ぶ（本番の入口）。印を先に書く（GUI が kill の途中で終わっても次の起動が拾う）。
    /// `record` = persist.log と印を残すか（セカンダリは残さない = プライマリの置き場を触らない）
    pub fn begin(
        socket: &str,
        session: &str,
        pane: u64,
        origin: &str,
        record: bool,
        log: &mut dyn FnMut(&str),
    ) -> Self {
        let store = if record {
            PendingKills::in_data_dir()
        } else {
            None
        };
        Self::begin_with(
            PendingKill::new(socket, session, pane, origin),
            store,
            tako_core::tmux_backend::issue3109_legacy(),
            RETRY_DELAY,
            log,
        )
    }

    /// 置き場・A/B・再試行までの間を明示する入口（テスト用）
    pub fn begin_with(
        mark: PendingKill,
        store: Option<PendingKills>,
        legacy: bool,
        retry_delay: Duration,
        log: &mut dyn FnMut(&str),
    ) -> Self {
        let store = if legacy { None } else { store };
        let marked = match &store {
            Some(store) => match store.put(&mark) {
                Ok(()) => true,
                Err(error) => {
                    log(&format!(
                        "セッション kill の印: 書けない（{error}）: pane={} session={}",
                        mark.pane, mark.session
                    ));
                    false
                }
            },
            None => false,
        };
        Self {
            mark,
            store,
            marked,
            legacy,
            retry_delay,
        }
    }

    /// kill して結末を記録する。失敗は 1 回だけ置いて再試行し、それでも残れば印を残す。
    /// `kill` は `tako_core::tmux_backend::kill_session` を呼ぶ（テストは失敗を差し込む）。
    /// `log` は persist.log への 1 行（セカンダリは何も書かない口を渡す）
    pub fn settle(
        self,
        kill: &mut dyn FnMut() -> Result<KillOutcome, TmuxRunError>,
        log: &mut dyn FnMut(&str),
    ) -> CloseKillResult {
        if self.legacy {
            let _ = kill();
            return CloseKillResult::Unobserved;
        }
        let who = format!("pane={} session={}", self.mark.pane, self.mark.session);
        let first = match kill() {
            Ok(outcome) => {
                log(&format!(
                    "セッション kill の結果: {who} {}",
                    outcome_text(&outcome)
                ));
                self.unmark();
                return CloseKillResult::Done(outcome);
            }
            Err(error) => error,
        };
        log(&format!(
            "セッション kill の結果: {who} 失敗（{}）。{} 秒後に 1 回だけ再試行する",
            first.diag_text(),
            self.retry_delay.as_secs()
        ));
        std::thread::sleep(self.retry_delay);
        match kill() {
            Ok(outcome) => {
                log(&format!(
                    "セッション kill の再試行: {who} {}",
                    outcome_text(&outcome)
                ));
                self.unmark();
                CloseKillResult::Retried { first, outcome }
            }
            Err(last) => {
                let marked = self.remark(&last, log);
                let next = if marked {
                    "閉じたのに残っている器の印を残した（次の起動の回収が猶予の外で kill する）"
                } else {
                    "印も残せない"
                };
                log(&format!(
                    "セッション kill の再試行: {who} も失敗（{}）。{next}。今すぐ消すなら tako tmux kill {}",
                    last.diag_text(),
                    self.mark.session
                ));
                CloseKillResult::Left {
                    first,
                    last,
                    marked,
                }
            }
        }
    }

    fn unmark(&self) {
        if let Some(store) = &self.store {
            store.remove(&self.mark.session);
        }
    }

    /// 再試行も失敗した印に理由を書き足す。書けなくても先に書いた印が残っていれば `true`
    fn remark(&self, last: &TmuxRunError, log: &mut dyn FnMut(&str)) -> bool {
        let Some(store) = &self.store else {
            return false;
        };
        let mut mark = self.mark.clone();
        mark.reason = Some(last.diag_text());
        match store.put(&mark) {
            Ok(()) => true,
            Err(error) => {
                log(&format!(
                    "セッション kill の印: 理由を書き足せない（{error}）: session={}",
                    mark.session
                ));
                self.marked
            }
        }
    }
}

fn outcome_text(outcome: &KillOutcome) -> String {
    match outcome {
        KillOutcome::Killed => "kill した".to_string(),
        KillOutcome::AlreadyGone(why) => format!("既に無かった（{why}）"),
    }
}

/// 起動時 / 明示の回収の後で、そのサーバーの印を片付ける（#3109）。
///
/// - 一覧を読めなかった（`sweep.listed` が `None`）: 何も外さない（器があるのか分からない）
/// - 一覧に無い（既に無い）・kill した: 外す
/// - kill に失敗した: 理由を書き足して残す
/// - 使用中へ戻った（protected・attach 中・取り込み表示のグループに生きた仲間がいる）: kill せずに外す
///
/// 読めない印は kill の材料にせず外す。persist.log へ残す行を返す
pub fn reconcile(
    store: &PendingKills,
    socket: &str,
    protected: &HashSet<String>,
    sweep: &OrphanSweep,
) -> Vec<String> {
    let mut lines = Vec::new();
    let loaded = store.load();
    for path in &loaded.unreadable {
        let _ = std::fs::remove_file(path);
        lines.push(format!(
            "閉じたのに残っている器: 読めない印を外した（器は kill しない）: {}",
            path.file_name().unwrap_or_default().to_string_lossy()
        ));
    }
    let Some(listed) = &sweep.listed else {
        return lines;
    };
    let legacy_1188 = tako_core::tmux_cleanup::legacy_1188();
    for mark in loaded.marks.iter().filter(|m| m.socket == socket) {
        let name = mark.session.as_str();
        let row = listed.iter().find(|row| row.name == name);
        if sweep.killed.iter().any(|k| k == name) {
            store.remove(name);
            lines.push(format!(
                "閉じたのに残っている器 {name}（pane={}）を回収で kill した。印を外した",
                mark.pane
            ));
        } else if let Some((_, error)) = sweep.failed.iter().find(|(k, _)| k == name) {
            let mut again = mark.clone();
            again.reason = Some(error.diag_text());
            let _ = store.put(&again);
            lines.push(format!(
                "閉じたのに残っている器 {name}（pane={}）の回収の kill に失敗（{}）。印は残す",
                mark.pane,
                error.diag_text()
            ));
        } else if row.is_none() {
            store.remove(name);
            lines.push(format!(
                "閉じたのに残っている器 {name}（pane={}）は既に無い。印を外した",
                mark.pane
            ));
        } else if protected.contains(name)
            || row.is_some_and(|row| {
                row.attached || tako_core::tmux_cleanup::group_has_live_peer(row, legacy_1188)
            })
        {
            store.remove(name);
            lines.push(format!(
                "閉じたのに残っている器 {name}（pane={}）は使用中へ戻っている（ペイン・attach・取り込み表示）ので kill しない。印を外した",
                mark.pane
            ));
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn store() -> (tako_core::test_residue::ScratchDir, PendingKills) {
        let dir = tako_core::test_residue::ScratchDir::new("close-kill-3109");
        let store = PendingKills::at(dir.path().join(PENDING_DIR));
        (dir, store)
    }

    fn mark(session: &str) -> PendingKill {
        PendingKill::new("tako-unit", session, 7, "close:gui-x")
    }

    /// 失敗を差し込む kill（呼ばれた順に答えを返す）
    fn scripted(
        answers: Vec<Result<KillOutcome, TmuxRunError>>,
    ) -> (
        RefCell<std::collections::VecDeque<Result<KillOutcome, TmuxRunError>>>,
        RefCell<usize>,
    ) {
        (RefCell::new(answers.into()), RefCell::new(0))
    }

    fn run(
        store: Option<PendingKills>,
        legacy: bool,
        answers: Vec<Result<KillOutcome, TmuxRunError>>,
    ) -> (CloseKillResult, Vec<String>, usize) {
        let (queue, calls) = scripted(answers);
        let mut lines = Vec::new();
        let closing = CloseKill::begin_with(
            mark("tako-abc123"),
            store,
            legacy,
            Duration::ZERO,
            &mut |l| lines.push(l.to_string()),
        );
        let result = closing.settle(
            &mut || {
                *calls.borrow_mut() += 1;
                queue
                    .borrow_mut()
                    .pop_front()
                    .expect("差し込んだ答えより多く kill した")
            },
            &mut |l| lines.push(l.to_string()),
        );
        let n = *calls.borrow();
        (result, lines, n)
    }

    #[test]
    fn 成功と既に無いは1回で印を外す() {
        let (_d, s) = store();
        let (result, lines, calls) = run(Some(s.clone()), false, vec![Ok(KillOutcome::Killed)]);
        assert_eq!(result, CloseKillResult::Done(KillOutcome::Killed));
        assert_eq!(calls, 1);
        assert!(s.load().marks.is_empty(), "kill できたら印は残らない");
        assert_eq!(
            lines,
            vec!["セッション kill の結果: pane=7 session=tako-abc123 kill した".to_string()]
        );

        let (result, lines, _) = run(
            Some(s.clone()),
            false,
            vec![Ok(KillOutcome::AlreadyGone("can't find session".into()))],
        );
        assert!(matches!(
            result,
            CloseKillResult::Done(KillOutcome::AlreadyGone(_))
        ));
        assert!(s.load().marks.is_empty());
        assert!(lines[0].contains("既に無かった"), "{lines:?}");
    }

    /// 受け入れ条件 2: 失敗が理由つきで残り、1 回の再試行が走り、それでも残れば印が残る
    #[test]
    fn 打ち切りは記録して1回だけ再試行しそれでも残れば印を残す() {
        let (_d, s) = store();
        let (result, lines, calls) = run(
            Some(s.clone()),
            false,
            vec![
                Err(TmuxRunError::TimedOut(5)),
                Err(TmuxRunError::Spawn(
                    "No such file or directory (os error 2)".into(),
                )),
            ],
        );
        assert_eq!(calls, 2, "再試行は 1 回だけ");
        assert!(
            matches!(result, CloseKillResult::Left { marked: true, .. }),
            "{result:?}"
        );
        assert!(
            lines[0].contains("失敗（tmux が 5 秒応答しないので打ち切った）")
                && lines[0].contains("再試行する"),
            "{lines:?}"
        );
        assert!(
            lines[1].contains("も失敗（tmux を実行できない")
                && lines[1].contains("印を残した")
                && lines[1].contains("tako tmux kill tako-abc123"),
            "{lines:?}"
        );
        let marks = s.load().marks;
        assert_eq!(marks.len(), 1);
        assert_eq!(marks[0].session, "tako-abc123");
        assert_eq!(marks[0].socket, "tako-unit");
        assert!(
            marks[0]
                .reason
                .as_deref()
                .is_some_and(|r| r.contains("tmux を実行できない")),
            "{marks:?}"
        );
        assert_eq!(
            s.names_for("tako-unit"),
            HashSet::from(["tako-abc123".to_string()])
        );
        assert!(s.names_for("tako").is_empty(), "別のサーバーの印は数えない");
    }

    /// エッジ: 再試行までの間に器が自分で消えた（シェルの exit 等）= 再試行は「既に無い」で成功、印は外す
    #[test]
    fn 再試行の間に器が消えたら印を外す() {
        let (_d, s) = store();
        let (result, lines, calls) = run(
            Some(s.clone()),
            false,
            vec![
                Err(TmuxRunError::TimedOut(5)),
                Ok(KillOutcome::AlreadyGone(
                    "can't find session: tako-abc123".into(),
                )),
            ],
        );
        assert_eq!(calls, 2);
        assert!(
            matches!(
                result,
                CloseKillResult::Retried {
                    outcome: KillOutcome::AlreadyGone(_),
                    ..
                }
            ),
            "{result:?}"
        );
        assert!(s.load().marks.is_empty(), "消えた器の印は残さない");
        assert!(
            lines[1]
                .starts_with("セッション kill の再試行: pane=7 session=tako-abc123 既に無かった"),
            "{lines:?}"
        );
    }

    /// エッジ: GUI の終了で kill のスレッドが settle の前に止まった = 先に書いた印が残り、次の起動が拾える
    #[test]
    fn kill_の前に終わっても印は残る() {
        let (_d, s) = store();
        let mut lines = Vec::new();
        let _closing = CloseKill::begin_with(
            mark("tako-abc123"),
            Some(s.clone()),
            false,
            Duration::ZERO,
            &mut |l| lines.push(l.to_string()),
        );
        // settle を呼ばずにスレッドが終わった形
        assert_eq!(s.names_for("tako-unit").len(), 1);
        assert!(lines.is_empty());
    }

    /// A/B の旧腕: 印を書かず・結末を記録せず・再試行しない（修正前の形）
    #[test]
    fn 旧腕は記録も再試行も印もしない() {
        let (_d, s) = store();
        let (result, lines, calls) =
            run(Some(s.clone()), true, vec![Err(TmuxRunError::TimedOut(5))]);
        assert_eq!(result, CloseKillResult::Unobserved);
        assert_eq!(calls, 1);
        assert!(lines.is_empty(), "{lines:?}");
        assert!(s.load().marks.is_empty());
    }

    /// セカンダリ（置き場なし）: 記録と再試行はするが印は書かない
    #[test]
    fn 置き場が無ければ印なしで再試行まで() {
        let (result, lines, calls) = run(
            None,
            false,
            vec![
                Err(TmuxRunError::TimedOut(5)),
                Err(TmuxRunError::TimedOut(5)),
            ],
        );
        assert_eq!(calls, 2);
        assert!(
            matches!(result, CloseKillResult::Left { marked: false, .. }),
            "{result:?}"
        );
        assert!(lines[1].contains("印も残せない"), "{lines:?}");
    }

    #[test]
    fn tako_の器の名前でなければ印を書かない() {
        let (_d, s) = store();
        for bad in ["user", "tako-../x", "tako-a:0", "tako-a b", "tako-a/b"] {
            assert!(s.put(&mark(bad)).is_err(), "{bad}");
        }
        assert!(s.load().marks.is_empty());
    }

    fn row(name: &str, attached: bool) -> tako_core::tmux_cleanup::SessionRow {
        tako_core::tmux_cleanup::parse_session_row(&format!(
            "{name}\t{}\t0\t\t1",
            u8::from(attached)
        ))
        .expect("行を解ける")
    }

    /// 回収の後の印の片付け: kill した・無い・使用中へ戻った は外し、失敗と読めなかった回は残す
    #[test]
    fn 回収の後の印の片付け() {
        let (_d, s) = store();
        for name in [
            "tako-killed",
            "tako-failed",
            "tako-gone",
            "tako-protected",
            "tako-attached",
        ] {
            s.put(&mark(name)).unwrap();
        }
        // 別のサーバーの印は触らない
        s.put(&PendingKill::new("tako-other", "tako-elsewhere", 1, "x"))
            .unwrap();
        // 読めない印
        std::fs::write(s.dir().join("tako-broken.json"), "{").unwrap();

        // 一覧を読めなかった回は読めない印の掃除だけ
        let unreadable_only = reconcile(&s, "tako-unit", &HashSet::new(), &OrphanSweep::default());
        assert_eq!(unreadable_only.len(), 1, "{unreadable_only:?}");
        assert_eq!(s.load().marks.len(), 6, "読めなかった回は外さない");

        let sweep = OrphanSweep {
            killed: vec!["tako-killed".into()],
            failed: vec![("tako-failed".into(), TmuxRunError::TimedOut(5))],
            listed: Some(vec![
                row("tako-killed", false),
                row("tako-failed", false),
                row("tako-protected", false),
                row("tako-attached", true),
            ]),
        };
        let protected = HashSet::from(["tako-protected".to_string()]);
        let lines = reconcile(&s, "tako-unit", &protected, &sweep);
        assert_eq!(lines.len(), 5, "{lines:?}");
        let left: Vec<String> = s.load().marks.into_iter().map(|m| m.session).collect();
        assert_eq!(left, vec!["tako-elsewhere", "tako-failed"]);
        let failed = s
            .load()
            .marks
            .into_iter()
            .find(|m| m.session == "tako-failed")
            .unwrap();
        assert!(failed.reason.unwrap().contains("5 秒応答しない"));
    }
}
