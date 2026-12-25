//! JVM-owned exact client `InputConstants`, `InputConstants$Type`, `InputConstants$Key`,
//! `KeyMapping$Category`, `KeyMapping`, `ToggleKeyMapping`, `KeyEvent`, `KeyMappingHelper`,
//! and `KeyMappingRegistryImpl` carriers on HotSpot (Wave 2 Lane W2-F).
//!
//! Every object returned by this module is a real instance of the byte-pinned Fabric `fdcd7c055`
//! shim class (`Carriers.isClientKeySurface`), with every Java field populated in the JVM heap:
//!
//! * `InputConstants$Key` holds its exact `name`, `type` (`Type.KEYBOARD`/`Type.MOUSE`), and
//!   `value` fields, canonicalized per `(Type, code)` with MC 26.3's 255 pre-populated SDL/mouse
//!   keys and dynamic `NAME_MAP` overwrite semantics. `hashCode()` matches `Objects.hash(type, value)`
//!   using the live JVM enum constant's `System.identityHashCode`, and `getDisplayName()` stays
//!   counted (needs SDL/Locale).
//! * `KeyMapping$Category` holds the exact `Identifier` reference in its record field `id` (even
//!   `null` for `new Category(null)`), enforces MC 26.3's 8 built-in categories + duplicate
//!   `IllegalArgumentException`, and keeps `label()` / `SORT_ORDER` counted.
//! * `KeyMapping` (and `ToggleKeyMapping`) populates its real Java fields (`name`, `defaultKey`,
//!   `key`, `category`, `isDown`, `clickCount`, `order`, plus `ToggleKeyMapping`'s `needsToggle`
//!   and `shouldRestore`), so reflection/accessor reads like `ClientKeyAccessor.currentKey` see
//!   the exact initialized keys automatically.
//! * `KeyMappingHelper.registerKeyMapping` / `KeyMappingRegistryImpl.registerKeyMapping` enforce
//!   exact Fabric API null/duplicate validation, retain the registered `KeyMapping`, record it in
//!   `StdHost::client_key_mappings()`, and return the exact `KeyMapping` reference.
//!
//! **Mixin honesty:** Every modelled operation checks `GameMixins.methodHooked` for every class
//! and method whose 26.3 bytecode the answer stands for (failing closed on any unverified Mixin,
//! non-default refmap, wildcard selector, or unverified non-builtin `IExtension`). Hooked methods
//! (e.g. `KeyMapping#isDown`, `consumeClick`, `same`, `isDefault`, `matches(KeyEvent)` when
//! hooked by Fabric API / Kuma / Axiom / PuzzlesLib / Xaero) return `Ok(None)` so they count
//! honestly instead of silently answering vanilla behavior; and any declined `Category` or
//! `InputConstants$Key` producer falls through to `downgrade_unshimmed_answer`, which counts and
//! refuses before allocating an uninitialized final shim.

use super::*;
use horizon_native_java::client_surface::{
    VANILLA_CATEGORY_CONSTANTS, input_key_builtin_code, input_key_builtin_name, input_key_name,
    input_key_numeric_value,
};
use jni::objects::GlobalRef;
use std::collections::{HashMap, HashSet};

pub(super) const INPUT_CONSTANTS: &str = "com/mojang/blaze3d/platform/InputConstants";
pub(super) const INPUT_KEY: &str = "com/mojang/blaze3d/platform/InputConstants$Key";
pub(super) const INPUT_TYPE: &str = "com/mojang/blaze3d/platform/InputConstants$Type";
pub(super) const KEY_MAPPING: &str = "net/minecraft/client/KeyMapping";
pub(super) const KEY_CATEGORY: &str = "net/minecraft/client/KeyMapping$Category";
pub(super) const TOGGLE_KEY_MAPPING: &str = "net/minecraft/client/ToggleKeyMapping";
pub(super) const KEY_EVENT: &str = "net/minecraft/client/input/KeyEvent";
pub(super) const KEY_HELPER: &str = "net/fabricmc/fabric/api/client/keymapping/v1/KeyMappingHelper";
pub(super) const KEY_REGISTRY_IMPL: &str =
    "net/fabricmc/fabric/impl/client/keymapping/KeyMappingRegistryImpl";

const INPUT_KEY_DESC: &str = "Lcom/mojang/blaze3d/platform/InputConstants$Key;";
const INPUT_TYPE_DESC: &str = "Lcom/mojang/blaze3d/platform/InputConstants$Type;";
const KEY_CATEGORY_DESC: &str = "Lnet/minecraft/client/KeyMapping$Category;";
const KEY_MAPPING_DESC: &str = "Lnet/minecraft/client/KeyMapping;";
const KEY_EVENT_DESC: &str = "Lnet/minecraft/client/input/KeyEvent;";
const IDENTIFIER: &str = "net/minecraft/resources/Identifier";
const IDENTIFIER_DESC: &str = "Lnet/minecraft/resources/Identifier;";
const STRING_DESC: &str = "Ljava/lang/String;";
const BOOLEAN_SUPPLIER_DESC: &str = "Ljava/util/function/BooleanSupplier;";
const MARKER_CTOR: &str = "(Ldecaf/rt/Marker;)V";

const KEY_CTOR_3: &str = "(Ljava/lang/String;ILnet/minecraft/client/KeyMapping$Category;)V";
const KEY_CTOR_4: &str = "(Ljava/lang/String;Lcom/mojang/blaze3d/platform/InputConstants$Type;ILnet/minecraft/client/KeyMapping$Category;)V";
const KEY_CTOR_5: &str = "(Ljava/lang/String;Lcom/mojang/blaze3d/platform/InputConstants$Type;ILnet/minecraft/client/KeyMapping$Category;I)V";
const TOGGLE_CTOR_5: &str = "(Ljava/lang/String;ILnet/minecraft/client/KeyMapping$Category;Ljava/util/function/BooleanSupplier;Z)V";
const TOGGLE_CTOR_6: &str = "(Ljava/lang/String;Lcom/mojang/blaze3d/platform/InputConstants$Type;ILnet/minecraft/client/KeyMapping$Category;Ljava/util/function/BooleanSupplier;Z)V";
const CATEGORY_REGISTER_DESC: &str =
    "(Lnet/minecraft/resources/Identifier;)Lnet/minecraft/client/KeyMapping$Category;";
const CATEGORY_REGISTER_STR_DESC: &str =
    "(Ljava/lang/String;)Lnet/minecraft/client/KeyMapping$Category;";

/// Per-session JVM state for client input keys, categories, and registered key mappings.
pub(super) struct Session {
    surface: Option<bool>,
    /// Canonical `InputConstants$Key` objects keyed by `(is_mouse, code)`.
    keys_by_code: HashMap<(bool, i32), GlobalRef>,
    /// Dynamic `InputConstants$Key.NAME_MAP` overrides inserted by `Type.getOrCreate(code)`.
    dynamic_name_map: HashMap<String, GlobalRef>,
    /// Vanilla `KeyMapping$Category` static constants (`MOVEMENT`..`DEBUG`).
    builtin_categories: HashMap<&'static str, GlobalRef>,
    /// All registered category ids (`namespace:path`), pre-seeded with the 8 vanilla ones.
    registered_categories: HashSet<String>,
    /// Whether `Category.register(null)` has been called in vanilla mode.
    registered_null_category: bool,
    /// `KeyMapping` instances registered via `KeyMappingHelper` / `KeyMappingRegistryImpl`.
    registered_mappings: Vec<(GlobalRef, Option<String>)>,
}

impl Default for Session {
    fn default() -> Self {
        let mut registered_categories = HashSet::with_capacity(16);
        for &(_, path) in VANILLA_CATEGORY_CONSTANTS {
            registered_categories.insert(format!("minecraft:{path}"));
        }
        Self {
            surface: None,
            keys_by_code: HashMap::new(),
            dynamic_name_map: HashMap::new(),
            builtin_categories: HashMap::new(),
            registered_categories,
            registered_null_category: false,
            registered_mappings: Vec::new(),
        }
    }
}

