//! The expression being typed, as tokens, and its evaluation with meval
//! (https://github.com/rekka/meval-rs).
//!
//! Each token has a look (`×`, `√(`, `π`) and a meval spelling (`*`, `sqrt(`, `pi`).
//! Backspace removes a whole token (`sin(` at once). Multiplication may be left out
//! (`2π`, `3(4+5)`, `2√(2)`): it's put back when the expression goes to meval, and
//! the parentheses left open are closed.

use meval::{Context, Expr};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Angle {
    Deg,
    Rad,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Tok {
    /// A digit or the decimal point.
    Digit(char),
    /// A number put in whole (a result from the history).
    Num(f64),
    /// `+ − × ÷ ^`
    Op(char),
    Open,
    Close,
    /// `sin`, `cos`, `tan`, `ln`, `log`, `sqrt`… followed by its `(`.
    Func(&'static str),
    /// `pi`, `e`, `ans`.
    Const(&'static str),
    /// `!` after an operand: meval has no factorial, it becomes `fact(…)`.
    Fact,
}

impl Tok {
    fn starts_operand(&self) -> bool {
        matches!(self, Tok::Digit(_) | Tok::Num(_) | Tok::Open | Tok::Func(_) | Tok::Const(_))
    }

    fn ends_operand(&self) -> bool {
        matches!(self, Tok::Digit(_) | Tok::Num(_) | Tok::Close | Tok::Const(_) | Tok::Fact)
    }

    fn is_number_part(&self) -> bool {
        matches!(self, Tok::Digit(_))
    }
}

pub fn func_label(name: &str) -> &str {
    match name {
        "sqrt" => "√",
        _ => name,
    }
}

pub fn const_label(name: &str) -> &str {
    match name {
        "pi" => "π",
        _ => name,
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Expression {
    pub toks: Vec<Tok>,
}

impl Expression {
    pub fn is_empty(&self) -> bool {
        self.toks.is_empty()
    }

    pub fn clear(&mut self) {
        self.toks.clear();
    }

    pub fn backspace(&mut self) {
        self.toks.pop();
    }

    /// Adds `tok`, unless it can't go there: a second point in a number, an operator
    /// after an operator (it replaces it, but for a minus sign: `2×−3`), a `)` with
    /// nothing open.
    /// Whether the expression ends with something an operator can follow.
    pub fn ends_operand(&self) -> bool {
        self.toks.last().is_some_and(Tok::ends_operand)
    }

    pub fn push(&mut self, tok: Tok) {
        // A digit after a value from the history: times it, as it's computed.
        if matches!(tok, Tok::Digit(_)) && matches!(self.toks.last(), Some(Tok::Num(_))) {
            self.toks.push(Tok::Op('×'));
        }
        let last = self.toks.last();
        match &tok {
            Tok::Digit('.') => {
                let number = self.toks.iter().rev().take_while(|t| t.is_number_part());
                if number.clone().any(|t| *t == Tok::Digit('.')) {
                    return;
                }
                if !last.is_some_and(Tok::is_number_part) {
                    self.toks.push(Tok::Digit('0'));
                }
            },
            Tok::Op(op) => match last {
                // A leading sign: only minus.
                None | Some(Tok::Open) | Some(Tok::Func(_)) => {
                    if *op != '−' {
                        return;
                    }
                },
                // A sign after a binary operator (`2×−3`), otherwise the new operator
                // replaces the last one.
                Some(Tok::Op(_)) => {
                    let after_binary = !self.unary_at(self.toks.len() - 1);
                    if !(*op == '−' && after_binary) {
                        self.toks.pop();
                        return self.push(tok);
                    }
                },
                _ => (),
            },
            Tok::Close => {
                if self.open_count() == 0 || !last.is_some_and(Tok::ends_operand) {
                    return;
                }
            },
            Tok::Fact => {
                if !last.is_some_and(Tok::ends_operand) {
                    return;
                }
            },
            _ => (),
        }
        self.toks.push(tok);
    }

    /// Parentheses still open (function calls included).
    pub fn open_count(&self) -> usize {
        let mut depth = 0usize;
        for t in &self.toks {
            match t {
                Tok::Open | Tok::Func(_) => depth += 1,
                Tok::Close => depth = depth.saturating_sub(1),
                _ => (),
            }
        }
        depth
    }

    /// Whether the operator at `i` is a sign rather than a binary operator.
    fn unary_at(&self, i: usize) -> bool {
        i == 0 || matches!(self.toks[i - 1], Tok::Op(_) | Tok::Open | Tok::Func(_))
    }

    /// What's shown: `12 + sin(30) × π`.
    pub fn display(&self) -> String {
        let mut s = String::new();
        for (i, t) in self.toks.iter().enumerate() {
            match t {
                Tok::Digit(c) => s.push(*c),
                Tok::Num(v) => s.push_str(&format_number(*v)),
                Tok::Op(op) if self.unary_at(i) => s.push(*op),
                Tok::Op(op) if *op == '^' => s.push('^'),
                Tok::Op(op) => {
                    s.push(' ');
                    s.push(*op);
                    s.push(' ');
                },
                Tok::Open => s.push('('),
                Tok::Close => s.push(')'),
                Tok::Func(f) => {
                    s.push_str(func_label(f));
                    s.push('(');
                },
                Tok::Const(c) => s.push_str(const_label(c)),
                Tok::Fact => s.push('!'),
            }
        }
        s
    }

    /// The display, with the parentheses left open closed (for the history).
    pub fn display_closed(&self) -> String {
        let mut s = self.display();
        while s.ends_with(' ') || s.ends_with(['+', '−', '×', '÷', '^']) {
            s.pop();
        }
        s + &")".repeat(self.open_count())
    }

    /// The expression for meval: `*` where it was left out, parentheses closed.
    pub fn to_meval(&self) -> String {
        let mut s = String::new();
        let mut prev: Option<&Tok> = None;
        for t in &self.toks {
            if let Some(p) = prev {
                let digit_after_digit = p.is_number_part() && t.is_number_part();
                if p.ends_operand() && t.starts_operand() && !digit_after_digit {
                    s.push('*');
                }
            }
            match t {
                Tok::Digit(c) => s.push(*c),
                // `{:?}` keeps every digit, and an exponent meval can read.
                Tok::Num(v) => s.push_str(&format!("({:?})", v)),
                Tok::Op(op) => s.push(match op {
                    '×' => '*',
                    '÷' => '/',
                    '−' => '-',
                    c => *c,
                }),
                Tok::Open => s.push('('),
                Tok::Close => s.push(')'),
                Tok::Func(f) => {
                    s.push_str(f);
                    s.push('(');
                },
                Tok::Const(c) => s.push_str(c),
                Tok::Fact => {
                    let start = operand_start(&s);
                    s.insert_str(start, "fact(");
                    s.push(')');
                },
            }
            prev = Some(t);
        }
        // A trailing operator: `2+` reads as `2`.
        while s.ends_with(['+', '-', '*', '/', '^']) {
            s.pop();
        }
        for _ in 0..self.open_count() {
            s.push(')');
        }
        s
    }

    pub fn eval(&self, angle: Angle, ans: f64) -> Result<f64, String> {
        if self.is_empty() {
            return Err(String::new());
        }
        evaluate(&self.to_meval(), angle, ans)
    }
}

/// Where the last operand of a meval expression starts: a number, a name, or a
/// parenthesized group with the function name before it.
fn operand_start(s: &str) -> usize {
    let b = s.as_bytes();
    let mut i = b.len();
    if i > 0 && b[i - 1] == b')' {
        let mut depth = 0;
        while i > 0 {
            i -= 1;
            match b[i] {
                b')' => depth += 1,
                b'(' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                },
                _ => (),
            }
        }
        while i > 0 && b[i - 1].is_ascii_alphabetic() {
            i -= 1;
        }
    } else {
        while i > 0 && (b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'.') {
            i -= 1;
        }
    }
    i
}

// sin(180°) is 1.2e-16 with floats: snapped to 0.
fn snap(v: f64) -> f64 {
    if v.abs() < 1e-14 { 0.0 } else { v }
}

fn deg_tan(x: f64) -> f64 {
    let r = x.rem_euclid(180.0);
    if r == 90.0 { f64::NAN } else { snap(x.to_radians().tan()) }
}

/// Evaluates a meval expression, `ans` being the last result.
pub fn evaluate(text: &str, angle: Angle, ans: f64) -> Result<f64, String> {
    let expr: Expr = text.parse().map_err(|_| "Syntax error".to_string())?;
    let mut ctx = Context::new();
    ctx.var("ans", ans);
    ctx.func("log", f64::log10);
    ctx.func("fact", factorial);
    match angle {
        Angle::Deg => {
            ctx.func("sin", |x: f64| snap(x.to_radians().sin()))
               .func("cos", |x: f64| snap(x.to_radians().cos()))
               .func("tan", deg_tan)
               .func("asin", |x: f64| x.asin().to_degrees())
               .func("acos", |x: f64| x.acos().to_degrees())
               .func("atan", |x: f64| x.atan().to_degrees());
        },
        Angle::Rad => {
            ctx.func("sin", |x: f64| snap(x.sin()))
               .func("cos", |x: f64| snap(x.cos()))
               .func("tan", |x: f64| snap(x.tan()));
        },
    }
    let v = expr.eval_with_context(ctx).map_err(|e| match e {
        meval::Error::UnknownVariable(v) => format!("Unknown: {}", v),
        meval::Error::Function(f, _) => format!("Bad use of {}", f),
        _ => "Syntax error".to_string(),
    })?;
    if v.is_nan() {
        Err("Math error".to_string())
    } else if v.is_infinite() {
        // `1÷0`, or past f64's range.
        Err("Infinity".to_string())
    } else {
        Ok(v)
    }
}

fn factorial(n: f64) -> f64 {
    if n < 0.0 || n.fract() != 0.0 {
        return f64::NAN;
    }
    if n > 170.0 {
        return f64::INFINITY;
    }
    (1..=n as u32).fold(1.0, |acc, k| acc * k as f64)
}

/// A result as shown: 12 significant digits (`0.1+0.2` is `0.3`), but every digit of
/// an integer floats keep exactly (up to 2⁵³), an exponent for very large or small
/// numbers (`1.5e20`), thousands grouped (`1,234,567`), `−` for minus.
pub fn format_number(v: f64) -> String {
    if v.is_nan() {
        return "Math error".to_string();
    }
    if v.is_infinite() {
        return if v < 0.0 { "−∞".to_string() } else { "∞".to_string() };
    }
    if v == 0.0 {
        return "0".to_string();
    }
    let a = v.abs();
    let s = if v.fract() == 0.0 && a <= 9007199254740992.0 {
        format!("{}", v)
    } else if !(1e-9..1e15).contains(&a) {
        let s = format!("{:.11e}", v);
        let (mantissa, exp) = s.split_once('e').unwrap_or((&s, "0"));
        format!("{}e{}", trim_zeros(mantissa), exp)
    } else {
        let digits_before = a.log10().floor() as i32 + 1;
        let decimals = (12 - digits_before).clamp(0, 20) as usize;
        let s = format!("{:.*}", decimals, v);
        trim_zeros(&s).to_string()
    };
    let s = if s == "-0" { "0".to_string() } else { s };
    group_thousands(&s).replace('-', "−")
}

/// `1234567.25` → `1,234,567.25`; numbers with an exponent are left alone.
fn group_thousands(s: &str) -> String {
    if s.contains('e') {
        return s.to_string();
    }
    let (sign, rest) = s.strip_prefix('-').map_or(("", s), |r| ("-", r));
    let (int, frac) = rest.split_once('.').map_or((rest, None), |(i, f)| (i, Some(f)));
    if int.len() <= 4 {
        return s.to_string();
    }
    let mut out = String::from(sign);
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if let Some(f) = frac {
        out.push('.');
        out.push_str(f);
    }
    out
}

fn trim_zeros(s: &str) -> &str {
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.')
    } else {
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn expr(toks: &[Tok]) -> Expression {
        let mut e = Expression::default();
        for t in toks {
            e.push(t.clone());
        }
        e
    }

    fn typed(s: &str) -> Expression {
        let mut e = Expression::default();
        for c in s.chars() {
            e.push(match c {
                '0'..='9' | '.' => Tok::Digit(c),
                '+' | '−' | '×' | '÷' | '^' => Tok::Op(c),
                '(' => Tok::Open,
                ')' => Tok::Close,
                'π' => Tok::Const("pi"),
                's' => Tok::Func("sin"),
                '!' => Tok::Fact,
                'r' => Tok::Func("sqrt"),
                _ => panic!("{}", c),
            });
        }
        e
    }

    fn ev(s: &str) -> Result<f64, String> {
        typed(s).eval(Angle::Deg, 0.0)
    }

    #[test]
    fn arithmetic() {
        assert_eq!(ev("1+2×3"), Ok(7.0));
        assert_eq!(ev("(1+2)×3"), Ok(9.0));
        assert_eq!(ev("2^10"), Ok(1024.0));
        assert_eq!(ev("7÷2"), Ok(3.5));
        assert_eq!(ev("−3+5"), Ok(2.0));
        assert_eq!(ev("2×−3"), Ok(-6.0));
    }

    #[test]
    fn implicit_multiplication_and_closing() {
        assert_eq!(typed("2π").to_meval(), "2*pi");
        assert_eq!(typed("3(4+5").to_meval(), "3*(4+5)");
        assert_eq!(ev("3(4+5"), Ok(27.0));
        assert_eq!(typed("2r9").to_meval(), "2*sqrt(9)");
        assert_eq!(ev("2r9"), Ok(6.0));
        assert_eq!(typed("(1)(2)").to_meval(), "(1)*(2)");
    }

    #[test]
    fn angles() {
        assert!((ev("s30").unwrap() - 0.5).abs() < 1e-12);
        assert_eq!(ev("s180"), Ok(0.0));
        assert_eq!(evaluate("tan(90)", Angle::Deg, 0.0), Err("Math error".to_string()));
        assert_eq!(evaluate("sin(pi)", Angle::Rad, 0.0), Ok(0.0));
    }

    #[test]
    fn extra_functions() {
        assert_eq!(evaluate("log(1000)", Angle::Rad, 0.0), Ok(3.0));
        assert_eq!(evaluate("fact(5)", Angle::Rad, 0.0), Ok(120.0));
        assert_eq!(ev("5!"), Ok(120.0));
        assert_eq!(ev("2×3!"), Ok(12.0));
        assert_eq!(ev("(1+2)!"), Ok(6.0));
        assert_eq!(typed("r9)!").to_meval(), "fact(sqrt(9))");
        assert_eq!(typed("r(9)!").to_meval(), "sqrt(fact((9)))");
        assert_eq!(typed("3!2").to_meval(), "fact(3)*2");
        assert_eq!(typed("!").display(), "");
        assert_eq!(evaluate("ans*2", Angle::Rad, 21.0), Ok(42.0));
        assert_eq!(evaluate("sqrt(-1)", Angle::Rad, 0.0), Err("Math error".to_string()));
        assert_eq!(evaluate("2+", Angle::Rad, 0.0), Err("Syntax error".to_string()));
        assert_eq!(evaluate("1/0", Angle::Rad, 0.0), Err("Infinity".to_string()));
    }

    #[test]
    fn input_rules() {
        assert_eq!(typed("1.2.3").display(), "1.23");
        assert_eq!(typed(".5").display(), "0.5");
        assert_eq!(typed("2+×3").display(), "2 × 3");
        assert_eq!(typed("2×−3").display(), "2 × −3");
        assert_eq!(typed("×").display(), "");
        assert_eq!(typed("2)").display(), "2");
        assert_eq!(typed("s30").display(), "sin(30");
        assert_eq!(typed("s30").display_closed(), "sin(30)");
        assert_eq!(typed("(2+").display_closed(), "(2)");
        assert_eq!(typed("2+").to_meval(), "2");
        assert_eq!(expr(&[Tok::Num(-1.5), Tok::Op('×'), Tok::Digit('2')]).to_meval(), "(-1.5)*2");
    }

    #[test]
    fn formatting() {
        assert_eq!(format_number(0.1 + 0.2), "0.3");
        assert_eq!(format_number(1.0 / 3.0), "0.333333333333");
        assert_eq!(format_number(2.0 / 3.0 * 100.0), "66.6666666667");
        assert_eq!(format_number(-42.0), "−42");
        assert_eq!(format_number(1e20), "1e20");
        assert_eq!(format_number(1.5e-12), "1.5e−12");
        assert_eq!(format_number(123456789012.0), "123,456,789,012");
        assert_eq!(format_number(1219326221002896.0), "1,219,326,221,002,896");
        assert_eq!(format_number(1234.5), "1234.5");
        assert_eq!(format_number(-12345.5), "−12,345.5");
        assert_eq!(format_number(f64::INFINITY), "∞");
        assert_eq!(format_number(-0.0), "0");
    }
}
