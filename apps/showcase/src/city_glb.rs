//! Pure-Rust zero-dependency glTF 2.0 binary (`.glb`) parser for runtime 3D city models.

use crate::city_json::{JsonVal, MAX_JSON_DEPTH, parse_json_chunk};

const GLB_MAGIC: u32 = 0x4654_6C67;
const GLB_VERSION: u32 = 2;
const CHUNK_JSON: u32 = 0x4E4F_534A;
const CHUNK_BIN: u32 = 0x004E_4942;
const MAX_CITY_VERTS: usize = 2_000_000;
const MAX_CITY_INDICES: usize = 6_000_000;
const MAX_CITY_NODE_VISITS: usize = 16_384;

/// Unnormalized vertex read from a `.glb` or `.obj` model.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RawCityVert {
    pub(crate) pos: [f32; 3],
    pub(crate) normal: [f32; 3],
    pub(crate) color_lin: [f32; 3],
    pub(crate) roughness: f32,
}

/// Raw triangle geometry extracted from an external 3D asset file.
#[derive(Debug, Default)]
pub(crate) struct RawCityGeometry {
    pub(crate) vertices: Vec<RawCityVert>,
    pub(crate) indices: Vec<u32>,
    pub(crate) mesh_count: usize,
    pub(crate) material_count: usize,
}

#[derive(Clone, Copy)]
struct MatSpec {
    color_lin: [f32; 3],
    roughness: f32,
}

impl Default for MatSpec {
    fn default() -> Self {
        Self {
            color_lin: [0.62, 0.64, 0.68],
            roughness: 0.78,
        }
    }
}

struct GlbContext<'a> {
    bin: &'a [u8],
    materials: Vec<MatSpec>,
    buffer_views: &'a [JsonVal],
    accessors: &'a [JsonVal],
    meshes: &'a [JsonVal],
    nodes: &'a [JsonVal],
}

/// Parses an uncompressed glTF 2.0 binary (`.glb`) payload into [`RawCityGeometry`].
pub(crate) fn parse_glb_bytes(bytes: &[u8]) -> Result<RawCityGeometry, String> {
    let (json_slice, bin_slice) = extract_glb_chunks(bytes)?;
    let root = parse_json_chunk(json_slice)?;
    reject_unsupported_extensions(&root)?;

    let buffer_views = root
        .get("bufferViews")
        .and_then(JsonVal::as_array)
        .unwrap_or(&[]);
    let accessors = root
        .get("accessors")
        .and_then(JsonVal::as_array)
        .unwrap_or(&[]);
    let meshes = root
        .get("meshes")
        .and_then(JsonVal::as_array)
        .unwrap_or(&[]);
    let nodes = root.get("nodes").and_then(JsonVal::as_array).unwrap_or(&[]);
    let materials = parse_materials(&root);
    let ctx = GlbContext {
        bin: bin_slice,
        materials,
        buffer_views,
        accessors,
        meshes,
        nodes,
    };

    let mut out = RawCityGeometry {
        material_count: ctx.materials.len(),
        ..RawCityGeometry::default()
    };
    let scene_idx = root.get("scene").and_then(JsonVal::as_usize).unwrap_or(0);
    let mut visits = 0_usize;
    if let Some(scenes) = root.get("scenes").and_then(JsonVal::as_array)
        && let Some(scene) = scenes.get(scene_idx)
        && let Some(root_nodes) = scene.get("nodes").and_then(JsonVal::as_array)
    {
        for rn in root_nodes {
            if let Some(ni) = rn.as_usize() {
                walk_node(&ctx, ni, IDENTITY_MAT4, 0, &mut visits, &mut out)?;
            }
        }
    } else {
        for ni in 0..nodes.len() {
            walk_node(&ctx, ni, IDENTITY_MAT4, 0, &mut visits, &mut out)?;
        }
    }
    if out.vertices.is_empty() || out.indices.is_empty() {
        return Err("GLB contained no renderable triangle primitives".to_string());
    }
    Ok(out)
}

