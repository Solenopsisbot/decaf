//! How far a server player stands from the middle of a block, on the listener façade:
//! `Vec3.atCenterOf(Vec3i)` and `ServerPlayer.distanceToSqr(Vec3)`.
//!
//! Carry On's `PickupHandler.isBlockInDistance` asks both before it looks at the block.
//!
//! **What 26.3 does** (javap -c -p of the 26.3 game jar):
//!
//! - `Vec3.atCenterOf(p)` is `atLowerCornerWithOffset(p, 0.5, 0.5, 0.5)`: a new `Vec3` of
//!   `(double) p.getX() + 0.5` and the same for Y and Z.
//! - `Entity.distanceToSqr(Vec3)` is `dx * dx + dy * dy + dz * dz`, each difference being
//!   `getX() - v.x` and so on. `getX()`, `getY()` and `getZ()` are `final` reads of the `position`
//!   field. None of `LivingEntity`, `Avatar`, `Player` and `ServerPlayer` overrides one of them.
//!
//! **What the façade does:**
//!
//! - **The centre** is a value of its own (`game/vec3/x,y,z`), made only from a `BlockPos` whose
//!   three coordinates the host knows. Its `x`, `y` and `z` answer; any other member refuses.
//! - **The position** is the one the game read from the player's body as this firing started
//!   (`EventContext::entity_sound_facts`, from Sunrise's `EntityRef::position`). It answers only
//!   for the firing's own player, and only for the object of their current life.
//! - **No default.** A position the game did not give, or one that is no finite number, refuses.
//!   So does another player, an old life, a stopped server and a `Vec3` made any other way.
//! - **A move the game never saw.** Once the running listener has made a call that may have moved
//!   the player and got no real answer, or anything of its own was refused, neither read answers
//!   until the next listener ([`StdHost::note_unanswered_world_call`]). That also covers
//!   the interface Cicada adds to `Vec3`, whose `fromVector3d` overwrites the numbers: Decaf
//!   refuses the cast to it.
//! - **Mixins.** Decaf weaves none into a game class, so every method above is asked about
//!   ([`StdHost::game_method_untouched`]), and so are `Vec3`'s fields. Cicada's Mixin opens
//!   those; it is known by its SHA-256 ([`StdHost::vec3_writer_known`]).

use crate::runtime::client_values::{SERVER_VEC3, coord_text, vec3};
use crate::runtime::events::EventFiring;
use crate::runtime::game_object::handle_key;
use crate::runtime::{GameMixins, MethodRef, StdHost, Value};

const VEC3: &str = "net/minecraft/world/phys/Vec3";
const VEC3I: &str = "net/minecraft/core/Vec3i";
const BLOCK_POS: &str = "net/minecraft/core/BlockPos";
const ENTITY: &str = "net/minecraft/world/entity/Entity";
/// `ServerPlayer` and its superclasses down to the class that declares the method.
const RECEIVERS: [&str; 5] = [
    "net/minecraft/server/level/ServerPlayer",
    "net/minecraft/world/entity/player/Player",
    "net/minecraft/world/entity/Avatar",
    "net/minecraft/world/entity/LivingEntity",
    ENTITY,
];
const CENTER: (&str, &str) = (
    "atCenterOf",
    "(Lnet/minecraft/core/Vec3i;)Lnet/minecraft/world/phys/Vec3;",
);
const DISTANCE: (&str, &str) = ("distanceToSqr", "(Lnet/minecraft/world/phys/Vec3;)D");

/// Whether `r` is `Vec3.atCenterOf(Vec3i)`.
pub(crate) fn is_center(r: &MethodRef) -> bool {
    r.owner == VEC3 && (r.name.as_str(), r.descriptor.as_str()) == CENTER
}

/// Whether `r` is `distanceToSqr(Vec3)`, through any class a server player's handle can name.
pub(crate) fn is_distance(r: &MethodRef) -> bool {
    (r.name.as_str(), r.descriptor.as_str()) == DISTANCE && RECEIVERS.contains(&r.owner.as_str())
}

