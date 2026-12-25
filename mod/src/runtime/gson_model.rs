//! `com.google.gson`'s builder, formatting style and JSON writer.
//!
//! A config bootstrap builds its `Gson` through the fluent builder:
//! `new GsonBuilder().setPrettyPrinting().registerTypeAdapter(..).create()`.
//! Every one of those calls returns the same builder in Gson, so the chain is
//! the object the constructor made; only `create()` makes the `Gson`. The
//! builder's options live beside its marker in the interpreter's field table
//! (the same place a `TypeToken` keeps its captured type), and `create()`
//! copies them onto the `Gson` marker.
//!
//! Options are never silently dropped. Each one either **changes the writer**,
//! exactly as Gson 2.14 does, or marks the `Gson` so every `toJson`/`fromJson`
//! is a counted unknown (the host answers its neutral value) instead of text
//! that ignores the option.
//!
//! Applied, from Gson's bytecode (`GsonBuilder`, `FieldNamingPolicy`,
//! `Excluder`, `JsonWriter`):
//! * `setPrettyPrinting`/`setFormattingStyle`: `FormattingStyle`'s newline,
//!   indent and space-after-separators shape the document.
//! * `disableHtmlEscaping`: the HTML-unsafe set (`<`, `>`, `&`, `=`, `'`) is
//!   escaped unless this was called.
//! * `serializeNulls`: jar-object fields with a null value are written.
//! * `setFieldNamingPolicy`: every `FieldNamingPolicy` constant's transform
//!   names the JSON keys, both when writing and when reading a jar object.
//! * `excludeFieldsWithModifiers`: `Excluder.withModifiers` **replaces** its
//!   default `STATIC|TRANSIENT` mask with the arguments' OR, so
//!   `excludeFieldsWithModifiers(0)` really does write static and transient
//!   fields — a Gson quirk the model reproduces (synthetic fields are always
//!   excluded, as `Excluder.excludeField` does). Static values come from the
//!   invocation's static-field table.
//! * `generateNonExecutableJson`: the `)]}'\n` prefix on the text.
//! * `serializeSpecialFloatingPointValues`: `NaN`/`Infinity`/`-Infinity`
//!   literals; without it Gson's `IllegalArgumentException` is raised.
//! * `setLongSerializationPolicy`: `STRING` writes a `long` as a quoted
//!   number, `DEFAULT` as a number.
//!
//! Recorded as counted, because applying them needs data this runtime does not
//! carry: `setFieldNamingStrategy` and the `registerType*Adapter` calls (their
//! `translateName`/`write` is arbitrary jar code over a `Field`/`JsonWriter`
//! this model does not build), `setExclusionStrategies` and the two `add*` forms
//! (the same, over `FieldAttributes`), `excludeFieldsWithoutExposeAnnotation`
//! (field annotations are not parsed), `enableComplexMapKeySerialization`
//! (non-primitive map keys), `setDateFormat` (a `Date` model), `setVersion`
//! (`@Since`/`@Until`), `setObjectToNumberStrategy`/`setNumberToNumberStrategy`
//! (number parsing) and `disableInnerClassSerialization` (Gson refuses an inner
//! class there; this writer would emit it).
//!
//! Accepted and modeled for reading: `setLenient`/`setStrictness` record the
//! reader's handling of non-finite numeric tokens. `disableJdkUnsafe` (nothing here instantiates
//! through `Unsafe`; `fromJson` already builds an object without running a
//! constructor) and `addReflectionAccessFilter` (filters Gson's reflection into
//! JDK classes, which this model never reflects into).
//!
//! A value the writer cannot reproduce faithfully (an opaque host marker) makes
//! the whole `toJson` a counted unknown, never invented text.

use super::*;

/// The synthetic field key a builder/Gson marker keeps its [`GsonStyle`]
/// under. It is not a jar field name, so no reflective read sees it.
pub(super) const STYLE_FIELD: &str = "#gsonStyle";
const NAMING_OWNER: &str = "com/google/gson/FieldNamingPolicy";
const LONG_POLICY_OWNER: &str = "com/google/gson/LongSerializationPolicy";
/// Gson's `Excluder()` default: `Modifier.STATIC | Modifier.TRANSIENT`.
const DEFAULT_FIELD_MODIFIERS: u16 = 0x0088;
/// `ACC_SYNTHETIC`, which `Excluder.excludeField` always excludes.
const SYNTHETIC: u16 = 0x1000;
/// The prefix `generateNonExecutableJson()` writes.
const NON_EXECUTABLE_PREFIX: &str = ")]}'\n";

/// `FieldNamingPolicy`'s seven constants and their `translateName` transform.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Naming {
    #[default]
    Identity,
    UpperCamelCase,
    UpperCamelCaseWithSpaces,
    UpperCaseWithUnderscores,
    LowerCaseWithUnderscores,
    LowerCaseWithDashes,
    LowerCaseWithDots,
}

impl Naming {
    fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "IDENTITY" => Self::Identity,
            "UPPER_CAMEL_CASE" => Self::UpperCamelCase,
            "UPPER_CAMEL_CASE_WITH_SPACES" => Self::UpperCamelCaseWithSpaces,
            "UPPER_CASE_WITH_UNDERSCORES" => Self::UpperCaseWithUnderscores,
            "LOWER_CASE_WITH_UNDERSCORES" => Self::LowerCaseWithUnderscores,
            "LOWER_CASE_WITH_DASHES" => Self::LowerCaseWithDashes,
            "LOWER_CASE_WITH_DOTS" => Self::LowerCaseWithDots,
            _ => return None,
        })
    }

    fn index(self) -> u8 {
        match self {
            Self::Identity => 0,
            Self::UpperCamelCase => 1,
            Self::UpperCamelCaseWithSpaces => 2,
            Self::UpperCaseWithUnderscores => 3,
            Self::LowerCaseWithUnderscores => 4,
            Self::LowerCaseWithDashes => 5,
            Self::LowerCaseWithDots => 6,
        }
    }

    fn from_index(index: u8) -> Self {
        match index {
            1 => Self::UpperCamelCase,
            2 => Self::UpperCamelCaseWithSpaces,
            3 => Self::UpperCaseWithUnderscores,
            4 => Self::LowerCaseWithUnderscores,
            5 => Self::LowerCaseWithDashes,
            6 => Self::LowerCaseWithDots,
            _ => Self::Identity,
        }
    }

    /// Gson's `translateName` for a field named `name`.
    fn transform(self, name: &str) -> String {
        match self {
            Self::Identity => name.to_owned(),
            Self::UpperCamelCase => upper_case_first_letter(name),
            Self::UpperCamelCaseWithSpaces => {
                upper_case_first_letter(&separate_camel_case(name, ' '))
            }
            Self::UpperCaseWithUnderscores => separate_camel_case(name, '_').to_uppercase(),
            Self::LowerCaseWithUnderscores => separate_camel_case(name, '_').to_lowercase(),
            Self::LowerCaseWithDashes => separate_camel_case(name, '-').to_lowercase(),
            Self::LowerCaseWithDots => separate_camel_case(name, '.').to_lowercase(),
        }
    }
}

/// `FieldNamingPolicy.separateCamelCase`: a separator before every uppercase
/// letter that is not the first character.
fn separate_camel_case(name: &str, separator: char) -> String {
    let mut out = String::with_capacity(name.len() + 4);
    for (index, ch) in name.chars().enumerate() {
        if index > 0 && ch.is_uppercase() {
            out.push(separator);
        }
        out.push(ch);
    }
    out
}

/// `FieldNamingPolicy.upperCaseFirstLetter`: uppercase the first letter, or
/// answer the name unchanged when that letter is already uppercase.
fn upper_case_first_letter(name: &str) -> String {
    for (index, ch) in name.char_indices() {
        if !ch.is_alphabetic() {
            continue;
        }
        if ch.is_uppercase() {
            return name.to_owned();
        }
        let mut out = String::with_capacity(name.len());
        out.push_str(&name[..index]);
        out.extend(ch.to_uppercase());
        out.push_str(&name[index + ch.len_utf8()..]);
        return out;
    }
    name.to_owned()
}

/// `FormattingStyle`: the newline, indent and space-after-separators of the
/// document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Formatting {
    newline: String,
    indent: String,
    space_after_separators: bool,
}

impl Default for Formatting {
    /// Gson's `DEFAULT_FORMATTING_STYLE` is `FormattingStyle.COMPACT`.
    fn default() -> Self {
        Self {
            newline: String::new(),
            indent: String::new(),
            space_after_separators: false,
        }
    }
}

impl Formatting {
    /// `FormattingStyle.PRETTY` from gson-2.14.0's `<clinit>`: a newline, a
    /// two-space indent, spaces after the separators.
    fn pretty() -> Self {
        Self {
            newline: "\n".into(),
            indent: "  ".into(),
            space_after_separators: true,
        }
    }

    /// This style as a new `FormattingStyle` object, or the class's
    /// constant `constant` (`host_gson.rs`).
    fn value(&self, constant: Option<&str>) -> Value {
        crate::runtime::host_gson::formatting_style(
            &crate::runtime::host_gson::Style {
                newline: self.newline.clone(),
                indent: self.indent.clone(),
                space_after_separators: self.space_after_separators,
            },
            constant,
        )
    }

    /// The style a `FormattingStyle` handle holds; `None` for any other value.
    fn of_value(value: &Value) -> Option<Self> {
        let style = crate::runtime::host_gson::style_of(value)?;
        Some(Self {
            newline: style.newline,
            indent: style.indent,
            space_after_separators: style.space_after_separators,
        })
    }
}

