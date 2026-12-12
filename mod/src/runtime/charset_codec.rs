//! The byte-level rules of `CharsetEncoder` and `CharsetDecoder` for UTF-8, US-ASCII,
//! ISO-8859-1 and UTF-16 (with no runtime in them: `charset_coder.rs` is the model that answers
//! the calls and `charset_buffers.rs` the buffers it reads and writes; this file is what they
//! compute with, and it also compiles on its own for the differential run in
//! `tests/fixtures/charset_encoder/differential`).
//!
//! What the JDK does is read from JDK 25.0.5.1 runs, never from its source: for every string of
//! up to three chars over a 20-char alphabet (and every pair of error actions) the bytes
//! `encode(CharBuffer)` makes, the exception it throws and where it leaves the input; and the
//! same for `decode(ByteBuffer)` over byte strings of up to three bytes (four for UTF-8).
//! The README there has the runs.
//!
//! The pieces the oracle shows:
//!
//! * **Whole-buffer coding**: `encode(CharBuffer)` and `decode(ByteBuffer)` code the whole
//!   input, then flush. The result is a buffer whose capacity the JDK sizes by guess and grows
//!   by `2 * n + 1`: [`capacity`] is that sequence. An exception leaves the input at the start
//!   of the sequence it could not code; an empty input answers a zero-capacity buffer without
//!   touching the coder's state.
//! * **Error handling**: a malformed or unmappable sequence of `n` input units is thrown
//!   (`REPORT`), skipped (`IGNORE`) or replaced by the coder's replacement (`REPLACE`).
//! * **State**: a coder is `RESET`, `END` (an encode failed) or `FLUSHED` (an encode finished);
//!   `canEncode(CharSequence)` refuses `END` and `CODING` states, `canEncode(char)` never looks.

/// The charsets the model answers for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Charset {
    Utf8,
    UsAscii,
    Latin1,
    /// `UTF-16`: big-endian, with a byte order mark (`FE FF`) written first and read if there.
    Utf16,
    /// `UTF-16BE`.
    Utf16Be,
    /// `UTF-16LE`.
    Utf16Le,
}

impl Charset {
    /// The charset the canonical name stands for.
    pub(crate) fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "UTF-8" => Self::Utf8,
            "US-ASCII" => Self::UsAscii,
            "ISO-8859-1" => Self::Latin1,
            "UTF-16" => Self::Utf16,
            "UTF-16BE" => Self::Utf16Be,
            "UTF-16LE" => Self::Utf16Le,
            _ => return None,
        })
    }

    /// The canonical name.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::UsAscii => "US-ASCII",
            Self::Latin1 => "ISO-8859-1",
            Self::Utf16 => "UTF-16",
            Self::Utf16Be => "UTF-16BE",
            Self::Utf16Le => "UTF-16LE",
        }
    }

    /// `maxBytesPerChar()`.
    pub(crate) fn max_bytes_per_char(self) -> f32 {
        match self {
            Self::Utf8 => 3.0,
            Self::UsAscii | Self::Latin1 => 1.0,
            Self::Utf16 => 4.0,
            Self::Utf16Be | Self::Utf16Le => 2.0,
        }
    }

    /// `averageBytesPerChar()`.
    pub(crate) fn average_bytes_per_char(self) -> f32 {
        match self {
            Self::Utf8 => 1.1,
            Self::UsAscii | Self::Latin1 => 1.0,
            Self::Utf16 | Self::Utf16Be | Self::Utf16Le => 2.0,
        }
    }

    /// `averageCharsPerByte()`; `maxCharsPerByte()` is `1.0` for all of them.
    pub(crate) fn average_chars_per_byte(self) -> f32 {
        match self {
            Self::Utf8 | Self::UsAscii | Self::Latin1 => 1.0,
            Self::Utf16 | Self::Utf16Be | Self::Utf16Le => 0.5,
        }
    }

    /// The encoder's replacement before `replaceWith`.
    pub(crate) fn default_replacement(self) -> Vec<u8> {
        match self {
            Self::Utf8 | Self::UsAscii | Self::Latin1 => vec![b'?'],
            Self::Utf16 | Self::Utf16Be => vec![0xff, 0xfd],
            Self::Utf16Le => vec![0xfd, 0xff],
        }
    }

    /// `CharsetEncoder.canEncode(char)`: a surrogate is never encodable alone.
    pub(crate) fn can_encode_char(self, unit: u16) -> bool {
        match self {
            Self::Utf8 | Self::Utf16 | Self::Utf16Be | Self::Utf16Le => {
                !(0xd800..=0xdfff).contains(&unit)
            }
            Self::UsAscii => unit < 0x80,
            Self::Latin1 => unit <= 0xff,
        }
    }
}

