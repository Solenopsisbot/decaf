//! Mod-defined registries: `ResourceKey.createRegistryKey` and Fabric's
//! `FabricRegistryBuilder`.
//!
//! A library that adds its own registry builds the key, hands it to
//! `FabricRegistryBuilder.create*(key)...buildAndRegister()`, and binds the
//! result before anything reads it (Collector's Album's card types). The
//! registry the builder answers is a `Registry` handle keyed by the id
//! (`host_registry.rs`), the one later `Registry.register` calls name.
//!
//! A builder is a handle too (`HostKind::RegistryBuilder`, #177 review B1):
//! its key holds the registry `buildAndRegister()` answers, as the runtime
//! made it, so a jar `String` spelled like the builder's old text
//! (`fabric-registry-builder/1minecraft:item`) is no builder. Its cast to
//! `FabricRegistryBuilder` throws (`host_registry::retired_marker`), and a
//! builder call on anything but a handle is counted.

use super::*;

pub(crate) const BUILDER: &str = "net/fabricmc/fabric/api/event/registry/FabricRegistryBuilder";
/// w1220 P5: the `registry_add_hooks` entry for a registry whose id could not be read.
/// Not a valid registry id (no `:`), so no real registry can collide with it.
const ANY_REGISTRY_HOOKS: &str = "*";
/// The registry ids "Registration effects" below names.
const ROOT: &str = "minecraft:root";
const BLOCK: &str = "minecraft:block";
const FLUID: &str = "minecraft:fluid";
const ITEM: &str = "minecraft:item";
const MENU: &str = "minecraft:menu";

/// A fresh non-defaulted MappedRegistry, the key it stores and the
/// RegistryBootstrap captured by BuiltInRegistries.LOADERS. The pinned
/// Fabric registry sync module has already called createContents and
/// cancels a second pass. Registering the loader does not call it.
#[derive(Debug, Clone)]
pub(crate) struct SimpleRegistry {
    pub(crate) key: Value,
    pub(crate) registry: Value,
    pub(crate) bootstrap: Value,
    counted_at_creation: usize,
    uninterrupted: Arc<std::sync::atomic::AtomicBool>,
    add_hooks_exposed: bool,
}

impl StdHost {
    pub(crate) fn simple_registry(&self, id: &str) -> Option<&SimpleRegistry> {
        self.simple_registries
            .iter()
            .find(|row| host_registry::registry_id(&row.registry) == Some(id))
    }

    /// A holder's key and Registry.key() also expose the location, even
    /// when Registry.getResourceKey is refused. The key is interned, but
    /// its Identifier is not. The text in the registration row cannot
    /// establish which allocation the first intern retained.
    pub(crate) fn simple_registry_key(&self, key: &Value) -> bool {
        !self.simple_registries.is_empty()
            && host_ids::resource_key_parts(key).is_some_and(|(registry, location)| {
                self.simple_registry(&registry).is_some()
                    || (registry == "minecraft:root" && self.simple_registry(&location).is_some())
            })
    }

    /// MappedRegistryMixin.init installs the alias check on a new empty
    /// alias map. It runs before mod listeners. Once the event escapes or
    /// aliases might exist, neither that check nor listener effects are
    /// proven. This is per instance and independent of the call log.
    pub(crate) fn expose_registry_hooks(&mut self, registry: &Value) {
        if host_registry::is_root_registry(registry) {
            self.root_add_hooks_exposed = true;
            self.registry_add_hooks
                .entry(ROOT.to_owned())
                .or_insert(self.registrations.len());
            return;
        }
        // w1220 P5: by id, for every non-root registry, simple or built in. Two registries
        // that share an id share the entry: more registrations are treated as listened to,
        // never fewer. A registry with no readable id exposes the hooks of every registry.
        self.registry_add_hooks
            .entry(
                host_registry::registry_id(registry)
                    .unwrap_or(ANY_REGISTRY_HOOKS)
                    .to_owned(),
            )
            .or_insert(self.registrations.len());
        if let Some(row) = self
            .simple_registries
            .iter_mut()
            .find(|r| r.registry == *registry)
        {
            row.add_hooks_exposed = true;
        }
    }

    /// w1220 P5: whether a Fabric entry-added listener may be registered on the registry with
    /// id `registry`: its event (or one of a registry whose id could not be read) escaped to
    /// Java. Real Fabric calls every such listener inside `Registry.register`, and the host
    /// never runs them, so an answered registration there has effects nobody proved.
    /// The root registry's event is tracked apart ([`Self::expose_registry_hooks`]).
    pub fn registry_add_hooks_exposed(&self, registry: &str) -> bool {
        (registry == ROOT && self.root_add_hooks_exposed)
            || self.registry_add_hooks.contains_key(registry)
            || self.registry_add_hooks.contains_key(ANY_REGISTRY_HOOKS)
    }

    /// The first registration a mod's entry-added listener may have run in: any into a registry
    /// after its event escaped. The escape alone runs nothing.
    pub(crate) fn listened_registration(&self) -> Option<&RegistryEntry> {
        self.registrations.iter().enumerate().find_map(|(at, row)| {
            [row.registry.as_str(), ANY_REGISTRY_HOOKS]
                .iter()
                .filter_map(|registry| self.registry_add_hooks.get(*registry))
                .any(|since| *since <= at)
                .then_some(row)
        })
    }

    /// Say whether the root registry takes entries now. Fabric's registry sync moves the freeze
    /// from `Bootstrap.bootStrap` behind the mod initializers. Outside that window
    /// `MappedRegistry.validateWrite` throws, so `buildAndRegister` is counted there.
    pub fn set_root_registry_open(&mut self, open: bool) {
        self.root_registry_open = Some(open);
    }

    /// Whether the root registry already has an entry `id`: `MappedRegistry.register` throws an
    /// `IllegalStateException` for a second one. The host does not know every entry a Mixin
    /// adds. The file epoch covers those ("Registration effects").
    fn root_entry_exists(&self, id: &str) -> bool {
        vanilla_registries::is_built_in(id)
            || self.jar_registries.contains(id)
            || self.root_additions.iter().any(|added| added == id)
            || self.simple_registry(id).is_some()
            || self.observed_registry_entry(ROOT, id).is_some()
    }

    /// w1220 P5: [`Self::registry_register`]'s declaration omissions so far
    /// ([`Self::count_declaration_omission`]).
    pub fn declaration_omission_count(&self) -> u64 {
        self.declaration_omissions
    }

