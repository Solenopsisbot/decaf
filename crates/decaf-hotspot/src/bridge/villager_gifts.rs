//! `GiveGiftToHero.GIFTS`, for a mod that gives its own villager profession a hero's gift
//! (Friends & Foes' `registerGifts`).
//!
//! From javap of 26.3, `GiveGiftToHero.<clinit>` puts 13 pairs of `VillagerProfession` and
//! `BuiltInLootTables` keys in an `ImmutableMap`, and no other method of the class stores the
//! field. At the end of `<clinit>` Fabric API's `GiveGiftToHeroMixin` stores `new HashMap<>(GIFTS)`.
//! So the field holds one mutable `HashMap` of 13 rows, the same object on every read, until
//! something writes it. Both owners make each key with `ResourceKey.create` of a registry key and
//! `Identifier.withDefaultNamespace`, which interns, so the same calls here answer the same keys.
//! `ResourceKey` has no `hashCode` or `equals`.
//!
//! The field is private. The mod reads and stores it through its accessor, whose calls come here
//! from `Bridge` (`fabric/GiftAccessor.java`). The map is made on the first read, and is one object
//! until a mod stores another. After that the field holds the mod's own object.
//!
//! The game sees none of a mod's changes. Each kept write counts, and so does each read, for what
//! it hands out can change unseen.
//!
//! A call that may have changed the field or its map without passing here ends every answer
//! ([`changes`], [`refusal_hides`]). It is never made good again in the session.

use super::valid_blocks::{REFLECTION, refused_site};
use super::*;

const OWNER: &str = "net/minecraft/world/entity/ai/behavior/GiveGiftToHero";
const FIELD: &str = "GIFTS";
const MAP: &str = "java/util/Map";
const REGISTRIES: &str = "net/minecraft/core/registries/Registries";
const IDENTIFIER: &str = "net/minecraft/resources/Identifier";
const RESOURCE_KEY: &str = "net/minecraft/resources/ResourceKey";
const KEY_DESC: &str = "Lnet/minecraft/resources/ResourceKey;";
/// The classes whose static fields hold the keys of the vanilla rows.
const KEY_OWNERS: [&str; 2] = [
    "net/minecraft/world/entity/npc/villager/VillagerProfession",
    "net/minecraft/world/level/storage/loot/BuiltInLootTables",
];
/// The one Mixin whose accessors of the field reach this module.
const ACCESSOR: &str = "com/faboslav/friendsandfoes/common/mixin/GiveGiftToHeroAccessor";
/// Fabric API's `registerGiftLootTable` puts in the map its own accessor hands out.
const FABRIC_API: &str = "net/fabricmc/fabric/api/registry/VillagerInteractionRegistries";
const FABRIC_ACCESSOR: &str = "net/fabricmc/fabric/mixin/content/registry/GiveGiftToHeroAccessor";
/// `<clinit>`'s rows in order. The profession `minecraft:<name>` has the loot table
/// `minecraft:gameplay/hero_of_the_village/<name>_gift`.
const PROFESSIONS: [&str; 13] = [
    "armorer",
    "butcher",
    "cartographer",
    "cleric",
    "farmer",
    "fisherman",
    "fletcher",
    "leatherworker",
    "librarian",
    "mason",
    "shepherd",
    "toolsmith",
    "weaponsmith",
];

fn gift_table(profession: &str) -> String {
    format!("gameplay/hero_of_the_village/{profession}_gift")
}

/// Whether a call of `member`, however it is answered, may change the map unseen or let a mod do so.
/// The accessor's calls name neither: [`read`] and [`keep`] decide them.
pub(super) fn changes(member: &MethodRef) -> bool {
    match member.owner.as_str() {
        OWNER => member.name == FIELD,
        FABRIC_API => member.name == "registerGiftLootTable",
        FABRIC_ACCESSOR => true,
        owner => REFLECTION.iter().any(|package| owner.starts_with(package)),
    }
}

/// Whether a refused operation, by its text, may be one that changes the map in the game.
pub(super) fn refusal_hides(text: &str) -> bool {
    let site = refused_site(text);
    site.contains("GiveGiftToHero")
        || site.contains("registerGiftLootTable")
        || REFLECTION.iter().any(|package| site.contains(package))
}

/// `Bridge.readVillagerGifts()`: the map, or null when the read is to be counted.
pub(super) extern "system" fn read<'l>(mut env: JNIEnv<'l>, _class: JClass<'l>) -> jobject {
    worker_boundary(&mut env, std::ptr::null_mut(), |env| {
        match gifts(env) {
            Ok(Some(map)) => map.into_raw(),
            // The placeholder refuses the change the game would have made. A Java exception stays
            // pending.
            Ok(None) | Err(_) => {
                unseen();
                std::ptr::null_mut()
            }
        }
    })
}

