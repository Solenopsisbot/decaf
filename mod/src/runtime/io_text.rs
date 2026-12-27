//! Review round 8 (F1, F2): the one allow-list for the `java.io` text constructors the model
//! answers (`invoke_io`'s `FileReader`, `InputStreamReader`, `BufferedReader`, `FileWriter`,
//! `PrintWriter`, `OutputStreamWriter`, `BufferedWriter` and `PrintStream` arms).
//!
//! Earlier rounds listed the shapes the model got wrong (a null stream, a size of 0, a charset
//! name, a mod's writer) one review at a time, and each review found their siblings. This
//! module lists the shapes the model *proves* instead, and every other constructor is counted
//! before an arm runs:
//!
//! * the descriptor is one of the owner's listed forms ([`shapes`]);
//! * a buffer size is positive (JDK 25 throws `IllegalArgumentException: Buffer size <= 0`);
//! * a charset is a `Charset` object, never a name, an encoder or `null`: exactly UTF-8 for a
//!   reader (the model decodes UTF-8 only), or one the writer model encodes exactly
//!   (`Runtime::encode_io_text`); a decoder is the model's own UTF-8 `CharsetDecoder`;
//! * a wrapped writer or output stream is a sink the model holds, of the JDK's own class, on
//!   no counted chain (a mod's `Writer` runs its own `write`, which a model sink would never
//!   call; a `null` one is the JDK's NPE);
//! * a wrapped reader or input stream is a source the model holds the text of, of the JDK's
//!   own class, on no counted chain, or `null` (each arm throws the JDK's bare NPE for it);
//! * the bytes a reader decodes are valid UTF-8. The model's text of malformed bytes replaces
//!   each bad byte, where JDK 25's decoder replaces each malformed *sequence*
//!   (`F0 90 80 61` is two characters in Java, four in a per-byte reading), and a `REPORT`
//!   decoder throws. Valid UTF-8 decodes the same under every error action.
//!
//! A new sibling (another constructor, another charset entry point) is counted by default.
//!
//! Review round 9 (B2) moved the check to one gate at the head of the dispatch chain
//! (`Runtime::io_text_constructor_gate`), so it also covers the in-memory constructors the
//! model answers outside `invoke_io` ([`MEMORY_CONSTRUCTORS`]), and made `null` a shape no
//! file-naming parameter accepts (`new PrintWriter((String) null)` is the JDK's NPE, which
//! the arms used to answer with a dummy in-memory sink).

use super::*;

/// The owners whose constructors [`Runtime::io_text_constructor_allowed`] decides.
pub(crate) const TEXT_CONSTRUCTORS: &[&str] = &[
    "java/io/FileReader",
    "java/io/InputStreamReader",
    "java/io/BufferedReader",
    "java/io/FileWriter",
    "java/io/PrintWriter",
    "java/io/OutputStreamWriter",
    "java/io/BufferedWriter",
    "java/io/PrintStream",
];

/// Review round 9 (B2): the in-memory text and byte constructors, answered outside `invoke_io`
/// (`StringWriter`, `ByteArrayOutputStream` in `invoke_io`'s sink arms, `StringReader` in
/// `invoke_gson`, `ByteArrayInputStream` in `invoke_byte_streams`). Their JDK 25 checks:
/// a negative size is an `IllegalArgumentException`, a `null` string or array an NPE, and
/// `ByteArrayInputStream(buf, offset, length)` keeps `pos = offset`,
/// `count = min(offset + length, buf.length)` unchecked, so an offset outside the array or
/// a negative length leaves a stream whose `read` throws or whose `available` is negative.
/// The model answers only the shapes where none of that happens.
pub(crate) const MEMORY_CONSTRUCTORS: &[&str] = &[
    "java/io/StringWriter",
    "java/io/ByteArrayOutputStream",
    "java/io/StringReader",
    "java/io/ByteArrayInputStream",
];

/// The charsets the writer model encodes exactly (`Runtime::encode_io_text`).
const WRITER_CHARSETS: &[&str] = &[
    "UTF-8",
    "US-ASCII",
    "ISO-8859-1",
    "UTF-16BE",
    "UTF-16LE",
    "UTF-16",
];

/// The JDK writer and output-stream classes a writer model sink stands for
/// (`Runtime::io_bind_writer`).
const SINK_CLASSES: &[&str] = &[
    "java/io/BufferedWriter",
    "java/io/FileWriter",
    "java/io/OutputStreamWriter",
    "java/io/StringWriter",
    "java/io/PrintWriter",
    "java/io/PrintStream",
    "java/io/OutputStream",
    "java/io/FileOutputStream",
    "java/io/ByteArrayOutputStream",
];

