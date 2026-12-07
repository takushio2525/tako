//! 表示中プレビューファイルのイベント駆動監視（Issue #233）。
//!
//! ファイル自身ではなく親ディレクトリを非再帰で監視する。エディタの原子的保存
//! （一時ファイルを rename で置換）後も監視が失われず、削除後の再作成も検知できる。
//!
//! #3016: 監視を張れない dir（親が消えた一時 dir・畳んだ worktree の中のファイルを開いたまま）は
//! **その dir だけ外して残りを監視する**。修正前は 1 つの失敗でその回に足した dir を全部外して
//! `Err` を返し、消えた dir が毎回「まだ監視していない dir」に入るので、以後の同期がすべて同じ所で
//! 失敗して全プレビューのライブリロードが黙って止まっていた。張れなかった dir は理由の種類と一緒に
//! 覚え、無かった親が戻ったときだけ次の同期で付け直す（[`PreviewWatchFailure::retry_on_sync`]）。

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use futures::channel::mpsc::{unbounded, UnboundedReceiver};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use tako_core::{PreviewWatchFailure, PreviewWatchStatus};

pub const RELOAD_DEBOUNCE: std::time::Duration = std::time::Duration::from_millis(300);

/// #3016 の A/B の env（`1` = 修正前と同じく、1 つの dir の失敗で同期全体を失敗にする = 全か無か）
pub(crate) const ISSUE3016_LEGACY_ENV: &str = "TAKO_3016_LEGACY";

/// #3016 の A/B が立っているか（**門はここ 1 か所**。呼ばれるたびに読む）
pub(crate) fn issue3016_legacy() -> bool {
    matches!(
        std::env::var(ISSUE3016_LEGACY_ENV).ok().as_deref(),
        Some("1" | "true" | "on")
    )
}

/// 1 回の同期の結果（#3016）。**パスは持たない**（persist.log へ書く材料だけ）
#[derive(Debug, Default, PartialEq, Eq)]
pub struct SyncOutcome {
    /// この同期で新たに張れなかった dir の理由の種類
    pub failed: Vec<PreviewWatchFailure>,
    /// この同期で付け直した dir の数（前に張れなかったもの）
    pub reattached: usize,
    /// A/B の旧経路（全か無か）の同期が失敗した
    pub legacy_failed: bool,
}

impl SyncOutcome {
    /// persist.log の `分類=` に書く文字列（書くことが無ければ `None`）。
    /// 新しく張れなかった dir があった回だけ、理由の種類ごとの件数を添える（パスは書かない）。
    /// A/B の旧経路は修正前と同じ字面（`watcher_sync` だけ）
    pub fn log_class(&self) -> Option<String> {
        if self.legacy_failed {
            return Some("watcher_sync".to_string());
        }
        if self.failed.is_empty() {
            return None;
        }
        let mut counts: BTreeMap<PreviewWatchFailure, usize> = BTreeMap::new();
        for failure in &self.failed {
            *counts.entry(*failure).or_default() += 1;
        }
        let reasons: Vec<String> = counts
            .iter()
            .map(|(failure, n)| format!("{}:{n}", failure.tag()))
            .collect();
        Some(format!("watcher_sync 理由={}", reasons.join(",")))
    }
}

