//! Pluggable, Sans-IO SVG icon pack registry shared uniformly across all KRui controls and themes.
//!
//! Default icons embed Apache-2.0 Google Material Symbols outlined paths (`viewBox="0 -960 960 960"`).
//! Applications can switch globally to [`StrokeIconPack`], an in-memory [`CustomSvgIconPack`], or a
//! host-scanned [`DirectoryIconPack`] pointing at downloaded SVG packs (Lucide, Heroicons, Tabler, etc.).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, RwLock};

static ACTIVE_ICON_PACK: RwLock<Option<Arc<dyn IconPack>>> = RwLock::new(None);

/// Uniform provider converting semantic icon names (e.g. `"menu"`, `"star"`) into SVG sources
/// (`data:image/svg+xml,...` URIs, relative paths, or URLs consumable by `ViewTree` and `WebDomTree`).
pub trait IconPack: Send + Sync + std::fmt::Debug {
    /// Returns the human-readable identifier for this icon pack.
    fn name(&self) -> &str;

    /// Resolves a semantic icon name into an SVG source string, or `None` when unsupported.
    fn resolve_src(&self, icon_name: &str) -> Option<String>;
}

/// Replaces the process-wide active [`IconPack`] used by `<ui-icon>` and `<ui-button>`.
pub fn set_active_icon_pack(pack: Arc<dyn IconPack>) {
    let prev = {
        let mut guard = ACTIVE_ICON_PACK
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.replace(pack)
    };
    ACTIVE_ICON_PACK.clear_poison();
    drop(prev);
}

/// Restores the default built-in [`MaterialSymbolsPack`].
pub fn reset_active_icon_pack() {
    let prev = {
        let mut guard = ACTIVE_ICON_PACK
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.take()
    };
    ACTIVE_ICON_PACK.clear_poison();
    drop(prev);
}

/// Returns the currently active [`IconPack`], defaulting to [`MaterialSymbolsPack`].
#[must_use]
pub fn active_icon_pack() -> Arc<dyn IconPack> {
    let guard = ACTIVE_ICON_PACK
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(pack) = guard.as_ref() {
        return Arc::clone(pack);
    }
    Arc::new(MaterialSymbolsPack)
}

/// Encodes raw `<svg>...</svg>` XML markup as a `data:image/svg+xml,` URI.
#[must_use]
pub fn svg_markup_to_data_uri(svg_markup: &str) -> String {
    let mut out = String::with_capacity(svg_markup.len() + 32);
    out.push_str("data:image/svg+xml,");
    for ch in svg_markup.chars() {
        match ch {
            '%' => out.push_str("%25"),
            '#' => out.push_str("%23"),
            '<' => out.push_str("%3C"),
            '>' => out.push_str("%3E"),
            '"' => out.push_str("%22"),
            '\r' | '\n' => out.push(' '),
            _ => out.push(ch),
        }
    }
    out
}

/// Resolves an icon prop (direct SVG data URI, URL/path, inline `<svg>`, or semantic pack name).
#[must_use]
pub fn resolve_icon_src(icon: &str) -> Option<String> {
    let trimmed = icon.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with("data:image/svg+xml")
        || trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("./")
        || trimmed.starts_with("../")
        || trimmed.starts_with('/')
        || trimmed.ends_with(".svg")
    {
        return Some(trimmed.to_owned());
    }
    if trimmed.starts_with("<svg") {
        return Some(svg_markup_to_data_uri(trimmed));
    }
    active_icon_pack().resolve_src(trimmed)
}

/// Canonical list of semantic icon names shipped in the built-in Material and Stroke packs.
pub const BUILTIN_ICON_NAMES: &[&str] = &[
    "menu",
    "star",
    "home",
    "dashboard",
    "widgets",
    "category",
    "explore",
    "settings",
    "add",
    "edit",
    "close",
    "sparkles",
    "check",
    "remove",
    "expand_more",
    "chevron_left",
    "chevron_right",
    "search",
    "inbox",
];

