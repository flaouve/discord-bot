use crate::bot::Interaction;

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum Locale {
    #[default]
    En,
    Tr,
}

impl Locale {
    pub fn code(self) -> &'static str {
        match self {
            Locale::En => "en",
            Locale::Tr => "tr",
        }
    }

    pub fn from_discord_locale(raw: &str) -> Self {
        let normalized = raw.trim().to_ascii_lowercase();
        if normalized == "tr" || normalized.starts_with("tr-") || normalized.starts_with("tr_") {
            Locale::Tr
        } else {
            Locale::En
        }
    }

    pub fn from_interaction(interaction: &Interaction) -> Self {
        Self::from_discord_locale(&interaction.locale)
    }
}

pub fn pick<'a>(locale: Locale, en: &'a str, tr: &'a str) -> &'a str {
    match locale {
        Locale::En => en,
        Locale::Tr => tr,
    }
}

pub fn tr_loc(text: &str) -> Vec<(String, String)> {
    vec![("tr".to_string(), text.to_string())]
}
