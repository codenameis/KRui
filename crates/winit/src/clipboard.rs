//! OS and in-app clipboard synchronization via `arboard` (`Ctrl+C`, `Ctrl+X`, `Ctrl+V`).
//! All `arboard` IPC executes on a dedicated background worker thread with bounded timeouts
//! so OS clipboard stalls never freeze the UI event loop.

use krui_style::sanitize_untrusted_text;
use std::sync::Mutex;
use std::sync::mpsc::{self, SyncSender};
use std::time::Duration;

const CLIPBOARD_QUEUE_CAPACITY: usize = 16;
const CLIPBOARD_READ_TIMEOUT: Duration = Duration::from_millis(50);

#[derive(Debug, PartialEq, Eq)]
enum FailedOsState {
    None,
    Unreadable,
    Snapshot(String),
}

struct ClipboardState {
    internal_text: String,
    seq: u64,
    last_applied_seq: u64,
    desynced: bool,
    failed_os: FailedOsState,
    overflow: Option<(String, u64)>,
}

impl ClipboardState {
    const fn new() -> Self {
        Self {
            internal_text: String::new(),
            seq: 0,
            last_applied_seq: 0,
            desynced: false,
            failed_os: FailedOsState::None,
            overflow: None,
        }
    }
}

static CLIPBOARD_STATE: Mutex<ClipboardState> = Mutex::new(ClipboardState::new());

enum ClipboardReq {
    Set { text: String, seq: u64 },
    Get(SyncSender<Option<String>>),
    WakeOverflow,
}

fn ensure_clipboard(cb: &mut Option<arboard::Clipboard>) -> Option<&mut arboard::Clipboard> {
    if cb.is_none() {
        *cb = arboard::Clipboard::new().ok();
    }
    cb.as_mut()
}

fn should_apply_seq(last_applied: u64, seq: u64) -> bool {
    seq > last_applied
}

fn store_overflow_if_newer(slot: &mut Option<(String, u64)>, text: String, seq: u64) -> bool {
    if slot.as_ref().is_none_or(|(_, prev_seq)| seq > *prev_seq) {
        *slot = Some((text, seq));
        true
    } else {
        false
    }
}

fn lock_clipboard_state() -> std::sync::MutexGuard<'static, ClipboardState> {
    CLIPBOARD_STATE.lock().unwrap_or_else(|e| e.into_inner())
}

fn should_respawn_worker(current_gen: u64, dead_gen: u64, has_sender: bool) -> bool {
    !has_sender || current_gen == dead_gen
}

static CLIPBOARD_WORKER: Mutex<(u64, Option<SyncSender<ClipboardReq>>)> = Mutex::new((0, None));

fn drain_overflow(os_cb: &mut Option<arboard::Clipboard>, last_applied_seq: &mut u64) {
    while let Some((text, seq)) = lock_clipboard_state().overflow.take() {
        if should_apply_seq(*last_applied_seq, seq) {
            apply_os_clipboard_set(os_cb, text, seq);
            *last_applied_seq = seq;
        } else {
            let mut st = lock_clipboard_state();
            finish_stale_skip(&mut st);
        }
    }
}

fn spawn_clipboard_worker() -> Option<SyncSender<ClipboardReq>> {
    let (tx, rx) = mpsc::sync_channel::<ClipboardReq>(CLIPBOARD_QUEUE_CAPACITY);
    let spawned = std::thread::Builder::new()
        .name("krui-clipboard-ipc".to_string())
        .spawn(move || {
            let mut os_cb: Option<arboard::Clipboard> = None;
            let mut last_applied_seq = 0_u64;
            while let Ok(req) = rx.recv() {
                match req {
                    ClipboardReq::Set { text: clean, seq } => {
                        if should_apply_seq(last_applied_seq, seq) {
                            apply_os_clipboard_set(&mut os_cb, clean, seq);
                            last_applied_seq = seq;
                        } else {
                            let mut st = lock_clipboard_state();
                            finish_stale_skip(&mut st);
                        }
                    }
                    ClipboardReq::Get(reply_tx) => {
                        drain_overflow(&mut os_cb, &mut last_applied_seq);
                        let res = ensure_clipboard(&mut os_cb).and_then(|c| c.get_text().ok());
                        drop(reply_tx.try_send(res));
                    }
                    ClipboardReq::WakeOverflow => {}
                }
                drain_overflow(&mut os_cb, &mut last_applied_seq);
            }
        });
    spawned.ok().map(|_| tx)
}

