//! Headless reactive on-screen virtual keyboard (`VirtualKeyboardController`) supporting
//! Hangul 2-bulsik composition, English QWERTY, and symbols for bare kiosk panels without OS IME.

use krui_signals::{batch, Signal};
use krui_ui_types::Hangul2BulsikAutomaton;

/// Active keymap layout layer on the on-screen virtual keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyboardLayer {
    /// Korean 2-bulsik Hangul keyboard backed by [`Hangul2BulsikAutomaton`].
    Hangul,
    /// US-QWERTY English alphabetic layer.
    English,
    /// Numeric and punctuation symbol layer.
    Symbols,
}

/// Key press input emitted by on-screen keyboard key buttons in unit tests.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VirtualKeyKind {
    /// US-QWERTY key (mapped via 2-bulsik in Hangul mode) or direct character.
    Char(char),
    /// Delete composing jamo step-by-step or the last committed scalar.
    Backspace,
    /// Commit any composing Hangul syllable and insert an ASCII space.
    Space,
    /// Toggle uppercase / tense consonant shift state (`ㅂ->ㅃ`, `a->A`).
    Shift,
    /// Switch active keyboard layout layer.
    ToggleLayer(KeyboardLayer),
}

/// Pure-Rust headless OSK internal controller combining primitive `Signal`s with [`Hangul2BulsikAutomaton`].
#[derive(Clone)]
pub(crate) struct VirtualKeyboardController {
    /// Active keymap layer (`Hangul`, `English`, `Symbols`).
    pub layer: Signal<KeyboardLayer>,
    /// Active Shift modifier state (tense Hangul consonants / uppercase ASCII).
    pub shift: Signal<bool>,
    /// Committed text buffer synchronized as keys commit.
    pub committed_text: Signal<String>,
    /// Currently composing Hangul syllable or jamo string (`""` when empty).
    pub composing_text: Signal<String>,
    /// Incremented whenever the user presses `Enter`.
    pub submit_count: Signal<i32>,
}

impl Default for VirtualKeyboardController {
    fn default() -> Self {
        Self::new(KeyboardLayer::Hangul, "")
    }
}

impl VirtualKeyboardController {
    /// Processes a single-character or string key press (`"".krui` template-bindable).
    pub fn press_text(&self, text: String) {
        for ch in text.chars() {
            self.handle_char_key(ch);
        }
    }

    /// Switches active keyboard layer in a single transaction, flushing any composing Hangul.
    pub fn set_layer(&self, next_layer: KeyboardLayer) {
        let mut auto = self.load_automaton();
        let tail = auto.flush();
        let this = self.clone();
        batch(move || {
            if let Some(ch) = tail {
                this.committed_text.update(|s| s.push(ch));
            }
            this.composing_text.set(String::new());
            this.layer.set(next_layer);
            this.shift.set(false);
        });
    }

    /// Toggles uppercase / tense consonant shift state.
    pub fn toggle_shift(&self) {
        self.shift.update(|s| *s = !*s);
    }

    /// Commits active composition and inserts an ASCII space.
    pub fn press_space(&self) {
        self.flush();
        self.committed_text.update(|s| s.push(' '));
    }

    /// Commits active composition and increments `submit_count`.
    pub fn press_enter(&self) {
        self.flush();
        self.submit_count.update(|n| *n += 1);
    }

    /// Decomposes active Hangul syllable step-by-step or pops the last committed scalar.
    pub fn press_backspace(&self) {
        let mut auto = self.load_automaton();
        let step_opt = auto.backspace();
        batch(|| match step_opt {
            Some(step) => self.store_composing(step.composing),
            None => {
                self.composing_text.set(String::new());
                self.committed_text.update(|s| {
                    let _ = s.pop();
                });
            }
        });
    }

    /// Commits any active Hangul syllable (e.g., before focus transfers) and clears composing state.
    pub fn flush(&self) {
        let mut auto = self.load_automaton();
        let tail = auto.flush();
        batch(|| {
            if let Some(ch) = tail {
                self.committed_text.update(|s| s.push(ch));
            }
            self.composing_text.set(String::new());
        });
    }

