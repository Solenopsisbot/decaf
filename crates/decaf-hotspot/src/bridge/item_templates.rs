//! BCLib's accessor sees the potion's own nullable remainder and any verified write
//! within this launch. No crafting operation uses the field yet. The Java writer counts
//! every accepted write as undelivered and refuses every unproved operation.
use super::*;

const TEMPLATE: &str = "Lnet/minecraft/world/item/ItemStackTemplate;";

/// A template [`State::remainder_template`] knows.
#[derive(Debug)]
pub(super) struct RemainderTemplate {
    /// The object's own value. A getter must hand back the Java object it stands for, not a new
    /// template of the same item.
    pub(super) value: Value,
    /// The registry id of its item, `minecraft:glass_bottle` for BCLib's.
    pub(super) item_id: String,
}

impl State {
    /// `template` when the mod made it with `new ItemStackTemplate(Item)` from one of the game's
    /// own items, on the pinned Fabric surface, and no Mixin may have changed what it holds:
    /// count 1 and `DataComponentPatch.EMPTY`.
    ///
    /// `None` means not proven. The caller then counts the setter and refuses. That includes
    /// `null`, which clears the field in the game and is the caller's to handle first. A value a
    /// counted call made up is an error here, naming that call.
    ///
    /// Ask at the write itself: a later registration or Mixin selection withdraws the answer. The
    /// setter's own Mixin and the other writers of the field are not looked at.
    pub(super) fn remainder_template(
        &mut self,
        env: &mut JNIEnv,
        template: &JObject,
    ) -> Result<Option<RemainderTemplate>, Fail> {
        if template.is_null()
            || self.backend.host_only
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
        {
            return Ok(None);
        }
        let value = self.decode_value(env, template, TEMPLATE)?;
        if let Some(call) = placeholder_call(&value) {
            return Err(Fail::Placeholder(call));
        }
        // Only an object the mod's own `new` made, never a handle of the host's.
        if !java_allocated(&value)
            || !self
                .handles
                .id(&value)
                .is_some_and(|id| self.handles.java_origin(id))
        {
            return Ok(None);
        }
        let item_id = self
            .backend
            .host()
            .constructed_item_template(&value)
            .map(str::to_owned);
        Ok(item_id.map(|item_id| RemainderTemplate { value, item_id }))
    }
}

pub(super) enum Remainder {
    Initial,
    // A strong JVM root keeps the exact template and its linked handle alive.
    Stored(GlobalRef),
    // Never fall back to the initial value after an unproved write.
    Unknown,
}

const BOTTLE: &str = "minecraft:glass_bottle";

impl State {
    // None means that a refused write might have been a write to POTION.
    fn potion_receiver(&mut self, env: &mut JNIEnv, obj: &JObject) -> Result<Option<bool>, Fail> {
        if obj.is_null()
            || self.backend.host_only
            || !self.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
            || !self.backend.host().potion_remainder_known()
        {
            return Ok(None);
        }
        let value = self.decode_value(env, obj, "Lnet/minecraft/world/item/Item;")?;
        let Value::Host(handle) = &value else {
            return Ok(None);
        };
        if handle.kind() != HostKind::GameRegistryObject
            || self
                .handles
                .id(&value)
                .is_none_or(|id| self.handles.java_origin(id))
        {
            return Ok(None);
        }
        let key = handle.key();
        let id = key
            .strip_prefix("game/item/")
            .or_else(|| key.strip_prefix("client/item/"));
        Ok(id
            .filter(|id| self.backend.host().vanilla_item_remainder(id).is_some())
            .map(|id| id == "minecraft:potion"))
    }

    fn is_bottle_template(&mut self, env: &mut JNIEnv, t: &JObject) -> Result<bool, Fail> {
        let Some(known) = self.remainder_template(env, t)? else {
            return Ok(false);
        };
        Ok(known.item_id == BOTTLE && self.handles.id(&known.value).is_some())
    }
}

pub(super) extern "system" fn get<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    item: JObject<'l>,
    out: JObjectArray<'l>,
) -> jboolean {
    native_call(
        &mut env,
        0,
        |_| "potion crafting remainder read".into(),
        |s, env| {
            if out.is_null()
                || env.get_array_length(&out)? != 1
                || s.potion_receiver(env, &item)? != Some(true)
                || !s.backend.answers_for(&[(
                    "net/minecraft/world/item/Item",
                    "craftingRemainingItem",
                    TEMPLATE,
                )])
            {
                return Ok(0);
            }
            let result = match &s.potion_remainder {
                Remainder::Initial => JObject::null(),
                Remainder::Stored(global) => {
                    let value = env.new_local_ref(global.as_obj())?;
                    if !s.is_bottle_template(env, &value)? {
                        return Ok(0);
                    }
                    value
                }
                Remainder::Unknown => return Ok(0),
            };
            env.set_object_array_element(&out, 0, &result)?;
            Ok(1)
        },
    )
}

pub(super) extern "system" fn set<'l>(
    mut env: JNIEnv<'l>,
    _: JClass<'l>,
    item: JObject<'l>,
    template: JObject<'l>,
) -> jboolean {
    native_call(
        &mut env,
        0,
        |_| "potion crafting remainder write".into(),
        |s, env| {
            let receiver = s.potion_receiver(env, &item);
            if matches!(receiver, Ok(Some(false))) {
                return Ok(0);
            }
            s.potion_remainder = Remainder::Unknown;
            if receiver? != Some(true) || !s.is_bottle_template(env, &template)? {
                return Ok(0);
            }
            s.potion_remainder = Remainder::Stored(env.new_global_ref(&template)?);
            Ok(1)
        },
    )
}
