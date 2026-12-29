//! The loader classes HotSpot hands a mod as exact objects (`docs/hotspot/fabric.md`,
//! "ModContainer metadata"), and the gate that turns that surface on.
//!
//! A host handle crosses into Java as an object allocated from its shim class, with no
//! constructor run and no Java-side state: every member routes back to the host. That object is
//! exact only when real Fabric Loader 0.20.1 builds an object of that very class and nothing a
//! mod can observe without calling a member differs: the class's name, hierarchy and
//! modifiers, and the `Object` methods it inherits rather than overrides (`equals`, `hashCode`,
//! and `toString` unless overridden, answered by the JVM itself on the shim object).
//!
//! [`LOADER_EXACT_SHIMS`] names those classes, one justification each. Each entry is tested
//! twice against `tests/modmeta/shapes.txt`, one line per class (modifiers, superclass,
//! interfaces, and the class declaring `equals`, `hashCode` and `toString`):
//! * here (`the_allow_list_is_the_pinned_shapes`): the list is exactly the file's classes, with
//!   its `final` and its own overrides;
//! * in `tests/fabric_modmeta.rs` (`every_loader_exact_shim_matches_the_real_loader`): the real
//!   `fabric-loader-0.20.1.jar` and the production shim jar both print exactly that file.
//!
//! The gate ([`loader_exact_shims_present`]): the launcher turns the exact surface on
//! (`StdHost::set_exact_fabric_mods`) only when the facts hold every class of the list as a
//! concrete, non-adapter shim. Without them (the spike facts in `facts/fabric.txt` have none of
//! these impl classes) the run keeps the interpreter's loader model, and a handle of one of the
//! exact kinds never crosses: the bridge counts it instead of making a `$$Impl` carrier.
//!
//! These loader classes are folded into the bridge's single verified exact-shim allow-list
//! (`bridge::EXACT_SHIM_IDENTITY_OBJECT` / `is_verified_exact_shim`) and pinned for the session
//! through the unified `State::session_pins` mechanism.

use crate::facts::Facts;
use horizon_native_java::HostKind;

/// One class of the allow-list.
#[derive(Debug, Clone, Copy)]
pub struct ExactShim {
    /// Internal name.
    pub class: &'static str,
    /// Whether the real class (and so the shim) is `final`.
    pub is_final: bool,
    /// Which of `equals`, `hashCode` and `toString` the real class declares. The rest are
    /// `Object`'s, which the JVM answers on the shim object exactly as on the real one.
    pub overrides: &'static [&'static str],
    /// Why a bare shim object of this class is the object real Fabric hands out.
    pub why: &'static str,
}

/// `FabricLoaderImpl`.
pub const LOADER_IMPL: &str = "net/fabricmc/loader/impl/FabricLoaderImpl";
/// `ModContainerImpl`.
pub const CONTAINER_IMPL: &str = "net/fabricmc/loader/impl/ModContainerImpl";
/// `V1ModMetadata`.
pub const V1_MOD_METADATA: &str = "net/fabricmc/loader/impl/metadata/V1ModMetadata";
/// `BuiltinMetadataWrapper`.
pub const BUILTIN_METADATA_WRAPPER: &str =
    "net/fabricmc/loader/impl/discovery/BuiltinMetadataWrapper";
/// `ModOriginImpl`.
pub const MOD_ORIGIN_IMPL: &str = "net/fabricmc/loader/impl/metadata/ModOriginImpl";
/// `CustomValueImpl$ObjectImpl`.
pub const CUSTOM_VALUE_OBJECT: &str =
    "net/fabricmc/loader/impl/metadata/CustomValueImpl$ObjectImpl";
/// `CustomValueImpl$ArrayImpl`.
pub const CUSTOM_VALUE_ARRAY: &str = "net/fabricmc/loader/impl/metadata/CustomValueImpl$ArrayImpl";
/// `CustomValueImpl$StringImpl`.
pub const CUSTOM_VALUE_STRING: &str =
    "net/fabricmc/loader/impl/metadata/CustomValueImpl$StringImpl";
/// `CustomValueImpl$NumberImpl`.
pub const CUSTOM_VALUE_NUMBER: &str =
    "net/fabricmc/loader/impl/metadata/CustomValueImpl$NumberImpl";
/// `CustomValueImpl$BooleanImpl`.
pub const CUSTOM_VALUE_BOOLEAN: &str =
    "net/fabricmc/loader/impl/metadata/CustomValueImpl$BooleanImpl";
