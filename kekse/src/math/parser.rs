use std::collections::HashMap;
use std::f64::consts::{E, GOLDEN_RATIO as PHI, PI, TAU};

use super::error::MathError;
use super::matrix::{Matrix, MAX_MATRIX_DIM};
use super::number::{AngleUnit, Number};

pub const MAX_INPUT_LEN: usize = 512;
pub const MAX_TOKENS: usize = 256;
pub const MAX_RECURSION_DEPTH: usize = 64;
pub const MAX_STATEMENTS: usize = 16;
pub const MAX_STEPS: usize = 32;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Scalar(Number),
    Matrix(Matrix),
}

impl Value {
    pub fn format_display(&self) -> String {
        match self {
            Value::Scalar(n) => n.format_human(),
            Value::Matrix(m) => m.format_code_block(),
        }
    }
}

#[derive(Clone, Debug)]
enum Token {
    Number(Number),
    Ident(String),
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Caret,
    Bang,
    Eq,
    LParen,
    RParen,
    LBracket,
    RBracket,
    Comma,
    Semicolon,
}

impl Token {
    fn label(&self) -> String {
        match self {
            Token::Number(n) => n.format_human(),
            Token::Ident(s) => s.clone(),
            Token::Plus => "+".to_string(),
            Token::Minus => "-".to_string(),
            Token::Star => "*".to_string(),
            Token::Slash => "/".to_string(),
            Token::Percent => "%".to_string(),
            Token::Caret => "^".to_string(),
            Token::Bang => "!".to_string(),
            Token::Eq => "=".to_string(),
            Token::LParen => "(".to_string(),
            Token::RParen => ")".to_string(),
            Token::LBracket => "[".to_string(),
            Token::RBracket => "]".to_string(),
            Token::Comma => ",".to_string(),
            Token::Semicolon => ";".to_string(),
        }
    }
}

fn is_constant(name: &str) -> bool {
    matches!(name, "pi" | "e" | "tau" | "phi")
}

fn constant_value(name: &str) -> Option<Number> {
    match name {
        "pi" => Some(Number::Exact(PI)),
        "e" => Some(Number::Exact(E)),
        "tau" => Some(Number::Exact(TAU)),
        "phi" => Some(Number::Exact(PHI)),
        _ => None,
    }
}

fn is_builtin_function(name: &str) -> bool {
    matches!(
        name,
        "sin"
            | "cos"
            | "tan"
            | "asin"
            | "acos"
            | "atan"
            | "sinh"
            | "cosh"
            | "tanh"
            | "sqrt"
            | "cbrt"
            | "abs"
            | "floor"
            | "ceil"
            | "round"
            | "ln"
            | "log"
            | "log2"
            | "exp"
            | "min"
            | "max"
            | "pow"
            | "det"
            | "inv"
            | "transpose"
            | "T"
            | "trace"
    )
}

fn tokenize(input: &str) -> Result<Vec<Token>, MathError> {
    if input.chars().count() > MAX_INPUT_LEN {
        return Err(MathError::InputTooLong { max: MAX_INPUT_LEN });
    }

    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    let mut tokens = Vec::new();

    while i < chars.len() {
        let ch = chars[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }

        let tok = if ch.is_ascii_digit()
            || (ch == '.' && i + 1 < chars.len() && chars[i + 1].is_ascii_digit())
        {
            let start = i;
            let mut seen_dot = false;
            while i < chars.len() {
                let c = chars[i];
                if c.is_ascii_digit() {
                    i += 1;
                } else if c == '.' && !seen_dot {
                    seen_dot = true;
                    i += 1;
                } else {
                    break;
                }
            }
            if i < chars.len() && (chars[i] == 'e' || chars[i] == 'E') {
                let exp_start = i;
                i += 1;
                if i < chars.len() && (chars[i] == '+' || chars[i] == '-') {
                    i += 1;
                }
                let digits_start = i;
                while i < chars.len() && chars[i].is_ascii_digit() {
                    i += 1;
                }
                if i == digits_start {
                    let bad: String = chars[exp_start..i].iter().collect();
                    return Err(MathError::SyntaxError(format!(
                        "invalid scientific exponent `{bad}`"
                    )));
                }
            }
            let raw: String = chars[start..i].iter().collect();
            let num = parse_number_literal(&raw)?;
            Token::Number(num)
        } else if ch.is_ascii_alphabetic() || ch == '_' {
            let start = i;
            i += 1;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let ident: String = chars[start..i].iter().collect();
            Token::Ident(ident)
        } else {
            i += 1;
            match ch {
                '+' => Token::Plus,
                '-' => Token::Minus,
                '*' => Token::Star,
                '/' => Token::Slash,
                '%' => Token::Percent,
                '^' => Token::Caret,
                '!' => Token::Bang,
                '=' => Token::Eq,
                '(' => Token::LParen,
                ')' => Token::RParen,
                '[' => Token::LBracket,
                ']' => Token::RBracket,
                ',' => Token::Comma,
                ';' => Token::Semicolon,
                other => return Err(MathError::UnexpectedToken(other.to_string())),
            }
        };

        if tokens.len() >= MAX_TOKENS {
            return Err(MathError::TooManyTokens { max: MAX_TOKENS });
        }
        tokens.push(tok);
    }

    Ok(tokens)
}