/// Default Apache-2.0 Google Material Symbols Outlined vector pack.
#[derive(Clone, Copy, Debug, Default)]
pub struct MaterialSymbolsPack;

impl IconPack for MaterialSymbolsPack {
    fn name(&self) -> &str {
        "material-symbols-outlined"
    }

    fn resolve_src(&self, icon_name: &str) -> Option<String> {
        let key = normalize_semantic_alias(icon_name);
        let path_d = material_symbol_path(&key)?;
        let svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"20\" height=\"20\" viewBox=\"0 -960 960 960\" fill=\"currentColor\"><path d=\"{path_d}\"/></svg>"
        );
        Some(svg_markup_to_data_uri(&svg))
    }
}

/// Built-in 24x24 Lucide-style stroke icon pack alternative for instant pack switching tests/demos.
#[derive(Clone, Copy, Debug, Default)]
pub struct StrokeIconPack;

impl IconPack for StrokeIconPack {
    fn name(&self) -> &str {
        "stroke-24"
    }

    fn resolve_src(&self, icon_name: &str) -> Option<String> {
        let key = normalize_semantic_alias(icon_name);
        let body = stroke_icon_body(&key)?;
        let svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"20\" height=\"20\" viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\">{body}</svg>"
        );
        Some(svg_markup_to_data_uri(&svg))
    }
}

/// Sans-IO directory-backed icon pack mapping semantic names to `<base_dir>/<name><suffix>` files.
///
/// Hosts can scan a downloaded icon directory (e.g. Lucide, Heroicons, Tabler, Material Symbols)
/// and pass discovered lowercase stems via [`Self::with_available_names`] so missing icons cleanly
/// fall back to [`MaterialSymbolsPack`].
#[derive(Debug)]
pub struct DirectoryIconPack {
    base_dir: String,
    suffix: String,
    aliases: HashMap<String, String>,
    available_names: Option<HashSet<String>>,
    fallback: Option<Arc<dyn IconPack>>,
}

impl DirectoryIconPack {
    /// Creates a directory icon pack rooted at `base_dir` (normalized to forward slashes).
    #[must_use]
    pub fn new(base_dir: impl Into<String>) -> Self {
        let normalized = base_dir
            .into()
            .replace('\\', "/")
            .trim_end_matches('/')
            .to_owned();
        Self {
            base_dir: normalized,
            suffix: ".svg".to_owned(),
            aliases: HashMap::new(),
            available_names: None,
            fallback: Some(Arc::new(MaterialSymbolsPack)),
        }
    }

    /// Overrides the file suffix (defaults to `".svg"`).
    #[must_use]
    pub fn with_suffix(mut self, suffix: impl Into<String>) -> Self {
        self.suffix = suffix.into();
        self
    }

    /// Maps a KRui semantic icon name (e.g. `"expand_more"`) to a pack filename stem (e.g. `"chevron-down"`).
    #[must_use]
    pub fn with_alias(mut self, from: impl Into<String>, to: impl Into<String>) -> Self {
        self.aliases.insert(
            from.into().trim().to_ascii_lowercase(),
            to.into().trim().to_owned(),
        );
        self
    }

    /// Limits directory resolution to the discovered stem set (lowercase), falling back for others.
    #[must_use]
    pub fn with_available_names(mut self, names: HashSet<String>) -> Self {
        let lowered = names.into_iter().map(|n| n.to_ascii_lowercase()).collect();
        self.available_names = Some(lowered);
        self
    }

    /// Overrides or disables the fallback icon pack used when an icon is unavailable in this directory.
    #[must_use]
    pub fn with_fallback(mut self, fallback: Option<Arc<dyn IconPack>>) -> Self {
        self.fallback = fallback;
        self
    }
}

impl IconPack for DirectoryIconPack {
    fn name(&self) -> &str {
        "directory-svg-pack"
    }

