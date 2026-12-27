//! `Registries.elementsDirPath` and `tagsDirPath`, the data folders of a registry.
//!
//! Read with `javap -c -p` from the 26.3 client jar. Both call `registryDirPath`, which returns
//! `key.identifier().getPath()`. `elementsDirPath` returns that text as it is and `tagsDirPath`
//! puts `tags/` before it.
//!
//! Only a key the host can name, for a registry `Registries` itself declares, is answered. Fabric
//! registry sync puts the namespace of any other registry in front, and a key the host does not
//! know says nothing about what the launch has. Those calls count. So does `elementsDirPath` on
//! NeoForge, whose own `Registries` was not read.
//!
//! No Mixin that may be on the three classes may have code in the four methods, unless it is one
//! of [`PINS`]. Each was read, and returns vanilla's text for a `minecraft` registry whether or
//! not the other applies:
//!
//! * Fabric's `RegistriesMixin` wraps both results, and hands back the one it was given when the
//!   namespace is `minecraft`.
//! * WorldWeaver's `RegistryDataLoaderMixinEarly` asks its own list of registries for the key, and
//!   sets the return value to the one it already has. The code that looks in the list is the mod's,
//!   so its files are pinned as well. It reads fields and compares identifiers.
use crate::runtime::graph_mixins::digest;
use crate::runtime::helper_mixins::{BUILD_PINS, Pin, pinned};
use crate::runtime::host_ids::{IDENTIFIER, RESOURCE_KEY, resource_key_parts};
use crate::runtime::{GameMixins, Host, MethodRef, StdHost, Supplied, Value, vanilla_registries};
use std::collections::{BTreeMap, BTreeSet};

const REGISTRIES: &str = "net/minecraft/core/registries/Registries";
const PATH: &str = "(Lnet/minecraft/resources/ResourceKey;)Ljava/lang/String;";

const PINS: &[Pin] = &[
    // Fabric registry sync 8.0.4 and 8.0.7 have the same file.
    Pin {
        target: REGISTRIES,
        mixin: "net/fabricmc/fabric/mixin/registry/sync/RegistriesMixin",
        sha256: "d9af2057f8fb3cd3fd0f58372a35724e15ee7df1724558aeca53dfc0dd2b7e24",
        declared: &[],
        used: &[],
        refmap: None,
        opened: None,
    },
    // WorldWeaver 26.302.2.
    Pin {
        target: REGISTRIES,
        mixin: "de/ambertation/wover/core/mixin/registry/RegistryDataLoaderMixinEarly",
        sha256: "6369052d516d4044a5882a376e02918abdd3db780627d5accdf26e18ba37ec69",
        declared: &[],
        used: &[
            (
                "de/ambertation/wover/core/impl/registry/DatapackRegistryBuilderImpl",
                "a69ba4cd56e4e390d259b31e1de50b5e4d39b1c96dd94d9ff64ce15d4c9e591a",
            ),
            (
                "de/ambertation/wover/core/impl/registry/DatapackRegistryBuilderImpl$Entry",
                "c63cb3434980bab542db6c027098f4b485c00c86b9b971ea122cef5c15d1e0d7",
            ),
            (
                "de/ambertation/wover/util/PriorityLinkedList",
                "dde33c5e6d5ab30daf7c5d500e13414e1b2e4e2fcae825519b154aa35c4eb3e4",
            ),
            (
                "de/ambertation/wover/util/PriorityLinkedList$Entry",
                "c8722e5d85729fdfbe7edf33f031393a2fc59f86d69e9d02207814dbacdb47ea",
            ),
            (
                "de/ambertation/wover/util/PriorityLinkedList$PriorityLinkedListIterator",
                "a569f458b370e082f2fb72403031aa2597ee08edcbec2470716a25ec6e0974e2",
            ),
            (
                "de/ambertation/wover/util/SortedLinkedList",
                "ec071f02626f460c9a051f583fa76fd713bc6ba4d5967a94ff296616b6a2b2f9",
            ),
            (
                "de/ambertation/wover/util/SortedLinkedList$Iterator",
                "3e6b02365843a9d939be578a626c73ded81e7e478e8e68264f496411f642eefc",
            ),
            (
                "de/ambertation/wover/util/SortedLinkedList$Node",
                "54b9037a34fa79af85b4eb22e78e7991fc1f1d01a27651221e416995eff5d3a1",
            ),
        ],
        refmap: None,
        opened: None,
    },
];

