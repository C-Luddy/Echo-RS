//! The operators (FORMAT.md, "Operators"). Sums are done as the game does them, down to its sine table, so that every
//! server and every player's game gets the same bits.

use std::fmt::Write;
use std::sync::OnceLock;

use crate::value::{Text, Value, symbol_of};

/// Looks at numbers only, and always at all of its inputs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Sum {
    Add,
    Subtract,
    Multiply,
    Divide,
    DivideOrKeep,
    Min,
    Max,
    Abs,
    Negate,
    Round,
    Power,
    Blend,
    Sine,
    InverseRoot,
    Acos,
    AcosDegrees,
    AddInt,
    SubtractInt,
    MultiplyInt,
    MultiplyHigh,
    DivideInt,
    Remainder,
    BitAnd,
    BitOr,
    BitXor,
    ShiftLeft,
    ShiftRight,
    ShiftRightUnsigned,
    Greater,
    GreaterEqual,
    Less,
    LessEqual,
    Equal,
    NotEqual,
    NoNumber,
    EqualOrNoNumber,
    GreaterInt,
    GreaterEqualInt,
    LessInt,
    LessEqualInt,
    GreaterUnsigned,
    GreaterEqualUnsigned,
    LessUnsigned,
    LessEqualUnsigned,
    Same,
    Different,
    Not,
    IntToReal,
    UnsignedToReal,
    RealToInt,
    FlagToInt,
    SameActor,
    ActorIsSet,
    ActorSymbol,
    ActorSpace,
    ActorWord,
}

/// Looks at its first input, then at the others only if they matter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Lazy {
    And,
    Or,
    Select,
    Then,
}

/// Asks the running script instead of its inputs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Own {
    GameTime,
    FrameTime,
    SinceSpawn,
    SinceArrival,
    Seed,
    ArrivalLow,
    Round,
    Random,
}

/// Reads or writes texts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Letters {
    FromInt,
    FromReal,
    Join,
    Part,
    Upper,
    Compare,
    CompareAnyCase,
    Length,
    First,
    TextSymbol,
    IntSymbol,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Op {
    Sum(Sum),
    Lazy(Lazy),
    Own(Own),
    Letters(Letters),
}

const AB: &[&str] = &["a", "b"];
const VALUE: &[&str] = &["value"];
const PICK: &[&str] = &["condition", "if true", "if false"];

