//! `java.text.NumberFormat.getInstance`, `getNumberInstance`, `getIntegerInstance` and
//! `getPercentInstance` for the locales whose Java 25 symbols are held here, as pure functions:
//! what `format(long)`, `format(double)` and `parse(String)` answer, over the settings the
//! `NumberFormat` setters change.
//!
//! Every one of these factories answers a `DecimalFormat` whose pattern is a CLDR pattern
//! (`#,##0.###`, `#,##0`, `#,##0%`) with the locale's separators. The behaviour here was learnt by
//! running Java 25 (`tests/fixtures/number_format_locale/README.md`), not by reading the JDK:
//!
//! * a double of 2^-23 or more is formatted from its shortest decimal digits (the digits
//!   `Double.toString` prints), not from its binary value: `Double.MAX_VALUE` is
//!   `17976931348623157` and zeros. Below 2^-23 `DecimalFormat` prints other, longer digits for
//!   some doubles (2^-24 is `0.000000059604644775390625`, not `...39063`) once the format keeps
//!   fraction digits as far as the shortest ones reach, and for a subnormal it may choose other
//!   digits altogether (`1.0E-322` for `20 * Double.MIN_VALUE`, where `Double.toString` prints
//!   `9.9E-323`): those calls are not answered ([`Refusal::Unmodelled`]);
//! * those digits are rounded at the fraction digit the format keeps, by the format's rounding
//!   mode. A tie is a tie only when the digits are all there is: the exact binary value decides
//!   whether the shortest digits were rounded up, rounded down or exact (`1.005` is below a tie,
//!   `1.015` above);
//! * a percent format multiplies the double by 100 first (an IEEE product), a long exactly;
//! * `-0.0` and a negative that rounds to zero print `-0`.
//!
//! The model answers only what it has been compared with Java 25 on (the rows of
//! `tests/fixtures/number_format_locale/java25.txt`, which `fixture_number_format_locale.rs`
//! compares byte for byte; the tests in this file are a few hand-written cases); a setting or an
//! input outside it is `None`, and the caller counts the call.

use std::cmp::Ordering;

/// `java.math.RoundingMode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Rounding {
    Up,
    Down,
    Ceiling,
    Floor,
    HalfUp,
    HalfDown,
    HalfEven,
    Unnecessary,
}

impl Rounding {
    pub(crate) fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "UP" => Self::Up,
            "DOWN" => Self::Down,
            "CEILING" => Self::Ceiling,
            "FLOOR" => Self::Floor,
            "HALF_UP" => Self::HalfUp,
            "HALF_DOWN" => Self::HalfDown,
            "HALF_EVEN" => Self::HalfEven,
            "UNNECESSARY" => Self::Unnecessary,
            _ => return None,
        })
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Up => "UP",
            Self::Down => "DOWN",
            Self::Ceiling => "CEILING",
            Self::Floor => "FLOOR",
            Self::HalfUp => "HALF_UP",
            Self::HalfDown => "HALF_DOWN",
            Self::HalfEven => "HALF_EVEN",
            Self::Unnecessary => "UNNECESSARY",
        }
    }
}

/// Which factory made the format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Style {
    /// `getInstance` and `getNumberInstance`: `#,##0.###`.
    Number,
    /// `getIntegerInstance`: `#,##0`, parsing integers only, `HALF_EVEN`.
    Integer,
    /// `getPercentInstance`: `#,##0%`.
    Percent,
}

/// The separators of a locale family. `Root` is the root locale and every locale whose
/// symbols Java 25 spells the same (`en`, `en_US`, `en_GB`, `ja`, `ja_JP`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Symbols {
    Root,
    German,
    French,
    Italian,
}

impl Symbols {
    /// The symbols of the locale `(language, country)`, `None` for a locale not held.
    pub(crate) fn of_locale(language: &str, country: &str) -> Option<Self> {
        Some(match (language, country) {
            ("" | "en" | "ja", "") | ("en", "US" | "GB") | ("ja", "JP") => Self::Root,
            ("de", "" | "DE") => Self::German,
            ("fr", "" | "FR") => Self::French,
            ("it", "" | "IT") => Self::Italian,
            _ => return None,
        })
    }

    fn group(self) -> char {
        match self {
            Self::Root => ',',
            Self::German | Self::Italian => '.',
            Self::French => '\u{202f}',
        }
    }