    /// Returns the live preview string (`committed_text` + `composing_text`).
    pub fn live_text(&self) -> String {
        let mut out = self.committed_text.get();
        out.push_str(&self.composing_text.get());
        out
    }

    /// Returns live preview text without subscribing an active reactive scope.
    pub fn live_text_untracked(&self) -> String {
        let mut out = self.committed_text.get_untracked();
        out.push_str(&self.composing_text.get_untracked());
        out
    }

    /// Silently synchronizes external text without emitting user change/submit callbacks.
    pub fn sync_external_text(&self, raw: &str) {
        if raw == self.live_text_untracked() {
            return;
        }
        let next = raw.to_string();
        let this = self.clone();
        batch(move || {
            this.committed_text.set(next);
            this.composing_text.set(String::new());
        });
    }
}

impl VirtualKeyboardController {
    /// Creates a virtual keyboard controller with initial `layer` and `initial_text`.
    pub fn new(initial_layer: KeyboardLayer, initial_text: impl Into<String>) -> Self {
        Self {
            layer: Signal::new(initial_layer),
            shift: Signal::new(false),
            committed_text: Signal::new(initial_text.into()),
            composing_text: Signal::new(String::new()),
            submit_count: Signal::new(0),
        }
    }

    /// Dispatches a strongly typed [`VirtualKeyKind`] action in tests.
    #[cfg(test)]
    fn press_key(&self, key: VirtualKeyKind) {
        match key {
            VirtualKeyKind::ToggleLayer(next_layer) => self.set_layer(next_layer),
            VirtualKeyKind::Shift => self.toggle_shift(),
            VirtualKeyKind::Space => self.press_space(),
            VirtualKeyKind::Backspace => self.press_backspace(),
            VirtualKeyKind::Char(ch) => self.handle_char_key(ch),
        }
    }

    fn load_automaton(&self) -> Hangul2BulsikAutomaton {
        let comp = self.composing_text.get_untracked().chars().next();
        Hangul2BulsikAutomaton::from_composing_char(comp)
    }

    fn store_composing(&self, ch: Option<char>) {
        let next = match ch {
            Some(c) => {
                let mut buf = [0_u8; 4];
                c.encode_utf8(&mut buf).to_string()
            }
            None => String::new(),
        };
        self.composing_text.set(next);
    }

    fn handle_char_key(&self, ch: char) {
        let was_shifted = self.shift.get_untracked();
        let shifted = if was_shifted {
            ch.to_ascii_uppercase()
        } else {
            ch
        };
        let layer = self.layer.get_untracked();
        let mut auto = self.load_automaton();
        let this = self.clone();
        if layer == KeyboardLayer::Hangul {
            let step = auto.push_ascii_key(shifted);
            batch(move || {
                if let Some(committed) = step.committed {
                    this.committed_text.update(|s| s.push(committed));
                }
                this.store_composing(step.composing);
                if was_shifted {
                    this.shift.set(false);
                }
            });
        } else {
            let tail = auto.flush();
            batch(move || {
                if let Some(committed) = tail {
                    this.committed_text.update(|s| s.push(committed));
                }
                this.composing_text.set(String::new());
                this.committed_text.update(|s| s.push(shifted));
                if was_shifted {
                    this.shift.set(false);
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_keyboard_composes_hangul_and_switches_to_english() {
        let kb = VirtualKeyboardController::default();
        for c in ['g', 'k', 's', 'r', 'm', 'f'] {
            kb.press_key(VirtualKeyKind::Char(c));
        }
        assert_eq!(kb.live_text(), "한글");
        kb.press_key(VirtualKeyKind::Backspace);
        assert_eq!(kb.live_text(), "한그");
        kb.press_key(VirtualKeyKind::ToggleLayer(KeyboardLayer::English));
        kb.press_key(VirtualKeyKind::Space);
        kb.press_key(VirtualKeyKind::Shift);
        kb.press_key(VirtualKeyKind::Char('u'));
        kb.press_key(VirtualKeyKind::Char('i'));
        assert_eq!(kb.live_text(), "한그 Ui");
    }
}
