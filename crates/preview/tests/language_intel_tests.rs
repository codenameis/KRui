//! Unit and integration tests for `krui_preview` `.htmlx` language intelligence.
#![cfg(test)]

use krui_preview::{
    IntelCompletionKind, IntelPosition, IntelSeverity, PropValueKind, VirtualBufferMap,
    WorkspaceIntelCache, analyze_document, code_actions_at, complete_at, definition_at, hover_at,
    list_widget_catalog, normalize_path_key,
};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let seq = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("krui_intel_{tag}_{}_{seq}", std::process::id()));
        drop(fs::remove_dir_all(&dir));
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }
}

impl std::ops::Deref for TempDir {
    type Target = std::path::Path;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        drop(fs::remove_dir_all(&self.0));
    }
}

fn temp_fixture_dir(tag: &str) -> TempDir {
    TempDir::new(tag)
}

fn write_pair(
    dir: &std::path::Path,
    stem: &str,
    htmlx: &str,
    rs: &str,
    css: Option<&str>,
) -> PathBuf {
    let htmlx_path = dir.join(format!("{stem}.htmlx"));
    fs::write(&htmlx_path, htmlx).expect("write htmlx");
    fs::write(dir.join(format!("{stem}.rs")), rs).expect("write rs");
    if let Some(css_src) = css {
        fs::write(dir.join(format!("{stem}.css")), css_src).expect("write css");
    }
    htmlx_path
}

fn find_pos(src: &str, needle: &str) -> IntelPosition {
    let byte = src.find(needle).expect("needle present");
    let before = &src[..byte];
    let line = u32::try_from(before.bytes().filter(|&b| b == b'\n').count()).unwrap();
    let line_start = before.rfind('\n').map_or(0, |i| i + 1);
    let col = u32::try_from(src[line_start..byte].encode_utf16().count()).unwrap();
    IntelPosition {
        line,
        col_utf16: col,
    }
}

#[test]
fn reports_korean_utf16_span_for_unknown_field_and_quick_fix() {
    let dir = temp_fixture_dir("utf16");
    let rs = r#"
#[derive(Widget)]
pub struct Greeting {
    label: Prop<String>,
}
"#;
    let htmlx = "<div class=\"box\">안녕하세요 {labl}</div>";
    let htmlx_path = write_pair(&dir, "greeting", htmlx, rs, Some(".box { color: red; }"));
    let vbufs = VirtualBufferMap::new();
    let mut cache = WorkspaceIntelCache::new();

    let diags = analyze_document(&htmlx_path, htmlx, &dir, &vbufs, &mut cache);
    assert_eq!(diags.len(), 1);
    assert_eq!(diags[0].severity, IntelSeverity::Error);
    assert_eq!(diags[0].code, "unknown-field");
    assert_eq!(diags[0].suggestion.as_deref(), Some("label"));
    let expected_col =
        u32::try_from(htmlx[..htmlx.find("labl").unwrap()].encode_utf16().count()).unwrap() + 1;
    assert_eq!(diags[0].span.start_col, expected_col);

    let actions = code_actions_at(
        &htmlx_path,
        htmlx,
        find_pos(htmlx, "labl"),
        &dir,
        &vbufs,
        &mut cache,
    );
    assert!(actions.iter().any(|a| a.title.contains("label")));
}

