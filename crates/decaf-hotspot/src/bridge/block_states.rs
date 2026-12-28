//! Materialize a verified block definition as one Java object graph.
//! Java owns the cycle, so repeated reads keep reference identity even
//! across a collection and a discarded unregistered block is collectible.

use super::*;
use hotspot_api::blocks::{BlockHooks, DEFINITION, PropertySource, STATE};
mod enum_property;
pub(crate) use enum_property::EnumProperty;

const BLOCK: &str = "net/minecraft/world/level/block/Block";
const PANE: &str = "net/minecraft/world/level/block/StainedGlassPaneBlock";
const DEF_DESC: &str = "Lnet/minecraft/world/level/block/state/StateDefinition;";
const STATE_DESC: &str = "Lnet/minecraft/world/level/block/state/BlockState;";
const LIST: &str = "com/google/common/collect/ImmutableList";
const LIST_DESC: &str = "Lcom/google/common/collect/ImmutableList;";

/// The class `owner` as the receiver's defining loader already loaded it, if
/// that class has completed initialization; otherwise `None`. Never loads or
/// initializes anything: `ClassLoader.findLoadedClass` (protected; JNI calls
/// ignore access) only answers classes this loader recorded, and the status
/// comes from JVMTI.
fn initialized_holder<'l>(
    env: &mut JNIEnv<'l>,
    recv: &JObject,
    owner: &str,
) -> Result<Option<JClass<'l>>, Fail> {
    let class = env.get_object_class(recv)?;
    let loader = env
        .call_method(&class, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])?
        .l()?;
    env.delete_local_ref(class)?;
    if loader.is_null() {
        return Ok(None);
    }
    let name = env.new_string(owner.replace('/', "."))?;
    let found = env
        .call_method(
            &loader,
            "findLoadedClass",
            "(Ljava/lang/String;)Ljava/lang/Class;",
            &[JValue::Object(&name)],
        )?
        .l()?;
    env.delete_local_ref(name)?;
    env.delete_local_ref(loader)?;
    if found.is_null() {
        return Ok(None);
    }
    let found = JClass::from(found);
    if !class_initialized(env, &found)? {
        env.delete_local_ref(found)?;
        return Ok(None);
    }
    Ok(Some(found))
}

/// The object a declared static holds now: a receiver-chain field at its
/// declaring depth, or a field of an initialized holder class. `None` when
/// the live class is not the planned one, or the source reads no field.
fn static_object<'l>(
    env: &mut JNIEnv<'l>,
    recv: &JObject,
    chain: &mut Vec<JClass<'l>>,
    source: &PropertySource,
) -> Result<Option<JObject<'l>>, Fail> {
    match source {
        PropertySource::Static { depth, field } => {
            while chain.len() <= *depth {
                let Some(parent) = env.get_superclass(chain.last().expect("receiver class"))?
                else {
                    return Ok(None);
                };
                chain.push(parent);
            }
            let cls = &chain[*depth];
            let name = JString::from(
                env.call_method(cls, "getName", "()Ljava/lang/String;", &[])?
                    .l()?,
            );
            let actual: String = env.get_string(&name)?.into();
            env.delete_local_ref(name)?;
            if actual.replace('.', "/") != field.owner {
                return Ok(None);
            }
            Ok(Some(
                env.get_static_field(cls, &field.name, &field.descriptor)?
                    .l()?,
            ))
        }
        PropertySource::Foreign { field } => {
            let Some(holder) = initialized_holder(env, recv, &field.owner)? else {
                return Ok(None);
            };
            let object = env
                .get_static_field(&holder, &field.name, &field.descriptor)?
                .l()?;
            env.delete_local_ref(holder)?;
            Ok(Some(object))
        }
        PropertySource::Element { .. } | PropertySource::Captured(_) => Ok(None),
    }
}

/// One element of a live property array. `None` for a null array, an array
/// of another runtime class than its field declares, an index past its end
/// or a null element: the real constructor would throw for most of these,
/// and none of them names a property.
fn array_element<'l>(
    env: &mut JNIEnv<'l>,
    array: JObject<'l>,
    descriptor: &str,
    index: usize,
) -> Result<Option<JObject<'l>>, Fail> {
    if array.is_null() {
        return Ok(None);
    }
    let class = env.get_object_class(&array)?;
    let name = JString::from(
        env.call_method(&class, "getName", "()Ljava/lang/String;", &[])?
            .l()?,
    );
    env.delete_local_ref(class)?;
    let actual: String = env.get_string(&name)?.into();
    env.delete_local_ref(name)?;
    // Class.getName of an array class is its descriptor, with dots.
    if !descriptor.starts_with('[') || actual.replace('.', "/") != descriptor {
        return Ok(None);
    }
    let array = JObjectArray::from(array);
    if index >= env.get_array_length(&array)? as usize {
        return Ok(None);
    }
    let element = env.get_object_array_element(&array, index as i32)?;
    env.delete_local_ref(array)?;
    Ok((!element.is_null()).then_some(element))
}

