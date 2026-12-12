//! Persistent PTY sessions with bounded replay ring buffer (enabled by default;
//! disable with `--no-persist`).
//!
//! Each persistent session owns a background task that continuously drains the PTY
//! into a bounded ring buffer and fans out live output to attached WebSocket clients.
//! Disconnecting a browser tab detaches without killing the shell; reconnecting replays
//! only missed bytes (or resets and replays the ring if the buffer wrapped).

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};
use bytes::{Bytes, BytesMut};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;

use crate::log;
use crate::pty::{PtySession, ShellSpec, WinSize};

pub const REPLAY_MAX_BYTES: usize = 256 * 1024;
const MAX_FRAME: usize = 256 * 1024;
const CLIENT_QUEUE: usize = 128;
const MAX_SESSIONS: usize = 64;
const EXITED_TTL: Duration = Duration::from_secs(300);

pub fn valid_session_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplaySlice {
    /// Stream byte offset at which `data` starts.
    pub offset: u64,
    /// True if the client's `after` cursor fell behind the ring and must reset its VT first.
    pub reset: bool,
    pub data: Bytes,
}

#[derive(Debug)]
struct ReplayRing {
    buf: VecDeque<u8>,
    total: u64,
    max_bytes: usize,
}

impl ReplayRing {
    fn new(max_bytes: usize) -> Self {
        Self {
            buf: VecDeque::new(),
            total: 0,
            max_bytes,
        }
    }

    fn push(&mut self, data: &[u8]) {
        if data.is_empty() {
            return;
        }
        self.total = self.total.saturating_add(data.len() as u64);
        if data.len() >= self.max_bytes {
            self.buf.clear();
            let start = data.len() - self.max_bytes;
            self.buf.extend(&data[start..]);
        } else {
            let overflow = (self.buf.len() + data.len()).saturating_sub(self.max_bytes);
            if overflow > 0 {
                self.buf.drain(..overflow);
            }
            self.buf.extend(data);
        }
        // Avoid starting the ring mid-UTF-8 codepoint after eviction.
        if self.total > self.buf.len() as u64 {
            while let Some(&b) = self.buf.front() {
                if (b & 0xC0) == 0x80 {
                    self.buf.pop_front();
                } else {
                    break;
                }
            }
        }
    }

    fn start_offset(&self) -> u64 {
        self.total - self.buf.len() as u64
    }

    fn slice_after(&self, after: u64) -> ReplaySlice {
        let ring_start = self.start_offset();
        if after > 0 && after >= ring_start && after <= self.total {
            let skip = (after - ring_start) as usize;
            let data = copy_range(&self.buf, skip);
            ReplaySlice {
                offset: after,
                reset: false,
                data,
            }
        } else {
            let data = copy_range(&self.buf, 0);
            ReplaySlice {
                offset: ring_start,
                reset: after > 0,
                data,
            }
        }
    }
}

fn copy_range(deque: &VecDeque<u8>, skip: usize) -> Bytes {
    let len = deque.len().saturating_sub(skip);
    if len == 0 {
        return Bytes::new();
    }
    let mut out = BytesMut::with_capacity(len);
    let (a, b) = deque.as_slices();
    if skip < a.len() {
        out.extend_from_slice(&a[skip..]);
        out.extend_from_slice(b);
    } else {
        out.extend_from_slice(&b[skip - a.len()..]);
    }
    out.freeze()
}

pub enum SessionEvent {
    Data(Bytes),
    Exited,
    Shutdown,
}

enum SessionControl {
    Resize(WinSize),
    Sigwinch,
}

struct SessionState {
    ring: ReplayRing,
    exited: bool,
    exited_at: Option<Instant>,
    last_size: WinSize,
    clients: Vec<mpsc::Sender<SessionEvent>>,
}