const STRING: &str = "Ljava/lang/String;";
const FILE: &str = "Ljava/io/File;";
const CHARSET: &str = "Ljava/nio/charset/Charset;";
const DECODER: &str = "Ljava/nio/charset/CharsetDecoder;";
const READER: &str = "Ljava/io/Reader;";
const WRITER: &str = "Ljava/io/Writer;";
const INPUT: &str = "Ljava/io/InputStream;";
const OUTPUT: &str = "Ljava/io/OutputStream;";

/// The constructor forms (parameter lists) `owner` is answered for.
fn shapes(owner: &str) -> &'static [&'static [&'static str]] {
    match owner {
        "java/io/FileReader" => &[&[STRING], &[FILE], &[STRING, CHARSET], &[FILE, CHARSET]],
        "java/io/InputStreamReader" => &[&[INPUT], &[INPUT, CHARSET], &[INPUT, DECODER]],
        "java/io/BufferedReader" => &[&[READER], &[READER, "I"]],
        "java/io/FileWriter" => &[
            &[STRING],
            &[FILE],
            &[STRING, "Z"],
            &[FILE, "Z"],
            &[STRING, CHARSET],
            &[FILE, CHARSET],
            &[STRING, CHARSET, "Z"],
            &[FILE, CHARSET, "Z"],
        ],
        "java/io/PrintWriter" => &[
            &[WRITER],
            &[WRITER, "Z"],
            &[OUTPUT],
            &[OUTPUT, "Z"],
            &[OUTPUT, "Z", CHARSET],
            &[STRING],
            &[FILE],
            &[STRING, CHARSET],
            &[FILE, CHARSET],
        ],
        "java/io/OutputStreamWriter" => &[&[OUTPUT], &[OUTPUT, CHARSET]],
        "java/io/BufferedWriter" => &[&[WRITER], &[WRITER, "I"]],
        // The arm binds the stream and sets no charset: only the default-charset forms.
        "java/io/PrintStream" => &[&[OUTPUT], &[OUTPUT, "Z"]],
        "java/io/StringWriter" | "java/io/ByteArrayOutputStream" => &[&[], &["I"]],
        "java/io/StringReader" => &[&[STRING]],
        "java/io/ByteArrayInputStream" => &[&["[B"], &["[B", "I", "I"]],
        _ => &[],
    }
}

