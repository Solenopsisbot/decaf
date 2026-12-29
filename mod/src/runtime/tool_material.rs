//! Vanilla 26.3 `ToolMaterial` constants (`WOOD` … `NETHERITE`) and their accessors.
//!
//! Each constant is one object, keyed as a jar object, `ToolMaterial#n`, with `n` from the
//! running heap's allocator when it is first read (`Host::allocating_static_field`), and a
//! collection root ([`State::root_texts`]): a static final field is never unreachable. #669:
//! they were `ToolMaterial#(800000 + ordinal)`, a number the heap also hands out, so with the
//! heap at 800000 a jar's own `new ToolMaterial(..)` took `WOOD`'s key: `==` to it, and read as
//! it. A constant is told by its handle, never by the number in its key.
use crate::runtime::jar_object::Numbers;
use crate::runtime::{Host, HostRef, MethodRef, NativeError, StdHost, Value, jar_object};
use std::collections::BTreeMap;
const OWNER: &str = "net/minecraft/world/item/ToolMaterial";
const DESCRIPTOR: &str = "Lnet/minecraft/world/item/ToolMaterial;";
#[derive(Debug, Clone, Copy)]
struct Row {
    durability: i32,
    speed: f64,
    attack: f64,
    enchant: i32,
    /// The `BlockTags.INCORRECT_FOR_*_TOOL` key `<clinit>` passes first.
    incorrect: &'static str,
    /// The `ItemTags.*_TOOL_MATERIALS` key `<clinit>` passes last.
    repair: &'static str,
}
#[derive(Debug, Default, Clone)]
pub(crate) struct State {
    handles: BTreeMap<String, Value>,
}
impl State {
    pub(crate) fn entry_count(&self) -> usize {
        self.handles.len()
    }
    pub(crate) fn retain_keys(&mut self, keep: impl Fn(&str) -> bool) {
        // The map is keyed by constant name; liveness is the handle's own key.
        self.handles
            .retain(|_, handle| jar_object::object_key(handle).is_some_and(&keep));
    }
    /// The constants' keys: roots of a collection, so their numbers are never freed.
    pub(crate) fn root_texts<'a>(&'a self, out: &mut Vec<&'a str>) {
        out.extend(self.handles.values().filter_map(jar_object::object_key));
    }
}
fn row(name: &str) -> Option<Row> {
    match name {
        "WOOD" => Some(Row {
            durability: 59,
            speed: 2.0,
            attack: 0.0,
            enchant: 15,
            incorrect: "minecraft:incorrect_for_wooden_tool",
            repair: "minecraft:wooden_tool_materials",
        }),
        "STONE" => Some(Row {
            durability: 131,
            speed: 4.0,
            attack: 1.0,
            enchant: 5,
            incorrect: "minecraft:incorrect_for_stone_tool",
            repair: "minecraft:stone_tool_materials",
        }),
        "COPPER" => Some(Row {
            durability: 190,
            speed: 5.0,
            attack: 1.0,
            enchant: 13,
            incorrect: "minecraft:incorrect_for_copper_tool",
            repair: "minecraft:copper_tool_materials",
        }),
        "IRON" => Some(Row {
            durability: 250,
            speed: 6.0,
            attack: 2.0,
            enchant: 14,
            incorrect: "minecraft:incorrect_for_iron_tool",
            repair: "minecraft:iron_tool_materials",
        }),
        "DIAMOND" => Some(Row {
            durability: 1561,
            speed: 8.0,
            attack: 3.0,
            enchant: 10,
            incorrect: "minecraft:incorrect_for_diamond_tool",
            repair: "minecraft:diamond_tool_materials",
        }),
        "GOLD" => Some(Row {
            durability: 32,
            speed: 12.0,
            attack: 0.0,
            enchant: 22,
            incorrect: "minecraft:incorrect_for_gold_tool",
            repair: "minecraft:gold_tool_materials",
        }),
        "NETHERITE" => Some(Row {
            durability: 2031,
            speed: 9.0,
            attack: 4.0,
            enchant: 15,
            incorrect: "minecraft:incorrect_for_netherite_tool",
            repair: "minecraft:netherite_tool_materials",
        }),
        _ => None,
    }
}
/// A `getstatic` of a `ToolMaterial` constant: the one object for it, made with `numbers` on
/// its first read; unanswered when it is not made yet and there is no allocator.
pub(crate) fn static_field(
    state: &mut State,
    r: &MethodRef,
    numbers: Option<&mut Numbers<'_>>,
) -> Option<Result<Value, NativeError>> {
    if r.owner != OWNER || r.descriptor != DESCRIPTOR || row(&r.name).is_none() {
        return None;
    }
    if let Some(v) = state.handles.get(&r.name) {
        return Some(Ok(v.clone()));
    }
    let v = match numbers?.handle(OWNER) {
        Ok(v) => v,
        Err(error) => return Some(Err(error)),
    };
    state.handles.insert(r.name.clone(), v.clone());
    Some(Ok(v))
}
/// The `durability()` of `value` when it is a constant this model handed out (`ToolMaterial.IRON`
/// is 250, from the 26.3 `<clinit>`): what `Item$Properties.sword(material, ..)` and the other
/// tool helpers pass to `durability(int)` (review16 R1). `None` for a jar's own
/// `new ToolMaterial(..)` or any other value.
pub(crate) fn constant_durability(state: &State, value: &Value) -> Option<i32> {
    row(constant_name(state, value)?).map(|row| row.durability)
}

