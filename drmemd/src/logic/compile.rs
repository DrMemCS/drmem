// This module contains the lexer and parser for the logic node
// language. It's main responsibility is to take expressions and
// convert them into a form that can be run in a background task.
//
// The language supports the following primitive types:
//
//     true/false        booleans
//     ##                32-bit integers
//     #.##, .#, #e#     64-bit floating point numbers
//     "TEXT"            strings (no escape sequences)
//     {NAME}            variable named NAME (from config params)
//     #rrggbb[aa]       RGB color values with optional alpha channel
//                       (#rgb and #rgba shorthands are also accepted)
//     #name             a named color (e.g. #red)
//     #tttK[@a[%]]      White color temperature in Kelvin (2000..6500)
//                       with an optional alpha (0..255 or 0%..100%)
//
// A leading `-` is a unary minus operator. Keywords (including `not`,
// `and`, `or`, `true` and `false`) are case-insensitive.
//
// There are two built-in types, "utc" and "local", which can be used
// to obtain time-of-day values. Use the {} notation to access them:
//
//     {utc:second}
//     {utc:minute}
//     {utc:hour}
//     {utc:day}
//     {utc:month}      1 to 12
//     {utc:year}
//     {utc:DOW}        day of week (Monday = 0, Sunday = 6)
//     {utc:DOY}        day of year from 0 to 364 -- this ignores leap
//                      years and treats Feb 29th as Feb 28th
//     {utc:SOM}        the Nth day of week from the start of the month (1..)
//     {utc:EOM}        the Nth day of week from the end of the month (1..)
//     {utc:LY}         true if it's a leap year
//
// The "local" type has the same fields as "utc".
//
// There is a built-in type, "solar", that provides solar position in
// the sky.
//
//     {solar:alt}      altitude of sun (< 0 is below horizon, > 0 is above)
//     {solar:az}       azimuth of sun
//     {solar:ra}       right ascension of sun
//     {solar:dec}      declination of sun
//
// The token "->" represents assignment. The only item that can be on
// the right hand side of the arrow is a variable referring to a
// settable device (for logic blocks, output devices are specified in
// the `output` map of the configuration).
//
// Parentheses can be used to group subexpressions.
//
//     not EXPR          Computes the complement of a boolean expression
//     EXPR or EXPR      Computes the boolean OR of two boolean expressions
//     EXPR and EXPR     Computes the boolean AND of two boolean expressions
//     if EXPR then EXPR [else EXPR] end
//
//     =,<>,<,<=,>,>=    Perform the comparison and return a boolean
//                       (comparisons can't be chained)
//
//     -EXPR             Negates a numeric expression
//     +,-,*,/,%         Perform addition, subtraction, multiplication,
//                       division, and modulo operations.
//
// `and`, `or` and the arithmetic operators are left-associative:
// `a - b - c` is `(a - b) - c`.
//
// Functions
//
//     brightness(COLOR)              Returns the perceived brightness of the
//                                    color
//     coalesce(EXPR1, EXPR2, ...)    Returns the first non-null expression
//     blend(COLOR1, COLOR2, ...)     Composites colors (first is the top layer)
//     with_alpha(COLOR, ALPHA)       Returns a new color with the specified
//                                    alpha value (0.0 to 1.0)

use super::solar;
use super::tod;
use chrono::{Datelike, Timelike};
use drmem_api::device::ColorType;
use drmem_api::{device, Error, Result};
use lrlex::lrlex_mod;
use lrpar::lrpar_mod;
use std::fmt;
use tracing::{error, warn};

// Pull in the lexer and parser for the Logic Node language.

lrlex_mod!("logic/logic.l");
lrpar_mod!("logic/logic.y");

#[derive(Clone, PartialEq, Debug)]
pub enum Zone {
    Utc,
    Local,
}

impl std::fmt::Display for Zone {
    fn fmt(
        &self,
        f: &mut std::fmt::Formatter<'_>,
    ) -> std::result::Result<(), std::fmt::Error> {
        match self {
            Zone::Utc => write!(f, "utc"),
            Zone::Local => write!(f, "local"),
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum TimeField {
    Second,
    Minute,
    Hour,
    Day,
    DoW,
    DoY,
    SoM,
    EoM,
    Month,
    Year,
    LeapYear,
}

impl TimeField {
    fn is_leap_year(year: i32) -> bool {
        ((year % 4 == 0) && (year % 100 != 0)) || (year % 400 == 0)
    }

    fn get_last_day(month: u32, year: i32) -> u32 {
        match month {
            1 => 31,
            2 => 28 + (Self::is_leap_year(year) as u32),
            3 => 31,
            4 => 30,
            5 => 31,
            6 => 30,
            7 => 31,
            8 => 31,
            9 => 30,
            10 => 31,
            11 => 30,
            12 => 31,
            _ => unreachable!(),
        }
    }

    pub fn project<Tz: chrono::TimeZone>(
        &self,
        time: &chrono::DateTime<Tz>,
    ) -> device::Value {
        match self {
            TimeField::Second => device::Value::Int(time.second() as i32),
            TimeField::Minute => device::Value::Int(time.minute() as i32),
            TimeField::Hour => device::Value::Int(time.hour() as i32),
            TimeField::Day => device::Value::Int(time.day() as i32),
            TimeField::DoW => {
                device::Value::Int(time.weekday().num_days_from_monday() as i32)
            }
            TimeField::DoY => {
                let doy = time.ordinal0() as i32;
                let offset =
                    (doy > 58 && Self::is_leap_year(time.year())) as i32;

                device::Value::Int(doy - offset)
            }
            TimeField::SoM => device::Value::Int(time.day().div_ceil(7) as i32),
            TimeField::EoM => {
                let day = time.day();
                let last_day = Self::get_last_day(time.month(), time.year());

                device::Value::Int(((last_day + 7 - day) / 7) as i32)
            }
            TimeField::Month => device::Value::Int(time.month() as i32),
            TimeField::Year => device::Value::Int(time.year()),
            TimeField::LeapYear => {
                device::Value::Bool(Self::is_leap_year(time.year()))
            }
        }
    }
}

impl std::fmt::Display for TimeField {
    fn fmt(
        &self,
        f: &mut std::fmt::Formatter<'_>,
    ) -> std::result::Result<(), std::fmt::Error> {
        match self {
            TimeField::Second => write!(f, "second"),
            TimeField::Minute => write!(f, "minute"),
            TimeField::Hour => write!(f, "hour"),
            TimeField::Day => write!(f, "day"),
            TimeField::DoW => write!(f, "DOW"),
            TimeField::EoM => write!(f, "EOM"),
            TimeField::SoM => write!(f, "SOM"),
            TimeField::Month => write!(f, "month"),
            TimeField::Year => write!(f, "year"),
            TimeField::DoY => write!(f, "DOY"),
            TimeField::LeapYear => write!(f, "LY"),
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum SolarField {
    Elevation,
    Azimuth,
    RightAscension,
    Declination,
}

impl SolarField {
    pub fn project(&self, solar: &solar::Info) -> device::Value {
        match self {
            SolarField::Elevation => device::Value::Flt(solar.elevation),
            SolarField::Azimuth => device::Value::Flt(solar.azimuth),
            SolarField::RightAscension => {
                device::Value::Flt(solar.right_ascension)
            }
            SolarField::Declination => device::Value::Flt(solar.declination),
        }
    }
}

impl std::fmt::Display for SolarField {
    fn fmt(
        &self,
        f: &mut std::fmt::Formatter<'_>,
    ) -> std::result::Result<(), std::fmt::Error> {
        match self {
            SolarField::Elevation => write!(f, "alt"),
            SolarField::Azimuth => write!(f, "az"),
            SolarField::RightAscension => write!(f, "ra"),
            SolarField::Declination => write!(f, "dec"),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Nothing,

    Lit(device::Value),
    Var(usize),
    TimeVal(Zone, TimeField),
    SolarVal(SolarField),

    Not(Box<Expr>),
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),

    If(Box<Expr>, Box<Expr>, Option<Box<Expr>>),
    Coalesce(Vec<Expr>),

    // Color/Temperature functions
    Brightness(Box<Expr>),
    WithAlpha(Box<Expr>, Box<Expr>),
    Blend(Vec<Expr>),

    // NotEq, Gt, and GtEq are parsed and converted into one of the
    // following three representations (the NotEq is a combination Not
    // and Eq value.)
    Eq(Box<Expr>, Box<Expr>),
    Lt(Box<Expr>, Box<Expr>),
    LtEq(Box<Expr>, Box<Expr>),

    Add(Box<Expr>, Box<Expr>),
    Sub(Box<Expr>, Box<Expr>),

    Mul(Box<Expr>, Box<Expr>),
    Div(Box<Expr>, Box<Expr>),
    Rem(Box<Expr>, Box<Expr>),
}

impl Expr {
    pub fn precedence(&self) -> u32 {
        match self {
            Expr::Lit(_)
            | Expr::Var(_)
            | Expr::TimeVal(..)
            | Expr::SolarVal(..)
            | Expr::Nothing
            | Expr::Coalesce(_)
            | Expr::WithAlpha(_, _)
            | Expr::Brightness(_)
            | Expr::Blend(_) => 10,
            Expr::Not(_) => 9,
            Expr::Mul(_, _) | Expr::Div(_, _) | Expr::Rem(_, _) => 5,
            Expr::Add(_, _) | Expr::Sub(_, _) => 4,
            Expr::Lt(_, _) | Expr::LtEq(_, _) | Expr::Eq(_, _) => 3,
            Expr::And(_, _) => 2,
            Expr::Or(_, _) => 1,
            Expr::If(_, _, _) => 0,
        }
    }

    // Traverses an expression and returns the highest changing
    // `TimeVal()` variants that it uses.

    pub fn uses_time(&self) -> Option<tod::TimeField> {
        match self {
            Expr::TimeVal(_, TimeField::Second) => Some(tod::TimeField::Second),
            Expr::TimeVal(_, TimeField::Minute) => Some(tod::TimeField::Minute),
            Expr::TimeVal(_, TimeField::Hour) => Some(tod::TimeField::Hour),
            Expr::TimeVal(_, TimeField::Day)
            | Expr::TimeVal(_, TimeField::SoM)
            | Expr::TimeVal(_, TimeField::EoM)
            | Expr::TimeVal(_, TimeField::DoW)
            | Expr::TimeVal(_, TimeField::DoY) => Some(tod::TimeField::Day),
            Expr::TimeVal(_, TimeField::Month) => Some(tod::TimeField::Month),
            Expr::TimeVal(_, TimeField::Year)
            | Expr::TimeVal(_, TimeField::LeapYear) => {
                Some(tod::TimeField::Year)
            }
            Expr::SolarVal(..)
            | Expr::Lit(_)
            | Expr::Var(_)
            | Expr::Nothing => None,
            Expr::Brightness(e) | Expr::Not(e) => e.uses_time(),
            Expr::Mul(a, b)
            | Expr::Div(a, b)
            | Expr::Rem(a, b)
            | Expr::Add(a, b)
            | Expr::Sub(a, b)
            | Expr::Lt(a, b)
            | Expr::LtEq(a, b)
            | Expr::Eq(a, b)
            | Expr::And(a, b)
            | Expr::Or(a, b)
            | Expr::WithAlpha(a, b) => match (a.uses_time(), b.uses_time()) {
                (None, None) => None,
                (a, None) => a,
                (None, b) => b,
                (Some(a), Some(b)) => Some(a.min(b)),
            },
            Expr::Coalesce(exprs) | Expr::Blend(exprs) => {
                exprs.iter().filter_map(|e| e.uses_time()).min()
            }
            Expr::If(a, b, c) => {
                let a_time = a.uses_time();
                let b_time = b.uses_time();
                let c_time = c.as_ref().and_then(|v| v.uses_time());

                match (a_time, b_time, c_time) {
                    (None, None, None) => None,
                    (None, None, Some(c)) => Some(c),
                    (None, Some(b), None) => Some(b),
                    (None, Some(b), Some(c)) => Some(b.min(c)),
                    (Some(a), None, None) => Some(a),
                    (Some(a), None, Some(c)) => Some(a.min(c)),
                    (Some(a), Some(b), None) => Some(a.min(b)),
                    (Some(a), Some(b), Some(c)) => Some(a.min(b).min(c)),
                }
            }
        }
    }

    // Traverses an expression and returns `true` if it uses any
    // `SolarVal()` variants.

    pub fn uses_solar(&self) -> bool {
        match self {
            Expr::SolarVal(..) => true,
            Expr::TimeVal(..) | Expr::Lit(_) | Expr::Var(_) | Expr::Nothing => {
                false
            }
            Expr::Brightness(e) | Expr::Not(e) => e.uses_solar(),
            Expr::Mul(a, b)
            | Expr::Div(a, b)
            | Expr::Rem(a, b)
            | Expr::Add(a, b)
            | Expr::Sub(a, b)
            | Expr::Lt(a, b)
            | Expr::LtEq(a, b)
            | Expr::Eq(a, b)
            | Expr::And(a, b)
            | Expr::Or(a, b)
            | Expr::WithAlpha(a, b)
            | Expr::If(a, b, None) => a.uses_solar() || b.uses_solar(),
            Expr::Coalesce(exprs) | Expr::Blend(exprs) => {
                exprs.iter().any(|e| e.uses_solar())
            }
            Expr::If(a, b, Some(c)) => {
                a.uses_solar() || b.uses_solar() || c.uses_solar()
            }
        }
    }

    fn fmt_subexpr(&self, e: &Expr, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let my_prec = self.precedence();

        if my_prec > e.precedence() {
            write!(f, "({})", &e)
        } else {
            write!(f, "{}", &e)
        }
    }

    // Like `fmt_subexpr()`, but also parenthesizes operands with the
    // same precedence. This is needed for operands that the parser
    // wouldn't group that way without parentheses: the right operand
    // of a left-associative operator (arithmetic, `and`, `or`) and
    // either operand of a non-associative operator (comparisons).

    fn fmt_strict_subexpr(
        &self,
        e: &Expr,
        f: &mut fmt::Formatter<'_>,
    ) -> fmt::Result {
        if self.precedence() >= e.precedence() {
            write!(f, "({})", &e)
        } else {
            write!(f, "{}", &e)
        }
    }
}

// Writes a literal using the syntax of the expression language so the
// text can be parsed back into the same literal. (The `Display` impl of
// `device::Value` is meant for log messages. It prints floats without a
// decimal point and colors as quoted strings.)

fn fmt_literal(v: &device::Value, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match v {
        device::Value::Flt(v) => write!(f, "{v:?}"),
        device::Value::Color(ColorType::Rgba { color }) => {
            write!(
                f,
                "#{:02x}{:02x}{:02x}",
                color.red, color.green, color.blue
            )?;

            if color.alpha < 255 {
                write!(f, "{:02x}", color.alpha)?;
            }
            Ok(())
        }
        device::Value::Color(ColorType::Ccta { kelvin, a }) => {
            write!(f, "#{kelvin}K")?;

            if *a < 255 {
                write!(f, "@{a}")?;
            }
            Ok(())
        }
        v => write!(f, "{v}"),
    }
}

impl fmt::Display for Expr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Expr::Nothing => write!(f, "!"),
            Expr::Lit(v) => fmt_literal(v, f),
            Expr::Var(v) => write!(f, "inp[{}]", &v),

            Expr::TimeVal(cat, fld) => write!(f, "{{{cat}:{fld}}}"),

            Expr::SolarVal(fld) => write!(f, "{{solar:{fld}}}"),

            Expr::Not(e) => {
                write!(f, "not ")?;
                self.fmt_subexpr(e, f)
            }

            Expr::And(a, b) => {
                self.fmt_subexpr(a, f)?;
                write!(f, " and ")?;
                self.fmt_strict_subexpr(b, f)
            }

            Expr::Or(a, b) => {
                self.fmt_subexpr(a, f)?;
                write!(f, " or ")?;
                self.fmt_strict_subexpr(b, f)
            }

            Expr::Eq(a, b) => {
                self.fmt_strict_subexpr(a, f)?;
                write!(f, " = ")?;
                self.fmt_strict_subexpr(b, f)
            }

            Expr::Lt(a, b) => {
                self.fmt_strict_subexpr(a, f)?;
                write!(f, " < ")?;
                self.fmt_strict_subexpr(b, f)
            }

            Expr::LtEq(a, b) => {
                self.fmt_strict_subexpr(a, f)?;
                write!(f, " <= ")?;
                self.fmt_strict_subexpr(b, f)
            }

            Expr::Add(a, b) => {
                self.fmt_subexpr(a, f)?;
                write!(f, " + ")?;
                self.fmt_strict_subexpr(b, f)
            }

            Expr::Sub(a, b) => {
                self.fmt_subexpr(a, f)?;
                write!(f, " - ")?;
                self.fmt_strict_subexpr(b, f)
            }

            Expr::Mul(a, b) => {
                self.fmt_subexpr(a, f)?;
                write!(f, " * ")?;
                self.fmt_strict_subexpr(b, f)
            }

            Expr::Div(a, b) => {
                self.fmt_subexpr(a, f)?;
                write!(f, " / ")?;
                self.fmt_strict_subexpr(b, f)
            }

            Expr::Rem(a, b) => {
                self.fmt_subexpr(a, f)?;
                write!(f, " % ")?;
                self.fmt_strict_subexpr(b, f)
            }

            Expr::Brightness(e) => {
                write!(f, "brightness(")?;
                self.fmt_subexpr(e, f)?;
                write!(f, ")")
            }

            Expr::WithAlpha(a, b) => {
                write!(f, "with_alpha(")?;
                self.fmt_subexpr(a, f)?;
                write!(f, ", ")?;
                self.fmt_subexpr(b, f)?;
                write!(f, ")")
            }

            Expr::Coalesce(exprs) => {
                write!(f, "COALESCE(")?;
                for (i, expr) in exprs.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{}", expr)?;
                }
                write!(f, ")")
            }

            Expr::Blend(exprs) => {
                write!(f, "BLEND(")?;
                for (i, expr) in exprs.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{}", expr)?;
                }
                write!(f, ")")
            }

            Expr::If(a, b, c) => {
                write!(f, "if ")?;
                self.fmt_subexpr(a, f)?;
                write!(f, " then ")?;
                self.fmt_subexpr(b, f)?;

                if let Some(c) = c {
                    write!(f, " else ")?;
                    self.fmt_subexpr(c, f)?;
                }
                write!(f, " end")
            }
        }
    }
}

// This is the "environment" of a compile. The first element is a list
// of names associated with devices that are to be read. The second
// element is a list of names associated with devices to be set. The
// `Program::compile` function uses this environment to compute the
// `Expr::Var` and `Program` values.

type Env<'a> = (&'a [String], &'a [String]);

#[derive(Debug, PartialEq)]
pub struct Program(pub Expr, pub usize);

impl Program {
    pub fn optimize(self) -> Self {
        Program(optimize(self.0), self.1)
    }

    pub fn compile(s: &str, env: &Env) -> Result<Program> {
        let lexerdef = logic_l::lexerdef();
        let lexer = lexerdef.lexer(s);
        let (res, errs) = logic_y::parse(&lexer, env);

        res.unwrap_or_else(|| {
            let res = errs.iter().fold(s.to_owned(), |mut acc, e| {
                acc.push_str(&format!("\n    {}", &e));
                acc
            });

            Err(Error::ParseError(res))
        })
    }
}

impl fmt::Display for Program {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} -> out[{}]", &self.0, &self.1)
    }
}

// Evaluates an expression and returns the computed value. If the
// function returns `None`, there was an error in the expression and
// it won't get computed ever again. The log will have a message
// indicating what the error was.

