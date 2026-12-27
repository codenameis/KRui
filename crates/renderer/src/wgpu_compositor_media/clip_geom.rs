//! Rounded-corner clip intersection checks for Wgpu canvas mesh layers.

use crate::wgpu_frame_resources::RecordEnv;
use krui_layout::LayoutRect;

struct RoundedCornerClipSpec {
    clip: LayoutRect,
    radii: [f32; 4],
    surface_scale: f32,
    phys_w: f32,
    phys_h: f32,
}

pub(super) fn canvas_needs_rounded_layer(
    verts: &[crate::tessellate_vertex::GpuVertex],
    indices: &[u32],
    clip: Option<LayoutRect>,
    (clip_radius, clip_radii): (f32, [f32; 4]),
    env: &RecordEnv<'_>,
) -> bool {
    let max_r = clip_radii.into_iter().fold(clip_radius, f32::max);
    let Some(clip_rect) = clip.filter(|_| (max_r * env.sf.surface_scale) > 0.5) else {
        return false;
    };
    let radii = if clip_radii.into_iter().any(|r| r > 0.0) {
        clip_radii
    } else {
        [clip_radius; 4]
    };
    verts_touch_rounded_corners(
        verts,
        indices,
        RoundedCornerClipSpec {
            clip: clip_rect,
            radii,
            surface_scale: env.sf.surface_scale,
            phys_w: env.sf.phys_w,
            phys_h: env.sf.phys_h,
        },
    )
}

fn verts_touch_rounded_corners(
    verts: &[crate::tessellate_vertex::GpuVertex],
    indices: &[u32],
    spec: RoundedCornerClipSpec,
) -> bool {
    let RoundedCornerClipSpec {
        clip,
        radii,
        surface_scale,
        phys_w,
        phys_h,
    } = spec;
    if verts.is_empty() || indices.len() < 3 {
        return false;
    }
    let scale = surface_scale.max(1.0);
    let lw = (phys_w / scale).max(1.0);
    let lh = (phys_h / scale).max(1.0);
    let eps = 1.5 / scale;
    let (x0, y0, x1, y1) = (clip.x, clip.y, clip.x + clip.width, clip.y + clip.height);
    let raw = [
        (
            radii[0],
            x0 - eps,
            x0 + radii[0] + eps,
            y0 - eps,
            y0 + radii[0] + eps,
        ),
        (
            radii[1],
            x1 - radii[1] - eps,
            x1 + eps,
            y0 - eps,
            y0 + radii[1] + eps,
        ),
        (
            radii[2],
            x1 - radii[2] - eps,
            x1 + eps,
            y1 - radii[2] - eps,
            y1 + eps,
        ),
        (
            radii[3],
            x0 - eps,
            x0 + radii[3] + eps,
            y1 - radii[3] - eps,
            y1 + eps,
        ),
    ];
    let mut ndc = [[0.0_f32; 4]; 4];
    let mut n = 0_usize;
    for (r, cx0, cx1, cy0, cy1) in raw {
        if r * scale > 0.5 {
            ndc[n] = [
                (cx0 / lw) * 2.0 - 1.0,
                (cx1 / lw) * 2.0 - 1.0,
                1.0 - (cy1 / lh) * 2.0,
                1.0 - (cy0 / lh) * 2.0,
            ];
            n += 1;
        }
    }
    if n == 0 {
        return false;
    }
    let active = &ndc[..n];
    indices.as_chunks::<3>().0.iter().any(|tri| {
        let (Some(a), Some(b), Some(c)) = (
            verts.get(tri[0] as usize),
            verts.get(tri[1] as usize),
            verts.get(tri[2] as usize),
        ) else {
            return false;
        };
        let tmin_x = a.position[0].min(b.position[0]).min(c.position[0]);
        let tmax_x = a.position[0].max(b.position[0]).max(c.position[0]);
        let tmin_y = a.position[1].min(b.position[1]).min(c.position[1]);
        let tmax_y = a.position[1].max(b.position[1]).max(c.position[1]);
        active.iter().any(|&[nx0, nx1, ny0, ny1]| {
            tmax_x >= nx0 && tmin_x <= nx1 && tmax_y >= ny0 && tmin_y <= ny1
        })
    })
}
