//! Fabric data attachments 2.2.37+af2d4d095d. The JVM keeps the references,
//! including a counted mapping's real encoder/decoder captures. The host
//! continues to record just a declaration. No unknown codec is dispatched,
//! re-encoded or identified by its (shared) UnknownValue key.

use super::{
    Fail, Host, HostKind, JNIEnv, JObject, JObjectArray, JValue, Produced, Route, RouteKind, State,
    Value, java_allocated, object_for_id, placeholder_call,
};
use horizon_native_java::{ATTACHMENT_REGISTRY, ContentBuilderEvent, ContentBuilderKind};
use std::sync::Arc;

const REGISTRY: &str = "net/fabricmc/fabric/api/attachment/v1/AttachmentRegistry";
const BUILDER: &str = "net/fabricmc/fabric/api/attachment/v1/AttachmentRegistry$Builder";
const TYPE: &str = "net/fabricmc/fabric/api/attachment/v1/AttachmentType";
const CODEC_CLASS: &str = "com/mojang/serialization/Codec";
const CODEC: &str = "decaf$attachmentCodec";
const INITIALIZER: &str = "decaf$attachmentInitializer";
const UNCERTAIN: &str = "decaf$attachmentUncertain";
const FACTORY: &str = "decaf$attachmentFactory";
const IDENTIFIER: &str = "decaf$attachmentId";
/// `decaf.rt.Attachments`' flag bits a builder or type carrier keeps (`Carriers`): `copyOnDeath`
/// and `syncWith`. A type's `PERSISTENT` bit is its codec field, never stored here.
const FLAGS: &str = "decaf$attachmentFlags";
/// `syncWith`'s stream codec and predicate, as an `Object[2]`, kept reachable as Fabric keeps them.
const SYNC: &str = "decaf$attachmentSync";
pub(super) const COPY_ON_DEATH: i32 = 1;
pub(super) const SYNCED: i32 = 2;
pub(super) const PERSISTENT: i32 = 4;
const STREAM_CODEC: &str = "net/minecraft/network/codec/StreamCodec";
const SYNC_PREDICATE: &str = "net/fabricmc/fabric/api/attachment/v1/AttachmentSyncPredicate";
const OBJECT: &str = "Ljava/lang/Object;";

/// Only the exact builder factory mints a tracked builder. Each build
/// snapshots its fields. Encoding may retry, never the model registration.
pub(crate) enum AttachmentOutput<'l> {
    Factory,
    Registration {
        key: String,
        identifier: JObject<'l>,
        codec: JObject<'l>,
        initializer: JObject<'l>,
        /// The builder's `copyOnDeath`/`syncWith` bits and `syncWith`'s references, as built.
        flags: i32,
        sync: JObject<'l>,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum AttachmentCall {
    Factory,
    Persistent,
    Build,
    Identifier,
    Codec,
    IsPersistent,
    SetInitializer,
    Initializer,
    /// `BuilderImpl.copyOnDeath()` @0-6: sets the flag, answers `this`.
    CopyOnDeath,
    /// `BuilderImpl.syncWith(StreamCodec, AttachmentSyncPredicate)` @0-27: two null checks, two
    /// stores, `this`. Sending is what this bridge cannot do; it is counted where Fabric would
    /// send (`attachment_targets`), not here.
    SyncWith,
    UnsupportedSetter,
}

fn model_object(value: &Value, class: &str) -> bool {
    matches!(value, Value::Host(h) if h.kind() == HostKind::JarObject
            && h.class() == Some(class) && !java_allocated(value))
}

fn verified_carrier(env: &mut JNIEnv, object: &JObject, builder: bool) -> Result<bool, Fail> {
    Ok(env
        .call_static_method(
            "decaf/rt/Carriers",
            "attachmentCarrier",
            "(Ljava/lang/Object;Z)Z",
            &[JValue::Object(object), JValue::Bool(builder.into())],
        )?
        .z()?)
}

