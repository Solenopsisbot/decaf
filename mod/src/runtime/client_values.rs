//! The client's value objects as host handles (#156 P16d): `Style`,
//! `TextColor`, `KeyMapping.Category`, `Vec3` and `java.awt.Color`. Their key
//! holds every field Java's `equals`, `hashCode` and `toString` read, so
//! those answer exactly (vanilla 26.3 and Java 25, `tests/fixture_client_values.rs`).
//!
//! A style's key is its fields in one fixed order, never the calls that made
//! it: `client/style/` then the colour (`§6`, or `§#rrggbb` for an RGB one),
//! then each flag set (`§l` bold, `§o` italic, `§n` underlined, `§m`
//! strikethrough, `§k` obfuscated; `§!l` for an explicit `false`), then `§?`
//! when the style holds a field the model does not keep (a font, a shadow
//! colour, any other event). Such a style's `equals`, `hashCode` and
//! `toString` are counted. Then `§click:<text>` for a
//! `ClickEvent.CopyToClipboard`, `§hover:<marker>` for a `HoverEvent.ShowText`
//! of the component with that marker, and `§insert:<text>`, with `%` and `§`
//! in the texts escaped. The empty key is `Style.EMPTY`, which every style
//! without fields is (`Style.checkEmptyAfterChange`).
//!
//! A component can change, so a hover's key names the object and not its
//! text: a style with one compares only with a style that holds the same
//! component, or that differs elsewhere. Its `hashCode` and `toString`, and
//! two different components, are counted.

use crate::runtime::Value;
use crate::runtime::hash_map_order::{identifier_hash, java_string_hash};

pub(crate) const STYLE: &str = "client/style/";
pub(crate) const TEXT_COLOR: &str = "client/text-color/";
/// A `ClickEvent.CopyToClipboard`, then its text as it is.
pub(crate) const COPY_EVENT: &str = "client/click-event/copy/";
/// A `HoverEvent.ShowText`, then its component's marker (`host_component::marker`).
pub(crate) const TEXT_EVENT: &str = "client/hover-event/text/";
pub(crate) const COPY_CLASS: &str = "net/minecraft/network/chat/ClickEvent$CopyToClipboard";
pub(crate) const SHOW_CLASS: &str = "net/minecraft/network/chat/HoverEvent$ShowText";
pub(crate) const CATEGORY: &str = "key-category/";
pub(crate) const VEC3: &str = "client/vec3/";
/// A `Vec3` the server façade made (`facade_distance.rs`): the same value under a key of its own,
/// so that a member without a model refuses instead of answering a neutral zero.
pub(crate) const SERVER_VEC3: &str = "game/vec3/";
pub(crate) const AWT_COLOR: &str = "client/awt-color/";

/// `ChatFormatting`'s colours: code, name (`TextColor`'s), RGB.
const COLOURS: &[(char, &str, u32)] = &[
    ('0', "black", 0x000000),
    ('1', "dark_blue", 0x0000aa),
    ('2', "dark_green", 0x00aa00),
    ('3', "dark_aqua", 0x00aaaa),
    ('4', "dark_red", 0xaa0000),
    ('5', "dark_purple", 0xaa00aa),
    ('6', "gold", 0xffaa00),
    ('7', "gray", 0xaaaaaa),
    ('8', "dark_gray", 0x555555),
    ('9', "blue", 0x5555ff),
    ('a', "green", 0x55ff55),
    ('b', "aqua", 0x55ffff),
    ('c', "red", 0xff5555),
    ('d', "light_purple", 0xff55ff),
    ('e', "yellow", 0xffff55),
    ('f', "white", 0xffffff),
];

/// The flags in `Style`'s field order: code and `toString` name.
pub(crate) const FLAGS: [(char, &str); 5] = [
    ('l', "bold"),
    ('o', "italic"),
    ('n', "underlined"),
    ('m', "strikethrough"),
    ('k', "obfuscated"),
];

/// A `TextColor`: one of `ChatFormatting`'s (a named constant) or an RGB one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Colour {
    Legacy(char),
    Rgb(u32),
}

