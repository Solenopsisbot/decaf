//! Vanilla 26.3 static records whose identities come from the w1220-p1 offline capture
//! (`hj-scratch/w1220-p1/capture`, JDK 25.0.5 after `Bootstrap.bootStrap`, `unshare -rn`).
//!
//! * The `ColorCollection` statics: 18 of `Blocks` (`WOOL`, `BED`, `STAINED_GLASS`, ...) and 20 of
//!   `Items` (`DYE`, `WOOL`, ...). Each is one JVM record built by the audited shim constructor
//!   from the registry's own block or item identities, in record order, and pinned for the
//!   session (`colors.rs`). Every read returns that same record. With Fabric transfer active
//!   `transfer.rs` answers `Items.DYED_BUNDLE` and `DYED_SHULKER_BOX` with the same roots.
//!
//! * `Fluids.EMPTY`, `WATER` and `LAVA` when Fabric transfer is off (w1220-p1b). With transfer
//!   active (`TransferApi.status() == 1`) `transfer.rs` answers them, and an unverified transfer
//!   set (`-1`) still refuses there. Off transfer the read answers the same registry object
//!   `transfer.rs` would: the `game/fluid/<id>` handle, one session-pinned JVM object
//!   (`transfer::static_root`), carried as a subclass of its captured exact class
//!   (`game_object::exact_registry_class`). Mods read these outside Fabric transfer too.
//! * The `STREAM_CODEC` fields of `TypedDataComponent`, `ItemEnchantments` and `SlotDisplay`
//!   have one object each per session. Their respective classes are `TypedDataComponent$1`,
//!   `StreamCodec$7` and `StreamCodec$6` (see `StdHost::static_stream_codec`). The factories,
//!   `apply` and `map` take those objects. Encoding and decoding still count.
//! * `FluidVariant.PACKET_CODEC`, Fabric Transfer API 8.0.29's two-component composite
//!   (`StdHost::fluid_variant_stream_codec`): one session-pinned `StreamCodec$8`. Its `encode` and
//!   `decode` stay counted.
//! * `ItemContainerContents.STREAM_CODEC` (`StdHost::container_contents_codec`): one
//!   session-pinned `StreamCodec$4`. Its `encode` and `decode` stay counted. No Java object is
//!   made for its `CODEC`: only `set_component_codec` stores that one.
//! * `TagKey#hashCode` of a named tag whose registry key is one session-pinned JVM object
//!   (w1220-p1b): `31 * System.identityHashCode(registry key) + location.hashCode()`, the 26.3
//!   record hash (`StdHost::tag_hash_parts`). The identity hash is read from that very object, so
//!   it agrees with every other `hashCode` of the key in this JVM.
//!
//! Only the pinned Fabric surface qualifies, and only for a field the fact table declares. On
//! anything else the read falls through to the ordinary counted static field.
use super::*;

pub(super) const BLOCKS: &str = "net/minecraft/world/level/block/Blocks";
const BLOCK_DESC: &str = "Lnet/minecraft/world/level/block/Block;";
const ITEMS: &str = "net/minecraft/world/item/Items";
const ITEM_DESC: &str = "Lnet/minecraft/world/item/Item;";
const COLOR_DESC: &str = "Lnet/minecraft/world/level/block/ColorCollection;";
const FLUIDS: &str = "net/minecraft/world/level/material/Fluids";
const FLUID_VARIANT: &str = "net/fabricmc/fabric/api/transfer/v1/fluid/FluidVariant";
const VARIANT_CODECS: &str = "net/fabricmc/fabric/impl/transfer/VariantCodecs";
pub(super) const CONTAINER_CONTENTS: &str =
    "net/minecraft/world/item/component/ItemContainerContents";
const TAG_KEY: &str = "net/minecraft/tags/TagKey";
const RESOURCE_KEY_DESC: &str = "Lnet/minecraft/resources/ResourceKey;";

