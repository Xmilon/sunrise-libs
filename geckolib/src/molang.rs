//! The common Molang subset: numbers, `+ - * /`, parentheses, `math.*` calls, `query.anim_time`,
//! `query.life_time` and `variable.*`. Anything else is refused at parse time, never at draw time.
//!
//! Also: comparisons, `&& || !`, `c ? a : b`, `a ?? b`, `name = value`, `;` statements with
//! `return`, and `temp.*`/`t.*`. [`Expr::parse_open`] also takes any `query.*` name (an unknown
//! one reads 0), and [`Expr::eval_in`] evaluates through a [`MolangEnv`] that answers queries and
//! stores variables. Not supported: `loop`, `for_each`, `{}` blocks, strings, arrays, structs,
//! `math.random*`, `math.die_roll*` and `math.ease_*`.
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
    /// `<`, `<=`, `>`, `>=`, `==` or `!=`: 1 when true, else 0.
    Cmp(&'static str, Box<Expr>, Box<Expr>),
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
    Not(Box<Expr>),
    /// `c ? a : b`; `c ? a` reads 0 when false.
    Ternary(Box<Expr>, Box<Expr>, Box<Expr>),
    /// `a ?? b`: `b` when `a` names a variable or query that is not set.
    Coalesce(Box<Expr>, Box<Expr>),
    /// `variable.x = e` or `temp.x = e` (the name as written, lowercased).
    Assign(String, Box<Expr>),
    /// `;`-separated statements: the value of the first `return`, or 0 without one.
    Block(Vec<Expr>),
    Return(Box<Expr>),
}

/// What [`Expr::eval_in`] reads queries from and keeps variables in. Names come without their
/// prefix: `query.ground_speed` asks `query("ground_speed")`, `v.x = 1` calls `set_var("x", 1.0)`.
pub trait MolangEnv {
    /// A query other than `anim_time` and `life_time` (which come from the [`MolangCtx`]).
    fn query(&self, _name: &str) -> Option<f64> {
        None
    }
    fn get_var(&self, name: &str) -> Option<f64>;
    fn set_var(&mut self, name: &str, value: f64);
}

/// [`Expr::eval`]'s environment: `ctx.vars`, read-only (an assignment is dropped).
struct ReadOnly<'a>(&'a HashMap<String, f64>);

impl MolangEnv for ReadOnly<'_> {
    fn get_var(&self, name: &str) -> Option<f64> {
        self.0.get(name).copied()
    }
    fn set_var(&mut self, _: &str, _: f64) {}
}

struct Scope<'a, 'b> {
    ctx: &'a MolangCtx<'a>,
    env: &'b mut dyn MolangEnv,
    temps: HashMap<String, f64>,
}

impl Scope<'_, '_> {
    fn read(&self, name: &str) -> Option<f64> {
        if let Some(q) = strip(name, "query.", "q.") {
            return match q {
                "anim_time" => Some(self.ctx.anim_time),
                "life_time" => Some(self.ctx.life_time),
                q => self.env.query(q),
            };
        }
        if let Some(v) = strip(name, "variable.", "v.") {
            return self.env.get_var(v);
        }
        if let Some(t) = strip(name, "temp.", "t.") {
            return self.temps.get(t).copied();
        }
        match name {
            "math.pi" => Some(std::f64::consts::PI),
            "math.e" => Some(std::f64::consts::E),
            _ => None,
        }
    }
}

fn strip<'n>(name: &'n str, long: &str, short: &str) -> Option<&'n str> {
    name.strip_prefix(long).or_else(|| name.strip_prefix(short))
}

fn truth(b: bool) -> f64 {
    if b { 1.0 } else { 0.0 }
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
    ("mod", 2),
    ("asin", 1),
    ("acos", 1),
    ("atan", 1),
    ("atan2", 2),
    ("lerprotate", 3),
    ("inverse_lerp", 3),
    ("hermite_blend", 1),
];

impl Expr {
    /// Parse `source`; the error says what was wrong.
    pub fn parse(source: &str) -> Result<Expr, String> {
        Self::parse_with(source, false)
    }

    /// Like [`Expr::parse`], but any `query.*`/`q.*` name is accepted: it is answered by
    /// [`MolangEnv::query`] and reads 0 when unknown.
    pub fn parse_open(source: &str) -> Result<Expr, String> {
        Self::parse_with(source, true)
    }