impl Colour {
    /// The colour a code names: `§6` or `§#rrggbb`.
    pub(crate) fn parse(code: &str) -> Option<Self> {
        let code = code.strip_prefix('§')?;
        if let Some(hex) = code.strip_prefix('#') {
            return (hex.len() == 6)
                .then(|| u32::from_str_radix(hex, 16).ok().map(Self::Rgb))
                .flatten();
        }
        let mut chars = code.chars();
        let c = chars.next()?;
        (chars.next().is_none() && COLOURS.iter().any(|(k, ..)| *k == c)).then_some(Self::Legacy(c))
    }

    pub(crate) fn code(self) -> String {
        match self {
            Self::Legacy(c) => format!("§{c}"),
            Self::Rgb(rgb) => format!("§#{rgb:06x}"),
        }
    }

    fn name(self) -> Option<&'static str> {
        match self {
            Self::Legacy(c) => COLOURS.iter().find(|(k, ..)| *k == c).map(|(_, n, _)| *n),
            Self::Rgb(_) => None,
        }
    }

    /// `TextColor.getValue()`.
    pub(crate) fn value(self) -> u32 {
        match self {
            Self::Legacy(c) => COLOURS
                .iter()
                .find(|(k, ..)| *k == c)
                .map_or(0, |(.., v)| *v),
            Self::Rgb(rgb) => rgb,
        }
    }

    /// The colour a component's JSON `color` names: `gold` or `#RRGGBB`.
    pub(crate) fn from_text(text: &str) -> Option<Self> {
        if let Some(hex) = text.strip_prefix('#') {
            return Self::parse(&format!("§#{}", hex.to_ascii_lowercase()));
        }
        COLOURS
            .iter()
            .find(|(_, name, _)| *name == text)
            .map(|(code, ..)| Self::Legacy(*code))
    }

    /// `TextColor.toString()` (its `serialize()`, the component JSON's
    /// `color`): its name, else `#RRGGBB`.
    pub(crate) fn text(self) -> String {
        self.name()
            .map_or_else(|| format!("#{:06X}", self.value()), str::to_owned)
    }

    /// `TextColor.hashCode()`: `Objects.hash(value, name)`.
    fn hash(self) -> i32 {
        let name = self.name().map_or(0, java_string_hash);
        31i32
            .wrapping_add(self.value() as i32)
            .wrapping_mul(31)
            .wrapping_add(name)
    }
}

/// `text` as one code of a style key.
fn escape(text: &str) -> String {
    text.replace('%', "%25").replace('§', "%A7")
}

fn unescape(text: &str) -> String {
    text.replace("%A7", "§").replace("%25", "%")
}

/// A `Style`'s fields as its key spells them.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Style {
    pub(crate) colour: Option<Colour>,
    /// [`FLAGS`]' values: `None` unset, else the `Boolean`.
    pub(crate) flags: [Option<bool>; 5],
    /// A field the model does not keep.
    pub(crate) extra: bool,
    /// The text a `ClickEvent.CopyToClipboard` copies.
    pub(crate) click: Option<String>,
    /// The marker of the component a `HoverEvent.ShowText` shows.
    pub(crate) hover: Option<String>,
    pub(crate) insertion: Option<String>,
}

impl Style {
    /// The fields of a style key's codes (after [`STYLE`]).
    pub(crate) fn parse(codes: &str) -> Option<Self> {
        let mut style = Self::default();
        for code in codes.split('§').skip(1) {
            if let Some((name, text)) = code.split_once(':') {
                let field = match name {
                    "click" => &mut style.click,
                    "hover" => &mut style.hover,
                    "insert" => &mut style.insertion,
                    _ => return None,
                };
                *field = Some(unescape(text));
                continue;
            }
            match code {
                "?" => style.extra = true,
                _ if code.starts_with('#')
                    || code.len() == 1 && Colour::parse(&format!("§{code}")).is_some() =>
                {
                    style.colour = Some(Colour::parse(&format!("§{code}"))?);
                }
                _ => {
                    let (value, flag) = match code.strip_prefix('!') {
                        Some(flag) => (false, flag),
                        None => (true, code),
                    };
                    let at = FLAGS
                        .iter()
                        .position(|(c, _)| flag.len() == 1 && flag.starts_with(*c))?;
                    style.flags[at] = Some(value);
                }
            }
        }
        Some(style)
    }

