//! c2me's `Identifier.toString` cache, modelled exactly (F1 item 1).
//!
//! c2me's `MixinIdentifier` overwrites `Identifier.toString()`: the first call on an instance
//! builds `namespace:path` and keeps that String in the instance, and every later call returns
//! it. So `id.toString() == id.toString()` holds, and two equal Identifiers still answer two
//! Strings. `mixin/impl/IdentifierText.java` proves that this is all the selected plan does to
//! `Identifier` ([`IdentifierText::Cached`]); anything it can't prove stays
//! [`IdentifierText::Counted`], and the host counts the call (`clinit_hooks.rs`).
//!
//! **The cache.** It is keyed by the Java object: the String is kept with the Identifier's
//! handle, like a stored field's (`State::stored_string`), and leaves with it. Every caller that
//! runs `toString` on the Java object shares it: a mod's call through either entry point, string
//! concatenation and `String.valueOf` in mod bytecode, a method reference, and
//! `Identifier.CODEC`'s encode (`DfuCodecs` calls the shim's `toString`).
//!
//! **Which instances.** The cache is only right if one Java object stands for one real
//! Identifier for as long as anything can ask. That holds for an Identifier made by one of its
//! own factories ([`Role::Factory`]): each builds a new object (`javap -c` on 26.3), the host
//! made a new handle for it, and the bridge wraps that handle once. It is recorded then, by the
//! handle's origin. It doesn't hold for one the host hands out from elsewhere:
//! `ResourceKey.identifier()` answers a new handle per call where the real key returns its one
//! field, so its two texts would be two Strings here and one in the game. Those are never
//! recorded, and the host counts their `toString`. A recorded Identifier whose Java object was
//! collected is forgotten: if the host still holds it and hands it out again, the real game
//! would answer the old String, which is gone here, so it is counted from then on.
//!
//! **Other ways to that String.** Vanilla methods that return an Identifier's `toString`
//! unchanged ([`EXPOSURES`]) hand the mod the cached String itself, and the host builds a fresh
//! one from its own models. They are counted while the plan is not vanilla's, cached or not. The
//! list is a dataflow scan of the 26.3 jar: every method whose returned String (or `Optional` of
//! it) is the result of `Identifier.toString`, followed through the methods that return it.
//! Texts that embed an Identifier in a longer String (`ResourceKey`, `TagKey`, `Block`,
//! `toLanguageKey`) are fresh concatenations in the game too, and stay answered.

use super::{
    Fail, Produced, State,
    routes::{Route, RouteKind},
};
use horizon_native_java::{HostKind, MethodRef, Value, clinit_hooks::IdentifierText};
use std::{collections::HashMap, sync::Arc};

const IDENTIFIER: &str = "net/minecraft/resources/Identifier";
const HOLDER: &str = "net/minecraft/core/Holder";
const TEXT: &str = "()Ljava/lang/String;";

/// The route the kept text is filed under: one for every `toString` route, so they share it.
/// No route table row is negative.
const TEXT_ROUTE: i32 = -1;

/// What a route has to do with an Identifier's text, decided once when the route is built.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Role {
    None,
    /// A `toString()`: the receiver decides ([`State::identifier_text_answer`]).
    ToString,
    /// An `Identifier` factory: every non-null answer is a new object.
    Factory,
    /// Returns some Identifier's `toString` unchanged.
    Exposes,
}

/// Factories of `Identifier` whose 26.3 bodies end in `new Identifier` (or null for the `try`
/// ones). `withPath`, `withPrefix` and `withSuffix` too: none returns `this`, even for an
/// unchanged path. `read(String)` answers a `DataResult`, so its Identifier isn't recorded.
const FACTORIES: &[&str] = &[
    "fromNamespaceAndPath",
    "parse",
    "withDefaultNamespace",
    "tryParse",
    "tryBuild",
    "bySeparator",
    "tryBySeparator",
    "read",
    "readNonEmpty",
    "withPath",
    "withPrefix",
    "withSuffix",
];