    fn parse_with(source: &str, open: bool) -> Result<Expr, String> {
        let mut p = Parser {
            chars: source.trim().trim_end_matches(';').trim().chars().collect(),
            at: 0,
            open,
        };
        let mut stmts = vec![p.statement()?];
        loop {
            p.skip_ws();
            match p.peek() {
                None => break,
                Some(';') => {
                    p.at += 1;
                    stmts.push(p.statement()?);
                }
                Some(c) => return Err(format!("unexpected {c:?} in Molang {source:?}")),
            }
        }
        Ok(if stmts.len() == 1 {
            stmts.pop().unwrap()
        } else {
            Expr::Block(stmts)
        })
    }

    /// Evaluate with `ctx.vars` as the variables; an assignment is dropped.
    pub fn eval(&self, ctx: &MolangCtx) -> f64 {
        self.eval_in(ctx, &mut ReadOnly(ctx.vars))
    }

    /// Evaluate with `env` answering queries and holding variables (`ctx.vars` is not read).
    /// `temp.*` values last for this call only.
    pub fn eval_in(&self, ctx: &MolangCtx, env: &mut dyn MolangEnv) -> f64 {
        self.run(&mut Scope {
            ctx,
            env,
            temps: HashMap::new(),
        })
    }

    fn run(&self, s: &mut Scope) -> f64 {
        match self {
            Expr::Num(n) => *n,
            Expr::Name(name) => s.read(name).unwrap_or(0.0),
            Expr::Neg(e) => -e.run(s),
            Expr::Bin(op, a, b) => {
                let (a, b) = (a.run(s), b.run(s));
                match op {
                    '+' => a + b,
                    '-' => a - b,
                    '*' => a * b,
                    _ if b == 0.0 => 0.0, // Molang divides by zero to 0
                    _ => a / b,
                }
            }
            Expr::Call(name, args) => {
                let v: Vec<f64> = args.iter().map(|a| a.run(s)).collect();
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
                    "mod" if v[1] == 0.0 => 0.0,
                    "mod" => v[0] % v[1],
                    "asin" => v[0].clamp(-1.0, 1.0).asin().to_degrees(),
                    "acos" => v[0].clamp(-1.0, 1.0).acos().to_degrees(),
                    "atan" => v[0].atan().to_degrees(),
                    "atan2" => v[0].atan2(v[1]).to_degrees(),
                    "lerprotate" => {
                        // The short way round, in degrees.
                        let d = ((v[1] - v[0]) % 360.0 + 540.0) % 360.0 - 180.0;
                        v[0] + d * v[2]
                    }
                    "inverse_lerp" if v[1] == v[0] => 0.0,
                    "inverse_lerp" => (v[2] - v[0]) / (v[1] - v[0]),
                    "hermite_blend" => 3.0 * v[0] * v[0] - 2.0 * v[0] * v[0] * v[0],
                    _ => v[0].round(),
                }
            }
            Expr::Cmp(op, a, b) => {
                let (a, b) = (a.run(s), b.run(s));
                truth(match *op {
                    "<" => a < b,
                    "<=" => a <= b,
                    ">" => a > b,
                    ">=" => a >= b,
                    "==" => a == b,
                    _ => a != b,
                })
            }
            Expr::And(a, b) => truth(a.run(s) != 0.0 && b.run(s) != 0.0),
            Expr::Or(a, b) => truth(a.run(s) != 0.0 || b.run(s) != 0.0),
            Expr::Not(e) => truth(e.run(s) == 0.0),
            Expr::Ternary(c, a, b) => {
                if c.run(s) != 0.0 {
                    a.run(s)
                } else {
                    b.run(s)
                }
            }
            Expr::Coalesce(a, b) => match &**a {
                Expr::Name(name) => match s.read(name) {
                    Some(v) => v,
                    None => b.run(s),
                },
                a => a.run(s),
            },
            Expr::Assign(name, e) => {
                let v = e.run(s);
                if let Some(t) = strip(name, "temp.", "t.") {
                    s.temps.insert(t.to_owned(), v);
                } else if let Some(var) = strip(name, "variable.", "v.") {
                    s.env.set_var(var, v);
                }
                v
            }
            Expr::Block(stmts) => {
                for st in stmts {
                    if let Expr::Return(e) = st {
                        return e.run(s);
                    }
                    st.run(s);
                }
                0.0
            }
            Expr::Return(e) => e.run(s),
        }
    }
}

struct Parser {
    chars: Vec<char>,
    at: usize,
    /// Any `query.*` name is accepted.
    open: bool,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn skip_ws(&mut self) {
        while self.peek().is_some_and(|c| c.is_whitespace()) {
            self.at += 1;
        }
    }

