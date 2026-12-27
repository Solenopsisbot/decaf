//! A server's saved data (`SavedDataStorage`) for Java callbacks.
//!
//! Mods keep per-world state as a `SavedData` subclass behind a
//! `SavedDataType(id, constructor, codec, dataFixType)`, reached through
//! `server.getDataStorage()`. Measured on the corpus' listening jars
//! (7 November 2026, 204 jars on five dedicated servers with fight bots),
//! `getDataStorage` was the most common façade refusal: 8 callbacks in
//! graves, baguettelib, journeymap, MoogsPaths and icy's better horses.
//!
//! **The server's only.** In 26.3 `MinecraftServer` builds one storage over
//! `getLevelPath(LevelResource.DATA)`, and every `ServerChunkCache` builds
//! another over `getDimensionPath(dimension).resolve("data")`, which is what
//! `ServerLevel.getDataStorage()` answers. So no level, the overworld
//! included, shares the server's storage or another level's. A level's holds
//! that dimension's own files, which nothing here reads, so the call on a
//! level is counted and refused (`events.rs`, `game_hooks.rs`).
//!
//! The storage answers as vanilla's does on the server thread:
//!
//! - `new SavedDataType(...)` keeps its id, constructor and codec by the
//!   object's marker ([`SavedDataState::init`]); `id()`, `constructor()`,
//!   `codec()`, `dataFixType()`, `equals` and `hashCode` (by id, as the
//!   record's own) answer from them.
//! - `get(type)` is the object `set` or `computeIfAbsent` stored for the
//!   type's id, or `null`; `set(type, data)` stores it.
//! - `computeIfAbsent(type)` is `get`, then (when absent) the type's
//!   constructor supplier run by the interpreter and `set`
//!   ([`Runtime::invoke_saved_data`]), exactly vanilla's order. The
//!   interpreter runs it because the host cannot call back into the jar.
//! - `setDirty()`, `setDirty(boolean)` and `isDirty()` keep the flag of a
//!   `SavedData` object.
//!
//! **Not persisted yet.** Vanilla reads `data/<namespace>/<path>.dat` the
//! first time a type is asked for and writes the dirty ones on save. Both go
//! through the type's `Codec`, which the interpreter holds only as an opaque
//! value, so this storage starts every server empty, as on a new world, and
//! keeps the data for the life of the jar's resident host. A save or a
//! `scheduleSave` call refuses by name rather than pretending to write.

use std::collections::{BTreeMap, BTreeSet};

use crate::runtime::{Host, MethodRef, NativeError, Runtime, Value, expect_ref, stable_hash};

/// The storage marker `MinecraftServer.getDataStorage()` answers. Never a level's.
pub(crate) const STORAGE: &str = "game/saved-data/storage";
const STORAGE_CLASS: &str = "net/minecraft/world/level/storage/SavedDataStorage";
const TYPE_CLASS: &str = "net/minecraft/world/level/saveddata/SavedDataType";
const SAVED_DATA_CLASS: &str = "net/minecraft/world/level/saveddata/SavedData";
const TYPE_INIT: &str = "(Lnet/minecraft/resources/Identifier;Ljava/util/function/Supplier;Lcom/mojang/serialization/Codec;Lnet/minecraft/util/datafix/DataFixTypes;)V";
const TYPE_ARG: &str = "(Lnet/minecraft/world/level/saveddata/SavedDataType;)";

/// Cardinal Components 8.1.0's only handler on `SavedData` (javap): at `isDirty`'s `RETURN` it
/// answers `true` for a `ScoreboardSaveData`, and leaves every other receiver's answer alone. It
/// merges nothing else. Known by the SHA-256 of its class.
const CCA: &str = "org/ladysnake/cca/mixin/scoreboard/MixinSavedData";
const CCA_SHA256: [u8; 32] = [
    0x9f, 0xbf, 0x60, 0x73, 0x0b, 0x1f, 0x25, 0x3c, 0xce, 0xa7, 0x22, 0x47, 0xfe, 0x2d, 0x95, 0x98,
    0xd3, 0x27, 0x2f, 0xff, 0xe2, 0x25, 0x33, 0x33, 0x13, 0x89, 0xa6, 0xd0, 0xe8, 0x5a, 0x4d, 0x33,
];

