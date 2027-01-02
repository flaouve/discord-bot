use kekse_bot::math::error::MathError;
use kekse_bot::math::graph::render_function_graph;
use kekse_bot::math::number::AngleUnit;

#[test]
fn renders_linear_and_quadratic_functions_to_png() {
    for expr in [
        "f(x) = 2*x + 1",
        "y = x^2 - 4",
        "a=2; b=3; a*x + b",
        "sin(x)",
    ] {
        let png = render_function_graph(expr, AngleUnit::Rad, 0x5865F2)
            .unwrap_or_else(|e| panic!("failed to render {expr:?}: {e:?}"));
        assert!(
            png.starts_with(&[137, 80, 78, 71, 13, 10, 26, 10]),
            "expected valid PNG header for {expr:?}"
        );
        assert!(
            png.len() > 1000,
            "expected non-trivial PNG output for {expr:?}, got {} bytes",
            png.len()
        );
    }
}

#[test]
fn renders_trig_in_deg_and_handles_asymptotes() {
    let png_deg = render_function_graph("sin(x)", AngleUnit::Deg, 0x2ECC71)
        .expect("sin(x) in deg should render");
    assert!(png_deg.starts_with(&[137, 80, 78, 71, 13, 10, 26, 10]));

    let png_tan = render_function_graph("tan(x)", AngleUnit::Rad, 0xE67E22)
        .expect("tan(x) with asymptotes should still render");
    assert!(png_tan.starts_with(&[137, 80, 78, 71, 13, 10, 26, 10]));

    let png_inv = render_function_graph("1/x", AngleUnit::Rad, 0x5865F2)
        .expect("1/x with discontinuity at 0 should still render");
    assert!(png_inv.starts_with(&[137, 80, 78, 71, 13, 10, 26, 10]));
}

#[test]
fn rejects_invalid_or_all_undefined_expressions() {
    assert!(matches!(
        render_function_graph("4-*7", AngleUnit::Rad, 0x5865F2),
        Err(MathError::UnexpectedToken(_))
    ));
    assert!(matches!(
        render_function_graph("sqrt(-1)", AngleUnit::Rad, 0x5865F2),
        Err(MathError::DomainError(_))
    ));
    assert!(matches!(
        render_function_graph("[[1,2],[3,4]]", AngleUnit::Rad, 0x5865F2),
        Err(MathError::TypeError(_))
    ));
    assert!(matches!(
        render_function_graph("", AngleUnit::Rad, 0x5865F2),
        Err(MathError::SyntaxError(_))
    ));
}
