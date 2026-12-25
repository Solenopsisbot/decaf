//! `CharsetEncoder` and `CharsetDecoder`, and the `ByteBuffer`s and `CharBuffer`s they code
//! through, as JDK 25 answers them.
//!
//! A mod asks a charset for a coder to learn what it can hold (`StandardCharsets.UTF_8
//! .newEncoder().canEncode(text)`: Just Enough Items' config serializer checks every value it
//! writes this way and refused to load without it) or to code a buffer under a strict error
//! action (`encode(CharBuffer.wrap(text))`). Before this model `newEncoder()` was a counted
//! unknown call that answered `null`, so the first call on it refused the run.
//!
//! The byte rules are in `charset_codec.rs`, which is equal to the JDK's `encode(CharBuffer)`
//! and `decode(ByteBuffer)` for every input of up to three chars (bytes: three or four, six
//! for UTF-16 and a short UTF-8 alphabet) over 20 chars (27 bytes) under every pair of error
//! actions, with the buffer capacity, the exception, and where the input is left (the README of
//! `tests/fixtures/charset_encoder/differential` has the runs). This file is how the calls
//! reach them. What `tests/fixtures/charset_encoder` shows and this model answers, for UTF-8,
//! US-ASCII, ISO-8859-1, UTF-16, UTF-16BE and UTF-16LE:
//!
//! * `Charset.newEncoder()`, `newDecoder()`: a new coder every time; its `charset()`,
//!   `maxBytesPerChar()`/`averageBytesPerChar()` (`maxCharsPerByte()`/`averageCharsPerByte()`),
//!   `malformedInputAction()`/`unmappableCharacterAction()` (`REPORT` both), `replacement()`
//!   (a new `byte[]` each time; the decoder's is `"�"`), `reset()`.
//! * The builders `onMalformedInput`, `onUnmappableCharacter`, `replaceWith`: each returns the
//!   coder, a `null` argument is `IllegalArgumentException("Null action")` or `("Null
//!   replacement")`, and `replaceWith` refuses an empty, too long (more than the maximum bytes
//!   or chars per unit) or, for an encoder, illegal replacement (`isLegalReplacement`: the bytes
//!   the charset's own decoder takes whole). The encoder keeps a copy of the replacement.
//! * `canEncode(char)` (a surrogate is never encodable alone, whatever state the encoder is in)
//!   and `canEncode(CharSequence)` (it codes under `REPORT`, leaves the actions as they were and
//!   the encoder `RESET`, and refuses an encoder whose last whole coding failed with
//!   `IllegalStateException("Current state = CODING_END, new state = CODING")`).
//! * `encode(CharBuffer)` and `decode(ByteBuffer)`: the whole input, then flushed. The input
//!   buffer's position moves past what was coded (to the start of the sequence a failure was
//!   thrown for); the answer is a buffer of the JDK's capacity, positioned at 0 with its limit at
//!   the end of the output.
//! * The buffers: `ByteBuffer.wrap(byte[])` (kept by reference: a later write to the array
//!   shows), `allocate(int)`, `CharBuffer.wrap(String)` and `wrap(char[])`, and `remaining`,
//!   `hasRemaining`, `position()`, `limit()`, `capacity()`, `get(byte[])`, `array()`, `hasArray()`,
//!   `arrayOffset()`, `isReadOnly()`, `isDirect()`, `length()` and `toString()`.
//!
//! Counted, never guessed: the low-level `encode(CharBuffer, ByteBuffer, boolean)`,
//! `decode(ByteBuffer, CharBuffer, boolean)` and `flush`, a coder of another charset, a buffer
//! call not in the list (`flip`, `put`, `slice`, the `position(int)` setter, ...), a `String`
//! with U+FFFD in it (this runtime reads a lone surrogate as U+FFFD, and the two are coded
//! differently, so any text holding one is counted, as `String.getBytes` counts it), a
//! `CharSequence` that is neither a `String` nor a modelled `CharBuffer`, and every coder's and
//! buffer's `toString`, `hashCode`, `equals` and `getClass` that is not a direct call above.

use super::*;
use crate::runtime::array_data::ArrayData;
use crate::runtime::charset_codec::{self as codec, Action, Actions, Charset, State};
use crate::runtime::host_ref::{HostKind, HostRef, Methods, instance_of_class};

const CHARSET: &str = "java/nio/charset/Charset";
const ENCODER: &str = "java/nio/charset/CharsetEncoder";
const DECODER: &str = "java/nio/charset/CharsetDecoder";
const BYTE_BUFFER: &str = "java/nio/ByteBuffer";
const CHAR_BUFFER: &str = "java/nio/CharBuffer";
const BUFFER: &str = "java/nio/Buffer";
const CODER: &str = "#coder";
const POSITION: &str = "#pos";
const LIMIT: &str = "#lim";
const CAPACITY: &str = "#cap";
const ARRAY: &str = "#array";
const TEXT: &str = "#text";

