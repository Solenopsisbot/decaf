//! Which check refused an entity type factory (`EntityType$Builder.of`, `createNothing`).
//!
//! `entity_data.rs` counts a factory behind an ordered row of checks: the live selection, the
//! builder's own owner, each class of `entity_builder::entity_companions`, then the audited
//! builder Mixins. The report's counts name only the factory. With `--fabric-epoch-ladder` this
//! module keeps the check that stopped each refused call, and the state of every companion at
//! that moment, for the report's `fabric_entity_factory_refusals`.
//!
//! `EntityType$Builder.build` is kept apart, for `fabric_entity_build_refusals`, so the factory
//! report and its total stay as they were. Each row has the check that stopped the call and every
//! other check known to fail. A check that was not reached and that would read class bytes or
//! fill a cache is not run for the report: the row lists it as unchecked. Whether the key names
//! an id is not asked either, because decoding the key can create a handle.
//!
//! It is written after the refusal and read only by the report. No answer, count, registration,
//! Mixin decision or cache key depends on it, and it is absent without the flag.

/// Refused calls kept in order. Later ones only raise [`Refusals::refused`].
pub(crate) const ROWS: usize = 64;

/// The check of a refusal that noted none: every check before the call passed, and an operand,
/// or the host's own repeat of the checks, refused it.
pub(crate) const AFTER_CHECKS: &str = "operand_or_host";

/// One class the factory runs, as the checks see it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Companion {
    pub owner: String,
    /// `Entrypoints.entityOwnerKnown`: no class tweak or uncertain selection reaches it.
    pub known: bool,
    /// `GameMixins.targeted`, or `None` when the query itself failed.
    pub targeted: Option<bool>,
    /// The exact selected Mixins, or `None` when the host cannot vouch for the full list.
    pub mixins: Option<Vec<String>>,
}

impl Companion {
    /// Whether the checks pass over it without a proof.
    fn untouched(&self) -> bool {
        self.known
            && self.targeted == Some(false)
            && self.mixins.as_ref().is_some_and(Vec::is_empty)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Row {
    /// Refusal number, from 0.
    pub seq: u64,
    pub slot: String,
    /// `owner#name descriptor`.
    pub member: String,
    /// The first check that failed.
    pub check: &'static str,
    /// The class that check was about. `None` for a check of the launch or the call.
    pub owner: Option<String>,
    /// Every companion that is not untouched, in check order. One listed after `owner` had not
    /// been reached; it would have needed a proof of its own.
    pub touched: Vec<Companion>,
}

/// A class, or the launch, that `build` cannot get past.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Blocker {
    /// `None` for a check of the launch.
    pub owner: Option<&'static str>,
    /// Every check that fails, in gate order.
    pub checks: Vec<&'static str>,
    /// The Mixins that may be on `owner`, and whether exactly those are. `None` when some may be
    /// unseen, or for a check of the launch.
    pub mixins: Option<(Vec<String>, bool)>,
}

/// What was found out about one refused `build`, besides its first check.
#[derive(Debug, Default)]
pub(crate) struct BuildState {
    /// `None` when a pending exception prevented the queries.
    pub blockers: Option<Vec<Blocker>>,
    /// Failing checks of this builder and key.
    pub call: Vec<&'static str>,
    /// Checks neither reached nor run for the report.
    pub unchecked: Vec<&'static str>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BuildRow {
    /// Refusal number, from 0.
    pub seq: u64,
    pub slot: String,
    /// `owner#name descriptor`.
    pub member: String,
    /// The first check that failed.
    pub check: &'static str,
    /// The class that check was about.
    pub owner: Option<String>,
    /// Index into [`Builds::sets`].
    pub blockers: Option<usize>,
    pub call: Vec<&'static str>,
    pub unchecked: Vec<&'static str>,
}

#[derive(Debug, Default)]
pub(crate) struct Builds {
    pub refused: u64,
    pub rows: Vec<BuildRow>,
    /// Distinct blocker lists. Most launches have one, however many builds they refuse.
    pub sets: Vec<Vec<Blocker>>,
}

impl Builds {
    /// Whether another refusal only raises [`Builds::refused`].
    pub fn full(&self) -> bool {
        self.rows.len() >= ROWS
    }
}

#[derive(Debug, Default)]
pub(crate) struct Refusals {
    slot: String,
    noted: Option<(&'static str, Option<String>)>,
    pub refused: u64,
    pub rows: Vec<Row>,
    pub builds: Builds,
}

impl Refusals {
    pub fn at(slot: &str) -> Self {
        Self {
            slot: slot.into(),
            ..Self::default()
        }
    }

    pub fn slot(&mut self, label: &str) {
        self.slot = label.into();
    }

    /// Start one factory call. An earlier call's note is not this call's.
    pub fn begin(&mut self) {
        self.noted = None;
    }

    /// Name the check about to refuse the call. Only the first of a call counts.
    pub fn note(&mut self, check: &'static str, owner: Option<&str>) {
        if self.noted.is_none() {
            self.noted = Some((check, owner.map(Into::into)));
        }
    }

    /// The check noted for the current call.
    pub fn noted(&self) -> Option<(&'static str, Option<&str>)> {
        let (check, owner) = self.noted.as_ref()?;
        Some((check, owner.as_deref()))
    }

    /// A `build` was refused.
    pub fn refuse_build(&mut self, member: String, state: BuildState) {
        let (check, owner) = self.noted.take().unwrap_or((AFTER_CHECKS, None));
        let builds = &mut self.builds;
        if !builds.full() {
            let blockers = state.blockers.map(|set| {
                let known = builds.sets.iter().position(|kept| *kept == set);
                known.unwrap_or_else(|| {
                    builds.sets.push(set);
                    builds.sets.len() - 1
                })
            });
            builds.rows.push(BuildRow {
                seq: builds.refused,
                slot: self.slot.clone(),
                member,
                check,
                owner,
                blockers,
                call: state.call,
                unchecked: state.unchecked,
            });
        }
        builds.refused += 1;
    }

    /// The call was refused.
    pub fn refuse(&mut self, member: String, companions: Vec<Companion>) {
        let (check, owner) = self.noted.take().unwrap_or((AFTER_CHECKS, None));
        if self.rows.len() < ROWS {
            self.rows.push(Row {
                seq: self.refused,
                slot: self.slot.clone(),
                member,
                check,
                owner,
                touched: companions
                    .into_iter()
                    .filter(|companion| !companion.untouched())
                    .collect(),
            });
        }
        self.refused += 1;
    }
}