/// JVMTI `GetClassStatus` & `JVMTI_CLASS_STATUS_INITIALIZED` (4). JDK 25's
/// jvmti.h: `GetClassStatus` is function 49 of `jvmtiInterface_1`, slot 48
/// after `reserved1`; it needs no capability. One environment per process,
/// since every `GetEnv` creates a new one. No environment: not initialized.
fn class_initialized(env: &JNIEnv, class: &JClass) -> Result<bool, Fail> {
    use std::ffi::c_void;
    use std::sync::OnceLock;
    const JVMTI_VERSION_1_2: i32 = 0x3001_0200;
    static JVMTI: OnceLock<usize> = OnceLock::new();
    let jvmti = *JVMTI.get_or_init(|| {
        let Ok(vm) = env.get_java_vm() else {
            return 0;
        };
        let raw = vm.get_java_vm_pointer();
        let mut jvmti: *mut c_void = std::ptr::null_mut();
        // SAFETY: `raw` is this process's live JavaVM; GetEnv only writes
        // the out pointer.
        let rc = unsafe {
            match (**raw).GetEnv {
                Some(get_env) => get_env(raw, &mut jvmti, JVMTI_VERSION_1_2),
                None => -1,
            }
        };
        if rc == 0 { jvmti as usize } else { 0 }
    });
    if jvmti == 0 {
        return Ok(false);
    }
    type GetClassStatus = unsafe extern "system" fn(*mut c_void, jni::sys::jclass, *mut i32) -> i32;
    let mut status = 0i32;
    // SAFETY: a jvmtiEnv points at its function table; slot 48 is
    // GetClassStatus(env, klass, status_ptr) in every JVMTI 1.x table.
    let error = unsafe {
        let table = *(jvmti as *const *const *const c_void);
        let function = *table.add(48);
        if function.is_null() {
            return Ok(false);
        }
        let get: GetClassStatus = std::mem::transmute(function);
        get(jvmti as *mut c_void, class.as_raw(), &mut status)
    };
    Ok(error == 0 && status & 4 != 0)
}

#[cfg(test)]
thread_local! {
    /// How many [`link_fault`] points still pass before one throws.
    pub(super) static LINK_FAULT: std::cell::Cell<Option<usize>> =
        const { std::cell::Cell::new(None) };
}

/// Throw the armed `OutOfMemoryError` once.
#[cfg(test)]
fn link_fault(env: &mut JNIEnv) -> Result<(), Fail> {
    match LINK_FAULT.take() {
        Some(0) => {
            env.throw_new("java/lang/OutOfMemoryError", "block state link")?;
            Err(Fail::Jni)
        }
        left => {
            LINK_FAULT.set(left.map(|left| left - 1));
            Ok(())
        }
    }
}

pub(super) fn state_handle(handle: &HostRef) -> bool {
    matches!(
        handle.kind(),
        HostKind::JvmBlockDefinition | HostKind::JvmBlockState
    )
}

impl Backend {
    /// A proved `setValue` on a vanilla block's state and the type it crosses as: the member
    /// declares `Object`, and the state it returns is a `BlockState`.
    pub(super) fn vanilla_state_set(
        &mut self,
        member: &MethodRef,
        state: &Value,
        args: &[Value],
    ) -> Option<(Value, Arc<str>)> {
        let answer = self
            .model_context()
            .vanilla_state_set(member, state, args)?;
        self.host_calls += 1;
        Some((answer, STATE_DESC.into()))
    }
}

impl State {
    fn captured_property_shim(env: &mut JNIEnv, class: &str) -> Result<bool, Fail> {
        let name = env.new_string(class)?;
        let verified = env
            .call_static_method(
                "decaf/rt/Carriers",
                "isCapturedBlockStateProperty",
                "(Ljava/lang/String;)Z",
                &[JValue::Object(&name)],
            )?
            .z()?;
        env.delete_local_ref(name)?;
        Ok(verified)
    }