    fn decimal(self) -> char {
        match self {
            Self::Root => '.',
            Self::German | Self::French | Self::Italian => ',',
        }
    }

    /// The text after a percent number: `%`, with a no-break space before it in German and
    /// French.
    fn percent_suffix(self) -> &'static str {
        match self {
            Self::Root | Self::Italian => "%",
            Self::German | Self::French => "\u{a0}%",
        }
    }
}

const INFINITY: char = '\u{221e}';
const NAN: &str = "NaN";

/// 2^-23. From this magnitude up, `DecimalFormat` prints a double with the shortest decimal digits
/// that identify it (`Double.toString`'s), the only digits this model has, whatever the fraction
/// digits it keeps. Below it, a double whose binary value has a short decimal expansion (a dyadic
/// rational such as 2^-24 or 3 * 2^-30, a subnormal such as `2 * Double.MIN_VALUE`) is printed
/// with other, longer digits when the format keeps fraction digits as far as the shortest ones
/// reach: 2^-24 is `0.00000005960464477539063` as a shortest text and
/// `0.000000059604644775390625` in `DecimalFormat`, which with `RoundingMode.UNNECESSARY` throws
/// at 23 fraction digits and does not at 24. This model cannot tell which doubles those are, so
/// it counts every one of them (`Refusal::Unmodelled`). A subnormal is counted unless the format
/// keeps so few fraction digits that it prints zero (`Format::digits_may_differ`).
const SHORTEST_DIGITS_FROM: f64 = 1.192_092_895_507_812_5e-7;

/// What a format cannot answer: the caller counts the call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// `ArithmeticException`, the rounding mode being `UNNECESSARY` and rounding needed.
    RoundingNeeded,
    /// An input whose Java digits this model does not derive: a double of 2^53 or more after
    /// the percent multiplication (Java prints some of them with more digits than the shortest:
    /// `2.0E23` is `19999999999999998` and zeros, an integer past 2^53 its exact digits), or one
    /// below 2^-23 for a format that keeps fraction digits up to the shortest digits or past them
    /// (see [`SHORTEST_DIGITS_FROM`]).
    Unmodelled,
}

/// The message of that `ArithmeticException`.
pub(crate) const ROUNDING_NEEDED: &str =
    "Rounding needed with the rounding mode being set to RoundingMode.UNNECESSARY";

/// The largest fraction-digit count and integer-digit count `DecimalFormat` formats with (340 and
/// 309): a setter keeps a larger count for the getters, but the text is laid out with these.
pub(crate) const MAX_FRACTION_SETTING: i32 = 340;
pub(crate) const MAX_INTEGER_SETTING: i32 = 309;

/// A `DecimalFormat` of the factories above and its settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Format {
    pub(crate) style: Style,
    pub(crate) symbols: Symbols,
    pub(crate) max_fraction: i32,
    pub(crate) min_fraction: i32,
    pub(crate) max_integer: i32,
    pub(crate) min_integer: i32,
    pub(crate) grouping: bool,
    pub(crate) rounding: Rounding,
    pub(crate) parse_integer_only: bool,
}

/// Decimal digits `0.d1d2… × 10^at`, no leading or trailing zero; zero is no digit and `at` 0.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Digits {
    digits: Vec<u8>,
    at: i64,
}

impl Digits {
    fn zero() -> Self {
        Self {
            digits: Vec::new(),
            at: 0,
        }
    }

    fn is_zero(&self) -> bool {
        self.digits.is_empty()
    }

    fn of_text(text: &str) -> Self {
        let mut digits: Vec<u8> = text.bytes().map(|digit| digit - b'0').collect();
        let at = digits.len() as i64;
        while digits.last() == Some(&0) {
            digits.pop();
        }
        if digits.is_empty() {
            return Self::zero();
        }
        Self { digits, at }
    }
}

impl Format {
    /// The format `factory` makes for `symbols`, as Java 25 makes it.
    pub(crate) fn new(style: Style, symbols: Symbols) -> Self {
        Self {
            style,
            symbols,
            max_fraction: match style {
                Style::Number => 3,
                Style::Integer | Style::Percent => 0,
            },
            min_fraction: 0,
            max_integer: i32::MAX,
            min_integer: 1,
            grouping: true,
            rounding: Rounding::HalfEven,
            parse_integer_only: style == Style::Integer,
        }
    }