/// The document shape and writer options one `Gson` was created with.
#[derive(Clone)]
pub(super) struct GsonStyle {
    formatting: Formatting,
    /// Which `FormattingStyle` object the `Gson` holds (`host_gson::style_id`), the one
    /// `newJsonWriter` hands its writer; `None` for a `Gson` that was not built here.
    formatting_id: Option<String>,
    /// Set for one typed `toJson` declared as a raw collection interface, never recorded:
    /// the value written is then not adapted by its class's type arguments.
    raw_root: bool,
    html_safe: bool,
    serialize_nulls: bool,
    naming: Naming,
    /// `Excluder`'s field-modifier mask; `excludeFieldsWithModifiers` replaces
    /// it, exactly as `Excluder.withModifiers` does.
    field_modifiers: u16,
    non_executable: bool,
    special_floats: bool,
    long_strings: bool,
    /// Gson's reader strictness. `false` is the default/LENIENT setting;
    /// STRICT rejects non-finite numeric values while still accepting the
    /// regular JSON number grammar.
    strict: bool,
    /// The strictness the builder set (`setLenient`, `setStrictness`), kept apart from
    /// `strict` because `Gson.toJson(JsonElement, JsonWriter)` tells "never set" from every
    /// explicit value: unset keeps the writer's own, and a `LEGACY_STRICT` writer becomes
    /// `LENIENT`.
    set_strictness: SetStrictness,
    /// An option that changes the output is set but cannot be applied here, so
    /// the writer must not produce text.
    counted: bool,
}

impl Default for GsonStyle {
    fn default() -> Self {
        Self {
            formatting: Formatting::default(),
            formatting_id: Some("COMPACT".into()),
            raw_root: false,
            html_safe: true,
            serialize_nulls: false,
            naming: Naming::Identity,
            field_modifiers: DEFAULT_FIELD_MODIFIERS,
            non_executable: false,
            special_floats: false,
            long_strings: false,
            strict: false,
            set_strictness: SetStrictness::Unset,
            counted: false,
        }
    }
}

/// What the builder said about the strictness of the `Gson` it creates.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SetStrictness {
    /// `setLenient` and `setStrictness` were never called.
    Unset,
    Lenient,
    LegacyStrict,
    Strict,
    /// `setStrictness` was given a constant this model does not know.
    Unknown,
}

impl SetStrictness {
    fn index(self) -> u8 {
        match self {
            Self::Unset => 0,
            Self::Lenient => 1,
            Self::LegacyStrict => 2,
            Self::Strict => 3,
            Self::Unknown => 4,
        }
    }

    fn from_index(index: u8) -> Option<Self> {
        Some(match index {
            0 => Self::Unset,
            1 => Self::Lenient,
            2 => Self::LegacyStrict,
            3 => Self::Strict,
            4 => Self::Unknown,
            _ => return None,
        })
    }
}

impl GsonStyle {
    /// The key this option set is kept under (`host_gson.rs`): the
    /// runtime's own encoding, hex text and digits.
    fn key(&self) -> String {
        format!(
            "newline={};indent={};space={};id={};html={};nulls={};\
             naming={};mods={};nonexec={};special={};longs={};strict={};wstrict={};counted={}",
            hex(&self.formatting.newline),
            hex(&self.formatting.indent),
            u8::from(self.formatting.space_after_separators),
            self.formatting_id.as_deref().unwrap_or("?"),
            u8::from(self.html_safe),
            u8::from(self.serialize_nulls),
            self.naming.index(),
            self.field_modifiers,
            u8::from(self.non_executable),
            u8::from(self.special_floats),
            u8::from(self.long_strings),
            u8::from(self.strict),
            self.set_strictness.index(),
            u8::from(self.counted),
        )
    }

    fn from_key(rest: &str) -> Option<Self> {
        let mut style = Self::default();
        for entry in rest.split(';') {
            let (key, value) = entry.split_once('=')?;
            let flag = |value: &str| match value {
                "1" => Some(true),
                "0" => Some(false),
                _ => None,
            };
            match key {
                "newline" => style.formatting.newline = unhex(value)?,
                "indent" => style.formatting.indent = unhex(value)?,
                "space" => style.formatting.space_after_separators = flag(value)?,
                "id" => style.formatting_id = (value != "?").then(|| value.to_owned()),
                "html" => style.html_safe = flag(value)?,
                "nulls" => style.serialize_nulls = flag(value)?,
                "naming" => style.naming = Naming::from_index(value.parse().ok()?),
                "mods" => style.field_modifiers = value.parse().ok()?,
                "nonexec" => style.non_executable = flag(value)?,
                "special" => style.special_floats = flag(value)?,
                "longs" => style.long_strings = flag(value)?,
                "strict" => style.strict = flag(value)?,
                "wstrict" => style.set_strictness = SetStrictness::from_index(value.parse().ok()?)?,
                "counted" => style.counted = flag(value)?,
                _ => return None,
            }
        }
        Some(style)
    }

    /// The `FormattingStyle` object the `Gson` holds, when it is known.
    pub(crate) fn formatting_object(&self) -> Option<Value> {
        let id = self.formatting_id.as_deref()?;
        let style = crate::runtime::host_gson::Style {
            newline: self.formatting.newline.clone(),
            indent: self.formatting.indent.clone(),
            space_after_separators: self.formatting.space_after_separators,
        };
        Some(crate::runtime::host_gson::formatting_style_of_id(&style, id))
    }

    /// This write's declared type is a raw collection interface ([`Self::raw_root`]).
    pub(crate) fn declare_raw_root(&mut self) {
        self.raw_root = true;
    }

    /// The writer options `Gson.toJson` applies to a `JsonElement`
    /// (`gson_tree.rs`).
    pub(super) fn tree_style(&self) -> super::gson_tree::TreeStyle {
        super::gson_tree::TreeStyle {
            newline: self.formatting.newline.clone(),
            indent: self.formatting.indent.clone(),
            space_after_separators: self.formatting.space_after_separators,
            html_safe: self.html_safe,
            serialize_nulls: self.serialize_nulls,
            lenient: false,
        }
    }

    /// The strictness `Gson.toJson(JsonElement, JsonWriter)` leaves a writer with for the call,
    /// given the strictness the writer had: this `Gson`'s own when the builder set one, else
    /// the writer's, with `LEGACY_STRICT` turned into `LENIENT` for backward compatibility
    /// (`GsonStyle` rows `jsonWriterStrictness*` of `fixture_gson_tojson_element`). `None`
    /// when the builder was given a strictness this model does not know.
    pub(super) fn call_strictness(
        &self,
        writer: super::gson_writer::Strictness,
    ) -> Option<super::gson_writer::Strictness> {
        use super::gson_writer::Strictness;
        match self.set_strictness {
            SetStrictness::Unset => Some(match writer {
                Strictness::LegacyStrict => Strictness::Lenient,
                other => other,
            }),
            SetStrictness::Lenient => Some(Strictness::Lenient),
            SetStrictness::LegacyStrict => Some(Strictness::LegacyStrict),
            SetStrictness::Strict => Some(Strictness::Strict),
            SetStrictness::Unknown => None,
        }
    }

    /// The strictness `Gson.newJsonWriter(Writer)` gives the writer it opens: the builder's when it
    /// set one, else `LEGACY_STRICT` (rows `newWriter*` of `fixture_gson_tojson_element`).
    /// `None` when the builder was given a strictness this model does not know.
    pub(super) fn factory_strictness(&self) -> Option<super::gson_writer::Strictness> {
        use super::gson_writer::Strictness;
        match self.set_strictness {
            SetStrictness::Unset | SetStrictness::LegacyStrict => Some(Strictness::LegacyStrict),
            SetStrictness::Lenient => Some(Strictness::Lenient),
            SetStrictness::Strict => Some(Strictness::Strict),
            SetStrictness::Unknown => None,
        }
    }

    /// Whether a `toJson`/`fromJson` on this `Gson` must be a counted unknown.
    pub(crate) fn is_counted(&self) -> bool {
        self.counted
    }

    fn non_executable(&self) -> bool {
        self.non_executable
    }

    fn long_strings(&self) -> bool {
        self.long_strings
    }

    pub(crate) fn special_floats(&self) -> bool {
        self.special_floats
    }

    pub(super) fn allows_special_floats(&self) -> bool {
        !self.strict
    }

    fn serialize_nulls(&self) -> bool {
        self.serialize_nulls
    }

    /// The JSON key a jar field with this name gets.
    pub(super) fn field_name(&self, name: &str) -> String {
        self.naming.transform(name)
    }

    /// Whether `Excluder.excludeField` keeps a field with these access flags:
    /// a synthetic field is always excluded, and the modifier mask (which
    /// `excludeFieldsWithModifiers` replaces) excludes the rest.
    pub(super) fn includes_field(&self, access: u16) -> bool {
        access & SYNTHETIC == 0 && access & self.field_modifiers == 0
    }

    /// Gson's `JsonWriter.string` escaping: the JSON control characters, plus
    /// the HTML-unsafe set (`<`, `>`, `&`, `=`, `'`) while HTML escaping is on.
    fn escape(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        for ch in text.chars() {
            match ch {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                '\u{08}' => out.push_str("\\b"),
                '\u{0c}' => out.push_str("\\f"),
                '<' | '>' | '&' | '=' | '\'' if self.html_safe => {
                    out.push_str(&format!("\\u{:04x}", ch as u32));
                }
                ch if (ch as u32) < 0x20 => {
                    out.push_str(&format!("\\u{:04x}", ch as u32));
                }
                ch => out.push(ch),
            }
        }
        out
    }

    /// The whitespace before one element or member at `depth`, and `""` in
    /// compact style.
    fn line(&self, depth: usize) -> String {
        if self.formatting.newline.is_empty() {
            self.formatting.indent.repeat(depth)
        } else {
            format!(
                "{}{}",
                self.formatting.newline,
                self.formatting.indent.repeat(depth)
            )
        }
    }

    /// The text between a member's name and its value.
    fn colon(&self) -> &'static str {
        if self.formatting.space_after_separators {
            ": "
        } else {
            ":"
        }
    }
}