    /// w1220 P5: the embedder marks the file root for every registration whose Fabric effects
    /// it cannot prove (decaf-hotspot's `bridge/registration_effects.rs`). From now on a
    /// registration that counted only declaration omissions leaves the epoch to it
    /// ([`Host::declaration_omissions_only`]).
    pub fn enforce_registration_effects(&mut self) {
        self.registration_effects_enforced = true;
        // w1220 P5 review: the same embedder answers for what selected Mixins hook.
        self.enforce_game_mixin_hooks();
    }

    /// Whether the real Fabric Loader selected this launch's mods
    /// ([`Self::with_real_fabric_selection`]).
    pub fn real_fabric_selection_active(&self) -> bool {
        self.real_fabric_selection
    }

    /// w1220 P5: count `key` as a declaration omission. `registry_register` calls this only
    /// once the registration is modelled and recorded: what is missing is part of the typed
    /// declaration exported to the loader, never Java that did not run in this session.
    pub(crate) fn count_declaration_omission(&mut self, key: &str) {
        self.unknown_host_calls.count(key);
        self.declaration_omissions += 1;
    }

    #[cfg(test)]
    fn register_simple_registry(&mut self, key: &Value, bootstrap: &Value) -> Option<Value> {
        self.install_simple_registry(
            key,
            bootstrap,
            Arc::new(std::sync::atomic::AtomicBool::new(true)),
        )
    }

    /// The HotSpot caller establishes the pinned Fabric registration
    /// phase and verifies the Java SAM. A second creation or an existing
    /// registry with this name is never coalesced with the first.
    pub fn install_simple_registry(
        &mut self,
        key: &Value,
        bootstrap: &Value,
        uninterrupted: Arc<std::sync::atomic::AtomicBool>,
    ) -> Option<Value> {
        if crate::runtime::epoch_ladder::on() {
            eprintln!(
                "simple registry root_add_hooks={} real_fabric={} neoforge={}",
                self.root_add_hooks_exposed,
                self.real_fabric_selection,
                self.is_neoforge_game_classes()
            );
        }
        if self.root_add_hooks_exposed
            || !self.real_fabric_selection
            || self.is_neoforge_game_classes()
            || !matches!(bootstrap, Value::Host(callback) if callback.kind() == HostKind::Callback)
        {
            return None;
        }
        let (owner, id) = host_ids::resource_key_parts(key)?;
        let (namespace, path) = id.split_once(':')?;
        if owner != "minecraft:root"
            || namespace.is_empty()
            || path.is_empty()
            || crate::runtime::java_identifier::checked(host_ids::IDENTIFIER, namespace, path).is_err()
            || id == "minecraft:root"
            || crate::runtime::vanilla_registries::is_known_registry_key(&id)
            || host_registry::is_stable_built_in(&id)
            || self.jar_registries.contains(&id)
            || self.is_unrun_root_entry(&id)
            || self.simple_registry(&id).is_some()
            || self.registrations.iter().any(|entry| {
                entry.registry == id || (entry.registry == "minecraft:root" && entry.id == id)
            })
            || self.registry_lifecycles.contains_key(&id)
        {
            return None;
        }
        let registry = host_registry::built_registry(host_registry::SIMPLE_MAPPED, &id);
        self.record(
            &MethodRef {
                owner: "net/minecraft/core/registries/BuiltInRegistries".into(),
                name: "registerSimple".into(),
                descriptor: "(Lnet/minecraft/resources/ResourceKey;Lnet/minecraft/core/registries/BuiltInRegistries$RegistryBootstrap;)Lnet/minecraft/core/Registry;".into(),
            },
            None,
            &[key.clone(), bootstrap.clone()],
        );
        // The registry's presence establishes no lifecycle text.
        // Keep registry_text restricted to the existing built-ins.
        self.simple_registries.push(SimpleRegistry {
            key: key.clone(),
            bootstrap: bootstrap.clone(),
            registry: registry.clone(),
            counted_at_creation: self.unknown_host_call_count(),
            uninterrupted,
            add_hooks_exposed: false,
        });
        Some(registry)
    }

    /// Only an observed root entry establishes ownership. A builder
    /// that names the same id does not supply this evidence.
    pub fn is_simple_registry(&self, value: &Value) -> bool {
        host_registry::registry_id(value)
            .and_then(|id| self.simple_registry(id))
            .is_some_and(|row| row.registry == *value)
    }

    /// No skipped call since this new registry was installed could have
    /// added an entry. After a count only positive observations remain.
    pub(crate) fn simple_registry_complete(&self, value: &Value) -> bool {
        host_registry::registry_id(value)
            .and_then(|id| self.simple_registry(id))
            .is_some_and(|row| {
                row.registry == *value
                    && row.uninterrupted.load(std::sync::atomic::Ordering::Acquire)
                    && self.unknown_host_call_count() == row.counted_at_creation
            })
    }

    /// Keep the exact static entry forms. An unproven key, duplicate
    /// location, duplicate object or wrong registry must stay counted.
    pub(crate) fn accept_simple_registration(
        &self,
        r: &MethodRef,
        target: &Value,
        args: &[Value],
    ) -> bool {
        let [registry, key, value @ Value::Host(entry)] = args else {
            return false;
        };
        // Retain ordinary object handles without accepting placeholders,
        // boxed values or types with uncertain value-object identity.
        if entry.kind() != HostKind::JarObject {
            return false;
        }
        if registry != target
            || !self.is_simple_registry(registry)
            || r.owner != "net/minecraft/core/Registry"
        {
            return false;
        }
        let Some(registry) = host_registry::registry_id(registry) else {
            return false;
        };
        if self
            .simple_registry(registry)
            .is_none_or(|row| row.add_hooks_exposed)
        {
            return false;
        }
        let location = match (r.name.as_str(), r.descriptor.as_str()) {
            (
                "register",
                "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Ljava/lang/Object;",
            )
            | (
                "registerForHolder",
                "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Lnet/minecraft/core/Holder$Reference;",
            ) => host_ids::identifier_key(key).map(str::to_owned),
            (
                "register",
                "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/ResourceKey;Ljava/lang/Object;)Ljava/lang/Object;",
            )
            | (
                "registerForHolder",
                "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/ResourceKey;Ljava/lang/Object;)Lnet/minecraft/core/Holder$Reference;",
            ) => host_ids::resource_key_parts(key)
                .and_then(|(owner, id)| (owner == registry).then_some(id)),
            _ => None,
        };
        location.is_some_and(|id| self.observed_registry_entry(registry, &id).is_none())
            && matches!(self.registration_holding(registry, value), Holding::NotSeen)
    }
}

/// The `<namespace>:<path>` an `Identifier`, a registry key or a `Registry`
/// names.
fn registry_id(value: &Value) -> Option<String> {
    crate::runtime::host_ids::named_id(value)
        .or_else(|| crate::runtime::host_registry::registry_id(value).map(str::to_owned))
}