    /// A primitive decoder accepts other numeric boxes, and even Boolean.
    /// Only Integer is the ABI used by the shim for the two bounds.
    pub(super) fn property_operands(
        &mut self,
        env: &mut JNIEnv,
        raw: &JObjectArray,
        count: usize,
    ) -> Result<bool, Fail> {
        if !matches!(count, 1 | 3) || env.get_array_length(raw)? as usize != count {
            return Ok(false);
        }
        for index in 0..count {
            let class = if index == 0 {
                "java/lang/String"
            } else {
                "java/lang/Integer"
            };
            let arg = env.get_object_array_element(raw, index as i32)?;
            if arg.is_null() || !self.is_instance_of(env, &arg, class)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Only actual boxed ABI operands from the pinned factory qualify.
    /// Unknown calls, incorrect arities and unsupported domains continue
    /// through the ordinary model route.
    pub(super) fn created_property(
        &mut self,
        env: &mut JNIEnv,
        route: &Route,
        recv: &JObject,
        raw: Option<&JObjectArray>,
        args: &[Value],
    ) -> Result<Option<Value>, Fail> {
        if route.kind != RouteKind::Static
            || !recv.is_null()
            || route.member.name != "create"
            || !matches!(
                route.member.owner.as_str(),
                BOOLEAN_PROPERTY | INTEGER_PROPERTY
            )
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
        {
            return Ok(None);
        }
        let Some(raw) = raw else { return Ok(None) };
        let Some(value) = hotspot_api::blocks::factory(self.session_id, &route.member, args) else {
            return Ok(None);
        };
        if route.member.owner == INTEGER_PROPERTY
            && !self.backend.host().can_capture_property_bounds()
            && !env
                .call_static_method(
                    "decaf/rt/IntegerBounds",
                    "verified",
                    "([Ljava/lang/Object;)Z",
                    &[JValue::Object(raw)],
                )?
                .z()?
        {
            return Ok(None);
        }
        if !self.property_operands(env, raw, args.len())? {
            return Ok(None);
        }
        if !matches!(&value,Value::Host(property) if self.exact_shim_class(property).is_some()) {
            return Ok(None);
        }
        self.backend.host_calls += 1;
        Ok(Some(value))
    }

    /// After a counted number, a block builder's setter records its numbers only when the mod's
    /// own call instruction pushes them as constants (`decaf.rt.BlockNumbers`). For the call
    /// dispatched next only: the caller clears it.
    pub(super) fn prove_block_numbers(
        &mut self,
        env: &mut JNIEnv,
        route: &Route,
        receiver: Option<&Value>,
        raw: Option<&JObjectArray>,
    ) -> Result<(), Fail> {
        let (Some(receiver), Some(raw)) = (receiver, raw.filter(|array| !array.is_null())) else {
            return Ok(());
        };
        if route.kind != RouteKind::Virtual
            || !self
                .backend
                .host()
                .wants_block_number_proof(&route.member, receiver)
            || !self.pinned_fabric_surface()
            || env.get_array_length(raw)? as usize != route.params.len()
        {
            return Ok(());
        }
        let name = env.new_string(&route.member.name)?;
        let descriptor = env.new_string(&route.member.descriptor)?;
        let literal = env
            .call_static_method(
                "decaf/rt/BlockNumbers",
                "verified",
                "([Ljava/lang/Object;Ljava/lang/String;Ljava/lang/String;)Z",
                &[
                    JValue::Object(raw),
                    JValue::Object(&name),
                    JValue::Object(&descriptor),
                ],
            )?
            .z()?;
        env.delete_local_ref(name)?;
        env.delete_local_ref(descriptor)?;
        if literal {
            self.backend.host().prove_block_numbers(&route.member);
        }
        Ok(())
    }

    /// Inspect the receiver too. A leaf can call registerDefaultState after
    /// construction even when every superclass uses it only in a constructor.
    /// Class.getName does not dispatch to the mod.
    pub(super) fn constructor_hooks(
        &mut self,
        env: &mut JNIEnv,
        recv: &JObject,
        receiver: &Value,
        ctor: &MethodRef,
    ) -> Result<BlockHooks, Fail> {
        let mut bases = Vec::new();
        let mut class = env.get_object_class(recv)?;
        loop {
            let name = JString::from(
                env.call_method(&class, "getName", "()Ljava/lang/String;", &[])?
                    .l()?,
            );
            let internal = string_value(env, &name)?.replace('.', "/");
            env.delete_local_ref(name)?;
            if internal == "java/lang/Object" {
                break;
            }
            bases.push(internal);
            let Some(parent) = env.get_superclass(&class)? else {
                break;
            };
            env.delete_local_ref(class)?;
            class = parent;
        }
        env.delete_local_ref(class)?;
        let hooks = self
            .backend
            .model_context()
            .constructor_hooks(ctor, &bases)
            .map_err(native_fail)?;
        let intercepted = hooks.intercepted_calls(ctor);
        self.backend.host_calls += intercepted as u64;
        if !hooks.graph && intercepted != 0 {
            self.backend.default_writes_open =
                Some((receiver.clone(), ctor.clone(), hooks.clone()));
        }
        Ok(hooks)
    }

    /// The end of a boxed call, however it ended: count the `registerDefaultState` calls of the
    /// block constructor it ran, unless the selected handler is proved to leave this block alone
    /// and the state its constructors registered is known. Then the default is answered as the
    /// game keeps it, and nothing is unknown.
    pub(super) fn settle_default_writes(&mut self) -> Result<(), Fail> {
        let Some((receiver, ctor, hooks)) = self.backend.default_writes_open.take() else {
            return Ok(());
        };
        if self.backend.host().constructor_default_kept(&receiver) {
            // The handler still ran in the game: the file epoch hears of it as before.
            self.backend.note_hooked_members(&[(
                BLOCK,
                "registerDefaultState",
                "(Lnet/minecraft/world/level/block/state/BlockState;)V",
            )]);
            return Ok(());
        }
        self.backend
            .model_context()
            .count_default_writes(&ctor, &hooks)
            .map_err(native_fail)
    }

    fn count_block_call(&mut self, member: &MethodRef) -> Result<(), Fail> {
        self.backend.host_calls += 1;
        // w1220 P5 stage 2: under the game file-effect proofs (`effect_proofs.rs`).
        self.backend.record_counted_member(member)
    }

    /// Called after the ordinary constructor route, including its counts.
    /// Read only static final fields declared in the already-initialized
    /// receiver chain or an initialized holder, and elements of such
    /// arrays as they are now. Use the actual JVM objects, never alias guesses
    /// from field names or a synthesized run of the mod's initializer.
    pub(super) fn capture_block_definition(
        &mut self,
        env: &mut JNIEnv,
        (route, hooks): (&Route, BlockHooks),
        receiver: &Value,
        recv: &JObject,
        args: &[Value],
        raw: Option<&JObjectArray>,
    ) -> Result<(), Fail> {
        if !java_allocated(receiver)
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
        {
            return Ok(());
        }
        if hotspot_api::blocks::chest_constructor(&route.member) {
            let Some(raw) = raw else { return Ok(()) };
            if env.get_array_length(raw)? != 2 {
                return Ok(());
            }
            let supplier = env.get_object_array_element(raw, 1)?;
            if supplier.is_null()
                || !self.is_instance_of(env, &supplier, "java/util/function/Supplier")?
            {
                return Ok(());
            }
        }
        let Some(plan) =
            self.backend
                .model_context()
                .block_declaration(hooks, &route.member, receiver, args)
        else {
            return Ok(());
        };
        if !self.is_instance_of(env, recv, BLOCK)? {
            return Ok(());
        }
        let mut values = Vec::with_capacity(plan.fields().len());
        let mut chain = vec![env.get_object_class(recv)?];
        for source in plan.fields() {
            let value = match source {
                PropertySource::Captured(value) => value.clone(),
                PropertySource::Static { .. } | PropertySource::Foreign { .. } => {
                    let Some(object) = static_object(env, recv, &mut chain, source)? else {
                        return Ok(());
                    };
                    let value =
                        self.decode_value(env, &object, source.declared().unwrap_or_default())?;
                    env.delete_local_ref(object)?;
                    value
                }
                PropertySource::Element { array, index } => {
                    let Some(object) = static_object(env, recv, &mut chain, array)? else {
                        return Ok(());
                    };
                    let descriptor = array.declared().unwrap_or_default();
                    let Some(element) = array_element(env, object, descriptor, *index)? else {
                        return Ok(());
                    };
                    let value =
                        self.decode_value(env, &element, source.declared().unwrap_or_default())?;
                    env.delete_local_ref(element)?;
                    value
                }
            };
            let Value::Host(p) = &value else {
                return Ok(());
            };
            let Some(class) = self.exact_shim_class(p) else {
                return Ok(());
            };
            if !matches!(
                p.kind(),
                HostKind::BlockStateProperty | HostKind::JvmProperty
            ) || (matches!(source, PropertySource::Captured(_))
                && !Self::captured_property_shim(env, class)?)
            {
                return Ok(());
            }
            values.push(value);
        }
        if plan.finish(self.backend.host(), &values) {
            // Counted by its route. The settings alone let the registration declare it.
            let set_type = args.first().and_then(|arg| self.block_set_type(arg));
            let constant = match raw {
                Some(raw) if route.member.owner == PANE && env.get_array_length(raw)? == 2 => {
                    let dye = env.get_object_array_element(raw, 0)?;
                    let name = self.dye_name(env, &dye)?;
                    env.delete_local_ref(dye)?;
                    name
                }
                _ => args
                    .first()
                    .and_then(|arg| self.wood_type(arg))
                    .map(str::to_owned),
            };
            let mut model = self.backend.model_context();
            if let Some(set_type) = set_type {
                model.retain_door(&route.member, receiver, args, set_type);
            } else if !model.retain_pillar(&route.member, receiver, args)
                && !model.retain_slab(&route.member, receiver, args)
                && !model.retain_stair(&route.member, receiver, args)
                && !model.retain_wall(&route.member, receiver, args)
                && !model.retain_exact_kind(&route.member, receiver, args, constant.as_deref())
            {
                model.retain_entity_block(&route.member, receiver, args);
            }
        }
        Ok(())
    }

    /// The type an answered block call crosses as: the declared one, except
    /// for a game enum constant from `getValue`. That is declared `Comparable`,
    /// which does not say whose static field holds the constant. `None` when
    /// the shims have no such constant, so the call must stay counted.
    fn block_answer_type(&self, route: &Route, answer: &Value) -> Option<Arc<str>> {
        let (true, Value::Ref(Some(marker))) = (route.member.name == "getValue", answer) else {
            return Some(Arc::clone(&route.result));
        };
        let (class, name) = marker.strip_prefix("enum/")?.rsplit_once('/')?;
        self.facts
            .class(class)
            .filter(|shim| shim.is_enum && shim.constants().any(|known| known == name))?;
        Some(format!("L{class};").into())
    }

    /// Leave unsupported uses on the usual counted path, including a
    /// String spelling an enum marker. Only the boxed route sees the JVM
    /// object that proves an enum operand really is one. An answer comes
    /// with the type it crosses as ([`Self::block_answer_type`]).
    pub(super) fn block_answer(
        &mut self,
        env: &mut JNIEnv,
        route: &Route,
        receiver: Option<&Value>,
        raw: Option<&JObjectArray>,
        args: &[Value],
    ) -> Result<Option<(Value, Arc<str>)>, Fail> {
        let Some(value @ Value::Host(handle)) = receiver else {
            return Ok(None);
        };
        let typed = state_handle(handle);
        if handle.kind() == HostKind::GameRegistryObject {
            return Ok(self.vanilla_state_set(route, value, args));
        }
        if !typed
            && !(java_allocated(value)
                && matches!(
                    route.member.name.as_str(),
                    "stateDefinition"
                        | "getStateDefinition"
                        | "registerDefaultState"
                        | "defaultBlockState"
                ))
        {
            return Ok(None);
        }
        if !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
            || !matches!(route.kind, RouteKind::InstanceField | RouteKind::Virtual)
            || route.is_constructor
        {
            return Ok(None);
        }
        if let Some(call) = args.iter().find_map(placeholder_call) {
            return Err(Fail::Placeholder(call));
        }
        if matches!(args.first(),Some(Value::Host(h)) if h.kind()==HostKind::JvmProperty && !h.property_created_in(self.session_id))
        {
            return Ok(None);
        }
        if route.member.name == "registerDefaultState"
            && route.member.descriptor == "(Lnet/minecraft/world/level/block/state/BlockState;)V"
            && self.backend.host().intercept_default_write(value)
        {
            self.count_block_call(&route.member)?;
            // A counted void call publishes no default. Every observation
            // of this owner's default stays on the refusal path.
            return Ok(Some((Value::Void, Arc::clone(&route.result))));
        }
        if typed
            && (matches!(args, [_, Value::Ref(Some(_))])
                || matches!(args,[_,Value::Host(h)] if h.kind()==HostKind::JarObject))
        {
            let Some(raw) = raw else { return Ok(None) };
            let operand = env.get_object_array_element(raw, 1)?;
            if operand.is_null() || !self.is_instance_of(env, &operand, "java/lang/Enum")? {
                return Ok(None);
            }
        }
        if let Some(answer) = self
            .backend
            .host()
            .jvm_block_call(&route.member, value, args)
            .map_err(native_fail)?
        {
            let Some(ty) = self.block_answer_type(route, &answer) else {
                return Ok(None);
            };
            self.backend.host_calls += 1;
            return Ok(Some((answer, ty)));
        }
        if route.member.name == "registerDefaultState" {
            // The ordinary route takes it from here; whatever it stores is
            // not a state this owner's answers can name.
            self.backend.host().forget_default(value);
        }
        Ok(None)
    }

    /// `setValue` on a vanilla block's state, with the gates of [`Self::block_answer`].
    /// `None` keeps the ordinary counted path.
    pub(super) fn vanilla_state_set(
        &mut self,
        route: &Route,
        state: &Value,
        args: &[Value],
    ) -> Option<(Value, Arc<str>)> {
        if route.kind != RouteKind::Virtual
            || route.is_constructor
            || route.member.name != "setValue"
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
        {
            return None;
        }
        self.backend.vanilla_state_set(&route.member, state, args)
    }

    /// `BlockState.hashCode()` on a verified state, with the same gates as
    /// [`Self::block_answer`]. 26.3 javap: `StateHolder.hashCode` is
    /// `Object.hashCode` and no subclass overrides it, so the answer is the
    /// identity hash of the receiver itself.
    ///
    /// It needs no session pin, unlike [`Self::carrier_identity_hash`]. The
    /// receiver holds its block, and the block holds every state it handed
    /// out, so while anything can still reach the state its handle names this
    /// one object. `None` keeps the ordinary counted path.
    pub(super) fn state_identity_hash(
        &mut self,
        env: &mut JNIEnv,
        route: &Route,
        receiver: Option<&Value>,
        recv: &JObject,
        args: &[Value],
    ) -> Result<Option<i32>, Fail> {
        let Some(state) = receiver else {
            return Ok(None);
        };
        if route.kind != RouteKind::Virtual
            || route.is_constructor
            || route.member.name != "hashCode"
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
            || !self
                .backend
                .host()
                .jvm_state_hash_call(&route.member, state, args)
        {
            return Ok(None);
        }
        let hash = env
            .call_static_method(
                "java/lang/System",
                "identityHashCode",
                "(Ljava/lang/Object;)I",
                &[JValue::Object(recv)],
            )?
            .i()?;
        self.backend.host_calls += 1;
        Ok(Some(hash))
    }

    /// `BlockState.equals(Object)` on a verified state, with the gates of
    /// [`Self::state_identity_hash`]. 26.3 `StateHolder.equals` is final and is
    /// `Object.equals`, so the answer is whether both references are one
    /// object. Only `null` and another verified state are compared: each
    /// verified state has one Java object. `None` keeps the counted path.
    pub(super) fn state_identity_equals(
        &mut self,
        env: &mut JNIEnv,
        route: &Route,
        receiver: Option<&Value>,
        recv: &JObject,
        raw: Option<&JObjectArray>,
        args: &[Value],
    ) -> Result<Option<bool>, Fail> {
        let (Some(state), Some(raw)) = (receiver, raw.filter(|raw| !raw.is_null())) else {
            return Ok(None);
        };
        if route.kind != RouteKind::Virtual
            || route.is_constructor
            || route.member.name != "equals"
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
            || !self
                .backend
                .host()
                .jvm_state_equals_call(&route.member, state, args)
        {
            return Ok(None);
        }
        let other = env.get_object_array_element(raw, 0)?;
        let same = env.is_same_object(recv, &other)?;
        self.backend.host_calls += 1;
        Ok(Some(same))
    }

    /// `StateDefinition.getPossibleStates()` on a verified definition, with
    /// the same gates as [`Self::block_answer`]. Counts the answered call and
    /// leaves the list to [`Self::possible_states`], which may be retried.
    /// `None` keeps the ordinary counted path.
    pub(super) fn possible_states_call<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: Option<&Value>,
        recv: &JObject,
        args: &[Value],
    ) -> Result<Option<Produced<'l>>, Fail> {
        let Some(definition) = receiver else {
            return Ok(None);
        };
        if route.kind != RouteKind::Virtual
            || route.is_constructor
            || route.member.name != "getPossibleStates"
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
            || self
                .backend
                .host()
                .jvm_possible_states_call(&route.member, definition, args)
                .is_none()
        {
            return Ok(None);
        }
        let recv = env.new_local_ref(recv)?;
        self.backend.host_calls += 1;
        Ok(Some(Produced::PossibleStates(definition.clone(), recv)))
    }

