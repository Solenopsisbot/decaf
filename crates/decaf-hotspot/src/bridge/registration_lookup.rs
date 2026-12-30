//! `BuiltInRegistries.acquireBootstrapRegistrationLookup(registry)` before the delayed freeze.
//!
//! 26.3 bytecode (javap):
//!
//! * The factory is `((WritableRegistry) registry).createRegistrationLookup()`. For a
//!   `MappedRegistry` that is `validateWrite()`, which throws once the registry is frozen, and then
//!   `new MappedRegistry$1(this)`: another object for each call. `DefaultedMappedRegistry` inherits
//!   both.
//! * `MappedRegistry$1` has one field, its registry, and `Object`'s own `equals`, `hashCode` and
//!   `toString`.
//! * Its `getOrThrow(TagKey)` is `frozenTags.computeIfAbsent(tag, this::createTag)`. It returns a
//!   `HolderSet.Named` for every tag and throws for none, whether the registry is frozen or not.
//!   A set made here is unbound: `isBound()` is false and `contents()` throws. The freeze binds it
//!   to nothing, and the data pack later binds it to its members.
//!
//! So the lookup is answered with the real class while `State::entity_types_open` holds, the window
//! in which Fabric's registry sync keeps these registries open. The tag set is not answered. The
//! call is counted, and its result is the counted placeholder (#705), which refuses every use:
//! nothing here says that a tag is bound, unbound, empty, or has a member. What the proof above
//! allows is only that the call returned an object, so that code which stores the set can go on.
//!
//! The lookup's other members are counted and refused outright. The `ResourceKey` ones throw for an
//! absent entry of `BLOCK` or `ITEM`, so no result may be claimed for them. After the freeze,
//! outside those entrypoints, for any other registry, or under a Mixin in one of the bodies above,
//! the factory itself stays with the host, which counts it.
use super::*;

const REGISTRIES: &str = "net/minecraft/core/registries/BuiltInRegistries";
const ACQUIRE: &str = "acquireBootstrapRegistrationLookup";
const ACQUIRE_DESC: &str = "(Lnet/minecraft/core/Registry;)Lnet/minecraft/core/HolderGetter;";
const REGISTRY: &str = "net/minecraft/core/MappedRegistry";
const REGISTRY_DESC: &str = "Lnet/minecraft/core/MappedRegistry;";
const DEFAULTED: &str = "net/minecraft/core/DefaultedMappedRegistry";
const LOOKUP: &str = "net/minecraft/core/MappedRegistry$1";
const CTOR: &str = "(Lnet/minecraft/core/MappedRegistry;)V";
/// The interface, whose `getRandomElementOf` the lookup inherits.
const GETTER: &str = "net/minecraft/core/HolderGetter";
const TAG_SET_DESC: &str = "(Lnet/minecraft/tags/TagKey;)Lnet/minecraft/core/HolderSet$Named;";
/// `Handles::record`: [`CTOR`] stored a verified registry in this handle generation.
const KIND_LOOKUP: u8 = 38;

/// The factory on a verified registry.
pub(crate) struct Call<'l> {
    registry: JObject<'l>,
}

impl<'l> Call<'l> {
    /// The constructor runs through its own route, which [`State::registration_lookup_answer`]
    /// answers in turn.
    pub(super) fn run(self, env: &mut JNIEnv<'l>) -> Result<JObject<'l>, Fail> {
        let before = item_values::counted_total(env)?;
        let lookup = env.new_object(LOOKUP, CTOR, &[JValue::Object(&self.registry)])?;
        if item_values::counted_total(env)? != before {
            return Err(Fail::Refuse(
                "a registration lookup's constructor was counted".into(),
            ));
        }
        Ok(lookup)
    }
}

impl State {
    /// The pinned shim classes, checked once per session
    /// (`Carriers.isRegistrationLookupSurface`).
    fn lookup_surface(&mut self, env: &mut JNIEnv) -> Result<bool, Fail> {
        if let Some(known) = self.item_values.lookup_surface {
            return Ok(known);
        }
        let known = env
            .call_static_method(
                "decaf/rt/Carriers",
                "isRegistrationLookupSurface",
                "()Z",
                &[],
            )?
            .z()?;
        self.item_values.lookup_surface = Some(known);
        Ok(known)
    }

