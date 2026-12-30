//! `BeaconBlockEntity.BEACON_EFFECTS` and `VALID_EFFECTS`, for a mod that puts its own effect into
//! the beacon's first tier (Friends & Foes' `registerBeaconEffects`).
//!
//! From javap of 26.3, `BeaconBlockEntity.<clinit>` stores
//! `List.of(List.of(SPEED, HASTE), List.of(RESISTANCE, JUMP_BOOST), List.of(STRENGTH),
//! List.of(REGENERATION))` of `MobEffects`' holders, and those six holders collected with
//! `Collectors.toSet()`, a `HashSet`. No other method of the class stores either field.
//! `Holder.Reference` has no `hashCode` or `equals`, so both compare the holders by identity.
//!
//! The mod copies the list, stores its own through a `@Mutable` accessor, and does the same to the
//! set. A plain read of the public list is answered in [`State::beacon_effects_answer`]. The
//! accessor's calls come here from `Bridge` (`fabric/BeaconAccessor.java`). Each table is made on
//! its first read, from the objects the `MobEffects` getters answer, and is one object until a
//! mod stores another. After that the field holds the mod's own object, whatever its class.
//!
//! The game sees none of a mod's changes. Each kept write counts, and so does each read of an
//! object a mod could change unseen: the set, and a stored list. Vanilla's own lists are immutable,
//! so a read of them hides nothing.
//!
//! A call that may have changed a field without passing here ends every answer ([`changes`],
//! [`refusal_hides`]). It is never made good again in the session.

use super::valid_blocks::{REFLECTION, refused_site};
use super::*;

const OWNER: &str = "net/minecraft/world/level/block/entity/BeaconBlockEntity";
const LIST: &str = "java/util/List";
const LIST_DESC: &str = "Ljava/util/List;";
const MOB_EFFECTS: &str = "net/minecraft/world/effect/MobEffects";
const HOLDER_DESC: &str = "Lnet/minecraft/core/Holder;";
/// The exact class of every vanilla effect's holder.
const REFERENCE: &str = "net/minecraft/core/Holder$Reference";
/// The one Mixin whose accessors of the tables reach this module.
const ACCESSOR: &str = "com/faboslav/friendsandfoes/common/mixin/BeaconBlockEntityAccessor";
/// `<clinit>`'s tiers, by `MobEffects` field.
const TIERS: [&[&str]; 4] = [
    &["SPEED", "HASTE"],
    &["RESISTANCE", "JUMP_BOOST"],
    &["STRENGTH"],
    &["REGENERATION"],
];

/// What the two fields hold, once a mod read or stored one.
#[derive(Default)]
pub(super) struct Tables {
    effects: Option<GlobalRef>,
    /// `effects` is a mod's own list.
    stored: bool,
    valid: Option<GlobalRef>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Table {
    Effects,
    Valid,
}

impl Tables {
    fn slot(&mut self, table: Table) -> &mut Option<GlobalRef> {
        match table {
            Table::Effects => &mut self.effects,
            Table::Valid => &mut self.valid,
        }
    }
}

/// Whether `field` is one of the two tables.
pub(super) fn stores(field: &MethodRef) -> bool {
    field.owner == OWNER && matches!(field.name.as_str(), "BEACON_EFFECTS" | "VALID_EFFECTS")
}

/// Whether a call of `member`, however it is answered, may change a table unseen or let a mod do so.
/// The key of a site a class tweaker opened, and of an accessor's write that was not kept, has a
/// descriptor that starts with `:`. A plain read of the public list has none and changes nothing.
pub(super) fn changes(member: &MethodRef) -> bool {
    (stores(member) && member.descriptor.starts_with(':'))
        || REFLECTION
            .iter()
            .any(|package| member.owner.starts_with(package))
}

/// Whether a refused operation, by its text, may be one that changes a table in the game.
pub(super) fn refusal_hides(text: &str) -> bool {
    let site = refused_site(text);
    site.contains("BeaconBlockEntity") || REFLECTION.iter().any(|package| site.contains(package))
}

/// `Bridge.readValidBeaconEffects()`: the set, or null when the read is to be counted.
pub(super) extern "system" fn read_valid<'l>(mut env: JNIEnv<'l>, _class: JClass<'l>) -> jobject {
    worker_boundary(&mut env, std::ptr::null_mut(), |env| {
        match valid_set(env) {
            Ok(Some(set)) => set.into_raw(),
            Ok(None) => std::ptr::null_mut(),
            // A Java exception stays pending.
            Err(_) => {
                unseen();
                std::ptr::null_mut()
            }
        }
    })
}

