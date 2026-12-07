//! 「読めなければ既定値へ落とす」データファイルを既定の置き場から読む口（#1824）
//!
//! `recent.json` / `remote/shortcuts.json` の読み手は tako-core にあり、壊れた中身は
//! `migration::quarantine_unreadable` で退避する（文字として読めない中身はバイトのまま
//! `migration::quarantine_raw` へ。#2231）が、診断ログ（persist.log）へは書けない。
//! 以前は 1 回目の破損でも何も残らず、「いつ壊れていたか」を後から追えなかった。
//! ここが core の読み手から理由（[`LoadIssue`]）を受け取り、**移行の記録と同じ形の 1 行**
//! （`移行できず: <種別> <パス>（理由・退避先・発生源 load）`）で残す。run-configs.json の
//! 読み手（`run_configs::load_from`）も同じ口で記録する（#2238）。
//!
//! 記録は**壊れた中身ごとに 1 回**（settings.json / ui.json と同じ規則。#1819）:
//!
//! - 退避が今回新しく写した = この中身を初めて見た → 書く
//! - 同じ中身の退避が既にあった（起動時の移行か前の読み込みが写して記録した）→ 書かない。
//!   CLI は呼ぶたびに別プロセスなので、プロセス内の重複除けだけでは毎回 1 行増える
//! - 読めなかった（権限・UTF-8 でない）中身をバイトのまま移した → 移した回ごとに書く
//!   （元は表から外れるので、同じ中身を読み直すことはない。#2231）
//! - 退避できなかった・移せなかった → プロセス内で同じ中身 / 理由につき 1 回
//! - 読めた（直った）→ 忘れる（同じ中身でまた壊れたら、それも記録する）
//!
//! **ファイルの中身は載せない**（AGENTS.md の絶対ルール）。載るのはパスと serde の理由
//! （行・列と期待した型）と退避先だけ。
//!
//! **書く口もここに置く**（#3046）。core は `config_io`（tako-control）を呼べないので、以前は core の
//! `RecentList::save` / `ShortcutsFile::save_to` が本体へ直に `std::fs::write` していた（fsync も錠もなく、
//! GUI と remote daemon の書き込みが重なると片方の変更が黙って消えた）。いまは読んで変えて書く口
//! （[`mutate_recent`] / [`try_mutate_remote_shortcuts`]）が錠の内側で読み、共通の書き手
//! `config_io::write_data_file` で書く。番犬 `crates/tako-control/tests/issue3046_data_file_writer_watchdog.rs`

use std::path::Path;

use tako_core::load_issue::LoadIssue;
use tako_core::migration::SchemaId;
use tako_core::recent::RecentList;
use tako_core::remote_shortcuts::ShortcutsFile;

use crate::config_io::{DataFileWrite, LegacyShape};
use crate::settings::UnreadableSeen;

/// 記録の発生源（移行の記録の `runtime` / `setup` / `cli` と並ぶ）
const ORIGIN: &str = "load";

static RECENT_SEEN: UnreadableSeen = UnreadableSeen::new();
static SHORTCUTS_SEEN: UnreadableSeen = UnreadableSeen::new();

/// #1824 の A/B。`TAKO_1824_LEGACY=1` で修正前の挙動（読み手の破損を記録しない・
/// 復元に使えない layout.json を `layout.json.corrupt` へ rename して前回分を上書きする）
pub fn legacy() -> bool {
    std::env::var_os("TAKO_1824_LEGACY").is_some()
}

/// 最近使った場所（`<data_dir>/recent.json`）を読む。壊れていれば既定値（空）で、
/// 中身は core が退避し、ここが persist.log へ 1 行残す
pub fn load_recent() -> RecentList {
    let Some(path) = tako_core::recent::recent_path() else {
        return RecentList::default();
    };
    let (list, issue) = RecentList::load_from_checked(&path);
    report(SchemaId::Recent, &path, issue.as_ref(), &RECENT_SEEN);
    list
}

