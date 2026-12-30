//! Vanilla 26.3 `ItemStackTemplate` model (`net/minecraft/world/item/ItemStackTemplate`).
//!
//! Backed by `StdHost.recipes.templates` so templates created by constructors,
//! `fromNonEmptyStack`, or DFU codec decoding share exact validation and `apply`/`create`
//! behaviour.
//!
//! On Fabric every answer here needs [`StdHost::item_template_kept`]. `new ItemStackTemplate(Item)`
//! needs the item's own holder besides ([`StdHost::item_holder_known`]): its 26.3 body is
//! `this(item.builtInRegistryHolder(), 1, DataComponentPatch.EMPTY)`, and the canonical constructor
//! throws for a count of 0 or the holder of `Items.AIR`, else stores its three arguments.

use crate::runtime::host_ref::{ClassHierarchy, HostKind, HostRef, Methods, Nested, exact_class_rules_out};
use crate::runtime::recipe_models::{
    ComponentPatch, DATA_COMPONENT_GETTER, ITEM_INSTANCE, TemplateData, empty_patch,
    holder_same_identity, is_empty_stack_handle, item_holder_for_id,
    item_stack_template_illegal_state, read_live_stack_opt, resolve_item_id, resolve_item_tag,
    stack_component_get, template_apply,
};
use crate::runtime::{Host, MethodRef, NativeError, StdHost, Value, expect_int};

const OWNER: &str = "net/minecraft/world/item/ItemStackTemplate";
const PATCH_CLASS: &str = "net/minecraft/core/component/DataComponentPatch";

impl StdHost {
    /// Whether the launch's Mixins leave `ItemStackTemplate` and `DataComponentPatch.EMPTY` as
    /// 26.3 has them. Any Mixin on either class withholds this: no reviewed pack has one. `false`
    /// while the selection is pending, incomplete or changed since it was read.
    fn item_template_kept(&self) -> bool {
        self.derived_kept(crate::runtime::derived_answers::Derived::ItemEntries)
            && self.game_class_untargeted(OWNER)
            && self.game_class_untargeted(PATCH_CLASS)
    }

    /// The id of the item of `template` when `new ItemStackTemplate(Item)` made it from one of the
    /// game's own items, on Fabric: then `item()` is that item's `builtInRegistryHolder()`,
    /// `count()` is 1 and `components()` is `DataComponentPatch.EMPTY`.
    ///
    /// Asked again at every use, as a later registration, Mixin selection or access of what an
    /// item's holder is made of (`derived_answers.rs`) withdraws it. `None`
    /// for a template of any other origin, whatever it holds, and for every other value. This says
    /// nothing about where a template may be stored or who would read it.
    #[doc(hidden)]
    pub fn constructed_item_template(&self, template: &Value) -> Option<&str> {
        let Value::Host(handle) = template else {
            return None;
        };
        if !is_template_handle(handle) || self.is_neoforge_game_classes() {
            return None;
        }
        let row = self.recipes.templates.get(handle.key())?;
        (row.vanilla_item
            && row.count == 1
            && row.patch.is_empty()
            && row.patch_object == Some(empty_patch())
            && self.item_template_kept()
            && self.vanilla_item_unreplaced(&row.item_id)
            && self.item_holder_kept())
        .then_some(row.item_id.as_str())
    }
}

fn ts(_: &HostRef, _: &mut dyn Nested) -> Result<Option<String>, NativeError> {
    Ok(None)
}
fn hc(_: &HostRef, _: &mut dyn Nested) -> Result<Option<i32>, NativeError> {
    Ok(None)
}
fn eq(_: &HostRef, _: &Value, _: &mut dyn Nested) -> Result<Option<bool>, NativeError> {
    Ok(None)
}
fn io(_: &HostRef, wanted: &str, hierarchy: &dyn ClassHierarchy) -> Option<bool> {
    if wanted == "java/lang/Object"
        || wanted == OWNER
        || wanted == ITEM_INSTANCE
        || wanted == DATA_COMPONENT_GETTER
        || wanted == "java/lang/Record"
        || hierarchy.is_instance(OWNER, wanted) == Some(true)
    {
        return Some(true);
    }
    (hierarchy.is_interface(wanted) == Some(false) || exact_class_rules_out(OWNER, wanted))
        .then_some(false)
}
fn cr(_: &HostRef, _: &dyn Fn(&Value) -> bool) -> bool {
    false
}

pub(crate) const METHODS: Methods = Methods {
    to_string: ts,
    hash_code: hc,
    equals: eq,
    instance_of: io,
    crosses_jars: cr,
    compare_to: None,
};
fn npe() -> NativeError {
    NativeError::UncaughtException {
        class: "java/lang/NullPointerException".into(),
        message: None,
        frame: None,
    }
}