fn hex(text: &str) -> String {
    text.bytes().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(text: &str) -> Option<String> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    let mut bytes = Vec::with_capacity(text.len() / 2);
    for pair in text.as_bytes().chunks(2) {
        let pair = std::str::from_utf8(pair).ok()?;
        bytes.push(u8::from_str_radix(pair, 16).ok()?);
    }
    String::from_utf8(bytes).ok()
}

/// The Gson constants a builder takes as arguments: `FormattingStyle`'s two
/// styles, `FieldNamingPolicy`'s seven policies and
/// `LongSerializationPolicy`'s two modes.
pub(super) fn static_field(r: &MethodRef) -> Option<Value> {
    match r.owner.as_str() {
        "com/google/gson/FormattingStyle" => {
            let style = match r.name.as_str() {
                "COMPACT" => Formatting::default(),
                "PRETTY" => Formatting::pretty(),
                _ => return None,
            };
            Some(style.value(Some(&r.name)))
        }
        NAMING_OWNER => Naming::from_name(&r.name)
            .map(|_| Value::Ref(Some(format!("enum/{NAMING_OWNER}/{}", r.name)))),
        LONG_POLICY_OWNER => matches!(r.name.as_str(), "DEFAULT" | "STRING")
            .then(|| Value::Ref(Some(format!("enum/{LONG_POLICY_OWNER}/{}", r.name)))),
        _ => None,
    }
}

