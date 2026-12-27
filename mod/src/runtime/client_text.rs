//! Styles on the client surface: `Style`, `TextColor` and the
//! `ChatFormatting` constants a client callback styles text with.
//!
//! A component's own style lives in the interpreter's component model
//! (`facade_text.rs`): `withStyle(ChatFormatting)`, `withColor(int)` and
//! `append` build vanilla's component JSON there (`host_component.rs`).
//! What that model leaves to the host is the style *objects*, and those are
//! answered here: `Style.EMPTY` and every derived style is
//! `client/style/<codes>`, its formatting kept as legacy codes (an RGB
//! colour as the client-only `§#rrggbb`); `TextColor.fromRgb(rgb)` /
//! `fromLegacyFormat(f)` is `client/text-color/<code>`. A component styled
//! with one (`withStyle(style)`, `setStyle(style)`) changes in place to the
//! same JSON the façade builds, with the style's keys set.
//!
//! A style also keeps a `ClickEvent.CopyToClipboard`, a `HoverEvent.ShowText`
//! and an insertion, each as the object it was given. [`crate::runtime::StdHost::chat_event`]
//! makes the two events. Every other event, and a style that lost its producer
//! (read back from a key or from JSON), stays counted.
//!
//! `ChatFormatting.<NAME>.toString()` is its code (`§6`), so
//! `ChatFormatting.GOLD + "Day"` is a legacy-coded string, which every client
//! drawing path formats by.

use crate::runtime::brigadier::CommandText;
use crate::runtime::client_values::{COPY_CLASS, Colour, FLAGS, SHOW_CLASS, STYLE, Style, TEXT_COLOR};
use crate::runtime::host_component::{self, ComponentState};
use crate::runtime::host_ref::StyleObjects;
use crate::runtime::{Host, HostRef, MethodRef, NativeError, Runtime, Value, expect_ref, return_desc};

use super::{flag, int_arg, marker};

const STYLE_CLASS: &str = "net/minecraft/network/chat/Style";
const COLOUR_CLASS: &str = "net/minecraft/network/chat/TextColor";
const STYLE_DESC: &str = "Lnet/minecraft/network/chat/Style;";
const COLOUR_DESC: &str = "Lnet/minecraft/network/chat/TextColor;";
const FORMATTING: &str = "net/minecraft/ChatFormatting";
const FORMATTING_MARKER: &str = "enum/net/minecraft/ChatFormatting/";

/// `ChatFormatting`: name, code, colour (RGB) for the colours.
const FORMATS: &[(&str, char, Option<u32>)] = &[
    ("BLACK", '0', Some(0x000000)),
    ("DARK_BLUE", '1', Some(0x0000aa)),
    ("DARK_GREEN", '2', Some(0x00aa00)),
    ("DARK_AQUA", '3', Some(0x00aaaa)),
    ("DARK_RED", '4', Some(0xaa0000)),
    ("DARK_PURPLE", '5', Some(0xaa00aa)),
    ("GOLD", '6', Some(0xffaa00)),
    ("GRAY", '7', Some(0xaaaaaa)),
    ("DARK_GRAY", '8', Some(0x555555)),
    ("BLUE", '9', Some(0x5555ff)),
    ("GREEN", 'a', Some(0x55ff55)),
    ("AQUA", 'b', Some(0x55ffff)),
    ("RED", 'c', Some(0xff5555)),
    ("LIGHT_PURPLE", 'd', Some(0xff55ff)),
    ("YELLOW", 'e', Some(0xffff55)),
    ("WHITE", 'f', Some(0xffffff)),
    ("OBFUSCATED", 'k', None),
    ("BOLD", 'l', None),
    ("STRIKETHROUGH", 'm', None),
    ("UNDERLINE", 'n', None),
    ("ITALIC", 'o', None),
    ("RESET", 'r', None),
];

fn format_named(name: &str) -> Option<&'static (&'static str, char, Option<u32>)> {
    FORMATS.iter().find(|(n, ..)| *n == name)
}

/// The code of a `ChatFormatting` marker (`6`, `l`).
fn formatting_code(value: &Value) -> Option<char> {
    let name = expect_ref(value)?.strip_prefix(FORMATTING_MARKER)?;
    format_named(name).map(|(_, code, _)| *code)
}

/// A legacy colour is a named singleton. Each fromRgb call (including
/// withColor(int)) makes its own TextColor, even for a named RGB value.
fn colour_value(colour: Colour) -> Option<Value> {
    HostRef::text_colour(colour).map(Value::Host)
}

fn empty_style() -> Option<Value> {
    HostRef::text_style(&Style::default(), StyleObjects::default()).map(Value::Host)
}

fn chat_handle<'a>(value: &'a Value, class: &str) -> Option<&'a HostRef> {
    match value {
        Value::Host(handle) if handle.chat_value_class() == Some(class) => Some(handle),
        _ => None,
    }
}

/// Existing interpreter models can still read the fields of a style
/// reconstructed from JSON. Its construction identity is unknown, so do
/// not turn its key or any missing RGB reference into carrier evidence.
/// `objects` holds at least what `next` names.
fn built_style(source: &Value, next: Style, mut objects: StyleObjects) -> Option<Value> {
    if chat_handle(source, STYLE_CLASS).is_none() {
        return unproven_style(&next);
    }
    match next.colour {
        None => objects.colour = None,
        Some(Colour::Legacy(code)) => {
            objects.colour = Some(HostRef::text_colour(Colour::Legacy(code))?);
        }
        Some(Colour::Rgb(_)) => {}
    }
    if next.click.is_none() {
        objects.click = None;
    }
    if next.hover.is_none() {
        objects.hover = None;
    }
    HostRef::text_style(&next, objects).map(Value::Host)
}

/// A style known by its simple fields only. One with an event or an insertion
/// would have lost the objects it holds.
fn unproven_style(fields: &Style) -> Option<Value> {
    (!fields.is_rich()).then(|| marker(format!("{STYLE}{}", fields.codes())))
}

/// The objects `style` holds, none when its producer is unknown.
fn objects_of(style: &Value) -> StyleObjects {
    chat_handle(style, STYLE_CLASS)
        .and_then(HostRef::style_objects)
        .cloned()
        .unwrap_or_default()
}

/// A `String` argument an event or an insertion keeps: bounded, and not a text
/// marker of another object.
fn kept_text(text: &str) -> bool {
    text.len() <= host_component::MAX_JSON_BYTES && crate::runtime::facade_text::is_plain_string_arg(text)
}

fn apply_to_style(receiver: &Value, parent: &Value) -> Option<Value> {
    let Value::Host(other_handle) = parent else {
        return None;
    };
    let style = Style::parse(crate::runtime::game_object::text(receiver)?.strip_prefix(STYLE)?)?;
    let other = Style::parse(other_handle.key().strip_prefix(STYLE)?)?;
    if other_handle.kind() != crate::runtime::HostKind::GameValue
        || other_handle.key().strip_prefix(STYLE)? != other.codes()
    {
        return None;
    }
    if chat_handle(receiver, STYLE_CLASS).is_none() || chat_handle(parent, STYLE_CLASS).is_none() {
        // A decoded style still supplies fields to the interpreter. No
        // reference identity can be inferred for a merge involving it.
        return unproven_style(&style.apply_to(other));
    }
    if style == Style::default() {
        return Some(parent.clone());
    }
    if other == Style::default() {
        return Some(receiver.clone());
    }
    // Field by field, as the fields themselves merge.
    let (own, inherited) = (objects_of(receiver), objects_of(parent));
    let objects = StyleObjects {
        colour: own.colour.or(inherited.colour),
        click: own.click.or(inherited.click),
        hover: own.hover.or(inherited.hover),
    };
    built_style(receiver, style.apply_to(other), objects)
}

/// A `Boolean` argument (`withBold(true)` boxes it): `None` inside for null.
fn boolean_arg(value: &Value) -> Option<Option<bool>> {
    match value {
        Value::Int(v) => Some(Some(*v != 0)),
        Value::Boxed(crate::runtime::Boxed::Boolean(v)) => Some(Some(*v)),
        Value::Ref(None) => Some(None),
        _ => None,
    }
}