fn extract_glb_chunks(bytes: &[u8]) -> Result<(&[u8], &[u8]), String> {
    if bytes.len() < 20 {
        return Err("GLB file too short (< 20 bytes)".to_string());
    }
    let magic = read_u32_le(bytes, 0)?;
    let version = read_u32_le(bytes, 4)?;
    let total_len = read_u32_le(bytes, 8)? as usize;
    if magic != GLB_MAGIC {
        return Err("invalid GLB magic header (expected `glTF`)".to_string());
    }
    if version != GLB_VERSION {
        return Err(format!(
            "unsupported glTF binary version {version} (expected 2)"
        ));
    }
    if total_len > bytes.len() {
        return Err("GLB declared length exceeds file size".to_string());
    }
    let mut offset = 12_usize;
    let mut json_chunk = None;
    let mut bin_chunk: &[u8] = &[];
    while offset + 8 <= total_len {
        let chunk_len = read_u32_le(bytes, offset)? as usize;
        let chunk_type = read_u32_le(bytes, offset + 4)?;
        let data_start = offset + 8;
        let data_end = data_start
            .checked_add(chunk_len)
            .ok_or_else(|| "GLB chunk size overflow".to_string())?;
        if data_end > total_len {
            return Err("GLB chunk exceeds declared total length".to_string());
        }
        let slice = bytes
            .get(data_start..data_end)
            .ok_or_else(|| "GLB chunk out of bounds".to_string())?;
        match chunk_type {
            CHUNK_JSON if json_chunk.is_none() => json_chunk = Some(slice),
            CHUNK_BIN => bin_chunk = slice,
            _ => {}
        }
        offset = data_end;
    }
    let json = json_chunk.ok_or_else(|| "GLB missing JSON chunk".to_string())?;
    Ok((json, bin_chunk))
}

fn reject_unsupported_extensions(root: &JsonVal) -> Result<(), String> {
    for key in ["extensionsRequired", "extensionsUsed"] {
        if let Some(exts) = root.get(key).and_then(JsonVal::as_array) {
            for ext in exts {
                if let Some(name) = ext.as_str()
                    && (name == "KHR_draco_mesh_compression" || name == "EXT_meshopt_compression")
                {
                    return Err(format!(
                        "unsupported glTF compression extension `{name}`; provide an uncompressed .glb"
                    ));
                }
            }
        }
    }
    Ok(())
}

fn parse_materials(root: &JsonVal) -> Vec<MatSpec> {
    let Some(mats) = root.get("materials").and_then(JsonVal::as_array) else {
        return Vec::new();
    };
    mats.iter()
        .map(|m| {
            let pbr = m.get("pbrMetallicRoughness");
            let bc = pbr
                .and_then(|p| p.get("baseColorFactor"))
                .and_then(JsonVal::as_array)
                .map(|arr| {
                    let r = arr.first().and_then(JsonVal::as_f64).unwrap_or(0.75) as f32;
                    let g = arr.get(1).and_then(JsonVal::as_f64).unwrap_or(0.75) as f32;
                    let b = arr.get(2).and_then(JsonVal::as_f64).unwrap_or(0.75) as f32;
                    [r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0)]
                })
                .unwrap_or([0.62, 0.64, 0.68]);
            let roughness = pbr
                .and_then(|p| p.get("roughnessFactor"))
                .and_then(JsonVal::as_f64)
                .map_or(0.78, |v| v as f32)
                .clamp(0.08, 1.0);
            MatSpec {
                color_lin: bc,
                roughness,
            }
        })
        .collect()
}

fn walk_node(
    ctx: &GlbContext<'_>,
    node_idx: usize,
    parent_mat: [f32; 16],
    depth: usize,
    visits: &mut usize,
    out: &mut RawCityGeometry,
) -> Result<(), String> {
    if depth > MAX_JSON_DEPTH {
        return Err("glTF node hierarchy depth exceeded limit".to_string());
    }
    *visits = visits.saturating_add(1);
    if *visits > MAX_CITY_NODE_VISITS {
        return Err("glTF node visit budget exceeded limit".to_string());
    }
    let node = ctx
        .nodes
        .get(node_idx)
        .ok_or_else(|| format!("glTF node index {node_idx} out of bounds"))?;
    let world = mat4_mul(parent_mat, read_node_matrix(node));
    if let Some(mesh_idx) = node.get("mesh").and_then(JsonVal::as_usize) {
        append_mesh(ctx, mesh_idx, world, out)?;
        out.mesh_count += 1;
    }
    if let Some(children) = node.get("children").and_then(JsonVal::as_array) {
        for ch in children {
            if let Some(ci) = ch.as_usize() {
                walk_node(ctx, ci, world, depth + 1, visits, out)?;
            }
        }
    }
    Ok(())
}

