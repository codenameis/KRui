//! Sans-IO kiosk frame/damage commit planner (`RGB565` / `XRGB8888` encoding + `DIRTYFB`
//! union-bbox clustering), non-blocking flush thread, and platform-neutral `evdev` input router.
//!
//! Hardware Linux DRM/evdev ioctls are host-supplied through [`DrmPresentSink`]; [`MockDrmSink`]
//! is the bundled reference sink for headless verification and prototyping.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::disallowed_methods,
        clippy::disallowed_macros,
        clippy::await_holding_lock,
        clippy::await_holding_refcell_ref
    )
)]

pub mod commit_planner;
pub mod drm_sink;
pub mod evdev_input;
pub mod flush_worker;
pub mod host;

pub use commit_planner::{plan_dirtyfb_commits, DrmCommitPlan, UNION_BLOAT_SPLIT_RATIO_X10};
pub use drm_sink::{
    encode_damage_rect, DrmFrameCommit, DrmPixelFormat, DrmPresentSink, MockDrmSink,
};
pub use evdev_input::{EvdevInputEvent, KioskInputRouter};
pub use flush_worker::{FlushWorker, FlushWorkerStats};
pub use host::{BootStageTimings, KioskAppHost, KioskFrameReport, KioskHostConfig};