/// The numbers of a centre this module made.
fn center(value: &Value) -> Option<[f64; 3]> {
    vec3(handle_key(value)?.strip_prefix(SERVER_VEC3)?)
}

/// Whether `value` is a centre this module made.
pub(crate) fn is_made_center(value: &Value) -> bool {
    handle_key(value).is_some_and(|key| key.starts_with(SERVER_VEC3))
}

/// Where the player object `key` stands in this firing: `Some` only for the current life of the
/// player the firing is about, at a position the game gave.
fn position(firing: &EventFiring, key: &str, uuid: u128) -> Option<[f64; 3]> {
    let context = &firing.context;
    let player = firing.facade.players.iter().find(|p| p.uuid == uuid)?;
    let current = crate::runtime::game_object::listed_player(player);
    if context.player != Some(uuid) || player.session == 0 || handle_key(&current) != Some(key) {
        return None;
    }
    let facts = context.entity_sound_facts.get(key)?;
    facts
        .position
        .filter(|at| facts.is_player && at.iter().all(|axis| axis.is_finite()))
}

impl StdHost {
    /// `Vec3.atCenterOf(pos)`, or `None` when the call must stay counted (module docs).
    pub(crate) fn block_center(&self, args: &[Value]) -> Option<Value> {
        let [pos] = args else {
            return None;
        };
        let pos = crate::runtime::server_values::block_pos(handle_key(pos)?)?;
        let [x, y, z] = pos.map(|axis| coord_text(f64::from(axis) + 0.5));
        self.center_kept()
            .then(|| crate::runtime::game_object::server_value(format!("{SERVER_VEC3}{x},{y},{z}")))
    }

    /// `x`, `y` or `z` of a centre, as the field or the accessor `r` names it. `None` refuses.
    pub(crate) fn center_axis(&self, receiver: &Value, r: &MethodRef) -> Option<Value> {
        let axis = ["x", "y", "z"].iter().position(|name| *name == r.name)?;
        let coordinates = center(receiver)?;
        (r.owner == VEC3
            && matches!(r.descriptor.as_str(), "D" | "()D")
            && self.position_settled()
            && self.center_kept()
            && self.game_method_untouched(VEC3, &r.name, "()D", &|m| self.vec3_writer_known(m)))
        .then(|| Value::Float(coordinates[axis]))
    }

    /// The answer to a call [`is_distance`] accepts on the player object `receiver`, or `None`
    /// when it must refuse (module docs).
    pub(crate) fn player_distance(
        &self,
        receiver: &Value,
        uuid: u128,
        r: &MethodRef,
        args: &[Value],
    ) -> Option<Value> {
        let [to] = args else {
            return None;
        };
        if !is_distance(r) || self.unavailable_server_read(receiver, r) || !self.position_settled()
        {
            return None;
        }
        let to = center(to)?;
        let from = position(self.game_event.as_deref()?, handle_key(receiver)?, uuid)?;
        let kept = RECEIVERS
            .iter()
            .all(|owner| self.game_method_untouched(owner, DISTANCE.0, DISTANCE.1, &|_| false))
            && ["getX", "getY", "getZ"]
                .iter()
                .all(|name| self.game_method_untouched(ENTITY, name, "()D", &|_| false));
        if !kept || !self.center_kept() {
            return None;
        }
        let [dx, dy, dz] = [from[0] - to[0], from[1] - to[1], from[2] - to[2]];
        Some(Value::Float(dx * dx + dy * dy + dz * dz))
    }