/// A builder whose `buildAndRegister()` answers `registry`. Two builders are
/// two objects (`FabricRegistryBuilder` keeps `Object.equals`): never
/// canonical, so `==` is known only for the same handle (a fluent setter's
/// `this`).
pub(crate) fn builder(registry: Value) -> Value {
    Value::Host(HostRef::of_values(HostKind::RegistryBuilder, &[registry]))
}

/// `from(registry)` for a `MappedRegistry` the jar built itself, whose
/// object the host cannot hand back: the builder answers the `Registry`
/// handle for its id instead, a stand-in `buildAndRegister()` counts (#182
/// P4: Java answers the very object, `getfield registry; areturn` @69–72, so
/// `== mine` would be silently `false`).
pub(crate) fn stand_in_builder(registry: Value) -> Value {
    Value::Host(HostRef::of_values(
        HostKind::RegistryBuilder,
        &[registry, Value::Int(1)],
    ))
}

/// The registry a builder handle will answer, and whether it stands in for
/// a jar's own object; `None` for anything else.
fn built(receiver: &Value) -> Option<(Value, bool)> {
    match receiver {
        Value::Host(handle) if handle.kind() == HostKind::RegistryBuilder => {
            let mut values = handle.values()?.into_iter();
            Some((values.next()?, values.next().is_some()))
        }
        _ => None,
    }
}

pub(crate) fn static_call(
    host: &mut StdHost,
    r: &MethodRef,
    args: &[Value],
) -> Option<Result<Value, NativeError>> {
    if r.owner == "net/fabricmc/fabric/api/attachment/v1/AttachmentSyncPredicate"
        && r.descriptor == "()Lnet/fabricmc/fabric/api/attachment/v1/AttachmentSyncPredicate;"
        && matches!(r.name.as_str(), "all" | "targetOnly" | "allButTarget")
        && args.is_empty()
    {
        return Some(Ok(Value::Host(HostRef::new(
            HostKind::JarObject,
            format!("attachment-sync-predicate/{}", r.name),
        ))));
    }
    if let Some(path) = crate::runtime::registry_paths::static_call(host, r, args) {
        return Some(Ok(path));
    }
    if let Some(id) = crate::runtime::description_id::static_call(host, r, args) {
        return Some(Ok(id));
    }
    match (r.owner.as_str(), r.name.as_str()) {
        ("net/minecraft/resources/ResourceKey", "createRegistryKey")
            if r.descriptor
                == "(Lnet/minecraft/resources/Identifier;)Lnet/minecraft/resources/ResourceKey;" =>
        {
            let id = registry_id(args.first()?)?;
            Some(Ok(host.bind_resource_key(
                host_ids::registry_key_of(&id),
                None,
                args.first()?,
            )))
        }
        // `create` builds a `MappedRegistry`, `createDefaulted` a
        // `DefaultedMappedRegistry` (fabric-registry-sync 8.0.4), and `from`
        // wraps the registry it is given, which `buildAndRegister` answers
        // (@69–72: `getfield registry; areturn`).
        (BUILDER, "create" | "createSimple" | "createDefaulted" | "from")
            if r.descriptor.ends_with(&format!(")L{BUILDER};")) =>
        {
            let arg = args.first()?;
            // `createDefaulted` calls `toString` on the default id, so a null one throws. A key
            // of another registry is no registry key. Both are counted.
            if args.iter().any(|arg| matches!(arg, Value::Ref(None)))
                || host_ids::resource_key_parts(arg).is_some_and(|(owner, _)| owner != ROOT)
            {
                return None;
            }
            let registry = match r.name.as_str() {
                // A registry the jar built itself (`new MappedRegistry`) is
                // `library_dispatch.rs`'s.
                "from" => crate::runtime::host_registry::registry_id(arg).map(|_| arg.clone())?,
                "createDefaulted" => crate::runtime::host_registry::built_registry(
                    crate::runtime::host_registry::DEFAULTED_MAPPED,
                    &registry_id(arg)?,
                ),
                _ => crate::runtime::host_registry::built_registry(
                    crate::runtime::host_registry::MAPPED,
                    &registry_id(arg)?,
                ),
            };
            Some(Ok(builder(registry)))
        }
        _ => None,
    }
}

pub(crate) fn instance_call(
    host: &mut StdHost,
    r: &MethodRef,
    receiver: &Value,
    args: &[Value],
) -> Option<Result<Value, NativeError>> {
    if r.owner == "net/fabricmc/fabric/api/attachment/v1/AttachmentSyncPredicate"
        && r.name == "test"
    {
        let marker = crate::runtime::jar_object::instance_key(receiver)?;
        let same = match (args.first()?, args.get(1)?) {
            (Value::Host(a), Value::Host(b)) => a.same_object(b)?,
            (Value::Ref(None), Value::Ref(None)) => true,
            _ => return None,
        };
        let result = if marker.ends_with("/all") {
            true
        } else if marker.ends_with("/targetOnly") {
            same
        } else if marker.ends_with("/allButTarget") {
            !same
        } else {
            return None;
        };
        return Some(Ok(Value::Int(result as i32)));
    }
    if r.owner != BUILDER {
        return None;
    }
    // A builder only the runtime made: anything else (a String spelled like
    // the old text) is counted.
    let Some((registry, stand_in)) = built(receiver) else {
        return Some(host.unknown_host_call(r));
    };
    match r.name.as_str() {
        // `EnumSet.add(null)` throws (`attribute` @5).
        "attribute"
            if r.descriptor
                == format!(
                    "(Lnet/fabricmc/fabric/api/event/registry/RegistryAttribute;)L{BUILDER};"
                )
                && matches!(args, [Value::Ref(None)]) =>
        {
            Some(host.unknown_host_call(r))
        }
        // Fluent setters answer the builder itself.
        _ if r.descriptor.ends_with(&format!(")L{BUILDER};")) => Some(Ok(receiver.clone())),
        "buildAndRegister" => {
            // from(BuiltInRegistries.REGISTRY) cannot establish a jar-owned
            // registry or prove a successful registration of the root itself.
            if host_registry::is_root_registry(&registry) {
                return Some(host.unknown_host_call(r));
            }
            // `WRITABLE_REGISTRY.register(key, registry, BUILT_IN)` (@51-62) throws on a frozen
            // root and on an id it already has: a vanilla registry handed to `from`, or a
            // second build. Two registries cannot share one root entry, identity or
            // id-indexed contents.
            let id = host_registry::registry_id(&registry).map(str::to_owned);
            let Some(id) = id
                .filter(|id| host.root_registry_open != Some(false) && !host.root_entry_exists(id))
            else {
                return Some(host.unknown_host_call(r));
            };
            // A registry the jar built holds only what the jar registers
            // into it: its walk is exact (`registry_contents.rs`), unless the game built it
            // before entries this session already has. Such an unrun entry is not in
            // `root_entry_exists`: this is its one build.
            host.note_late_root_build(&id);
            host.jar_registries.insert(id);
            // The root's listeners and any Mixin of the registration path ran in there.
            host.unaccounted_root_build = true;
            if host.registry_add_hooks_exposed(ROOT) {
                host.note_unseen_registrar(r, true);
            }
            if stand_in && let Err(error) = host.unknown_host_call(r) {
                return Some(Err(error));
            }
            Some(Ok(registry))
        }
        _ => None,
    }
}

