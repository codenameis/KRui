//! Closed-form compositor-lane animation specs, layer props, and scene patching (Invariants I2, I12, I15).
//!
//! All evaluation is strictly pure closed-form `evaluate_anim(spec, at)` (zero stateful per-frame
//! integration) so the compositor and core input/IME/a11y queries compute bit-identical values from
//! the single `note_presented(t)` timestamp.

use crate::primitives::{DrawPrimitive, PaintScene};
use krui_style::Affine2;
use krui_ui_types::Timestamp;

const CRITICAL_ZETA_TOLERANCE: f64 = 1e-5;
const MAX_DECAY_EXPONENT: f64 = 80.0;
const SPRING_SETTLE_EPSILON: f64 = 0.001;

/// High bit distinguishing a scroll container's inner-content layer from its own box/thumb.
pub const SCROLL_CONTENT_LAYER_BIT: u32 = 1 << 31;
/// Second-highest bit marking a `position: fixed` descendant that skips ancestor scroll layers.
pub const FIXED_NO_SCROLL_LAYER_BIT: u32 = 1 << 30;

/// Identifier linking committed scene primitives to a compositor-animated layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LayerId(pub u32);

impl LayerId {
    /// Sentinel tagging un-animated `position: fixed` primitives so enclosing scroll layers skip them.
    pub const FIXED_UNANIMATED: Self = Self(FIXED_NO_SCROLL_LAYER_BIT | 0x3FFF_FFFF);

    /// Returns the layer id targeting only a scroll container's clipped inner content.
    #[must_use]
    pub const fn scroll_content(node_index: u32) -> Self {
        Self(node_index | SCROLL_CONTENT_LAYER_BIT)
    }

    /// Returns `true` when this layer id represents scroll-content offset rather than self box.
    #[must_use]
    pub const fn is_scroll_content(self) -> bool {
        (self.0 & SCROLL_CONTENT_LAYER_BIT) != 0
    }

    /// Returns `true` when this layer id skips ancestor `scroll_content` offsets (`position: fixed`).
    #[must_use]
    pub const fn is_fixed_no_scroll(self) -> bool {
        (self.0 & FIXED_NO_SCROLL_LAYER_BIT) != 0
    }

    /// Returns this layer's base non-scroll id tagged to skip ancestor `scroll_content` offsets.
    #[must_use]
    pub const fn with_fixed_no_scroll(self) -> Self {
        Self(self.node_index() | FIXED_NO_SCROLL_LAYER_BIT)
    }

    /// Returns the underlying `NodeId.index` without layer marker bits.
    #[must_use]
    pub const fn node_index(self) -> u32 {
        self.0 & !(SCROLL_CONTENT_LAYER_BIT | FIXED_NO_SCROLL_LAYER_BIT)
    }
}

/// Base compositor-mutable properties for one layer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayerProps {
    pub layer_id: LayerId,
    pub parent_layer_id: Option<LayerId>,
    pub base_affine: Affine2,
    pub transform: Affine2,
    pub opacity: f32,
    pub scroll_offset: (f32, f32),
    /// When `true`, ancestor `scroll_content` layers strictly above this layer are skipped.
    pub stops_ancestor_scroll: bool,
}

impl LayerProps {
    #[must_use]
    pub const fn identity(layer_id: LayerId) -> Self {
        Self {
            layer_id,
            parent_layer_id: None,
            base_affine: Affine2::IDENTITY,
            transform: Affine2::IDENTITY,
            opacity: 1.0,
            scroll_offset: (0.0, 0.0),
            stops_ancestor_scroll: false,
        }
    }
}

/// Reusable table of per-layer compositor base properties.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LayerPropsTable {
    pub layers: Vec<LayerProps>,
}

impl LayerPropsTable {
    pub fn clear(&mut self) {
        self.layers.clear();
    }

