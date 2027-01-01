use crate::bot::Interaction;

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum Locale {
    #[default]
    En,
    Tr,
    De,
}

impl Locale {
    pub fn code(self) -> &'static str {
        match self {
            Locale::En => "en",
            Locale::Tr => "tr",
            Locale::De => "de",
        }
    }

    pub fn from_discord_locale(raw: &str) -> Self {
        let normalized = raw.trim().to_ascii_lowercase();
        if normalized == "tr" || normalized.starts_with("tr-") || normalized.starts_with("tr_") {
            Locale::Tr
        } else if normalized == "de"
            || normalized.starts_with("de-")
            || normalized.starts_with("de_")
        {
            Locale::De
        } else {
            Locale::En
        }
    }

    pub fn from_interaction(interaction: &Interaction) -> Self {
        Self::from_discord_locale(&interaction.locale)
    }
}

pub fn pick<'a>(locale: Locale, en: &'a str, tr: &'a str, de: &'a str) -> &'a str {
    match locale {
        Locale::En => en,
        Locale::Tr => tr,
        Locale::De => de,
    }
}

pub fn tr_loc(text: &str) -> Vec<(String, String)> {
    vec![("tr".to_string(), text.to_string())]
}

pub fn tr_de_loc(tr: &str, de: &str) -> Vec<(String, String)> {
    vec![
        ("tr".to_string(), tr.to_string()),
        ("de".to_string(), de.to_string()),
    ]
}