/// The names in a script, what each does and what its inputs are called.
#[rustfmt::skip]
const OPERATORS: &[(&str, Op, &[&str])] = &[
    ("AddNumbers", Op::Sum(Sum::Add), AB),
    ("SubtractNumbers", Op::Sum(Sum::Subtract), AB),
    ("MultiplyNumbers", Op::Sum(Sum::Multiply), AB),
    ("DivideNumbers", Op::Sum(Sum::Divide), AB),
    ("SafeDivideNumbers", Op::Sum(Sum::DivideOrKeep), AB),
    ("MinNumber", Op::Sum(Sum::Min), AB),
    ("MaxNumber", Op::Sum(Sum::Max), AB),
    ("AbsNumber", Op::Sum(Sum::Abs), VALUE),
    ("NegateNumber", Op::Sum(Sum::Negate), VALUE),
    ("RoundNumber", Op::Sum(Sum::Round), AB),
    ("PowerNumber", Op::Sum(Sum::Power), AB),
    ("LerpNumber", Op::Sum(Sum::Blend), &["start", "end", "blend"]),
    ("SineNumber", Op::Sum(Sum::Sine), VALUE),
    ("InverseSqrtNumber", Op::Sum(Sum::InverseRoot), VALUE),
    ("AcosExpression", Op::Sum(Sum::Acos), VALUE),
    ("AcosDegreesExpression", Op::Sum(Sum::AcosDegrees), VALUE),
    ("AddIntegers", Op::Sum(Sum::AddInt), AB),
    ("SubtractIntegers", Op::Sum(Sum::SubtractInt), AB),
    ("MultiplyIntegers", Op::Sum(Sum::MultiplyInt), AB),
    ("MultiplyHighInteger", Op::Sum(Sum::MultiplyHigh), AB),
    ("DivideIntegers", Op::Sum(Sum::DivideInt), AB),
    ("RemainderIntegers", Op::Sum(Sum::Remainder), AB),
    ("BitwiseAndIntegers", Op::Sum(Sum::BitAnd), AB),
    ("BitwiseOrIntegers", Op::Sum(Sum::BitOr), AB),
    ("BitwiseXorIntegers", Op::Sum(Sum::BitXor), AB),
    ("ShiftLeftInteger", Op::Sum(Sum::ShiftLeft), AB),
    ("ShiftRightInteger", Op::Sum(Sum::ShiftRight), AB),
    ("ShiftRightUnsignedInteger", Op::Sum(Sum::ShiftRightUnsigned), AB),
    ("GreaterNumber", Op::Sum(Sum::Greater), AB),
    ("GreaterOrEqualNumber", Op::Sum(Sum::GreaterEqual), AB),
    ("LessNumber", Op::Sum(Sum::Less), AB),
    ("LessOrEqualNumber", Op::Sum(Sum::LessEqual), AB),
    ("EqualNumber", Op::Sum(Sum::Equal), AB),
    ("NotEqualNumber", Op::Sum(Sum::NotEqual), AB),
    ("EitherNotANumber", Op::Sum(Sum::NoNumber), AB),
    ("EqualOrNotANumber", Op::Sum(Sum::EqualOrNoNumber), AB),
    ("GreaterInteger", Op::Sum(Sum::GreaterInt), AB),
    ("GreaterOrEqualInteger", Op::Sum(Sum::GreaterEqualInt), AB),
    ("LessInteger", Op::Sum(Sum::LessInt), AB),
    ("LessOrEqualInteger", Op::Sum(Sum::LessEqualInt), AB),
    ("GreaterUnsignedInteger", Op::Sum(Sum::GreaterUnsigned), AB),
    ("GreaterOrEqualUnsignedInteger", Op::Sum(Sum::GreaterEqualUnsigned), AB),
    ("LessUnsignedInteger", Op::Sum(Sum::LessUnsigned), AB),
    ("LessOrEqualUnsignedInteger", Op::Sum(Sum::LessEqualUnsigned), AB),
    ("EqualInteger", Op::Sum(Sum::Same), AB),
    ("NotEqualInteger", Op::Sum(Sum::Different), AB),
    ("EqualSymbol", Op::Sum(Sum::Same), AB),
    ("NotEqualSymbol", Op::Sum(Sum::Different), AB),
    ("Not", Op::Sum(Sum::Not), VALUE),
    ("IntegerToNumber", Op::Sum(Sum::IntToReal), VALUE),
    ("UnsignedIntegerToNumber", Op::Sum(Sum::UnsignedToReal), VALUE),
    ("NumberToInteger", Op::Sum(Sum::RealToInt), VALUE),
    ("BoolToInteger", Op::Sum(Sum::FlagToInt), VALUE),
    ("SameActor", Op::Sum(Sum::SameActor), AB),
    ("ActorIsSet", Op::Sum(Sum::ActorIsSet), VALUE),
    ("ActorId", Op::Sum(Sum::ActorSymbol), VALUE),
    ("ActorFromId", Op::Sum(Sum::ActorSymbol), VALUE),
    ("actortosymbol", Op::Sum(Sum::ActorSymbol), &["value_in"]),
    ("ActorGamespace", Op::Sum(Sum::ActorSpace), VALUE),
    ("ActorIndex", Op::Sum(Sum::ActorWord), VALUE),
    ("ActorIndexHigh", Op::Sum(Sum::ActorWord), VALUE),
    ("ActorGeneration", Op::Sum(Sum::ActorWord), VALUE),
    ("And", Op::Lazy(Lazy::And), AB),
    ("Or", Op::Lazy(Lazy::Or), AB),
    ("SelectNumber", Op::Lazy(Lazy::Select), PICK),
    ("SelectInteger", Op::Lazy(Lazy::Select), PICK),
    ("SelectBool", Op::Lazy(Lazy::Select), PICK),
    ("SelectSymbol", Op::Lazy(Lazy::Select), PICK),
    ("SelectText", Op::Lazy(Lazy::Select), PICK),
    ("SelectActor", Op::Lazy(Lazy::Select), PICK),
    ("SelectVector", Op::Lazy(Lazy::Select), PICK),
    ("SelectVector2", Op::Lazy(Lazy::Select), PICK),
    ("SelectVector3", Op::Lazy(Lazy::Select), PICK),
    ("SelectVector4", Op::Lazy(Lazy::Select), PICK),
    ("GameTime", Op::Own(Own::GameTime), &[]),
    ("FrameTime", Op::Own(Own::FrameTime), &[]),
    ("TimeSinceThreadSpawn", Op::Own(Own::SinceSpawn), &[]),
    ("TimeSinceThreadStart", Op::Own(Own::SinceArrival), &[]),
    ("GraphSeed", Op::Own(Own::Seed), &[]),
    ("ThreadStartTime", Op::Own(Own::ArrivalLow), &[]),
    ("ForLoopIndex", Op::Own(Own::Round), &[]),
    ("RandomInteger", Op::Own(Own::Random), &["low", "high"]),
    ("inttostring", Op::Letters(Letters::FromInt), &["value_in", "numleadingzeros"]),
    ("realtostring", Op::Letters(Letters::FromReal), &["value_in", "precision", "minimumcharacters"]),
    ("ConcatenateText", Op::Letters(Letters::Join), AB),
    ("PartOfText", Op::Letters(Letters::Part), &["text", "start", "length"]),
    ("UppercaseText", Op::Letters(Letters::Upper), VALUE),
    ("CompareText", Op::Letters(Letters::Compare), AB),
    ("CompareTextIgnoreCase", Op::Letters(Letters::CompareAnyCase), AB),
    ("TextLength", Op::Letters(Letters::Length), VALUE),
    ("TextFirstCharacter", Op::Letters(Letters::First), VALUE),
    ("stringtosymbol", Op::Letters(Letters::TextSymbol), &["value_in"]),
    ("inttosymbol", Op::Letters(Letters::IntSymbol), &["value_in"]),
];

