//! Reading JSON text into Gson's tree: `JsonParser.parseString`/`parseReader`
//! (and the deprecated instance `parse`), and `Gson#fromJson` into a tree
//! class, as gson-2.14.0's `JsonReader` in `LENIENT` mode and
//! `JsonElementTypeAdapter.read` build it.
//!
//! A number becomes a `LazilyParsedNumber` holding the token's text; a
//! repeated name keeps its first position with the last value
//! (`JsonObject.add`); an empty document (whitespace and comments only) is
//! `JsonNull` for `JsonParser` and `null` for `Gson#fromJson`.
//!
//! Counted instead of answered: a document using the lenient forms this
//! parser does not reproduce (unquoted or single-quoted text, `;`/`=`
//! separators, implied `null`s, upper-case keywords, the `)]}'` prefix), and a
//! malformed document; a reader whose text the runtime does not hold; a JSON `null`,
//! or a value of the wrong kind, read into a tree class through `fromJson`
//! (the type adapter's message carries the reader's path); and any read from a
//! `Gson` whose options are themselves counted (#49).
//!
//! A document nested past Gson's 255 levels, read as Gson reads it up to the
//! 256th opening bracket, throws what gson-2.14.0 throws there (#262): a
//! `JsonSyntaxException` whose cause is `MalformedJsonException: Nesting limit
//! 255 reached at line L column C path P` ([`Parsed::TooDeep`]).

use super::*;

const JSON_PARSER: &str = "com/google/gson/JsonParser";

/// Gson's `JsonReader` nesting limit: 255 nested arrays or objects parse,
/// the 256th throws ([`Parsed::TooDeep`]).
const MAX_TREE_DEPTH: usize = 255;

/// The class `Gson.fromJson` and `JsonParser` throw for a malformed document,
/// and the reader's exception it wraps (`JsonSyntaxException(cause)`).
pub(crate) const JSON_SYNTAX_EXCEPTION: &str = "com/google/gson/JsonSyntaxException";
pub(crate) const MALFORMED_JSON_EXCEPTION: &str = "com/google/gson/stream/MalformedJsonException";

/// One parsed JSON value, before it becomes runtime objects.
#[derive(Clone)]
pub(crate) enum Tree {
    Object(Vec<(String, Tree)>),
    Array(Vec<Tree>),
    Str(String),
    Num(String),
    Bool(bool),
    Null,
}

/// The outcome of reading a document with `JsonReader` in `LENIENT` mode.
pub(crate) enum Parsed {
    /// Only whitespace and comments: `Streams.parse` answers `JsonNull` and
    /// `Gson.fromJson` answers `null`.
    Empty,
    Value(Tree),
    /// Nested past [`MAX_TREE_DEPTH`], with everything before the offending
    /// bracket read as Gson reads it: the reader's `MalformedJsonException`
    /// message.
    TooDeep(String),
    /// Strict-mode syntax error that Gson 2.14's `StrictJsonParser` rejects
    /// with `JsonSyntaxException` (for example a number token rejected by
    /// `JsonReader.peekNumber()` due to the 1024-char buffer limit or 64-bit
    /// integer accumulator zero-wrap).
    StrictSyntaxError,
    /// A form this parser does not reproduce, or a malformed document.
    Unsupported,
}

/// One open container on [`Parser`]'s way down, as `JsonReader.getPath`
/// names it: the index of the array element being read, or the object
/// member's name (decoded, unquoted).
enum PathPart {
    Index(usize),
    Name(String),
}

/// A strict-JSON reader plus the lenient forms whose result is unambiguous:
/// `//`, `#` and `/* */` comments, unescaped control characters in strings,
/// and the `\'` escape. Anything else gives up rather than guess.
pub(crate) struct Parser<'a> {
    bytes: &'a [u8],
    text: &'a str,
    pos: usize,
    /// A name repeated in one object: `JsonObject.add` keeps it (first
    /// position, last value), Gson's map adapter throws "duplicate key".
    duplicate: bool,
    allow_special_floats: bool,
    /// When true, reject Gson's lenient forms (comments, `\'` escape, unescaped
    /// control characters) so parsing matches `StrictJsonParser`. Both strict
    /// and lenient `JsonReader` skip one leading byte order mark (`U+FEFF`).
    strict: bool,
    /// The containers open at the current position.
    path: Vec<PathPart>,
    /// The nesting-limit message, once the 256th bracket is reached.
    too_deep: Option<String>,
    /// True when strict mode rejected a token that Gson 2.14's `StrictJsonParser`
    /// always rejects with `JsonSyntaxException`.
    strict_syntax_error: bool,
}