/// A `CodingErrorAction`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Report,
    Replace,
    Ignore,
}

impl Action {
    pub(crate) fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "REPORT" => Self::Report,
            "REPLACE" => Self::Replace,
            "IGNORE" => Self::Ignore,
            _ => return None,
        })
    }
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Report => "REPORT",
            Self::Replace => "REPLACE",
            Self::Ignore => "IGNORE",
        }
    }
}

/// What a coder could not code: the exception `CharacterCodingException` of that kind with an
/// input length of `.0` units.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    /// `MalformedInputException`.
    Malformed(usize),
    /// `UnmappableCharacterException`.
    Unmappable(usize),
}

impl Failure {
    /// The exception's class.
    pub(crate) fn class(self) -> &'static str {
        match self {
            Self::Malformed(_) => "java/nio/charset/MalformedInputException",
            Self::Unmappable(_) => "java/nio/charset/UnmappableCharacterException",
        }
    }
    /// The exception's message.
    pub(crate) fn message(self) -> String {
        let (Self::Malformed(length) | Self::Unmappable(length)) = self;
        format!("Input length = {length}")
    }
}

/// How a coding run ended: the output, the input units consumed, and why it stopped early.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Coded<T> {
    pub(crate) output: Vec<T>,
    /// Units of input consumed. On a `REPORT` failure, the start of the failing sequence.
    pub(crate) consumed: usize,
    pub(crate) failure: Option<Failure>,
}

/// The settings a run reads.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Actions {
    pub(crate) malformed: Action,
    pub(crate) unmappable: Action,
}

fn is_high(unit: u16) -> bool {
    (0xd800..=0xdbff).contains(&unit)
}

fn is_low(unit: u16) -> bool {
    (0xdc00..=0xdfff).contains(&unit)
}

/// Encodes `input` as `encode(CharBuffer)` does after its reset: every unit, the byte order
/// mark first for `UTF-16`.
pub(crate) fn encode(
    charset: Charset,
    input: &[u16],
    actions: Actions,
    replacement: &[u8],
) -> Coded<u8> {
    let mut output = Vec::new();
    if charset == Charset::Utf16 && !input.is_empty() {
        output.extend_from_slice(&[0xfe, 0xff]);
    }
    let mut at = 0;
    while at < input.len() {
        let unit = input[at];
        // The sequence at `at`: its length in units, and what is wrong with it.
        let (length, problem) = if is_high(unit) {
            match input.get(at + 1) {
                Some(next) if is_low(*next) => (2, None),
                _ => (1, Some(Failure::Malformed(1))),
            }
        } else if is_low(unit) {
            (1, Some(Failure::Malformed(1)))
        } else {
            (1, None)
        };
        let code_point = if length == 2 {
            0x10000 + ((u32::from(unit) - 0xd800) << 10) + (u32::from(input[at + 1]) - 0xdc00)
        } else {
            u32::from(unit)
        };
        let problem = problem.or_else(|| {
            let mappable = match charset {
                Charset::UsAscii => code_point < 0x80,
                Charset::Latin1 => code_point <= 0xff,
                _ => true,
            };
            (!mappable).then_some(Failure::Unmappable(length))
        });
        if let Some(failure) = problem {
            let action = match failure {
                Failure::Malformed(_) => actions.malformed,
                Failure::Unmappable(_) => actions.unmappable,
            };
            match action {
                Action::Report => {
                    return Coded {
                        output,
                        consumed: at,
                        failure: Some(failure),
                    };
                }
                Action::Replace => output.extend_from_slice(replacement),
                Action::Ignore => {}
            }
            at += length;
            continue;
        }
        match charset {
            Charset::Utf8 => {
                let mut buffer = [0_u8; 4];
                let scalar = char::from_u32(code_point).expect("a paired or non-surrogate unit");
                output.extend_from_slice(scalar.encode_utf8(&mut buffer).as_bytes());
            }
            Charset::UsAscii | Charset::Latin1 => output.push(code_point as u8),
            Charset::Utf16 | Charset::Utf16Be => {
                for unit in &input[at..at + length] {
                    output.extend_from_slice(&unit.to_be_bytes());
                }
            }
            Charset::Utf16Le => {
                for unit in &input[at..at + length] {
                    output.extend_from_slice(&unit.to_le_bytes());
                }
            }
        }
        at += length;
    }
    Coded {
        output,
        consumed: input.len(),
        failure: None,
    }
}

