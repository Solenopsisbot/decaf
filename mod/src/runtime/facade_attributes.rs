//! A server player's two interaction ranges on the listener façade:
//! `getAttributeValue` and `getAttributeBaseValue` of `Attributes.BLOCK_INTERACTION_RANGE` and
//! `Attributes.ENTITY_INTERACTION_RANGE`.
//!
//! Carry On's `UseBlockCallback` and `UseEntityCallback` divide the first by the second before
//! anything else (`PickupHandler.isBlockInDistance`, `isEntityInDistance`).
//!
//! **What 26.3 does** (javap -c -p of the 26.3 game jar):
//!
//! - `LivingEntity` alone declares both methods. Each is `getAttributes()` (a read of the
//!   `private final` field `attributes`) and `AttributeMap.getValue(holder)` or `getBaseValue(holder)`.
//! - `AttributeMap` asks its own `AttributeInstance`, or its `AttributeSupplier` when it has none.
//!   The value is the base with every modifier, through `RangedAttribute.sanitizeValue`. The base
//!   is the stored number, without modifiers or bounds.
//! - Both ranges are `RangedAttribute`s with the bounds 0 and 64.
//!
//! **What the façade does:**
//!
//! - **The facts** are the two numbers of each range the game reads from the player's own
//!   attribute map for this firing (`mod/src/server_facts.rs`, from Sunrise's
//!   `LivingRef::attribute_value` and `attribute_base`). There is no default: a number the game
//!   does not give refuses. No attribute write is answered while a listener runs; an exact writer
//!   added later must refresh the facts.
//! - **Mixins.** Decaf weaves none into a game class, so each one that real Fabric would run in
//!   these reads must be known to leave the answer alone. Every method and field above is asked
//!   about ([`StdHost::game_method_untouched`]). One Mixin is known by its content:
//!   Better Combat 3.2.2's `LivingEntityMixin` injects at `getAttributeValue`'s head, but it
//!   changes the answer only for a player whose level `isClientSide()`. It otherwise calls only
//!   `getComboCount()`, a field read in its `PlayerEntityMixin`. The receiver here is a
//!   `ServerPlayer`, so it returns without touching the value. Both class files are pinned by the
//!   SHA-256 of what the launch gives real Mixin; other content under those names refuses.
//! - **Bounds.** AttributeFix has setters for `RangedAttribute`'s bounds. Calling one from a mod is
//!   refused at that call, so the game's bounds stay. A Mixin that opens them still leaves it
//!   unknown whether a value on a bound was cut there, so such a value refuses then. The base is
//!   not cut.
//! - **Refusals (counted):** outside a firing; a stopped server's player; an earlier life's object;
//!   any player but the firing's; any other attribute, a mod's holder or `null`; and a Mixin that
//!   may change the answer.

use crate::runtime::events::{EventContext, EventFacade, FacadeRange};
use crate::runtime::{MethodRef, StdHost, Value};

const LIVING: &str = "net/minecraft/world/entity/LivingEntity";
/// `ServerPlayer` and its superclasses down to the class that declares the methods.
const RECEIVERS: [&str; 4] = [
    "net/minecraft/server/level/ServerPlayer",
    "net/minecraft/world/entity/player/Player",
    "net/minecraft/world/entity/Avatar",
    LIVING,
];
const MAP: &str = "net/minecraft/world/entity/ai/attributes/AttributeMap";
const SUPPLIER: &str = "net/minecraft/world/entity/ai/attributes/AttributeSupplier";
const INSTANCE: &str = "net/minecraft/world/entity/ai/attributes/AttributeInstance";
const RANGED: &str = "net/minecraft/world/entity/ai/attributes/RangedAttribute";
const VALUE: &str = "getAttributeValue";
const BASE: &str = "getAttributeBaseValue";
const READ: &str = "(Lnet/minecraft/core/Holder;)D";
const GET_MAP: &str = "()Lnet/minecraft/world/entity/ai/attributes/AttributeMap;";
/// Both ranges' upper bound in `Attributes.<clinit>`; the lower one is 0.
const MAX_RANGE: f64 = 64.0;