impl<'a> Parser<'a> {
    pub(crate) fn parse(text: &'a str) -> Parsed {
        Self::parse_noting_duplicates(text).0
    }

    /// Parse strict RFC 8259 JSON (matching Minecraft's `StrictJsonParser`),
    /// preserving raw number text in [`Tree::Num`].
    pub(crate) fn parse_strict(text: &'a str) -> Parsed {
        Self::parse_with_options(text, false, true).0
    }

    /// [`Self::parse`], and whether any object repeated a name.
    pub(crate) fn parse_noting_duplicates(text: &'a str) -> (Parsed, bool) {
        Self::parse_noting_duplicates_with_special_floats(text, false)
    }

    /// Parse the lenient numeric spellings Gson's `JsonReader` accepts when
    /// its strictness is not `STRICT`.
    pub(crate) fn parse_noting_duplicates_with_special_floats(
        text: &'a str,
        allow_special_floats: bool,
    ) -> (Parsed, bool) {
        Self::parse_with_options(text, allow_special_floats, false)
    }

    fn parse_with_options(
        text: &'a str,
        allow_special_floats: bool,
        strict: bool,
    ) -> (Parsed, bool) {
        if text.len() > MAX_GSON_JSON_BYTES {
            return (Parsed::Unsupported, false);
        }
        let mut parser = Parser {
            bytes: text.as_bytes(),
            text,
            // `JsonReader`'s first fill skips one byte order mark in both strict and lenient mode.
            pos: if text.starts_with('\u{feff}') { 3 } else { 0 },
            duplicate: false,
            allow_special_floats,
            strict,
            path: Vec::new(),
            too_deep: None,
            strict_syntax_error: false,
        };
        let parsed = (|| {
            parser.skip_space()?;
            if parser.pos == parser.bytes.len() {
                return Some(Parsed::Empty);
            }
            let value = parser.value(0)?;
            parser.skip_space()?;
            (parser.pos == parser.bytes.len()).then_some(Parsed::Value(value))
        })();
        let parsed = match (parsed, parser.too_deep, parser.strict_syntax_error) {
            (Some(parsed), _, _) => parsed,
            (None, Some(message), _) => Parsed::TooDeep(message),
            (None, None, true) => Parsed::StrictSyntaxError,
            (None, None, false) => Parsed::Unsupported,
        };
        (parsed, parser.duplicate)
    }

