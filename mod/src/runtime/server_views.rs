//! Server-owned collection views. A view key is opaque to the ordinary JDK collection
//! models. Only the host that minted it can resolve it, including its derived cursors.
use crate::runtime::events::{GameEvent, ServerLevels};
use crate::runtime::{HostKind, HostRef, MethodRef, NativeError, StdHost, Value, host_ref::Methods};
use std::collections::{HashMap, HashSet};
use std::sync::{
    Weak,
    atomic::{AtomicU64, Ordering},
};

pub(crate) const METHODS: Methods = Methods {
    equals: |_, _, _| Ok(None),
    crosses_jars: |_, _| false,
    ..crate::runtime::game_object::IDENTITY_METHODS
};

pub(crate) fn declared_types(key: &str) -> &'static [&'static str] {
    match key.split('/').next() {
        Some("levels") => &["java/util/Collection", "java/lang/Iterable"],
        Some("players") => &[
            "java/util/List",
            "java/util/Collection",
            "java/lang/Iterable",
        ],
        Some("tags") => &[
            "java/util/Set",
            "java/util/Collection",
            "java/lang/Iterable",
        ],
        Some("iterator") => &["java/util/Iterator"],
        Some("listIterator") => &["java/util/ListIterator", "java/util/Iterator"],
        _ => &[],
    }
}

/// The declared List surface survives invalidation of the underlying token.
pub(crate) fn player_list(value: &Value) -> bool {
    matches!(value,Value::Host(h) if h.kind()==HostKind::ServerView && h.key().starts_with("players/"))
}

/// A breaking player's `Entity.entityTags()` (`facade_tags.rs`).
pub(crate) fn entity_tags(value: &Value) -> bool {
    matches!(value, Value::Host(h) if h.kind() == HostKind::ServerView && h.key().starts_with("tags/"))
}

#[derive(Clone, Debug, Hash, Eq, PartialEq)]
enum Source {
    Levels,
    Players(Option<String>),
    /// The tag set of the player object this handle key names.
    Tags(String),
}