pub(crate) fn static_call(
    host: &mut StdHost,
    r: &MethodRef,
    args: &[Value],
) -> Option<Result<Value, NativeError>> {
    if r.owner != OWNER {
        return None;
    }
    match (r.name.as_str(), r.descriptor.as_str()) {
        (
            "fromNonEmptyStack",
            "(Lnet/minecraft/world/item/ItemStack;)Lnet/minecraft/world/item/ItemStackTemplate;",
        ) => {
            let stack = args.first()?;
            if matches!(stack, Value::Ref(None)) {
                return Some(Err(npe()));
            }
            if is_empty_stack_handle(stack) {
                return Some(Err(item_stack_template_illegal_state(
                    "Stack must be non-empty",
                )));
            }
            if let Some(live) = read_live_stack_opt(host, stack) {
                if live.is_empty() {
                    return Some(Err(item_stack_template_illegal_state(
                        "Stack must be non-empty",
                    )));
                }
                let item_id = live.resolved_item_id(host)?;
                return Some(Ok(host.recipes.alloc_template(TemplateData::bound(
                    item_id, live.count, live.patch,
                ))));
            }
            None
        }
        (
            "fromNonEmptyStack",
            "(Lnet/minecraft/world/item/ItemStack;I)Lnet/minecraft/world/item/ItemStackTemplate;",
        ) => {
            let stack = args.first()?;
            let count = match expect_int(r, args.get(1)?) {
                Ok(n) => n,
                Err(e) => return Some(Err(e)),
            };
            if matches!(stack, Value::Ref(None)) {
                return Some(Err(npe()));
            }
            if is_empty_stack_handle(stack) || count <= 0 {
                return Some(Err(item_stack_template_illegal_state(
                    "Stack must be non-empty",
                )));
            }
            if let Some(live) = read_live_stack_opt(host, stack) {
                if live.is_empty() {
                    return Some(Err(item_stack_template_illegal_state(
                        "Stack must be non-empty",
                    )));
                }
                let item_id = live.resolved_item_id(host)?;
                return Some(Ok(host
                    .recipes
                    .alloc_template(TemplateData::bound(item_id, count, live.patch))));
            }
            None
        }
        _ => None,
    }
}

fn is_template_handle(handle: &HostRef) -> bool {
    handle.kind() == HostKind::ItemStackTemplate
        || (handle.kind() == HostKind::JarObject
            && crate::runtime::jar_object::marker_class(handle.key()) == Some(OWNER))
}