impl<H: Host> Runtime<'_, H> {
    /// Answer a `GsonBuilder`, `Gson` or `FormattingStyle` call, or `None`.
    pub(super) fn invoke_gson_builder(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        match r.owner.as_str() {
            "com/google/gson/FormattingStyle" => {
                let Some(style) = receiver.and_then(Formatting::of_value) else {
                    return Ok(None);
                };
                Ok(Some(match (r.name.as_str(), r.descriptor.as_str()) {
                    ("getNewline", "()Ljava/lang/String;") => {
                        Value::Ref(Some(style.newline.clone()))
                    }
                    ("getIndent", "()Ljava/lang/String;") => Value::Ref(Some(style.indent.clone())),
                    ("usesSpaceAfterSeparators", "()Z") => {
                        Value::Int(i32::from(style.space_after_separators))
                    }
                    ("withNewline", "(Ljava/lang/String;)Lcom/google/gson/FormattingStyle;") => {
                        // `FormattingStyle`'s constructor checks (gson 2.14.0).
                        let Some(newline) = args.first().and_then(expect_ref) else {
                            return Err(npe_with("newline == null"));
                        };
                        if !newline.chars().all(|c| matches!(c, '\r' | '\n')) {
                            return Err(illegal_argument(
                                "Only combinations of \\n and \\r are allowed in newline.",
                            ));
                        }
                        Formatting {
                            newline: newline.clone(),
                            ..style
                        }
                        .value(None)
                    }
                    ("withIndent", "(Ljava/lang/String;)Lcom/google/gson/FormattingStyle;") => {
                        let Some(indent) = args.first().and_then(expect_ref) else {
                            return Err(npe_with("indent == null"));
                        };
                        if !indent.chars().all(|c| matches!(c, ' ' | '\t')) {
                            return Err(illegal_argument(
                                "Only combinations of spaces and tabs are allowed in indent.",
                            ));
                        }
                        Formatting {
                            indent: indent.clone(),
                            ..style
                        }
                        .value(None)
                    }
                    ("withSpaceAfterSeparators", "(Z)Lcom/google/gson/FormattingStyle;") => {
                        let space = matches!(args.first(), Some(Value::Int(flag)) if *flag != 0);
                        Formatting {
                            space_after_separators: space,
                            ..style
                        }
                        .value(None)
                    }
                    _ => return Ok(None),
                }))
            }
            "com/google/gson/GsonBuilder" => {
                let receiver = receiver.and_then(expect_ref).cloned();
                self.invoke_gson_builder_call(r, receiver, args)
            }
            _ => Ok(None),
        }
    }

    fn invoke_gson_builder_call(
        &mut self,
        r: &MethodRef,
        receiver: Option<String>,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        let Some(marker) = receiver else {
            return Ok(None);
        };
        // Every fluent method answers the receiver, so the chain stays on the
        // builder the constructor made, exactly as Gson's `return this` does.
        let answer = || Ok(Some(crate::runtime::jar_object::stored_value(&marker)));
        match (r.name.as_str(), r.descriptor.as_str()) {
            ("<init>", "()V") => {
                self.set_gson_style(&marker, GsonStyle::default());
                Ok(Some(Value::Void))
            }
            ("create", "()Lcom/google/gson/Gson;") => {
                let style = self.gson_style(&marker);
                let object = self.new_object("com/google/gson/Gson");
                let created = expect_ref(&object).cloned().unwrap_or_default();
                self.set_gson_style(&created, style);
                Ok(Some(object))
            }
            // Gson's own null checks, so a bootstrap that passes null fails
            // where the real builder fails. Every option below records what it
            // changes; none is silently dropped.
            (
                "excludeFieldsWithModifiers"
                | "registerTypeAdapterFactory"
                | "registerTypeAdapter"
                | "registerTypeHierarchyAdapter"
                | "setExclusionStrategies"
                | "setFieldNamingStrategy"
                | "setLongSerializationPolicy"
                | "setFormattingStyle",
                _,
            ) => {
                if args.iter().any(|value| matches!(value, Value::Ref(None))) {
                    return Err(npe());
                }
                match r.name.as_str() {
                    "setFormattingStyle" => {
                        // Only a `FormattingStyle` the model made is a style.
                        let Some(formatting) = args.first().and_then(Formatting::of_value) else {
                            return Ok(None);
                        };
                        let mut style = self.gson_style(&marker);
                        style.formatting = formatting;
                        style.formatting_id = args.first().and_then(crate::runtime::host_gson::style_id);
                        self.set_gson_style(&marker, style);
                    }
                    "setLongSerializationPolicy" => {
                        let mut style = self.gson_style(&marker);
                        style.long_strings = args
                            .first()
                            .and_then(expect_ref)
                            .and_then(|policy| policy.rsplit_once('/').map(|(_, name)| name))
                            == Some("STRING");
                        self.set_gson_style(&marker, style);
                    }
                    "excludeFieldsWithModifiers" => {
                        let mut style = self.gson_style(&marker);
                        style.field_modifiers = self.field_modifier_mask(args)?;
                        self.set_gson_style(&marker, style);
                    }
                    // A registered adapter, naming strategy, exclusion
                    // strategy or hierarchy adapter is arbitrary jar code whose
                    // effect on the text this writer cannot reproduce.
                    _ => {
                        if r.name == "registerTypeAdapter" {
                            self.check_gson_type_adapter(args)?;
                        }
                        let mut style = self.gson_style(&marker);
                        style.counted = true;
                        self.set_gson_style(&marker, style);
                    }
                }
                answer()
            }
            ("setPrettyPrinting", "()Lcom/google/gson/GsonBuilder;") => {
                let mut style = self.gson_style(&marker);
                style.formatting = Formatting::pretty();
                style.formatting_id = Some("PRETTY".into());
                self.set_gson_style(&marker, style);
                answer()
            }
            ("disableHtmlEscaping", "()Lcom/google/gson/GsonBuilder;") => {
                let mut style = self.gson_style(&marker);
                style.html_safe = false;
                self.set_gson_style(&marker, style);
                answer()
            }
            ("serializeNulls", "()Lcom/google/gson/GsonBuilder;") => {
                let mut style = self.gson_style(&marker);
                style.serialize_nulls = true;
                self.set_gson_style(&marker, style);
                answer()
            }
            ("generateNonExecutableJson", "()Lcom/google/gson/GsonBuilder;") => {
                let mut style = self.gson_style(&marker);
                style.non_executable = true;
                self.set_gson_style(&marker, style);
                answer()
            }
            ("serializeSpecialFloatingPointValues", "()Lcom/google/gson/GsonBuilder;") => {
                let mut style = self.gson_style(&marker);
                style.special_floats = true;
                self.set_gson_style(&marker, style);
                answer()
            }
            (
                "setFieldNamingPolicy",
                "(Lcom/google/gson/FieldNamingPolicy;)Lcom/google/gson/GsonBuilder;",
            ) => {
                let mut style = self.gson_style(&marker);
                style.naming = args
                    .first()
                    .and_then(expect_ref)
                    .and_then(|policy| policy.rsplit_once('/').map(|(_, name)| name))
                    .and_then(Naming::from_name)
                    .unwrap_or_default();
                self.set_gson_style(&marker, style);
                answer()
            }
            // Output-changing options this model cannot apply: every
            // `toJson`/`fromJson` on the created `Gson` becomes a counted
            // unknown instead of text that ignores the option.
            (
                "excludeFieldsWithoutExposeAnnotation"
                | "enableComplexMapKeySerialization"
                | "setDateFormat"
                | "setVersion"
                | "setObjectToNumberStrategy"
                | "setNumberToNumberStrategy"
                | "disableInnerClassSerialization"
                | "addSerializationExclusionStrategy"
                | "addDeserializationExclusionStrategy"
                | "addReflectionAccessFilter",
                _,
            ) => {
                if r.name == "addReflectionAccessFilter"
                    && args.iter().any(|value| matches!(value, Value::Ref(None)))
                {
                    return Err(npe());
                }
                if matches!(
                    r.name.as_str(),
                    "addSerializationExclusionStrategy" | "addDeserializationExclusionStrategy"
                ) && args.iter().any(|value| matches!(value, Value::Ref(None)))
                {
                    return Err(npe());
                }
                // `addReflectionAccessFilter` filters Gson's reflection into
                // JDK classes, which this model never reflects into; it is
                // inert here, not counted.
                if r.name != "addReflectionAccessFilter" {
                    let mut style = self.gson_style(&marker);
                    style.counted = true;
                    self.set_gson_style(&marker, style);
                }
                answer()
            }
            ("setLenient", "()Lcom/google/gson/GsonBuilder;") => {
                let mut style = self.gson_style(&marker);
                style.strict = false;
                style.set_strictness = SetStrictness::Lenient;
                self.set_gson_style(&marker, style);
                answer()
            }
            // Nothing here instantiates through `Unsafe`.
            ("disableJdkUnsafe", _) => answer(),
            ("setStrictness", "(Lcom/google/gson/Strictness;)Lcom/google/gson/GsonBuilder;") => {
                if args.iter().any(|value| matches!(value, Value::Ref(None))) {
                    return Err(npe());
                }
                let mut style = self.gson_style(&marker);
                // Enum constants are represented by a stable marker containing
                // the declaring class and constant name. Unknown markers are
                // conservatively treated as STRICT; Gson's default remains
                // lenient until this method is called.
                style.strict = args
                    .first()
                    .and_then(expect_ref)
                    .and_then(|constant| {
                        self.enum_constants
                            .get(constant)
                            .map(|(name, _)| name == "STRICT")
                            .or_else(|| Some(!constant.contains("LENIENT")))
                    })
                    .unwrap_or(true);
                style.set_strictness =
                    match args.first().and_then(expect_ref).and_then(|constant| {
                        self.enum_constants
                            .get(constant)
                            .map(|(name, _)| name.as_str())
                            .or_else(|| constant.strip_prefix("enum/com/google/gson/Strictness/"))
                    }) {
                        Some("LENIENT") => SetStrictness::Lenient,
                        Some("LEGACY_STRICT") => SetStrictness::LegacyStrict,
                        Some("STRICT") => SetStrictness::Strict,
                        _ => SetStrictness::Unknown,
                    };
                self.set_gson_style(&marker, style);
                answer()
            }
            _ => Ok(None),
        }
    }

    /// Gson's `registerTypeAdapter` argument checks: a non-null adapter that
    /// implements one of the four supported interfaces, and no override of the
    /// built-in `Object` adapter. The interface test is exact for a jar class;
    /// a lambda marker is accepted because it does not record its functional
    /// interface, and a value the runtime holds as text is reported as
    /// `java.lang.String`, the class Gson would name.
    fn check_gson_type_adapter(&mut self, args: &[Value]) -> Result<(), NativeError> {
        if let Some(class) = args.first().and_then(expect_ref)
            && class == "java/lang/Object"
        {
            return Err(NativeError::UncaughtException {
                class: "java/lang/IllegalArgumentException".into(),
                message: Some("Cannot override built-in adapter for class java.lang.Object".into()),
                frame: None,
            });
        }
        let Some(adapter) = args.get(1).filter(|adapter| **adapter != Value::Ref(None)) else {
            return Err(npe());
        };
        if crate::runtime::callback_marker::callback_text(adapter).is_some() {
            return Ok(());
        }
        let Some(class) = crate::runtime::jar_object::object_class(adapter) else {
            return Err(not_a_supported_adapter("java/lang/String"));
        };
        if self.class(class).is_none() {
            return Err(not_a_supported_adapter(class));
        }
        let supported = [
            "com/google/gson/JsonSerializer",
            "com/google/gson/JsonDeserializer",
            "com/google/gson/InstanceCreator",
            "com/google/gson/TypeAdapter",
        ];
        if supported
            .iter()
            .any(|wanted| self.class_is_instance(class, wanted))
        {
            return Ok(());
        }
        Err(not_a_supported_adapter(class))
    }

    /// The OR of an `excludeFieldsWithModifiers(int...)` array. Gson's
    /// `Excluder.withModifiers` **replaces** its `STATIC|TRANSIENT` default
    /// with this mask, so a zero mask really does include both.
    fn field_modifier_mask(&self, args: &[Value]) -> Result<u16, NativeError> {
        let Some(array) = args.first() else {
            return Ok(DEFAULT_FIELD_MODIFIERS);
        };
        let mut mask = 0u16;
        for value in self.array(array)?.iter() {
            let Value::Int(bits) = value else {
                return Err(NativeError::Metadata(
                    "excludeFieldsWithModifiers needs an int array".into(),
                ));
            };
            mask |= *bits as u16;
        }
        Ok(mask)
    }

    fn gson_style(&self, marker: &str) -> GsonStyle {
        self.fields
            .get(&format!("{marker}|{STYLE_FIELD}"))
            .and_then(crate::runtime::host_gson::options_key)
            .and_then(GsonStyle::from_key)
            // No record: the default options, held in objects that are not known.
            .unwrap_or_else(|| GsonStyle {
                formatting_id: None,
                ..GsonStyle::default()
            })
    }

    /// The style a builder or `Gson` receiver carries, or Gson's default.
    pub(crate) fn gson_style_of(&self, receiver: Option<&Value>) -> GsonStyle {
        receiver.and_then(expect_ref).map_or_else(
            || GsonStyle {
                formatting_id: None,
                ..GsonStyle::default()
            },
            |marker| self.gson_style(marker),
        )
    }

    pub(super) fn set_gson_style(&mut self, marker: &str, style: GsonStyle) {
        self.fields.insert(
            format!("{marker}|{STYLE_FIELD}"),
            crate::runtime::host_gson::options(style.key()),
        );
    }

    /// Gson's `toJson` text for a modelled value, or `None` when the value has
    /// no honest JSON shape (an object the runtime does not own and cannot
    /// reflect over). The caller counts the call instead of writing fake text.
    pub(crate) fn gson_to_json(
        &mut self,
        value: &Value,
        style: &GsonStyle,
        depth: usize,
    ) -> Result<Option<String>, NativeError> {
        self.gson_to_json_mode(value, style, depth, false, &Held::object())
    }

    /// The tree adapter uses the same bounded reflection model as the writer,
    /// but its extra answers must not alter `Gson.toJson` itself.  In
    /// particular, Gson's writer keeps source-number spelling and does not
    /// know the native collection markers used by the interpreter.
    pub(crate) fn gson_to_json_tree(
        &mut self,
        value: &Value,
        style: &GsonStyle,
        depth: usize,
    ) -> Result<Option<String>, NativeError> {
        self.gson_to_json_mode(value, style, depth, true, &Held::object())
    }

    fn gson_to_json_mode(
        &mut self,
        value: &Value,
        style: &GsonStyle,
        depth: usize,
        tree_mode: bool,
        held: &Held,
    ) -> Result<Option<String>, NativeError> {
        // One level of a nested value (#250): Gson recurses through a cycle until a
        // `StackOverflowError`, and so does this writer.
        let _level = crate::runtime::host_recursion::enter()?;
        if self.has_any_uncertain_collection()
            && self
                .uncertain_reachable(value, &crate::runtime::jar_text::object_to_string())
                .is_some()
        {
            return Ok(None);
        }
        // A `JsonElement` is written by its own adapter (`gson_tree.rs`).
        if let Some(text) = self.gson_tree_json(value, &style.tree_style(), depth)? {
            return Ok(text);
        }
        // What Gson picks for a program object's own class, ahead of its fields. A raw
        // collection root is written by the declared type's adapter instead.
        if !(depth == 0 && style.raw_root) {
            match self.gson_class_adapter(value) {
                ClassAdapter::Reflective => {}
                ClassAdapter::Null => return Ok(Some("null".into())),
                ClassAdapter::Unmodelled => return Ok(None),
            }
        }
        let text = match value {
            Value::Ref(None) | Value::Void => Some("null".to_owned()),
            // Arrays are reflected as JSON arrays, preserving primitive and
            // reference elements exactly as Gson's TypeAdapterRuntimeTypeWrapper.
            Value::Host(handle) if tree_mode && handle.kind() == crate::runtime::HostKind::Array => {
                // `array` borrows the runtime (a `Cow` over the backing since #338),
                // so own the elements before the writer takes `&mut self`.
                let values = self.array(value)?.into_owned();
                let component = held.component_of(value);
                self.gson_array_text(&values, style, depth, tree_mode, &component)?
            }
            // A host model's object (`Optional`): Gson reflects its private
            // fields, which JDK 25's module system refuses; not answered.
            Value::Host(handle) if !crate::runtime::jar_object::is_object_handle(handle) => None,
            // A `String` spelling an object's key is a JSON string.
            Value::Ref(Some(text)) if crate::runtime::jar_object::spells_key(value) => {
                Some(format!("\"{}\"", style.escape(text)))
            }
            // A boxed number or boolean is a JSON number or literal; a
            // `Character` is a one-character string.
            Value::Boxed(boxed @ Boxed::Character(_)) => {
                Some(format!("\"{}\"", style.escape(&boxed.text())))
            }
            // A `Float` box (a `float` field too): `Gson`'s float adapter
            // checks the value widened to a `double` before writing it.
            Value::Boxed(Boxed::Float(bits)) if !f32::from_bits(*bits).is_finite() => {
                Some(non_finite_text(f64::from(f32::from_bits(*bits)), style)?)
            }
            Value::Boxed(boxed) => Some(boxed.text()),
            Value::Int(value) => Some(value.to_string()),
            Value::Long(value) => Some(if style.long_strings() {
                format!("\"{value}\"")
            } else {
                value.to_string()
            }),
            Value::Float(value) => {
                if value.is_finite() {
                    Some(if tree_mode {
                        format_java_float(*value)
                    } else {
                        crate::runtime::jdk_float_text::double_to_string(*value)
                    })
                } else {
                    Some(non_finite_text(*value, style)?)
                }
            }
            // A marker, or an object by its key (`jar_object.rs`).
            Value::Ref(Some(_)) | Value::Host(_) => {
                let marker = expect_ref(value).map_or("", String::as_str);
                // One EnumTypeAdapter name path serves values and map keys.
                if let Some(name) = self.gson_enum_text(value) {
                    Some(format!("\"{}\"", style.escape(&name)))
                } else if gson_marker_kind(self.host, value, tree_mode).is_some() {
                    let Some(kind) = self.gson_collection_kind(value, tree_mode) else {
                        return Ok(None);
                    };
                    let values = runtime_collection_values(self.host, value)?;
                    // A raw collection root's elements are `Object`s.
                    let element = if values.is_empty() || (depth == 0 && style.raw_root) {
                        Some(Held::object())
                    } else {
                        self.gson_element_held(held, value)
                    };
                    match element {
                        None => None,
                        Some(element) if kind == "map" => {
                            self.gson_object_text(&values, style, depth, tree_mode, &element)?
                        }
                        Some(element) => {
                            self.gson_array_text(&values, style, depth, tree_mode, &element)?
                        }
                    }
                } else if let Some(class) = crate::runtime::jar_object::object_class(value)
                    && self.class(class).is_some()
                {
                    self.gson_fields_text(class, marker, style, depth, tree_mode, held)?
                } else if is_runtime_object(value) {
                    // The marker names an object, not its text: Java writes something else.
                    None
                } else {
                    // A plain `String` value (and a marker the runtime only
                    // models as text) is a JSON string.
                    Some(format!("\"{}\"", style.escape(marker)))
                }
            }
        };
        Ok(text)
    }

    /// Whether `Gson` writes `value`, a `class` declared as `declared`, as it writes it alone:
    /// under a program class or interface it is a subtype of, the declared adapter is
    /// reflective (or a collection's, as the value's own is), so the runtime class's is taken.
    fn gson_takes_runtime_adapter(&self, value: &Value, class: &str, declared: &str) -> bool {
        // A JDK declared type can have an adapter of its own (`Number`).
        let (Some(file), Some(wanted)) = (self.class(class), self.class(declared)) else {
            return false;
        };
        // `@JsonAdapter` is not modelled.
        if self.gson_class_json_adapter(file).is_some()
            || host_ref::ClassHierarchy::is_instance(self, class, declared) != Some(true)
        {
            return false;
        }
        // A runtime class Gson excludes is written `null` whatever is declared. A declared
        // one keeps its `null`-writing adapter over the runtime class's reflective one.
        match (
            self.gson_excluded(class, file),
            self.gson_excluded(declared, wanted),
        ) {
            (Some(true), _) => return true,
            (Some(false), Some(false)) => {}
            _ => return false,
        }
        if self.gson_class_json_adapter(wanted).is_some() {
            return false;
        }
        // The reflective adapter reads JDK superclass fields too (a `Thread`'s throw); these
        // have none, and a collection or map is not written by its fields.
        plain_superclass(self.gson_jdk_superclass(file))
            || gson_marker_kind(self.host, value, false).is_some()
    }

    /// The first superclass of `file`'s class that the jar does not hold.
    fn gson_jdk_superclass<'a>(&'a self, file: &'a ClassFile) -> &'a str {
        let mut top = file;
        for _ in 0..MAX_SUPERCLASS_WALK {
            let Some(next) = self.class(&top.super_name) else {
                break;
            };
            top = next;
        }
        &top.super_name
    }

    /// Binds the type variables of `class<args>`'s superclasses, up to `target`'s own
    /// (the first of the pair) or, with no `target`, up to the arguments given to the JDK
    /// superclass or, under `Object`, the JDK interface where the program's classes end (the
    /// second). `None` when a signature cannot be read.
    fn gson_type_walk(
        &self,
        class: &str,
        args: &[GenericType],
        target: Option<&str>,
    ) -> Option<(Bindings, Vec<GenericType>)> {
        let parameters = |file: &ClassFile| {
            file.class_signature()
                .map(|signature| type_parameter_names(&signature))
                .unwrap_or_default()
        };
        let mut current = class.to_owned();
        // `current`'s type variables, as `args` or the subclass below it bound them.
        let mut bound: Bindings = parameters(self.class(class)?)
            .into_iter()
            .zip(args.iter().cloned())
            .collect();
        for _ in 0..MAX_SUPERCLASS_WALK {
            if target == Some(current.as_str()) {
                return Some((bound, Vec::new()));
            }
            let file = self.class(&current)?;
            let passed = match file.class_signature() {
                None => Vec::new(),
                Some(signature) => {
                    let scope = crate::runtime::reflect_generic::class_scope(&current, Some(file));
                    match crate::runtime::reflect_generic::parse_class_signature(&signature, scope)?.0 {
                        GenericType::Parameterized { args, .. } => args,
                        _ => Vec::new(),
                    }
                }
            };
            let passed: Vec<GenericType> = passed
                .iter()
                .map(|argument| bind_variables(argument, &current, &bound))
                .collect();
            let parent = file.super_name.clone();
            let Some(parent_file) = self.class(&parent) else {
                if parent != "java/lang/Object" {
                    return Some((Vec::new(), passed));
                }
                return Some((Vec::new(), self.gson_interface_arguments(&current, &bound)?));
            };
            bound = parameters(parent_file).into_iter().zip(passed).collect();
            current = parent;
        }
        None
    }

    /// The arguments the program type `class`, whose superclass is `Object`, gives the JDK
    /// collection or map interface it extends; none when it extends none. `None` when only a
    /// further program interface could say.
    fn gson_interface_arguments(&self, class: &str, bound: &Bindings) -> Option<Vec<GenericType>> {
        let file = self.class(class)?;
        if let Some(signature) = file.class_signature() {
            let scope = crate::runtime::reflect_generic::class_scope(class, Some(file));
            for interface in crate::runtime::reflect_generic::parse_class_signature(&signature, scope)?.1 {
                if let GenericType::Parameterized { raw, args, .. } = interface
                    && raw.starts_with("java/util/")
                {
                    return Some(
                        args.iter()
                            .map(|argument| bind_variables(argument, class, bound))
                            .collect(),
                    );
                }
            }
        }
        let program_collection = file.interface_names().iter().any(|interface| {
            self.class(interface).is_some()
                && (self.held_classes_implement(interface, "java/util/Collection") != Some(false)
                    || self.held_classes_implement(interface, "java/util/Map") != Some(false))
        });
        (!program_collection).then(Vec::new)
    }

    /// The element (for a map, value) type argument the program class `class<args>` gives the
    /// JDK collection it extends; `Object` when it gives none, `None` when it cannot be read.
    fn gson_element_argument(&self, class: &str, args: &[GenericType]) -> Option<GenericType> {
        let (_, passed) = self.gson_type_walk(class, args, None)?;
        Some(passed.last().cloned().unwrap_or_else(object_type))
    }

    /// The type a collection or map `value` held as `held` writes its elements (a map's
    /// values) under: that of the adapter Gson takes, the value's own class's or `held`'s.
    fn gson_element_held(&self, held: &Held, value: &Value) -> Option<Held> {
        let class = crate::runtime::jar_object::object_class(value).filter(|c| self.class(c).is_some());
        let (raw, args) = held.raw().unwrap_or(("java/lang/Object", &[]));
        let walked = match class {
            Some(class) if held.takes_runtime_class() && class != raw => {
                Some(self.gson_element_argument(class, &[])?)
            }
            _ if self.class(raw).is_some() => Some(self.gson_element_argument(raw, args)?),
            _ => None,
        };
        Some(match walked {
            Some(ty) => Held {
                element: true,
                ..Held::of(ty)
            },
            None => Held::of(args.last().cloned().unwrap_or_else(object_type)),
        })
    }

    /// Whether Gson's `Excluder` gives `class` its `null`-writing adapter: an anonymous or
    /// local class that is neither static (a local record, enum or interface is), an enum,
    /// a collection nor a map. `None` when the last two cannot be told.
    fn gson_excluded(&self, class: &str, file: &ClassFile) -> Option<bool> {
        if !file.is_local_or_anonymous()
            || file
                .nested_access_flags()
                .is_some_and(|flags| flags & 0x0008 != 0)
            || self.gson_enum_declaring_class(class).is_some()
        {
            return Some(false);
        }
        let is = |wanted| self.held_classes_implement(class, wanted);
        match (is("java/util/Collection"), is("java/util/Map")) {
            (Some(true), _) | (_, Some(true)) => Some(false),
            (Some(false), Some(false)) => Some(true),
            _ => None,
        }
    }

    /// The adapter Gson takes for a program object by its own class.
    fn gson_class_adapter(&self, value: &Value) -> ClassAdapter {
        let class = crate::runtime::jar_object::object_class(value).or_else(|| {
            expect_ref(value)?
                .strip_prefix("enum/")?
                .rsplit_once('/')
                .map(|(class, _)| class)
        });
        let Some((class, file)) = class.and_then(|class| Some((class, self.class(class)?))) else {
            return ClassAdapter::Reflective;
        };
        // The collection and map factories come before the `@JsonAdapter` one.
        if gson_marker_kind(self.host, value, false).is_some() {
            return ClassAdapter::Reflective;
        }
        match self.gson_excluded(class, file) {
            Some(true) => ClassAdapter::Null,
            Some(false) if self.gson_class_json_adapter(file).is_none() => ClassAdapter::Reflective,
            _ => ClassAdapter::Unmodelled,
        }
    }

    /// The `@JsonAdapter` among `annotations` that has a say in writing. One naming a class
    /// that is only a `JsonDeserializer` writes, `null` included, as if it were not there.
    fn gson_write_adapter<'a>(&self, annotations: &'a [Annotation]) -> Option<&'a Annotation> {
        annotations.iter().find(|annotation| {
            annotation.descriptor == JSON_ADAPTER && !self.gson_only_reads(annotation)
        })
    }

    fn gson_class_json_adapter<'a>(&self, file: &'a ClassFile) -> Option<&'a Annotation> {
        self.gson_write_adapter(&file.annotations)
    }

    fn gson_only_reads(&self, annotation: &Annotation) -> bool {
        let Some(crate::runtime::AnnotationValue::String(descriptor)) = annotation.values.get("value")
        else {
            return false;
        };
        // Only the plain case: an `Object` subclass whose one interface is `JsonDeserializer`.
        descriptor
            .strip_prefix('L')
            .and_then(|name| name.strip_suffix(';'))
            .and_then(|name| self.class(name))
            .is_some_and(|adapter| {
                adapter.super_name == "java/lang/Object"
                    && adapter.interface_names() == ["com/google/gson/JsonDeserializer"]
            })
    }

    /// Whether a `null` declared as `name` is written `null`: only a `@JsonAdapter` with
    /// `nullSafe = false` sees it. A program type the jar does not hold is not known.
    fn gson_null_stays_null(&self, name: &str) -> bool {
        if name.starts_with('[')
            || ["java/", "javax/", "com/google/gson/"]
                .iter()
                .any(|prefix| name.starts_with(prefix))
        {
            return true;
        }
        self.class(name)
            .is_some_and(|file| !self.gson_adapter_sees_null(name, file))
    }

    fn gson_adapter_sees_null(&self, name: &str, file: &ClassFile) -> bool {
        self.gson_class_json_adapter(file)
            .is_some_and(|annotation| !null_safe(annotation))
            && host_ref::ClassHierarchy::is_instance(self, name, "java/util/Collection")
                != Some(true)
            && host_ref::ClassHierarchy::is_instance(self, name, "java/util/Map") != Some(true)
    }

    /// Whether Gson writes `value`, held under `held`, as its own class writes it there.
    /// Gson asks the held type's adapter for a `null`. For a value it takes the adapter of
    /// the value's class only under a class or a type variable, and then keeps the held one
    /// over a reflective runtime one when it is `Excluder`'s, a `@JsonAdapter`'s or a JDK
    /// class's own; under a parameterised type or a wildcard it keeps the held one.
    fn gson_held_writes_as_runtime(&self, held: &Held, value: &Value, tree_mode: bool) -> bool {
        let Some((raw, _)) = held.raw() else {
            return true;
        };
        if matches!(value, Value::Ref(None)) {
            return if held.element {
                self.gson_null_stays_null(raw)
            } else {
                self.class(raw)
                    .is_none_or(|file| !self.gson_adapter_sees_null(raw, file))
            };
        }
        if raw == "java/lang/Object"
            || raw.starts_with('[')
            || crate::runtime::gson_tree::is_json_element(value)
        {
            return true;
        }
        // An element of a program collection declared as a program class.
        if held.element && matches!(held.ty, GenericType::Class(_)) && self.class(raw).is_some() {
            // Gson's own adapters (boxes, `String`, enums) win over the declared one.
            if !matches!(value, Value::Host(_)) || self.gson_enum_text(value).is_some() {
                return true;
            }
            return crate::runtime::jar_object::object_class(value)
                .is_some_and(|class| self.gson_takes_runtime_adapter(value, class, raw));
        }
        let class = crate::runtime::jar_object::object_class(value);
        let program = class.and_then(|class| Some((class, self.class(class)?)));
        let collection = gson_marker_kind(self.host, value, tree_mode).is_some();
        if !held.takes_runtime_class() {
            if collection {
                // A collection adapter writes what it iterates; its elements are asked in turn.
                return raw.starts_with("java/util/")
                    || raw.starts_with("com/google/common/collect/")
                    || raw.starts_with("it/unimi/dsi/fastutil/")
                    || self.held_classes_implement(raw, "java/util/Collection") == Some(true)
                    || self.held_classes_implement(raw, "java/util/Map") == Some(true);
            }
            if class == Some(raw)
                || self.gson_value_is_of(value, raw)
                || class
                    .and_then(|class| self.gson_enum_declaring_class(class))
                    .as_deref()
                    == Some(raw)
            {
                return true;
            }
            // Another program class: the held type's reflective adapter writes only the held
            // class's fields, and nothing for an interface.
            let Some((class, file)) = program else {
                return false;
            };
            let held_is_reflective = match self.class(raw) {
                Some(wanted) => {
                    self.gson_excluded(raw, wanted) == Some(false)
                        && self.gson_class_json_adapter(wanted).is_none()
                }
                None => self.gson_jdk_superclass(file) == "java/lang/Object",
            };
            return held_is_reflective
                && matches!(self.gson_class_adapter(value), ClassAdapter::Reflective)
                && self.gson_serialized_fields(class) == self.gson_serialized_fields(raw);
        }
        // An adapter that is not reflective (a collection's, an enum's, `Excluder`'s) wins
        // over the held type's, and a `@JsonAdapter` of the value's class is counted anyway.
        let Some((class, file)) = program else {
            return true;
        };
        if collection
            || class == raw
            || self.gson_enum_declaring_class(class).is_some()
            || !matches!(self.gson_class_adapter(value), ClassAdapter::Reflective)
        {
            return true;
        }
        if raw == "java/lang/Number" || OWN_ADAPTER_CLASSES.contains(&raw) {
            return false;
        }
        match self.class(raw) {
            Some(wanted) => {
                self.gson_excluded(raw, wanted) == Some(false)
                    && self.gson_class_json_adapter(wanted).is_none()
            }
            // A JDK interface is reflective. A program collection's element is also asked
            // for a superclass the reflective adapter cannot read (a `Thread`'s).
            None => !held.element || plain_superclass(self.gson_jdk_superclass(file)),
        }
    }

    /// Whether `value`, which is no program object, is exactly of the class `raw`.
    fn gson_value_is_of(&self, value: &Value, raw: &str) -> bool {
        match value {
            Value::Boxed(boxed) => {
                boxed.class() == raw
                    || (raw == "java/lang/Number"
                        && !matches!(boxed, Boxed::Boolean(_) | Boxed::Character(_)))
            }
            Value::Long(_) => matches!(raw, "java/lang/Long" | "java/lang/Number"),
            Value::Float(_) => matches!(raw, "java/lang/Double" | "java/lang/Number"),
            Value::Ref(Some(_)) if crate::runtime::jar_object::spells_key(value) => {
                raw == "java/lang/String"
            }
            Value::Ref(Some(marker)) => match marker.strip_prefix("enum/") {
                Some(constant) => constant
                    .rsplit_once('/')
                    .is_some_and(|(class, _)| class == raw),
                None => raw == "java/lang/String" && !is_runtime_object(value),
            },
            _ => false,
        }
    }

    /// The fields of `class` the reflective adapter can write, by name.
    fn gson_serialized_fields(&self, class: &str) -> Vec<(String, String)> {
        self.gson_fields(class)
            .into_iter()
            // `static` and `transient` fields are excluded.
            .filter(|(_, _, _, access)| access & (0x0008 | 0x0080) == 0)
            .map(|(declaring, name, _, _)| (declaring, name))
            .collect()
    }

    fn gson_array_text(
        &mut self,
        values: &[Value],
        style: &GsonStyle,
        depth: usize,
        tree_mode: bool,
        element: &Held,
    ) -> Result<Option<String>, NativeError> {
        if values.is_empty() {
            return Ok(Some("[]".into()));
        }
        let mut out = String::from("[");
        for (index, value) in values.iter().enumerate() {
            if index > 0 {
                out.push(',');
                if style.formatting.space_after_separators && style.formatting.newline.is_empty() {
                    out.push(' ');
                }
            }
            out.push_str(&style.line(depth + 1));
            if !self.gson_held_writes_as_runtime(element, value, tree_mode) {
                return Ok(None);
            }
            let Some(text) = self.gson_to_json_mode(value, style, depth + 1, tree_mode, element)?
            else {
                return Ok(None);
            };
            out.push_str(&text);
        }
        out.push_str(&style.line(depth));
        out.push(']');
        Ok(Some(out))
    }

    fn gson_object_text(
        &mut self,
        values: &[Value],
        style: &GsonStyle,
        depth: usize,
        tree_mode: bool,
        element: &Held,
    ) -> Result<Option<String>, NativeError> {
        if !values.len().is_multiple_of(2) {
            return Err(NativeError::Metadata(
                "native map marker has an odd value count".into(),
            ));
        }
        if values.is_empty() {
            return Ok(Some("{}".into()));
        }
        let mut out = String::from("{");
        let mut first = true;
        for pair in values.chunks(2) {
            let (key, value) = (pair[0].clone(), pair[1].clone());
            // Gson's map adapter writes the name, then `JsonWriter.nullValue()` (and the tree
            // writer's `put`) drops that deferred name unless `serializeNulls`: the entry is gone.
            // The value type's adapter is asked first, for a `null` too.
            if !self.gson_held_writes_as_runtime(element, &value, tree_mode) {
                return Ok(None);
            }
            let Some(key_text) = self.gson_map_key_text(&key)? else {
                return Ok(None);
            };
            if !style.serialize_nulls() && self.gson_writes_null(&value) {
                continue;
            }
            if !first {
                out.push(',');
                if style.formatting.space_after_separators && style.formatting.newline.is_empty() {
                    out.push(' ');
                }
            }
            first = false;
            out.push_str(&style.line(depth + 1));
            out.push('"');
            out.push_str(&style.escape(&key_text));
            out.push('"');
            out.push_str(style.colon());
            let Some(text) =
                self.gson_to_json_mode(&value, style, depth + 1, tree_mode, element)?
            else {
                return Ok(None);
            };
            out.push_str(&text);
        }
        // Every entry dropped: `endObject` on an object with no name written is `{}`, with no
        // line break even when pretty printing.
        if first {
            return Ok(Some("{}".into()));
        }
        out.push_str(&style.line(depth));
        out.push('}');
        Ok(Some(out))
    }

    /// A jar object as Gson reflects it: its fields in declaration order, the
    /// `Excluder` modifier mask (which `excludeFieldsWithModifiers` replaces)
    /// and the naming policy, with `null` fields omitted unless
    /// `serializeNulls()` was set.
    fn gson_fields_text(
        &mut self,
        class: &str,
        marker: &str,
        style: &GsonStyle,
        depth: usize,
        tree_mode: bool,
        held: &Held,
    ) -> Result<Option<String>, NativeError> {
        if tree_mode && self.class(class).is_some_and(ClassFile::is_record) {
            return Ok(None);
        }
        // Gson resolves a field's type variables against the type it took the adapter for:
        // the held parameterised one, or else the value's own class.
        let (context, args) = match held.raw() {
            Some((raw, args))
                if !args.is_empty()
                    && self.class(raw).is_some()
                    && (raw == class || !held.takes_runtime_class()) =>
            {
                (raw, args)
            }
            _ => (class, [].as_slice()),
        };
        let mut members: Vec<(String, Value, Held)> = Vec::new();
        for (declaring, name, descriptor, access) in self.gson_fields(class) {
            if !style.includes_field(access) {
                continue;
            }
            let field = MethodRef {
                owner: declaring.clone(),
                name: name.clone(),
                descriptor: descriptor.clone(),
            };
            let value = if access & 0x0008 != 0 {
                self.stored_static(&field)?
            } else {
                self.fields
                    .get(&format!("{marker}|{declaring}#{name}{descriptor}"))
                    .cloned()
            }
            .unwrap_or_else(|| Value::default_for(&descriptor));
            // The field's own `@JsonAdapter` writes it; only a `nullSafe` one leaves a
            // `null` to `JsonWriter.nullValue`.
            let annotations = self
                .class(&declaring)
                .map(|file| file.field_annotations(&name, &descriptor))
                .unwrap_or_default();
            let mut declared = self.gson_field_type(&declaring, &name, &descriptor);
            if has_variables(&declared) {
                let bound = self
                    .gson_type_walk(context, args, Some(&declaring))
                    .map(|(bound, _)| bound)
                    .unwrap_or_default();
                declared = bind_variables(&declared, &declaring, &bound);
            }
            let declared = Held::of(declared);
            match self.gson_write_adapter(&annotations) {
                Some(annotation)
                    if !matches!(value, Value::Ref(None)) || !null_safe(annotation) =>
                {
                    return Ok(None);
                }
                Some(_) => {}
                None => {
                    if !self.gson_held_writes_as_runtime(&declared, &value, tree_mode) {
                        return Ok(None);
                    }
                }
            }
            if !style.serialize_nulls() && self.gson_writes_null(&value) {
                continue;
            }
            let name = if tree_mode {
                self.gson_field_name(&declaring, &name, &descriptor, style)
            } else {
                style.field_name(&name)
            };
            members.push((name, primitive_box(&descriptor, value), declared));
        }
        if members.is_empty() {
            return Ok(Some("{}".into()));
        }
        let mut out = String::from("{");
        for (index, (name, value, declared)) in members.iter().enumerate() {
            if index > 0 {
                out.push(',');
                if style.formatting.space_after_separators && style.formatting.newline.is_empty() {
                    out.push(' ');
                }
            }
            out.push_str(&style.line(depth + 1));
            out.push('"');
            out.push_str(&style.escape(name));
            out.push('"');
            out.push_str(style.colon());
            let Some(text) =
                self.gson_to_json_mode(value, style, depth + 1, tree_mode, declared)?
            else {
                return Ok(None);
            };
            out.push_str(&text);
        }
        out.push_str(&style.line(depth));
        out.push('}');
        Ok(Some(out))
    }

    /// Whether Gson writes `value` with `nullValue`, which drops a member's name unless
    /// nulls are serialized.
    fn gson_writes_null(&self, value: &Value) -> bool {
        matches!(value, Value::Ref(None))
            || matches!(self.gson_class_adapter(value), ClassAdapter::Null)
    }

    fn gson_enum_name(&self, class: &str, name: &str) -> Option<String> {
        let file = self.class(class)?;
        let field = file
            .fields
            .iter()
            .find(|field| field.name == name && field.descriptor == format!("L{class};"))?;
        file.field_annotations(&field.name, &field.descriptor)
            .into_iter()
            .find(|annotation| {
                annotation.descriptor == "Lcom/google/gson/annotations/SerializedName;"
            })
            .and_then(|annotation| match annotation.values.get("value") {
                Some(crate::runtime::AnnotationValue::String(value)) => Some(value.clone()),
                _ => None,
            })
    }

    /// The enum class whose constant field carries Gson's @SerializedName.
    ///
    /// A constant-specific enum body is an anonymous subclass (for example
    /// Probe$Split$1), but EnumTypeAdapter uses the declaring enum class
    /// (Probe$Split) when it reads the constant field annotation.
    fn gson_enum_declaring_class(&self, class: &str) -> Option<String> {
        let mut current = class.to_owned();
        for _ in 0..MAX_SUPERCLASS_WALK {
            let file = self.class(&current)?;
            if file.super_name == "java/lang/Enum" {
                return Some(current);
            }
            if file.super_name.is_empty() || file.super_name == current {
                return None;
            }
            current = file.super_name.clone();
        }
        None
    }

    fn gson_enum_text(&self, value: &Value) -> Option<String> {
        let marker = expect_ref(value)?;
        let (name, class) = if let Some((name, _)) = self.enum_constants.get(marker) {
            let class = crate::runtime::jar_object::object_class(value)
                .and_then(|class| self.gson_enum_declaring_class(class));
            (name.clone(), class)
        } else {
            let rest = marker.strip_prefix("enum/")?;
            let (class, name) = rest.rsplit_once('/')?;
            (name.to_owned(), Some(class.to_owned()))
        };
        class
            .as_deref()
            .and_then(|class| self.gson_enum_name(class, &name))
            .or(Some(name))
    }

    /// A map key as Gson names it: `String.valueOf(key)`, so an enum constant by its
    /// `toString` and not by its `@SerializedName`. `None` when that text is not known.
    fn gson_map_key_text(&mut self, key: &Value) -> Result<Option<String>, NativeError> {
        match key {
            Value::Host(_) => self.java_text(key, "Ljava/lang/Object;", GSON, "toJson"),
            Value::Ref(Some(marker)) if marker.starts_with("enum/") => {
                self.java_text(key, "Ljava/lang/Object;", GSON, "toJson")
            }
            Value::Ref(Some(_)) if is_runtime_object(key) => Ok(None),
            _ => Ok(Some(value_text(key))),
        }
    }

    /// Whether Gson writes the collection `value` as a `"map"` or a `"list"`. A program class
    /// is what its supertypes make it (`new HashMap<>() {{ … }}` is a map). `None` when they do
    /// not say, or when the class hands Gson another view of itself than the one the host holds.
    fn gson_collection_kind(&self, value: &Value, tree_mode: bool) -> Option<&'static str> {
        let kind = gson_marker_kind(self.host, value, tree_mode)?;
        let Some(class) =
            crate::runtime::jar_object::object_class(value).filter(|class| self.class(class).is_some())
        else {
            return Some(kind);
        };
        let is = |wanted| self.held_classes_implement(class, wanted) == Some(true);
        let (kind, view, descriptor) = if is("java/util/Collection") {
            ("list", "iterator", "()Ljava/util/Iterator;")
        } else if is("java/util/Map") {
            ("map", "entrySet", "()Ljava/util/Set;")
        } else {
            return None;
        };
        let mut current = class;
        for _ in 0..MAX_SUPERCLASS_WALK {
            let Some(file) = self.class(current) else {
                return Some(kind);
            };
            if file
                .methods
                .iter()
                .any(|method| method.name == view && method.descriptor == descriptor)
            {
                return None;
            }
            current = &file.super_name;
        }
        None
    }

    fn gson_field_name(
        &self,
        declaring: &str,
        name: &str,
        descriptor: &str,
        style: &GsonStyle,
    ) -> String {
        let serialized = self
            .class(declaring)
            .into_iter()
            .flat_map(|file| file.field_annotations(name, descriptor))
            .find(|annotation| {
                annotation.descriptor == "Lcom/google/gson/annotations/SerializedName;"
            })
            .and_then(|annotation| match annotation.values.get("value") {
                Some(crate::runtime::AnnotationValue::String(value)) => Some(value.clone()),
                _ => None,
            });
        serialized.unwrap_or_else(|| style.field_name(name))
    }

    /// Every declared field of `class` and its superclasses with its access
    /// flags, the class's own fields first, exactly Gson's reflection order.
    /// Static fields are included: whether they are written is the `Excluder`
    /// mask's decision.
    pub(super) fn gson_fields(&self, class: &str) -> Vec<(String, String, String, u16)> {
        let mut fields: Vec<(String, String, String, u16)> = Vec::new();
        let mut current = class.to_owned();
        for _ in 0..MAX_SUPERCLASS_WALK {
            let Some(file) = self.class(&current) else {
                break;
            };
            for field in &file.fields {
                if fields.iter().any(|(_, _, name, _)| name == &field.name) {
                    continue;
                }
                fields.push((
                    current.clone(),
                    field.name.to_string(),
                    field.descriptor.to_string(),
                    field.access,
                ));
            }
            if file.super_name.is_empty() || file.super_name == current {
                break;
            }
            current = file.super_name.clone();
        }
        fields
    }
}