fn append_mesh(
    ctx: &GlbContext<'_>,
    mesh_idx: usize,
    world: [f32; 16],
    out: &mut RawCityGeometry,
) -> Result<(), String> {
    let mesh = ctx
        .meshes
        .get(mesh_idx)
        .ok_or_else(|| format!("glTF mesh index {mesh_idx} out of bounds"))?;
    let Some(prims) = mesh.get("primitives").and_then(JsonVal::as_array) else {
        return Ok(());
    };
    for prim in prims {
        let mode = prim.get("mode").and_then(JsonVal::as_u32).unwrap_or(4);
        if mode != 4 {
            continue;
        }
        let attrs = prim
            .get("attributes")
            .ok_or_else(|| "glTF primitive missing attributes".to_string())?;
        let pos_idx = attrs
            .get("POSITION")
            .and_then(JsonVal::as_usize)
            .ok_or_else(|| "glTF primitive missing POSITION accessor".to_string())?;
        let positions = read_vec3_f32(ctx, pos_idx)?;
        if positions.is_empty() {
            continue;
        }
        let normals = match attrs.get("NORMAL").and_then(JsonVal::as_usize) {
            Some(ni) => read_vec3_f32(ctx, ni)?,
            None => Vec::new(),
        };
        let colors = attrs
            .get("COLOR_0")
            .and_then(JsonVal::as_usize)
            .and_then(|ci| read_color_rgb(ctx, ci).ok())
            .unwrap_or_default();
        let prim_indices = match prim.get("indices").and_then(JsonVal::as_usize) {
            Some(ii) => read_indices(ctx, ii)?,
            None => (0..positions.len() as u32).collect(),
        };
        let mat = prim
            .get("material")
            .and_then(JsonVal::as_usize)
            .and_then(|mi| ctx.materials.get(mi).copied())
            .unwrap_or_default();
        let attrs = PrimAttrs {
            positions: &positions,
            normals: &normals,
            colors: &colors,
            indices: &prim_indices,
        };
        emit_primitive_triangles(world, mat, attrs, out)?;
    }
    Ok(())
}

struct PrimAttrs<'a> {
    positions: &'a [[f32; 3]],
    normals: &'a [[f32; 3]],
    colors: &'a [[f32; 3]],
    indices: &'a [u32],
}

fn emit_primitive_triangles(
    world: [f32; 16],
    mat: MatSpec,
    attrs: PrimAttrs<'_>,
    out: &mut RawCityGeometry,
) -> Result<(), String> {
    let PrimAttrs {
        positions,
        normals,
        colors,
        indices,
    } = attrs;
    let base_v = u32::try_from(out.vertices.len())
        .map_err(|_| "city mesh vertex count exceeded u32 limit".to_string())?;
    let has_normals = normals.len() == positions.len();
    let add_verts = if has_normals {
        positions.len()
    } else {
        (indices.len() / 3).saturating_mul(3)
    };
    if out
        .vertices
        .len()
        .checked_add(add_verts)
        .is_none_or(|n| n > MAX_CITY_VERTS)
        || out
            .indices
            .len()
            .checked_add(indices.len())
            .is_none_or(|n| n > MAX_CITY_INDICES)
    {
        return Err("GLB accumulated geometry exceeded vertex/index limit".to_string());
    }
    if has_normals {
        for (i, &p) in positions.iter().enumerate() {
            let wp = transform_point(world, p);
            let wn = transform_normal(world, normals[i]);
            let col = tinted_vertex_color(colors.get(i).copied(), mat.color_lin);
            out.vertices.push(RawCityVert {
                pos: wp,
                normal: wn,
                color_lin: col,
                roughness: mat.roughness,
            });
        }
        for &idx in indices {
            if (idx as usize) < positions.len() {
                let target = base_v
                    .checked_add(idx)
                    .ok_or_else(|| "city mesh index overflow".to_string())?;
                out.indices.push(target);
            }
        }
        return Ok(());
    }
    // Synthesize flat normals per triangle when NORMAL is absent.
    for tri in indices.as_chunks::<3>().0 {
        let (a, b, c) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        let (Some(&pa), Some(&pb), Some(&pc)) =
            (positions.get(a), positions.get(b), positions.get(c))
        else {
            continue;
        };
        let wa = transform_point(world, pa);
        let wb = transform_point(world, pb);
        let wc = transform_point(world, pc);
        let n = face_normal(wa, wb, wc);
        let tri_base = u32::try_from(out.vertices.len())
            .map_err(|_| "city mesh vertex count exceeded u32 limit".to_string())?;
        let t1 = tri_base
            .checked_add(1)
            .ok_or_else(|| "city mesh index overflow".to_string())?;
        let t2 = tri_base
            .checked_add(2)
            .ok_or_else(|| "city mesh index overflow".to_string())?;
        for (wp, src_i) in [(wa, a), (wb, b), (wc, c)] {
            let col = tinted_vertex_color(colors.get(src_i).copied(), mat.color_lin);
            out.vertices.push(RawCityVert {
                pos: wp,
                normal: n,
                color_lin: col,
                roughness: mat.roughness,
            });
        }
        out.indices.extend_from_slice(&[tri_base, t1, t2]);
    }
    Ok(())
}