/// A style's `codes` applied to a component's JSON `object`: over its own
/// style as `withStyle(Style)` merges them (`Style.applyTo`: the style's set
/// fields win, an explicit `false` included), or in its place (`setStyle`).
/// A hover event is only marked here ([`host_component::hover_stub`]): the
/// caller also stores the style that holds its component.
pub(super) fn apply_style(
    object: &mut serde_json::Map<String, serde_json::Value>,
    codes: &str,
    replace: bool,
) {
    let Some(style) = Style::parse(codes) else {
        return;
    };
    if replace {
        for key in crate::runtime::host_component::CODEC_STYLE_KEYS {
            object.remove(key);
        }
    }
    if let Some(colour) = style.colour {
        object.insert("color".into(), colour.text().into());
    }
    for ((_, key), value) in FLAGS.iter().zip(style.flags) {
        if let Some(value) = value {
            object.insert((*key).into(), value.into());
        }
    }
    if let Some(text) = style.click {
        object.insert(
            "click_event".into(),
            serde_json::json!({"action": "copy_to_clipboard", "value": text}),
        );
    }
    if style.hover.is_some() {
        object.insert("hover_event".into(), host_component::hover_stub());
    }
    if let Some(text) = style.insertion {
        object.insert("insertion".into(), text.into());
    }
}

fn current_style(state: &ComponentState) -> Option<Value> {
    if let Some(style) = &state.style {
        return Some(style.clone());
    }
    if host_component::CODEC_STYLE_KEYS
        .iter()
        .any(|key| state.base.contains_key(*key))
    {
        return None;
    }
    empty_style()
}

/// Keep the stored object and the JSON representation in sync. A
/// JSON-only source must never acquire identity from its spelling.
fn set_typed_style(state: &mut ComponentState, style: Value) -> Option<()> {
    let codes = chat_handle(&style, STYLE_CLASS)?
        .key()
        .strip_prefix(STYLE)?;
    apply_style(&mut state.base, codes, true);
    state.style = Some(style);
    Some(())
}

/// MutableComponent.withStyle(ChatFormatting...) applies the formats
/// to the existing style. A reset terminates the varargs operation.
pub(crate) fn component_formats(state: &mut ComponentState, formats: &[Value]) -> Option<()> {
    for format in formats {
        if formatting_code(format)? == 'r' {
            return set_typed_style(state, empty_style()?);
        }
    }
    let next = apply_formats(&current_style(state)?, formats)?;
    set_typed_style(state, next)
}

/// MutableComponent.withColor(int) delegates to Style.withColor. An
/// equal RGB value preserves even a legacy colour's name and identity.
pub(crate) fn component_rgb(state: &mut ComponentState, rgb: i32) -> Option<()> {
    let current = current_style(state)?;
    let handle = chat_handle(&current, STYLE_CLASS)?;
    let fields = Style::parse(handle.key().strip_prefix(STYLE)?)?;
    let colour = Colour::Rgb(rgb as u32 & 0xff_ffff);
    let next = if fields.colour.map(Colour::value) == Some(colour.value()) {
        current
    } else {
        let mut objects = objects_of(&current);
        objects.colour = Some(HostRef::text_colour(colour)?);
        built_style(
            &current,
            Style {
                colour: Some(colour),
                ..fields
            },
            objects,
        )?
    };
    set_typed_style(state, next)
}

impl crate::runtime::StdHost {
    /// Direct edges only. A live child may itself hold its parent, so the
    /// JVM mirror must use existing Java objects without walking the graph.
    pub fn stored_component_members(&self, component: &HostRef) -> Option<(&[Value], &[Value])> {
        if component.kind() != crate::runtime::HostKind::Component {
            return None;
        }
        let state = self
            .component_states
            .get(host_component::marker(component))?;
        Some((&state.siblings, state.args.as_deref().unwrap_or_default()))
    }

    /// The current Style identity, if the host actually holds that object.
    /// The bridge mirrors this edge in MutableComponent.style.
    pub fn stored_component_style(&self, component: &HostRef) -> Option<&Value> {
        if component.kind() != crate::runtime::HostKind::Component {
            return None;
        }
        self.component_states
            .get(crate::runtime::host_component::marker(component))?
            .style
            .as_ref()
    }

    /// `new ClickEvent.CopyToClipboard(text)` or `new HoverEvent.ShowText(component)`: the
    /// object, which `Style.withClickEvent`/`withHoverEvent` then take. `r` is the constructor.
    ///
    /// `None` when it is another constructor or an argument the model can't keep (a `null`, a
    /// text past the component bound, a component the host did not make): nothing changed, and
    /// the caller must count and refuse the call.
    pub fn chat_event(&self, r: &MethodRef, args: &[Value]) -> Option<Value> {
        if r.name != "<init>" {
            return None;
        }
        match (r.owner.as_str(), r.descriptor.as_str(), args) {
            (COPY_CLASS, "(Ljava/lang/String;)V", [Value::Ref(Some(text))]) => {
                kept_text(text).then(|| Value::Host(HostRef::copy_to_clipboard(text)))
            }
            (SHOW_CLASS, "(Lnet/minecraft/network/chat/Component;)V", [component]) => {
                HostRef::show_text(component).map(Value::Host)
            }
            _ => None,
        }
    }

    /// What a command sends for `message` when it is a literal without siblings whose whole style
    /// is modelled: its text alone, or with [`CommandText::component`] when it has a style.
    ///
    /// `None` for anything else, including a style read back from JSON and a hover text that can't
    /// be resolved. Nothing changes: the caller must then refuse the message, not send its text.
    pub fn styled_literal(&self, message: &Value) -> Option<CommandText> {
        let state = host_component::state_of(message, Some(&self.component_states))?;
        if !state.siblings.is_empty() || state.args.is_some() {
            return None;
        }
        let text = state.base.get("text")?;
        text.as_str()?;
        // Every other member must come from the style object, and the object's from it.
        let mut modelled = serde_json::Map::from_iter([("text".to_owned(), text.clone())]);
        if let Some(style) = &state.style {
            let codes = chat_handle(style, STYLE_CLASS)?.key().strip_prefix(STYLE)?;
            apply_style(&mut modelled, codes, true);
        }
        if modelled != state.base {
            return None;
        }
        CommandText::of(message, &self.component_states)
    }

    /// A component can remember an exact style object on both sides.
    /// Preserve the existing count for unsupported fields, erased keys
    /// and operations whose result needs an unknown prior style.
    pub(crate) fn typed_component_style(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        if !matches!(
            r.owner.as_str(),
            host_component::MUTABLE | "net/minecraft/network/chat/Component"
        ) || !host_component::is_component(receiver)
        {
            return None;
        }
        let current = || {
            let state = host_component::state_of(receiver, Some(&self.component_states))?;
            current_style(&state)
        };
        let style = match (r.name.as_str(), r.descriptor.as_str(), args) {
            ("getStyle", "()Lnet/minecraft/network/chat/Style;", []) => {
                return Some(Ok(current()?));
            }
            (
                name @ ("setStyle" | "withStyle"),
                "(Lnet/minecraft/network/chat/Style;)Lnet/minecraft/network/chat/MutableComponent;",
                [style],
            ) => {
                chat_handle(style, STYLE_CLASS)?;
                if name == "setStyle" {
                    style.clone()
                } else {
                    apply_to_style(style, &current()?)?
                }
            }
            _ => return None,
        };
        let codes = chat_handle(&style, STYLE_CLASS)?
            .key()
            .strip_prefix(STYLE)?;
        Some(
            host_component::change(
                &mut self.component_states,
                receiver,
                &crate::runtime::facade_text::argument,
                |state| {
                    apply_style(&mut state.base, codes, true);
                    state.style = Some(style.clone());
                },
            )
            .map(|()| receiver.clone()),
        )
    }
}

