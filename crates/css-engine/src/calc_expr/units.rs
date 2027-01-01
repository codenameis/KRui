//! CSS viewport/container unit tracking, `CalcEvalCtx`, and length-unit conversion.

use std::cell::Cell;

pub(super) const FINITE_INFINITY_PX: f32 = 1.0e6;
pub(crate) const VP_UNIT_W: u8 = 1 << 0;
pub(crate) const VP_UNIT_H: u8 = 1 << 1;
pub(crate) const UNIT_CQ: u8 = 1 << 2;

thread_local! {
    static LAST_VP_UNIT_MASK: Cell<u8> = const { Cell::new(0) };
}

#[inline]
pub(crate) fn reset_vp_unit_mask() {
    LAST_VP_UNIT_MASK.set(0);
}

#[inline]
pub(crate) fn record_vp_unit_mask(bits: u8) {
    LAST_VP_UNIT_MASK.with(|c| c.set(c.get() | bits));
}

#[inline]
pub(crate) fn take_vp_unit_mask() -> u8 {
    LAST_VP_UNIT_MASK.replace(0)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CalcEvalCtx {
    pub(crate) em_px: f32,
    pub(crate) rem_px: f32,
    pub(crate) vw_px: f32,
    pub(crate) vh_px: f32,
    pub(crate) container_w_px: Option<f32>,
    pub(crate) container_h_px: Option<f32>,
}

impl Default for CalcEvalCtx {
    fn default() -> Self {
        Self {
            em_px: 16.0,
            rem_px: 16.0,
            vw_px: 1280.0,
            vh_px: 720.0,
            container_w_px: None,
            container_h_px: None,
        }
    }
}

pub(super) fn resolve_length_unit(val: f32, unit: &str, ctx: CalcEvalCtx) -> Option<f32> {
    let px = match unit.to_ascii_lowercase().as_str() {
        "px" => val,
        "em" => val * ctx.em_px,
        "rem" => val * ctx.rem_px,
        "ch" => val * (ctx.em_px * 0.5),
        "ex" => val * (ctx.em_px * 0.5),
        "pt" => val * (96.0 / 72.0),
        "pc" => val * 16.0,
        "in" => val * 96.0,
        "cm" => val * (96.0 / 2.54),
        "mm" => val * (96.0 / 25.4),
        "vw" | "dvw" | "svw" | "lvw" | "vi" => {
            record_vp_unit_mask(VP_UNIT_W);
            val * 0.01 * ctx.vw_px
        }
        "vh" | "dvh" | "svh" | "lvh" | "vb" => {
            record_vp_unit_mask(VP_UNIT_H);
            val * 0.01 * ctx.vh_px
        }
        "vmin" => {
            record_vp_unit_mask(VP_UNIT_W | VP_UNIT_H);
            val * 0.01 * ctx.vw_px.min(ctx.vh_px)
        }
        "vmax" => {
            record_vp_unit_mask(VP_UNIT_W | VP_UNIT_H);
            val * 0.01 * ctx.vw_px.max(ctx.vh_px)
        }
        "cqw" | "cqi" => {
            let mut mask = UNIT_CQ;
            if ctx.container_w_px.is_none() {
                mask |= VP_UNIT_W;
            }
            record_vp_unit_mask(mask);
            val * 0.01 * ctx.container_w_px.unwrap_or(ctx.vw_px)
        }
        "cqh" | "cqb" => {
            let mut mask = UNIT_CQ;
            if ctx.container_h_px.is_none() {
                mask |= VP_UNIT_H;
            }
            record_vp_unit_mask(mask);
            val * 0.01 * ctx.container_h_px.unwrap_or(ctx.vh_px)
        }
        "cqmin" => {
            let mut mask = UNIT_CQ;
            if ctx.container_w_px.is_none() {
                mask |= VP_UNIT_W;
            }
            if ctx.container_h_px.is_none() {
                mask |= VP_UNIT_H;
            }
            record_vp_unit_mask(mask);
            let w = ctx.container_w_px.unwrap_or(ctx.vw_px);
            let h = ctx.container_h_px.unwrap_or(ctx.vh_px);
            val * 0.01 * w.min(h)
        }
        "cqmax" => {
            let mut mask = UNIT_CQ;
            if ctx.container_w_px.is_none() {
                mask |= VP_UNIT_W;
            }
            if ctx.container_h_px.is_none() {
                mask |= VP_UNIT_H;
            }
            record_vp_unit_mask(mask);
            let w = ctx.container_w_px.unwrap_or(ctx.vw_px);
            let h = ctx.container_h_px.unwrap_or(ctx.vh_px);
            val * 0.01 * w.max(h)
        }
        _ => return None,
    };
    px.is_finite().then_some(clamp_finite(px))
}

#[inline]
pub(super) fn clamp_finite(v: f32) -> f32 {
    if v.is_nan() {
        0.0
    } else if v.is_finite() {
        v.clamp(-FINITE_INFINITY_PX, FINITE_INFINITY_PX)
    } else if v.is_sign_positive() {
        FINITE_INFINITY_PX
    } else {
        -FINITE_INFINITY_PX
    }
}