fn tinted_vertex_color(vert_rgb: Option<[f32; 3]>, base_rgb: [f32; 3]) -> [f32; 3] {
    match vert_rgb {
        Some(vc) => [
            (vc[0] * base_rgb[0]).clamp(0.0, 1.0),
            (vc[1] * base_rgb[1]).clamp(0.0, 1.0),
            (vc[2] * base_rgb[2]).clamp(0.0, 1.0),
        ],
        None => base_rgb,
    }
}

fn accessor_slice<'a>(
    ctx: &'a GlbContext<'a>,
    acc_idx: usize,
) -> Result<(&'a JsonVal, &'a [u8], usize, usize), String> {
    let acc = ctx
        .accessors
        .get(acc_idx)
        .ok_or_else(|| format!("glTF accessor {acc_idx} out of bounds"))?;
    let bv_idx = acc
        .get("bufferView")
        .and_then(JsonVal::as_usize)
        .ok_or_else(|| format!("glTF accessor {acc_idx} missing bufferView"))?;
    let bv = ctx
        .buffer_views
        .get(bv_idx)
        .ok_or_else(|| format!("glTF bufferView {bv_idx} out of bounds"))?;
    let bv_off = bv
        .get("byteOffset")
        .and_then(JsonVal::as_usize)
        .unwrap_or(0);
    let bv_len = bv
        .get("byteLength")
        .and_then(JsonVal::as_usize)
        .ok_or_else(|| format!("glTF bufferView {bv_idx} missing byteLength"))?;
    let bv_end = bv_off
        .checked_add(bv_len)
        .ok_or_else(|| "bufferView offset overflow".to_string())?;
    let view = ctx
        .bin
        .get(bv_off..bv_end)
        .ok_or_else(|| "glTF bufferView outside BIN chunk".to_string())?;
    let acc_off = acc
        .get("byteOffset")
        .and_then(JsonVal::as_usize)
        .unwrap_or(0);
    let stride = bv
        .get("byteStride")
        .and_then(JsonVal::as_usize)
        .unwrap_or(0);
    let count = acc
        .get("count")
        .and_then(JsonVal::as_usize)
        .ok_or_else(|| format!("glTF accessor {acc_idx} missing count"))?;
    Ok((acc, view.get(acc_off..).unwrap_or(&[]), stride, count))
}

fn validate_accessor_bounds(
    count: usize,
    max_count: usize,
    step: usize,
    min_bytes: usize,
    data_len: usize,
) -> Result<(), String> {
    if count > max_count {
        return Err(format!(
            "glTF accessor count {count} exceeds limit {max_count}"
        ));
    }
    if count == 0 {
        return Ok(());
    }
    let last_off = (count - 1)
        .checked_mul(step)
        .and_then(|o| o.checked_add(min_bytes))
        .ok_or_else(|| "glTF accessor byte span overflow".to_string())?;
    if last_off > data_len {
        return Err("glTF accessor exceeds bufferView length".to_string());
    }
    Ok(())
}

