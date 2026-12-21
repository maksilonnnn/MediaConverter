//! Windows UI language detection.

use mc_core::i18n::Lang;

/// Returns the interface language selected by Windows (`GetUserDefaultUILanguage`).
/// Russian (primary language id 0x19) maps to [`Lang::Ru`], everything else to [`Lang::En`].
pub fn system_lang() -> Lang {
    let lang_id = unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() } as u32;
    lang_from_ui_language_id(lang_id)
}

/// Maps a Win32 LANGID to the application language.
pub fn lang_from_ui_language_id(lang_id: u32) -> Lang {
    Lang::from_lang_id(lang_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_primary_language_ids() {
        // Russian (ru-RU 0x0419, ru-BY etc. share primary id 0x19).
        assert_eq!(lang_from_ui_language_id(0x0419), Lang::Ru);
        assert_eq!(lang_from_ui_language_id(0x0422), Lang::En); // Ukrainian is not Russian
        assert_eq!(lang_from_ui_language_id(0x0409), Lang::En);
        assert_eq!(lang_from_ui_language_id(0x0407), Lang::En);
        assert_eq!(lang_from_ui_language_id(0x0019), Lang::Ru);
        assert_eq!(Lang::from_lang_id(0x1419), Lang::Ru);
    }

    #[test]
    fn system_lang_is_ru_or_en() {
        let lang = system_lang();
        assert!(matches!(lang, Lang::Ru | Lang::En));
        assert_eq!(lang.code() == "ru", lang == Lang::Ru);
    }
}
