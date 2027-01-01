use super::error::MathError;
use super::number::Number;

pub const MAX_MATRIX_DIM: usize = 8;
const SINGULAR_EPS: f64 = 1e-12;

#[derive(Clone, Debug, PartialEq)]
pub struct Matrix {
    rows: usize,
    cols: usize,
    data: Vec<Vec<Number>>,
}

impl Matrix {
    pub fn new(rows: Vec<Vec<Number>>) -> Result<Self, MathError> {
        if rows.is_empty() {
            return Err(MathError::MatrixDimensionError(
                "matrix cannot be empty".to_string(),
            ));
        }
        let row_count = rows.len();
        let col_count = rows[0].len();
        if col_count == 0 {
            return Err(MathError::MatrixDimensionError(
                "matrix rows cannot be empty".to_string(),
            ));
        }
        if row_count > MAX_MATRIX_DIM || col_count > MAX_MATRIX_DIM {
            return Err(MathError::MatrixLimitExceeded {
                max: MAX_MATRIX_DIM,
            });
        }
        for row in &rows {
            if row.len() != col_count {
                return Err(MathError::MatrixDimensionError(
                    "matrix rows must have equal length".to_string(),
                ));
            }
        }
        Ok(Self {
            rows: row_count,
            cols: col_count,
            data: rows,
        })
    }

    pub fn rows(&self) -> usize {
        self.rows
    }

    pub fn cols(&self) -> usize {
        self.cols
    }

    pub fn get(&self, row: usize, col: usize) -> Option<&Number> {
        self.data.get(row).and_then(|r| r.get(col))
    }

    pub fn add(&self, rhs: &Self) -> Result<Self, MathError> {
        if self.rows != rhs.rows || self.cols != rhs.cols {
            return Err(MathError::MatrixDimensionError(format!(
                "cannot add {}×{} and {}×{} matrices",
                self.rows, self.cols, rhs.rows, rhs.cols
            )));
        }
        let mut out = Vec::with_capacity(self.rows);
        for r in 0..self.rows {
            let mut row = Vec::with_capacity(self.cols);
            for c in 0..self.cols {
                row.push(self.data[r][c].add(&rhs.data[r][c])?);
            }
            out.push(row);
        }
        Self::new(out)
    }

    pub fn sub(&self, rhs: &Self) -> Result<Self, MathError> {
        if self.rows != rhs.rows || self.cols != rhs.cols {
            return Err(MathError::MatrixDimensionError(format!(
                "cannot subtract {}×{} and {}×{} matrices",
                self.rows, self.cols, rhs.rows, rhs.cols
            )));
        }
        let mut out = Vec::with_capacity(self.rows);
        for r in 0..self.rows {
            let mut row = Vec::with_capacity(self.cols);
            for c in 0..self.cols {
                row.push(self.data[r][c].sub(&rhs.data[r][c])?);
            }
            out.push(row);
        }
        Self::new(out)
    }

    pub fn mul_matrix(&self, rhs: &Self) -> Result<Self, MathError> {
        if self.cols != rhs.rows {
            return Err(MathError::MatrixDimensionError(format!(
                "cannot multiply {}×{} and {}×{} matrices",
                self.rows, self.cols, rhs.rows, rhs.cols
            )));
        }
        let mut out = Vec::with_capacity(self.rows);
        for lhs_row in &self.data {
            let mut row = vec![Number::zero(); rhs.cols];
            for (lhs_val, rhs_row) in lhs_row.iter().zip(&rhs.data) {
                for (acc, rhs_val) in row.iter_mut().zip(rhs_row) {
                    let prod = lhs_val.mul(rhs_val)?;
                    *acc = acc.add(&prod)?;
                }
            }
            out.push(row);
        }
        Self::new(out)
    }

    pub fn mul_scalar(&self, s: &Number) -> Result<Self, MathError> {
        let mut out = Vec::with_capacity(self.rows);
        for row_src in &self.data {
            let mut row = Vec::with_capacity(self.cols);
            for val in row_src {
                row.push(val.mul(s)?);
            }
            out.push(row);
        }
        Self::new(out)
    }

    pub fn div_scalar(&self, s: &Number) -> Result<Self, MathError> {
        if s.is_zero() {
            return Err(MathError::DivisionByZero);
        }
        let mut out = Vec::with_capacity(self.rows);
        for row_src in &self.data {
            let mut row = Vec::with_capacity(self.cols);
            for val in row_src {
                row.push(val.div(s)?);
            }
            out.push(row);
        }
        Self::new(out)
    }

    pub fn neg(&self) -> Self {
        let data = self
            .data
            .iter()
            .map(|row| row.iter().map(Number::neg).collect())
            .collect();
        Self {
            rows: self.rows,
            cols: self.cols,
            data,
        }
    }

    pub fn transpose(&self) -> Self {
        let mut out = Vec::with_capacity(self.cols);
        for c in 0..self.cols {
            let mut row = Vec::with_capacity(self.rows);
            for row_src in &self.data {
                row.push(row_src[c]);
            }
            out.push(row);
        }
        Self {
            rows: self.cols,
            cols: self.rows,
            data: out,
        }
    }

    pub fn trace(&self) -> Result<Number, MathError> {
        self.require_square("trace")?;
        let mut acc = Number::zero();
        for (i, row) in self.data.iter().enumerate() {
            acc = acc.add(&row[i])?;
        }
        Ok(acc)
    }

