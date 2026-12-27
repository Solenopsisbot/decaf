//! SHA-256 (FIPS 180-4) of a class file, for [`super::equivalent`].
//!
//! Written out because this crate is vendored into mods that pin their game's own
//! lockfile, so a new crate dependency would break their `--locked` builds.
use crate::runtime::{ClassBody, ClassFile};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::{Arc, Weak};

/// The round constants: the first 32 fraction bits of the cube roots of the first 64 primes.
const ROUND: [u32; 64] = [
    0x428a_2f98,
    0x7137_4491,
    0xb5c0_fbcf,
    0xe9b5_dba5,
    0x3956_c25b,
    0x59f1_11f1,
    0x923f_82a4,
    0xab1c_5ed5,
    0xd807_aa98,
    0x1283_5b01,
    0x2431_85be,
    0x550c_7dc3,
    0x72be_5d74,
    0x80de_b1fe,
    0x9bdc_06a7,
    0xc19b_f174,
    0xe49b_69c1,
    0xefbe_4786,
    0x0fc1_9dc6,
    0x240c_a1cc,
    0x2de9_2c6f,
    0x4a74_84aa,
    0x5cb0_a9dc,
    0x76f9_88da,
    0x983e_5152,
    0xa831_c66d,
    0xb003_27c8,
    0xbf59_7fc7,
    0xc6e0_0bf3,
    0xd5a7_9147,
    0x06ca_6351,
    0x1429_2967,
    0x27b7_0a85,
    0x2e1b_2138,
    0x4d2c_6dfc,
    0x5338_0d13,
    0x650a_7354,
    0x766a_0abb,
    0x81c2_c92e,
    0x9272_2c85,
    0xa2bf_e8a1,
    0xa81a_664b,
    0xc24b_8b70,
    0xc76c_51a3,
    0xd192_e819,
    0xd699_0624,
    0xf40e_3585,
    0x106a_a070,
    0x19a4_c116,
    0x1e37_6c08,
    0x2748_774c,
    0x34b0_bcb5,
    0x391c_0cb3,
    0x4ed8_aa4a,
    0x5b9c_ca4f,
    0x682e_6ff3,
    0x748f_82ee,
    0x78a5_636f,
    0x84c8_7814,
    0x8cc7_0208,
    0x90be_fffa,
    0xa450_6ceb,
    0xbef9_a3f7,
    0xc671_78f2,
];

/// The initial state: the same bits of the square roots of the first 8 primes.
const INITIAL: [u32; 8] = [
    0x6a09_e667,
    0xbb67_ae85,
    0x3c6e_f372,
    0xa54f_f53a,
    0x510e_527f,
    0x9b05_688c,
    0x1f83_d9ab,
    0x5be0_cd19,
];

