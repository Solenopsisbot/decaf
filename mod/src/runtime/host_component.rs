//! Chat components as host handles (#156 P5a): what `Component.literal`/`translatable`, a
//! `MutableComponent`'s `append`/`withStyle`/`copy` and the façade's `getDisplayName`s answer.
//! They were the text `component/literal/<text>`, `component/translatable/<key>` and
//! `component/json/<json>`, which a String could spell: `"component/literal/hi"` printed, sent and
//! compared as a component.
//!
//! **Key.** `MutableComponent#<serial>:<json>`: a serial minted once per allocation,
//! process-wide, then the JSON the component was made with (vanilla's: `text`/`translate`+`with`,
//! style flags, `extra`), every object's keys sorted. The marker before the first `:` is the
//! runtime's own text; the JSON is read back with a JSON parser, so jar text in it is escaped,
//! never split.
//!
//! **State.** A `MutableComponent` changes in place: `append` adds a sibling and `withStyle`/
//! `withColor`/`setStyle` replace the style, each returning `this` (`MutableComponent.append`
//! @1–12: `siblings.add(c); return this`). A component changed once has a row in its host's
//! [`States`] (`StdHost`'s table, kept and collected with the resident heap like a mutable
//! collection's elements, `heap.rs`): its contents and style as JSON, and its appended siblings
//! and component arguments as the objects they are, so a sibling changed later shows in its
//! parent. Every reader (`getString`, `equals`, `toString`, a command's feedback, the client
//! surface) resolves the state when it reads, as Java does when it sends or prints; a host
//! without the table (a test host) counts the change instead of answering it.
//!
//! **Class.** NeoForge's and vanilla 26.3's `MutableComponent` (`javap -p`): `final`, a
//! package-private constructor, `implements Component` (`extends Message, FormattedText`). Every
//! component the model makes is one, so the class is exact (`host_ref::ClassSide`). It is a game
//! class a Mixin may target: an interface a loaded Mixin plan adds is `true`, another interface is
//! counted, a class other than its own and `Object` is a proved `false`.
//!
//! **Object methods** (`MutableComponent`, 26.3 bytecode): `equals` compares contents, style and
//! siblings as they are now. Plain texts and bare keys can carry simple styles.
//! Compare the fields with Style.equals, since named and RGB colours may compare
//! equal despite serializing differently. Translation arguments still require
//! more than their JSON to distinguish, for example, an Integer from a Long.
//! `hashCode` is `31 * (31 * (31 + contents) + style) + siblings`, with the
//! current Style hash (an empty text is `PlainTextContents.EMPTY`, an identity
//! hash), counted otherwise. A hash collection keeps the hash an element had when it was added
//! (`hash_table.rs`), so a component changed after it went in is missed by `contains`/`get`, as in
//! Java; one whose hash is unknown makes a lookup among components counted. `toString` is the
//! contents' text, then `[style=…, siblings=…]` when there is either: exact for a bare text
//! (`literal{hi}`, `empty` for `""`) or a bare key (`translation{key='k', args=[]}`), counted
//! otherwise.
//!
//! **Bounds (departure).** A read resolves at most 64 KiB of rendered JSON and 512 levels; past
//! either (a component grown huge, or a cycle such as `a.append(a)`, where Java throws
//! `StackOverflowError` when it reads), the read is counted instead of answered. A change is not
//! measured, so `a.append(a)` itself succeeds, as in Java.
//!
//! **Identity.** Every factory call makes a new object (`Component.literal("a")` twice is two, and
//! `copy` another), and each gets its own serial: one key is one object (canonical), so `==` is
//! exact.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Map, Value as Json};

use crate::runtime::client_values::{Colour, FLAGS, Style};
use crate::runtime::host_ref::{
    ClassHierarchy, ClassSide, HostKind, HostRef, Methods, Nested, exact_class_rules_out,
};
use crate::runtime::{NativeError, Value};

pub(crate) const MUTABLE: &str = "net/minecraft/network/chat/MutableComponent";
const COMPONENT: &str = "net/minecraft/network/chat/Component";
const MESSAGE: &str = "com/mojang/brigadier/Message";
const FORMATTED_TEXT: &str = "net/minecraft/network/chat/FormattedText";
const OBJECT: &str = "java/lang/Object";