    pub fn det(&self) -> Result<Number, MathError> {
        self.require_square("determinant")?;
        let n = self.rows;
        let mut a = self.to_f64_grid()?;
        let scale = matrix_scale(&a);
        if scale == 0.0 {
            return Ok(Number::zero());
        }
        let tol = SINGULAR_EPS * scale;
        let mut det = 1.0_f64;

        for col in 0..n {
            let mut pivot_row = col;
            let mut max_abs = a[col][col].abs();
            for (row, row_vals) in a.iter().enumerate().skip(col + 1) {
                let candidate = row_vals[col].abs();
                if candidate > max_abs {
                    max_abs = candidate;
                    pivot_row = row;
                }
            }
            if max_abs <= tol {
                return Ok(Number::zero());
            }
            if pivot_row != col {
                a.swap(col, pivot_row);
                det = -det;
            }
            let pivot = a[col][col];
            det *= pivot;
            for row in (col + 1)..n {
                let factor = a[row][col] / pivot;
                a[row][col] = 0.0;
                for k in (col + 1)..n {
                    a[row][k] -= factor * a[col][k];
                }
            }
        }
        Number::from_f64(det)
    }

    pub fn inv(&self) -> Result<Self, MathError> {
        self.require_square("inverse")?;
        let n = self.rows;
        let left = self.to_f64_grid()?;
        let scale = matrix_scale(&left);
        if scale == 0.0 {
            return Err(MathError::MatrixSingular);
        }
        let tol = SINGULAR_EPS * scale;

        let mut aug = vec![vec![0.0_f64; 2 * n]; n];
        for r in 0..n {
            for c in 0..n {
                aug[r][c] = left[r][c];
            }
            aug[r][n + r] = 1.0;
        }

        for col in 0..n {
            let mut pivot_row = col;
            let mut max_abs = aug[col][col].abs();
            for (row, row_vals) in aug.iter().enumerate().skip(col + 1) {
                let candidate = row_vals[col].abs();
                if candidate > max_abs {
                    max_abs = candidate;
                    pivot_row = row;
                }
            }
            if max_abs <= tol {
                return Err(MathError::MatrixSingular);
            }
            if pivot_row != col {
                aug.swap(col, pivot_row);
            }
            let pivot = aug[col][col];
            for val in &mut aug[col] {
                *val /= pivot;
            }
            for row in 0..n {
                if row == col {
                    continue;
                }
                let factor = aug[row][col];
                if factor != 0.0 {
                    for k in 0..(2 * n) {
                        aug[row][k] -= factor * aug[col][k];
                    }
                }
            }
        }

        let mut out = Vec::with_capacity(n);
        for aug_row in &aug {
            let mut row = Vec::with_capacity(n);
            for &val in &aug_row[n..] {
                row.push(Number::from_f64(val)?);
            }
            out.push(row);
        }
        Self::new(out)
    }

    pub fn format_code_block(&self) -> String {
        let formatted: Vec<Vec<String>> = self
            .data
            .iter()
            .map(|row| row.iter().map(Number::format_human).collect())
            .collect();

        let mut widths = vec![0_usize; self.cols];
        for row in &formatted {
            for (c, cell) in row.iter().enumerate() {
                widths[c] = widths[c].max(cell.chars().count());
            }
        }

        let mut out = String::from("```\n");
        for row in &formatted {
            for (c, cell) in row.iter().enumerate() {
                if c > 0 {
                    out.push_str("  ");
                }
                let pad = widths[c].saturating_sub(cell.chars().count());
                for _ in 0..pad {
                    out.push(' ');
                }
                out.push_str(cell);
            }
            out.push('\n');
        }
        out.push_str("```");
        const MAX_FIELD_LEN: usize = 1024;
        if out.chars().count() > MAX_FIELD_LEN {
            let suffix = "\n...\n```";
            let keep = MAX_FIELD_LEN.saturating_sub(suffix.chars().count());
            let mut trimmed: String = out.chars().take(keep).collect();
            if let Some(pos) = trimmed.rfind('\n') {
                if pos > 4 {
                    trimmed.truncate(pos);
                }
            }
            trimmed.push_str(suffix);
            return trimmed;
        }
        out
    }

    fn require_square(&self, op: &str) -> Result<(), MathError> {
        if self.rows != self.cols {
            return Err(MathError::MatrixDimensionError(format!(
                "{op} requires a square matrix, got {}×{}",
                self.rows, self.cols
            )));
        }
        Ok(())
    }

    fn to_f64_grid(&self) -> Result<Vec<Vec<f64>>, MathError> {
        let mut grid = Vec::with_capacity(self.rows);
        for row in &self.data {
            let mut out_row = Vec::with_capacity(self.cols);
            for cell in row {
                match *cell {
                    Number::Exact(v) => out_row.push(v),
                    Number::Sci { .. } => return Err(MathError::Overflow),
                }
            }
            grid.push(out_row);
        }
        Ok(grid)
    }
}

fn matrix_scale(grid: &[Vec<f64>]) -> f64 {
    let mut max_abs = 0.0_f64;
    for row in grid {
        for &v in row {
            max_abs = max_abs.max(v.abs());
        }
    }
    max_abs
}
