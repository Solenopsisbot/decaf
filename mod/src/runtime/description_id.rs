//! `Util.makeDescriptionId(String, Identifier)`, the translation key of a registered thing.
//!
//! Read with `javap -c -p` from the 26.3 client jar. With no identifier it returns
//! `prefix + ".unregistered_sadface"`. Otherwise it returns
//! `prefix + "." + id.getNamespace() + "." + id.getPath().replace('/', '.')`. The concatenation
//! writes a null prefix as `null`, and nothing in the method throws. Both getters only return
//! their field.
//!
//! Only a string or null as the prefix, and an identifier the host holds or null, is answered.
//! Every other argument counts. So does the call on NeoForge, whose own `Util` was not read.
//!
//! No Mixin that may be on `Util` may have code in the method. When there is an identifier, none
//! may have code in the two getters or the constructor, or store either string. The Mixins of
//! [`BUILD_PINS`] on `Identifier` are allowed: ModernFix's ends the constructor by swapping both
//! strings for equal ones, and the other two leave them alone. The classes they run are pinned too.
//!
//! The answer goes the way of every other host answer, so a launch with a game Mixin still marks
//! its files for it (`game_mixin_hooks.rs`).
use crate::runtime::entity_builder::UTIL;
use crate::runtime::helper_mixins::{BUILD_PINS, Pin};
use crate::runtime::host_ids::{IDENTIFIER, identifier_key};
use crate::runtime::registry_paths::known;
use crate::runtime::value_class::{Shape, string_shape};
use crate::runtime::{Host, MethodRef, StdHost, Value};

const NAME: &str = "makeDescriptionId";
const DESCRIPTOR: &str =
    "(Ljava/lang/String;Lnet/minecraft/resources/Identifier;)Ljava/lang/String;";
const STRING: &str = "Ljava/lang/String;";

/// The answer to `r`, or `None` when the call has to count.
pub(crate) fn static_call(host: &StdHost, r: &MethodRef, args: &[Value]) -> Option<Value> {
    describe(BUILD_PINS, host, r, args)
}

fn describe(pins: &'static [Pin], host: &StdHost, r: &MethodRef, args: &[Value]) -> Option<Value> {
    if r.owner != UTIL
        || r.name != NAME
        || r.descriptor != DESCRIPTOR
        || host.is_neoforge_game_classes()
    {
        return None;
    }
    let [prefix, id] = args else { return None };
    let prefix = match prefix {
        Value::Ref(None) => "null",
        Value::Ref(Some(text)) if string_shape(text) == Shape::String => text.as_str(),
        _ => return None,
    };
    let text = match id {
        Value::Ref(None) => format!("{prefix}.unregistered_sadface"),
        _ => {
            let (namespace, path) = identifier_key(id)?.split_once(':')?;
            format!("{prefix}.{namespace}.{}", path.replace('/', "."))
        }
    };
    // The launch must be able to name every Mixin that may be on the class.
    let kept = host.possible_mixins(UTIL).is_some()
        && host.game_method_untouched(UTIL, NAME, DESCRIPTOR, &|_| false)
        && (matches!(id, Value::Ref(None)) || strings_kept(pins, host));
    kept.then(|| Value::Ref(Some(text)))
}