    /// The canonical codes of these fields.
    pub(crate) fn codes(&self) -> String {
        let mut codes = self.colour.map(Colour::code).unwrap_or_default();
        for ((code, _), value) in FLAGS.iter().zip(self.flags) {
            match value {
                Some(true) => codes.push_str(&format!("§{code}")),
                Some(false) => codes.push_str(&format!("§!{code}")),
                None => {}
            }
        }
        if self.extra {
            codes.push_str("§?");
        }
        for (name, text) in [
            ("click", &self.click),
            ("hover", &self.hover),
            ("insert", &self.insertion),
        ] {
            if let Some(text) = text {
                codes.push_str(&format!("§{name}:{}", escape(text)));
            }
        }
        codes
    }

    /// Whether it holds an event or an insertion. Only a handle its producer
    /// made (`HostRef::text_style`) may answer for one.
    pub(crate) fn is_rich(&self) -> bool {
        self.click.is_some() || self.hover.is_some() || self.insertion.is_some()
    }

    /// `applyFormat`/`applyLegacyFormat` with the `ChatFormatting` of `code`
    /// (`l`, `6`, `r`...): a flag sets it; a colour sets it, and the legacy
    /// form also turns every flag off; `RESET` is `Style.EMPTY`.
    pub(crate) fn apply(mut self, code: char, legacy: bool) -> Option<Self> {
        if code == 'r' {
            return Some(Self::default());
        }
        if let Some(at) = FLAGS.iter().position(|(c, _)| *c == code) {
            self.flags[at] = Some(true);
            return Some(self);
        }
        self.colour = Some(Colour::parse(&format!("§{code}"))?);
        if legacy {
            self.flags = [Some(false); 5];
        }
        Some(self)
    }

    /// Style.applyTo: fields explicitly set by this style win; an unset
    /// field inherits from the argument style.
    pub(crate) fn apply_to(self, other: Self) -> Self {
        Self {
            colour: self.colour.or(other.colour),
            flags: std::array::from_fn(|i| self.flags[i].or(other.flags[i])),
            extra: self.extra || other.extra,
            click: self.click.or(other.click),
            hover: self.hover.or(other.hover),
            insertion: self.insertion.or(other.insertion),
        }
    }

    fn text(&self) -> Option<String> {
        if self.extra || self.hover.is_some() {
            return None;
        }
        let mut parts: Vec<String> = self
            .colour
            .map(|c| format!("color={}", c.text()))
            .into_iter()
            .collect();
        for ((_, name), value) in FLAGS.iter().zip(self.flags) {
            match value {
                Some(true) => parts.push((*name).to_owned()),
                Some(false) => parts.push(format!("!{name}")),
                None => {}
            }
        }
        if let Some(text) = &self.click {
            parts.push(format!("clickEvent={}", copy_event_text(text)));
        }
        if let Some(text) = &self.insertion {
            parts.push(format!("insertion={text}"));
        }
        Some(format!("{{{}}}", parts.join(",")))
    }

    /// `Objects.hash(color, shadowColor, bold, italic, underlined,
    /// strikethrough, obfuscated, clickEvent, hoverEvent, insertion)`.
    pub(crate) fn hash(&self) -> Option<i32> {
        if self.extra || self.hover.is_some() {
            return None;
        }
        let boolean = |value: Option<bool>| value.map_or(0, |v| if v { 1231 } else { 1237 });
        let text = |value: &Option<String>| value.as_deref().map_or(0, java_string_hash);
        let fields = [self.colour.map_or(0, Colour::hash), 0]
            .into_iter()
            .chain(self.flags.map(boolean))
            // A record of one field hashes as the field.
            .chain([text(&self.click), 0, text(&self.insertion)]);
        Some(fields.fold(1i32, |hash, field| {
            hash.wrapping_mul(31).wrapping_add(field)
        }))
    }

