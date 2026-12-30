//! Whether `toString()` of a game object still gives the text its handle's key spells.
//!
//! The kinds of [`crate::runtime::host_ref`] print an item, a block, a stack or an `Identifier` from the
//! key alone. The text is the game's only while no selected Mixin runs in what the game's
//! `toString` runs. [`crate::runtime::host_ref::HostRef::to_string`] asks this before every such answer, so
//! the call itself, `String.valueOf`, a concatenation, a format, a collection's text and a method
//! reference all get the same one. A text that may be another is unknown, and its caller counts.
use crate::runtime::host_ref::HostRef;
use crate::runtime::recipe_models::{self, Body};
use crate::runtime::{ITEM_CLASS, MethodRef, StdHost, game_object, server_values};

const TO_STRING: &str = "toString";
const TEXT: &str = "()Ljava/lang/String;";
const BLOCK: &str = "net/minecraft/world/level/block/Block";
const BLOCK_PACKAGE: &str = "net/minecraft/world/level/block/";
const IDENTIFIER: &str = "net/minecraft/resources/Identifier";
const RESOURCE_KEY: &str = "net/minecraft/resources/ResourceKey";
const TAG_KEY: &str = "net/minecraft/tags/TagKey";
const REFERENCE: &str = "net/minecraft/core/Holder$Reference";
const VEC3I: &str = "net/minecraft/core/Vec3i";
const BLOCK_POS: &str = "net/minecraft/core/BlockPos";
const HOLDER_STATE: &str = "net/minecraft/world/level/block/state/StateHolder";
const STATE_BASE: &str = "net/minecraft/world/level/block/state/BlockBehaviour$BlockStateBase";
const STATE: &str = "net/minecraft/world/level/block/state/BlockState";

/// What `StateHolder.toString()` runs besides the block's own text (26.3).
const STATE_NAME: &[Body] = &[
    (HOLDER_STATE, TO_STRING, TEXT),
    (STATE_BASE, TO_STRING, TEXT),
    (STATE, TO_STRING, TEXT),
    (HOLDER_STATE, "isSingletonState", "()Z"),
    (HOLDER_STATE, "getValues", "()Ljava/util/stream/Stream;"),
];
const LEVEL_RESOURCE: &str = "net/minecraft/world/level/storage/LevelResource";
const CHAT: &str = "net/minecraft/network/chat/";
const RULE: &str = "net/minecraft/world/level/gamerules/GameRule";
/// What `GameRule.toString()` runs; `getKey` is the registry's.
const RULE_NAME: &[Body] = &[
    (RULE, TO_STRING, TEXT),
    (RULE, "id", TEXT),
    (
        RULE,
        "getIdentifier",
        "()Lnet/minecraft/resources/Identifier;",
    ),
    (
        "net/minecraft/core/MappedRegistry",
        "getKey",
        "(Ljava/lang/Object;)Lnet/minecraft/resources/Identifier;",
    ),
    (IDENTIFIER, "toShortString", TEXT),
];
const POSITION: &[Body] = &[
    (VEC3I, TO_STRING, TEXT),
    (BLOCK_POS, TO_STRING, TEXT),
    (VEC3I, "getX", "()I"),
    (VEC3I, "getY", "()I"),
    (VEC3I, "getZ", "()I"),
    (VEC3I, "<init>", "(III)V"),
    (BLOCK_POS, "<init>", "(III)V"),
];

/// Whether `handle` is an object whose text no Mixin can change, for a caller without a host: it
/// is not of a game class.
pub(crate) fn outside_the_game(handle: &HostRef) -> bool {
    !handle.key().starts_with("game/")
        && !handle.key().starts_with(server_values::BLOCK_POS)
        && !recipe_models::is_empty_stack_handle(&crate::runtime::Value::Host(handle.clone()))
        && !handle
            .class()
            .is_some_and(|class| class.starts_with("net/minecraft/"))
}

