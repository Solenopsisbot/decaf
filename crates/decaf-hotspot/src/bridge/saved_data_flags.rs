//! The dirty flag of a mod's own 26.3 `SavedData`, such as JourneyMap's `PlayerData`.
//!
//! 26.3's class is one `private boolean dirty` (bytecode of `26.3.jar`): the constructor only
//! calls `Object`'s, `setDirty()` is a virtual `setDirty(true)`, `setDirty(boolean)` stores the
//! field and `isDirty()` reads it. The flag is kept in that field of the JVM object. A mod's
//! overrides run as the JVM selects them: this module answers only calls that reached the
//! game's own body.
//!
//! The mod loader names a call by the class the mod's bytecode names (`SymbolicCall.java`), so
//! `playerData.setDirty()` arrives as `PlayerData.setDirty()V`. The receiver decides, not that
//! name.
//!
//! Only an object whose constructor was answered here has a known flag. That leaves out every
//! object of the game's own subclasses, whose code sets the flag unseen, and any mod's subclass
//! of those: their shim constructors do not call `SavedData()`. Such a call is counted and
//! refused, and not left to `facade_saved_data.rs`, which would answer it from its own set.
//!
//! Nothing here reads, makes or writes saved data.
use super::*;

const OWNER: &str = "net/minecraft/world/level/saveddata/SavedData";
/// `Handles::record`: `SavedData()` was answered for this handle generation.
const KIND_SAVED_DATA: u8 = 40;

/// `setDirty()`: the object's virtual `setDirty(true)`, which may be the mod's. Run released.
pub(crate) struct Call<'l> {
    data: JObject<'l>,
}

impl<'l> Call<'l> {
    /// What the mod's override throws stays pending, and what it counts is its own.
    pub(super) fn run(self, env: &mut JNIEnv<'l>) -> Result<JObject<'l>, Fail> {
        env.call_method(&self.data, "setDirty", "(Z)V", &[JValue::Bool(1)])?;
        Ok(JObject::null())
    }
}

/// Whether `route` may name one of the class's members, perhaps through a subclass.
fn candidate(route: &Route) -> bool {
    let own = route.member.owner == OWNER;
    match route.kind {
        RouteKind::Virtual => {
            match (route.member.name.as_str(), route.member.descriptor.as_str()) {
                ("setDirty", "()V" | "(Z)V") | ("isDirty", "()Z") => true,
                ("<init>", _) => own,
                _ => false,
            }
        }
        RouteKind::InstanceField => own && route.member.name == "dirty",
        _ => false,
    }
}

impl State {
    /// Answers a member of a mod's own `SavedData`, or counts and refuses. `None` for a call that
    /// is not the class's, and for a counted call's placeholder, which the ordinary path names.
    pub(super) fn saved_data_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: Option<&Value>,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        if !candidate(route)
            || self.backend.host_only
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
        {
            return Ok(None);
        }
        let Some(receiver) = receiver.filter(|value| placeholder_call(value).is_none()) else {
            return Ok(None);
        };
        if route.member.owner != OWNER
            && (!java_allocated(receiver) || !self.is_instance_of(env, recv, OWNER)?)
        {
            return Ok(None);
        }
        let answer = self.saved_data_member(env, route, receiver, recv, args)?;
        self.backend.host_calls += 1;
        if answer.is_none() {
            self.backend
                .session()
                .enter()
                .record_unknown_host_call(&route.member)
                .map_err(native_fail)?;
            return Err(Fail::Counted);
        }
        Ok(answer)
    }