    pub fn copy_from_reusing_capacity(&mut self, src: &Self) {
        self.layers.clear();
        self.layers.extend_from_slice(&src.layers);
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.layers.is_empty()
    }

    #[must_use]
    pub fn get(&self, id: LayerId) -> Option<&LayerProps> {
        self.layers.iter().find(|l| l.layer_id == id)
    }

    pub fn get_mut(&mut self, id: LayerId) -> Option<&mut LayerProps> {
        self.layers.iter_mut().find(|l| l.layer_id == id)
    }

    pub fn upsert(&mut self, props: LayerProps) {
        if let Some(existing) = self
            .layers
            .iter_mut()
            .find(|l| l.layer_id == props.layer_id)
        {
            *existing = props;
        } else {
            self.layers.push(props);
        }
    }

    pub fn remove_layer(&mut self, id: LayerId) -> bool {
        let before = self.layers.len();
        self.layers.retain(|l| l.layer_id != id);
        self.layers.len() != before
    }
}

/// Scalar channel animated directly inside the compositor pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AnimTarget {
    TranslateX,
    TranslateY,
    ScaleX,
    ScaleY,
    RotateRad,
    Opacity,
    ScrollX,
    ScrollY,
}

/// Closed-form easing / physics curve evaluated purely from elapsed time `t`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AnimCurve {
    Linear,
    CubicBezier {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
    },
    ClosedFormSpring {
        stiffness: f32,
        damping: f32,
        initial_velocity: f32,
    },
}

/// Single closed-form animation spec committed once from UI core to compositor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CompositorAnimSpec {
    pub layer_id: LayerId,
    pub target: AnimTarget,
    pub start_at: Timestamp,
    pub duration_us: u64,
    pub from: f32,
    pub to: f32,
    pub curve: AnimCurve,
}

/// Reusable batch of active compositor animation specs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CompositorAnimBatch {
    pub specs: Vec<CompositorAnimSpec>,
}

impl CompositorAnimBatch {
    pub fn clear(&mut self) {
        self.specs.clear();
    }

    pub fn copy_from_reusing_capacity(&mut self, src: &Self) {
        self.specs.clear();
        self.specs.extend_from_slice(&src.specs);
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.specs.is_empty()
    }

    pub fn upsert(&mut self, mut spec: CompositorAnimSpec) {
        let idx = spec.layer_id.node_index();
        let is_scroll = matches!(spec.target, AnimTarget::ScrollX | AnimTarget::ScrollY);
        spec.layer_id = if is_scroll {
            LayerId::scroll_content(idx)
        } else {
            LayerId(idx)
        };
        if let Some(existing) = self
            .specs
            .iter_mut()
            .find(|s| s.layer_id.node_index() == idx && s.target == spec.target)
        {
            *existing = spec;
        } else {
            self.specs.push(spec);
        }
    }

    pub fn remove_layer_scroll(&mut self, layer_id: LayerId) {
        let idx = layer_id.node_index();
        self.specs.retain(|s| {
            !(s.layer_id.node_index() == idx
                && matches!(s.target, AnimTarget::ScrollX | AnimTarget::ScrollY))
        });
    }

    pub fn remove_layer(&mut self, layer_id: LayerId) {
        let idx = layer_id.node_index();
        self.specs.retain(|s| s.layer_id.node_index() != idx);
    }

    #[must_use]
    pub fn has_layer(&self, layer_id: LayerId) -> bool {
        let idx = layer_id.node_index();
        self.specs.iter().any(|s| s.layer_id.node_index() == idx)
    }

    #[must_use]
    pub fn has_transform_for(&self, layer_id: LayerId) -> bool {
        let idx = layer_id.node_index();
        self.specs.iter().any(|s| {
            s.layer_id.node_index() == idx
                && matches!(
                    s.target,
                    AnimTarget::TranslateX
                        | AnimTarget::TranslateY
                        | AnimTarget::ScaleX
                        | AnimTarget::ScaleY
                        | AnimTarget::RotateRad
                )
        })
    }

