use std::sync::OnceLock;

use ab_glyph::{Font, FontRef};

const DM_SERIF_REGULAR_BYTES: &[u8] = include_bytes!("assets/fonts/DMSerifDisplay-Regular.ttf");
const DM_SERIF_ITALIC_BYTES: &[u8] = include_bytes!("assets/fonts/DMSerifDisplay-Italic.ttf");
const POPPINS_REGULAR_BYTES: &[u8] = include_bytes!("assets/fonts/Poppins-Regular.ttf");
const POPPINS_BOLD_BYTES: &[u8] = include_bytes!("assets/fonts/Poppins-Bold.ttf");
const ANTON_REGULAR_BYTES: &[u8] = include_bytes!("assets/fonts/Anton-Regular.ttf");

fn load_font(
    cell: &'static OnceLock<FontRef<'static>>,
    bytes: &'static [u8],
    name: &str,
) -> &'static FontRef<'static> {
    cell.get_or_init(|| {
        FontRef::try_from_slice(bytes)
            .unwrap_or_else(|e| panic!("failed to parse bundled font {name}: {e}"))
    })
}

pub fn serif() -> &'static FontRef<'static> {
    static CELL: OnceLock<FontRef<'static>> = OnceLock::new();
    load_font(&CELL, DM_SERIF_REGULAR_BYTES, "DMSerifDisplay-Regular.ttf")
}

pub fn serif_italic() -> &'static FontRef<'static> {
    static CELL: OnceLock<FontRef<'static>> = OnceLock::new();
    load_font(&CELL, DM_SERIF_ITALIC_BYTES, "DMSerifDisplay-Italic.ttf")
}

pub fn sans() -> &'static FontRef<'static> {
    static CELL: OnceLock<FontRef<'static>> = OnceLock::new();
    load_font(&CELL, POPPINS_REGULAR_BYTES, "Poppins-Regular.ttf")
}

pub fn sans_bold() -> &'static FontRef<'static> {
    static CELL: OnceLock<FontRef<'static>> = OnceLock::new();
    load_font(&CELL, POPPINS_BOLD_BYTES, "Poppins-Bold.ttf")
}

pub fn display() -> &'static FontRef<'static> {
    static CELL: OnceLock<FontRef<'static>> = OnceLock::new();
    load_font(&CELL, ANTON_REGULAR_BYTES, "Anton-Regular.ttf")
}

pub fn has_glyph(font: &FontRef<'static>, ch: char) -> bool {
    font.glyph_id(ch).0 != 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_bundled_fonts_parse_and_support_turkish_glyphs() {
        let turkish = ['ğ', 'Ğ', 'ü', 'Ü', 'ş', 'Ş', 'ö', 'Ö', 'ç', 'Ç', 'ı', 'İ'];
        let fonts = [
            ("DMSerifDisplay-Regular", serif()),
            ("DMSerifDisplay-Italic", serif_italic()),
            ("Poppins-Regular", sans()),
            ("Poppins-Bold", sans_bold()),
            ("Anton-Regular", display()),
        ];

        for (name, font) in fonts {
            for ch in turkish {
                assert!(
                    has_glyph(font, ch),
                    "font {name} is missing Turkish glyph '{ch}' (U+{:04X})",
                    ch as u32
                );
            }
        }
    }
}
