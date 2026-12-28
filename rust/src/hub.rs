use std::collections::VecDeque;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use crate::proto;

pub const MAX_CLIENTS: usize = 8;
pub const CLIENT_QUEUE_CAP: usize = 24;

struct QueueState {
    frames: VecDeque<Arc<[u8]>>,
    closed: bool,
    frames_dropped: u64,
}

pub struct ClientSlot {
    pub id: u64,
    pub addr: String,
    pub connected_at_ms: u64,
    queue: Mutex<QueueState>,
    cv: Condvar,
    frames_sent: AtomicU64,
    active: AtomicBool,
}

impl ClientSlot {
    fn new(id: u64, addr: String, connected_at_ms: u64) -> Self {
        Self {
            id,
            addr,
            connected_at_ms,
            queue: Mutex::new(QueueState {
                frames: VecDeque::with_capacity(CLIENT_QUEUE_CAP),
                closed: false,
                frames_dropped: 0,
            }),
            cv: Condvar::new(),
            frames_sent: AtomicU64::new(0),
            active: AtomicBool::new(true),
        }
    }

    /// Pushes a frame into this client's bounded queue.
    /// Drops the oldest frame if the queue is already at capacity (24 frames)
    /// so slow listeners never block the host audio thread or other clients.
    pub fn push_frame(&self, frame: Arc<[u8]>) {
        let mut st = match self.queue.lock() {
            Ok(g) => g,
            Err(e) => e.into_inner(),
        };
        if st.closed {
            return;
        }
        if st.frames.len() >= CLIENT_QUEUE_CAP {
            st.frames.pop_front();
            st.frames_dropped = st.frames_dropped.saturating_add(1);
        }
        st.frames.push_back(frame);
        self.cv.notify_one();
    }

    /// Blocks until a frame is available, `timeout` elapses, or the slot is closed.
    /// Returns `Some(frame)` when a frame is popped, `None` on timeout (if still open),
    /// or `Err(())` when the slot has been closed.
    pub fn pop_frame_wait(&self, timeout: Duration) -> Result<Option<Arc<[u8]>>, ()> {
        let mut st = match self.queue.lock() {
            Ok(g) => g,
            Err(e) => e.into_inner(),
        };
        if let Some(frame) = st.frames.pop_front() {
            return Ok(Some(frame));
        }
        if st.closed {
            return Err(());
        }
        let (mut st, _) = match self.cv.wait_timeout(st, timeout) {
            Ok(res) => res,
            Err(e) => e.into_inner(),
        };
        if let Some(frame) = st.frames.pop_front() {
            Ok(Some(frame))
        } else if st.closed {
            Err(())
        } else {
            Ok(None)
        }
    }

    #[inline]
    pub fn mark_sent(&self) {
        self.frames_sent.fetch_add(1, Ordering::Relaxed);
    }

    #[inline]
    pub fn is_closed(&self) -> bool {
        let st = match self.queue.lock() {
            Ok(g) => g,
            Err(e) => e.into_inner(),
        };
        st.closed
    }

    pub fn close(&self) {
        self.active.store(false, Ordering::Release);
        let mut st = match self.queue.lock() {
            Ok(g) => g,
            Err(e) => e.into_inner(),
        };
        st.closed = true;
        st.frames.clear();
        self.cv.notify_all();
    }