pub(crate) fn find(name: &str) -> Option<(Op, &'static [&'static str])> {
    if let Some((_, op, inputs)) = OPERATORS.iter().find(|row| row.0 == name) {
        return Some((*op, inputs));
    }
    // EvaluateNumberThenText and its 24 relatives.
    let (first, second) = name.strip_prefix("Evaluate")?.split_once("Then")?;
    let kinds = ["Number", "Integer", "Bool", "Symbol", "Text"];
    (kinds.contains(&first) && kinds.contains(&second))
        .then_some((Op::Lazy(Lazy::Then), &["evaluate", "value"]))
}

impl Op {
    /// Units of work besides the one for looking at it: some take longer than others.
    pub fn price(self) -> u32 {
        match self {
            Op::Letters(Letters::FromReal) => 24,
            Op::Letters(Letters::First) => 0,
            Op::Letters(_) => 8,
            Op::Sum(
                Sum::Sine
                | Sum::Acos
                | Sum::AcosDegrees
                | Sum::InverseRoot
                | Sum::Power
                | Sum::Round,
            ) => 2,
            _ => 0,
        }
    }

    pub fn gives_text(self) -> bool {
        matches!(
            self,
            Op::Letters(
                Letters::FromInt
                    | Letters::FromReal
                    | Letters::Join
                    | Letters::Part
                    | Letters::Upper
            )
        )
    }
}

