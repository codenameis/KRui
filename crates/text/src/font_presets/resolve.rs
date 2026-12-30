//! Deferred font file matching, family alias stems, and environment override checks.

pub(crate) const FONT_FILE_EXTENSIONS: &[&str] = &["ttf", "otf", "ttc", "otc"];

pub(crate) fn is_font_file_extension(path: &std::path::Path) -> Option<(&str, String)> {
    let name = path.file_name()?.to_str()?;
    let (stem, ext) = name.rsplit_once('.')?;
    let ext_low = ext.to_ascii_lowercase();
    FONT_FILE_EXTENSIONS
        .contains(&ext_low.as_str())
        .then_some((stem, ext_low))
}

fn family_alias_stem_prefixes(fam_low: &str) -> &'static [&'static str] {
    match fam_low {
        "comic sans ms" => &["comic"],
        "times new roman" => &["times"],
        "courier new" => &["cour"],
        "segoe ui" => &["segoeui", "seguibl", "seguili", "seguisb", "seguisl"],
        "segoe ui semibold" => &["seguisb"],
        "segoe ui light" => &["segoeuil", "seguili"],
        "segoe ui black" => &["seguibl"],
        "segoe ui variable"
        | "segoe ui variable text"
        | "segoe ui variable display"
        | "segoe ui variable small" => &["seguivar"],
        "segoe ui emoji" => &["seguiemj"],
        "segoe ui symbol" => &["seguisym"],
        "malgun gothic" | "맑은 고딕" => &["malgun"],
        "trebuchet ms" => &["trebuc"],
        "batang" | "바탕" => &["batang"],
        "nanumgothic" | "나눔고딕" => &["nanumgothic"],
        "nanummyeongjo" | "나눔명조" => &["nanummyeongjo"],
        "nanumgothiccoding" | "나눔고딕코딩" => &["nanumgothiccoding"],
        "yu gothic" | "yu gothic ui" => &["yugoth"],
        "microsoft yahei" | "microsoft yahei ui" => &["msyh"],
        "microsoft jhenghei" | "microsoft jhenghei ui" => &["msjh"],
        "noto color emoji" => &["notocoloremoji"],
        "nirmala ui" => &["nirmala"],
        "leelawadee ui" => &["leelawui"],
        "ms gothic" => &["msgothic"],
        "lucida console" => &["lucon"],
        "palatino linotype" => &["pala"],
        _ => &[],
    }
}

fn normalized_alnum_lower(s: &str) -> String {
    s.bytes()
        .filter(|b| b.is_ascii_alphanumeric())
        .map(|b| b.to_ascii_lowercase() as char)
        .collect()
}

pub(crate) fn deferred_font_path_matches_family(path: &std::path::Path, family_name: &str) -> bool {
    let Some((stem, _)) = is_font_file_extension(path) else {
        return false;
    };
    let stem_alnum = normalized_alnum_lower(stem);
    if stem_alnum.is_empty() {
        return false;
    }
    let trimmed = family_name.trim().to_ascii_lowercase();
    for alias in family_alias_stem_prefixes(&trimmed) {
        if stem_alnum.starts_with(alias) {
            return true;
        }
    }
    let fam_alnum = normalized_alnum_lower(&trimmed);
    if fam_alnum.len() >= 3 && stem_alnum.starts_with(&fam_alnum) {
        return true;
    }
    if !fam_alnum.starts_with("microsoft")
        && !fam_alnum.starts_with("noto")
        && let Some(first_word) = trimmed.split_whitespace().next()
    {
        let word_alnum = normalized_alnum_lower(first_word);
        if word_alnum.len() >= 4
            && !matches!(word_alnum.as_str(), "sans" | "serif" | "mono" | "font")
            && stem_alnum.starts_with(&word_alnum)
        {
            return true;
        }
    }
    false
}

#[cfg(feature = "system-fonts")]
pub(crate) fn has_matching_deferred_family_file(
    pending: &[std::path::PathBuf],
    family_name: &str,
) -> bool {
    pending
        .iter()
        .any(|path| deferred_font_path_matches_family(path, family_name))
}

#[cfg(feature = "system-fonts")]
pub(crate) fn load_matching_deferred_family_files(
    db: &mut cosmic_text::fontdb::Database,
    pending: &mut Vec<std::path::PathBuf>,
    family_name: &str,
) -> bool {
    if pending.is_empty() {
        return false;
    }
    let before_faces = db.faces().count();
    let mut keep = Vec::with_capacity(pending.len());
    for path in pending.drain(..) {
        if deferred_font_path_matches_family(&path, family_name) {
            drop(db.load_font_file(&path));
        } else {
            keep.push(path);
        }
    }
    *pending = keep;
    db.faces().count() > before_faces
}