impl State {
    pub(super) fn attachment_call(&self, id: i32, route: &Route) -> Option<AttachmentCall> {
        let m = &route.member;
        let op = match (
            route.kind,
            m.owner.as_str(),
            m.name.as_str(),
            m.descriptor.as_str(),
        ) {
            (
                RouteKind::Static,
                REGISTRY,
                "builder",
                "()Lnet/fabricmc/fabric/api/attachment/v1/AttachmentRegistry$Builder;",
            ) => AttachmentCall::Factory,
            (
                RouteKind::Virtual,
                BUILDER,
                "persistent",
                "(Lcom/mojang/serialization/Codec;)Lnet/fabricmc/fabric/api/attachment/v1/AttachmentRegistry$Builder;",
            ) => AttachmentCall::Persistent,
            (
                RouteKind::Virtual,
                BUILDER,
                "buildAndRegister",
                "(Lnet/minecraft/resources/Identifier;)Lnet/fabricmc/fabric/api/attachment/v1/AttachmentType;",
            ) => AttachmentCall::Build,
            (RouteKind::Virtual, TYPE, "identifier", "()Lnet/minecraft/resources/Identifier;") => {
                AttachmentCall::Identifier
            }
            (
                RouteKind::Virtual,
                TYPE,
                "persistenceCodec",
                "()Lcom/mojang/serialization/Codec;",
            ) => AttachmentCall::Codec,
            (RouteKind::Virtual, TYPE, "isPersistent", "()Z") => AttachmentCall::IsPersistent,
            (
                RouteKind::Virtual,
                BUILDER,
                "initializer",
                "(Ljava/util/function/Supplier;)Lnet/fabricmc/fabric/api/attachment/v1/AttachmentRegistry$Builder;",
            ) => AttachmentCall::SetInitializer,
            (RouteKind::Virtual, TYPE, "initializer", "()Ljava/util/function/Supplier;") => {
                AttachmentCall::Initializer
            }
            (
                RouteKind::Virtual,
                BUILDER,
                "copyOnDeath",
                "()Lnet/fabricmc/fabric/api/attachment/v1/AttachmentRegistry$Builder;",
            ) => AttachmentCall::CopyOnDeath,
            (
                RouteKind::Virtual,
                BUILDER,
                "syncWith",
                "(Lnet/minecraft/network/codec/StreamCodec;Lnet/fabricmc/fabric/api/attachment/v1/AttachmentSyncPredicate;)Lnet/fabricmc/fabric/api/attachment/v1/AttachmentRegistry$Builder;",
            ) => AttachmentCall::SyncWith,
            // The three-argument `syncWith(.., int maxSyncSize)` also raises the shared
            // `maxSyncPacketSize`, and throws once the configuration phase read it: unmodelled.
            (RouteKind::Virtual, BUILDER, "syncWith", _) => AttachmentCall::UnsupportedSetter,
            _ => return None,
        };
        let row = self.facts.try_member(id as usize)?;
        (!row.field
            && row.is_static == (route.kind == RouteKind::Static)
            && row.owner == m.owner
            && row.name == m.name
            && row.desc == m.descriptor
            && !self.backend.host_only
            && self.backend.neoforge_jar.is_none()
            && self.facts.pinned_fabric_surface()
            && self.routes.uses_facts(&self.facts))
        .then_some(op)
    }

    /// Whether this session answers the pinned Fabric attachment surface at all: the same gate
    /// [`Self::attachment_call`] puts on every builder member (a Fabric pack on the pinned
    /// facts, not host-only, no NeoForge jar).
    pub(super) fn fabric_attachment_surface(&self) -> bool {
        !self.backend.host_only
            && self.backend.neoforge_jar.is_none()
            && self.facts.pinned_fabric_surface()
            && self.routes.uses_facts(&self.facts)
    }