#[inline(never)]
pub fn eval(
    e: &Expr,
    inp: &[Option<device::Value>],
    time: &tod::Info,
    solar: Option<&solar::Info>,
) -> Option<device::Value> {
    match e {
        Expr::Nothing => None,

        // Optimization: Clone the literal stored in the AST
        Expr::Lit(v) => Some(v.clone()),

        // Optimization: Clone the value from the input buffer
        Expr::Var(n) => eval_as_var(*n, inp),

        // Time/Solar fields generate new values
        Expr::TimeVal(Zone::Utc, field) => Some(field.project(&time.0)),
        Expr::TimeVal(Zone::Local, field) => Some(field.project(&time.1)),
        Expr::SolarVal(field) => solar.map(|v| field.project(v)),

        Expr::Not(e) => eval_as_not_expr(e, inp, time, solar),
        Expr::Or(a, b) => eval_as_or_expr(a, b, inp, time, solar),
        Expr::And(a, b) => eval_as_and_expr(a, b, inp, time, solar),
        Expr::Eq(a, b) => eval_as_eq_expr(a, b, inp, time, solar),
        Expr::Lt(a, b) => eval_as_lt_expr(a, b, inp, time, solar),
        Expr::LtEq(a, b) => eval_as_lteq_expr(a, b, inp, time, solar),
        Expr::Add(a, b) => eval_as_add_expr(a, b, inp, time, solar),
        Expr::Sub(a, b) => eval_as_sub_expr(a, b, inp, time, solar),
        Expr::Mul(a, b) => eval_as_mul_expr(a, b, inp, time, solar),
        Expr::Div(a, b) => eval_as_div_expr(a, b, inp, time, solar),
        Expr::Rem(a, b) => eval_as_rem_expr(a, b, inp, time, solar),
        Expr::WithAlpha(a, b) => {
            eval_as_with_alpha_expr(a, b, inp, time, solar)
        }
        Expr::Brightness(e) => eval_as_brightness_expr(e, inp, time, solar),
        Expr::Coalesce(exprs) => eval_as_coalesce_expr(exprs, inp, time, solar),
        Expr::Blend(exprs) => eval_as_blend_expr(exprs, inp, time, solar),
        Expr::If(a, b, c) => eval_as_if_expr(a, b, c, inp, time, solar),
    }
}

#[inline(never)]
fn eval_as_var(
    idx: usize,
    inp: &[Option<device::Value>],
) -> Option<device::Value> {
    inp[idx].as_ref().cloned()
}

#[inline(never)]
fn eval_as_not_expr(
    e: &Expr,
    inp: &[Option<device::Value>],
    time: &tod::Info,
    solar: Option<&solar::Info>,
) -> Option<device::Value> {
    match eval(e, inp, time, solar)? {
        device::Value::Bool(v) => Some(device::Value::Bool(!v)),
        v => {
            error!("NOT expression contains non-boolean value : {}", &v);
            None
        }
    }
}

#[inline(never)]
fn eval_as_or_expr(
    a: &Expr,
    b: &Expr,
    inp: &[Option<device::Value>],
    time: &tod::Info,
    solar: Option<&solar::Info>,
) -> Option<device::Value> {
    // Check first argument. If true, short-circuit return it (borrowed or owned).
    match eval(a, inp, time, solar) {
        v @ Some(device::Value::Bool(true)) => v,
        Some(device::Value::Bool(false)) => match eval(b, inp, time, solar) {
            Some(v) if matches!(&v, device::Value::Bool(_)) => Some(v),
            Some(v) => {
                error!(
                    "OR expression contains non-boolean, second argument: {}",
                    &v
                );
                None
            }
            None => None,
        },
        Some(v) => {
            error!(
                "OR expression contains non-boolean, first argument: {}",
                &v
            );
            None
        }
        None => match eval(b, inp, time, solar) {
            v @ Some(device::Value::Bool(true)) => v,
            Some(device::Value::Bool(false)) => None,
            Some(v) => {
                error!(
                    "OR expression contains non-boolean, second argument: {}",
                    &v
                );
                None
            }
            None => None,
        },
    }
}

#[inline(never)]
fn eval_as_and_expr(
    a: &Expr,
    b: &Expr,
    inp: &[Option<device::Value>],
    time: &tod::Info,
    solar: Option<&solar::Info>,
) -> Option<device::Value> {
    match eval(a, inp, time, solar) {
        v @ Some(device::Value::Bool(false)) => v,
        Some(device::Value::Bool(true)) => match eval(b, inp, time, solar) {
            Some(v) if matches!(&v, device::Value::Bool(_)) => Some(v),
            Some(v) => {
                error!(
                    "AND expression contains non-boolean, second argument: {}",
                    &v
                );
                None
            }
            None => None,
        },
        Some(v) => {
            error!(
                "AND expression contains non-boolean, first argument: {}",
                &v
            );
            None
        }
        None => match eval(b, inp, time, solar) {
            v @ Some(device::Value::Bool(false)) => v,
            Some(device::Value::Bool(true)) => None,
            Some(v) => {
                error!(
                    "AND expression contains non-boolean, second argument: {}",
                    &v
                );
                None
            }
            None => None,
        },
    }
}

#[inline(never)]
fn eval_as_eq_expr(
    a: &Expr,
    b: &Expr,
    inp: &[Option<device::Value>],
    time: &tod::Info,
    solar: Option<&solar::Info>,
) -> Option<device::Value> {
    let val_a = eval(a, inp, time, solar)?;
    let val_b = eval(b, inp, time, solar)?;

    let result = match (&val_a, &val_b) {
        (device::Value::Bool(a), device::Value::Bool(b)) => a == b,
        (device::Value::Int(a), device::Value::Int(b)) => a == b,
        (device::Value::Flt(a), device::Value::Flt(b)) => a == b,
        (device::Value::Int(a), device::Value::Flt(b)) => *a as f64 == *b,
        (device::Value::Flt(a), device::Value::Int(b)) => *a == *b as f64,
        (device::Value::Str(a), device::Value::Str(b)) => a == b,
        (a, b) => {
            error!("cannot compare {} and {} for equality", &a, &b);
            return None;
        }
    };
    Some(device::Value::Bool(result))
}

#[inline(never)]
fn eval_as_lt_expr(
    a: &Expr,
    b: &Expr,
    inp: &[Option<device::Value>],
    time: &tod::Info,
    solar: Option<&solar::Info>,
) -> Option<device::Value> {
    let val_a = eval(a, inp, time, solar)?;
    let val_b = eval(b, inp, time, solar)?;

    let result = match (&val_a, &val_b) {
        (device::Value::Int(a), device::Value::Int(b)) => a < b,
        (device::Value::Flt(a), device::Value::Flt(b)) => a < b,
        (device::Value::Int(a), device::Value::Flt(b)) => (*a as f64) < *b,
        (device::Value::Flt(a), device::Value::Int(b)) => *a < *b as f64,
        (device::Value::Str(a), device::Value::Str(b)) => a < b,
        (a, b) => {
            error!("cannot compare {} and {} for order", &a, &b);
            return None;
        }
    };
    Some(device::Value::Bool(result))
}

#[inline(never)]
fn eval_as_lteq_expr(
    a: &Expr,
    b: &Expr,
    inp: &[Option<device::Value>],
    time: &tod::Info,
    solar: Option<&solar::Info>,
) -> Option<device::Value> {
    let val_a = eval(a, inp, time, solar)?;
    let val_b = eval(b, inp, time, solar)?;

    let result = match (&val_a, &val_b) {
        (device::Value::Int(a), device::Value::Int(b)) => a <= b,
        (device::Value::Flt(a), device::Value::Flt(b)) => a <= b,
        (device::Value::Int(a), device::Value::Flt(b)) => (*a as f64) <= *b,
        (device::Value::Flt(a), device::Value::Int(b)) => *a <= *b as f64,
        (device::Value::Str(a), device::Value::Str(b)) => a <= b,
        (a, b) => {
            error!("cannot compare {} and {} for order", &a, &b);
            return None;
        }
    };
    Some(device::Value::Bool(result))
}

#[derive(Clone, Copy)]
enum IntOperation {
    Add,
    Subtract,
    Multiply,
    Divide,
    Remainder,
}

impl fmt::Display for IntOperation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Add => "add",
            Self::Subtract => "subtract",
            Self::Multiply => "multiply",
            Self::Divide => "divide",
            Self::Remainder => "compute the remainder of",
        })
    }
}

fn checked_int_result<F>(
    a: i32,
    b: i32,
    operation: IntOperation,
    checked: F,
) -> Option<device::Value>
where
    F: FnOnce(i32, i32) -> Option<i32>,
{
    checked(a, b).map(device::Value::Int).or_else(|| {
        error!("integer overflow: cannot {operation} {a} and {b}");
        None
    })
}

#[inline(never)]
fn eval_as_add_expr(
    a: &Expr,
    b: &Expr,
    inp: &[Option<device::Value>],
    time: &tod::Info,
    solar: Option<&solar::Info>,
) -> Option<device::Value> {
    let val_a = eval(a, inp, time, solar)?;
    let val_b = eval(b, inp, time, solar)?;

    match (&val_a, &val_b) {
        (device::Value::Int(a), device::Value::Int(b)) => {
            checked_int_result(*a, *b, IntOperation::Add, i32::checked_add)
        }
        (device::Value::Bool(a), device::Value::Int(b)) => checked_int_result(
            *a as i32,
            *b,
            IntOperation::Add,
            i32::checked_add,
        ),
        (device::Value::Int(a), device::Value::Bool(b)) => checked_int_result(
            *a,
            *b as i32,
            IntOperation::Add,
            i32::checked_add,
        ),
        (device::Value::Flt(a), device::Value::Flt(b)) => {
            Some(device::Value::Flt(a + b))
        }
        (device::Value::Bool(a), device::Value::Flt(b)) => {
            Some(device::Value::Flt(*a as u8 as f64 + b))
        }
        (device::Value::Flt(a), device::Value::Bool(b)) => {
            Some(device::Value::Flt(a + *b as u8 as f64))
        }
        (device::Value::Int(a), device::Value::Flt(b)) => {
            Some(device::Value::Flt(*a as f64 + b))
        }
        (device::Value::Flt(a), device::Value::Int(b)) => {
            Some(device::Value::Flt(a + *b as f64))
        }
        (a, b) => {
            error!("cannot add {} and {} types together", &a, &b);
            None
        }
    }
}

#[inline(never)]
fn eval_as_sub_expr(
    a: &Expr,
    b: &Expr,
    inp: &[Option<device::Value>],
    time: &tod::Info,
    solar: Option<&solar::Info>,
) -> Option<device::Value> {
    let val_a = eval(a, inp, time, solar)?;
    let val_b = eval(b, inp, time, solar)?;

    match (&val_a, &val_b) {
        (device::Value::Int(a), device::Value::Int(b)) => {
            checked_int_result(*a, *b, IntOperation::Subtract, i32::checked_sub)
        }
        (device::Value::Bool(a), device::Value::Int(b)) => checked_int_result(
            *a as i32,
            *b,
            IntOperation::Subtract,
            i32::checked_sub,
        ),
        (device::Value::Int(a), device::Value::Bool(b)) => checked_int_result(
            *a,
            *b as i32,
            IntOperation::Subtract,
            i32::checked_sub,
        ),
        (device::Value::Flt(a), device::Value::Flt(b)) => {
            Some(device::Value::Flt(a - b))
        }
        (device::Value::Bool(a), device::Value::Flt(b)) => {
            Some(device::Value::Flt(*a as u8 as f64 - b))
        }
        (device::Value::Flt(a), device::Value::Bool(b)) => {
            Some(device::Value::Flt(a - *b as u8 as f64))
        }
        (device::Value::Int(a), device::Value::Flt(b)) => {
            Some(device::Value::Flt(*a as f64 - b))
        }
        (device::Value::Flt(a), device::Value::Int(b)) => {
            Some(device::Value::Flt(a - *b as f64))
        }
        (a, b) => {
            error!("cannot subtract {} and {} types together", &a, &b);
            None
        }
    }
}

#[inline(never)]
fn eval_as_mul_expr(
    a: &Expr,
    b: &Expr,
    inp: &[Option<device::Value>],
    time: &tod::Info,
    solar: Option<&solar::Info>,
) -> Option<device::Value> {
    let val_a = eval(a, inp, time, solar)?;
    let val_b = eval(b, inp, time, solar)?;

    match (&val_a, &val_b) {
        (device::Value::Int(a), device::Value::Int(b)) => {
            checked_int_result(*a, *b, IntOperation::Multiply, i32::checked_mul)
        }
        (device::Value::Bool(a), device::Value::Int(b)) => checked_int_result(
            *a as i32,
            *b,
            IntOperation::Multiply,
            i32::checked_mul,
        ),
        (device::Value::Int(a), device::Value::Bool(b)) => checked_int_result(
            *a,
            *b as i32,
            IntOperation::Multiply,
            i32::checked_mul,
        ),
        (device::Value::Flt(a), device::Value::Flt(b)) => {
            Some(device::Value::Flt(a * b))
        }
        (device::Value::Bool(a), device::Value::Flt(b)) => {
            Some(device::Value::Flt(*a as u8 as f64 * b))
        }
        (device::Value::Flt(a), device::Value::Bool(b)) => {
            Some(device::Value::Flt(a * *b as u8 as f64))
        }
        (device::Value::Int(a), device::Value::Flt(b)) => {
            Some(device::Value::Flt(*a as f64 * b))
        }
        (device::Value::Flt(a), device::Value::Int(b)) => {
            Some(device::Value::Flt(a * *b as f64))
        }
        (a, b) => {
            error!("cannot multiply {} and {} types together", &a, &b);
            None
        }
    }
}

#[inline(never)]
fn eval_as_div_expr(
    a: &Expr,
    b: &Expr,
    inp: &[Option<device::Value>],
    time: &tod::Info,
    solar: Option<&solar::Info>,
) -> Option<device::Value> {
    let val_a = eval(a, inp, time, solar)?;
    let val_b = eval(b, inp, time, solar)?;

    match (&val_a, &val_b) {
        (device::Value::Int(a), device::Value::Int(b)) if *b != 0 => {
            checked_int_result(*a, *b, IntOperation::Divide, i32::checked_div)
        }
        (device::Value::Flt(a), device::Value::Flt(b)) if *b != 0.0 => {
            Some(device::Value::Flt(a / b))
        }
        (device::Value::Int(a), device::Value::Flt(b)) if *b != 0.0 => {
            Some(device::Value::Flt(*a as f64 / b))
        }
        (device::Value::Flt(a), device::Value::Int(b)) if *b != 0 => {
            Some(device::Value::Flt(a / *b as f64))
        }
        (a, b) => {
            error!("cannot divide {} by {}", &a, &b);
            None
        }
    }
}

#[inline(never)]
fn eval_as_rem_expr(
    a: &Expr,
    b: &Expr,
    inp: &[Option<device::Value>],
    time: &tod::Info,
    solar: Option<&solar::Info>,
) -> Option<device::Value> {
    let val_a = eval(a, inp, time, solar)?;
    let val_b = eval(b, inp, time, solar)?;

    match (&val_a, &val_b) {
        (device::Value::Int(a), device::Value::Int(b)) if *b > 0 => {
            checked_int_result(
                *a,
                *b,
                IntOperation::Remainder,
                i32::checked_rem,
            )
        }
        (device::Value::Flt(a), device::Value::Flt(b)) if *b > 0.0 => {
            Some(device::Value::Flt(a % b))
        }
        (device::Value::Int(a), device::Value::Flt(b)) if *b > 0.0 => {
            Some(device::Value::Flt(*a as f64 % b))
        }
        (device::Value::Flt(a), device::Value::Int(b)) if *b > 0 => {
            Some(device::Value::Flt(a % *b as f64))
        }
        (a, b) => {
            error!("cannot compute remainder of {} from {}", &b, &a);
            None
        }
    }
}

#[inline(never)]
fn eval_as_with_alpha_expr(
    a: &Expr,
    b: &Expr,
    inp: &[Option<device::Value>],
    time: &tod::Info,
    solar: Option<&solar::Info>,
) -> Option<device::Value> {
    use palette::WithAlpha;

    let new_alpha = match eval(b, inp, time, solar) {
        Some(device::Value::Flt(alpha)) => {
            (alpha.clamp(0.0, 1.0) * 255.0) as u8
        }
        Some(device::Value::Int(alpha)) => (alpha.clamp(0, 1) * 255) as u8,
        Some(v) => {
            error!(
                    "second argument to WITH_ALPHA must be a number between 0 and 1, got {}",
                    &v
                );
            return None;
        }
        None => {
            warn!("second argument to WITH_ALPHA evaluated to None");
            return None;
        }
    };

    match eval(a, inp, time, solar) {
        Some(device::Value::Color(ColorType::Rgba { color })) => {
            Some(device::Value::Color(ColorType::Rgba {
                color: color.with_alpha(new_alpha),
            }))
        }
        Some(device::Value::Color(ColorType::Ccta { kelvin, .. })) => {
            Some(device::Value::Color(ColorType::Ccta {
                kelvin,
                a: new_alpha,
            }))
        }
        Some(v) => {
            error!("first argument to WITH_ALPHA must be a color, got {}", &v);
            None
        }
        None => {
            warn!("first argument to WITH_ALPHA evaluated to None");
            None
        }
    }
}

#[inline(never)]
fn eval_as_brightness_expr(
    a: &Expr,
    inp: &[Option<device::Value>],
    time: &tod::Info,
    solar: Option<&solar::Info>,
) -> Option<device::Value> {
    match eval(a, inp, time, solar) {
        Some(device::Value::Color(ColorType::Rgba { color })) => {
            let brightness = (0.2126 * color.red as f32
                + 0.7152 * color.green as f32
                + 0.0722 * color.blue as f32)
                * color.alpha as f32
                / 255.0;

            Some(device::Value::Flt(brightness as f64))
        }
        Some(device::Value::Color(ColorType::Ccta { a, .. })) => {
            Some(device::Value::Flt(a as f64))
        }
        Some(v) => {
            error!("argument to BRIGHTNESS must be a color, got {}", &v);
            None
        }
        None => {
            warn!("argument to BRIGHTNESS evaluated to None");
            None
        }
    }
}

#[inline(never)]
fn eval_as_coalesce_expr(
    exprs: &[Expr],
    inp: &[Option<device::Value>],
    time: &tod::Info,
    solar: Option<&solar::Info>,
) -> Option<device::Value> {
    for expr in exprs {
        if let Some(val) = eval(expr, inp, time, solar) {
            return Some(val);
        }
    }
    None
}

