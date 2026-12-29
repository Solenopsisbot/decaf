//! Walks of the game's block registry, and lookups of an id it does not have.
//!
//! **A launch answers neither: all of them are counted** ([`STANDING_GAP`]). The machinery below
//! runs only in tests that call `trust_block_registry`. It says what an answer would need, and the
//! report still names the first write that was seen to go missing.
//!
//! BCLib asks every block whether it is `PostInitable`, Beautify looks for its own interface with
//! `BLOCK.stream()`, puzzleslib copies `BLOCK.entrySet()`, and WorldWeaver asks `getOptional` for a
//! block that its mod registers a moment later. Each of these reads the whole registry, so each
//! needs to know all of it. 26.3's bodies (`MappedRegistry`, `Registry`, `Iterable`):
//!
//! - `iterator()` is `Iterators.transform(byId.iterator(), Holder::value)`, and `byId` is a list
//!   that `register` appends to.
//! - `stream()` is `StreamSupport.stream(spliterator(), false)`, over `Iterable`'s own spliterator.
//! - `entrySet()` is an unmodifiable view of `byKey`, a `HashMap` from key to holder.
//! - `getOptional(id)` is `Optional.ofNullable(getValue(id))`.
//!
//! The host knows what the registry holds as long as it has a row for each write
//! (`closed_registry.rs`). This module watches for a write without one:
//!
//! - [`Backend::registry_write_begins`] runs where every routed call enters, and for a call counted
//!   at the mod's own site. [`Backend::registry_write_ends`] runs after the dispatch and knows which
//!   registry was meant. A write that never ends, or ends without a row, closes the answers for the
//!   session, unless its registry is surely another one that nobody listens to.
//! - A mod's code that the game would have run and this launch did not, or not to its end, may have
//!   registered a block. So each of these closes the answers too: an entrypoint that failed (as
//!   Barteringstation's does, whose block the next mod's walk then lacks), any refusal on any
//!   thread, and what [`StdHost::block_registry_unseen`] lists (listeners that ran, counted calls
//!   that were given code).
//! - A registration from a mod's own thread. Its place, and whether a walk sees it, is the
//!   scheduler's choice. A walk asked from such a thread is not answered either.
//! - Fabric's `addAlias` makes a lookup of one id answer another entry, so it ends the lookups. No
//!   alias changes a walk.
//!
//! The rest is as in `registry_keys.rs`: only before the delayed freeze, never after something may
//! have taken an id out, and only with the listed Mixins on the registry's classes.
//!
//! A view (`decaf.rt.RegistryViews`) holds the entries of the moment it was made. The game's see a
//! later write, so one that is used after a write to the registry is counted and refused.
//!
//! `iterator` and `stream` have the order of registration, and are answered only while that is known
//! (`registration_order.rs`). `entrySet` has the order of identity hashes, which no two launches of
//! the game share. It is answered with this JVM's own, and once a mod walks it no order is known
//! any more: the report names the walk, and what the entrypoint registers after it is unordered.
//!
//! [`Writes::close`] keeps the first reason, and the report has it (`block_registry_unknown`). With
//! none, the report has the standing one.
//!
//! What stays different: the iterator's and the entries' classes are Decaf's, not Guava's.
use super::*;
use crate::runtime::StdHost;
use std::sync::atomic::AtomicU64;

const VIEWS: &str = "decaf/rt/RegistryViews";
const BLOCK_DESC: &str = "Lnet/minecraft/world/level/block/Block;";
const KEY_DESC: &str = "Lnet/minecraft/resources/ResourceKey;";
const OWNERS: [&str; 5] = [
    "net/minecraft/core/Registry",
    "net/minecraft/core/WritableRegistry",
    "net/minecraft/core/MappedRegistry",
    "net/minecraft/core/DefaultedRegistry",
    "net/minecraft/core/DefaultedMappedRegistry",
];

/// Why no walk and no absence is answered, whatever the launch has seen. Each of these may register
/// a block and leave no trace in the rows:
///
/// - a handler of a skipped Mixin on another class of the game, say `BlockItem.<init>`,
///   `SlabBlock.<init>` or the head of `Items.<clinit>`;
/// - a flag that a stage left out of the profile would have set;
/// - a `LinkageError` for a class of the game that Decaf lacks, which the mod catches;
/// - a method that a mod overrides and a counted call would have run.
///
/// It can go only when each of these is seen at the time, and before the walk.
const STANDING_GAP: &str = "Decaf may not have run all code that registers a block (skipped \
Mixins, stages or overrides, or a class it lacks)";