/// `java.lang.NullPointerException`, as Gson's `Objects.requireNonNull` raises
/// it for a null builder argument.
fn npe_with(message: &str) -> NativeError {
    NativeError::UncaughtException {
        class: "java/lang/NullPointerException".into(),
        message: Some(message.into()),
        frame: None,
    }
}

fn illegal_argument(message: &str) -> NativeError {
    NativeError::UncaughtException {
        class: "java/lang/IllegalArgumentException".into(),
        message: Some(message.into()),
        frame: None,
    }
}

fn npe() -> NativeError {
    NativeError::UncaughtException {
        class: "java/lang/NullPointerException".into(),
        message: None,
        frame: None,
    }
}

/// Gson's `registerTypeAdapter` refusal for an object that implements none of
/// its adapter interfaces.
fn not_a_supported_adapter(class: &str) -> NativeError {
    NativeError::UncaughtException {
        class: "java/lang/IllegalArgumentException".into(),
        message: Some(format!(
            "Class {} does not implement any supported type adapter class or interface",
            class.replace('/', ".")
        )),
        frame: None,
    }
}

/// The non-executable JSON prefix one `Gson` writes.
pub(super) fn non_executable_prefix(style: &GsonStyle) -> Option<&'static str> {
    style.non_executable().then_some(NON_EXECUTABLE_PREFIX)
}

