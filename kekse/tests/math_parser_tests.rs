use kekse_bot::math::error::MathError;
use kekse_bot::math::number::AngleUnit;
use kekse_bot::math::parser::{
    evaluate, evaluate_with_steps, Value, MAX_INPUT_LEN, MAX_RECURSION_DEPTH, MAX_STATEMENTS,
    MAX_STEPS, MAX_TOKENS,
};

fn eval_scalar(input: &str, angle: AngleUnit) -> f64 {
    match evaluate(input, angle).expect("expected Ok(Scalar)") {
        Value::Scalar(n) => n.to_f64().expect("expected finite f64"),
        other => panic!("expected Scalar, got {other:?}"),
    }
}

fn assert_close(actual: f64, expected: f64, tol: f64, context: &str) {
    assert!(
        (actual - expected).abs() <= tol,
        "{context}: expected {expected}, got {actual}"
    );
}

#[test]
fn basic_arithmetic_and_precedence() {
    assert_close(eval_scalar("2+3*4", AngleUnit::Rad), 14.0, 1e-12, "2+3*4");
    assert_close(
        eval_scalar("(2+3)*4", AngleUnit::Rad),
        20.0,
        1e-12,
        "(2+3)*4",
    );
    assert_close(eval_scalar("2^3^2", AngleUnit::Rad), 512.0, 1e-9, "2^3^2");
    assert_close(eval_scalar("4*-7", AngleUnit::Rad), -28.0, 1e-12, "4*-7");
    assert_close(eval_scalar("10%3", AngleUnit::Rad), 1.0, 1e-12, "10%3");
    assert_close(eval_scalar("-2^2", AngleUnit::Rad), -4.0, 1e-12, "-2^2");
    assert_close(eval_scalar("(-2)^2", AngleUnit::Rad), 4.0, 1e-12, "(-2)^2");
    assert_close(eval_scalar("2^-3", AngleUnit::Rad), 0.125, 1e-12, "2^-3");
}

#[test]
fn invalid_operator_sequences_rejected() {
    let err = evaluate("4648+4+94-*4987/948", AngleUnit::Rad).unwrap_err();
    assert!(
        matches!(err, MathError::UnexpectedToken(_)),
        "expected UnexpectedToken, got {err:?}"
    );
    assert!(evaluate("4*/5", AngleUnit::Rad).is_err());
    assert!(evaluate("1+", AngleUnit::Rad).is_err());
    assert!(evaluate("*5", AngleUnit::Rad).is_err());
}

#[test]
fn big_numbers_use_log10_scientific_notation() {
    let p = evaluate("51898^545", AngleUnit::Rad).expect("51898^545 should succeed");
    let p_str = p.format_display();
    assert!(
        p_str.contains("× 10^"),
        "expected scientific notation for 51898^545, got {p_str}"
    );
    assert!(!p_str.contains("inf") && !p_str.contains("NaN"));

    let f = evaluate("65849849!", AngleUnit::Rad).expect("65849849! should succeed");
    let f_str = f.format_display();
    assert!(
        f_str.contains("× 10^"),
        "expected scientific notation for 65849849!, got {f_str}"
    );
    assert!(!f_str.contains("inf") && !f_str.contains("NaN"));
}

#[test]
fn variables_with_explicit_semicolons() {
    assert_close(
        eval_scalar("x=5; y=2; x*y+1", AngleUnit::Rad),
        11.0,
        1e-12,
        "x=5; y=2; x*y+1",
    );
    let val = eval_scalar("x=4+4*4; sin(x)+cos(x)", AngleUnit::Rad);
    let expected = 20.0_f64.sin() + 20.0_f64.cos();
    assert_close(val, expected, 1e-12, "x=4+4*4; sin(x)+cos(x)");
}

#[test]
fn strict_syntax_rejections() {
    assert!(evaluate("x=5 sin(x)", AngleUnit::Rad).is_err());
    assert!(evaluate("sin x", AngleUnit::Rad).is_err());
    assert!(matches!(
        evaluate("pi=3; pi", AngleUnit::Rad),
        Err(MathError::ConstantReassignment(_))
    ));
    assert!(evaluate("sin=1; sin", AngleUnit::Rad).is_err());
    assert!(evaluate("", AngleUnit::Rad).is_err());
    assert!(evaluate("   ", AngleUnit::Rad).is_err());
    assert!(evaluate("(1+2", AngleUnit::Rad).is_err());
    assert!(evaluate("1+2)", AngleUnit::Rad).is_err());
}

#[test]
fn trig_rad_and_deg() {
    assert_close(
        eval_scalar("sin(pi/2)", AngleUnit::Rad),
        1.0,
        1e-12,
        "sin(pi/2) rad",
    );
    assert_close(
        eval_scalar("sin(30)", AngleUnit::Deg),
        0.5,
        1e-12,
        "sin(30) deg",
    );
    assert_close(
        eval_scalar("cos(60)", AngleUnit::Deg),
        0.5,
        1e-12,
        "cos(60) deg",
    );
    assert_close(
        eval_scalar("atan(1)", AngleUnit::Deg),
        45.0,
        1e-12,
        "atan(1) deg",
    );
}

