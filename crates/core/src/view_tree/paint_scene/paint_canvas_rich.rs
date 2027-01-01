//! Mixed vector, text, and raster-image `<canvas>` primitive emission split out of [`super::paint_canvas`].

mod rich_text;
use self::rich_text::{
    emit_interleaved_primitive_cmd, extract_axis_rect_from_segments, intersect_active_rect_clips,
};
use crate::view_tree::clip_shape::ClipState;
use crate::view_tree::{NodeId, ViewTreeInner};
use krui_scene::{DrawPrimitive, PaintScene};
use krui_style::Affine2;
use krui_style::LayoutRect;
use krui_ui_types::{CanvasCommand, CanvasFillRule, PathSegment};
use std::sync::Arc;

#[derive(Clone, Copy)]
pub(super) struct CanvasPaintTarget {
    pub(super) world_rect: LayoutRect,
    pub(super) clip: ClipState,
    pub(super) transform: Affine2,
    pub(super) opacity: f32,
}

pub(super) fn emit_canvas_commands_to_scene(
    inner: &mut ViewTreeInner,
    node_id: NodeId,
    target: CanvasPaintTarget,
    scene: &mut PaintScene,
) {
    let CanvasPaintTarget {
        world_rect,
        clip,
        transform: effective_transform,
        opacity: effective_opacity,
    } = target;
    let Some(commands) = inner
        .dom
        .sparse()
        .canvases
        .get(&node_id)
        .map(|cv| cv.canvas_commands.clone())
    else {
        return;
    };
    if commands.is_empty() {
        return;
    }
    let has_rich = commands.iter().any(|cmd| {
        matches!(
            cmd,
            CanvasCommand::DrawText { .. } | CanvasCommand::DrawImage { .. }
        )
    });
    if !has_rich {
        let clip_arc = scene.intern_clip(clip.rect, clip.radii);
        scene.primitives.push(DrawPrimitive::CanvasBatch {
            viewport: world_rect,
            clip: clip_arc,
            transform: effective_transform,
            opacity: effective_opacity,
            commands,
        });
        return;
    }
    emit_interleaved_canvas_batches(inner, target, &commands, scene);
}

#[derive(Default)]
pub(super) struct CanvasEmitState {
    pub(super) local_tx: Affine2,
    pub(super) clips: Vec<(Affine2, Vec<PathSegment>, CanvasFillRule)>,
    pub(super) pending: Vec<CanvasCommand>,
    pub(super) pending_seeded: bool,
}

impl CanvasEmitState {
    fn seed_if_needed(&mut self) {
        if self.pending_seeded {
            return;
        }
        self.pending_seeded = true;
        for (clip_tx, segs, rule) in &self.clips {
            self.pending.push(CanvasCommand::SetTransform(*clip_tx));
            self.pending.push(CanvasCommand::PushClip {
                segments: segs.clone(),
                fill_rule: *rule,
            });
        }
        if self.local_tx != Affine2::IDENTITY || !self.clips.is_empty() {
            self.pending
                .push(CanvasCommand::SetTransform(self.local_tx));
        }
    }

    pub(super) fn flush_batch(
        &mut self,
        world_rect: LayoutRect,
        clip: ClipState,
        effective_transform: Affine2,
        effective_opacity: f32,
        scene: &mut PaintScene,
    ) {
        if self.pending.is_empty() {
            self.pending_seeded = false;
            return;
        }
        for _ in 0..self.clips.len() {
            self.pending.push(CanvasCommand::PopClip);
        }
        let cmds: Arc<[CanvasCommand]> = Arc::from(std::mem::take(&mut self.pending));
        self.pending_seeded = false;
        let clip_arc = scene.intern_clip(clip.rect, clip.radii);
        scene.primitives.push(DrawPrimitive::CanvasBatch {
            viewport: world_rect,
            clip: clip_arc,
            transform: effective_transform,
            opacity: effective_opacity,
            commands: cmds,
        });
    }
}

#[derive(Clone, Copy)]
pub(super) struct CanvasEmitCtx {
    pub(super) world_rect: LayoutRect,
    pub(super) clip: ClipState,
    pub(super) effective_transform: Affine2,
    pub(super) effective_opacity: f32,
    pub(super) canvas_origin: Affine2,
}

