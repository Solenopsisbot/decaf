//! NeoForge data attachments on players, bridged onto the game's attachment store
//! (`docs/attachments-design.md`, slice 1; the runtime side is `runtime::neoforge_attachments`).
//!
//! The runtime keeps each jar's Java attachment types and the live Java objects, and runs the
//! mod's own codec. The game's store is authoritative for whether a player has a value and for
//! the bytes it saves. Around each batch of Java calls in a hook that has a `ServerHost`:
//!
//! 1. [`open`] reads every online player's entry for each of the jar's registered types into a
//!    snapshot the runtime answers holder calls from: absent, one of this jar's values (the
//!    [`GameAttachment::Java`] marker this bridge stored, by token), or a saved compound not
//!    decoded yet;
//! 2. the listeners (or the command) run;
//! 3. [`close`] lets the runtime re-encode every live value (R1, departure D4), then applies the
//!    runtime's journal of `store`/`discard` calls to the game's store.
//!
//! The game reaches a value only through a typed [`AttachmentKey`] its registration issued
//! (since sdk-814d486; the string-keyed store is the engine's own). [`register_keys`] declares
//! one game attachment type per bridged Java id in `Hooks::register`, after the jars ran their
//! `RegisterEvent`: persistent when NeoForge's is (`serialize`), copied on death when NeoForge's
//! is (`copyOnDeath`), never synced (D5). The game can declare an id only in a namespace this
//! mod owns or serves; a jar type outside them has no key, and every holder call on it is
//! refused by name (counted) instead of being answered.
//!
//! The value under a key is a [`GameAttachment`]: the Java object itself never leaves the
//! runtime. Its codec saves the compound the Java codec last wrote (R1), which the game keeps
//! under the id in its own envelope (D1), and reads a saved compound back as
//! [`GameAttachment::Saved`] for the runtime to decode with the jar's codec.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

use mod_api::{
    AttachmentCodec, AttachmentDescriptor, AttachmentError, AttachmentKey, CodecContext, Compound,
    Holder, Host, OriginalPlayer, Registrar, ServerHost, Tag,
};

use crate::runtime::neoforge_attachments::{StoreEntry, StoreWrite};
use crate::runtime::{ExecutionBudget, NativeJar, Nbt, NbtCompound, StdHost};
use crate::{JAR_BUDGET, LOG};

/// The value this bridge keeps in the game's store under a jar attachment's id.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum GameAttachment {
    /// One of a jar's live Java values: which jar's runtime holds the object, the token it was
    /// stored with, and the saved form the Java codec last wrote (`None`: nothing to save). A
    /// later batch whose snapshot finds the same jar and token knows the runtime's object is
    /// current.
    Java {
        jar: String,
        token: u64,
        encoded: Option<Compound>,
    },
    /// A saved compound the game read back (a restart's save, a respawn's death copy) that no
    /// jar has decoded yet: the runtime decodes it with the jar's own codec.
    Saved(Compound),
}

/// A lifecycle step the runtime must take inside a batch, before the listeners run.
#[derive(Clone, Copy)]
pub(crate) enum Lifecycle<'a> {
    None,
    /// A player joined: saved values decode now (D3) and the initial self-sync is counted.
    Joined(u128),
    /// A player's data was copied to their new player; `true` for a death. The old player the
    /// game lends for the hook is read into the batch before the copy step (`getOriginal`).
    Cloned(u128, bool, &'a dyn OriginalEntries),
    /// A player respawned or changed dimension: NeoForge re-syncs the player to itself.
    Resynced(u128),
    /// A player left: the runtime's objects for them are dropped after the batch.
    Left(u128),
}

type Keys = BTreeMap<String, AttachmentKey<GameAttachment>>;

/// The keys [`register_keys`] was issued this installation, by Java id (`ns:path`): declared on
/// the registration thread, read by the server's hooks.
#[cfg(not(test))]
static KEYS: Mutex<Keys> = Mutex::new(BTreeMap::new());

// The API's test installations are per test thread, so the keys they issue are too: tests run
// in parallel and each installs its own parts.
#[cfg(test)]
thread_local! {
    static KEYS: RefCell<Keys> = const { RefCell::new(BTreeMap::new()) };
}

/// The key the game issued for `id`, if it declared one.
fn key(id: &str) -> Option<AttachmentKey<GameAttachment>> {
    #[cfg(not(test))]
    return KEYS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(id)
        .cloned();
    #[cfg(test)]
    return KEYS.with_borrow(|keys| keys.get(id).cloned());
}

/// Replace the issued keys with a new installation's.
fn set_keys(keys: Keys) {
    #[cfg(not(test))]
    {
        *KEYS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = keys;
    }
    #[cfg(test)]
    KEYS.with_borrow_mut(|installed| *installed = keys);
}

/// The game's codec for every persistent bridged type: the saved form is exactly the compound
/// the jar's codec last wrote (or a saved compound passed through unread); `Ok(None)` (nothing
/// saved) for a value whose encode produced no bytes, as NeoForge leaves such a key out.
const CODEC: AttachmentCodec<GameAttachment> = AttachmentCodec {
    encode: encode_saved_form,
    decode: decode_saved_form,
};

fn encode_saved_form(
    value: &GameAttachment,
    _: &CodecContext,
) -> Result<Option<Compound>, AttachmentError> {
    Ok(match value {
        GameAttachment::Java { encoded, .. } => encoded.clone(),
        GameAttachment::Saved(saved) => Some(saved.clone()),
    })
}

fn decode_saved_form(
    saved: &Compound,
    _: &CodecContext,
) -> Result<GameAttachment, AttachmentError> {
    Ok(GameAttachment::Saved(saved.clone()))
}

/// The types' default. The bridge never reads a value that inserts one (it reads with
/// `get_existing`, which never inserts), and no other mod is given these keys.
fn unread_default() -> GameAttachment {
    GameAttachment::Saved(Compound::new())
}