pub struct PersistentSession {
    input: mpsc::Sender<Bytes>,
    ctrl: mpsc::UnboundedSender<SessionControl>,
    state: Arc<Mutex<SessionState>>,
    task: Mutex<Option<JoinHandle<()>>>,
}

impl PersistentSession {
    fn spawn(
        id: String,
        pty: PtySession,
        size: WinSize,
        drain_grace: Duration,
        reap_grace: Duration,
        shutdown: watch::Receiver<bool>,
    ) -> Arc<Self> {
        let input = pty.input();
        let (ctrl_tx, ctrl_rx) = mpsc::unbounded_channel();
        let state = Arc::new(Mutex::new(SessionState {
            ring: ReplayRing::new(REPLAY_MAX_BYTES),
            exited: false,
            exited_at: None,
            last_size: size,
            clients: Vec::new(),
        }));
        let task = tokio::spawn(pump_session(
            id,
            pty,
            ctrl_rx,
            state.clone(),
            drain_grace,
            reap_grace,
            shutdown,
        ));
        Arc::new(Self {
            input,
            ctrl: ctrl_tx,
            state,
            task: Mutex::new(Some(task)),
        })
    }

    pub fn input(&self) -> mpsc::Sender<Bytes> {
        self.input.clone()
    }

    pub fn resize(&self, size: WinSize) {
        let _ = self.ctrl.send(SessionControl::Resize(size));
    }

    pub fn is_exited(&self) -> bool {
        self.state.lock().unwrap().exited
    }

    /// Drops closed client handles and returns the remaining active client count.
    pub fn detach(&self) -> usize {
        let mut st = self.state.lock().unwrap();
        st.clients.retain(|c| !c.is_closed());
        st.clients.len()
    }

    fn is_expired(&self) -> bool {
        let st = self.state.lock().unwrap();
        st.exited
            && st.clients.is_empty()
            && st.exited_at.is_some_and(|t| t.elapsed() >= EXITED_TTL)
    }

    fn attach(self: &Arc<Self>, after: u64, size: WinSize, reattached: bool) -> AttachedSession {
        let (tx, rx) = mpsc::channel(CLIENT_QUEUE);
        let (replay, already_exited, need_resize, need_sigwinch, clients) = {
            let mut st = self.state.lock().unwrap();
            st.clients.retain(|c| !c.is_closed());
            let replay = st.ring.slice_after(after);
            let already_exited = st.exited;
            let need_resize = !already_exited && reattached && st.last_size != size;
            let need_sigwinch = !already_exited
                && reattached
                && !need_resize
                && (replay.reset || replay.offset > 0);
            if !already_exited {
                st.clients.push(tx);
            }
            (
                replay,
                already_exited,
                need_resize,
                need_sigwinch,
                st.clients.len(),
            )
        };
        if need_resize {
            let _ = self.ctrl.send(SessionControl::Resize(size));
        } else if need_sigwinch {
            let _ = self.ctrl.send(SessionControl::Sigwinch);
        }
        AttachedSession {
            session: self.clone(),
            rx,
            replay,
            already_exited,
            reattached,
            clients,
        }
    }

    fn take_task(&self) -> Option<JoinHandle<()>> {
        self.task.lock().unwrap().take()
    }
}

pub struct AttachedSession {
    pub session: Arc<PersistentSession>,
    pub rx: mpsc::Receiver<SessionEvent>,
    pub replay: ReplaySlice,
    pub already_exited: bool,
    pub reattached: bool,
    pub clients: usize,
}

pub struct SessionStore {
    sessions: Mutex<HashMap<String, Arc<PersistentSession>>>,
    drain_grace: Duration,
    reap_grace: Duration,
}

impl SessionStore {
    pub fn new(drain_grace: Duration, reap_grace: Duration) -> Self {
        Self {
            sessions: Mutex::new(HashMap::new()),
            drain_grace,
            reap_grace,
        }
    }

