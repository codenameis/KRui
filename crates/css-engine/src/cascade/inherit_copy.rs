//! Inherited CSS property copying extracted from `cascade/reset.rs`.

use crate::computed_style::ComputedNodeStyle;

pub(super) fn copy_prop_from(prop: &str, src: &ComputedNodeStyle, dst: &mut ComputedNodeStyle) {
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
        "border-width" => {
            dst.layout.border_width = src.layout.border_width;
            dst.layout.border_edges = src.layout.border_edges;
            let _ = dst.paint.set_raw_border_width(src.paint.raw_border_width);
        }
        "border-style" => {
            let _ = dst.paint.set_border_style_mask(src.paint.border_style_mask);
            dst.layout.border_style_mask = src.layout.border_style_mask;
        }
        "border-color" => {
            dst.paint.border_color = src.paint.border_color;
            dst.paint.border_side_colors = src.paint.border_side_colors;
        }
        "width" => dst.deferred_mut().width = src.inherited_width_dim(),
        "height" => dst.deferred_mut().height = src.inherited_height_dim(),
        "padding" => dst.deferred_mut().padding = src.inherited_padding_dims(),
        "margin" => dst.deferred_mut().margin = src.inherited_margin_dims(),
        "display" => {
            dst.layout.display = src.layout.display;
            dst.layout
                .explicit_flags
                .set_display_explicit_flex(src.layout.explicit_flags.display_explicit_flex());
        }
        _ => copy_text_and_accent_prop(prop, src, dst),
    }
}

fn copy_text_and_accent_prop(prop: &str, src: &ComputedNodeStyle, dst: &mut ComputedNodeStyle) {
    match prop {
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
            dst.inherited.text.caret_color = src.inherited.text.caret_color;
        }
        "accent-color" => {
            dst.paint.accent_color = src.paint.accent_color;
            dst.inherited.text.accent_color = src.inherited.text.accent_color;
            dst.inherited.text.author_accent_color = src.inherited.text.author_accent_color;
        }
        "scrollbar-color" => {
            dst.paint.scrollbar_color = src.paint.scrollbar_color;
            dst.inherited.text.scrollbar_color = src.inherited.text.scrollbar_color;
        }
        _ => {}
    }
}