/// One Java attachment type the jars registered, as [`register_keys`] declares it.
pub(crate) struct KeySpec<'a> {
    pub(crate) jar: &'a str,
    pub(crate) id: &'a str,
    pub(crate) serializable: bool,
    pub(crate) copy_on_death: bool,
}

/// Declare the game attachment type of every bridged Java id (`Hooks::register`, after the jars
/// ran NeoForge's `RegisterEvent`), and keep the issued keys for the batches. `may_declare` says
/// whether the game lets this mod declare an id (its namespace is owned or served: a refused
/// declaration would fail the whole installation). An id two jars registered is declared once,
/// for the first; the second jar's values are another jar's under the same key (`Foreign`), as
/// two NeoForge mods registering one id would collide.
pub(crate) fn register_keys<'a>(
    registrar: &mut dyn Registrar,
    specs: impl IntoIterator<Item = KeySpec<'a>>,
    may_declare: impl Fn(&str) -> bool,
) {
    let mut keys = BTreeMap::new();
    for spec in specs {
        if keys.contains_key(spec.id) {
            log::warn!(
                "{LOG}: {}: attachment type {} is registered by another jar too; only the first \
                 is declared to the game",
                spec.jar,
                spec.id
            );
            continue;
        }
        if !may_declare(spec.id) {
            log::info!(
                "{LOG}: {}: attachment type {} not declared to the game: its namespace is \
                 neither owned nor served by {}; its holder calls are refused (run tools/bake.py)",
                spec.jar,
                spec.id,
                crate::content::MOD_ID
            );
            continue;
        }
        let mut descriptor = AttachmentDescriptor::new(interned(spec.id), unread_default);
        if spec.serializable {
            descriptor = descriptor.serialize(CODEC);
            if spec.copy_on_death {
                descriptor = descriptor.copy_on_death();
            }
        }
        match registrar.register_attachment_type(descriptor) {
            Ok(key) => {
                keys.insert(spec.id.to_owned(), key);
            }
            Err(error) => log::warn!(
                "{LOG}: {}: attachment type {} refused by the game: {error}",
                spec.jar,
                spec.id
            ),
        }
    }
    set_keys(keys);
}

/// Why calls on `id` are refused when the game issued no key for it.
fn undeclared(id: &str) -> StoreEntry {
    StoreEntry::Unreadable(format!(
        "{id} has no game attachment type (its namespace is neither owned nor served by {})",
        crate::content::MOD_ID
    ))
}

/// The game's `namespace`/`name` of a registered id.
#[cfg(test)]
fn split_id(id: &str) -> (&str, &str) {
    id.split_once(':').unwrap_or(("minecraft", id))
}

/// The game's compound as the runtime's tree. A string that is not valid UTF-16 (a Java string
/// with an unpaired surrogate) or an `End` tag cannot be represented exactly, so it is refused
/// rather than replaced.
pub(crate) fn to_runtime(compound: &Compound) -> Result<NbtCompound, String> {
    compound
        .iter()
        .map(|(key, tag)| {
            let key = String::from_utf16(&key.0).map_err(|_| "a key is not valid UTF-16")?;
            Ok((key, tag_to_runtime(tag, 0)?))
        })
        .collect()
}

pub(crate) fn tag_to_runtime(tag: &Tag, depth: usize) -> Result<Nbt, String> {
    if depth > crate::runtime::NBT_MAX_DEPTH {
        return Err("NBT nested too deep".into());
    }
    Ok(match tag {
        Tag::End => return Err("an End tag".into()),
        Tag::Byte(v) => Nbt::Byte(*v),
        Tag::Short(v) => Nbt::Short(*v),
        Tag::Int(v) => Nbt::Int(*v),
        Tag::Long(v) => Nbt::Long(*v),
        Tag::Float(bits) => Nbt::Float(*bits),
        Tag::Double(bits) => Nbt::Double(*bits),
        Tag::ByteArray(v) => Nbt::ByteArray(v.clone()),
        Tag::String(v) => {
            Nbt::String(String::from_utf16(&v.0).map_err(|_| "a string is not valid UTF-16")?)
        }
        Tag::List(elements) => Nbt::List(
            elements
                .iter()
                .map(|element| tag_to_runtime(element, depth + 1))
                .collect::<Result<_, _>>()?,
        ),
        Tag::Compound(entries) => Nbt::Compound(
            entries
                .iter()
                .map(|(key, tag)| {
                    let key =
                        String::from_utf16(&key.0).map_err(|_| "a key is not valid UTF-16")?;
                    Ok((key, tag_to_runtime(tag, depth + 1)?))
                })
                .collect::<Result<_, String>>()?,
        ),
        Tag::IntArray(v) => Nbt::IntArray(v.clone()),
        Tag::LongArray(v) => Nbt::LongArray(v.clone()),
    })
}

/// The runtime's tree as the game's compound, tag for tag.
pub(crate) fn to_game(compound: &NbtCompound) -> Compound {
    compound
        .iter()
        .map(|(key, tag)| (key.as_str().into(), tag_to_game(tag)))
        .collect()
}

pub(crate) fn tag_to_game(tag: &Nbt) -> Tag {
    match tag {
        Nbt::Byte(v) => Tag::Byte(*v),
        Nbt::Short(v) => Tag::Short(*v),
        Nbt::Int(v) => Tag::Int(*v),
        Nbt::Long(v) => Tag::Long(*v),
        Nbt::Float(bits) => Tag::Float(*bits),
        Nbt::Double(bits) => Tag::Double(*bits),
        Nbt::ByteArray(v) => Tag::ByteArray(v.clone()),
        Nbt::String(v) => Tag::String(v.as_str().into()),
        Nbt::List(elements) => Tag::List(elements.iter().map(tag_to_game).collect()),
        Nbt::Compound(entries) => Tag::Compound(to_game(entries)),
        Nbt::IntArray(v) => Tag::IntArray(v.clone()),
        Nbt::LongArray(v) => Tag::LongArray(v.clone()),
    }
}