    #[must_use]
    pub fn has_scroll_for(&self, layer_id: LayerId) -> bool {
        let idx = layer_id.node_index();
        self.specs.iter().any(|s| {
            s.layer_id.node_index() == idx
                && matches!(s.target, AnimTarget::ScrollX | AnimTarget::ScrollY)
        })
    }

    #[must_use]
    pub fn has_non_scroll_for(&self, layer_id: LayerId) -> bool {
        let idx = layer_id.node_index();
        self.specs.iter().any(|s| {
            s.layer_id.node_index() == idx
                && !matches!(s.target, AnimTarget::ScrollX | AnimTarget::ScrollY)
        })
    }

    #[must_use]
    pub fn has_opacity_for(&self, layer_id: LayerId) -> bool {
        let idx = layer_id.node_index();
        self.specs
            .iter()
            .any(|s| s.layer_id.node_index() == idx && s.target == AnimTarget::Opacity)
    }

    /// Returns `true` if any spec has not yet finished at `at`.
    #[must_use]
    pub fn has_active(&self, at: Timestamp) -> bool {
        self.specs.iter().any(|s| !evaluate_anim(s, at).1)
    }

    /// Evaluates the combined delta `(transform, opacity_mul, scroll_delta)` for `layer_id` at `at`.
    #[must_use]
    pub fn sample_layer(&self, layer_id: LayerId, at: Timestamp) -> (Affine2, f32, (f32, f32)) {
        let want_scroll = layer_id.is_scroll_content();
        let idx = layer_id.node_index();
        let mut acc = SampleAccum::default();
        for spec in &self.specs {
            if spec.layer_id.node_index() != idx || is_scroll_target(spec.target) != want_scroll {
                continue;
            }
            let (v, _) = evaluate_anim(spec, at);
            if v.is_finite() {
                acc.fold(spec.target, v);
            }
        }
        acc.into_delta(want_scroll)
    }
}

#[inline]
const fn is_scroll_target(target: AnimTarget) -> bool {
    matches!(target, AnimTarget::ScrollX | AnimTarget::ScrollY)
}

#[derive(Clone, Copy)]
struct SampleAccum {
    tx: f32,
    ty: f32,
    sx: f32,
    sy: f32,
    rot: f32,
    op: f32,
    scx: f32,
    scy: f32,
}

impl Default for SampleAccum {
    fn default() -> Self {
        Self {
            tx: 0.0,
            ty: 0.0,
            sx: 1.0,
            sy: 1.0,
            rot: 0.0,
            op: 1.0,
            scx: 0.0,
            scy: 0.0,
        }
    }
}

impl SampleAccum {
    fn fold(&mut self, target: AnimTarget, v: f32) {
        match target {
            AnimTarget::TranslateX => self.tx = v,
            AnimTarget::TranslateY => self.ty = v,
            AnimTarget::ScaleX => self.sx = v,
            AnimTarget::ScaleY => self.sy = v,
            AnimTarget::RotateRad => self.rot = v,
            AnimTarget::Opacity => self.op = v.clamp(0.0, 1.0),
            AnimTarget::ScrollX => self.scx = v,
            AnimTarget::ScrollY => self.scy = v,
        }
    }

    fn into_delta(self, want_scroll: bool) -> (Affine2, f32, (f32, f32)) {
        if want_scroll {
            return (Affine2::IDENTITY, 1.0, (self.scx, self.scy));
        }
        let mut affine = Affine2::scale(self.sx, self.sy);
        if self.rot.abs() > 1e-6 {
            let (sin_r, cos_r) = self.rot.sin_cos();
            let rot_tx = Affine2 {
                a: cos_r,
                b: sin_r,
                c: -sin_r,
                d: cos_r,
                tx: 0.0,
                ty: 0.0,
            };
            affine = rot_tx * affine;
        }
        affine.tx = self.tx;
        affine.ty = self.ty;
        (affine, self.op, (0.0, 0.0))
    }
}

