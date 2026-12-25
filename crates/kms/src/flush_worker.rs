//! Dedicated non-blocking background flush worker separating SPI `DIRTYFB` ioctl latency
//! from the KRui reactive event/render thread.

use crate::drm_sink::{encode_damage_rect, DrmPixelFormat, DrmPresentSink};
use krui_style::DamageRect;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Instant;

struct PendingFrame {
    fb_w: u32,
    fb_h: u32,
    rgba8: Vec<u8>,
    commits: Vec<DamageRect>,
    seq: u64,
}

struct SharedState {
    pending: Option<PendingFrame>,
    uncommitted_rects: Vec<DamageRect>,
    recycled_rgba: Vec<u8>,
    last_completed_seq: u64,
    last_flush_us: u64,
    total_commits: u64,
    last_error: Option<String>,
    shutdown: bool,
}

/// Statistics snapshot reported by [`FlushWorker`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FlushWorkerStats {
    /// Highest frame sequence number completed on the background thread.
    pub completed_seq: u64,
    /// Total number of `DIRTYFB` commit calls flushed across all frames.
    pub total_commits: u64,
    /// Elapsed microseconds measured for the most recent SPI/DRM commit pass.
    pub last_flush_us: u64,
}

/// Non-blocking SPI/DRM flush worker that coalesces superseded frames under heavy load.
pub struct FlushWorker {
    shared: Arc<(Mutex<SharedState>, Condvar)>,
    next_seq: u64,
    handle: Option<JoinHandle<()>>,
}

impl FlushWorker {
    /// Spawns a dedicated flush thread owning `sink` and `format`.
    pub fn spawn<S>(mut sink: S, format: DrmPixelFormat) -> std::io::Result<Self>
    where
        S: DrmPresentSink + Send + 'static,
    {
        let shared = Arc::new((
            Mutex::new(SharedState {
                pending: None,
                uncommitted_rects: Vec::new(),
                recycled_rgba: Vec::new(),
                last_completed_seq: 0,
                last_flush_us: 0,
                total_commits: 0,
                last_error: None,
                shutdown: false,
            }),
            Condvar::new(),
        ));
        let worker_shared = Arc::clone(&shared);
        let handle = thread::Builder::new()
            .name("krui-kms-flush".to_string())
            .spawn(move || run_worker_loop(&worker_shared, &mut sink, format))?;
        Ok(Self {
            shared,
            next_seq: 0,
            handle: Some(handle),
        })
    }

    /// Queues a frame snapshot for non-blocking background submission, returning its sequence id.
    ///
    /// If the worker is still flushing a previous frame, pending commit rects are unioned/appended
    /// and the latest framebuffer replaces the older unconsumed snapshot without blocking UI work.
    pub fn submit_frame(
        &mut self,
        rgba8: &[u8],
        fb_w: u32,
        fb_h: u32,
        commits: &[DamageRect],
    ) -> u64 {
        if commits.is_empty() {
            return 0;
        }
        self.next_seq += 1;
        let seq = self.next_seq;
        let (lock, cvar) = &*self.shared;
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut buf = if let Some(prev) = guard.pending.take() {
            let mut combined = std::mem::take(&mut guard.uncommitted_rects);
            combined.extend(prev.commits);
            combined.extend_from_slice(commits);
            let merged = crate::commit_planner::plan_dirtyfb_commits(
                &combined,
                fb_w,
                fb_h,
                crate::commit_planner::UNION_BLOAT_SPLIT_RATIO_X10,
            )
            .commits;
            let mut reusable = prev.rgba8;
            reusable.clear();
            reusable.extend_from_slice(rgba8);
            guard.pending = Some(PendingFrame {
                fb_w,
                fb_h,
                rgba8: reusable,
                commits: merged,
                seq,
            });
            cvar.notify_one();
            return seq;
        } else {
            std::mem::take(&mut guard.recycled_rgba)
        };
        let mut combined = std::mem::take(&mut guard.uncommitted_rects);
        combined.extend_from_slice(commits);
        buf.clear();
        buf.extend_from_slice(rgba8);
        guard.pending = Some(PendingFrame {
            fb_w,
            fb_h,
            rgba8: buf,
            commits: combined,
            seq,
        });
        cvar.notify_one();
        seq
    }

    /// Waits until all queued frames up to `target_seq` have finished flushing.
    pub fn wait_until_flushed(&self, target_seq: u64) -> FlushWorkerStats {
        let (lock, cvar) = &*self.shared;
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        while guard.last_completed_seq < target_seq && !guard.shutdown {
            guard = cvar.wait(guard).unwrap_or_else(|e| e.into_inner());
        }
        FlushWorkerStats {
            completed_seq: guard.last_completed_seq,
            total_commits: guard.total_commits,
            last_flush_us: guard.last_flush_us,
        }
    }