/// `Bridge.keepVillagerGifts(map)`: whether the write was kept. A false one is refused.
pub(super) extern "system" fn keep<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    map: JObject<'l>,
) -> jboolean {
    worker_boundary(&mut env, 0, |env| {
        match retrying(env, |state, env| state.villager_gifts_put(env, &map)) {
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
        state.backend.villager_gifts_unseen = true;
        Ok(())
    });
}

fn gifts<'l>(env: &mut JNIEnv<'l>) -> Result<Option<JObject<'l>>, Fail> {
    enum Read<'l> {
        Held(JObject<'l>),
        First,
        Counted,
    }
    let read = retrying(env, |state, env| {
        const GIFTS: (&str, &str, &str) = (OWNER, FIELD, "Ljava/util/Map;");
        if !state.villager_gifts_known(env) || !state.backend.answers_for(&[GIFTS]) {
            return Ok(Read::Counted);
        }
        let Some(held) = state.villager_gifts.clone() else {
            return Ok(Read::First);
        };
        let map = env.new_local_ref(held.as_obj())?;
        state.note_gifts("<gifts exposed>")?;
        Ok(Read::Held(map))
    })?;
    match read {
        Read::Held(map) => Ok(Some(map)),
        Read::First => vanilla(env),
        Read::Counted => Ok(None),
    }
}

/// What `<clinit>` and Fabric's hook leave in the field. The state is released: the key factories
/// come back through the bridge.
fn vanilla<'l>(env: &mut JNIEnv<'l>) -> Result<Option<JObject<'l>>, Fail> {
    let counted = item_values::counted_total(env)?;
    let mut registry = |field: &str| -> Result<JObject<'l>, Fail> {
        Ok(env
            .call_static_method(
                REGISTRIES,
                format!("$decaf$get${field}"),
                format!("(){KEY_DESC}"),
                &[],
            )?
            .l()?)
    };
    let professions = registry("VILLAGER_PROFESSION")?;
    let tables = registry("LOOT_TABLE")?;
    // The hook copies an `ImmutableMap`, which iterates in the order of the puts.
    let rows = env.new_object("java/util/LinkedHashMap", "()V", &[])?;
    for name in PROFESSIONS {
        let Some(profession) = key(env, &professions, "minecraft:villager_profession", name)?
        else {
            return Ok(None);
        };
        let Some(table) = key(env, &tables, "minecraft:loot_table", &gift_table(name))? else {
            return Ok(None);
        };
        let previous = env
            .call_method(
                &rows,
                "put",
                "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
                &[JValue::Object(&profession), JValue::Object(&table)],
            )?
            .l()?;
        if !previous.is_null() {
            return Ok(None);
        }
        env.delete_local_ref(profession)?;
        env.delete_local_ref(table)?;
    }
    let map = env.new_object(
        "java/util/HashMap",
        "(Ljava/util/Map;)V",
        &[JValue::Object(&rows)],
    )?;
    if item_values::counted_total(env)? != counted {
        return Ok(None);
    }
    let kept = retrying(env, |state, env| {
        // The calls above ran with the state released.
        if state.backend.villager_gifts_unseen || state.villager_gifts.is_some() {
            return Ok(false);
        }
        let held = env.new_global_ref(&map)?;
        state.note_gifts("<gifts exposed>")?;
        state.villager_gifts = Some(held);
        Ok(true)
    })?;
    Ok(kept.then_some(map))
}

/// `ResourceKey.create(registry, Identifier.withDefaultNamespace(path))`, or `None` when the answer
/// is not surely that key.
fn key<'l>(
    env: &mut JNIEnv<'l>,
    registry: &JObject,
    registry_id: &str,
    path: &str,
) -> Result<Option<JObject<'l>>, Fail> {
    if registry.is_null() {
        return Ok(None);
    }
    let text = env.new_string(path)?;
    let id = env
        .call_static_method(
            IDENTIFIER,
            "withDefaultNamespace",
            "(Ljava/lang/String;)Lnet/minecraft/resources/Identifier;",
            &[JValue::Object(&text)],
        )?
        .l()?;
    let key = env
        .call_static_method(
            RESOURCE_KEY,
            "create",
            hotspot_api::RESOURCE_KEY_CREATE,
            &[JValue::Object(registry), JValue::Object(&id)],
        )?
        .l()?;
    env.delete_local_ref(text)?;
    env.delete_local_ref(id)?;
    let location = format!("minecraft:{path}");
    let known = retrying(env, |state, env| {
        if key.is_null() || !state.is_instance_of(env, &key, RESOURCE_KEY)? {
            return Ok(false);
        }
        let value = state.decode_value(env, &key, KEY_DESC)?;
        Ok(hotspot_api::names_resource_key(
            &value,
            registry_id,
            &location,
        ))
    })?;
    Ok(known.then_some(key))
}

impl State {
    /// A write through the accessor. The field then holds the mod's own object, and every later
    /// read is that object. A null or a value of another type is not kept.
    fn villager_gifts_put(&mut self, env: &mut JNIEnv, map: &JObject) -> Result<bool, Fail> {
        if map.is_null() || !env.is_instance_of(map, MAP)? || !self.villager_gifts_known(env) {
            self.backend.villager_gifts_unseen = true;
            return Ok(false);
        }
        let held = env.new_global_ref(map)?;
        self.note_gifts("<gifts not delivered>")?;
        self.villager_gifts = Some(held);
        Ok(true)
    }

