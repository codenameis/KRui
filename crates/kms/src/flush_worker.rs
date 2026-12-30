//! Dedicated non-blocking background flush worker separating SPI `DIRTYFB` ioctl latency
//! from the KRui reactive event/render thread.

use crate::drm_sink::{
    DrmPixelFormat, DrmPresentSink, encode_damage_rect, encode_packed_damage_rect,
};
use krui_ui_types::DamageRect;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Instant;

const PACKED_TILE_MAX_COVERAGE_PCT: u64 = 65;

enum PendingPixels {
    FullFrame,
    PackedTiles(Vec<(DamageRect, usize, usize)>),
}

struct PendingFrame {
    fb_w: u32,
    fb_h: u32,
    rgba8: Vec<u8>,
    pixels: PendingPixels,
    commits: Vec<DamageRect>,
    seq: u64,
}

fn fill_pending_pixels(
    rgba8: &[u8],
    fb_w: u32,
    fb_h: u32,
    commits: &[DamageRect],
    dst: &mut Vec<u8>,
) -> PendingPixels {
    dst.clear();
    let fb_area = u64::from(fb_w).saturating_mul(u64::from(fb_h));
    let dmg_area: u64 = commits.iter().map(|r| r.clamp_to(fb_w, fb_h).area()).sum();
    let fb_bytes = (fb_w as usize)
        .checked_mul(fb_h as usize)
        .and_then(|px| px.checked_mul(4));
    let can_pack = fb_area > 0
        && dmg_area > 0
        && dmg_area.saturating_mul(100) < fb_area.saturating_mul(PACKED_TILE_MAX_COVERAGE_PCT)
        && fb_bytes.is_some_and(|len| rgba8.len() >= len);
    if !can_pack {
        dst.extend_from_slice(rgba8);
        return PendingPixels::FullFrame;
    }
    let fb_stride = fb_w as usize * 4;
    let mut slices = Vec::with_capacity(commits.len());
    for &raw in commits {
        let r = raw.clamp_to(fb_w, fb_h);
        if r.is_empty() {
            continue;
        }
        let offset = dst.len();
        let row_bytes = r.width as usize * 4;
        dst.reserve(row_bytes.saturating_mul(r.height as usize));
        for row in r.y..r.bottom() {
            let s = row as usize * fb_stride + r.x as usize * 4;
            dst.extend_from_slice(&rgba8[s..s + row_bytes]);
        }
        slices.push((r, offset, dst.len() - offset));
    }
    PendingPixels::PackedTiles(slices)
}

