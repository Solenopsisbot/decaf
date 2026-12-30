//! Access-widened reads and writes of `validBlocks` on vanilla's `BlockEntityTypes.BEEHIVE`
//! (Friends & Foes). The rewritten sites ask here first (`sandbox/Tweaks.java`); a null or false
//! answer sends them on to the ordinary count.
//!
//! From javap of 26.3, `BlockEntityTypes.<clinit>` registers BEEHIVE with `Blocks.BEE_NEST` and
//! `Blocks.BEEHIVE`, and `BlockEntityType.<init>` stores the set it is given. Fabric API's audited
//! `BlockEntityTypeMixin` replaces a set that is no `HashSet` with `new HashSet<>(set)` when the
//! constructor returns, and `addValidBlock` adds to the set the field holds. So the field holds one
//! mutable `HashSet` of two blocks, the same object on every read, until something writes it.
//!
//! That object is made on the first read and kept for the session. A write keeps the mod's own
//! object. Decaf cannot see or deliver what a mod changes in either, so each answered read and each
//! kept write counts, like the additions to a sign (`block_entities.rs`).
//!
//! A call that may have changed the field or its set without passing here ends every answer
//! ([`changes`], [`refusal_hides`]). It is never made good again in the session.

use super::block_entities::{BLOCK_ENTITY_TYPES, EXTENDED, FABRIC_TYPE, OWNER};
use super::*;

const OWNER_DESC: &str = "Lnet/minecraft/world/level/block/entity/BlockEntityType;";
const FIELD: &str = "validBlocks";
const BLOCK: &str = "net/minecraft/world/level/block/Block";
const BLOCK_DESC: &str = "Lnet/minecraft/world/level/block/Block;";
const BEEHIVE_BLOCK: &str = "net/minecraft/world/level/block/BeehiveBlock";
const HASH_SET: &str = "java/util/HashSet";
/// `@Accessor("validBlocks")`, which hands out the set itself.
const ACCESSOR: &str = "net/fabricmc/fabric/mixin/lookup/BlockEntityTypeAccessor";
/// The vanilla set: the shim's getter of each `Blocks` field, and its block.
const VANILLA: [(&str, &str); 2] = [
    ("$decaf$get$BEE_NEST", "minecraft:bee_nest"),
    ("$decaf$get$BEEHIVE", "minecraft:beehive"),
];
/// 26.3's superclasses of `BeehiveBlock`, below `Object`. None has a `hashCode` or an `equals`.
const KEY_CLASSES: [&str; 4] = [
    BEEHIVE_BLOCK,
    "net/minecraft/world/level/block/BaseEntityBlock",
    BLOCK,
    "net/minecraft/world/level/block/state/BlockBehaviour",
];
/// Packages and classes that reach a private field of any class.
pub(super) const REFLECTION: [&str; 6] = [
    "java/lang/reflect/",
    "java/lang/invoke/",
    "kotlin/reflect/",
    "org/apache/commons/lang3/reflect/",
    "sun/misc/Unsafe",
    "jdk/internal/misc/Unsafe",
];
const UNKNOWN_VALUE: &str = ": unknown value from counted host call ";

/// Fabric's `addValidBlock`. On another type it leaves BEEHIVE's set alone, so the boxed entry
/// waits for the receiver.
pub(super) fn adds(member: &MethodRef) -> bool {
    member.name == "addValidBlock"
        && matches!(member.owner.as_str(), OWNER | FABRIC_TYPE | EXTENDED)
}

/// Whether a call of `member`, however it is answered, may change BEEHIVE's set unseen or let a mod
/// do so. The key of a widened site starts with `:` and is no such call: the site was here first,
/// and [`State::beehive_read`] or [`State::beehive_put`] decided it.
pub(super) fn changes(member: &MethodRef) -> bool {
    let owner = member.owner.as_str();
    adds(member)
        || (member.name == FIELD
            && !member.descriptor.starts_with(':')
            && matches!(owner, OWNER | EXTENDED))
        || (member.name == "getBlocks" && owner == ACCESSOR)
        || REFLECTION.iter().any(|package| owner.starts_with(package))
}

/// Whether a refused operation, by its text, may be one that changes the set in the game. A use of
/// a counted value names the call that value came from last. That call was judged when it counted.
pub(super) fn refusal_hides(text: &str) -> bool {
    let site = refused_site(text);
    site.contains("BlockEntityType") || REFLECTION.iter().any(|package| site.contains(package))
}