    /// Whether the field surely holds what the module docs say, or what a mod stored through
    /// [`Self::villager_gifts_put`].
    fn villager_gifts_known(&mut self, env: &mut JNIEnv) -> bool {
        if self.backend.villager_gifts_unseen
            || self.backend.host_only
            || !self.before_freeze
            || off_dispatch_origin().is_some()
            || !self.pinned_fabric_surface()
            // This also says that Fabric's hook, if selected, is surely applied.
            || !block_entities::owner_known(env, OWNER)
            || !KEY_OWNERS
                .iter()
                .all(|owner| block_entities::owner_known(env, owner))
            || !block_entities::entrypoints_say(env, "giftAccessorRouted", ACCESSOR)
        {
            return false;
        }
        let host = self.backend.host();
        host.game_villager_gifts_kept() && host.resource_keys_interned()
    }

    /// Nothing carries a mod's changes to the game.
    fn note_gifts(&mut self, what: &str) -> Result<(), Fail> {
        self.backend.host_calls += 1;
        self.backend
            .model_context()
            .record_unknown_host_call(&MethodRef {
                owner: "decaf/GiveGiftToHero".into(),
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
    fn a_member_that_may_change_the_map_is_known() {
        const REGISTER: &str =
            "(Lnet/minecraft/resources/ResourceKey;Lnet/minecraft/resources/ResourceKey;)V";
        for (owner, name, descriptor, expected) in [
            (OWNER, "GIFTS", ":Ljava/util/Map;", true),
            (OWNER, "GIFTS", "Ljava/util/Map;", true),
            (OWNER, "<init>", "(I)V", false),
            ("fx/Other", "GIFTS", ":Ljava/util/Map;", false),
            (FABRIC_API, "registerGiftLootTable", REGISTER, true),
            // Kiwi and others register compost, which the map does not hold.
            (
                FABRIC_API,
                "registerCompostable",
                "(Lnet/minecraft/world/level/ItemLike;)V",
                false,
            ),
            (
                FABRIC_ACCESSOR,
                "fabric_getGifts",
                "()Ljava/util/Map;",
                true,
            ),
            (
                "java/lang/reflect/Field",
                "get",
                "(Ljava/lang/Object;)Ljava/lang/Object;",
                true,
            ),
            ("decaf/GiveGiftToHero", "<gifts exposed>", "()V", false),
        ] {
            assert_eq!(
                changes(&member(owner, name, descriptor)),
                expected,
                "{owner}#{name}{descriptor}"
            );
        }
    }

    #[test]
    fn a_refusal_that_may_hide_a_change_of_the_map_is_known() {
        for (text, expected) in [
            (
                "com/faboslav/friendsandfoes/common/mixin/GiveGiftToHeroAccessor#friendsandfoes$setGifts: unknown value from counted host call a/B#c()V was used",
                true,
            ),
            ("java/lang/reflect/Field#setAccessible(Z)V", true),
            // The read that gave the placeholder has ended the answers already.
            (
                "java/util/Map#size()I: unknown value from counted host call net/minecraft/world/entity/ai/behavior/GiveGiftToHero#GIFTSLjava/util/Map; was used",
                false,
            ),
            ("java/util/Map#clear()V", false),
        ] {
            assert_eq!(refusal_hides(text), expected, "{text}");
        }
    }

    /// `<clinit>` names each table after its profession.
    #[test]
    fn the_vanilla_rows_are_thirteen_named_pairs() {
        let names: std::collections::BTreeSet<_> = PROFESSIONS.into_iter().collect();
        assert_eq!(names.len(), 13);
        // Neither has a row: `getLootTableToThrow` falls back to `UNEMPLOYED_GIFT`.
        assert!(!names.contains("nitwit") && !names.contains("none"));
        assert_eq!(
            gift_table("armorer"),
            "gameplay/hero_of_the_village/armorer_gift"
        );
    }

    /// A call that enters a route, a call counted at the mod's own site and a refusal each end the
    /// answers.
    #[test]
    fn an_unseen_change_ends_the_answers() {
        let fresh = || {
            let mut state = State::new(StdHost::new(), Facts::default());
            state.ensure_models_bound().unwrap();
            assert!(!state.backend.villager_gifts_unseen);
            state
        };
        let mut state = fresh();
        state
            .backend
            .note_poi_map_exposed(&member(FABRIC_API, "registerGiftLootTable", "()V"));
        assert!(state.backend.villager_gifts_unseen);

        let mut state = fresh();
        state.note_counted_poi_write(&member(OWNER, "GIFTS", ":Ljava/util/Map;"));
        assert!(state.backend.villager_gifts_unseen);

        let mut state = fresh();
        Refusal {
            text: "java/lang/reflect/Field#setAccessible(Z)V".into(),
            counted: true,
        }
        .record(&mut state);
        assert!(state.backend.villager_gifts_unseen);
    }
}