/// `(owner, name)` of the 26.3 methods that return an Identifier's `toString` unchanged (module
/// docs), with any descriptor.
const EXPOSURES: &[(&str, &str)] = &[
    (IDENTIFIER, "toShortString"),
    ("net/minecraft/advancements/AdvancementHolder", "toString"),
    ("net/minecraft/advancements/AdvancementNode", "toString"),
    (
        "net/minecraft/client/gui/components/debug/DebugEntryBiome",
        "printBiome",
    ),
    (
        "net/minecraft/client/resources/model/ModelDiscovery$ModelWrapper",
        "debugName",
    ),
    (
        "net/minecraft/commands/arguments/ResourceOrTagArgument$ResourceResult",
        "asPrintable",
    ),
    (
        "net/minecraft/commands/arguments/ResourceOrTagArgument$Result",
        "asPrintable",
    ),
    (
        "net/minecraft/commands/arguments/ResourceOrTagKeyArgument$ResourceResult",
        "asPrintable",
    ),
    (
        "net/minecraft/commands/arguments/ResourceOrTagKeyArgument$Result",
        "asPrintable",
    ),
    (
        "net/minecraft/commands/arguments/SlotSourceArgument$HolderResult",
        "name",
    ),
    // The interface a component type is seen as; `Builder$SimpleType` is its real class.
    ("net/minecraft/core/component/DataComponentType", "toString"),
    (
        "net/minecraft/core/component/DataComponentType$Builder$SimpleType",
        "toString",
    ),
    ("net/minecraft/gametest/framework/GameTestInfo", "toString"),
    (
        "net/minecraft/network/chat/contents/objects/AtlasSprite",
        "toShortName",
    ),
    (
        "net/minecraft/util/ExtraCodecs$TagOrElementLocation",
        "decoratedId",
    ),
    (
        "net/minecraft/util/ExtraCodecs$TagOrElementLocation",
        "toString",
    ),
    ("net/minecraft/util/Util", "getRegisteredName"),
    ("net/minecraft/util/debug/DebugSubscription", "toString"),
    ("net/minecraft/world/attribute/AttributeType", "toString"),
    (
        "net/minecraft/world/attribute/EnvironmentAttribute",
        "toString",
    ),
    ("net/minecraft/world/entity/Entity", "getEncodeId"),
    (
        "net/minecraft/world/entity/ai/memory/MemoryModuleType",
        "toString",
    ),
    ("net/minecraft/world/item/Item", "toString"),
    (
        "net/minecraft/world/level/block/entity/StructureBlockEntity",
        "getStructureName",
    ),
    (
        "net/minecraft/world/level/chunk/LevelChunk$BoundTickingBlockEntity",
        "getType",
    ),
    (
        "net/minecraft/world/level/block/entity/TickingBlockEntity",
        "getType",
    ),
    (
        "net/minecraft/world/level/chunk/status/ChunkStatus",
        "getName",
    ),
    (
        "net/minecraft/world/level/chunk/status/ChunkStatus",
        "toString",
    ),
    ("net/minecraft/world/level/gamerules/GameRule", "id"),
    ("net/minecraft/world/level/gamerules/GameRule", "toString"),
];

/// Whether `name` on `owner` returns an Identifier's own text.
fn exposes(owner: &str, name: &str, descriptor: &str) -> bool {
    if EXPOSURES.contains(&(owner, name)) {
        return true;
    }
    // `Holder`'s two default methods, on the interface or any of its classes.
    if matches!(name, "getRegisteredName" | "getRegisteredNameIfPresent")
        && (owner == HOLDER || owner.starts_with("net/minecraft/core/Holder$"))
    {
        return true;
    }
    // `Component.translationArg(Identifier)` is `Component.literal(id.toString())`: the literal's
    // `text()` is that String. Its other overloads don't take an Identifier.
    owner == "net/minecraft/network/chat/Component"
        && name == "translationArg"
        && descriptor.starts_with("(Lnet/minecraft/resources/Identifier;)")
}