    /// `MalformedJsonException`'s message for the bracket at `self.pos`, the
    /// one past the limit: `JsonReader.locationString` after it consumed that
    /// bracket. The line counts every `\n` before it (in strings and comments
    /// too, not `\r`); the column is in UTF-16 units from the line's start
    /// (after a leading byte order mark on the first line), past the bracket,
    /// plus one. Captured in `tests/fixtures/gson_parse_depth/java25.txt`.
    fn nesting_message(&self) -> String {
        let before = &self.text[..self.pos];
        let line = 1 + before.matches('\n').count();
        let line_start = match before.rfind('\n') {
            Some(newline) => newline + 1,
            None if self.text.starts_with('\u{feff}') => 3,
            None => 0,
        };
        let column = self.text[line_start..=self.pos].encode_utf16().count() + 1;
        let mut path = String::from("$");
        for part in &self.path {
            match part {
                PathPart::Index(index) => path.push_str(&format!("[{index}]")),
                PathPart::Name(name) => {
                    path.push('.');
                    path.push_str(name);
                }
            }
        }
        format!("Nesting limit {MAX_TREE_DEPTH} reached at line {line} column {column} path {path}")
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    /// `JsonReader.nextNonWhitespace`: the four whitespace characters and,
    /// in lenient mode, the three comment forms. A lone `/` gives up.
    fn skip_space(&mut self) -> Option<()> {
        loop {
            match self.peek() {
                Some(b' ' | b'\t' | b'\n' | b'\r') => self.pos += 1,
                Some(b'#') if !self.strict => self.skip_line(),
                Some(b'/') if !self.strict => match self.bytes.get(self.pos + 1) {
                    Some(b'/') => self.skip_line(),
                    Some(b'*') => {
                        let rest = &self.text[self.pos + 2..];
                        let end = rest.find("*/")?;
                        self.pos += 2 + end + 2;
                    }
                    _ => return None,
                },
                _ => return Some(()),
            }
        }
    }

    fn skip_line(&mut self) {
        while let Some(byte) = self.peek() {
            self.pos += 1;
            if byte == b'\n' || byte == b'\r' {
                break;
            }
        }
    }

    /// After a number or keyword the next character must end the token, or
    /// the lenient reader reads the whole run as unquoted text.
    fn at_delimiter(&self) -> bool {
        match self.peek() {
            None | Some(b' ' | b'\t' | b'\n' | b'\r' | b',' | b']' | b'}') => true,
            Some(b'/' | b'#') => !self.strict,
            _ => false,
        }
    }

    fn value(&mut self, depth: usize) -> Option<Tree> {
        if self.allow_special_floats {
            for token in ["-Infinity", "Infinity", "NaN"] {
                if self.text[self.pos..].starts_with(token) {
                    self.pos += token.len();
                    if self.at_delimiter() {
                        return Some(Tree::Num(token.to_owned()));
                    }
                    return None;
                }
            }
        }
        match self.peek()? {
            b'{' => {
                if depth >= MAX_TREE_DEPTH {
                    self.too_deep = Some(self.nesting_message());
                    return None;
                }
                self.pos += 1;
                let mut members: Vec<(String, Tree)> = Vec::new();
                self.skip_space()?;
                if self.peek() == Some(b'}') {
                    self.pos += 1;
                    return Some(Tree::Object(members));
                }
                self.path.push(PathPart::Name(String::new()));
                loop {
                    if self.peek() != Some(b'"') {
                        return None;
                    }
                    let name = self.string()?;
                    if let Some(last) = self.path.last_mut() {
                        *last = PathPart::Name(name.clone());
                    }
                    self.skip_space()?;
                    if self.peek() != Some(b':') {
                        return None;
                    }
                    self.pos += 1;
                    self.skip_space()?;
                    let value = self.value(depth + 1)?;
                    // `JsonObject.add` keeps a repeated name at its first
                    // position with the last value.
                    match members.iter_mut().find(|(existing, _)| *existing == name) {
                        Some(member) => {
                            member.1 = value;
                            self.duplicate = true;
                        }
                        None => members.push((name, value)),
                    }
                    self.skip_space()?;
                    match self.peek()? {
                        b',' => {
                            self.pos += 1;
                            self.skip_space()?;
                        }
                        b'}' => {
                            self.pos += 1;
                            self.path.pop();
                            return Some(Tree::Object(members));
                        }
                        _ => return None,
                    }
                }
            }
            b'[' => {
                if depth >= MAX_TREE_DEPTH {
                    self.too_deep = Some(self.nesting_message());
                    return None;
                }
                self.pos += 1;
                let mut elements = Vec::new();
                self.skip_space()?;
                if self.peek() == Some(b']') {
                    self.pos += 1;
                    return Some(Tree::Array(elements));
                }
                self.path.push(PathPart::Index(0));
                loop {
                    if let Some(last) = self.path.last_mut() {
                        *last = PathPart::Index(elements.len());
                    }
                    elements.push(self.value(depth + 1)?);
                    self.skip_space()?;
                    match self.peek()? {
                        b',' => {
                            self.pos += 1;
                            self.skip_space()?;
                        }
                        b']' => {
                            self.pos += 1;
                            self.path.pop();
                            return Some(Tree::Array(elements));
                        }
                        _ => return None,
                    }
                }
            }
            b'"' => self.string().map(Tree::Str),
            b't' => self.keyword("true", Tree::Bool(true)),
            b'f' => self.keyword("false", Tree::Bool(false)),
            b'n' => self.keyword("null", Tree::Null),
            b'-' | b'0'..=b'9' => {
                let start = self.pos;
                while self.peek().is_some_and(|byte| {
                    matches!(byte, b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9')
                }) {
                    self.pos += 1;
                }
                let text = &self.text[start..self.pos];
                if !self.at_delimiter() {
                    return None;
                }
                let Some(int_digits) = rfc8259_number_int_digits(text) else {
                    return None;
                };
                if gson_peek_number_accepts(text, int_digits) {
                    json_number(text).map(|_| Tree::Num(text.to_owned()))
                } else if !self.strict {
                    // Gson 2.14 lenient mode (`JsonReader.doPeek`): `peekNumber()`
                    // returned `PEEKED_NONE` on a >= 1024-char token or a 64-bit
                    // accumulator zero-wrap followed by another integer digit, so
                    // `JsonReader` falls back to `PEEKED_UNQUOTED` (a JSON string).
                    Some(Tree::Str(text.to_owned()))
                } else {
                    self.strict_syntax_error = true;
                    None
                }
            }
            _ => None,
        }
    }

    fn keyword(&mut self, word: &str, tree: Tree) -> Option<Tree> {
        if !self.text[self.pos..].starts_with(word) {
            return None;
        }
        self.pos += word.len();
        self.at_delimiter().then_some(tree)
    }

    /// A double-quoted string from its opening quote.
    fn string(&mut self) -> Option<String> {
        self.pos += 1;
        let mut units: Vec<u16> = Vec::new();
        loop {
            let ch = self.text[self.pos..].chars().next()?;
            self.pos += ch.len_utf8();
            match ch {
                '"' => break,
                '\\' => {
                    let escaped = self.text[self.pos..].chars().next()?;
                    self.pos += escaped.len_utf8();
                    let unit = match escaped {
                        'u' => {
                            let hex = self.text.get(self.pos..self.pos + 4)?;
                            if !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                                return None;
                            }
                            self.pos += 4;
                            u16::from_str_radix(hex, 16).ok()?
                        }
                        't' => 0x09,
                        'b' => 0x08,
                        'n' => 0x0a,
                        'r' => 0x0d,
                        'f' => 0x0c,
                        '\'' if !self.strict => escaped as u16,
                        '"' | '\\' | '/' => escaped as u16,
                        _ => return None,
                    };
                    units.push(unit);
                }
                ch if self.strict && (ch as u32) < 0x20 => return None,
                ch => {
                    let mut buffer = [0u16; 2];
                    units.extend_from_slice(ch.encode_utf16(&mut buffer));
                }
            }
        }
        // A lone surrogate has no Rust `String`: give up.
        String::from_utf16(&units).ok()
    }
}

/// What one `fromJson`/`parseReader` source holds.
enum Source {
    Text(String),
    /// A Java `null` string: `Gson.fromJson((String) null, ...)` is `null`.
    Null,
    /// A reader the runtime does not hold the text of.
    Unknown,
}

impl<H: Host> Runtime<'_, H> {
    /// Runtime objects for one parsed value, as `JsonElementTypeAdapter.read`
    /// builds them.
    pub(crate) fn materialize(&mut self, tree: Tree) -> Result<Value, NativeError> {
        Ok(match tree {
            Tree::Null => null_instance(),
            Tree::Bool(value) => self.new_primitive(Prim::Bool(value)),
            Tree::Str(text) => self.new_primitive(Prim::Str(text)),
            Tree::Num(text) => {
                let number = self.new_lazy_number(text);
                self.new_primitive(Prim::Num(number))
            }
            Tree::Array(elements) => {
                let array = self.new_json_array()?;
                let Some(target) = self.elements_of(expect_string(&array)) else {
                    return Ok(array);
                };
                for element in elements {
                    let element = self.materialize(element)?;
                    self.list_add(&target, element)?;
                }
                array
            }
            Tree::Object(members) => {
                let object = self.new_json_object()?;
                let Some(target) = self.members_of(expect_string(&object)) else {
                    return Ok(object);
                };
                for (key, member) in members {
                    let member = self.materialize(member)?;
                    self.map_put(&target, &key, member)?;
                }
                object
            }
        })
    }