    pub fn snapshot_stats(&self) -> ClientStats {
        let (queue_len, frames_dropped) = {
            let st = match self.queue.lock() {
                Ok(g) => g,
                Err(e) => e.into_inner(),
            };
            (st.frames.len(), st.frames_dropped)
        };
        ClientStats {
            id: self.id,
            addr: self.addr.clone(),
            connected_at_ms: self.connected_at_ms,
            frames_sent: self.frames_sent.load(Ordering::Relaxed),
            frames_dropped,
            queue_len,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ClientStats {
    pub id: u64,
    pub addr: String,
    pub connected_at_ms: u64,
    pub frames_sent: u64,
    pub frames_dropped: u64,
    pub queue_len: usize,
}

#[derive(Debug, Clone)]
pub struct HubStats {
    pub connected_count: usize,
    pub total_frames_pushed: u64,
    pub total_bytes_pushed: u64,
    pub sample_rate: u32,
    pub channels: u8,
    pub clients: Vec<ClientStats>,
}

pub struct BroadcastHub {
    sample_rate: u32,
    channels: u8,
    clients: Mutex<Vec<Arc<ClientSlot>>>,
    connected_count: AtomicUsize,
    next_client_id: AtomicU64,
    next_seq: AtomicU64,
    total_frames_pushed: AtomicU64,
    total_bytes_pushed: AtomicU64,
}

impl BroadcastHub {
    pub fn new(sample_rate: u32, channels: u8) -> Self {
        Self {
            sample_rate,
            channels,
            clients: Mutex::new(Vec::with_capacity(MAX_CLIENTS)),
            connected_count: AtomicUsize::new(0),
            next_client_id: AtomicU64::new(1),
            next_seq: AtomicU64::new(1),
            total_frames_pushed: AtomicU64::new(0),
            total_bytes_pushed: AtomicU64::new(0),
        }
    }

    #[inline]
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    #[inline]
    pub fn channels(&self) -> u8 {
        self.channels
    }

    #[inline]
    pub fn connected_count(&self) -> usize {
        self.connected_count.load(Ordering::Acquire)
    }

    #[inline]
    pub fn total_frames_pushed(&self) -> u64 {
        self.total_frames_pushed.load(Ordering::Relaxed)
    }

    #[inline]
    pub fn total_bytes_pushed(&self) -> u64 {
        self.total_bytes_pushed.load(Ordering::Relaxed)
    }

    /// Registers a new listener if fewer than `MAX_CLIENTS` (8) are currently connected.
    pub fn try_register(&self, addr: impl Into<String>) -> Option<Arc<ClientSlot>> {
        let mut list = match self.clients.lock() {
            Ok(g) => g,
            Err(e) => e.into_inner(),
        };
        if list.len() >= MAX_CLIENTS {
            return None;
        }
        let id = self.next_client_id.fetch_add(1, Ordering::Relaxed);
        let slot = Arc::new(ClientSlot::new(id, addr.into(), proto::now_epoch_ms()));
        list.push(Arc::clone(&slot));
        self.connected_count.store(list.len(), Ordering::Release);
        Some(slot)
    }

    /// Removes and closes a listener by `id`.
    pub fn unregister(&self, id: u64) {
        let removed = {
            let mut list = match self.clients.lock() {
                Ok(g) => g,
                Err(e) => e.into_inner(),
            };
            let pos = list.iter().position(|c| c.id == id);
            let slot = pos.map(|i| list.swap_remove(i));
            self.connected_count.store(list.len(), Ordering::Release);
            slot
        };
        if let Some(slot) = removed {
            slot.close();
        }
    }

    /// Closes and disconnects all currently connected listeners.
    pub fn close_all(&self) {
        let drained = {
            let mut list = match self.clients.lock() {
                Ok(g) => g,
                Err(e) => e.into_inner(),
            };
            self.connected_count.store(0, Ordering::Release);
            std::mem::take(&mut *list)
        };
        for slot in drained {
            slot.close();
        }
    }

    /// Encodes one PCM16 LE frame into a shared WebSocket binary frame and broadcasts it
    /// to all connected listeners without allocating per client.
    pub fn push_audio_frame(&self, pcm_bytes: &[u8], timestamp_ms: u64) {
        let seq = self.next_seq.fetch_add(1, Ordering::Relaxed) as u32;
        self.total_frames_pushed.fetch_add(1, Ordering::Relaxed);
        self.total_bytes_pushed
            .fetch_add(pcm_bytes.len() as u64, Ordering::Relaxed);

        // Fast-path: avoid framing if no listeners are connected.
        if self.connected_count() == 0 {
            return;
        }

        let ws_frame: Arc<[u8]> = Arc::from(proto::build_audio_ws_frame(
            seq,
            timestamp_ms,
            self.sample_rate,
            self.channels,
            pcm_bytes,
        ));
        self.broadcast_arc(ws_frame);
    }

    /// Broadcasts a pre-built `Arc<[u8]>` frame to all active listeners.
    pub fn broadcast_arc(&self, frame: Arc<[u8]>) {
        // Clone the small list (<= 8 Arcs) and release the hub lock immediately
        // so individual client queue locks are never nested under the hub lock.
        let snapshot: Vec<Arc<ClientSlot>> = {
            let list = match self.clients.lock() {
                Ok(g) => g,
                Err(e) => e.into_inner(),
            };
            list.iter().cloned().collect()
        };
        for client in snapshot {
            client.push_frame(Arc::clone(&frame));
        }
    }

    pub fn snapshot_stats(&self) -> HubStats {
        let snapshot: Vec<Arc<ClientSlot>> = {
            let list = match self.clients.lock() {
                Ok(g) => g,
                Err(e) => e.into_inner(),
            };
            list.iter().cloned().collect()
        };
        let clients: Vec<ClientStats> = snapshot.iter().map(|c| c.snapshot_stats()).collect();
        HubStats {
            connected_count: clients.len(),
            total_frames_pushed: self.total_frames_pushed(),
            total_bytes_pushed: self.total_bytes_pushed(),
            sample_rate: self.sample_rate,
            channels: self.channels,
            clients,
        }
    }

    pub fn stats_json(&self) -> String {
        let st = self.snapshot_stats();
        let mut out = String::with_capacity(192 + st.clients.len() * 96);
        let _ = write!(
            out,
            "{{\"connected\":{},\"maxClients\":{},\"sampleRate\":{},\"channels\":{},\"totalFrames\":{},\"totalBytes\":{},\"clients\":[",
            st.connected_count,
            MAX_CLIENTS,
            st.sample_rate,
            st.channels,
            st.total_frames_pushed,
            st.total_bytes_pushed
        );
        for (idx, c) in st.clients.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            out.push_str("{\"id\":");
            let _ = write!(out, "{}", c.id);
            out.push_str(",\"addr\":\"");
            push_json_escaped(&mut out, &c.addr);
            let _ = write!(
                out,
                "\",\"connectedAtMs\":{},\"framesSent\":{},\"framesDropped\":{},\"queueLen\":{}}}",
                c.connected_at_ms, c.frames_sent, c.frames_dropped, c.queue_len
            );
        }
        out.push_str("]}");
        out
    }
}

fn push_json_escaped(out: &mut String, s: &str) {
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::thread;

    #[test]
    fn max_clients_enforced_and_unregister_frees_slot() {
        let hub = BroadcastHub::new(48_000, 2);
        let mut slots = Vec::new();
        for i in 0..MAX_CLIENTS {
            let slot = hub
                .try_register(format!("192.168.43.{}:1234", 10 + i))
                .expect("should allow up to 8 clients");
            slots.push(slot);
        }
        assert_eq!(hub.connected_count(), MAX_CLIENTS);
        assert!(hub.try_register("192.168.43.99:1234").is_none());

        let freed_id = slots[0].id;
        hub.unregister(freed_id);
        assert_eq!(hub.connected_count(), MAX_CLIENTS - 1);
        assert!(hub.try_register("192.168.43.99:1234").is_some());
        assert_eq!(hub.connected_count(), MAX_CLIENTS);
    }

    #[test]
    fn slow_consumer_drops_oldest_without_blocking_fast_consumers() {
        use std::sync::Barrier;

        let hub = Arc::new(BroadcastHub::new(48_000, 1));
        let slow = hub.try_register("slow:1").unwrap();
        let mut fast_clients = Vec::new();
        for i in 0..4 {
            fast_clients.push(hub.try_register(format!("fast:{i}")).unwrap());
        }

        let total_frames = 60usize;
        let ready = Arc::new(Barrier::new(fast_clients.len() + 1));
        let handles: Vec<_> = fast_clients
            .into_iter()
            .map(|c| {
                let b = Arc::clone(&ready);
                thread::spawn(move || {
                    b.wait();
                    let mut received_seqs = Vec::with_capacity(total_frames);
                    while received_seqs.len() < total_frames {
                        match c.pop_frame_wait(Duration::from_secs(2)) {
                            Ok(Some(raw)) => {
                                let ws = proto::read_ws_frame(&mut Cursor::new(&*raw), 4096).unwrap();
                                let seq = u32::from_le_bytes(ws.payload[1..5].try_into().unwrap());
                                received_seqs.push(seq);
                                c.mark_sent();
                            }
                            Ok(None) => panic!("timed out waiting for frame"),
                            Err(()) => break,
                        }
                    }
                    received_seqs
                })
            })
            .collect();

        ready.wait();
        // Push 60 frames paced at ~1ms while `slow` never reads anything.
        for i in 0..total_frames {
            let pcm = [(i & 0xFF) as u8; 32];
            hub.push_audio_frame(&pcm, 1000 + i as u64);
            thread::sleep(Duration::from_millis(1));
        }

        for h in handles {
            let seqs = h.join().unwrap();
            assert_eq!(seqs.len(), total_frames);
            assert_eq!(seqs[0], 1);
            assert_eq!(seqs[total_frames - 1], total_frames as u32);
        }

        // Slow client kept exactly the newest CLIENT_QUEUE_CAP (24) frames and dropped 36.
        let slow_stats = slow.snapshot_stats();
        assert_eq!(slow_stats.queue_len, CLIENT_QUEUE_CAP);
        assert_eq!(slow_stats.frames_dropped, (total_frames - CLIENT_QUEUE_CAP) as u64);

        let mut slow_seqs = Vec::new();
        while let Ok(Some(raw)) = slow.pop_frame_wait(Duration::from_millis(1)) {
            let ws = proto::read_ws_frame(&mut Cursor::new(&*raw), 4096).unwrap();
            slow_seqs.push(u32::from_le_bytes(ws.payload[1..5].try_into().unwrap()));
        }
        assert_eq!(slow_seqs.len(), CLIENT_QUEUE_CAP);
        assert_eq!(slow_seqs[0], (total_frames - CLIENT_QUEUE_CAP + 1) as u32);
        assert_eq!(slow_seqs[CLIENT_QUEUE_CAP - 1], total_frames as u32);
    }

    #[test]
    fn stats_json_is_valid_structure() {
        let hub = BroadcastHub::new(44_100, 2);
        let c = hub.try_register("10.0.0.2:5555").unwrap();
        hub.push_audio_frame(&[0u8; 64], 12345);
        c.mark_sent();
        let json = hub.stats_json();
        assert!(json.contains("\"connected\":1"));
        assert!(json.contains("\"sampleRate\":44100"));
        assert!(json.contains("\"channels\":2"));
        assert!(json.contains("\"totalFrames\":1"));
        assert!(json.contains("\"totalBytes\":64"));
        assert!(json.contains("\"addr\":\"10.0.0.2:5555\""));
    }
}