/// The JDK and library objects the runtime holds as one fixed text each.
const OBJECT_MARKERS: &[&str] = &[
    "charset/UTF-8",
    "charset/US-ASCII",
    "charset/ISO-8859-1",
    "charset/UTF-16",
    "charset/UTF-16BE",
    "charset/UTF-16LE",
    "org/apache/commons/lang3/tuple/ImmutablePair#nullPair",
    "classloader/bootstrap",
    "runtime/bootstrap",
    "file-system/default",
    "container-level-access/null",
];

/// Whether an untyped write holds an object here, not a `String`: an allocated object the
/// writer cannot reflect over, a `StringBuilder`'s or a `Stream`'s text marker, or one of
/// [`OBJECT_MARKERS`].
fn is_runtime_object(value: &Value) -> bool {
    match value {
        Value::Host(_) => true,
        Value::Ref(Some(text)) => {
            text.starts_with("string-builder/")
                || crate::runtime::stream_pipeline::is_stream_marker(text)
                || OBJECT_MARKERS.contains(&text.as_str())
        }
        _ => false,
    }
}

const GSON: &str = "com/google/gson/Gson";
const JSON_ADAPTER: &str = "Lcom/google/gson/annotations/JsonAdapter;";

/// JDK classes a program class can extend that Gson writes with an adapter of their own.
const OWN_ADAPTER_CLASSES: &[&str] = &[
    "java/math/BigDecimal",
    "java/math/BigInteger",
    "java/sql/Date",
    "java/sql/Time",
    "java/sql/Timestamp",
    "java/util/BitSet",
    "java/util/Calendar",
    "java/util/Date",
    "java/util/GregorianCalendar",
    "java/util/concurrent/atomic/AtomicBoolean",
    "java/util/concurrent/atomic/AtomicInteger",
    "java/util/concurrent/atomic/AtomicIntegerArray",
    "java/util/concurrent/atomic/AtomicLong",
];