/// Shared static fields: ChatFormatting, the 16 named colours and Style.EMPTY.
pub(super) fn text_static(r: &MethodRef) -> Option<Value> {
    match (r.owner.as_str(), r.name.as_str()) {
        (FORMATTING, name) if format_named(name).is_some() => {
            Some(marker(format!("{FORMATTING_MARKER}{name}")))
        }
        (STYLE_CLASS, "EMPTY") if r.descriptor == STYLE_DESC => empty_style(),
        (COLOUR_CLASS, name) if r.descriptor == COLOUR_DESC => {
            let (_, code, Some(_)) = *format_named(name)? else {
                return None;
            };
            colour_value(Colour::Legacy(code))
        }
        _ => None,
    }
}

/// Static calls: `TextColor.fromRgb`, `TextColor.fromLegacyFormat`,
/// `ChatFormatting.getByName`/`getByCode`.
pub(super) fn text_invoke(r: &MethodRef, args: &[Value]) -> Option<Value> {
    match (r.owner.as_str(), r.name.as_str()) {
        ("net/minecraft/network/chat/TextColor", "parseColor") => {
            let text = expect_ref(args.first()?)?;
            let colour = if let Some(hex) = text.strip_prefix('#') {
                // TextColor.parseColor delegates to Integer.parseInt(hex, 16)
                // and accepts any spelling whose value fits 24 bits (including
                // leading zeroes), rather than requiring six digits.
                let significant = hex.trim_start_matches('0');
                let value = if hex.is_empty() {
                    None
                } else if significant.is_empty() {
                    Some(0)
                } else if significant.chars().all(|c| c.is_ascii_hexdigit()) {
                    u32::from_str_radix(significant, 16).ok()
                } else {
                    None
                };
                value.filter(|value| *value <= 0xff_ffff).map(Colour::Rgb)
            } else {
                Colour::from_text(text)
            };
            Some(marker(match colour {
                Some(colour) => format!("style-result/success/{}", colour.code()),
                None => "style-result/error".into(),
            }))
        }
        (COLOUR_CLASS, "fromRgb")
            if r.descriptor == "(I)Lnet/minecraft/network/chat/TextColor;" && args.len() == 1 =>
        {
            colour_value(Colour::Rgb(int_arg(args, 0)? as u32 & 0xff_ffff))
        }
        // A named colour's constant; null for a format (`BOLD`).
        (COLOUR_CLASS, "fromLegacyFormat")
            if r.descriptor
                == "(Lnet/minecraft/ChatFormatting;)Lnet/minecraft/network/chat/TextColor;"
                && args.len() == 1 =>
        {
            match Colour::parse(&format!("§{}", formatting_code(args.first()?)?)) {
                Some(colour) => colour_value(colour),
                None => Some(Value::Ref(None)),
            }
        }
        (FORMATTING, "getByName") => {
            let name = expect_ref(args.first()?)?.to_ascii_uppercase();
            Some(match format_named(&name) {
                Some((name, ..)) => marker(format!("{FORMATTING_MARKER}{name}")),
                None => Value::Ref(None),
            })
        }
        (FORMATTING, "getByCode") => {
            let code = char::from_u32(int_arg(args, 0)? as u32)?.to_ascii_lowercase();
            Some(match FORMATS.iter().find(|(_, c, _)| *c == code) {
                Some((name, ..)) => marker(format!("{FORMATTING_MARKER}{name}")),
                None => Value::Ref(None),
            })
        }
        _ => None,
    }
}

/// Instance calls on components, styles, text colours and formatting
/// constants; `None` when the receiver is none of them or the member is not
/// listed.
/// Instance calls on a component (`host_component.rs`): `withStyle`/`setStyle`
/// with a style object and `getStyle`. `withStyle(ChatFormatting)` and
/// `withColor(int)` are the interpreter's (`facade_text.rs`).
/// What a client style call on a component does.
pub(super) enum ComponentCall {
    /// Change the component's style in place to these codes (`replace`:
    /// `setStyle`), then answer the component itself.
    Restyle { codes: String, replace: bool },
    /// Answer the component's style as it is now ([`style_of`]).
    GetStyle,
    /// A style with a field the model does not keep (a click event...):
    /// applying it would drop the field, so the call is counted.
    Unknown,
}

/// The client style of a component's JSON style keys (its fields, in the
/// key's one order), as `getStyle()` answers it now.
pub(super) fn style_of(json: &serde_json::Value) -> Value {
    let mut style = Style {
        colour: json
            .get("color")
            .and_then(serde_json::Value::as_str)
            .and_then(Colour::from_text),
        ..Style::default()
    };
    for ((_, key), value) in FLAGS.iter().zip(&mut style.flags) {
        *value = json.get(*key).and_then(serde_json::Value::as_bool);
    }
    style.extra = [
        "click_event",
        "hover_event",
        "insertion",
        "font",
        "shadow_color",
    ]
    .iter()
    .any(|key| json.get(key).is_some());
    marker(format!("{STYLE}{}", style.codes()))
}

pub(super) fn component_call(r: &MethodRef, args: &[Value]) -> Option<ComponentCall> {
    match (r.name.as_str(), return_desc(&r.descriptor)) {
        (name @ ("withStyle" | "setStyle"), _) => {
            let [Value::Host(handle)] = args else {
                return None;
            };
            if handle.kind() != crate::runtime::HostKind::GameValue {
                return None;
            }
            let codes = handle.key().strip_prefix(STYLE)?;
            let style = Style::parse(codes)?;
            // This way keeps codes only, so an event would lose its object.
            if style.extra || style.is_rich() {
                return Some(ComponentCall::Unknown);
            }
            Some(ComponentCall::Restyle {
                codes: codes.to_owned(),
                replace: name == "setStyle",
            })
        }
        ("getStyle", _) => Some(ComponentCall::GetStyle),
        _ => None,
    }
}

/// A call on a style, a text colour or a `ChatFormatting` constant;
/// `receiver` is the object itself, which a `with…` that changes nothing
/// hands back (Java's `return this`).
pub(crate) fn runtime_call<H: Host>(
    runtime: &mut Runtime<'_, H>,
    receiver: Option<&Value>,
    r: &MethodRef,
    args: &[Value],
) -> Option<Result<Value, NativeError>> {
    if let Some(result) = receiver
        .and_then(crate::runtime::game_object::text)
        .and_then(|text| text.strip_prefix("style-result/"))
    {
        let (success, payload) = match result.strip_prefix("success/") {
            Some(code) => (true, Some(code)),
            None if result == "error" => (false, None),
            None => return None,
        };
        return Some(Ok(match (r.name.as_str(), r.descriptor.as_str()) {
            ("result", "()Ljava/util/Optional;") => {
                crate::runtime::host_optional::optional_wrap(match (payload, success) {
                    (Some(code), true) => marker(format!("{TEXT_COLOR}{code}")),
                    _ => Value::Ref(None),
                })
            }
            ("isError", "()Z") => flag(!success),
            _ => return None,
        }));
    }
    if r.owner != "net/minecraft/network/chat/Style"
        || r.name != "applyFormats"
        || r.descriptor != "([Lnet/minecraft/ChatFormatting;)Lnet/minecraft/network/chat/Style;"
    {
        return None;
    }
    let receiver = receiver?;
    let [array] = args else { return None };
    let formats = runtime.array(array).ok()?;
    Some(match apply_formats(receiver, &formats) {
        Some(value) => Ok(value),
        None => Err(NativeError::UnknownHostCall(r.clone())),
    })
}

pub(super) fn apply_formats(receiver: &Value, formats: &[Value]) -> Option<Value> {
    let codes = crate::runtime::game_object::text(receiver)?.strip_prefix(STYLE)?;
    let mut style = Style::parse(codes)?;
    for value in formats {
        style = style.apply(formatting_code(value)?, false)?;
        if style == Style::default() {
            break;
        }
    }
    if formats.is_empty() && !style.is_rich() {
        // No evidence for the identity of the empty varargs result.
        return Some(marker(format!("{STYLE}{}", style.codes())));
    }
    built_style(receiver, style, objects_of(receiver))
}