/// Better Combat 3.2.2's two classes the pass-through rests on (module docs).
const BETTER_COMBAT: &str = "net/bettercombat/mixin/player/LivingEntityMixin";
pub(crate) const BETTER_COMBAT_FILES: [(&str, [u8; 32]); 2] = [
    (
        BETTER_COMBAT,
        [
            0x3d, 0x1c, 0x95, 0xd6, 0xe9, 0xe0, 0xe9, 0xf6, 0x41, 0x23, 0x74, 0x9b, 0x24, 0x40,
            0xb2, 0x0e, 0xed, 0x10, 0x33, 0x5c, 0x67, 0x2f, 0x2a, 0xef, 0x65, 0x4a, 0x90, 0x5c,
            0xd6, 0x96, 0x8e, 0x3f,
        ],
    ),
    (
        "net/bettercombat/mixin/player/PlayerEntityMixin",
        [
            0xa8, 0x32, 0x05, 0xf5, 0x58, 0xe6, 0x8e, 0x85, 0x3e, 0xd6, 0xe6, 0x22, 0x2c, 0xe9,
            0xba, 0xe7, 0xa1, 0x90, 0x6d, 0x4f, 0x75, 0x82, 0x13, 0xb9, 0x8d, 0xc7, 0xf5, 0x0a,
            0x7a, 0xdb, 0xee, 0x0a,
        ],
    ),
];

/// Whether `r` is one of the two reads, through any class a server player's handle can name.
pub(crate) fn is_read(r: &MethodRef) -> bool {
    r.descriptor == READ
        && matches!(r.name.as_str(), VALUE | BASE)
        && RECEIVERS.contains(&r.owner.as_str())
}

/// The firing's fact for `attribute` of the player object `key`: `Some` only for the current life
/// of the player this firing is about.
fn fact(
    facade: &EventFacade,
    context: &EventContext,
    key: &str,
    uuid: u128,
    attribute: &str,
) -> Option<FacadeRange> {
    let player = facade.players.iter().find(|player| player.uuid == uuid)?;
    let current = crate::runtime::game_object::listed_player(player);
    if context.player != Some(uuid)
        || player.session == 0
        || crate::runtime::game_object::handle_key(&current) != Some(key)
    {
        return None;
    }
    match attribute {
        "minecraft:block_interaction_range" => context.block_range,
        "minecraft:entity_interaction_range" => context.entity_range,
        _ => None,
    }
}

impl StdHost {
    /// The answer to a read [`is_read`] accepts on the player object `receiver`, or `None` when
    /// the call must refuse (module docs).
    pub(crate) fn player_range(
        &self,
        receiver: &Value,
        uuid: u128,
        r: &MethodRef,
        args: &[Value],
    ) -> Option<Value> {
        let [holder] = args else {
            return None;
        };
        if !is_read(r) || self.unavailable_server_read(receiver, r) {
            return None;
        }
        let key = crate::runtime::game_object::handle_key(receiver)?;
        let attribute = crate::runtime::vanilla_holders::attribute_id(holder)?;
        let firing = self.game_event.as_deref()?;
        let range = fact(&firing.facade, &firing.context, key, uuid, attribute)?;
        let base = r.name == BASE;
        let answer = if base { range.base } else { range.value };
        let inside = answer > 0.0 && answer < MAX_RANGE;
        (answer.is_finite()
            && self.range_read_kept(&r.name)
            && (base || inside || self.range_bounds_kept()))
        .then_some(Value::Float(answer))
    }

    /// Whether no Mixin of the launch may change what `name` ([`VALUE`] or [`BASE`]) answers for a
    /// server player.
    fn range_read_kept(&self, name: &str) -> bool {
        let none = |_: &str| false;
        let better_combat = |mixin: &str| self.better_combat_known(mixin);
        let inner = if name == BASE {
            "getBaseValue"
        } else {
            "getValue"
        };
        RECEIVERS.iter().all(|owner| {
            let hook = *owner == LIVING && name == VALUE;
            let known: &dyn Fn(&str) -> bool = if hook { &better_combat } else { &none };
            self.game_method_untouched(owner, name, READ, known)
                && self.game_method_untouched(owner, "getAttributes", GET_MAP, &none)
        }) && [
            (MAP, inner, READ),
            (SUPPLIER, inner, READ),
            (
                SUPPLIER,
                "getAttributeInstance",
                "(Lnet/minecraft/core/Holder;)Lnet/minecraft/world/entity/ai/attributes/AttributeInstance;",
            ),
            (INSTANCE, inner, "()D"),
            // The value starts from the base; `calculateValue` reads the modifiers.
            (INSTANCE, "getBaseValue", "()D"),
            (INSTANCE, "calculateValue", "()D"),
            (
                INSTANCE,
                "getModifiersOrEmpty",
                "(Lnet/minecraft/world/entity/ai/attributes/AttributeModifier$Operation;)Ljava/util/Collection;",
            ),
            (RANGED, "sanitizeValue", "(D)D"),
        ]
        .iter()
        .all(|(owner, method, descriptor)| {
            self.game_method_untouched(owner, method, descriptor, &none)
        }) && [
            (LIVING, "attributes", "Lnet/minecraft/world/entity/ai/attributes/AttributeMap;"),
            (MAP, "attributes", "Ljava/util/Map;"),
            (MAP, "supplier", "Lnet/minecraft/world/entity/ai/attributes/AttributeSupplier;"),
        ]
        .iter()
        .all(|(owner, field, descriptor)| self.game_field_untouched(owner, field, descriptor))
    }