/// `json` as text with every object's keys sorted: one content, one key.
fn canonical(json: &Json) -> String {
    match json {
        Json::Object(object) => {
            let mut keys: Vec<&String> = object.keys().collect();
            keys.sort();
            let fields: Vec<String> = keys
                .into_iter()
                .map(|key| {
                    format!(
                        "{}:{}",
                        Json::String(key.clone()),
                        canonical(&object[key.as_str()])
                    )
                })
                .collect();
            format!("{{{}}}", fields.join(","))
        }
        Json::Array(items) => format!(
            "[{}]",
            items.iter().map(canonical).collect::<Vec<_>>().join(",")
        ),
        other => other.to_string(),
    }
}

static NEXT_SERIAL: AtomicU64 = AtomicU64::new(0);

/// A component's longest resolved JSON: a callback appending in a loop cannot grow one without
/// end (the bound the marker model had).
pub(crate) const MAX_JSON_BYTES: usize = 64 * 1024;
/// How deep siblings and arguments resolve: deeper (or a cycle, `a.append(a)`, which Java
/// answers with a `StackOverflowError` when the component is read) is unknown, so the read is
/// counted. Java nests until its stack runs out, a few thousand levels.
const MAX_DEPTH: usize = 512;
/// The siblings one component may hold: an `append` past it is refused (a loop appending without
/// end), the one bound a change itself checks.
const MAX_SIBLINGS: usize = 16 * 1024;

/// What a component holds once it has been changed in place: its contents and style as vanilla
/// JSON, then the siblings appended since and the translation arguments, as the objects they
/// are (a sibling changed later shows in its parent, as in Java).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ComponentState {
    /// Contents and style; its own `extra` (a component decoded from JSON) comes first.
    pub(crate) base: Map<String, Json>,
    /// The exact Style supplied to setStyle or built by withStyle(Style).
    /// A key or component JSON cannot reconstruct its Java identity.
    /// Its hover text is read from here, live: `base` holds [`hover_stub`].
    pub(crate) style: Option<Value>,
    /// Siblings appended in place (`MutableComponent.append`), each a component handle.
    pub(crate) siblings: Vec<Value>,
    /// The translation arguments as values, when one is a component (`with` resolves them).
    pub(crate) args: Option<Vec<Value>>,
}

/// The host's table of changed components, keyed by [`marker`].
pub type States = BTreeMap<String, ComponentState>;

/// A new component of `json` (a fresh object, as every factory makes).
pub(crate) fn component(json: &Json) -> Value {
    with_canonical_json(&canonical(json))
}

fn with_canonical_json(json: &str) -> Value {
    let serial = NEXT_SERIAL.fetch_add(1, Ordering::Relaxed);
    Value::Host(HostRef::new(
        HostKind::Component,
        format!("{MUTABLE}#{serial}:{json}"),
    ))
}

pub(crate) const INVENTORY_DEFAULT_NAME_KEY: &str =
    "MutableComponent#inventory-default:{\"translate\":\"container.inventory\"}";

/// 26.3 `Inventory.DEFAULT_NAME = Component.translatable("container.inventory")`
/// (`Inventory.<clinit>` offsets 93-99): one canonical `static final` `MutableComponent`
/// handle so `inv.getDisplayName() == inv.getName()` holds by reference equality and
/// its non-numeric marker never collides with `Runtime::new_object` ids in `heap::collect`.
pub(crate) fn inventory_default_name() -> Value {
    Value::Host(HostRef::new(
        HostKind::Component,
        INVENTORY_DEFAULT_NAME_KEY,
    ))
}

/// The handle of `value` when it is a component.
fn handle_of(value: &Value) -> Option<&HostRef> {
    match value {
        Value::Host(handle) if handle.kind() == HostKind::Component => Some(handle),
        _ => None,
    }
}

/// The marker naming one component's allocation, `MutableComponent#<serial>`: its row in the
/// host's [`States`], and what the resident heap's collector finds in the key
/// (`heap.rs`). The serial is the runtime's digits, so the key splits at its first `:`.
pub(crate) fn marker(handle: &HostRef) -> &str {
    handle
        .key()
        .split_once(':')
        .map_or(handle.key(), |(marker, _)| marker)
}

/// The JSON a component was made with (after its marker).
fn key_json(key: &str) -> Option<Json> {
    let (_, json) = key.split_once(':')?;
    serde_json::from_str(json).ok()
}

/// `Component.literal(text)`.
pub(crate) fn literal(text: &str) -> Value {
    text_component("text", text)
}

/// `Component.translatable(key)`.
pub(crate) fn translatable(key: &str) -> Value {
    text_component("translate", key)
}

