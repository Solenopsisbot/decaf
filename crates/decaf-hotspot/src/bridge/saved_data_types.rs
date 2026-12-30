//! JVM-owned 26.3 `SavedDataType` records: a mod's own `new SavedDataType(id, supplier, codec,
//! dataFixType)`, such as JourneyMap's `PlayerData.TYPE`.
//!
//! 26.3's `SavedDataType` is a final record. Its constructor is `Record.<init>` and four field
//! stores, its accessors read those fields, and `equals`, `hashCode` and `toString` use the id
//! alone, through `Identifier.equals`, `Identifier.hashCode` and `String.valueOf` (bytecode of
//! `26.3.jar`). So the JVM object keeps the mod's own four objects in its real fields. `null`s
//! are stored as the game stores them.
//!
//! No operand crosses to the host, which has no value for a `DataFixTypes` constant. The one
//! stored must be the object the pinned enum's own static field holds.
//!
//! This is the record only. Nothing here reads, makes or writes saved data, and the host is
//! never told of a type, so its own memory-only storage (`facade_saved_data.rs`) knows none:
//! `SavedDataStorage`'s `get`, `set` and `computeIfAbsent` stay unanswered. For the same reason a
//! member this module does not answer, the constructor included, is counted and refused here
//! rather than left to that model.
use super::*;

const OWNER: &str = "net/minecraft/world/level/saveddata/SavedDataType";
const ID_DESC: &str = "Lnet/minecraft/resources/Identifier;";
const OBJECT_DESC: &str = "Ljava/lang/Object;";
const DATA_FIX: &str = "net/minecraft/util/datafix/DataFixTypes";
const DATA_FIX_DESC: &str = "Lnet/minecraft/util/datafix/DataFixTypes;";
const CTOR: &str = "(Lnet/minecraft/resources/Identifier;Ljava/util/function/Supplier;Lcom/mojang/serialization/Codec;Lnet/minecraft/util/datafix/DataFixTypes;)V";
/// The constructor's parameters, in order, and the field each is stored in.
const FIELDS: [(&str, &str); 4] = [
    ("id", ID_DESC),
    ("constructor", "Ljava/util/function/Supplier;"),
    ("codec", "Lcom/mojang/serialization/Codec;"),
    ("dataFixType", DATA_FIX_DESC),
];
/// `Handles::record`: [`CTOR`] stored the fields of this handle generation.
const KIND_SAVED_DATA_TYPE: u8 = 39;

