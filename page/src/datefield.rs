/// Returns the text a person reads and types for the ISO date `iso` (`YYYY-MM-DD`) in language `lang` (`dd/mm/yyyy` in pt-BR, `mm/dd/yyyy` in en); empty when `iso` is empty or not a date.
#[allow(dead_code)]
pub fn shown(_iso: &str, _lang: &str) -> String {
    String::new()
}

/// Returns the ISO date (`YYYY-MM-DD`) of the text `text` typed in the order of language `lang`; None when it is incomplete or not a real calendar day.
#[allow(dead_code)]
pub fn parse(_text: &str, _lang: &str) -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::{parse, shown};

    #[test]
    fn the_date_follows_the_language() {
        assert_eq!(shown("2026-12-16", "pt-BR"), "16/12/2026");
        assert_eq!(shown("2026-12-16", "en"), "12/16/2026");
        assert_eq!(shown("", "pt-BR"), "");
        assert_eq!(parse("16/12/2026", "pt-BR"), Some("2026-12-16".into()));
        assert_eq!(parse("31/02/2026", "pt-BR"), None);
    }
}