#[test]
fn collects_multiple_semantic_component_and_css_diagnostics_in_one_pass() {
    let dir = temp_fixture_dir("multi");
    write_pair(
        &dir,
        "my_badge",
        "<div><span>{title}</span><slot name=\"icon\"></slot></div>",
        r#"
#[derive(Widget)]
pub struct MyBadge {
    title: Prop<String>,
    press: Emit<()>,
}
"#,
        None,
    );
    let page_rs = r#"
#[derive(View)]
pub struct DemoPage {
    ready: bool,
    save_btn: NodeRef,
}
impl DemoPage {
    fn on_save(&mut self) {}
}
"#;
    let page_htmlx = r#"<div class="primry totally-custom-cls">
  <button class="" @click.prevent={missing_fn} style.--bad-token={ready}>Go</button>
  <my-badge titl={ready} @press={on_save} />
</div>"#;
    let page_css = ".primary { color: blue; }\n:root { --good-token: 1px; }\n";
    let page_path = write_pair(&dir, "demo_page", page_htmlx, page_rs, Some(page_css));
    let vbufs = VirtualBufferMap::new();
    let mut cache = WorkspaceIntelCache::new();

    let diags = analyze_document(&page_path, page_htmlx, &dir, &vbufs, &mut cache);
    assert!(
        diags.iter().any(|d| d.code == "unknown-css-class"
            && d.severity == IntelSeverity::Warning
            && d.suggestion.as_deref() == Some("primary")),
        "expected Warning typo for primry, got: {diags:?}"
    );
    assert!(
        diags.iter().any(|d| d.code == "unknown-css-class"
            && d.severity == IntelSeverity::Hint
            && d.message.contains("totally-custom-cls")),
        "expected Hint for undefined class, got: {diags:?}"
    );
    assert!(
        diags
            .iter()
            .any(|d| d.code == "empty-class-attr" && d.severity == IntelSeverity::Hint),
        "expected empty class Hint, got: {diags:?}"
    );
    assert!(
        diags
            .iter()
            .any(|d| d.code == "unsupported-event-modifier" && d.severity == IntelSeverity::Error),
        "expected .prevent error on @click, got: {diags:?}"
    );
    assert!(
        diags
            .iter()
            .any(|d| d.code == "unknown-handler" && d.severity == IntelSeverity::Error),
        "expected missing handler error, got: {diags:?}"
    );
    assert!(
        diags
            .iter()
            .any(|d| d.code == "unknown-css-var" && d.severity == IntelSeverity::Warning),
        "expected undefined css var warning, got: {diags:?}"
    );
    assert!(
        diags
            .iter()
            .any(|d| d.code == "unknown-prop" && d.suggestion.as_deref() == Some("title")),
        "expected unknown prop titl error, got: {diags:?}"
    );
}

#[test]
fn provides_context_completions() {
    let dir = temp_fixture_dir("intel_comp");
    let page_rs = r#"
pub struct RowItem {
    pub id: u64,
    pub title: String,
}

#[derive(View)]
pub struct ListPage {
    items: Vec<RowItem>,
    query: String,
    input_ref: NodeRef,
}

impl ListPage {
    fn on_query(&mut self, value: String) {}
    fn on_clear(&mut self) {}
}
"#;
    write_pair(
        &dir,
        "action_chip",
        "<button>{label}</button>",
        r#"
#[derive(Widget)]
pub struct ActionChip {
    label: Prop<String>,
    selected: Emit<String>,
}
"#,
        None,
    );
    let page_htmlx = r#"<div class="panel">
  <input ref={} value={} @input={on_query} />
  <action-chip label={query} @selected={on_query} />
  <template each={row in items} key={row.id}>
    <span>{row.}</span>
  </template>
</div>"#;
    let page_css = ".panel { display: flex; --accent-color: #2563eb; }";
    let page_path = write_pair(&dir, "list_page", page_htmlx, page_rs, Some(page_css));
    let vbufs = VirtualBufferMap::new();
    let mut cache = WorkspaceIntelCache::new();

    let mut member_pos = find_pos(page_htmlx, "row.}");
    member_pos.col_utf16 += 4;
    let members = complete_at(&page_path, page_htmlx, member_pos, &dir, &vbufs, &mut cache);
    assert!(members.iter().any(|c| c.label == "id"));
    assert!(members.iter().any(|c| c.label == "title"));

    let mut ref_pos = find_pos(page_htmlx, "ref={}");
    ref_pos.col_utf16 += 5;
    let refs = complete_at(&page_path, page_htmlx, ref_pos, &dir, &vbufs, &mut cache);
    assert!(refs.iter().any(|c| c.label == "input_ref"));

    let mut bind_pos = find_pos(page_htmlx, "value={}");
    bind_pos.col_utf16 += 7;
    let binds = complete_at(&page_path, page_htmlx, bind_pos, &dir, &vbufs, &mut cache);
    assert!(binds.iter().any(|c| c.label == "query"));
    assert!(!binds.iter().any(|c| c.label == "input_ref"));

    let comp_attr_src = page_htmlx.replace("<action-chip label", "<action-chip  label");
    let mut comp_attr_pos = find_pos(&comp_attr_src, " label");
    comp_attr_pos.col_utf16 += 1;
    let comp_attrs = complete_at(
        &page_path,
        &comp_attr_src,
        comp_attr_pos,
        &dir,
        &vbufs,
        &mut cache,
    );
    assert!(
        comp_attrs
            .iter()
            .any(|c| c.label == "@selected" && c.kind == IntelCompletionKind::Event)
    );
    assert!(
        comp_attrs.iter().any(|c| c.label == "class."),
        "expected remaining attrs including class., got: {comp_attrs:?}"
    );
}