/// Evaluates `spec` purely from `at` with zero mutable integration state (Invariant I2).
/// Returns `(value, finished)`.
#[must_use]
pub fn evaluate_anim(spec: &CompositorAnimSpec, at: Timestamp) -> (f32, bool) {
    if !spec.from.is_finite() || !spec.to.is_finite() {
        return (0.0, true);
    }
    let elapsed_us = at.saturating_duration_since(spec.start_at);
    let (v, done) = match spec.curve {
        AnimCurve::Linear => {
            if spec.duration_us == 0 || elapsed_us >= spec.duration_us {
                return (spec.to, true);
            }
            let t = (elapsed_us as f64 / spec.duration_us as f64).clamp(0.0, 1.0) as f32;
            (spec.from + (spec.to - spec.from) * t, false)
        }
        AnimCurve::CubicBezier { x1, y1, x2, y2 } => {
            if spec.duration_us == 0 || elapsed_us >= spec.duration_us {
                return (spec.to, true);
            }
            let raw = (elapsed_us as f64 / spec.duration_us as f64).clamp(0.0, 1.0) as f32;
            let eased = sample_cubic_bezier(raw, x1, y1, x2, y2);
            (spec.from + (spec.to - spec.from) * eased, false)
        }
        AnimCurve::ClosedFormSpring {
            stiffness,
            damping,
            initial_velocity,
        } => {
            let dt_secs = (elapsed_us as f64 * 1e-6) as f32;
            let (pos, vel) = eval_closed_form_spring(
                spec.from,
                initial_velocity,
                spec.to,
                stiffness,
                damping,
                dt_secs,
            );
            let settled = vel == 0.0 && (pos - spec.to).abs() <= SPRING_SETTLE_EPSILON as f32;
            let timed_out = spec.duration_us > 0 && elapsed_us >= spec.duration_us;
            if settled || timed_out {
                (spec.to, true)
            } else {
                (pos, false)
            }
        }
    };
    if v.is_finite() {
        (v, done)
    } else {
        (0.0, true)
    }
}

