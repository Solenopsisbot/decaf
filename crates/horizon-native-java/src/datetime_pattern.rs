//! `DateTimeFormatter.ofPattern`'s pattern language: what a pattern builds and what it throws.
//!
//! A pattern is read left to right, like the JDK does: a run of one ASCII letter is a field, a
//! quoted text is a literal, `[` and `]` bracket an optional section, `{`, `}` and `#` are
//! reserved, any other character is a literal of its own. The result is either the formatter's
//! `toString()` (the printer/parser the pattern built, which is a function of the pattern alone,
//! never of a locale) or the `IllegalArgumentException` message of the first thing wrong.
//!
//! Every answer here is a row of `tests/fixtures/datetime_formatter/java25.txt`: [`LETTERS`] is
//! the result of every letter `A-Za-z` but `p` repeated one to 25 times, copied from Java 25;
//! the layout (literals, quotes, sections, the order errors are found in) is checked by that
//! fixture's pattern rows. What is not shown there is [`Outcome::Unmodelled`]: a run of more than
//! 25 letters, the pad letter `p`, a character outside the Basic Multilingual Plane (Java
//! reads such a pattern in UTF-16 units).

/// What a pattern does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// A formatter: its `toString()`.
    Formatter(String),
    /// `IllegalArgumentException` with this message.
    Rejected(String),
    /// A pattern this model has no row for: the call is counted.
    Unmodelled,
}