fn text_component(field: &str, text: &str) -> Value {
    // A single field is already in canonical order. Use the same JSON string
    // escaping as the general component encoder.
    let quoted = serde_json::to_string(text).expect("serializing a string");
    with_canonical_json(&format!("{{\"{field}\":{quoted}}}"))
}

/// Whether `value` is a component handle.
pub(crate) fn is_component(value: &Value) -> bool {
    handle_of(value).is_some()
}

/// A component's state now: its row in `states`, or what it was made with.
pub(crate) fn state_of(value: &Value, states: Option<&States>) -> Option<ComponentState> {
    let handle = handle_of(value)?;
    if let Some(state) = states.and_then(|states| states.get(marker(handle))) {
        return Some(state.clone());
    }
    let base = match key_json(handle.key())? {
        Json::Object(object) => object,
        Json::String(text) => Map::from_iter([("text".to_owned(), Json::String(text))]),
        other => Map::from_iter([("text".to_owned(), Json::String(other.to_string()))]),
    };
    Some(ComponentState {
        base,
        ..ComponentState::default()
    })
}

/// `Style$Serializer.MAP_CODEC` field order (Minecraft 26.3 bytecode).
pub(crate) const CODEC_STYLE_KEYS: [&str; 11] = [
    "color",
    "shadow_color",
    "bold",
    "italic",
    "underlined",
    "strikethrough",
    "obfuscated",
    "click_event",
    "hover_event",
    "insertion",
    "font",
];

/// Reorder a component object's JSON members into Minecraft 26.3's
/// `ComponentSerialization.CODEC` order: content fields (`text`, or `translate`
/// / `fallback` / `with`), then `extra`, then `Style$Serializer` fields.
fn order_codec_fields(
    mut base: Map<String, Json>,
    with: Option<Vec<Json>>,
    extra: Option<Vec<Json>>,
) -> Map<String, Json> {
    let mut ordered = Map::new();
    if let Some(text) = base.remove("text") {
        ordered.insert("text".into(), text);
    }
    if let Some(translate) = base.remove("translate") {
        ordered.insert("translate".into(), translate);
    }
    if let Some(fallback) = base.remove("fallback") {
        ordered.insert("fallback".into(), fallback);
    }
    let existing_with = base.remove("with");
    if let Some(with) = with {
        if !with.is_empty() {
            ordered.insert("with".into(), Json::Array(with));
        }
    } else if let Some(Json::Array(with)) = existing_with
        && !with.is_empty()
    {
        ordered.insert("with".into(), Json::Array(with));
    }
    base.remove("extra");
    let mut style = Vec::new();
    for key in CODEC_STYLE_KEYS {
        if let Some(value) = base.remove(key) {
            style.push((key, value));
        }
    }
    // Any other content fields (e.g. from decoded JSON) stay in the content section.
    for (key, value) in base {
        ordered.insert(key, value);
    }
    if let Some(extra) = extra
        && !extra.is_empty()
    {
        ordered.insert("extra".into(), Json::Array(extra));
    }
    for (key, value) in style {
        ordered.insert(key.into(), value);
    }
    ordered
}

/// Recursively collapse plain literal JSON objects (`{"text": s}` with no style
/// or siblings) and order members in vanilla codec order, for pre-existing JSON
/// inside `with` or `extra` of a decoded component.
fn normalize_codec_json(json: Json) -> Json {
    match json {
        Json::Object(mut object) => {
            let with = match object.remove("with") {
                Some(Json::Array(items)) => {
                    Some(items.into_iter().map(normalize_codec_json).collect())
                }
                _ => None,
            };
            let extra = match object.remove("extra") {
                Some(Json::Array(items)) => {
                    Some(items.into_iter().map(normalize_codec_json).collect())
                }
                _ => None,
            };
            let ordered = order_codec_fields(object, with, extra);
            if ordered.len() == 1
                && let Some(Json::String(text)) = ordered.get("text")
            {
                return Json::String(text.clone());
            }
            Json::Object(ordered)
        }
        other => other,
    }
}

/// What a component's `base` holds for its style's `HoverEvent.ShowText`. The
/// component it shows may still change, so a read adds it as it is then.
/// Vanilla's codec refuses this without its `value`, and so does a read that
/// finds no such style: a hover text is never dropped or read stale.
pub(crate) fn hover_stub() -> Json {
    Json::Object(Map::from_iter([("action".to_owned(), "show_text".into())]))
}