const ENCODER_TYPE: &str = "Ljava/nio/charset/CharsetEncoder;";
const DECODER_TYPE: &str = "Ljava/nio/charset/CharsetDecoder;";
const ACTION_TYPE: &str = "Ljava/nio/charset/CodingErrorAction;";
const BYTE_BUFFER_TYPE: &str = "Ljava/nio/ByteBuffer;";
const CHAR_BUFFER_TYPE: &str = "Ljava/nio/CharBuffer;";

/// The most elements a buffer this model allocates holds: past it the call is counted.
const MAX_ALLOCATION: usize = 1 << 24;

/// Whether the call's descriptor takes `params` (the text between the parentheses) and answers
/// `result`.
fn signature(r: &MethodRef, params: &str, result: &str) -> bool {
    r.descriptor
        .strip_prefix('(')
        .and_then(|rest| rest.split_once(')'))
        .is_some_and(|(have, answer)| have == params && answer == result)
}

fn thrown(class: &str, message: Option<&str>) -> NativeError {
    NativeError::UncaughtException {
        class: class.into(),
        message: message.map(str::to_owned),
        frame: None,
    }
}

fn illegal_argument(message: &str) -> NativeError {
    thrown("java/lang/IllegalArgumentException", Some(message))
}

/// The JDK's helpful `NullPointerException` for a call on the null `name` of type `class`.
fn null_receiver(call: &str, name: &str) -> NativeError {
    thrown(
        "java/lang/NullPointerException",
        Some(&format!(
            "Cannot invoke \"{call}\" because \"{name}\" is null"
        )),
    )
}

/// One coder's state: what `Charset.newEncoder()`/`newDecoder()` made and the calls changed.
#[derive(Clone, Debug)]
struct Coder {
    charset: Charset,
    actions: Actions,
    /// An encoder's replacement bytes; a decoder's replacement unit as two big-endian bytes.
    replacement: Vec<u8>,
    state: State,
    /// A decoder an `InputStreamReader` was built over. The JDK's reader keeps using that very
    /// object, so its later reads see every state change the object goes through, and a second
    /// reader over it sees what the first left: neither is modelled, so the decoder's own state
    /// changes and a second reader are counted.
    reader: bool,
}

impl Coder {
    fn encoder(charset: Charset) -> Self {
        Self::new(charset, charset.default_replacement())
    }

    fn decoder(charset: Charset) -> Self {
        Self::new(charset, vec![0xff, 0xfd])
    }

    fn new(charset: Charset, replacement: Vec<u8>) -> Self {
        Self {
            charset,
            actions: Actions {
                malformed: Action::Report,
                unmappable: Action::Report,
            },
            replacement,
            state: State::Reset,
            reader: false,
        }
    }

    fn decoder_replacement(&self) -> Vec<u16> {
        vec![u16::from_be_bytes([
            self.replacement[0],
            self.replacement[1],
        ])]
    }

    fn to_text(&self) -> String {
        let hex: String = self
            .replacement
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let state = match self.state {
            State::Reset => 'r',
            State::End => 'e',
            State::Flushed => 'f',
        };
        format!(
            "{}|{}|{}|{hex}|{state}|{}",
            self.charset.name(),
            self.actions.malformed.name(),
            self.actions.unmappable.name(),
            if self.reader { 'y' } else { 'n' }
        )
    }

    fn from_text(text: &str) -> Option<Self> {
        let mut parts = text.split('|');
        let charset = Charset::from_name(parts.next()?)?;
        let malformed = Action::from_name(parts.next()?)?;
        let unmappable = Action::from_name(parts.next()?)?;
        let hex = parts.next()?;
        let replacement = (0..hex.len() / 2)
            .map(|i| u8::from_str_radix(hex.get(2 * i..2 * i + 2)?, 16).ok())
            .collect::<Option<Vec<u8>>>()?;
        let state = match parts.next()? {
            "r" => State::Reset,
            "e" => State::End,
            "f" => State::Flushed,
            _ => return None,
        };
        let reader = match parts.next()? {
            "y" => true,
            "n" => false,
            _ => return None,
        };
        Some(Self {
            charset,
            actions: Actions {
                malformed,
                unmappable,
            },
            replacement,
            state,
            reader,
        })
    }
}

fn field(key: &str, name: &str) -> String {
    format!("{key}|{name}")
}

fn load_coder<H: Host>(rt: &Runtime<'_, H>, key: &str) -> Option<Coder> {
    let text = rt.fields.get(&field(key, CODER)).and_then(expect_ref)?;
    Coder::from_text(text)
}

fn store_coder<H: Host>(rt: &mut Runtime<'_, H>, key: &str, coder: &Coder) {
    rt.fields
        .insert(field(key, CODER), Value::Ref(Some(coder.to_text())));
}

fn new_coder<H: Host>(rt: &mut Runtime<'_, H>, kind: HostKind, coder: &Coder) -> Value {
    let key = rt.new_object_key(match kind {
        HostKind::CharsetEncoder => "charset-encoder",
        _ => "charset-decoder",
    });
    store_coder(rt, &key, coder);
    Value::Host(HostRef::new(kind, &key))
}