    /// Returns the most recent sink error, if any occurred on the background thread.
    pub fn last_error(&self) -> Option<String> {
        let (lock, _) = &*self.shared;
        lock.lock()
            .unwrap_or_else(|e| e.into_inner())
            .last_error
            .clone()
    }
}

impl Drop for FlushWorker {
    fn drop(&mut self) {
        {
            let (lock, cvar) = &*self.shared;
            let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            guard.shutdown = true;
            cvar.notify_all();
        }
        if let Some(handle) = self.handle.take() {
            drop(handle.join());
        }
    }
}

fn run_worker_loop<S: DrmPresentSink>(
    shared: &Arc<(Mutex<SharedState>, Condvar)>,
    sink: &mut S,
    format: DrmPixelFormat,
) {
    struct ShutdownGuard<'a>(&'a (Mutex<SharedState>, Condvar));
    impl Drop for ShutdownGuard<'_> {
        fn drop(&mut self) {
            let (lock, cvar) = self.0;
            let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            guard.shutdown = true;
            cvar.notify_all();
        }
    }
    let _shutdown_guard = ShutdownGuard(shared);
    let (lock, cvar) = &**shared;
    let mut scratch = Vec::new();
    loop {
        let frame = {
            let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            while guard.pending.is_none() && !guard.shutdown {
                guard = cvar.wait(guard).unwrap_or_else(|e| e.into_inner());
            }
            if guard.shutdown && guard.pending.is_none() {
                break;
            }
            guard.pending.take()
        };
        let Some(frame) = frame else { continue };
        let start = Instant::now();
        let mut ok_commits = 0_u64;
        let mut failed: Option<(usize, String)> = None;
        for (idx, rect) in frame.commits.iter().enumerate() {
            let written = encode_damage_rect(
                &frame.rgba8,
                frame.fb_w,
                frame.fb_h,
                *rect,
                format,
                &mut scratch,
            );
            if let Err(err) = sink.commit_damage(*rect, format, &scratch[..written]) {
                failed = Some((idx, err));
                break;
            }
            ok_commits += 1;
        }
        let elapsed_us = start.elapsed().as_micros() as u64;
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        guard.recycled_rgba = frame.rgba8;
        guard.last_flush_us = elapsed_us;
        guard.total_commits = guard.total_commits.saturating_add(ok_commits);
        if let Some((idx, err)) = failed {
            let remaining = &frame.commits[idx..];
            if let Some(next) = guard.pending.as_mut() {
                next.commits.splice(0..0, remaining.iter().copied());
            } else {
                guard.uncommitted_rects.extend_from_slice(remaining);
            }
            guard.last_error = Some(err);
        } else {
            guard.last_completed_seq = guard.last_completed_seq.max(frame.seq);
        }
        cvar.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    struct FailSecondSink {
        calls: u32,
        committed: Arc<Mutex<Vec<DamageRect>>>,
        fail_tx: mpsc::SyncSender<()>,
    }

    impl DrmPresentSink for FailSecondSink {
        fn commit_damage(
            &mut self,
            rect: DamageRect,
            _format: DrmPixelFormat,
            _encoded_rect_bytes: &[u8],
        ) -> Result<(), String> {
            self.calls += 1;
            if self.calls == 2 {
                self.fail_tx.send(()).expect("receiver waiting");
                return Err("transient SPI error".into());
            }
            self.committed
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(rect);
            Ok(())
        }
    }

    #[test]
    fn partial_commit_failure_preserves_seq_and_requeues_remaining_rects() {
        let committed = Arc::new(Mutex::new(Vec::new()));
        let (fail_tx, fail_rx) = mpsc::sync_channel(1);
        let sink = FailSecondSink {
            calls: 0,
            committed: Arc::clone(&committed),
            fail_tx,
        };
        let mut worker = FlushWorker::spawn(sink, DrmPixelFormat::Rgb565).expect("spawn worker");
        let fb = vec![0_u8; 32 * 32 * 4];
        let r_a = DamageRect::new(0, 0, 4, 4);
        let r_b = DamageRect::new(8, 0, 4, 4);
        let r_c = DamageRect::new(16, 0, 4, 4);

        let seq1 = worker.submit_frame(&fb, 32, 32, &[r_a, r_b]);
        assert_eq!(seq1, 1);
        fail_rx.recv().expect("second commit failure signal");
        let err_seen = {
            let (lock, cvar) = &*worker.shared;
            let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
            while g.last_error.is_none() {
                g = cvar.wait(g).unwrap_or_else(|e| e.into_inner());
            }
            assert_eq!(g.last_completed_seq, 0);
            g.last_error.clone()
        };
        assert!(err_seen.is_some());

        let seq2 = worker.submit_frame(&fb, 32, 32, &[r_c]);
        let stats = worker.wait_until_flushed(seq2);
        assert_eq!(stats.completed_seq, 2);
        let done = committed.lock().unwrap_or_else(|e| e.into_inner()).clone();
        assert_eq!(done, vec![r_a, r_b, r_c]);
    }
}