/// Changes with every write that begins or ends, in any session of this process.
static WRITES: AtomicU64 = AtomicU64::new(0);

/// Make every view that is held ask again.
pub(super) fn changed() {
    WRITES.fetch_add(1, Ordering::AcqRel);
}

/// Whether `member` may put an entry into a registry.
pub(super) fn writes_registry(member: &MethodRef) -> bool {
    match member.owner.as_str() {
        "net/minecraft/world/level/block/Blocks" => member.name.starts_with("register"),
        owner => {
            OWNERS.contains(&owner)
                && matches!(member.name.as_str(), "register" | "registerForHolder")
        }
    }
}

/// Whether `member` may be Fabric's `FabricRegistry.addAlias`, named through any type that has it.
pub(super) fn adds_alias(member: &MethodRef) -> bool {
    member.name == "addAlias"
        && (OWNERS.contains(&member.owner.as_str())
            || member.owner == "net/fabricmc/fabric/api/event/registry/FabricRegistry")
}

/// Which question `route` asks.
#[derive(Clone, Copy, PartialEq, Debug)]
enum View {
    Iterator,
    Stream,
    EntrySet,
    Lookup,
}

fn view(route: &Route) -> Option<View> {
    let owner = route.member.owner.as_str();
    if route.kind != RouteKind::Virtual || route.is_constructor {
        return None;
    }
    let view = match (route.member.name.as_str(), route.member.descriptor.as_str()) {
        ("iterator", "()Ljava/util/Iterator;") => View::Iterator,
        ("stream", "()Ljava/util/stream/Stream;") => View::Stream,
        ("entrySet", "()Ljava/util/Set;") => View::EntrySet,
        ("getOptional", "(Lnet/minecraft/resources/Identifier;)Ljava/util/Optional;") => {
            View::Lookup
        }
        _ => return None,
    };
    let iterable = view == View::Iterator
        && matches!(owner, "java/lang/Iterable" | "net/minecraft/core/IdMap");
    (iterable || OWNERS.contains(&owner)).then_some(view)
}

pub(super) fn candidate(route: &Route) -> bool {
    view(route).is_some()
}

/// The writes this session cannot account for.
#[derive(Default, Debug)]
pub(super) struct Writes {
    /// How many rows the host had when the write that has not ended began.
    open: Option<usize>,
    /// Why the block registry may hold a block that has no row. Never cleared.
    closed: Option<Arc<str>>,
    /// Some registry may have an alias. Never cleared.
    aliased: bool,
    /// A test asks what the answers would be without [`STANDING_GAP`].
    #[cfg(test)]
    trusted: bool,
}

impl Writes {
    pub(super) fn alias_added(&mut self) {
        self.aliased = true;
    }

    /// The write that has not ended, by how many rows there were when it began.
    pub(super) fn open(&self) -> Option<usize> {
        self.open
    }

    /// The call that ran since [`Self::open`] answered `open` runs again after an initializer.
    /// Whether it is a write, which then has not begun yet.
    pub(super) fn taken_back(&mut self, open: Option<usize>) -> bool {
        std::mem::replace(&mut self.open, open) != open
    }

    /// A write was given up before the host saw it.
    pub(super) fn lost(&mut self) {
        self.close("a registration was given up at a static initializer");
    }

    /// From here on a block may be registered that has no row.
    pub(super) fn close(&mut self, why: &str) {
        if self.closed.is_none() {
            self.closed = Some(why.into());
            changed();
        }
    }

    /// The open write, if any, is over, with `rows` rows. `spares` says that it surely left the
    /// block registry alone.
    fn settle(&mut self, rows: usize, spares: bool) {
        if let Some(before) = self.open.take()
            && rows <= before
            && !spares
        {
            self.close("a registration left no row");
        }
    }
}

impl Backend {
    fn registry_rows(&mut self) -> usize {
        self.session
            .as_mut()
            .map_or(0, |session| session.host_mut().registrations().len())
    }