struct SharedState {
    pending: Option<PendingFrame>,
    uncommitted_rects: Vec<DamageRect>,
    uncommitted_fb: Option<(u32, u32)>,
    recycled_rgba: Vec<u8>,
    last_completed_seq: u64,
    last_attempted_seq: u64,
    recovery_seq: u64,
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
                uncommitted_fb: None,
                recycled_rgba: Vec::new(),
                last_completed_seq: 0,
                last_attempted_seq: 0,
                recovery_seq: 0,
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
        if commits.is_empty() || fb_w == 0 || fb_h == 0 {
            return 0;
        }
        let (lock, cvar) = &*self.shared;
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        if guard.shutdown {
            return 0;
        }
        self.next_seq += 1;
        let seq = self.next_seq;
        let prev_uncommitted_fb = guard.uncommitted_fb.take();
        let uncommitted_mismatch = prev_uncommitted_fb.is_some_and(|sz| sz != (fb_w, fb_h));
        let mut buf = if let Some(prev) = guard.pending.take() {
            let merged = if prev.fb_w != fb_w || prev.fb_h != fb_h || uncommitted_mismatch {
                guard.uncommitted_rects.clear();
                vec![DamageRect::new(0, 0, fb_w, fb_h)]
            } else {
                let mut combined = std::mem::take(&mut guard.uncommitted_rects);
                combined.extend(prev.commits);
                combined.extend_from_slice(commits);
                crate::commit_planner::plan_dirtyfb_commits(
                    &combined,
                    fb_w,
                    fb_h,
                    crate::commit_planner::UNION_BLOAT_SPLIT_RATIO_X10,
                )
                .commits
            };
            let mut reusable = prev.rgba8;
            let pixels = fill_pending_pixels(rgba8, fb_w, fb_h, &merged, &mut reusable);
            if guard.recovery_seq == u64::MAX || guard.recovery_seq == prev.seq {
                guard.recovery_seq = seq;
            }
            guard.pending = Some(PendingFrame {
                fb_w,
                fb_h,
                rgba8: reusable,
                pixels,
                commits: merged,
                seq,
            });
            cvar.notify_one();
            return seq;
        } else {
            std::mem::take(&mut guard.recycled_rgba)
        };
        let normalized = resolve_fresh_commits(
            &mut guard.uncommitted_rects,
            commits,
            (fb_w, fb_h),
            uncommitted_mismatch,
        );
        if guard.recovery_seq == u64::MAX {
            guard.recovery_seq = seq;
        }
        let pixels = fill_pending_pixels(rgba8, fb_w, fb_h, &normalized, &mut buf);
        guard.pending = Some(PendingFrame {
            fb_w,
            fb_h,
            rgba8: buf,
            pixels,
            commits: normalized,
            seq,
        });
        cvar.notify_one();
        seq
    }

    /// Waits until all queued frames up to `target_seq` have been attempted on the worker.
    pub fn wait_until_flushed(&self, target_seq: u64) -> FlushWorkerStats {
        let (lock, cvar) = &*self.shared;
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        while guard.last_attempted_seq < target_seq && !guard.shutdown {
            guard = cvar.wait(guard).unwrap_or_else(|e| e.into_inner());
        }
        FlushWorkerStats {
            completed_seq: guard.last_completed_seq,
            total_commits: guard.total_commits,
            last_flush_us: guard.last_flush_us,
        }
    }

    /// Waits until `target_seq` is attempted, returning `Err` if the sink failed or shut down.
    pub fn try_wait_until_flushed(&self, target_seq: u64) -> Result<FlushWorkerStats, String> {
        let (lock, cvar) = &*self.shared;
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        while guard.last_attempted_seq < target_seq && !guard.shutdown {
            guard = cvar.wait(guard).unwrap_or_else(|e| e.into_inner());
        }
        if guard.last_completed_seq < target_seq {
            let msg = guard
                .last_error
                .clone()
                .unwrap_or_else(|| "flush worker shut down before completing frame".to_string());
            return Err(msg);
        }
        Ok(FlushWorkerStats {
            completed_seq: guard.last_completed_seq,
            total_commits: guard.total_commits,
            last_flush_us: guard.last_flush_us,
        })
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
        let (ok_commits, failed) = flush_frame_commits(&frame, sink, format, &mut scratch);
        let elapsed_us = start.elapsed().as_micros() as u64;
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        guard.recycled_rgba = frame.rgba8;
        guard.last_flush_us = elapsed_us;
        guard.total_commits = guard.total_commits.saturating_add(ok_commits);
        guard.last_attempted_seq = guard.last_attempted_seq.max(frame.seq);
        if let Some((idx, err)) = failed {
            record_flush_failure(
                &mut guard,
                &frame.commits[idx..],
                (frame.fb_w, frame.fb_h),
                err,
            );
        } else if frame.seq >= guard.recovery_seq
            && guard.uncommitted_rects.is_empty()
            && (ok_commits > 0 || guard.last_error.is_none())
        {
            guard.recovery_seq = 0;
            guard.last_error = None;
            guard.last_completed_seq = guard.last_completed_seq.max(frame.seq);
        }
        cvar.notify_all();
    }
}

fn flush_frame_commits<S: DrmPresentSink>(
    frame: &PendingFrame,
    sink: &mut S,
    format: DrmPixelFormat,
    scratch: &mut Vec<u8>,
) -> (u64, Option<(usize, String)>) {
    let mut ok_commits = 0_u64;
    match &frame.pixels {
        PendingPixels::FullFrame => {
            let expected = (frame.fb_w as usize)
                .checked_mul(frame.fb_h as usize)
                .and_then(|px| px.checked_mul(4));
            if expected.is_none_or(|len| frame.rgba8.len() < len) {
                return (0, Some((0, "truncated or overflowing framebuffer".into())));
            }
            for (idx, rect) in frame.commits.iter().enumerate() {
                let written = encode_damage_rect(
                    &frame.rgba8,
                    frame.fb_w,
                    frame.fb_h,
                    *rect,
                    format,
                    scratch,
                );
                if written == 0 && !rect.clamp_to(frame.fb_w, frame.fb_h).is_empty() {
                    return (ok_commits, Some((idx, "empty encoded damage rect".into())));
                }
                if let Err(err) = sink.commit_damage(*rect, format, &scratch[..written]) {
                    return (ok_commits, Some((idx, err)));
                }
                ok_commits += 1;
            }
        }
        PendingPixels::PackedTiles(slices) => {
            for (idx, &(rect, offset, len)) in slices.iter().enumerate() {
                let Some(tile_bytes) = frame.rgba8.get(offset..offset + len) else {
                    return (
                        ok_commits,
                        Some((idx, "truncated packed tile slice".into())),
                    );
                };
                let written = encode_packed_damage_rect(tile_bytes, rect, format, scratch);
                if written == 0 && !rect.is_empty() {
                    return (ok_commits, Some((idx, "empty encoded damage rect".into())));
                }
                if let Err(err) = sink.commit_damage(rect, format, &scratch[..written]) {
                    return (ok_commits, Some((idx, err)));
                }
                ok_commits += 1;
            }
        }
    }
    (ok_commits, None)
}