// # Registration effects (w1220 P5 stage 1)
//
// In real Fabric 0.168 (registry-sync 8.0.7) `MappedRegistry.register` does more than write the
// registry. `MappedRegistryMixin.set` binds the holder, calls every entry-added listener of that
// registry synchronously (`fabric_addObjectEvent.invoker().onEntryAdded(..)`), then `onChange`.
// The listeners present before the first mod entrypoint (all five classes are initialized
// before the first Fabric API `main` entrypoint, decaf-hotspot's
// `data/fabric-api-preinit-26.3.txt`) are:
//
// | Registry | Listener | What it runs (javap, registry-sync 8.0.7 and the 26.3 server) |
// |---|---|---|
// | every one | `MappedRegistryMixin.init`'s alias check | `aliases.containsKey(id)`, an IAE when it is an alias. In memory. |
// | `minecraft:block` | `BlocksMixin.initShapeCache` (`Blocks.<clinit>` TAIL) | `BlockState.initCache()` on every state: `getFluidState`, `isRandomlyTicking`, `hasDynamicShape`, `getOcclusionShape`, `propagatesSkylightDown`, `getLightDampening` and the shape cache, dispatched on the block's own class, which a mod can override. |
// | `minecraft:block`, `minecraft:fluid` | `StateIdTracker` (`BootstrapMixin`) | adds the states to `BLOCK_STATE_REGISTRY` / `FLUID_STATE_REGISTRY` through the state definition. |
// | `minecraft:item` | `BlockItemTracker` (`BootstrapMixin`) | `if (item instanceof BlockItem) item.registerBlocks(Item.BY_BLOCK, item)`, a public method a mod can override. |
// | `minecraft:menu` | fabric-menu-api-v1 `Networking#onInitialize`'s listener (from that `main` entrypoint on) | `ExtendedMenuType#getStreamCodec` on each extended menu type, a method a mod can override (w1220 P5 review, P2-3). |
//
// `onChange` reads `RegistrySyncManager.postBootstrap`, `RegistryAttributeHolder` and writes a
// debug line, in memory. A mod can add listeners through `RegistryEntryAddedCallback.event` or
// `allEntries`; the host notes when that event escapes (`StdHost::registry_add_hooks_exposed`).
//
// The registration itself also runs `Registry.register*`, `MappedRegistry.register`,
// `Holder$Reference.bindValue` and what they call. A selected game-target Mixin on any of them
// (supermartijn642corelib's `MappedRegistryMixin`, or, for the item proof, one on `Item` /
// `BlockItem`) runs code inside every registration, and the host runs none of it (w1220 P5
// review, P1-3). Nothing at run time knows that closure, so no registration is proven inert, and
// no omission-only count is exempt, unless the embedder settled the Mixin changes and they
// target no game class at all (`game_mixin_hooks.rs`); `?` and an unsettled selection veto both.
//
// The host answers a registration by recording it. It never runs these listeners. That was
// harmless while the file root was unknown from JVM opening; with decaf-hotspot's declared
// launch it is known, so on a host whose embedder enforces registration effects
// (`StdHost::enforce_registration_effects`) every recorded registration whose listener effects
// are not proven file-inert sets the epoch, with the member whose dispatch recorded it as the
// cause and nothing counted. The runtime asks after every dispatched call, before the next
// instruction (`Runtime::finish_invoke_dispatch`, `taint_thrown_call`). The embedder asks
// again after every call it answers without the interpreter, and before it lends the session's
// files to anything (`HostContext::account_pending_registration_effects`). Proven inert:
//
// - a registration into a registry other than block, fluid, item and menu whose event never
//   escaped: only the alias check and `onChange` run;
// - an item the embedder's JVM proved is not a `BlockItem` (`StdHost::prove_non_block_items`),
//   in an item registry whose event never escaped: `BlockItemTracker` returns at its
//   `instanceof`.
//
// `FabricRegistryBuilder.buildAndRegister` is a registration into the root registry. It leaves
// no row in `registrations`, so `unaccounted_root_build` asks the same questions for it: did the
// root's event escape, and is the path Mixin-free. Its owner is no game class, so the
// hooked-answer rule (`game_mixin_hooks.rs`) never marks it.
//
// Every block, fluid and menu registration, every other item, every registration into a registry
// whose event escaped, and every registration on a launch the real Fabric Loader did not select
// (the table is registry-sync's; NeoForge's registry callbacks are another set) sets it.
// Narrowing those is stage 2 (class-hierarchy dispatch over the declared jars).

impl StdHost {
    /// w1220 P5: whether real Fabric's entry-added listeners for `entry` are proven file-inert
    /// ("Registration effects" above).
    fn registration_listeners_inert(&self, entry: &RegistryEntry) -> bool {
        if !self.registration_path_inert(&entry.registry) {
            return false;
        }
        match entry.registry.as_str() {
            // Menu: fabric-menu-api's listener calls mod-overridable code once its entrypoint
            // has run, and the host does not track when that is.
            BLOCK | FLUID | MENU => false,
            ITEM => self.non_block_items.contains(&entry.value),
            _ => true,
        }
    }

    /// What every registration into `registry` needs before its own listeners are asked about:
    /// registry sync's table applies, no other listener was added, and no Mixin runs inside.
    fn registration_path_inert(&self, registry: &str) -> bool {
        self.real_fabric_selection
            && !self.registry_add_hooks_exposed(registry)
            && self.game_mixin_free()
    }

    /// Whether a registry build waits for its listener verdict. It leaves no row in
    /// [`Self::registrations`].
    pub fn root_build_unaccounted(&self) -> bool {
        self.unaccounted_root_build
    }