/// Whether the text of `handle` is the one its kind spells. True for an object of no game class.
/// The gate every game member passes (`game_member_gate.rs`) is asked first: it follows what the
/// text runs into the registry, its holders and their lambdas. What is below only refuses more.
pub(crate) fn exact(host: &StdHost, handle: &HostRef) -> bool {
    classes_with_text(handle)
        .into_iter()
        .all(|class| text_admitted(host, class))
        && parts_exact(host, handle)
}

/// Whether `toString()` of a `class` may be answered at all.
fn text_admitted(host: &StdHost, class: &str) -> bool {
    host.admits_game_member(&MethodRef {
        owner: class.into(),
        name: TO_STRING.into(),
        descriptor: TEXT.into(),
    })
}

/// The game classes whose `toString()` prints `handle`, and that a call of an inherited method on
/// it asks ([`StdHost::admits_game_call`]): the one its key stands for, or those its
/// kind says it has.
pub(crate) fn classes_with_text(handle: &HostRef) -> Vec<&str> {
    let value = crate::runtime::Value::Host(handle.clone());
    let key = handle.key();
    if recipe_models::is_empty_stack_handle(&value) {
        return vec!["net/minecraft/world/item/ItemStack"];
    }
    let kept = [
        ("game/item/", ITEM_CLASS),
        ("client/item/", ITEM_CLASS),
        ("game/block/", BLOCK),
        ("game/block-state/", HOLDER_STATE),
        (server_values::BLOCK_POS, VEC3I),
        (server_values::GAME_RULE, RULE),
        (server_values::LEVEL_RESOURCE, LEVEL_RESOURCE),
    ];
    if game_object::handle_key(&value).is_some()
        && let Some((_, class)) = kept.iter().find(|(prefix, _)| key.starts_with(prefix))
    {
        return vec![class];
    }
    let declared = handle.declared_types().iter().copied();
    handle
        .class()
        .into_iter()
        .chain(declared)
        .filter(|class| crate::runtime::game_member_gate::game_class(class))
        .collect()
}

fn parts_exact(host: &StdHost, handle: &HostRef) -> bool {
    let key = handle.key();
    let all = |bodies: &[Body]| {
        bodies
            .iter()
            .all(|(owner, name, descriptor)| host.game_method_exact(owner, name, descriptor))
    };
    if recipe_models::is_empty_stack_handle(&crate::runtime::Value::Host(handle.clone())) {
        return recipe_models::stack_text_exact(host);
    }
    let game = game_object::handle_key(&crate::runtime::Value::Host(handle.clone())).is_some();
    if game && (key.starts_with("game/item/") || key.starts_with("client/item/")) {
        return recipe_models::item_member_exact(host, TO_STRING, TEXT);
    }
    if game && key.starts_with("game/block/") {
        return block_text_exact(host);
    }
    if game && key.starts_with("game/block-state/") {
        return block_text_exact(host) && all(STATE_NAME);
    }
    if game && key.starts_with(server_values::BLOCK_POS) {
        return position_exact(host);
    }
    if game && key.starts_with(server_values::GAME_RULE) {
        return all(RULE_NAME) && identifier_text_exact(host);
    }
    // A record's component is final, and its text reads the field.
    if game && key.starts_with(server_values::LEVEL_RESOURCE) {
        return level_resource_exact(host);
    }
    // What the kind says of the object's class: the class itself, or what it is declared as.
    let declared = handle.declared_types().iter().copied();
    handle
        .class()
        .into_iter()
        .chain(declared)
        .filter(|class| crate::runtime::game_member_gate::game_class(class))
        .all(|class| class_text_exact(host, class))
}

fn class_text_exact(host: &StdHost, class: &str) -> bool {
    match class {
        ITEM_CLASS => recipe_models::item_member_exact(host, TO_STRING, TEXT),
        IDENTIFIER => identifier_text_exact(host),
        RESOURCE_KEY => host.game_method_exact(class, TO_STRING, TEXT) && key_name_exact(host),
        TAG_KEY => {
            host.game_method_exact(class, TO_STRING, TEXT)
                && holds_its_arguments(
                    host,
                    TAG_KEY,
                    "(Lnet/minecraft/resources/ResourceKey;Lnet/minecraft/resources/Identifier;)V",
                    &[
                        ("registry", "Lnet/minecraft/resources/ResourceKey;"),
                        ("location", "Lnet/minecraft/resources/Identifier;"),
                    ],
                )
                && key_name_exact(host)
        }
        // The holder prints its key and its value, which are asked for themselves.
        REFERENCE => host.game_method_exact(REFERENCE, TO_STRING, TEXT) && holder_key_kept(host),
        // A component prints its contents, its style and its siblings.
        _ if class.starts_with(CHAT) => host.game_family_method_exact(class, CHAT, TO_STRING, TEXT),
        // A record prints its parts, an `Identifier` among them.
        _ => host.game_method_exact(class, TO_STRING, TEXT) && identifier_text_exact(host),
    }
}