fn read_vec3_f32(ctx: &GlbContext<'_>, acc_idx: usize) -> Result<Vec<[f32; 3]>, String> {
    let (acc, data, stride, count) = accessor_slice(ctx, acc_idx)?;
    if acc.get("type").and_then(JsonVal::as_str) != Some("VEC3")
        || acc.get("componentType").and_then(JsonVal::as_u32) != Some(5126)
    {
        return Err(format!("accessor {acc_idx} must be VEC3 FLOAT"));
    }
    let step = if stride >= 12 { stride } else { 12 };
    validate_accessor_bounds(count, MAX_CITY_VERTS, step, 12, data.len())?;
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let off = i
            .checked_mul(step)
            .ok_or_else(|| "glTF vec3 offset overflow".to_string())?;
        let off4 = off
            .checked_add(4)
            .ok_or_else(|| "glTF vec3 offset overflow".to_string())?;
        let off8 = off
            .checked_add(8)
            .ok_or_else(|| "glTF vec3 offset overflow".to_string())?;
        out.push([
            read_f32_le(data, off)?,
            read_f32_le(data, off4)?,
            read_f32_le(data, off8)?,
        ]);
    }
    Ok(out)
}

fn read_color_rgb(ctx: &GlbContext<'_>, acc_idx: usize) -> Result<Vec<[f32; 3]>, String> {
    let (acc, data, stride, count) = accessor_slice(ctx, acc_idx)?;
    let comp_count = match acc.get("type").and_then(JsonVal::as_str) {
        Some("VEC3") => 3_usize,
        Some("VEC4") => 4_usize,
        _ => return Err("unsupported COLOR_0 type".to_string()),
    };
    let comp_type = acc
        .get("componentType")
        .and_then(JsonVal::as_u32)
        .unwrap_or(0);
    let (elem_bytes, scale) = match comp_type {
        5126 => (4_usize, 1.0_f32),
        5121 => (1_usize, 1.0 / 255.0),
        5123 => (2_usize, 1.0 / 65535.0),
        _ => return Err("unsupported COLOR_0 componentType".to_string()),
    };
    let min_bytes = comp_count * elem_bytes;
    let step = if stride >= min_bytes {
        stride
    } else {
        min_bytes
    };
    validate_accessor_bounds(count, MAX_CITY_VERTS, step, min_bytes, data.len())?;
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let base = i
            .checked_mul(step)
            .ok_or_else(|| "glTF color offset overflow".to_string())?;
        let mut rgb = [1.0_f32; 3];
        for (c, slot) in rgb.iter_mut().enumerate() {
            let off = base
                .checked_add(c * elem_bytes)
                .ok_or_else(|| "glTF color offset overflow".to_string())?;
            let raw = match comp_type {
                5126 => read_f32_le(data, off)?,
                5121 => *data.get(off).ok_or_else(|| "short u8 color".to_string())? as f32 * scale,
                5123 => read_u16_le(data, off)? as f32 * scale,
                _ => 1.0,
            };
            *slot = if raw.is_finite() {
                raw.clamp(0.0, 1.0)
            } else {
                1.0
            };
        }
        out.push(rgb);
    }
    Ok(out)
}

fn read_indices(ctx: &GlbContext<'_>, acc_idx: usize) -> Result<Vec<u32>, String> {
    let (acc, data, stride, count) = accessor_slice(ctx, acc_idx)?;
    let comp_type = acc
        .get("componentType")
        .and_then(JsonVal::as_u32)
        .unwrap_or(0);
    let elem = match comp_type {
        5121 => 1_usize,
        5123 => 2_usize,
        5125 => 4_usize,
        _ => return Err(format!("unsupported index componentType {comp_type}")),
    };
    let step = if stride >= elem { stride } else { elem };
    validate_accessor_bounds(count, MAX_CITY_INDICES, step, elem, data.len())?;
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let off = i
            .checked_mul(step)
            .ok_or_else(|| "glTF index offset overflow".to_string())?;
        let idx = match comp_type {
            5121 => *data.get(off).ok_or_else(|| "short u8 index".to_string())? as u32,
            5123 => read_u16_le(data, off)? as u32,
            5125 => read_u32_le(data, off)?,
            _ => 0,
        };
        out.push(idx);
    }
    Ok(out)
}

const IDENTITY_MAT4: [f32; 16] = [
    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
];