    /// `Style.equals`: the colours by `TextColor.equals` (the value), the
    /// flags by `Boolean`, the click and the insertion by their texts. `None`
    /// when only the texts of two different hover components could tell.
    pub(crate) fn same(&self, other: &Self) -> Option<bool> {
        if self.extra || other.extra {
            return None;
        }
        let same = self.colour.map(Colour::value) == other.colour.map(Colour::value)
            && self.flags == other.flags
            && self.click == other.click
            && self.insertion == other.insertion;
        match (&self.hover, &other.hover) {
            (Some(a), Some(b)) if same && a != b => None,
            (a, b) => Some(same && a == b),
        }
    }
}

/// `ClickEvent.CopyToClipboard.toString()`, a record's.
fn copy_event_text(text: &str) -> String {
    format!("CopyToClipboard[value={text}]")
}

/// A coordinate token that keeps a NaN's payload across a host handle.
pub(crate) fn coord_text(value: f64) -> String {
    if value.is_nan() {
        format!("nan:{:016x}", value.to_bits())
    } else {
        value.to_string()
    }
}

fn parse_coord(value: &str) -> Option<f64> {
    if let Some(bits) = value.strip_prefix("nan:") {
        return u64::from_str_radix(bits, 16).ok().map(f64::from_bits);
    }
    value.parse().ok()
}

/// The `Vec3` of a key's `x,y,z`.
pub(crate) fn vec3(coords: &str) -> Option<[f64; 3]> {
    let parts: Vec<f64> = coords.split(',').map(parse_coord).collect::<Option<_>>()?;
    parts.try_into().ok()
}

/// The coordinates' text of either `Vec3` family.
fn vec3_text(key: &str) -> Option<&str> {
    key.strip_prefix(VEC3)
        .or_else(|| key.strip_prefix(SERVER_VEC3))
}

/// `Double.doubleToLongBits`.
fn double_bits(value: f64) -> u64 {
    if value.is_nan() {
        0x7ff8_0000_0000_0000
    } else {
        value.to_bits()
    }
}

/// `toString()` of a client value key; `None` when it is not one, or needs a
/// field the key lacks (counted).
pub(crate) fn to_string(key: &str) -> Option<String> {
    if let Some(codes) = key.strip_prefix(STYLE) {
        return Style::parse(codes)?.text();
    }
    if let Some(code) = key.strip_prefix(TEXT_COLOR) {
        return Some(Colour::parse(code)?.text());
    }
    if let Some(text) = key.strip_prefix(COPY_EVENT) {
        return Some(copy_event_text(text));
    }
    if let Some(id) = key.strip_prefix(CATEGORY) {
        return Some(format!("Category[id={id}]"));
    }
    if let Some(coords) = vec3_text(key) {
        let [x, y, z] = vec3(coords)?.map(crate::runtime::jdk_float_text::double_to_string);
        return Some(format!("({x}, {y}, {z})"));
    }
    let argb = u32::from_str_radix(key.strip_prefix(AWT_COLOR)?, 16).ok()?;
    let [_, r, g, b] = argb.to_be_bytes();
    Some(format!("java.awt.Color[r={r},g={g},b={b}]"))
}

/// `hashCode()` of a client value key.
pub(crate) fn hash_code(key: &str) -> Option<i32> {
    if let Some(codes) = key.strip_prefix(STYLE) {
        return Style::parse(codes)?.hash();
    }
    if let Some(code) = key.strip_prefix(TEXT_COLOR) {
        return Some(Colour::parse(code)?.hash());
    }
    if let Some(text) = key.strip_prefix(COPY_EVENT) {
        return Some(java_string_hash(text));
    }
    // A record of one `Identifier`: the identifier's hash.
    if let Some(id) = key.strip_prefix(CATEGORY) {
        return Some(identifier_hash(id));
    }
    if let Some(coords) = vec3_text(key) {
        let fold = |hash: i32, value: f64| {
            let bits = double_bits(value);
            hash.wrapping_mul(31)
                .wrapping_add((bits ^ (bits >> 32)) as i32)
        };
        let [x, y, z] = vec3(coords)?;
        let bits = double_bits(x);
        return Some(fold(fold((bits ^ (bits >> 32)) as i32, y), z));
    }
    Some(u32::from_str_radix(key.strip_prefix(AWT_COLOR)?, 16).ok()? as i32)
}

