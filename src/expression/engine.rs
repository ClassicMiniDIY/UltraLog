//! Self-contained mathematical expression compiler and evaluator for computed
//! channel formulas.
//!
//! This replaces the unmaintained `meval` crate (last release 2017, depends on
//! `nom` 1.2.4 which will be rejected by a future version of Rust) while
//! preserving meval's exact grammar and semantics:
//!
//! - Operators: `+ - * / % ^` with meval's precedence table
//!   (`+ -` = 1 left, `* / %` = 2 left, unary `+ -` = 3, `^` = 4 **right**)
//!   so `-2^2 == -4` and `2^3^2 == 512`, matching standard math convention.
//! - Numbers: `2`, `2.`, `2.5`, `0.125e9`, `20.5E-3` (no leading-dot floats).
//! - Identifiers: start with a letter or `_`, continue with letters, digits
//!   or `_`. Unicode letters are accepted (a superset of meval, which was
//!   ASCII-only) so sanitized international channel names work.
//! - Functions: meval's built-in set, plus `log2`, `log10`, `trunc`, `fract`
//!   and 2-arg `pow` (all names were already reserved in formulas). `min` and
//!   `max` are variadic with at least one argument. `log` is intentionally
//!   not defined (it was not defined in meval either, and its base would be
//!   ambiguous); the error suggests `ln`/`log10`.
//! - Constants: `pi` and `e` (meval), plus `tau` and `phi` (already reserved).
//!
//! - Conditionals (3.6.0, an extension of the meval grammar): comparisons
//!   `< <= > >= == !=`, logic `&& ||`, unary `!` and `if(cond, a, b)`. True is
//!   1.0 and false 0.0. A value is true when it is non-zero and not NaN, and
//!   `!NaN` is 0 too: a missing reading passes neither `x` nor `!x`. Every comparison with NaN is false, and `!=` is `!(a == b)`,
//!   so `NaN != x` is true. `if` evaluates both branches (nothing has side
//!   effects). Comparisons do not chain: `a < b < c` is a parse error.
//!   Precedence, lowest first: `||`, `&&`, comparisons, `+ -`, `* / %`,
//!   unary `- + !`, `^`. No formula that parsed before this change parses
//!   differently, because none of the new tokens parsed before.
//!
//! - Window and power functions (4.0.0): `smooth(x, s)`, `rate(x, s)`,
//!   `accel_hp(speed, mass_kg, s)`, `aero_hp(speed, cd, area_m2)`,
//!   `roll_hp(speed, mass_kg, crr)` and `lb(x)` (pounds to kg). The first three
//!   need neighbouring records, so `parse_with` lifts each call out of the RPN
//!   as a [`SeriesCall`]: the caller evaluates its argument over the whole log,
//!   runs the window over that column, and feeds the result back per record.
//!   The power functions read a speed that is a plain channel (or `smooth` of
//!   one) in that channel's own unit, through the `speed_unit` callback; any
//!   other expression is km/h.
//!
//! Formulas are compiled once to an RPN instruction list with variables
//! resolved to slots, then evaluated per record against a value slice with a
//! reusable stack — no per-record parsing, hashing or allocation.

/// Binary operators, with meval's precedence and associativity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Pow,
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
    And,
    Or,
}

/// Truth of a value: non-zero and not NaN.
fn truth(v: f64) -> bool {
    v != 0.0 && !v.is_nan()
}

fn bool_value(b: bool) -> f64 {
    if b { 1.0 } else { 0.0 }
}

impl BinOp {
    fn prec(self) -> u32 {
        match self {
            BinOp::Or => 1,
            BinOp::And => 2,
            BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge | BinOp::Eq | BinOp::Ne => 3,
            BinOp::Add | BinOp::Sub => 4,
            BinOp::Mul | BinOp::Div | BinOp::Rem => 5,
            BinOp::Pow => 7,
        }
    }

    fn is_comparison(self) -> bool {
        self.prec() == 3
    }

    fn right_assoc(self) -> bool {
        matches!(self, BinOp::Pow)
    }

    fn apply(self, a: f64, b: f64) -> f64 {
        match self {
            BinOp::Add => a + b,
            BinOp::Sub => a - b,
            BinOp::Mul => a * b,
            BinOp::Div => a / b,
            BinOp::Rem => a % b,
            BinOp::Pow => a.powf(b),
            BinOp::Lt => bool_value(a < b),
            BinOp::Le => bool_value(a <= b),
            BinOp::Gt => bool_value(a > b),
            BinOp::Ge => bool_value(a >= b),
            BinOp::Eq => bool_value(a == b),
            BinOp::Ne => bool_value(a != b),
            BinOp::And => bool_value(truth(a) && truth(b)),
            BinOp::Or => bool_value(truth(a) || truth(b)),
        }
    }
}

/// Unary operator precedence: binds tighter than `* /` but looser than `^`,
/// exactly like meval (so `-2^2` is `-(2^2)`). `!` shares it.
const UNARY_PREC: u32 = 6;

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Number(f64),
    Var(String),
    /// Function name; the argument count is filled in during RPN conversion.
    Func(String, usize),
    UnaryPlus,
    UnaryMinus,
    UnaryNot,
    Binary(BinOp),
    LParen,
    RParen,
    Comma,
}

/// A compiled instruction operating on the evaluation stack.
#[derive(Debug, Clone)]
enum Instr {
    Const(f64),
    /// Push the value of variable slot `n`.
    Var(usize),
    Bin(BinOp),
    Neg,
    Not,
    /// Pop `c, a, b`; push `a` when `c` is true, else `b`.
    If,
    Func1(fn(f64) -> f64),
    Func2(fn(f64, f64) -> f64),
    /// Fold the top `n` stack values with `f64::min`.
    MinN(usize),
    /// Fold the top `n` stack values with `f64::max`.
    MaxN(usize),
    /// Push this record's result of series call `n`.
    Series(usize),
}

/// What a series call computes from its argument's column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeriesFunc {
    Smooth,
    Rate,
}