/// `withClickEvent`, `withHoverEvent` or `withInsertion` on a proven style: its
/// fields with `arg` set, or cleared for `null`, and the event in `objects`.
/// Unchanged fields when Java returns `this` (`Objects.equals(old, new)`).
fn with_rich_field(
    style: &Style,
    objects: &mut StyleObjects,
    r: &MethodRef,
    arg: &Value,
) -> Option<Style> {
    let mut next = style.clone();
    match (r.name.as_str(), r.descriptor.as_str(), arg) {
        (
            "withClickEvent",
            "(Lnet/minecraft/network/chat/ClickEvent;)Lnet/minecraft/network/chat/Style;",
            _,
        ) => match arg {
            Value::Ref(None) => next.click = None,
            Value::Host(event) => {
                next.click = Some(event.copied_text()?.to_owned());
                // An equal event leaves the style as it is, with its old one.
                if next.click != style.click {
                    objects.click = Some(event.clone());
                }
            }
            _ => return None,
        },
        (
            "withHoverEvent",
            "(Lnet/minecraft/network/chat/HoverEvent;)Lnet/minecraft/network/chat/Style;",
            _,
        ) => match arg {
            Value::Ref(None) => next.hover = None,
            Value::Host(event) => {
                next.hover = Some(event.hover_marker()?.to_owned());
                if next.hover != style.hover {
                    // Java compares the two components as they are now, and
                    // keeps the old event when they are equal.
                    if style.hover.is_some() {
                        return None;
                    }
                    objects.hover = Some(event.clone());
                }
            }
            _ => return None,
        },
        (
            "withInsertion",
            "(Ljava/lang/String;)Lnet/minecraft/network/chat/Style;",
            Value::Ref(text),
        ) => {
            if text.as_deref().is_some_and(|text| !kept_text(text)) {
                return None;
            }
            next.insertion = text.clone();
        }
        _ => return None,
    }
    Some(next)
}