/// Whether an object of `class` holds what its constructor was handed: no Mixin has code in the
/// constructor, which could hand on something else, and none may store one of the final `fields`
/// later.
fn holds_its_arguments(host: &StdHost, class: &str, init: &str, fields: &[(&str, &str)]) -> bool {
    host.game_method_exact(class, "<init>", init)
        && fields
            .iter()
            .all(|(name, descriptor)| host.game_final_field_kept(class, name, descriptor))
}

/// `Vec3i.toString()` of a position, a mod's subclass included. The coordinates are not final.
pub(crate) fn position_exact(host: &StdHost) -> bool {
    POSITION
        .iter()
        .all(|(owner, name, descriptor)| host.game_method_exact(owner, name, descriptor))
        && ["x", "y", "z"]
            .iter()
            .all(|field| host.game_field_never_stored(VEC3I, field, "I"))
}

/// `LevelResource.toString()`.
pub(crate) fn level_resource_exact(host: &StdHost) -> bool {
    host.game_method_exact(LEVEL_RESOURCE, TO_STRING, TEXT)
        && holds_its_arguments(
            host,
            LEVEL_RESOURCE,
            "(Ljava/lang/String;)V",
            &[("id", "Ljava/lang/String;")],
        )
}

fn identifier_text_exact(host: &StdHost) -> bool {
    text_admitted(host, IDENTIFIER)
}

/// Whether the `Identifier` a `ResourceKey` names is the one it was made with, and still prints
/// as itself.
pub(crate) fn key_name_exact(host: &StdHost) -> bool {
    const ID: &str = "Lnet/minecraft/resources/Identifier;";
    host.game_method_exact(
        RESOURCE_KEY,
        "identifier",
        "()Lnet/minecraft/resources/Identifier;",
    ) && holds_its_arguments(
        host,
        RESOURCE_KEY,
        "(Lnet/minecraft/resources/Identifier;Lnet/minecraft/resources/Identifier;)V",
        &[("registryName", ID), ("identifier", ID)],
    ) && identifier_text_exact(host)
}

/// Whether a registry's holder still has the key the registry bound it to: the field is not
/// final, and `bindKey` stores it.
pub(crate) fn holder_key_kept(host: &StdHost) -> bool {
    const KEY: &str = "Lnet/minecraft/resources/ResourceKey;";
    host.game_method_exact(
        REFERENCE,
        "bindKey",
        "(Lnet/minecraft/resources/ResourceKey;)V",
    ) && host.game_field_never_stored(REFERENCE, "key", KEY)
}