fn emit_interleaved_canvas_batches(
    inner: &mut ViewTreeInner,
    target: CanvasPaintTarget,
    commands: &[CanvasCommand],
    scene: &mut PaintScene,
) {
    let CanvasPaintTarget {
        world_rect,
        clip,
        transform: effective_transform,
        opacity: effective_opacity,
    } = target;
    let mut state = CanvasEmitState::default();
    let ctx = CanvasEmitCtx {
        world_rect,
        clip,
        effective_transform,
        effective_opacity,
        canvas_origin: effective_transform * Affine2::translation(world_rect.x, world_rect.y),
    };
    for cmd in commands {
        emit_interleaved_canvas_cmd(&mut state, inner, cmd, ctx, scene);
    }
    state.flush_batch(
        world_rect,
        clip,
        effective_transform,
        effective_opacity,
        scene,
    );
}

fn emit_interleaved_canvas_cmd(
    state: &mut CanvasEmitState,
    inner: &mut ViewTreeInner,
    cmd: &CanvasCommand,
    ctx: CanvasEmitCtx,
    scene: &mut PaintScene,
) {
    match cmd {
        CanvasCommand::SetTransform(m) => {
            state.local_tx = *m;
            if state.pending_seeded {
                state.pending.push(CanvasCommand::SetTransform(*m));
            }
        }
        CanvasCommand::PushClip {
            segments,
            fill_rule,
        } => {
            state.seed_if_needed();
            state
                .clips
                .push((state.local_tx, segments.clone(), *fill_rule));
            state.pending.push(cmd.clone());
        }
        CanvasCommand::PopClip => {
            drop(state.clips.pop());
            if state.pending_seeded {
                state.pending.push(CanvasCommand::PopClip);
            }
        }
        CanvasCommand::DrawText { .. } | CanvasCommand::DrawImage { .. } => {
            emit_interleaved_primitive_cmd(state, inner, cmd, ctx, scene);
        }
        CanvasCommand::FillRect {
            x,
            y,
            w,
            h,
            radius,
            color,
        } if clips_are_all_axis_rects(ctx.canvas_origin, &state.clips) => {
            emit_interleaved_fill_rect(
                state,
                ctx,
                CanvasFillRectSpec {
                    rect: LayoutRect {
                        x: *x,
                        y: *y,
                        width: *w,
                        height: *h,
                    },
                    radius: *radius,
                    color: *color,
                },
                scene,
            );
        }
        vector_cmd @ (CanvasCommand::FillRect { .. }
        | CanvasCommand::StrokeRect { .. }
        | CanvasCommand::FillCircle { .. }
        | CanvasCommand::StrokeLine { .. }
        | CanvasCommand::FillPath { .. }
        | CanvasCommand::StrokePath { .. }
        | CanvasCommand::FillGradient { .. }
        | CanvasCommand::FillRectsBatch { .. }
        | CanvasCommand::StrokePolyline { .. }
        | CanvasCommand::StrokeSegmentsBatch { .. }
        | CanvasCommand::DrawMarkersBatch { .. }) => {
            state.seed_if_needed();
            state.pending.push(vector_cmd.clone());
        }
    }
}

fn clips_are_all_axis_rects(
    canvas_origin: Affine2,
    clips: &[(Affine2, Vec<PathSegment>, CanvasFillRule)],
) -> bool {
    clips.iter().all(|(clip_tx, segs, _)| {
        let combined = canvas_origin * *clip_tx;
        combined.b.abs() <= 1e-4
            && combined.c.abs() <= 1e-4
            && extract_axis_rect_from_segments(segs).is_some()
    })
}

struct CanvasFillRectSpec {
    rect: LayoutRect,
    radius: f32,
    color: krui_style::Color,
}

fn emit_interleaved_fill_rect(
    state: &mut CanvasEmitState,
    ctx: CanvasEmitCtx,
    fill: CanvasFillRectSpec,
    scene: &mut PaintScene,
) {
    state.flush_batch(
        ctx.world_rect,
        ctx.clip,
        ctx.effective_transform,
        ctx.effective_opacity,
        scene,
    );
    let CanvasFillRectSpec {
        rect,
        radius,
        color,
    } = fill;
    if rect.width <= 0.0 || rect.height <= 0.0 || color.a == 0 || ctx.effective_opacity <= 0.0 {
        return;
    }
    let eff_clip = intersect_active_rect_clips(ctx.clip, ctx.canvas_origin, &state.clips);
    let prim_tx = ctx.canvas_origin * state.local_tx;
    let r = radius.max(0.0);
    let clip_arc = scene.intern_clip(eff_clip.rect, eff_clip.radii);
    scene.primitives.push(DrawPrimitive::StyledBox {
        rect,
        clip: clip_arc,
        transform: prim_tx,
        opacity: ctx.effective_opacity,
        background_color: color,
        border_color: krui_style::Color::TRANSPARENT,
        border_width: 0.0,
        corner_radii: [r; 4],
        effects: None,
    });
}