/// Each player's entries for `ids`, read from the game's store. A player whose store cannot be
/// read (`MissingHolder`, `HolderBusy`) is an `Err` naming the store's answer, so the runtime
/// refuses their holder calls by name.
pub(crate) fn snapshot(
    host: &mut dyn Host,
    jar: &str,
    ids: &[String],
    players: &[u128],
) -> BTreeMap<u128, Result<BTreeMap<String, StoreEntry>, String>> {
    players
        .iter()
        .map(|&uuid| (uuid, holder_entries(host, jar, ids, Holder::Player(uuid))))
        .collect()
}

/// What a stored value is to jar `jar`'s runtime.
fn entry_of(jar: &str, value: &GameAttachment) -> StoreEntry {
    match value {
        GameAttachment::Java {
            jar: holder, token, ..
        } if holder == jar => StoreEntry::Ours(*token),
        GameAttachment::Java { .. } => StoreEntry::Foreign,
        GameAttachment::Saved(saved) => match to_runtime(saved) {
            Ok(saved) => StoreEntry::Raw(saved),
            Err(why) => StoreEntry::Unreadable(why),
        },
    }
}

/// One holder's entries for `ids`, read from the game's store, or why the store could not answer.
/// `get_existing` lends a decoded value, or reads a saved one back as [`GameAttachment::Saved`]
/// (which saves the same bytes again), and never inserts a default.
fn holder_entries(
    host: &mut dyn Host,
    jar: &str,
    ids: &[String],
    holder: Holder,
) -> Result<BTreeMap<String, StoreEntry>, String> {
    ids.iter()
        .map(|id| {
            let Some(key) = key(id) else {
                return Ok((id.clone(), undeclared(id)));
            };
            let entry = key
                .get_existing(host, holder, |value| {
                    value.map(|value| entry_of(jar, value))
                })
                .map_err(|error| format!("the game's store answered {error:?}"))?;
            Ok((id.clone(), entry.unwrap_or(StoreEntry::Absent)))
        })
        .collect()
}

/// The old player `player_clone` lends (`PlayerEvent.Clone.getOriginal`), read by each jar's batch
/// as it opens. `Lifecycle` stays `Copy` by holding this as a shared reference; the loan itself is
/// a `RefCell` because the old player's reads take `&mut`.
pub(crate) trait OriginalEntries {
    /// The old player's entries for `ids`, as [`holder_entries`] reads a live player's.
    fn entries(&self, jar: &str, ids: &[String]) -> Result<BTreeMap<String, StoreEntry>, String>;
}

impl OriginalEntries for RefCell<&mut OriginalPlayer<'_>> {
    fn entries(&self, jar: &str, ids: &[String]) -> Result<BTreeMap<String, StoreEntry>, String> {
        original_entries(&mut self.borrow_mut(), jar, ids)
    }
}

/// The old player's entries for `ids`: the same `Ours`/`Foreign`/`Raw`/`Absent` answers
/// [`holder_entries`] gives for a live player, from the old player's own store, which the game
/// lends through [`OriginalPlayer::existing_attachment`] with the same keys.
fn original_entries(
    original: &mut OriginalPlayer<'_>,
    jar: &str,
    ids: &[String],
) -> Result<BTreeMap<String, StoreEntry>, String> {
    ids.iter()
        .map(|id| {
            let Some(key) = key(id) else {
                return Ok((id.clone(), undeclared(id)));
            };
            let entry = original
                .existing_attachment(&key, |value| value.map(|value| entry_of(jar, value)))
                .map_err(|error| format!("the game's store answered {error:?}"))?;
            Ok((id.clone(), entry.unwrap_or(StoreEntry::Absent)))
        })
        .collect()
}

/// `AttachmentDescriptor` names a type with a `&'static str`; a jar's attachment ids are known
/// only at run time. Each distinct id is leaked once and reused, so the leak is bounded by the
/// attachment types the loaded jars registered.
fn interned(text: &str) -> &'static str {
    static NAMES: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());
    let mut names = NAMES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(name) = names.get(text) {
        return name;
    }
    let name: &'static str = Box::leak(text.to_owned().into_boxed_str());
    names.insert(name);
    name
}

/// What [`apply`] could not carry out: a line for each write the store refused, and the counted
/// calls for each write it carried out only approximately.
#[derive(Default)]
pub(crate) struct Applied {
    pub(crate) refused: Vec<String>,
    pub(crate) counted: Vec<&'static str>,
}

/// Applies the runtime's journal to the game's store, in order.
///
/// The game decides death copies per type (the descriptor's `copy_on_death`), where the runtime
/// decides per value: a value of a `copyOnDeath` type whose last encode failed keeps NeoForge's
/// empty child on save but is not copied on death. The game would copy it, so such a store is
/// counted (`sunrise#attachment:copy_on_death_per_value`) rather than told as exact.
pub(crate) fn apply(host: &mut dyn Host, jar: &str, writes: Vec<StoreWrite>) -> Applied {
    let mut applied = Applied::default();
    for write in writes {
        let (player, id, result) = match write {
            StoreWrite::Store {
                player,
                id,
                token,
                encoded,
                copy_on_death,
                write: _,
            } => {
                let Some(key) = key(&id) else {
                    applied.refused.push(format!(
                        "{id} on player {player:032x}: no game attachment type"
                    ));
                    continue;
                };
                if key.policy().copy_on_death && !copy_on_death && encoded.is_some() {
                    applied
                        .counted
                        .push("sunrise#attachment:copy_on_death_per_value");
                }
                let value = GameAttachment::Java {
                    jar: jar.to_owned(),
                    token,
                    encoded: encoded.as_ref().map(to_game),
                };
                let result = key.set(host, Holder::Player(player), value);
                (player, id, result)
            }
            StoreWrite::Discard { player, id } => {
                let Some(key) = key(&id) else {
                    applied.refused.push(format!(
                        "{id} on player {player:032x}: no game attachment type"
                    ));
                    continue;
                };
                let result = key.remove(host, Holder::Player(player)).map(drop);
                (player, id, result)
            }
        };
        if let Err(error) = result {
            applied
                .refused
                .push(format!("{id} on player {player:032x}: {error:?}"));
        }
    }
    applied
}

