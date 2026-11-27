//! The common Molang subset: numbers, `+ - * /`, parentheses, `math.*` calls, `query.anim_time`,
//! `query.life_time` and `variable.*`. Anything else is refused at parse time, never at draw time.
use std::collections::HashMap;

/// A parsed expression; evaluate it with [`Expr::eval`].
#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    Num(f64),
    /// A dotted name, lowercased: `query.anim_time`, `variable.x`, `math.pi`.
    Name(String),
    Neg(Box<Expr>),
    Bin(char, Box<Expr>, Box<Expr>),
    Call(&'static str, Vec<Expr>),
}

/// What an expression can read while it is evaluated.
#[derive(Clone, Copy, Debug)]
pub struct MolangCtx<'a> {
    /// Seconds into the playing animation, after loop wrapping (`query.anim_time`).
    pub anim_time: f64,
    /// Seconds the animated object has lived (`query.life_time`).
    pub life_time: f64,
    /// `variable.<name>` values; a missing one reads 0.
    pub vars: &'a HashMap<String, f64>,
}

// (name, argument count)
const FUNCS: &[(&str, usize)] = &[
    ("sin", 1),
    ("cos", 1),
    ("abs", 1),
    ("clamp", 3),
    ("lerp", 3),
    ("min", 2),
    ("max", 2),
    ("sqrt", 1),
    ("pow", 2),
    ("floor", 1),
    ("ceil", 1),
    ("round", 1),
];

impl Expr {
    /// Parse `source`; the error says what was wrong.
    pub fn parse(source: &str) -> Result<Expr, String> {
        let mut p = Parser {
            chars: source
                .trim()
                .trim_end_matches(';')
                .trim()
                .chars()
                .peekable(),
        };
        let expr = p.expr()?;
        p.skip_ws();
        match p.chars.next() {
            None => Ok(expr),
            Some(c) => Err(format!("unexpected {c:?} in Molang {source:?}")),
        }
    }

    pub fn eval(&self, ctx: &MolangCtx) -> f64 {
        match self {
            Expr::Num(n) => *n,
            Expr::Name(name) => match name.as_str() {
                "query.anim_time" | "q.anim_time" => ctx.anim_time,
                "query.life_time" | "q.life_time" => ctx.life_time,
                "math.pi" => std::f64::consts::PI,
                other => other
                    .strip_prefix("variable.")
                    .or_else(|| other.strip_prefix("v."))
                    .and_then(|v| ctx.vars.get(v))
                    .copied()
                    .unwrap_or(0.0),
            },
            Expr::Neg(e) => -e.eval(ctx),
            Expr::Bin(op, a, b) => {
                let (a, b) = (a.eval(ctx), b.eval(ctx));
                match op {
                    '+' => a + b,
                    '-' => a - b,
                    '*' => a * b,
                    _ if b == 0.0 => 0.0, // Molang divides by zero to 0
                    _ => a / b,
                }
            }
            Expr::Call(name, args) => {
                let v: Vec<f64> = args.iter().map(|a| a.eval(ctx)).collect();
                match *name {
                    "sin" => v[0].to_radians().sin(),
                    "cos" => v[0].to_radians().cos(),
                    "abs" => v[0].abs(),
                    "clamp" => v[0].max(v[1]).min(v[2]),
                    "lerp" => v[0] + (v[1] - v[0]) * v[2],
                    "min" => v[0].min(v[1]),
                    "max" => v[0].max(v[1]),
                    "sqrt" => v[0].max(0.0).sqrt(),
                    "pow" => v[0].powf(v[1]),
                    "floor" => v[0].floor(),
                    "ceil" => v[0].ceil(),
                    _ => v[0].round(),
                }
            }
        }
    }
}

struct Parser<'a> {
    chars: std::iter::Peekable<std::str::Chars<'a>>,
}