fn parse_number_literal(raw: &str) -> Result<Number, MathError> {
    if let Ok(v) = raw.parse::<f64>() {
        if v.is_finite() {
            return Number::from_f64(v);
        }
    }
    // Fallback for huge scientific notation literals (e.g., 1e500)
    if let Some((mant_str, exp_str)) = raw.split_once(['e', 'E']) {
        let mant = mant_str
            .parse::<f64>()
            .map_err(|_| MathError::SyntaxError(format!("invalid number `{raw}`")))?;
        let exp = exp_str
            .parse::<f64>()
            .map_err(|_| MathError::SyntaxError(format!("invalid number `{raw}`")))?;
        if mant == 0.0 {
            return Ok(Number::zero());
        }
        let sign = if mant < 0.0 { -1 } else { 1 };
        return Number::from_sci(sign, mant.abs().log10() + exp);
    }
    Err(MathError::SyntaxError(format!("invalid number `{raw}`")))
}

struct Parser<'a> {
    tokens: &'a [Token],
    pos: usize,
    depth: usize,
    angle: AngleUnit,
    vars: &'a HashMap<String, Value>,
    steps: Option<&'a mut Vec<String>>,
}

impl<'a> Parser<'a> {
    fn new(
        tokens: &'a [Token],
        angle: AngleUnit,
        vars: &'a HashMap<String, Value>,
        steps: Option<&'a mut Vec<String>>,
    ) -> Self {
        Self {
            tokens,
            pos: 0,
            depth: 0,
            angle,
            vars,
            steps,
        }
    }

    fn record_step(&mut self, line: String) {
        if let Some(steps) = self.steps.as_mut() {
            if steps.len() < MAX_STEPS {
                steps.push(line);
            }
        }
    }

    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn next(&mut self) -> Option<&Token> {
        let tok = self.tokens.get(self.pos);
        if tok.is_some() {
            self.pos += 1;
        }
        tok
    }

    fn enter_recursion(&mut self) -> Result<(), MathError> {
        if self.depth >= MAX_RECURSION_DEPTH {
            return Err(MathError::RecursionLimit {
                max: MAX_RECURSION_DEPTH,
            });
        }
        self.depth += 1;
        Ok(())
    }

    fn leave_recursion(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }

    fn parse_expr(&mut self) -> Result<Value, MathError> {
        self.parse_add()
    }

    fn parse_add(&mut self) -> Result<Value, MathError> {
        let mut left = self.parse_mul()?;
        while let Some(op) = self.peek() {
            match op {
                Token::Plus => {
                    self.next();
                    let right = self.parse_mul()?;
                    let res = eval_add(left.clone(), right.clone())?;
                    self.record_step(format!(
                        "{} + {} = {}",
                        format_step_value(&left),
                        format_step_value(&right),
                        format_step_value(&res)
                    ));
                    left = res;
                }
                Token::Minus => {
                    self.next();
                    let right = self.parse_mul()?;
                    let res = eval_sub(left.clone(), right.clone())?;
                    self.record_step(format!(
                        "{} - {} = {}",
                        format_step_value(&left),
                        format_step_value(&right),
                        format_step_value(&res)
                    ));
                    left = res;
                }
                _ => break,
            }
        }
        Ok(left)
    }