    /// Why `registry` is not a built-in registry that still takes entries, of a class whose
    /// `createRegistrationLookup` is known. `None`: it is one.
    fn registry_blocker(
        &mut self,
        env: &mut JNIEnv,
        registry: &JObject,
    ) -> Result<Option<&'static str>, Fail> {
        if registry.is_null() {
            return Ok(Some("a null registry"));
        }
        if !self.entity_types_open() {
            return Ok(Some("outside the window before the delayed freeze"));
        }
        let value = self.decode_value(env, registry, "Ljava/lang/Object;")?;
        if !self.backend.host().registration_lookup_exact(&value) {
            return Ok(Some("the host's registry, freeze or Mixin check"));
        }
        let Value::Host(handle) = &value else {
            return Ok(Some("not a host registry"));
        };
        if !handle.canonical() || !self.backend.host().is_strongly_reachable_handle(handle) {
            return Ok(Some("a registry without a lasting identity"));
        }
        if !matches!(self.exact_shim_class(handle), Some(REGISTRY | DEFAULTED)) {
            return Ok(Some("a registry of an unproven class"));
        }
        if !self.is_instance_of(env, registry, REGISTRY)? {
            return Ok(Some("a Java object that is not a MappedRegistry"));
        }
        Ok(None)
    }

    /// The host counts the factory because of `why`. Said only under the epoch ladder: it changes
    /// no answer.
    fn lookup_declined(why: &str) {
        if horizon_native_java::epoch_ladder::on() {
            eprintln!("decaf: {ACQUIRE} declined: {why}");
        }
    }

