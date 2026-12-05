//! A pseudo-terminal for runs with `tty` (contracts/parity.md): the binary
//! gets the terminal as its controlling terminal on stdin, stdout and stderr,
//! so both streams arrive merged, as a user sees them.
//!
//! The master side is non-blocking. `select` (not `poll`, which macOS does not
//! support on devices) waits for output.

use std::collections::BTreeMap;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::Duration;

/// A child process attached to a pseudo-terminal.
pub struct Pty {
    master: OwnedFd,
    child: Child,
}

/// The result of one read from the master side.
#[derive(Debug, PartialEq, Eq)]
pub enum Read {
    /// This many bytes were read.
    Data(usize),
    /// Nothing arrived in the time given.
    Idle,
    /// Every slave descriptor is closed.
    Closed,
}

fn check(ret: libc::c_int) -> io::Result<libc::c_int> {
    if ret == -1 {
        Err(io::Error::last_os_error())
    } else {
        Ok(ret)
    }
}

fn winsize(cols: u16, rows: u16) -> libc::winsize {
    libc::winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    }
}

fn cloexec(fd: libc::c_int) -> io::Result<()> {
    // SAFETY: plain fcntl calls on a descriptor this module owns.
    unsafe {
        let flags = check(libc::fcntl(fd, libc::F_GETFD))?;
        check(libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC))?;
    }
    Ok(())
}

/// A new pseudo-terminal of `cols` by `rows`: (master, slave).
pub fn open(cols: u16, rows: u16) -> io::Result<(OwnedFd, OwnedFd)> {
    let (mut master, mut slave) = (0, 0);
    let mut size = winsize(cols, rows);
    // SAFETY: openpty writes two descriptors; the name and termios are not used.
    // The size is a raw pointer because macOS takes `*mut winsize` and glibc
    // `*const winsize`; a `&mut` would trip clippy on Linux.
    unsafe {
        check(libc::openpty(
            &mut master,
            &mut slave,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &raw mut size,
        ))?;
    }
    // SAFETY: openpty succeeded, so both are open descriptors nobody else owns.
    let (master, slave) = unsafe { (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) };
    cloexec(master.as_raw_fd())?;
    cloexec(slave.as_raw_fd())?;
    Ok((master, slave))
}