#[test]
fn provides_hover_definition_and_quick_fixes() {
    let dir = temp_fixture_dir("intel_nav");
    write_pair(
        &dir,
        "action_chip",
        "<button>{label}</button>",
        r#"
#[derive(Widget)]
pub struct ActionChip {
    label: Prop<String>,
    selected: Emit<String>,
}
"#,
        None,
    );
    let page_rs = r#"
pub struct RowItem {
    pub id: u64,
    pub title: String,
}

#[derive(View)]
pub struct ListPage {
    items: Vec<RowItem>,
    query: String,
    input_ref: NodeRef,
}

impl ListPage {
    fn on_query(&mut self, value: String) {}
    fn on_clear(&mut self) {}
}
"#;
    let page_htmlx = r#"<div class="panel">
  <input ref={} value={} @input={on_query} />
  <action-chip label={query} @selected={on_query} />
</div>"#;
    let page_path = write_pair(&dir, "list_page", page_htmlx, page_rs, None);
    let vbufs = VirtualBufferMap::new();
    let mut cache = WorkspaceIntelCache::new();

    // 5. Hover on custom tag and DOM event
    let tag_hover = hover_at(
        &page_path,
        page_htmlx,
        find_pos(page_htmlx, "action-chip"),
        &dir,
        &vbufs,
        &mut cache,
    )
    .expect("hover on action-chip");
    assert!(tag_hover.markdown.contains("ActionChip"));
    assert!(tag_hover.markdown.contains("label"));

    // 6. Go-to-Definition on custom tag, handler, and child prop
    let tag_def = definition_at(
        &page_path,
        page_htmlx,
        find_pos(page_htmlx, "action-chip"),
        &dir,
        &vbufs,
        &mut cache,
    )
    .expect("tag def");
    assert_eq!(
        normalize_path_key(&tag_def.file_path),
        normalize_path_key(&dir.join("action_chip.htmlx"))
    );
    let handler_def = definition_at(
        &page_path,
        page_htmlx,
        find_pos(page_htmlx, "on_query"),
        &dir,
        &vbufs,
        &mut cache,
    )
    .expect("handler def");
    assert_eq!(handler_def.line, 15);
    let prop_def = definition_at(
        &page_path,
        page_htmlx,
        find_pos(page_htmlx, "label={query}"),
        &dir,
        &vbufs,
        &mut cache,
    )
    .expect("prop def");
    assert_eq!(
        normalize_path_key(&prop_def.file_path),
        normalize_path_key(&dir.join("action_chip.rs"))
    );

    // 7. Quick fix for onclick -> @click and missing key on <template each>
    let legacy = "<button onclick={on_clear}>Clear</button>";
    let legacy_actions = code_actions_at(
        &page_path,
        legacy,
        IntelPosition {
            line: 0,
            col_utf16: 10,
        },
        &dir,
        &vbufs,
        &mut cache,
    );
    assert!(legacy_actions.iter().any(|a| a.title.contains("@click")));

    let missing_key = "<div><template each={row in items}><span>x</span></template></div>";
    let key_actions = code_actions_at(
        &page_path,
        missing_key,
        IntelPosition {
            line: 0,
            col_utf16: 10,
        },
        &dir,
        &vbufs,
        &mut cache,
    );
    assert!(
        key_actions.iter().any(|a| a.title.contains("key={row.id}")),
        "expected missing-each-key quick fix, got: {key_actions:?}"
    );
}

