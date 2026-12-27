//! Per-call properties in JVM-owned static final fields. Equal domains do
//! not authorize reusing a vanilla static, or looking up a state by name.
use super::*;

mod enums;
pub use enums::EnumPlan;

const ENUM: &str = "net/minecraft/world/level/block/state/properties/EnumProperty";

const BOOL: &str = "net/minecraft/world/level/block/state/properties/BooleanProperty";
const INT: &str = "net/minecraft/world/level/block/state/properties/IntegerProperty";
/// `StateHolder.getValue(Property)`.
pub(super) const GET: &str =
    "(Lnet/minecraft/world/level/block/state/properties/Property;)Ljava/lang/Comparable;";

pub(crate) struct Created {
    pub(super) name: String,
    pub(super) kind: &'static str,
    pub(super) values: Vec<String>,
    pub(crate) session: u64,
    pub(super) dye: bool,
    // For live mod and DyeColor enum domains. One bridge handle per serialized name in
    // the same order: its origin says which object it is. It keeps no Java object alive;
    // the enum's own static fields do.
    constants: Vec<HostRef>,
    // Existing JDK 25 serialization map for verified game constants.
    captured: Option<&'static str>,
}

impl Created {
    pub(crate) fn tag(&self) -> &'static str {
        self.kind
    }
}

pub(crate) fn class(key: &str) -> Option<&'static str> {
    match key.split_once(':')?.0 {
        "boolean" => Some(BOOL),
        "integer" => Some(INT),
        "enum" => Some(ENUM),
        _ => None,
    }
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b == b'_' || b.is_ascii_digit() || b.is_ascii_lowercase())
}

/// Only names accepted by the state builder. 26.3 IntegerProperty
/// checks nonnegative min and strictly greater max (7..44), then
/// retains IntStream.range(min, max+1) in order (55..66). Keep the
/// bounded small-integer limit even for non-vanilla domains.
pub fn factory(session: u64, member: &MethodRef, args: &[Value]) -> Option<Value> {
    if member.name != "create" {
        return None;
    }
    let (name, kind, values) = match (member.owner.as_str(), member.descriptor.as_str(), args) {
        (
            BOOL,
            "(Ljava/lang/String;)Lnet/minecraft/world/level/block/state/properties/BooleanProperty;",
            [Value::Ref(Some(name))],
        ) => (name, "boolean", StdHost::captured_property("LIT")?.values),
        (
            INT,
            "(Ljava/lang/String;II)Lnet/minecraft/world/level/block/state/properties/IntegerProperty;",
            [Value::Ref(Some(name)), Value::Int(min), Value::Int(max)],
        ) if *min >= 0 && min < max && *max <= 25 => {
            let values = (*min..=*max).map(|i| i.to_string()).collect::<Vec<_>>();
            (name, "integer", values)
        }
        _ => return None,
    };
    if !valid_name(name) {
        return None;
    }
    Some(Value::Host(HostRef::new_property(Created {
        session,
        name: name.clone(),
        kind,
        values,
        constants: Vec::new(),
        captured: None,
        dye: false,
    })))
}

/// Resolve the declared field against its actual object. For a factory
/// call the private payload supplies the name and ordered domain, and its
/// allocation key distinguishes the field from every same-named property.
pub(super) fn property_row(property: &HostRef) -> Option<(&str, StatePropertyInfo)> {
    let field = property.key();
    if let Some(created) = property.created_property() {
        return Some((
            &created.name,
            StatePropertyInfo {
                field: field.to_owned(),
                kind: created.kind.to_owned(),
                values: created.values.clone(),
            },
        ));
    }
    if property.kind() != HostKind::BlockStateProperty || !property.canonical() {
        return None;
    }
    let info = StdHost::captured_property(field)?;
    let name = vanilla_block_state_properties::TABLE
        .lines()
        .find_map(|row| {
            let mut parts = row.split('|');
            (parts.next()? == field).then(|| parts.next()).flatten()
        })?;
    Some((name, info))
}

impl StdHost {
    /// Match only this exact property. If two independently constructed
    /// objects might compare equal, leaving the call counted is safer than
    /// claiming a missing property or throwing an invented exception.
    pub(super) fn set_created_value(
        &mut self,
        owner: &str,
        state: &HostRef,
        property: &HostRef,
        arg: &Value,
    ) -> Option<Value> {
        let created = property.created_property()?;
        let info = self.block_state_properties.get(owner)?.get(&created.name)?;
        if info.field != property.key() {
            return None;
        }
        let serialized = match (created.kind, arg) {
            ("boolean", Value::Boxed(Boxed::Boolean(v))) => v.to_string(),
            ("integer", Value::Boxed(Boxed::Integer(v))) => v.to_string(),
            ("enum", Value::Ref(Some(marker))) => {
                vanilla_block_state_properties::enum_serialized_name(created.captured?, marker)?
            }
            ("enum", Value::Host(constant)) if constant.kind() == HostKind::JarObject => {
                let index = created
                    .constants
                    .iter()
                    .position(|known| known.origin() == constant.origin())?;
                created.values.get(index)?.clone()
            }
            _ => return None,
        };
        if !info.values.contains(&serialized) {
            return None;
        }
        let mut values = self.block_states.get(state.key())?.1.clone();
        values.insert(created.name.clone(), serialized);
        self.jvm_state(owner, values)
    }

    /// `StateHolder.getValue(property)` on a verified state of `owner`. 26.3
    /// javap: `valueIndex` finds the property by `==` in `propertyKeys`, and
    /// `getNullableValue` returns that slot of `propertyValues`, which holds an
    /// element of the property's own `getPossibleValues()`.
    ///
    /// So only the exact property object of the definition is answered, with
    /// the exact object of its domain: the live constant of a mod's enum or of
    /// DyeColor, a game enum constant's marker, or a cached box. `None` for any
    /// other property, even one of the same name and domain. The game throws
    /// there with the text of the Java block, so the call stays counted.
    pub(super) fn state_value(
        &self,
        owner: &str,
        state: &HostRef,
        property: &HostRef,
    ) -> Option<Value> {
        let created = property.created_property();
        if created.is_none()
            && (property.kind() != HostKind::BlockStateProperty || !property.canonical())
        {
            return None;
        }
        let (name, info) = self
            .block_state_properties
            .get(owner)?
            .iter()
            .find(|(_, info)| info.field == property.key())?;
        let serialized = self.block_states.get(state.key())?.1.get(name)?;
        let index = info.values.iter().position(|value| value == serialized)?;
        if let Some(created) = created
            && created.kind == "enum"
            && created.captured.is_none()
        {
            return created.constants.get(index).cloned().map(Value::Host);
        }
        let field = created
            .and_then(|created| created.captured)
            .unwrap_or(property.key());
        let value = vanilla_block_state_properties::property_value(field, &info.kind, serialized)?;
        // Above `Integer`'s cache ferritecore boxes anew on every read and
        // vanilla does not (`crate::runtime::graph_mixins`). No admitted domain gets there.
        if matches!(value, Value::Boxed(Boxed::Integer(n)) if !(-128..=127).contains(&n)) {
            return None;
        }
        Some(value)
    }
}
