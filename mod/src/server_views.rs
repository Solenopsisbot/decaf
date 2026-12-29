//! Membership comes from the ordered SDK visit. Clock availability and the event ledger
//! cannot establish membership. Never replace the STOPPING visit with a retirement visit.
use super::*;
use crate::runtime::events::ServerLevels;
use std::collections::BTreeMap;
use std::ops::ControlFlow;

#[derive(Default)]
pub(super) struct ServerViews {
    active: bool,
    pub(super) ended: bool,
    epoch: Option<u64>,
    // In 814d486 native_lifecycle_common::fresh_epoch increments one process-wide
    // NEXT_EPOCH. Retain a lower bound for future proofs, never as a new binding.
    retired_through: Option<u64>,
    generations: BTreeMap<String, u32>,
    ambiguous: bool,
    // Outer None means no STOPPING. Inner None means the visit could not be verified.
    stopping: Option<Option<Arc<ServerLevels>>>,
    published: Option<Option<Arc<ServerLevels>>>,
}

impl ServerViews {
    pub(super) fn start(&mut self) {
        *self = Self {
            active: true,
            retired_through: self.epoch.or(self.retired_through),
            ..Self::default()
        };
    }

    fn visit(&mut self, service: &dyn mod_api::Levels) -> Option<Arc<ServerLevels>> {
        if !self.active {
            return None;
        }
        let mut rows = Vec::new();
        let result = service.visit_levels(&mut |level| {
            rows.push((
                level.epoch().get(),
                level.dimension_id(),
                level.generation(),
            ));
            ControlFlow::Continue(())
        });
        if !matches!(result, Ok(ControlFlow::Continue(()))) {
            return None;
        }
        // No level proved an epoch. In particular zero is only a wire convention.
        if rows.is_empty() {
            return Some(Arc::new(ServerLevels {
                epoch: self.epoch.unwrap_or(0),
                ordered: Vec::new(),
            }));
        }
        let epoch = rows[0].0;
        let mut seen = std::collections::BTreeSet::new();
        if self.ambiguous
            || self.retired_through.is_some_and(|last| epoch <= last)
            || self.epoch.is_some_and(|bound| bound != epoch)
            || rows.iter().any(|&(e, id, g)| {
                id.is_empty()
                    || e != epoch
                    || !seen.insert(id)
                    || self.generations.get(id).is_some_and(|&old| old != g)
            })
        {
            self.ambiguous = true;
            return None;
        }
        let ordered: Vec<_> = rows
            .into_iter()
            .map(|(_, id, g)| (id.to_owned(), g))
            .collect();
        self.epoch = Some(epoch);
        self.generations.extend(ordered.iter().cloned());
        Some(Arc::new(ServerLevels { epoch, ordered }))
    }
}

impl State {
    /// What each online player's client announced, as of this firing
    /// ([`crate::server_facts::client_channels`]). The shared facts are replaced only when it
    /// changed: a login or a logout, not every tick.
    pub(super) fn refresh_client_channels(&mut self, host: &dyn ServerHost) {
        let channels = crate::server_facts::client_channels(host);
        if self.server.client_channels != channels {
            Arc::make_mut(&mut self.server).client_channels = channels;
        }
    }

    pub(super) fn refresh_membership(&mut self, host: &dyn ServerHost, stopping: bool) {
        if !self.server_views.active || self.server_views.stopping.is_some() {
            return;
        }
        let levels = self.server_views.visit(host.levels());
        if stopping {
            self.server_views.stopping = Some(levels.clone());
        }
        if let Some(last) = &self.server_views.published {
            match (last, &levels) {
                (None, None) => return,
                (Some(a), Some(b)) if a.epoch == b.epoch && a.ordered == b.ordered => return,
                _ => {}
            }
        }
        self.server_views.published = Some(levels.clone());
        for jar in &mut self.jars {
            if engine::runs_on_interpreter(&jar.row.file) {
                jar.host.set_server_levels(levels.as_deref());
            } else {
                #[cfg(decaf_hotspot)]
                engine_hotspot::server_boundary(
                    jar,
                    crate::hotspot::embed::ServerBoundary::Levels(levels.clone()),
                );
            }
        }
    }