    fn parse_mul(&mut self) -> Result<Value, MathError> {
        let mut left = self.parse_unary()?;
        while let Some(op) = self.peek() {
            match op {
                Token::Star => {
                    self.next();
                    let right = self.parse_unary()?;
                    let res = eval_mul(left.clone(), right.clone())?;
                    self.record_step(format!(
                        "{} * {} = {}",
                        format_step_value(&left),
                        format_step_value(&right),
                        format_step_value(&res)
                    ));
                    left = res;
                }
                Token::Slash => {
                    self.next();
                    let right = self.parse_unary()?;
                    let res = eval_div(left.clone(), right.clone())?;
                    self.record_step(format!(
                        "{} / {} = {}",
                        format_step_value(&left),
                        format_step_value(&right),
                        format_step_value(&res)
                    ));
                    left = res;
                }
                Token::Percent => {
                    self.next();
                    let right = self.parse_unary()?;
                    let res = eval_rem(left.clone(), right.clone())?;
                    self.record_step(format!(
                        "{} % {} = {}",
                        format_step_value(&left),
                        format_step_value(&right),
                        format_step_value(&res)
                    ));
                    left = res;
                }
                _ => break,
            }
        }
        Ok(left)
    }

    fn parse_unary(&mut self) -> Result<Value, MathError> {
        match self.peek() {
            Some(Token::Plus) => {
                self.next();
                self.enter_recursion()?;
                let res = self.parse_unary();
                self.leave_recursion();
                res
            }
            Some(Token::Minus) => {
                self.next();
                self.enter_recursion()?;
                let res = self.parse_unary();
                self.leave_recursion();
                match res? {
                    Value::Scalar(n) => Ok(Value::Scalar(n.neg())),
                    Value::Matrix(m) => Ok(Value::Matrix(m.neg())),
                }
            }
            _ => self.parse_pow(),
        }
    }

    fn parse_pow(&mut self) -> Result<Value, MathError> {
        let base = self.parse_postfix()?;
        if matches!(self.peek(), Some(Token::Caret)) {
            self.next();
            self.enter_recursion()?;
            let exp_res = self.parse_unary();
            self.leave_recursion();
            let exp = exp_res?;
            match (base, exp) {
                (Value::Scalar(b), Value::Scalar(e)) => {
                    let res = Value::Scalar(b.pow(&e)?);
                    self.record_step(format!(
                        "{} ^ {} = {}",
                        b.format_human(),
                        e.format_human(),
                        format_step_value(&res)
                    ));
                    Ok(res)
                }
                _ => Err(MathError::TypeError(
                    "exponentiation requires scalar operands".to_string(),
                )),
            }
        } else {
            Ok(base)
        }
    }

    fn parse_postfix(&mut self) -> Result<Value, MathError> {
        let mut val = self.parse_primary()?;
        while matches!(self.peek(), Some(Token::Bang)) {
            self.next();
            val = match val {
                Value::Scalar(n) => {
                    let res = Value::Scalar(n.factorial()?);
                    self.record_step(format!(
                        "{}! = {}",
                        n.format_human(),
                        format_step_value(&res)
                    ));
                    res
                }
                Value::Matrix(_) => {
                    return Err(MathError::TypeError(
                        "factorial cannot be applied to a matrix".to_string(),
                    ));
                }
            };
        }
        Ok(val)
    }