/// The field whose constant `value` is, told by its handle.
fn constant_name<'a>(state: &'a State, value: &Value) -> Option<&'a str> {
    state
        .handles
        .iter()
        .find_map(|(name, handle)| (handle == value).then_some(name.as_str()))
}

impl StdHost {
    /// Whether `handle` is a vanilla `ToolMaterial` constant this host handed out, still the
    /// object 26.3's `<clinit>` stores and with 26.3's methods: no selected game Mixin may change
    /// either. Never a jar's own `new ToolMaterial(..)`, whose handle names the same class.
    pub fn is_tool_material_constant(&self, handle: &HostRef) -> bool {
        handle.class() == Some(OWNER)
            && !self.is_neoforge_game_classes()
            && constant_name(&self.tool_material, &Value::Host(handle.clone()))
                .is_some_and(|name| self.game_static_exact(OWNER, name, DESCRIPTOR))
            && self.game_class_exact(OWNER)
    }

    /// `constant.equals(other)` where 26.3's record `equals` is known: itself, `null`, or another
    /// vanilla constant (all seven differ in `durability`). `None` for any other operand: a jar's
    /// own material may hold the same six components.
    pub fn tool_material_constant_equals(&self, constant: &HostRef, other: &Value) -> Option<bool> {
        if !self.is_tool_material_constant(constant) {
            return None;
        }
        match other {
            Value::Ref(None) => Some(false),
            Value::Host(handle) if self.is_tool_material_constant(handle) => {
                Some(constant == handle)
            }
            _ => None,
        }
    }

    /// `ToolMaterial.<name>.attackDamageBonus()` where 26.3's value is known and `constant` is
    /// that very constant ([`Self::is_tool_material_constant`]). `None` for anything else, another
    /// vanilla constant included.
    pub fn tool_material_constant_attack_bonus(
        &self,
        constant: &HostRef,
        name: &str,
    ) -> Option<f32> {
        if !self.is_tool_material_constant(constant)
            || constant_name(&self.tool_material, &Value::Host(constant.clone())) != Some(name)
        {
            return None;
        }
        row(name).map(|row| row.attack as f32)
    }