    /// A holder call's `AttachmentType` argument (`attachment_targets`): its flags
    /// ([`COPY_ON_DEATH`], [`SYNCED`], and [`PERSISTENT`] when its codec is set) and its
    /// `initializer()`, read from the verified type carrier exactly as
    /// [`AttachmentCall::Initializer`] answers it. `None` for anything else: a counted
    /// placeholder, a type another factory made, or a carrier whose registration never
    /// installed its snapshot.
    pub(super) fn attachment_type_for_holder<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        object: &JObject,
    ) -> Result<Option<(i32, JObject<'l>)>, Fail> {
        if self.attachment_receiver(env, object, false)?.is_none()
            || env.get_field(object, IDENTIFIER, OBJECT)?.l()?.is_null()
        {
            return Ok(None);
        }
        let mut flags = env.get_field(object, FLAGS, "I")?.i()? & (COPY_ON_DEATH | SYNCED);
        if !env.get_field(object, CODEC, OBJECT)?.l()?.is_null() {
            flags |= PERSISTENT;
        }
        let initializer = env.get_field(object, INITIALIZER, OBJECT)?.l()?;
        Ok(Some((flags, initializer)))
    }

    fn attachment_receiver(
        &mut self,
        env: &mut JNIEnv,
        receiver: &JObject,
        builder: bool,
    ) -> Result<Option<Value>, Fail> {
        if receiver.is_null() {
            return Ok(None);
        }
        let value = self.decode_value(env, receiver, OBJECT)?;
        if !model_object(&value, if builder { BUILDER } else { TYPE }) {
            return Ok(None);
        }
        let Some(id) = self.handles.id(&value) else {
            return Ok(None);
        };
        let linked = self.object_for(env, id)?;
        if self.handles.java_origin(id)
            || !env.is_same_object(&linked, receiver)?
            || !verified_carrier(env, receiver, builder)?
        {
            return Ok(None);
        }
        if builder && !env.get_field(receiver, FACTORY, "Z")?.z()? {
            return Ok(None);
        }
        Ok(Some(value))
    }

    /// The shim default for isPersistent has a scalar entry. An installed
    /// snapshot always has an identifier, even if it has no codec.
    pub(super) fn persistent_attachment(
        &mut self,
        env: &mut JNIEnv,
        recv: &JObject,
    ) -> Result<Option<bool>, Fail> {
        if self.attachment_receiver(env, recv, false)?.is_some()
            && !env.get_field(recv, IDENTIFIER, OBJECT)?.l()?.is_null()
        {
            self.backend.host_calls += 1;
            return Ok(Some(!env.get_field(recv, CODEC, OBJECT)?.l()?.is_null()));
        }
        Ok(None)
    }

    /// HashMap.put retains the first equal key and only the most recent
    /// registered object. Keep the declaration history intact on replacement.
    pub(super) fn replace_attachment_root(
        &mut self,
        env: &mut JNIEnv,
        answer: &Value,
        object: &JObject,
    ) -> Result<(), Fail> {
        if !self.fabric_attachments.is_empty()
            && model_object(answer, TYPE)
            && let Some(row) = self.backend.host().registrations().last()
            && row.registry == ATTACHMENT_REGISTRY
            && row.value == *answer
            && let Some((_, latest)) = self.fabric_attachments.get_mut(&row.id)
        {
            *latest = env.new_global_ref(object)?;
        }
        Ok(())
    }
}