/// Operations that run with `STATE` released so nested JVM/shim calls never re-enter `STATE`.
pub(crate) enum Call<'l> {
    /// First read of a vanilla `KeyMapping$Category.<FIELD>` constant: build its
    /// `Identifier.withDefaultNamespace(path)` through the normal route, then populate and cache.
    BuiltinCategory {
        field: &'static str,
        path: &'static str,
        session: u64,
    },
    /// `Category.equals(other)` delegating non-null `Identifier` equality to `Objects.equals`.
    CategoryEquals { a: JObject<'l>, b: JObject<'l> },
    /// `Category.hashCode()` delegating non-null `Identifier` hash to `Identifier.hashCode()`.
    CategoryHashCode { id: JObject<'l> },
    /// `Category.toString()` formatting `"Category[id=" + id.toString() + "]"`.
    CategoryToString { id: JObject<'l> },
    /// `InputConstants$Key.getNumericKeyValue()`: `OptionalInt.of(digit)` or `OptionalInt.empty()`.
    OptionalInt(Option<i32>),
}

impl<'l> Call<'l> {
    pub(super) fn run(self, env: &mut JNIEnv<'l>) -> Result<JObject<'l>, Fail> {
        match self {
            Self::BuiltinCategory {
                field,
                path,
                session,
            } => {
                let before = item_values::counted_total(env)?;
                let j_path = env.new_string(path)?;
                let ident = env
                    .call_static_method(
                        IDENTIFIER,
                        "withDefaultNamespace",
                        "(Ljava/lang/String;)Lnet/minecraft/resources/Identifier;",
                        &[JValue::Object(&j_path)],
                    )?
                    .l()?;
                env.delete_local_ref(j_path)?;
                if item_values::counted_total(env)? != before || ident.is_null() {
                    return Err(Fail::Refuse(format!(
                        "category {field} identifier was counted"
                    )));
                }
                retrying(env, |state, env| {
                    if state.session_id != session {
                        return Err(Fail::Refuse("stale client key category session".into()));
                    }
                    if let Some(existing) = state.client_keys.builtin_categories.get(field) {
                        return Ok(env.new_local_ref(existing.as_obj())?);
                    }
                    let cat = state.allocate_category(env, &ident)?;
                    let global = env.new_global_ref(&cat)?;
                    state.client_keys.builtin_categories.insert(field, global);
                    Ok(cat)
                })
            }
            Self::CategoryEquals { a, b } => {
                let eq = env
                    .call_static_method(
                        "java/util/Objects",
                        "equals",
                        "(Ljava/lang/Object;Ljava/lang/Object;)Z",
                        &[JValue::Object(&a), JValue::Object(&b)],
                    )?
                    .z()?;
                Ok(env
                    .call_static_method(
                        "java/lang/Boolean",
                        "valueOf",
                        "(Z)Ljava/lang/Boolean;",
                        &[JValue::Bool(u8::from(eq))],
                    )?
                    .l()?)
            }
            Self::CategoryHashCode { id } => {
                let hash = env.call_method(&id, "hashCode", "()I", &[])?.i()?;
                Ok(env
                    .call_static_method(
                        "java/lang/Integer",
                        "valueOf",
                        "(I)Ljava/lang/Integer;",
                        &[JValue::Int(hash)],
                    )?
                    .l()?)
            }
            Self::CategoryToString { id } => {
                let text = env
                    .call_method(&id, "toString", "()Ljava/lang/String;", &[])?
                    .l()?;
                if text.is_null() {
                    return Ok(env.new_string("Category[id=null]")?.into());
                }
                let text = string_value(env, &JString::from(text))?;
                Ok(env.new_string(format!("Category[id={text}]"))?.into())
            }
            Self::OptionalInt(digit) => Ok(match digit {
                Some(d) => env
                    .call_static_method(
                        "java/util/OptionalInt",
                        "of",
                        "(I)Ljava/util/OptionalInt;",
                        &[JValue::Int(d)],
                    )?
                    .l()?,
                None => env
                    .call_static_method(
                        "java/util/OptionalInt",
                        "empty",
                        "()Ljava/util/OptionalInt;",
                        &[],
                    )?
                    .l()?,
            }),
        }
    }
}

/// Whether `owner` belongs to the client-key carrier family.
pub(super) fn is_client_key_owner(owner: &str) -> bool {
    matches!(
        owner,
        INPUT_CONSTANTS
            | INPUT_KEY
            | INPUT_TYPE
            | KEY_MAPPING
            | KEY_CATEGORY
            | TOGGLE_KEY_MAPPING
            | KEY_EVENT
            | KEY_HELPER
            | KEY_REGISTRY_IMPL
    )
}

/// Whether `obj` is an instance of `KeyMapping` or `ToggleKeyMapping` directly, or a subclass
/// that inherits `KeyMapping`'s own `method` without overriding it.
fn key_mapping_unoverridden(env: &mut JNIEnv, obj: &JObject, method: &str) -> Result<bool, Fail> {
    let cls = env.get_object_class(obj)?;
    let name: JString = env
        .call_method(&cls, "getName", "()Ljava/lang/String;", &[])?
        .l()?
        .into();
    let dotted = string_value(env, &name)?;
    env.delete_local_ref(name)?;
    if matches!(
        dotted.as_str(),
        "net.minecraft.client.KeyMapping" | "net.minecraft.client.ToggleKeyMapping"
    ) {
        env.delete_local_ref(cls)?;
        return Ok(true);
    }
    let j_method = env.new_string(method)?;
    let empty = env.new_object_array(0, "java/lang/Class", JObject::null())?;
    let m = env
        .call_method(
            &cls,
            "getMethod",
            "(Ljava/lang/String;[Ljava/lang/Class;)Ljava/lang/reflect/Method;",
            &[JValue::Object(&j_method), JValue::Object(&empty)],
        )?
        .l()?;
    env.delete_local_ref(j_method)?;
    env.delete_local_ref(empty)?;
    env.delete_local_ref(cls)?;
    let decl = env
        .call_method(&m, "getDeclaringClass", "()Ljava/lang/Class;", &[])?
        .l()?;
    env.delete_local_ref(m)?;
    let decl_name: JString = env
        .call_method(&decl, "getName", "()Ljava/lang/String;", &[])?
        .l()?
        .into();
    env.delete_local_ref(decl)?;
    let is_vanilla = string_value(env, &decl_name)? == "net.minecraft.client.KeyMapping";
    env.delete_local_ref(decl_name)?;
    Ok(is_vanilla)
}

/// Whether `env`'s `InputConstants$Type` enum constant is `MOUSE` (`true`) or `KEYBOARD` (`false`).
fn input_type_is_mouse(state: &mut State, env: &mut JNIEnv, obj: &JObject) -> Result<bool, Fail> {
    if !state.is_instance_of(env, obj, INPUT_TYPE)? {
        return Err(Fail::Refuse("expected InputConstants$Type receiver".into()));
    }
    let name: JString = env
        .call_method(obj, "name", "()Ljava/lang/String;", &[])?
        .l()?
        .into();
    let text = string_value(env, &name)?;
    env.delete_local_ref(name)?;
    match text.as_str() {
        "KEYBOARD" => Ok(false),
        "MOUSE" => Ok(true),
        other => Err(Fail::Refuse(format!("unknown InputConstants$Type {other}"))),
    }
}

impl State {
    fn client_key_surface(&mut self, env: &mut JNIEnv) -> Result<bool, Fail> {
        if let Some(known) = self.client_keys.surface {
            return Ok(known);
        }
        let known = env
            .call_static_method("decaf/rt/Carriers", "isClientKeySurface", "()Z", &[])?
            .z()?;
        self.client_keys.surface = Some(known);
        Ok(known)
    }

    fn client_key_ready(&mut self, env: &mut JNIEnv) -> Result<bool, Fail> {
        Ok(self.facts.pinned_fabric_surface()
            && self.routes.uses_facts(&self.facts)
            && self.backend.host().is_client_environment()
            && self.client_key_surface(env)?)
    }

    /// Whether any selected game-target mixin may affect any of `checks` (`(owner, name, desc)`).
    fn any_method_hooked(
        &mut self,
        env: &mut JNIEnv,
        checks: &[(&str, &str, &str)],
    ) -> Result<bool, Fail> {
        for &(owner, name, desc) in checks {
            let j_owner = env.new_string(owner)?;
            let j_name = env.new_string(name)?;
            let j_desc = env.new_string(desc)?;
            let hit = env
                .call_static_method(
                    "decaf/rt/GameMixins",
                    "methodHooked",
                    "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)Z",
                    &[
                        JValue::Object(&j_owner),
                        JValue::Object(&j_name),
                        JValue::Object(&j_desc),
                    ],
                )?
                .z()?;
            env.delete_local_ref(j_owner)?;
            env.delete_local_ref(j_name)?;
            env.delete_local_ref(j_desc)?;
            if hit {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Base Mixin guards for `InputConstants$Type` + `InputConstants$Key` creation/init.
    fn input_key_init_hooked(&mut self, env: &mut JNIEnv) -> Result<bool, Fail> {
        self.any_method_hooked(
            env,
            &[
                (INPUT_TYPE, "<clinit>", "()V"),
                (INPUT_TYPE, "<init>", ""),
                (
                    INPUT_TYPE,
                    "addKey",
                    "(Lcom/mojang/blaze3d/platform/InputConstants$Type;Ljava/lang/String;I)V",
                ),
                (
                    INPUT_TYPE,
                    "getOrCreate",
                    "(I)Lcom/mojang/blaze3d/platform/InputConstants$Key;",
                ),
                (INPUT_KEY, "<clinit>", "()V"),
                (
                    INPUT_KEY,
                    "<init>",
                    "(Ljava/lang/String;Lcom/mojang/blaze3d/platform/InputConstants$Type;I)V",
                ),
            ],
        )
    }

    /// Base Mixin guards for `KeyMapping` construction (covers all 3 delegating constructors).
    fn key_mapping_ctor_hooked(&mut self, env: &mut JNIEnv) -> Result<bool, Fail> {
        if self.input_key_init_hooked(env)? {
            return Ok(true);
        }
        self.any_method_hooked(
            env,
            &[
                (KEY_MAPPING, "<clinit>", "()V"),
                (KEY_MAPPING, "<init>", KEY_CTOR_3),
                (KEY_MAPPING, "<init>", KEY_CTOR_4),
                (KEY_MAPPING, "<init>", KEY_CTOR_5),
            ],
        )
    }

    /// Returns the verified handle id if `obj` was constructed/initialized as `expected_kind`.
    fn verified_client_record(
        &mut self,
        env: &mut JNIEnv,
        obj: &JObject,
        expected_kind: u8,
    ) -> Result<Option<i64>, Fail> {
        if obj.is_null() {
            return Ok(None);
        }
        let val = self.decode_value(env, obj, "Ljava/lang/Object;")?;
        let Some(id) = self.handles.id(&val) else {
            return Ok(None);
        };
        Ok(
            (self.handles.java_origin(id) && self.handles.record(id) == expected_kind)
                .then_some(id),
        )
    }

    /// Allocate a `KeyMapping$Category` shim instance with its `id` field populated and marked.
    fn allocate_category<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        ident: &JObject,
    ) -> Result<JObject<'l>, Fail> {
        let cat = env.new_object(
            KEY_CATEGORY,
            MARKER_CTOR,
            &[JValue::Object(&JObject::null())],
        )?;
        env.set_field(&cat, "id", IDENTIFIER_DESC, JValue::Object(ident))?;
        let decoded = self.decode_value(env, &cat, KEY_CATEGORY_DESC)?;
        let id = self
            .handles
            .id(&decoded)
            .filter(|&id| self.handles.java_origin(id))
            .ok_or_else(|| Fail::Refuse("unlinked KeyMapping$Category".into()))?;
        self.handles
            .mark_record(id, item_values::kind::KEY_CATEGORY);
        Ok(cat)
    }

    /// Return (or lazily materialize) the canonical `InputConstants$Key` for `(is_mouse, code)`.
    fn get_or_create_input_key<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        is_mouse: bool,
        code: i32,
    ) -> Result<JObject<'l>, Fail> {
        if let Some(existing) = self.client_keys.keys_by_code.get(&(is_mouse, code)) {
            return Ok(env.new_local_ref(existing.as_obj())?);
        }
        let builtin = input_key_builtin_name(is_mouse, code);
        let key_name = match builtin {
            Some(static_name) => {
                let raw = env.new_string(static_name)?;
                let interned = env
                    .call_method(&raw, "intern", "()Ljava/lang/String;", &[])?
                    .l()?;
                env.delete_local_ref(raw)?;
                interned
            }
            None => env.new_string(input_key_name(is_mouse, code))?.into(),
        };
        let type_field = if is_mouse { "MOUSE" } else { "KEYBOARD" };
        let type_obj = env
            .get_static_field(INPUT_TYPE, type_field, INPUT_TYPE_DESC)?
            .l()?;
        let key_obj =
            env.new_object(INPUT_KEY, MARKER_CTOR, &[JValue::Object(&JObject::null())])?;
        env.set_field(&key_obj, "name", STRING_DESC, JValue::Object(&key_name))?;
        env.set_field(&key_obj, "type", INPUT_TYPE_DESC, JValue::Object(&type_obj))?;
        env.set_field(&key_obj, "value", "I", JValue::Int(code))?;
        env.delete_local_ref(type_obj)?;
        let decoded = self.decode_value(env, &key_obj, INPUT_KEY_DESC)?;
        let id = self
            .handles
            .id(&decoded)
            .filter(|&id| self.handles.java_origin(id))
            .ok_or_else(|| Fail::Refuse("unlinked InputConstants$Key".into()))?;
        self.handles.mark_record(id, item_values::kind::INPUT_KEY);
        let global = env.new_global_ref(&key_obj)?;
        self.client_keys
            .keys_by_code
            .insert((is_mouse, code), global.clone());
        if builtin.is_none() {
            let dynamic_name = string_value(env, <&JString>::from(&key_name))?;
            self.client_keys
                .dynamic_name_map
                .insert(dynamic_name, global);
        }
        env.delete_local_ref(key_name)?;
        Ok(key_obj)
    }

    /// Compare two `InputConstants$Key` objects (already verified `kind::INPUT_KEY`).
    fn input_key_equals_verified(
        &mut self,
        env: &mut JNIEnv,
        a: &JObject,
        b: &JObject,
    ) -> Result<Option<bool>, Fail> {
        if b.is_null() {
            return Ok(Some(false));
        }
        self.refuse_placeholder_object(env, b, "Ljava/lang/Object;")?;
        if env.is_same_object(a, b)? {
            return Ok(Some(true));
        }
        if !self.is_instance_of(env, b, INPUT_KEY)? {
            return Ok(Some(false));
        }
        if self
            .verified_client_record(env, b, item_values::kind::INPUT_KEY)?
            .is_none()
        {
            return Ok(None);
        }
        let va = env.get_field(a, "value", "I")?.i()?;
        let vb = env.get_field(b, "value", "I")?.i()?;
        if va != vb {
            return Ok(Some(false));
        }
        let ta = env.get_field(a, "type", INPUT_TYPE_DESC)?.l()?;
        let tb = env.get_field(b, "type", INPUT_TYPE_DESC)?.l()?;
        let same_type = env.is_same_object(&ta, &tb)?;
        env.delete_local_ref(ta)?;
        env.delete_local_ref(tb)?;
        Ok(Some(same_type))
    }

    /// `InputConstants$Key.hashCode()`: `Objects.hash(this.type, this.value)`.
    fn input_key_hash_code(&mut self, env: &mut JNIEnv, key: &JObject) -> Result<i32, Fail> {
        let type_obj = env.get_field(key, "type", INPUT_TYPE_DESC)?.l()?;
        let value = env.get_field(key, "value", "I")?.i()?;
        let type_hash = if type_obj.is_null() {
            0
        } else {
            env.call_static_method(
                "java/lang/System",
                "identityHashCode",
                "(Ljava/lang/Object;)I",
                &[JValue::Object(&type_obj)],
            )?
            .i()?
        };
        env.delete_local_ref(type_obj)?;
        Ok(31i32
            .wrapping_add(type_hash)
            .wrapping_mul(31)
            .wrapping_add(value))
    }

    /// `InputConstants$Key` is `InputConstants.UNKNOWN` (`Type.KEYBOARD`, value `0`).
    fn input_key_is_unknown(&mut self, env: &mut JNIEnv, key: &JObject) -> Result<bool, Fail> {
        let value = env.get_field(key, "value", "I")?.i()?;
        if value != 0 {
            return Ok(false);
        }
        let type_obj = env.get_field(key, "type", INPUT_TYPE_DESC)?.l()?;
        let is_mouse = !type_obj.is_null() && input_type_is_mouse(self, env, &type_obj)?;
        let is_kbd = !type_obj.is_null() && !is_mouse;
        env.delete_local_ref(type_obj)?;
        Ok(is_kbd)
    }

    /// `InputConstants.getKey(String name)` matching MC 26.3 bytecode exactly.
    fn input_key_by_name<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        name_obj: &JObject,
    ) -> Result<JObject<'l>, Fail> {
        if name_obj.is_null() {
            return Err(Fail::Throw {
                class: "java/lang/NullPointerException".into(),
                message: Some(
                    "Cannot invoke \"String.startsWith(String)\" because \"name\" is null".into(),
                ),
            });
        }
        self.refuse_placeholder_object(env, name_obj, STRING_DESC)?;
        if !self.is_instance_of(env, name_obj, "java/lang/String")? {
            return Err(Fail::Refuse("InputConstants.getKey expects String".into()));
        }
        let name = string_value(env, <&JString>::from(name_obj))?;
        if let Some(existing) = self.client_keys.dynamic_name_map.get(&name) {
            return Ok(env.new_local_ref(existing.as_obj())?);
        }
        if let Some((is_mouse, code)) = input_key_builtin_code(&name) {
            return self.get_or_create_input_key(env, is_mouse, code);
        }
        for (prefix, is_mouse) in [("key.keyboard", false), ("key.mouse", true)] {
            if name.starts_with(prefix) {
                // Delegate `substring(prefix.len() + 1)` and `Integer.parseInt` directly to
                // JDK 25 so `StringIndexOutOfBoundsException` and `NumberFormatException`
                // carry exact JVM messages. Neither method can re-enter the bridge.
                let skip = (prefix.len() + 1) as i32;
                let sub = env
                    .call_method(
                        name_obj,
                        "substring",
                        "(I)Ljava/lang/String;",
                        &[JValue::Int(skip)],
                    )?
                    .l()?;
                let parsed = env
                    .call_static_method(
                        "java/lang/Integer",
                        "parseInt",
                        "(Ljava/lang/String;)I",
                        &[JValue::Object(&sub)],
                    )?
                    .i()?;
                env.delete_local_ref(sub)?;
                return self.get_or_create_input_key(env, is_mouse, parsed);
            }
        }
        Err(Fail::Throw {
            class: "java/lang/IllegalArgumentException".into(),
            message: Some(format!("Unknown key name: {name}")),
        })
    }

    /// Initialize `KeyMapping` (and optionally `ToggleKeyMapping`) Java fields in-place.
    #[allow(clippy::too_many_arguments)]
    fn init_key_mapping_fields(
        &mut self,
        env: &mut JNIEnv,
        recv: &JObject,
        recv_id: i64,
        name: &JObject,
        is_mouse: bool,
        code: i32,
        category: &JObject,
        order: i32,
        toggle: Option<(&JObject, bool)>,
    ) -> Result<(), Fail> {
        let key_obj = self.get_or_create_input_key(env, is_mouse, code)?;
        env.set_field(recv, "name", STRING_DESC, JValue::Object(name))?;
        env.set_field(recv, "defaultKey", INPUT_KEY_DESC, JValue::Object(&key_obj))?;
        env.set_field(recv, "key", INPUT_KEY_DESC, JValue::Object(&key_obj))?;
        env.set_field(
            recv,
            "category",
            KEY_CATEGORY_DESC,
            JValue::Object(category),
        )?;
        env.set_field(recv, "isDown", "Z", JValue::Bool(0))?;
        env.set_field(recv, "clickCount", "I", JValue::Int(0))?;
        env.set_field(recv, "order", "I", JValue::Int(order))?;
        if let Some((needs_toggle, should_restore)) = toggle {
            env.set_field(
                recv,
                "needsToggle",
                BOOLEAN_SUPPLIER_DESC,
                JValue::Object(needs_toggle),
            )?;
            env.set_field(recv, "releasedByScreenWhenDown", "Z", JValue::Bool(0))?;
            env.set_field(
                recv,
                "shouldRestore",
                "Z",
                JValue::Bool(u8::from(should_restore)),
            )?;
        }
        env.delete_local_ref(key_obj)?;
        self.handles
            .mark_record(recv_id, item_values::kind::KEY_MAPPING);
        Ok(())
    }

    /// Register a `KeyMapping` in `KeyMappingHelper` / `KeyMappingRegistryImpl` matching exact
    /// Fabric API 26.3 null & duplicate checks and recording it in `StdHost::client_key_mappings`.
    fn register_key_mapping<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        mapping: &JObject,
        source: &'static str,
    ) -> Result<Option<Produced<'l>>, Fail> {
        if mapping.is_null() {
            return Err(Fail::Throw {
                class: "java/lang/NullPointerException".into(),
                message: Some("key mapping cannot be null".into()),
            });
        }
        self.refuse_placeholder_object(env, mapping, KEY_MAPPING_DESC)?;
        if !self.is_instance_of(env, mapping, KEY_MAPPING)? {
            return Err(Fail::Refuse("registerKeyMapping expects KeyMapping".into()));
        }
        let Some(mapping_id) =
            self.verified_client_record(env, mapping, item_values::kind::KEY_MAPPING)?
        else {
            return Ok(None);
        };
        if !key_mapping_unoverridden(env, mapping, "getName")? {
            return Ok(None);
        }
        let name_obj = env.get_field(mapping, "name", STRING_DESC)?.l()?;
        let name = if name_obj.is_null() {
            None
        } else {
            let s = string_value(env, <&JString>::from(&name_obj))?;
            Some(s)
        };
        env.delete_local_ref(name_obj)?;
        for (existing, existing_name) in &self.client_keys.registered_mappings {
            if env.is_same_object(existing.as_obj(), mapping)? {
                let shown = name.as_deref().unwrap_or("null");
                return Err(Fail::Throw {
                    class: "java/lang/IllegalArgumentException".into(),
                    message: Some(format!(
                        "Attempted to register a key mapping twice: {shown}"
                    )),
                });
            }
            match (existing_name.as_deref(), name.as_deref()) {
                (Some(a), Some(b)) if a == b => {
                    return Err(Fail::Throw {
                        class: "java/lang/IllegalArgumentException".into(),
                        message: Some(format!(
                            "Attempted to register two key mappings with equal ID: {b}!"
                        )),
                    });
                }
                (None, _) => {
                    return Err(Fail::Throw {
                        class: "java/lang/NullPointerException".into(),
                        message: Some(
                            "Cannot invoke \"String.equals(Object)\" because the return value of \"net.minecraft.client.KeyMapping.getName()\" is null".into(),
                        ),
                    });
                }
                _ => {}
            }
        }
        let default_key_obj = env.get_field(mapping, "defaultKey", INPUT_KEY_DESC)?.l()?;
        let default_key_name = if default_key_obj.is_null() {
            "key.keyboard.unknown".to_owned()
        } else {
            let kname = env.get_field(&default_key_obj, "name", STRING_DESC)?.l()?;
            let text = if kname.is_null() {
                "key.keyboard.unknown".to_owned()
            } else {
                string_value(env, <&JString>::from(&kname))?
            };
            env.delete_local_ref(kname)?;
            text
        };
        env.delete_local_ref(default_key_obj)?;
        let cat_obj = env.get_field(mapping, "category", KEY_CATEGORY_DESC)?.l()?;
        let category_id = if !cat_obj.is_null()
            && self
                .verified_client_record(env, &cat_obj, item_values::kind::KEY_CATEGORY)?
                .is_some()
        {
            let cid = env.get_field(&cat_obj, "id", IDENTIFIER_DESC)?.l()?;
            let text = if cid.is_null() {
                "minecraft:misc".to_owned()
            } else if let Value::Host(h) = self.decode_value(env, &cid, IDENTIFIER_DESC)?
                && h.kind() == HostKind::Identifier
            {
                h.key().to_owned()
            } else {
                "minecraft:misc".to_owned()
            };
            env.delete_local_ref(cid)?;
            text
        } else {
            "minecraft:misc".to_owned()
        };
        env.delete_local_ref(cat_obj)?;

        let global = env.new_global_ref(mapping)?;
        self.client_keys
            .registered_mappings
            .push((global, name.clone()));
        self.backend.host().record_client_key_mapping(
            format!("{KEY_MAPPING}#{mapping_id}"),
            name.unwrap_or_default(),
            default_key_name,
            category_id,
            source,
        );
        self.backend.host_calls += 1;
        Ok(Some(Produced::GlobalObject(env.new_local_ref(mapping)?)))
    }

    /// Main boxed-transport entry point called from `State::boxed_answer`.
    pub(super) fn client_key_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: Option<&Value>,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let r = &route.member;
        let owner = r.owner.as_str();
        if !is_client_key_owner(owner) || !self.client_key_ready(env)? {
            return Ok(None);
        }
        let args = args.filter(|a| !a.is_null());
        let arity = args.map_or(Ok(0), |a| env.get_array_length(a))? as usize;
        let name = r.name.as_str();
        let desc = r.descriptor.as_str();

        // ---- Static fields ----
        if route.kind == RouteKind::StaticField {
            if !recv.is_null() || arity != 0 {
                return Ok(None);
            }
            if owner == INPUT_CONSTANTS && name == "UNKNOWN" && desc == INPUT_KEY_DESC {
                if self.input_key_init_hooked(env)?
                    || self.any_method_hooked(env, &[(INPUT_CONSTANTS, "<clinit>", "()V")])?
                {
                    return Ok(None);
                }
                let key = self.get_or_create_input_key(env, false, 0)?;
                self.backend.host_calls += 1;
                return Ok(Some(Produced::GlobalObject(key)));
            }
            if owner == KEY_CATEGORY && desc == KEY_CATEGORY_DESC {
                let Some(&(field, path)) =
                    VANILLA_CATEGORY_CONSTANTS.iter().find(|(f, _)| *f == name)
                else {
                    return Ok(None);
                };
                if self.any_method_hooked(
                    env,
                    &[
                        (KEY_CATEGORY, "<clinit>", "()V"),
                        (
                            KEY_CATEGORY,
                            "<init>",
                            "(Lnet/minecraft/resources/Identifier;)V",
                        ),
                        (KEY_CATEGORY, "register", CATEGORY_REGISTER_STR_DESC),
                        (KEY_CATEGORY, "register", CATEGORY_REGISTER_DESC),
                    ],
                )? {
                    return Ok(None);
                }
                self.backend.host_calls += 1;
                if let Some(cached) = self.client_keys.builtin_categories.get(field) {
                    return Ok(Some(Produced::GlobalObject(
                        env.new_local_ref(cached.as_obj())?,
                    )));
                }
                return Ok(Some(Produced::ClientKey(Call::BuiltinCategory {
                    field,
                    path,
                    session: self.session_id,
                })));
            }
            return Ok(None);
        }

        // ---- Static methods ----
        if route.kind == RouteKind::Static {
            if !recv.is_null() {
                return Ok(None);
            }
            if owner == INPUT_CONSTANTS && name == "getKey" && arity == 1 {
                if desc == "(Ljava/lang/String;)Lcom/mojang/blaze3d/platform/InputConstants$Key;" {
                    if self.input_key_init_hooked(env)?
                        || self.any_method_hooked(
                            env,
                            &[
                                (INPUT_CONSTANTS, "<clinit>", "()V"),
                                (INPUT_CONSTANTS, "getKey", desc),
                            ],
                        )?
                    {
                        return Ok(None);
                    }
                    let arg = env.get_object_array_element(args.unwrap(), 0)?;
                    let key = self.input_key_by_name(env, &arg)?;
                    env.delete_local_ref(arg)?;
                    self.backend.host_calls += 1;
                    return Ok(Some(Produced::GlobalObject(key)));
                }
                if desc
                    == "(Lnet/minecraft/client/input/KeyEvent;)Lcom/mojang/blaze3d/platform/InputConstants$Key;"
                {
                    if self.input_key_init_hooked(env)?
                        || self.any_method_hooked(
                            env,
                            &[
                                (INPUT_CONSTANTS, "<clinit>", "()V"),
                                (INPUT_CONSTANTS, "getKey", desc),
                                (KEY_EVENT, "<clinit>", "()V"),
                                (KEY_EVENT, "<init>", "(III)V"),
                                (KEY_EVENT, "key", "()I"),
                            ],
                        )?
                    {
                        return Ok(None);
                    }
                    let arg = env.get_object_array_element(args.unwrap(), 0)?;
                    if arg.is_null() {
                        return Err(Fail::Throw {
                            class: "java/lang/NullPointerException".into(),
                            message: Some(
                                "Cannot invoke \"net.minecraft.client.input.KeyEvent.key()\" because \"event\" is null".into(),
                            ),
                        });
                    }
                    self.refuse_placeholder_object(env, &arg, KEY_EVENT_DESC)?;
                    if self
                        .verified_client_record(env, &arg, item_values::kind::KEY_EVENT)?
                        .is_none()
                    {
                        env.delete_local_ref(arg)?;
                        return Ok(None);
                    }
                    let code = env.get_field(&arg, "key", "I")?.i()?;
                    env.delete_local_ref(arg)?;
                    let key = self.get_or_create_input_key(env, false, code)?;
                    self.backend.host_calls += 1;
                    return Ok(Some(Produced::GlobalObject(key)));
                }
            }
            if owner == KEY_CATEGORY
                && name == "register"
                && desc == CATEGORY_REGISTER_DESC
                && arity == 1
            {
                if self.any_method_hooked(
                    env,
                    &[
                        (KEY_CATEGORY, "<clinit>", "()V"),
                        (
                            KEY_CATEGORY,
                            "<init>",
                            "(Lnet/minecraft/resources/Identifier;)V",
                        ),
                        (KEY_CATEGORY, "register", CATEGORY_REGISTER_DESC),
                    ],
                )? {
                    return Ok(None);
                }
                let id_obj = env.get_object_array_element(args.unwrap(), 0)?;
                if id_obj.is_null() {
                    if self.any_method_hooked(env, &[(KEY_CATEGORY, "register_null", "")])? {
                        return Ok(None);
                    }
                    if self.client_keys.registered_null_category {
                        return Err(Fail::Throw {
                            class: "java/lang/IllegalArgumentException".into(),
                            message: Some("Category 'null' is already registered.".into()),
                        });
                    }
                    self.client_keys.registered_null_category = true;
                    let cat = self.allocate_category(env, &JObject::null())?;
                    self.backend.host_calls += 1;
                    return Ok(Some(Produced::GlobalObject(cat)));
                }
                self.refuse_placeholder_object(env, &id_obj, IDENTIFIER_DESC)?;
                if !self.is_instance_of(env, &id_obj, IDENTIFIER)? {
                    env.delete_local_ref(id_obj)?;
                    return Ok(None);
                }
                let decoded = self.decode_value(env, &id_obj, IDENTIFIER_DESC)?;
                let Value::Host(handle) = decoded else {
                    env.delete_local_ref(id_obj)?;
                    return Ok(None);
                };
                if handle.kind() != HostKind::Identifier {
                    env.delete_local_ref(id_obj)?;
                    return Ok(None);
                }
                let id_text = handle.key().to_owned();
                if self.client_keys.registered_categories.contains(&id_text) {
                    env.delete_local_ref(id_obj)?;
                    return Err(Fail::Throw {
                        class: "java/lang/IllegalArgumentException".into(),
                        message: Some(format!("Category '{id_text}' is already registered.")),
                    });
                }
                self.client_keys.registered_categories.insert(id_text);
                let cat = self.allocate_category(env, &id_obj)?;
                env.delete_local_ref(id_obj)?;
                self.backend.host_calls += 1;
                return Ok(Some(Produced::GlobalObject(cat)));
            }
            if matches!(owner, KEY_HELPER | KEY_REGISTRY_IMPL)
                && name == "registerKeyMapping"
                && desc == "(Lnet/minecraft/client/KeyMapping;)Lnet/minecraft/client/KeyMapping;"
                && arity == 1
            {
                if self.any_method_hooked(
                    env,
                    &[
                        (KEY_HELPER, "<clinit>", "()V"),
                        (KEY_HELPER, "registerKeyMapping", desc),
                        (KEY_REGISTRY_IMPL, "<clinit>", "()V"),
                        (KEY_REGISTRY_IMPL, "registerKeyMapping", desc),
                        (KEY_MAPPING, "<clinit>", "()V"),
                        (KEY_MAPPING, "getName", "()Ljava/lang/String;"),
                    ],
                )? {
                    return Ok(None);
                }
                let mapping = env.get_object_array_element(args.unwrap(), 0)?;
                let source = if owner == KEY_HELPER {
                    "KeyMappingHelper.registerKeyMapping"
                } else {
                    "KeyMappingRegistryImpl.registerKeyMapping"
                };
                let result = self.register_key_mapping(env, &mapping, source);
                env.delete_local_ref(mapping)?;
                return result;
            }
            if owner == KEY_HELPER
                && name == "getBoundKeyOf"
                && desc
                    == "(Lnet/minecraft/client/KeyMapping;)Lcom/mojang/blaze3d/platform/InputConstants$Key;"
                && arity == 1
            {
                if self.any_method_hooked(
                    env,
                    &[
                        (KEY_HELPER, "<clinit>", "()V"),
                        (KEY_HELPER, "getBoundKeyOf", desc),
                        (KEY_MAPPING, "<clinit>", "()V"),
                    ],
                )? {
                    return Ok(None);
                }
                let mapping = env.get_object_array_element(args.unwrap(), 0)?;
                if mapping.is_null() {
                    return Err(Fail::Throw {
                        class: "java/lang/NullPointerException".into(),
                        message: Some(
                            "Cannot read field \"key\" because \"keyMapping\" is null".into(),
                        ),
                    });
                }
                self.refuse_placeholder_object(env, &mapping, KEY_MAPPING_DESC)?;
                if self
                    .verified_client_record(env, &mapping, item_values::kind::KEY_MAPPING)?
                    .is_none()
                {
                    env.delete_local_ref(mapping)?;
                    return Ok(None);
                }
                let key = env.get_field(&mapping, "key", INPUT_KEY_DESC)?.l()?;
                env.delete_local_ref(mapping)?;
                self.backend.host_calls += 1;
                return Ok(Some(Produced::GlobalObject(key)));
            }
            return Ok(None);
        }

        // ---- Instance field reads ($decaf$get$<field>) ----
        if route.kind == RouteKind::InstanceField {
            if recv.is_null() || arity != 0 {
                return Ok(None);
            }
            if matches!(owner, KEY_MAPPING | TOGGLE_KEY_MAPPING) {
                if self
                    .verified_client_record(env, recv, item_values::kind::KEY_MAPPING)?
                    .is_none()
                {
                    return Ok(None);
                }
                return match (name, desc) {
                    ("name", STRING_DESC)
                    | ("defaultKey", INPUT_KEY_DESC)
                    | ("category", KEY_CATEGORY_DESC)
                    | ("key", INPUT_KEY_DESC) => {
                        let val = env.get_field(recv, name, desc)?.l()?;
                        self.backend.host_calls += 1;
                        Ok(Some(Produced::GlobalObject(val)))
                    }
                    ("order", "I") => {
                        let val = env.get_field(recv, "order", "I")?.i()?;
                        self.backend.host_calls += 1;
                        Ok(Some(Produced::Value(
                            Value::Int(val),
                            Arc::clone(&route.result),
                        )))
                    }
                    _ => Ok(None),
                };
            }
            if owner == KEY_CATEGORY && name == "id" && desc == IDENTIFIER_DESC {
                if self
                    .verified_client_record(env, recv, item_values::kind::KEY_CATEGORY)?
                    .is_none()
                {
                    return Ok(None);
                }
                let val = env.get_field(recv, "id", IDENTIFIER_DESC)?.l()?;
                self.backend.host_calls += 1;
                return Ok(Some(Produced::GlobalObject(val)));
            }
            if owner == INPUT_KEY {
                if self
                    .verified_client_record(env, recv, item_values::kind::INPUT_KEY)?
                    .is_none()
                {
                    return Ok(None);
                }
                return match (name, desc) {
                    ("name", STRING_DESC) | ("type", INPUT_TYPE_DESC) => {
                        let val = env.get_field(recv, name, desc)?.l()?;
                        self.backend.host_calls += 1;
                        Ok(Some(Produced::GlobalObject(val)))
                    }
                    ("value", "I") => {
                        let val = env.get_field(recv, "value", "I")?.i()?;
                        self.backend.host_calls += 1;
                        Ok(Some(Produced::Value(
                            Value::Int(val),
                            Arc::clone(&route.result),
                        )))
                    }
                    _ => Ok(None),
                };
            }
            if owner == KEY_EVENT && matches!(name, "key" | "keycode" | "modifiers") && desc == "I"
            {
                if self
                    .verified_client_record(env, recv, item_values::kind::KEY_EVENT)?
                    .is_none()
                {
                    return Ok(None);
                }
                let val = env.get_field(recv, name, "I")?.i()?;
                self.backend.host_calls += 1;
                return Ok(Some(Produced::Value(
                    Value::Int(val),
                    Arc::clone(&route.result),
                )));
            }
            return Ok(None);
        }

        // ---- Instance methods & constructors ----
        if route.kind != RouteKind::Virtual || recv.is_null() {
            return Ok(None);
        }

        // 1. InputConstants$Type.getOrCreate(int)
        if owner == INPUT_TYPE
            && name == "getOrCreate"
            && desc == "(I)Lcom/mojang/blaze3d/platform/InputConstants$Key;"
            && arity == 1
        {
            if self.input_key_init_hooked(env)? {
                return Ok(None);
            }
            let is_mouse = input_type_is_mouse(self, env, recv)?;
            let code = self.record_operand(env, args.unwrap(), 0, "I")?.i()?;
            let key = self.get_or_create_input_key(env, is_mouse, code)?;
            self.backend.host_calls += 1;
            return Ok(Some(Produced::GlobalObject(key)));
        }

        // 2. InputConstants$Key methods
        if owner == INPUT_KEY {
            if self
                .verified_client_record(env, recv, item_values::kind::INPUT_KEY)?
                .is_none()
            {
                return Ok(None);
            }
            if self.input_key_init_hooked(env)?
                || self.any_method_hooked(env, &[(INPUT_KEY, name, desc)])?
            {
                return Ok(None);
            }
            return match (name, desc, arity) {
                ("getType", "()Lcom/mojang/blaze3d/platform/InputConstants$Type;", 0) => {
                    let val = env.get_field(recv, "type", INPUT_TYPE_DESC)?.l()?;
                    self.backend.host_calls += 1;
                    Ok(Some(Produced::GlobalObject(val)))
                }
                ("getValue", "()I", 0) => {
                    let val = env.get_field(recv, "value", "I")?.i()?;
                    self.backend.host_calls += 1;
                    Ok(Some(Produced::Value(
                        Value::Int(val),
                        Arc::clone(&route.result),
                    )))
                }
                ("getName" | "toString", "()Ljava/lang/String;", 0) => {
                    let val = env.get_field(recv, "name", STRING_DESC)?.l()?;
                    self.backend.host_calls += 1;
                    Ok(Some(Produced::GlobalObject(val)))
                }
                ("equals", "(Ljava/lang/Object;)Z", 1) => {
                    let other = env.get_object_array_element(args.unwrap(), 0)?;
                    let eq = self.input_key_equals_verified(env, recv, &other)?;
                    env.delete_local_ref(other)?;
                    let Some(eq) = eq else {
                        return Ok(None);
                    };
                    self.backend.host_calls += 1;
                    Ok(Some(Produced::Value(
                        Value::Int(i32::from(eq)),
                        Arc::clone(&route.result),
                    )))
                }
                ("hashCode", "()I", 0) => {
                    let hash = self.input_key_hash_code(env, recv)?;
                    self.backend.host_calls += 1;
                    Ok(Some(Produced::Value(
                        Value::Int(hash),
                        Arc::clone(&route.result),
                    )))
                }
                ("getNumericKeyValue", "()Ljava/util/OptionalInt;", 0) => {
                    let code = env.get_field(recv, "value", "I")?.i()?;
                    self.backend.host_calls += 1;
                    Ok(Some(Produced::ClientKey(Call::OptionalInt(
                        input_key_numeric_value(code),
                    ))))
                }
                // `getDisplayName` needs SDL/Locale -> stays counted.
                _ => Ok(None),
            };
        }

        // 3. KeyMapping$Category constructor & methods
        if owner == KEY_CATEGORY {
            if name == "<init>" && desc == "(Lnet/minecraft/resources/Identifier;)V" && arity == 1 {
                if self.any_method_hooked(
                    env,
                    &[
                        (KEY_CATEGORY, "<clinit>", "()V"),
                        (KEY_CATEGORY, "<init>", desc),
                    ],
                )? {
                    return Ok(None);
                }
                let Some(recv_val) = receiver else {
                    return Ok(None);
                };
                if !java_allocated(recv_val)
                    || !matches!(recv_val, Value::Host(h) if h.class() == Some(KEY_CATEGORY))
                    || !self.is_instance_of(env, recv, KEY_CATEGORY)?
                {
                    return Ok(None);
                }
                let Some(recv_id) = self.handles.id(recv_val) else {
                    return Ok(None);
                };
                if self.handles.record(recv_id) != 0 {
                    return Ok(None);
                }
                let id_obj = self
                    .record_operand(env, args.unwrap(), 0, IDENTIFIER_DESC)?
                    .l()?;
                env.set_field(recv, "id", IDENTIFIER_DESC, JValue::Object(&id_obj))?;
                env.delete_local_ref(id_obj)?;
                self.handles
                    .mark_record(recv_id, item_values::kind::KEY_CATEGORY);
                self.backend.host_calls += 1;
                return Ok(Some(Produced::Value(
                    Value::Void,
                    Arc::clone(&route.result),
                )));
            }
            if self
                .verified_client_record(env, recv, item_values::kind::KEY_CATEGORY)?
                .is_none()
            {
                return Ok(None);
            }
            if self.any_method_hooked(
                env,
                &[
                    (KEY_CATEGORY, "<clinit>", "()V"),
                    (
                        KEY_CATEGORY,
                        "<init>",
                        "(Lnet/minecraft/resources/Identifier;)V",
                    ),
                    (KEY_CATEGORY, name, desc),
                ],
            )? {
                return Ok(None);
            }
            return match (name, desc, arity) {
                ("id", "()Lnet/minecraft/resources/Identifier;", 0) => {
                    let val = env.get_field(recv, "id", IDENTIFIER_DESC)?.l()?;
                    self.backend.host_calls += 1;
                    Ok(Some(Produced::GlobalObject(val)))
                }
                ("equals", "(Ljava/lang/Object;)Z", 1) => {
                    let other = env.get_object_array_element(args.unwrap(), 0)?;
                    if other.is_null() {
                        self.backend.host_calls += 1;
                        return Ok(Some(Produced::Value(
                            Value::Int(0),
                            Arc::clone(&route.result),
                        )));
                    }
                    self.refuse_placeholder_object(env, &other, "Ljava/lang/Object;")?;
                    if env.is_same_object(recv, &other)? {
                        env.delete_local_ref(other)?;
                        self.backend.host_calls += 1;
                        return Ok(Some(Produced::Value(
                            Value::Int(1),
                            Arc::clone(&route.result),
                        )));
                    }
                    if !self.is_instance_of(env, &other, KEY_CATEGORY)? {
                        env.delete_local_ref(other)?;
                        self.backend.host_calls += 1;
                        return Ok(Some(Produced::Value(
                            Value::Int(0),
                            Arc::clone(&route.result),
                        )));
                    }
                    if self
                        .verified_client_record(env, &other, item_values::kind::KEY_CATEGORY)?
                        .is_none()
                    {
                        env.delete_local_ref(other)?;
                        return Ok(None);
                    }
                    let a = env.get_field(recv, "id", IDENTIFIER_DESC)?.l()?;
                    let b = env.get_field(&other, "id", IDENTIFIER_DESC)?.l()?;
                    env.delete_local_ref(other)?;
                    self.backend.host_calls += 1;
                    if a.is_null() && b.is_null() {
                        return Ok(Some(Produced::Value(
                            Value::Int(1),
                            Arc::clone(&route.result),
                        )));
                    }
                    if a.is_null() || b.is_null() {
                        env.delete_local_ref(a)?;
                        env.delete_local_ref(b)?;
                        return Ok(Some(Produced::Value(
                            Value::Int(0),
                            Arc::clone(&route.result),
                        )));
                    }
                    Ok(Some(Produced::ClientKey(Call::CategoryEquals { a, b })))
                }
                ("hashCode", "()I", 0) => {
                    let id_obj = env.get_field(recv, "id", IDENTIFIER_DESC)?.l()?;
                    self.backend.host_calls += 1;
                    if id_obj.is_null() {
                        return Ok(Some(Produced::Value(
                            Value::Int(0),
                            Arc::clone(&route.result),
                        )));
                    }
                    Ok(Some(Produced::ClientKey(Call::CategoryHashCode {
                        id: id_obj,
                    })))
                }
                ("toString", "()Ljava/lang/String;", 0) => {
                    let id_obj = env.get_field(recv, "id", IDENTIFIER_DESC)?.l()?;
                    self.backend.host_calls += 1;
                    if id_obj.is_null() {
                        let s = env.new_string("Category[id=null]")?;
                        return Ok(Some(Produced::GlobalObject(s.into())));
                    }
                    Ok(Some(Produced::ClientKey(Call::CategoryToString {
                        id: id_obj,
                    })))
                }
                // `label()` stays counted (matches `KeyMapping.java.in` / `local_input_registry`).
                _ => Ok(None),
            };
        }

        // 4. KeyEvent constructor & record accessors
        if owner == KEY_EVENT {
            if name == "<init>" && desc == "(III)V" && arity == 3 {
                if self.any_method_hooked(
                    env,
                    &[(KEY_EVENT, "<clinit>", "()V"), (KEY_EVENT, "<init>", desc)],
                )? {
                    return Ok(None);
                }
                let Some(recv_val) = receiver else {
                    return Ok(None);
                };
                if !java_allocated(recv_val)
                    || !matches!(recv_val, Value::Host(h) if h.class() == Some(KEY_EVENT))
                    || !self.is_instance_of(env, recv, KEY_EVENT)?
                {
                    return Ok(None);
                }
                let Some(recv_id) = self.handles.id(recv_val) else {
                    return Ok(None);
                };
                if self.handles.record(recv_id) != 0 {
                    return Ok(None);
                }
                let args = args.unwrap();
                let key = self.record_operand(env, args, 0, "I")?.i()?;
                let keycode = self.record_operand(env, args, 1, "I")?.i()?;
                let modifiers = self.record_operand(env, args, 2, "I")?.i()?;
                env.set_field(recv, "key", "I", JValue::Int(key))?;
                env.set_field(recv, "keycode", "I", JValue::Int(keycode))?;
                env.set_field(recv, "modifiers", "I", JValue::Int(modifiers))?;
                self.handles
                    .mark_record(recv_id, item_values::kind::KEY_EVENT);
                self.backend.host_calls += 1;
                return Ok(Some(Produced::Value(
                    Value::Void,
                    Arc::clone(&route.result),
                )));
            }
            if self
                .verified_client_record(env, recv, item_values::kind::KEY_EVENT)?
                .is_none()
            {
                return Ok(None);
            }
            if self.any_method_hooked(
                env,
                &[
                    (KEY_EVENT, "<clinit>", "()V"),
                    (KEY_EVENT, "<init>", "(III)V"),
                    (KEY_EVENT, name, desc),
                ],
            )? {
                return Ok(None);
            }
            let field = match (name, desc, arity) {
                ("key" | "input", "()I", 0) => "key",
                ("keycode" | "shortcutKey", "()I", 0) => "keycode",
                ("modifiers", "()I", 0) => "modifiers",
                _ => return Ok(None),
            };
            let val = env.get_field(recv, field, "I")?.i()?;
            self.backend.host_calls += 1;
            return Ok(Some(Produced::Value(
                Value::Int(val),
                Arc::clone(&route.result),
            )));
        }

        // 5. ToggleKeyMapping constructors
        if owner == TOGGLE_KEY_MAPPING
            && name == "<init>"
            && matches!((desc, arity), (TOGGLE_CTOR_5, 5) | (TOGGLE_CTOR_6, 6))
        {
            if self.key_mapping_ctor_hooked(env)?
                || self.any_method_hooked(
                    env,
                    &[
                        (TOGGLE_KEY_MAPPING, "<clinit>", "()V"),
                        (TOGGLE_KEY_MAPPING, "<init>", TOGGLE_CTOR_5),
                        (TOGGLE_KEY_MAPPING, "<init>", TOGGLE_CTOR_6),
                    ],
                )?
            {
                return Ok(None);
            }
            let Some(recv_val) = receiver else {
                return Ok(None);
            };
            if !java_allocated(recv_val) || !self.is_instance_of(env, recv, TOGGLE_KEY_MAPPING)? {
                return Ok(None);
            }
            let Some(recv_id) = self.handles.id(recv_val) else {
                return Ok(None);
            };
            if self.handles.record(recv_id) != 0 {
                return Ok(None);
            }
            let args = args.unwrap();
            let name_obj = self.record_operand(env, args, 0, STRING_DESC)?.l()?;
            let (is_mouse, code, cat_idx, toggle_idx, restore_idx) = if arity == 5 {
                let code = self.record_operand(env, args, 1, "I")?.i()?;
                (false, code, 2, 3, 4)
            } else {
                let type_obj = self.record_operand(env, args, 1, INPUT_TYPE_DESC)?.l()?;
                if type_obj.is_null() {
                    env.delete_local_ref(name_obj)?;
                    return Err(Fail::Throw {
                        class: "java/lang/NullPointerException".into(),
                        message: Some(
                            "Cannot invoke \"com.mojang.blaze3d.platform.InputConstants$Type.getOrCreate(int)\" because \"type\" is null".into(),
                        ),
                    });
                }
                let mouse = input_type_is_mouse(self, env, &type_obj)?;
                env.delete_local_ref(type_obj)?;
                let code = self.record_operand(env, args, 2, "I")?.i()?;
                (mouse, code, 3, 4, 5)
            };
            let cat_obj = self
                .record_operand(env, args, cat_idx, KEY_CATEGORY_DESC)?
                .l()?;
            let needs_toggle = self
                .record_operand(env, args, toggle_idx, BOOLEAN_SUPPLIER_DESC)?
                .l()?;
            let should_restore = self.record_operand(env, args, restore_idx, "Z")?.z()?;
            let res = self.init_key_mapping_fields(
                env,
                recv,
                recv_id,
                &name_obj,
                is_mouse,
                code,
                &cat_obj,
                0,
                Some((&needs_toggle, should_restore)),
            );
            env.delete_local_ref(name_obj)?;
            env.delete_local_ref(cat_obj)?;
            env.delete_local_ref(needs_toggle)?;
            res?;
            self.backend.host_calls += 1;
            return Ok(Some(Produced::Value(
                Value::Void,
                Arc::clone(&route.result),
            )));
        }

        // 6. KeyMapping constructors & instance methods (including inherited calls typed as ToggleKeyMapping)
        if matches!(owner, KEY_MAPPING | TOGGLE_KEY_MAPPING) {
            if owner == KEY_MAPPING
                && name == "<init>"
                && matches!(
                    (desc, arity),
                    (KEY_CTOR_3, 3) | (KEY_CTOR_4, 4) | (KEY_CTOR_5, 5)
                )
            {
                if self.key_mapping_ctor_hooked(env)? {
                    return Ok(None);
                }
                let Some(recv_val) = receiver else {
                    return Ok(None);
                };
                if !java_allocated(recv_val) || !self.is_instance_of(env, recv, KEY_MAPPING)? {
                    return Ok(None);
                }
                let Some(recv_id) = self.handles.id(recv_val) else {
                    return Ok(None);
                };
                if self.handles.record(recv_id) != 0 {
                    return Ok(None);
                }
                let args = args.unwrap();
                let name_obj = self.record_operand(env, args, 0, STRING_DESC)?.l()?;
                let (is_mouse, code, cat_idx, order) = if arity == 3 {
                    let code = self.record_operand(env, args, 1, "I")?.i()?;
                    (false, code, 2, 0)
                } else {
                    let type_obj = self.record_operand(env, args, 1, INPUT_TYPE_DESC)?.l()?;
                    if type_obj.is_null() {
                        env.delete_local_ref(name_obj)?;
                        return Err(Fail::Throw {
                            class: "java/lang/NullPointerException".into(),
                            message: Some(
                                "Cannot invoke \"com.mojang.blaze3d.platform.InputConstants$Type.getOrCreate(int)\" because \"type\" is null".into(),
                            ),
                        });
                    }
                    let mouse = input_type_is_mouse(self, env, &type_obj)?;
                    env.delete_local_ref(type_obj)?;
                    let code = self.record_operand(env, args, 2, "I")?.i()?;
                    let order = if arity == 5 {
                        self.record_operand(env, args, 4, "I")?.i()?
                    } else {
                        0
                    };
                    (mouse, code, 3, order)
                };
                let cat_obj = self
                    .record_operand(env, args, cat_idx, KEY_CATEGORY_DESC)?
                    .l()?;
                let res = self.init_key_mapping_fields(
                    env, recv, recv_id, &name_obj, is_mouse, code, &cat_obj, order, None,
                );
                env.delete_local_ref(name_obj)?;
                env.delete_local_ref(cat_obj)?;
                res?;
                self.backend.host_calls += 1;
                return Ok(Some(Produced::Value(
                    Value::Void,
                    Arc::clone(&route.result),
                )));
            }
            if self
                .verified_client_record(env, recv, item_values::kind::KEY_MAPPING)?
                .is_none()
            {
                return Ok(None);
            }
            let is_toggle = owner == TOGGLE_KEY_MAPPING
                || self.is_instance_of(env, recv, TOGGLE_KEY_MAPPING)?;
            if self.any_method_hooked(
                env,
                &[(KEY_MAPPING, "<clinit>", "()V"), (KEY_MAPPING, name, desc)],
            )? || (is_toggle
                && self.any_method_hooked(
                    env,
                    &[
                        (TOGGLE_KEY_MAPPING, "<clinit>", "()V"),
                        (TOGGLE_KEY_MAPPING, name, desc),
                    ],
                )?)
            {
                return Ok(None);
            }
            return match (name, desc, arity) {
                ("getName", "()Ljava/lang/String;", 0) => {
                    let val = env.get_field(recv, "name", STRING_DESC)?.l()?;
                    self.backend.host_calls += 1;
                    Ok(Some(Produced::GlobalObject(val)))
                }
                ("getCategory", "()Lnet/minecraft/client/KeyMapping$Category;", 0) => {
                    let val = env.get_field(recv, "category", KEY_CATEGORY_DESC)?.l()?;
                    self.backend.host_calls += 1;
                    Ok(Some(Produced::GlobalObject(val)))
                }
                ("getDefaultKey", "()Lcom/mojang/blaze3d/platform/InputConstants$Key;", 0) => {
                    let val = env.get_field(recv, "defaultKey", INPUT_KEY_DESC)?.l()?;
                    self.backend.host_calls += 1;
                    Ok(Some(Produced::GlobalObject(val)))
                }
                ("setKey", "(Lcom/mojang/blaze3d/platform/InputConstants$Key;)V", 1) => {
                    let val = self
                        .record_operand(env, args.unwrap(), 0, INPUT_KEY_DESC)?
                        .l()?;
                    env.set_field(recv, "key", INPUT_KEY_DESC, JValue::Object(&val))?;
                    env.delete_local_ref(val)?;
                    self.backend.host_calls += 1;
                    Ok(Some(Produced::Value(
                        Value::Void,
                        Arc::clone(&route.result),
                    )))
                }
                ("isUnbound", "()Z", 0) => {
                    if self.any_method_hooked(
                        env,
                        &[
                            (INPUT_CONSTANTS, "<clinit>", "()V"),
                            (INPUT_KEY, "equals", "(Ljava/lang/Object;)Z"),
                        ],
                    )? {
                        return Ok(None);
                    }
                    let key = env.get_field(recv, "key", INPUT_KEY_DESC)?.l()?;
                    if key.is_null() {
                        return Err(Fail::Throw {
                            class: "java/lang/NullPointerException".into(),
                            message: Some(
                                "Cannot invoke \"com.mojang.blaze3d.platform.InputConstants$Key.equals(Object)\" because \"this.key\" is null".into(),
                            ),
                        });
                    }
                    if self
                        .verified_client_record(env, &key, item_values::kind::INPUT_KEY)?
                        .is_none()
                    {
                        env.delete_local_ref(key)?;
                        return Ok(None);
                    }
                    let unbound = self.input_key_is_unknown(env, &key)?;
                    env.delete_local_ref(key)?;
                    self.backend.host_calls += 1;
                    Ok(Some(Produced::Value(
                        Value::Int(i32::from(unbound)),
                        Arc::clone(&route.result),
                    )))
                }
                ("isDefault", "()Z", 0) => {
                    if self
                        .any_method_hooked(env, &[(INPUT_KEY, "equals", "(Ljava/lang/Object;)Z")])?
                    {
                        return Ok(None);
                    }
                    let key = env.get_field(recv, "key", INPUT_KEY_DESC)?.l()?;
                    if key.is_null() {
                        return Err(Fail::Throw {
                            class: "java/lang/NullPointerException".into(),
                            message: Some(
                                "Cannot invoke \"com.mojang.blaze3d.platform.InputConstants$Key.equals(Object)\" because \"this.key\" is null".into(),
                            ),
                        });
                    }
                    let def = env.get_field(recv, "defaultKey", INPUT_KEY_DESC)?.l()?;
                    if self
                        .verified_client_record(env, &key, item_values::kind::INPUT_KEY)?
                        .is_none()
                    {
                        env.delete_local_ref(key)?;
                        env.delete_local_ref(def)?;
                        return Ok(None);
                    }
                    let eq = self.input_key_equals_verified(env, &key, &def)?;
                    env.delete_local_ref(key)?;
                    env.delete_local_ref(def)?;
                    let Some(eq) = eq else {
                        return Ok(None);
                    };
                    self.backend.host_calls += 1;
                    Ok(Some(Produced::Value(
                        Value::Int(i32::from(eq)),
                        Arc::clone(&route.result),
                    )))
                }
                ("saveString", "()Ljava/lang/String;", 0) => {
                    if self
                        .any_method_hooked(env, &[(INPUT_KEY, "getName", "()Ljava/lang/String;")])?
                    {
                        return Ok(None);
                    }
                    let key = env.get_field(recv, "key", INPUT_KEY_DESC)?.l()?;
                    if key.is_null() {
                        return Err(Fail::Throw {
                            class: "java/lang/NullPointerException".into(),
                            message: Some(
                                "Cannot invoke \"com.mojang.blaze3d.platform.InputConstants$Key.getName()\" because \"this.key\" is null".into(),
                            ),
                        });
                    }
                    if self
                        .verified_client_record(env, &key, item_values::kind::INPUT_KEY)?
                        .is_none()
                    {
                        env.delete_local_ref(key)?;
                        return Ok(None);
                    }
                    let name = env.get_field(&key, "name", STRING_DESC)?.l()?;
                    env.delete_local_ref(key)?;
                    self.backend.host_calls += 1;
                    Ok(Some(Produced::GlobalObject(name)))
                }
                ("matches", "(Lcom/mojang/blaze3d/platform/InputConstants$Key;)Z", 1) => {
                    if !key_mapping_unoverridden(env, recv, "isUnbound")?
                        || self.any_method_hooked(
                            env,
                            &[
                                (KEY_MAPPING, "isUnbound", "()Z"),
                                (INPUT_CONSTANTS, "<clinit>", "()V"),
                                (INPUT_KEY, "equals", "(Ljava/lang/Object;)Z"),
                            ],
                        )?
                    {
                        return Ok(None);
                    }
                    let key = env.get_field(recv, "key", INPUT_KEY_DESC)?.l()?;
                    if key.is_null() {
                        return Err(Fail::Throw {
                            class: "java/lang/NullPointerException".into(),
                            message: Some(
                                "Cannot invoke \"com.mojang.blaze3d.platform.InputConstants$Key.equals(Object)\" because \"this.key\" is null".into(),
                            ),
                        });
                    }
                    if self
                        .verified_client_record(env, &key, item_values::kind::INPUT_KEY)?
                        .is_none()
                    {
                        env.delete_local_ref(key)?;
                        return Ok(None);
                    }
                    let arg = env.get_object_array_element(args.unwrap(), 0)?;
                    let eq = self.input_key_equals_verified(env, &key, &arg)?;
                    env.delete_local_ref(arg)?;
                    let Some(eq) = eq else {
                        env.delete_local_ref(key)?;
                        return Ok(None);
                    };
                    let matched = eq && !self.input_key_is_unknown(env, &key)?;
                    env.delete_local_ref(key)?;
                    self.backend.host_calls += 1;
                    Ok(Some(Produced::Value(
                        Value::Int(i32::from(matched)),
                        Arc::clone(&route.result),
                    )))
                }
                ("matches", "(Lnet/minecraft/client/input/KeyEvent;)Z", 1) => {
                    if !key_mapping_unoverridden(env, recv, "isUnbound")?
                        || self.any_method_hooked(
                            env,
                            &[
                                (KEY_MAPPING, "isUnbound", "()Z"),
                                (INPUT_CONSTANTS, "<clinit>", "()V"),
                                (
                                    INPUT_KEY,
                                    "getType",
                                    "()Lcom/mojang/blaze3d/platform/InputConstants$Type;",
                                ),
                                (INPUT_KEY, "getValue", "()I"),
                                (INPUT_KEY, "equals", "(Ljava/lang/Object;)Z"),
                                (KEY_EVENT, "key", "()I"),
                            ],
                        )?
                    {
                        return Ok(None);
                    }
                    let key = env.get_field(recv, "key", INPUT_KEY_DESC)?.l()?;
                    if key.is_null() {
                        return Err(Fail::Throw {
                            class: "java/lang/NullPointerException".into(),
                            message: Some(
                                "Cannot invoke \"com.mojang.blaze3d.platform.InputConstants$Key.getType()\" because \"this.key\" is null".into(),
                            ),
                        });
                    }
                    if self
                        .verified_client_record(env, &key, item_values::kind::INPUT_KEY)?
                        .is_none()
                    {
                        env.delete_local_ref(key)?;
                        return Ok(None);
                    }
                    let event = env.get_object_array_element(args.unwrap(), 0)?;
                    if !event.is_null() {
                        self.refuse_placeholder_object(env, &event, KEY_EVENT_DESC)?;
                    }
                    let type_obj = env.get_field(&key, "type", INPUT_TYPE_DESC)?.l()?;
                    let is_kbd = !type_obj.is_null() && !input_type_is_mouse(self, env, &type_obj)?;
                    env.delete_local_ref(type_obj)?;
                    if !is_kbd {
                        env.delete_local_ref(key)?;
                        env.delete_local_ref(event)?;
                        self.backend.host_calls += 1;
                        return Ok(Some(Produced::Value(
                            Value::Int(0),
                            Arc::clone(&route.result),
                        )));
                    }
                    if event.is_null() {
                        env.delete_local_ref(key)?;
                        return Err(Fail::Throw {
                            class: "java/lang/NullPointerException".into(),
                            message: Some(
                                "Cannot invoke \"net.minecraft.client.input.KeyEvent.key()\" because \"event\" is null".into(),
                            ),
                        });
                    }
                    self.refuse_placeholder_object(env, &event, KEY_EVENT_DESC)?;
                    if self
                        .verified_client_record(env, &event, item_values::kind::KEY_EVENT)?
                        .is_none()
                    {
                        env.delete_local_ref(key)?;
                        env.delete_local_ref(event)?;
                        return Ok(None);
                    }
                    let event_key = env.get_field(&event, "key", "I")?.i()?;
                    env.delete_local_ref(event)?;
                    let key_val = env.get_field(&key, "value", "I")?.i()?;
                    let matched = key_val == event_key && !self.input_key_is_unknown(env, &key)?;
                    env.delete_local_ref(key)?;
                    self.backend.host_calls += 1;
                    Ok(Some(Produced::Value(
                        Value::Int(i32::from(matched)),
                        Arc::clone(&route.result),
                    )))
                }
                ("same", "(Lnet/minecraft/client/KeyMapping;)Z", 1) => {
                    if self
                        .any_method_hooked(env, &[(INPUT_KEY, "equals", "(Ljava/lang/Object;)Z")])?
                    {
                        return Ok(None);
                    }
                    let other = env.get_object_array_element(args.unwrap(), 0)?;
                    if other.is_null() {
                        return Err(Fail::Throw {
                            class: "java/lang/NullPointerException".into(),
                            message: Some(
                                "Cannot read field \"key\" because \"other\" is null".into(),
                            ),
                        });
                    }
                    self.refuse_placeholder_object(env, &other, KEY_MAPPING_DESC)?;
                    if self
                        .verified_client_record(env, &other, item_values::kind::KEY_MAPPING)?
                        .is_none()
                    {
                        env.delete_local_ref(other)?;
                        return Ok(None);
                    }
                    let key = env.get_field(recv, "key", INPUT_KEY_DESC)?.l()?;
                    if key.is_null() {
                        env.delete_local_ref(other)?;
                        return Err(Fail::Throw {
                            class: "java/lang/NullPointerException".into(),
                            message: Some(
                                "Cannot invoke \"com.mojang.blaze3d.platform.InputConstants$Key.equals(Object)\" because \"this.key\" is null".into(),
                            ),
                        });
                    }
                    let other_key = env.get_field(&other, "key", INPUT_KEY_DESC)?.l()?;
                    env.delete_local_ref(other)?;
                    if self
                        .verified_client_record(env, &key, item_values::kind::INPUT_KEY)?
                        .is_none()
                    {
                        env.delete_local_ref(key)?;
                        env.delete_local_ref(other_key)?;
                        return Ok(None);
                    }
                    let eq = self.input_key_equals_verified(env, &key, &other_key)?;
                    env.delete_local_ref(key)?;
                    env.delete_local_ref(other_key)?;
                    let Some(eq) = eq else {
                        return Ok(None);
                    };
                    self.backend.host_calls += 1;
                    Ok(Some(Produced::Value(
                        Value::Int(i32::from(eq)),
                        Arc::clone(&route.result),
                    )))
                }
                _ => Ok(None),
            };
        }

        Ok(None)
    }

    /// Object-lane entry point (`lanes.rs::object*`) for client-key routes: delegates to the
    /// exact same logic as `client_key_answer` by materializing handle arguments into a temporary
    /// `Object[]`, keeping both bridge transports 100% consistent.
    pub(super) fn client_key_object_lane<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        recv: i64,
        args: &[i64],
    ) -> Result<Option<Produced<'l>>, Fail> {
        if !is_client_key_owner(&route.member.owner) || !self.client_key_ready(env)? {
            return Ok(None);
        }
        let receiver_val = if recv == 0 {
            None
        } else {
            self.handles.get(recv).cloned()
        };
        let recv_obj = if recv == 0 {
            JObject::null()
        } else {
            let obj = object_for_id(env, recv)?;
            if obj.is_null() {
                return Err(Fail::Refuse("stale client key receiver handle".into()));
            }
            obj
        };
        let boxed = self.box_lane_args(env, route, args)?;
        let result =
            self.client_key_answer(env, route, receiver_val.as_ref(), &recv_obj, boxed.as_ref());
        if let Some(arr) = boxed {
            env.delete_local_ref(arr)?;
        }
        if !recv_obj.is_null() {
            env.delete_local_ref(recv_obj)?;
        }
        result
    }

    /// Scalar-lane entry point (`lanes.rs::invoke`) for client-key routes (`getValue`,
    /// `hashCode`, `equals`, `isUnbound`, `isDefault`, `matches`, `same`, `setKey`, constructors).
    pub(super) fn client_key_scalar_lane(
        &mut self,
        env: &mut JNIEnv,
        route: &Route,
        recv: i64,
        args: &[i64],
    ) -> Result<Option<i64>, Fail> {
        if route.reference_result()
            || !is_client_key_owner(&route.member.owner)
            || !self.client_key_ready(env)?
        {
            return Ok(None);
        }
        let receiver_val = if recv == 0 {
            None
        } else {
            self.handles.get(recv).cloned()
        };
        let recv_obj = if recv == 0 {
            JObject::null()
        } else {
            let obj = object_for_id(env, recv)?;
            if obj.is_null() {
                return Err(Fail::Refuse("stale client key receiver handle".into()));
            }
            obj
        };
        let boxed = self.box_lane_args(env, route, args)?;
        let answer =
            self.client_key_answer(env, route, receiver_val.as_ref(), &recv_obj, boxed.as_ref());
        if let Some(arr) = boxed {
            env.delete_local_ref(arr)?;
        }
        if !recv_obj.is_null() {
            env.delete_local_ref(recv_obj)?;
        }
        match answer? {
            None => Ok(None),
            Some(Produced::Value(Value::Void, _)) => Ok(Some(0)),
            Some(Produced::Value(Value::Int(x), _)) => Ok(Some(i64::from(x))),
            // `Category.equals` / `Category.hashCode` with non-null `Identifier` delegate to
            // `Objects.equals` / `Identifier.hashCode`, which cannot run while `STATE` is held.
            Some(Produced::ClientKey(Call::CategoryEquals { a, b })) => {
                // Direct host-identifier comparison avoids reentrancy on the scalar lane.
                let va = self.decode_value(env, &a, IDENTIFIER_DESC)?;
                let vb = self.decode_value(env, &b, IDENTIFIER_DESC)?;
                env.delete_local_ref(a)?;
                env.delete_local_ref(b)?;
                match (&va, &vb) {
                    (Value::Host(ha), Value::Host(hb))
                        if ha.kind() == HostKind::Identifier
                            && hb.kind() == HostKind::Identifier
                            && !self.any_method_hooked(
                                env,
                                &[(IDENTIFIER, "equals", "(Ljava/lang/Object;)Z")],
                            )? =>
                    {
                        Ok(Some(i64::from(ha.key() == hb.key())))
                    }
                    _ => Ok(None),
                }
            }
            Some(Produced::ClientKey(Call::CategoryHashCode { id })) => {
                let vid = self.decode_value(env, &id, IDENTIFIER_DESC)?;
                env.delete_local_ref(id)?;
                match &vid {
                    Value::Host(h)
                        if h.kind() == HostKind::Identifier
                            && !self
                                .any_method_hooked(env, &[(IDENTIFIER, "hashCode", "()I")])? =>
                    {
                        Ok(Some(i64::from(
                            horizon_native_java::client_surface::identifier_hash(h.key()),
                        )))
                    }
                    _ => Ok(None),
                }
            }
            _ => Ok(None),
        }
    }

    fn box_lane_args<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        args: &[i64],
    ) -> Result<Option<JObjectArray<'l>>, Fail> {
        if args.is_empty() {
            return Ok(None);
        }
        if args.len() != route.param_codes.len() {
            return Err(Fail::Refuse("client key lane arity mismatch".into()));
        }
        let arr = env.new_object_array(args.len() as i32, "java/lang/Object", JObject::null())?;
        for (i, (&code, &raw)) in route.param_codes.iter().zip(args.iter()).enumerate() {
            let elem: JObject = match code {
                b'I' => env
                    .call_static_method(
                        "java/lang/Integer",
                        "valueOf",
                        "(I)Ljava/lang/Integer;",
                        &[JValue::Int(raw as i32)],
                    )?
                    .l()?,
                b'Z' => env
                    .call_static_method(
                        "java/lang/Boolean",
                        "valueOf",
                        "(Z)Ljava/lang/Boolean;",
                        &[JValue::Bool(u8::from(raw != 0))],
                    )?
                    .l()?,
                b'L' | b'[' => {
                    if raw == 0 {
                        JObject::null()
                    } else {
                        let obj = object_for_id(env, raw)?;
                        if obj.is_null() {
                            return Err(Fail::Refuse("stale client key argument handle".into()));
                        }
                        obj
                    }
                }
                _ => {
                    env.delete_local_ref(arr)?;
                    return Err(Fail::Refuse("unsupported client key lane param".into()));
                }
            };
            env.set_object_array_element(&arr, i as i32, &elem)?;
            if !elem.is_null() {
                env.delete_local_ref(elem)?;
            }
        }
        Ok(Some(arr))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_key_owner_matches_only_the_nine_modelled_classes() {
        for owner in [
            INPUT_CONSTANTS,
            INPUT_KEY,
            INPUT_TYPE,
            KEY_MAPPING,
            KEY_CATEGORY,
            TOGGLE_KEY_MAPPING,
            KEY_EVENT,
            KEY_HELPER,
            KEY_REGISTRY_IMPL,
        ] {
            assert!(is_client_key_owner(owner), "missing {owner}");
        }
        for other in [
            "net/minecraft/client/Minecraft",
            "net/minecraft/client/Options",
            "net/minecraft/resources/Identifier",
            "com/mojang/blaze3d/platform/Window",
        ] {
            assert!(!is_client_key_owner(other), "unexpected {other}");
        }
    }

    #[test]
    fn session_default_seeds_all_eight_vanilla_categories() {
        let session = Session::default();
        assert_eq!(session.registered_categories.len(), 8);
        assert!(!session.registered_null_category);
        for &(_, path) in VANILLA_CATEGORY_CONSTANTS {
            assert!(
                session
                    .registered_categories
                    .contains(&format!("minecraft:{path}")),
                "missing minecraft:{path}"
            );
        }
    }
}
