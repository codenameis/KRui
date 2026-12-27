//! Inherited CSS property copying extracted from `cascade/reset.rs`.

mod border_logical;
mod layout_paint;

use crate::computed_style::ComputedNodeStyle;

pub(super) fn copy_prop_from(
    prop: &str,
    src: &ComputedNodeStyle,
    dst: &mut ComputedNodeStyle,
) -> bool {
    match prop {
        "color" => {
            dst.paint.text_color = src.paint.text_color;
            dst.inherited.color = src.inherited.color;
            dst.inherited.text.color = src.inherited.text.color;
        }
        "color-scheme" => dst.inherited.color_scheme = src.inherited.color_scheme,
        "visibility" => dst.inherited.visibility_hidden = src.inherited.visibility_hidden,
        "pointer-events" => dst.inherited.pointer_events_none = src.inherited.pointer_events_none,
        "cursor" => {
            dst.paint.cursor = src.paint.cursor;
            dst.inherited.cursor = src.inherited.cursor;
        }
        "background-color" => dst.paint.background_color = src.paint.background_color,
        "border-width" => border_logical::copy_border_width_all(src, dst),
        "border-style" => {
            let _ = dst.paint.set_border_style_mask(src.paint.border_style_mask);
            dst.layout.border_style_mask = src.layout.border_style_mask;
        }
        "border-color" => border_logical::copy_border_color_all(src, dst),
        "width" | "inline-size" => dst.deferred_mut().width = src.inherited_width_dim(),
        "height" | "block-size" => dst.deferred_mut().height = src.inherited_height_dim(),
        "padding" => {
            dst.deferred_mut().padding = src.inherited_padding_dims();
            dst.layout
                .explicit_flags
                .set_padding_explicit(src.layout.explicit_flags.padding_explicit());
        }
        "margin" => dst.deferred_mut().margin = src.inherited_margin_dims(),
        "display" => {
            dst.layout.display = src.layout.display;
            dst.layout
                .explicit_flags
                .set_display_explicit_flex(src.layout.explicit_flags.display_explicit_flex());
        }
        _ => return copy_text_and_accent_prop(prop, src, dst),
    }
    true
}

fn copy_font_shorthand(src: &ComputedNodeStyle, dst: &mut ComputedNodeStyle) {
    dst.text.italic = src.text.italic;
    dst.inherited.text.italic = src.inherited.text.italic;
    dst.text.font_weight = src.text.font_weight;
    dst.inherited.text.font_weight = src.inherited.text.font_weight;
    dst.text.font_size = src.text.font_size;
    dst.inherited.font_size_px = src.inherited.font_size_px;
    dst.inherited.text.font_size = src.inherited.text.font_size;
    dst.text.line_height = src.text.line_height;
    dst.inherited.text.line_height = src.inherited.text.line_height;
    dst.text.font_family = src.text.font_family;
    dst.inherited.text.font_family = src.inherited.text.font_family;
}