/// `(letter, first count, last count, is an error, text)`: the field one letter repeated `count`
/// times builds, or the message it is rejected with. `{n}` is the count, `{c}` the letter.
const LETTERS: &[(char, usize, usize, bool, &str)] = &[
    ('A', 1, 18, false, "Value(MilliOfDay,{n},19,NOT_NEGATIVE)"),
    ('A', 19, 19, false, "Value(MilliOfDay,{n})"),
    (
        'A',
        20,
        25,
        true,
        "The minimum width must be from 1 to 19 inclusive but was {n}",
    ),
    ('B', 1, 1, false, "DayPeriod(SHORT)"),
    ('B', 2, 3, true, "Wrong number of pattern letters: {c}"),
    ('B', 4, 4, false, "DayPeriod(FULL)"),
    ('B', 5, 5, false, "DayPeriod(NARROW)"),
    ('B', 6, 25, true, "Wrong number of pattern letters: {c}"),
    ('C', 1, 25, true, "Unknown pattern letter: {c}"),
    ('D', 1, 1, false, "Value(DayOfYear)"),
    ('D', 2, 2, false, "Value(DayOfYear,{n},3,NOT_NEGATIVE)"),
    ('D', 3, 3, false, "Value(DayOfYear,{n})"),
    ('D', 4, 25, true, "Too many pattern letters: {c}"),
    ('E', 1, 3, false, "Text(DayOfWeek,SHORT)"),
    ('E', 4, 4, false, "Text(DayOfWeek)"),
    ('E', 5, 5, false, "Text(DayOfWeek,NARROW)"),
    ('E', 6, 25, true, "Too many pattern letters: {c}"),
    ('F', 1, 1, false, "Value(AlignedWeekOfMonth)"),
    ('F', 2, 25, true, "Too many pattern letters: {c}"),
    ('G', 1, 3, false, "Text(Era,SHORT)"),
    ('G', 4, 4, false, "Text(Era)"),
    ('G', 5, 5, false, "Text(Era,NARROW)"),
    ('G', 6, 25, true, "Too many pattern letters: {c}"),
    ('H', 1, 1, false, "Value(HourOfDay)"),
    ('H', 2, 2, false, "Value(HourOfDay,{n})"),
    ('H', 3, 25, true, "Too many pattern letters: {c}"),
    ('I', 1, 25, true, "Unknown pattern letter: {c}"),
    ('J', 1, 25, true, "Unknown pattern letter: {c}"),
    ('K', 1, 1, false, "Value(HourOfAmPm)"),
    ('K', 2, 2, false, "Value(HourOfAmPm,{n})"),
    ('K', 3, 25, true, "Too many pattern letters: {c}"),
    ('L', 1, 1, false, "Value(MonthOfYear)"),
    ('L', 2, 2, false, "Value(MonthOfYear,{n})"),
    ('L', 3, 3, false, "Text(MonthOfYear,SHORT_STANDALONE)"),
    ('L', 4, 4, false, "Text(MonthOfYear,FULL_STANDALONE)"),
    ('L', 5, 5, false, "Text(MonthOfYear,NARROW_STANDALONE)"),
    ('L', 6, 25, true, "Too many pattern letters: {c}"),
    ('M', 1, 1, false, "Value(MonthOfYear)"),
    ('M', 2, 2, false, "Value(MonthOfYear,{n})"),
    ('M', 3, 3, false, "Text(MonthOfYear,SHORT)"),
    ('M', 4, 4, false, "Text(MonthOfYear)"),
    ('M', 5, 5, false, "Text(MonthOfYear,NARROW)"),
    ('M', 6, 25, true, "Too many pattern letters: {c}"),
    ('N', 1, 18, false, "Value(NanoOfDay,{n},19,NOT_NEGATIVE)"),
    ('N', 19, 19, false, "Value(NanoOfDay,{n})"),
    (
        'N',
        20,
        25,
        true,
        "The minimum width must be from 1 to 19 inclusive but was {n}",
    ),
    ('O', 1, 1, false, "LocalizedOffset(SHORT)"),
    ('O', 2, 3, true, "Pattern letter count must be 1 or 4: {c}"),
    ('O', 4, 4, false, "LocalizedOffset(FULL)"),
    ('O', 5, 25, true, "Pattern letter count must be 1 or 4: {c}"),
    ('P', 1, 25, true, "Unknown pattern letter: {c}"),
    ('Q', 1, 1, false, "Value(QuarterOfYear)"),
    ('Q', 2, 2, false, "Value(QuarterOfYear,{n})"),
    ('Q', 3, 3, false, "Text(QuarterOfYear,SHORT)"),
    ('Q', 4, 4, false, "Text(QuarterOfYear)"),
    ('Q', 5, 5, false, "Text(QuarterOfYear,NARROW)"),
    ('Q', 6, 25, true, "Too many pattern letters: {c}"),
    ('R', 1, 25, true, "Unknown pattern letter: {c}"),
    ('S', 1, 9, false, "Fraction(NanoOfSecond,{n},{n})"),
    (
        'S',
        10,
        25,
        true,
        "Minimum width must be from 0 to 9 inclusive but was {n}",
    ),
    ('T', 1, 25, true, "Unknown pattern letter: {c}"),
    ('U', 1, 25, true, "Unknown pattern letter: {c}"),
    ('V', 1, 1, true, "Pattern letter count must be 2: {c}"),
    ('V', 2, 2, false, "ZoneId()"),
    ('V', 3, 25, true, "Pattern letter count must be 2: {c}"),
    ('W', 1, 1, false, "Localized(WeekOfMonth,{n})"),
    ('W', 2, 25, true, "Too many pattern letters: {c}"),
    ('X', 1, 1, false, "Offset(+HHmm,'Z')"),
    ('X', 2, 2, false, "Offset(+HHMM,'Z')"),
    ('X', 3, 3, false, "Offset(+HH:MM,'Z')"),
    ('X', 4, 4, false, "Offset(+HHMMss,'Z')"),
    ('X', 5, 5, false, "Offset(+HH:MM:ss,'Z')"),
    ('X', 6, 25, true, "Too many pattern letters: {c}"),
    ('Y', 1, 1, false, "Localized(WeekBasedYear)"),
    (
        'Y',
        2,
        2,
        false,
        "Localized(ReducedValue(WeekBasedYear,{n},{n},2000-01-01))",
    ),
    ('Y', 3, 3, false, "Localized(WeekBasedYear,{n},19,NORMAL)"),
    (
        'Y',
        4,
        18,
        false,
        "Localized(WeekBasedYear,{n},19,EXCEEDS_PAD)",
    ),
    (
        'Y',
        19,
        19,
        false,
        "Localized(WeekBasedYear,{n},{n},EXCEEDS_PAD)",
    ),
    (
        'Y',
        20,
        25,
        false,
        "Localized(WeekBasedYear,{n},19,EXCEEDS_PAD)",
    ),
    ('Z', 1, 3, false, "Offset(+HHMM,'+0000')"),
    ('Z', 4, 4, false, "LocalizedOffset(FULL)"),
    ('Z', 5, 5, false, "Offset(+HH:MM:ss,'Z')"),
    ('Z', 6, 25, true, "Too many pattern letters: {c}"),
    ('a', 1, 1, false, "Text(AmPmOfDay,SHORT)"),
    ('a', 2, 25, true, "Too many pattern letters: {c}"),
    ('b', 1, 25, true, "Unknown pattern letter: {c}"),
    ('c', 1, 1, false, "Localized(DayOfWeek,{n})"),
    ('c', 2, 2, true, "Invalid pattern \"cc\""),
    ('c', 3, 3, false, "Text(DayOfWeek,SHORT_STANDALONE)"),
    ('c', 4, 4, false, "Text(DayOfWeek,FULL_STANDALONE)"),
    ('c', 5, 5, false, "Text(DayOfWeek,NARROW_STANDALONE)"),
    ('c', 6, 25, true, "Too many pattern letters: {c}"),
    ('d', 1, 1, false, "Value(DayOfMonth)"),
    ('d', 2, 2, false, "Value(DayOfMonth,{n})"),
    ('d', 3, 25, true, "Too many pattern letters: {c}"),
    ('e', 1, 2, false, "Localized(DayOfWeek,{n})"),
    ('e', 3, 3, false, "Text(DayOfWeek,SHORT)"),
    ('e', 4, 4, false, "Text(DayOfWeek)"),
    ('e', 5, 5, false, "Text(DayOfWeek,NARROW)"),
    ('e', 6, 25, true, "Too many pattern letters: {c}"),
    ('f', 1, 25, true, "Unknown pattern letter: {c}"),
    ('g', 1, 1, false, "Value(ModifiedJulianDay)"),
    ('g', 2, 18, false, "Value(ModifiedJulianDay,{n},19,NORMAL)"),
    (
        'g',
        19,
        19,
        false,
        "Value(ModifiedJulianDay,{n},{n},NORMAL)",
    ),
    (
        'g',
        20,
        25,
        true,
        "The minimum width must be from 1 to 19 inclusive but was {n}",
    ),
    ('h', 1, 1, false, "Value(ClockHourOfAmPm)"),
    ('h', 2, 2, false, "Value(ClockHourOfAmPm,{n})"),
    ('h', 3, 25, true, "Too many pattern letters: {c}"),
    ('i', 1, 25, true, "Unknown pattern letter: {c}"),
    ('j', 1, 25, true, "Unknown pattern letter: {c}"),
    ('k', 1, 1, false, "Value(ClockHourOfDay)"),
    ('k', 2, 2, false, "Value(ClockHourOfDay,{n})"),
    ('k', 3, 25, true, "Too many pattern letters: {c}"),
    ('l', 1, 25, true, "Unknown pattern letter: {c}"),
    ('m', 1, 1, false, "Value(MinuteOfHour)"),
    ('m', 2, 2, false, "Value(MinuteOfHour,{n})"),
    ('m', 3, 25, true, "Too many pattern letters: {c}"),
    ('n', 1, 18, false, "Value(NanoOfSecond,{n},19,NOT_NEGATIVE)"),
    ('n', 19, 19, false, "Value(NanoOfSecond,{n})"),
    (
        'n',
        20,
        25,
        true,
        "The minimum width must be from 1 to 19 inclusive but was {n}",
    ),
    ('o', 1, 25, true, "Unknown pattern letter: {c}"),
    ('q', 1, 1, false, "Value(QuarterOfYear)"),
    ('q', 2, 2, false, "Value(QuarterOfYear,{n})"),
    ('q', 3, 3, false, "Text(QuarterOfYear,SHORT_STANDALONE)"),
    ('q', 4, 4, false, "Text(QuarterOfYear,FULL_STANDALONE)"),
    ('q', 5, 5, false, "Text(QuarterOfYear,NARROW_STANDALONE)"),
    ('q', 6, 25, true, "Too many pattern letters: {c}"),
    ('r', 1, 25, true, "Unknown pattern letter: {c}"),
    ('s', 1, 1, false, "Value(SecondOfMinute)"),
    ('s', 2, 2, false, "Value(SecondOfMinute,{n})"),
    ('s', 3, 25, true, "Too many pattern letters: {c}"),
    ('t', 1, 25, true, "Unknown pattern letter: {c}"),
    ('u', 1, 1, false, "Value(Year)"),
    ('u', 2, 2, false, "ReducedValue(Year,{n},{n},2000-01-01)"),
    ('u', 3, 3, false, "Value(Year,{n},19,NORMAL)"),
    ('u', 4, 18, false, "Value(Year,{n},19,EXCEEDS_PAD)"),
    ('u', 19, 19, false, "Value(Year,{n},{n},EXCEEDS_PAD)"),
    (
        'u',
        20,
        25,
        true,
        "The minimum width must be from 1 to 19 inclusive but was {n}",
    ),
    ('v', 1, 1, false, "ZoneText(SHORT)"),
    ('v', 2, 3, true, "Wrong number of pattern letters: {c}"),
    ('v', 4, 4, false, "ZoneText(FULL)"),
    ('v', 5, 25, true, "Wrong number of pattern letters: {c}"),
    ('w', 1, 2, false, "Localized(WeekOfWeekBasedYear,{n})"),
    ('w', 3, 25, true, "Too many pattern letters: {c}"),
    ('x', 1, 1, false, "Offset(+HHmm,'+00')"),
    ('x', 2, 2, false, "Offset(+HHMM,'+0000')"),
    ('x', 3, 3, false, "Offset(+HH:MM,'+00:00')"),
    ('x', 4, 4, false, "Offset(+HHMMss,'+0000')"),
    ('x', 5, 5, false, "Offset(+HH:MM:ss,'+00:00')"),
    ('x', 6, 25, true, "Too many pattern letters: {c}"),
    ('y', 1, 1, false, "Value(YearOfEra)"),
    (
        'y',
        2,
        2,
        false,
        "ReducedValue(YearOfEra,{n},{n},2000-01-01)",
    ),
    ('y', 3, 3, false, "Value(YearOfEra,{n},19,NORMAL)"),
    ('y', 4, 18, false, "Value(YearOfEra,{n},19,EXCEEDS_PAD)"),
    ('y', 19, 19, false, "Value(YearOfEra,{n},{n},EXCEEDS_PAD)"),
    (
        'y',
        20,
        25,
        true,
        "The minimum width must be from 1 to 19 inclusive but was {n}",
    ),
    ('z', 1, 3, false, "ZoneText(SHORT)"),
    ('z', 4, 4, false, "ZoneText(FULL)"),
    ('z', 5, 25, true, "Too many pattern letters: {c}"),
];