fn clipboard_worker_tx() -> Option<(u64, SyncSender<ClipboardReq>)> {
    let mut slot = CLIPBOARD_WORKER.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(tx) = slot.1.as_ref() {
        return Some((slot.0, tx.clone()));
    }
    let tx = spawn_clipboard_worker()?;
    slot.0 = slot.0.wrapping_add(1);
    slot.1 = Some(tx.clone());
    Some((slot.0, tx))
}

fn respawn_clipboard_worker(dead_gen: u64) -> Option<SyncSender<ClipboardReq>> {
    let mut slot = CLIPBOARD_WORKER.lock().unwrap_or_else(|e| e.into_inner());
    if !should_respawn_worker(slot.0, dead_gen, slot.1.is_some()) {
        return slot.1.clone();
    }
    let tx = spawn_clipboard_worker()?;
    slot.0 = slot.0.wrapping_add(1);
    slot.1 = Some(tx.clone());
    Some(tx)
}

fn send_clipboard_req_with_respawn(
    req: ClipboardReq,
) -> Result<(), mpsc::TrySendError<ClipboardReq>> {
    let Some((worker_gen, tx)) = clipboard_worker_tx() else {
        return Err(mpsc::TrySendError::Disconnected(req));
    };
    match tx.try_send(req) {
        Err(mpsc::TrySendError::Disconnected(retry_req)) => {
            let Some(new_tx) = respawn_clipboard_worker(worker_gen) else {
                return Err(mpsc::TrySendError::Disconnected(retry_req));
            };
            new_tx.try_send(retry_req)
        }
        other => other,
    }
}

fn resolve_os_clipboard_read(state: &mut FailedOsState, os_text: &str) -> (bool, bool) {
    match state {
        FailedOsState::None | FailedOsState::Unreadable => {
            *state = FailedOsState::None;
            (true, true)
        }
        FailedOsState::Snapshot(stale) if stale != os_text => {
            *state = FailedOsState::None;
            (true, true)
        }
        FailedOsState::Snapshot(_) => (false, false),
    }
}

fn complete_os_set(st: &mut ClipboardState, seq: u64, res: Result<(), FailedOsState>) {
    if seq > st.last_applied_seq {
        st.last_applied_seq = seq;
    }
    match res {
        Ok(()) => {
            st.failed_os = FailedOsState::None;
            if st.seq == seq {
                st.desynced = false;
            }
        }
        Err(fallback_snap) => {
            if st.seq == seq {
                st.failed_os = fallback_snap;
            }
        }
    }
    finish_stale_skip(st);
}

fn finish_stale_skip(st: &mut ClipboardState) {
    if st.last_applied_seq == st.seq && matches!(st.failed_os, FailedOsState::None) {
        st.desynced = false;
    }
}

fn apply_os_clipboard_set(os_cb: &mut Option<arboard::Clipboard>, clean: String, seq: u64) {
    {
        let mut st = lock_clipboard_state();
        if !should_apply_seq(st.last_applied_seq, seq) {
            finish_stale_skip(&mut st);
            return;
        }
    }
    let synced = ensure_clipboard(os_cb)
        .and_then(|c| c.set_text(clean).ok())
        .is_some();
    let res = if synced {
        Ok(())
    } else {
        Err(
            match ensure_clipboard(os_cb).and_then(|c| c.get_text().ok()) {
                Some(txt) => FailedOsState::Snapshot(txt),
                None => FailedOsState::Unreadable,
            },
        )
    };
    let mut st = lock_clipboard_state();
    complete_os_set(&mut st, seq, res);
}