    fn parse_primary(&mut self) -> Result<Value, MathError> {
        match self.peek().cloned() {
            Some(Token::Number(n)) => {
                self.next();
                Ok(Value::Scalar(n))
            }
            Some(Token::LParen) => {
                self.next();
                self.enter_recursion()?;
                let val_res = self.parse_expr();
                self.leave_recursion();
                let val = val_res?;
                match self.next() {
                    Some(Token::RParen) => Ok(val),
                    Some(other) => Err(MathError::UnexpectedToken(other.label())),
                    None => Err(MathError::SyntaxError("expected `)`".to_string())),
                }
            }
            Some(Token::LBracket) => {
                self.next();
                self.enter_recursion()?;
                let mat_res = self.parse_matrix();
                self.leave_recursion();
                Ok(Value::Matrix(mat_res?))
            }
            Some(Token::Ident(name)) => {
                self.next();
                if matches!(self.peek(), Some(Token::LParen)) {
                    self.next();
                    self.enter_recursion()?;
                    let args_res = self.parse_args();
                    self.leave_recursion();
                    let args = args_res?;
                    let arg_display = if self.steps.is_some() {
                        let deg_trig = self.angle == AngleUnit::Deg
                            && matches!(name.as_str(), "sin" | "cos" | "tan")
                            && args.len() == 1;
                        Some(
                            args.iter()
                                .map(|a| {
                                    if deg_trig {
                                        format!("{}°", format_step_value(a))
                                    } else {
                                        format_step_value(a)
                                    }
                                })
                                .collect::<Vec<_>>()
                                .join(", "),
                        )
                    } else {
                        None
                    };
                    let res = call_function(&name, args, self.angle)?;
                    if let Some(formatted_args) = arg_display {
                        self.record_step(format!(
                            "{name}({formatted_args}) = {}",
                            format_step_value(&res)
                        ));
                    }
                    Ok(res)
                } else if is_builtin_function(&name) {
                    Err(MathError::SyntaxError(format!(
                        "function `{name}` requires parentheses"
                    )))
                } else if let Some(val) = self.vars.get(&name) {
                    Ok(val.clone())
                } else if let Some(c) = constant_value(&name) {
                    Ok(Value::Scalar(c))
                } else {
                    Err(MathError::UnknownIdentifier(name))
                }
            }
            Some(other) => Err(MathError::UnexpectedToken(other.label())),
            None => Err(MathError::SyntaxError(
                "unexpected end of expression".to_string(),
            )),
        }
    }

    fn parse_args(&mut self) -> Result<Vec<Value>, MathError> {
        let mut args = Vec::new();
        if matches!(self.peek(), Some(Token::RParen)) {
            self.next();
            return Ok(args);
        }
        loop {
            args.push(self.parse_expr()?);
            match self.next() {
                Some(Token::Comma) => continue,
                Some(Token::RParen) => return Ok(args),
                Some(other) => return Err(MathError::UnexpectedToken(other.label())),
                None => return Err(MathError::SyntaxError("expected `)`".to_string())),
            }
        }
    }

    fn parse_matrix(&mut self) -> Result<Matrix, MathError> {
        let mut rows = Vec::new();
        loop {
            match self.next() {
                Some(Token::LBracket) => {
                    if rows.len() >= MAX_MATRIX_DIM {
                        return Err(MathError::MatrixLimitExceeded {
                            max: MAX_MATRIX_DIM,
                        });
                    }
                    let mut row = Vec::new();
                    loop {
                        if row.len() >= MAX_MATRIX_DIM {
                            return Err(MathError::MatrixLimitExceeded {
                                max: MAX_MATRIX_DIM,
                            });
                        }
                        match self.parse_expr()? {
                            Value::Scalar(n) => row.push(n),
                            Value::Matrix(_) => {
                                return Err(MathError::TypeError(
                                    "matrix elements must be scalars".to_string(),
                                ));
                            }
                        }
                        match self.next() {
                            Some(Token::Comma) => continue,
                            Some(Token::RBracket) => break,
                            Some(other) => return Err(MathError::UnexpectedToken(other.label())),
                            None => return Err(MathError::SyntaxError("expected `]`".to_string())),
                        }
                    }
                    rows.push(row);
                }
                Some(other) => return Err(MathError::UnexpectedToken(other.label())),
                None => {
                    return Err(MathError::SyntaxError(
                        "expected matrix row `[...]`".to_string(),
                    ))
                }
            }
            match self.next() {
                Some(Token::Comma) => continue,
                Some(Token::RBracket) => break,
                Some(other) => return Err(MathError::UnexpectedToken(other.label())),
                None => return Err(MathError::SyntaxError("expected `]`".to_string())),
            }
        }
        Matrix::new(rows)
    }
}