/// The hash of each mod class the pinned Mixins among `mixins` run, as the launch would load it.
/// One the mods do not supply is left out, which refuses the Mixin that runs it.
pub(crate) fn helpers(
    mixins: &BTreeSet<String>,
    supplied: &dyn Fn(&str) -> Option<Supplied>,
) -> BTreeMap<String, [u8; 32]> {
    let mut files = helpers_of(PINS, mixins, supplied);
    files.extend(helpers_of(
        crate::runtime::hotspot_api::blocks::poi_states::EXTENSION_PINS,
        mixins,
        supplied,
    ));
    files.extend(helpers_of(
        crate::runtime::hotspot_api::category_extension::EXTENSION_PINS,
        mixins,
        supplied,
    ));
    // `description_id.rs` reads the strings of an identifier past these.
    files.extend(helpers_of(
        BUILD_PINS.iter().filter(|pin| pin.target == IDENTIFIER),
        mixins,
        supplied,
    ));
    files
}

pub(crate) fn helpers_of<'p>(
    pins: impl IntoIterator<Item = &'p Pin>,
    mixins: &BTreeSet<String>,
    supplied: &dyn Fn(&str) -> Option<Supplied>,
) -> BTreeMap<String, [u8; 32]> {
    pins.into_iter()
        .filter(|pin| mixins.contains(pin.mixin))
        .flat_map(|pin| pin.used)
        .filter_map(|&(name, _)| match supplied(name)? {
            Supplied::Mod(bytes) => Some((
                name.to_owned(),
                crate::runtime::hotspot_api::blocks::sha256::sha256(&bytes),
            )),
            _ => None,
        })
        .collect()
}

/// The answer to `r`, or `None` when the call has to count.
pub(crate) fn static_call(host: &StdHost, r: &MethodRef, args: &[Value]) -> Option<Value> {
    path(PINS, host, r, args)
}

fn path(pins: &'static [Pin], host: &StdHost, r: &MethodRef, args: &[Value]) -> Option<Value> {
    if r.owner != REGISTRIES || r.descriptor != PATH {
        return None;
    }
    let folder = match r.name.as_str() {
        "elementsDirPath" if !host.is_neoforge_game_classes() => "",
        "tagsDirPath" => "tags/",
        _ => return None,
    };
    let [key] = args else { return None };
    let (registry, id) = resource_key_parts(key)?;
    if registry != "minecraft:root" || !vanilla_registries::is_known_registry_key(&id) {
        return None;
    }
    let path = id.strip_prefix("minecraft:")?;
    let kept = [
        (REGISTRIES, r.name.as_str(), PATH),
        (REGISTRIES, "registryDirPath", PATH),
        (
            RESOURCE_KEY,
            "identifier",
            "()Lnet/minecraft/resources/Identifier;",
        ),
        (IDENTIFIER, "getPath", "()Ljava/lang/String;"),
    ]
    .into_iter()
    .all(|(owner, name, descriptor)| {
        // The launch must be able to name every Mixin that may be there.
        host.possible_mixins(owner).is_some()
            && host.game_method_untouched(owner, name, descriptor, &|mixin| {
                known(pins, host, owner, mixin)
            })
    });
    kept.then(|| Value::Ref(Some(format!("{folder}{path}"))))
}