/// Copies `text` to the KRui clipboard and queues non-blocking OS clipboard synchronization.
pub fn set_clipboard_text(text: &str) {
    let clean = sanitize_untrusted_text(text);
    let seq = {
        let mut st = lock_clipboard_state();
        st.internal_text = clean.clone();
        st.seq = st.seq.wrapping_add(1);
        st.desynced = true;
        st.failed_os = FailedOsState::None;
        st.seq
    };
    match send_clipboard_req_with_respawn(ClipboardReq::Set { text: clean, seq }) {
        Ok(()) => {}
        Err(mpsc::TrySendError::Full(ClipboardReq::Set { text, seq })) => {
            let mut st = lock_clipboard_state();
            let _ = store_overflow_if_newer(&mut st.overflow, text, seq);
            drop(st);
            drop(send_clipboard_req_with_respawn(ClipboardReq::WakeOverflow));
        }
        Err(mpsc::TrySendError::Disconnected(ClipboardReq::Set { text, seq })) => {
            let mut st = lock_clipboard_state();
            let _ = store_overflow_if_newer(&mut st.overflow, text, seq);
        }
        Err(_) => {
            let mut st = lock_clipboard_state();
            if st.seq == seq {
                st.failed_os = FailedOsState::Unreadable;
            }
        }
    }
}

/// Reads text from the OS clipboard via the bounded-timeout worker thread, preserving empty
/// OS clipboard results (`""`) and falling back to the in-app clipboard when unavailable.
pub fn get_clipboard_text() -> String {
    let seq_before = {
        let st = lock_clipboard_state();
        if st.desynced && matches!(st.failed_os, FailedOsState::None) {
            return st.internal_text.clone();
        }
        st.seq
    };
    let (reply_tx, reply_rx) = mpsc::sync_channel(1);
    if send_clipboard_req_with_respawn(ClipboardReq::Get(reply_tx)).is_ok()
        && let Ok(Some(os_text)) = reply_rx.recv_timeout(CLIPBOARD_READ_TIMEOUT)
    {
        let mut st = lock_clipboard_state();
        if st.seq != seq_before {
            return st.internal_text.clone();
        }
        let (use_val, clear_desync) = resolve_os_clipboard_read(&mut st.failed_os, &os_text);
        if clear_desync {
            st.desynced = false;
        }
        if use_val {
            return sanitize_untrusted_text(&os_text);
        }
        return st.internal_text.clone();
    }
    lock_clipboard_state().internal_text.clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipboard_overflow_and_seq_ordering_reject_stale_writes() {
        let mut slot = None;
        assert!(store_overflow_if_newer(&mut slot, "v17".to_string(), 17));
        assert!(store_overflow_if_newer(&mut slot, "v18".to_string(), 18));
        assert!(!store_overflow_if_newer(&mut slot, "v16".to_string(), 16));
        assert_eq!(
            slot.as_ref().map(|(t, s)| (t.as_str(), *s)),
            Some(("v18", 18))
        );
        assert!(should_apply_seq(0, 17));
        assert!(!should_apply_seq(17, 16));
        assert!(!should_apply_seq(17, 17));
        assert!(should_apply_seq(17, 18));
    }

    #[test]
    fn unreadable_os_snapshot_does_not_alias_empty_clipboard() {
        let mut unreadable = FailedOsState::Unreadable;
        assert_eq!(resolve_os_clipboard_read(&mut unreadable, ""), (true, true));
        assert_eq!(unreadable, FailedOsState::None);

        let mut empty_snap = FailedOsState::Snapshot(String::new());
        assert_eq!(
            resolve_os_clipboard_read(&mut empty_snap, ""),
            (false, false)
        );
        assert_eq!(
            resolve_os_clipboard_read(&mut empty_snap, "fresh"),
            (true, true)
        );
    }

    #[test]
    fn stale_out_of_order_seq_never_wedges_desynced() {
        let mut st = ClipboardState::new();
        st.internal_text = "B".into();
        st.seq = 2;
        st.desynced = true;
        complete_os_set(&mut st, 2, Ok(()));
        assert!(!st.desynced);
        assert_eq!(st.last_applied_seq, 2);
        finish_stale_skip(&mut st);
        assert!(!st.desynced);
        assert_eq!(st.internal_text, "B");
    }

    #[test]
    fn worker_respawn_generation_prevents_double_spawn() {
        assert!(should_respawn_worker(1, 1, true));
        assert!(!should_respawn_worker(2, 1, true));
        assert!(should_respawn_worker(2, 1, false));
    }
}