/// `Block.toString()` of a block of any class: `Block{` and the name its registry's holder has.
fn block_text_exact(host: &StdHost) -> bool {
    host.game_family_method_exact(BLOCK, BLOCK_PACKAGE, TO_STRING, TEXT)
        && recipe_models::entry_name_exact(host)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::game_mixin_gate::Selection;
    use crate::runtime::mixin_handlers::testing::javac;
    use crate::runtime::{ClassFile, GameMixins, HostKind, Value};
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::Arc;

    /// A handler at the head of what one text runs makes that text unknown, and only those that
    /// run it. The handle's own `to_string` is asked, which every route ends in.
    #[test]
    fn a_text_is_known_while_no_mixin_runs_in_it() {
        let item = game_object::server_value("game/item/minecraft:stone".into());
        let block = game_object::server_value("game/block/minecraft:stone".into());
        let state = game_object::server_value("game/block-state/minecraft:chain[axis=y]".into());
        let empty = crate::runtime::menu_models::empty_stack();
        let id = Value::Host(HostRef::new(HostKind::Identifier, "demo:a"));
        let texts = [
            (&item, "minecraft:stone"),
            (&block, "Block{minecraft:stone}"),
            (&state, "Block{minecraft:chain}[axis=y]"),
            (&empty, "0 minecraft:air"),
            (&id, "demo:a"),
        ];
        const HEAD: &str = "at = @At(\"HEAD\"))";
        // Under strict B-W3, Item/Block/StateHolder/ItemStack.toString reach unproved registry or
        // callback edges (`u`) and always count under a Selected launch; Identifier.toString stays
        // admitted unless Identifier.toString or Identifier.<init> is hooked.
        let rows = [
            (
                "world.item.Item",
                "toString",
                [true, true, true, true, false],
            ),
            ("world.item.Item", "use", [true, true, true, true, false]),
            (
                "world.item.ItemStack",
                "toString",
                [true, true, true, true, false],
            ),
            (
                "world.level.block.Block",
                "toString",
                [true, true, true, true, false],
            ),
            (
                "world.level.block.state.StateHolder",
                "toString",
                [true, true, true, true, false],
            ),
            ("resources.Identifier", "toString", [true; 5]),
            // What the name was made with, and what may be stored over it.
            ("resources.Identifier", "<init>", [true; 5]),
            (
                "resources.ResourceKey",
                "<init>",
                [true, true, true, true, false],
            ),
            (
                "resources.ResourceKey",
                "identifier",
                [true, true, true, true, false],
            ),
            (
                "core.Holder$Reference",
                "bindKey",
                [true, true, true, true, false],
            ),
        ];
        let sources: Vec<(String, String)> = rows
            .iter()
            .enumerate()
            .map(|(i, (_, method, _))| {
                (
                    format!("demo/M{i}.java"),
                    format!(
                        "package demo;\n\
                         import org.spongepowered.asm.mixin.*;\n\
                         import org.spongepowered.asm.mixin.injection.*;\n\
                         import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
                         @Mixin(net.minecraft.Target.class)\n\
                         public abstract class M{i} {{\n\
                           @Inject(method = \"{method}\", {HEAD} private void h(CallbackInfo ci) {{ ci.cancel(); }}\n\
                         }}\n"
                    ),
                )
            })
            .collect();
        let sources: Vec<(&str, &str)> = sources.iter().map(|(p, s)| (&**p, &**s)).collect();
        let classes = javac("game-text", &sources).expect("javac required for game_text test");
        let classes: BTreeMap<String, ClassFile> = classes
            .iter()
            .map(|(name, bytes)| (name.clone(), ClassFile::parse(bytes).unwrap()))
            .collect();
        let print = |host: &mut StdHost, value: &Value| {
            let Value::Host(handle) = value else {
                panic!("{value:?}")
            };
            handle
                .to_string(&mut crate::runtime::HostNested(Some(host)))
                .unwrap()
        };
        let mut host = StdHost::new();
        for (value, text) in texts {
            assert_eq!(print(&mut host, value).as_deref(), Some(text));
        }
        for (i, (target, method, stops)) in rows.iter().enumerate() {
            let selected = BTreeMap::from([(
                format!("demo/M{i}"),
                BTreeSet::from([format!("net/minecraft/{}", target.replace('.', "/"))]),
            )]);
            let mut selection = Selection::build(&selected, Vec::new(), &|name| classes.get(name));
            selection.store_fields(Some(crate::runtime::FieldStores::default()));
            let mut host = StdHost::new().with_game_version("26.3");
            host.install_game_mixins(GameMixins::Selected(Arc::new(selection)));
            for ((value, text), stops) in texts.iter().zip(stops) {
                assert_eq!(
                    print(&mut host, value).as_deref(),
                    (!stops).then_some(*text),
                    "{target}.{method}: {text}"
                );
            }
        }
        // Before the selection is read nothing is known.
        let mut host = StdHost::new();
        host.install_game_mixins(GameMixins::Pending);
        assert_eq!(print(&mut host, &item), None);
    }
}