#[inline(never)]
fn eval_as_blend_expr(
    exprs: &[Expr],
    inp: &[Option<device::Value>],
    time: &tod::Info,
    solar: Option<&solar::Info>,
) -> Option<device::Value> {
    use palette::{LinSrgba, Srgba};

    // Accumulator can be either a temperature or RGB color
    enum BlendAccumulator {
        None,
        Temperature { kelvin: u16, a: u8 },
        Color { color: LinSrgba<u8> },
    }

    // Helper function to convert temperature to RGB
    fn kelvin_to_rgb(kelvin: u16, alpha: u8) -> LinSrgba<u8> {
        let k = kelvin as f32;
        let temp = k / 100.0;

        let r = if temp <= 66.0 {
            255
        } else {
            let r = temp - 60.0;
            let r = 329.698727446 * r.powf(-0.1332047592);
            r.clamp(0.0, 255.0) as u8
        };

        let g = if temp <= 66.0 {
            let g = temp;
            let g = 99.4708025861 * g.ln() - 161.1195681661;
            g.clamp(0.0, 255.0) as u8
        } else {
            let g = temp - 60.0;
            let g = 288.1221695283 * g.powf(-0.0755148492);
            g.clamp(0.0, 255.0) as u8
        };

        let b = if temp >= 66.0 {
            255
        } else if temp <= 19.0 {
            0
        } else {
            let b = temp - 10.0;
            let b = 138.5177312231 * b.ln() - 305.0447927307;
            b.clamp(0.0, 255.0) as u8
        };

        LinSrgba::new(r, g, b, alpha)
    }

    // Helper function to blend two temperatures
    fn blend_temps(
        top_k: u16,
        top_a: u8,
        bottom_k: u16,
        bottom_a: u8,
    ) -> (u16, u8) {
        let alpha_top = top_a as f32 / 255.0;
        let alpha_bottom = bottom_a as f32 / 255.0;
        let alpha_result = alpha_top + alpha_bottom * (1.0 - alpha_top);

        if alpha_result > 0.0 {
            let weight_top = alpha_top / alpha_result;
            let weight_bottom =
                (alpha_bottom * (1.0 - alpha_top)) / alpha_result;

            let result_kelvin = ((top_k as f32) * weight_top
                + (bottom_k as f32) * weight_bottom)
                as u16;
            let result_alpha = (alpha_result * 255.0) as u8;
            (result_kelvin, result_alpha)
        } else {
            (bottom_k, 0)
        }
    }

    // Helper function to blend two RGBA colors (top OVER bottom)
    fn blend_rgba(top: LinSrgba<u8>, bottom: LinSrgba<u8>) -> LinSrgba<u8> {
        let top_f32: Srgba<f32> = Srgba::new(
            top.red as f32 / 255.0,
            top.green as f32 / 255.0,
            top.blue as f32 / 255.0,
            top.alpha as f32 / 255.0,
        );

        let bottom_f32: Srgba<f32> = Srgba::new(
            bottom.red as f32 / 255.0,
            bottom.green as f32 / 255.0,
            bottom.blue as f32 / 255.0,
            bottom.alpha as f32 / 255.0,
        );

        let alpha_top = top_f32.alpha;
        let alpha_bottom = bottom_f32.alpha;
        let alpha_result = alpha_top + alpha_bottom * (1.0 - alpha_top);

        let blended = if alpha_result > 0.0 {
            Srgba::new(
                (top_f32.red * alpha_top
                    + bottom_f32.red * alpha_bottom * (1.0 - alpha_top))
                    / alpha_result,
                (top_f32.green * alpha_top
                    + bottom_f32.green * alpha_bottom * (1.0 - alpha_top))
                    / alpha_result,
                (top_f32.blue * alpha_top
                    + bottom_f32.blue * alpha_bottom * (1.0 - alpha_top))
                    / alpha_result,
                alpha_result,
            )
        } else {
            Srgba::new(0.0, 0.0, 0.0, 0.0)
        };

        LinSrgba::new(
            (blended.red * 255.0).round() as u8,
            (blended.green * 255.0).round() as u8,
            (blended.blue * 255.0).round() as u8,
            (blended.alpha * 255.0).round() as u8,
        )
    }

    // Single-pass blend: iterate in reverse (last expr is bottom layer)
    let mut accumulator = BlendAccumulator::None;

    for expr in exprs.iter().rev() {
        match eval(expr, inp, time, solar) {
            Some(device::Value::Color(color)) => {
                accumulator = match (accumulator, color) {
                    // First color - initialize accumulator
                    (
                        BlendAccumulator::None,
                        device::ColorType::Ccta { kelvin, a },
                    ) => BlendAccumulator::Temperature { kelvin, a },

                    (
                        BlendAccumulator::None,
                        device::ColorType::Rgba { color },
                    ) => BlendAccumulator::Color { color },

                    // Both temperatures - blend as temperatures
                    (
                        BlendAccumulator::Temperature {
                            kelvin: bottom_k,
                            a: bottom_a,
                        },
                        device::ColorType::Ccta {
                            kelvin: top_k,
                            a: top_a,
                        },
                    ) => {
                        let (k, a) =
                            blend_temps(top_k, top_a, bottom_k, bottom_a);
                        BlendAccumulator::Temperature { kelvin: k, a }
                    }

                    // Temperature accumulator + RGB color -> convert to RGB
                    (
                        BlendAccumulator::Temperature { kelvin, a },
                        device::ColorType::Rgba { color: top },
                    ) => {
                        let bottom = kelvin_to_rgb(kelvin, a);
                        let blended = blend_rgba(top, bottom);
                        BlendAccumulator::Color { color: blended }
                    }

                    // RGB accumulator + temperature -> convert temp to RGB
                    (
                        BlendAccumulator::Color { color: bottom },
                        device::ColorType::Ccta {
                            kelvin: top_k,
                            a: top_a,
                        },
                    ) => {
                        let top = kelvin_to_rgb(top_k, top_a);
                        let blended = blend_rgba(top, bottom);
                        BlendAccumulator::Color { color: blended }
                    }

                    // Both RGB - blend as RGB
                    (
                        BlendAccumulator::Color { color: bottom },
                        device::ColorType::Rgba { color: top },
                    ) => {
                        let blended = blend_rgba(top, bottom);
                        BlendAccumulator::Color { color: blended }
                    }
                };
            }
            None => {
                // None is treated as fully transparent - skip it
                continue;
            }
            Some(v) => {
                error!("BLEND arguments must be colors, got {}", &v);
                return None;
            }
        }
    }

    // Return the final blended result
    match accumulator {
        BlendAccumulator::None => {
            // No colors or all were None - return black with 0% brightness
            Some(device::Value::Color(device::ColorType::Rgba {
                color: LinSrgba::new(0, 0, 0, 0),
            }))
        }
        BlendAccumulator::Temperature { kelvin, a } => {
            Some(device::Value::Color(device::ColorType::Ccta { kelvin, a }))
        }
        BlendAccumulator::Color { color } => {
            Some(device::Value::Color(device::ColorType::Rgba { color }))
        }
    }
}

#[inline(never)]
fn eval_as_if_expr(
    a: &Expr,
    b: &Expr,
    c: &Option<Box<Expr>>,
    inp: &[Option<device::Value>],
    time: &tod::Info,
    solar: Option<&solar::Info>,
) -> Option<device::Value> {
    match eval(a, inp, time, solar)? {
        // Optimization: Returns the value from the branch
        v if matches!(v, device::Value::Bool(true)) => {
            eval(b, inp, time, solar)
        }
        v if matches!(v, device::Value::Bool(false)) => {
            c.as_ref().and_then(|v| eval(v, inp, time, solar))
        }
        v => {
            error!("IF condition didn't evaluate to boolean value: {}", &v);
            None
        }
    }
}

#[inline(never)]
fn is_zero(v: &device::Value) -> bool {
    match v {
        device::Value::Int(i) => *i == 0,
        device::Value::Flt(f) => *f == 0.0,
        _ => false,
    }
}

#[inline(never)]
fn is_one(v: &device::Value) -> bool {
    match v {
        device::Value::Int(i) => *i == 1,
        device::Value::Flt(f) => *f == 1.0,
        _ => false,
    }
}

fn fold_binary<F>(constructor: F, a: Box<Expr>, b: Box<Expr>) -> Expr
where
    F: FnOnce(Box<Expr>, Box<Expr>) -> Expr,
{
    let a_opt = optimize(*a);
    let b_opt = optimize(*b);

    if let (Expr::Lit(_), Expr::Lit(_)) = (&a_opt, &b_opt) {
        let dummy_time = tod::Info::default();
        let result = constructor(Box::new(a_opt), Box::new(b_opt));

        if let Some(val) = eval(&result, &[], &dummy_time, None) {
            return Expr::Lit(val.clone());
        } else {
            return result;
        }
    }
    constructor(Box::new(a_opt), Box::new(b_opt))
}

// This function takes an expression and tries to reduce it.

