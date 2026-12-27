//! Pure CSS logical-to-physical property and corner mapping leaf module.

const LOGICAL_PHYSICAL_MAP: &[(&str, &str, &str)] = &[
    ("margin-inline-start", "margin-left", "margin-right"),
    ("margin-inline-end", "margin-right", "margin-left"),
    ("margin-block-start", "margin-top", "margin-top"),
    ("margin-block-end", "margin-bottom", "margin-bottom"),
    ("padding-inline-start", "padding-left", "padding-right"),
    ("padding-inline-end", "padding-right", "padding-left"),
    ("padding-block-start", "padding-top", "padding-top"),
    ("padding-block-end", "padding-bottom", "padding-bottom"),
    ("inset-inline-start", "left", "right"),
    ("inset-inline-end", "right", "left"),
    ("inset-block-start", "top", "top"),
    ("inset-block-end", "bottom", "bottom"),
    ("border-inline-start", "border-left", "border-right"),
    ("border-inline-end", "border-right", "border-left"),
    ("border-block-start", "border-top", "border-top"),
    ("border-block-end", "border-bottom", "border-bottom"),
    (
        "border-inline-start-width",
        "border-left-width",
        "border-right-width",
    ),
    (
        "border-inline-end-width",
        "border-right-width",
        "border-left-width",
    ),
    (
        "border-block-start-width",
        "border-top-width",
        "border-top-width",
    ),
    (
        "border-block-end-width",
        "border-bottom-width",
        "border-bottom-width",
    ),
    (
        "border-inline-start-style",
        "border-left-style",
        "border-right-style",
    ),
    (
        "border-inline-end-style",
        "border-right-style",
        "border-left-style",
    ),
    (
        "border-block-start-style",
        "border-top-style",
        "border-top-style",
    ),
    (
        "border-block-end-style",
        "border-bottom-style",
        "border-bottom-style",
    ),
    (
        "border-inline-start-color",
        "border-left-color",
        "border-right-color",
    ),
    (
        "border-inline-end-color",
        "border-right-color",
        "border-left-color",
    ),
    (
        "border-block-start-color",
        "border-top-color",
        "border-top-color",
    ),
    (
        "border-block-end-color",
        "border-bottom-color",
        "border-bottom-color",
    ),
    (
        "border-start-start-radius",
        "border-top-left-radius",
        "border-top-right-radius",
    ),
    (
        "border-start-end-radius",
        "border-top-right-radius",
        "border-top-left-radius",
    ),
    (
        "border-end-start-radius",
        "border-bottom-left-radius",
        "border-bottom-right-radius",
    ),
    (
        "border-end-end-radius",
        "border-bottom-right-radius",
        "border-bottom-left-radius",
    ),
];

/// Maps a CSS logical box/radius property to its physical equivalent for LTR or RTL flow.
pub(crate) fn canonical_physical_prop(prop: &str, rtl: bool) -> Option<&'static str> {
    LOGICAL_PHYSICAL_MAP
        .iter()
        .find(|(logical, _, _)| *logical == prop)
        .map(|(_, ltr, r)| if rtl { *r } else { *ltr })
}

/// Maps a logical `border-*-radius` property to corner index `[TL, TR, BR, BL]`.
pub(crate) fn logical_corner_index(prop: &str, rtl: bool) -> Option<usize> {
    match prop {
        "border-start-start-radius" => Some(usize::from(rtl)),
        "border-start-end-radius" => Some(usize::from(!rtl)),
        "border-end-end-radius" => Some(if rtl { 3 } else { 2 }),
        "border-end-start-radius" => Some(if rtl { 2 } else { 3 }),
        _ => None,
    }
}