/// Opens one jar's batch if it has types the bridge runs, and takes the lifecycle step. Answers
/// the jar's unknown-call count before the batch, for [`close`]; `None` when no batch opened.
pub(crate) fn open(
    server: &mut dyn ServerHost,
    id: &str,
    jar: &NativeJar,
    host: &mut StdHost,
    lifecycle: Lifecycle<'_>,
) -> Option<usize> {
    let ids = host.attachment_store_ids();
    if ids.is_empty() {
        return None;
    }
    let players: Vec<u128> = server
        .players()
        .server_players()
        .into_iter()
        .map(|player| player.uuid())
        .chain(match lifecycle {
            // The leaving player is already off the list; their store may still answer.
            Lifecycle::Left(uuid) => Some(uuid),
            _ => None,
        })
        .collect();
    let view = snapshot(server, id, &ids, &players);
    let before = host.unknown_host_call_count();
    host.open_attachment_batch(view);
    let budget = ExecutionBudget::within(JAR_BUDGET);
    match lifecycle {
        Lifecycle::Joined(player) => jar.attachment_player_joined(host, &budget, player),
        Lifecycle::Cloned(player, was_death, original) => {
            host.open_original_attachments(player, original.entries(id, &ids));
            jar.attachment_player_cloned(host, &budget, player, was_death)
        }
        Lifecycle::Resynced(player) => host.count_attachment_initial_sync(player),
        Lifecycle::None | Lifecycle::Left(_) => {}
    }
    Some(before)
}

/// Closes a batch [`open`] opened: R1, then the journal onto the game's store, then the runtime's
/// NeoForge log lines. A player who left is forgotten either way.
pub(crate) fn close(
    server: &mut dyn ServerHost,
    id: &str,
    jar: &NativeJar,
    host: &mut StdHost,
    before: Option<usize>,
    lifecycle: Lifecycle<'_>,
) {
    if let Some(before) = before {
        let batch_unknown = host.unknown_host_call_count().saturating_sub(before);
        jar.attachment_batch_end(host, &ExecutionBudget::within(JAR_BUDGET), batch_unknown);
        let writes = host.close_attachment_batch();
        let applied = apply(server, id, writes);
        for refused in applied.refused {
            log::warn!("{LOG}: {id}: the game's attachment store refused {refused}");
        }
        for tag in applied.counted {
            host.note_unknown_game_hook(tag);
        }
    }
    for line in host.take_attachment_log() {
        log::warn!("{LOG}: {id}: {line}");
    }
    if let Lifecycle::Left(player) = lifecycle {
        host.attachment_player_left(player);
    }
}

/// The bridge's counters for the report row.
pub(crate) fn stats_json(
    stats: &crate::runtime::neoforge_attachments::AttachmentStats,
) -> serde_json::Value {
    serde_json::json!({
        "types": stats.types,
        "refused_types": stats.refused_types,
        "live": stats.live,
        "defaults_created": stats.defaults_created,
        "decoded": stats.decoded,
        "decode_failures": stats.decode_failures,
        "encodes": stats.encodes,
        "re_encode_stores": stats.re_encode_stores,
        "encode_failures": stats.encode_failures,
        "encodes_withheld": stats.encodes_withheld,
        "tainted": stats.tainted,
        "sync_not_sent": stats.sync_not_sent,
        "refusals": stats.refusals,
        "batches": stats.batches,
    })
}

#[cfg(test)]
mod tests {
    //! The bridge against the game's own store (`mod_api::Attachments`, the test host's, which
    //! answers for any holder) through keys a real registration issued (`register_keys`, run by
    //! the API's parts installation): the envelope its save writes, its death copy and its load
    //! are the game's code, not a fake. The Java side is the runtime's fixture mod,
    //! carryon-shaped, compiled with `javac` (`crates/horizon-native-java/tests/fixtures/
    //! attachments`), with expected bytes from the JVM oracle run against NeoForge 26.3.
    use super::*;
    use crate::runtime::neoforge_attachments::tests::{
        compound, fixture_jar_bytes, oracle, original_player, player,
    };
    use crate::runtime::neoforge_attachments::{AttachmentStoreType, SYNC_NOT_SENT};
    use crate::runtime::{MethodRef, NativeError, Value};
    use mod_api::testing::FakeHost;
    use mod_api::{
        AttachmentStore, Attachments, Hooks, ModEntry, RegistrationContext, SharedCodecContext,
    };
    use std::time::Duration;

    const P: u128 = 0x00ff_00ff_00ff_00ff_00ff_00ff_00ff_00ff;
    const PLAYER: &str = "Lnet/minecraft/world/entity/player/Player;";
    const DATA: i32 = 0;
    const KEPT: i32 = 1;
    const OPAQUE: i32 = 3;

    /// A package that declares `types` as `register_keys` does for a jar named `demo`.
    struct Declares {
        types: Vec<AttachmentStoreType>,
        may_declare: fn(&str) -> bool,
    }

    #[mod_api::__subscriptions]
    impl Hooks for Declares {
        fn register(&self, registrar: &mut dyn Registrar, _: &RegistrationContext) {
            register_keys(
                registrar,
                self.types.iter().map(|kind| KeySpec {
                    jar: "demo",
                    id: &kind.id,
                    serializable: kind.serializable,
                    copy_on_death: kind.copy_on_death,
                }),
                self.may_declare,
            );
        }
    }

    /// Run `body` with `types` installed by the package `demo` (which owns the `demo` namespace).
    fn installed(
        types: Vec<AttachmentStoreType>,
        may_declare: fn(&str) -> bool,
        body: impl FnOnce(),
    ) {
        let mods: mod_api::Mods = vec![ModEntry::new(
            "demo",
            Box::new(Declares { types, may_declare }),
        )]
        .into();
        mod_api::testing::with_mods(mods.clone(), || {
            mod_api::__private::part_tests::install_parts_fixture(&mods)
                .expect("install the parts");
            body();
        });
    }