fn is_hover_stub(event: &Json) -> bool {
    event.as_object().is_some_and(|event| {
        event.len() == 1 && event.get("action").and_then(Json::as_str) == Some("show_text")
    })
}

/// The component the hover event of `style` shows.
fn shown_by(style: &Value) -> Option<&Value> {
    match style {
        Value::Host(handle) => handle.style_hover()?.hover_component(),
        _ => None,
    }
}

/// Whether `style` holds an event object.
fn has_event(style: &Value) -> bool {
    matches!(style, Value::Host(handle)
        if handle.style_click().is_some() || handle.style_hover().is_some())
}

/// Both views traverse the same live graph. Only codec output collapses
/// bare literals and preserves Java-formatted non-finite numbers.
trait Resolved: Sized {
    /// Whether a style's event objects may be written. The codec's text has
    /// one member order, and the order of an event's `action` is not known
    /// here (DFU's `KeyDispatchCodec` writes it).
    const EVENTS: bool;
    /// This node as a hover event's `value`.
    fn into_event(self) -> Option<Json>;
    fn existing(value: Json) -> Self;
    fn argument_len(&self) -> usize;
    fn assemble(base: Map<String, Json>, with: Option<Vec<Self>>, extra: Option<Vec<Self>>)
    -> Self;
}

impl Resolved for Json {
    const EVENTS: bool = true;

    fn into_event(self) -> Option<Json> {
        Some(self)
    }

    fn existing(value: Json) -> Self {
        value
    }

    fn argument_len(&self) -> usize {
        self.to_string().len()
    }

    fn assemble(
        base: Map<String, Json>,
        with: Option<Vec<Self>>,
        extra: Option<Vec<Self>>,
    ) -> Self {
        Json::Object(order_codec_fields(base, with, extra))
    }
}

/// Where a resolved component goes in the one that holds it.
#[derive(Clone, Copy)]
enum Place {
    Hover,
    Argument,
    Sibling,
}

/// One unfinished component. Borrow its direct children from the state
/// table, so a deep path never clones lists of yet-unvisited siblings.
struct Frame<'a, T> {
    marker: &'a str,
    base: Map<String, Json>,
    hover: Option<&'a Value>,
    args: std::slice::Iter<'a, Value>,
    siblings: std::slice::Iter<'a, Value>,
    with: Vec<T>,
    extra: Vec<T>,
    place: Place,
}

/// Walk the component graph in Java order without consuming one native
/// stack frame per level. A reference to an active ancestor is a cycle.
/// A shared child outside that path is resolved and charged anew.
fn resolve_component<'a, T: Resolved>(
    value: &'a Value,
    states: Option<&'a States>,
    argument: &dyn Fn(&Value) -> Option<T>,
) -> Option<T> {
    let mut budget = MAX_JSON_BYTES;
    let mut path: Vec<Frame<'a, T>> = Vec::new();
    let mut next = Some((value, Place::Sibling));
    loop {
        if let Some((child, place)) = next.take() {
            let key = marker(handle_of(child)?);
            if path.len() > MAX_DEPTH || path.iter().any(|frame| frame.marker == key) {
                return None;
            }
            let state = states.and_then(|states| states.get(key));
            let mut base = match state {
                Some(state) => state.base.clone(),
                None => state_of(child, None)?.base,
            };
            let style = state.and_then(|state| state.style.as_ref());
            let hover = style.and_then(shown_by);
            if base.get("hover_event").is_some_and(is_hover_stub) != hover.is_some()
                || (!T::EVENTS && style.is_some_and(has_event))
            {
                return None;
            }
            let args = state.and_then(|state| state.args.as_deref());
            let siblings = state
                .map(|state| state.siblings.as_slice())
                .unwrap_or_default();
            // Keep the existing per-node budget. Dynamic arguments and
            // siblings pay as they are visited, decoded arrays pay here.
            let own: usize = base
                .iter()
                .filter(|(key, _)| !matches!(key.as_str(), "extra" | "with"))
                .map(|(key, value)| key.len() + value.to_string().len() + 4)
                .sum();
            budget = budget.checked_sub(own + 2)?;
            if args.is_none()
                && let Some(existing) = base.get("with")
            {
                budget = budget.checked_sub(existing.to_string().len())?;
            }
            if let Some(existing) = base.get("extra") {
                budget = budget.checked_sub(existing.to_string().len())?;
            }
            let extra = match base.remove("extra") {
                Some(Json::Array(items)) => items.into_iter().map(T::existing).collect(),
                _ => Vec::new(),
            };
            path.push(Frame {
                marker: key,
                base,
                hover,
                args: args.unwrap_or_default().iter(),
                siblings: siblings.iter(),
                with: Vec::new(),
                extra,
                place,
            });
        }
        let frame = path.last_mut()?;
        if let Some(shown) = frame.hover.take() {
            next = Some((shown, Place::Hover));
            continue;
        }
        if let Some(arg) = frame.args.next() {
            if is_component(arg) {
                next = Some((arg, Place::Argument));
            } else {
                let item = argument(arg)?;
                budget = budget.checked_sub(item.argument_len() + 1)?;
                frame.with.push(item);
            }
            continue;
        }
        if let Some(sibling) = frame.siblings.next() {
            next = Some((sibling, Place::Sibling));
            continue;
        }
        let finished = path.pop()?;
        let with = (!finished.with.is_empty()).then_some(finished.with);
        let extra = (!finished.extra.is_empty()).then_some(finished.extra);
        let node = T::assemble(finished.base, with, extra);
        let Some(parent) = path.last_mut() else {
            return Some(node);
        };
        match finished.place {
            Place::Argument => parent.with.push(node),
            Place::Sibling => parent.extra.push(node),
            Place::Hover => {
                let event = parent.base.get_mut("hover_event")?.as_object_mut()?;
                event.insert("value".to_owned(), node.into_event()?);
            }
        }
    }
}