/// Whether the launch has exactly the files of the pin for `mixin` on `owner`.
pub(crate) fn known(pins: &'static [Pin], host: &StdHost, owner: &str, mixin: &str) -> bool {
    let GameMixins::Selected(selection) = host.game_mixins() else {
        return false;
    };
    let Some(classes) = selection.launch_classes.as_ref() else {
        return false;
    };
    let mut edits = selection
        .on(owner)
        .iter()
        .filter(|edit| edit.summary.mixin == mixin)
        .peekable();
    edits.peek().is_some()
        && edits.all(|edit| {
            pinned(pins, selection, owner, &edit.summary).is_some_and(|pin| {
                pin.used.iter().all(|&(name, sha256)| {
                    digest(sha256).is_some_and(|hash| classes.helpers.get(name) == Some(&hash))
                        && !host.entity_owner_hooked(name)
                        && host.pack_mixin_configs(name).is_empty()
                })
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::helper_mixins::tests::{hex, launch_with, pack_files, row, voted};
    use crate::runtime::mixin_handlers::testing::javac;
    use crate::runtime::{NativeError, Selection, host_ids};

    const BOTH: [&str; 2] = ["elementsDirPath", "tagsDirPath"];

    fn method(name: &str) -> MethodRef {
        MethodRef {
            owner: REGISTRIES.into(),
            name: name.into(),
            descriptor: PATH.into(),
        }
    }

    fn block() -> Value {
        host_ids::registry_key_of("minecraft:block")
    }

    #[test]
    fn elements_dir_path_is_the_path_of_a_vanilla_registry() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        for (field, expected) in [
            ("BLOCK", "block"),
            ("ATTRIBUTE", "attribute"),
            ("ENCHANTMENT", "enchantment"),
            ("BIOME", "worldgen/biome"),
        ] {
            let key = host
                .get_static(&MethodRef {
                    owner: REGISTRIES.into(),
                    name: field.into(),
                    descriptor: "Lnet/minecraft/resources/ResourceKey;".into(),
                })
                .unwrap();
            assert_eq!(
                host.invoke(&method("elementsDirPath"), &[key]).unwrap(),
                Value::Ref(Some(expected.into()))
            );
        }
        // Enchanting Infuser asks for the registry of a block key of its own.
        let mine = host_ids::resource_key_named("minecraft:block", "enchantinginfuser:choose");
        let registry = host
            .invoke_instance(
                &MethodRef {
                    owner: RESOURCE_KEY.into(),
                    name: "registryKey".into(),
                    descriptor: "()Lnet/minecraft/resources/ResourceKey;".into(),
                },
                &mine,
                &[],
            )
            .unwrap();
        assert_eq!(
            host.invoke(&method("elementsDirPath"), &[registry])
                .unwrap(),
            Value::Ref(Some("block".into()))
        );
        assert_eq!(host.unknown_host_call_count(), 0);
    }

    #[test]
    fn a_key_that_is_no_known_registry_counts() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let mut refused = 0;
        for name in BOTH {
            for args in [
                vec![],
                vec![block(), block()],
                vec![Value::Ref(None)],
                vec![Value::Ref(Some("minecraft:block".into()))],
                vec![host_ids::identifier_of_text("minecraft:block")],
                // A block's key, a mod's registry, and a vanilla name no field declares.
                vec![host_ids::resource_key_named(
                    "minecraft:block",
                    "minecraft:stone",
                )],
                vec![host_ids::registry_key_of("custom:block")],
                vec![host_ids::registry_key_of("minecraft:not_a_registry")],
            ] {
                assert!(matches!(
                    host.invoke(&method(name), &args),
                    Err(NativeError::UnknownHostCall(_))
                ));
                refused += 1;
            }
        }
        for r in [
            method("componentsDirPath"),
            method("registryDirPath"),
            MethodRef {
                descriptor: "(Ljava/lang/Object;)Ljava/lang/String;".into(),
                ..method("elementsDirPath")
            },
        ] {
            assert!(matches!(
                host.invoke(&r, &[block()]),
                Err(NativeError::UnknownHostCall(_))
            ));
            refused += 1;
        }
        assert_eq!(host.unknown_host_call_count(), refused);
        let neoforge = StdHost::new().with_neoforge_game_classes(true);
        assert_eq!(
            static_call(&neoforge, &method("elementsDirPath"), &[block()]),
            None
        );
    }

    const SOURCES: &[(&str, &str)] = &[
        (
            "net/minecraft/resources/Identifier.java",
            "package net.minecraft.resources; public class Identifier { public String getPath() { return null; } }",
        ),
        (
            "net/minecraft/resources/ResourceKey.java",
            "package net.minecraft.resources; public class ResourceKey { public Identifier identifier() { return null; } }",
        ),
        (
            "net/minecraft/core/registries/Registries.java",
            r#"package net.minecraft.core.registries;
            import net.minecraft.resources.ResourceKey;
            public class Registries {
                private static String registryDirPath(ResourceKey k) { return k.identifier().getPath(); }
                public static String elementsDirPath(ResourceKey k) { return registryDirPath(k); }
                public static String tagsDirPath(ResourceKey k) { return "tags/" + registryDirPath(k); }
            }"#,
        ),
        (
            "org/spongepowered/asm/mixin/injection/callback/CallbackInfoReturnable.java",
            "package org.spongepowered.asm.mixin.injection.callback; public class CallbackInfoReturnable<R> extends CallbackInfo { public R getReturnValue() { return null; } public void setReturnValue(R value) {} }",
        ),
        (
            "demo/Sources.java",
            r#"package demo;
            import net.minecraft.core.registries.Registries;
            import net.minecraft.resources.*;
            import org.spongepowered.asm.mixin.Mixin;
            import org.spongepowered.asm.mixin.injection.*;
            import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
            class Known { static boolean has(ResourceKey k) { return false; } }
            @Mixin(Registries.class) class Wraps {
                @Inject(method={"elementsDirPath", "tagsDirPath"}, at=@At("RETURN"), cancellable=true)
                private static void wrap(ResourceKey k, CallbackInfoReturnable<String> c) {}
            }
            @Mixin(Registries.class) class Asks {
                @Inject(method="elementsDirPath", at=@At("RETURN"), cancellable=true)
                private static void ask(ResourceKey k, CallbackInfoReturnable<String> c) { if (Known.has(k)) c.setReturnValue(c.getReturnValue()); }
            }
            @Mixin(Registries.class) class Elements {
                @Inject(method="elementsDirPath", at=@At("RETURN"), cancellable=true)
                private static void change(ResourceKey k, CallbackInfoReturnable<String> c) { c.setReturnValue("mine"); }
            }
            @Mixin(Registries.class) class Shared {
                @Inject(method="registryDirPath", at=@At("HEAD"), cancellable=true)
                private static void change(ResourceKey k, CallbackInfoReturnable<String> c) { c.setReturnValue("mine"); }
            }
            @Mixin(Registries.class) class Beside { private static int demo$count() { return 1; } }
            @Mixin(ResourceKey.class) class Key {
                @Inject(method="identifier", at=@At("HEAD"), cancellable=true)
                private void change(CallbackInfoReturnable<Identifier> c) { c.setReturnValue(null); }
            }
            @Mixin(Identifier.class) class Name {
                @Inject(method="getPath", at=@At("HEAD"), cancellable=true)
                private void change(CallbackInfoReturnable<String> c) { c.setReturnValue("mine"); }
            }
            @Mixin(Identifier.class) class NameBeside { private int demo$count() { return 1; } }
            @Mixin(Known.class) class InHelper {}"#,
        ),
    ];

    const WRAPS: (&str, &str) = ("demo/Wraps", REGISTRIES);
    const ASKS: (&str, &str) = ("demo/Asks", REGISTRIES);

    type Files = BTreeMap<String, Vec<u8>>;

    /// Pins for the fixture's `Wraps` and `Asks`.
    fn pins(files: &Files) -> &'static [Pin] {
        let hash = |name: &str| -> &'static str { hex(&files[name]).leak() };
        let used: &'static [_] = vec![("demo/Known", hash("demo/Known"))].leak();
        [(WRAPS, &[][..]), (ASKS, used)]
            .map(|((mixin, target), used)| Pin {
                target,
                mixin,
                sha256: hash(mixin),
                declared: &[],
                used,
                refmap: None,
                opened: None,
            })
            .into_iter()
            .collect::<Vec<_>>()
            .leak()
    }

    /// What a launch with `files` and `selected` answers for each of [`BOTH`].
    fn answers(host: &StdHost, pins: &'static [Pin]) -> [bool; 2] {
        BOTH.map(|name| match path(pins, host, &method(name), &[block()]) {
            Some(Value::Ref(Some(text))) => {
                let folder = if name == "tagsDirPath" { "tags/" } else { "" };
                assert_eq!(text, format!("{folder}block"));
                true
            }
            None => false,
            other => panic!("{name}: {other:?}"),
        })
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

    #[test]
    fn only_listed_or_unrelated_mixins_leave_the_paths() {
        let Some(files) = javac("registry-paths", SOURCES) else {
            return;
        };
        let pins = pins(&files);
        for vote in ["1", "0", "early"] {
            let cases: &[(&[(&str, &str)], [bool; 2])] = &[
                (&[], [true, true]),
                (&[WRAPS], [true, true]),
                (&[ASKS], [true, true]),
                (&[WRAPS, ASKS], [true, true]),
                (&[("demo/Beside", REGISTRIES)], [true, true]),
                (&[WRAPS, ("demo/NameBeside", IDENTIFIER)], [true, true]),
                // An unknown handler on one method leaves the other alone.
                (&[("demo/Elements", REGISTRIES)], [false, true]),
                (&[WRAPS, ASKS, ("demo/Elements", REGISTRIES)], [false, true]),
                (&[("demo/Shared", REGISTRIES)], [false, false]),
                (&[("demo/Key", RESOURCE_KEY)], [false, false]),
                (&[("demo/Name", IDENTIFIER)], [false, false]),
                // A Mixin on the code a listed one runs.
                (&[ASKS, ("demo/InHelper", "demo/Known")], [false, true]),
            ];
            for &(selected, expected) in cases {
                let rows: Vec<_> = selected.iter().map(|&edit| row(vote, edit)).collect();
                let host = host(&files, pins, selected, &rows);
                assert_eq!(answers(&host, pins), expected, "{vote} {selected:?}");
            }
        }
        // Without a pin the same Mixins count.
        let rows = [row("1", WRAPS)];
        assert_eq!(
            answers(&host(&files, &[], &[WRAPS], &rows), &[]),
            [false, false]
        );
    }

    #[test]
    fn a_launch_that_cannot_name_its_mixins_or_files_counts() {
        let Some(files) = javac("registry-path-refusals", SOURCES) else {
            return;
        };
        let pins = pins(&files);
        for owner in [REGISTRIES, RESOURCE_KEY, IDENTIFIER] {
            let rows = [row("1", WRAPS), format!("?\t{owner}")];
            let host = host(&files, pins, &[WRAPS], &rows);
            assert_eq!(answers(&host, pins), [false, false], "{owner}");
        }
        // A Mixin the launch names and the selection does not have.
        let rows = [row("1", WRAPS), row("0", ("demo/Elements", REGISTRIES))];
        let missing = host(&files, pins, &[WRAPS], &rows);
        assert_eq!(answers(&missing, pins), [false, false]);
        let mut late = host(&files, pins, &[WRAPS], &[row("1", WRAPS)]);
        assert_eq!(answers(&late, pins), [true, true]);
        late.note_late_selection();
        assert_eq!(answers(&late, pins), [false, false]);
        let mut pending = StdHost::new();
        pending.install_game_mixins(GameMixins::Pending);
        assert_eq!(answers(&pending, pins), [false, false]);
        // Another file under a listed name, for a Mixin and for the code it runs. Only the
        // SourceFile text differs. Then one the launch cannot supply.
        for (name, edit) in [("demo/Wraps", WRAPS), ("demo/Known", ASKS)] {
            let mut changed = files.clone();
            let bytes = changed.get_mut(name).unwrap();
            let at = bytes.windows(5).position(|w| w == b".java").unwrap();
            bytes[at + 1] = b'J';
            let tags = edit == ASKS;
            let other = host(&changed, pins, &[edit], &[row("1", edit)]);
            assert_eq!(answers(&other, pins), [false, tags], "{name}");
        }
        let mut lost = files.clone();
        lost.remove("demo/Known");
        let lost = host(&lost, pins, &[ASKS], &[row("1", ASKS)]);
        assert_eq!(answers(&lost, pins), [false, true]);
    }

    /// The pack's own files on the three classes, in every set a config plugin could leave.
    #[test]
    #[ignore = "requires the Fabric 198 mod jars in DECAF_FACTORY_HELPER_JARS"]
    fn the_packs_mixins_leave_the_paths_of_vanilla_registries() {
        let on_path = |pin: &&Pin| [REGISTRIES, RESOURCE_KEY, IDENTIFIER].contains(&pin.target);
        let others = crate::runtime::helper_mixins::BUILD_PINS;
        let mut files = pack_files(PINS);
        files.extend(pack_files(others));
        let edits: Vec<_> = others
            .iter()
            .filter(on_path)
            .map(|pin| (pin.mixin, pin.target))
            .collect();
        assert!(
            PINS.iter()
                .all(|pin| edits.contains(&(pin.mixin, pin.target)))
        );
        for set in 0_usize..1 << edits.len() {
            let selected: Vec<_> = edits
                .iter()
                .enumerate()
                .filter(|(at, _)| (set >> at) & 1 == 1)
                .map(|(_, &edit)| edit)
                .collect();
            let host = voted(&files, "0", &selected);
            assert_eq!(answers(&host, PINS), [true, true], "{selected:?}");
        }
    }
}