    /// Whether no Mixin of the launch may change the numbers `Vec3.atCenterOf` gives or a later
    /// read of them.
    fn center_kept(&self) -> bool {
        let none = |_: &str| false;
        let writer = |mixin: &str| self.vec3_writer_known(mixin);
        // A config plugin may edit the class around a Mixin known by its file.
        if matches!(self.game_mixins(), GameMixins::Selected(_)) && !self.target_unedited(VEC3) {
            return false;
        }
        [
            CENTER,
            (
                "atLowerCornerWithOffset",
                "(Lnet/minecraft/core/Vec3i;DDD)Lnet/minecraft/world/phys/Vec3;",
            ),
            ("<init>", "(DDD)V"),
        ]
        .iter()
        .all(|(name, descriptor)| self.game_method_untouched(VEC3, name, descriptor, &writer))
            && ["x", "y", "z"]
                .iter()
                .all(|field| self.game_field_untouched_beside(VEC3, field, "D", &writer))
            && [VEC3I, BLOCK_POS].iter().all(|owner| {
                ["getX", "getY", "getZ"]
                    .iter()
                    .all(|name| self.game_method_untouched(owner, name, "()I", &none))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::events::{EventContext, EventFacade, FacadePlayer, GameEvent};
    use crate::runtime::hotspot_api::blocks::selected::{LaunchClasses, MixinInterfaces};
    use crate::runtime::level_sound::EntitySoundFacts;
    use crate::runtime::mixin_handlers::testing::javac;
    use crate::runtime::{ClassFile, Host, HostKind, HostRef, NativeError, Selection};
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::Arc;

    const ALEX: u128 = 0x0123_4567_89ab_cdef_0011_2233_4455_6677;
    const PLAYER: &str = RECEIVERS[0];
    const CICADA: &str = "nl/enjarai/cicada/mixin/Vec3dMixin";

    fn method(owner: &str, (name, descriptor): (&str, &str)) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    fn key(life: &str) -> String {
        format!("game/player/{ALEX:032x}/{life}/7")
    }

    fn player(life: &str) -> Value {
        Value::Host(HostRef::new(HostKind::GameEntity, key(life)))
    }

    fn block([x, y, z]: [i32; 3]) -> Value {
        crate::runtime::game_object::server_value(format!("block-pos/{x},{y},{z}"))
    }

    /// A click by Alex (session 2, life 1), whose body the game read at `at`.
    fn click(at: Option<[f64; 3]>) -> EventFiring {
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
        let facts = EntitySoundFacts {
            position: at,
            is_player: true,
            ..EntitySoundFacts::default()
        };
        let context = EventContext {
            player: Some(ALEX),
            entity_sound_facts: [(key("2.1"), facts)].into(),
            ..EventContext::default()
        };
        EventFiring::new(GameEvent::UseBlock, facade.into(), context)
    }

    fn host_at(at: [f64; 3]) -> StdHost {
        let mut host = StdHost::new();
        host.set_game_event_firing(Some(click(Some(at))));
        host
    }

    /// `Vec3.atCenterOf(pos)` as a mod calls it, `None` when it was only counted.
    fn center_of(host: &mut StdHost, pos: &Value) -> Option<Value> {
        let before = host.unknown_host_call_count();
        let made = host.invoke(&method(VEC3, CENTER), std::slice::from_ref(pos));
        let counted = host.unknown_host_call_count() != before;
        let made = made.unwrap();
        assert_eq!(is_made_center(&made), !counted, "{made:?}");
        (!counted).then_some(made)
    }

    /// `player.distanceToSqr(to)` as a mod calls it, `None` when refused.
    fn distance(host: &mut StdHost, life: &str, to: &Value) -> Option<f64> {
        let r = method(PLAYER, DISTANCE);
        match host.invoke_instance(&r, &player(life), std::slice::from_ref(to)) {
            Ok(Value::Float(answer)) => Some(answer),
            Err(NativeError::UnknownHostCall(refused)) => {
                assert_eq!(refused, r);
                None
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_blocks_centre_and_the_distance_to_it_are_vanillas() {
        for (at, pos, middle, squared) in [
            // Straight above, then below: Y counts.
            ([0.5, 64.0, 0.5], [0, 60, 0], [0.5, 60.5, 0.5], 12.25),
            ([0.5, -64.0, 0.5], [0, -60, 0], [0.5, -59.5, 0.5], 20.25),
            // Each axis has its own difference: 1, 2 and 3.
            ([2.5, 12.5, 23.5], [1, 10, 20], [1.5, 10.5, 20.5], 14.0),
            // The middle of a block at a negative coordinate is towards zero.
            ([-0.5, 0.5, -0.5], [-1, 0, -1], [-0.5, 0.5, -0.5], 0.0),
            (
                [-10.25, -3.0, -7.75],
                [-12, -4, -9],
                [-11.5, -3.5, -8.5],
                2.375,
            ),
            // The far corner of the world, exact in a double.
            (
                [-29_999_984.0, 0.0, 29_999_984.0],
                [-29_999_984, 0, 29_999_983],
                [-29_999_983.5, 0.5, 29_999_983.5],
                0.75,
            ),
        ] {
            let mut host = host_at(at);
            let made = center_of(&mut host, &block(pos)).unwrap();
            assert_eq!(center(&made), Some(middle), "{pos:?}");
            assert_eq!(distance(&mut host, "2.1", &made), Some(squared), "{pos:?}");
            for (axis, name) in ["x", "y", "z"].into_iter().enumerate() {
                let want = Value::Float(middle[axis]);
                let read = host.get_field(&made, &method(VEC3, (name, "D")));
                assert_eq!(read.unwrap(), want);
                let read = host.invoke_instance(&method(VEC3, (name, "()D")), &made, &[]);
                assert_eq!(read.unwrap(), want);
            }
            assert_eq!(host.unknown_host_call_count(), 0);
        }
        // Through every class that can name the method, and no other.
        let mut host = host_at([0.5, 64.0, 0.5]);
        let made = center_of(&mut host, &block([0, 60, 0])).unwrap();
        for owner in RECEIVERS {
            let r = method(owner, DISTANCE);
            let answer =
                host.player_distance(&player("2.1"), ALEX, &r, std::slice::from_ref(&made));
            assert_eq!(answer, Some(Value::Float(12.25)), "{owner}");
        }
        assert!(!is_distance(&method(VEC3, DISTANCE)));
        assert!(!is_distance(&method(PLAYER, ("distanceToSqr", "(DDD)D"))));
    }

    /// The two values are Java's equal vectors, and a member with no model refuses: a neutral
    /// zero would be a made-up number.
    #[test]
    fn a_centre_is_a_value_and_its_other_members_refuse() {
        let mut host = host_at([0.0; 3]);
        let made = center_of(&mut host, &block([-3, 5, 8])).unwrap();
        for (other, same) in [
            ("game/vec3/-2.5,5.5,8.5", true),
            ("client/vec3/-2.5,5.5,8.5", true),
            ("game/vec3/-2.5,5.5,9.5", false),
        ] {
            assert_eq!(
                crate::runtime::client_values::equals(handle_key(&made).unwrap(), Some(other), &made),
                Some(Some(same)),
                "{other}"
            );
        }
        assert_eq!(
            crate::runtime::client_values::to_string(handle_key(&made).unwrap()).as_deref(),
            Some("(-2.5, 5.5, 8.5)")
        );
        for r in [
            method(VEC3, ("length", "()D")),
            method(VEC3, ("y", "()F")),
            method(VEC3, DISTANCE),
        ] {
            let args = std::slice::from_ref(&made);
            assert!(
                matches!(
                    host.invoke_instance(&r, &made, args),
                    Err(NativeError::UnknownHostCall(_))
                ),
                "{r:?}"
            );
        }
        let read = host.get_field(&made, &method(VEC3, ("w", "D")));
        assert!(matches!(read, Err(NativeError::UnknownHostCall(_))));
    }

    #[test]
    fn what_the_game_did_not_say_refuses() {
        let mut host = StdHost::new();
        let pos = block([0, 60, 0]);
        let made = center_of(&mut host, &pos).unwrap();
        assert_eq!(distance(&mut host, "2.1", &made), None, "outside a firing");
        // No position, and one that is no place.
        for at in [
            None,
            Some([0.0, f64::NAN, 0.0]),
            Some([f64::INFINITY, 0.0, 0.0]),
        ] {
            host.set_game_event_firing(Some(click(at)));
            assert_eq!(distance(&mut host, "2.1", &made), None, "{at:?}");
        }
        // No facts for this object at all, or facts that are not a player's.
        let mut bare = click(Some([0.5, 64.0, 0.5]));
        bare.context.entity_sound_facts.clear();
        host.set_game_event_firing(Some(bare));
        assert_eq!(distance(&mut host, "2.1", &made), None);
        let mut other = click(Some([0.5, 64.0, 0.5]));
        let facts = other.context.entity_sound_facts.get_mut(&key("2.1"));
        facts.unwrap().is_player = false;
        host.set_game_event_firing(Some(other));
        assert_eq!(distance(&mut host, "2.1", &made), None);
        // Another player's click.
        let mut theirs = click(Some([0.5, 64.0, 0.5]));
        theirs.context.player = Some(7);
        host.set_game_event_firing(Some(theirs));
        assert_eq!(distance(&mut host, "2.1", &made), None);

        // Each case below has a click of its own: a refusal may end the reads of this one.
        let again = |host: &mut StdHost| {
            host.set_game_event_firing(Some(click(Some([0.5, 64.0, 0.5]))));
        };
        again(&mut host);
        assert_eq!(distance(&mut host, "2.1", &made), Some(12.25));
        // The object from before a respawn, another login's, and a life not lived yet.
        for life in ["2.0", "1.1", "2.2"] {
            again(&mut host);
            assert_eq!(distance(&mut host, life, &made), None, "{life}");
        }
        // A target that is no centre: `null`, the position itself, and another vector.
        let vector = crate::runtime::game_object::client_value("client/vec3/0.5,60.5,0.5".into());
        for to in [Value::Ref(None), pos, vector] {
            again(&mut host);
            assert_eq!(distance(&mut host, "2.1", &to), None, "{to:?}");
        }
        // A position the host does not know makes no centre.
        for pos in [
            Value::Ref(None),
            Value::Ref(Some("block-pos/0,60,0".into())),
            crate::runtime::game_object::server_value("game/unknown/block".into()),
        ] {
            assert!(host.block_center(std::slice::from_ref(&pos)).is_none());
        }
        // The next click's position replaces this one.
        host.set_game_event_firing(Some(click(Some([0.5, 61.5, 0.5]))));
        assert_eq!(distance(&mut host, "2.1", &made), Some(1.0));
        // A server that failed to start has no player, whatever a firing says.
        host.begin_failed_server_stopped();
        host.set_game_event_firing(Some(click(Some([0.5, 64.0, 0.5]))));
        // (`invoke_instance` answers for such a server before the event reads are asked.)
        let r = method(PLAYER, DISTANCE);
        assert_eq!(
            host.player_distance(&player("2.1"), ALEX, &r, std::slice::from_ref(&made)),
            None
        );
    }

    /// The live player did not make a move the host could not answer, so the listener that asked
    /// for one reads no distance after it. A read that failed moves nobody.
    #[test]
    fn an_unanswered_move_ends_that_listeners_distance() {
        let own = |name, descriptor| method(PLAYER, (name, descriptor));
        for (r, on_player, ends) in [
            (own("teleportTo", "(DDD)V"), true, true),
            (own("setPos", "(DDD)V"), true, true),
            (
                own("startRiding", "(Lnet/minecraft/world/entity/Entity;)Z"),
                true,
                true,
            ),
            // By the declared type alone.
            (
                method(
                    "demo/Helper",
                    ("push", "(ILnet/minecraft/server/level/ServerPlayer;)V"),
                ),
                false,
                true,
            ),
            (
                method("net/minecraft/server/level/ServerLevel", ("explode", "()V")),
                false,
                true,
            ),
            (own("getHealth", "()F"), true, false),
            (own("isSecondaryUseActive", "()Z"), true, false),
            // A name that only starts like a read's.
            (own("issue", "()V"), true, true),
            (method("demo/Helper", ("run", "()V")), false, false),
        ] {
            let mut host = host_at([0.5, 64.0, 0.5]);
            let made = center_of(&mut host, &block([0, 60, 0])).unwrap();
            let receiver = player("2.1");
            host.note_unanswered_world_call(&r, on_player.then_some(&receiver), &[]);
            let want = (!ends).then_some(12.25);
            assert_eq!(distance(&mut host, "2.1", &made), want, "{r:?}");
            let y = method(VEC3, ("y", "()D"));
            assert_eq!(host.center_axis(&made, &y).is_none(), ends, "{r:?}");
            // The next listener's copy of the firing starts clean.
            host.set_game_event_firing(Some(click(Some([0.5, 64.0, 0.5]))));
            assert_eq!(distance(&mut host, "2.1", &made), Some(12.25));
        }
        // Any refusal, such as the cast to the interface Cicada adds.
        let mut host = host_at([0.5, 64.0, 0.5]);
        let made = center_of(&mut host, &block([0, 60, 0])).unwrap();
        host.note_refused_call();
        assert_eq!(distance(&mut host, "2.1", &made), None);
    }

    fn selection(
        classes: &BTreeMap<String, ClassFile>,
        rows: &[(&str, &str)],
        digest: Option<[u8; 32]>,
    ) -> Selection {
        let rows: BTreeMap<String, BTreeSet<String>> = rows
            .iter()
            .map(|(mixin, target)| ((*mixin).to_owned(), [(*target).to_owned()].into()))
            .collect();
        let mut selection =
            Selection::build(&rows, vec![], &|name| classes.get(name)).with_empty_field_stores();
        let mut launch = LaunchClasses::default();
        if let Some(digest) = digest {
            let edges = MixinInterfaces {
                is_interface: false,
                accessor: false,
                declared: vec![],
                soft: vec![],
            };
            launch.mixins.insert(CICADA.to_owned(), (digest, edges));
        }
        selection.launch_classes = Some(launch);
        selection
    }

    /// The pack's own shapes (Cardinal Components' `<init>*`, Cicada, Lithium) pass; one on any
    /// method or field the two answers rest on refuses.
    #[test]
    fn a_mixin_on_the_way_refuses_and_one_elsewhere_does_not() {
        const HEAD: &str = "import org.spongepowered.asm.mixin.*; \
             import org.spongepowered.asm.mixin.injection.*; \
             import org.spongepowered.asm.mixin.injection.callback.*; ";
        let source = |package: &str, target: &str, body: &str| {
            let target = target.replace('/', ".");
            format!("package {package}; {HEAD}@Mixin(targets = \"{target}\") {body}")
        };
        let inject = |class: &str, target: &str, on: &str| {
            let body = format!(
                "public class {class} {{ @Inject(method = \"{on}\", at = @At(\"RETURN\")) \
                 private void h(CallbackInfo ci) {{}} }}"
            );
            (format!("demo/{class}.java"), source("demo", target, &body))
        };
        let merged = |class: &str, target: &str, member: &str| {
            let body = format!("public class {class} {{ {member} }}");
            (format!("demo/{class}.java"), source("demo", target, &body))
        };
        let writer = "public class Vec3dMixin { @Shadow @Mutable @Final public double x; \
             @Shadow @Mutable @Final public double y; @Shadow @Mutable @Final public double z; \
             public void fromVector3d(double d) { this.x = d; this.y = d; this.z = d; } }";
        let files = [
            inject("Made", ENTITY, "<init>*"),
            inject("Tick", ENTITY, "baseTick"),
            inject("Any", ENTITY, "*"),
            inject("Far", ENTITY, "distanceToSqr"),
            inject("GetY", ENTITY, "getY"),
            merged(
                "Closer",
                PLAYER,
                "public double distanceToSqr(net.minecraft.world.phys.Vec3 v) { return 0; }",
            ),
            inject("Centre", VEC3, "atCenterOf"),
            inject("Corner", VEC3, "atLowerCornerWithOffset"),
            inject("New", VEC3, "<init>"),
            merged("Open", VEC3, "@Shadow @Mutable @Final public double y;"),
            merged(
                "Above",
                BLOCK_POS,
                "@Overwrite public Object above() { return null; }",
            ),
            inject("BlockX", BLOCK_POS, "getX"),
            inject("PlainZ", VEC3I, "getZ"),
            (
                format!("{CICADA}.java"),
                source("nl.enjarai.cicada.mixin", VEC3, writer),
            ),
            (
                "org/spongepowered/asm/mixin/Overwrite.java".into(),
                "package org.spongepowered.asm.mixin; public @interface Overwrite {}".into(),
            ),
            (
                "net/minecraft/world/phys/Vec3.java".into(),
                "package net.minecraft.world.phys; public class Vec3 {}".into(),
            ),
        ];
        let sources: Vec<(&str, &str)> = files
            .iter()
            .map(|(path, body)| (path.as_str(), body.as_str()))
            .collect();
        let Some(compiled) = javac("player-distance", &sources) else {
            return;
        };
        let classes: BTreeMap<String, ClassFile> = compiled
            .into_iter()
            .map(|(name, bytes)| (name, ClassFile::parse(&bytes).unwrap()))
            .collect();
        let mut host = host_at([0.5, 64.0, 0.5]);
        let made = center_of(&mut host, &block([0, 60, 0])).unwrap();
        let answers = |host: &mut StdHost, selection: Selection| {
            host.install_game_mixins(GameMixins::Selected(selection.into()));
            // A fresh firing: a refusal in the last round may have unsettled it.
            host.set_game_event_firing(Some(click(Some([0.5, 64.0, 0.5]))));
            (
                host.block_center(&[block([0, 60, 0])]).is_some(),
                distance(host, "2.1", &made).is_some(),
            )
        };
        for (row, expected) in [
            (None, (true, true)),
            (Some(("demo/Made", ENTITY)), (true, true)),
            (Some(("demo/Tick", ENTITY)), (true, true)),
            (Some(("demo/Any", ENTITY)), (true, false)),
            (Some(("demo/Far", ENTITY)), (true, false)),
            (Some(("demo/GetY", ENTITY)), (true, false)),
            (Some(("demo/Closer", PLAYER)), (true, false)),
            (Some(("demo/Centre", VEC3)), (false, false)),
            (Some(("demo/Corner", VEC3)), (false, false)),
            (Some(("demo/New", VEC3)), (false, false)),
            (Some(("demo/Open", VEC3)), (false, false)),
            (Some(("demo/Above", BLOCK_POS)), (true, true)),
            (Some(("demo/BlockX", BLOCK_POS)), (false, false)),
            (Some(("demo/PlainZ", VEC3I)), (false, false)),
            // A Mixin that cannot be read.
            (Some(("demo/Unread", ENTITY)), (true, false)),
            (Some(("demo/Unread", VEC3)), (false, false)),
        ] {
            let rows: Vec<_> = row.into_iter().collect();
            let answer = answers(&mut host, selection(&classes, &rows, None));
            assert_eq!(answer, expected, "{rows:?}");
        }
        // Cicada's writer is known by its file alone, and excuses no other Mixin.
        let cicada = crate::runtime::hotspot_api::CICADA_VEC3_SHA256;
        let on = [(CICADA, VEC3)];
        for (digest, expected) in [(None, false), (Some([0; 32]), false), (Some(cicada), true)] {
            let answer = answers(&mut host, selection(&classes, &on, digest));
            assert_eq!(answer, (expected, expected), "{digest:?}");
        }
        let both = [(CICADA, VEC3), ("demo/Open", VEC3)];
        let answer = answers(&mut host, selection(&classes, &both, Some(cicada)));
        assert_eq!(answer, (false, false));
        // A plugin's edit, and a selection that lacks a target the answers rest on.
        let mut edited = selection(&classes, &[("demo/Tick", ENTITY)], None);
        edited.replace_mixins(|_, m| Some(Arc::new(m.opaque("a plugin edit".into()))));
        assert_eq!(answers(&mut host, edited), (true, false));
        for (target, expected) in [(ENTITY, (true, false)), (VEC3, (false, false))] {
            let mut partial = selection(&classes, &[], None);
            partial.mark_incomplete(&[target.to_owned()].into());
            assert_eq!(answers(&mut host, partial), expected, "{target}");
        }
        // Before the launch says which Mixins it has.
        host.install_game_mixins(GameMixins::Pending);
        assert!(host.block_center(&[block([0, 60, 0])]).is_none());
        assert_eq!(distance(&mut host, "2.1", &made), None);
    }
}