    /// `incorrectBlocksForDrops()` and `repairItems()` of a vanilla constant: the very key its
    /// `BlockTags` or `ItemTags` field holds, which `<clinit>` read to make the constant. `None`
    /// (so the call is counted) for a jar's own material, or when a selected game Mixin may
    /// change the constant, the accessor or the tag field.
    pub(crate) fn tool_material_tag(&mut self, r: &MethodRef, receiver: &Value) -> Option<Value> {
        if r.owner != OWNER || r.descriptor != "()Lnet/minecraft/tags/TagKey;" {
            return None;
        }
        let Value::Host(handle) = receiver else {
            return None;
        };
        if !self.is_tool_material_constant(handle) {
            return None;
        }
        let row = row(constant_name(&self.tool_material, receiver)?)?;
        let (fields, registry, id) = match r.name.as_str() {
            "incorrectBlocksForDrops" => (
                "net/minecraft/tags/BlockTags",
                "minecraft:block",
                row.incorrect,
            ),
            "repairItems" => ("net/minecraft/tags/ItemTags", "minecraft:item", row.repair),
            _ => return None,
        };
        let key = crate::runtime::vanilla_values::tag_declaration("minecraft:root", registry, id)?;
        self.read_declared_tag(fields, key)
    }
}

/// Whether `owner.name` is one of the vanilla constants this model answers exactly (a
/// `public static final` field of 26.3's `ToolMaterial`).
pub(crate) fn is_constant(owner: &str, name: &str) -> bool {
    owner == OWNER && row(name).is_some()
}

/// Hand out `value` as the constant `name` (tests: a constant normally needs the heap's
/// allocator, `static_field`).
#[cfg(test)]
pub(crate) fn set_constant_for_test(state: &mut State, name: &str, value: Value) {
    assert!(row(name).is_some(), "not a ToolMaterial constant: {name}");
    state.handles.insert(name.to_owned(), value);
}

