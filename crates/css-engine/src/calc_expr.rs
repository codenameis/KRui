//! CSS math expression evaluator (`calc`, `min`, `max`, `clamp`, `abs`, `sign`, `round`)
//! and typed length/percentage/angle/duration unit resolution.

use cssparser::{Parser, Token};
use krui_style::Dimension;
use std::cell::Cell;

const FINITE_INFINITY_PX: f32 = 1.0e6;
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

/// Deferred layout math expression supporting mixed `px + %`, `min`, `max`, and `clamp`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum DeferredCalc {
    Px(f32),
    PctFraction(f32),
    Add(Box<DeferredCalc>, Box<DeferredCalc>),
    Sub(Box<DeferredCalc>, Box<DeferredCalc>),
    Mul(Box<DeferredCalc>, f32),
    Min(Vec<DeferredCalc>),
    Max(Vec<DeferredCalc>),
    Clamp(Box<DeferredCalc>, Box<DeferredCalc>, Box<DeferredCalc>),
}

impl DeferredCalc {
    #[must_use]
    pub(crate) fn eval(&self, basis: f32) -> f32 {
        let v = match self {
            Self::Px(p) => *p,
            Self::PctFraction(f) => f * basis,
            Self::Add(a, b) => a.eval(basis) + b.eval(basis),
            Self::Sub(a, b) => a.eval(basis) - b.eval(basis),
            Self::Mul(a, s) => a.eval(basis) * *s,
            Self::Min(items) => items
                .iter()
                .map(|i| i.eval(basis))
                .fold(f32::INFINITY, f32::min),
            Self::Max(items) => items
                .iter()
                .map(|i| i.eval(basis))
                .fold(f32::NEG_INFINITY, f32::max),
            Self::Clamp(lo, val, hi) => {
                let lo_v = lo.eval(basis);
                let hi_v = hi.eval(basis);
                let v = val.eval(basis);
                v.min(hi_v).max(lo_v)
            }
        };
        if v.is_finite() {
            v
        } else {
            0.0
        }
    }

    #[must_use]
    pub(crate) fn try_fixed_px(&self) -> Option<f32> {
        if self.has_pct() {
            None
        } else {
            Some(self.eval(0.0))
        }
    }

    #[must_use]
    pub(crate) fn has_pct(&self) -> bool {
        match self {
            Self::Px(_) => false,
            Self::PctFraction(_) => true,
            Self::Add(a, b) | Self::Sub(a, b) => a.has_pct() || b.has_pct(),
            Self::Mul(a, _) => a.has_pct(),
            Self::Min(v) | Self::Max(v) => v.iter().any(Self::has_pct),
            Self::Clamp(a, b, c) => a.has_pct() || b.has_pct() || c.has_pct(),
        }
    }
}

/// Computed CSS size value carrying deferred percentage+pixel math when needed for Taffy.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum CssDimValue {
    #[default]
    Auto,
    None,
    Px(f32),
    /// Percentage stored on `0.0..=100.0` matching `krui_style::Dimension::Percent`.
    Percent(f32),
    Calc(DeferredCalc),
}

impl CssDimValue {
    #[must_use]
    pub(crate) fn to_krui_dimension(&self, pct_basis: f32) -> Dimension {
        match self {
            Self::Auto | Self::None => Dimension::Auto,
            Self::Px(p) => Dimension::Px(*p),
            Self::Percent(p) => Dimension::Percent(*p),
            Self::Calc(expr) => Dimension::Px(expr.eval(pct_basis)),
        }
    }

    #[must_use]
    pub(crate) fn resolve_px_or(&self, pct_basis: f32, default_px: f32) -> f32 {
        match self {
            Self::Auto | Self::None => default_px,
            Self::Px(p) => *p,
            Self::Percent(p) => p * 0.01 * pct_basis,
            Self::Calc(expr) => expr.eval(pct_basis),
        }
    }
}

#[derive(Clone)]
enum MathVal {
    Num(f32),
    Dim(DeferredCalc),
}

impl MathVal {
    fn into_dim(self) -> Option<DeferredCalc> {
        match self {
            Self::Dim(d) => Some(d),
            Self::Num(0.0) => Some(DeferredCalc::Px(0.0)),
            Self::Num(_) => None,
        }
    }
}