/// `Charset.newEncoder()`/`newDecoder()` on a charset the model knows.
fn charset_call<H: Host>(
    rt: &mut Runtime<'_, H>,
    r: &MethodRef,
    marker: &str,
) -> Result<Option<Value>, NativeError> {
    let Some(charset) = marker.strip_prefix("charset/").and_then(Charset::from_name) else {
        return Ok(None);
    };
    Ok(match (r.name.as_str(), r.descriptor.as_str()) {
        ("newEncoder", _) if signature(r, "", ENCODER_TYPE) => Some(new_coder(
            rt,
            HostKind::CharsetEncoder,
            &Coder::encoder(charset),
        )),
        ("newDecoder", _) if signature(r, "", DECODER_TYPE) => Some(new_coder(
            rt,
            HostKind::CharsetDecoder,
            &Coder::decoder(charset),
        )),
        _ => None,
    })
}

fn charset_value(charset: Charset) -> Value {
    Value::Ref(Some(format!("charset/{}", charset.name())))
}

// ---------------------------------------------------------------------------------------------
// Buffers
// ---------------------------------------------------------------------------------------------

fn int_field<H: Host>(rt: &Runtime<'_, H>, key: &str, name: &str) -> Option<usize> {
    match rt.fields.get(&field(key, name))? {
        Value::Int(value) => usize::try_from(*value).ok(),
        _ => None,
    }
}

fn set_int<H: Host>(rt: &mut Runtime<'_, H>, key: &str, name: &str, value: usize) {
    rt.fields.insert(field(key, name), Value::Int(value as i32));
}

/// A new buffer of `kind` over `array` (or, for a read-only `CharBuffer`, over `text`).
fn new_buffer<H: Host>(
    rt: &mut Runtime<'_, H>,
    kind: HostKind,
    backing: Value,
    capacity: usize,
    position: usize,
    limit: usize,
) -> Value {
    let key = rt.new_object_key(match kind {
        HostKind::ByteBuffer => "byte-buffer",
        _ => "char-buffer",
    });
    let name = if matches!(backing, Value::Ref(_)) {
        TEXT
    } else {
        ARRAY
    };
    rt.fields.insert(field(&key, name), backing);
    set_int(rt, &key, CAPACITY, capacity);
    set_int(rt, &key, POSITION, position);
    set_int(rt, &key, LIMIT, limit);
    Value::Host(HostRef::new(kind, &key))
}

fn new_byte_array<H: Host>(rt: &mut Runtime<'_, H>, bytes: Vec<u8>) -> Value {
    rt.new_array_data(
        "[B",
        ArrayData::Byte(bytes.into_iter().map(|byte| byte as i8).collect()),
    )
}

fn new_char_array<H: Host>(rt: &mut Runtime<'_, H>, units: &[u16]) -> Value {
    rt.new_array_value(
        "[C",
        units
            .iter()
            .map(|unit| Value::Int(i32::from(*unit)))
            .collect(),
    )
}

/// A buffer's own numbers, read once.
struct Window {
    position: usize,
    limit: usize,
    capacity: usize,
}

fn window<H: Host>(rt: &Runtime<'_, H>, key: &str) -> Option<Window> {
    let window = Window {
        position: int_field(rt, key, POSITION)?,
        limit: int_field(rt, key, LIMIT)?,
        capacity: int_field(rt, key, CAPACITY)?,
    };
    (window.position <= window.limit && window.limit <= window.capacity).then_some(window)
}

/// The bytes of a `byte[]` handle; `None` for anything else.
fn bytes_of<H: Host>(rt: &Runtime<'_, H>, array: &Value) -> Option<Vec<u8>> {
    match rt.array_data(array).ok()? {
        ArrayData::Byte(bytes) => Some(bytes.iter().map(|byte| *byte as u8).collect()),
        ArrayData::Ref(_) => None,
    }
}

/// The units of a `char[]` handle; `None` for anything else.
fn units_of<H: Host>(rt: &Runtime<'_, H>, array: &Value) -> Option<Vec<u16>> {
    match rt.array_data(array).ok()? {
        ArrayData::Ref(values) => values
            .iter()
            .map(|value| match value {
                Value::Int(unit) => u16::try_from(*unit).ok(),
                _ => None,
            })
            .collect(),
        ArrayData::Byte(_) => None,
    }
}

/// Every unit a `CharBuffer` is backed by, its position and limit.
fn char_buffer<H: Host>(rt: &Runtime<'_, H>, handle: &HostRef) -> Option<(Vec<u16>, Window)> {
    let key = handle.key();
    let window = window(rt, key)?;
    let units = if let Some(text) = rt.fields.get(&field(key, TEXT)).and_then(expect_ref) {
        text.encode_utf16().collect()
    } else {
        units_of(rt, rt.fields.get(&field(key, ARRAY))?)?
    };
    (units.len() == window.capacity).then_some((units, window))
}

/// The units a `CharBuffer` has left to read.
fn remaining_units<H: Host>(rt: &Runtime<'_, H>, handle: &HostRef) -> Option<Vec<u16>> {
    let (units, window) = char_buffer(rt, handle)?;
    Some(units[window.position..window.limit].to_vec())
}