    /// `setMaximumFractionDigits`.
    pub(crate) fn set_max_fraction(&mut self, count: i32) {
        let count = count.max(0);
        self.max_fraction = count;
        self.min_fraction = self.min_fraction.min(count);
    }

    /// `setMinimumFractionDigits`.
    pub(crate) fn set_min_fraction(&mut self, count: i32) {
        let count = count.max(0);
        self.min_fraction = count;
        self.max_fraction = self.max_fraction.max(count);
    }

    /// `setMaximumIntegerDigits`.
    pub(crate) fn set_max_integer(&mut self, count: i32) {
        let count = count.max(0);
        self.max_integer = count;
        self.min_integer = self.min_integer.min(count);
    }

    /// `setMinimumIntegerDigits`.
    pub(crate) fn set_min_integer(&mut self, count: i32) {
        let count = count.max(0);
        self.min_integer = count;
        self.max_integer = self.max_integer.max(count);
    }

    fn multiplier(&self) -> i64 {
        if self.style == Style::Percent { 100 } else { 1 }
    }

    fn suffix(&self) -> &'static str {
        if self.style == Style::Percent {
            self.symbols.percent_suffix()
        } else {
            ""
        }
    }

    fn wrap(&self, negative: bool, body: &str) -> String {
        let mut text = String::new();
        if negative {
            text.push('-');
        }
        text.push_str(body);
        text.push_str(self.suffix());
        text
    }

    /// `format(long)`.
    pub(crate) fn format_long(&self, value: i64) -> Result<String, Refusal> {
        let negative = value < 0;
        let magnitude = u128::from(value.unsigned_abs()) * self.multiplier() as u128;
        let digits = Digits::of_text(&magnitude.to_string());
        Ok(self.wrap(negative, &self.assemble(&digits, true)))
    }

    /// `format(double)`.
    pub(crate) fn format_double(&self, value: f64) -> Result<String, Refusal> {
        if value.is_nan() {
            return Ok(NAN.to_owned());
        }
        let negative = value.is_sign_negative();
        let scaled = if self.multiplier() == 1 {
            value
        } else {
            value * self.multiplier() as f64
        };
        if scaled.is_infinite() {
            return Ok(self.wrap(negative, &INFINITY.to_string()));
        }
        let magnitude = scaled.abs();
        if magnitude >= 9_007_199_254_740_992.0 {
            return Err(Refusal::Unmodelled);
        }
        let digits = if magnitude == 0.0 {
            Digits::zero()
        } else {
            let (digits, exponent) = crate::runtime::jdk_float_text::shortest_digits(magnitude, false);
            Digits {
                digits,
                at: i64::from(exponent) + 1,
            }
        };
        if self.digits_may_differ(&digits, magnitude) {
            return Err(Refusal::Unmodelled);
        }
        let digits = self.round(digits, magnitude, negative)?;
        Ok(self.wrap(negative, &self.assemble(&digits, false)))
    }

    /// Whether `DecimalFormat` may print other digits for `magnitude` than the shortest `digits`
    /// this model has (see [`SHORTEST_DIGITS_FROM`]), so that the answer cannot be proven.
    ///
    /// * Below 2^-23 the digits `DecimalFormat` rounds are the shortest ones, or the exact
    ///   expansion of a dyadic rational, which is longer. Cut shorter than the shortest ones the
    ///   rounding is the same either way, so only a format that keeps fraction digits up to the
    ///   last of them or past it is in doubt.
    /// * A subnormal has so few significant bits that `DecimalFormat` may choose a shorter text
    ///   than `Double.toString` (`1.0E-322`, not `9.9E-323`, for `20 * Double.MIN_VALUE`), and one
    ///   decimal place further left. Only a format that keeps too few fraction digits for either
    ///   to show a digit is certain: it prints zero.
    fn digits_may_differ(&self, digits: &Digits, magnitude: f64) -> bool {
        if digits.is_zero() {
            return false;
        }
        let reach = digits.at + i64::from(self.max_fraction);
        if magnitude < f64::MIN_POSITIVE {
            return reach + 1 >= 0;
        }
        magnitude < SHORTEST_DIGITS_FROM && reach >= digits.digits.len() as i64
    }

    /// The digits cut at `max_fraction` fraction digits.
    fn round(&self, digits: Digits, magnitude: f64, negative: bool) -> Result<Digits, Refusal> {
        if digits.is_zero() {
            return Ok(digits);
        }
        let keep = digits.at + i64::from(self.max_fraction);
        if keep < 0 {
            return Ok(Digits::zero());
        }
        if keep >= digits.digits.len() as i64 {
            return Ok(digits);
        }
        let keep = keep as usize;
        let up = self.rounds_up(&digits, keep, magnitude, negative)?;
        if keep == 0 {
            return Ok(if up {
                Digits {
                    digits: vec![1],
                    at: digits.at + 1,
                }
            } else {
                Digits::zero()
            });
        }
        let mut kept = digits.digits[..keep].to_vec();
        let mut at = digits.at;
        if up {
            let mut index = keep;
            loop {
                if index == 0 {
                    kept = vec![1];
                    at += 1;
                    break;
                }
                index -= 1;
                if kept[index] == 9 {
                    kept.truncate(index);
                } else {
                    kept[index] += 1;
                    break;
                }
            }
        }
        while kept.last() == Some(&0) {
            kept.pop();
        }
        if kept.is_empty() {
            return Ok(Digits::zero());
        }
        Ok(Digits { digits: kept, at })
    }

    /// Whether the digits cut at `keep` round up.
    fn rounds_up(
        &self,
        all: &Digits,
        keep: usize,
        magnitude: f64,
        negative: bool,
    ) -> Result<bool, Refusal> {
        let digits = &all.digits;
        let first = digits[keep];
        let rest_nonzero = |from: usize| digits[from..].iter().any(|&digit| digit != 0);
        Ok(match self.rounding {
            Rounding::Up => rest_nonzero(keep),
            Rounding::Down => false,
            Rounding::Ceiling => rest_nonzero(keep) && !negative,
            Rounding::Floor => rest_nonzero(keep) && negative,
            Rounding::HalfUp | Rounding::HalfDown => {
                if first > 5 {
                    true
                } else if first == 5 {
                    if keep != digits.len() - 1 {
                        true
                    } else {
                        match shortest_against_exact(all, magnitude) {
                            // The digits are exactly the value: a true tie.
                            Ordering::Equal => self.rounding == Rounding::HalfUp,
                            // The digits are above the value: it is below the tie.
                            Ordering::Greater => false,
                            Ordering::Less => true,
                        }
                    }
                } else {
                    false
                }
            }
            Rounding::HalfEven => {
                if first > 5 {
                    true
                } else if first == 5 {
                    if keep == digits.len() - 1 {
                        match shortest_against_exact(all, magnitude) {
                            Ordering::Greater => false,
                            Ordering::Less => true,
                            Ordering::Equal => keep > 0 && !digits[keep - 1].is_multiple_of(2),
                        }
                    } else {
                        rest_nonzero(keep + 1)
                    }
                } else {
                    false
                }
            }
            Rounding::Unnecessary => {
                if rest_nonzero(keep) {
                    return Err(Refusal::RoundingNeeded);
                }
                false
            }
        })
    }

    /// The text of `digits` as `subformat` lays it out: the integer digits grouped and padded,
    /// the decimal separator and the fraction digits.
    fn assemble(&self, digits: &Digits, integer: bool) -> String {
        let max_integer = i64::from(self.max_integer.min(MAX_INTEGER_SETTING));
        let min_integer = i64::from(self.min_integer.min(MAX_INTEGER_SETTING));
        let max_fraction = i64::from(self.max_fraction.min(MAX_FRACTION_SETTING));
        let min_fraction = i64::from(self.min_fraction.min(MAX_FRACTION_SETTING));
        let mut out = String::new();
        let mut count = min_integer;
        let mut index = 0usize;
        if digits.at > 0 && count < digits.at {
            count = digits.at;
        }
        if count > max_integer {
            count = max_integer;
            index = (digits.at - count) as usize;
        }
        let group = self.symbols.group();
        let mut place = count - 1;
        while place >= 0 {
            if place < digits.at && index < digits.digits.len() {
                out.push(char::from(b'0' + digits.digits[index]));
                index += 1;
            } else {
                out.push('0');
            }
            if self.grouping && place > 0 && place % 3 == 0 {
                out.push(group);
            }
            place -= 1;
        }
        let fraction_present = min_fraction > 0 || (!integer && index < digits.digits.len());
        if !fraction_present && out.is_empty() {
            out.push('0');
        }
        if fraction_present {
            out.push(self.symbols.decimal());
        }
        let mut position = 0i64;
        while position < max_fraction {
            if position >= min_fraction && (integer || index >= digits.digits.len()) {
                break;
            }
            if -1 - position > digits.at - 1 {
                out.push('0');
                position += 1;
                continue;
            }
            if !integer && index < digits.digits.len() {
                out.push(char::from(b'0' + digits.digits[index]));
                index += 1;
            } else {
                out.push('0');
            }
            position += 1;
        }
        out
    }
}