/// Parses a length, percentage, `auto`, `none`, or math expression (`calc`, `min`, `max`, `clamp`).
pub(crate) fn parse_dim_value(raw: &str, ctx: CalcEvalCtx) -> Option<CssDimValue> {
    let s = raw.trim();
    if s.eq_ignore_ascii_case("auto") {
        return Some(CssDimValue::Auto);
    }
    if s.eq_ignore_ascii_case("none") {
        return Some(CssDimValue::None);
    }
    let mut parser = Parser::new(s);
    let val = parse_math_or_token(&mut parser, ctx)?;
    if !parser.is_exhausted() {
        return None;
    }
    let dim = val.into_dim()?;
    match dim {
        DeferredCalc::Px(px) => Some(CssDimValue::Px(px)),
        DeferredCalc::PctFraction(frac) => Some(CssDimValue::Percent(frac * 100.0)),
        other => match other.try_fixed_px() {
            Some(px) => Some(CssDimValue::Px(px)),
            None => Some(CssDimValue::Calc(other)),
        },
    }
}

/// Parses a pure length (rejecting unresolved percentages unless part of valid resolved math).
pub(crate) fn parse_length_px(raw: &str, ctx: CalcEvalCtx) -> Option<f32> {
    match parse_dim_value(raw, ctx)? {
        CssDimValue::Px(px) => Some(px),
        _ => None,
    }
}

/// Parses a CSS `<number>` or number-returning `calc()`/`min()`/`clamp()`/`infinity`.
pub(crate) fn parse_number_expr(raw: &str, ctx: CalcEvalCtx) -> Option<f32> {
    let mut parser = Parser::new(raw.trim());
    let val = parse_math_or_token(&mut parser, ctx)?;
    if !parser.is_exhausted() {
        return None;
    }
    match val {
        MathVal::Num(n) if n.is_finite() => Some(n),
        _ => None,
    }
}

/// Parses an angle (`deg`, `rad`, `grad`, `turn`, or `0`) in degrees.
pub(crate) fn parse_angle_deg(raw: &str) -> Option<f32> {
    let mut parser = Parser::new(raw.trim());
    let deg = match parser.next() {
        Ok(Token::Number { value, .. }) if *value == 0.0 => 0.0,
        Ok(Token::Dimension { value, unit, .. }) => unit_angle_deg(*value, unit)?,
        _ => return None,
    };
    parser.is_exhausted().then_some(deg)
}

/// Parses CSS time (`150ms`, `0.2s`) in signed milliseconds.
pub(crate) fn parse_duration_ms(raw: &str) -> Option<i32> {
    let mut parser = Parser::new(raw.trim());
    let ms = match parser.next() {
        Ok(Token::Number { value, .. }) if *value == 0.0 => 0.0,
        Ok(Token::Dimension { value, unit, .. }) => {
            if unit.eq_ignore_ascii_case("ms") {
                *value
            } else if unit.eq_ignore_ascii_case("s") {
                *value * 1000.0
            } else {
                return None;
            }
        }
        _ => return None,
    };
    (parser.is_exhausted() && ms.is_finite()).then(|| ms.round() as i32)
}

fn unit_angle_deg(val: f32, unit: &str) -> Option<f32> {
    if unit.eq_ignore_ascii_case("deg") {
        Some(val)
    } else if unit.eq_ignore_ascii_case("rad") {
        Some(val.to_degrees())
    } else if unit.eq_ignore_ascii_case("grad") {
        Some(val * 0.9)
    } else if unit.eq_ignore_ascii_case("turn") {
        Some(val * 360.0)
    } else {
        None
    }
}

fn parse_math_or_token<'i>(parser: &mut Parser<'i>, ctx: CalcEvalCtx) -> Option<MathVal> {
    let state = parser.state();
    match parser.next() {
        Ok(Token::Number { value, .. }) => Some(MathVal::Num(*value)),
        Ok(Token::Percentage { unit_value, .. }) => {
            Some(MathVal::Dim(DeferredCalc::PctFraction(*unit_value)))
        }
        Ok(Token::Dimension { value, unit, .. }) => {
            let px = resolve_length_unit(*value, unit, ctx)?;
            Some(MathVal::Dim(DeferredCalc::Px(px)))
        }
        Ok(Token::Function(name)) => {
            let fname = name.to_ascii_lowercase();
            parser
                .parse_nested_block(|p| {
                    parse_math_function(&fname, p, ctx)
                        .ok_or_else(cssparser::ParseError::<()>::unexpected_token)
                })
                .ok()
        }
        _ => {
            parser.reset(&state);
            None
        }
    }
}