/// The SHA-256 digest of `bytes`.
pub(crate) fn sha256(bytes: &[u8]) -> [u8; 32] {
    // Padding: one set bit, zeros, then the length in bits, to a multiple of 64 bytes.
    let mut message = bytes.to_vec();
    message.push(0x80);
    message.resize(message.len().next_multiple_of(64), 0);
    if message.len() - bytes.len() < 9 {
        message.resize(message.len() + 64, 0);
    }
    let length = message.len() - 8;
    message[length..].copy_from_slice(&(bytes.len() as u64 * 8).to_be_bytes());

    let mut state = INITIAL;
    for block in message.as_chunks::<64>().0 {
        let mut words = [0u32; 64];
        for (word, bytes) in words.iter_mut().zip(block.as_chunks::<4>().0) {
            *word = u32::from_be_bytes(*bytes);
        }
        for i in 16..64 {
            let (w15, w2) = (words[i - 15], words[i - 2]);
            let s0 = w15.rotate_right(7) ^ w15.rotate_right(18) ^ (w15 >> 3);
            let s1 = w2.rotate_right(17) ^ w2.rotate_right(19) ^ (w2 >> 10);
            words[i] = words[i - 16]
                .wrapping_add(s0)
                .wrapping_add(words[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = state;
        for (word, round) in words.iter().zip(ROUND) {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let choice = (e & f) ^ (!e & g);
            let first = h
                .wrapping_add(s1)
                .wrapping_add(choice)
                .wrapping_add(round)
                .wrapping_add(*word);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let majority = (a & b) ^ (a & c) ^ (b & c);
            let second = s0.wrapping_add(majority);
            (h, g, f, e) = (g, f, e, d.wrapping_add(first));
            (d, c, b, a) = (c, b, a, first.wrapping_add(second));
        }
        for (sum, value) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *sum = sum.wrapping_add(value);
        }
    }
    let mut digest = [0; 32];
    for (out, word) in digest.as_chunks_mut::<4>().0.iter_mut().zip(state) {
        *out = word.to_be_bytes();
    }
    digest
}

/// Digests by the address of the parsed class they were computed from. The `Weak` keeps that
/// allocation reserved, so no other class can have the address while the row exists, but it
/// keeps none of the class's contents alive.
type Digests = BTreeMap<usize, (Weak<ClassBody>, [u8; 32])>;

thread_local! {
    static DIGESTS: RefCell<Digests> = const { RefCell::new(BTreeMap::new()) };
}

/// [`sha256`] of `class`'s file, computed once per thread for each parsed class: the block rules
/// ask for the same Mixins at every block constructor. A class is known by its shared body,
/// never by its name. The body cannot change under a row: `ClassFile`'s `DerefMut` moves the
/// class to a new allocation while a `Weak` to the old one exists.
pub(crate) fn class_sha256(class: &ClassFile) -> [u8; 32] {
    let body = &class.0;
    let key = Arc::as_ptr(body) as usize;
    let known = DIGESTS.with_borrow(|digests| {
        digests
            .get(&key)
            .filter(|(known, _)| std::ptr::eq(known.as_ptr(), Arc::as_ptr(body)))
            .map(|(_, digest)| *digest)
    });
    if let Some(digest) = known {
        return digest;
    }
    // Outside the borrow: the first read of a class may inflate it, or refuse a changed jar.
    let digest = sha256(&class.raw);
    DIGESTS.with_borrow_mut(|digests| {
        // Release the rows of dropped classes. A miss has just hashed a file, so this is cheap.
        digests.retain(|_, (known, _)| known.strong_count() != 0);
        digests.insert(key, (Arc::downgrade(body), digest));
    });
    digest
}

#[cfg(test)]
mod tests {
    use super::super::initializers::pinned;
    use super::*;
    use crate::runtime::hotspot_api::HostSession;
    use crate::runtime::hotspot_api::tests::{jar_from_entries, mixin_class_bytes};
    use crate::runtime::{BLOCK_CLASS, GameMixins, LaunchMixinDecisions, Selection, StdHost, Supplied};

    const MIXIN: &str = "demo/mixin/Extras";

    /// Two different files of one class name: only the class file version differs.
    fn same_name_files() -> [Vec<u8>; 2] {
        let first = mixin_class_bytes(MIXIN, BLOCK_CLASS);
        let mut second = first.clone();
        second[7] += 1;
        [first, second]
    }

    fn key(class: &ClassFile) -> usize {
        Arc::as_ptr(&class.0) as usize
    }

    fn hex(digest: [u8; 32]) -> String {
        digest.map(|byte| format!("{byte:02x}")).concat()
    }

    /// Replace a remembered digest, so an answer shows whether it came from the memo.
    fn poison(key: usize) {
        DIGESTS.with_borrow_mut(|digests| digests.get_mut(&key).unwrap().1 = [0; 32]);
    }

    fn session(mixin: &[u8]) -> HostSession {
        let jar = jar_from_entries(&[
            ("demo/mixin/Extras.class", mixin),
            (
                "demo.mixins.json",
                br#"{"package":"demo.mixin","mixins":["Extras"]}"#,
            ),
            (
                "fabric.mod.json",
                br#"{"schemaVersion":1,"id":"demo","version":"1.0","mixins":["demo.mixins.json"]}"#,
            ),
        ]);
        let mut host = StdHost::with_counted_history();
        host.link_jar("demo", &jar).unwrap();
        let primary = crate::runtime::NativeJar::from_classes(std::iter::empty::<ClassFile>());
        let mut session = HostSession::new(primary, host, Arc::default());
        session.follow_launch_mixin_decisions(LaunchMixinDecisions::default());
        session
    }

    /// The launch's selection when its loader gives `supplied` for the Mixin.
    fn selection(session: &mut HostSession, supplied: Option<&[u8]>) -> Arc<Selection> {
        let selected = session.enter().selected_game_mixins();
        assert!(selected.contains_key(MIXIN), "{selected:?}");
        let table = session.host_mut().linked_classes();
        let lookup = |name: &str| table.get(name);
        let mut selection = Selection::build(&selected, vec![], &lookup);
        selection.resolve_graph_classes(&lookup, &|name| {
            supplied
                .filter(|_| name == MIXIN)
                .map(|bytes| Supplied::Mod(bytes.to_vec()))
        });
        Arc::new(selection)
    }

    fn judged(session: &mut HostSession, selection: &Arc<Selection>) -> Option<Vec<String>> {
        session
            .host_mut()
            .install_game_mixins(GameMixins::Selected(Arc::clone(selection)));
        session.enter().judged_mixins(BLOCK_CLASS)
    }

    #[test]
    fn a_class_digest_belongs_to_one_parsed_class() {
        DIGESTS.take();
        let files = same_name_files();
        let [first, second] = files.each_ref().map(|b| ClassFile::parse(b).unwrap());
        assert_eq!(first.name, second.name);
        assert_ne!(sha256(&files[0]), sha256(&files[1]));
        for _ in 0..2 {
            assert_eq!(class_sha256(&first), sha256(&files[0]));
            assert_eq!(class_sha256(&second), sha256(&files[1]));
        }
        // A clone shares the row. The same bytes parsed again do not.
        poison(key(&first));
        assert_eq!(class_sha256(&first.clone()), [0; 32]);
        let again = ClassFile::parse(&files[0]).unwrap();
        assert_eq!(class_sha256(&again), sha256(&files[0]));
        assert_eq!(DIGESTS.with_borrow(BTreeMap::len), 3);
    }

    #[test]
    fn a_changed_class_is_hashed_again() {
        DIGESTS.take();
        let [first, second] = same_name_files();
        let mut class = ClassFile::parse(&first).unwrap();
        assert_eq!(class_sha256(&class), sha256(&first));
        // Nothing else holds the class, so only the memo's `Weak` makes this a new body.
        class.raw = Arc::new(crate::runtime::JarBytes::plain(second.clone()));
        assert_eq!(class_sha256(&class), sha256(&second));
    }

    #[test]
    fn dropped_classes_are_released_and_never_answer() {
        DIGESTS.take();
        let files = same_name_files();
        let class = ClassFile::parse(&files[0]).unwrap();
        let raw = Arc::clone(&class.raw);
        class_sha256(&class);
        assert_eq!(Arc::strong_count(&raw), 2);
        drop(class);
        assert_eq!(Arc::strong_count(&raw), 1, "the memo keeps no contents");
        // The allocator likes to hand a freed address straight out again.
        for bytes in files.iter().cycle().take(64) {
            let class = ClassFile::parse(bytes).unwrap();
            assert_eq!(class_sha256(&class), sha256(bytes));
            assert_eq!(DIGESTS.with_borrow(BTreeMap::len), 1);
        }
    }

    #[test]
    fn pins_keep_their_checks() {
        DIGESTS.take();
        let files = same_name_files();
        let [first, second] = files.each_ref().map(|b| ClassFile::parse(b).unwrap());
        let pin = hex(sha256(&files[0]));
        for _ in 0..2 {
            assert!(pinned(&first, &pin));
            assert!(!pinned(&second, &pin));
            assert!(!pinned(&first, ""));
            assert!(!pinned(&first, &pin[..62]));
        }
        // A changed class is refused even when its file still matches.
        let mut changed = first.clone();
        changed.super_name.push('x');
        assert_eq!(class_sha256(&changed), sha256(&files[0]));
        assert!(!pinned(&changed, &pin));
        poison(key(&first));
        assert!(!pinned(&first, &pin), "answered from the memo");
    }

    #[test]
    fn judged_mixins_follow_the_installed_selection() {
        DIGESTS.take();
        let [first, second] = same_name_files();
        let (mut a, mut b) = (session(&first), session(&second));
        let for_a = selection(&mut a, Some(&first));
        let for_b = selection(&mut b, Some(&second));
        // The loader gave another file, or none: the Mixin has no digest to match.
        let other = selection(&mut a, Some(&second));
        let missing = selection(&mut a, None);
        let accepted = Some(vec![MIXIN.to_owned()]);
        for _ in 0..2 {
            assert_eq!(judged(&mut a, &for_a), accepted);
            assert_eq!(judged(&mut a, &for_b), None);
            assert_eq!(judged(&mut a, &other), None);
            assert_eq!(judged(&mut a, &missing), None);
            assert_eq!(judged(&mut b, &for_b), accepted);
            assert_eq!(judged(&mut b, &for_a), None);
        }
        assert_eq!(judged(&mut a, &for_a), accepted);
        let known = key(a.enter().runtime.mixin_class(MIXIN).unwrap());
        poison(known);
        assert_eq!(judged(&mut a, &for_a), None, "answered from the memo");
    }

    /// `sha256sum`'s answers, at the lengths where the padding changes shape.
    #[test]
    fn digests_are_sha256sums() {
        let digest = |length: usize| {
            let bytes: Vec<u8> = (0..length).map(|i| i as u8).collect();
            sha256(&bytes).map(|byte| format!("{byte:02x}")).concat()
        };
        for (length, expected) in [
            (
                0,
                "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            ),
            (
                3,
                "ae4b3280e56e2faf83f414a6e3dabe9d5fbe18976544c05fed121accb85b53fc",
            ),
            (
                55,
                "463eb28e72f82e0a96c0a4cc53690c571281131f672aa229e0d45ae59b598b59",
            ),
            (
                56,
                "da2ae4d6b36748f2a318f23e7ab1dfdf45acdc9d049bd80e59de82a60895f562",
            ),
            (
                63,
                "29af2686fd53374a36b0846694cc342177e428d1647515f078784d69cdb9e488",
            ),
            (
                64,
                "fdeab9acf3710362bd2658cdc9a29e8f9c757fcf9811603a8c447cd1d9151108",
            ),
            (
                119,
                "da18797ed7c3a777f0847f429724a2d8cd5138e6ed2895c3fa1a6d39d18f7ec6",
            ),
            (
                120,
                "f52b23db1fbb6ded89ef42a23ce0c8922c45f25c50b568a93bf1c075420bbb7c",
            ),
            (
                1000,
                "a8af099bf2e878609558dbf69d8f88f4a31040a8cf84b549a0cfa912f12ffc3f",
            ),
        ] {
            assert_eq!(digest(length), expected, "{length} bytes");
        }
    }
}