/// How the shortest `digits` of `magnitude` compare with its exact binary value: `Greater` when
/// the digits are above it (they were rounded up), `Less` below, `Equal` when exact.
fn shortest_against_exact(digits: &Digits, magnitude: f64) -> Ordering {
    // `{:e}` with every digit gives `d.ddd…e<exp>`, the exact expansion.
    let exact = format!("{magnitude:.800e}");
    let (mantissa, exponent) = exact.split_once('e').unwrap_or((&exact, "0"));
    let exponent: i64 = exponent.parse().unwrap_or(0);
    let exact_digits: Vec<u8> = mantissa
        .bytes()
        .filter(u8::is_ascii_digit)
        .map(|digit| digit - b'0')
        .collect();
    // The exact value is `0.d1d2… × 10^(exponent + 1)`.
    let exact_at = exponent + 1;
    match digits.at.cmp(&exact_at) {
        Ordering::Equal => {}
        other => return other,
    }
    let length = digits.digits.len().max(exact_digits.len());
    for index in 0..length {
        let ours = digits.digits.get(index).copied().unwrap_or(0);
        let theirs = exact_digits.get(index).copied().unwrap_or(0);
        match ours.cmp(&theirs) {
            Ordering::Equal => {}
            other => return other,
        }
    }
    Ordering::Equal
}