/// Whether `canEncode(CharSequence)` answers `true` for `input` (it codes under `REPORT`).
pub(crate) fn can_encode(charset: Charset, input: &[u16]) -> bool {
    let reporting = Actions {
        malformed: Action::Report,
        unmappable: Action::Report,
    };
    encode(charset, input, reporting, &charset.default_replacement())
        .failure
        .is_none()
}

fn is_continuation(byte: u8) -> bool {
    byte & 0xc0 == 0x80
}

/// What one step of the UTF-8 decoder finds at the start of `bytes` (never empty).
enum Utf8Step {
    /// A code point from this many bytes.
    Scalar(u32, usize),
    /// A malformed sequence of this many bytes.
    Malformed(usize),
}

fn utf8_step(bytes: &[u8]) -> Utf8Step {
    let b1 = bytes[0];
    let left = bytes.len();
    let at = |index: usize| bytes[index];
    if b1 < 0x80 {
        return Utf8Step::Scalar(u32::from(b1), 1);
    }
    if (0xc2..=0xdf).contains(&b1) {
        if left < 2 {
            return Utf8Step::Malformed(left);
        }
        if !is_continuation(at(1)) {
            return Utf8Step::Malformed(1);
        }
        return Utf8Step::Scalar((u32::from(b1 & 0x1f) << 6) | u32::from(at(1) & 0x3f), 2);
    }
    if (0xe0..=0xef).contains(&b1) {
        // An E0 lead takes a second byte of A0 to BF; any other 80 to 9F is overlong.
        let overlong = |b2: u8| b1 == 0xe0 && b2 & 0xe0 == 0x80;
        if left < 3 {
            if left > 1 && (overlong(at(1)) || !is_continuation(at(1))) {
                return Utf8Step::Malformed(1);
            }
            return Utf8Step::Malformed(left);
        }
        let (b2, b3) = (at(1), at(2));
        if overlong(b2) || !is_continuation(b2) || !is_continuation(b3) {
            let length = if overlong(b2) || !is_continuation(b2) {
                1
            } else {
                2
            };
            return Utf8Step::Malformed(length);
        }
        let scalar =
            (u32::from(b1 & 0x0f) << 12) | (u32::from(b2 & 0x3f) << 6) | u32::from(b3 & 0x3f);
        if (0xd800..=0xdfff).contains(&scalar) {
            return Utf8Step::Malformed(3);
        }
        return Utf8Step::Scalar(scalar, 3);
    }
    if (0xf0..=0xf4).contains(&b1) {
        let bad_second = |b2: u8| {
            (b1 == 0xf0 && !(0x90..=0xbf).contains(&b2))
                || (b1 == 0xf4 && b2 & 0xf0 != 0x80)
                || !is_continuation(b2)
        };
        if left < 4 {
            if left > 1 && bad_second(at(1)) {
                return Utf8Step::Malformed(1);
            }
            if left > 2 && !is_continuation(at(2)) {
                return Utf8Step::Malformed(2);
            }
            return Utf8Step::Malformed(left);
        }
        let (b2, b3, b4) = (at(1), at(2), at(3));
        if bad_second(b2) {
            return Utf8Step::Malformed(1);
        }
        if !is_continuation(b3) || !is_continuation(b4) {
            return Utf8Step::Malformed(if is_continuation(b3) { 3 } else { 2 });
        }
        let scalar = (u32::from(b1 & 0x07) << 18)
            | (u32::from(b2 & 0x3f) << 12)
            | (u32::from(b3 & 0x3f) << 6)
            | u32::from(b4 & 0x3f);
        if !(0x10000..=0x10ffff).contains(&scalar) {
            return Utf8Step::Malformed(4);
        }
        return Utf8Step::Scalar(scalar, 4);
    }
    Utf8Step::Malformed(1)
}