/// The class of a client value family, for a jar's own object of it (`new
/// Vec3(..)`, `new KeyMapping.Category(id)`), which `equals` cannot see into.
fn family_class(key: &str) -> Option<&'static str> {
    [
        (STYLE, "net/minecraft/network/chat/Style"),
        (TEXT_COLOR, "net/minecraft/network/chat/TextColor"),
        (COPY_EVENT, COPY_CLASS),
        (TEXT_EVENT, SHOW_CLASS),
        (CATEGORY, "net/minecraft/client/KeyMapping$Category"),
        (VEC3, "net/minecraft/world/phys/Vec3"),
        (SERVER_VEC3, "net/minecraft/world/phys/Vec3"),
        (AWT_COLOR, "java/awt/Color"),
    ]
    .into_iter()
    .find(|(prefix, _)| key.starts_with(prefix))
    .map(|(_, class)| class)
}

/// `equals(other)` of a client value key against another value's key
/// (`other_key`: `None` for a value that is no game handle). `None` when the
/// key is no client value, or Java's answer needs a field the model lacks.
pub(crate) fn equals(key: &str, other_key: Option<&str>, other: &Value) -> Option<Option<bool>> {
    let class = family_class(key)?;
    let Some(other_key) = other_key.filter(|other| family_class(other) == Some(class)) else {
        // A jar's own object of the family's class: its fields are not ours.
        let foreign = crate::runtime::jar_object::object_class(other) == Some(class);
        return Some((!foreign).then_some(false));
    };
    // The same component equals itself. Another one needs both texts.
    if key.starts_with(TEXT_EVENT) {
        return Some((key == other_key).then_some(true));
    }
    Some(
        match (key.strip_prefix(STYLE), other_key.strip_prefix(STYLE)) {
            (Some(a), Some(b)) => Style::parse(a)
                .zip(Style::parse(b))
                .and_then(|(a, b)| a.same(&b)),
            _ => match (
                key.strip_prefix(TEXT_COLOR),
                other_key.strip_prefix(TEXT_COLOR),
            ) {
                (Some(a), Some(b)) => Colour::parse(a)
                    .zip(Colour::parse(b))
                    .map(|(a, b)| a.value() == b.value()),
                // `Double.compare` per coordinate is `doubleToLongBits` equality.
                _ => match (vec3_text(key), vec3_text(other_key)) {
                    (Some(a), Some(b)) => vec3(a)
                        .zip(vec3(b))
                        .map(|(a, b)| a.map(double_bits) == b.map(double_bits)),
                    // A category by its id, an AWT colour by its ARGB: the key.
                    _ => Some(key == other_key),
                },
            },
        },
    )
}

