//! A factory's model stores its constructor operands as host values. They cannot
//! keep a Java callback alive. On the pinned surface populate the actual final
//! references of the fresh, already admitted shim. Only the four guarded
//! static fields can have session roots. The shim owns all callback edges.

use super::{
    Fail, HostKind, JNIEnv, JObject, JObjectArray, JValue, Route, RouteKind, State, Value,
};

const STREAM: &str = "net/minecraft/network/codec/StreamCodec";
const STREAM_DESC: &str = "Lnet/minecraft/network/codec/StreamCodec;";
const BYTE_BUF: &str = "net/minecraft/network/codec/ByteBufCodecs";
const LEAF_OWNERS: &[&str] = &[
    "net/minecraft/world/phys/Vec3",
    "net/minecraft/world/item/component/SuspiciousStewEffects$Entry",
    "net/minecraft/core/component/DataComponentPatch",
];
/// Its `CODEC` is the one DFU leaf: `ByteBufCodecs.fromCodec` stores it and calls nothing on it.
const COMPOUND_TAG: &str = "net/minecraft/nbt/CompoundTag";
const CODEC_DESC: &str = "Lcom/mojang/serialization/Codec;";
const PAIR_CLASS: &str = "net/minecraft/network/codec/StreamCodec$8";
const FIVE_CLASS: &str = "net/minecraft/network/codec/StreamCodec$11";
const COLLECTION_CLASS: &str = "net/minecraft/network/codec/ByteBufCodecs$26";
const FROM_CODEC_CLASS: &str = "net/minecraft/network/codec/ByteBufCodecs$19";
const FROM_CODEC: &str =
    "(Lcom/mojang/serialization/Codec;)Lnet/minecraft/network/codec/StreamCodec;";
const COLLECTION: &str = "(Ljava/util/function/IntFunction;Lnet/minecraft/network/codec/StreamCodec;)Lnet/minecraft/network/codec/StreamCodec;";

pub(crate) struct StreamCaptures<'l> {
    class: String,
    fields: Vec<(String, String)>,
    refs: JObjectArray<'l>,
    has_receiver: bool,
}

impl State {
    // Check the host's typed answer before the exact-class downgrade. Neither a
    // placeholder string nor a callback returning an opaque codec can qualify.
    pub(super) fn stream_leaf(&self, id: i32, value: &Value) -> Option<Value> {
        let Value::Host(handle) = value else {
            return None;
        };
        if !matches!(
            handle.kind(),
            HostKind::OpaqueCodec | HostKind::ModelledCodec
        ) || !handle.canonical()
            || handle.class().is_some()
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
        {
            return None;
        }
        let field = self.facts.try_member(id as usize)?;
        let known = if handle.kind() == HostKind::ModelledCodec {
            field.name == "CODEC" && field.desc == CODEC_DESC && field.owner == COMPOUND_TAG
        } else {
            field.name == "STREAM_CODEC"
                && field.desc == STREAM_DESC
                && LEAF_OWNERS.contains(&field.owner)
        };
        (field.field && field.is_static && known).then(|| value.clone())
    }

    pub(super) fn retain_stream_leaf(
        &mut self,
        env: &mut JNIEnv,
        value: &Value,
        object: &JObject,
        leaf: &Value,
    ) -> Result<(), Fail> {
        let Some(id) = self.handles.id(value) else {
            return Ok(());
        };
        if self.handles.java_origin(id)
            || self.stream_leaves.contains_key(&id)
            || self.stream_leaves.len() > LEAF_OWNERS.len()
            // A Mixin that may change the codec leaves its uses counted.
            || (matches!(leaf, Value::Host(h) if h.kind() == HostKind::ModelledCodec)
                && !self.selected_mixins_leave(COMPOUND_TAG, "CODEC", CODEC_DESC, &[]))
            || !env
                .call_static_method("decaf/rt/Carriers", "pinnedStreamConstructors", "()Z", &[])?
                .z()?
        {
            return Ok(());
        }
        let linked = self.object_for(env, id)?;
        if !linked.is_null() && env.is_same_object(&linked, object)? {
            // These leaves have static final lifetime. These session-local roots
            // also prevent a swept/reused handle from acquiring this provenance.
            self.stream_leaves
                .insert(id, (leaf.clone(), env.new_global_ref(object)?));
        }
        Ok(())
    }