fn eval_add(left: Value, right: Value) -> Result<Value, MathError> {
    match (left, right) {
        (Value::Scalar(a), Value::Scalar(b)) => Ok(Value::Scalar(a.add(&b)?)),
        (Value::Matrix(a), Value::Matrix(b)) => Ok(Value::Matrix(a.add(&b)?)),
        _ => Err(MathError::TypeError(
            "cannot add a scalar and a matrix".to_string(),
        )),
    }
}

fn eval_sub(left: Value, right: Value) -> Result<Value, MathError> {
    match (left, right) {
        (Value::Scalar(a), Value::Scalar(b)) => Ok(Value::Scalar(a.sub(&b)?)),
        (Value::Matrix(a), Value::Matrix(b)) => Ok(Value::Matrix(a.sub(&b)?)),
        _ => Err(MathError::TypeError(
            "cannot subtract a scalar and a matrix".to_string(),
        )),
    }
}

fn eval_mul(left: Value, right: Value) -> Result<Value, MathError> {
    match (left, right) {
        (Value::Scalar(a), Value::Scalar(b)) => Ok(Value::Scalar(a.mul(&b)?)),
        (Value::Matrix(a), Value::Matrix(b)) => Ok(Value::Matrix(a.mul_matrix(&b)?)),
        (Value::Scalar(s), Value::Matrix(m)) | (Value::Matrix(m), Value::Scalar(s)) => {
            Ok(Value::Matrix(m.mul_scalar(&s)?))
        }
    }
}

fn eval_div(left: Value, right: Value) -> Result<Value, MathError> {
    match (left, right) {
        (Value::Scalar(a), Value::Scalar(b)) => Ok(Value::Scalar(a.div(&b)?)),
        (Value::Matrix(m), Value::Scalar(s)) => Ok(Value::Matrix(m.div_scalar(&s)?)),
        _ => Err(MathError::TypeError(
            "cannot divide by a matrix".to_string(),
        )),
    }
}

fn eval_rem(left: Value, right: Value) -> Result<Value, MathError> {
    match (left, right) {
        (Value::Scalar(a), Value::Scalar(b)) => Ok(Value::Scalar(a.rem(&b)?)),
        _ => Err(MathError::TypeError(
            "modulo requires scalar operands".to_string(),
        )),
    }
}

fn require_scalar_arg(name: &str, args: Vec<Value>) -> Result<Number, MathError> {
    if args.len() != 1 {
        return Err(MathError::WrongArity {
            name: name.to_string(),
            expected: "1".to_string(),
            got: args.len(),
        });
    }
    match args.into_iter().next() {
        Some(Value::Scalar(n)) => Ok(n),
        _ => Err(MathError::TypeError(format!(
            "function `{name}` expects a scalar argument"
        ))),
    }
}

fn require_matrix_arg(name: &str, args: Vec<Value>) -> Result<Matrix, MathError> {
    if args.len() != 1 {
        return Err(MathError::WrongArity {
            name: name.to_string(),
            expected: "1".to_string(),
            got: args.len(),
        });
    }
    match args.into_iter().next() {
        Some(Value::Matrix(m)) => Ok(m),
        _ => Err(MathError::TypeError(format!(
            "function `{name}` expects a matrix argument"
        ))),
    }
}

fn require_scalar_variadic(name: &str, args: Vec<Value>) -> Result<Vec<Number>, MathError> {
    if args.is_empty() {
        return Err(MathError::WrongArity {
            name: name.to_string(),
            expected: "at least 1".to_string(),
            got: 0,
        });
    }
    let mut nums = Vec::with_capacity(args.len());
    for arg in args {
        match arg {
            Value::Scalar(n) => nums.push(n),
            Value::Matrix(_) => {
                return Err(MathError::TypeError(format!(
                    "function `{name}` expects scalar arguments"
                )));
            }
        }
    }
    Ok(nums)
}

