//! `X / Y / Z` 3축 수치 스크러버 묶음 컨트롤러.

use super::drag_float::DragFloatController;
use krui_signals::batch;

const VEC3_DEFAULT_BOUND: f32 = 100_000.0;

/// `X / Y / Z` 3축 수치 스크러버 묶음 컨트롤러.
#[derive(Clone)]
pub struct Vec3Controller {
    /// X축 스크러버.
    pub x: DragFloatController,
    /// Y축 스크러버.
    pub y: DragFloatController,
    /// Z축 스크러버.
    pub z: DragFloatController,
}

impl Vec3Controller {
    /// 초기 `[x, y, z]` 벡터와 스텝으로 생성합니다.
    pub fn new(initial: [f32; 3], step: f32, decimals: usize) -> Self {
        Self {
            x: DragFloatController::new(
                initial[0],
                -VEC3_DEFAULT_BOUND,
                VEC3_DEFAULT_BOUND,
                step,
                decimals,
            ),
            y: DragFloatController::new(
                initial[1],
                -VEC3_DEFAULT_BOUND,
                VEC3_DEFAULT_BOUND,
                step,
                decimals,
            ),
            z: DragFloatController::new(
                initial[2],
                -VEC3_DEFAULT_BOUND,
                VEC3_DEFAULT_BOUND,
                step,
                decimals,
            ),
        }
    }

    /// 현재 `[x, y, z]` 값을 반환합니다.
    pub fn get(&self) -> [f32; 3] {
        [
            self.x.value.get_untracked(),
            self.y.value.get_untracked(),
            self.z.value.get_untracked(),
        ]
    }

    /// `[x, y, z]` 세 축 값을 일괄 갱신합니다.
    pub fn set(&self, v: [f32; 3]) {
        if !v.iter().all(|c| c.is_finite()) {
            return;
        }
        batch(|| {
            self.x.set_value(v[0]);
            self.y.set_value(v[1]);
            self.z.set_value(v[2]);
        });
    }
}