    /// Use the original route row, never dynamically linked descriptors. The
    /// JNI field names follow the pinned synthetic fields in declaration roles,
    /// independent of the anonymous constructor's parameter order.
    pub(super) fn stream_captures<'l>(
        &self,
        env: &mut JNIEnv<'l>,
        id: i32,
        route: &Route,
    ) -> Result<Option<StreamCaptures<'l>>, Fail> {
        if route.result.as_ref() != STREAM_DESC
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
        {
            return Ok(None);
        }
        let Some(row) = self.facts.try_member(id as usize) else {
            return Ok(None);
        };
        if row.field
            || row.is_static != (route.kind == RouteKind::Static)
            || row.owner != route.member.owner
            || row.name != route.member.name
            || row.desc != route.member.descriptor
        {
            return Ok(None);
        }
        let n = route.params.len();
        let mut fields = Vec::new();
        let class = match (row.owner, row.name, row.is_static, n) {
            (STREAM, "unit", true, 1)
                if row.desc == "(Ljava/lang/Object;)Lnet/minecraft/network/codec/StreamCodec;" =>
            {
                fields.push(("val$instance".into(), route.params[0].clone()));
                format!("{STREAM}$3")
            }
            (BYTE_BUF, "optional", true, 1)
                if row.desc
                    == "(Lnet/minecraft/network/codec/StreamCodec;)Lnet/minecraft/network/codec/StreamCodec;" =>
            {
                fields.push(("val$original".into(), route.params[0].clone()));
                format!("{BYTE_BUF}$25")
            }
            (
                BYTE_BUF,
                name @ ("fromCodec"
                | "fromCodecTrusted"
                | "fromCodecWithRegistries"
                | "fromCodecWithRegistriesTrusted"),
                true,
                1,
            ) if row.desc == FROM_CODEC => {
                fields.push(("val$codec".into(), route.params[0].clone()));
                let registries = name.starts_with("fromCodecWithRegistries");
                format!("{BYTE_BUF}${}", if registries { 20 } else { 19 })
            }
            (BYTE_BUF, "collection", true, 2) if row.desc == COLLECTION => {
                fields.push(("val$constructor".into(), route.params[0].clone()));
                fields.push(("val$elementCodec".into(), route.params[1].clone()));
                COLLECTION_CLASS.to_owned()
            }
            (BYTE_BUF, "idMapper", true, 2) => {
                fields.push(("val$byId".into(), route.params[0].clone()));
                fields.push(("val$toId".into(), route.params[1].clone()));
                format!("{BYTE_BUF}$31")
            }
            (STREAM, "map" | "dispatch", false, 2) => {
                let map = row.name == "map";
                fields.push(("this$0".into(), STREAM_DESC.into()));
                fields.push((
                    (if map { "val$to" } else { "val$type" }).into(),
                    route.params[0].clone(),
                ));
                fields.push((
                    (if map { "val$from" } else { "val$codec" }).into(),
                    route.params[1].clone(),
                ));
                format!("{STREAM}${}", if map { 4 } else { 6 })
            }
            (STREAM, "composite", true, 3..=29) if n % 2 == 1 => {
                for (i, pair) in route.params.as_chunks::<2>().0.iter().enumerate() {
                    fields.push((format!("val$codec{}", i + 1), pair[0].clone()));
                    fields.push((format!("val$getter{}", i + 1), pair[1].clone()));
                }
                fields.push(("val$constructor".into(), route.params[n - 1].clone()));
                format!("{STREAM}${}", n / 2 + 6)
            }
            _ => return Ok(None),
        };
        let refs =
            env.new_object_array(fields.len() as i32, "java/lang/Object", JObject::null())?;
        Ok(Some(StreamCaptures {
            class,
            fields,
            refs,
            has_receiver: !row.is_static,
        }))
    }
}