/// A body that calls the id's own members, run with the state released.
pub(crate) enum Call<'l> {
    /// `id.equals(other.id)`.
    Equals { id: JObject<'l>, other: JObject<'l> },
    /// `id.hashCode()`.
    Hash { id: JObject<'l> },
    /// `"SavedDataType[" + String.valueOf(id) + "]"`.
    Text { id: JObject<'l> },
}

impl<'l> Call<'l> {
    pub(super) fn run(self, env: &mut JNIEnv<'l>) -> Result<JObject<'l>, Fail> {
        let before = item_values::counted_total(env)?;
        let answer = match self {
            Self::Equals { id, other } => {
                let same = env
                    .call_method(
                        &id,
                        "equals",
                        "(Ljava/lang/Object;)Z",
                        &[JValue::Object(&other)],
                    )?
                    .z()?;
                env.call_static_method(
                    "java/lang/Boolean",
                    "valueOf",
                    "(Z)Ljava/lang/Boolean;",
                    &[JValue::Bool(same.into())],
                )?
                .l()?
            }
            Self::Hash { id } => {
                let hash = env.call_method(&id, "hashCode", "()I", &[])?.i()?;
                env.call_static_method(
                    "java/lang/Integer",
                    "valueOf",
                    "(I)Ljava/lang/Integer;",
                    &[JValue::Int(hash)],
                )?
                .l()?
            }
            Self::Text { id } => {
                let text: JString = env
                    .call_static_method(
                        "java/lang/String",
                        "valueOf",
                        "(Ljava/lang/Object;)Ljava/lang/String;",
                        &[JValue::Object(&id)],
                    )?
                    .l()?
                    .into();
                if text.is_null() {
                    return Err(Fail::Refuse("a saved data id's text is null".into()));
                }
                let text = string_value(env, &text)?;
                env.new_string(format!("SavedDataType[{text}]"))?.into()
            }
        };
        if item_values::counted_total(env)? != before {
            return Err(Fail::Refuse("a saved data type read a counted call".into()));
        }
        Ok(answer)
    }
}

impl State {
    /// The pinned shim classes, checked once per session (`Carriers.isSavedDataTypeSurface`).
    fn saved_data_surface(&mut self, env: &mut JNIEnv) -> Result<bool, Fail> {
        if let Some(known) = self.item_values.saved_data_surface {
            return Ok(known);
        }
        let known = env
            .call_static_method("decaf/rt/Carriers", "isSavedDataTypeSurface", "()Z", &[])?
            .z()?;
        self.item_values.saved_data_surface = Some(known);
        Ok(known)
    }

    /// Whether `fix` is null, or the very object that the enum's static field of its name holds,
    /// with no selected Mixin that may have stored another there. Mixins on the enum's `update`
    /// (ModernFix, Cardinal Components) do not matter: nothing here says what a constant does.
    fn data_fix_constant(&mut self, env: &mut JNIEnv, fix: &JObject) -> Result<bool, Fail> {
        if fix.is_null() {
            return Ok(true);
        }
        // `Enum.name()` is final: no mod code runs.
        let name: JString = env
            .call_method(fix, "name", "()Ljava/lang/String;", &[])?
            .l()?
            .into();
        if name.is_null() {
            return Ok(false);
        }
        let name = string_value(env, &name)?;
        if !self.facts.class(DATA_FIX).is_some_and(|class| {
            class.is_enum && class.constants().any(|constant| constant == name.as_str())
        }) || !self
            .backend
            .host()
            .game_static_final_kept(DATA_FIX, &name, DATA_FIX_DESC)
        {
            return Ok(false);
        }
        self.require_initialized(DATA_FIX)?;
        let held = env.get_static_field(DATA_FIX, &name, DATA_FIX_DESC)?.l()?;
        Ok(!held.is_null() && env.is_same_object(fix, &held)?)
    }

    /// Whether this module's constructor stored `object`'s fields, in this generation.
    fn owns_saved_data_type(&mut self, env: &mut JNIEnv, object: &JObject) -> Result<bool, Fail> {
        let value = self.decode_value(env, object, OBJECT_DESC)?;
        Ok(java_allocated(&value)
            && self
                .handles
                .id(&value)
                .is_some_and(|id| self.handles.record(id) == KIND_SAVED_DATA_TYPE))
    }

    /// Answers a mod's own `SavedDataType`, or counts and refuses. `None` for another receiver:
    /// a counted call's placeholder names that call on the ordinary path.
    pub(super) fn saved_data_type_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: Option<&Value>,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        if route.member.owner != OWNER
            || !matches!(route.kind, RouteKind::Virtual | RouteKind::InstanceField)
            || self.backend.host_only
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
        {
            return Ok(None);
        }
        let Some(receiver) = receiver.filter(|value| java_allocated(value)) else {
            return Ok(None);
        };
        let answer = self.saved_data_type_member(env, route, receiver, recv, args)?;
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

    /// `None` when the member is not known to be the pinned record's own.
    fn saved_data_type_member<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: &Value,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let name = route.member.name.as_str();
        let desc = route.member.descriptor.as_str();
        if !self.saved_data_surface(env)? || !self.is_instance_of(env, recv, OWNER)? {
            return Ok(None);
        }
        let Some(id) = self
            .handles
            .id(receiver)
            .filter(|id| self.handles.java_origin(*id))
        else {
            return Ok(None);
        };
        // A selected game Mixin that may change the body, or store a field after construction.
        let host = self.backend.host();
        if (route.kind == RouteKind::Virtual && !host.game_method_exact(OWNER, name, desc))
            || !FIELDS
                .iter()
                .all(|&(field, ty)| host.game_final_field_kept(OWNER, field, ty))
        {
            return Ok(None);
        }
        let args = args.filter(|a| !a.is_null());
        let arity = args.map_or(Ok(0), |a| env.get_array_length(a))? as usize;
        let made = self.handles.record(id);
        if route.is_constructor {
            if made != 0 || desc != CTOR || arity != FIELDS.len() {
                return Ok(None);
            }
            let args = args.unwrap();
            let mut values = Vec::with_capacity(FIELDS.len());
            for (i, &(_, ty)) in FIELDS.iter().enumerate() {
                values.push(self.record_operand(env, args, i as i32, ty)?.l()?);
            }
            if !self.data_fix_constant(env, &values[3])? {
                return Ok(None);
            }
            // Everything is checked: a refused call stores nothing.
            for (&(field, ty), value) in FIELDS.iter().zip(&values) {
                env.set_field(recv, field, ty, JValue::Object(value))?;
            }
            self.handles.mark_record(id, KIND_SAVED_DATA_TYPE);
            return Ok(Some(Produced::Value(
                Value::Void,
                Arc::clone(&route.result),
            )));
        }
        if made != KIND_SAVED_DATA_TYPE {
            return Ok(None);
        }
        if arity == 0
            && let Some(&(field, ty)) = FIELDS.iter().find(|&&(field, ty)| {
                field == name
                    && if route.kind == RouteKind::InstanceField {
                        desc == ty
                    } else {
                        desc.strip_prefix("()") == Some(ty)
                    }
            })
        {
            return Ok(Some(item_values::read_field(env, recv, field, ty, route)?));
        }
        if route.kind != RouteKind::Virtual {
            return Ok(None);
        }
        let own = env.get_field(recv, "id", ID_DESC)?.l()?;
        let call = match (name, desc, arity) {
            ("equals", "(Ljava/lang/Object;)Z", 1) => {
                let other = env.get_object_array_element(args.unwrap(), 0)?;
                if other.is_null() {
                    return Ok(Some(Produced::Value(
                        Value::Int(0),
                        Arc::clone(&route.result),
                    )));
                }
                self.refuse_placeholder_object(env, &other, OBJECT_DESC)?;
                if !self.is_instance_of(env, &other, OWNER)? {
                    return Ok(Some(Produced::Value(
                        Value::Int(0),
                        Arc::clone(&route.result),
                    )));
                }
                // A null id throws in 26.3 with a JDK-built message: refused, not imitated.
                if own.is_null() || !self.owns_saved_data_type(env, &other)? {
                    return Ok(None);
                }
                Call::Equals {
                    id: own,
                    other: env.get_field(&other, "id", ID_DESC)?.l()?,
                }
            }
            ("hashCode", "()I", 0) if !own.is_null() => Call::Hash { id: own },
            ("toString", "()Ljava/lang/String;", 0) => Call::Text { id: own },
            _ => return Ok(None),
        };
        Ok(Some(Produced::SavedDataType(call)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use horizon_native_java::{ClassFile, GameMixins, SelectedRow, Selection};
    use std::collections::BTreeSet;
    use std::io::{Cursor, Read};
    use std::path::PathBuf;

    const PROBE: &str = "testprobe/SavedDataTypeProbe";
    const STORAGE: &str = "net/minecraft/world/level/storage/SavedDataStorage";
    const GET: &str = "(Lnet/minecraft/world/level/saveddata/SavedDataType;)Lnet/minecraft/world/level/saveddata/SavedData;";
    const SET: &str = "(Lnet/minecraft/world/level/saveddata/SavedDataType;Lnet/minecraft/world/level/saveddata/SavedData;)V";

    fn count() -> usize {
        with(|s| s.backend.host().unknown_host_call_count())
    }

    fn mixins(selection: GameMixins) {
        with(|s| s.backend.host().install_game_mixins(selection));
    }

    /// A selected Mixin on `class` whose code was not read.
    fn unread(class: &str) -> GameMixins {
        let rows = [("demo/Edit".to_owned(), [class.to_owned()].into())].into();
        GameMixins::Selected(Selection::build(&rows, vec![], &|_| None).into())
    }

    fn placeholder<'l>(env: &mut JNIEnv<'l>, ty: &str) -> Result<JObject<'l>, String> {
        let value = placeholder_value(&MethodRef {
            owner: "example/Source".into(),
            name: "value".into(),
            descriptor: format!("(){ty}"),
        });
        retrying(env, |s, env| s.encode_value(env, value.clone(), ty))
            .map_err(|fail| format!("{fail:?}"))
    }

    /// `new SavedDataType(..)`, or the text of what it threw.
    fn make<'l>(env: &mut JNIEnv<'l>, parts: &[&JObject; 4]) -> Result<JObject<'l>, String> {
        let args = parts.map(JValue::Object);
        env.new_object(OWNER, CTOR, &args)
            .map_err(|_| crate::java_error(env))
    }

    fn read<'l>(env: &mut JNIEnv<'l>, made: &JObject, index: usize) -> Result<JObject<'l>, String> {
        let (name, ty) = FIELDS[index];
        env.call_method(made, name, format!("(){ty}"), &[])
            .and_then(|v| v.l())
            .map_err(|_| crate::java_error(env))
    }

    fn supplier_runs(env: &mut JNIEnv) -> i32 {
        env.get_static_field(PROBE, "runs", "I")
            .unwrap()
            .i()
            .unwrap()
    }

    /// The storage neither stores nor answers for `made`: each call is counted or refused, no
    /// `null` or object is claimed, and the mod's supplier never runs.
    fn storage_answers_nothing(
        env: &mut JNIEnv,
        storage: &JObject,
        made: &JObject,
        data: &JObject,
    ) {
        let runs = supplier_runs(env);
        for name in ["get", "computeIfAbsent", "set", "get"] {
            let before = count();
            if name == "set" {
                let args = [JValue::Object(made), JValue::Object(data)];
                if env.call_method(storage, name, SET, &args).is_err() {
                    let _ = crate::java_error(env);
                } else {
                    assert!(count() > before, "set was answered");
                }
                continue;
            }
            match env.call_method(storage, name, GET, &[JValue::Object(made)]) {
                Err(_) => {
                    let _ = crate::java_error(env);
                }
                Ok(answer) => {
                    let answer = answer.l().unwrap();
                    assert!(count() > before, "{name} was answered");
                    let placeholder = env
                        .call_static_method(
                            "decaf/rt/Placeholders",
                            "isPlaceholder",
                            "(Ljava/lang/Object;)Z",
                            &[JValue::Object(&answer)],
                        )
                        .unwrap()
                        .z()
                        .unwrap();
                    assert!(placeholder, "{name} claimed an answer");
                }
            }
        }
        assert_eq!(supplier_runs(env), runs);
    }

    /// The pack's own Mixins on `DataFixTypes`, both on `update` only.
    fn pack_mixins() -> Option<GameMixins> {
        const MODERNFIX: &str =
            "org/embeddedt/modernfix/common/mixin/perf/dynamic_dfu/DataFixTypesMixin";
        const CCA: &str = "org/ladysnake/cca/mixin/level/common/DataFixTypesMixin";
        fn entry(jar: Vec<u8>, name: &str) -> Vec<u8> {
            let mut zip = zip::ZipArchive::new(Cursor::new(jar)).unwrap();
            let mut bytes = Vec::new();
            zip.by_name(name).unwrap().read_to_end(&mut bytes).unwrap();
            bytes
        }
        let root = PathBuf::from(std::env::var_os("DECAF_BLOCK_CACHE_JARS")?);
        let jar = |name: &str| std::fs::read(root.join(name)).unwrap();
        let cca = entry(
            jar("cardinal-components-api-8.1.0.jar"),
            "META-INF/jars/cardinal-components-level-8.1.0.jar",
        );
        let parsed: BTreeMap<&str, ClassFile> = [
            (MODERNFIX, jar("modernfix-5.27.21-build.1.jar")),
            (CCA, cca),
        ]
        .into_iter()
        .map(|(name, jar)| {
            let bytes = entry(jar, &format!("{name}.class"));
            (name, ClassFile::parse(&bytes).unwrap())
        })
        .collect();
        let selected: BTreeMap<String, BTreeSet<String>> = [MODERNFIX, CCA]
            .map(|mixin| (mixin.to_owned(), [DATA_FIX.to_owned()].into()))
            .into();
        let rows = [MODERNFIX, CCA]
            .map(|mixin| SelectedRow {
                mod_id: "pack".into(),
                mixin: mixin.into(),
                targets: vec![DATA_FIX.into()],
            })
            .into();
        let lookup = |name: &str| parsed.get(name);
        Some(GameMixins::Selected(
            Selection::build(&selected, rows, &lookup).into(),
        ))
    }

    /// JourneyMap's shape against the pinned shims: the record is exact with nothing counted.
    /// Then what must stay refused: placeholders, an object that only looks like the constant,
    /// Mixins that may change the record or the constant, and every storage call.
    #[test]
    #[ignore = "requires pinned Fabric DECAF_MODMETA_SHIMS and DECAF_SCAN_LIBS_CP"]
    fn a_mods_own_type_keeps_its_operands_and_no_data() {
        let Some((vm, out)) = super::super::block_entities::tests::pinned_vm_for_test(
            "bridge::saved_data_types::tests::a_mods_own_type_keeps_its_operands_and_no_data",
            Some((
                "testprobe/SavedDataTypeProbe.java",
                include_str!("../../tests/fixtures/saveddata/SavedDataTypeProbe.java"),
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

            env.call_static_method(PROBE, "answered", "()V", &[])
                .map_err(|_| crate::java_error(env))?;
            with(|s| assert!(s.backend.host().unknown_host_calls().is_empty()));
            assert_eq!(supplier_runs(env), 0);

            let parts: JObjectArray = env
                .call_static_method(PROBE, "parts", "()[Ljava/lang/Object;", &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?
                .into();
            let mut part = |i| env.get_object_array_element(&parts, i).unwrap();
            let [id, supplier, codec, fix] = [part(0), part(1), part(2), part(3)];
            let none = JObject::null();
            let good = [&id, &supplier, &codec, &fix];

            // Placeholders are never stored.
            let unknown_id = placeholder(env, ID_DESC)?;
            let unknown_codec = placeholder(env, FIELDS[2].1)?;
            for parts in [
                [&unknown_id, &supplier, &codec, &fix],
                [&id, &supplier, &unknown_codec, &fix],
            ] {
                let error = make(env, &parts).unwrap_err();
                assert!(error.contains("example/Source"), "{error}");
            }

            // An object of the enum's class that is not its constant, unnamed and then named.
            let forged = env.alloc_object(DATA_FIX).unwrap();
            let option = env.new_string("OPTIONS").unwrap();
            for named in [false, true] {
                if named {
                    env.set_field(
                        &forged,
                        "name",
                        "Ljava/lang/String;",
                        JValue::Object(&option),
                    )
                    .unwrap();
                }
                let before = count();
                let error = make(env, &[&id, &supplier, &codec, &forged]).unwrap_err();
                assert!(error.contains("SavedDataType#<init>"), "{named}: {error}");
                assert_eq!(count(), before + 1, "{named}");
            }

            // A null id is stored. Its hash throws in the game, and is refused here.
            let nameless = make(env, &[&none, &supplier, &codec, &fix])?;
            assert!(read(env, &nameless, 0)?.is_null());
            let before = count();
            assert!(env.call_method(&nameless, "hashCode", "()I", &[]).is_err());
            let _ = crate::java_error(env);
            assert_eq!(count(), before + 1);

            // Mixins: whether a new record with the constant, one with a null and a read answer.
            let made = make(env, &good)?;
            let nothing = || GameMixins::Selected(Default::default());
            for (what, selection, constant, null, reads) in [
                ("not known", GameMixins::Pending, false, false, false),
                ("on the record", unread(OWNER), false, false, false),
                ("on the enum", unread(DATA_FIX), false, true, true),
                ("elsewhere", unread(STORAGE), true, true, true),
                ("none selected", nothing(), true, true, true),
            ] {
                mixins(selection);
                for (parts, exact) in [(good, constant), ([&id, &supplier, &codec, &none], null)] {
                    let before = count();
                    let answer = make(env, &parts);
                    assert_eq!(answer.is_ok(), exact, "{what}: {:?}", answer.err());
                    assert_eq!(count(), before + usize::from(!exact), "{what}");
                }
                for (index, stored) in good.iter().enumerate() {
                    let before = count();
                    let answer = read(env, &made, index);
                    assert_eq!(answer.is_ok(), reads, "{what}: {:?}", answer.as_ref().err());
                    if let Ok(answer) = answer {
                        assert!(env.is_same_object(&answer, stored).unwrap(), "{what}");
                    }
                    assert_eq!(count(), before + usize::from(!reads), "{what}");
                }
            }
            match pack_mixins() {
                Some(selection) => {
                    mixins(selection);
                    let before = count();
                    let answer = make(env, &good)?;
                    let stored = read(env, &answer, 3)?;
                    assert!(env.is_same_object(&stored, &fix).unwrap());
                    assert_eq!(count(), before);
                }
                None => crate::test_skip::skip_missing(
                    "saved_data_types",
                    "needs DECAF_BLOCK_CACHE_JARS for pack Mixins check",
                    &[],
                ),
            }
            mixins(GameMixins::Absent);

            // No saved data: not for this type, nor for one with a null fix, whose operands the
            // host could read and once kept in its memory-only storage.
            let storage = retrying(env, |s, env| {
                let value = Value::Host(HostRef::new(
                    HostKind::GameSingleton,
                    "game/saved-data/storage",
                ));
                s.encode_value(env, value, &format!("L{STORAGE};"))
            })
            .map_err(|fail| format!("{fail:?}"))?;
            let unfixed = make(env, &[&id, &supplier, &codec, &none])?;
            let data = env
                .call_static_method(PROBE, "data", "()Ljava/lang/Object;", &[])
                .and_then(|v| v.l())
                .map_err(|_| crate::java_error(env))?;
            storage_answers_nothing(env, &storage, &made, &data);
            storage_answers_nothing(env, &storage, &unfixed, &data);
            // Nor when the constructor itself was refused.
            mixins(GameMixins::Pending);
            assert!(make(env, &[&id, &supplier, &codec, &none]).is_err());
            mixins(GameMixins::Absent);
            storage_answers_nothing(env, &storage, &unfixed, &data);
            Ok(())
        })
        .unwrap();
        attachment.detach().unwrap();
        // SAFETY: the session has closed and the owner detached.
        unsafe { vm.destroy() }.unwrap();
        std::fs::remove_dir_all(out).unwrap();
    }
}
