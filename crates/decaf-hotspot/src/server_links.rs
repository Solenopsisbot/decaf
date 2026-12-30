//! What the JVM asks a class's loader for because of its class file, for the classes of the
//! server's game jar. No launch has that jar, so the names come from a list
//! (`data/server-26.3-links.txt`, whose header says how it was made). Read by `RealLinks.java`.

use crate::facts::Facts;
use crate::loader::builtin_roots::{INDEX_GAME_JAR_SHA256, server_game_jar};
use std::collections::HashMap;
use std::sync::LazyLock;

const LIST: &str = include_str!("../data/server-26.3-links.txt");

struct List {
    /// The class of each line, then what its verification loads and what else it names.
    lines: Vec<(&'static str, Option<(&'static str, &'static str)>)>,
    at: HashMap<&'static str, usize>,
}

static CLASSES: LazyLock<List> = LazyLock::new(|| {
    let lines: Vec<_> = LIST
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| match line.split_once('\t') {
            Some((name, cells)) => (name, cells.split_once('\t')),
            None => (line, None),
        })
        .collect();
    let at = lines
        .iter()
        .enumerate()
        .map(|(at, (name, _))| (*name, at))
        .collect();
    List { lines, at }
});

/// The classes that verifying the server's class `name` loads, a tab, and those that it names
/// outside code and its shim does not, each with commas between. `None` when that is not known: for
/// a class the list has no links of, and on any surface but the one that was generated from the
/// jar the list was taken from.
pub(crate) fn server_links(facts: &Facts, name: &str) -> Option<String> {
    (server_game_jar(facts) == Some(INDEX_GAME_JAR_SHA256))
        .then(|| listed(name))
        .flatten()
}

fn listed(name: &str) -> Option<String> {
    let list = &*CLASSES;
    let (asked, named) = list.lines[*list.at.get(name)?].1?;
    let names = |cell: &str| {
        cell.split(',')
            .filter(|number| !number.is_empty())
            .map(|number| {
                let at = usize::from_str_radix(number, 36).ok()?;
                Some(list.lines.get(at)?.0)
            })
            .collect::<Option<Vec<_>>>()
            .map(|names| names.join(","))
    };
    Some(format!("{}\t{}", names(asked)?, names(named)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_answers_for_the_classes_it_has_links_of() {
        const LISTENER: &str = "net/minecraft/server/packs/resources/PreparableReloadListener";
        // An interface whose default methods compare nothing. Its nested classes are named only.
        let row = listed(LISTENER).unwrap();
        let (asked, named) = row.split_once('\t').unwrap();
        assert_eq!(asked, "");
        assert_eq!(named, format!("{LISTENER}$StateKey"));
        assert_eq!(listed("demo/NotThere"), None);
        // On a surface whose game jar is not known, nothing is.
        assert_eq!(server_links(&Facts::default(), LISTENER), None);
    }

    /// Every number names a line, the header names the jar, and a class without links says so.
    #[test]
    fn the_list_is_whole() {
        assert!(
            LIST.lines()
                .take_while(|line| line.starts_with('#'))
                .any(|line| line.contains(INDEX_GAME_JAR_SHA256))
        );
        let list = &*CLASSES;
        assert_eq!(list.lines.len(), list.at.len());
        for (name, links) in &list.lines {
            assert_eq!(listed(name).is_some(), links.is_some(), "{name}");
        }
        assert!(list.lines.iter().any(|(_, links)| links.is_none()));
    }
}