/// A superclass whose fields do not stop the reflective adapter.
fn plain_superclass(name: &str) -> bool {
    matches!(
        name,
        "java/lang/Object" | "java/lang/Record" | "java/lang/Number"
    )
}

/// A class's type variables, by name, and what each is bound to.
type Bindings = Vec<(String, GenericType)>;

fn object_type() -> GenericType {
    GenericType::Class("java/lang/Object".into())
}

/// Whether `declared` names a type variable.
fn has_variables(declared: &GenericType) -> bool {
    match declared {
        GenericType::Class(_) => false,
        GenericType::Variable { .. } => true,
        GenericType::Parameterized { args, .. } => args.iter().any(has_variables),
        GenericType::Wildcard { upper, lower } => upper.iter().chain(lower).any(has_variables),
        GenericType::Array(component) => has_variables(component),
    }
}

/// `declared`, written in class `declaring`, with its variables as `bound` gives them. Gson
/// reads a variable nothing binds as `Object`, whatever its bound.
fn bind_variables(declared: &GenericType, declaring: &str, bound: &Bindings) -> GenericType {
    let bind = |inner: &GenericType| bind_variables(inner, declaring, bound);
    match declared {
        GenericType::Class(_) => declared.clone(),
        GenericType::Variable { name, declaration } => bound
            .iter()
            .find(|(variable, _)| {
                variable == name
                    && matches!(declaration, Some(TypeDeclaration::Class(class)) if class == declaring)
            })
            .map_or_else(object_type, |(_, given)| given.clone()),
        GenericType::Parameterized { raw, owner, args } => GenericType::Parameterized {
            raw: raw.clone(),
            owner: owner.clone(),
            args: args.iter().map(bind).collect(),
        },
        GenericType::Wildcard { upper, lower } => GenericType::Wildcard {
            upper: upper.iter().map(bind).collect(),
            lower: lower.iter().map(bind).collect(),
        },
        GenericType::Array(component) => GenericType::Array(Box::new(bind(component))),
    }
}

