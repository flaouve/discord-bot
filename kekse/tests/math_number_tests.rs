use kekse_bot::i18n::Locale;
use kekse_bot::math::error::MathError;
use kekse_bot::math::number::{AngleUnit, Number};

#[test]
fn exact_integer_and_decimal_formatting() {
    assert_eq!(Number::from_f64(42.0).unwrap().format_human(), "42");
    assert_eq!(Number::from_f64(-0.0).unwrap().format_human(), "0");
    assert_eq!(Number::zero().format_human(), "0");

    let sum = Number::from_f64(0.1)
        .unwrap()
        .add(&Number::from_f64(0.2).unwrap())
        .unwrap();
    assert_eq!(sum.format_human(), "0.3");

    let div = Number::from_f64(7.0)
        .unwrap()
        .div(&Number::from_f64(3.0).unwrap())
        .unwrap();
    assert_eq!(div.format_human(), "2.333333");

    let tiny = Number::from_f64(1e-10).unwrap().format_human();
    assert_ne!(tiny, "0");
    assert!(
        tiny.contains("× 10^-10"),
        "expected scientific notation for 1e-10, got: {tiny}"
    );

    let big_half = Number::from_f64(1_000_000_000.5).unwrap().format_human();
    assert_eq!(big_half, "1000000000.5");
}

#[test]
fn pow_overflow_uses_sci_representation() {
    let base = Number::from_f64(51898.0).unwrap();
    let exp = Number::from_f64(545.0).unwrap();
    let res = base.pow(&exp).unwrap();

    assert!(matches!(res, Number::Sci { .. }));
    let formatted = res.format_human();
    assert!(
        formatted.contains("× 10^2569"),
        "expected '× 10^2569', got: {formatted}"
    );
    assert!(
        formatted.contains("5.71"),
        "expected mantissa starting with '5.71', got: {formatted}"
    );
}

#[test]
fn factorial_exact_and_stirling_sci() {
    assert_eq!(
        Number::from_f64(0.0)
            .unwrap()
            .factorial()
            .unwrap()
            .format_human(),
        "1"
    );
    assert_eq!(
        Number::from_f64(5.0)
            .unwrap()
            .factorial()
            .unwrap()
            .format_human(),
        "120"
    );
    let f170 = Number::from_f64(170.0).unwrap().factorial().unwrap();
    assert!(f170.to_f64().is_some_and(f64::is_finite));

    let big = Number::from_f64(65_849_849.0).unwrap().factorial().unwrap();
    assert!(matches!(big, Number::Sci { .. }));
    let formatted = big.format_human();
    assert!(
        formatted.contains("× 10^"),
        "expected scientific notation, got: {formatted}"
    );
    assert!(!formatted.contains("inf") && !formatted.contains("NaN"));
}

#[test]
fn factorial_rejects_negative_and_non_integer() {
    let neg = Number::from_f64(-1.0).unwrap().factorial();
    assert!(matches!(neg, Err(MathError::DomainError(_))));

    let frac = Number::from_f64(2.5).unwrap().factorial();
    assert!(matches!(frac, Err(MathError::DomainError(_))));
}

#[test]
fn division_by_zero_and_domain_errors() {
    let div0 = Number::from_f64(1.0)
        .unwrap()
        .div(&Number::from_f64(0.0).unwrap());
    assert!(matches!(div0, Err(MathError::DivisionByZero)));

    let sqrt_neg = Number::from_f64(-1.0).unwrap().sqrt();
    assert!(matches!(sqrt_neg, Err(MathError::DomainError(_))));

    let ln_zero = Number::from_f64(0.0).unwrap().ln();
    assert!(matches!(ln_zero, Err(MathError::DomainError(_))));
}

#[test]
fn trig_supports_rad_and_deg() {
    let sin30 = Number::from_f64(30.0).unwrap().sin(AngleUnit::Deg).unwrap();
    assert!((sin30.to_f64().unwrap() - 0.5).abs() < 1e-12);
    assert_eq!(sin30.format_human(), "0.5");

    let cos90 = Number::from_f64(90.0).unwrap().cos(AngleUnit::Deg).unwrap();
    assert_eq!(cos90.format_human(), "0");
    assert!(cos90.is_zero());

    let tan90 = Number::from_f64(90.0).unwrap().tan(AngleUnit::Deg);
    assert!(matches!(tan90, Err(MathError::DomainError(_))));

    let sin_rad = Number::from_f64(std::f64::consts::FRAC_PI_2)
        .unwrap()
        .sin(AngleUnit::Rad)
        .unwrap();
    assert!((sin_rad.to_f64().unwrap() - 1.0).abs() < 1e-12);
}

#[test]
fn sci_arithmetic_and_log10() {
    let a = Number::from_sci(1, 500.0).unwrap();
    let b = Number::from_sci(1, 400.0).unwrap();
    let two = Number::from_f64(2.0).unwrap();

    let prod = a.mul(&two).unwrap();
    let prod_log = prod.log10().unwrap().to_f64().unwrap();
    assert!((prod_log - (500.0 + 2.0_f64.log10())).abs() < 1e-9);

    let quot = a.div(&b).unwrap();
    let quot_log = quot.log10().unwrap().to_f64().unwrap();
    assert!((quot_log - 100.0).abs() < 1e-9);

    let sum = a.add(&Number::from_f64(12345.0).unwrap()).unwrap();
    let sum_log = sum.log10().unwrap().to_f64().unwrap();
    assert!((sum_log - 500.0).abs() < 1e-12);

    let a_log = a.log10().unwrap();
    assert_eq!(a_log.format_human(), "500");
}

#[test]
fn math_error_localized_returns_non_empty_for_all_locales() {
    let errors = [
        MathError::DivisionByZero,
        MathError::DomainError("bad domain".to_string()),
        MathError::Overflow,
        MathError::SyntaxError("bad syntax".to_string()),
        MathError::InputTooLong { max: 512 },
    ];
    for err in &errors {
        for locale in [Locale::En, Locale::Tr, Locale::De] {
            let msg = err.localized(locale);
            assert!(
                !msg.trim().is_empty(),
                "empty message for {err:?} / {locale:?}"
            );
        }
    }
}

#[test]
fn pow_handles_tiny_and_unit_negative_sci_exponents() {
    let tiny_pos = Number::from_sci(1, -500.0).unwrap();
    let tiny_neg = Number::from_sci(-1, -500.0).unwrap();
    let huge_pos = Number::from_sci(1, 500.0).unwrap();
    let huge_neg = Number::from_sci(-1, 500.0).unwrap();

    let two = Number::from_f64(2.0).unwrap();
    let half = Number::from_f64(0.5).unwrap();
    let neg_one = Number::from_f64(-1.0).unwrap();
    let zero = Number::zero();

    assert_eq!(two.pow(&tiny_pos).unwrap().format_human(), "1");
    assert_eq!(half.pow(&tiny_pos).unwrap().format_human(), "1");
    assert_eq!(two.pow(&tiny_neg).unwrap().format_human(), "1");
    assert_eq!(half.pow(&tiny_neg).unwrap().format_human(), "1");

    assert!(matches!(
        zero.pow(&huge_neg),
        Err(MathError::DivisionByZero)
    ));
    assert_eq!(zero.pow(&huge_pos).unwrap().format_human(), "0");
    assert!(matches!(
        neg_one.pow(&huge_pos),
        Err(MathError::DomainError(_))
    ));
    assert!(matches!(
        neg_one.pow(&huge_neg),
        Err(MathError::DomainError(_))
    ));
}
