//! Which check refused an entity type factory (`EntityType$Builder.of`, `createNothing`).
//!
//! `entity_data.rs` counts a factory behind an ordered row of checks: the live selection, the
//! builder's own owner, each class of `entity_builder::entity_companions`, then the audited
//! builder Mixins. The report's counts name only the factory. With `--fabric-epoch-ladder` this
//! module keeps the check that stopped each refused call, and the state of every companion at
//! that moment, for the report's `fabric_entity_factory_refusals`.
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

#[derive(Debug, Default)]
pub(crate) struct Refusals {
    slot: String,
    noted: Option<(&'static str, Option<String>)>,
    pub refused: u64,
    pub rows: Vec<Row>,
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