/// Whether `value` is a `String` this model may read: not an object's marker, not a counted
/// string, and not text that may hide a lone surrogate (U+FFFD).
fn plain_text<'a, H: Host>(rt: &Runtime<'_, H>, value: &'a Value) -> Option<&'a str> {
    let Value::Ref(Some(text)) = value else {
        return None;
    };
    (crate::runtime::value_class::is_plain_string(text)
        && !rt.is_counted_string(value)
        && !text.contains('\u{fffd}'))
    .then_some(text.as_str())
}

fn invoke_static<H: Host>(
    rt: &mut Runtime<'_, H>,
    r: &MethodRef,
    args: &[Value],
) -> Result<Option<Value>, NativeError> {
    match (r.owner.as_str(), r.name.as_str(), r.descriptor.as_str()) {
        (BYTE_BUFFER, "wrap", "([B)Ljava/nio/ByteBuffer;") => {
            let Some(array) = args.first() else {
                return Ok(None);
            };
            if *array == Value::Ref(None) {
                return Err(thrown(
                    "java/lang/NullPointerException",
                    Some("Cannot read the array length because \"array\" is null"),
                ));
            }
            let Some(bytes) = bytes_of(rt, array) else {
                return Ok(None);
            };
            let length = bytes.len();
            Ok(Some(new_buffer(
                rt,
                HostKind::ByteBuffer,
                array.clone(),
                length,
                0,
                length,
            )))
        }
        (BYTE_BUFFER, "allocate", "(I)Ljava/nio/ByteBuffer;") => {
            let Some(Value::Int(capacity)) = args.first() else {
                return Ok(None);
            };
            if *capacity < 0 {
                return Err(illegal_argument(&format!("capacity < 0: ({capacity} < 0)")));
            }
            let capacity = *capacity as usize;
            if capacity > MAX_ALLOCATION {
                return Ok(None);
            }
            let array = new_byte_array(rt, vec![0; capacity]);
            Ok(Some(new_buffer(
                rt,
                HostKind::ByteBuffer,
                array,
                capacity,
                0,
                capacity,
            )))
        }
        (CHAR_BUFFER, "wrap", "(Ljava/lang/CharSequence;)Ljava/nio/CharBuffer;") => {
            let Some(sequence) = args.first() else {
                return Ok(None);
            };
            if *sequence == Value::Ref(None) {
                return Err(null_receiver("java.lang.CharSequence.length()", "csq"));
            }
            let Some(text) = plain_text(rt, sequence) else {
                return Ok(None);
            };
            let length = text.encode_utf16().count();
            Ok(Some(new_buffer(
                rt,
                HostKind::CharBuffer,
                Value::Ref(Some(text.to_owned())),
                length,
                0,
                length,
            )))
        }
        (CHAR_BUFFER, "wrap", "([C)Ljava/nio/CharBuffer;") => {
            let Some(array) = args.first() else {
                return Ok(None);
            };
            if *array == Value::Ref(None) {
                return Err(thrown(
                    "java/lang/NullPointerException",
                    Some("Cannot read the array length because \"array\" is null"),
                ));
            }
            let Some(units) = units_of(rt, array) else {
                return Ok(None);
            };
            let length = units.len();
            Ok(Some(new_buffer(
                rt,
                HostKind::CharBuffer,
                array.clone(),
                length,
                0,
                length,
            )))
        }
        _ => Ok(None),
    }
}

/// The calls both buffers answer the same way (`Buffer`'s): `Ok(None)` for any other.
fn buffer_common<H: Host>(
    rt: &Runtime<'_, H>,
    r: &MethodRef,
    key: &str,
) -> Result<Option<Value>, NativeError> {
    if !matches!(r.owner.as_str(), BYTE_BUFFER | CHAR_BUFFER | BUFFER) {
        return Ok(None);
    }
    let Some(window) = window(rt, key) else {
        return Ok(None);
    };
    let count = |value: usize| Ok(Some(Value::Int(value as i32)));
    let flag = |value: bool| Ok(Some(Value::Int(i32::from(value))));
    match (r.name.as_str(), r.descriptor.as_str()) {
        ("remaining", "()I") => count(window.limit - window.position),
        ("hasRemaining", "()Z") => flag(window.limit > window.position),
        ("position", "()I") => count(window.position),
        ("limit", "()I") => count(window.limit),
        ("capacity", "()I") => count(window.capacity),
        ("isDirect", "()Z") => flag(false),
        _ => Ok(None),
    }
}

