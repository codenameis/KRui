//! Deferred `calc(...)` allocation table and style patching for `EngineTaffyTree`.

use crate::calc_expr::{CssDimValue, DeferredCalc};
use crate::computed_style::ComputedNodeStyle;
use crate::taffy_host::NeutralIdent;
use taffy::{Dimension as TaffyDim, LengthPercentage, LengthPercentageAuto, Rect, Style};

#[derive(Default)]
pub(super) struct CalcTable {
    entries: Vec<DeferredCalc>,
}

impl CalcTable {
    pub(super) fn alloc(&mut self, expr: DeferredCalc) -> *const () {
        let idx = self.entries.len();
        self.entries.push(expr);
        ((idx + 1) << 3) as *const ()
    }

    pub(super) fn resolve(&self, val: *const (), basis: f32) -> f32 {
        let raw = val as usize;
        if raw < 8 || (raw & 7) != 0 {
            return 0.0;
        }
        let idx = (raw >> 3) - 1;
        self.entries.get(idx).map_or(0.0, |e| e.eval(basis))
    }
}

pub(super) fn apply_deferred_calcs(
    comp: &ComputedNodeStyle,
    style: &mut Style<NeutralIdent>,
    calc_table: &mut CalcTable,
) {
    let to_dim = |d: &CssDimValue, cur: TaffyDim, tbl: &mut CalcTable| match d {
        CssDimValue::Calc(expr) => TaffyDim::calc(tbl.alloc(expr.clone())),
        _ => cur,
    };
    let to_lpa = |d: &CssDimValue, cur: LengthPercentageAuto, tbl: &mut CalcTable| match d {
        CssDimValue::Calc(expr) => LengthPercentageAuto::calc(tbl.alloc(expr.clone())),
        _ => cur,
    };
    let to_lp = |d: &CssDimValue, cur: LengthPercentage, tbl: &mut CalcTable| match d {
        CssDimValue::Calc(expr) => LengthPercentage::calc(tbl.alloc(expr.clone())),
        _ => cur,
    };
    let Some(def) = comp.deferred.as_deref() else {
        return;
    };
    style.size.width = to_dim(&def.width, style.size.width, calc_table);
    style.size.height = to_dim(&def.height, style.size.height, calc_table);
    style.min_size.width = to_lpa(&def.min_width, style.min_size.width, calc_table);
    style.min_size.height = to_lpa(&def.min_height, style.min_size.height, calc_table);
    style.max_size.width = to_lpa(&def.max_width, style.max_size.width, calc_table);
    style.max_size.height = to_lpa(&def.max_height, style.max_size.height, calc_table);
    style.flex_basis = to_dim(&def.flex_basis, style.flex_basis, calc_table);
    style.inset = Rect {
        top: to_lpa(&def.inset[0], style.inset.top, calc_table),
        right: to_lpa(&def.inset[1], style.inset.right, calc_table),
        bottom: to_lpa(&def.inset[2], style.inset.bottom, calc_table),
        left: to_lpa(&def.inset[3], style.inset.left, calc_table),
    };
    style.margin = Rect {
        top: to_lpa(&def.margin[0], style.margin.top, calc_table),
        right: to_lpa(&def.margin[1], style.margin.right, calc_table),
        bottom: to_lpa(&def.margin[2], style.margin.bottom, calc_table),
        left: to_lpa(&def.margin[3], style.margin.left, calc_table),
    };
    style.padding = Rect {
        top: to_lp(&def.padding[0], style.padding.top, calc_table),
        right: to_lp(&def.padding[1], style.padding.right, calc_table),
        bottom: to_lp(&def.padding[2], style.padding.bottom, calc_table),
        left: to_lp(&def.padding[3], style.padding.left, calc_table),
    };
}
