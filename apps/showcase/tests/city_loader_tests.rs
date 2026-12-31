#![cfg(feature = "charts")]
//! Unit and integration tests for external 3D city model loading and CPU fallback rasterization.

use krui::Size;
use krui_showcase::city_mesh::{
    CityCamera, CityCpuRenderOpts, CityLightingPreset, load_city_file, resolve_default_city_path,
};
use krui_showcase::city_shader::rasterize_city_cpu;
use std::fs;
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn unique_temp_dir(tag: &str) -> std::path::PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("krui_city_{tag}_{pid}_{seq}"));
    let created = fs::create_dir_all(&dir);
    assert!(created.is_ok(), "create temp test dir failed: {created:?}");
    dir
}

#[test]
fn loads_external_lowpoly_city_glb_and_rasterizes_cpu() {
    let path = resolve_default_city_path(None, "lowpoly_city.glb");
    let mesh = load_city_file(&path).expect("lowpoly_city.glb must load from disk");
    assert!(
        mesh.triangle_count > 5_000,
        "expected > 5,000 triangles, got {}",
        mesh.triangle_count
    );
    assert!(
        mesh.mesh_count >= 1,
        "expected >= 1 mesh, got {}",
        mesh.mesh_count
    );
    assert!(
        mesh.material_count >= 10,
        "expected >= 10 materials, got {}",
        mesh.material_count
    );
    assert!(
        mesh.file_size_kb > 100,
        "expected > 100 KB asset, got {} KB",
        mesh.file_size_kb
    );
    assert!(mesh.bounds_size.iter().all(|v| v.is_finite() && *v > 0.0));

    let img = rasterize_city_cpu(
        &mesh,
        &CityCamera::default(),
        Size::new(256.0, 160.0),
        CityCpuRenderOpts {
            lighting: CityLightingPreset::Daylight,
            wireframe: false,
            theme_idx: 0,
            is_dark: false,
        },
    )
    .expect("CPU fallback rasterizer must produce an image");
    assert_eq!((img.width, img.height), (256, 160));
    let first = &img.rgba8[0..4];
    assert!(
        img.rgba8.as_chunks::<4>().0.iter().any(|px| px != first),
        "rasterized city image must contain non-uniform pixels"
    );
}

#[test]
fn loads_external_obj_with_sibling_mtl() {
    let dir = unique_temp_dir("obj_mtl");
    let mtl_path = dir.join("block.mtl");
    let obj_path = dir.join("block.obj");
    fs::write(&mtl_path, "newmtl Roof\nKd 0.8 0.2 0.2\n").expect("write temp mtl");
    fs::write(
        &obj_path,
        "mtllib block.mtl\n\
         usemtl Roof\n\
         v 0 0 0\n\
         v 2 0 0\n\
         v 2 1 0\n\
         v 0 1 0\n\
         f 1 2 3 4\n",
    )
    .expect("write temp obj");

    let mesh = load_city_file(&obj_path).expect("OBJ + MTL must load");
    assert_eq!(mesh.triangle_count, 2);
    assert_eq!(mesh.material_count, 1);
    assert_eq!(mesh.source_name, "block.obj");

    drop(fs::remove_dir_all(&dir));
}

#[test]
fn rejects_missing_file_and_draco_compressed_glb() {
    let missing = std::env::temp_dir().join("krui_definitely_missing_city_model.glb");
    assert!(load_city_file(&missing).is_err());

    let dir = unique_temp_dir("draco");
    let draco_path = dir.join("draco.glb");
    let mut json = br#"{"extensionsRequired":["KHR_draco_mesh_compression"]}"#.to_vec();
    while !json.len().is_multiple_of(4) {
        json.push(b' ');
    }
    let total_len = (12 + 8 + json.len()) as u32;
    let mut bytes = Vec::with_capacity(total_len as usize);
    bytes.extend_from_slice(&0x4654_6C67_u32.to_le_bytes());
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    bytes.extend_from_slice(&total_len.to_le_bytes());
    bytes.extend_from_slice(&(json.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&0x4E4F_534A_u32.to_le_bytes());
    bytes.extend_from_slice(&json);
    fs::write(&draco_path, &bytes).expect("write fake draco glb");

    let err = load_city_file(&draco_path).expect_err("Draco GLB must be rejected");
    assert!(
        err.contains("KHR_draco_mesh_compression"),
        "unexpected error: {err}"
    );
    drop(fs::remove_dir_all(&dir));
}