/// What `parse(String)` answers: a `Long` or a `Double`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Parsed {
    Long(i64),
    Double(f64),
}

impl Format {
    /// `parse(String)`: `Some(Some(number))`, or `Some(None)` for the `ParseException` the JDK
    /// throws, or `None` for a text this model does not read (a character past ASCII and the
    /// few the locales spell their symbols with: Java reads every Unicode decimal digit).
    pub(crate) fn parse(&self, text: &str) -> Option<Option<Parsed>> {
        let chars: Vec<char> = text.chars().collect();
        if chars
            .iter()
            .any(|&ch| !(ch.is_ascii() || matches!(ch, '\u{a0}' | '\u{202f}' | '\u{221e}')))
        {
            return None;
        }
        // Java reads an `E` as an exponent in any `DecimalFormat`.
        if chars.contains(&'E') {
            return None;
        }
        // When only integers are read, Java's handling of the text after the decimal separator
        // is learnt only where a digit stands right before the separator and no percent suffix
        // follows (`5.5` is 5); a separator with no digit before it, or one read before a
        // percent suffix, is not modelled.
        if self.parse_integer_only
            && let Some(point) = chars.iter().position(|&ch| ch == self.symbols.decimal())
            && (self.style == Style::Percent || point == 0 || !chars[point - 1].is_ascii_digit())
        {
            return None;
        }
        let at = |position: usize, wanted: &str| {
            wanted
                .chars()
                .enumerate()
                .all(|(index, ch)| chars.get(position + index) == Some(&ch))
        };
        if at(0, NAN) {
            return Some(Some(Parsed::Double(f64::NAN)));
        }
        // The positive prefix is empty and matches; the negative `-` matches too, and the
        // longer prefix wins.
        let negative_prefix = at(0, "-");
        let mut position = usize::from(negative_prefix);
        let mut infinite = false;
        let mut digits: Vec<u8> = Vec::new();
        let mut decimal_at: i64 = 0;
        if at(position, "\u{221e}") {
            position += 1;
            infinite = true;
        } else {
            let group = self.symbols.group();
            let decimal = self.symbols.decimal();
            let mut saw_decimal = false;
            let mut saw_digit = false;
            let mut digit_count: i64 = 0;
            let mut backup: Option<usize> = None;
            while position < chars.len() {
                let ch = chars[position];
                if ch.is_ascii_digit() {
                    let digit = ch as u8 - b'0';
                    backup = None;
                    saw_digit = true;
                    if digit == 0 && digits.is_empty() {
                        if saw_decimal {
                            decimal_at -= 1;
                        }
                    } else {
                        digit_count += 1;
                        digits.push(digit);
                    }
                } else if ch == decimal {
                    if self.parse_integer_only || saw_decimal {
                        break;
                    }
                    decimal_at = digit_count;
                    saw_decimal = true;
                } else if ch == group && self.grouping {
                    if saw_decimal {
                        break;
                    }
                    backup = Some(position);
                } else {
                    break;
                }
                position += 1;
            }
            if let Some(backed) = backup {
                position = backed;
            }
            if !saw_decimal {
                decimal_at = digit_count;
            }
            if !saw_digit && digit_count == 0 {
                return Some(None);
            }
        }
        // The suffix: the same for both signs, so it must follow the number.
        let suffix = self.suffix();
        if !at(position, suffix) {
            return Some(None);
        }
        let positive = !negative_prefix;
        if infinite {
            return Some(Some(Parsed::Double(if positive {
                f64::INFINITY
            } else {
                f64::NEG_INFINITY
            })));
        }
        Some(Some(self.number_of(positive, digits, decimal_at)))
    }

