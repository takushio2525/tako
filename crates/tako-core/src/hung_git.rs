//! 返らない git の置き場（テスト専用。#2014 / #2150 / #3167）
//!
//! `.git/HEAD` を FIFO にしたリポジトリ。git は HEAD を開く所で書き手を待って止まるので、
//! 偽の git を置かずに「返らない git」を作れる。
//!
//! 止めておくのは [`HOLD_LIMIT`] まで。待つ側の上限が効いていれば、その前に打ち切りで返る。
//! 効いていなければここで git を放すので、待つ側は打ち切りではなく **git の失敗**を受け取る。
//! 「上限で返ったか」を所要時間ではなく**返り方**で判定でき（混んだ機で遅れても反転しない）、
//! 上限が効かない形でもテストは止まらずに落ちる

use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

use crate::test_residue::ScratchDir;

/// git を止めておく長さ。待つ側の上限（テストは 0.5 秒）の 40 倍で、遅れでは追い越さない
pub const HOLD_LIMIT: Duration = Duration::from_secs(20);

/// 返らない git の置き場。落とすと dir ごと消える
pub struct HungGitRepo {
    dir: ScratchDir,
    /// 落とすと、放す側のスレッドは何もせずに終わる
    _hold: mpsc::Sender<()>,
}

impl HungGitRepo {
    /// 中身は `f.txt` の 1 つ。`tag` は置き場の名前に出る
    pub fn new(tag: &str) -> Self {
        Self::with_hold(tag, HOLD_LIMIT)
    }

    /// 止めておく長さを指定する版（放した後の返り方を確かめるテスト用）
    pub fn with_hold(tag: &str, hold: Duration) -> Self {
        let dir = ScratchDir::new(tag);
        for sub in ["objects", "refs"] {
            std::fs::create_dir_all(dir.path().join(".git").join(sub)).expect("mkdir");
        }
        std::fs::write(dir.path().join("f.txt"), "x\n").expect("write");
        let head = dir.path().join(".git/HEAD");
        let c_head = std::ffi::CString::new(head.as_os_str().as_bytes()).expect("NUL を含まない");
        // SAFETY: NUL 終端のパスを渡すだけ
        let made = unsafe { libc::mkfifo(c_head.as_ptr(), 0o644) };
        assert_eq!(made, 0, "mkfifo: {}", std::io::Error::last_os_error());
        let (tx, rx) = mpsc::channel::<()>();
        std::thread::spawn(move || {
            if rx.recv_timeout(hold) == Err(mpsc::RecvTimeoutError::Timeout) {
                release(&head);
            }
        });
        Self { dir, _hold: tx }
    }

    /// リポジトリのルート
    pub fn path(&self) -> &Path {
        self.dir.path()
    }
}

/// HEAD を開いて待っている git を放す。書き手として繋がり（待っている git が居なければ待たずに
/// 失敗する）、パスを消してから閉じるので、放した git は空の HEAD を読み、次に開く git には
/// HEAD が無い = どちらも「リポジトリではない」で終わる
fn release(head: &Path) {
    let writer = std::fs::OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(head);
    let _ = std::fs::remove_file(head);
    drop(writer);
}