/// The structured object JSON `value` stands for now, its siblings and component
/// arguments as they are now (each component node kept as a JSON object for
/// internal readers such as `simple_node`, `tree_hash`, and `bare_literal`);
/// `None` for any other value, an unsupported translation argument, or a tree
/// past [`MAX_JSON_BYTES`] as rendered or nested past [`MAX_DEPTH`].
pub(crate) fn json_in(
    value: &Value,
    states: Option<&States>,
    argument: &dyn Fn(&Value) -> Option<Json>,
) -> Option<Json> {
    resolve_component(value, states, argument)
}

/// One JSON node produced by vanilla's `ComponentSerialization.CODEC` +
/// `JsonOps.INSTANCE`, including Java-formatted `Float`/`Double` numbers and
/// Gson's lenient non-finite literals (`NaN`, `Infinity`, `-Infinity`) that
/// `serde_json::Number` cannot represent identically.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum CodecJson {
    Json(Json),
    RawNumber(String),
    Array(Vec<CodecJson>),
    Object(Vec<(String, CodecJson)>),
}

impl CodecJson {
    fn from_normalized_json(json: Json) -> Self {
        match normalize_codec_json(json) {
            Json::Array(items) => {
                Self::Array(items.into_iter().map(Self::from_normalized_json).collect())
            }
            Json::Object(map) => Self::Object(
                map.into_iter()
                    .map(|(key, value)| (key, Self::from_normalized_json(value)))
                    .collect(),
            ),
            other => Self::Json(other),
        }
    }

    fn estimated_len(&self) -> usize {
        match self {
            Self::Json(value) => value.to_string().len(),
            Self::RawNumber(token) => token.len(),
            Self::Array(items) => items.iter().map(|i| i.estimated_len() + 1).sum::<usize>() + 2,
            Self::Object(fields) => {
                fields
                    .iter()
                    .map(|(key, value)| key.len() + value.estimated_len() + 4)
                    .sum::<usize>()
                    + 2
            }
        }
    }

    fn write_to(&self, out: &mut String) {
        match self {
            Self::Json(value) => out.push_str(&value.to_string()),
            Self::RawNumber(token) => out.push_str(token),
            Self::Array(items) => {
                out.push('[');
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    item.write_to(out);
                }
                out.push(']');
            }
            Self::Object(fields) => {
                out.push('{');
                for (index, (key, value)) in fields.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    out.push_str(&Json::String(key.clone()).to_string());
                    out.push(':');
                    value.write_to(out);
                }
                out.push('}');
            }
        }
    }

    pub(crate) fn to_json_string(&self) -> String {
        let mut out = String::new();
        self.write_to(&mut out);
        out
    }
}

