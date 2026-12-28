//! When `EntityType$Builder.build` may return a product, and what became of each one.
//!
//! 26.3's `EntityType` constructor asks `BuiltInRegistries.ENTITY_TYPE` for an intrusive holder.
//! `MappedRegistry.createIntrusiveHolder` keeps the product in `unregisteredIntrusiveHolders` until
//! `register` takes it out. `freeze` throws when one is left. Afterwards the map is null, and
//! every further `build` throws.
//!
//! Vanilla freezes inside `Bootstrap.bootStrap`, before any entrypoint. The pinned registry sync
//! (`State::delayed_freeze`) moves that behind them:
//!
//! * client: `MinecraftMixin` freezes in `Minecraft.<init>` before `Thread.currentThread()`, where
//!   the loader's hook has just run `main`, then `client`;
//! * server: `MainMixin` freezes in `Main.main` before `Util.startTimerHackThread()`, where the
//!   loader's hook has just run `main`, then `server`.
//!
//! So all three stages build before the freeze. Root and POI registration use the same window.
//! `State::before_freeze`, which other calls read, stays true in `main` alone.

use super::*;

/// A product `build` returned, as `unregisteredIntrusiveHolders` holds it.
struct Pending {
    product: Value,
    /// `EntityType.toString()`, for the report.
    name: String,
    /// Keeps the Java object, and with it the handle and the host's row, until the freeze.
    /// `None` until the product has crossed.
    object: Option<GlobalRef>,
}

#[derive(Default)]
pub(super) struct Window {
    /// Inside an entrypoint that runs before the delayed freeze.
    inside: bool,
    /// The freeze is over. Nothing reopens it.
    frozen: bool,
    /// Everything built so far. Whether one is registered is asked at the freeze.
    pending: Vec<Pending>,
}

impl Window {
    fn open(&self, delayed_freeze: bool) -> bool {
        delayed_freeze && self.inside && !self.frozen
    }

    fn freeze(&mut self) -> Vec<Pending> {
        self.inside = false;
        self.frozen = true;
        std::mem::take(&mut self.pending)
    }
}

/// Whether the loader runs entrypoints of `kind` between bootstrap and the delayed freeze.
/// `preLaunch` runs before bootstrap.
fn before_delayed_freeze(kind: &str) -> bool {
    matches!(kind, "main" | "client" | "server")
}

/// One allocation, not an equal handle of a later one.
fn same_product(a: &Value, b: &Value) -> bool {
    matches!((a, b), (Value::Host(a), Value::Host(b)) if a.origin() == b.origin() && a == b)
}

impl State {
    /// An entrypoint of `kind` starts, or (`None`) the one that ran is over.
    pub(crate) fn set_entity_type_phase(&mut self, kind: Option<&str>) {
        self.entity_types.inside = kind.is_some_and(before_delayed_freeze);
        self.sync_root_registry();
    }

    /// `BuiltInRegistries.freeze` freezes the root registry too, so
    /// `FabricRegistryBuilder.buildAndRegister` works in the same window.
    pub(super) fn sync_root_registry(&mut self) {
        let open = self.entity_types_open();
        self.backend.host().set_root_registry_open(open);
    }

    /// Whether the game's `ENTITY_TYPE` registry still makes intrusive holders.
    pub(super) fn entity_types_open(&self) -> bool {
        self.entity_types.open(self.delayed_freeze)
    }

    /// `build` made `product`, which is not registered yet.
    pub(super) fn note_pending_entity_type(&mut self, product: &Value) {
        let name = self
            .backend
            .host()
            .entity_type_description_id(product)
            .unwrap_or("(unknown)")
            .to_owned();
        self.entity_types.pending.push(Pending {
            product: product.clone(),
            name,
            object: None,
        });
    }

    /// Keep the Java object of a pending product. Any other value is left alone.
    pub(super) fn hold_pending_entity_type(
        &mut self,
        env: &mut JNIEnv,
        product: &Value,
        object: &JObject,
    ) -> Result<(), Fail> {
        if let Some(pending) = self
            .entity_types
            .pending
            .iter_mut()
            .rev()
            .find(|pending| pending.object.is_none() && same_product(&pending.product, product))
        {
            pending.object = Some(env.new_global_ref(object)?);
        }
        Ok(())
    }