#[derive(Clone, Debug)]
struct View {
    source: Source,
    range: Option<(usize, usize)>,
    unmodifiable: bool,
    next: Option<usize>,
    revision: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Phase {
    #[default]
    Live,
    Stopped,
    Gap,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ServerViews {
    phase: Phase,
    // No explicit start in the standalone firing probes. Only those live probes
    // retain the old façade/ledger fallback.
    scope: Option<u64>,
    // Even a failed open has its own server, but no verified live levels.
    attempt: Option<u64>,
    managed: bool,
    epoch: Option<u64>,
    prior_epoch: Option<u64>,
    opens: HashMap<String, u32>,
    ambiguous: bool,
    ordered: Option<Vec<(String, u32)>>,
    revision: u64,
    members: Vec<Value>,
    players: HashMap<Option<String>, (u64, Vec<Value>)>,
    roots: HashMap<Source, HostRef>,
    views: HashMap<u64, (Weak<String>, View)>,
}

fn serial() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

impl ServerViews {
    fn install(&mut self, levels: Option<&ServerLevels>) {
        if self.phase != Phase::Live {
            return;
        }
        self.managed = true;
        let ordered = levels.and_then(|levels| {
            self.scope?;
            // No rows means no observed epoch. Do not discard prior evidence.
            if levels.ordered.is_empty() {
                return Some(vec![]);
            }
            if self.ambiguous
                || self.prior_epoch.is_some_and(|prior| levels.epoch <= prior)
                || self.epoch.is_some_and(|epoch| epoch != levels.epoch)
            {
                self.ambiguous = true;
                return None;
            }
            self.epoch = Some(levels.epoch);
            let mut seen = HashSet::new();
            for (id, generation) in &levels.ordered {
                if id.is_empty()
                    || !seen.insert(id)
                    || self.opens.get(id).is_some_and(|old| old != generation)
                {
                    self.ambiguous = true;
                    return None;
                }
            }
            self.opens.extend(levels.ordered.iter().cloned());
            Some(levels.ordered.clone())
        });
        if self.ordered != ordered {
            self.revision += 1;
            self.members = ordered
                .iter()
                .flatten()
                .map(|(id, _)| {
                    Value::Host(HostRef::server_level(
                        id,
                        self.scope.expect("verified visit"),
                    ))
                })
                .collect();
            self.ordered = ordered;
        }
    }

    pub(crate) fn end(&mut self) {
        if self.phase == Phase::Live {
            // No pre-dispatch proof. Never reuse the last live visit.
            self.ordered = None;
            self.members.clear();
        }
        self.players.clear();
        self.phase = Phase::Gap;
    }

    fn root(&mut self, source: Source) -> Value {
        if let Some(root) = self.roots.get(&source) {
            return Value::Host(root.clone());
        }
        let kind = match source {
            Source::Levels => "levels",
            Source::Players(_) => "players",
            Source::Tags(_) => "tags",
        };
        let root = self.mint(
            kind,
            View {
                source: source.clone(),
                next: None,
                range: None,
                unmodifiable: false,
                revision: self.revision,
            },
        );
        self.roots.insert(source, root.clone());
        Value::Host(root)
    }

    fn mint(&mut self, kind: &str, view: View) -> HostRef {
        // A cursor owns no heap objects. Drop its offset when the last handle dies.
        self.views.retain(|_, (weak, _)| weak.strong_count() != 0);
        let reference = HostRef::new(HostKind::ServerView, format!("{kind}/{}", serial()));
        self.views
            .insert(reference.origin(), (reference.weak_key(), view));
        reference
    }

    fn view(&self, value: &Value) -> Option<&View> {
        let Value::Host(handle) = value else {
            return None;
        };
        if handle.kind() != HostKind::ServerView {
            return None;
        }
        self.views.get(&handle.origin()).map(|(_, v)| v)
    }
}

impl StdHost {
    /// Whether STOPPED dispatch has begun, including the post-dispatch gap.
    pub fn server_views_stopped(&self) -> bool {
        self.server_views.phase != Phase::Live
    }

    /// Whether a server that really started is running: not a probe without a start, a failed
    /// open, or one whose STOPPED dispatch has begun.
    pub(crate) fn server_running(&self) -> bool {
        self.server_views.phase == Phase::Live && self.server_views.scope.is_some()
    }

    /// A bridge error must close access even if some elements were already resolved.
    pub fn invalidate_server_levels(&mut self) {
        self.server_views.ordered = None;
        self.server_views.members.clear();
        self.server_views.revision += 1;
    }

    /// Start a new view lifetime even if a previous stop was missed.
    pub fn start_server_views(&mut self) {
        self.reset_server_views(Some(serial()), Phase::Live);
    }

    // Sunrise 814d486 fresh_epoch allocates monotonically across the process.
    // Only a nonempty visit can advance the high-water mark.
    fn reset_server_views(&mut self, scope: Option<u64>, phase: Phase) {
        // Only this server's visits can prove clock facts. The current map
        // may contain a dimension for which no clock has ever been reported.
        self.levels.clear();
        // A missed stop can leave both a firing and completed command
        // sources installed. Neither can supply the next server's identity.
        self.game_event = None;
        self.brigadier.retire_runs();
        *self.server_views = ServerViews {
            managed: true,
            attempt: Some(scope.unwrap_or_else(serial)),
            scope,
            phase,
            prior_epoch: self.server_views.epoch.or(self.server_views.prior_epoch),
            ..Default::default()
        };
    }

    /// Duplicate notifications in the same failed dispatch are harmless.
    pub fn failed_server_stopped(&self) -> bool {
        self.server_views.phase == Phase::Stopped && self.server_views.scope.is_none()
    }

    // Integrated cleanup closes dispatch, but does not establish missing facts.
    // A subsequent failed-open notification must still start a new attempt.
    pub(crate) fn failed_server_attempt(&self) -> bool {
        self.server_views.attempt.is_some() && self.server_views.scope.is_none()
    }

    /// A distinct SDK attempt reached STOPPED before any real start. No old
    /// membership or view, including a verified empty one, belongs to it.
    pub fn begin_failed_server_stopped(&mut self) {
        if self.failed_server_stopped() {
            return;
        }
        self.reset_server_views(None, Phase::Stopped);
    }

    /// Compare before and after a live visit without rebuilding the level handles.
    pub fn server_level_revision(&self) -> u64 {
        self.server_views.revision
    }

    /// Stamp a new level, server or player-list argument once. The existing
    /// embedder entry also handles server aliases returned by getServer().
    pub fn scope_server_level(&self, value: Value) -> Value {
        let Value::Host(h) = value else { return value };
        if h.server_scope().is_none() {
            let scope = match h.kind() {
                HostKind::GameLevel if h.key().starts_with("game/level/") => {
                    self.server_views.scope
                }
                HostKind::GameSingleton
                    if matches!(h.key(), "game/server" | "game/player-list")
                        || h.key().starts_with("game/server-owned/") =>
                {
                    self.server_views.attempt
                }
                _ => None,
            };
            if let Some(scope) = scope {
                return Value::Host(h.in_server(scope));
            }
        }
        Value::Host(h)
    }

    /// Reject old scoped server and player-list values before looking up a
    /// canonical JVM handle by key. Fresh arguments are stamped on admission.
    pub fn stale_server(&self, receiver: &Value) -> bool {
        matches!(receiver,Value::Host(h) if h.kind()==HostKind::GameSingleton
            && (matches!(h.key(),"game/server"|"game/player-list") || h.key().starts_with("game/server-owned/"))
            && h.server_scope()!=self.server_views.attempt)
    }

    /// A failed attempt has a server and a known side, but never established
    /// world facts. Reject reads, even if a later firing supplies old data.
    pub(crate) fn unavailable_server_read(&self, receiver: &Value, r: &MethodRef) -> bool {
        if self.stale_server(receiver) {
            return true;
        }
        if !self.failed_server_attempt() {
            return false;
        }
        let Some(key) = crate::runtime::game_object::text(receiver) else {
            return false;
        };
        match key.as_str() {
            "game/server" => !matches!(
                (r.name.as_str(), r.descriptor.as_str()),
                (
                    "isDedicatedServer" | "isSingleplayer" | "isSameThread",
                    "()Z"
                ) | ("getServerVersion", "()Ljava/lang/String;")
            ),
            "game/player-list" => true,
            key => {
                crate::runtime::facade_server::owns(key)
                    || [
                        "game/player/",
                        "game/original-player/",
                        "game/entity/",
                        "game/connection/",
                        "game/world-border/",
                    ]
                    .iter()
                    .any(|prefix| key.starts_with(prefix))
            }
        }
    }

    /// Install a complete ordered live visit. None is unknown, even with a full ledger.
    pub fn set_server_levels(&mut self, levels: Option<&ServerLevels>) {
        self.server_views.install(levels);
    }

    /// Seal the pre-unload visit before any STOPPED callback, including empty batches.
    pub fn begin_server_stopped(&mut self, levels: Option<&ServerLevels>) {
        if self.server_views.phase == Phase::Live {
            let proof = self.server_views.scope.and(levels);
            self.server_views.install(proof);
            self.server_views.players.clear();
            self.server_views.phase = Phase::Stopped;
        }
    }

    pub(crate) fn view_level(&self, id: &str) -> Value {
        if let Some(scope) = self.server_views.scope {
            Value::Host(HostRef::server_level(id, scope))
        } else {
            crate::runtime::game_object::server_value(format!("game/level/{id}"))
        }
    }

    /// Closed levels may still be returned by a verified view. Ordinary calls
    /// and encodes cannot consult a subsequent world under the same dimension.
    pub fn closed_level(&self, value: &Value) -> bool {
        matches!(value,Value::Host(level) if level.kind()==HostKind::GameLevel
            && level.key().starts_with("game/level/")
            && (self.server_views.phase != Phase::Live
                || level.server_scope() != self.server_views.scope))
    }

    /// Membership consumed by the JVM bridge. The returned values carry the
    /// world's identity. Unmanaged probes have no proof after retirement.
    pub fn server_level_members(&self) -> Option<Vec<Value>> {
        let state = &self.server_views;
        if !state.managed && state.phase == Phase::Live {
            let facade = &self.game_event.as_ref()?.facade;
            let levels = if facade.levels.is_empty() {
                &self.levels
            } else {
                &facade.levels
            };
            return Some(
                levels
                    .iter()
                    .map(|level| self.view_level(&level.id))
                    .collect(),
            );
        }
        state.ordered.as_ref()?;
        Some(state.members.clone())
    }

    /// Identity test for handles already admitted by this host, including iterators.
    pub fn is_server_level_view(&self, value: &Value) -> bool {
        self.server_views
            .view(value)
            .is_some_and(|v| v.source == Source::Levels)
    }

    /// Only the element just returned by this cursor may bypass an ordinary
    /// closed-level encode. Check both its position and scoped identity.
    pub fn returned_level_index(&self, cursor: &Value, answer: &Value) -> Option<usize> {
        let state = &self.server_views;
        let view = state.view(cursor)?;
        if view.source != Source::Levels
            || view.revision != state.revision
            || state.ordered.is_none()
        {
            return None;
        }
        let index = view.next?.checked_sub(1)?;
        let (Value::Host(expected), Value::Host(actual)) = (state.members.get(index)?, answer)
        else {
            return None;
        };
        (expected.same_object(actual) == Some(true)).then_some(index)
    }

    pub(crate) fn levels_view(&mut self) -> Option<Value> {
        if self.server_views.managed {
            self.server_views.ordered.as_ref()?;
        } else {
            if self.server_views_stopped() {
                return None;
            }
            self.game_event.as_ref()?;
        }
        Some(self.server_views.root(Source::Levels))
    }

    pub(crate) fn players_view(&mut self, level: Option<&str>) -> Value {
        let key = level.map(str::to_owned);
        if !self.server_views.players.contains_key(&key) {
            self.server_views
                .players
                .insert(key.clone(), (serial(), Vec::new()));
            self.refresh_player_views();
        }
        self.server_views.root(Source::Players(key))
    }

    /// The one set the player object `owner` names has, whatever it holds now.
    pub(crate) fn tags_view(&mut self, owner: &str) -> Value {
        self.server_views.root(Source::Tags(owner.to_owned()))
    }

    /// The player object whose tags `view` is, `None` for a view of an earlier server.
    pub(crate) fn tags_view_owner(&self, view: &Value) -> Option<&str> {
        match &self.server_views.view(view)?.source {
            Source::Tags(owner) => Some(owner),
            _ => None,
        }
    }

    /// `getPlayers().toArray()`: vanilla's `PlayerList.players` is an `ArrayList`, so each call
    /// makes a new `Object[]` of the members in order, the same objects its iterator hands out.
    /// A sublist or an unmodifiable view of it copies its own members alike. Answered only in a
    /// server tick's own firing (no login, respawn or logout is half done there) and only when
    /// the order is known: one member at most, or a façade that followed it. A level's own
    /// `players()` keeps another order, so it stays counted.
    fn players_array(&mut self, view: &View, values: Vec<Value>) -> Option<Value> {
        let firing = self.game_event.as_ref()?;
        let settled = matches!(
            firing.event,
            GameEvent::ServerTickStart | GameEvent::ServerTickEnd
        );
        let ordered = firing.facade.players.len() < 2 || firing.facade.players_in_order;
        (view.source == Source::Players(None) && settled && ordered)
            .then(|| self.store_player_array(values))
    }

    // Observe every installed firing, even if no cursor is read in between.
    // Index only the sources in use. size, hasNext and next don't scan players.
    pub(crate) fn refresh_player_views(&mut self) {
        let Some(firing) = self.game_event.as_ref() else {
            return;
        };
        for (level, (revision, values)) in &mut self.server_views.players {
            let players = firing
                .facade
                .players
                .iter()
                .filter(|p| level.is_none() || p.level == *level)
                .map(crate::runtime::game_object::listed_player)
                .collect::<Vec<_>>();
            if *values != players {
                *revision = serial();
                *values = players;
            }
        }
    }

    fn view_rows(&self, view: &View) -> Option<(u64, std::borrow::Cow<'_, [Value]>)> {
        use std::borrow::Cow;
        let state = &self.server_views;
        let (revision, values): (u64, Cow<'_, [Value]>) = match &view.source {
            Source::Levels if !state.managed && state.phase == Phase::Live => {
                (state.revision, Cow::Owned(self.server_level_members()?))
            }
            Source::Levels => {
                state.ordered.as_ref()?;
                (state.revision, Cow::Borrowed(&state.members))
            }
            Source::Players(level) => {
                if state.phase != Phase::Live {
                    return None;
                }
                self.game_event.as_ref()?;
                let (revision, players) = state.players.get(level)?;
                (*revision, Cow::Borrowed(players))
            }
            // Its order is unknown, so it has no rows (`facade_tags.rs`).
            Source::Tags(_) => return None,
        };
        if (view.next.is_some() || view.range.is_some()) && view.revision != revision {
            return None;
        }
        Some((revision, values))
    }

    pub(crate) fn server_collection_contents(
        &self,
        value: &Value,
    ) -> Option<std::borrow::Cow<'_, [Value]>> {
        let view = self.server_views.view(value)?;
        if view.next.is_some() {
            return None;
        }
        let (_, values) = self.view_rows(view)?;
        if let Some((lo, hi)) = view.range {
            return Some(std::borrow::Cow::Owned(values.get(lo..hi)?.to_vec()));
        }
        Some(values)
    }

    pub(crate) fn manages_level_views(&self) -> bool {
        self.server_views.managed
    }

    // Both 26.3 getters expose ArrayList fields. Collections.unmodifiableList
    // on a root or sublist creates a distinct view. JDK 25 reuses that wrapper
    // on a second wrapping. Neither operation reads any member.
    pub(crate) fn wrap_server_list(&mut self, value: &Value) -> Option<Value> {
        let mut view = self.server_views.view(value)?.clone();
        if !matches!(view.source, Source::Players(_)) || view.next.is_some() {
            return None;
        }
        if view.unmodifiable {
            return Some(value.clone());
        }
        view.unmodifiable = true;
        Some(Value::Host(self.server_views.mint("players", view)))
    }

    pub(crate) fn unavailable_server_collection(&self, source: &Value) -> bool {
        matches!(source,Value::Host(h) if h.kind()==HostKind::ServerView)
            && self.server_collection_contents(source).is_none()
    }

    pub(crate) fn server_view_call(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        // Only an operation consuming a Collection reads this operand.
        // add(Object), List.of(Object), etc. can still store a closed view.
        if r.owner == "java/util/concurrent/ArrayBlockingQueue"
            && r.name == "<init>"
            && r.descriptor == "(IZLjava/util/Collection;)V"
            && let [_, _, source] = args
            && player_list(source)
        {
            // The generic queue constructor does not copy these members or
            // validate capacity. Refuse construction before an uninitialized
            // receiver can escape and a later size() can read it.
            return Some(
                self.unknown_host_call(r)
                    .and(Err(NativeError::UnknownValueUsed { call: r.clone() })),
            );
        }
        let operand = match (r.name.as_str(), r.descriptor.as_str(), args) {
            ("<init>", "(Ljava/util/Collection;)V", [source])
            | (
                "containsAll" | "addAll" | "removeAll" | "retainAll",
                "(Ljava/util/Collection;)Z",
                [source],
            )
            | ("addAll", "(ILjava/util/Collection;)Z", [_, source]) => Some(source),
            _ => None,
        };
        if let Some(source) = operand
            && player_list(source)
            && matches!(r.name.as_str(), "removeAll" | "retainAll" | "addAll")
            && let Some(marker) = crate::runtime::expect_ref(receiver)
            && let Some(answer) = self.immutable_player_bulk(r, marker, args)
        {
            return Some(answer);
        }
        if let Some(source) = operand
            && player_list(source)
            && matches!(r.name.as_str(), "removeAll" | "retainAll")
            && matches!(
                r.owner.as_str(),
                "java/util/ArrayList" | "java/util/List" | "java/util/Collection"
            )
            && crate::runtime::jar_object::value_marker_class(receiver) == Some("java/util/ArrayList")
            && self
                .collection_contents(receiver)
                .is_some_and(|values| values.is_empty())
        {
            // The direct host path has the same empty batchRemove loop as the interpreter.
            return Some(Ok(Value::Int(0)));
        }
        if let Some(source) = operand
            && crate::runtime::is_collection_owner(&r.owner)
            && !crate::runtime::is_map_owner(&r.owner)
            && self.unavailable_server_collection(source)
        {
            let answer = self.unknown_host_call(r);
            if r.name == "<init>" && self.emit_unknown_value_markers {
                // A void constructor cannot return an opaque reference to
                // Java. Stop here before the uninitialized copy is observed.
                return Some(answer.and(Err(NativeError::UnknownValueUsed { call: r.clone() })));
            }
            return Some(answer);
        }
        if r.name == "equals"
            && r.descriptor == "(Ljava/lang/Object;)Z"
            && let [other] = args
            && player_list(other)
            && crate::runtime::is_list_owner(&r.owner)
        {
            return Some(self.unknown_host_call(r));
        }
        if r.name == "equals"
            && r.descriptor == "(Ljava/lang/Object;)Z"
            && let [other] = args
            && entity_tags(other)
            && crate::runtime::is_set_owner(&r.owner)
        {
            return Some(self.unknown_host_call(r));
        }
        if entity_tags(receiver) {
            return Some(self.entity_tags_call(r, receiver, args));
        }
        let Value::Host(handle) = receiver else {
            return None;
        };
        if handle.kind() == HostKind::ServerView {
            let result = self.read_view(r, receiver, args);
            return Some(result.map_or_else(|| self.unknown_host_call(r), Ok));
        }
        if self.unavailable_server_read(receiver, r) {
            let answer = self.unknown_host_call(r);
            if self.failed_server_attempt()
                && !self.stale_server(receiver)
                && handle.kind() == HostKind::GameSingleton
                && handle.key() == "game/server"
                && r.name == "getPlayerList"
                && r.descriptor == "()Lnet/minecraft/server/players/PlayerList;"
                && matches!(answer, Ok(Value::Ref(None)))
            {
                // No proof that initialization installed a player list. The
                // lenient direct host can probe this scoped stand-in. Java
                // observes the counted reference and refuses its first use.
                return Some(Ok(self.scope_server_level(
                    crate::runtime::game_object::server_value("game/player-list".into()),
                )));
            }
            return Some(answer);
        }
        // 26.3 PlayerList.<init> assigns one final ServerOpList and
        // MinecraftServer.<init> one final ServerScoreboard. These two
        // getters return those fields, including during STOPPED. A server
        // attempt proves their identity, never the contents of either.
        if handle.kind() == HostKind::GameSingleton
            && self.server_views.scope.is_some()
            && self.server_views.phase != Phase::Gap
            && args.is_empty()
        {
            let key = match (
                handle.key(),
                r.owner.as_str(),
                r.name.as_str(),
                r.descriptor.as_str(),
            ) {
                (
                    "game/player-list",
                    "net/minecraft/server/players/PlayerList",
                    "getOps",
                    "()Lnet/minecraft/server/players/ServerOpList;",
                ) => Some("game/server-owned/ops"),
                (
                    "game/server",
                    "net/minecraft/server/MinecraftServer",
                    "getScoreboard",
                    "()Lnet/minecraft/server/ServerScoreboard;",
                ) => Some("game/server-owned/scoreboard"),
                _ => None,
            };
            if let Some(key) = key {
                return Some(Ok(
                    self.scope_server_level(crate::runtime::game_object::server_value(key.into()))
                ));
            }
        }
        if handle.kind() == HostKind::GameSingleton
            && handle.key() == "game/server"
            && r.name == "getAllLevels"
            && r.descriptor == "()Ljava/lang/Iterable;"
            && (self.server_views.managed || self.server_views_stopped())
        {
            // A STOPPED hook can have a server and sealed membership with no
            // event firing. The owner proof alone decides this answer.
            let result = self.levels_view();
            return Some(result.map_or_else(|| self.unknown_host_call(r), Ok));
        }
        if self.closed_level(receiver)
            || (handle.kind() == HostKind::GameSingleton
                && handle.key() == "game/player-list"
                && r.name == "getPlayers"
                && self.server_views_stopped())
        {
            return Some(self.unknown_host_call(r));
        }
        None
    }

    fn read_view(&mut self, r: &MethodRef, receiver: &Value, args: &[Value]) -> Option<Value> {
        let Value::Host(handle) = receiver else {
            return None;
        };
        let mut view = self.server_views.view(receiver)?.clone();
        let levels = view.source == Source::Levels;
        if !matches!(
            r.owner.as_str(),
            "java/util/Collection"
                | "java/util/List"
                | "java/util/SequencedCollection"
                | "java/util/Iterator"
                | "java/util/ListIterator"
                | "java/lang/Iterable"
        ) {
            return None;
        }
        let (revision, values) = self.view_rows(&view)?;
        let (from, to) = view.range.unwrap_or((0, values.len()));
        let slice = values.get(from..to)?;
        let len = slice.len();
        let name = r.name.as_str();
        let desc = r.descriptor.as_str();
        if let Some(index) = view.next {
            return match (name, desc, args) {
                ("hasNext", "()Z", []) => Some(Value::Int(i32::from(index < len))),
                ("next", "()Ljava/lang/Object;", []) => {
                    let value = slice.get(index)?.clone();
                    self.server_views.views.get_mut(&handle.origin())?.1.next = Some(index + 1);
                    Some(value)
                }
                _ => None,
            };
        }
        if (name, desc) == ("toArray", "()[Ljava/lang/Object;") && args.is_empty() {
            let values = slice.to_vec();
            return self.players_array(&view, values);
        }
        view.revision = revision;
        match (name, desc, args) {
            ("size", "()I", []) => Some(Value::Int(len.try_into().ok()?)),
            ("isEmpty", "()Z", []) => Some(Value::Int(i32::from(len == 0))),
            ("get", "(I)Ljava/lang/Object;", [Value::Int(i)]) if !levels => {
                slice.get(*i as usize).cloned()
            }
            ("iterator", "()Ljava/util/Iterator;", [])
            | ("listIterator", "()Ljava/util/ListIterator;", [])
                if !levels || name == "iterator" =>
            {
                view.next = Some(0);
                Some(Value::Host(self.server_views.mint(name, view)))
            }
            ("subList", "(II)Ljava/util/List;", [Value::Int(lo), Value::Int(hi)])
                if !levels && *lo >= 0 && lo <= hi && (*hi as usize) <= len =>
            {
                view.range = Some((from + *lo as usize, from + *hi as usize));
                Some(Value::Host(self.server_views.mint("players", view)))
            }
            _ => None,
        }
    }
}
