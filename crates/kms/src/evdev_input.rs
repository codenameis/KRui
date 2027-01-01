//! Platform-neutral `evdev` input adapter for touch panels, rotary encoders, D-pads,
//! and built-in 2-bulsik Hangul IME routing (`krui-kms`).

use krui_host_api::{HostImeCommand, HostInputEvent, HostedApp};
use krui_ui_types::{
    FocusableCandidate, Hangul2BulsikAutomaton, ImeEvent, InputKind, KeyInfo, Mods, NodeId,
    SpatialNavDirection, TouchCalibrationMatrix, TouchPhaseKind, next_spatial_focus,
};

/// Abstracted Linux `evdev` input events consumed by [`KioskInputRouter`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EvdevInputEvent {
    TouchDown {
        slot: u64,
        raw_x: f32,
        raw_y: f32,
    },
    TouchMove {
        slot: u64,
        raw_x: f32,
        raw_y: f32,
        dt_secs: f32,
    },
    TouchUp {
        slot: u64,
        raw_x: f32,
        raw_y: f32,
    },
    SpatialNav(SpatialNavDirection),
    RotaryDelta(i32),
    ActivateFocused,
    AsciiKey(char),
    Backspace,
    CommitAndSpace,
}

/// Stateful kiosk input router combining touch affine calibration and embedded 2-bulsik Hangul IME.
pub struct KioskInputRouter {
    calibration: TouchCalibrationMatrix,
    hangul_enabled: bool,
    hangul: Hangul2BulsikAutomaton,
}

impl Default for KioskInputRouter {
    fn default() -> Self {
        Self::new(TouchCalibrationMatrix::identity(), false)
    }
}

impl KioskInputRouter {
    /// Creates a router with `calibration` and optional `hangul_enabled` 2-bulsik IME.
    #[must_use]
    pub const fn new(calibration: TouchCalibrationMatrix, hangul_enabled: bool) -> Self {
        Self {
            calibration,
            hangul_enabled,
            hangul: Hangul2BulsikAutomaton::new(),
        }
    }

    /// Toggles embedded 2-bulsik Hangul composition, flushing any pending syllable cleanly.
    pub fn set_hangul_enabled(&mut self, enabled: bool, app: &mut dyn HostedApp) {
        if self.hangul_enabled && !enabled {
            self.flush_hangul_to_app(app);
        }
        self.hangul_enabled = enabled;
    }

    /// Updates touch panel affine calibration matrix.
    pub fn set_calibration(&mut self, matrix: TouchCalibrationMatrix) {
        self.calibration = matrix;
    }

    /// Routes `event` into `app`, returning `true` if `app` state or visual focus changed.
    pub fn dispatch(
        &mut self,
        app: &mut dyn HostedApp,
        event: EvdevInputEvent,
        focusables: &[FocusableCandidate],
        current_focus: Option<NodeId>,
    ) -> bool {
        match event {
            EvdevInputEvent::TouchDown { slot, raw_x, raw_y } => {
                if !raw_x.is_finite() || !raw_y.is_finite() {
                    return false;
                }
                let (x, y) = self.calibration.map_point(raw_x, raw_y);
                if !x.is_finite() || !y.is_finite() {
                    return false;
                }
                self.flush_hangul_to_app(app);
                self.send(
                    app,
                    HostInputEvent::Touch {
                        id: slot,
                        phase: TouchPhaseKind::Started,
                        x,
                        y,
                        dt_secs: 0.0,
                    },
                )
            }
            EvdevInputEvent::TouchMove {
                slot,
                raw_x,
                raw_y,
                dt_secs,
            } => {
                if !raw_x.is_finite() || !raw_y.is_finite() {
                    return false;
                }
                let (x, y) = self.calibration.map_point(raw_x, raw_y);
                if !x.is_finite() || !y.is_finite() {
                    return false;
                }
                let dt = if dt_secs.is_finite() && dt_secs >= 0.0 {
                    dt_secs
                } else {
                    0.0
                };
                self.send(
                    app,
                    HostInputEvent::Touch {
                        id: slot,
                        phase: TouchPhaseKind::Moved,
                        x,
                        y,
                        dt_secs: dt,
                    },
                )
            }
            EvdevInputEvent::TouchUp { slot, raw_x, raw_y } => {
                if !raw_x.is_finite() || !raw_y.is_finite() {
                    return false;
                }
                let (x, y) = self.calibration.map_point(raw_x, raw_y);
                if !x.is_finite() || !y.is_finite() {
                    return false;
                }
                self.send(
                    app,
                    HostInputEvent::Touch {
                        id: slot,
                        phase: TouchPhaseKind::Ended,
                        x,
                        y,
                        dt_secs: 0.0,
                    },
                )
            }
            EvdevInputEvent::SpatialNav(dir) => {
                self.route_spatial(app, focusables, current_focus, dir)
            }
            EvdevInputEvent::RotaryDelta(steps) => {
                self.route_rotary(app, focusables, current_focus, steps)
            }
            EvdevInputEvent::ActivateFocused => {
                self.flush_hangul_to_app(app);
                self.send(app, HostInputEvent::KeyActivate)
            }
            EvdevInputEvent::AsciiKey(ch) => self.route_ascii(app, ch),
            EvdevInputEvent::Backspace => self.route_backspace(app),
            EvdevInputEvent::CommitAndSpace => {
                self.flush_hangul_to_app(app);
                self.send(
                    app,
                    HostInputEvent::Key {
                        info: KeyInfo::Space,
                        mods: Mods::default(),
                        repeat: false,
                    },
                )
            }
        }
    }