impl AttachmentCall {
    pub(super) fn boxed<'l>(
        self,
        state: &mut State,
        env: &mut JNIEnv<'l>,
        route: &Route,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let args = args.filter(|a| !a.is_null());
        let count = match args {
            Some(a) => env.get_array_length(a)? as usize,
            None => 0,
        };
        if count != route.params.len() || recv.is_null() != (self == Self::Factory) {
            return Ok(None);
        }
        let (arg, second) = match args {
            Some(a) if count == 1 => (env.get_object_array_element(a, 0)?, JObject::null()),
            Some(a) if count == 2 => (
                env.get_object_array_element(a, 0)?,
                env.get_object_array_element(a, 1)?,
            ),
            _ => (JObject::null(), JObject::null()),
        };
        self.run(state, env, route, recv, arg, second)
    }

    pub(super) fn lanes<'l>(
        self,
        state: &mut State,
        env: &mut JNIEnv<'l>,
        route: &Route,
        recv: i64,
        args: &[i64],
    ) -> Result<Option<Produced<'l>>, Fail> {
        if args.len() != route.params.len() || (recv == 0) != (self == Self::Factory) {
            return Ok(None);
        }
        let mut object = |id: i64| -> Result<JObject<'l>, Fail> {
            if id == 0 {
                return Ok(JObject::null());
            }
            let obj = object_for_id(env, id)?;
            if obj.is_null() || state.handles.get(id).is_none() {
                return Err(Fail::Refuse("stale attachment argument".into()));
            }
            Ok(obj)
        };
        let receiver = object(recv)?;
        let arg = object(args.first().copied().unwrap_or(0))?;
        let second = object(args.get(1).copied().unwrap_or(0))?;
        self.run(state, env, route, &receiver, arg, second)
    }

    fn run<'l>(
        self,
        state: &mut State,
        env: &mut JNIEnv<'l>,
        route: &Route,
        recv: &JObject,
        arg: JObject<'l>,
        second: JObject<'l>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let result = || Arc::clone(&route.result);
        if self == Self::Factory {
            let answer = state.backend.dispatch(route, None, &[], &[])?;
            return Ok(Some(if model_object(&answer, BUILDER) {
                Produced::Attachment(
                    answer,
                    result(),
                    state.session_id,
                    AttachmentOutput::Factory,
                )
            } else {
                Produced::Value(answer, result())
            }));
        }
        if self == Self::IsPersistent {
            return Ok(state
                .persistent_attachment(env, recv)?
                .map(|present| Produced::Value(Value::Int(present.into()), result())));
        }
        let builder = matches!(
            self,
            Self::Persistent
                | Self::Build
                | Self::SetInitializer
                | Self::CopyOnDeath
                | Self::SyncWith
                | Self::UnsupportedSetter
        );
        let Some(receiver) = state.attachment_receiver(env, recv, builder)? else {
            return Ok(None);
        };
        if self == Self::UnsupportedSetter {
            // syncWith changes size checks and a separate syncable registry.
            state
                .backend
                .session()
                .enter()
                .record_unknown_host_call(&route.member)
                .map_err(super::native_fail)?;
            return Err(Fail::Counted);
        }
        if self == Self::CopyOnDeath {
            let Value::Host(handle) = &receiver else {
                unreachable!()
            };
            let flags = env.get_field(recv, FLAGS, "I")?.i()?;
            env.set_field(recv, FLAGS, "I", JValue::Int(flags | COPY_ON_DEATH))?;
            state.backend.host_calls += 1;
            state
                .backend
                .host()
                .note_content_builder(ContentBuilderEvent::Flag {
                    kind: ContentBuilderKind::Attachment,
                    builder: handle.key().into(),
                    flag: "copy_on_death",
                    codec: None,
                    predicate: None,
                });
            return Ok(Some(Produced::Value(receiver, result())));
        }
        if self == Self::SyncWith {
            // BuilderImpl.syncWith @0-10: the codec is checked before the predicate.
            for (value, message) in [
                (&arg, "stream codec cannot be null"),
                (&second, "sync predicate cannot be null"),
            ] {
                if value.is_null() {
                    state.backend.host_calls += 1;
                    return Err(Fail::Throw {
                        class: "java/lang/NullPointerException".into(),
                        message: Some(message.into()),
                    });
                }
            }
            // Both stay Java objects: neither is handed to the host model, so a counted
            // stream codec (`ByteBufCodecs.fromCodecWithRegistries` is one) is only kept,
            // never used. Sending is counted where it would happen.
            if !state.is_instance_of(env, &arg, STREAM_CODEC)?
                || !state.is_instance_of(env, &second, SYNC_PREDICATE)?
            {
                return Ok(None);
            }
            let Value::Host(handle) = &receiver else {
                unreachable!()
            };
            let pair = env.new_object_array(2, "java/lang/Object", JObject::null())?;
            env.set_object_array_element(&pair, 0, &arg)?;
            env.set_object_array_element(&pair, 1, &second)?;
            env.set_field(recv, SYNC, OBJECT, JValue::Object(&pair))?;
            let flags = env.get_field(recv, FLAGS, "I")?.i()?;
            env.set_field(recv, FLAGS, "I", JValue::Int(flags | SYNCED))?;
            state.backend.host_calls += 1;
            state
                .backend
                .host()
                .note_content_builder(ContentBuilderEvent::Flag {
                    kind: ContentBuilderKind::Attachment,
                    builder: handle.key().into(),
                    flag: "synced",
                    codec: None,
                    predicate: None,
                });
            return Ok(Some(Produced::Value(receiver, result())));
        }
        if !builder {
            let id = env.get_field(recv, IDENTIFIER, OBJECT)?.l()?;
            if id.is_null() {
                return Ok(None);
            }
            let stored = if self == Self::Identifier {
                id
            } else if self == Self::Initializer {
                env.get_field(recv, INITIALIZER, OBJECT)?.l()?
            } else {
                env.get_field(recv, CODEC, OBJECT)?.l()?
            };
            state.backend.host_calls += 1;
            if stored.is_null() {
                return Ok(Some(Produced::Value(Value::Ref(None), result())));
            }
            // Return the original reference, retaining every #705 guard.
            return Ok(Some(Produced::GlobalObject(stored)));
        }
        if arg.is_null() {
            state.backend.host_calls += 1;
            return Err(Fail::Throw {
                class: "java/lang/NullPointerException".into(),
                message: Some(
                    match self {
                        Self::Persistent => "codec cannot be null",
                        Self::SetInitializer => "initializer cannot be null",
                        _ => "identifier cannot be null",
                    }
                    .into(),
                ),
            });
        }
        if self == Self::SetInitializer {
            // Fabric 2.2.37 BuilderImpl.initializer only stores the supplier.
            // Keep it in Java, including its captures, without invoking it.
            if !state.is_instance_of(env, &arg, "java/util/function/Supplier")? {
                return Ok(None);
            }
            let Value::Host(handle) = &receiver else {
                unreachable!()
            };
            env.set_field(recv, INITIALIZER, OBJECT, JValue::Object(&arg))?;
            state.backend.host_calls += 1;
            state
                .backend
                .host()
                .note_content_builder(ContentBuilderEvent::Flag {
                    kind: ContentBuilderKind::Attachment,
                    builder: handle.key().into(),
                    flag: "initializer",
                    codec: None,
                    predicate: None,
                });
            return Ok(Some(Produced::Value(receiver, result())));
        }
        let input = state.decode_value(env, &arg, &route.params[0])?;
        if self == Self::Persistent {
            // A mod may discard an unmodelled fluent result and reuse
            // the original builder. Never snapshot the previous codec.
            env.set_field(recv, UNCERTAIN, "Z", JValue::Bool(1))?;
            env.set_field(recv, CODEC, OBJECT, JValue::Object(&JObject::null()))?;
            if !state.is_instance_of(env, &arg, CODEC_CLASS)? {
                return Ok(None);
            }
            if let Some(call) = placeholder_call(&input) {
                if !matches!(
                    call.as_str(),
                    "com/mojang/serialization/Codec#xmap(Ljava/util/function/Function;Ljava/util/function/Function;)Lcom/mojang/serialization/Codec;"
                        | "com/mojang/serialization/Codec#flatXmap(Ljava/util/function/Function;Ljava/util/function/Function;)Lcom/mojang/serialization/Codec;"
                ) || !env
                    .call_static_method(
                        "decaf/rt/Placeholders",
                        "attachmentMapping",
                        "(Ljava/lang/Object;)Z",
                        &[JValue::Object(&arg)],
                    )?
                    .z()?
                {
                    return Ok(None);
                }
                let Value::Host(handle) = &receiver else {
                    unreachable!()
                };
                // BuilderImpl.persistent only null-checks, stores, and returns
                // this. Keep the counted object solely on the Java side. The
                // host learns its declared type, never a substitute codec.
                state.backend.host_calls += 1;
                state.backend.host().note_unknown_values();
                state
                    .backend
                    .host()
                    .note_content_builder(ContentBuilderEvent::Flag {
                        kind: ContentBuilderKind::Attachment,
                        builder: handle.key().into(),
                        flag: "persistent",
                        codec: Some(CODEC_CLASS.into()),
                        predicate: None,
                    });
            } else {
                let answer = state
                    .backend
                    .dispatch(route, Some(&receiver), &[input], &[])?;
                if answer != receiver {
                    return Ok(Some(Produced::Value(answer, result())));
                }
            }
            env.set_field(recv, CODEC, OBJECT, JValue::Object(&arg))?;
            env.set_field(recv, UNCERTAIN, "Z", JValue::Bool(0))?;
            return Ok(Some(Produced::Value(receiver, result())));
        }
        let flags = env.get_field(recv, FLAGS, "I")?.i()?;
        if flags & SYNCED != 0
            && let Value::Host(identifier) = &input
            && matches!(
                identifier.kind(),
                HostKind::Identifier | HostKind::FabricStaticIdentifier
            )
            && identifier.key().len() > 256
        {
            // BuilderImpl.buildAndRegister @8-65, before anything is registered.
            state.backend.host_calls += 1;
            return Err(Fail::Throw {
                class: "java/lang/IllegalArgumentException".into(),
                message: Some(format!(
                    "Identifier length is too long for a synced attachment type (was {}, maximum is 256)",
                    identifier.key().len()
                )),
            });
        }
        if env.get_field(recv, UNCERTAIN, "Z")?.z()? {
            state.backend.host_calls += 1;
            state
                .backend
                .session()
                .enter()
                .record_unknown_host_call(&route.member)
                .map_err(super::native_fail)?;
            return Ok(Some(Produced::Value(
                super::placeholder_value(&route.member),
                result(),
            )));
        }
        let Value::Host(identifier) = &input else {
            return Ok(None);
        };
        if !matches!(
            identifier.kind(),
            HostKind::Identifier | HostKind::FabricStaticIdentifier
        ) || !state.is_instance_of(env, &arg, "net/minecraft/resources/Identifier")?
        {
            return Ok(None);
        }
        let codec = env.get_field(recv, CODEC, OBJECT)?.l()?;
        let initializer = env.get_field(recv, INITIALIZER, OBJECT)?.l()?;
        let sync = env.get_field(recv, SYNC, OBJECT)?.l()?;
        let key = identifier.key().to_owned();
        let before = state.backend.host().registrations().len();
        let answer = state
            .backend
            .dispatch(route, Some(&receiver), &[input], &[])?;
        let rows = state.backend.host().registrations();
        if model_object(&answer, TYPE)
            && rows.len() == before + 1
            && rows[before].registry == ATTACHMENT_REGISTRY
            && rows[before].id == key
            && rows[before].value == answer
        {
            if rows[..before]
                .iter()
                .any(|row| row.registry == ATTACHMENT_REGISTRY && row.id == key)
            {
                // AttachmentRegistryImpl.register bci 18..24 logs after
                // HashMap.put. The warning itself is not replayed here.
                state
                    .backend
                    .session()
                    .enter()
                    .record_unknown_host_call(&super::MethodRef {
                        owner: "org/slf4j/Logger".into(),
                        name: "warn".into(),
                        descriptor: "(Ljava/lang/String;Ljava/lang/Object;)V".into(),
                    })
                    .map_err(super::native_fail)?;
            }
            let snapshot = AttachmentOutput::Registration {
                key,
                identifier: arg,
                codec,
                initializer,
                flags,
                sync,
            };
            return Ok(Some(Produced::Attachment(
                answer,
                result(),
                state.session_id,
                snapshot,
            )));
        }
        Ok(Some(Produced::Value(answer, result())))
    }
}