fn invoke_byte_buffer<H: Host>(
    rt: &mut Runtime<'_, H>,
    r: &MethodRef,
    handle: &HostRef,
    args: &[Value],
) -> Result<Option<Value>, NativeError> {
    let key = handle.key();
    if let Some(value) = buffer_common(rt, r, key)? {
        return Ok(Some(value));
    }
    if !matches!(r.owner.as_str(), BYTE_BUFFER | BUFFER) {
        return Ok(None);
    }
    let Some(window) = window(rt, key) else {
        return Ok(None);
    };
    let Some(array) = rt.fields.get(&field(key, ARRAY)).cloned() else {
        return Ok(None);
    };
    match (r.name.as_str(), r.descriptor.as_str()) {
        ("hasArray", "()Z") => Ok(Some(Value::Int(1))),
        ("isReadOnly", "()Z") => Ok(Some(Value::Int(0))),
        ("arrayOffset", "()I") => Ok(Some(Value::Int(0))),
        ("array", "()[B") => Ok(Some(array)),
        ("toString", "()Ljava/lang/String;") => Ok(Some(Value::Ref(Some(format!(
            "java.nio.HeapByteBuffer[pos={} lim={} cap={}]",
            window.position, window.limit, window.capacity
        ))))),
        ("get", "([B)Ljava/nio/ByteBuffer;") => {
            let Some(destination) = args.first() else {
                return Ok(None);
            };
            if *destination == Value::Ref(None) {
                return Err(thrown(
                    "java/lang/NullPointerException",
                    Some("Cannot read the array length because \"dst\" is null"),
                ));
            }
            let (Some(source), Some(target)) = (bytes_of(rt, &array), bytes_of(rt, destination))
            else {
                return Ok(None);
            };
            let length = target.len();
            if length > window.limit - window.position {
                return Err(thrown("java/nio/BufferUnderflowException", None));
            }
            let moved: Vec<i8> = source[window.position..window.position + length]
                .iter()
                .map(|byte| *byte as i8)
                .collect();
            let Some(destination_key) = host_array::array_key(destination).map(str::to_owned)
            else {
                return Ok(None);
            };
            let Some(data) = rt.array_data_mut(&destination_key) else {
                return Ok(None);
            };
            if data.copy_bytes(0, &moved, 0, length).is_none() {
                return Ok(None);
            }
            rt.push_array_views(&destination_key);
            set_int(rt, key, POSITION, window.position + length);
            Ok(Some(Value::Host(handle.clone())))
        }
        _ => Ok(None),
    }
}

fn invoke_char_buffer<H: Host>(
    rt: &mut Runtime<'_, H>,
    r: &MethodRef,
    handle: &HostRef,
) -> Result<Option<Value>, NativeError> {
    let key = handle.key();
    if let Some(value) = buffer_common(rt, r, key)? {
        return Ok(Some(value));
    }
    if !matches!(r.owner.as_str(), CHAR_BUFFER | BUFFER) {
        return Ok(None);
    }
    let text_backed = rt.fields.contains_key(&field(key, TEXT));
    match (r.name.as_str(), r.descriptor.as_str()) {
        ("hasArray", "()Z") => Ok(Some(Value::Int(i32::from(!text_backed)))),
        ("isReadOnly", "()Z") => Ok(Some(Value::Int(i32::from(text_backed)))),
        ("array", "()[C") => {
            if text_backed {
                return Err(thrown("java/lang/UnsupportedOperationException", None));
            }
            Ok(rt.fields.get(&field(key, ARRAY)).cloned())
        }
        ("length", "()I") => {
            Ok(remaining_units(rt, handle).map(|units| Value::Int(units.len() as i32)))
        }
        ("toString", "()Ljava/lang/String;") => {
            // A half of a pair cannot be a Rust `String`: counted.
            Ok(remaining_units(rt, handle)
                .and_then(|units| String::from_utf16(&units).ok())
                .map(|text| Value::Ref(Some(text))))
        }
        _ => Ok(None),
    }
}

// ---------------------------------------------------------------------------------------------
// Coders
// ---------------------------------------------------------------------------------------------

/// The action a `CodingErrorAction` argument names; `Err` is the call's answer when it is
/// `null`, `Ok(None)` when it is not a constant this model knows.
fn action_arg(value: Option<&Value>) -> Result<Option<Action>, NativeError> {
    match value {
        Some(Value::Ref(None)) => Err(illegal_argument("Null action")),
        Some(value) => {
            Ok(crate::runtime::host_jdk_constant::coding_error_action_name(value)
                .and_then(Action::from_name))
        }
        None => Ok(None),
    }
}

fn action_value(action: Action) -> Value {
    crate::runtime::host_jdk_constant::coding_error_action(action.name())
}

/// A float answer: the `float` widened, as the interpreter holds it.
fn float(value: f32) -> Option<Value> {
    Some(Value::Float(f64::from(value)))
}

/// The calls an encoder and a decoder answer alike; `Ok(None)` for any other.
fn coder_common<H: Host>(
    rt: &mut Runtime<'_, H>,
    r: &MethodRef,
    handle: &HostRef,
    coder: &mut Coder,
    args: &[Value],
    own_type: &str,
) -> Result<Option<Value>, NativeError> {
    let key = handle.key();
    let this = || Some(Value::Host(handle.clone()));
    match (r.name.as_str(), r.descriptor.as_str()) {
        ("charset", "()Ljava/nio/charset/Charset;") => Ok(Some(charset_value(coder.charset))),
        ("malformedInputAction", _) if signature(r, "", ACTION_TYPE) => {
            Ok(Some(action_value(coder.actions.malformed)))
        }
        ("unmappableCharacterAction", _) if signature(r, "", ACTION_TYPE) => {
            Ok(Some(action_value(coder.actions.unmappable)))
        }
        ("onMalformedInput" | "onUnmappableCharacter", _)
            if signature(r, ACTION_TYPE, own_type) =>
        {
            let Some(action) = action_arg(args.first())? else {
                return Ok(None);
            };
            if r.name == "onMalformedInput" {
                coder.actions.malformed = action;
            } else {
                coder.actions.unmappable = action;
            }
            store_coder(rt, key, coder);
            Ok(this())
        }
        ("reset", _) if signature(r, "", own_type) => {
            if coder.reader {
                return Ok(None);
            }
            coder.state = State::Reset;
            store_coder(rt, key, coder);
            Ok(this())
        }
        _ => Ok(None),
    }
}