    /// The definition's one `states` list: every state, in the game's order.
    ///
    /// An eager graph stored it when it was built. A lazy definition stores a
    /// chain of the states handed out so far, which is Decaf's own and never
    /// leaves here. Its first read encodes every state the ordinary way, so
    /// one handed out before is the same object, and then puts the complete
    /// list in the chain's place. That list keeps every state alive as the
    /// chain did, and with all of them live nothing links another cell.
    ///
    /// The field changes only after the last state exists. A failure on the
    /// way leaves a valid chain, and a retry continues from it.
    pub(super) fn possible_states<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        definition: &Value,
        recv: &JObject,
    ) -> Result<JObject<'l>, Fail> {
        let Value::Host(handle) = definition else {
            return Err(Fail::Refuse("untyped block definition".into()));
        };
        self.require_initialized(LIST)?;
        let Some(count) = self.backend.host().jvm_state_count(handle) else {
            return Err(Fail::Refuse("unverified block definition".into()));
        };
        let lazy = self.backend.host().jvm_lazy_block(handle).is_some();
        let held = env.get_field(recv, "states", LIST_DESC)?.l()?;
        if held.is_null() {
            return Err(Fail::Refuse("block definition without states".into()));
        }
        // A chain cell has no or two elements, and a lazy definition has more
        // states than the eager bound: a full-size list is the complete one.
        if env.call_method(&held, "size", "()I", &[])?.i()? as usize == count {
            return Ok(held);
        }
        env.delete_local_ref(held)?;
        if !lazy {
            return Err(Fail::Refuse("incomplete block state list".into()));
        }
        let objects = env.new_object_array(count as i32, STATE, JObject::null())?;
        for index in 0..count {
            // Encoding a state makes several local references.
            env.with_local_frame(32, |env| -> Result<(), Fail> {
                let state = self
                    .backend
                    .host()
                    .jvm_possible_state(handle, index)
                    .ok_or_else(|| Fail::Refuse("incomplete block state list".into()))?;
                let object = self.encode_value(env, state, STATE_DESC)?;
                env.set_object_array_element(&objects, index as i32, &object)?;
                Ok(())
            })?;
        }
        let list = env
            .call_static_method(
                LIST,
                "copyOf",
                "([Ljava/lang/Object;)Lcom/google/common/collect/ImmutableList;",
                &[JValue::Object(&objects)],
            )?
            .l()?;
        env.set_field(recv, "states", LIST_DESC, JValue::Object(&list))?;
        env.delete_local_ref(objects)?;
        Ok(list)
    }

    /// Hand the state back before any class initializer can run, then
    /// validate the complete inheritance surface once for the whole graph.
    /// Every allocation still goes through encode_single's normal exact
    /// shim gate. The fields are those of the declaring shims even if a
    /// mod subclass shadows Block.stateDefinition.
    pub(super) fn encode_block_graph<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        requested: &Value,
        ty: &str,
    ) -> Result<JObject<'l>, Fail> {
        let Value::Host(handle) = requested else {
            return Err(Fail::Refuse("untyped block graph".into()));
        };
        self.require_initialized(DEFINITION)?;
        self.require_initialized(STATE)?;
        self.require_initialized(LIST)?;
        if let Some((block, definition)) = self.backend.host().jvm_lazy_block(handle) {
            return self.encode_lazy_state(env, requested, ty, &block, definition);
        }
        if !env
            .call_static_method("decaf/rt/Carriers", "isBlockStateSurface", "()Z", &[])?
            .z()?
        {
            return Err(Fail::Refuse("unaudited block state shim hierarchy".into()));
        }
        let (block, definition, states) = self
            .backend
            .host()
            .jvm_block_graph(handle)
            .ok_or_else(|| Fail::Refuse("incomplete block state graph".into()))?;
        let Some(id) = self.handles.id(&block) else {
            return Err(Fail::Refuse("unlinked block".into()));
        };
        let owner = self.object_for(env, id)?;
        if owner.is_null() || !self.is_instance_of(env, &owner, BLOCK)? {
            return Err(Fail::Refuse("block owner is not live".into()));
        }
        let field = env.get_field_id(BLOCK, "stateDefinition", DEF_DESC)?;
        if !env
            .get_field_unchecked(&owner, field, jni::signature::ReturnType::Object)?
            .l()?
            .is_null()
        {
            return Err(Fail::Refuse("block definition already bound".into()));
        }
        let mut made = Vec::with_capacity(states.len() + 1);
        let linked = self.link_block_graph(
            env,
            (&owner, field),
            requested,
            ty,
            (definition, states),
            &mut made,
        );
        if linked.is_err() {
            for id in made {
                self.forget_handle(id);
            }
        }
        linked
    }

    /// Build the whole graph, then bind it to the block with the last write.
    /// Nothing after that write can fail, so on any error the block holds no
    /// part of the graph and the caller gives up the handles in `made`: the
    /// ones this attempt registered, never one that was live before it.
    fn link_block_graph<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        (owner, field): (&JObject, JFieldID),
        requested: &Value,
        ty: &str,
        (definition, states): (Value, Vec<Value>),
        made: &mut Vec<i64>,
    ) -> Result<JObject<'l>, Fail> {
        let requested_type = ty
            .strip_prefix('L')
            .and_then(|s| s.strip_suffix(';'))
            .unwrap_or(ty);
        let def = self.encode_graph_object(env, &definition, DEF_DESC, made)?;
        env.set_field(&def, "owner", "Ljava/lang/Object;", JValue::Object(owner))?;
        let objects = env.new_object_array(states.len() as i32, STATE, JObject::null())?;
        let mut result = if requested == &definition {
            Some(env.new_local_ref(&def)?)
        } else {
            None
        };
        for (i, state) in states.iter().enumerate() {
            let object = self.encode_graph_object(env, state, STATE_DESC, made)?;
            env.set_field(
                &object,
                "owner",
                "Ljava/lang/Object;",
                JValue::Object(owner),
            )?;
            env.set_object_array_element(&objects, i as i32, &object)?;
            if requested == state {
                result = Some(object)
            } else {
                env.delete_local_ref(object)?
            }
        }
        let result = result.ok_or_else(|| Fail::Refuse("nonmember block state".into()))?;
        if !self.is_instance_of(env, &result, requested_type)? {
            return Err(Fail::Refuse(format!("block state does not implement {ty}")));
        }
        Self::set_states(env, &def, &objects)?;
        env.set_field_unchecked(owner, field, JValue::Object(&def))?;
        Ok(result)
    }

    /// Encode one object of an eager graph. A handle it registers goes in `made`,
    /// also when a later step of the encoding fails.
    fn encode_graph_object<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        value: &Value,
        ty: &str,
        made: &mut Vec<i64>,
    ) -> Result<JObject<'l>, Fail> {
        #[cfg(test)]
        link_fault(env)?;
        let before = self.handles.id(value);
        let encoded = self.encode_single(env, value.clone(), ty, true, None);
        if let Some(id) = self.handles.id(value)
            && before != Some(id)
        {
            made.push(id);
        }
        let object = encoded?;
        #[cfg(test)]
        link_fault(env)?;
        Ok(object)
    }

    /// A definition above the eager bound: materialize it with no states,
    /// then each state when a call first names it. `states` is a chain of
    /// `[state, earlier states]` cells, so linking one costs the same however
    /// many exist, and it keeps the eager graph's edges: block -> definition
    /// -> every state handed out, and each of them -> block. A state object
    /// therefore lives as long as its block, and `encode_single` finds it
    /// again by its handle, so a repeated read is the same reference.
    ///
    /// That lookup comes before this function and proves no link, so a handle
    /// may outlive this call only on a linked object. Every step that can throw
    /// comes before the one field write that links, and a failed link gives the
    /// new handle up: the next read makes a new object.
    fn encode_lazy_state<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        requested: &Value,
        ty: &str,
        block: &Value,
        definition: Value,
    ) -> Result<JObject<'l>, Fail> {
        let Some(id) = self.handles.id(block) else {
            return Err(Fail::Refuse("unlinked block".into()));
        };
        let owner = self.object_for(env, id)?;
        if owner.is_null() || !self.is_instance_of(env, &owner, BLOCK)? {
            return Err(Fail::Refuse("block owner is not live".into()));
        }
        let field = env.get_field_id(BLOCK, "stateDefinition", DEF_DESC)?;
        let bound = env
            .get_field_unchecked(&owner, field, jni::signature::ReturnType::Object)?
            .l()?;
        let wants_definition = requested == &definition;
        let def = if bound.is_null() {
            // Once per block, as for an eager graph. A bound definition is
            // proof that this passed: only the code below binds a lazy one.
            if !env
                .call_static_method("decaf/rt/Carriers", "isBlockStateSurface", "()Z", &[])?
                .z()?
            {
                return Err(Fail::Refuse("unaudited block state shim hierarchy".into()));
            }
            let def = self.encode_single(env, definition.clone(), DEF_DESC, true, None)?;
            if let Err(fail) = Self::link_lazy_definition(env, &owner, field, &def) {
                self.forget_unlinked(&definition);
                return Err(fail);
            }
            def
        } else {
            let live = match self.handles.id(&definition) {
                Some(id) => self.object_for(env, id)?,
                None => JObject::null(),
            };
            if live.is_null() || !env.is_same_object(&live, &bound)? {
                return Err(Fail::Refuse("block definition already bound".into()));
            }
            env.delete_local_ref(live)?;
            bound
        };
        let result = if wants_definition {
            def
        } else {
            let previous = env.get_field(&def, "states", LIST_DESC)?.l()?;
            if previous.is_null() {
                return Err(Fail::Refuse("block definition without states".into()));
            }
            let object = self.encode_single(env, requested.clone(), STATE_DESC, true, None)?;
            if let Err(fail) = Self::link_lazy_state(env, &owner, &def, &previous, &object) {
                self.forget_unlinked(requested);
                return Err(fail);
            }
            env.delete_local_ref(previous)?;
            env.delete_local_ref(def)?;
            object
        };
        env.delete_local_ref(owner)?;
        let requested_type = ty
            .strip_prefix('L')
            .and_then(|s| s.strip_suffix(';'))
            .unwrap_or(ty);
        if !self.is_instance_of(env, &result, requested_type)? {
            return Err(Fail::Refuse(format!("block state does not implement {ty}")));
        }
        Ok(result)
    }

    /// Give a new definition its owner and no states, then bind it to the block.
    fn link_lazy_definition(
        env: &mut JNIEnv,
        owner: &JObject,
        field: JFieldID,
        definition: &JObject,
    ) -> Result<(), Fail> {
        #[cfg(test)]
        link_fault(env)?;
        env.set_field(
            definition,
            "owner",
            "Ljava/lang/Object;",
            JValue::Object(owner),
        )?;
        let none = env.new_object_array(0, "java/lang/Object", JObject::null())?;
        Self::set_states(env, definition, &none)?;
        env.set_field_unchecked(owner, field, JValue::Object(definition))?;
        Ok(())
    }

    /// Give a new state its owner, then put it at the head of the definition's chain.
    fn link_lazy_state(
        env: &mut JNIEnv,
        owner: &JObject,
        definition: &JObject,
        previous: &JObject,
        state: &JObject,
    ) -> Result<(), Fail> {
        #[cfg(test)]
        link_fault(env)?;
        env.set_field(state, "owner", "Ljava/lang/Object;", JValue::Object(owner))?;
        let cell = env.new_object_array(2, "java/lang/Object", JObject::null())?;
        env.set_object_array_element(&cell, 0, state)?;
        env.set_object_array_element(&cell, 1, previous)?;
        Self::set_states(env, definition, &cell)
    }

    /// Give up the handle of an object no block reached. No JNI call, so a pending
    /// Java exception stays as it is. Java's later release of the dead object
    /// names this handle's ID, which a new object for `value` does not have.
    pub(super) fn forget_unlinked(&mut self, value: &Value) {
        if let Some(id) = self.handles.id(value) {
            self.forget_handle(id);
        }
    }

    fn forget_handle(&mut self, id: i64) {
        if let Some(value) = self.handles.remove(id) {
            self.release_handle_value(id, &value);
            self.handle_released(id);
        }
    }

    /// `definition.states = ImmutableList.copyOf(items)`. The store is the last
    /// step, and nothing after it can fail.
    fn set_states(
        env: &mut JNIEnv,
        definition: &JObject,
        items: &JObjectArray,
    ) -> Result<(), Fail> {
        #[cfg(test)]
        link_fault(env)?;
        let list = env
            .call_static_method(
                LIST,
                "copyOf",
                "([Ljava/lang/Object;)Lcom/google/common/collect/ImmutableList;",
                &[JValue::Object(items)],
            )?
            .l()?;
        #[cfg(test)]
        link_fault(env)?;
        env.set_field(definition, "states", LIST_DESC, JValue::Object(&list))?;
        env.delete_local_ref(list)?;
        Ok(())
    }
}