    /// The text a `Reader` argument holds, or a `String` argument's.
    fn source_text(&self, value: &Value, reader: bool) -> Source {
        match value {
            Value::Ref(None) => Source::Null,
            Value::Ref(Some(text)) if !reader => Source::Text(text.clone()),
            // A reader the jar `new`ed (`new StringReader(..)`): an object.
            value if reader => crate::runtime::jar_object::object_key(value)
                // Fileio round 11b (B1): `Unknown` (the call is counted) for a retired,
                // closed or counted reader.
                .and_then(|marker| self.io_reader_text(marker))
                .cloned()
                .map_or(Source::Unknown, Source::Text),
            _ => Source::Unknown,
        }
    }

    /// `JsonParser.parseString`/`parseReader` and the deprecated instance
    /// `parse` overloads.
    pub(super) fn invoke_json_parser(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        let reader = match (r.name.as_str(), r.descriptor.as_str()) {
            ("<init>", "()V") => return Ok(Some(Value::Void)),
            ("parseString" | "parse", "(Ljava/lang/String;)Lcom/google/gson/JsonElement;") => false,
            ("parseReader" | "parse", "(Ljava/io/Reader;)Lcom/google/gson/JsonElement;") => true,
            _ => return self.count_tree_call(r, receiver, args).map(Some),
        };
        let source = self.source_text(args.first().unwrap_or(&Value::Ref(None)), reader);
        let Source::Text(text) = source else {
            // `new StringReader(null)` throws before the parse; an unknown
            // reader has no text to parse.
            return self.count_tree_call(r, receiver, args).map(Some);
        };
        match Parser::parse(&text) {
            Parsed::Empty => Ok(Some(null_instance())),
            Parsed::Value(tree) => self.materialize(tree).map(Some),
            // `JsonParser.parseReader` wraps the reader's exception.
            Parsed::TooDeep(message) => Err(self.json_syntax_exception(message)),
            Parsed::StrictSyntaxError | Parsed::Unsupported => {
                self.count_tree_call(r, receiver, args).map(Some)
            }
        }
    }