impl Role {
    pub(super) fn of(kind: RouteKind, member: &MethodRef) -> Self {
        let (owner, name, descriptor) = (
            member.owner.as_str(),
            member.name.as_str(),
            member.descriptor.as_str(),
        );
        if !matches!(kind, RouteKind::Static | RouteKind::Virtual) {
            return Self::None;
        }
        if exposes(owner, name, descriptor) {
            return Self::Exposes;
        }
        if kind == RouteKind::Virtual && name == "toString" && descriptor == TEXT {
            return Self::ToString;
        }
        if owner == IDENTIFIER
            && FACTORIES.contains(&name)
            && descriptor.ends_with(")Lnet/minecraft/resources/Identifier;")
        {
            return Self::Factory;
        }
        Self::None
    }
}

/// The live Identifiers one factory call made and one Java object stands for (module docs), by
/// handle origin, each with the handle its text was first read through (none before that). An
/// entry leaves with its handle.
#[derive(Default)]
pub(super) struct Instances(HashMap<u64, Option<i64>>);

impl Instances {
    /// `value` left its handle, which stands for `now` (another Identifier with the same text is
    /// equal to `value`, so the origins decide).
    pub(super) fn released(&mut self, value: &Value, now: Option<&Value>) {
        if let Value::Host(h) = value
            && h.kind() == HostKind::Identifier
            && !matches!(now, Some(Value::Host(n)) if n.origin() == h.origin())
        {
            self.0.remove(&h.origin());
        }
    }

    /// Whether handle `id` is the one Java object of a recorded Identifier. After the first read
    /// another handle is a second object: the first was collected and its release hasn't run yet.
    fn reads(&mut self, origin: u64, id: i64) -> bool {
        let Some(reader) = self.0.get_mut(&origin) else {
            return false;
        };
        if *reader.get_or_insert(id) == id {
            return true;
        }
        self.0.remove(&origin);
        false
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.0.len()
    }
}

