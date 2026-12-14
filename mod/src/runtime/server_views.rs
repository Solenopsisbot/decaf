//! Server-owned collection views. A view key is opaque to the ordinary JDK collection
//! models. Only the host that minted it can resolve it, including its derived cursors.
use crate::runtime::events::ServerLevels;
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
        Some("iterator") => &["java/util/Iterator"],
        Some("listIterator") => &["java/util/ListIterator", "java/util/Iterator"],
        _ => &[],
    }
}

#[derive(Clone, Debug, Hash, Eq, PartialEq)]
enum Source {
    Levels,
    Players(Option<String>),
}

#[derive(Clone, Debug)]
struct View {
    source: Source,
    range: Option<(usize, usize)>,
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
    managed: bool,
    epoch: Option<u64>,
    last_epoch: Option<u64>,
    opens: HashMap<String, u32>,
    ambiguous: bool,
    ordered: Option<Vec<(String, u32)>>,
    revision: u64,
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
                || self.last_epoch == Some(levels.epoch)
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
            self.ordered = ordered;
        }
    }

    pub(crate) fn end(&mut self) {
        if self.phase == Phase::Live {
            // No pre-dispatch proof. Never reuse the last live visit.
            self.ordered = None;
        }
        self.phase = Phase::Gap;
    }

    fn root(&mut self, source: Source) -> Value {
        if let Some(root) = self.roots.get(&source) {
            return Value::Host(root.clone());
        }
        let kind = if source == Source::Levels {
            "levels"
        } else {
            "players"
        };
        let root = self.mint(
            kind,
            View {
                source: source.clone(),
                next: None,
                range: None,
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

    /// A bridge error must close access even if some elements were already resolved.
    pub fn invalidate_server_levels(&mut self) {
        self.server_views.ordered = None;
        self.server_views.revision += 1;
    }

    /// Start a new view lifetime even if a previous stop was missed.
    pub fn start_server_views(&mut self) {
        *self.server_views = ServerViews {
            managed: true,
            scope: Some(serial()),
            last_epoch: self.server_views.epoch.or(self.server_views.last_epoch),
            ..Default::default()
        };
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
                || level.level_scope().is_some_and(|scope| Some(scope) != self.server_views.scope)))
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
        Some(
            state
                .ordered
                .as_ref()?
                .iter()
                .map(|(id, _)| self.view_level(id))
                .collect(),
        )
    }

    /// Identity test for handles already admitted by this host, including iterators.
    pub fn is_server_level_view(&self, value: &Value) -> bool {
        self.server_views
            .view(value)
            .is_some_and(|v| v.source == Source::Levels)
    }

    pub(crate) fn levels_view(&mut self) -> Option<Value> {
        self.server_level_members()?;
        Some(self.server_views.root(Source::Levels))
    }

    pub(crate) fn players_view(&mut self, level: Option<&str>) -> Value {
        self.server_views
            .root(Source::Players(level.map(str::to_owned)))
    }

    pub(crate) fn server_view_call(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        let Value::Host(handle) = receiver else {
            return None;
        };
        if handle.kind() == HostKind::ServerView {
            let result = self.read_view(r, receiver, args);
            return Some(result.map_or_else(|| self.unknown_host_call(r), Ok));
        }
        if self.closed_level(receiver)
            || (handle.kind() == HostKind::GameSingleton
                && match (handle.key(), r.name.as_str()) {
                    ("game/player-list", "getPlayers") => self.server_views_stopped(),
                    ("game/server", "getAllLevels") => {
                        (self.server_views.managed || self.server_views_stopped())
                            && self.server_views.ordered.is_none()
                    }
                    _ => false,
                })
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
        if (view.next.is_some() || view.range.is_some())
            && view.revision != self.server_views.revision
        {
            return None;
        }
        let values = match &view.source {
            Source::Levels => self.server_level_members()?,
            Source::Players(level) => {
                if self.server_views.phase != Phase::Live {
                    return None;
                }
                let facade = &self.game_event.as_ref()?.facade;
                facade
                    .players
                    .iter()
                    .filter(|p| level.is_none() || p.level == *level)
                    .map(|p| crate::runtime::game_object::player_value(facade, p.uuid))
                    .collect()
            }
        };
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
        view.revision = self.server_views.revision;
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