/// Bit-exact mirror of `krui_signals::step_analytical_spring` for Sans-IO scene/compositor reuse.
fn eval_closed_form_spring(
    pos: f32,
    vel: f32,
    target: f32,
    stiffness: f32,
    damping: f32,
    dt: f32,
) -> (f32, f32) {
    if !target.is_finite() {
        return (0.0, 0.0);
    }
    if !pos.is_finite() || !vel.is_finite() {
        return (target, 0.0);
    }
    if !dt.is_finite() || dt <= 0.0 {
        return (pos, vel);
    }
    let k = stiffness as f64;
    if !k.is_finite() || k <= 1e-6 {
        return (target, 0.0);
    }
    if !damping.is_finite() || !stiffness.is_finite() {
        return (target, 0.0);
    }
    let c = (damping as f64).max(0.0);
    let t = dt as f64;
    let x0 = (pos as f64) - (target as f64);
    let v0 = vel as f64;

    if x0.abs() < SPRING_SETTLE_EPSILON && v0.abs() < SPRING_SETTLE_EPSILON {
        return (target, 0.0);
    }
    let omega0 = k.sqrt();
    let zeta = c / (2.0 * omega0);
    let (x_next, v_next) = if zeta < 1.0 - CRITICAL_ZETA_TOLERANCE {
        let decay_arg = zeta * omega0 * t;
        if decay_arg > MAX_DECAY_EXPONENT {
            (0.0, 0.0)
        } else {
            let omega_d = omega0 * (1.0 - zeta * zeta).sqrt();
            let env = (-decay_arg).exp();
            let (sin_wt, cos_wt) = (omega_d * t).sin_cos();
            let b = (v0 + zeta * omega0 * x0) / omega_d;
            (
                env * (x0 * cos_wt + b * sin_wt),
                env * (v0 * cos_wt - (zeta * omega0 * b + omega_d * x0) * sin_wt),
            )
        }
    } else if zeta <= 1.0 + CRITICAL_ZETA_TOLERANCE {
        let decay_arg = omega0 * t;
        if decay_arg > MAX_DECAY_EXPONENT {
            (0.0, 0.0)
        } else {
            let env = (-decay_arg).exp();
            let b = v0 + omega0 * x0;
            (env * (x0 + b * t), env * (v0 - omega0 * b * t))
        }
    } else {
        let root_term = (zeta * zeta - 1.0).sqrt();
        let r2 = -omega0 * (zeta + root_term);
        let r1 = if zeta + root_term > 0.0 {
            -omega0 / (zeta + root_term)
        } else {
            -omega0 * (zeta - root_term)
        };
        let denom = r1 - r2;
        let c1 = (v0 - r2 * x0) / denom;
        let c2 = x0 - c1;
        let e1 = if -r1 * t > MAX_DECAY_EXPONENT {
            0.0
        } else {
            (r1 * t).exp()
        };
        let e2 = if -r2 * t > MAX_DECAY_EXPONENT {
            0.0
        } else {
            (r2 * t).exp()
        };
        (c1 * e1 + c2 * e2, c1 * r1 * e1 + c2 * r2 * e2)
    };
    if !x_next.is_finite() || !v_next.is_finite() {
        return (target, 0.0);
    }
    let next_pos = ((target as f64) + x_next) as f32;
    let next_vel = v_next as f32;
    if !next_pos.is_finite()
        || !next_vel.is_finite()
        || (x_next.abs() < SPRING_SETTLE_EPSILON && v_next.abs() < SPRING_SETTLE_EPSILON)
    {
        (target, 0.0)
    } else {
        (next_pos, next_vel)
    }
}

fn sample_cubic_bezier(x: f32, x1: f32, y1: f32, x2: f32, y2: f32) -> f32 {
    if !(x.is_finite() && x1.is_finite() && y1.is_finite() && x2.is_finite() && y2.is_finite()) {
        return if x.is_finite() {
            x.clamp(0.0, 1.0)
        } else {
            0.0
        };
    }
    let (x1, x2) = (x1.clamp(0.0, 1.0), x2.clamp(0.0, 1.0));
    let target = x.clamp(0.0, 1.0);
    let (mut lo, mut hi, mut u) = (0.0_f32, 1.0_f32, target);
    for _ in 0..8 {
        let bx = bezier_eval(u, x1, x2) - target;
        if bx.abs() < 1e-5 {
            break;
        }
        let dbx = bezier_deriv(u, x1, x2);
        if dbx.abs() > 1e-5 {
            let next = (u - bx / dbx).clamp(lo, hi);
            if bx < 0.0 {
                lo = u;
            } else {
                hi = u;
            }
            u = next;
        } else {
            if bx < 0.0 {
                lo = u;
            } else {
                hi = u;
            }
            u = 0.5 * (lo + hi);
        }
    }
    let out = bezier_eval(u, y1, y2);
    if out.is_finite() { out } else { target }
}

#[inline]
fn bezier_eval(t: f32, p1: f32, p2: f32) -> f32 {
    let inv = 1.0 - t;
    3.0 * inv * inv * t * p1 + 3.0 * inv * t * t * p2 + t * t * t
}

#[inline]
fn bezier_deriv(t: f32, p1: f32, p2: f32) -> f32 {
    let inv = 1.0 - t;
    3.0 * inv * inv * p1 + 6.0 * inv * t * (p2 - p1) + 3.0 * t * t * (1.0 - p2)
}

struct EvaluatedLayer {
    id: LayerId,
    parent_idx: Option<usize>,
    stops_ancestor_scroll: bool,
    world_step: Affine2,
    op_mul: f32,
}