impl Pty {
    /// Starts `program` on a new terminal of `cols` by `rows`, in its own
    /// session, with exactly the environment `env`.
    pub fn spawn(
        program: &Path,
        args: &[String],
        cwd: &Path,
        env: &BTreeMap<String, String>,
        cols: u16,
        rows: u16,
    ) -> io::Result<Pty> {
        let (master, slave) = open(cols, rows)?;
        let child = {
            // The command owns three copies of the slave; dropping it right
            // after the spawn closes them, so the master sees the end of the
            // output once the child (and anything it started) closed theirs.
            let mut cmd = Command::new(program);
            cmd.args(args)
                .current_dir(cwd)
                .env_clear()
                .envs(env)
                .stdin(Stdio::from(slave.try_clone()?))
                .stdout(Stdio::from(slave.try_clone()?))
                .stderr(Stdio::from(slave.try_clone()?));
            // SAFETY: only async-signal-safe calls between fork and exec.
            unsafe {
                cmd.pre_exec(|| {
                    if libc::setsid() == -1 {
                        return Err(io::Error::last_os_error());
                    }
                    if libc::ioctl(0, libc::TIOCSCTTY as _, 0) == -1 {
                        return Err(io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
            cmd.spawn()?
        };
        drop(slave);
        // SAFETY: fcntl on the master this function owns.
        unsafe {
            let fd = master.as_raw_fd();
            let flags = check(libc::fcntl(fd, libc::F_GETFL))?;
            check(libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK))?;
        }
        Ok(Pty { master, child })
    }

    pub fn pid(&self) -> i32 {
        self.child.id() as i32
    }

    /// Reads what the terminal shows into `buf`, waiting at most `wait`.
    pub fn read(&mut self, buf: &mut [u8], wait: Duration) -> io::Result<Read> {
        let fd = self.master.as_raw_fd();
        // SAFETY: an fd_set and timeval on the stack, for an open descriptor.
        let ready = unsafe {
            let mut set: libc::fd_set = std::mem::zeroed();
            libc::FD_ZERO(&mut set);
            libc::FD_SET(fd, &mut set);
            let mut tv = libc::timeval {
                tv_sec: wait.as_secs() as _,
                tv_usec: wait.subsec_micros() as _,
            };
            libc::select(fd + 1, &mut set, std::ptr::null_mut(), std::ptr::null_mut(), &mut tv)
        };
        if ready == -1 {
            let err = io::Error::last_os_error();
            return if err.kind() == io::ErrorKind::Interrupted {
                Ok(Read::Idle)
            } else {
                Err(err)
            };
        }
        if ready == 0 {
            return Ok(Read::Idle);
        }
        // SAFETY: reading into a buffer we own, from an open descriptor.
        let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
        match n {
            0 => Ok(Read::Closed),
            n if n > 0 => Ok(Read::Data(n as usize)),
            _ => {
                let err = io::Error::last_os_error();
                match err.raw_os_error() {
                    // Linux reports a terminal without slaves as EIO.
                    Some(libc::EIO) => Ok(Read::Closed),
                    Some(libc::EAGAIN | libc::EINTR) => Ok(Read::Idle),
                    _ => Err(err),
                }
            }
        }
    }

    /// Types `bytes` on the terminal.
    pub fn write(&mut self, mut bytes: &[u8]) -> io::Result<()> {
        let fd = self.master.as_raw_fd();
        while !bytes.is_empty() {
            // SAFETY: writing from a slice we own to an open descriptor.
            let n = unsafe { libc::write(fd, bytes.as_ptr().cast(), bytes.len()) };
            if n < 0 {
                let err = io::Error::last_os_error();
                if matches!(err.raw_os_error(), Some(libc::EAGAIN | libc::EINTR)) {
                    std::thread::sleep(Duration::from_millis(2));
                    continue;
                }
                return Err(err);
            }
            bytes = &bytes[n as usize..];
        }
        Ok(())
    }

    /// Changes the terminal size; the kernel sends SIGWINCH to the
    /// terminal's foreground process group.
    pub fn resize(&mut self, cols: u16, rows: u16) -> io::Result<()> {
        let size = winsize(cols, rows);
        // SAFETY: TIOCSWINSZ reads a winsize from our stack.
        check(unsafe { libc::ioctl(self.master.as_raw_fd(), libc::TIOCSWINSZ as _, &size) })?;
        Ok(())
    }

    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        self.child.try_wait()
    }

    pub fn wait(&mut self) -> io::Result<ExitStatus> {
        self.child.wait()
    }

    /// Sends `signal` to the child, or with `group` to its whole session's
    /// process group.
    pub fn kill(&self, signal: i32, group: bool) {
        // SAFETY: kill and killpg take plain integers.
        unsafe {
            if group {
                libc::killpg(self.pid(), signal);
            } else {
                libc::kill(self.pid(), signal);
            }
        }
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        if let Ok(None) = self.child.try_wait() {
            self.kill(libc::SIGKILL, true);
            let _ = self.child.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn env() -> BTreeMap<String, String> {
        BTreeMap::from([
            ("PATH".to_string(), std::env::var("PATH").unwrap_or_default()),
            ("LC_ALL".to_string(), "C".to_string()),
        ])
    }

    /// Everything the terminal shows until the child is gone.
    fn drain(pty: &mut Pty, until: Option<&[u8]>) -> Vec<u8> {
        let mut out = Vec::new();
        let mut buf = [0u8; 4096];
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(10) {
            match pty.read(&mut buf, Duration::from_millis(20)).unwrap() {
                Read::Data(n) => out.extend_from_slice(&buf[..n]),
                Read::Closed => break,
                Read::Idle => {
                    if until.is_some_and(|u| out.windows(u.len()).any(|w| w == u)) {
                        break;
                    }
                    if pty.try_wait().unwrap().is_some() && until.is_none() {
                        // Whatever is left arrives within the next reads.
                        continue;
                    }
                }
            }
        }
        out
    }

    fn sh(script: &str, cols: u16, rows: u16) -> Pty {
        Pty::spawn(
            Path::new("/bin/sh"),
            &["-c".into(), script.into()],
            Path::new("/"),
            &env(),
            cols,
            rows,
        )
        .unwrap()
    }

    #[test]
    fn the_child_sees_a_terminal_of_the_given_size() {
        let mut pty = sh("test -t 0 && test -t 1 && test -t 2 && echo tty; stty size", 100, 40);
        let out = String::from_utf8(drain(&mut pty, None)).unwrap();
        assert_eq!(out, "tty\r\n40 100\r\n");
    }

    #[test]
    fn typed_lines_reach_the_child_and_echo() {
        let mut pty = sh("printf 'name? '; read x; echo \"got $x\"", 80, 24);
        let prompt = drain(&mut pty, Some(b"name? "));
        assert_eq!(prompt, b"name? ");
        pty.write(b"corgi\n").unwrap();
        let rest = String::from_utf8(drain(&mut pty, None)).unwrap();
        assert_eq!(rest, "corgi\r\ngot corgi\r\n");
    }

    #[test]
    fn a_resize_reaches_the_child_as_sigwinch() {
        let mut pty = sh(
            "trap 'stty size; exit 0' WINCH; echo ready; while :; do sleep 0.02; done",
            100,
            40,
        );
        assert_eq!(drain(&mut pty, Some(b"ready\r\n")), b"ready\r\n");
        pty.resize(60, 15).unwrap();
        let out = String::from_utf8(drain(&mut pty, None)).unwrap();
        assert_eq!(out, "15 60\r\n");
    }

    #[test]
    fn a_killed_session_ends_the_output() {
        let mut pty = sh("echo up; sleep 30", 80, 24);
        assert_eq!(drain(&mut pty, Some(b"up\r\n")), b"up\r\n");
        pty.kill(libc::SIGTERM, true);
        drain(&mut pty, None);
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(pty.wait().unwrap().signal(), Some(libc::SIGTERM));
    }
}