impl<H: Host> Runtime<'_, H> {
    /// Review round 9 (B2): the one constructor gate, run before any model arm. A constructor
    /// of a [`TEXT_CONSTRUCTORS`] or [`MEMORY_CONSTRUCTORS`] owner outside the allow-list is
    /// counted here; `None` lets the dispatch chain go on.
    pub(crate) fn io_text_constructor_gate(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        if r.name != "<init>"
            || receiver.is_none()
            || !(TEXT_CONSTRUCTORS.contains(&r.owner.as_str())
                || MEMORY_CONSTRUCTORS.contains(&r.owner.as_str()))
            || self.io_text_constructor_allowed(r, args)
        {
            return Ok(None);
        }
        self.host.unknown_operand_call(r).map(Some)
    }

    /// Whether the model answers the text constructor `r` (an owner in [`TEXT_CONSTRUCTORS`])
    /// with `args`: every check in the module docs holds. Anything else is counted.
    pub(crate) fn io_text_constructor_allowed(&self, r: &MethodRef, args: &[Value]) -> bool {
        let params = crate::runtime::jdk_string_builder::parameters(&r.descriptor);
        if params.len() != args.len() || !shapes(&r.owner).contains(&params.as_slice()) {
            return false;
        }
        if MEMORY_CONSTRUCTORS.contains(&r.owner.as_str()) {
            return self.io_memory_constructor_allowed(r, args);
        }
        let reading = r.owner.ends_with("Reader");
        for (param, value) in params.iter().zip(args) {
            let ok = match *param {
                "I" => matches!(value, Value::Int(size) if *size > 0),
                "Z" => true,
                // A file named by `null` is the JDK's NPE, never a file the arm opens.
                STRING | FILE => *value != Value::Ref(None),
                CHARSET => self.io_charset_allowed(value, reading),
                DECODER => matches!(
                    value,
                    Value::Ref(Some(decoder)) if decoder.starts_with("charset-decoder/UTF-8/")
                ),
                WRITER | OUTPUT => self.io_text_sink_bound(value),
                READER | INPUT => self.io_text_source_valid(value),
                _ => false,
            };
            if !ok {
                return false;
            }
        }
        // `FileReader` decodes the file it opens: its bytes must be valid UTF-8.
        if r.owner == "java/io/FileReader"
            && let Some(path) = args.first().and_then(|value| self.io_path_of(value))
            && self
                .io_file_bytes
                .get(&path)
                .is_some_and(|bytes| std::str::from_utf8(bytes).is_err())
        {
            return false;
        }
        true
    }

    /// [`MEMORY_CONSTRUCTORS`]' shapes (the descriptor already matched [`shapes`]): a size is
    /// not negative, a string is not `null`, an array is one the model holds, and a
    /// `ByteArrayInputStream` slice starts inside its array with a length that is not
    /// negative and an end that fits an `int`. Review round 10 (NB2): JDK 25 computes
    /// `count = Math.min(offset + length, buf.length)` with a wrapping `iadd`, so
    /// `(buf, 2, Integer.MAX_VALUE)` leaves `count` negative: `read()` is -1, `available()`
    /// 2147483647 and `readAllBytes()` an `OutOfMemoryError`. That state is counted, not
    /// modelled.
    fn io_memory_constructor_allowed(&self, r: &MethodRef, args: &[Value]) -> bool {
        match (r.owner.as_str(), args) {
            (_, []) => true,
            ("java/io/StringWriter" | "java/io/ByteArrayOutputStream", [Value::Int(size)]) => {
                *size >= 0
            }
            ("java/io/StringReader", [text]) => *text != Value::Ref(None),
            ("java/io/ByteArrayInputStream", [array, rest @ ..]) => {
                let Some(length) = self.owned_array(array).map(|values| values.len()) else {
                    return false;
                };
                match rest {
                    [] => true,
                    [Value::Int(offset), Value::Int(count)] => {
                        usize::try_from(*offset).is_ok_and(|offset| offset <= length)
                            && *count >= 0
                            && offset.checked_add(*count).is_some()
                    }
                    _ => false,
                }
            }
            _ => false,
        }
    }

    /// A `Charset` operand the model reproduces: the JDK constant's marker (`charset/<name>`),
    /// UTF-8 for a reader, one [`WRITER_CHARSETS`] names for a writer. A name, an encoder, a
    /// mod's `Charset` or `null` is not.
    pub(crate) fn io_charset_allowed(&self, value: &Value, reading: bool) -> bool {
        let Value::Ref(Some(text)) = value else {
            return false;
        };
        let Some(name) = text.strip_prefix("charset/") else {
            return false;
        };
        if reading {
            name == "UTF-8"
        } else {
            WRITER_CHARSETS.contains(&name)
        }
    }

    /// A writer or output stream a wrapper may bind to: a JDK sink class the model holds a
    /// sink for, on no counted chain. `null`, a mod's object and any stream the model does not
    /// write for are not.
    fn io_text_sink_bound(&self, value: &Value) -> bool {
        let Some(key) = jar_object::object_key(value) else {
            return false;
        };
        jar_object::key_class(key).is_some_and(|class| SINK_CLASSES.contains(&class))
            && self.io_sink_key(key).is_some()
            && !self.io_chain_counted(key)
    }

    /// A reader or input stream a reader may wrap: `null` (the arm throws the JDK's NPE), or a
    /// source the model holds the text of (a model reader or stream, of the JDK's own class, on
    /// no counted chain, or a jar resource the host holds) whose bytes are valid UTF-8.
    fn io_text_source_valid(&self, value: &Value) -> bool {
        if *value == Value::Ref(None) {
            return true;
        }
        let Some(marker) = expect_ref(value) else {
            return false;
        };
        // Fileio round 11b (B1): a closed reader, or one at an unknown position, holds no text
        // the model knows either (`Runtime::io_reader_refused`).
        if self.io_mod_class_marker(marker) || self.io_reader_refused(marker) {
            return false;
        }
        if self.string_readers.contains_key(marker) {
            let path = self
                .io_paths
                .get(marker)
                .or_else(|| self.io_stream_paths.get(marker));
            return path
                .and_then(|path| self.io_file_bytes.get(path))
                .is_none_or(|bytes| std::str::from_utf8(bytes).is_ok());
        }
        self.host
            .resource_stream_peek(marker)
            .is_some_and(|bytes| std::str::from_utf8(&bytes).is_ok())
    }
}