pub(super) fn text_call(
    object: &str,
    receiver: &Value,
    r: &MethodRef,
    args: &[Value],
) -> Option<Value> {
    let name = r.name.as_str();
    let returns = return_desc(&r.descriptor);
    if let Some(codes) = object.strip_prefix(STYLE) {
        let style = Style::parse(codes)?;
        let proven = chat_handle(receiver, STYLE_CLASS);
        let mut objects = objects_of(receiver);
        if proven.is_some_and(|h| r.owner != STYLE_CLASS || h.key() != object) {
            return None;
        }
        // Its key still spells an event, but not the object.
        if proven.is_none() && style.is_rich() {
            return None;
        }
        if returns == STYLE_DESC && args.len() != 1 {
            return None;
        }
        let setter = [
            "withBold",
            "withItalic",
            "withUnderlined",
            "withStrikethrough",
            "withObfuscated",
        ]
        .iter()
        .position(|setter| *setter == name);
        let next = match (name, returns) {
            ("isEmpty", "Z") => return Some(flag(codes.is_empty())),
            ("getColor", COLOUR_DESC) if args.is_empty() => {
                if proven.is_some() {
                    return Some(objects.colour.map_or(Value::Ref(None), Value::Host));
                }
                return Some(style.colour.map_or(Value::Ref(None), |colour| {
                    marker(format!("{TEXT_COLOR}{}", colour.code()))
                }));
            }
            ("getShadowColor", _) => {
                // A style without an unsupported field has no shadow color;
                // a shadow-bearing style is counted because its field is not
                // represented separately in the handle key.
                if style.extra {
                    return None;
                }
                return Some(Value::Ref(None));
            }
            ("isBold" | "isItalic" | "isUnderlined" | "isStrikethrough" | "isObfuscated", "Z") => {
                let at = match name {
                    "isBold" => 0,
                    "isItalic" => 1,
                    "isUnderlined" => 2,
                    "isStrikethrough" => 3,
                    _ => 4,
                };
                return Some(flag(style.flags[at] == Some(true)));
            }
            ("getClickEvent" | "getHoverEvent" | "getInsertion", _) => {
                if style.extra {
                    return None;
                }
                let held = match name {
                    "getClickEvent" => objects.click.map(Value::Host),
                    "getHoverEvent" => objects.hover.map(Value::Host),
                    _ => style.insertion.map(|text| Value::Ref(Some(text))),
                };
                return Some(held.unwrap_or(Value::Ref(None)));
            }
            ("withColor", STYLE_DESC) => {
                let arg = args.first()?;
                let colour = match (r.descriptor.as_str(), arg) {
                    ("(I)Lnet/minecraft/network/chat/Style;", Value::Int(rgb)) => {
                        let value = Colour::Rgb(*rgb as u32 & 0xff_ffff);
                        objects.colour = Some(HostRef::text_colour(value)?);
                        Some(value)
                    }
                    (
                        "(Lnet/minecraft/network/chat/TextColor;)Lnet/minecraft/network/chat/Style;",
                        Value::Ref(None),
                    ) => None,
                    (
                        "(Lnet/minecraft/network/chat/TextColor;)Lnet/minecraft/network/chat/Style;",
                        Value::Host(handle),
                    ) => {
                        let code = handle.key().strip_prefix(TEXT_COLOR)?;
                        let colour = Colour::parse(code)?;
                        if handle.kind() != crate::runtime::HostKind::GameValue || colour.code() != code {
                            return None;
                        }
                        if chat_handle(arg, COLOUR_CLASS).is_none() {
                            // parseColor and other decoded values have fields
                            // but lack an evidenced construction. Keep that
                            // limitation on the result, including a no-op.
                            if style.is_rich() {
                                return None;
                            }
                            let fields = if style.colour.map(Colour::value) == Some(colour.value())
                            {
                                style
                            } else {
                                Style {
                                    colour: Some(colour),
                                    ..style
                                }
                            };
                            return Some(marker(format!("{STYLE}{}", fields.codes())));
                        }
                        objects.colour = Some(handle.clone());
                        Some(colour)
                    }
                    ("(Lnet/minecraft/ChatFormatting;)Lnet/minecraft/network/chat/Style;", _) => {
                        Colour::parse(&format!("§{}", formatting_code(arg)?))
                    }
                    _ => return None,
                };
                if colour.map(Colour::value) == style.colour.map(Colour::value) {
                    return Some(receiver.clone());
                }
                Style {
                    colour,
                    ..style.clone()
                }
            }
            ("withClickEvent" | "withHoverEvent" | "withInsertion" | "withFont", _) => {
                let arg = args.first()?;
                let unset = match name {
                    "withClickEvent" => style.click.is_none(),
                    "withHoverEvent" => style.hover.is_none(),
                    "withInsertion" => style.insertion.is_none(),
                    _ => true,
                };
                if *arg == Value::Ref(None) && unset && !style.extra {
                    return Some(receiver.clone());
                }
                proven?;
                with_rich_field(&style, &mut objects, r, arg)?
            }
            ("applyFormat" | "applyLegacyFormat", STYLE_DESC)
                if r.descriptor
                    == "(Lnet/minecraft/ChatFormatting;)Lnet/minecraft/network/chat/Style;" =>
            {
                let code = formatting_code(args.first()?)?;
                style.clone().apply(code, name == "applyLegacyFormat")?
            }
            ("applyTo", STYLE_DESC)
                if r.descriptor
                    == "(Lnet/minecraft/network/chat/Style;)Lnet/minecraft/network/chat/Style;" =>
            {
                return apply_to_style(receiver, args.first()?);
            }
            (_, STYLE_DESC)
                if r.descriptor == "(Ljava/lang/Boolean;)Lnet/minecraft/network/chat/Style;" =>
            {
                let mut next = style.clone();
                next.flags[setter?] = boolean_arg(args.first()?)?;
                next
            }
            _ => return None,
        };
        if next == style && name.starts_with("with") {
            return Some(receiver.clone());
        }
        return built_style(receiver, next, objects);
    }
    if let Some(event) =
        chat_handle(receiver, COPY_CLASS).or_else(|| chat_handle(receiver, SHOW_CLASS))
    {
        return match (name, r.descriptor.as_str()) {
            ("value", "()Ljava/lang/String;") => {
                Some(Value::Ref(Some(event.copied_text()?.to_owned())))
            }
            ("value", "()Lnet/minecraft/network/chat/Component;") => {
                event.hover_component().cloned()
            }
            _ => None,
        };
    }
    if let Some(code) = object.strip_prefix(TEXT_COLOR) {
        return match (name, returns) {
            ("getValue", "I") => Some(Value::Int(Colour::parse(code)?.value() as i32)),
            ("serialize" | "toString", _) => Some(Value::Ref(Some(Colour::parse(code)?.text()))),
            _ => None,
        };
    }
    let format = object
        .strip_prefix(FORMATTING_MARKER)
        .and_then(format_named)?;
    let (fname, code, colour) = *format;
    match (name, returns) {
        ("toString", _) => Some(marker(format!("§{code}"))),
        ("getChar", "C") => Some(Value::Int(code as i32)),
        ("getName" | "getSerializedName", _) => Some(marker(fname.to_ascii_lowercase())),
        ("isColor", "Z") => Some(flag(colour.is_some())),
        ("isFormat", "Z") => Some(flag(colour.is_none() && code != 'r')),
        // A boxed `Integer`, null for a format.
        ("getColor", _) => Some(match colour {
            Some(rgb) => Value::Boxed(crate::runtime::Boxed::Integer(rgb as i32)),
            None => Value::Ref(None),
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn method(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    fn chat(value: &Value) -> &HostRef {
        let Value::Host(handle) = value else {
            panic!("expected a chat handle")
        };
        assert!(handle.chat_value_class().is_some());
        handle
    }

    #[test]
    fn named_text_colours_share_legacy_constants_on_the_server() {
        let mut host = crate::runtime::StdHost::new().with_environment_type("SERVER");
        let factory = method(
            COLOUR_CLASS,
            "fromLegacyFormat",
            "(Lnet/minecraft/ChatFormatting;)Lnet/minecraft/network/chat/TextColor;",
        );
        let get = method(COLOUR_CLASS, "getValue", "()I");
        for &(name, _, rgb) in FORMATS {
            let field = method(COLOUR_CLASS, name, COLOUR_DESC);
            let formatting = host
                .get_static(&method(FORMATTING, name, "Lnet/minecraft/ChatFormatting;"))
                .unwrap();
            let result = host.invoke(&factory, &[formatting]).unwrap();
            let Some(rgb) = rgb else {
                assert_eq!(text_static(&field), None);
                assert_eq!(result, Value::Ref(None));
                continue;
            };
            let colour = host.get_static(&field).unwrap();
            let handle = chat(&colour);
            assert_eq!(handle.class(), Some(COLOUR_CLASS));
            assert!(handle.canonical() && host.is_strongly_reachable_handle(handle));
            assert_eq!(handle.same_object(chat(&result)), Some(true));
            assert_eq!(
                host.invoke_instance(&get, &colour, &[]).unwrap(),
                Value::Int(rgb as i32)
            );
            let stripped = HostRef::new(crate::runtime::HostKind::GameValue, handle.key());
            assert_eq!(stripped.chat_value_class(), None);
            assert!(!host.is_strongly_reachable_handle(&stripped));
        }
        assert!(host.unknown_host_calls().is_empty());
        assert_eq!(
            text_static(&method(COLOUR_CLASS, "black", COLOUR_DESC)),
            None
        );
        assert_eq!(text_static(&method(COLOUR_CLASS, "BLACK", "I")), None);
        assert_eq!(
            text_static(&method(COLOUR_CLASS, "CODEC", COLOUR_DESC)),
            None
        );
        assert_eq!(
            text_static(&method(STYLE_CLASS, "EMPTY", COLOUR_DESC)),
            None
        );
    }

    #[test]
    fn typed_chat_builders_preserve_objects_and_distinguish_equal_constructions() {
        let host = crate::runtime::StdHost::new();
        let empty = text_static(&method(STYLE_CLASS, "EMPTY", STYLE_DESC)).unwrap();
        let gold = text_static(&method(COLOUR_CLASS, "GOLD", COLOUR_DESC)).unwrap();
        let rgb = || {
            text_invoke(
                &method(
                    COLOUR_CLASS,
                    "fromRgb",
                    "(I)Lnet/minecraft/network/chat/TextColor;",
                ),
                &[Value::Int(0xffaa00)],
            )
            .unwrap()
        };
        let rgb1 = rgb();
        let rgb2 = rgb();
        let build = |style: &Value, name: &str, param: &str, value: &Value| {
            text_call(
                chat(style).key(),
                style,
                &method(STYLE_CLASS, name, &format!("({param}){STYLE_DESC}")),
                std::slice::from_ref(value),
            )
            .unwrap()
        };
        let flag = Value::Boxed(crate::runtime::Boxed::Boolean(true));
        let bold = |style: &Value| build(style, "withBold", "Ljava/lang/Boolean;", &flag);
        let b1 = bold(&empty);
        let b2 = bold(&empty);
        let colour = |style: &Value, arg: &Value| build(style, "withColor", COLOUR_DESC, arg);
        let styled = colour(&empty, &rgb1);
        let inherited = build(&b1, "applyTo", STYLE_DESC, &styled);
        assert!(host.is_strongly_reachable_handle(chat(&empty)));
        for v in [&rgb1, &b1, &styled, &inherited] {
            let h = chat(v);
            assert!(!host.is_strongly_reachable_handle(h));
            assert_eq!(h.same_object(&h.clone()), Some(true));
            let stripped = HostRef::new(crate::runtime::HostKind::GameValue, h.key());
            assert_eq!(stripped.class(), None);
            assert_eq!(stripped.same_object(h), None);
        }
        for (left, right) in [(&rgb1, &rgb2), (&b1, &b2), (&inherited, &bold(&styled))] {
            assert_eq!(left, right);
            assert_eq!(chat(left).same_object(chat(right)), Some(false));
        }
        for (left, right) in [
            (&b1, bold(&b1)),
            (&b1, build(&empty, "applyTo", STYLE_DESC, &b1)),
            (&b1, build(&b1, "applyTo", STYLE_DESC, &empty)),
            (
                &empty,
                build(&b1, "withBold", "Ljava/lang/Boolean;", &Value::Ref(None)),
            ),
            (&empty, colour(&styled, &Value::Ref(None))),
            (&styled, colour(&styled, &rgb2)),
            (&styled, colour(&styled, &gold)),
        ] {
            assert_eq!(chat(left).same_object(chat(&right)), Some(true));
        }
        for style in [&styled, &bold(&styled), &inherited] {
            let returned = text_call(
                chat(style).key(),
                style,
                &method(
                    STYLE_CLASS,
                    "getColor",
                    "()Lnet/minecraft/network/chat/TextColor;",
                ),
                &[],
            )
            .unwrap();
            assert_eq!(chat(&returned).same_object(chat(&rgb1)), Some(true));
            assert_eq!(chat(&returned).same_object(chat(&rgb2)), Some(false));
        }
        let reset = apply_formats(
            &styled,
            &[
                marker("enum/net/minecraft/ChatFormatting/RESET"),
                marker("enum/net/minecraft/ChatFormatting/RED"),
            ],
        )
        .unwrap();
        assert_eq!(chat(&reset).same_object(chat(&empty)), Some(true));
        let reconstructed = style_of(&serde_json::json!({"bold":true}));
        assert_eq!(reconstructed, b1);
        assert_eq!(chat_handle(&reconstructed, STYLE_CLASS), None);
        let decoded_colour = marker("client/text-color/§#00000a");
        let decoded_style = colour(&empty, &decoded_colour);
        assert_eq!(chat_handle(&decoded_style, STYLE_CLASS), None);
        let recovered = text_call(
            &format!("{STYLE}§#00000a"),
            &decoded_style,
            &method(
                STYLE_CLASS,
                "getColor",
                "()Lnet/minecraft/network/chat/TextColor;",
            ),
            &[],
        )
        .unwrap();
        assert_eq!(recovered, decoded_colour);
        assert_eq!(chat_handle(&recovered, COLOUR_CLASS), None);
        let inherited = build(
            &b1,
            "applyTo",
            STYLE_DESC,
            &style_of(&serde_json::json!({"italic":true})),
        );
        assert_eq!(inherited, marker(format!("{STYLE}§l§o")));
        assert_eq!(chat_handle(&inherited, STYLE_CLASS), None);
        for bad in [
            Value::Ref(Some(chat(&rgb1).key().into())),
            marker("client/text-color/§l"),
            marker("client/text-color/§#FFAA00"),
        ] {
            assert_eq!(
                text_call(
                    STYLE,
                    &empty,
                    &method(
                        STYLE_CLASS,
                        "withColor",
                        "(Lnet/minecraft/network/chat/TextColor;)Lnet/minecraft/network/chat/Style;",
                    ),
                    &[bad]
                ),
                None
            );
        }
    }

    #[test]
    fn legacy_component_updates_preserve_colour_identity_and_json() {
        let mut state = ComponentState::default();
        component_rgb(&mut state, 0x123456).unwrap();
        let initial = current_style(&state).unwrap();
        let colour = chat(&initial).style_colour().unwrap();
        let bold = marker(format!("{FORMATTING_MARKER}BOLD"));
        component_formats(&mut state, &[bold]).unwrap();
        let styled = current_style(&state).unwrap();
        assert_eq!(
            chat(&styled).style_colour().unwrap().same_object(colour),
            Some(true)
        );
        assert_eq!(state.base["bold"], true);
        component_rgb(&mut state, 0x123456).unwrap();
        assert_eq!(
            chat(&current_style(&state).unwrap()).same_object(chat(&styled)),
            Some(true)
        );
        let gold = marker(format!("{FORMATTING_MARKER}GOLD"));
        component_formats(&mut state, std::slice::from_ref(&gold)).unwrap();
        let named = current_style(&state).unwrap();
        component_rgb(&mut state, 0xffaa00).unwrap();
        assert_eq!(
            chat(&current_style(&state).unwrap()).same_object(chat(&named)),
            Some(true)
        );
        assert_eq!(state.base["color"], "gold");
        component_formats(
            &mut state,
            &[marker(format!("{FORMATTING_MARKER}RESET")), gold],
        )
        .unwrap();
        assert!(state.base.is_empty());
        assert_eq!(chat(&current_style(&state).unwrap()).key(), STYLE);
        state.style = None;
        state.base.insert("bold".into(), true.into());
        assert_eq!(component_rgb(&mut state, 0x123456), None);
        assert_eq!(current_style(&state), None);
    }

    #[test]
    fn a_style_object_styles_a_component_as_vanilla_json() {
        let with_color = method(
            "net/minecraft/network/chat/Style",
            "withColor",
            "(I)Lnet/minecraft/network/chat/Style;",
        );
        let empty = marker(STYLE);
        let style = text_call(STYLE, &empty, &with_color, &[Value::Int(0x33ebff)]).unwrap();
        assert_eq!(style, marker("client/style/§#33ebff"));
        let bold = text_call(
            crate::runtime::game_object::text(&style).unwrap(),
            &style,
            &method(
                "net/minecraft/network/chat/Style",
                "withBold",
                "(Ljava/lang/Boolean;)Lnet/minecraft/network/chat/Style;",
            ),
            &[Value::Boxed(crate::runtime::Boxed::Boolean(true))],
        )
        .unwrap();
        let with_style = method(
            "net/minecraft/network/chat/MutableComponent",
            "withStyle",
            "(Lnet/minecraft/network/chat/Style;)Lnet/minecraft/network/chat/MutableComponent;",
        );
        let Some(ComponentCall::Restyle { codes, replace }) = component_call(&with_style, &[bold])
        else {
            panic!("not a restyle")
        };
        let mut object = serde_json::Map::from_iter([("text".to_owned(), "Day 3".into())]);
        apply_style(&mut object, &codes, replace);
        assert_eq!(
            serde_json::Value::Object(object),
            serde_json::json!({"text": "Day 3", "color": "#33EBFF", "bold": true})
        );
        // `ChatFormatting.GOLD + "x"` concatenates its code.
        let gold = text_static(&method(
            FORMATTING,
            "GOLD",
            "Lnet/minecraft/ChatFormatting;",
        ))
        .unwrap();
        let to_string = method(FORMATTING, "toString", "()Ljava/lang/String;");
        assert_eq!(
            text_call(expect_ref(&gold).unwrap(), &gold, &to_string, &[]),
            Some(marker("§6"))
        );
    }

    /// `getStyle()` is the component's style now: what `withStyle` set, in one order however it
    /// was built, the empty style before any, and a counted one with a field the model lacks.
    #[test]
    fn style_builders_keep_identity_and_apply_fields() {
        let empty = marker(STYLE);
        let bold = method(
            "net/minecraft/network/chat/Style",
            "withBold",
            "(Ljava/lang/Boolean;)Lnet/minecraft/network/chat/Style;",
        );
        assert_eq!(
            text_call(
                crate::runtime::game_object::text(&empty).unwrap(),
                &empty,
                &bold,
                &[Value::Ref(None)]
            ),
            Some(empty.clone())
        );
        let color = method(
            "net/minecraft/network/chat/Style",
            "withColor",
            "(I)Lnet/minecraft/network/chat/Style;",
        );
        let colored = text_call(
            crate::runtime::game_object::text(&empty).unwrap(),
            &empty,
            &color,
            &[Value::Int(0x123456)],
        )
        .unwrap();
        let get_color = method(
            "net/minecraft/network/chat/Style",
            "getColor",
            "()Lnet/minecraft/network/chat/TextColor;",
        );
        assert_eq!(
            text_call(
                crate::runtime::game_object::text(&colored).unwrap(),
                &colored,
                &get_color,
                &[]
            ),
            Some(marker("client/text-color/§#123456"))
        );
        let apply_to = method(
            "net/minecraft/network/chat/Style",
            "applyTo",
            "(Lnet/minecraft/network/chat/Style;)Lnet/minecraft/network/chat/Style;",
        );
        assert_eq!(
            text_call(
                crate::runtime::game_object::text(&empty).unwrap(),
                &empty,
                &apply_to,
                std::slice::from_ref(&colored),
            ),
            Some(colored)
        );
        assert_eq!(
            apply_formats(
                &empty,
                &[
                    marker("enum/net/minecraft/ChatFormatting/BOLD"),
                    marker("enum/net/minecraft/ChatFormatting/RED"),
                ],
            ),
            Some(marker("client/style/§c§l"))
        );
    }

    #[test]
    fn text_color_parse_color_returns_a_result_handle() {
        let parse = method(
            "net/minecraft/network/chat/TextColor",
            "parseColor",
            "(Ljava/lang/String;)Lcom/mojang/serialization/DataResult;",
        );
        assert_eq!(
            text_invoke(&parse, &[Value::Ref(Some("#123456".into()))]),
            Some(marker("style-result/success/§#123456"))
        );
        assert_eq!(
            text_invoke(&parse, &[Value::Ref(Some("missing".into()))]),
            Some(marker("style-result/error"))
        );
    }

    #[test]
    fn a_component_style_is_its_current_style() {
        let plain = serde_json::json!({"text": "a"});
        assert_eq!(style_of(&plain), marker(STYLE));
        let styled = serde_json::json!({"text": "a", "bold": true, "color": "dark_red"});
        assert_eq!(style_of(&styled), marker(format!("{STYLE}§4§l")));
        let rgb = serde_json::json!({"text": "a", "color": "#33EBFF", "italic": false});
        assert_eq!(style_of(&rgb), marker(format!("{STYLE}§#33ebff§!o")));
        let click = serde_json::json!({"text": "a", "insertion": "x"});
        assert_eq!(style_of(&click), marker(format!("{STYLE}§?")));
    }

    const COPY_JSON: &str = r#"{"text":"42","click_event":{"action":"copy_to_clipboard","value":"42"},"hover_event":{"action":"show_text","value":{"translate":"chat.copy.click"}},"insertion":"42"}"#;
    const CLICK_DESC: &str =
        "(Lnet/minecraft/network/chat/ClickEvent;)Lnet/minecraft/network/chat/Style;";
    const HOVER_DESC: &str =
        "(Lnet/minecraft/network/chat/HoverEvent;)Lnet/minecraft/network/chat/Style;";
    const INSERT_DESC: &str = "(Ljava/lang/String;)Lnet/minecraft/network/chat/Style;";
    const MERGE_DESC: &str =
        "(Lnet/minecraft/network/chat/Style;)Lnet/minecraft/network/chat/Style;";
    const NULL: Value = Value::Ref(None);

    fn string(text: &str) -> Value {
        Value::Ref(Some(text.to_owned()))
    }

    fn empty() -> Value {
        text_static(&method(STYLE_CLASS, "EMPTY", STYLE_DESC)).unwrap()
    }

    /// One call on a style, or `None` when it is refused.
    fn on(style: &Value, name: &str, descriptor: &str, args: &[Value]) -> Option<Value> {
        text_call(
            chat(style).key(),
            style,
            &method(STYLE_CLASS, name, descriptor),
            args,
        )
    }

    fn with(style: &Value, name: &str, descriptor: &str, arg: &Value) -> Value {
        on(style, name, descriptor, std::slice::from_ref(arg)).unwrap()
    }

    fn same(a: &Value, b: &Value) -> bool {
        chat(a).same_object(chat(b)) == Some(true)
    }

    fn copies(host: &crate::runtime::StdHost, text: &str) -> Value {
        let init = method(COPY_CLASS, "<init>", "(Ljava/lang/String;)V");
        host.chat_event(&init, &[string(text)]).unwrap()
    }

    fn shows(host: &crate::runtime::StdHost, component: &Value) -> Value {
        let init = method(
            SHOW_CLASS,
            "<init>",
            "(Lnet/minecraft/network/chat/Component;)V",
        );
        host.chat_event(&init, std::slice::from_ref(component))
            .unwrap()
    }

    fn append(host: &mut crate::runtime::StdHost, parent: &Value, child: Value) {
        host_component::change(
            &mut host.component_states,
            parent,
            &crate::runtime::facade_text::argument,
            |state| state.siblings.push(child),
        )
        .unwrap();
    }

    fn set_style(host: &mut crate::runtime::StdHost, component: &Value, style: &Value) {
        let set = method(
            host_component::MUTABLE,
            "setStyle",
            "(Lnet/minecraft/network/chat/Style;)Lnet/minecraft/network/chat/MutableComponent;",
        );
        let answer = host
            .invoke_instance(&set, component, std::slice::from_ref(style))
            .unwrap();
        assert_eq!(&answer, component);
    }

    fn get_style(host: &mut crate::runtime::StdHost, component: &Value) -> Value {
        let get = method(
            host_component::MUTABLE,
            "getStyle",
            &format!("(){STYLE_DESC}"),
        );
        host.invoke_instance(&get, component, &[]).unwrap()
    }

    /// What Kiwi's `KUtil.clickToCopy` does inside `withStyle(UnaryOperator)`, call by call.
    fn click_to_copy(host: &mut crate::runtime::StdHost, component: &Value, hover: &Value, text: &str) {
        let mut style = get_style(host, component);
        for (name, descriptor, arg) in [
            ("withClickEvent", CLICK_DESC, copies(host, text)),
            ("withHoverEvent", HOVER_DESC, shows(host, hover)),
            ("withInsertion", INSERT_DESC, string(text)),
        ] {
            let call = method(STYLE_CLASS, name, descriptor);
            style = host.invoke_instance(&call, &style, &[arg]).unwrap();
        }
        set_style(host, component, &style);
        assert!(same(&get_style(host, component), &style));
    }

    #[test]
    fn kiwis_copy_text_is_vanillas_json() {
        let mut host = crate::runtime::StdHost::new().with_environment_type("SERVER");
        let message = host_component::literal("42");
        let plain = host.styled_literal(&message).unwrap();
        assert_eq!((plain.text.as_str(), plain.component), ("42", None));

        let hover = host_component::translatable("chat.copy.click");
        click_to_copy(&mut host, &message, &hover, "42");
        let sent = host.styled_literal(&message).unwrap();
        assert_eq!((sent.text.as_str(), sent.translate), ("42", false));
        assert_eq!(sent.component.as_deref(), Some(COPY_JSON));

        // The codec's own text has an order this model doesn't know, so there is none.
        assert_eq!(host.component_json(&message), None);
        assert!(host.unknown_host_calls().is_empty());
    }

    /// `ShowText` holds the component, so a later change shows, also through a copy and as a
    /// sibling's or an argument's hover. One that shows itself never resolves.
    #[test]
    fn a_hover_text_is_read_when_the_message_is() {
        let mut host = crate::runtime::StdHost::new();
        let message = host_component::literal("42");
        let hover = host_component::literal("a");
        click_to_copy(&mut host, &message, &hover, "42");
        let copy = host_component::copy(Some(&mut host.component_states), &message, false).unwrap();
        let plain = host_component::copy(Some(&mut host.component_states), &message, true).unwrap();
        append(&mut host, &hover, host_component::literal("b"));
        let read = |host: &crate::runtime::StdHost, value: &Value| {
            crate::runtime::facade_text::json_now(value, Some(&host.component_states))
        };
        let shown = serde_json::json!({"text": "a", "extra": [{"text": "b"}]});
        for value in [&message, &copy] {
            let json = read(&host, value).unwrap();
            assert_eq!(json["hover_event"]["value"], shown);
            assert_eq!(json["hover_event"]["action"], "show_text");
        }
        assert_eq!(read(&host, &plain), Some(serde_json::json!({"text": "42"})));

        let parent = host_component::literal("p");
        append(&mut host, &parent, message.clone());
        let json = read(&host, &parent).unwrap();
        assert_eq!(json["extra"][0]["hover_event"]["value"], shown);
        assert!(host.styled_literal(&parent).is_none());

        append(&mut host, &hover, message.clone());
        assert_eq!(read(&host, &message), None);
        assert!(host.styled_literal(&message).is_none());
    }

    /// The hover's component is reachable only through the style.
    #[test]
    fn a_hover_text_lives_as_long_as_its_message() {
        let mut host = crate::runtime::StdHost::new();
        let message = host_component::literal("42");
        {
            let hover = host_component::literal("a");
            append(&mut host, &hover, host_component::literal("b"));
            click_to_copy(&mut host, &message, &hover, "42");
        }
        std::sync::Arc::make_mut(&mut host.persistent_static_fields)
            .insert("demo/Main.TEXT".into(), message.clone());
        let mut heap = crate::runtime::heap::JavaHeap::default();
        crate::runtime::heap::collect(&mut heap, &mut host, &[]);
        let json = crate::runtime::facade_text::json_now(&message, Some(&host.component_states)).unwrap();
        assert_eq!(
            json["hover_event"]["value"],
            serde_json::json!({"text": "a", "extra": [{"text": "b"}]})
        );
    }

    #[test]
    fn events_keep_their_identity_through_every_builder() {
        let host = crate::runtime::StdHost::new();
        let (click, equal, other) = (copies(&host, "42"), copies(&host, "42"), copies(&host, "7"));
        let hover = shows(&host, &host_component::translatable("chat.copy.click"));
        assert_eq!(chat(&click).class(), Some(COPY_CLASS));
        assert_eq!(chat(&hover).class(), Some(SHOW_CLASS));
        assert_eq!(chat(&click).same_object(chat(&equal)), Some(false));

        let clicked = with(&empty(), "withClickEvent", CLICK_DESC, &click);
        let get_click = "()Lnet/minecraft/network/chat/ClickEvent;";
        let get_hover = "()Lnet/minecraft/network/chat/HoverEvent;";
        let get_text = "()Ljava/lang/String;";
        let clicks = |style: &Value| on(style, "getClickEvent", get_click, &[]).unwrap();
        assert!(same(&clicks(&clicked), &click));
        assert_eq!(on(&clicked, "getHoverEvent", get_hover, &[]), Some(NULL));
        assert_eq!(on(&clicked, "getInsertion", get_text, &[]), Some(NULL));
        assert_eq!(on(&clicked, "isEmpty", "()Z", &[]), Some(flag(false)));

        // `Objects.equals(old, new)`: the same style, with its first event.
        let again = with(&clicked, "withClickEvent", CLICK_DESC, &equal);
        assert!(same(&again, &clicked) && same(&clicks(&again), &click));
        let replaced = with(&clicked, "withClickEvent", CLICK_DESC, &other);
        assert!(same(&clicks(&replaced), &other));
        // Cleared again, it is `Style.EMPTY` itself.
        let cleared = with(&clicked, "withClickEvent", CLICK_DESC, &NULL);
        assert!(same(&cleared, &empty()));

        let hovered = with(&clicked, "withHoverEvent", HOVER_DESC, &hover);
        let full = with(&hovered, "withInsertion", INSERT_DESC, &string("§l%"));
        let gold = marker(format!("{FORMATTING_MARKER}GOLD"));
        let bold = marker(format!("{FORMATTING_MARKER}BOLD"));
        let formats = apply_formats(&full, &[gold.clone(), bold.clone()]).unwrap();
        let format = format!("(Lnet/minecraft/ChatFormatting;){STYLE_DESC}");
        for style in [
            with(
                &full,
                "withColor",
                &format!("(I){STYLE_DESC}"),
                &Value::Int(1),
            ),
            with(&full, "applyFormat", &format, &bold),
            with(&full, "applyLegacyFormat", &format, &gold),
            formats,
            apply_formats(&full, &[]).unwrap(),
        ] {
            assert!(!same(&style, &full));
            assert!(same(&clicks(&style), &click));
            let kept = on(&style, "getHoverEvent", get_hover, &[]).unwrap();
            assert!(same(&kept, &hover));
            assert_eq!(
                on(&style, "getInsertion", get_text, &[]),
                Some(string("§l%"))
            );
        }
        let reset = marker(format!("{FORMATTING_MARKER}RESET"));
        assert!(same(
            &apply_formats(&full, &[gold, reset]).unwrap(),
            &empty()
        ));
    }

    /// `Style.applyTo` takes each unset field, and its object, from the parent.
    #[test]
    fn merging_styles_takes_each_event_from_its_owner() {
        let mut host = crate::runtime::StdHost::new();
        let (mine, theirs) = (copies(&host, "mine"), copies(&host, "theirs"));
        let hover = shows(&host, &host_component::literal("tip"));
        let child = with(&empty(), "withClickEvent", CLICK_DESC, &mine);
        let parent = with(&empty(), "withClickEvent", CLICK_DESC, &theirs);
        let parent = with(&parent, "withHoverEvent", HOVER_DESC, &hover);
        let parent = with(&parent, "withInsertion", INSERT_DESC, &string(""));
        let merged = with(&child, "applyTo", MERGE_DESC, &parent);
        let objects = objects_of(&merged);
        assert!(same(&Value::Host(objects.click.unwrap()), &mine));
        assert!(same(&Value::Host(objects.hover.unwrap()), &hover));
        assert!(same(
            &with(&empty(), "applyTo", MERGE_DESC, &parent),
            &parent
        ));
        assert!(same(
            &with(&parent, "applyTo", MERGE_DESC, &empty()),
            &parent
        ));

        // `withStyle(Style)` merges over the component's own style, `setStyle` replaces it.
        let message = host_component::literal("x");
        set_style(&mut host, &message, &parent);
        let with_style = method(
            host_component::MUTABLE,
            "withStyle",
            "(Lnet/minecraft/network/chat/Style;)Lnet/minecraft/network/chat/MutableComponent;",
        );
        host.invoke_instance(&with_style, &message, &[child])
            .unwrap();
        let sent = host.styled_literal(&message).unwrap().component.unwrap();
        assert_eq!(
            sent,
            r#"{"text":"x","click_event":{"action":"copy_to_clipboard","value":"mine"},"hover_event":{"action":"show_text","value":{"text":"tip"}},"insertion":""}"#
        );
        set_style(&mut host, &message, &empty());
        assert_eq!(host.styled_literal(&message).unwrap().component, None);
    }

    #[test]
    fn what_the_model_cannot_keep_is_refused() {
        let mut host = crate::runtime::StdHost::new();
        let tip = host_component::literal("tip");
        let string_init = "(Ljava/lang/String;)V";
        let long = string(&"x".repeat(host_component::MAX_JSON_BYTES + 1));
        for (owner, name, descriptor, arg) in [
            (COPY_CLASS, "<init>", string_init, NULL),
            (COPY_CLASS, "<init>", string_init, tip.clone()),
            (COPY_CLASS, "<init>", string_init, long.clone()),
            (COPY_CLASS, "value", string_init, string("x")),
            (SHOW_CLASS, "<init>", string_init, string("x")),
            (
                SHOW_CLASS,
                "<init>",
                "(Lnet/minecraft/network/chat/Component;)V",
                NULL,
            ),
            (
                "net/minecraft/network/chat/ClickEvent$RunCommand",
                "<init>",
                string_init,
                string("x"),
            ),
        ] {
            let made = host.chat_event(&method(owner, name, descriptor), &[arg]);
            assert_eq!(made, None, "{owner}.{name}");
        }

        let (click, hover) = (copies(&host, "42"), shows(&host, &tip));
        let rebuilt = |value: &Value| {
            Value::Host(HostRef::new(crate::runtime::HostKind::GameValue, chat(value).key()))
        };
        let hovered = with(&empty(), "withHoverEvent", HOVER_DESC, &hover);
        for (style, name, descriptor, arg) in [
            (&empty(), "withClickEvent", CLICK_DESC, rebuilt(&click)),
            (&empty(), "withClickEvent", CLICK_DESC, hover.clone()),
            (&empty(), "withHoverEvent", HOVER_DESC, click.clone()),
            (&empty(), "withClickEvent", INSERT_DESC, click.clone()),
            (&empty(), "withInsertion", INSERT_DESC, long),
            // Two components may be equal, and then Java keeps the first event.
            (
                &hovered,
                "withHoverEvent",
                HOVER_DESC,
                shows(&host, &host_component::literal("tip")),
            ),
        ] {
            assert_eq!(on(style, name, descriptor, &[arg]), None, "{name}");
        }

        // A style read back from its key, and a component read back from JSON, hold no objects.
        let lost = rebuilt(&hovered);
        let lost_key = crate::runtime::game_object::text(&lost).unwrap();
        for name in ["getHoverEvent", "withBold", "isBold"] {
            let call = method(
                STYLE_CLASS,
                name,
                "(Ljava/lang/Boolean;)Lnet/minecraft/network/chat/Style;",
            );
            assert_eq!(text_call(lost_key, &lost, &call, &[NULL]), None, "{name}");
        }
        assert_eq!(on(&hovered, "applyTo", MERGE_DESC, &[lost]), None);
        let decoded = host_component::component(&serde_json::from_str(COPY_JSON).unwrap());
        assert!(host.styled_literal(&decoded).is_none());

        // A hover event whose style is gone is never sent without its text.
        let message = host_component::literal("42");
        click_to_copy(&mut host, &message, &tip, "42");
        host_component::change(
            &mut host.component_states,
            &message,
            &crate::runtime::facade_text::argument,
            |state| state.style = None,
        )
        .unwrap();
        assert!(host.styled_literal(&message).is_none());
        let json = crate::runtime::facade_text::json_now(&message, Some(&host.component_states));
        assert_eq!(json, None);
        assert!(
            host.styled_literal(&host_component::translatable("k"))
                .is_none()
        );
        assert!(host.styled_literal(&NULL).is_none());

        // The component stays in its own jar, so a style that shows it does too.
        let own = |value: &Value| !host_component::is_component(value);
        let crosses = |value: &Value| match value {
            Value::Host(handle) => handle.crosses_jars(&own),
            _ => true,
        };
        assert!(crosses(&click) && !crosses(&hover));
        assert!(!chat(&hovered).crosses_jars(&crosses));
    }
}