fn call_function(name: &str, args: Vec<Value>, angle: AngleUnit) -> Result<Value, MathError> {
    match name {
        "sin" => Ok(Value::Scalar(require_scalar_arg(name, args)?.sin(angle)?)),
        "cos" => Ok(Value::Scalar(require_scalar_arg(name, args)?.cos(angle)?)),
        "tan" => Ok(Value::Scalar(require_scalar_arg(name, args)?.tan(angle)?)),
        "asin" => Ok(Value::Scalar(require_scalar_arg(name, args)?.asin(angle)?)),
        "acos" => Ok(Value::Scalar(require_scalar_arg(name, args)?.acos(angle)?)),
        "atan" => Ok(Value::Scalar(require_scalar_arg(name, args)?.atan(angle)?)),
        "sinh" => Ok(Value::Scalar(require_scalar_arg(name, args)?.sinh()?)),
        "cosh" => Ok(Value::Scalar(require_scalar_arg(name, args)?.cosh()?)),
        "tanh" => Ok(Value::Scalar(require_scalar_arg(name, args)?.tanh()?)),
        "sqrt" => Ok(Value::Scalar(require_scalar_arg(name, args)?.sqrt()?)),
        "cbrt" => Ok(Value::Scalar(require_scalar_arg(name, args)?.cbrt()?)),
        "abs" => Ok(Value::Scalar(require_scalar_arg(name, args)?.abs())),
        "floor" => Ok(Value::Scalar(require_scalar_arg(name, args)?.floor()?)),
        "ceil" => Ok(Value::Scalar(require_scalar_arg(name, args)?.ceil()?)),
        "round" => Ok(Value::Scalar(require_scalar_arg(name, args)?.round()?)),
        "ln" => Ok(Value::Scalar(require_scalar_arg(name, args)?.ln()?)),
        "log" => Ok(Value::Scalar(require_scalar_arg(name, args)?.log10()?)),
        "log2" => Ok(Value::Scalar(require_scalar_arg(name, args)?.log2()?)),
        "exp" => Ok(Value::Scalar(require_scalar_arg(name, args)?.exp()?)),
        "pow" => {
            if args.len() != 2 {
                return Err(MathError::WrongArity {
                    name: name.to_string(),
                    expected: "2".to_string(),
                    got: args.len(),
                });
            }
            let mut it = args.into_iter();
            match (it.next(), it.next()) {
                (Some(Value::Scalar(a)), Some(Value::Scalar(b))) => Ok(Value::Scalar(a.pow(&b)?)),
                _ => Err(MathError::TypeError(
                    "function `pow` expects two scalar arguments".to_string(),
                )),
            }
        }
        "min" => {
            let nums = require_scalar_variadic(name, args)?;
            let mut best = nums[0];
            for n in &nums[1..] {
                if compare_numbers(n, &best)? == std::cmp::Ordering::Less {
                    best = *n;
                }
            }
            Ok(Value::Scalar(best))
        }
        "max" => {
            let nums = require_scalar_variadic(name, args)?;
            let mut best = nums[0];
            for n in &nums[1..] {
                if compare_numbers(n, &best)? == std::cmp::Ordering::Greater {
                    best = *n;
                }
            }
            Ok(Value::Scalar(best))
        }
        "det" => Ok(Value::Scalar(require_matrix_arg(name, args)?.det()?)),
        "inv" => Ok(Value::Matrix(require_matrix_arg(name, args)?.inv()?)),
        "transpose" | "T" => Ok(Value::Matrix(require_matrix_arg(name, args)?.transpose())),
        "trace" => Ok(Value::Scalar(require_matrix_arg(name, args)?.trace()?)),
        _ => Err(MathError::UnknownIdentifier(name.to_string())),
    }
}

fn compare_numbers(a: &Number, b: &Number) -> Result<std::cmp::Ordering, MathError> {
    let diff = a.sub(b)?;
    if diff.is_zero() {
        return Ok(std::cmp::Ordering::Equal);
    }
    let neg = match diff {
        Number::Exact(v) => v < 0.0,
        Number::Sci { sign, .. } => sign < 0,
    };
    Ok(if neg {
        std::cmp::Ordering::Less
    } else {
        std::cmp::Ordering::Greater
    })
}