    struct Run {
        jar: NativeJar,
        host: StdHost,
        game: FakeHost,
    }

    impl Run {
        fn new() -> Self {
            let jar = NativeJar::from_bytes(fixture_jar_bytes()).unwrap();
            let mut host = jar.seed_host(StdHost::new().with_environment_type("SERVER"));
            let budget = ExecutionBudget::within(Duration::from_secs(20));
            jar.invoke_persistent(
                &MethodRef {
                    owner: "demo/Demo".into(),
                    name: "init".into(),
                    descriptor: "(Lnet/neoforged/bus/api/IEventBus;)V".into(),
                },
                None,
                &[Value::Ref(Some("net/neoforged/bus/api/IEventBus".into()))],
                &mut host,
                &budget,
            )
            .unwrap();
            // Since #705 the counted `serialize` of the fixture's unmodelled serializer answers
            // an opaque builder, so `demo:opaque`'s supplier refuses at registration, by name
            // (the runtime's own `Fixture::registered` in neoforge_attachments_tests.rs expects
            // the same single problem).
            assert_eq!(
                jar.register_attachment_types(&mut host, &budget),
                vec![
                    "demo:opaque: unknown value from counted host call net/neoforged/neoforge/attachment/AttachmentType$Builder#serialize(Lcom/mojang/serialization/MapCodec;)Lnet/neoforged/neoforge/attachment/AttachmentType$Builder; was used"
                ]
            );
            Self {
                jar,
                host,
                game: FakeHost::new(),
            }
        }

        /// The fixture's types, declared to the game for the run's body.
        fn installed(self, body: impl FnOnce(Self)) {
            let types = self.host.attachment_store_types();
            installed(types, |_| true, || body(self));
        }

        fn call(&mut self, name: &str, which: i32) -> Result<Value, NativeError> {
            let descriptor = match name {
                "has" => format!("({PLAYER}I)Z"),
                _ => format!("({PLAYER}I)Ljava/lang/Object;"),
            };
            self.jar.invoke_persistent(
                &MethodRef {
                    owner: "demo/Demo".into(),
                    name: name.into(),
                    descriptor,
                },
                None,
                &[player(P), Value::Int(which)],
                &mut self.host,
                &ExecutionBudget::within(Duration::from_secs(20)),
            )
        }

        fn select(&mut self, data: &Value, selected: i32) {
            self.jar
                .invoke_persistent(
                    &MethodRef {
                        owner: "demo/Demo".into(),
                        name: "select".into(),
                        descriptor: "(Ljava/lang/Object;I)V".into(),
                    },
                    None,
                    &[data.clone(), Value::Int(selected)],
                    &mut self.host,
                    &ExecutionBudget::within(Duration::from_secs(20)),
                )
                .unwrap();
        }

        /// One batch through the bridge's real snapshot and journal, over the game's store.
        fn batch<R>(&mut self, lifecycle: Lifecycle, body: impl FnOnce(&mut Self) -> R) -> R {
            let ids = self.host.attachment_store_ids();
            let view = snapshot(&mut self.game, "demo", &ids, &[P]);
            let before = self.host.unknown_host_call_count();
            self.host.open_attachment_batch(view);
            let budget = ExecutionBudget::within(Duration::from_secs(20));
            match lifecycle {
                Lifecycle::Joined(p) => {
                    self.jar
                        .attachment_player_joined(&mut self.host, &budget, p)
                }
                Lifecycle::Cloned(p, death, _) => {
                    self.jar
                        .attachment_player_cloned(&mut self.host, &budget, p, death)
                }
                _ => {}
            }
            let result = body(self);
            let unknown = self.host.unknown_host_call_count() - before;
            self.jar
                .attachment_batch_end(&mut self.host, &budget, unknown);
            let writes = self.host.close_attachment_batch();
            let applied = apply(&mut self.game, "demo", writes);
            assert_eq!(applied.refused, Vec::<String>::new());
            assert_eq!(applied.counted, Vec::<&str>::new());
            result
        }

        /// The game's save of the store (`AttachmentHolder.serializeAttachments`).
        fn save(&self) -> Compound {
            self.game
                .attachments
                .try_to_nbt(SharedCodecContext::empty().as_ref())
                .unwrap()
        }

        /// What the game saves for `demo:<name>`.
        fn saved(&self, name: &str) -> Option<Compound> {
            match self.save().get(&"demo".into()) {
                Some(Tag::Compound(names)) => match names.get(&name.into()) {
                    Some(Tag::Compound(envelope)) => Some(envelope.clone()),
                    _ => None,
                },
                _ => None,
            }
        }

        /// The game's death copy of the store, as `guest_respawn` makes it.
        fn death_copy(&self) -> Attachments {
            self.game.attachments.copy_on_death(
                SharedCodecContext::empty().as_ref(),
                |_, _| None,
                |owner, namespace, name, error| panic!("{owner} {namespace}:{name}: {error:?}"),
            )
        }
    }

    fn envelope(value: Compound) -> Compound {
        Compound::from([("value".into(), Tag::Compound(value))])
    }

    /// The oracle's child for an encode case, as the game's compound.
    fn oracle_child(case: &str) -> Compound {
        let saved = compound(&oracle(case)["saved"]);
        match saved.get("carryon:carry_on_data") {
            Some(Nbt::Compound(child)) => to_game(child),
            other => panic!("{other:?}"),
        }
    }