impl AttachmentOutput<'_> {
    pub(super) fn install(
        &self,
        state: &mut State,
        env: &mut JNIEnv,
        object: &JObject,
    ) -> Result<(), Fail> {
        match self {
            Self::Factory => {
                if verified_carrier(env, object, true)?
                    && env
                        .get_static_field("decaf/rt/sandbox/Rewrite", "GUARDED", "Z")?
                        .z()?
                {
                    env.set_field(object, FACTORY, "Z", JValue::Bool(1))?;
                }
            }
            Self::Registration {
                key,
                identifier,
                codec,
                initializer,
                flags,
                sync,
            } => {
                if !verified_carrier(env, object, false)? {
                    return Err(Fail::Refuse("unverified attachment type carrier".into()));
                }
                env.set_field(object, CODEC, OBJECT, JValue::Object(codec))?;
                env.set_field(object, INITIALIZER, OBJECT, JValue::Object(initializer))?;
                env.set_field(object, FLAGS, "I", JValue::Int(*flags))?;
                env.set_field(object, SYNC, OBJECT, JValue::Object(sync))?;
                env.set_field(object, IDENTIFIER, OBJECT, JValue::Object(identifier))?;
                let latest = env.new_global_ref(object)?;
                if let Some((_, old)) = state.fabric_attachments.get_mut(key) {
                    *old = latest;
                } else {
                    // A prior registration through another factory owns
                    // the map key. Do not extend this replacement id's
                    // lifetime beyond the type which actually retains it.
                    let first = state
                        .backend
                        .host()
                        .registrations()
                        .iter()
                        .rev()
                        .skip(1)
                        .all(|row| row.registry != ATTACHMENT_REGISTRY || row.id != *key);
                    let original = first.then(|| env.new_global_ref(identifier)).transpose()?;
                    state
                        .fabric_attachments
                        .insert(key.clone(), (original, latest));
                }
            }
        }
        Ok(())
    }
}
