//! Which blocks the launch's mods put in two vanilla block tags, from their own jars.
//!
//! The engine tells a door by its id where 26.3 asks the tag `minecraft:doors`
//! (`MoveControl.tick`), and a fence gate by the tag `minecraft:fence_gates` where 26.3 asks the
//! class (`Entity.getOnPos`). A block is the same to both only when its mod lists it. A tag file
//! is data, so nothing a constructor or a registration does says so ([`crate::runtime::block_names`]).
//!
//! `TagLoader.load` (26.3) reads `data/<namespace>/tags/block/<path>.json` of every pack and adds
//! up their `values`. A name in one of them stays in the tag unless a later file says `replace`.
//! So a name counts as listed only while every file of the tag this launch's jars hold is read
//! here, and none replaces. A file with a key this does not know (`fabric:load_conditions`), one
//! that was not kept or not parsed, and one in a folder of its own (an overlay, a built-in pack a
//! player may turn on) leave the whole tag undecided. A data pack of the world's is not in a jar:
//! it changes the tag for both games.
//!
//! Only a name that is there is ever used. That one is absent is no proof: a mod may add tags in
//! code.
use std::collections::{BTreeMap, BTreeSet};

use crate::runtime::{NativeJar, StdHost};

pub(crate) const DOORS: &str = "minecraft:doors";
pub(crate) const FENCE_GATES: &str = "minecraft:fence_gates";
/// The tags asked for, each with the tags vanilla's own file of it names (26.3).
const ASKED: [(&str, &[&str]); 2] = [(DOORS, &["minecraft:wooden_doors"]), (FENCE_GATES, &[])];

/// The names the launch's mods add to the tags asked for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModBlockTags(BTreeMap<&'static str, BTreeSet<String>>);

/// Every file of one tag: `None` once one of them may leave out what another adds.
type Files = BTreeMap<String, Option<BTreeSet<String>>>;

impl ModBlockTags {
    /// The tags of a launch that selected `jars`, nested ones among them.
    pub fn of<'a>(jars: impl IntoIterator<Item = &'a NativeJar>) -> Self {
        let mut files = Files::new();
        for jar in jars {
            for name in jar.resources.keys() {
                let Some((tag, of_the_jar)) = tag_of(name) else {
                    continue;
                };
                let values = of_the_jar
                    .then(|| jar.resource_bytes.get(name))
                    .flatten()
                    .and_then(|bytes| values(&bytes.transient()));
                let held = files.entry(tag).or_insert_with(|| Some(BTreeSet::new()));
                *held = held.take().zip(values).map(|(mut held, values)| {
                    held.extend(values);
                    held
                });
            }
        }
        Self(
            ASKED
                .into_iter()
                .map(|(tag, vanilla)| (tag, members(&files, tag, vanilla)))
                .collect(),
        )
    }

    /// Whether `block` is listed in `tag`, one of [`ASKED`].
    fn lists(&self, tag: &str, block: &str) -> bool {
        self.0.get(tag).is_some_and(|names| names.contains(block))
    }
}

/// The tag whose file is `name`, and whether it is the jar's own data and no other pack's in it.
fn tag_of(name: &str) -> Option<(String, bool)> {
    let own = name.strip_prefix("data/");
    let rest = own.or_else(|| Some(name.split_once("/data/")?.1))?;
    let (namespace, path) = rest.split_once("/tags/block/")?;
    let path = path.strip_suffix(".json")?;
    (!namespace.contains('/')).then(|| (format!("{namespace}:{path}"), own.is_some()))
}

/// The `values` of a tag file that only adds to its tag, `#` kept.
fn values(bytes: &[u8]) -> Option<BTreeSet<String>> {
    let file: serde_json::Map<String, serde_json::Value> = serde_json::from_slice(bytes).ok()?;
    if file.iter().any(|(key, value)| {
        !matches!(
            (key.as_str(), value.as_bool()),
            ("values", _) | ("replace", Some(false))
        )
    }) {
        return None;
    }
    file.get("values")?
        .as_array()?
        .iter()
        .map(|value| {
            let name = value.as_str().or_else(|| value.get("id")?.as_str())?;
            let (tag, name) = match name.strip_prefix('#') {
                Some(name) => ("#", name),
                None => ("", name),
            };
            // `Identifier.parse`: a bare name is the game's.
            Some(match name.contains(':') {
                true => format!("{tag}{name}"),
                false => format!("{tag}minecraft:{name}"),
            })
        })
        .collect()
}