impl State {
    pub(super) fn vanilla_static_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: Option<&Value>,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        if let Some(answer) = self.static_stream_answer(env, route, recv, args)? {
            return Ok(Some(answer));
        }
        if let Some(answer) = self.fluid_static_answer(env, route, recv, args)? {
            return Ok(Some(answer));
        }
        if let Some(answer) = self.variant_stream_answer(env, route, recv, args)? {
            return Ok(Some(answer));
        }
        if let Some(answer) = self.container_stream_answer(env, route, recv, args)? {
            return Ok(Some(answer));
        }
        if let Some(answer) = self.tag_hash_answer(env, route, receiver, args)? {
            return Ok(Some(answer));
        }
        if let Some(answer) = self.beacon_effects_answer(env, route, recv, args)? {
            return Ok(Some(answer));
        }
        if let Some(answer) = self.vanilla_material_answer(env, route, recv, args)? {
            return Ok(Some(answer));
        }
        self.static_colors_answer(env, route, recv, args)
    }

    /// The `ColorCollection` statics of `Blocks` and `Items`: see the module docs.
    fn static_colors_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let r = &route.member;
        if route.kind != RouteKind::StaticField || r.descriptor != COLOR_DESC {
            return Ok(None);
        }
        let (class, ids, component) = match r.owner.as_str() {
            BLOCKS => ("Blocks", StdHost::block_color_ids(&r.name), BLOCK_DESC),
            ITEMS => ("Items", StdHost::item_color_ids(&r.name), ITEM_DESC),
            _ => return Ok(None),
        };
        if ids.is_none()
            || !self.supports_transfer_api()
            || !self
                .routes
                .fact_static_field(&r.owner, &r.name, &r.descriptor)
            || !self.selected_mixins_leave(&r.owner, &r.name, &r.descriptor, &[COLOR_COLLECTION])
        {
            return Ok(None);
        }
        if !recv.is_null() || args.is_some_and(|a| !a.is_null()) {
            return Err(Fail::Refuse(format!("malformed {class} static field read")));
        }
        let value = Value::Host(HostRef::new(
            HostKind::ColorCollection,
            format!("{class}.{}", r.name),
        ));
        // A NeoForge surface or a registration observed at one of the ids: unanswered.
        let host = self.backend.host();
        let Some(values) = (if class == "Blocks" {
            host.block_colors(&value)
        } else {
            host.item_colors(&value)
        }) else {
            return Ok(None);
        };
        self.backend.host_calls += 1;
        if let Some(record) = self.existing_dyed_record(env, &value)? {
            return Ok(Some(Produced::GlobalObject(record)));
        }
        Ok(Some(Produced::Transfer(transfer::Call::Colors(
            colors::Call::Dyed(value, values, component),
        ))))
    }

    /// `Fluids.EMPTY`/`WATER`/`LAVA` with Fabric transfer off: see the module docs.
    fn fluid_static_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let r = &route.member;
        if route.kind != RouteKind::StaticField
            || r.owner != FLUIDS
            || !matches!(r.name.as_str(), "EMPTY" | "WATER" | "LAVA")
            || !self.supports_transfer_api()
            || !self
                .routes
                .fact_static_field(FLUIDS, &r.name, &r.descriptor)
        {
            return Ok(None);
        }
        // The exact descriptor is checked by the host's own table: `EMPTY` is a `Fluid`,
        // `WATER`/`LAVA` are `FlowingFluid`s.
        let Some(value) = StdHost::transfer_static_field(r) else {
            return Ok(None);
        };
        // Active transfer answers in `transfer.rs`; an unverified transfer set refuses there.
        if transfer::active(env)?
            || !self.selected_mixins_leave(
                FLUIDS,
                &route.member.name,
                &route.member.descriptor,
                &[],
            )
        {
            return Ok(None);
        }
        if !recv.is_null() || args.is_some_and(|a| !a.is_null()) {
            return Err(Fail::Refuse("malformed Fluids static field read".into()));
        }
        if !matches!(&value, Value::Host(h) if transfer::static_root(h)) {
            return Ok(None);
        }
        let value = self.downgrade_unshimmed_answer(env, route, value)?;
        self.backend.host_calls += 1;
        Ok(Some(Produced::Value(value, Arc::clone(&route.result))))
    }

    /// Static stream codecs listed in the module docs.
    /// A Mixin that may change the field, the codec's class or `StreamCodec` leaves the read an
    /// ordinary counted static field.
    fn static_stream_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        const STREAM_CODEC: &str = "net/minecraft/network/codec/StreamCodec";
        let r = &route.member;
        if route.kind != RouteKind::StaticField {
            return Ok(None);
        }
        let Some((value, class)) = StdHost::static_stream_codec(r) else {
            return Ok(None);
        };
        if !self.pinned_fabric_surface()
            || !self
                .routes
                .fact_static_field(&r.owner, &r.name, &r.descriptor)
            || !self.selected_mixins_leave(&r.owner, &r.name, &r.descriptor, &[class, STREAM_CODEC])
            || !self.backend.host().static_stream_inputs_exact(&r.owner)
        {
            return Ok(None);
        }
        if !recv.is_null() || args.is_some_and(|a| !a.is_null()) {
            return Err(Fail::Refuse(
                "malformed stream codec static field read".into(),
            ));
        }
        let value = self.downgrade_unshimmed_answer(env, route, value)?;
        self.backend.host_calls += 1;
        Ok(Some(Produced::Value(value, Arc::clone(&route.result))))
    }

    /// `FluidVariant.PACKET_CODEC`: see the module docs. A Mixin that may change this field or the
    /// one it copies leaves the read an ordinary counted static field.
    fn variant_stream_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let r = &route.member;
        if route.kind != RouteKind::StaticField || r.owner != FLUID_VARIANT {
            return Ok(None);
        }
        let Some(value) = StdHost::fluid_variant_stream_codec(r) else {
            return Ok(None);
        };
        if !self.supports_transfer_api()
            || !self
                .routes
                .fact_static_field(FLUID_VARIANT, &r.name, &r.descriptor)
            || !self.selected_mixins_leave(FLUID_VARIANT, &r.name, &r.descriptor, &[])
            || !self.selected_mixins_leave(VARIANT_CODECS, "FLUID_PACKET_CODEC", &r.descriptor, &[])
        {
            return Ok(None);
        }
        if !recv.is_null() || args.is_some_and(|a| !a.is_null()) {
            return Err(Fail::Refuse(
                "malformed FluidVariant static field read".into(),
            ));
        }
        let value = self.downgrade_unshimmed_answer(env, route, value)?;
        self.backend.host_calls += 1;
        Ok(Some(Produced::Value(value, Arc::clone(&route.result))))
    }

    /// `ItemContainerContents.STREAM_CODEC`: see the module docs. A Mixin that may change the
    /// field leaves the read an ordinary counted static field.
    fn container_stream_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let r = &route.member;
        if route.kind != RouteKind::StaticField
            || r.owner != CONTAINER_CONTENTS
            || r.name != "STREAM_CODEC"
        {
            return Ok(None);
        }
        let Some(value) = StdHost::container_contents_codec(r) else {
            return Ok(None);
        };
        if !self.pinned_fabric_surface()
            || !self
                .routes
                .fact_static_field(CONTAINER_CONTENTS, &r.name, &r.descriptor)
            || !self.selected_mixins_leave(CONTAINER_CONTENTS, &r.name, &r.descriptor, &[])
        {
            return Ok(None);
        }
        if !recv.is_null() || args.is_some_and(|a| !a.is_null()) {
            return Err(Fail::Refuse(
                "malformed ItemContainerContents static field read".into(),
            ));
        }
        let value = self.downgrade_unshimmed_answer(env, route, value)?;
        self.backend.host_calls += 1;
        Ok(Some(Produced::Value(value, Arc::clone(&route.result))))
    }

    /// `TagKey#hashCode` from the registry key's JVM identity hash: see the module docs.
    fn tag_hash_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: Option<&Value>,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let r = &route.member;
        if route.kind != RouteKind::Virtual
            || r.owner != TAG_KEY
            || r.name != "hashCode"
            || r.descriptor != "()I"
            || !self.supports_transfer_api()
        {
            return Ok(None);
        }
        let Some((registry, location_hash)) = receiver.and_then(StdHost::tag_hash_parts) else {
            return Ok(None);
        };
        // Only a key that is one JVM object for the whole session has one identity hash, and
        // only while no selected game Mixin on `TagKey` reshapes `hashCode` or the fields a
        // constructor stores (`game_mixin_gate`).
        if !self.should_session_pin(&registry)
            || !self
                .backend
                .host()
                .game_method_exact(TAG_KEY, "hashCode", "()I")
        {
            return Ok(None);
        }
        if args.is_some_and(|a| !a.is_null() && env.get_array_length(a).is_ok_and(|n| n != 0)) {
            return Err(Fail::Refuse("TagKey#hashCode with arguments".into()));
        }
        let key = self.encode_value(env, registry, RESOURCE_KEY_DESC)?;
        let identity = env
            .call_static_method(
                "java/lang/System",
                "identityHashCode",
                "(Ljava/lang/Object;)I",
                &[JValue::Object(&key)],
            )?
            .i()?;
        self.backend.host_calls += 1;
        Ok(Some(Produced::Value(
            Value::Int(31i32.wrapping_mul(identity).wrapping_add(location_hash)),
            Arc::clone(&route.result),
        )))
    }

    /// w1220-p1b (review P2-1): whether the launch's selected game Mixins leave the captured
    /// `static final owner.field` and the instances of `value_classes` as vanilla builds them
    /// (`horizon_native_java::game_mixin_gate`). A read that fails this falls through to the
    /// ordinary counted static field.
    pub(super) fn selected_mixins_leave(
        &mut self,
        owner: &str,
        field: &str,
        descriptor: &str,
        value_classes: &[&str],
    ) -> bool {
        let host = self.backend.host();
        host.game_static_exact(owner, field, descriptor)
            && value_classes
                .iter()
                .all(|class| host.game_class_exact(class))
    }
}
