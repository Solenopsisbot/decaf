//! `new StructurePlaceSettings().setMirror(..).addProcessor(..).setIgnoreEntities(..)` in a mod's
//! code (Repurposed Structures' `NbtFeature` and `MinecartFeature`, in `<clinit>`).
//!
//! The host has no model of the settings. It counts the constructor and every setter, and what a
//! counted call returns is unknown, so the second call of the chain was refused. But 26.3's three
//! setters `return this` whatever they are given (`horizon-native-java`'s
//! `hotspot_api/place_settings.rs` has their bodies and asks about the launch's Mixins). So once
//! such a call has been counted, as before, the mod gets its own object back.
//!
//! Nothing here keeps what the call stored. Every read stays the host's, which counts it and
//! refuses the answer. That holds for the `boolean` getters too ([`flag`]): the neutral `false` of
//! a counted call would deny a counted `setIgnoreEntities(true)`.
//!
//! Only settings a mod's code made with `new` are the receiver, never a subclass of the mod's own,
//! which may override the setter, nor a counted call's answer. A call with a made-up argument keeps
//! its unknown answer.
use super::*;

const PLACE_SETTINGS: &str =
    "net/minecraft/world/level/levelgen/structure/templatesystem/StructurePlaceSettings";

/// Whether `r` is a member whose 26.3 body ends in `return this`, of those a mod was seen to chain.
fn returns_this(r: &MethodRef) -> bool {
    let Some(parameter) = r
        .descriptor
        .strip_suffix(PLACE_SETTINGS_RETURN)
        .filter(|_| r.owner == PLACE_SETTINGS)
    else {
        return false;
    };
    matches!(
        (r.name.as_str(), parameter),
        ("setMirror", "(Lnet/minecraft/world/level/block/Mirror;")
            | (
                "addProcessor",
                "(Lnet/minecraft/world/level/levelgen/structure/templatesystem/StructureProcessor;"
            )
            | ("setIgnoreEntities", "(Z")
    )
}

const PLACE_SETTINGS_RETURN: &str =
    ")Lnet/minecraft/world/level/levelgen/structure/templatesystem/StructurePlaceSettings;";

/// Whether `r` reads one of the settings' flags. A counted one has no answer.
pub(super) fn flag(r: &MethodRef) -> bool {
    r.owner == PLACE_SETTINGS && r.descriptor == "()Z"
}

impl State {
    /// Whether the counted call that gave `answer` returns its receiver in the game.
    pub(super) fn place_settings_returns_receiver(
        &mut self,
        route: &Route,
        receiver: Option<&Value>,
        args: &[Value],
        answer: &Value,
    ) -> bool {
        let r = &route.member;
        if route.kind != RouteKind::Virtual || !returns_this(r) {
            return false;
        }
        let Some(receiver) = receiver.filter(|value| {
            java_allocated(value)
                && matches!(value, Value::Host(h) if h.class() == Some(PLACE_SETTINGS))
        }) else {
            return false;
        };
        !self.backend.host_only
            && self.facts.pinned_fabric_surface()
            && self.routes.uses_facts(&self.facts)
            && self
                .handles
                .id(receiver)
                .is_some_and(|id| self.handles.java_origin(id))
            && args.len() == 1
            && args.iter().all(|arg| placeholder_call(arg).is_none())
            // The answer is this very call's, so the call was counted.
            && placeholder_call(answer)
                .is_some_and(|call| call == format!("{}#{}{}", r.owner, r.name, r.descriptor))
            && self.backend.model_context().place_settings_open()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    #[test]
    fn only_the_three_read_setters_return_their_receiver() {
        const PROCESSOR: &str =
            "(Lnet/minecraft/world/level/levelgen/structure/templatesystem/StructureProcessor;";
        for (name, parameter) in [
            ("setMirror", "(Lnet/minecraft/world/level/block/Mirror;"),
            ("addProcessor", PROCESSOR),
            ("setIgnoreEntities", "(Z"),
        ] {
            let descriptor = format!("{parameter}{PLACE_SETTINGS_RETURN}");
            assert!(
                returns_this(&r(PLACE_SETTINGS, name, &descriptor)),
                "{name}"
            );
            assert!(!returns_this(&r("demo/Mine", name, &descriptor)), "{name}");
            let void = format!("{parameter})V");
            assert!(!returns_this(&r(PLACE_SETTINGS, name, &void)), "{name}");
        }
        for (name, parameter) in [
            ("copy", "("),
            ("clearProcessors", "("),
            ("popProcessor", PROCESSOR),
            ("setRotation", "(Lnet/minecraft/world/level/block/Rotation;"),
            ("setKnownShape", "(Z"),
        ] {
            let descriptor = format!("{parameter}{PLACE_SETTINGS_RETURN}");
            assert!(
                !returns_this(&r(PLACE_SETTINGS, name, &descriptor)),
                "{name}"
            );
        }
    }

    #[test]
    fn a_flag_is_a_boolean_getter_of_the_settings() {
        assert!(flag(&r(PLACE_SETTINGS, "isIgnoreEntities", "()Z")));
        assert!(!flag(&r(PLACE_SETTINGS, "<init>", "()V")));
        assert!(!flag(&r("demo/Mine", "isIgnoreEntities", "()Z")));
    }
}