/// `Bridge.keepBeaconEffects(table, valid)`: whether the write was kept. A false one is refused.
pub(super) extern "system" fn keep<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    object: JObject<'l>,
    valid: jboolean,
) -> jboolean {
    let table = if valid == 0 {
        Table::Effects
    } else {
        Table::Valid
    };
    worker_boundary(&mut env, 0, |env| {
        match retrying(env, |state, env| {
            state.beacon_effects_put(env, table, &object)
        }) {
            Ok(kept) => jboolean::from(kept),
            Err(_) => {
                unseen();
                0
            }
        }
    })
}

/// The first read of the list, after [`State::beacon_effects_answer`] found the field known.
pub(super) fn first_read<'l>(env: &mut JNIEnv<'l>) -> Result<JObject<'l>, Fail> {
    vanilla(env, Table::Effects)?
        .ok_or_else(|| Fail::Refuse("vanilla's beacon effects are not all known".into()))
}

/// Also from a worker or a task window, where [`retrying`] refuses.
fn unseen() {
    let _ = access_context(|state| {
        state.backend.beacon_effects_unseen = true;
        Ok(())
    });
}

fn valid_set<'l>(env: &mut JNIEnv<'l>) -> Result<Option<JObject<'l>>, Fail> {
    enum Read<'l> {
        Held(JObject<'l>),
        First,
        Counted,
    }
    let read = retrying(env, |state, env| {
        const FIELD: (&str, &str, &str) = (OWNER, "VALID_EFFECTS", "Ljava/util/Set;");
        if !state.beacon_effects_known(env) || !state.backend.answers_for(&[FIELD]) {
            // The placeholder refuses the change the game would have made.
            state.backend.beacon_effects_unseen = true;
            return Ok(Read::Counted);
        }
        let Some(held) = state.beacon_effects.valid.clone() else {
            return Ok(Read::First);
        };
        let set = env.new_local_ref(held.as_obj())?;
        state.note_beacon("<valid effects exposed>")?;
        Ok(Read::Held(set))
    })?;
    match read {
        Read::Held(set) => Ok(Some(set)),
        Read::Counted => Ok(None),
        Read::First => {
            let set = vanilla(env, Table::Valid)?;
            if set.is_none() {
                unseen();
            }
            Ok(set)
        }
    }
}

/// What `<clinit>` stores in `table`, kept as what the field holds. The state is released: the
/// getters come back through the bridge.
fn vanilla<'l>(env: &mut JNIEnv<'l>, table: Table) -> Result<Option<JObject<'l>>, Fail> {
    let counted = item_values::counted_total(env)?;
    let mut tiers = Vec::with_capacity(TIERS.len());
    for fields in TIERS {
        let mut tier = Vec::with_capacity(fields.len());
        for field in fields {
            let holder = env
                .call_static_method(
                    MOB_EFFECTS,
                    format!("$decaf$get${field}"),
                    format!("(){HOLDER_DESC}"),
                    &[],
                )?
                .l()?;
            if !retrying(env, |state, env| {
                state.is_effect_holder(env, &holder, field)
            })? {
                return Ok(None);
            }
            tier.push(holder);
        }
        tiers.push(tier);
    }
    let made = match table {
        Table::Effects => {
            let mut lists = Vec::with_capacity(tiers.len());
            for tier in &tiers {
                lists.push(list_of(env, tier)?);
            }
            list_of(env, &lists)?
        }
        Table::Valid => {
            let set = env.new_object("java/util/HashSet", "()V", &[])?;
            for holder in tiers.iter().flatten() {
                let added = env
                    .call_method(
                        &set,
                        "add",
                        "(Ljava/lang/Object;)Z",
                        &[JValue::Object(holder)],
                    )?
                    .z()?;
                if !added {
                    return Ok(None);
                }
            }
            set
        }
    };
    if item_values::counted_total(env)? != counted {
        return Ok(None);
    }
    let kept = retrying(env, |state, env| {
        // The calls above ran with the state released.
        if state.backend.beacon_effects_unseen || state.beacon_effects.slot(table).is_some() {
            return Ok(false);
        }
        let held = env.new_global_ref(&made)?;
        match table {
            Table::Effects => state.backend.host_calls += 1,
            Table::Valid => state.note_beacon("<valid effects exposed>")?,
        }
        *state.beacon_effects.slot(table) = Some(held);
        Ok(true)
    })?;
    Ok(kept.then_some(made))
}

