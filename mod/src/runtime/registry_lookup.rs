//! Registry lookup calls used while a mod resolves its registry by key.

use crate::runtime::{MethodRef, NativeError, StdHost, Value, host_ids, host_registry};

/// See [`StdHost::install_unrun_root_entries`].
#[derive(Debug, Clone)]
pub(crate) struct UnrunRootEntry {
    id: String,
    /// Something was registered into it before the mod's initializer built it in this session.
    written_before_build: bool,
}

/// See [`StdHost::lose_registry_order`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryOrderLost {
    /// How many registrations this session had recorded by then.
    pub row: usize,
    /// The code that did not run at the game's own time.
    pub cause: MethodRef,
    /// How many simple registries there were when the bootstrap ended, if it did.
    simple_until: Option<usize>,
}

impl StdHost {
    /// `cause`, a callback inside the game's bootstrap, did not run at its own time. It may have
    /// registered into any registry, a mod's own one included, so from here on the rows recorded
    /// are not known to be all of a registry's, nor where they stand in it: every walk is counted.
    /// The first cause stays. See [`Self::end_registry_order_loss`] for the exception.
    pub fn lose_registry_order(&mut self, cause: &MethodRef) {
        let row = self.registrations.len();
        self.registry_order_lost
            .get_or_insert_with(|| RegistryOrderLost {
                row,
                cause: cause.clone(),
                simple_until: None,
            });
        self.note_unseen_registrar(cause, true);
    }

    /// The game's bootstrap is over: no callback inside it runs any more, so none added to a
    /// registry that a mod makes from here on. A later call changes nothing.
    pub fn end_registry_order_loss(&mut self) {
        let simple = self.simple_registries.len();
        if let Some(lost) = &mut self.registry_order_lost {
            lost.simple_until.get_or_insert(simple);
        }
    }

    /// Whether a counted callback may have registered into the registry `id`.
    pub fn registry_order_lost_in(&self, id: &str) -> bool {
        self.registry_order_lost.as_ref().is_some_and(|lost| {
            let made = self
                .simple_registries
                .iter()
                .position(|row| host_registry::registry_id(&row.registry) == Some(id));
            made.is_none_or(|made| lost.simple_until.is_none_or(|until| made < until))
        })
    }

    /// From where on no registry's order is known, if so.
    pub fn registry_order_lost(&self) -> Option<&RegistryOrderLost> {
        self.registry_order_lost.as_ref()
    }

    /// Only installed from the verified Fabric <clinit> plan. These
    /// registries have known identity, but their contents are not assumed.
    pub fn install_root_additions(&mut self, ids: &[&str]) {
        self.root_additions = ids.iter().map(|id| (*id).to_owned()).collect();
    }

    /// Name root entries that a `BuiltInRegistries.<clinit>` callback adds, as (mixin, handler,
    /// registry id), for a launch whose exact selection was reviewed. A row is kept only when the
    /// bootstrap pass selected that callback and left it unrun (`bootstrap_callbacks_left`).
    /// The game has the entry before any entrypoint, but this session never saw it built.
    ///
    /// This proves the entry and the class of its registry, nothing else: not its contents, not
    /// where it stands in a root walk, and not that any other id is absent.
    pub fn install_unrun_root_entries(&mut self, rows: &[(&str, &str, &str)]) {
        self.unrun_root_entries = rows
            .iter()
            .filter(|(mixin, handler, _)| {
                self.bootstrap_callbacks_left.iter().any(|plan| {
                    plan.target.owner == "net/minecraft/core/registries/BuiltInRegistries"
                        && plan.target.name == "<clinit>"
                        && plan.at == "RETURN"
                        && plan.callback.owner == *mixin
                        && plan.callback.name == *handler
                })
            })
            .map(|(_, _, id)| UnrunRootEntry {
                id: (*id).to_owned(),
                written_before_build: false,
            })
            .collect();
    }

    pub(crate) fn is_unrun_root_entry(&self, id: &str) -> bool {
        self.unrun_root_entries.iter().any(|entry| entry.id == id)
    }