fn parse_math_function<'i>(
    name: &str,
    parser: &mut Parser<'i>,
    ctx: CalcEvalCtx,
) -> Option<MathVal> {
    match name {
        "calc" => {
            let v = parse_add_sub(parser, ctx)?;
            parser.is_exhausted().then_some(v)
        }
        "min" | "max" => {
            let args = parse_comma_expr_list(parser, ctx)?;
            reduce_min_max(name == "min", args)
        }
        "clamp" => {
            let args = parse_comma_expr_list(parser, ctx)?;
            if args.len() != 3 {
                return None;
            }
            let mut it = args.into_iter();
            let lo = it.next()?;
            let val = it.next()?;
            let hi = it.next()?;
            reduce_clamp(lo, val, hi)
        }
        "abs" => {
            let v = parse_add_sub(parser, ctx)?;
            if !parser.is_exhausted() {
                return None;
            }
            match v {
                MathVal::Num(n) => Some(MathVal::Num(n.abs())),
                MathVal::Dim(d) => d
                    .try_fixed_px()
                    .map(|p| MathVal::Dim(DeferredCalc::Px(p.abs()))),
            }
        }
        "sign" => {
            let v = parse_add_sub(parser, ctx)?;
            if !parser.is_exhausted() {
                return None;
            }
            match v {
                MathVal::Num(n) => Some(MathVal::Num(if n > 0.0 {
                    1.0
                } else if n < 0.0 {
                    -1.0
                } else {
                    0.0
                })),
                MathVal::Dim(d) => d.try_fixed_px().map(|p| {
                    MathVal::Num(if p > 0.0 {
                        1.0
                    } else if p < 0.0 {
                        -1.0
                    } else {
                        0.0
                    })
                }),
            }
        }
        _ => None,
    }
}

fn parse_comma_expr_list<'i>(parser: &mut Parser<'i>, ctx: CalcEvalCtx) -> Option<Vec<MathVal>> {
    let mut args = Vec::new();
    loop {
        args.push(parse_add_sub(parser, ctx)?);
        match parser.next() {
            Ok(Token::Comma) => continue,
            Err(_) => break,
            Ok(_) => return None,
        }
    }
    (!args.is_empty()).then_some(args)
}

fn parse_add_sub<'i>(parser: &mut Parser<'i>, ctx: CalcEvalCtx) -> Option<MathVal> {
    let mut lhs = parse_mul_div(parser, ctx)?;
    loop {
        let state = parser.state();
        match parser.next() {
            Ok(Token::Delim('+')) => {
                let rhs = parse_mul_div(parser, ctx)?;
                lhs = combine_add_sub(lhs, rhs, true)?;
            }
            Ok(Token::Delim('-')) => {
                let rhs = parse_mul_div(parser, ctx)?;
                lhs = combine_add_sub(lhs, rhs, false)?;
            }
            _ => {
                parser.reset(&state);
                break;
            }
        }
    }
    Some(lhs)
}

fn parse_mul_div<'i>(parser: &mut Parser<'i>, ctx: CalcEvalCtx) -> Option<MathVal> {
    let mut lhs = parse_unary_factor(parser, ctx)?;
    loop {
        let state = parser.state();
        match parser.next() {
            Ok(Token::Delim('*')) => {
                let rhs = parse_unary_factor(parser, ctx)?;
                lhs = combine_mul(lhs, rhs)?;
            }
            Ok(Token::Delim('/')) => {
                let rhs = parse_unary_factor(parser, ctx)?;
                lhs = combine_div(lhs, rhs)?;
            }
            _ => {
                parser.reset(&state);
                break;
            }
        }
    }
    Some(lhs)
}

fn parse_unary_factor<'i>(parser: &mut Parser<'i>, ctx: CalcEvalCtx) -> Option<MathVal> {
    let state = parser.state();
    match parser.next() {
        Ok(Token::Delim('+')) => parse_unary_factor(parser, ctx),
        Ok(Token::Delim('-')) => {
            let v = parse_unary_factor(parser, ctx)?;
            Some(negate_val(v))
        }
        Ok(Token::ParenthesisBlock) => parser
            .parse_nested_block(|p| {
                let inner = parse_add_sub(p, ctx)
                    .ok_or_else(cssparser::ParseError::<()>::unexpected_token)?;
                if !p.is_exhausted() {
                    return Err(cssparser::ParseError::unexpected_token());
                }
                Ok(inner)
            })
            .ok(),
        Ok(Token::Ident(kw)) => match kw.to_ascii_lowercase().as_str() {
            "infinity" => Some(MathVal::Num(FINITE_INFINITY_PX)),
            "-infinity" => Some(MathVal::Num(-FINITE_INFINITY_PX)),
            "pi" => Some(MathVal::Num(std::f32::consts::PI)),
            "e" => Some(MathVal::Num(std::f32::consts::E)),
            _ => None,
        },
        _ => {
            parser.reset(&state);
            parse_math_or_token(parser, ctx)
        }
    }
}

