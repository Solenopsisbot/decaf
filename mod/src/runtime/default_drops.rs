//! `BlockBehaviour$Properties.drops`, read by a mod (Core Lib keeps it in its own block classes).
//!
//! MC 26.3 (javap): the constructor stores a lambda that captures nothing, so its one call site
//! gives one object for the whole run, and only `noLootTable`, `overrideLootTable` and
//! `ofFullCopy` store the field again (`ofLegacyCopy` does not). A builder whose settings are all
//! tracked and that saw none of the three still holds that object ([`StdHost::default_drops`]).
//!
//! The object's class is a hidden lambda class, so only its interface is known and `getClass()`,
//! `toString()` and `hashCode()` are counted. `get` is counted too.

use super::*;

pub(crate) const DEPENDANT_NAME: &str = "net/minecraft/resources/DependantName";
const DROPS: (&str, &str) = ("drops", "Lnet/minecraft/resources/DependantName;");

pub(crate) fn declared_types(_: &str) -> &'static [&'static str] {
    &[DEPENDANT_NAME]
}

impl StdHost {
    /// The constructor's `drops`, read from `receiver`, while the builder must still hold it.
    pub(crate) fn default_drops(&self, receiver: &Value, r: &MethodRef) -> Option<Value> {
        if r.owner != BLOCK_PROPERTIES_CLASS
            || r.name != DROPS.0
            || r.descriptor.strip_prefix(':').unwrap_or(&r.descriptor) != DROPS.1
        {
            return None;
        }
        self.block_drops(receiver)
    }

    /// [`Self::default_drops`] of `builder`, a `BlockBehaviour$Properties`, without its member.
    pub fn block_drops(&self, builder: &Value) -> Option<Value> {
        let row = self.block_property_builders.get(expect_ref(builder)?)?;
        let stored =
            uncarried::block_setting("noLootTable") | uncarried::block_setting("overrideLootTable");
        // No setting has this facet, so no known write clears what an unknown call marked.
        let made = row.block_factory?.get();
        let init = MethodRef {
            owner: BLOCK_PROPERTIES_CLASS.into(),
            name: "<init>".into(),
            descriptor: "()V".into(),
        };
        (!row.unknown(facet::DROPS)
            && row.uncarried() & stored == 0
            && !row.drops_copied
            // A counted access of a builder's field may have been a store into this one.
            && made > self.block_properties_exposed_at
            && self.game_builder_exact(&init)
            && self.game_field_never_stored(BLOCK_PROPERTIES_CLASS, DROPS.0, DROPS.1)
            && self.game_member_untouched(
                BLOCK_PROPERTIES_CLASS,
                "noLootTable/overrideLootTable",
                &|m| {
                    m.summary
                        .members
                        .iter()
                        .find(|member| {
                            member.effects.may_call("noLootTable")
                                || member.effects.may_call("overrideLootTable")
                        })
                        .map(|member| format!("{} may call loot-table setter", member.name))
                },
            ))
        .then(|| Value::Host(HostRef::new(HostKind::DefaultDrops, "")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DESC: &str = "Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;";

    fn member(name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: BLOCK_PROPERTIES_CLASS.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    fn made(host: &mut StdHost) -> Value {
        host.invoke(&member("of", &format!("(){DESC}")), &[])
            .unwrap()
    }

    fn set(host: &mut StdHost, builder: &Value, name: &str, params: &str, args: &[Value]) {
        host.invoke_instance(&member(name, &format!("({params}){DESC}")), builder, args)
            .unwrap();
    }

    fn drops(host: &mut StdHost, builder: &Value) -> (Value, usize) {
        let before = host.unknown_host_call_count();
        let value = host.get_field(builder, &member(DROPS.0, DROPS.1)).unwrap();
        (value, host.unknown_host_call_count() - before)
    }

    fn answered(host: &mut StdHost, builder: &Value) -> bool {
        match drops(host, builder) {
            (Value::Host(handle), 0) => handle.kind() == HostKind::DefaultDrops,
            (_, counted) => {
                assert_eq!(counted, 1, "a read that is not answered is counted");
                false
            }
        }
    }

    #[test]
    fn a_plain_builder_holds_the_constructors_one_object() {
        let mut host = StdHost::new();
        let (first, second) = (made(&mut host), made(&mut host));
        set(&mut host, &second, "strength", "F", &[Value::Float(2.0)]);
        set(&mut host, &second, "noOcclusion", "", &[]);
        let (Value::Host(a), 0) = drops(&mut host, &first) else {
            panic!("the first read is not answered");
        };
        let (Value::Host(b), 0) = drops(&mut host, &second) else {
            panic!("the second read is not answered");
        };
        assert_eq!(a.same_object(&b), Some(true));
        assert_eq!(a.class(), None, "a hidden class has no name to give");
        assert_eq!(a.declared_types(), [DEPENDANT_NAME]);
    }

    #[test]
    fn a_builder_that_may_hold_another_function_is_counted() {
        let mut host = StdHost::new();
        let builder = made(&mut host);
        set(&mut host, &builder, "noLootTable", "", &[]);
        assert!(!answered(&mut host, &builder));

        let mut host = StdHost::new();
        let builder = made(&mut host);
        let empty = Value::Host(HostRef::new(HostKind::Optional, ""));
        set(
            &mut host,
            &builder,
            "overrideLootTable",
            "Ljava/util/Optional;",
            &[empty],
        );
        assert!(!answered(&mut host, &builder));

        // `ofFullCopy` takes the source's function; `ofLegacyCopy` leaves the constructor's.
        for (factory, kept) in [("ofFullCopy", false), ("ofLegacyCopy", true)] {
            let mut host = StdHost::new();
            let r = member(
                factory,
                &format!("(Lnet/minecraft/world/level/block/state/BlockBehaviour;){DESC}"),
            );
            let block = crate::runtime::game_object::server_value("game/block/minecraft:stone".into());
            let copy = host.invoke(&r, &[block]).unwrap();
            assert_eq!(answered(&mut host, &copy), kept, "{factory}");
        }
    }

    #[test]
    fn a_setter_the_host_does_not_know_stays_unknown_after_known_ones() {
        let mut host = StdHost::new();
        let builder = made(&mut host);
        host.counted_call_reached(&builder);
        set(&mut host, &builder, "strength", "F", &[Value::Float(2.0)]);
        set(&mut host, &builder, "friction", "F", &[Value::Float(0.5)]);
        assert!(!answered(&mut host, &builder));
    }

    #[test]
    fn a_counted_field_access_spoils_the_builders_made_before_it() {
        let mut host = StdHost::new();
        let before = made(&mut host);
        host.record_counted_host_call(&member("drops", DROPS.1));
        assert!(!answered(&mut host, &before));
        let after = made(&mut host);
        assert!(answered(&mut host, &after));
    }

    #[test]
    fn a_mixin_that_may_store_the_field_counts_it() {
        let mut host = StdHost::new();
        let builder = made(&mut host);
        host.install_game_mixins(crate::runtime::GameMixins::Pending);
        assert!(!answered(&mut host, &builder));
    }
}