/// Decodes `input` as `decode(ByteBuffer)` does after its reset. `replacement` is the
/// decoder's replacement, in UTF-16 units.
pub(crate) fn decode(
    charset: Charset,
    input: &[u8],
    actions: Actions,
    replacement: &[u16],
) -> Coded<u16> {
    let mut output = Vec::new();
    let mut at = 0;
    let little = charset == Charset::Utf16Le;
    // `UTF-16` reads a byte order mark first, and is big-endian without one.
    let mut little_endian = little;
    if charset == Charset::Utf16 && input.len() >= 2 {
        match (input[0], input[1]) {
            (0xfe, 0xff) => at = 2,
            (0xff, 0xfe) => {
                at = 2;
                little_endian = true;
            }
            _ => {}
        }
    }
    while at < input.len() {
        let rest = &input[at..];
        // The sequence at `at`: its length in bytes, and the units it makes or the fault.
        let step: Result<(usize, Vec<u16>), usize> = match charset {
            Charset::Latin1 => Ok((1, vec![u16::from(rest[0])])),
            Charset::UsAscii => {
                if rest[0] < 0x80 {
                    Ok((1, vec![u16::from(rest[0])]))
                } else {
                    Err(1)
                }
            }
            Charset::Utf8 => match utf8_step(rest) {
                Utf8Step::Scalar(scalar, length) => {
                    let mut units = [0_u16; 2];
                    let scalar = char::from_u32(scalar).expect("a decoded scalar");
                    Ok((length, scalar.encode_utf16(&mut units).to_vec()))
                }
                Utf8Step::Malformed(length) => Err(length),
            },
            Charset::Utf16 | Charset::Utf16Be | Charset::Utf16Le => {
                let unit = |index: usize| {
                    let pair = [rest[index], rest[index + 1]];
                    if little_endian {
                        u16::from_le_bytes(pair)
                    } else {
                        u16::from_be_bytes(pair)
                    }
                };
                if rest.len() < 2 {
                    Err(rest.len())
                } else if is_high(unit(0)) {
                    if rest.len() < 4 {
                        Err(rest.len())
                    } else if is_low(unit(2)) {
                        Ok((4, vec![unit(0), unit(2)]))
                    } else {
                        Err(4)
                    }
                } else if is_low(unit(0)) {
                    Err(2)
                } else {
                    Ok((2, vec![unit(0)]))
                }
            }
        };
        match step {
            Ok((length, units)) => {
                output.extend_from_slice(&units);
                at += length;
            }
            Err(length) => match actions.malformed {
                Action::Report => {
                    return Coded {
                        output,
                        consumed: at,
                        failure: Some(Failure::Malformed(length)),
                    };
                }
                Action::Replace => {
                    output.extend_from_slice(replacement);
                    at += length;
                }
                Action::Ignore => at += length,
            },
        }
    }
    Coded {
        output,
        consumed: input.len(),
        failure: None,
    }
}

/// `isLegalReplacement(bytes)`: whether the charset's decoder takes `bytes` whole, under
/// `REPORT`.
pub(crate) fn is_legal_replacement(charset: Charset, bytes: &[u8]) -> bool {
    let reporting = Actions {
        malformed: Action::Report,
        unmappable: Action::Report,
    };
    decode(charset, bytes, reporting, &[0xfffd])
        .failure
        .is_none()
}

/// The capacity of the buffer `encode`/`decode` answer for `total` units of output, from
/// `guess` units of input scaled by the coder's average. The JDK sizes the first buffer by the
/// guess and, each time the coder runs out of room, allocates `2 * n + 1`.
pub(crate) fn capacity(input_len: usize, average: f32, total: usize) -> usize {
    let mut n = (input_len as f32 * average) as usize;
    while n < total {
        n = 2 * n + 1;
    }
    n
}

/// What a coder has done, as `canEncode(CharSequence)` sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum State {
    /// New, or after `reset()`.
    Reset,
    /// A whole-buffer coding failed part way.
    End,
    /// A whole-buffer coding finished.
    Flushed,
}

impl State {
    /// The name in `IllegalStateException("Current state = <this>, new state = CODING")`.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Reset => "RESET",
            Self::End => "CODING_END",
            Self::Flushed => "FLUSHED",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPORT: Actions = Actions {
        malformed: Action::Report,
        unmappable: Action::Report,
    };