/// The operation a refusal's text names, without the counted call its value came from.
pub(super) fn refused_site(text: &str) -> &str {
    text.split_once(UNKNOWN_VALUE)
        .map_or(text, |(site, _)| site)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Receiver {
    Beehive,
    /// Another vanilla type, or one a mod constructed.
    Other,
    Unknown,
}

enum Read<'l> {
    /// The object the field holds.
    Held(JObject<'l>),
    /// Nothing has read or written the field yet.
    First,
    Counted,
}

/// `Bridge.validBlocks(type)`: the set, or null when the read is to be counted.
pub(super) extern "system" fn read<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    receiver: JObject<'l>,
) -> jobject {
    worker_boundary(&mut env, std::ptr::null_mut(), |env| {
        match read_set(env, &receiver) {
            Ok(Some(set)) => set.into_raw(),
            Ok(None) => std::ptr::null_mut(),
            // The site counts the read. A Java exception stays pending.
            Err(_) => {
                unseen();
                std::ptr::null_mut()
            }
        }
    })
}

/// `Bridge.putValidBlocks(type, set)`: whether the write was kept. A false one is to be counted.
pub(super) extern "system" fn put<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    receiver: JObject<'l>,
    set: JObject<'l>,
) -> jboolean {
    worker_boundary(&mut env, 0, |env| {
        match retrying(env, |state, env| state.beehive_put(env, &receiver, &set)) {
            Ok(kept) => jboolean::from(kept),
            Err(_) => {
                unseen();
                0
            }
        }
    })
}

/// Also from a worker or a task window, where [`retrying`] refuses.
fn unseen() {
    let _ = access_context(|state| {
        state.backend.valid_blocks_unseen = true;
        Ok(())
    });
}

fn read_set<'l>(env: &mut JNIEnv<'l>, receiver: &JObject) -> Result<Option<JObject<'l>>, Fail> {
    match retrying(env, |state, env| state.beehive_read(env, receiver))? {
        Read::Held(set) => Ok(Some(set)),
        Read::Counted => Ok(None),
        Read::First => {
            let set = vanilla_set(env)?;
            if set.is_none() {
                unseen();
            }
            Ok(set)
        }
    }
}

/// What the game and Fabric's constructor hook leave in the field. The state is released: the
/// getters, and the `hashCode` of a vanilla block's object, come back through the bridge.
fn vanilla_set<'l>(env: &mut JNIEnv<'l>) -> Result<Option<JObject<'l>>, Fail> {
    let counted = item_values::counted_total(env)?;
    let set = env.new_object(HASH_SET, "()V", &[])?;
    for (getter, id) in VANILLA {
        let block = env
            .call_static_method(
                vanilla_statics::BLOCKS,
                getter,
                format!("(){BLOCK_DESC}"),
                &[],
            )?
            .l()?;
        if !retrying(env, |state, env| state.is_vanilla_block(env, &block, id))? {
            return Ok(None);
        }
        let added = env
            .call_method(
                &set,
                "add",
                "(Ljava/lang/Object;)Z",
                &[JValue::Object(&block)],
            )?
            .z()?;
        env.delete_local_ref(block)?;
        if !added {
            return Ok(None);
        }
    }
    if item_values::counted_total(env)? != counted {
        return Ok(None);
    }
    let kept = retrying(env, |state, env| {
        // The calls above ran with the state released.
        if state.backend.valid_blocks_unseen || state.beehive_valid_blocks.is_some() {
            return Ok(false);
        }
        let held = env.new_global_ref(&set)?;
        state.note_undelivered("<valid blocks exposed>")?;
        state.beehive_valid_blocks = Some(held);
        Ok(true)
    })?;
    Ok(kept.then_some(set))
}