/// ファイル・フォルダの移動（#1842）に合わせて、最近使った場所のうち移したもの（と
/// その配下）を移した後のパスへ付け替える。`moved` は `file_move::moved_path` を渡す。
/// 付け替えた件数を返す
pub fn follow_recent_move(moved: impl FnMut(&Path) -> Option<std::path::PathBuf>) -> usize {
    let Some(path) = tako_core::recent::recent_path() else {
        return 0;
    };
    follow_recent_move_at(&path, moved)
}

/// [`follow_recent_move`] の本体（置き場を受ける = テストは一時 dir の中だけで回す）。
///
/// **1 件も付け替えなければ書かない**（触っていない一覧を書き直さない。読めなかった一覧は
/// 空として返ってくるので、ここで書くと空で上書きしてしまう = #916 の退避より後に消える）
pub fn follow_recent_move_at(
    path: &Path,
    moved: impl FnMut(&Path) -> Option<std::path::PathBuf>,
) -> usize {
    let w = DataFileWrite::from_env();
    let changed = try_mutate_recent_at_with(path, &w, |list| match list.retarget(moved) {
        0 => Err(0),
        count => Ok(count),
    });
    match changed {
        Ok(Ok(count)) | Ok(Err(count)) => count,
        // 書けなかった（付け替えは数えた件数のまま返す = 修正前も書き出しの失敗を黙っていた）
        Err((count, _)) => count,
    }
}

/// 最近使った場所を錠の内側で読み・変え・書く（#3046）。閉包の値によらず書き戻す。
/// 読みは [`load_recent`] と同じ（壊れていれば退避して空から・persist.log へ 1 行）。
/// 置き場が決まらなければ何も書かずに閉包の値だけ返す（修正前の `RecentList::save` と同じく黙る）
pub fn mutate_recent<R>(f: impl FnOnce(&mut RecentList) -> R) -> std::io::Result<R> {
    let Some(path) = tako_core::recent::recent_path() else {
        return Ok(f(&mut RecentList::default()));
    };
    let w = DataFileWrite::from_env();
    match try_mutate_recent_at_with(&path, &w, |list| Ok::<R, std::convert::Infallible>(f(list))) {
        Ok(r) => Ok(r.unwrap_or_else(|never| match never {})),
        Err((_, e)) => Err(e),
    }
}

/// 最近使った場所の read-modify-write の本体（置き場と書き方を受ける = テストは A/B の腕と窓の注入を渡す）。
/// 閉包が `Err` を返したら書かない。書き出しの断りは閉包の値と一緒に返す（付け替えの件数を失わない）
pub fn try_mutate_recent_at_with<R, E>(
    path: &Path,
    w: &DataFileWrite<'_>,
    f: impl FnOnce(&mut RecentList) -> Result<R, E>,
) -> Result<Result<R, E>, (R, std::io::Error)> {
    let _lock = crate::config_io::lock_data_file(path, w);
    let (mut list, issue) = RecentList::load_from_checked(path);
    report(SchemaId::Recent, path, issue.as_ref(), &RECENT_SEEN);
    match f(&mut list) {
        Ok(r) => match write_json(path, &list, w) {
            Ok(()) => Ok(Ok(r)),
            Err(e) => Err((r, e)),
        },
        Err(e) => Ok(Err(e)),
    }
}

/// 最近使った場所を丸ごと書き出す（検証の置き場へ書く口。錠は取らない）
pub fn save_recent_to(path: &Path, list: &RecentList) -> std::io::Result<()> {
    write_json(path, list, &DataFileWrite::from_env())
}

/// リモート閲覧のショートカット（`<data_dir>/remote/shortcuts.json`）を読む。
/// 壊れていれば登録分なし（既定のショートカットだけ）で、記録は [`load_recent`] と同じ
pub fn load_remote_shortcuts() -> ShortcutsFile {
    let Some(path) = tako_core::remote_shortcuts::shortcuts_path() else {
        return ShortcutsFile::default();
    };
    load_remote_shortcuts_at(&path)
}