    fn send(&mut self, app: &mut dyn HostedApp, event: HostInputEvent) -> bool {
        app.input(event).handled
    }

    fn route_spatial(
        &mut self,
        app: &mut dyn HostedApp,
        focusables: &[FocusableCandidate],
        current_focus: Option<NodeId>,
        dir: SpatialNavDirection,
    ) -> bool {
        let Some(target) = next_spatial_focus(focusables, current_focus, dir) else {
            return false;
        };
        self.flush_hangul_to_app(app);
        self.send(app, HostInputEvent::FocusNode(target))
    }

    fn route_rotary(
        &mut self,
        app: &mut dyn HostedApp,
        focusables: &[FocusableCandidate],
        mut focus: Option<NodeId>,
        steps: i32,
    ) -> bool {
        let count = steps.unsigned_abs().min(32);
        let dir = if steps >= 0 {
            SpatialNavDirection::Next
        } else {
            SpatialNavDirection::Prev
        };
        let mut moved = false;
        for _ in 0..count {
            if let Some(next_id) = next_spatial_focus(focusables, focus, dir) {
                self.flush_hangul_to_app(app);
                focus = Some(next_id);
                moved |= self.send(app, HostInputEvent::FocusNode(next_id));
            }
        }
        moved
    }

    fn route_ascii(&mut self, app: &mut dyn HostedApp, ch: char) -> bool {
        let is_password = app.ime_output().input_kind == InputKind::Password;
        if !self.hangul_enabled || is_password {
            if is_password {
                self.hangul = Hangul2BulsikAutomaton::new();
            }
            let mut buf = [0_u8; 4];
            let s = ch.encode_utf8(&mut buf).to_string();
            return self.send(app, HostInputEvent::TextInput(s));
        }
        if !ch.is_ascii_alphabetic() {
            self.flush_hangul_to_app(app);
            let mut buf = [0_u8; 4];
            let s = ch.encode_utf8(&mut buf).to_string();
            return self.send(app, HostInputEvent::TextInput(s));
        }
        let step = self.hangul.push_ascii_key(ch);
        let mut changed = false;
        if let Some(committed) = step.committed {
            let mut buf = [0_u8; 4];
            let s = committed.encode_utf8(&mut buf).to_string();
            changed |= self.send(
                app,
                HostInputEvent::Ime(HostImeCommand::Event(ImeEvent::Commit(s))),
            );
        }
        if let Some(comp) = step.composing {
            let mut buf = [0_u8; 4];
            let s = comp.encode_utf8(&mut buf).to_string();
            let len = s.len();
            changed |= self.send(
                app,
                HostInputEvent::Ime(HostImeCommand::Event(ImeEvent::Preedit {
                    text: s,
                    cursor_offset: Some((len, len)),
                })),
            );
        } else {
            changed |= self.send(
                app,
                HostInputEvent::Ime(HostImeCommand::Event(ImeEvent::Preedit {
                    text: String::new(),
                    cursor_offset: None,
                })),
            );
        }
        changed
    }

    fn route_backspace(&mut self, app: &mut dyn HostedApp) -> bool {
        let is_password = app.ime_output().input_kind == InputKind::Password;
        if is_password {
            self.hangul = Hangul2BulsikAutomaton::new();
        } else if self.hangul_enabled
            && let Some(step) = self.hangul.backspace()
        {
            let (text, cursor_offset) = match step.composing {
                Some(comp) => {
                    let mut buf = [0_u8; 4];
                    let s = comp.encode_utf8(&mut buf).to_string();
                    let len = s.len();
                    (s, Some((len, len)))
                }
                None => (String::new(), None),
            };
            return self.send(
                app,
                HostInputEvent::Ime(HostImeCommand::Event(ImeEvent::Preedit {
                    text,
                    cursor_offset,
                })),
            );
        }
        self.send(
            app,
            HostInputEvent::Key {
                info: KeyInfo::Backspace,
                mods: Mods::default(),
                repeat: false,
            },
        )
    }

    /// Commits any pending Hangul composition into `app`.
    pub fn flush_hangul_to_app(&mut self, app: &mut dyn HostedApp) {
        if let Some(ch) = self.hangul.flush() {
            let mut buf = [0_u8; 4];
            let s = ch.encode_utf8(&mut buf).to_string();
            let _ = self.send(
                app,
                HostInputEvent::Ime(HostImeCommand::Event(ImeEvent::Commit(s))),
            );
        }
    }
}