/// The declared type Gson holds a value under, which picks the adapter that writes it.
struct Held {
    ty: GenericType,
    /// An array's component: Gson wraps its adapter with the component's raw class, so the
    /// value's own class is asked whatever `ty` is.
    component: bool,
    /// An element of a program class that extends a JDK collection.
    element: bool,
}

impl Held {
    fn of(ty: GenericType) -> Self {
        Self {
            ty,
            component: false,
            element: false,
        }
    }

    fn object() -> Self {
        Self::of(object_type())
    }

    /// The raw class and type arguments (a wildcard's: its upper bound's); `None` for an
    /// array of a generic type.
    fn raw(&self) -> Option<(&str, &[GenericType])> {
        fn of(ty: &GenericType) -> Option<(&str, &[GenericType])> {
            match ty {
                GenericType::Class(name) => Some((name, &[])),
                GenericType::Parameterized { raw, args, .. } => Some((raw, args)),
                GenericType::Wildcard { upper, .. } => {
                    upper.first().map_or(Some(("java/lang/Object", &[])), of)
                }
                GenericType::Variable { .. } => Some(("java/lang/Object", &[])),
                GenericType::Array(_) => None,
            }
        }
        of(&self.ty)
    }

    /// Whether Gson asks the value's own class for an adapter. Not under a parameterised
    /// type, a wildcard or an array (which it holds as a generic array type).
    fn takes_runtime_class(&self) -> bool {
        self.component
            || self.raw().is_some_and(|(raw, _)| raw == "java/lang/Object")
            || matches!(&self.ty, GenericType::Class(name) if !name.starts_with('['))
    }

    /// The component an array `value` held here is written with: the declared one for a
    /// declared array, else that of the array's own class.
    fn component_of(&self, value: &Value) -> Self {
        let declared = match &self.ty {
            GenericType::Array(component) => Some((**component).clone()),
            GenericType::Class(name) => name.strip_prefix('[').map(|component| {
                let component = component
                    .strip_prefix('L')
                    .and_then(|name| name.strip_suffix(';'))
                    .unwrap_or(component);
                GenericType::Class(component.to_owned())
            }),
            _ => None,
        };
        let runtime = || crate::runtime::value_class::array_component(value).map(GenericType::Class);
        let ty = if self.component {
            runtime().or(declared)
        } else {
            declared.or_else(runtime)
        };
        Self {
            component: true,
            ..Self::of(ty.unwrap_or_else(object_type))
        }
    }
}

/// Which adapter a program object's own class gets.
enum ClassAdapter {
    /// Reflection over its fields, or an adapter this writer already models.
    Reflective,
    /// `Excluder`'s: `JsonWriter.nullValue`.
    Null,
    /// A `@JsonAdapter`'s, which is not run: the write is counted.
    Unmodelled,
}

/// `@JsonAdapter.nullSafe`, `true` unless written `false`.
fn null_safe(annotation: &Annotation) -> bool {
    !matches!(
        annotation.values.get("nullSafe"),
        Some(crate::runtime::AnnotationValue::Bool(false))
    )
}

/// Whether one marker is a collection this host can read, and its shape.
///
/// A neutral marker names its kind directly; a `new`-backed marker is a class
/// name whose list/set/map family decides how its pairs or elements serialize.
fn gson_marker_kind<H: Host>(host: &H, value: &Value, tree_mode: bool) -> Option<&'static str> {
    let marker = expect_ref(value).map(String::as_str).or_else(|| {
        tree_mode
            .then(|| crate::runtime::jar_object::object_key(value))
            .flatten()
    })?;
    if host.holds_collection(value) {
        let class = marker.split_once('#').map_or(marker, |(class, _)| class);
        // A map whichever class the host made it (Guava's
        // `RegularImmutableMap`, `Map.of`'s `MapN`): its supertypes say
        // (#253 review).
        return if is_map_owner(class)
            || crate::runtime::java_immutable::supertypes(class).contains(&"java/util/Map")
        {
            Some("map")
        } else {
            Some("list")
        };
    }
    // A collection is a handle the host holds (#156 P14d2): no text is one.
    None
}

/// A primitive field's value as Gson's adapter for its type writes it: the
/// interpreter holds a `boolean` and a `char` as an `int`, so `true` would
/// print `1` and `'a'` `97` (#253 re-check: a config written with booleans
/// then failed to read back), the same two rows as #307's writer; and a
/// `float` as a `double`, so `0.1f` would print `0.10000000149011612`: it is
/// boxed, and the box goes through Gson's NaN/infinity check (#253 re-check
/// B7). A `byte`/`short` prints the same either way.
fn primitive_box(descriptor: &str, value: Value) -> Value {
    match (descriptor, &value) {
        ("Z", Value::Int(int)) => Value::Boxed(Boxed::Boolean(*int != 0)),
        ("C", Value::Int(int)) => Value::Boxed(Boxed::Character(*int as u16)),
        ("F", Value::Float(float)) => Value::Boxed(Boxed::float(*float)),
        _ => value,
    }
}

/// A NaN or infinite `double` (or `float`, widened) as Gson writes it:
/// `NaN`/`Infinity`/`-Infinity` under `serializeSpecialFloatingPointValues`,
/// else `Gson.checkValidFloatingPoint`'s `IllegalArgumentException`, naming
/// the value as `Double.toString` prints it (#253 re-check B7).
fn non_finite_text(value: f64, style: &GsonStyle) -> Result<String, NativeError> {
    let shown = if value.is_nan() {
        "NaN"
    } else if value > 0.0 {
        "Infinity"
    } else {
        "-Infinity"
    };
    if style.special_floats() {
        return Ok(shown.into());
    }
    Err(NativeError::UncaughtException {
        class: "java/lang/IllegalArgumentException".into(),
        message: Some(format!(
            "{shown} is not a valid double value as per JSON specification. \
             To override this behavior, use \
             GsonBuilder.serializeSpecialFloatingPointValues() method."
        )),
        frame: None,
    })
}