impl StreamCaptures<'_> {
    /// Calls on a leaf remain refused. These static constructors can
    /// store its original canonical host value without examining the Java
    /// object. Retain the refusing placeholder itself in the Java fields.
    pub(super) fn uses_components(&self, state: &State) -> bool {
        !state.stream_leaves.is_empty()
            && matches!(
                self.class.as_str(),
                PAIR_CLASS | FIVE_CLASS | COLLECTION_CLASS | FROM_CODEC_CLASS
            )
    }

    pub(super) fn components(
        &self,
        state: &State,
        env: &mut JNIEnv,
        args: &mut [Value],
    ) -> Result<(), Fail> {
        if !self.uses_components(state) || args.len() != self.fields.len() {
            return Ok(());
        }
        let mut inputs = None;
        for (i, arg) in args.iter().enumerate() {
            if super::placeholder_call(arg).is_none() {
                continue;
            }
            // Mixed, stale or unrelated unknowns must take the ordinary
            // guarded path with all the original operands unchanged.
            if self.fields[i].1 != STREAM_DESC && self.class != FROM_CODEC_CLASS {
                return Ok(());
            }
            let Some(id) = state.handles.id(arg) else {
                return Ok(());
            };
            let Some((leaf, pinned)) = state.stream_leaves.get(&id) else {
                return Ok(());
            };
            let object = env.get_object_array_element(&self.refs, i as i32)?;
            if state.handles.java_origin(id) || !env.is_same_object(pinned.as_obj(), &object)? {
                return Ok(());
            }
            inputs.get_or_insert_with(|| args.to_vec())[i] = leaf.clone();
        }
        if let Some(inputs) = inputs {
            args.clone_from_slice(&inputs);
        }
        Ok(())
    }

    /// Only a new factory result can own these edges. In particular a counted
    /// answer goes through ordinary placeholder encoding and captures nothing.
    pub(super) fn accepts(&self, value: &Value) -> bool {
        matches!(value, Value::Host(handle)
            if handle.kind() == HostKind::StreamCodec && handle.class() == Some(self.class.as_str()))
    }

    pub(super) fn receiver(&self, env: &mut JNIEnv, recv: &JObject) -> Result<(), Fail> {
        if self.has_receiver {
            env.set_object_array_element(&self.refs, 0, recv)?;
        }
        Ok(())
    }

    pub(super) fn argument(&self, env: &mut JNIEnv, i: usize, obj: &JObject) -> Result<(), Fail> {
        env.set_object_array_element(&self.refs, (i + usize::from(self.has_receiver)) as i32, obj)?;
        Ok(())
    }

    pub(super) fn copy_lanes(&self, env: &mut JNIEnv, recv: i64, args: &[i64]) -> Result<(), Fail> {
        let receiver = self.has_receiver.then_some(recv);
        for (i, id) in receiver.into_iter().chain(args.iter().copied()).enumerate() {
            if id != 0 {
                let object = super::object_for_id(env, id)?;
                if object.is_null() {
                    return Err(Fail::Refuse("stale stream codec capture".into()));
                }
                env.set_object_array_element(&self.refs, i as i32, &object)?;
                env.delete_local_ref(object)?;
            }
        }
        Ok(())
    }

    pub(super) fn install(&self, env: &mut JNIEnv, result: &JObject) -> Result<(), Fail> {
        if !env.is_instance_of(result, self.class.as_str())? {
            return Err(Fail::Refuse("wrong stream codec class".into()));
        }
        for (i, (name, desc)) in self.fields.iter().enumerate() {
            let object = env.get_object_array_element(&self.refs, i as i32)?;
            let target = desc
                .strip_prefix('L')
                .and_then(|s| s.strip_suffix(';'))
                .ok_or_else(|| Fail::Refuse("non-reference stream codec capture".into()))?;
            if !object.is_null() && !env.is_instance_of(&object, target)? {
                return Err(Fail::Refuse(format!("invalid stream codec capture {name}")));
            }
            env.set_field(
                result,
                name.as_str(),
                desc.as_str(),
                JValue::Object(&object),
            )?;
            env.delete_local_ref(object)?;
        }
        if self.class == COLLECTION_CLASS {
            env.set_field(result, "val$maxSize", "I", JValue::Int(i32::MAX))?;
        }
        Ok(())
    }
}
