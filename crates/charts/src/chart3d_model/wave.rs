//! Live harmonic wave animation updaters for 3D chart datasets.

use super::{Bar3dData, Chart3dDataset, Scatter3dData, Surface3dData};

pub(crate) fn advance_live_wave(ds: &mut Chart3dDataset, phase: f64) {
    match ds {
        Chart3dDataset::Surface(s) => update_surface_wave(s, phase),
        Chart3dDataset::Bar3d(b) => update_bars_wave(b, phase),
        Chart3dDataset::Scatter3d(sc) => update_scatter_wave(sc, phase),
    }
}

fn update_surface_wave(s: &mut Surface3dData, phase: f64) {
    let (nx, nz) = (s.nx(), s.nz());
    if nx < 2 || nz < 2 || s.y_values().len() != nx * nz {
        return;
    }
    let nx_step = 2.0_f32 / (nx - 1) as f32;
    let nz_step = 2.0_f32 / (nz - 1) as f32;
    let ph = phase as f32;
    let px = ph * 0.45;
    let pz = ph * 0.35;
    for (iz, row) in s.y_values_mut().chunks_exact_mut(nx).enumerate() {
        let z = iz as f32 * nz_step - 1.0;
        let z2 = z * z;
        let z_cos = (z * 2.1 - pz).cos();
        let z_smile = (1.0 - (z + 1.0) * 0.32) * 14.0;
        for (ix, slot) in row.iter_mut().enumerate() {
            let x = ix as f32 * nx_step - 1.0;
            let r = (x * x + z2).sqrt();
            let ripple = (r * 6.4 - ph).cos() * (-r * 1.15).exp() * 24.0;
            let ridge = (x * 2.4 + px).sin() * z_cos * 8.5;
            let smile = x * x * 16.0 + z_smile;
            *slot = f64::from((20.0 + smile + ripple + ridge).max(5.0));
        }
    }
}

fn update_bars_wave(b: &mut Bar3dData, phase: f64) {
    let (rows, cols) = (b.rows(), b.cols());
    let vals = b.values_mut();
    for r in 0..rows {
        for c in 0..cols {
            let idx = r * cols + c;
            if let Some(slot) = vals.get_mut(idx) {
                let wave = ((r as f64 * 0.9 + c as f64 * 0.65 + phase).sin() + 1.0) * 0.5;
                *slot = 10.0 + wave * 32.0 + (c as f64) * 2.5;
            }
        }
    }
}

fn update_scatter_wave(sc: &mut Scatter3dData, phase: f64) {
    for (i, y) in sc.ys_mut().iter_mut().enumerate() {
        let ang = (i as f64) * 0.37 + phase;
        *y = (52.0 + ang.sin() * 28.0 + (ang * 0.5).cos() * 14.0).clamp(6.0, 98.0);
    }
}
