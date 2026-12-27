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

#[cfg(test)]
mod tests {
    use super::*;

    fn companion(owner: &str, mixins: Option<&[&str]>) -> Companion {
        Companion {
            owner: owner.into(),
            known: true,
            targeted: Some(mixins.is_none_or(|mixins| !mixins.is_empty())),
            mixins: mixins.map(|mixins| mixins.iter().map(|&mixin| mixin.into()).collect()),
        }
    }

    #[test]
    fn a_row_names_the_first_check_and_every_touched_companion_in_order() {
        let mut refusals = Refusals::at("open");
        refusals.slot("16");
        refusals.begin();
        refusals.note("capacity_edit_not_single", Some("MobCategory"));
        refusals.note("mixin_targeted", Some("Vec3"));
        refusals.refuse(
            "Builder#of()V".into(),
            vec![
                companion("BlockTags", Some(&[])),
                companion("MobCategory", Some(&["a", "b", "c"])),
                companion("Vec3", Some(&["d"])),
                companion("Util", None),
            ],
        );
        let row = &refusals.rows[0];
        assert_eq!((row.seq, row.slot.as_str()), (0, "16"));
        assert_eq!(row.check, "capacity_edit_not_single");
        assert_eq!(row.owner.as_deref(), Some("MobCategory"));
        let owners: Vec<_> = row.touched.iter().map(|c| c.owner.as_str()).collect();
        assert_eq!(owners, ["MobCategory", "Vec3", "Util"]);
        assert_eq!(row.touched[2].mixins, None);
    }

    /// An answered call notes nothing, and a stale note never explains the next call.
    #[test]
    fn a_note_belongs_to_one_call() {
        let mut refusals = Refusals::at("open");
        refusals.begin();
        refusals.note("owner_unknown", Some("Vec3"));
        refusals.begin();
        refusals.refuse("Builder#of()V".into(), Vec::new());
        refusals.begin();
        refusals.note("selection_unvisited_config", None);
        refusals.refuse("Builder#of()V".into(), Vec::new());
        refusals.refuse("Builder#of()V".into(), Vec::new());
        let checks: Vec<_> = refusals.rows.iter().map(|row| row.check).collect();
        assert_eq!(
            checks,
            [AFTER_CHECKS, "selection_unvisited_config", AFTER_CHECKS]
        );
        assert!(refusals.rows.iter().all(|row| row.owner.is_none()));
    }

    fn blocked(owner: &'static str) -> BuildState {
        BuildState {
            blockers: Some(vec![Blocker {
                owner: Some(owner),
                checks: vec!["owner_unknown"],
                mixins: None,
            }]),
            ..BuildState::default()
        }
    }

    /// Builds share the notes and slots of the factories, never their rows or total.
    #[test]
    fn builds_are_kept_apart_and_share_equal_blockers() {
        let mut refusals = Refusals::at("open");
        refusals.slot("3");
        for owner in ["Type", "Type", "Vec3"] {
            refusals.begin();
            refusals.note("owner_unknown", Some(owner));
            assert_eq!(refusals.noted(), Some(("owner_unknown", Some(owner))));
            refusals.refuse_build("Builder#build()V".into(), blocked(owner));
        }
        refusals.begin();
        refusals.refuse_build("Builder#build()V".into(), BuildState::default());
        assert_eq!((refusals.refused, refusals.rows.len()), (0, 0));
        let builds = &refusals.builds;
        assert_eq!((builds.refused, builds.sets.len()), (4, 2));
        let sets: Vec<_> = builds.rows.iter().map(|row| row.blockers).collect();
        assert_eq!(sets, [Some(0), Some(0), Some(1), None]);
        assert_eq!(builds.rows[2].owner.as_deref(), Some("Vec3"));
        assert_eq!(builds.rows[2].slot, "3");
        assert_eq!(builds.rows[3].check, AFTER_CHECKS);

        // The next factory has its own number and no note of a build.
        refusals.begin();
        refusals.refuse("Builder#of()V".into(), Vec::new());
        assert_eq!((refusals.refused, refusals.rows[0].seq), (1, 0));
        assert_eq!(refusals.rows[0].check, AFTER_CHECKS);
        assert_eq!(refusals.builds.refused, 4);
    }

    #[test]
    fn build_rows_are_bounded_and_the_total_is_not() {
        let mut refusals = Refusals::at("open");
        for _ in 0..ROWS + 3 {
            refusals.begin();
            refusals.refuse_build("Builder#build()V".into(), blocked("Type"));
        }
        let builds = &refusals.builds;
        assert!(builds.full());
        assert_eq!((builds.rows.len(), builds.sets.len()), (ROWS, 1));
        assert_eq!(builds.refused, ROWS as u64 + 3);
    }

    #[test]
    fn unknown_failed_and_uncertain_companions_are_never_untouched() {
        let clean = companion("Vec3", Some(&[]));
        assert!(clean.untouched());
        for touched in [
            Companion {
                known: false,
                ..clean.clone()
            },
            Companion {
                targeted: None,
                ..clean.clone()
            },
            Companion {
                targeted: Some(true),
                ..clean.clone()
            },
            Companion {
                mixins: None,
                ..clean
            },
        ] {
            assert!(!touched.untouched(), "{touched:?}");
        }
    }

    #[test]
    fn rows_are_bounded_and_the_total_is_not() {
        let mut refusals = Refusals::at("open");
        for _ in 0..ROWS + 3 {
            refusals.begin();
            refusals.refuse("Builder#of()V".into(), Vec::new());
        }
        assert_eq!(refusals.rows.len(), ROWS);
        assert_eq!(refusals.refused, ROWS as u64 + 3);
        assert_eq!(refusals.rows.last().unwrap().seq, ROWS as u64 - 1);
    }
}
