//! Interactive widget controls, forms, submit/reset, `<select>` popups, HTML5 semantics, and AccessKit A11y.

pub(crate) mod a11y;
pub(crate) mod form_submit;
pub(crate) mod forms;
pub(crate) mod select_popup;
pub(crate) mod semantics;
mod widgets;

pub(crate) use widgets::*;
