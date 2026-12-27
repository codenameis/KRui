//! Heavy `cssparser` / `krui-css-engine` stress stylesheet generator.

use std::fmt::Write as _;

/// Number of `.stress-card` items grouped under each `.stress-section` container.
pub const CARDS_PER_SECTION: usize = 16;

/// Pure-CSS stress themes swapped live on `:root` or panel scope.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StressTheme {
    #[default]
    Obsidian,
    Solar,
    LiquidGlass,
}

impl StressTheme {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Obsidian => "Obsidian",
            Self::Solar => "Solar",
            Self::LiquidGlass => "LiquidGlass",
        }
    }

    #[must_use]
    pub const fn from_index(idx: u8) -> Self {
        match idx % 3 {
            1 => Self::Solar,
            2 => Self::LiquidGlass,
            _ => Self::Obsidian,
        }
    }
}

/// Generates a valid heavy W3C stylesheet targeting `cssparser` (`@layer`, `@media`,
/// `@container`, `@scope`, `@keyframes`, `var()` chains, `color-mix()`, `light-dark()`,
/// `calc()`, `clamp()`, `:has()`, `:is()`, `:where()`, `:not()`, and `:nth-child()`).
#[must_use]
pub fn build_stress_stylesheet(theme: StressTheme, var_count: usize, rule_count: usize) -> String {
    let mut css = String::with_capacity(64 * 1024);
    css.push_str("@layer reset, tokens, base, components, stress_rules, utilities;\n");
    append_tokens_layer(&mut css, theme, var_count);
    append_base_and_components_layer(&mut css);
    append_container_scope_and_keyframes(&mut css);
    append_stress_rules_layer(&mut css, rule_count);
    css
}

fn theme_palette(theme: StressTheme) -> (&'static str, &'static str, &'static str, &'static str) {
    match theme {
        StressTheme::Obsidian => ("#0b1120", "#131c31", "#38bdf8", "#818cf8"),
        StressTheme::Solar => ("#18110b", "#261b12", "#f59e0b", "#fb7185"),
        StressTheme::LiquidGlass => ("#0a1524", "rgba(24, 42, 70, 0.90)", "#60a5fa", "#2dd4bf"),
    }
}

fn append_fmt(res: std::fmt::Result) {
    debug_assert!(res.is_ok(), "fmt::Write to String is infallible");
}

fn append_tokens_layer(css: &mut String, theme: StressTheme, var_count: usize) {
    let (dark_bg, dark_surf, accent, accent_alt) = theme_palette(theme);
    append_fmt(writeln!(
        css,
        "@layer tokens {{\n  :root {{\n    color-scheme: dark;\n    --theme-bg-dark: {dark_bg};\n    --theme-surf-dark: {dark_surf};\n    --accent: {accent};\n    --accent-alt: {accent_alt};\n    --bg: light-dark(#f1f5f9, {dark_bg});\n    --surface: light-dark(#ffffff, {dark_surf});\n    --surface-alt: light-dark(#e2e8f0, #1a243d);\n    --fg: light-dark(#0f172a, #f8fafc);\n    --muted: light-dark(#475569, #94a3b8);\n    --border: light-dark(#cbd5e1, #334155);\n    --v1: var(--accent);\n    --v2: var(--v1);\n    --v3: color-mix(in srgb, var(--v2) 24%, var(--surface));\n    --v4: var(--v3);\n    --card-pad: clamp(10px, 1vw, 14px);\n    --card-gap: calc(6px + 2px);"
    ));
    for i in 0..var_count {
        let hue_mix = 10 + (i % 80);
        append_fmt(writeln!(
            css,
            "    --tok-{i}: color-mix(in srgb, var(--v4) {hue_mix}%, var(--surface));\n    --dim-{i}: calc(4px + {}px);",
            i % 16
        ));
    }
    css.push_str(
        "  }\n  @media (prefers-color-scheme: light) {\n    :root { color-scheme: light; }\n  }\n}\n",
    );
}