/// [`load_remote_shortcuts`] の置き場を受ける本体
fn load_remote_shortcuts_at(path: &Path) -> ShortcutsFile {
    let (file, issue) = ShortcutsFile::load_from_checked(path);
    report(
        SchemaId::RemoteShortcuts,
        path,
        issue.as_ref(),
        &SHORTCUTS_SEEN,
    );
    file
}

/// リモート閲覧のショートカットを錠の内側で読み・変え・書く（#3046）。閉包が `Err` を返したら書かない。
///
/// GUI（MCP / CLI の dispatch）と remote daemon（PWA の `/api/files/shortcuts`）の 2 プロセスが書くので、
/// プロセス間の錠（[`crate::config_io::lock_data_file`]）の内側で読む。#3046 より前は錠なしで本体へ直に
/// 書いていた（片方の追加・削除が黙って消え、書きかけの中身が見える窓があった）。
/// 外側の `Err` は書き出しの断り（文は OS のエラー文）、内側は閉包の値
pub fn try_mutate_remote_shortcuts<R, E>(
    f: impl FnOnce(&mut ShortcutsFile) -> Result<R, E>,
) -> std::io::Result<Result<R, E>> {
    let Some(path) = tako_core::remote_shortcuts::shortcuts_path() else {
        // 修正前と同じ順: 既定値に当てて断りがあればそれを、無ければ置き場の断り
        return match f(&mut ShortcutsFile::default()) {
            Err(e) => Ok(Err(e)),
            Ok(_) => Err(std::io::Error::other("data dir を解決できない")),
        };
    };
    try_mutate_remote_shortcuts_at_with(&path, &DataFileWrite::from_env(), f)
}

/// [`try_mutate_remote_shortcuts`] の置き場と書き方を受ける本体（テストが A/B の腕と窓の注入を渡す口）
pub fn try_mutate_remote_shortcuts_at_with<R, E>(
    path: &Path,
    w: &DataFileWrite<'_>,
    f: impl FnOnce(&mut ShortcutsFile) -> Result<R, E>,
) -> std::io::Result<Result<R, E>> {
    let _lock = crate::config_io::lock_data_file(path, w);
    let mut file = load_remote_shortcuts_at(path);
    let result = f(&mut file);
    if result.is_ok() {
        write_remote_shortcuts(path, &file, w)?;
    }
    Ok(result)
}

/// ショートカットを丸ごと書き出す（検証の置き場へ書く口。錠は取らない）。
/// 親ディレクトリとファイルは本人だけにする（`remote/` と同じ基準。unix は 0700 / 0600、Windows は
/// 継承を切った本人 + SYSTEM の DACL = 境界 `platform::private_file`・#2581）
pub fn save_remote_shortcuts_to(path: &Path, file: &ShortcutsFile) -> std::io::Result<()> {
    write_remote_shortcuts(path, file, &DataFileWrite::from_env())
}

/// ショートカットの書き出しの本体（置き場を本人だけにしてから共通の書き手で書き、本体も本人だけにする）
fn write_remote_shortcuts(
    path: &Path,
    file: &ShortcutsFile,
    w: &DataFileWrite<'_>,
) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
        let _ = tako_core::platform::private_file::restrict_dir(parent);
    }
    write_json(path, file, w)?;
    let _ = tako_core::platform::private_file::restrict(path);
    Ok(())
}

/// recent.json / remote/shortcuts.json を共通の書き手（[`crate::config_io::write_data_file`]）で丸ごと書く。
/// #3046 より前は本体へ直に `std::fs::write`（切り詰めてから書く・fsync なし）だった = A/B の旧アームの形
fn write_json<T: serde::Serialize>(
    path: &Path,
    value: &T,
    w: &DataFileWrite<'_>,
) -> std::io::Result<()> {
    let json = serde_json::to_string_pretty(value).map_err(std::io::Error::other)?;
    crate::config_io::write_data_file(path, &json, LegacyShape::Direct, w)
        .map_err(crate::config_io::WriteError::into_os_io_error)
}