/// `CustomValueImpl$NullImpl`.
pub const CUSTOM_VALUE_NULL: &str = "net/fabricmc/loader/impl/metadata/CustomValueImpl$NullImpl";

/// `SimplePerson`.
pub const SIMPLE_PERSON: &str = "net/fabricmc/loader/impl/metadata/SimplePerson";
/// `ContactInfoBackedPerson`.
pub const CONTACT_PERSON: &str = "net/fabricmc/loader/impl/metadata/ContactInfoBackedPerson";

/// The loader classes a host handle may cross as, exactly (module docs).
pub const LOADER_EXACT_SHIMS: &[ExactShim] = &[
    ExactShim {
        class: LOADER_IMPL,
        is_final: true,
        overrides: &[],
        why: "FabricLoaderImpl.INSTANCE is the one loader object, which FabricLoader.getInstance() \
              and the legacy FabricLoader.INSTANCE also give. The class and its abstract \
              superclass override none of equals, hashCode and toString, and the FabricLoader \
              interface has no default method.",
    },
    ExactShim {
        class: CONTAINER_IMPL,
        is_final: false,
        overrides: &["toString"],
        why: "Every container Fabric Loader 0.20.1 builds is `new ModContainerImpl(candidate)` \
              (FabricLoaderImpl.addMod), built-ins included. Its `toString` is answered by the \
              host (`\"%s %s\"` of id and version, or counted); `equals` and `hashCode` are \
              Object's on the real class too.",
    },
    ExactShim {
        class: V1_MOD_METADATA,
        is_final: true,
        overrides: &[],
        why: "V1ModMetadataParser builds one V1ModMetadata per schema-1 fabric.mod.json, and \
              ModContainerImpl.getMetadata returns that object for the run's lifetime. It \
              overrides none of equals, hashCode and toString, so the JVM's identity answers \
              on the shim object are the real ones (identity itself is kept by the bridge's \
              strong session pin, `State::session_pins`).",
    },
    ExactShim {
        class: BUILTIN_METADATA_WRAPPER,
        is_final: false,
        overrides: &[],
        why: "ModCandidateImpl.createBuiltin wraps the game provider's built-ins (`java`, \
              `minecraft`) in one; it overrides none of equals, hashCode and toString.",
    },
    ExactShim {
        class: MOD_ORIGIN_IMPL,
        is_final: true,
        overrides: &["toString"],
        why: "ModContainerImpl's constructor builds one ModOriginImpl per container (PATH over \
              the candidate's paths, NESTED over its first parent and local path). Its \
              `toString` is answered by the host; equals and hashCode are Object's.",
    },
    ExactShim {
        class: CUSTOM_VALUE_OBJECT,
        is_final: true,
        overrides: &[],
        why: "CustomValueImpl.readCustomValue builds one ObjectImpl per JSON object in a mod's \
              `custom` tree; inherits Object equals/hashCode/toString, and Iterable#forEach / \
              spliterator delegate strictly to iterator(), which the bridge materializes as the \
              exact JDK Collections.unmodifiableMap(LinkedHashMap).entrySet().iterator().",
    },
    ExactShim {
        class: CUSTOM_VALUE_ARRAY,
        is_final: true,
        overrides: &[],
        why: "CustomValueImpl.readCustomValue builds one ArrayImpl per JSON array in a mod's \
              `custom` tree; inherits Object equals/hashCode/toString, and Iterable#forEach / \
              spliterator delegate strictly to iterator(), which the bridge materializes as the \
              exact JDK Collections.unmodifiableList(ArrayList).iterator().",
    },
    ExactShim {
        class: CUSTOM_VALUE_STRING,
        is_final: true,
        overrides: &[],
        why: "CustomValueImpl.readCustomValue builds one StringImpl per JSON string in a mod's \
              `custom` tree; inherits Object equals/hashCode/toString.",
    },
    ExactShim {
        class: CUSTOM_VALUE_NUMBER,
        is_final: true,
        overrides: &[],
        why: "CustomValueImpl.readCustomValue builds one NumberImpl(Double.valueOf(nextDouble())) \
              per JSON number in a mod's `custom` tree; inherits Object equals/hashCode/toString.",
    },
    ExactShim {
        class: CUSTOM_VALUE_BOOLEAN,
        is_final: true,
        overrides: &[],
        why: "CustomValueImpl holds two static final BooleanImpl singletons (BOOLEAN_TRUE and \
              BOOLEAN_FALSE) shared across all mods; inherits Object equals/hashCode/toString.",
    },
    ExactShim {
        class: CUSTOM_VALUE_NULL,
        is_final: true,
        overrides: &[],
        why: "CustomValueImpl holds one static final NullImpl singleton (NULL) shared across all \
              mods; inherits Object equals/hashCode/toString.",
    },
    ExactShim {
        class: SIMPLE_PERSON,
        is_final: false,
        overrides: &[],
        why: "V1ModMetadataParser.readPeople builds one per string in `authors`, held by \
              V1ModMetadata's final `authors` collection; it overrides none of equals, hashCode \
              and toString.",
    },
    ExactShim {
        class: CONTACT_PERSON,
        is_final: true,
        overrides: &[],
        why: "V1ModMetadataParser.readPeople builds one per object in `authors`, held by \
              V1ModMetadata's final `authors` collection; it and SimplePerson override none of \
              equals, hashCode and toString.",
    },
];