    /// Answers the factory, and the members of the lookup it made. `None` leaves the call to the
    /// host, which counts it.
    pub(super) fn registration_lookup_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: Option<&Value>,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let r = &route.member;
        let (owner, name, desc) = (r.owner.as_str(), r.name.as_str(), r.descriptor.as_str());
        let factory = (owner, name, desc) == (REGISTRIES, ACQUIRE, ACQUIRE_DESC);
        let expected = if factory {
            RouteKind::Static
        } else if matches!(owner, LOOKUP | GETTER) {
            RouteKind::Virtual
        } else {
            return Ok(None);
        };
        let blocker = if route.kind != expected {
            Some("another route kind")
        } else if self.backend.host_only {
            Some("host only")
        } else if !self.facts.pinned_fabric_surface() || !self.routes.uses_facts(&self.facts) {
            Some("facts that are not the pinned ones")
        } else if !self.lookup_surface(env)? {
            Some("a shim class that is not the pinned one")
        } else {
            None
        };
        if let Some(why) = blocker {
            if factory {
                Self::lookup_declined(why);
            }
            return Ok(None);
        }
        let args = args.filter(|a| !a.is_null());
        let arity = args.map_or(Ok(0), |a| env.get_array_length(a))? as usize;
        if factory {
            let Some(args) = args.filter(|_| arity == 1 && recv.is_null()) else {
                Self::lookup_declined("other operands");
                return Ok(None);
            };
            let registry = env.get_object_array_element(args, 0)?;
            if let Some(why) = self.registry_blocker(env, &registry)? {
                Self::lookup_declined(why);
                return Ok(None);
            }
            // The bodies this answer stands for; the factory's own note is made at the entry.
            if !self.backend.answers_for(&[
                (
                    REGISTRY,
                    "createRegistrationLookup",
                    "()Lnet/minecraft/core/HolderGetter;",
                ),
                (REGISTRY, "validateWrite", "()V"),
            ]) {
                Self::lookup_declined("a selected Mixin");
                return Ok(None);
            }
            self.backend.host_calls += 1;
            return Ok(Some(Produced::RegistrationLookup(Call { registry })));
        }
        let Some(receiver) = receiver.filter(|receiver| java_allocated(receiver)) else {
            return Ok(None);
        };
        let Some(id) = self
            .handles
            .id(receiver)
            .filter(|id| self.handles.java_origin(*id))
        else {
            return Ok(None);
        };
        let made = self.handles.record(id);
        if route.is_constructor {
            let Some(args) =
                args.filter(|_| made == 0 && arity == 1 && (owner, desc) == (LOOKUP, CTOR))
            else {
                return Ok(None);
            };
            let registry = env.get_object_array_element(args, 0)?;
            if self.registry_blocker(env, &registry)?.is_some()
                || !self.is_instance_of(env, recv, LOOKUP)?
            {
                return Ok(None);
            }
            env.set_field(recv, "this$0", REGISTRY_DESC, JValue::Object(&registry))?;
            self.handles.mark_record(id, KIND_LOOKUP);
            self.backend.host_calls += 1;
            return Ok(Some(Produced::Value(
                Value::Void,
                Arc::clone(&route.result),
            )));
        }
        if made != KIND_LOOKUP {
            return Ok(None);
        }
        // Counted whatever comes next: no member's answer is known.
        self.backend.host_calls += 1;
        self.backend.record_counted_member(r)?;
        if (owner, name, desc, arity) == (LOOKUP, "getOrThrow", TAG_SET_DESC, 1)
            && self.backend.host().registration_tag_set_exact()
        {
            return Ok(Some(Produced::Value(
                placeholder_value(r),
                Arc::clone(&route.result),
            )));
        }
        Err(Fail::Counted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    const PROBE: &str = "testprobe/RegistrationLookupProbe";

    /// Against the pinned shims: the lookup is the game's class and is not counted; the tag set is
    /// counted once and refuses every use; every other member is counted and refused. After the
    /// freeze, and under an unknown Mixin selection, the factory is counted as before.
    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn a_lookup_before_the_freeze_is_real_and_its_tag_sets_stay_unknown() {
        exercise_lookup(
            "a_lookup_before_the_freeze_is_real_and_its_tag_sets_stay_unknown",
            &[],
        );
    }

    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn a_lookup_before_the_freeze_accepts_the_pinned_callback_access_overlay() {
        exercise_lookup(
            "a_lookup_before_the_freeze_accepts_the_pinned_callback_access_overlay",
            &[40882, 43579],
        );
    }

    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn a_lookup_before_the_freeze_rejects_another_access_edit() {
        exercise_lookup(
            "a_lookup_before_the_freeze_rejects_another_access_edit",
            &[40882],
        );
    }

    fn exercise_lookup(name: &str, edits: &[usize]) {
        let Some((vm, out)) = super::super::block_entities::tests::pinned_vm_for_test(
            &format!("bridge::registration_lookup::tests::{name}"),
            Some((
                "testprobe/RegistrationLookupProbe.java",
                include_str!("../../tests/fixtures/holder/RegistrationLookupProbe.java"),
            )),
        ) else {
            return;
        };
        let shims = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        if !edits.is_empty() {
            // The private test directory heads the class path, just as the
            // access overlay does in the launcher. Reproduce the two observed
            // private-static -> public-static edits to the pinned release.
            use std::io::Read;
            let file = std::fs::File::open(shims.join("shims.jar")).unwrap();
            let mut zip = zip::ZipArchive::new(file).unwrap();
            let path = format!("{REGISTRIES}.class");
            let mut bytes = Vec::new();
            zip.by_name(&path).unwrap().read_to_end(&mut bytes).unwrap();
            for &at in edits {
                assert_eq!(bytes[at], 0x0a);
                bytes[at] = 0x09;
            }
            let dst = out.join(path);
            std::fs::create_dir_all(dst.parent().unwrap()).unwrap();
            std::fs::write(dst, bytes).unwrap();
        }
        let mut attachment = vm.attach().unwrap();
        // SAFETY: JNI references stay within this attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        super::super::scope(&mut env, |env| {
            let facts = Facts::read(shims.join("facts.txt").to_str().unwrap())?;
            let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);
            with(|s| s.open_entity_types_for_test());
            let verified = env
                .call_static_method(
                    "decaf/rt/Carriers",
                    "isRegistrationLookupSurface",
                    "()Z",
                    &[],
                )
                .unwrap()
                .z()
                .unwrap();
            assert_eq!(verified, edits.len() != 1);
            if !verified {
                return Ok(());
            }
            let count = || with(|s| s.backend.host().unknown_host_call_count());
            // How often the host has counted a member whose key contains `member`.
            let counted = |member: &str| -> usize {
                with(|s| {
                    s.backend
                        .host()
                        .unknown_host_calls()
                        .iter()
                        .filter(|(key, _)| key.contains(member))
                        .map(|(_, times)| *times)
                        .sum()
                })
            };
            let run = |env: &mut JNIEnv<'_>, name: &str| -> Result<(), String> {
                env.call_static_method(PROBE, name, "()V", &[])
                    .map(|_| ())
                    .map_err(|_| format!("{name}: {}", crate::java_error(env)))
            };
            // This fixture runs on the VM class path. Normal mod classes get
            // GETSTATIC rewritten by ModClassLoader, but the direct fields in
            // the shims are null. Use the same generated getters here.
            let registry_key = env
                .call_static_method(
                    "net/minecraft/core/registries/Registries",
                    "$decaf$get$BLOCK",
                    "()Lnet/minecraft/resources/ResourceKey;",
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            let registry = env
                .call_static_method(
                    "net/minecraft/core/registries/BuiltInRegistries",
                    "$decaf$get$BLOCK",
                    "()Lnet/minecraft/core/DefaultedRegistry;",
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            env.call_static_method(
                PROBE,
                "prepare",
                "(Lnet/minecraft/resources/ResourceKey;Lnet/minecraft/core/Registry;)V",
                &[JValue::Object(&registry_key), JValue::Object(&registry)],
            )
            .map_err(|_| format!("prepare: {}", crate::java_error(env)))?;

            let before = count();
            run(env, "acquired")?;
            assert_eq!(count(), before, "the lookup is answered");

            run(env, "tagSet")?;
            assert_eq!(count(), before + 1, "the set is counted once");
            assert_eq!(
                counted("MappedRegistry$1#getOrThrow(Lnet/minecraft/tags/TagKey;)"),
                1
            );
            run(env, "tagSetRefusesEveryUse")?;
            assert_eq!(count(), before + 1, "a refused use is not counted again");

            for name in [
                "getTag",
                "getKey",
                "getOrThrowKey",
                "canSerialize",
                "randomElement",
            ] {
                let before = count();
                run(env, name)?;
                assert_eq!(count(), before + 1, "{name}");
            }
            assert_eq!(counted(ACQUIRE), 0);

            // The registries are frozen: validateWrite throws in the game.
            with(|s| assert!(s.freeze_entity_types().is_none()));
            run(env, "unanswered")?;
            assert_eq!(counted(ACQUIRE), 1);

            // Open again, but the Mixins on these classes are not known.
            with(|s| {
                s.open_entity_types_for_test();
                s.backend
                    .host()
                    .install_game_mixins(horizon_native_java::GameMixins::Pending)
            });
            run(env, "unanswered")?;
            assert_eq!(counted(ACQUIRE), 2);
            Ok(())
        })
        .unwrap();
        attachment.detach().unwrap();
        // SAFETY: the session has closed and the owner detached.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }
}