pub(crate) fn instance_call(
    state: &mut State,
    r: &MethodRef,
    receiver: &Value,
    _args: &[Value],
) -> Option<Result<Value, NativeError>> {
    if r.owner != OWNER {
        return None;
    }
    // Only a constant this model handed out answers, told by its handle: a jar's own
    // `new ToolMaterial(..)` is a different object and stays counted.
    let x = row(constant_name(state, receiver)?)?;
    let v = match r.name.as_str() {
        "durability" => Value::Int(x.durability),
        "speed" => Value::Float(x.speed),
        "attackDamageBonus" => Value::Float(x.attack),
        "enchantmentValue" => Value::Int(x.enchant),
        _ => return None,
    };
    Some(Ok(v))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn captured_constants_match_java25_rows() {
        assert_eq!(row("WOOD").unwrap().durability, 59);
        assert_eq!(row("STONE").unwrap().durability, 131);
        assert_eq!(row("COPPER").unwrap().durability, 190);
        assert_eq!(row("IRON").unwrap().durability, 250);
        assert_eq!(row("DIAMOND").unwrap().durability, 1561);
        assert_eq!(row("GOLD").unwrap().durability, 32);
        assert_eq!(row("NETHERITE").unwrap().durability, 2031);
    }

    /// Each constant's tag fields, from the `getstatic`s of 26.3's `ToolMaterial.<clinit>`.
    const TAG_FIELDS: [(&str, &str, &str); 7] = [
        ("WOOD", "INCORRECT_FOR_WOODEN_TOOL", "WOODEN_TOOL_MATERIALS"),
        ("STONE", "INCORRECT_FOR_STONE_TOOL", "STONE_TOOL_MATERIALS"),
        (
            "COPPER",
            "INCORRECT_FOR_COPPER_TOOL",
            "COPPER_TOOL_MATERIALS",
        ),
        ("IRON", "INCORRECT_FOR_IRON_TOOL", "IRON_TOOL_MATERIALS"),
        (
            "DIAMOND",
            "INCORRECT_FOR_DIAMOND_TOOL",
            "DIAMOND_TOOL_MATERIALS",
        ),
        ("GOLD", "INCORRECT_FOR_GOLD_TOOL", "GOLD_TOOL_MATERIALS"),
        (
            "NETHERITE",
            "INCORRECT_FOR_NETHERITE_TOOL",
            "NETHERITE_TOOL_MATERIALS",
        ),
    ];

    fn material(number: usize) -> Value {
        Value::Host(HostRef::new(
            crate::runtime::HostKind::JarObject,
            format!("{OWNER}#{number}"),
        ))
    }

    fn handle(value: &Value) -> &HostRef {
        match value {
            Value::Host(handle) => handle,
            other => panic!("a handle: {other:?}"),
        }
    }

    fn tag_accessor(name: &str) -> MethodRef {
        MethodRef {
            owner: OWNER.into(),
            name: name.into(),
            descriptor: "()Lnet/minecraft/tags/TagKey;".into(),
        }
    }

    #[test]
    fn constants_answer_the_tag_keys_of_their_clinit() {
        let mut host = StdHost::with_counted_history();
        for (number, (name, incorrect, repair)) in TAG_FIELDS.into_iter().enumerate() {
            let constant = material(number + 1);
            set_constant_for_test(&mut host.tool_material, name, constant.clone());
            for (accessor, class, field) in [
                ("incorrectBlocksForDrops", "BlockTags", incorrect),
                ("repairItems", "ItemTags", repair),
            ] {
                let read = host
                    .invoke_instance(&tag_accessor(accessor), &constant, &[])
                    .unwrap();
                let held = host
                    .get_static(&MethodRef {
                        owner: format!("net/minecraft/tags/{class}"),
                        name: field.into(),
                        descriptor: "Lnet/minecraft/tags/TagKey;".into(),
                    })
                    .unwrap();
                assert_eq!(read, held, "{name}.{accessor}");
                assert_eq!(
                    handle(&read).same_object(handle(&held)),
                    Some(true),
                    "{name}.{accessor}"
                );
            }
        }
        assert_eq!(host.unknown_host_call_count(), 0);
    }

    #[test]
    fn a_jars_own_material_and_an_unsettled_selection_are_no_constant() {
        let mut host = StdHost::with_counted_history();
        let (iron, gold, own) = (material(1), material(2), material(3));
        set_constant_for_test(&mut host.tool_material, "IRON", iron.clone());
        set_constant_for_test(&mut host.tool_material, "GOLD", gold.clone());
        assert!(host.is_tool_material_constant(handle(&iron)));
        assert!(!host.is_tool_material_constant(handle(&own)));
        let bonus = |host: &StdHost, value: &Value, name: &str| {
            host.tool_material_constant_attack_bonus(handle(value), name)
        };
        assert_eq!(bonus(&host, &iron, "IRON"), Some(2.0));
        assert_eq!(bonus(&host, &gold, "GOLD"), Some(0.0));
        // The code named one constant and the object is another, or is none.
        assert_eq!(bonus(&host, &gold, "IRON"), None);
        assert_eq!(bonus(&host, &iron, "DIAMOND"), None);
        assert_eq!(bonus(&host, &iron, "MINE"), None);
        assert_eq!(bonus(&host, &own, "IRON"), None);
        let equals =
            |host: &StdHost, a: &Value, b: &Value| host.tool_material_constant_equals(handle(a), b);
        assert_eq!(equals(&host, &iron, &iron), Some(true));
        assert_eq!(equals(&host, &iron, &gold), Some(false));
        assert_eq!(equals(&host, &iron, &Value::Ref(None)), Some(false));
        assert_eq!(equals(&host, &iron, &own), None);
        assert_eq!(equals(&host, &own, &iron), None);
        let repair = tag_accessor("repairItems");
        host.invoke_instance(&repair, &own, &[]).unwrap();
        assert_eq!(host.unknown_host_call_count(), 1);
        host.install_game_mixins(crate::runtime::GameMixins::Pending);
        assert!(!host.is_tool_material_constant(handle(&iron)));
        assert_eq!(bonus(&host, &iron, "IRON"), None);
        assert_eq!(equals(&host, &iron, &iron), None);
        host.invoke_instance(&repair, &iron, &[]).unwrap();
        assert_eq!(host.unknown_host_call_count(), 2);
    }
}