impl State {
    /// The bridge's answer to a call on `receiver` (its handle ID and value; none for a static
    /// call) that yields an Identifier's text, or `None` to go on to the host. Both entry points
    /// ask before any other answer path (module docs).
    pub(super) fn identifier_text_answer<'l>(
        &mut self,
        route: &Route,
        receiver: Option<(i64, &Value)>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let exposed = match route.identifier_role {
            Role::None | Role::Factory => return Ok(None),
            Role::Exposes => true,
            Role::ToString => {
                let Some((id, Value::Host(h))) = receiver else {
                    return Ok(None);
                };
                if h.kind() == HostKind::Identifier {
                    if self.backend.host().identifier_text() != IdentifierText::Cached
                        || !self.identifier_instances.reads(h.origin(), id)
                    {
                        // The host answers vanilla's text, or counts.
                        return Ok(None);
                    }
                    let text = h.key().to_owned();
                    self.backend.host_calls += 1;
                    return Ok(Some(Produced::Stored {
                        text,
                        receiver: id,
                        route: TEXT_ROUTE,
                    }));
                }
                // `Object.toString()` (or a supertype's) on an object whose own class exposes it.
                h.class()
                    .is_some_and(|class| exposes(class, "toString", TEXT))
            }
        };
        if !exposed || self.backend.host().identifier_text() == IdentifierText::Vanilla {
            return Ok(None);
        }
        // A placeholder receiver is refused by the ordinary path, which names the counted call.
        if receiver.is_some_and(|(_, value)| super::placeholder_call(value).is_some()) {
            return Ok(None);
        }
        self.backend
            .session()
            .enter()
            .record_unknown_host_call(&route.member)
            .map_err(super::native_fail)?;
        Ok(Some(Produced::Value(
            super::placeholder_value(&route.member),
            Arc::clone(&route.result),
        )))
    }

    /// Record a factory's new Identifier (module docs). An answer the bridge already wraps is not
    /// new, so what its text shares is not known: forget it.
    pub(super) fn note_identifier_factory(&mut self, route: &Route, answer: &Value) {
        if route.identifier_role != Role::Factory {
            return;
        }
        let Value::Host(h) = answer else { return };
        if h.kind() != HostKind::Identifier {
            return;
        }
        if self.handles.id(answer).is_some() {
            self.identifier_instances.0.remove(&h.origin());
        } else {
            self.identifier_instances.0.insert(h.origin(), None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn role(kind: RouteKind, owner: &str, name: &str, descriptor: &str) -> Role {
        Role::of(
            kind,
            &MethodRef {
                owner: owner.into(),
                name: name.into(),
                descriptor: descriptor.into(),
            },
        )
    }

    /// One object reads a recorded text; a second handle of the same origin, or one whose value
    /// left, does not.
    #[test]
    fn a_second_object_of_one_identifier_has_no_cache() {
        let id = Value::Host(horizon_native_java::HostRef::new(
            HostKind::Identifier,
            "decaf:probe",
        ));
        let Value::Host(h) = &id else { unreachable!() };
        let equal = Value::Host(horizon_native_java::HostRef::new(
            HostKind::Identifier,
            "decaf:probe",
        ));
        let mut instances = Instances::default();
        assert!(!instances.reads(h.origin(), 1));
        instances.0.insert(h.origin(), None);
        assert!(instances.reads(h.origin(), 1) && instances.reads(h.origin(), 1));
        // The handle is bound again to the same object: kept.
        instances.released(&id, Some(&id));
        assert!(instances.reads(h.origin(), 1));
        assert!(!instances.reads(h.origin(), 2));
        assert!(!instances.reads(h.origin(), 1));
        // The handle now stands for an equal, different Identifier.
        instances.0.insert(h.origin(), None);
        instances.released(&id, Some(&equal));
        assert!(!instances.reads(h.origin(), 1));
        assert_eq!(instances.len(), 0);
    }

    #[test]
    fn roles() {
        let id = "Lnet/minecraft/resources/Identifier;";
        let (st, vt) = (RouteKind::Static, RouteKind::Virtual);
        assert_eq!(role(vt, IDENTIFIER, "toString", TEXT), Role::ToString);
        assert_eq!(
            role(vt, "java/lang/Object", "toString", TEXT),
            Role::ToString
        );
        for (kind, name, params) in [
            (st, "parse", "(Ljava/lang/String;)"),
            (st, "read", "(Lcom/mojang/brigadier/StringReader;)"),
            (vt, "withPath", "(Ljava/util/function/UnaryOperator;)"),
        ] {
            assert_eq!(
                role(kind, IDENTIFIER, name, &format!("{params}{id}")),
                Role::Factory,
                "{name}"
            );
        }
        // A `DataResult`, a stored field and a key's own field are no factories.
        for (kind, owner, name, descriptor) in [
            (
                st,
                IDENTIFIER,
                "read",
                "(Ljava/lang/String;)Lcom/mojang/serialization/DataResult;",
            ),
            (vt, IDENTIFIER, "getPath", TEXT),
            (
                vt,
                "net/minecraft/resources/ResourceKey",
                "identifier",
                "()Lnet/minecraft/resources/Identifier;",
            ),
        ] {
            assert_eq!(role(kind, owner, name, descriptor), Role::None, "{name}");
        }
        for (kind, owner, name, descriptor) in [
            (vt, "net/minecraft/world/item/Item", "toString", TEXT),
            (
                vt,
                "net/minecraft/core/Holder$Reference",
                "getRegisteredName",
                TEXT,
            ),
            (
                st,
                "net/minecraft/network/chat/Component",
                "translationArg",
                "(Lnet/minecraft/resources/Identifier;)Lnet/minecraft/network/chat/Component;",
            ),
        ] {
            assert_eq!(role(kind, owner, name, descriptor), Role::Exposes, "{name}");
        }
        assert_eq!(
            role(
                st,
                "net/minecraft/network/chat/Component",
                "translationArg",
                "(Ljava/util/UUID;)Lnet/minecraft/network/chat/Component;"
            ),
            Role::None
        );
    }
}