    pub async fn attach_or_spawn(
        &self,
        id: &str,
        spec: ShellSpec,
        size: WinSize,
        after: u64,
        shutdown: watch::Receiver<bool>,
    ) -> Result<AttachedSession> {
        {
            let mut map = self.sessions.lock().unwrap();
            map.retain(|sid, s| {
                if s.is_expired() {
                    log::dim("expire", format_args!("{sid}"));
                    false
                } else {
                    true
                }
            });
            if let Some(existing) = map.get(id).cloned() {
                return Ok(existing.attach(after, size, true));
            }
            if map.len() >= MAX_SESSIONS {
                bail!("too many active persistent sessions (limit {MAX_SESSIONS})");
            }
        }

        let mut pty = tokio::task::spawn_blocking(move || PtySession::spawn(&spec, size))
            .await
            .context("spawn task panicked")??;

        let winner = {
            let mut map = self.sessions.lock().unwrap();
            if let Some(existing) = map.get(id).cloned() {
                // Another tab spawned this ID concurrently; drop our spare PTY outside the lock.
                Some(existing)
            } else {
                let session = PersistentSession::spawn(
                    id.to_owned(),
                    pty,
                    size,
                    self.drain_grace,
                    self.reap_grace,
                    shutdown,
                );
                map.insert(id.to_owned(), session.clone());
                return Ok(session.attach(after, size, false));
            }
        };

        // Reached only on concurrent spawn race: cleanly reap the unused PTY.
        pty.terminate(self.reap_grace).await;
        Ok(winner.unwrap().attach(after, size, true))
    }

    pub fn remove_if_exited(&self, id: &str, session: &Arc<PersistentSession>) {
        let mut map = self.sessions.lock().unwrap();
        if map
            .get(id)
            .is_some_and(|cur| Arc::ptr_eq(cur, session) && cur.is_exited())
        {
            map.remove(id);
        }
    }

    pub async fn shutdown_all(&self, limit: Duration) {
        let tasks: Vec<JoinHandle<()>> = {
            let mut map = self.sessions.lock().unwrap();
            map.drain().filter_map(|(_, s)| s.take_task()).collect()
        };
        let _ = tokio::time::timeout(limit, async {
            for task in tasks {
                let _ = task.await;
            }
        })
        .await;
    }
}

async fn pump_session(
    id: String,
    mut pty: PtySession,
    mut ctrl_rx: mpsc::UnboundedReceiver<SessionControl>,
    state: Arc<Mutex<SessionState>>,
    drain_grace: Duration,
    reap_grace: Duration,
    mut shutdown: watch::Receiver<bool>,
) {
    let mut exit_code: Option<u32> = None;
    let mut output_done = false;
    let drain_deadline = tokio::time::sleep(Duration::MAX);
    tokio::pin!(drain_deadline);

    loop {
        if let Some(code) = exit_code
            && output_done
        {
            if code == 0 {
                log::dim("exit", format_args!("{id} (code={code})"));
            } else {
                log::warn("exit", format_args!("{id} (code={code})"));
            }
            let mut st = state.lock().unwrap();
            st.exited = true;
            st.exited_at = Some(Instant::now());
            for client in st.clients.drain(..) {
                let _ = client.try_send(SessionEvent::Exited);
            }
            return;
        }
        tokio::select! {
            () = stopped(&mut shutdown) => {
                {
                    let mut st = state.lock().unwrap();
                    for client in st.clients.drain(..) {
                        let _ = client.try_send(SessionEvent::Shutdown);
                    }
                }
                pty.terminate(reap_grace).await;
                return;
            }

            chunk = pty.output.recv(), if !output_done => match chunk {
                Some(first) => {
                    let frame = coalesce(first, &mut pty.output);
                    let mut st = state.lock().unwrap();
                    st.ring.push(&frame);
                    st.clients.retain(|c| c.try_send(SessionEvent::Data(frame.clone())).is_ok());
                }
                None => output_done = true,
            },

            code = pty.exit.wait(), if exit_code.is_none() => {
                exit_code = Some(code);
                drain_deadline.as_mut().reset(tokio::time::Instant::now() + drain_grace);
            }

            () = &mut drain_deadline, if exit_code.is_some() && !output_done => {
                output_done = true;
            }

            Some(ctrl) = ctrl_rx.recv(), if exit_code.is_none() => match ctrl {
                SessionControl::Resize(size) => {
                    state.lock().unwrap().last_size = size;
                    let _ = pty.resize(size);
                }
                SessionControl::Sigwinch => pty.sigwinch(),
            }
        }
    }
}