fn order_codec_entries(
    mut base: Map<String, Json>,
    with: Option<Vec<CodecJson>>,
    extra: Option<Vec<CodecJson>>,
) -> Vec<(String, CodecJson)> {
    let mut ordered = Vec::new();
    if let Some(text) = base.remove("text") {
        ordered.push(("text".into(), CodecJson::Json(text)));
    }
    if let Some(translate) = base.remove("translate") {
        ordered.push(("translate".into(), CodecJson::Json(translate)));
    }
    if let Some(fallback) = base.remove("fallback") {
        ordered.push(("fallback".into(), CodecJson::Json(fallback)));
    }
    let existing_with = base.remove("with");
    if let Some(with) = with {
        if !with.is_empty() {
            ordered.push(("with".into(), CodecJson::Array(with)));
        }
    } else if let Some(Json::Array(with)) = existing_with
        && !with.is_empty()
    {
        ordered.push((
            "with".into(),
            CodecJson::Array(
                with.into_iter()
                    .map(CodecJson::from_normalized_json)
                    .collect(),
            ),
        ));
    }
    base.remove("extra");
    let mut style = Vec::new();
    for key in CODEC_STYLE_KEYS {
        if let Some(value) = base.remove(key) {
            style.push((key, CodecJson::Json(value)));
        }
    }
    for (key, value) in base {
        ordered.push((key, CodecJson::Json(value)));
    }
    if let Some(extra) = extra
        && !extra.is_empty()
    {
        ordered.push(("extra".into(), CodecJson::Array(extra)));
    }
    for (key, value) in style {
        ordered.push((key.into(), value));
    }
    ordered
}

impl Resolved for CodecJson {
    const EVENTS: bool = false;

    fn into_event(self) -> Option<Json> {
        None
    }

    fn existing(value: Json) -> Self {
        Self::from_normalized_json(value)
    }

    fn argument_len(&self) -> usize {
        self.estimated_len()
    }

    fn assemble(
        base: Map<String, Json>,
        with: Option<Vec<Self>>,
        extra: Option<Vec<Self>>,
    ) -> Self {
        let ordered = order_codec_entries(base, with, extra);
        if ordered.len() == 1
            && let Some((key, CodecJson::Json(Json::String(text)))) = ordered.first()
            && key == "text"
        {
            return CodecJson::Json(Json::String(text.clone()));
        }
        CodecJson::Object(ordered)
    }
}

/// The vanilla `ComponentSerialization.CODEC` + `JsonOps.INSTANCE` JSON `value`
/// encodes to now: plain literal components (no style, no siblings) collapse to
/// JSON strings at every level (`Component.tryCollapseToString`), object
/// members follow vanilla's codec order (content fields, then `extra`, then
/// `Style$Serializer` fields), and non-finite `Float`/`Double` arguments emit
/// Gson's literal `NaN` / `Infinity` / `-Infinity`. `None` for non-components,
/// unsupported translation arguments, or trees past the resolution bounds.
pub(crate) fn codec_json_in(
    value: &Value,
    states: Option<&States>,
    argument: &dyn Fn(&Value) -> Option<CodecJson>,
) -> Option<CodecJson> {
    resolve_component(value, states, argument)
}

/// Change the component `receiver` in place: `change` its state, then keep it in `states`. The
/// change itself is not measured (a read is, [`json_in`]): `a.append(a)` succeeds, as in Java. The
/// error names a component whose own contents grew past [`MAX_JSON_BYTES`] or that holds more
/// than [`MAX_SIBLINGS`] siblings (the change is undone).
pub(crate) fn change(
    states: &mut States,
    receiver: &Value,
    _argument: &dyn Fn(&Value) -> Option<Json>,
    change: impl FnOnce(&mut ComponentState),
) -> Result<(), NativeError> {
    let (Some(handle), Some(mut state)) = (handle_of(receiver), state_of(receiver, Some(states)))
    else {
        return Err(NativeError::Metadata("not a chat component".into()));
    };
    change(&mut state);
    if state.siblings.len() > MAX_SIBLINGS
        || Json::Object(state.base.clone()).to_string().len() > MAX_JSON_BYTES
    {
        return Err(NativeError::Metadata(format!(
            "a chat component grew past {MAX_JSON_BYTES} bytes or {MAX_SIBLINGS} siblings"
        )));
    }
    states.insert(marker(handle).to_owned(), state);
    Ok(())
}

