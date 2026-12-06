//! Action dispatch helpers (`ClickActionResult`).

use krui_signals::Callback;
use std::rc::Rc;

/// Trait that unifies inline click expressions in `.krui` templates:
/// - State-holder method calls returning `()`: `onclick={controller.buy_equity(5)}`
/// - Transparent `Callback<()>` handles: `onclick={controller.on_save}`
/// - Closure expressions returning `Rc<dyn Fn()>` or `Callback<()>`
pub trait ClickActionResult {
    /// Invokes the result of an inline click expression.
    fn invoke_click_result(self);
}

impl ClickActionResult for () {
    fn invoke_click_result(self) {}
}

impl ClickActionResult for Callback<()> {
    fn invoke_click_result(self) {
        self.emit(());
    }
}

impl ClickActionResult for Rc<dyn Fn()> {
    fn invoke_click_result(self) {
        self();
    }
}