fn spec_target_layer_id(spec: &CompositorAnimSpec) -> LayerId {
    if is_scroll_target(spec.target) {
        LayerId::scroll_content(spec.layer_id.node_index())
    } else {
        LayerId(spec.layer_id.node_index())
    }
}

fn build_evaluated_layers(
    layers: &LayerPropsTable,
    anims: &CompositorAnimBatch,
    at: Timestamp,
) -> (Vec<EvaluatedLayer>, bool) {
    let mut ids: Vec<LayerId> = Vec::with_capacity(layers.layers.len() + anims.specs.len());
    ids.extend(layers.layers.iter().map(|l| l.layer_id));
    ids.extend(anims.specs.iter().map(spec_target_layer_id));
    ids.sort_unstable_by_key(|id| id.0);
    ids.dedup();
    let mut slots: Vec<(LayerProps, SampleAccum)> = ids
        .iter()
        .map(|&id| (LayerProps::identity(id), SampleAccum::default()))
        .collect();
    for l in &layers.layers {
        if let Ok(idx) = ids.binary_search_by_key(&l.layer_id.0, |id| id.0) {
            slots[idx].0 = *l;
        }
    }
    let mut any_active = false;
    for spec in &anims.specs {
        let (v, done) = evaluate_anim(spec, at);
        any_active |= !done;
        if v.is_finite()
            && let Ok(idx) = ids.binary_search_by_key(&spec_target_layer_id(spec).0, |id| id.0)
        {
            slots[idx].1.fold(spec.target, v);
        }
    }
    let evals = slots
        .into_iter()
        .map(|(lp, acc)| {
            let (anim_tx, anim_op, anim_sc) = acc.into_delta(lp.layer_id.is_scroll_content());
            let mut step_tx = anim_tx * lp.transform;
            step_tx.tx -= lp.scroll_offset.0 + anim_sc.0;
            step_tx.ty -= lp.scroll_offset.1 + anim_sc.1;
            let world_step = if lp.base_affine == Affine2::IDENTITY {
                step_tx
            } else if let Some(inv) = lp.base_affine.inverse() {
                lp.base_affine * step_tx * inv
            } else {
                step_tx
            };
            let parent_idx = lp
                .parent_layer_id
                .and_then(|p| ids.binary_search_by_key(&p.0, |id| id.0).ok());
            EvaluatedLayer {
                id: lp.layer_id,
                parent_idx,
                stops_ancestor_scroll: lp.stops_ancestor_scroll,
                world_step,
                op_mul: lp.opacity * anim_op,
            }
        })
        .collect();
    (evals, any_active)
}

fn collect_layer_idx_chain(
    start_idx: usize,
    evals: &[EvaluatedLayer],
    inline: &mut [usize; 32],
    overflow: &mut Vec<usize>,
) -> usize {
    overflow.clear();
    let (mut depth, mut cur) = (0_usize, Some(start_idx));
    while let Some(ci) = cur {
        if depth < inline.len() {
            if inline[..depth].contains(&ci) {
                break;
            }
            inline[depth] = ci;
        } else {
            if inline.contains(&ci) || overflow.contains(&ci) {
                break;
            }
            overflow.push(ci);
        }
        depth += 1;
        cur = evals[ci].parent_idx;
    }
    depth
}

#[inline]
fn chain_idx_at(idx: usize, inline: &[usize; 32], overflow: &[usize]) -> usize {
    if idx < inline.len() {
        inline[idx]
    } else {
        overflow[idx - inline.len()]
    }
}

struct PushDedupState {
    layer_marks: Vec<(usize, usize)>,
    applied_op: Vec<LayerId>,
    applied_persp_tx: Vec<LayerId>,
}

impl PushDedupState {
    fn new() -> Self {
        Self {
            layer_marks: Vec::new(),
            applied_op: Vec::new(),
            applied_persp_tx: Vec::new(),
        }
    }

