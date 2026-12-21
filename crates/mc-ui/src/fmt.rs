//! Localized formatting helpers for the UI: percentages, durations and sizes.

use mc_core::i18n::Lang;

/// Formats a 0..=100 percentage with no decimals (e.g. `42%`).
pub fn percent(value: f64) -> String {
    let clamped = value.clamp(0.0, 100.0);
    format!("{:.0}%", clamped)
}

/// Formats a 0..=100 percentage with a fixed number of decimals, using the
/// locale decimal separator (`42,5%` for Russian, `42.5%` for English).
pub fn percent_precise(lang: Lang, value: f64, decimals: usize) -> String {
    let clamped = value.clamp(0.0, 100.0);
    let mut s = format!("{:.*}", decimals, clamped);
    if lang == Lang::Ru {
        s = s.replace('.', ",");
    }
    format!("{s}%")
}

/// Formats a duration in milliseconds as `MM:SS` or `H:MM:SS`.
pub fn duration(ms: u64) -> String {
    let total_secs = ms / 1000;
    let hours = total_secs / 3600;
    let minutes = (total_secs % 3600) / 60;
    let seconds = total_secs % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}

/// Formats a byte count using binary units with a localized decimal separator and
/// localized unit abbreviations.
pub fn size(lang: Lang, bytes: u64) -> String {
    const UNITS: [[&str; 2]; 4] = [
        ["Б", "B"],
        ["КБ", "KB"],
        ["МБ", "MB"],
        ["ГБ", "GB"],
    ];
    let mut value = bytes as f64;
    let mut unit = 0usize;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    let idx = if lang == Lang::Ru { 0 } else { 1 };
    let text = if unit == 0 {
        format!("{}", bytes)
    } else if lang == Lang::Ru {
        format!("{value:.1}").replace('.', ",")
    } else {
        format!("{value:.1}")
    };
    format!("{text} {}", UNITS[unit][idx])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_formats() {
        assert_eq!(percent(0.0), "0%");
        assert_eq!(percent(45.6), "46%");
        assert_eq!(percent(140.0), "100%");
        assert_eq!(percent_precise(Lang::Ru, 12.34, 1), "12,3%");
        assert_eq!(percent_precise(Lang::En, 12.34, 1), "12.3%");
    }

    #[test]
    fn duration_formats() {
        assert_eq!(duration(0), "00:00");
        assert_eq!(duration(59_999), "00:59");
        assert_eq!(duration(61_000), "01:01");
        assert_eq!(duration(3_600_000), "1:00:00");
        assert_eq!(duration(3_723_000), "1:02:03");
    }

    #[test]
    fn size_formats() {
        assert_eq!(size(Lang::Ru, 512), "512 Б");
        assert_eq!(size(Lang::En, 512), "512 B");
        assert_eq!(size(Lang::Ru, 1536), "1,5 КБ");
        assert_eq!(size(Lang::En, 1536), "1.5 KB");
        assert_eq!(size(Lang::En, 5 * 1024 * 1024), "5.0 MB");
        assert_eq!(size(Lang::Ru, 5 * 1024 * 1024), "5,0 МБ");
    }
}