    /// A call that may write a registry enters. One before it that never ended may have failed
    /// before its dispatch, where the game would have gone on.
    pub(super) fn registry_write_begins(&mut self) {
        let rows = self.registry_rows();
        self.registry_writes.settle(rows, false);
        self.registry_writes.open = Some(rows);
        if off_dispatch_origin().is_some() {
            self.registry_writes
                .close("a mod's own thread registers something");
        }
        changed();
    }

    /// The host answered, counted or refused the write to `registry`.
    pub(super) fn registry_write_ends(&mut self, registry: Option<&Value>) {
        let rows = self.registry_rows();
        let spares = registry.is_some_and(|registry| self.host().write_spares_blocks(registry));
        self.registry_writes.settle(rows, spares);
        changed();
    }

    /// The host counted `member` with these operands. The host itself knows only the descriptor.
    pub(super) fn note_counted_operands(&mut self, member: &MethodRef, args: &[Value]) {
        if args
            .iter()
            .any(|arg| matches!(arg, Value::Host(arg) if arg.kind() == HostKind::Callback))
        {
            self.host().note_unseen_registrar(member, true);
        }
    }
}

/// `Bridge.registryWrites()`.
pub(super) extern "system" fn writes<'l>(_env: JNIEnv<'l>, _class: JClass<'l>) -> jlong {
    WRITES
        .load(Ordering::Acquire)
        .wrapping_add(StdHost::unseen_registrars()) as jlong
}

/// `Bridge.registryViewCurrent(session, rows)`.
pub(super) extern "system" fn view_current<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    session: jlong,
    rows: jint,
) -> jboolean {
    native_call(
        &mut env,
        0,
        |_| "a view of the block registry".into(),
        |state, _| {
            Ok(jboolean::from(
                state.session_id == session as u64
                    && !state.backend.registry_keys_exposed
                    && state.block_registry_unknown().is_none()
                    && usize::try_from(rows)
                        .is_ok_and(|rows| state.backend.host().block_registry_rows() == rows),
            ))
        },
    )
}

/// `Bridge.registryWalkUnordered(session)`.
pub(super) extern "system" fn walk_unordered<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    session: jlong,
) -> jboolean {
    native_call(
        &mut env,
        0,
        |_| "a walk of the block registry's entries".into(),
        |state, _| {
            let current = state.session_id == session as u64;
            if current {
                state
                    .registration_order
                    .walked("entrySet of minecraft:block: identity hash of ResourceKey");
            }
            Ok(jboolean::from(current))
        },
    )
}

/// The bodies an answer stands for, beside the member that was called.
const WALKED: &[(&str, &str, &str)] = &[
    (
        "net/minecraft/core/MappedRegistry",
        "iterator",
        "()Ljava/util/Iterator;",
    ),
    (
        "net/minecraft/core/Holder$Reference",
        "value",
        "()Ljava/lang/Object;",
    ),
];
const LISTED: &[(&str, &str, &str)] = &[
    (
        "net/minecraft/core/MappedRegistry",
        "entrySet",
        "()Ljava/util/Set;",
    ),
    WALKED[1],
];
const LOOKED_UP: &[(&str, &str, &str)] = &[
    (
        "net/minecraft/core/DefaultedMappedRegistry",
        "getOptional",
        "(Lnet/minecraft/resources/Identifier;)Ljava/util/Optional;",
    ),
    (
        "net/minecraft/core/MappedRegistry",
        "getValue",
        "(Lnet/minecraft/resources/Identifier;)Ljava/lang/Object;",
    ),
];

impl State {
    /// Why the block registry may hold a block the host has no row for. There is always a reason:
    /// the first one that was seen, which stays, or else [`STANDING_GAP`].
    pub(crate) fn block_registry_unknown(&mut self) -> Option<Arc<str>> {
        let rows = self.backend.registry_rows();
        self.backend.registry_writes.settle(rows, false);
        if self.backend.registry_writes.closed.is_none() {
            let refused = self
                .ledger
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .refused;
            let why = if refused {
                Some("a call was refused".to_owned())
            } else {
                self.backend.host().block_registry_unseen()
            };
            if let Some(why) = why {
                self.backend.registry_writes.close(&why);
            }
        }
        #[cfg(test)]
        if self.backend.registry_writes.trusted {
            return self.backend.registry_writes.closed.clone();
        }
        let seen = self.backend.registry_writes.closed.clone();
        Some(seen.unwrap_or_else(|| STANDING_GAP.into()))
    }