    /// w1220 P5: whether any registration recorded since the last answer has listener effects
    /// nobody proved file-inert. Answers each registration once; `false` on a host whose
    /// embedder does not enforce registration effects, which has no such rule.
    pub(crate) fn unproven_registration_effects(&mut self) -> bool {
        let recorded = self.registrations.len();
        // No row is ever removed today. Should one be, the rows past the shorter table are
        // still new to this answer.
        let from = self.accounted_registrations.min(recorded);
        // w1220 P5 review (P1-2): rows recorded before enforcement stay unanswered, so the
        // first enforced answer judges them too (a bootstrap injector's registrations).
        // w1220 P5 review (P1-1): the bootstrap pass's rows wait for the embedder's Mixin
        // selection, which real Fabric runs before them (`game_mixin_hooks.rs`).
        if !self.registration_effects_enforced || self.awaiting_selection {
            return false;
        }
        let built = std::mem::take(&mut self.unaccounted_root_build);
        let unproven = (built && !self.registration_path_inert(ROOT))
            || self.registrations[from..]
                .iter()
                .any(|entry| !self.registration_listeners_inert(entry));
        self.accounted_registrations = recorded;
        unproven
    }

    /// w1220 P5: `items` are values of the call the embedder is about to dispatch whose Java
    /// objects its JVM showed are not a `BlockItem` (the object's own class hierarchy, the
    /// question `BlockItemTracker`'s `instanceof` asks). They stay
    /// proven until [`Self::clear_non_block_items`], which the embedder calls when the call
    /// has returned, whatever it answered.
    pub fn prove_non_block_items(&mut self, items: Vec<Value>) {
        self.non_block_items = items;
    }

    /// w1220 P5: ends [`Self::prove_non_block_items`].
    pub fn clear_non_block_items(&mut self) {
        self.non_block_items.clear();
    }
}