    /// The fixture's bridged types are declared as NeoForge built them: persistent ones with
    /// the codec, `kept` copied on death, and the type whose serializer is not modelled never
    /// offered to the game at all.
    #[test]
    fn the_fixtures_types_are_declared_as_neoforge_built_them() {
        let run = Run::new();
        let types = run.host.attachment_store_types();
        let ids: Vec<&str> = types.iter().map(|kind| kind.id.as_str()).collect();
        assert!(ids.contains(&"demo:data") && ids.contains(&"demo:kept"));
        assert!(!ids.contains(&"demo:opaque"));
        let kept = types.iter().find(|kind| kind.id == "demo:kept").unwrap();
        assert!(kept.serializable && kept.copy_on_death);
        let data = types.iter().find(|kind| kind.id == "demo:data").unwrap();
        assert!(data.serializable && !data.copy_on_death);
        run.installed(|_| {
            let data = key("demo:data").expect("declared");
            assert!(data.has_codec() && !data.is_synced() && !data.policy().copy_on_death);
            let kept = key("demo:kept").expect("declared");
            assert!(kept.has_codec() && kept.policy().copy_on_death);
            assert!(key("demo:opaque").is_none());
        });
    }

    #[test]
    fn a_carryon_shaped_value_is_saved_with_neoforges_bytes_inside_the_games_envelope() {
        Run::new().installed(|mut run| {
            run.batch(Lifecycle::None, |run| run.call("get", DATA).unwrap());
            // D1: the game's envelope for `demo:data`, then `value`: the oracle's child, and no
            // `copy_on_death` or `sync` byte (no copyOnDeath; sync is never sent, D5).
            assert_eq!(
                run.saved("data"),
                Some(envelope(oracle_child("encode/empty")))
            );
            assert_eq!(
                run.host
                    .unknown_host_calls()
                    .into_iter()
                    .find(|(key, _)| key == SYNC_NOT_SENT)
                    .map(|(_, count)| count),
                Some(1)
            );
            assert!(!run.game.attachments.has_pending_sync());
            // An in-place change reaches the saved bytes at the end of its batch (R1).
            let value = run.batch(Lifecycle::None, |run| run.call("get", DATA).unwrap());
            run.batch(Lifecycle::None, |run| run.select(&value, 3));
            let expected = Compound::from([(
                "CarryOnData".into(),
                Tag::Compound(Compound::from([("selected".into(), Tag::Int(3))])),
            )]);
            assert_eq!(run.saved("data"), Some(envelope(expected)));
        });
    }

    #[test]
    fn a_restart_reads_the_saved_bytes_back_at_join() {
        Run::new().installed(|mut run| {
            let value = run.batch(Lifecycle::None, |run| run.call("get", DATA).unwrap());
            run.batch(Lifecycle::None, |run| run.select(&value, 4));
            // The game's save and load: the map round-trips through NBT, the runtime starts empty.
            let saved = run.save();
            run.game.attachments = Attachments::from_nbt(saved.clone());
            run.host.reset_attachment_values();
            let reloaded = run.batch(Lifecycle::Joined(P), |run| run.call("get", DATA).unwrap());
            assert_ne!(reloaded, value);
            assert_eq!(run.host.attachment_stats().decoded, 1);
            assert_eq!(run.host.attachment_stats().defaults_created, 1);
            // The value the jar decoded saves the same bytes again.
            assert_eq!(run.save(), saved);
        });
    }

    #[test]
    fn the_games_death_copy_keeps_copy_on_death_types_and_drops_carryons() {
        Run::new().installed(|mut run| {
            run.batch(Lifecycle::None, |run| {
                let carried = run.call("get", DATA).unwrap();
                run.select(&carried, 2);
                let kept = run.call("get", KEPT).unwrap();
                run.select(&kept, 5);
            });
            assert_eq!(
                run.saved("kept")
                    .and_then(|e| e.get(&"copy_on_death".into()).cloned()),
                Some(Tag::Byte(1))
            );
            // `guest_respawn`: `copy_on_death` then `replace_contents`, before `player_clone`.
            let copy = run.death_copy();
            run.game.attachments.replace_contents(copy);
            let (kept, has_data) = run.batch(
                // The harness takes the copy step only; the old player's own reads have their
                // tests.
                Lifecycle::Cloned(P, true, &NoOriginal),
                |run| {
                    (
                        run.call("get", KEPT).unwrap(),
                        run.call("has", DATA).unwrap(),
                    )
                },
            );
            assert_eq!(has_data, Value::Int(0));
            assert_ne!(kept, Value::Ref(None));
            assert_eq!(run.host.attachment_stats().decoded, 1);
        });
    }

    #[test]
    fn an_unmodelled_serializer_is_refused_and_the_store_never_holds_it() {
        Run::new().installed(|mut run| {
            // `demo:opaque` refused at registration (`Run::new`, #705), so its `DeferredHolder`
            // is never bound, and the jar's `get` reads it as NeoForge's own unbound holder does.
            let answer = run.batch(Lifecycle::None, |run| run.call("get", OPAQUE));
            match answer {
                Err(NativeError::UncaughtException {
                    class,
                    message: Some(message),
                    ..
                }) => {
                    assert_eq!(class, "java/lang/NullPointerException");
                    assert_eq!(
                        message,
                        "Trying to access unbound value: ResourceKey[neoforge:attachment_types / demo:opaque]"
                    );
                }
                other => panic!("{other:?}"),
            }
            assert_eq!(run.saved("opaque"), None);
            assert!(run.save().is_empty());
        });
    }

