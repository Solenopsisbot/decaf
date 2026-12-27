//! `Blocks.SUSPICIOUS_SAND` and `Blocks.SUSPICIOUS_GRAVEL` of 26.3: their exact class and the two
//! brush sounds each was built with.
//!
//! From the 26.3 server jar (`a362163e...`, javap): `Blocks.<clinit>` 1631..1675 and 1759..1803
//! hand `register(BlockItemId, Function, Properties)` the lambdas `lambda$static$17` and
//! `lambda$static$20`. Each is `new BrushableBlock(SAND, BRUSH_SAND, BRUSH_SAND, p)`, with `GRAVEL`
//! and `BRUSH_GRAVEL` for the other: the completed sound is the brushing one, not
//! `SoundEvents.BRUSH_*_COMPLETED`. The constructor stores the sounds in two private final fields
//! (8..18), and `getBrushSound`/`getBrushCompletedSound` only read them. A bootstrap of the
//! original jar confirms the exact class, the registry's identities and both sounds, and that no
//! other of its 1,286 blocks is a `BrushableBlock`.
//!
//! Everything here holds for the two registered objects while the launch's selected game Mixins
//! leave `Blocks.<clinit>`, the constructor, the two getters and their fields as vanilla has them
//! (`game_mixin_gate`). A jar's own `BrushableBlock` holds the sounds its constructor was given,
//! which nothing here knows: its getters stay counted.
use crate::runtime::{Host, HostKind, HostRef, MethodRef, StdHost, Value};

const BLOCKS: &str = "net/minecraft/world/level/block/Blocks";
const BLOCK_DESC: &str = "Lnet/minecraft/world/level/block/Block;";
const BRUSHABLE_BLOCK: &str = "net/minecraft/world/level/block/BrushableBlock";
const CONSTRUCTOR: &str = "(Lnet/minecraft/world/level/block/Block;Lnet/minecraft/sounds/SoundEvent;Lnet/minecraft/sounds/SoundEvent;Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;)V";
const SOUND_EVENTS: &str = "net/minecraft/sounds/SoundEvents";
const SOUND_DESC: &str = "Lnet/minecraft/sounds/SoundEvent;";

/// The `Blocks` field, its registry id and the `SoundEvents` field of both its sounds.
const BRUSHABLE: [(&str, &str, &str); 2] = [
    ("SUSPICIOUS_SAND", "minecraft:suspicious_sand", "BRUSH_SAND"),
    (
        "SUSPICIOUS_GRAVEL",
        "minecraft:suspicious_gravel",
        "BRUSH_GRAVEL",
    ),
];

fn row(block: &HostRef) -> Option<&'static (&'static str, &'static str, &'static str)> {
    if block.kind() != HostKind::GameRegistryObject || !block.canonical() {
        return None;
    }
    let id = block.key().strip_prefix("game/block/")?;
    BRUSHABLE.iter().find(|(_, key, _)| *key == id)
}

