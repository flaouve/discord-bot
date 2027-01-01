use kekse_bot::math::error::MathError;
use kekse_bot::math::matrix::{Matrix, MAX_MATRIX_DIM};
use kekse_bot::math::number::Number;

fn num(v: f64) -> Number {
    Number::from_f64(v).unwrap()
}

fn mat(rows: &[&[f64]]) -> Matrix {
    let data = rows
        .iter()
        .map(|row| row.iter().map(|&v| num(v)).collect())
        .collect();
    Matrix::new(data).unwrap()
}

fn assert_matrix_approx_eq(actual: &Matrix, expected: &Matrix, tol: f64) {
    assert_eq!(actual.rows(), expected.rows(), "row count mismatch");
    assert_eq!(actual.cols(), expected.cols(), "col count mismatch");
    for r in 0..actual.rows() {
        for c in 0..actual.cols() {
            let a = actual.get(r, c).unwrap().to_f64().unwrap();
            let e = expected.get(r, c).unwrap().to_f64().unwrap();
            assert!(
                (a - e).abs() <= tol,
                "mismatch at ({r}, {c}): got {a}, expected {e} (tol {tol})"
            );
        }
    }
}

#[test]
fn constructs_valid_matrix_and_reports_dimensions() {
    let m = mat(&[&[1.0, 2.0, 3.0], &[4.0, 5.0, 6.0]]);
    assert_eq!(m.rows(), 2);
    assert_eq!(m.cols(), 3);
    assert_eq!(m.get(1, 2), Some(&num(6.0)));
    assert_eq!(m.get(2, 0), None);
}

#[test]
fn rejects_empty_ragged_and_oversized_matrices() {
    assert!(matches!(
        Matrix::new(vec![]),
        Err(MathError::MatrixDimensionError(_))
    ));
    assert!(matches!(
        Matrix::new(vec![vec![]]),
        Err(MathError::MatrixDimensionError(_))
    ));
    assert!(matches!(
        Matrix::new(vec![vec![num(1.0), num(2.0)], vec![num(3.0)]]),
        Err(MathError::MatrixDimensionError(_))
    ));

    let too_many_rows = vec![vec![num(1.0)]; MAX_MATRIX_DIM + 1];
    assert_eq!(
        Matrix::new(too_many_rows),
        Err(MathError::MatrixLimitExceeded {
            max: MAX_MATRIX_DIM
        })
    );

    let too_many_cols = vec![vec![num(1.0); MAX_MATRIX_DIM + 1]];
    assert_eq!(
        Matrix::new(too_many_cols),
        Err(MathError::MatrixLimitExceeded {
            max: MAX_MATRIX_DIM
        })
    );

    let max_ok = vec![vec![num(0.0); MAX_MATRIX_DIM]; MAX_MATRIX_DIM];
    let m = Matrix::new(max_ok).unwrap();
    assert_eq!(m.rows(), MAX_MATRIX_DIM);
    assert_eq!(m.cols(), MAX_MATRIX_DIM);
}

#[test]
fn add_sub_and_dimension_mismatch() {
    let a = mat(&[&[1.0, 2.0], &[3.0, 4.0]]);
    let b = mat(&[&[5.0, 6.0], &[7.0, 8.0]]);
    let sum = a.add(&b).unwrap();
    assert_matrix_approx_eq(&sum, &mat(&[&[6.0, 8.0], &[10.0, 12.0]]), 1e-12);

    let diff = a.sub(&b).unwrap();
    assert_matrix_approx_eq(&diff, &mat(&[&[-4.0, -4.0], &[-4.0, -4.0]]), 1e-12);

    let c = mat(&[&[1.0, 2.0, 3.0], &[4.0, 5.0, 6.0]]);
    assert!(matches!(
        a.add(&c),
        Err(MathError::MatrixDimensionError(_))
    ));
    assert!(matches!(
        a.sub(&c),
        Err(MathError::MatrixDimensionError(_))
    ));
}

#[test]
fn mul_matrix_and_dimension_mismatch() {
    let a = mat(&[&[1.0, 2.0, 3.0], &[4.0, 5.0, 6.0]]);
    let b = mat(&[&[7.0, 8.0], &[9.0, 10.0], &[11.0, 12.0]]);
    let prod = a.mul_matrix(&b).unwrap();
    assert_matrix_approx_eq(&prod, &mat(&[&[58.0, 64.0], &[139.0, 154.0]]), 1e-12);

    assert!(matches!(
        a.mul_matrix(&a),
        Err(MathError::MatrixDimensionError(_))
    ));
}

