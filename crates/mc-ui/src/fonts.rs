//! Embedded Cyrillic-capable font (PT Sans, SIL Open Font License 1.1).
//!
//! The TTF and its license live in `assets/fonts/` and are compiled into the binary,
//! so Cyrillic text never depends on fonts installed in Windows.

use egui::{FontData, FontDefinitions, FontFamily};
use std::sync::Arc;

/// Logical font name registered with egui.
pub const FONT_KEY: &str = "pt_sans";
/// Human-readable font name for notices/README.
pub const FONT_FAMILY_NAME: &str = "PT Sans";
/// Embedded font bytes (see `assets/fonts/OFL.txt` for the license).
pub const FONT_BYTES: &[u8] = include_bytes!("../../../assets/fonts/PT_Sans-Web-Regular.ttf");

/// Returns font definitions with PT Sans placed first in both proportional and
/// monospace fallback chains (so Latin, Cyrillic and punctuation render consistently).
pub fn font_definitions() -> FontDefinitions {
    let mut defs = FontDefinitions::default();
    defs.font_data.insert(
        FONT_KEY.to_string(),
        Arc::new(FontData::from_static(FONT_BYTES)),
    );
    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        defs.families
            .entry(family)
            .or_default()
            .insert(0, FONT_KEY.to_string());
    }
    defs
}

/// Installs the embedded font on an egui context.
pub fn install(ctx: &egui::Context) {
    ctx.set_fonts(font_definitions());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_font_is_present_and_registered() {
        assert!(FONT_BYTES.len() > 50_000);
        // TTF magic bytes: 0x00010000 or 'true' / 'OTTO'
        assert!(
            FONT_BYTES.starts_with(&[0x00, 0x01, 0x00, 0x00])
                || FONT_BYTES.starts_with(b"true")
                || FONT_BYTES.starts_with(b"OTTO")
        );
        let defs = font_definitions();
        assert!(defs.font_data.contains_key(FONT_KEY));
        assert_eq!(defs.families[&FontFamily::Proportional][0], FONT_KEY);
        assert_eq!(defs.families[&FontFamily::Monospace][0], FONT_KEY);
    }
}