    /// `Gson.fromJson` into a tree class. `toJson` of a tree is answered by
    /// the writer through `gson_to_json` ([`Self::gson_tree_json`]); every
    /// other `Gson` call keeps its own model.
    pub(super) fn invoke_gson_fromjson_tree(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        if r.name != "fromJson" {
            return Ok(None);
        }
        let reader = match r.descriptor.as_str() {
            "(Ljava/lang/String;Ljava/lang/Class;)Ljava/lang/Object;"
            | "(Ljava/lang/String;Ljava/lang/reflect/Type;)Ljava/lang/Object;" => false,
            "(Ljava/io/Reader;Ljava/lang/Class;)Ljava/lang/Object;"
            | "(Ljava/io/Reader;Ljava/lang/reflect/Type;)Ljava/lang/Object;" => true,
            _ => return Ok(None),
        };
        let Some(class) = args
            .get(1)
            .and_then(crate::runtime::host_class::class_name)
            .map(str::to_owned)
        else {
            return Ok(None);
        };
        if !tree_class(&class) {
            return Ok(None);
        }
        let receiver_value = receiver.cloned().unwrap_or(Value::Ref(None));
        if self.gson_style_of(receiver).is_counted() {
            return self
                .count_tree_call(r, Some(&receiver_value), args)
                .map(Some);
        }
        let text = match self.source_text(args.first().unwrap_or(&Value::Ref(None)), reader) {
            Source::Text(text) => text,
            // `fromJson((String) null, ...)` is `null`.
            Source::Null if !reader => return Ok(Some(Value::Ref(None))),
            _ => {
                return self
                    .count_tree_call(r, Some(&receiver_value), args)
                    .map(Some);
            }
        };
        let tree = match Parser::parse(&text) {
            // An empty document is `null` (the reader's `EOFException` at
            // the first token).
            Parsed::Empty => return Ok(Some(Value::Ref(None))),
            Parsed::Value(tree) => tree,
            // The tree adapter reads the whole document before the requested
            // class is checked, so the reader's exception comes first;
            // `Gson.fromJson` wraps it.
            Parsed::TooDeep(message) => return Err(self.json_syntax_exception(message)),
            Parsed::StrictSyntaxError | Parsed::Unsupported => {
                return self
                    .count_tree_call(r, Some(&receiver_value), args)
                    .map(Some);
            }
        };
        // The type hierarchy adapter checks the requested class; its
        // `JsonSyntaxException` message carries the reader's path, which is
        // not reproduced, and a JSON `null` for a tree class is not modelled.
        let fits = match (&tree, class.as_str()) {
            (Tree::Null, _) => false,
            (_, JSON_ELEMENT) => true,
            (Tree::Object(_), JSON_OBJECT) | (Tree::Array(_), JSON_ARRAY) => true,
            (Tree::Str(_) | Tree::Num(_) | Tree::Bool(_), JSON_PRIMITIVE) => true,
            _ => false,
        };
        if !fits {
            return self
                .count_tree_call(r, Some(&receiver_value), args)
                .map(Some);
        }
        self.materialize(tree).map(Some)
    }
}

