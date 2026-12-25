//! What a call may no longer be answered from: the constructor arguments of `InputStreamReader`
//! and `OutputStreamWriter`, the stream under a decoder reader, and a `CharBuffer` given to a
//! model that reads only a `String`. [`Runtime::guard_operands`] runs before every host and
//! model answer: the direct call, a method reference and a reflective call.

use std::collections::BTreeMap;
use std::ops::{Deref, DerefMut};

use super::*;

const READER: &str = "java/io/InputStreamReader";
/// Set once a decoder reader exists, so a run with none pays one lookup a call.
const READERS: &str = "|decoder.readers";
/// On a decoder reader: the stream it wraps.
const OVER: &str = "reader.over";
/// The files' write count when a stream was opened, or a decoder reader built.
const WRITES: &str = "files.writes";
/// On a stream or reader a `close` call was made on.
const CLOSED: &str = "stream.closed";
/// On a stream handed to another constructor, which may read or close it.
const USED: &str = "stream.used";
/// On a stream a decoder reader wraps: the JDK's reader consumes and closes it.
const TAKEN: &str = "stream.taken";

/// The virtual files' bytes, counting every mutable access. A rewrite, truncation, delete or
/// move all change what an open stream reads or which file it reads, so a stream is known to
/// read the bytes its path holds only while the count stands.
#[derive(Default)]
pub(super) struct FileBytes {
    files: BTreeMap<String, Vec<u8>>,
    writes: i64,
}

impl From<BTreeMap<String, Vec<u8>>> for FileBytes {
    fn from(files: BTreeMap<String, Vec<u8>>) -> Self {
        Self { files, writes: 0 }
    }
}

impl Deref for FileBytes {
    type Target = BTreeMap<String, Vec<u8>>;

    fn deref(&self) -> &Self::Target {
        &self.files
    }
}

impl DerefMut for FileBytes {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.writes += 1;
        &mut self.files
    }
}

fn thrown_npe(message: Option<&str>) -> NativeError {
    NativeError::UncaughtException {
        class: "java/lang/NullPointerException".into(),
        message: message.map(str::to_owned),
        frame: None,
    }
}

/// The argument checks of the two classes' constructors, by descriptor and in the JDK's order:
/// `Reader(lock)`/`Writer(lock)`'s bare NPE for a `null` stream, then the second argument's.
/// `true` for a coder the model cannot stand for: any `CharsetEncoder` (the writer model writes
/// only the charsets a `Charset` names) and a `CharsetDecoder` that is not one `newDecoder()`
/// made, such as a jar's own subclass.
fn unmodelled_coder(r: &MethodRef, args: &[Value]) -> Result<bool, NativeError> {
    let stream = match r.owner.as_str() {
        READER => "(Ljava/io/InputStream;",
        "java/io/OutputStreamWriter" => "(Ljava/io/OutputStream;",
        _ => return Ok(false),
    };
    let Some(second) = r
        .descriptor
        .strip_prefix(stream)
        .and_then(|rest| rest.strip_suffix(")V"))
    else {
        return Ok(false);
    };
    if matches!(args.first(), Some(Value::Ref(None))) {
        return Err(thrown_npe(None));
    }
    let Some(coder) = args.get(1) else {
        return Ok(false);
    };
    let (name, unmodelled) = match second {
        "Ljava/lang/String;" => ("charsetName", false),
        "Ljava/nio/charset/Charset;" => ("charset", false),
        "Ljava/nio/charset/CharsetDecoder;" => {
            ("charset decoder", !charset_coder::is_decoder(coder))
        }
        "Ljava/nio/charset/CharsetEncoder;" => ("charset encoder", true),
        _ => return Ok(false),
    };
    if *coder == Value::Ref(None) {
        return Err(thrown_npe(Some(name)));
    }
    Ok(unmodelled)
}

