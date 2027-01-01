//! CSS math expression evaluator (`calc`, `min`, `max`, `clamp`, `abs`, `sign`, `round`)
//! and typed length/percentage/angle/duration unit resolution.

mod reduce;
mod units;

use cssparser::{Parser, Token};
use krui_style::Dimension;
use reduce::{combine_add_sub, combine_div, combine_mul, negate_val, reduce_clamp, reduce_min_max};
pub(crate) use units::{
    CalcEvalCtx, UNIT_CQ, VP_UNIT_H, VP_UNIT_W, record_vp_unit_mask, reset_vp_unit_mask,
    take_vp_unit_mask,
};
use units::{FINITE_INFINITY_PX, resolve_length_unit};

const MAX_CALC_NESTING_DEPTH: usize = 64;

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
    pub(crate) const fn from_krui_dimension(dim: Dimension) -> Self {
        match dim {
            Dimension::Auto => Self::Auto,
            Dimension::Px(p) => Self::Px(p),
            Dimension::Percent(p) => Self::Percent(p),
        }
    }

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

#[derive(Clone, Copy)]
enum UnitKind {
    Length,
    Angle,
}

#[derive(Clone)]
pub(super) enum MathVal {
    Num(f32),
    Dim(DeferredCalc),
}

impl MathVal {
    pub(super) fn into_dim(self) -> Option<DeferredCalc> {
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
    let val = parse_math_or_token(&mut parser, ctx, UnitKind::Length, 0)?;
    if !parser.is_exhausted() {
        return None;
    }
    let dim = val.into_dim()?;
    match dim {
        DeferredCalc::Px(px) if px.is_finite() => Some(CssDimValue::Px(px)),
        DeferredCalc::PctFraction(frac) if frac.is_finite() && (frac * 100.0).is_finite() => {
            Some(CssDimValue::Percent(frac * 100.0))
        }
        DeferredCalc::Px(_) | DeferredCalc::PctFraction(_) => None,
        other => match other.try_fixed_px() {
            Some(px) if px.is_finite() => Some(CssDimValue::Px(px)),
            Some(_) => None,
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
    let val = parse_math_or_token(&mut parser, ctx, UnitKind::Length, 0)?;
    if !parser.is_exhausted() {
        return None;
    }
    match val {
        MathVal::Num(n) if n.is_finite() => Some(n),
        _ => None,
    }
}

/// Parses an angle (`deg`, `rad`, `grad`, `turn`, `0`, or angle math `calc`/`min`/`max`/`clamp`) in degrees.
pub(crate) fn parse_angle_deg(raw: &str) -> Option<f32> {
    let mut parser = Parser::new(raw.trim());
    let val = parse_math_or_token(&mut parser, CalcEvalCtx::default(), UnitKind::Angle, 0)?;
    if !parser.is_exhausted() {
        return None;
    }
    let deg = match val {
        MathVal::Dim(d) => d.try_fixed_px()?,
        MathVal::Num(0.0) => 0.0,
        MathVal::Num(_) => return None,
    };
    deg.is_finite().then_some(deg)
}

/// Parses CSS time (`150ms`, `0.2s`) in signed milliseconds.
pub(crate) fn parse_duration_ms(raw: &str) -> Option<i32> {
    let mut parser = Parser::new(raw.trim());
    let ms = match parser.next() {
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

fn parse_math_or_token<'i>(
    parser: &mut Parser<'i>,
    ctx: CalcEvalCtx,
    unit_kind: UnitKind,
    depth: usize,
) -> Option<MathVal> {
    if depth >= MAX_CALC_NESTING_DEPTH {
        return None;
    }
    let state = parser.state();
    match parser.next() {
        Ok(Token::Number { value, .. }) => Some(MathVal::Num(*value)),
        Ok(Token::Percentage { unit_value, .. }) => match unit_kind {
            UnitKind::Length => Some(MathVal::Dim(DeferredCalc::PctFraction(*unit_value))),
            UnitKind::Angle => None,
        },
        Ok(Token::Dimension { value, unit, .. }) => {
            let v = match unit_kind {
                UnitKind::Length => resolve_length_unit(*value, unit, ctx)?,
                UnitKind::Angle => unit_angle_deg(*value, unit)?,
            };
            Some(MathVal::Dim(DeferredCalc::Px(v)))
        }
        Ok(Token::Function(name)) => {
            let fname = name.to_ascii_lowercase();
            parser
                .parse_nested_block(|p| {
                    parse_math_function(&fname, p, ctx, unit_kind, depth + 1)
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
    unit_kind: UnitKind,
    depth: usize,
) -> Option<MathVal> {
    if depth >= MAX_CALC_NESTING_DEPTH {
        return None;
    }
    match name {
        "calc" => {
            let v = parse_add_sub(parser, ctx, unit_kind, depth)?;
            parser.is_exhausted().then_some(v)
        }
        "min" | "max" => {
            let args = parse_comma_expr_list(parser, ctx, unit_kind, depth)?;
            reduce_min_max(name == "min", args)
        }
        "clamp" => {
            let args = parse_comma_expr_list(parser, ctx, unit_kind, depth)?;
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
            let v = parse_add_sub(parser, ctx, unit_kind, depth)?;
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
            let v = parse_add_sub(parser, ctx, unit_kind, depth)?;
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

fn parse_comma_expr_list<'i>(
    parser: &mut Parser<'i>,
    ctx: CalcEvalCtx,
    unit_kind: UnitKind,
    depth: usize,
) -> Option<Vec<MathVal>> {
    let mut args = Vec::new();
    loop {
        args.push(parse_add_sub(parser, ctx, unit_kind, depth)?);
        match parser.next() {
            Ok(Token::Comma) => continue,
            Err(_) => break,
            Ok(_) => return None,
        }
    }
    (!args.is_empty()).then_some(args)
}

fn parse_add_sub<'i>(
    parser: &mut Parser<'i>,
    ctx: CalcEvalCtx,
    unit_kind: UnitKind,
    depth: usize,
) -> Option<MathVal> {
    let mut lhs = parse_mul_div(parser, ctx, unit_kind, depth)?;
    loop {
        let state = parser.state();
        match parser.next() {
            Ok(Token::Delim('+')) => {
                let rhs = parse_mul_div(parser, ctx, unit_kind, depth)?;
                lhs = combine_add_sub(lhs, rhs, true)?;
            }
            Ok(Token::Delim('-')) => {
                let rhs = parse_mul_div(parser, ctx, unit_kind, depth)?;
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

fn parse_mul_div<'i>(
    parser: &mut Parser<'i>,
    ctx: CalcEvalCtx,
    unit_kind: UnitKind,
    depth: usize,
) -> Option<MathVal> {
    let mut lhs = parse_unary_factor(parser, ctx, unit_kind, depth)?;
    loop {
        let state = parser.state();
        match parser.next() {
            Ok(Token::Delim('*')) => {
                let rhs = parse_unary_factor(parser, ctx, unit_kind, depth)?;
                lhs = combine_mul(lhs, rhs)?;
            }
            Ok(Token::Delim('/')) => {
                let rhs = parse_unary_factor(parser, ctx, unit_kind, depth)?;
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

fn parse_unary_factor<'i>(
    parser: &mut Parser<'i>,
    ctx: CalcEvalCtx,
    unit_kind: UnitKind,
    depth: usize,
) -> Option<MathVal> {
    if depth >= MAX_CALC_NESTING_DEPTH {
        return None;
    }
    let state = parser.state();
    match parser.next() {
        Ok(Token::Delim('+')) => parse_unary_factor(parser, ctx, unit_kind, depth + 1),
        Ok(Token::Delim('-')) => {
            let v = parse_unary_factor(parser, ctx, unit_kind, depth + 1)?;
            Some(negate_val(v))
        }
        Ok(Token::ParenthesisBlock) => parser
            .parse_nested_block(|p| {
                let inner = parse_add_sub(p, ctx, unit_kind, depth + 1)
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
            parse_math_or_token(parser, ctx, unit_kind, depth)
        }
    }
}