    fn resolve_src(&self, icon_name: &str) -> Option<String> {
        let trimmed = icon_name.trim();
        if !is_safe_icon_stem(trimmed) {
            return None;
        }
        let low = trimmed.to_ascii_lowercase();
        let mapped = self
            .aliases
            .get(&low)
            .cloned()
            .unwrap_or_else(|| normalize_semantic_alias(&low));
        if !is_safe_icon_stem(&mapped) {
            return None;
        }
        let mapped_low = mapped.to_ascii_lowercase();
        if let Some(avail) = &self.available_names
            && !avail.contains(&mapped_low)
        {
            return self
                .fallback
                .as_ref()
                .and_then(|fb| fb.resolve_src(trimmed));
        }
        if self.base_dir.is_empty() {
            Some(format!("{mapped}{}", self.suffix))
        } else {
            Some(format!("{}/{mapped}{}", self.base_dir, self.suffix))
        }
    }
}

/// In-memory SVG override pack suited for `include_str!` icons or downloaded icon bundles.
#[derive(Debug)]
pub struct CustomSvgIconPack {
    label: String,
    entries: HashMap<String, String>,
    fallback: Option<Arc<dyn IconPack>>,
}

impl CustomSvgIconPack {
    /// Creates a new custom pack falling back to [`MaterialSymbolsPack`] for unmapped icons.
    #[must_use]
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            entries: HashMap::new(),
            fallback: Some(Arc::new(MaterialSymbolsPack)),
        }
    }

    /// Registers an icon override from raw `<svg>...</svg>` markup, a `data:` URI, or a path/URL.
    #[must_use]
    pub fn with_svg(mut self, name: impl Into<String>, svg_or_src: impl Into<String>) -> Self {
        let raw = svg_or_src.into();
        let trimmed = raw.trim();
        let src = if trimmed.starts_with("<svg") {
            svg_markup_to_data_uri(trimmed)
        } else {
            trimmed.to_owned()
        };
        let key = normalize_semantic_alias(&name.into());
        self.entries.insert(key, src);
        self
    }

    /// Overrides or disables the fallback icon pack.
    #[must_use]
    pub fn with_fallback(mut self, fallback: Option<Arc<dyn IconPack>>) -> Self {
        self.fallback = fallback;
        self
    }
}

impl IconPack for CustomSvgIconPack {
    fn name(&self) -> &str {
        &self.label
    }

    fn resolve_src(&self, icon_name: &str) -> Option<String> {
        let key = normalize_semantic_alias(icon_name);
        if let Some(hit) = self.entries.get(&key) {
            return Some(hit.clone());
        }
        self.fallback
            .as_ref()
            .and_then(|fb| fb.resolve_src(icon_name))
    }
}

fn is_safe_icon_stem(stem: &str) -> bool {
    !stem.is_empty()
        && !stem.contains("..")
        && !stem.contains('/')
        && !stem.contains('\\')
        && !stem.contains('\0')
}

fn normalize_semantic_alias(raw: &str) -> String {
    let low = raw.trim().to_ascii_lowercase();
    match low.as_str() {
        "plus" => "add".to_owned(),
        "minus" => "remove".to_owned(),
        "caret_down" | "arrow_down" => "expand_more".to_owned(),
        _ => low,
    }
}