pub(crate) fn parse_text<H: Host>(
    runtime: &mut Runtime<'_, H>,
    text: &str,
) -> Result<Value, NativeError> {
    parse_text_with_options(runtime, text, false)
}

pub(crate) fn parse_text_with_special<H: Host>(
    runtime: &mut Runtime<'_, H>,
    text: &str,
) -> Result<Value, NativeError> {
    parse_text_with_options(runtime, text, true)
}

fn parse_text_with_options<H: Host>(
    runtime: &mut Runtime<'_, H>,
    text: &str,
    allow_special_floats: bool,
) -> Result<Value, NativeError> {
    let (parsed, _) =
        Parser::parse_noting_duplicates_with_special_floats(text, allow_special_floats);
    match parsed {
        Parsed::Empty => Ok(super::null_instance()),
        Parsed::Value(tree) => runtime.materialize(tree),
        Parsed::TooDeep(_) | Parsed::StrictSyntaxError | Parsed::Unsupported => {
            Err(NativeError::UnknownHostCall(MethodRef {
                owner: JSON_PARSER.into(),
                name: "parseString".into(),
                descriptor: "(Ljava/lang/String;)Lcom/google/gson/JsonElement;".into(),
            }))
        }
    }
}

impl<H: Host> Runtime<'_, H> {
    /// What `Gson.fromJson` and `JsonParser` throw for the reader's
    /// `MalformedJsonException` with `message`: `JsonSyntaxException(cause)`,
    /// whose message is the cause's `toString()`.
    pub(crate) fn json_syntax_exception(&mut self, message: String) -> NativeError {
        self.throw_caused(
            JSON_SYNTAX_EXCEPTION,
            NativeError::UncaughtException {
                class: MALFORMED_JSON_EXCEPTION.into(),
                message: Some(message),
                frame: None,
            },
        )
    }
}

/// Whether `r` is a `JsonParser` call.
pub(super) fn is_parser(r: &MethodRef) -> bool {
    r.owner == JSON_PARSER
}

/// If `text` matches RFC 8259 JSON number syntax (without bounding the
/// exponent to `i64`), returns its integer-digit slice (without any leading
/// `-`).
fn rfc8259_number_int_digits(text: &str) -> Option<&str> {
    let bytes = text.as_bytes();
    let mut pos = usize::from(bytes.first() == Some(&b'-'));
    let int_start = pos;
    match bytes.get(pos) {
        Some(b'0') => pos += 1,
        Some(b'1'..=b'9') => {
            while bytes.get(pos).is_some_and(u8::is_ascii_digit) {
                pos += 1;
            }
        }
        _ => return None,
    }
    let int_digits = &text[int_start..pos];
    if bytes.get(pos) == Some(&b'.') {
        pos += 1;
        let frac_start = pos;
        while bytes.get(pos).is_some_and(u8::is_ascii_digit) {
            pos += 1;
        }
        if pos == frac_start {
            return None;
        }
    }
    if matches!(bytes.get(pos), Some(b'e' | b'E')) {
        pos += 1;
        if matches!(bytes.get(pos), Some(b'-' | b'+')) {
            pos += 1;
        }
        let exp_start = pos;
        while bytes.get(pos).is_some_and(u8::is_ascii_digit) {
            pos += 1;
        }
        if pos == exp_start {
            return None;
        }
    }
    (pos == bytes.len()).then_some(int_digits)
}