#[inline(never)]
pub fn optimize(e: Expr) -> Expr {
    match e {
        // Look for optimizations with expressions starting with NOT.
        Expr::Not(ne) => match *ne {
            // If the sub-expression is also a NOT expression. If so,
            // we throw them both away.
            Expr::Not(inner_e) => optimize(*inner_e),

            // If the subexpression is either `true` or `false`,
            // return the complement.
            Expr::Lit(device::Value::Bool(val)) => {
                Expr::Lit(device::Value::Bool(!val))
            }
            _ => Expr::Not(ne),
        },

        Expr::And(a, b) => {
            let opt_a = optimize(*a);
            let opt_b = optimize(*b);
            match (&opt_a, &opt_b) {
                (Expr::Lit(device::Value::Bool(false)), _) => opt_a,
                (_, Expr::Lit(device::Value::Bool(false))) => opt_b,
                (Expr::Lit(device::Value::Bool(true)), _) => opt_b,
                (_, Expr::Lit(device::Value::Bool(true))) => opt_a,
                _ => Expr::And(Box::new(opt_a), Box::new(opt_b)),
            }
        }

        Expr::Or(a, b) => {
            let opt_a = optimize(*a);
            let opt_b = optimize(*b);
            match (&opt_a, &opt_b) {
                (Expr::Lit(device::Value::Bool(true)), _) => opt_a,
                (_, Expr::Lit(device::Value::Bool(true))) => opt_b,
                (Expr::Lit(device::Value::Bool(false)), _) => opt_b,
                (_, Expr::Lit(device::Value::Bool(false))) => opt_a,
                _ => Expr::Or(Box::new(opt_a), Box::new(opt_b)),
            }
        }

        Expr::Coalesce(exprs) => {
            let mut opt_exprs = Vec::new();
            for e in exprs {
                let opt_e = optimize(e);
                if matches!(opt_e, Expr::Lit(_)) {
                    opt_exprs.push(opt_e);
                    break;
                } else if opt_e != Expr::Nothing {
                    opt_exprs.push(opt_e);
                }
            }

            match opt_exprs.len() {
                0 => Expr::Nothing,
                1 => opt_exprs.pop().unwrap(),
                _ => Expr::Coalesce(opt_exprs),
            }
        }

        Expr::Blend(exprs) => {
            let opt_exprs: Vec<Expr> = exprs
                .into_iter()
                .map(optimize)
                .filter(|e| e != &Expr::Nothing)
                .collect();

            match opt_exprs.len() {
                0 => Expr::Lit(device::Value::Color(device::ColorType::Rgba {
                    color: palette::LinSrgba::new(0, 0, 0, 0),
                })),
                _ => Expr::Blend(opt_exprs),
            }
        }

        Expr::If(a, b, c) => match optimize(*a) {
            Expr::Nothing => Expr::Nothing,
            Expr::Lit(device::Value::Bool(true)) => optimize(*b),
            Expr::Lit(device::Value::Bool(false)) => {
                c.map(|v| optimize(*v)).unwrap_or(Expr::Nothing)
            }
            condition => Expr::If(
                Box::new(condition),
                Box::new(optimize(*b)),
                c.map(|v| Box::new(optimize(*v))),
            ),
        },

        Expr::Add(a, b) => {
            let opt_a = optimize(*a);
            let opt_b = optimize(*b);
            match (&opt_a, &opt_b) {
                (Expr::Lit(v), _) if is_zero(v) => opt_b,
                (_, Expr::Lit(v)) if is_zero(v) => opt_a,
                (Expr::Lit(_), Expr::Lit(_)) => {
                    fold_binary(Expr::Add, Box::new(opt_a), Box::new(opt_b))
                }
                _ => Expr::Add(Box::new(opt_a), Box::new(opt_b)),
            }
        }

        Expr::Sub(a, b) => {
            let opt_a = optimize(*a);
            let opt_b = optimize(*b);
            match (&opt_b,) {
                (Expr::Lit(v),) if is_zero(v) => opt_a,
                (Expr::Lit(_),) => {
                    fold_binary(Expr::Sub, Box::new(opt_a), Box::new(opt_b))
                }
                _ => Expr::Sub(Box::new(opt_a), Box::new(opt_b)),
            }
        }

        Expr::Mul(a, b) => {
            let opt_a = optimize(*a);
            let opt_b = optimize(*b);
            match (&opt_a, &opt_b) {
                (Expr::Lit(v), _) if is_zero(v) => opt_a,
                (_, Expr::Lit(v)) if is_zero(v) => opt_b,
                (Expr::Lit(v), _) if is_one(v) => opt_b,
                (_, Expr::Lit(v)) if is_one(v) => opt_a,
                (Expr::Lit(_), Expr::Lit(_)) => {
                    fold_binary(Expr::Mul, Box::new(opt_a), Box::new(opt_b))
                }
                _ => Expr::Mul(Box::new(opt_a), Box::new(opt_b)),
            }
        }

        Expr::Div(a, b) => {
            let opt_a = optimize(*a);
            let opt_b = optimize(*b);
            match (&opt_a, &opt_b) {
                (Expr::Lit(v), _) if is_zero(v) => opt_a,
                (_, Expr::Lit(v)) if is_zero(v) => Expr::Nothing,
                (_, Expr::Lit(v)) if is_one(v) => opt_a,
                (Expr::Lit(_), Expr::Lit(_)) => {
                    fold_binary(Expr::Div, Box::new(opt_a), Box::new(opt_b))
                }
                _ => Expr::Div(Box::new(opt_a), Box::new(opt_b)),
            }
        }

        Expr::Rem(a, b) => {
            let opt_a = optimize(*a);
            let opt_b = optimize(*b);
            match (&opt_a, &opt_b) {
                (Expr::Lit(v), _) if is_zero(v) => opt_a,
                (_, Expr::Lit(v)) if is_zero(v) => Expr::Nothing,
                (Expr::Lit(_), Expr::Lit(_)) => {
                    fold_binary(Expr::Rem, Box::new(opt_a), Box::new(opt_b))
                }
                _ => Expr::Rem(Box::new(opt_a), Box::new(opt_b)),
            }
        }

        Expr::Eq(a, b) => fold_binary(Expr::Eq, a, b),

        Expr::Lt(a, b) => fold_binary(Expr::Lt, a, b),

        Expr::LtEq(a, b) => fold_binary(Expr::LtEq, a, b),

        _ => e,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use drmem_api::device;
    use palette::LinSrgba;
    use std::sync::Arc;

    fn to_expr(expr: &str) -> Expr {
        let env: Env = (
            &[String::from("a"), String::from("b")],
            &[String::from("c")],
        );

        match Program::compile(&format!("{} -> {{c}}", expr), &env) {
            Ok(Program(expr, _)) => expr,
            Err(_) => panic!("couldn't parse {}", expr),
        }
    }

    #[test]
    fn test_left_associativity() {
        fn int(v: i32) -> Box<Expr> {
            Box::new(Expr::Lit(device::Value::Int(v)))
        }

        fn bool(v: bool) -> Box<Expr> {
            Box::new(Expr::Lit(device::Value::Bool(v)))
        }

        // Each entry is a chain of three operands. The expected tree
        // must group the first two operands.

        let tests: &[(&str, Expr)] = &[
            (
                "10 - 3 - 2",
                Expr::Sub(Box::new(Expr::Sub(int(10), int(3))), int(2)),
            ),
            (
                "10 + 3 + 2",
                Expr::Add(Box::new(Expr::Add(int(10), int(3))), int(2)),
            ),
            (
                "10 + 3 - 2",
                Expr::Sub(Box::new(Expr::Add(int(10), int(3))), int(2)),
            ),
            (
                "10 - 3 + 2",
                Expr::Add(Box::new(Expr::Sub(int(10), int(3))), int(2)),
            ),
            (
                "100 / 10 / 5",
                Expr::Div(Box::new(Expr::Div(int(100), int(10))), int(5)),
            ),
            (
                "2 * 3 * 4",
                Expr::Mul(Box::new(Expr::Mul(int(2), int(3))), int(4)),
            ),
            (
                "2 * 7 % 4",
                Expr::Rem(Box::new(Expr::Mul(int(2), int(7))), int(4)),
            ),
            (
                "20 / 5 * 2",
                Expr::Mul(Box::new(Expr::Div(int(20), int(5))), int(2)),
            ),
            (
                "true and false and true",
                Expr::And(
                    Box::new(Expr::And(bool(true), bool(false))),
                    bool(true),
                ),
            ),
            (
                "true or false or true",
                Expr::Or(
                    Box::new(Expr::Or(bool(true), bool(false))),
                    bool(true),
                ),
            ),
            (
                "true or false and true or false",
                Expr::Or(
                    Box::new(Expr::Or(
                        bool(true),
                        Box::new(Expr::And(bool(false), bool(true))),
                    )),
                    bool(false),
                ),
            ),
            (
                "true and (false and true)",
                Expr::And(
                    bool(true),
                    Box::new(Expr::And(bool(false), bool(true))),
                ),
            ),
            (
                "true or (false or true)",
                Expr::Or(
                    bool(true),
                    Box::new(Expr::Or(bool(false), bool(true))),
                ),
            ),
            // Mixed precedence: `*` groups tighter than `-`, and the
            // subtractions still group left.
            (
                "1 - 2 * 3 - 4",
                Expr::Sub(
                    Box::new(Expr::Sub(
                        int(1),
                        Box::new(Expr::Mul(int(2), int(3))),
                    )),
                    int(4),
                ),
            ),
            // Parentheses override the grouping.
            (
                "10 - (3 - 2)",
                Expr::Sub(int(10), Box::new(Expr::Sub(int(3), int(2)))),
            ),
        ];

        for (src, expected) in tests {
            assert_eq!(&to_expr(src), expected, "wrong tree for {}", src);
        }
    }

    #[test]
    fn test_parser() {
        let env: Env = (
            &[String::from("switch"), String::from("on_time")],
            &[String::from("bulb")],
        );

        const BAD_EXPR: &[&str] = &[
            "",
            "{switch -> {bulb}",
            "switch} -> {bulb}",
            // Don't allow bad categories or fields.
            "{bad:second} -> {bulb}",
            "{utc:bad} -> {bulb}",
            "{local:bad} -> {bulb}",
            // Don't allow whitespace.
            "{ switch} -> {bulb}",
            "{switch } -> {bulb}",
            "{ utc:second} -> {bulb}",
            "{utc :second} -> {bulb}",
            "{utc: second} -> {bulb}",
            "{utc:second } -> {bulb}",
            "#1 -> {bulb}",
            "#12 -> {bulb}",
            "#12345 -> {bulb}",
            "#abcdef0 -> {bulb}",
            "#abcdef012 -> {bulb}",
            // Invalid temperature formats
            "#K -> {bulb}",          // Missing kelvin value
            "#4000k -> {bulb}",      // lowercase 'k'
            "#4000K@ -> {bulb}",     // Missing alpha value
            "#4000K@256 -> {bulb}",  // Alpha out of range
            "#4000K@101% -> {bulb}", // Percentage > 100
            "#4000K@% -> {bulb}",    // Missing percentage value
            // Bad hex characters and unknown color names
            "#abc_ -> {bulb}",
            "#fffff -> {bulb}",
            "#notacolor -> {bulb}",
            // Comparisons don't chain
            "1 < 2 < 3 -> {bulb}",
            "-2147483649 -> {bulb}",
            "- -2147483648 -> {bulb}",
        ];

        for entry in BAD_EXPR.iter() {
            assert!(
                Program::compile(entry, &env).is_err(),
                "accepted {}",
                entry
            );
        }

        const GOOD_EXPR: &[&str] = &[
            // Test for defined categories and fields.
            "{utc:second} -> {bulb}",
            "{utc:minute} -> {bulb}",
            "{utc:hour} -> {bulb}",
            "{utc:day} -> {bulb}",
            "{utc:month} -> {bulb}",
            "{utc:EOM} -> {bulb}",
            "{utc:SOM} -> {bulb}",
            "{utc:year} -> {bulb}",
            "{utc:DOW} -> {bulb}",
            "{utc:DOY} -> {bulb}",
            "{utc:LY} -> {bulb}",
            "{local:second} -> {bulb}",
            "{local:minute} -> {bulb}",
            "{local:hour} -> {bulb}",
            "{local:day} -> {bulb}",
            "{local:month} -> {bulb}",
            "{local:EOM} -> {bulb}",
            "{local:SOM} -> {bulb}",
            "{local:year} -> {bulb}",
            "{local:DOW} -> {bulb}",
            "{local:DOY} -> {bulb}",
            "{local:LY} -> {bulb}",
            "{solar:alt} -> {bulb}",
            "{solar:az} -> {bulb}",
            "{solar:ra} -> {bulb}",
            "{solar:dec} -> {bulb}",
            "#2700K -> {bulb}",
            "#4000K -> {bulb}",
            "#6500K -> {bulb}",
            "#3000K@128 -> {bulb}",
            "#5000K@255 -> {bulb}",
            "#4500K@50% -> {bulb}",
            "#6000K@100% -> {bulb}",
            // Named colors, any case
            "#red -> {bulb}",
            "#AliceBlue -> {bulb}",
            // Subtraction and unary minus
            "{on_time} -1 -> {bulb}",
            "-{on_time} -> {bulb}",
            // Keywords are case-insensitive
            "NOT TRUE -> {bulb}",
            "{switch} AND {switch} OR FALSE -> {bulb}",
            // brightness() takes any expression
            "brightness(coalesce({switch}, #fff)) -> {bulb}",
            "with_alpha(#fff, 1) -> {bulb}",
        ];

        for entry in GOOD_EXPR.iter() {
            assert!(
                Program::compile(entry, &env).is_ok(),
                "rejected {}",
                entry
            );
        }

        // Test proper compilations.

        let good_comp: &[(&str, Program)] = &[
            ("{switch} -> {bulb}", Program(Expr::Var(0), 0)),
            (
                "true -> {bulb}",
                Program(Expr::Lit(device::Value::Bool(true)), 0),
            ),
            (
                "false -> {bulb}",
                Program(Expr::Lit(device::Value::Bool(false)), 0),
            ),
            ("1 -> {bulb}", Program(Expr::Lit(device::Value::Int(1)), 0)),
            (
                "1. -> {bulb}",
                Program(Expr::Lit(device::Value::Flt(1.0)), 0),
            ),
            (
                "1.0 -> {bulb}",
                Program(Expr::Lit(device::Value::Flt(1.0)), 0),
            ),
            (
                "-1.0 -> {bulb}",
                Program(Expr::Lit(device::Value::Flt(-1.0)), 0),
            ),
            (
                "1.5 -> {bulb}",
                Program(Expr::Lit(device::Value::Flt(1.5)), 0),
            ),
            (
                "1.0e10 -> {bulb}",
                Program(Expr::Lit(device::Value::Flt(1.0e10)), 0),
            ),
            (
                "2.75e-10 -> {bulb}",
                Program(Expr::Lit(device::Value::Flt(2.75e-10)), 0),
            ),
            (
                "(((10))) -> {bulb}",
                Program(Expr::Lit(device::Value::Int(10)), 0),
            ),
            (
                "#123 -> {bulb}",
                Program(
                    Expr::Lit(device::Value::Color(device::ColorType::Rgba {
                        color: LinSrgba::new(0x11, 0x22, 0x33, 255),
                    })),
                    0,
                ),
            ),
            (
                "#1234 -> {bulb}",
                Program(
                    Expr::Lit(device::Value::Color(device::ColorType::Rgba {
                        color: LinSrgba::new(0x11, 0x22, 0x33, 0x44),
                    })),
                    0,
                ),
            ),
            (
                "#7f8081 -> {bulb}",
                Program(
                    Expr::Lit(device::Value::Color(device::ColorType::Rgba {
                        color: LinSrgba::new(127, 128, 129, 255),
                    })),
                    0,
                ),
            ),
            (
                "#7f808182 -> {bulb}",
                Program(
                    Expr::Lit(device::Value::Color(device::ColorType::Rgba {
                        color: LinSrgba::new(127, 128, 129, 130),
                    })),
                    0,
                ),
            ),
            (
                "#7F80A0 -> {bulb}",
                Program(
                    Expr::Lit(device::Value::Color(device::ColorType::Rgba {
                        color: LinSrgba::new(127, 128, 160, 255),
                    })),
                    0,
                ),
            ),
            (
                "#2700K -> {bulb}",
                Program(
                    Expr::Lit(device::Value::Color(device::ColorType::Ccta {
                        kelvin: 2700,
                        a: 255,
                    })),
                    0,
                ),
            ),
            (
                "#4000K@128 -> {bulb}",
                Program(
                    Expr::Lit(device::Value::Color(device::ColorType::Ccta {
                        kelvin: 4000,
                        a: 128,
                    })),
                    0,
                ),
            ),
            (
                "#6500K@50% -> {bulb}",
                Program(
                    Expr::Lit(device::Value::Color(device::ColorType::Ccta {
                        kelvin: 6500,
                        a: 127, // 50% of 255 = 127.5, rounded down to 127
                    })),
                    0,
                ),
            ),
            (
                "#3000K@100% -> {bulb}",
                Program(
                    Expr::Lit(device::Value::Color(device::ColorType::Ccta {
                        kelvin: 3000,
                        a: 255,
                    })),
                    0,
                ),
            ),
            (
                "if true then 1.0 else 0.0 end -> {bulb}",
                Program(
                    Expr::If(
                        Box::new(Expr::Lit(device::Value::Bool(true))),
                        Box::new(Expr::Lit(device::Value::Flt(1.0))),
                        Some(Box::new(Expr::Lit(device::Value::Flt(0.0)))),
                    ),
                    0,
                ),
            ),
            (
                "if 10.0 < 0.0 then 1.0 else 0.0 end -> {bulb}",
                Program(
                    Expr::If(
                        Box::new(Expr::Lt(
                            Box::new(Expr::Lit(device::Value::Flt(10.0))),
                            Box::new(Expr::Lit(device::Value::Flt(0.0))),
                        )),
                        Box::new(Expr::Lit(device::Value::Flt(1.0))),
                        Some(Box::new(Expr::Lit(device::Value::Flt(0.0)))),
                    ),
                    0,
                ),
            ),
            (
                "{on_time} > 10.0 -> {bulb}",
                Program(
                    Expr::Lt(
                        Box::new(Expr::Lit(device::Value::Flt(10.0))),
                        Box::new(Expr::Var(1)),
                    ),
                    0,
                ),
            ),
            (
                "4 + ({on_time} + 5) * 10 > 10.0 % 3 -> {bulb}",
                Program(
                    Expr::Lt(
                        Box::new(Expr::Rem(
                            Box::new(Expr::Lit(device::Value::Flt(10.0))),
                            Box::new(Expr::Lit(device::Value::Int(3))),
                        )),
                        Box::new(Expr::Add(
                            Box::new(Expr::Lit(device::Value::Int(4))),
                            Box::new(Expr::Mul(
                                Box::new(Expr::Add(
                                    Box::new(Expr::Var(1)),
                                    Box::new(Expr::Lit(device::Value::Int(5))),
                                )),
                                Box::new(Expr::Lit(device::Value::Int(10))),
                            )),
                        )),
                    ),
                    0,
                ),
            ),
            (
                "true and false or false and true -> {bulb}",
                Program(
                    Expr::Or(
                        Box::new(Expr::And(
                            Box::new(Expr::Lit(device::Value::Bool(true))),
                            Box::new(Expr::Lit(device::Value::Bool(false))),
                        )),
                        Box::new(Expr::And(
                            Box::new(Expr::Lit(device::Value::Bool(false))),
                            Box::new(Expr::Lit(device::Value::Bool(true))),
                        )),
                    ),
                    0,
                ),
            ),
            (
                "true and (5 < 7 or true) -> {bulb}",
                Program(
                    Expr::And(
                        Box::new(Expr::Lit(device::Value::Bool(true))),
                        Box::new(Expr::Or(
                            Box::new(Expr::Lt(
                                Box::new(Expr::Lit(device::Value::Int(5))),
                                Box::new(Expr::Lit(device::Value::Int(7))),
                            )),
                            Box::new(Expr::Lit(device::Value::Bool(true))),
                        )),
                    ),
                    0,
                ),
            ),
            (
                "\"Hello, world!\" -> {bulb}",
                Program(
                    Expr::Lit(device::Value::Str("Hello, world!".into())),
                    0,
                ),
            ),
        ];

        for entry in good_comp {
            assert_eq!(Program::compile(entry.0, &env).unwrap(), entry.1);
        }
    }

    #[test]
    fn test_eval_not_expr() {
        const TRUE: device::Value = device::Value::Bool(true);
        const FALSE: device::Value = device::Value::Bool(false);
        let time = Arc::new((chrono::Utc::now(), chrono::Local::now()));

        let test_data: &[(
            Expr,
            [Option<device::Value>; 1],
            Option<device::Value>,
        )] = &[
            // Test for uninitialized and initialized variables.
            (Expr::Not(Box::new(Expr::Var(0))), [None], None),
            (
                Expr::Not(Box::new(Expr::Var(0))),
                [Some(device::Value::Bool(true))],
                Some(device::Value::Bool(false)),
            ),
            // Test literal values.
            (Expr::Not(Box::new(Expr::Lit(FALSE))), [None], Some(TRUE)),
            (Expr::Not(Box::new(Expr::Lit(TRUE))), [None], Some(FALSE)),
            // Test incorrect types.
            (
                Expr::Not(Box::new(Expr::Lit(device::Value::Int(1)))),
                [None],
                None,
            ),
        ];

        for entry in test_data {
            assert_eq!(
                eval(&entry.0, &entry.1, &time, None),
                entry.2,
                "expression '{}' failed",
                &entry.0
            )
        }
    }

    #[test]
    fn test_eval_or_expr() {
        const TRUE: device::Value = device::Value::Bool(true);
        const FALSE: device::Value = device::Value::Bool(false);
        const ONE: device::Value = device::Value::Int(1);
        let time = Arc::new((chrono::Utc::now(), chrono::Local::now()));

        let test_data: &[(
            Expr,
            [Option<device::Value>; 2],
            Option<device::Value>,
        )] = &[
            // Test uninitialized and initialized variables.
            (
                Expr::Or(Box::new(Expr::Var(0)), Box::new(Expr::Var(1))),
                [Some(FALSE), Some(FALSE)],
                Some(FALSE),
            ),
            (
                Expr::Or(Box::new(Expr::Var(0)), Box::new(Expr::Var(1))),
                [Some(FALSE), Some(TRUE)],
                Some(TRUE),
            ),
            (
                Expr::Or(Box::new(Expr::Var(0)), Box::new(Expr::Var(1))),
                [Some(TRUE), Some(FALSE)],
                Some(TRUE),
            ),
            (
                Expr::Or(Box::new(Expr::Var(0)), Box::new(Expr::Var(1))),
                [Some(TRUE), None],
                Some(TRUE),
            ),
            (
                Expr::Or(Box::new(Expr::Var(0)), Box::new(Expr::Var(1))),
                [Some(FALSE), None],
                None,
            ),
            (
                Expr::Or(Box::new(Expr::Var(0)), Box::new(Expr::Var(1))),
                [None, Some(TRUE)],
                Some(TRUE),
            ),
            (
                Expr::Or(Box::new(Expr::Var(0)), Box::new(Expr::Var(1))),
                [None, Some(FALSE)],
                None,
            ),
            // Test literal values.
            (
                Expr::Or(
                    Box::new(Expr::Lit(FALSE)),
                    Box::new(Expr::Lit(FALSE)),
                ),
                [None, None],
                Some(FALSE),
            ),
            (
                Expr::Or(Box::new(Expr::Lit(TRUE)), Box::new(Expr::Lit(FALSE))),
                [None, None],
                Some(TRUE),
            ),
            (
                Expr::Or(Box::new(Expr::Lit(FALSE)), Box::new(Expr::Lit(TRUE))),
                [None, None],
                Some(TRUE),
            ),
            (
                Expr::Or(Box::new(Expr::Lit(TRUE)), Box::new(Expr::Lit(TRUE))),
                [None, None],
                Some(TRUE),
            ),
            // Test invalid types.
            (
                Expr::Or(Box::new(Expr::Lit(ONE)), Box::new(Expr::Lit(TRUE))),
                [None, None],
                None,
            ),
            (
                Expr::Or(Box::new(Expr::Lit(FALSE)), Box::new(Expr::Lit(ONE))),
                [None, None],
                None,
            ),
            // This is a loophole for expression errors. If the first
            // subexpression is `true`, we don't evaluate the second
            // so we won't catch type errors until the first
            // subexpression is `false`.
            (
                Expr::Or(Box::new(Expr::Lit(TRUE)), Box::new(Expr::Lit(ONE))),
                [None, None],
                Some(TRUE),
            ),
        ];

        for entry in test_data {
            assert_eq!(
                eval(&entry.0, &entry.1, &time, None),
                entry.2,
                "expression '{}' failed",
                &entry.0
            )
        }
    }

    #[test]
    fn test_eval_and_expr() {
        const TRUE: device::Value = device::Value::Bool(true);
        const FALSE: device::Value = device::Value::Bool(false);
        const ONE: device::Value = device::Value::Int(1);
        let time = Arc::new((chrono::Utc::now(), chrono::Local::now()));

        let test_data: &[(
            Expr,
            [Option<device::Value>; 2],
            Option<device::Value>,
        )] = &[
            // Test uninitialized and initialized variables.
            (
                Expr::And(Box::new(Expr::Var(0)), Box::new(Expr::Var(1))),
                [Some(FALSE), Some(FALSE)],
                Some(FALSE),
            ),
            (
                Expr::And(Box::new(Expr::Var(0)), Box::new(Expr::Var(1))),
                [Some(FALSE), Some(TRUE)],
                Some(FALSE),
            ),
            (
                Expr::And(Box::new(Expr::Var(0)), Box::new(Expr::Var(1))),
                [Some(TRUE), Some(FALSE)],
                Some(FALSE),
            ),
            (
                Expr::And(Box::new(Expr::Var(0)), Box::new(Expr::Var(1))),
                [Some(TRUE), Some(TRUE)],
                Some(TRUE),
            ),
            (
                Expr::And(Box::new(Expr::Var(0)), Box::new(Expr::Var(1))),
                [Some(TRUE), None],
                None,
            ),
            (
                Expr::And(Box::new(Expr::Var(0)), Box::new(Expr::Var(1))),
                [Some(FALSE), None],
                Some(FALSE),
            ),
            (
                Expr::And(Box::new(Expr::Var(0)), Box::new(Expr::Var(1))),
                [None, Some(TRUE)],
                None,
            ),
            (
                Expr::And(Box::new(Expr::Var(0)), Box::new(Expr::Var(1))),
                [None, Some(FALSE)],
                Some(FALSE),
            ),
            // Test literal values.
            (
                Expr::And(
                    Box::new(Expr::Lit(FALSE)),
                    Box::new(Expr::Lit(FALSE)),
                ),
                [None, None],
                Some(FALSE),
            ),
            (
                Expr::And(
                    Box::new(Expr::Lit(TRUE)),
                    Box::new(Expr::Lit(FALSE)),
                ),
                [None, None],
                Some(FALSE),
            ),
            (
                Expr::And(
                    Box::new(Expr::Lit(FALSE)),
                    Box::new(Expr::Lit(TRUE)),
                ),
                [None, None],
                Some(FALSE),
            ),
            (
                Expr::And(Box::new(Expr::Lit(TRUE)), Box::new(Expr::Lit(TRUE))),
                [None, None],
                Some(TRUE),
            ),
            (
                Expr::And(Box::new(Expr::Lit(ONE)), Box::new(Expr::Lit(TRUE))),
                [None, None],
                None,
            ),
            // This is a loophole for expression errors. If the first
            // subexpression is `false`, we don't evaluate the second
            // so we won't catch type errors until the first
            // subexpression is `true`.
            (
                Expr::And(Box::new(Expr::Lit(FALSE)), Box::new(Expr::Lit(ONE))),
                [None, None],
                Some(FALSE),
            ),
            (
                Expr::And(Box::new(Expr::Lit(TRUE)), Box::new(Expr::Lit(ONE))),
                [None, None],
                None,
            ),
        ];

        for entry in test_data {
            assert_eq!(
                eval(&entry.0, &entry.1, &time, None),
                entry.2,
                "expression '{}' failed",
                &entry.0
            )
        }
    }

    #[test]
    fn test_eval_eq_expr() {
        const TRUE: device::Value = device::Value::Bool(true);
        const FALSE: device::Value = device::Value::Bool(false);
        const ONE: device::Value = device::Value::Int(1);
        const TWO: device::Value = device::Value::Int(2);
        const FP_ONE: device::Value = device::Value::Flt(1.0);
        let time = Arc::new((chrono::Utc::now(), chrono::Local::now()));

        let test_data: &[(
            Expr,
            [Option<device::Value>; 2],
            Option<device::Value>,
        )] = &[
            (
                Expr::Eq(Box::new(Expr::Lit(ONE)), Box::new(Expr::Lit(ONE))),
                [None, None],
                Some(TRUE),
            ),
            (
                Expr::Eq(Box::new(Expr::Lit(ONE)), Box::new(Expr::Lit(TWO))),
                [None, None],
                Some(FALSE),
            ),
            (
                Expr::Eq(Box::new(Expr::Lit(ONE)), Box::new(Expr::Lit(FP_ONE))),
                [None, None],
                Some(TRUE),
            ),
            (
                Expr::Eq(Box::new(Expr::Lit(FP_ONE)), Box::new(Expr::Lit(ONE))),
                [None, None],
                Some(TRUE),
            ),
            (
                Expr::Eq(Box::new(Expr::Lit(ONE)), Box::new(Expr::Lit(FALSE))),
                [None, None],
                None,
            ),
            (
                Expr::Eq(
                    Box::new(Expr::Lit(device::Value::Str("same".into()))),
                    Box::new(Expr::Lit(device::Value::Str("same".into()))),
                ),
                [None, None],
                Some(TRUE),
            ),
            (
                Expr::Eq(
                    Box::new(Expr::Lit(device::Value::Str("same".into()))),
                    Box::new(Expr::Lit(device::Value::Str("not same".into()))),
                ),
                [None, None],
                Some(FALSE),
            ),
        ];

        for entry in test_data {
            assert_eq!(
                eval(&entry.0, &entry.1, &time, None),
                entry.2,
                "expression '{}' failed",
                &entry.0
            )
        }
    }

    #[test]
    fn test_eval_lt_expr() {
        const TRUE: device::Value = device::Value::Bool(true);
        const FALSE: device::Value = device::Value::Bool(false);
        const ONE: device::Value = device::Value::Int(1);
        const TWO: device::Value = device::Value::Int(2);
        const FP_ONE: device::Value = device::Value::Flt(1.0);
        let time = Arc::new((chrono::Utc::now(), chrono::Local::now()));

        let test_data: &[(
            Expr,
            [Option<device::Value>; 2],
            Option<device::Value>,
        )] = &[
            (
                Expr::Lt(Box::new(Expr::Lit(TWO)), Box::new(Expr::Lit(ONE))),
                [None, None],
                Some(FALSE),
            ),
            (
                Expr::Lt(Box::new(Expr::Lit(TWO)), Box::new(Expr::Lit(TWO))),
                [None, None],
                Some(FALSE),
            ),
            (
                Expr::Lt(Box::new(Expr::Lit(ONE)), Box::new(Expr::Lit(TWO))),
                [None, None],
                Some(TRUE),
            ),
            (
                Expr::Lt(Box::new(Expr::Lit(ONE)), Box::new(Expr::Lit(FALSE))),
                [None, None],
                None,
            ),
            (
                Expr::Lt(Box::new(Expr::Lit(ONE)), Box::new(Expr::Lit(FP_ONE))),
                [None, None],
                Some(FALSE),
            ),
            (
                Expr::Lt(Box::new(Expr::Lit(TWO)), Box::new(Expr::Lit(FP_ONE))),
                [None, None],
                Some(FALSE),
            ),
            (
                Expr::Lt(Box::new(Expr::Lit(FP_ONE)), Box::new(Expr::Lit(TWO))),
                [None, None],
                Some(TRUE),
            ),
            (
                Expr::Lt(
                    Box::new(Expr::Lit(device::Value::Str("abc".into()))),
                    Box::new(Expr::Lit(device::Value::Str("abc".into()))),
                ),
                [None, None],
                Some(FALSE),
            ),
            (
                Expr::Lt(
                    Box::new(Expr::Lit(device::Value::Str("abc".into()))),
                    Box::new(Expr::Lit(device::Value::Str("abcd".into()))),
                ),
                [None, None],
                Some(TRUE),
            ),
        ];

        for entry in test_data {
            assert_eq!(
                eval(&entry.0, &entry.1, &time, None),
                entry.2,
                "expression '{}' failed",
                &entry.0
            )
        }
    }

    #[test]
    fn test_eval_lteq_expr() {
        const TRUE: device::Value = device::Value::Bool(true);
        const FALSE: device::Value = device::Value::Bool(false);
        const ONE: device::Value = device::Value::Int(1);
        const TWO: device::Value = device::Value::Int(2);
        const FP_ONE: device::Value = device::Value::Flt(1.0);
        let time = Arc::new((chrono::Utc::now(), chrono::Local::now()));

        let test_data: &[(
            Expr,
            [Option<device::Value>; 2],
            Option<device::Value>,
        )] = &[
            (
                Expr::LtEq(Box::new(Expr::Lit(TWO)), Box::new(Expr::Lit(ONE))),
                [None, None],
                Some(FALSE),
            ),
            (
                Expr::LtEq(Box::new(Expr::Lit(TWO)), Box::new(Expr::Lit(TWO))),
                [None, None],
                Some(TRUE),
            ),
            (
                Expr::LtEq(Box::new(Expr::Lit(ONE)), Box::new(Expr::Lit(TWO))),
                [None, None],
                Some(TRUE),
            ),
            (
                Expr::LtEq(
                    Box::new(Expr::Lit(ONE)),
                    Box::new(Expr::Lit(FALSE)),
                ),
                [None, None],
                None,
            ),
            (
                Expr::LtEq(
                    Box::new(Expr::Lit(ONE)),
                    Box::new(Expr::Lit(FP_ONE)),
                ),
                [None, None],
                Some(TRUE),
            ),
            (
                Expr::LtEq(
                    Box::new(Expr::Lit(TWO)),
                    Box::new(Expr::Lit(FP_ONE)),
                ),
                [None, None],
                Some(FALSE),
            ),
            (
                Expr::LtEq(
                    Box::new(Expr::Lit(FP_ONE)),
                    Box::new(Expr::Lit(TWO)),
                ),
                [None, None],
                Some(TRUE),
            ),
            (
                Expr::LtEq(
                    Box::new(Expr::Lit(device::Value::Str("abcd".into()))),
                    Box::new(Expr::Lit(device::Value::Str("abc".into()))),
                ),
                [None, None],
                Some(FALSE),
            ),
            (
                Expr::LtEq(
                    Box::new(Expr::Lit(device::Value::Str("abc".into()))),
                    Box::new(Expr::Lit(device::Value::Str("abc".into()))),
                ),
                [None, None],
                Some(TRUE),
            ),
            (
                Expr::LtEq(
                    Box::new(Expr::Lit(device::Value::Str("abc".into()))),
                    Box::new(Expr::Lit(device::Value::Str("abcd".into()))),
                ),
                [None, None],
                Some(TRUE),
            ),
        ];

        for entry in test_data {
            assert_eq!(
                eval(&entry.0, &entry.1, &time, None),
                entry.2,
                "expression '{}' failed",
                &entry.0
            )
        }
    }

    #[test]
    fn test_eval_add_expr() {
        const TRUE: device::Value = device::Value::Bool(true);
        const FALSE: device::Value = device::Value::Bool(false);
        const ONE: device::Value = device::Value::Int(1);
        const TWO: device::Value = device::Value::Int(2);
        const FP_ONE: device::Value = device::Value::Flt(1.0);
        const FP_TWO: device::Value = device::Value::Flt(2.0);
        let time = Arc::new((chrono::Utc::now(), chrono::Local::now()));

        assert_eq!(
            eval(
                &Expr::Add(Box::new(Expr::Lit(TWO)), Box::new(Expr::Lit(ONE))),
                &[],
                &time,
                None
            ),
            Some(device::Value::Int(3))
        );
        assert_eq!(
            eval(
                &Expr::Add(Box::new(Expr::Lit(TRUE)), Box::new(Expr::Lit(ONE))),
                &[],
                &time,
                None
            ),
            Some(device::Value::Int(2))
        );
        assert_eq!(
            eval(
                &Expr::Add(
                    Box::new(Expr::Lit(ONE)),
                    Box::new(Expr::Lit(FALSE))
                ),
                &[],
                &time,
                None
            ),
            Some(device::Value::Int(1))
        );
        assert_eq!(
            eval(
                &Expr::Add(
                    Box::new(Expr::Lit(FP_TWO)),
                    Box::new(Expr::Lit(FP_ONE))
                ),
                &[],
                &time,
                None
            ),
            Some(device::Value::Flt(3.0))
        );
        assert_eq!(
            eval(
                &Expr::Add(
                    Box::new(Expr::Lit(TRUE)),
                    Box::new(Expr::Lit(FP_ONE))
                ),
                &[],
                &time,
                None
            ),
            Some(device::Value::Flt(2.0))
        );
        assert_eq!(
            eval(
                &Expr::Add(
                    Box::new(Expr::Lit(FP_ONE)),
                    Box::new(Expr::Lit(FALSE))
                ),
                &[],
                &time,
                None
            ),
            Some(device::Value::Flt(1.0))
        );
        assert_eq!(
            eval(
                &Expr::Add(
                    Box::new(Expr::Lit(FP_TWO)),
                    Box::new(Expr::Lit(ONE))
                ),
                &[],
                &time,
                None
            ),
            Some(device::Value::Flt(3.0))
        );
        assert_eq!(
            eval(
                &Expr::Add(
                    Box::new(Expr::Lit(TWO)),
                    Box::new(Expr::Lit(FP_ONE))
                ),
                &[],
                &time,
                None
            ),
            Some(device::Value::Flt(3.0))
        );
    }

    #[test]
    fn test_eval_sub_expr() {
        const TRUE: device::Value = device::Value::Bool(true);
        const FALSE: device::Value = device::Value::Bool(false);
        const ONE: device::Value = device::Value::Int(1);
        const TWO: device::Value = device::Value::Int(2);
        const FP_ONE: device::Value = device::Value::Flt(1.0);
        const FP_TWO: device::Value = device::Value::Flt(2.0);
        let time = Arc::new((chrono::Utc::now(), chrono::Local::now()));

        assert_eq!(
            eval(
                &Expr::Sub(Box::new(Expr::Lit(TWO)), Box::new(Expr::Lit(ONE))),
                &[],
                &time,
                None
            ),
            Some(device::Value::Int(1))
        );
        assert_eq!(
            eval(
                &Expr::Sub(Box::new(Expr::Lit(TRUE)), Box::new(Expr::Lit(ONE))),
                &[],
                &time,
                None
            ),
            Some(device::Value::Int(0))
        );
        assert_eq!(
            eval(
                &Expr::Sub(
                    Box::new(Expr::Lit(ONE)),
                    Box::new(Expr::Lit(FALSE))
                ),
                &[],
                &time,
                None
            ),
            Some(device::Value::Int(1))
        );
        assert_eq!(
            eval(
                &Expr::Sub(
                    Box::new(Expr::Lit(FP_TWO)),
                    Box::new(Expr::Lit(FP_ONE))
                ),
                &[],
                &time,
                None
            ),
            Some(device::Value::Flt(1.0))
        );
        assert_eq!(
            eval(
                &Expr::Sub(
                    Box::new(Expr::Lit(TRUE)),
                    Box::new(Expr::Lit(FP_ONE))
                ),
                &[],
                &time,
                None
            ),
            Some(device::Value::Flt(0.0))
        );
        assert_eq!(
            eval(
                &Expr::Sub(
                    Box::new(Expr::Lit(FP_ONE)),
                    Box::new(Expr::Lit(FALSE))
                ),
                &[],
                &time,
                None
            ),
            Some(device::Value::Flt(1.0))
        );
        assert_eq!(
            eval(
                &Expr::Sub(
                    Box::new(Expr::Lit(FP_TWO)),
                    Box::new(Expr::Lit(ONE))
                ),
                &[],
                &time,
                None
            ),
            Some(device::Value::Flt(1.0))
        );
        assert_eq!(
            eval(
                &Expr::Sub(
                    Box::new(Expr::Lit(TWO)),
                    Box::new(Expr::Lit(FP_ONE))
                ),
                &[],
                &time,
                None
            ),
            Some(device::Value::Flt(1.0))
        );
    }

    #[test]
    fn test_eval_mul_expr() {
        const TRUE: device::Value = device::Value::Bool(true);
        const FALSE: device::Value = device::Value::Bool(false);
        const ONE: device::Value = device::Value::Int(1);
        const TWO: device::Value = device::Value::Int(2);
        const FP_ONE: device::Value = device::Value::Flt(1.0);
        const FP_TWO: device::Value = device::Value::Flt(2.0);
        let time = Arc::new((chrono::Utc::now(), chrono::Local::now()));

        assert_eq!(
            eval(
                &Expr::Mul(Box::new(Expr::Lit(TWO)), Box::new(Expr::Lit(ONE))),
                &[],
                &time,
                None
            ),
            Some(device::Value::Int(2))
        );
        assert_eq!(
            eval(
                &Expr::Mul(Box::new(Expr::Lit(TRUE)), Box::new(Expr::Lit(ONE))),
                &[],
                &time,
                None
            ),
            Some(device::Value::Int(1))
        );
        assert_eq!(
            eval(
                &Expr::Mul(
                    Box::new(Expr::Lit(ONE)),
                    Box::new(Expr::Lit(FALSE))
                ),
                &[],
                &time,
                None
            ),
            Some(device::Value::Int(0))
        );
        assert_eq!(
            eval(
                &Expr::Mul(
                    Box::new(Expr::Lit(FP_TWO)),
                    Box::new(Expr::Lit(FP_ONE))
                ),
                &[],
                &time,
                None
            ),
            Some(device::Value::Flt(2.0))
        );
        assert_eq!(
            eval(
                &Expr::Mul(
                    Box::new(Expr::Lit(TRUE)),
                    Box::new(Expr::Lit(FP_ONE))
                ),
                &[],
                &time,
                None
            ),
            Some(device::Value::Flt(1.0))
        );
        assert_eq!(
            eval(
                &Expr::Mul(
                    Box::new(Expr::Lit(FP_ONE)),
                    Box::new(Expr::Lit(FALSE))
                ),
                &[],
                &time,
                None
            ),
            Some(device::Value::Flt(0.0))
        );
        assert_eq!(
            eval(
                &Expr::Mul(
                    Box::new(Expr::Lit(FP_TWO)),
                    Box::new(Expr::Lit(ONE))
                ),
                &[],
                &time,
                None
            ),
            Some(device::Value::Flt(2.0))
        );
        assert_eq!(
            eval(
                &Expr::Mul(
                    Box::new(Expr::Lit(TWO)),
                    Box::new(Expr::Lit(FP_ONE))
                ),
                &[],
                &time,
                None
            ),
            Some(device::Value::Flt(2.0))
        );
    }

    #[test]
    fn test_eval_div_expr() {
        const TRUE: device::Value = device::Value::Bool(true);
        const FALSE: device::Value = device::Value::Bool(false);
        const ZERO: device::Value = device::Value::Int(0);
        const ONE: device::Value = device::Value::Int(1);
        const TWO: device::Value = device::Value::Int(2);
        const FP_ZERO: device::Value = device::Value::Flt(0.0);
        const FP_ONE: device::Value = device::Value::Flt(1.0);
        const FP_TWO: device::Value = device::Value::Flt(2.0);
        let time = Arc::new((chrono::Utc::now(), chrono::Local::now()));

        assert_eq!(
            eval(
                &Expr::Div(Box::new(Expr::Lit(TWO)), Box::new(Expr::Lit(ONE))),
                &[],
                &time,
                None
            ),
            Some(device::Value::Int(2))
        );
        assert_eq!(
            eval(
                &Expr::Div(Box::new(Expr::Lit(TRUE)), Box::new(Expr::Lit(ONE))),
                &[],
                &time,
                None
            ),
            None
        );
        assert_eq!(
            eval(
                &Expr::Div(
                    Box::new(Expr::Lit(ONE)),
                    Box::new(Expr::Lit(FALSE))
                ),
                &[],
                &time,
                None
            ),
            None
        );
        assert_eq!(
            eval(
                &Expr::Div(
                    Box::new(Expr::Lit(FP_TWO)),
                    Box::new(Expr::Lit(FP_ONE))
                ),
                &[],
                &time,
                None
            ),
            Some(device::Value::Flt(2.0))
        );
        assert_eq!(
            eval(
                &Expr::Div(
                    Box::new(Expr::Lit(TRUE)),
                    Box::new(Expr::Lit(FP_ONE))
                ),
                &[],
                &time,
                None
            ),
            None
        );
        assert_eq!(
            eval(
                &Expr::Div(
                    Box::new(Expr::Lit(FP_ONE)),
                    Box::new(Expr::Lit(FALSE))
                ),
                &[],
                &time,
                None
            ),
            None
        );
        assert_eq!(
            eval(
                &Expr::Div(
                    Box::new(Expr::Lit(FP_TWO)),
                    Box::new(Expr::Lit(ONE))
                ),
                &[],
                &time,
                None
            ),
            Some(device::Value::Flt(2.0))
        );
        assert_eq!(
            eval(
                &Expr::Div(
                    Box::new(Expr::Lit(TWO)),
                    Box::new(Expr::Lit(FP_ONE))
                ),
                &[],
                &time,
                None
            ),
            Some(device::Value::Flt(2.0))
        );
        assert_eq!(
            eval(
                &Expr::Div(Box::new(Expr::Lit(TWO)), Box::new(Expr::Lit(ZERO))),
                &[],
                &time,
                None
            ),
            None
        );
        assert_eq!(
            eval(
                &Expr::Div(
                    Box::new(Expr::Lit(TWO)),
                    Box::new(Expr::Lit(FP_ZERO))
                ),
                &[],
                &time,
                None
            ),
            None
        );
        assert_eq!(
            eval(
                &Expr::Div(
                    Box::new(Expr::Lit(FP_TWO)),
                    Box::new(Expr::Lit(ZERO))
                ),
                &[],
                &time,
                None
            ),
            None
        );
        assert_eq!(
            eval(
                &Expr::Div(
                    Box::new(Expr::Lit(FP_TWO)),
                    Box::new(Expr::Lit(FP_ZERO))
                ),
                &[],
                &time,
                None
            ),
            None
        );
    }

    #[test]
    fn test_eval_rem_expr() {
        const TRUE: device::Value = device::Value::Bool(true);
        const FALSE: device::Value = device::Value::Bool(false);
        const ZERO: device::Value = device::Value::Int(0);
        const NEG_ONE: device::Value = device::Value::Int(-1);
        const ONE: device::Value = device::Value::Int(1);
        const TWO: device::Value = device::Value::Int(2);
        const FP_ZERO: device::Value = device::Value::Flt(0.0);
        const FP_ONE: device::Value = device::Value::Flt(1.0);
        const FP_TWO: device::Value = device::Value::Flt(2.0);
        let time = Arc::new((chrono::Utc::now(), chrono::Local::now()));

        assert_eq!(
            eval(
                &Expr::Rem(Box::new(Expr::Lit(ONE)), Box::new(Expr::Lit(TWO))),
                &[],
                &time,
                None
            ),
            Some(device::Value::Int(1))
        );
        assert_eq!(
            eval(
                &Expr::Rem(Box::new(Expr::Lit(TRUE)), Box::new(Expr::Lit(ONE))),
                &[],
                &time,
                None
            ),
            None
        );
        assert_eq!(
            eval(
                &Expr::Rem(
                    Box::new(Expr::Lit(ONE)),
                    Box::new(Expr::Lit(FALSE))
                ),
                &[],
                &time,
                None
            ),
            None
        );
        assert_eq!(
            eval(
                &Expr::Rem(
                    Box::new(Expr::Lit(FP_ONE)),
                    Box::new(Expr::Lit(FP_TWO))
                ),
                &[],
                &time,
                None
            ),
            Some(device::Value::Flt(1.0))
        );
        assert_eq!(
            eval(
                &Expr::Rem(
                    Box::new(Expr::Lit(TRUE)),
                    Box::new(Expr::Lit(FP_ONE))
                ),
                &[],
                &time,
                None
            ),
            None
        );
        assert_eq!(
            eval(
                &Expr::Rem(
                    Box::new(Expr::Lit(FP_ONE)),
                    Box::new(Expr::Lit(FALSE))
                ),
                &[],
                &time,
                None
            ),
            None
        );
        assert_eq!(
            eval(
                &Expr::Rem(
                    Box::new(Expr::Lit(FP_ONE)),
                    Box::new(Expr::Lit(TWO))
                ),
                &[],
                &time,
                None
            ),
            Some(device::Value::Flt(1.0))
        );
        assert_eq!(
            eval(
                &Expr::Rem(
                    Box::new(Expr::Lit(ONE)),
                    Box::new(Expr::Lit(FP_TWO))
                ),
                &[],
                &time,
                None
            ),
            Some(device::Value::Flt(1.0))
        );
        assert_eq!(
            eval(
                &Expr::Rem(Box::new(Expr::Lit(TWO)), Box::new(Expr::Lit(ZERO))),
                &[],
                &time,
                None
            ),
            None
        );
        assert_eq!(
            eval(
                &Expr::Rem(
                    Box::new(Expr::Lit(TWO)),
                    Box::new(Expr::Lit(FP_ZERO))
                ),
                &[],
                &time,
                None
            ),
            None
        );
        assert_eq!(
            eval(
                &Expr::Rem(
                    Box::new(Expr::Lit(FP_TWO)),
                    Box::new(Expr::Lit(ZERO))
                ),
                &[],
                &time,
                None
            ),
            None
        );
        assert_eq!(
            eval(
                &Expr::Rem(
                    Box::new(Expr::Lit(FP_TWO)),
                    Box::new(Expr::Lit(FP_ZERO))
                ),
                &[],
                &time,
                None
            ),
            None
        );
        assert_eq!(
            eval(
                &Expr::Rem(
                    Box::new(Expr::Lit(TWO)),
                    Box::new(Expr::Lit(NEG_ONE))
                ),
                &[],
                &time,
                None
            ),
            None
        );
    }

    #[test]
    fn test_eval_integer_overflow() {
        let time = Arc::new((chrono::Utc::now(), chrono::Local::now()));
        let expressions = [
            Expr::Add(
                Box::new(Expr::Lit(device::Value::Int(i32::MAX))),
                Box::new(Expr::Lit(device::Value::Int(1))),
            ),
            Expr::Sub(
                Box::new(Expr::Lit(device::Value::Int(i32::MIN))),
                Box::new(Expr::Lit(device::Value::Int(1))),
            ),
            Expr::Mul(
                Box::new(Expr::Lit(device::Value::Int(i32::MAX))),
                Box::new(Expr::Lit(device::Value::Int(2))),
            ),
            Expr::Div(
                Box::new(Expr::Lit(device::Value::Int(i32::MIN))),
                Box::new(Expr::Lit(device::Value::Int(-1))),
            ),
        ];

        for expression in expressions {
            assert_eq!(eval(&expression, &[], &time, None), None);
        }
    }

    #[test]
    fn test_eval() {
        const FALSE: device::Value = device::Value::Bool(false);
        let time = Arc::new((chrono::Utc::now(), chrono::Local::now()));

        assert_eq!(eval(&Expr::Lit(FALSE), &[], &time, None), Some(FALSE));
    }

    // This function tests the optimizations that can be done on an
    // expression.

    #[test]
    fn test_not_optimizer() {
        assert_eq!(
            optimize(Expr::Not(Box::new(Expr::Lit(device::Value::Bool(true))))),
            Expr::Lit(device::Value::Bool(false))
        );
        assert_eq!(
            optimize(Expr::Not(Box::new(Expr::Lit(device::Value::Bool(
                false
            ))))),
            Expr::Lit(device::Value::Bool(true))
        );
        assert_eq!(
            optimize(Expr::Not(Box::new(Expr::Not(Box::new(Expr::Lit(
                device::Value::Bool(true)
            )))))),
            Expr::Lit(device::Value::Bool(true))
        );
        assert_eq!(
            optimize(Expr::Not(Box::new(Expr::Not(Box::new(Expr::Not(
                Box::new(Expr::Lit(device::Value::Bool(true)))
            )))))),
            Expr::Lit(device::Value::Bool(false))
        );
        assert_eq!(
            optimize(Expr::Not(Box::new(Expr::Not(Box::new(Expr::Not(
                Box::new(Expr::Not(Box::new(Expr::Lit(device::Value::Bool(
                    true
                )))))
            )))))),
            Expr::Lit(device::Value::Bool(true))
        );
    }

    #[test]
    fn test_and_optimizer() {
        assert_eq!(
            optimize(Expr::And(
                Box::new(Expr::Lit(device::Value::Bool(false))),
                Box::new(Expr::Lit(device::Value::Bool(false)))
            )),
            Expr::Lit(device::Value::Bool(false))
        );
        assert_eq!(
            optimize(Expr::And(
                Box::new(Expr::Lit(device::Value::Bool(false))),
                Box::new(Expr::Lit(device::Value::Bool(true)))
            )),
            Expr::Lit(device::Value::Bool(false))
        );
        assert_eq!(
            optimize(Expr::And(
                Box::new(Expr::Lit(device::Value::Bool(false))),
                Box::new(Expr::Lit(device::Value::Str("test".into())))
            )),
            Expr::Lit(device::Value::Bool(false))
        );
        assert_eq!(
            optimize(Expr::And(
                Box::new(Expr::Lit(device::Value::Bool(true))),
                Box::new(Expr::Lit(device::Value::Bool(false)))
            )),
            Expr::Lit(device::Value::Bool(false))
        );
        assert_eq!(
            optimize(Expr::And(
                Box::new(Expr::Lit(device::Value::Bool(true))),
                Box::new(Expr::Lit(device::Value::Bool(true)))
            )),
            Expr::Lit(device::Value::Bool(true))
        );
        assert_eq!(
            optimize(Expr::And(
                Box::new(Expr::Lit(device::Value::Bool(true))),
                Box::new(Expr::Lit(device::Value::Str("test".into())))
            )),
            Expr::Lit(device::Value::Str("test".into()))
        );

        assert_eq!(
            optimize(Expr::And(
                Box::new(Expr::Lit(device::Value::Bool(true))),
                Box::new(Expr::And(
                    Box::new(Expr::Lit(device::Value::Bool(true))),
                    Box::new(Expr::Lit(device::Value::Bool(true)))
                ))
            )),
            Expr::Lit(device::Value::Bool(true))
        );
        assert_eq!(
            optimize(Expr::And(
                Box::new(Expr::And(
                    Box::new(Expr::Lit(device::Value::Bool(true))),
                    Box::new(Expr::Lit(device::Value::Bool(true)))
                )),
                Box::new(Expr::Lit(device::Value::Bool(true)))
            )),
            Expr::Lit(device::Value::Bool(true))
        );

        assert_eq!(
            optimize(Expr::And(
                Box::new(Expr::Lit(device::Value::Bool(true))),
                Box::new(Expr::And(
                    Box::new(Expr::Lit(device::Value::Bool(true))),
                    Box::new(Expr::Lit(device::Value::Bool(false)))
                ))
            )),
            Expr::Lit(device::Value::Bool(false))
        );
        assert_eq!(
            optimize(Expr::And(
                Box::new(Expr::And(
                    Box::new(Expr::Lit(device::Value::Bool(true))),
                    Box::new(Expr::Lit(device::Value::Bool(true)))
                )),
                Box::new(Expr::Lit(device::Value::Bool(false)))
            )),
            Expr::Lit(device::Value::Bool(false))
        );
    }

    #[test]
    fn test_or_optimizer() {
        assert_eq!(
            optimize(Expr::Or(
                Box::new(Expr::Lit(device::Value::Bool(false))),
                Box::new(Expr::Lit(device::Value::Bool(false)))
            )),
            Expr::Lit(device::Value::Bool(false))
        );
        assert_eq!(
            optimize(Expr::Or(
                Box::new(Expr::Lit(device::Value::Bool(false))),
                Box::new(Expr::Lit(device::Value::Bool(true)))
            )),
            Expr::Lit(device::Value::Bool(true))
        );
        assert_eq!(
            optimize(Expr::Or(
                Box::new(Expr::Lit(device::Value::Bool(false))),
                Box::new(Expr::Lit(device::Value::Str("test".into())))
            )),
            Expr::Lit(device::Value::Str("test".into()))
        );
        assert_eq!(
            optimize(Expr::Or(
                Box::new(Expr::Lit(device::Value::Bool(true))),
                Box::new(Expr::Lit(device::Value::Bool(false)))
            )),
            Expr::Lit(device::Value::Bool(true))
        );
        assert_eq!(
            optimize(Expr::Or(
                Box::new(Expr::Lit(device::Value::Bool(true))),
                Box::new(Expr::Lit(device::Value::Bool(true)))
            )),
            Expr::Lit(device::Value::Bool(true))
        );
        assert_eq!(
            optimize(Expr::Or(
                Box::new(Expr::Lit(device::Value::Bool(true))),
                Box::new(Expr::Lit(device::Value::Str("test".into())))
            )),
            Expr::Lit(device::Value::Bool(true))
        );

        assert_eq!(
            optimize(Expr::Or(
                Box::new(Expr::Lit(device::Value::Bool(true))),
                Box::new(Expr::Or(
                    Box::new(Expr::Lit(device::Value::Bool(true))),
                    Box::new(Expr::Lit(device::Value::Bool(true)))
                ))
            )),
            Expr::Lit(device::Value::Bool(true))
        );
        assert_eq!(
            optimize(Expr::Or(
                Box::new(Expr::Or(
                    Box::new(Expr::Lit(device::Value::Bool(true))),
                    Box::new(Expr::Lit(device::Value::Bool(true)))
                )),
                Box::new(Expr::Lit(device::Value::Bool(true)))
            )),
            Expr::Lit(device::Value::Bool(true))
        );

        assert_eq!(
            optimize(Expr::Or(
                Box::new(Expr::Lit(device::Value::Bool(true))),
                Box::new(Expr::Or(
                    Box::new(Expr::Lit(device::Value::Bool(true))),
                    Box::new(Expr::Lit(device::Value::Bool(false)))
                ))
            )),
            Expr::Lit(device::Value::Bool(true))
        );
        assert_eq!(
            optimize(Expr::Or(
                Box::new(Expr::Or(
                    Box::new(Expr::Lit(device::Value::Bool(true))),
                    Box::new(Expr::Lit(device::Value::Bool(true)))
                )),
                Box::new(Expr::Lit(device::Value::Bool(false)))
            )),
            Expr::Lit(device::Value::Bool(true))
        );
        assert_eq!(
            optimize(Expr::Or(
                Box::new(Expr::Or(
                    Box::new(Expr::Lit(device::Value::Bool(false))),
                    Box::new(Expr::Lit(device::Value::Bool(false)))
                )),
                Box::new(Expr::Lit(device::Value::Bool(false)))
            )),
            Expr::Lit(device::Value::Bool(false))
        );
    }

    #[test]
    fn test_if_optimizer() {
        assert_eq!(
            optimize(Expr::If(
                Box::new(Expr::Lit(device::Value::Bool(true))),
                Box::new(Expr::Lit(device::Value::Flt(1.0))),
                Some(Box::new(Expr::Lit(device::Value::Flt(2.0))))
            )),
            Expr::Lit(device::Value::Flt(1.0))
        );

        assert_eq!(
            optimize(Expr::If(
                Box::new(Expr::Lit(device::Value::Bool(false))),
                Box::new(Expr::Lit(device::Value::Flt(1.0))),
                Some(Box::new(Expr::Lit(device::Value::Flt(2.0))))
            )),
            Expr::Lit(device::Value::Flt(2.0))
        );

        assert_eq!(
            optimize(Expr::If(
                Box::new(Expr::Lit(device::Value::Bool(true))),
                Box::new(Expr::Lit(device::Value::Flt(1.0))),
                None
            )),
            Expr::Lit(device::Value::Flt(1.0))
        );

        assert_eq!(
            optimize(Expr::If(
                Box::new(Expr::Lit(device::Value::Bool(false))),
                Box::new(Expr::Lit(device::Value::Flt(1.0))),
                None
            )),
            Expr::Nothing
        );

        assert_eq!(
            optimize(Expr::If(
                Box::new(Expr::Nothing),
                Box::new(Expr::Lit(device::Value::Flt(1.0))),
                None
            )),
            Expr::Nothing
        );

        assert_eq!(
            optimize(Expr::If(
                Box::new(Expr::Nothing),
                Box::new(Expr::Lit(device::Value::Flt(1.0))),
                Some(Box::new(Expr::Lit(device::Value::Flt(2.0))))
            )),
            Expr::Nothing
        );
    }

    #[test]
    fn test_literal_optimizer() {
        assert_eq!(
            optimize(Expr::Add(
                Box::new(Expr::Lit(device::Value::Flt(2.0))),
                Box::new(Expr::Lit(device::Value::Flt(1.0)))
            )),
            Expr::Lit(device::Value::Flt(3.0))
        );
        assert_eq!(
            optimize(Expr::Add(
                Box::new(Expr::Lit(device::Value::Flt(0.0))),
                Box::new(Expr::Var(0))
            )),
            Expr::Var(0)
        );
        assert_eq!(
            optimize(Expr::Add(
                Box::new(Expr::Var(0)),
                Box::new(Expr::Lit(device::Value::Flt(0.0)))
            )),
            Expr::Var(0)
        );

        assert_eq!(
            optimize(Expr::Sub(
                Box::new(Expr::Lit(device::Value::Int(10))),
                Box::new(Expr::Lit(device::Value::Int(6)))
            )),
            Expr::Lit(device::Value::Int(4))
        );
        assert_eq!(
            optimize(Expr::Sub(
                Box::new(Expr::Var(0)),
                Box::new(Expr::Lit(device::Value::Int(0)))
            )),
            Expr::Var(0)
        );

        assert_eq!(
            optimize(Expr::Mul(
                Box::new(Expr::Lit(device::Value::Int(10))),
                Box::new(Expr::Lit(device::Value::Int(6)))
            )),
            Expr::Lit(device::Value::Int(60))
        );
        assert_eq!(
            optimize(Expr::Mul(
                Box::new(Expr::Var(0)),
                Box::new(Expr::Lit(device::Value::Int(0)))
            )),
            Expr::Lit(device::Value::Int(0))
        );
        assert_eq!(
            optimize(Expr::Mul(
                Box::new(Expr::Lit(device::Value::Int(0))),
                Box::new(Expr::Var(0))
            )),
            Expr::Lit(device::Value::Int(0))
        );
        assert_eq!(
            optimize(Expr::Mul(
                Box::new(Expr::Var(0)),
                Box::new(Expr::Lit(device::Value::Int(1)))
            )),
            Expr::Var(0)
        );
        assert_eq!(
            optimize(Expr::Mul(
                Box::new(Expr::Lit(device::Value::Int(1))),
                Box::new(Expr::Var(0))
            )),
            Expr::Var(0)
        );

        assert_eq!(
            optimize(Expr::Div(
                Box::new(Expr::Lit(device::Value::Int(12))),
                Box::new(Expr::Lit(device::Value::Int(6)))
            )),
            Expr::Lit(device::Value::Int(2))
        );
        assert_eq!(
            optimize(Expr::Div(
                Box::new(Expr::Var(0)),
                Box::new(Expr::Lit(device::Value::Int(0)))
            )),
            Expr::Nothing
        );
        assert_eq!(
            optimize(Expr::Div(
                Box::new(Expr::Lit(device::Value::Int(0))),
                Box::new(Expr::Var(0))
            )),
            Expr::Lit(device::Value::Int(0))
        );
        assert_eq!(
            optimize(Expr::Div(
                Box::new(Expr::Var(0)),
                Box::new(Expr::Lit(device::Value::Int(1)))
            )),
            Expr::Var(0)
        );

        assert_eq!(
            optimize(Expr::Rem(
                Box::new(Expr::Lit(device::Value::Int(13))),
                Box::new(Expr::Lit(device::Value::Int(6)))
            )),
            Expr::Lit(device::Value::Int(1))
        );

        assert_eq!(
            optimize(Expr::Lt(
                Box::new(Expr::Lit(device::Value::Int(6))),
                Box::new(Expr::Lit(device::Value::Int(12)))
            )),
            Expr::Lit(device::Value::Bool(true))
        );

        assert_eq!(
            optimize(Expr::Eq(
                Box::new(Expr::Lit(device::Value::Int(6))),
                Box::new(Expr::Lit(device::Value::Int(12)))
            )),
            Expr::Lit(device::Value::Bool(false))
        );

        assert_eq!(
            optimize(Expr::LtEq(
                Box::new(Expr::Lit(device::Value::Int(6))),
                Box::new(Expr::Lit(device::Value::Int(12)))
            )),
            Expr::Lit(device::Value::Bool(true))
        );
        assert_eq!(
            optimize(Expr::LtEq(
                Box::new(Expr::Lit(device::Value::Int(12))),
                Box::new(Expr::Lit(device::Value::Int(12)))
            )),
            Expr::Lit(device::Value::Bool(true))
        );
        assert_eq!(
            optimize(Expr::LtEq(
                Box::new(Expr::Lit(device::Value::Int(13))),
                Box::new(Expr::Lit(device::Value::Int(12)))
            )),
            Expr::Lit(device::Value::Bool(false))
        );
    }

    #[test]
    fn test_optimizer_preserves_overflowing_expression() {
        let expression = Expr::Div(
            Box::new(Expr::Lit(device::Value::Int(i32::MIN))),
            Box::new(Expr::Lit(device::Value::Int(-1))),
        );

        assert_eq!(optimize(expression.clone()), expression);
    }

    #[test]
    fn test_to_string() {
        let env: Env = (
            &[String::from("a"), String::from("b")],
            &[String::from("b"), String::from("c")],
        );

        const TESTS: &[(&str, &str)] = &[
            ("{a} -> {b}", "inp[0] -> out[0]"),
            ("true -> {b}", "true -> out[0]"),
            ("not true -> {b}", "not true -> out[0]"),
            ("{a} and {b} -> {c}", "inp[0] and inp[1] -> out[1]"),
            ("{a} or {b} -> {c}", "inp[0] or inp[1] -> out[1]"),
            (
                "{a} and {b} or true -> {c}",
                "inp[0] and inp[1] or true -> out[1]",
            ),
            (
                "{a} and ({b} or true) -> {c}",
                "inp[0] and (inp[1] or true) -> out[1]",
            ),
            ("{a} = {b} -> {c}", "inp[0] = inp[1] -> out[1]"),
            ("{a} < {b} -> {c}", "inp[0] < inp[1] -> out[1]"),
            ("{a} <= {b} -> {c}", "inp[0] <= inp[1] -> out[1]"),
            ("{a} + {b} -> {c}", "inp[0] + inp[1] -> out[1]"),
            (
                "{a} + {b} + {b} -> {c}",
                "inp[0] + inp[1] + inp[1] -> out[1]",
            ),
            (
                "{a} - ({b} - {a}) -> {c}",
                "inp[0] - (inp[1] - inp[0]) -> out[1]",
            ),
            (
                "({a} - {b}) - {a} -> {c}",
                "inp[0] - inp[1] - inp[0] -> out[1]",
            ),
            (
                "{a} / ({b} * {a}) -> {c}",
                "inp[0] / (inp[1] * inp[0]) -> out[1]",
            ),
            ("-{a} -> {c}", "0 - inp[0] -> out[1]"),
            ("{a} - {b} -> {c}", "inp[0] - inp[1] -> out[1]"),
            ("{a} * {b} -> {c}", "inp[0] * inp[1] -> out[1]"),
            ("{a} / {b} -> {c}", "inp[0] / inp[1] -> out[1]"),
            ("{a} % {b} -> {c}", "inp[0] % inp[1] -> out[1]"),
            (
                "{a} * 3 + {b} > 4 -> {c}",
                "4 < inp[0] * 3 + inp[1] -> out[1]",
            ),
            (
                "{a} * (3 + {b}) > 4 -> {c}",
                "4 < inp[0] * (3 + inp[1]) -> out[1]",
            ),
            ("{utc:second} -> {c}", "{utc:second} -> out[1]"),
            ("{utc:minute} -> {c}", "{utc:minute} -> out[1]"),
            ("{utc:hour} -> {c}", "{utc:hour} -> out[1]"),
            ("{utc:day} -> {c}", "{utc:day} -> out[1]"),
            ("{utc:month} -> {c}", "{utc:month} -> out[1]"),
            ("{utc:EOM} -> {c}", "{utc:EOM} -> out[1]"),
            ("{utc:SOM} -> {c}", "{utc:SOM} -> out[1]"),
            ("{utc:year} -> {c}", "{utc:year} -> out[1]"),
            ("{utc:DOW} -> {c}", "{utc:DOW} -> out[1]"),
            ("{utc:DOY} -> {c}", "{utc:DOY} -> out[1]"),
            ("{local:second} -> {c}", "{local:second} -> out[1]"),
            ("{local:minute} -> {c}", "{local:minute} -> out[1]"),
            ("{local:hour} -> {c}", "{local:hour} -> out[1]"),
            ("{local:day} -> {c}", "{local:day} -> out[1]"),
            ("{local:month} -> {c}", "{local:month} -> out[1]"),
            ("{local:EOM} -> {c}", "{local:EOM} -> out[1]"),
            ("{local:SOM} -> {c}", "{local:SOM} -> out[1]"),
            ("{local:year} -> {c}", "{local:year} -> out[1]"),
            ("{local:DOW} -> {c}", "{local:DOW} -> out[1]"),
            ("{local:DOY} -> {c}", "{local:DOY} -> out[1]"),
            (
                "if {a} then true else false end -> {c}",
                "if inp[0] then true else false end -> out[1]",
            ),
            (
                "if ({a} > 0.0) then (5 + 3) else false end -> {c}",
                "if 0.0 < inp[0] then 5 + 3 else false end -> out[1]",
            ),
            ("1.0 -> {c}", "1.0 -> out[1]"),
            ("#ff8000 -> {c}", "#ff8000 -> out[1]"),
            ("#ff800080 -> {c}", "#ff800080 -> out[1]"),
            ("#2700K -> {c}", "#2700K -> out[1]"),
            ("#4000K@128 -> {c}", "#4000K@128 -> out[1]"),
        ];

        for (in_val, out_val) in TESTS {
            match Program::compile(in_val, &env) {
                Ok(prog) => assert_eq!(
                    prog.to_string(),
                    *out_val,
                    "failed on: {}",
                    in_val
                ),
                Err(e) => panic!("{}", &e),
            }
        }
    }

    // Converts the expression to a string and parses it. The `Display`
    // impl prints variables as `inp[N]`, which isn't valid syntax, so
    // they're mapped back to the names used in the environment.

    fn reparse(expr: &Expr) -> Expr {
        let env: Env = (
            &[String::from("a"), String::from("b")],
            &[String::from("c")],
        );
        let text = expr
            .to_string()
            .replace("inp[0]", "{a}")
            .replace("inp[1]", "{b}");

        match Program::compile(&format!("{} -> {{c}}", &text), &env) {
            Ok(Program(expr, _)) => expr,
            Err(e) => panic!("couldn't reparse '{}': {}", &text, &e),
        }
    }

    // Parse each source string. Converting the resulting expression to
    // a string and parsing that must yield the same expression.

    #[test]
    fn test_round_trip_parsed() {
        const SOURCES: &[&str] = &[
            "{a}",
            "true",
            "false",
            "0",
            "42",
            "-42",
            "-2147483648",
            "2147483647",
            "1.0",
            "-1.5",
            "0.1",
            ".5",
            "1e3",
            "1e21",
            "2.75e-10",
            "123456789.0",
            "\"\"",
            "\"Hello, world!\"",
            "#123",
            "#1234",
            "#7f8081",
            "#7f808182",
            "#red",
            "#AliceBlue",
            "#2000K",
            "#6500K",
            "#4000K@0",
            "#4000K@128",
            "#4000K@50%",
            "{utc:second}",
            "{utc:minute}",
            "{utc:hour}",
            "{utc:day}",
            "{utc:month}",
            "{utc:year}",
            "{utc:DOW}",
            "{utc:DOY}",
            "{utc:SOM}",
            "{utc:EOM}",
            "{utc:LY}",
            "{local:second}",
            "{local:minute}",
            "{local:hour}",
            "{local:day}",
            "{local:month}",
            "{local:year}",
            "{local:DOW}",
            "{local:DOY}",
            "{local:SOM}",
            "{local:EOM}",
            "{local:LY}",
            "{solar:alt}",
            "{solar:az}",
            "{solar:ra}",
            "{solar:dec}",
            // Boolean operators and their grouping
            "not {a}",
            "not not {a}",
            "not ({a} = {b})",
            "(not {a}) = {b}",
            "{a} and {b}",
            "{a} or {b}",
            "{a} and {b} and true",
            "({a} and {b}) and true",
            "{a} or {b} or true",
            "({a} or {b}) or true",
            "{a} or {b} and true",
            "({a} or {b}) and true",
            "{a} and {b} or true",
            "{a} and ({b} or true)",
            "not ({a} and {b})",
            // Comparisons
            "{a} = {b}",
            "{a} <> {b}",
            "{a} < {b}",
            "{a} <= {b}",
            "{a} > {b}",
            "{a} >= {b}",
            "({a} = {b}) = true",
            "true = ({a} = {b})",
            "({a} < {b}) = ({b} < {a})",
            "({a} and {b}) = ({b} or {a})",
            "{a} + 1 < {b} * 2",
            // Arithmetic and unary minus
            "{a} + {b}",
            "{a} - {b}",
            "{a} * {b}",
            "{a} / {b}",
            "{a} % {b}",
            "{a} - {b} - 1",
            "{a} - ({b} - 1)",
            "{a} + {b} + 1",
            "{a} + ({b} + 1)",
            "{a} * {b} * 2",
            "{a} * ({b} * 2)",
            "{a} / {b} / 2",
            "{a} / ({b} / 2)",
            "{a} % {b} % 2",
            "{a} % ({b} % 2)",
            "{a} - {b} + 1",
            "{a} - ({b} + 1)",
            "{a} / {b} * 2",
            "{a} / ({b} * 2)",
            "({a} + {b}) * 2",
            "{a} + {b} * 2",
            "1 - 2 * 3 - 4",
            "-{a}",
            "-({a} + {b})",
            "- -{a}",
            "{a} - -{b}",
            "-{a} * {b}",
            "-(1 + 2)",
            "{a} * -1",
            "{a} - -1.5",
            "-{a} - -{b}",
            "not -{a}",
            // Conditionals and functions
            "if {a} then {b} end",
            "if {a} then {b} else 1 end",
            "if {a} then if {b} then 1 else 2 end else 3 end",
            "if {a} then 1 else if {b} then 2 else 3 end end",
            "if if {a} then {b} else true end then 1 else 2 end",
            "1 + if {a} then 1 else 2 end",
            "(if {a} then 1 else 2 end) * 3",
            "not if {a} then true else false end",
            "if {a} and {b} or {a} then {a} + 1 else {b} * 2 end",
            "coalesce({a})",
            "coalesce({a}, {b}, 1)",
            "coalesce(if {a} then 1 end, {b} + 1, 2)",
            "blend(#fff)",
            "blend({a}, #ff000080, #2700K@50%)",
            "with_alpha({a}, 0.5)",
            "with_alpha(#fff, {a} / 100.0)",
            "with_alpha(if {a} then #fff else #000 end, 1)",
            "brightness({a})",
            "brightness(with_alpha(#fff, 0.5))",
            "brightness(coalesce({a}, #fff))",
            "brightness({a}) + 1.0",
        ];

        for src in SOURCES {
            let expr = to_expr(src);

            assert_eq!(
                reparse(&expr),
                expr,
                "'{}' became '{}' which parses differently",
                src,
                &expr
            );
        }
    }

    // These trees are built by hand to cover shapes that need
    // parentheses to survive (same-precedence operands, `and`/`or`
    // mixes, nested conditionals) and extreme literals. The `Display`
    // impl must print them in a way that parses back into the same
    // tree.

    #[test]
    fn test_round_trip_constructed() {
        fn bx(e: Expr) -> Box<Expr> {
            Box::new(e)
        }
        fn int(v: i32) -> Expr {
            Expr::Lit(device::Value::Int(v))
        }
        fn flt(v: f64) -> Expr {
            Expr::Lit(device::Value::Flt(v))
        }

        let a = || Expr::Var(0);
        let b = || Expr::Var(1);

        let exprs = vec![
            Expr::Or(bx(Expr::Or(bx(a()), bx(b()))), bx(a())),
            Expr::Or(bx(a()), bx(Expr::Or(bx(b()), bx(a())))),
            Expr::And(bx(Expr::And(bx(a()), bx(b()))), bx(a())),
            Expr::And(bx(Expr::Or(bx(a()), bx(b()))), bx(a())),
            Expr::Or(bx(Expr::And(bx(a()), bx(b()))), bx(a())),
            Expr::Eq(bx(Expr::Eq(bx(a()), bx(b()))), bx(a())),
            Expr::Eq(bx(a()), bx(Expr::Eq(bx(a()), bx(b())))),
            Expr::Lt(bx(Expr::Lt(bx(a()), bx(b()))), bx(a())),
            Expr::LtEq(bx(a()), bx(Expr::LtEq(bx(a()), bx(b())))),
            Expr::Lt(
                bx(Expr::Eq(bx(a()), bx(b()))),
                bx(Expr::LtEq(bx(b()), bx(a()))),
            ),
            Expr::Not(bx(Expr::Eq(bx(a()), bx(b())))),
            Expr::Not(bx(Expr::Lt(bx(a()), bx(b())))),
            Expr::Not(bx(Expr::Not(bx(a())))),
            Expr::Not(bx(Expr::And(bx(a()), bx(b())))),
            Expr::Sub(bx(Expr::Sub(bx(a()), bx(b()))), bx(a())),
            Expr::Sub(bx(a()), bx(Expr::Sub(bx(b()), bx(a())))),
            Expr::Sub(bx(a()), bx(Expr::Add(bx(b()), bx(a())))),
            Expr::Add(bx(a()), bx(Expr::Sub(bx(b()), bx(a())))),
            Expr::Mul(bx(a()), bx(Expr::Mul(bx(b()), bx(a())))),
            Expr::Div(bx(a()), bx(Expr::Div(bx(b()), bx(a())))),
            Expr::Rem(bx(a()), bx(Expr::Mul(bx(b()), bx(a())))),
            Expr::Mul(bx(Expr::Add(bx(a()), bx(b()))), bx(a())),
            Expr::Add(bx(a()), bx(Expr::Mul(bx(b()), bx(a())))),
            Expr::Add(
                bx(Expr::If(bx(a()), bx(b()), None)),
                bx(Expr::If(bx(a()), bx(b()), Some(bx(a())))),
            ),
            Expr::If(
                bx(Expr::If(bx(a()), bx(b()), None)),
                bx(Expr::Or(bx(a()), bx(b()))),
                Some(bx(Expr::If(bx(a()), bx(b()), None))),
            ),
            Expr::Not(bx(Expr::If(bx(a()), bx(b()), None))),
            // Negative literals and subtraction from zero
            Expr::Sub(bx(int(0)), bx(a())),
            Expr::Sub(bx(int(0)), bx(Expr::Add(bx(a()), bx(b())))),
            Expr::Sub(bx(a()), bx(int(-1))),
            Expr::Mul(bx(int(-1)), bx(a())),
            Expr::Mul(bx(a()), bx(flt(-1.5))),
            Expr::Not(bx(int(-1))),
            Expr::Lit(device::Value::Int(i32::MIN)),
            Expr::Lit(device::Value::Int(i32::MAX)),
            // Floats that print without a decimal point or with an exponent
            flt(0.0),
            flt(1.0),
            flt(-1.0),
            flt(1e21),
            flt(-1e21),
            flt(1.5e-7),
            flt(f64::MAX),
            flt(f64::MIN_POSITIVE),
            flt(0.1 + 0.2),
            // Strings and colors
            Expr::Lit(device::Value::Str("".into())),
            Expr::Lit(device::Value::Str("a b # {c} -> d".into())),
            Expr::Lit(device::Value::Color(device::ColorType::Rgba {
                color: LinSrgba::new(0, 0, 0, 0),
            })),
            Expr::Lit(device::Value::Color(device::ColorType::Rgba {
                color: LinSrgba::new(1, 2, 3, 254),
            })),
            Expr::Lit(device::Value::Color(device::ColorType::Rgba {
                color: LinSrgba::new(255, 255, 255, 255),
            })),
            Expr::Lit(device::Value::Color(device::ColorType::Ccta {
                kelvin: 2000,
                a: 0,
            })),
            Expr::Lit(device::Value::Color(device::ColorType::Ccta {
                kelvin: 4000,
                a: 254,
            })),
            Expr::Lit(device::Value::Color(device::ColorType::Ccta {
                kelvin: 6500,
                a: 255,
            })),
            // Time and solar values with every zone
            Expr::TimeVal(Zone::Utc, TimeField::SoM),
            Expr::TimeVal(Zone::Local, TimeField::LeapYear),
            Expr::SolarVal(SolarField::RightAscension),
            // Functions
            Expr::Coalesce(vec![a(), Expr::If(bx(a()), bx(b()), None), int(1)]),
            Expr::Blend(vec![a(), b()]),
            Expr::WithAlpha(bx(a()), bx(Expr::Div(bx(b()), bx(flt(100.0))))),
            Expr::WithAlpha(
                bx(Expr::If(bx(a()), bx(b()), None)),
                bx(Expr::Add(bx(a()), bx(b()))),
            ),
            Expr::Brightness(bx(Expr::Add(bx(a()), bx(b())))),
            Expr::Brightness(bx(Expr::Or(bx(a()), bx(b())))),
        ];

        for expr in exprs {
            assert_eq!(
                reparse(&expr),
                expr,
                "'{}' parses differently than the original",
                &expr
            );
        }
    }

    // The text of a round-tripped expression should be stable too.

    #[test]
    fn test_round_trip_text_is_stable() {
        for src in [
            "{a} - ({b} - 1) * -{a} / (2 % 3)",
            "not ({a} < {b}) and ({a} = {b}) = true or {b} >= 2.0",
            "if {a} then #4000K@50% else with_alpha(#red, 1) end",
        ] {
            let expr = to_expr(src);
            let text = expr.to_string();

            assert_eq!(reparse(&expr).to_string(), text, "{}", src);
        }
    }

    fn evaluate(
        expr: &str,
        time: &tod::Info,
        solar: Option<&solar::Info>,
    ) -> Option<device::Value> {
        let env: Env = (&[], &[String::from("a")]);
        let expr = format!("{} -> {{a}}", expr);
        let prog = Program::compile(&expr, &env).unwrap();

        eval(&prog.0, &[], &time, solar)
    }

    #[test]
    fn test_evaluations() {
        use chrono::TimeZone;

        let time = Arc::new((
            chrono::Utc
                .with_ymd_and_hms(2000, 1, 2, 3, 4, 5)
                .single()
                .unwrap(),
            chrono::Local
                .with_ymd_and_hms(2001, 6, 7, 8, 9, 10)
                .single()
                .unwrap(),
        ));

        let solar = Arc::new(solar::SolarInfo {
            elevation: 1.0,
            azimuth: 2.0,
            right_ascension: 3.0,
            declination: 4.0,
        });

        const EXPR_TESTS: &[(&'static str, Option<device::Value>)] = &[
            ("1 / 0", None),
            ("10 - 3 - 2", Some(device::Value::Int(5))),
            ("100 / 10 / 5", Some(device::Value::Int(2))),
            ("2 * 7 % 4", Some(device::Value::Int(2))),
            ("10 - (3 - 2)", Some(device::Value::Int(9))),
            ("3-1", Some(device::Value::Int(2))),
            ("-3 + 5", Some(device::Value::Int(2))),
            ("- -3", Some(device::Value::Int(3))),
            ("-(1 + 2) * 2", Some(device::Value::Int(-6))),
            ("-2147483648", Some(device::Value::Int(i32::MIN))),
            ("-1.5", Some(device::Value::Flt(-1.5))),
            ("-(1.5 + 1.0)", Some(device::Value::Flt(-2.5))),
            (".5 + 1", Some(device::Value::Flt(1.5))),
            ("1e3", Some(device::Value::Flt(1000.0))),
            ("1.5E+2", Some(device::Value::Flt(150.0))),
            ("NOT FALSE AND True", Some(device::Value::Bool(true))),
            (
                "1 + brightness(#4000K@100)",
                Some(device::Value::Flt(101.0)),
            ),
            (
                "brightness(with_alpha(#fff, 0))",
                Some(device::Value::Flt(0.0)),
            ),
            ("5 > true", None),
            ("1 + 2 * 3", Some(device::Value::Int(7))),
            ("1 + (2 * 3)", Some(device::Value::Int(7))),
            ("1 + 2 < 1 + 3", Some(device::Value::Bool(true))),
            ("1 + 2 < 1 + 1", Some(device::Value::Bool(false))),
            ("1 > 2 or 5 < 3", Some(device::Value::Bool(false))),
            ("1 > 2 or 5 >= 3", Some(device::Value::Bool(true))),
            (
                "if true then 7.0 else 3.0 end",
                Some(device::Value::Flt(7.0)),
            ),
            (
                "IF false THEN 7.0 ELSE 3.0 END",
                Some(device::Value::Flt(3.0)),
            ),
            ("if true then 7.0 end", Some(device::Value::Flt(7.0))),
            ("if false then 7.0 end", None),
            (
                "7.0 - If true Then 7.0 Else 3.0 End",
                Some(device::Value::Flt(0.0)),
            ),
            (
                "7.0 - if false then 7.0 else 3.0 end",
                Some(device::Value::Flt(4.0)),
            ),
            (
                "if true and false then 7.0 else 3.0 end",
                Some(device::Value::Flt(3.0)),
            ),
            (
                "if true or false then 7.0 else 3.0 end",
                Some(device::Value::Flt(7.0)),
            ),
            (
                "if true then if true then 4.0 end else 3.0 end",
                Some(device::Value::Flt(4.0)),
            ),
            ("if true then if false then 4.0 end else 3.0 end", None),
            (
                "if false then \
                    if true then \
                       4.0 \
                    end \
                 else \
                    3.0 \
                 end",
                Some(device::Value::Flt(3.0)),
            ),
            ("{utc:second}", Some(device::Value::Int(5))),
            ("{utc:minute}", Some(device::Value::Int(4))),
            ("{utc:hour}", Some(device::Value::Int(3))),
            ("{utc:day}", Some(device::Value::Int(2))),
            ("{utc:month}", Some(device::Value::Int(1))),
            ("{utc:year}", Some(device::Value::Int(2000))),
            ("{utc:DOW}", Some(device::Value::Int(6))),
            ("{local:second}", Some(device::Value::Int(10))),
            ("{local:minute}", Some(device::Value::Int(9))),
            ("{local:hour}", Some(device::Value::Int(8))),
            ("{local:day}", Some(device::Value::Int(7))),
            ("{local:month}", Some(device::Value::Int(6))),
            ("{local:year}", Some(device::Value::Int(2001))),
            ("{local:DOW}", Some(device::Value::Int(3))),
        ];

        for (expr, result) in EXPR_TESTS {
            assert_eq!(
                evaluate(expr, &time, None),
                result.clone(),
                "error with expression {}",
                expr
            );
        }

        // Verify the solar variables are working correctly.

        assert_eq!(evaluate("{solar:alt}", &time, None), None);
        assert_eq!(evaluate("{solar:az}", &time, None), None);
        assert_eq!(evaluate("{solar:ra}", &time, None), None);
        assert_eq!(evaluate("{solar:dec}", &time, None), None);
        assert_eq!(
            evaluate("{solar:alt}", &time, Some(&solar)),
            Some(device::Value::Flt(1.0))
        );
        assert_eq!(
            evaluate("{solar:az}", &time, Some(&solar)),
            Some(device::Value::Flt(2.0))
        );
        assert_eq!(
            evaluate("{solar:ra}", &time, Some(&solar)),
            Some(device::Value::Flt(3.0))
        );
        assert_eq!(
            evaluate("{solar:dec}", &time, Some(&solar)),
            Some(device::Value::Flt(4.0))
        );

        const LY_TESTS: &[(i32, bool)] = &[
            (1964, true),
            (1996, true),
            (1997, false),
            (1998, false),
            (1999, false),
            (2000, true),
            (2001, false),
            (2002, false),
            (2003, false),
            (2004, true),
            (2096, true),
            (2097, false),
            (2098, false),
            (2099, false),
            (2100, false),
            (2101, false),
            (2102, false),
            (2103, false),
            (2104, true),
        ];

        for (year, is_ly) in LY_TESTS {
            let time = Arc::new((
                chrono::Utc
                    .with_ymd_and_hms(*year, 1, 2, 3, 4, 5)
                    .single()
                    .unwrap(),
                chrono::Local
                    .with_ymd_and_hms(*year, 6, 7, 8, 9, 10)
                    .single()
                    .unwrap(),
            ));

            assert_eq!(
                evaluate("{utc:LY}", &time, None),
                Some(device::Value::Bool(*is_ly)),
                "failed on UTC year {}",
                year
            );
            assert_eq!(
                evaluate("{local:LY}", &time, None),
                Some(device::Value::Bool(*is_ly)),
                "failed on local year {}",
                year
            );
        }

        const DOY_TESTS: &[(i32, u32, u32, i32)] = &[
            (1970, 1, 1, 0),
            (1970, 2, 28, 58),
            (1970, 3, 1, 59),
            (1970, 3, 2, 60),
            (1970, 12, 31, 364),
            (1980, 1, 1, 0),
            (1980, 2, 28, 58),
            (1980, 2, 29, 58),
            (1980, 3, 1, 59),
            (1980, 3, 2, 60),
            (1980, 12, 31, 364),
        ];

        for (year, month, day, doy) in DOY_TESTS {
            let time = Arc::new((
                chrono::Utc
                    .with_ymd_and_hms(*year, *month, *day, 12, 0, 0)
                    .single()
                    .unwrap(),
                chrono::Local
                    .with_ymd_and_hms(*year, *month, *day, 12, 0, 0)
                    .single()
                    .unwrap(),
            ));

            assert_eq!(
                evaluate("{utc:DOY}", &time, None),
                Some(device::Value::Int(*doy)),
                "incorrect DOY for {:02}-{:02}-{:04} UTC",
                *month,
                *day,
                *year
            );
            assert_eq!(
                evaluate("{local:DOY}", &time, None),
                Some(device::Value::Int(*doy)),
                "incorrect DOY for {:02}-{:02}-{:04} LOCAL",
                *month,
                *day,
                *year
            );
        }

        const MON_TESTS: &[(i32, u32, u32, i32, i32)] = &[
            (2025, 6, 1, 1, 5),
            (2025, 3, 1, 1, 5),
            (2025, 3, 2, 1, 5),
            (2025, 3, 7, 1, 4),
            (2025, 3, 8, 2, 4),
            (2025, 3, 24, 4, 2),
            (2025, 3, 25, 4, 1),
        ];

        for (year, month, day, som, eom) in MON_TESTS {
            let time = Arc::new((
                chrono::Utc
                    .with_ymd_and_hms(*year, *month, *day, 12, 0, 0)
                    .single()
                    .unwrap(),
                chrono::Local
                    .with_ymd_and_hms(*year, *month, *day, 12, 0, 0)
                    .single()
                    .unwrap(),
            ));

            assert_eq!(
                evaluate("{utc:SOM}", &time, None),
                Some(device::Value::Int(*som)),
                "incorrect SOM for {:02}-{:02}-{:04} UTC",
                *month,
                *day,
                *year
            );
            assert_eq!(
                evaluate("{local:SOM}", &time, None),
                Some(device::Value::Int(*som)),
                "incorrect SOM for {:02}-{:02}-{:04} LOCAL",
                *month,
                *day,
                *year
            );
            assert_eq!(
                evaluate("{utc:EOM}", &time, None),
                Some(device::Value::Int(*eom)),
                "incorrect EOM for {:02}-{:02}-{:04} UTC",
                *month,
                *day,
                *year
            );
            assert_eq!(
                evaluate("{local:EOM}", &time, None),
                Some(device::Value::Int(*eom)),
                "incorrect EOM for {:02}-{:02}-{:04} LOCAL",
                *month,
                *day,
                *year
            );
        }
    }

    #[test]
    fn test_time_usage() {
        const DATA: &[(&str, Option<tod::TimeField>)] = &[
            // Make sure literals, variables, and solar values don't
            // return a field.
            ("{a}", None),
            ("1", None),
            ("1.0", None),
            ("true", None),
            ("#00ff00", None),
            ("\"test\"", None),
            ("{solar:alt}", None),
            // Make sure the time values return the proper field.
            ("{utc:second}", Some(tod::TimeField::Second)),
            ("{utc:minute}", Some(tod::TimeField::Minute)),
            ("{utc:hour}", Some(tod::TimeField::Hour)),
            ("{utc:day}", Some(tod::TimeField::Day)),
            ("{utc:DOW}", Some(tod::TimeField::Day)),
            ("{utc:DOY}", Some(tod::TimeField::Day)),
            ("{utc:month}", Some(tod::TimeField::Month)),
            ("{utc:EOM}", Some(tod::TimeField::Day)),
            ("{utc:SOM}", Some(tod::TimeField::Day)),
            ("{utc:year}", Some(tod::TimeField::Year)),
            ("{utc:LY}", Some(tod::TimeField::Year)),
            ("{local:second}", Some(tod::TimeField::Second)),
            ("{local:minute}", Some(tod::TimeField::Minute)),
            ("{local:hour}", Some(tod::TimeField::Hour)),
            ("{local:day}", Some(tod::TimeField::Day)),
            ("{local:DOW}", Some(tod::TimeField::Day)),
            ("{local:DOY}", Some(tod::TimeField::Day)),
            ("{local:month}", Some(tod::TimeField::Month)),
            ("{local:EOM}", Some(tod::TimeField::Day)),
            ("{local:SOM}", Some(tod::TimeField::Day)),
            ("{local:year}", Some(tod::TimeField::Year)),
            ("{local:LY}", Some(tod::TimeField::Year)),
            // Now test more complicated expressions to make sure each
            // subtree is correctly compared.
            ("not (2 > 3)", None),
            ("2 + 2", None),
            ("{utc:second} + 2", Some(tod::TimeField::Second)),
            ("2 + {utc:second}", Some(tod::TimeField::Second)),
            ("{local:hour} + {utc:minute}", Some(tod::TimeField::Minute)),
            ("{local:minute} + {utc:day}", Some(tod::TimeField::Minute)),
            // Check the complicated if-statement.
            ("if 5 > 0 then 7 end", None),
            (
                "if {local:minute} > 0 then {local:hour} end",
                Some(tod::TimeField::Minute),
            ),
            (
                "if {local:hour} > 0 then {local:minute} end",
                Some(tod::TimeField::Minute),
            ),
            (
                "if {local:hour} > 0 then {local:minute} else {local:day} end",
                Some(tod::TimeField::Minute),
            ),
            (
                "if {local:minute} > 0 then {local:hour} else {local:day} end",
                Some(tod::TimeField::Minute),
            ),
            (
                "if {local:day} > 0 then {local:hour} else {local:second} end",
                Some(tod::TimeField::Second),
            ),
            (
                "if {local:hour} > 0 then true else {local:day} end",
                Some(tod::TimeField::Hour),
            ),
            (
                "if {local:hour} > 0 then {local:day} else true end",
                Some(tod::TimeField::Hour),
            ),
            (
                "if {local:day} > 0 then true else {local:hour} end",
                Some(tod::TimeField::Hour),
            ),
            (
                "if {local:day} > 0 then {local:hour} else true end",
                Some(tod::TimeField::Hour),
            ),
        ];

        for (expr, result) in DATA {
            assert_eq!(
                &to_expr(expr).uses_time(),
                result,
                "error using {}",
                expr
            );
        }
    }

    #[test]
    fn test_solar_usage() {
        const DATA: &[(&str, bool)] = &[
            // Make sure literals, variables, and time values don't
            // return a field.
            ("{a}", false),
            ("1", false),
            ("1.0", false),
            ("true", false),
            ("#00ff00", false),
            ("\"test\"", false),
            ("{utc:second}", false),
            // Make sure the solar values return true.
            ("{solar:alt}", true),
            ("{solar:dec}", true),
            ("{solar:ra}", true),
            ("{solar:az}", true),
            // Now test more complicated expressions to make sure each
            // subtree is correctly compared.
            ("not (2 > 3)", false),
            ("2 + 2", false),
            ("{solar:alt} + 2", true),
            ("2 + {solar:az}", true),
            ("{solar:dec} + {solar:az}", true),
        ];

        for (expr, result) in DATA {
            assert_eq!(
                &to_expr(expr).uses_solar(),
                result,
                "error using {}",
                expr
            );
        }
    }

    #[test]
    fn test_coalesce_parser() {
        let env: Env = (
            &[String::from("a"), String::from("b")],
            &[String::from("out")],
        );

        let cases = [
            (
                "COALESCE(1) -> {out}",
                Expr::Coalesce(vec![Expr::Lit(device::Value::Int(1))]),
            ),
            (
                "COALESCE({a}, {b}, 0) -> {out}",
                Expr::Coalesce(vec![
                    Expr::Var(0),
                    Expr::Var(1),
                    Expr::Lit(device::Value::Int(0)),
                ]),
            ),
        ];

        for (src, expected_expr) in cases {
            let Program(expr, _) = Program::compile(src, &env).unwrap();

            assert_eq!(expr, expected_expr);
        }

        assert!(Program::compile("COALESCE() -> {out}", &env).is_err());
        assert!(Program::compile("COALESCE({a} {b}) -> {out}", &env).is_err());
    }

    #[test]
    fn test_coalesce_eval() {
        let time = tod::Info::default();
        let solar = None;

        let inputs = vec![None, Some(device::Value::Bool(true))];
        let expr = Expr::Coalesce(vec![Expr::Var(0), Expr::Var(1)]);

        let result = eval(&expr, &inputs, &time, solar);
        assert_eq!(result, Some(device::Value::Bool(true)));

        let inputs =
            vec![Some(device::Value::Int(50)), Some(device::Value::Int(100))];
        let expr = Expr::Coalesce(vec![Expr::Var(0), Expr::Var(1)]);

        let result = eval(&expr, &inputs, &time, solar);
        assert_eq!(result, Some(device::Value::Int(50)));

        let inputs = vec![None, None];
        let expr = Expr::Coalesce(vec![Expr::Var(0), Expr::Var(1)]);

        let result = eval(&expr, &inputs, &time, solar);
        assert!(result.is_none());
    }

    #[test]
    fn test_with_alpha() {
        let time = tod::Info::default();
        let solar = None;

        let inputs =
            vec![Some(device::Value::Color(device::ColorType::Rgba {
                color: palette::LinSrgba::new(255u8, 0u8, 0u8, 255u8),
            }))];
        let expr = Expr::WithAlpha(
            Box::new(Expr::Var(0)),
            Box::new(Expr::Lit(device::Value::Flt(0.5))),
        );

        assert_eq!(
            eval(&expr, &inputs, &time, solar),
            Some(device::Value::Color(device::ColorType::Rgba {
                color: palette::LinSrgba::new(255u8, 0u8, 0u8, 127u8),
            }))
        );

        // Integer alphas are accepted (and clamped to 0..1.)

        for (alpha, expected) in [(0, 0u8), (1, 255), (5, 255), (-5, 0)] {
            let expr = Expr::WithAlpha(
                Box::new(Expr::Var(0)),
                Box::new(Expr::Lit(device::Value::Int(alpha))),
            );

            assert_eq!(
                eval(&expr, &inputs, &time, solar),
                Some(device::Value::Color(device::ColorType::Rgba {
                    color: palette::LinSrgba::new(255u8, 0u8, 0u8, expected),
                }))
            );
        }
    }

    #[test]
    fn test_brightness() {
        let time = tod::Info::default();
        let solar = None;

        let inputs = vec![
            Some(device::Value::Color(device::ColorType::Rgba {
                color: palette::LinSrgba::new(255u8, 255u8, 255u8, 255u8),
            })),
            Some(device::Value::Color(device::ColorType::Ccta {
                kelvin: 2700,
                a: 200u8,
            })),
        ];

        let expr_rgba = Expr::Brightness(Box::new(Expr::Var(0)));
        assert_eq!(
            eval(&expr_rgba, &inputs, &time, solar),
            Some(device::Value::Flt(255.0))
        );

        let expr_ccta = Expr::Brightness(Box::new(Expr::Var(1)));
        assert_eq!(
            eval(&expr_ccta, &inputs, &time, solar),
            Some(device::Value::Flt(200.0))
        );
    }

    #[test]
    fn test_coalesce_optimization() {
        let expr = Expr::Coalesce(vec![
            Expr::Lit(device::Value::Int(10)),
            Expr::Var(0), // Should be pruned
        ]);
        assert_eq!(optimize(expr), Expr::Lit(device::Value::Int(10)));

        let expr = Expr::Coalesce(vec![
            Expr::Nothing,
            Expr::Lit(device::Value::Int(20)),
        ]);
        assert_eq!(optimize(expr), Expr::Lit(device::Value::Int(20)));

        let expr = Expr::Coalesce(vec![Expr::Var(1)]);
        assert_eq!(optimize(expr), Expr::Var(1));

        let expr = Expr::Coalesce(vec![Expr::Nothing, Expr::Nothing]);
        assert_eq!(optimize(expr), Expr::Nothing);
    }

    #[test]
    fn test_blend_parser() {
        let env: Env = (
            &[String::from("a"), String::from("b")],
            &[String::from("out")],
        );

        let cases = [
            (
                "BLEND(#ff0000) -> {out}",
                Expr::Blend(vec![Expr::Lit(device::Value::Color(
                    device::ColorType::Rgba {
                        color: LinSrgba::new(255u8, 0u8, 0u8, 255u8),
                    },
                ))]),
            ),
            (
                "BLEND({a}, {b}) -> {out}",
                Expr::Blend(vec![Expr::Var(0), Expr::Var(1)]),
            ),
            (
                "BLEND(#ff0000, #00ff00, #0000ff) -> {out}",
                Expr::Blend(vec![
                    Expr::Lit(device::Value::Color(device::ColorType::Rgba {
                        color: LinSrgba::new(255u8, 0u8, 0u8, 255u8),
                    })),
                    Expr::Lit(device::Value::Color(device::ColorType::Rgba {
                        color: LinSrgba::new(0u8, 255u8, 0u8, 255u8),
                    })),
                    Expr::Lit(device::Value::Color(device::ColorType::Rgba {
                        color: LinSrgba::new(0u8, 0u8, 255u8, 255u8),
                    })),
                ]),
            ),
        ];

        for (src, expected_expr) in cases {
            let Program(expr, _) = Program::compile(src, &env).unwrap();
            assert_eq!(expr, expected_expr);
        }

        // Empty BLEND should fail to parse
        assert!(Program::compile("BLEND() -> {out}", &env).is_err());
        // Missing commas should fail
        assert!(Program::compile("BLEND({a} {b}) -> {out}", &env).is_err());
    }

    #[test]
    fn test_blend_two_rgba_colors() {
        let time = tod::Info::default();
        let solar = None;

        // Blend opaque red over opaque green - should get red
        let inputs = vec![
            Some(device::Value::Color(device::ColorType::Rgba {
                color: LinSrgba::new(255u8, 0u8, 0u8, 255u8),
            })),
            Some(device::Value::Color(device::ColorType::Rgba {
                color: LinSrgba::new(0u8, 255u8, 0u8, 255u8),
            })),
        ];
        let expr = Expr::Blend(vec![Expr::Var(0), Expr::Var(1)]);

        let result = eval(&expr, &inputs, &time, solar);
        assert_eq!(
            result,
            Some(device::Value::Color(device::ColorType::Rgba {
                color: LinSrgba::new(255u8, 0u8, 0u8, 255u8),
            }))
        );

        // Blend semi-transparent red (50%) over opaque green
        let inputs = vec![
            Some(device::Value::Color(device::ColorType::Rgba {
                color: LinSrgba::new(255u8, 0u8, 0u8, 128u8),
            })),
            Some(device::Value::Color(device::ColorType::Rgba {
                color: LinSrgba::new(0u8, 255u8, 0u8, 255u8),
            })),
        ];
        let expr = Expr::Blend(vec![Expr::Var(0), Expr::Var(1)]);

        let result = eval(&expr, &inputs, &time, solar);
        // Should be a blend of red and green
        if let Some(device::Value::Color(device::ColorType::Rgba { color })) =
            result
        {
            assert!(color.red > 0);
            assert!(color.green > 0);
            assert_eq!(color.blue, 0);
            assert_eq!(color.alpha, 255); // Result should be opaque
        } else {
            panic!("Expected RGBA color result");
        }
    }

    #[test]
    fn test_blend_two_temperature_colors() {
        let time = tod::Info::default();
        let solar = None;

        // Blend two temperature colors - result should be a temperature
        let inputs = vec![
            Some(device::Value::Color(device::ColorType::Ccta {
                kelvin: 4000,
                a: 255,
            })),
            Some(device::Value::Color(device::ColorType::Ccta {
                kelvin: 6500,
                a: 255,
            })),
        ];
        let expr = Expr::Blend(vec![Expr::Var(0), Expr::Var(1)]);

        let result = eval(&expr, &inputs, &time, solar);
        if let Some(device::Value::Color(device::ColorType::Ccta {
            kelvin,
            a,
        })) = result
        {
            // Should be 4000K (top layer is opaque)
            assert_eq!(kelvin, 4000);
            assert_eq!(a, 255);
        } else {
            panic!("Expected Ccta color result, got {:?}", result);
        }

        // Blend semi-transparent warm over cool
        let inputs = vec![
            Some(device::Value::Color(device::ColorType::Ccta {
                kelvin: 3000,
                a: 128,
            })),
            Some(device::Value::Color(device::ColorType::Ccta {
                kelvin: 6000,
                a: 255,
            })),
        ];
        let expr = Expr::Blend(vec![Expr::Var(0), Expr::Var(1)]);

        let result = eval(&expr, &inputs, &time, solar);
        if let Some(device::Value::Color(device::ColorType::Ccta {
            kelvin,
            a,
        })) = result
        {
            // Should be between 3000K and 6000K
            assert!(kelvin > 3000);
            assert!(kelvin < 6000);
            assert_eq!(a, 255); // Result should be opaque
        } else {
            panic!("Expected Ccta color result");
        }
    }

    #[test]
    fn test_blend_mixed_color_types() {
        let time = tod::Info::default();
        let solar = None;

        // Blend RGB over temperature - result should be RGB
        let inputs = vec![
            Some(device::Value::Color(device::ColorType::Rgba {
                color: LinSrgba::new(255u8, 0u8, 0u8, 255u8),
            })),
            Some(device::Value::Color(device::ColorType::Ccta {
                kelvin: 4000,
                a: 255,
            })),
        ];
        let expr = Expr::Blend(vec![Expr::Var(0), Expr::Var(1)]);

        let result = eval(&expr, &inputs, &time, solar);
        assert!(matches!(
            result,
            Some(device::Value::Color(device::ColorType::Rgba { .. }))
        ));

        // Blend temperature over RGB - result should be RGB
        let inputs = vec![
            Some(device::Value::Color(device::ColorType::Ccta {
                kelvin: 4000,
                a: 255,
            })),
            Some(device::Value::Color(device::ColorType::Rgba {
                color: LinSrgba::new(255u8, 0u8, 0u8, 255u8),
            })),
        ];
        let expr = Expr::Blend(vec![Expr::Var(0), Expr::Var(1)]);

        let result = eval(&expr, &inputs, &time, solar);
        assert!(matches!(
            result,
            Some(device::Value::Color(device::ColorType::Rgba { .. }))
        ));
    }

    #[test]
    fn test_blend_with_none() {
        let time = tod::Info::default();
        let solar = None;

        // None is treated as transparent, so second color should show through
        let inputs = vec![
            None,
            Some(device::Value::Color(device::ColorType::Rgba {
                color: LinSrgba::new(0u8, 255u8, 0u8, 255u8),
            })),
        ];
        let expr = Expr::Blend(vec![Expr::Var(0), Expr::Var(1)]);

        let result = eval(&expr, &inputs, &time, solar);
        assert_eq!(
            result,
            Some(device::Value::Color(device::ColorType::Rgba {
                color: LinSrgba::new(0u8, 255u8, 0u8, 255u8),
            }))
        );

        // All None should return black with 0 alpha
        let inputs = vec![None, None];
        let expr = Expr::Blend(vec![Expr::Var(0), Expr::Var(1)]);

        let result = eval(&expr, &inputs, &time, solar);
        assert_eq!(
            result,
            Some(device::Value::Color(device::ColorType::Rgba {
                color: LinSrgba::new(0u8, 0u8, 0u8, 0u8),
            }))
        );
    }

    #[test]
    fn test_blend_single_color() {
        let time = tod::Info::default();
        let solar = None;

        // Single color should return that color unchanged
        let inputs =
            vec![Some(device::Value::Color(device::ColorType::Rgba {
                color: LinSrgba::new(255u8, 128u8, 64u8, 200u8),
            }))];
        let expr = Expr::Blend(vec![Expr::Var(0)]);

        let result = eval(&expr, &inputs, &time, solar);
        assert_eq!(
            result,
            Some(device::Value::Color(device::ColorType::Rgba {
                color: LinSrgba::new(255u8, 128u8, 64u8, 200u8),
            }))
        );
    }

    #[test]
    fn test_blend_multiple_colors() {
        let time = tod::Info::default();
        let solar = None;

        // Blend three opaque colors - top should dominate
        let inputs = vec![
            Some(device::Value::Color(device::ColorType::Rgba {
                color: LinSrgba::new(255u8, 0u8, 0u8, 255u8),
            })),
            Some(device::Value::Color(device::ColorType::Rgba {
                color: LinSrgba::new(0u8, 255u8, 0u8, 255u8),
            })),
            Some(device::Value::Color(device::ColorType::Rgba {
                color: LinSrgba::new(0u8, 0u8, 255u8, 255u8),
            })),
        ];
        let expr = Expr::Blend(vec![Expr::Var(0), Expr::Var(1), Expr::Var(2)]);

        let result = eval(&expr, &inputs, &time, solar);
        // Top layer (red) is opaque, so result should be red
        assert_eq!(
            result,
            Some(device::Value::Color(device::ColorType::Rgba {
                color: LinSrgba::new(255u8, 0u8, 0u8, 255u8),
            }))
        );
    }

    #[test]
    fn test_blend_invalid_type() {
        let time = tod::Info::default();
        let solar = None;

        // BLEND with non-color type should return None and log error
        let inputs = vec![
            Some(device::Value::Int(42)),
            Some(device::Value::Color(device::ColorType::Rgba {
                color: LinSrgba::new(255u8, 0u8, 0u8, 255u8),
            })),
        ];
        let expr = Expr::Blend(vec![Expr::Var(0), Expr::Var(1)]);

        let result = eval(&expr, &inputs, &time, solar);
        assert!(result.is_none());
    }

    #[test]
    fn test_blend_optimization() {
        // Blend with Nothing values should be filtered out
        let expr = Expr::Blend(vec![
            Expr::Lit(device::Value::Color(device::ColorType::Rgba {
                color: LinSrgba::new(255u8, 0u8, 0u8, 255u8),
            })),
            Expr::Nothing,
            Expr::Var(0),
        ]);

        let optimized = optimize(expr);
        if let Expr::Blend(exprs) = optimized {
            assert_eq!(exprs.len(), 2); // Nothing should be removed
            assert!(matches!(exprs[0], Expr::Lit(_)));
            assert!(matches!(exprs[1], Expr::Var(0)));
        } else {
            panic!("Expected Blend expression");
        }

        // All Nothing should return black with 0 alpha
        let expr = Expr::Blend(vec![Expr::Nothing, Expr::Nothing]);
        let optimized = optimize(expr);
        assert_eq!(
            optimized,
            Expr::Lit(device::Value::Color(device::ColorType::Rgba {
                color: LinSrgba::new(0u8, 0u8, 0u8, 0u8),
            }))
        );
    }
}
