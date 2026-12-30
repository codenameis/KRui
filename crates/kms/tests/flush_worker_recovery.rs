//! Regression tests for `FlushWorker` recovery sequencing on `PackedTiles` and panicking sinks.

use krui_kms::{DrmPixelFormat, DrmPresentSink, FlushWorker};
use krui_ui_types::DamageRect;
use std::sync::{Arc, Mutex, mpsc};

#[test]
fn panicked_worker_rejects_subsequent_submissions() {
    struct PanicSink;

    impl DrmPresentSink for PanicSink {
        fn commit_damage(
            &mut self,
            _rect: DamageRect,
            _format: DrmPixelFormat,
            _encoded_rect_bytes: &[u8],
        ) -> Result<(), String> {
            panic!("simulated sink panic");
        }
    }

    let mut worker = FlushWorker::spawn(PanicSink, DrmPixelFormat::Rgb565).expect("spawn");
    let fb = vec![0_u8; 16 * 16 * 4];
    let seq = worker.submit_frame(&fb, 16, 16, &[DamageRect::new(0, 0, 2, 2)]);
    assert!(worker.try_wait_until_flushed(seq).is_err());
    assert_eq!(
        worker.submit_frame(&fb, 16, 16, &[DamageRect::new(0, 0, 2, 2)]),
        0
    );
}

struct GateHandle {
    entered_tx: mpsc::SyncSender<()>,
    release_rx: mpsc::Receiver<()>,
    fail: bool,
}

struct ScriptedSink {
    calls: usize,
    gates: Vec<GateHandle>,
    committed: Arc<Mutex<Vec<DamageRect>>>,
}

impl DrmPresentSink for ScriptedSink {
    fn commit_damage(
        &mut self,
        rect: DamageRect,
        _format: DrmPixelFormat,
        _encoded_rect_bytes: &[u8],
    ) -> Result<(), String> {
        let idx = self.calls;
        self.calls += 1;
        if let Some(gate) = self.gates.get(idx) {
            if gate.entered_tx.send(()).is_err() {
                return Err("gate receiver dropped".into());
            }
            if gate.release_rx.recv().is_err() {
                return Err("gate release dropped".into());
            }
            if gate.fail {
                return Err("transient SPI error".into());
            }
        }
        self.committed
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(rect);
        Ok(())
    }
}

fn gate(fail: bool) -> (GateHandle, mpsc::Receiver<()>, mpsc::SyncSender<()>) {
    let (entered_tx, entered_rx) = mpsc::sync_channel(1);
    let (release_tx, release_rx) = mpsc::sync_channel(1);
    (
        GateHandle {
            entered_tx,
            release_rx,
            fail,
        },
        entered_rx,
        release_tx,
    )
}

#[test]
fn packed_tiles_after_partial_failure_preserves_error_and_requeues_rects() {
    let (g0, entered_0, release_0) = gate(false); // f1: r_a ok
    let (g1, entered_1, release_1) = gate(true); // f1: r_b fail
    let committed = Arc::new(Mutex::new(Vec::new()));
    let sink = ScriptedSink {
        calls: 0,
        gates: vec![g0, g1],
        committed: Arc::clone(&committed),
    };
    let mut worker = FlushWorker::spawn(sink, DrmPixelFormat::Rgb565).expect("spawn worker");
    let fb = vec![0_u8; 64 * 64 * 4];
    let r_a = DamageRect::new(0, 0, 4, 4);
    let r_b = DamageRect::new(16, 0, 4, 4);
    let r_c = DamageRect::new(32, 0, 4, 4);
    let r_d = DamageRect::new(48, 0, 4, 4);

    let seq1 = worker.submit_frame(&fb, 64, 64, &[r_a, r_b]);
    assert_eq!(seq1, 1);
    entered_0.recv().expect("frame 1 entered r_a");
    let seq2 = worker.submit_frame(&fb, 64, 64, &[r_c]);
    assert_eq!(seq2, 2);
    release_0.send(()).expect("release r_a");
    entered_1.recv().expect("frame 1 entered r_b");
    release_1.send(()).expect("release r_b to fail");

    assert!(worker.try_wait_until_flushed(seq2).is_err());
    assert!(worker.last_error().is_some());
    assert_eq!(worker.wait_until_flushed(seq2).completed_seq, 0);

    let seq3 = worker.submit_frame(&fb, 64, 64, &[r_d]);
    assert_eq!(seq3, 3);
    let stats = worker
        .try_wait_until_flushed(seq3)
        .expect("frame 3 should recover");
    assert_eq!(stats.completed_seq, 3);
    assert_eq!(worker.last_error(), None);
    let done = committed.lock().unwrap_or_else(|e| e.into_inner()).clone();
    assert_eq!(done, vec![r_a, r_c, r_b, r_d]);
}

#[test]
fn concurrent_frame_draining_uncommitted_does_not_clear_prior_packed_tiles_error() {
    let (g0, entered_0, release_0) = gate(false); // f1: r_a ok
    let (g1, entered_1, release_1) = gate(true); // f1: r_b fail
    let (g2, entered_2, release_2) = gate(false); // f2: r_c ok (blocks while f3 drains r_b)
    let (g3, entered_3, release_3) = gate(false); // f3: r_b ok (blocks so seq2 check is deterministic)
    let committed = Arc::new(Mutex::new(Vec::new()));
    let sink = ScriptedSink {
        calls: 0,
        gates: vec![g0, g1, g2, g3],
        committed: Arc::clone(&committed),
    };
    let mut worker = FlushWorker::spawn(sink, DrmPixelFormat::Rgb565).expect("spawn worker");
    let fb = vec![0_u8; 64 * 64 * 4];
    let r_a = DamageRect::new(0, 0, 4, 4);
    let r_b = DamageRect::new(16, 0, 4, 4);
    let r_c = DamageRect::new(32, 0, 4, 4);
    let r_d = DamageRect::new(48, 0, 4, 4);

    let seq1 = worker.submit_frame(&fb, 64, 64, &[r_a, r_b]);
    assert_eq!(seq1, 1);
    entered_0.recv().expect("f1 r_a");
    let seq2 = worker.submit_frame(&fb, 64, 64, &[r_c]);
    assert_eq!(seq2, 2);
    release_0.send(()).expect("release f1 r_a");
    entered_1.recv().expect("f1 r_b");
    release_1.send(()).expect("release f1 r_b");

    entered_2.recv().expect("f2 r_c");
    let seq3 = worker.submit_frame(&fb, 64, 64, &[r_d]);
    assert_eq!(seq3, 3);
    release_2.send(()).expect("release f2 r_c");
    entered_3.recv().expect("f3 r_b");

    assert!(worker.try_wait_until_flushed(seq2).is_err());
    assert!(worker.last_error().is_some());
    assert_eq!(worker.wait_until_flushed(seq2).completed_seq, 0);

    release_3.send(()).expect("release f3 r_b");
    let stats = worker
        .try_wait_until_flushed(seq3)
        .expect("f3 completes recovery");
    assert_eq!(stats.completed_seq, 3);
    assert_eq!(worker.last_error(), None);
    let done = committed.lock().unwrap_or_else(|e| e.into_inner()).clone();
    assert_eq!(done, vec![r_a, r_c, r_b, r_d]);
}
