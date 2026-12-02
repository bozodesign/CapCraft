//! Languages of caption tracks. A caption track in another language is written by Claude
//! (remote.rs, add_translated_track) onto a new track; CapCraft itself sends words nowhere
//! (the person asked for the online translation to go). These names label those tracks.

/// Languages known by name, with their short codes (ISO 639-1), Spanish first (the person's
/// first pick). Any other language Claude names is kept as it's written.
pub const LANGS: [(&str, &str); 16] = [
    ("es", "Spanish"),
    ("en", "English"),
    ("th", "Thai"),
    ("fr", "French"),
    ("de", "German"),
    ("pt", "Portuguese"),
    ("it", "Italian"),
    ("ja", "Japanese"),
    ("ko", "Korean"),
    ("zh-CN", "Chinese"),
    ("vi", "Vietnamese"),
    ("id", "Indonesian"),
    ("ms", "Malay"),
    ("ru", "Russian"),
    ("ar", "Arabic"),
    ("hi", "Hindi"),
];

/// A language's name from its code (the code itself when it isn't in the list).
pub fn lang_name(code: &str) -> String {
    LANGS.iter().find(|l| l.0.eq_ignore_ascii_case(code)).map(|l| l.1.to_string()).unwrap_or_else(|| code.to_string())
}

/// A language's code from its code or name, any case ("Spanish", "es", "ES").
pub fn find_lang(s: &str) -> Option<&'static str> {
    let s = s.trim();
    LANGS.iter().find(|l| l.0.eq_ignore_ascii_case(s) || l.1.eq_ignore_ascii_case(s)).map(|l| l.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages_are_found_by_name_or_code() {
        assert_eq!(lang_name("es"), "Spanish");
        assert_eq!(lang_name("xx"), "xx");
        assert_eq!(find_lang("SPANISH"), Some("es"));
        assert_eq!(find_lang("ja"), Some("ja"));
        assert_eq!(find_lang("Klingon"), None);
        assert_eq!(LANGS[0].0, "es");
    }
}