/// `MutableComponent.copy()` (`new MutableComponent(contents, new ArrayList<>(siblings),
/// style)`) or, with `plain`, `plainCopy()` (the contents alone): a new object whose siblings
/// and arguments are the receiver's own objects.
pub(crate) fn copy(states: Option<&mut States>, receiver: &Value, plain: bool) -> Option<Value> {
    let mut state = state_of(receiver, states.as_deref())?;
    if plain {
        state
            .base
            .retain(|key, _| matches!(key.as_str(), "text" | "translate" | "with" | "fallback"));
        state.siblings.clear();
        state.style = None;
    }
    let made = component(&Json::Object(state.base.clone()));
    if let (Some(states), Some(handle)) = (states, handle_of(&made))
        && (!state.siblings.is_empty() || state.args.is_some() || state.style.is_some())
    {
        states.insert(marker(handle).to_owned(), state);
    }
    Some(made)
}

/// The one string field a bare component holds (`{"text": …}` or `{"translate": …}`).
fn bare(json: &Json, field: &str) -> Option<String> {
    match json {
        Json::Object(object) if object.len() == 1 => match object.get(field) {
            Some(Json::String(text)) => Some(text.clone()),
            _ => None,
        },
        _ => None,
    }
}

/// Only literal texts, bare translation keys and the simple style fields
/// can be compared from JSON alone. Reject invalid fields and rich styles
/// instead of silently dropping them or equating serialized arguments.
#[derive(PartialEq)]
enum Contents<'a> {
    Literal(&'a str),
    Translation(&'a str),
}

struct SimpleNode<'a> {
    contents: Contents<'a>,
    style: Style,
    siblings: &'a [Json],
}

fn simple_node(json: &Json) -> Option<SimpleNode<'_>> {
    let object = json.as_object()?;
    let contents = match (object.get("text"), object.get("translate")) {
        (Some(Json::String(text)), None) => Contents::Literal(text),
        (None, Some(Json::String(key))) => Contents::Translation(key),
        _ => return None,
    };
    let mut style = Style::default();
    let mut siblings: &[Json] = &[];
    for (field, value) in object {
        match field.as_str() {
            "text" | "translate" => {}
            "extra" => siblings = value.as_array()?,
            "color" => style.colour = Some(Colour::from_text(value.as_str()?)?),
            key => {
                let at = FLAGS.iter().position(|(_, flag)| *flag == key)?;
                style.flags[at] = Some(value.as_bool()?);
            }
        }
    }
    Some(SimpleNode {
        contents,
        style,
        siblings,
    })
}

fn tree_equals(a: &Json, b: &Json) -> Option<bool> {
    let a = simple_node(a)?;
    let b = simple_node(b)?;
    if a.contents != b.contents || !a.style.same(&b.style)? || a.siblings.len() != b.siblings.len()
    {
        return Some(false);
    }
    for (left, right) in a.siblings.iter().zip(b.siblings) {
        if !tree_equals(left, right)? {
            return Some(false);
        }
    }
    Some(true)
}

/// The text of a bare literal component's JSON (no style, no siblings).
pub(crate) fn bare_literal(json: &Json) -> Option<String> {
    bare(json, "text")
}

/// The key of a bare translatable component's JSON (no arguments, style or siblings).
pub(crate) fn bare_key(json: &Json) -> Option<String> {
    bare(json, "translate")
}

/// `MutableComponent.toString` where it follows from the JSON: `literal{text}` and
/// `translation{key='k', args=[]}` with no style and no siblings.
fn component_to_string(
    handle: &HostRef,
    nested: &mut dyn Nested,
) -> Result<Option<String>, NativeError> {
    let Some(json) = nested.component_json(&Value::Host(handle.clone())) else {
        return Ok(None);
    };
    // `PlainTextContents.create("")` is `EMPTY`, whose `toString` is `empty`.
    Ok(bare(&json, "text")
        .map(|text| {
            if text.is_empty() {
                "empty".to_owned()
            } else {
                format!("literal{{{text}}}")
            }
        })
        .or_else(|| {
            bare(&json, "translate").map(|key| format!("translation{{key='{key}', args=[]}}"))
        }))
}

/// `MutableComponent.hashCode()` in 26.3 uses the LiteralContents record
/// hash or the TranslatableContents key and empty argument array hash, the
/// Style hash and the list hash. An empty text has an unknown identity hash.
fn tree_hash(json: &Json) -> Option<i32> {
    let node = simple_node(json)?;
    let contents = match node.contents {
        Contents::Literal("") => return None,
        Contents::Literal(text) => crate::runtime::jdk_model::java_string_hash(text),
        Contents::Translation(key) => crate::runtime::jdk_model::java_string_hash(key)
            .wrapping_mul(31)
            .wrapping_mul(31)
            .wrapping_add(1),
    };
    let mut siblings = 1_i32;
    for sibling in node.siblings {
        siblings = siblings.wrapping_mul(31).wrapping_add(tree_hash(sibling)?);
    }
    Some(
        31_i32
            .wrapping_add(contents)
            .wrapping_mul(31)
            .wrapping_add(node.style.hash()?)
            .wrapping_mul(31)
            .wrapping_add(siblings),
    )
}