impl StdHost {
    /// The exact class of a registered vanilla block, when it is one of the two above and nothing
    /// in the launch may have changed what `Blocks.<clinit>` stored.
    pub fn brushable_block_class(&self, block: &HostRef) -> Option<&'static str> {
        let (field, id, _) = row(block)?;
        (!self.is_neoforge_game_classes()
            && self
                .observed_registry_entry("minecraft:block", id)
                .is_none()
            && self.game_static_exact(BLOCKS, field, BLOCK_DESC))
        .then_some(BRUSHABLE_BLOCK)
    }

    /// `getBrushSound()` or `getBrushCompletedSound()` on one of the two blocks: the object its
    /// `SoundEvents` field holds. `None` for every other call.
    pub(crate) fn brushable_block_sound(
        &self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Option<Value> {
        if r.owner != BRUSHABLE_BLOCK
            || r.descriptor != "()Lnet/minecraft/sounds/SoundEvent;"
            || !args.is_empty()
        {
            return None;
        }
        let field = match r.name.as_str() {
            "getBrushSound" => "brushSound",
            "getBrushCompletedSound" => "brushCompletedSound",
            _ => return None,
        };
        let Value::Host(block) = receiver else {
            return None;
        };
        let (_, _, sound) = row(block)?;
        self.brushable_block_class(block)?;
        if !self.game_method_exact(BRUSHABLE_BLOCK, "<init>", CONSTRUCTOR)
            || !self.game_method_exact(BRUSHABLE_BLOCK, &r.name, &r.descriptor)
            || !self.game_final_field_kept(BRUSHABLE_BLOCK, field, SOUND_DESC)
            || !self.game_static_exact(SOUND_EVENTS, sound, SOUND_DESC)
        {
            return None;
        }
        crate::runtime::sound_event::vanilla_static(&MethodRef {
            owner: SOUND_EVENTS.into(),
            name: (*sound).into(),
            descriptor: SOUND_DESC.into(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{GameMixins, NativeError};

    fn member(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    fn getter(name: &str) -> MethodRef {
        member(BRUSHABLE_BLOCK, name, "()Lnet/minecraft/sounds/SoundEvent;")
    }

    const GETTERS: [&str; 2] = ["getBrushSound", "getBrushCompletedSound"];

    #[test]
    fn registered_brushable_blocks_answer_their_class_and_sounds() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let registry = crate::runtime::host_registry::registry("minecraft:block");
        let by_id = member(
            "net/minecraft/core/Registry",
            "getValue",
            "(Lnet/minecraft/resources/Identifier;)Ljava/lang/Object;",
        );
        let mut seen = Vec::new();
        for (field, id, sound) in BRUSHABLE {
            let block = host.get_static(&member(BLOCKS, field, BLOCK_DESC)).unwrap();
            let registered = host
                .invoke_instance(
                    &by_id,
                    &registry,
                    &[crate::runtime::host_ids::identifier_of_text(id)],
                )
                .unwrap();
            assert_eq!(block, registered, "{field}");
            let Value::Host(handle) = &block else {
                panic!("{block:?}")
            };
            assert_eq!(host.brushable_block_class(handle), Some(BRUSHABLE_BLOCK));
            let expected = host
                .get_static(&member(SOUND_EVENTS, sound, SOUND_DESC))
                .unwrap();
            let completed = host
                .get_static(&member(
                    SOUND_EVENTS,
                    &format!("{sound}_COMPLETED"),
                    SOUND_DESC,
                ))
                .unwrap();
            assert_ne!(expected, completed, "{field}");
            for name in GETTERS {
                let answer = host.invoke_instance(&getter(name), &block, &[]).unwrap();
                assert_eq!(answer, expected, "{field} {name}");
            }
            assert!(!seen.contains(&expected));
            seen.push(expected);
        }
        assert_eq!(host.unknown_host_call_count(), 0);
    }

    /// Only the two registered objects are known: another block, a jar's own block, text spelling
    /// the key and another host's rules all leave the getters unanswered.
    #[test]
    fn no_other_receiver_is_a_known_brushable_block() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let sand = crate::runtime::game_object::server_value("game/block/minecraft:suspicious_sand".into());
        let others = [
            crate::runtime::game_object::server_value("game/block/minecraft:sand".into()),
            crate::runtime::game_object::server_value("game/item/minecraft:suspicious_sand".into()),
            Value::Host(HostRef::new(
                HostKind::JarObject,
                format!("{BRUSHABLE_BLOCK}#1"),
            )),
            Value::Ref(Some("game/block/minecraft:suspicious_sand".into())),
        ];
        for other in &others {
            if let Value::Host(handle) = other {
                assert_eq!(host.brushable_block_class(handle), None, "{other:?}");
            }
            for name in GETTERS {
                assert_eq!(
                    host.brushable_block_sound(&getter(name), other, &[]),
                    None,
                    "{other:?}"
                );
            }
        }
        // The block it turns into is not modelled.
        let turns = member(
            BRUSHABLE_BLOCK,
            "getTurnsInto",
            "()Lnet/minecraft/world/level/block/Block;",
        );
        assert!(matches!(
            host.invoke_instance(&turns, &sand, &[]),
            Err(NativeError::UnknownHostCall(r)) if r == turns
        ));

        host.install_game_mixins(GameMixins::Pending);
        let Value::Host(handle) = &sand else {
            unreachable!()
        };
        assert_eq!(host.brushable_block_class(handle), None);
        let before = host.unknown_host_call_count();
        for name in GETTERS {
            let r = getter(name);
            assert!(matches!(
                host.invoke_instance(&r, &sand, &[]),
                Err(NativeError::UnknownHostCall(asked)) if asked == r
            ));
        }
        // The game/block/ facade rejects an unsupported member directly.
        // A refusal here returns no placeholder and adds no neutral answer.
        assert_eq!(host.unknown_host_call_count(), before);

        let mut neoforge = StdHost::new();
        neoforge.set_neoforge_game_classes_if_unset(true);
        assert_eq!(neoforge.brushable_block_class(handle), None);
    }
}