pub(crate) fn sum(op: Sum, x: Value, y: Value, z: Value) -> Value {
    let unsigned = |v: Value| v.int() as u32;
    match op {
        Sum::Add => Value::Real(x.real() + y.real()),
        Sum::Subtract => Value::Real(x.real() - y.real()),
        Sum::Multiply => Value::Real(x.real() * y.real()),
        Sum::Divide => Value::Real(x.real() / y.real()),
        Sum::DivideOrKeep => Value::Real(if y.real() == 0.0 {
            x.real()
        } else {
            x.real() / y.real()
        }),
        // Not f32::min and max: with "not a number" in a, the game gives b.
        Sum::Min => Value::Real(if x.real() < y.real() {
            x.real()
        } else {
            y.real()
        }),
        Sum::Max => Value::Real(if x.real() > y.real() {
            x.real()
        } else {
            y.real()
        }),
        Sum::Abs => Value::Real(x.real().abs()),
        Sum::Negate => Value::Real(-x.real()),
        Sum::Round => Value::Real(round(x.real(), y.int())),
        Sum::Power => Value::Real(power(x.real(), y.int())),
        Sum::Blend => Value::Real((1.0 - z.real()) * x.real() + z.real() * y.real()),
        Sum::Sine => Value::Real(sine(x.real())),
        Sum::InverseRoot => Value::Real(inverse_root(x.real())),
        Sum::Acos => Value::Real(arc_cosine(x.real())),
        Sum::AcosDegrees => Value::Real(arc_cosine(x.real()) * f32::from_bits(0x4265_2ee1)),
        Sum::AddInt => Value::Int(x.int().wrapping_add(y.int())),
        Sum::SubtractInt => Value::Int(x.int().wrapping_sub(y.int())),
        Sum::MultiplyInt => Value::Int(x.int().wrapping_mul(y.int())),
        Sum::MultiplyHigh => Value::Int(((i64::from(x.int()) * i64::from(y.int())) >> 32) as i32),
        // The game stops with a fault when it divides by 0. Here that gives 0.
        Sum::DivideInt => Value::Int(if y.int() == 0 {
            0
        } else {
            x.int().wrapping_div(y.int())
        }),
        Sum::Remainder => Value::Int(if y.int() == 0 {
            0
        } else {
            x.int().wrapping_rem(y.int())
        }),
        Sum::BitAnd => Value::Int(x.int() & y.int()),
        Sum::BitOr => Value::Int(x.int() | y.int()),
        Sum::BitXor => Value::Int(x.int() ^ y.int()),
        Sum::ShiftLeft => Value::Int(x.int().wrapping_shl(unsigned(y))),
        Sum::ShiftRight => Value::Int(x.int().wrapping_shr(unsigned(y))),
        Sum::ShiftRightUnsigned => Value::Int(unsigned(x).wrapping_shr(unsigned(y)) as i32),
        Sum::Greater => Value::Flag(x.real() > y.real()),
        Sum::GreaterEqual => Value::Flag(x.real() >= y.real()),
        Sum::Less => Value::Flag(x.real() < y.real()),
        Sum::LessEqual => Value::Flag(x.real() <= y.real()),
        Sum::Equal => Value::Flag(x.real() == y.real()),
        Sum::NotEqual => Value::Flag(x.real() != y.real()),
        Sum::NoNumber => Value::Flag(x.real().is_nan() || y.real().is_nan()),
        Sum::EqualOrNoNumber => {
            Value::Flag(x.real() == y.real() || x.real().is_nan() || y.real().is_nan())
        }
        Sum::GreaterInt => Value::Flag(x.int() > y.int()),
        Sum::GreaterEqualInt => Value::Flag(x.int() >= y.int()),
        Sum::LessInt => Value::Flag(x.int() < y.int()),
        Sum::LessEqualInt => Value::Flag(x.int() <= y.int()),
        Sum::GreaterUnsigned => Value::Flag(unsigned(x) > unsigned(y)),
        Sum::GreaterEqualUnsigned => Value::Flag(unsigned(x) >= unsigned(y)),
        Sum::LessUnsigned => Value::Flag(unsigned(x) < unsigned(y)),
        Sum::LessEqualUnsigned => Value::Flag(unsigned(x) <= unsigned(y)),
        Sum::Same => Value::Flag(same(x, y)),
        Sum::Different => Value::Flag(!same(x, y)),
        Sum::Not => Value::Flag(!x.flag()),
        Sum::IntToReal => Value::Real(x.int() as f32),
        Sum::UnsignedToReal => Value::Real(unsigned(x) as f32),
        Sum::RealToInt => Value::Int(number_to_integer(x.real())),
        Sum::FlagToInt => Value::Int(i32::from(x.flag())),
        Sum::SameActor => Value::Flag(x.somebody() == y.somebody()),
        Sum::ActorIsSet => Value::Flag(x.somebody().is_some()),
        Sum::ActorSymbol => Value::Symbol(x.symbol()),
        // A server knows an actor by its id alone. Scripts only ask these whether an actor is set: all bits set if not,
        // 64 of them or 16.
        Sum::ActorSpace => Value::Symbol(if x.somebody().is_some() { 0 } else { u64::MAX }),
        Sum::ActorWord => Value::Int(if x.somebody().is_some() { 0 } else { 0xffff }),
    }
}