    /// The game's freeze, once the last entrypoint has run. A registered product stays held for
    /// the session, as the registry holds it. The others are let go, and named in the failure
    /// `freeze` throws for them. The answer covers registrations the host saw: a counted
    /// `register`, or one a mod's `freeze` hook would make, is not among them.
    pub(crate) fn freeze_entity_types(&mut self) -> Option<String> {
        let mut missing = Vec::new();
        let pending = self.entity_types.freeze();
        self.sync_root_registry();
        for pending in pending {
            if !self
                .backend
                .host()
                .is_registered_entity_type(&pending.product)
            {
                missing.push(pending.name);
            } else if let Some(object) = pending.object
                && let Some(id) = self.handles.id(&pending.product)
            {
                self.pin_global_for_session(id, object);
            }
        }
        (!missing.is_empty()).then(|| {
            format!(
                "registry freeze: java.lang.IllegalStateException: Some intrusive holders were \
                 not registered: no registration seen for {}",
                missing.join(", ")
            )
        })
    }

    /// Start over inside a main initializer before a delayed freeze.
    #[cfg(test)]
    pub(super) fn open_entity_types_for_test(&mut self) {
        self.delayed_freeze = true;
        self.entity_types = Window::default();
        self.set_entity_type_phase(Some("main"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_entrypoints_before_a_delayed_freeze_build() {
        for (kind, before) in [
            ("preLaunch", false),
            ("main", true),
            ("client", true),
            ("server", true),
            ("other", false),
        ] {
            let mut window = Window {
                inside: before_delayed_freeze(kind),
                ..Window::default()
            };
            assert_eq!(window.open(true), before, "{kind}");
            // Without the pinned registry sync the freeze was in bootstrap.
            assert!(!window.open(false), "{kind}");
            window.freeze();
            window.inside = true;
            assert!(!window.open(true), "{kind}");
        }
        assert!(!Window::default().open(true));
    }

    /// The full server sequence keeps the registry sync only while the selection judged at open
    /// still holds, and `preLaunch` itself opens neither window.
    #[test]
    fn a_config_added_before_the_bootstrap_withdraws_the_registry_sync() {
        use horizon_native_java::LaunchMixinDecisions;
        let rows = |rows: &[&str]| {
            let rows: Vec<String> = rows.iter().map(|row| (*row).to_owned()).collect();
            LaunchMixinDecisions::parse(&rows).unwrap()
        };
        for (decisions, kept) in [
            (Some(rows(&[])), true),
            // `Mixins.addConfiguration` after selection (`MixinWeaver.noteLateConfig`).
            (Some(rows(&["*\tglobal"])), false),
            // No selection handed over.
            (None, false),
        ] {
            let mut state = State::new(StdHost::new(), Facts::default());
            state.install_registry_sync(true);
            state.install_root_walk(Some(&[]));
            state.set_registry_initialization(false);
            state.set_entity_type_phase(Some("preLaunch"));
            assert!(!state.entity_types_open() && !state.simple_registry_phase());
            state.set_entity_type_phase(None);
            if let Some(decisions) = decisions {
                state.follow_launch_mixin_decisions(decisions);
            }
            state.keep_registry_sync_after_pre_launch();
            state.set_registry_initialization(true);
            state.set_entity_type_phase(Some("main"));
            assert_eq!(state.entity_types_open(), kept);
            assert_eq!(state.simple_registry_phase(), kept);
            assert_eq!(state.root_walk != root_stream::Walk::Unknown, kept);
        }
    }

    #[test]
    fn the_freeze_hands_out_each_product_once() {
        let product = Value::Host(HostRef::new(HostKind::JarObject, "example#1"));
        let other = Value::Host(HostRef::new(HostKind::JarObject, "example#2"));
        assert!(same_product(&product, &product.clone()));
        assert!(!same_product(&product, &other));
        assert!(!same_product(&product, &Value::Ref(None)));
        let mut window = Window::default();
        window.pending.push(Pending {
            product,
            name: "entity.demo.one".into(),
            object: None,
        });
        assert_eq!(window.freeze().len(), 1);
        assert!(window.freeze().is_empty());
    }
}