impl State {
    /// A read through a widened site. One that is not answered and may be of BEEHIVE ends the
    /// answers: its placeholder refuses the change the game would have made.
    fn beehive_read<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        receiver: &JObject,
    ) -> Result<Read<'l>, Fail> {
        match self.valid_blocks_receiver(env, receiver)? {
            Receiver::Other => return Ok(Read::Counted),
            Receiver::Beehive if self.beehive_set_known(env) => {}
            _ => {
                self.backend.valid_blocks_unseen = true;
                return Ok(Read::Counted);
            }
        }
        if !self.backend.answers_for(&[(
            "net/minecraft/world/level/block/entity/BlockEntityType",
            "validBlocks",
            "Ljava/util/Set;",
        )]) {
            return Ok(Read::Counted);
        }
        let Some(held) = self.beehive_valid_blocks.clone() else {
            return Ok(Read::First);
        };
        let set = env.new_local_ref(held.as_obj())?;
        self.note_undelivered("<valid blocks exposed>")?;
        Ok(Read::Held(set))
    }

    /// A write through a widened site. The field holds what was stored, so any later read is the
    /// mod's own object. Only a real `HashSet` is kept: no counted value can be in one, for adding
    /// it asks for its `hashCode`.
    fn beehive_put(
        &mut self,
        env: &mut JNIEnv,
        receiver: &JObject,
        set: &JObject,
    ) -> Result<bool, Fail> {
        match self.valid_blocks_receiver(env, receiver)? {
            Receiver::Other => return Ok(false),
            Receiver::Beehive if self.beehive_set_known(env) && is_hash_set(env, set)? => {}
            _ => {
                self.backend.valid_blocks_unseen = true;
                return Ok(false);
            }
        }
        let held = env.new_global_ref(set)?;
        self.note_undelivered("<valid blocks not delivered>")?;
        self.beehive_valid_blocks = Some(held);
        Ok(true)
    }

    fn valid_blocks_receiver(
        &mut self,
        env: &mut JNIEnv,
        receiver: &JObject,
    ) -> Result<Receiver, Fail> {
        if receiver.is_null() || !self.is_instance_of(env, receiver, OWNER)? {
            return Ok(Receiver::Unknown);
        }
        let value = self.decode_value(env, receiver, OWNER_DESC)?;
        Ok(self.valid_blocks_type(&value))
    }

    fn valid_blocks_type(&self, value: &Value) -> Receiver {
        match StdHost::vanilla_block_entity_type(value) {
            Some("minecraft:beehive") => Receiver::Beehive,
            Some(_) => Receiver::Other,
            None if java_allocated(value)
                && self
                    .handles
                    .id(value)
                    .is_some_and(|id| self.handles.java_origin(id)) =>
            {
                Receiver::Other
            }
            None => Receiver::Unknown,
        }
    }

    /// An `addValidBlock` whose receiver is surely another type left BEEHIVE's set alone.
    pub(super) fn settle_valid_block_add(&mut self, member: &MethodRef, receiver: &Value) {
        if self.backend.valid_block_add_open
            && adds(member)
            && self.valid_blocks_type(receiver) == Receiver::Other
        {
            self.backend.valid_block_add_open = false;
        }
    }

    /// Whether the field surely holds what the module docs say, or what a mod stored through
    /// [`Self::beehive_put`].
    fn beehive_set_known(&mut self, env: &mut JNIEnv) -> bool {
        !self.backend.valid_blocks_unseen
            && !self.backend.host_only
            && self.before_freeze
            && off_dispatch_origin().is_none()
            && self.pinned_fabric_surface()
            && self.routes.uses_facts(&self.facts)
            // Fabric's hook is on the class, and every other Mixin there is an audited one that
            // leaves the field alone.
            && self.fabric_valid_blocks_known(env)
            && block_entities::owner_known(env, BLOCK_ENTITY_TYPES)
            && self.selected_mixins_leave(
                BLOCK_ENTITY_TYPES,
                "BEEHIVE",
                OWNER_DESC,
                &[BLOCK_ENTITY_TYPES],
            )
            && {
                let host = self.backend.host();
                VANILLA
                    .iter()
                    .all(|(_, id)| host.vanilla_block_class(id) == Some(BEEHIVE_BLOCK))
                    && host.keyed_by_identity(&KEY_CLASSES.map(str::to_owned))
            }
    }

    /// Whether `block` is the game's own block `id`, whose object hashes by identity.
    fn is_vanilla_block(
        &mut self,
        env: &mut JNIEnv,
        block: &JObject,
        id: &str,
    ) -> Result<bool, Fail> {
        if block.is_null() || !self.is_instance_of(env, block, BLOCK)? {
            return Ok(false);
        }
        let value = self.decode_value(env, block, BLOCK_DESC)?;
        Ok(matches!(&value, Value::Host(handle)
            if is_identity_hashed_registry_object(handle)
                && handle.key().strip_prefix("game/block/") == Some(id)))
    }

    /// Nothing carries the mod's changes to the game.
    fn note_undelivered(&mut self, what: &str) -> Result<(), Fail> {
        self.backend.host_calls += 1;
        self.backend
            .model_context()
            .record_unknown_host_call(&MethodRef {
                owner: "decaf/BlockEntityType".into(),
                name: what.into(),
                descriptor: "()V".into(),
            })
            .map_err(native_fail)
    }
}

