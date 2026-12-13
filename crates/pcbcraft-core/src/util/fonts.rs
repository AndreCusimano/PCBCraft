//! The fonts of the UI, as data: the system UI font files and the fonts the toolkit ships with. The 2D view registers them
//! (`ui_kit::setup_fonts`) and the 3D text reads the same files in the same order (`mesh3d::text3d`).

/// Candidate files of the system UI fonts, by name. The first readable file of a name is that font.
pub const UI_FONT_FILES: [(&str, &[&str]); 2] = [
    (
        "ui",
        &[
            "C:/Windows/Fonts/segoeui.ttf",
            "/System/Library/Fonts/SFNS.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        ],
    ),
    (
        "ui-bold",
        &["C:/Windows/Fonts/segoeuib.ttf", "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf"],
    ),
];

/// The bytes of the system UI font `name` ("ui" or "ui-bold"), when one of its candidate files can be read.
pub fn ui_font_bytes(name: &str) -> Option<Vec<u8>> {
    UI_FONT_FILES
        .iter()
        .find(|(n, _)| *n == name)
        .and_then(|(_, paths)| paths.iter().find_map(|p| std::fs::read(p).ok()))
}

/// The fonts the toolkit ships with (its default font definitions): name, bytes and the tweak scale of each.
pub const BUILTIN_FONTS: [(&str, &[u8], f32); 4] = [
    ("Hack", epaint_default_fonts::HACK_REGULAR, 1.0),
    ("NotoEmoji-Regular", epaint_default_fonts::NOTO_EMOJI_REGULAR, 0.81),
    ("Ubuntu-Light", epaint_default_fonts::UBUNTU_LIGHT, 1.0),
    ("emoji-icon-font", epaint_default_fonts::EMOJI_ICON, 0.90),
];

/// the toolkit's proportional family by default, in fallback order.
pub const BUILTIN_PROPORTIONAL: [&str; 3] = ["Ubuntu-Light", "NotoEmoji-Regular", "emoji-icon-font"];

/// the toolkit's monospace family by default, in fallback order.
pub const BUILTIN_MONOSPACE: [&str; 4] = ["Hack", "Ubuntu-Light", "NotoEmoji-Regular", "emoji-icon-font"];

/// The family lists of the UI, given the system UI fonts that were loaded (`loaded`, by name): the proportional
/// family and the bold one. The loaded system fonts come first; the toolkit's own fonts follow. Shared by `setup_fonts`
/// and the 3D text, which must read the same font files in the same order.
pub fn ui_family_lists(loaded: &[&str]) -> (Vec<String>, Vec<String>) {
    let base: Vec<String> = BUILTIN_PROPORTIONAL.iter().map(|s| s.to_string()).collect();
    let mut prop = base.clone();
    if loaded.contains(&"ui") {
        prop.insert(0, "ui".into());
    }
    let mut bold: Vec<String> = vec![];
    if loaded.contains(&"ui-bold") {
        bold.push("ui-bold".into());
    } else if loaded.contains(&"ui") {
        bold.push("ui".into());
    }
    bold.extend(base);
    (prop, bold)
}