/// OS の監視 API が断った理由の種類（#3016）。親が無いことは notify の種類に依らず
/// 実体で決める（Windows の notify は無い dir を `Generic` で断る）
fn classify(error: &notify::Error, dir: &Path) -> PreviewWatchFailure {
    if !dir.is_dir() {
        return PreviewWatchFailure::PathNotFound;
    }
    match &error.kind {
        notify::ErrorKind::PathNotFound => PreviewWatchFailure::PathNotFound,
        notify::ErrorKind::MaxFilesWatch => PreviewWatchFailure::LimitReached,
        notify::ErrorKind::Io(io) => match io.kind() {
            std::io::ErrorKind::NotFound => PreviewWatchFailure::PathNotFound,
            std::io::ErrorKind::PermissionDenied => PreviewWatchFailure::PermissionDenied,
            _ => PreviewWatchFailure::Other,
        },
        _ => PreviewWatchFailure::Other,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreviewWatchSignal {
    Paths(Vec<PathBuf>),
    Rescan,
}

pub struct PreviewFileWatcher {
    watcher: RecommendedWatcher,
    watched_dirs: HashSet<PathBuf>,
    /// 張れなかった dir と理由（#3016）。表示中のあいだだけ覚え、表示から外れたら忘れる
    /// （閉じて開き直せば必ず試し直す）
    failed_dirs: HashMap<PathBuf, PreviewWatchFailure>,
    /// 最後の同期で求められた表示中ファイル（状態の報告用。#3016）
    desired: HashSet<PathBuf>,
    targets: Arc<RwLock<HashSet<PathBuf>>>,
}

impl PreviewFileWatcher {
    pub fn new() -> notify::Result<(Self, UnboundedReceiver<PreviewWatchSignal>)> {
        let (tx, rx) = unbounded();
        let targets = Arc::new(RwLock::new(HashSet::new()));
        let callback_targets = Arc::clone(&targets);
        let watcher = notify::recommended_watcher(move |result: notify::Result<Event>| {
            let signal = match result {
                Ok(event) => signal_for_event(&event, &read_targets(&callback_targets)),
                // 監視バックエンドがイベント欠落を報告した場合と同様に、表示中だけを
                // 1 回再確認する。エラー内容やファイルパスは診断ログへ出さない。
                Err(_) => Some(PreviewWatchSignal::Rescan),
            };
            if let Some(signal) = signal {
                let _ = tx.unbounded_send(signal);
            }
        })?;
        Ok((
            Self {
                watcher,
                watched_dirs: HashSet::new(),
                failed_dirs: HashMap::new(),
                desired: HashSet::new(),
                targets,
            },
            rx,
        ))
    }

    /// 表示中かつ対応形式のファイルだけへ監視対象を同期する。
    ///
    /// #3016: 張れない dir はその dir だけ外し、残りは監視する。張れなかった dir は理由と
    /// 一緒に覚え、[`PreviewWatchFailure::retry_on_sync`] が許すとき（無かった親が戻った）だけ
    /// 試し直す。まだ無い親は OS の監視 API を叩かずに外す（FSEvents はパスを 1 つ足すたびに
    /// ストリームを止めて作り直すので、無駄な試行は他の dir のイベントの取りこぼしにもなる）
    pub fn sync_paths<I>(&mut self, paths: I) -> SyncOutcome
    where
        I: IntoIterator<Item = PathBuf>,
    {
        let desired_targets: HashSet<PathBuf> = paths.into_iter().collect();
        let desired_dirs: HashSet<PathBuf> = desired_targets
            .iter()
            .filter_map(|path| path.parent().map(Path::to_path_buf))
            .collect();
        self.desired = desired_targets.clone();
        if issue3016_legacy() {
            return self.sync_all_or_nothing(desired_targets, desired_dirs);
        }

        // 表示から外れた dir の失敗は忘れる（開き直せば必ず試し直す）
        self.failed_dirs.retain(|dir, _| desired_dirs.contains(dir));
        let mut outcome = SyncOutcome::default();
        let pending: Vec<PathBuf> = desired_dirs
            .difference(&self.watched_dirs)
            .cloned()
            .collect();
        for dir in pending {
            let exists = dir.is_dir();
            // 覚えた dir は、無かった親が戻ったときだけ試し直す（それ以外は開き直すまで触らない）
            if self
                .failed_dirs
                .get(&dir)
                .is_some_and(|failure| !failure.retry_on_sync(exists))
            {
                continue;
            }
            let attempt = if exists {
                self.watcher
                    .watch(&dir, RecursiveMode::NonRecursive)
                    .map_err(|error| classify(&error, &dir))
            } else {
                Err(PreviewWatchFailure::PathNotFound)
            };
            match attempt {
                Ok(()) => {
                    if self.failed_dirs.remove(&dir).is_some() {
                        outcome.reattached += 1;
                    }
                    self.watched_dirs.insert(dir);
                }
                Err(failure) => {
                    self.failed_dirs.insert(dir, failure);
                    outcome.failed.push(failure);
                }
            }
        }
        let stale: Vec<PathBuf> = self
            .watched_dirs
            .difference(&desired_dirs)
            .cloned()
            .collect();
        for dir in stale {
            // OS 側ですでに消えたディレクトリ等は、登録集合から外すことを優先する。
            let _ = self.watcher.unwatch(&dir);
            self.watched_dirs.remove(&dir);
        }
        *write_targets(&self.targets) = desired_targets;
        outcome
    }

    /// #3016 の A/B（`TAKO_3016_LEGACY=1`）: 修正前の全か無かの同期。1 つの dir の失敗で
    /// この回に足した dir を全部外し、監視集合も対象も更新しない
    fn sync_all_or_nothing(
        &mut self,
        desired_targets: HashSet<PathBuf>,
        desired_dirs: HashSet<PathBuf>,
    ) -> SyncOutcome {
        let mut added: Vec<PathBuf> = Vec::new();
        for dir in desired_dirs.difference(&self.watched_dirs) {
            if let Err(error) = self.watcher.watch(dir, RecursiveMode::NonRecursive) {
                for added_dir in added {
                    let _ = self.watcher.unwatch(&added_dir);
                }
                self.failed_dirs = HashMap::from([(dir.clone(), classify(&error, dir))]);
                return SyncOutcome {
                    legacy_failed: true,
                    ..SyncOutcome::default()
                };
            }
            added.push(dir.to_path_buf());
        }
        for dir in self.watched_dirs.difference(&desired_dirs) {
            let _ = self.watcher.unwatch(dir);
        }
        self.watched_dirs = desired_dirs;
        self.failed_dirs.clear();
        *write_targets(&self.targets) = desired_targets;
        SyncOutcome::default()
    }

    /// 監視の状態（#3016。`tako preview-reload` の応答の `watched` / `unwatched`）。
    /// A/B の旧経路で巻き戻した dir（自分は失敗していない）の理由は `other`
    pub fn status(&self) -> PreviewWatchStatus {
        let mut status = PreviewWatchStatus::default();
        for path in &self.desired {
            let dir = path.parent();
            if dir.is_some_and(|dir| self.watched_dirs.contains(dir)) {
                status.watched += 1;
                continue;
            }
            let reason = dir
                .and_then(|dir| self.failed_dirs.get(dir))
                .copied()
                .unwrap_or(PreviewWatchFailure::Other);
            status.unwatched.push((path.clone(), reason));
        }
        status.unwatched.sort();
        status
    }
}

fn read_targets(
    targets: &Arc<RwLock<HashSet<PathBuf>>>,
) -> std::sync::RwLockReadGuard<'_, HashSet<PathBuf>> {
    targets.read().unwrap_or_else(|error| error.into_inner())
}

fn write_targets(
    targets: &Arc<RwLock<HashSet<PathBuf>>>,
) -> std::sync::RwLockWriteGuard<'_, HashSet<PathBuf>> {
    targets.write().unwrap_or_else(|error| error.into_inner())
}