#[test]
fn scalar_ops_and_neg() {
    let a = mat(&[&[2.0, -4.0], &[6.0, 8.0]]);
    assert_matrix_approx_eq(
        &a.mul_scalar(&num(3.0)).unwrap(),
        &mat(&[&[6.0, -12.0], &[18.0, 24.0]]),
        1e-12,
    );
    assert_matrix_approx_eq(
        &a.div_scalar(&num(2.0)).unwrap(),
        &mat(&[&[1.0, -2.0], &[3.0, 4.0]]),
        1e-12,
    );
    assert_eq!(a.div_scalar(&num(0.0)), Err(MathError::DivisionByZero));
    assert_matrix_approx_eq(&a.neg(), &mat(&[&[-2.0, 4.0], &[-6.0, -8.0]]), 1e-12);
}

#[test]
fn transpose_rectangular() {
    let a = mat(&[&[1.0, 2.0, 3.0], &[4.0, 5.0, 6.0]]);
    let t = a.transpose();
    assert_eq!(t.rows(), 3);
    assert_eq!(t.cols(), 2);
    assert_matrix_approx_eq(&t, &mat(&[&[1.0, 4.0], &[2.0, 5.0], &[3.0, 6.0]]), 1e-12);
}

#[test]
fn trace_square_and_non_square() {
    let a = mat(&[&[1.0, 2.0, 3.0], &[4.0, 5.0, 6.0], &[7.0, 8.0, 9.0]]);
    assert_eq!(a.trace().unwrap().to_f64().unwrap(), 15.0);

    let rect = mat(&[&[1.0, 2.0, 3.0], &[4.0, 5.0, 6.0]]);
    assert!(matches!(
        rect.trace(),
        Err(MathError::MatrixDimensionError(_))
    ));
}

#[test]
fn det_1x1_2x2_3x3_singular_and_non_square() {
    assert_eq!(mat(&[&[7.0]]).det().unwrap().to_f64().unwrap(), 7.0);

    let m2 = mat(&[&[3.0, 8.0], &[4.0, 6.0]]);
    assert!((m2.det().unwrap().to_f64().unwrap() - (-14.0)).abs() < 1e-10);

    let m3 = mat(&[&[6.0, 1.0, 1.0], &[4.0, -2.0, 5.0], &[2.0, 8.0, 7.0]]);
    assert!((m3.det().unwrap().to_f64().unwrap() - (-306.0)).abs() < 1e-9);

    let singular = mat(&[&[1.0, 2.0], &[2.0, 4.0]]);
    assert!(singular.det().unwrap().to_f64().unwrap().abs() < 1e-10);

    let rect = mat(&[&[1.0, 2.0, 3.0], &[4.0, 5.0, 6.0]]);
    assert!(matches!(
        rect.det(),
        Err(MathError::MatrixDimensionError(_))
    ));
}

#[test]
fn inv_2x2_3x3_singular_and_overflow() {
    let m2 = mat(&[&[4.0, 7.0], &[2.0, 6.0]]);
    let inv2 = m2.inv().unwrap();
    let id2 = mat(&[&[1.0, 0.0], &[0.0, 1.0]]);
    assert_matrix_approx_eq(&m2.mul_matrix(&inv2).unwrap(), &id2, 1e-10);

    let m3 = mat(&[&[2.0, -1.0, 0.0], &[-1.0, 2.0, -1.0], &[0.0, -1.0, 2.0]]);
    let inv3 = m3.inv().unwrap();
    let id3 = mat(&[&[1.0, 0.0, 0.0], &[0.0, 1.0, 0.0], &[0.0, 0.0, 1.0]]);
    assert_matrix_approx_eq(&m3.mul_matrix(&inv3).unwrap(), &id3, 1e-10);

    let singular = mat(&[&[1.0, 2.0], &[2.0, 4.0]]);
    assert_eq!(singular.inv(), Err(MathError::MatrixSingular));

    let sci = Matrix::new(vec![vec![Number::Sci {
        sign: 1,
        log10: 500.0,
    }]])
    .unwrap();
    assert_eq!(sci.det(), Err(MathError::Overflow));
    assert_eq!(sci.inv(), Err(MathError::Overflow));
}

#[test]
fn format_code_block_aligns_columns() {
    let m = mat(&[&[1.0, 200.0], &[30.0, 4.0]]);
    let formatted = m.format_code_block();
    assert!(formatted.starts_with("```\n"));
    assert!(formatted.ends_with("\n```"));
    let lines: Vec<&str> = formatted.lines().collect();
    assert_eq!(lines.len(), 4);
    assert_eq!(lines[1], " 1  200");
    assert_eq!(lines[2], "30    4");
}
