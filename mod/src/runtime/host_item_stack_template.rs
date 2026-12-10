//! Vanilla 26.3 `ItemStackTemplate` model (`net/minecraft/world/item/ItemStackTemplate`).
//!
//! Backed by `StdHost.recipes.templates` so templates created by constructors,
//! `fromNonEmptyStack`, or DFU codec decoding share exact validation and `apply`/`create`
//! behaviour.

use crate::runtime::host_ref::{ClassHierarchy, HostKind, HostRef, Methods, Nested, exact_class_rules_out};
use crate::runtime::recipe_models::{
    ComponentPatch, DATA_COMPONENT_GETTER, ITEM_INSTANCE, TemplateData, empty_patch,
    holder_same_identity, is_empty_stack_handle, item_holder_for_id,
    item_stack_template_illegal_state, read_live_stack_opt, resolve_item_id, resolve_item_tag,
    stack_component_get, template_apply,
};
use crate::runtime::{MethodRef, NativeError, StdHost, Value, expect_int};

const OWNER: &str = "net/minecraft/world/item/ItemStackTemplate";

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
    if r.owner == OWNER && r.name == "<init>" {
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
        let mut data = TemplateData::bound(item_id, count, patch);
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