fn format_step_value(val: &Value) -> String {
    match val {
        Value::Scalar(n) => n.format_human(),
        Value::Matrix(m) => {
            let mut rows = Vec::with_capacity(m.rows());
            for r in 0..m.rows() {
                let mut cells = Vec::with_capacity(m.cols());
                for c in 0..m.cols() {
                    if let Some(cell) = m.get(r, c) {
                        cells.push(cell.format_human());
                    }
                }
                rows.push(format!("[{}]", cells.join(", ")));
            }
            format!("[{}]", rows.join(", "))
        }
    }
}

pub fn evaluate(input: &str, angle: AngleUnit) -> Result<Value, MathError> {
    evaluate_inner(input, angle, None, None)
}

pub fn evaluate_with_vars(
    input: &str,
    angle: AngleUnit,
    initial_vars: &HashMap<String, Value>,
) -> Result<Value, MathError> {
    evaluate_inner(input, angle, None, Some(initial_vars))
}

pub fn evaluate_with_steps(
    input: &str,
    angle: AngleUnit,
) -> Result<(Value, Vec<String>), MathError> {
    let mut steps = Vec::new();
    let value = evaluate_inner(input, angle, Some(&mut steps), None)?;
    Ok((value, steps))
}

fn evaluate_inner(
    input: &str,
    angle: AngleUnit,
    mut steps: Option<&mut Vec<String>>,
    initial_vars: Option<&HashMap<String, Value>>,
) -> Result<Value, MathError> {
    let tokens = tokenize(input)?;
    if tokens.is_empty() {
        return Err(MathError::SyntaxError("empty expression".to_string()));
    }

    let mut stmts: Vec<&[Token]> = Vec::new();
    let mut start = 0;
    for (idx, tok) in tokens.iter().enumerate() {
        if matches!(tok, Token::Semicolon) {
            if idx == start {
                // Skip a single trailing semicolon, reject empty intermediate statements.
                if idx + 1 < tokens.len() {
                    return Err(MathError::SyntaxError("empty statement".to_string()));
                }
            } else {
                stmts.push(&tokens[start..idx]);
            }
            start = idx + 1;
        }
    }
    if start < tokens.len() {
        stmts.push(&tokens[start..]);
    }

    if stmts.is_empty() {
        return Err(MathError::SyntaxError("empty expression".to_string()));
    }
    if stmts.len() > MAX_STATEMENTS {
        return Err(MathError::TooManyStatements {
            max: MAX_STATEMENTS,
        });
    }

    let mut vars = initial_vars.cloned().unwrap_or_default();
    let mut last_value = None;

    for stmt in stmts {
        let (assign_name, expr_tokens) = if let [Token::Ident(name), Token::Eq, rest @ ..] = stmt {
            if is_constant(name) {
                return Err(MathError::ConstantReassignment(name.clone()));
            }
            if is_builtin_function(name) {
                return Err(MathError::SyntaxError(format!(
                    "cannot reassign built-in function `{name}`"
                )));
            }
            (Some(name.clone()), rest)
        } else {
            (None, stmt)
        };

        if expr_tokens.is_empty() {
            return Err(MathError::SyntaxError(
                "expected expression after `=`".to_string(),
            ));
        }

        let mut parser = Parser::new(expr_tokens, angle, &vars, steps.as_deref_mut());
        let value = parser.parse_expr()?;
        if let Some(extra) = parser.peek() {
            return Err(MathError::UnexpectedToken(extra.label()));
        }

        if let Some(name) = assign_name {
            if let Some(s) = steps.as_mut() {
                if s.len() < MAX_STEPS {
                    s.push(format!("{name} = {}", format_step_value(&value)));
                }
            }
            vars.insert(name, value.clone());
        }
        last_value = Some(value);
    }

    last_value.ok_or_else(|| MathError::SyntaxError("empty expression".to_string()))
}