#[test]
fn state_dot_chain_fixes_contract_union_and_catalog_work() {
    let dir = temp_fixture_dir("dot_chain");
    fs::write(
        dir.join("Cargo.toml"),
        "[package]\nname=\"demo\"\nversion=\"0.1.0\"\nedition=\"2024\"\n",
    )
    .expect("cargo");
    fs::create_dir_all(dir.join("src")).expect("src");
    fs::write(
        dir.join("src/models.rs"),
        "pub struct InnerCfg { pub name: String, pub enabled: bool }\npub struct AppState { pub cfg: InnerCfg }\n",
    )
    .expect("models");
    let widget_htmlx = r#"<button class.is-prim={variant == "primary"} class.is-ghost={variant == "ghost"}>{label}</button>"#;
    let widget_rs = "#[derive(Widget)]\npub struct FancyBtn {\n    #[ui(default = \"primary\")]\n    variant: Prop<&'static str>,\n    label: Prop<&'static str>,\n    #[ui(two_way = \"toggle\")]\n    active: Prop<bool>,\n    toggle: Emit<bool>,\n}\n";
    let _w = write_pair(&dir.join("src"), "fancy_btn", widget_htmlx, widget_rs, None);
    let page_rs = "use crate::models::AppState;\n#[derive(View)]\npub struct MainView {\n    state: Prop<AppState>,\n    flag: bool,\n}\n";
    let page_htmlx = "<div><fancy-btn variant=\"primry\" label={state.cfg.na} /></div>";
    let page_path = write_pair(&dir.join("src"), "main_view", page_htmlx, page_rs, None);
    let vbufs = VirtualBufferMap::new();
    let mut cache = WorkspaceIntelCache::new();

    let mut pos = find_pos(page_htmlx, "state.cfg.na");
    pos.col_utf16 += 12;
    let items = complete_at(&page_path, page_htmlx, pos, &dir, &vbufs, &mut cache);
    assert!(items.iter().any(|i| i.label == "name"), "got: {items:?}");
    assert!(!items.iter().any(|i| i.label == "enabled"));

    let diags = analyze_document(&page_path, page_htmlx, &dir, &vbufs, &mut cache);
    assert!(diags.iter().any(|d| d.code == "unknown-prop-variant" && d.suggestion.as_deref() == Some("primary")), "diags={diags:?}");
    assert!(
        diags.iter().any(|d| d.code == "missing-component-import"),
        "diags={diags:?}"
    );
    let actions = code_actions_at(
        &page_path,
        page_htmlx,
        find_pos(page_htmlx, "fancy-btn"),
        &dir,
        &vbufs,
        &mut cache,
    );
    assert!(
        actions
            .iter()
            .any(|a| a.edits.iter().any(|e| e.file_path.is_some())),
        "actions={actions:?}"
    );

    let catalog = list_widget_catalog(&page_path, &dir, &vbufs, &mut cache);
    let fancy = catalog
        .iter()
        .find(|c| c.kebab_tag == "fancy-btn")
        .expect("fancy-btn in catalog");
    assert!(fancy.props.iter().any(|p| p.kebab_name == "variant" && matches!(&p.value_kind, PropValueKind::StringUnion { literals, .. } if literals.contains(&"primary".to_string()))));
    assert!(
        fancy
            .props
            .iter()
            .any(|p| p.kebab_name == "active" && p.two_way_emit.as_deref() == Some("toggle"))
    );
}