/// Saved data objects a jar's storage holds before the first `set` is
/// refused: a bound on a callback that would mint types without end.
const MAX_SAVED_DATA: usize = 4096;

/// One `new SavedDataType(...)`.
#[derive(Clone, Debug, PartialEq)]
struct SavedType {
    /// `namespace:path`.
    id: String,
    id_value: Value,
    constructor: Value,
    codec: Value,
    fix: Value,
}

/// The saved data one jar's resident host holds.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct SavedDataState {
    /// Every `SavedDataType` the jar built, by object marker.
    types: BTreeMap<String, SavedType>,
    /// The stored data by type id.
    data: BTreeMap<String, Value>,
    /// The markers of `SavedData` objects whose dirty flag is set.
    dirty: BTreeSet<String>,
}

fn id_of(value: &Value) -> Option<String> {
    crate::runtime::host_ids::identifier_key(value).map(str::to_owned)
}

impl SavedDataState {
    /// The server stopped (`StdHost::end_server`): the next server's `SavedDataStorage` is a
    /// new one (`MinecraftServer` builds it with its levels), so it holds none of this server's
    /// data, and `get(type)` there is `null` until the next server sets one. The types stay
    /// (`new SavedDataType(...)` objects are the jar's, usually static constants), and so does
    /// each data object's dirty flag: it is the object's own, keyed by the object, so it never
    /// answers for another server's object.
    pub(crate) fn end_server(&mut self) {
        self.data.clear();
    }