fn is_hash_set(env: &mut JNIEnv, set: &JObject) -> Result<bool, Fail> {
    if set.is_null() {
        return Ok(false);
    }
    let class = env.get_object_class(set)?;
    let exact = env.find_class(HASH_SET)?;
    Ok(env.is_same_object(&class, &exact)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ADD_DESC: &str = "(Lnet/minecraft/world/level/block/Block;)V";

    fn member(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    #[test]
    fn a_member_that_may_change_the_set_is_known() {
        let set = "Ljava/util/Set;";
        for (owner, name, descriptor, expected) in [
            (OWNER, "addValidBlock", ADD_DESC, true),
            (FABRIC_TYPE, "addValidBlock", ADD_DESC, true),
            (EXTENDED, "addValidBlock", ADD_DESC, true),
            (OWNER, FIELD, set, true),
            (ACCESSOR, "getBlocks", "()Ljava/util/Set;", true),
            (
                "kotlin/reflect/KMutableProperty1",
                "set",
                "(Ljava/lang/Object;Ljava/lang/Object;)V",
                true,
            ),
            (
                "java/lang/reflect/Field",
                "set",
                "(Ljava/lang/Object;Ljava/lang/Object;)V",
                true,
            ),
            (
                "java/lang/invoke/MethodHandles",
                "privateLookupIn",
                "()V",
                true,
            ),
            (
                "sun/misc/Unsafe",
                "putObject",
                "(Ljava/lang/Object;JLjava/lang/Object;)V",
                true,
            ),
            // The site's own count.
            (OWNER, FIELD, ":Ljava/util/Set;", false),
            (
                OWNER,
                "isValid",
                "(Lnet/minecraft/world/level/block/state/BlockState;)Z",
                false,
            ),
            (
                "decaf/BlockEntityType",
                "<valid blocks exposed>",
                "()V",
                false,
            ),
            ("fx/Other", "addValidBlock", ADD_DESC, false),
        ] {
            assert_eq!(
                changes(&member(owner, name, descriptor)),
                expected,
                "{owner}#{name}{descriptor}"
            );
        }
    }

    #[test]
    fn a_refusal_that_may_hide_a_change_is_known() {
        for (text, expected) in [
            (
                "class tweaker field net/minecraft/world/level/block/entity/BlockEntityType#validBlocks:Ljava/util/Set;",
                true,
            ),
            ("java/lang/reflect/Field#setAccessible(Z)V", true),
            (
                "java/lang/reflect/Method#invoke: unknown value from counted host call fx/A#b()V was used",
                true,
            ),
            // Another type's counted set. BEEHIVE's own ended the answers when it counted.
            (
                "java/util/Set#size()I: unknown value from counted host call net/minecraft/world/level/block/entity/BlockEntityType#validBlocks:Ljava/util/Set; was used",
                false,
            ),
            ("java/util/Map#clear()V", false),
        ] {
            assert_eq!(refusal_hides(text), expected, "{text}");
        }
    }

    /// The boxed entry waits for the receiver. The lanes cannot see it, and nothing takes an
    /// earlier change back.
    #[test]
    fn an_addition_ends_the_answers_unless_its_receiver_is_another_type() {
        let state = || {
            let mut state = State::new(StdHost::new(), Facts::default())
                .with_routes([RouteSpec {
                    kind: RouteKind::Virtual,
                    member: member(OWNER, "addValidBlock", ADD_DESC),
                }])
                .unwrap();
            state.ensure_models_bound().unwrap();
            state
        };
        let flags = |state: &State| {
            (
                state.backend.valid_blocks_unseen,
                state.backend.valid_block_add_open,
            )
        };
        let mut boxed = state();
        boxed.enter_boxed_route(0, None).unwrap();
        assert_eq!(flags(&boxed), (false, true));
        // Marker text is no vanilla type.
        let add = member(OWNER, "addValidBlock", ADD_DESC);
        boxed.settle_valid_block_add(&add, &Value::Ref(Some("minecraft:sign".into())));
        assert_eq!(flags(&boxed), (false, true));
        for (field, waits) in [("BEEHIVE", true), ("SIGN", false)] {
            let mut entered = state();
            entered.enter_boxed_route(0, None).unwrap();
            let kind = entered
                .backend
                .host()
                .get_static(&member(BLOCK_ENTITY_TYPES, field, OWNER_DESC))
                .unwrap();
            entered.settle_valid_block_add(&add, &kind);
            assert_eq!(flags(&entered), (false, waits), "{field}");
        }
        let mut earlier = state();
        earlier.backend.valid_blocks_unseen = true;
        earlier.enter_boxed_route(0, None).unwrap();
        assert_eq!(flags(&earlier), (true, false));
        let mut lane = state();
        let route = Arc::clone(lane.route(0).unwrap());
        lane.backend.note_hooked_route_entry(&route);
        assert_eq!(flags(&lane), (true, false));
    }
}