fn material_symbol_path(key: &str) -> Option<&'static str> {
    match key {
        "menu" => Some("M120-240v-60h720v60H120Zm0-210v-60h720v60H120Zm0-210v-60h720v60H120Z"),
        "star" => Some(
            "m323-245 157-94 157 95-42-178 138-120-182-16-71-168-71 167-182 16 138 120-42 178Zm-90 125 65-281L80-590l288-25 112-265 112 265 288 25-218 189 65 281-247-149-247 149Zm247-355Z",
        ),
        "home" => Some(
            "M220-180h150v-250h220v250h150v-390L480-765 220-570v390Zm-60 60v-480l320-240 320 240v480H530v-250H430v250H160Zm320-353Z",
        ),
        "dashboard" => Some(
            "M510-570v-270h330v270H510ZM120-450v-390h330v390H120Zm390 330v-390h330v390H510Zm-390 0v-270h330v270H120Zm60-390h210v-270H180v270Zm390 330h210v-270H570v270Zm0-450h210v-150H570v150ZM180-180h210v-150H180v150Zm210-330Zm180-120Zm0 180ZM390-330Z",
        ),
        "widgets" => Some(
            "M679-466 466-679l213-213 213 213-213 213Zm-559-72v-301h301v301H120Zm418 418v-301h301v301H538Zm-418 0v-301h301v301H120Zm60-478h181v-181H180v181Zm502 51 129-129-129-129-129 129 129 129Zm-84 367h181v-181H598v181Zm-418 0h181v-181H180v181Zm181-418Zm192-78ZM361-361Zm237 0Z",
        ),
        "category" => Some(
            "m261-526 220-354 220 354H261ZM706-80q-74 0-124-50t-50-124q0-74 50-124t124-50q74 0 124 50t50 124q0 74-50 124T706-80Zm-586-25v-304h304v304H120Zm586.08-35Q754-140 787-173.08q33-33.09 33-81Q820-302 786.92-335q-33.09-33-81-33Q658-368 625-334.92q-33 33.09-33 81Q592-206 625.08-173q33.09 33 81 33ZM180-165h184v-184H180v184Zm189-421h224L481-767 369-586Zm112 0ZM364-349Zm342 95Z",
        ),
        "explore" => Some(
            "m303-303 270-83 83-270-270 83-83 270Zm176.76-137q-16.76 0-28.26-11.74-11.5-11.73-11.5-28.5 0-16.76 11.74-28.26 11.73-11.5 28.5-11.5 16.76 0 28.26 11.74 11.5 11.73 11.5 28.5 0 16.76-11.74 28.26-11.73 11.5-28.5 11.5Zm.51 360q-82.74 0-155.5-31.5Q252-143 197.5-197.5t-86-127.34Q80-397.68 80-480.5t31.5-155.66Q143-709 197.5-763t127.34-85.5Q397.68-880 480.5-880t155.66 31.5Q709-817 763-763t85.5 127Q880-563 880-480.27q0 82.74-31.5 155.5Q817-252 763-197.68q-54 54.31-127 86Q563-80 480.27-80Zm.22-60Q622-140 721-239.49q99-99.48 99-241Q820-622 721-721t-240.51-99q-141.52 0-241 99Q140-622 140-480.49q0 141.52 99.49 241 99.48 99.49 241 99.49ZM480-480Z",
        ),
        "settings" => Some(
            "m388-80-20-126q-19-7-40-19t-37-25l-118 54-93-164 108-79q-2-9-2.5-20.5T185-480q0-9 .5-20.5T188-521L80-600l93-164 118 54q16-13 37-25t40-18l20-127h184l20 126q19 7 40.5 18.5T669-710l118-54 93 164-108 77q2 10 2.5 21.5t.5 21.5q0 10-.5 21t-2.5 21l108 78-93 164-118-54q-16 13-36.5 25.5T592-206L572-80H388Zm48-60h88l14-112q33-8 62.5-25t53.5-41l106 46 40-72-94-69q4-17 6.5-33.5T715-480q0-17-2-33.5t-7-33.5l94-69-40-72-106 46q-23-26-52-43.5T538-708l-14-112h-88l-14 112q-34 7-63.5 24T306-642l-106-46-40 72 94 69q-4 17-6.5 33.5T245-480q0 17 2.5 33.5T254-413l-94 69 40 72 106-46q24 24 53.5 41t62.5 25l14 112Zm44-210q54 0 92-38t38-92q0-54-38-92t-92-38q-54 0-92 38t-38 92q0 54 38 92t92 38Zm0-130Z",
        ),
        "add" => Some("M450-450H200v-60h250v-250h60v250h250v60H510v250h-60v-250Z"),
        "edit" => Some(
            "M180-180h44l472-471-44-44-472 471v44Zm-60 60v-128l575-574q8-8 19-12.5t23-4.5q11 0 22 4.5t20 12.5l44 44q9 9 13 20t4 22q0 11-4.5 22.5T823-694L248-120H120Zm659-617-41-41 41 41Zm-105 64-22-22 44 44-22-22Z",
        ),
        "close" => Some(
            "m249-207-42-42 231-231-231-231 42-42 231 231 231-231 42 42-231 231 231 231-42 42-231-231-231 231Z",
        ),
        "sparkles" => {
            Some("M480-840 576-576 840-480 576-384 480-120 384-384 120-480 384-576 480-840Z")
        }
        "check" => Some("M378-246 154-470l43-43 181 181 384-384 43 43-427 427Z"),
        "remove" => Some("M200-450v-60h560v60H200Z"),
        "expand_more" => Some("M480-360 280-559h400L480-360Z"),
        "chevron_left" => Some("M561-240 320-481l241-241 43 43-198 198 198 198-43 43Z"),
        "chevron_right" => Some("M530-481 332-679l43-43 241 241-241 241-43-43 198-198Z"),
        "search" => Some(
            "M796-121 533-384q-30 26-70 40.5T378-329q-108 0-183-75t-75-181q0-106 75-181t182-75q106 0 180.5 75T632-585q0 43-14 83t-42 75l264 262-44 44ZM377-389q81 0 138-57.5T572-585q0-81-57-138.5T377-781q-82 0-139.5 57.5T180-585q0 81 57.5 138.5T377-389Z",
        ),
        "inbox" => Some(
            "M180-120q-24 0-42-18t-18-42v-600q0-24 18-42t42-18h600q24 0 42 18t18 42v600q0 24-18 42t-42 18H180Zm0-60h600v-136H634q-26 40-67.5 61.5T480-233q-45 0-86.5-21.5T326-316H180v136Zm374-136.5q33-23.5 56-59.5h170v-404H180v404h170q23 36 56.25 59.5 33.24 23.5 74 23.5Q521-293 554-316.5ZM180-180h600-600Z",
        ),
        _ => None,
    }
}