    fn pop(&mut self) {
        if let Some((op_len, tx_len)) = self.layer_marks.pop() {
            self.applied_op.truncate(op_len);
            self.applied_persp_tx.truncate(tx_len);
        }
    }

    fn push_mark(&mut self) {
        self.layer_marks
            .push((self.applied_op.len(), self.applied_persp_tx.len()));
    }

    fn record_layer(&mut self, cid: LayerId, is_persp_push: bool) {
        if !self.applied_op.contains(&cid) {
            self.applied_op.push(cid);
        }
        if is_persp_push && !self.applied_persp_tx.contains(&cid) {
            self.applied_persp_tx.push(cid);
        }
    }
}

/// Applies `layers` + closed-form `anims` evaluated at `at` onto `base` into reusable buffer `out`.
/// Returns `true` when at least one animation remains active at `at`.
pub fn apply_compositor_anims_to_scene(
    base: &PaintScene,
    out: &mut PaintScene,
    layers: &LayerPropsTable,
    anims: &CompositorAnimBatch,
    at: Timestamp,
) -> bool {
    out.copy_from_reusing_capacity(base);
    if base.prim_layer_ids.is_empty() || (layers.is_empty() && anims.is_empty()) {
        return false;
    }
    let (evals, any_active) = build_evaluated_layers(layers, anims, at);
    let count = out.primitives.len().min(base.prim_layer_ids.len());
    let (mut dedup, mut inline, mut overflow) = (PushDedupState::new(), [0_usize; 32], Vec::new());
    let mut last_lookup: Option<(LayerId, Option<usize>)> = None;
    for i in 0..count {
        if matches!(out.primitives[i], DrawPrimitive::PopLayer) {
            dedup.pop();
            continue;
        }
        let is_push = matches!(out.primitives[i], DrawPrimitive::PushLayer { .. });
        let is_persp_push = matches!(
            &out.primitives[i],
            DrawPrimitive::PushLayer { extras: Some(ex), .. } if ex.perspective.is_some()
        );
        if is_push {
            dedup.push_mark();
        }
        let Some(raw_lid) = base.prim_layer_ids[i].filter(|&id| id != LayerId::FIXED_UNANIMATED)
        else {
            continue;
        };
        let skip_all_scrolls = raw_lid.is_fixed_no_scroll();
        let start_lid = if skip_all_scrolls {
            LayerId(raw_lid.node_index())
        } else {
            raw_lid
        };
        let start_idx = match last_lookup {
            Some((k, idx)) if k == start_lid => idx,
            _ => {
                let idx = evals.binary_search_by_key(&start_lid.0, |e| e.id.0).ok();
                last_lookup = Some((start_lid, idx));
                idx
            }
        };
        let Some(start_idx) = start_idx else {
            continue;
        };
        let depth = collect_layer_idx_chain(start_idx, &evals, &mut inline, &mut overflow);
        let stop_scroll_above_idx = (!skip_all_scrolls)
            .then(|| {
                (0..depth)
                    .find(|&idx| evals[chain_idx_at(idx, &inline, &overflow)].stops_ancestor_scroll)
            })
            .flatten();
        let (mut combined_tx, mut combined_op) = (Affine2::IDENTITY, 1.0_f32);
        for idx in (0..depth).rev() {
            let ev = &evals[chain_idx_at(idx, &inline, &overflow)];
            if ev.id.is_scroll_content()
                && (skip_all_scrolls || stop_scroll_above_idx.is_some_and(|stop| idx > stop))
            {
                continue;
            }
            if !dedup.applied_persp_tx.contains(&ev.id) {
                combined_tx = combined_tx * ev.world_step;
            }
            if !dedup.applied_op.contains(&ev.id) {
                combined_op = (combined_op * ev.op_mul).clamp(0.0, 1.0);
            }
            if is_push {
                dedup.record_layer(ev.id, is_persp_push);
            }
        }
        out.primitives[i].apply_compositor_delta(combined_tx, combined_op);
    }
    any_active
}