    pub(super) fn begin_stopped(&mut self, dedicated: bool) {
        // 814d486 runs shutdown_started_server once per run_server_lifecycle, including
        // early init errors. Each SDK STOPPED therefore closes a distinct attempt. A
        // repeated low-level retirement, unlike this callback, is still the same attempt.
        let failed_open = !self.server_views.active;
        // Their tree ends with this server.
        self.registrations.clear();
        if failed_open {
            // No about-to-start replaced the last world's facts. Discard them before
            // either STOPPED firing can snapshot them. FailedBeforeStart makes the
            // empty roster and cleared tick storage unknown to readers.
            self.players.clear();
            self.players_unordered = false;
            self.departed.clear();
            self.leavers.clear();
            self.cloned.clear();
            self.levels.clear();
            self.tick_open = false;
            self.tick_count = 0;
            self.entity_incarnations.clear();
            self.live_menus.reset_server();
            self.live_menus.disconnecting.clear();
            self.server = Arc::new(ServerFacts::default());
            // Keep monotonic player and entity identity counters and the epoch floor.
            self.server_views = ServerViews {
                retired_through: self
                    .server_views
                    .epoch
                    .or(self.server_views.retired_through),
                ..ServerViews::default()
            };
        }
        self.dedicated = dedicated;
        let levels = self.server_views.stopping.take().flatten();
        self.server_views.active = false;
        self.server_views.published = None;
        for jar in &mut self.jars {
            if engine::runs_on_interpreter(&jar.row.file) {
                if failed_open {
                    jar.host.begin_failed_server_stopped();
                } else {
                    jar.host.begin_server_stopped(levels.as_deref());
                }
            } else {
                #[cfg(decaf_hotspot)]
                {
                    use crate::hotspot::embed::ServerBoundary;
                    let edge = if failed_open {
                        ServerBoundary::FailedBeforeStart { dedicated }
                    } else {
                        ServerBoundary::BeforeStopped {
                            dedicated,
                            levels: levels.clone(),
                        }
                    };
                    engine_hotspot::server_boundary(jar, edge);
                }
            }
        }
        self.server_views.ended = !dedicated;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mod_api::{ServerReadError, WorldEpoch};

    struct Visit(Vec<LevelRef>, Result<ControlFlow<()>, ServerReadError>);
    impl mod_api::Levels for Visit {
        fn visit_levels(
            &self,
            f: &mut dyn FnMut(LevelRef) -> ControlFlow<()>,
        ) -> Result<ControlFlow<()>, ServerReadError> {
            for &level in &self.0 {
                if f(level).is_break() {
                    return Ok(ControlFlow::Break(()));
                }
            }
            match &self.1 {
                Ok(flow) => Ok(*flow),
                Err(_) => Err(ServerReadError::Unavailable),
            }
        }
    }
    fn level(epoch: u64, generation: u32) -> LevelRef {
        let dim = mod_api::testing::FakeLevel::new("minecraft:overworld")
            .level()
            .dimension();
        LevelRef::with_generation(WorldEpoch::new(epoch), dim, generation)
    }
    fn complete(rows: Vec<LevelRef>) -> Visit {
        Visit(rows, Ok(ControlFlow::Continue(())))
    }

    #[test]
    fn zero_rows_do_not_bind_validate_or_reset_epoch_or_generation() {
        for changed in [level(42, 7), level(41, 8)] {
            let mut views = ServerViews::default();
            let empty = complete(vec![]);
            assert!(views.visit(&empty).is_none()); // open failed
            views.start();
            let first = views.visit(&empty).unwrap();
            assert_eq!(first.epoch, 0);
            assert!(first.ordered.is_empty());
            assert_eq!(views.epoch, None);
            for incomplete in [
                Err(ServerReadError::Unavailable),
                Ok(ControlFlow::Break(())),
            ] {
                assert!(
                    views
                        .visit(&Visit(vec![level(99, 33)], incomplete))
                        .is_none()
                );
                assert_eq!(views.epoch, None);
            }
            let original = complete(vec![level(41, 7)]);
            assert_eq!(
                views.visit(&original).unwrap().ordered,
                vec![("minecraft:overworld".to_owned(), 7)]
            );
            let gap = views.visit(&empty).unwrap();
            assert_eq!(gap.epoch, 41);
            assert!(gap.ordered.is_empty());
            assert!(views.visit(&original).is_some());
            assert!(
                views
                    .visit(&Visit(vec![], Err(ServerReadError::Unavailable)))
                    .is_none()
            );
            assert_eq!(views.visit(&empty).unwrap().epoch, 41);
            assert!(views.visit(&complete(vec![changed])).is_none());
            assert_eq!(views.visit(&empty).unwrap().epoch, 41);
            assert!(views.visit(&original).is_none()); // empty did not resolve ambiguity
            views.start();
            assert_eq!(views.visit(&empty).unwrap().epoch, 0);
            assert!(
                views
                    .visit(&complete(vec![level(42, changed.generation())]))
                    .is_some()
            );
        }
    }

    #[test]
    fn failed_open_retires_the_binding_but_preserves_the_epoch_floor() {
        let mut state = State::default();
        let a = complete(vec![level(41, 7)]);
        state.reset_server();
        assert!(state.server_views.visit(&a).is_some());
        state.begin_stopped(false);
        for _ in 0..2 {
            state.begin_stopped(false);
            assert_eq!(state.server_views.epoch, None);
            assert!(state.server_views.generations.is_empty());
            assert_eq!(state.server_views.retired_through, Some(41));
            assert_eq!(state.servers_started, 1);
        }
        state.reset_server();
        assert!(state.server_views.visit(&a).is_none());
    }

    #[test]
    fn an_epoch_cannot_return_after_another_server_or_an_empty_attempt() {
        for interposed_empty in [false, true] {
            let mut views = ServerViews::default();
            for epoch in [11, 12] {
                views.start();
                assert_eq!(views.visit(&complete(vec![])).unwrap().epoch, 0);
                assert_eq!(
                    views.visit(&complete(vec![level(epoch, 0)])).unwrap().epoch,
                    epoch
                );
            }
            views.start();
            if interposed_empty {
                assert_eq!(views.visit(&complete(vec![])).unwrap().epoch, 0);
                views.start();
            }
            assert!(views.visit(&complete(vec![level(11, 0)])).is_none());
            assert_eq!(views.visit(&complete(vec![])).unwrap().epoch, 0);
            views.start();
            assert_eq!(
                views.visit(&complete(vec![level(13, 0)])).unwrap().epoch,
                13
            );
        }
    }
}