fn stroke_icon_body(key: &str) -> Option<&'static str> {
    match key {
        "menu" => Some("<path d=\"M4 6h16M4 12h16M4 18h16\"/>"),
        "star" => Some(
            "<path d=\"m12 3 2.7 5.5 6.1.9-4.4 4.3 1 6.1-5.4-2.8-5.4 2.8 1-6.1-4.4-4.3 6.1-.9z\"/>",
        ),
        "home" => {
            Some("<path d=\"m3 10.5 9-7.5 9 7.5V20a1 1 0 0 1-1 1h-5v-6H9v6H4a1 1 0 0 1-1-1z\"/>")
        }
        "dashboard" => Some(
            "<rect x=\"3\" y=\"3\" width=\"8\" height=\"9\"/><rect x=\"13\" y=\"3\" width=\"8\" height=\"5\"/><rect x=\"13\" y=\"10\" width=\"8\" height=\"11\"/><rect x=\"3\" y=\"14\" width=\"8\" height=\"7\"/>",
        ),
        "widgets" => Some(
            "<rect x=\"3\" y=\"3\" width=\"7\" height=\"7\"/><rect x=\"14\" y=\"3\" width=\"7\" height=\"7\"/><rect x=\"3\" y=\"14\" width=\"7\" height=\"7\"/><path d=\"M17.5 13 22 17.5 17.5 22 13 17.5z\"/>",
        ),
        "category" => Some(
            "<path d=\"m12 3 4.5 7h-9z\"/><rect x=\"4\" y=\"14\" width=\"7\" height=\"7\"/><circle cx=\"17.5\" cy=\"17.5\" r=\"3.5\"/>",
        ),
        "explore" => {
            Some("<circle cx=\"12\" cy=\"12\" r=\"9\"/><path d=\"m16 8-2.5 5.5L8 16l2.5-5.5z\"/>")
        }
        "settings" => Some(
            "<circle cx=\"12\" cy=\"12\" r=\"3\"/><circle cx=\"12\" cy=\"12\" r=\"8\"/><path d=\"M12 2v2M12 20v2M2 12h2M20 12h2\"/>",
        ),
        "add" => Some("<path d=\"M12 5v14M5 12h14\"/>"),
        "edit" => {
            Some("<path d=\"m4 20 4.5-1 11-11-3.5-3.5-11 11z\"/><path d=\"M14.5 6 18 9.5\"/>")
        }
        "close" => Some("<path d=\"M6 6l12 12M18 6 6 18\"/>"),
        "sparkles" => {
            Some("<path d=\"M12 3l2.2 6.8L21 12l-6.8 2.2L12 21l-2.2-6.8L3 12l6.8-2.2z\"/>")
        }
        "check" => Some("<path d=\"m5 12 4.5 4.5L19 7\"/>"),
        "remove" => Some("<path d=\"M5 12h14\"/>"),
        "expand_more" => Some("<path d=\"m6 9 6 6 6-6\"/>"),
        "chevron_left" => Some("<path d=\"m15 6-6 6 6 6\"/>"),
        "chevron_right" => Some("<path d=\"m9 6 6 6-6 6\"/>"),
        "search" => Some("<circle cx=\"11\" cy=\"11\" r=\"7\"/><path d=\"m20 20-4.2-4.2\"/>"),
        "inbox" => Some(
            "<rect x=\"3\" y=\"4\" width=\"18\" height=\"16\"/><path d=\"M3 13h5l2 3h4l2-3h5\"/>",
        ),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_material_and_stroke_packs_parse_every_semantic_icon() {
        let packs: [&dyn IconPack; 2] = [&MaterialSymbolsPack, &StrokeIconPack];
        for pack in packs {
            for &name in BUILTIN_ICON_NAMES {
                let uri = pack
                    .resolve_src(name)
                    .unwrap_or_else(|| panic!("pack `{}` missing `{name}`", pack.name()));
                let xml = krui_ui_types::decode_svg_data_uri(&uri).unwrap_or_else(|| {
                    panic!("pack `{}` emitted invalid URI for `{name}`", pack.name())
                });
                let tpl = krui_ui_types::parse_svg_markup_to_template(&xml).unwrap_or_else(|err| {
                    panic!(
                        "pack `{}` failed SVG parse for `{name}`: {err}",
                        pack.name()
                    )
                });
                assert!(
                    !tpl.ops.is_empty(),
                    "pack `{}` produced empty ops for `{name}`",
                    pack.name()
                );
            }
        }
    }

    #[test]
    fn directory_icon_pack_supports_aliases_fallback_and_blocks_traversal() {
        let mut available = HashSet::new();
        available.insert("chevron-down".to_owned());
        available.insert("star".to_owned());
        let pack = DirectoryIconPack::new("assets\\icons\\")
            .with_alias("expand_more", "chevron-down")
            .with_available_names(available);

        assert_eq!(
            pack.resolve_src("expand_more").as_deref(),
            Some("assets/icons/chevron-down.svg")
        );
        assert_eq!(
            pack.resolve_src("star").as_deref(),
            Some("assets/icons/star.svg")
        );
        assert!(
            pack.resolve_src("home")
                .is_some_and(|s| s.starts_with("data:image/svg+xml,")),
            "missing directory icon must fall back to MaterialSymbolsPack"
        );
        assert_eq!(pack.resolve_src("../secret"), None);
        assert_eq!(pack.resolve_src("sub/icon"), None);
    }

    #[test]
    fn custom_svg_icon_pack_overrides_and_falls_back() {
        let raw = "<svg viewBox=\"0 0 24 24\"><circle cx=\"12\" cy=\"12\" r=\"9\"/></svg>";
        let pack = CustomSvgIconPack::new("custom").with_svg("star", raw);
        let star_uri = pack.resolve_src("star").expect("star override");
        assert!(star_uri.starts_with("data:image/svg+xml,"));
        let xml = krui_ui_types::decode_svg_data_uri(&star_uri).expect("decode custom uri");
        assert!(xml.contains("circle"));
        assert!(
            pack.resolve_src("menu")
                .is_some_and(|s| s.starts_with("data:image/svg+xml,"))
        );
    }
}