/// The text of `letter` repeated `count` times: `Ok` its printer, `Err` the message; `None` when
/// there is no row for it.
fn field(letter: char, count: usize) -> Option<Result<String, String>> {
    let (_, _, _, rejected, text) = LETTERS
        .iter()
        .find(|(c, first, last, _, _)| *c == letter && (*first..=*last).contains(&count))?;
    let text = text
        .replace("{n}", &count.to_string())
        .replace("{c}", &letter.to_string());
    Some(if *rejected { Err(text) } else { Ok(text) })
}

/// What a literal character prints as in `toString()`.
fn literal(text: &str) -> String {
    if text == "'" {
        return "''".to_owned();
    }
    format!("'{}'", text.replace('\'', "''"))
}

/// What `DateTimeFormatter.ofPattern(pattern, locale)` builds, for any locale.
pub(crate) fn parse(pattern: &str) -> Outcome {
    // Java reads a pattern in UTF-16 units: a supplementary character is two literals.
    if pattern.chars().any(|c| c.len_utf16() != 1) {
        return Outcome::Unmodelled;
    }
    let chars: Vec<char> = pattern.chars().collect();
    // The open sections: the outermost is the pattern itself.
    let mut sections: Vec<Vec<String>> = vec![Vec::new()];
    let mut index = 0;
    while index < chars.len() {
        let c = chars[index];
        if c.is_ascii_alphabetic() {
            let start = index;
            while index < chars.len() && chars[index] == c {
                index += 1;
            }
            let count = index - start;
            if c == 'p' {
                return Outcome::Unmodelled;
            }
            match field(c, count) {
                Some(Ok(text)) => sections.last_mut().expect("a section").push(text),
                Some(Err(message)) => return Outcome::Rejected(message),
                None => return Outcome::Unmodelled,
            }
            continue;
        }
        index += 1;
        match c {
            '\'' => {
                let mut text = String::new();
                loop {
                    match chars.get(index) {
                        None => {
                            return Outcome::Rejected(format!(
                                "Pattern ends with an incomplete string literal: {pattern}"
                            ));
                        }
                        Some('\'') if chars.get(index + 1) == Some(&'\'') => {
                            text.push('\'');
                            index += 2;
                        }
                        Some('\'') => {
                            index += 1;
                            break;
                        }
                        Some(other) => {
                            text.push(*other);
                            index += 1;
                        }
                    }
                }
                // `''` outside a literal text is one quote.
                let text = if text.is_empty() {
                    "'".to_owned()
                } else {
                    text
                };
                sections.last_mut().expect("a section").push(literal(&text));
            }
            '[' => sections.push(Vec::new()),
            ']' => {
                if sections.len() == 1 {
                    return Outcome::Rejected(
                        "Pattern invalid as it contains ] without previous [".to_owned(),
                    );
                }
                close(&mut sections);
            }
            '{' | '}' | '#' => {
                return Outcome::Rejected(format!("Pattern includes reserved character: '{c}'"));
            }
            other => sections
                .last_mut()
                .expect("a section")
                .push(literal(&other.to_string())),
        }
    }
    while sections.len() > 1 {
        close(&mut sections);
    }
    Outcome::Formatter(sections.pop().expect("a section").concat())
}

/// Ends the innermost optional section: an empty one is dropped.
fn close(sections: &mut Vec<Vec<String>>) {
    let items = sections.pop().expect("a section");
    if !items.is_empty() {
        sections
            .last_mut()
            .expect("the outer section")
            .push(format!("[{}]", items.concat()));
    }
}