/// Whether the getters of an `Identifier` return the strings its factory was given, or equal ones.
fn strings_kept(pins: &'static [Pin], host: &StdHost) -> bool {
    let known = |mixin: &str| known(pins, host, IDENTIFIER, mixin);
    host.possible_mixins(IDENTIFIER).is_some()
        && [
            ("getNamespace", "()Ljava/lang/String;"),
            ("getPath", "()Ljava/lang/String;"),
            ("<init>", "(Ljava/lang/String;Ljava/lang/String;)V"),
        ]
        .into_iter()
        .all(|(name, descriptor)| host.game_method_untouched(IDENTIFIER, name, descriptor, &known))
        && ["namespace", "path"].into_iter().all(|field| {
            host.game_field_untouched_beside(IDENTIFIER, field, STRING, &known)
                && host.game_initializers_leave(IDENTIFIER, field, STRING)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::helper_mixins::PINS;
    use crate::runtime::helper_mixins::tests::{hex, launch_with, pack_files, row};
    use crate::runtime::mixin_handlers::testing::javac;
    use crate::runtime::registry_paths::helpers_of;
    use crate::runtime::{GameMixins, NativeError, Selection, Supplied, host_ids};
    use std::collections::BTreeMap;

    fn method() -> MethodRef {
        MethodRef {
            owner: UTIL.into(),
            name: NAME.into(),
            descriptor: DESCRIPTOR.into(),
        }
    }

    fn text(value: &str) -> Value {
        Value::Ref(Some(value.into()))
    }

    fn id(value: &str) -> Value {
        host_ids::identifier_of_text(value)
    }

    #[test]
    fn the_id_is_the_prefix_the_namespace_and_the_dotted_path() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let null = || Value::Ref(None);
        for (prefix, id, expected) in [
            (
                text("block"),
                id("minecraft:stone"),
                "block.minecraft.stone",
            ),
            // Only the path's slashes change.
            (text("a/b"), id("demo:c/d/e"), "a/b.demo.c.d.e"),
            (
                text("worldgen/biome"),
                id("demo:x"),
                "worldgen/biome.demo.x",
            ),
            (text("item"), id("a.b-c:d.e_f"), "item.a.b-c.d.e_f"),
            (text("item"), id("stone"), "item.minecraft.stone"),
            // Java accepts an empty prefix, namespace and path.
            (text(""), id("demo:x"), ".demo.x"),
            (text("item"), id(":"), "item.."),
            (
                text("item"),
                host_ids::static_identifier("demo:a/b"),
                "item.demo.a.b",
            ),
            // Nulls: neither throws.
            (null(), id("demo:x"), "null.demo.x"),
            (text("block"), null(), "block.unregistered_sadface"),
            (text(""), null(), ".unregistered_sadface"),
            (null(), null(), "null.unregistered_sadface"),
        ] {
            assert_eq!(
                host.invoke(&method(), &[prefix, id]).unwrap(),
                text(expected)
            );
        }
        assert_eq!(host.unknown_host_call_count(), 0);
    }

    /// `InfuserBlock.<clinit>` by way of Puzzles Lib's `getTranslationKey(ResourceKey)`.
    #[test]
    fn enchanting_infuser_gets_its_three_keys() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let call = |owner: &str, name: &str, descriptor: &str| MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        };
        for name in ["choose", "choose_and_modify", "repair"] {
            let path = format!("enchanting_infuser.description.{name}");
            let id = host
                .invoke(
                    &call(
                        IDENTIFIER,
                        "fromNamespaceAndPath",
                        "(Ljava/lang/String;Ljava/lang/String;)Lnet/minecraft/resources/Identifier;",
                    ),
                    &[text("enchantinginfuser"), text(&path)],
                )
                .unwrap();
            let key = host
                .invoke(
                    &call(
                        host_ids::RESOURCE_KEY,
                        "create",
                        "(Lnet/minecraft/resources/ResourceKey;Lnet/minecraft/resources/Identifier;)Lnet/minecraft/resources/ResourceKey;",
                    ),
                    &[host_ids::registry_key_of("minecraft:block"), id],
                )
                .unwrap();
            let registry = host
                .invoke_instance(
                    &call(
                        host_ids::RESOURCE_KEY,
                        "registryKey",
                        "()Lnet/minecraft/resources/ResourceKey;",
                    ),
                    &key,
                    &[],
                )
                .unwrap();
            let folder = host
                .invoke(
                    &call(
                        "net/minecraft/core/registries/Registries",
                        "elementsDirPath",
                        "(Lnet/minecraft/resources/ResourceKey;)Ljava/lang/String;",
                    ),
                    &[registry],
                )
                .unwrap();
            let id = host
                .invoke_instance(
                    &call(
                        host_ids::RESOURCE_KEY,
                        "identifier",
                        "()Lnet/minecraft/resources/Identifier;",
                    ),
                    &key,
                    &[],
                )
                .unwrap();
            assert_eq!(
                host.invoke(&method(), &[folder, id]).unwrap(),
                text(&format!("block.enchantinginfuser.{path}"))
            );
        }
        assert_eq!(host.unknown_host_call_count(), 0);
    }

    #[test]
    fn any_other_argument_or_member_counts() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let mut refused = 0;
        for args in [
            vec![],
            vec![text("block")],
            vec![text("block"), id("demo:x"), id("demo:x")],
            // An identifier's text, a key and a registry are no identifier.
            vec![text("block"), text("demo:x")],
            vec![
                text("block"),
                host_ids::resource_key_named("minecraft:block", "demo:x"),
            ],
            vec![text("block"), host_ids::registry_key_of("minecraft:block")],
            vec![text("block"), Value::Int(0)],
            // No string, or a text the runtime writes for an enum constant.
            vec![id("demo:x"), id("demo:x")],
            vec![Value::Int(0), Value::Ref(None)],
            vec![text("enum/demo/Kind/ONE"), id("demo:x")],
        ] {
            assert!(
                matches!(
                    host.invoke(&method(), &args),
                    Err(NativeError::UnknownHostCall(_))
                ),
                "{args:?}"
            );
            refused += 1;
        }
        for r in [
            MethodRef {
                name: "makeDescriptionID".into(),
                ..method()
            },
            MethodRef {
                descriptor: "(Ljava/lang/String;Lnet/minecraft/resources/ResourceLocation;)Ljava/lang/String;".into(),
                ..method()
            },
            MethodRef {
                owner: "net/minecraft/util/Util$1".into(),
                ..method()
            },
        ] {
            assert!(
                matches!(
                    host.invoke(&r, &[text("block"), id("demo:x")]),
                    Err(NativeError::UnknownHostCall(_))
                ),
                "{r:?}"
            );
            refused += 1;
        }
        assert_eq!(host.unknown_host_call_count(), refused);
        // The answer of a counted call stays unknown.
        let unknown = crate::runtime::unknown_value(&method());
        for args in [
            [text("block"), unknown.clone()],
            [unknown.clone(), id("demo:x")],
            [unknown, Value::Ref(None)],
        ] {
            assert_eq!(static_call(&host, &method(), &args), None, "{args:?}");
        }
        let neoforge = StdHost::new().with_neoforge_game_classes(true);
        for id in [id("demo:x"), Value::Ref(None)] {
            assert_eq!(
                static_call(&neoforge, &method(), &[text("block"), id]),
                None
            );
        }
    }

    const SOURCES: &[(&str, &str)] = &[
        (
            "net/minecraft/resources/Identifier.java",
            "package net.minecraft.resources; public final class Identifier { private final String namespace; private final String path; private Identifier(String n, String p) { namespace = n; path = p; } public String getNamespace() { return namespace; } public String getPath() { return path; } public String toString() { return namespace + ':' + path; } }",
        ),
        (
            "net/minecraft/util/Util.java",
            r#"package net.minecraft.util;
            import net.minecraft.resources.Identifier;
            public class Util {
                public static String makeDescriptionId(String p, Identifier i) { return i == null ? p + ".unregistered_sadface" : p + "." + i.getNamespace() + "." + i.getPath().replace('/', '.'); }
                public static Object sequence(Object o) { return o; }
            }"#,
        ),
        (
            "org/spongepowered/asm/mixin/Overwrite.java",
            "package org.spongepowered.asm.mixin; public @interface Overwrite {}",
        ),
        (
            "org/spongepowered/asm/mixin/injection/callback/CallbackInfoReturnable.java",
            "package org.spongepowered.asm.mixin.injection.callback; public class CallbackInfoReturnable<R> extends CallbackInfo { public R getReturnValue() { return null; } public void setReturnValue(R value) {} }",
        ),
        (
            "demo/Sources.java",
            r#"package demo;
            import net.minecraft.resources.Identifier;
            import net.minecraft.util.Util;
            import org.spongepowered.asm.mixin.*;
            import org.spongepowered.asm.mixin.injection.*;
            import org.spongepowered.asm.mixin.injection.callback.*;
            class Pool { static String same(String s) { return s; } }
            @Mixin(Util.class) class Beside { @Overwrite public static Object sequence(Object o) { return null; } }
            @Mixin(Util.class) class Replaces { @Overwrite public static String makeDescriptionId(String p, Identifier i) { return "mine"; } }
            @Mixin(Util.class) class Changes {
                @Inject(method="makeDescriptionId", at=@At("RETURN"), cancellable=true)
                private static void change(String p, Identifier i, CallbackInfoReturnable<String> c) { c.setReturnValue("mine"); }
            }
            @Mixin(Identifier.class) class Text { @Overwrite public String toString() { return "mine"; } }
            @Mixin(Identifier.class) class Space {
                @Inject(method="getNamespace", at=@At("HEAD"), cancellable=true)
                private void change(CallbackInfoReturnable<String> c) { c.setReturnValue("mine"); }
            }
            @Mixin(Identifier.class) class Path {
                @Inject(method="getPath", at=@At("HEAD"), cancellable=true)
                private void change(CallbackInfoReturnable<String> c) { c.setReturnValue("mine"); }
            }
            @Mixin(Identifier.class) class Pooled {
                @Shadow @Mutable private String namespace;
                @Shadow @Mutable private String path;
                @Inject(method="<init>", at=@At("RETURN"))
                private void pool(String n, String p, CallbackInfo c) { namespace = Pool.same(namespace); path = Pool.same(path); }
            }
            @Mixin(Identifier.class) class Built {
                @Inject(method="<init>", at=@At("RETURN"))
                private void built(String n, String p, CallbackInfo c) {}
            }
            @Mixin(Identifier.class) class Opens { @Shadow @Mutable private String path; }
            @Mixin(Identifier.class) class Starts { @Shadow private String namespace = "mine"; }
            @Mixin(Pool.class) class InPool {}"#,
        ),
    ];

    const BESIDE: (&str, &str) = ("demo/Beside", UTIL);
    const TEXT: (&str, &str) = ("demo/Text", IDENTIFIER);
    const POOLED: (&str, &str) = ("demo/Pooled", IDENTIFIER);

    type Files = BTreeMap<String, Vec<u8>>;

    /// A pin for the fixture's `Pooled`.
    fn pins(files: &Files) -> &'static [Pin] {
        let hash = |name: &str| -> &'static str { hex(&files[name]).leak() };
        vec![Pin {
            target: IDENTIFIER,
            mixin: POOLED.0,
            sha256: hash(POOLED.0),
            declared: &[],
            used: vec![("demo/Pool", hash("demo/Pool"))].leak(),
            refmap: None,
            opened: None,
        }]
        .leak()
    }

    fn host(
        files: &Files,
        pins: &'static [Pin],
        selected: &[(&str, &str)],
        rows: &[String],
    ) -> StdHost {
        launch_with(files, selected, rows, |selection| {
            let mixins = selection.mixins();
            let helpers = helpers_of(pins, &mixins, &|name| {
                files.get(name).cloned().map(Supplied::Mod)
            });
            selection.launch_classes.as_mut().unwrap().helpers = helpers;
            // The warm launch reads the same proof back.
            *selection = Selection::from_bytes(&selection.to_bytes()).unwrap();
        })
    }

    /// Whether the host answers for an identifier, and for null.
    fn answers(host: &StdHost, pins: &'static [Pin]) -> [bool; 2] {
        [
            (id("demo:a/b"), "block.demo.a.b"),
            (Value::Ref(None), "block.unregistered_sadface"),
        ]
        .map(|(id, expected)| {
            let answer = describe(pins, host, &method(), &[text("block"), id]);
            assert!(answer.is_none() || answer == Some(text(expected)));
            answer.is_some()
        })
    }

    #[test]
    fn only_listed_or_unrelated_mixins_leave_the_id() {
        let Some(files) = javac("description-id", SOURCES) else {
            return;
        };
        let pins = pins(&files);
        for vote in ["1", "0", "early"] {
            let cases: &[(&[(&str, &str)], [bool; 2])] = &[
                (&[], [true, true]),
                (&[BESIDE], [true, true]),
                (&[TEXT], [true, true]),
                (&[POOLED], [true, true]),
                (&[BESIDE, TEXT, POOLED], [true, true]),
                (&[("demo/Replaces", UTIL)], [false, false]),
                (&[("demo/Changes", UTIL)], [false, false]),
                (&[BESIDE, POOLED, ("demo/Changes", UTIL)], [false, false]),
                // Null asks nothing of `Identifier`.
                (&[("demo/Space", IDENTIFIER)], [false, true]),
                (&[("demo/Path", IDENTIFIER)], [false, true]),
                (&[("demo/Built", IDENTIFIER)], [false, true]),
                (&[("demo/Opens", IDENTIFIER)], [false, true]),
                (&[("demo/Starts", IDENTIFIER)], [false, true]),
                (&[POOLED, ("demo/Path", IDENTIFIER)], [false, true]),
                // A Mixin on the code the listed one runs.
                (&[POOLED, ("demo/InPool", "demo/Pool")], [false, true]),
            ];
            for &(selected, expected) in cases {
                let rows: Vec<_> = selected.iter().map(|&edit| row(vote, edit)).collect();
                let host = host(&files, pins, selected, &rows);
                assert_eq!(answers(&host, pins), expected, "{vote} {selected:?}");
            }
        }
        // Without a pin the same Mixin counts, by the call and not only by the proof.
        let rows = [row("1", POOLED)];
        let mut unlisted = host(&files, &[], &[POOLED], &rows);
        assert_eq!(answers(&unlisted, &[]), [false, true]);
        assert!(matches!(
            unlisted.invoke(&method(), &[text("block"), id("demo:x")]),
            Err(NativeError::UnknownHostCall(_))
        ));
        assert_eq!(unlisted.unknown_host_call_count(), 1);
    }

    #[test]
    fn a_launch_that_cannot_name_its_mixins_or_files_counts() {
        let Some(files) = javac("description-id-refusals", SOURCES) else {
            return;
        };
        let pins = pins(&files);
        let rows = |more: String| [row("1", POOLED), more];
        for (owner, expected) in [(UTIL, [false, false]), (IDENTIFIER, [false, true])] {
            let host = host(&files, pins, &[POOLED], &rows(format!("?\t{owner}")));
            assert_eq!(answers(&host, pins), expected, "{owner}");
        }
        // A Mixin the launch names and the selection does not have.
        let missing = rows(row("0", ("demo/Changes", UTIL)));
        let missing = host(&files, pins, &[POOLED], &missing);
        assert_eq!(answers(&missing, pins), [false, false]);
        let mut late = host(&files, pins, &[POOLED], &[row("1", POOLED)]);
        assert_eq!(answers(&late, pins), [true, true]);
        late.note_late_selection();
        assert_eq!(answers(&late, pins), [false, false]);
        let mut pending = StdHost::new();
        pending.install_game_mixins(GameMixins::Pending);
        assert_eq!(answers(&pending, pins), [false, false]);
        // Another file under a listed name, for the Mixin and for the code it runs. Only the
        // SourceFile text differs. Then one the launch cannot supply.
        for name in ["demo/Pooled", "demo/Pool"] {
            let mut changed = files.clone();
            let bytes = changed.get_mut(name).unwrap();
            let at = bytes.windows(5).position(|w| w == b".java").unwrap();
            bytes[at + 1] = b'J';
            let other = host(&changed, pins, &[POOLED], &[row("1", POOLED)]);
            assert_eq!(answers(&other, pins), [false, true], "{name}");
        }
        let mut lost = files.clone();
        lost.remove("demo/Pool");
        let lost = host(&lost, pins, &[POOLED], &[row("1", POOLED)]);
        assert_eq!(answers(&lost, pins), [false, true]);
    }

    /// The pack's own files on the two classes, in every set a config plugin could leave.
    #[test]
    #[ignore = "requires the Fabric 198 mod jars in DECAF_FACTORY_HELPER_JARS"]
    fn the_packs_mixins_leave_the_id() {
        let edits: Vec<_> = PINS
            .iter()
            .chain(BUILD_PINS)
            .filter(|pin| [UTIL, IDENTIFIER].contains(&pin.target))
            .map(|pin| (pin.mixin, pin.target))
            .collect();
        assert_eq!(edits.len(), 7);
        let mut files = pack_files(PINS);
        files.extend(pack_files(BUILD_PINS));
        for set in 0_usize..1 << edits.len() {
            let selected: Vec<_> = edits
                .iter()
                .enumerate()
                .filter(|(at, _)| (set >> at) & 1 == 1)
                .map(|(_, &edit)| edit)
                .collect();
            let rows: Vec<_> = selected.iter().map(|&edit| row("0", edit)).collect();
            let host = host(&files, BUILD_PINS, &selected, &rows);
            assert_eq!(answers(&host, BUILD_PINS), [true, true], "{selected:?}");
        }
    }
}