fn combine_add_sub(a: MathVal, b: MathVal, add: bool) -> Option<MathVal> {
    match (a, b) {
        (MathVal::Num(x), MathVal::Num(y)) => Some(MathVal::Num(if add { x + y } else { x - y })),
        (MathVal::Dim(da), MathVal::Dim(db)) => {
            if let (Some(pa), Some(pb)) = (da.try_fixed_px(), db.try_fixed_px()) {
                Some(MathVal::Dim(DeferredCalc::Px(if add {
                    pa + pb
                } else {
                    pa - pb
                })))
            } else {
                let node = if add {
                    DeferredCalc::Add(Box::new(da), Box::new(db))
                } else {
                    DeferredCalc::Sub(Box::new(da), Box::new(db))
                };
                Some(MathVal::Dim(node))
            }
        }
        _ => None,
    }
}

fn combine_mul(a: MathVal, b: MathVal) -> Option<MathVal> {
    match (a, b) {
        (MathVal::Num(x), MathVal::Num(y)) => Some(MathVal::Num(clamp_finite(x * y))),
        (MathVal::Dim(d), MathVal::Num(s)) | (MathVal::Num(s), MathVal::Dim(d)) => {
            if let Some(px) = d.try_fixed_px() {
                Some(MathVal::Dim(DeferredCalc::Px(clamp_finite(px * s))))
            } else {
                Some(MathVal::Dim(DeferredCalc::Mul(Box::new(d), s)))
            }
        }
        _ => None,
    }
}

fn combine_div(a: MathVal, b: MathVal) -> Option<MathVal> {
    let MathVal::Num(s) = b else {
        return None;
    };
    if s == 0.0 {
        return None;
    }
    match a {
        MathVal::Num(x) => Some(MathVal::Num(clamp_finite(x / s))),
        MathVal::Dim(d) => {
            if let Some(px) = d.try_fixed_px() {
                Some(MathVal::Dim(DeferredCalc::Px(clamp_finite(px / s))))
            } else {
                Some(MathVal::Dim(DeferredCalc::Mul(Box::new(d), 1.0 / s)))
            }
        }
    }
}

fn negate_val(v: MathVal) -> MathVal {
    match v {
        MathVal::Num(n) => MathVal::Num(-n),
        MathVal::Dim(DeferredCalc::Px(p)) => MathVal::Dim(DeferredCalc::Px(-p)),
        MathVal::Dim(DeferredCalc::PctFraction(f)) => MathVal::Dim(DeferredCalc::PctFraction(-f)),
        MathVal::Dim(d) => MathVal::Dim(DeferredCalc::Mul(Box::new(d), -1.0)),
    }
}

fn reduce_min_max(is_min: bool, args: Vec<MathVal>) -> Option<MathVal> {
    if args.iter().all(|v| matches!(v, MathVal::Num(_))) {
        let mut best = if is_min {
            f32::INFINITY
        } else {
            f32::NEG_INFINITY
        };
        for v in args {
            if let MathVal::Num(n) = v {
                best = if is_min { best.min(n) } else { best.max(n) };
            }
        }
        return Some(MathVal::Num(best));
    }
    let dims: Option<Vec<DeferredCalc>> = args.into_iter().map(MathVal::into_dim).collect();
    let dims = dims?;
    if dims.iter().all(|d| !d.has_pct()) {
        let mut best = if is_min {
            f32::INFINITY
        } else {
            f32::NEG_INFINITY
        };
        for d in dims {
            let px = d.eval(0.0);
            best = if is_min { best.min(px) } else { best.max(px) };
        }
        return Some(MathVal::Dim(DeferredCalc::Px(best)));
    }
    let node = if is_min {
        DeferredCalc::Min(dims)
    } else {
        DeferredCalc::Max(dims)
    };
    Some(MathVal::Dim(node))
}

fn reduce_clamp(lo: MathVal, val: MathVal, hi: MathVal) -> Option<MathVal> {
    if let (MathVal::Num(a), MathVal::Num(v), MathVal::Num(b)) = (&lo, &val, &hi) {
        return Some(MathVal::Num(v.min(*b).max(*a)));
    }
    let da = lo.into_dim()?;
    let dv = val.into_dim()?;
    let db = hi.into_dim()?;
    if !da.has_pct() && !dv.has_pct() && !db.has_pct() {
        return Some(MathVal::Dim(DeferredCalc::Px(
            dv.eval(0.0).min(db.eval(0.0)).max(da.eval(0.0)),
        )));
    }
    Some(MathVal::Dim(DeferredCalc::Clamp(
        Box::new(da),
        Box::new(dv),
        Box::new(db),
    )))
}

fn resolve_length_unit(val: f32, unit: &str, ctx: CalcEvalCtx) -> Option<f32> {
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
fn clamp_finite(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(-FINITE_INFINITY_PX, FINITE_INFINITY_PX)
    } else if v.is_sign_positive() {
        FINITE_INFINITY_PX
    } else {
        -FINITE_INFINITY_PX
    }
}