fn copy_text_and_accent_prop(
    prop: &str,
    src: &ComputedNodeStyle,
    dst: &mut ComputedNodeStyle,
) -> bool {
    match prop {
        "font" => copy_font_shorthand(src, dst),
        "font-size" => {
            dst.text.font_size = src.text.font_size;
            dst.inherited.font_size_px = src.inherited.font_size_px;
            dst.inherited.text.font_size = src.inherited.text.font_size;
        }
        "font-weight" => {
            dst.text.font_weight = src.text.font_weight;
            dst.inherited.text.font_weight = src.inherited.text.font_weight;
        }
        "font-style" => {
            dst.text.italic = src.text.italic;
            dst.inherited.text.italic = src.inherited.text.italic;
        }
        "font-family" => {
            dst.text.font_family = src.text.font_family;
            dst.inherited.text.font_family = src.inherited.text.font_family;
        }
        "line-height" => {
            dst.text.line_height = src.text.line_height;
            dst.inherited.text.line_height = src.inherited.text.line_height;
        }
        "letter-spacing" => {
            dst.text.letter_spacing_px = src.text.letter_spacing_px;
            dst.inherited.text.letter_spacing_px = src.inherited.text.letter_spacing_px;
        }
        "text-align" => {
            dst.text.text_align = src.text.text_align;
            dst.text.text_align_origin = src.text.text_align_origin;
            dst.inherited.text.text_align = src.inherited.text.text_align;
        }
        "direction" => {
            dst.text.direction = src.text.direction;
            dst.inherited.text.direction = src.inherited.text.direction;
        }
        "font-variation-settings" => {
            dst.text.variations = src.text.variations;
            dst.inherited.text.variations = src.inherited.text.variations;
        }
        "white-space" => {
            dst.text.white_space = src.text.white_space;
            dst.inherited.text.white_space = src.inherited.text.white_space;
        }
        "word-break" => {
            dst.text.word_break = src.text.word_break;
            dst.inherited.text.word_break = src.inherited.text.word_break;
        }
        "overflow-wrap" | "word-wrap" => {
            dst.text.overflow_wrap = src.text.overflow_wrap;
            dst.inherited.text.overflow_wrap = src.inherited.text.overflow_wrap;
        }
        "text-box-edge" | "--krui-text-box-edge" => {
            dst.text.text_box_edge = src.text.text_box_edge;
            dst.inherited.text.text_box_edge = src.inherited.text.text_box_edge;
        }
        "caret-color" => {
            dst.paint.caret_color = src.paint.caret_color;
            dst.paint
                .flags
                .set_caret_uses_current_color(src.paint.flags.caret_uses_current_color());
            dst.inherited.text.caret_color = src.inherited.text.caret_color;
            dst.inherited.text.caret_uses_current_color =
                src.inherited.text.caret_uses_current_color;
        }
        "accent-color" => {
            dst.paint.accent_color = src.paint.accent_color;
            dst.paint
                .flags
                .set_author_accent_color(src.paint.flags.author_accent_color());
            dst.inherited.text.accent_color = src.inherited.text.accent_color;
            dst.inherited.text.author_accent_color = src.inherited.text.author_accent_color;
        }
        "scrollbar-color" => {
            dst.paint.scrollbar_color = src.paint.scrollbar_color;
            dst.inherited.text.scrollbar_color = src.inherited.text.scrollbar_color;
        }
        _ => return layout_paint::copy_layout_paint_prop(prop, src, dst),
    }
    true
}

#[cfg(test)]
mod tests {
    use super::copy_prop_from;
    use crate::cascade::reverts::shorthand::known_shorthand_entries;
    use crate::computed_style::ComputedNodeStyle;
    use crate::sheet_parse::decls::KNOWN_CSS_PROPS;

    #[test]
    fn known_css_props_and_shorthand_map_stay_ssot_consistent() {
        let src = ComputedNodeStyle::default();
        let mut dst = ComputedNodeStyle::default();
        let mut dst_rtl = ComputedNodeStyle::default();
        dst_rtl.text.direction = krui_style::TextDirection::Rtl;
        for &prop in KNOWN_CSS_PROPS {
            if prop == "all" {
                continue;
            }
            assert!(
                copy_prop_from(prop, &src, &mut dst),
                "KNOWN_CSS_PROPS entry `{prop}` missing from inherit_copy::copy_prop_from"
            );
            assert!(
                crate::cascade::reset::reset_prop_to_initial(prop, &mut dst),
                "KNOWN_CSS_PROPS entry `{prop}` missing from reset::reset_prop_to_initial (LTR)"
            );
            assert!(
                crate::cascade::reset::reset_prop_to_initial(prop, &mut dst_rtl),
                "KNOWN_CSS_PROPS entry `{prop}` missing from reset::reset_prop_to_initial (RTL)"
            );
        }
        assert!(!copy_prop_from("__unknown_css_prop__", &src, &mut dst));
        assert!(!crate::cascade::reset::reset_prop_to_initial(
            "__unknown_css_prop__",
            &mut dst
        ));
        for &(sh, lhs) in known_shorthand_entries() {
            assert!(
                KNOWN_CSS_PROPS.contains(&sh),
                "SHORTHAND_MAP key `{sh}` missing from KNOWN_CSS_PROPS"
            );
            for &lh in lhs {
                assert!(
                    KNOWN_CSS_PROPS.contains(&lh),
                    "SHORTHAND_MAP longhand `{lh}` (under `{sh}`) missing from KNOWN_CSS_PROPS"
                );
            }
        }
    }