#[test]
fn multiline_use_import_quick_fix_and_krui_widgets_rewrite_work() {
    let dir = temp_fixture_dir("multiline_use_fix");
    let src_dir = dir.join("src");
    fs::create_dir_all(&src_dir).expect("mkdir src");
    fs::write(
        dir.join("Cargo.toml"),
        "[package]\nname = \"demo\"\n[dependencies]\nkrui = { path = \"..\" }\n",
    )
    .expect("write Cargo.toml");
    let widgets_dir = dir.join("crates/widgets/src/standard");
    fs::create_dir_all(&widgets_dir).expect("mkdir widgets");
    fs::write(
        widgets_dir.join("button.rs"),
        "use ui::{Prop, Widget};\n#[derive(Widget)]\npub struct UiButton {\n    label: Prop<&'static str>,\n}\n",
    )
    .expect("write button.rs");
    fs::write(
        widgets_dir.join("button.htmlx"),
        "<button type=\"button\">{label}</button>",
    )
    .expect("write button.htmlx");
    let page_rs = src_dir.join("page.rs");
    let page_htmlx = src_dir.join("page.htmlx");
    let rs_src = "use ui::{\n    View,\n};\n#[derive(View)]\npub struct Page {}\n";
    let htmlx_src = "<div><ui-button label=\"OK\" /></div>";
    fs::write(&page_rs, rs_src).expect("write page.rs");
    fs::write(&page_htmlx, htmlx_src).expect("write page.htmlx");
    let vbufs = VirtualBufferMap::new();
    let mut cache = WorkspaceIntelCache::new();
    let actions = code_actions_at(
        &page_htmlx,
        htmlx_src,
        find_pos(htmlx_src, "ui-button"),
        &dir,
        &vbufs,
        &mut cache,
    );
    let edit = actions
        .iter()
        .flat_map(|a| a.edits.iter())
        .find(|e| e.file_path.as_deref() == Some(page_rs.as_path()))
        .expect("expected missing-import edit on page.rs");
    assert_eq!(
        edit.span.start_line, 4,
        "must insert after closing `}};` of multi-line use block, got {edit:?}"
    );
    assert!(
        edit.new_text
            .contains("krui::widgets::standard::button::UiButton"),
        "expected krui::widgets:: rewrite for crate depending on krui, got {:?}",
        edit.new_text
    );
}

#[test]
fn use_path_resolution_anchors_krui_widgets_and_preserves_crate_widgets() {
    let dir = temp_fixture_dir("widgets_use_anchor");
    let local_btn = dir.join("src/widgets/standard/button.htmlx");
    let builtin_btn = dir.join("crates/widgets/src/standard/button.htmlx");
    fs::create_dir_all(local_btn.parent().expect("local parent")).expect("mkdir local");
    fs::create_dir_all(builtin_btn.parent().expect("builtin parent")).expect("mkdir builtin");
    fs::write(dir.join("Cargo.toml"), "[package]\nname = \"demo\"\n").expect("write Cargo.toml");
    fs::write(&local_btn, "<button>local</button>").expect("write local");
    fs::write(&builtin_btn, "<button>builtin</button>").expect("write builtin");
    let page_rs = dir.join("src/page.rs");
    let page_htmlx = dir.join("src/page.htmlx");
    let vbufs = VirtualBufferMap::new();

    let cases = [
        (
            "use crate::widgets::standard::button::CustomButton;\n",
            "<div><custom-button /></div>",
            "custom-button",
            &local_btn,
        ),
        (
            "use krui_widgets::standard::button::UiButton;\n",
            "<div><ui-button /></div>",
            "ui-button",
            &builtin_btn,
        ),
        (
            "use krui::widgets::standard::button::UiButton;\n",
            "<div><ui-button /></div>",
            "ui-button",
            &builtin_btn,
        ),
    ];
    for (rs_src, htmlx_src, tag, expected) in cases {
        fs::write(&page_rs, rs_src).expect("write page.rs");
        fs::write(&page_htmlx, htmlx_src).expect("write page.htmlx");
        let mut cache = WorkspaceIntelCache::new();
        let def = definition_at(
            &page_htmlx,
            htmlx_src,
            find_pos(htmlx_src, tag),
            &dir,
            &vbufs,
            &mut cache,
        )
        .unwrap_or_else(|| panic!("expected definition for `{tag}` with `{rs_src}`"));
        assert_eq!(
            normalize_path_key(&def.file_path),
            normalize_path_key(expected),
            "wrong target for `{rs_src}`"
        );
    }
}