fn same(a: Value, b: Value) -> bool {
    match (a, b) {
        (Value::Symbol(a), Value::Symbol(b)) => a == b,
        (Value::Symbol(s), Value::None) | (Value::None, Value::Symbol(s)) => s == 0,
        _ => a.int() == b.int(),
    }
}

/// `x`, `y`, `z` are the inputs, `a` and `b` the texts behind the first two. A text comes back through `out`.
pub(crate) fn letters(
    op: Letters,
    [x, y, z]: [Value; 3],
    a: &Text,
    b: &Text,
    out: &mut Text,
) -> Option<Value> {
    *out = Text::EMPTY;
    // Writing into a Text never fails: what doesn't fit falls off.
    match op {
        Letters::FromInt => {
            let digits = y.int().clamp(0, 32) as usize;
            let _ = write!(out, "{:0digits$}", x.int());
        }
        Letters::FromReal => {
            let digits = if y == Value::None || y.int() < 0 {
                6
            } else {
                y.int().min(9) as usize
            };
            let width = z.int().clamp(0, 32) as usize;
            let _ = write!(out, "{:width$.digits$}", x.real());
        }
        Letters::Join => {
            *out = *a;
            out.push(b.bytes());
        }
        Letters::Part => out.push(part(a.bytes(), y.int(), z.int())),
        Letters::Upper => *out = a.uppercase(),
        Letters::Compare => return Some(Value::Int(compare(a, b))),
        Letters::CompareAnyCase => {
            return Some(Value::Int(compare(&a.lowercase(), &b.lowercase())));
        }
        Letters::Length => return Some(Value::Int(letter_sizes(a.bytes()).count() as i32)),
        Letters::First => return Some(Value::Int(a.bytes().first().map_or(0, |b| i32::from(*b)))),
        Letters::TextSymbol => return Some(Value::Symbol(symbol_of(a.bytes()))),
        Letters::IntSymbol => {
            let _ = write!(out, "{}", x.int());
            return Some(Value::Symbol(symbol_of(out.bytes())));
        }
    }
    None
}

/// -1, 0 or 1 at the first byte that differs, bytes with sign.
fn compare(a: &Text, b: &Text) -> i32 {
    let mut pairs = a.all_bytes().iter().zip(b.all_bytes());
    pairs
        .find(|(a, b)| a != b)
        .map_or(0, |(a, b)| if (*a as i8) < (*b as i8) { -1 } else { 1 })
}

/// The bytes of each letter. The game knows letters of up to 3 bytes; one of 4 counts as 4 letters.
fn letter_sizes(mut text: &[u8]) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        let size = match text {
            [] => return None,
            [0xe0..=0xef, 0x80..=0xbf, 0x80..=0xbf, ..] => 3,
            [0xc0..=0xdf, 0x80..=0xbf, ..] => 2,
            _ => 1,
        };
        text = text.get(size..).unwrap_or(&[]);
        Some(size)
    })
}