pub(crate) fn instance_call(
    host: &mut StdHost,
    r: &MethodRef,
    receiver: &Value,
    args: &[Value],
) -> Option<Result<Value, NativeError>> {
    let Value::Host(handle) = receiver else {
        return None;
    };
    if !is_template_handle(handle) {
        return None;
    }
    let key = handle.key().to_owned();
    let fabric = !host.is_neoforge_game_classes();
    if fabric && !host.item_template_kept() {
        if r.owner == OWNER && r.name == "<init>" {
            host.recipes.templates.remove(&key);
        }
        return None;
    }
    if r.owner == OWNER && r.name == "<init>" {
        let item_only = r.descriptor == "(Lnet/minecraft/world/item/Item;)V";
        // Answer only the narrow main case: one of the 4 vanilla overloads with a known item
        // (or canonical bound `minecraft:item` `Holder$Reference`) and a non-null modelled patch.
        // Everything else (direct holders, unbound standalone/intrusive holders, null item/holder,
        // null/unmodelled patch, NeoForge's 4 extra constructors, unknown overloads) returns `None`
        // so `StdHost`'s `<init>` fallback counts it without hand-modelling exception order.
        let (item_id, count, patch, patch_object) = match r.descriptor.as_str() {
            "(Lnet/minecraft/core/Holder;ILnet/minecraft/core/component/DataComponentPatch;)V" => {
                let count = match expect_int(r, args.get(1)?) {
                    Ok(n) => n,
                    Err(e) => return Some(Err(e)),
                };
                let (Some(item_arg), Some(patch_arg)) = (args.first(), args.get(2)) else {
                    host.recipes.templates.remove(&key);
                    return None;
                };
                if matches!(item_arg, Value::Ref(None)) || matches!(patch_arg, Value::Ref(None)) {
                    host.recipes.templates.remove(&key);
                    return None;
                }
                let Some(patch) = host.recipes.patch_of(patch_arg).cloned() else {
                    host.recipes.templates.remove(&key);
                    return None;
                };
                let Some(item_id) = crate::runtime::host_registry_holder::bound_item_holder_id(item_arg)
                    .filter(|id| item_holder_for_id(host, id) == *item_arg)
                else {
                    host.recipes.templates.remove(&key);
                    return None;
                };
                if fabric && !host.item_holder_kept() {
                    host.recipes.templates.remove(&key);
                    return None;
                }
                (item_id, count, patch, patch_arg.clone())
            }
            "(Lnet/minecraft/world/item/Item;)V"
            | "(Lnet/minecraft/world/item/Item;I)V"
            | "(Lnet/minecraft/world/item/Item;Lnet/minecraft/core/component/DataComponentPatch;)V" =>
            {
                // `(Item)`/`(Item,int)` delegate with `DataComponentPatch.EMPTY` (one canonical
                // object, `empty_patch()`); `(Item,Patch)` with the mod's own patch object.
                let (count, patch, patch_object) = match r.descriptor.as_str() {
                    "(Lnet/minecraft/world/item/Item;)V" => {
                        (1, ComponentPatch::default(), empty_patch())
                    }
                    "(Lnet/minecraft/world/item/Item;I)V" => {
                        let count = match expect_int(r, args.get(1)?) {
                            Ok(n) => n,
                            Err(e) => return Some(Err(e)),
                        };
                        (count, ComponentPatch::default(), empty_patch())
                    }
                    _ => {
                        let Some(patch_arg) = args.get(1) else {
                            host.recipes.templates.remove(&key);
                            return None;
                        };
                        if matches!(patch_arg, Value::Ref(None)) {
                            host.recipes.templates.remove(&key);
                            return None;
                        }
                        let Some(patch) = host.recipes.patch_of(patch_arg).cloned() else {
                            host.recipes.templates.remove(&key);
                            return None;
                        };
                        (1, patch, patch_arg.clone())
                    }
                };
                let Some(item_arg) = args.first() else {
                    host.recipes.templates.remove(&key);
                    return None;
                };
                if matches!(item_arg, Value::Ref(None)) {
                    host.recipes.templates.remove(&key);
                    return None;
                }
                let Some(item_id) = resolve_item_id(host, item_arg) else {
                    host.recipes.templates.remove(&key);
                    return None;
                };
                if fabric && !host.item_holder_known(item_arg, &item_id) {
                    host.recipes.templates.remove(&key);
                    return None;
                }
                (item_id, count, patch, patch_object)
            }
            _ => {
                host.recipes.templates.remove(&key);
                return None;
            }
        };
        if count == 0 || item_id == "minecraft:air" {
            return Some(Err(item_stack_template_illegal_state(
                "Item must be non-empty",
            )));
        }
        let vanilla_item = item_only && fabric && host.vanilla_item_unreplaced(&item_id);
        let mut data = TemplateData::bound(item_id, count, patch);
        data.vanilla_item = vanilla_item;
        data.patch_object = Some(patch_object);
        host.recipes.templates.insert(key, data);
        return Some(Ok(Value::Void));
    }

    if !matches!(
        r.owner.as_str(),
        OWNER | ITEM_INSTANCE | DATA_COMPONENT_GETTER
    ) {
        return None;
    }
    let data = host.recipes.templates.get(&key)?.clone();
    match (r.name.as_str(), r.descriptor.as_str()) {
        ("count", "()I") => Some(Ok(Value::Int(data.count))),
        // The id names another holder once something else was registered under it.
        ("item" | "typeHolder", "()Lnet/minecraft/core/Holder;")
            if data.vanilla_item && !host.vanilla_item_unreplaced(&data.item_id) =>
        {
            None
        }
        ("item" | "typeHolder", "()Lnet/minecraft/core/Holder;") => {
            Some(Ok(item_holder_for_id(host, &data.item_id)))
        }
        ("components", "()Lnet/minecraft/core/component/DataComponentPatch;") => {
            // The record accessor returns the `components` field: the same object on every
            // call. A template built from a mod's patch answers that exact handle; one the host
            // built from decoded contents (codec, `fromNonEmptyStack`) gets one handle the first
            // time, kept for every later call (nothing else can hold the original object).
            if let Some(patch) = data.patch_object {
                return Some(Ok(patch));
            }
            let patch = host.recipes.alloc_patch(data.patch);
            if let Some(row) = host.recipes.templates.get_mut(&key) {
                row.patch_object = Some(patch.clone());
            }
            Some(Ok(patch))
        }
        ("withCount", "(I)Lnet/minecraft/world/item/ItemStackTemplate;") => {
            let count = match expect_int(r, args.first()?) {
                Ok(n) => n,
                Err(e) => return Some(Err(e)),
            };
            if count == data.count {
                return Some(Ok(receiver.clone()));
            }
            if count == 0 || data.item_id == "minecraft:air" {
                return Some(Err(item_stack_template_illegal_state(
                    "Item must be non-empty",
                )));
            }
            // `withCount`: `new ItemStackTemplate(this.item, count, this.components)`, the same
            // patch object (allocated now if the receiver never answered `components()`, so
            // both templates agree on it afterwards).
            let patch_object = match data.patch_object {
                Some(patch) => patch,
                None => {
                    let patch = host.recipes.alloc_patch(data.patch.clone());
                    if let Some(row) = host.recipes.templates.get_mut(&key) {
                        row.patch_object = Some(patch.clone());
                    }
                    patch
                }
            };
            Some(Ok(host.recipes.alloc_template(TemplateData {
                item_id: data.item_id,
                count,
                patch: data.patch,
                patch_object: Some(patch_object),
                vanilla_item: false,
            })))
        }
        ("create", "()Lnet/minecraft/world/item/ItemStack;") => {
            template_apply(host, &key, data.count, &ComponentPatch::default()).map(Ok)
        }
        (
            "apply",
            "(Lnet/minecraft/core/component/DataComponentPatch;)Lnet/minecraft/world/item/ItemStack;",
        ) => {
            let patch_arg = args.first()?;
            if matches!(patch_arg, Value::Ref(None)) {
                return Some(Err(npe()));
            }
            let base_patch = host.recipes.patch_of(patch_arg)?.clone();
            template_apply(host, &key, data.count, &base_patch).map(Ok)
        }
        (
            "apply",
            "(ILnet/minecraft/core/component/DataComponentPatch;)Lnet/minecraft/world/item/ItemStack;",
        ) => {
            let count = match expect_int(r, args.first()?) {
                Ok(n) => n,
                Err(e) => return Some(Err(e)),
            };
            let patch_arg = args.get(1)?;
            if matches!(patch_arg, Value::Ref(None)) {
                return Some(Err(npe()));
            }
            let base_patch = host.recipes.patch_of(patch_arg)?.clone();
            template_apply(host, &key, count, &base_patch).map(Ok)
        }
        ("is", "(Lnet/minecraft/world/item/Item;)Z") => {
            let arg = args.first()?;
            if matches!(arg, Value::Ref(None)) {
                return Some(Ok(Value::Int(0)));
            }
            let other_id = resolve_item_id(host, arg)?;
            Some(Ok(Value::Int(i32::from(data.item_id == other_id))))
        }
        ("is", "(Lnet/minecraft/core/Holder;)Z") => {
            let arg = args.first()?;
            let my_holder = item_holder_for_id(host, &data.item_id);
            let same = holder_same_identity(&my_holder, arg)?;
            Some(Ok(Value::Int(i32::from(same))))
        }
        ("is", "(Lnet/minecraft/tags/TagKey;)Z") => {
            let arg = args.first()?;
            let (reg, loc) = crate::runtime::recipe_models::tag_key_parts(arg)?;
            if reg != "minecraft:item" {
                return Some(Ok(Value::Int(0)));
            }
            let matched = resolve_item_tag(host, &loc)
                .is_some_and(|members| members.contains(data.item_id.as_str()));
            Some(Ok(Value::Int(i32::from(matched))))
        }
        ("get", "(Lnet/minecraft/core/component/DataComponentType;)Ljava/lang/Object;") => {
            let type_arg = args.first()?;
            if matches!(type_arg, Value::Ref(None)) {
                return Some(Err(npe()));
            }
            let comp_id = crate::runtime::recipe_models::resolve_data_component_type_id(host, type_arg)?;
            stack_component_get(host, &data.item_id, &data.patch, &comp_id).map(Ok)
        }
        // 26.3 `DataComponentGetter.getOrDefault` (default method) offsets 0-17:
        // `T v = get(type); return v != null ? v : defaultValue`.
        (
            "getOrDefault",
            "(Lnet/minecraft/core/component/DataComponentType;Ljava/lang/Object;)Ljava/lang/Object;",
        ) => {
            let type_arg = args.first()?;
            if matches!(type_arg, Value::Ref(None)) {
                return Some(Err(npe()));
            }
            let comp_id = crate::runtime::recipe_models::resolve_data_component_type_id(host, type_arg)?;
            let value = stack_component_get(host, &data.item_id, &data.patch, &comp_id)?;
            Some(Ok(if matches!(value, Value::Ref(None)) {
                args.get(1)?.clone()
            } else {
                value
            }))
        }
        // 26.3 `ItemInstance.getMaxStackSize` (default method) offsets 0-19:
        // `getOrDefault(DataComponents.MAX_STACK_SIZE, 1).intValue()`.
        ("getMaxStackSize", "()I") => {
            match stack_component_get(host, &data.item_id, &data.patch, "minecraft:max_stack_size")?
            {
                Value::Ref(None) => Some(Ok(Value::Int(1))),
                Value::Boxed(crate::runtime::Boxed::Integer(n)) | Value::Int(n) => Some(Ok(Value::Int(n))),
                _ => None,
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{ClassFile, GameMixins, Selection};
    use std::collections::{BTreeMap, BTreeSet};

    const ITEM_ONLY: &str = "(Lnet/minecraft/world/item/Item;)V";
    const REGISTRY: &str = "net/minecraft/core/MappedRegistry";

    fn method(name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: OWNER.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    fn item(field: &str, host: &mut StdHost) -> Value {
        host.get_static(&MethodRef {
            owner: "net/minecraft/world/item/Items".into(),
            name: field.into(),
            descriptor: "Lnet/minecraft/world/item/Item;".into(),
        })
        .unwrap()
    }

    /// `new ItemStackTemplate(args)`, and how many calls it counted.
    fn construct(
        host: &mut StdHost,
        descriptor: &str,
        args: &[Value],
    ) -> (Value, Result<Value, NativeError>, usize) {
        let made = crate::runtime::recipe_models::random_new(host, OWNER).unwrap();
        let before = host.unknown_host_call_count();
        let answer = host.invoke_instance(&method("<init>", descriptor), &made, args);
        (made, answer, host.unknown_host_call_count() - before)
    }

    fn read(host: &mut StdHost, made: &Value, name: &str, result: &str) -> Value {
        host.invoke_instance(&method(name, &format!("(){result}")), made, &[])
            .unwrap()
    }

    /// BCLib's `new ItemStackTemplate(Items.GLASS_BOTTLE)`: the item's own holder, one, and the
    /// one empty patch.
    #[test]
    fn a_glass_bottle_template_holds_the_items_own_holder() {
        const HOLDER: &str = "Lnet/minecraft/core/Holder;";
        const PATCH: &str = "Lnet/minecraft/core/component/DataComponentPatch;";
        let mut host = StdHost::with_counted_history().with_strict_unknown_host_calls();
        let bottle = item("GLASS_BOTTLE", &mut host);
        let holder = host
            .invoke_instance(
                &MethodRef {
                    owner: crate::runtime::ITEM_CLASS.into(),
                    name: "builtInRegistryHolder".into(),
                    descriptor: "()Lnet/minecraft/core/Holder$Reference;".into(),
                },
                &bottle,
                &[],
            )
            .unwrap();
        let (made, answer, _) = construct(&mut host, ITEM_ONLY, std::slice::from_ref(&bottle));
        assert_eq!(answer.unwrap(), Value::Void);
        let (other, answer, _) = construct(&mut host, ITEM_ONLY, std::slice::from_ref(&bottle));
        assert_eq!(answer.unwrap(), Value::Void);
        assert_ne!(made, other);
        for template in [&made, &other] {
            for _ in 0..2 {
                assert_eq!(read(&mut host, template, "item", HOLDER), holder);
                assert_eq!(read(&mut host, template, "typeHolder", HOLDER), holder);
                assert_eq!(read(&mut host, template, "count", "I"), Value::Int(1));
                assert_eq!(
                    read(&mut host, template, "components", PATCH),
                    empty_patch()
                );
            }
            assert_eq!(
                host.constructed_item_template(template),
                Some("minecraft:glass_bottle")
            );
        }
        assert_eq!(host.unknown_host_call_count(), 0);
    }

    #[test]
    fn air_throws_and_leaves_no_template() {
        let mut host = StdHost::with_counted_history();
        let air = item("AIR", &mut host);
        let (made, answer, counted) = construct(&mut host, ITEM_ONLY, &[air]);
        assert!(
            matches!(
                &answer,
                Err(NativeError::UncaughtException { class, message: Some(text), .. })
                    if class == "java/lang/IllegalStateException"
                        && text == "Item must be non-empty"
            ),
            "{answer:?}"
        );
        assert_eq!(counted, 0);
        assert_eq!(host.constructed_item_template(&made), None);
    }

    /// Nothing but that constructor, of one of the game's own items, is proven.
    #[test]
    fn other_templates_and_unknown_items_prove_nothing() {
        let mut host = StdHost::with_counted_history();
        let bottle = item("GLASS_BOTTLE", &mut host);
        let holder = item_holder_for_id(&host, "minecraft:glass_bottle");
        for (descriptor, args) in [
            (
                "(Lnet/minecraft/world/item/Item;I)V",
                vec![bottle.clone(), Value::Int(1)],
            ),
            (
                "(Lnet/minecraft/world/item/Item;Lnet/minecraft/core/component/DataComponentPatch;)V",
                vec![bottle.clone(), empty_patch()],
            ),
            (
                "(Lnet/minecraft/core/Holder;ILnet/minecraft/core/component/DataComponentPatch;)V",
                vec![holder, Value::Int(1), empty_patch()],
            ),
        ] {
            let (made, answer, counted) = construct(&mut host, descriptor, &args);
            assert_eq!((answer.unwrap(), counted), (Value::Void, 0), "{descriptor}");
            assert_eq!(host.constructed_item_template(&made), None, "{descriptor}");
        }
        let decoded = host.recipes.alloc_template(TemplateData::bound(
            "minecraft:glass_bottle".into(),
            1,
            ComponentPatch::default(),
        ));
        for other in [decoded, bottle, Value::Ref(None)] {
            assert_eq!(host.constructed_item_template(&other), None);
        }

        // An id nobody registered, an object nobody registered, and null.
        let own = Value::Host(HostRef::new(
            HostKind::JarObject,
            "net/minecraft/world/item/Item#9101",
        ));
        for source in [
            crate::runtime::game_object::server_value("game/item/demo:mug".to_owned()),
            own.clone(),
            Value::Ref(None),
        ] {
            let (made, _, counted) = construct(&mut host, ITEM_ONLY, &[source]);
            assert_eq!(counted, 1);
            let Value::Host(handle) = &made else {
                panic!("no handle");
            };
            assert!(!host.recipes.templates.contains_key(handle.key()));
            assert_eq!(host.constructed_item_template(&made), None);
        }

        // A mod's registered item is constructed as before, and is not the game's own.
        host.record_observed_registry("minecraft:item", "demo:mug".to_owned(), own.clone());
        let (made, answer, counted) = construct(&mut host, ITEM_ONLY, &[own]);
        assert_eq!((answer.unwrap(), counted), (Value::Void, 0));
        assert_eq!(host.constructed_item_template(&made), None);
    }

    /// An item registered again under the bottle's id withdraws what was proven before it.
    #[test]
    fn a_replaced_item_withdraws_the_template() {
        let mut host = StdHost::with_counted_history();
        let bottle = item("GLASS_BOTTLE", &mut host);
        let (made, _, _) = construct(&mut host, ITEM_ONLY, std::slice::from_ref(&bottle));
        assert!(host.constructed_item_template(&made).is_some());
        let own = Value::Host(HostRef::new(
            HostKind::JarObject,
            "net/minecraft/world/item/Item#9102",
        ));
        host.record_observed_registry("minecraft:item", "minecraft:glass_bottle".to_owned(), own);
        assert_eq!(host.constructed_item_template(&made), None);
        let before = host.unknown_host_call_count();
        read(&mut host, &made, "item", "Lnet/minecraft/core/Holder;");
        assert_eq!(host.unknown_host_call_count(), before + 1);
        let (_, _, counted) = construct(&mut host, ITEM_ONLY, &[bottle]);
        assert_eq!(counted, 1);
    }

    /// An access that may have changed an item's holder withdraws the proof.
    #[test]
    fn a_counted_holder_access_withdraws_the_template() {
        let mut host = StdHost::with_counted_history();
        let bottle = item("GLASS_BOTTLE", &mut host);
        let (made, _, _) = construct(&mut host, ITEM_ONLY, &[bottle]);
        assert!(host.constructed_item_template(&made).is_some());
        host.note_state_access(&MethodRef {
            owner: crate::runtime::ITEM_CLASS.into(),
            name: "builtInRegistryHolder".into(),
            descriptor: ":Lnet/minecraft/core/Holder$Reference;".into(),
        });
        assert_eq!(host.constructed_item_template(&made), None);
    }

    /// A selection that changes later, or is not known, counts the readers too.
    #[test]
    fn an_unknown_selection_withdraws_the_template() {
        let mut host = StdHost::with_counted_history();
        let selected = || GameMixins::Selected(Selection::default().into());
        host.install_game_mixins(selected());
        let bottle = item("GLASS_BOTTLE", &mut host);
        let (made, _, counted) = construct(&mut host, ITEM_ONLY, std::slice::from_ref(&bottle));
        assert_eq!(counted, 0);
        assert!(host.constructed_item_template(&made).is_some());
        host.install_game_mixins(GameMixins::Pending);
        assert_eq!(host.constructed_item_template(&made), None);
        let before = host.unknown_host_call_count();
        read(&mut host, &made, "count", "I");
        assert_eq!(host.unknown_host_call_count(), before + 1);
        for target in [OWNER, PATCH_CLASS, crate::runtime::ITEM_CLASS, REGISTRY] {
            let mut selection = Selection::default();
            selection.mark_incomplete(&[target.to_owned()].into());
            host.install_game_mixins(GameMixins::Selected(selection.into()));
            assert_eq!(host.constructed_item_template(&made), None, "{target}");
        }
        host.install_game_mixins(selected());
        assert!(host.constructed_item_template(&made).is_some());
        host.note_late_selection();
        assert_eq!(host.constructed_item_template(&made), None);
    }

    /// NeoForge's class has other constructors and patches. Its answers stay as they were, and
    /// nothing is proven.
    #[test]
    fn a_neoforge_template_proves_nothing() {
        let mut host = StdHost::with_counted_history();
        host.set_neoforge_game_classes_if_unset(true);
        let bottle = item("GLASS_BOTTLE", &mut host);
        let (made, answer, counted) = construct(&mut host, ITEM_ONLY, &[bottle]);
        assert_eq!((answer.unwrap(), counted), (Value::Void, 0));
        assert_eq!(host.constructed_item_template(&made), None);
    }

    /// The Mixins that may change the constructor's result, and the shapes the 26.3 pack has on
    /// `Item` and its registry, which cannot.
    #[test]
    fn a_mixin_on_the_constructors_way_counts_it() {
        let item = crate::runtime::ITEM_CLASS;
        let inject = |method: &str| {
            format!(
                "@Inject(method = \"{method}\", at = @At(\"RETURN\"), cancellable = true) \
                 private void h(CallbackInfo ci) {{}}"
            )
        };
        let cases = [
            ("Count", OWNER, inject("count"), false),
            ("Template", OWNER, inject("<init>"), false),
            ("Patch", PATCH_CLASS, inject("<clinit>"), false),
            ("Getter", item, inject("builtInRegistryHolder"), false),
            ("Constructor", item, inject("<init>"), false),
            (
                "Opened",
                item,
                "@Shadow @Final @Mutable private Holder.Reference builtInRegistryHolder;".into(),
                false,
            ),
            (
                "Setter",
                item,
                "@Accessor(\"builtInRegistryHolder\") abstract void demo$set(Holder.Reference h);"
                    .into(),
                false,
            ),
            (
                "Initializer",
                item,
                "@Shadow private Holder.Reference builtInRegistryHolder; \
                 private Object own = builtInRegistryHolder = null;"
                    .into(),
                false,
            ),
            ("Create", REGISTRY, inject("createIntrusiveHolder"), false),
            (
                "Shadowed",
                item,
                "@Shadow @Final private Holder.Reference builtInRegistryHolder; \
                 public Object demo$holder() { return builtInRegistryHolder; }"
                    .into(),
                true,
            ),
            ("Gameplay", item, inject("useOn"), true),
            // BCLib's own accessor of the remainder.
            (
                "Remainder",
                item,
                "@Accessor(\"craftingRemainingItem\") abstract void demo$set(Object template);"
                    .into(),
                true,
            ),
            ("Registered", REGISTRY, inject("register"), true),
        ];
        let mut sources = vec![(
            "net/minecraft/core/Holder.java".to_owned(),
            "package net.minecraft.core; public interface Holder { class Reference {} }".to_owned(),
        )];
        for (name, target, body, _) in &cases {
            let target = target.replace('/', ".");
            sources.push((
                format!("demo/{name}.java"),
                format!(
                    "package demo; import org.spongepowered.asm.mixin.*; \
                     import org.spongepowered.asm.mixin.gen.*; \
                     import org.spongepowered.asm.mixin.injection.*; \
                     import org.spongepowered.asm.mixin.injection.callback.*; \
                     import net.minecraft.core.Holder; \
                     @Mixin(targets = \"{target}\") public abstract class {name} {{ {body} }}"
                ),
            ));
        }
        let sources: Vec<(&str, &str)> = sources
            .iter()
            .map(|(path, body)| (path.as_str(), body.as_str()))
            .collect();
        let Some(classes) = crate::runtime::mixin_handlers::testing::javac("item-template", &sources) else {
            return;
        };
        let classes: BTreeMap<String, ClassFile> = classes
            .into_iter()
            .map(|(name, bytes)| (name, ClassFile::parse(&bytes).unwrap()))
            .collect();
        let select = |name: &str, target: &str| {
            let rows: BTreeMap<String, BTreeSet<String>> =
                [(format!("demo/{name}"), [target.to_owned()].into())].into();
            Selection::build(&rows, vec![], &|class| classes.get(class))
        };
        let answers = |selection: Selection| {
            let mut host = StdHost::with_counted_history();
            host.install_game_mixins(GameMixins::Selected(selection.into()));
            let bottle =
                crate::runtime::game_object::server_value("game/item/minecraft:glass_bottle".to_owned());
            let (made, _, counted) = construct(&mut host, ITEM_ONLY, &[bottle]);
            let proven = host.constructed_item_template(&made).is_some();
            assert_eq!(counted, usize::from(!proven));
            proven
        };
        for (name, target, _, kept) in &cases {
            assert_eq!(answers(select(name, target)), *kept, "{name}");
        }
    }

    #[test]
    fn b6_item_stack_template_checks_holder_on_all_overloads_and_refuses_mod_subclasses() {
        let item = crate::runtime::ITEM_CLASS;
        let air_item = "net/minecraft/world/item/AirItem";
        let potion_item = "net/minecraft/world/item/PotionItem";
        let sources = [
            (
                "demo/ItemInit.java",
                "package demo; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.injection.*; \
                 import org.spongepowered.asm.mixin.injection.callback.*; \
                 @Mixin(targets = \"net.minecraft.world.item.Item\") public class ItemInit { \
                   @Inject(method = \"<init>\", at = @At(\"HEAD\")) private void h(CallbackInfo ci) {} }",
            ),
            (
                "demo/AirHolder.java",
                "package demo; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.injection.*; \
                 import org.spongepowered.asm.mixin.injection.callback.*; \
                 @Mixin(targets = \"net.minecraft.world.item.AirItem\") public class AirHolder { \
                   @Inject(method = \"builtInRegistryHolder\", at = @At(\"HEAD\"), cancellable = true) private void h(CallbackInfo ci) { ci.cancel(); } }",
            ),
            (
                "demo/PotionHolder.java",
                "package demo; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.injection.*; \
                 import org.spongepowered.asm.mixin.injection.callback.*; \
                 @Mixin(targets = \"net.minecraft.world.item.PotionItem\") public class PotionHolder { \
                   @Inject(method = \"builtInRegistryHolder\", at = @At(\"HEAD\"), cancellable = true) private void h(CallbackInfo ci) { ci.cancel(); } }",
            ),
        ];
        let Some(classes) = crate::runtime::mixin_handlers::testing::javac("item-template-b6", &sources)
        else {
            return;
        };
        let classes: BTreeMap<String, ClassFile> = classes
            .into_iter()
            .map(|(name, bytes)| (name, ClassFile::parse(&bytes).unwrap()))
            .collect();
        let select = |mixins: &[(&str, &str)]| {
            let rows: BTreeMap<String, BTreeSet<String>> = mixins
                .iter()
                .map(|(n, t)| ((*n).to_owned(), [(*t).to_owned()].into()))
                .collect();
            Selection::build(&rows, vec![], &|c| classes.get(c))
        };

        let overloads = |host: &mut StdHost| {
            let bottle = item_value("GLASS_BOTTLE", host);
            let holder = item_holder_for_id(host, "minecraft:glass_bottle");
            [
                (ITEM_ONLY, vec![bottle.clone()]),
                (
                    "(Lnet/minecraft/world/item/Item;I)V",
                    vec![bottle.clone(), Value::Int(2)],
                ),
                (
                    "(Lnet/minecraft/world/item/Item;Lnet/minecraft/core/component/DataComponentPatch;)V",
                    vec![bottle, empty_patch()],
                ),
                (
                    "(Lnet/minecraft/core/Holder;ILnet/minecraft/core/component/DataComponentPatch;)V",
                    vec![holder, Value::Int(1), empty_patch()],
                ),
            ]
        };

        // Negative twin: clean selection answers all 4 overloads for vanilla glass_bottle.
        let mut clean = StdHost::with_counted_history();
        clean.install_game_mixins(GameMixins::Selected(select(&[]).into()));
        for (desc, args) in overloads(&mut clean) {
            let (_, ans, counted) = construct(&mut clean, desc, &args);
            assert_eq!((ans.unwrap(), counted), (Value::Void, 0), "clean {desc}");
        }

        // Offending 1: Mixin on Item.<init> must count ALL 4 overloads, not just (Item)V.
        let mut mixed_init = StdHost::with_counted_history();
        mixed_init.install_game_mixins(GameMixins::Selected(
            select(&[("demo/ItemInit", item)]).into(),
        ));
        for (desc, args) in overloads(&mut mixed_init) {
            let (_, _, counted) = construct(&mut mixed_init, desc, &args);
            assert_eq!(counted, 1, "Item.<init> Mixin must count {desc}");
        }

        // Offending 2: Mixin on AirItem.builtInRegistryHolder() must count (Holder,int,Patch)V
        // (and Item overloads since canonical ctor calls Items.AIR.builtInRegistryHolder()).
        let mut mixed_air = StdHost::with_counted_history();
        mixed_air.install_game_mixins(GameMixins::Selected(
            select(&[("demo/AirHolder", air_item)]).into(),
        ));
        for (desc, args) in overloads(&mut mixed_air) {
            let (_, _, counted) = construct(&mut mixed_air, desc, &args);
            assert_eq!(counted, 1, "AirItem Mixin must count {desc}");
        }

        // Offending 3: Mixin on PotionItem.builtInRegistryHolder() must count new ItemStackTemplate(potion).
        let mut mixed_potion = StdHost::with_counted_history();
        mixed_potion.install_game_mixins(GameMixins::Selected(
            select(&[("demo/PotionHolder", potion_item)]).into(),
        ));
        let potion = item_value("POTION", &mut mixed_potion);
        let (_, _, counted) = construct(&mut mixed_potion, ITEM_ONLY, &[potion]);
        assert_eq!(
            counted, 1,
            "PotionItem builtInRegistryHolder Mixin must count"
        );

        // Offending 4: mod Item subclass registered under demo:custom may override
        // builtInRegistryHolder() and must be counted when passed to ItemStackTemplate(Item).
        let mut mod_sub = StdHost::with_counted_history();
        mod_sub.install_game_mixins(GameMixins::Selected(select(&[]).into()));
        let custom = Value::Host(HostRef::new(HostKind::JarObject, "demo/CustomItem#1"));
        mod_sub.record_observed_registry("minecraft:item", "demo:custom".into(), custom.clone());
        let (_, _, counted) = construct(&mut mod_sub, ITEM_ONLY, &[custom]);
        assert_eq!(counted, 1, "mod Item subclass must count");
    }

    fn item_value(field: &str, host: &mut StdHost) -> Value {
        item(field, host)
    }
}