    /// Every marker this state holds, for the heap's collector: stored data
    /// and the types' suppliers and codecs must outlive the call that built
    /// them.
    pub(crate) fn root_texts<'a>(&'a self, out: &mut Vec<&'a str>) {
        let mut value = |value: &'a Value| {
            if let Value::Ref(Some(text)) = value {
                out.push(text);
            }
        };
        for (marker, saved) in &self.types {
            let _ = marker;
            value(&saved.constructor);
            value(&saved.codec);
            value(&saved.fix);
        }
        self.data.values().for_each(value);
        out.extend(self.types.keys().map(String::as_str));
    }

    /// The type a `SavedDataType` argument names.
    fn type_of(&self, value: &Value) -> Option<&SavedType> {
        self.types.get(expect_ref(value)?)
    }

    /// Answer a call this state owns, or `None` for any other.
    pub(crate) fn call(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        let text = crate::runtime::game_object::text(receiver)?;
        let name = r.name.as_str();
        let descriptor = r.descriptor.as_str();
        if r.owner == TYPE_CLASS && name == "<init>" {
            if descriptor != TYPE_INIT {
                return Some(Err(NativeError::UnknownHostCall(r.clone())));
            }
            let [id_value, constructor, codec, fix] = args else {
                return Some(Err(NativeError::UnknownHostCall(r.clone())));
            };
            let Some(id) = id_of(id_value) else {
                return Some(Err(NativeError::Metadata(format!(
                    "SavedDataType built with an id the façade cannot read: {id_value:?}"
                ))));
            };
            self.types.insert(
                text.clone(),
                SavedType {
                    id,
                    id_value: id_value.clone(),
                    constructor: constructor.clone(),
                    codec: codec.clone(),
                    fix: fix.clone(),
                },
            );
            return Some(Ok(Value::Void));
        }
        if let Some(saved) = self.types.get(text) {
            return Some(match (name, descriptor) {
                ("id", "()Lnet/minecraft/resources/Identifier;") => Ok(saved.id_value.clone()),
                ("constructor", "()Ljava/util/function/Supplier;") => Ok(saved.constructor.clone()),
                ("codec", "()Lcom/mojang/serialization/Codec;") => Ok(saved.codec.clone()),
                ("dataFixType", "()Lnet/minecraft/util/datafix/DataFixTypes;") => {
                    Ok(saved.fix.clone())
                }
                // The record's `equals`/`hashCode` read the id only.
                ("hashCode", "()I") => Ok(Value::Int(stable_hash(&saved.id))),
                ("equals", "(Ljava/lang/Object;)Z") => {
                    let same = args
                        .first()
                        .and_then(|other| self.type_of(other))
                        .is_some_and(|other| other.id == saved.id);
                    Ok(Value::Int(i32::from(same)))
                }
                ("toString", "()Ljava/lang/String;") => {
                    Ok(Value::Ref(Some(format!("SavedDataType[{}]", saved.id))))
                }
                _ => Err(NativeError::UnknownHostCall(r.clone())),
            });
        }
        if text == STORAGE {
            let saved = args.first().and_then(|arg| self.type_of(arg)).cloned();
            return Some(match (name, saved) {
                ("get", Some(saved)) if descriptor.starts_with(TYPE_ARG) => Ok(self
                    .data
                    .get(&saved.id)
                    .cloned()
                    .unwrap_or(Value::Ref(None))),
                ("set", Some(saved))
                    if descriptor
                        == "(Lnet/minecraft/world/level/saveddata/SavedDataType;Lnet/minecraft/world/level/saveddata/SavedData;)V" =>
                {
                    let Some(data) = args.get(1).filter(|v| **v != Value::Ref(None)) else {
                        return Some(Err(NativeError::Metadata(format!(
                            "SavedDataStorage.set({}) with null data",
                            saved.id
                        ))));
                    };
                    if !self.data.contains_key(&saved.id) && self.data.len() >= MAX_SAVED_DATA {
                        return Some(Err(NativeError::Metadata(format!(
                            "a jar's saved data passed {MAX_SAVED_DATA} types"
                        ))));
                    }
                    self.data.insert(saved.id, data.clone());
                    Ok(Value::Void)
                }
                // `computeIfAbsent` is the interpreter's (it runs the
                // supplier); one reaching here had no type the façade knows.
                _ => Err(NativeError::UnknownHostCall(r.clone())),
            });
        }
        // `SavedData`'s own members on a jar's subclass object.
        let flag = match (name, descriptor) {
            ("setDirty", "()V") => Some(true),
            ("setDirty", "(Z)V") => Some(matches!(args.first(), Some(Value::Int(v)) if *v != 0)),
            ("isDirty", "()Z") => None,
            _ => return None,
        };
        let known = r.owner == SAVED_DATA_CLASS || self.data.values().any(|v| v == receiver);
        if !known {
            return None;
        }
        Some(Ok(match flag {
            Some(true) => {
                self.dirty.insert(text.clone());
                Value::Void
            }
            Some(false) => {
                self.dirty.remove(text);
                Value::Void
            }
            None => Value::Int(i32::from(self.dirty.contains(text))),
        }))
    }
}

impl crate::runtime::StdHost {
    /// Whether `SavedData`'s constructor, its three methods and its `dirty` field are 26.3's for
    /// an object that is no `ScoreboardSaveData`. The field is not final and an added method could
    /// store it unseen, so every Mixin selected for the class must be one that was read whole
    /// ([`CCA`]). `Absent`: true; `Pending`: false.
    pub fn jvm_saved_data_exact(&self) -> bool {
        match self.game_mixins() {
            crate::runtime::GameMixins::Absent => true,
            crate::runtime::GameMixins::Pending => false,
            crate::runtime::GameMixins::Selected(selection) => {
                selection.complete(SAVED_DATA_CLASS)
                    && !selection
                        .unlisted()
                        .iter()
                        .any(|row| row.targets.iter().any(|t| t == SAVED_DATA_CLASS))
                    && selection.on(SAVED_DATA_CLASS).iter().all(|selected| {
                        selected.summary.mixin == CCA
                            && self.launch_mixin_is(CCA, &CCA_SHA256)
                            && self.mixin_plugin_edits_harmless(CCA)
                    })
            }
        }
    }
}

/// Whether a call belongs to the saved-data façade: a hook-tier host passes
/// these to the jar's bootstrap host, which keeps the state.
pub(crate) fn owns_call(r: &MethodRef, receiver: Option<&str>) -> bool {
    matches!(
        r.owner.as_str(),
        STORAGE_CLASS | TYPE_CLASS | SAVED_DATA_CLASS
    ) || receiver == Some(STORAGE)
}