    /// `None` when the flag or the body is not known to be the game's.
    fn saved_data_member<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: &Value,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        if !java_allocated(receiver)
            || !self.saved_data_flag_surface(env)?
            || !self.is_instance_of(env, recv, OWNER)?
            || !self.backend.host().jvm_saved_data_exact()
        {
            return Ok(None);
        }
        let Some(id) = self
            .handles
            .id(receiver)
            .filter(|id| self.handles.java_origin(*id))
        else {
            return Ok(None);
        };
        let args = args.filter(|a| !a.is_null());
        let arity = args.map_or(Ok(0), |a| env.get_array_length(a))? as usize;
        let made = self.handles.record(id);
        let done = |value| Ok(Some(Produced::Value(value, Arc::clone(&route.result))));
        if route.is_constructor {
            if made != 0 || route.member.descriptor != "()V" || arity != 0 {
                return Ok(None);
            }
            // The JVM made the field false, as in the game.
            self.handles.mark_record(id, KIND_SAVED_DATA);
            return done(Value::Void);
        }
        if made != KIND_SAVED_DATA {
            return Ok(None);
        }
        // By the game's class: a mod's class may have a `dirty` of its own.
        let class = <&JClass>::from(self.jclasses[OWNER].as_obj());
        let field = env.get_field_id(class, "dirty", "Z")?;
        match (
            route.kind,
            route.member.name.as_str(),
            route.member.descriptor.as_str(),
            arity,
        ) {
            (RouteKind::Virtual, "setDirty", "()V", 0) => Ok(Some(Produced::SavedData(Call {
                data: env.new_local_ref(recv)?,
            }))),
            (RouteKind::Virtual, "setDirty", "(Z)V", 1) => {
                let dirty = self.record_operand(env, args.unwrap(), 0, "Z")?.z()?;
                env.set_field_unchecked(recv, field, JValue::Bool(dirty.into()))?;
                done(Value::Void)
            }
            (RouteKind::Virtual, "isDirty", "()Z", 0)
            | (RouteKind::InstanceField, "dirty", "Z", 0) => {
                let ty = jni::signature::ReturnType::Primitive(jni::signature::Primitive::Boolean);
                let dirty = env.get_field_unchecked(recv, field, ty)?.z()?;
                done(Value::Int(dirty.into()))
            }
            _ => Ok(None),
        }
    }

    /// The pinned shim class, checked once per session (`Carriers.isSavedDataSurface`).
    fn saved_data_flag_surface(&mut self, env: &mut JNIEnv) -> Result<bool, Fail> {
        if let Some(known) = self.item_values.saved_data_flag_surface {
            return Ok(known);
        }
        let known = env
            .call_static_method("decaf/rt/Carriers", "isSavedDataSurface", "()Z", &[])?
            .z()?;
        self.item_values.saved_data_flag_surface = Some(known);
        Ok(known)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use horizon_native_java::{
        ClassFile, GameMixins, GraphEvidence, GraphPins, MixinConfig, Selection, Supplied,
    };
    use std::collections::BTreeSet;
    use std::io::{Cursor, Read};
    use std::path::PathBuf;

    const PROBE: &str = "testprobe/SavedDataFlagProbe";
    const DATA: &str = "testprobe/SavedDataFlagProbe$Data";
    const CCA: &str = "org/ladysnake/cca/mixin/scoreboard/MixinSavedData";

    fn count() -> usize {
        with(|s| s.backend.host().unknown_host_call_count())
    }

    fn mixins(selection: GameMixins) {
        with(|s| s.backend.host().install_game_mixins(selection));
    }

    fn rows(mixin: &str, class: &str) -> BTreeMap<String, BTreeSet<String>> {
        [(mixin.to_owned(), [class.to_owned()].into())].into()
    }

    /// A selected Mixin on `class` whose code was not read.
    fn unread(mixin: &str, class: &str) -> GameMixins {
        GameMixins::Selected(Selection::build(&rows(mixin, class), vec![], &|_| None).into())
    }

    /// Cardinal Components' own file, from the pack.
    fn pack_mixin() -> Option<Vec<u8>> {
        fn entry(jar: Vec<u8>, name: &str) -> Vec<u8> {
            let mut zip = zip::ZipArchive::new(Cursor::new(jar)).unwrap();
            let mut bytes = Vec::new();
            zip.by_name(name).unwrap().read_to_end(&mut bytes).unwrap();
            bytes
        }
        let root = PathBuf::from(std::env::var_os("DECAF_BLOCK_CACHE_JARS")?);
        let jar = std::fs::read(root.join("cardinal-components-api-8.1.0.jar")).unwrap();
        let jar = entry(
            jar,
            "META-INF/jars/cardinal-components-scoreboard-8.1.0.jar",
        );
        Some(entry(jar, &format!("{CCA}.class")))
    }

    /// [`CCA`] as `bytes`, selected and judged as a launch does.
    fn judged(bytes: &[u8]) -> GameMixins {
        let file = ClassFile::parse(bytes).unwrap();
        let lookup = |name: &str| (name == CCA).then_some(&file);
        let supplied = |name: &str| (name == CCA).then(|| Supplied::Mod(bytes.to_vec()));
        let config = MixinConfig {
            path: "mixins.cardinal_components_scoreboard.json".into(),
            package: Some("org.ladysnake.cca.mixin.scoreboard".into()),
            mixins: vec![CCA.replace('/', ".")],
            client: vec![],
            server: vec![],
            required: true,
            priority: None,
            mixin_priority: None,
            plugin: None,
            refmap: None,
        };
        let mut selection = Selection::build(&rows(CCA, OWNER), vec![], &lookup);
        selection.judge_graph(
            &GraphPins::default(),
            &GraphEvidence {
                configs: &[Some(config)],
                refmaps: &BTreeMap::new(),
                bytes: &supplied,
                certain: &|_, _| true,
                names: None,
            },
        );
        selection.resolve_graph_classes(&lookup, &supplied);
        GameMixins::Selected(selection.into())
    }

    /// The JVM object's own field, by the game's class.
    fn flag(env: &mut JNIEnv, data: &JObject) -> bool {
        let field = env.get_field_id(OWNER, "dirty", "Z").unwrap();
        let ty = jni::signature::ReturnType::Primitive(jni::signature::Primitive::Boolean);
        env.get_field_unchecked(data, field, ty)
            .unwrap()
            .z()
            .unwrap()
    }

    /// Runs `call`, which must answer uncounted, or be refused after `counted` counts.
    fn asked(
        env: &mut JNIEnv,
        what: &str,
        counted: Option<usize>,
        call: impl FnOnce(&mut JNIEnv) -> jni::errors::Result<()>,
    ) {
        let before = count();
        let answered = call(env).is_ok();
        let error = if answered {
            String::new()
        } else {
            crate::java_error(env)
        };
        assert_eq!(answered, counted.is_none(), "{what}: {error}");
        assert_eq!(count(), before + counted.unwrap_or(0), "{what}: {error}");
    }

    /// Every member, a new object's constructor included, is answered or refused. A refusal
    /// leaves the flag of `data` as it was.
    fn all(env: &mut JNIEnv, what: &str, data: &JObject, exact: bool) {
        let counted = (!exact).then_some(1);
        asked(env, what, counted, |env| {
            env.new_object(DATA, "()V", &[]).map(|_| ())
        });
        let mut old = flag(env, data);
        for (name, desc, args, new) in [
            ("setDirty", "(Z)V", vec![JValue::Bool(0)], false),
            ("setDirty", "()V", vec![], true),
            ("setDirty", "(Z)V", vec![JValue::Bool(0)], false),
            ("setDirty", "(Z)V", vec![JValue::Bool(1)], true),
        ] {
            asked(env, what, counted, |env| {
                env.call_method(data, name, desc, &args).map(|_| ())
            });
            if exact {
                old = new;
            }
            assert_eq!(flag(env, data), old, "{what}: {name}{desc}");
            asked(env, what, counted, |env| {
                let read = env.call_method(data, "isDirty", "()Z", &[])?.z()?;
                assert_eq!(read, old, "{what}");
                Ok(())
            });
        }
    }

    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn a_mods_own_data_keeps_the_games_flag() {
        let Some((vm, out)) = super::super::block_entities::tests::pinned_vm_for_test(
            "bridge::saved_data_flags::tests::a_mods_own_data_keeps_the_games_flag",
            Some((
                "testprobe/SavedDataFlagProbe.java",
                include_str!("../../tests/fixtures/saveddata/SavedDataFlagProbe.java"),
            )),
        ) else {
            return;
        };
        let shims = PathBuf::from(std::env::var_os("DECAF_MODMETA_SHIMS").unwrap());
        let mut attachment = vm.attach().unwrap();
        // SAFETY: JNI references stay within this attachment.
        let mut env = unsafe { attachment.raw_env() };
        crate::sandbox::register(&mut env).unwrap();
        super::super::scope(&mut env, |env| {
            let facts = Facts::read(shims.join("facts.txt").to_str().unwrap())?;
            let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);
            with(|s| s.start_server(false))?;

            for name in ["answered", "answeredByName"] {
                env.call_static_method(PROBE, name, "()V", &[])
                    .map_err(|_| crate::java_error(env))?;
                with(|s| assert!(s.backend.host().unknown_host_calls().is_empty(), "{name}"));
            }

            let data = env
                .new_object(DATA, "()V", &[])
                .map_err(|_| crate::java_error(env))?;
            let nothing = || GameMixins::Selected(Default::default());
            for (what, selection, exact) in [
                ("not known", GameMixins::Pending, false),
                ("on the class", unread("demo/Edit", OWNER), false),
                ("another file under the read name", unread(CCA, OWNER), false),
                ("elsewhere", unread("demo/Edit", "demo/Elsewhere"), true),
                ("none selected", nothing(), true),
                ("no Mixins", GameMixins::Absent, true),
            ] {
                mixins(selection);
                all(env, what, &data, exact);
            }
            match pack_mixin() {
                Some(bytes) => {
                    mixins(judged(&bytes));
                    all(env, "Cardinal Components", &data, true);
                }
                None => crate::test_skip::skip_missing(
                    "saved_data_flags",
                    "needs DECAF_BLOCK_CACHE_JARS for pack Mixin check",
                    &[],
                ),
            }

            // The count names the class the mod's bytecode does.
            mixins(GameMixins::Pending);
            let by_name = [JValue::Object(&data)];
            asked(env, "by name", Some(1), |env| {
                env.call_static_method(PROBE, "markByName", "(Ljava/lang/Object;)V", &by_name)
                    .map(|_| ())
            });
            let named = format!("{DATA}#setDirty()V");
            with(|s| {
                let calls = s.backend.host().unknown_host_calls();
                assert!(calls.iter().any(|(call, _)| *call == named), "{calls:?}");
            });
            mixins(GameMixins::Absent);

            // A wrong operand stores nothing.
            env.call_method(&data, "setDirty", "()V", &[])
                .map_err(|_| crate::java_error(env))?;
            let owner = env.new_string(OWNER).unwrap();
            let name = env.new_string("setDirty").unwrap();
            let desc = env.new_string("(Z)V").unwrap();
            let text = env.new_string("false").unwrap();
            for operands in [vec![], vec![JObject::null()], vec![text.into()]] {
                let array = env
                    .new_object_array(operands.len() as i32, "java/lang/Object", JObject::null())
                    .unwrap();
                for (i, operand) in operands.iter().enumerate() {
                    env.set_object_array_element(&array, i as i32, operand)
                        .unwrap();
                }
                let refused = env.call_static_method(
                    "decaf/rt/Bridge",
                    "callNamed",
                    "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;",
                    &[
                        JValue::Object(&owner),
                        JValue::Object(&name),
                        JValue::Object(&desc),
                        JValue::Object(&data),
                        JValue::Object(&array),
                    ],
                );
                assert!(refused.is_err());
                let _ = crate::java_error(env);
                assert!(flag(env, &data));
            }

            // Objects whose constructor never ran: a mod's, and one of the game's own class.
            for class in [DATA, "net/minecraft/world/level/saveddata/WeatherData"] {
                let object = env.alloc_object(class).unwrap();
                for (name, desc) in [("isDirty", "()Z"), ("setDirty", "()V")] {
                    assert!(env.call_method(&object, name, desc, &[]).is_err(), "{class}");
                    let _ = crate::java_error(env);
                }
                assert!(!flag(env, &object), "{class}");
            }
            Ok(())
        })
        .unwrap();
        attachment.detach().unwrap();
        // SAFETY: the session has closed and the owner detached.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }
}