async fn stopped(rx: &mut watch::Receiver<bool>) {
    let _ = rx.wait_for(|stop| *stop).await;
}

fn coalesce(first: Bytes, rx: &mut mpsc::Receiver<Bytes>) -> Bytes {
    let mut len = first.len();
    let mut chunks = Vec::new();
    while len < MAX_FRAME {
        let Ok(next) = rx.try_recv() else { break };
        len += next.len();
        chunks.push(next);
    }
    if chunks.is_empty() {
        return first;
    }
    let mut buf = BytesMut::with_capacity(len);
    buf.extend_from_slice(&first);
    for chunk in &chunks {
        buf.extend_from_slice(chunk);
    }
    buf.freeze()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_id_validation() {
        assert!(valid_session_id("a1b2c3"));
        assert!(valid_session_id("work_1-dev"));
        assert!(!valid_session_id(""));
        assert!(!valid_session_id("../etc"));
        assert!(!valid_session_id("has space"));
        assert!(!valid_session_id(&"a".repeat(65)));
    }

    #[test]
    fn replay_ring_slices_missed_bytes_and_signals_reset_on_wrap() {
        let mut ring = ReplayRing::new(10);
        ring.push(b"hello");
        ring.push(b"world");
        assert_eq!(ring.total, 10);

        // Fresh attach (after=0) gets full buffer without reset.
        let s0 = ring.slice_after(0);
        assert_eq!(
            (s0.offset, s0.reset, &s0.data[..]),
            (0, false, b"helloworld".as_slice())
        );

        // Partial reconnect (after=5) gets only missed bytes without reset.
        let s5 = ring.slice_after(5);
        assert_eq!(
            (s5.offset, s5.reset, &s5.data[..]),
            (5, false, b"world".as_slice())
        );

        // Up-to-date reconnect (after=10) gets empty replay without reset.
        let s10 = ring.slice_after(10);
        assert_eq!((s10.offset, s10.reset, s10.data.len()), (10, false, 0));

        // Wrap buffer past offset 5.
        ring.push(b"123456");
        assert_eq!(ring.total, 16);
        assert_eq!(ring.start_offset(), 6);

        // Client stuck at offset 5 fell behind -> reset=true + full ring.
        let stale = ring.slice_after(5);
        assert_eq!(
            (stale.offset, stale.reset, &stale.data[..]),
            (6, true, b"orld123456".as_slice())
        );

        // Client at offset 12 is still inside ring -> reset=false + tail.
        let ok = ring.slice_after(12);
        assert_eq!(
            (ok.offset, ok.reset, &ok.data[..]),
            (12, false, b"3456".as_slice())
        );
    }

    #[test]
    fn replay_ring_eviction_skips_split_utf8_continuation_bytes() {
        let mut ring = ReplayRing::new(5);
        // '中' is 3 bytes (e4 b8 ad); pushing "ab中cd" (7 bytes) evicts 2 bytes -> lands on 0xe4 (start).
        // Pushing "a中cde" (7 bytes) evicts 2 bytes -> lands on 0xb8 (continuation byte!).
        ring.push("a中cde".as_bytes());
        let s = ring.slice_after(0);
        assert_eq!(&s.data[..], b"cde");
        assert_eq!(s.offset, 4);
    }
}