impl Parser<'_> {
    fn skip_ws(&mut self) {
        while self.chars.peek().is_some_and(|c| c.is_whitespace()) {
            self.chars.next();
        }
    }

    fn eat(&mut self, want: char) -> bool {
        self.skip_ws();
        if self.chars.peek() == Some(&want) {
            self.chars.next();
            return true;
        }
        false
    }

    fn expr(&mut self) -> Result<Expr, String> {
        let mut left = self.term()?;
        loop {
            let op = if self.eat('+') {
                '+'
            } else if self.eat('-') {
                '-'
            } else {
                return Ok(left);
            };
            left = Expr::Bin(op, Box::new(left), Box::new(self.term()?));
        }
    }

    fn term(&mut self) -> Result<Expr, String> {
        let mut left = self.unary()?;
        loop {
            let op = if self.eat('*') {
                '*'
            } else if self.eat('/') {
                '/'
            } else {
                return Ok(left);
            };
            left = Expr::Bin(op, Box::new(left), Box::new(self.unary()?));
        }
    }

    fn unary(&mut self) -> Result<Expr, String> {
        if self.eat('-') {
            return Ok(Expr::Neg(Box::new(self.unary()?)));
        }
        self.skip_ws();
        let Some(&c) = self.chars.peek() else {
            return Err("Molang expression ended early".into());
        };
        if c == '(' {
            self.chars.next();
            let inner = self.expr()?;
            return if self.eat(')') {
                Ok(inner)
            } else {
                Err("missing ) in Molang".into())
            };
        }
        if c.is_ascii_digit() || c == '.' {
            let mut text = String::new();
            while let Some(&d) = self.chars.peek() {
                if d.is_ascii_digit() || d == '.' {
                    text.push(d);
                    self.chars.next();
                } else {
                    break;
                }
            }
            return text
                .parse()
                .map(Expr::Num)
                .map_err(|_| format!("bad number {text:?} in Molang"));
        }
        if c.is_ascii_alphabetic() || c == '_' {
            let mut name = String::new();
            while let Some(&d) = self.chars.peek() {
                if d.is_ascii_alphanumeric() || d == '_' || d == '.' {
                    name.push(d.to_ascii_lowercase());
                    self.chars.next();
                } else {
                    break;
                }
            }
            return self.name(name);
        }
        Err(format!("unexpected {c:?} in Molang"))
    }

    fn name(&mut self, name: String) -> Result<Expr, String> {
        if self.eat('(') {
            let short = name
                .strip_prefix("math.")
                .ok_or_else(|| format!("unsupported Molang function {name:?}"))?;
            let &(func, arity) = FUNCS
                .iter()
                .find(|(n, _)| *n == short)
                .ok_or_else(|| format!("unsupported Molang function {name:?}"))?;
            let mut args = vec![self.expr()?];
            while self.eat(',') {
                args.push(self.expr()?);
            }
            if !self.eat(')') {
                return Err(format!("missing ) after {name}( in Molang"));
            }
            if args.len() != arity {
                return Err(format!(
                    "{name} takes {arity} arguments, got {}",
                    args.len()
                ));
            }
            return Ok(Expr::Call(func, args));
        }
        const NAMES: &[&str] = &[
            "query.anim_time",
            "q.anim_time",
            "query.life_time",
            "q.life_time",
            "math.pi",
        ];
        if NAMES.contains(&name.as_str()) || name.starts_with("variable.") || name.starts_with("v.")
        {
            Ok(Expr::Name(name))
        } else {
            Err(format!("unsupported Molang name {name:?}"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eval(src: &str, anim: f64, vars: &[(&str, f64)]) -> f64 {
        let vars: HashMap<String, f64> = vars.iter().map(|(k, v)| (k.to_string(), *v)).collect();
        let ctx = MolangCtx {
            anim_time: anim,
            life_time: 7.0,
            vars: &vars,
        };
        Expr::parse(src).unwrap().eval(&ctx)
    }

    #[test]
    fn arithmetic_and_precedence() {
        assert_eq!(eval("1 + 2 * 3", 0.0, &[]), 7.0);
        assert_eq!(eval("(1 + 2) * 3 - -1", 0.0, &[]), 10.0);
        assert_eq!(eval("1 / 0", 0.0, &[]), 0.0);
        assert_eq!(eval("0.5;", 0.0, &[]), 0.5);
    }

    #[test]
    fn math_functions_use_degrees() {
        assert!((eval("math.sin(90)", 0.0, &[]) - 1.0).abs() < 1e-9);
        assert!((eval("math.cos(180)", 0.0, &[]) + 1.0).abs() < 1e-9);
        assert_eq!(eval("math.abs(-3)", 0.0, &[]), 3.0);
        assert_eq!(eval("math.clamp(9, 0, 2)", 0.0, &[]), 2.0);
        assert_eq!(eval("math.lerp(10, 20, 0.25)", 0.0, &[]), 12.5);
    }

    #[test]
    fn queries_and_variables() {
        assert_eq!(eval("Query.Anim_Time * 2", 1.5, &[]), 3.0);
        assert_eq!(eval("query.life_time", 0.0, &[]), 7.0);
        assert_eq!(
            eval("variable.speed + v.speed", 0.0, &[("speed", 2.0)]),
            4.0
        );
        assert_eq!(eval("v.unset", 0.0, &[]), 0.0);
    }

    #[test]
    fn malformed_is_refused() {
        for bad in [
            "",
            "1 +",
            "(1",
            "math.nope(1)",
            "math.sin(1, 2)",
            "foo.bar",
            "1 $ 2",
            "1 2",
        ] {
            assert!(Expr::parse(bad).is_err(), "{bad:?} should be refused");
        }
    }
}
