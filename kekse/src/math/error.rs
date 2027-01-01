use std::fmt;

use crate::i18n::{pick, Locale};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MathError {
    DivisionByZero,
    DomainError(String),
    Overflow,
    SyntaxError(String),
    UnexpectedToken(String),
    InvalidOperator(String),
    UnknownIdentifier(String),
    ConstantReassignment(String),
    WrongArity {
        name: String,
        expected: String,
        got: usize,
    },
    InputTooLong {
        max: usize,
    },
    TooManyTokens {
        max: usize,
    },
    RecursionLimit {
        max: usize,
    },
    TooManyStatements {
        max: usize,
    },
    MatrixDimensionError(String),
    MatrixLimitExceeded {
        max: usize,
    },
    MatrixSingular,
    TypeError(String),
}

impl MathError {
    pub fn localized(&self, locale: Locale) -> String {
        match self {
            MathError::DivisionByZero => pick(
                locale,
                "Division by zero is undefined.",
                "Sıfıra bölme tanımsızdır.",
                "Division durch Null ist undefiniert.",
            )
            .to_string(),
            MathError::DomainError(detail) => match locale {
                Locale::En => format!("Math domain error: {detail}"),
                Locale::Tr => format!("Matematiksel tanım kümesi hatası: {detail}"),
                Locale::De => format!("Definitionsbereichsfehler: {detail}"),
            },
            MathError::Overflow => pick(
                locale,
                "The result is too large to represent.",
                "Sonuç temsil edilemeyecek kadar büyük.",
                "Das Ergebnis ist zu groß zur Darstellung.",
            )
            .to_string(),
            MathError::SyntaxError(detail) => match locale {
                Locale::En => format!("Syntax error: {detail}"),
                Locale::Tr => format!("Sözdizimi hatası: {detail}"),
                Locale::De => format!("Syntaxfehler: {detail}"),
            },
            MathError::UnexpectedToken(tok) => match locale {
                Locale::En => format!("Unexpected token: `{tok}`."),
                Locale::Tr => format!("Beklenmeyen ifade: `{tok}`."),
                Locale::De => format!("Unerwartetes Token: `{tok}`."),
            },
            MathError::InvalidOperator(op) => match locale {
                Locale::En => format!("Invalid operator sequence: `{op}`."),
                Locale::Tr => format!("Geçersiz operatör dizisi: `{op}`."),
                Locale::De => format!("Ungültige Operatorfolge: `{op}`."),
            },
            MathError::UnknownIdentifier(name) => match locale {
                Locale::En => format!("Unknown variable or function: `{name}`."),
                Locale::Tr => format!("Bilinmeyen değişken veya fonksiyon: `{name}`."),
                Locale::De => format!("Unbekannte Variable oder Funktion: `{name}`."),
            },
            MathError::ConstantReassignment(name) => match locale {
                Locale::En => format!("Cannot reassign built-in constant `{name}`."),
                Locale::Tr => format!("Yerleşik sabit `{name}` yeniden atanamaz."),
                Locale::De => {
                    format!("Die eingebaute Konstante `{name}` kann nicht überschrieben werden.")
                }
            },
            MathError::WrongArity {
                name,
                expected,
                got,
            } => match locale {
                Locale::En => {
                    format!("Function `{name}` expects {expected} argument(s), got {got}.")
                }
                Locale::Tr => {
                    format!("`{name}` fonksiyonu {expected} argüman bekliyor, {got} verildi.")
                }
                Locale::De => {
                    format!("Funktion `{name}` erwartet {expected} Argument(e), erhalten: {got}.")
                }
            },
            MathError::InputTooLong { max } => match locale {
                Locale::En => format!("Expression exceeds the maximum length of {max} characters."),
                Locale::Tr => format!("İfade en fazla {max} karakter uzunluğunda olabilir."),
                Locale::De => format!("Ausdruck überschreitet die maximale Länge von {max} Zeichen."),
            },
            MathError::TooManyTokens { max } => match locale {
                Locale::En => format!("Expression exceeds the maximum of {max} tokens."),
                Locale::Tr => format!("İfade en fazla {max} öğe içerebilir."),
                Locale::De => format!("Ausdruck überschreitet das Limit von {max} Tokens."),
            },
            MathError::RecursionLimit { max } => match locale {
                Locale::En => format!("Expression nesting exceeds the limit of {max} levels."),
                Locale::Tr => format!("İfade iç içe geçme sınırı ({max}) aşıldı."),
                Locale::De => format!("Verschachtelungstiefe überschreitet das Limit von {max}."),
            },
            MathError::TooManyStatements { max } => match locale {
                Locale::En => format!("Expression exceeds the maximum of {max} statements."),
                Locale::Tr => format!("İfade en fazla {max} deyim içerebilir."),
                Locale::De => format!("Ausdruck überschreitet das Limit von {max} Anweisungen."),
            },
            MathError::MatrixDimensionError(detail) => match locale {
                Locale::En => format!("Matrix dimension error: {detail}"),
                Locale::Tr => format!("Matris boyut hatası: {detail}"),
                Locale::De => format!("Matrixdimensionsfehler: {detail}"),
            },
            MathError::MatrixLimitExceeded { max } => match locale {
                Locale::En => format!("Matrix dimensions cannot exceed {max}×{max}."),
                Locale::Tr => format!("Matris boyutları {max}×{max} sınırını aşamaz."),
                Locale::De => format!("Matrixdimensionen dürfen {max}×{max} nicht überschreiten."),
            },
            MathError::MatrixSingular => pick(
                locale,
                "Matrix is singular and cannot be inverted.",
                "Matris tekil olduğu için tersi alınamaz.",
                "Die Matrix ist singulär und kann nicht invertiert werden.",
            )
            .to_string(),
            MathError::TypeError(detail) => match locale {
                Locale::En => format!("Type error: {detail}"),
                Locale::Tr => format!("Tür hatası: {detail}"),
                Locale::De => format!("Typfehler: {detail}"),
            },
        }
    }
}

impl fmt::Display for MathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.localized(Locale::En))
    }
}

impl std::error::Error for MathError {}
