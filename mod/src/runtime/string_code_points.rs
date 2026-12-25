//! `String.codePoints()` followed straight by `forEach`, `String.toCharArray()`,
//! `Character.toChars(int)` and the two `identity()` functions, as JDK 25 runs
//! them: the pieces night-config's TOML writer and Forge Config API Port's
//! value reads reach once a Fabric run runs the port's own classes (#124).
//!
//! `Character.toChars` answers one unit for a BMP code point, a surrogate pair
//! for a supplementary one, and throws `IllegalArgumentException("Not a valid
//! Unicode code point: 0x%X")` otherwise. `Function.identity()` and
//! `UnaryOperator.identity()` are each `t -> t`: one non-capturing lambda per
//! method, so each answers the same object every time and the two differ.
//!
//! night-config's TOML writer and parser escape a string with
//! `str.codePoints().forEach(c -> ...)` (`toml/StringWriter`, `StringParser`,
//! `TomlParser`). `codePoints` was counted and answered null, so writing a
//! config threw an NPE on `IntStream.forEach` (every Fabric jar that runs
//! Forge Config API Port's own classes, #124).
//!
//! JDK 25's `String.codePoints()` is a sequential `IntStream` of the string's
//! code points: a surrogate pair is one code point, and an unpaired surrogate
//! is itself. The runtime keeps strings as valid Unicode, so the code points
//! are the string's `char`s. `forEach(IntConsumer)` on that stream runs the
//! consumer once per code point, in order.
//!
//! `String.chars()` and `CharSequence.chars()` (the UTF-16 units, a surrogate
//! pair as its two halves, always `SIZED`) make the same kind of stream here;
//! the stream's stages and terminals are the lazy pipeline's
//! (`stream_pipeline.rs`), which runs each lambda as the JDK does.
//!
//! `forEach`/`forEachOrdered` is answered here only on a stream `codePoints`
//! has just made, with no stage between: the consumer runs once per code
//! point. Every other `forEach`, on `chars()` or after a stage, goes through
//! the pipeline's own terminal.

use super::*;

/// The class a fresh `chars`/`codePoints` stream's marker carries. A jar
/// frame's own stages name the jar's class, never `java/lang/String`.
const SOURCE_CLASS: &str = "java/lang/String";

/// The method of a fresh `codePoints` stream's marker: the one `forEach`
/// runs on directly.
const CODE_POINTS: &str = "codePoints";