    #[test]
    fn container_type_and_name_inherit_do_not_clobber_sibling_longhand() {
        let mut eng = crate::CssEngine::new(crate::DeviceConfig::default());
        eng.add_stylesheet(
            crate::StyleSheetOrigin::Author,
            ".p { container-name: sidebar; container-type: inline-size; } \
             .c { container-name: card; container-type: inherit; } \
             .c2 { container-type: size; container-name: inherit; }",
        );
        let root = eng.alloc_element("div");
        eng.set_root_element(root);
        let p = eng.alloc_element("div");
        let c = eng.alloc_element("div");
        let c2 = eng.alloc_element("div");
        for (parent, child) in [(root, p), (p, c), (p, c2)] {
            eng.apply_mutation(crate::CssDomMutation::AppendChild { parent, child });
        }
        for (node, cls) in [(p, "p"), (c, "c"), (c2, "c2")] {
            eng.apply_mutation(crate::CssDomMutation::SetClasses {
                node,
                classes: vec![cls.to_owned()],
            });
        }
        drop(eng.restyle());

        let sc = eng.computed_style_borrowed(c).expect("child c style");
        assert!(sc.container.inline_size);
        assert!(!sc.container.block_size);
        let c_names: Vec<&str> = sc
            .container
            .names
            .iter()
            .map(|&a| eng.atom_str(a))
            .collect();
        assert_eq!(c_names, vec!["card"]);

        let sc2 = eng.computed_style_borrowed(c2).expect("child c2 style");
        assert!(sc2.container.inline_size && sc2.container.block_size);
        let c2_names: Vec<&str> = sc2
            .container
            .names
            .iter()
            .map(|&a| eng.atom_str(a))
            .collect();
        assert_eq!(c2_names, vec!["sidebar"]);
    }

    #[test]
    fn caret_accent_and_anim_transition_initial_reset_and_inherit_leave_no_stale_state() {
        let mut eng = crate::CssEngine::new(crate::DeviceConfig::default());
        eng.add_stylesheet(
            crate::StyleSheetOrigin::Author,
            ".reset-c { caret-color: rgb(255, 0, 0); caret-color: initial; } \
             .p-cc { caret-color: currentcolor; } \
             .c-cc { caret-color: auto; caret-color: inherit; } \
             .reset-a { accent-color: rgb(10, 20, 30); accent-color: initial; } \
             .reset-anim { animation: spin 1s; animation-name: initial; } \
             .reset-tr { transition: width 200ms; transition-property: initial; \
                         transition-duration: initial; transition-timing-function: initial; \
                         transition-delay: initial; }",
        );
        let root = eng.alloc_element("div");
        eng.set_root_element(root);
        let rc = eng.alloc_element("div");
        let rc_kid = eng.alloc_element("span");
        let p_cc = eng.alloc_element("div");
        let c_cc = eng.alloc_element("span");
        let ra = eng.alloc_element("div");
        let ranim = eng.alloc_element("div");
        let rtr = eng.alloc_element("div");
        for (p, c) in [
            (root, rc),
            (rc, rc_kid),
            (root, p_cc),
            (p_cc, c_cc),
            (root, ra),
            (root, ranim),
            (root, rtr),
        ] {
            eng.apply_mutation(crate::CssDomMutation::AppendChild {
                parent: p,
                child: c,
            });
        }
        for (n, cls) in [
            (rc, "reset-c"),
            (p_cc, "p-cc"),
            (c_cc, "c-cc"),
            (ra, "reset-a"),
            (ranim, "reset-anim"),
            (rtr, "reset-tr"),
        ] {
            eng.apply_mutation(crate::CssDomMutation::SetClasses {
                node: n,
                classes: vec![cls.to_owned()],
            });
        }
        drop(eng.restyle());

        let s_rc = eng.computed_style_borrowed(rc).expect("reset-c");
        assert_eq!(s_rc.paint.caret_color, None);
        assert_eq!(s_rc.inherited.text.caret_color, None);
        assert!(!s_rc.paint.flags.caret_uses_current_color());
        assert_eq!(
            eng.computed_style_borrowed(rc_kid)
                .expect("rc_kid")
                .paint
                .caret_color,
            None
        );

        let s_ccc = eng.computed_style_borrowed(c_cc).expect("c-cc");
        assert!(s_ccc.paint.flags.caret_uses_current_color());
        assert_eq!(s_ccc.inherited.text.caret_uses_current_color, Some(true));

        let s_ra = eng.computed_style_borrowed(ra).expect("reset-a");
        assert_eq!(s_ra.paint.accent_color, None);
        assert!(!s_ra.paint.flags.author_accent_color());
        assert_eq!(s_ra.inherited.text.author_accent_color, None);

        let s_anim = eng.computed_style_borrowed(ranim).expect("reset-anim");
        assert_eq!(s_anim.paint.animations, krui_style::AnimationListRef::Empty);

        let s_tr = eng.computed_style_borrowed(rtr).expect("reset-tr");
        assert_eq!(s_tr.paint.transition, krui_style::TransitionSpec::NONE);
    }
}