impl<H: Host> Runtime<'_, H> {
    /// `SavedDataStorage.computeIfAbsent(type)`: vanilla's `get`, then the
    /// type's constructor and `set` when nothing is stored. `None` for every
    /// other call.
    pub(crate) fn invoke_saved_data(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        if r.name != "computeIfAbsent"
            || r.descriptor
                != "(Lnet/minecraft/world/level/saveddata/SavedDataType;)Lnet/minecraft/world/level/saveddata/SavedData;"
        {
            return Ok(None);
        }
        let (Some(storage), [saved_type]) = (receiver, args) else {
            return Ok(None);
        };
        if crate::runtime::game_object::text(storage).map(String::as_str) != Some(STORAGE) {
            return Ok(None);
        }
        let call = |name: &str, descriptor: &str, owner: &str| MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        };
        let get = call(
            "get",
            "(Lnet/minecraft/world/level/saveddata/SavedDataType;)Lnet/minecraft/world/level/saveddata/SavedData;",
            STORAGE_CLASS,
        );
        let current = self
            .host
            .invoke_instance(&get, storage, std::slice::from_ref(saved_type))?;
        if current != Value::Ref(None) {
            return Ok(Some(current));
        }
        let constructor = self.host.invoke_instance(
            &call("constructor", "()Ljava/util/function/Supplier;", TYPE_CLASS),
            saved_type,
            &[],
        )?;
        let Some(created) = self.invoke_callback(&constructor, &[])? else {
            return Err(NativeError::Metadata(format!(
                "SavedDataType constructor is not a callback the interpreter can run: {constructor:?}"
            )));
        };
        self.host.invoke_instance(
            &call(
                "set",
                "(Lnet/minecraft/world/level/saveddata/SavedDataType;Lnet/minecraft/world/level/saveddata/SavedData;)V",
                STORAGE_CLASS,
            ),
            storage,
            &[saved_type.clone(), created.clone()],
        )?;
        Ok(Some(created))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    /// A game object's handle (`game/…`), else the text (a jar object).
    fn marker(text: &str) -> Value {
        crate::runtime::game_object::value(text).unwrap_or_else(|| Value::Ref(Some(text.into())))
    }

    fn build(state: &mut SavedDataState, object: &str, id: &str) {
        let init = call(TYPE_CLASS, "<init>", TYPE_INIT);
        let args = [
            crate::runtime::host_ids::identifier_of_text(id),
            crate::runtime::callback_marker::test_token("demo/Data::new"),
            crate::runtime::host_codec::opaque_codec("com/mojang/serialization/Codec"),
            Value::Ref(None),
        ];
        assert_eq!(
            state.call(&init, &marker(object), &args).unwrap().unwrap(),
            Value::Void
        );
    }

    #[test]
    fn get_answers_what_set_stored_for_the_types_id() {
        let mut state = SavedDataState::default();
        // Graves builds a new `SavedDataType` on every call; two objects with
        // one id are one entry, as the record's `equals` makes them.
        build(
            &mut state,
            "net/minecraft/world/level/saveddata/SavedDataType#1",
            "graves:graves",
        );
        build(
            &mut state,
            "net/minecraft/world/level/saveddata/SavedDataType#2",
            "graves:graves",
        );
        let storage = marker(STORAGE);
        let get = call(
            STORAGE_CLASS,
            "get",
            "(Lnet/minecraft/world/level/saveddata/SavedDataType;)Lnet/minecraft/world/level/saveddata/SavedData;",
        );
        let first = marker("net/minecraft/world/level/saveddata/SavedDataType#1");
        let second = marker("net/minecraft/world/level/saveddata/SavedDataType#2");
        assert_eq!(
            state
                .call(&get, &storage, std::slice::from_ref(&first))
                .unwrap()
                .unwrap(),
            Value::Ref(None)
        );
        let set = call(
            STORAGE_CLASS,
            "set",
            "(Lnet/minecraft/world/level/saveddata/SavedDataType;Lnet/minecraft/world/level/saveddata/SavedData;)V",
        );
        state
            .call(
                &set,
                &storage,
                &[first, marker("eu/pb4/graves/GraveManager#4")],
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            state.call(&get, &storage, &[second]).unwrap().unwrap(),
            marker("eu/pb4/graves/GraveManager#4")
        );
    }

    /// The next server's storage holds none of the stopped one's data (`StdHost::end_server`,
    /// B1 of the r22 review: world 2's `getDataStorage().get(type)` answered world 1's object):
    /// `get` is `null` there, while the type the jar built still answers and stores the next
    /// server's object.
    #[test]
    fn the_next_servers_storage_starts_empty() {
        let mut host = crate::runtime::StdHost::new();
        let state = &mut host.saved_data;
        let ty = "net/minecraft/world/level/saveddata/SavedDataType#1";
        build(state, ty, "graves:graves");
        let storage = marker(STORAGE);
        let get = call(
            STORAGE_CLASS,
            "get",
            "(Lnet/minecraft/world/level/saveddata/SavedDataType;)Lnet/minecraft/world/level/saveddata/SavedData;",
        );
        let set = call(
            STORAGE_CLASS,
            "set",
            "(Lnet/minecraft/world/level/saveddata/SavedDataType;Lnet/minecraft/world/level/saveddata/SavedData;)V",
        );
        let world_one = marker("eu/pb4/graves/GraveManager#4");
        state
            .call(&set, &storage, &[marker(ty), world_one.clone()])
            .unwrap()
            .unwrap();
        assert_eq!(
            state.call(&get, &storage, &[marker(ty)]).unwrap().unwrap(),
            world_one
        );
        host.end_server();
        let state = &mut host.saved_data;
        assert_eq!(
            state.call(&get, &storage, &[marker(ty)]).unwrap().unwrap(),
            Value::Ref(None),
            "world 2's storage read world 1's data"
        );
        let world_two = marker("eu/pb4/graves/GraveManager#9");
        state
            .call(&set, &storage, &[marker(ty), world_two.clone()])
            .unwrap()
            .unwrap();
        assert_eq!(
            state.call(&get, &storage, &[marker(ty)]).unwrap().unwrap(),
            world_two
        );
    }

    /// 26.3 gives the server and each dimension a storage of its own. The server's keeps
    /// answering what it holds; a level's call never reaches it, in a firing or outside one.
    #[test]
    fn a_levels_storage_is_counted_and_refused_not_the_servers() {
        use crate::runtime::Host as _;
        let get_storage = |owner: &str| {
            call(
                owner,
                "getDataStorage",
                "()Lnet/minecraft/world/level/storage/SavedDataStorage;",
            )
        };
        let on_server = get_storage("net/minecraft/server/MinecraftServer");
        let on_level = get_storage("net/minecraft/server/level/ServerLevel");
        let mut host = crate::runtime::StdHost::with_counted_history();
        let ty = "net/minecraft/world/level/saveddata/SavedDataType#1";
        build(&mut host.saved_data, ty, "graves:graves");
        let mut counted = 0;
        for firing in [false, true] {
            if firing {
                host.game_event = Some(Box::new(crate::runtime::events::EventFiring::new(
                    crate::runtime::events::GameEvent::LevelTickStart,
                    crate::runtime::events::EventFacade::default().into(),
                    Default::default(),
                )));
                let storage = host
                    .invoke_instance(&on_server, &marker("game/server"), &[])
                    .unwrap();
                assert_eq!(storage, marker(STORAGE));
                let set = call(
                    STORAGE_CLASS,
                    "set",
                    "(Lnet/minecraft/world/level/saveddata/SavedDataType;Lnet/minecraft/world/level/saveddata/SavedData;)V",
                );
                let data = marker("eu/pb4/graves/GraveManager#4");
                host.invoke_instance(&set, &storage, &[marker(ty), data])
                    .unwrap();
            }
            for level in ["minecraft:overworld", "minecraft:the_nether", "demo:moon"] {
                let level = marker(&format!("game/level/{level}"));
                let answer = host.invoke_instance(&on_level, &level, &[]);
                assert!(
                    matches!(&answer, Err(NativeError::UnknownHostCall(r)) if *r == on_level),
                    "{firing} {level:?}: {answer:?}"
                );
                counted += 1;
                assert_eq!(host.counted_unknown_method_calls(&on_level), counted);
            }
        }
        assert_eq!(host.unknown_host_call_count(), counted);
        // The server's data is as it was.
        let get = call(
            STORAGE_CLASS,
            "get",
            "(Lnet/minecraft/world/level/saveddata/SavedDataType;)Lnet/minecraft/world/level/saveddata/SavedData;",
        );
        assert_eq!(
            host.invoke_instance(&get, &marker(STORAGE), &[marker(ty)])
                .unwrap(),
            marker("eu/pb4/graves/GraveManager#4")
        );
    }

    #[test]
    fn dirty_flags_follow_set_dirty_and_unknown_members_refuse() {
        let mut state = SavedDataState::default();
        let data = marker("demo/Data#3");
        let dirty = call(SAVED_DATA_CLASS, "isDirty", "()Z");
        assert_eq!(
            state.call(&dirty, &data, &[]).unwrap().unwrap(),
            Value::Int(0)
        );
        state
            .call(&call(SAVED_DATA_CLASS, "setDirty", "()V"), &data, &[])
            .unwrap()
            .unwrap();
        assert_eq!(
            state.call(&dirty, &data, &[]).unwrap().unwrap(),
            Value::Int(1)
        );
        state
            .call(
                &call(SAVED_DATA_CLASS, "setDirty", "(Z)V"),
                &data,
                &[Value::Int(0)],
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            state.call(&dirty, &data, &[]).unwrap().unwrap(),
            Value::Int(0)
        );
        // Saving is not modelled: it refuses by name.
        let save = call(STORAGE_CLASS, "saveAndJoin", "()V");
        assert!(state.call(&save, &marker(STORAGE), &[]).unwrap().is_err());
        // A call on an object the state does not know is not its own.
        assert!(
            state
                .call(
                    &call("demo/Data", "setDirty", "()V"),
                    &marker("demo/Other#1"),
                    &[]
                )
                .is_none()
        );
    }

    /// The JVM's own flag is answered beside the one Mixin that was read, and no other.
    #[test]
    fn only_the_reviewed_mixin_may_stand_on_the_jvm_flag() {
        use crate::runtime::hotspot_api::blocks::selected::{LaunchClasses, MixinInterfaces};
        use crate::runtime::{GameMixins, Selection, StdHost};
        let exact = |mixins: &[&str], digest: [u8; 32], idle: bool, whole: bool| {
            let rows = mixins
                .iter()
                .map(|mixin| ((*mixin).to_owned(), [SAVED_DATA_CLASS.to_owned()].into()))
                .collect();
            let mut selection = Selection::build(&rows, vec![], &|_| None);
            let mut launch = LaunchClasses::default();
            for mixin in mixins {
                let edges = MixinInterfaces {
                    is_interface: false,
                    accessor: false,
                    declared: vec![],
                    soft: vec![],
                };
                launch.mixins.insert((*mixin).to_owned(), (digest, edges));
                if idle {
                    selection.graph.harmless.insert((*mixin).to_owned());
                }
            }
            selection.launch_classes = Some(launch);
            if !whole {
                selection.mark_incomplete(&[SAVED_DATA_CLASS.to_owned()].into());
            }
            let mut host = StdHost::new();
            host.install_game_mixins(GameMixins::Selected(selection.into()));
            host.jvm_saved_data_exact()
        };
        assert!(exact(&[], CCA_SHA256, true, true));
        assert!(exact(&[CCA], CCA_SHA256, true, true));
        // Another file, a plugin that may edit, another Mixin, and one that may be unseen.
        assert!(!exact(&[CCA], [0; 32], true, true));
        assert!(!exact(&[CCA], CCA_SHA256, false, true));
        assert!(!exact(&["demo/Flag"], CCA_SHA256, true, true));
        assert!(!exact(&[CCA, "demo/Flag"], CCA_SHA256, true, true));
        assert!(!exact(&[], CCA_SHA256, true, false));
        let mut host = StdHost::new();
        assert!(host.jvm_saved_data_exact());
        host.install_game_mixins(GameMixins::Pending);
        assert!(!host.jvm_saved_data_exact());
    }
}