/// An encoder's `canEncode(CharSequence)` argument: its units (a `CharBuffer`'s are what it has
/// left, and reading them moves nothing).
fn sequence_units<H: Host>(
    rt: &Runtime<'_, H>,
    value: &Value,
) -> Result<Option<Vec<u16>>, NativeError> {
    match value {
        Value::Ref(None) => Err(null_receiver("java.lang.CharSequence.toString()", "cs")),
        Value::Host(handle) if handle.kind() == HostKind::CharBuffer => {
            Ok(remaining_units(rt, handle))
        }
        other => Ok(plain_text(rt, other).map(|text| text.encode_utf16().collect())),
    }
}

fn invoke_encoder<H: Host>(
    rt: &mut Runtime<'_, H>,
    r: &MethodRef,
    handle: &HostRef,
    args: &[Value],
) -> Result<Option<Value>, NativeError> {
    if r.owner != ENCODER {
        return Ok(None);
    }
    let key = handle.key();
    let Some(mut coder) = load_coder(rt, key) else {
        return Ok(None);
    };
    if let Some(value) = coder_common(rt, r, handle, &mut coder, args, ENCODER_TYPE)? {
        return Ok(Some(value));
    }
    let charset = coder.charset;
    match (r.name.as_str(), r.descriptor.as_str()) {
        ("maxBytesPerChar", "()F") => Ok(float(charset.max_bytes_per_char())),
        ("averageBytesPerChar", "()F") => Ok(float(charset.average_bytes_per_char())),
        ("replacement", "()[B") => Ok(Some(new_byte_array(rt, coder.replacement.clone()))),
        ("replaceWith", _) if signature(r, "[B", ENCODER_TYPE) => {
            let Some(array) = args.first() else {
                return Ok(None);
            };
            if *array == Value::Ref(None) {
                return Err(illegal_argument("Null replacement"));
            }
            let Some(bytes) = bytes_of(rt, array) else {
                return Ok(None);
            };
            if bytes.is_empty() {
                return Err(illegal_argument("Empty replacement"));
            }
            if bytes.len() as f32 > charset.max_bytes_per_char() {
                return Err(illegal_argument("Replacement too long"));
            }
            if !codec::is_legal_replacement(charset, &bytes) {
                return Err(illegal_argument("Illegal replacement"));
            }
            coder.replacement = bytes;
            store_coder(rt, key, &coder);
            Ok(Some(Value::Host(handle.clone())))
        }
        ("isLegalReplacement", "([B)Z") => {
            let Some(array) = args.first() else {
                return Ok(None);
            };
            let Some(bytes) = bytes_of(rt, array) else {
                return Ok(None);
            };
            Ok(Some(Value::Int(i32::from(codec::is_legal_replacement(
                charset, &bytes,
            )))))
        }
        ("canEncode", "(C)Z") => {
            let Some(Value::Int(unit)) = args.first() else {
                return Ok(None);
            };
            Ok(Some(Value::Int(i32::from(
                charset.can_encode_char(*unit as u16),
            ))))
        }
        ("canEncode", "(Ljava/lang/CharSequence;)Z") => {
            let Some(sequence) = args.first() else {
                return Ok(None);
            };
            let Some(units) = sequence_units(rt, sequence)? else {
                return Ok(None);
            };
            if coder.state == State::End {
                return Err(thrown(
                    "java/lang/IllegalStateException",
                    Some(&format!(
                        "Current state = {}, new state = CODING",
                        coder.state.name()
                    )),
                ));
            }
            coder.state = State::Reset;
            store_coder(rt, key, &coder);
            Ok(Some(Value::Int(i32::from(codec::can_encode(
                charset, &units,
            )))))
        }
        ("encode", _) if signature(r, CHAR_BUFFER_TYPE, BYTE_BUFFER_TYPE) => {
            let Some(input) = args.first() else {
                return Ok(None);
            };
            let Value::Host(source) = input else {
                if *input == Value::Ref(None) {
                    return Err(null_receiver("java.nio.CharBuffer.remaining()", "in"));
                }
                return Ok(None);
            };
            if source.kind() != HostKind::CharBuffer {
                return Ok(None);
            }
            let Some((units, window)) = char_buffer(rt, source) else {
                return Ok(None);
            };
            let remaining = &units[window.position..window.limit];
            if remaining.is_empty() {
                // The JDK answers before it resets the encoder.
                let array = new_byte_array(rt, Vec::new());
                return Ok(Some(new_buffer(rt, HostKind::ByteBuffer, array, 0, 0, 0)));
            }
            let coded = codec::encode(charset, remaining, coder.actions, &coder.replacement);
            // The answer buffer is bounded like `ByteBuffer.allocate`: counted before the
            // coder or the input move.
            let total = coded.output.len();
            let capacity =
                codec::capacity(remaining.len(), charset.average_bytes_per_char(), total);
            if coded.failure.is_none() && capacity > MAX_ALLOCATION {
                return Ok(None);
            }
            coder.state = if coded.failure.is_some() {
                State::End
            } else {
                State::Flushed
            };
            store_coder(rt, key, &coder);
            set_int(rt, source.key(), POSITION, window.position + coded.consumed);
            if let Some(failure) = coded.failure {
                return Err(thrown(failure.class(), Some(&failure.message())));
            }
            let mut bytes = coded.output;
            bytes.resize(capacity, 0);
            let array = new_byte_array(rt, bytes);
            Ok(Some(new_buffer(
                rt,
                HostKind::ByteBuffer,
                array,
                capacity,
                0,
                total,
            )))
        }
        _ => Ok(None),
    }
}