    /// The mod's own initializer builds the registry `id` now, later than the game did. An entry
    /// already written here came after the initializer's own entries in the game.
    pub(crate) fn note_late_root_build(&mut self, id: &str) {
        let written = self.registrations.iter().any(|row| row.registry == id);
        if let Some(entry) = self.unrun_root_entries.iter_mut().find(|e| e.id == id) {
            entry.written_before_build |= written;
        }
    }

    /// Whether the rows recorded for `id` are all of its entries, in the game's order.
    pub(crate) fn jar_registry_walk_exact(&self, id: &str) -> bool {
        self.jar_registries.contains(id)
            && self.registry_order_lost.is_none()
            && !self
                .unrun_root_entries
                .iter()
                .any(|entry| entry.id == id && entry.written_before_build)
    }

    /// Whether `r` is `Registry.keySet()`, named through any class or interface that has it.
    pub fn registry_key_set(r: &MethodRef) -> bool {
        r.name == "keySet"
            && r.descriptor == "()Ljava/util/Set;"
            && matches!(
                r.owner.as_str(),
                "net/minecraft/core/Registry"
                    | "net/minecraft/core/WritableRegistry"
                    | "net/minecraft/core/DefaultedRegistry"
                    | "net/minecraft/core/MappedRegistry"
                    | "net/minecraft/core/DefaultedMappedRegistry"
            )
    }

    /// The object registered under `id` in the vanilla built-in `registry`, when this session
    /// recorded one registration of that id and the object is surely in no other row of the
    /// registry. 26.3's `MappedRegistry.register` throws before it writes for an id or an object it
    /// already has, so any other row may be of a call that failed.
    ///
    /// `None` proves nothing: vanilla's own entries have no row. The caller has to know that the
    /// object is not one of vanilla's.
    pub fn sole_built_in_entry(&self, registry: &Value, id: &Value) -> Option<&Value> {
        let name = host_registry::registry_id(registry)?;
        if host_registry::is_root_registry(registry)
            || !crate::runtime::vanilla_registries::is_built_in(name)
            || *registry != host_registry::registry(name)
            || self.jar_registries.contains(name)
        {
            return None;
        }
        let id = host_ids::identifier_key(id)?;
        let rows = || {
            self.registrations
                .iter()
                .filter(move |row| row.registry == name)
        };
        let mut found = rows().filter(|row| row.id == id);
        let entry = found.next()?;
        if found.next().is_some() || matches!(entry.value, Value::Ref(None)) {
            return None;
        }
        rows()
            .filter(|row| row.id != id)
            .all(|row| crate::runtime::same_java_object(&row.value, &entry.value) == Some(false))
            .then_some(&entry.value)
    }

    pub fn is_registry_root(value: &Value) -> bool {
        host_registry::is_root_registry(value)
    }

    /// Before any subsequent root writes, byId agrees with bootstrap
    /// order. Never substitute the alphabetical field table or a set of
    /// registry ids for that walk.
    pub fn initial_registry_values(&self, root: &Value) -> Option<Vec<Value>> {
        use crate::runtime::vanilla_registries::{ROOT_ORDER, registry_id};
        if !host_registry::is_root_registry(root)
            || !self.jar_registries.is_empty()
            || !self.simple_registries.is_empty()
            // Their place in the walk is not known.
            || !self.unrun_root_entries.is_empty()
            || self.registry_order_lost.is_some()
            || self
                .registrations
                .iter()
                .any(|r| r.registry == "minecraft:root")
        {
            return None;
        }
        let mut values = ROOT_ORDER
            .iter()
            .map(|field| {
                registry_id("net/minecraft/core/registries/BuiltInRegistries", field)
                    .map(host_registry::registry)
            })
            .collect::<Option<Vec<_>>>()?;
        values.extend(
            self.root_additions
                .iter()
                .map(|id| host_registry::built_registry(host_registry::MAPPED, id)),
        );
        Some(values)
    }
}