/// `count` letters from letter `start` on, both without sign, as in the game.
fn part(text: &[u8], start: i32, count: i32) -> &[u8] {
    let (start, count) = (start as u32, count as u32);
    if letter_sizes(text).all(|size| size == 1) {
        // Here the game works out the end first, and that wraps: from -2, 31 letters are the last ones from 30 on.
        let end = start.wrapping_add(1).wrapping_add(count).min(64);
        let from = start.min(end);
        let rest = text.get(from as usize..).unwrap_or(&[]);
        let most = end.wrapping_sub(from).wrapping_sub(1) as usize;
        return rest.get(..most).unwrap_or(rest);
    }
    let bytes = |letters: u32, of: &[u8]| letter_sizes(of).take(letters as usize).sum::<usize>();
    let rest = text.get(bytes(start, text)..).unwrap_or(&[]);
    rest.get(..bytes(count, rest)).unwrap_or(&[])
}

/// Cut, and the smallest integer for what doesn't fit, as the PC's processor does it.
pub(crate) fn number_to_integer(x: f32) -> i32 {
    if (-2_147_483_648.0..2_147_483_648.0).contains(&x) {
        x as i32
    } else {
        i32::MIN
    }
}

fn power(x: f32, exponent: i32) -> f32 {
    if exponent < 0 {
        raise(1.0 / x, exponent.wrapping_neg())
    } else {
        raise(x, exponent)
    }
}

/// The smallest integer has no positive twin and counts as 1 here, as in the game.
fn raise(mut x: f32, mut exponent: i32) -> f32 {
    if exponent == 0 {
        return 1.0;
    }
    let mut result = 1.0f32;
    while exponent > 1 {
        if exponent & 1 == 1 {
            result *= x;
        }
        exponent >>= 1;
        x *= x;
    }
    result * x
}

fn round(x: f32, digits: i32) -> f32 {
    let scale = if digits < 0 {
        raise(0.1, digits.wrapping_neg())
    } else {
        raise(10.0, digits)
    };
    floor(scale * x + 0.5) as f32 / scale
}

fn floor(x: f32) -> i32 {
    let cut = number_to_integer(x);
    if cut as f32 > x {
        cut.wrapping_sub(1)
    } else {
        cut
    }
}

fn inverse_root(x: f32) -> f32 {
    if x.abs() <= f32::EPSILON {
        return f32::MAX;
    }
    let half = x * 0.5;
    let mut y = f32::from_bits(0x5f37_59df_u32.wrapping_sub(((x.to_bits() as i32) >> 1) as u32));
    for _ in 0..4 {
        y *= 1.5 - half * y * y;
    }
    y
}

struct Tables {
    /// sin(k * pi / 199)
    sine: [f32; 200],
    /// atan((k * 6 / 199) squared)
    arc_tangent: [f32; 200],
}

fn tables() -> &'static Tables {
    static TABLES: OnceLock<Tables> = OnceLock::new();
    // The game's tables were printed with six decimals.
    let six_decimals = |v: f64| ((v * 1e6).round() / 1e6) as f32;
    TABLES.get_or_init(|| Tables {
        sine: std::array::from_fn(|k| {
            six_decimals((k as f64 * std::f64::consts::PI / 199.0).sin())
        }),
        arc_tangent: std::array::from_fn(|k| six_decimals((k as f64 * 6.0 / 199.0).powi(2).atan())),
    })
}

fn row(table: &[f32; 200], k: usize) -> f32 {
    table.get(k.min(199)).copied().unwrap_or(0.0)
}

/// The game cuts to 64 bits, keeps the low 32 without sign and stops at the last row. So huge numbers land anywhere,
/// mostly in row 0; so does what doesn't fit into 64 bits.
fn row_number(x: f32) -> usize {
    let fits = (-9_223_372_036_854_775_808.0..9_223_372_036_854_775_808.0).contains(&x);
    if fits {
        (x as i64 as u32).min(199) as usize
    } else {
        0
    }
}

