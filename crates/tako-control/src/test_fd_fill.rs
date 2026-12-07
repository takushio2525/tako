//! fd 表を埋める注入（unix のテスト専用。`run_alone!` の子の中だけで使う）。
//!
//! 負荷は作らない: fd の soft 上限を「いま開いている fd の最大 + 64」へ下げ、残りを `/dev/null` で埋めてから、
//! 決めた本数だけ空けて相手から繋ぐ。tiny_http の待ち受け（remote daemon・GUI 内蔵の MCP の HTTP）の
//! `accept(2)` に EMFILE を返させる・受け入れの直後の `try_clone` を panic させる（#3060 / #3067）。
//! 使い手: `remote::accept_tests` と `mcp::http` のテスト

use std::fs::File;

pub struct Filled {
    ballast: Vec<File>,
    orig: libc::rlimit,
}

/// soft を「いま開いている fd の最大 + 64」へ下げ、残りを `/dev/null` で埋める（空き 0 本）
pub fn fill() -> Filled {
    assert!(
        tako_core::test_child::in_alone_child(),
        "fd の上限を下げるのは run_alone! の子の中だけ（他のテストの fd を奪う）"
    );
    let max = std::fs::read_dir("/dev/fd")
        .expect("/dev/fd")
        .filter_map(|e| e.ok()?.file_name().to_str()?.parse::<u64>().ok())
        .max()
        .expect("開いている fd");
    let mut orig = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: orig は呼び出しの間生きている
    assert_eq!(
        unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut orig) },
        0
    );
    let lowered = libc::rlimit {
        rlim_cur: (max + 64) as libc::rlim_t,
        rlim_max: orig.rlim_max,
    };
    // SAFETY: 値を渡すだけ
    assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &lowered) }, 0);
    let mut ballast = Vec::new();
    loop {
        match File::open("/dev/null") {
            Ok(f) => ballast.push(f),
            Err(e) => {
                assert_eq!(e.raw_os_error(), Some(libc::EMFILE), "{e}");
                break;
            }
        }
        assert!(ballast.len() < 4096, "埋まらない");
    }
    Filled { ballast, orig }
}

impl Filled {
    /// `n` 本だけ空ける
    pub fn free(&mut self, n: usize) {
        for _ in 0..n {
            self.ballast.pop().expect("埋めた fd");
        }
    }

    /// 埋めた fd を閉じ、soft を元へ戻す
    pub fn restore(&mut self) {
        self.ballast.clear();
        // SAFETY: 値を渡すだけ
        unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &self.orig) };
    }
}

impl Drop for Filled {
    fn drop(&mut self) {
        self.restore();
    }
}

/// 埋める前に作っておく相手のソケット（繋ぐときに fd を新しく使わない = 何本でも accept の誤りを起こせる）
pub struct PreSocket(libc::c_int);

impl PreSocket {
    pub fn new() -> Self {
        // SAFETY: 新しいソケットを作るだけ
        let fd = unsafe { libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0) };
        assert!(fd >= 0, "ソケットを作れない");
        Self(fd)
    }

    /// 127.0.0.1:`port` へ繋ぐ（待ち行列に入れば成功 = daemon が accept するかとは別）
    pub fn connect(self, port: u16) -> std::io::Result<std::net::TcpStream> {
        use std::os::unix::io::FromRawFd;
        // SAFETY: sockaddr_in は全ゼロが有効な値
        let mut addr: libc::sockaddr_in = unsafe { std::mem::zeroed() };
        #[cfg(any(
            target_os = "macos",
            target_os = "ios",
            target_os = "freebsd",
            target_os = "openbsd",
            target_os = "netbsd",
            target_os = "dragonfly"
        ))]
        {
            addr.sin_len = std::mem::size_of::<libc::sockaddr_in>() as u8;
        }
        addr.sin_family = libc::AF_INET as libc::sa_family_t;
        addr.sin_port = port.to_be();
        addr.sin_addr = libc::in_addr {
            s_addr: u32::from(std::net::Ipv4Addr::LOCALHOST).to_be(),
        };
        let fd = self.0;
        std::mem::forget(self);
        // SAFETY: fd は自分が作ったソケット（所有を TcpStream へ渡す = 失敗しても閉じる）
        let stream = unsafe { std::net::TcpStream::from_raw_fd(fd) };
        // SAFETY: addr は呼び出しの間生きている
        let rc = unsafe {
            libc::connect(
                fd,
                (&addr as *const libc::sockaddr_in).cast(),
                std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t,
            )
        };
        if rc != 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(stream)
    }
}

impl Drop for PreSocket {
    fn drop(&mut self) {
        // SAFETY: 自分が作ったソケット
        unsafe { libc::close(self.0) };
    }
}