/// 落とした理由を persist.log へ。書いた 1 行を返す（テストが配線ごと確かめる口）。
/// run-configs.json の読み手（`run_configs::load_from`）もここで記録する（#2238。あちらは
/// 値を診断ログへ出さない番犬の範囲なので、ログの呼び出しを自分で持たない）
pub(crate) fn report(
    id: SchemaId,
    path: &Path,
    issue: Option<&LoadIssue>,
    seen: &UnreadableSeen,
) -> Option<String> {
    let line = report_line(id, path, issue, seen)?;
    crate::diag::persist_log(&line);
    Some(line)
}

/// [`report`] の判断の本体（書かずに 1 行だけ組む）
fn report_line(
    id: SchemaId,
    path: &Path,
    issue: Option<&LoadIssue>,
    seen: &UnreadableSeen,
) -> Option<String> {
    let Some(issue) = issue else {
        seen.forget(path);
        return None;
    };
    if legacy() {
        return None;
    }
    match issue {
        LoadIssue::Unparsable { reason, quarantine } => {
            if quarantine.as_ref().is_some_and(|q| !q.copied) {
                return None;
            }
            let body = std::fs::read(path).unwrap_or_default();
            let key = format!("{reason}\n{}", tako_core::fnv::fnv1a64(&body));
            if !seen.first_sighting(path, &key) {
                return None;
            }
            Some(crate::migrations::unreadable_line(
                id,
                path,
                reason,
                quarantine.as_ref().map(|q| q.path.as_path()),
                quarantine.as_ref().is_some_and(|q| q.evicted),
                "退避できず",
                ORIGIN,
            ))
        }
        // バイトのまま移した（#2231）。移した回ごとに 1 行（元は表から外れているので、
        // 中身で重複を除く必要が無い。同じバイト列の退避が既にあった回は書かない）
        LoadIssue::ReadFailed {
            reason,
            quarantine: Some(q),
        } => q.copied.then(|| {
            crate::migrations::unreadable_line(
                id,
                path,
                reason,
                Some(&q.path),
                q.evicted,
                "退避できず",
                ORIGIN,
            )
        }),
        LoadIssue::ReadFailed {
            reason,
            quarantine: None,
        } => seen
            .first_sighting(path, reason)
            .then(|| crate::migrations::aborted_line(id, path, reason, ORIGIN)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 一時 dir（テストごとに別。**本番の data dir に触れない**）
    fn tmp(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("tako-1824-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("作れる");
        assert!(dir.starts_with(std::env::temp_dir()), "一時 dir の中だけ");
        dir
    }

    /// 1 回目の破損で「移行できず」と同じ形の 1 行が組まれ、同じ中身の読み直しでは組まれない
    #[test]
    fn 壊れた中身ごとに一度だけ記録する() {
        let dir = tmp("once");
        let path = dir.join("recent.json");
        let seen = UnreadableSeen::new();
        std::fs::write(&path, "[こわれた").expect("書ける");
        let (_, issue) = RecentList::load_from_checked(&path);
        let line =
            report_line(SchemaId::Recent, &path, issue.as_ref(), &seen).expect("1 回目は記録する");
        assert!(
            line.starts_with(&format!("移行できず: recent {}（", path.display())),
            "移行の記録と同じ形: {line}"
        );
        assert!(
            line.contains("recent.json.unreadable.bak・発生源 load）"),
            "{line}"
        );
        assert!(!line.contains("こわれた"), "中身を載せない: {line}");

        // 同じ中身をもう一度読む = 退避は写さない = 記録しない
        let (_, again) = RecentList::load_from_checked(&path);
        assert_eq!(
            report_line(SchemaId::Recent, &path, again.as_ref(), &seen),
            None
        );

        // 別の中身で 2 回目 = 2 本目へ写して記録する
        std::fs::write(&path, "").expect("書ける");
        let (_, second) = RecentList::load_from_checked(&path);
        let line = report_line(SchemaId::Recent, &path, second.as_ref(), &seen)
            .expect("別の中身は記録する");
        assert!(line.contains("recent.json.unreadable.2.bak"), "{line}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 退避が写せなかった（同じ中身を何度読んでも copied の判断ができない）ときは
    /// プロセス内の重複除けが効く。読めたら忘れる
    #[test]
    fn 退避できないときはプロセス内で一度() {
        let dir = tmp("noq");
        let path = dir.join("shortcuts.json");
        std::fs::write(&path, "{こわれた").expect("書ける");
        let seen = UnreadableSeen::new();
        let issue = LoadIssue::Unparsable {
            reason: "expected value".into(),
            quarantine: None,
        };
        let line = report_line(SchemaId::RemoteShortcuts, &path, Some(&issue), &seen)
            .expect("1 回目は記録する");
        assert!(line.contains("・退避できず・発生源 load）"), "{line}");
        assert_eq!(
            report_line(SchemaId::RemoteShortcuts, &path, Some(&issue), &seen),
            None
        );
        // 読めた = 直った → 次に同じ形で壊れたらまた記録する
        assert_eq!(
            report_line(SchemaId::RemoteShortcuts, &path, None, &seen),
            None
        );
        assert!(report_line(SchemaId::RemoteShortcuts, &path, Some(&issue), &seen).is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// UTF-8 でない中身はバイトのまま退避へ移り、「移行できず」の形で退避先を残す（#2231）。
    /// 移した回ごとに 1 行・同じバイト列の退避が既にあれば書かない
    #[test]
    fn 読めない中身はバイトのまま移して退避先を記録する() {
        let dir = tmp("readfail");
        let path = dir.join("recent.json");
        let body = [0xff_u8, 0xfe, b'{'];
        std::fs::write(&path, body).expect("書ける");
        let (list, issue) = RecentList::load_from_checked(&path);
        assert!(list.entries.is_empty());
        assert!(
            matches!(
                issue,
                Some(LoadIssue::ReadFailed {
                    quarantine: Some(_),
                    ..
                })
            ),
            "{issue:?}"
        );
        assert!(!path.exists(), "表から外す");
        let slot = tako_core::migration::quarantine_path(&path);
        assert_eq!(std::fs::read(&slot).expect("読める"), body, "バイト一致");
        let seen = UnreadableSeen::new();
        let line = report_line(SchemaId::Recent, &path, issue.as_ref(), &seen)
            .expect("移した回は記録する");
        assert!(
            line.starts_with(&format!(
                "移行できず: recent {}（読み取りに失敗: ",
                path.display()
            )),
            "{line}"
        );
        assert!(
            line.ends_with(&format!("・退避 {}・発生源 load）", slot.display())),
            "{line}"
        );
        // 移したあとは不在 = 記録しない
        let (_, absent) = RecentList::load_from_checked(&path);
        assert_eq!(
            report_line(SchemaId::Recent, &path, absent.as_ref(), &seen),
            None
        );
        // 同じバイト列でまた壊れた = 退避は積まず、記録もしない
        std::fs::write(&path, body).expect("書ける");
        let (_, again) = RecentList::load_from_checked(&path);
        assert_eq!(
            report_line(SchemaId::Recent, &path, again.as_ref(), &seen),
            None
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 移せなかった（読めない・置き場が無い）は「移行を中止」と同じ形で、理由ごとに 1 回
    #[test]
    fn 移せないときは中止の形で一度() {
        let dir = tmp("readfail-stay");
        let path = dir.join("recent.json");
        let seen = UnreadableSeen::new();
        let issue = LoadIssue::ReadFailed {
            reason: "読み取りに失敗: stream did not contain valid UTF-8".into(),
            quarantine: None,
        };
        let line =
            report_line(SchemaId::Recent, &path, Some(&issue), &seen).expect("1 回目は記録する");
        assert!(
            line.starts_with(&format!(
                "移行を中止: recent {}（読み取りに失敗: ",
                path.display()
            )),
            "{line}"
        );
        assert_eq!(
            report_line(SchemaId::Recent, &path, Some(&issue), &seen),
            None
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 不在と正常は記録しない
    #[test]
    fn 不在と正常は記録しない() {
        let dir = tmp("ok");
        let path = dir.join("recent.json");
        let seen = UnreadableSeen::new();
        let (_, absent) = RecentList::load_from_checked(&path);
        assert_eq!(
            report_line(SchemaId::Recent, &path, absent.as_ref(), &seen),
            None
        );
        std::fs::write(&path, r#"{"entries": [{"type": "ssh", "host": "h"}]}"#).expect("書ける");
        let (list, ok) = RecentList::load_from_checked(&path);
        assert_eq!(list.entries.len(), 1);
        assert_eq!(
            report_line(SchemaId::Recent, &path, ok.as_ref(), &seen),
            None
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #1842: 移したフォルダの項目を付け替えて書き、当たらなければ書かない。
    /// 読めない一覧は空で上書きしない（中身はそのまま残る）
    #[test]
    fn 移動に合わせて最近使った場所を付け替え当たらなければ書かない() {
        use tako_core::recent::RecentEntry;
        let dir = tmp("1842-follow");
        let path = dir.join("recent.json");
        let ws = dir.join("ws");
        let mut list = RecentList::default();
        list.push(RecentEntry::Directory {
            path: ws.join("other").to_string_lossy().into_owned(),
        });
        list.push(RecentEntry::Repository {
            path: ws.join("proj").to_string_lossy().into_owned(),
        });
        save_recent_to(&path, &list).expect("書ける");
        let (from, to) = (ws.join("proj"), ws.join("dst").join("proj"));
        let moved = |p: &Path| tako_core::file_move::remap(p, &from, &to);

        assert_eq!(follow_recent_move_at(&path, moved), 1);
        let after = RecentList::load_from_checked(&path).0;
        assert_eq!(after.entries[0].label(), to.to_string_lossy());
        assert_eq!(after.entries[1].label(), ws.join("other").to_string_lossy());

        // 当たらない移動は書かない（中身を書き換えておき、そのまま残るかで確かめる）
        std::fs::write(&path, "{\"entries\": []}").expect("書ける");
        let unrelated = |p: &Path| tako_core::file_move::remap(p, &ws.join("x"), &ws.join("y"));
        assert_eq!(follow_recent_move_at(&path, unrelated), 0);
        assert_eq!(
            std::fs::read_to_string(&path).expect("読める"),
            "{\"entries\": []}"
        );

        // 読めない一覧（空として返る）は空で上書きしない
        std::fs::write(&path, "[こわれた").expect("書ける");
        assert_eq!(follow_recent_move_at(&path, |_| Some(to.clone())), 0);
        assert_eq!(std::fs::read_to_string(&path).expect("読める"), "[こわれた");
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ------------------------------------------- #3046 共通の書き手と錠

    use crate::config_io::agent_config_testing::{assert_sandboxed, Rendezvous};
    use std::time::Duration;
    use tako_core::recent::RecentEntry;
    use tako_core::test_residue::ScratchDir;

    /// 指定パスへ書いて読み戻せる（親の dir も作る）。tako-core の `RecentList::save_to` から移した（#3046）
    #[test]
    fn 最近使った場所を指定パスへ書いて読み戻せる() {
        let dir = ScratchDir::new("issue3046-recent-roundtrip");
        let path = dir.join("nested").join("recent.json");
        assert_sandboxed(&path);
        let mut list = RecentList::default();
        list.push(RecentEntry::Directory {
            path: "/w/a".into(),
        });
        save_recent_to(&path, &list).expect("書ける");
        assert_eq!(RecentList::load_from(&path).entries, list.entries);
    }

    /// 2 本の読み変え書き（それぞれ 1 件ずつ足す）を窓で出会わせ、残った一覧の件数を返す
    fn concurrent_recent_pushes(path: &Path, legacy: bool) -> usize {
        let meet = Rendezvous::new(Duration::from_millis(1000));
        let hook = || meet.meet();
        std::thread::scope(|scope| {
            for host in ["a.example", "b.example"] {
                let hook = &hook;
                scope.spawn(move || {
                    let w = DataFileWrite {
                        legacy,
                        delay: None,
                        hook: Some(hook),
                    };
                    try_mutate_recent_at_with(path, &w, |list| {
                        list.push(RecentEntry::Ssh { host: host.into() });
                        Ok::<(), ()>(())
                    })
                    .expect("書ける")
                    .expect("断らない");
                });
            }
        });
        RecentList::load_from(path).entries.len()
    }

    /// recent.json の lost update: 2 本が重ねて 1 件ずつ足しても 2 件残る。
    /// 腕は env（`TAKO_3046_LEGACY=1` で修正前 = 後から書いた 1 本が先の 1 件を消してここが落ちる）
    #[test]
    fn issue3046_最近使った場所へ重ねて足しても両方残る() {
        let dir = ScratchDir::new("issue3046-recent");
        let path = dir.join("recent.json");
        assert_sandboxed(&path);
        let legacy = DataFileWrite::from_env().legacy;
        assert_eq!(concurrent_recent_pushes(&path, legacy), 2);
    }

    /// 番犬自身の検査: 修正前の腕（本体へ直に書く・錠なし）は同じ重ね方で 1 件を消す
    #[test]
    fn issue3046_修正前の腕は最近使った場所の片方を消す() {
        let dir = ScratchDir::new("issue3046-recent-legacy");
        let path = dir.join("recent.json");
        assert_sandboxed(&path);
        assert_eq!(concurrent_recent_pushes(&path, true), 1);
    }

    /// 2 本の読み変え書き（それぞれ別のフォルダを足す）を窓で出会わせ、残った登録分の件数を返す
    fn concurrent_shortcut_adds(dir: &Path, legacy: bool) -> usize {
        let path = dir.join("remote").join("shortcuts.json");
        let folders = [dir.join("a"), dir.join("b")];
        for f in &folders {
            std::fs::create_dir_all(f).unwrap();
        }
        let meet = Rendezvous::new(Duration::from_millis(1000));
        let hook = || meet.meet();
        std::thread::scope(|scope| {
            for folder in &folders {
                let (hook, path) = (&hook, &path);
                scope.spawn(move || {
                    let w = DataFileWrite {
                        legacy,
                        delay: None,
                        hook: Some(hook),
                    };
                    try_mutate_remote_shortcuts_at_with(path, &w, |file| {
                        file.add(folder, None, 1).map(|_| ())
                    })
                    .expect("書ける")
                    .expect("足せる");
                });
            }
        });
        ShortcutsFile::load_from(&path).user_shortcuts().len()
    }

    /// remote/shortcuts.json の lost update（GUI の MCP / CLI と remote daemon の PWA が同時に足す形）:
    /// 2 本が重ねて足しても 2 件残る。腕は env（`TAKO_3046_LEGACY=1` で修正前 = 1 件が消えてここが落ちる）
    #[test]
    fn issue3046_ショートカットへ重ねて足しても両方残る() {
        let dir = ScratchDir::new("issue3046-shortcuts");
        assert_sandboxed(&dir.join("remote"));
        let legacy = DataFileWrite::from_env().legacy;
        assert_eq!(concurrent_shortcut_adds(&dir, legacy), 2);
        // 置き場とファイルは本人だけ（共通の書き手へ寄せた後も境界 `private_file` を通る。unix）
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&dir.join("remote").join("shortcuts.json")), 0o600);
            assert_eq!(mode(&dir.join("remote")), 0o700);
        }
    }

    /// 番犬自身の検査: 修正前の腕は同じ重ね方で 1 件を消す
    #[test]
    fn issue3046_修正前の腕はショートカットの片方を消す() {
        let dir = ScratchDir::new("issue3046-shortcuts-legacy");
        assert_sandboxed(&dir.join("remote"));
        assert_eq!(concurrent_shortcut_adds(&dir, true), 1);
    }
}
