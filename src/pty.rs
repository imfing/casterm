//! PTY child processes with async I/O channels.
//!
//! Dedicated reader, writer and waiter threads avoid blocking tokio shutdown.
//! Background jobs can keep the slave open after the shell exits. On Unix,
//! dropping the session closes a wake socket so the reader exits without EOF.

use std::ffi::OsString;
use std::io::Write;
use std::path::PathBuf;
use std::thread;
use std::time::Duration;

use anyhow::{Context as _, Result};
use bytes::Bytes;
use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};
use tokio::sync::{mpsc, oneshot};

use crate::VERSION;

pub const TERM: &str = "xterm-256color";
pub const READ_CHUNK: usize = 64 * 1024;
pub const OUTPUT_QUEUE: usize = 64;
const INPUT_QUEUE: usize = 64;
pub(crate) const KILL_REAP: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WinSize {
    pub cols: u16,
    pub rows: u16,
    pub pixel_width: u16,
    pub pixel_height: u16,
}

impl WinSize {
    pub fn cells(cols: u16, rows: u16) -> Self {
        Self {
            cols,
            rows,
            pixel_width: 0,
            pixel_height: 0,
        }
    }

    pub fn with_pixels(cols: u16, rows: u16, pixel_width: u16, pixel_height: u16) -> Self {
        Self {
            cols,
            rows,
            pixel_width,
            pixel_height,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ShellSpec {
    pub command: Vec<OsString>,
    pub shell: String,
    pub cwd: PathBuf,
}

impl ShellSpec {
    pub fn detect(command: Vec<OsString>, cwd: PathBuf) -> Self {
        Self {
            command,
            shell: login_shell(),
            cwd,
        }
    }

    pub fn display_command(&self) -> String {
        if self.command.is_empty() {
            self.shell.clone()
        } else {
            self.command
                .iter()
                .map(|a| a.to_string_lossy())
                .collect::<Vec<_>>()
                .join(" ")
        }
    }
}

pub fn login_shell() -> String {
    if let Ok(s) = std::env::var("CASTERM_SHELL")
        && !s.is_empty()
    {
        return s;
    }
    #[cfg(unix)]
    if let Some(s) = unix_account_shell() {
        return s;
    }
    #[cfg(windows)]
    {
        std::env::var("COMSPEC")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "cmd.exe".into())
    }
    #[cfg(not(windows))]
    {
        std::env::var("SHELL")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "/bin/sh".into())
    }
}

#[cfg(unix)]
fn unix_account_shell() -> Option<String> {
    use std::ffi::CStr;
    // SAFETY: getuid() and getpwuid() are POSIX syscalls; we read pw_shell only
    // when both pointers are non-null, immediately copying into an owned String.
    unsafe {
        let pw = libc::getpwuid(libc::getuid());
        if pw.is_null() || (*pw).pw_shell.is_null() {
            return None;
        }
        let s = CStr::from_ptr((*pw).pw_shell)
            .to_string_lossy()
            .into_owned();
        (!s.is_empty()).then_some(s)
    }
}

pub struct PtySession {
    master: Box<dyn MasterPty + Send>,
    killer: Box<dyn ChildKiller + Send + Sync>,
    /// Also its process group: portable-pty calls `setsid`.
    #[cfg_attr(not(unix), allow(dead_code))]
    pid: Option<u32>,
    /// Closing this socket wakes the reader on drop.
    #[cfg(unix)]
    _reader_wake: std::os::unix::net::UnixStream,
    /// Detached on drop; retained for Unix tests.
    #[cfg_attr(not(all(test, unix)), allow(dead_code))]
    reader: Option<thread::JoinHandle<()>>,
    pub output: mpsc::Receiver<Bytes>,
    pub exit: ExitWatch,
    input: mpsc::Sender<Bytes>,
}

impl PtySession {
    pub fn spawn(spec: &ShellSpec, size: WinSize) -> Result<Self> {
        let pair = native_pty_system()
            .openpty(pty_size(size))
            .context("failed to open a pseudo-terminal")?;

        let cmd = build_command(spec);
        let mut child = pair
            .slave
            .spawn_command(cmd)
            .context("failed to spawn command")?;
        // Keeping the slave open here would prevent EOF after the child exits.
        drop(pair.slave);

        let killer = child.clone_killer();
        let pid = child.process_id();
        let mut writer = pair.master.take_writer().context("pty writer")?;

        let (out_tx, out_rx) = mpsc::channel::<Bytes>(OUTPUT_QUEUE);
        #[cfg(unix)]
        let (reader, reader_wake) = unix_reader::spawn(pair.master.as_ref(), out_tx)?;
        #[cfg(not(unix))]
        let reader = {
            use std::io::Read as _;
            let mut reader = pair.master.try_clone_reader().context("pty reader")?;
            thread::Builder::new()
                .name("casterm-pty-read".into())
                .spawn(move || {
                    let mut buf = vec![0u8; READ_CHUNK];
                    loop {
                        match reader.read(&mut buf) {
                            Ok(0) => break,
                            Ok(n) => {
                                if out_tx
                                    .blocking_send(Bytes::copy_from_slice(&buf[..n]))
                                    .is_err()
                                {
                                    break;
                                }
                            }
                            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                            Err(_) => break,
                        }
                    }
                })
                .context("spawn pty reader thread")?
        };

        let (in_tx, mut in_rx) = mpsc::channel::<Bytes>(INPUT_QUEUE);
        thread::Builder::new()
            .name("casterm-pty-write".into())
            .spawn(move || {
                while let Some(chunk) = in_rx.blocking_recv() {
                    if writer
                        .write_all(&chunk)
                        .and_then(|()| writer.flush())
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .context("spawn pty writer thread")?;

        let (exit_tx, exit_rx) = oneshot::channel();
        thread::Builder::new()
            .name("casterm-pty-wait".into())
            .spawn(move || {
                let code = match child.wait() {
                    Ok(status) => status.exit_code(),
                    Err(_) => 1,
                };
                let _ = exit_tx.send(code);
            })
            .context("spawn child waiter thread")?;

        Ok(Self {
            master: pair.master,
            killer,
            pid,
            #[cfg(unix)]
            _reader_wake: reader_wake,
            reader: Some(reader),
            output: out_rx,
            exit: ExitWatch {
                rx: exit_rx,
                code: None,
            },
            input: in_tx,
        })
    }

    pub fn input(&self) -> mpsc::Sender<Bytes> {
        self.input.clone()
    }

    pub fn resize(&self, size: WinSize) -> Result<()> {
        self.master.resize(pty_size(size)).context("pty resize")
    }

    /// Nudges TUIs to repaint on reattach when dimensions are unchanged.
    pub fn sigwinch(&self) {
        #[cfg(unix)]
        if let Some(pid) = self.pid.and_then(|p| libc::pid_t::try_from(p).ok())
            && pid > 0
        {
            // SAFETY: signaling the process group we spawned; harmless if already exited.
            unsafe {
                libc::kill(-pid, libc::SIGWINCH);
            }
        }
    }

    pub fn kill(&mut self) {
        if !self.exit.has_exited() {
            let _ = self.killer.kill();
        }
    }

    pub async fn terminate(&mut self, grace: Duration) {
        self.kill();
        if self.wait_discarding_output(grace).await {
            return;
        }
        self.force_kill();
        let _ = self.wait_discarding_output(KILL_REAP).await;
    }

    /// Drain output while waiting for exit: macOS can block child teardown
    /// until the PTY output queue has room.
    async fn wait_discarding_output(&mut self, limit: Duration) -> bool {
        let Self { exit, output, .. } = self;
        let mut output_open = true;
        tokio::time::timeout(limit, async {
            loop {
                tokio::select! {
                    _ = exit.wait() => break,
                    chunk = output.recv(), if output_open => output_open = chunk.is_some(),
                }
            }
        })
        .await
        .is_ok()
    }

    fn force_kill(&mut self) {
        if self.exit.has_exited() {
            return;
        }
        #[cfg(unix)]
        if let Some(pid) = self.pid.and_then(|p| libc::pid_t::try_from(p).ok())
            && pid > 0
        {
            // SAFETY: plain syscalls on a pid we spawned and have not reaped.
            unsafe {
                libc::kill(-pid, libc::SIGKILL);
                libc::kill(pid, libc::SIGKILL);
            }
            return;
        }
        let _ = self.killer.kill();
    }
}

#[cfg(unix)]
mod unix_reader {
    use std::fs::File;
    use std::io::Read as _;
    use std::os::fd::{AsRawFd as _, BorrowedFd};
    use std::os::unix::net::UnixStream;
    use std::thread;

    use anyhow::{Context as _, Result};
    use bytes::Bytes;
    use portable_pty::MasterPty;
    use tokio::sync::mpsc;

    use super::READ_CHUNK;

    pub fn spawn(
        master: &(dyn MasterPty + Send),
        out_tx: mpsc::Sender<Bytes>,
    ) -> Result<(thread::JoinHandle<()>, UnixStream)> {
        let fd = master.as_raw_fd().context("pty master has no fd")?;
        // SAFETY: master keeps fd open while it is borrowed for duplication.
        let pty = File::from(
            unsafe { BorrowedFd::borrow_raw(fd) }
                .try_clone_to_owned()
                .context("dup pty master")?,
        );
        let (wake, wake_rx) = UnixStream::pair().context("reader wake socket")?;
        let handle = thread::Builder::new()
            .name("casterm-pty-read".into())
            .spawn(move || read_loop(pty, &wake_rx, &out_tx))
            .context("spawn pty reader thread")?;
        Ok((handle, wake))
    }

    fn read_loop(mut pty: File, wake: &UnixStream, out_tx: &mpsc::Sender<Bytes>) {
        let mut buf = vec![0u8; READ_CHUNK];
        loop {
            let mut fds = [
                libc::pollfd {
                    fd: pty.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                },
                libc::pollfd {
                    fd: wake.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                },
            ];
            // SAFETY: `fds` is a valid array of two pollfds.
            let n = unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) };
            if n < 0 {
                if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                break;
            }
            if fds[1].revents != 0 || fds[0].revents & libc::POLLNVAL != 0 {
                break;
            }
            if fds[0].revents == 0 {
                continue;
            }
            match pty.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if out_tx
                        .blocking_send(Bytes::copy_from_slice(&buf[..n]))
                        .is_err()
                    {
                        break;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
    }
}

pub struct ExitWatch {
    rx: oneshot::Receiver<u32>,
    code: Option<u32>,
}

impl ExitWatch {
    pub fn has_exited(&mut self) -> bool {
        if self.code.is_none() {
            match self.rx.try_recv() {
                Ok(code) => self.code = Some(code),
                Err(oneshot::error::TryRecvError::Empty) => {}
                Err(oneshot::error::TryRecvError::Closed) => self.code = Some(1),
            }
        }
        self.code.is_some()
    }

    pub async fn wait(&mut self) -> u32 {
        if let Some(code) = self.code {
            return code;
        }
        let code = (&mut self.rx).await.unwrap_or(1);
        self.code = Some(code);
        code
    }
}

impl Drop for PtySession {
    fn drop(&mut self) {
        self.kill();
    }
}

fn pty_size(size: WinSize) -> PtySize {
    PtySize {
        rows: size.rows.max(1),
        cols: size.cols.max(1),
        pixel_width: size.pixel_width,
        pixel_height: size.pixel_height,
    }
}

fn build_command(spec: &ShellSpec) -> CommandBuilder {
    let mut cmd = if !spec.command.is_empty() {
        CommandBuilder::from_argv(spec.command.clone())
    } else {
        CommandBuilder::new(&spec.shell)
    };
    #[cfg(unix)]
    if spec.command.is_empty() {
        cmd.arg("-l");
    }
    cmd.cwd(&spec.cwd);
    cmd.env("TERM", TERM);
    cmd.env("COLORTERM", "truecolor");
    cmd.env("TERM_PROGRAM", "casterm");
    cmd.env("TERM_PROGRAM_VERSION", VERSION);
    if spec.command.is_empty() {
        cmd.env("SHELL", &spec.shell);
    }
    // Don't leak the launching Ghostty surface's state.
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().starts_with("GHOSTTY_") {
            cmd.env_remove(k);
        }
    }
    cmd
}

#[cfg(all(test, unix))]
mod tests {
    use std::time::Instant;

    use super::*;

    fn script_spec(script: &str) -> ShellSpec {
        ShellSpec {
            command: vec!["sh".into(), "-c".into(), script.into()],
            shell: "/bin/sh".into(),
            cwd: std::env::temp_dir(),
        }
    }

    async fn read_until(pty: &mut PtySession, needle: &str) {
        let mut seen = Vec::new();
        tokio::time::timeout(Duration::from_secs(10), async {
            while !String::from_utf8_lossy(&seen).contains(needle) {
                match pty.output.recv().await {
                    Some(chunk) => seen.extend_from_slice(&chunk),
                    None => panic!("EOF before {needle:?}: {seen:?}"),
                }
            }
        })
        .await
        .expect("output in time");
    }

    #[tokio::test]
    async fn reader_exits_with_session_while_pty_is_held_open() {
        let mut pty = PtySession::spawn(
            &script_spec("stty -echo; trap '' HUP; echo ready; sleep 5"),
            WinSize::cells(80, 24),
        )
        .unwrap();
        read_until(&mut pty, "ready").await;
        let pid = pty.pid.unwrap() as libc::pid_t;
        let reader = pty.reader.take().unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!reader.is_finished());
        drop(pty);
        let start = Instant::now();
        while !reader.is_finished() {
            assert!(
                start.elapsed() < Duration::from_secs(2),
                "reader thread stuck"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        // SAFETY: our own child's process group.
        unsafe { libc::kill(-pid, libc::SIGKILL) };
    }

    #[tokio::test]
    async fn terminate_kills_child_that_ignores_sighup() {
        let mut pty = PtySession::spawn(
            &script_spec("trap '' HUP; echo ready; while :; do sleep 1; done"),
            WinSize::cells(80, 24),
        )
        .unwrap();
        read_until(&mut pty, "ready").await;
        let start = Instant::now();
        pty.terminate(Duration::from_millis(300)).await;
        let took = start.elapsed();
        assert!(pty.exit.has_exited(), "child survived SIGKILL");
        assert!(took >= Duration::from_millis(300), "{took:?}");
        assert!(took < Duration::from_secs(2), "{took:?}");
    }

    #[tokio::test]
    async fn pixel_dimensions_propagate_to_tiocgwinsz() {
        let pty = PtySession::spawn(
            &script_spec("sleep 5"),
            WinSize::with_pixels(80, 24, 720, 432),
        )
        .unwrap();
        let fd = pty.master.as_raw_fd().unwrap();
        let read_ws = || {
            let mut ws: libc::winsize = unsafe { std::mem::zeroed() };
            assert_eq!(unsafe { libc::ioctl(fd, libc::TIOCGWINSZ, &mut ws) }, 0);
            ws
        };
        let ws = read_ws();
        assert_eq!(
            (ws.ws_col, ws.ws_row, ws.ws_xpixel, ws.ws_ypixel),
            (80, 24, 720, 432)
        );

        pty.resize(WinSize::with_pixels(120, 40, 1080, 720))
            .unwrap();
        let ws = read_ws();
        assert_eq!(
            (ws.ws_col, ws.ws_row, ws.ws_xpixel, ws.ws_ypixel),
            (120, 40, 1080, 720)
        );
    }
}