    /// Set [`STANDING_GAP`] aside, and take back what closed the answers, for a test of what the
    /// views would answer and of what the writes are seen to do.
    #[cfg(test)]
    pub(super) fn trust_block_registry(&mut self) {
        self.backend.registry_writes.trusted = true;
        self.backend.registry_writes.closed = None;
        self.ledger
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .refused = false;
    }

    /// `failures` are the failures of the launch so far. The game would have run what each of them
    /// left out, or the rest of it, so it may hold blocks that this launch does not.
    pub(crate) fn note_launch_failures(&mut self, failures: &[String]) {
        if let Some(first) = failures.first() {
            let first = first.lines().next().unwrap_or_default();
            self.backend
                .registry_writes
                .close(&format!("after a failure: {first}"));
        }
    }

    /// The answer to `route` on the block registry, when all it holds is known. `None` leaves the
    /// call to the host, which counts what it cannot answer.
    pub(super) fn registry_view<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        registry: Option<&Value>,
        argument: Option<&Value>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let (Some(view), Some(registry)) = (view(route), registry) else {
            return Ok(None);
        };
        let games = self
            .handles
            .id(registry)
            .is_some_and(|id| !self.handles.java_origin(id));
        if !games
            || self.backend.host_only
            || self.backend.registry_keys_exposed
            || !self.entity_types_open()
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
            || off_dispatch_origin().is_some()
            || self.block_registry_unknown().is_some()
        {
            return Ok(None);
        }
        if view == View::Lookup {
            if self.backend.registry_writes.aliased
                || !argument.is_some_and(|id| {
                    self.backend
                        .host()
                        .block_registry_lacks(registry, id, &java_allocated)
                })
                || !self.registry_keys_unedited(env)?
            {
                return Ok(None);
            }
            self.backend.host_calls += 1;
            self.backend.note_hooked_members(LOOKED_UP);
            return Ok(Some(Produced::Value(
                StdHost::absent_entry(),
                Arc::clone(&route.result),
            )));
        }
        if view != View::EntrySet && !self.registry_walk_known("minecraft:block") {
            return Ok(None);
        }
        let Some(entries) = self
            .backend
            .host()
            .block_registry_walk(registry, &java_allocated)
        else {
            return Ok(None);
        };
        if !self.registry_keys_unedited(env)? {
            return Ok(None);
        }
        let rows = self.backend.host().block_registry_rows() as jint;
        let length = entries.len() as i32;
        let blocks = env.new_object_array(length, "java/lang/Object", JObject::null())?;
        let keys = if view == View::EntrySet {
            env.new_object_array(length, "java/lang/Object", JObject::null())?
        } else {
            JObjectArray::from(JObject::null())
        };
        for (index, (id, block)) in entries.into_iter().enumerate() {
            let object = self.encode_value(env, block, BLOCK_DESC)?;
            env.set_object_array_element(&blocks, index as i32, &object)?;
            env.delete_local_ref(object)?;
            if view == View::EntrySet {
                let key = StdHost::block_registry_key(&id);
                let key = self.encode_value(env, key, KEY_DESC)?;
                env.set_object_array_element(&keys, index as i32, &key)?;
                env.delete_local_ref(key)?;
            }
        }
        let (factory, result) = match view {
            View::Iterator => ("iterator", "Ljava/util/Iterator;"),
            View::Stream => ("stream", "Ljava/util/stream/Stream;"),
            View::EntrySet => ("entrySet", "Ljava/util/Set;"),
            View::Lookup => unreachable!("answered above"),
        };
        let answer = env
            .call_static_method(
                VIEWS,
                factory,
                format!("(JI[Ljava/lang/Object;[Ljava/lang/Object;){result}"),
                &[
                    JValue::Long(self.session_id as jlong),
                    JValue::Int(rows),
                    JValue::Object(&keys),
                    JValue::Object(&blocks),
                ],
            )?
            .l()?;
        self.backend.host_calls += 1;
        self.backend.note_hooked_members(match view {
            View::EntrySet => LISTED,
            _ => WALKED,
        });
        Ok(Some(Produced::GlobalObject(answer)))
    }
}