/// `List.of` of up to ten elements, by the overload `<clinit>` calls.
fn list_of<'l>(env: &mut JNIEnv<'l>, elements: &[JObject<'l>]) -> Result<JObject<'l>, Fail> {
    let args: Vec<JValue> = elements.iter().map(JValue::Object).collect();
    let descriptor = format!(
        "({}){LIST_DESC}",
        "Ljava/lang/Object;".repeat(elements.len())
    );
    Ok(env.call_static_method(LIST, "of", descriptor, &args)?.l()?)
}

impl State {
    /// A mod's `getstatic` of the public list.
    pub(super) fn beacon_effects_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let r = &route.member;
        if route.kind != RouteKind::StaticField
            || r.owner != OWNER
            || r.name != "BEACON_EFFECTS"
            || r.descriptor != LIST_DESC
            || !self
                .routes
                .fact_static_field(&r.owner, &r.name, &r.descriptor)
            || !self.beacon_effects_known(env)
        {
            return Ok(None);
        }
        if !recv.is_null() || args.is_some_and(|a| !a.is_null()) {
            return Err(Fail::Refuse("malformed beacon effects read".into()));
        }
        let Some(held) = self.beacon_effects.effects.clone() else {
            return Ok(Some(Produced::BeaconEffects));
        };
        let list = env.new_local_ref(held.as_obj())?;
        if self.beacon_effects.stored {
            self.note_beacon("<beacon effects exposed>")?;
        } else {
            self.backend.host_calls += 1;
        }
        Ok(Some(Produced::GlobalObject(list)))
    }

    /// A write through the accessor. The field then holds the mod's own object, and every later
    /// read is that object. A null or a value of another type is not kept.
    fn beacon_effects_put(
        &mut self,
        env: &mut JNIEnv,
        table: Table,
        object: &JObject,
    ) -> Result<bool, Fail> {
        let (class, count) = match table {
            Table::Effects => (LIST, "<beacon effects not delivered>"),
            Table::Valid => ("java/util/Set", "<valid effects not delivered>"),
        };
        if object.is_null()
            || !env.is_instance_of(object, class)?
            || !self.beacon_effects_known(env)
        {
            self.backend.beacon_effects_unseen = true;
            return Ok(false);
        }
        let held = env.new_global_ref(object)?;
        self.note_beacon(count)?;
        *self.beacon_effects.slot(table) = Some(held);
        self.beacon_effects.stored |= table == Table::Effects;
        Ok(true)
    }

    /// Whether the fields surely hold what the module docs say, or what a mod stored through
    /// [`Self::beacon_effects_put`].
    fn beacon_effects_known(&mut self, env: &mut JNIEnv) -> bool {
        if self.backend.beacon_effects_unseen
            || self.backend.host_only
            || !self.before_freeze
            || off_dispatch_origin().is_some()
            || !self.pinned_fabric_surface()
            || !block_entities::owner_known(env, OWNER)
            || !block_entities::owner_known(env, MOB_EFFECTS)
        {
            return false;
        }
        let routed = block_entities::entrypoints_say(env, "beaconAccessorRouted", ACCESSOR);
        let host = self.backend.host();
        host.game_beacon_effects_kept(routed) && host.keyed_by_identity(&[REFERENCE.to_owned()])
    }

    /// Whether `holder` is the registry's own holder of the effect `MobEffects.<field>` names.
    fn is_effect_holder(
        &mut self,
        env: &mut JNIEnv,
        holder: &JObject,
        field: &str,
    ) -> Result<bool, Fail> {
        if holder.is_null() || !self.is_instance_of(env, holder, REFERENCE)? {
            return Ok(false);
        }
        let value = self.decode_value(env, holder, HOLDER_DESC)?;
        let vanilla = self
            .backend
            .host()
            .get_static(&MethodRef {
                owner: MOB_EFFECTS.into(),
                name: field.into(),
                descriptor: HOLDER_DESC.into(),
            })
            .map_err(native_fail)?;
        Ok(value == vanilla
            && matches!(&value, Value::Host(handle) if handle.kind() == HostKind::RegistryHolder))
    }

    /// Nothing carries a mod's changes to the game.
    fn note_beacon(&mut self, what: &str) -> Result<(), Fail> {
        self.backend.host_calls += 1;
        self.backend
            .model_context()
            .record_unknown_host_call(&MethodRef {
                owner: "decaf/BeaconBlockEntity".into(),
                name: what.into(),
                descriptor: "()V".into(),
            })
            .map_err(native_fail)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    #[test]
    fn a_member_that_may_change_a_table_is_known() {
        for (owner, name, descriptor, expected) in [
            (OWNER, "BEACON_EFFECTS", ":Ljava/util/List;", true),
            (OWNER, "VALID_EFFECTS", ":Ljava/util/Set;", true),
            // The plain read, answered or counted.
            (OWNER, "BEACON_EFFECTS", LIST_DESC, false),
            (OWNER, "levels", ":I", false),
            ("fx/Other", "BEACON_EFFECTS", ":Ljava/util/List;", false),
            (
                "java/lang/reflect/Field",
                "set",
                "(Ljava/lang/Object;Ljava/lang/Object;)V",
                true,
            ),
            (
                "sun/misc/Unsafe",
                "putObject",
                "(Ljava/lang/Object;JLjava/lang/Object;)V",
                true,
            ),
            (
                "decaf/BeaconBlockEntity",
                "<valid effects exposed>",
                "()V",
                false,
            ),
        ] {
            assert_eq!(
                changes(&member(owner, name, descriptor)),
                expected,
                "{owner}#{name}{descriptor}"
            );
        }
    }

    #[test]
    fn a_refusal_that_may_hide_a_change_of_a_table_is_known() {
        for (text, expected) in [
            (
                "class tweaker field net/minecraft/world/level/block/entity/BeaconBlockEntity#VALID_EFFECTS:Ljava/util/Set;",
                true,
            ),
            (
                "com/faboslav/friendsandfoes/common/mixin/BeaconBlockEntityAccessor#friendsandfoes$setValidEffects: unknown value from counted host call a/B#c()V was used",
                true,
            ),
            ("java/lang/reflect/Field#setAccessible(Z)V", true),
            // A use of a counted read's placeholder changed nothing.
            (
                "java/util/List#toArray()[Ljava/lang/Object;: unknown value from counted host call net/minecraft/world/level/block/entity/BeaconBlockEntity#BEACON_EFFECTSLjava/util/List; was used",
                false,
            ),
            ("java/util/Map#clear()V", false),
        ] {
            assert_eq!(refusal_hides(text), expected, "{text}");
        }
    }

    /// A call that enters a route, a call counted at the mod's own site and a refusal each end the
    /// answers, and the plain read does not.
    #[test]
    fn an_unseen_change_ends_the_answers() {
        let mut state = State::new(StdHost::new(), Facts::default());
        state.ensure_models_bound().unwrap();
        state
            .backend
            .note_poi_map_exposed(&member(OWNER, "BEACON_EFFECTS", LIST_DESC));
        assert!(!state.backend.beacon_effects_unseen);
        state.note_counted_poi_write(&member(OWNER, "VALID_EFFECTS", ":Ljava/util/Set;"));
        assert!(state.backend.beacon_effects_unseen);

        let mut state = State::new(StdHost::new(), Facts::default());
        state.ensure_models_bound().unwrap();
        Refusal {
            text: "java/lang/reflect/Field#setAccessible(Z)V".into(),
            counted: true,
        }
        .record(&mut state);
        assert!(state.backend.beacon_effects_unseen);
    }
}