/// Whether `facts` holds every class of [`LOADER_EXACT_SHIMS`] as a concrete shim (not an
/// adapter, not an interface): the gate on the exact loader surface.
pub fn loader_exact_shims_present(facts: &Facts) -> bool {
    LOADER_EXACT_SHIMS.iter().all(|shim| {
        facts
            .class(shim.class)
            .is_some_and(|c| !c.needs_adapter && !c.is_interface && !c.is_enum)
    })
}

/// The host kinds that stand for one of the loader's own per-run objects: with the gate on they
/// cross only as their exact class, never as a `$$Impl` carrier, and their Java object is kept for
/// the session, as Fabric keeps them for the JVM's lifetime.
pub fn is_loader_singleton_kind(kind: HostKind) -> bool {
    matches!(
        kind,
        HostKind::FabricLoaderInstance
            | HostKind::FabricModContainer
            | HostKind::FabricExactMetadata
            | HostKind::FabricExactOrigin
            | HostKind::FabricExactCustomValue
            | HostKind::FabricExactPerson
    )
}

/// The class a loader handle crosses as with the gate on, or `None` (the bridge then counts
/// it). The loader is a `FabricLoaderImpl` and a container a `ModContainerImpl`, whatever the
/// handle's class rule says.
pub fn loader_exact_class(
    facts: &Facts,
    kind: HostKind,
    class: Option<&str>,
) -> Option<&'static str> {
    // Each kind crosses only as a class of its own: an origin handle never as a metadata class.
    let class = match (kind, class) {
        (HostKind::FabricLoaderInstance, _) => LOADER_IMPL,
        (HostKind::FabricModContainer, _) => CONTAINER_IMPL,
        (HostKind::FabricExactMetadata, Some(c @ (V1_MOD_METADATA | BUILTIN_METADATA_WRAPPER)))
        | (HostKind::FabricExactOrigin, Some(c @ MOD_ORIGIN_IMPL))
        | (HostKind::FabricExactPerson, Some(c @ (SIMPLE_PERSON | CONTACT_PERSON)))
        | (
            HostKind::FabricExactCustomValue,
            Some(
                c @ (CUSTOM_VALUE_OBJECT | CUSTOM_VALUE_ARRAY | CUSTOM_VALUE_STRING
                | CUSTOM_VALUE_NUMBER | CUSTOM_VALUE_BOOLEAN | CUSTOM_VALUE_NULL),
            ),
        ) => c,
        _ => return None,
    };
    let listed = LOADER_EXACT_SHIMS.iter().find(|shim| shim.class == class)?;
    facts
        .class(listed.class)
        .is_some_and(|c| !c.needs_adapter && !c.is_interface)
        .then_some(listed.class)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::facts::Shim;

    fn facts(classes: &[&str], adapter: &str) -> Facts {
        let mut facts = Facts::default();
        for class in classes {
            facts.insert_class(
                *class,
                Shim {
                    needs_adapter: *class == adapter,
                    ..Shim::default()
                },
            );
        }
        facts
    }

    /// The gate needs every listed class, each a concrete shim.
    #[test]
    fn the_gate_needs_every_exact_shim() {
        let all: Vec<&str> = LOADER_EXACT_SHIMS.iter().map(|s| s.class).collect();
        assert!(loader_exact_shims_present(&facts(&all, "")));
        for missing in &all {
            let some: Vec<&str> = all.iter().copied().filter(|c| c != missing).collect();
            assert!(!loader_exact_shims_present(&facts(&some, "")), "{missing}");
            assert!(
                !loader_exact_shims_present(&facts(&all, missing)),
                "{missing}"
            );
        }
        assert!(!loader_exact_shims_present(&Facts::default()));
    }

    /// The list is `tests/modmeta/shapes.txt`'s classes, each with the file's `final` and the
    /// `Object` methods the class itself declares. The e2e test pins that file to the real loader
    /// and the production shims.
    #[test]
    fn the_allow_list_is_the_pinned_shapes() {
        let shapes = include_str!("../../tests/modmeta/shapes.txt");
        let mut seen = Vec::new();
        for line in shapes.lines() {
            // `NAME [MODIFIERS] extends SUPER implements [IFACES] equals@C hashCode@C toString@C`
            let name = line.split(' ').next().unwrap();
            let class = name.replace('.', "/");
            let shim = LOADER_EXACT_SHIMS
                .iter()
                .find(|s| s.class == class)
                .unwrap_or_else(|| panic!("{class} is pinned but not allowed"));
            let modifiers = &line[line.find('[').unwrap() + 1..line.find(']').unwrap()];
            assert_eq!(
                modifiers.split(' ').any(|m| m == "final"),
                shim.is_final,
                "{class}"
            );
            let own: Vec<&str> = ["equals", "hashCode", "toString"]
                .into_iter()
                .filter(|m| line.contains(&format!(" {m}@{name}")))
                .collect();
            assert_eq!(own, shim.overrides, "{class}");
            seen.push(shim.class);
        }
        let all: Vec<&str> = LOADER_EXACT_SHIMS.iter().map(|s| s.class).collect();
        assert_eq!(seen, all);
    }

    /// A container is always `ModContainerImpl`; an exact kind needs its listed, present class.
    #[test]
    fn loader_handles_cross_only_as_listed_classes() {
        let all: Vec<&str> = LOADER_EXACT_SHIMS.iter().map(|s| s.class).collect();
        let full = facts(&all, "");
        assert_eq!(
            loader_exact_class(&full, HostKind::FabricModContainer, None),
            Some(CONTAINER_IMPL)
        );
        assert_eq!(
            loader_exact_class(&full, HostKind::FabricLoaderInstance, None),
            Some(LOADER_IMPL)
        );
        assert_eq!(
            loader_exact_class(&Facts::default(), HostKind::FabricLoaderInstance, None),
            None
        );
        for class in [V1_MOD_METADATA, BUILTIN_METADATA_WRAPPER] {
            assert_eq!(
                loader_exact_class(&full, HostKind::FabricExactMetadata, Some(class)),
                Some(class)
            );
        }
        assert_eq!(
            loader_exact_class(&full, HostKind::FabricExactOrigin, Some(MOD_ORIGIN_IMPL)),
            Some(MOD_ORIGIN_IMPL)
        );
        for class in [SIMPLE_PERSON, CONTACT_PERSON] {
            assert_eq!(
                loader_exact_class(&full, HostKind::FabricExactPerson, Some(class)),
                Some(class)
            );
            assert_eq!(
                loader_exact_class(&full, HostKind::FabricExactMetadata, Some(class)),
                None
            );
        }
        // Not on the list, or not in the facts: counted by the bridge.
        assert_eq!(
            loader_exact_class(
                &full,
                HostKind::FabricExactMetadata,
                Some("net/fabricmc/loader/impl/metadata/V0ModMetadata")
            ),
            None
        );
        // A kind never crosses as another kind's class.
        assert_eq!(
            loader_exact_class(&full, HostKind::FabricExactOrigin, Some(V1_MOD_METADATA)),
            None
        );
        assert_eq!(
            loader_exact_class(&full, HostKind::FabricExactMetadata, Some(MOD_ORIGIN_IMPL)),
            None
        );
        assert_eq!(
            loader_exact_class(&Facts::default(), HostKind::FabricModContainer, None),
            None
        );
        assert_eq!(
            loader_exact_class(&full, HostKind::FabricModMetadata, None),
            None
        );
        for shim in LOADER_EXACT_SHIMS {
            assert!(!shim.why.is_empty(), "{}", shim.class);
        }
    }
}