fn signal_for_event(event: &Event, targets: &HashSet<PathBuf>) -> Option<PreviewWatchSignal> {
    if event.need_rescan() {
        return Some(PreviewWatchSignal::Rescan);
    }
    // 内容変更を伴わないイベントでは再ロードしない。
    // Access（読み取り / open / close）と Modify(Metadata(_))（権限・xattr・mtime
    // のみの変更。macOS FSEvents は Spotlight インデックス更新でこれを送る）を除外する。
    match event.kind {
        EventKind::Access(_) => return None,
        EventKind::Modify(notify::event::ModifyKind::Metadata(_)) => return None,
        _ => {}
    }
    let mut paths: Vec<PathBuf> = event
        .paths
        .iter()
        .filter(|path| targets.contains(*path))
        .cloned()
        .collect();
    paths.sort();
    paths.dedup();
    (!paths.is_empty()).then_some(PreviewWatchSignal::Paths(paths))
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::event::{AccessKind, ModifyKind};

    #[test]
    fn 対象ファイルの変更だけを通知する() {
        let target = PathBuf::from("/tmp/preview.md");
        let targets = HashSet::from([target.clone()]);
        let changed = Event::new(EventKind::Modify(ModifyKind::Data(
            notify::event::DataChange::Any,
        )))
        .add_path(target.clone())
        .add_path(PathBuf::from("/tmp/sibling.md"));
        assert_eq!(
            signal_for_event(&changed, &targets),
            Some(PreviewWatchSignal::Paths(vec![target]))
        );

        let access = Event::new(EventKind::Access(AccessKind::Read))
            .add_path(PathBuf::from("/tmp/preview.md"));
        assert_eq!(signal_for_event(&access, &targets), None);

        let metadata = Event::new(EventKind::Modify(ModifyKind::Metadata(
            notify::event::MetadataKind::Any,
        )))
        .add_path(PathBuf::from("/tmp/preview.md"));
        assert_eq!(signal_for_event(&metadata, &targets), None);
    }

    /// 比較に使う実体のパス（FSEvents は `/private/var/…` の形で知らせるので、
    /// `$TMPDIR` の `/var/…` のままだと対象と突き合わない）。直呼びはここ 1 か所
    /// （番犬 `platform_parity` の件数）
    fn canonical(dir: &Path) -> PathBuf {
        dir.canonicalize().unwrap()
    }

    /// FSEvents ストリームの起動は watch 登録と非同期。登録直後のテスト書き込みが
    /// ストリーム開始より先行しないよう、OS 結合テストだけ少し待つ
    fn settle() {
        std::thread::sleep(std::time::Duration::from_millis(200));
    }

    /// `path` を書き換え、その変更の通知が 3 秒以内に届いたか
    fn change_is_notified(rx: &mut UnboundedReceiver<PreviewWatchSignal>, path: &Path) -> bool {
        std::fs::write(path, format!("# {:?}\n", std::time::SystemTime::now())).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while std::time::Instant::now() < deadline {
            if let Ok(signal) = rx.try_recv() {
                if matches!(signal, PreviewWatchSignal::Paths(paths) if paths.iter().any(|p| p == path))
                {
                    return true;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        false
    }

    #[test]
    fn os監視で実ファイル変更を受信する() {
        let scratch = tako_core::test_residue::ScratchDir::new("preview-watch");
        let path = canonical(&scratch).join("preview.md");
        std::fs::write(&path, "# before\n").unwrap();

        let (mut watcher, mut rx) = PreviewFileWatcher::new().unwrap();
        assert_eq!(watcher.sync_paths([path.clone()]), SyncOutcome::default());
        settle();
        assert!(
            change_is_notified(&mut rx, &path),
            "OS ネイティブ監視が 3 秒以内に変更を通知する"
        );
    }

    /// #3016 のテストの置き場: `root` の下の `<dir>/<name>`（`dir` は作らない）
    fn preview_in(root: &Path, dir: &str, name: &str) -> PathBuf {
        root.join(dir).join(name)
    }

    /// 親 dir を作ってファイルを置く
    fn place(path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "# before\n").unwrap();
    }

    /// #3016: 親 dir が消えたプレビューが 1 枚あっても、親の残る 2 枚は監視される。
    /// 消えた親の 1 枚だけが外れ、親を作り直すと次の同期で付け直す
    /// （`TAKO_3016_LEGACY=1` = 修正前の全か無かでは 1 つ目の assert で落ちる）
    #[test]
    fn 消えた親の1枚があっても残りのプレビューは監視される() {
        let scratch = tako_core::test_residue::ScratchDir::new("preview-watch-3016");
        let root = canonical(&scratch);
        let one = preview_in(&root, "a", "one.md");
        let two = preview_in(&root, "b", "two.md");
        let gone = preview_in(&root, "gone", "three.md");
        place(&one);
        place(&two);
        place(&gone);
        // 開いた後に親ごと消えた形（消した一時 dir・畳んだ worktree）
        std::fs::remove_dir_all(gone.parent().unwrap()).unwrap();

        let (mut watcher, mut rx) = PreviewFileWatcher::new().unwrap();
        let all = [one.clone(), two.clone(), gone.clone()];
        let outcome = watcher.sync_paths(all.clone());
        settle();
        assert!(
            change_is_notified(&mut rx, &one),
            "親の残るプレビュー 1 枚目の変更が届く"
        );
        assert!(
            change_is_notified(&mut rx, &two),
            "親の残るプレビュー 2 枚目の変更が届く"
        );
        assert_eq!(
            outcome.failed,
            vec![PreviewWatchFailure::PathNotFound],
            "消えた親の 1 つだけが張れなかった"
        );
        assert_eq!(
            watcher.status(),
            PreviewWatchStatus {
                watched: 2,
                unwatched: vec![(gone.clone(), PreviewWatchFailure::PathNotFound)],
            },
            "外れたのは消えた親の 1 枚だけ"
        );

        // 親が無いままの同期は試し直さない = 同じ失敗を persist.log へ積まない
        let again = watcher.sync_paths(all.clone());
        assert_eq!(again, SyncOutcome::default());
        assert_eq!(again.log_class(), None);

        // 親が戻ったら次の同期で付け直す
        place(&gone);
        let back = watcher.sync_paths(all.clone());
        assert_eq!(
            back,
            SyncOutcome {
                reattached: 1,
                ..SyncOutcome::default()
            }
        );
        assert_eq!(
            watcher.status(),
            PreviewWatchStatus {
                watched: 3,
                unwatched: Vec::new(),
            }
        );
        settle();
        assert!(
            change_is_notified(&mut rx, &gone),
            "付け直した親のプレビューの変更が届く"
        );
        assert!(
            change_is_notified(&mut rx, &one),
            "付け直した後も前からの監視は効く"
        );
    }

    /// #3016 の境界: 親が全部消えていても落ちず、戻った親から付け直す。
    /// 閉じたプレビューの失敗は忘れる（開き直せば試し直す）
    #[test]
    fn 親が全部消えていても落ちず戻った親から付け直す() {
        let scratch = tako_core::test_residue::ScratchDir::new("preview-watch-3016-all");
        let root = canonical(&scratch);
        let one = preview_in(&root, "a", "one.md");
        let two = preview_in(&root, "b", "two.md");

        let (mut watcher, mut rx) = PreviewFileWatcher::new().unwrap();
        let outcome = watcher.sync_paths([one.clone(), two.clone()]);
        assert_eq!(outcome.failed.len(), 2);
        assert_eq!(
            outcome.log_class().as_deref(),
            Some("watcher_sync 理由=path_not_found:2")
        );
        assert_eq!(watcher.status().watched, 0);
        assert_eq!(watcher.status().unwatched.len(), 2);

        place(&one);
        let back = watcher.sync_paths([one.clone(), two.clone()]);
        assert_eq!(back.reattached, 1);
        assert!(back.failed.is_empty(), "まだ無い親は試さない: {back:?}");
        settle();
        assert!(change_is_notified(&mut rx, &one));

        // 閉じたプレビュー（two）の失敗は忘れ、開き直すと試し直して改めて知らせる
        assert_eq!(watcher.sync_paths([one.clone()]), SyncOutcome::default());
        assert!(watcher.failed_dirs.is_empty());
        let reopened = watcher.sync_paths([one.clone(), two.clone()]);
        assert_eq!(reopened.failed, vec![PreviewWatchFailure::PathNotFound]);
    }

    /// #3016 の境界: 監視中の dir が後から消えても、別の dir を足す同期は失敗せず、
    /// 残りの監視は効き続ける（FSEvents はストリームを作り直すときに消えたパスも持つ）。
    /// macOS だけ: Windows は監視のハンドルが dir を開いたままなので、消す側の挙動が OS の版で変わる
    #[cfg(target_os = "macos")]
    #[test]
    fn 監視中のdirが後から消えても残りの監視は効く() {
        let scratch = tako_core::test_residue::ScratchDir::new("preview-watch-3016-late");
        let root = canonical(&scratch);
        let one = preview_in(&root, "a", "one.md");
        let doomed = preview_in(&root, "b", "two.md");
        let later = preview_in(&root, "c", "three.md");
        place(&one);
        place(&doomed);
        place(&later);

        let (mut watcher, mut rx) = PreviewFileWatcher::new().unwrap();
        assert_eq!(
            watcher.sync_paths([one.clone(), doomed.clone()]),
            SyncOutcome::default()
        );
        std::fs::remove_dir_all(doomed.parent().unwrap()).unwrap();
        assert_eq!(
            watcher.sync_paths([one.clone(), doomed.clone(), later.clone()]),
            SyncOutcome::default(),
            "監視中に消えた dir は張り直さないので、足した dir の同期を巻き込まない"
        );
        settle();
        assert!(change_is_notified(&mut rx, &one));
        assert!(change_is_notified(&mut rx, &later));
    }

    /// #3016 の境界: 同じ dir のプレビュー 2 枚は一緒に外れ、親が戻ると一緒に戻る
    #[test]
    fn 同じdirの2枚は一緒に外れ一緒に戻る() {
        let scratch = tako_core::test_residue::ScratchDir::new("preview-watch-3016-pair");
        let root = canonical(&scratch);
        let first = preview_in(&root, "gone", "first.md");
        let second = preview_in(&root, "gone", "second.md");

        let (mut watcher, _rx) = PreviewFileWatcher::new().unwrap();
        let outcome = watcher.sync_paths([first.clone(), second.clone()]);
        assert_eq!(
            outcome.failed,
            vec![PreviewWatchFailure::PathNotFound],
            "dir 1 つぶんの失敗"
        );
        assert_eq!(
            watcher.status().unwatched,
            vec![
                (first.clone(), PreviewWatchFailure::PathNotFound),
                (second.clone(), PreviewWatchFailure::PathNotFound),
            ]
        );
        place(&first);
        assert_eq!(
            watcher
                .sync_paths([first.clone(), second.clone()])
                .reattached,
            1
        );
        assert_eq!(watcher.status().watched, 2);
    }

    /// #3016: persist.log へ書く字面は理由の種類と件数だけ（パスを含まない）
    #[test]
    fn 同期の記録は理由の種類と件数だけでパスを含まない() {
        let outcome = SyncOutcome {
            failed: vec![
                PreviewWatchFailure::Other,
                PreviewWatchFailure::PathNotFound,
                PreviewWatchFailure::PathNotFound,
            ],
            reattached: 0,
            legacy_failed: false,
        };
        assert_eq!(
            outcome.log_class().as_deref(),
            Some("watcher_sync 理由=path_not_found:2,other:1")
        );
        assert_eq!(SyncOutcome::default().log_class(), None);
        // 付け直しだけの回は失敗ではないので書かない
        let reattached = SyncOutcome {
            reattached: 1,
            ..SyncOutcome::default()
        };
        assert_eq!(reattached.log_class(), None);
        // A/B の旧経路は修正前と同じ字面
        let legacy = SyncOutcome {
            legacy_failed: true,
            ..SyncOutcome::default()
        };
        assert_eq!(legacy.log_class().as_deref(), Some("watcher_sync"));
    }
}