impl<H: Host> Runtime<'_, H> {
    /// w1220 P5: set the file epoch, with `cause` the member whose dispatch recorded them, when
    /// a registration recorded since the last answer has unproven listener effects
    /// ("Registration effects" above). Nothing is counted: the answer stays what it was.
    pub(crate) fn account_registration_effects(&mut self, cause: &MethodRef) {
        if self.host.take_unproven_registration_effects() {
            self.io_set_epoch_from(
                cause,
                OperandTier::Other,
                crate::runtime::io_epoch::ladder::Source::Registration,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ATTRIBUTE: &str = "net/fabricmc/fabric/api/event/registry/RegistryAttribute";

    fn builder_call(name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: BUILDER.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    fn create(host: &mut StdHost, id: &str) -> Value {
        let create = builder_call(
            "create",
            &format!("(Lnet/minecraft/resources/ResourceKey;)L{BUILDER};"),
        );
        host.invoke(&create, &[host_ids::registry_key_of(id)])
            .unwrap()
    }

    fn build(host: &mut StdHost, builder: &Value) -> Result<Value, NativeError> {
        let build = builder_call(
            "buildAndRegister",
            "()Lnet/minecraft/core/WritableRegistry;",
        );
        host.invoke_instance(&build, builder, &[])
    }

    /// Fabric's `WRITABLE_REGISTRY.register` throws for an id the root has. Such a build is
    /// counted, once per call, and changes nothing.
    #[test]
    fn a_builder_registers_an_id_once() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let first = create(&mut host, "demo:types");
        let registry = build(&mut host, &first).unwrap();
        assert_eq!(
            registry,
            host_registry::built_registry(host_registry::MAPPED, "demo:types")
        );
        assert_eq!(host.unknown_host_call_count(), 0);
        // The root holds the registry for the session. Nothing holds the builder.
        for (value, held) in [(&registry, true), (&first, false)] {
            let Value::Host(handle) = value else { panic!() };
            assert_eq!(host.is_strongly_reachable_handle(handle), held);
        }
        // The same builder again, then another one for the same id.
        assert!(build(&mut host, &first).is_err());
        let second = create(&mut host, "demo:types");
        assert!(build(&mut host, &second).is_err());
        assert_eq!(host.unknown_host_call_count(), 2);
        // Another id is not affected.
        let other = create(&mut host, "demo:others");
        build(&mut host, &other).unwrap();
        // The game's registry, an id a Mixin added, and one `Registry.register` put there.
        host.root_additions.push("demo:mixin".into());
        host.registrations.push(RegistryEntry {
            registry: ROOT.into(),
            id: "demo:direct".into(),
            value: registry,
            declaration: None,
        });
        for id in [ITEM, "demo:mixin", "demo:direct"] {
            let taken = create(&mut host, id);
            assert!(build(&mut host, &taken).is_err(), "{id}");
            assert!(!host.jar_registries.contains(id), "{id}");
        }
        assert_eq!(host.unknown_host_call_count(), 5);
        assert_eq!(host.jar_registries.len(), 2);
    }

    /// A frozen root throws in `validateWrite`, before the duplicate check.
    #[test]
    fn a_builder_registers_only_while_the_root_is_open() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        host.enforce_registration_effects();
        host.set_root_registry_open(false);
        let builder = create(&mut host, "demo:types");
        assert_eq!(
            host.unknown_host_call_count(),
            0,
            "create writes no registry"
        );
        assert!(build(&mut host, &builder).is_err());
        assert_eq!(host.unknown_host_call_count(), 1);
        assert!(host.jar_registries.is_empty());
        assert!(
            !host.unproven_registration_effects(),
            "nothing was registered"
        );
        // The refused build took no id.
        host.set_root_registry_open(true);
        build(&mut host, &builder).unwrap();
        assert_eq!(host.unknown_host_call_count(), 1);
    }

    #[test]
    fn a_builder_counts_operands_java_throws_for() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let key = "Lnet/minecraft/resources/ResourceKey;";
        let defaulted = builder_call(
            "createDefaulted",
            &format!("({key}Lnet/minecraft/resources/Identifier;)L{BUILDER};"),
        );
        let demo = host_ids::registry_key_of("demo:types");
        assert!(host.invoke(&defaulted, &[demo, Value::Ref(None)]).is_err());
        let plain = builder_call("create", &format!("({key})L{BUILDER};"));
        for arg in [
            Value::Ref(None),
            host_ids::resource_key_named(ITEM, "demo:apple"),
        ] {
            assert!(host.invoke(&plain, &[arg]).is_err());
        }
        assert_eq!(host.unknown_host_call_count(), 3);
        let builder = create(&mut host, "demo:types");
        let attribute = builder_call("attribute", &format!("(L{ATTRIBUTE};)L{BUILDER};"));
        assert!(
            host.invoke_instance(&attribute, &builder, &[Value::Ref(None)])
                .is_err()
        );
        assert_eq!(host.unknown_host_call_count(), 4);
    }

    /// A build runs the root's listeners and every Mixin on the registration path. Neither is
    /// run here, so the epoch is asked for, once and with no count.
    #[test]
    fn a_build_answers_for_root_listeners_and_mixins() {
        use crate::runtime::game_mixin_hooks::GameMixinHooks;
        let host = |mixins: &[&str]| {
            let mut host = StdHost::new()
                .with_real_fabric_selection()
                .with_strict_unknown_host_calls();
            host.enforce_registration_effects();
            host.game_mixin_hooks =
                GameMixinHooks::Known(mixins.iter().map(|class| (*class).to_owned()).collect());
            host
        };
        fn built(host: &mut StdHost, id: &str) -> bool {
            let builder = create(host, id);
            assert!(
                !host.unproven_registration_effects(),
                "create registers nothing"
            );
            build(host, &builder).unwrap();
            let unproven = host.unproven_registration_effects();
            assert!(!host.unproven_registration_effects(), "asked once");
            assert_eq!(host.unknown_host_call_count(), 0);
            assert!(host.registrations().is_empty());
            unproven
        }
        let mut plain = host(&[]);
        assert!(!built(&mut plain, "demo:a"));
        plain.expose_registry_hooks(&host_registry::root_registry());
        assert!(built(&mut plain, "demo:b"), "a mod may listen on the root");
        // wover-core injects at the head of `MappedRegistry.register`.
        assert!(built(
            &mut host(&["net/minecraft/core/MappedRegistry"]),
            "demo:a"
        ));
        let mut unsettled = host(&[]);
        unsettled.game_mixin_hooks = GameMixinHooks::Unknown;
        assert!(built(&mut unsettled, "demo:a"));
    }

    #[test]
    fn simple_registry_refusal_invalidates_absence_without_a_host_count() {
        let mut host = StdHost::new()
            .with_real_fabric_selection()
            .with_strict_unknown_host_calls();
        let callback = crate::runtime::callback_marker::test_token("bootstrap");
        let valid = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let registry = host
            .install_simple_registry(
                &host_ids::registry_key_of("demo:types"),
                &callback,
                valid.clone(),
            )
            .unwrap();
        assert!(host.simple_registry_complete(&registry));
        valid.store(false, std::sync::atomic::Ordering::Release);
        assert_eq!(host.unknown_host_call_count(), 0);
        let contains = MethodRef {
            owner: "net/minecraft/core/Registry".into(),
            name: "containsKey".into(),
            descriptor: "(Lnet/minecraft/resources/Identifier;)Z".into(),
        };
        assert!(matches!(
            host.invoke_linked_instance(
                &contains,
                &registry,
                &[host_ids::identifier_of_text("demo:a")]
            ),
            Err(NativeError::UnknownHostCall(_))
        ));
    }

    #[test]
    fn simple_registry_add_hooks_revoke_target_and_root_writes() {
        let mut host = StdHost::new()
            .with_real_fabric_selection()
            .with_strict_unknown_host_calls();
        let callback = crate::runtime::callback_marker::test_token("bootstrap");
        let reg = host
            .register_simple_registry(&host_ids::registry_key_of("demo:types"), &callback)
            .unwrap();
        let expose = |host: &mut StdHost, target: &Value| {
            let event = host
                .invoke(
                    &MethodRef {
                        owner: "net/fabricmc/fabric/api/event/registry/RegistryEntryAddedCallback"
                            .into(),
                        name: "event".into(),
                        descriptor:
                            "(Lnet/minecraft/core/Registry;)Lnet/fabricmc/fabric/api/event/Event;"
                                .into(),
                    },
                    std::slice::from_ref(target),
                )
                .unwrap();
            host.invoke_instance(
                &MethodRef {
                    owner: "net/fabricmc/fabric/api/event/Event".into(),
                    name: "register".into(),
                    descriptor: "(Ljava/lang/Object;)V".into(),
                },
                &event,
                &[crate::runtime::callback_marker::test_token("listener")],
            )
            .unwrap();
        };
        expose(&mut host, &reg);
        assert_eq!(host.unknown_host_call_count(), 0);
        for (name, ret) in [
            ("register", "java/lang/Object"),
            ("registerForHolder", "net/minecraft/core/Holder$Reference"),
        ] {
            let call = MethodRef {
                owner: "net/minecraft/core/Registry".into(),
                name: name.into(),
                descriptor: format!(
                    "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)L{ret};"
                ),
            };
            assert!(matches!(
                host.invoke(
                    &call,
                    &[
                        reg.clone(),
                        host_ids::identifier_of_text("demo:a"),
                        Value::Host(HostRef::new(HostKind::JarObject, "demo/Item#1"))
                    ]
                ),
                Err(NativeError::UnknownHostCall(_))
            ));
        }
        assert_eq!(host.unknown_host_call_count(), 2);
        assert!(host.registrations().is_empty());
        assert!(
            host.register_simple_registry(&host_ids::registry_key_of("demo:sibling"), &callback)
                .is_some()
        );
        expose(&mut host, &host_registry::root_registry());
        assert!(
            host.register_simple_registry(&host_ids::registry_key_of("demo:last"), &callback)
                .is_none()
        );
        assert_eq!(host.simple_registries.len(), 2);
    }

    #[test]
    fn simple_registry_has_no_implicit_default_and_keeps_entry_identity() {
        let mut host = StdHost::new()
            .with_real_fabric_selection()
            .with_strict_unknown_host_calls();
        let callback = crate::runtime::callback_marker::test_token("bootstrap");
        let key = host_ids::registry_key_of("demo:group/types");
        let registry = host.register_simple_registry(&key, &callback).unwrap();
        let method = |name: &str, desc: &str| MethodRef {
            owner: "net/minecraft/core/Registry".into(),
            name: name.into(),
            descriptor: desc.into(),
        };
        let by_key = method(
            "getValue",
            "(Lnet/minecraft/resources/ResourceKey;)Ljava/lang/Object;",
        );
        let get = method(
            "get",
            "(Lnet/minecraft/resources/Identifier;)Ljava/util/Optional;",
        );
        let contains = method("containsKey", "(Lnet/minecraft/resources/Identifier;)Z");
        let register = method(
            "register",
            "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Ljava/lang/Object;",
        );
        let root = host_registry::root_registry();
        assert_eq!(
            host.invoke_instance(&by_key, &root, std::slice::from_ref(&key))
                .unwrap(),
            registry
        );
        assert_eq!(
            host.invoke_instance(
                &method("key", "()Lnet/minecraft/resources/ResourceKey;"),
                &registry,
                &[]
            )
            .unwrap(),
            key
        );
        assert!(host.registrations().is_empty());
        assert!(host_registry::registry_text(&host, &registry).is_none());
        assert_eq!(host.simple_registries[0].bootstrap, callback);
        let id = host_ids::identifier_of_text("demo:b");
        assert_eq!(
            host.invoke_linked_instance(&contains, &registry, std::slice::from_ref(&id))
                .unwrap(),
            Value::Int(0)
        );
        let first = Value::Host(HostRef::new(HostKind::JarObject, "demo/Codec#01"));
        let second = Value::Host(HostRef::new(HostKind::JarObject, "demo/Codec#02"));
        for (id, entry) in [
            (id.clone(), first.clone()),
            (host_ids::identifier_of_text("demo:a"), second.clone()),
        ] {
            let answer = host
                .invoke(&register, &[registry.clone(), id.clone(), entry.clone()])
                .unwrap();
            assert_eq!(crate::runtime::same_java_object(&answer, &entry), Some(true));
            assert_eq!(
                host.invoke_linked_instance(&contains, &registry, std::slice::from_ref(&id))
                    .unwrap(),
                Value::Int(1)
            );
            let found = host.invoke_instance(&get, &registry, &[id]).unwrap();
            let found = crate::runtime::optional_present(&found).unwrap();
            let value = host
                .invoke_instance(
                    &MethodRef {
                        owner: "net/minecraft/core/Holder$Reference".into(),
                        name: "value".into(),
                        descriptor: "()Ljava/lang/Object;".into(),
                    },
                    &found,
                    &[],
                )
                .unwrap();
            assert_eq!(crate::runtime::same_java_object(&value, &entry), Some(true));
        }
        assert_eq!(
            registry_contents::values(&host, "demo:group/types"),
            vec![first.clone(), second.clone()]
        );
        for retained in [&registry, &key, &first, &second] {
            let Value::Host(handle) = retained else {
                panic!()
            };
            assert!(host.is_strongly_reachable_handle(handle));
        }
        assert_eq!(host.unknown_host_call_count(), 0);
        let reverse = method(
            "getKey",
            "(Ljava/lang/Object;)Lnet/minecraft/resources/Identifier;",
        );
        assert!(matches!(
            host.invoke_instance(&reverse, &registry, std::slice::from_ref(&first)),
            Err(NativeError::UnknownHostCall(_))
        ));
        let reverse = method("getResourceKey", "(Ljava/lang/Object;)Ljava/util/Optional;");
        assert!(matches!(
            host.invoke_instance(&reverse, &registry, std::slice::from_ref(&first)),
            Err(NativeError::UnknownHostCall(_))
        ));
        for args in [
            [registry.clone(), id.clone(), second],
            [
                registry.clone(),
                host_ids::identifier_of_text("demo:c"),
                first,
            ],
        ] {
            assert!(matches!(
                host.invoke(&register, &args),
                Err(NativeError::UnknownHostCall(_))
            ));
        }
        assert_eq!(host.registrations().len(), 2);
        assert_eq!(
            host.invoke_linked_instance(&contains, &registry, &[id])
                .unwrap(),
            Value::Int(1)
        );
        assert!(matches!(
            host.invoke_linked_instance(
                &contains,
                &registry,
                &[host_ids::identifier_of_text("demo:other")]
            ),
            Err(NativeError::UnknownHostCall(_))
        ));
        assert_eq!(host.unknown_host_call_count(), 5);
        let display = method("toString", "()Ljava/lang/String;");
        assert!(matches!(
            host.invoke_instance(&display, &registry, &[]),
            Err(NativeError::UnknownHostCall(_))
        ));
        assert_eq!(host.unknown_host_call_count(), 6);
    }

    #[test]
    fn simple_registry_key_identifiers_require_the_original_allocation() {
        let mut host = StdHost::new()
            .with_real_fabric_selection()
            .with_strict_unknown_host_calls();
        let key = host_ids::registry_key_of("demo:types");
        let registry = host
            .register_simple_registry(&key, &crate::runtime::callback_marker::test_token("bootstrap"))
            .unwrap();
        let entry = Value::Host(HostRef::new(HostKind::JarObject, "demo/Codec#01"));
        let register = MethodRef {
            owner: "net/minecraft/core/Registry".into(),
            name: "registerForHolder".into(),
            descriptor: "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Lnet/minecraft/core/Holder$Reference;".into(),
        };
        let holder = host
            .invoke(
                &register,
                &[registry, host_ids::identifier_of_text("demo:one"), entry],
            )
            .unwrap();
        let read = MethodRef {
            owner: "net/minecraft/core/Holder$Reference".into(),
            name: "key".into(),
            descriptor: "()Lnet/minecraft/resources/ResourceKey;".into(),
        };
        let entry_key = host.invoke_instance(&read, &holder, &[]).unwrap();
        assert_eq!(
            entry_key,
            host_ids::resource_key_named("demo:types", "demo:one")
        );
        assert_eq!(host.unknown_host_call_count(), 0);
        for (receiver, name) in [
            (&key, "identifier"),
            (&entry_key, "identifier"),
            (&entry_key, "registry"),
        ] {
            let observation = MethodRef {
                owner: "net/minecraft/resources/ResourceKey".into(),
                name: name.into(),
                descriptor: "()Lnet/minecraft/resources/Identifier;".into(),
            };
            assert!(matches!(
                host.invoke_instance(&observation, receiver, &[]),
                Err(NativeError::UnknownHostCall(_))
            ));
        }
        assert_eq!(host.unknown_host_call_count(), 3);
    }

    #[test]
    fn simple_registry_counts_a_fresh_object_at_an_occupied_location() {
        let mut host = StdHost::new()
            .with_real_fabric_selection()
            .with_strict_unknown_host_calls();
        let registry = host
            .register_simple_registry(
                &host_ids::registry_key_of("demo:types"),
                &crate::runtime::callback_marker::test_token("bootstrap"),
            )
            .unwrap();
        let register = MethodRef {
            owner: "net/minecraft/core/Registry".into(),
            name: "register".into(),
            descriptor: "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Ljava/lang/Object;".into(),
        };
        let id = host_ids::identifier_of_text("demo:occupied");
        let first = Value::Host(HostRef::new(HostKind::JarObject, "demo/Codec#01"));
        let fresh = Value::Host(HostRef::new(HostKind::JarObject, "demo/Codec#02"));
        let args = [registry.clone(), id.clone(), first.clone()];
        assert_eq!(host.invoke(&register, &args).unwrap(), first);
        // MappedRegistry.register rejects the duplicate key even though byValue
        // has never seen the second object. Count before recording any row.
        let duplicate = [registry.clone(), id, fresh];
        assert!(!host.accept_simple_registration(&register, &registry, &duplicate));
        assert!(matches!(
            host.invoke(&register, &duplicate),
            Err(NativeError::UnknownHostCall(_))
        ));
        assert_eq!(host.unknown_host_call_count(), 1);
        assert_eq!(host.registrations().len(), 1);
        assert_eq!(registry_contents::values(&host, "demo:types"), vec![first]);
    }

    #[test]
    fn simple_registry_rejects_unproven_or_conflicting_inputs() {
        let mut host = StdHost::new().with_real_fabric_selection();
        let callback = crate::runtime::callback_marker::test_token("bootstrap");
        let key = host_ids::registry_key_of("demo:test");
        assert!(
            StdHost::new()
                .register_simple_registry(&key, &callback)
                .is_none()
        );
        for other in [
            host_ids::registry_key_of("minecraft:root"),
            host_ids::registry_key_of("minecraft:item"),
            host_ids::registry_key_of("minecraft:worldgen/biome"),
            host_ids::registry_key_of("demo:Invalid"),
            host_ids::resource_key_named("minecraft:item", "demo:test"),
            host_ids::identifier_of_text("demo:test"),
            Value::Ref(Some("demo:test".into())),
            Value::Ref(None),
        ] {
            assert!(host.register_simple_registry(&other, &callback).is_none());
        }
        for other in [
            Value::Ref(None),
            Value::Ref(Some("@indy:bootstrap".into())),
            key.clone(),
        ] {
            assert!(host.register_simple_registry(&key, &other).is_none());
        }
        let other = host_ids::registry_key_of("demo:built");
        host.jar_registries.insert("demo:built".into());
        assert!(host.register_simple_registry(&other, &callback).is_none());
        assert!(host.simple_registries.is_empty());
        let one = host.register_simple_registry(&key, &callback).unwrap();
        assert!(host.register_simple_registry(&key, &callback).is_none());
        let two = host
            .register_simple_registry(&host_ids::registry_key_of("demo:other"), &callback)
            .unwrap();
        assert_ne!(one, two);
        assert_eq!(host.simple_registries.len(), 2);
        assert_eq!(host.simple_registries[0].registry, one);
        assert_eq!(host.simple_registries[1].registry, two);
        assert!(host.registrations().is_empty());
    }

    #[test]
    fn simple_registry_holders_and_builder_names_are_isolated() {
        let mut host = StdHost::new()
            .with_real_fabric_selection()
            .with_strict_unknown_host_calls();
        let callback = crate::runtime::callback_marker::test_token("bootstrap");
        let key = host_ids::registry_key_of("demo:codecs");
        let registry = host.register_simple_registry(&key, &callback).unwrap();
        assert_eq!(host.calls().last().unwrap().name, "registerSimple");
        let sibling = host_registry::built_registry(host_registry::MAPPED, "demo:codecs");
        assert_ne!(registry, sibling);
        assert!(!host.is_simple_registry(&sibling));
        let method = |name: &str, desc: &str| MethodRef {
            owner: "net/minecraft/core/Registry".into(),
            name: name.into(),
            descriptor: desc.into(),
        };
        let by_key = method(
            "registerForHolder",
            "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/ResourceKey;Ljava/lang/Object;)Lnet/minecraft/core/Holder$Reference;",
        );
        let get = method(
            "get",
            "(Lnet/minecraft/resources/Identifier;)Ljava/util/Optional;",
        );
        let id = host_ids::identifier_of_text("demo:foo");
        let entry_key = host_ids::resource_key_named("demo:codecs", "demo:foo");
        let codec = Value::Host(HostRef::new(HostKind::JarObject, "demo/Codec#03"));
        // A counted leaf read must not erase a later positive observation.
        assert!(
            host.get_static(&method("UNKNOWN", "Ljava/lang/Object;"))
                .is_err()
        );
        let holder = host
            .invoke(
                &by_key,
                &[registry.clone(), entry_key.clone(), codec.clone()],
            )
            .unwrap();
        let found = host
            .invoke_instance(&get, &registry, std::slice::from_ref(&id))
            .unwrap();
        assert_eq!(
            crate::runtime::same_java_object(&holder, &crate::runtime::optional_present(&found).unwrap()),
            Some(true)
        );
        assert_eq!(host.unknown_host_call_count(), 1);
        for kept in [&entry_key, &codec] {
            let Value::Host(h) = kept else { panic!() };
            assert!(host.is_strongly_reachable_handle(h));
        }
        assert!(host.invoke_instance(&get, &sibling, &[id]).is_err());
        let bad_key = host_ids::resource_key_named("other:registry", "demo:bar");
        assert!(
            host.invoke(
                &by_key,
                &[
                    registry.clone(),
                    bad_key,
                    Value::Host(HostRef::new(HostKind::JarObject, "demo/Codec#04"))
                ]
            )
            .is_err()
        );
        assert!(
            host.invoke(
                &by_key,
                &[
                    registry,
                    host_ids::resource_key_named("demo:codecs", "demo:bar"),
                    Value::Ref(None)
                ]
            )
            .is_err()
        );
        assert_eq!(host.registrations().len(), 1);
        assert_eq!(host.unknown_host_call_count(), 4);
    }

    #[test]
    fn tags_dir_path_uses_the_vanilla_registry_key() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let mut method = MethodRef {
            owner: "net/minecraft/core/registries/Registries".into(),
            name: "tagsDirPath".into(),
            descriptor: "(Lnet/minecraft/resources/ResourceKey;)Ljava/lang/String;".into(),
        };
        for (name, expected) in [
            ("BLOCK", "tags/block"),
            ("ITEM", "tags/item"),
            ("ENCHANTMENT", "tags/enchantment"),
            ("ENTITY_TYPE", "tags/entity_type"),
            ("BIOME", "tags/worldgen/biome"),
        ] {
            let key = host
                .get_static(&MethodRef {
                    owner: method.owner.clone(),
                    name: name.into(),
                    descriptor: "Lnet/minecraft/resources/ResourceKey;".into(),
                })
                .unwrap();
            assert_eq!(
                host.invoke(&method, &[key]).unwrap(),
                Value::Ref(Some(expected.into()))
            );
        }
        assert_eq!(host.unknown_host_call_count(), 0);

        let block = host_ids::registry_key_of("minecraft:block");
        for args in [
            vec![],
            vec![block.clone(), block.clone()],
            vec![Value::Ref(None)],
            vec![Value::Ref(Some("minecraft:block".into()))],
            vec![host_ids::identifier_of_text("minecraft:block")],
            vec![host_ids::resource_key_named(
                "minecraft:item",
                "minecraft:block",
            )],
            vec![host_ids::registry_key_of("custom:block")],
        ] {
            assert!(matches!(
                host.invoke(&method, &args),
                Err(NativeError::UnknownHostCall(_))
            ));
        }
        method.descriptor = "(Ljava/lang/Object;)Ljava/lang/String;".into();
        assert!(matches!(
            host.invoke(&method, &[block]),
            Err(NativeError::UnknownHostCall(_))
        ));
        assert_eq!(host.unknown_host_call_count(), 8);
    }
}