/// Whether two handles of one client value key are one object: the
/// constants (`Style.EMPTY`, `TextColor`'s named colours, the registered
/// categories, `java.awt.Color`'s constants) are; a built style, an RGB
/// colour or a position is a new object each time.
pub(crate) fn canonical(key: &str) -> bool {
    key == STYLE
        || key.starts_with(CATEGORY)
        || key.starts_with(AWT_COLOR)
        || key
            .strip_prefix(TEXT_COLOR)
            .and_then(Colour::parse)
            .is_some_and(|colour| matches!(colour, Colour::Legacy(_)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A key gives back exactly the fields it was made of, whatever the texts hold.
    #[test]
    fn a_rich_style_key_keeps_every_text_apart() {
        let texts = [
            "",
            "42",
            "§l",
            "%A7",
            "%25A7§",
            "a:b",
            "§insert:x",
            "é\n\"%",
        ];
        for click in texts {
            for insertion in texts {
                let style = Style {
                    colour: Some(Colour::Legacy('6')),
                    click: Some(click.into()),
                    hover: Some("net/minecraft/network/chat/MutableComponent#7".into()),
                    insertion: Some(insertion.into()),
                    ..Style::default()
                };
                assert_eq!(Style::parse(&style.codes()), Some(style));
            }
        }
        assert_eq!(Style::parse("§open:x"), None);
        assert_eq!(
            Style::parse("§l").map(|style| style.codes()).as_deref(),
            Some("§l")
        );
    }

    /// 26.3's `Style.equals`, `hashCode` (`Objects.hash` of ten fields, without the font) and
    /// `toString`, computed by hand from the bytecode.
    #[test]
    fn events_and_insertion_take_part_in_the_object_methods() {
        let key = |codes: &str| format!("{STYLE}{codes}");
        let none = Value::Ref(None);
        let same = |a: &str, b: &str| equals(&key(a), Some(&key(b)), &none).unwrap();

        // `"42".hashCode()` is 1662 and a record of it hashes the same. 31^10 as an `int` is the
        // hash of ten nulls.
        let nulls = 31i32.wrapping_pow(10);
        assert_eq!(hash_code(&key("")), Some(nulls));
        assert_eq!(
            hash_code(&key("§click:42")),
            Some(nulls.wrapping_add(1662 * 31 * 31))
        );
        assert_eq!(
            hash_code(&key("§insert:42")),
            Some(nulls.wrapping_add(1662))
        );
        assert_eq!(
            to_string(&key("§6§!l§click:42§insert:a%A7")).as_deref(),
            Some("{color=gold,!bold,clickEvent=CopyToClipboard[value=42],insertion=a§}")
        );

        assert_eq!(same("§click:42", "§click:42"), Some(true));
        assert_eq!(same("§click:42", "§click:43"), Some(false));
        assert_eq!(same("§click:42", "§insert:42"), Some(false));
        assert_eq!(same("§insert:", ""), Some(false));
        // The same component is equal whatever it holds now. Two may be.
        assert_eq!(same("§hover:C#1", "§hover:C#1"), Some(true));
        assert_eq!(same("§hover:C#1", "§hover:C#2"), None);
        assert_eq!(same("§hover:C#1", ""), Some(false));
        assert_eq!(same("§l§hover:C#1", "§hover:C#2"), Some(false));
        assert_eq!(hash_code(&key("§hover:C#1")), None);
        assert_eq!(to_string(&key("§hover:C#1")), None);

        let copy = format!("{COPY_EVENT}42");
        assert_eq!(
            to_string(&copy).as_deref(),
            Some("CopyToClipboard[value=42]")
        );
        assert_eq!(hash_code(&copy), Some(1662));
        assert_eq!(equals(&copy, Some(&copy), &none), Some(Some(true)));
        let other = format!("{COPY_EVENT}43");
        assert_eq!(equals(&copy, Some(&other), &none), Some(Some(false)));
        let shows = |marker: &str| format!("{TEXT_EVENT}{marker}");
        let (one, two) = (shows("C#1"), shows("C#2"));
        assert_eq!(equals(&one, Some(&one), &none), Some(Some(true)));
        assert_eq!(equals(&one, Some(&two), &none), Some(None));
        assert_eq!(equals(&one, Some(&copy), &none), Some(Some(false)));
        assert_eq!((hash_code(&one), to_string(&one)), (None, None));
    }

    /// `Vec3` as the façade keys it (`client_surface::vec3`), against vanilla
    /// 26.3 on Java 25: `new Vec3(1, -2.5, 1e7)` prints `(1.0, -2.5, 1.0E7)`
    /// and hashes to `-2050026800`; `Double.compare` keeps `0.0` and `-0.0`
    /// apart.
    #[test]
    fn a_vec3_answers_as_java() {
        let key = format!("{VEC3}{},{},{}", 1.0, -2.5, 1e7);
        assert_eq!(to_string(&key).as_deref(), Some("(1.0, -2.5, 1.0E7)"));
        assert_eq!(hash_code(&key), Some(-2_050_026_800));
        let none = Value::Ref(None);
        assert_eq!(equals(&key, Some(&key), &none), Some(Some(true)));
        let zero = format!("{VEC3}{},{},{}", 0.0, 0.0, 0.0);
        let negative = format!("{VEC3}{},{},{}", -0.0, 0.0, 0.0);
        assert_eq!(equals(&zero, Some(&negative), &none), Some(Some(false)));
        // A position is a new object each time; a `String` is never one.
        assert!(!canonical(&key));
        assert_eq!(
            equals(&key, None, &Value::Ref(Some(key.clone()))),
            Some(Some(false))
        );
    }
}