/// Whether Gson 2.14.0's `JsonReader.peekNumber()` accepts an RFC 8259 number
/// token `text` (with integer digits `int_digits`) as a JSON number rather than
/// returning `PEEKED_NONE`.
///
/// Matches two Gson `JsonReader.peekNumber()` quirks beyond RFC 8259:
/// 1. `buffer` is 1024 chars and `if (i == buffer.length) return PEEKED_NONE`,
///    so any token of length >= 1024 is rejected.
/// 2. Integer digits accumulate into a negated `i64` (`value = value * 10 - d`)
///    and `if (value == 0) return PEEKED_NONE` before reading each subsequent
///    integer digit, so a 64-bit two's-complement wrap to zero (for example
///    `18446744073709551616` = `2^64` or `1` followed by 64 zeros) rejects the
///    token as soon as another integer digit follows (`184467440737095516160`,
///    `1` + 65 zeros).
fn gson_peek_number_accepts(text: &str, int_digits: &str) -> bool {
    if text.len() >= 1024 {
        return false;
    }
    let mut bytes = int_digits.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    let mut value = -((first - b'0') as i64);
    for b in bytes {
        if value == 0 {
            return false;
        }
        value = value.wrapping_mul(10).wrapping_sub((b - b'0') as i64);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_parser_gives_up_on_forms_it_does_not_reproduce() {
        for text in [
            "{a:1}",
            "{'a':1}",
            "[1,]",
            "[,1]",
            "{\"a\":1,}",
            "{\"a\"=1}",
            "[1;2]",
            "TRUE",
            "01",
            "1.",
            "NaN",
            // A byte order mark anywhere but first (gson-2.14.0: a
            // `JsonSyntaxException`).
            "{}\u{feff}",
            ")]}'\n{}",
            "{} {}",
            "/ {}",
            "/* open",
            "\"\\x\"",
            "\"\\ud800\"",
        ] {
            assert!(
                matches!(Parser::parse(text), Parsed::Unsupported),
                "{text:?} was answered"
            );
        }
        // `JsonReader`'s first fill skips one leading byte order mark
        // in both lenient and strict mode (gson-2.14.0 reads `\u{feff}{}` as `{}`).
        assert!(matches!(
            Parser::parse("\u{feff}{}"),
            Parsed::Value(Tree::Object(_))
        ));
        assert!(matches!(
            Parser::parse_strict("\u{feff}{}"),
            Parsed::Value(Tree::Object(_))
        ));
        assert!(matches!(
            Parser::parse_strict("{}\u{feff}"),
            Parsed::Unsupported
        ));
        // Gson 2.14 `JsonReader.peekNumber()` 1024-char buffer limit and 64-bit
        // zero-wrap quirks: lenient reads as unquoted string, strict rejects.
        let ones_1023 = "1".repeat(1023);
        let ones_1024 = "1".repeat(1024);
        assert!(matches!(
            Parser::parse(&ones_1023),
            Parsed::Value(Tree::Num(_))
        ));
        assert!(matches!(
            Parser::parse_strict(&ones_1023),
            Parsed::Value(Tree::Num(_))
        ));
        assert!(matches!(
            Parser::parse(&ones_1024),
            Parsed::Value(Tree::Str(ref s)) if s == &ones_1024
        ));
        assert!(matches!(
            Parser::parse_strict(&ones_1024),
            Parsed::StrictSyntaxError
        ));
        assert!(matches!(
            Parser::parse("18446744073709551616"),
            Parsed::Value(Tree::Num(_))
        ));
        assert!(matches!(
            Parser::parse("184467440737095516160"),
            Parsed::Value(Tree::Str(ref s)) if s == "184467440737095516160"
        ));
        assert!(matches!(
            Parser::parse_strict("184467440737095516160"),
            Parsed::StrictSyntaxError
        ));
        let pow64 = format!("1{}", "0".repeat(64));
        let pow65 = format!("1{}", "0".repeat(65));
        assert!(matches!(Parser::parse(&pow64), Parsed::Value(Tree::Num(_))));
        assert!(matches!(
            Parser::parse(&pow65),
            Parsed::Value(Tree::Str(ref s)) if s == &pow65
        ));
        assert!(matches!(
            Parser::parse_strict(&pow65),
            Parsed::StrictSyntaxError
        ));
        // gson-2.14.0 parses this to `JsonNull`.
        assert!(matches!(
            Parser::parse(" // only\n#also\n/* c */ "),
            Parsed::Empty
        ));
        // gson-2.14.0 parses 255 nested arrays and throws
        // `MalformedJsonException: Nesting limit 255 reached` at 256.
        let nested = format!("{}{}", "[".repeat(256), "]".repeat(256));
        let Parsed::TooDeep(message) = Parser::parse(&nested) else {
            panic!("256 levels are past the limit");
        };
        assert_eq!(
            message,
            format!(
                "Nesting limit 255 reached at line 1 column 257 path ${}",
                "[0]".repeat(255)
            )
        );
        // A document Gson rejects before the limit is still not reproduced.
        let early = format!("[1 2,{}]", "[".repeat(300));
        assert!(matches!(Parser::parse(&early), Parsed::Unsupported));
        let nested = format!("{}{}", "[".repeat(255), "]".repeat(255));
        assert!(matches!(Parser::parse(&nested), Parsed::Value(_)));
    }
}