fn append_base_and_components_layer(css: &mut String) {
    css.push_str(
        "@layer base {\n\
  .stress-shell { display: flex; flex-direction: column; width: 100%; height: 100%; background-color: var(--bg); color: var(--fg); font-family: \"Segoe UI\", \"Malgun Gothic\", sans-serif; }\n\
  .stress-topbar { display: flex; flex-direction: row; flex-wrap: wrap; align-items: center; gap: 10px; padding: 12px 16px; background-color: var(--surface); border-bottom: 1px solid var(--border); }\n\
  .stress-title { font-size: 16px; font-weight: 700; color: var(--fg); margin-right: 8px; }\n\
  .stress-hud { display: flex; flex-direction: row; flex-wrap: wrap; align-items: center; gap: 14px; padding: 8px 16px; background-color: var(--surface-alt); border-bottom: 1px solid var(--border); font-size: 12px; color: var(--muted); }\n\
  .stress-hud-val { font-size: 12px; font-weight: 600; color: var(--fg); }\n\
  .stress-btn { padding: 7px 12px; border-radius: 8px; border: 1px solid var(--border); background-color: var(--surface-alt); color: var(--fg); font-size: 12px; font-weight: 600; cursor: pointer; transition: background-color 140ms linear, border-color 140ms linear; }\n\
  .stress-btn:hover { background-color: var(--tok-12); border-color: var(--accent); }\n\
  .stress-btn:active { background-color: var(--accent); color: #082f49; }\n\
  .stress-btn[data-active=\"true\"] { background-color: var(--accent); border-color: var(--accent-alt); color: #082f49; }\n\
  .stress-input { width: 250px; padding: 7px 10px; border-radius: 8px; border: 1px solid var(--border); background-color: var(--bg); color: var(--fg); font-size: 13px; transition: border-color 140ms linear; }\n\
  .stress-input:focus { border-color: var(--accent); }\n\
  .stress-scroll { display: flex; flex-direction: column; gap: 12px; padding: 14px; flex: 1; overflow-y: auto; scrollbar-width: thin; }\n\
  .stress-section { display: flex; flex-direction: row; flex-wrap: wrap; align-items: flex-start; gap: 12px; width: 100%; }\n\
}\n",
    );
    css.push_str(
        "@layer components {\n\
  .stress-card { container-type: inline-size; display: flex; flex-direction: column; gap: var(--card-gap); width: 224px; padding: var(--card-pad); border-radius: 12px; background-color: var(--surface); border: 1px solid var(--border); box-shadow: 0px 4px 10px 0px rgba(0, 0, 0, 0.22), 0px 1px 2px 0px rgba(255, 255, 255, 0.05); transition: transform 120ms linear, border-color 120ms linear; }\n\
  .stress-card:hover { border-color: var(--accent); transform: translateY(-2px); }\n\
  .stress-card:has(input:checked) { background-color: var(--tok-24); border-color: var(--accent-alt); }\n\
  .stress-card-head { display: flex; flex-direction: row; align-items: center; justify-content: space-between; gap: 8px; }\n\
  .stress-card-title { font-size: 13px; font-weight: 700; color: var(--fg); }\n\
  .stress-card-sub { font-size: 11px; color: var(--muted); }\n\
  .stress-card-foot { display: flex; flex-direction: row; align-items: center; justify-content: space-between; gap: 8px; }\n\
  .stress-check { width: 16px; height: 16px; accent-color: var(--accent); }\n\
  .stress-bar { height: 5px; width: 100%; border-radius: 999px; background-image: linear-gradient(90deg, var(--accent), var(--accent-alt)); }\n\
  .stress-dot { width: 8px; height: 8px; border-radius: 999px; background-color: var(--accent); }\n\
  .stress-card[data-hot=\"true\"] .stress-dot { animation: stress-pulse 900ms linear infinite; }\n\
}\n",
    );
}

fn append_container_scope_and_keyframes(css: &mut String) {
    css.push_str(
        "@keyframes stress-pulse {\n\
  0% { opacity: 0.55; transform: scale(0.90); }\n\
  50% { opacity: 1.0; transform: scale(1.08); }\n\
  100% { opacity: 0.55; transform: scale(0.90); }\n\
}\n\
@container (min-width: 200px) {\n\
  .stress-card-title { font-size: 14px; }\n\
}\n\
@scope (.stress-card) {\n\
  .stress-badge { border-radius: 999px; padding: 2px 8px; font-size: 11px; font-weight: 600; color: #ffffff; background-image: linear-gradient(90deg, var(--accent), var(--accent-alt)); }\n\
}\n",
    );
}

fn append_stress_rules_layer(css: &mut String, rule_count: usize) {
    css.push_str("@layer stress_rules {\n");
    for i in 0..rule_count {
        let tier = i % 8;
        let bucket = i % 32;
        let tok_idx = i % 64;
        match i % 4 {
            0 => {
                append_fmt(writeln!(
                    css,
                    "  :is(.stress-card, .stress-shell):where([data-tier^=\"t\"])[data-tier=\"t{tier}\"]:not([data-off=\"1\"]) .stress-sub-{bucket} {{ color: var(--tok-{tok_idx}); border-color: var(--v4); }}"
                ));
            }
            1 => {
                append_fmt(writeln!(
                    css,
                    "  .stress-card:nth-child(3n+1) > .stress-card-head:nth-of-type(odd) .stress-tag-{bucket} {{ background-color: var(--tok-{tok_idx}); opacity: 0.96; }}"
                ));
            }
            2 => {
                append_fmt(writeln!(
                    css,
                    "  .stress-card:has(input:checked) ~ .stress-card[data-tier=\"t{tier}\"] .stress-tag-{bucket} {{ border-color: var(--accent-alt); padding-left: var(--dim-{tok_idx}); }}"
                ));
            }
            _ => {
                append_fmt(writeln!(
                    css,
                    "  :where(.stress-card) .stress-card-title[data-band=\"b{bucket}\"]:hover {{ color: var(--accent); }}"
                ));
            }
        }
    }
    css.push_str("}\n");
}