impl<H: Host> Runtime<'_, H> {
    fn mark(&self, key: &str, name: &str) -> Option<&Value> {
        self.fields.get(&format!("{key}|{name}"))
    }

    fn set_mark(&mut self, key: &str, name: &str, value: Value) {
        self.fields.insert(format!("{key}|{name}"), value);
    }

    /// The name one opening of an input stream goes by; `None` for anything else. The host
    /// hands the same marker out each time a jar resource is opened.
    fn stream_id(&self, marker: &str) -> Option<String> {
        if self.io_stream_paths.contains_key(marker) {
            return Some(marker.to_owned());
        }
        let (opening, _) = self.host.resource_stream_peek(marker)?;
        Some(format!("{marker}@{opening}"))
    }

    pub(super) fn note_stream_opened(&mut self, marker: &str) {
        self.set_mark(marker, WRITES, Value::Long(self.io_file_bytes.writes));
    }

    /// Whether no file was written, truncated, deleted or moved since `key` was marked.
    pub(super) fn files_unchanged_since(&self, key: &str) -> bool {
        self.mark(key, WRITES) == Some(&Value::Long(self.io_file_bytes.writes))
    }

    /// A decoder reader was built over `stream`: from now on the stream is the reader's.
    pub(super) fn claim_stream_for_reader(&mut self, reader: &str, stream: &str) {
        let Some(id) = self.stream_id(stream) else {
            return;
        };
        self.fields.insert(READERS.into(), Value::Int(1));
        self.set_mark(&id, TAKEN, Value::Int(1));
        self.set_mark(reader, OVER, Value::Ref(Some(id)));
        if self.io_stream_paths.contains_key(stream) {
            self.note_stream_opened(reader);
        }
    }

    /// A `BufferedReader` took `from`'s text: it stands over the same stream.
    pub(super) fn move_decoder_reader(&mut self, from: &str, to: &str) {
        for name in [OVER, WRITES] {
            if let Some(value) = self.mark(from, name).cloned() {
                self.set_mark(to, name, value);
            }
        }
    }

    /// Whether the call only hands its operands to the jar's own code, which answers for what
    /// it does with them: a method the jar declares, or a lambda or method reference, whose
    /// target is guarded when it runs.
    pub(super) fn runs_jar_code(&self, r: &MethodRef, receiver: Option<&Value>) -> bool {
        if receiver.is_some_and(|value| callback_marker::lambda_of(value).is_some()) {
            return true;
        }
        let class = receiver.and_then(|value| self.jar_object_class(value));
        let class = class.as_deref().unwrap_or(&r.owner);
        matches!(
            self.member_owner(class, &r.name, &r.descriptor),
            Some((_, true))
        )
    }

    /// `Some` for a call that must not be answered: counted. Also throws what the two
    /// constructors throw for their arguments, and records what the call does to a stream.
    /// `special` for `invokespecial`: a constructor or a `super` call runs the method its
    /// symbolic owner has, whatever the receiver's class overrides.
    pub(crate) fn guard_operands(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
        special: bool,
    ) -> Result<Option<Value>, NativeError> {
        let constructor = r.name == "<init>";
        // The object virtual dispatch selects a jar method on.
        let selects = receiver.filter(|_| !special && !constructor);
        let mut count = constructor && unmodelled_coder(r, args)?;
        count |= charset_coder::reads_char_buffer(self, r, selects, args);
        let closing = r.name.starts_with("close");
        let readers = self.fields.contains_key(READERS);
        let reader_constructor = constructor && r.owner == READER;
        let wrapping = constructor && r.owner.starts_with("java/") && r.owner != READER;
        if (closing || readers || wrapping || reader_constructor)
            && r.owner != "java/util/Objects"
            && !self.runs_jar_code(r, selects)
        {
            let skip = usize::from(constructor && receiver.is_some());
            for operand in receiver.into_iter().chain(args).skip(skip) {
                let Some(marker) = expect_ref(operand)
                    .or_else(|| host_service::stream_marker(operand))
                    .cloned()
                else {
                    continue;
                };
                if readers && let Some(Value::Ref(Some(stream))) = self.mark(&marker, OVER) {
                    let stream = stream.clone();
                    if closing {
                        self.set_mark(&marker, CLOSED, Value::Int(1));
                    } else if self.mark(&marker, CLOSED).is_some()
                        || self.mark(&stream, CLOSED).is_some()
                        || (self.mark(&marker, WRITES).is_some()
                            && !self.files_unchanged_since(&marker))
                    {
                        // What the JDK's reader would read now is not the text held.
                        self.string_readers.remove(&marker);
                        self.reader_positions_unknown.insert(marker.clone());
                        count = true;
                    }
                }
                let Some(id) = self.stream_id(&marker) else {
                    continue;
                };
                if closing {
                    self.set_mark(&id, CLOSED, Value::Int(1));
                    continue;
                }
                count |= readers && self.mark(&id, TAKEN).is_some();
                if reader_constructor {
                    count |= self.mark(&id, CLOSED).is_some()
                        || (r.descriptor.ends_with("CharsetDecoder;)V")
                            && self.mark(&id, USED).is_some());
                }
                // A later decoder reader cannot know what another reader of the stream left.
                if wrapping || reader_constructor {
                    self.set_mark(&id, USED, Value::Int(1));
                }
            }
        }
        if count {
            return self.host.unknown_operand_call(r).map(Some);
        }
        Ok(None)
    }
}