#[test]
fn constants_and_builtins() {
    assert_close(
        eval_scalar("pi", AngleUnit::Rad),
        std::f64::consts::PI,
        1e-12,
        "pi",
    );
    assert_close(
        eval_scalar("e", AngleUnit::Rad),
        std::f64::consts::E,
        1e-12,
        "e",
    );
    assert_close(
        eval_scalar("tau", AngleUnit::Rad),
        std::f64::consts::TAU,
        1e-12,
        "tau",
    );
    assert_close(
        eval_scalar("phi", AngleUnit::Rad),
        (1.0 + 5.0_f64.sqrt()) / 2.0,
        1e-12,
        "phi",
    );

    assert_close(eval_scalar("sqrt(16)", AngleUnit::Rad), 4.0, 1e-12, "sqrt");
    assert_close(eval_scalar("cbrt(27)", AngleUnit::Rad), 3.0, 1e-12, "cbrt");
    assert_close(eval_scalar("abs(-42)", AngleUnit::Rad), 42.0, 1e-12, "abs");
    assert_close(
        eval_scalar("floor(3.9)", AngleUnit::Rad),
        3.0,
        1e-12,
        "floor",
    );
    assert_close(eval_scalar("ceil(3.1)", AngleUnit::Rad), 4.0, 1e-12, "ceil");
    assert_close(
        eval_scalar("round(3.6)", AngleUnit::Rad),
        4.0,
        1e-12,
        "round",
    );
    assert_close(eval_scalar("ln(e)", AngleUnit::Rad), 1.0, 1e-12, "ln");
    assert_close(eval_scalar("log(1000)", AngleUnit::Rad), 3.0, 1e-12, "log");
    assert_close(eval_scalar("log2(8)", AngleUnit::Rad), 3.0, 1e-12, "log2");
    assert_close(eval_scalar("exp(0)", AngleUnit::Rad), 1.0, 1e-12, "exp");
    assert_close(eval_scalar("sinh(0)", AngleUnit::Rad), 0.0, 1e-12, "sinh");
    assert_close(eval_scalar("cosh(0)", AngleUnit::Rad), 1.0, 1e-12, "cosh");
    assert_close(eval_scalar("tanh(0)", AngleUnit::Rad), 0.0, 1e-12, "tanh");
    assert_close(eval_scalar("min(5,2,9)", AngleUnit::Rad), 2.0, 1e-12, "min");
    assert_close(eval_scalar("max(5,2,9)", AngleUnit::Rad), 9.0, 1e-12, "max");
    assert_close(
        eval_scalar("pow(2,10)", AngleUnit::Rad),
        1024.0,
        1e-12,
        "pow",
    );
}

#[test]
fn matrix_expressions() {
    match evaluate("[[1,2],[3,4]] + [[5,6],[7,8]]", AngleUnit::Rad).expect("matrix add") {
        Value::Matrix(m) => {
            assert_eq!(m.rows(), 2);
            assert_eq!(m.cols(), 2);
            assert_close(m.get(0, 0).unwrap().to_f64().unwrap(), 6.0, 1e-12, "0,0");
            assert_close(m.get(1, 1).unwrap().to_f64().unwrap(), 12.0, 1e-12, "1,1");
        }
        other => panic!("expected Matrix, got {other:?}"),
    }

    assert_close(
        eval_scalar("det([[1,2],[3,4]])", AngleUnit::Rad),
        -2.0,
        1e-12,
        "det",
    );

    match evaluate("inv([[4,7],[2,6]])", AngleUnit::Rad).expect("matrix inv") {
        Value::Matrix(m) => {
            assert_close(
                m.get(0, 0).unwrap().to_f64().unwrap(),
                0.6,
                1e-12,
                "inv 0,0",
            );
            assert_close(
                m.get(0, 1).unwrap().to_f64().unwrap(),
                -0.7,
                1e-12,
                "inv 0,1",
            );
            assert_close(
                m.get(1, 0).unwrap().to_f64().unwrap(),
                -0.2,
                1e-12,
                "inv 1,0",
            );
            assert_close(
                m.get(1, 1).unwrap().to_f64().unwrap(),
                0.4,
                1e-12,
                "inv 1,1",
            );
        }
        other => panic!("expected Matrix, got {other:?}"),
    }

    match evaluate("transpose([[1,2,3],[4,5,6]])", AngleUnit::Rad).expect("transpose") {
        Value::Matrix(m) => {
            assert_eq!(m.rows(), 3);
            assert_eq!(m.cols(), 2);
            assert_close(m.get(2, 1).unwrap().to_f64().unwrap(), 6.0, 1e-12, "2,1");
        }
        other => panic!("expected Matrix, got {other:?}"),
    }

    match evaluate("T([[1,2],[3,4]])", AngleUnit::Rad).expect("T alias") {
        Value::Matrix(m) => {
            assert_close(m.get(0, 1).unwrap().to_f64().unwrap(), 3.0, 1e-12, "T 0,1");
            assert_close(m.get(1, 0).unwrap().to_f64().unwrap(), 2.0, 1e-12, "T 1,0");
        }
        other => panic!("expected Matrix, got {other:?}"),
    }

    assert_close(
        eval_scalar("trace([[1,2],[3,4]])", AngleUnit::Rad),
        5.0,
        1e-12,
        "trace",
    );

    match evaluate("2 * [[1,2],[3,4]]", AngleUnit::Rad).expect("scalar mul matrix") {
        Value::Matrix(m) => {
            assert_close(m.get(0, 0).unwrap().to_f64().unwrap(), 2.0, 1e-12, "0,0");
            assert_close(m.get(1, 1).unwrap().to_f64().unwrap(), 8.0, 1e-12, "1,1");
        }
        other => panic!("expected Matrix, got {other:?}"),
    }

    assert_close(
        eval_scalar("A=[[1,2],[3,4]]; det(A)", AngleUnit::Rad),
        -2.0,
        1e-12,
        "A=[[1,2],[3,4]]; det(A)",
    );

    assert!(matches!(
        evaluate("inv([[1,2],[2,4]])", AngleUnit::Rad),
        Err(MathError::MatrixSingular)
    ));
}