fn invoke_decoder<H: Host>(
    rt: &mut Runtime<'_, H>,
    r: &MethodRef,
    handle: &HostRef,
    args: &[Value],
) -> Result<Option<Value>, NativeError> {
    if r.owner != DECODER {
        return Ok(None);
    }
    let key = handle.key();
    let Some(mut coder) = load_coder(rt, key) else {
        return Ok(None);
    };
    if let Some(value) = coder_common(rt, r, handle, &mut coder, args, DECODER_TYPE)? {
        return Ok(Some(value));
    }
    let charset = coder.charset;
    match (r.name.as_str(), r.descriptor.as_str()) {
        ("maxCharsPerByte", "()F") => Ok(float(1.0)),
        ("averageCharsPerByte", "()F") => Ok(float(charset.average_chars_per_byte())),
        ("replacement", "()Ljava/lang/String;") => {
            Ok(String::from_utf16(&coder.decoder_replacement())
                .ok()
                .map(|text| Value::Ref(Some(text))))
        }
        ("replaceWith", _) if signature(r, "Ljava/lang/String;", DECODER_TYPE) => {
            let Some(text) = args.first() else {
                return Ok(None);
            };
            if *text == Value::Ref(None) {
                return Err(illegal_argument("Null replacement"));
            }
            let Some(text) = plain_text(rt, text) else {
                return Ok(None);
            };
            let units: Vec<u16> = text.encode_utf16().collect();
            if units.is_empty() {
                return Err(illegal_argument("Empty replacement"));
            }
            // `maxCharsPerByte` is `1.0`: one UTF-16 unit at most.
            if units.len() > 1 {
                return Err(illegal_argument("Replacement too long"));
            }
            coder.replacement = units[0].to_be_bytes().to_vec();
            store_coder(rt, key, &coder);
            Ok(Some(Value::Host(handle.clone())))
        }
        ("decode", _) if signature(r, BYTE_BUFFER_TYPE, CHAR_BUFFER_TYPE) => {
            if coder.reader {
                return Ok(None);
            }
            let Some(input) = args.first() else {
                return Ok(None);
            };
            let Value::Host(source) = input else {
                if *input == Value::Ref(None) {
                    return Err(null_receiver("java.nio.ByteBuffer.remaining()", "in"));
                }
                return Ok(None);
            };
            if source.kind() != HostKind::ByteBuffer {
                return Ok(None);
            }
            let source_key = source.key();
            let (Some(window), Some(array)) = (
                window(rt, source_key),
                rt.fields.get(&field(source_key, ARRAY)).cloned(),
            ) else {
                return Ok(None);
            };
            let Some(bytes) = bytes_of(rt, &array) else {
                return Ok(None);
            };
            let remaining = &bytes[window.position..window.limit];
            if remaining.is_empty() {
                let array = new_char_array(rt, &[]);
                return Ok(Some(new_buffer(rt, HostKind::CharBuffer, array, 0, 0, 0)));
            }
            let coded = codec::decode(
                charset,
                remaining,
                coder.actions,
                &coder.decoder_replacement(),
            );
            coder.state = if coded.failure.is_some() {
                State::End
            } else {
                State::Flushed
            };
            store_coder(rt, key, &coder);
            set_int(rt, source_key, POSITION, window.position + coded.consumed);
            if let Some(failure) = coded.failure {
                return Err(thrown(failure.class(), Some(&failure.message())));
            }
            let total = coded.output.len();
            let capacity =
                codec::capacity(remaining.len(), charset.average_chars_per_byte(), total);
            let mut units = coded.output;
            units.resize(capacity, 0);
            let array = new_char_array(rt, &units);
            Ok(Some(new_buffer(
                rt,
                HostKind::CharBuffer,
                array,
                capacity,
                0,
                total,
            )))
        }
        _ => Ok(None),
    }
}