fn sine(x: f32) -> f32 {
    use std::f32::consts::PI;
    if x.is_nan() {
        return 0.0;
    }
    let sign = if x > 0.0 { 1.0 } else { -1.0 };
    let mut a = x.abs() / (2.0 * PI);
    a = (a - floor(a) as f32) * (2.0 * PI);
    let half = if a > PI { -1.0 } else { 1.0 };
    a /= PI;
    a = (a - floor(a) as f32) * PI;
    let k = row_number(a * 200.0 / PI);
    let step = f32::from_bits(0x3c81_5386);
    let between = (a - k as f32 * step) / step;
    let table = &tables().sine;
    (between * row(table, k + 1) + (1.0 - between) * row(table, k)) * (half * sign)
}

fn arc_tangent(x: f32) -> f32 {
    if x.is_nan() {
        return 0.0;
    }
    let s = 1.0 / inverse_root(x.abs());
    let k = row_number(s * 200.0 / 6.0);
    let table = &tables().arc_tangent;
    let result = if k == 199 {
        let q = s * s / 494.0;
        let q = if q < 1.0 { q.max(0.0) } else { 1.0 };
        (1.0 - q) * row(table, 199) + q * std::f32::consts::FRAC_PI_2
    } else {
        let step = f32::from_bits(0x3cf6_feb7);
        let between = (s - k as f32 * step) / step;
        (1.0 - between) * row(table, k) + between * row(table, k + 1)
    };
    if x > 0.0 { result } else { -result }
}

fn arc_cosine(x: f32) -> f32 {
    if x < -1.0 {
        return f32::MIN;
    }
    if x > 1.0 {
        return f32::MAX;
    }
    if x.is_nan() {
        return 0.0;
    }
    // Not abs(): -0 keeps its sign.
    let a = if x < 0.0 { -x } else { x };
    let result = arc_tangent(1.0 / inverse_root(1.0 - a * a) / a);
    if x < 0.0 {
        std::f32::consts::PI - result
    } else {
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn numbers(op: Sum, a: i32, b: i32) -> i32 {
        sum(op, Value::Int(a), Value::Int(b), Value::None).int()
    }

    #[test]
    fn integers_wrap_and_never_stop() {
        assert_eq!(numbers(Sum::AddInt, i32::MAX, 1), i32::MIN);
        assert_eq!(
            (
                numbers(Sum::DivideInt, -7, 2),
                numbers(Sum::Remainder, -7, 2)
            ),
            (-3, -1)
        );
        assert_eq!(
            (numbers(Sum::DivideInt, 7, 0), numbers(Sum::Remainder, 7, 0)),
            (0, 0)
        );
        assert_eq!(
            (
                numbers(Sum::DivideInt, i32::MIN, -1),
                numbers(Sum::Remainder, i32::MIN, -1)
            ),
            (i32::MIN, 0)
        );
    }

    #[test]
    fn nobody_is_the_same_actor_as_nobody() {
        let nobody = [Value::None, Value::Symbol(0), Value::Symbol(u64::MAX)];
        for a in nobody {
            assert_eq!(
                sum(Sum::ActorSpace, a, Value::None, Value::None),
                Value::Symbol(u64::MAX)
            );
            assert_eq!(
                sum(Sum::ActorWord, a, Value::None, Value::None),
                Value::Int(0xffff)
            );
            assert_eq!(
                sum(Sum::SameActor, a, Value::Symbol(5), Value::None),
                Value::Flag(false)
            );
            for b in nobody {
                assert_eq!(sum(Sum::SameActor, a, b, Value::None), Value::Flag(true));
            }
        }
    }

    #[test]
    fn parts_of_a_text_count_letters() {
        assert_eq!(part("h\u{e9}llo".as_bytes(), 1, 2), "\u{e9}l".as_bytes());
        assert_eq!(part(b"abc", 2, i32::MAX), b"c");
        assert_eq!(part(b"abc", 9, 1), b"");
        assert_eq!(part(b"abcdef", -2, 5), b"ef");
        assert_eq!(part(b"abcdef", 3, -2), b"cdef");
    }
}