fn resolve_fresh_commits(
    uncommitted: &mut Vec<DamageRect>,
    incoming: &[DamageRect],
    fb_size: (u32, u32),
    mismatch: bool,
) -> Vec<DamageRect> {
    if mismatch {
        uncommitted.clear();
        return vec![DamageRect::new(0, 0, fb_size.0, fb_size.1)];
    }
    let mut combined = std::mem::take(uncommitted);
    combined.extend_from_slice(incoming);
    let mut clamped: Vec<DamageRect> = combined
        .into_iter()
        .map(|r| r.clamp_to(fb_size.0, fb_size.1))
        .filter(|r| !r.is_empty())
        .collect();
    if clamped.len() > crate::commit_planner::MAX_DIRTYFB_CLUSTERS {
        clamped = crate::commit_planner::plan_dirtyfb_commits(
            &clamped,
            fb_size.0,
            fb_size.1,
            crate::commit_planner::UNION_BLOAT_SPLIT_RATIO_X10,
        )
        .commits;
    }
    clamped
}

fn record_flush_failure(
    guard: &mut SharedState,
    remaining: &[DamageRect],
    (fb_w, fb_h): (u32, u32),
    err: String,
) {
    if let Some(next) = guard.pending.as_mut()
        && matches!(next.pixels, PendingPixels::FullFrame)
    {
        if next.fb_w != fb_w || next.fb_h != fb_h {
            next.commits = vec![DamageRect::new(0, 0, next.fb_w, next.fb_h)];
        } else {
            let mut combined = remaining.to_vec();
            combined.append(&mut next.commits);
            next.commits = crate::commit_planner::plan_dirtyfb_commits(
                &combined,
                next.fb_w,
                next.fb_h,
                crate::commit_planner::UNION_BLOAT_SPLIT_RATIO_X10,
            )
            .commits;
        }
        guard.recovery_seq = next.seq;
    } else {
        let mismatch = guard.uncommitted_fb.is_some_and(|sz| sz != (fb_w, fb_h));
        guard.uncommitted_rects = if mismatch {
            vec![DamageRect::new(0, 0, fb_w, fb_h)]
        } else {
            let mut combined = std::mem::take(&mut guard.uncommitted_rects);
            combined.extend_from_slice(remaining);
            crate::commit_planner::plan_dirtyfb_commits(
                &combined,
                fb_w,
                fb_h,
                crate::commit_planner::UNION_BLOAT_SPLIT_RATIO_X10,
            )
            .commits
        };
        guard.uncommitted_fb = Some((fb_w, fb_h));
        guard.recovery_seq = u64::MAX;
    }
    guard.last_error = Some(err);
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
    fn truncated_framebuffer_fails_without_committing_empty_payload() {
        let committed = Arc::new(Mutex::new(Vec::new()));
        let (fail_tx, _fail_rx) = mpsc::sync_channel(1);
        let sink = FailSecondSink {
            calls: 0,
            committed: Arc::clone(&committed),
            fail_tx,
        };
        let mut worker = FlushWorker::spawn(sink, DrmPixelFormat::Rgb565).expect("spawn worker");
        let seq = worker.submit_frame(&[0_u8; 4], 4, 4, &[DamageRect::new(0, 0, 2, 2)]);
        assert!(worker.try_wait_until_flushed(seq).is_err());
        assert!(
            committed
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_empty()
        );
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

    struct AlwaysFailSink;

    impl DrmPresentSink for AlwaysFailSink {
        fn commit_damage(
            &mut self,
            _rect: DamageRect,
            _format: DrmPixelFormat,
            _encoded_rect_bytes: &[u8],
        ) -> Result<(), String> {
            Err("device disconnected".into())
        }
    }

    #[test]
    fn persistent_sink_error_wakes_waiters_and_bounds_uncommitted_rects() {
        let mut worker =
            FlushWorker::spawn(AlwaysFailSink, DrmPixelFormat::Rgb565).expect("spawn worker");
        let fb = vec![0_u8; 32 * 32 * 4];
        let mut last_seq = 0;
        for i in 0..8_u32 {
            let r = DamageRect::new((i * 2) % 24, 0, 4, 4);
            last_seq = worker.submit_frame(&fb, 32, 32, &[r]);
            assert!(worker.try_wait_until_flushed(last_seq).is_err());
        }
        let stats = worker.wait_until_flushed(last_seq);
        assert_eq!(stats.completed_seq, 0);
        let len = worker
            .shared
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .uncommitted_rects
            .len();
        assert!(len <= 4, "expected bounded uncommitted_rects, got {len}");
    }

    struct FlakyRecoverSink {
        should_fail: bool,
    }

    impl DrmPresentSink for FlakyRecoverSink {
        fn commit_damage(
            &mut self,
            _rect: DamageRect,
            _format: DrmPixelFormat,
            _encoded_rect_bytes: &[u8],
        ) -> Result<(), String> {
            if self.should_fail {
                self.should_fail = false;
                Err("transient".into())
            } else {
                Ok(())
            }
        }
    }

    #[test]
    fn non_adjacent_1x1_failures_cap_clusters_and_recovery_clears_error() {
        let mut worker =
            FlushWorker::spawn(AlwaysFailSink, DrmPixelFormat::Rgb565).expect("spawn worker");
        let fb = vec![0_u8; 128 * 128 * 4];
        for i in 0..40_u32 {
            let x = (i * 8) % 120;
            let y = ((i * 8) / 120) * 8;
            let seq = worker.submit_frame(&fb, 128, 128, &[DamageRect::new(x, y, 1, 1)]);
            assert!(worker.try_wait_until_flushed(seq).is_err());
        }
        let len = worker
            .shared
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .uncommitted_rects
            .len();
        assert!(
            len <= crate::commit_planner::MAX_DIRTYFB_CLUSTERS,
            "uncommitted_rects exceeded cap: {len}"
        );

        let mut flaky = FlushWorker::spawn(
            FlakyRecoverSink { should_fail: true },
            DrmPixelFormat::Rgb565,
        )
        .expect("spawn flaky");
        let s1 = flaky.submit_frame(&fb, 128, 128, &[DamageRect::new(0, 0, 2, 2)]);
        assert!(flaky.try_wait_until_flushed(s1).is_err());
        assert!(flaky.last_error().is_some());
        let s2 = flaky.submit_frame(&fb, 128, 128, &[DamageRect::new(0, 0, 2, 2)]);
        assert!(flaky.try_wait_until_flushed(s2).is_ok());
        assert_eq!(flaky.last_error(), None);
    }

    struct FailOnceRecordingSink {
        failed: bool,
        committed: Arc<Mutex<Vec<DamageRect>>>,
    }

    impl DrmPresentSink for FailOnceRecordingSink {
        fn commit_damage(
            &mut self,
            rect: DamageRect,
            _format: DrmPixelFormat,
            _encoded_rect_bytes: &[u8],
        ) -> Result<(), String> {
            if !self.failed {
                self.failed = true;
                return Err("transient".into());
            }
            self.committed
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(rect);
            Ok(())
        }
    }

    #[test]
    fn uncommitted_fb_mismatch_promotes_to_fullscreen_and_normalizes_fresh_enqueue() {
        let fb_small = vec![0_u8; 64 * 64 * 4];
        let fb_big = vec![0_u8; 96 * 80 * 4];
        let recorded = Arc::new(Mutex::new(Vec::new()));
        let mut worker = FlushWorker::spawn(
            FailOnceRecordingSink {
                failed: false,
                committed: Arc::clone(&recorded),
            },
            DrmPixelFormat::Rgb565,
        )
        .expect("spawn");
        let s_a = worker.submit_frame(&fb_small, 64, 64, &[DamageRect::new(4, 4, 8, 8)]);
        assert!(worker.try_wait_until_flushed(s_a).is_err());
        assert_eq!(
            worker
                .shared
                .0
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .uncommitted_fb,
            Some((64, 64))
        );

        let s_b = worker.submit_frame(&fb_big, 96, 80, &[DamageRect::new(0, 0, 4, 4)]);
        assert!(worker.try_wait_until_flushed(s_b).is_ok());
        assert_eq!(
            *recorded.lock().unwrap_or_else(|e| e.into_inner()),
            vec![DamageRect::new(0, 0, 96, 80)]
        );

        recorded.lock().unwrap_or_else(|e| e.into_inner()).clear();
        let fb_norm = vec![0_u8; 128 * 128 * 4];
        let burst: Vec<DamageRect> = (0..(crate::commit_planner::MAX_DIRTYFB_CLUSTERS + 4))
            .map(|i| {
                let idx = i as u32;
                let x = (idx * 16) % 112;
                let y = ((idx * 16) / 112) * 16;
                DamageRect::new(x, y, 2, 2)
            })
            .collect();
        let s_c = worker.submit_frame(&fb_norm, 128, 128, &burst);
        assert!(worker.try_wait_until_flushed(s_c).is_ok());
        let burst_len = recorded.lock().unwrap_or_else(|e| e.into_inner()).len();
        assert!(
            burst_len > 0 && burst_len <= crate::commit_planner::MAX_DIRTYFB_CLUSTERS,
            "fresh oversized batch not bounded: {burst_len}"
        );

        let mut guard = worker.shared.0.lock().unwrap_or_else(|e| e.into_inner());
        let promoted = DamageRect::new(0, 0, 96, 80);
        guard.uncommitted_fb = Some((64, 64));
        guard.uncommitted_rects = vec![DamageRect::new(4, 4, 8, 8)];
        record_flush_failure(
            &mut guard,
            &[DamageRect::new(0, 0, 4, 4)],
            (96, 80),
            "boom".to_string(),
        );
        assert_eq!(guard.uncommitted_rects, vec![promoted]);
        assert_eq!(guard.uncommitted_fb, Some((96, 80)));
    }

    #[test]
    fn zero_size_and_oob_only_frames_do_not_clear_sink_error() {
        struct FailOnceSink {
            fail_first: bool,
            commits: usize,
        }
        impl DrmPresentSink for FailOnceSink {
            fn commit_damage(
                &mut self,
                _r: DamageRect,
                _f: DrmPixelFormat,
                _p: &[u8],
            ) -> Result<(), String> {
                self.commits += 1;
                if self.fail_first {
                    self.fail_first = false;
                    return Err("io fail".into());
                }
                Ok(())
            }
        }
        let mut worker = FlushWorker::spawn(
            FailOnceSink {
                fail_first: true,
                commits: 0,
            },
            DrmPixelFormat::Xrgb8888,
        )
        .expect("spawn");
        let fb = vec![0_u8; 32 * 32 * 4];
        assert_eq!(
            worker.submit_frame(&[], 0, 0, &[DamageRect::new(0, 0, 4, 4)]),
            0
        );
        let s1 = worker.submit_frame(&fb, 32, 32, &[DamageRect::new(0, 0, 4, 4)]);
        assert!(worker.try_wait_until_flushed(s1).is_err());
        worker
            .shared
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .uncommitted_rects
            .clear();
        let s2 = worker.submit_frame(&fb, 32, 32, &[DamageRect::new(100, 100, 4, 4)]);
        let _ = worker.wait_until_flushed(s2);
        assert!(worker.last_error().is_some());
    }

    #[test]
    fn packed_tile_preserves_bayer_phase_and_matches_full_encode() {
        let (w, h) = (64_u32, 48_u32);
        let fb: Vec<u8> = (0..(w * h * 4) as usize)
            .map(|i| ((i * 19) % 256) as u8)
            .collect();
        let rect = DamageRect::new(7, 5, 13, 9);
        let mut full_out = Vec::new();
        let mut packed_out = Vec::new();
        let mut tile_buf = Vec::new();
        let mode = fill_pending_pixels(&fb, w, h, &[rect], &mut tile_buf);
        assert!(matches!(mode, PendingPixels::PackedTiles(_)));
        assert_eq!(tile_buf.len(), (rect.width * rect.height * 4) as usize);
        let n_full = encode_damage_rect(&fb, w, h, rect, DrmPixelFormat::Rgb565, &mut full_out);
        let n_pack =
            encode_packed_damage_rect(&tile_buf, rect, DrmPixelFormat::Rgb565, &mut packed_out);
        assert_eq!(n_full, n_pack);
        assert_eq!(full_out, packed_out);
    }
}