pub(crate) fn instance_call(
    host: &mut StdHost,
    r: &MethodRef,
    receiver: &Value,
    args: &[Value],
) -> Option<Result<Value, NativeError>> {
    if !host_registry::is_root_registry(receiver) {
        if r.name == "getOptional"
            && r.descriptor == "(Lnet/minecraft/resources/ResourceKey;)Ljava/util/Optional;"
            && crate::runtime::registry_contents::is_registry_owner(&r.owner)
            && host_registry::registry_id(receiver).is_none()
        {
            return Some(host.unknown_host_call(r));
        }
        return None;
    }
    // The root itself isn't an entry. Its retained key is not captured
    // in the static Registries table, so we cannot preserve its identity.
    if r.name == "key" && r.descriptor == "()Lnet/minecraft/resources/ResourceKey;" {
        return Some(host.unknown_host_call(r));
    }
    // Only positive lookups in the captured built-in table. Registries.X
    // also names data-driven registries. Neither table establishes absence
    // of other registrations or the order of a root walk.
    let (optional, keyed) = match (r.name.as_str(), r.descriptor.as_str()) {
        ("getOptional", "(Lnet/minecraft/resources/ResourceKey;)Ljava/util/Optional;") => {
            (true, true)
        }
        ("getOptional", "(Lnet/minecraft/resources/Identifier;)Ljava/util/Optional;") => {
            (true, false)
        }
        ("getValue", "(Lnet/minecraft/resources/ResourceKey;)Ljava/lang/Object;") => (false, true),
        ("getValue", "(Lnet/minecraft/resources/Identifier;)Ljava/lang/Object;") => (false, false),
        _ => return None,
    };
    let [arg] = args else {
        return Some(host.unknown_host_call(r));
    };
    if !matches!(
        r.owner.as_str(),
        "net/minecraft/core/Registry"
            | "net/minecraft/core/WritableRegistry"
            | "net/minecraft/core/MappedRegistry"
    ) || keyed != host_ids::is_resource_key(arg)
    {
        return Some(host.unknown_host_call(r));
    }
    let Some(id) = host_ids::named_id(arg) else {
        return Some(host.unknown_host_call(r));
    };
    if host
        .observed_registry_entry("minecraft:root", &id)
        .is_some()
    {
        return Some(host.unknown_host_call(r));
    }
    let registry = if crate::runtime::vanilla_registries::is_built_in(&id) {
        host_registry::registry(&id)
    } else if host.root_additions.contains(&id) || host.is_unrun_root_entry(&id) {
        host_registry::built_registry(host_registry::MAPPED, &id)
    } else if let Some(entry) = host.simple_registry(&id) {
        if keyed && entry.key != *arg {
            return Some(host.unknown_host_call(r));
        }
        entry.registry.clone()
    } else {
        return Some(host.unknown_host_call(r));
    };
    Some(Ok(if optional {
        crate::runtime::host_optional::optional_wrap(registry)
    } else {
        registry
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::Host;

    #[test]
    fn initial_root_appends_verified_additions_in_order_and_rejects_later_growth() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let root = host_registry::root_registry();
        let vanilla = host.initial_registry_values(&root).unwrap();
        assert_eq!(vanilla.len(), 95);
        assert!(
            host.initial_registry_values(&host_registry::built_registry(
                host_registry::MAPPED,
                "minecraft:root"
            ))
            .is_none()
        );
        host.install_root_additions(&["repurposed_structures:json_conditions"]);
        let values = host.initial_registry_values(&root).unwrap();
        assert_eq!(values[..95], vanilla);
        assert_eq!(values.len(), 96);
        let lookup = MethodRef {
            owner: "net/minecraft/core/Registry".into(),
            name: "getValue".into(),
            descriptor: "(Lnet/minecraft/resources/Identifier;)Ljava/lang/Object;".into(),
        };
        let id = host_ids::identifier_of_text("repurposed_structures:json_conditions");
        assert_eq!(
            host.invoke_linked_instance(&lookup, &root, &[id]).unwrap(),
            values[95]
        );
        host.jar_registries.insert("example:later".to_owned());
        assert!(host.initial_registry_values(&root).is_none());
    }

    #[test]
    fn only_a_sole_recorded_entry_of_a_built_in_registry_is_known() {
        use crate::runtime::vanilla_registries::registry_id;
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let built_in = |field| {
            host_registry::registry(
                registry_id("net/minecraft/core/registries/BuiltInRegistries", field).unwrap(),
            )
        };
        let (items, sounds) = (built_in("ITEM"), built_in("SOUND_EVENT"));
        let id = host_ids::identifier_of_text;
        let known = |host: &StdHost, registry: &Value, text: &str| {
            host.sole_built_in_entry(registry, &id(text)).cloned()
        };
        assert_eq!(known(&host, &sounds, "demo:one"), None);
        let one = crate::runtime::callback_marker::test_token("one");
        let two = crate::runtime::callback_marker::test_token("two");
        host.record_observed_registry("minecraft:sound_event", "demo:one".into(), one.clone());
        host.record_observed_registry("minecraft:sound_event", "demo:two".into(), two);
        assert_eq!(known(&host, &sounds, "demo:one"), Some(one.clone()));
        assert!(known(&host, &sounds, "demo:two").is_some());

        // Neither an id nobody was seen to register, nor vanilla's own, nor another registry's.
        assert_eq!(known(&host, &sounds, "demo:three"), None);
        assert_eq!(known(&host, &items, "minecraft:stone"), None);
        assert_eq!(known(&host, &items, "demo:one"), None);
        // Only an identifier names an entry, and only in a built-in registry.
        for key in [
            Value::Ref(None),
            Value::Ref(Some("demo:one".into())),
            host_ids::resource_key_named("minecraft:sound_event", "demo:one"),
        ] {
            assert_eq!(host.sole_built_in_entry(&sounds, &key), None, "{key:?}");
        }
        for registry in [
            host_registry::root_registry(),
            host_registry::built_registry(host_registry::MAPPED, "demo:custom"),
            one,
        ] {
            host.registrations.push(crate::runtime::RegistryEntry {
                registry: "demo:custom".into(),
                id: "demo:one".into(),
                value: crate::runtime::callback_marker::test_token("custom"),
                declaration: None,
            });
            assert_eq!(known(&host, &registry, "demo:one"), None, "{registry:?}");
        }

        let mut push = |id: &str, value: Value| {
            host.registrations.push(crate::runtime::RegistryEntry {
                registry: "minecraft:sound_event".into(),
                id: id.into(),
                value,
                declaration: None,
            });
        };
        // The second registration of an id throws, and so does the second of an object: which of
        // the two ids went in is not known.
        push("demo:two", crate::runtime::callback_marker::test_token("again"));
        let shared = crate::runtime::callback_marker::test_token("shared");
        push("demo:first", shared.clone());
        push("demo:second", shared);
        push("demo:null", Value::Ref(None));
        for text in ["demo:two", "demo:first", "demo:second", "demo:null"] {
            assert_eq!(known(&host, &sounds, text), None, "{text}");
        }
        assert!(known(&host, &sounds, "demo:one").is_some());

        // A registry a jar made under that id is not the game's.
        host.jar_registries.insert("minecraft:sound_event".into());
        assert_eq!(known(&host, &sounds, "demo:one"), None);
        assert_eq!(host.unknown_host_call_count(), 0);
    }

    /// A counted callback may have registered anything, so no read of a registry's content is exact
    /// after it: neither a walk, a count or a raw id, nor that an entry is absent.
    #[test]
    fn every_read_of_a_registrys_content_is_counted_after_a_counted_callback() {
        const REGISTRY: &str = "net/minecraft/core/Registry";
        const OWN: &str = "demo:own";
        let absent = || host_ids::identifier_of_text("demo:absent");
        let some = || crate::runtime::callback_marker::test_token("some");
        let reads: Vec<(&str, &str, Vec<Value>)> = vec![
            (
                "containsKey",
                "(Lnet/minecraft/resources/Identifier;)Z",
                vec![absent()],
            ),
            (
                "getValue",
                "(Lnet/minecraft/resources/Identifier;)Ljava/lang/Object;",
                vec![absent()],
            ),
            (
                "getOptional",
                "(Lnet/minecraft/resources/Identifier;)Ljava/util/Optional;",
                vec![absent()],
            ),
            (
                "get",
                "(Lnet/minecraft/resources/Identifier;)Ljava/util/Optional;",
                vec![absent()],
            ),
            (
                "getKey",
                "(Ljava/lang/Object;)Lnet/minecraft/resources/Identifier;",
                vec![some()],
            ),
            ("getId", "(Ljava/lang/Object;)I", vec![some()]),
            ("byId", "(I)Ljava/lang/Object;", vec![Value::Int(0)]),
            ("size", "()I", vec![]),
            ("iterator", "()Ljava/util/Iterator;", vec![]),
            ("stream", "()Ljava/util/stream/Stream;", vec![]),
            ("listElements", "()Ljava/util/stream/Stream;", vec![]),
            ("getTags", "()Ljava/util/stream/Stream;", vec![]),
            ("keySet", "()Ljava/util/Set;", vec![]),
            ("registryKeySet", "()Ljava/util/Set;", vec![]),
            ("entrySet", "()Ljava/util/Set;", vec![]),
            ("getAny", "()Ljava/util/Optional;", vec![]),
            (
                "getRandom",
                "(Lnet/minecraft/util/RandomSource;)Ljava/util/Optional;",
                vec![Value::Ref(None)],
            ),
            ("asHolderIdMap", "()Lnet/minecraft/core/IdMap;", vec![]),
        ];
        let launch = |counted: bool| {
            let mut host = StdHost::new().with_real_fabric_selection();
            let marker = crate::runtime::callback_marker::test_token("registry");
            let simple = host
                .register_simple_registry(&host_ids::registry_key_of("demo:simple"), &marker)
                .unwrap();
            host.jar_registries.insert(OWN.to_owned());
            if counted {
                host.count_bootstrap_callback(&crate::runtime::MixinInjectionPlan::inject_at_return(
                    call(REGISTRY, "<clinit>", "()V"),
                    call("demo/mixin/Boot", "boot", "()V"),
                ));
                host.end_registry_order_loss();
            }
            let registries = [
                simple,
                host_registry::built_registry(host_registry::MAPPED, OWN),
                host_registry::registry(
                    crate::runtime::vanilla_registries::registry_id(
                        "net/minecraft/core/registries/BuiltInRegistries",
                        "SOUND_EVENT",
                    )
                    .unwrap(),
                ),
                host_registry::root_registry(),
            ];
            (host, registries)
        };
        let exact = |host: &mut StdHost, registry: &Value, read: &(&str, &str, Vec<Value>)| {
            let before = host.unknown_host_call_count();
            let answer =
                host.invoke_linked_instance(&call(REGISTRY, read.0, read.1), registry, &read.2);
            answer.is_ok() && host.unknown_host_call_count() == before
        };
        let mut wrong = Vec::new();
        for read in &reads {
            let (mut host, registries) = launch(true);
            for (at, registry) in registries.iter().enumerate() {
                if exact(&mut host, registry, read) {
                    wrong.push((at, read.0, read.1));
                }
            }
        }
        assert_eq!(wrong, []);
        // These two tell something without the callback, so the callback is what counts them. The
        // other reads are counted either way.
        let (mut host, registries) = launch(false);
        assert!(exact(&mut host, &registries[0], &reads[0]), "containsKey");
        for registry in &registries[..2] {
            assert!(exact(&mut host, registry, &reads[8]), "iterator");
        }
    }

    #[test]
    fn only_the_registrys_own_key_set_is_one() {
        let set = "()Ljava/util/Set;";
        for owner in ["Registry", "MappedRegistry", "DefaultedMappedRegistry"] {
            let owner = format!("net/minecraft/core/{owner}");
            assert!(StdHost::registry_key_set(&call(&owner, "keySet", set)));
            assert!(!StdHost::registry_key_set(&call(
                &owner,
                "registryKeySet",
                set
            )));
            assert!(!StdHost::registry_key_set(&call(&owner, "keySet", "()V")));
        }
        assert!(!StdHost::registry_key_set(&call(
            "java/util/Map",
            "keySet",
            set
        )));
    }

    const CONDITIONS: &str = "repurposed_structures:json_conditions";
    const MIXIN: &str =
        "com/telepathicgrunt/repurposedstructures/mixins/resources/BuiltInRegistriesMixin";
    const HANDLER: &str = "repurposedstructures_initCustomRegistries";
    const BUILDER: &str = "net/fabricmc/fabric/api/event/registry/FabricRegistryBuilder";

    fn call(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    /// A host whose bootstrap pass left `handler` unrun, as the client's does.
    fn left_host(target: &str, handler: &str) -> StdHost {
        let mut host = StdHost::new()
            .with_real_fabric_selection()
            .with_strict_unknown_host_calls();
        host.bootstrap_callbacks_left
            .push(crate::runtime::MixinInjectionPlan::inject_at_return(
                call(target, "<clinit>", ""),
                call(
                    MIXIN,
                    handler,
                    "(Lorg/spongepowered/asm/mixin/injection/callback/CallbackInfo;)V",
                ),
            ));
        host.install_unrun_root_entries(&[(MIXIN, HANDLER, CONDITIONS)]);
        host
    }

    fn optional(host: &mut StdHost, id: &str) -> Result<Value, NativeError> {
        host.invoke_linked_instance(
            &call(
                "net/minecraft/core/Registry",
                "getOptional",
                "(Lnet/minecraft/resources/Identifier;)Ljava/util/Optional;",
            ),
            &host_registry::root_registry(),
            &[host_ids::identifier_of_text(id)],
        )
    }

    fn register(host: &mut StdHost, registry: &Value, id: &str) {
        let value = crate::runtime::callback_marker::test_token(id);
        host.invoke(
            &call(
                "net/minecraft/core/Registry",
                "register",
                "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Ljava/lang/Object;",
            ),
            &[registry.clone(), host_ids::identifier_of_text(id), value],
        )
        .unwrap();
    }

    /// RSConditionsRegistry's own initializer: `create(key).buildAndRegister()`.
    fn build(host: &mut StdHost) -> Result<Value, NativeError> {
        let builder = host.invoke(
            &call(
                BUILDER,
                "create",
                &format!("(Lnet/minecraft/resources/ResourceKey;)L{BUILDER};"),
            ),
            &[host_ids::registry_key_of(CONDITIONS)],
        )?;
        host.invoke_instance(
            &call(
                BUILDER,
                "buildAndRegister",
                "()Lnet/minecraft/core/WritableRegistry;",
            ),
            &builder,
            &[],
        )
    }

    fn walk(host: &mut StdHost, registry: &Value) -> Result<Value, NativeError> {
        host.invoke_instance(
            &call(
                "net/minecraft/core/Registry",
                "iterator",
                "()Ljava/util/Iterator;",
            ),
            registry,
            &[],
        )
    }

    /// Waystones 26.3.0.4 `RepurposedStructuresIntegration.<init>`: look the registry up in the
    /// root and register `waystones:config` into it.
    #[test]
    fn an_unrun_root_entry_answers_its_lookup_and_nothing_else() {
        const TARGET: &str = "net/minecraft/core/registries/BuiltInRegistries";
        let mut host = left_host(TARGET, HANDLER);
        let found = optional(&mut host, CONDITIONS).unwrap();
        let registry = crate::runtime::host_optional::optional_present(&found).unwrap();
        assert_eq!(
            registry,
            host_registry::built_registry(host_registry::MAPPED, CONDITIONS)
        );
        let Value::Host(handle) = &registry else {
            panic!()
        };
        assert!(host.is_strongly_reachable_handle(handle));
        register(&mut host, &registry, "waystones:config");
        assert!(
            host.observed_registry_entry(CONDITIONS, "waystones:config")
                .is_some()
        );
        assert_eq!(host.unknown_host_call_count(), 0);

        // No other id is known, present or absent. Nor are the contents or the root's order.
        for id in ["moogs_structures:json_conditions", "custom:example"] {
            assert!(matches!(
                optional(&mut host, id),
                Err(NativeError::UnknownHostCall(_))
            ));
        }
        assert!(walk(&mut host, &registry).is_err());
        assert_eq!(host.unknown_host_call_count(), 3);
        assert!(
            host.initial_registry_values(&host_registry::root_registry())
                .is_none()
        );
        // The root has the id, so registerSimple would throw.
        assert!(
            host.install_simple_registry(
                &host_ids::registry_key_of(CONDITIONS),
                &crate::runtime::callback_marker::test_token("bootstrap"),
                std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)),
            )
            .is_none()
        );

        // Without this very callback in the pass's list the lookup stays counted.
        for (target, handler) in [
            (TARGET, "other"),
            ("net/minecraft/core/registries/Registries", HANDLER),
        ] {
            let mut host = left_host(target, handler);
            assert!(matches!(
                optional(&mut host, CONDITIONS),
                Err(NativeError::UnknownHostCall(_))
            ));
        }
    }

    /// The mod's initializer may still run later. It builds the registry the lookup answered,
    /// once, and the walk is exact only when nothing was written before.
    #[test]
    fn a_late_build_of_an_unrun_root_entry_keeps_its_identity() {
        for early in [false, true] {
            let mut host = left_host("net/minecraft/core/registries/BuiltInRegistries", HANDLER);
            let found = optional(&mut host, CONDITIONS).unwrap();
            let registry = crate::runtime::host_optional::optional_present(&found).unwrap();
            if early {
                register(&mut host, &registry, "waystones:config");
            }
            assert_eq!(build(&mut host).unwrap(), registry);
            register(&mut host, &registry, "repurposed_structures:always_true");
            assert_eq!(optional(&mut host, CONDITIONS).unwrap(), found);
            assert_eq!(host.unknown_host_call_count(), 0);
            assert_eq!(walk(&mut host, &registry).is_err(), early);
            assert!(build(&mut host).is_err());
        }
    }

    #[test]
    fn root_and_same_named_jar_registry_do_not_share_entries() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let method = |name: &str, descriptor: &str| MethodRef {
            owner: "net/minecraft/core/Registry".into(),
            name: name.into(),
            descriptor: descriptor.into(),
        };
        let root = host_registry::root_registry();
        let custom = host_registry::built_registry(host_registry::MAPPED, "minecraft:root");
        let id = host_ids::identifier_of_text("demo:example");
        let key = host_ids::registry_key_of("demo:example");
        let value = host_registry::registry("minecraft:item");
        let register = method(
            "register",
            "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Ljava/lang/Object;",
        );
        let for_holder = method(
            "registerForHolder",
            "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Lnet/minecraft/core/Holder$Reference;",
        );
        for write in [&register, &for_holder] {
            assert!(matches!(
                host.invoke(write, &[root.clone(), id.clone(), value.clone()]),
                Err(NativeError::UnknownHostCall(_))
            ));
        }
        assert!(host.registrations().is_empty());
        host.invoke(&register, &[custom.clone(), id.clone(), value.clone()])
            .unwrap();
        let contains = method("containsKey", "(Lnet/minecraft/resources/Identifier;)Z");
        assert_eq!(
            host.invoke_linked_instance(&contains, &custom, std::slice::from_ref(&id))
                .unwrap(),
            Value::Int(1)
        );
        assert!(matches!(
            host.invoke_linked_instance(&contains, &root, std::slice::from_ref(&id)),
            Err(NativeError::UnknownHostCall(_))
        ));
        for (read, arg) in [
            (
                method(
                    "get",
                    "(Lnet/minecraft/resources/Identifier;)Ljava/util/Optional;",
                ),
                id,
            ),
            (
                method(
                    "getValueOrThrow",
                    "(Lnet/minecraft/resources/ResourceKey;)Ljava/lang/Object;",
                ),
                key,
            ),
            (
                method(
                    "getKey",
                    "(Ljava/lang/Object;)Lnet/minecraft/resources/Identifier;",
                ),
                value.clone(),
            ),
            (
                method("getResourceKey", "(Ljava/lang/Object;)Ljava/util/Optional;"),
                value.clone(),
            ),
            (
                method(
                    "wrapAsHolder",
                    "(Ljava/lang/Object;)Lnet/minecraft/core/Holder;",
                ),
                value,
            ),
        ] {
            assert!(
                matches!(
                    host.invoke_instance(&read, &root, &[arg]),
                    Err(NativeError::UnknownHostCall(_))
                ),
                "{}",
                read.name
            );
        }
        assert!(matches!(
            host.invoke_instance(
                &method("key", "()Lnet/minecraft/resources/ResourceKey;"),
                &root,
                &[]
            ),
            Err(NativeError::UnknownHostCall(_))
        ));
        assert_eq!(host.unknown_host_call_count(), 9);
    }

    #[test]
    fn fabric_entry_events_follow_registry_identity() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let event = MethodRef {
            owner: "net/fabricmc/fabric/api/event/registry/RegistryEntryAddedCallback".into(),
            name: "event".into(),
            descriptor: "(Lnet/minecraft/core/Registry;)Lnet/fabricmc/fabric/api/event/Event;"
                .into(),
        };
        let root = host_registry::root_registry();
        let custom = host_registry::built_registry(host_registry::MAPPED, "minecraft:root");
        let root_event = host.invoke(&event, std::slice::from_ref(&root)).unwrap();
        assert_eq!(root_event, host.invoke(&event, &[root]).unwrap());
        assert_ne!(root_event, host.invoke(&event, &[custom]).unwrap());
        assert_ne!(
            root_event,
            host.invoke(&event, &[host_registry::registry("minecraft:item")])
                .unwrap()
        );
        assert_eq!(host.unknown_host_call_count(), 0);
        assert!(matches!(
            host.invoke(&event, &[Value::Ref(Some("3minecraft:root".into()))]),
            Err(NativeError::UnknownHostCall(_))
        ));
    }

    #[test]
    fn root_lookup_returns_only_proven_built_in_registries() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let built_in = |name: &str, descriptor: &str| MethodRef {
            owner: "net/minecraft/core/registries/BuiltInRegistries".into(),
            name: name.into(),
            descriptor: descriptor.into(),
        };
        let method = |name: &str, descriptor: &str| MethodRef {
            owner: "net/minecraft/core/Registry".into(),
            name: name.into(),
            descriptor: descriptor.into(),
        };
        let root = host
            .get_static(&built_in("REGISTRY", "Lnet/minecraft/core/Registry;"))
            .unwrap();
        let item = host
            .get_static(&built_in("ITEM", "Lnet/minecraft/core/DefaultedRegistry;"))
            .unwrap();
        let by_key = method(
            "getOptional",
            "(Lnet/minecraft/resources/ResourceKey;)Ljava/util/Optional;",
        );
        let by_id = method(
            "getValue",
            "(Lnet/minecraft/resources/Identifier;)Ljava/lang/Object;",
        );
        let key = host
            .invoke_instance(
                &method("key", "()Lnet/minecraft/resources/ResourceKey;"),
                &item,
                &[],
            )
            .unwrap();
        let optional = host.invoke_instance(&by_key, &root, &[key]).unwrap();
        assert_eq!(
            crate::runtime::host_optional::optional_present(&optional),
            Some(item.clone())
        );
        let id = host_ids::identifier_of_text("minecraft:item");
        assert_eq!(
            host.invoke_instance(&by_id, &root, std::slice::from_ref(&id))
                .unwrap(),
            item
        );
        assert_eq!(host.unknown_host_call_count(), 0);

        for invalid in [
            host_ids::registry_key_of("minecraft:root"),
            host_ids::registry_key_of("minecraft:worldgen/biome"),
            host_ids::registry_key_of("custom:example"),
            host_ids::resource_key_named("minecraft:block", "minecraft:item"),
            id,
            Value::Ref(Some("minecraft:item".into())),
        ] {
            assert!(matches!(
                host.invoke_instance(&by_key, &root, &[invalid]),
                Err(NativeError::UnknownHostCall(_))
            ));
        }
        assert!(matches!(
            host.invoke_instance(
                &by_id,
                &root,
                &[host_ids::identifier_of_text("custom:example")]
            ),
            Err(NativeError::UnknownHostCall(_))
        ));
        assert!(matches!(
            host.invoke_instance(&method("stream", "()Ljava/util/stream/Stream;"), &root, &[]),
            Err(NativeError::UnknownHostCall(_))
        ));
        assert!(matches!(
            host.get_static(&built_in(
                "REGISTRY",
                "Lnet/minecraft/resources/ResourceKey;"
            )),
            Err(NativeError::UnknownHostCall(_))
        ));
        let custom = host_registry::built_registry(host_registry::MAPPED, "minecraft:root");
        assert_ne!(root, custom);
        assert!(matches!(
            host.invoke_instance(
                &by_key,
                &custom,
                &[host_ids::registry_key_of("minecraft:item")]
            ),
            Err(NativeError::UnknownHostCall(_))
        ));
        host.jar_registries.insert("minecraft:root".into());
        assert!(matches!(
            host.invoke_instance(&method("iterator", "()Ljava/util/Iterator;"), &root, &[]),
            Err(NativeError::UnknownHostCall(_))
        ));
        assert_eq!(host.unknown_host_call_count(), 11);
    }
}