impl<H: Host> Runtime<'_, H> {
    /// `String.codePoints()` and `forEach` on the stream it made; `Ok(None)`
    /// for any other call.
    pub(crate) fn invoke_code_points(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        match (r.owner.as_str(), r.name.as_str(), r.descriptor.as_str()) {
            (
                "java/lang/String" | "java/lang/CharSequence",
                name @ ("codePoints" | "chars"),
                "()Ljava/util/stream/IntStream;",
            ) => {
                let Some(Value::Ref(Some(text))) = receiver else {
                    return Ok(None);
                };
                // A `String` receiver: an object (a builder) is a handle.
                if self.string_builders.contains_key(text)
                    && crate::runtime::jar_object::parse_key(text).is_none()
                {
                    return Ok(None);
                }
                let chars = name == "chars";
                let points: Vec<Value> = if chars {
                    // `String.chars()`: the UTF-16 units, a surrogate pair
                    // as its two halves.
                    text.encode_utf16()
                        .map(|unit| Value::Int(i32::from(unit)))
                        .collect()
                } else {
                    text.chars().map(|c| Value::Int(c as i32)).collect()
                };
                let stream = self.new_stream(SOURCE_CLASS, name, points);
                self.record_stream_kind(&stream, "Ljava/util/stream/IntStream;");
                // `chars()` is always SIZED; a Latin-1 string's code points
                // are its chars (SIZED), a UTF-16 one's
                // `CodePointsSpliterator` is not.
                if chars || text.chars().all(|c| u32::from(c) <= 0xFF) {
                    self.mark_sized(&stream);
                }
                Ok(Some(stream))
            }
            ("java/util/function/Function", "identity", "()Ljava/util/function/Function;") => {
                // One object each, which `Runtime::run_composite` answers with
                // its argument (`callback_marker.rs`).
                Ok(Some(crate::runtime::callback_marker::composite(
                    crate::runtime::callback_marker::IDENTITY_FUNCTION,
                    &[],
                )))
            }
            (
                "java/util/function/UnaryOperator",
                "identity",
                "()Ljava/util/function/UnaryOperator;",
            ) => Ok(Some(crate::runtime::callback_marker::composite(
                crate::runtime::callback_marker::IDENTITY_UNARY,
                &[],
            ))),
            ("java/lang/Character", "toChars", "(I)[C") => {
                let point = expect_int(r, StdHost::argument(r, args, 0)?)?;
                let Some(c) = u32::try_from(point).ok().and_then(char::from_u32) else {
                    // A surrogate code point is valid and a single unit.
                    if (0xD800..=0xDFFF).contains(&point) {
                        return Ok(Some(self.new_array_value("[C", vec![Value::Int(point)])));
                    }
                    return Err(NativeError::UncaughtException {
                        class: "java/lang/IllegalArgumentException".into(),
                        message: Some(format!(
                            "Not a valid Unicode code point: 0x{:X}",
                            point as u32
                        )),
                        frame: None,
                    });
                };
                let mut units = [0_u16; 2];
                let units = c
                    .encode_utf16(&mut units)
                    .iter()
                    .map(|unit| Value::Int(i32::from(*unit)))
                    .collect();
                Ok(Some(self.new_array_value("[C", units)))
            }
            // `toCharArray()`: a new `char[]` of the string's UTF-16 units,
            // which the writer path below hands to `Writer.write(char[], ..)`.
            ("java/lang/String", "toCharArray", "()[C") => {
                let Some(Value::Ref(Some(text))) = receiver else {
                    return Ok(None);
                };
                // A `String` receiver: an object (a builder) is a handle.
                if self.string_builders.contains_key(text)
                    && crate::runtime::jar_object::parse_key(text).is_none()
                {
                    return Ok(None);
                }
                let units = text
                    .encode_utf16()
                    .map(|unit| Value::Int(i32::from(unit)))
                    .collect();
                Ok(Some(self.new_array_value("[C", units)))
            }
            ("java/lang/String", "getBytes", "()[B")
            | ("java/lang/String", "getBytes", "(Ljava/nio/charset/Charset;)[B") => {
                let Some(Value::Ref(Some(text))) = receiver else {
                    return Ok(None);
                };
                // U+FFFD may be genuine or a lone surrogate the string lost on the way in (#447):
                // Java encodes the two differently, so decline and let the host count the call
                // (no host model answers getBytes). A genuine U+FFFD is counted too: conservative.
                if text.contains('\u{FFFD}') {
                    return Ok(None);
                }
                let charset = if r.descriptor == "()[B" {
                    "UTF-8"
                } else {
                    let Some(Value::Ref(Some(marker))) = args.first() else {
                        return Err(NativeError::UncaughtException {
                            class: "java/lang/NullPointerException".into(),
                            message: Some("null".into()),
                            frame: None,
                        });
                    };
                    let Some(name) = marker.strip_prefix("charset/") else {
                        return Ok(None);
                    };
                    name
                };
                let bytes: Vec<u8> = match charset {
                    "UTF-8" => text.as_bytes().to_vec(),
                    "US-ASCII" => text
                        .chars()
                        .map(|c| if c.is_ascii() { c as u8 } else { b'?' })
                        .collect(),
                    "ISO-8859-1" => text
                        .chars()
                        .map(|c| if (c as u32) <= 0xff { c as u8 } else { b'?' })
                        .collect(),
                    // No unit to encode, no byte-order mark: `"".getBytes(UTF_16)` is empty.
                    "UTF-16" if text.is_empty() => Vec::new(),
                    "UTF-16" => {
                        let mut out = vec![0xfe, 0xff];
                        for u in text.encode_utf16() {
                            out.extend_from_slice(&u.to_be_bytes());
                        }
                        out
                    }
                    "UTF-16BE" => text.encode_utf16().flat_map(u16::to_be_bytes).collect(),
                    "UTF-16LE" => text.encode_utf16().flat_map(u16::to_le_bytes).collect(),
                    _ => return Ok(None),
                };
                Ok(Some(
                    self.new_array_value(
                        "[B",
                        bytes
                            .into_iter()
                            .map(|b| Value::Int(i32::from(b as i8)))
                            .collect(),
                    ),
                ))
            }
            (
                "java/util/stream/IntStream",
                "forEach" | "forEachOrdered",
                "(Ljava/util/function/IntConsumer;)V",
            ) => {
                let Some(marker) = receiver.and_then(expect_ref) else {
                    return Ok(None);
                };
                if !marker.starts_with(&format!("stream/{SOURCE_CLASS}/{CODE_POINTS}/")) {
                    return Ok(None);
                }
                let Some(points) = self.streams.get(marker).map(|entry| entry.values.clone())
                else {
                    return Ok(None);
                };
                let consumer = StdHost::argument(r, args, 0)?.clone();
                if matches!(consumer, Value::Ref(None)) {
                    // `Objects.requireNonNull(action)`.
                    return Err(NativeError::UncaughtException {
                        class: "java/lang/NullPointerException".into(),
                        message: None,
                        frame: None,
                    });
                }
                let accept = MethodRef {
                    owner: "java/util/function/IntConsumer".into(),
                    name: "accept".into(),
                    descriptor: "(I)V".into(),
                };
                for point in points {
                    if self
                        .invoke_callback(&consumer, std::slice::from_ref(&point))?
                        .is_some()
                    {
                        continue;
                    }
                    match self.dispatch_owner(&accept, 0xb9, Some(&consumer)) {
                        Some((owner, true)) => {
                            self.invoke(
                                &owner,
                                "accept",
                                "(I)V",
                                Some(consumer.clone()),
                                std::slice::from_ref(&point),
                            )?;
                        }
                        _ => {
                            self.host.unknown_operand_call(&accept)?;
                        }
                    }
                }
                Ok(Some(Value::Void))
            }
            _ => Ok(None),
        }
    }
}