    /// A type whose namespace this mod neither owns nor serves gets no game key (declaring it
    /// would fail the whole installation): every holder call on it is refused by name and
    /// counted, never answered, and nothing reaches the game's store.
    #[test]
    fn a_type_the_game_cannot_declare_is_refused_and_counted() {
        let run = Run::new();
        let types = run.host.attachment_store_types();
        installed(
            types,
            |id| id != "demo:data",
            || {
                let mut run = run;
                assert!(key("demo:data").is_none());
                assert!(key("demo:kept").is_some());
                let ids = run.host.attachment_store_ids();
                let view = snapshot(&mut run.game, "demo", &ids, &[P]);
                let entries = view[&P].as_ref().unwrap();
                assert_eq!(entries["demo:data"], undeclared("demo:data"));
                assert_eq!(entries["demo:kept"], StoreEntry::Absent);
                run.host.open_attachment_batch(view);
                let before = run.host.unknown_host_calls();
                let refused = run.call("get", DATA);
                // The refused `getData` answers no value, and is counted once by name, with why.
                assert_eq!(refused.expect("getData returns"), Value::Ref(None));
                let mut grew = run.host.unknown_host_calls();
                grew.retain(|call| !before.contains(call));
                assert_eq!(
                    grew,
                    [(
                        "net/minecraft/world/entity/player/Player#getData(Ljava/util/function/\
                         Supplier;)Ljava/lang/Object; (attachment demo:data: saved value not \
                         readable: demo:data has no game attachment type (its namespace is neither \
                         owned nor served by horizon_java))"
                            .to_owned(),
                        1
                    )]
                );
                let writes = run.host.close_attachment_batch();
                let applied = apply(&mut run.game, "demo", writes);
                assert!(applied.refused.is_empty() && applied.counted.is_empty());
                assert!(run.save().is_empty());
            },
        );
    }

    /// The game decides a death copy per type; the runtime decides per value. A store of a
    /// `copyOnDeath` type's value that the runtime would not copy (its encode failed) is counted.
    #[test]
    fn a_value_the_game_would_copy_against_the_runtime_is_counted() {
        let types = vec![AttachmentStoreType {
            id: "demo:kept".into(),
            serializable: true,
            copy_on_death: true,
        }];
        installed(
            types,
            |_| true,
            || {
                let mut game = FakeHost::new();
                let store = |copy_on_death| StoreWrite::Store {
                    player: P,
                    id: "demo:kept".into(),
                    token: 1,
                    encoded: Some(NbtCompound::new()),
                    copy_on_death,
                    write: crate::runtime::neoforge_attachments::StoreWriteKind::Set,
                };
                let applied = apply(&mut game, "demo", vec![store(true)]);
                assert!(applied.refused.is_empty() && applied.counted.is_empty());
                let applied = apply(&mut game, "demo", vec![store(false)]);
                assert_eq!(
                    applied.counted,
                    ["sunrise#attachment:copy_on_death_per_value"]
                );
                // An id the game has no key for is refused by name.
                let applied = apply(
                    &mut game,
                    "demo",
                    vec![StoreWrite::Discard {
                        player: P,
                        id: "demo:undeclared".into(),
                    }],
                );
                assert_eq!(applied.refused.len(), 1);
            },
        );
    }

    #[test]
    fn a_player_the_store_cannot_reach_is_refused_by_name() {
        /// A store with no holder.
        struct NoHolder;
        impl mod_api::AttachmentHost for NoHolder {
            fn validate_attachment(
                &self,
                _: &str,
                _: &str,
                _: bool,
            ) -> Result<(), AttachmentError> {
                Ok(())
            }
            fn attachments(
                &mut self,
                _: Holder,
                _: mod_api::AttachmentAccess,
            ) -> Result<&mut Attachments, AttachmentError> {
                Err(AttachmentError::MissingHolder)
            }
        }
        struct Gone(NoHolder);
        impl Host for Gone {}
        mod_api::impl_host_areas!(Gone, except(mod_state));
        impl mod_api::prelude::ModStateHost for Gone {
            fn attachments(&mut self) -> &mut dyn AttachmentStore {
                &mut self.0
            }
        }
        let types = vec![AttachmentStoreType {
            id: "demo:data".into(),
            serializable: true,
            copy_on_death: false,
        }];
        installed(
            types,
            |_| true,
            || {
                let view = snapshot(&mut Gone(NoHolder), "demo", &["demo:data".into()], &[P]);
                assert_eq!(
                    view.get(&P),
                    Some(&Err("the game's store answered MissingHolder".to_owned()))
                );
            },
        );
    }

    /// A `Lifecycle::Cloned` reader for the harness, which never asks it.
    struct NoOriginal;
    impl OriginalEntries for NoOriginal {
        fn entries(&self, _: &str, _: &[String]) -> Result<BTreeMap<String, StoreEntry>, String> {
            Ok(BTreeMap::new())
        }
    }