fn read_node_matrix(node: &JsonVal) -> [f32; 16] {
    if let Some(arr) = node.get("matrix").and_then(JsonVal::as_array)
        && arr.len() == 16
    {
        let mut m = [0.0_f32; 16];
        for (slot, v) in m.iter_mut().zip(arr.iter()) {
            *slot = v.as_f64().unwrap_or(0.0) as f32;
        }
        return m;
    }
    let t = read_vec_n(node.get("translation"), [0.0, 0.0, 0.0]);
    let q = read_vec_n(node.get("rotation"), [0.0, 0.0, 0.0, 1.0]);
    let s = read_vec_n(node.get("scale"), [1.0, 1.0, 1.0]);
    let (xx, yy, zz) = (q[0] * q[0], q[1] * q[1], q[2] * q[2]);
    let (xy, xz, yz) = (q[0] * q[1], q[0] * q[2], q[1] * q[2]);
    let (wx, wy, wz) = (q[3] * q[0], q[3] * q[1], q[3] * q[2]);
    [
        (1.0 - 2.0 * (yy + zz)) * s[0],
        (2.0 * (xy + wz)) * s[0],
        (2.0 * (xz - wy)) * s[0],
        0.0,
        (2.0 * (xy - wz)) * s[1],
        (1.0 - 2.0 * (xx + zz)) * s[1],
        (2.0 * (yz + wx)) * s[1],
        0.0,
        (2.0 * (xz + wy)) * s[2],
        (2.0 * (yz - wx)) * s[2],
        (1.0 - 2.0 * (xx + yy)) * s[2],
        0.0,
        t[0],
        t[1],
        t[2],
        1.0,
    ]
}

fn read_vec_n<const N: usize>(val: Option<&JsonVal>, default: [f32; N]) -> [f32; N] {
    let Some(arr) = val.and_then(JsonVal::as_array) else {
        return default;
    };
    let mut out = default;
    for (i, slot) in out.iter_mut().enumerate() {
        if let Some(n) = arr.get(i).and_then(JsonVal::as_f64) {
            *slot = n as f32;
        }
    }
    out
}

fn mat4_mul(a: [f32; 16], b: [f32; 16]) -> [f32; 16] {
    let mut out = [0.0_f32; 16];
    for c in 0..4 {
        for r in 0..4 {
            out[c * 4 + r] = a[r] * b[c * 4]
                + a[4 + r] * b[c * 4 + 1]
                + a[8 + r] * b[c * 4 + 2]
                + a[12 + r] * b[c * 4 + 3];
        }
    }
    out
}

fn transform_point(m: [f32; 16], p: [f32; 3]) -> [f32; 3] {
    [
        m[0] * p[0] + m[4] * p[1] + m[8] * p[2] + m[12],
        m[1] * p[0] + m[5] * p[1] + m[9] * p[2] + m[13],
        m[2] * p[0] + m[6] * p[1] + m[10] * p[2] + m[14],
    ]
}

fn transform_normal(m: [f32; 16], n: [f32; 3]) -> [f32; 3] {
    let nx = m[0] * n[0] + m[4] * n[1] + m[8] * n[2];
    let ny = m[1] * n[0] + m[5] * n[1] + m[9] * n[2];
    let nz = m[2] * n[0] + m[6] * n[1] + m[10] * n[2];
    let len = (nx * nx + ny * ny + nz * nz).sqrt();
    if len > 1e-8 && len.is_finite() {
        [nx / len, ny / len, nz / len]
    } else {
        [0.0, 1.0, 0.0]
    }
}

pub(crate) fn face_normal(a: [f32; 3], b: [f32; 3], c: [f32; 3]) -> [f32; 3] {
    let ux = b[0] - a[0];
    let uy = b[1] - a[1];
    let uz = b[2] - a[2];
    let vx = c[0] - a[0];
    let vy = c[1] - a[1];
    let vz = c[2] - a[2];
    let nx = uy * vz - uz * vy;
    let ny = uz * vx - ux * vz;
    let nz = ux * vy - uy * vx;
    let len = (nx * nx + ny * ny + nz * nz).sqrt();
    if len > 1e-8 && len.is_finite() {
        [nx / len, ny / len, nz / len]
    } else {
        [0.0, 1.0, 0.0]
    }
}

fn read_u16_le(bytes: &[u8], off: usize) -> Result<u16, String> {
    let s = bytes
        .get(off..off + 2)
        .ok_or_else(|| "truncated u16 in GLB buffer".to_string())?;
    Ok(u16::from_le_bytes([s[0], s[1]]))
}

fn read_u32_le(bytes: &[u8], off: usize) -> Result<u32, String> {
    let s = bytes
        .get(off..off + 4)
        .ok_or_else(|| "truncated u32 in GLB buffer".to_string())?;
    Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn read_f32_le(bytes: &[u8], off: usize) -> Result<f32, String> {
    let s = bytes
        .get(off..off + 4)
        .ok_or_else(|| "truncated f32 in GLB buffer".to_string())?;
    Ok(f32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}