    fn eat(&mut self, want: char) -> bool {
        self.skip_ws();
        if self.peek() == Some(want) {
            self.at += 1;
            return true;
        }
        false
    }

    /// Eats `op` (one or two characters) unless `not_before` follows it.
    fn eat_op(&mut self, op: &str, not_before: Option<char>) -> bool {
        self.skip_ws();
        let n = op.chars().count();
        let matches = op
            .chars()
            .enumerate()
            .all(|(i, c)| self.chars.get(self.at + i) == Some(&c));
        if !matches || not_before.is_some_and(|c| self.chars.get(self.at + n) == Some(&c)) {
            return false;
        }
        self.at += n;
        true
    }

    /// `return e`, `name = e` or an expression.
    fn statement(&mut self) -> Result<Expr, String> {
        self.skip_ws();
        let word: String = self.chars[self.at..].iter().take(6).collect();
        let after = self.chars.get(self.at + 6);
        if word.eq_ignore_ascii_case("return")
            && !after.is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '.')
        {
            self.at += 6;
            return Ok(Expr::Return(Box::new(self.ternary()?)));
        }
        let e = self.ternary()?;
        if self.eat_op("=", Some('=')) {
            return match e {
                Expr::Name(n)
                    if ["variable.", "v.", "temp.", "t."]
                        .iter()
                        .any(|p| n.starts_with(p)) =>
                {
                    Ok(Expr::Assign(n, Box::new(self.ternary()?)))
                }
                _ => Err("only variable.* and temp.* can be assigned in Molang".into()),
            };
        }
        Ok(e)
    }

    fn ternary(&mut self) -> Result<Expr, String> {
        let c = self.coalesce()?;
        if !self.eat_op("?", Some('?')) {
            return Ok(c);
        }
        let a = self.ternary()?;
        let b = if self.eat(':') {
            self.ternary()?
        } else {
            Expr::Num(0.0)
        };
        Ok(Expr::Ternary(Box::new(c), Box::new(a), Box::new(b)))
    }

    fn coalesce(&mut self) -> Result<Expr, String> {
        let mut left = self.or()?;
        while self.eat_op("??", None) {
            left = Expr::Coalesce(Box::new(left), Box::new(self.or()?));
        }
        Ok(left)
    }

    fn or(&mut self) -> Result<Expr, String> {
        let mut left = self.and()?;
        while self.eat_op("||", None) {
            left = Expr::Or(Box::new(left), Box::new(self.and()?));
        }
        Ok(left)
    }

    fn and(&mut self) -> Result<Expr, String> {
        let mut left = self.cmp()?;
        while self.eat_op("&&", None) {
            left = Expr::And(Box::new(left), Box::new(self.cmp()?));
        }
        Ok(left)
    }

    fn cmp(&mut self) -> Result<Expr, String> {
        let mut left = self.expr()?;
        loop {
            let Some(op) = ["<=", ">=", "==", "!=", "<", ">"]
                .into_iter()
                .find(|op| self.eat_op(op, None))
            else {
                return Ok(left);
            };
            left = Expr::Cmp(op, Box::new(left), Box::new(self.expr()?));
        }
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
        if self.eat_op("!", Some('=')) {
            return Ok(Expr::Not(Box::new(self.unary()?)));
        }
        self.skip_ws();
        let Some(c) = self.peek() else {
            return Err("Molang expression ended early".into());
        };
        if c == '(' {
            self.at += 1;
            let inner = self.ternary()?;
            return if self.eat(')') {
                Ok(inner)
            } else {
                Err("missing ) in Molang".into())
            };
        }
        if c.is_ascii_digit() || c == '.' {
            let mut text = String::new();
            while let Some(d) = self.peek() {
                if d.is_ascii_digit() || d == '.' {
                    text.push(d);
                    self.at += 1;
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
            while let Some(d) = self.peek() {
                if d.is_ascii_alphanumeric() || d == '_' || d == '.' {
                    name.push(d.to_ascii_lowercase());
                    self.at += 1;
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
            let mut args = vec![self.ternary()?];
            while self.eat(',') {
                args.push(self.ternary()?);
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
            "math.e",
        ];
        const PREFIXES: &[&str] = &["variable.", "v.", "temp.", "t."];
        let open = self.open && (name.starts_with("query.") || name.starts_with("q."));
        if NAMES.contains(&name.as_str()) || PREFIXES.iter().any(|p| name.starts_with(p)) || open {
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

    #[test]
    fn logic_comparisons_and_conditionals() {
        assert_eq!(eval("1 < 2 && 2 <= 2 && 3 > 2 && 2 >= 3", 0.0, &[]), 0.0);
        assert_eq!(eval("1 == 1 || 0", 0.0, &[]), 1.0);
        assert_eq!(eval("!(1 != 1)", 0.0, &[]), 1.0);
        assert_eq!(eval("1 + 1 == 2 ? 10 : 20", 0.0, &[]), 10.0);
        assert_eq!(eval("0 ? 10", 0.0, &[]), 0.0);
        assert_eq!(eval("v.a ?? 5", 0.0, &[]), 5.0);
        assert_eq!(eval("v.a ?? 5", 0.0, &[("a", 2.0)]), 2.0);
        // Precedence: ?? binds tighter than ?:, && tighter than ||.
        assert_eq!(eval("v.x ?? 1 ? 2 : 3", 0.0, &[]), 2.0);
        assert_eq!(eval("1 || 0 && 0", 0.0, &[]), 1.0);
    }

    #[test]
    fn statements_assignments_and_temps() {
        assert_eq!(
            eval("t.a = 3; t.b = t.a * 2; return t.a + t.b;", 0.0, &[]),
            9.0
        );
        assert_eq!(eval("t.a = 3; t.a", 0.0, &[]), 0.0, "no return reads 0");
        assert_eq!(eval("return 4", 0.0, &[]), 4.0);
        // eval drops variable writes; eval_in keeps them in the environment.
        assert_eq!(eval("v.w = 2; return v.w;", 0.0, &[]), 0.0);
        let mut env = Vars(HashMap::new());
        let vars = HashMap::new();
        let ctx = MolangCtx {
            anim_time: 0.5,
            life_time: 0.0,
            vars: &vars,
        };
        let e = Expr::parse("v.wave = math.sin(q.anim_time * 180); return v.wave * 30;").unwrap();
        assert!((e.eval_in(&ctx, &mut env) - 30.0).abs() < 1e-9);
        assert!((env.0["wave"] - 1.0).abs() < 1e-9);
        assert!(Expr::parse("q.anim_time = 1").is_err());
        assert!(Expr::parse("1 = 1").is_err());
    }

    #[test]
    fn new_math_functions() {
        assert_eq!(eval("math.mod(7, 3)", 0.0, &[]), 1.0);
        assert!((eval("math.asin(1)", 0.0, &[]) - 90.0).abs() < 1e-9);
        assert!((eval("math.acos(0)", 0.0, &[]) - 90.0).abs() < 1e-9);
        assert!((eval("math.atan(1)", 0.0, &[]) - 45.0).abs() < 1e-9);
        assert!((eval("math.atan2(1, 0)", 0.0, &[]) - 90.0).abs() < 1e-9);
        assert_eq!(eval("math.lerprotate(350, 10, 0.5)", 0.0, &[]), 360.0);
        assert_eq!(eval("math.inverse_lerp(10, 20, 15)", 0.0, &[]), 0.5);
        assert_eq!(eval("math.hermite_blend(0.5)", 0.0, &[]), 0.5);
        assert!((eval("math.e", 0.0, &[]) - std::f64::consts::E).abs() < 1e-12);
    }

    struct Vars(HashMap<String, f64>);

    impl MolangEnv for Vars {
        fn query(&self, name: &str) -> Option<f64> {
            (name == "is_moving").then_some(1.0)
        }
        fn get_var(&self, name: &str) -> Option<f64> {
            self.0.get(name).copied()
        }
        fn set_var(&mut self, name: &str, value: f64) {
            self.0.insert(name.to_owned(), value);
        }
    }

    #[test]
    fn open_queries_come_from_the_environment() {
        assert!(
            Expr::parse("q.is_moving").is_err(),
            "parse keeps refusing unknown queries"
        );
        let vars = HashMap::new();
        let ctx = MolangCtx {
            anim_time: 2.0,
            life_time: 0.0,
            vars: &vars,
        };
        let mut env = Vars(HashMap::new());
        let e = Expr::parse_open("query.is_moving * 10 + q.nope + q.anim_time").unwrap();
        assert_eq!(e.eval_in(&ctx, &mut env), 12.0);
        assert_eq!(
            Expr::parse_open("q.nope ?? 7")
                .unwrap()
                .eval_in(&ctx, &mut env),
            7.0
        );
        assert!(Expr::parse_open("foo.bar").is_err());
    }
}
