//! Whether `setMirror`, `addProcessor` and `setIgnoreEntities` of a mod's own
//! `StructurePlaceSettings` return the settings in this launch.
//!
//! In 26.3 (`javap -c -p` of `26.3.jar`) the first and the last are a `putfield` and `return this`,
//! and `addProcessor` is `processors.add(processor); return this`, where `processors` is the
//! `ArrayList` the constructor made. decaf-hotspot's `bridge/place_settings.rs` stands for the
//! `return this` only and asks here before each one.
//!
//! The answer is yes only when the launch's Mixins on the class are known and there is none, or
//! only C2ME's `MixinStructurePlacementData` with the files `plugin_edits.rs` names. That one wraps
//! the new list in `Collections.synchronizedList`, whose `add` is the list's own. Any other Mixin,
//! or other bytes in any of those files, closes this.
use super::HostContext;
use crate::runtime::plugin_edits::{PLACE_SETTINGS, PLACE_SETTINGS_MIXIN};
use crate::runtime::{GameMixins, StdHost};

impl HostContext<'_, '_> {
    /// See the module docs. Asked for every call: a selection that arrives or changes in between
    /// closes it for settings made before.
    pub fn place_settings_open(&self) -> bool {
        open(self.runtime.host, &|| {
            self.runtime
                .proof_mixins_targeting(PLACE_SETTINGS)
                .is_empty()
        })
    }
}

/// `unmixed` is the runtime's own index, which is all there is when no launch handed a selection
/// over.
pub(crate) fn open(host: &StdHost, unmixed: &dyn Fn() -> bool) -> bool {
    // `None` while the selection is pending, incomplete for the class, or no longer the one read.
    let Some(edits) = host.possible_mixins(PLACE_SETTINGS) else {
        return false;
    };
    if !matches!(host.game_mixins(), GameMixins::Selected(_)) {
        return unmixed();
    }
    let (mixin, digest) = &PLACE_SETTINGS_MIXIN;
    edits.iter().all(|edit| {
        edit.place_settings_kept
            && edit.summary.mixin == *mixin
            && host.launch_mixin_is(mixin, digest)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::mixin_handlers::testing::javac;
    use crate::runtime::{ClassFile, LaunchMixinDecisions, SelectedRow, Selection, Supplied};
    use std::collections::{BTreeMap, BTreeSet};

    const OTHER: &str = "net/minecraft/Other";
    const SOURCES: &[(&str, &str)] = &[(
        "demo/Sources.java",
        r#"package demo;
        import org.spongepowered.asm.mixin.Mixin;
        @Mixin(targets = "net.minecraft.world.level.levelgen.structure.templatesystem.StructurePlaceSettings")
        class OnSettings {}
        @Mixin(targets = "net.minecraft.Other") class Elsewhere {}"#,
    )];

    /// A launch that supplies `files` and applied `mixin` to `target`.
    fn launch(files: &BTreeMap<String, Vec<u8>>, applied: Option<(&str, &str)>) -> StdHost {
        let classes: BTreeMap<String, ClassFile> = files
            .iter()
            .map(|(name, bytes)| (name.clone(), ClassFile::parse(bytes).unwrap()))
            .collect();
        let lookup = |name: &str| classes.get(name);
        let selected = applied
            .iter()
            .map(|(mixin, target)| ((*mixin).to_owned(), BTreeSet::from([(*target).to_owned()])))
            .collect();
        let listed = applied
            .iter()
            .map(|(mixin, target)| SelectedRow {
                mod_id: "demo".into(),
                mixin: (*mixin).into(),
                targets: [(*target).to_owned()].into_iter().collect(),
            })
            .collect();
        let rows: Vec<_> = applied
            .iter()
            .map(|(mixin, target)| format!("{mixin}\t1\t{target}"))
            .collect();
        let mut selection = Selection::build(&selected, listed, &lookup);
        selection
            .resolve_graph_classes(&lookup, &|name| files.get(name).cloned().map(Supplied::Mod));
        let mut host = StdHost::new();
        host.set_launch_mixin_decisions(LaunchMixinDecisions::parse(&rows).unwrap());
        host.install_game_mixins(GameMixins::Selected(selection.into()));
        host
    }

    // `plugin_edits.rs` has the test that opens it with C2ME's own files.
    #[test]
    fn an_unread_mixin_on_the_settings_closes_the_gate() {
        let Some(files) = javac("place-settings", SOURCES) else {
            return;
        };
        // A launch's index names its Mixins, so nothing here may ask the runtime's.
        let asked = || -> bool { panic!("a selection was handed over") };
        assert!(open(&launch(&files, None), &asked));
        assert!(open(
            &launch(&files, Some(("demo/Elsewhere", OTHER))),
            &asked
        ));
        let mixed = launch(&files, Some(("demo/OnSettings", PLACE_SETTINGS)));
        assert!(!open(&mixed, &asked));
        // A selection that is not read yet.
        let mut pending = StdHost::new();
        pending.install_game_mixins(GameMixins::Pending);
        assert!(!open(&pending, &asked));
    }

    #[test]
    fn without_a_selection_the_runtimes_index_decides() {
        let host = StdHost::new();
        assert!(open(&host, &|| true));
        assert!(!open(&host, &|| false));
    }
}
