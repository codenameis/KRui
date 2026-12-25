//! Platform-neutral asset loading contract and SVG `data:` URI decoder.

/// Maximum standalone SVG asset byte length (`2 MiB`) loaded at compile time or runtime.
pub const MAX_SVG_ASSET_BYTES: usize = 2 * 1024 * 1024;

/// Synchronous host-provided loader for remote (`http://`, `https://`) assets.
pub trait AssetLoader: Send + Sync {
    /// Fetches raw asset bytes for `uri`, returning an error description on failure.
    fn load_bytes(&self, uri: &str) -> Result<Vec<u8>, String>;
}

/// Returns `true` when `src` is an HTTP(S) URL.
pub fn is_remote_url(src: &str) -> bool {
    let trimmed = src.trim();
    trimmed
        .get(..7)
        .is_some_and(|s| s.eq_ignore_ascii_case("http://"))
        || trimmed
            .get(..8)
            .is_some_and(|s| s.eq_ignore_ascii_case("https://"))
}

/// Returns `true` when `src` begins with a `data:` URI scheme.
pub fn is_data_uri(src: &str) -> bool {
    let trimmed = src.trim();
    trimmed
        .get(..5)
        .is_some_and(|s| s.eq_ignore_ascii_case("data:"))
}

/// Decodes a `data:image/svg+xml` URI (`;base64` or percent-encoded UTF-8) into SVG XML text.
pub fn decode_svg_data_uri(src: &str) -> Option<String> {
    let trimmed = src.trim();
    let prefix = trimmed.get(..5)?;
    let rest = trimmed.get(5..)?;
    if !prefix.eq_ignore_ascii_case("data:") {
        return None;
    }
    let (meta, payload) = rest.split_once(',')?;
    let mut parts = meta.split(';');
    let mime = parts.next().unwrap_or("").trim();
    if !mime.eq_ignore_ascii_case("image/svg+xml") {
        return None;
    }
    let is_base64 = parts.any(|p| p.trim().eq_ignore_ascii_case("base64"));
    if is_base64 {
        let max_b64_len = (MAX_SVG_ASSET_BYTES / 3)
            .saturating_mul(4)
            .saturating_add(4);
        if payload.len() > max_b64_len {
            return None;
        }
        let bytes = decode_base64(payload)?;
        if bytes.len() > MAX_SVG_ASSET_BYTES {
            return None;
        }
        String::from_utf8(bytes).ok()
    } else {
        if payload.len() > MAX_SVG_ASSET_BYTES.saturating_mul(3) {
            return None;
        }
        let text = decode_percent_utf8(payload)?;
        (text.len() <= MAX_SVG_ASSET_BYTES).then_some(text)
    }
}

fn decode_percent_utf8(input: &str) -> Option<String> {
    let raw = input.as_bytes();
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'%' && i + 2 < raw.len() {
            if let (Some(hi), Some(lo)) = (hex_val(raw[i + 1]), hex_val(raw[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(raw[i]);
        i += 1;
    }
    String::from_utf8(out).ok()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let mut vals = Vec::with_capacity(input.len());
    for b in input.bytes() {
        if b.is_ascii_whitespace() {
            continue;
        }
        if b == b'=' {
            vals.push(64u8);
            continue;
        }
        vals.push(b64_digit(b)?);
    }
    if vals.len() % 4 != 0 {
        return None;
    }
    let chunks = vals.as_chunks::<4>().0;
    let last_idx = chunks.len().checked_sub(1)?;
    let mut out = Vec::with_capacity((vals.len() / 4) * 3);
    for (idx, &[a, b, c, d]) in chunks.iter().enumerate() {
        if a == 64 || b == 64 {
            return None;
        }
        if idx < last_idx && (c == 64 || d == 64) {
            return None;
        }
        if c == 64 && d != 64 {
            return None;
        }
        out.push((a << 2) | (b >> 4));
        if c != 64 {
            out.push((b << 4) | (c >> 2));
        }
        if d != 64 {
            out.push((c << 6) | d);
        }
    }
    Some(out)
}

fn b64_digit(b: u8) -> Option<u8> {
    match b {
        b'A'..=b'Z' => Some(b - b'A'),
        b'a'..=b'z' => Some(b - b'a' + 26),
        b'0'..=b'9' => Some(b - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}