    /// Whether `mixin` is Better Combat 3.2.2's `LivingEntityMixin`, by the content the launch
    /// gives real Mixin.
    pub(crate) fn better_combat_known(&self, mixin: &str) -> bool {
        mixin == BETTER_COMBAT
            && BETTER_COMBAT_FILES
                .iter()
                .all(|(file, digest)| self.launch_mixin_is(file, digest))
    }

    /// Whether no Mixin of the launch opens the bounds of a `RangedAttribute`.
    fn range_bounds_kept(&self) -> bool {
        ["minValue", "maxValue"]
            .iter()
            .all(|field| self.game_field_untouched(RANGED, field, "D"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::events::{EventFiring, FacadePlayer, GameEvent};
    use crate::runtime::hotspot_api::blocks::selected::{LaunchClasses, MixinInterfaces};
    use crate::runtime::mixin_handlers::testing::javac;
    use crate::runtime::{ClassFile, GameMixins, Host, HostKind, HostRef, NativeError, Selection};
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::Arc;

    const ALEX: u128 = 0x0123_4567_89ab_cdef_0011_2233_4455_6677;
    const ATTRIBUTES: &str = "net/minecraft/world/entity/ai/attributes/Attributes";
    const SERVER_PLAYER: &str = RECEIVERS[0];
    const PLAYER: &str = RECEIVERS[1];

    fn method(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    fn holder(host: &mut StdHost, field: &str) -> Value {
        host.get_static(&method(ATTRIBUTES, field, "Lnet/minecraft/core/Holder;"))
            .unwrap()
    }

    fn player(life: &str) -> Value {
        Value::Host(HostRef::new(
            HostKind::GameEntity,
            format!("game/player/{ALEX:032x}/{life}/7"),
        ))
    }

    fn range(value: f64, base: f64) -> Option<FacadeRange> {
        Some(FacadeRange { value, base })
    }

    /// A click by Alex (session 2, life 1) with these ranges.
    fn click(host: &mut StdHost, block: Option<FacadeRange>, entity: Option<FacadeRange>) {
        let facade = EventFacade {
            players: vec![FacadePlayer {
                uuid: ALEX,
                name: "Alex".into(),
                level: Some("minecraft:overworld".into()),
                entity_id: Some(7),
                session: 2,
                life: 1,
            }],
            ..EventFacade::default()
        };
        let context = EventContext {
            player: Some(ALEX),
            block_range: block,
            entity_range: entity,
            ..EventContext::default()
        };
        host.set_game_event_firing(Some(EventFiring::new(
            GameEvent::UseBlock,
            facade.into(),
            context,
        )));
    }

    /// The call as a mod makes it, through the host's instance surface.
    fn ask(host: &mut StdHost, life: &str, name: &str, attribute: &Value) -> Option<f64> {
        let r = method(SERVER_PLAYER, name, READ);
        match host.invoke_instance(&r, &player(life), std::slice::from_ref(attribute)) {
            Ok(Value::Float(answer)) => Some(answer),
            Err(NativeError::UnknownHostCall(refused)) => {
                assert_eq!(refused, r);
                None
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn each_range_answers_the_games_own_value_and_base() {
        let mut host = StdHost::new();
        let block = holder(&mut host, "BLOCK_INTERACTION_RANGE");
        let entity = holder(&mut host, "ENTITY_INTERACTION_RANGE");
        assert_eq!(
            ask(&mut host, "2.1", VALUE, &block),
            None,
            "outside a firing"
        );
        // Four different numbers, none of them a vanilla default.
        click(&mut host, range(7.25, 5.5), range(3.75, 2.5));
        assert_eq!(ask(&mut host, "2.1", VALUE, &block), Some(7.25));
        assert_eq!(ask(&mut host, "2.1", BASE, &block), Some(5.5));
        assert_eq!(ask(&mut host, "2.1", VALUE, &entity), Some(3.75));
        assert_eq!(ask(&mut host, "2.1", BASE, &entity), Some(2.5));
        // Through every class that can name the method, and no other.
        for owner in RECEIVERS {
            let r = method(owner, VALUE, READ);
            let args = std::slice::from_ref(&block);
            assert_eq!(
                host.player_range(&player("2.1"), ALEX, &r, args),
                Some(Value::Float(7.25)),
                "{owner}"
            );
        }
        assert!(!is_read(&method(
            "net/minecraft/world/entity/Entity",
            VALUE,
            READ
        )));
        assert!(!is_read(&method(LIVING, VALUE, "()D")));
        // The next firing's numbers replace these.
        click(&mut host, range(4.5, 4.5), None);
        assert_eq!(ask(&mut host, "2.1", VALUE, &block), Some(4.5));
        assert_eq!(ask(&mut host, "2.1", VALUE, &entity), None);
    }

    #[test]
    fn what_the_game_did_not_say_refuses() {
        let mut host = StdHost::new();
        let block = holder(&mut host, "BLOCK_INTERACTION_RANGE");
        let armor = holder(&mut host, "ARMOR");
        click(&mut host, range(4.5, 4.5), range(3.0, 3.0));
        // An attribute no fact is read for, `null`, and the attribute itself in place of its holder.
        assert_eq!(ask(&mut host, "2.1", VALUE, &armor), None);
        assert_eq!(ask(&mut host, "2.1", VALUE, &Value::Ref(None)), None);
        let bare = crate::runtime::game_object::client_value(
            "client/attribute/minecraft:block_interaction_range".into(),
        );
        assert_eq!(ask(&mut host, "2.1", VALUE, &bare), None);
        // The object from before a respawn, another login's, and a life not lived yet.
        for life in ["2.0", "1.1", "2.2"] {
            assert_eq!(ask(&mut host, life, VALUE, &block), None, "{life}");
        }
        // Another player than the firing's.
        let r = method(SERVER_PLAYER, VALUE, READ);
        let args = std::slice::from_ref(&block);
        assert_eq!(host.player_range(&player("2.1"), 7, &r, args), None);
        // Not a number.
        click(&mut host, range(f64::NAN, f64::INFINITY), None);
        assert_eq!(ask(&mut host, "2.1", VALUE, &block), None);
        assert_eq!(ask(&mut host, "2.1", BASE, &block), None);
        // A server that failed to start has no player, whatever a firing says.
        host.begin_failed_server_stopped();
        click(&mut host, range(4.5, 4.5), None);
        assert_eq!(host.player_range(&player("2.1"), ALEX, &r, args), None);
        // Failed attempts hit server_view_call before the event handler. The
        // lenient host returns its counted placeholder. Strict mode refuses.
        let before = host.unknown_host_call_count();
        assert_eq!(ask(&mut host, "2.1", VALUE, &block), Some(0.0));
        assert_eq!(host.unknown_host_call_count(), before + 1);
        host.set_strict_unknown_host_calls(true);
        assert_eq!(ask(&mut host, "2.1", VALUE, &block), None);
        assert_eq!(host.unknown_host_call_count(), before + 2);
    }

    /// `classes` selected on their targets, with `digests` as the launch's class files.
    fn selection(
        classes: &BTreeMap<String, ClassFile>,
        rows: &[(&str, &str)],
        digests: &[(&str, [u8; 32])],
    ) -> Selection {
        let rows: BTreeMap<String, BTreeSet<String>> = rows
            .iter()
            .map(|(mixin, target)| ((*mixin).to_owned(), [(*target).to_owned()].into()))
            .collect();
        let mut selection =
            Selection::build(&rows, vec![], &|name| classes.get(name)).with_empty_field_stores();
        let mut launch = LaunchClasses::default();
        for (name, digest) in digests {
            let edges = MixinInterfaces {
                is_interface: false,
                accessor: false,
                declared: vec![],
                soft: vec![],
            };
            launch.mixins.insert((*name).to_owned(), (*digest, edges));
        }
        selection.launch_classes = Some(launch);
        selection
    }

    fn install(host: &mut StdHost, selection: Selection) {
        host.install_game_mixins(GameMixins::Selected(selection.into()));
    }

    fn compile(name: &str, sources: &[(&str, &str)]) -> Option<BTreeMap<String, ClassFile>> {
        Some(
            javac(name, sources)?
                .into_iter()
                .map(|(name, bytes)| (name, ClassFile::parse(&bytes).unwrap()))
                .collect(),
        )
    }

    #[test]
    fn a_mixin_in_the_read_refuses_and_one_elsewhere_does_not() {
        const HEAD: &str = "package demo; import org.spongepowered.asm.mixin.*; \
             import org.spongepowered.asm.mixin.gen.*; import org.spongepowered.asm.mixin.injection.*; \
             import org.spongepowered.asm.mixin.injection.callback.*; ";
        let source = |target: &str, body: &str| {
            format!(
                "{HEAD}@Mixin(targets = \"{}\") {body}",
                target.replace('/', ".")
            )
        };
        let inject = |class: &str, method: &str| {
            format!(
                "public class {class} {{ @Inject(method = \"{method}\", at = @At(\"HEAD\")) \
                 private void h(CallbackInfo ci) {{}} }}"
            )
        };
        let files = [
            ("Value", source(LIVING, &inject("Value", VALUE))),
            ("Base", source(LIVING, &inject("Base", BASE))),
            ("Tick", source(LIVING, &inject("Tick", "baseTick"))),
            // A super-Mixin and its child, as Fabric's and Do a Barrel Roll's are.
            (
                "Child",
                source(PLAYER, "public class Child extends Tick {}"),
            ),
            (
                "BadChild",
                source(PLAYER, "public class BadChild extends Value {}"),
            ),
            (
                "Merged",
                source(
                    PLAYER,
                    "public class Merged { public double getAttributeValue(net.minecraft.core.Holder h) { return 1; } }",
                ),
            ),
            ("Sum", source(INSTANCE, &inject("Sum", "calculateValue"))),
            (
                "Bounds",
                source(
                    RANGED,
                    "public interface Bounds { @Mutable @Accessor(\"maxValue\") void demo$max(double max); }",
                ),
            ),
            (
                "Swap",
                source(
                    LIVING,
                    "public interface Swap { @Mutable @Accessor(\"attributes\") void demo$map(net.minecraft.world.entity.ai.attributes.AttributeMap map); }",
                ),
            ),
        ];
        let paths: Vec<String> = files
            .iter()
            .map(|(n, _)| format!("demo/{n}.java"))
            .collect();
        let mut sources: Vec<(&str, &str)> = paths
            .iter()
            .zip(&files)
            .map(|(path, (_, body))| (path.as_str(), body.as_str()))
            .collect();
        sources.push((
            "net/minecraft/core/Holder.java",
            "package net.minecraft.core; public interface Holder {}",
        ));
        sources.push((
            "net/minecraft/world/entity/ai/attributes/AttributeMap.java",
            "package net.minecraft.world.entity.ai.attributes; public class AttributeMap {}",
        ));
        let Some(classes) = compile("player-ranges", &sources) else {
            return;
        };
        let mut host = StdHost::new();
        let block = holder(&mut host, "BLOCK_INTERACTION_RANGE");
        click(&mut host, range(7.0, 5.0), None);
        let answers = |host: &mut StdHost| {
            (
                ask(host, "2.1", VALUE, &block),
                ask(host, "2.1", BASE, &block),
            )
        };
        let both = (Some(7.0), Some(5.0));
        host.install_game_mixins(GameMixins::Pending);
        assert_eq!(answers(&mut host), (None, None));
        for (rows, expected) in [
            (vec![], both),
            (vec![("demo/Tick", LIVING)], both),
            (vec![("demo/Value", LIVING)], (None, Some(5.0))),
            (vec![("demo/Base", LIVING)], (Some(7.0), None)),
            (vec![("demo/Merged", PLAYER)], (None, Some(5.0))),
            (vec![("demo/Sum", INSTANCE)], (None, None)),
            (vec![("demo/Swap", LIVING)], (None, None)),
            // An open bound matters only to a value on it, below.
            (vec![("demo/Bounds", RANGED)], both),
            // The child is read together with the selected Mixin it extends.
            (vec![("demo/Child", PLAYER), ("demo/Tick", LIVING)], both),
            (vec![("demo/Child", PLAYER)], (None, None)),
            (
                vec![("demo/BadChild", PLAYER), ("demo/Value", LIVING)],
                (None, Some(5.0)),
            ),
            // A Mixin that cannot be read.
            (vec![("demo/Unread", LIVING)], (None, None)),
            (vec![("demo/Unread", MAP)], (None, None)),
            (
                vec![("demo/Unread", "net/minecraft/world/level/Level")],
                both,
            ),
        ] {
            install(&mut host, selection(&classes, &rows, &[]));
            assert_eq!(answers(&mut host), expected, "{rows:?}");
        }
        // On a bound: the game's own, and one a Mixin opens.
        click(&mut host, range(64.0, 80.0), None);
        install(&mut host, selection(&classes, &[], &[]));
        assert_eq!(answers(&mut host), (Some(64.0), Some(80.0)));
        install(
            &mut host,
            selection(&classes, &[("demo/Bounds", RANGED)], &[]),
        );
        assert_eq!(answers(&mut host), (None, Some(80.0)));

        // The super-Mixin link survives the launch cache, and a plugin's edit drops it, on the
        // child or on the Mixin it extends.
        click(&mut host, range(7.0, 5.0), None);
        let chain = [("demo/Child", PLAYER), ("demo/Tick", LIVING)];
        let saved = selection(&classes, &chain, &[]).to_bytes();
        let read = || Selection::from_bytes(&saved).unwrap();
        assert_eq!(
            read().on(PLAYER)[0].super_mixin.as_deref(),
            Some("demo/Tick")
        );
        install(&mut host, read());
        assert_eq!(answers(&mut host), both);
        for (edited, _) in chain {
            let mut selection = read();
            selection.replace_mixins(|_, m| {
                (m.summary.mixin == edited).then(|| Arc::new(m.opaque("a plugin edit".into())))
            });
            install(&mut host, selection);
            assert_eq!(answers(&mut host), (None, None), "{edited}");
        }
        // A selection that lacks a row the launch applied, or a target it did not cover.
        let mut partial = read();
        partial.mark_incomplete(&[MAP.to_owned()].into());
        install(&mut host, partial);
        assert_eq!(answers(&mut host), (None, None));
    }

    /// Only the two pinned files pass: the hook alone, or either name with other content, refuses.
    #[test]
    fn better_combats_client_hook_is_known_by_its_files() {
        let hook = "package net.bettercombat.mixin.player; import org.spongepowered.asm.mixin.*; \
             import org.spongepowered.asm.mixin.injection.*; \
             import org.spongepowered.asm.mixin.injection.callback.*; \
             @Mixin(targets = \"net.minecraft.world.entity.LivingEntity\") public class LivingEntityMixin { \
             @Inject(method = \"getAttributeValue\", at = @At(\"HEAD\"), cancellable = true) \
             public void getAttributeValue_Inject(CallbackInfo ci) {} }";
        let path = format!("{BETTER_COMBAT}.java");
        let Some(classes) = compile("better-combat-range", &[(path.as_str(), hook)]) else {
            return;
        };
        let mut host = StdHost::new();
        let block = holder(&mut host, "BLOCK_INTERACTION_RANGE");
        click(&mut host, range(7.0, 5.0), None);
        let [living, player] = BETTER_COMBAT_FILES;
        for (digests, expected) in [
            (vec![], None),
            (vec![living], None),
            (vec![living, (player.0, [0; 32])], None),
            (vec![(living.0, [0; 32]), player], None),
            (vec![living, player], Some(7.0)),
        ] {
            let rows = [(BETTER_COMBAT, LIVING)];
            install(&mut host, selection(&classes, &rows, &digests));
            assert_eq!(
                ask(&mut host, "2.1", VALUE, &block),
                expected,
                "{digests:?}"
            );
            assert_eq!(ask(&mut host, "2.1", BASE, &block), Some(5.0));
        }
        let hex = |digest: [u8; 32]| digest.map(|b| format!("{b:02x}")).concat();
        assert_eq!(
            hex(living.1),
            "3d1c95d6e9e0e9f64123749b2440b20eed10335c672f2aef654a905cd6968e3f"
        );
        assert_eq!(
            hex(player.1),
            "a83205f558e68e853ed6e6222ce9bae7a1906d4f758213b98dc7f50a7adbee0a"
        );
    }
}