    /// The old player `player_clone` lends, as the game builds it: only its own attachment store
    /// matters to the bridge.
    struct Lent {
        old: Attachments,
    }
    impl mod_api::OriginalPlayerAccess for Lent {
        fn uuid(&self) -> u128 {
            P
        }
        fn position(&self) -> [f64; 3] {
            [0.0; 3]
        }
        fn dimension(&self) -> &str {
            "minecraft:overworld"
        }
        fn level(&self) -> Option<mod_api::LevelRef> {
            None
        }
        fn health(&self) -> f32 {
            0.0
        }
        fn experience(&self) -> mod_api::PlayerExperience {
            mod_api::__private::built::PlayerExperience {
                level: 0,
                progress: 0.0,
                total: 0,
            }
            .into()
        }
        fn effects(&self) -> &[mod_api::ActiveEffect] {
            &[]
        }
        fn with_inventory(&self, read: &mut dyn for<'a> FnMut(mod_api::InventoryView<'a>)) {
            read(mod_api::InventoryView::new(0..0, &|_| None, &|_, _| None));
        }
        fn persistent_data(&self) -> Option<&Compound> {
            None
        }
        fn attachments(&mut self) -> &mut dyn AttachmentStore {
            &mut self.old
        }
    }

    /// Every answer [`original_entries`] gives, from the old player's own store: this jar's value,
    /// another jar's under the same id, a saved compound (read back as itself), nothing, and an
    /// id the game declared no type for. (Another mod's Rust type under the id can no longer
    /// happen: the game issues one typed key per id.)
    #[test]
    fn the_original_players_entries_are_read_from_its_own_store() {
        let types = ["ours", "theirs", "raw", "absent"]
            .map(|name| AttachmentStoreType {
                id: format!("demo:{name}"),
                serializable: true,
                copy_on_death: false,
            })
            .to_vec();
        installed(
            types,
            |_| true,
            || {
                let saved = Compound::from([("n".into(), Tag::Int(5))]);
                let (namespace, raw) = split_id("demo:raw");
                let mut game = FakeHost::new();
                game.attachments = Attachments::from_nbt(Compound::from([(
                    namespace.into(),
                    Tag::Compound(Compound::from([(
                        raw.into(),
                        Tag::Compound(envelope(saved.clone())),
                    )])),
                )]));
                let value = |jar: &str, token| GameAttachment::Java {
                    jar: jar.into(),
                    token,
                    encoded: None,
                };
                key("demo:ours")
                    .unwrap()
                    .set(&mut game, Holder::Level, value("demo", 9))
                    .unwrap();
                key("demo:theirs")
                    .unwrap()
                    .set(&mut game, Holder::Level, value("other", 4))
                    .unwrap();
                let mut lent = Lent {
                    old: std::mem::take(&mut game.attachments),
                };
                let ids: Vec<String> = ["ours", "theirs", "raw", "absent", "undeclared"]
                    .iter()
                    .map(|name| format!("demo:{name}"))
                    .collect();
                // The loan ends with this block, as the game's does with the hook.
                let entries = {
                    let mut original = mod_api::OriginalPlayer::new(&mut lent);
                    let reader = RefCell::new(&mut original);
                    OriginalEntries::entries(&reader, "demo", &ids).unwrap()
                };
                assert_eq!(
                    entries,
                    BTreeMap::from([
                        ("demo:ours".to_owned(), StoreEntry::Ours(9)),
                        ("demo:theirs".to_owned(), StoreEntry::Foreign),
                        (
                            "demo:raw".to_owned(),
                            StoreEntry::Raw(to_runtime(&saved).unwrap())
                        ),
                        ("demo:absent".to_owned(), StoreEntry::Absent),
                        ("demo:undeclared".to_owned(), undeclared("demo:undeclared")),
                    ])
                );
                // Reading the saved entry decoded it as itself: the old player's save is unchanged.
                let saved_after = lent
                    .old
                    .try_to_nbt(SharedCodecContext::empty().as_ref())
                    .unwrap();
                assert_eq!(
                    saved_after
                        .get(&"demo".into())
                        .and_then(|names| match names {
                            Tag::Compound(names) => names.get(&"raw".into()).cloned(),
                            _ => None,
                        }),
                    Some(Tag::Compound(envelope(saved)))
                );
                // Reading `demo:absent` inserted nothing: the old player's store still holds no
                // value under it (`get_existing` never inserts the default), and its save has
                // no entry for it.
                let names = match saved_after.get(&"demo".into()) {
                    Some(Tag::Compound(names)) => names.clone(),
                    other => panic!("{other:?}"),
                };
                assert_eq!(names.get(&"absent".into()), None);
                let mut old = FakeHost::new();
                old.attachments = std::mem::take(&mut lent.old);
                assert_eq!(
                    key("demo:absent").unwrap().has(&mut old, Holder::Level),
                    Ok(false)
                );
            },
        );
    }

    /// `getOriginal().getData(...)` on a death: the game lends the old player's own store
    /// (`OriginalPlayer`), which still holds carryon's non-`copyOnDeath` value as this jar's
    /// object, while the new player's store has only the death copy. The bridge reads the
    /// original's entries from that store, so the old player answers the very object it held and
    /// the new one has nothing.
    #[test]
    fn the_original_player_answers_its_own_pre_death_object() {
        Run::new().installed(|mut run| {
            let carried = run.batch(Lifecycle::None, |run| {
                let carried = run.call("get", DATA).unwrap();
                run.select(&carried, 2);
                carried
            });
            // `guest_respawn`: the old map is lent as it was, the new player gets the death copy.
            let copy = run.death_copy();
            let old = std::mem::take(&mut run.game.attachments);
            run.game.attachments.replace_contents(copy);
            let mut lent = Lent { old };
            let mut original = mod_api::OriginalPlayer::new(&mut lent);
            let original = RefCell::new(&mut original);

            let ids = run.host.attachment_store_ids();
            let view = snapshot(&mut run.game, "demo", &ids, &[P]);
            run.host.open_attachment_batch(view);
            // What `open` hands the runtime for `Lifecycle::Cloned`.
            let entries = OriginalEntries::entries(&original, "demo", &ids);
            run.host.open_original_attachments(P, entries);
            let budget = ExecutionBudget::within(Duration::from_secs(20));
            run.jar
                .attachment_player_cloned(&mut run.host, &budget, P, true);
            let on = |run: &mut Run, holder: Value, name: &str| {
                let descriptor = match name {
                    "has" => format!("({PLAYER}I)Z"),
                    _ => format!("({PLAYER}I)Ljava/lang/Object;"),
                };
                run.jar
                    .invoke_persistent(
                        &MethodRef {
                            owner: "demo/Demo".into(),
                            name: name.into(),
                            descriptor,
                        },
                        None,
                        &[holder, Value::Int(DATA)],
                        &mut run.host,
                        &budget,
                    )
                    .unwrap()
            };
            let from_original = on(&mut run, original_player(P), "get");
            assert_eq!(from_original, carried);
            assert_eq!(on(&mut run, player(P), "has"), Value::Int(0));
            run.host.close_attachment_batch();
        });
    }

    #[test]
    fn every_tag_type_crosses_the_bridge_unchanged() {
        let tree = compound(&oracle("encode/every-type")["input"]);
        assert_eq!(to_runtime(&to_game(&tree)), Ok(tree));
        // A Java string holding a lone surrogate, which no Rust `String` can hold, is refused
        // rather than replaced.
        let Tag::String(mut lone) = Tag::String("x".into()) else {
            unreachable!()
        };
        lone.0 = vec![0xd800];
        let bad = Compound::from([("k".into(), Tag::String(lone))]);
        assert!(to_runtime(&bad).is_err());
    }
}
