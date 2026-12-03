//! 뷰포트 경계 클램핑을 지원하는 우클릭 컨텍스트 메뉴 컨트롤러.

use krui_signals::{batch, Signal};
use krui_ui_types::Size;

/// 컨텍스트 메뉴 단일 항목 정의.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContextMenuItem {
    /// 콜백/액션 식별자.
    pub id: String,
    /// 표시 텍스트.
    pub label: String,
    /// 단축키 표기(예: `"Ctrl+D"`).
    pub shortcut: String,
    /// 비활성 여부.
    pub disabled: bool,
}

/// 뷰포트 경계 클램핑을 지원하는 우클릭 컨텍스트 메뉴 컨트롤러.
#[derive(Clone)]
pub struct ContextMenuController {
    /// 열림 여부.
    pub open: Signal<bool>,
    /// 클램프된 메뉴 X 좌표.
    pub x: Signal<f32>,
    /// 클램프된 메뉴 Y 좌표.
    pub y: Signal<f32>,
    /// 현재 메뉴 항목 목록.
    pub items: Signal<Vec<ContextMenuItem>>,
}

impl Default for ContextMenuController {
    fn default() -> Self {
        Self::new()
    }
}

impl ContextMenuController {
    /// 닫힌 상태의 `ContextMenuController`를 만듭니다.
    pub fn new() -> Self {
        Self {
            open: Signal::new(false),
            x: Signal::new(0.0),
            y: Signal::new(0.0),
            items: Signal::new(Vec::new()),
        }
    }

    /// `pos` 위치에 메뉴를 열되 `viewport` 밖으로 넘치지 않게 `menu` 크기 기준으로 클램프합니다.
    pub fn open_at(
        &self,
        pos: (f32, f32),
        viewport: Size,
        menu: Size,
        items: Vec<ContextMenuItem>,
    ) {
        let max_x =
            (sanitize_non_negative(viewport.width) - sanitize_non_negative(menu.width)).max(0.0);
        let max_y =
            (sanitize_non_negative(viewport.height) - sanitize_non_negative(menu.height)).max(0.0);
        let cx = if pos.0.is_finite() {
            pos.0.clamp(0.0, max_x)
        } else {
            0.0
        };
        let cy = if pos.1.is_finite() {
            pos.1.clamp(0.0, max_y)
        } else {
            0.0
        };
        let (op, xs, ys, it) = (self.open, self.x, self.y, self.items);
        batch(move || {
            it.set(items);
            xs.set(cx);
            ys.set(cy);
            op.set(true);
        });
    }

    /// 메뉴를 닫습니다.
    pub fn close(&self) {
        self.open.set(false);
    }

    /// 활성 항목을 선택하면 메뉴를 닫고 해당 ID를 반환합니다. 비활성 항목이면 `None`을 반환합니다.
    pub fn select(&self, id: &str) -> Option<String> {
        let valid = self
            .items
            .get_untracked()
            .into_iter()
            .find(|item| item.id == id && !item.disabled)?;
        self.open.set(false);
        Some(valid.id)
    }
}

fn sanitize_non_negative(v: f32) -> f32 {
    if v.is_finite() {
        v.max(0.0)
    } else {
        0.0
    }
}