/// The blocks `tag` has by the files that are decided, following the tags they name.
fn members(files: &Files, tag: &str, vanilla: &[&str]) -> BTreeSet<String> {
    let mut blocks = BTreeSet::new();
    let mut seen = BTreeSet::new();
    let mut open: Vec<String> = vec![tag.to_owned()];
    // A file that replaces the tag drops the tags vanilla's names too.
    if !matches!(files.get(tag), Some(None)) {
        open.extend(vanilla.iter().map(|tag| (*tag).to_owned()));
    }
    while let Some(tag) = open.pop() {
        if !seen.insert(tag.clone()) {
            continue;
        }
        for name in files.get(&tag).into_iter().flatten().flatten() {
            match name.strip_prefix('#') {
                Some(tag) => open.push(tag.to_owned()),
                None => {
                    blocks.insert(name.clone());
                }
            }
        }
    }
    blocks
}

impl StdHost {
    /// Install what [`ModBlockTags::of`] read. Without it no block is known to be in a tag.
    pub fn set_mod_block_tags(&mut self, tags: ModBlockTags) {
        self.mod_block_tags = tags;
    }

    /// Whether the launch's mods list `block` in `tag` ([`DOORS`], [`FENCE_GATES`]).
    pub(crate) fn mod_tag_lists(&self, tag: &str, block: &str) -> bool {
        self.mod_block_tags.lists(tag, block)
    }

    /// Lists `block` in both tags, as its mod's jar would.
    #[cfg(test)]
    pub(crate) fn list_in_tags(&mut self, block: &str) {
        for (tag, _) in ASKED {
            let names = self.mod_block_tags.0.entry(tag).or_default();
            names.insert(block.to_owned());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jar(files: &[(&str, &str)]) -> NativeJar {
        let mut jar = NativeJar::default();
        for (name, text) in files {
            jar.resources.insert((*name).into(), String::new());
            jar.resource_bytes
                .insert((*name).into(), text.as_bytes().to_vec().into());
        }
        jar
    }

    const DOOR_FILE: &str = "data/minecraft/tags/block/doors.json";
    const WOODEN: &str = "data/minecraft/tags/block/wooden_doors.json";

    #[test]
    fn a_name_is_found_in_the_tag_and_in_the_tags_it_names() {
        let tags = ModBlockTags::of(&[
            jar(&[(
                DOOR_FILE,
                r##"{"values": ["demo:iron_gate", "#demo:doors"]}"##,
            )]),
            jar(&[
                (
                    WOODEN,
                    r#"{"replace": false, "values": [{"id": "demo:oak", "required": false}]}"#,
                ),
                (
                    "data/demo/tags/block/doors.json",
                    r##"{"values": ["demo:nested", "bare", "#demo:doors"]}"##,
                ),
                // The folder of 1.20, which 26.3 does not read.
                (
                    "data/minecraft/tags/blocks/doors.json",
                    r#"{"values": ["demo:old"]}"#,
                ),
            ]),
        ]);
        for listed in [
            "demo:iron_gate",
            "demo:oak",
            "demo:nested",
            "minecraft:bare",
        ] {
            assert!(tags.lists(DOORS, listed), "{listed}");
            assert!(!tags.lists(FENCE_GATES, listed), "{listed}");
        }
        assert!(!tags.lists(DOORS, "demo:old"));
        assert!(!ModBlockTags::default().lists(DOORS, "demo:oak"));
    }

    /// Nothing is listed on the word of a file another may take back.
    #[test]
    fn a_tag_with_a_file_that_is_not_plainly_added_lists_nothing() {
        let plain = (WOODEN, r#"{"values": ["demo:oak"]}"#);
        let listed = |other: (&str, &str)| {
            ModBlockTags::of(&[jar(&[plain]), jar(&[other])]).lists(DOORS, "demo:oak")
        };
        assert!(listed((WOODEN, r#"{"values": []}"#)));
        for other in [
            (WOODEN, r#"{"replace": true, "values": []}"#),
            (WOODEN, r#"{"fabric:load_conditions": [], "values": []}"#),
            (WOODEN, "not json"),
            (WOODEN, r#"{"values": [7]}"#),
            (
                "overlay/data/minecraft/tags/block/wooden_doors.json",
                r#"{"values": []}"#,
            ),
            (DOOR_FILE, r#"{"replace": true, "values": ["demo:other"]}"#),
        ] {
            assert!(!listed(other), "{other:?}");
        }
        let mut unread = jar(&[plain]);
        unread.resource_bytes.clear();
        assert!(!ModBlockTags::of(&[unread]).lists(DOORS, "demo:oak"));
    }
}