/// A function that needs neighbouring records, lifted out of the per-record instructions. Its
/// argument may use the results of calls with a lower index (a nested call), never a higher one.
#[derive(Debug, Clone)]
pub struct SeriesCall {
    pub func: SeriesFunc,
    /// Window length in seconds, positive and finite.
    pub seconds: f64,
    arg: Vec<Instr>,
}

/// Most series calls in one formula; each holds one column while the formula runs.
const MAX_SERIES_CALLS: usize = 32;

/// Watts in one mechanical horsepower.
const WATTS_PER_HP: f64 = 745.7;
/// Air density in kg/m³ at 15 °C, sea level.
const AIR_DENSITY: f64 = 1.225;
const GRAVITY: f64 = 9.80665;
const KG_PER_LB: f64 = 0.453_592_37;
/// m/s in one km/h.
pub const KMH: f64 = 1.0 / 3.6;

/// A formula compiled to RPN with variables resolved to slot indices.
#[derive(Debug, Clone)]
pub struct CompiledExpr {
    instrs: Vec<Instr>,
    var_names: Vec<String>,
    max_stack: usize,
    series: Vec<SeriesCall>,
}

fn is_ident_start(c: char) -> bool {
    c.is_alphabetic() || c == '_'
}

fn is_ident_continue(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Length in bytes of the identifier at the start of `s`.
fn ident_len(s: &str) -> usize {
    let mut chars = s.char_indices();
    match chars.next() {
        Some((_, c)) if is_ident_start(c) => {}
        _ => return 0,
    }
    for (i, c) in chars {
        if !is_ident_continue(c) {
            return i;
        }
    }
    s.len()
}

/// Parse a number literal at the start of `s`, returning (value, length).
///
/// Grammar (same as meval): `digit+ ('.' digit*)? ([eE] [+-]? digit+)?`.
/// A trailing `e`/`E` without a valid exponent makes the whole literal
/// invalid (meval behaves the same way).
fn number_len(s: &str) -> Result<usize, String> {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    debug_assert!(i > 0, "number_len called on non-digit start");
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
    }
    if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
        let mut j = i + 1;
        if j < bytes.len() && (bytes[j] == b'+' || bytes[j] == b'-') {
            j += 1;
        }
        let exp_digits_start = j;
        while j < bytes.len() && bytes[j].is_ascii_digit() {
            j += 1;
        }
        if j == exp_digits_start {
            return Err(format!(
                "invalid number literal '{}'",
                &s[..(j).min(s.len())]
            ));
        }
        i = j;
    }
    Ok(i)
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum TokState {
    /// Expecting an operand: number, var, function, unary op or '('.
    LExpr,
    /// Expecting an operator: binary op, ')' or ','.
    AfterRExpr,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum ParenKind {
    Subexpr,
    Func,
}

/// Tokenize a formula using the same state machine as meval's tokenizer.
fn tokenize(input: &str) -> Result<Vec<Token>, String> {
    let mut state = TokState::LExpr;
    let mut paren_stack: Vec<ParenKind> = Vec::new();
    let mut tokens = Vec::new();

    let mut rest = input.trim_start();
    while !rest.is_empty() {
        let c = rest.chars().next().unwrap();
        let (token, len) = match state {
            TokState::LExpr => {
                if c.is_ascii_digit() {
                    let len = number_len(rest)?;
                    let value: f64 = rest[..len]
                        .parse()
                        .map_err(|_| format!("invalid number literal '{}'", &rest[..len]))?;
                    (Token::Number(value), len)
                } else if is_ident_start(c) {
                    let len = ident_len(rest);
                    let name = &rest[..len];
                    // A '(' after optional whitespace makes this a function call.
                    let after = rest[len..].trim_start();
                    if let Some(stripped) = after.strip_prefix('(') {
                        let consumed = rest.len() - stripped.len();
                        (Token::Func(name.to_string(), 0), consumed)
                    } else {
                        (Token::Var(name.to_string()), len)
                    }
                } else {
                    match c {
                        '+' => (Token::UnaryPlus, 1),
                        '-' => (Token::UnaryMinus, 1),
                        '!' if !rest.starts_with("!=") => (Token::UnaryNot, 1),
                        '(' => (Token::LParen, 1),
                        _ => return Err(format!("unexpected character '{c}'")),
                    }
                }
            }
            TokState::AfterRExpr => match c {
                '+' => (Token::Binary(BinOp::Add), 1),
                '-' => (Token::Binary(BinOp::Sub), 1),
                '*' => (Token::Binary(BinOp::Mul), 1),
                '/' => (Token::Binary(BinOp::Div), 1),
                '%' => (Token::Binary(BinOp::Rem), 1),
                '^' => (Token::Binary(BinOp::Pow), 1),
                '<' if rest.starts_with("<=") => (Token::Binary(BinOp::Le), 2),
                '<' => (Token::Binary(BinOp::Lt), 1),
                '>' if rest.starts_with(">=") => (Token::Binary(BinOp::Ge), 2),
                '>' => (Token::Binary(BinOp::Gt), 1),
                '=' if rest.starts_with("==") => (Token::Binary(BinOp::Eq), 2),
                '!' if rest.starts_with("!=") => (Token::Binary(BinOp::Ne), 2),
                '&' if rest.starts_with("&&") => (Token::Binary(BinOp::And), 2),
                '|' if rest.starts_with("||") => (Token::Binary(BinOp::Or), 2),
                '=' => return Err("unexpected '=' (use '==' to compare)".to_string()),
                '&' | '|' => return Err(format!("unexpected '{c}' (use '{c}{c}')")),
                ')' if !paren_stack.is_empty() => (Token::RParen, 1),
                ',' if paren_stack.last() == Some(&ParenKind::Func) => (Token::Comma, 1),
                _ => return Err(format!("unexpected character '{c}'")),
            },
        };

        match token {
            Token::LParen => paren_stack.push(ParenKind::Subexpr),
            Token::Func(..) => paren_stack.push(ParenKind::Func),
            Token::RParen => {
                paren_stack.pop();
                state = TokState::AfterRExpr;
            }
            Token::Var(_) | Token::Number(_) => state = TokState::AfterRExpr,
            Token::Binary(_) | Token::Comma => state = TokState::LExpr,
            Token::UnaryPlus | Token::UnaryMinus | Token::UnaryNot => {}
        }

        tokens.push(token);
        rest = rest[len..].trim_start();
    }

    if state == TokState::LExpr {
        return Err("missing operand".to_string());
    }
    if !paren_stack.is_empty() {
        return Err("missing closing parenthesis".to_string());
    }
    Ok(tokens)
}

/// Convert infix tokens to RPN using meval's shunting-yard rules.
fn to_rpn(tokens: Vec<Token>) -> Result<Vec<Token>, String> {
    let mut output: Vec<Token> = Vec::with_capacity(tokens.len());
    let mut stack: Vec<Token> = Vec::new();

    // Precedence of a stacked operator token (operands never end up here).
    fn stack_prec(token: &Token) -> Option<u32> {
        match token {
            Token::Binary(op) => Some(op.prec()),
            Token::UnaryPlus | Token::UnaryMinus | Token::UnaryNot => Some(UNARY_PREC),
            _ => None,
        }
    }

    for token in tokens {
        match token {
            Token::Number(_) | Token::Var(_) => output.push(token),
            Token::UnaryPlus | Token::UnaryMinus | Token::UnaryNot => stack.push(token),
            Token::Binary(op) => {
                while let Some(top) = stack.last() {
                    let Some(top_prec) = stack_prec(top) else {
                        break;
                    };
                    // Comparisons do not chain: `a < b < c` would compare a 0/1 with c.
                    if op.is_comparison() && matches!(top, Token::Binary(t) if t.is_comparison()) {
                        return Err(
                            "comparisons cannot be chained (use '&&': a < b && b < c)".to_string()
                        );
                    }
                    let pops = if op.right_assoc() {
                        op.prec() < top_prec
                    } else {
                        op.prec() <= top_prec
                    };
                    if pops {
                        output.push(stack.pop().unwrap());
                    } else {
                        break;
                    }
                }
                stack.push(token);
            }
            Token::LParen | Token::Func(..) => stack.push(token),
            Token::RParen => {
                let mut found = false;
                while let Some(top) = stack.pop() {
                    match top {
                        Token::LParen => {
                            found = true;
                            break;
                        }
                        Token::Func(name, nargs) => {
                            found = true;
                            output.push(Token::Func(name, nargs + 1));
                            break;
                        }
                        other => output.push(other),
                    }
                }
                if !found {
                    return Err("mismatched closing parenthesis".to_string());
                }
            }
            Token::Comma => {
                let mut found = false;
                while let Some(top) = stack.pop() {
                    match top {
                        Token::LParen => return Err("unexpected comma".to_string()),
                        Token::Func(name, nargs) => {
                            found = true;
                            stack.push(Token::Func(name, nargs + 1));
                            break;
                        }
                        other => output.push(other),
                    }
                }
                if !found {
                    return Err("unexpected comma".to_string());
                }
            }
        }
    }

    while let Some(top) = stack.pop() {
        match top {
            Token::Binary(_) | Token::UnaryPlus | Token::UnaryMinus | Token::UnaryNot => {
                output.push(top)
            }
            _ => return Err("missing closing parenthesis".to_string()),
        }
    }

    Ok(output)
}

fn func1(name: &str) -> Option<fn(f64) -> f64> {
    Some(match name {
        "sqrt" => f64::sqrt,
        "exp" => f64::exp,
        "ln" => f64::ln,
        "log2" => f64::log2,
        "log10" => f64::log10,
        "abs" => f64::abs,
        "sin" => f64::sin,
        "cos" => f64::cos,
        "tan" => f64::tan,
        "asin" => f64::asin,
        "acos" => f64::acos,
        "atan" => f64::atan,
        "sinh" => f64::sinh,
        "cosh" => f64::cosh,
        "tanh" => f64::tanh,
        "asinh" => f64::asinh,
        "acosh" => f64::acosh,
        "atanh" => f64::atanh,
        "floor" => f64::floor,
        "ceil" => f64::ceil,
        "round" => f64::round,
        "trunc" => f64::trunc,
        "fract" => f64::fract,
        "signum" => f64::signum,
        _ => return None,
    })
}

fn func2(name: &str) -> Option<fn(f64, f64) -> f64> {
    Some(match name {
        "atan2" => f64::atan2,
        "pow" => f64::powf,
        _ => return None,
    })
}

/// Function names added after formulas were already in use. They are functions only where a `(`
/// follows, so a channel called `rate` still works without quotes in a saved formula.
const CALL_ONLY: &[&str] = &["smooth", "rate", "accel_hp", "aero_hp", "roll_hp", "lb"];

/// Whether `name` followed by `(` is a window or power function (case-insensitive, so `Rate(`
/// is reported as an unknown function and not as an unknown channel).
pub fn is_call_only(name: &str) -> bool {
    CALL_ONLY.iter().any(|f| f.eq_ignore_ascii_case(name))
}

fn constant(name: &str) -> Option<f64> {
    Some(match name {
        "pi" => std::f64::consts::PI,
        "e" => std::f64::consts::E,
        "tau" => std::f64::consts::TAU,
        "phi" => std::f64::consts::GOLDEN_RATIO,
        _ => return None,
    })
}

/// Run compiled instructions for one record. `series` holds this record's results of the series
/// calls evaluated so far.
fn run(instrs: &[Instr], vars: &[f64], series: &[f64], stack: &mut Vec<f64>) -> f64 {
    stack.clear();
    for instr in instrs {
        match instr {
            Instr::Const(value) => stack.push(*value),
            Instr::Var(slot) => stack.push(vars.get(*slot).copied().unwrap_or(0.0)),
            Instr::Series(call) => stack.push(series.get(*call).copied().unwrap_or(f64::NAN)),
            Instr::Neg => {
                let top = stack.last_mut().expect("validated at compile time");
                *top = -*top;
            }
            Instr::Not => {
                let top = stack.last_mut().expect("validated at compile time");
                // NaN is "no reading": neither it nor its negation is true, so a
                // filter written either way drops the record.
                *top = bool_value(!top.is_nan() && *top == 0.0);
            }
            Instr::If => {
                let b = stack.pop().expect("validated at compile time");
                let a = stack.pop().expect("validated at compile time");
                let c = stack.last_mut().expect("validated at compile time");
                *c = if truth(*c) { a } else { b };
            }
            Instr::Bin(op) => {
                let b = stack.pop().expect("validated at compile time");
                let a = stack.last_mut().expect("validated at compile time");
                *a = op.apply(*a, b);
            }
            Instr::Func1(f) => {
                let top = stack.last_mut().expect("validated at compile time");
                *top = f(*top);
            }
            Instr::Func2(f) => {
                let b = stack.pop().expect("validated at compile time");
                let a = stack.last_mut().expect("validated at compile time");
                *a = f(*a, b);
            }
            Instr::MinN(n) => {
                let base = stack.len() - n;
                let folded = stack[base..].iter().copied().fold(f64::INFINITY, f64::min);
                stack.truncate(base);
                stack.push(folded);
            }
            Instr::MaxN(n) => {
                let base = stack.len() - n;
                let folded = stack[base..]
                    .iter()
                    .copied()
                    .fold(f64::NEG_INFINITY, f64::max);
                stack.truncate(base);
                stack.push(folded);
            }
        }
    }
    stack.pop().expect("validated at compile time")
}

/// The constant value of a window argument: an expression of numbers only.
fn constant_seconds(name: &str, instrs: &[Instr]) -> Result<f64, String> {
    let constant = !instrs
        .iter()
        .any(|i| matches!(i, Instr::Var(_) | Instr::Series(_)));
    let seconds = if constant {
        run(instrs, &[], &[], &mut Vec::new())
    } else {
        f64::NAN
    };
    if seconds.is_finite() && seconds > 0.0 {
        Ok(seconds)
    } else {
        Err(format!(
            "the last argument of '{name}' is a window in seconds and must be a number above 0"
        ))
    }
}

/// What a variable is to a power function that reads it as a speed.
pub enum SpeedUnit {
    /// A speed; the m/s in one of its units.
    Mps(f64),
    /// Not a speed, or of unknown unit. The text tells the user what to write.
    Unknown(String),
}

/// The variables and constants of an argument, through nested `smooth` and `rate` calls.
/// Returns whether the math can change the unit (`*`, `/`, `^` or `rate`).
fn scan_speed_arg(
    arg: &[Instr],
    series: &[SeriesCall],
    vars: &mut Vec<usize>,
    constants: &mut Vec<f64>,
) -> bool {
    let mut changes_unit = false;
    for instr in arg {
        match instr {
            Instr::Var(slot) => vars.push(*slot),
            Instr::Const(c) => constants.push(*c),
            Instr::Bin(BinOp::Mul | BinOp::Div | BinOp::Pow) => changes_unit = true,
            Instr::Series(call) => {
                let call = &series[*call];
                changes_unit |= call.func == SeriesFunc::Rate;
                changes_unit |= scan_speed_arg(&call.arg, series, vars, constants);
            }
            _ => {}
        }
    }
    changes_unit
}

/// Speed argument to m/s.
///
/// - Math that keeps the unit (a plain channel, `smooth`, `abs`, `max(Speed, 0)`, `A + B`) is in
///   the channel's own unit.
/// - Math that can change it (`*`, `/`, `^`) is km/h. On a channel in another unit that is
///   accepted only with the conversion to km/h in it (`Speed * 1.609344`): `(A + B) / 2` on an
///   mph log would otherwise be read as km/h with no sign of it.
fn speed_to_mps(
    arg: &[Instr],
    series: &[SeriesCall],
    var_names: &[String],
    speed_unit: &dyn Fn(&str) -> SpeedUnit,
) -> Result<f64, String> {
    let (mut vars, mut constants) = (Vec::new(), Vec::new());
    let changes_unit = scan_speed_arg(arg, series, &mut vars, &mut constants);
    let speed_slots = vars.clone();
    let mut speed: Option<f64> = None;
    let mut unknown = None;
    for slot in vars {
        match speed_unit(&var_names[slot]) {
            SpeedUnit::Mps(mps) if speed.is_some_and(|s| s != mps) => {
                return Err("the speed mixes channels in different units".to_string());
            }
            SpeedUnit::Mps(mps) => speed = Some(mps),
            SpeedUnit::Unknown(why) => unknown = unknown.or(Some(why)),
        }
    }
    if !changes_unit {
        return match (speed, unknown) {
            (Some(mps), _) => Ok(mps),
            (None, Some(why)) => Err(why),
            (None, None) => Ok(KMH),
        };
    }
    let factor = speed.unwrap_or(KMH) / KMH;
    let near = |a: f64| (a - 1.0).abs() < 0.01;
    // The conversion must go the right way: run the argument with the speed at 1 and 2 of its
    // own unit and require a step of `factor` km/h. A constant of about the factor is not
    // enough: `Speed / 1.609344` on an mph log has one and is 2.6 times too low.
    if near(factor) || near(probe_scale(arg, series, var_names.len(), &speed_slots) / factor) {
        return Ok(KMH);
    }
    Err(format!(
        "the speed channel is not in km/h, and math with * / ^ is read as km/h. Multiply the \
         speed by {} to convert it",
        (factor * 1e6).round() / 1e6
    ))
}

/// The step of `arg` when every speed slot goes from 1 to 2 (other variables 0). Series calls
/// are read as their argument (`smooth` keeps the unit; a `rate` changes it and fails the test).
fn probe_scale(arg: &[Instr], series: &[SeriesCall], slots: usize, speed: &[usize]) -> f64 {
    let at = |x: f64| {
        let mut vars = vec![0.0; slots];
        for &s in speed {
            if let Some(v) = vars.get_mut(s) {
                *v = x;
            }
        }
        let mut stack = Vec::new();
        // Inner calls come first in `series`, so one pass in order sees every argument
        let mut values = Vec::with_capacity(series.len());
        for call in series {
            let v = run(&call.arg, &vars, &values, &mut stack);
            values.push(if call.func == SeriesFunc::Rate {
                f64::NAN
            } else {
                v
            });
        }
        run(arg, &vars, &values, &mut stack)
    };
    at(2.0) - at(1.0)
}

fn add_series(
    series: &mut Vec<SeriesCall>,
    func: SeriesFunc,
    arg: Vec<Instr>,
    seconds: f64,
) -> Result<Instr, String> {
    if series.len() >= MAX_SERIES_CALLS {
        return Err(format!(
            "a formula can use at most {MAX_SERIES_CALLS} window functions"
        ));
    }
    series.push(SeriesCall { func, seconds, arg });
    Ok(Instr::Series(series.len() - 1))
}

/// Instructions for a window or power function from its arguments' instructions, or `None` when
/// `name` is not one.
fn expand_call(
    name: &str,
    args: &mut [Vec<Instr>],
    series: &mut Vec<SeriesCall>,
    var_names: &[String],
    speed_unit: &dyn Fn(&str) -> SpeedUnit,
) -> Result<Option<Vec<Instr>>, String> {
    let (arity, usage) = match name {
        "smooth" => (2, "value, seconds"),
        "rate" => (2, "value, seconds"),
        "accel_hp" => (3, "speed, mass in kg, seconds"),
        "aero_hp" => (3, "speed, drag coefficient, frontal area in m²"),
        "roll_hp" => (3, "speed, mass in kg, rolling coefficient"),
        "lb" => (1, "pounds"),
        _ => return Ok(None),
    };
    if args.len() != arity {
        return Err(format!(
            "function '{name}' expects {arity} argument{} ({usage}), got {}",
            if arity == 1 { "" } else { "s" },
            args.len()
        ));
    }
    let mul = || Instr::Bin(BinOp::Mul);
    let first = std::mem::take(&mut args[0]);
    let mut out = Vec::new();
    match name {
        "smooth" | "rate" => {
            let seconds = constant_seconds(name, &args[1])?;
            let func = if name == "smooth" {
                SeriesFunc::Smooth
            } else {
                SeriesFunc::Rate
            };
            out.push(add_series(series, func, first, seconds)?);
        }
        "accel_hp" => {
            // P = m · v · dv/dt, with v and dv/dt over the same window
            let seconds = constant_seconds(name, &args[2])?;
            let mps = speed_to_mps(&first, series, var_names, speed_unit)?;
            let v = add_series(series, SeriesFunc::Smooth, first.clone(), seconds)?;
            let dv = add_series(series, SeriesFunc::Rate, first, seconds)?;
            out.append(&mut args[1]);
            out.extend([v, mul(), dv, mul()]);
            out.extend([Instr::Const(mps * mps / WATTS_PER_HP), mul()]);
        }
        "aero_hp" => {
            // P = ½ · ρ · cd · A · v³
            let mps = speed_to_mps(&first, series, var_names, speed_unit)?;
            out.extend(first);
            out.extend([Instr::Const(mps), mul()]);
            out.extend([Instr::Const(3.0), Instr::Bin(BinOp::Pow)]);
            for arg in &mut args[1..] {
                out.append(arg);
                out.push(mul());
            }
            out.extend([Instr::Const(0.5 * AIR_DENSITY / WATTS_PER_HP), mul()]);
        }
        "roll_hp" => {
            // P = crr · m · g · v
            let mps = speed_to_mps(&first, series, var_names, speed_unit)?;
            out.extend(first);
            for arg in &mut args[1..] {
                out.append(arg);
                out.push(mul());
            }
            out.extend([Instr::Const(mps * GRAVITY / WATTS_PER_HP), mul()]);
        }
        _ => {
            out.extend(first);
            out.extend([Instr::Const(KG_PER_LB), mul()]);
        }
    }
    Ok(Some(out))
}

impl SeriesCall {
    /// The call's argument for one record, given that record's results of the earlier calls.
    pub fn eval_arg(&self, vars: &[f64], series: &[f64], stack: &mut Vec<f64>) -> f64 {
        run(&self.arg, vars, series, stack)
    }
}

impl CompiledExpr {
    /// Parse and compile a formula. Every identifier that is not a function
    /// or constant becomes a variable slot in `var_names` (first-appearance
    /// order).
    ///
    /// `speed_unit` gives the m/s in one unit of a variable that a power function reads as a
    /// speed.
    pub fn parse_with(input: &str, speed_unit: &dyn Fn(&str) -> SpeedUnit) -> Result<Self, String> {
        let rpn = to_rpn(tokenize(input)?)?;
        let mut series: Vec<SeriesCall> = Vec::new();
        // Where each operand on the (compile-time) stack starts in `instrs`, so a call can take
        // its arguments' instructions back out.
        let mut starts: Vec<usize> = Vec::new();

        let mut instrs = Vec::with_capacity(rpn.len());
        let mut var_names: Vec<String> = Vec::new();
        let mut slot_by_name: std::collections::HashMap<String, usize> =
            std::collections::HashMap::new();

        for token in rpn {
            let operands = match &token {
                Token::Number(_) | Token::Var(_) => 0,
                Token::Func(_, nargs) => *nargs,
                Token::Binary(_) => 2,
                _ => 1,
            };
            if starts.len() < operands {
                return Err("missing operand".to_string());
            }
            let arg_starts = starts.split_off(starts.len() - operands);
            starts.push(arg_starts.first().copied().unwrap_or(instrs.len()));

            if let Token::Func(name, _) = &token
                && is_call_only(name)
            {
                let mut args: Vec<Vec<Instr>> = arg_starts
                    .iter()
                    .rev()
                    .map(|&start| instrs.split_off(start))
                    .collect();
                args.reverse();
                if let Some(out) =
                    expand_call(name, &mut args, &mut series, &var_names, speed_unit)?
                {
                    instrs.extend(out);
                    continue;
                }
            }

            let instr = match token {
                Token::Number(value) => Instr::Const(value),
                Token::Var(name) => {
                    if let Some(value) = constant(&name) {
                        Instr::Const(value)
                    } else if let Some(&slot) = slot_by_name.get(&name) {
                        Instr::Var(slot)
                    } else {
                        let slot = var_names.len();
                        var_names.push(name.clone());
                        slot_by_name.insert(name, slot);
                        Instr::Var(slot)
                    }
                }
                Token::Func(name, nargs) => match name.as_str() {
                    "min" => {
                        if nargs == 0 {
                            return Err("function 'min' needs at least 1 argument".to_string());
                        }
                        Instr::MinN(nargs)
                    }
                    "max" => {
                        if nargs == 0 {
                            return Err("function 'max' needs at least 1 argument".to_string());
                        }
                        Instr::MaxN(nargs)
                    }
                    "if" => {
                        if nargs != 3 {
                            return Err(format!(
                                "function 'if' expects 3 arguments (condition, then, else), got \
                                 {nargs}"
                            ));
                        }
                        Instr::If
                    }
                    _ => {
                        if let Some(f) = func1(&name) {
                            if nargs != 1 {
                                return Err(format!(
                                    "function '{name}' expects 1 argument, got {nargs}"
                                ));
                            }
                            Instr::Func1(f)
                        } else if let Some(f) = func2(&name) {
                            if nargs != 2 {
                                return Err(format!(
                                    "function '{name}' expects 2 arguments, got {nargs}"
                                ));
                            }
                            Instr::Func2(f)
                        } else if name == "log" {
                            return Err(
                                "unknown function 'log' (use 'ln' for natural log or 'log10')"
                                    .to_string(),
                            );
                        } else {
                            return Err(format!("unknown function '{name}'"));
                        }
                    }
                },
                Token::Binary(op) => Instr::Bin(op),
                Token::UnaryMinus => Instr::Neg,
                Token::UnaryNot => Instr::Not,
                // Unary plus is the identity; drop it.
                Token::UnaryPlus => continue,
                Token::LParen | Token::RParen | Token::Comma => {
                    unreachable!("parens/commas never appear in RPN output")
                }
            };
            instrs.push(instr);
        }

        // Verify stack balance and compute the maximum stack depth so that
        // `eval` can pre-reserve and never reallocate.
        let mut depth: isize = 0;
        let mut max_stack: isize = 0;
        for instr in &instrs {
            let delta = match instr {
                Instr::Const(_) | Instr::Var(_) | Instr::Series(_) => 1,
                Instr::Neg | Instr::Not | Instr::Func1(_) => 0,
                Instr::If => -2,
                Instr::Bin(_) | Instr::Func2(_) => -1,
                Instr::MinN(n) | Instr::MaxN(n) => 1 - (*n as isize),
            };
            depth += delta;
            if depth <= 0 {
                return Err("missing operand".to_string());
            }
            max_stack = max_stack.max(depth);
        }
        if depth != 1 {
            return Err("too many operands".to_string());
        }

        Ok(CompiledExpr {
            instrs,
            var_names,
            max_stack: max_stack as usize,
            series,
        })
    }

    /// [`parse_with`](Self::parse_with) for formulas whose speeds are all km/h.
    #[cfg(test)]
    pub fn parse(input: &str) -> Result<Self, String> {
        Self::parse_with(input, &|_| SpeedUnit::Mps(KMH))
    }

    /// The calls to evaluate over the whole log, in this order, before the formula itself.
    pub fn series(&self) -> &[SeriesCall] {
        &self.series
    }

    /// Variable slot names in slot order; `eval` expects values in this order.
    pub fn var_names(&self) -> &[String] {
        &self.var_names
    }

    /// Evaluate against variable slot values and this record's series-call results, reusing
    /// `stack` as scratch space so repeated evaluation does not allocate.
    pub fn eval_with_stack(&self, vars: &[f64], series: &[f64], stack: &mut Vec<f64>) -> f64 {
        debug_assert_eq!(vars.len(), self.var_names.len());
        debug_assert_eq!(series.len(), self.series.len());
        stack.reserve(self.max_stack);
        run(&self.instrs, vars, series, stack)
    }

    /// Convenience single-shot evaluation (allocates a fresh stack).
    #[cfg(test)]
    pub fn eval(&self, vars: &[f64]) -> f64 {
        let mut stack = Vec::with_capacity(self.max_stack);
        self.eval_with_stack(vars, &[], &mut stack)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eval(src: &str) -> f64 {
        CompiledExpr::parse(src).unwrap().eval(&[])
    }

    fn eval_vars(src: &str, vars: &[(&str, f64)]) -> f64 {
        let compiled = CompiledExpr::parse(src).unwrap();
        let vals: Vec<f64> = compiled
            .var_names()
            .iter()
            .map(|n| {
                vars.iter()
                    .find(|(name, _)| name == n)
                    .map(|(_, v)| *v)
                    .unwrap_or_else(|| panic!("no value for variable '{n}'"))
            })
            .collect();
        compiled.eval(&vals)
    }

    /// Golden values computed with meval 0.2 before it was removed, pinning
    /// this engine to meval's exact semantics (precedence, associativity,
    /// unary binding, `%`, variadic min/max, constants, number formats).
    /// The engine was additionally verified against meval with 200k
    /// differentially-fuzzed random expressions at replacement time.
    #[test]
    fn test_meval_golden_values() {
        let vars = [("A", 3.5_f64), ("B", -2.25_f64), ("C", 0.75_f64)];
        let cases: &[(&str, f64)] = &[
            ("-2^2", -4.0),
            ("2^3^2", 512.0),
            ("-(2+1)^2", -9.0),
            ("2^-2", 0.25),
            ("A - -B", 1.25),
            ("-A^2 + B", -14.5),
            ("A * -B^2", -17.71875),
            ("A % B * C", 0.9375),
            ("A / B / C", -2.074074074074074),
            ("A - B - C", 5.0),
            ("2 ^ A ^ C", 5.892527391914566),
            ("min(A, B, C, 2)", -2.25),
            ("max(A, min(B, C), abs(B))", 3.5),
            ("atan2(A, B) + atan2(B, A)", std::f64::consts::FRAC_PI_2),
            ("sin(A)^2 + cos(A)^2", 1.0),
            ("sqrt(abs(B)) * exp(C) - ln(A)", 1.9227370564236441),
            ("tanh(C) + asinh(A) - atan(B)", 3.7534414212526066),
            ("floor(A) + ceil(B) + round(C) + signum(B)", 1.0),
            ("(A + B) * (A - B) / (C + 1)", 4.107142857142857),
            ("pi * A^2 + e^C", 40.60151002308764),
            ("1e2 + 2.5E-1 * A", 100.875),
            ("17.", 17.0),
            ("0.125e1 ^ 2", 1.5625),
            ("--A + +B", 1.25),
            ("A*(B+C)^2-4/C%3", 5.541666666666667),
            ("min(max(A, B), max(B, C), 1.5)", 0.75),
            ("acosh(A) + sinh(B) % cosh(C)", 1.1177288483706174),
            ("asin(C) * acos(C) / atan(A)", 0.4742167032429436),
        ];
        for (src, expected) in cases {
            let got = eval_vars(src, &vars);
            assert!(
                (got - expected).abs() <= 1e-12 * expected.abs().max(1.0),
                "'{src}': got {got}, expected {expected}"
            );
        }
    }

    #[test]
    fn test_basic_arithmetic() {
        assert_eq!(eval("1 + 2 * 3"), 7.0);
        assert_eq!(eval("(1 + 2) * 3"), 9.0);
        assert_eq!(eval("10 / 4"), 2.5);
        assert_eq!(eval("7 % 3"), 1.0);
        assert_eq!(eval("2 ^ 10"), 1024.0);
    }

    #[test]
    fn test_meval_precedence_semantics() {
        // Unary minus binds looser than `^` (standard math convention).
        assert_eq!(eval("-2^2"), -4.0);
        assert_eq!(eval("-(2+1)^2"), -9.0);
        // `^` is right-associative.
        assert_eq!(eval("2^3^2"), 512.0);
        // Unary minus binds tighter than `*` and `/`.
        assert_eq!(eval("-2 * 3"), -6.0);
        assert_eq!(eval("2 * -3"), -6.0);
        assert_eq!(eval("2^-2"), 0.25);
        assert_eq!(eval("1 - -2"), 3.0);
        assert_eq!(eval("--2"), 2.0);
        assert_eq!(eval("+2"), 2.0);
    }

    #[test]
    fn test_number_formats() {
        assert_eq!(eval("2."), 2.0);
        assert_eq!(eval("2.5"), 2.5);
        assert_eq!(eval("0.125e9"), 0.125e9);
        assert_eq!(eval("20.5E-3"), 20.5e-3);
        assert_eq!(eval("123e+2"), 12300.0);
    }

    #[test]
    fn test_invalid_numbers() {
        assert!(CompiledExpr::parse(".5").is_err()); // no leading-dot floats
        assert!(CompiledExpr::parse("1e").is_err());
        assert!(CompiledExpr::parse("1e+").is_err());
    }

    #[test]
    fn test_functions() {
        assert!((eval("sqrt(16)") - 4.0).abs() < 1e-12);
        assert!((eval("sin(0)") - 0.0).abs() < 1e-12);
        assert!((eval("cos(0)") - 1.0).abs() < 1e-12);
        assert!((eval("abs(-3)") - 3.0).abs() < 1e-12);
        assert!((eval("ln(e)") - 1.0).abs() < 1e-12);
        assert!((eval("log10(100)") - 2.0).abs() < 1e-12);
        assert!((eval("log2(8)") - 3.0).abs() < 1e-12);
        assert!((eval("atan2(1, 1)") - std::f64::consts::FRAC_PI_4).abs() < 1e-12);
        assert!((eval("pow(2, 10)") - 1024.0).abs() < 1e-12);
        assert!((eval("signum(-5)") - -1.0).abs() < 1e-12);
        assert!((eval("trunc(2.7)") - 2.0).abs() < 1e-12);
        assert!((eval("fract(2.75)") - 0.75).abs() < 1e-12);
        // Function name followed by whitespace then '(' is still a call.
        assert!((eval("sqrt (16)") - 4.0).abs() < 1e-12);
    }

    #[test]
    fn test_variadic_min_max() {
        assert_eq!(eval("min(3)"), 3.0);
        assert_eq!(eval("min(3, 1, 2)"), 1.0);
        assert_eq!(eval("max(3, 1, 2, 9, 4)"), 9.0);
        assert_eq!(eval("max(min(3, 1), 2)"), 2.0);
    }

    #[test]
    fn test_constants() {
        assert_eq!(eval("pi"), std::f64::consts::PI);
        assert_eq!(eval("e"), std::f64::consts::E);
        assert_eq!(eval("tau"), std::f64::consts::TAU);
        assert_eq!(eval("phi"), std::f64::consts::GOLDEN_RATIO);
    }

    #[test]
    fn test_variables() {
        assert_eq!(eval_vars("X * 2", &[("X", 21.0)]), 42.0);
        assert_eq!(
            eval_vars(
                "RPM_lb__neg_1_rb_ + _mean_RPM",
                &[("RPM_lb__neg_1_rb_", 5.0), ("_mean_RPM", 2.0)]
            ),
            7.0
        );
        // Repeated variables share one slot.
        let compiled = CompiledExpr::parse("X + X * X").unwrap();
        assert_eq!(compiled.var_names(), ["X"]);
        assert_eq!(compiled.eval(&[3.0]), 12.0);
    }

    #[test]
    fn test_var_slot_order_is_first_appearance() {
        let compiled = CompiledExpr::parse("B + A").unwrap();
        assert_eq!(compiled.var_names(), ["B", "A"]);
        assert_eq!(compiled.eval(&[1.0, 10.0]), 11.0);
    }

    #[test]
    fn test_parse_errors() {
        assert!(CompiledExpr::parse("").is_err());
        assert!(CompiledExpr::parse("   ").is_err());
        assert!(CompiledExpr::parse("1 +").is_err());
        assert!(CompiledExpr::parse("+ + +").is_err());
        assert!(CompiledExpr::parse("(1").is_err());
        assert!(CompiledExpr::parse("1)").is_err());
        assert!(CompiledExpr::parse("min()").is_err());
        assert!(CompiledExpr::parse("1, 2").is_err()); // comma outside function
        assert!(CompiledExpr::parse("2 3").is_err()); // no implicit multiplication
        assert!(CompiledExpr::parse("2 (3)").is_err());
        assert!(CompiledExpr::parse("sqrt(1, 2)").is_err()); // wrong arity
        assert!(CompiledExpr::parse("atan2(1)").is_err());
        assert!(CompiledExpr::parse("unknown_func(1)").is_err());
        // 'log' is intentionally undefined; the error should point at ln/log10.
        let err = CompiledExpr::parse("log(10)").unwrap_err();
        assert!(err.contains("ln"), "unexpected error: {err}");
    }

    #[test]
    fn test_comparisons_and_logic() {
        assert_eq!(eval("1 < 2"), 1.0);
        assert_eq!(eval("2 <= 2"), 1.0);
        assert_eq!(eval("1 > 2"), 0.0);
        assert_eq!(eval("2 >= 3"), 0.0);
        assert_eq!(eval("2 == 2"), 1.0);
        assert_eq!(eval("2 != 2"), 0.0);
        assert_eq!(eval("1 && 0"), 0.0);
        assert_eq!(eval("1 || 0"), 1.0);
        assert_eq!(eval("!0"), 1.0);
        assert_eq!(eval("!!3"), 1.0);
        assert_eq!(eval("!!0"), 0.0);
        assert_eq!(eval("-5 && 1"), 1.0, "any non-zero value is true");
    }

    #[test]
    fn test_conditional_precedence() {
        // `+ -` above comparisons above `&&` above `||`.
        assert_eq!(eval("1 + 1 > 1 * 2"), 0.0);
        assert_eq!(eval_vars("a + 1 > b * 2", &[("a", 4.0), ("b", 2.0)]), 1.0);
        assert_eq!(eval("1 || 0 && 0"), 1.0, "&& binds tighter than ||");
        assert_eq!(eval("(1 || 0) && 0"), 0.0);
        assert_eq!(eval("(1 < 2) == 1"), 1.0);
        // Unary binds tighter than comparisons; `-2^2` is unchanged.
        assert_eq!(eval("-2^2"), -4.0);
        assert_eq!(eval("!0 + 1"), 2.0);
        assert_eq!(eval("-1 < 0"), 1.0);
        // Negative literals right after an operator.
        assert_eq!(eval_vars("a!=-1", &[("a", -1.0)]), 0.0);
        assert_eq!(eval_vars("a<=-1", &[("a", -1.0)]), 1.0);
        assert_eq!(eval_vars("a<-1", &[("a", -1.0)]), 0.0);
        assert_eq!(eval_vars("a>-1", &[("a", 0.0)]), 1.0);
    }

    #[test]
    fn test_if() {
        let f = "if(RPM > 3000 && TPS > 80, AFR, 0)";
        assert_eq!(
            eval_vars(f, &[("RPM", 4000.0), ("TPS", 90.0), ("AFR", 12.5)]),
            12.5
        );
        assert_eq!(
            eval_vars(f, &[("RPM", 4000.0), ("TPS", 50.0), ("AFR", 12.5)]),
            0.0
        );
        assert_eq!(eval("if(0, 1, if(1, 2, 3))"), 2.0);
        assert_eq!(eval("if(1, 2, 3) * 10"), 20.0);
        assert_eq!(
            eval_vars("abs(TPS - TPS0) < 2", &[("TPS", 10.0), ("TPS0", 11.5)]),
            1.0
        );
        assert!(CompiledExpr::parse("if(1, 2)").is_err());
        assert!(CompiledExpr::parse("if(1, 2, 3, 4)").is_err());
    }

    #[test]
    fn test_nan_truth() {
        assert_eq!(eval("!(0/0)"), 0.0, "!NaN is 0");
        assert_eq!(eval("0/0 && 1"), 0.0, "NaN is false");
        assert_eq!(eval("0/0 < 1"), 0.0);
        assert_eq!(eval("0/0 >= 1"), 0.0);
        assert_eq!(eval("0/0 == 0/0"), 0.0);
        assert_eq!(eval("0/0 != 1"), 1.0, "!= is !(a == b)");
        assert_eq!(eval("if(0/0, 1, 2)"), 2.0);
    }

    #[test]
    fn test_conditional_parse_errors() {
        let err = CompiledExpr::parse("1 < 2 < 3").unwrap_err();
        assert!(err.contains("chained"), "{err}");
        assert!(CompiledExpr::parse("1 < 2 + 3 > 0").is_err());
        assert!(CompiledExpr::parse("1 == 2 != 0").is_err());
        assert!(
            CompiledExpr::parse("(1 < 2) < 3").is_ok(),
            "parentheses make it explicit"
        );
        assert!(CompiledExpr::parse("1 < 2 && 2 < 3").is_ok());
        assert!(CompiledExpr::parse("a = 1").unwrap_err().contains("=="));
        assert!(CompiledExpr::parse("a & b").unwrap_err().contains("&&"));
        assert!(CompiledExpr::parse("a | b").is_err());
        assert!(CompiledExpr::parse("a <").is_err());
        assert!(CompiledExpr::parse("!").is_err());
        assert!(CompiledExpr::parse("a !").is_err());
        assert!(CompiledExpr::parse("< 1").is_err());
    }

    #[test]
    fn test_float_edge_semantics() {
        assert!(eval("1 / 0").is_infinite());
        assert!(eval("0 / 0").is_nan());
        assert!(eval("sqrt(-1)").is_nan());
        // min/max fold from +/-infinity, ignoring NaN (same as meval).
        assert_eq!(eval("max(0 / 0, 1)"), 1.0);
    }
}