fn component_hash(handle: &HostRef, nested: &mut dyn Nested) -> Result<Option<i32>, NativeError> {
    Ok(nested
        .component_json(&Value::Host(handle.clone()))
        .and_then(|json| tree_hash(&json)))
}

/// `MutableComponent.equals`: contents, style and siblings.
fn component_equals(
    handle: &HostRef,
    other: &Value,
    nested: &mut dyn Nested,
) -> Result<Option<bool>, NativeError> {
    let Some(other_handle) = handle_of(other) else {
        return Ok(Some(false));
    };
    if handle == other_handle {
        return Ok(Some(true));
    }
    let (Some(a), Some(b)) = (
        nested.component_json(&Value::Host(handle.clone())),
        nested.component_json(other),
    ) else {
        return Ok(None);
    };
    Ok(tree_equals(&a, &b))
}

/// `instanceof` for an object of exactly `MutableComponent`.
fn class_instance_of(class: &str, wanted: &str, hierarchy: &dyn ClassHierarchy) -> Option<bool> {
    if [OBJECT, MUTABLE, COMPONENT, MESSAGE, FORMATTED_TEXT].contains(&wanted)
        || hierarchy.is_instance(class, wanted) == Some(true)
    {
        return Some(true);
    }
    (hierarchy.is_interface(wanted) == Some(false) || exact_class_rules_out(class, wanted))
        .then_some(false)
}

/// A component is a game object of the jar's runtime (its IMC crossing is unchanged: the markers
/// did not cross either).
fn stays_in_its_jar(_: &HostRef, _: &dyn Fn(&Value) -> bool) -> bool {
    false
}

pub(crate) const COMPONENT_METHODS: Methods = Methods {
    to_string: component_to_string,
    hash_code: component_hash,
    equals: component_equals,
    instance_of: |_, wanted, hierarchy| class_instance_of(MUTABLE, wanted, hierarchy),
    crosses_jars: stays_in_its_jar,
    compare_to: None,
};

pub(crate) fn component_class(_: &str) -> &str {
    MUTABLE
}

pub(crate) const COMPONENT_CLASS_SIDE: ClassSide = ClassSide {
    owns: |class| class == MUTABLE,
    instance_of: class_instance_of,
    superclass: |_| Some(OBJECT.to_owned()),
    is_interface: |_| Some(false),
    classes: || vec![MUTABLE.to_owned()],
};

#[cfg(test)]
#[path = "host_component_tests.rs"]
mod tests;

#[cfg(test)]
mod simple_styles {
    use super::*;
    use serde_json::json;

    #[test]
    fn styled_component_fields_keep_java_colour_and_boolean_semantics() {
        let named = json!({"text":"x", "color":"gold"});
        let rgb = json!({"text":"x", "color":"#FFAA00"});
        assert_eq!(tree_equals(&named, &rgb), Some(true));
        assert_ne!(tree_hash(&named).unwrap(), tree_hash(&rgb).unwrap());
        let parent = |node: &Json| json!({"translate":"key","extra":[node]});
        assert_eq!(tree_equals(&parent(&named), &parent(&rgb)), Some(true));
        assert_ne!(
            tree_hash(&parent(&named)).unwrap(),
            tree_hash(&parent(&rgb)).unwrap()
        );
        let unset = json!({"text":"x"});
        let explicit = json!({"text":"x","bold":false});
        assert_eq!(tree_equals(&unset, &explicit), Some(false));
        assert_eq!(tree_equals(&explicit, &explicit), Some(true));
        assert_eq!(tree_equals(&unset, &json!({"translate":"x"})), Some(false));
        assert_eq!(tree_hash(&json!({"text":"","bold":true})), None);
        for unsupported in [
            json!({"text":"x","color":"not_a_colour"}),
            json!({"text":"x","bold":"true"}),
            json!({"text":"x","shadow_color":-1}),
            json!({"text":"x","insertion":"y"}),
            json!({"translate":"key","with":[1]}),
        ] {
            assert_eq!(tree_equals(&unsupported, &unsupported), None);
            assert_eq!(tree_hash(&parent(&unsupported)), None);
        }
    }
}