/// `Charset.newEncoder()`/`newDecoder()`, the coders and the buffers they code through;
/// `Ok(None)` for any other call.
pub(super) fn invoke<H: Host>(
    rt: &mut Runtime<'_, H>,
    r: &MethodRef,
    receiver: Option<&Value>,
    args: &[Value],
) -> Result<Option<Value>, NativeError> {
    match receiver {
        None => invoke_static(rt, r, args),
        Some(Value::Ref(Some(marker))) if r.owner == CHARSET => charset_call(rt, r, marker),
        Some(Value::Host(handle)) => match handle.kind() {
            HostKind::CharsetEncoder => invoke_encoder(rt, r, handle, args),
            HostKind::CharsetDecoder => invoke_decoder(rt, r, handle, args),
            HostKind::ByteBuffer => invoke_byte_buffer(rt, r, handle, args),
            HostKind::CharBuffer => invoke_char_buffer(rt, r, handle),
            _ => Ok(None),
        },
        _ => Ok(None),
    }
}

/// Whether an `InputStreamReader` over `value` is left to the host, which counts it. The reader
/// model decodes UTF-8 text only and does not follow a decoder's state, so a decoder it cannot
/// stand for is refused: one of another charset, one whose state cannot be read, one that is not
/// in the `RESET` state (the JDK's reader throws `IllegalStateException("Current state = ...,
/// new state = CODING")` for it), and one another reader was already built over.
pub(super) fn reader_refuses_decoder<H: Host>(rt: &Runtime<'_, H>, value: &Value) -> bool {
    matches!(value, Value::Host(handle)
    if handle.kind() == HostKind::CharsetDecoder
        && load_coder(rt, handle.key()).is_none_or(|coder| {
            coder.charset != Charset::Utf8 || coder.state != State::Reset || coder.reader
        }))
}

/// A reader was built over `value`: from now on the decoder's own state changes are counted
/// (see `Coder::reader`).
pub(super) fn claim_decoder_for_reader<H: Host>(rt: &mut Runtime<'_, H>, value: &Value) {
    if let Value::Host(handle) = value
        && handle.kind() == HostKind::CharsetDecoder
        && let Some(mut coder) = load_coder(rt, handle.key())
    {
        coder.reader = true;
        store_coder(rt, handle.key(), &coder);
    }
}

/// Whether `value` is a `CharBuffer` of this model.
pub(crate) fn is_char_buffer(value: &Value) -> bool {
    matches!(value, Value::Host(handle) if handle.kind() == HostKind::CharBuffer)
}

/// Whether the call hands a `CharBuffer`, alone or in an array, to a `CharSequence` parameter
/// of a method that is not the jar's own. The models behind those read a `String`, and took a
/// buffer for empty text. `CharsetEncoder.canEncode` reads it.
pub(super) fn reads_char_buffer<H: Host>(
    rt: &Runtime<'_, H>,
    r: &MethodRef,
    receiver: Option<&Value>,
    args: &[Value],
) -> bool {
    r.descriptor.contains("Ljava/lang/CharSequence;")
        && !(r.owner == ENCODER && r.name == "canEncode")
        && args.iter().any(|value| {
            is_char_buffer(value)
                || rt
                    .owned_array(value)
                    .is_some_and(|values| values.iter().any(is_char_buffer))
        })
        && !rt.runs_jar_code(r, receiver)
}

/// Whether `value` is a `CharsetDecoder`.
pub(super) fn is_decoder(value: &Value) -> bool {
    matches!(value, Value::Host(handle) if handle.kind() == HostKind::CharsetDecoder)
}

/// The types a `newEncoder()` object surely is, whatever its exact class.
pub(crate) fn encoder_types(_: &str) -> &'static [&'static str] {
    &[ENCODER, "java/lang/Object"]
}

/// The types a `newDecoder()` object surely is.
pub(crate) fn decoder_types(_: &str) -> &'static [&'static str] {
    &[DECODER, "java/lang/Object"]
}

/// The types a modelled `ByteBuffer` surely is (its class is `HeapByteBuffer`).
pub(crate) fn byte_buffer_types(_: &str) -> &'static [&'static str] {
    &[
        BYTE_BUFFER,
        BUFFER,
        "java/lang/Comparable",
        "java/lang/Object",
    ]
}

/// The types a modelled `CharBuffer` surely is (`HeapCharBuffer` or `StringCharBuffer`).
pub(crate) fn char_buffer_types(_: &str) -> &'static [&'static str] {
    &[
        CHAR_BUFFER,
        BUFFER,
        "java/lang/Comparable",
        "java/lang/CharSequence",
        "java/lang/Appendable",
        "java/lang/Readable",
        "java/lang/Object",
    ]
}

/// A coder or buffer keeps `Object`'s `hashCode` and `toString` (identity-based) and, for a
/// buffer, a content-based `equals`: counted. A coder's `equals` is identity.
pub(crate) const CODER_METHODS: Methods = Methods {
    to_string: |_, _| Ok(None),
    hash_code: |_, _| Ok(None),
    equals: |handle, other, _| {
        Ok(match other {
            Value::Host(other) => handle.same_object(other),
            _ => Some(false),
        })
    },
    instance_of: instance_of_class,
    crosses_jars: |_, _| false,
    compare_to: None,
};

pub(crate) const BUFFER_METHODS: Methods = Methods {
    to_string: |_, _| Ok(None),
    hash_code: |_, _| Ok(None),
    equals: |_, _, _| Ok(None),
    instance_of: instance_of_class,
    crosses_jars: |_, _| false,
    compare_to: None,
};