    fn units(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    #[test]
    fn utf8_encodes_every_width_and_refuses_lone_surrogates() {
        let encode = |text: &[u16]| encode(Charset::Utf8, text, REPORT, b"?");
        assert_eq!(encode(&units("A\u{e9}\u{20ac}\u{1f600}")).output, {
            let mut bytes = b"A".to_vec();
            bytes.extend_from_slice("\u{e9}\u{20ac}\u{1f600}".as_bytes());
            bytes
        });
        let lone = encode(&[0x41, 0xd800, 0x42]);
        assert_eq!(lone.failure, Some(Failure::Malformed(1)));
        assert_eq!(lone.consumed, 1);
        assert_eq!(encode(&[0xdc00]).failure, Some(Failure::Malformed(1)));
    }

    #[test]
    fn ascii_and_latin1_report_unmappable_pairs_whole() {
        let pair = encode(Charset::UsAscii, &units("\u{1f600}"), REPORT, b"?");
        assert_eq!(pair.failure, Some(Failure::Unmappable(2)));
        let latin = encode(Charset::Latin1, &units("\u{ff}\u{100}"), REPORT, b"?");
        assert_eq!(latin.failure, Some(Failure::Unmappable(1)));
        assert_eq!(latin.consumed, 1);
    }

    #[test]
    fn replace_and_ignore_skip_the_whole_sequence() {
        let replace = Actions {
            malformed: Action::Replace,
            unmappable: Action::Replace,
        };
        let ignore = Actions {
            malformed: Action::Ignore,
            unmappable: Action::Ignore,
        };
        let text = units("A\u{1f600}B");
        assert_eq!(
            encode(Charset::UsAscii, &text, replace, b"?").output,
            b"A?B"
        );
        assert_eq!(encode(Charset::UsAscii, &text, ignore, b"?").output, b"AB");
    }

    #[test]
    fn utf16_writes_its_byte_order_mark_for_any_input() {
        let ignore = Actions {
            malformed: Action::Ignore,
            unmappable: Action::Ignore,
        };
        assert_eq!(
            encode(Charset::Utf16, &[0xd800], ignore, &[0xff, 0xfd]).output,
            [0xfe, 0xff]
        );
        assert!(
            encode(Charset::Utf16, &[], ignore, &[0xff, 0xfd])
                .output
                .is_empty()
        );
    }

    #[test]
    fn utf8_decoder_reports_the_jdks_malformed_lengths() {
        let lengths = |bytes: &[u8]| decode(Charset::Utf8, bytes, REPORT, &[0xfffd]).failure;
        assert_eq!(lengths(&[0x80]), Some(Failure::Malformed(1)));
        assert_eq!(lengths(&[0xf0, 0x9f, 0x98]), Some(Failure::Malformed(3)));
        assert_eq!(lengths(&[0xed, 0xa0, 0x80]), Some(Failure::Malformed(3)));
        assert_eq!(lengths(&[0xe0, 0x80, 0x80]), Some(Failure::Malformed(1)));
        assert_eq!(lengths(&[0xc3, 0xa9]), None);
    }

    #[test]
    fn utf16_decoder_reads_a_byte_order_mark_once() {
        let decode = |bytes: &[u8]| decode(Charset::Utf16, bytes, REPORT, &[0xfffd]);
        assert_eq!(decode(&[0xff, 0xfe, 0x41, 0x00]).output, [0x41]);
        assert_eq!(decode(&[0x00, 0x41]).output, [0x41]);
        assert_eq!(decode(&[0xfe, 0xff, 0xfe, 0xff]).output, [0xfeff]);
        assert_eq!(decode(&[0x41]).failure, Some(Failure::Malformed(1)));
    }

    #[test]
    fn capacity_follows_the_guess_and_the_growth() {
        // "\u{e9}" is two bytes from a guess of one char: 1, then 3.
        assert_eq!(capacity(1, 1.1, 2), 3);
        assert_eq!(capacity(2, 1.1, 2), 2);
        assert_eq!(capacity(0, 1.0, 0), 0);
        assert_eq!(capacity(1, 0.5, 1), 1);
    }

    #[test]
    fn can_encode_char_is_the_jdks_range_of_each_charset() {
        // `Gen can` on JDK 25.0.5.1: the chars `canEncode(char)` answers `true` for.
        for (charset, ranges) in [
            (Charset::Utf8, "0-d7ff e000-ffff"),
            (Charset::UsAscii, "0-7f"),
            (Charset::Latin1, "0-ff"),
            (Charset::Utf16, "0-d7ff e000-ffff"),
            (Charset::Utf16Be, "0-d7ff e000-ffff"),
            (Charset::Utf16Le, "0-d7ff e000-ffff"),
        ] {
            let mut found = Vec::new();
            let mut start = None;
            for unit in 0..=0x10000_u32 {
                let ok = unit < 0x10000 && charset.can_encode_char(unit as u16);
                match (ok, start) {
                    (true, None) => start = Some(unit),
                    (false, Some(first)) => {
                        found.push(format!("{first:x}-{:x}", unit - 1));
                        start = None;
                    }
                    _ => {}
                }
            }
            assert_eq!(found.join(" "), ranges, "{charset:?}");
        }
    }

    #[test]
    fn legal_replacements_are_what_the_decoder_takes_whole() {
        assert!(is_legal_replacement(Charset::Utf8, b"?"));
        assert!(!is_legal_replacement(Charset::Utf8, &[0x80]));
        assert!(is_legal_replacement(Charset::Latin1, &[0x80]));
        assert!(!is_legal_replacement(Charset::UsAscii, &[0x80]));
        assert!(!is_legal_replacement(Charset::Utf16, &[0x00]));
        assert!(is_legal_replacement(Charset::Utf16, &[0x00, 0x41]));
    }
}
