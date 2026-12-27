//! Check the actual original resources even when the parent loader's shim bytes differ.
use horizon_native_java::{ClassFile, GameMixins, LaunchMixinDecisions, Selection, StdHost};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read, Seek};
use std::sync::Arc;
use zip::ZipArchive;

const CATEGORY: &str = "net/minecraft/client/KeyMapping$Category";
const SORT: &str = "net/fabricmc/fabric/mixin/client/keymapping/KeyMappingCategoryMixin";
const COMPARATOR: &str = "net/fabricmc/fabric/impl/client/keymapping/CategoryComparator";

fn member<R: Read + Seek>(jar: &mut ZipArchive<R>, name: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    jar.by_name(name).unwrap().read_to_end(&mut bytes).unwrap();
    bytes
}

#[test]
#[ignore = "requires DECAF_FABRIC_API_JAR (0.168.0+26.3)"]
fn key_categories_require_both_original_classes_even_on_a_cache_hit() {
    let path = std::env::var_os("DECAF_FABRIC_API_JAR").unwrap();
    let mut api = ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    let module = member(
        &mut api,
        "META-INF/jars/fabric-key-mapping-api-v1-2.1.1+eef706a05d.jar",
    );
    let mut jar = ZipArchive::new(Cursor::new(module)).unwrap();
    let targets = BTreeMap::from([(SORT.to_owned(), BTreeSet::from([CATEGORY.to_owned()]))]);
    for (changed, missing) in [
        (None, false),
        (Some(SORT), false),
        (Some(COMPARATOR), false),
        (Some(COMPARATOR), true),
    ] {
        let mut files = BTreeMap::new();
        for name in [SORT, COMPARATOR] {
            let mut bytes = member(&mut jar, &format!("{name}.class"));
            if Some(name) == changed {
                if missing {
                    continue;
                }
                // Change only the source file attribute. The class name and all methods match.
                let pos = bytes.windows(5).position(|part| part == b".java").unwrap();
                bytes[pos + 1] = b'J';
            }
            files.insert(name, ClassFile::parse(&bytes).unwrap());
        }
        let selection = Selection::build(&targets, vec![], &|name| files.get(name));
        let cached = Selection::from_bytes(&selection.to_bytes()).unwrap();
        for selected in [selection, cached] {
            let mut host = StdHost::new();
            let rows = [format!("{SORT}\t1\t{CATEGORY}")];
            host.set_launch_mixin_decisions(LaunchMixinDecisions::parse(&rows).unwrap());
            host.install_game_mixins(GameMixins::Selected(Arc::new(selected)));
            assert!(!host.key_categories_exact(false));
            assert_eq!(
                host.key_categories_exact(true),
                changed.is_none(),
                "{changed:?}, missing={missing}"
            );
        }
    }
}