    fn number_of(&self, positive: bool, mut digits: Vec<u8>, decimal_at: i64) -> Parsed {
        while digits.last() == Some(&0) {
            digits.pop();
        }
        let multiplier = self.multiplier();
        // `DigitList.fitsIntoLong`: whole, at most 19 digits, and a 19-digit one below 2^63
        // (2^63 itself only as a negative).
        let count = digits.len() as i64;
        let min_rep = b"9223372036854775808";
        let (fits, long_minimum) = if count == 0 {
            (positive || self.parse_integer_only, false)
        } else if decimal_at < count || decimal_at > 19 {
            (false, false)
        } else if decimal_at < 19 {
            (true, false)
        } else {
            let mut verdict = None;
            for (index, &digit) in digits.iter().enumerate() {
                let max = min_rep[index] - b'0';
                if digit > max {
                    verdict = Some(false);
                    break;
                }
                if digit < max {
                    verdict = Some(true);
                    break;
                }
            }
            match verdict {
                Some(verdict) => (verdict, false),
                // The digits are a prefix of 2^63's: below it when zeros follow them, else
                // equal to it, which only a negative number holds.
                None if count < decimal_at => (true, false),
                None => (!positive, !positive),
            }
        };
        let magnitude_double = || -> f64 {
            if digits.is_empty() {
                return 0.0;
            }
            let text: String = digits
                .iter()
                .map(|&digit| char::from(b'0' + digit))
                .collect();
            format!("0.{text}e{decimal_at}").parse().unwrap_or(0.0)
        };
        let mut got_double = !fits;
        let mut double_result = 0.0f64;
        let mut long_result = 0i64;
        if got_double {
            double_result = magnitude_double();
        } else if long_minimum {
            long_result = i64::MIN;
        } else if count != 0 {
            let mut value: i128 = 0;
            for &digit in &digits {
                value = value * 10 + i128::from(digit);
            }
            for _ in count..decimal_at {
                value *= 10;
            }
            long_result = value as i64;
        }
        if multiplier != 1 {
            if got_double {
                double_result /= multiplier as f64;
            } else if long_result % multiplier == 0 {
                long_result /= multiplier;
            } else {
                double_result = long_result as f64 / multiplier as f64;
                got_double = true;
            }
        }
        if !positive && !long_minimum {
            double_result = -double_result;
            long_result = long_result.wrapping_neg();
        }
        if multiplier != 1 && got_double {
            long_result = double_result as i64;
            got_double = (double_result != long_result as f64
                || (double_result == 0.0 && double_result.is_sign_negative()))
                && !self.parse_integer_only;
        }
        if got_double {
            Parsed::Double(double_result)
        } else {
            Parsed::Long(long_result)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn format(style: Style, symbols: Symbols) -> Format {
        Format::new(style, symbols)
    }

    /// Rows of Java 25's own output (`java25.txt` of the fixture, and the differential).
    #[test]
    fn defaults_follow_java() {
        let us = format(Style::Number, Symbols::Root);
        assert_eq!(us.format_long(1_234_567).unwrap(), "1,234,567");
        assert_eq!(us.format_double(1_234_567.891).unwrap(), "1,234,567.891");
        assert_eq!(us.format_double(-0.0).unwrap(), "-0");
        assert_eq!(us.format_double(f64::NAN).unwrap(), "NaN");
        assert_eq!(us.format_double(f64::NEG_INFINITY).unwrap(), "-\u{221e}");
        let fr = format(Style::Percent, Symbols::French);
        assert_eq!(
            fr.format_long(1_234_567).unwrap(),
            "123\u{202f}456\u{202f}700\u{a0}%"
        );
        let de = format(Style::Number, Symbols::German);
        assert_eq!(de.format_double(1_234_567.891).unwrap(), "1.234.567,891");
        let integer = format(Style::Integer, Symbols::Italian);
        assert_eq!(integer.format_double(0.1234).unwrap(), "0");
    }

    /// `1.005` and `1.015` are below their decimal ties and `1.135` above: the digits Java
    /// prints are the shortest ones, but the tie is decided by the binary value.
    #[test]
    fn a_tie_is_decided_by_the_binary_value() {
        let mut f = format(Style::Number, Symbols::Root);
        f.set_max_fraction(2);
        f.rounding = Rounding::HalfUp;
        assert_eq!(f.format_double(1.005).unwrap(), "1");
        assert_eq!(f.format_double(1.015).unwrap(), "1.01");
        assert_eq!(f.format_double(1.135).unwrap(), "1.14");
        f.rounding = Rounding::HalfEven;
        assert_eq!(f.format_double(1.135).unwrap(), "1.14");
        f.set_max_fraction(0);
        assert_eq!(f.format_double(2.5).unwrap(), "2");
        assert_eq!(f.format_double(3.5).unwrap(), "4");
    }

    #[test]
    fn unnecessary_rounding_needs_none() {
        let mut f = format(Style::Number, Symbols::Root);
        f.rounding = Rounding::Unnecessary;
        f.set_max_fraction(2);
        assert_eq!(f.format_double(1.25).unwrap(), "1.25");
        assert_eq!(f.format_double(1.234), Err(Refusal::RoundingNeeded));
    }

    #[test]
    fn doubles_of_two_to_the_53_are_not_answered() {
        let f = format(Style::Number, Symbols::Root);
        assert_eq!(
            f.format_double(9_007_199_254_740_991.0).unwrap(),
            "9,007,199,254,740,991"
        );
        assert_eq!(
            f.format_double(9_007_199_254_740_992.0),
            Err(Refusal::Unmodelled)
        );
        // Java 25 prints 2.0E23 as 199,999,999,999,999,980,000,000.
        assert_eq!(f.format_double(2e23), Err(Refusal::Unmodelled));
        // The percent product counts.
        let p = format(Style::Percent, Symbols::Root);
        assert_eq!(p.format_double(1e14), Err(Refusal::Unmodelled));
    }

    /// Below 2^-23 the digits are not provably Java's once the format keeps fraction digits up to
    /// the shortest ones; cut shorter, or for 2^-23 itself, they are
    /// (`tests/fixtures/number_format_locale` holds Java's rows).
    #[test]
    fn doubles_below_two_to_the_minus_23_are_answered_only_where_provable() {
        assert_eq!(SHORTEST_DIGITS_FROM, 2f64.powi(-23));
        let mut f = format(Style::Number, Symbols::Root);
        let p24 = 2f64.powi(-24);
        f.set_max_fraction(22);
        assert_eq!(f.format_double(p24).unwrap(), "0.0000000596046447753906");
        for fraction in [23, 24, 25, 340] {
            f.set_max_fraction(fraction);
            assert_eq!(f.format_double(p24), Err(Refusal::Unmodelled), "{fraction}");
        }
        f.rounding = Rounding::Unnecessary;
        f.set_max_fraction(23);
        assert_eq!(f.format_double(p24), Err(Refusal::Unmodelled));
        f.set_max_fraction(22);
        assert_eq!(f.format_double(p24), Err(Refusal::RoundingNeeded));
        // 2^-23 itself and everything above it keep the shortest digits.
        f.rounding = Rounding::HalfEven;
        f.set_max_fraction(340);
        assert_eq!(
            f.format_double(2f64.powi(-23)).unwrap(),
            "0.00000011920928955078125"
        );
        // A subnormal prints zero when no digit of it can show, and is counted otherwise.
        let min2 = 2.0 * f64::from_bits(1);
        for fraction in [0, 3, 22, 321] {
            f.set_max_fraction(fraction);
            assert_eq!(f.format_double(min2).unwrap(), "0", "{fraction}");
        }
        for fraction in [322, 323, 340] {
            f.set_max_fraction(fraction);
            assert_eq!(
                f.format_double(min2),
                Err(Refusal::Unmodelled),
                "{fraction}"
            );
        }
        // Zero is no tiny double.
        f.set_max_fraction(340);
        assert_eq!(f.format_double(0.0).unwrap(), "0");
        // The percent product decides: 2^-31 * 100 is below 2^-23, 2^-24 * 100 is not.
        let mut p = format(Style::Percent, Symbols::Root);
        p.set_max_fraction(340);
        assert_eq!(p.format_double(2f64.powi(-31)), Err(Refusal::Unmodelled));
        assert!(p.format_double(p24).is_ok());
    }

    #[test]
    fn parse_follows_the_jdk_rules() {
        let us = format(Style::Number, Symbols::Root);
        assert_eq!(
            us.parse("1,234,567.891"),
            Some(Some(Parsed::Double(1_234_567.891)))
        );
        assert_eq!(us.parse("1,234,567"), Some(Some(Parsed::Long(1_234_567))));
        assert_eq!(us.parse("1234abc"), Some(Some(Parsed::Long(1234))));
        assert_eq!(us.parse("+1234"), Some(None));
        assert_eq!(
            us.parse("-0")
                .map(|p| p
                    .map(|p| matches!(p, Parsed::Double(v) if v == 0.0 && v.is_sign_negative()))),
            Some(Some(true))
        );
        assert_eq!(
            us.parse("9223372036854775808"),
            Some(Some(Parsed::Double(9.223372036854776e18)))
        );
        assert_eq!(
            us.parse("-9223372036854775808"),
            Some(Some(Parsed::Long(i64::MIN)))
        );
        // `E` reads as an exponent in Java, and a Unicode digit as a digit: not modelled.
        assert_eq!(us.parse("1.5E3"), None);
        assert_eq!(us.parse("\u{661}"), None);
        let pct = format(Style::Percent, Symbols::German);
        assert_eq!(pct.parse("12\u{a0}%"), Some(Some(Parsed::Double(0.12))));
        assert_eq!(pct.parse("12%"), Some(None));
        assert_eq!(pct.parse("-0\u{a0}%").map(|p| p.is_some()), Some(true));
    }

    #[test]
    fn integer_only_parsing_leaves_a_separator_after_a_digit_to_java() {
        let integer = format(Style::Integer, Symbols::Root);
        assert_eq!(integer.parse("1,234.9"), Some(Some(Parsed::Long(1234))));
        // Java's reading of a separator with no digit before it is not modelled.
        assert_eq!(integer.parse(".5"), None);
        assert_eq!(integer.parse(",.5"), None);
    }

    #[test]
    fn setters_keep_the_minimum_below_the_maximum() {
        let mut f = format(Style::Number, Symbols::Root);
        f.set_min_fraction(3);
        f.set_max_fraction(1);
        assert_eq!((f.min_fraction, f.max_fraction), (1, 1));
        assert_eq!(f.format_double(1.5).unwrap(), "1.5");
        f.set_max_fraction(-4);
        assert_eq!(f.max_fraction, 0);
        // A count past 340 (309 integer digits) is kept for the getters; the text is laid out
        // with the cap.
        f.set_max_fraction(i32::MAX);
        assert_eq!(f.max_fraction, i32::MAX);
        assert_eq!(f.format_double(1.5).unwrap(), "1.5");
        f.set_min_integer(400);
        assert_eq!((f.min_integer, f.max_integer), (400, i32::MAX));
        assert_eq!(f.format_long(7).unwrap().replace(',', "").len(), 309);
    }

    #[test]
    fn locales_without_their_own_symbols_are_not_held() {
        assert_eq!(Symbols::of_locale("de", "CH"), None);
        assert_eq!(Symbols::of_locale("fr", "CA"), None);
        assert_eq!(Symbols::of_locale("zh", "CN"), None);
        assert_eq!(Symbols::of_locale("de", ""), Some(Symbols::German));
        assert_eq!(Symbols::of_locale("ja", "JP"), Some(Symbols::Root));
    }
}