#[test]
fn security_and_dos_limits() {
    assert_eq!(MAX_INPUT_LEN, 512);
    assert_eq!(MAX_TOKENS, 256);
    assert_eq!(MAX_RECURSION_DEPTH, 64);
    assert_eq!(MAX_STATEMENTS, 16);

    let too_long = "1+".repeat(300);
    assert!(matches!(
        evaluate(&too_long, AngleUnit::Rad),
        Err(MathError::InputTooLong { max: 512 })
    ));

    let nested = format!("{}1{}", "(".repeat(100), ")".repeat(100));
    assert!(matches!(
        evaluate(&nested, AngleUnit::Rad),
        Err(MathError::RecursionLimit { max: 64 })
    ));

    let many_stmts = (0..17)
        .map(|i| format!("x{i}={i}"))
        .collect::<Vec<_>>()
        .join(";");
    assert!(matches!(
        evaluate(&many_stmts, AngleUnit::Rad),
        Err(MathError::TooManyStatements { max: 16 })
    ));

    let row9 = format!(
        "[{}]",
        std::iter::repeat_n("1", 9).collect::<Vec<_>>().join(",")
    );
    let mat9x9 = format!(
        "[{}]",
        std::iter::repeat_n(row9.as_str(), 9)
            .collect::<Vec<_>>()
            .join(",")
    );
    assert!(matches!(
        evaluate(&mat9x9, AngleUnit::Rad),
        Err(MathError::MatrixLimitExceeded { max: 8 })
    ));

    let many_tokens = std::iter::repeat_n("1", 130).collect::<Vec<_>>().join("+");
    assert!(many_tokens.len() <= MAX_INPUT_LEN);
    assert!(matches!(
        evaluate(&many_tokens, AngleUnit::Rad),
        Err(MathError::TooManyTokens { max: 256 })
    ));
}

#[test]
fn evaluate_with_steps_records_intermediate_steps() {
    let (val, steps) = evaluate_with_steps("2+3*4", AngleUnit::Rad).expect("2+3*4 with steps");
    assert_eq!(val.format_display(), "14");
    assert_eq!(steps.len(), 2, "steps: {steps:?}");
    assert_eq!(steps[0], "3 * 4 = 12");
    assert_eq!(steps[1], "2 + 12 = 14");

    let (val, steps) =
        evaluate_with_steps("x=5; sin(30) + x", AngleUnit::Deg).expect("assign + trig steps");
    assert_eq!(val.format_display(), "5.5");
    assert!(
        steps.iter().any(|s| s == "x = 5"),
        "expected assignment step, got {steps:?}"
    );
    assert!(
        steps.iter().any(|s| s.contains("sin(30°) = 0.5")),
        "expected deg trig step, got {steps:?}"
    );
    assert!(
        steps.iter().any(|s| s == "0.5 + 5 = 5.5"),
        "expected addition step, got {steps:?}"
    );
}

#[test]
fn evaluate_with_steps_handles_factorial_and_matrix_and_caps_steps() {
    let (val, steps) = evaluate_with_steps("5! + 1", AngleUnit::Rad).expect("factorial steps");
    assert_eq!(val.format_display(), "121");
    assert!(
        steps.iter().any(|s| s == "5! = 120"),
        "expected factorial step, got {steps:?}"
    );

    let (val, steps) =
        evaluate_with_steps("det([[1,2],[3,4]])", AngleUnit::Rad).expect("matrix det steps");
    assert_eq!(val.format_display(), "-2");
    assert!(
        steps
            .iter()
            .any(|s| s.starts_with("det(") && s.ends_with("= -2")),
        "expected det step, got {steps:?}"
    );

    let long_chain = std::iter::repeat_n("1", 40).collect::<Vec<_>>().join("+");
    let (val, steps) = evaluate_with_steps(&long_chain, AngleUnit::Rad).expect("long chain");
    assert_eq!(val.format_display(), "40");
    assert!(
        steps.len() <= MAX_STEPS,
        "expected <= {MAX_STEPS} steps, got {}",
        steps.len()
    );
}
